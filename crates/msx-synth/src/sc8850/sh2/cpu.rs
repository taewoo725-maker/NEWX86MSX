// made in Kim.T.W. 수정일 : 2026-12-13
//! CPU 상태, 예외, 실행 반복, 사건 표, 명령 캐시 시간 모델 (원본 `cpu.cpp`, `cpu.hpp`, `common/core.hpp`, `common/sched.hpp`).

use super::bus::A_CLASS_MASK;
use super::{Host, Machine};

// 상태 레지스터(SR) 비트.
pub const SR_T: u32 = 1 << 0;
pub const SR_S: u32 = 1 << 1;
pub const SR_Q: u32 = 1 << 8;
pub const SR_M: u32 = 1 << 9;
pub const SR_I_MASK: u32 = 0xF0;
pub const SR_I_SHIFT: u32 = 4;
pub const SR_MASK: u32 = 0x3F3;

// 예외 벡터 번호 (표 5.3).
pub const VEC_ILLEGAL: u8 = 4;
pub const VEC_SLOT_ILLEGAL: u8 = 6;
pub const VEC_CPU_ADDR_ERR: u8 = 9;
pub const VEC_DMA_ADDR_ERR: u8 = 10;
pub const VEC_NMI: u8 = 11;

// 보류 조건 비트.
pub const PEND_ADDR_ERR: u32 = 1 << 0;
pub const PEND_DMA_ADDR_ERR: u32 = 1 << 1;
pub const PEND_DEFER: u32 = 1 << 2;
pub const PEND_NMI: u32 = 1 << 3;
pub const PEND_IRQ: u32 = 1 << 4;
pub const PEND_SLEEP: u32 = 1 << 5;
/// 온칩 모듈 요청을 DMAC 가 처리할 차례 (다음 명령 경계에서).
pub const PEND_DMA: u32 = 1 << 6;

// 예외 순서의 상태 수 (표 6.5): 5 + 스택·벡터 접근. 인터럽트는 우선순위 판단 2상태 (IRQ 핀은 +2).
pub const EXC_STATES: u32 = 5;
pub const IRQ_STATES: u32 = 7;
pub const IRQ_PIN_EXTRA: u32 = 2;

/// 레지스터.
#[derive(Clone, Copy, Debug)]
pub struct Regs {
    pub r: [u32; 16],
    pub sr: u32,
    pub gbr: u32,
    pub vbr: u32,
    pub mach: u32,
    pub macl: u32,
    pub pr: u32,
    pub pc: u32,
}

impl Regs {
    pub const fn new() -> Self {
        Regs { r: [0; 16], sr: SR_I_MASK, gbr: 0, vbr: 0, mach: 0, macl: 0, pr: 0, pc: 0 }
    }
}

impl Default for Regs {
    fn default() -> Self {
        Self::new()
    }
}

/// CPU 의 그 밖의 상태.
#[derive(Clone, Copy, Debug)]
pub struct CpuState {
    pub regs: Regs,
    /// 지금까지 지난 상태 수 (명령 시작 시각 + 그 명령이 이미 쓴 벌점; 명령이 끝나면 기본 사이클이 더해진다).
    pub cyc: u64,
    pub sleeping: bool,
    pub standby: bool,
    pub standby_request: bool,
    /// 마지막 실행에서 인터럽트를 받아들였나.
    pub irq_taken: bool,
    pub irq_pin: bool,
    pub irq_level: u8,
    pub irq_vector: u8,
    pub pending: u32,
    pub insn_count: u64,
    pub exc_count: u64,
    /// CCR: 명령 캐시를 켠 영역 (비트 0-3 CS0-3, 비트 4 DRAM).
    pub ccr: u8,
    pub(crate) cache_miss_last: bool,
    pub(crate) cache_tags: [u16; 256],
    pub(crate) slice_end: u64,
    pub(crate) in_slice: bool,
}

impl CpuState {
    pub const fn new() -> Self {
        CpuState {
            regs: Regs::new(),
            cyc: 0,
            sleeping: false,
            standby: false,
            standby_request: false,
            irq_taken: false,
            irq_pin: false,
            irq_level: 0,
            irq_vector: 0,
            pending: 0,
            insn_count: 0,
            exc_count: 0,
            ccr: 0,
            cache_miss_last: false,
            cache_tags: [0; 256],
            slice_end: 0,
            in_slice: false,
        }
    }
    /// 인터럽트 마스크 (SR 의 I3-I0).
    #[inline]
    pub const fn interrupt_mask(&self) -> u8 {
        ((self.regs.sr & SR_I_MASK) >> SR_I_SHIFT) as u8
    }
}

impl Default for CpuState {
    fn default() -> Self {
        Self::new()
    }
}

// --- 사건 표 ----------------------------------------------------------------

pub(crate) const EV_BSC: usize = 0;
pub(crate) const EV_CMT0: usize = 1; // 2개
pub(crate) const EV_WDT: usize = 3;
pub(crate) const EV_SCI_TX0: usize = 4; // 2개
pub(crate) const EV_SCI_RX0: usize = 6; // 2개
pub(crate) const EV_ADC: usize = 8;
pub(crate) const EV_MTU: usize = 9;
pub(crate) const EV_DMAC: usize = 10;
pub(crate) const EV_HOST0: usize = 11;
/// 보드가 올릴 수 있는 사건 칸 수.
pub const HOST_SLOTS: usize = 8;
/// SH7042 의 둘째 A/D 변환기 (보드 칸 뒤에 둔다: 앞 칸 번호는 그대로)
pub(crate) const EV_ADC1: usize = EV_HOST0 + HOST_SLOTS;
pub(crate) const EV_COUNT: usize = EV_ADC1 + 1;

/// 사건 표: 종류마다 한 칸. 시각이 같으면 올린 차례대로 처리한다.
/// 올라 있는 칸은 비트 표(`mask`)로 들고 있어 훑을 때 올라 있는 것만 본다 (대개 서넛뿐이다).
#[derive(Clone, Copy, Debug)]
pub struct Events {
    mask: u32,
    when: [u64; EV_COUNT],
    seq: [u64; EV_COUNT],
    next_seq: u64,
}

impl Events {
    pub const fn new() -> Self {
        Events { mask: 0, when: [0; EV_COUNT], seq: [0; EV_COUNT], next_seq: 1 }
    }
    /// 올라 있나
    #[inline(always)]
    fn is_on(&self, kind: usize) -> bool {
        (self.mask >> kind) & 1 != 0
    }
    #[inline(always)]
    fn set_on(&mut self, kind: usize, on: bool) {
        if on {
            self.mask |= 1 << kind;
        } else {
            self.mask &= !(1 << kind);
        }
    }
    /// 가장 이른 사건 시각 (없으면 `u64::MAX`).
    #[inline]
    pub fn next_time(&self) -> u64 {
        let mut t = u64::MAX;
        let mut m = self.mask;
        while m != 0 {
            let i = m.trailing_zeros() as usize;
            m &= m - 1;
            if self.when[i] < t {
                t = self.when[i];
            }
        }
        t
    }
    /// 시각이 `now` 이하인 것 중 가장 먼저인 사건 번호.
    #[inline]
    fn due(&self, now: u64) -> Option<usize> {
        let mut best: Option<usize> = None;
        let mut m = self.mask;
        while m != 0 {
            let i = m.trailing_zeros() as usize;
            m &= m - 1;
            if self.when[i] > now {
                continue;
            }
            match best {
                None => best = Some(i),
                Some(b) => {
                    if self.when[i] < self.when[b] || (self.when[i] == self.when[b] && self.seq[i] < self.seq[b]) {
                        best = Some(i);
                    }
                }
            }
        }
        best
    }
}

impl Default for Events {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    // --- 보류 조건 -------------------------------------------------------------

    #[inline]
    pub(crate) fn raise(&mut self, bit: u32) {
        self.cpu.pending |= bit;
    }

    #[inline]
    pub(crate) fn clear_pending(&mut self, bit: u32) {
        self.cpu.pending &= !bit;
    }

    pub(crate) fn reeval_irq(&mut self) {
        if self.cpu.irq_level != 0 && self.cpu.irq_level > self.cpu.interrupt_mask() {
            self.raise(PEND_IRQ);
        } else {
            self.clear_pending(PEND_IRQ);
        }
    }

    /// 인터럽트 컨트롤러가 요청을 올린다. `level` 0 = 요청 없음. `pin` 은 바깥 IRQ 핀 (응답이 조금 더 길다).
    pub(crate) fn cpu_set_irq(&mut self, level: u8, vector: u8, pin: bool) {
        self.cpu.irq_level = level;
        self.cpu.irq_vector = vector;
        self.cpu.irq_pin = pin;
        self.reeval_irq();
    }

    /// NMI 를 건다.
    pub(crate) fn request_nmi(&mut self) {
        self.raise(PEND_NMI);
    }

    /// DMAC 주소 오류 예외를 건다.
    pub(crate) fn request_dma_address_error(&mut self) {
        self.raise(PEND_DMA_ADDR_ERR);
    }

    fn wake_mask(&self) -> u32 {
        if self.cpu.standby {
            PEND_NMI
        } else {
            PEND_NMI | PEND_IRQ | PEND_DMA_ADDR_ERR
        }
    }

    pub(crate) fn set_sr(&mut self, v: u32) {
        self.cpu.regs.sr = v & SR_MASK;
        self.reeval_irq();
    }

    /// 지금 시각 (상태). 명령 실행 중에는 그 명령이 시작한 시각에 이미 쓴 벌점을 더한 값이다.
    #[inline]
    pub fn now(&self) -> u64 {
        self.cpu.cyc
    }

    /// 다른 버스 주인이 `states` 동안 버스를 썼다 (명령 경계에서).
    pub fn stall(&mut self, states: u64) {
        self.cpu.cyc += states;
    }

    /// CCR (명령 캐시 영역) 을 바꾼다.
    pub(crate) fn set_cache_control(&mut self, ccr: u8) {
        let enabled = ccr & 0x1F;
        if enabled == self.cpu.ccr {
            return;
        }
        if enabled & !self.cpu.ccr != 0 {
            self.cpu.cache_miss_last = false;
        }
        self.cpu.ccr = enabled;
    }

    // --- 명령 캐시 시간 모델 (7장) -------------------------------------------------

    fn cache_covers(&self, pc: u32) -> bool {
        let area = if pc < 0x0100_0000 { (pc >> 22) & 3 } else { 4 };
        (self.cpu.ccr >> area) & 1 != 0
    }

    /// 캐시가 켜진 영역의 4바이트 줄: 적중은 공짜, 실패는 채우기 + 한 상태 (연속 실패는 그 한 상태 없음).
    /// 실패 뒤 첫 적중은 실패로 친다 (7.4.3, 7.4.4).
    fn fetch_line_cached(&mut self, pc: u32, cls: u8) {
        let entry = ((pc >> 2) & 0xFF) as usize;
        let tag = (((pc >> 10) & 0x7FFF) | 0x8000) as u16;
        if self.cpu.cache_tags[entry] == tag {
            if self.cpu.cache_miss_last {
                self.cpu.cache_miss_last = false;
                self.cpu.cyc += self.bus.fetch_cycles(pc, cls) as u64;
            }
            return;
        }
        self.cpu.cache_tags[entry] = tag;
        let c = self.bus.fetch_cycles(pc, cls) + if self.cpu.cache_miss_last { 0 } else { 1 };
        self.cpu.cyc += c as u64;
        self.cpu.cache_miss_last = true;
    }

    /// 바깥 버스 종류 `cls` 의 줄 하나를 가져오는 비용.
    pub(crate) fn fetch_line(&mut self, pc: u32, cls: u8) {
        let pc = pc & !3;
        if self.bus.cacheable(cls) && self.cache_covers(pc) {
            self.fetch_line_cached(pc, cls);
        } else {
            let c = self.bus.fetch_cycles(pc, cls);
            self.cpu.cyc += c.saturating_sub(2) as u64;
        }
    }

    /// 줄의 두 번째 낱말로 뛰어 들어올 때의 비용.
    pub(crate) fn fetch_line_at(&mut self, pc: u32) {
        let at = self.attr_of(pc);
        if self.bus.external(at) {
            self.fetch_line(pc, at & A_CLASS_MASK);
        }
    }

    /// PC 기준 읽기는 명령 캐시 태그와 버스 기록을 같이 쓴다 (적중이면 바깥 거래가 없다).
    pub(crate) fn cache_pc_read(&mut self, a: u32, at: u8) -> bool {
        if !self.bus.external(at) || !self.bus.cacheable(at) || !self.cache_covers(a) {
            return false;
        }
        self.fetch_line_cached(a & !3, at & A_CLASS_MASK);
        true
    }

    /// 분기: 홀수 주소는 주소 오류를 걸고, 줄의 두 번째 낱말이면 그 줄 값을 낸다.
    pub(crate) fn jump(&mut self, pc: u32) {
        let mut pc = pc;
        if pc & 1 != 0 {
            self.raise(PEND_ADDR_ERR);
            pc &= !1;
        }
        self.cpu.regs.pc = pc;
        if pc & 2 != 0 {
            self.fetch_line_at(pc);
        }
    }

    // --- 리셋·예외 -------------------------------------------------------------

    /// CPU 만 리셋한다: PC 와 SP 를 벡터 0, 1 에서 읽고 VBR = 0, I = 15.
    pub fn cpu_reset(&mut self, host: &mut dyn Host) {
        self.cpu.regs = Regs::new();
        self.cpu.regs.pc = self.bus_read32(host, 0);
        self.cpu.regs.r[15] = self.bus_read32(host, 4);
        self.cpu.sleeping = false;
        self.cpu.standby = false;
        self.cpu.irq_taken = false;
        self.cpu.pending = 0;
        self.cpu.ccr = 0;
        self.cpu.cache_miss_last = false;
        self.cpu.cache_tags = [0; 256];
        self.bus.close_dram_row();
        self.reeval_irq();
    }

    pub(crate) fn push32<H: Host>(&mut self, host: &mut H, v: u32) {
        let sp = self.cpu.regs.r[15].wrapping_sub(4);
        self.cpu.regs.r[15] = sp;
        self.wr32(host, sp, v);
    }

    pub(crate) fn pop32<H: Host>(&mut self, host: &mut H) -> u32 {
        let sp = self.cpu.regs.r[15];
        let v = self.rd32(host, sp, false);
        self.cpu.regs.r[15] = sp.wrapping_add(4);
        v
    }

    /// 예외 시작: SR 과 PC 를 쌓고, 마스크(0 이상이면)를 바꾸고, 벡터 표에서 새 PC 를 읽는다.
    pub(crate) fn enter_exception<H: Host>(&mut self, host: &mut H, vector: u8, push_pc: u32, new_mask: i32) {
        self.cpu.exc_count += 1;
        let sr = self.cpu.regs.sr;
        self.push32(host, sr);
        self.push32(host, push_pc);
        if new_mask >= 0 {
            self.cpu.regs.sr = (self.cpu.regs.sr & !SR_I_MASK) | ((new_mask as u32) << SR_I_SHIFT);
        }
        let va = self.cpu.regs.vbr.wrapping_add(vector as u32 * 4);
        self.cpu.regs.pc = self.rd32(host, va, false);
        self.reeval_irq();
    }

    /// 명령 경계에서 보류 조건을 처리한다 (표 5.1 의 차례).
    pub(crate) fn service_pending<H: Host>(&mut self, host: &mut H) {
        self.clear_pending(PEND_SLEEP);
        if self.cpu.pending & PEND_DMA != 0 {
            self.clear_pending(PEND_DMA);
            self.dmac_serve_modules(host);
        }
        let pc = self.cpu.regs.pc;
        if self.cpu.pending & PEND_ADDR_ERR != 0 {
            self.clear_pending(PEND_ADDR_ERR);
            self.enter_exception(host, VEC_CPU_ADDR_ERR, pc, -1);
            self.cpu.cyc += EXC_STATES as u64;
            return;
        }
        if self.cpu.pending & PEND_DMA_ADDR_ERR != 0 {
            self.clear_pending(PEND_DMA_ADDR_ERR);
            self.cpu.sleeping = false;
            self.enter_exception(host, VEC_DMA_ADDR_ERR, pc, -1);
            self.cpu.cyc += EXC_STATES as u64;
            return;
        }
        if self.cpu.pending & PEND_DEFER != 0 {
            // 인터럽트를 막는 명령 다음 명령은 꼭 실행한다 (표 5.9): 이 경계만 건너뛴다.
            self.clear_pending(PEND_DEFER);
            return;
        }
        if self.cpu.pending & PEND_NMI != 0 {
            self.clear_pending(PEND_NMI);
            self.cpu.sleeping = false;
            self.cpu.standby = false;
            self.cpu.irq_taken = true;
            self.enter_exception(host, VEC_NMI, pc, 15);
            self.cpu.cyc += IRQ_STATES as u64;
            return;
        }
        if self.cpu.pending & PEND_IRQ != 0 && !self.cpu.standby {
            self.cpu.sleeping = false;
            self.cpu.irq_taken = true;
            let vector = self.cpu.irq_vector;
            let level = self.cpu.irq_level as i32;
            let pin = self.cpu.irq_pin;
            self.enter_exception(host, vector, pc, level); // 마스크 := 수준 이 요청을 내린다
            self.cpu.cyc += (IRQ_STATES + if pin { IRQ_PIN_EXTRA } else { 0 }) as u64;
            self.irq_acknowledged(vector);
        }
    }

    // --- 실행 반복 -------------------------------------------------------------

    /// 명령 하나(또는 보류 예외 하나, 잠자는 중이면 쉬기)를 실행한다. 쓴 상태 수를 돌려준다.
    pub fn step<H: Host>(&mut self, host: &mut H) -> u32 {
        self.cpu.irq_taken = false;
        let start = self.cpu.cyc;
        self.reeval_irq();
        if self.cpu.sleeping {
            if self.cpu.pending & self.wake_mask() == 0 {
                self.cpu.cyc += 1;
                return 1;
            }
            self.service_pending(host);
        } else {
            self.exec_one(host);
            if self.cpu.pending != 0 {
                self.service_pending(host);
            }
        }
        (self.cpu.cyc - start) as u32
    }

    /// CPU 만 `limit` 시각 이상이 될 때까지 돌린다 (사건은 건드리지 않는다).
    fn cpu_run_until<H: Host>(&mut self, host: &mut H, limit: u64) {
        self.cpu.irq_taken = false;
        self.cpu.slice_end = limit;
        self.cpu.in_slice = true;
        loop {
            self.exec_one(host);
            if self.cpu.pending != 0 {
                self.service_pending(host);
            }
            if self.cpu.cyc >= self.cpu.slice_end || self.cpu.sleeping {
                break;
            }
        }
        self.cpu.in_slice = false;
    }

    /// 명령 경계에서 곧바로 보류 예외를 받아들인다 (사건 처리 뒤에 부른다). 쓴 상태 수.
    pub fn poll<H: Host>(&mut self, host: &mut H) -> u64 {
        self.reeval_irq();
        if self.cpu.pending & (PEND_ADDR_ERR | PEND_DMA_ADDR_ERR | PEND_DEFER | PEND_NMI | PEND_IRQ | PEND_DMA) == 0 {
            return 0;
        }
        if self.cpu.sleeping && self.cpu.pending & (self.wake_mask() | PEND_DMA) == 0 {
            return 0;
        }
        let before = self.cpu.cyc;
        self.service_pending(host);
        self.cpu.cyc - before
    }

    /// 칩 전체를 `clocks` 상태 이상 돌린다: 사건과 CPU 를 번갈아 처리한다. 실제 지난 상태 수를 돌려준다.
    /// 다음 사건 시각에서 조각이 끝나므로, 장치는 사건 시각 뒤 첫 명령 경계에서 처리된다.
    pub fn run<H: Host>(&mut self, host: &mut H, clocks: u64) -> u64 {
        let start = self.cpu.cyc;
        let end = start.saturating_add(clocks);
        while self.cpu.cyc < end {
            self.run_due(host);
            self.poll(host);
            let next = self.ev.next_time().min(end);
            let now = self.cpu.cyc;
            let limit = if next > now { next } else { now + 1 };
            if self.cpu.sleeping && self.cpu.pending & self.wake_mask() == 0 {
                self.cpu.cyc = limit;
                continue;
            }
            self.cpu_run_until(host, limit);
        }
        self.cpu.cyc - start
    }

    // --- 사건 ------------------------------------------------------------------

    /// `kind` 사건을 절대 시각 `when` 에 올린다. 이미 올라 있으면 덮어쓴다(새로 올린 것으로 친다).
    pub(crate) fn schedule_event(&mut self, kind: usize, when: u64) {
        let before = self.ev.next_time();
        self.ev.set_on(kind, true);
        self.ev.when[kind] = when;
        self.ev.seq[kind] = self.ev.next_seq;
        self.ev.next_seq += 1;
        if when < before && self.cpu.in_slice && !self.cpu.sleeping {
            let now = self.cpu.cyc;
            let new_end = when.max(now);
            if new_end < self.cpu.slice_end {
                self.cpu.slice_end = new_end;
            }
        }
    }

    pub(crate) fn cancel_event(&mut self, kind: usize) {
        self.ev.set_on(kind, false);
    }

    /// 보드의 사건을 절대 상태 시각 `when` 에 올린다 (`slot` 0..8). 같은 칸에 이미 있으면 덮어쓴다.
    /// 시각이 되면 [`Host::on_event`] 를 부른다.
    pub fn schedule_host_event(&mut self, slot: usize, when: u64) {
        if slot < HOST_SLOTS {
            self.cancel_event(EV_HOST0 + slot);
            self.schedule_event(EV_HOST0 + slot, when);
        }
    }

    /// 올려 둔 보드 사건을 취소한다.
    pub fn cancel_host_event(&mut self, slot: usize) {
        if slot < HOST_SLOTS {
            self.cancel_event(EV_HOST0 + slot);
        }
    }

    /// 보드 사건 칸이 올라 있나.
    pub fn host_event_pending(&self, slot: usize) -> bool {
        slot < HOST_SLOTS && self.ev.is_on(EV_HOST0 + slot)
    }

    /// 가장 이른 사건 시각.
    pub fn next_event_time(&self) -> u64 {
        self.ev.next_time()
    }

    /// 시각이 지난 사건을 시각 순으로 모두 처리한다.
    pub fn run_due<H: Host>(&mut self, host: &mut H) {
        let now = self.cpu.cyc;
        while let Some(k) = self.ev.due(now) {
            self.ev.set_on(k, false);
            let when = self.ev.when[k];
            self.fire_event(host, k, when, now);
            self.apply_pins(host);
        }
    }

    fn fire_event(&mut self, host: &mut dyn Host, kind: usize, when: u64, now: u64) {
        match kind {
            EV_BSC if self.paged => self.bsc34_event(now),
            EV_BSC => self.bsc_event(when),
            1 | 2 => self.cmt_event(kind - EV_CMT0, now),
            EV_WDT => self.wdt_event(host, now),
            4 | 5 => self.sci_event(host, kind - EV_SCI_TX0, now),
            6 | 7 => self.sci_event(host, kind - EV_SCI_RX0, now),
            EV_ADC => self.adc_event(host, 0, now),
            EV_ADC1 => self.adc_event(host, 1, now),
            EV_MTU if self.paged => self.itu_event(now),
            EV_MTU => self.mtu_event_host(host, now),
            EV_DMAC if self.paged => self.dmac34_event(host),
            EV_DMAC => self.dmac_event(host),
            _ => host.on_event((kind - EV_HOST0) as u8, when, now),
        }
    }
}

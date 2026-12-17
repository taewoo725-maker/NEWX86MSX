// made in Kim.T.W. 수정일 : 2026-12-10
//! CPU 상태, 예외, 실행 반복, 사건 표 (원본 `cpu.cpp`, `common/core.hpp`, `common/sched.hpp`).

use super::{Host, H8500};

// 상태 레지스터(SR) 비트.
pub const SR_C: u16 = 1 << 0;
pub const SR_V: u16 = 1 << 1;
pub const SR_Z: u16 = 1 << 2;
pub const SR_N: u16 = 1 << 3;
pub const SR_CCR_MASK: u16 = 0x000F;
pub const SR_MASK_SHIFT: u16 = 8;
pub const SR_MASK_BITS: u16 = 0x0700;
pub const SR_T: u16 = 1 << 15;
pub const SR_MASK: u16 = 0x870F;

// 예외 벡터 번호.
pub const VEC_RESET: u8 = 0;
pub const VEC_INVALID_INSN: u8 = 2;
pub const VEC_ZERO_DIVIDE: u8 = 3;
pub const VEC_TRAP_VS: u8 = 4;
pub const VEC_ADDRESS_ERROR: u8 = 8;
pub const VEC_TRACE: u8 = 9;
pub const VEC_NMI: u8 = 11;
pub const VEC_TRAPA_BASE: u8 = 16;

// 보류 조건 비트.
pub const PEND_ADDR_ERR: u32 = 1 << 0;
pub const PEND_DEFER: u32 = 1 << 1;
pub const PEND_TRACE: u32 = 1 << 2;
pub const PEND_NMI: u32 = 1 << 3;
pub const PEND_IRQ: u32 = 1 << 4;
pub const PEND_SLEEP: u32 = 1 << 5;
pub const PEND_BREAK: u32 = 1 << 6;

pub const IRQ_STATES_MIN: u32 = 18;
pub const IRQ_STATES_MAX: u32 = 23;
pub const EXC_STATES_MIN: u32 = 16;
pub const EXC_STATES_MAX: u32 = 21;
pub const SLEEP_IDLE_STATES: u32 = 2;
const MAX_SLICE: u64 = 1 << 24;

/// 레지스터.
#[derive(Clone, Copy, Debug)]
pub struct Regs {
    /// R0-R7 (R6 = FP, R7 = SP)
    pub r: [u16; 8],
    pub pc: u16,
    pub sr: u16,
    /// 코드 페이지
    pub cp: u8,
    /// 데이터 페이지
    pub dp: u8,
    /// 확장 페이지
    pub ep: u8,
    /// 스택 페이지
    pub tp: u8,
    /// 베이스 레지스터 (@aa:8 의 위쪽 바이트)
    pub br: u8,
}

impl Regs {
    pub const fn new() -> Self {
        Regs { r: [0; 8], pc: 0, sr: SR_MASK_BITS, cp: 0, dp: 0, ep: 0, tp: 0, br: 0 }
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
    /// 지금까지 지난 상태 수 (명령 시작 시각; 명령이 끝나면 늘어난다).
    pub cycles: u64,
    pub max_mode: bool,
    pub sleeping: bool,
    /// 마지막 실행에서 인터럽트를 받아들였나.
    pub irq_taken: bool,
    pub irq_level: u8,
    pub irq_vector: u8,
    /// 마지막 피연산자 접근 칸의 속성 (버스 종류 + 대기 상태).
    pub last_attr: u8,
    pub pending: u32,
    mask_changed: bool,
    mask_effective_at: u64,
    deferred_boundary: u64,
    slice_end: u64,
    in_slice: bool,
    cut: bool,
    stop_on: bool,
    stop_addr: u32,
    stop_hit: bool,
    pub insn_count: u64,
    pub exc_count: u64,
    pub fault_count: u64,
}

impl CpuState {
    pub const fn new() -> Self {
        CpuState {
            regs: Regs::new(),
            cycles: 0,
            max_mode: false,
            sleeping: false,
            irq_taken: false,
            irq_level: 0,
            irq_vector: 0,
            last_attr: 0,
            pending: 0,
            mask_changed: false,
            mask_effective_at: 0,
            deferred_boundary: u64::MAX,
            slice_end: 0,
            in_slice: false,
            cut: false,
            stop_on: false,
            stop_addr: 0,
            stop_hit: false,
            insn_count: 0,
            exc_count: 0,
            fault_count: 0,
        }
    }
    /// 인터럽트 마스크 (SR 의 I2-I0).
    #[inline]
    pub const fn interrupt_mask(&self) -> u8 {
        ((self.regs.sr & SR_MASK_BITS) >> SR_MASK_SHIFT) as u8
    }
}

impl Default for CpuState {
    fn default() -> Self {
        Self::new()
    }
}

// --- 사건 표 ----------------------------------------------------------------

pub(crate) const EV_FRT0: usize = 0; // 3개
pub(crate) const EV_TMR: usize = 3;
pub(crate) const EV_WDT: usize = 4;
pub(crate) const EV_SCI_TX0: usize = 5; // 2개
pub(crate) const EV_SCI_RX0: usize = 7; // 2개
pub(crate) const EV_ADC: usize = 9;
pub(crate) const EV_PWM: usize = 10;
pub(crate) const EV_HOST0: usize = 11;
pub(crate) const HOST_SLOTS: usize = 4;
pub(crate) const EV_COUNT: usize = EV_HOST0 + HOST_SLOTS;

/// 사건 표: 종류마다 한 칸. 시각이 같으면 올린 차례대로 처리한다.
#[derive(Clone, Copy, Debug)]
pub struct Events {
    on: [bool; EV_COUNT],
    when: [u64; EV_COUNT],
    seq: [u64; EV_COUNT],
    next_seq: u64,
}

impl Events {
    pub const fn new() -> Self {
        Events { on: [false; EV_COUNT], when: [0; EV_COUNT], seq: [0; EV_COUNT], next_seq: 1 }
    }
    /// 가장 이른 사건 시각 (없으면 `u64::MAX`).
    pub fn next_time(&self) -> u64 {
        let mut t = u64::MAX;
        let mut i = 0;
        while i < EV_COUNT {
            if self.on[i] && self.when[i] < t {
                t = self.when[i];
            }
            i += 1;
        }
        t
    }
    /// 시각이 `now` 이하인 것 중 가장 먼저인 사건 번호.
    fn due(&self, now: u64) -> Option<usize> {
        let mut best: Option<usize> = None;
        for i in 0..EV_COUNT {
            if !self.on[i] || self.when[i] > now {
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

impl H8500 {
    // --- 보류 조건 -------------------------------------------------------------

    #[inline]
    pub(crate) fn raise(&mut self, bit: u32) {
        self.cpu.pending |= bit;
    }

    #[inline]
    pub(crate) fn clear_pending(&mut self, bit: u32) {
        self.cpu.pending &= !bit;
    }

    fn reeval_irq(&mut self) {
        if self.cpu.irq_level != 0 && self.cpu.irq_level > self.cpu.interrupt_mask() {
            self.raise(PEND_IRQ);
        } else {
            self.clear_pending(PEND_IRQ);
        }
    }

    fn reeval_trace(&mut self) {
        if self.cpu.regs.sr & SR_T != 0 {
            self.raise(PEND_TRACE);
        } else {
            self.clear_pending(PEND_TRACE);
        }
    }

    /// 인터럽트 컨트롤러가 요청을 올린다. `level` 0 = 요청 없음 (수준 감지).
    pub fn cpu_set_irq(&mut self, level: u8, vector: u8) {
        self.cpu.irq_level = level;
        self.cpu.irq_vector = vector;
        self.reeval_irq();
    }

    /// NMI 를 건다.
    pub fn request_nmi(&mut self) {
        self.raise(PEND_NMI);
    }

    /// 지금 도는 조각을 현재 명령 뒤에서 끝낸다 (DTC 가 명령 사이에 일하도록).
    pub fn request_break(&mut self) {
        self.raise(PEND_BREAK);
    }

    /// 주소 오류·추적·NMI 가 다음 경계를 기다리는가.
    pub fn exception_pending(&self) -> bool {
        self.cpu.pending & (PEND_ADDR_ERR | PEND_TRACE | PEND_NMI) != 0
    }

    pub fn discard_pending_exceptions(&mut self) {
        self.clear_pending(PEND_ADDR_ERR | PEND_TRACE | PEND_DEFER);
    }

    pub fn set_sleeping(&mut self, s: bool) {
        self.cpu.sleeping = s;
    }

    /// 지금 시각 (상태). 명령 실행 중에는 그 명령이 시작한 시각이다.
    #[inline]
    pub fn now(&self) -> u64 {
        self.cpu.cycles
    }

    /// 다른 버스 주인이 `states` 동안 버스를 썼다 (명령 경계에서).
    pub fn stall(&mut self, states: u64) {
        self.cpu.cycles += states;
    }

    /// 돌고 있는 조각을 `at` 이후 첫 명령 경계에서 끝낸다.
    pub fn cut_slice(&mut self, at: u64) {
        if self.cpu.sleeping || !self.cpu.in_slice {
            return;
        }
        let now = self.cpu.cycles;
        let new_end = at.max(now);
        if new_end < self.cpu.slice_end {
            self.cpu.slice_end = new_end;
            self.cpu.cut = true;
        }
    }

    #[inline]
    pub fn max_mode(&self) -> bool {
        self.cpu.max_mode
    }

    // --- 주소 도우미 -----------------------------------------------------------

    #[inline]
    pub(crate) fn code_addr(&self, a: u16) -> u32 {
        if self.cpu.max_mode {
            ((self.cpu.regs.cp as u32) << 16) | a as u32
        } else {
            a as u32
        }
    }

    #[inline]
    pub(crate) fn stack_addr(&self, a: u16) -> u32 {
        if self.cpu.max_mode {
            ((self.cpu.regs.tp as u32) << 16) | a as u32
        } else {
            a as u32
        }
    }

    #[inline]
    pub(crate) fn data_addr(&self, reg: usize, a: u16) -> u32 {
        if !self.cpu.max_mode {
            return a as u32;
        }
        let r = &self.cpu.regs;
        let page = if reg < 4 {
            r.dp
        } else if reg < 6 {
            r.ep
        } else {
            r.tp
        };
        ((page as u32) << 16) | a as u32
    }

    #[inline]
    pub(crate) fn abs16_addr(&self, a: u16) -> u32 {
        if self.cpu.max_mode {
            ((self.cpu.regs.dp as u32) << 16) | a as u32
        } else {
            a as u32
        }
    }

    #[inline]
    pub(crate) fn abs8_addr(&self, a: u8) -> u32 {
        ((self.cpu.regs.br as u32) << 8) | a as u32
    }

    pub(crate) fn push16(&mut self, host: &mut dyn Host, v: u16) {
        let sp = self.cpu.regs.r[7].wrapping_sub(2);
        self.cpu.regs.r[7] = sp;
        let a = self.stack_addr(sp);
        self.mem_write16(host, a, v as u32);
    }

    pub(crate) fn pop16(&mut self, host: &mut dyn Host) -> u16 {
        let a = self.stack_addr(self.cpu.regs.r[7]);
        let v = self.mem_read16(host, a) as u16;
        self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_add(2);
        v
    }

    // --- 제어 레지스터 ---------------------------------------------------------

    /// 제어 레지스터 읽기. 설명서는 SR 을 워드, 나머지를 바이트로만 쓰게 하지만 펌웨어는 워드 꼴도 쓴다.
    /// 바이트 레지스터의 워드 읽기는 양쪽 절반에 같은 값, EP 의 워드 꼴은 EP:DP 쌍이다.
    pub(crate) fn read_cr(&self, cr: u8, word: bool) -> u32 {
        let r = &self.cpu.regs;
        if word {
            return match cr {
                0 | 1 => r.sr as u32,
                3 => r.br as u32 * 0x0101,
                4 => ((r.ep as u32) << 8) | r.dp as u32,
                5 => r.dp as u32 * 0x0101,
                7 => r.tp as u32 * 0x0101,
                _ => 0,
            };
        }
        match cr {
            0 | 1 => (r.sr & 0xFF) as u32,
            3 => r.br as u32,
            4 => r.ep as u32,
            5 => r.dp as u32,
            7 => r.tp as u32,
            _ => 0,
        }
    }

    pub(crate) fn set_sr(&mut self, v: u16) {
        let old = self.cpu.regs.sr;
        self.cpu.regs.sr = v & SR_MASK;
        if (old ^ self.cpu.regs.sr) & SR_MASK_BITS != 0 {
            self.cpu.mask_changed = true;
        }
        self.reeval_irq();
        self.reeval_trace();
    }

    pub(crate) fn write_cr(&mut self, cr: u8, v: u32, word: bool) {
        if word {
            match cr {
                0 | 1 => self.set_sr(v as u16),
                3 => self.cpu.regs.br = v as u8,
                4 => {
                    self.cpu.regs.ep = (v >> 8) as u8;
                    self.cpu.regs.dp = v as u8;
                }
                5 => self.cpu.regs.dp = v as u8,
                7 => self.cpu.regs.tp = v as u8,
                _ => {}
            }
            return;
        }
        match cr {
            0 | 1 => self.cpu.regs.sr = (self.cpu.regs.sr & 0xFF00) | (v as u16 & SR_CCR_MASK),
            3 => self.cpu.regs.br = v as u8,
            4 => self.cpu.regs.ep = v as u8,
            5 => self.cpu.regs.dp = v as u8,
            7 => self.cpu.regs.tp = v as u8,
            _ => {}
        }
    }

    // --- 리셋·예외 -------------------------------------------------------------

    /// CPU 만 리셋한다: T=0, I=7, 벡터 0 에서 PC(와 CP)를 읽는다.
    pub fn cpu_reset(&mut self, host: &mut dyn Host) {
        self.cpu.max_mode = self.cfg.max_mode();
        self.cpu.regs.sr = (self.cpu.regs.sr & !SR_T & SR_MASK) | SR_MASK_BITS;
        self.cpu.sleeping = false;
        self.cpu.irq_taken = false;
        self.cpu.pending = 0;
        if self.cpu.max_mode {
            self.cpu.regs.cp = self.bus_read8(host, 1);
            self.cpu.regs.pc = self.bus_read16(host, 2);
        } else {
            self.cpu.regs.pc = self.bus_read16(host, 0);
        }
        self.reeval_irq();
    }

    pub(crate) fn exception_states(&self) -> u32 {
        if self.cpu.max_mode {
            EXC_STATES_MAX
        } else {
            EXC_STATES_MIN
        }
    }

    fn irq_states(&self) -> u32 {
        if self.cpu.max_mode {
            IRQ_STATES_MAX
        } else {
            IRQ_STATES_MIN
        }
    }

    /// 예외 시작: PC, (최대 모드면 CP), SR 을 쌓고 벡터에서 새 PC 를 읽는다. `new_mask` < 0 이면 마스크는 그대로(고장 예외).
    pub(crate) fn enter_exception(&mut self, host: &mut dyn Host, vector: u8, push_pc: u16, new_mask: i32) {
        self.cpu.exc_count += 1;
        if new_mask < 0 {
            self.cpu.fault_count += 1;
        }
        self.push16(host, push_pc);
        if self.cpu.max_mode {
            let cp = self.cpu.regs.cp as u16;
            self.push16(host, cp);
        }
        let sr = self.cpu.regs.sr;
        self.push16(host, sr);
        self.cpu.regs.sr &= !SR_T;
        if new_mask >= 0 {
            self.cpu.regs.sr = (self.cpu.regs.sr & !SR_MASK_BITS) | ((new_mask as u16) << SR_MASK_SHIFT);
        }
        if self.cpu.max_mode {
            let va = vector as u32 * 4;
            self.cpu.regs.cp = self.bus_read8(host, va + 1);
            self.cpu.regs.pc = self.bus_read16(host, va + 2);
        } else {
            self.cpu.regs.pc = self.bus_read16(host, vector as u32 * 2);
        }
        self.cpu.sleeping = false;
        self.reeval_irq();
        self.reeval_trace();
    }

    /// 명령 경계에서 보류 조건을 처리한다 (표 3-1 의 차례).
    fn service_pending(&mut self, host: &mut dyn Host) {
        self.clear_pending(PEND_SLEEP);
        self.clear_pending(PEND_BREAK);
        let pc = self.cpu.regs.pc;
        if self.cpu.pending & PEND_ADDR_ERR != 0 {
            self.clear_pending(PEND_ADDR_ERR);
            self.enter_exception(host, VEC_ADDRESS_ERROR, pc, -1);
            self.cpu.cycles += self.exception_states() as u64;
            return;
        }
        if self.cpu.pending & PEND_DEFER != 0 {
            // LDC/ANDC/ORC/XORC/RTE 다음 명령은 꼭 실행한다. 새 마스크는 3상태 뒤부터 듣는다.
            self.clear_pending(PEND_DEFER);
            if self.cpu.mask_changed {
                self.cpu.mask_effective_at = self.cpu.cycles + 3;
            }
            self.cpu.mask_changed = false;
            self.cpu.deferred_boundary = self.cpu.cycles;
            return;
        }
        if self.cpu.cycles == self.cpu.deferred_boundary {
            return;
        }
        if self.cpu.cycles < self.cpu.mask_effective_at {
            return;
        }
        if self.cpu.pending & PEND_TRACE != 0 {
            self.enter_exception(host, VEC_TRACE, pc, -1);
            self.cpu.cycles += self.exception_states() as u64;
            return;
        }
        if self.cpu.pending & PEND_NMI != 0 {
            self.clear_pending(PEND_NMI);
            self.cpu.irq_taken = true;
            self.enter_exception(host, VEC_NMI, pc, 7);
            self.cpu.cycles += self.irq_states() as u64;
            return;
        }
        if self.cpu.pending & PEND_IRQ != 0 {
            self.cpu.irq_taken = true;
            let vector = self.cpu.irq_vector;
            let level = self.cpu.irq_level as i32;
            self.enter_exception(host, vector, pc, level);
            self.cpu.cycles += self.irq_states() as u64;
            self.irq_acknowledged(vector);
        }
    }

    // --- 실행 반복 -------------------------------------------------------------

    fn run_slice(&mut self, host: &mut dyn Host, slice: u64) -> u64 {
        let start = self.cpu.cycles;
        self.reeval_trace();
        self.reeval_irq();
        self.cpu.slice_end = start + slice;
        self.cpu.in_slice = true;
        if self.cpu.sleeping {
            if self.cpu.pending & (PEND_NMI | PEND_IRQ) == 0 {
                self.cpu.cycles += slice;
            } else if start < self.cpu.mask_effective_at {
                let left = self.cpu.mask_effective_at - start;
                self.cpu.cycles += left.min(slice.max(1)).max(1);
            } else {
                self.service_pending(host);
            }
        } else {
            loop {
                if self.cpu.stop_on && self.code_addr(self.cpu.regs.pc) & self.cfg.addr_mask() == self.cpu.stop_addr {
                    self.cpu.stop_hit = true;
                    let now = self.cpu.cycles;
                    self.cut_slice(now);
                    break;
                }
                self.exec_one(host);
                if !(self.cpu.cycles < self.cpu.slice_end && self.cpu.pending == 0) {
                    break;
                }
            }
            if self.cpu.pending != 0 {
                self.service_pending(host);
            }
        }
        self.cpu.in_slice = false;
        self.cpu.cycles - start
    }

    /// 명령 하나(또는 보류 예외 하나, 잠자는 중이면 쉬기)를 실행한다. 쓴 상태 수를 돌려준다.
    pub fn step(&mut self, host: &mut dyn Host) -> u32 {
        self.cpu.irq_taken = false;
        if self.cpu.sleeping && self.cpu.pending & (PEND_NMI | PEND_IRQ) == 0 {
            self.cpu.cycles += SLEEP_IDLE_STATES as u64;
            return SLEEP_IDLE_STATES;
        }
        self.run_slice(host, 0) as u32
    }

    /// CPU 만 `states` 상태 이상 돌린다 (사건은 건드리지 않음). 쓴 상태 수를 돌려준다.
    pub fn cpu_run(&mut self, host: &mut dyn Host, states: u64) -> u64 {
        self.cpu.irq_taken = false;
        let mut used = 0u64;
        while used < states {
            let slice = (states - used).min(MAX_SLICE);
            if self.cpu.sleeping && self.cpu.pending & (PEND_NMI | PEND_IRQ) == 0 {
                self.cpu.cycles += slice;
                used += slice;
                continue;
            }
            used += self.run_slice(host, slice);
            if self.cpu.cut {
                self.cpu.cut = false;
                break;
            }
        }
        used
    }

    /// 명령 경계에서 곧바로 보류 예외를 받아들인다 (사건 처리 뒤에 부른다). 쓴 상태 수.
    pub fn poll(&mut self, host: &mut dyn Host) -> u64 {
        self.reeval_trace();
        self.reeval_irq();
        if self.cpu.pending & (PEND_ADDR_ERR | PEND_DEFER | PEND_TRACE | PEND_NMI | PEND_IRQ) == 0 {
            return 0;
        }
        let before = self.cpu.cycles;
        self.service_pending(host);
        self.cpu.cycles - before
    }

    /// 칩 전체를 `states` 상태 이상 돌린다: 사건·DTC·CPU 를 번갈아 처리한다. 실제 지난 상태 수를 돌려준다.
    pub fn run(&mut self, host: &mut dyn Host, states: u64) -> u64 {
        self.run_impl(host, states, None)
    }

    /// `run` 과 같되 `address` 의 명령을 실행하기 직전에 멈춘다 ([`H8500::stopped_at_address`]).
    pub fn run_until(&mut self, host: &mut dyn Host, states: u64, address: u32) -> u64 {
        self.run_impl(host, states, Some(address))
    }

    /// 마지막 `run_until` 이 주소에서 멈췄나.
    pub fn stopped_at_address(&self) -> bool {
        self.cpu.stop_hit
    }

    fn run_impl(&mut self, host: &mut dyn Host, states: u64, stop: Option<u32>) -> u64 {
        let start = self.cpu.cycles;
        let end = start + states;
        self.cpu.stop_hit = false;
        if let Some(a) = stop {
            self.cpu.stop_on = true;
            self.cpu.stop_addr = a & self.cfg.addr_mask();
        }
        while self.cpu.cycles < end {
            self.run_due(host);
            self.dtc_service(host);
            self.poll(host);
            let next = self.ev.next_time().min(end);
            let now = self.cpu.cycles;
            let want = if next > now { next - now } else { 1 };
            self.cpu_run(host, want);
            if stop.is_some() && self.cpu.stop_hit {
                break;
            }
        }
        self.cpu.stop_on = false;
        self.run_due(host);
        self.dtc_service(host);
        self.poll(host);
        self.cpu.cycles - start
    }

    // --- 사건 ------------------------------------------------------------------

    /// `kind` 사건을 절대 시각 `when` 에 올린다. 이미 올라 있으면 덮어쓴다(새로 올린 것으로 친다).
    pub(crate) fn schedule_event(&mut self, kind: usize, when: u64) {
        let before = self.ev.next_time();
        self.ev.on[kind] = true;
        self.ev.when[kind] = when;
        self.ev.seq[kind] = self.ev.next_seq;
        self.ev.next_seq += 1;
        if when < before {
            self.cut_slice(when);
        }
    }

    pub(crate) fn cancel_event(&mut self, kind: usize) {
        self.ev.on[kind] = false;
    }

    #[allow(dead_code)]
    pub(crate) fn event_pending(&self, kind: usize) -> bool {
        self.ev.on[kind]
    }

    /// 가장 이른 사건 시각.
    pub fn next_event_time(&self) -> u64 {
        self.ev.next_time()
    }

    /// 시각이 지난 사건을 시각 순으로 모두 처리한다.
    pub fn run_due(&mut self, host: &mut dyn Host) {
        let now = self.cpu.cycles;
        while let Some(k) = self.ev.due(now) {
            self.ev.on[k] = false;
            let when = self.ev.when[k];
            self.fire_event(host, k, when, now);
            self.apply_pins(host);
        }
    }

    fn fire_event(&mut self, host: &mut dyn Host, kind: usize, when: u64, now: u64) {
        match kind {
            0..=2 => self.frt_event(kind, when, now),
            EV_TMR => self.tmr_event(when, now),
            EV_WDT => self.wdt_event(host, when, now),
            5 | 6 => self.sci_tx_event(host, kind - EV_SCI_TX0, when, now),
            7 | 8 => self.sci_rx_event(host, kind - EV_SCI_RX0, when, now),
            EV_ADC => self.adc_event(host, when, now),
            EV_PWM => self.pwm570_event_host(host, when, now),
            _ => host.on_event((kind - EV_HOST0) as u8, when, now),
        }
    }
}

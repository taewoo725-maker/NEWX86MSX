// made in Kim.T.W. 수정일 : 2026-12-13
//! 주소 공간 칸 속성, 버스 종류별 시간표, 버스 읽기·쓰기 (원본 `bus.hpp`, `common/pagedbus.hpp`).
//!
//! 128바이트 칸마다 "버스 종류(4비트) · 칸 종류 · 실행 금지" 한 바이트를 둔다. 메모리 내용은 [`Host`] 가 갖는다.
//! 칸이 있는 곳은 바깥 공간 `0..0x0200_0000` 과 온칩 `0xFFFF_8000..` 뿐이다 (그 밖은 없는 칸: 읽으면 전부 1).
//! 버스 종류의 시간(상태 수)은 `AccessClass` 표 하나로 정해지고, BSC 가 표를 고쳐 쓴다.
//! SH7034 는 주소를 A0-A27 로 자른 뒤 64 KB 쪽 표로 칸 묶음을 찾는다 (원본 `common/pagedbus.hpp` 의 쪽·거울).
//! 거울 쪽의 접근은 호스트에 본래 쪽의 주소로 넘어간다 ([`Machine::mirror`]).

use super::cpu::PEND_ADDR_ERR;
use super::{Host, Machine};

// 버스 종류 번호 (원본 `Bus::Class`).
pub const CLS_ONCHIP_RAM: u8 = 0;
pub const CLS_ONCHIP_ROM: u8 = 1;
pub const CLS_PERIPH8: u8 = 2;
pub const CLS_PERIPH16: u8 = 3;
pub const CLS_PERIPH16_S3: u8 = 4;
pub const CLS_CS0: u8 = 5;
pub const CLS_CS1: u8 = 6;
pub const CLS_CS2: u8 = 7;
pub const CLS_CS3: u8 = 8;
pub const CLS_DRAM: u8 = 9;
pub const CLS_AREA5: u8 = 10;
pub const CLS_AREA6: u8 = 11;
pub const CLS_AREA7: u8 = 12;
pub const CLS_UNMAPPED: u8 = 15;

/// 칸 속성: 아래 4비트가 버스 종류.
pub(crate) const A_CLASS_MASK: u8 = 0x0F;
pub(crate) const A_KIND_SHIFT: u8 = 4;
pub(crate) const A_NOEXEC: u8 = 0x40;
/// 칸 종류.
pub(crate) const K_UNMAPPED: u8 = 0;
/// 메모리 (ROM/RAM): 호스트를 바로 부른다.
pub(crate) const K_MEM: u8 = 1;
/// 장치: 호스트를 부르기 전 시각을 알리고 부른 뒤 핀을 가져온다.
pub(crate) const K_DEV: u8 = 2;
/// 온칩 레지스터 영역.
pub(crate) const K_REG: u8 = 3;

pub(crate) const UNMAPPED_ATTR: u8 = CLS_UNMAPPED | A_NOEXEC;

pub const EXT_SIZE: u32 = 0x0200_0000;
pub const ONCHIP_BASE: u32 = 0xFFFF_8000;
const LINE_SHIFT: u32 = 7;
const EXT_LINES: usize = (EXT_SIZE >> LINE_SHIFT) as usize;
pub(crate) const LINES: usize = EXT_LINES + 256;

/// 버스 종류 하나의 시간 (원본 `AccessClass`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessClass {
    /// 데이터 버스 폭(비트): 8, 16, 32
    pub width: u8,
    /// 대기 상태 전 한 사이클의 상태 수
    pub base: u8,
    /// 대기 상태 수
    pub wait: u8,
    /// 바깥 버스로 가져오나 (명령 가져오기에 사이클이 든다)
    pub external: bool,
    /// 명령 캐시 대상 (CS·DRAM 공간)
    pub cacheable: bool,
    /// 한 피연산자의 두 번째 이후 박자 (0 이면 base + wait 반복)
    pub burst: u8,
}

impl AccessClass {
    pub const ZERO: Self = Self { width: 32, base: 1, wait: 0, external: false, cacheable: false, burst: 0 };
    /// `bytes` 바이트 한 번 접근의 상태 수.
    pub const fn cycles(&self, bytes: u32) -> u32 {
        let per = (self.width / 8) as u32;
        let n = if bytes > per { bytes / per } else { 1 };
        let one = self.base as u32 + self.wait as u32;
        let beat = if self.burst != 0 { self.burst as u32 } else { one };
        one + (n - 1) * beat
    }
}

/// 데이터 접근이 파이프라인을 세우는 상태 수 (MA 단계가 겹쳐 주는 한 사이클을 뺀다).
const fn penalty_of(cycles: u32) -> u32 {
    cycles.saturating_sub(1)
}

/// 버스 종류 표와 거기서 뽑은 시간표, DRAM 열 기록.
#[derive(Clone, Copy, Debug)]
pub struct BusTiming {
    pub classes: [AccessClass; 16],
    penalty: [[u16; 3]; 16],
    external_mask: u16,
    fetch_fill: [u16; 16],
    cacheable_mask: u16,
    row_closers: u16,
    /// [쓰기][log2 바이트][열 맞음] -> (사이클, 벌점)
    dram_cost: [[[(u32, u32); 2]; 3]; 2],
    dram_external: bool,
    dram_burst: bool,
    dram_row: u32,
    dram_row_bits: u32,
    dram_ras_down: bool,
    dram_write_wait_delta: i32,
}

impl BusTiming {
    pub const fn new() -> Self {
        let mut t = BusTiming {
            classes: [AccessClass::ZERO; 16],
            penalty: [[0; 3]; 16],
            external_mask: 0,
            fetch_fill: [0; 16],
            cacheable_mask: 0,
            row_closers: 0,
            dram_cost: [[[(0, 0); 2]; 3]; 2],
            dram_external: false,
            dram_burst: false,
            dram_row: 0xFFFF_FFFF,
            dram_row_bits: 9,
            dram_ras_down: false,
            dram_write_wait_delta: 0,
        };
        t.classes[CLS_ONCHIP_RAM as usize] = AccessClass { width: 32, base: 1, wait: 0, external: false, cacheable: false, burst: 0 };
        t.classes[CLS_ONCHIP_ROM as usize] = AccessClass { width: 32, base: 1, wait: 0, external: false, cacheable: false, burst: 0 };
        t.classes[CLS_PERIPH8 as usize] = AccessClass { width: 8, base: 2, wait: 0, external: false, cacheable: false, burst: 0 };
        t.classes[CLS_PERIPH16 as usize] = AccessClass { width: 16, base: 2, wait: 0, external: false, cacheable: false, burst: 0 };
        t.classes[CLS_PERIPH16_S3 as usize] = AccessClass { width: 16, base: 3, wait: 0, external: false, cacheable: false, burst: 0 };
        let mut c = CLS_CS0 as usize;
        while c <= CLS_AREA7 as usize {
            t.classes[c] = AccessClass { width: 16, base: 2, wait: 0, external: true, cacheable: true, burst: 0 };
            c += 1;
        }
        t.classes[CLS_UNMAPPED as usize] = AccessClass { width: 16, base: 2, wait: 0, external: true, cacheable: false, burst: 0 };
        t.retime_all();
        t
    }

    /// 종류 `idx` 의 시간을 바꾼다.
    pub const fn set_class(&mut self, idx: u8, c: AccessClass) {
        let i = (idx & A_CLASS_MASK) as usize;
        let k = self.classes[i];
        if k.width == c.width && k.base == c.base && k.wait == c.wait && k.external == c.external && k.cacheable == c.cacheable && k.burst == c.burst {
            return;
        }
        self.classes[i] = c;
        self.retime(i);
    }

    const fn retime_all(&mut self) {
        let mut i = 0;
        while i < 16 {
            self.retime(i);
            i += 1;
        }
    }

    const fn retime(&mut self, i: usize) {
        let k = self.classes[i];
        let mut lg = 0;
        while lg < 3 {
            self.penalty[i][lg] = penalty_of(k.cycles(1 << lg)) as u16;
            lg += 1;
        }
        let bit = 1u16 << i;
        self.external_mask = if k.external { self.external_mask | bit } else { self.external_mask & !bit };
        // 파생 표
        if i == CLS_DRAM as usize {
            self.close_dram_row();
            self.update_dram_costs();
        }
        let fill = k.cycles(4);
        self.fetch_fill[i] = fill as u16;
        self.cacheable_mask = if k.cacheable { self.cacheable_mask | bit } else { self.cacheable_mask & !bit };
        self.update_row_closers();
    }

    const fn update_row_closers(&mut self) {
        let mut mask = 0u16;
        let mut c = 0;
        while c < 16 {
            if c != CLS_DRAM as usize && self.classes[c].external {
                mask |= 1 << c;
            }
            c += 1;
        }
        self.row_closers = if self.dram_ras_down { 0 } else { mask };
    }

    const fn update_dram_costs(&mut self) {
        let k = self.classes[CLS_DRAM as usize];
        self.dram_external = k.external;
        self.dram_burst = k.burst != 0;
        let mut write = 0;
        while write < 2 {
            let mut lg = 0;
            while lg < 3 {
                let mut hit = 0;
                while hit < 2 {
                    let bytes = 1u32 << lg;
                    let mut cycles = k.cycles(bytes) as i64;
                    if k.external {
                        let per = (k.width / 8) as u32;
                        let beats = (if bytes / per > 1 { bytes / per } else { 1 }) as i64;
                        if write == 1 {
                            cycles += beats * self.dram_write_wait_delta as i64;
                        }
                        if hit == 1 {
                            cycles -= (k.base as i64 + k.wait as i64) - k.burst as i64;
                        }
                    }
                    let cy = cycles as u32;
                    self.dram_cost[write][lg][hit] = (cy, penalty_of(cy));
                    hit += 1;
                }
                lg += 1;
            }
            write += 1;
        }
    }

    /// DRAM 열 설정 (BSC 가 DCR 을 쓸 때).
    pub const fn configure_dram(&mut self, row_bits: u32, ras_down: bool, write_wait_delta: i32) {
        self.dram_row_bits = row_bits;
        self.dram_ras_down = ras_down;
        self.dram_write_wait_delta = write_wait_delta;
        self.close_dram_row();
        self.update_row_closers();
        self.update_dram_costs();
    }

    pub const fn close_dram_row(&mut self) {
        self.dram_row = 0xFFFF_FFFF;
    }

    #[inline]
    pub const fn external(&self, cls: u8) -> bool {
        (self.external_mask >> (cls & A_CLASS_MASK)) & 1 != 0
    }

    #[inline]
    pub const fn cacheable(&self, cls: u8) -> bool {
        (self.cacheable_mask >> (cls & A_CLASS_MASK)) & 1 != 0
    }

    fn dram_hit(&mut self, address: u32) -> usize {
        if !self.dram_external {
            return 0;
        }
        let row = address >> self.dram_row_bits;
        let hit = self.dram_burst && row == self.dram_row;
        self.dram_row = if self.dram_burst { row } else { 0xFFFF_FFFF };
        hit as usize
    }

    /// 데이터 접근 한 번의 벌점 (DRAM 은 열 기록을 갱신한다).
    pub fn access_penalty(&mut self, address: u32, cls: u8, log2: usize, write: bool) -> u32 {
        let cls = cls & A_CLASS_MASK;
        if cls == CLS_DRAM {
            let h = self.dram_hit(address);
            return self.dram_cost[write as usize][log2][h].1;
        }
        if (self.row_closers >> cls) & 1 != 0 {
            self.close_dram_row();
        }
        self.penalty[cls as usize][log2] as u32
    }

    /// 4바이트 명령 줄 하나를 가져오는 상태 수.
    pub fn fetch_cycles(&mut self, address: u32, cls: u8) -> u32 {
        let cls = cls & A_CLASS_MASK;
        if cls == CLS_DRAM {
            let h = self.dram_hit(address);
            return self.dram_cost[0][2][h].0;
        }
        if (self.row_closers >> cls) & 1 != 0 {
            self.close_dram_row();
        }
        self.fetch_fill[cls as usize] as u32
    }

    /// `bytes` 바이트 접근의 사이클 (DMAC 용; DRAM 열 기록 포함).
    pub fn access_cycles(&mut self, address: u32, cls: u8, bytes: u32, write: bool) -> u32 {
        let cls = cls & A_CLASS_MASK;
        let k = self.classes[cls as usize];
        let mut cycles = k.cycles(bytes);
        if !k.external {
            return cycles;
        }
        if cls != CLS_DRAM {
            if !self.dram_ras_down {
                self.close_dram_row();
            }
            return cycles;
        }
        let per = (k.width / 8) as u32;
        let beats = if bytes / per > 1 { bytes / per } else { 1 };
        if write {
            cycles = (cycles as i64 + beats as i64 * self.dram_write_wait_delta as i64) as u32;
        }
        let row = address >> self.dram_row_bits;
        if k.burst != 0 && row == self.dram_row {
            cycles -= (k.base as u32 + k.wait as u32) - k.burst as u32;
        }
        self.dram_row = if k.burst != 0 { row } else { 0xFFFF_FFFF };
        cycles
    }
}

impl Default for BusTiming {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
const fn line_of(a: u32) -> Option<usize> {
    if a < EXT_SIZE {
        Some((a >> LINE_SHIFT) as usize)
    } else if a >= ONCHIP_BASE {
        Some(EXT_LINES + ((a - ONCHIP_BASE) >> LINE_SHIFT) as usize)
    } else {
        None
    }
}

impl Machine {
    // --- 칸 배치 (128바이트 단위) -----------------------------------------------------

    pub(crate) const fn map_kind(&mut self, base: u32, size: u32, cls: u8, kind: u8) {
        let at = (cls & A_CLASS_MASK) | (kind << A_KIND_SHIFT);
        if self.paged {
            self.paged_set_lines(base, size, at, 0);
            return;
        }
        let mut a = base;
        let end = base.wrapping_add(size);
        while a != end && size != 0 {
            if let Some(l) = line_of(a) {
                self.attr[l] = at;
            }
            a = a.wrapping_add(1 << LINE_SHIFT);
        }
    }

    /// 메모리 창 (ROM·RAM·플래시): 읽기·쓰기를 호스트가 맡는다. 주소·크기는 128 의 배수.
    pub const fn map_memory(&mut self, base: u32, size: u32, cls: u8) {
        self.map_kind(base, size, cls, K_MEM);
    }

    /// 장치 창: 호스트를 부르기 전 `device_time`, 부른 뒤 `take_pins` 를 부른다.
    pub const fn map_device(&mut self, base: u32, size: u32, cls: u8) {
        self.map_kind(base, size, cls, K_DEV);
    }

    /// 이 범위에서 명령을 가져오면 주소 오류가 나게 한다 (또는 해제).
    pub const fn set_noexec(&mut self, base: u32, size: u32, noexec: bool) {
        if self.paged {
            if noexec {
                self.paged_set_lines(base, size, A_NOEXEC, 1);
            } else {
                self.paged_set_lines(base, size, !A_NOEXEC, 2);
            }
            return;
        }
        let mut a = base;
        let end = base.wrapping_add(size);
        while a != end && size != 0 {
            if let Some(l) = line_of(a) {
                if noexec {
                    self.attr[l] |= A_NOEXEC;
                } else {
                    self.attr[l] &= !A_NOEXEC;
                }
            }
            a = a.wrapping_add(1 << LINE_SHIFT);
        }
    }

    /// 버스 종류 `idx` 의 시간을 직접 정한다 (보드가 BSC 설정 대신 쓸 수도 있다).
    pub const fn set_class(&mut self, idx: u8, c: AccessClass) {
        self.bus.set_class(idx, c);
    }

    /// 칸 속성.
    #[inline]
    pub(crate) fn attr_of(&self, a: u32) -> u8 {
        self.resolve(a).0
    }

    /// 칸 속성과 호스트·레지스터에 넘길 주소. SH7016 은 주소 그대로, SH7034 는 A27 까지 자르고 거울을 본래 쪽으로 돌린다.
    #[inline]
    pub(crate) fn resolve(&self, a: u32) -> (u8, u32) {
        if self.paged {
            return self.resolve_paged(a);
        }
        match line_of(a) {
            Some(l) => (self.attr[l], a),
            None => (UNMAPPED_ATTR, a),
        }
    }

    /// `addr` 칸의 버스 종류.
    pub fn bus_class(&self, addr: u32) -> u8 {
        self.attr_of(addr) & A_CLASS_MASK
    }

    /// 해독 캐시가 없으므로 할 일이 없다 (보드 쪽 코드를 그대로 옮기기 쉽게 남겨 둔 자리).
    pub fn invalidate_all(&mut self) {}

    /// 위와 같다.
    pub fn invalidate_range(&mut self, _addr: u32, _len: u32) {}

    // --- 버스 읽기·쓰기 (시간 계산 없음) -----------------------------------------------

    /// 장치가 바꾼 핀을 CPU 쪽에 넣는다.
    pub(crate) fn apply_pins<H: Host + ?Sized>(&mut self, host: &mut H) {
        if !host.pins_pending() {
            return;
        }
        let p = host.take_pins();
        if p == super::Pins::NONE {
            return;
        }
        let mut n = 0;
        while n < 8 {
            if p.irq_pulse & (1 << n) != 0 {
                // 접근 안에서 내려갔다 다시 선 선: 모서리 감지가 새 모서리를 보게 내림 → 올림
                self.set_irq_pin(n as u8, false);
                self.set_irq_pin(n as u8, true);
            }
            if let Some(low) = p.irq[n] {
                self.set_irq_pin(n as u8, low);
            }
            n += 1;
        }
        if let Some(h) = p.nmi {
            self.set_nmi_pin(h);
        }
        let mut c = 0;
        while c < 2 {
            if let Some(low) = p.dreq[c] {
                self.dmac_set_dreq(c, low);
            }
            c += 1;
        }
    }

    pub(crate) fn raw_read8<H: Host>(&mut self, host: &mut H, a: u32, at: u8) -> u8 {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.read8(a),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                let v = host.read8(a);
                self.apply_pins(host);
                v
            }
            K_REG => self.reg_read8(host, a),
            _ => 0xFF,
        }
    }

    pub(crate) fn raw_read16<H: Host>(&mut self, host: &mut H, a: u32, at: u8) -> u16 {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.read16(a),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                let v = host.read16(a);
                self.apply_pins(host);
                v
            }
            K_REG => self.reg_read16(host, a),
            _ => 0xFFFF,
        }
    }

    pub(crate) fn raw_read32<H: Host>(&mut self, host: &mut H, a: u32, at: u8) -> u32 {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.read32(a),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                let v = host.read32(a);
                self.apply_pins(host);
                v
            }
            K_REG => self.reg_read32(host, a),
            _ => 0xFFFF_FFFF,
        }
    }

    pub(crate) fn raw_write8<H: Host>(&mut self, host: &mut H, a: u32, v: u8, at: u8) {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.write8(a, v),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                host.write8(a, v);
                self.apply_pins(host);
            }
            K_REG => self.reg_write8(host, a, v),
            _ => {}
        }
    }

    pub(crate) fn raw_write16<H: Host>(&mut self, host: &mut H, a: u32, v: u16, at: u8) {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.write16(a, v),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                host.write16(a, v);
                self.apply_pins(host);
            }
            K_REG => self.reg_write16(host, a, v),
            _ => {}
        }
    }

    pub(crate) fn raw_write32<H: Host>(&mut self, host: &mut H, a: u32, v: u32, at: u8) {
        match (at >> A_KIND_SHIFT) & 3 {
            K_MEM => host.write32(a, v),
            K_DEV => {
                host.device_time(self.cpu.cyc);
                host.write32(a, v);
                self.apply_pins(host);
            }
            K_REG => self.reg_write32(host, a, v),
            _ => {}
        }
    }

    /// 버스 읽기 (시간·정렬 검사 없음: 벡터·DMA·시험용).
    pub fn bus_read8(&mut self, mut host: &mut dyn Host, a: u32) -> u8 {
        let (at, a) = self.resolve(a);
        self.raw_read8(&mut host, a, at)
    }

    pub fn bus_read16(&mut self, mut host: &mut dyn Host, a: u32) -> u16 {
        let (at, a) = self.resolve(a);
        self.raw_read16(&mut host, a, at)
    }

    pub fn bus_read32(&mut self, mut host: &mut dyn Host, a: u32) -> u32 {
        let (at, a) = self.resolve(a);
        self.raw_read32(&mut host, a, at)
    }

    pub fn bus_write8(&mut self, mut host: &mut dyn Host, a: u32, v: u8) {
        let (at, a) = self.resolve(a);
        self.raw_write8(&mut host, a, v, at);
    }

    pub fn bus_write16(&mut self, mut host: &mut dyn Host, a: u32, v: u16) {
        let (at, a) = self.resolve(a);
        self.raw_write16(&mut host, a, v, at);
    }

    pub fn bus_write32(&mut self, mut host: &mut dyn Host, a: u32, v: u32) {
        let (at, a) = self.resolve(a);
        self.raw_write32(&mut host, a, v, at);
    }

    // --- 피연산자 접근 (벌점 · 홀수 주소 오류) -----------------------------------------

    /// 벌점을 시각에 바로 더한다 (장치가 접근 중에 시각을 읽으면 그만큼 지나 있다).
    #[inline]
    fn charge(&mut self, a: u32, at: u8, lg: usize, write: bool) {
        let p = self.bus.access_penalty(a, at, lg, write);
        self.cpu.cyc += p as u64;
    }

    pub(crate) fn rd8<H: Host>(&mut self, host: &mut H, a: u32) -> u32 {
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return 0xFF;
        }
        self.charge(a, at, 0, false);
        self.raw_read8(host, a, at) as u32
    }

    /// `pc_rel` 이 참이면 명령 캐시 줄과 같은 곳에서 읽는 것으로 친다 (적중하면 벌점 없음).
    pub(crate) fn rd16<H: Host>(&mut self, host: &mut H, a: u32, pc_rel: bool) -> u32 {
        let mut a = a;
        if a & 1 != 0 {
            self.raise(PEND_ADDR_ERR);
            a &= !1;
        }
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return 0xFFFF;
        }
        if !(pc_rel && self.cache_pc_read(a, at)) {
            self.charge(a, at, 1, false);
        }
        self.raw_read16(host, a, at) as u32
    }

    pub(crate) fn rd32<H: Host>(&mut self, host: &mut H, a: u32, pc_rel: bool) -> u32 {
        let mut a = a;
        if a & 3 != 0 {
            self.raise(PEND_ADDR_ERR);
            a &= !3;
        }
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return 0xFFFF_FFFF;
        }
        if !(pc_rel && self.cache_pc_read(a, at)) {
            self.charge(a, at, 2, false);
        }
        self.raw_read32(host, a, at)
    }

    pub(crate) fn wr8<H: Host>(&mut self, host: &mut H, a: u32, v: u32) {
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return;
        }
        self.charge(a, at, 0, true);
        self.raw_write8(host, a, v as u8, at);
    }

    pub(crate) fn wr16<H: Host>(&mut self, host: &mut H, a: u32, v: u32) {
        let mut a = a;
        if a & 1 != 0 {
            self.raise(PEND_ADDR_ERR);
            a &= !1;
        }
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return;
        }
        self.charge(a, at, 1, true);
        self.raw_write16(host, a, v as u16, at);
    }

    pub(crate) fn wr32<H: Host>(&mut self, host: &mut H, a: u32, v: u32) {
        let mut a = a;
        if a & 3 != 0 {
            self.raise(PEND_ADDR_ERR);
            a &= !3;
        }
        let (at, a) = self.resolve(a);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return;
        }
        self.charge(a, at, 2, true);
        self.raw_write32(host, a, v, at);
    }
}

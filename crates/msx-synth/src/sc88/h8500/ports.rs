// made in Kim.T.W. 수정일 : 2026-12-10
//! 입출력 포트 (원본 `ports.cpp`; H8/510 설명서 9장)와, 에뮬레이터에서 저장 말고는 하는 일이 없는 시스템 제어 레지스터.
//!
//! 포트 1-8 은 H'FE80-H'FE8F:
//!   FE80 P1DDR  FE81 P2DDR  FE82 P1DR  FE83 P2DR   FE84 P3DDR  FE85 P4DDR  FE86 P3DR  FE87 P4DR
//!   FE88 P5DDR  FE89 P6DDR  FE8A P5DR  FE8B P6DR   FE8D P8DDR  FE8E P7DR (입력 전용)  FE8F P8DR
//! 방향 레지스터는 쓰기 전용 (읽으면 H'FF). 데이터 레지스터를 읽으면 출력 핀은 래치, 입력 핀은 핀 수준이다 (부록 C).
//! 모드 2/4 에서 포트 1 은 데이터 버스라 모두 1 로 읽히고, 모드 3/4 에서 포트 2 는 주소 버스라 래치를 읽는다.
//! 보드는 `ports_set_pins` 로 핀 수준을 주고, 쓰기는 [`Host::port_write`] 로 본다. 읽기는 [`Host::port_read`] 가 값을 바꿀 수 있다.

use super::{ChipModel, Host, H8500};

/// 포트 하나.
#[derive(Clone, Copy, Debug)]
pub struct P {
    pub ddr: u8,
    pub dr: u8,
    pub pins: u8,
}

impl P {
    pub const fn new() -> Self {
        P { ddr: 0, dr: 0, pins: 0xFF }
    }
}

// 데이터/방향 레지스터가 가리키는 포트 번호 (0 = 없음).
const DR_PORT: [u8; 16] = [0, 0, 1, 2, 0, 0, 3, 4, 0, 0, 5, 6, 0, 0, 7, 8];
const DDR_PORT_510: [u8; 16] = [1, 2, 0, 0, 3, 4, 0, 0, 5, 6, 0, 0, 0, 8, 0, 0];
const DDR_PORT_532: [u8; 16] = [1, 2, 0, 0, 0, 4, 0, 0, 5, 6, 0, 0, 7, 0, 0, 0];

/// 포트 1-8 (H8/532 는 포트 9 도).
#[derive(Clone, Copy, Debug)]
pub struct Ports {
    base: u32,
    p9_ddr_addr: u32,
    model: ChipModel,
    mode: u8,
    max_mode: bool,
    p: [P; 9],
}

impl Ports {
    pub const fn new(base: u32, p9_ddr_addr: u32, model: ChipModel, mode: u8, max_mode: bool) -> Self {
        Ports { base, p9_ddr_addr, model, mode, max_mode, p: [P::new(); 9] }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    pub const fn p9_ddr_addr(&self) -> u32 {
        self.p9_ddr_addr
    }

    const fn idx(port: u8) -> usize {
        ((port - 1) & 15) as usize % 9
    }

    /// 보드가 포트 핀 수준을 준다.
    pub fn set_pins(&mut self, port: u8, levels: u8) {
        self.p[Self::idx(port)].pins = levels;
    }

    /// 핀에 걸린 수준: DDR = 1 이면 래치, 아니면 보드가 준 입력.
    pub const fn pin_levels(&self, port: u8) -> u8 {
        let p = &self.p[Self::idx(port)];
        (p.dr & p.ddr) | (p.pins & !p.ddr)
    }

    pub const fn ddr(&self, port: u8) -> u8 {
        self.p[Self::idx(port)].ddr
    }

    pub const fn dr(&self, port: u8) -> u8 {
        self.p[Self::idx(port)].dr
    }

    const fn ddr_map(&self) -> &'static [u8; 16] {
        if matches!(self.model, ChipModel::H8_532) {
            &DDR_PORT_532
        } else {
            &DDR_PORT_510
        }
    }

    const fn input_only_port(&self) -> u8 {
        if matches!(self.model, ChipModel::H8_532) {
            8
        } else {
            7
        }
    }

    pub(crate) fn reset(&mut self) {
        for p in self.p.iter_mut() {
            p.ddr = 0;
            p.dr = 0;
        }
    }

    fn read_dr(&self, port: u8) -> u8 {
        let p = &self.p[Self::idx(port)];
        if matches!(self.model, ChipModel::H8_532) {
            // 확장 모드: 포트 2 는 래치를 읽고 포트 3 은 데이터 버스. 포트 1 은 일반 입출력 (핀이 버스 제어·IRQ0/1 을 겸한다). 포트 8 은 입력 전용.
            let expanded = self.mode != 7;
            match port {
                2 if expanded => return p.dr,
                3 if expanded => return 0xFF,
                8 => return p.pins,
                _ => {}
            }
            return (p.dr & p.ddr) | (p.pins & !p.ddr);
        }
        let bus16 = self.mode == 2 || self.mode == 4;
        match port {
            1 if bus16 => return 0xFF,
            2 if self.max_mode => return p.dr,
            7 => return p.pins & 0x0F,
            _ => {}
        }
        (p.dr & p.ddr) | (p.pins & !p.ddr)
    }
}

impl H8500 {
    pub(crate) fn ports_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        let p9 = self.ports.p9_ddr_addr;
        if p9 != 0 && addr == p9 + 1 {
            let v = self.ports.read_dr(9);
            return host.port_read(9, v);
        }
        if p9 != 0 && addr == p9 {
            return 0xFF;
        }
        let off = addr.wrapping_sub(self.ports.base);
        if off >= 16 {
            return 0xFF;
        }
        if self.ports.ddr_map()[off as usize] != 0 {
            return 0xFF; // DDR 은 모두 1 로 읽힌다
        }
        let port = DR_PORT[off as usize];
        if port != 0 {
            let v = self.ports.read_dr(port);
            return host.port_read(port, v);
        }
        0xFF
    }

    pub(crate) fn ports_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        let p9 = self.ports.p9_ddr_addr;
        if p9 != 0 && (addr == p9 || addr == p9 + 1) {
            let i = Ports::idx(9);
            if addr == p9 {
                self.ports.p[i].ddr = v;
            } else {
                self.ports.p[i].dr = v;
            }
            let (dr, ddr) = (self.ports.p[i].dr, self.ports.p[i].ddr);
            self.ports_after_write(host, 9, dr, ddr);
            return;
        }
        let off = addr.wrapping_sub(self.ports.base);
        if off >= 16 {
            return;
        }
        let dport = self.ports.ddr_map()[off as usize];
        if dport != 0 {
            let i = Ports::idx(dport);
            self.ports.p[i].ddr = v;
            let dr = self.ports.p[i].dr;
            self.ports_after_write(host, dport, dr, v);
            return;
        }
        let port = DR_PORT[off as usize];
        if port != 0 {
            if port == self.ports.input_only_port() {
                return; // 쓸 출력 래치가 없다
            }
            let i = Ports::idx(port);
            self.ports.p[i].dr = v;
            let ddr = self.ports.p[i].ddr;
            self.ports_after_write(host, port, v, ddr);
        }
    }

    /// 데이터·방향 레지스터를 쓴 뒤 보드에 알린다. 보드가 핀 수준을 돌려주면 그 포트의 입력 핀 수준으로 둔다.
    fn ports_after_write(&mut self, host: &mut dyn Host, port: u8, dr: u8, ddr: u8) {
        if let Some(levels) = host.port_write(port, dr, ddr) {
            self.ports.set_pins(port, levels);
        }
        self.apply_pins(host);
    }

    /// 보드가 포트 핀 수준을 준다 (포트 1..8, H8/532 는 9 도).
    pub fn ports_set_pins(&mut self, port: u8, levels: u8) {
        self.ports.set_pins(port, levels);
    }
}

/// 저장과 읽기 전용 비트 말고 동작이 없는 레지스터: RFSHCR (H'FED8), WCR (H'FF14), ARBT/AR3T (H'FF16/17), MDCR (H'FF19),
/// SBYCR (H'FF1A), BRCR (H'FF1B). 대기 상태·버스 영역 설정은 기록만 하고 버스 시간을 바꾸지는 않는다.
#[derive(Clone, Copy, Debug)]
pub struct SysRegs {
    mode: u8,
    rfshcr: u8,
    wcr: u8,
    arbt: u8,
    ar3t: u8,
    sbycr: u8,
    brcr: u8,
}

impl SysRegs {
    pub const fn new(mode: u8) -> Self {
        SysRegs { mode, rfshcr: 0xD8, wcr: 0xF3, arbt: 0xFF, ar3t: 0x00, sbycr: 0x7F, brcr: 0xFE }
    }

    pub const fn rfshcr(&self) -> u8 {
        self.rfshcr
    }
    pub const fn wcr(&self) -> u8 {
        self.wcr
    }
    pub const fn arbt(&self) -> u8 {
        self.arbt
    }
    pub const fn ar3t(&self) -> u8 {
        self.ar3t
    }
    pub const fn sbycr(&self) -> u8 {
        self.sbycr
    }
    pub const fn brcr(&self) -> u8 {
        self.brcr
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.mode);
    }

    pub(crate) fn read8(&self, addr: u32) -> u8 {
        match addr {
            0xFED8 => self.rfshcr,
            0xFF14 => self.wcr | 0xF0,
            0xFF16 => self.arbt,
            0xFF17 => self.ar3t,
            0xFF19 => 0xC0 | (self.mode & 7), // MDCR: 비트 7-6 은 1, MDS2-0 = 모드 핀
            0xFF1A => self.sbycr | 0x7F,
            0xFF1B => self.brcr | 0xFE,
            _ => 0xFF,
        }
    }

    pub(crate) fn write8(&mut self, addr: u32, v: u8) {
        match addr {
            0xFED8 => self.rfshcr = v,
            0xFF14 => self.wcr = v & 0x0F,
            0xFF16 => self.arbt = v,
            0xFF17 => self.ar3t = v,
            0xFF1A => self.sbycr = v & 0x80,
            0xFF1B => self.brcr = v & 0x01,
            _ => {}
        }
    }
}

impl Default for P {
    fn default() -> Self {
        Self::new()
    }
}

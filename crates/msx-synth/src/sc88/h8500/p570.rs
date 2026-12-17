// made in Kim.T.W. 수정일 : 2026-12-10
//! H8/570 입출력 포트와 시스템 제어 레지스터 (원본 `h8570_regs.cpp`; 설명서 9장, 부록 B).
//!
//! 포트 1, 5, 6, 8-12 는 H'FE8C-H'FE97 에 데이터 레지스터, H'FF2C-H'FF37 에 방향 레지스터가 있고 포트 7 은 입력 전용이다.
//! 데이터 레지스터를 읽으면 출력 핀은 래치, 입력 핀은 핀 수준이다. 보드는 `ports570_set_pins` 로 핀 수준을 주고 쓰기는 [`Host::port_write`] 로 본다.
//!
//! SYSCR8-10 (H'FF23-25: IOF 핀 선택), WSC (H'FF48), RAMCR (H'FF49: RAME, IBE = ISP 버스 허용), MDCR (H'FF4A, 읽기 전용 모드 핀),
//! SBYCR (H'FF4B), SYSCR1 (H'FF4C: IRQ0E, NMIEG, BRLE). IRQ0E·NMIEG 는 인터럽트 컨트롤러로 가고 IBE 는 [`Host::isp_reset`] 과 별개로 `ibe()` 로 본다.

use super::{Host, H8500};

const DR_BASE: u32 = 0xFE8C;
const DDR_BASE: u32 = 0xFF2C;
const DR_PORT: [u8; 12] = [1, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12];
const DDR_PORT: [u8; 12] = [1, 0, 0, 0, 5, 6, 0, 8, 9, 10, 11, 12];
/// 포트 번호 1..12 (0 번 칸은 안 쓴다).
pub const PORTS570: usize = 13;

#[derive(Clone, Copy, Debug)]
struct P {
    ddr: u8,
    dr: u8,
    pins: u8,
}

/// H8/570 의 포트.
#[derive(Clone, Copy, Debug)]
pub struct Ports570 {
    p: [P; PORTS570],
}

impl Ports570 {
    pub const fn new() -> Self {
        let mut s = Ports570 { p: [P { ddr: 0, dr: 0, pins: 0xFF }; PORTS570] };
        s.p[1].ddr = 0x01; // P10DDR = 1
        s
    }

    pub fn set_pins(&mut self, port: usize, levels: u8) {
        if port < PORTS570 {
            self.p[port].pins = levels;
        }
    }

    pub const fn pin_levels(&self, port: usize) -> u8 {
        let p = &self.p[if port < PORTS570 { port } else { 0 }];
        (p.dr & p.ddr) | (p.pins & !p.ddr)
    }

    pub const fn ddr(&self, port: usize) -> u8 {
        self.p[if port < PORTS570 { port } else { 0 }].ddr
    }

    pub const fn dr(&self, port: usize) -> u8 {
        self.p[if port < PORTS570 { port } else { 0 }].dr
    }

    pub(crate) fn reset(&mut self) {
        for p in self.p.iter_mut() {
            p.ddr = 0;
            p.dr = 0;
        }
        self.p[1].ddr = 0x01;
    }

    pub(crate) fn read8(&self, addr: u32) -> u8 {
        if (DR_BASE..DR_BASE + 12).contains(&addr) {
            let port = DR_PORT[(addr - DR_BASE) as usize] as usize;
            if port == 0 {
                return 0xFF;
            }
            let p = &self.p[port];
            if port == 7 {
                return p.pins; // 입력 전용
            }
            return (p.dr & p.ddr) | (p.pins & !p.ddr);
        }
        0xFF // DDR 은 쓰기 전용
    }
}

/// H8/570 시스템 제어 레지스터.
#[derive(Clone, Copy, Debug)]
pub struct SysRegs570 {
    mode: u8,
    syscr8: u8,
    syscr9: u8,
    syscr10: u8,
    wsc: u8,
    ramcr: u8,
    sbycr: u8,
    syscr1: u8,
}

impl SysRegs570 {
    pub const fn new(mode: u8) -> Self {
        SysRegs570 { mode, syscr8: 0, syscr9: 0, syscr10: 0, wsc: 0, ramcr: 0xFF, sbycr: 0x7F, syscr1: 0x87 }
    }

    /// RAMCR.IBE (참 = ISP 가 버스 주인이 될 수 있다).
    pub const fn ibe(&self) -> bool {
        self.ramcr & 0x40 != 0
    }
    pub const fn syscr1(&self) -> u8 {
        self.syscr1
    }
    pub const fn ramcr(&self) -> u8 {
        self.ramcr
    }

    pub(crate) fn read8(&self, addr: u32) -> u8 {
        match addr {
            0xFF23 => self.syscr8,
            0xFF24 => self.syscr9,
            0xFF25 => self.syscr10,
            0xFF48 => self.wsc,
            0xFF49 => self.ramcr | 0x3F,
            0xFF4A => 0xC0 | (self.mode & 7),
            0xFF4B => self.sbycr,
            0xFF4C => self.syscr1 | 0x80,
            _ => 0xFF,
        }
    }
}

impl H8500 {
    pub fn ports570_set_pins(&mut self, port: usize, levels: u8) {
        self.ports570.set_pins(port, levels);
    }

    pub(crate) fn ports570_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        let mut note: Option<(usize, u8, u8)> = None;
        if (DR_BASE..DR_BASE + 12).contains(&addr) {
            let port = DR_PORT[(addr - DR_BASE) as usize] as usize;
            if port == 0 || port == 7 {
                return;
            }
            self.ports570.p[port].dr = v;
            note = Some((port, v, self.ports570.p[port].ddr));
        } else if (DDR_BASE..DDR_BASE + 12).contains(&addr) {
            let port = DDR_PORT[(addr - DDR_BASE) as usize] as usize;
            if port == 0 {
                return;
            }
            self.ports570.p[port].ddr = v;
            note = Some((port, self.ports570.p[port].dr, v));
        }
        if let Some((port, dr, ddr)) = note {
            if let Some(levels) = host.port_write(port as u8, dr, ddr) {
                self.ports570.set_pins(port, levels);
            }
            self.apply_pins(host);
        }
    }

    pub(crate) fn sys570_reset(&mut self) {
        self.sys570 = SysRegs570::new(self.cfg.mode);
        self.set_irq0_enable(false);
        self.intc.set_nmi_edge(false);
    }

    pub(crate) fn sys570_write8(&mut self, addr: u32, v: u8) {
        match addr {
            0xFF23 => self.sys570.syscr8 = v,
            0xFF24 => self.sys570.syscr9 = v,
            0xFF25 => self.sys570.syscr10 = v,
            0xFF48 => self.sys570.wsc = v,
            0xFF49 => self.sys570.ramcr = v | 0x3F,
            0xFF4B => self.sys570.sbycr = v,
            0xFF4C => {
                self.sys570.syscr1 = v | 0x80;
                self.set_irq0_enable(v & 0x20 != 0);
                self.intc.set_nmi_edge(v & 0x10 != 0);
            }
            _ => {}
        }
    }
}

impl Default for Ports570 {
    fn default() -> Self {
        Self::new()
    }
}

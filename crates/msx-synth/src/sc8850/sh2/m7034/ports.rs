// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7034 핀 기능 컨트롤러와 입출력 포트 — gearmulator (GPL-3.0) `source/cpu/sh2/ports7034.cpp`, `ports7034.hpp` 이식
//! (SH7032/34 설명서 15, 16장). 같은 주소 묶음의 레지스터만 있는 모듈도 여기 둔다: UBC (6장), TPC (11장), SBYCR (19장).
//!
//! - H'5FFFF90-99 BARH BARL BAMRH BAMRL BBR (UBC: 저장만, 멈춤 조건은 보지 않음)
//! - H'5FFFFBC SBYCR (SBY 는 CPU 의 대기 요청으로)
//! - H'5FFFFC0 PADR, C2 PBDR (출력은 레지스터에서), C4 PAIOR, C6 PBIOR (1 = 출력), C8-CF PACR1 PACR2 PBCR1 PBCR2 (저장만, GPIO 로 침)
//! - H'5FFFFD0 PCDR (포트 C 입력 8비트), H'5FFFFEE CASCR, H'5FFFFF0-F7 TPMR TPCR NDERA NDERB NDRB NDRA (저장만)
//!
//! 데이터 레지스터는 입력 비트에서 핀 수준을, 출력 비트에서 레지스터를 읽는다. 쓰면 [`Host::port_write`] 로 (DR, IOR) 을 알린다.

use super::super::{Host, Machine, Port};

pub const UBC: u32 = 0x05FF_FF90;
pub const SBYCR: u32 = 0x05FF_FFBC;
pub const PADR: u32 = 0x05FF_FFC0;
pub const PBDR: u32 = 0x05FF_FFC2;
pub const PAIOR: u32 = 0x05FF_FFC4;
pub const PBIOR: u32 = 0x05FF_FFC6;
pub const PACR1: u32 = 0x05FF_FFC8;
pub const PACR2: u32 = 0x05FF_FFCA;
pub const PBCR1: u32 = 0x05FF_FFCC;
pub const PBCR2: u32 = 0x05FF_FFCE;
pub const PCDR: u32 = 0x05FF_FFD0;
pub const CASCR: u32 = 0x05FF_FFEE;
pub const TPC: u32 = 0x05FF_FFF0;

/// 포트·PFC 상태.
#[derive(Clone, Copy, Debug)]
pub struct Ports7034 {
    ubc: [u16; 5],
    tpc: [u8; 8],
    padr: u16,
    pbdr: u16,
    paior: u16,
    pbior: u16,
    pacr1: u16,
    pacr2: u16,
    pbcr1: u16,
    pbcr2: u16,
    cascr: u16,
    in_a: u16,
    in_b: u16,
    in_c: u8,
    sbycr: u8,
}

impl Ports7034 {
    pub const fn new() -> Self {
        Ports7034 {
            ubc: [0; 5],
            tpc: [0xF0, 0xFF, 0, 0, 0, 0, 0, 0],
            padr: 0,
            pbdr: 0,
            paior: 0,
            pbior: 0,
            pacr1: 0x3302,
            pacr2: 0xFF95,
            pbcr1: 0,
            pbcr2: 0,
            cascr: 0x5FFF,
            in_a: 0,
            in_b: 0,
            in_c: 0,
            sbycr: 0x1F,
        }
    }

    /// 핀 입력은 리셋에도 그대로다.
    const fn reset(&mut self) {
        let (a, b, c) = (self.in_a, self.in_b, self.in_c);
        *self = Self::new();
        self.in_a = a;
        self.in_b = b;
        self.in_c = c;
    }

    pub const fn output_a(&self) -> u16 {
        self.padr & self.paior
    }
    pub const fn output_b(&self) -> u16 {
        self.pbdr & self.pbior
    }
    pub const fn paior(&self) -> u16 {
        self.paior
    }
    pub const fn pbior(&self) -> u16 {
        self.pbior
    }
    pub const fn sbycr(&self) -> u8 {
        self.sbycr
    }

    const fn word_register(a: u32) -> bool {
        (a >= UBC && a < UBC + 0x0A) || (a >= PADR && a <= PCDR) || a == CASCR
    }

    const fn byte_register(a: u32) -> bool {
        a == SBYCR || (a >= TPC && a < TPC + 8)
    }
}

impl Default for Ports7034 {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn ports34_reset(&mut self) {
        self.ports34.reset();
        self.cpu.standby_request = false;
    }

    /// 포트 A 의 핀 입력.
    pub fn ports34_set_input_a(&mut self, v: u16) {
        self.ports34.in_a = v;
    }
    /// 포트 B 의 핀 입력.
    pub fn ports34_set_input_b(&mut self, v: u16) {
        self.ports34.in_b = v;
    }
    /// 포트 C 의 핀 입력 (8비트).
    pub fn ports34_set_input_c(&mut self, v: u8) {
        self.ports34.in_c = v;
    }

    pub const fn ports34(&self) -> &Ports7034 {
        &self.ports34
    }

    pub(crate) fn ports34_read16(&mut self, addr: u32) -> u16 {
        let p = &self.ports34;
        if (UBC..UBC + 0x0A).contains(&addr) {
            return p.ubc[((addr - UBC) >> 1) as usize];
        }
        match addr {
            PADR => (p.in_a & !p.paior) | (p.padr & p.paior),
            PBDR => (p.in_b & !p.pbior) | (p.pbdr & p.pbior),
            PAIOR => p.paior,
            PBIOR => p.pbior,
            PACR1 => p.pacr1,
            PACR2 => p.pacr2,
            PBCR1 => p.pbcr1,
            PBCR2 => p.pbcr2,
            PCDR => p.in_c as u16,
            CASCR => p.cascr,
            _ => {
                if Ports7034::byte_register(addr) {
                    ((self.ports34_read8(addr) as u16) << 8) | self.ports34_read8(addr + 1) as u16
                } else {
                    0xFFFF
                }
            }
        }
    }

    pub(crate) fn ports34_read8(&mut self, addr: u32) -> u8 {
        if addr == SBYCR {
            return self.ports34.sbycr;
        }
        if (TPC..TPC + 8).contains(&addr) {
            return self.ports34.tpc[(addr - TPC) as usize];
        }
        if !Ports7034::word_register(addr & !1) {
            return 0xFF;
        }
        let w = self.ports34_read16(addr & !1);
        if addr & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub(crate) fn ports34_write16(&mut self, host: &mut dyn Host, addr: u32, value: u16) {
        let p = &mut self.ports34;
        if (UBC..UBC + 0x0A).contains(&addr) {
            p.ubc[((addr - UBC) >> 1) as usize] = value;
            return;
        }
        match addr {
            PADR | PAIOR => {
                if addr == PADR {
                    p.padr = value;
                } else {
                    p.paior = value;
                }
                let (dr, ior) = (p.padr, p.paior);
                host.port_write(Port::A, dr, ior);
            }
            PBDR | PBIOR => {
                if addr == PBDR {
                    p.pbdr = value;
                } else {
                    p.pbior = value;
                }
                let (dr, ior) = (p.pbdr, p.pbior);
                host.port_write(Port::B, dr, ior);
            }
            PACR1 => p.pacr1 = value,
            PACR2 => p.pacr2 = value,
            PBCR1 => p.pbcr1 = value,
            PBCR2 => p.pbcr2 = value,
            CASCR => p.cascr = value,
            _ => {
                if Ports7034::byte_register(addr) {
                    self.ports34_write8(host, addr, (value >> 8) as u8);
                    self.ports34_write8(host, addr + 1, value as u8);
                }
            }
        }
    }

    pub(crate) fn ports34_write8(&mut self, host: &mut dyn Host, addr: u32, value: u8) {
        if addr == SBYCR {
            self.ports34.sbycr = (value & 0xC0) | 0x1F;
            self.cpu.standby_request = value & 0x80 != 0;
            return;
        }
        if (TPC..TPC + 8).contains(&addr) {
            self.ports34.tpc[(addr - TPC) as usize] = value;
            return;
        }
        let base = addr & !1;
        if !Ports7034::word_register(base) {
            return;
        }
        let old = self.ports34_read16(base);
        let w = if addr & 1 != 0 { (old & 0xFF00) | value as u16 } else { (old & 0x00FF) | ((value as u16) << 8) };
        self.ports34_write16(host, base, w);
    }
}

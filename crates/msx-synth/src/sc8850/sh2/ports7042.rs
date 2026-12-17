// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7042 핀 기능 컨트롤러와 입출력 포트 (원본 `ports7042.cpp`, `ports7042.hpp`; SH7040 설명서 17, 18장).
//! 같은 덩어리에 있는 레지스터만 모듈(MTU 출력 허가·인터럽트 제어 ICSR/OCSR, IRQ 기능 IFCR, DTC 의 DTEA-E/DTCSR/DTBR, 플래시 제어)도 담아 둔다.
//! 레지스터를 담고 호스트가 핀 입력을 준다. SH7014 포트의 핀 기능 풀이는 원본처럼 하지 않는다.
//!
//! - H'FFFF8380 PADR (24비트, 긴낱말) · +4 PAIOR · +8 PACRH · +C PACRL1 · +E PACRL2
//! - H'FFFF8390 PBDR · +2 PCDR · +4 PBIOR · +6 PCIOR · +8 PBCR1 · +A PBCR2 · +C PCCR
//! - H'FFFF83A0 PDDR (32비트) · +4 PDIOR · +8 PDCRH1 · +A PDCRH2 · +C PDCRL
//! - H'FFFF83B0 PEDR · +2 PFDR (입력) · +4 PEIOR · +8 PECR1 · +A PECR2
//! - H'FFFF83C0 ICSR · +2 OCSR · H'FFFF83C8 IFCR · H'FFFF8580 FLMCR1 FLMCR2 EBR1 EBR2 · H'FFFF8700 DTEA-DTEE, DTCSR, DTBR
//!
//! 원본과 다른 점: 출력 갈고리(`set_output_hook`)는 없다 (XV-3080 보드는 쓰지 않는다). 지금 출력은 [`Ports7042::output`] 으로 묻는다.

/// 포트 이름 (A~F)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port7042 {
    A = 0,
    B,
    C,
    D,
    E,
    F,
}

pub const PADR: u32 = 0xFFFF_8380;
pub const PAIOR: u32 = 0xFFFF_8384;
pub const PBDR: u32 = 0xFFFF_8390;
pub const PCDR: u32 = 0xFFFF_8392;
pub const PBIOR: u32 = 0xFFFF_8394;
pub const PCIOR: u32 = 0xFFFF_8396;
pub const PDDR: u32 = 0xFFFF_83A0;
pub const PDIOR: u32 = 0xFFFF_83A4;
pub const PEDR: u32 = 0xFFFF_83B0;
pub const PFDR: u32 = 0xFFFF_83B2;
pub const PEIOR: u32 = 0xFFFF_83B4;
/// 포트·PFC·ICSR/OCSR·IFCR 덩어리 크기 (H'8380-83CB)
pub const BLOCK_SIZE: u32 = 0x4C;
pub const FLASH: u32 = 0xFFFF_8580;
pub const DTC: u32 = 0xFFFF_8700;

const PORT_MASK: [u32; 6] = [0x00FF_FFFF, 0x03FF, 0xFFFF, 0xFFFF_FFFF, 0xFFFF, 0x00FF];

/// SH7042 포트 상태
#[derive(Clone, Copy, Debug)]
pub struct Ports7042 {
    dr: [u32; 6],
    ior: [u32; 6],
    inp: [u32; 6],
    /// H'FFFF8380-83FF 를 바이트로 (담아 두기만 하는 PFC 제어·ICSR/OCSR/IFCR)
    ctl: [u8; 0x80],
    flash: [u8; 4],
    dtc: [u8; 16],
}

impl Default for Ports7042 {
    fn default() -> Self {
        Self::new()
    }
}

impl Ports7042 {
    /// 리셋 상태 (입력 핀은 모두 높음)
    pub const fn new() -> Self {
        Self { dr: [0; 6], ior: [0; 6], inp: [0xFFFF_FFFF; 6], ctl: [0; 0x80], flash: [0; 4], dtc: [0; 16] }
    }

    /// 리셋. 원본처럼 입력 핀 값도 처음(모두 높음)으로 돌아간다 — 보드가 리셋 뒤에 다시 준다.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 포트 `p` 의 입력 핀 수준
    pub fn set_input(&mut self, p: Port7042, levels: u32) {
        self.inp[p as usize] = levels;
    }

    /// 데이터 레지스터
    pub const fn dr(&self, p: Port7042) -> u32 {
        self.dr[p as usize]
    }

    /// 방향 레지스터
    pub const fn ior(&self, p: Port7042) -> u32 {
        self.ior[p as usize]
    }

    /// 출력으로 내보내는 값
    pub const fn output(&self, p: Port7042) -> u32 {
        self.dr[p as usize] & self.ior[p as usize]
    }

    const fn stored(a: u32) -> bool {
        a >= PADR && a < PADR + 0x80
    }

    const fn read_dr(&self, p: usize) -> u32 {
        (self.inp[p] & !self.ior[p]) | (self.dr[p] & self.ior[p])
    }

    /// 이 모듈의 주소인가 (레지스터 주인 표용)
    pub const fn owns(a: u32) -> bool {
        (a >= PADR && a < PADR + BLOCK_SIZE) || (a >= FLASH && a < FLASH + 4) || (a >= DTC && a < DTC + 16)
    }

    // ---- 32비트 레지스터 (포트 A, D) ---------------------------------------------------

    pub fn read32(&self, a: u32) -> u32 {
        match a {
            PADR => self.read_dr(0) & PORT_MASK[0],
            PAIOR => self.ior[0],
            PDDR => self.read_dr(3),
            PDIOR => self.ior[3],
            _ => ((self.read16(a) as u32) << 16) | self.read16(a + 2) as u32,
        }
    }

    pub fn write32(&mut self, a: u32, v: u32) {
        match a {
            PADR => self.dr[0] = v & PORT_MASK[0],
            PAIOR => self.ior[0] = v & PORT_MASK[0],
            PDDR => self.dr[3] = v,
            PDIOR => self.ior[3] = v,
            _ => {
                self.write16(a, (v >> 16) as u16);
                self.write16(a + 2, v as u16);
            }
        }
    }

    // ---- 16비트 레지스터 ---------------------------------------------------------------

    pub fn read16(&self, a: u32) -> u16 {
        if a & !7 == PADR || a & !7 == PDDR {
            // 32비트 레지스터의 반쪽
            let v = self.read32(a & !3);
            return if a & 2 != 0 { v as u16 } else { (v >> 16) as u16 };
        }
        match a {
            PBDR => return (self.read_dr(1) & PORT_MASK[1]) as u16,
            PCDR => return self.read_dr(2) as u16,
            PBIOR => return self.ior[1] as u16,
            PCIOR => return self.ior[2] as u16,
            PEDR => return self.read_dr(4) as u16,
            PFDR => return (self.inp[5] & PORT_MASK[5]) as u16,
            PEIOR => return self.ior[4] as u16,
            _ => {}
        }
        if Self::stored(a) {
            let i = (a - PADR) as usize;
            let lo = if i + 1 < self.ctl.len() { self.ctl[i + 1] } else { 0xFF };
            return ((self.ctl[i] as u16) << 8) | lo as u16;
        }
        ((self.read8(a) as u16) << 8) | self.read8(a + 1) as u16
    }

    pub fn write16(&mut self, a: u32, v: u16) {
        if a & !7 == PADR || a & !7 == PDDR {
            let old = self.read32(a & !3);
            let w = if a & 2 != 0 { (old & 0xFFFF_0000) | v as u32 } else { (old & 0x0000_FFFF) | ((v as u32) << 16) };
            self.write32(a & !3, w);
            return;
        }
        match a {
            PBDR => return self.dr[1] = v as u32 & PORT_MASK[1],
            PCDR => return self.dr[2] = v as u32,
            PBIOR => return self.ior[1] = v as u32 & PORT_MASK[1],
            PCIOR => return self.ior[2] = v as u32,
            PEDR => return self.dr[4] = v as u32,
            PFDR => return, // 입력 전용
            PEIOR => return self.ior[4] = v as u32,
            _ => {}
        }
        if Self::stored(a) {
            let i = (a - PADR) as usize;
            self.ctl[i] = (v >> 8) as u8;
            if i + 1 < self.ctl.len() {
                self.ctl[i + 1] = v as u8;
            }
            return;
        }
        self.write8(a, (v >> 8) as u8);
        self.write8(a + 1, v as u8);
    }

    // ---- 8비트 레지스터와 바이트 반쪽 --------------------------------------------------

    pub fn read8(&self, a: u32) -> u8 {
        if (FLASH..FLASH + 4).contains(&a) {
            return self.flash[(a - FLASH) as usize];
        }
        if (DTC..DTC + 16).contains(&a) {
            return self.dtc[(a - DTC) as usize];
        }
        if !Self::stored(a) {
            return 0xFF;
        }
        let w = self.read16(a & !1);
        if a & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub fn write8(&mut self, a: u32, v: u8) {
        if (FLASH..FLASH + 4).contains(&a) {
            self.flash[(a - FLASH) as usize] = v;
            return;
        }
        if (DTC..DTC + 16).contains(&a) {
            self.dtc[(a - DTC) as usize] = v;
            return;
        }
        if !Self::stored(a) {
            return;
        }
        let base = a & !1;
        let old = self.read16(base);
        let w = if a & 1 != 0 { (old & 0xFF00) | v as u16 } else { (old & 0x00FF) | ((v as u16) << 8) };
        self.write16(base, w);
    }
}


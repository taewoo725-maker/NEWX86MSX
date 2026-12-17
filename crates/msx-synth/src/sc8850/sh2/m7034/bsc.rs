// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7034 버스 상태 컨트롤러 — gearmulator (GPL-3.0) `source/cpu/sh2/bsc7034.cpp`, `bsc7034.hpp` 이식 (SH7032/34 설명서 8장).
//!
//! 레지스터 (16비트, H'5FFFFA0-H'5FFFFB3): BCR, WCR1, WCR2, WCR3, DCR, PCR, RCR, RTCSR, RTCNT, RTCOR.
//! 리프레시 레지스터는 위 바이트가 암호인 낱말로 쓴다 (RCR H'5A, RTCSR H'A5, RTCNT H'69, RTCOR H'96); 바이트 쓰기는 무시.
//!
//! 시간 (표 8.4/8.5, WAIT 핀 높음): 어디나 16비트 버스. 영역 1, 3, 4, 5, 7 은 WCR1 의 RWn 이 0 이면 1상태, 1 이면 2상태.
//! 영역 0, 2 는 1상태 + A02LW 긴 대기 (1-4, WCR3), 영역 6 (다중화 I/O) 은 4상태. DRAM (영역 1) 은 RW1 로 고른 보통 영역으로 친다.
//! 온칩 ROM·RAM·레지스터는 고정 (1, 3상태). 리프레시 타이머 RTCNT 는 φ/2..φ/4096 (CKS 1-7) 로 세고 RTCOR 에 닿으면 CMF 를 세우고 0 부터,
//! CMF·CMIE 가 서 있는 동안 CMI 를 요청한다. 패리티 검사(PCR, PEI)는 저장만.

use super::super::bus::{AccessClass, BusTiming, CLS_AREA5, CLS_AREA6, CLS_AREA7, CLS_CS0, CLS_CS1, CLS_CS2, CLS_CS3, CLS_DRAM};
use super::super::cpu::EV_BSC;
use super::super::intc::irq;
use super::super::Machine;

pub const BASE: u32 = 0x05FF_FFA0;
pub const BCR: u32 = BASE;
pub const WCR1: u32 = BASE + 2;
pub const WCR2: u32 = BASE + 4;
pub const WCR3: u32 = BASE + 6;
pub const DCR: u32 = BASE + 8;
pub const PCR: u32 = BASE + 10;
pub const RCR: u32 = BASE + 12;
pub const RTCSR: u32 = BASE + 14;
pub const RTCNT: u32 = BASE + 16;
pub const RTCOR: u32 = BASE + 18;
/// 영역마다의 버스 종류.
pub const AREA_CLASS: [u8; 8] = [CLS_CS0, CLS_DRAM, CLS_CS1, CLS_CS2, CLS_CS3, CLS_AREA5, CLS_AREA6, CLS_AREA7];
const CMF: u8 = 0x80;
const CMIE: u8 = 0x40;
const CKS_MASK: u8 = 0x38;

/// BSC 상태.
#[derive(Clone, Copy, Debug)]
pub struct Bsc7034 {
    bcr: u16,
    wcr1: u16,
    wcr2: u16,
    wcr3: u16,
    dcr: u16,
    pcr: u16,
    rcr: u8,
    rtcsr: u8,
    rtcnt: u8,
    rtcor: u8,
    cmf_read: bool,
    tick: u64,
    now: u64,
}

impl Bsc7034 {
    pub const fn new() -> Self {
        Bsc7034 { bcr: 0, wcr1: 0xFFFF, wcr2: 0xFFFF, wcr3: 0xF800, dcr: 0, pcr: 0, rcr: 0, rtcsr: 0, rtcnt: 0, rtcor: 0xFF, cmf_read: false, tick: 0, now: 0 }
    }

    pub const fn wcr1(&self) -> u16 {
        self.wcr1
    }

    pub const fn wcr3(&self) -> u16 {
        self.wcr3
    }

    pub const fn rtcsr(&self) -> u8 {
        self.rtcsr
    }

    const fn shift(&self) -> u32 {
        const SHIFT: [u32; 8] = [0, 1, 3, 5, 7, 9, 11, 12];
        SHIFT[((self.rtcsr & CKS_MASK) >> 3) as usize]
    }

    const fn running(&self) -> bool {
        self.rtcsr & CKS_MASK != 0
    }

    /// 여덟 영역의 버스 종류 시간을 레지스터에서 정한다.
    pub const fn install_classes(&self, bus: &mut BusTiming) {
        let a02lw = ((self.wcr3 >> 13) & 3) as u8 + 1;
        let mut area = 0;
        while area < 8 {
            let rw = (self.wcr1 >> (8 + area)) & 1 != 0;
            let wait = if area == 0 || area == 2 {
                a02lw
            } else if area == 6 {
                3
            } else if rw {
                1
            } else {
                0
            };
            let k = AccessClass { width: 16, base: 1, wait, external: true, cacheable: false, burst: 0 };
            bus.set_class(AREA_CLASS[area], k);
            area += 1;
        }
    }
}

impl Default for Bsc7034 {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn bsc34_reset(&mut self) {
        self.cancel_event(EV_BSC);
        self.bsc34 = Bsc7034::new();
        self.bsc34.install_classes(&mut self.bus);
        self.bsc34_update_request();
    }

    fn bsc34_update_request(&mut self) {
        let b = self.bsc34;
        self.set_request(irq::CMI, b.rtcsr & CMF != 0 && b.rtcsr & CMIE != 0);
    }

    fn bsc34_sync(&mut self, now: u64) {
        let b = &mut self.bsc34;
        if now <= b.now {
            return;
        }
        b.now = now;
        if !b.running() {
            return;
        }
        let cur = now >> b.shift();
        let mut elapsed = cur - b.tick;
        b.tick = cur;
        while elapsed != 0 {
            let to_match = b.rtcor as u64 + 1 - b.rtcnt as u64; // RTCOR 다음 넘김까지
            if to_match > elapsed {
                b.rtcnt = (b.rtcnt as u64 + elapsed) as u8;
                break;
            }
            elapsed -= to_match;
            b.rtcnt = 0;
            b.rtcsr |= CMF;
        }
        self.bsc34_update_request();
    }

    fn bsc34_reschedule(&mut self) {
        self.cancel_event(EV_BSC);
        let b = self.bsc34;
        if !b.running() || b.rtcsr & CMF != 0 {
            return; // 두 번째 일치는 보이는 것을 바꾸지 않는다
        }
        let to_match = b.rtcor as u64 + 1 - b.rtcnt as u64;
        self.schedule_event(EV_BSC, (b.tick + to_match) << b.shift());
    }

    pub(crate) fn bsc34_event(&mut self, now: u64) {
        self.bsc34_sync(now);
        self.bsc34_reschedule();
    }

    /// 지금의 RTCNT.
    pub fn bsc34_rtcnt(&mut self) -> u8 {
        self.bsc34_sync(self.cpu.cyc);
        self.bsc34.rtcnt
    }

    pub const fn bsc34(&self) -> &Bsc7034 {
        &self.bsc34
    }

    // --- 레지스터 ---------------------------------------------------------------

    pub(crate) fn bsc34_read16(&mut self, addr: u32) -> u16 {
        match addr {
            BCR => self.bsc34.bcr,
            WCR1 => self.bsc34.wcr1,
            WCR2 => self.bsc34.wcr2,
            WCR3 => self.bsc34.wcr3,
            DCR => self.bsc34.dcr,
            PCR => self.bsc34.pcr,
            RCR => self.bsc34.rcr as u16,
            RTCSR => {
                self.bsc34_sync(self.cpu.cyc);
                if self.bsc34.rtcsr & CMF != 0 {
                    self.bsc34.cmf_read = true;
                }
                self.bsc34.rtcsr as u16
            }
            RTCNT => {
                self.bsc34_sync(self.cpu.cyc);
                self.bsc34.rtcnt as u16
            }
            RTCOR => self.bsc34.rtcor as u16,
            _ => 0,
        }
    }

    pub(crate) fn bsc34_read8(&mut self, addr: u32) -> u8 {
        let w = self.bsc34_read16(addr & !1);
        if addr & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub(crate) fn bsc34_write16(&mut self, addr: u32, value: u16) {
        let key = (value >> 8) as u8;
        let data = value as u8;
        match addr {
            BCR => self.bsc34.bcr = value & 0xF800,
            WCR1 => {
                self.bsc34.wcr1 = value | 0x00FD;
                self.bsc34.install_classes(&mut self.bus);
            }
            WCR2 => self.bsc34.wcr2 = value,
            WCR3 => {
                self.bsc34.wcr3 = value & 0xF800;
                self.bsc34.install_classes(&mut self.bus);
            }
            DCR => self.bsc34.dcr = value & 0xFF00,
            PCR => self.bsc34.pcr = value & 0xF800,
            RCR => {
                if key == 0x5A {
                    self.bsc34.rcr = data & 0xF8;
                }
            }
            RTCSR => {
                if key != 0xA5 {
                    return;
                }
                let now = self.cpu.cyc;
                self.bsc34_sync(now);
                let b = &mut self.bsc34;
                let mut next = (b.rtcsr & CMF) | (data & (CMIE | CKS_MASK));
                if data & CMF == 0 && b.cmf_read {
                    next &= !CMF;
                }
                b.cmf_read = false;
                let was_running = b.running();
                let old_shift = b.shift();
                b.rtcsr = next;
                if b.running() && (!was_running || b.shift() != old_shift) {
                    b.tick = now >> b.shift();
                }
                self.bsc34_update_request();
                self.bsc34_reschedule();
            }
            RTCNT => {
                if key != 0x69 {
                    return;
                }
                self.bsc34_sync(self.cpu.cyc);
                self.bsc34.rtcnt = data;
                self.bsc34_reschedule();
            }
            RTCOR => {
                if key != 0x96 {
                    return;
                }
                self.bsc34_sync(self.cpu.cyc);
                self.bsc34.rtcor = data;
                self.bsc34_reschedule();
            }
            _ => {}
        }
    }

    pub(crate) fn bsc34_write8(&mut self, addr: u32, value: u8) {
        if addr >= RCR {
            return; // 암호로 지킨 레지스터: 낱말 쓰기만
        }
        let base = addr & !1;
        let old = self.bsc34_read16(base);
        let w = if addr & 1 != 0 { (old & 0xFF00) | value as u16 } else { (old & 0x00FF) | ((value as u16) << 8) };
        self.bsc34_write16(base, w);
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! 버스 상태 컨트롤러 (원본 `bsc.cpp`; SH7014 설명서 8장).
//!
//! 레지스터(모두 16비트): BCR1 H'FFFF8620, BCR2 8622, WCR1 8624, WCR2 8626, DCR 862A, RTCSR 862C, RTCNT 862E, RTCOR 8630.
//! BCR1·WCR1·WCR2·DCR 을 쓸 때마다 CS0-CS3 와 DRAM 의 버스 종류 시간(폭·대기)을 다시 계산한다.
//! 리프레시 타이머는 8비트 인터벌 타이머로 본다: RTCNT 는 CKS 분주 클록으로 늘어나는 느긋한 계수기이고,
//! RTCOR 와 맞으면 0 으로 돌아가며 CMF 가 서고 CMIE 면 CMI(벡터 153)를 요청한다.
//! 근사: 사이클 사이의 쉬는 시간(IW/CW/DIW)·CS 확장(SW)·WAIT 핀은 저장만 하고 시간에 넣지 않는다.
//! DRAM 리프레시 사이클 자체와 자기 리프레시도 시간에 넣지 않고 요청 횟수만 센다.

use super::bus::{AccessClass, BusTiming, CLS_CS0, CLS_DRAM};
use super::cpu::EV_BSC;
use super::intc::irq;
use super::{ChipConfig, Machine};

pub const BCR1: u32 = 0xFFFF_8620;
pub const BCR2: u32 = 0xFFFF_8622;
pub const WCR1: u32 = 0xFFFF_8624;
pub const WCR2: u32 = 0xFFFF_8626;
pub const DCR: u32 = 0xFFFF_862A;
pub const RTCSR: u32 = 0xFFFF_862C;
pub const RTCNT: u32 = 0xFFFF_862E;
pub const RTCOR: u32 = 0xFFFF_8630;

const BCR1_INIT: u16 = 0x200F;
const BCR2_INIT: u16 = 0xFFFF;
const WCR1_INIT: u16 = 0xFFFF;
const WCR2_INIT: u16 = 0x000F;
const BCR1_MASK: u16 = 0x010F;
const BCR1_FIXED: u16 = 0x2000;
const WCR2_MASK: u16 = 0x003F;
const DCR_MASK: u16 = 0xFFB7;
const RTCSR_MASK: u16 = 0x007F;
const IOE: u16 = 0x0100;
const TPC: u16 = 0x8000;
const RCD: u16 = 0x4000;
const BE: u16 = 0x0020;
const RASD: u16 = 0x0010;
const SZ0: u16 = 0x0004;
const CMF: u16 = 0x0040;
const CMIE: u16 = 0x0020;
const RFSH: u16 = 0x0002;
const RMD: u16 = 0x0001;
/// 보통 공간 사이클의 T1+T2 (그림 8.3).
const ORDINARY_BASE: u8 = 2;
/// DRAM 사이클이 보통 사이클보다 더 드는 상태 수 (Tp+Tr, RAS 올림 모드).
const DRAM_OVERHEAD: u32 = 1;
/// 다중화 I/O 공간 접근의 고정 주소 출력 사이클 (그림 8.17).
const MUX_IO_ADDRESS_CYCLES: u32 = 4;

/// 버스 상태 컨트롤러 레지스터.
#[derive(Clone, Copy, Debug)]
pub struct Bsc {
    pub bcr1: u16,
    pub bcr2: u16,
    pub wcr1: u16,
    pub wcr2: u16,
    pub dcr: u16,
    rtcsr: u16,
    cmf_read: bool,
    rtcnt: u8,
    rtcor: u8,
    tick: u64,
    now: u64,
    refreshes: u64,
}

impl Bsc {
    pub const fn new() -> Self {
        Bsc {
            bcr1: BCR1_INIT,
            bcr2: BCR2_INIT,
            wcr1: WCR1_INIT,
            wcr2: WCR2_INIT,
            dcr: 0,
            rtcsr: 0,
            cmf_read: false,
            rtcnt: 0,
            rtcor: 0,
            tick: 0,
            now: 0,
            refreshes: 0,
        }
    }

    /// CS 영역 `area`(0..3)의 버스 폭 (8 또는 16). 온칩 ROM 이 꺼진 모드의 CS0 는 모드 핀이 정한다 (8.2.1).
    pub const fn cs_width(&self, cfg: &ChipConfig, area: u32) -> u32 {
        let area = area & 3;
        if area == 0 && !cfg.rom_enabled() {
            return if cfg.cs0_16bit() { 16 } else { 8 };
        }
        if (self.bcr1 >> area) & 1 != 0 {
            16
        } else {
            8
        }
    }

    pub const fn cs_wait(&self, area: u32) -> u32 {
        ((self.wcr1 >> (4 * (area & 3))) & 0xF) as u32
    }

    pub const fn multiplex_io(&self) -> bool {
        self.bcr1 & IOE != 0
    }

    pub const fn dram_width(&self) -> u32 {
        if self.dcr & SZ0 != 0 {
            16
        } else {
            8
        }
    }

    pub const fn dram_read_wait(&self) -> u32 {
        ((self.dcr >> 8) & 3) as u32
    }

    pub const fn dram_write_wait(&self) -> u32 {
        ((self.dcr >> 10) & 3) as u32
    }

    pub const fn dram_row_bits(&self) -> u32 {
        9 + (self.dcr & 3) as u32
    }

    /// DMAC 단일 주소 대기 (WCR2 DSW).
    pub const fn dma_cs_wait(&self) -> u32 {
        (self.wcr2 & 0xF) as u32
    }

    /// 리프레시 요청을 센 횟수의 `sync` 전 값.
    pub const fn refresh_requests_raw(&self) -> u64 {
        self.refreshes
    }

    /// 리프레시 타이머 분주 이동 (0 = 멈춤): phi/2, /8, /32, /128, /512, /2048, /4096.
    const fn refresh_clock_shift(&self) -> u32 {
        const SHIFT: [u32; 8] = [0, 1, 3, 5, 7, 9, 11, 12];
        SHIFT[((self.rtcsr >> 2) & 7) as usize]
    }

    /// 레지스터 값에서 CS0-3 와 DRAM 의 버스 종류 시간을 정한다.
    pub const fn install_classes(&self, bus: &mut BusTiming, cfg: &ChipConfig) {
        let mut area = 0;
        while area < 4 {
            let mut wait = self.cs_wait(area);
            // 8.5.1: 다중화 I/O 는 보통 접근 앞에 주소 출력 사이클이 붙는다 (폭은 A3SZ 로 근사).
            if area == 3 && self.multiplex_io() {
                wait += MUX_IO_ADDRESS_CYCLES;
            }
            let k = AccessClass {
                width: self.cs_width(cfg, area) as u8,
                base: ORDINARY_BASE,
                wait: if wait < 255 { wait as u8 } else { 255 },
                external: true,
                cacheable: true,
                burst: 0,
            };
            bus.set_class(CLS_CS0 + area as u8, k);
            area += 1;
        }
        // DRAM (8.4.2-8.4.4): 첫 박자가 열을 열고, BE 이면 이어지는 박자는 열 주소 사이클만 쓴다.
        let wait = DRAM_OVERHEAD
            + if self.dcr & TPC != 0 { 1 } else { 0 }
            + if self.dcr & RCD != 0 { 1 } else { 0 }
            + self.dram_read_wait();
        let k = AccessClass {
            width: self.dram_width() as u8,
            base: ORDINARY_BASE,
            wait: if wait < 255 { wait as u8 } else { 255 },
            external: true,
            cacheable: true,
            burst: if self.dcr & BE != 0 { (2 + self.dram_read_wait()) as u8 } else { 0 },
        };
        bus.set_class(CLS_DRAM, k);
        bus.configure_dram(self.dram_row_bits(), self.dcr & RASD != 0, self.dram_write_wait() as i32 - self.dram_read_wait() as i32);
    }
}

impl Default for Bsc {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn bsc_reset(&mut self) {
        self.cancel_event(EV_BSC);
        self.bsc = Bsc::new();
        self.bsc_update_requests();
        self.bsc.install_classes(&mut self.bus, &self.cfg);
    }

    /// 리프레시 요청을 센 횟수 (일치 중 RFSH = 1, RMD = 0 인 것).
    pub fn refresh_requests(&mut self) -> u64 {
        self.bsc_sync(self.cpu.cyc);
        self.bsc.refreshes
    }

    /// 느긋한 계수기를 `now` 까지 앞으로 보낸다. 비교 일치는 RTCNT == RTCOR 다음 올림에서 일어난다.
    fn bsc_sync(&mut self, now: u64) {
        let b = &mut self.bsc;
        if now <= b.now {
            return;
        }
        b.now = now;
        let shift = b.refresh_clock_shift();
        if shift == 0 {
            return;
        }
        let cur = now >> shift;
        if cur <= b.tick {
            return;
        }
        let mut remaining = cur - b.tick;
        let to_match = b.rtcor.wrapping_sub(b.rtcnt) as u64 + 1;
        if remaining < to_match {
            b.rtcnt = b.rtcnt.wrapping_add(remaining as u8);
            b.tick = cur;
            return;
        }
        remaining -= to_match;
        let period = b.rtcor as u64 + 1;
        let matches = 1 + remaining / period;
        b.rtcnt = (remaining % period) as u8;
        b.tick = cur;
        b.rtcsr |= CMF;
        if b.rtcsr & (RFSH | RMD) == RFSH {
            b.refreshes += matches;
            self.bus.close_dram_row();
        }
        self.bsc_update_requests();
    }

    fn bsc_update_requests(&mut self) {
        let on = self.bsc.rtcsr & CMF != 0 && self.bsc.rtcsr & CMIE != 0;
        self.set_request(irq::CMI, on);
    }

    fn bsc_reschedule(&mut self) {
        self.cancel_event(EV_BSC);
        let b = &self.bsc;
        let shift = b.refresh_clock_shift();
        let refresh = b.rtcsr & (RFSH | RMD) == RFSH;
        let interrupt = b.rtcsr & CMIE != 0 && b.rtcsr & CMF == 0;
        if shift == 0 || (!refresh && !interrupt) {
            return;
        }
        let to_match = b.rtcor.wrapping_sub(b.rtcnt) as u64 + 1;
        let when = (b.tick + to_match) << shift;
        self.schedule_event(EV_BSC, when);
    }

    pub(crate) fn bsc_event(&mut self, when: u64) {
        self.bsc_sync(when);
        self.bsc_reschedule();
    }

    fn bsc_read_reg(&mut self, reg: u32) -> u16 {
        match reg {
            BCR1 => self.bsc.bcr1,
            BCR2 => self.bsc.bcr2,
            WCR1 => self.bsc.wcr1,
            WCR2 => self.bsc.wcr2,
            DCR => self.bsc.dcr,
            RTCSR => {
                self.bsc_sync(self.cpu.cyc);
                self.bsc.rtcsr
            }
            RTCNT => {
                self.bsc_sync(self.cpu.cyc);
                self.bsc.rtcnt as u16
            }
            RTCOR => self.bsc.rtcor as u16,
            _ => 0xFFFF,
        }
    }

    fn bsc_write_reg(&mut self, reg: u32, v: u16) {
        match reg {
            BCR1 => {
                self.bsc.bcr1 = (v & BCR1_MASK) | BCR1_FIXED;
                self.bsc.install_classes(&mut self.bus, &self.cfg);
            }
            BCR2 => self.bsc.bcr2 = v,
            WCR1 => {
                self.bsc.wcr1 = v;
                self.bsc.install_classes(&mut self.bus, &self.cfg);
            }
            WCR2 => {
                self.bsc.wcr2 = v & WCR2_MASK;
                self.bsc.install_classes(&mut self.bus, &self.cfg);
            }
            DCR => {
                self.bsc.dcr = v & DCR_MASK;
                self.bsc.install_classes(&mut self.bus, &self.cfg);
            }
            RTCSR => {
                self.bsc_sync(self.cpu.cyc);
                let old_shift = self.bsc.refresh_clock_shift();
                // CMF 는 1 로 읽은 뒤 0 을 써야만 지워진다.
                let mut flag = self.bsc.rtcsr & CMF;
                if flag != 0 && self.bsc.cmf_read && v & CMF == 0 {
                    flag = 0;
                    self.bsc.cmf_read = false;
                }
                self.bsc.rtcsr = flag | (v & RTCSR_MASK & !CMF);
                let ns = self.bsc.refresh_clock_shift();
                if ns != old_shift && ns != 0 {
                    self.bsc.tick = self.bsc.now >> ns;
                }
                self.bsc_update_requests();
                self.bsc_reschedule();
            }
            RTCNT => {
                self.bsc_sync(self.cpu.cyc);
                self.bsc.rtcnt = v as u8;
                self.bsc_reschedule();
            }
            RTCOR => {
                self.bsc_sync(self.cpu.cyc);
                self.bsc.rtcor = v as u8;
                self.bsc_reschedule();
            }
            _ => {}
        }
    }

    pub(crate) fn bsc_read16(&mut self, addr: u32) -> u16 {
        let v = self.bsc_read_reg(addr);
        if addr == RTCSR && v & CMF != 0 {
            self.bsc.cmf_read = true;
        }
        v
    }

    pub(crate) fn bsc_write16(&mut self, addr: u32, value: u16) {
        self.bsc_write_reg(addr, value);
    }

    pub(crate) fn bsc_read8(&mut self, addr: u32) -> u8 {
        let reg = addr & !1;
        let v = self.bsc_read_reg(reg);
        if addr & 1 != 0 {
            if reg == RTCSR && v & CMF != 0 {
                self.bsc.cmf_read = true; // CMF 는 아래 바이트에 있다
            }
            return v as u8;
        }
        (v >> 8) as u8
    }

    /// 바이트 쓰기는 16비트 레지스터의 반쪽만 바꾼다.
    pub(crate) fn bsc_write8(&mut self, addr: u32, value: u8) {
        let reg = addr & !1;
        let cur = self.bsc_read_reg(reg);
        let v = if addr & 1 != 0 { (cur & 0xFF00) | value as u16 } else { (cur & 0x00FF) | ((value as u16) << 8) };
        self.bsc_write_reg(reg, v);
    }
}

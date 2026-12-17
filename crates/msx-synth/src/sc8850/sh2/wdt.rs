// made in Kim.T.W. 수정일 : 2026-12-10
//! 워치독 타이머 (원본 `wdt.cpp`; SH7014 설명서 11장).
//!
//! TCSR (읽기 H'FFFF8610): OVF WT/IT TME 1 1 CKS2-0 (리셋 H'18) · TCNT (8611, 8비트 올림 계수기) · RSTCSR (8613): WOVF RSTE 0 1 1 1 1 1.
//! TCNT·TCSR 은 H'FFFF8610 에 낱말로만 쓴다 (위 바이트 암호: H'5A → TCNT, H'A5 → TCSR). RSTCSR 은 8612 에 낱말로 쓴다
//! (H'A500 은 읽은 WOVF 를 지움, H'5Axx 는 RSTE 를 씀). 바이트·긴낱말 쓰기는 무시한다.
//! TCNT 는 phi/2, 64, 128, 256, 512, 1024, 4096, 8192 로 센다. H'FF → H'00 넘침에서
//! 인터벌 모드는 OVF 가 서고 ITI(벡터 152)를 요청한다. 워치독 모드는 WOVF 가 서고 TCNT·TCSR 이 지워지며,
//! RSTE = 1 이면 칩 전체를 안쪽 리셋한다 (RSTCSR 과 포트는 그대로).
//! 계수기는 시각의 일차식이고, 효과가 있는 다음 넘침 하나만 사건으로 올린다.

use super::cpu::EV_WDT;
use super::intc::irq;
use super::{Host, Machine};

pub const TCSR: u32 = 0xFFFF_8610;
pub const TCNT: u32 = 0xFFFF_8611;
pub const RSTCSR_W: u32 = 0xFFFF_8612;
pub const RSTCSR_R: u32 = 0xFFFF_8613;
const OVF: u8 = 0x80;
const WT_IT: u8 = 0x40;
const TME: u8 = 0x20;
const CKS_MASK: u8 = 0x07;
const WOVF: u8 = 0x80;
const RSTE: u8 = 0x40;
/// WDTOVF 핀이 낮게 유지되는 상태 수 (11.3.1).
pub const WDTOVF_PULSE: u64 = 128;

/// 워치독 타이머.
#[derive(Clone, Copy, Debug)]
pub struct Wdt {
    tcsr: u8,
    tcnt: u8,
    rstcsr: u8,
    ovf_read: bool,
    wovf_read: bool,
    tick: u64,
    now: u64,
    wdtovf_at: u64,
}

impl Wdt {
    pub const fn new() -> Self {
        Wdt { tcsr: 0, tcnt: 0, rstcsr: 0, ovf_read: false, wovf_read: false, tick: 0, now: 0, wdtovf_at: u64::MAX }
    }

    const fn shift(&self) -> u32 {
        const SHIFT: [u32; 8] = [1, 6, 7, 8, 9, 10, 12, 13];
        SHIFT[(self.tcsr & CKS_MASK) as usize]
    }

    const fn running(&self) -> bool {
        self.tcsr & TME != 0
    }

    pub const fn rstcsr(&self) -> u8 {
        self.rstcsr | 0x1F
    }

    /// WDTOVF 핀 수준 (낮음 = 참) 이 `now` 에 낮은가.
    pub const fn wdtovf_low(&self, now: u64) -> bool {
        self.wdtovf_at != u64::MAX && now >= self.wdtovf_at && now < self.wdtovf_at + WDTOVF_PULSE
    }
}

impl Default for Wdt {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    /// `by_watchdog`: 워치독이 낸 리셋이라 RSTCSR 은 그대로 둔다 (11.2.3).
    pub(crate) fn wdt_reset(&mut self, by_watchdog: bool) {
        self.cancel_event(EV_WDT);
        let w = &mut self.wdt;
        w.tcsr = 0;
        w.tcnt = 0;
        if !by_watchdog {
            w.rstcsr = 0;
            w.wovf_read = false;
            w.wdtovf_at = u64::MAX;
        }
        w.ovf_read = false;
        w.tick = 0;
        w.now = 0;
        self.wdt_update_request();
    }

    /// `now` 의 TCNT.
    pub fn wdt_tcnt(&mut self, host: &mut dyn Host, now: u64) -> u8 {
        self.wdt_sync(host, now);
        self.wdt.tcnt
    }

    /// `now` 의 TCSR.
    pub fn wdt_tcsr(&mut self, host: &mut dyn Host, now: u64) -> u8 {
        self.wdt_sync(host, now);
        self.wdt.tcsr | 0x18
    }

    fn wdt_sync(&mut self, host: &mut dyn Host, now: u64) {
        let w = &mut self.wdt;
        if now <= w.now {
            return;
        }
        w.now = now;
        if !w.running() {
            return;
        }
        let shift = w.shift();
        let cur = now >> shift;
        let elapsed = cur - w.tick;
        let to_ovf = 0x100 - w.tcnt as u64;
        if to_ovf <= elapsed {
            let at = (w.tick + to_ovf) << shift;
            w.tick = cur;
            w.tcnt = 0;
            self.wdt_overflow(host, at);
            // 인터벌 모드는 계속 센다. 워치독 넘침은 TCSR 을 지워 계수기를 세운다.
            if self.wdt.running() {
                self.wdt.tcnt = (elapsed - to_ovf) as u8;
            }
            return;
        }
        w.tcnt = w.tcnt.wrapping_add(elapsed as u8);
        w.tick = cur;
    }

    fn wdt_overflow(&mut self, host: &mut dyn Host, at: u64) {
        if self.wdt.tcsr & WT_IT == 0 {
            self.wdt.tcsr |= OVF; // OVF 와 ITI 요청이 함께 선다 (11.3.4)
            self.wdt_update_request();
            return;
        }
        // 워치독 모드: WOVF, WDTOVF 펄스, 모듈 리셋, 그리고 RSTE 면 칩 전체 안쪽 리셋.
        self.wdt.rstcsr |= WOVF;
        self.wdt.wdtovf_at = at;
        self.wdt.tcsr = 0;
        self.wdt.tcnt = 0;
        self.wdt.ovf_read = false;
        self.wdt_update_request();
        host.wdtovf(at);
        if self.wdt.rstcsr & RSTE != 0 {
            self.reset_internal(host, true);
        }
    }

    /// ITI 는 자기 허가 비트가 없다: OVF 가 선 동안 요청한다 (IPRH 가 막는다).
    fn wdt_update_request(&mut self) {
        let on = self.wdt.tcsr & OVF != 0;
        self.set_request(irq::ITI, on);
    }

    fn wdt_reschedule(&mut self) {
        self.cancel_event(EV_WDT);
        let w = &self.wdt;
        if !w.running() {
            return;
        }
        if w.tcsr & WT_IT == 0 && w.tcsr & OVF != 0 {
            return;
        }
        let to_ovf = 0x100 - w.tcnt as u64;
        let when = (w.tick + to_ovf) << w.shift();
        self.schedule_event(EV_WDT, when);
    }

    pub(crate) fn wdt_event(&mut self, host: &mut dyn Host, now: u64) {
        self.wdt_sync(host, now);
        self.wdt_reschedule();
    }

    pub(crate) fn wdt_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        self.wdt_sync(host, self.cpu.cyc);
        match addr.wrapping_sub(TCSR) {
            0 => {
                if self.wdt.tcsr & OVF != 0 {
                    self.wdt.ovf_read = true;
                }
                self.wdt.tcsr | 0x18
            }
            1 => self.wdt.tcnt,
            3 => {
                if self.wdt.rstcsr & WOVF != 0 {
                    self.wdt.wovf_read = true;
                }
                self.wdt.rstcsr | 0x1F
            }
            _ => 0xFF,
        }
    }

    pub(crate) fn wdt_write16(&mut self, host: &mut dyn Host, addr: u32, value: u16) {
        self.wdt_sync(host, self.cpu.cyc);
        let key = (value >> 8) as u8;
        let data = value as u8;
        if addr == TCSR {
            if key == 0xA5 {
                // OVF 는 1 로 읽은 뒤 0 을 써야 지워지고 소프트웨어가 세울 수 없다. TME 를 끄면 계수기가 0 으로 선다.
                let mut next = (self.wdt.tcsr & OVF) | (data & (WT_IT | TME | CKS_MASK));
                if data & OVF == 0 && self.wdt.ovf_read {
                    next &= !OVF;
                }
                self.wdt.ovf_read = false;
                let was_running = self.wdt.running();
                let old_shift = self.wdt.shift();
                self.wdt.tcsr = next;
                if !self.wdt.running() {
                    self.wdt.tcnt = 0;
                } else if !was_running || self.wdt.shift() != old_shift {
                    self.wdt.tick = self.wdt.now >> self.wdt.shift();
                }
                self.wdt_update_request();
                self.wdt_reschedule();
            } else if key == 0x5A {
                self.wdt.tcnt = data;
                self.wdt_reschedule();
            }
        } else if addr == TCSR + 2 {
            if key == 0xA5 && data == 0x00 {
                if self.wdt.wovf_read {
                    self.wdt.rstcsr &= !WOVF;
                }
                self.wdt.wovf_read = false;
            } else if key == 0x5A {
                self.wdt.rstcsr = (self.wdt.rstcsr & WOVF) | (data & RSTE);
            }
        }
    }
}

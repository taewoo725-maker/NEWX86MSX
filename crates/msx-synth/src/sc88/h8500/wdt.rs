// made in Kim.T.W. 수정일 : 2026-12-10
//! 감시 타이머 (원본 `wdt.cpp`; H8/510 설명서 16장).
//!
//! TCSR (읽기 H'FF10): OVF WT/IT TME 1 1 CKS2 CKS1 CKS0, 리셋 H'18.
//! TCNT (읽기 H'FF11): 8비트 올림 카운터. TME = 1 일 때만 돈다 (아니면 0 으로 붙잡힌다).
//! RSTCSR (읽기 H'FF1F): WRST RSTOE 1 1 1 1 1 1, 리셋 H'3F.
//!
//! TCNT·TCSR 는 H'FF10 에 **워드**로 쓸 때만 바뀐다 (위 바이트가 비밀번호: H'5A -> TCNT, H'A5 -> TCSR).
//! RSTCSR 는 H'FF1E 에 워드로 쓴다 (H'A500 은 WRST 를 지우고, H'5Axx 는 RSTOE 를 쓴다). 바이트 쓰기는 무시한다.
//!
//! TCNT 는 phi/2, 32, 64, 128, 256, 512, 2048, 4096 (CKS) 으로 센다. 넘치면 간격 모드(WT/IT = 0)는 OVF 를 세우고
//! WDT 인터럽트(벡터 H'42, IRQ0 와 같은 우선)를 요청하고, 감시 모드(WT/IT = 1)는 WRST 를 세우고 칩을 리셋한다.

use super::cpu::EV_WDT;
use super::intc::irq;
use super::regs::Layout;
use super::{Host, H8500};

pub const TCSR_OVF: u8 = 0x80;
pub const TCSR_WT_IT: u8 = 0x40;
pub const TCSR_TME: u8 = 0x20;
pub const RST_WRST: u8 = 0x80;
pub const RST_RSTOE: u8 = 0x40;

/// 감시 타이머.
#[derive(Clone, Copy, Debug)]
pub struct Wdt {
    tcsr_addr: u32,
    rstcsr_addr: u32,
    /// 비트 4-3 은 0 으로 저장하고 1 로 읽힌다.
    tcsr: u8,
    tcnt: u8,
    /// 비트 5-0 은 1 로 읽힌다.
    rstcsr: u8,
    ovf_read: bool,
    tick: u64,
    now: u64,
}

impl Wdt {
    pub const fn new(lay: &Layout) -> Self {
        Wdt { tcsr_addr: lay.wdt_tcsr, rstcsr_addr: lay.wdt_rst, tcsr: 0, tcnt: 0, rstcsr: 0, ovf_read: false, tick: 0, now: 0 }
    }

    pub const fn tcsr_addr(&self) -> u32 {
        self.tcsr_addr
    }

    pub const fn rstcsr_addr(&self) -> u32 {
        self.rstcsr_addr
    }

    pub const fn rstcsr(&self) -> u8 {
        self.rstcsr | 0x3F
    }

    const fn period_shift(&self) -> u32 {
        const SHIFT: [u8; 8] = [1, 5, 6, 7, 8, 9, 11, 12];
        SHIFT[(self.tcsr & 7) as usize] as u32
    }

    const fn running(&self) -> bool {
        self.tcsr & TCSR_TME != 0
    }

    const fn tick_of(&self, t: u64) -> u64 {
        t >> self.period_shift()
    }
}

impl H8500 {
    fn wdt_update_request(&mut self) {
        let on = self.wdt.tcsr & TCSR_OVF != 0 && self.wdt.tcsr & TCSR_WT_IT == 0;
        self.set_request(irq::WDT, on);
    }

    fn wdt_overflow(&mut self, host: &mut dyn Host) {
        if self.wdt.tcsr & TCSR_WT_IT != 0 {
            // 감시 모드: 칩 전체 내부 리셋. WRST 가 원인을 기록한다.
            self.wdt.rstcsr |= RST_WRST;
            self.machine_reset(host, true);
        } else {
            self.wdt.tcsr |= TCSR_OVF;
            self.wdt_update_request();
        }
    }

    fn wdt_sync(&mut self, host: &mut dyn Host, now: u64) {
        if now <= self.wdt.now {
            return;
        }
        self.wdt.now = now;
        if !self.wdt.running() {
            return;
        }
        let cur = self.wdt.tick_of(now);
        while self.wdt.tick < cur {
            let d = 0xFFu8.wrapping_sub(self.wdt.tcnt) as u64 + 1;
            if self.wdt.tick + d > cur {
                break;
            }
            self.wdt.tick += d;
            self.wdt.tcnt = 0;
            self.wdt_overflow(host);
            if !self.wdt.running() {
                // 감시 리셋이 타이머를 멈췄다.
                self.wdt.tick = cur;
                return;
            }
        }
        self.wdt.tcnt = self.wdt.tcnt.wrapping_add((cur - self.wdt.tick) as u8);
        self.wdt.tick = cur;
    }

    fn wdt_reschedule(&mut self) {
        self.cancel_event(EV_WDT);
        if !self.wdt.running() {
            return;
        }
        let d = 0xFFu8.wrapping_sub(self.wdt.tcnt) as u64 + 1;
        let when = (self.wdt.tick + d) << self.wdt.period_shift();
        self.schedule_event(EV_WDT, when);
    }

    pub(crate) fn wdt_event(&mut self, host: &mut dyn Host, _when: u64, now: u64) {
        self.wdt_sync(host, now);
        self.wdt_reschedule();
    }

    /// `by_watchdog`: 감시 타이머가 만든 리셋 (WRST/RSTOE 값을 지킨다).
    pub(crate) fn wdt_reset(&mut self, by_watchdog: bool) {
        self.cancel_event(EV_WDT);
        self.wdt.tcsr = 0;
        self.wdt.tcnt = 0;
        if !by_watchdog {
            self.wdt.rstcsr = 0;
        }
        self.wdt.ovf_read = false;
        self.wdt.tick = 0;
        self.wdt.now = 0;
        self.wdt_update_request();
    }

    pub fn wdt_tcsr(&mut self, host: &mut dyn Host, now: u64) -> u8 {
        self.wdt_sync(host, now);
        self.wdt.tcsr | 0x18
    }

    pub fn wdt_tcnt(&mut self, host: &mut dyn Host, now: u64) -> u8 {
        self.wdt_sync(host, now);
        self.wdt.tcnt
    }

    pub(crate) fn wdt_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        let now = self.cpu.cycles;
        self.wdt_sync(host, now);
        let w = &mut self.wdt;
        if addr == w.tcsr_addr {
            if w.tcsr & TCSR_OVF != 0 {
                w.ovf_read = true;
            }
            return w.tcsr | 0x18;
        }
        if addr == w.tcsr_addr + 1 {
            return w.tcnt;
        }
        if w.rstcsr_addr != 0 && addr == w.rstcsr_addr + 1 {
            return w.rstcsr | 0x3F;
        }
        0xFF
    }

    pub(crate) fn wdt_write16(&mut self, host: &mut dyn Host, addr: u32, value: u16) {
        let now = self.cpu.cycles;
        self.wdt_sync(host, now);
        let key = (value >> 8) as u8;
        let data = value as u8;
        if addr == self.wdt.tcsr_addr {
            if key == 0xA5 {
                // OVF 는 1 로 읽은 뒤 0 을 써야 지워지고, 소프트웨어가 세울 수는 없다. TME 를 끄면 카운터가 멈추고 0 이 된다.
                let w = &mut self.wdt;
                let mut next = (w.tcsr & TCSR_OVF) | (data & 0x67);
                if data & TCSR_OVF == 0 && w.ovf_read {
                    next &= !TCSR_OVF;
                }
                w.ovf_read = false;
                let was_running = w.running();
                let old_shift = w.period_shift();
                w.tcsr = next;
                if !w.running() {
                    w.tcnt = 0;
                } else if !was_running || w.period_shift() != old_shift {
                    w.tick = w.tick_of(w.now);
                }
                self.wdt_update_request();
                self.wdt_reschedule();
            } else if key == 0x5A {
                self.wdt.tcnt = data;
                self.wdt_reschedule();
            }
            // 다른 비밀번호: 둘 다 안 바뀐다.
        } else if self.wdt.rstcsr_addr != 0 && addr == self.wdt.rstcsr_addr {
            if key == 0xA5 && data == 0x00 {
                self.wdt.rstcsr &= !RST_WRST;
            } else if key == 0x5A {
                self.wdt.rstcsr = (self.wdt.rstcsr & !RST_RSTOE) | (data & RST_RSTOE);
            }
        }
    }
}

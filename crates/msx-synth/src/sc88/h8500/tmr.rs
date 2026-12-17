// made in Kim.T.W. 수정일 : 2026-12-10
//! 8비트 타이머 (원본 `tmr.cpp`; H8/510 설명서 11장).
//!
//! 레지스터 (기준 위치): +0 TCR, +1 TCSR (깃발은 1 로 읽은 뒤 0 을 쓰면 지워진다), +2 TCORA, +3 TCORB, +4 TCNT.
//! 클록: 멈춤, phi/8, phi/64, phi/1024, 또는 TMCI 핀의 모서리. TCNT 는 비교 일치 A·B 나 TMRI 핀 오름에서 지울 수 있다.
//! TMO 출력은 OS3-OS0 에 따라 일치 때 바뀐다 (A·B 가 함께 맞으면 토글 > 1 > 0 > 그대로).
//! FRT 와 같은 게으른 모델이다.

use super::cpu::EV_TMR;
use super::intc::irq;
use super::regs::Layout;
use super::H8500;

pub const TCR_CMIEB: u8 = 0x80;
pub const TCR_CMIEA: u8 = 0x40;
pub const TCR_OVIE: u8 = 0x20;
pub const TCSR_CMFB: u8 = 0x80;
pub const TCSR_CMFA: u8 = 0x40;
pub const TCSR_OVF: u8 = 0x20;

const NO_TICK: u64 = u64::MAX;

/// 8비트 타이머.
#[derive(Clone, Copy, Debug)]
pub struct Tmr {
    base: u32,
    tcr: u8,
    /// 비트 4 는 0 으로 저장하고 1 로 읽힌다.
    tcsr: u8,
    flags_read: u8,
    tcora: u8,
    tcorb: u8,
    tcnt: u8,
    tick: u64,
    now: u64,
    out: bool,
}

impl Tmr {
    pub const fn new(lay: &Layout) -> Self {
        Tmr { base: lay.tmr_base, tcr: 0, tcsr: 0, flags_read: 0, tcora: 0xFF, tcorb: 0xFF, tcnt: 0, tick: 0, now: 0, out: false }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    /// 0 = 내부 클록 없음.
    const fn period_shift(&self) -> u32 {
        match self.tcr & 7 {
            1 => 3,
            2 => 6,
            3 => 10,
            _ => 0,
        }
    }

    const fn internal_clock(&self) -> bool {
        self.period_shift() != 0
    }

    const fn tick_of(&self, t: u64) -> u64 {
        t >> self.period_shift()
    }

    fn ticks_to_next_special(&self) -> u64 {
        let a = self.tcora.wrapping_sub(self.tcnt) as u64 + 1;
        let b = self.tcorb.wrapping_sub(self.tcnt) as u64 + 1;
        let o = 0xFFu8.wrapping_sub(self.tcnt) as u64 + 1;
        a.min(b).min(o)
    }

    fn transition(&mut self) {
        let match_a = self.tcnt == self.tcora;
        let match_b = self.tcnt == self.tcorb;
        let cclr = (self.tcr >> 3) & 3;
        let clear = (cclr == 1 && match_a) || (cclr == 2 && match_b);
        let overflow = self.tcnt == 0xFF && !clear;
        if match_a {
            self.tcsr |= TCSR_CMFA;
        }
        if match_b {
            self.tcsr |= TCSR_CMFB;
        }
        if overflow {
            self.tcsr |= TCSR_OVF;
        }
        // 출력: 일치한 비교기의 OS 필드가 동작을 요청한다. 둘이 함께 맞으면 토글 > 1 > 0 > 그대로 (표 11-4).
        let mut action = 0u8;
        if match_a {
            action = action.max(self.tcsr & 3);
        }
        if match_b {
            action = action.max((self.tcsr >> 2) & 3);
        }
        match action {
            1 => self.out = false,
            2 => self.out = true,
            3 => self.out = !self.out,
            _ => {}
        }
        self.tcnt = if clear { 0 } else { self.tcnt.wrapping_add(1) };
    }

    fn sync_inner(&mut self, now: u64) {
        if now <= self.now {
            return;
        }
        self.now = now;
        if !self.internal_clock() {
            return;
        }
        let cur = self.tick_of(now);
        while self.tick < cur {
            let d = self.ticks_to_next_special();
            if self.tick + d > cur {
                break;
            }
            self.tcnt = self.tcnt.wrapping_add((d - 1) as u8);
            self.tick += d;
            self.transition();
        }
        self.tcnt = self.tcnt.wrapping_add((cur - self.tick) as u8);
        self.tick = cur;
    }
}

impl H8500 {
    fn tmr_update_requests(&mut self) {
        let t = self.tmr;
        self.set_request(irq::TMR_CMIA, t.tcsr & TCSR_CMFA != 0 && t.tcr & TCR_CMIEA != 0);
        self.set_request(irq::TMR_CMIB, t.tcsr & TCSR_CMFB != 0 && t.tcr & TCR_CMIEB != 0);
        self.set_request(irq::TMR_OVI, t.tcsr & TCSR_OVF != 0 && t.tcr & TCR_OVIE != 0);
    }

    fn tmr_sync(&mut self, now: u64) {
        if now <= self.tmr.now {
            return;
        }
        self.tmr.sync_inner(now);
        if self.tmr.internal_clock() {
            self.tmr_update_requests();
        }
    }

    fn tmr_reschedule(&mut self) {
        self.cancel_event(EV_TMR);
        let t = self.tmr;
        if !t.internal_clock() {
            return;
        }
        let mut best = NO_TICK;
        let mut consider = |v: u8, enabled: bool| {
            if enabled {
                best = best.min(v.wrapping_sub(t.tcnt) as u64 + 1);
            }
        };
        consider(t.tcora, t.tcr & TCR_CMIEA != 0 && t.tcsr & TCSR_CMFA == 0);
        consider(t.tcorb, t.tcr & TCR_CMIEB != 0 && t.tcsr & TCSR_CMFB == 0);
        consider(0xFF, t.tcr & TCR_OVIE != 0 && t.tcsr & TCSR_OVF == 0);
        if best == NO_TICK {
            return;
        }
        let when = (t.tick + best) << t.period_shift();
        self.schedule_event(EV_TMR, when);
    }

    pub(crate) fn tmr_event(&mut self, _when: u64, now: u64) {
        self.tmr_sync(now);
        self.tmr_reschedule();
    }

    /// TMCI 핀 모서리.
    pub fn tmr_external_clock_edge(&mut self, rising: bool) {
        let cks = self.tmr.tcr & 7;
        let counts = (cks == 5 && rising) || (cks == 6 && !rising) || cks == 7;
        if !counts {
            return;
        }
        self.tmr.transition();
        self.tmr_update_requests();
    }

    /// TMRI 핀 오름 (CCLR = 11 일 때 카운터를 지운다).
    pub fn tmr_external_reset_edge(&mut self) {
        if (self.tmr.tcr >> 3) & 3 != 3 {
            return;
        }
        let now = self.cpu.cycles;
        self.tmr_sync(now);
        self.tmr.tcnt = 0;
        self.tmr_reschedule();
    }

    /// TMO 출력 수준.
    pub fn tmr_output(&mut self) -> bool {
        let now = self.cpu.cycles;
        self.tmr_sync(now);
        self.tmr.out
    }

    pub fn tmr_tcnt(&mut self, now: u64) -> u8 {
        self.tmr_sync(now);
        self.tmr.tcnt
    }

    pub fn tmr_tcsr(&mut self, now: u64) -> u8 {
        self.tmr_sync(now);
        self.tmr.tcsr | 0x10
    }

    pub(crate) fn tmr_dtc_clear(&mut self, src: usize) {
        if src == irq::TMR_CMIA {
            self.tmr.tcsr &= !TCSR_CMFA;
        } else if src == irq::TMR_CMIB {
            self.tmr.tcsr &= !TCSR_CMFB;
        }
        self.tmr_update_requests();
        self.tmr_reschedule();
    }

    pub(crate) fn tmr_reset(&mut self) {
        self.cancel_event(EV_TMR);
        let t = &mut self.tmr;
        t.tcr = 0;
        t.tcsr = 0;
        t.flags_read = 0;
        t.tcora = 0xFF;
        t.tcorb = 0xFF;
        t.tcnt = 0;
        t.tick = 0;
        t.now = 0;
        t.out = false;
        self.tmr_update_requests();
    }

    pub(crate) fn tmr_read8(&mut self, addr: u32) -> u8 {
        let now = self.cpu.cycles;
        self.tmr_sync(now);
        let t = &mut self.tmr;
        match addr.wrapping_sub(t.base) {
            0 => t.tcr,
            1 => {
                t.flags_read |= t.tcsr & 0xE0;
                t.tcsr | 0x10
            }
            2 => t.tcora,
            3 => t.tcorb,
            4 => t.tcnt,
            _ => 0xFF,
        }
    }

    pub(crate) fn tmr_write8(&mut self, addr: u32, v: u8) {
        let now = self.cpu.cycles;
        self.tmr_sync(now);
        let off = addr.wrapping_sub(self.tmr.base);
        match off {
            0 => {
                let t = &mut self.tmr;
                let old = t.period_shift();
                t.tcr = v;
                if t.period_shift() != old && t.internal_clock() {
                    t.tick = t.tick_of(t.now);
                }
                self.tmr_update_requests();
                self.tmr_reschedule();
            }
            1 => {
                let t = &mut self.tmr;
                let mut cleared = 0u8;
                let mut bit = 0x20u8;
                while bit != 0 {
                    if v & bit == 0 && t.flags_read & bit != 0 {
                        cleared |= bit;
                    }
                    bit <<= 1;
                }
                t.tcsr = (t.tcsr & 0xE0 & !cleared) | (v & 0x0F);
                t.flags_read &= !cleared;
                self.tmr_update_requests();
                self.tmr_reschedule();
            }
            2 => {
                self.tmr.tcora = v;
                self.tmr_reschedule();
            }
            3 => {
                self.tmr.tcorb = v;
                self.tmr_reschedule();
            }
            4 => {
                self.tmr.tcnt = v;
                self.tmr_reschedule();
            }
            _ => {}
        }
    }
}

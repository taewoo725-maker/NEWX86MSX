// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7034 의 16비트 타이머 펄스 유닛 ITU, 채널 5개 — gearmulator (GPL-3.0) `source/cpu/sh2/itu.cpp`, `itu.hpp` 이식
//! (SH7032/34 설명서 10장).
//!
//! 레지스터 (H'5FFFF00-H'5FFFF3F): +00 TSTR, +01 TSNC, +02 TMDR, +03 TFCR, +31 TOCR.
//! 채널 바탕 +0 TCR, +1 TIOR, +2 TIER, +3 TSR (깃발은 1 로 읽은 뒤 0 을 쓰면 지워짐), +4 TCNT, +6 GRA, +8 GRB
//! (채널 3·4 는 +A BRA, +C BRB). 채널 바탕: +04 (0), +0E (1), +18 (2), +22 (3), +32 (4).
//!
//! 시간 모델 (MTU 와 같음): 안쪽 클록이면 계수기는 N 상태마다 1 씩 오른다 (TPSC 0-3 → N = 1, 2, 4, 8).
//! GRA·GRB 에 닿음(IMFA·IMFB, CCLR 이 고른 레지스터면 한 클록 머문 뒤 0), H'FFFF 에서 넘침(OVF) 사이에는 계수가 시간의 일차식이라
//! 레지스터 접근 때 느긋하게 맞추고, 허가된 인터럽트를 낼 수 있는 가장 이른 시각 하나만 사건으로 올린다.
//! 바깥 클록(TPSC2 = 1)은 [`Machine::itu_tclk`] 의 모서리로 센다.
//! 저장만 하는 것: TIOR (비교 출력·입력 캡처 핀 없음), TSNC·TMDR·TFCR·TOCR (동기·PWM·버퍼·상보 모드), BRA·BRB.

use super::super::cpu::EV_MTU;
use super::super::intc::irq;
use super::super::Machine;

pub const BASE: u32 = 0x05FF_FF00;
pub const CHANNELS: usize = 5;
const CH_OFF: [u32; CHANNELS] = [0x04, 0x0E, 0x18, 0x22, 0x32];
const R_TCR: u32 = 0;
const R_TIOR: u32 = 1;
const R_TIER: u32 = 2;
const R_TSR: u32 = 3;
const R_TCNT: u32 = 4;
const R_GRA: u32 = 6;
const R_GRB: u32 = 8;
const R_BRA: u32 = 10;
const R_BRB: u32 = 12;
const CCLR_MASK: u8 = 0x60;
const CKEG_MASK: u8 = 0x18;
const IMFA: u8 = 0x01;
const IMFB: u8 = 0x02;
const OVF: u8 = 0x04;
const FLAG_MASK: u8 = 0x07;
const NEVER: u64 = u64::MAX;
const SRC_A: [usize; CHANNELS] = [irq::TGI0A, irq::TGI1A, irq::TGI2A, irq::TGI3A, irq::TGI4A];
const SRC_B: [usize; CHANNELS] = [irq::TGI0B, irq::TGI1B, irq::TGI2B, irq::TGI3B, irq::TGI4B];
const SRC_V: [usize; CHANNELS] = [irq::TCI0V, irq::TCI1V, irq::TCI2V, irq::TCI3V, irq::TCI4V];

/// `v` 에서 `t` 까지의 계수 (같으면 한 바퀴).
const fn up_to(v: u16, t: u16) -> u64 {
    if t > v {
        (t - v) as u64
    } else {
        0x1_0000 - v as u64 + t as u64
    }
}

#[derive(Clone, Copy, Debug)]
struct Chan {
    tcr: u8,
    tior: u8,
    tier: u8,
    tsr: u8,
    tsr_read: u8,
    tcnt: u16,
    gra: u16,
    grb: u16,
    bra: u16,
    brb: u16,
    /// 계수를 마지막으로 맞춘 클록 눈금
    tick: u64,
}

impl Chan {
    const fn new() -> Self {
        Chan { tcr: 0, tior: 0x08, tier: 0xF8, tsr: 0xF8, tsr_read: 0, tcnt: 0, gra: 0xFFFF, grb: 0xFFFF, bra: 0xFFFF, brb: 0xFFFF, tick: 0 }
    }

    const fn ch_end(ch: usize) -> u32 {
        CH_OFF[ch] + if ch >= 3 { 14 } else { 10 }
    }

    /// `ticks` 번 센다: CCLR 레지스터 값에 머문 다음 눈금은 +1 대신 0, GRA·GRB 에 닿으면 IMFA·IMFB, 넘치면 OVF.
    fn advance(&mut self, mut ticks: u64) {
        let cclr = (self.tcr & CCLR_MASK) >> 5;
        let clr_a = cclr == 1;
        let clr_b = cclr == 2;
        while ticks != 0 {
            let at_clear = (clr_a && self.tcnt == self.gra) || (clr_b && self.tcnt == self.grb);
            let mut d = if at_clear { 1 } else { 0x1_0000 - self.tcnt as u64 };
            if !at_clear {
                d = d.min(up_to(self.tcnt, self.gra)).min(up_to(self.tcnt, self.grb));
            }
            if d > ticks {
                self.tcnt = self.tcnt.wrapping_add(ticks as u16);
                break;
            }
            ticks -= d;
            if at_clear {
                self.tcnt = 0;
            } else {
                let nv = self.tcnt as u32 + d as u32;
                if nv >= 0x1_0000 {
                    self.tsr |= OVF;
                }
                self.tcnt = nv as u16;
            }
            if self.tcnt == self.gra {
                self.tsr |= IMFA;
            }
            if self.tcnt == self.grb {
                self.tsr |= IMFB;
            }
        }
    }

    /// 다음 특별한 눈금까지의 거리. `enabled_only` 면 허가된 인터럽트를 내는 것만. 없으면 `NEVER`.
    fn distance(&self, enabled_only: bool) -> u64 {
        let cclr = (self.tcr & CCLR_MASK) >> 5;
        let clr_a = cclr == 1;
        let clr_b = cclr == 2;
        let mut v = self.tcnt;
        let mut total = 0u64;
        for _ in 0..8 {
            let at_clear = (clr_a && v == self.gra) || (clr_b && v == self.grb);
            let mut d = if at_clear { 1 } else { 0x1_0000 - v as u64 };
            if !at_clear {
                d = d.min(up_to(v, self.gra)).min(up_to(v, self.grb));
            }
            total += d;
            let mut wrap = false;
            let nv = if at_clear {
                0
            } else {
                let n = v as u32 + d as u32;
                wrap = n >= 0x1_0000;
                n as u16
            };
            let a = nv == self.gra;
            let b = nv == self.grb;
            if !enabled_only {
                return total;
            }
            if (a && self.tier & IMFA != 0) || (b && self.tier & IMFB != 0) || (wrap && self.tier & OVF != 0) {
                return total;
            }
            v = nv;
        }
        NEVER
    }
}

/// ITU 상태.
#[derive(Clone, Copy, Debug)]
pub struct Itu {
    now: u64,
    tstr: u8,
    tsnc: u8,
    tmdr: u8,
    tfcr: u8,
    tocr: u8,
    ch: [Chan; CHANNELS],
    tclk_high: [bool; 4],
}

impl Itu {
    pub const fn new() -> Self {
        Itu { now: 0, tstr: 0, tsnc: 0, tmdr: 0, tfcr: 0, tocr: 0xFF, ch: [Chan::new(); CHANNELS], tclk_high: [false; 4] }
    }

    const fn running(&self, ch: usize) -> bool {
        (self.tstr >> ch) & 1 != 0
    }

    const fn internal(&self, ch: usize) -> bool {
        self.ch[ch].tcr & 0x04 == 0
    }

    const fn shift(&self, ch: usize) -> u32 {
        (self.ch[ch].tcr & 3) as u32
    }

    const fn tick_of(&self, ch: usize, now: u64) -> u64 {
        now >> self.shift(ch)
    }

    /// TSTR.
    pub const fn tstr(&self) -> u8 {
        self.tstr
    }
}

impl Default for Itu {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn itu_reset(&mut self) {
        self.cancel_event(EV_MTU);
        let tclk = self.itu.tclk_high;
        self.itu = Itu::new();
        self.itu.tclk_high = tclk;
        for ch in 0..CHANNELS {
            self.itu_update_request(ch);
        }
    }

    fn itu_update_request(&mut self, ch: usize) {
        let c = self.itu.ch[ch];
        self.set_request(SRC_A[ch], c.tsr & IMFA != 0 && c.tier & IMFA != 0);
        self.set_request(SRC_B[ch], c.tsr & IMFB != 0 && c.tier & IMFB != 0);
        self.set_request(SRC_V[ch], c.tsr & OVF != 0 && c.tier & OVF != 0);
    }

    fn itu_sync(&mut self, now: u64) {
        if now <= self.itu.now {
            return;
        }
        self.itu.now = now;
        for ch in 0..CHANNELS {
            if !self.itu.running(ch) || !self.itu.internal(ch) {
                continue;
            }
            let tick = self.itu.tick_of(ch, now);
            if tick > self.itu.ch[ch].tick {
                let d = tick - self.itu.ch[ch].tick;
                self.itu.ch[ch].advance(d);
                self.itu.ch[ch].tick = tick;
                self.itu_update_request(ch);
            }
        }
    }

    /// 돌고 있는 안쪽 클록 채널 중 허가된 가장 이른 특별 눈금에 사건 하나.
    fn itu_reschedule(&mut self) {
        self.cancel_event(EV_MTU);
        let mut best = NEVER;
        for ch in 0..CHANNELS {
            if !self.itu.running(ch) || !self.itu.internal(ch) {
                continue;
            }
            let d = self.itu.ch[ch].distance(true);
            if d == NEVER {
                continue;
            }
            best = best.min((self.itu.ch[ch].tick + d) << self.itu.shift(ch));
        }
        if best != NEVER {
            self.schedule_event(EV_MTU, best);
        }
    }

    pub(crate) fn itu_event(&mut self, now: u64) {
        self.itu_sync(now);
        self.itu_reschedule();
    }

    /// 바깥 클록 핀 TCLKA-D (`n` = 0-3) 수준.
    pub fn itu_tclk(&mut self, n: usize, high: bool) {
        if n >= 4 || self.itu.tclk_high[n] == high {
            return;
        }
        self.itu.tclk_high[n] = high;
        self.itu_sync(self.cpu.cyc);
        for ch in 0..CHANNELS {
            let c = self.itu.ch[ch];
            if !self.itu.running(ch) || self.itu.internal(ch) || (c.tcr & 3) as usize != n {
                continue;
            }
            let ckeg = (c.tcr & CKEG_MASK) >> 3;
            let count = ckeg >= 2 || (ckeg == 0 && high) || (ckeg == 1 && !high);
            if count {
                self.itu.ch[ch].advance(1);
                self.itu_update_request(ch);
            }
        }
    }

    /// DMAC 이 IMIAn 요청을 처리했다: 깃발을 지운다 (9.3.2).
    pub(crate) fn itu_dmac_clear(&mut self, src: usize) {
        for ch in 0..CHANNELS {
            if SRC_A[ch] != src {
                continue;
            }
            self.itu.ch[ch].tsr &= !IMFA;
            self.itu_update_request(ch);
        }
        self.itu_reschedule();
    }

    /// 지금의 TCNT.
    pub fn itu_tcnt(&mut self, ch: usize) -> u16 {
        self.itu_sync(self.cpu.cyc);
        self.itu.ch[ch % CHANNELS].tcnt
    }

    /// 지금의 TSR.
    pub fn itu_tsr(&mut self, ch: usize) -> u8 {
        self.itu_sync(self.cpu.cyc);
        self.itu.ch[ch % CHANNELS].tsr
    }

    pub const fn itu_tstr(&self) -> u8 {
        self.itu.tstr()
    }

    // --- 레지스터 ---------------------------------------------------------------

    fn itu_channel_of(off: u32) -> Option<usize> {
        (0..CHANNELS).find(|&ch| off >= CH_OFF[ch] && off < Chan::ch_end(ch))
    }

    pub(crate) fn itu_read8(&mut self, addr: u32) -> u8 {
        self.itu_sync(self.cpu.cyc);
        let off = addr.wrapping_sub(BASE);
        match off {
            0x00 => return self.itu.tstr | 0xE0,
            0x01 => return self.itu.tsnc | 0xE0,
            0x02 => return self.itu.tmdr | 0x80,
            0x03 => return self.itu.tfcr | 0xC0,
            0x31 => return self.itu.tocr | 0xFC,
            _ => {}
        }
        let Some(ch) = Self::itu_channel_of(off) else { return 0xFF };
        let r = off - CH_OFF[ch];
        if r >= R_TCNT && (r - R_TCNT) & 1 != 0 {
            return self.itu_read16(addr & !1) as u8; // 16비트 레지스터의 아래 바이트
        }
        let c = &mut self.itu.ch[ch];
        match r {
            R_TCR => c.tcr | 0x80,
            R_TIOR => c.tior | 0x88,
            R_TIER => c.tier | 0xF8,
            R_TSR => {
                c.tsr_read |= c.tsr & FLAG_MASK;
                c.tsr | 0xF8
            }
            _ => (self.itu_read16(addr) >> 8) as u8, // 16비트 레지스터의 위 바이트
        }
    }

    pub(crate) fn itu_read16(&mut self, addr: u32) -> u16 {
        self.itu_sync(self.cpu.cyc);
        let off = addr.wrapping_sub(BASE);
        if let Some(ch) = Self::itu_channel_of(off) {
            let c = self.itu.ch[ch];
            return match off - CH_OFF[ch] {
                R_TCNT => c.tcnt,
                R_GRA => c.gra,
                R_GRB => c.grb,
                R_BRA => c.bra,
                R_BRB => c.brb,
                // 제어 바이트 둘
                _ => ((self.itu_read8(addr) as u16) << 8) | self.itu_read8(addr + 1) as u16,
            };
        }
        if off <= 0x03 || off == 0x30 || off == 0x31 {
            return ((self.itu_read8(addr) as u16) << 8) | self.itu_read8(addr + 1) as u16;
        }
        0xFFFF
    }

    pub(crate) fn itu_write8(&mut self, addr: u32, value: u8) {
        let now = self.cpu.cyc;
        self.itu_sync(now);
        let off = addr.wrapping_sub(BASE);
        match off {
            0x00 => {
                let started = value & !self.itu.tstr & 0x1F;
                self.itu.tstr = value & 0x1F;
                for ch in 0..CHANNELS {
                    if (started >> ch) & 1 != 0 {
                        self.itu.ch[ch].tick = self.itu.tick_of(ch, now);
                    }
                }
                self.itu_reschedule();
                return;
            }
            0x01 => {
                self.itu.tsnc = value & 0x1F;
                return;
            }
            0x02 => {
                self.itu.tmdr = value & 0x7F;
                return;
            }
            0x03 => {
                self.itu.tfcr = value & 0x3F;
                return;
            }
            0x31 => {
                self.itu.tocr = value & 0x03;
                return;
            }
            _ => {}
        }
        let Some(ch) = Self::itu_channel_of(off) else { return };
        match off - CH_OFF[ch] {
            R_TCR => {
                self.itu.ch[ch].tcr = value & 0x7F;
                // 새 분주는 다음 경계부터 센다
                let t = self.itu.tick_of(ch, now);
                self.itu.ch[ch].tick = t;
            }
            R_TIOR => self.itu.ch[ch].tior = value & 0x77,
            R_TIER => {
                self.itu.ch[ch].tier = value & FLAG_MASK;
                self.itu_update_request(ch);
            }
            R_TSR => {
                // 먼저 1 로 읽은 깃발만 지워진다.
                let c = &mut self.itu.ch[ch];
                let clear = c.tsr_read & !value & FLAG_MASK;
                c.tsr &= !clear;
                c.tsr_read &= !clear;
                self.itu_update_request(ch);
            }
            r => {
                let base = BASE + CH_OFF[ch] + ((r - R_TCNT) & !1) + R_TCNT;
                let old = self.itu_read16(base);
                let w = if addr & 1 != 0 { (old & 0xFF00) | value as u16 } else { (old & 0x00FF) | ((value as u16) << 8) };
                self.itu_write16(base, w);
                return;
            }
        }
        self.itu_reschedule();
    }

    pub(crate) fn itu_write16(&mut self, addr: u32, value: u16) {
        let now = self.cpu.cyc;
        self.itu_sync(now);
        let off = addr.wrapping_sub(BASE);
        if let Some(ch) = Self::itu_channel_of(off) {
            match off - CH_OFF[ch] {
                R_TCNT => {
                    self.itu.ch[ch].tcnt = value;
                    let t = self.itu.tick_of(ch, now);
                    self.itu.ch[ch].tick = t;
                }
                R_GRA => self.itu.ch[ch].gra = value,
                R_GRB => self.itu.ch[ch].grb = value,
                R_BRA => {
                    self.itu.ch[ch].bra = value;
                    return;
                }
                R_BRB => {
                    self.itu.ch[ch].brb = value;
                    return;
                }
                _ => {
                    self.itu_write8(addr, (value >> 8) as u8);
                    self.itu_write8(addr + 1, value as u8);
                    return;
                }
            }
            self.itu_reschedule();
            return;
        }
        if off <= 0x03 || off == 0x30 {
            self.itu_write8(addr, (value >> 8) as u8);
            self.itu_write8(addr + 1, value as u8);
        }
    }
}

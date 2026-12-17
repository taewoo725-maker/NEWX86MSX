// made in Kim.T.W. 수정일 : 2026-12-10
//! 컴페어 매치 타이머 (원본 `cmt.cpp`; SH7014 설명서 15장).
//!
//! 16비트 계수기 둘이 phi/8, /32, /128, /512 (CMCSR 의 CKS1-0) 로 센다 (CMSTR 의 STR 이 켜진 동안).
//! CMCNT 가 CMCOR 와 같을 때 다음 클록이 오면 0 으로 돌아가고 CMF 가 선다 (주기 = CMCOR + 1 클록).
//! CMF 와 CMIE 가 모두 서 있는 동안 CMI0/CMI1 을 요청한다. CMF 는 1 로 읽은 뒤 0 을 쓰면 지워진다.
//! 레지스터: CMSTR H'FFFF83D0, CMCSR0 83D2, CMCNT0 83D4, CMCOR0 83D6, CMCSR1 83D8, CMCNT1 83DA, CMCOR1 83DC.
//! 계수기는 시각의 일차식이라 레지스터에 닿을 때 맞추고, 사건은 채널마다 하나(다음 인터럽트 가능 일치)만 둔다.

use super::cpu::EV_CMT0;
use super::intc::irq;
use super::Machine;

pub const BASE: u32 = 0xFFFF_83D0;
const CMSTR: u32 = BASE;
const CMCSR0: u32 = BASE + 2;
const CMCNT0: u32 = BASE + 4;
const CMCOR0: u32 = BASE + 6;
const CMCSR1: u32 = BASE + 8;
const CMCNT1: u32 = BASE + 10;
const CMCOR1: u32 = BASE + 12;
const CMF: u16 = 0x0080;
const CMIE: u16 = 0x0040;
const CKS_MASK: u16 = 0x0003;

/// 채널 하나.
#[derive(Clone, Copy, Debug)]
pub struct CmtChannel {
    pub cmcsr: u16,
    pub cmcnt: u16,
    pub cmcor: u16,
    cmf_read: bool,
    tick: u64,
    now: u64,
}

impl CmtChannel {
    const fn new() -> Self {
        CmtChannel { cmcsr: 0, cmcnt: 0, cmcor: 0xFFFF, cmf_read: false, tick: 0, now: 0 }
    }
    const fn shift(&self) -> u32 {
        3 + 2 * (self.cmcsr & CKS_MASK) as u32
    }
}

/// 컴페어 매치 타이머.
#[derive(Clone, Copy, Debug)]
pub struct Cmt {
    pub cmstr: u16,
    pub ch: [CmtChannel; 2],
}

impl Cmt {
    pub const fn new() -> Self {
        Cmt { cmstr: 0, ch: [CmtChannel::new(); 2] }
    }
    const fn running(&self, c: usize) -> bool {
        (self.cmstr >> c) & 1 != 0
    }
}

impl Default for Cmt {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn cmt_reset(&mut self) {
        self.cmt.cmstr = 0;
        for c in 0..2 {
            self.cancel_event(EV_CMT0 + c);
            self.cmt.ch[c] = CmtChannel::new();
            self.cmt_update_request(c);
        }
    }

    /// `now` 의 CMCNT.
    pub fn cmt_cmcnt(&mut self, c: usize, now: u64) -> u16 {
        self.cmt_sync(c & 1, now);
        self.cmt.ch[c & 1].cmcnt
    }

    /// `now` 의 CMCSR.
    pub fn cmt_cmcsr(&mut self, c: usize, now: u64) -> u16 {
        self.cmt_sync(c & 1, now);
        self.cmt.ch[c & 1].cmcsr
    }

    /// 계수기는 STR 이 켜진 동안 분주기 경계마다 하나 센다. 일치까지는 (CMCOR - 값) mod 2^16 + 1 번이다.
    fn cmt_sync(&mut self, c: usize, now: u64) {
        let running = self.cmt.running(c);
        let ch = &mut self.cmt.ch[c];
        if now <= ch.now {
            return;
        }
        ch.now = now;
        if !running {
            return;
        }
        let cur = now >> ch.shift();
        let elapsed = cur - ch.tick;
        let to_match = ch.cmcor.wrapping_sub(ch.cmcnt) as u64 + 1;
        let mut matched = false;
        if to_match <= elapsed {
            ch.cmcsr |= CMF;
            ch.cmcnt = ((elapsed - to_match) % (ch.cmcor as u64 + 1)) as u16;
            matched = true;
        } else {
            ch.cmcnt = ch.cmcnt.wrapping_add(elapsed as u16);
        }
        ch.tick = cur;
        if matched {
            self.cmt_update_request(c);
        }
    }

    fn cmt_update_request(&mut self, c: usize) {
        let cs = self.cmt.ch[c].cmcsr;
        self.set_request(if c == 0 { irq::CMI0 } else { irq::CMI1 }, cs & CMF != 0 && cs & CMIE != 0);
    }

    /// 사건은 채널마다 하나: CMI 를 일으킬 수 있는 다음 일치.
    fn cmt_reschedule(&mut self, c: usize) {
        self.cancel_event(EV_CMT0 + c);
        let ch = self.cmt.ch[c];
        if !self.cmt.running(c) || ch.cmcsr & CMIE == 0 || ch.cmcsr & CMF != 0 {
            return;
        }
        let to_match = ch.cmcor.wrapping_sub(ch.cmcnt) as u64 + 1;
        self.schedule_event(EV_CMT0 + c, (ch.tick + to_match) << ch.shift());
    }

    pub(crate) fn cmt_event(&mut self, c: usize, now: u64) {
        self.cmt_sync(c, now);
        self.cmt_reschedule(c);
    }

    fn cmt_write_cmstr(&mut self, value: u16) {
        let now = self.cpu.cyc;
        self.cmt_sync(0, now);
        self.cmt_sync(1, now);
        let old = self.cmt.cmstr;
        self.cmt.cmstr = value & 3;
        for c in 0..2 {
            // 멈췄던 채널을 켜면 다음 분주기 경계부터 센다.
            if self.cmt.running(c) && (old >> c) & 1 == 0 {
                let ch = &mut self.cmt.ch[c];
                ch.tick = ch.now >> ch.shift();
            }
            self.cmt_reschedule(c);
        }
    }

    fn cmt_write_cmcsr(&mut self, c: usize, value: u16, mask: u16) {
        self.cmt_sync(c, self.cpu.cyc);
        let ch = &mut self.cmt.ch[c];
        if mask & 0x00FF != 0 {
            // CMF: 1 로 읽은 뒤 0 을 쓰면 지워진다. 1 을 쓸 수는 없다.
            let mut flag = ch.cmcsr & CMF;
            if value & CMF == 0 && ch.cmf_read {
                flag = 0;
            }
            ch.cmf_read = false;
            let old_shift = ch.shift();
            ch.cmcsr = flag | (value & (CMIE | CKS_MASK));
            if ch.shift() != old_shift {
                ch.tick = ch.now >> ch.shift();
            }
        }
        self.cmt_update_request(c);
        self.cmt_reschedule(c);
    }

    fn cmt_write_cmcnt(&mut self, c: usize, value: u16, mask: u16) {
        self.cmt_sync(c, self.cpu.cyc);
        let ch = &mut self.cmt.ch[c];
        ch.cmcnt = (ch.cmcnt & !mask) | (value & mask);
        self.cmt_reschedule(c);
    }

    pub(crate) fn cmt_read16(&mut self, addr: u32) -> u16 {
        match addr {
            CMSTR => self.cmt.cmstr,
            CMCSR0 | CMCSR1 => {
                let c = (addr == CMCSR1) as usize;
                self.cmt_sync(c, self.cpu.cyc);
                let ch = &mut self.cmt.ch[c];
                if ch.cmcsr & CMF != 0 {
                    ch.cmf_read = true;
                }
                ch.cmcsr
            }
            CMCNT0 | CMCNT1 => {
                let c = (addr == CMCNT1) as usize;
                self.cmt_sync(c, self.cpu.cyc);
                self.cmt.ch[c].cmcnt
            }
            CMCOR0 => self.cmt.ch[0].cmcor,
            CMCOR1 => self.cmt.ch[1].cmcor,
            _ => 0xFFFF,
        }
    }

    pub(crate) fn cmt_read8(&mut self, addr: u32) -> u8 {
        let v = self.cmt_read16(addr & !1);
        if addr & 1 != 0 {
            v as u8
        } else {
            (v >> 8) as u8
        }
    }

    pub(crate) fn cmt_write16(&mut self, addr: u32, value: u16) {
        match addr {
            CMSTR => self.cmt_write_cmstr(value),
            CMCSR0 => self.cmt_write_cmcsr(0, value, 0xFFFF),
            CMCSR1 => self.cmt_write_cmcsr(1, value, 0xFFFF),
            CMCNT0 => self.cmt_write_cmcnt(0, value, 0xFFFF),
            CMCNT1 => self.cmt_write_cmcnt(1, value, 0xFFFF),
            CMCOR0 | CMCOR1 => {
                let c = (addr == CMCOR1) as usize;
                self.cmt_sync(c, self.cpu.cyc);
                self.cmt.ch[c].cmcor = value;
                self.cmt_reschedule(c);
            }
            _ => {}
        }
    }

    pub(crate) fn cmt_write8(&mut self, addr: u32, value: u8) {
        let reg = addr & !1;
        let mask: u16 = if addr & 1 != 0 { 0x00FF } else { 0xFF00 };
        let v: u16 = if addr & 1 != 0 { value as u16 } else { (value as u16) << 8 };
        match reg {
            CMSTR => {
                if addr & 1 != 0 {
                    self.cmt_write_cmstr(v); // 위 바이트는 모두 예약
                }
            }
            CMCSR0 => self.cmt_write_cmcsr(0, v, mask),
            CMCSR1 => self.cmt_write_cmcsr(1, v, mask),
            CMCNT0 => self.cmt_write_cmcnt(0, v, mask),
            CMCNT1 => self.cmt_write_cmcnt(1, v, mask),
            CMCOR0 | CMCOR1 => {
                let c = (reg == CMCOR1) as usize;
                self.cmt_sync(c, self.cpu.cyc);
                let ch = &mut self.cmt.ch[c];
                ch.cmcor = (ch.cmcor & !mask) | v;
                self.cmt_reschedule(c);
            }
            _ => {}
        }
    }
}

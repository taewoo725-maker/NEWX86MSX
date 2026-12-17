// made in Kim.T.W. 수정일 : 2026-12-10
//! H8/570 의 PWM 타이머 (원본 `pwm.cpp`; 설명서 10장).
//!
//! 16비트 올림 카운터 TMR 이 phi, phi/4, phi/8, phi/16 (TCR.CKS) 으로 세고 OCR0-OCR2 와 비교한다.
//! TMR == OCRn 다음 카운트 클록에서 출력 데이터 ODRn 이 출력 래치 ODL 로 옮겨지고 (한 비트 또는 여섯 비트 모두, TCR.OMS),
//! TMSR 의 OCFn 이 서며, FRM 이 켜져 있으면 OCR0 일치가 TMR 을 지운다 (주기 OCR0 + 1). OCFn 과 OCIEn 이 OCIn 을 요청한다.
//! TRE0/TRE2 는 OCR0/OCR2 일치를 ISP 의 ICFH6/ICFH7 로 보낸다 ([`Host::pwm_route`]).
//!
//! 레지스터 (H'FEA0-H'FEAD): TCR, TMSR, ODL, ODR0-2, OCR0H/L, OCR1H/L, OCR2H/L, TMRH/L. 16비트는 TEMP 를 거쳐(위 바이트 먼저) 쓴다. TMR 도 같은 식으로 읽는다.
//! 카운터는 상태 시계의 게으른 함수이고, 사건 하나가 다음 일치를 가리킨다.

use super::cpu::EV_PWM;
use super::intc::irq;
use super::regs::Layout;
use super::{Host, H8500};

pub const TCR_TCE: u8 = 0x80;
pub const TCR_FRM: u8 = 0x40;
pub const TCR_OMS: u8 = 0x08;
pub const TMSR_TRE2: u8 = 0x80;
pub const TMSR_TRE0: u8 = 0x40;
pub const TMSR_OCIE2: u8 = 0x20;
pub const TMSR_OCIE1: u8 = 0x10;
pub const TMSR_OCIE0: u8 = 0x08;

/// PWM 타이머 (H8/570).
#[derive(Clone, Copy, Debug)]
pub struct Pwm {
    base: u32,
    tcr: u8,
    tmsr: u8,
    odl: u8,
    odr: [u8; 3],
    ocr: [u16; 3],
    tmr: u16,
    temp: u8,
    ocf_read: u8,
    tick: u64,
}

impl Pwm {
    pub const fn new(lay: &Layout) -> Self {
        Pwm { base: lay.pwm570_base, tcr: 0, tmsr: 0, odl: 0, odr: [0; 3], ocr: [0xFFFF; 3], tmr: 0, temp: 0, ocf_read: 0, tick: 0 }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }
    pub const fn tcr(&self) -> u8 {
        self.tcr
    }
    pub const fn tmsr(&self) -> u8 {
        self.tmsr
    }
    pub const fn odl(&self) -> u8 {
        self.odl
    }
    pub const fn ocr(&self, i: usize) -> u16 {
        self.ocr[i]
    }

    const fn shift(&self) -> u32 {
        const K: [u8; 4] = [0, 2, 3, 4];
        K[((self.tcr >> 4) & 3) as usize] as u32
    }

    const fn running(&self) -> bool {
        self.tcr & TCR_TCE != 0
    }

    /// 다음 일치까지의 카운트 틱 (1..65536).
    fn ticks_to_next_match(&self) -> u32 {
        let mut k = 0x10000u32;
        for i in 0..3 {
            // 일치 i 는 TMR == OCRi 다음 틱에 확인된다.
            let ki = ((self.ocr[i] as u32).wrapping_sub(self.tmr as u32) & 0xFFFF) + 1;
            if ki < k {
                k = ki;
            }
        }
        k
    }
}

impl H8500 {
    fn pwm_update_requests(&mut self) {
        let p = self.pwm570;
        self.set_request(irq::PWM_OCF0, p.tmsr & TMSR_OCIE0 != 0 && p.tmsr & 0x01 != 0);
        self.set_request(irq::PWM_OCF1, p.tmsr & TMSR_OCIE1 != 0 && p.tmsr & 0x02 != 0);
        self.set_request(irq::PWM_OCF2, p.tmsr & TMSR_OCIE2 != 0 && p.tmsr & 0x04 != 0);
    }

    fn pwm_match(&mut self, host: &mut dyn Host, i: usize) {
        // ODRi -> ODL: 한 비트(비트 i) 또는 여섯 비트 모두 (OMS). 동시 병렬 전송은 OCR0 이 이기므로 오름차순으로 적용한다.
        let p = &mut self.pwm570;
        if p.tcr & TCR_OMS != 0 {
            p.odl = p.odr[i] & 0x3F;
        } else {
            p.odl = (p.odl & !(1u8 << i)) | (p.odr[i] & (1u8 << i));
        }
        p.tmsr |= 1u8 << i;
        if i == 0 && p.tcr & TCR_FRM != 0 {
            p.tmr = 0;
        }
        let route = (i == 0 && p.tmsr & TMSR_TRE0 != 0) || (i == 2 && p.tmsr & TMSR_TRE2 != 0);
        if route {
            host.pwm_route(i as u8);
            self.apply_pins(host);
        }
        self.pwm_update_requests();
    }

    /// `now` 까지의 TMR 을 맞추며 일치를 모두 처리한다.
    fn pwm_sync(&mut self, host: &mut dyn Host, now: u64) {
        if !self.pwm570.running() {
            self.pwm570.tick = now;
            return;
        }
        let sh = self.pwm570.shift();
        loop {
            let ticks = now.wrapping_sub(self.pwm570.tick) >> sh;
            if now < self.pwm570.tick || ticks == 0 {
                return;
            }
            let k = self.pwm570.ticks_to_next_match() as u64;
            if ticks < k {
                self.pwm570.tmr = self.pwm570.tmr.wrapping_add(ticks as u16);
                self.pwm570.tick += ticks << sh;
                return;
            }
            // 일치 다음 틱까지 나아간다.
            let at = self.pwm570.tmr.wrapping_add((k - 1) as u16);
            self.pwm570.tick += k << sh;
            self.pwm570.tmr = at.wrapping_add(1);
            for i in 0..3 {
                if self.pwm570.ocr[i] == at {
                    self.pwm_match(host, i);
                }
            }
        }
    }

    fn pwm_reschedule(&mut self) {
        self.cancel_event(EV_PWM);
        if !self.pwm570.running() {
            return;
        }
        let when = self.pwm570.tick + ((self.pwm570.ticks_to_next_match() as u64) << self.pwm570.shift());
        self.schedule_event(EV_PWM, when);
    }

    pub(crate) fn pwm570_event_host(&mut self, host: &mut dyn Host, _when: u64, now: u64) {
        self.pwm_sync(host, now);
        self.pwm_reschedule();
    }

    pub(crate) fn pwm_reset(&mut self) {
        self.cancel_event(EV_PWM);
        let now = self.cpu.cycles;
        let p = &mut self.pwm570;
        p.tcr = 0;
        p.tmsr = 0;
        p.odl = 0;
        p.odr = [0; 3];
        p.ocr = [0xFFFF; 3];
        p.tmr = 0;
        p.temp = 0;
        p.ocf_read = 0;
        p.tick = now;
        self.pwm_update_requests();
    }

    /// `now` 시각의 TMR.
    pub fn pwm_tmr(&mut self, host: &mut dyn Host, now: u64) -> u16 {
        self.pwm_sync(host, now);
        self.pwm570.tmr
    }

    pub(crate) fn pwm_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        let off = addr.wrapping_sub(self.pwm570.base);
        match off {
            0 => self.pwm570.tcr,
            1 => {
                let p = &mut self.pwm570;
                p.ocf_read = p.tmsr & 0x07;
                p.tmsr
            }
            2 => self.pwm570.odl | 0xC0,
            3..=5 => self.pwm570.odr[(off - 3) as usize] | 0xC0,
            6 | 8 | 10 => (self.pwm570.ocr[((off - 6) / 2) as usize] >> 8) as u8,
            7 | 9 | 11 => self.pwm570.ocr[((off - 7) / 2) as usize] as u8,
            12 => {
                let now = self.cpu.cycles;
                self.pwm_sync(host, now);
                let p = &mut self.pwm570;
                p.temp = p.tmr as u8;
                (p.tmr >> 8) as u8
            }
            13 => self.pwm570.temp,
            _ => 0xFF,
        }
    }

    pub(crate) fn pwm_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        let off = addr.wrapping_sub(self.pwm570.base);
        let now = self.cpu.cycles;
        self.pwm_sync(host, now);
        match off {
            0 => {
                self.pwm570.tcr = v;
                self.pwm570.tick = now; // 멈췄거나 클록이 바뀐 카운터는 여기서 다시 시작한다
            }
            1 => {
                // OCFn 은 1 로 읽은 뒤 0 을 써서 지운다. 나머지 비트는 보통이다.
                let p = &mut self.pwm570;
                p.tmsr = (v & 0xF8) | (p.tmsr & 0x07 & (v | !p.ocf_read));
                p.ocf_read = 0;
                self.pwm_update_requests();
            }
            2 => self.pwm570.odl = v & 0x3F,
            3..=5 => self.pwm570.odr[(off - 3) as usize] = v & 0x3F,
            6 | 8 | 10 | 12 => self.pwm570.temp = v,
            7 | 9 | 11 => {
                let p = &mut self.pwm570;
                p.ocr[((off - 7) / 2) as usize] = ((p.temp as u16) << 8) | v as u16;
            }
            13 => {
                let p = &mut self.pwm570;
                p.tmr = ((p.temp as u16) << 8) | v as u16;
            }
            _ => {}
        }
        self.pwm_reschedule();
    }

    pub(crate) fn pwm_write16(&mut self, host: &mut dyn Host, addr: u32, value: u16) {
        self.pwm_write8(host, addr, (value >> 8) as u8);
        self.pwm_write8(host, addr + 1, value as u8);
    }
}

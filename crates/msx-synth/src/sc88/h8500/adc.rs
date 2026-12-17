// made in Kim.T.W. 수정일 : 2026-12-10
//! A/D 변환기 (원본 `adc.cpp`; H8/510 설명서 14장).
//!
//! 레지스터 (기준 H'FE90): ADDRA-ADDRD (16비트, 10비트 결과를 왼쪽 맞춤: AD9-2 는 위 바이트, AD1-0 은 아래 바이트의 비트 7-6.
//! 아래 바이트는 위 바이트를 읽은 뒤 TEMP 로 읽는다), +8 ADCSR (ADF ADIE ADST SCAN CKS CH2 CH1 CH0), +9 ADCR (TRGE 만 저장, 나머지는 1).
//!
//! 단일 모드는 고른 채널을 한 번 변환하고 (CKS = 0 이면 266상태, 1 이면 134상태) ADF 를 세우고 ADST 를 지운다.
//! 스캔 모드는 AN0..ANn 을 돌며 변환하고 (처음 266/134, 이후 256/128) 한 바퀴마다 ADF 를 세운다. ADI = ADF & ADIE.
//! 아날로그 값은 변환이 끝날 때 [`Host::adc_sample`] 로 받는다 (없으면 [`H8500::adc_set_input`] 으로 둔 값).
//!
//! 게으른 모델: 변환은 레지스터에 닿을 때 한꺼번에 마무리하고, 사건은 프로그램이 모듈을 읽지 않고도 볼 수 있는 변화 (ADF 오름, 단일 모드 ADST 내림)에만 올린다.

use super::cpu::EV_ADC;
use super::intc::irq;
use super::regs::Layout;
use super::{ChipModel, Host, H8500};

pub const ADCSR_ADF: u8 = 0x80;
pub const ADCSR_ADIE: u8 = 0x40;
pub const ADCSR_ADST: u8 = 0x20;
pub const ADCSR_SCAN: u8 = 0x10;
pub const ADCSR_CKS: u8 = 0x08;
pub const ADCR_TRGE: u8 = 0x80;

/// A/D 변환기.
#[derive(Clone, Copy, Debug)]
pub struct Adc {
    base: u32,
    ch_mask: u8,
    addr: [u16; 4],
    inputs: [u16; 4],
    adcsr: u8,
    adcr: u8,
    temp: u8,
    channel: u32,
    end: u64,
    now: u64,
}

impl Adc {
    pub const fn new(lay: &Layout, model: ChipModel) -> Self {
        Adc {
            base: lay.adc_base,
            // H8/532 는 입력이 여덟 개 (스캔 묶음 둘이 결과 레지스터 넷을 나눠 쓴다)
            ch_mask: if matches!(model, ChipModel::H8_532) { 7 } else { 3 },
            addr: [0; 4],
            inputs: [0; 4],
            adcsr: 0,
            adcr: 0,
            temp: 0,
            channel: 0,
            end: 0,
            now: 0,
        }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    /// 채널 `ch` 의 최근 변환 결과 (왼쪽 맞춤 16비트).
    pub const fn result(&self, ch: usize) -> u16 {
        self.addr[ch & 3]
    }

    const fn conversion_states(&self, first: bool) -> u64 {
        if self.adcsr & ADCSR_CKS != 0 {
            if first {
                134
            } else {
                128
            }
        } else if first {
            266
        } else {
            256
        }
    }

    const fn result_index(&self) -> usize {
        (self.channel & 3) as usize
    }

    const fn first_channel(&self) -> u32 {
        if self.adcsr & ADCSR_SCAN != 0 {
            (self.adcsr & self.ch_mask & !3) as u32
        } else {
            (self.adcsr & self.ch_mask) as u32
        }
    }

    const fn last_channel(&self) -> u32 {
        (self.adcsr & self.ch_mask) as u32
    }
}

impl H8500 {
    /// 호스트가 아날로그 입력 값을 둔다 (10비트, 채널 0..3).
    pub fn adc_set_input(&mut self, ch: usize, value10: u16) {
        self.adc.inputs[ch & 3] = value10 & 0x3FF;
    }

    fn adc_sample(&mut self, host: &mut dyn Host, ch: u32) -> u16 {
        match host.adc_sample(ch as u8) {
            Some(v) => v & 0x3FF,
            None => self.adc.inputs[(ch & 3) as usize],
        }
    }

    fn adc_update_request(&mut self) {
        let on = self.adc.adcsr & ADCSR_ADF != 0 && self.adc.adcsr & ADCSR_ADIE != 0;
        self.set_request(irq::ADI, on);
    }

    fn adc_sync(&mut self, host: &mut dyn Host, now: u64) {
        if now < self.adc.now {
            return;
        }
        self.adc.now = now;
        if self.adc.end == 0 || now < self.adc.end {
            return;
        }
        if self.adc.adcsr & ADCSR_SCAN == 0 {
            // 단일 변환: 결과 하나, ADF, ADST 내림.
            let ch = self.adc.channel;
            let v = self.adc_sample(host, ch) << 6;
            let i = self.adc.result_index();
            self.adc.addr[i] = v;
            self.adc.adcsr |= ADCSR_ADF;
            self.adc.adcsr &= !ADCSR_ADST;
            self.adc.end = 0;
            self.adc_update_request();
            return;
        }
        // 스캔: end 이후 `n` 번의 변환이 끝났다 (묶음을 돌며).
        let t = self.adc.conversion_states(false);
        let n = (now - self.adc.end) / t + 1;
        let first = self.adc.first_channel() as u64;
        let last = self.adc.last_channel() as u64;
        let g = last - first + 1;
        let pos = self.adc.channel as u64 - first;
        let wraps = (pos + n) / g;
        let done = n.min(g);
        for i in 0..done {
            // 마지막 `done` 번의 변환을 차례로: 각 레지스터는 가장 최근 변환값을 가진다.
            let ch = (first + (pos + n - done + i) % g) as u32;
            let v = self.adc_sample(host, ch) << 6;
            self.adc.addr[(ch & 3) as usize] = v;
        }
        if wraps != 0 {
            self.adc.adcsr |= ADCSR_ADF;
        }
        self.adc.channel = (first + (pos + n) % g) as u32;
        self.adc.end += n * t;
        self.adc_update_request();
    }

    fn adc_start(&mut self, at: u64) {
        self.adc.end = at + self.adc.conversion_states(true);
        self.adc_reschedule();
    }

    fn adc_stop(&mut self) {
        self.adc.end = 0;
        self.adc_reschedule();
    }

    /// 눈에 보이는 영향이 있는 다음 변환 완료에 사건 하나.
    fn adc_reschedule(&mut self) {
        self.cancel_event(EV_ADC);
        if self.adc.end == 0 {
            return;
        }
        let mut at = self.adc.end;
        if self.adc.adcsr & ADCSR_SCAN != 0 {
            if self.adc.adcsr & ADCSR_ADF != 0 {
                return; // 이후 바퀴는 결과만 갱신한다
            }
            at += (self.adc.last_channel() as u64 - self.adc.channel as u64) * self.adc.conversion_states(false);
        }
        self.schedule_event(EV_ADC, at);
    }

    pub(crate) fn adc_event(&mut self, host: &mut dyn Host, _when: u64, now: u64) {
        self.adc_sync(host, now);
        self.adc_reschedule();
    }

    /// ADTRG 핀의 하강 모서리: TRGE 가 켜져 있으면 변환을 시작한다.
    pub fn adc_trigger(&mut self, host: &mut dyn Host) {
        let now = self.cpu.cycles;
        self.adc_sync(host, now);
        if self.adc.adcr & ADCR_TRGE == 0 || self.adc.adcsr & ADCSR_ADST != 0 {
            return;
        }
        self.adc.adcsr |= ADCSR_ADST;
        self.adc.channel = self.adc.first_channel();
        self.adc_start(now);
    }

    /// 변환 중인가.
    pub fn adc_converting(&mut self, host: &mut dyn Host) -> bool {
        let now = self.cpu.cycles;
        self.adc_sync(host, now);
        self.adc.adcsr & ADCSR_ADST != 0
    }

    /// `now` 시각의 ADCSR.
    pub fn adc_adcsr(&mut self, host: &mut dyn Host, now: u64) -> u8 {
        self.adc_sync(host, now);
        self.adc.adcsr
    }

    pub(crate) fn adc_dtc_clear(&mut self, host: &mut dyn Host) {
        let now = self.cpu.cycles;
        self.adc_sync(host, now);
        self.adc.adcsr &= !ADCSR_ADF;
        self.adc_update_request();
        self.adc_reschedule();
    }

    pub(crate) fn adc_reset(&mut self) {
        self.cancel_event(EV_ADC);
        let a = &mut self.adc;
        a.addr = [0; 4];
        a.adcsr = 0;
        a.adcr = 0;
        a.temp = 0;
        a.channel = 0;
        a.end = 0;
        a.now = 0;
        self.adc_update_request();
    }

    pub(crate) fn adc_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        let now = self.cpu.cycles;
        self.adc_sync(host, now);
        let a = &mut self.adc;
        let off = addr.wrapping_sub(a.base);
        if off < 8 {
            let r = a.addr[(off >> 1) as usize];
            if off & 1 == 0 {
                a.temp = r as u8;
                return (r >> 8) as u8;
            }
            return a.temp;
        }
        if off == 8 {
            return a.adcsr;
        }
        if off == 9 {
            return a.adcr | 0x7F;
        }
        0xFF
    }

    pub(crate) fn adc_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        let now = self.cpu.cycles;
        self.adc_sync(host, now);
        let off = addr.wrapping_sub(self.adc.base);
        if off == 8 {
            let was_running = self.adc.adcsr & ADCSR_ADST != 0;
            // ADF 는 0 을 써서 지운다. 1 을 쓰면 이미 선 깃발은 남지만 소프트웨어가 세울 수는 없다
            // (펌웨어는 한 번의 쓰기로 ADF 를 지키고, 이어지는 시작 쓰기가 낡은 깃발을 버리길 기대한다).
            let next = (v & 0x7F) | (self.adc.adcsr & v & ADCSR_ADF);
            self.adc.adcsr = next;
            let running = next & ADCSR_ADST != 0;
            // 스캔 중에 채널 필드를 다시 쓰면(ADST 는 그대로) 새로 고른 묶음으로 옮긴다. 진행 중 변환은 끝나고,
            // 스캔은 묶음의 첫 채널부터 이어가서 `channel` 이 first..last 밖에 있지 않게 한다.
            if running && was_running && (self.adc.channel < self.adc.first_channel() || self.adc.channel > self.adc.last_channel()) {
                self.adc.channel = self.adc.first_channel();
            }
            if running && !was_running {
                self.adc.channel = self.adc.first_channel();
                self.adc_start(now);
            } else if !running && was_running {
                self.adc_stop();
            } else {
                self.adc_reschedule();
            }
            self.adc_update_request();
        } else if off == 9 {
            self.adc.adcr = v & ADCR_TRGE;
        }
        // ADDRA-ADDRD 는 읽기 전용.
    }
}

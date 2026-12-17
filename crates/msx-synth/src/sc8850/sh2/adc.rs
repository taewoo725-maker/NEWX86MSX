// made in Kim.T.W. 수정일 : 2026-12-13
//! A/D 변환기 (원본 `adc.cpp` 의 중속 판 `AdcMidSpeed`; SH7016/17 설명서 14장).
//!
//! ADDRA-D H'FFFF8420-27 (10비트를 왼쪽에 붙여 담음), ADCSR 8428, ADCR 8429 (TRGE 만 저장).
//! SH7042 는 같은 변환기가 둘이고 제어 레지스터가 섞여 있다: 0번 ADDRA-D 8400, ADCSR0 8410, ADCR0 8412 · 1번 ADDRA-D 8408, ADCSR1 8411,
//! ADCR1 8413, 1번의 끝 인터럽트는 ADI1. 그래서 주소·인터럽트 원천·사건 칸을 변환기마다 들고 있다 ([`Adc::unit`]).
//! 1번 변환기의 표본은 [`Host::adc_sample`] 에 채널 번호 + 8 로 묻는다.
//! 변환 한 번: 표본 잡기(tD+tSPL) → 변환 끝(tCONV). 처음 변환과 이어지는 변환의 시간이 다르다 (표 14.4).
//! 단일 모드는 채널 CH 하나, 스캔 모드는 그 묶음의 처음부터 CH 까지 차례로 변환한다. 끝나면 ADF 가 서고
//! ADIE 면 ADI 를 요청한다. 표본 값은 [`Machine::set_adc_input`] 으로 둔 값이거나 [`Host::adc_sample`] 이 준 값이다.
//! MTU 의 TTGE 신호가 변환을 시작시킨다 (TRGE = 1 일 때, 14.4.4).

use super::cpu::{EV_ADC, EV_ADC1};
use super::intc::irq;
use super::{Host, Machine};

/// SH7042 0번 변환기의 ADDRA
pub const BASE_7042: u32 = 0xFFFF_8400;

pub const BASE: u32 = 0xFFFF_8420;
pub const ADCSR: u32 = BASE + 8;
pub const ADCR: u32 = BASE + 9;
const ADF: u8 = 0x80;
const ADIE: u8 = 0x40;
const ADST: u8 = 0x20;
const SCAN: u8 = 0x10;
const CKS: u8 = 0x08;
const CH_MASK: u8 = 0x07;
const TRGE: u8 = 0x80;
/// 표 14.4, CKS 별: 처음 변환의 표본 잡기 끝 · 변환 끝, 이어지는 변환의 표본 잡기 끝 · 변환 끝.
const FIRST_HOLD: [u64; 2] = [81, 41];
const FIRST_END: [u64; 2] = [266, 134];
const NEXT_HOLD: [u64; 2] = [64, 32];
const NEXT_END: [u64; 2] = [256, 128];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Sampling,
    Converting,
}

/// A/D 변환기 상태.
#[derive(Clone, Copy, Debug)]
pub struct Adc {
    /// ADDRA 주소 · ADCSR 주소 · ADCR 주소
    base: u32,
    adcsr_addr: u32,
    adcr_addr: u32,
    /// 끝 인터럽트 원천
    src: usize,
    /// 사건 칸
    ev: usize,
    /// 표본을 물을 때 채널 번호에 더하는 값 (1번 변환기 = 8)
    sample_base: u8,
    addr: [u16; 4],
    inputs: [u16; 8],
    adcsr: u8,
    adcr: u8,
    temp: u8,
    adf_read: bool,
    dma_clear_pending: bool,
    phase: Phase,
    first: bool,
    next_at: u64,
    channel: u8,
    held: u16,
    now: u64,
    /// 지금 올려 둔 사건 시각 (0 = 없음)
    event_at: u64,
    event_on: bool,
}

impl Adc {
    /// SH7016/17 의 변환기 하나 (SH7034 도 주소를 옮겨 이것을 쓴다)
    pub const fn new() -> Self {
        Self::unit(BASE, ADCSR, ADCR, irq::ADI, EV_ADC, 0)
    }

    /// SH7042 의 변환기 `n` (0 또는 1)
    pub const fn sh7042(n: usize) -> Self {
        if n == 0 {
            Self::unit(BASE_7042, BASE_7042 + 0x10, BASE_7042 + 0x12, irq::ADI, EV_ADC, 0)
        } else {
            Self::unit(BASE_7042 + 8, BASE_7042 + 0x11, BASE_7042 + 0x13, irq::ADI1, EV_ADC1, 8)
        }
    }

    /// 주소·원천·사건 칸을 정해 만든다
    pub const fn unit(base: u32, adcsr_addr: u32, adcr_addr: u32, src: usize, ev: usize, sample_base: u8) -> Self {
        Adc {
            base,
            adcsr_addr,
            adcr_addr,
            src,
            ev,
            sample_base,
            addr: [0; 4],
            inputs: [0; 8],
            adcsr: 0,
            adcr: 0,
            temp: 0,
            adf_read: false,
            dma_clear_pending: false,
            phase: Phase::Idle,
            first: false,
            next_at: 0,
            channel: 0,
            held: 0,
            now: 0,
            event_at: 0,
            event_on: false,
        }
    }

    const fn cks(&self) -> usize {
        if self.adcsr & CKS != 0 {
            1
        } else {
            0
        }
    }

    /// 변환 결과 레지스터.
    pub const fn result(&self, i: usize) -> u16 {
        self.addr[i & 3]
    }

    /// 같은 자리(주소·원천·사건 칸)의 처음 상태. 핀 전압은 리셋과 무관하다.
    const fn fresh(&self) -> Self {
        let mut a = Self::unit(self.base, self.adcsr_addr, self.adcr_addr, self.src, self.ev, self.sample_base);
        a.inputs = self.inputs;
        a
    }
}

impl Default for Adc {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn adc_reset(&mut self, u: usize) {
        self.cancel_event(self.adc[u].ev);
        self.adc[u] = self.adc[u].fresh();
        self.adc_update_request(u);
    }

    /// AN`channel` 의 아날로그 값(10비트)을 지금부터 바꾼다 (0번 변환기). 이미 지난 표본 시각은 이전 값을 본다.
    pub fn set_adc_input(&mut self, host: &mut dyn Host, channel: usize, value10: u16) {
        self.set_adc_unit_input(host, 0, channel, value10);
    }

    /// 변환기 `u` (SH7042 는 0, 1) 의 입력 값
    pub fn set_adc_unit_input(&mut self, host: &mut dyn Host, u: usize, channel: usize, value10: u16) {
        let u = u & 1;
        self.adc_sync(host, u, self.cpu.cyc);
        self.adc[u].inputs[channel & 7] = value10 & 0x3FF;
    }

    /// 변환이 도는 중인가 (0번 변환기).
    pub fn adc_converting(&mut self, host: &mut dyn Host) -> bool {
        self.adc_sync(host, 0, self.cpu.cyc);
        self.adc[0].phase != Phase::Idle
    }

    /// 지금의 ADCSR (0번 변환기).
    pub fn adc_adcsr(&mut self, host: &mut dyn Host) -> u8 {
        self.adc_sync(host, 0, self.cpu.cyc);
        self.adc[0].adcsr
    }

    fn adc_sync(&mut self, host: &mut dyn Host, u: usize, now: u64) {
        if now > self.adc[u].now {
            self.adc[u].now = now;
        }
        while self.adc[u].phase != Phase::Idle && self.adc[u].next_at <= now {
            let at = self.adc[u].next_at;
            self.adc_step(host, u, at);
        }
        self.adc_arm(u);
    }

    fn adc_arm(&mut self, u: usize) {
        let ev = self.adc[u].ev;
        if self.adc[u].phase == Phase::Idle {
            self.cancel_event(ev);
            self.adc[u].event_on = false;
            return;
        }
        if self.adc[u].event_on && self.adc[u].event_at == self.adc[u].next_at {
            return;
        }
        self.cancel_event(ev);
        self.adc[u].event_at = self.adc[u].next_at;
        self.adc[u].event_on = true;
        let at = self.adc[u].next_at;
        self.schedule_event(ev, at);
    }

    pub(crate) fn adc_event(&mut self, host: &mut dyn Host, u: usize, now: u64) {
        self.adc[u].event_on = false;
        self.adc_sync(host, u, now);
    }

    fn adc_start_run(&mut self, u: usize, at: u64) {
        let a = &mut self.adc[u];
        // 단일 모드: 채널 CH, 스캔 모드: 묶음의 첫 채널 (14.4.2).
        a.channel = if a.adcsr & SCAN != 0 { a.adcsr & 4 } else { a.adcsr & CH_MASK };
        a.first = true;
        a.phase = Phase::Sampling;
        a.next_at = at + FIRST_HOLD[a.cks()];
    }

    fn adc_step(&mut self, host: &mut dyn Host, u: usize, at: u64) {
        let k = self.adc[u].cks();
        if self.adc[u].phase == Phase::Sampling {
            let ch = self.adc[u].channel;
            let v = match host.adc_sample(ch + self.adc[u].sample_base) {
                Some(v) => v & 0x3FF,
                None => self.adc[u].inputs[ch as usize],
            };
            let a = &mut self.adc[u];
            a.held = v;
            a.phase = Phase::Converting;
            a.next_at = at + if a.first { FIRST_END[k] - FIRST_HOLD[k] } else { NEXT_END[k] - NEXT_HOLD[k] };
            a.first = false;
            return;
        }
        // 변환 끝: 10비트를 묶음의 데이터 레지스터에 왼쪽으로 붙여 넣는다.
        let a = &mut self.adc[u];
        a.addr[(a.channel & 3) as usize] = a.held << 6;
        if a.adcsr & SCAN != 0 {
            if (a.channel & 3) >= (a.adcsr & 3) {
                a.adcsr |= ADF; // 고른 채널을 모두 변환했다
                a.channel = a.adcsr & 4;
            } else {
                a.channel += 1;
            }
            a.phase = Phase::Sampling;
            a.next_at = at + NEXT_HOLD[k];
        } else {
            a.adcsr |= ADF;
            a.adcsr &= !ADST;
            a.phase = Phase::Idle;
        }
        self.adc_update_request(u);
    }

    /// DMAC 가 ADI 요청을 받아들인 뒤 모듈 레지스터에 처음 닿으면 ADF 가 지워진다 (14.2.2).
    fn adc_access(&mut self, u: usize) {
        if !self.adc[u].dma_clear_pending {
            return;
        }
        self.adc[u].dma_clear_pending = false;
        self.adc[u].adcsr &= !ADF;
        self.adc_update_request(u);
    }

    fn adc_update_request(&mut self, u: usize) {
        let a = &self.adc[u];
        let on = a.adcsr & ADF != 0 && a.adcsr & ADIE != 0;
        self.set_request(a.src, on);
    }

    /// DMAC 이 ADI 를 받아들였다 (0번 변환기만 DMAC 원천이다).
    pub(crate) fn adc_dmac_activated(&mut self, host: &mut dyn Host) {
        self.adc_sync(host, 0, self.cpu.cyc);
        self.adc[0].dma_clear_pending = true;
    }

    /// MTU 의 변환 시작 요청 (0번 변환기, TRGE = 1 이고 변환 중이 아닐 때).
    pub(crate) fn adc_trigger(&mut self, host: &mut dyn Host) {
        let now = self.cpu.cyc;
        self.adc_sync(host, 0, now);
        if self.adc[0].adcr & TRGE == 0 || self.adc[0].adcsr & ADST != 0 {
            return;
        }
        self.adc[0].adcsr |= ADST;
        self.adc_start_run(0, now);
        self.adc_arm(0);
    }

    pub(crate) fn adc_read8(&mut self, host: &mut dyn Host, u: usize, a: u32) -> u8 {
        self.adc_sync(host, u, self.cpu.cyc);
        self.adc_access(u);
        let off = a.wrapping_sub(self.adc[u].base);
        if off < 8 {
            // 14.3: 위 바이트를 읽으면 아래 바이트가 TEMP 에 잡힌다.
            let r = self.adc[u].addr[(off >> 1) as usize];
            if off & 1 == 0 {
                self.adc[u].temp = r as u8;
                return (r >> 8) as u8;
            }
            return self.adc[u].temp;
        }
        if a == self.adc[u].adcsr_addr {
            if self.adc[u].adcsr & ADF != 0 {
                self.adc[u].adf_read = true;
            }
            return self.adc[u].adcsr;
        }
        if a == self.adc[u].adcr_addr {
            return self.adc[u].adcr | 0x7F;
        }
        0xFF
    }

    /// 데이터 레지스터의 낱말 읽기는 TEMP 를 거치지 않고 한꺼번에 읽는다. 그 밖은 바이트 둘.
    pub(crate) fn adc_read16(&mut self, host: &mut dyn Host, u: usize, a: u32) -> u16 {
        let off = a.wrapping_sub(self.adc[u].base);
        if off < 8 {
            self.adc_sync(host, u, self.cpu.cyc);
            self.adc_access(u);
            let r = self.adc[u].addr[(off >> 1) as usize];
            self.adc[u].temp = r as u8;
            return r;
        }
        let hi = self.adc_read8(host, u, a) as u16;
        let lo = self.adc_read8(host, u, a.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    pub(crate) fn adc_write8(&mut self, host: &mut dyn Host, u: usize, a: u32, v: u8) {
        let now = self.cpu.cyc;
        self.adc_sync(host, u, now);
        self.adc_access(u);
        if a == self.adc[u].adcsr_addr {
            let old = self.adc[u].adcsr;
            let mut next = (old & ADF) | (v & 0x7F);
            if v & ADF == 0 && self.adc[u].adf_read {
                next &= !ADF; // 1 로 읽은 뒤 0 을 씀
            }
            self.adc[u].adf_read = false;
            self.adc[u].adcsr = next;
            if next & ADST != 0 && old & ADST == 0 {
                self.adc_start_run(u, now);
            } else if next & ADST == 0 && old & ADST != 0 {
                self.adc[u].phase = Phase::Idle;
                self.adc[u].first = false;
            }
            self.adc_update_request(u);
        } else if a == self.adc[u].adcr_addr {
            self.adc[u].adcr = v & TRGE;
        }
        // ADDRA-ADDRD 는 읽기 전용.
        self.adc_arm(u);
    }
}

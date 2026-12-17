// made in Kim.T.W. 수정일 : 2026-12-10
//! 16비트 프리런닝 타이머 (원본 `frt.cpp`; H8/510 설명서 10장).
//!
//! 레지스터 (채널 기준 위치): +0 TCR, +1 TCSR (깃발은 1 로 읽은 뒤 0 을 쓰면 지워진다), +2 FRC, +4 OCRA, +6 OCRB, +8 ICR (읽기 전용).
//! 16비트 레지스터는 8비트 모듈 버스에 있어서 TEMP 래치를 거친다: 쓸 때 위 바이트(래치) 다음 아래 바이트(둘 다 저장),
//! 읽을 때 위 바이트(아래가 래치됨) 다음 아래 바이트(TEMP). OCRA/OCRB 읽기는 TEMP 를 거치지 않는다.
//!
//! 시간 모델: 카운터는 전체 상태 시계의 N번째 상태마다 하나씩 오른다 (N = 4, 8, 32; 외부 클록이면 펄스마다).
//! OCRA·OCRB·H'FFFF 를 벗어나는 "특별한" 틱 사이에서는 카운트가 시간의 일차 함수라서 틱을 돌리지 않고,
//! 레지스터에 닿을 때 게으르게 계산한다. 사건은 인터럽트를 올릴 수 있는 다음 특별 틱에 하나만 올린다.

use super::cpu::EV_FRT0;
use super::intc::irq;
use super::regs::Layout;
use super::H8500;

// TCR 비트
pub const TCR_ICIE: u8 = 0x80;
pub const TCR_OCIEB: u8 = 0x40;
pub const TCR_OCIEA: u8 = 0x20;
pub const TCR_OVIE: u8 = 0x10;
pub const TCR_OEB: u8 = 0x08;
pub const TCR_OEA: u8 = 0x04;
// TCSR 비트
pub const TCSR_ICF: u8 = 0x80;
pub const TCSR_OCFB: u8 = 0x40;
pub const TCSR_OCFA: u8 = 0x20;
pub const TCSR_OVF: u8 = 0x10;
pub const TCSR_OLVLB: u8 = 0x08;
pub const TCSR_OLVLA: u8 = 0x04;
pub const TCSR_IEDG: u8 = 0x02;
pub const TCSR_CCLRA: u8 = 0x01;

const NO_TICK: u64 = u64::MAX;

/// 프리런닝 타이머 한 채널.
#[derive(Clone, Copy, Debug)]
pub struct Frt {
    base: u32,
    /// 이 채널의 첫 IRQ 원천 번호 (ICI, OCIA, OCIB, FOVI 순)
    src: usize,
    tcr: u8,
    tcsr: u8,
    flags_read: u8,
    frc: u16,
    ocra: u16,
    ocrb: u16,
    icr: u16,
    temp: u8,
    tick: u64,
    now: u64,
    out_a: bool,
    out_b: bool,
}

impl Frt {
    pub const fn new(lay: &Layout, ch: usize) -> Self {
        Frt {
            base: lay.frt_base[ch],
            src: irq::FRT1_ICI + 4 * ch,
            tcr: 0,
            tcsr: 0,
            flags_read: 0,
            frc: 0,
            ocra: 0xFFFF,
            ocrb: 0xFFFF,
            icr: 0,
            temp: 0,
            tick: 0,
            now: 0,
            out_a: false,
            out_b: false,
        }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }
    pub const fn ocra(&self) -> u16 {
        self.ocra
    }
    pub const fn ocrb(&self) -> u16 {
        self.ocrb
    }
    pub const fn icr(&self) -> u16 {
        self.icr
    }
    pub const fn tcr(&self) -> u8 {
        self.tcr
    }

    const fn period_shift(&self) -> u32 {
        match self.tcr & 3 {
            0 => 2,
            1 => 3,
            2 => 5,
            _ => 0,
        }
    }

    const fn internal_clock(&self) -> bool {
        self.tcr & 3 != 3
    }

    const fn tick_of(&self, t: u64) -> u64 {
        t >> self.period_shift()
    }

    /// 다음 특별 전환까지의 틱 수. 값 v 를 벗어나는 전환은 (v - frc) mod 2^16 + 1 틱 뒤에 일어난다.
    fn ticks_to_next_special(&self) -> u64 {
        let a = self.ocra.wrapping_sub(self.frc) as u64 + 1;
        let b = self.ocrb.wrapping_sub(self.frc) as u64 + 1;
        let o = 0xFFFFu16.wrapping_sub(self.frc) as u64 + 1;
        a.min(b).min(o)
    }

    /// 카운터가 `frc` 를 가진 채 증가 펄스가 왔다: 일치·지움·넘침 처리.
    fn transition(&mut self) {
        let match_a = self.frc == self.ocra;
        let match_b = self.frc == self.ocrb;
        let clear = match_a && (self.tcsr & TCSR_CCLRA != 0);
        let overflow = self.frc == 0xFFFF && !clear;
        if match_a {
            self.tcsr |= TCSR_OCFA;
            if self.tcr & TCR_OEA != 0 {
                self.out_a = self.tcsr & TCSR_OLVLA != 0;
            }
        }
        if match_b {
            self.tcsr |= TCSR_OCFB;
            if self.tcr & TCR_OEB != 0 {
                self.out_b = self.tcsr & TCSR_OLVLB != 0;
            }
        }
        if overflow {
            self.tcsr |= TCSR_OVF;
        }
        self.frc = if clear { 0 } else { self.frc.wrapping_add(1) };
    }

    /// `now` 까지의 카운터·깃발을 맞춘다 (요청 갱신은 부른 쪽).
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
            self.frc = self.frc.wrapping_add((d - 1) as u16);
            self.tick += d;
            self.transition();
        }
        self.frc = self.frc.wrapping_add((cur - self.tick) as u16);
        self.tick = cur;
    }
}

impl H8500 {
    fn frt_update_requests(&mut self, i: usize) {
        let f = self.frt[i];
        let s = f.src;
        self.set_request(s, f.tcsr & TCSR_ICF != 0 && f.tcr & TCR_ICIE != 0);
        self.set_request(s + 1, f.tcsr & TCSR_OCFA != 0 && f.tcr & TCR_OCIEA != 0);
        self.set_request(s + 2, f.tcsr & TCSR_OCFB != 0 && f.tcr & TCR_OCIEB != 0);
        self.set_request(s + 3, f.tcsr & TCSR_OVF != 0 && f.tcr & TCR_OVIE != 0);
    }

    fn frt_sync(&mut self, i: usize, now: u64) {
        if now <= self.frt[i].now {
            return;
        }
        self.frt[i].sync_inner(now);
        if self.frt[i].internal_clock() {
            self.frt_update_requests(i);
        }
    }

    fn frt_reschedule(&mut self, i: usize) {
        self.cancel_event(EV_FRT0 + i);
        let f = self.frt[i];
        if !f.internal_clock() {
            return;
        }
        // 인터럽트를 올릴 수 있는 전환만 사건이 필요하다. 깃발만 세우는 전환은 나중에 게으르게 되찾는다.
        let mut want = false;
        let mut best = NO_TICK;
        let mut consider = |v: u16, enabled: bool| {
            if !enabled {
                return;
            }
            want = true;
            best = best.min(v.wrapping_sub(f.frc) as u64 + 1);
        };
        consider(f.ocra, f.tcr & TCR_OCIEA != 0 && f.tcsr & TCSR_OCFA == 0);
        consider(f.ocrb, f.tcr & TCR_OCIEB != 0 && f.tcsr & TCSR_OCFB == 0);
        consider(0xFFFF, f.tcr & TCR_OVIE != 0 && f.tcsr & TCSR_OVF == 0);
        if !want {
            return;
        }
        let when = (f.tick + best) << f.period_shift();
        self.schedule_event(EV_FRT0 + i, when);
    }

    pub(crate) fn frt_event(&mut self, i: usize, _when: u64, now: u64) {
        self.frt_sync(i, now);
        self.frt_reschedule(i);
    }

    /// FTI 입력의 모서리 (참 = 오름). IEDG 와 맞으면 잡는다.
    pub fn frt_capture_edge(&mut self, i: usize, rising: bool) {
        if rising != (self.frt[i].tcsr & TCSR_IEDG != 0) {
            return;
        }
        let now = self.cpu.cycles;
        self.frt_sync(i, now);
        // ICF 가 이미 서 있어도 카운트는 복사한다.
        self.frt[i].icr = self.frt[i].frc;
        self.frt[i].tcsr |= TCSR_ICF;
        self.frt_update_requests(i);
    }

    /// FTCI 외부 클록 펄스 하나 (CKS = 3 일 때).
    pub fn frt_external_clock_pulse(&mut self, i: usize) {
        if self.frt[i].internal_clock() {
            return;
        }
        self.frt[i].transition();
        self.frt_update_requests(i);
    }

    /// 출력 비교 핀 A 의 수준.
    pub fn frt_output_a(&mut self, i: usize) -> bool {
        let now = self.cpu.cycles;
        self.frt_sync(i, now);
        self.frt[i].out_a
    }

    pub fn frt_output_b(&mut self, i: usize) -> bool {
        let now = self.cpu.cycles;
        self.frt_sync(i, now);
        self.frt[i].out_b
    }

    /// `now` 시각의 FRC 값.
    pub fn frt_frc(&mut self, i: usize, now: u64) -> u16 {
        self.frt_sync(i, now);
        self.frt[i].frc
    }

    /// `now` 시각의 TCSR 값.
    pub fn frt_tcsr(&mut self, i: usize, now: u64) -> u8 {
        self.frt_sync(i, now);
        self.frt[i].tcsr
    }

    /// DTC 가 처리한 인터럽트의 깃발을 지운다.
    pub(crate) fn frt_dtc_clear(&mut self, i: usize, src: usize) {
        let s = self.frt[i].src;
        if src == s {
            self.frt[i].tcsr &= !TCSR_ICF;
        } else if src == s + 1 {
            self.frt[i].tcsr &= !TCSR_OCFA;
        } else if src == s + 2 {
            self.frt[i].tcsr &= !TCSR_OCFB;
        }
        self.frt_update_requests(i);
        self.frt_reschedule(i);
    }

    pub(crate) fn frt_reset(&mut self, i: usize) {
        self.cancel_event(EV_FRT0 + i);
        let f = &mut self.frt[i];
        f.tcr = 0;
        f.tcsr = 0;
        f.flags_read = 0;
        f.frc = 0;
        f.ocra = 0xFFFF;
        f.ocrb = 0xFFFF;
        f.icr = 0;
        f.temp = 0;
        f.tick = 0;
        f.now = 0;
        f.out_a = false;
        f.out_b = false;
        self.frt_update_requests(i);
    }

    pub(crate) fn frt_read8(&mut self, i: usize, addr: u32) -> u8 {
        let now = self.cpu.cycles;
        self.frt_sync(i, now);
        let f = &mut self.frt[i];
        match addr.wrapping_sub(f.base) {
            0 => f.tcr,
            1 => {
                f.flags_read |= f.tcsr & 0xF0;
                f.tcsr
            }
            2 => {
                f.temp = f.frc as u8;
                (f.frc >> 8) as u8
            }
            3 => f.temp,
            4 => (f.ocra >> 8) as u8,
            5 => f.ocra as u8,
            6 => (f.ocrb >> 8) as u8,
            7 => f.ocrb as u8,
            8 => {
                f.temp = f.icr as u8;
                (f.icr >> 8) as u8
            }
            9 => f.temp,
            _ => 0xFF,
        }
    }

    pub(crate) fn frt_write8(&mut self, i: usize, addr: u32, v: u8) {
        let now = self.cpu.cycles;
        self.frt_sync(i, now);
        let off = addr.wrapping_sub(self.frt[i].base);
        match off {
            0 => {
                // tick 은 옛 클록 단위다: 분주가 바뀌면 다시 맞춘다 (표 10-5 의 전환 잡음은 흉내 내지 않는다).
                let f = &mut self.frt[i];
                let old = f.period_shift();
                f.tcr = v;
                if f.period_shift() != old && f.internal_clock() {
                    f.tick = f.tick_of(f.now);
                }
                self.frt_update_requests(i);
                self.frt_reschedule(i);
            }
            1 => {
                // 아래 4비트는 보통 읽고 쓰기, 깃발은 1 로 읽은 뒤 0 을 쓰면 지워진다 (1 을 써서 세울 수는 없다).
                let f = &mut self.frt[i];
                let mut cleared = 0u8;
                let mut bit = 0x10u8;
                while bit != 0 {
                    if v & bit == 0 && f.flags_read & bit != 0 {
                        cleared |= bit;
                    }
                    bit <<= 1;
                }
                f.tcsr = (f.tcsr & 0xF0 & !cleared) | (v & 0x0F);
                f.flags_read &= !cleared;
                self.frt_update_requests(i);
                self.frt_reschedule(i);
            }
            2 | 4 | 6 => self.frt[i].temp = v,
            3 => {
                let f = &mut self.frt[i];
                f.frc = ((f.temp as u16) << 8) | v as u16;
                self.frt_reschedule(i);
            }
            5 => {
                let f = &mut self.frt[i];
                f.ocra = ((f.temp as u16) << 8) | v as u16;
                self.frt_reschedule(i);
            }
            7 => {
                let f = &mut self.frt[i];
                f.ocrb = ((f.temp as u16) << 8) | v as u16;
                self.frt_reschedule(i);
            }
            _ => {}
        }
    }
}

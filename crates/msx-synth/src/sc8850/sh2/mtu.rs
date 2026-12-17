// made in Kim.T.W. 수정일 : 2026-12-13
//! 멀티 기능 타이머 펄스 유닛 3채널 (원본 `mtu.cpp`; SH7014 설명서 10장), SH7042 는 5채널 (SH7040 설명서 12장).
//!
//! SH7042 의 채널 3·4 는 TGR 넷씩이고 H'FFFF8200 의 섞인 레지스터 덩어리를 나눠 쓴다 (TCR3 +0, TCR4 +1, TMDR +2/3, TIORH/L +4-7,
//! TIER +8/9, TCNT3 +10, TCNT4 +12, TGR3A/B +18/1A, TGR4A/B +1C/1E, TGR3C/D +24/26, TGR4C/D +28/2A, TSR3/4 +2C/2D). CST3/CST4 는 TSTR 비트 6/7.
//! 상보·리셋 동기 PWM 레지스터(TOER, TOCR, TGCR, TCDR, TDDR, TCNTS, TCBR)는 담아 두기만 한다 (원본도 같다).
//!
//! 레지스터: TSTR H'FFFF8240 (CST2-0), TSYR 8241, 채널 기준 H'FFFF8260 (0), 8280 (1), 82A0 (2).
//! 채널 기준 +0 TCR, +1 TMDR, +2 TIOR(H), +3 TIORL(채널 0만), +4 TIER, +5 TSR (깃발은 1 로 읽은 뒤 0 을 쓰면 지워짐),
//! +6 TCNT, +8 TGRA, +A TGRB, +C TGRC, +E TGRD (16비트; C/D 는 채널 0 만).
//!
//! 시간 모델(H8 의 자유 실행 타이머와 같다): 안쪽 클록(N = 1, 4, 16, 64, 256, 1024)으로 세는 계수기는 전체 상태 시계의 N 번째 상태마다 하나 센다.
//! TGR 값을 떠나는 센 것(비교 일치, 지움)이나 H'FFFF 를 떠나는 센 것(넘침) 사이에서는 계수 값이 시각의 일차식이다.
//! 그래서 계수기를 한 번도 "째깍"하지 않고 레지스터에 닿을 때 느긋하게 맞추며, 인터럽트·A/D 시작을 일으킬 수 있는 가장 이른 특별한 센 것 하나만 사건으로 올린다.
//! 채널끼리 얽히므로(동기 지움, 종속) 세 채널을 늘 함께 시간 순서로 맞춘다. 바깥 클록·위상 계수 채널은 핀 호출 때만 센다.
//!
//! 다룬다: 안쪽 클록과 TCLKA-D 바깥 클록(CKEG 모서리), CCLR (TSYR 동기 지움 포함), 동기 쓰기, 보통 / PWM1 / PWM2 / 위상 계수 1-4,
//! 버퍼 동작(BFA/BFB), 출력 비교 0/1/토글, TIOC 핀 입력 캡처, TGF/TCFV/TCFU/TCFD 깃발과 TIER 허가 수준 인터럽트,
//! TTGE A/D 시작, 종속 연결 (채널 1 이 TCNT2 넘침·밑넘침으로 센다).
//! 근사: 채널 0·1 의 TIOR 11xx (다른 채널 원천) 캡처는 일어나지 않는다. 10.7 의 쓰기·계수 겹침은 "그 사이클의 상태를 먼저 맞춘 뒤 접근"으로 줄였다.
//! 출력 핀 변화를 알리는 콜백은 없고 [`Machine::mtu_output`] 으로 지금 수준을 묻는다.

use super::cpu::EV_MTU;
use super::intc::irq;
use super::{Host, Machine};

pub const TSTR: u32 = 0xFFFF_8240;
pub const TSYR: u32 = 0xFFFF_8241;
pub const BASE: [u32; 3] = [0xFFFF_8260, 0xFFFF_8280, 0xFFFF_82A0];
const SPAN: [u32; 3] = [16, 12, 12];
/// SH7042 채널 3·4 의 레지스터 덩어리
pub const BASE34: u32 = 0xFFFF_8200;
/// 덩어리 크기
pub const SPAN34: u32 = 0x30;
const NEVER: u64 = u64::MAX;
/// SH7014/16 의 채널 수
pub const CHANNELS: usize = 3;
/// 채널 수의 최대 (SH7042)
pub const MAX_CHANNELS: usize = 5;
/// 채널 3·4 덩어리 (H'FFFF8200 + 오프셋) → (채널, 채널 기준 레지스터 오프셋). 채널 0xFF = 담아 두기만 하는 레지스터.
const BLOCK34: [(u8, u8); SPAN34 as usize] = [
    (3, TCR as u8), (4, TCR as u8), (3, TMDR as u8), (4, TMDR as u8), // 00-03
    (3, TIOR_H as u8), (3, TIOR_L as u8), (4, TIOR_H as u8), (4, TIOR_L as u8), // 04-07
    (3, TIER as u8), (4, TIER as u8), (0xFF, 0), (0xFF, 0), // 08-0B TOER, TOCR
    (0xFF, 0), (0xFF, 0), (0xFF, 0), (0xFF, 0), // 0C-0F TGCR
    (3, TCNT as u8), (3, TCNT as u8 + 1), (4, TCNT as u8), (4, TCNT as u8 + 1), // 10-13
    (0xFF, 0), (0xFF, 0), (0xFF, 0), (0xFF, 0), // 14-17 TCDR, TDDR
    (3, TGRA as u8), (3, TGRA as u8 + 1), (3, TGRA as u8 + 2), (3, TGRA as u8 + 3), // 18-1B
    (4, TGRA as u8), (4, TGRA as u8 + 1), (4, TGRA as u8 + 2), (4, TGRA as u8 + 3), // 1C-1F
    (0xFF, 0), (0xFF, 0), (0xFF, 0), (0xFF, 0), // 20-23 TCNTS, TCBR
    (3, TGRC as u8), (3, TGRC as u8 + 1), (3, TGRC as u8 + 2), (3, TGRC as u8 + 3), // 24-27
    (4, TGRC as u8), (4, TGRC as u8 + 1), (4, TGRC as u8 + 2), (4, TGRC as u8 + 3), // 28-2B
    (3, TSR as u8), (4, TSR as u8), (0xFF, 0), (0xFF, 0), // 2C-2F
];

const TCR: u32 = 0;
const TMDR: u32 = 1;
const TIOR_H: u32 = 2;
const TIOR_L: u32 = 3;
const TIER: u32 = 4;
const TSR: u32 = 5;
const TCNT: u32 = 6;
const TGRA: u32 = 8;
const TGRC: u32 = 12;

const BFB: u8 = 0x20;
const BFA: u8 = 0x10;
const MD_MASK: u8 = 0x0F;
const MODE_NORMAL: u8 = 0;
const MODE_PWM1: u8 = 2;
const MODE_PWM2: u8 = 3;
const MODE_PHASE1: u8 = 4;
const MODE_PHASE2: u8 = 5;
const MODE_PHASE3: u8 = 6;
const MODE_PHASE4: u8 = 7;
const TTGE: u8 = 0x80;
const TCIEU: u8 = 0x20;
const TCIEV: u8 = 0x10;
const TCFD: u8 = 0x80;
const TCFU: u8 = 0x20;
const TCFV: u8 = 0x10;
const TGFA: u8 = 0x01;

const TGI: [[usize; 4]; MAX_CHANNELS] = [
    [irq::TGI0A, irq::TGI0B, irq::TGI0C, irq::TGI0D],
    [irq::TGI1A, irq::TGI1B, irq::TGI1B, irq::TGI1B],
    [irq::TGI2A, irq::TGI2B, irq::TGI2B, irq::TGI2B],
    [irq::TGI3A, irq::TGI3B, irq::TGI3C, irq::TGI3D],
    [irq::TGI4A, irq::TGI4B, irq::TGI4C, irq::TGI4D],
];
const TCIV: [usize; MAX_CHANNELS] = [irq::TCI0V, irq::TCI1V, irq::TCI2V, irq::TCI3V, irq::TCI4V];
const TCIU: [usize; MAX_CHANNELS] = [irq::TCI0V, irq::TCI1U, irq::TCI2U, irq::TCI3V, irq::TCI4V];

/// 위상 계수 방향: +1 (올림), -1 (내림), 0 (상관없음). `a`, `b` 는 모서리 뒤 핀 수준 (표 10.9-10.12).
const fn phase_direction(mode: u8, a_edge: bool, a: bool, b: bool) -> i32 {
    match mode {
        MODE_PHASE1 => {
            if a_edge {
                if a != b {
                    1
                } else {
                    -1
                }
            } else if a == b {
                1
            } else {
                -1
            }
        }
        MODE_PHASE2 => {
            if a_edge && !a {
                if b {
                    1
                } else {
                    -1
                }
            } else {
                0
            }
        }
        MODE_PHASE3 => {
            if a_edge && !a && b {
                1
            } else if !a_edge && !b && a {
                -1
            } else {
                0
            }
        }
        MODE_PHASE4 => {
            if a_edge {
                0
            } else if a == b {
                1
            } else {
                -1
            }
        }
        _ => 0,
    }
}

/// 채널 하나.
#[derive(Clone, Copy, Debug)]
pub struct MtuChannel {
    pub tcr: u8,
    pub tmdr: u8,
    pub tier: u8,
    /// 깃발 비트만 담는다
    pub tsr: u8,
    /// [0] = TIOR(H), [1] = TIORL
    pub tior: [u8; 2],
    flags_read: u8,
    pub tcnt: u16,
    pub tgr: [u16; 4],
    out: [bool; 4],
    inp: [bool; 4],
    up: bool,
    tick: u64,
}

impl MtuChannel {
    const fn new() -> Self {
        MtuChannel {
            tcr: 0,
            tmdr: 0xC0,
            tier: 0x40,
            tsr: 0,
            tior: [0; 2],
            flags_read: 0,
            tcnt: 0,
            tgr: [0xFFFF; 4],
            out: [false; 4],
            inp: [false; 4],
            up: true,
            tick: 0,
        }
    }
}

/// 멀티 기능 타이머 펄스 유닛.
#[derive(Clone, Copy, Debug)]
pub struct Mtu {
    pub ch: [MtuChannel; MAX_CHANNELS],
    pub tstr: u8,
    pub tsyr: u8,
    tclk: [bool; 4],
    now: u64,
    adc_trig: bool,
    /// 채널 수 (SH7016 3, SH7042 5)
    channels: usize,
    /// 채널 3·4 덩어리의 담아 두기만 하는 레지스터
    misc34: [u8; SPAN34 as usize],
}

impl Mtu {
    pub const fn new() -> Self {
        Self::with_channels(CHANNELS)
    }

    /// 채널 `channels` 개 (3 = SH7014/16, 5 = SH7042)
    pub const fn with_channels(channels: usize) -> Self {
        Mtu {
            ch: [MtuChannel::new(); MAX_CHANNELS],
            tstr: 0,
            tsyr: 0,
            tclk: [false; 4],
            now: 0,
            adc_trig: false,
            channels,
            misc34: [0; SPAN34 as usize],
        }
    }

    /// 채널 수
    pub const fn channels(&self) -> usize {
        self.channels
    }

    // --- 채널 해독 ---------------------------------------------------------------

    const fn ntgr(c: usize) -> usize {
        if c == 0 || c >= 3 {
            4
        } else {
            2
        }
    }

    const fn four_tgr(c: usize) -> bool {
        c == 0 || c >= 3
    }

    /// 채널 `c` 의 TSTR·TSYR 비트 (CST3/CST4 는 비트 6/7)
    const fn cst_bit(c: usize) -> usize {
        if c < 3 {
            c
        } else {
            c + 3
        }
    }

    const fn mode(&self, c: usize) -> u8 {
        self.ch[c].tmdr & MD_MASK
    }

    const fn phase_mode(&self, c: usize) -> bool {
        (c == 1 || c == 2) && (self.mode(c) & 0x0C) == 0x04
    }

    const fn running(&self, c: usize) -> bool {
        (self.tstr >> Self::cst_bit(c)) & 1 != 0
    }

    const fn synced(&self, c: usize) -> bool {
        (self.tsyr >> Self::cst_bit(c)) & 1 != 0
    }

    const fn cascaded(&self) -> bool {
        (self.ch[1].tcr & 7) == 7 && !self.phase_mode(1)
    }

    const fn internal_clock(&self, c: usize) -> bool {
        if !self.running(c) || self.phase_mode(c) {
            return false;
        }
        let tpsc = self.ch[c].tcr & 7;
        if tpsc < 4 {
            return true;
        }
        if c >= 3 {
            return tpsc == 4 || tpsc == 5; // phi/256, phi/1024 (SH7040 표 12.4)
        }
        (c == 1 && tpsc == 6) || (c == 2 && tpsc == 7)
    }

    /// TPSC 가 고른 TCLK 핀 번호 (없으면 -1).
    const fn external_pin(&self, c: usize) -> i32 {
        if self.phase_mode(c) {
            return -1;
        }
        let tpsc = (self.ch[c].tcr & 7) as i32;
        if tpsc < 4 {
            return -1;
        }
        match c {
            0 => tpsc - 4,
            1 => {
                if tpsc <= 5 {
                    tpsc - 4
                } else {
                    -1
                }
            }
            2 => {
                if tpsc <= 6 {
                    tpsc - 4
                } else {
                    -1
                }
            }
            // 채널 3, 4: TCLKA, TCLKB (4, 5 = phi/256, phi/1024)
            _ => {
                if tpsc >= 6 {
                    tpsc - 6
                } else {
                    -1
                }
            }
        }
    }

    /// 격자: 센 것 k 는 시각 (k << shift) - offset 에 온다.
    const fn grid(&self, c: usize) -> (u32, u64) {
        let shift = match self.ch[c].tcr & 7 {
            0 => 0,
            1 => 2,
            2 => 4,
            3 => 6,
            4 => 8,
            5 => 10,
            6 => 8,
            _ => 10,
        };
        let mut g = (shift, 0u64);
        if shift > 0 {
            // CKEG: phi/4 이하에서만 듣는다 (10.2.1 주 2). 떨어지는 모서리는 반 주기 뒤, 양쪽이면 속도가 두 배.
            let ckeg = (self.ch[c].tcr >> 3) & 3;
            if ckeg & 2 != 0 {
                g.0 = shift - 1;
            } else if ckeg & 1 != 0 {
                g.1 = 1u64 << (shift - 1);
            }
        }
        g
    }

    const fn tick_of(&self, c: usize, t: u64) -> u64 {
        let g = self.grid(c);
        (t + g.1) >> g.0
    }

    const fn time_of(&self, c: usize, k: u64) -> u64 {
        let g = self.grid(c);
        (k << g.0) - g.1
    }

    const fn io(&self, c: usize, x: usize) -> u8 {
        (self.ch[c].tior[x >> 1] >> ((x & 1) * 4)) & 0xF
    }

    const fn is_buffer(&self, c: usize, x: usize) -> bool {
        Self::four_tgr(c) && ((x == 2 && self.ch[c].tmdr & BFA != 0) || (x == 3 && self.ch[c].tmdr & BFB != 0))
    }

    const fn is_compare(&self, c: usize, x: usize) -> bool {
        self.io(c, x) & 8 == 0 && !self.is_buffer(c, x)
    }

    const fn is_capture(&self, c: usize, x: usize) -> bool {
        self.io(c, x) & 8 != 0 && !self.is_buffer(c, x)
    }

    const fn sync_clear_selected(&self, c: usize) -> bool {
        (self.ch[c].tcr >> 5) & 3 == 3
    }

    /// 일치·캡처가 TCNT 를 지우는 TGR 번호 (없으면 -1).
    const fn clear_source(&self, c: usize) -> i32 {
        match (self.ch[c].tcr >> 5) & 7 {
            1 => 0,
            2 => 1,
            5 => {
                if Self::four_tgr(c) {
                    2
                } else {
                    -1
                }
            }
            6 if Self::four_tgr(c) => 3,
            6 => -1,
            _ => -1,
        }
    }

    const fn matches(&self, c: usize, x: usize) -> bool {
        self.is_compare(c, x) && self.ch[c].tcnt == self.ch[c].tgr[x]
    }

    const fn own_clear(&self, c: usize) -> bool {
        let s = self.clear_source(c);
        s >= 0 && self.matches(c, s as usize)
    }

    // --- 계수기 모델 ------------------------------------------------------------

    /// TGR 값(또는 H'FFFF)을 떠나는 센 것까지 남은 센 횟수: 그 값에 닿은 뒤 다음 클록에서 일치·넘침이 알려진다 (그림 10.37).
    /// 출력 비교 레지스터만 일치하고, 입력 캡처 TGR 과 버퍼 레지스터는 일치하지 않는다.
    fn ticks_to_next_special(&self, c: usize) -> u64 {
        let ch = &self.ch[c];
        let mut best = (0xFFFFu16.wrapping_sub(ch.tcnt)) as u64 + 1;
        for x in 0..Self::ntgr(c) {
            if self.is_compare(c, x) {
                best = best.min(ch.tgr[x].wrapping_sub(ch.tcnt) as u64 + 1);
            }
        }
        best
    }

    fn next_special_time(&self, c: usize) -> u64 {
        if !self.internal_clock(c) {
            return NEVER;
        }
        self.time_of(c, self.ch[c].tick + self.ticks_to_next_special(c))
    }

    fn set_flag(&mut self, c: usize, flag: u8) {
        self.ch[c].tsr |= flag;
        if flag == TGFA && self.ch[c].tier & TTGE != 0 {
            self.adc_trig = true; // 10.5.3: A/D 변환 시작
        }
    }

    fn set_output(&mut self, c: usize, pin: usize, level: bool) {
        self.ch[c].out[pin] = level;
    }

    fn clear_counter(&mut self, c: usize) {
        self.ch[c].tcnt = 0;
        // PWM 모드 2: 계수기가 지워질 때마다 모든 출력이 TIOR 의 처음 수준으로 돌아간다 (10.4.6).
        if self.mode(c) == MODE_PWM2 {
            for x in 0..Self::ntgr(c) {
                if self.is_compare(c, x) && self.io(c, x) & 3 != 0 {
                    let lvl = (self.io(c, x) >> 2) & 1 != 0;
                    self.set_output(c, x, lvl);
                }
            }
        }
    }

    /// 동기화된 채널 하나가 지워지면 "동기 지움" 을 고른 다른 동기 채널도 지워진다 (10.2.9, 10.4.3).
    fn propagate_sync_clear(&mut self, src: usize) {
        for j in 0..self.channels {
            if j != src && self.synced(j) && self.sync_clear_selected(j) {
                self.clear_counter(j);
            }
        }
    }

    /// TCNT 를 지금 값에서 떠나게 하는 센 것: 비교 일치 깃발·출력·버퍼 전송, 넘침·밑넘침, 그리고 센 것 또는 지움.
    /// 그 채널 자신의 지움 원천이 일어났으면 참.
    fn transition(&mut self, c: usize, up: bool, sync_clear: bool) -> bool {
        let n = Self::ntgr(c);
        let mut mt = [false; 4];
        for x in 0..n {
            mt[x] = self.matches(c, x);
        }
        let cs = self.clear_source(c);
        let own = cs >= 0 && mt[cs as usize];
        let clear = own || sync_clear;
        let tcnt = self.ch[c].tcnt;
        // 10.7.11: 넘침·밑넘침과 겹친 지움이 이기고 깃발은 서지 않는다.
        let overflow = up && tcnt == 0xFFFF && !clear;
        let underflow = !up && tcnt == 0 && !clear;
        for x in 0..n {
            if mt[x] {
                self.set_flag(c, 1u8 << x);
            }
        }
        if overflow {
            self.set_flag(c, TCFV);
        }
        if underflow {
            self.set_flag(c, TCFU);
        }
        if self.mode(c) == MODE_PWM1 {
            // TGRA/TGRB 는 TIOCA, TGRC/TGRD 는 TIOCC 를 몬다 (표 10.7). 둘이 한꺼번에 맞으면 출력은 그대로 (10.4.6).
            let mut p = 0;
            while p + 1 < n {
                if !(mt[p] && mt[p + 1]) {
                    if mt[p] {
                        self.apply_output(c, self.io(c, p), p);
                    } else if mt[p + 1] {
                        self.apply_output(c, self.io(c, p + 1), p);
                    }
                }
                p += 2;
            }
        } else {
            for x in 0..n {
                if mt[x] {
                    self.apply_output(c, self.io(c, x), x);
                }
            }
        }
        // 버퍼 동작 (4-TGR 채널, 10.4.4): 버퍼 레지스터가 일반 레지스터의 비교 일치에서 옮겨진다 (그림 10.41).
        if Self::four_tgr(c) {
            if mt[0] && self.ch[c].tmdr & BFA != 0 {
                self.ch[c].tgr[0] = self.ch[c].tgr[2];
            }
            if mt[1] && self.ch[c].tmdr & BFB != 0 {
                self.ch[c].tgr[1] = self.ch[c].tgr[3];
            }
        }
        // 종속 연결 (10.4.5): 채널 1 이 TCNT2 넘침·밑넘침으로 센다.
        if c == 2 && (overflow || underflow) && self.cascaded() && self.running(1) {
            self.step_external(1, up);
        }
        if clear {
            self.clear_counter(c);
        } else {
            let t = self.ch[c].tcnt;
            self.ch[c].tcnt = if up { t.wrapping_add(1) } else { t.wrapping_sub(1) };
        }
        self.ch[c].up = up;
        own
    }

    fn apply_output(&mut self, c: usize, code: u8, pin: usize) {
        match code & 3 {
            1 => self.set_output(c, pin, false),
            2 => self.set_output(c, pin, true),
            3 => {
                let v = !self.ch[c].out[pin];
                self.set_output(c, pin, v);
            }
            _ => {}
        }
    }

    fn step_external(&mut self, c: usize, up: bool) {
        if self.transition(c, up, false) && self.synced(c) {
            self.propagate_sync_clear(c);
        }
    }

    /// 자기 비교 일치로 지워지는 채널이 그 사이에 아무것도 하지 않으면(출력·A/D 시작·버퍼 전송·동기 지움·종속 없음)
    /// TGR + 1 센 것마다 같은 상태가 된다. 그런 온전한 주기들은 하나씩 되풀이하지 않고 건너뛴다.
    fn fast_forward(&mut self, c: usize, now: u64) {
        if !self.internal_clock(c) || self.synced(c) || self.mode(c) != MODE_NORMAL {
            return;
        }
        if c == 2 && self.cascaded() && self.running(1) {
            return;
        }
        let cs = self.clear_source(c);
        if cs < 0 || !self.is_compare(c, cs as usize) {
            return;
        }
        let ch = self.ch[c];
        let top = ch.tgr[cs as usize];
        if ch.tcnt > top || ch.tmdr & (BFA | BFB) != 0 {
            return;
        }
        let mut flags = 0u8;
        for x in 0..Self::ntgr(c) {
            if !self.is_compare(c, x) || ch.tgr[x] > top {
                continue;
            }
            if self.io(c, x) & 3 != 0 {
                return; // 출력이 움직인다
            }
            if x == 0 && ch.tier & TTGE != 0 {
                return; // A/D 변환기가 시작된다
            }
            flags |= 1u8 << x;
        }
        let limit = now.min(self.next_interesting_time(c));
        let end = self.tick_of(c, limit);
        if end <= ch.tick {
            return;
        }
        let period = top as u64 + 1;
        let periods = (end - ch.tick - 1) / period;
        if periods == 0 {
            return;
        }
        let ch = &mut self.ch[c];
        ch.tick += periods * period;
        ch.tsr |= flags;
        ch.up = true;
    }

    /// 모든 채널을 시각 `now` 에 맞춘다. 채널 사이 효과(동기 지움, 종속)가 정확한 상태의 계수기에 닿도록 특별한 센 것을 시간 순서로 되풀이한다.
    pub(crate) fn sync(&mut self, now: u64) -> bool {
        if now <= self.now {
            return false;
        }
        for c in 0..self.channels {
            self.fast_forward(c, now);
        }
        loop {
            let mut next = [NEVER; MAX_CHANNELS];
            let mut t = NEVER;
            for c in 0..self.channels {
                next[c] = self.next_special_time(c);
                t = t.min(next[c]);
            }
            if t > now {
                break;
            }
            // 모든 채널이 t 까지 일차식으로 가고, 특별한 센 것이 t 에 걸린 채널은 그 값에서 멈춰 아래에서 센 것을 한다.
            let mut special = [false; MAX_CHANNELS];
            for c in 0..self.channels {
                if !self.internal_clock(c) {
                    continue;
                }
                let cur = self.tick_of(c, t);
                special[c] = next[c] == t;
                let ch = &mut self.ch[c];
                let adv = cur.wrapping_sub(ch.tick).wrapping_sub(special[c] as u64);
                ch.tcnt = ch.tcnt.wrapping_add(adv as u16);
                ch.tick = cur;
            }
            // 동기 지움은 어떤 센 것도 하기 전의 상태로 정한다: t 에 지워지는 채널이 다른 동기 채널도 t 에 지운다.
            let mut sync_clear = false;
            for c in 0..self.channels {
                if special[c] && self.synced(c) && self.own_clear(c) {
                    sync_clear = true;
                }
            }
            for c in 0..self.channels {
                let by_sync = sync_clear && self.synced(c) && self.sync_clear_selected(c);
                if special[c] {
                    self.transition(c, true, by_sync);
                } else if by_sync {
                    self.clear_counter(c);
                }
            }
        }
        for c in 0..self.channels {
            if !self.internal_clock(c) {
                continue;
            }
            let cur = self.tick_of(c, now);
            let ch = &mut self.ch[c];
            ch.tcnt = ch.tcnt.wrapping_add(cur.wrapping_sub(ch.tick) as u16);
            ch.tick = cur;
        }
        self.now = now;
        true
    }

    /// 다음 레지스터 접근 전에 누군가 볼 수 있는 채널 `c` 의 가장 이른 특별한 센 것: 허가된 인터럽트를 올릴 비교 일치·넘침(깃발이 아직 없을 때),
    /// A/D 시작, 다른 동기 채널을 지우는 지움, 종속된 채널 1 에 넘기는 TCNT2 넘침. 깃발만 세우는 것은 `sync` 가 나중에 되찾는다.
    fn next_interesting_time(&self, c: usize) -> u64 {
        if !self.internal_clock(c) {
            return NEVER;
        }
        let ch = &self.ch[c];
        let mut best = NEVER;
        let mut consider = |v: u16, enabled: bool| {
            if enabled {
                best = best.min(v.wrapping_sub(ch.tcnt) as u64 + 1);
            }
        };
        let mut clears_others = false;
        if self.synced(c) {
            for j in 0..self.channels {
                if j != c && self.synced(j) && self.sync_clear_selected(j) {
                    clears_others = true;
                }
            }
        }
        let cs = self.clear_source(c);
        for x in 0..Self::ntgr(c) {
            if !self.is_compare(c, x) {
                continue;
            }
            let irq_on = (ch.tier >> x) & 1 != 0 && (ch.tsr >> x) & 1 == 0;
            let adc = x == 0 && ch.tier & TTGE != 0;
            consider(ch.tgr[x], irq_on || adc || (clears_others && x as i32 == cs));
        }
        let mut ovf = ch.tier & TCIEV != 0 && ch.tsr & TCFV == 0;
        if c == 2 && self.cascaded() && self.running(1) {
            ovf = true;
        }
        consider(0xFFFF, ovf);
        if best == NEVER {
            NEVER
        } else {
            self.time_of(c, ch.tick + best)
        }
    }

    // --- 핀 ----------------------------------------------------------------------

    fn set_tclk(&mut self, pin: usize, level: bool) {
        if pin > 3 || self.tclk[pin] == level {
            return;
        }
        self.tclk[pin] = level;
        let now = self.now;
        let _ = now;
        for c in 0..self.channels {
            if !self.running(c) {
                continue;
            }
            if self.phase_mode(c) {
                let a = if c == 1 { 0 } else { 2 }; // 표 10.8: 채널 1 은 TCLKA/B, 채널 2 는 TCLKC/D
                if pin != a && pin != a + 1 {
                    continue;
                }
                let dir = phase_direction(self.mode(c), pin == a, self.tclk[a], self.tclk[a + 1]);
                if dir != 0 {
                    self.step_external(c, dir > 0);
                }
            } else if self.external_pin(c) == pin as i32 {
                let ckeg = (self.ch[c].tcr >> 3) & 3; // 00 오름, 01 내림, 1x 양쪽
                if ckeg >= 2 || (ckeg == 0) == level {
                    self.step_external(c, true);
                }
            }
        }
    }

    fn capture(&mut self, c: usize, x: usize) {
        // 입력 캡처 버퍼 동작 (그림 10.42): 옛 TGR 이 버퍼로 옮겨진다.
        if Self::four_tgr(c) && x == 0 && self.ch[c].tmdr & BFA != 0 {
            self.ch[c].tgr[2] = self.ch[c].tgr[0];
        }
        if Self::four_tgr(c) && x == 1 && self.ch[c].tmdr & BFB != 0 {
            self.ch[c].tgr[3] = self.ch[c].tgr[1];
        }
        self.ch[c].tgr[x] = self.ch[c].tcnt; // 깃발이 아직 서 있어도 캡처한다
        self.set_flag(c, 1u8 << x);
        if self.clear_source(c) == x as i32 {
            self.clear_counter(c);
            if self.synced(c) {
                self.propagate_sync_clear(c);
            }
        }
    }

    /// 읽기·쓰기 공통: 채널 `c` 의 `off` 레지스터 읽기.
    fn read_reg(&mut self, c: usize, off: u32) -> u8 {
        let ch = &mut self.ch[c];
        match off {
            TCR => return ch.tcr,
            TMDR => return ch.tmdr,
            TIOR_H => return ch.tior[0],
            TIOR_L => return if Self::four_tgr(c) { ch.tior[1] } else { 0xFF },
            TIER => return ch.tier,
            TSR => {
                // 1 로 읽은 깃발은 뒤따르는 0 쓰기로 지울 수 있게 된다.
                ch.flags_read |= ch.tsr;
                return ch.tsr | 0x40 | if c == 0 || ch.up { TCFD } else { 0 }; // 채널 0 의 TCFD 는 1
            }
            _ => {}
        }
        // 16비트 레지스터: 바이트 접근은 금지지만 그냥 바이트를 돌려준다 (10.3.1).
        if off >= TCNT && off < TCNT + 2 + 2 * Self::ntgr(c) as u32 {
            let v = if off < TGRA { ch.tcnt } else { ch.tgr[((off - TGRA) >> 1) as usize] };
            return if off & 1 != 0 { v as u8 } else { (v >> 8) as u8 };
        }
        0xFF
    }

    fn write_tior(&mut self, c: usize, idx: usize, v: u8) {
        self.ch[c].tior[idx] = v;
        // 카운터가 선 동안의 TIOR 쓰기는 출력의 처음 수준을 만든다 (10.2.8 주). 버퍼 레지스터, PWM1 의 B/D 쪽, PWM2 의 주기 핀은 제외 (10.8.4).
        if self.running(c) {
            return;
        }
        for x in idx * 2..idx * 2 + 2 {
            if !self.is_compare(c, x) || self.io(c, x) & 3 == 0 {
                continue;
            }
            if self.mode(c) == MODE_PWM1 && x & 1 != 0 {
                continue;
            }
            if self.mode(c) == MODE_PWM2 && self.clear_source(c) == x as i32 {
                continue;
            }
            let lvl = (self.io(c, x) >> 2) & 1 != 0;
            self.set_output(c, x, lvl);
        }
    }

    fn write_reg(&mut self, c: usize, off: u32, v: u8) {
        match off {
            TCR => {
                self.ch[c].tcr = if Self::four_tgr(c) { v } else { v & 0x7F };
                // 새 격자에 계수 시각을 다시 맞춘다 (돌고 있는 분주 전환의 순간 흔들림은 다루지 않는다).
                if self.internal_clock(c) {
                    self.ch[c].tick = self.tick_of(c, self.now);
                }
            }
            TMDR => {
                self.ch[c].tmdr = 0xC0 | (v & if Self::four_tgr(c) { 0x3F } else { 0x0F });
                if self.internal_clock(c) {
                    self.ch[c].tick = self.tick_of(c, self.now);
                }
            }
            TIOR_H => self.write_tior(c, 0, v),
            TIOR_L => {
                if Self::four_tgr(c) {
                    self.write_tior(c, 1, v);
                }
            }
            TIER => self.ch[c].tier = 0x40 | (v & if Self::four_tgr(c) { 0x9F } else { 0xB3 }),
            TSR => {
                // 깃발은 1 로 읽은 뒤 0 을 쓰면 지워진다. 1 은 쓸 수 없다.
                let ch = &mut self.ch[c];
                let mut cleared = 0u8;
                let mut bit = 0x01u8;
                while bit != 0 && bit <= 0x20 {
                    if v & bit == 0 && ch.flags_read & bit != 0 {
                        cleared |= bit;
                    }
                    bit <<= 1;
                }
                ch.tsr &= !cleared;
                ch.flags_read &= !cleared;
            }
            _ => {} // TCNT·TGR: 바이트 쓰기는 금지(10.2.6, 10.2.7)라 버린다
        }
    }

    fn write_tcnt(&mut self, c: usize, v: u16) {
        // 동기 쓰기 (10.4.3): 동기 채널의 TCNT 쓰기는 모든 동기 채널에 들어간다.
        if self.synced(c) {
            for j in 0..self.channels {
                if self.synced(j) {
                    self.ch[j].tcnt = v;
                }
            }
        } else {
            self.ch[c].tcnt = v;
        }
    }

    fn channel_of(&self, addr: u32) -> Option<(usize, u32)> {
        for c in 0..CHANNELS {
            if addr >= BASE[c] && addr < BASE[c] + SPAN[c] {
                return Some((c, addr - BASE[c]));
            }
        }
        if self.channels > CHANNELS && (BASE34..BASE34 + SPAN34).contains(&addr) {
            let (c, off) = BLOCK34[(addr - BASE34) as usize];
            if c != 0xFF {
                return Some((c as usize, off as u32));
            }
        }
        None
    }

    /// 채널 3·4 덩어리에서 담아 두기만 하는 레지스터인가
    fn is_misc34(&self, addr: u32) -> bool {
        self.channels > CHANNELS && (BASE34..BASE34 + SPAN34).contains(&addr) && BLOCK34[(addr - BASE34) as usize].0 == 0xFF
    }

    /// 지금 TSR 값.
    fn tsr_value(&self, c: usize) -> u8 {
        let ch = &self.ch[c];
        ch.tsr | 0x40 | if c == 0 || ch.up { TCFD } else { 0 }
    }
}

impl Default for Mtu {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn mtu_reset(&mut self) {
        self.cancel_event(EV_MTU);
        self.mtu = Mtu::with_channels(self.mtu.channels);
        self.mtu.now = self.cpu.cyc;
        self.mtu_update_requests();
    }

    /// 모든 채널을 `now` 에 맞추고 요청과 A/D 시작을 처리한다.
    fn mtu_sync(&mut self, host: &mut dyn Host, now: u64) {
        if self.mtu.sync(now) {
            if self.mtu.adc_trig {
                self.mtu.adc_trig = false;
                self.adc_trigger(host);
            }
            self.mtu_update_requests();
        }
    }

    fn mtu_update_requests(&mut self) {
        for c in 0..self.mtu.channels {
            let ch = self.mtu.ch[c];
            for x in 0..Mtu::ntgr(c) {
                self.set_request(TGI[c][x], (ch.tsr >> x) & 1 != 0 && (ch.tier >> x) & 1 != 0);
            }
            self.set_request(TCIV[c], ch.tsr & TCFV != 0 && ch.tier & TCIEV != 0);
            if c == 1 || c == 2 {
                self.set_request(TCIU[c], ch.tsr & TCFU != 0 && ch.tier & TCIEU != 0);
            }
        }
    }

    fn mtu_reschedule(&mut self) {
        self.cancel_event(EV_MTU);
        let mut best = NEVER;
        for c in 0..self.mtu.channels {
            best = best.min(self.mtu.next_interesting_time(c));
        }
        if best != NEVER {
            self.schedule_event(EV_MTU, best);
        }
    }

    /// MTU 사건 처리 (A/D 시작이 호스트를 부를 수 있으므로 호스트를 받는다).
    pub(crate) fn mtu_event_host(&mut self, host: &mut dyn Host, now: u64) {
        self.mtu_sync(host, now);
        self.mtu_reschedule();
    }

    /// 접근 뒤 요청·사건을 다시 맞춘다.
    fn mtu_after(&mut self) {
        self.mtu_update_requests();
        self.mtu_reschedule();
    }

    /// TCLKA-D (`pin` 0-3) 수준. 모서리는 그 핀을 고른 채널을 세고, 위상 계수 모드를 몬다.
    pub fn mtu_set_tclk(&mut self, host: &mut dyn Host, pin: usize, level: bool) {
        if pin > 3 || self.mtu.tclk[pin] == level {
            return;
        }
        self.mtu_sync(host, self.cpu.cyc);
        self.mtu.set_tclk(pin, level);
        self.mtu_after();
    }

    /// TIOCnA-D (`pin`) 입력 수준: 입력 캡처.
    pub fn mtu_capture_edge(&mut self, host: &mut dyn Host, c: usize, pin: usize, level: bool) {
        if c > 2 || pin >= Mtu::ntgr(c) || self.mtu.ch[c].inp[pin] == level {
            return;
        }
        self.mtu.ch[c].inp[pin] = level;
        if !self.mtu.is_capture(c, pin) {
            return;
        }
        let code = self.mtu.io(c, pin);
        // 채널 0, 1 의 11xx 는 다른 채널의 클록·일치를 원천으로 고르지만 다루지 않는다. 채널 2 는 그냥 핀 모서리다.
        if code >= 12 && c != 2 {
            return;
        }
        let edge = code & 3; // 0 오름, 1 내림, 2/3 양쪽
        if edge < 2 && (edge == 0) != level {
            return;
        }
        self.mtu_sync(host, self.cpu.cyc);
        self.mtu.capture(c, pin);
        if self.mtu.adc_trig {
            self.mtu.adc_trig = false;
            self.adc_trigger(host);
        }
        self.mtu_after();
    }

    /// TIOCnA-D 출력 비교의 지금 수준.
    pub fn mtu_output(&mut self, host: &mut dyn Host, c: usize, pin: usize) -> bool {
        self.mtu_sync(host, self.cpu.cyc);
        c < self.mtu.channels && pin < 4 && self.mtu.ch[c].out[pin]
    }

    /// 지금의 TCNT.
    pub fn mtu_tcnt(&mut self, host: &mut dyn Host, c: usize) -> u16 {
        self.mtu_sync(host, self.cpu.cyc);
        self.mtu.ch[c].tcnt
    }

    /// 지금의 TSR.
    pub fn mtu_tsr(&mut self, host: &mut dyn Host, c: usize) -> u8 {
        self.mtu_sync(host, self.cpu.cyc);
        self.mtu.tsr_value(c)
    }

    /// DMAC 전송이 TGIxA 요청을 받았다: TGFA 를 지운다 (표 10.13).
    pub(crate) fn mtu_dmac_clear(&mut self, host: &mut dyn Host, src: usize) {
        let c = match src {
            irq::TGI0A => 0,
            irq::TGI1A => 1,
            irq::TGI2A => 2,
            _ => return,
        };
        self.mtu_sync(host, self.cpu.cyc);
        self.mtu.ch[c].tsr &= !TGFA;
        self.mtu.ch[c].flags_read &= !TGFA;
        self.mtu_after();
    }

    // --- 레지스터 ------------------------------------------------------------------

    pub(crate) fn mtu_read8(&mut self, host: &mut dyn Host, addr: u32) -> u8 {
        self.mtu_sync(host, self.cpu.cyc);
        if addr == TSTR {
            return self.mtu.tstr;
        }
        if addr == TSYR {
            return self.mtu.tsyr;
        }
        if self.mtu.is_misc34(addr) {
            return self.mtu.misc34[(addr - BASE34) as usize];
        }
        match self.mtu.channel_of(addr) {
            Some((c, off)) => self.mtu.read_reg(c, off),
            None => 0xFF,
        }
    }

    pub(crate) fn mtu_read16(&mut self, host: &mut dyn Host, addr: u32) -> u16 {
        if let Some((c, off)) = self.mtu.channel_of(addr) {
            if off >= TCNT && off & 1 == 0 && off < TCNT + 2 + 2 * Mtu::ntgr(c) as u32 {
                self.mtu_sync(host, self.cpu.cyc);
                return if off == TCNT { self.mtu.ch[c].tcnt } else { self.mtu.ch[c].tgr[((off - TGRA) >> 1) as usize] };
            }
        }
        let hi = self.mtu_read8(host, addr) as u16;
        let lo = self.mtu_read8(host, addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    pub(crate) fn mtu_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        self.mtu_sync(host, self.cpu.cyc);
        if addr == TSTR {
            let old = self.mtu.tstr;
            // CST2-0 (5채널 MTU 는 CST4/CST3 도), 나머지는 0 으로 읽힌다
            self.mtu.tstr = v & if self.mtu.channels > CHANNELS { 0xC7 } else { 0x07 };
            // 시작한 계수기는 격자의 다음 눈금에서 처음 센다 (그림 10.34). 멈춘 계수기는 값과 출력 수준을 지킨다.
            for c in 0..self.mtu.channels {
                if (old >> Mtu::cst_bit(c)) & 1 == 0 && self.mtu.internal_clock(c) {
                    self.mtu.ch[c].tick = self.mtu.tick_of(c, self.mtu.now);
                }
            }
            self.mtu_reschedule();
            return;
        }
        if addr == TSYR {
            self.mtu.tsyr = v & if self.mtu.channels > CHANNELS { 0xC7 } else { 0x07 };
            self.mtu_reschedule();
            return;
        }
        if self.mtu.is_misc34(addr) {
            self.mtu.misc34[(addr - BASE34) as usize] = v;
            return;
        }
        if let Some((c, off)) = self.mtu.channel_of(addr) {
            self.mtu.write_reg(c, off, v);
            self.mtu_after();
        }
    }

    pub(crate) fn mtu_write16(&mut self, host: &mut dyn Host, addr: u32, v: u16) {
        if let Some((c, off)) = self.mtu.channel_of(addr) {
            if off >= TCNT && off & 1 == 0 && off < TCNT + 2 + 2 * Mtu::ntgr(c) as u32 {
                self.mtu_sync(host, self.cpu.cyc);
                if off == TCNT {
                    self.mtu.write_tcnt(c, v);
                } else {
                    self.mtu.ch[c].tgr[((off - TGRA) >> 1) as usize] = v; // 10.7.9: 이 상태의 옛 값 일치는 이미 일어났다
                }
                self.mtu_reschedule();
                return;
            }
        }
        self.mtu_write8(host, addr, (v >> 8) as u8);
        self.mtu_write8(host, addr.wrapping_add(1), v as u8);
    }
}


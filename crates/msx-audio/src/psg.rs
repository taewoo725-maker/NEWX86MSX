// made in Kim.T.W. 수정일 : 2026-12-25
//! AY-3-8910 PSG — 9.0.23 `src/psg.c` 와 같은 합성 (S1c).
//!
//! PSG 클럭 = CPU / 2, 내부 카운터는 CPU 16 T 마다 1 틱. 출력은 48 kHz 모노 16비트: 틱마다 레벨을 계산해
//! 샘플 구간(74.57 T, 16.16 고정 소수)의 평균을 낸다. 레지스터를 쓰기 직전까지 [`Psg::sync`] 로 미리 만든다.
//! 정수만 쓴다(결정성).

use crate::lines::{Lines, Note, Voice, note_of};
use msx_types::{Cycles, MSX_CLOCK_HZ, SAMPLE_RATE_HZ};

/// 한 프레임(59.92 Hz) 최대 샘플 수 (보통 801)
pub const FRAME_MAX: usize = 1024;
/// 표본률 (이 크레이트 안 고정 소수 식에서만 씀 — 값은 [`SAMPLE_RATE_HZ`], 폭만 u64)
pub(crate) const RATE: u64 = SAMPLE_RATE_HZ as u64;
const T_PER_TICK: Cycles = Cycles::new(16);
const T_PER_SAMPLE_FP: u64 = MSX_CLOCK_HZ * 65_536 / RATE;
/// 한 단계 3 dB (openMSX AY8910 volumeTab 곡선, 최대 채널당 7000)
const VOL_TABLE: [i32; 16] = [0, 55, 77, 109, 155, 219, 309, 438, 619, 875, 1237, 1750, 2475, 3500, 4950, 7000];
const CLICK_LEVEL: i32 = 3000;
const REG_MASK: [u8; 16] = [0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF];

/// PSG.
#[derive(Debug, Clone)]
pub struct Psg {
    pub reg: [u8; 16],
    pub sel: u8,
    tone_cnt: [u16; 3],
    tone_out: [u8; 3],
    noise_cnt: u16,
    lfsr: u32,
    noise_out: u8,
    env_cnt: u32,
    env_step: i32,
    env_attack: i32,
    env_hold: i32,
    env_alt: i32,
    env_holding: bool,
    /// PPI 포트 C 비트 7 (키 클릭)
    pub click: bool,
    /// 이번 프레임 음원 소리(키 클릭 빼고)가 있었음 — 계기용
    pub tone_seen: bool,
    /// 믹서: 음원·키 클릭 음량 (0~100 %)
    pub vol_tone: u8,
    pub vol_click: u8,
    /// 다음 틱의 CPU 시각
    next_tick: Cycles,
    /// 다음 샘플의 CPU 시각 (16.16 고정 소수 — 클럭 수가 아니라 `Cycles` 아님)
    next_sample_fp: u64,
    acc: i32,
    acc_n: i32,
    /// 이번 프레임 샘플
    pub buf: [i16; FRAME_MAX],
    pub buf_n: usize,
    /// 줄마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub lines: Lines<3>,
}

impl Psg {
    pub const fn new() -> Self {
        Self {
            reg: [0; 16],
            sel: 0,
            tone_cnt: [0; 3],
            tone_out: [0; 3],
            noise_cnt: 0,
            lfsr: 0,
            noise_out: 0,
            env_cnt: 0,
            env_step: 0,
            env_attack: 0,
            env_hold: 0,
            env_alt: 0,
            env_holding: false,
            click: false,
            tone_seen: false,
            vol_tone: 0,
            vol_click: 0,
            next_tick: Cycles::ZERO,
            next_sample_fp: 0,
            acc: 0,
            acc_n: 0,
            buf: [0; FRAME_MAX],
            buf_n: 0,
            lines: Lines::new(),
        }
    }

    fn env_restart(&mut self) {
        let shape = i32::from(self.reg[13]);
        self.env_attack = if shape & 0x04 != 0 { 0x0F } else { 0 };
        if shape & 0x08 == 0 {
            self.env_hold = 1; // CONT = 0: 한 번 후 0 유지
            self.env_alt = self.env_attack;
        } else {
            self.env_hold = shape & 0x01;
            self.env_alt = shape & 0x02;
        }
        self.env_step = 0x0F;
        self.env_holding = false;
        self.env_cnt = 0;
    }

    /// 9.0.23 `psg_reset` (`now` = 지금 CPU 시각)
    pub fn reset(&mut self, now: Cycles) {
        *self = Self::new();
        self.vol_tone = 100;
        self.vol_click = 100;
        self.lfsr = 1;
        self.reg[7] = 0xFF;
        self.env_restart();
        self.next_tick = now;
        self.next_sample_fp = now.get() << 16;
    }

    fn tick(&mut self) {
        for c in 0..3 {
            let mut period = u16::from(self.reg[c * 2]) | (u16::from(self.reg[c * 2 + 1] & 0x0F) << 8);
            if period == 0 {
                period = 1;
            }
            self.tone_cnt[c] += 1;
            if self.tone_cnt[c] >= period {
                self.tone_cnt[c] = 0;
                self.tone_out[c] ^= 1;
            }
        }
        let mut np = u16::from(self.reg[6] & 0x1F);
        if np == 0 {
            np = 1;
        }
        self.noise_cnt += 1;
        if self.noise_cnt >= np * 2 {
            self.noise_cnt = 0;
            let bit = (self.lfsr ^ (self.lfsr >> 3)) & 1; // 17비트 LFSR
            self.lfsr = (self.lfsr >> 1) | (bit << 16);
            self.noise_out = u8::from(self.lfsr & 1 != 0);
        }
        let mut ep = u32::from(self.reg[11]) | (u32::from(self.reg[12]) << 8);
        if ep == 0 {
            ep = 1;
        }
        self.env_cnt += 1;
        if self.env_cnt >= ep * 2 {
            self.env_cnt = 0;
            if !self.env_holding {
                self.env_step -= 1;
                if self.env_step < 0 {
                    if self.env_hold != 0 {
                        if self.env_alt != 0 {
                            self.env_attack ^= 0x0F;
                        }
                        self.env_holding = true;
                        self.env_step = 0;
                    } else {
                        if self.env_alt != 0 {
                            self.env_attack ^= 0x0F;
                        }
                        self.env_step = 0x0F;
                    }
                }
            }
        }
    }

    fn level(&mut self) -> i32 {
        let mut sum = 0i32;
        let mix = self.reg[7];
        let env = ((self.env_step ^ self.env_attack) & 0x0F) as usize;
        for c in 0..3 {
            let tone_on = (mix >> c) & 1 != 0 || self.tone_out[c] != 0;
            let noise_on = (mix >> (c + 3)) & 1 != 0 || self.noise_out != 0;
            if tone_on && noise_on {
                let a = self.reg[8 + c];
                sum += self.lines.gain(c, VOL_TABLE[if a & 0x10 != 0 { env } else { usize::from(a & 0x0F) }]);
            }
        }
        if sum != 0 {
            self.tone_seen = true;
        }
        sum = sum * i32::from(self.vol_tone) / 100;
        if self.click {
            sum += CLICK_LEVEL * i32::from(self.vol_click) / 100;
        }
        sum
    }

    /// 세부 믹서 파형: 지금 순간의 줄마다 크기
    fn tap_lines(&mut self) {
        let mix = self.reg[7];
        let env = ((self.env_step ^ self.env_attack) & 0x0F) as usize;
        for c in 0..3 {
            let on = ((mix >> c) & 1 != 0 || self.tone_out[c] != 0) && ((mix >> (c + 3)) & 1 != 0 || self.noise_out != 0);
            let a = self.reg[8 + c];
            let v = if on { VOL_TABLE[if a & 0x10 != 0 { env } else { usize::from(a & 0x0F) }] } else { 0 };
            let v = self.lines.gain(c, v) * 2;
            self.lines.tap(c, v);
        }
    }

    /// 줄 `c` 의 지금 음과 종류
    pub fn line_voice(&self, c: usize) -> (Voice, Note) {
        let c = c.min(2);
        let (tone, noise) = (self.reg[7] >> c & 1 == 0, self.reg[7] >> (c + 3) & 1 == 0);
        let vol = self.reg[8 + c] & 0x1F;
        let voice = match (vol & 0x10 != 0, tone, noise) {
            (true, _, _) => Voice::Envelope,
            (_, true, true) => Voice::ToneNoise,
            (_, false, true) => Voice::Noise,
            _ => Voice::Tone,
        };
        let period = (u64::from(self.reg[c * 2]) | u64::from(self.reg[c * 2 + 1] & 0x0F) << 8).max(1);
        let note = if vol == 0 || !(tone || noise) {
            Note::Off
        } else if !tone {
            Note::Noise
        } else {
            note_of(MSX_CLOCK_HZ * 1000 / 32 / period)
        };
        (voice, note)
    }

    /// `now`(CPU 시각)까지 샘플을 만든다 (9.0.23 `psg_sync`)
    pub fn sync(&mut self, now: Cycles) {
        loop {
            let sample_t = Cycles::new(self.next_sample_fp >> 16);
            let limit = sample_t.min(now);
            while self.next_tick <= limit {
                self.tick();
                let l = self.level();
                self.acc += l;
                self.acc_n += 1;
                self.next_tick += T_PER_TICK;
            }
            if sample_t > now {
                break;
            }
            let v = if self.acc_n != 0 { self.acc / self.acc_n } else { self.level() };
            if self.buf_n < FRAME_MAX {
                self.buf[self.buf_n] = v as i16;
                self.buf_n += 1;
            }
            self.acc = 0;
            self.acc_n = 0;
            if self.lines.watching() {
                self.tap_lines();
            }
            self.next_sample_fp += T_PER_SAMPLE_FP;
        }
    }

    /// 채널을 따로 뽑는 길 (Y8960 의 SSG — 채널마다 게인·좌우): `ticks` 틱(CPU 16 T)만큼 돌리고 채널별 평균값(0~7000)을 낸다.
    /// 시각(`next_tick`)·샘플 버퍼는 안 건드리므로 부르는 쪽이 시간을 센다. `ticks` 는 1 이상
    pub fn split_sample(&mut self, ticks: u32) -> [i32; 3] {
        let mut acc = [0i32; 3];
        for _ in 0..ticks {
            self.tick();
            let mix = self.reg[7];
            let env = ((self.env_step ^ self.env_attack) & 0x0F) as usize;
            for (c, a) in acc.iter_mut().enumerate() {
                let tone_on = (mix >> c) & 1 != 0 || self.tone_out[c] != 0;
                let noise_on = (mix >> (c + 3)) & 1 != 0 || self.noise_out != 0;
                if tone_on && noise_on {
                    let v = self.reg[8 + c];
                    *a += VOL_TABLE[if v & 0x10 != 0 { env } else { usize::from(v & 0x0F) }];
                }
            }
        }
        acc.map(|a| a / ticks.max(1) as i32)
    }

    /// 9.0.23 `psg_write`
    pub fn write(&mut self, r: u8, v: u8) {
        let r = usize::from(r & 0x0F);
        self.reg[r] = v & REG_MASK[r];
        if r == 13 {
            self.env_restart();
        }
    }
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Psg {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; reg, sel, tone_cnt, tone_out, noise_cnt, lfsr, noise_out, env_cnt, env_step, env_attack, env_hold, env_alt, env_holding, click, tone_seen, vol_tone, vol_click, next_tick, next_sample_fp, acc, acc_n, buf, buf_n);
        v.leave();
    }
}


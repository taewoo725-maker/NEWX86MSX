// made in Kim.T.W. 수정일 : 2026-12-25
//! TI SN76489 (Joyrex PSG 카트리지의 칩, 포트 F0h 쓰기 전용) — 9.0.23 `src/sn76489.c` 를 한 줄씩 옮긴 것.
//!
//! blueMSX `SN76489.c` (Daniel Vik, GPL v2 이상) 의 알고리즘: 감쇠표(VOL_FULL), 레지스터 쓰기 규칙, 톤 반전·꼭대기 보간(`tone_interp`),
//! 초음파 차단(`PSG_CUTOFF`), 잡음 15비트 시프트 레지스터(Coleco: 되먹임 0003h, 시작 4000h), DC 제거 + 2/3 저역 필터.
//! 칩 틱 = 3.579545 MHz / 16, 한 출력 샘플 = 48 kHz. 보간 값만 `f32` (원본이 `float` 이라 같은 비트가 나오도록).

use crate::psg::{FRAME_MAX, RATE};
use msx_types::{Cycles, MSX_CLOCK_HZ};

const FB_COLECO: i32 = 0x0003;
const SRW_COLECO: i32 = 15;
const SR_INIT: i32 = 0x4000;
const PSG_CUTOFF: i32 = 0x6;
const DELTA_CLOCK: f32 = 3_579_545.0f32 / 16.0f32 / 48_000.0f32;
const T_PER_SAMPLE_FP: u64 = MSX_CLOCK_HZ * 65_536 / RATE;
/// 출력 크기: blueMSX 버퍼(SN76489 = 4 x da)를 우리 AY PSG 크기(채널당 7000)로 환산 = da x 4 x 7000 / (9 x 9897)
const OUT_NUM: i64 = 28_000;
const OUT_DEN: i64 = 89_073;
const FLT_MIN: f32 = f32::MIN_POSITIVE;

/// blueMSX `VoltTables[VOL_FULL]`
const VOLT_TABLE: [i32; 16] = [9897, 9897, 9897, 8432, 6912, 5514, 4482, 3584, 2851, 2196, 1764, 1365, 1065, 832, 666, 0];

/// SN76489.
#[derive(Debug, Clone)]
pub struct Sn76489 {
    /// 0·2·4 = 톤 주기(10비트), 1·3·5·7 = 감쇠(0~15), 6 = 잡음 (비트 2 = FB, 비트 1~0 = NF)
    pub regs: [i32; 8],
    pub latch: i32,
    pub shift_reg: i32,
    pub noise_freq: i32,
    /// 남은 틱
    pub tone_freq: [i32; 4],
    /// +1 / -1
    pub tone_flip: [i32; 4],
    pub tone_interp: [f32; 4],
    /// 샘플 안의 틱 소수부
    pub clock: f32,
    /// DC 제거·저역 필터 상태
    pub ctrl_vol: i32,
    pub old_vol: i32,
    pub da_vol: i32,
    /// 이번 프레임 소리가 있었음 (계기용)
    pub seen: bool,
    /// 믹서 음량 0~100 %
    pub vol: u8,
    /// 다음 샘플의 CPU T-state (16.16 고정소수점)
    pub next_sample_fp: u64,
    pub buf: [i16; FRAME_MAX],
    pub buf_n: usize,
    /// 줄(톤 3 + 잡음)마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub lines: crate::lines::Lines<4>,
}

impl Sn76489 {
    pub const fn new() -> Self {
        Self {
            regs: [0; 8],
            latch: 0,
            shift_reg: 0,
            noise_freq: 0,
            tone_freq: [0; 4],
            tone_flip: [0; 4],
            tone_interp: [0.0; 4],
            clock: 0.0,
            ctrl_vol: 0,
            old_vol: 0,
            da_vol: 0,
            seen: false,
            vol: 0,
            next_sample_fp: 0,
            buf: [0; FRAME_MAX],
            buf_n: 0,
            lines: crate::lines::Lines::new(),
        }
    }

    /// 9.0.23 `sn_reset` (memset 0 한 뒤 초기값)
    pub fn reset(&mut self, now: Cycles) {
        *self = Self::new();
        self.vol = 100;
        for i in 0..=3 {
            self.regs[2 * i] = 1;
            self.regs[2 * i + 1] = 0xF;
            self.noise_freq = 0x10;
            self.tone_freq[i] = 0;
            self.tone_flip[i] = 1;
            self.tone_interp[i] = FLT_MIN;
        }
        self.clock = 0.0;
        self.latch = 0;
        self.shift_reg = 1 << (SRW_COLECO - 1);
        self.next_sample_fp = now.get() << 16;
    }

    /// 포트 F0h 쓰기 (9.0.23 `sn_write`)
    pub fn write(&mut self, data: u8) {
        let data = i32::from(data);
        if data & 0x80 != 0 {
            self.latch = (data >> 4) & 0x07;
            let l = usize::try_from(self.latch & 0x07).unwrap_or(0);
            self.regs[l] = (self.regs[l] & 0x3f0) | (data & 0x0f);
        } else {
            // 래치는 쓰기에서 늘 0~7 (음수는 망가진 상태 파일뿐 — panic 대신 0)
            let l = usize::try_from(self.latch).unwrap_or(0);
            if (self.latch & 1) == 0 && self.latch < 5 {
                self.regs[l] = (self.regs[l] & 0x0f) | ((data & 0x3f) << 4);
            } else {
                self.regs[l] = data & 0x0f;
            }
        }
        match self.latch {
            0 | 2 | 4 => {
                if self.latch == 4 && (self.regs[6] & 3) == 0x03 {
                    self.noise_freq = self.regs[4];
                }
            }
            6 => {
                self.shift_reg = SR_INIT;
                if (self.regs[6] & 3) == 0x03 {
                    self.noise_freq = self.regs[4];
                } else {
                    self.noise_freq = 0x10 << (self.regs[6] & 0x3);
                }
            }
            _ => {}
        }
    }

    /// 샘플 하나 (9.0.23 `gen_sample`)
    fn gen_sample(&mut self) {
        let mut sample: i32 = 0;
        for i in 0..3 {
            let v = if self.tone_interp[i] > FLT_MIN {
                (VOLT_TABLE[self.regs[2 * i + 1] as usize] as f32 * self.tone_interp[i]) as i32
            } else {
                VOLT_TABLE[self.regs[2 * i + 1] as usize] * self.tone_flip[i]
            };
            let v = self.lines.gain(i, v);
            if self.lines.watching() {
                self.lines.tap(i, v);
            }
            sample += v;
        }
        let v = self.lines.gain(3, VOLT_TABLE[self.regs[7] as usize] * (self.shift_reg & 0x1) * 2);
        if self.lines.watching() {
            self.lines.tap(3, v);
        }
        sample += v;

        // DC 오프셋 제거
        self.ctrl_vol = sample.wrapping_sub(self.old_vol).wrapping_add(0x3fe7i32.wrapping_mul(self.ctrl_vol) / 0x4000);
        self.old_vol = sample;
        // 1극 저역 IIR
        self.da_vol = self.da_vol.wrapping_add(2i32.wrapping_mul(self.ctrl_vol.wrapping_sub(self.da_vol)) / 3);

        let out = ((i64::from(self.da_vol) * OUT_NUM / OUT_DEN) as i32).wrapping_mul(i32::from(self.vol)) / 100;
        if out != 0 {
            self.seen = true;
        }
        if self.buf_n < FRAME_MAX {
            self.buf[self.buf_n] = crate::sat_i16(out);
            self.buf_n += 1;
        }

        // 한 샘플 길이만큼 클럭을 나아가게 함
        self.clock += DELTA_CLOCK;
        let cps = self.clock as i32;
        self.clock -= cps as f32;

        for f in &mut self.tone_freq[..3] {
            *f -= cps;
        }
        if self.noise_freq == 0x80 {
            self.tone_freq[3] = self.tone_freq[2];
        } else {
            self.tone_freq[3] -= cps;
        }

        for i in 0..=2 {
            if self.regs[2 * i] == 0 {
                self.tone_flip[i] = 1;
                self.tone_interp[i] = FLT_MIN;
                self.tone_freq[i] = 0;
            } else if self.tone_freq[i] <= 0 {
                if self.regs[i * 2] > PSG_CUTOFF {
                    self.tone_interp[i] = ((cps as f32 - self.clock + (2 * self.tone_freq[i]) as f32) * self.tone_flip[i] as f32) / (cps as f32 + self.clock);
                    self.tone_flip[i] = -self.tone_flip[i];
                } else {
                    self.tone_flip[i] = 1;
                    self.tone_interp[i] = FLT_MIN;
                }
                self.tone_freq[i] += self.regs[i * 2] * (cps / self.regs[i * 2] + 1);
            } else {
                self.tone_interp[i] = FLT_MIN;
            }
        }

        if self.noise_freq == 0 {
            self.tone_flip[3] = 1;
            self.tone_freq[3] = 0;
        } else if self.tone_freq[3] <= 0 {
            self.tone_flip[3] = -self.tone_flip[3];
            if self.noise_freq != 0x80 {
                self.tone_freq[3] += self.noise_freq * (cps / self.noise_freq + 1);
            }
            if self.tone_flip[3] == 1 {
                let mut feedback;
                if self.regs[6] & 0x4 != 0 {
                    feedback = self.shift_reg & FB_COLECO;
                    feedback ^= feedback >> 8;
                    feedback ^= feedback >> 4;
                    feedback ^= feedback >> 2;
                    feedback ^= feedback >> 1;
                    feedback &= 1;
                } else {
                    feedback = self.shift_reg & 1;
                }
                self.shift_reg = (self.shift_reg >> 1) | (feedback << (SRW_COLECO - 1));
            }
        }
    }

    /// `now`(CPU T-state)까지 샘플 생성 (9.0.23 `sn_sync`)
    pub fn sync(&mut self, now: Cycles) {
        while Cycles::new(self.next_sample_fp >> 16) <= now {
            self.gen_sample();
            self.next_sample_fp += T_PER_SAMPLE_FP;
        }
    }

    /// 줄 `c`(0~2 톤, 3 잡음)의 지금 음
    pub fn line_voice(&self, c: usize) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice, note_of};
        let c = c.min(3);
        let voice = if c == 3 { Voice::Noise } else { Voice::Tone };
        let note = if self.regs[2 * c + 1] == 0xF {
            Note::Off
        } else if c == 3 {
            Note::Noise
        } else {
            match u64::try_from(self.regs[2 * c]) {
                Ok(p) if p > 0 => note_of(msx_types::MSX_CLOCK_HZ * 1000 / 32 / p),
                _ => Note::Off,
            }
        };
        (voice, note)
    }

    /// 소리가 날 수 있는 상태인가 (감쇠 < 15 인 채널이 있음, 9.0.23 `sn_active`)
    pub fn active(&self) -> bool {
        self.regs[1] != 0xF || self.regs[3] != 0xF || self.regs[5] != 0xF || self.regs[7] != 0xF
    }
}

impl Default for Sn76489 {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Sn76489 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; regs, latch, shift_reg, noise_freq, tone_freq, tone_flip, ctrl_vol, old_vol, da_vol, seen, vol, next_sample_fp, buf, buf_n);
        // 실수는 비트 그대로 (정수 줄로)
        let mut ti = self.tone_interp.map(f32::to_bits);
        crate::state::Field::st(&mut ti, v, "tone_interp");
        self.tone_interp = ti.map(f32::from_bits);
        let mut ck = self.clock.to_bits();
        crate::state::Field::st(&mut ck, v, "clock");
        self.clock = f32::from_bits(ck);
        v.leave();
    }
}


// made in Kim.T.W. 수정일 : 2026-12-09
//! FM 칩(49,716 Hz) → 48 kHz 속도 변환용 창 사인 표 — 직선 보간 대신 앞뒤 16 표본을 쓴다 (MSX-MUSIC·MSX-AUDIO, blueMSX+ 가 쓰는 것과 같은 생각).
//!
//! 한 표본을 만들 때 `s[0..16]`(오래된 것부터) 중 `s[7]` 과 `s[8]` 사이, `s[7]` 에서 `위상/256` 만큼 간 자리의 값을 낸다.
//! 그래서 소리는 입력 표본 7~8 개(약 0.15 ms) 늦게 나온다. 정수 Q14 표, 곱셈 16번. 차단 주파수는 입력 나이퀴스트의 90 % 쯤(출력 나이퀴스트 아래).

use libm::{cos, sin};

pub const TAPS: usize = 16;
pub const PHASES: usize = 256;
const QB: u32 = 14;
const PI: f64 = core::f64::consts::PI;

/// 창 사인 한 점 (넓이 1, 차단 0.45 사이클/표본, Blackman 창 ±8)
fn kernel(x: f64) -> f64 {
    const FC2: f64 = 0.9;
    if !(-8.0..=8.0).contains(&x) {
        return 0.0;
    }
    let a = PI * FC2 * x;
    let s = if x == 0.0 { FC2 } else { FC2 * sin(a) / a };
    s * (0.42 + 0.5 * cos(PI * x / 8.0) + 0.08 * cos(2.0 * PI * x / 8.0))
}

/// 위상 256 × 16 표본 몫 표
pub struct SincTab {
    t: [i32; PHASES * TAPS],
    built: bool,
}

impl core::fmt::Debug for SincTab {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SincTab")
    }
}

impl SincTab {
    pub const fn empty() -> Self {
        Self { t: [0; PHASES * TAPS], built: false }
    }

    pub fn is_built(&self) -> bool {
        self.built
    }

    /// 표를 만든다 (한 번만 하면 됨)
    pub fn build(&mut self) {
        if self.built {
            return;
        }
        for p in 0..PHASES {
            let f = p as f64 / PHASES as f64;
            let mut sum = 0i32;
            for k in 0..TAPS {
                let q = libm::round(kernel(k as f64 - 7.0 - f) * f64::from(1u32 << QB)) as i32;
                self.t[p * TAPS + k] = q;
                sum += q;
            }
            // 합이 정확히 1.0 이 되게 (직류가 새지 않게)
            self.t[p * TAPS + 7] += (1 << QB) - sum;
        }
        self.built = true;
    }

    /// `ph` = 위상(0..256). `s` = 오래된 것부터 16 표본
    pub fn apply(&self, ph: usize, s: &[i32; TAPS]) -> i32 {
        let row = &self.t[(ph % PHASES) * TAPS..(ph % PHASES + 1) * TAPS];
        let mut acc = 0i64;
        for (c, x) in row.iter().zip(s) {
            acc += i64::from(*c) * i64::from(*x);
        }
        (acc >> QB) as i32
    }
}


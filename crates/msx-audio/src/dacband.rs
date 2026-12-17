// made in Kim.T.W. 수정일 : 2026-12-09
//! DAC·PCM 대역 제한 (blueMSX+ 의 BlipBuffer 와 같은 생각, 코드는 새로 짬): 값이 바뀌는 순간마다 "계단"을 창 사인(Blackman 창 × sinc, 길이 16)으로 둥글게 만들어
//! 48 kHz 표본에 더한다. 한 점만 집으면 DA 를 쓰는 시각이 표본 칸에 걸려 지직거리고(앨리어싱), 구간 평균은 높은 소리를 깎는다.
//!
//! - 계단이 일어난 시각을 표본 칸의 1/64 까지 쓴다(64 위상). 칸마다 16 표본에 퍼지는 몫 표를 처음에 한 번 만든다(`libm` 의 sin·cos, 정수 Q12 로 자름).
//! - 소리는 8 표본(약 0.17 ms) 늦게 나온다. 앞으로 퍼지는 몫을 이미 낸 표본에 되돌려 쓸 수 없어서다. 프레임 끝에 남은 몫은 다음 프레임으로 넘긴다.
//! - 정수만 쓴다. 한 계단당 곱셈 16번이라 CPU 는 거의 안 든다.
//! - 값은 `(DA 값 − 128) × 256` (Q8) 로 나온다.

use crate::psg::FRAME_MAX;
use libm::{cos, sin};

/// 한 계단이 퍼지는 표본 수
const TAPS: usize = 16;
/// 칸 안 위상 해상도
const PHASES: usize = 64;
/// 몫 표의 소수 자리 (Q12)
const QB: u32 = 12;
const PI: f64 = core::f64::consts::PI;

/// 길이 16 창 사인의 임펄스 응답 (넓이 1, 차단 = 나이퀴스트의 90 %)
fn kernel(x: f64) -> f64 {
    const FC2: f64 = 0.9;
    if !(-8.0..=8.0).contains(&x) {
        return 0.0;
    }
    let a = PI * FC2 * x;
    let s = if x == 0.0 { FC2 } else { FC2 * sin(a) / a };
    let w = 0.42 + 0.5 * cos(PI * x / 8.0) + 0.08 * cos(2.0 * PI * x / 8.0);
    s * w
}

/// `[a, b]` 의 심프슨 적분 (16 칸)
fn integrate(a: f64, b: f64) -> f64 {
    const N: usize = 16;
    let h = (b - a) / N as f64;
    let mut s = kernel(a) + kernel(b);
    for i in 1..N {
        s += kernel(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    s * h / 3.0
}

/// 한 DAC 줄의 대역 제한기
pub struct DacBand {
    /// `[위상][칸]` — 계단 하나가 칸 `k`(0..16)에 더하는 몫 (Q12, 위상마다 합 = 4096)
    table: [i32; PHASES * TAPS],
    /// 아직 안 합친 몫(임펄스 꼴). 앞 `TAPS` 칸은 지난 프레임에서 넘어온 것
    d: [i64; FRAME_MAX + TAPS],
    /// 지금까지 합친 값 (Q8 × Q12)
    level: i64,
    /// 마지막으로 받은 DA 값
    prev: u8,
}

impl core::fmt::Debug for DacBand {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("DacBand")
    }
}

impl DacBand {
    /// 표를 만들고 DA 값 `init` 에서 조용히 시작한다
    pub fn new(init: u8) -> Self {
        let mut table = [0i32; PHASES * TAPS];
        for p in 0..PHASES {
            let phi = p as f64 / PHASES as f64;
            let mut sum = 0i32;
            for k in 0..TAPS {
                // 칸 k 는 구간 [k-8-φ, k-7-φ] 의 넓이 (창 밖은 0)
                let a = (k as f64 - 8.0 - phi).max(-8.0);
                let b = (k as f64 - 7.0 - phi).min(8.0);
                let v = if b > a { integrate(a, b) } else { 0.0 };
                let q = libm::round(v * f64::from(1u32 << QB)) as i32;
                table[p * TAPS + k] = q;
                sum += q;
            }
            // 합이 정확히 1.0 이 되게 가운데 칸에서 맞춘다 (남는 값이 쌓여 흐르지 않게)
            table[p * TAPS + 7] += (1 << QB) - sum;
        }
        Self { table, d: [0; FRAME_MAX + TAPS], level: Self::settled(init), prev: init }
    }

    fn settled(v: u8) -> i64 {
        ((i64::from(v) - 128) * 256) << QB
    }

    /// 처음 상태로 (리셋)
    pub fn reset(&mut self, init: u8) {
        self.d = [0; FRAME_MAX + TAPS];
        self.level = Self::settled(init);
        self.prev = init;
    }

    /// 시각 `u`(= 표본 × 64 + 위상)에서 값이 `v` 로 바뀜
    fn step(&mut self, u: usize, n: usize, v: u8) {
        let delta = (i64::from(v) - i64::from(self.prev)) * 256;
        self.prev = v;
        if delta == 0 {
            return;
        }
        let (ni, ph) = if u / PHASES >= n { (n - 1, PHASES - 1) } else { (u / PHASES, u % PHASES) };
        let row = &self.table[ph * TAPS..(ph + 1) * TAPS];
        for (k, &c) in row.iter().enumerate() {
            self.d[ni + 1 + k] += delta * i64::from(c);
        }
    }

    /// 한 프레임. `ts`(프레임 시작부터의 CPU 클록)·`vs` = DA 쓰기 기록, `init` = 프레임 시작 때 DA 값, `frame_t` = 프레임 길이(클록).
    /// `out[..n]` 에 표본마다 `(값 − 128) × 256` 근처의 대역 제한된 값을 쓴다.
    pub fn run(&mut self, init: u8, ts: &[u32], vs: &[u8], frame_t: u32, out: &mut [i32]) {
        let n = out.len().min(FRAME_MAX);
        if n == 0 {
            return;
        }
        // 밖에서 값이 바뀌어 있었다면(리셋·몇 프레임 건너뜀) 맨 앞의 계단으로 본다
        if self.prev != init {
            self.step(0, n, init);
        }
        for (&t, &v) in ts.iter().zip(vs) {
            let u = if frame_t == 0 { 0 } else { (u64::from(t.min(frame_t)) * n as u64 * PHASES as u64 / u64::from(frame_t)) as usize };
            self.step(u, n, v);
        }
        for (i, o) in out[..n].iter_mut().enumerate() {
            self.level += self.d[i];
            *o = (self.level >> QB) as i32;
        }
        // 넘어간 몫은 앞으로 당기고 나머지를 비운다
        self.d.copy_within(n..n + TAPS, 0);
        self.d[TAPS..n + TAPS].fill(0);
    }
}


// made in Kim.T.W. 수정일 : 2026-12-16
//! 아날로그 출력 회로 — DAC 뒤의 필터·증폭을 거쳐 32 kHz → 48 kHz. 정수 계산만 (UEFI 판은 부동소수점이 느리다).
//!
//! 원본(gearmulator `88emu/88lib/analog`)의 회로 모형을 [`super::analog_tab`] 의 다상 FIR 표로 옮겨 놓았다.
//! 입력은 보드의 값(DAC 눈금 × 256), 출력은 16 비트 눈금의 `i32` (자르지 않음 — 크기 맞춤은 부르는 쪽).

use super::analog_tab::{CM64_LA, CM64_PCM, FLAT, HP_LA, HP_MIXER, LA, TAPS};

/// CM-64 의 LA 쪽은 CM-32L 출력단 뒤에 섞기 증폭의 직류 차단을 한 번 더 지난다
const HP_CM64_LA: [i32; 3] = [HP_LA[0], HP_LA[1], HP_MIXER[0]];

/// 어느 회로를 거치나
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Circuit {
    /// CM-32L · 새 MT-32
    La,
    /// CM-64 의 LA 쪽
    Cm64La,
    /// CM-64 의 PCM 쪽
    Cm64Pcm,
    /// 회로 없이 48 kHz 로만 (옛 MT-32 · CM-32LN)
    Flat,
}

/// 회로 한 벌 (스테레오)
pub struct Analog {
    circuit: Circuit,
    /// 지난 입력 (두 번 적어 둬서 잘라 쓰지 않고 읽는다)
    history: [[i32; TAPS * 2]; 2],
    at: usize,
    /// 직류 차단 3 단까지의 (지난 입력, 지난 출력)
    dc: [[(i32, i64); 3]; 2],
    phase: u32,
}

impl Analog {
    /// 새 회로
    pub const fn new(circuit: Circuit) -> Self {
        Self { circuit, history: [[0; TAPS * 2]; 2], at: 0, dc: [[(0, 0); 3]; 2], phase: 0 }
    }

    /// 처음 상태로, 회로 바꾸기
    pub fn reset(&mut self, circuit: Circuit) {
        *self = Self::new(circuit);
    }

    /// 32 kHz 표본 하나 넣기
    fn push(&mut self, l: i32, r: i32) {
        let poles: &[i32] = match self.circuit {
            Circuit::La => &HP_LA,
            Circuit::Cm64La => &HP_CM64_LA,
            Circuit::Cm64Pcm => &HP_MIXER,
            Circuit::Flat => &[],
        };
        self.at = if self.at == 0 { TAPS - 1 } else { self.at - 1 };
        for (ch, input) in [l, r].into_iter().enumerate() {
            let mut x = input;
            for (state, &pole) in self.dc[ch].iter_mut().zip(poles) {
                // y = x - x1 + pole·y1 (y 는 아래 8 비트를 더 지녀 직류가 남지 않게; 곱은 i64 를 넘지 않게 6 비트 먼저 내림)
                let y = (i64::from(x - state.0) << 8) + (((state.1 >> 6) * i64::from(pole)) >> 24);
                *state = (x, y);
                x = (y >> 8) as i32;
            }
            self.history[ch][self.at] = x;
            self.history[ch][self.at + TAPS] = x;
        }
    }

    fn filter(&self, ch: usize, phase: usize) -> i32 {
        let table = match self.circuit {
            Circuit::La => &LA[ch][phase],
            Circuit::Cm64La => &CM64_LA[ch][phase],
            Circuit::Cm64Pcm => &CM64_PCM[ch][phase],
            Circuit::Flat => &FLAT[phase],
        };
        let history = &self.history[ch][self.at..self.at + TAPS];
        let sum: i64 = table.iter().zip(history).map(|(&c, &x)| i64::from(c) * i64::from(x)).sum();
        // Q24 계수 × (DAC × 256) → 16 비트 눈금
        ((sum + (1 << 31)) >> 32) as i32
    }

    /// 48 kHz 표본 하나. 필요한 만큼 `next` 로 32 kHz 표본(DAC 눈금 × 256)을 가져온다
    pub fn render(&mut self, mut next: impl FnMut() -> (i32, i32)) -> (i32, i32) {
        // 768 kHz 눈금: 나가는 표본은 16 칸, 들어오는 표본은 24 칸마다
        while self.phase >= 24 {
            let (l, r) = next();
            self.push(l, r);
            self.phase -= 24;
        }
        let p = (self.phase / 8) as usize;
        self.phase += 16;
        (self.filter(0, p), self.filter(1, p))
    }
}

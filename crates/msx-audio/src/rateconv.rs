// made in Kim.T.W. 수정일 : 2026-11-28
//! 칩 속도 변환기 (9.0.23 `third_party/emu2413`·`emu8950` 의 `*_RateConv`): 칩이 clk/72 Hz 로 내는 표본을 창 사인(Blackman 창 × sinc, 길이 LW = 16)으로 출력 주파수로 바꾼다.
//! 두 칩 코어의 코드가 같아 하나로 옮겼다. 표 `sinc_table` 은 `double` 의 sin·cos 로 만들어 정수로 자른다 — 9.0.23 과 같은 값이어야 하므로 `libm`(순수 Rust, 승인된 외부 크레이트)을 쓰고,
//! 시험이 C 에서 뽑은 표와 같은지 비교한다. 칩 clk/72 가 출력 주파수와 (반올림해) 같으면 변환기를 안 쓴다.

use libm::{cos, floor, sin};

/// 자르는 길이 (짝수)
const LW: usize = 16;
/// sinc 표 해상도 (0 ≤ x < 1 이 256 칸)
const SINC_RESO: usize = 256;
const SINC_AMP_BITS: i32 = 12;
/// C 의 `_PI_` 와 같은 double 값
const PI: f64 = core::f64::consts::PI;
const TABLE_LEN: usize = SINC_RESO * LW / 2;

fn blackman(x: f64) -> f64 {
    0.42 - 0.5 * cos(2.0 * PI * x) + 0.08 * cos(4.0 * PI * x)
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 { 1.0 } else { sin(PI * x) / (PI * x) }
}

fn windowed_sinc(x: f64) -> f64 {
    blackman(0.5 + 0.5 * x / (LW / 2) as f64) * sinc(x)
}

/// 속도 변환기 한 채널
#[derive(Debug, Clone)]
pub struct RateConv {
    f_ratio: f64,
    timer: f64,
    buf: [i16; LW],
    sinc_table: [i16; TABLE_LEN],
}

impl RateConv {
    /// 이 칩 clk/72 (`f_inp`) 와 출력 주파수(`f_out`)로 변환기가 필요한가 (`floor(f_inp) != f_out && floor(f_inp + 0.5) != f_out`)
    pub fn needed(f_inp: f64, f_out: f64) -> bool {
        floor(f_inp) != f_out && floor(f_inp + 0.5) != f_out
    }

    /// `*_RateConv_new` + `*_RateConv_reset`
    pub fn new(f_inp: f64, f_out: f64) -> Self {
        let f_ratio = f_inp / f_out;
        let mut sinc_table = [0i16; TABLE_LEN];
        for (i, t) in sinc_table.iter_mut().enumerate() {
            let x = i as f64 / SINC_RESO as f64;
            *t = if f_out < f_inp {
                // 내림 변환
                ((1 << SINC_AMP_BITS) as f64 * windowed_sinc(x / f_ratio) / f_ratio) as i32 as i16
            } else {
                // 올림 변환
                ((1 << SINC_AMP_BITS) as f64 * windowed_sinc(x)) as i32 as i16
            };
        }
        Self { f_ratio, timer: 0.0, buf: [0; LW], sinc_table }
    }

    /// 칩 쪽 표본 하나를 넣음 (`putData`)
    pub fn put(&mut self, data: i16) {
        self.buf.copy_within(1.., 0);
        self.buf[LW - 1] = data;
    }

    /// 출력 표본 하나 (`getData`) — 칩 표본 하나를 넣을 때마다 f_out/f_inp 번 불러야 한다
    pub fn get(&mut self) -> i16 {
        self.timer += self.f_ratio;
        let dn = self.timer - floor(self.timer);
        self.timer = dn;
        let mut sum = 0i32;
        for (k, &b) in self.buf.iter().enumerate() {
            let x = (k as f64 - (LW / 2 - 1) as f64) - dn;
            sum += i32::from(b) * i32::from(self.lookup(x));
        }
        (sum >> SINC_AMP_BITS) as i16
    }

    fn lookup(&self, x: f64) -> i16 {
        let mut index = (x * SINC_RESO as f64) as i32 as i16;
        if index < 0 {
            index = -index;
        }
        self.sinc_table[(index as usize).min(TABLE_LEN - 1)]
    }

}


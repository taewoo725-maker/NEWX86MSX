// made in Kim.T.W. 수정일 : 2026-12-12
//! SC-8850 을 뺀 판의 빈 껍데기 (feature `sc8850` 꺼짐). [`super::synth`] 와 같은 이름·같은 길이지만 롬을 물려도 켜지지 않는다(`start` 는 늘 `false`).
//! 보드·LCD·XP·SH-2 풀이 코드가 이 판에는 들어가지 않는다 (안 쓰는 코드가 크기를 먹지 않게).

use super::par::ParRun;
use crate::gs::GsSynth;

/// 이 판에 SC-8850 이 들어 있나
pub const AVAILABLE: bool = false;

/// 켜지지 않는 SC-8850
#[derive(Default)]
pub struct Sc8850Synth;

impl Sc8850Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self
    }

    /// 일꾼 길을 끼울 곳 — 이 판에서는 쓸 곳이 없다
    pub fn set_par(&mut self, _par: Option<&'static (dyn ParRun + Sync)>) {}

    /// 이 판에는 SC-8850 이 없어 늘 `false`
    pub fn start(&mut self, _cpu: &'static [u8], _program: &[u8], _data: &'static [u8], _wave: &'static [u8]) -> bool {
        false
    }

    /// 앞면 LCD — 없음
    pub fn render_lcd(&self, _out: &mut [u8]) {}
}

/// 값 다이얼 비트 (켜진 판과 같은 번호)
pub const ENC_DEC: u8 = 30;
/// 값 다이얼 +1 비트
pub const ENC_INC: u8 = 31;

impl GsSynth for Sc8850Synth {
    fn ready(&self) -> bool {
        false
    }
    fn midi(&mut self, _b: u8) {}
    fn reset(&mut self) {}
    fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        l.fill(0);
        r.fill(0);
    }
    fn model_name(&self) -> &'static str {
        "SC-8850"
    }
    fn close(&mut self) {}
    fn steps(&self) -> u32 {
        0
    }
}

impl core::fmt::Debug for Sc8850Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Sc8850Synth(off)")
    }
}

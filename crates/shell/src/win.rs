// made in Kim.T.W. 수정일 : 2026-12-25
//! 화면 위 창 [`Win`] — 메뉴·단축키로 고른 동작이 여는 창 (구조조정 P4 단계 1, 옛 `main.rs` 의 `win_choice` 번호 2~41).
//!
//! 창을 여는 동작([`Act`])은 [`Win::of_act`] 로 창이 되고, `main.rs` 의 창 블록이 이 값으로 받는다.
//! 블록 차례(속성 → 믹서 → MIDI 믹서 → 입력 장치 → 화면 효과 → 상태 저장·불러오기 → 키 편집기 → 시스템 보기 → 정보 → 도움말)는 그대로라
//! 속성 창의 "열기 >" 가 고른 창(믹서·입력 장치·화면 효과 …)이 같은 바퀴에서 이어 열린다.

use crate::act::Act;

/// 창 (옛 번호는 [`Win::num`] — 9.0.23 F10 목록·창 번호에서 온 것)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win {
    /// 믹서 (옛 2)
    Mixer,
    /// 상태 불러오기 (옛 4)
    StateLoad,
    /// 키 편집기 (옛 5)
    KeyEdit,
    /// 단축키 편집기 (9.0.23 대화 창 8 — 이쪽 8 은 입력 장치라 9 번을 붙임, `scwin`)
    ScEdit,
    /// 시스템 보기 (옛 6 — 시험판은 첫 줄 = 진단 저장)
    SysView,
    /// 도움말 (옛 7)
    Help,
    /// 입력 장치 (옛 8)
    Input,
    /// MIDI 믹서 (옛 19, 9.0.23 창 19)
    MidiMix,
    /// MIDI 전면창 (새 창 — 옛 번호 없음, 42 를 붙임, `midifront`)
    MidiFront,
    /// 세부 믹서 (새 창 — 옛 번호 없음, 43 을 붙임, `linemix`)
    LineMix,
    /// X86MSX R 에 대하여 (옛 32, `aboutwin`)
    About,
    /// 카메라 창 (`camwin`)
    Camera,
    /// 속성 창 (옛 41, `propwin`)
    Props,
    /// 들여다보기 창 (새 창 — 44, `inspwin`)
    Inspect,
}

impl Win {
    /// 창을 여는 동작 → 창 (창을 열지 않는 동작은 `None`)
    pub fn of_act(a: Act) -> Option<Win> {
        match a {
            Act::PropsMix => Some(Win::Mixer),
            Act::StateLoad => Some(Win::StateLoad),
            Act::KeymapEdit => Some(Win::KeyEdit),
            Act::ScEdit => Some(Win::ScEdit),
            Act::SysView => Some(Win::SysView),
            Act::Help => Some(Win::Help),
            Act::PropsKb => Some(Win::Input),
            Act::Camera => Some(Win::Camera),
            Act::PropsEmu
            | Act::PropsVideo
            | Act::PropsEffects
            | Act::PropsSound
            | Act::PropsOutput
            | Act::PropsMidi => Some(Win::Props),
            Act::About => Some(Win::About),
            Act::MidiMix => Some(Win::MidiMix),
            Act::MidiFront => Some(Win::MidiFront),
            Act::LineMix => Some(Win::LineMix),
            Act::Inspect => Some(Win::Inspect),
            _ => None,
        }
    }

    /// 옛 창 번호 (문서·기록용)
    pub const fn num(self) -> u8 {
        match self {
            Win::Mixer => 2,
            Win::StateLoad => 4,
            Win::KeyEdit => 5,
            Win::ScEdit => 9,
            Win::SysView => 6,
            Win::Help => 7,
            Win::Input => 8,
            Win::MidiMix => 19,
            Win::MidiFront => 42,
            Win::LineMix => 43,
            Win::About => 32,
            Win::Camera => 10,
            Win::Props => 41,
            Win::Inspect => 44,
        }
    }
}

/// 믹서 단축키(F12)를 믹서·세부 믹서가 떠 있을 때 받으면: 믹서 → 세부 믹서 → 닫힘 (마스터님 2026-12-25).
/// `None` = 이 차례와 상관없는 창, `Some(다음 일)` = 지금 창을 닫고 할 일 (`Some(None)` = 다 닫음)
pub fn mixer_key_next(open: Win) -> Option<Option<Act>> {
    match open {
        Win::Mixer => Some(Some(Act::LineMix)),
        Win::LineMix => Some(None),
        _ => None,
    }
}


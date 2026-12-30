// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8850 이식 (gearmulator `88emu` 의 `boards/sc8850.cpp`, GPL-3.0). SH-2(SH7016) CPU · 서브 MCU · SED1335 LCD · XP·LSP 와 이를 묶는 보드.
#[cfg(feature = "sc8850")]
pub mod board;
// 게이트 어레이는 XV-3080 도 쓰므로 SC-8850 을 뺀 판에도 들어간다
pub mod lcd;
pub mod par;
pub mod sh2;
pub mod submcu;
#[cfg(feature = "sc8850")]
pub mod synth;
/// 이 음원을 뺀 판(`--no-default-features`)의 빈 껍데기: 같은 이름·같은 길로 쓰이지만 켜지지 않아 보드·LCD·SH-2 풀이 코드가 들어가지 않는다
#[cfg(not(feature = "sc8850"))]
#[path = "synth_off.rs"]
pub mod synth;

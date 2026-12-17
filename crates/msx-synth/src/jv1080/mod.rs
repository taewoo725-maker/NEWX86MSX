// made in Kim.T.W. 수정일 : 2026-12-13
//! JV-1080 이식 (gearmulator `88emu` 의 `boards/nu10b.cpp` · `nu10b.h`, GPL-3.0). SH7034 CPU(`sc8850::sh2` 의 SH7034) · XP 음원 칩(`sc88::xp`) ·
//! 게이트 어레이를 묶어 GM 모드로 돈다. 웨이브 롬 4 개는 SC-88 과 같은 배선이라 `sc88::descramble` 로 푼다.
pub mod board;
pub mod gate_array;
pub mod lcd;
pub mod synth;

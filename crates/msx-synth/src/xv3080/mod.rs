// made in Kim.T.W. 수정일 : 2026-12-13
//! XV-3080 이식 (gearmulator `88emu` 의 `boards/miig5.cpp` · `miig5.h`, GPL-3.0). SH7042A CPU(`sc8850::sh2` 의 SH7042) · XP 음원 칩 둘(`sc88::xp`) ·
//! 게이트 어레이(SC-8850 과 같은 TC160G22AF)를 묶어 GM 모드로 돈다. 웨이브 롬은 이미 풀린 32 MiB 그림을 그대로 쓴다.
//! MIDI 입력은 원본 `MidiRateLimiter` 를 메시지 단위로 옮겼다 ([`midi_in`] — 넘쳐도 반쪽 메시지는 안 간다).
pub mod board;
pub mod midi_in;
pub mod synth;

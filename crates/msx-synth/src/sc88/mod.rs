// made in Kim.T.W. 수정일 : 2026-12-11
//! Roland SC-88 — gearmulator `88emu` 의 `boards/sc88.cpp` 이식 (GPL-3.0, 원저작자 고지는 각 파일 머리 참고).
//!
//! 구성: H8/500 CPU 와 온칩 주변장치 [`h8500`] · PCM·음색 칩 XP [`xp`]. 모두 `no_std`·힙 없음(고정 배열).
//! 조립(`Sc88` 보드)은 두 조각이 갖춰진 뒤 이 파일에 더한다.

pub mod board;
pub mod descramble;
pub mod h8500;
pub mod lsp;
pub mod pro;
pub mod sc880_lcd;
pub mod submcu;
pub mod synth;
pub mod xp;

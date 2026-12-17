// made in Kim.T.W. 수정일 : 2026-12-16
//! Roland LA 보드 (MT-32 · CM-32L · CM-64 의 LA 쪽) 실기 보드 흉내 — gearmulator `88emu` 의 `boards/laBoard` 이식 (GPL-3.0).
//!
//! 구성: MCS-96 CPU ([`crate::cm32p::mcs96`] 를 함께 씀) · 소리 칩 LA32 [`la32`] · 리버브 칩 [`reverb`].
//! 모두 `no_std` · 힙 없음.
//!
//! 에뮬은 [`unit::LaUnit`] (보드 + 아날로그 출력 + MIDI 시각) 을 [`crate::mt32::Synth`] 안에 꽂아 쓴다.
//! 원본과의 비교 도구: `rust/tools/la_ref` (원본 C++ 를 컴파일해 기준값·필터 표를 만든다).

pub mod analog;
mod analog_tab;
pub mod board;
pub mod la32;
mod la32_tables;
pub mod lcd;
pub mod reverb;
pub mod unit;


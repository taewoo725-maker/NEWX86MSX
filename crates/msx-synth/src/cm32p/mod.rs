// made in Kim.T.W. 수정일 : 2026-12-10
//! Roland CM-32P (CM-64 의 PCM 쪽) — gearmulator `88emu` 의 `boards/cm32p.cpp` 이식 (GPL-3.0, 원저작자 고지는 각 파일 머리 참고).
//!
//! 구성: 8x9x(MCS-96) CPU 와 온칩 주변장치 [`mcs96`] · PCM 칩 LP [`lp`] · 출력 칩 RCC [`rcc`]. 모두 `no_std`·힙 없음(고정 배열).
//! 조립(`Cm32p` 보드)은 세 조각이 갖춰진 뒤 이 파일에 더한다.

pub mod board;
pub mod lp;
pub mod mcs96;
pub mod rcc;
pub mod vca;
pub mod wave;


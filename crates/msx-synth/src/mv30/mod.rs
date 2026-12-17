// made in Kim.T.W. 수정일 : 2026-12-13
//! Roland MV-30 Studio M — gearmulator `88emu` 의 `boards/mv30.cpp` 이식 (GPL-3.0, 원저작자 고지는 각 파일 머리 참고).
//!
//! 구성: 80C196KB CPU ([`crate::cm32p::mcs96`] 를 뱅크 모드로) · HG62E33B08F 게이트 어레이 [`gate`] · D-70 소리 길 LP([`crate::cm32p::lp`])
//! → TVF [`tvf`] → RCC([`crate::cm32p::rcc`]) · 시스템 디스크를 읽는 uPD72068 [`fdc`] · T6963C 240×64 LCD [`lcd`] · 앞면판(보드 안).
//! [`board::Mv30`] 가 보드, [`synth::Mv30Synth`] 가 48 kHz 로 바꿔 음원 자리([`crate::gs::GsSynth`])에 꽂는 껍데기.
//! 모두 `no_std`·힙 없음(고정 배열).

pub mod board;
pub mod fdc;
pub mod gate;
pub mod lcd;
pub mod synth;
pub mod tvf;


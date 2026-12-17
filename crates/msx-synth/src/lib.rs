// made in Kim.T.W. 수정일 : 2026-12-16
//! L3 MIDI 음원 합성 — 순수 계산 (구조조정 P2 에서 msx-core 에서 기계적으로 떼어 냄, 동작은 그대로).
//!
//! msx-core 는 이 모듈들을 같은 이름으로 다시 내보낸다(`msx_core::gmsynth` 등 — 셸·다른 크레이트의 길은 그대로).
//! 이 크레이트는 msx-core 에 의존하지 않는다. MIDI 단자에 기계를 꽂는 틀(`mididev`)은 기계 쪽이라 msx-core 에 남았다.
//!
//! - [`gmsynth`] — GM 음원(내장 음색 + SoundFont SF2)
//! - [`mt32`] — Roland MT-32/CM-32L (Munt mt32emu 이식)
//! - [`sc55`] — Roland SC-55 (Nuked-SC55 이식)
//! - [`jv1080`] — Roland JV-1080 GM 모드 (gearmulator `nu10b` 이식)
//! - [`xv3080`] — Roland XV-3080 GM 모드 (gearmulator `miig5` 이식)
//! - [`mv30`] — Roland MV-30 Studio M 의 소리 모듈 쪽 (gearmulator `mv30` 이식, 시스템 디스크로 부팅)
//! - [`level`] — MIDI 기기 소리 크기 맞춤 표 (GAIN 0 dB = 모든 기기 같은 크기, 기준 SC-55mkII)
#![no_std]
#![forbid(unsafe_code)]

pub mod cm32p;
pub mod cm64;
pub mod gmsynth;
pub mod gs;
pub mod jv1080;
pub mod la;
pub mod level;
pub mod mt32;
pub mod mv30;
pub mod resample;
pub mod sc55;
pub mod sc88;
pub mod sc8820;
pub mod sc8850;
pub mod sha256;
pub mod wire;
pub mod xv3080;

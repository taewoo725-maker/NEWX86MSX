// made in Kim.T.W. 수정일 : 2026-12-07
//! L3 화면 칩 — 순수 계산 (구조조정 P2 에서 msx-core 에서 기계적으로 떼어 냄, 동작은 그대로).
//!
//! msx-core 는 이 모듈들을 같은 이름으로 다시 내보낸다(`msx_core::vdp`·`msx_core::v9990` — 셸·다른 크레이트의 길은 그대로).
//! 이 크레이트는 msx-core 에 의존하지 않는다. 상태 저장 트레이트는 [`msx_state`] 의 것을 쓴다.
//!
//! - [`vdp`] — VDP TMS9918A·V9938·V9958 (줄 그리기·명령 엔진 포함)
//! - [`v9990`] — Yamaha V9990 (Gfx9000)
#![no_std]
#![forbid(unsafe_code)]

// 옮긴 모듈이 쓰던 `crate::state::{Field, Visit}`·`crate::st_fields!` 길을 글자 그대로 두려고 (기계적 이동)
use msx_state as state;
use msx_state::st_fields;

pub mod v9990;
pub mod vdp;

/// u32 → usize 첨자. 넓히기만 한다(이 크레이트의 대상은 64 비트라 잘림 없음) — 크레이트 안 u32 첨자 변환을 이 한 곳에 모음 (구조조정 P3-2)
#[inline(always)]
pub(crate) const fn ix(v: u32) -> usize {
    v as usize
}

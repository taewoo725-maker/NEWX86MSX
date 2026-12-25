// made in Kim.T.W. 수정일 : 2026-12-25
//! L3 소리 칩 코어 — 순수 계산 (구조조정 P2 에서 msx-core 에서 기계적으로 떼어 냄, 동작은 그대로).
//!
//! msx-core 는 이 모듈들을 같은 이름으로 다시 내보낸다(`msx_core::psg` 등 — 셸·다른 크레이트의 길은 그대로).
//! 이 크레이트는 msx-core 에 의존하지 않는다. 상태 저장 트레이트는 [`msx_state`] 의 것을 쓴다.
//! 칩을 기계에 붙이고 채널을 섞는 믹서(`Msx::mix`)와 카트리지 안의 칩 배치는 기계 쪽이라 msx-core 에 남았다.
//!
//! - [`psg`] — AY-3-8910 · [`scc`] — 코나미 SCC/SCC+ · [`sn76489`] — TI SN76489
//! - [`opll`] — YM2413 (emu2413 이식) · [`opl`] — Y8950/YM3526/YM3812 (emu8950 이식) · [`rateconv`] — 두 칩의 속도 변환기
//! - [`opl4`] — YMF278B OPL4 (FM: Nuked OPL3 식, 웨이브: ymfm) · [`ym64`] — YM2151/YM2164 · [`ym2608`] — YM2608 OPNA (ymfm 이식)
//! - [`fmtchip`] — FM Towns 음원 한 벌 (YM2612 + RF5C68)
//!
//! 이식한 C 코드의 저작권·조건: 이 크레이트 폴더의 `LICENSE-emu2413`·`LICENSE-emu8950`·`LICENSE-ymfm`.
#![no_std]
#![forbid(unsafe_code)]

// 옮긴 모듈이 쓰던 `crate::state::{Field, Visit, each, idx}`·`crate::st_fields!` 길을 글자 그대로 두려고 (기계적 이동)
use msx_state as state;
use msx_state::st_fields;

pub mod dacband;
pub mod engine;
pub mod fmtchip;
pub mod lines;
pub mod nuked_opll;
pub mod opl;
pub mod opl4;
pub mod opll;
pub mod opll_banks;
pub mod psg;
pub mod sincres;
pub mod rateconv;
pub mod scc;
pub mod sn76489;
pub mod ym2608;
pub mod ym64;

/// [`msx_types::MSX_CLOCK_HZ`] 를 칩 생성자의 u32 폭으로 (`Opll::new(clk: u32, ..)`·`Opl::new`). 잘리지 않음을 컴파일 때 확인
pub(crate) const MSX_CLOCK_HZ_U32: u32 = {
    assert!(msx_types::MSX_CLOCK_HZ <= u32::MAX as u64);
    msx_types::MSX_CLOCK_HZ as u32
};

/// `v.clamp(-32768, 32767) as i16` 와 같은 값 (16비트 표본으로 포화) — `as` 없이
#[inline]
pub(crate) fn sat_i16(v: i32) -> i16 {
    i16::try_from(v).unwrap_or(if v < 0 { i16::MIN } else { i16::MAX })
}

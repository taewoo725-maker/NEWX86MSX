// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 I2CHID_AMD_v1 — AMD 노트북(ACPI `AMDI001x` 컨트롤러)의 DesignWare I2C + HID-over-I2C 터치패드 (종류 TOUCH).
//!
//! 바탕: `hal/src/uefi_i2ctp.rs`(0.5.8 + IO 코어 읽기, 2026-12-18)의 `Dw`·`init` 장치 쪽·`io_poll` 과 `hal/src/tpcore.rs`(복사) — 1번 노트북(Lenovo V14-ARE,
//! ELAN 04F3:0400, 주소 0x15, INT 핀 89)에서 IO 코어로 보고 476 개·오류 0 이었던 길. 레지스터 쪽 `xfer`·`rd_step` 은 붙박이와 글자까지 같다(시험이 대조).
//! 고친 곳은 하나: 읽기 오류 뒤 컨트롤러 다시 맞추기를 기다리지 않는 단계로 나눴다(`engine::Rec`).
//!
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `i2chid_amd_v2` 를 새로 만들어 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod engine;
pub mod kind;
pub mod tpcore;

#[cfg(test)]
mod tests;

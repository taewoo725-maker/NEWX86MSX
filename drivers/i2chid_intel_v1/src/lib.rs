// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 I2CHID_INTEL_v1 — 인텔 노트북(LPSS I2C: PCI 0:15.x·0:19.x 또는 ACPI 모드 `INT33C2`·`INT344x`)의 DesignWare I2C + HID-over-I2C 터치패드 (종류 TOUCH).
//!
//! 바탕: `I2CHID_AMD_v1` 과 같은 엔진(`engine.rs` — `hal/src/uefi_i2ctp.rs` 의 `Dw`·`init` 장치 쪽·`io_poll`, `tpcore.rs` 복사). 인텔 쪽 차이는 코어가 건네는 값으로 갈린다:
//! 빠른 속도(ACPI 가 400 kHz 이상이면 120 MHz 클럭 기준 SCL 값), 켠 뒤·리셋 뒤 60 ms 기다림, LPSS 깨우기(코어가 못 했을 때만), INT 선(GPIO) 안 읽음.
//! 2번 시험 PC(Lenovo Kaby Lake-R, LPSS 8086:9D60, ELAN 04F3 주소 0x15)에서 1218o 로 붙박이가 동작 확인(보고 252·움직임 22627). 블록으로는 실기 확인 전.
//!
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `i2chid_intel_v2` 를 새로 만들어 옆에 둔다.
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

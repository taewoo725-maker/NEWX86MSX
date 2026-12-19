// made in Kim.T.W. 수정일 : 2026-12-19
//! Lenovo IdeaPad 310-15IKB (80TV): direct power-off and EC Wi-Fi switch
//!
//! 블록은 `probe`(이 PC 가 내 일인지) 와 순서(`power_off` …)만 가진다. 하드웨어는 호스트 표의 포트 칸으로만 만진다 (drvabi `board` 약속).
//! 얼린 판: 이 파일들을 고칠 일은 `_v2` 로 새로 만든다 (보호 지문이 바뀌지 않게).
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod blk;
pub mod hw;

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;

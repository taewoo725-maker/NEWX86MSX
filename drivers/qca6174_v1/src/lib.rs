// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 QCA6174_v1 — Qualcomm QCA6174 (PCI 168C:003E, 같은 집안 QCA6164 168C:0041) 무선랜 드라이버(ath10k)를 **얼린** 판.
//!
//! 칩을 만지는 부분(`ath10k`)과 그것이 쓰는 공통 부품(`dev`·`dot11`·`wpa`·`supp`)은 2026-12-18 지금 X86MSX 에 붙박이로 든
//! `rust/crates/wifi/src/` 파일을 그대로 옮긴 것이다 (QCA9377 블록과 같은 코드 — 붙박이는 두 칩을 한 드라이버로 다룬다. QCA6174 실기 확인은 아직 없음).
//! 바꾼 것은 맨 첫 줄(머리 날짜)과 `dev.rs` 의 `net::Nic` 두 줄(호스트 시험에서만)뿐 — 칩에 보내는 레지스터·DMA·펌웨어 순서는 같다.
//! (`ath10k_tests.rs` 끝에 블록 시험 `block_tests.rs` 를 붙였다 — 붙박이 드라이버와 버스 기록을 줄마다 비교)
//!
//! [`abi`] 가 X86MSX 와의 약속(`drvabi` v1)을 맞추는 연결부다: 호스트 함수 표로 버스를 만들고, 드라이버 함수 표를 내준다.
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `qca6174_v2` 를 새로 만들어 `_v1` 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod ath10k;
pub mod dev;
pub mod dot11;
pub mod supp;
pub mod wpa;

/// 단계 로그. 이 블록은 늘 만든다(`diag` 기능으로 빌드) — 버릴지는 호스트가 정한다.
#[macro_export]
macro_rules! dnote {
    ($log:expr, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        #[cfg(any(feature = "diag", test))]
        {
            // 인자를 먼저 계산하고(인자가 `$log` 를 쓰는 호출이어도 되게) 마지막에 `$log` 를 빌린다
            $crate::dev::emit(format_args!($fmt $(, $arg)*), &mut $log);
        }
        // 제품판: 문구(`$fmt`)는 코드에 들어가지 않는다. 인자는 값만 쓰는 척해 "안 쓴 변수" 경고를 막는다.
        #[cfg(not(any(feature = "diag", test)))]
        {
            let _ = &$log;
            $( let _ = &$arg; )*
        }
    }};
}

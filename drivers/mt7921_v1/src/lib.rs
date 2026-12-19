// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 MT7921_v1 — MediaTek MT7921 (PCI 14C3:7961 · 14C3:0608 RZ608) 무선랜 드라이버를 **얼린** 판.
//!
//! 칩을 만지는 부분(`mt7921`·`mt7921_mcu`)과 그것이 쓰는 공통 부품(`dev`·`dot11`·`wpa`·`supp`·`rtw_io`)은
//! 2026-12-18 의 `rust/crates/wifi/src/` 파일(mt7921·mt7921_mcu 는 커밋 5fbad5f8 그대로)을 옮긴 것이다.
//! 바꾼 것은 맨 첫 줄(머리 날짜)과 `dev.rs` 의 `net::Nic` 두 곳(호스트 시험에서만)뿐 — 칩에 보내는 레지스터·DMA·펌웨어 순서는 같다.
//! 붙박이 드라이버는 칩 표 셋(MT7922·MT7921·MT7902)을 같이 갖고 있고, 이 블록은 그중 MT7921 줄([`abi::CHIP_ROW`])만 쓴다.
//!
//! [`abi`] 가 X86MSX 와의 약속(`drvabi` v1)을 맞추는 연결부다: 호스트 함수 표로 버스를 만들고, 드라이버 함수 표를 내준다.
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `mt7921_v2` 를 새로 만들어 `_v1` 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod dev;
pub mod dot11;
pub mod mt7921;
pub mod mt7921_mcu;
pub mod rtw_io;
pub mod supp;
pub mod wpa;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[allow(unsafe_code)]
mod cmp_tests;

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

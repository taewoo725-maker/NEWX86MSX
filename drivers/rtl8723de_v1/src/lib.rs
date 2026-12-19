// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 RTL8723DE_v1 — Realtek RTL8723DE (PCI 10EC:D723) 무선랜 드라이버를 **얼린** 판.
//!
//! 칩을 만지는 부분(`rtw`·`rtw_io`·`rtw_chan`·`rtw_chan21`·`rtw_chan2b`·`rtw_chan23d`·`rtw_rfk`)과 그것이 쓰는 공통 부품(`dev`·`dot11`·`wpa`·`supp`)은
//! 2026-12-18 의 붙박이 드라이버 — 커밋 4cb55aba 의 `rust/crates/wifi/src/` 파일을 그대로 옮긴 것이다 (rtw 파일의 마지막 변경은 5fbad5f8).
//! 바꾼 것은 맨 첫 줄(머리 날짜)과 `dev.rs` 의 `net::Nic` 두 곳(호스트 시험에서만)뿐 — 칩에 보내는 레지스터·DMA·펌웨어 순서는 같다.
//! rtw 집안 칩 네 줄의 표(`rtw::CHIPS`)도 그대로 두고, 연결부([`abi`])가 이 블록이 맡는 장치 하나(10EC:D723)의 줄만 쓴다.
//! (`rtw_tests.rs` 는 같은 시험을 이 블록의 연결부를 거쳐 돌리도록 버스 꾸러미만 바꾸고, 끝에 붙박이 드라이버와의 버스 기록 대조를 더했다)
//!
//! [`abi`] 가 X86MSX 와의 약속(`drvabi` v1)을 맞추는 연결부다: 호스트 함수 표로 버스를 만들고, 드라이버 함수 표를 내준다.
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `rtl8723de_v2` 를 새로 만들어 `_v1` 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod dev;
pub mod dot11;
pub mod rtw;
mod rtw_chan;
mod rtw_chan21;
mod rtw_chan2b;
pub mod rtw_io;
pub mod rtw_rfk;
pub mod supp;
pub mod wpa;

#[cfg(test)]
mod tests;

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

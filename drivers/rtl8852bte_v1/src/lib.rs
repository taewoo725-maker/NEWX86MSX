// made in Kim.T.W. 수정일 : 2026-12-20
//! 드라이버 블록 RTL8852BTE_v1 — Realtek RTL8852BTE (PCI 10EC:B520, Wi-Fi 6, 리눅스 `rtw89`) 의 **1단계**.
//!
//! 하는 일 (리눅스 `rtw89_chip_info_setup` 의 길을 그대로): 칩 판(cv) 읽기 → 전원 켜기(`rtw8852b_pwr_on_func`) → DMAC 처음 설정(DLE·HFC, 펌웨어 올리기 모양)
//! → PCIe 처음 설정(`mac_pre_init`, TX/RX BD 링) → CPU 끄고 → H2C 길(FWCMD 채널 12)로 펌웨어 머리·조각 올리기 → `FREERTOS_DONE`("살아남") → efuse(MAC·RFE).
//! 스캔·접속·송수신은 **아직 없다** — 그래서 끝에 `DEV_FAILED` 에 코드 100(= "1단계 끝, 쓸 수는 없음")을 돌려준다 (`abi`).
//!
//! 출처: 리눅스 `drivers/net/wireless/realtek/rtw89/` (kernel.org stable) — 파일마다 SPDX `GPL-2.0 OR BSD-3-Clause`, 이 저장소(GPL-3.0-or-later)로는 BSD-3-Clause 쪽으로 옮겼다.
//! Copyright(c) 2019-2022  Realtek Corporation. (순서·값·비트 이름을 새로 써서 옮긴 것이라 리눅스 원문 줄은 들어 있지 않다.)
//!
//! **오래 막지 않는다**: 모든 일은 [`dev::Rtw89::poll`] 이 걸음마다 시간 예산(수 ms) 안에서 하고 돌아온다. 리눅스의 `msleep`·`read_poll_timeout` 은 마감 시각으로 바꿨다.
//! 30초 안에 "살아남" 이 안 되면 실패로 끝낸다(호스트의 같은 부팅 되돌리기가 이어받는다).
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

#[allow(unsafe_code)]
pub mod abi;
pub mod chan;
pub mod dev;
pub mod efuse;
pub mod dot11;
pub mod elm;
pub mod fw;
pub mod h2c;
pub mod io;
pub mod link;
pub mod mac;
pub mod mac_init;
pub mod pci;
pub mod phy;
pub mod pwr;
pub mod regs;
pub mod rfk;
pub mod rfk_data;
pub mod txrx;
pub mod wpa;
pub mod tables;
pub mod txpwr;
pub mod txpwr_data;

#[cfg(test)]
mod elm_golden;
#[cfg(test)]
mod rfk_golden;
#[cfg(test)]
mod rfk_golden_bt;
#[cfg(test)]
mod txpwr_golden;
#[cfg(test)]
mod tests;

/// 단계 로그. 이 블록은 늘 만든다(`diag` 기능으로 빌드) — 버릴지는 호스트가 정한다.
#[macro_export]
macro_rules! dnote {
    ($log:expr, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        #[cfg(any(feature = "diag", test))]
        {
            $crate::io::emit(format_args!($fmt $(, $arg)*), &mut $log);
        }
        #[cfg(not(any(feature = "diag", test)))]
        {
            let _ = &$log;
            $( let _ = &$arg; )*
        }
    }};
}

// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선랜 공통 계층 + QCA9377(ath10k) 드라이버 (3차 W1).
//!
//! 구성
//! - [`wpa`]: WPA2-PSK 암호 부품 (9.0.23 `uefi/wpa.c` 이식 — SHA-1·HMAC·PBKDF2·PRF·AES·키 풀기·CCM·CCMP·TKIP 수신).
//! - [`dot11`]: 802.11 관리·데이터 프레임 해석과 만들기(비콘 → 공유기 목록, 인증·결합 요청, 이더넷 ↔ 802.11 데이터 변환).
//! - [`supp`]: 접속 서술(WPA2-PSK 신청자): 4-way 악수(EAPOL-Key) 상태 기계, PTK·GTK 얻기.
//! - [`dev`]: 칩 드라이버가 구현하는 [`dev::WifiDev`] 특성(스캔·접속·해제·프레임 송수신·링크·MAC)과 이를 `net::Nic`(smoltcp 의 랜카드)로 바꿔 주는 [`dev::WifiNic`].
//!   RTL8822CE/8821CE(`rtwdet`) 등 다음 칩 드라이버도 이 특성만 구현하면 같은 창·같은 IP 스택에 붙는다.
//! - [`ath10k`]: Qualcomm Atheros QCA6174/QCA9377 (PCIe) 구동 — 9.0.23 `uefi/ath10k.c` 이식. 하드웨어는 [`ath10k::Bus`] 특성 뒤에 있어(레지스터·PCI 설정·DMA·시계)
//!   호스트에서 가짜 칩으로 시험하고, UEFI 에서는 `io-boot` 가 실제 MMIO·DMA 로 구현한다.
//! - [`iwl`]: 인텔 AX200 (8086:2723)·AX201 (CNVi xxF0)·AX210 (2725)·AX211 (51F0·7AF0·7E40 등) 구동 — 리눅스 iwlwifi 이식(22000·AX210 집안, MLD 명령). 명령·레지스터는 [`iwl_cmd`], 펌웨어 TLV 는 [`iwl_fw`].
//! - [`mt7921`]: MediaTek MT7922 (PCIe 14C3:0616·7922)·MT7921 (7961·0608)·MT7902 (7902) 구동 — 리눅스 mt76 이식, 칩 표 + `Kind` 갈래. 계산 부품은 [`mt7921_mcu`].
//!
//! `no_std`·할당 없음·`unsafe` 없음.
#![no_std]
#![forbid(unsafe_code)]

pub mod ath10k;
pub mod auto;
pub mod dev;
pub mod dot11;
pub mod iwl;
pub mod iwl_cmd;
pub mod iwl_fw;
pub mod iwl7;
pub mod iwl7_cmd;
pub mod mt7921;
pub mod mt7921_mcu;
pub mod rtw;
mod rtw_chan;
mod rtw_chan21;
mod rtw_chan2b;
pub mod rtw_io;
pub mod rtw_rfk;
pub mod supp;
pub mod wpa;

/// 단계 로그(시험판 전용). 제품판에서는 인자를 평가하지 않고 아무 일도 하지 않는다(문자열이 EFI 에 들어가지 않게).
/// 쓰는 쪽: `dnote!(log, "ATH.wake res=ok rtc={:#x}", v)`.
#[macro_export]
macro_rules! dnote {
    ($log:expr, $fmt:literal $(, $arg:expr)* $(,)?) => {{
        // 제품판: 문구(`$fmt`)는 코드에 들어가지 않는다. 인자는 값만 쓰는 척해 "안 쓴 변수" 경고를 막는다.
        {
            let _ = &$log;
            $( let _ = &$arg; )*
        }
    }};
}

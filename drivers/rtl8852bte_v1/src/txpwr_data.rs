// made in Kim.T.W. 수정일 : 2026-12-20
//! 송신 세기 상수 (단위·쪽 크기·기준값·efuse 칸 위치; 8852B·8852BT 공통 `rtw8852bx`) — 생성된 파일, 손으로 고치지 말 것 (`tools/gen_txpwr.py`). 값 표는 펌웨어 요소에서 읽는다 (`txpwr.rs`).
//! 원본: 리눅스 rtw89 `rtw8852b_table.c`(by-rate `rtw89_8852b_txpwr_byrate`, `rtw89_8852b_txpwr_lmt_2g`, `rtw89_8852b_txpwr_lmt_ru_2g`, tx_shape), `rtw8852b_common.h`(efuse 구조체),
//! Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 값은 **원본 단위 그대로(1/4 dB, "RF 단위")** 이다. 상한은 `txpwr.rs` 가 따로 씌운다.

/// 원본 단위 비트 이동: RF 단위(1/4 dB) → MAC 단위(1/2 dB)
pub const RF_TO_MAC_SHIFT: u32 = 1;
pub const MAC_UNITS_PER_DB: i32 = 2;
pub const SAR_MAC_MAX: i8 = 63;
pub const LMT_PAGE: usize = 40;
pub const LMT_RU_PAGE: usize = 24;
pub const OFF_CCK_20M: usize = 0;
pub const OFF_CCK_40M: usize = 2;
pub const OFF_OFDM: usize = 4;
pub const OFF_MCS_20M0: usize = 6;
pub const OFF_RU26: usize = 0;
pub const OFF_RU52: usize = 8;
pub const OFF_RU106: usize = 16;
pub const REF_VALUE: u32 = 0x2B27000;  // set_txpwr_ref(ref = 0, 안테나·SAR 차이 0) 가 BB 에 쓰는 값 (TSSI_CW|PWR_CW|REF)
pub const REF_ADDR: [u32; 2] = [0x5800, 0x7800];
pub const REF_OFST_OFDM: u32 = 4;
pub const REF_OFST_CCK: u32 = 8;

// ---- efuse 논리 지도 안 칸 위치 (`struct rtw8852bx_efuse`, __packed; 이 스크립트가 헤더에서 센 값)
pub const EF_CHANNEL_PLAN: usize = 0x2B8;
pub const EF_XTAL_K: usize = 0x2B9;
pub const EF_RFE_TYPE: usize = 0x2CA;
pub const EF_COUNTRY: usize = 0x2CB;
pub const EF_MAC_PCIE: usize = 0x400;
pub const EF_TX_BB_SWING_2G: usize = 0x2C6;
pub const EF_THERM: [usize; 2] = [0x2D0, 0x2D1];
pub const EF_TSSI_CCK: [usize; 2] = [0x210, 0x23A];  // 각 6칸
pub const EF_TSSI_MCS2G: [usize; 2] = [0x216, 0x240];  // 각 5칸
pub const EF_A_CCK_PWR_IDX: usize = 0x300;  // 6칸
pub const EF_A_BW40_1TX_PWR_IDX: usize = 0x306;  // 5칸
pub const EF_A_PWR_DIFF: usize = 0x30B;  // 3바이트 (낮은 4비트 먼저): ofdm_1tx·bw20_1tx / bw20_2tx·bw40_2tx / cck_2tx·ofdm_2tx
pub const EF_TSSI_CCK_N: usize = 6;
pub const EF_TSSI_MCS2G_N: usize = 5;


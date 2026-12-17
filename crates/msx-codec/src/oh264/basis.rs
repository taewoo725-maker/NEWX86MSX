// made in Kim.T.W. 수정일 : 2026-11-28
//! 공용 표·상수 — 원본 `decoder/core/inc/wels_common_basis.h` 의 `static const` 표들과 `GetMbResProperty` (설계자가 손으로 옮김, 여러 모듈이 같이 씀).
//! (`tables.rs` 는 .cpp 의 표를 기계 생성한 것, 이 파일은 헤더 쪽 표.) 원본과 같은 값이어야 하며, 틀린 곳을 찾으면 설계자에게 알릴 것.

use super::types::*;

// 잔차 블록 성질 (`iResProperty` / `iResidualProperty`, wels_common_basis.h 의 #define)
pub const I16_LUMA_DC: i32 = 1;
pub const I16_LUMA_AC: i32 = 2;
pub const LUMA_DC_AC: i32 = 3;
pub const CHROMA_DC: i32 = 4;
pub const CHROMA_AC: i32 = 5;
pub const LUMA_DC_AC_8: i32 = 6;
pub const CHROMA_DC_U: i32 = 7;
pub const CHROMA_DC_V: i32 = 8;
pub const CHROMA_AC_U: i32 = 9;
pub const CHROMA_AC_V: i32 = 10;
pub const LUMA_DC_AC_INTRA: i32 = 11;
pub const LUMA_DC_AC_INTER: i32 = 12;
pub const CHROMA_DC_U_INTER: i32 = 13;
pub const CHROMA_DC_V_INTER: i32 = 14;
pub const CHROMA_AC_U_INTER: i32 = 15;
pub const CHROMA_AC_V_INTER: i32 = 16;
pub const LUMA_DC_AC_INTRA_8: i32 = 17;
pub const LUMA_DC_AC_INTER_8: i32 = 18;

/// 원본 `GetMbResProperty(pMBproperty, pResidualProperty, bCavlc)`: (MB 성질 번호, 바뀐 잔차 성질) 을 돌려준다.
pub fn get_mb_res_property(residual_property: i32, cavlc: bool) -> (i32, i32) {
    let mut mb = 0;
    let mut rp = residual_property;
    match residual_property {
        CHROMA_AC_U => {
            mb = 1;
            rp = if cavlc { CHROMA_AC } else { CHROMA_AC_U };
        }
        CHROMA_AC_V => {
            mb = 2;
            rp = if cavlc { CHROMA_AC } else { CHROMA_AC_V };
        }
        LUMA_DC_AC_INTRA => {
            mb = 0;
            rp = LUMA_DC_AC;
        }
        CHROMA_DC_U => {
            mb = 1;
            rp = if cavlc { CHROMA_DC } else { CHROMA_DC_U };
        }
        CHROMA_DC_V => {
            mb = 2;
            rp = if cavlc { CHROMA_DC } else { CHROMA_DC_V };
        }
        I16_LUMA_AC | I16_LUMA_DC => mb = 0,
        LUMA_DC_AC_INTER => {
            mb = 3;
            rp = LUMA_DC_AC;
        }
        CHROMA_DC_U_INTER => {
            mb = 4;
            rp = if cavlc { CHROMA_DC } else { CHROMA_DC_U };
        }
        CHROMA_DC_V_INTER => {
            mb = 5;
            rp = if cavlc { CHROMA_DC } else { CHROMA_DC_V };
        }
        CHROMA_AC_U_INTER => {
            mb = 4;
            rp = if cavlc { CHROMA_AC } else { CHROMA_AC_U };
        }
        CHROMA_AC_V_INTER => {
            mb = 5;
            rp = if cavlc { CHROMA_AC } else { CHROMA_AC_V };
        }
        LUMA_DC_AC_INTRA_8 => {
            mb = 6;
            rp = LUMA_DC_AC_8;
        }
        LUMA_DC_AC_INTER_8 => {
            mb = 7;
            rp = LUMA_DC_AC_8;
        }
        _ => {}
    }
    (mb, rp)
}

/// `g_kuiZigzagScan` (4x4 지그재그)
pub const ZIGZAG_SCAN: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// `g_kuiZigzagScan8x8`
pub const ZIGZAG_SCAN8X8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38,
    31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// `g_kuiIdx2CtxSignificantCoeffFlag8x8` (표 9-43)
pub const IDX2CTX_SIGNIFICANT_COEFF_FLAG8X8: [u8; 64] = [
    0, 1, 2, 3, 4, 5, 5, 4, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4, 4, 4, 3, 3, 6, 7, 7, 7, 8, 9, 10, 9, 8, 7, 7, 6, 11, 12, 13, 11, 6, 7, 8, 9, 14, 10, 9, 8, 6, 11, 12, 13, 11, 6, 9, 14, 10, 9, 11, 12, 13, 11, 14, 10,
    12, 14,
];

/// `g_kuiIdx2CtxLastSignificantCoeffFlag8x8`
pub const IDX2CTX_LAST_SIGNIFICANT_COEFF_FLAG8X8: [u8; 64] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8,
];

/// `SI16PredInfo` / `SI4PredInfo` (예측 모드 + 필요한 이웃 사용 가능 여부)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PredInfo {
    pub pred_mode: i8,
    pub left_avail: i8,
    pub top_avail: i8,
    pub left_top_avail: i8,
}
const fn pi(m: i8, l: i8, t: i8, lt: i8) -> PredInfo {
    PredInfo { pred_mode: m, left_avail: l, top_avail: t, left_top_avail: lt }
}
/// `g_ksI16PredInfo[4]`
pub const I16_PRED_INFO: [PredInfo; 4] = [pi(I16_PRED_V, 0, 1, 0), pi(I16_PRED_H, 1, 0, 0), pi(0, 0, 0, 0), pi(I16_PRED_P, 1, 1, 1)];
/// `g_ksChromaPredInfo[4]`
pub const CHROMA_PRED_INFO: [PredInfo; 4] = [pi(0, 0, 0, 0), pi(C_PRED_H, 1, 0, 0), pi(C_PRED_V, 0, 1, 0), pi(C_PRED_P, 1, 1, 1)];
/// `g_ksI4PredInfo[9]`
pub const I4_PRED_INFO: [PredInfo; 9] = [
    pi(I4_PRED_V, 0, 1, 0),
    pi(I4_PRED_H, 1, 0, 0),
    pi(0, 0, 0, 0),
    pi(I4_PRED_DDL, 0, 1, 0),
    pi(I4_PRED_DDR, 1, 1, 1),
    pi(I4_PRED_VR, 1, 1, 1),
    pi(I4_PRED_HD, 1, 1, 1),
    pi(I4_PRED_VL, 0, 1, 0),
    pi(I4_PRED_HU, 1, 0, 0),
];

/// `g_kuiI16CbpTable[6]`
pub const I16_CBP_TABLE: [u8; 6] = [0, 16, 32, 15, 31, 47];

/// `SPartMbInfo`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartMbInfo {
    pub typ: u32,
    /// 분할 수 (16x16, 16x8, 8x16, 8x8 은 8x8 블록 기준, 8x4·4x8·4x4 는 4x4 블록 기준)
    pub part_count: i8,
    /// 4x4 블록 단위 폭
    pub part_width: i8,
}
const fn pm(t: u32, c: i8, w: i8) -> PartMbInfo {
    PartMbInfo { typ: t, part_count: c, part_width: w }
}
const P0L0: u32 = MB_TYPE_P0L0;
const P0L1: u32 = MB_TYPE_P0L1;
const P1L0: u32 = MB_TYPE_P1L0;
const P1L1: u32 = MB_TYPE_P1L1;

/// `g_ksInterPMbTypeInfo[5]`
pub const INTER_P_MB_TYPE_INFO: [PartMbInfo; 5] = [
    pm(MB_TYPE_16X16, 1, 4),
    pm(MB_TYPE_16X8, 2, 4),
    pm(MB_TYPE_8X16, 2, 2),
    pm(MB_TYPE_8X8, 4, 4),
    pm(MB_TYPE_8X8_REF0, 4, 4), // ref0: 참조 번호가 비트열에 없고 0
];

/// `g_ksInterBMbTypeInfo[23]`
pub const INTER_B_MB_TYPE_INFO: [PartMbInfo; 23] = [
    pm(MB_TYPE_DIRECT, 1, 4),                                                     // B_Direct_16x16
    pm(MB_TYPE_16X16 | P0L0, 1, 4),                                               // B_L0_16x16
    pm(MB_TYPE_16X16 | P0L1, 1, 4),                                               // B_L1_16x16
    pm(MB_TYPE_16X16 | P0L0 | P0L1, 1, 4),                                        // B_Bi_16x16
    pm(MB_TYPE_16X8 | P0L0 | P1L0, 2, 4),                                         // B_L0_L0_16x8
    pm(MB_TYPE_8X16 | P0L0 | P1L0, 2, 2),                                         // B_L0_L0_8x16
    pm(MB_TYPE_16X8 | P0L1 | P1L1, 2, 4),                                         // B_L1_L1_16x8
    pm(MB_TYPE_8X16 | P0L1 | P1L1, 2, 2),                                         // B_L1_L1_8x16
    pm(MB_TYPE_16X8 | P0L0 | P1L1, 2, 4),                                         // B_L0_L1_16x8
    pm(MB_TYPE_8X16 | P0L0 | P1L1, 2, 2),                                         // B_L0_L1_8x16
    pm(MB_TYPE_16X8 | P0L1 | P1L0, 2, 4),                                         // B_L1_L0_16x8
    pm(MB_TYPE_8X16 | P0L1 | P1L0, 2, 2),                                         // B_L1_L0_8x16
    pm(MB_TYPE_16X8 | P0L0 | P1L0 | P1L1, 2, 4),                                  // B_L0_Bi_16x8
    pm(MB_TYPE_8X16 | P0L0 | P1L0 | P1L1, 2, 2),                                  // B_L0_Bi_8x16
    pm(MB_TYPE_16X8 | P0L1 | P1L0 | P1L1, 2, 4),                                  // B_L1_Bi_16x8
    pm(MB_TYPE_8X16 | P0L1 | P1L0 | P1L1, 2, 2),                                  // B_L1_Bi_8x16
    pm(MB_TYPE_16X8 | P0L0 | P0L1 | P1L0, 2, 4),                                  // B_Bi_L0_16x8
    pm(MB_TYPE_8X16 | P0L0 | P0L1 | P1L0, 2, 2),                                  // B_Bi_L0_8x16
    pm(MB_TYPE_16X8 | P0L0 | P0L1 | P1L1, 2, 4),                                  // B_Bi_L1_16x8
    pm(MB_TYPE_8X16 | P0L0 | P0L1 | P1L1, 2, 2),                                  // B_Bi_L1_8x16
    pm(MB_TYPE_16X8 | P0L0 | P0L1 | P1L0 | P1L1, 2, 4),                           // B_Bi_Bi_16x8
    pm(MB_TYPE_8X16 | P0L0 | P0L1 | P1L0 | P1L1, 2, 2),                           // B_Bi_Bi_8x16
    pm(MB_TYPE_8X8 | P0L0 | P0L1 | P1L0 | P1L1, 4, 4),                            // B_8x8
];

/// `g_ksInterPSubMbTypeInfo[4]`
pub const INTER_P_SUB_MB_TYPE_INFO: [PartMbInfo; 4] = [pm(SUB_MB_TYPE_8X8, 1, 2), pm(SUB_MB_TYPE_8X4, 2, 2), pm(SUB_MB_TYPE_4X8, 2, 1), pm(SUB_MB_TYPE_4X4, 4, 1)];

/// `g_ksInterBSubMbTypeInfo[13]`
pub const INTER_B_SUB_MB_TYPE_INFO: [PartMbInfo; 13] = [
    pm(MB_TYPE_DIRECT, 1, 2),                        // B_Direct_8x8
    pm(SUB_MB_TYPE_8X8 | P0L0, 1, 2),                // B_L0_8x8
    pm(SUB_MB_TYPE_8X8 | P0L1, 1, 2),                // B_L1_8x8
    pm(SUB_MB_TYPE_8X8 | P0L0 | P0L1, 1, 2),         // B_Bi_8x8
    pm(SUB_MB_TYPE_8X4 | P0L0, 2, 2),                // B_L0_8x4
    pm(SUB_MB_TYPE_4X8 | P0L0, 2, 1),                // B_L0_4x8
    pm(SUB_MB_TYPE_8X4 | P0L1, 2, 2),                // B_L1_8x4
    pm(SUB_MB_TYPE_4X8 | P0L1, 2, 1),                // B_L1_4x8
    pm(SUB_MB_TYPE_8X4 | P0L0 | P0L1, 2, 2),         // B_Bi_8x4
    pm(SUB_MB_TYPE_4X8 | P0L0 | P0L1, 2, 1),         // B_Bi_4x8
    pm(SUB_MB_TYPE_4X4 | P0L0, 4, 1),                // B_L0_4x4
    pm(SUB_MB_TYPE_4X4 | P0L1, 4, 1),                // B_L1_4x4
    pm(SUB_MB_TYPE_4X4 | P0L0 | P0L1, 4, 1),         // B_Bi_4x4
];

/// `g_ksVuiSampleAspectRatio[17]` (표 E-1): (폭, 높이)
pub const VUI_SAMPLE_ASPECT_RATIO: [(u32, u32); 17] =
    [(0, 0), (1, 1), (12, 11), (10, 11), (16, 11), (40, 33), (24, 11), (20, 11), (32, 11), (80, 33), (18, 11), (15, 11), (64, 33), (160, 99), (4, 3), (3, 2), (2, 1)];


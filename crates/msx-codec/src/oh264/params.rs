// made in Kim.T.W. 수정일 : 2026-12-07
//! 파라미터 세트·NAL 머리·슬라이스 머리 구문 — **담당: params 에이전트**.
//!
//! 원본: `decoder/core/src/au_parser.cpp` (1803줄) 중 NAL·SPS·PPS·SEI·VUI·스케일링 리스트 (FMO 목록 `ResetFmoList` 는 제외, SVC 는 오류 경로 재현에 필요한 만큼만),
//! `decoder_core.cpp` 의 슬라이스 머리 구문 (`ParseSliceHeaderSyntaxs` 897~1410, `ParsePredWeightedTable` 320, `ParseRefPicListReordering` 447, `ParseDecRefPicMarking` 501),
//! `decode_slice.cpp` 의 `WelsCalcDeqCoeffScalingList` (1486). 접근 단위 판정 `CheckAccessUnitBoundary` (au_parser.cpp:509) 와 `CheckAccessUnitBoundaryExt` (451) 도 여기.
//!
//! 이 모듈이 부르는 것: `bits::BitReader` 만 (다른 모듈에 의존 없음 — 단독 시험 가능, 아래 `tests` + `tools/oh_ref/unit_params_ref.cpp`).
//! 이 모듈을 부르는 것: `dcore::decode_bs`.
//!
//! ## 원본 포인터의 번역 (dcore 담당이 알아야 할 약속)
//! - 원본 `pCtx->pSps/pPps` (활성 파라미터 세트 **포인터**) = `Dec::sps/pps` (사본). "NULL 이 아님" 은 `sps.total_mb_count != 0`, `pps.num_slice_groups != 0` 으로 판정한다
//!   (정상으로 해석된 SPS/PPS 는 늘 그렇다). 비교(`memcmp`)는 사본이 아니라 보관 영역(`spss[id]`, `ppss[id]`)의 현재 내용으로 한다 (원본은 포인터가 보관 영역을 가리키므로).
//! - 원본 `pActiveLayerSps[0]` = `sps_ctx.active_sps`. 포인터 비교는 SPS 번호 비교. AVC 는 계층 0 뿐이므로 `dependency_id != 0` 인 NAL 은 "활성 SPS 없음" 으로 취급.
//! - 원본 SPS/PPS 임시 칸 `sSpsBuffer[MAX_SPS_COUNT]`/`sPpsBuffer[MAX_PPS_COUNT]` = `spss[32]`/`ppss[256]` (덮어쓰기 대기, `sps_ctx.overwrite_flags` 의 비트).
//! - 슬라이스 머리의 `pSps/pPps` 포인터는 `sps_id/pps_id` 로 (보관 영역 번호와 같음).
//! - `NalUnit.raw_off/raw_len` = NAL **머리 바이트 다음**부터의 본문 (에뮬레이션 방지 바이트 제거 뒤, 끝 0 바이트 제거 뒤) 의 `raw` 안 위치·길이,
//!   `NalUnit.bits` = 원본 `iBits` (`raw_len*8 - 끝 비트`), `NalUnit.bit_pos` = 슬라이스 머리를 읽은 뒤 비트 위치 (`BitReader::set_pos` 로 이어 읽음). 비트 읽개는
//!   `BitReader::new(&raw[raw_off .. raw_off + (bits+7)/8], bits)` 로 만든다.
//! - `Dec::dequant` 배치: 4x4 = `[(i*52 + q)*16 + x]` (i 0..6, q 0..52), 8x8 = `4992 + (i*52 + q)*64 + y` (원본 `pDequant_coeff_buffer4x4/8x8` 를 이어 붙임).
//!
//! 규칙: 원본의 `WelsLog` 는 버린다. 오류 번호는 원본과 같은 값을 `Err` 로. SPS 가 FMO·MBAFF·필드(`frame_mbs_only_flag = 0`) 를 쓰면 원본처럼 `ERR_INFO_UNSUPPORTED_MBAFF` 로 거절한다.
//! 원본에서 `uint32_t` → 좁은 형 대입(`uiSliceType = uiCode` 등)·부호 있는 비교·`return false`(= 0 = 성공) 같은 버릇도 그대로 옮겼다.
#![allow(clippy::too_many_arguments)]

use super::basis::{VUI_SAMPLE_ASPECT_RATIO, ZIGZAG_SCAN, ZIGZAG_SCAN8X8};
use super::bits::BitReader;
use super::errors::*;
use super::tables::{DEQUANT_COEFF, DEQUANT_SCALING4X4_DEFAULT, DEQUANT_SCALING8X8_DEFAULT, LEVEL_LIMITS, MATRIX_V};
use super::types::*;

/// `OVERWRITE_PPS` / `OVERWRITE_SPS` / `OVERWRITE_SUBSETSPS` (decoder_context.h:228) — `sps_ctx.overwrite_flags` 의 비트
pub const OVERWRITE_NONE: i32 = 0;
pub const OVERWRITE_PPS: i32 = 1;
pub const OVERWRITE_SPS: i32 = 1 << 1;
pub const OVERWRITE_SUBSETSPS: i32 = 1 << 2;
/// `MAX_MB_SIZE` (dec_golomb.h:345, 레벨 5.2 의 MaxFS)
const MAX_MB_SIZE: u32 = 36864;
/// `EXTENDED_SAR`
const EXTENDED_SAR: u32 = 255;

/// params 전용 상태
#[derive(Clone, Copy, Default)]
pub struct ParamState {
    /// `iDequantCoeffPpsid` (역양자화 표를 만든 PPS 번호; 원본 초기값 0 이고 `dequant_coeff_4x4_init` 이 거짓이라 처음엔 늘 만든다)
    pub dequant_coeff_pps_id: i32,
    /// `bDequantCoeff4x4Init`
    pub dequant_coeff_4x4_init: bool,
    /// `bUseScalingList`
    pub use_scaling_list: bool,
    /// `sSpsPpsCtx.sPrefixNal.sNalHeaderExt.sNalUnitHeader.eNalUnitType == NAL_UNIT_PREFIX` (접두 NAL 을 한 번이라도 받았는가; 원본은 한번 켜지면 안 꺼짐)
    pub prefix_valid: bool,
    /// `bPrefixNalCorrectFlag`
    pub prefix_correct: bool,
    /// 마지막 접두 NAL 의 확장 머리 (`sPrefixNal.sNalHeaderExt`)
    pub prefix_ext: NalUnitHeaderExt,
    /// `bSubspsExistAheadFlag`
    pub subsps_exist_ahead: bool,
    /// `bSubspsAvailFlags` (비트 i = 서브셋 SPS i 가 해석됨). 내용은 보관하지 않는다 (확장 슬라이스는 지원 안 함).
    pub subsps_avail: u32,
    /// 서브셋 SPS i 의 내용 지문 (`subsps_avail` 비트가 선 것만 의미): 원본은 `memcmp(SSubsetSps)` 로 같은 번호의 SPS 가 덮어쓰이는지 가린다
    pub subsps_hash: [u32; MAX_SPS_COUNT],
    /// 덮어쓰기 대기 중인 서브셋 SPS (`sSubsetSpsBuffer[MAX_SPS_COUNT]`): 번호와 지문. `overwrite_flags & OVERWRITE_SUBSETSPS` 일 때 유효
    pub subsps_temp_id: usize,
    pub subsps_temp_hash: u32,
    /// 진단: 마지막으로 실패한 슬라이스 머리 해석의 오류 번호 (원본 `ParseNalHeader` 는 이를 삼키고 `NULL` 만 돌려줌; 시험이 원본과 비교)
    pub last_slice_err: i32,
}

/// `ParseNalHeader` 가 돌려주는 NAL 본문 위치 (원본은 포인터 `pNalPayload` 와 `iConsumedBytes`)
#[derive(Clone, Copy, Debug)]
pub struct NalPayload {
    /// `Dec::raw` 안 본문 시작 (NAL 머리 다음 바이트; 확장 머리면 그 3바이트 다음)
    pub off: usize,
    /// 본문 바이트 수 (머리·끝 0 바이트 제외 = 원본 `iDstIdx - iConsumedBytes`, 음수면 0)
    pub len: usize,
    /// `*pConsumedBytes` (끝 0 바이트 수 + 머리 1 (+ 확장 3))
    pub consumed_bytes: usize,
}

/// 원본 `DetectStartCodePrefix` (au_parser.cpp:66): `00 00 01` 을 찾아 그 **다음** 위치(원본은 `*pOffset` = 시작 코드 끝까지의 길이)를 돌려줌.
/// 반환 `Some(offset)` = `buf[offset..]` 가 NAL 머리부터인 자리. 못 찾으면 `None`.
pub fn detect_start_code_prefix(buf: &[u8]) -> Option<usize> {
    let mut pos = 0usize;
    let mut size = buf.len() as i64;
    loop {
        let mut idx: i64 = 0;
        while idx < size && buf.get(pos).copied().unwrap_or(1) == 0 {
            pos += 1;
            idx += 1;
        }
        if idx >= size {
            return None;
        }
        idx += 1;
        pos += 1;
        if idx >= 3 && buf.get(pos - 1).copied() == Some(1) {
            return Some(pos);
        }
        size -= idx;
    }
}

/// 원본 `GetLevelLimits` (au_parser.cpp:807): `tables::LEVEL_LIMITS` 안 번호
pub fn get_level_limits(level_idx: i32, constraint3: bool) -> Option<u8> {
    Some(match level_idx {
        9 => 1,
        10 => 0,
        11 => {
            if constraint3 {
                1
            } else {
                2
            }
        }
        12 => 3,
        13 => 4,
        20 => 5,
        21 => 6,
        22 => 7,
        30 => 8,
        31 => 9,
        32 => 10,
        40 => 11,
        41 => 12,
        42 => 13,
        50 => 14,
        51 => 15,
        52 => 16,
        _ => return None,
    })
}

/// 원본 `BsGetTrailingBits` (dec_golomb.h:228): 마지막 바이트의 끝 0 비트 수 + ... (1 이 나올 때까지 센 0 의 수, 9 번 안에 없으면 0)
fn trailing_bits(b: u8) -> i64 {
    let mut v = u32::from(b);
    let mut n = 0i64;
    loop {
        if v & 1 != 0 {
            return n;
        }
        v >>= 1;
        n += 1;
        if n >= 9 {
            return 0;
        }
    }
}

/// 원본 `DecInitBits` 의 실패 조건: 비트 수가 0 이하 (= 바이트 수 0) 면 `ERR_INFO_INVALID_ACCESS`
fn dec_init_bits(buf: &[u8], bit_size: i64) -> R<BitReader<'_>> {
    if bit_size <= 0 {
        return Err(ERR_INFO_INVALID_ACCESS);
    }
    let nbytes = ((bit_size + 7) >> 3) as usize;
    let b = buf.get(..nbytes).unwrap_or(buf);
    Ok(BitReader::new(b, bit_size as usize))
}

/// `WELS_CHECK_SE_UPPER_ERROR` 류: 오류 번호 만들기
fn err_ps(info: i32) -> i32 {
    generate_error_no(ERR_LEVEL_PARAM_SETS, info)
}
fn err_sh(info: i32) -> i32 {
    generate_error_no(ERR_LEVEL_SLICE_HEADER, info)
}

// ---------------------------------------------------------------------------------------------------------------------
// 슬라이스 머리의 부분 구문 (자유 함수)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `ParsePredWeightedTable` (decoder_core.cpp:320) — 본체. `chroma_array_type` = `pSh->pSps->uiChromaArrayType`
fn parse_pred_weighted_table_impl(br: &mut BitReader<'_>, sh: &mut SliceHeader, chroma_array_type: u8) -> R<()> {
    let code = br.get_ue()?;
    if code > 7 {
        return Err(err_sh(ERR_INFO_INVALID_LUMA_LOG2_WEIGHT_DENOM));
    }
    sh.pred_weight_table.luma_log2_weight_denom = code;
    if chroma_array_type != 0 {
        let code = br.get_ue()?;
        if code > 7 {
            return Err(err_sh(ERR_INFO_INVALID_CHROMA_LOG2_WEIGHT_DENOM));
        }
        sh.pred_weight_table.chroma_log2_weight_denom = code;
    }
    if (sh.pred_weight_table.luma_log2_weight_denom | sh.pred_weight_table.chroma_log2_weight_denom) > 7 {
        return Ok(());
    }
    let mut list = 0usize;
    loop {
        let count = sh.ref_count[list].clamp(0, MAX_REF_PIC_COUNT as i32) as usize;
        for i in 0..count {
            // luma
            if br.get_one_bit()? != 0 {
                let c = br.get_se()?;
                if !(-128..=127).contains(&c) {
                    return Err(err_sh(ERR_INFO_INVALID_LUMA_WEIGHT));
                }
                sh.pred_weight_table.pred_list[list].luma_weight[i] = c;
                let c = br.get_se()?;
                if !(-128..=127).contains(&c) {
                    return Err(err_sh(ERR_INFO_INVALID_LUMA_OFFSET));
                }
                sh.pred_weight_table.pred_list[list].luma_offset[i] = c;
            } else {
                sh.pred_weight_table.pred_list[list].luma_weight[i] = 1 << sh.pred_weight_table.luma_log2_weight_denom;
                sh.pred_weight_table.pred_list[list].luma_offset[i] = 0;
            }
            // chroma
            if chroma_array_type == 0 {
                continue;
            }
            if br.get_one_bit()? != 0 {
                for j in 0..2 {
                    let c = br.get_se()?;
                    if !(-128..=127).contains(&c) {
                        return Err(err_sh(ERR_INFO_INVALID_CHROMA_WEIGHT));
                    }
                    sh.pred_weight_table.pred_list[list].chroma_weight[i][j] = c;
                    let c = br.get_se()?;
                    if !(-128..=127).contains(&c) {
                        return Err(err_sh(ERR_INFO_INVALID_CHROMA_OFFSET));
                    }
                    sh.pred_weight_table.pred_list[list].chroma_offset[i][j] = c;
                }
            } else {
                for j in 0..2 {
                    sh.pred_weight_table.pred_list[list].chroma_weight[i][j] = 1 << sh.pred_weight_table.chroma_log2_weight_denom;
                    sh.pred_weight_table.pred_list[list].chroma_offset[i][j] = 0;
                }
            }
        }
        list += 1;
        if sh.slice_type != B_SLICE {
            break;
        }
        if list >= LIST_A {
            break;
        }
    }
    Ok(())
}

/// 원본 `ParseRefPicListReordering` (decoder_core.cpp:447). 원본은 `pSh->pSps->uiLog2MaxFrameNum` 을 쓰므로 `log2_max_frame_num` 을 따로 받는다 (설계 서명에 인자 추가).
pub fn parse_ref_pic_list_reordering(br: &mut BitReader<'_>, sh: &mut SliceHeader, log2_max_frame_num: u32) -> R<()> {
    let st = sh.slice_type;
    if st == I_SLICE || st == SI_SLICE {
        return Ok(());
    }
    let mut list = 0usize;
    loop {
        let flag = br.get_one_bit()? != 0;
        sh.ref_pic_list_reordering.ref_pic_list_reordering_flag[list] = flag;
        if flag {
            let mut idx = 0usize;
            loop {
                let idc = br.get_ue()?;
                if (idx >= MAX_REF_PIC_COUNT && idc != 3) || idc > 3 {
                    return Err(err_sh(ERR_INFO_INVALID_REF_REORDERING));
                }
                sh.ref_pic_list_reordering.reordering[list][idx].reordering_of_pic_nums_idc = idc as u16;
                if idc == 3 {
                    break;
                }
                if idx as i32 >= sh.ref_count[list] || idx >= MAX_REF_PIC_COUNT {
                    return Err(err_sh(ERR_INFO_INVALID_REF_REORDERING));
                }
                if idc == 0 || idc == 1 {
                    let v = br.get_ue()?;
                    if v > (1u32 << log2_max_frame_num) {
                        return Err(err_sh(ERR_INFO_INVALID_REF_REORDERING));
                    }
                    sh.ref_pic_list_reordering.reordering[list][idx].abs_diff_pic_num_minus1 = v;
                } else if idc == 2 {
                    let v = br.get_ue()?;
                    sh.ref_pic_list_reordering.reordering[list][idx].long_term_pic_num = v as u16;
                }
                idx += 1;
            }
        }
        if st != B_SLICE {
            break;
        }
        list += 1;
        if list >= LIST_A {
            break;
        }
    }
    Ok(())
}

/// 원본 `ParseDecRefPicMarking` (decoder_core.cpp:501) — 본체. `mmco5` 는 MMCO_RESET 을 읽는 순간 참으로 (원본은 그 자리에서 `pLastDecPicInfo` 와 `pCtx->pSliceHeader` 의 POC 를 지움 —
/// 뒤에서 오류가 나도 이미 일어난 일이므로 호출 쪽이 이 값을 보고 처리한다).
fn parse_dec_ref_pic_marking_impl(br: &mut BitReader<'_>, sh: &mut SliceHeader, log2_max_frame_num: u32, num_ref_frames: i32, idr_flag: bool, mmco5: &mut bool) -> R<()> {
    if idr_flag {
        sh.ref_marking.no_output_of_prior_pics_flag = br.get_one_bit()? != 0;
        sh.ref_marking.long_term_ref_flag = br.get_one_bit()? != 0;
    } else {
        sh.ref_marking.adaptive_ref_pic_marking_mode_flag = br.get_one_bit()? != 0;
        if sh.ref_marking.adaptive_ref_pic_marking_mode_flag {
            let mut idx = 0usize;
            let (mut allow_mmco5, mut mmco4_exist, mut mmco5_exist, mut mmco6_exist) = (true, false, false, false);
            loop {
                let mmco = br.get_ue()?;
                sh.ref_marking.mmco.0[idx].mmco_type = mmco;
                if mmco == MMCO_END {
                    break;
                }
                if mmco == MMCO_SHORT2UNUSED || mmco == MMCO_SHORT2LONG {
                    allow_mmco5 = false;
                    let v = br.get_ue()?;
                    let diff = 1u32.wrapping_add(v) as i32;
                    sh.ref_marking.mmco.0[idx].diff_of_pic_num = diff;
                    sh.ref_marking.mmco.0[idx].short_frame_num = sh.frame_num.wrapping_sub(diff) & ((1i32 << log2_max_frame_num) - 1);
                } else if mmco == MMCO_LONG2UNUSED {
                    allow_mmco5 = false;
                    sh.ref_marking.mmco.0[idx].long_term_pic_num = br.get_ue()?;
                }
                if mmco == MMCO_SHORT2LONG || mmco == MMCO_LONG {
                    if mmco == MMCO_LONG {
                        if mmco6_exist {
                            return Err(-1);
                        }
                        mmco6_exist = true;
                    }
                    sh.ref_marking.mmco.0[idx].long_term_frame_idx = br.get_ue()? as i32;
                } else if mmco == MMCO_SET_MAX_LONG {
                    if mmco4_exist {
                        return Err(-1);
                    }
                    mmco4_exist = true;
                    let v = br.get_ue()?;
                    let max_idx = v.wrapping_sub(1) as i32;
                    if max_idx > num_ref_frames {
                        return Err(err_sh(ERR_INFO_INVALID_REF_MARKING));
                    }
                    sh.ref_marking.mmco.0[idx].max_long_term_frame_idx = max_idx;
                } else if mmco == MMCO_RESET {
                    if !allow_mmco5 || mmco5_exist {
                        return Err(-1);
                    }
                    mmco5_exist = true;
                    *mmco5 = true;
                    sh.pic_order_cnt_lsb = 0;
                }
                idx += 1;
                if idx >= MAX_MMCO_COUNT {
                    break;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// VUI / 스케일링 리스트 / SPS / PPS 본체 (문맥이 필요 없는 부분)
// ---------------------------------------------------------------------------------------------------------------------

/// HRD 구문 (`nal_hrd_parameters`/`vcl_hrd_parameters`): 원본은 값을 안 쓰고 **반환값 확인도 안 한다**. 특히 `cpb_cnt_minus1` 에 `BsGetUe` 의 **반환 코드**(성공이면 0)를
/// 넣는 버릇이 있어 항목 수가 늘 1 개다 (오류가 나면 그 오류 번호 만큼 더 읽음).
fn skip_hrd(br: &mut BitReader<'_>) {
    let cpb_cnt_minus1: i32 = match br.get_ue() {
        Ok(_) => 0,
        Err(e) => e,
    };
    let _ = br.get_bits(4);
    let _ = br.get_bits(4);
    let mut i = 0;
    while i <= cpb_cnt_minus1 {
        let _ = br.get_ue();
        let _ = br.get_ue();
        let _ = br.get_one_bit();
        i += 1;
    }
    let _ = br.get_bits(5);
    let _ = br.get_bits(5);
    let _ = br.get_bits(5);
    let _ = br.get_bits(5);
}

/// 원본 `ParseVui` (au_parser.cpp:1507~1660)
fn parse_vui_fields(br: &mut BitReader<'_>, vui: &mut Vui) -> R<()> {
    vui.aspect_ratio_info_present_flag = br.get_one_bit()? != 0;
    if vui.aspect_ratio_info_present_flag {
        vui.aspect_ratio_idc = br.get_bits(8)?;
        if vui.aspect_ratio_idc < 17 {
            let (w, h) = VUI_SAMPLE_ASPECT_RATIO[vui.aspect_ratio_idc as usize];
            vui.sar_width = w;
            vui.sar_height = h;
        } else if vui.aspect_ratio_idc == EXTENDED_SAR {
            vui.sar_width = br.get_bits(16)?;
            vui.sar_height = br.get_bits(16)?;
        }
    }
    vui.overscan_info_present_flag = br.get_one_bit()? != 0;
    if vui.overscan_info_present_flag {
        vui.overscan_appropriate_flag = br.get_one_bit()? != 0;
    }
    vui.video_signal_type_present_flag = br.get_one_bit()? != 0;
    if vui.video_signal_type_present_flag {
        vui.video_format = br.get_bits(3)? as u8;
        vui.video_full_range_flag = br.get_one_bit()? != 0;
        vui.colour_descrip_present_flag = br.get_one_bit()? != 0;
        if vui.colour_descrip_present_flag {
            vui.colour_primaries = br.get_bits(8)? as u8;
            vui.transfer_characteristics = br.get_bits(8)? as u8;
            vui.matrix_coeffs = br.get_bits(8)? as u8;
        }
    }
    vui.chroma_loc_info_present_flag = br.get_one_bit()? != 0;
    if vui.chroma_loc_info_present_flag {
        vui.chroma_sample_loc_type_top_field = br.get_ue()?;
        vui.chroma_sample_loc_type_bottom_field = br.get_ue()?;
    }
    vui.timing_info_present_flag = br.get_one_bit()? != 0;
    if vui.timing_info_present_flag {
        let hi = br.get_bits(16)?;
        let lo = br.get_bits(16)?;
        vui.num_units_in_tick = (hi << 16) | lo;
        let hi = br.get_bits(16)?;
        let lo = br.get_bits(16)?;
        vui.time_scale = (hi << 16) | lo;
        vui.fixed_frame_rate_flag = br.get_one_bit()? != 0;
    }
    vui.nal_hrd_param_present_flag = br.get_one_bit()? != 0;
    if vui.nal_hrd_param_present_flag {
        skip_hrd(br);
    }
    vui.vcl_hrd_param_present_flag = br.get_one_bit()? != 0;
    if vui.vcl_hrd_param_present_flag {
        skip_hrd(br);
    }
    if vui.nal_hrd_param_present_flag | vui.vcl_hrd_param_present_flag {
        let _ = br.get_one_bit(); // low_delay_hrd_flag
    }
    vui.pic_struct_present_flag = br.get_one_bit()? != 0;
    vui.bitstream_restriction_flag = br.get_one_bit()? != 0;
    if vui.bitstream_restriction_flag {
        vui.motion_vectors_over_pic_boundaries_flag = br.get_one_bit()? != 0;
        vui.max_bytes_per_pic_denom = br.get_ue()?;
        vui.max_bits_per_mb_denom = br.get_ue()?;
        vui.log2_max_mv_length_horizontal = br.get_ue()?;
        vui.log2_max_mv_length_vertical = br.get_ue()?;
        vui.max_num_reorder_frames = br.get_ue()?;
        vui.max_dec_frame_buffering = br.get_ue()?;
    }
    Ok(())
}

/// 원본 `SetScalingListValue` (au_parser.cpp:1692). `list` 길이 = 16 또는 64
fn set_scaling_list_value(list: &mut [u8], use_default: &mut bool, br: &mut BitReader<'_>) -> R<()> {
    let num = list.len();
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for j in 0..num {
        if next_scale != 0 {
            let c = br.get_se()?;
            if !(-128..=127).contains(&c) {
                return Err(ERR_SCALING_LIST_DELTA_SCALE);
            }
            next_scale = (last_scale + c + 256) % 256;
            *use_default = j == 0 && next_scale == 0;
            if *use_default {
                break;
            }
        }
        let idx = if num == 16 { usize::from(ZIGZAG_SCAN[j]) } else { usize::from(ZIGZAG_SCAN8X8[j]) };
        list[idx] = if next_scale == 0 { last_scale as u8 } else { next_scale as u8 };
        last_scale = i32::from(list[idx]);
    }
    Ok(())
}

/// 원본 `ParseScalingList` (au_parser.cpp:1719) 본체. SPS 용(`pps_mode = false`)이면 `base` 는 `None`, PPS 용이면 `base` = 그 PPS 가 가리키는 SPS 의 (4x4, 8x8) 리스트
/// (SPS 가 `seq_scaling_matrix_present_flag` 일 때만 `Some`, 원본 `bInit`).
fn scaling_list_core(
    br: &mut BitReader<'_>,
    chroma_format_idc: u8,
    pps_mode: bool,
    trans8x8: bool,
    base: Option<ScalingBase<'_>>,
    present: &mut [bool; 12],
    l4: &mut [[u8; 16]; 6],
    l8: &mut [[u8; 64]; 6],
) -> R<()> {
    let num: usize = if !pps_mode {
        if chroma_format_idc != 3 {
            8
        } else {
            12
        }
    } else {
        6 + usize::from(trans8x8) * if chroma_format_idc != 3 { 2 } else { 6 }
    };
    let mut def4_flag = false;
    let mut def8_flag = false;
    // defaultScaling[0..4]
    let d0: [u8; 16] = match base {
        Some((b4, _)) => b4[0],
        None => DEQUANT_SCALING4X4_DEFAULT[0],
    };
    let d1: [u8; 16] = match base {
        Some((b4, _)) => b4[3],
        None => DEQUANT_SCALING4X4_DEFAULT[1],
    };
    let d2: [u8; 64] = match base {
        Some((_, b8)) => b8[0],
        None => DEQUANT_SCALING8X8_DEFAULT[0],
    };
    let d3: [u8; 64] = match base {
        Some((_, b8)) => b8[1],
        None => DEQUANT_SCALING8X8_DEFAULT[1],
    };
    for i in 0..num {
        let flag = br.get_one_bit()? != 0;
        present[i] = flag;
        if flag {
            if i < 6 {
                set_scaling_list_value(&mut l4[i], &mut def4_flag, br)?;
                if def4_flag {
                    def4_flag = false;
                    l4[i] = DEQUANT_SCALING4X4_DEFAULT[i / 3];
                }
            } else {
                set_scaling_list_value(&mut l8[i - 6], &mut def8_flag, br)?;
                if def8_flag {
                    def8_flag = false;
                    l8[i - 6] = DEQUANT_SCALING8X8_DEFAULT[(i - 6) & 1];
                }
            }
        } else if i < 6 {
            if i != 0 && i != 3 {
                l4[i] = l4[i - 1];
            } else if i / 3 == 0 {
                l4[i] = d0;
            } else {
                l4[i] = d1;
            }
        } else if i == 6 || i == 7 {
            l8[i - 6] = if (i & 1) == 0 { d2 } else { d3 };
        } else {
            l8[i - 6] = l8[i - 8];
        }
    }
    Ok(())
}

/// PPS 스케일링 리스트의 바탕: 그 PPS 가 가리키는 SPS 의 (4x4, 8x8) 리스트
type ScalingBase<'a> = (&'a [[u8; 16]; 6], &'a [[u8; 64]; 6]);

/// `ParseSps` 본체가 알려 주는 결과
enum SpsParse {
    /// 정상
    Done,
    /// 지원하지 않는 `profile_idc`: 원본은 `return false` (= `ERR_NONE`) 로 **조용히 성공**하고 아무것도 보관하지 않는다
    Ignored,
}

/// 원본 `ParseSps` (au_parser.cpp:925~1166) 중 문맥 없이 되는 구문 해석. `sps` 는 0 으로 비운 임시 SPS. `subset` = NAL 15.
fn parse_sps_fields(br: &mut BitReader<'_>, sps: &mut Sps, subset: bool, svc: &mut [u32; 14]) -> R<SpsParse> {
    let profile = br.get_bits(8)?;
    if !matches!(profile, 66 | 77 | 83 | 86 | 88 | 100) {
        return Ok(SpsParse::Ignored);
    }
    let profile = profile as u8;
    let cs = br.get_bits(6)?; // constraint_set0..5 (원본은 SPS 에 보관하지 않는다 — constraint_set3 만 레벨 판정에 씀)
    let constraint3 = (cs >> 2) & 1 != 0;
    let _ = br.get_bits(2)?; // reserved_zero_2bits
    let level = br.get_bits(8)?;
    let id = br.get_ue()?;
    if id >= MAX_SPS_COUNT as u32 {
        return Err(err_ps(ERR_INFO_SPS_ID_OVERFLOW));
    }
    *sps = Sps::default();
    let max_limits = &LEVEL_LIMITS[16];
    let lim_idx = match get_level_limits(level as i32, constraint3) {
        Some(i) => i,
        None => return Err(err_ps(ERR_INFO_UNSUPPORTED_NON_BASELINE)),
    };
    let lim = &LEVEL_LIMITS[usize::from(lim_idx)];
    sps.level_limits_idx = Some(lim_idx);
    sps.chroma_format_idc = 1;
    sps.chroma_array_type = 1;
    sps.profile_idc = profile;
    sps.level_idc = level as u8;
    sps.sps_id = id as i32;

    if matches!(profile, 83 | 86 | 100 | 110 | 122 | 144 | 244 | 44) {
        sps.chroma_format_idc = br.get_ue()? as u8;
        if sps.chroma_format_idc > 1 {
            return Err(err_ps(ERR_INFO_UNSUPPORTED_NON_BASELINE));
        }
        sps.chroma_array_type = sps.chroma_format_idc;
        if br.get_ue()? != 0 {
            return Err(err_ps(ERR_INFO_UNSUPPORTED_NON_BASELINE));
        }
        sps.bit_depth_luma = 8;
        if br.get_ue()? != 0 {
            return Err(err_ps(ERR_INFO_UNSUPPORTED_NON_BASELINE));
        }
        sps.bit_depth_chroma = 8;
        sps.qpprime_y_zero_transform_bypass_flag = br.get_one_bit()? != 0;
        sps.seq_scaling_matrix_present_flag = br.get_one_bit()? != 0;
        if sps.seq_scaling_matrix_present_flag {
            let cf = sps.chroma_format_idc;
            scaling_list_core(br, cf, false, false, None, &mut sps.seq_scaling_list_present_flag, &mut sps.scaling_list_4x4, &mut sps.scaling_list_8x8.0)?;
        }
    }
    let code = br.get_ue()?;
    if code > 12 {
        return Err(err_ps(ERR_INFO_INVALID_LOG2_MAX_FRAME_NUM_MINUS4));
    }
    sps.log2_max_frame_num = 4 + code;
    sps.poc_type = br.get_ue()?;
    if sps.poc_type == 0 {
        let code = br.get_ue()?;
        if code > 12 {
            return Err(err_ps(ERR_INFO_INVALID_LOG2_MAX_PIC_ORDER_CNT_LSB_MINUS4));
        }
        sps.log2_max_poc_lsb = 4 + code as i32;
    } else if sps.poc_type == 1 {
        sps.delta_pic_order_always_zero_flag = br.get_one_bit()? != 0;
        sps.offset_for_non_ref_pic = br.get_se()?;
        sps.offset_for_top_to_bottom_field = br.get_se()?;
        let code = br.get_ue()?;
        if code > 255 {
            return Err(err_ps(ERR_INFO_INVALID_NUM_REF_FRAME_IN_PIC_ORDER_CNT_CYCLE));
        }
        sps.num_ref_frames_in_poc_cycle = code as i32;
        for slot in sps.offset_for_ref_frame.0.iter_mut().take(code as usize) {
            *slot = br.get_se()? as i8;
        }
    }
    if sps.poc_type > 2 {
        return Err(err_ps(ERR_INFO_INVALID_POC_TYPE));
    }
    sps.num_ref_frames = br.get_ue()? as i32;
    sps.gaps_in_frame_num_value_allowed_flag = br.get_one_bit()? != 0;
    sps.mb_width = 1u32.wrapping_add(br.get_ue()?);
    if sps.mb_width > MAX_MB_SIZE || sps.mb_width == 0 {
        return Err(err_ps(ERR_INFO_INVALID_MAX_MB_SIZE));
    }
    let w64 = u64::from(sps.mb_width);
    if w64 * w64 > 8 * u64::from(lim.max_fs) && w64 * w64 > 8 * u64::from(max_limits.max_fs) {
        return Err(err_ps(ERR_INFO_INVALID_MAX_MB_SIZE));
    }
    sps.mb_height = 1u32.wrapping_add(br.get_ue()?);
    if sps.mb_height > MAX_MB_SIZE || sps.mb_height == 0 {
        return Err(err_ps(ERR_INFO_INVALID_MAX_MB_SIZE));
    }
    let h64 = u64::from(sps.mb_height);
    if h64 * h64 > 8 * u64::from(lim.max_fs) && h64 * h64 > 8 * u64::from(max_limits.max_fs) {
        return Err(err_ps(ERR_INFO_INVALID_MAX_MB_SIZE));
    }
    let total = w64 * h64;
    if total > u64::from(lim.max_fs) && total > u64::from(max_limits.max_fs) {
        return Err(err_ps(ERR_INFO_INVALID_MAX_MB_SIZE));
    }
    sps.total_mb_count = total as u32;
    if sps.num_ref_frames > 16 {
        return Err(err_ps(ERR_INFO_INVALID_MAX_NUM_REF_FRAMES));
    }
    sps.frame_mbs_only_flag = br.get_one_bit()? != 0;
    if !sps.frame_mbs_only_flag {
        return Err(err_ps(ERR_INFO_UNSUPPORTED_MBAFF));
    }
    sps.direct_8x8_inference_flag = br.get_one_bit()? != 0;
    sps.frame_cropping_flag = br.get_one_bit()? != 0;
    if sps.frame_cropping_flag {
        sps.frame_crop.left_offset = br.get_ue()? as i32;
        sps.frame_crop.right_offset = br.get_ue()? as i32;
        if sps.frame_crop.left_offset.wrapping_add(sps.frame_crop.right_offset) > (sps.mb_width as i32).wrapping_mul(16) / 2 {
            return Err(err_ps(ERR_INFO_INVALID_CROPPING_DATA));
        }
        sps.frame_crop.top_offset = br.get_ue()? as i32;
        sps.frame_crop.bottom_offset = br.get_ue()? as i32;
        if sps.frame_crop.top_offset.wrapping_add(sps.frame_crop.bottom_offset) > (sps.mb_height as i32).wrapping_mul(16) / 2 {
            return Err(err_ps(ERR_INFO_INVALID_CROPPING_DATA));
        }
    }
    sps.vui_param_present_flag = br.get_one_bit()? != 0;
    if sps.vui_param_present_flag {
        parse_vui_fields(br, &mut sps.vui)?;
    }
    if subset && (profile == 83 || profile == 86) {
        // DecodeSpsSvcExt (au_parser.cpp:736): 값은 지문(`svc`)으로만 남긴다
        svc[0] = br.get_one_bit()?; // inter_layer_deblocking_filter_control_present_flag
        let ess = br.get_bits(2)?;
        svc[1] = ess;
        if ess > 2 {
            return Err(err_ps(ERR_INFO_INVALID_ESS));
        }
        svc[2] = br.get_one_bit()?; // chroma_phase_x_plus1_flag
        svc[3] = br.get_bits(2)?; // chroma_phase_y_plus1
        svc[4] = svc[2];
        svc[5] = svc[3];
        if ess == 1 {
            svc[4] = br.get_one_bit()?;
            svc[5] = br.get_bits(2)?;
            for k in 0..4 {
                svc[6 + k] = br.get_se()? as u32;
            }
        }
        svc[10] = br.get_one_bit()?; // seq_tcoeff_level_prediction_flag
        if svc[10] != 0 {
            svc[11] = br.get_one_bit()?;
        }
        svc[12] = br.get_one_bit()?; // slice_header_restriction_flag
        svc[13] = br.get_one_bit()?; // svc_vui_parameters_present_flag
    }
    Ok(SpsParse::Done)
}

/// 원본 `ParsePps` (au_parser.cpp:1340~1472) 중 보관 전까지의 구문 해석 (`sps_avail_flags`·`spss` 를 읽는다)
fn parse_pps_fields(br: &mut BitReader<'_>, spss: &[Sps], sps_avail: &[bool; MAX_SPS_COUNT]) -> R<Pps> {
    let pps_id = br.get_ue()?;
    if pps_id >= MAX_PPS_COUNT as u32 {
        return Err(err_ps(ERR_INFO_PPS_ID_OVERFLOW));
    }
    let mut pps = Pps { pps_id: pps_id as i32, ..Pps::default() };
    let sps_id = br.get_ue()?;
    // 원본은 `int32_t iSpsId >= 32` 로 비교해 음수(2^31 이상)가 통과하지만 그러면 배열 밖을 읽는다 (정의되지 않음) — 여기서는 거절
    if sps_id >= MAX_SPS_COUNT as u32 {
        return Err(err_ps(ERR_INFO_SPS_ID_OVERFLOW));
    }
    pps.sps_id = sps_id as i32;
    pps.entropy_coding_mode_flag = br.get_one_bit()? != 0;
    pps.pic_order_present_flag = br.get_one_bit()? != 0;
    pps.num_slice_groups = 1u32.wrapping_add(br.get_ue()?);
    if pps.num_slice_groups > MAX_SLICEGROUP_IDS as u32 {
        return Err(err_ps(ERR_INFO_INVALID_SLICEGROUP));
    }
    if pps.num_slice_groups > 1 {
        pps.slice_group_map_type = br.get_ue()?;
        if pps.slice_group_map_type > 1 {
            return Err(err_ps(ERR_INFO_UNSUPPORTED_FMOTYPE));
        }
        if pps.slice_group_map_type == 0 {
            for i in 0..pps.num_slice_groups as usize {
                let code = br.get_ue()?;
                if code > MAX_MB_SIZE - 1 {
                    return Err(err_ps(ERR_INFO_INVALID_SLICEGROUP));
                }
                pps.run_length[i] = 1 + code;
            }
        }
    }
    pps.num_ref_idx_l0_active = 1u32.wrapping_add(br.get_ue()?);
    pps.num_ref_idx_l1_active = 1u32.wrapping_add(br.get_ue()?);
    if pps.num_ref_idx_l0_active > MAX_REF_PIC_COUNT as u32 || pps.num_ref_idx_l1_active > MAX_REF_PIC_COUNT as u32 {
        return Err(err_ps(ERR_INFO_REF_COUNT_OVERFLOW));
    }
    pps.weighted_pred_flag = br.get_one_bit()? != 0;
    pps.weighted_bipred_idc = br.get_bits(2)? as u8;
    pps.pic_init_qp = 26i32.wrapping_add(br.get_se()?);
    if !(0..=51).contains(&pps.pic_init_qp) {
        return Err(err_ps(ERR_INFO_INVALID_PIC_INIT_QP));
    }
    pps.pic_init_qs = 26i32.wrapping_add(br.get_se()?);
    if !(0..=51).contains(&pps.pic_init_qs) {
        return Err(err_ps(ERR_INFO_INVALID_PIC_INIT_QS));
    }
    pps.chroma_qp_index_offset[0] = br.get_se()?;
    if !(-12..=12).contains(&pps.chroma_qp_index_offset[0]) {
        return Err(err_ps(ERR_INFO_INVALID_CHROMA_QP_INDEX_OFFSET));
    }
    pps.chroma_qp_index_offset[1] = pps.chroma_qp_index_offset[0];
    pps.deblocking_filter_control_present_flag = br.get_one_bit()? != 0;
    pps.constrained_intra_pred_flag = br.get_one_bit()? != 0;
    pps.redundant_pic_cnt_present_flag = br.get_one_bit()? != 0;
    if br.more_rbsp_data() {
        pps.transform_8x8_mode_flag = br.get_one_bit()? != 0;
        pps.pic_scaling_matrix_present_flag = br.get_one_bit()? != 0;
        if pps.pic_scaling_matrix_present_flag {
            let sid = pps.sps_id as usize;
            if sps_avail[sid] {
                let sps = &spss[sid];
                let base = if sps.seq_scaling_matrix_present_flag { Some((&sps.scaling_list_4x4, &sps.scaling_list_8x8.0)) } else { None };
                let t8 = pps.transform_8x8_mode_flag;
                scaling_list_core(br, sps.chroma_format_idc, true, t8, base, &mut pps.pic_scaling_list_present_flag, &mut pps.scaling_list_4x4, &mut pps.scaling_list_8x8.0)?;
            } else {
                return Err(err_ps(ERR_INFO_INVALID_SPS_ID));
            }
        }
        // 원본은 `iChromaQpIndexOffset[1]` 에만 넣고 `iSecondChromaQPIndexOffset` 은 건드리지 않는다 (늘 0)
        pps.chroma_qp_index_offset[1] = br.get_se()?;
        if !(-12..=12).contains(&pps.chroma_qp_index_offset[1]) {
            return Err(err_ps(ERR_INFO_INVALID_CHROMA_QP_INDEX_OFFSET));
        }
    }
    Ok(pps)
}

// ---------------------------------------------------------------------------------------------------------------------
// 내용 비교 (원본 `memcmp(&SSps/&SPps)`) — 원본은 임시를 0 으로 비운 뒤 채우고 `memcpy` 로 보관하므로 패딩까지 같다. 여기서는 모든 필드를 비교.
// ---------------------------------------------------------------------------------------------------------------------
macro_rules! all_eq {
    ($a:expr, $b:expr; $($f:ident),+ $(,)?) => { true $(&& $a.$f == $b.$f)+ };
}

fn vui_eq(a: &Vui, b: &Vui) -> bool {
    all_eq!(a, b; aspect_ratio_info_present_flag, aspect_ratio_idc, sar_width, sar_height, overscan_info_present_flag, overscan_appropriate_flag, video_signal_type_present_flag, video_format,
        video_full_range_flag, colour_descrip_present_flag, colour_primaries, transfer_characteristics, matrix_coeffs, chroma_loc_info_present_flag, chroma_sample_loc_type_top_field,
        chroma_sample_loc_type_bottom_field, timing_info_present_flag, num_units_in_tick, time_scale, fixed_frame_rate_flag, nal_hrd_param_present_flag, vcl_hrd_param_present_flag,
        pic_struct_present_flag, bitstream_restriction_flag, motion_vectors_over_pic_boundaries_flag, max_bytes_per_pic_denom, max_bits_per_mb_denom, log2_max_mv_length_horizontal,
        log2_max_mv_length_vertical, max_num_reorder_frames, max_dec_frame_buffering)
}

/// `memcmp(SSps, SSps) == 0`
pub fn sps_eq(a: &Sps, b: &Sps) -> bool {
    all_eq!(a, b; sps_id, mb_width, mb_height, total_mb_count, log2_max_frame_num, poc_type, log2_max_poc_lsb, offset_for_non_ref_pic, offset_for_top_to_bottom_field,
        num_ref_frames_in_poc_cycle, num_ref_frames, frame_crop, profile_idc, level_idc, chroma_format_idc, chroma_array_type, bit_depth_luma, bit_depth_chroma,
        delta_pic_order_always_zero_flag, gaps_in_frame_num_value_allowed_flag, frame_mbs_only_flag, mbaff_flag, direct_8x8_inference_flag, frame_cropping_flag, vui_param_present_flag,
        constraint_set0_flag, constraint_set1_flag, constraint_set2_flag, constraint_set3_flag, separate_color_plane_flag, qpprime_y_zero_transform_bypass_flag,
        seq_scaling_matrix_present_flag, seq_scaling_list_present_flag, scaling_list_4x4, level_limits_idx)
        && a.offset_for_ref_frame.0 == b.offset_for_ref_frame.0
        && a.scaling_list_8x8.0 == b.scaling_list_8x8.0
        && vui_eq(&a.vui, &b.vui)
}

/// 서브셋 SPS 지문 (FNV-1a): 해석한 모든 값 (원본 `SSubsetSps` memcmp 대신 — 내용을 보관하지 않으려고)
fn fp_subset_sps(sps: &Sps, svc: &[u32; 14]) -> u32 {
    struct F(u32);
    impl F {
        fn u(&mut self, v: u32) {
            for i in 0..4 {
                self.0 ^= (v >> (8 * i)) & 255;
                self.0 = self.0.wrapping_mul(16777619);
            }
        }
    }
    macro_rules! fp {
        ($h:expr, $a:expr; $($f:ident),+ $(,)?) => { $($h.u($a.$f as u32);)+ };
    }
    let mut h = F(2166136261);
    fp!(h, sps; sps_id, mb_width, mb_height, total_mb_count, log2_max_frame_num, poc_type, log2_max_poc_lsb, offset_for_non_ref_pic, offset_for_top_to_bottom_field,
        num_ref_frames_in_poc_cycle, num_ref_frames, profile_idc, level_idc, chroma_format_idc, chroma_array_type, bit_depth_luma, bit_depth_chroma,
        delta_pic_order_always_zero_flag, gaps_in_frame_num_value_allowed_flag, frame_mbs_only_flag, mbaff_flag, direct_8x8_inference_flag, frame_cropping_flag, vui_param_present_flag,
        qpprime_y_zero_transform_bypass_flag, seq_scaling_matrix_present_flag);
    for v in sps.offset_for_ref_frame.0.iter() {
        h.u(u32::from(*v as u8));
    }
    fp!(h, sps.frame_crop; left_offset, top_offset, right_offset, bottom_offset);
    for v in sps.seq_scaling_list_present_flag.iter() {
        h.u(u32::from(*v));
    }
    for l in sps.scaling_list_4x4.iter() {
        for v in l.iter() {
            h.u(u32::from(*v));
        }
    }
    for l in sps.scaling_list_8x8.0.iter() {
        for v in l.iter() {
            h.u(u32::from(*v));
        }
    }
    let v = &sps.vui;
    fp!(h, v; aspect_ratio_info_present_flag, aspect_ratio_idc, sar_width, sar_height, overscan_info_present_flag, overscan_appropriate_flag, video_signal_type_present_flag, video_format,
        video_full_range_flag, colour_descrip_present_flag, colour_primaries, transfer_characteristics, matrix_coeffs, chroma_loc_info_present_flag, chroma_sample_loc_type_top_field,
        chroma_sample_loc_type_bottom_field, timing_info_present_flag, num_units_in_tick, time_scale, fixed_frame_rate_flag, nal_hrd_param_present_flag, vcl_hrd_param_present_flag,
        pic_struct_present_flag, bitstream_restriction_flag, motion_vectors_over_pic_boundaries_flag, max_bytes_per_pic_denom, max_bits_per_mb_denom, log2_max_mv_length_horizontal,
        log2_max_mv_length_vertical, max_num_reorder_frames, max_dec_frame_buffering);
    h.u(sps.level_limits_idx.map(|i| u32::from(i) + 1).unwrap_or(0));
    for v in svc.iter() {
        h.u(*v);
    }
    h.0
}

/// `memcmp(SPps, SPps) == 0`
pub fn pps_eq(a: &Pps, b: &Pps) -> bool {
    all_eq!(a, b; sps_id, pps_id, num_slice_groups, slice_group_map_type, run_length, top_left, bottom_right, slice_group_change_rate, pic_size_in_map_units, slice_group_id,
        num_ref_idx_l0_active, num_ref_idx_l1_active, pic_init_qp, pic_init_qs, chroma_qp_index_offset, entropy_coding_mode_flag, pic_order_present_flag, slice_group_change_direction_flag,
        deblocking_filter_control_present_flag, constrained_intra_pred_flag, redundant_pic_cnt_present_flag, weighted_pred_flag, weighted_bipred_idc, transform_8x8_mode_flag,
        pic_scaling_matrix_present_flag, pic_scaling_list_present_flag, scaling_list_4x4, second_chroma_qp_index_offset)
        && a.scaling_list_8x8.0 == b.scaling_list_8x8.0
}

/// 원본 `DecodeNalHeaderExt` (decoder_core.cpp:854): 확장 머리 3바이트 해석
fn decode_nal_header_ext(h: &mut NalUnitHeaderExt, b: &[u8]) {
    let b0 = b.first().copied().unwrap_or(0);
    let b1 = b.get(1).copied().unwrap_or(0);
    let b2 = b.get(2).copied().unwrap_or(0);
    h.idr_flag = b0 & 0x40 != 0;
    h.priority_id = b0 & 0x3F;
    h.no_inter_layer_pred_flag = (b1 >> 7) as i8;
    h.dependency_id = (b1 & 0x70) >> 4;
    h.quality_id = b1 & 0x0F;
    h.temporal_id = b2 >> 5;
    h.use_ref_base_pic_flag = b2 & 0x10 != 0;
    h.discardable_flag = b2 & 0x08 != 0;
    h.output_flag = b2 & 0x04 != 0;
    h.layer_dq_id = (h.dependency_id << 4) | h.quality_id;
}

impl Dec<'_> {
    /// 원본 `WriteBackActiveParameters` (decoder_core.cpp:2246) 의 서브셋 SPS 몫 (`overwrite_flags` 의 `OVERWRITE_SUBSETSPS`): 대기 중이던 지문을 제 번호에 넣는다.
    /// (PPS·SPS 몫은 `ppss`/`spss` 의 임시 칸을 제 번호로 복사하는 것 — dcore 가 함.)
    pub fn write_back_subset_sps(&mut self) {
        if self.sps_ctx.overwrite_flags & OVERWRITE_SUBSETSPS != 0 {
            let id = self.params.subsps_temp_id.min(MAX_SPS_COUNT - 1);
            self.params.subsps_hash[id] = self.params.subsps_temp_hash;
        }
    }

    /// 원본 `ResetActiveSPSForEachLayer` (decoder_context.h:553)
    pub fn reset_active_sps_for_each_layer(&mut self) {
        if self.total_num_mb_rec == 0 {
            self.sps_ctx.active_sps = None;
        }
    }

    /// 원본 `CheckSpsActive` (au_parser.cpp:852, 비서브셋). `id` = SPS 번호
    fn check_sps_active(&self, id: usize) -> bool {
        if self.sps_ctx.active_sps == Some(id as u8) {
            return true;
        }
        // 미리 활성: 곧 쓰일 SPS
        let live = &self.spss[id];
        if live.mb_width > 0 && live.mb_height > 0 && self.sps_ctx.sps_avail_flags[id] {
            if self.total_num_mb_rec > 0 {
                return true;
            }
            let n = (self.au.avail_units_num as usize).min(self.nals.len());
            if self.nals.iter().take(n).any(|nu| nu.sh.sps_id == id as i32) {
                return true;
            }
        }
        false
    }

    /// 원본 `ParseNalHeader` (au_parser.cpp:108~448). `self.raw[rbsp_off .. rbsp_off + rbsp_len]` = 에뮬레이션 방지 바이트를 지운 NAL(머리 포함, 원본 `iDstIdx` 바이트),
    /// `src_nal` = 원본 바이트 (parse-only 에서만 쓰여 여기서는 안 씀). 머리를 해석해 `self.cur_nal_head` 를 채우고,
    /// VCL(1·5)이면 슬라이스 머리를 읽어 `self.nals` 에 칸을 만들고 `self.au` 를 갱신 (AU 경계면 `self.au_ready_flag`), 그 밖에는 본문 위치만.
    /// `Ok(None)` = 원본의 `NULL` 반환 (머리 오류·파라미터 세트 없음·슬라이스 머리 오류·접두 NAL 오류). 이때 `self.error_code` 에 `DS_*` 비트도 세운다 (원본과 같게).
    /// `Err` 는 안 돌려준다 (원본이 늘 `NULL` 로 알림).
    pub fn parse_nal_header(&mut self, rbsp_off: usize, rbsp_len: usize, src_nal: &[u8]) -> R<Option<NalPayload>> {
        self.cur_nal_head.nal_unit_type = NAL_UNIT_UNSPEC_0;
        // 호출 쪽이 SPS 칸을 모자라게 줬으면 (임시 칸 포함 33칸 필요) 해석하지 않는다 — 아래 배열 접근의 전제
        if self.spss.len() <= MAX_SPS_COUNT {
            self.error_code |= DS_OUT_OF_MEMORY;
            return Ok(None);
        }
        let mut consumed: usize = 0;
        let mut nal_size: i64 = rbsp_len as i64;

        // 끝의 연속된 0 바이트 제거
        {
            let mut i = rbsp_len as i64 - 1;
            while i >= 0 {
                let b = self.raw.get(rbsp_off + i as usize).copied().unwrap_or(0);
                if b == 0 {
                    nal_size -= 1;
                    consumed += 1;
                    i -= 1;
                } else {
                    break;
                }
            }
        }

        // `pNal[0]`: 길이 0 이면 원본은 0 으로 비워 둔 예약 바이트를 읽는다
        let b0 = if rbsp_len > 0 { self.raw.get(rbsp_off).copied().unwrap_or(0) } else { 0 };
        self.cur_nal_head.forbidden_zero_bit = b0 >> 7;
        if self.cur_nal_head.forbidden_zero_bit != 0 {
            self.error_code |= DS_BITSTREAM_ERROR;
            return Ok(None);
        }
        self.cur_nal_head.nal_ref_idc = b0 >> 5;
        self.cur_nal_head.nal_unit_type = b0 & 0x1f;
        let ty = self.cur_nal_head.nal_unit_type;
        let ref_idc = self.cur_nal_head.nal_ref_idc;
        let mut pay_off = rbsp_off + 1;
        nal_size -= 1;
        consumed += 1;

        let is_sei = ty == NAL_UNIT_SEI;
        let is_sps = ty == NAL_UNIT_SPS;
        let is_aud = ty == NAL_UNIT_AU_DELIMITER;
        let is_param_sets = ty == NAL_UNIT_SPS || ty == NAL_UNIT_PPS || ty == NAL_UNIT_SUBSET_SPS;
        if !(is_sei || is_sps || is_aud || self.sps_ctx.sps_exist_ahead_flag) {
            self.sps_ctx.sps_error_ignored = self.sps_ctx.sps_error_ignored.wrapping_add(1);
            self.error_code = DS_NO_PARAM_SETS;
            return Ok(None);
        }
        self.sps_ctx.sps_error_ignored = 0;
        if !(is_sei || is_param_sets || is_aud || self.sps_ctx.pps_exist_ahead_flag) {
            self.sps_ctx.pps_error_ignored = self.sps_ctx.pps_error_ignored.wrapping_add(1);
            self.error_code = DS_NO_PARAM_SETS;
            return Ok(None);
        }
        self.sps_ctx.pps_error_ignored = 0;
        let is_vcl_base = ty == NAL_UNIT_CODED_SLICE || ty == NAL_UNIT_CODED_SLICE_IDR;
        let is_new_svc = ty == NAL_UNIT_PREFIX || ty == NAL_UNIT_CODED_SLICE_EXT;
        if (is_vcl_base && !(self.sps_ctx.sps_exist_ahead_flag || self.sps_ctx.pps_exist_ahead_flag))
            || (is_new_svc && !(self.sps_ctx.sps_exist_ahead_flag || self.params.subsps_exist_ahead || self.sps_ctx.pps_exist_ahead_flag))
        {
            self.error_code |= DS_NO_PARAM_SETS;
            return Ok(None);
        }

        match ty {
            NAL_UNIT_AU_DELIMITER | NAL_UNIT_SEI => {
                if self.au.avail_units_num > 0 {
                    self.au.end_pos = self.au.avail_units_num - 1;
                    self.au_ready_flag = true;
                }
            }
            NAL_UNIT_PREFIX => {
                if nal_size < 3 {
                    if self.au.avail_units_num > 0 {
                        self.au.end_pos = self.au.avail_units_num - 1;
                        self.au_ready_flag = true;
                    }
                    self.params.prefix_correct = false;
                    self.error_code |= DS_BITSTREAM_ERROR;
                    return Ok(None);
                }
                let ext_bytes = [
                    self.raw.get(pay_off).copied().unwrap_or(0),
                    self.raw.get(pay_off + 1).copied().unwrap_or(0),
                    self.raw.get(pay_off + 2).copied().unwrap_or(0),
                ];
                decode_nal_header_ext(&mut self.params.prefix_ext, &ext_bytes);
                if self.params.prefix_ext.quality_id != 0 || self.params.prefix_ext.use_ref_base_pic_flag {
                    if self.au.avail_units_num > 0 {
                        self.au.end_pos = self.au.avail_units_num - 1;
                        self.au_ready_flag = true;
                    }
                    self.params.prefix_correct = false;
                    self.error_code |= DS_BITSTREAM_ERROR;
                    return Ok(None);
                }
                pay_off += 3;
                nal_size -= 3;
                consumed += 3;
                self.params.prefix_ext.header = NalUnitHeader { forbidden_zero_bit: self.cur_nal_head.forbidden_zero_bit, nal_ref_idc: ref_idc, nal_unit_type: ty };
                self.params.prefix_valid = true;
                if ref_idc != 0 {
                    // ParsePrefixNalUnit 은 보관할 곳이 없고 반환값도 원본이 확인하지 않으므로, 비트 읽개 준비 실패(`DecInitBits`)만 재현
                    let last = if nal_size > 0 { self.raw.get(pay_off + nal_size as usize - 1).copied().unwrap_or(0) } else { self.raw.get(pay_off.wrapping_sub(1)).copied().unwrap_or(0) };
                    let bit_size = nal_size * 8 - trailing_bits(last);
                    if bit_size <= 0 {
                        self.error_code |= DS_BITSTREAM_ERROR;
                        return Ok(None);
                    }
                }
                self.params.prefix_correct = true;
            }
            NAL_UNIT_CODED_SLICE_EXT | NAL_UNIT_CODED_SLICE | NAL_UNIT_CODED_SLICE_IDR => {
                return match self.parse_vcl_nal(ty, ref_idc, pay_off, nal_size, consumed) {
                    Ok(p) => Ok(Some(p)),
                    Err(_) => Ok(None),
                };
            }
            _ => {}
        }
        let _ = src_nal;
        Ok(Some(NalPayload { off: pay_off, len: nal_size.max(0) as usize, consumed_bytes: consumed }))
    }

    /// `ParseNalHeader` 의 VCL 가지 (`NAL_UNIT_CODED_SLICE_EXT`·`NAL_UNIT_CODED_SLICE`·`NAL_UNIT_CODED_SLICE_IDR`). `Err(0)` = 원본의 `NULL` 반환 (호출한 쪽이 `Ok(None)` 으로 바꿈).
    fn parse_vcl_nal(&mut self, ty: u8, ref_idc: u8, mut pay_off: usize, mut nal_size: i64, mut consumed: usize) -> R<NalPayload> {
        // MemGetNextNal: 칸이 모자라면 `dsOutOfMemory` (원본은 목록을 늘림; 여기서는 AU_CAP 칸)
        let avail = self.au.avail_units_num as usize;
        if avail >= self.nals.len() {
            self.error_code |= DS_OUT_OF_MEMORY;
            return Err(0);
        }
        let mut hdr = NalUnitHeaderExt { header: NalUnitHeader { forbidden_zero_bit: 0, nal_ref_idc: ref_idc, nal_unit_type: ty }, ..NalUnitHeaderExt::default() };
        self.au.avail_units_num += 1;
        let avail_n = avail + 1; // 원본 uiAvailNalNum

        // 오류 때 현재 NAL 을 지우고 앞 AU 를 끝낸다 (`ForceClearCurrentNal` + `uiEndPos` + `bAuReadyFlag`)
        macro_rules! fail_clear {
            () => {{
                self.au.avail_units_num -= 1;
                if avail_n > 1 {
                    self.au.end_pos = (avail_n - 2) as u32;
                    self.au_ready_flag = true;
                }
                self.error_code |= DS_BITSTREAM_ERROR;
                return Err(0);
            }};
        }

        if ty == NAL_UNIT_CODED_SLICE_EXT {
            if nal_size < 3 {
                fail_clear!();
            }
            let ext_bytes = [
                self.raw.get(pay_off).copied().unwrap_or(0),
                self.raw.get(pay_off + 1).copied().unwrap_or(0),
                self.raw.get(pay_off + 2).copied().unwrap_or(0),
            ];
            decode_nal_header_ext(&mut hdr, &ext_bytes);
            if hdr.quality_id != 0 || hdr.use_ref_base_pic_flag {
                fail_clear!();
            }
            pay_off += 3;
            nal_size -= 3;
            consumed += 3;
        } else {
            if self.params.prefix_valid && self.params.prefix_correct {
                // PrefetchNalHeaderExtSyntax: 접두 NAL 의 확장 머리 값을 가져옴 (store_ref_base_pic/ref base marking 은 AVC 해독에 안 쓰여 보관 안 함)
                let p = self.params.prefix_ext;
                hdr.dependency_id = p.dependency_id;
                hdr.quality_id = p.quality_id;
                hdr.temporal_id = p.temporal_id;
                hdr.priority_id = p.priority_id;
                hdr.idr_flag = p.idr_flag;
                hdr.no_inter_layer_pred_flag = p.no_inter_layer_pred_flag;
                hdr.discardable_flag = p.discardable_flag;
                hdr.output_flag = p.output_flag;
                hdr.use_ref_base_pic_flag = p.use_ref_base_pic_flag;
                hdr.layer_dq_id = p.layer_dq_id;
            }
            hdr.idr_flag = ty == NAL_UNIT_CODED_SLICE_IDR;
            hdr.no_inter_layer_pred_flag = 1;
        }

        // 슬라이스 머리용 비트 읽개
        let last = if nal_size > 0 { self.raw.get(pay_off + nal_size as usize - 1).copied().unwrap_or(0) } else { self.raw.get(pay_off.wrapping_sub(1)).copied().unwrap_or(0) };
        let bit_size = nal_size * 8 - trailing_bits(last);
        if bit_size <= 0 {
            // DecInitBits 실패 (ERR_INFO_INVALID_ACCESS)
            fail_clear!();
        }
        let raw = core::mem::take(&mut self.raw);
        let (res, bit_pos) = {
            let end = (pay_off + (((bit_size + 7) >> 3) as usize)).min(raw.len());
            let slice: &[u8] = raw.get(pay_off..end).unwrap_or(&[]);
            let mut br = BitReader::new(slice, bit_size as usize);
            let r = self.parse_slice_header_syntaxs(&mut br, &hdr);
            (r, br.pos())
        };
        self.raw = raw;
        let sh = match res {
            Ok(sh) => sh,
            Err(e) => {
                self.params.last_slice_err = e;
                if avail_n == 1 && hdr.idr_flag {
                    self.reset_active_sps_for_each_layer();
                }
                fail_clear!();
            }
        };
        self.nals[avail] = NalUnit { header: hdr, sh, raw_off: pay_off, raw_len: nal_size.max(0) as usize, bit_pos, bits: bit_size as usize, time_stamp: self.time_stamp };

        let sps_idx = (sh.sps_id.max(0) as usize).min(self.spss.len().saturating_sub(1));
        if avail_n == 1 && self.check_next_au_new_seq(&self.nals[avail], &self.spss[sps_idx]) {
            self.reset_active_sps_for_each_layer();
        }
        if avail_n > 1 && self.check_access_unit_boundary(&self.nals[avail - 1], &self.nals[avail], &self.spss[sps_idx]) {
            self.au.end_pos = (avail_n - 2) as u32;
            self.au_ready_flag = true;
            self.next_new_seq_begin = self.check_next_au_new_seq(&self.nals[avail], &self.spss[sps_idx]);
        }
        Ok(NalPayload { off: pay_off, len: nal_size.max(0) as usize, consumed_bytes: consumed })
    }

    /// 원본 `ParseNonVclNal` (au_parser.cpp:589): SPS(7)·PPS(8)·서브셋 SPS(15) 본문 해석. `payload` 는 `ParseNalHeader` 결과 (SEI 등은 아무것도 안 함).
    /// 오류는 `self.error_code` 에 `DS_NO_PARAM_SETS` 도 세우고 그 오류 번호를 `Err` 로.
    pub fn parse_non_vcl_nal(&mut self, payload: NalPayload) -> R<()> {
        if payload.len == 0 {
            return Ok(());
        }
        let ty = self.cur_nal_head.nal_unit_type;
        let last = self.raw.get(payload.off + payload.len - 1).copied().unwrap_or(0);
        let bit_size = payload.len as i64 * 8 - trailing_bits(last);
        match ty {
            NAL_UNIT_SPS | NAL_UNIT_SUBSET_SPS => {
                let raw = core::mem::take(&mut self.raw);
                let r = match dec_init_bits(raw.get(payload.off..payload.off + payload.len).unwrap_or(&[]), bit_size) {
                    Ok(mut br) => self.parse_sps(&mut br),
                    Err(e) => Err(e),
                };
                self.raw = raw;
                match r {
                    Err(e) => {
                        self.error_code |= DS_NO_PARAM_SETS;
                        return Err(e);
                    }
                    Ok(_) => self.has_new_sps = true,
                }
            }
            NAL_UNIT_PPS => {
                let raw = core::mem::take(&mut self.raw);
                let r = match dec_init_bits(raw.get(payload.off..payload.off + payload.len).unwrap_or(&[]), bit_size) {
                    Ok(mut br) => self.parse_pps(&mut br),
                    Err(e) => Err(e),
                };
                self.raw = raw;
                if let Err(e) = r {
                    self.error_code |= DS_NO_PARAM_SETS;
                    self.has_new_sps = false;
                    return Err(e);
                }
                self.sps_ctx.pps_exist_ahead_flag = true;
                self.sps_ctx.seq_id = self.sps_ctx.seq_id.wrapping_add(1);
            }
            _ => {}
        }
        Ok(())
    }

    /// 원본 `ParseSps` (au_parser.cpp:925~1324): 해석한 SPS 를 `self.spss[sps_id]` 에 넣고 `self.sps_ctx.sps_avail_flags` 갱신
    /// (이미 활성 SPS 와 내용이 다르면 `CheckSpsActive` 판정 → 새 시퀀스 표시 `self.sps_ctx.overwrite_flags`). 읽은 SPS 번호를 돌려줌
    /// (지원하지 않는 `profile_idc` 는 원본이 조용히 성공하므로 `Ok(-1)`). NAL 종류(7/15)는 `self.cur_nal_head` 에서 읽는다.
    pub fn parse_sps(&mut self, br: &mut BitReader<'_>) -> R<i32> {
        let subset = self.cur_nal_head.nal_unit_type == NAL_UNIT_SUBSET_SPS;
        let mut sps = Sps::default();
        let mut svc = [0u32; 14];
        match parse_sps_fields(br, &mut sps, subset, &mut svc)? {
            SpsParse::Ignored => return Ok(-1),
            SpsParse::Done => {}
        }
        if sps.profile_idc == 83 || sps.profile_idc == 86 {
            self.sps_ctx.avc_based_flag = false;
        }
        let id = sps.sps_id as usize;
        if subset {
            // 서브셋 SPS 는 내용을 보관하지 않고 지문만 둔다 (확장 슬라이스 미지원). `CheckSpsActive(subset)`: AVC 슬라이스만 오므로 활성 목록에는 안 들고,
            // "미리 활성" (이미 풀렸고 그림을 복원 중) 일 때만 참 (확장 슬라이스가 AU 목록에 있을 수 없다).
            let fp = fp_subset_sps(&sps, &svc);
            let bit = 1u32 << id;
            if self.params.subsps_avail & bit != 0 && self.total_num_mb_rec > 0 {
                if self.params.subsps_hash[id] != fp {
                    if self.au.avail_units_num > 0 {
                        self.params.subsps_temp_id = id;
                        self.params.subsps_temp_hash = fp;
                        self.au_ready_flag = true;
                        self.au.end_pos = self.au.avail_units_num - 1;
                        self.sps_ctx.overwrite_flags |= OVERWRITE_SUBSETSPS;
                    } else if self.sps.total_mb_count != 0 && self.sps.sps_id == sps.sps_id {
                        self.params.subsps_temp_id = id;
                        self.params.subsps_temp_hash = fp;
                        self.sps_ctx.overwrite_flags |= OVERWRITE_SUBSETSPS;
                    } else {
                        self.params.subsps_hash[id] = fp;
                    }
                }
                return Ok(sps.sps_id);
            }
            self.params.subsps_hash[id] = fp;
            self.params.subsps_avail |= bit;
            self.params.subsps_exist_ahead = true;
            return Ok(sps.sps_id);
        }
        if self.check_sps_active(id) {
            // 활성 SPS 를 덮어쓰려는 경우: 임시 칸에 보관
            if !sps_eq(&self.spss[id], &sps) {
                if self.au.avail_units_num > 0 {
                    self.spss[MAX_SPS_COUNT] = sps;
                    self.sps_ctx.overwrite_flags |= OVERWRITE_SPS;
                    self.au_ready_flag = true;
                    self.au.end_pos = self.au.avail_units_num - 1;
                } else if self.sps.total_mb_count != 0 && self.sps.sps_id == sps.sps_id {
                    self.spss[MAX_SPS_COUNT] = sps;
                    self.sps_ctx.overwrite_flags |= OVERWRITE_SPS;
                } else {
                    self.spss[id] = sps;
                }
            }
        } else {
            self.spss[id] = sps;
            self.sps_ctx.sps_avail_flags[id] = true;
            self.sps_ctx.sps_exist_ahead_flag = true;
        }
        Ok(sps.sps_id)
    }

    /// 원본 `ParsePps` (au_parser.cpp:1340~1497)
    pub fn parse_pps(&mut self, br: &mut BitReader<'_>) -> R<i32> {
        let pps = parse_pps_fields(br, self.spss, &self.sps_ctx.sps_avail_flags)?;
        let id = pps.pps_id as usize;
        // 호출 쪽이 `ppss` 를 적게 줬으면 그 번호는 쓸 수 없다 (마지막 칸은 덮어쓰기 임시 칸)
        if id + 1 >= self.ppss.len() {
            return Err(err_ps(ERR_INFO_PPS_ID_OVERFLOW));
        }
        let active = self.pps.num_slice_groups != 0; // pCtx->pPps != NULL
        if active && self.pps.pps_id == pps.pps_id {
            if !pps_eq(&self.ppss[id], &pps) {
                let tmp = self.ppss.len() - 1;
                self.ppss[tmp] = pps;
                self.sps_ctx.overwrite_flags |= OVERWRITE_PPS;
                if self.au.avail_units_num > 0 {
                    self.au_ready_flag = true;
                    self.au.end_pos = self.au.avail_units_num - 1;
                }
            }
        } else {
            self.ppss[id] = pps;
            self.sps_ctx.pps_avail_flags[id] = true;
        }
        Ok(pps.pps_id)
    }

    /// 원본 `ParseSliceHeaderSyntaxs` (decoder_core.cpp:897~1410). 슬라이스 머리를 읽어 돌려준다 (SPS/PPS 를 `self.spss`/`self.ppss` 에서 찾음).
    /// `nal` = 이 NAL 의 머리 (원본이 AU 목록 맨 끝 NAL 에서 읽는 `eNalUnitType`·`uiNalRefIdc`·`bIdrFlag`·`uiQualityId`). `NAL_UNIT_CODED_SLICE_EXT`(20) 는 원본의 확장 가지를
    /// 서브셋 SPS 를 찾는 곳까지만 재현한다 (서브셋 SPS 는 보관하지 않으므로 늘 오류). 문맥 부작용은 원본과 같다: `last_dec_pic` 의 이전 POC (슬라이스 머리 POC 계산·MMCO5),
    /// `sps_ctx.*_last_invalid_*`, `error_code` 의 `DS_NO_PARAM_SETS`. 큰 값(≈4KB)을 값으로 돌려주므로 호출은 NAL 당 한 번만.
    pub fn parse_slice_header_syntaxs(&mut self, br: &mut BitReader<'_>, nal: &NalUnitHeaderExt) -> R<SliceHeader> {
        let ext = nal.header.nal_unit_type == NAL_UNIT_CODED_SLICE_EXT;
        let nal_type = nal.header.nal_unit_type;
        let mut sh = SliceHeader::default();

        let code = br.get_ue()?; // first_mb_in_slice
        if code > 36863 {
            return Err(err_sh(ERR_INFO_INVALID_FIRST_MB_IN_SLICE));
        }
        sh.first_mb_in_slice = code as i32;

        let code = br.get_ue()?; // slice_type (원본은 uint8_t 로 자른다)
        let mut slice_type = code as u8;
        if slice_type > 9 {
            return Err(err_sh(ERR_INFO_INVALID_SLICE_TYPE));
        }
        if slice_type > 4 {
            slice_type -= 5;
        }
        if nal_type == NAL_UNIT_CODED_SLICE_IDR && slice_type != I_SLICE {
            return Err(err_sh(ERR_INFO_INVALID_SLICE_TYPE));
        }
        if ext && slice_type > 2 {
            return Err(err_sh(ERR_INFO_INVALID_SLICE_TYPE));
        }
        sh.slice_type = slice_type;

        let code = br.get_ue()?; // pic_parameter_set_id
        if code > (MAX_PPS_COUNT as u32 - 1) {
            return Err(err_sh(ERR_INFO_PPS_ID_OVERFLOW));
        }
        let pps_id = code as usize;

        if !self.sps_ctx.pps_avail_flags[pps_id] {
            if self.sps_ctx.pps_last_invalid_id != pps_id as i32 {
                self.sps_ctx.pps_last_invalid_id = pps_id as i32;
                self.sps_ctx.pps_invalid_num = 0;
            } else {
                self.sps_ctx.pps_invalid_num = self.sps_ctx.pps_invalid_num.wrapping_add(1);
            }
            self.error_code |= DS_NO_PARAM_SETS;
            return Err(err_sh(ERR_INFO_INVALID_PPS_ID));
        }
        self.sps_ctx.pps_last_invalid_id = -1;

        // PPS 에서 쓰는 값만 꺼낸다 (큰 사본을 만들지 않으려고)
        let (pps_sps_id, num_slice_groups, slice_group_map_type, slice_group_change_rate, pic_size_in_map_units, pic_order_present, redundant_present, ref_l0, ref_l1, weighted_pred, weighted_bipred_idc, entropy, pic_init_qp, deblock_ctrl) =
            match self.ppss.get(pps_id) {
                Some(p) => (
                    p.sps_id,
                    p.num_slice_groups,
                    p.slice_group_map_type,
                    p.slice_group_change_rate,
                    p.pic_size_in_map_units,
                    p.pic_order_present_flag,
                    p.redundant_pic_cnt_present_flag,
                    p.num_ref_idx_l0_active,
                    p.num_ref_idx_l1_active,
                    p.weighted_pred_flag,
                    p.weighted_bipred_idc,
                    p.entropy_coding_mode_flag,
                    p.pic_init_qp,
                    p.deblocking_filter_control_present_flag,
                ),
                None => return Err(err_sh(ERR_INFO_INVALID_PPS_ID)),
            };
        let _ = (slice_group_map_type, slice_group_change_rate, pic_size_in_map_units);

        if num_slice_groups == 0 {
            self.error_code |= DS_NO_PARAM_SETS;
            return Err(err_sh(ERR_INFO_NO_PARAM_SETS));
        }
        let sps_id = (pps_sps_id.max(0) as usize).min(MAX_SPS_COUNT - 1);
        if ext {
            // 서브셋 SPS 는 보관하지 않는다 → 있었다고 해도 이 확장 슬라이스를 풀 수 없다
            if self.params.subsps_avail & (1u32 << sps_id.min(31)) == 0 {
                self.error_code |= DS_NO_PARAM_SETS;
                return Err(err_sh(ERR_INFO_INVALID_SPS_ID));
            }
            return Err(err_sh(ERR_INFO_UNSUPPORTED_ILP));
        }
        if !self.sps_ctx.sps_avail_flags[sps_id] {
            if self.sps_ctx.sps_last_invalid_id != pps_sps_id {
                self.sps_ctx.sps_last_invalid_id = pps_sps_id;
                self.sps_ctx.sps_invalid_num = 0;
            } else {
                self.sps_ctx.sps_invalid_num = self.sps_ctx.sps_invalid_num.wrapping_add(1);
            }
            self.error_code |= DS_NO_PARAM_SETS;
            return Err(err_sh(ERR_INFO_INVALID_SPS_ID));
        }
        self.sps_ctx.sps_last_invalid_id = -1;

        // SPS 에서 쓰는 값
        let (s_num_ref_frames, s_log2_max_frame_num, s_total_mb, s_frame_mbs_only, s_mb_w, s_mb_h, s_poc_type, s_log2_poc_lsb, s_delta_zero, s_chroma_array_type) = {
            let s = &self.spss[sps_id];
            (s.num_ref_frames, s.log2_max_frame_num, s.total_mb_count, s.frame_mbs_only_flag, s.mb_width, s.mb_height, s.poc_type, s.log2_max_poc_lsb, s.delta_pic_order_always_zero_flag, s.chroma_array_type)
        };

        sh.pps_id = pps_id as i32;
        sh.sps_id = pps_sps_id;

        if s_num_ref_frames == 0 && slice_type != I_SLICE && slice_type != SI_SLICE {
            return Err(err_sh(ERR_INFO_INVALID_SLICE_TYPE));
        }

        let idr_flag = nal_type == NAL_UNIT_CODED_SLICE_IDR;
        sh.idr_flag = idr_flag;

        if s_log2_max_frame_num == 0 {
            return Err(err_sh(ERR_INFO_NO_PARAM_SETS));
        }
        if (sh.first_mb_in_slice as u32) > s_total_mb.wrapping_sub(1) {
            return Err(err_sh(ERR_INFO_INVALID_FIRST_MB_IN_SLICE));
        }
        sh.frame_num = br.get_bits(s_log2_max_frame_num)? as i32;

        sh.field_pic_flag = false;
        sh.bottom_field_flag = false;
        if !s_frame_mbs_only {
            return Err(err_sh(ERR_INFO_UNSUPPORTED_MBAFF));
        }
        sh.mb_width = s_mb_w as i32;
        sh.mb_height = (s_mb_h as i32) / (1 + i32::from(sh.field_pic_flag));

        if idr_flag {
            if sh.frame_num != 0 {
                return Err(err_sh(ERR_INFO_INVALID_FRAME_NUM));
            }
            let code = br.get_ue()?; // idr_pic_id
            if code > 65535 {
                return Err(err_sh(ERR_INFO_INVALID_IDR_PIC_ID));
            }
            sh.idr_pic_id = code as u16;
        }

        sh.delta_pic_order_cnt_bottom = 0;
        sh.delta_pic_order_cnt = [0, 0];
        if s_poc_type == 0 {
            let lsb_raw = br.get_bits(s_log2_poc_lsb as u32)?; // pic_order_cnt_lsb
            let max_poc_lsb = 1i32 << s_log2_poc_lsb;
            sh.pic_order_cnt_lsb = lsb_raw as i32;
            if pic_order_present && !sh.field_pic_flag {
                sh.delta_pic_order_cnt_bottom = br.get_se()?;
            }
            let poc_lsb = sh.pic_order_cnt_lsb;
            if sh.idr_flag || nal_type == NAL_UNIT_CODED_SLICE_IDR {
                self.last_dec_pic.prev_pic_order_cnt_msb = 0;
                self.last_dec_pic.prev_pic_order_cnt_lsb = 0;
            }
            let prev_lsb = self.last_dec_pic.prev_pic_order_cnt_lsb;
            let prev_msb = self.last_dec_pic.prev_pic_order_cnt_msb;
            let poc_msb = if poc_lsb < prev_lsb && prev_lsb.wrapping_sub(poc_lsb) >= max_poc_lsb / 2 {
                prev_msb.wrapping_add(max_poc_lsb)
            } else if poc_lsb > prev_lsb && poc_lsb.wrapping_sub(prev_lsb) > max_poc_lsb / 2 {
                prev_msb.wrapping_sub(max_poc_lsb)
            } else {
                prev_msb
            };
            sh.pic_order_cnt_lsb = poc_msb.wrapping_add(poc_lsb);
            if pic_order_present && !sh.field_pic_flag {
                sh.pic_order_cnt_lsb = sh.pic_order_cnt_lsb.wrapping_add(sh.delta_pic_order_cnt_bottom);
            }
            if nal.header.nal_ref_idc != 0 {
                self.last_dec_pic.prev_pic_order_cnt_lsb = poc_lsb;
                self.last_dec_pic.prev_pic_order_cnt_msb = poc_msb;
            }
        } else if s_poc_type == 1 && !s_delta_zero {
            sh.delta_pic_order_cnt[0] = br.get_se()?;
            if pic_order_present && !sh.field_pic_flag {
                sh.delta_pic_order_cnt[1] = br.get_se()?;
            }
        }
        sh.redundant_pic_cnt = 0;
        if redundant_present {
            let code = br.get_ue()?;
            if code > 127 {
                return Err(err_sh(ERR_INFO_INVALID_REDUNDANT_PIC_CNT));
            }
            sh.redundant_pic_cnt = code as i32;
            if sh.redundant_pic_cnt > 0 {
                return Err(err_sh(ERR_INFO_INVALID_REDUNDANT_PIC_CNT));
            }
        }

        if slice_type == B_SLICE {
            sh.direct_spatial_mv_pred_flag = br.get_one_bit()? as i32;
        }

        sh.ref_count[0] = ref_l0 as i32;
        sh.ref_count[1] = ref_l1 as i32;
        if slice_type == P_SLICE || slice_type == B_SLICE {
            sh.num_ref_idx_active_override_flag = br.get_one_bit()? != 0;
            if sh.num_ref_idx_active_override_flag {
                let code = br.get_ue()?;
                if code > 15 {
                    return Err(err_sh(ERR_INFO_INVALID_NUM_REF_IDX_L0_ACTIVE_MINUS1));
                }
                sh.ref_count[0] = 1 + code as i32;
                if slice_type == B_SLICE {
                    let code = br.get_ue()?;
                    if code > 15 {
                        return Err(err_sh(ERR_INFO_INVALID_NUM_REF_IDX_L1_ACTIVE_MINUS1));
                    }
                    sh.ref_count[1] = 1 + code as i32;
                }
            }
        }
        if sh.ref_count[0] > MAX_REF_PIC_COUNT as i32 || sh.ref_count[1] > MAX_REF_PIC_COUNT as i32 {
            return Err(err_sh(ERR_INFO_REF_COUNT_OVERFLOW));
        }

        parse_ref_pic_list_reordering(br, &mut sh, s_log2_max_frame_num)?;

        if (weighted_pred && slice_type == P_SLICE) || (weighted_bipred_idc == 1 && slice_type == B_SLICE) {
            parse_pred_weighted_table_impl(br, &mut sh, s_chroma_array_type)?;
        }

        if nal.header.nal_ref_idc != 0 {
            let mut mmco5 = false;
            let r = parse_dec_ref_pic_marking_impl(br, &mut sh, s_log2_max_frame_num, s_num_ref_frames, idr_flag, &mut mmco5);
            if mmco5 {
                // 원본: pLastDecPicInfo 의 이전 POC 와 pCtx->pSliceHeader(복원 중인 슬라이스 머리) 의 POC 를 지움
                self.last_dec_pic.prev_pic_order_cnt_lsb = 0;
                self.last_dec_pic.prev_pic_order_cnt_msb = 0;
                self.dq.sh.pic_order_cnt_lsb = 0;
            }
            r?;
        }

        if entropy {
            if slice_type != I_SLICE && slice_type != SI_SLICE {
                let code = br.get_ue()?;
                if code > 2 {
                    return Err(ERR_INFO_INVALID_CABAC_INIT_IDC);
                }
                sh.cabac_init_idc = code as i32;
            } else {
                sh.cabac_init_idc = 0;
            }
        }

        sh.slice_qp_delta = br.get_se()?;
        sh.slice_qp = pic_init_qp.wrapping_add(sh.slice_qp_delta);
        if sh.slice_qp < 0 || sh.slice_qp > 51 {
            return Err(err_sh(ERR_INFO_INVALID_QP));
        }

        if slice_type == SP_SLICE || slice_type == SI_SLICE {
            return Err(err_sh(ERR_INFO_UNSUPPORTED_SPSI));
        }

        sh.disable_deblocking_filter_idc = 0;
        sh.slice_alpha_c0_offset = 0;
        sh.slice_beta_offset = 0;
        if deblock_ctrl {
            let code = br.get_ue()?;
            sh.disable_deblocking_filter_idc = code;
            if code > 6 {
                return Err(err_sh(ERR_INFO_INVALID_DBLOCKING_IDC));
            }
            if code != 1 {
                sh.slice_alpha_c0_offset = br.get_se()?.wrapping_mul(2);
                if !(-12..=12).contains(&sh.slice_alpha_c0_offset) {
                    return Err(err_sh(ERR_INFO_INVALID_SLICE_ALPHA_C0_OFFSET_DIV2));
                }
                sh.slice_beta_offset = br.get_se()?.wrapping_mul(2);
                if !(-12..=12).contains(&sh.slice_beta_offset) {
                    return Err(err_sh(ERR_INFO_INVALID_SLICE_BETA_OFFSET_DIV2));
                }
            }
        }
        // `bSgChangeCycleInvolved` (슬라이스 그룹 맵 종류 3~5) 는 PPS 가 종류 0·1 만 받으므로 일어나지 않는다.
        Ok(sh)
    }

    /// 원본 `CheckAccessUnitBoundary` (au_parser.cpp:509): 새 NAL(`cur`)이 새 접근 단위의 시작이면 true. 원본 인자 순서는 (cur, last) 이나 여기서는 (last, cur).
    /// `sps` = `cur` 가 쓰는 SPS (보관 영역 값).
    pub fn check_access_unit_boundary(&self, last: &NalUnit, cur: &NalUnit, sps: &Sps) -> bool {
        let lh = &last.header;
        let ch = &cur.header;
        let ls = &last.sh;
        let cs = &cur.sh;
        if ch.dependency_id == 0 && self.sps_ctx.active_sps.is_some_and(|a| i32::from(a) != sps.sps_id) {
            return true; // 활성 SPS 가 바뀜: 새 시퀀스가 시작되니 현재 AU 는 준비된 것
        }
        if lh.temporal_id != ch.temporal_id {
            return true;
        }
        if ls.frame_num != cs.frame_num {
            return true;
        }
        if ls.redundant_pic_cnt > cs.redundant_pic_cnt {
            return true;
        }
        if lh.dependency_id > ch.dependency_id {
            return true;
        }
        if lh.dependency_id == ch.dependency_id && ls.pps_id != cs.pps_id {
            return true;
        }
        if ls.field_pic_flag != cs.field_pic_flag {
            return true;
        }
        if ls.bottom_field_flag != cs.bottom_field_flag {
            return true;
        }
        if (lh.header.nal_ref_idc != 0) != (ch.header.nal_ref_idc != 0) {
            return true;
        }
        if lh.idr_flag != ch.idr_flag {
            return true;
        }
        if ch.idr_flag && ls.idr_pic_id != cs.idr_pic_id {
            return true;
        }
        if sps.poc_type == 0 {
            if ls.pic_order_cnt_lsb != cs.pic_order_cnt_lsb {
                return true;
            }
            if ls.delta_pic_order_cnt_bottom != cs.delta_pic_order_cnt_bottom {
                return true;
            }
        } else if sps.poc_type == 1 {
            if ls.delta_pic_order_cnt[0] != cs.delta_pic_order_cnt[0] {
                return true;
            }
            if ls.delta_pic_order_cnt[1] != cs.delta_pic_order_cnt[1] {
                return true;
            }
        }
        false
    }

    /// 원본 `CheckAccessUnitBoundaryExt` (au_parser.cpp:451): 이전 그림의 마지막 NAL/슬라이스 머리(`last_*`, `Dec::last_dec_pic`)와 새 NAL 비교 — dcore 의 `CheckAndFinishLastPic` 이 쓴다.
    /// 마지막에 두 PPS·두 SPS 의 **보관 영역 내용**을 비교하는 `memcmp` 가 있다 (번호가 같아도 내용이 덮어쓰여 다르면 참).
    pub fn check_access_unit_boundary_ext(&self, last_ext: &NalUnitHeaderExt, cur_ext: &NalUnitHeaderExt, last_sh: &SliceHeader, cur_sh: &SliceHeader) -> bool {
        let sid = (cur_sh.sps_id.max(0) as usize).min(self.spss.len().saturating_sub(1));
        let sps = &self.spss[sid];
        if last_ext.temporal_id != cur_ext.temporal_id {
            return true;
        }
        if last_sh.redundant_pic_cnt > cur_sh.redundant_pic_cnt {
            return true;
        }
        if last_ext.dependency_id > cur_ext.dependency_id {
            return true;
        }
        if last_ext.quality_id > cur_ext.quality_id {
            return true;
        }
        if last_sh.frame_num != cur_sh.frame_num {
            return true;
        }
        if last_sh.pps_id != cur_sh.pps_id {
            return true;
        }
        if last_sh.sps_id != cur_sh.sps_id {
            return true;
        }
        if last_sh.field_pic_flag != cur_sh.field_pic_flag {
            return true;
        }
        if last_sh.bottom_field_flag != cur_sh.bottom_field_flag {
            return true;
        }
        if (last_ext.header.nal_ref_idc != 0) != (cur_ext.header.nal_ref_idc != 0) {
            return true;
        }
        if last_ext.idr_flag != cur_ext.idr_flag {
            return true;
        }
        if cur_ext.idr_flag && last_sh.idr_pic_id != cur_sh.idr_pic_id {
            return true;
        }
        if sps.poc_type == 0 {
            if last_sh.pic_order_cnt_lsb != cur_sh.pic_order_cnt_lsb {
                return true;
            }
            if last_sh.delta_pic_order_cnt_bottom != cur_sh.delta_pic_order_cnt_bottom {
                return true;
            }
        } else if sps.poc_type == 1 {
            if last_sh.delta_pic_order_cnt[0] != cur_sh.delta_pic_order_cnt[0] {
                return true;
            }
            if last_sh.delta_pic_order_cnt[1] != cur_sh.delta_pic_order_cnt[1] {
                return true;
            }
        }
        let lp = self.ppss.get(last_sh.pps_id.max(0) as usize);
        let cp = self.ppss.get(cur_sh.pps_id.max(0) as usize);
        let pps_same = match (lp, cp) {
            (Some(a), Some(b)) => pps_eq(a, b),
            _ => true,
        };
        let ls = self.spss.get(last_sh.sps_id.max(0) as usize);
        let sps_same = match ls {
            Some(a) => sps_eq(a, sps),
            None => true,
        };
        !pps_same || !sps_same
    }

    /// 원본 `CheckNextAuNewSeq` (au_parser.cpp:565)
    pub fn check_next_au_new_seq(&self, cur: &NalUnit, sps: &Sps) -> bool {
        if cur.header.dependency_id == 0 && self.sps_ctx.active_sps.is_some_and(|a| i32::from(a) != sps.sps_id) {
            return true;
        }
        cur.header.idr_flag
    }

    /// 원본 `WelsCalcDeqCoeffScalingList` (decode_slice.cpp:1486): 활성 PPS/SPS 의 스케일링 리스트로 `self.dequant` (배치는 모듈 머리말) 를 만든다.
    /// 스케일링 리스트가 없으면 `use_scaling_list = false` (호출 쪽이 `tables::DEQUANT_COEFF*` 를 직접 씀). 원본처럼 `q` 는 0..51 (51 은 안 채움).
    pub fn calc_deq_coeff_scaling_list(&mut self) -> R<()> {
        if self.sps.seq_scaling_matrix_present_flag || self.pps.pic_scaling_matrix_present_flag {
            self.params.use_scaling_list = true;
            if !self.params.dequant_coeff_4x4_init || self.params.dequant_coeff_pps_id != self.pps.pps_id {
                if self.dequant.len() < 6 * 52 * 16 + 6 * 52 * 64 {
                    return Err(ERR_INFO_OUT_OF_MEMORY);
                }
                let use_pps = self.pps.pic_scaling_matrix_present_flag;
                for i in 0..6 {
                    for q in 0..51 {
                        for x in 0..16 {
                            let l = if use_pps { self.pps.scaling_list_4x4[i][x] } else { self.sps.scaling_list_4x4[i][x] };
                            self.dequant[(i * 52 + q) * 16 + x] = (u32::from(l) * u32::from(DEQUANT_COEFF[q][x & 7])) as u16;
                        }
                        for y in 0..64 {
                            let l = if use_pps { self.pps.scaling_list_8x8.0[i][y] } else { self.sps.scaling_list_8x8.0[i][y] };
                            self.dequant[6 * 52 * 16 + (i * 52 + q) * 64 + y] = (u32::from(l) * u32::from(MATRIX_V[q % 6][y / 8][y % 8])) as u16;
                        }
                    }
                }
                self.params.dequant_coeff_4x4_init = true;
                self.params.dequant_coeff_pps_id = self.pps.pps_id;
            }
        } else {
            self.params.use_scaling_list = false;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 단독 시험: 원본 C 함수(`tools/oh_ref/unit_params_ref.cpp`)가 같은 NAL 열을 해석한 상태 덤프(`testdata/video/oh/unit_params.txt`)와 줄 단위로 비교한다.
// NAL 열(`unit_params.bin`)은 oh 시험 스트림 20개의 NAL(슬라이스는 앞 64바이트만) + 합성 SPS/PPS/슬라이스 머리 + 비트 뒤집기·잘림 변형. 만드는 법: `tools/oh_ref/gen_params_ref.sh`.
// 구동 순서는 `WelsDecodeBs` 의 NAL 한 개 처리와 같다 (C 쪽 파일 머리말 참고): 접근 단위를 끝낼 때의 활성 SPS 갱신·`DecodeFinishUpdate` 를 아래 `finish_au`/`finish_update` 가 흉내 낸다.
// ---------------------------------------------------------------------------------------------------------------------

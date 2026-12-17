// made in Kim.T.W. 수정일 : 2026-11-28
//! OpenH264 해독기 공용 자료구조 — 모든 모듈이 같이 쓴다.
//! 원본: decoder/core/inc/{decoder_context,slice,parameter_sets,dec_frame,picture,mb_cache,nalu,wels_common_basis,wels_const}.h,
//! common/inc/{wels_common_defs,wels_const_common}.h, decoder/plus/inc/welsDecoderExt.h (SBufferInfo·SPictInfo 등).
//!
//! ## 약속 (구현 에이전트가 지킬 것)
//! - 필드 이름 = 원본 이름의 영어 snake_case (헝가리안 접두 `i`·`ui`·`p`·`b`·`e` 제거). 원본 이름은 문서 주석에.
//! - 원본의 **포인터는 인덱스/오프셋**으로: 그림 = `Option<u8>` (`Dec::pics` 안 번호), 화면 점 = `Dec::pix` 안 `usize` 오프셋,
//!   SPS/PPS = `Dec::spss`/`ppss` 안 번호(활성 사본은 `Dec::sps`/`pps`).
//! - SVC 확장(`SSliceHeaderExt` 의 Ext 필드, 접두 NAL, 부분집합 SPS, 계층 DQ) 필드는 옮기지 않았다 (AVC 해독에는 늘 기본값). 필요해지면 추가.
//! - **이 파일 수정 규칙**: 필드 *추가*만, 작은 Edit 로 (여럿이 동시에 같은 파일을 고치므로 통째 덮어쓰기 금지). 이름 바꾸기·삭제는 설계자에게 알린 뒤.
//!   모듈 전용 상태는 이 파일이 아니라 각 모듈 파일의 `XxxState` 구조체에 둔다 (`Dec` 안에 이미 자리가 있음).
//! - 큰 배열(>32 원소)을 가진 구조체는 `Default` 파생이 안 되므로 아래 `Arr*` 감싸개를 쓴다.

use super::cabac::CabacState;
use super::cavlc::CavlcState;
use super::dcore::CoreState;
use super::deblock::DeblockState;
use super::inter::InterState;
use super::intra::IntraState;
use super::mb::MbState;
use super::params::ParamState;
use super::refs::RefState;

/// 원본 오류 번호(`GENERATE_ERROR_NO` 값, [`super::errors`])를 `Err` 로 나른다. `0`(ERR_NONE)은 `Ok`.
pub type R<T> = Result<T, i32>;

// ---------------------------------------------------------------------------------------------------------------------
// 상수 (wels_const.h, wels_const_common.h, wels_common_defs.h)
// ---------------------------------------------------------------------------------------------------------------------
pub const MAX_REF_PIC_COUNT: usize = 16;
/// 짧은+긴 참조 최대 + 순서 바꾸기용 1
pub const MAX_DPB_COUNT: usize = 17;
pub const MAX_MMCO_COUNT: usize = 66;
pub const MAX_SPS_COUNT: usize = 32;
pub const MAX_PPS_COUNT: usize = 256;
pub const MAX_SLICEGROUP_IDS: usize = 8;
pub const MB_BLOCK4X4_NUM: usize = 16;
pub const MB_PARTITION_SIZE: usize = 4;
pub const MB_SUB_PARTITION_SIZE: usize = 4;
/// 256 + 8*8*2 = 한 MB 의 계수 (휘도 256 + 색차 2*64)
pub const MB_COEFF_LIST_SIZE: usize = 384;
pub const LIST_0: usize = 0;
pub const LIST_1: usize = 1;
pub const LIST_A: usize = 2;
pub const MV_X: usize = 0;
pub const MV_Y: usize = 1;
pub const MV_A: usize = 2;
pub const WELS_QP_MAX: i32 = 51;
pub const WELS_CONTEXT_COUNT: usize = 460;
/// 그림 둘레 늘이기 (expand_pic.h `PADDING_LENGTH`/`CHROMA_PADDING_LENGTH`)
pub const PADDING_LENGTH: usize = 32;
pub const CHROMA_PADDING_LENGTH: usize = 16;
/// pic_queue.h `PICTURE_RESOLUTION_ALIGNMENT`
pub const PICTURE_RESOLUTION_ALIGNMENT: usize = 32;
/// 그림 대기열 최대 = `MAX_REF_PIC_COUNT + 2` (원본 `GetTargetRefListSize`: `num_ref_frames + 2`)
pub const PIC_QUEUE_MAX: usize = MAX_REF_PIC_COUNT + 2;
/// AU(접근 단위) 안 NAL 칸 수. 9.0.23 은 NAL 하나씩 넣으므로 실제로는 1~2 면 충분 (원본은 32, 늘어남).
pub const AU_CAP: usize = 32;
/// 원본 `IMinInt32` (POC 없음 표시)
pub const IMIN_INT32: i32 = -0x7FFF_FFFF;
// `SPS_MAX_NUM_REF_FRAMES_MAX` 등 상한은 params.rs 담당이 필요한 것만 추가

// NAL 종류 (EWelsNalUnitType, wels_common_defs.h)
pub const NAL_UNIT_UNSPEC_0: u8 = 0;
pub const NAL_UNIT_CODED_SLICE: u8 = 1;
pub const NAL_UNIT_CODED_SLICE_DPA: u8 = 2;
pub const NAL_UNIT_CODED_SLICE_DPB: u8 = 3;
pub const NAL_UNIT_CODED_SLICE_DPC: u8 = 4;
pub const NAL_UNIT_CODED_SLICE_IDR: u8 = 5;
pub const NAL_UNIT_SEI: u8 = 6;
pub const NAL_UNIT_SPS: u8 = 7;
pub const NAL_UNIT_PPS: u8 = 8;
pub const NAL_UNIT_AU_DELIMITER: u8 = 9;
pub const NAL_UNIT_END_OF_SEQ: u8 = 10;
pub const NAL_UNIT_END_OF_STREAM: u8 = 11;
pub const NAL_UNIT_FILLER_DATA: u8 = 12;
pub const NAL_UNIT_SPS_EXT: u8 = 13;
pub const NAL_UNIT_PREFIX: u8 = 14;
pub const NAL_UNIT_SUBSET_SPS: u8 = 15;
pub const NAL_UNIT_CODED_SLICE_EXT: u8 = 20;

// 슬라이스 종류 (EWelsSliceType)
pub const P_SLICE: u8 = 0;
pub const B_SLICE: u8 = 1;
pub const I_SLICE: u8 = 2;
pub const SP_SLICE: u8 = 3;
pub const SI_SLICE: u8 = 4;
pub const UNKNOWN_SLICE: u8 = 5;

// MMCO (EMmcoCode)
pub const MMCO_END: u32 = 0;
pub const MMCO_SHORT2UNUSED: u32 = 1;
pub const MMCO_LONG2UNUSED: u32 = 2;
pub const MMCO_SHORT2LONG: u32 = 3;
pub const MMCO_SET_MAX_LONG: u32 = 4;
pub const MMCO_RESET: u32 = 5;
pub const MMCO_LONG: u32 = 6;

// MB 종류 비트 (MB_TYPE_*)
pub const MB_TYPE_INTRA4X4: u32 = 0x0000_0001;
pub const MB_TYPE_INTRA16X16: u32 = 0x0000_0002;
pub const MB_TYPE_INTRA8X8: u32 = 0x0000_0004;
pub const MB_TYPE_16X16: u32 = 0x0000_0008;
pub const MB_TYPE_16X8: u32 = 0x0000_0010;
pub const MB_TYPE_8X16: u32 = 0x0000_0020;
pub const MB_TYPE_8X8: u32 = 0x0000_0040;
pub const MB_TYPE_8X8_REF0: u32 = 0x0000_0080;
pub const MB_TYPE_SKIP: u32 = 0x0000_0100;
pub const MB_TYPE_INTRA_PCM: u32 = 0x0000_0200;
pub const MB_TYPE_INTRA_BL: u32 = 0x0000_0400;
pub const MB_TYPE_DIRECT: u32 = 0x0000_0800;
pub const MB_TYPE_P0L0: u32 = 0x0000_1000;
pub const MB_TYPE_P1L0: u32 = 0x0000_2000;
pub const MB_TYPE_P0L1: u32 = 0x0000_4000;
pub const MB_TYPE_P1L1: u32 = 0x0000_8000;
pub const MB_TYPE_L0: u32 = MB_TYPE_P0L0 | MB_TYPE_P1L0;
pub const MB_TYPE_L1: u32 = MB_TYPE_P0L1 | MB_TYPE_P1L1;
pub const SUB_MB_TYPE_8X8: u32 = 0x0000_0001;
pub const SUB_MB_TYPE_8X4: u32 = 0x0000_0002;
pub const SUB_MB_TYPE_4X8: u32 = 0x0000_0004;
pub const SUB_MB_TYPE_4X4: u32 = 0x0000_0008;
pub const MB_TYPE_INTRA: u32 = MB_TYPE_INTRA4X4 | MB_TYPE_INTRA16X16 | MB_TYPE_INTRA8X8 | MB_TYPE_INTRA_PCM;
pub const MB_TYPE_INTER: u32 = MB_TYPE_16X16 | MB_TYPE_16X8 | MB_TYPE_8X16 | MB_TYPE_8X8 | MB_TYPE_8X8_REF0 | MB_TYPE_SKIP | MB_TYPE_DIRECT;

/// `IS_INTRA(type)`
#[inline]
pub fn is_intra(t: u32) -> bool {
    t & MB_TYPE_INTRA != 0
}
/// `IS_INTER(type)`
#[inline]
pub fn is_inter(t: u32) -> bool {
    t & MB_TYPE_INTER != 0
}
/// `IS_SKIP(type)`
#[inline]
pub fn is_skip(t: u32) -> bool {
    t & MB_TYPE_SKIP != 0
}
/// `IS_DIRECT(type)`
#[inline]
pub fn is_direct(t: u32) -> bool {
    t & MB_TYPE_DIRECT != 0
}
/// `IS_DIR(a, part, list)`
#[inline]
pub fn is_dir(a: u32, part: usize, list: usize) -> bool {
    a & (MB_TYPE_P0L0 << (part + 2 * list)) != 0
}

// 참조 번호의 특수값
pub const REF_NOT_AVAIL: i8 = -2;
pub const REF_NOT_IN_LIST: i8 = -1;

// 화면 안 예측 모드 (I4_PRED_*, I16_PRED_*, C_PRED_*)
pub const I16_PRED_V: i8 = 0;
pub const I16_PRED_H: i8 = 1;
pub const I16_PRED_DC: i8 = 2;
pub const I16_PRED_P: i8 = 3;
pub const I16_PRED_DC_L: i8 = 4;
pub const I16_PRED_DC_T: i8 = 5;
pub const I16_PRED_DC_128: i8 = 6;
pub const I4_PRED_V: i8 = 0;
pub const I4_PRED_H: i8 = 1;
pub const I4_PRED_DC: i8 = 2;
pub const I4_PRED_DDL: i8 = 3;
pub const I4_PRED_DDR: i8 = 4;
pub const I4_PRED_VR: i8 = 5;
pub const I4_PRED_HD: i8 = 6;
pub const I4_PRED_VL: i8 = 7;
pub const I4_PRED_HU: i8 = 8;
pub const I4_PRED_DC_L: i8 = 9;
pub const I4_PRED_DC_T: i8 = 10;
pub const I4_PRED_DC_128: i8 = 11;
pub const I4_PRED_DDL_TOP: i8 = 12;
pub const I4_PRED_VL_TOP: i8 = 13;
pub const C_PRED_DC: i8 = 0;
pub const C_PRED_H: i8 = 1;
pub const C_PRED_V: i8 = 2;
pub const C_PRED_P: i8 = 3;
pub const C_PRED_DC_L: i8 = 4;
pub const C_PRED_DC_T: i8 = 5;
pub const C_PRED_DC_128: i8 = 6;

// ---------------------------------------------------------------------------------------------------------------------
// 큰 배열 감싸개 (Default 파생용)
// ---------------------------------------------------------------------------------------------------------------------
/// `[i8; 256]` (SPS `iOffsetForRefFrame[256]`)
#[derive(Clone, Copy)]
pub struct Arr256I8(pub [i8; 256]);
impl Default for Arr256I8 {
    fn default() -> Self {
        Self([0; 256])
    }
}
/// `[[u8; 64]; 6]` (8x8 스케일링 리스트 `iScalingList8x8[6][64]`)
#[derive(Clone, Copy)]
pub struct Arr6x64U8(pub [[u8; 64]; 6]);
impl Default for Arr6x64U8 {
    fn default() -> Self {
        Self([[0; 64]; 6])
    }
}
/// `[MmcoOp; 66]` (`sMmcoRef[MAX_MMCO_COUNT]`)
#[derive(Clone, Copy)]
pub struct MmcoList(pub [MmcoOp; MAX_MMCO_COUNT]);
impl Default for MmcoList {
    fn default() -> Self {
        Self([MmcoOp::default(); MAX_MMCO_COUNT])
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 파라미터 세트 (parameter_sets.h)
// ---------------------------------------------------------------------------------------------------------------------
/// `SPosOffset` (자르기)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PosOffset {
    pub left_offset: i32,
    pub top_offset: i32,
    pub right_offset: i32,
    pub bottom_offset: i32,
}

/// `SVui`
#[derive(Clone, Copy, Default)]
pub struct Vui {
    pub aspect_ratio_info_present_flag: bool,
    pub aspect_ratio_idc: u32,
    pub sar_width: u32,
    pub sar_height: u32,
    pub overscan_info_present_flag: bool,
    pub overscan_appropriate_flag: bool,
    pub video_signal_type_present_flag: bool,
    pub video_format: u8,
    pub video_full_range_flag: bool,
    pub colour_descrip_present_flag: bool,
    pub colour_primaries: u8,
    pub transfer_characteristics: u8,
    pub matrix_coeffs: u8,
    pub chroma_loc_info_present_flag: bool,
    pub chroma_sample_loc_type_top_field: u32,
    pub chroma_sample_loc_type_bottom_field: u32,
    pub timing_info_present_flag: bool,
    pub num_units_in_tick: u32,
    pub time_scale: u32,
    pub fixed_frame_rate_flag: bool,
    pub nal_hrd_param_present_flag: bool,
    pub vcl_hrd_param_present_flag: bool,
    pub pic_struct_present_flag: bool,
    pub bitstream_restriction_flag: bool,
    pub motion_vectors_over_pic_boundaries_flag: bool,
    pub max_bytes_per_pic_denom: u32,
    pub max_bits_per_mb_denom: u32,
    pub log2_max_mv_length_horizontal: u32,
    pub log2_max_mv_length_vertical: u32,
    pub max_num_reorder_frames: u32,
    pub max_dec_frame_buffering: u32,
}

/// `SSps`
#[derive(Clone, Copy, Default)]
pub struct Sps {
    pub sps_id: i32,
    pub mb_width: u32,
    pub mb_height: u32,
    /// `uiTotalMbCount`
    pub total_mb_count: u32,
    pub log2_max_frame_num: u32,
    pub poc_type: u32,
    pub log2_max_poc_lsb: i32,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom_field: i32,
    pub num_ref_frames_in_poc_cycle: i32,
    pub offset_for_ref_frame: Arr256I8,
    pub num_ref_frames: i32,
    pub frame_crop: PosOffset,
    pub profile_idc: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u8,
    pub chroma_array_type: u8,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    pub delta_pic_order_always_zero_flag: bool,
    pub gaps_in_frame_num_value_allowed_flag: bool,
    pub frame_mbs_only_flag: bool,
    pub mbaff_flag: bool,
    pub direct_8x8_inference_flag: bool,
    pub frame_cropping_flag: bool,
    pub vui_param_present_flag: bool,
    pub constraint_set0_flag: bool,
    pub constraint_set1_flag: bool,
    pub constraint_set2_flag: bool,
    pub constraint_set3_flag: bool,
    pub separate_color_plane_flag: bool,
    pub qpprime_y_zero_transform_bypass_flag: bool,
    pub seq_scaling_matrix_present_flag: bool,
    pub seq_scaling_list_present_flag: [bool; 12],
    pub scaling_list_4x4: [[u8; 16]; 6],
    pub scaling_list_8x8: Arr6x64U8,
    pub vui: Vui,
    /// `pSLevelLimits` = `tables::LEVEL_LIMITS` 안 번호 (없으면 `None`)
    pub level_limits_idx: Option<u8>,
}

/// `SPps`
#[derive(Clone, Copy, Default)]
pub struct Pps {
    pub sps_id: i32,
    pub pps_id: i32,
    pub num_slice_groups: u32,
    pub slice_group_map_type: u32,
    pub run_length: [u32; MAX_SLICEGROUP_IDS],
    pub top_left: [u32; MAX_SLICEGROUP_IDS],
    pub bottom_right: [u32; MAX_SLICEGROUP_IDS],
    pub slice_group_change_rate: u32,
    pub pic_size_in_map_units: u32,
    pub slice_group_id: [u32; MAX_SLICEGROUP_IDS],
    pub num_ref_idx_l0_active: u32,
    pub num_ref_idx_l1_active: u32,
    pub pic_init_qp: i32,
    pub pic_init_qs: i32,
    pub chroma_qp_index_offset: [i32; 2],
    pub entropy_coding_mode_flag: bool,
    pub pic_order_present_flag: bool,
    pub slice_group_change_direction_flag: bool,
    pub deblocking_filter_control_present_flag: bool,
    /// `bConstainedIntraPredFlag` (원본 철자 그대로 constained)
    pub constrained_intra_pred_flag: bool,
    pub redundant_pic_cnt_present_flag: bool,
    pub weighted_pred_flag: bool,
    pub weighted_bipred_idc: u8,
    pub transform_8x8_mode_flag: bool,
    pub pic_scaling_matrix_present_flag: bool,
    pub pic_scaling_list_present_flag: [bool; 12],
    pub scaling_list_4x4: [[u8; 16]; 6],
    pub scaling_list_8x8: Arr6x64U8,
    pub second_chroma_qp_index_offset: i32,
}

// ---------------------------------------------------------------------------------------------------------------------
// NAL·슬라이스 머리 (nalu.h, slice.h, wels_common_defs.h)
// ---------------------------------------------------------------------------------------------------------------------
/// `SNalUnitHeader`
#[derive(Clone, Copy, Default, Debug)]
pub struct NalUnitHeader {
    pub forbidden_zero_bit: u8,
    pub nal_ref_idc: u8,
    pub nal_unit_type: u8,
}

/// `SNalUnitHeaderExt` (AVC 에서는 나머지 SVC 필드가 기본값이므로 `idr_flag` 와 `layer_dq_id`·`temporal_id` 정도만 의미)
#[derive(Clone, Copy, Default, Debug)]
pub struct NalUnitHeaderExt {
    pub header: NalUnitHeader,
    pub idr_flag: bool,
    pub priority_id: u8,
    pub no_inter_layer_pred_flag: i8,
    pub dependency_id: u8,
    pub quality_id: u8,
    pub temporal_id: u8,
    pub use_ref_base_pic_flag: bool,
    pub discardable_flag: bool,
    pub output_flag: bool,
    pub layer_dq_id: u8,
    pub nal_ext_flag: bool,
}

/// `SRefPicListReorderSyn::sReorderingSyn[i]`
#[derive(Clone, Copy, Default)]
pub struct ReorderEntry {
    pub abs_diff_pic_num_minus1: u32,
    pub long_term_pic_num: u16,
    pub reordering_of_pic_nums_idc: u16,
}

/// `SRefPicListReorderSyn` (참조 목록 재배열)
#[derive(Clone, Copy, Default)]
pub struct RefPicListReorderSyn {
    pub reordering: [[ReorderEntry; MAX_REF_PIC_COUNT + 1]; LIST_A],
    pub ref_pic_list_reordering_flag: [bool; LIST_A],
}

/// `SPredWeightTabSyntax::sPredList[i]`
#[derive(Clone, Copy, Default)]
pub struct PredList {
    pub luma_weight: [i32; MAX_REF_PIC_COUNT],
    pub luma_offset: [i32; MAX_REF_PIC_COUNT],
    pub chroma_weight: [[i32; 2]; MAX_REF_PIC_COUNT],
    pub chroma_offset: [[i32; 2]; MAX_REF_PIC_COUNT],
    pub luma_weight_flag: bool,
    pub chroma_weight_flag: bool,
}

/// `SPredWeightTabSyn` (가중 예측 표 + 암시 가중치)
#[derive(Clone, Copy, Default)]
pub struct PredWeightTab {
    pub luma_log2_weight_denom: u32,
    pub chroma_log2_weight_denom: u32,
    pub pred_list: [PredList; LIST_A],
    pub implicit_weight: [[i32; MAX_REF_PIC_COUNT]; MAX_REF_PIC_COUNT],
}

/// `SRefPicMarking::sMmcoRef[i]`
#[derive(Clone, Copy, Default)]
pub struct MmcoOp {
    pub mmco_type: u32,
    pub short_frame_num: i32,
    pub diff_of_pic_num: i32,
    pub long_term_pic_num: u32,
    pub long_term_frame_idx: i32,
    pub max_long_term_frame_idx: i32,
}

/// `SRefPicMarking`
#[derive(Clone, Copy, Default)]
pub struct RefPicMarking {
    pub mmco: MmcoList,
    pub no_output_of_prior_pics_flag: bool,
    pub long_term_ref_flag: bool,
    pub adaptive_ref_pic_marking_mode_flag: bool,
}

/// `SSliceHeader` (+ `SSliceHeaderExt` 의 AVC 에서 의미 있는 부분 없음)
#[derive(Clone, Copy, Default)]
pub struct SliceHeader {
    pub first_mb_in_slice: i32,
    pub frame_num: i32,
    pub pic_order_cnt_lsb: i32,
    pub delta_pic_order_cnt_bottom: i32,
    pub delta_pic_order_cnt: [i32; 2],
    pub redundant_pic_cnt: i32,
    /// 0 = 시간 직접, 1 = 공간 직접
    pub direct_spatial_mv_pred_flag: i32,
    /// `uiRefCount[LIST_A]`
    pub ref_count: [i32; LIST_A],
    pub slice_qp_delta: i32,
    pub slice_qp: i32,
    pub slice_qs_delta: i32,
    pub disable_deblocking_filter_idc: u32,
    pub slice_alpha_c0_offset: i32,
    pub slice_beta_offset: i32,
    pub slice_group_change_cycle: i32,
    pub sps_id: i32,
    pub pps_id: i32,
    pub idr_flag: bool,
    pub ref_pic_list_reordering: RefPicListReorderSyn,
    pub pred_weight_table: PredWeightTab,
    pub cabac_init_idc: i32,
    pub mb_width: i32,
    pub mb_height: i32,
    pub ref_marking: RefPicMarking,
    pub idr_pic_id: u16,
    pub slice_type: u8,
    pub num_ref_idx_active_override_flag: bool,
    pub field_pic_flag: bool,
    pub bottom_field_flag: bool,
    pub sp_for_switch_flag: bool,
}

// ---------------------------------------------------------------------------------------------------------------------
// 그림 (picture.h, pic_queue.h, decoder_context.h 의 SRefPic)
// ---------------------------------------------------------------------------------------------------------------------
/// 그림 한 장의 MB 별 보존 정보 — 직접 모드·디블로킹이 쓴다 (원본 `SPicture::pMbType/pMv/pRefIndex`)
/// 저장 위치: `Dec::pic_mb[pic_idx * mb_count + mb_xy]` (`refs::Dec::pic_mb_base`)
#[derive(Clone, Copy, Default)]
pub struct PicMb {
    pub mb_type: u32,
    /// `pMv[list][mb][blk4x4 (래스터 아님: 원본 인덱스 그대로)][x,y]`
    pub mv: [[[i16; MV_A]; MB_BLOCK4X4_NUM]; LIST_A],
    pub ref_idx: [[i8; MB_BLOCK4X4_NUM]; LIST_A],
}

/// `SPicture` — 필드는 원본과 같되 포인터 대신 오프셋·번호
#[derive(Clone, Copy, Default)]
pub struct Picture {
    /// `pBuffer[3]` = 평면별 시작 (둘레 포함) `Dec::pix` 안 오프셋
    pub buf_off: [usize; 3],
    /// `pData[3]` = (0,0) 점 위치 오프셋
    pub data_off: [usize; 3],
    /// `iLinesize[3]`
    pub linesize: [i32; 3],
    pub idr_flag: bool,
    pub width_in_pixel: i32,
    pub height_in_pixel: i32,
    pub frame_poc: i32,
    pub used_as_ref: bool,
    pub is_long_ref: bool,
    pub ref_count: i8,
    pub is_complete: bool,
    pub temporal_id: u8,
    pub spatial_id: u8,
    pub quality_id: u8,
    pub frame_num: i32,
    pub frame_wrap_num: i32,
    pub long_term_frame_idx: i32,
    pub long_term_pic_num: u32,
    pub sps_id: i32,
    pub pps_id: i32,
    pub time_stamp: u64,
    pub decoding_time_stamp: u32,
    pub pic_buff_idx: i32,
    pub slice_type: u8,
    pub new_seq_begin: bool,
    pub mb_eced_num: i32,
    pub mb_eced_prop_num: i32,
    pub mb_num: i32,
    /// `pRefPic[LIST_A][17]` = 이 그림을 풀 때 쓴 참조 그림 번호 (직접 모드의 같은 자리 그림)
    pub ref_pic: [[Option<u8>; MAX_DPB_COUNT]; LIST_A],
}

/// `SRefPic` — 참조 목록. 그림은 `Dec::pics` 안 번호
#[derive(Clone, Copy, Default)]
pub struct RefPic {
    pub ref_list: [[Option<u8>; MAX_DPB_COUNT]; LIST_A],
    pub short_ref_list: [[Option<u8>; MAX_DPB_COUNT]; LIST_A],
    pub long_ref_list: [[Option<u8>; MAX_DPB_COUNT]; LIST_A],
    pub ref_count: [u8; LIST_A],
    pub short_ref_count: [u8; LIST_A],
    pub long_ref_count: [u8; LIST_A],
    pub max_long_term_frame_idx: i32,
}

/// 외부로 내보낼 그림 한 장 (원본 `SBufferInfo` 중 쓰는 것). `dst` = 자른 뒤 (0,0) 위치 오프셋
#[derive(Clone, Copy, Default, Debug)]
pub struct BufInfo {
    /// `iBufferStatus` (1 = 그림 있음)
    pub status: i32,
    pub in_bs_time_stamp: u64,
    pub out_yuv_time_stamp: u64,
    /// `pDst[3]`: `Dec::pix` 안 오프셋 (Y, U, V)
    pub dst: [usize; 3],
    pub width: i32,
    pub height: i32,
    pub stride: [i32; 2],
}

/// 순서 바꾸기 대기 그림 (`SPictInfo`)
#[derive(Clone, Copy, Default)]
pub struct PictInfo {
    pub buffer_info: BufInfo,
    pub poc: i32,
    pub pic_buff_idx: i32,
    pub decoding_time_stamp: u32,
    pub seq_num: i32,
}

/// 순서 바꾸기 상태 (`SPictReoderingStatus`)
#[derive(Clone, Copy, Default)]
pub struct PictReorderingStatus {
    pub pict_info_index: i32,
    pub min_seq_num: i32,
    pub min_poc: i32,
    pub num_of_picts: i32,
    pub last_written_seq_num: i32,
    pub last_written_poc: i32,
    pub largest_buffered_pic_index: i32,
    pub has_b_slice: bool,
}

// ---------------------------------------------------------------------------------------------------------------------
// MB 정보 (decoder_context.h `sMb`, dec_frame.h `SDqLayer`) — 화면 전체 배열 (원본 sMb.* 배열을 MB 별 구조체 하나로 묶음)
// ---------------------------------------------------------------------------------------------------------------------
/// MB 별 보존 정보 (현재 그림 파싱·복원·디블로킹 공용). 저장 위치: `Dec::mbs[mb_xy]`
/// (`mb_type`·`mv`·`ref_idx` 는 그림 쪽 [`PicMb`] 에 있음 — 원본에서도 `pDec->pMbType` 등)
#[derive(Clone, Copy, Default)]
pub struct MbInfo {
    /// `pSliceIdc` (슬라이스 번호, 한 그림 시작 때 -1 로 채움)
    pub slice_idc: i32,
    /// `pMvd`
    pub mvd: [[[i16; MV_A]; MB_BLOCK4X4_NUM]; LIST_A],
    /// `pDirect`
    pub direct: [i8; MB_BLOCK4X4_NUM],
    pub no_sub_mb_part_size_less_than_8x8_flag: bool,
    pub transform_size_8x8_flag: bool,
    pub luma_qp: i8,
    pub chroma_qp: [i8; 2],
    /// `pCbfDc`
    pub cbf_dc: u16,
    /// `pNzc` (0..15 휘도, 16..19 Cb, 20..23 Cr — 원본 순서)
    pub nzc: [i8; 24],
    /// `pNzcRs` (래스터 순서 사본)
    pub nzc_rs: [i8; 24],
    /// `pIntraPredMode` (0~3 위, 4~6 왼쪽, 7 intra16x16)
    pub intra_pred_mode: [i8; 8],
    /// `pIntra4x4FinalMode`
    pub intra4x4_final_mode: [i8; MB_BLOCK4X4_NUM],
    pub intra_nxn_avail_flag: u8,
    pub chroma_pred_mode: i8,
    pub cbp: i8,
    /// `pSubMbType`
    pub sub_mb_type: [u32; MB_SUB_PARTITION_SIZE],
    pub residual_pred_flag: i8,
    pub inter_prediction_done_flag: i8,
    pub mb_correctly_decoded_flag: bool,
    pub mb_ref_concealed_flag: bool,
}

/// 이웃 MB 사용 가능 정보 (`SWelsNeighAvail`)
#[derive(Clone, Copy, Default)]
pub struct NeighAvail {
    pub top_avail: i32,
    pub left_avail: i32,
    pub right_top_avail: i32,
    pub left_top_avail: i32,
    pub left_type: i32,
    pub top_type: i32,
    pub left_top_type: i32,
    pub right_top_type: i32,
    pub top_cbp: i8,
    pub left_cbp: i8,
}

/// MB 하나를 파싱하는 동안 쓰는 이웃 캐시 (원본에서는 `WelsActualDecode*` 의 지역 배열들). 스택에 MB 마다 만든다 (~0.7KB).
#[derive(Clone, Copy)]
pub struct MbCache {
    /// `pNonZeroCount[48]` (6x8 캐시)
    pub nzc: [u8; 48],
    /// `iMotionVector[LIST_A][30][MV_A]`
    pub mv: [[[i16; MV_A]; 30]; LIST_A],
    /// `iRefIndex[LIST_A][30]`
    pub ref_idx: [[i8; 30]; LIST_A],
    /// `pMvdCache[LIST_A][30][MV_A]`
    pub mvd: [[[i16; MV_A]; 30]; LIST_A],
    /// `iDirect[30]`
    pub direct: [i8; 30],
    /// `iIntraPredMode[30]` (intra NxN 캐시)
    pub intra_pred_mode: [i8; 30],
}
impl MbCache {
    pub const fn new() -> Self {
        Self { nzc: [0; 48], mv: [[[0; MV_A]; 30]; LIST_A], ref_idx: [[0; 30]; LIST_A], mvd: [[[0; MV_A]; 30]; LIST_A], direct: [0; 30], intra_pred_mode: [0; 30] }
    }
}
impl Default for MbCache {
    fn default() -> Self {
        Self::new()
    }
}

/// 슬라이스 해독 상태 (`SSlice` 의 의미 있는 부분)
#[derive(Clone, Copy, Default)]
pub struct SliceState {
    pub last_mb_qp: i32,
    pub mb_skip_run: i32,
    pub total_mb_in_cur_slice: i32,
    pub last_delta_qp: i32,
    /// `iMvScale[LIST_A][MAX_DPB_COUNT]` (시간 직접 모드 mv 비율)
    pub mv_scale: [[i16; MAX_DPB_COUNT]; LIST_A],
}

/// 현재 해독 중인 슬라이스·MB 위치 (`SDqLayer` 에서 SVC 를 뺀 것 + `SLayerInfo`·`SSlice`)
#[derive(Clone, Copy, Default)]
pub struct DqLayer {
    /// 현재 슬라이스 머리 사본 (원본 `sLayerInfo.sSliceInLayer.sSliceHeaderExt.sSliceHeader`)
    pub sh: SliceHeader,
    /// 슬라이스 해독 상태 (`sSliceInLayer`)
    pub slice: SliceState,
    pub nal_header: NalUnitHeaderExt,
    pub mb_x: i32,
    pub mb_y: i32,
    pub mb_xy_index: i32,
    pub mb_width: i32,
    pub mb_height: i32,
    pub luma_stride: i32,
    pub chroma_stride: i32,
    pub slice_group_change_cycle: i32,
    /// `pDec` = 복원 중인 그림 번호
    pub dec: Option<u8>,
    pub use_weight_prediction_flag: bool,
    pub use_weighted_bipred_idc: bool,
    /// `iColocMv[2][16][2]` 등 (시간 직접 모드 같은 자리 캐시)
    pub coloc_mv: [[[i16; 2]; 16]; 2],
    pub coloc_ref_index: [[i8; 16]; 2],
    pub coloc_intra: [i8; 16],
}

/// AU(접근 단위) 안 NAL 한 칸 (`SNalUnit`, VCL 만). NAL 본문은 `Dec::raw` 안 `[raw_off .. raw_off + raw_len]`.
#[derive(Clone, Copy, Default)]
pub struct NalUnit {
    pub header: NalUnitHeaderExt,
    /// 슬라이스 머리 (`sSliceHeaderExt.sSliceHeader`)
    pub sh: SliceHeader,
    /// 에뮬레이션 방지 바이트를 지운 NAL 본문의 `raw` 안 위치 (NAL 머리 1바이트 다음부터가 `bit_start`)
    pub raw_off: usize,
    pub raw_len: usize,
    /// 슬라이스 머리를 읽은 뒤의 비트 위치 (`sSliceBitsRead` 의 읽은 만큼) 와 유효 총 비트 수 (`iBits`)
    pub bit_pos: usize,
    pub bits: usize,
    pub time_stamp: u64,
}

/// AU 목록 (`SAccessUnit`) — NAL 칸은 `Dec::nals`
#[derive(Clone, Copy, Default)]
pub struct AuList {
    pub avail_units_num: u32,
    pub actual_units_num: u32,
    pub start_pos: u32,
    pub end_pos: u32,
    pub completed_au_flag: bool,
}

/// 마지막으로 해독한 그림 정보 (`SWelsLastDecPicInfo`)
#[derive(Clone, Copy, Default)]
pub struct LastDecPicInfo {
    pub last_nal_hdr_ext: NalUnitHeaderExt,
    pub last_slice_header: SliceHeader,
    pub prev_pic_order_cnt_msb: i32,
    pub prev_pic_order_cnt_lsb: i32,
    pub previous_decoded_picture_in_dpb: Option<u8>,
    pub prev_frame_num: i32,
    pub last_has_mmco5: bool,
    pub decoding_time_stamp: u32,
}

/// SPS·PPS 보관 상태 (`SWelsDecoderSpsPpsCTX` 중 AVC 에 필요한 것). 실제 SPS/PPS 는 `Dec::spss`/`ppss`.
#[derive(Clone, Copy)]
pub struct SpsPpsCtx {
    pub frame_crop: PosOffset,
    pub sps_avail_flags: [bool; MAX_SPS_COUNT],
    pub pps_avail_flags: [bool; MAX_PPS_COUNT],
    /// `bSpsExistAheadFlag` / `bPpsExistAheadFlag`
    pub sps_exist_ahead_flag: bool,
    pub pps_exist_ahead_flag: bool,
    pub sps_error_ignored: i32,
    pub pps_error_ignored: i32,
    pub pps_last_invalid_id: i32,
    pub pps_invalid_num: i32,
    pub sps_last_invalid_id: i32,
    pub sps_invalid_num: i32,
    pub seq_id: i32,
    /// 활성 SPS 번호 (`pActiveLayerSps[0]` 대신; 없으면 `None`)
    pub active_sps: Option<u8>,
    /// `bAvcBasedFlag` (AVC 스트림이면 항상 true)
    pub avc_based_flag: bool,
    pub overwrite_flags: i32,
}
impl SpsPpsCtx {
    pub const fn new() -> Self {
        Self {
            frame_crop: PosOffset { left_offset: 0, top_offset: 0, right_offset: 0, bottom_offset: 0 },
            sps_avail_flags: [false; MAX_SPS_COUNT],
            pps_avail_flags: [false; MAX_PPS_COUNT],
            sps_exist_ahead_flag: false,
            pps_exist_ahead_flag: false,
            sps_error_ignored: 0,
            pps_error_ignored: 0,
            pps_last_invalid_id: -1,
            pps_invalid_num: 0,
            sps_last_invalid_id: -1,
            sps_invalid_num: 0,
            seq_id: 1,
            active_sps: None,
            avc_based_flag: true,
            overwrite_flags: 0,
        }
    }
}
impl Default for SpsPpsCtx {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 빌린 메모리
// ---------------------------------------------------------------------------------------------------------------------
/// 호출 쪽이 잡아서 빌려 주는 큰 영역들 (no_std·alloc 없음). 크기는 [`MemSizes::for_max`] 가 알려 준다.
/// 영역마다 타입이 달라 한 덩어리 `[u8]` 를 나눌 수 없으므로 종류별 슬라이스를 따로 받는다 (h264bsd 어댑터의 `mbs`/`group_map`/`arena` 와 같은 방식).
pub struct Mem<'a> {
    /// 그림 영역: 그림 대기열 (`num_ref_frames + 2` 장) 의 둘레 포함 Y·U·V 면. 새 시퀀스마다 처음부터 다시 나눈다 (bump 하나).
    pub pix: &'a mut [u8],
    /// 그림별 MB 정보 ([`PicMb`]): 그림 장수 × MB 수
    pub pic_mb: &'a mut [PicMb],
    /// 현재 그림 MB 정보 (MB 수)
    pub mbs: &'a mut [MbInfo],
    /// 한 슬라이스 계수 영역 (`pScaledTCoeff`): MB 수 × 384
    pub coef: &'a mut [i16],
    /// 스케일링 리스트용 역양자화 계수 (`pDequant_coeff_buffer4x4/8x8`): 6*52*16 + 6*52*64 = 24960
    pub dequant: &'a mut [u16],
    /// SPS 보관 (`MAX_SPS_COUNT + 1` 칸)
    pub spss: &'a mut [Sps],
    /// PPS 보관 (`MAX_PPS_COUNT + 1` 칸; 호출 쪽이 더 적게 주면 그 번호 이상의 PPS 는 `ERR_INFO_PPS_ID_OVERFLOW`)
    pub ppss: &'a mut [Pps],
    /// AU 목록의 NAL 칸 ([`AU_CAP`] 칸)
    pub nals: &'a mut [NalUnit],
    /// NAL 본문 복사(에뮬레이션 방지 바이트 제거) 영역: 한 NAL 최대 크기 + 여유 (9.0.23 `MAXSMP + 4096` 이면 충분)
    pub raw: &'a mut [u8],
}

/// [`Mem`] 의 각 영역이 가져야 할 최소 크기 (원소 수; `pix`·`raw` 는 바이트)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemSizes {
    pub pix: usize,
    pub pic_mb: usize,
    pub mbs: usize,
    pub coef: usize,
    pub dequant: usize,
    pub spss: usize,
    pub ppss: usize,
    pub nals: usize,
    pub raw: usize,
}

impl MemSizes {
    /// 가로·세로 MB 수 최대, 참조 프레임 수 최대(≤16), NAL 한 개 최대 바이트로 필요한 크기.
    /// 그림 한 장 = `align32(w*16 + 64) * align32(h*16 + 64) * 3/2` 바이트 (원본 `AllocPicture`), 장수 = `max_ref_frames + 2`.
    pub const fn for_max(max_mb_w: usize, max_mb_h: usize, max_ref_frames: usize, max_nal_bytes: usize) -> Self {
        let w = (max_mb_w * 16 + 2 * PADDING_LENGTH).div_ceil(PICTURE_RESOLUTION_ALIGNMENT) * PICTURE_RESOLUTION_ALIGNMENT;
        let h = (max_mb_h * 16 + 2 * PADDING_LENGTH).div_ceil(PICTURE_RESOLUTION_ALIGNMENT) * PICTURE_RESOLUTION_ALIGNMENT;
        let pics = max_ref_frames + 2;
        let mbc = max_mb_w * max_mb_h;
        Self {
            pix: w * h * 3 / 2 * pics,
            pic_mb: mbc * pics,
            mbs: mbc,
            coef: mbc * MB_COEFF_LIST_SIZE,
            dequant: 6 * 52 * 16 + 6 * 52 * 64,
            spss: MAX_SPS_COUNT + 1,
            ppss: MAX_PPS_COUNT + 1,
            nals: AU_CAP,
            raw: max_nal_bytes + 16,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 해독기 문맥 (SWelsDecoderContext)
// ---------------------------------------------------------------------------------------------------------------------
/// 해독기 전체 상태. 모든 모듈의 해독 함수는 `impl Dec<'_>` 메서드로 각자 파일에 둔다 (여러 파일에 나뉜 inherent impl).
/// 비트 읽개(`BitReader`)·CABAC 엔진은 이 안에 두지 않고 **인자로** 받는다 (자기 참조 회피).
/// 이 구조체 크기는 시험(`size_budget`)이 32KB 이하를 지킨다 — 큰 것은 [`Mem`] 으로.
pub struct Dec<'a> {
    // ---- 빌린 메모리 ----
    pub pix: &'a mut [u8],
    pub pic_mb: &'a mut [PicMb],
    pub mbs: &'a mut [MbInfo],
    pub coef: &'a mut [i16],
    pub dequant: &'a mut [u16],
    pub spss: &'a mut [Sps],
    pub ppss: &'a mut [Pps],
    pub nals: &'a mut [NalUnit],
    pub raw: &'a mut [u8],

    // ---- 파라미터 세트 ----
    /// `pSps` 활성 SPS 사본 / `pPps`
    pub sps: Sps,
    pub pps: Pps,
    pub sps_ctx: SpsPpsCtx,

    // ---- 그림 대기열·참조 ----
    /// `pPicBuff->ppPic` (앞쪽 `pic_capacity` 장만 유효)
    pub pics: [Picture; PIC_QUEUE_MAX],
    /// `pPicBuff->iCapacity`, `iCurrentIdx`
    pub pic_capacity: usize,
    pub pic_current_idx: usize,
    /// 지금 하나의 그림에 배당된 MB 수 (`pic_mb` 안 그림별 구간 길이)
    pub pic_mb_count: usize,
    /// `sRefPic`
    pub ref_pic: RefPic,
    /// `pDec` 복원 중인 그림
    pub dec_pic: Option<u8>,
    pub last_dec_pic: LastDecPicInfo,

    // ---- 슬라이스·AU ----
    pub dq: DqLayer,
    pub au: AuList,
    /// `sCurNalHead`
    pub cur_nal_head: NalUnitHeader,
    /// `eSliceType` (문맥 쪽)
    pub slice_type: u8,
    pub used_as_ref: bool,
    pub frame_num: i32,
    pub nal_ref_idc: u8,
    /// `iErrorCode` (DS_* 비트)
    pub error_code: i32,
    /// `iTotalNumMbRec`
    pub total_num_mb_rec: i32,
    pub img_width_in_pixel: i32,
    pub img_height_in_pixel: i32,
    pub have_got_memory: bool,
    pub new_seq_begin: bool,
    pub next_new_seq_begin: bool,
    pub has_new_sps: bool,
    pub param_sets_lost_flag: bool,
    pub freeze_output: bool,
    pub end_of_stream_flag: bool,
    pub instant_dec_flag: bool,
    pub au_ready_flag: bool,
    pub frame_crop: PosOffset,
    /// `uiDecodingTimeStamp` (해독 순서 번호) / `uiTimeStamp` (입력 시각표)
    pub decoding_time_stamp: u32,
    pub time_stamp: u64,
    pub seq_num: i32,
    /// 이웃 MB 사용 가능·인트라 NxN 처리 방식 (`pMapNxNNeighToSampleFunc` 등을 가르는 `constrained_intra_pred`)
    pub constrained_intra_pred: bool,
    pub bit_depth_ok: bool,

    // ---- 순서 바꾸기 (welsDecoderExt) ----
    pub pict_info_list: [PictInfo; 16],
    pub reordering: PictReorderingStatus,
    pub decode_time_stamp_counter: u32,

    // ---- 모듈별 상태 (각 파일이 정의·확장) ----
    pub cabac: CabacState,
    pub cavlc: CavlcState,
    pub mb: MbState,
    pub params: ParamState,
    pub intra: IntraState,
    pub inter: InterState,
    pub deblock: DeblockState,
    pub refs: RefState,
    pub core: CoreState,
}

impl<'a> Dec<'a> {
    /// 빌린 메모리로 해독기 문맥을 만든다 (원본 `WelsInitDecoder` + `WelsDecoderDefaults` 의 초기값).
    /// 큰 값을 스택에 만들지 않는다: 큰 것은 모두 `mem` 슬라이스. 그래도 이 구조체 자체가 크므로 호출 쪽은 한 번만 만들어 둘 것.
    pub fn new(mem: Mem<'a>) -> Self {
        let mut d = Dec {
            pix: mem.pix,
            pic_mb: mem.pic_mb,
            mbs: mem.mbs,
            coef: mem.coef,
            dequant: mem.dequant,
            spss: mem.spss,
            ppss: mem.ppss,
            nals: mem.nals,
            raw: mem.raw,
            sps: Sps::default(),
            pps: Pps::default(),
            sps_ctx: SpsPpsCtx::new(),
            pics: [Picture::default(); PIC_QUEUE_MAX],
            pic_capacity: 0,
            pic_current_idx: 0,
            pic_mb_count: 0,
            ref_pic: RefPic::default(),
            dec_pic: None,
            last_dec_pic: LastDecPicInfo::default(),
            dq: DqLayer::default(),
            au: AuList::default(),
            cur_nal_head: NalUnitHeader::default(),
            slice_type: UNKNOWN_SLICE,
            used_as_ref: false,
            frame_num: -1,
            nal_ref_idc: 0,
            error_code: 0,
            total_num_mb_rec: 0,
            img_width_in_pixel: 0,
            img_height_in_pixel: 0,
            have_got_memory: false,
            new_seq_begin: false,
            next_new_seq_begin: false,
            has_new_sps: false,
            param_sets_lost_flag: false,
            freeze_output: true,
            end_of_stream_flag: false,
            instant_dec_flag: false,
            au_ready_flag: false,
            frame_crop: PosOffset::default(),
            decoding_time_stamp: 0,
            time_stamp: 0,
            seq_num: 0,
            constrained_intra_pred: false,
            bit_depth_ok: true,
            pict_info_list: [PictInfo::default(); 16],
            reordering: PictReorderingStatus::default(),
            decode_time_stamp_counter: 0,
            cabac: CabacState::default(),
            cavlc: CavlcState::default(),
            mb: MbState::default(),
            params: ParamState::default(),
            intra: IntraState::default(),
            inter: InterState::default(),
            deblock: DeblockState::default(),
            refs: RefState::default(),
            core: CoreState::default(),
        };
        d.reset_reordering_status(true);
        d
    }

    /// 원본 `ResetReorderingPictureBuffers(pStatus, pPictInfo, fullReset)` (decoder.cpp:303): 모든 `PictInfo.poc = IMIN_INT32`, 상태 초기화.
    /// (간단해서 설계자가 채움 — 순서 바꾸기 담당이 확인)
    pub fn reset_reordering_status(&mut self, full_reset: bool) {
        // refs 담당: 원본과 같은 동작(부분 리셋·`pic_buff_idx = -1`·`has_b_slice` 항상 해제)은 `reorder::reset_reorder_buffers` 에 있다 (처음 값은 `Dec::new` 의 0 그대로).
        if full_reset {
            for p in self.pict_info_list.iter_mut() {
                p.poc = IMIN_INT32;
            }
        }
        self.reset_reorder_buffers(full_reset);
    }
}


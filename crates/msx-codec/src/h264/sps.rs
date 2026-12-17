// made in Kim.T.W. 수정일 : 2026-11-28
//! 시퀀스 파라미터 세트 (원본 `h264bsd_seq_param_set.c`).

use super::bits::{StrmData, exp_golomb_signed, exp_golomb_unsigned};
use super::vui::{VuiParameters, decode_vui_parameters};
use super::{END_OF_STREAM, MAX_NUM_REF_PICS, MAX_NUM_SEQ_PARAM_SETS, NOK, OK};

const INVALID_DPB_SIZE: u32 = 0x7FFF_FFFF;

/// 시퀀스 파라미터 세트 (원본 `seqParamSet_t`). `offset_for_ref_frame` 은 최대 255 개(원본은 따로 잡음), `vui` 는 `vui_parameters_present_flag` 일 때만 뜻이 있음
#[derive(Clone, Debug)]
pub struct SeqParamSet {
    pub profile_idc: u32,
    pub level_idc: u32,
    pub seq_parameter_set_id: u32,
    pub max_frame_num: u32,
    pub pic_order_cnt_type: u32,
    pub max_pic_order_cnt_lsb: u32,
    pub delta_pic_order_always_zero_flag: u32,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom_field: i32,
    pub num_ref_frames_in_pic_order_cnt_cycle: u32,
    pub offset_for_ref_frame: [i32; 255],
    pub num_ref_frames: u32,
    pub gaps_in_frame_num_value_allowed_flag: u32,
    pub pic_width_in_mbs: u32,
    pub pic_height_in_mbs: u32,
    pub frame_cropping_flag: u32,
    pub frame_crop_left_offset: u32,
    pub frame_crop_right_offset: u32,
    pub frame_crop_top_offset: u32,
    pub frame_crop_bottom_offset: u32,
    pub vui_parameters_present_flag: u32,
    pub vui: VuiParameters,
    pub max_dpb_size: u32,
}

impl SeqParamSet {
    pub const fn zero() -> Self {
        Self {
            profile_idc: 0,
            level_idc: 0,
            seq_parameter_set_id: 0,
            max_frame_num: 0,
            pic_order_cnt_type: 0,
            max_pic_order_cnt_lsb: 0,
            delta_pic_order_always_zero_flag: 0,
            offset_for_non_ref_pic: 0,
            offset_for_top_to_bottom_field: 0,
            num_ref_frames_in_pic_order_cnt_cycle: 0,
            offset_for_ref_frame: [0; 255],
            num_ref_frames: 0,
            gaps_in_frame_num_value_allowed_flag: 0,
            pic_width_in_mbs: 0,
            pic_height_in_mbs: 0,
            frame_cropping_flag: 0,
            frame_crop_left_offset: 0,
            frame_crop_right_offset: 0,
            frame_crop_top_offset: 0,
            frame_crop_bottom_offset: 0,
            vui_parameters_present_flag: 0,
            vui: VuiParameters::zero(),
            max_dpb_size: 0,
        }
    }
}

/// 레벨·화면 크기에서 DPB 크기 (원본 `GetDpbSize`), 모르는 레벨·너무 큰 화면이면 `INVALID_DPB_SIZE`
fn get_dpb_size(pic_size_in_mbs: u32, level_idc: u32) -> u32 {
    let (tmp, max_pic_size_in_mbs): (u32, u32) = match level_idc {
        10 => (152_064, 99),
        11 => (345_600, 396),
        12 | 13 | 20 => (912_384, 396),
        21 => (1_824_768, 792),
        22 | 30 => (3_110_400, 1620),
        31 => (6_912_000, 3600),
        32 => (7_864_320, 5120),
        40 | 41 => (12_582_912, 8192),
        42 => (34816 * 384, 8704),
        50 => (42_393_600, 22080),
        51 => (70_778_880, 36864),
        _ => return INVALID_DPB_SIZE,
    };
    if pic_size_in_mbs > max_pic_size_in_mbs {
        return INVALID_DPB_SIZE;
    }
    (tmp / (pic_size_in_mbs * 384)).min(16)
}

/// SPS 해석 (원본 `h264bsdDecodeSeqParamSet`). 돌려줌 = 상태 (`sps` 는 먼저 0 으로 지움)
pub fn decode_seq_param_set(s: &mut StrmData<'_>, sps: &mut SeqParamSet) -> u32 {
    *sps = SeqParamSet::zero();
    let tmp = s.get_bits(8);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    sps.profile_idc = tmp;
    // constraint_set0..2 (읽기만)
    s.get_bits(1);
    s.get_bits(1);
    if s.get_bits(1) == END_OF_STREAM {
        return NOK;
    }
    // reserved_zero_5bits
    if s.get_bits(5) == END_OF_STREAM {
        return NOK;
    }
    let tmp = s.get_bits(8);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    sps.level_idc = tmp;
    let tmp = exp_golomb_unsigned(s, &mut sps.seq_parameter_set_id);
    if tmp != OK {
        return tmp;
    }
    if sps.seq_parameter_set_id >= MAX_NUM_SEQ_PARAM_SETS {
        return NOK;
    }
    let mut value = 0u32;
    // log2_max_frame_num_minus4
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    if value > 12 {
        return NOK;
    }
    sps.max_frame_num = 1 << (value + 4);
    // pic_order_cnt_type
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    if value > 2 {
        return NOK;
    }
    sps.pic_order_cnt_type = value;
    if sps.pic_order_cnt_type == 0 {
        // log2_max_pic_order_cnt_lsb_minus4
        let tmp = exp_golomb_unsigned(s, &mut value);
        if tmp != OK {
            return tmp;
        }
        if value > 12 {
            return NOK;
        }
        sps.max_pic_order_cnt_lsb = 1 << (value + 4);
    } else if sps.pic_order_cnt_type == 1 {
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        sps.delta_pic_order_always_zero_flag = u32::from(tmp == 1);
        let tmp = exp_golomb_signed(s, &mut sps.offset_for_non_ref_pic);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_signed(s, &mut sps.offset_for_top_to_bottom_field);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_unsigned(s, &mut sps.num_ref_frames_in_pic_order_cnt_cycle);
        if tmp != OK {
            return tmp;
        }
        if sps.num_ref_frames_in_pic_order_cnt_cycle > 255 {
            return NOK;
        }
        for i in 0..sps.num_ref_frames_in_pic_order_cnt_cycle as usize {
            let tmp = exp_golomb_signed(s, &mut sps.offset_for_ref_frame[i]);
            if tmp != OK {
                return tmp;
            }
        }
    }
    let tmp = exp_golomb_unsigned(s, &mut sps.num_ref_frames);
    if tmp != OK {
        return tmp;
    }
    if sps.num_ref_frames > MAX_NUM_REF_PICS {
        return NOK;
    }
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    sps.gaps_in_frame_num_value_allowed_flag = u32::from(tmp == 1);
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    sps.pic_width_in_mbs = value.wrapping_add(1);
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    sps.pic_height_in_mbs = value.wrapping_add(1);
    // frame_mbs_only_flag (인터레이스는 지원 안 함)
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    if tmp == 0 {
        return NOK;
    }
    // direct_8x8_inference_flag
    if s.get_bits(1) == END_OF_STREAM {
        return NOK;
    }
    // frame_cropping_flag
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    sps.frame_cropping_flag = u32::from(tmp == 1);
    if sps.frame_cropping_flag != 0 {
        let tmp = exp_golomb_unsigned(s, &mut sps.frame_crop_left_offset);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_unsigned(s, &mut sps.frame_crop_right_offset);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_unsigned(s, &mut sps.frame_crop_top_offset);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_unsigned(s, &mut sps.frame_crop_bottom_offset);
        if tmp != OK {
            return tmp;
        }
        if (sps.frame_crop_left_offset as i32) > 8i32.wrapping_mul(sps.pic_width_in_mbs as i32).wrapping_sub((sps.frame_crop_right_offset as i32).wrapping_add(1))
            || (sps.frame_crop_top_offset as i32) > 8i32.wrapping_mul(sps.pic_height_in_mbs as i32).wrapping_sub((sps.frame_crop_bottom_offset as i32).wrapping_add(1))
        {
            return NOK;
        }
    }
    let tmp = sps.pic_width_in_mbs.wrapping_mul(sps.pic_height_in_mbs);
    let mut value = if tmp == 0 { INVALID_DPB_SIZE } else { get_dpb_size(tmp, sps.level_idc) };
    if value == INVALID_DPB_SIZE || sps.num_ref_frames > value {
        // 레벨에 맞는 DPB 크기가 아님 → num_ref_frames 를 DPB 크기로
        value = sps.num_ref_frames;
    }
    sps.max_dpb_size = value;
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    sps.vui_parameters_present_flag = u32::from(tmp == 1);
    if sps.vui_parameters_present_flag != 0 {
        let tmp = decode_vui_parameters(s, &mut sps.vui);
        if tmp != OK {
            return tmp;
        }
        if sps.vui.bitstream_restriction_flag != 0 {
            if sps.vui.num_reorder_frames > sps.vui.max_dec_frame_buffering || sps.vui.max_dec_frame_buffering < sps.num_ref_frames || sps.vui.max_dec_frame_buffering > sps.max_dpb_size {
                return NOK;
            }
            sps.max_dpb_size = sps.vui.max_dec_frame_buffering.max(1);
        }
    }
    let _ = s.rbsp_trailing_bits();
    OK
}

/// 두 SPS 가 같은가 (원본 `h264bsdCompareSeqParamSets`): 0 = 같음, 1 = 다름
pub fn compare_seq_param_sets(a: &SeqParamSet, b: &SeqParamSet) -> u32 {
    if a.profile_idc == b.profile_idc
        && a.level_idc == b.level_idc
        && a.max_frame_num == b.max_frame_num
        && a.pic_order_cnt_type == b.pic_order_cnt_type
        && a.num_ref_frames == b.num_ref_frames
        && a.gaps_in_frame_num_value_allowed_flag == b.gaps_in_frame_num_value_allowed_flag
        && a.pic_width_in_mbs == b.pic_width_in_mbs
        && a.pic_height_in_mbs == b.pic_height_in_mbs
        && a.frame_cropping_flag == b.frame_cropping_flag
        && a.vui_parameters_present_flag == b.vui_parameters_present_flag
    {
        if a.pic_order_cnt_type == 0 {
            if a.max_pic_order_cnt_lsb != b.max_pic_order_cnt_lsb {
                return 1;
            }
        } else if a.pic_order_cnt_type == 1 {
            if a.delta_pic_order_always_zero_flag != b.delta_pic_order_always_zero_flag
                || a.offset_for_non_ref_pic != b.offset_for_non_ref_pic
                || a.offset_for_top_to_bottom_field != b.offset_for_top_to_bottom_field
                || a.num_ref_frames_in_pic_order_cnt_cycle != b.num_ref_frames_in_pic_order_cnt_cycle
            {
                return 1;
            }
            for i in 0..a.num_ref_frames_in_pic_order_cnt_cycle as usize {
                if a.offset_for_ref_frame[i] != b.offset_for_ref_frame[i] {
                    return 1;
                }
            }
        }
        if a.frame_cropping_flag != 0 && (a.frame_crop_left_offset != b.frame_crop_left_offset || a.frame_crop_right_offset != b.frame_crop_right_offset || a.frame_crop_top_offset != b.frame_crop_top_offset || a.frame_crop_bottom_offset != b.frame_crop_bottom_offset) {
            return 1;
        }
        return 0;
    }
    1
}

// made in Kim.T.W. 수정일 : 2026-11-28
//! VUI(영상 사용 정보) 해석 (원본 `h264bsd_vui.c`).

use super::bits::{StrmData, exp_golomb_unsigned};
use super::{END_OF_STREAM, NOK, OK};

pub const MAX_CPB_CNT: usize = 32;
const MAX_DPB_SIZE: u32 = 16;
const MAX_BR: u32 = 240_000;
const MAX_CPB: u32 = 240_000;
pub const ASPECT_RATIO_EXTENDED_SAR: u32 = 255;

/// 가상 참조 해독기 변수 (원본 `hrdParameters_t`)
#[derive(Clone, Debug)]
pub struct HrdParameters {
    pub cpb_cnt: u32,
    pub bit_rate_scale: u32,
    pub cpb_size_scale: u32,
    pub bit_rate_value: [u32; MAX_CPB_CNT],
    pub cpb_size_value: [u32; MAX_CPB_CNT],
    pub cbr_flag: [u32; MAX_CPB_CNT],
    pub initial_cpb_removal_delay_length: u32,
    pub cpb_removal_delay_length: u32,
    pub dpb_output_delay_length: u32,
    pub time_offset_length: u32,
}

impl HrdParameters {
    pub const fn zero() -> Self {
        Self {
            cpb_cnt: 0,
            bit_rate_scale: 0,
            cpb_size_scale: 0,
            bit_rate_value: [0; MAX_CPB_CNT],
            cpb_size_value: [0; MAX_CPB_CNT],
            cbr_flag: [0; MAX_CPB_CNT],
            initial_cpb_removal_delay_length: 0,
            cpb_removal_delay_length: 0,
            dpb_output_delay_length: 0,
            time_offset_length: 0,
        }
    }
}

/// VUI 변수 (원본 `vuiParameters_t`). 플래그는 0/1 정수
#[derive(Clone, Debug)]
pub struct VuiParameters {
    pub aspect_ratio_present_flag: u32,
    pub aspect_ratio_idc: u32,
    pub sar_width: u32,
    pub sar_height: u32,
    pub overscan_info_present_flag: u32,
    pub overscan_appropriate_flag: u32,
    pub video_signal_type_present_flag: u32,
    pub video_format: u32,
    pub video_full_range_flag: u32,
    pub colour_description_present_flag: u32,
    pub colour_primaries: u32,
    pub transfer_characteristics: u32,
    pub matrix_coefficients: u32,
    pub chroma_loc_info_present_flag: u32,
    pub chroma_sample_loc_type_top_field: u32,
    pub chroma_sample_loc_type_bottom_field: u32,
    pub timing_info_present_flag: u32,
    pub num_units_in_tick: u32,
    pub time_scale: u32,
    pub fixed_frame_rate_flag: u32,
    pub nal_hrd_parameters_present_flag: u32,
    pub nal_hrd_parameters: HrdParameters,
    pub vcl_hrd_parameters_present_flag: u32,
    pub vcl_hrd_parameters: HrdParameters,
    pub low_delay_hrd_flag: u32,
    pub pic_struct_present_flag: u32,
    pub bitstream_restriction_flag: u32,
    pub motion_vectors_over_pic_boundaries_flag: u32,
    pub max_bytes_per_pic_denom: u32,
    pub max_bits_per_mb_denom: u32,
    pub log2_max_mv_length_horizontal: u32,
    pub log2_max_mv_length_vertical: u32,
    pub num_reorder_frames: u32,
    pub max_dec_frame_buffering: u32,
}

impl VuiParameters {
    pub const fn zero() -> Self {
        Self {
            aspect_ratio_present_flag: 0,
            aspect_ratio_idc: 0,
            sar_width: 0,
            sar_height: 0,
            overscan_info_present_flag: 0,
            overscan_appropriate_flag: 0,
            video_signal_type_present_flag: 0,
            video_format: 0,
            video_full_range_flag: 0,
            colour_description_present_flag: 0,
            colour_primaries: 0,
            transfer_characteristics: 0,
            matrix_coefficients: 0,
            chroma_loc_info_present_flag: 0,
            chroma_sample_loc_type_top_field: 0,
            chroma_sample_loc_type_bottom_field: 0,
            timing_info_present_flag: 0,
            num_units_in_tick: 0,
            time_scale: 0,
            fixed_frame_rate_flag: 0,
            nal_hrd_parameters_present_flag: 0,
            nal_hrd_parameters: HrdParameters::zero(),
            vcl_hrd_parameters_present_flag: 0,
            vcl_hrd_parameters: HrdParameters::zero(),
            low_delay_hrd_flag: 0,
            pic_struct_present_flag: 0,
            bitstream_restriction_flag: 0,
            motion_vectors_over_pic_boundaries_flag: 0,
            max_bytes_per_pic_denom: 0,
            max_bits_per_mb_denom: 0,
            log2_max_mv_length_horizontal: 0,
            log2_max_mv_length_vertical: 0,
            num_reorder_frames: 0,
            max_dec_frame_buffering: 0,
        }
    }
}

fn decode_hrd_parameters(s: &mut StrmData<'_>, h: &mut HrdParameters) -> u32 {
    let tmp = exp_golomb_unsigned(s, &mut h.cpb_cnt);
    if tmp != OK {
        return tmp;
    }
    h.cpb_cnt = h.cpb_cnt.wrapping_add(1);
    if h.cpb_cnt as usize > MAX_CPB_CNT {
        return NOK;
    }
    let tmp = s.get_bits(4);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    h.bit_rate_scale = tmp;
    let tmp = s.get_bits(4);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    h.cpb_size_scale = tmp;
    for i in 0..h.cpb_cnt as usize {
        let tmp = exp_golomb_unsigned(s, &mut h.bit_rate_value[i]);
        if tmp != OK {
            return tmp;
        }
        if h.bit_rate_value[i] > 4_294_967_294 {
            return NOK;
        }
        h.bit_rate_value[i] = (h.bit_rate_value[i] + 1).wrapping_mul(1u32 << (6 + h.bit_rate_scale));
        let tmp = exp_golomb_unsigned(s, &mut h.cpb_size_value[i]);
        if tmp != OK {
            return tmp;
        }
        if h.cpb_size_value[i] > 4_294_967_294 {
            return NOK;
        }
        h.cpb_size_value[i] = (h.cpb_size_value[i] + 1).wrapping_mul(1u32 << (4 + h.cpb_size_scale));
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        h.cbr_flag[i] = u32::from(tmp == 1);
    }
    for (field, add) in [(0usize, 1u32), (1, 1), (2, 1), (3, 0)] {
        let tmp = s.get_bits(5);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        let v = tmp + add;
        match field {
            0 => h.initial_cpb_removal_delay_length = v,
            1 => h.cpb_removal_delay_length = v,
            2 => h.dpb_output_delay_length = v,
            _ => h.time_offset_length = v,
        }
    }
    OK
}

fn flag(s: &mut StrmData<'_>, out: &mut u32) -> u32 {
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    *out = u32::from(tmp == 1);
    OK
}

/// VUI 해석 (원본 `h264bsdDecodeVuiParameters`). 돌려줌 = 상태 (`v` 는 먼저 0 으로 지움)
pub fn decode_vui_parameters(s: &mut StrmData<'_>, v: &mut VuiParameters) -> u32 {
    *v = VuiParameters::zero();
    if flag(s, &mut v.aspect_ratio_present_flag) != OK {
        return NOK;
    }
    if v.aspect_ratio_present_flag != 0 {
        let tmp = s.get_bits(8);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        v.aspect_ratio_idc = tmp;
        if v.aspect_ratio_idc == ASPECT_RATIO_EXTENDED_SAR {
            let tmp = s.get_bits(16);
            if tmp == END_OF_STREAM {
                return NOK;
            }
            v.sar_width = tmp;
            let tmp = s.get_bits(16);
            if tmp == END_OF_STREAM {
                return NOK;
            }
            v.sar_height = tmp;
        }
    }
    if flag(s, &mut v.overscan_info_present_flag) != OK {
        return NOK;
    }
    if v.overscan_info_present_flag != 0 && flag(s, &mut v.overscan_appropriate_flag) != OK {
        return NOK;
    }
    if flag(s, &mut v.video_signal_type_present_flag) != OK {
        return NOK;
    }
    if v.video_signal_type_present_flag != 0 {
        let tmp = s.get_bits(3);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        v.video_format = tmp;
        if flag(s, &mut v.video_full_range_flag) != OK {
            return NOK;
        }
        if flag(s, &mut v.colour_description_present_flag) != OK {
            return NOK;
        }
        if v.colour_description_present_flag != 0 {
            for k in 0..3 {
                let tmp = s.get_bits(8);
                if tmp == END_OF_STREAM {
                    return NOK;
                }
                match k {
                    0 => v.colour_primaries = tmp,
                    1 => v.transfer_characteristics = tmp,
                    _ => v.matrix_coefficients = tmp,
                }
            }
        } else {
            v.colour_primaries = 2;
            v.transfer_characteristics = 2;
            v.matrix_coefficients = 2;
        }
    } else {
        v.video_format = 5;
        v.colour_primaries = 2;
        v.transfer_characteristics = 2;
        v.matrix_coefficients = 2;
    }
    if flag(s, &mut v.chroma_loc_info_present_flag) != OK {
        return NOK;
    }
    if v.chroma_loc_info_present_flag != 0 {
        let tmp = exp_golomb_unsigned(s, &mut v.chroma_sample_loc_type_top_field);
        if tmp != OK {
            return tmp;
        }
        if v.chroma_sample_loc_type_top_field > 5 {
            return NOK;
        }
        let tmp = exp_golomb_unsigned(s, &mut v.chroma_sample_loc_type_bottom_field);
        if tmp != OK {
            return tmp;
        }
        if v.chroma_sample_loc_type_bottom_field > 5 {
            return NOK;
        }
    }
    if flag(s, &mut v.timing_info_present_flag) != OK {
        return NOK;
    }
    if v.timing_info_present_flag != 0 {
        let tmp = s.show_bits32();
        if s.flush_bits(32) == END_OF_STREAM {
            return NOK;
        }
        if tmp == 0 {
            return NOK;
        }
        v.num_units_in_tick = tmp;
        let tmp = s.show_bits32();
        if s.flush_bits(32) == END_OF_STREAM {
            return NOK;
        }
        if tmp == 0 {
            return NOK;
        }
        v.time_scale = tmp;
        if flag(s, &mut v.fixed_frame_rate_flag) != OK {
            return NOK;
        }
    }
    if flag(s, &mut v.nal_hrd_parameters_present_flag) != OK {
        return NOK;
    }
    if v.nal_hrd_parameters_present_flag != 0 {
        let tmp = decode_hrd_parameters(s, &mut v.nal_hrd_parameters);
        if tmp != OK {
            return tmp;
        }
    } else {
        let h = &mut v.nal_hrd_parameters;
        h.cpb_cnt = 1;
        h.bit_rate_value[0] = 1200 * MAX_BR + 1;
        h.cpb_size_value[0] = 1200 * MAX_CPB + 1;
        h.initial_cpb_removal_delay_length = 24;
        h.cpb_removal_delay_length = 24;
        h.dpb_output_delay_length = 24;
        h.time_offset_length = 24;
    }
    if flag(s, &mut v.vcl_hrd_parameters_present_flag) != OK {
        return NOK;
    }
    if v.vcl_hrd_parameters_present_flag != 0 {
        let tmp = decode_hrd_parameters(s, &mut v.vcl_hrd_parameters);
        if tmp != OK {
            return tmp;
        }
    } else {
        let h = &mut v.vcl_hrd_parameters;
        h.cpb_cnt = 1;
        h.bit_rate_value[0] = 1000 * MAX_BR + 1;
        h.cpb_size_value[0] = 1000 * MAX_CPB + 1;
        h.initial_cpb_removal_delay_length = 24;
        h.cpb_removal_delay_length = 24;
        h.dpb_output_delay_length = 24;
        h.time_offset_length = 24;
    }
    if (v.nal_hrd_parameters_present_flag != 0 || v.vcl_hrd_parameters_present_flag != 0) && flag(s, &mut v.low_delay_hrd_flag) != OK {
        return NOK;
    }
    if flag(s, &mut v.pic_struct_present_flag) != OK {
        return NOK;
    }
    if flag(s, &mut v.bitstream_restriction_flag) != OK {
        return NOK;
    }
    if v.bitstream_restriction_flag != 0 {
        if flag(s, &mut v.motion_vectors_over_pic_boundaries_flag) != OK {
            return NOK;
        }
        for (k, max) in [(0, 16u32), (1, 16), (2, 16), (3, 16)] {
            let dst = match k {
                0 => &mut v.max_bytes_per_pic_denom,
                1 => &mut v.max_bits_per_mb_denom,
                2 => &mut v.log2_max_mv_length_horizontal,
                _ => &mut v.log2_max_mv_length_vertical,
            };
            let tmp = exp_golomb_unsigned(s, dst);
            if tmp != OK {
                return tmp;
            }
            if *dst > max {
                return NOK;
            }
        }
        let tmp = exp_golomb_unsigned(s, &mut v.num_reorder_frames);
        if tmp != OK {
            return tmp;
        }
        let tmp = exp_golomb_unsigned(s, &mut v.max_dec_frame_buffering);
        if tmp != OK {
            return tmp;
        }
    } else {
        v.motion_vectors_over_pic_boundaries_flag = 1;
        v.max_bytes_per_pic_denom = 2;
        v.max_bits_per_mb_denom = 1;
        v.log2_max_mv_length_horizontal = 16;
        v.log2_max_mv_length_vertical = 16;
        v.num_reorder_frames = MAX_DPB_SIZE;
        v.max_dec_frame_buffering = MAX_DPB_SIZE;
    }
    OK
}

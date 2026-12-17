// made in Kim.T.W. 수정일 : 2026-11-28
//! 픽처 파라미터 세트 (원본 `h264bsd_pic_param_set.c`). CABAC·가중 예측은 지원하지 않아 그런 PPS 는 `NOK`.

use super::bits::{StrmData, exp_golomb_signed, exp_golomb_unsigned};
use super::{END_OF_STREAM, MAX_NUM_PIC_PARAM_SETS, MAX_NUM_SEQ_PARAM_SETS, MAX_NUM_SLICE_GROUPS, MEMORY_ALLOCATION_ERROR, NOK, OK};

/// 슬라이스 그룹 번호 표(`slice_group_map_type` 6)의 최대 칸 수 — 1920×1088 의 매크로블록 수. 넘으면 메모리 오류(원본은 고정 영역이 모자라면 같은 오류)
pub const MAX_MAP_UNITS: usize = 8160;

const CEIL_LOG2_NUM_SLICE_GROUPS: [u32; 8] = [1, 1, 2, 2, 3, 3, 3, 3];

/// 픽처 파라미터 세트 (원본 `picParamSet_t`). 슬라이스 그룹 값은 항상 8 미만이라 `u8` 로 둔다
#[derive(Clone, Debug)]
pub struct PicParamSet {
    pub pic_parameter_set_id: u32,
    pub seq_parameter_set_id: u32,
    pub pic_order_present_flag: u32,
    pub num_slice_groups: u32,
    pub slice_group_map_type: u32,
    pub run_length: [u32; MAX_NUM_SLICE_GROUPS as usize],
    pub top_left: [u32; MAX_NUM_SLICE_GROUPS as usize],
    pub bottom_right: [u32; MAX_NUM_SLICE_GROUPS as usize],
    pub slice_group_change_direction_flag: u32,
    pub slice_group_change_rate: u32,
    pub pic_size_in_map_units: u32,
    pub slice_group_id: [u8; MAX_MAP_UNITS],
    pub num_ref_idx_l0_active: u32,
    pub pic_init_qp: u32,
    pub chroma_qp_index_offset: i32,
    pub deblocking_filter_control_present_flag: u32,
    pub constrained_intra_pred_flag: u32,
    pub redundant_pic_cnt_present_flag: u32,
}

impl PicParamSet {
    pub const fn zero() -> Self {
        Self {
            pic_parameter_set_id: 0,
            seq_parameter_set_id: 0,
            pic_order_present_flag: 0,
            num_slice_groups: 0,
            slice_group_map_type: 0,
            run_length: [0; MAX_NUM_SLICE_GROUPS as usize],
            top_left: [0; MAX_NUM_SLICE_GROUPS as usize],
            bottom_right: [0; MAX_NUM_SLICE_GROUPS as usize],
            slice_group_change_direction_flag: 0,
            slice_group_change_rate: 0,
            pic_size_in_map_units: 0,
            slice_group_id: [0; MAX_MAP_UNITS],
            num_ref_idx_l0_active: 0,
            pic_init_qp: 0,
            chroma_qp_index_offset: 0,
            deblocking_filter_control_present_flag: 0,
            constrained_intra_pred_flag: 0,
            redundant_pic_cnt_present_flag: 0,
        }
    }
}

/// PPS 해석 (원본 `h264bsdDecodePicParamSet`). 돌려줌 = 상태 (`pps` 는 먼저 0 으로 지움)
pub fn decode_pic_param_set(s: &mut StrmData<'_>, pps: &mut PicParamSet) -> u32 {
    // 큰 상자를 새로 만들어 대입하지 않고 쓰는 칸만 지운다
    pps.pic_parameter_set_id = 0;
    pps.seq_parameter_set_id = 0;
    pps.pic_order_present_flag = 0;
    pps.num_slice_groups = 0;
    pps.slice_group_map_type = 0;
    pps.run_length = [0; MAX_NUM_SLICE_GROUPS as usize];
    pps.top_left = [0; MAX_NUM_SLICE_GROUPS as usize];
    pps.bottom_right = [0; MAX_NUM_SLICE_GROUPS as usize];
    pps.slice_group_change_direction_flag = 0;
    pps.slice_group_change_rate = 0;
    pps.pic_size_in_map_units = 0;
    pps.num_ref_idx_l0_active = 0;
    pps.pic_init_qp = 0;
    pps.chroma_qp_index_offset = 0;
    pps.deblocking_filter_control_present_flag = 0;
    pps.constrained_intra_pred_flag = 0;
    pps.redundant_pic_cnt_present_flag = 0;
    let tmp = exp_golomb_unsigned(s, &mut pps.pic_parameter_set_id);
    if tmp != OK {
        return tmp;
    }
    if pps.pic_parameter_set_id >= MAX_NUM_PIC_PARAM_SETS {
        return NOK;
    }
    let tmp = exp_golomb_unsigned(s, &mut pps.seq_parameter_set_id);
    if tmp != OK {
        return tmp;
    }
    if pps.seq_parameter_set_id >= MAX_NUM_SEQ_PARAM_SETS {
        return NOK;
    }
    // entropy_coding_mode_flag: CABAC 는 지원 안 함
    if s.get_bits(1) != 0 {
        return NOK;
    }
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    pps.pic_order_present_flag = u32::from(tmp == 1);
    let mut value = 0u32;
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    pps.num_slice_groups = value.wrapping_add(1);
    if pps.num_slice_groups > MAX_NUM_SLICE_GROUPS {
        return NOK;
    }
    if pps.num_slice_groups > 1 {
        let tmp = exp_golomb_unsigned(s, &mut pps.slice_group_map_type);
        if tmp != OK {
            return tmp;
        }
        if pps.slice_group_map_type > 6 {
            return NOK;
        }
        match pps.slice_group_map_type {
            0 => {
                for i in 0..pps.num_slice_groups as usize {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    pps.run_length[i] = value.wrapping_add(1);
                }
            }
            2 => {
                for i in 0..pps.num_slice_groups as usize - 1 {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    pps.top_left[i] = value;
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    pps.bottom_right[i] = value;
                }
            }
            3..=5 => {
                let tmp = s.get_bits(1);
                if tmp == END_OF_STREAM {
                    return NOK;
                }
                pps.slice_group_change_direction_flag = u32::from(tmp == 1);
                let tmp = exp_golomb_unsigned(s, &mut value);
                if tmp != OK {
                    return tmp;
                }
                pps.slice_group_change_rate = value.wrapping_add(1);
            }
            6 => {
                let tmp = exp_golomb_unsigned(s, &mut value);
                if tmp != OK {
                    return tmp;
                }
                pps.pic_size_in_map_units = value.wrapping_add(1);
                if pps.pic_size_in_map_units as usize > MAX_MAP_UNITS || pps.pic_size_in_map_units == 0 {
                    return MEMORY_ALLOCATION_ERROR;
                }
                let bits = CEIL_LOG2_NUM_SLICE_GROUPS[pps.num_slice_groups as usize - 1];
                for i in 0..pps.pic_size_in_map_units as usize {
                    let id = s.get_bits(bits);
                    // (원본은 END_OF_STREAM 이어도 그대로 저장한 뒤 범위 검사에서 걸러진다)
                    if id >= pps.num_slice_groups {
                        return NOK;
                    }
                    pps.slice_group_id[i] = id as u8;
                }
            }
            _ => {}
        }
    }
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    if value > 31 {
        return NOK;
    }
    pps.num_ref_idx_l0_active = value + 1;
    // num_ref_idx_l1_active_minus1
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    if value > 31 {
        return NOK;
    }
    // weighted_pred_flag: 지원 안 함
    if s.get_bits(1) != 0 {
        return NOK;
    }
    // weighted_bipred_idc
    if s.get_bits(2) > 2 {
        return NOK;
    }
    let mut itmp = 0i32;
    let tmp = exp_golomb_signed(s, &mut itmp);
    if tmp != OK {
        return tmp;
    }
    if !(-26..=25).contains(&itmp) {
        return NOK;
    }
    pps.pic_init_qp = (itmp + 26) as u32;
    // pic_init_qs_minus26
    let tmp = exp_golomb_signed(s, &mut itmp);
    if tmp != OK {
        return tmp;
    }
    if !(-26..=25).contains(&itmp) {
        return NOK;
    }
    let tmp = exp_golomb_signed(s, &mut itmp);
    if tmp != OK {
        return tmp;
    }
    if !(-12..=12).contains(&itmp) {
        return NOK;
    }
    pps.chroma_qp_index_offset = itmp;
    for k in 0..3 {
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        let f = u32::from(tmp == 1);
        match k {
            0 => pps.deblocking_filter_control_present_flag = f,
            1 => pps.constrained_intra_pred_flag = f,
            _ => pps.redundant_pic_cnt_present_flag = f,
        }
    }
    let _ = s.rbsp_trailing_bits();
    OK
}

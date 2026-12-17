// made in Kim.T.W. 수정일 : 2026-11-28
//! 슬라이스 머리 (원본 `h264bsd_slice_header.c`): 해석과, 새 그림의 첫 조각인지 가리려고 머리 앞부분만 미리 읽는 `check_*` 들.

use super::bits::{NAL_CODED_SLICE_IDR, NalUnit, StrmData, exp_golomb_signed, exp_golomb_unsigned};
use super::pps::PicParamSet;
use super::sps::SeqParamSet;
use super::{END_OF_STREAM, MAX_NUM_PIC_PARAM_SETS, MAX_NUM_REF_PICS, NOK, OK};

pub const P_SLICE: u32 = 0;
pub const I_SLICE: u32 = 2;
pub const NO_LONG_TERM_FRAME_INDICES: u32 = 0xFFFF;
pub const MAX_NUM_MMC_OPERATIONS: usize = (2 * MAX_NUM_REF_PICS + 2 + 1) as usize;

pub fn is_p_slice(t: u32) -> bool {
    t == P_SLICE || t == P_SLICE + 5
}

pub fn is_i_slice(t: u32) -> bool {
    t == I_SLICE || t == I_SLICE + 5
}

/// 참조 목록 재배열 명령 하나 (원본 `refPicListReorderingOperation_t`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefPicListReorderingOperation {
    pub reordering_of_pic_nums_idc: u32,
    pub abs_diff_pic_num: u32,
    pub long_term_pic_num: u32,
}

#[derive(Clone, Debug)]
pub struct RefPicListReordering {
    pub ref_pic_list_reordering_flag_l0: u32,
    pub command: [RefPicListReorderingOperation; MAX_NUM_REF_PICS as usize + 1],
}

/// 메모리 관리 명령 하나 (원본 `memoryManagementOperation_t`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryManagementOperation {
    pub memory_management_control_operation: u32,
    pub difference_of_pic_nums: u32,
    pub long_term_pic_num: u32,
    pub long_term_frame_idx: u32,
    pub max_long_term_frame_idx: u32,
}

#[derive(Clone, Debug)]
pub struct DecRefPicMarking {
    pub no_output_of_prior_pics_flag: u32,
    pub long_term_reference_flag: u32,
    pub adaptive_ref_pic_marking_mode_flag: u32,
    pub operation: [MemoryManagementOperation; MAX_NUM_MMC_OPERATIONS],
}

/// 슬라이스 머리 (원본 `sliceHeader_t`)
#[derive(Clone, Debug)]
pub struct SliceHeader {
    pub first_mb_in_slice: u32,
    pub slice_type: u32,
    pub pic_parameter_set_id: u32,
    pub frame_num: u32,
    pub idr_pic_id: u32,
    pub pic_order_cnt_lsb: u32,
    pub delta_pic_order_cnt_bottom: i32,
    pub delta_pic_order_cnt: [i32; 2],
    pub redundant_pic_cnt: u32,
    pub num_ref_idx_active_override_flag: u32,
    pub num_ref_idx_l0_active: u32,
    pub slice_qp_delta: i32,
    pub disable_deblocking_filter_idc: u32,
    pub slice_alpha_c0_offset: i32,
    pub slice_beta_offset: i32,
    pub slice_group_change_cycle: u32,
    pub ref_pic_list_reordering: RefPicListReordering,
    pub dec_ref_pic_marking: DecRefPicMarking,
}

impl SliceHeader {
    pub const fn zero() -> Self {
        Self {
            first_mb_in_slice: 0,
            slice_type: 0,
            pic_parameter_set_id: 0,
            frame_num: 0,
            idr_pic_id: 0,
            pic_order_cnt_lsb: 0,
            delta_pic_order_cnt_bottom: 0,
            delta_pic_order_cnt: [0; 2],
            redundant_pic_cnt: 0,
            num_ref_idx_active_override_flag: 0,
            num_ref_idx_l0_active: 0,
            slice_qp_delta: 0,
            disable_deblocking_filter_idc: 0,
            slice_alpha_c0_offset: 0,
            slice_beta_offset: 0,
            slice_group_change_cycle: 0,
            ref_pic_list_reordering: RefPicListReordering {
                ref_pic_list_reordering_flag_l0: 0,
                command: [RefPicListReorderingOperation { reordering_of_pic_nums_idc: 0, abs_diff_pic_num: 0, long_term_pic_num: 0 }; MAX_NUM_REF_PICS as usize + 1],
            },
            dec_ref_pic_marking: DecRefPicMarking {
                no_output_of_prior_pics_flag: 0,
                long_term_reference_flag: 0,
                adaptive_ref_pic_marking_mode_flag: 0,
                operation: [MemoryManagementOperation { memory_management_control_operation: 0, difference_of_pic_nums: 0, long_term_pic_num: 0, long_term_frame_idx: 0, max_long_term_frame_idx: 0 }; MAX_NUM_MMC_OPERATIONS],
            },
        }
    }
}

/// `max` 를 나타내는 데 쓰는 비트 수 − 1 (원본의 `while (max >> i) i++; i--`)
fn log2_bits(max: u32) -> u32 {
    let mut i = 0u32;
    while i < 32 && (max >> i) != 0 {
        i += 1;
    }
    i.wrapping_sub(1)
}

fn num_slice_group_change_cycle_bits(pic_size_in_mbs: u32, rate: u32) -> u32 {
    let tmp = if pic_size_in_mbs % rate != 0 { 2 + pic_size_in_mbs / rate } else { 1 + pic_size_in_mbs / rate };
    let mut num_bits = 0u32;
    let mask = !0u32;
    loop {
        num_bits += 1;
        if tmp & (mask << num_bits) == 0 {
            break;
        }
    }
    num_bits -= 1;
    if tmp & ((1u32 << num_bits) - 1) != 0 {
        num_bits += 1;
    }
    num_bits
}

fn ref_pic_list_reordering(s: &mut StrmData<'_>, r: &mut RefPicListReordering, num_ref_idx_active: u32, max_pic_num: u32) -> u32 {
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    r.ref_pic_list_reordering_flag_l0 = tmp;
    if r.ref_pic_list_reordering_flag_l0 != 0 {
        let mut i = 0usize;
        loop {
            if i as u32 > num_ref_idx_active {
                return NOK;
            }
            let mut command = 0u32;
            let tmp = exp_golomb_unsigned(s, &mut command);
            if tmp != OK {
                return tmp;
            }
            if command > 3 {
                return NOK;
            }
            r.command[i].reordering_of_pic_nums_idc = command;
            let mut value = 0u32;
            if command == 0 || command == 1 {
                let tmp = exp_golomb_unsigned(s, &mut value);
                if tmp != OK {
                    return tmp;
                }
                if value >= max_pic_num {
                    return NOK;
                }
                r.command[i].abs_diff_pic_num = value + 1;
            } else if command == 2 {
                let tmp = exp_golomb_unsigned(s, &mut value);
                if tmp != OK {
                    return tmp;
                }
                r.command[i].long_term_pic_num = value;
            }
            i += 1;
            if command == 3 {
                break;
            }
        }
        if i == 1 {
            return NOK;
        }
    }
    OK
}

fn dec_ref_pic_marking(s: &mut StrmData<'_>, d: &mut DecRefPicMarking, nal_unit_type: u32, num_ref_frames: u32) -> u32 {
    let (mut num4, mut num5, mut num6, mut num1to3) = (0u32, 0u32, 0u32, 0u32);
    if nal_unit_type == NAL_CODED_SLICE_IDR {
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        d.no_output_of_prior_pics_flag = tmp;
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        d.long_term_reference_flag = tmp;
        if num_ref_frames == 0 && d.long_term_reference_flag != 0 {
            return NOK;
        }
    } else {
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        d.adaptive_ref_pic_marking_mode_flag = tmp;
        if d.adaptive_ref_pic_marking_mode_flag != 0 {
            let mut i = 0usize;
            loop {
                if i as u32 > 2 * num_ref_frames + 2 {
                    return NOK;
                }
                let mut operation = 0u32;
                let tmp = exp_golomb_unsigned(s, &mut operation);
                if tmp != OK {
                    return tmp;
                }
                if operation > 6 {
                    return NOK;
                }
                d.operation[i].memory_management_control_operation = operation;
                let mut value = 0u32;
                if operation == 1 || operation == 3 {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    d.operation[i].difference_of_pic_nums = value.wrapping_add(1);
                }
                if operation == 2 {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    d.operation[i].long_term_pic_num = value;
                }
                if operation == 3 || operation == 6 {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    d.operation[i].long_term_frame_idx = value;
                }
                if operation == 4 {
                    let tmp = exp_golomb_unsigned(s, &mut value);
                    if tmp != OK {
                        return tmp;
                    }
                    if value > num_ref_frames {
                        return NOK;
                    }
                    d.operation[i].max_long_term_frame_idx = if value == 0 { NO_LONG_TERM_FRAME_INDICES } else { value - 1 };
                    num4 += 1;
                }
                if operation == 5 {
                    num5 += 1;
                }
                if operation != 0 && operation <= 3 {
                    num1to3 += 1;
                }
                if operation == 6 {
                    num6 += 1;
                }
                i += 1;
                if operation == 0 {
                    break;
                }
            }
            if num4 > 1 || num5 > 1 || num6 > 1 || (num1to3 != 0 && num5 != 0) {
                return NOK;
            }
        }
    }
    OK
}

/// 슬라이스 머리 해석 (원본 `h264bsdDecodeSliceHeader`). 돌려줌 = 상태 (`h` 는 먼저 0 으로 지움)
pub fn decode_slice_header(s: &mut StrmData<'_>, h: &mut SliceHeader, sps: &SeqParamSet, pps: &PicParamSet, nal: &NalUnit) -> u32 {
    *h = SliceHeader::zero();
    let idr = nal.nal_unit_type == NAL_CODED_SLICE_IDR;
    let pic_size_in_mbs = sps.pic_width_in_mbs.wrapping_mul(sps.pic_height_in_mbs);
    let mut value = 0u32;
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    h.first_mb_in_slice = value;
    if value >= pic_size_in_mbs {
        return NOK;
    }
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    h.slice_type = value;
    if !is_i_slice(h.slice_type) && (!is_p_slice(h.slice_type) || idr || sps.num_ref_frames == 0) {
        return NOK;
    }
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK {
        return tmp;
    }
    h.pic_parameter_set_id = value;
    if h.pic_parameter_set_id != pps.pic_parameter_set_id {
        return NOK;
    }
    let tmp = s.get_bits(log2_bits(sps.max_frame_num));
    if tmp == END_OF_STREAM {
        return NOK;
    }
    if idr && tmp != 0 {
        return NOK;
    }
    h.frame_num = tmp;
    if idr {
        let tmp = exp_golomb_unsigned(s, &mut value);
        if tmp != OK {
            return tmp;
        }
        h.idr_pic_id = value;
        if value > 65535 {
            return NOK;
        }
    }
    let mut itmp = 0i32;
    if sps.pic_order_cnt_type == 0 {
        let tmp = s.get_bits(log2_bits(sps.max_pic_order_cnt_lsb));
        if tmp == END_OF_STREAM {
            return NOK;
        }
        h.pic_order_cnt_lsb = tmp;
        if pps.pic_order_present_flag != 0 {
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            h.delta_pic_order_cnt_bottom = itmp;
        }
        if idr && (h.pic_order_cnt_lsb > sps.max_pic_order_cnt_lsb / 2 || (h.pic_order_cnt_lsb as i32).min((h.pic_order_cnt_lsb as i32).wrapping_add(h.delta_pic_order_cnt_bottom)) != 0) {
            return NOK;
        }
    }
    if sps.pic_order_cnt_type == 1 && sps.delta_pic_order_always_zero_flag == 0 {
        let tmp = exp_golomb_signed(s, &mut itmp);
        if tmp != OK {
            return tmp;
        }
        h.delta_pic_order_cnt[0] = itmp;
        if pps.pic_order_present_flag != 0 {
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            h.delta_pic_order_cnt[1] = itmp;
        }
        if idr && h.delta_pic_order_cnt[0].min(h.delta_pic_order_cnt[0].wrapping_add(sps.offset_for_top_to_bottom_field).wrapping_add(h.delta_pic_order_cnt[1])) != 0 {
            return NOK;
        }
    }
    if pps.redundant_pic_cnt_present_flag != 0 {
        let tmp = exp_golomb_unsigned(s, &mut value);
        if tmp != OK {
            return tmp;
        }
        h.redundant_pic_cnt = value;
        if value > 127 {
            return NOK;
        }
    }
    if is_p_slice(h.slice_type) {
        let tmp = s.get_bits(1);
        if tmp == END_OF_STREAM {
            return NOK;
        }
        h.num_ref_idx_active_override_flag = tmp;
        if h.num_ref_idx_active_override_flag != 0 {
            let tmp = exp_golomb_unsigned(s, &mut value);
            if tmp != OK {
                return tmp;
            }
            if value > 15 {
                return NOK;
            }
            h.num_ref_idx_l0_active = value + 1;
        } else {
            if pps.num_ref_idx_l0_active > 16 {
                return NOK;
            }
            h.num_ref_idx_l0_active = pps.num_ref_idx_l0_active;
        }
    }
    if is_p_slice(h.slice_type) {
        let tmp = ref_pic_list_reordering(s, &mut h.ref_pic_list_reordering, h.num_ref_idx_l0_active, sps.max_frame_num);
        if tmp != OK {
            return tmp;
        }
    }
    if nal.nal_ref_idc != 0 {
        let tmp = dec_ref_pic_marking(s, &mut h.dec_ref_pic_marking, nal.nal_unit_type, sps.num_ref_frames);
        if tmp != OK {
            return tmp;
        }
    }
    let tmp = exp_golomb_signed(s, &mut itmp);
    if tmp != OK {
        return tmp;
    }
    h.slice_qp_delta = itmp;
    itmp = itmp.wrapping_add(pps.pic_init_qp as i32);
    if !(0..=51).contains(&itmp) {
        return NOK;
    }
    if pps.deblocking_filter_control_present_flag != 0 {
        let tmp = exp_golomb_unsigned(s, &mut value);
        if tmp != OK {
            return tmp;
        }
        h.disable_deblocking_filter_idc = value;
        if h.disable_deblocking_filter_idc > 2 {
            return NOK;
        }
        if h.disable_deblocking_filter_idc != 1 {
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            if !(-6..=6).contains(&itmp) {
                return NOK;
            }
            h.slice_alpha_c0_offset = itmp * 2;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            if !(-6..=6).contains(&itmp) {
                return NOK;
            }
            h.slice_beta_offset = itmp * 2;
        }
    }
    if pps.num_slice_groups > 1 && pps.slice_group_map_type >= 3 && pps.slice_group_map_type <= 5 {
        let tmp = num_slice_group_change_cycle_bits(pic_size_in_mbs, pps.slice_group_change_rate);
        let value = s.get_bits(tmp);
        if value == END_OF_STREAM {
            return NOK;
        }
        h.slice_group_change_cycle = value;
        let tmp = (pic_size_in_mbs + pps.slice_group_change_rate - 1) / pps.slice_group_change_rate;
        if h.slice_group_change_cycle > tmp {
            return NOK;
        }
    }
    OK
}

/// 머리 앞 세 지수 골룸(first_mb·slice_type·pps_id)을 건너뛰고 `pps_id` 를 돌려줌
fn skip3(t: &mut StrmData<'_>, last: &mut u32) -> u32 {
    let mut v = 0u32;
    for _ in 0..3 {
        let tmp = exp_golomb_unsigned(t, &mut v);
        if tmp != OK {
            return tmp;
        }
    }
    *last = v;
    OK
}

/// 앞 세 지수 골룸 뒤 frame_num 까지 건너뜀
fn skip_to_frame_num(t: &mut StrmData<'_>, max_frame_num: u32, frame_num: Option<&mut u32>) -> u32 {
    let mut v = 0u32;
    let r = skip3(t, &mut v);
    if r != OK {
        return r;
    }
    let tmp = t.get_bits(log2_bits(max_frame_num));
    if tmp == END_OF_STREAM {
        return NOK;
    }
    if let Some(f) = frame_num {
        *f = tmp;
    }
    OK
}

/// 원본 `h264bsdCheckPpsId`: 머리를 건드리지 않고 pps id 만 본다
pub fn check_pps_id(s: &StrmData<'_>, pps_id: &mut u32) -> u32 {
    let mut t = s.clone();
    let mut value = 0u32;
    let r = skip3(&mut t, &mut value);
    if r != OK {
        return r;
    }
    if value >= MAX_NUM_PIC_PARAM_SETS {
        return NOK;
    }
    *pps_id = value;
    OK
}

/// 원본 `h264bsdCheckFrameNum`
pub fn check_frame_num(s: &StrmData<'_>, max_frame_num: u32, frame_num: &mut u32) -> u32 {
    let mut t = s.clone();
    skip_to_frame_num(&mut t, max_frame_num, Some(frame_num))
}

/// 원본 `h264bsdCheckIdrPicId`
pub fn check_idr_pic_id(s: &StrmData<'_>, max_frame_num: u32, nal_unit_type: u32, idr_pic_id: &mut u32) -> u32 {
    if nal_unit_type != NAL_CODED_SLICE_IDR {
        return NOK;
    }
    let mut t = s.clone();
    let r = skip_to_frame_num(&mut t, max_frame_num, None);
    if r != OK {
        return r;
    }
    exp_golomb_unsigned(&mut t, idr_pic_id)
}

/// frame_num(+IDR 이면 idr_pic_id)까지 건너뜀
fn skip_to_poc(t: &mut StrmData<'_>, max_frame_num: u32, nal_unit_type: u32) -> u32 {
    let r = skip_to_frame_num(t, max_frame_num, None);
    if r != OK {
        return r;
    }
    if nal_unit_type == NAL_CODED_SLICE_IDR {
        let mut v = 0u32;
        let tmp = exp_golomb_unsigned(t, &mut v);
        if tmp != OK {
            return tmp;
        }
    }
    OK
}

/// 원본 `h264bsdCheckPicOrderCntLsb`
pub fn check_pic_order_cnt_lsb(s: &StrmData<'_>, sps: &SeqParamSet, nal_unit_type: u32, lsb: &mut u32) -> u32 {
    let mut t = s.clone();
    let r = skip_to_poc(&mut t, sps.max_frame_num, nal_unit_type);
    if r != OK {
        return r;
    }
    let tmp = t.get_bits(log2_bits(sps.max_pic_order_cnt_lsb));
    if tmp == END_OF_STREAM {
        return NOK;
    }
    *lsb = tmp;
    OK
}

/// 원본 `h264bsdCheckDeltaPicOrderCntBottom`
pub fn check_delta_pic_order_cnt_bottom(s: &StrmData<'_>, sps: &SeqParamSet, nal_unit_type: u32, delta: &mut i32) -> u32 {
    let mut t = s.clone();
    let r = skip_to_poc(&mut t, sps.max_frame_num, nal_unit_type);
    if r != OK {
        return r;
    }
    let tmp = t.get_bits(log2_bits(sps.max_pic_order_cnt_lsb));
    if tmp == END_OF_STREAM {
        return NOK;
    }
    exp_golomb_signed(&mut t, delta)
}

/// 원본 `h264bsdCheckDeltaPicOrderCnt`
pub fn check_delta_pic_order_cnt(s: &StrmData<'_>, sps: &SeqParamSet, nal_unit_type: u32, pic_order_present_flag: u32, delta: &mut [i32; 2]) -> u32 {
    let mut t = s.clone();
    let r = skip_to_poc(&mut t, sps.max_frame_num, nal_unit_type);
    if r != OK {
        return r;
    }
    let tmp = exp_golomb_signed(&mut t, &mut delta[0]);
    if tmp != OK {
        return tmp;
    }
    if pic_order_present_flag != 0 {
        let tmp = exp_golomb_signed(&mut t, &mut delta[1]);
        if tmp != OK {
            return tmp;
        }
    }
    OK
}

/// 앞 머리를 poc 항목까지 건너뛴다 (redundant_pic_cnt·prior_pics 확인용)
fn skip_poc_fields(t: &mut StrmData<'_>, sps: &SeqParamSet, pps: &PicParamSet) -> u32 {
    let mut ivalue = 0i32;
    if sps.pic_order_cnt_type == 0 {
        let tmp = t.get_bits(log2_bits(sps.max_pic_order_cnt_lsb));
        if tmp == END_OF_STREAM {
            return NOK;
        }
        if pps.pic_order_present_flag != 0 {
            let tmp = exp_golomb_signed(t, &mut ivalue);
            if tmp != OK {
                return tmp;
            }
        }
    }
    if sps.pic_order_cnt_type == 1 && sps.delta_pic_order_always_zero_flag == 0 {
        let tmp = exp_golomb_signed(t, &mut ivalue);
        if tmp != OK {
            return tmp;
        }
        if pps.pic_order_present_flag != 0 {
            let tmp = exp_golomb_signed(t, &mut ivalue);
            if tmp != OK {
                return tmp;
            }
        }
    }
    OK
}

/// 원본 `h264bsdCheckRedundantPicCnt`
pub fn check_redundant_pic_cnt(s: &StrmData<'_>, sps: &SeqParamSet, pps: &PicParamSet, nal_unit_type: u32, redundant_pic_cnt: &mut u32) -> u32 {
    let mut t = s.clone();
    let r = skip_to_poc(&mut t, sps.max_frame_num, nal_unit_type);
    if r != OK {
        return r;
    }
    let r = skip_poc_fields(&mut t, sps, pps);
    if r != OK {
        return r;
    }
    exp_golomb_unsigned(&mut t, redundant_pic_cnt)
}

/// 원본 `h264bsdCheckPriorPicsFlag`: IDR 의 `no_output_of_prior_pics_flag` 를 미리 본다
pub fn check_prior_pics_flag(no_output_of_prior_pics_flag: &mut u32, s: &StrmData<'_>, sps: &SeqParamSet, pps: &PicParamSet, _nal_unit_type: u32) -> u32 {
    let mut t = s.clone();
    // (이 함수는 IDR 만 부름: frame_num 뒤 idr_pic_id 도 읽는다)
    let r = skip_to_frame_num(&mut t, sps.max_frame_num, None);
    if r != OK {
        return r;
    }
    let mut v = 0u32;
    let tmp = exp_golomb_unsigned(&mut t, &mut v);
    if tmp != OK {
        return tmp;
    }
    let r = skip_poc_fields(&mut t, sps, pps);
    if r != OK {
        return r;
    }
    if pps.redundant_pic_cnt_present_flag != 0 {
        let tmp = exp_golomb_unsigned(&mut t, &mut v);
        if tmp != OK {
            return tmp;
        }
    }
    *no_output_of_prior_pics_flag = t.get_bits(1);
    if *no_output_of_prior_pics_flag == END_OF_STREAM {
        return NOK;
    }
    OK
}

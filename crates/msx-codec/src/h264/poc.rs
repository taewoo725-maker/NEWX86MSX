// made in Kim.T.W. 수정일 : 2026-11-28
//! 그림 순서 번호 (원본 `h264bsd_pic_order_cnt.c`).

use super::bits::{NAL_CODED_SLICE_IDR, NalUnit};
use super::slice_header::SliceHeader;
use super::sps::SeqParamSet;

/// 이전 그림에서 이어받는 상태 (원본 `pocStorage_t`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PocStorage {
    pub prev_pic_order_cnt_lsb: u32,
    pub prev_pic_order_cnt_msb: i32,
    pub prev_frame_num: u32,
    pub prev_frame_num_offset: u32,
}

/// 이 슬라이스의 그림 순서 번호 (원본 `h264bsdDecodePicOrderCnt`)
pub fn decode_pic_order_cnt(poc: &mut PocStorage, sps: &SeqParamSet, h: &SliceHeader, nal: &NalUnit) -> i32 {
    let idr = nal.nal_unit_type == NAL_CODED_SLICE_IDR;
    let mut contains_mmco5 = false;
    if h.dec_ref_pic_marking.adaptive_ref_pic_marking_mode_flag != 0 {
        let mut i = 0;
        while h.dec_ref_pic_marking.operation[i].memory_management_control_operation != 0 {
            if h.dec_ref_pic_marking.operation[i].memory_management_control_operation == 5 {
                contains_mmco5 = true;
                break;
            }
            i += 1;
        }
    }
    let mut pic_order_cnt: i32;
    match sps.pic_order_cnt_type {
        0 => {
            if idr {
                poc.prev_pic_order_cnt_msb = 0;
                poc.prev_pic_order_cnt_lsb = 0;
            }
            if h.pic_order_cnt_lsb < poc.prev_pic_order_cnt_lsb && (poc.prev_pic_order_cnt_lsb - h.pic_order_cnt_lsb) >= sps.max_pic_order_cnt_lsb / 2 {
                pic_order_cnt = poc.prev_pic_order_cnt_msb.wrapping_add(sps.max_pic_order_cnt_lsb as i32);
            } else if h.pic_order_cnt_lsb > poc.prev_pic_order_cnt_lsb && (h.pic_order_cnt_lsb - poc.prev_pic_order_cnt_lsb) > sps.max_pic_order_cnt_lsb / 2 {
                pic_order_cnt = poc.prev_pic_order_cnt_msb.wrapping_sub(sps.max_pic_order_cnt_lsb as i32);
            } else {
                pic_order_cnt = poc.prev_pic_order_cnt_msb;
            }
            if nal.nal_ref_idc != 0 {
                poc.prev_pic_order_cnt_msb = pic_order_cnt;
            }
            pic_order_cnt = pic_order_cnt.wrapping_add(h.pic_order_cnt_lsb as i32);
            if h.delta_pic_order_cnt_bottom < 0 {
                pic_order_cnt = pic_order_cnt.wrapping_add(h.delta_pic_order_cnt_bottom);
            }
            if nal.nal_ref_idc != 0 {
                if contains_mmco5 {
                    poc.prev_pic_order_cnt_msb = 0;
                    poc.prev_pic_order_cnt_lsb = if h.delta_pic_order_cnt_bottom < 0 { h.delta_pic_order_cnt_bottom.wrapping_neg() as u32 } else { 0 };
                    pic_order_cnt = 0;
                } else {
                    poc.prev_pic_order_cnt_lsb = h.pic_order_cnt_lsb;
                }
            }
        }
        1 => {
            let frame_num_offset = if idr {
                0
            } else if poc.prev_frame_num > h.frame_num {
                poc.prev_frame_num_offset.wrapping_add(sps.max_frame_num)
            } else {
                poc.prev_frame_num_offset
            };
            let mut abs_frame_num = if sps.num_ref_frames_in_pic_order_cnt_cycle != 0 { frame_num_offset.wrapping_add(h.frame_num) } else { 0 };
            if nal.nal_ref_idc == 0 && abs_frame_num > 0 {
                abs_frame_num -= 1;
            }
            let (mut cycle_cnt, mut in_cycle) = (0u32, 0u32);
            if abs_frame_num > 0 {
                cycle_cnt = (abs_frame_num - 1) / sps.num_ref_frames_in_pic_order_cnt_cycle;
                in_cycle = (abs_frame_num - 1) % sps.num_ref_frames_in_pic_order_cnt_cycle;
            }
            let mut expected_delta = 0i32;
            for i in 0..sps.num_ref_frames_in_pic_order_cnt_cycle as usize {
                expected_delta = expected_delta.wrapping_add(sps.offset_for_ref_frame[i]);
            }
            if abs_frame_num > 0 {
                pic_order_cnt = (cycle_cnt as i32).wrapping_mul(expected_delta);
                for i in 0..=in_cycle as usize {
                    pic_order_cnt = pic_order_cnt.wrapping_add(sps.offset_for_ref_frame[i]);
                }
            } else {
                pic_order_cnt = 0;
            }
            if nal.nal_ref_idc == 0 {
                pic_order_cnt = pic_order_cnt.wrapping_add(sps.offset_for_non_ref_pic);
            }
            pic_order_cnt = pic_order_cnt.wrapping_add(h.delta_pic_order_cnt[0]);
            let tb = sps.offset_for_top_to_bottom_field.wrapping_add(h.delta_pic_order_cnt[1]);
            if tb < 0 {
                pic_order_cnt = pic_order_cnt.wrapping_add(tb);
            }
            if !contains_mmco5 {
                poc.prev_frame_num_offset = frame_num_offset;
                poc.prev_frame_num = h.frame_num;
            } else {
                poc.prev_frame_num_offset = 0;
                poc.prev_frame_num = 0;
                pic_order_cnt = 0;
            }
        }
        _ => {
            let frame_num_offset = if idr {
                0
            } else if poc.prev_frame_num > h.frame_num {
                poc.prev_frame_num_offset.wrapping_add(sps.max_frame_num)
            } else {
                poc.prev_frame_num_offset
            };
            pic_order_cnt = if idr {
                0
            } else if nal.nal_ref_idc == 0 {
                2i32.wrapping_mul(frame_num_offset.wrapping_add(h.frame_num) as i32).wrapping_sub(1)
            } else {
                2i32.wrapping_mul(frame_num_offset.wrapping_add(h.frame_num) as i32)
            };
            if !contains_mmco5 {
                poc.prev_frame_num_offset = frame_num_offset;
                poc.prev_frame_num = h.frame_num;
            } else {
                poc.prev_frame_num_offset = 0;
                poc.prev_frame_num = 0;
                pic_order_cnt = 0;
            }
        }
    }
    pic_order_cnt
}

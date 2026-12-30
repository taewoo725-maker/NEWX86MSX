// made in Kim.T.W. 수정일 : 2026-12-30
//! 해독기 본체: 저장소(파라미터 세트 활성화·접근 단위 경계)·슬라이스 데이터·가림·`decode` (원본 `h264bsd_storage.c`·`h264bsd_slice_data.c`·`h264bsd_conceal.c`·`h264bsd_decoder.c`).
//!
//! 메모리: 매크로블록 정보·슬라이스 그룹 지도·그림 영역은 호출 쪽이 빌려준다(모자라면 `MEMALLOC_ERROR`). 파라미터 세트는 SPS·PPS 각 4 개까지 보관한다
//! (원본은 32·256 개 — 쓰는 번호가 이보다 많은 스트림의 새 세트는 버려진다; 일반 영상은 1~2 개).

use super::bits::*;
use super::dpb::Dpb;
use super::image::Image;
use super::macroblock_layer::*;
use super::mb_decode::decode_macroblock;
use super::neighbour::init_mb_neighbours;
use super::poc::{PocStorage, decode_pic_order_cnt};
use super::pps::{PicParamSet, decode_pic_param_set};
use super::reconstruct::predict_samples;
use super::slice_group_map::{decode_slice_group_map, next_mb_address};
use super::slice_header::*;
use super::sps::{SeqParamSet, compare_seq_param_sets, decode_seq_param_set};
use super::{MAX_NUM_PIC_PARAM_SETS, MAX_NUM_SEQ_PARAM_SETS, MEMORY_ALLOCATION_ERROR, NOK, OK, PARAM_SET_ERROR};

pub const H264BSD_RDY: u32 = 0;
pub const H264BSD_PIC_RDY: u32 = 1;
pub const H264BSD_HDRS_RDY: u32 = 2;
pub const H264BSD_ERROR: u32 = 3;
pub const H264BSD_PARAM_SET_ERROR: u32 = 4;
pub const H264BSD_MEMALLOC_ERROR: u32 = 5;

pub const SPS_SLOTS: usize = 4;
pub const PPS_SLOTS: usize = 4;

#[derive(Clone, Copy, Default)]
struct SliceStorage {
    slice_id: u32,
    num_decoded_mbs: u32,
    last_mb_addr: u32,
}

#[derive(Clone, Copy, Default)]
struct AubCheck {
    nu_prev: NalUnit,
    prev_frame_num: u32,
    prev_idr_pic_id: u32,
    prev_poc_lsb: u32,
    prev_delta_bottom: i32,
    prev_delta: [i32; 2],
    first_call: bool,
}

pub struct Decoder<'a> {
    mbs: &'a mut [MbStorage],
    group_map: &'a mut [u32],
    arena: &'a mut [u8],
    sps: [SeqParamSet; SPS_SLOTS],
    sps_used: [bool; SPS_SLOTS],
    pps: [PicParamSet; PPS_SLOTS],
    pps_used: [bool; PPS_SLOTS],
    old_sps_id: u32,
    active_pps_id: u32,
    active_sps_id: u32,
    active_pps: Option<usize>,
    active_sps: Option<usize>,
    pic_size_in_mbs: u32,
    skip_redundant_slices: bool,
    pic_started: bool,
    valid_slice_in_access_unit: bool,
    slice: SliceStorage,
    num_concealed_mbs: u32,
    current_pic_id: u32,
    no_reordering: bool,
    pub dpb: Dpb,
    poc: PocStorage,
    aub: AubCheck,
    curr_width: u32,
    curr_height: u32,
    curr_data: u32,
    prev_nal_unit: NalUnit,
    slice_header: [SliceHeader; 2],
    pub(super) prev_buf_not_finished: bool,
    prev_buf_pointer: usize,
    prev_bytes_consumed: u32,
    strm_start: usize,
    strm_size: u32,
    mb_layer: MacroblockLayer,
    pending_activation: bool,
    intra_concealment_flag: bool,
}

impl<'a> Decoder<'a> {
    /// `mbs` = 매크로블록 정보 칸(그림 하나의 매크로블록 수 이상), `group_map` = 같은 수의 슬라이스 그룹 칸, `arena` = 그림 영역(`(참조 프레임 수 + 1)` 장 이상)
    pub fn new(mbs: &'a mut [MbStorage], group_map: &'a mut [u32], arena: &'a mut [u8], no_output_reordering: bool) -> Self {
        Self {
            mbs,
            group_map,
            arena,
            sps: [const { SeqParamSet::zero() }; SPS_SLOTS],
            sps_used: [false; SPS_SLOTS],
            pps: [const { PicParamSet::zero() }; PPS_SLOTS],
            pps_used: [false; PPS_SLOTS],
            old_sps_id: 0,
            active_pps_id: MAX_NUM_PIC_PARAM_SETS,
            active_sps_id: MAX_NUM_SEQ_PARAM_SETS,
            active_pps: None,
            active_sps: None,
            pic_size_in_mbs: 0,
            skip_redundant_slices: false,
            pic_started: false,
            valid_slice_in_access_unit: false,
            slice: SliceStorage::default(),
            num_concealed_mbs: 0,
            current_pic_id: 0,
            no_reordering: no_output_reordering,
            dpb: Dpb::new(),
            poc: PocStorage::default(),
            aub: AubCheck { first_call: true, ..AubCheck::default() },
            curr_width: 0,
            curr_height: 0,
            curr_data: 0,
            prev_nal_unit: NalUnit::default(),
            slice_header: [const { SliceHeader::zero() }; 2],
            prev_buf_not_finished: false,
            prev_buf_pointer: 0,
            prev_bytes_consumed: 0,
            strm_start: 0,
            strm_size: 0,
            mb_layer: MacroblockLayer::zero(),
            pending_activation: false,
            intra_concealment_flag: false,
        }
    }

    // ---- 저장소 ----

    fn sps_slot(&self, id: u32) -> Option<usize> {
        (0..SPS_SLOTS).find(|&i| self.sps_used[i] && self.sps[i].seq_parameter_set_id == id)
    }
    fn pps_slot(&self, id: u32) -> Option<usize> {
        (0..PPS_SLOTS).find(|&i| self.pps_used[i] && self.pps[i].pic_parameter_set_id == id)
    }

    fn store_seq_param_set(&mut self, s: &SeqParamSet) -> u32 {
        let id = s.seq_parameter_set_id;
        let slot = match self.sps_slot(id) {
            None => match (0..SPS_SLOTS).find(|&i| !self.sps_used[i]) {
                Some(i) => {
                    self.sps_used[i] = true;
                    i
                }
                None => return MEMORY_ALLOCATION_ERROR,
            },
            Some(i) => {
                if id == self.active_sps_id {
                    let a = self.active_sps.map(|k| &self.sps[k]);
                    if a.is_none_or(|a| compare_seq_param_sets(s, a) != 0) {
                        self.active_sps_id = MAX_NUM_SEQ_PARAM_SETS + 1;
                        self.active_pps_id = MAX_NUM_PIC_PARAM_SETS + 1;
                        self.active_sps = None;
                        self.active_pps = None;
                    } else {
                        return OK;
                    }
                }
                i
            }
        };
        self.sps[slot] = s.clone();
        OK
    }

    fn store_pic_param_set(&mut self, p: &PicParamSet) -> u32 {
        let id = p.pic_parameter_set_id;
        let slot = match self.pps_slot(id) {
            None => match (0..PPS_SLOTS).find(|&i| !self.pps_used[i]) {
                Some(i) => {
                    self.pps_used[i] = true;
                    i
                }
                None => return MEMORY_ALLOCATION_ERROR,
            },
            Some(i) => {
                if id == self.active_pps_id && p.seq_parameter_set_id != self.active_sps_id {
                    self.active_pps_id = MAX_NUM_PIC_PARAM_SETS + 1;
                }
                i
            }
        };
        self.pps[slot] = p.clone();
        OK
    }

    fn check_pps(pps: &PicParamSet, sps: &SeqParamSet) -> u32 {
        let pic_size = sps.pic_width_in_mbs * sps.pic_height_in_mbs;
        if pps.num_slice_groups > 1 {
            if pps.slice_group_map_type == 0 {
                for i in 0..pps.num_slice_groups as usize {
                    if pps.run_length[i] > pic_size {
                        return NOK;
                    }
                }
            } else if pps.slice_group_map_type == 2 {
                for i in 0..pps.num_slice_groups as usize - 1 {
                    if pps.top_left[i] > pps.bottom_right[i] || pps.bottom_right[i] >= pic_size {
                        return NOK;
                    }
                    if (pps.top_left[i] % sps.pic_width_in_mbs) > (pps.bottom_right[i] % sps.pic_width_in_mbs) {
                        return NOK;
                    }
                }
            } else if pps.slice_group_map_type > 2 && pps.slice_group_map_type < 6 {
                if pps.slice_group_change_rate > pic_size {
                    return NOK;
                }
            } else if pps.slice_group_map_type == 6 && pps.pic_size_in_map_units < pic_size {
                return NOK;
            }
        }
        OK
    }

    fn set_active(&mut self, pps_slot: usize) {
        let sps_id = self.pps[pps_slot].seq_parameter_set_id;
        self.active_pps_id = self.pps[pps_slot].pic_parameter_set_id;
        self.active_pps = Some(pps_slot);
        self.active_sps_id = sps_id;
        self.active_sps = self.sps_slot(sps_id);
        let s = &self.sps[self.active_sps.unwrap_or(0)];
        self.pic_size_in_mbs = s.pic_width_in_mbs * s.pic_height_in_mbs;
        self.curr_width = s.pic_width_in_mbs;
        self.curr_height = s.pic_height_in_mbs;
        self.pending_activation = true;
    }

    fn activate_param_sets(&mut self, pps_id: u32, is_idr: bool) -> u32 {
        let Some(ps) = self.pps_slot(pps_id) else { return NOK };
        let Some(ss) = self.sps_slot(self.pps[ps].seq_parameter_set_id) else { return NOK };
        let tmp = Self::check_pps(&self.pps[ps], &self.sps[ss]);
        if tmp != OK {
            return tmp;
        }
        if self.active_pps_id == MAX_NUM_PIC_PARAM_SETS {
            self.set_active(ps);
        } else if self.pending_activation {
            self.pending_activation = false;
            let n = self.pic_size_in_mbs as usize;
            if n > self.mbs.len() || n > self.group_map.len() {
                return MEMORY_ALLOCATION_ERROR;
            }
            for m in self.mbs[..n].iter_mut() {
                *m = MbStorage::zero();
            }
            let a = self.active_sps.unwrap_or(0);
            init_mb_neighbours(self.mbs, self.sps[a].pic_width_in_mbs, self.pic_size_in_mbs);
            let s = &self.sps[a];
            let flag = self.no_reordering || s.pic_order_cnt_type == 2 || (s.vui_parameters_present_flag != 0 && s.vui.bitstream_restriction_flag != 0 && s.vui.num_reorder_frames == 0);
            let t = self.dpb.init(s.pic_width_in_mbs * s.pic_height_in_mbs, s.max_dpb_size, s.num_ref_frames, s.max_frame_num, flag, self.arena.len());
            if t != OK {
                return t;
            }
            // 새 그림 영역은 0 으로 (원본 할당기는 비워 주지 않아 값이 정해져 있지 않음)
            let bytes = (self.dpb.dpb_size as usize + 1) * n * 384;
            self.arena[..bytes].fill(0);
        } else if pps_id != self.active_pps_id {
            if self.pps[ps].seq_parameter_set_id != self.active_sps_id {
                if is_idr {
                    self.set_active(ps);
                } else {
                    return NOK;
                }
            } else {
                self.active_pps_id = pps_id;
                self.active_pps = Some(ps);
            }
        }
        OK
    }

    fn reset_storage(&mut self) {
        self.slice.num_decoded_mbs = 0;
        self.slice.slice_id = 0;
        for i in 0..self.pic_size_in_mbs as usize {
            self.mbs[i].slice_id = 0;
            self.mbs[i].decoded = 0;
        }
    }

    fn is_end_of_picture(&self) -> bool {
        if self.slice_header[0].redundant_pic_cnt == 0 {
            self.slice.num_decoded_mbs == self.pic_size_in_mbs
        } else {
            let n = (0..self.pic_size_in_mbs as usize).filter(|&i| self.mbs[i].decoded != 0).count();
            n == self.pic_size_in_mbs as usize
        }
    }

    fn check_access_unit_boundary(&mut self, strm: &StrmData<'_>, nu: &NalUnit, boundary: &mut bool) -> u32 {
        *boundary = false;
        let t = nu.nal_unit_type;
        if (t > 5 && t < 12) || (t > 12 && t <= 18) {
            *boundary = true;
            return OK;
        } else if t != NAL_CODED_SLICE && t != NAL_CODED_SLICE_IDR {
            return OK;
        }
        if self.aub.first_call {
            *boundary = true;
            self.aub.first_call = false;
        }
        let mut pps_id = 0;
        let tmp = check_pps_id(strm, &mut pps_id);
        if tmp != OK {
            return tmp;
        }
        let Some(ps) = self.pps_slot(pps_id) else { return PARAM_SET_ERROR };
        let sps_id = self.pps[ps].seq_parameter_set_id;
        let Some(ss) = self.sps_slot(sps_id) else { return PARAM_SET_ERROR };
        if self.active_sps_id != MAX_NUM_SEQ_PARAM_SETS && sps_id != self.active_sps_id && t != NAL_CODED_SLICE_IDR {
            return PARAM_SET_ERROR;
        }
        let sps = &self.sps[ss];
        let pps = &self.pps[ps];
        let prev = self.aub.nu_prev;
        if prev.nal_ref_idc != nu.nal_ref_idc && (prev.nal_ref_idc == 0 || nu.nal_ref_idc == 0) {
            *boundary = true;
        }
        if (prev.nal_unit_type == NAL_CODED_SLICE_IDR && t != NAL_CODED_SLICE_IDR) || (prev.nal_unit_type != NAL_CODED_SLICE_IDR && t == NAL_CODED_SLICE_IDR) {
            *boundary = true;
        }
        let mut frame_num = 0;
        if check_frame_num(strm, sps.max_frame_num, &mut frame_num) != OK {
            return NOK;
        }
        if self.aub.prev_frame_num != frame_num {
            self.aub.prev_frame_num = frame_num;
            *boundary = true;
        }
        if t == NAL_CODED_SLICE_IDR {
            let mut idr = 0;
            if check_idr_pic_id(strm, sps.max_frame_num, t, &mut idr) != OK {
                return NOK;
            }
            if prev.nal_unit_type == NAL_CODED_SLICE_IDR && self.aub.prev_idr_pic_id != idr {
                *boundary = true;
            }
            self.aub.prev_idr_pic_id = idr;
        }
        if sps.pic_order_cnt_type == 0 {
            let mut lsb = 0;
            if check_pic_order_cnt_lsb(strm, sps, t, &mut lsb) != OK {
                return NOK;
            }
            if self.aub.prev_poc_lsb != lsb {
                self.aub.prev_poc_lsb = lsb;
                *boundary = true;
            }
            if pps.pic_order_present_flag != 0 {
                let mut d = 0;
                let tmp = check_delta_pic_order_cnt_bottom(strm, sps, t, &mut d);
                if tmp != OK {
                    return tmp;
                }
                if self.aub.prev_delta_bottom != d {
                    self.aub.prev_delta_bottom = d;
                    *boundary = true;
                }
            }
        } else if sps.pic_order_cnt_type == 1 && sps.delta_pic_order_always_zero_flag == 0 {
            let mut d = [0i32; 2];
            let tmp = check_delta_pic_order_cnt(strm, sps, t, pps.pic_order_present_flag, &mut d);
            if tmp != OK {
                return tmp;
            }
            if self.aub.prev_delta[0] != d[0] {
                self.aub.prev_delta[0] = d[0];
                *boundary = true;
            }
            if pps.pic_order_present_flag != 0 && self.aub.prev_delta[1] != d[1] {
                self.aub.prev_delta[1] = d[1];
                *boundary = true;
            }
        }
        self.aub.nu_prev = *nu;
        OK
    }

    // ---- 슬라이스 데이터 ----

    fn decode_slice_data(&mut self, strm: &mut StrmData<'_>, hdr: &SliceHeader) -> u32 {
        let Some(ap) = self.active_pps else { return NOK };
        let (pic_init_qp, cqo, constrained) = (self.pps[ap].pic_init_qp, self.pps[ap].chroma_qp_index_offset, self.pps[ap].constrained_intra_pred_flag != 0);
        let (width, height) = (self.curr_width, self.curr_height);
        let mut data = [0u8; 384];
        let mut cur = hdr.first_mb_in_slice;
        let mut skip_run = 0u32;
        let mut prev_skipped = false;
        self.slice.slice_id += 1;
        self.slice.last_mb_addr = 0;
        let mut mb_count = 0u32;
        let mut qp_y = pic_init_qp as i32 + hdr.slice_qp_delta;
        let cur_off = self.curr_data as usize;
        loop {
            if hdr.redundant_pic_cnt == 0 && self.mbs[cur as usize].decoded != 0 {
                return NOK;
            }
            {
                let m = &mut self.mbs[cur as usize];
                m.slice_id = self.slice.slice_id;
                m.disable_deblocking_filter_idc = hdr.disable_deblocking_filter_idc;
                m.filter_offset_a = hdr.slice_alpha_c0_offset;
                m.filter_offset_b = hdr.slice_beta_offset;
                m.chroma_qp_index_offset = cqo;
            }
            if !is_i_slice(hdr.slice_type) && !prev_skipped {
                let tmp = exp_golomb_unsigned(strm, &mut skip_run);
                if tmp != OK {
                    return tmp;
                }
                if skip_run > self.pic_size_in_mbs - cur {
                    return NOK;
                }
                if skip_run != 0 {
                    prev_skipped = true;
                    self.mb_layer.mb_pred = MbPred::zero();
                    self.mb_layer.mb_type = P_SKIP;
                }
            }
            if skip_run != 0 {
                skip_run -= 1;
            } else {
                prev_skipped = false;
                let tmp = decode_macroblock_layer(strm, &mut self.mb_layer, self.mbs, cur, hdr.slice_type, hdr.num_ref_idx_l0_active);
                if tmp != OK {
                    return tmp;
                }
            }
            let dpb = &self.dpb;
            let ref_off = |i: u32| dpb.get_ref_pic_data(i);
            let tmp = decode_macroblock(self.mbs, cur, &mut self.mb_layer, self.arena, cur_off, width, height, &ref_off, &mut qp_y, constrained, &mut data);
            if tmp != OK {
                return tmp;
            }
            if self.mbs[cur as usize].decoded == 1 {
                mb_count += 1;
            }
            let more = strm.more_rbsp_data() || skip_run != 0;
            if is_i_slice(hdr.slice_type) {
                self.slice.last_mb_addr = cur;
            }
            cur = next_mb_address(self.group_map, self.pic_size_in_mbs, cur);
            if more && cur == 0 {
                return NOK;
            }
            if !more {
                break;
            }
        }
        if self.slice.num_decoded_mbs + mb_count > self.pic_size_in_mbs {
            return NOK;
        }
        self.slice.num_decoded_mbs += mb_count;
        OK
    }

    fn mark_slice_corrupted(&mut self, first_mb: u32) {
        let mut cur = first_mb;
        let slice_id = self.slice.slice_id;
        if self.slice.last_mb_addr != 0 {
            let mut i = self.slice.last_mb_addr - 1;
            let mut tmp = 0;
            let w = self.sps[self.active_sps.unwrap_or(0)].pic_width_in_mbs;
            while i > cur {
                if self.mbs[i as usize].slice_id == slice_id {
                    tmp += 1;
                    if tmp >= w.max(10) {
                        break;
                    }
                }
                i -= 1;
            }
            cur = i;
        }
        loop {
            if self.mbs[cur as usize].slice_id == slice_id && self.mbs[cur as usize].decoded != 0 {
                self.mbs[cur as usize].decoded -= 1;
            } else {
                break;
            }
            cur = next_mb_address(self.group_map, self.pic_size_in_mbs, cur);
            if cur == 0 {
                break;
            }
        }
    }

    // ---- 가림 ----

    fn conceal(&mut self, slice_type: u32) {
        let (width, height) = (self.curr_width as usize, self.curr_height as usize);
        let size = width * height * 384;
        let cur_off = self.curr_data as usize;
        let mut ref_data: Option<u32> = None;
        if is_p_slice(slice_type) || self.intra_concealment_flag {
            let mut i = 0;
            loop {
                ref_data = self.dpb.get_ref_pic_data(i);
                i += 1;
                if i >= 16 || ref_data.is_some() {
                    break;
                }
            }
        }
        let (mut i, mut row, mut col) = (0usize, 0usize, 0usize);
        while i < self.pic_size_in_mbs as usize && self.mbs[i].decoded == 0 {
            i += 1;
            col += 1;
            if col == width {
                row += 1;
                col = 0;
            }
        }
        if i == self.pic_size_in_mbs as usize {
            if (is_i_slice(slice_type) && !self.intra_concealment_flag) || ref_data.is_none() {
                self.arena[cur_off..cur_off + size].fill(128);
            } else if let Some(r) = ref_data {
                self.arena.copy_within(r as usize..r as usize + size, cur_off);
            }
            self.num_concealed_mbs = self.pic_size_in_mbs;
            for m in self.mbs[..self.pic_size_in_mbs as usize].iter_mut() {
                m.disable_deblocking_filter_idc = 1;
            }
            return;
        }
        let cm = |this: &mut Self, r: usize, c: usize| {
            this.conceal_mb(r, c, slice_type, ref_data);
            this.mbs[r * width + c].decoded = 1;
            this.num_concealed_mbs += 1;
        };
        let base = row * width;
        for j in (0..col).rev() {
            cm(self, row, j);
        }
        for j in col + 1..width {
            if self.mbs[base + j].decoded == 0 {
                cm(self, row, j);
            }
        }
        if row != 0 {
            for j in 0..width {
                let mut ii = row - 1;
                loop {
                    cm(self, ii, j);
                    if ii == 0 {
                        break;
                    }
                    ii -= 1;
                }
            }
        }
        for ii in row + 1..height {
            for j in 0..width {
                if self.mbs[ii * width + j].decoded == 0 {
                    cm(self, ii, j);
                }
            }
        }
    }

    fn conceal_mb(&mut self, row: usize, col: usize, slice_type: u32, ref_data: Option<u32>) {
        let (width, height) = (self.curr_width as usize, self.curr_height as usize);
        let size = width * height * 384;
        let cur_off = self.curr_data as usize;
        let mb_num = row * width + col;
        {
            let m = &mut self.mbs[mb_num];
            m.qp_y = 40;
            m.disable_deblocking_filter_idc = 0;
            m.mb_type = I_4X4;
            m.filter_offset_a = 0;
            m.filter_offset_b = 0;
            m.chroma_qp_index_offset = 0;
        }
        let mut data = [0u8; 384];
        if !is_i_slice(slice_type) {
            if let Some(r) = ref_data {
                let refpic = &self.arena[r as usize..r as usize + size];
                predict_samples(&mut data, Mv { hor: 0, ver: 0 }, refpic, width as u32, height as u32, col as u32 * 16, row as u32 * 16, 0, 0, 16, 16);
                let mut image = Image { data: &mut self.arena[cur_off..cur_off + size], width: width as u32, height: height as u32 };
                image.write_macroblock(mb_num as u32, &data);
                return;
            }
        }
        let img = &mut self.arena[cur_off..cur_off + size];
        let w16 = width * 16;
        let mut mb_pos = row * 16 * w16 + col * 16;
        let (mut av_a, mut av_b, mut av_l, mut av_r) = (false, false, false, false);
        let mut a = [0i32; 4];
        let mut b = [0i32; 4];
        let mut l = [0i32; 4];
        let mut r = [0i32; 4];
        let mut fp = [0i32; 16];
        let mut j = 0;
        let (mut hor, mut ver) = (0, 0);
        let px = |img: &[u8], p: usize| i32::from(img[p]);
        if row != 0 && self.mbs[mb_num - width].decoded != 0 {
            av_a = true;
            let p = mb_pos - w16;
            for k in 0..4 {
                a[k] = (0..4).map(|q| px(img, p + 4 * k + q)).sum();
            }
            j += 1;
            hor += 1;
            fp[0] += a[0] + a[1] + a[2] + a[3];
            fp[1] += a[0] + a[1] - a[2] - a[3];
        }
        if row != height - 1 && self.mbs[mb_num + width].decoded != 0 {
            av_b = true;
            let p = mb_pos + 16 * w16;
            for k in 0..4 {
                b[k] = (0..4).map(|q| px(img, p + 4 * k + q)).sum();
            }
            j += 1;
            hor += 1;
            fp[0] += b[0] + b[1] + b[2] + b[3];
            fp[1] += b[0] + b[1] - b[2] - b[3];
        }
        if col != 0 && self.mbs[mb_num - 1].decoded != 0 {
            av_l = true;
            let p = mb_pos - 1;
            for k in 0..4 {
                l[k] = (0..4).map(|q| px(img, p + (4 * k + q) * w16)).sum();
            }
            j += 1;
            ver += 1;
            fp[0] += l[0] + l[1] + l[2] + l[3];
            fp[4] += l[0] + l[1] - l[2] - l[3];
        }
        if col != width - 1 && self.mbs[mb_num + 1].decoded != 0 {
            av_r = true;
            let p = mb_pos + 16;
            for k in 0..4 {
                r[k] = (0..4).map(|q| px(img, p + (4 * k + q) * w16)).sum();
            }
            j += 1;
            ver += 1;
            fp[0] += r[0] + r[1] + r[2] + r[3];
            fp[4] += r[0] + r[1] - r[2] - r[3];
        }
        if hor == 0 && av_l && av_r {
            fp[1] = (l[0] + l[1] + l[2] + l[3] - r[0] - r[1] - r[2] - r[3]) >> 5;
        } else if hor != 0 {
            fp[1] >>= 3 + hor;
        }
        if ver == 0 && av_a && av_b {
            fp[4] = (a[0] + a[1] + a[2] + a[3] - b[0] - b[1] - b[2] - b[3]) >> 5;
        } else if ver != 0 {
            fp[4] >>= 3 + ver;
        }
        match j {
            1 => fp[0] >>= 4,
            2 => fp[0] >>= 5,
            3 => fp[0] = (21 * fp[0]) >> 10,
            _ => fp[0] >>= 6,
        }
        conceal_transform(&mut fp);
        for y in 0..16 {
            for x in 0..16 {
                data[y * 16 + x] = fp[(y / 4) * 4 + x / 4].clamp(0, 255) as u8;
            }
        }
        let pic_size = width * height;
        mb_pos = pic_size * 256 + row * 8 * width * 8 + col * 8;
        let w8 = width * 8;
        for comp in 0..2usize {
            fp = [0; 16];
            let mut j = 0;
            let (mut hor, mut ver) = (0, 0);
            if av_a {
                let p = mb_pos - w8;
                for k in 0..4 {
                    a[k] = px(img, p + 2 * k) + px(img, p + 2 * k + 1);
                }
                j += 1;
                hor += 1;
                fp[0] += a[0] + a[1] + a[2] + a[3];
                fp[1] += a[0] + a[1] - a[2] - a[3];
            }
            if av_b {
                let p = mb_pos + 8 * w8;
                for k in 0..4 {
                    b[k] = px(img, p + 2 * k) + px(img, p + 2 * k + 1);
                }
                j += 1;
                hor += 1;
                fp[0] += b[0] + b[1] + b[2] + b[3];
                fp[1] += b[0] + b[1] - b[2] - b[3];
            }
            if av_l {
                let p = mb_pos - 1;
                for k in 0..4 {
                    l[k] = px(img, p + 2 * k * w8) + px(img, p + (2 * k + 1) * w8);
                }
                j += 1;
                ver += 1;
                fp[0] += l[0] + l[1] + l[2] + l[3];
                fp[4] += l[0] + l[1] - l[2] - l[3];
            }
            if av_r {
                let p = mb_pos + 8;
                for k in 0..4 {
                    r[k] = px(img, p + 2 * k * w8) + px(img, p + (2 * k + 1) * w8);
                }
                j += 1;
                ver += 1;
                fp[0] += r[0] + r[1] + r[2] + r[3];
                fp[4] += r[0] + r[1] - r[2] - r[3];
            }
            if hor == 0 && av_l && av_r {
                fp[1] = (l[0] + l[1] + l[2] + l[3] - r[0] - r[1] - r[2] - r[3]) >> 4;
            } else if hor != 0 {
                fp[1] >>= 2 + hor;
            }
            if ver == 0 && av_a && av_b {
                fp[4] = (a[0] + a[1] + a[2] + a[3] - b[0] - b[1] - b[2] - b[3]) >> 4;
            } else if ver != 0 {
                fp[4] >>= 2 + ver;
            }
            match j {
                1 => fp[0] >>= 3,
                2 => fp[0] >>= 4,
                3 => fp[0] = (21 * fp[0]) >> 9,
                _ => fp[0] >>= 5,
            }
            conceal_transform(&mut fp);
            for y in 0..8 {
                for x in 0..8 {
                    data[256 + comp * 64 + y * 8 + x] = fp[(y / 2) * 4 + x / 2].clamp(0, 255) as u8;
                }
            }
            mb_pos += pic_size * 64;
        }
        let mut image = Image { data: img, width: width as u32, height: height as u32 };
        image.write_macroblock(mb_num as u32, &data);
    }

    // ---- 해독 ----

    /// NAL 하나를 해독한다 (원본 `h264bsdDecode`). `buf` 는 바이트 스트림 조각(시작 코드 포함 가능)이며 에뮬레이션 방지 바이트가 제자리에서 지워진다.
    /// `read_bytes` = 소비한 바이트 수
    pub fn decode(&mut self, buf: &mut [u8], pic_id: u32, read_bytes: &mut u32) -> u32 {
        let (strm_start, strm_size);
        if self.prev_buf_not_finished && buf.as_ptr() as usize == self.prev_buf_pointer {
            strm_start = self.strm_start;
            strm_size = self.strm_size;
            *read_bytes = self.prev_bytes_consumed;
        } else {
            let (st, start, size, rb) = extract_nal_unit(buf);
            *read_bytes = rb;
            if st != OK {
                return H264BSD_ERROR;
            }
            strm_start = start;
            strm_size = size;
            self.strm_start = start;
            self.strm_size = size;
            self.prev_bytes_consumed = rb;
            self.prev_buf_pointer = buf.as_ptr() as usize;
        }
        self.prev_buf_not_finished = false;
        let mut strm = StrmData::new(&buf[strm_start..], strm_size);
        let mut nal = NalUnit::default();
        if decode_nal_unit(&mut strm, &mut nal) != OK {
            return H264BSD_ERROR;
        }
        if nal.nal_unit_type == 0 || nal.nal_unit_type >= 13 {
            return H264BSD_RDY;
        }
        let mut boundary = false;
        let tmp = self.check_access_unit_boundary(&strm, &nal, &mut boundary);
        if tmp != OK {
            return if tmp == PARAM_SET_ERROR { H264BSD_PARAM_SET_ERROR } else { H264BSD_ERROR };
        }
        let mut pic_ready = false;
        if boundary {
            if self.pic_started && self.active_sps.is_some() {
                if self.pending_activation {
                    return H264BSD_ERROR;
                }
                if !self.valid_slice_in_access_unit {
                    self.curr_data = self.dpb.allocate_image();
                    self.dpb.init_ref_pic_list();
                    self.conceal(P_SLICE);
                } else {
                    let t = self.slice_header[0].slice_type;
                    self.conceal(t);
                }
                pic_ready = true;
                *read_bytes = 0;
                self.prev_buf_not_finished = true;
            } else {
                self.valid_slice_in_access_unit = false;
            }
            self.skip_redundant_slices = false;
        }
        if !pic_ready {
            match nal.nal_unit_type {
                NAL_SEQ_PARAM_SET => {
                    let mut s = SeqParamSet::zero();
                    if decode_seq_param_set(&mut strm, &mut s) != OK {
                        return H264BSD_ERROR;
                    }
                    let _ = self.store_seq_param_set(&s);
                }
                NAL_PIC_PARAM_SET => {
                    let mut p = PicParamSet::zero();
                    if decode_pic_param_set(&mut strm, &mut p) != OK {
                        return H264BSD_ERROR;
                    }
                    let _ = self.store_pic_param_set(&p);
                }
                NAL_CODED_SLICE_IDR | NAL_CODED_SLICE => {
                    if self.skip_redundant_slices {
                        return H264BSD_RDY;
                    }
                    self.pic_started = true;
                    if !self.valid_slice_in_access_unit {
                        self.num_concealed_mbs = 0;
                        self.current_pic_id = pic_id;
                        let mut pps_id = 0;
                        let _ = check_pps_id(&strm, &mut pps_id);
                        let sps_id = self.active_sps_id;
                        let tmp = self.activate_param_sets(pps_id, nal.nal_unit_type == NAL_CODED_SLICE_IDR);
                        if tmp != OK {
                            self.active_pps_id = MAX_NUM_PIC_PARAM_SETS;
                            self.active_pps = None;
                            self.active_sps_id = MAX_NUM_SEQ_PARAM_SETS;
                            self.active_sps = None;
                            self.pending_activation = false;
                            return if tmp == MEMORY_ALLOCATION_ERROR { H264BSD_MEMALLOC_ERROR } else { H264BSD_PARAM_SET_ERROR };
                        }
                        if sps_id != self.active_sps_id {
                            let old = if self.old_sps_id < MAX_NUM_SEQ_PARAM_SETS { self.sps_slot(self.old_sps_id) } else { None };
                            let new_slot = self.active_sps.unwrap_or(0);
                            let mut no_output = 1u32;
                            *read_bytes = 0;
                            self.prev_buf_not_finished = true;
                            let t = if nal.nal_unit_type == NAL_CODED_SLICE_IDR {
                                let ap = self.active_pps.unwrap_or(0);
                                check_prior_pics_flag(&mut no_output, &strm, &self.sps[new_slot], &self.pps[ap], nal.nal_unit_type)
                            } else {
                                NOK
                            };
                            let differs = match old {
                                None => true,
                                Some(o) => {
                                    let (o, n) = (&self.sps[o], &self.sps[new_slot]);
                                    o.pic_width_in_mbs != n.pic_width_in_mbs || o.pic_height_in_mbs != n.pic_height_in_mbs || o.max_dpb_size != n.max_dpb_size
                                }
                            };
                            if t != OK || no_output != 0 || self.dpb.no_reordering || differs {
                                self.dpb.flushed = false;
                            } else {
                                self.dpb.flush();
                            }
                            self.old_sps_id = self.active_sps_id;
                            return H264BSD_HDRS_RDY;
                        }
                    }
                    if self.pending_activation {
                        return H264BSD_ERROR;
                    }
                    let (Some(asl), Some(apl)) = (self.active_sps, self.active_pps) else { return H264BSD_ERROR };
                    let mut hdr = SliceHeader::zero();
                    if decode_slice_header(&mut strm, &mut hdr, &self.sps[asl], &self.pps[apl], &nal) != OK {
                        return H264BSD_ERROR;
                    }
                    self.slice_header[1] = hdr;
                    if !self.valid_slice_in_access_unit {
                        if nal.nal_unit_type != NAL_CODED_SLICE_IDR {
                            let t = self.dpb.check_gaps_in_frame_num(self.slice_header[1].frame_num, nal.nal_ref_idc != 0, self.sps[asl].gaps_in_frame_num_value_allowed_flag != 0);
                            if t != OK {
                                return H264BSD_ERROR;
                            }
                        }
                        self.curr_data = self.dpb.allocate_image();
                    }
                    self.slice_header[0] = self.slice_header[1].clone();
                    self.valid_slice_in_access_unit = true;
                    self.prev_nal_unit = nal;
                    {
                        let n = self.pic_size_in_mbs as usize;
                        let s = &self.sps[asl];
                        decode_slice_group_map(&mut self.group_map[..n], &self.pps[apl], self.slice_header[0].slice_group_change_cycle, s.pic_width_in_mbs, s.pic_height_in_mbs);
                    }
                    self.dpb.init_ref_pic_list();
                    let h0 = self.slice_header[0].clone();
                    if self.dpb.reorder_ref_pic_list(&h0.ref_pic_list_reordering, h0.frame_num, h0.num_ref_idx_l0_active) != OK {
                        return H264BSD_ERROR;
                    }
                    let tmp = self.decode_slice_data(&mut strm, &h0);
                    if tmp != OK {
                        self.mark_slice_corrupted(h0.first_mb_in_slice);
                        return H264BSD_ERROR;
                    }
                    if self.is_end_of_picture() {
                        pic_ready = true;
                        self.skip_redundant_slices = true;
                    }
                }
                _ => {}
            }
        }
        if pic_ready {
            self.finish_picture();
            return H264BSD_PIC_RDY;
        }
        H264BSD_RDY
    }

    fn finish_picture(&mut self) {
        {
            let (w, h) = (self.curr_width, self.curr_height);
            let size = (w * h * 384) as usize;
            let off = self.curr_data as usize;
            let mut image = Image { data: &mut self.arena[off..off + size], width: w, height: h };
            super::deblock::filter_picture(&mut image, self.mbs);
        }
        self.reset_storage();
        let asl = self.active_sps.unwrap_or(0);
        let poc = decode_pic_order_cnt(&mut self.poc, &self.sps[asl], &self.slice_header[0], &self.prev_nal_unit);
        if self.valid_slice_in_access_unit {
            let is_idr = self.prev_nal_unit.nal_unit_type == NAL_CODED_SLICE_IDR;
            let frame_num = self.slice_header[0].frame_num;
            let mark = if self.prev_nal_unit.nal_ref_idc != 0 { Some(self.slice_header[0].dec_ref_pic_marking.clone()) } else { None };
            let _ = self.dpb.mark_dec_ref_pic(mark.as_ref(), self.curr_data, frame_num, poc, is_idr, self.current_pic_id, self.num_concealed_mbs);
        }
        self.pic_started = false;
        self.valid_slice_in_access_unit = false;
    }

    // ---- 출력·정보 ----

    /// 다음 출력 그림: (작업 영역 안 위치, 그림 번호, IDR 여부, 가린 매크로블록 수)
    pub fn next_output_picture(&mut self) -> Option<(u32, u32, bool, u32)> {
        self.dpb.output_picture_next().map(|p| (p.data, p.pic_id, p.is_idr, p.num_err_mbs))
    }

    /// 해독기를 버리고 빌린 메모리를 돌려받는다 (`mbs`, `group_map`, `arena`) — 같은 영역을 다른 해독기와 번갈아 쓸 때
    pub fn into_parts(self) -> (&'a mut [MbStorage], &'a mut [u32], &'a mut [u8]) {
        (self.mbs, self.group_map, self.arena)
    }

    /// 작업 영역 안의 그림 화소 (밝기 → Cb → Cr, 매크로블록 단위 크기)
    pub fn picture(&self, data: u32) -> &[u8] {
        let n = (self.curr_width * self.curr_height * 384) as usize;
        &self.arena[data as usize..data as usize + n]
    }

    pub fn pic_width(&self) -> u32 {
        self.active_sps.map_or(0, |s| self.sps[s].pic_width_in_mbs)
    }
    pub fn pic_height(&self) -> u32 {
        self.active_sps.map_or(0, |s| self.sps[s].pic_height_in_mbs)
    }
    pub fn profile(&self) -> u32 {
        self.active_sps.map_or(0, |s| self.sps[s].profile_idc)
    }
    pub fn flush_buffer(&mut self) {
        self.dpb.flush();
    }

    /// 잘라낼 영역 (왼쪽, 폭, 위, 높이), 자르지 않으면 `None`
    pub fn cropping(&self) -> Option<(u32, u32, u32, u32)> {
        let s = &self.sps[self.active_sps?];
        if s.frame_cropping_flag == 0 {
            return None;
        }
        Some((2 * s.frame_crop_left_offset, 16 * s.pic_width_in_mbs - 2 * (s.frame_crop_left_offset + s.frame_crop_right_offset), 2 * s.frame_crop_top_offset, 16 * s.pic_height_in_mbs - 2 * (s.frame_crop_top_offset + s.frame_crop_bottom_offset)))
    }
}

fn conceal_transform(d: &mut [i32; 16]) {
    if d[1] == 0 && d[4] == 0 {
        let v = d[0];
        for x in d.iter_mut().skip(1) {
            *x = v;
        }
        return;
    }
    let (t0, t1) = (d[0], d[1]);
    d[0] = t0 + t1;
    d[1] = t0 + (t1 >> 1);
    d[2] = t0 - (t1 >> 1);
    d[3] = t0 - t1;
    let t0 = d[4];
    d[5] = t0;
    d[6] = t0;
    d[7] = t0;
    for col in 0..4 {
        let (t0, t1) = (d[col], d[col + 4]);
        d[col] = t0 + t1;
        d[col + 4] = t0 + (t1 >> 1);
        d[col + 8] = t0 - (t1 >> 1);
        d[col + 12] = t0 - t1;
    }
}

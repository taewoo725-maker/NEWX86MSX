// made in Kim.T.W. 수정일 : 2026-11-28
//! 디코딩된 그림 보관소 (원본 `h264bsd_dpb.c`). 그림 화소는 호출 쪽 작업 영역에 있고 여기서는 영역 안 위치(`data`)만 다룬다.

use super::slice_header::{DecRefPicMarking, NO_LONG_TERM_FRAME_INDICES, RefPicListReordering};
use super::{MEMORY_ALLOCATION_ERROR, NOK, OK};

pub const UNUSED: u32 = 0;
pub const NON_EXISTING: u32 = 1;
pub const SHORT_TERM: u32 = 2;
pub const LONG_TERM: u32 = 3;

const MAX_NUM_REF_IDX_L0_ACTIVE: usize = 16;

#[derive(Clone, Copy, Debug, Default)]
pub struct DpbPicture {
    /// 작업 영역 안 그림 시작 위치
    pub data: u32,
    pub pic_num: i32,
    pub frame_num: u32,
    pub pic_order_cnt: i32,
    pub status: u32,
    pub to_be_displayed: bool,
    pub pic_id: u32,
    pub num_err_mbs: u32,
    pub is_idr: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OutPicture {
    pub data: u32,
    pub pic_id: u32,
    pub num_err_mbs: u32,
    pub is_idr: bool,
}

fn is_reference(p: &DpbPicture) -> bool {
    p.status != UNUSED
}
fn is_existing(p: &DpbPicture) -> bool {
    p.status > NON_EXISTING
}
fn is_short_term(p: &DpbPicture) -> bool {
    p.status == NON_EXISTING || p.status == SHORT_TERM
}
fn is_long_term(p: &DpbPicture) -> bool {
    p.status == LONG_TERM
}

#[derive(Clone, Debug)]
pub struct Dpb {
    pub initialised: bool,
    pub buffer: [DpbPicture; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
    /// 참조 목록: `buffer` 안 번호 (원본은 포인터라 목록 뒤쪽에 남은 옛 값도 그대로 따라간다)
    pub list: [Option<usize>; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
    pub current_out: usize,
    pub out_buf: [OutPicture; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
    pub num_out: u32,
    pub out_index: u32,
    pub max_ref_frames: u32,
    pub dpb_size: u32,
    pub max_frame_num: u32,
    pub max_long_term_frame_idx: u32,
    pub num_ref_frames: u32,
    pub fullness: u32,
    pub prev_ref_frame_num: u32,
    pub last_contains_mmco5: bool,
    pub no_reordering: bool,
    pub flushed: bool,
}

impl Dpb {
    pub const fn new() -> Self {
        Self {
            initialised: false,
            buffer: [DpbPicture { data: 0, pic_num: 0, frame_num: 0, pic_order_cnt: 0, status: 0, to_be_displayed: false, pic_id: 0, num_err_mbs: 0, is_idr: false }; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
            list: [None; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
            current_out: 0,
            out_buf: [OutPicture { data: 0, pic_id: 0, num_err_mbs: 0, is_idr: false }; MAX_NUM_REF_IDX_L0_ACTIVE + 1],
            num_out: 0,
            out_index: 0,
            max_ref_frames: 0,
            dpb_size: 0,
            max_frame_num: 0,
            max_long_term_frame_idx: 0,
            num_ref_frames: 0,
            fullness: 0,
            prev_ref_frame_num: 0,
            last_contains_mmco5: false,
            no_reordering: false,
            flushed: false,
        }
    }

    /// 그림 `n` 장 자리를 잡는다 (원본 `h264bsdInitDpb`). 작업 영역 `arena_len` 바이트에 `(dpb_size+1)` 장이 안 들어가면 `MEMORY_ALLOCATION_ERROR`
    pub fn init(&mut self, pic_size_in_mbs: u32, dpb_size: u32, max_ref_frames: u32, max_frame_num: u32, no_reordering: bool, arena_len: usize) -> u32 {
        self.max_long_term_frame_idx = NO_LONG_TERM_FRAME_INDICES;
        self.max_ref_frames = max_ref_frames.max(1);
        self.dpb_size = if no_reordering { self.max_ref_frames } else { dpb_size };
        self.max_frame_num = max_frame_num;
        self.no_reordering = no_reordering;
        self.fullness = 0;
        self.num_ref_frames = 0;
        self.prev_ref_frame_num = 0;
        self.buffer = [DpbPicture::default(); MAX_NUM_REF_IDX_L0_ACTIVE + 1];
        self.list = [None; MAX_NUM_REF_IDX_L0_ACTIVE + 1];
        self.initialised = false;
        let pic_bytes = pic_size_in_mbs as usize * 384;
        if self.dpb_size as usize + 1 > MAX_NUM_REF_IDX_L0_ACTIVE + 1 || (self.dpb_size as usize + 1) * pic_bytes > arena_len {
            return MEMORY_ALLOCATION_ERROR;
        }
        for i in 0..=self.dpb_size as usize {
            self.buffer[i].data = (i * pic_bytes) as u32;
        }
        self.initialised = true;
        self.num_out = 0;
        self.out_index = 0;
        OK
    }

    pub fn init_ref_pic_list(&mut self) {
        for i in 0..self.num_ref_frames as usize {
            self.list[i] = Some(i);
        }
    }

    /// 참조 번호 `index` 그림의 위치, 없으면 `None`
    pub fn get_ref_pic_data(&self, index: u32) -> Option<u32> {
        if index > 16 {
            return None;
        }
        let b = self.list[index as usize]?;
        if !is_existing(&self.buffer[b]) {
            return None;
        }
        Some(self.buffer[b].data)
    }

    /// 새로 해독할 그림 자리를 정한다 (원본 `h264bsdAllocateDpbImage`)
    pub fn allocate_image(&mut self) -> u32 {
        self.current_out = self.dpb_size as usize;
        self.buffer[self.current_out].data
    }

    fn find_dpb_pic(&self, pic_num: i32, is_short: bool) -> i32 {
        let mut i = 0usize;
        while i < self.max_ref_frames as usize {
            let b = &self.buffer[i];
            let hit = if is_short { is_short_term(b) } else { is_long_term(b) };
            if hit && b.pic_num == pic_num {
                return i as i32;
            }
            i += 1;
        }
        -1
    }

    fn set_pic_nums(&mut self, curr_frame_num: u32) {
        for i in 0..self.num_ref_frames as usize {
            if is_short_term(&self.buffer[i]) {
                let wrap = if self.buffer[i].frame_num > curr_frame_num { self.buffer[i].frame_num as i32 - self.max_frame_num as i32 } else { self.buffer[i].frame_num as i32 };
                self.buffer[i].pic_num = wrap;
            }
        }
    }

    fn set_unused(&mut self, i: usize) {
        self.buffer[i].status = UNUSED;
    }

    fn release(&mut self, i: usize) {
        self.set_unused(i);
        self.num_ref_frames -= 1;
        if !self.buffer[i].to_be_displayed {
            self.fullness -= 1;
        }
    }

    /// 참조 목록 재배열 (원본 `h264bsdReorderRefPicList`)
    pub fn reorder_ref_pic_list(&mut self, order: &RefPicListReordering, curr_frame_num: u32, num_ref_idx_active: u32) -> u32 {
        self.set_pic_nums(curr_frame_num);
        if order.ref_pic_list_reordering_flag_l0 == 0 {
            return OK;
        }
        let mut ref_idx = 0usize;
        let mut pic_num_pred = curr_frame_num;
        let mut i = 0usize;
        while order.command[i].reordering_of_pic_nums_idc < 3 {
            let cmd = &order.command[i];
            let (pic_num, is_short);
            if cmd.reordering_of_pic_nums_idc < 2 {
                let mut no_wrap;
                if cmd.reordering_of_pic_nums_idc == 0 {
                    no_wrap = pic_num_pred as i32 - cmd.abs_diff_pic_num as i32;
                    if no_wrap < 0 {
                        no_wrap += self.max_frame_num as i32;
                    }
                } else {
                    no_wrap = pic_num_pred.wrapping_add(cmd.abs_diff_pic_num) as i32;
                    if no_wrap >= self.max_frame_num as i32 {
                        no_wrap -= self.max_frame_num as i32;
                    }
                }
                pic_num_pred = no_wrap as u32;
                let mut pn = no_wrap;
                if no_wrap as u32 > curr_frame_num {
                    pn -= self.max_frame_num as i32;
                }
                pic_num = pn;
                is_short = true;
            } else {
                pic_num = cmd.long_term_pic_num as i32;
                is_short = false;
            }
            let index = self.find_dpb_pic(pic_num, is_short);
            if index < 0 || !is_existing(&self.buffer[index as usize]) {
                return NOK;
            }
            let index = index as usize;
            let n = num_ref_idx_active as usize;
            let mut j = n;
            while j > ref_idx {
                self.list[j] = self.list[j - 1];
                j -= 1;
            }
            self.list[ref_idx] = Some(index);
            ref_idx += 1;
            let mut k = ref_idx;
            for j in ref_idx..=n {
                if self.list[j] != Some(index) {
                    self.list[k] = self.list[j];
                    k += 1;
                }
            }
            i += 1;
        }
        OK
    }

    fn mmco1(&mut self, curr_pic_num: u32, diff: u32) -> u32 {
        let pic_num = curr_pic_num as i32 - diff as i32;
        let index = self.find_dpb_pic(pic_num, true);
        if index < 0 {
            return NOK;
        }
        self.release(index as usize);
        OK
    }

    fn mmco2(&mut self, long_term_pic_num: u32) -> u32 {
        let index = self.find_dpb_pic(long_term_pic_num as i32, false);
        if index < 0 {
            return NOK;
        }
        self.release(index as usize);
        OK
    }

    fn mmco3(&mut self, curr_pic_num: u32, diff: u32, long_term_frame_idx: u32) -> u32 {
        if self.max_long_term_frame_idx == NO_LONG_TERM_FRAME_INDICES || long_term_frame_idx > self.max_long_term_frame_idx {
            return NOK;
        }
        for i in 0..self.max_ref_frames as usize {
            if is_long_term(&self.buffer[i]) && self.buffer[i].pic_num as u32 == long_term_frame_idx {
                self.release(i);
                break;
            }
        }
        let pic_num = curr_pic_num as i32 - diff as i32;
        let index = self.find_dpb_pic(pic_num, true);
        if index < 0 {
            return NOK;
        }
        let index = index as usize;
        if !is_existing(&self.buffer[index]) {
            return NOK;
        }
        self.buffer[index].status = LONG_TERM;
        self.buffer[index].pic_num = long_term_frame_idx as i32;
        OK
    }

    fn mmco4(&mut self, max_long_term_frame_idx: u32) -> u32 {
        self.max_long_term_frame_idx = max_long_term_frame_idx;
        for i in 0..self.max_ref_frames as usize {
            if is_long_term(&self.buffer[i]) && (self.buffer[i].pic_num as u32 > max_long_term_frame_idx || self.max_long_term_frame_idx == NO_LONG_TERM_FRAME_INDICES) {
                self.release(i);
            }
        }
        OK
    }

    fn mmco5(&mut self) -> u32 {
        for i in 0..16 {
            if is_reference(&self.buffer[i]) {
                self.set_unused(i);
                if !self.buffer[i].to_be_displayed {
                    self.fullness -= 1;
                }
            }
        }
        while self.output_picture() == OK {}
        self.num_ref_frames = 0;
        self.max_long_term_frame_idx = NO_LONG_TERM_FRAME_INDICES;
        self.prev_ref_frame_num = 0;
        OK
    }

    fn mmco6(&mut self, frame_num: u32, pic_order_cnt: i32, long_term_frame_idx: u32) -> u32 {
        if self.max_long_term_frame_idx == NO_LONG_TERM_FRAME_INDICES || long_term_frame_idx > self.max_long_term_frame_idx {
            return NOK;
        }
        for i in 0..self.max_ref_frames as usize {
            if is_long_term(&self.buffer[i]) && self.buffer[i].pic_num as u32 == long_term_frame_idx {
                self.release(i);
                break;
            }
        }
        if self.num_ref_frames < self.max_ref_frames {
            let c = self.current_out;
            self.buffer[c].frame_num = frame_num;
            self.buffer[c].pic_num = long_term_frame_idx as i32;
            self.buffer[c].pic_order_cnt = pic_order_cnt;
            self.buffer[c].status = LONG_TERM;
            self.buffer[c].to_be_displayed = !self.no_reordering;
            self.num_ref_frames += 1;
            self.fullness += 1;
            OK
        } else {
            NOK
        }
    }

    fn sliding_window(&mut self) -> u32 {
        if self.num_ref_frames < self.max_ref_frames {
            return OK;
        }
        let mut index: i32 = -1;
        let mut pic_num = 0i32;
        for i in 0..self.num_ref_frames as usize {
            if is_short_term(&self.buffer[i]) && (self.buffer[i].pic_num < pic_num || index == -1) {
                index = i as i32;
                pic_num = self.buffer[i].pic_num;
            }
        }
        if index >= 0 {
            self.release(index as usize);
            return OK;
        }
        NOK
    }

    /// 해독을 마친 그림의 참조 표시 (원본 `h264bsdMarkDecRefPic`). `image_data` = 그림 위치
    #[allow(clippy::too_many_arguments)]
    pub fn mark_dec_ref_pic(&mut self, mark: Option<&DecRefPicMarking>, image_data: u32, frame_num: u32, pic_order_cnt: i32, is_idr: bool, current_pic_id: u32, num_err_mbs: u32) -> u32 {
        let mut frame_num = frame_num;
        if image_data != self.buffer[self.current_out].data {
            return NOK;
        }
        self.last_contains_mmco5 = false;
        let mut status = OK;
        let to_be_displayed = !self.no_reordering;
        let c = self.current_out;
        match mark {
            None => {
                self.buffer[c].status = UNUSED;
                self.buffer[c].frame_num = frame_num;
                self.buffer[c].pic_num = frame_num as i32;
                self.buffer[c].pic_order_cnt = pic_order_cnt;
                self.buffer[c].to_be_displayed = to_be_displayed;
                if !self.no_reordering {
                    self.fullness += 1;
                }
            }
            Some(m) if is_idr => {
                self.num_out = 0;
                self.out_index = 0;
                self.mmco5();
                if m.no_output_of_prior_pics_flag != 0 || self.no_reordering {
                    self.num_out = 0;
                    self.out_index = 0;
                }
                if m.long_term_reference_flag != 0 {
                    self.buffer[c].status = LONG_TERM;
                    self.max_long_term_frame_idx = 0;
                } else {
                    self.buffer[c].status = SHORT_TERM;
                    self.max_long_term_frame_idx = NO_LONG_TERM_FRAME_INDICES;
                }
                self.buffer[c].frame_num = 0;
                self.buffer[c].pic_num = 0;
                self.buffer[c].pic_order_cnt = 0;
                self.buffer[c].to_be_displayed = to_be_displayed;
                self.fullness = 1;
                self.num_ref_frames = 1;
            }
            Some(m) => {
                let mut marked_long = false;
                if m.adaptive_ref_pic_marking_mode_flag != 0 {
                    let mut i = 0usize;
                    while m.operation[i].memory_management_control_operation != 0 {
                        let op = &m.operation[i];
                        match op.memory_management_control_operation {
                            1 => status = self.mmco1(frame_num, op.difference_of_pic_nums),
                            2 => status = self.mmco2(op.long_term_pic_num),
                            3 => status = self.mmco3(frame_num, op.difference_of_pic_nums, op.long_term_frame_idx),
                            4 => status = self.mmco4(op.max_long_term_frame_idx),
                            5 => {
                                status = self.mmco5();
                                self.last_contains_mmco5 = true;
                                frame_num = 0;
                            }
                            6 => {
                                status = self.mmco6(frame_num, pic_order_cnt, op.long_term_frame_idx);
                                if status == OK {
                                    marked_long = true;
                                }
                            }
                            _ => status = NOK,
                        }
                        if status != OK {
                            break;
                        }
                        i += 1;
                    }
                } else {
                    status = self.sliding_window();
                }
                if !marked_long {
                    if self.num_ref_frames < self.max_ref_frames {
                        self.buffer[c].frame_num = frame_num;
                        self.buffer[c].pic_num = frame_num as i32;
                        self.buffer[c].pic_order_cnt = pic_order_cnt;
                        self.buffer[c].status = SHORT_TERM;
                        self.buffer[c].to_be_displayed = to_be_displayed;
                        self.fullness += 1;
                        self.num_ref_frames += 1;
                    } else {
                        status = NOK;
                    }
                }
            }
        }
        self.buffer[c].is_idr = is_idr;
        self.buffer[c].pic_id = current_pic_id;
        self.buffer[c].num_err_mbs = num_err_mbs;
        if self.no_reordering {
            let n = self.num_out as usize;
            self.out_buf[n] = OutPicture { data: self.buffer[c].data, is_idr: self.buffer[c].is_idr, pic_id: self.buffer[c].pic_id, num_err_mbs: self.buffer[c].num_err_mbs };
            self.num_out += 1;
        } else {
            while self.fullness > self.dpb_size {
                let _ = self.output_picture();
            }
        }
        let n = self.dpb_size as usize + 1;
        shell_sort(&mut self.buffer, n);
        status
    }

    /// 프레임 번호 건너뜀을 메운다 (원본 `h264bsdCheckGapsInFrameNum`)
    pub fn check_gaps_in_frame_num(&mut self, frame_num: u32, is_ref_pic: bool, gaps_allowed: bool) -> u32 {
        self.num_out = 0;
        self.out_index = 0;
        if !gaps_allowed {
            return OK;
        }
        let ds = self.dpb_size as usize;
        if frame_num != self.prev_ref_frame_num && frame_num != (self.prev_ref_frame_num + 1) % self.max_frame_num {
            let mut unused = (self.prev_ref_frame_num + 1) % self.max_frame_num;
            let tmp = self.buffer[ds].data;
            loop {
                self.set_pic_nums(unused);
                if self.sliding_window() != OK {
                    return NOK;
                }
                while self.fullness >= self.dpb_size {
                    let _ = self.output_picture();
                }
                self.buffer[ds].status = NON_EXISTING;
                self.buffer[ds].frame_num = unused;
                self.buffer[ds].pic_num = unused as i32;
                self.buffer[ds].pic_order_cnt = 0;
                self.buffer[ds].to_be_displayed = false;
                self.fullness += 1;
                self.num_ref_frames += 1;
                shell_sort(&mut self.buffer, ds + 1);
                unused = (unused + 1) % self.max_frame_num;
                if unused == frame_num {
                    break;
                }
            }
            if self.num_out != 0 {
                let mut i = 0;
                while i < self.num_out as usize {
                    if self.out_buf[i].data == self.buffer[ds].data {
                        let mut k = 0;
                        while k < ds {
                            if self.buffer[k].data == tmp {
                                self.buffer[k].data = self.buffer[ds].data;
                                self.buffer[ds].data = tmp;
                                break;
                            }
                            k += 1;
                        }
                        break;
                    }
                    i += 1;
                }
            }
        } else if is_ref_pic && frame_num == self.prev_ref_frame_num {
            return NOK;
        }
        if is_ref_pic {
            self.prev_ref_frame_num = frame_num;
        } else if frame_num != self.prev_ref_frame_num {
            self.prev_ref_frame_num = (frame_num + self.max_frame_num - 1) % self.max_frame_num;
        }
        OK
    }

    fn find_smallest_poc(&self) -> Option<usize> {
        let mut poc = 0x7FFF_FFFFi32;
        let mut r = None;
        for i in 0..=self.dpb_size as usize {
            if self.buffer[i].to_be_displayed && self.buffer[i].pic_order_cnt < poc {
                r = Some(i);
                poc = self.buffer[i].pic_order_cnt;
            }
        }
        r
    }

    fn output_picture(&mut self) -> u32 {
        if self.no_reordering {
            return NOK;
        }
        let Some(t) = self.find_smallest_poc() else { return NOK };
        let n = self.num_out as usize;
        let b = self.buffer[t];
        self.out_buf[n] = OutPicture { data: b.data, is_idr: b.is_idr, pic_id: b.pic_id, num_err_mbs: b.num_err_mbs };
        self.num_out += 1;
        self.buffer[t].to_be_displayed = false;
        if !is_reference(&self.buffer[t]) {
            self.fullness -= 1;
        }
        OK
    }

    /// 다음 출력 그림 (원본 `h264bsdDpbOutputPicture`)
    pub fn output_picture_next(&mut self) -> Option<OutPicture> {
        if self.out_index < self.num_out {
            let p = self.out_buf[self.out_index as usize];
            self.out_index += 1;
            Some(p)
        } else {
            None
        }
    }

    pub fn flush(&mut self) {
        if self.initialised {
            self.flushed = true;
            while self.output_picture() == OK {}
        }
    }
}

impl Default for Dpb {
    fn default() -> Self {
        Self::new()
    }
}

fn compare_pictures(p1: &DpbPicture, p2: &DpbPicture) -> i32 {
    if !is_reference(p1) && !is_reference(p2) {
        if p1.to_be_displayed && !p2.to_be_displayed {
            -1
        } else if !p1.to_be_displayed && p2.to_be_displayed {
            1
        } else {
            0
        }
    } else if !is_reference(p2) {
        -1
    } else if !is_reference(p1) {
        1
    } else if is_short_term(p1) && is_short_term(p2) {
        if p1.pic_num > p2.pic_num {
            -1
        } else if p1.pic_num < p2.pic_num {
            1
        } else {
            0
        }
    } else if is_short_term(p1) {
        -1
    } else if is_short_term(p2) {
        1
    } else if p1.pic_num > p2.pic_num {
        1
    } else if p1.pic_num < p2.pic_num {
        -1
    } else {
        0
    }
}

fn shell_sort(pic: &mut [DpbPicture], num: usize) {
    let mut step = 7usize;
    while step != 0 {
        for i in step..num {
            let tmp = pic[i];
            let mut j = i;
            while j >= step && compare_pictures(&pic[j - step], &tmp) > 0 {
                pic[j] = pic[j - step];
                j -= step;
            }
            pic[j] = tmp;
        }
        step >>= 1;
    }
}

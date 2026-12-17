// made in Kim.T.W. 수정일 : 2026-11-28
//! 그림 대기열(DPB)·참조 목록·표시(marking) — **담당: refs 에이전트**. 출력 순서 바꾸기는 `reorder.rs`(같은 담당).
//!
//! 원본:
//! - `decoder/core/src/manage_dec_ref.cpp`: `SetUnRef` (69) `WelsResetRefPic` (106) `WrapShortRefPicNum` (258) `WelsInitBSliceRefList` (278) `WelsInitRefList` (405)
//!   `WelsReorderRefList` (431) `WelsReorderRefList2` (527, CABAC·비 Baseline 일 때 `InitRefPicList` 가 이쪽을 부름) `WelsMarkAsRef` (631) `MMCO` (710) `MMCOProcess` (736)
//!   `SlidingWindow` (822) `WelsDelShort/LongFromList(SetUnref)` (844~902) `AddShortTermToList` (904) `AddLongTermToList` (929) `MarkAsLongTerm` (959),
//! - `decoder/core/src/pic_queue.cpp`: `AllocPicture` (62) `PrefetchPic` (184),
//! - `decoder/core/src/decoder.cpp`: `CreatePicBuff` (63) `IncreasePicBuff` (108) `DecreasePicBuff` (174) `DestroyPicBuff` (266) `WelsRequestMem` (473) `GetTargetRefListSize` (446),
//! - `decoder_core.cpp`: `InitRefPicList` (2465), `AllocPicBuffOnNewSeqBegin` (2329, 그림 대기열 부분).
//!
//! 제외(9.0.23 에서 안 쓰임): `WelsCheckAndRecoverForFutureDecoding`·`RemainOneBufferInDpbForEC`·`MarkECFrameAsRef` (오류 은폐 꺼짐 → 늘 `ERR_NONE`/오류 그대로 돌려줌),
//! `WelsResetRefPicWithoutUnRef`·`WelsReleaseDroppedRefs`·`PrefetchPicForThread` (다중 스레드 전용), `GetLTRFrameIndex` (`LONG_TERM_REF` 에서 EC 용).
//!
//! 이 모듈이 부르는 것: `types`, `inter::create_implicit_weight_table` (B 슬라이스 한 곳), `reorder::reset_reorder_buffers` (그림 대기열 파괴 때 순서 바꾸기 상태 리셋).
//! 이 모듈을 부르는 것: `dcore`(`alloc_pic_buff_on_new_seq_begin`·`prefetch_pic`·`init_ref_pic_list`·`mark_as_ref`), `reorder`(`release_pic_ref`).
//!
//! ## 포인터 → 번호 대응
//! 원본 `PPicture` = `Dec::pics` 안 칸 번호 `u8` (`Option<u8>` = NULL 가능). 같은 칸 번호가 `pic_mb` 구간(`pic_mb_base`)과 `pic_buff_idx` 를 정한다.
//! 원본 `pSetUnRef` 함수 포인터(NULL 아님 = "출력 대기가 풀리면 해제") = [`RefState::unref_armed`].
//! `pCtx->pCurDqLayer->...sSliceHeader` = `Dec::dq.sh`, `pRefPicMarking`/`pRefPicListReordering` = `dq.sh.ref_marking`/`ref_pic_list_reordering` (AVC 에서는 마지막 슬라이스 머리 = 같은 값),
//! `pCtx->pSps`/`pPps` = `Dec::sps`/`pps`, `pCtx->eSliceType` = `Dec::slice_type`, `pCtx->iFrameNum` = `Dec::frame_num`, `pCtx->pDec` = `Dec::dec_pic`.
//!
//! **그림 영역**: `Dec::pix` 를 새 시퀀스마다 처음부터 bump 로 나눈다 (`Picture::buf_off`/`data_off`). 원본 `AllocPicture` 처럼 면 전체를 128 로 채운다.
//! 같은 해상도에서 장수만 바뀌는 경우(`IncreasePicBuff`/`DecreasePicBuff`)는 원본처럼 기존 그림 내용을 보존한다 (그림은 오프셋으로 가리키므로 자리 이동은 칸 번호 회전만).
//! 그림별 MB 정보 구간: `pic_mb_base(pic)` = `pic as usize * self.pic_mb_count`.
#![allow(clippy::too_many_arguments, clippy::needless_range_loop, clippy::collapsible_if)]

use super::errors::*;
use super::types::*;

/// 이미 사라진 그림을 가리키는 칸 번호 (원본의 매달린 포인터. 절대 읽히지 않고 "NULL 이 아님"으로만 셈)
pub const DANGLING: u8 = 255;

/// refs 전용 상태
#[derive(Clone, Copy, Default)]
pub struct RefState {
    /// `pCtx->iPicQueueNumber` (`WelsRequestMem` 이 `num_ref_frames + 2` 로 정함; 재배열 상한 계산에 씀)
    pub pic_queue_number: i32,
    /// 칸마다 `pPic->pSetUnRef != NULL` (참조 해제를 출력 해제 때까지 미룸)
    pub unref_armed: [bool; PIC_QUEUE_MAX],
    /// `m_iLastBufferedIdx` (`BufferingReadyPicture` 가 마지막으로 채운 칸; `pCtx == NULL` 경로에서만 쓰여 9.0.23 에서는 읽히지 않음)
    pub last_buffered_idx: usize,
}

/// `WELS_ALIGN(x, 32)`
#[inline]
fn align32(x: usize) -> usize {
    (x + (PICTURE_RESOLUTION_ALIGNMENT - 1)) & !(PICTURE_RESOLUTION_ALIGNMENT - 1)
}

impl Dec<'_> {
    /// 그림 `pic` 의 MB 정보 구간 시작 (`pic_mb` 안 인덱스)
    pub fn pic_mb_base(&self, pic: u8) -> usize {
        usize::from(pic) * self.pic_mb_count
    }

    #[inline]
    fn pic(&self, p: u8) -> &Picture {
        &self.pics[(usize::from(p)).min(PIC_QUEUE_MAX - 1)]
    }
    #[inline]
    fn pic_mut(&mut self, p: u8) -> &mut Picture {
        &mut self.pics[(usize::from(p)).min(PIC_QUEUE_MAX - 1)]
    }
    /// 목록 칸이 비어 있으면 0 (원본은 NULL 역참조 = 충돌; 정상 상태에서는 일어나지 않음)
    #[inline]
    fn poc_of(&self, p: Option<u8>) -> i32 {
        p.map_or(0, |i| self.pic(i).frame_poc)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 그림 대기열 (pic_queue.cpp, decoder.cpp)
    // -----------------------------------------------------------------------------------------------------------------

    /// 그림 한 장의 (둘레 포함) 바이트 수와 (휘도 면 크기, 색차 면 크기, 줄 간격): 원본 `AllocPicture` (pic_queue.cpp:62) 의 크기 계산
    fn pic_layout(pw: usize, ph: usize) -> (usize, usize, usize, usize) {
        let aw = align32(pw + 2 * PADDING_LENGTH);
        let ah = align32(ph + 2 * PADDING_LENGTH);
        let luma = aw * ah;
        let chroma = (aw >> 1) * (ah >> 1);
        (luma + 2 * chroma, luma, chroma, aw)
    }

    /// 원본 `AllocPicture` (pic_queue.cpp:62): 칸 `idx` 에 그림을 만든다. 면 영역은 `pix` 의 bump 자리 `bump` 번째, 면 전체를 128 로 채움, MB 정보 구간은 0 으로.
    fn init_picture(&mut self, idx: usize, bump: usize, pw: usize, ph: usize) {
        let (total, luma, chroma, aw) = Self::pic_layout(pw, ph);
        let base = bump * total;
        if let Some(area) = self.pix.get_mut(base..base + total) {
            area.fill(128);
        }
        let ls1 = aw >> 1;
        let b0 = base;
        let b1 = base + luma;
        let b2 = b1 + chroma;
        let p = Picture {
            buf_off: [b0, b1, b2],
            data_off: [b0 + (1 + aw) * PADDING_LENGTH, b1 + (((1 + ls1) * PADDING_LENGTH) >> 1), b2 + (((1 + ls1) * PADDING_LENGTH) >> 1)],
            linesize: [aw as i32, ls1 as i32, ls1 as i32],
            width_in_pixel: pw as i32,
            height_in_pixel: ph as i32,
            frame_num: -1,
            ref_count: 0,
            ..Picture::default()
        };
        self.pics[idx] = p;
        self.refs.unref_armed[idx] = false;
        let cnt = self.pic_mb_count;
        if let Some(blk) = self.pic_mb.get_mut(idx * cnt..(idx + 1) * cnt) {
            blk.fill(PicMb::default());
        }
    }

    /// 원본 `WelsRequestMem` (decoder.cpp:473) 의 그림 대기열 부분 + `CreatePicBuff`/`IncreasePicBuff`/`DecreasePicBuff`/`DestroyPicBuff` + `AllocPicture`:
    /// 새 시퀀스(해상도·참조 수 바뀜)에서 그림 `num_ref_frames + 2` 장을 `self.pix` 에 배치. 영역이 모자라면 `ERR_INFO_OUT_OF_MEMORY` (그리고 호출 쪽이 `DS_OUT_OF_MEMORY`).
    /// 이미 같은 크기·장수면 그대로 두고 `Ok(false)`, 다시 배치했으면 `Ok(true)` (원본 `bReallocFlag`).
    /// (`SyncPictureResolutionExt` 안에서 `InitialDqLayersContext` 앞에 불림. `AllocPicBuffOnNewSeqBegin` 의 `WelsResetRefPic` 는 [`Self::alloc_pic_buff_on_new_seq_begin`].)
    pub fn request_pic_buffers(&mut self, mb_width: i32, mb_height: i32) -> R<bool> {
        if mb_width <= 0 || mb_height <= 0 || mb_width > 4096 || mb_height > 4096 {
            return Err(ERR_INFO_INVALID_PARAM);
        }
        let pw = (mb_width as usize) << 4;
        let ph = (mb_height as usize) << 4;
        // GetTargetRefListSize: num_ref_frames + 2 (스레드 수 1). LONG_TERM_REF 에서 최소 2
        let size = self.sps.num_ref_frames.saturating_add(2).max(2);
        self.refs.pic_queue_number = size;
        let have_buff = self.pic_capacity > 0;
        let need_change = !(have_buff && self.pic_capacity as i64 == i64::from(size));
        if self.have_got_memory && pw as i32 == self.img_width_in_pixel && ph as i32 == self.img_height_in_pixel && !need_change {
            return Ok(false);
        }
        // sync update pRefList
        self.reset_ref_pic();

        let mbc = (mb_width as usize) * (mb_height as usize);
        let (total, _, _, _) = Self::pic_layout(pw, ph);
        let size_u = size as usize;
        if self.have_got_memory && pw as i32 == self.img_width_in_pixel && ph as i32 == self.img_height_in_pixel && have_buff && self.pic_capacity as i64 != i64::from(size) {
            if self.pic_capacity < size_u {
                self.increase_pic_buff(size_u, pw, ph, total)?;
            } else {
                self.decrease_pic_buff(size_u);
            }
        } else {
            // DestroyPicBuff: 순서 바꾸기 대기열도 비움 (원본 decoder.cpp:269)
            self.reset_reorder_buffers(false);
            self.pic_capacity = 0;
            self.pic_current_idx = 0;
            self.last_dec_pic.previous_decoded_picture_in_dpb = None;
            for e in self.ref_pic.ref_list.iter_mut().flatten() {
                if e.is_some() {
                    *e = Some(DANGLING); // 부서진 그림을 가리키던 칸 (원본은 매달린 포인터: NULL 은 아님)
                }
            }
            // CreatePicBuff
            if size_u > PIC_QUEUE_MAX {
                return Err(ERR_INFO_OUT_OF_MEMORY);
            }
            if size_u * total > self.pix.len() || size_u * mbc > self.pic_mb.len() {
                return Err(ERR_INFO_OUT_OF_MEMORY);
            }
            self.pic_mb_count = mbc;
            for i in 0..size_u {
                self.init_picture(i, i, pw, ph);
            }
            self.pic_capacity = size_u;
            self.pic_current_idx = 0;
            self.core.pix_used = size_u * total;
        }
        self.img_width_in_pixel = pw as i32;
        self.img_height_in_pixel = ph as i32;
        self.have_got_memory = true;
        self.dec_pic = None; // need prefetch a new pic due to spatial size changed
        Ok(true)
    }

    /// `decoder_core.cpp:2329 AllocPicBuffOnNewSeqBegin` 의 그림 쪽: `WelsResetRefPic` + 활성 SPS 크기로 [`Self::request_pic_buffers`].
    /// (`InitialDqLayersContext` 는 dcore 가 이어서 부름. dcore 가 `sync_picture_resolution` 안에서 `reset_ref_pic` 을 따로 부르면 이 함수 대신 `request_pic_buffers` 만 써도 됨.)
    pub fn alloc_pic_buff_on_new_seq_begin(&mut self) -> R<bool> {
        self.reset_ref_pic();
        let (w, h) = (self.sps.mb_width as i32, self.sps.mb_height as i32);
        self.request_pic_buffers(w, h)
    }

    /// 원본 `IncreasePicBuff` (decoder.cpp:108): 같은 해상도에서 장수를 늘림. 기존 그림(내용·`iRefCount`·`pSetUnRef` 포함)은 그대로, 새 칸만 만든다.
    fn increase_pic_buff(&mut self, new_size: usize, pw: usize, ph: usize, total: usize) -> R<()> {
        let old = self.pic_capacity;
        if new_size > PIC_QUEUE_MAX || new_size * self.pic_mb_count > self.pic_mb.len() {
            self.reset_reorder_buffers(false); // 실패 때 새 대기열을 DestroyPicBuff 로 부수면서 부르는 리셋
            return Err(ERR_INFO_OUT_OF_MEMORY);
        }
        // 새 그림마다 겹치지 않는 면 자리를 먼저 모두 찾아 둔다 (모자라면 아무것도 바꾸지 않고 실패)
        let mut slots = [0usize; PIC_QUEUE_MAX];
        let mut used = [false; 64];
        for i in 0..old {
            let s = self.pics[i].buf_off[0] / total.max(1);
            if let Some(u) = used.get_mut(s) {
                *u = true;
            }
        }
        let max_slots = (self.pix.len() / total.max(1)).min(used.len());
        for (n, slot) in slots.iter_mut().enumerate().take(new_size).skip(old) {
            let found = (0..max_slots).find(|&s| !used[s]);
            match found {
                Some(s) => {
                    used[s] = true;
                    *slot = s;
                }
                None => {
                    let _ = n;
                    self.reset_reorder_buffers(false);
                    return Err(ERR_INFO_OUT_OF_MEMORY);
                }
            }
        }
        for i in old..new_size {
            self.init_picture(i, slots[i], pw, ph);
        }
        self.pic_capacity = new_size;
        self.core.pix_used = self.core.pix_used.max(new_size * total);
        Ok(())
    }

    /// 원본 `DecreasePicBuff` (decoder.cpp:174): 같은 해상도에서 장수를 줄임. 직전에 해독한 그림이 잘려 나갈 칸에 있으면 0 번 칸으로 옮기고 나머지를 한 칸씩 민다.
    /// 모든 남은 그림의 참조 표시를 풀고(`iRefCount` 도 0), 그림들이 가진 참조 그림 목록도 비운다. 순서 바꾸기 대기열도 비운다.
    fn decrease_pic_buff(&mut self, new_size: usize) {
        let old = self.pic_capacity;
        self.reset_reorder_buffers(false);
        let mut prev_idx = old;
        if let Some(p) = self.last_dec_pic.previous_decoded_picture_in_dpb {
            if (usize::from(p)) < old {
                prev_idx = usize::from(p);
            }
        }
        let rotated = prev_idx < old && prev_idx >= new_size;
        // 이전 ref_list 칸(원본: 그림 포인터)이 가리키던 그림의 새 칸 번호 (잘려 나간 그림은 없음)
        for list in 0..LIST_A {
            for e in self.ref_pic.ref_list[list].iter_mut() {
                *e = e.and_then(|o| {
                    let o = usize::from(o);
                    let n = if rotated { if o == prev_idx { Some(0) } else if o + 1 < new_size { Some(o + 1) } else { None } } else if o < new_size { Some(o) } else { None };
                    // 잘려 나간 그림 = 원본에서는 매달린 포인터(NULL 아님) — 칸 번호 DANGLING
                    Some(n.map_or(DANGLING, |v| v as u8))
                });
            }
        }
        if rotated {
            // new[0] = old[prev], new[1..] = old[0..new-1)
            self.pics[..=prev_idx].rotate_right(1);
            self.refs.unref_armed[..=prev_idx].rotate_right(1);
            let cnt = self.pic_mb_count;
            if let Some(blk) = self.pic_mb.get_mut(..(prev_idx + 1) * cnt) {
                blk.rotate_right(cnt);
            }
            self.pic_current_idx = 0;
            self.last_dec_pic.previous_decoded_picture_in_dpb = Some(0);
        } else {
            self.pic_current_idx = if prev_idx < new_size { prev_idx } else { 0 };
        }
        // update references due to allocation changes: 모든 참조의 참조를 비움 (oss-buzz 14423)
        for i in 0..new_size {
            for list in 0..LIST_A {
                let mut j = 0;
                while j < MAX_DPB_COUNT && self.pics[i].ref_pic[list][j].is_some() {
                    self.pics[i].ref_pic[list][j] = None;
                    j += 1;
                }
            }
        }
        for i in 0..new_size {
            let p = &mut self.pics[i];
            p.used_as_ref = false;
            p.is_long_ref = false;
            p.ref_count = 0;
            p.is_complete = false;
            self.refs.unref_armed[i] = false;
        }
        for i in new_size..PIC_QUEUE_MAX {
            self.pics[i] = Picture::default();
            self.refs.unref_armed[i] = false;
        }
        self.pic_capacity = new_size;
    }

    /// 원본 `PrefetchPic` (pic_queue.cpp:184): 쓰이지 않는(`!used_as_ref && ref_count <= 0`) 다음 그림 번호. 없으면 `None`
    pub fn prefetch_pic(&mut self) -> Option<u8> {
        let cap = self.pic_capacity.min(PIC_QUEUE_MAX);
        if cap == 0 {
            return None;
        }
        let free = |p: &Picture| !p.used_as_ref && p.ref_count <= 0;
        let mut found = None;
        let mut idx = self.pic_current_idx + 1;
        while idx < cap {
            if free(&self.pics[idx]) {
                found = Some(idx);
                break;
            }
            idx += 1;
        }
        if let Some(i) = found {
            self.pic_current_idx = i;
            self.pics[i].pic_buff_idx = i as i32;
            return Some(i as u8);
        }
        idx = 0;
        while idx <= self.pic_current_idx && idx < cap {
            if free(&self.pics[idx]) {
                found = Some(idx);
                break;
            }
            idx += 1;
        }
        // 원본: 못 찾아도 iCurrentIdx = 마지막으로 본 칸 (+1) 이 된다
        self.pic_current_idx = idx;
        if let Some(i) = found {
            self.pics[i].pic_buff_idx = i as i32;
        }
        found.map(|i| i as u8)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 참조 해제·목록 조작 (manage_dec_ref.cpp)
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `SetUnRef` (manage_dec_ref.cpp:69): `iRefCount <= 0` 이면 바로 해제, 아니면 출력 쪽이 놓을 때(`release_pic_ref`) 해제하도록 표시
    pub(super) fn set_unref(&mut self, p: u8) {
        let i = (usize::from(p)).min(PIC_QUEUE_MAX - 1);
        if self.pics[i].ref_count <= 0 {
            let pic = &mut self.pics[i];
            pic.used_as_ref = false;
            pic.is_long_ref = false;
            pic.frame_num = -1;
            pic.frame_wrap_num = -1;
            pic.long_term_frame_idx = -1;
            pic.long_term_pic_num = 0;
            pic.quality_id = 0xFF;
            pic.temporal_id = 0xFF;
            pic.spatial_id = 0xFF;
            pic.sps_id = -1;
            pic.is_complete = false;
            pic.ref_count = 0;
            self.refs.unref_armed[i] = false;
            if pic.slice_type == I_SLICE {
                return;
            }
            let lists = if pic.slice_type == P_SLICE { 1 } else { 2 };
            for k in 0..MAX_DPB_COUNT {
                for list in 0..lists {
                    pic.ref_pic[list][k] = None;
                }
            }
        } else {
            self.refs.unref_armed[i] = true;
        }
    }

    /// 출력 쪽이 그림을 내보낸 뒤 호출 (`--pPic->iRefCount; if (iRefCount <= 0 && pSetUnRef) pSetUnRef(pPic)`: welsDecoderExt.cpp:1112·1182)
    pub(super) fn release_pic_ref(&mut self, idx: usize) {
        if idx >= self.pic_capacity.min(PIC_QUEUE_MAX) {
            return;
        }
        let p = &mut self.pics[idx];
        p.ref_count = p.ref_count.wrapping_sub(1);
        if p.ref_count <= 0 && self.refs.unref_armed[idx] {
            self.set_unref(idx as u8);
        }
    }

    /// 원본 `WelsResetRefPic` (manage_dec_ref.cpp:106): 짧은·긴 참조 목록을 비우고 목록에 있던 그림을 `SetUnRef`
    pub fn reset_ref_pic(&mut self) {
        self.ref_pic.long_ref_count[LIST_0] = 0;
        self.ref_pic.short_ref_count[LIST_0] = 0;
        self.ref_pic.ref_count[LIST_0] = 0;
        self.ref_pic.ref_count[LIST_1] = 0;
        for i in 0..MAX_DPB_COUNT {
            if let Some(p) = self.ref_pic.short_ref_list[LIST_0][i] {
                self.set_unref(p);
                self.ref_pic.short_ref_list[LIST_0][i] = None;
            }
        }
        self.ref_pic.short_ref_count[LIST_0] = 0;
        for i in 0..MAX_DPB_COUNT {
            if let Some(p) = self.ref_pic.long_ref_list[LIST_0][i] {
                self.set_unref(p);
                self.ref_pic.long_ref_list[LIST_0][i] = None;
            }
        }
        self.ref_pic.long_ref_count[LIST_0] = 0;
    }

    /// 원본 `WrapShortRefPicNum` (258): `frame_num` 이 현재보다 크면 한 바퀴 뺀 값을 `frame_wrap_num` 으로
    fn wrap_short_ref_pic_num(&mut self) {
        let max_pic_num = 1i32.wrapping_shl(self.sps.log2_max_frame_num);
        let cur = self.dq.sh.frame_num;
        let cnt = (usize::from(self.ref_pic.short_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        for i in 0..cnt {
            if let Some(p) = self.ref_pic.short_ref_list[LIST_0][i] {
                let pic = self.pic_mut(p);
                pic.frame_wrap_num = if pic.frame_num > cur { pic.frame_num.wrapping_sub(max_pic_num) } else { pic.frame_num };
            }
        }
    }

    /// 원본 `WelsInitBSliceRefList` (278): B 슬라이스의 `ref_list[0]`(POC 작은 쪽 내림차순 → 큰 쪽 오름차순 → 긴 참조) 와 `ref_list[1]`(큰 쪽 → 작은 쪽 → 긴 참조).
    /// (`WelsCheckAndRecoverForFutureDecoding` 은 오류 은폐 꺼짐이라 `ERR_NONE`.)
    pub fn init_b_slice_ref_list(&mut self, poc: i32) -> R<()> {
        self.wrap_short_ref_pic_num();
        self.ref_pic.ref_list = [[None; MAX_DPB_COUNT]; LIST_A];
        let short_cnt = (usize::from(self.ref_pic.short_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        let long_cnt = (usize::from(self.ref_pic.long_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        let mut ls = [None::<u8>; MAX_DPB_COUNT];
        let mut lt = [None::<u8>; MAX_DPB_COUNT];
        let mut ls_n = 0usize;
        let mut lt_n = 0usize;
        for i in 0..short_cnt {
            let p = self.ref_pic.short_ref_list[LIST_0][i];
            if self.poc_of(p) < poc {
                ls[ls_n] = p;
                ls_n += 1;
            }
        }
        for i in (0..short_cnt).rev() {
            let p = self.ref_pic.short_ref_list[LIST_0][i];
            if self.poc_of(p) > poc {
                lt[lt_n] = p;
                lt_n += 1;
            }
        }
        if long_cnt > 1 {
            // long sorts in increasing order (목록 자체를 제자리에서 정렬: 원본과 같음)
            for i in 0..long_cnt {
                for j in (i + 1)..long_cnt {
                    let pj = self.poc_of(self.ref_pic.long_ref_list[LIST_0][j]);
                    let pi = self.poc_of(self.ref_pic.long_ref_list[LIST_0][i]);
                    if pj < pi {
                        self.ref_pic.long_ref_list[LIST_0].swap(i, j);
                    }
                }
            }
        }
        let curr_poc_count = ls_n + lt_n;
        let mut count = 0usize;
        // LIST_0: short
        for &p in ls.iter().take(ls_n) {
            self.ref_pic.ref_list[LIST_0][count] = p;
            count += 1;
        }
        if ls_n > 1 {
            // LIST_0 short sorts in decreasing order
            for i in 0..ls_n {
                for j in (i + 1)..ls_n {
                    let pj = self.poc_of(self.ref_pic.ref_list[LIST_0][j]);
                    let pi = self.poc_of(self.ref_pic.ref_list[LIST_0][i]);
                    if pj > pi {
                        self.ref_pic.ref_list[LIST_0].swap(i, j);
                    }
                }
            }
        }
        for &p in lt.iter().take(lt_n) {
            self.ref_pic.ref_list[LIST_0][count] = p;
            count += 1;
        }
        if lt_n > 1 {
            // LIST_0 "short" (poc 큰 쪽) sorts in increasing order
            for i in ls_n..curr_poc_count {
                for j in (i + 1)..curr_poc_count {
                    let pj = self.poc_of(self.ref_pic.ref_list[LIST_0][j]);
                    let pi = self.poc_of(self.ref_pic.ref_list[LIST_0][i]);
                    if pj < pi {
                        self.ref_pic.ref_list[LIST_0].swap(i, j);
                    }
                }
            }
        }
        // long
        for i in 0..long_cnt {
            if count < MAX_DPB_COUNT {
                self.ref_pic.ref_list[LIST_0][count] = self.ref_pic.long_ref_list[LIST_0][i];
            }
            count += 1;
        }
        self.ref_pic.ref_count[LIST_0] = count as u8;

        count = 0;
        // LIST_1: short
        for &p in lt.iter().take(lt_n) {
            self.ref_pic.ref_list[LIST_1][count] = p;
            count += 1;
        }
        if lt_n > 1 {
            // LIST_1 short sorts in increasing order
            for i in 0..lt_n {
                for j in (i + 1)..lt_n {
                    let pj = self.poc_of(self.ref_pic.ref_list[LIST_1][j]);
                    let pi = self.poc_of(self.ref_pic.ref_list[LIST_1][i]);
                    if pj < pi {
                        self.ref_pic.ref_list[LIST_1].swap(i, j);
                    }
                }
            }
        }
        for &p in ls.iter().take(ls_n) {
            self.ref_pic.ref_list[LIST_1][count] = p;
            count += 1;
        }
        if ls_n > 1 {
            // LIST_1 (poc 작은 쪽) sorts in decreasing order
            for i in lt_n..curr_poc_count {
                for j in (i + 1)..curr_poc_count {
                    let pj = self.poc_of(self.ref_pic.ref_list[LIST_1][j]);
                    let pi = self.poc_of(self.ref_pic.ref_list[LIST_1][i]);
                    if pj > pi {
                        self.ref_pic.ref_list[LIST_1].swap(i, j);
                    }
                }
            }
        }
        for i in 0..long_cnt {
            if count < MAX_DPB_COUNT {
                self.ref_pic.ref_list[LIST_1][count] = self.ref_pic.long_ref_list[LIST_0][i];
            }
            count += 1;
        }
        self.ref_pic.ref_count[LIST_1] = count as u8;
        Ok(())
    }

    /// 원본 `WelsInitRefList` (405): P 슬라이스의 `ref_list[0]` = 짧은 참조(최근 것 먼저) 뒤에 긴 참조, 최대 16 장
    pub fn init_ref_list(&mut self, _poc: i32) -> R<()> {
        self.wrap_short_ref_pic_num();
        self.ref_pic.ref_list[LIST_0] = [None; MAX_DPB_COUNT];
        let mut count = 0usize;
        let short_cnt = usize::from(self.ref_pic.short_ref_count[LIST_0]);
        let mut i = 0;
        while i < short_cnt && count < MAX_REF_PIC_COUNT {
            self.ref_pic.ref_list[LIST_0][count] = self.ref_pic.short_ref_list[LIST_0].get(i).copied().flatten();
            count += 1;
            i += 1;
        }
        let long_cnt = usize::from(self.ref_pic.long_ref_count[LIST_0]);
        i = 0;
        while i < long_cnt && count < MAX_REF_PIC_COUNT {
            self.ref_pic.ref_list[LIST_0][count] = self.ref_pic.long_ref_list[LIST_0].get(i).copied().flatten();
            count += 1;
            i += 1;
        }
        self.ref_pic.ref_count[LIST_0] = count as u8;
        Ok(())
    }

    /// 원본 `WelsReorderRefList` (431, CAVLC 또는 Baseline): 슬라이스 머리의 재배열 구문을 `ref_list` 에 적용
    pub fn reorder_ref_list(&mut self) -> R<()> {
        if self.slice_type == I_SLICE || self.slice_type == SI_SLICE {
            return Ok(());
        }
        let list_count = if self.slice_type == B_SLICE { 2 } else { 1 };
        let max_pic_num = 1i32.wrapping_shl(self.sps.log2_max_frame_num);
        let quality_id = self.dq.nal_header.quality_id;
        for list_idx in 0..list_count {
            let max_ref_idx = self.refs.pic_queue_number.min(MAX_REF_PIC_COUNT as i32);
            let ref_count = self.dq.sh.ref_count[list_idx];
            let mut pred_frame_num = self.dq.sh.frame_num;
            let mut reordering_index: i32 = 0;
            let mut i: i32 = 0;

            if ref_count <= 0 {
                self.error_code = DS_NO_PARAM_SETS; // No any reference for decoding, SHOULD request IDR
                return Err(ERR_INFO_REFERENCE_PIC_LOST);
            }

            if self.dq.sh.ref_pic_list_reordering.ref_pic_list_reordering_flag[list_idx] {
                while reordering_index <= max_ref_idx && reordering_index >= 0 && (reordering_index as usize) < MAX_REF_PIC_COUNT + 1 {
                    let ent = self.dq.sh.ref_pic_list_reordering.reordering[list_idx][reordering_index as usize];
                    if ent.reordering_of_pic_nums_idc == 3 {
                        break;
                    }
                    let idc = ent.reordering_of_pic_nums_idc;
                    if idc < 2 {
                        let abs_diff = (ent.abs_diff_pic_num_minus1 as i32).wrapping_add(1);
                        if idc == 0 {
                            pred_frame_num = pred_frame_num.wrapping_sub(abs_diff);
                        } else {
                            pred_frame_num = pred_frame_num.wrapping_add(abs_diff);
                        }
                        pred_frame_num &= max_pic_num.wrapping_sub(1);

                        i = max_ref_idx - 1;
                        while i >= 0 {
                            if let Some(p) = self.ref_pic.ref_list[list_idx][i as usize] {
                                let pic = self.pic(p);
                                if pic.frame_num == pred_frame_num && !pic.is_long_ref {
                                    if quality_id == pic.quality_id && self.dq.sh.sps_id != pic.sps_id {
                                        self.error_code = DS_NO_PARAM_SETS; // cross-IDR reference frame selection, SHOULD request IDR
                                        return Err(ERR_INFO_REFERENCE_PIC_LOST);
                                    } else {
                                        break;
                                    }
                                }
                            }
                            i -= 1;
                        }
                    } else if idc == 2 {
                        i = max_ref_idx - 1;
                        while i >= 0 {
                            if let Some(p) = self.ref_pic.ref_list[list_idx][i as usize] {
                                let pic = self.pic(p);
                                // 원본: iLongTermFrameIdx 와 uiLongTermPicNum 을 직접 비교
                                if pic.is_long_ref && pic.long_term_frame_idx == i32::from(ent.long_term_pic_num) {
                                    if quality_id == pic.quality_id && self.dq.sh.sps_id != pic.sps_id {
                                        self.error_code = DS_NO_PARAM_SETS;
                                        return Err(ERR_INFO_REFERENCE_PIC_LOST);
                                    } else {
                                        break;
                                    }
                                }
                            }
                            i -= 1;
                        }
                    }
                    if i < 0 {
                        return Err(ERR_INFO_REFERENCE_PIC_LOST);
                    }
                    let rl = &mut self.ref_pic.ref_list[list_idx];
                    let pic = rl[i as usize];
                    let ri = reordering_index as usize;
                    let iu = i as usize;
                    if i > reordering_index {
                        rl.copy_within(ri..iu, ri + 1);
                    } else if i < reordering_index {
                        let n = (max_ref_idx - reordering_index).max(0) as usize;
                        if ri + 1 + n <= MAX_DPB_COUNT {
                            rl.copy_within(ri..ri + n, ri + 1);
                        }
                    }
                    rl[ri] = pic;
                    reordering_index += 1;
                }
            }
        }
        Ok(())
    }

    /// 원본 `WelsReorderRefList2` (527, CABAC 이고 Baseline 이 아닐 때): 재배열 구문을 새로 만든 앞쪽 + 남은 것(중복 제거) 방식으로 적용하고, 모자란 뒤쪽은 앞 칸을 되풀이
    pub fn reorder_ref_list2(&mut self) -> R<()> {
        if self.slice_type == I_SLICE || self.slice_type == SI_SLICE {
            return Ok(());
        }
        let short_cnt = (usize::from(self.ref_pic.short_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        let long_cnt = (usize::from(self.ref_pic.long_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        let max_ref_idx = self.refs.pic_queue_number.min(MAX_REF_PIC_COUNT as i32);
        let cur_frame_num = self.dq.sh.frame_num;
        let max_pic_num = 1i32.wrapping_shl(self.sps.log2_max_frame_num);
        let list_count = if self.slice_type == B_SLICE { 2 } else { 1 };
        for list_idx in 0..list_count {
            let mut count: i32 = 0;
            let ref_count = self.dq.sh.ref_count[list_idx].clamp(0, MAX_REF_PIC_COUNT as i32);
            if self.dq.sh.ref_pic_list_reordering.ref_pic_list_reordering_flag[list_idx] {
                let mut pred_frame_num = cur_frame_num;
                let mut i = 0usize;
                while i < MAX_REF_PIC_COUNT + 1 {
                    let ent = self.dq.sh.ref_pic_list_reordering.reordering[list_idx][i];
                    if ent.reordering_of_pic_nums_idc == 3 {
                        break;
                    }
                    if count >= max_ref_idx {
                        break;
                    }
                    {
                        let rl = &mut self.ref_pic.ref_list[list_idx];
                        let mut j = ref_count;
                        while j > count {
                            rl[j as usize] = rl[j as usize - 1];
                            j -= 1;
                        }
                    }
                    let idc = ent.reordering_of_pic_nums_idc;
                    if idc < 2 {
                        // reorder short references
                        let abs_diff = (ent.abs_diff_pic_num_minus1 as i32).wrapping_add(1);
                        if idc == 0 {
                            if pred_frame_num.wrapping_sub(abs_diff) < 0 {
                                pred_frame_num = pred_frame_num.wrapping_sub(abs_diff.wrapping_sub(max_pic_num));
                            } else {
                                pred_frame_num = pred_frame_num.wrapping_sub(abs_diff);
                            }
                        } else if pred_frame_num.wrapping_add(abs_diff) >= max_pic_num {
                            pred_frame_num = pred_frame_num.wrapping_add(abs_diff.wrapping_sub(max_pic_num));
                        } else {
                            pred_frame_num = pred_frame_num.wrapping_add(abs_diff);
                        }
                        if pred_frame_num > cur_frame_num {
                            pred_frame_num = pred_frame_num.wrapping_sub(max_pic_num);
                        }
                        for j in 0..short_cnt {
                            if let Some(p) = self.ref_pic.short_ref_list[LIST_0][j] {
                                if self.pic(p).frame_wrap_num == pred_frame_num {
                                    self.ref_pic.ref_list[list_idx][count as usize] = Some(p);
                                    count += 1;
                                    break;
                                }
                            }
                        }
                        let mut k = count;
                        let mut j = k;
                        while j <= ref_count {
                            if let Some(p) = self.ref_pic.ref_list[list_idx][j as usize] {
                                let pic = self.pic(p);
                                if pic.is_long_ref || pic.frame_wrap_num != pred_frame_num {
                                    self.ref_pic.ref_list[list_idx][k as usize] = Some(p);
                                    k += 1;
                                }
                            }
                            j += 1;
                        }
                    } else {
                        // reorder long term references
                        pred_frame_num = i32::from(ent.long_term_pic_num);
                        for j in 0..long_cnt {
                            if let Some(p) = self.ref_pic.long_ref_list[LIST_0][j] {
                                if self.pic(p).long_term_pic_num == pred_frame_num as u32 {
                                    self.ref_pic.ref_list[list_idx][count as usize] = Some(p);
                                    count += 1;
                                    break;
                                }
                            }
                        }
                        let mut k = count;
                        let mut j = k;
                        while j <= ref_count {
                            if let Some(p) = self.ref_pic.ref_list[list_idx][j as usize] {
                                let pic = self.pic(p);
                                if !pic.is_long_ref || pic.long_term_pic_num != pred_frame_num as u32 {
                                    self.ref_pic.ref_list[list_idx][k as usize] = Some(p);
                                    k += 1;
                                }
                            }
                            j += 1;
                        }
                    }
                    i += 1;
                }
            }

            let ur = i32::from(self.ref_pic.ref_count[list_idx]);
            let mut i = 1.max(count.max(ur));
            while i < ref_count {
                let rl = &mut self.ref_pic.ref_list[list_idx];
                rl[i as usize] = rl[i as usize - 1];
                i += 1;
            }
            self.ref_pic.ref_count[list_idx] = count.max(ur).min(ref_count) as u8;
        }
        Ok(())
    }

    /// 원본 `InitRefPicList` (decoder_core.cpp:2465): B/P 목록 만들기 + (B 면 암시 가중표) + 재배열 (CABAC 이고 프로파일 != 66 이면 `reorder_ref_list2`).
    /// 원본이 `iRet` 을 재배열 결과로 덮어쓰므로 (초기화 단계 오류는 EC 꺼짐에서 늘 `ERR_NONE`) 같은 값을 돌려준다. `nal_ref_idc` 는 원본도 안 씀.
    pub fn init_ref_pic_list(&mut self, _nal_ref_idc: u8, poc: i32) -> R<()> {
        let mut ret: R<()>;
        if self.slice_type == B_SLICE {
            ret = self.init_b_slice_ref_list(poc);
            self.create_implicit_weight_table();
        } else {
            ret = self.init_ref_list(poc);
        }
        if self.slice_type != I_SLICE && self.slice_type != SI_SLICE {
            ret = if self.sps.profile_idc != 66 && self.pps.entropy_coding_mode_flag { self.reorder_ref_list2() } else { self.reorder_ref_list() };
        }
        ret
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 표시 (marking): 슬라이딩 윈도·MMCO
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `WelsDelShortFromList` (844): 짧은 목록에서 `frame_num` 이 같은 첫 그림을 빼고 `used_as_ref = false` (해제는 안 함)
    fn del_short_from_list(&mut self, frame_num: i32) -> Option<u8> {
        let cnt = (usize::from(self.ref_pic.short_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        for i in 0..cnt {
            if let Some(p) = self.ref_pic.short_ref_list[LIST_0][i] {
                if self.pic(p).frame_num == frame_num {
                    self.pic_mut(p).used_as_ref = false;
                    self.ref_pic.short_ref_list[LIST_0][i] = None;
                    let move_size = cnt - i - 1;
                    if move_size > 0 {
                        self.ref_pic.short_ref_list[LIST_0].copy_within(i + 1..i + 1 + move_size, i);
                    }
                    self.ref_pic.short_ref_count[LIST_0] -= 1;
                    let c = usize::from(self.ref_pic.short_ref_count[LIST_0]);
                    self.ref_pic.short_ref_list[LIST_0][c.min(MAX_DPB_COUNT - 1)] = None;
                    return Some(p);
                }
            }
        }
        None
    }

    /// 원본 `WelsDelShortFromListSetUnref` (867)
    fn del_short_from_list_set_unref(&mut self, frame_num: i32) -> Option<u8> {
        let p = self.del_short_from_list(frame_num);
        if let Some(q) = p {
            self.set_unref(q);
        }
        p
    }

    /// 원본 `WelsDelLongFromList` (875): 긴 목록에서 `long_term_frame_idx` 가 같은 그림을 뺌 (`used_as_ref`·`is_long_ref` = false)
    fn del_long_from_list(&mut self, long_term_frame_idx: i32) -> Option<u8> {
        let cnt = (usize::from(self.ref_pic.long_ref_count[LIST_0])).min(MAX_DPB_COUNT);
        for i in 0..cnt {
            if let Some(p) = self.ref_pic.long_ref_list[LIST_0][i] {
                if self.pic(p).long_term_frame_idx == long_term_frame_idx {
                    let move_size = cnt - i - 1;
                    let pic = self.pic_mut(p);
                    pic.used_as_ref = false;
                    pic.is_long_ref = false;
                    if move_size > 0 {
                        self.ref_pic.long_ref_list[LIST_0].copy_within(i + 1..i + 1 + move_size, i);
                    }
                    self.ref_pic.long_ref_count[LIST_0] -= 1;
                    let c = usize::from(self.ref_pic.long_ref_count[LIST_0]);
                    self.ref_pic.long_ref_list[LIST_0][c.min(MAX_DPB_COUNT - 1)] = None;
                    return Some(p);
                }
            }
        }
        None
    }

    /// 원본 `WelsDelLongFromListSetUnref` (896)
    fn del_long_from_list_set_unref(&mut self, long_term_frame_idx: i32) -> Option<u8> {
        let p = self.del_long_from_list(long_term_frame_idx);
        if let Some(q) = p {
            self.set_unref(q);
        }
        p
    }

    /// 원본 `AddShortTermToList` (904): 짧은 목록 맨 앞에 넣음. 같은 `frame_num` 이 이미 있으면 그 자리를 바꾸고 `ERR_INFO_DUPLICATE_FRAME_NUM`
    fn add_short_term_to_list(&mut self, p: u8) -> R<()> {
        {
            let pic = self.pic_mut(p);
            pic.used_as_ref = true;
            pic.is_long_ref = false;
            pic.long_term_frame_idx = -1;
        }
        let cnt = usize::from(self.ref_pic.short_ref_count[LIST_0]);
        if cnt > 0 {
            // Check the duplicate frame_num in short ref list
            for pos in 0..cnt.min(MAX_DPB_COUNT) {
                match self.ref_pic.short_ref_list[LIST_0][pos] {
                    None => return Err(ERR_INFO_INVALID_PTR),
                    Some(q) => {
                        if self.pic(p).frame_num == self.pic(q).frame_num {
                            // Replace the previous ref pic with the new one with the same frame_num
                            self.ref_pic.short_ref_list[LIST_0][pos] = Some(p);
                            return Err(ERR_INFO_DUPLICATE_FRAME_NUM);
                        }
                    }
                }
            }
            if cnt >= MAX_DPB_COUNT {
                return Err(ERR_INFO_REF_COUNT_OVERFLOW);
            }
            self.ref_pic.short_ref_list[LIST_0].copy_within(0..cnt, 1);
        }
        self.ref_pic.short_ref_list[LIST_0][0] = Some(p);
        self.ref_pic.short_ref_count[LIST_0] += 1;
        Ok(())
    }

    /// 원본 `AddLongTermToList` (929): 긴 목록에 `long_term_frame_idx` 오름차순으로 끼워 넣음
    fn add_long_term_to_list(&mut self, p: u8, long_term_frame_idx: i32, long_term_pic_num: u32) -> R<()> {
        {
            let pic = self.pic_mut(p);
            pic.used_as_ref = true;
            pic.is_long_ref = true;
            pic.long_term_frame_idx = long_term_frame_idx;
            pic.long_term_pic_num = long_term_pic_num;
        }
        let cnt = usize::from(self.ref_pic.long_ref_count[LIST_0]);
        if cnt == 0 {
            self.ref_pic.long_ref_list[LIST_0][0] = Some(p);
        } else {
            let mut i = 0usize;
            let lim = cnt.min(MAX_REF_PIC_COUNT);
            while i < lim {
                match self.ref_pic.long_ref_list[LIST_0][i] {
                    None => return Err(ERR_INFO_INVALID_PTR),
                    Some(q) => {
                        if self.pic(q).long_term_frame_idx > long_term_frame_idx {
                            break;
                        }
                    }
                }
                i += 1;
            }
            let n = cnt.saturating_sub(i);
            if i + 1 + n <= MAX_DPB_COUNT {
                self.ref_pic.long_ref_list[LIST_0].copy_within(i..i + n, i + 1);
            }
            self.ref_pic.long_ref_list[LIST_0][i.min(MAX_DPB_COUNT - 1)] = Some(p);
        }
        if (usize::from(self.ref_pic.long_ref_count[LIST_0])) < MAX_REF_PIC_COUNT {
            self.ref_pic.long_ref_count[LIST_0] += 1;
        }
        Ok(())
    }

    /// 원본 `MarkAsLongTerm` (959): 이 슬라이스의 `ref_list[0]` 에서 `frame_num` 이 같고 긴 참조가 아닌 그림을 긴 목록에 넣음
    fn mark_as_long_term(&mut self, frame_num: i32, long_term_frame_idx: i32, long_term_pic_num: u32) -> R<()> {
        let mut ret = Ok(());
        self.del_long_from_list_set_unref(long_term_frame_idx);
        let n = (usize::from(self.ref_pic.ref_count[LIST_0])).min(MAX_DPB_COUNT);
        for i in 0..n {
            if let Some(p) = self.ref_pic.ref_list[LIST_0][i] {
                let pic = self.pic(p);
                if pic.frame_num == frame_num && !pic.is_long_ref {
                    ret = self.add_long_term_to_list(p, long_term_frame_idx, long_term_pic_num);
                    break;
                }
            }
        }
        ret
    }

    /// 원본 `SlidingWindow` (822)
    fn sliding_window(&mut self) -> R<()> {
        let sum = i32::from(self.ref_pic.short_ref_count[LIST_0]) + i32::from(self.ref_pic.long_ref_count[LIST_0]);
        if sum >= self.sps.num_ref_frames {
            if self.ref_pic.short_ref_count[LIST_0] == 0 {
                return Err(ERR_INFO_INVALID_MMCO_REF_NUM_NOT_ENOUGH);
            }
            let i = usize::from(self.ref_pic.short_ref_count[LIST_0]) - 1;
            // 원본 for 문은 첫 반복에서 break 하거나 return 한다
            let fnum = match self.ref_pic.short_ref_list[LIST_0][i.min(MAX_DPB_COUNT - 1)] {
                Some(q) => self.pic(q).frame_num,
                None => return Err(ERR_INFO_INVALID_PTR),
            };
            match self.del_short_from_list(fnum) {
                Some(p) => self.set_unref(p),
                None => return Err(ERR_INFO_INVALID_MMCO_REF_NUM_OVERFLOW),
            }
        }
        Ok(())
    }

    /// 원본 `MMCOProcess` (736)
    fn mmco_process(&mut self, mmco_type: u32, short_frame_num: i32, long_term_pic_num: u32, long_term_frame_idx: i32, max_long_term_frame_idx: i32) -> R<()> {
        let mut ret = Ok(());
        match mmco_type {
            MMCO_SHORT2UNUSED => {
                let _ = self.del_short_from_list_set_unref(short_frame_num);
            }
            MMCO_LONG2UNUSED => {
                let _ = self.del_long_from_list_set_unref(long_term_pic_num as i32);
            }
            MMCO_SHORT2LONG => {
                if long_term_frame_idx > self.ref_pic.max_long_term_frame_idx {
                    return Err(ERR_INFO_INVALID_MMCO_LONG_TERM_IDX_EXCEED_MAX);
                }
                if self.del_short_from_list(short_frame_num).is_some() {
                    self.del_long_from_list_set_unref(long_term_frame_idx);
                    let _ = self.mark_as_long_term(short_frame_num, long_term_frame_idx, long_term_pic_num);
                }
            }
            MMCO_SET_MAX_LONG => {
                self.ref_pic.max_long_term_frame_idx = max_long_term_frame_idx;
                let mut i = 0usize;
                while i < usize::from(self.ref_pic.long_ref_count[LIST_0]) && i < MAX_DPB_COUNT {
                    if let Some(p) = self.ref_pic.long_ref_list[LIST_0][i] {
                        let idx = self.pic(p).long_term_frame_idx;
                        if idx > self.ref_pic.max_long_term_frame_idx {
                            self.del_long_from_list_set_unref(idx);
                        }
                    }
                    i += 1;
                }
            }
            MMCO_RESET => {
                self.reset_ref_pic();
                self.last_dec_pic.last_has_mmco5 = true;
            }
            MMCO_LONG => {
                if long_term_frame_idx > self.ref_pic.max_long_term_frame_idx {
                    return Err(ERR_INFO_INVALID_MMCO_LONG_TERM_IDX_EXCEED_MAX);
                }
                self.del_long_from_list_set_unref(long_term_frame_idx);
                let sum = i32::from(self.ref_pic.long_ref_count[LIST_0]) + i32::from(self.ref_pic.short_ref_count[LIST_0]);
                if sum >= 1.max(self.sps.num_ref_frames) {
                    return Err(ERR_INFO_INVALID_MMCO_REF_NUM_OVERFLOW);
                }
                ret = match self.dec_pic {
                    Some(d) => self.add_long_term_to_list(d, long_term_frame_idx, long_term_pic_num),
                    None => Err(ERR_INFO_INVALID_PTR),
                };
            }
            _ => {}
        }
        ret
    }

    /// 원본 `MMCO` (710): 머리의 MMCO 명령열을 차례로 실행
    fn mmco(&mut self) -> R<()> {
        let mask = 1i32.wrapping_shl(self.sps.log2_max_frame_num).wrapping_sub(1);
        let mut i = 0usize;
        while i < MAX_MMCO_COUNT && self.dq.sh.ref_marking.mmco.0[i].mmco_type != MMCO_END {
            let op = self.dq.sh.ref_marking.mmco.0[i];
            let short_frame_num = self.frame_num.wrapping_sub(op.diff_of_pic_num) & mask;
            if op.mmco_type > MMCO_LONG {
                return Err(ERR_INFO_INVALID_MMCO_OPCODE_BASE);
            }
            self.mmco_process(op.mmco_type, short_frame_num, op.long_term_pic_num, op.long_term_frame_idx, op.max_long_term_frame_idx)?;
            i += 1;
        }
        if i == MAX_MMCO_COUNT {
            // although Rec does not handle this condition, we here prohibit too many MMCO op
            return Err(ERR_INFO_INVALID_MMCO_NUM);
        }
        Ok(())
    }

    /// 원본 `WelsMarkAsRef` (631): 방금 복원한 그림(`self.dec_pic`)을 참조로 표시 (IDR / MMCO / 슬라이딩 윈도). 원본 `pLastDec` 인자는 다중 스레드용이라 제외.
    /// 오류 은폐가 꺼져 있으므로 MMCO·슬라이딩 윈도 오류는 그대로 돌려준다 (호출 쪽: `ERR_INFO_DUPLICATE_FRAME_NUM` 이면 `DS_BITSTREAM_ERROR` 를 더하고, 어느 쪽이든 `dec_pic = None`).
    pub fn mark_as_ref(&mut self) -> R<()> {
        let dec = match self.dec_pic {
            Some(d) => d,
            None => return Err(ERR_INFO_INVALID_PTR),
        };
        let (quality_id, temporal_id) = (self.dq.nal_header.quality_id, self.dq.nal_header.temporal_id);
        let (sps_id, pps_id) = (self.sps.sps_id, self.pps.pps_id);
        {
            let pic = self.pic_mut(dec);
            pic.quality_id = quality_id;
            pic.temporal_id = temporal_id;
            pic.sps_id = sps_id;
            pic.pps_id = pps_id;
        }
        let mut is_idr_au = false;
        let (start, end) = (self.au.start_pos as usize, self.au.end_pos as usize);
        let mut j = start;
        while j <= end {
            if let Some(n) = self.nals.get(j) {
                if n.header.header.nal_unit_type == NAL_UNIT_CODED_SLICE_IDR || n.header.idr_flag {
                    is_idr_au = true;
                    break;
                }
            }
            j += 1;
        }
        let mut ret: R<()> = Ok(());
        if is_idr_au {
            if self.dq.sh.ref_marking.long_term_ref_flag {
                self.ref_pic.max_long_term_frame_idx = 0;
                // 원본은 반환값을 버린다 (manage_dec_ref.cpp:661)
                let _ = self.add_long_term_to_list(dec, 0, 0);
            } else {
                self.ref_pic.max_long_term_frame_idx = -1;
            }
        } else if self.dq.sh.ref_marking.adaptive_ref_pic_marking_mode_flag {
            self.mmco()?;
            if self.last_dec_pic.last_has_mmco5 {
                let pic = self.pic_mut(dec);
                pic.frame_num = 0;
                pic.frame_poc = 0;
            }
        } else {
            self.sliding_window()?;
        }

        if !self.pic(dec).is_long_ref {
            let sum = i32::from(self.ref_pic.long_ref_count[LIST_0]) + i32::from(self.ref_pic.short_ref_count[LIST_0]);
            if sum >= 1.max(self.sps.num_ref_frames) {
                return Err(ERR_INFO_INVALID_MMCO_REF_NUM_OVERFLOW);
            }
            ret = self.add_short_term_to_list(dec);
        }
        ret
    }
}


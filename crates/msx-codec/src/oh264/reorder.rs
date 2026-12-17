// made in Kim.T.W. 수정일 : 2026-12-07
//! 출력 순서 바꾸기와 `DecodeFrameNoDelay`/`FlushFrame` 바깥 틀 — **담당: refs 에이전트**.
//!
//! 원본: `decoder/plus/src/welsDecoderExt.cpp` (`CWelsDecoder`):
//! `DecodeFrameNoDelay` (703), `ThreadDecodeFrameInternal` (1434) + `ParseAccessUnit` (1348)의 **스레드 수 1 경로**, `FlushFrame` (946),
//! `BufferingReadyPicture` (1019), `ReleaseBufferedReadyPictureReorder` (1061), `ReleaseBufferedReadyPictureNoReorder` (1136), `ReorderPicturesInDisplay` (1189),
//! `decoder.cpp` 의 `ResetReorderingPictureBuffers` (303).
//!
//! ### 중요: 9.0.23 은 `DECODER_OPTION_NUM_OF_THREADS = 1` 로 부르고 `GetCPUCount() == 1` 이므로 `m_iThreadCount == 1` 이다.
//! 그래서 `DecodeFrameNoDelay` 는 `if (m_iThreadCount >= 1)` **스레드 가지** (`ThreadDecodeFrameInternal` → 실제 스레드 없이 `DecodeFrame2WithCtx` 를 같은 스레드에서 한 번 호출,
//! `ConstructAccessUnit` 도 그 안에서 바로 불림, 그림은 `BufferingReadyPicture` 로 대기열에 들어가고 `ReleaseBufferedReadyPicture{Reorder,NoReorder}` 로 나옴)를 탄다.
//! `DecodeFrame2` 를 두 번 부르는(두 번째는 NULL) 가지는 **쓰이지 않는다.** 증거: 기준 도구 출력에서 그림이 NAL 한 개 늦게 나오고 마지막 그림은 `flush` 로도 안 나옴 (ARCH.md §2).
//! `m_bIsBaseline`·`bHasBSlice`·`iLastWrittenPOC` 등 어림 규칙 때문에 일부 그림이 **버려지는** 것도 원본 그대로 재현한다 (기준 출력의 그림 수가 NAL 수보다 적음).
//! POC 는 슬라이스 머리의 `pic_order_cnt_lsb` 만 쓴다 (원본이 `iPOC = iPicOrderCntLsb`; 머리 해석 때 msb 가 합쳐진 값 — params 담당).
//!
//! ## dcore 와의 약속 (**꼭 지킬 것**)
//! 1. 원본 `DecodeFrame2WithCtx` 는 끝에서 (`BufferingReadyPicture(pDecContext, ppDst, pDstInfo)`) **`WelsDecodeBs` 직후, `ParseAccessUnit` 의 `WelsDecodeInitAccessUnitStart`/`AllocPicBuffOnNewSeqBegin` 앞**에서
//!    방금 완성된 그림을 대기열에 넣는다. 그 시점의 `seq_num`·`decoding_time_stamp`·`sps`·`dq.sh` 를 쓰므로 (새 시퀀스 때 `seq_num` 이 바뀌기 전 값),
//!    **`decode_frame2_with_ctx` 가 같은 자리에서 [`Dec::buffering_ready_picture`] 를 직접 불러야 한다.** (`out.status == 0` 이면 아무것도 안 하므로 안 완성된 호출에서 불러도 안전. 오류 가지에서도 원본이 부름.)
//!    `decode_frame_no_delay` 는 다시 부르지 않는다.
//! 2. `buffering_ready_picture`/`release_*` 가 읽는 "마지막 슬라이스 머리"(`pCtx->pSliceHeader`) = `Dec::dq.sh` (마지막으로 해독한 슬라이스 머리 사본), "직전 해독 그림" = `last_dec_pic.previous_decoded_picture_in_dpb`
//!    (`DecodeCurrentAccessUnit` 이 그림 완성 때 채움), `iSeqNum` = `Dec::seq_num`, `uiDecodingTimeStamp` = `Dec::decoding_time_stamp`.
//!    (원본 `pSliceHeader` 는 AU 칸을 가리켜 다중 슬라이스 그림의 중간 호출에서는 이후 NAL 의 머리가 보일 수 있다 — `multislice` 시험에서 어긋나면 이 한 곳(`last_header_poc_type`)만 고치면 된다.)
//! 3. 새 해상도·시퀀스에서 그림 대기열을 다시 만들 때 순서 바꾸기 상태도 비운다 (원본 `DestroyPicBuff`) — `refs::request_pic_buffers` 가 [`Dec::reset_reorder_buffers`] 로 처리.
//!
//! 이 모듈이 부르는 것: `dcore::decode_frame2_with_ctx`, `refs::{release_pic_ref}`. 이 모듈을 부르는 것: `mod.rs` 의 `Oh264::decode_nal`/`flush`, `dcore`(`buffering_ready_picture`), `refs`(`reset_reorder_buffers`).

use super::types::*;

impl Dec<'_> {
    /// 원본 `ResetReorderingPictureBuffers(pStatus, pPictInfo, fullReset)` (decoder.cpp:303).
    /// 앞쪽 `largest_buffered_pic_index + 1` 칸(`full_reset` 이면 16 칸)의 `poc = IMIN_INT32`·`pic_buff_idx = -1`, 상태 초기화. `min_seq_num`/`last_written_seq_num` 은 원본도 안 건드림.
    pub fn reset_reorder_buffers(&mut self, full_reset: bool) {
        let count = if full_reset { 16 } else { (self.reordering.largest_buffered_pic_index.wrapping_add(1)).clamp(0, 16) as usize };
        let st = &mut self.reordering;
        st.pict_info_index = 0;
        st.min_poc = IMIN_INT32;
        st.num_of_picts = 0;
        st.last_written_poc = IMIN_INT32;
        st.largest_buffered_pic_index = 0;
        for p in self.pict_info_list.iter_mut().take(count) {
            p.poc = IMIN_INT32;
            p.pic_buff_idx = -1;
        }
        self.pict_info_list[0].buffer_info.status = 0;
        self.reordering.has_b_slice = false;
    }

    /// 원본 `pCtx->pSliceHeader->iPicOrderCntLsb` 와 `eSliceType` (마지막으로 해독한 슬라이스 머리). 위 약속 2.
    #[inline]
    fn last_header_poc_type(&self) -> (i32, u8) {
        // 원본 pSliceHeader 는 AU 칸(NalUnit)을 가리키는 포인터 — dcore 가 그 칸 번호를 추적한다
        let sh = self.nals.get(self.core.sh_ptr).map_or(&self.dq.sh, |n| &n.sh);
        (sh.pic_order_cnt_lsb, sh.slice_type)
    }

    /// 원본 `CWelsDecoder::DecodeFrameNoDelay(kpSrc, kiSrcLen, ppDst, pDstInfo)` (스레드 수 1 경로). 반환 = `DS_*` 상태. 나온 그림은 `out` (`SBufferInfo` + `ppDst`)
    /// `src` = 시작 코드(00 00 00 01) 붙은 NAL. `out.in_bs_time_stamp` 는 호출 쪽이 채워 줌.
    ///
    /// 원본 순서: `ThreadDecodeFrameInternal` (= `ParseAccessUnit` = dcore 의 `decode_frame2_with_ctx`; 그림은 그 안에서 `buffering_ready_picture` 로 대기열에 들어감, 호출 쪽 `pDstInfo` 는 안 건드림)
    /// → 대기열에 그림이 있으면 B 슬라이스를 본 적이 있는지에 따라 `release_buffered_ready_picture_reorder` / (그림이 둘 이상일 때만) `..._no_reorder` 로 한 장을 꺼냄.
    pub fn decode_frame_no_delay(&mut self, src: &[u8], out: &mut BufInfo) -> i32 {
        // sThreadCtx.sDstInfo = *pDstInfo (복사본에 해독; 호출 쪽 `out` 은 아래 release 가 채울 때만 바뀐다)
        let mut tmp = *out;
        let state = self.decode_frame2_with_ctx(Some(src), &mut tmp);
        self.release_after_decode(out);
        state
    }

    /// `DecodeFrameNoDelay` 의 꼬리 (대기열에 그림이 있으면 B 슬라이스 여부에 따라 한 장 꺼냄). 단독 시험에서도 직접 부른다.
    pub(super) fn release_after_decode(&mut self, out: &mut BufInfo) {
        if self.reordering.num_of_picts != 0 {
            let has_b = self.reordering.has_b_slice;
            let n = self.reordering.num_of_picts;
            if !has_b {
                if n > 1 {
                    self.release_buffered_ready_picture_no_reorder(out);
                }
            } else {
                self.release_buffered_ready_picture_reorder(out, false);
            }
        }
    }

    /// 원본 `CWelsDecoder::FlushFrame(ppDst, pDstInfo)` (946). 모든 컨텍스트의 `end_of_stream_flag` 가 참일 때만 동작 (데이터 호출 때 거짓으로 두므로 `oh264_flush` 는 보통 아무것도 못 꺼냄).
    pub fn flush_frame(&mut self, out: &mut BufInfo) -> i32 {
        let end_of_stream = self.end_of_stream_flag;
        let n = self.reordering.num_of_picts;
        let has_b = self.reordering.has_b_slice;
        if end_of_stream && n > 0 {
            if !has_b {
                self.release_buffered_ready_picture_no_reorder(out);
            } else {
                self.release_buffered_ready_picture_reorder(out, true);
            }
        }
        0
    }

    /// 원본 `BufferingReadyPicture` (1019): 방금 나온 그림(`out`)을 `pict_info_list` 에 넣고 `out.status = 0`.
    /// 비 Baseline 이고 마지막 슬라이스가 B 이면 `has_b_slice`. 직전 해독 그림의 `ref_count` 를 하나 올려 출력될 때까지 재사용을 막는다.
    /// **dcore 가 원본 `DecodeFrame2WithCtx` 끝과 같은 자리에서 부른다** (파일 머리말 약속 1).
    pub fn buffering_ready_picture(&mut self, out: &mut BufInfo) {
        if out.status == 0 {
            return;
        }
        let is_baseline = self.sps.profile_idc == 66 || self.sps.profile_idc == 83;
        let (poc, slice_type) = self.last_header_poc_type();
        if !is_baseline && slice_type == B_SLICE {
            self.reordering.has_b_slice = true;
        }
        for i in 0..16usize {
            if self.pict_info_list[i].poc == IMIN_INT32 {
                self.pict_info_list[i].buffer_info = *out;
                self.pict_info_list[i].poc = poc;
                self.pict_info_list[i].seq_num = self.seq_num;
                self.pict_info_list[i].decoding_time_stamp = self.decoding_time_stamp;
                if let Some(prev) = self.last_dec_pic.previous_decoded_picture_in_dpb {
                    let pi = (usize::from(prev)).min(PIC_QUEUE_MAX - 1);
                    self.pict_info_list[i].pic_buff_idx = self.pics[pi].pic_buff_idx;
                    self.pics[pi].ref_count = self.pics[pi].ref_count.wrapping_add(1);
                }
                self.refs.last_buffered_idx = i;
                out.status = 0;
                self.reordering.num_of_picts += 1;
                if i as i32 > self.reordering.largest_buffered_pic_index {
                    self.reordering.largest_buffered_pic_index = i as i32;
                }
                break;
            }
        }
    }

    /// 꺼낸 그림 칸에 대한 `--iRefCount` 와 (미뤄 둔) 참조 해제
    fn release_picture_buffer(&mut self, pic_buff_idx: i32) {
        if self.pic_capacity > 0 && pic_buff_idx >= 0 && (pic_buff_idx as usize) < self.pic_capacity {
            self.release_pic_ref(pic_buff_idx as usize);
        }
    }

    /// 원본 `ReleaseBufferedReadyPictureReorder` (1061, `is_flush` = 마지막 인자): POC(같은 `seq_num` 안) 가장 작은 그림이 "나올 때가 됐으면" 꺼냄.
    /// 나올 때: 직전 기록 POC 와 1 이하 차이 / 마지막 슬라이스 POC 보다 작음 / 더 이른 시퀀스. (`pCtx == NULL` 로 불리므로 컨텍스트의 마지막 슬라이스 머리·`seq_num` 사용)
    pub fn release_buffered_ready_picture_reorder(&mut self, out: &mut BufInfo, is_flush: bool) {
        if self.reordering.num_of_picts > 0 {
            self.reordering.min_poc = IMIN_INT32;
            let mut first_valid: i32 = -1;
            let largest = (self.reordering.largest_buffered_pic_index.clamp(0, 15)) as usize;
            for i in 0..=largest {
                if self.reordering.min_poc == IMIN_INT32 && self.pict_info_list[i].poc > IMIN_INT32 {
                    self.reordering.min_poc = self.pict_info_list[i].poc;
                    self.reordering.min_seq_num = self.pict_info_list[i].seq_num;
                    self.reordering.pict_info_index = i as i32;
                    first_valid = i as i32;
                    break;
                }
            }
            for i in 0..=largest {
                if i as i32 == first_valid {
                    continue;
                }
                let pi = self.pict_info_list[i];
                let better = if pi.seq_num == self.reordering.min_seq_num { pi.poc < self.reordering.min_poc } else { pi.seq_num.wrapping_sub(self.reordering.min_seq_num) < 0 };
                if pi.poc > IMIN_INT32 && better {
                    self.reordering.min_poc = pi.poc;
                    self.reordering.min_seq_num = pi.seq_num;
                    self.reordering.pict_info_index = i as i32;
                }
            }
        }
        if self.reordering.min_poc > IMIN_INT32 {
            let mut is_ready = true;
            if !is_flush {
                let (last_poc, _) = self.last_header_poc_type();
                let last_seq_num = self.seq_num;
                let st = &self.reordering;
                is_ready = (st.last_written_poc > IMIN_INT32 && st.min_poc.wrapping_sub(st.last_written_poc) <= 1)
                    || st.min_poc < last_poc
                    || st.min_seq_num.wrapping_sub(last_seq_num) < 0;
            }
            if is_ready {
                let idx = (self.reordering.pict_info_index.clamp(0, 15)) as usize;
                self.reordering.last_written_poc = self.reordering.min_poc;
                self.reordering.last_written_seq_num = self.reordering.min_seq_num;
                *out = self.pict_info_list[idx].buffer_info;
                self.pict_info_list[idx].poc = IMIN_INT32;
                let pic_buff_idx = self.pict_info_list[idx].pic_buff_idx;
                self.release_picture_buffer(pic_buff_idx);
                self.reordering.min_poc = IMIN_INT32;
                self.reordering.num_of_picts -= 1;
            }
        }
    }

    /// 원본 `ReleaseBufferedReadyPictureNoReorder` (1136): B 슬라이스가 없으면 POC 를 믿지 않고 **해독 순서**(`decoding_time_stamp` 가장 작은 것)로 꺼냄.
    /// (`uiDecodingTimeStamp > 0` 일 때만 — 해독 번호 0 은 "없음")
    pub fn release_buffered_ready_picture_no_reorder(&mut self, out: &mut BufInfo) {
        let mut first_valid: i32 = -1;
        let mut dts: u32 = 0;
        let largest = (self.reordering.largest_buffered_pic_index.clamp(0, 15)) as usize;
        for i in 0..=largest {
            if self.pict_info_list[i].poc != IMIN_INT32 {
                dts = self.pict_info_list[i].decoding_time_stamp;
                self.reordering.pict_info_index = i as i32;
                first_valid = i as i32;
                break;
            }
        }
        for i in 0..=largest {
            if i as i32 == first_valid {
                continue;
            }
            if self.pict_info_list[i].poc != IMIN_INT32 && self.pict_info_list[i].decoding_time_stamp < dts {
                dts = self.pict_info_list[i].decoding_time_stamp;
                self.reordering.pict_info_index = i as i32;
            }
        }
        if dts > 0 {
            let idx = (self.reordering.pict_info_index.clamp(0, 15)) as usize;
            self.reordering.last_written_poc = self.pict_info_list[idx].poc;
            self.reordering.last_written_seq_num = self.pict_info_list[idx].seq_num;
            *out = self.pict_info_list[idx].buffer_info;
            self.pict_info_list[idx].poc = IMIN_INT32;
            let pic_buff_idx = self.pict_info_list[idx].pic_buff_idx;
            self.release_picture_buffer(pic_buff_idx);
            self.reordering.num_of_picts -= 1;
        }
    }
}

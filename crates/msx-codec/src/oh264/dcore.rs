// made in Kim.T.W. 수정일 : 2026-12-23
//! 접근 단위·슬라이스 해독 구동 (파일 이름 `core.rs` 대신 `dcore.rs` — 모듈 이름 `core` 가 표준 `core` 크레이트와 겹쳐서) — **담당: dcore 에이전트**.
//!
//! 원본:
//! - `decoder/plus/src/welsDecoderExt.cpp`: `ParseAccessUnit` (1348) 와 `DecodeFrame2WithCtx` (755) 의 스레드 수 1 경로 (호출 틀 `DecodeFrameNoDelay`/`FlushFrame` 은 `reorder.rs`),
//!   `ResetDecoder`/`ThreadResetDecoder` (447·485),
//! - `decoder/core/src/decoder.cpp`: `WelsDecodeBs` (765: 시작 코드 찾기·에뮬레이션 방지 바이트 제거·NAL 별 처리 루프), `SyncPictureResolutionExt` (980),
//!   `WelsDecoderDefaults` (324) `WelsOpenDecoder` (609) 의 초기값,
//! - `decoder/core/src/decoder_core.cpp`: `DecodeFrameConstruction` (47, parse-only 가지 제외) `DecodeCurrentAccessUnit` (2520~2948) `CheckAndFinishLastPic` (2949)
//!   `ConstructAccessUnit` (2382) `InitConstructAccessUnit` (2353) `WelsDecodeInitAccessUnitStart` (2288) `WelsDecodeAccessUnitStart` (2164) `WelsDecodeAccessUnitEnd` (2185)
//!   `CheckNewSeqBeginAndUpdateActiveLayerSps` (2200) `WriteBackActiveParameters` (2246) `DecodeFinishUpdate` (2270) `UpdateAccessUnit` (1465) `ResetCurrentAccessUnit` (1829)
//!   `ForceResetCurrentAccessUnit` (1864) `InitialDqLayersContext` (1513) `InitDqLayerInfo` (2408) `WelsDqLayerDecodeStart` (2454) `CheckRefPicturesComplete` (3030) `CheckBsBuffer` (756),
//! - `decoder/core/src/decode_slice.cpp`: `WelsDecodeSlice` (1515: MB 루프) `WelsTargetSliceConstruction` (81) `WelsTargetMbConstruction` (334) `CheckRefPics` (59).
//! - 제외: 다중 스레드(`pThreadCtx`, `WelsDecodeAndConstructSlice`), parse-only, 오류 은폐(`error_concealment.cpp`, `eEcActiveIdc != ERROR_CON_DISABLE` 가지), FMO(`num_slice_groups > 1` 이면
//!   `ERR_INFO_FMO_INIT_FAIL` 로 거절), SVC/MVC 계층(`DqId` 는 늘 0), 통계, 로그.
//!
//! ## 흐름 (스레드 수 1 가지; 기준 도구 `trace_oh.sh` 로 확인한 순서)
//! `decode_frame2_with_ctx` = `ParseAccessUnit`:
//!   (앞) 시각표 증가·`bParamSetsLostFlag` 전달 → [`Dec::decode_frame2_inner`] (= `DecodeFrame2WithCtx`: `decode_bs` → 오류 처리 → `buffering_ready_picture`)
//!   → (뒤) `WelsDecodeInitAccessUnitStart` (**지금 막 받은 NAL 의 AU** 를 대상으로 새 시퀀스 판정·`sps/pps` 지정) → 새 시퀀스면 `AllocPicBuffOnNewSeqBegin`.
//! `decode_bs` 안에서 NAL 이 이전 AU 의 끝을 알리면 `construct_access_unit` → `decode_current_access_unit` 이 **이전** AU 를 해독한다 (그림이 NAL 한 개 늦게 나오는 이유).
//!
//! ## 원본 포인터의 번역
//! - 원본 AU 목록(`pNalUnitsList` 포인터 배열)의 "포인터 맞바꾸기" = `Dec::nals` 칸 전체(`NalUnit`)를 `slice::swap` 으로 맞바꿈. 쓰이지 않은 칸은 `NalUnit::default()` (= 원본의 0 으로 채운 칸;
//!   `sh.mb_width == 0` 이면 원본의 `pSps == NULL` 에 해당).
//! - `pCtx->pSps/pPps` = `Dec::sps/pps` 사본. AU 해독을 시작할 때와 슬라이스마다 보관 영역(`spss/ppss`)의 **현재 내용**으로 다시 채운다 (원본은 보관 영역을 가리키는 포인터).
//! - 원본 `pCtx->pMbCorrectlyDecodedFlag` (스레드 모드에서 그림마다 따로 있는 배열) = `mbs[].mb_correctly_decoded_flag` (한 그림 안에서만 쓰이므로 결과 같음).
#![allow(clippy::too_many_arguments, clippy::collapsible_if, clippy::collapsible_else_if, clippy::needless_range_loop, clippy::while_let_loop)]

use super::bits::BitReader;
use super::errors::*;
use super::params::{detect_start_code_prefix, OVERWRITE_PPS, OVERWRITE_SPS};
use super::types::*;

/// 원본 `MAX_ACCESS_UNIT_CAPACITY` (wels_const.h:62)
const MAX_ACCESS_UNIT_CAPACITY: usize = 7_077_888;

/// dcore 전용 상태
#[derive(Clone, Copy, Default)]
pub struct CoreState {
    /// 이번 시퀀스에서 `pix` 중 배치된 바이트 (진단, `Oh264::mem_in_use`; refs 가 채움)
    pub pix_used: usize,
    /// `sRawData.pCurPos` = `raw` 안 다음 NAL 을 쓸 위치 (`pHead` = 0, `pEnd` = `raw.len()`)
    pub raw_cur_pos: usize,
    /// `CWelsDecoder::m_bParamSetsLostFlag` / `m_bFreezeOutput` (호출마다 `Dec` 필드로 복사해 갔다가 끝나고 돌려받음)
    pub param_sets_lost: bool,
    pub freeze_output: bool,
    /// `CWelsDecoder::m_iStreamSeqNum` (`ResetDecoder` 에도 남음)
    pub stream_seq_num: i32,
    /// `bInitialDqLayersMem`, `iPicWidthReq`, `iPicHeightReq`
    pub dq_layers_mem: bool,
    pub pic_width_req: i32,
    pub pic_height_req: i32,
    /// `sMb.iMbWidth` / `sMb.iMbHeight`
    pub mb_w: i32,
    pub mb_h: i32,
    /// 원본 `pCtx->pSliceHeader` 가 가리키는 `nals` 칸 (칸 맞바꿈을 따라감)
    pub sh_ptr: usize,
    /// [`Dec::restart`] 뒤 아직 그림이 안 나옴: IDR 이 아니어도 I 그림이면 받아들여 거기서 시작 (원본에 없음)
    pub fresh: bool,
    /// 빈 그림 칸이 없었음 (원본은 이때 해독기를 처음부터 다시 만들어 SPS·PPS 까지 잃는다)
    pub pics_full: bool,
}

#[inline]
const fn sh_err(info: i32) -> i32 {
    generate_error_no(ERR_LEVEL_SLICE_HEADER, info)
}

impl<'a> Dec<'a> {
    /// 원본 `WelsDecoderDefaults` + `WelsOpenDecoder` 의 초기값 (+ `InitDecoder` 가 0 으로 채운 칸들). `Oh264::new` 와 [`Self::reset_decoder`] 가 부른다.
    pub fn init_defaults(&mut self) {
        for n in self.nals.iter_mut() {
            *n = NalUnit::default();
        }
        for s in self.spss.iter_mut() {
            *s = Sps::default();
        }
        for p in self.ppss.iter_mut() {
            *p = Pps::default();
        }
        self.new_seq_begin = true; // WelsOpenDecoder
        self.last_dec_pic.prev_frame_num = -1; // WelsDecoderDefaults
        self.frame_num = -1;
        self.sps_ctx.seq_id = -1;
        self.freeze_output = true;
        self.core = CoreState::default();
    }

    /// 원본 `CWelsDecoder::ResetDecoder` → `ThreadResetDecoder` (스레드 수 ≥ 1): 순서 바꾸기 상태 전부 비우고 해독기를 처음부터 다시 만든다
    /// (`UninitDecoder` + `InitDecoder`). `m_iStreamSeqNum` 만 남고 (시각표 `m_uiDecodeTimeStamp` 는 `OpenDecoderThreads` 가 0 으로) 모두 초기화된다.
    /// 원본은 이 함수가 늘 0 아닌 값(`ERR_INFO_UNINIT`)을 돌려주므로 호출 쪽은 늘 `dsOutOfMemory`/오류를 돌려준다 → 반환값 없음.
    pub fn reset_decoder(&mut self) {
        let seq = self.core.stream_seq_num;
        let mem = Mem {
            pix: core::mem::take(&mut self.pix),
            pic_mb: core::mem::take(&mut self.pic_mb),
            mbs: core::mem::take(&mut self.mbs),
            coef: core::mem::take(&mut self.coef),
            dequant: core::mem::take(&mut self.dequant),
            spss: core::mem::take(&mut self.spss),
            ppss: core::mem::take(&mut self.ppss),
            nals: core::mem::take(&mut self.nals),
            raw: core::mem::take(&mut self.raw),
        };
        let mut fresh = Dec::new(mem);
        fresh.init_defaults();
        fresh.core.stream_seq_num = seq;
        *self = fresh;
    }

    /// 건너뛰기: 쥐고 있던 그림·참조·풀다 만 접근 단위를 모두 버리고 다음 I 그림에서 새로 시작한다. SPS·PPS 와 그림 칸 배치는 그대로 (원본에 없음).
    /// 원본은 재생기가 건너뛸 때 아무것도 비우지 않아, 옛 그림이 칸을 쥔 채 새 그림과 섞이다 빈 칸이 없어지면 `reset_decoder` 로 SPS·PPS 를 잃었다.
    /// 우리 재생기는 SPS·PPS 를 열 때 한 번만 넣으므로 그 뒤로는 그림이 하나도 안 나왔음 (2026-12-23, → 를 여러 번 누르면 화면이 멈춤)
    pub fn restart(&mut self) {
        self.au.start_pos = 0;
        self.au.end_pos = 0;
        self.au.actual_units_num = 0;
        self.au.avail_units_num = 0;
        self.au.completed_au_flag = false;
        self.dec_pic = None;
        self.total_num_mb_rec = 0;
        // 순서 바꾸기 대기열 (B 그림이 있는 영상이라는 기억은 남김)
        let has_b = self.reordering.has_b_slice;
        self.reset_reorder_buffers(true);
        self.reordering.has_b_slice = has_b;
        // 그림 칸을 모두 놓음
        let cap = self.pic_capacity.min(PIC_QUEUE_MAX);
        for p in self.pics.iter_mut().take(cap) {
            p.ref_count = 0;
        }
        self.reset_ref_pic();
        for i in 0..cap {
            self.set_unref(i as u8);
        }
        self.ref_pic.ref_list = [[None; MAX_DPB_COUNT]; LIST_A];
        self.last_dec_pic.previous_decoded_picture_in_dpb = None;
        self.last_dec_pic.prev_pic_order_cnt_msb = 0;
        self.last_dec_pic.prev_pic_order_cnt_lsb = 0;
        self.last_dec_pic.last_has_mmco5 = false;
        self.core.param_sets_lost = false;
        self.param_sets_lost_flag = false;
        self.core.pics_full = false;
        self.core.fresh = true;
    }
}

impl Dec<'_> {
    /// 원본 `CWelsDecoder::ParseAccessUnit` (welsDecoderExt.cpp:1348) 의 스레드 수 1 경로 = `DecodeFrame2WithCtx` + 뒤처리.
    /// `src` = `Some(시작 코드 붙은 NAL)` 또는 `None`(원본의 `kpSrc == NULL`, 남은 AU 를 마무리). `out` = 나온 그림 (여기서 `buffering_ready_picture` 로 대기열에 넣어 `status = 0` 이 됨). 반환 = `DS_*` 상태.
    pub fn decode_frame2_with_ctx(&mut self, src: Option<&[u8]>, out: &mut BufInfo) -> i32 {
        self.has_new_sps = false;
        self.param_sets_lost_flag = self.core.param_sets_lost;
        self.freeze_output = self.core.freeze_output;
        self.decode_time_stamp_counter = self.decode_time_stamp_counter.wrapping_add(1);
        self.decoding_time_stamp = self.decode_time_stamp_counter;

        let ret = self.decode_frame2_inner(src, out);

        if let Err(e) = self.init_access_unit_start(out) {
            return ret | e;
        }
        if self.new_seq_begin {
            if let Err(e) = self.alloc_pic_buff_on_new_seq() {
                return ret | e;
            }
        }
        self.core.param_sets_lost = if self.new_seq_begin { false } else { self.param_sets_lost_flag };
        self.core.freeze_output = if self.new_seq_begin { false } else { self.freeze_output };
        ret
    }

    /// 원본 `CWelsDecoder::DecodeFrame2WithCtx` (welsDecoderExt.cpp:755): 입력 검사 → `decode_bs` → 오류 처리 → `buffering_ready_picture`. 반환 = `DS_*`
    fn decode_frame2_inner(&mut self, src: Option<&[u8]>, out: &mut BufInfo) -> i32 {
        let src_len = src.map_or(0, |s| s.len());
        if self.check_bs_buffer(src_len) {
            self.reset_decoder();
            out.status = 0;
            return DS_OUT_OF_MEMORY;
        }
        if src_len > 0 {
            self.end_of_stream_flag = false;
        } else {
            self.end_of_stream_flag = true;
            self.instant_dec_flag = true;
        }
        self.error_code = DS_ERROR_FREE;
        // GetThreadCount <= 1: ppDst = NULL, pDstInfo 0 으로 (입력 시각표만 남김)
        let in_ts = out.in_bs_time_stamp;
        *out = BufInfo { in_bs_time_stamp: in_ts, ..BufInfo::default() };
        out.out_yuv_time_stamp = 0;
        self.time_stamp = in_ts;

        self.decode_bs(src, out);
        self.instant_dec_flag = false;
        if self.error_code != 0 {
            if self.error_code & DS_OUT_OF_MEMORY != 0 {
                if self.core.pics_full {
                    self.restart(); // 빈 그림 칸이 없음: SPS·PPS 를 지키고 다음 I 그림부터
                } else {
                    self.reset_decoder();
                }
                out.status = 0;
                return DS_OUT_OF_MEMORY;
            }
            if self.error_code & DS_REF_LIST_NULL_PTRS != 0 {
                self.restart();
                out.status = 0;
                return DS_REF_LIST_NULL_PTRS;
            }
            // AVC 이고 오류 은폐 꺼짐: 오류가 나면 늘 파라미터 세트 분실 표시
            self.param_sets_lost_flag = true;
            self.buffering_ready_picture(out);
            return self.error_code;
        }
        self.buffering_ready_picture(out);
        DS_ERROR_FREE
    }

    /// 원본 `CheckBsBuffer` (decoder_core.cpp:756). `true` = 오류 (`ExpandBsBuffer` 는 못 하므로 `raw` 가 모자라도 오류).
    /// 원본은 입력이 `iMaxBsBufferSizeInByte / 3` 을 넘으면 버퍼를 늘린다 — 여기서는 고정 크기이므로 `raw` 를 NAL 최대 크기의 3배 이상으로 줄 것.
    fn check_bs_buffer(&mut self, len: usize) -> bool {
        if len > MAX_ACCESS_UNIT_CAPACITY {
            self.error_code |= DS_BITSTREAM_ERROR;
            return true;
        }
        if len + 4 > self.raw.len() {
            self.error_code |= DS_OUT_OF_MEMORY;
            return true;
        }
        false
    }

    /// 원본 `RawDataWrapIsClean` (decoder.cpp:748): `raw` 를 처음부터 다시 쓸 때 대기 중인 NAL 본문(`[0, new_bytes)`)을 덮어쓰지 않는가
    fn raw_data_wrap_is_clean(&self, new_bytes: usize) -> bool {
        let n = (self.au.avail_units_num as usize).min(self.nals.len());
        if n == 0 {
            return true;
        }
        for i in 0..n {
            if self.nals[i].raw_off < new_bytes {
                return false;
            }
        }
        true
    }

    #[inline]
    fn put_raw(&mut self, i: usize, v: u8) {
        if let Some(b) = self.raw.get_mut(i) {
            *b = v;
        }
    }

    /// 원본 `WelsDecodeBs` (decoder.cpp:765): 시작 코드 찾기 → 에뮬레이션 방지 바이트(`00 00 03`) 제거해 `self.raw` 로 복사 → NAL 마다 `parse_nal_header` → (SPS/PPS 는 `parse_non_vcl_nal`) →
    /// `check_and_finish_last_pic` → AU 가 준비되면 `construct_access_unit`. `src == None`(`end_of_stream_flag`) 이면 남은 AU 마무리. 반환 = `self.error_code` (DS_* 비트)
    pub fn decode_bs(&mut self, src: Option<&[u8]>, out: &mut BufInfo) -> i32 {
        if !self.end_of_stream_flag {
            let kp = match src {
                Some(s) => s,
                None => return self.error_code,
            };
            let bs_len = kp.len();
            let start = match detect_start_code_prefix(kp) {
                Some(o) => o,
                None => {
                    self.error_code |= DS_BITSTREAM_ERROR;
                    return DS_BITSTREAM_ERROR;
                }
            };
            let src_length = bs_len - start;
            let raw_end = self.raw.len();

            let mut cur_pos = self.core.raw_cur_pos.min(raw_end);
            if bs_len + 4 > raw_end - cur_pos {
                if !self.raw_data_wrap_is_clean(bs_len + 4) {
                    self.error_code |= DS_OUT_OF_MEMORY;
                    return self.error_code;
                }
                cur_pos = 0;
                self.core.raw_cur_pos = 0;
                if bs_len + 4 > raw_end {
                    self.error_code |= DS_OUT_OF_MEMORY;
                    return self.error_code;
                }
            }

            // 에뮬레이션 방지 바이트 제거하며 복사 (원본 루프와 같은 판정). 원본 포인터 pSrcNal+iSrcIdx = kp[start + src_consumed]
            let mut dst_nal = cur_pos;
            let mut dst_idx = 0usize;
            let mut src_consumed = 0usize;
            let mut nal_begin = start; // 이번 NAL 본문의 kp 안 시작
            let mut nal_start_bytes = false;
            let mut i_ret = 0i32;

            while src_consumed < src_length {
                let p = start + src_consumed;
                if 2 + src_consumed < src_length && kp[p] == 0 && kp[p + 1] == 0 && kp[p + 2] <= 0x03 {
                    let c = kp[p + 2];
                    if nal_start_bytes && c != 0x00 && c != 0x01 {
                        self.error_code |= DS_BITSTREAM_ERROR;
                        return self.error_code;
                    }
                    if c == 0x02 {
                        self.error_code |= DS_BITSTREAM_ERROR;
                        return self.error_code;
                    } else if c == 0x00 {
                        self.put_raw(dst_nal + dst_idx, kp[p]);
                        dst_idx += 1;
                        src_consumed += 1;
                        nal_start_bytes = true;
                    } else if c == 0x03 {
                        if 3 + src_consumed < src_length && kp[p + 3] > 0x03 {
                            // Just skip
                        } else {
                            self.put_raw(dst_nal + dst_idx, 0);
                            self.put_raw(dst_nal + dst_idx + 1, 0);
                            dst_idx += 2;
                        }
                        src_consumed += 3;
                    } else {
                        // 0x01: 다음 NAL 의 시작 코드 → 지금까지 모은 NAL 을 처리
                        nal_start_bytes = false;
                        for k in 0..4 {
                            self.put_raw(dst_nal + dst_idx + k, 0);
                        }
                        let nal_src = &kp[nal_begin.saturating_sub(3)..p + 3];
                        let payload = self.parse_nal_header(dst_nal, dst_idx, nal_src);
                        if let Ok(Some(pl)) = payload {
                            if is_param_sets(self.cur_nal_head.nal_unit_type) {
                                if let Err(e) = self.parse_non_vcl_nal(pl) {
                                    i_ret = if e == 0 { 1 } else { e };
                                }
                            }
                            self.check_and_finish_last_pic(out);
                            if self.au_ready_flag && self.au.avail_units_num != 0 {
                                let _ = self.construct_access_unit(out);
                            }
                        }
                        self.decode_finish_update();

                        if (DS_OUT_OF_MEMORY | DS_NO_PARAM_SETS) & self.error_code != 0 {
                            self.param_sets_lost_flag = true;
                            if DS_OUT_OF_MEMORY & self.error_code != 0 {
                                return self.error_code;
                            }
                        }
                        if i_ret != 0 {
                            if DS_NO_PARAM_SETS & self.error_code != 0 {
                                self.param_sets_lost_flag = true;
                            }
                            return self.error_code;
                        }
                        if self.error_code != ERR_NONE && self.error_code & DS_DATA_ERROR_CONCEALED == 0 {
                            return self.error_code;
                        }

                        dst_nal += dst_idx + 4;
                        if (src_length - src_consumed + 4) > raw_end.saturating_sub(dst_nal) {
                            if !self.raw_data_wrap_is_clean(src_length - src_consumed + 4) {
                                self.error_code |= DS_OUT_OF_MEMORY;
                                return self.error_code;
                            }
                            dst_nal = 0;
                            self.core.raw_cur_pos = 0;
                        } else {
                            self.core.raw_cur_pos = dst_nal;
                        }
                        src_consumed += 3;
                        nal_begin = start + src_consumed;
                        dst_idx = 0;
                    }
                    continue;
                }
                self.put_raw(dst_nal + dst_idx, kp[p]);
                dst_idx += 1;
                src_consumed += 1;
            }

            // 마지막 NAL
            for k in 0..4 {
                self.put_raw(dst_nal + dst_idx + k, 0);
            }
            self.core.raw_cur_pos = dst_nal + dst_idx + 4;
            let nal_src = &kp[nal_begin.saturating_sub(3)..];
            let payload = self.parse_nal_header(dst_nal, dst_idx, nal_src);
            if let Ok(Some(pl)) = payload {
                if is_param_sets(self.cur_nal_head.nal_unit_type) {
                    if let Err(e) = self.parse_non_vcl_nal(pl) {
                        i_ret = if e == 0 { 1 } else { e };
                    }
                }
                self.check_and_finish_last_pic(out);
                if self.au_ready_flag && self.au.avail_units_num != 0 {
                    let _ = self.construct_access_unit(out);
                }
            }
            self.decode_finish_update();

            if (DS_OUT_OF_MEMORY | DS_NO_PARAM_SETS) & self.error_code != 0 {
                self.param_sets_lost_flag = true;
                return self.error_code;
            }
            if i_ret != 0 {
                if DS_NO_PARAM_SETS & self.error_code != 0 {
                    self.param_sets_lost_flag = true;
                }
                return self.error_code;
            }
        } else {
            // 보충 입력 없이 남은 그림만 마무리
            if self.au.avail_units_num == 0 {
                return self.error_code;
            }
            self.au.end_pos = self.au.avail_units_num - 1;
            let _ = self.construct_access_unit(out);
            self.decode_finish_update();
            if (DS_OUT_OF_MEMORY | DS_NO_PARAM_SETS) & self.error_code != 0 {
                self.param_sets_lost_flag = true;
                return self.error_code;
            }
        }
        self.error_code
    }

    /// 원본 `DecodeFinishUpdate` (decoder_core.cpp:2270) + `WriteBackActiveParameters` (2246)
    fn decode_finish_update(&mut self) {
        self.new_seq_begin = false;
        // WriteBackActiveParameters
        let flags = self.sps_ctx.overwrite_flags;
        if flags & OVERWRITE_PPS != 0 {
            let tmp = self.ppss[MAX_PPS_COUNT];
            let id = tmp.pps_id.max(0) as usize;
            if id < MAX_PPS_COUNT {
                self.ppss[id] = tmp;
            }
        }
        if flags & OVERWRITE_SPS != 0 {
            let tmp = self.spss[MAX_SPS_COUNT];
            let id = tmp.sps_id.max(0) as usize;
            if id < MAX_SPS_COUNT {
                self.spss[id] = tmp;
            }
            self.new_seq_begin = true;
        }
        self.sps_ctx.overwrite_flags = 0;
        self.new_seq_begin = self.new_seq_begin || self.next_new_seq_begin;
        self.next_new_seq_begin = false;
        if self.new_seq_begin {
            self.reset_active_sps_for_each_layer();
        }
    }

    /// 원본 `CheckAndFinishLastPic` (decoder_core.cpp:2949). 반환값은 원본도 쓰지 않음 (`true` 는 안 나옴)
    pub fn check_and_finish_last_pic(&mut self, out: &mut BufInfo) -> bool {
        let t = self.cur_nal_head.nal_unit_type;
        let mut boundary = false;
        if t == NAL_UNIT_CODED_SLICE || t == NAL_UNIT_CODED_SLICE_IDR {
            let end = self.au.end_pos as usize;
            if self.total_num_mb_rec != 0 {
                if let Some(cur) = self.nals.get(end) {
                    boundary = self.check_access_unit_boundary_ext(&self.last_dec_pic.last_nal_hdr_ext, &cur.header, &self.last_dec_pic.last_slice_header, &cur.sh);
                }
            }
        } else {
            if t == NAL_UNIT_AU_DELIMITER || t == NAL_UNIT_SEI {
                boundary = true;
            } else if t == NAL_UNIT_SPS {
                boundary = self.sps_ctx.overwrite_flags & OVERWRITE_SPS != 0;
            } else if t == NAL_UNIT_PPS {
                boundary = self.sps_ctx.overwrite_flags & OVERWRITE_PPS != 0;
            }
            if boundary && self.au.avail_units_num != 0 {
                let _ = self.construct_access_unit(out);
            }
        }

        // 오류 은폐 자리: 그림이 덜 복원됐으면 (오류 은폐 꺼짐) 그대로 내보내 보고 실패 표시
        if boundary && self.total_num_mb_rec != 0 && self.need_error_con() {
            if self.decode_frame_construction(out).is_err() {
                let last_ref = self.last_dec_pic.last_nal_hdr_ext.header.nal_ref_idc;
                if last_ref > 0 && self.last_dec_pic.last_nal_hdr_ext.temporal_id == 0 {
                    self.error_code |= DS_NO_PARAM_SETS;
                } else {
                    self.error_code |= DS_BITSTREAM_ERROR;
                }
                self.dec_pic = None;
                return false;
            }
            self.dec_pic = None;
            let first = self.au.start_pos as usize;
            if self.nals.get(first).is_some_and(|n| n.header.header.nal_ref_idc > 0) {
                self.last_dec_pic.prev_frame_num = self.last_dec_pic.last_slice_header.frame_num;
            }
            if self.last_dec_pic.last_has_mmco5 {
                self.last_dec_pic.prev_frame_num = 0;
            }
        }
        false
    }

    /// 원본 `NeedErrorCon` (error_concealment.cpp:493): 복원 안 된 MB 가 있는가
    fn need_error_con(&self) -> bool {
        let n = (self.sps.mb_width * self.sps.mb_height) as usize;
        self.mbs.iter().take(n).any(|m| !m.mb_correctly_decoded_flag)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 접근 단위 목록 관리
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본의 포인터 맞바꿈: 칸 내용을 맞바꾸고 `pSliceHeader` 추적 번호도 따라 옮긴다
    fn swap_nal(&mut self, a: usize, b: usize) {
        self.nals.swap(a, b);
        if self.core.sh_ptr == a {
            self.core.sh_ptr = b;
        } else if self.core.sh_ptr == b {
            self.core.sh_ptr = a;
        }
    }

    /// 원본 `ResetCurrentAccessUnit` (decoder_core.cpp:1829): 방금 해독한 AU 의 NAL 칸들을 뒤쪽(다음 AU)과 맞바꿔 앞으로 모음
    fn reset_current_access_unit(&mut self) {
        self.au.start_pos = 0;
        self.au.end_pos = 0;
        self.au.completed_au_flag = false;
        if self.au.actual_units_num > 0 {
            let actual = self.au.actual_units_num as usize;
            let avail = self.au.avail_units_num as usize;
            if actual > avail {
                self.au.actual_units_num = 0;
                self.au.avail_units_num = 0;
                return;
            }
            let left = avail - actual;
            let swap_limit = if avail <= self.nals.len() { left } else { 0 };
            for i in 0..swap_limit {
                self.swap_nal(actual + i, i);
            }
            self.au.actual_units_num = swap_limit as u32;
            self.au.avail_units_num = swap_limit as u32;
        }
    }

    /// 원본 `ForceResetCurrentAccessUnit` (decoder_core.cpp:1864)
    fn force_reset_current_access_unit(&mut self) {
        let end = self.au.end_pos as usize;
        let avail = self.au.avail_units_num as usize;
        let mut suc = end + 1;
        let mut cur = 0usize;
        while suc < avail && suc < self.nals.len() {
            self.swap_nal(suc, cur);
            suc += 1;
            cur += 1;
        }
        if self.au.avail_units_num > self.au.end_pos {
            self.au.avail_units_num -= self.au.end_pos + 1;
        } else {
            self.au.avail_units_num = 0;
        }
        self.au.actual_units_num = 0;
        self.au.start_pos = 0;
        self.au.end_pos = 0;
        self.au.completed_au_flag = false;
    }

    /// 원본 `UpdateAccessUnit` (decoder_core.cpp:1465): AU 확정. 새 시퀀스·파라미터 분실인데 IDR 이 없으면 거절 (`LONG_TERM_REF` 가지: `dsNoParamSets`)
    fn update_access_unit(&mut self) -> R<()> {
        let idx = self.au.end_pos as usize;
        self.au.actual_units_num = self.au.end_pos + 1;
        self.au.completed_au_flag = true;
        let _ = idx;
        if self.param_sets_lost_flag || self.new_seq_begin {
            let actual = (self.au.actual_units_num as usize).min(self.nals.len());
            let mut found = false;
            for i in 0..actual {
                let n = &self.nals[i];
                if n.header.header.nal_unit_type == NAL_UNIT_CODED_SLICE_IDR || n.header.idr_flag || (self.core.fresh && n.sh.slice_type == I_SLICE) {
                    found = true;
                    break;
                }
            }
            if !found {
                self.error_code |= DS_REF_LOST;
                self.error_code |= DS_NO_PARAM_SETS;
                return Err(DS_NO_PARAM_SETS);
            }
        }
        Ok(())
    }

    /// 원본 `CheckNewSeqBeginAndUpdateActiveLayerSps` (decoder_core.cpp:2200): 지금 AU 가 새 시퀀스의 시작인가 (IDR 이 있거나 활성 SPS 와 다름). 활성 SPS 갱신.
    fn check_new_seq_begin_and_update_active_sps(&mut self) -> bool {
        let mut new_seq = false;
        let mut tmp: Option<u8> = None;
        let start = self.au.start_pos as usize;
        let end = self.au.end_pos as usize;
        let mut i = start;
        while i <= end {
            if let Some(n) = self.nals.get(i) {
                tmp = if n.sh.mb_width == 0 { None } else { Some(n.sh.sps_id.clamp(0, 255) as u8) };
                if n.header.header.nal_unit_type == NAL_UNIT_CODED_SLICE_IDR || n.header.idr_flag {
                    new_seq = true;
                }
            }
            i += 1;
        }
        if tmp != self.sps_ctx.active_sps {
            new_seq = true;
        }
        if !new_seq {
            if self.sps_ctx.active_sps.is_none() && tmp.is_some() {
                self.sps_ctx.active_sps = tmp;
            }
        } else {
            self.sps_ctx.active_sps = tmp;
        }
        new_seq
    }

    /// 원본 `WelsDecodeInitAccessUnitStart` (decoder_core.cpp:2288): 목록의 AU 를 대상으로 새 시퀀스 판정·`seq_num` 증가·`sps/pps` 지정.
    fn init_access_unit_start(&mut self, out: &mut BufInfo) -> R<()> {
        self.au_ready_flag = false;
        self.last_dec_pic.last_has_mmco5 = false;
        let tmp_new = self.check_new_seq_begin_and_update_active_sps();
        if tmp_new {
            self.core.stream_seq_num = self.core.stream_seq_num.wrapping_add(1);
        }
        self.new_seq_begin = self.new_seq_begin || tmp_new;
        self.seq_num = self.core.stream_seq_num;
        // WelsDecodeAccessUnitStart (AVC: 목록 연속성 검사 없음)
        let r = self.update_access_unit();
        if r.is_ok() {
            self.au.start_pos = 0;
        }
        if let Err(e) = r {
            self.force_reset_current_access_unit();
            out.status = 0;
            self.new_seq_begin = self.new_seq_begin || self.next_new_seq_begin;
            self.next_new_seq_begin = false;
            if self.new_seq_begin {
                self.reset_active_sps_for_each_layer();
            }
            return Err(e);
        }
        let first = self.au.start_pos as usize;
        if let Some(n) = self.nals.get(first) {
            let (sid, pid) = (n.sh.sps_id.max(0) as usize, n.sh.pps_id.max(0) as usize);
            if let Some(s) = self.spss.get(sid) {
                self.sps = *s;
            }
            if let Some(p) = self.ppss.get(pid) {
                self.pps = *p;
            }
        }
        Ok(())
    }

    /// 원본 `WelsDecodeAccessUnitEnd` (2185): 마지막 NAL 의 머리를 "직전 그림 정보"로 보관하고 목록 정리
    fn decode_access_unit_end(&mut self) {
        let end = self.au.end_pos as usize;
        if let Some(n) = self.nals.get(end) {
            self.last_dec_pic.last_nal_hdr_ext = n.header;
            self.last_dec_pic.last_slice_header = n.sh;
        }
        self.reset_current_access_unit();
    }

    /// 원본 `AllocPicBuffOnNewSeqBegin` (decoder_core.cpp:2329): `WelsResetRefPic` + `SyncPictureResolutionExt`
    fn alloc_pic_buff_on_new_seq(&mut self) -> R<()> {
        self.reset_ref_pic();
        let (w, h) = (self.sps.mb_width as i32, self.sps.mb_height as i32);
        self.sync_picture_resolution(w, h)
    }

    /// 원본 `ConstructAccessUnit` (decoder_core.cpp:2382) / `InitConstructAccessUnit` (2353): 목록의 (끝 위치까지) AU 를 해독
    pub fn construct_access_unit(&mut self, out: &mut BufInfo) -> R<()> {
        // InitConstructAccessUnit
        self.init_access_unit_start(out)?;
        if self.new_seq_begin {
            self.alloc_pic_buff_on_new_seq()?;
        }
        let r = self.decode_current_access_unit(out);
        self.decode_access_unit_end();
        r
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 슬라이스 해독
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `InitialDqLayersContext` (decoder_core.cpp:1513) + `SyncPictureResolutionExt` (decoder.cpp:980): 해상도에 맞춰 그림 대기열(`request_pic_buffers`)과 현재 그림 MB 배열을 준비.
    /// 원본은 더 커질 때만 배열을 새로 만들어(0 으로 채움) 같거나 작으면 그대로 둔다 — 같은 규칙.
    pub fn sync_picture_resolution(&mut self, mb_width: i32, mb_height: i32) -> R<()> {
        let pic_w = mb_width.wrapping_shl(4);
        let pic_h = mb_height.wrapping_shl(4);
        match self.request_pic_buffers(mb_width, mb_height) {
            Ok(realloc) => {
                if realloc {
                    self.dec_pic = None;
                }
            }
            Err(e) => {
                self.error_code |= DS_OUT_OF_MEMORY;
                return Err(e);
            }
        }
        // InitialDqLayersContext
        if pic_w <= 0 || pic_h <= 0 {
            self.error_code |= DS_OUT_OF_MEMORY;
            return Err(ERR_INFO_INVALID_PARAM);
        }
        self.core.mb_w = (pic_w + 15) >> 4;
        self.core.mb_h = (pic_h + 15) >> 4;
        if self.core.dq_layers_mem && pic_w <= self.core.pic_width_req && pic_h <= self.core.pic_height_req {
            return Ok(());
        }
        let n = (self.core.mb_w as usize) * (self.core.mb_h as usize);
        if n > self.mbs.len() || n * MB_COEFF_LIST_SIZE > self.coef.len() {
            self.error_code |= DS_OUT_OF_MEMORY;
            return Err(ERR_INFO_OUT_OF_MEMORY);
        }
        for m in self.mbs.iter_mut().take(n) {
            *m = MbInfo::default();
            m.slice_idc = -1;
        }
        for c in self.coef.iter_mut().take(n * MB_COEFF_LIST_SIZE) {
            *c = 0;
        }
        self.core.dq_layers_mem = true;
        self.core.pic_width_req = pic_w;
        self.core.pic_height_req = pic_h;
        Ok(())
    }

    /// 원본 `DecodeCurrentAccessUnit` (decoder_core.cpp:2520~2948): AU 안 슬라이스들을 풀고(`decode_slice` + `target_slice_construction`), 그림 완성이면 `decode_frame_construction`·참조 표시·둘레 늘이기
    pub fn decode_current_access_unit(&mut self, out: &mut BufInfo) -> R<()> {
        let mut idx = self.au.start_pos as usize;
        let end_idx = self.au.end_pos as usize;
        let mut all_ref_complete = true;
        self.nal_ref_idc = 0;
        // 보관 영역의 현재 내용으로 (원본 pSps/pPps 는 포인터)
        if let Some(n) = self.nals.get(idx) {
            let (sid, pid) = (n.sh.sps_id.max(0) as usize, n.sh.pps_id.max(0) as usize);
            if let Some(s) = self.spss.get(sid) {
                self.sps = *s;
            }
            if let Some(p) = self.ppss.get(pid) {
                self.pps = *p;
            }
        }
        let mut last_frame_num = 0i32;

        while idx <= end_idx {
            let Some(first) = self.nals.get(idx) else {
                return Ok(());
            };
            let first_ts = first.time_stamp;
            if self.dec_pic.is_none() {
                self.dec_pic = self.prefetch_pic();
                if self.total_num_mb_rec != 0 {
                    self.total_num_mb_rec = 0;
                }
                let Some(d) = self.dec_pic else {
                    self.error_code |= DS_OUT_OF_MEMORY;
                    self.core.pics_full = true;
                    return Err(ERR_INFO_REF_COUNT_OVERFLOW);
                };
                self.pics[usize::from(d)].new_seq_begin = self.new_seq_begin;
            } else if self.total_num_mb_rec == 0 {
                if let Some(d) = self.dec_pic {
                    self.pics[usize::from(d)].new_seq_begin = self.new_seq_begin;
                }
            }
            let Some(d) = self.dec_pic else {
                return Err(ERR_INFO_REF_COUNT_OVERFLOW);
            };
            let du = usize::from(d);
            self.pics[du].time_stamp = first_ts;
            self.pics[du].decoding_time_stamp = self.decoding_time_stamp;

            if self.total_num_mb_rec == 0 {
                // 그림 시작: MB 정보 초기화
                let n = ((self.core.mb_w * self.core.mb_h).max(0) as usize).min(self.mbs.len());
                for m in self.mbs.iter_mut().take(n) {
                    m.slice_idc = -1;
                }
                let n2 = ((self.sps.mb_width * self.sps.mb_height) as usize).min(self.mbs.len());
                for m in self.mbs.iter_mut().take(n2) {
                    m.mb_correctly_decoded_flag = false;
                    m.mb_ref_concealed_flag = false;
                }
                self.pics[du].ref_pic = [[None; MAX_DPB_COUNT]; LIST_A];
                self.pics[du].mb_num = (self.sps.mb_width * self.sps.mb_height) as i32;
                self.pics[du].mb_eced_num = 0;
                self.pics[du].mb_eced_prop_num = 0;
            }
            self.mb.rpl_error = false;
            self.init_dec_block_offsets();

            let mut last_id_d: i32 = -1;
            // 같은 계층(DQ)의 슬라이스들
            loop {
                let nal = match self.nals.get(idx) {
                    Some(n) => *n,
                    None => break,
                };
                self.mb.rpl_error = false;
                let sh = nal.sh;
                let curr_id_d = i32::from(nal.header.dependency_id);
                self.pics[du].frame_num = sh.frame_num;
                self.pics[du].frame_poc = sh.pic_order_cnt_lsb;
                self.pics[du].idr_flag = nal.header.idr_flag;
                self.pics[du].slice_type = sh.slice_type;
                last_frame_num = sh.frame_num;
                self.nal_ref_idc = nal.header.header.nal_ref_idc;

                // 슬라이스가 쓰는 SPS/PPS (보관 영역의 현재 내용)
                if let Some(s) = self.spss.get(sh.sps_id.max(0) as usize) {
                    self.sps = *s;
                }
                if let Some(p) = self.ppss.get(sh.pps_id.max(0) as usize) {
                    self.pps = *p;
                }

                // FmoParamUpdate: 슬라이스 그룹이 둘 이상이면 (Baseline FMO) 이 해독기는 지원 안 함
                if self.pps.num_slice_groups > 1 {
                    self.error_code |= DS_BITSTREAM_ERROR;
                    return Err(sh_err(ERR_INFO_FMO_INIT_FAIL));
                }

                // WelsDqLayerDecodeStart
                self.core.sh_ptr = idx;
                self.slice_type = sh.slice_type;
                self.used_as_ref = false;
                self.frame_num = sh.frame_num;

                // InitDqLayerInfo
                self.init_dq_layer_info(&nal, d);

                if !self.sps.gaps_in_frame_num_value_allowed_flag {
                    let idr = nal.header.idr_flag || nal.header.header.nal_unit_type == NAL_UNIT_CODED_SLICE_IDR;
                    let prev = self.last_dec_pic.prev_frame_num;
                    let mask = ((1i64 << self.sps.log2_max_frame_num.min(31)) - 1) as i32;
                    let start = self.core.fresh && sh.slice_type == I_SLICE;
                    if !idr && !start && sh.frame_num != prev && sh.frame_num != (prev.wrapping_add(1) & mask) {
                        self.error_code |= DS_REF_LOST;
                        self.param_sets_lost_flag = true;
                        return Err(sh_err(ERR_INFO_REFERENCE_PIC_LOST));
                    }
                }

                // 참조 목록 (원본은 DependencyIdMax/QualityId 0 이고 isNewFrame 이라 슬라이스마다 만든다)
                if let Err(e) = self.init_ref_pic_list(self.nal_ref_idc, sh.pic_order_cnt_lsb) {
                    self.mb.rpl_error = true;
                    self.error_code |= DS_REF_LOST; // HandleReferenceLost
                    if self.total_num_mb_rec == 0 {
                        self.dec_pic = None;
                    }
                    return Err(e);
                }
                // 시간 직접 모드 mv 비율
                if sh.slice_type == B_SLICE && sh.direct_spatial_mv_pred_flag == 0 {
                    let _ = self.compute_colocated_temporal_scaling();
                }

                // 슬라이스 구문 해독
                let raw = core::mem::take(&mut self.raw);
                let r = {
                    let end = (nal.raw_off + nal.bits.div_ceil(8)).min(raw.len());
                    match raw.get(nal.raw_off..end) {
                        Some(body) => {
                            let mut br = BitReader::new(body, nal.bits);
                            br.set_pos(nal.bit_pos);
                            self.decode_slice(&mut br)
                        }
                        None => Err(ERR_INFO_INVALID_ACCESS),
                    }
                };
                self.raw = raw;
                if let Err(e) = r {
                    self.error_code |= DS_BITSTREAM_ERROR; // HandleReferenceLostL0
                    if self.total_num_mb_rec == 0 {
                        self.dec_pic = None;
                    }
                    return Err(e);
                }

                // 복원 + 디블로킹
                if let Err(e) = self.target_slice_construction() {
                    self.error_code |= DS_BITSTREAM_ERROR; // HandleReferenceLostL0
                    self.pics[du].is_complete = false;
                    return Err(e);
                }
                if all_ref_complete && self.slice_type != I_SLICE {
                    if self.ref_pic.ref_count[LIST_0] > 0 {
                        all_ref_complete &= self.check_ref_pictures_complete();
                    } else {
                        all_ref_complete = false;
                    }
                }

                last_id_d = curr_id_d;
                idx += 1;
                if idx > end_idx || self.nals.get(idx).is_none_or(|n| i32::from(n.header.dependency_id) != last_id_d) {
                    break;
                }
            }
            let _ = last_id_d;

            self.pics[du].is_complete = all_ref_complete;
            if !all_ref_complete {
                self.error_code |= DS_DATA_ERROR_CONCEALED;
            }

            // 한 계층(=그림) 해독이 끝남 (layer_dq_id == 목표(0))
            self.last_dec_pic.decoding_time_stamp = self.decoding_time_stamp;
            self.decode_frame_construction(out)?;
            self.last_dec_pic.previous_decoded_picture_in_dpb = Some(d);
            self.used_as_ref = self.nal_ref_idc > 0;
            if self.used_as_ref {
                for list in 0..LIST_A {
                    let mut i = 0;
                    while i < MAX_DPB_COUNT && self.ref_pic.ref_list[list][i].is_some() {
                        self.pics[du].ref_pic[list][i] = self.ref_pic.ref_list[list][i];
                        i += 1;
                    }
                }
                if let Err(e) = self.mark_as_ref() {
                    if e == ERR_INFO_DUPLICATE_FRAME_NUM {
                        self.error_code |= DS_BITSTREAM_ERROR;
                    }
                    self.dec_pic = None;
                    return Err(e);
                }
                self.expand_referencing_picture(d);
            }
            self.dec_pic = None;
            self.core.fresh = false;

            // 정상 해독된 그림의 frame_num 을 다음 비교용으로
            let start = self.au.start_pos as usize;
            if self.nals.get(start).is_some_and(|n| n.header.header.nal_ref_idc > 0) {
                self.last_dec_pic.prev_frame_num = last_frame_num;
            }
            if self.last_dec_pic.last_has_mmco5 {
                self.last_dec_pic.prev_frame_num = 0;
            }
        }
        Ok(())
    }

    /// 원본 `InitDqLayerInfo` (decoder_core.cpp:2408) 의 AVC 부분: 슬라이스 머리·상태를 `self.dq` 에 복사
    fn init_dq_layer_info(&mut self, nal: &NalUnit, pic: u8) {
        let sh = &nal.sh;
        let (ls, cs) = {
            let p = &self.pics[usize::from(pic)];
            (p.linesize[0], p.linesize[1])
        };
        self.dq.sh = *sh;
        self.dq.slice = SliceState { last_mb_qp: sh.slice_qp, ..SliceState::default() };
        self.dq.nal_header = nal.header;
        self.dq.dec = Some(pic);
        self.dq.mb_width = sh.mb_width;
        self.dq.mb_height = sh.mb_height;
        self.dq.luma_stride = ls;
        self.dq.chroma_stride = cs;
        self.dq.slice_group_change_cycle = sh.slice_group_change_cycle;
        self.dq.use_weight_prediction_flag = self.pps.weighted_pred_flag;
        self.dq.use_weighted_bipred_idc = self.pps.weighted_bipred_idc != 0;
    }

    /// 원본 `CheckRefPicturesComplete` (decoder_core.cpp:3030): 이 슬라이스 MB 들이 가리키는 참조 그림이 모두 완전한가
    fn check_ref_pictures_complete(&self) -> bool {
        let Some(d) = self.dec_pic else {
            return false;
        };
        let base = self.pic_mb_base(d);
        let first = self.dq.sh.first_mb_in_slice.max(0) as usize;
        let n = self.dq.slice.total_mb_in_cur_slice.max(0) as usize;
        let ref_ok = |ri: i8| -> bool {
            if ri < 0 {
                return false;
            }
            match self.ref_pic.ref_list[LIST_0].get(ri as usize).copied().flatten() {
                Some(p) => self.pics[usize::from(p)].is_complete,
                None => false,
            }
        };
        let mut all = true;
        let mut real = first;
        let mut i = 0;
        while all && i < n {
            let Some(pm) = self.pic_mb.get(base + real) else {
                return false;
            };
            let r = &pm.ref_idx[0];
            match pm.mb_type {
                MB_TYPE_SKIP | MB_TYPE_16X16 => {
                    all &= ref_ok(r[0]);
                }
                MB_TYPE_16X8 => {
                    all &= ref_ok(r[0]);
                    all &= ref_ok(r[8]);
                }
                MB_TYPE_8X16 => {
                    all &= ref_ok(r[0]);
                    all &= ref_ok(r[2]);
                }
                MB_TYPE_8X8 | MB_TYPE_8X8_REF0 => {
                    all &= ref_ok(r[0]);
                    all &= ref_ok(r[2]);
                    all &= ref_ok(r[8]);
                    all &= ref_ok(r[10]);
                }
                _ => {}
            }
            i += 1;
            real = first + i;
        }
        all
    }

    /// 원본 `DecodeFrameConstruction` (decoder_core.cpp:47): 한 그림이 다 풀리면 `out`(SBufferInfo) 을 채움 (자르기 적용한 `dst`·`width`·`height`·`stride`), 모자라면(`total_num_mb_rec != 전체`)
    /// `instant_dec_flag` 일 때 `ERR_INFO_MB_NUM_INADEQUATE`. 오류 은폐 꺼짐 가지: 덜 풀린 그림은 내보내지 않고 `dsBitstreamError`.
    pub fn decode_frame_construction(&mut self, out: &mut BufInfo) -> R<()> {
        let Some(d) = self.dec_pic else {
            return Err(ERR_INFO_INVALID_PTR);
        };
        let du = usize::from(d);
        let k_width = self.dq.mb_width.wrapping_shl(4);
        let k_height = self.dq.mb_height.wrapping_shl(4);
        let total = self.dq.mb_width.wrapping_mul(self.dq.mb_height);
        let mut frame_complete = true;

        if self.pics[du].new_seq_begin {
            if let Some(s) = self.spss.get(self.dq.sh.sps_id.max(0) as usize) {
                self.frame_crop = s.frame_crop;
            }
            self.param_sets_lost_flag = false;
        }
        let crop = self.frame_crop;
        let actual_w = k_width.wrapping_sub(crop.left_offset.wrapping_add(crop.right_offset).wrapping_mul(2));
        let actual_h = k_height.wrapping_sub(crop.top_offset.wrapping_add(crop.bottom_offset).wrapping_mul(2));

        if self.total_num_mb_rec != total {
            frame_complete = false;
            if self.instant_dec_flag {
                return Err(ERR_INFO_MB_NUM_INADEQUATE);
            }
        } else if self.dq.nal_header.idr_flag && self.error_code == DS_ERROR_FREE {
            self.pics[du].is_complete = true;
            self.freeze_output = false;
        }
        self.total_num_mb_rec = 0;

        // 정상 출력 경로
        let pic = self.pics[du];
        out.out_yuv_time_stamp = pic.time_stamp;
        let off = |plane: usize, top: i32, left: i32, ls: i32| -> usize { (pic.data_off[plane] as i64 + i64::from(top) * i64::from(ls) + i64::from(left)).max(0) as usize };
        out.dst[0] = off(0, crop.top_offset.wrapping_mul(2), crop.left_offset.wrapping_mul(2), pic.linesize[0]);
        out.dst[1] = off(1, crop.top_offset, crop.left_offset, pic.linesize[1]);
        out.dst[2] = off(2, crop.top_offset, crop.left_offset, pic.linesize[1]);
        out.width = actual_w;
        out.height = actual_h;
        out.stride = [pic.linesize[0], pic.linesize[1]];
        out.status = 1;
        // ERROR_CON_DISABLE: 덜 풀렸거나 완전하지 않은 그림은 내보내지 않음
        out.status = i32::from(frame_complete && pic.is_complete);
        if out.status == 0 {
            if !frame_complete {
                self.error_code |= DS_BITSTREAM_ERROR;
            }
            return Err(ERR_INFO_MB_NUM_INADEQUATE);
        }
        if self.freeze_output {
            out.status = 0;
        }
        Ok(())
    }

    /// 원본 `WelsDecodeSlice` (decode_slice.cpp:1515): 슬라이스 시작 처리(CABAC 초기화, 스케일링 표) + MB 루프(`mb::decode_mb`).
    /// `br` = 슬라이스 머리 뒤 위치의 비트 읽개.
    pub fn decode_slice(&mut self, br: &mut BitReader<'_>) -> R<()> {
        self.dq.slice.total_mb_in_cur_slice = 0;
        let sh = self.dq.sh;
        self.constrained_intra_pred = self.pps.constrained_intra_pred_flag;
        self.slice_type = sh.slice_type;
        if self.pps.entropy_coding_mode_flag {
            self.cabac_slice_start(br, sh.slice_type, sh.cabac_init_idc, sh.slice_qp)?;
            self.dq.slice.last_delta_qp = 0;
        }
        let _ = self.calc_deq_coeff_scaling_list();

        let count_mb = self.spss.get(sh.sps_id.max(0) as usize).map_or(0, |s| s.total_mb_count) as i32;
        let mb_w = self.dq.mb_width;
        let mut next = sh.first_mb_in_slice;
        let slice_idc = (sh.first_mb_in_slice << 7).wrapping_add(i32::from(self.dq.nal_header.layer_dq_id));
        self.dq.slice.mb_skip_run = -1;
        if mb_w <= 0 {
            return Err(sh_err(ERR_INFO_INVALID_ACCESS));
        }
        self.dq.mb_x = next % mb_w;
        self.dq.mb_y = next / mb_w;
        self.dq.mb_xy_index = next;

        loop {
            if next < 0 || next >= count_mb || next as usize >= self.mbs.len() {
                break;
            }
            self.mbs[next as usize].slice_idc = slice_idc;
            self.mb.mb_ref_concealed = false;
            let eos = self.decode_mb(br)?;
            self.mbs[next as usize].mb_ref_concealed_flag = self.mb.mb_ref_concealed;
            self.dq.slice.total_mb_in_cur_slice += 1;
            if eos {
                break;
            }
            next += 1;
            self.dq.mb_x = next % mb_w;
            self.dq.mb_y = next / mb_w;
            self.dq.mb_xy_index = next;
        }
        Ok(())
    }

    /// 원본 `WelsTargetSliceConstruction` (decode_slice.cpp:81): 슬라이스 MB 들을 복원(`target_mb_construction`) → 디블로킹(`deblocking_filter_slice`, idc != 1 일 때)
    pub fn target_slice_construction(&mut self) -> R<()> {
        let sh = self.dq.sh;
        let total_mb_target = self.spss.get(sh.sps_id.max(0) as usize).map_or(0, |s| s.total_mb_count) as i32;
        let cur_w = self.dq.mb_width.wrapping_shl(4);
        let cur_h = self.dq.mb_height.wrapping_shl(4);
        let Some(d) = self.dec_pic else {
            return Err(ERR_INFO_MB_RECON_FAIL);
        };
        let mb_w = self.dq.mb_width;
        if mb_w <= 0 {
            return Err(ERR_INFO_MB_RECON_FAIL);
        }
        let total_in_slice = self.dq.slice.total_mb_in_cur_slice;
        let mut count = 0i32;
        let mut next = sh.first_mb_in_slice;
        self.dq.mb_x = next % mb_w;
        self.dq.mb_y = next / mb_w;
        self.dq.mb_xy_index = next;

        if next == 0 {
            self.pics[usize::from(d)].sps_id = self.sps.sps_id;
            self.pics[usize::from(d)].pps_id = self.pps.pps_id;
            self.pics[usize::from(d)].quality_id = self.dq.nal_header.quality_id;
        }

        loop {
            if count >= total_in_slice {
                break;
            }
            if next < 0 || next as usize >= self.mbs.len() {
                return Err(ERR_INFO_MB_RECON_FAIL);
            }
            if self.target_mb_construction().is_err() {
                return Err(ERR_INFO_MB_RECON_FAIL);
            }
            count += 1;
            if !self.mbs[next as usize].mb_correctly_decoded_flag {
                self.mbs[next as usize].mb_correctly_decoded_flag = true;
                self.pics[d as usize].mb_eced_prop_num += i32::from(self.mbs[next as usize].mb_ref_concealed_flag);
                self.total_num_mb_rec += 1;
            }
            if self.total_num_mb_rec > total_mb_target {
                return Err(ERR_INFO_MB_NUM_EXCEED_FAIL);
            }
            next += 1;
            if next >= total_mb_target {
                break;
            }
            self.dq.mb_x = next % mb_w;
            self.dq.mb_y = next / mb_w;
            self.dq.mb_xy_index = next;
        }

        self.pics[usize::from(d)].width_in_pixel = cur_w;
        self.pics[usize::from(d)].height_in_pixel = cur_h;

        let st = self.dq.slice_type_of_header();
        if st != I_SLICE && st != P_SLICE && st != B_SLICE {
            return Ok(());
        }
        if sh.disable_deblocking_filter_idc == 1 || self.dq.slice.total_mb_in_cur_slice <= 0 {
            return Ok(());
        }
        let _ = self.deblocking_filter_slice();
        Ok(())
    }

    /// 원본 `WelsTargetMbConstruction` (decode_slice.cpp:334): I_PCM 은 그대로 두고, 인트라면 `mb_intra_prediction_construction`, 인터면 `mb_inter_construction`
    pub fn target_mb_construction(&mut self) -> R<()> {
        let Some(d) = self.dec_pic else {
            return Err(ERR_INFO_MB_RECON_FAIL);
        };
        let xy = self.dq.mb_xy_index.max(0) as usize;
        let mb_type = match self.pic_mb.get(self.pic_mb_base(d) + xy) {
            Some(p) => p.mb_type,
            None => return Err(ERR_INFO_MB_RECON_FAIL),
        };
        if mb_type == MB_TYPE_INTRA_PCM {
            // 파싱 때 이미 화소를 썼음
            Ok(())
        } else if is_intra(mb_type) {
            let _ = self.mb_intra_prediction_construction(true);
            Ok(())
        } else if is_inter(mb_type) {
            let cbp = self.mbs.get(xy).map_or(0, |m| m.cbp);
            if cbp == 0 {
                // uiCbp == 0 (SKIP 포함)
                if !self.check_ref_pics() {
                    return Err(ERR_INFO_MB_RECON_FAIL);
                }
                self.mb_inter_prediction()
            } else {
                let _ = self.mb_inter_construction();
                Ok(())
            }
        } else {
            Err(ERR_INFO_MB_RECON_FAIL)
        }
    }

}

/// `IS_PARAM_SETS_NALS`
#[inline]
fn is_param_sets(t: u8) -> bool {
    t == NAL_UNIT_SPS || t == NAL_UNIT_PPS || t == NAL_UNIT_SUBSET_SPS
}

impl DqLayer {
    /// 현재 슬라이스 머리의 슬라이스 종류 (`pCurSlice->eSliceType`)
    #[inline]
    fn slice_type_of_header(&self) -> u8 {
        self.sh.slice_type
    }
}

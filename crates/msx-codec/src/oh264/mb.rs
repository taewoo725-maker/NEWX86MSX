// made in Kim.T.W. 수정일 : 2026-11-28
//! MB 해독 구동 (구문 해독 단계) — **담당: mb 에이전트**.
//!
//! 원본: `decoder/core/src/decode_slice.cpp` 의 MB 단위 함수 전부:
//! - 인트라 모드 구문 `ParseIntra4x4Mode` (447) `ParseIntra8x8Mode` (525) `ParseIntra16x16Mode` (610) + 이웃→샘플 사용 가능 표 `WelsMapNxNNeighToSample*`·`WelsMap16x16NeighToSample*` (382~446),
//! - CABAC: `WelsDecodeMbCabacISliceBaseMode0` (646) `…ISlice` (853) `…PSliceBaseMode0` (858) `…BSliceBaseMode0` (1095) `WelsDecodeMbCabacPSlice` (1337) `…BSlice` (1402),
//! - CAVLC: `WelsActualDecodeMbCavlcISlice` (1784) `WelsDecodeMbCavlcISlice` (2073) `WelsActualDecodeMbCavlcPSlice` (2114) `…PSlice` (2457) `WelsDecodeMbCavlcBSlice` (2551) `WelsActualDecodeMbCavlcBSlice` (2668),
//! - 이웃 캐시 채우기 (parse_mb_syn_cavlc.cpp 56~668): `GetNeighborAvailMbType` `WelsFillCacheNonZeroCount` `WelsFillCacheConstrain0/1IntraNxN` `WelsFillCacheInterCabac` `WelsFillDirectCacheCabac`
//!   `WelsFillCacheInter` `PredIntra4x4Mode` `CheckIntra16x16PredMode` `CheckIntraChromaPredMode` `CheckIntraNxNPredMode`.
//!
//! 이 모듈이 부르는 것: `cabac::*`(구문), `cavlc::*`(구문), `inter::{pred_p_skip_mv_from_neighbor, predict_direct_motion}`, `basis`, `tables`. 이 모듈을 부르는 것: `dcore::decode_slice`.
//!
//! 한 MB 를 해독하면 **해독 결과(MB 종류·mv·ref·계수 `self.coef`·QP·CBP·nzc·인트라 모드)를 `self.mbs[mb_xy]`/`PicMb`/`self.coef` 에 남기고 끝난다** — 화소 복원은 이 단계에서 하지 않는다
//! (원본도 슬라이스 전체를 파싱한 뒤 `WelsTargetSliceConstruction` 이 복원). 예외: I_PCM 은 원본이 파싱 중 화소를 바로 쓴다 (그대로).
//!
//! ## 호출 쪽(dcore)이 지켜야 할 것
//! - `decode_mb` 호출 전에 `self.dq.mb_x/mb_y/mb_xy_index` 를 맞추고, **`self.mbs[mb_xy].slice_idc` 를 슬라이스 번호로 써 둘 것** (원본 `pSliceIdc[iNextMbXyIndex] = iSliceIdc`, decode_slice.cpp:1593).
//!   `slice_idc` 가 같아야 이웃 MB 를 "사용 가능"으로 본다.
//! - 슬라이스 시작에 `self.dq.slice.mb_skip_run = -1`, `last_mb_qp = slice_qp` (원본 1581, decoder_core.cpp:2688) 를 설정.
//! - `self.dec_pic`(없으면 `self.dq.dec`) = 복원 중인 그림 번호 (`PicMb` 구간·화소 위치를 찾는 데 씀).
//! - 원본 `bRPLRError` 는 `self.mb.rpl_error` 로 (참조 목록 만들기가 오류였을 때 dcore 가 true 로, 그림 시작 때 false 로).
//!
//! ## 원본과 다른 점 (결과는 같음)
//! - 인트라 모드 캐시 `pIntraPredMode[48]` 는 `MbCache.intra_pred_mode[30]` 가 모자라(원본 색인이 36 까지) MB 구동 함수의 지역 배열 `[i8; 48]` 로 둔다 — 그래서 `fill_cache_intra_nxn`·
//!   `parse_intra*_mode` 의 서명에 `ipm: &mut [i8; 48]` 가 있다 (뼈대 서명에서 바꿈; 이 모듈 안에서만 불림).
//! - `map_nxn_neigh_to_sample` 은 25 가 아니라 원본대로 `5 * 6 = 30` 칸을 돌려준다.
//! - 원본 `pMapNxNNeighToSampleFunc` 등의 함수 포인터 선택(`bConstainedIntraPredFlag`)은 `self.pps.constrained_intra_pred_flag` 로 바로 본다.
//! - CAVLC 비트 위치 `iUsedBits` 는 `BitReader::pos()`.
use super::basis::*;
use super::bits::BitReader;
use super::errors::*;
use super::tables;
use super::types::*;

/// 원본 `I_PCM_MB_SIZE_IN_BYTE` (decode_slice.h:42): 256 + 2 * 64
const I_PCM_MB_SIZE_IN_BYTE: usize = 16 * 16 + 2 * (8 * 8);
const MAX_PRED_MODE_ID_I16X16: i8 = 3;
const MAX_PRED_MODE_ID_CHROMA: i32 = 3;
const MAX_PRED_MODE_ID_I4X4: i8 = 8;

/// mb 전용 상태
#[derive(Clone, Copy, Default)]
pub struct MbState {
    /// 현재 해독 중인 그림의 `pic_mb` 구간 시작 (`decode_mb` 가 매 MB 마다 계산)
    pub base: usize,
    /// 원본 `pCtx->bRPLRError`: 참조 목록 만들기가 실패했는가 (dcore 가 설정)
    pub rpl_error: bool,
    /// 원본 `pCtx->bMbRefConcealed` (MB 마다 `decode_mb` 가 false 로 시작; 이 파일 안에서 계산된 부분만 반영 — 은폐 통계 외에는 영향 없음)
    pub mb_ref_concealed: bool,
}

#[inline]
const fn mb_err(info: i32) -> i32 {
    generate_error_no(ERR_LEVEL_MB_DATA, info)
}

impl Dec<'_> {
    // -----------------------------------------------------------------------------------------------------------------
    // 진입점
    // -----------------------------------------------------------------------------------------------------------------

    /// 한 MB(또는 skip run 중 한 MB) 해독. 원본의 `pDecMbFunc` 분기 (`WelsDecodeSlice` decode_slice.cpp:1515 안): 엔트로피 방식(`self.pps.entropy_coding_mode_flag`)과
    /// 슬라이스 종류(`self.dq.sh.slice_type`) 로 `decode_mb_cabac_{i,p,b}_slice` / `decode_mb_cavlc_{i,p,b}_slice` 를 부른다.
    /// 반환 `eos` = 슬라이스 끝(`uiEosFlag`). `self.dq.mb_x/mb_y/mb_xy_index` 는 호출 쪽(dcore)이 맞춰 둔다.
    pub fn decode_mb(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let xy = self.dq.mb_xy_index;
        let w = self.dq.mb_width;
        let x = self.dq.mb_x;
        let y = self.dq.mb_y;
        // 범위 검증 (원본은 안 하지만 정상 흐름에서는 항상 참 — 비트열이 만드는 값이 아니라 dcore 가 정하는 값)
        if w <= 0 || x < 0 || x >= w || y < 0 || xy < 0 || xy != y * w + x {
            return Err(mb_err(ERR_INFO_INVALID_ACCESS));
        }
        let xy = xy as usize;
        let pic = match self.dec_pic.or(self.dq.dec) {
            Some(p) => p,
            None => return Err(mb_err(ERR_INFO_INVALID_ACCESS)),
        };
        let base = self.pic_mb_base(pic);
        if xy >= self.mbs.len() || base + xy >= self.pic_mb.len() || (xy + 1) * MB_COEFF_LIST_SIZE > self.coef.len() || (usize::from(pic)) >= self.pics.len() {
            return Err(mb_err(ERR_INFO_INVALID_ACCESS));
        }
        self.mb.base = base;
        // 원본 decode_slice.cpp:1594: MB 마다 bMbRefConcealed = false
        self.mb.mb_ref_concealed = false;
        let cabac = self.pps.entropy_coding_mode_flag;
        let r = match (cabac, self.dq.sh.slice_type) {
            (true, P_SLICE) => self.decode_mb_cabac_p_slice(br),
            (true, B_SLICE) => self.decode_mb_cabac_b_slice(br),
            (true, _) => self.decode_mb_cabac_i_slice(br),
            (false, P_SLICE) => self.decode_mb_cavlc_p_slice(br),
            (false, B_SLICE) => self.decode_mb_cavlc_b_slice(br),
            (false, _) => self.decode_mb_cavlc_i_slice(br),
        };
        // 원본 decode_slice.cpp:1596: pMbRefConcealedFlag[mb] = bMbRefConcealed (오류여도 기록)
        self.mbs[xy].mb_ref_concealed_flag = self.mb.mb_ref_concealed;
        r
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 작은 보조 (현재 MB 접근)
    // -----------------------------------------------------------------------------------------------------------------
    #[inline]
    fn cur_xy(&self) -> usize {
        self.dq.mb_xy_index as usize
    }
    #[inline]
    fn cur_mb_type(&self) -> u32 {
        self.pic_mb[self.mb.base + self.cur_xy()].mb_type
    }
    #[inline]
    fn set_cur_mb_type(&mut self, t: u32) {
        let i = self.mb.base + self.cur_xy();
        self.pic_mb[i].mb_type = t;
    }
    /// 원본 `ppRefPic[0] && ppRefPic[0]->bIsComplete` (스레드 수 1 이므로 `bIsPending` 은 늘 false)
    fn ref0_complete(&self, list: usize) -> bool {
        match self.ref_pic.ref_list[list][0] {
            Some(p) => self.pics.get(usize::from(p)).is_some_and(|x| x.is_complete),
            None => false,
        }
    }
    /// 원본 `pChromaQp[mb][i] = g_kuiChromaQpTable[WELS_CLIP3 (qp + iChromaQpIndexOffset[i], 0, 51)]`
    fn set_chroma_qp(&mut self, xy: usize, luma_qp: i32) {
        for i in 0..2 {
            let q = (luma_qp + self.pps.chroma_qp_index_offset[i]).clamp(0, 51);
            self.mbs[xy].chroma_qp[i] = tables::CHROMA_QP_TABLE[q as usize] as i8;
        }
    }
    /// `pLumaQp = iLastMbQp; pChromaQp = …` (계수가 없는 MB 의 QP)
    fn set_qp_from_last(&mut self, xy: usize) {
        let q = self.dq.slice.last_mb_qp;
        self.mbs[xy].luma_qp = q as i8;
        self.set_chroma_qp(xy, i32::from(self.mbs[xy].luma_qp));
    }
    /// `mb_qp_delta` 적용 (원본: `iQpDelta` 범위 검사 → `(iLastMbQp + iQpDelta + 52) % 52` → `iLastMbQp` 갱신 → 색차 QP)
    fn apply_qp_delta(&mut self, xy: usize, delta: i32) -> R<()> {
        if !(-26..=25).contains(&delta) {
            return Err(mb_err(ERR_INFO_INVALID_QP));
        }
        let q = (self.dq.slice.last_mb_qp + delta + 52) % 52;
        self.mbs[xy].luma_qp = q as i8;
        self.dq.slice.last_mb_qp = q;
        self.set_chroma_qp(xy, q);
        Ok(())
    }
    /// `ST32 (&pNzc[0..24], 0)`
    fn zero_nzc(&mut self, xy: usize) {
        self.mbs[xy].nzc = [0; 24];
    }
    /// 계수 영역 0 으로 (`memset (pScaledTCoeff[iMbXy], 0, 384 * 2)`)
    fn zero_coef(&mut self, xy: usize) {
        let a = xy * MB_COEFF_LIST_SIZE;
        if let Some(s) = self.coef.get_mut(a..a + MB_COEFF_LIST_SIZE) {
            s.fill(0);
        }
    }
    /// 캐시 → `pNzc[0..16]` (원본 `ST32 (&pNzc[0], LD32 (&pNonZeroCount[1 + 8 * 1]))` 등 4번)
    fn store_luma_nzc(&mut self, xy: usize, cache: &MbCache) {
        for r in 0..4 {
            for c in 0..4 {
                self.mbs[xy].nzc[r * 4 + c] = cache.nzc[9 + 8 * r + c] as i8;
            }
        }
    }
    /// 캐시 → `pNzc[16..24]` (원본 `ST16 (&pNzc[16], LD16 (&pNonZeroCount[6 + 8 * 1]))` 등 4번)
    fn store_chroma_nzc(&mut self, xy: usize, cache: &MbCache) {
        let m = &mut self.mbs[xy];
        m.nzc[16] = cache.nzc[14] as i8;
        m.nzc[17] = cache.nzc[15] as i8;
        m.nzc[20] = cache.nzc[22] as i8;
        m.nzc[21] = cache.nzc[23] as i8;
        m.nzc[18] = cache.nzc[38] as i8;
        m.nzc[19] = cache.nzc[39] as i8;
        m.nzc[22] = cache.nzc[46] as i8;
        m.nzc[23] = cache.nzc[47] as i8;
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 이웃 캐시 (parse_mb_syn_cavlc.cpp 56~542)
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `GetNeighborAvailMbType` (parse_mb_syn_cavlc.cpp:56)
    pub fn get_neighbor_avail_mb_type(&self) -> NeighAvail {
        let mut n = NeighAvail::default();
        let cur_xy = self.dq.mb_xy_index;
        let cur_x = self.dq.mb_x;
        let cur_y = self.dq.mb_y;
        let w = self.dq.mb_width;
        let base = self.mb.base;
        let slice_of = |i: i32| -> i32 { self.mbs.get(i as usize).map_or(i32::MIN, |m| m.slice_idc) };
        let cbp_of = |i: i32| -> i8 { self.mbs.get(i as usize).map_or(0, |m| m.cbp) };
        let type_of = |i: i32| -> i32 { self.pic_mb.get(base + i as usize).map_or(0, |p| p.mb_type as i32) };
        let cur_slice = slice_of(cur_xy);
        let (mut left_xy, mut top_xy, mut left_top_xy, mut right_top_xy) = (0, 0, 0, 0);
        if cur_x != 0 {
            left_xy = cur_xy - 1;
            n.left_avail = i32::from(slice_of(left_xy) == cur_slice);
            n.left_cbp = if n.left_avail != 0 { cbp_of(left_xy) } else { 0 };
        } else {
            n.left_avail = 0;
            n.left_top_avail = 0;
            n.left_cbp = 0;
        }
        if cur_y != 0 {
            top_xy = cur_xy - w;
            n.top_avail = i32::from(slice_of(top_xy) == cur_slice);
            n.top_cbp = if n.top_avail != 0 { cbp_of(top_xy) } else { 0 };
            if cur_x != 0 {
                left_top_xy = top_xy - 1;
                n.left_top_avail = i32::from(slice_of(left_top_xy) == cur_slice);
            } else {
                n.left_top_avail = 0;
            }
            if cur_x != w - 1 {
                right_top_xy = top_xy + 1;
                n.right_top_avail = i32::from(slice_of(right_top_xy) == cur_slice);
            } else {
                n.right_top_avail = 0;
            }
        } else {
            n.top_avail = 0;
            n.left_top_avail = 0;
            n.right_top_avail = 0;
            n.top_cbp = 0;
        }
        n.left_type = if n.left_avail != 0 { type_of(left_xy) } else { 0 };
        n.top_type = if n.top_avail != 0 { type_of(top_xy) } else { 0 };
        n.left_top_type = if n.left_top_avail != 0 { type_of(left_top_xy) } else { 0 };
        n.right_top_type = if n.right_top_avail != 0 { type_of(right_top_xy) } else { 0 };
        n
    }

    /// 이웃 MB 번호 4개 (사용 가능할 때만 의미; 아니면 0 — 원본 `iTopXy = 0` 초기값과 같음). (왼쪽, 위, 왼쪽위, 오른쪽위)
    fn neigh_xy(&self, neigh: &NeighAvail) -> (usize, usize, usize, usize) {
        let cur = self.cur_xy();
        let w = self.dq.mb_width as usize;
        let top = if neigh.top_avail != 0 { cur.wrapping_sub(w) } else { 0 };
        let left = if neigh.left_avail != 0 { cur.wrapping_sub(1) } else { 0 };
        let lt = if neigh.left_top_avail != 0 { cur.wrapping_sub(1).wrapping_sub(w) } else { 0 };
        let rt = if neigh.right_top_avail != 0 { cur.wrapping_add(1).wrapping_sub(w) } else { 0 };
        (left, top, lt, rt)
    }

    /// 원본 `WelsFillCacheNonZeroCount` (107)
    pub fn fill_cache_non_zero_count(&self, neigh: &NeighAvail, cache: &mut MbCache) {
        let (left_xy, top_xy, _, _) = self.neigh_xy(neigh);
        let c = &mut cache.nzc;
        if neigh.top_avail != 0 {
            let t = &self.mbs[top_xy].nzc;
            for k in 0..4 {
                c[1 + k] = t[12 + k] as u8;
            }
            c[0] = 0;
            c[5] = 0;
            c[29] = 0;
            c[6] = t[20] as u8;
            c[7] = t[21] as u8;
            c[30] = t[22] as u8;
            c[31] = t[23] as u8;
        } else {
            for k in 0..4 {
                c[1 + k] = 0xFF;
            }
            c[0] = 0xFF;
            c[5] = 0xFF;
            c[29] = 0xFF;
            c[6] = 0xFF;
            c[7] = 0xFF;
            c[30] = 0xFF;
            c[31] = 0xFF;
        }
        if neigh.left_avail != 0 {
            let l = &self.mbs[left_xy].nzc;
            c[8] = l[3] as u8;
            c[16] = l[7] as u8;
            c[24] = l[11] as u8;
            c[32] = l[15] as u8;
            c[5 + 8] = l[17] as u8;
            c[5 + 16] = l[21] as u8;
            c[5 + 32] = l[19] as u8;
            c[5 + 40] = l[23] as u8;
        } else {
            for i in [8usize, 16, 24, 32, 13, 21, 37, 45] {
                c[i] = 0xFF;
            }
        }
    }

    /// 원본 `WelsFillCacheConstrain0IntraNxN` (201) / `Constrain1` (155): `self.pps.constrained_intra_pred_flag` 로 고름 (원본 함수 포인터 `pFillInfoCacheIntraNxNFunc`)
    /// `ipm` = 원본 `pIntraPredMode[48]` (이 모듈 지역 배열)
    pub fn fill_cache_intra_nxn(&self, neigh: &NeighAvail, cache: &mut MbCache, ipm: &mut [i8; 48]) {
        let constrain1 = self.pps.constrained_intra_pred_flag;
        let (left_xy, top_xy, _, _) = self.neigh_xy(neigh);
        self.fill_cache_non_zero_count(neigh, cache);
        let top_t = neigh.top_type as u32;
        let left_t = neigh.left_type as u32;
        let is_nxn = |t: u32| t == MB_TYPE_INTRA4X4 || t == MB_TYPE_INTRA8X8;
        // top
        if neigh.top_avail != 0 && is_nxn(top_t) {
            ipm[1..5].copy_from_slice(&self.mbs[top_xy].intra_pred_mode[..4]);
        } else {
            let v: i8 = if constrain1 {
                if top_t == MB_TYPE_INTRA16X16 || top_t == MB_TYPE_INTRA_PCM {
                    2
                } else {
                    -1
                }
            } else if neigh.top_avail != 0 {
                2
            } else {
                -1
            };
            for k in 0..4 {
                ipm[1 + k] = v;
            }
        }
        // left
        if neigh.left_avail != 0 && is_nxn(left_t) {
            let l = &self.mbs[left_xy].intra_pred_mode;
            ipm[8] = l[4];
            ipm[16] = l[5];
            ipm[24] = l[6];
            ipm[32] = l[3];
        } else {
            let v: i8 = if constrain1 {
                if left_t == MB_TYPE_INTRA16X16 || left_t == MB_TYPE_INTRA_PCM {
                    2
                } else {
                    -1
                }
            } else if neigh.left_avail != 0 {
                2
            } else {
                -1
            };
            ipm[8] = v;
            ipm[16] = v;
            ipm[24] = v;
            ipm[32] = v;
        }
    }

    /// `WelsFillCacheInterCabac` (247) 와 `WelsFillCacheInter` (429) 의 공통 본문. `with_mvd` = CABAC 판 (mvd 캐시도 채움)
    fn fill_cache_inter_impl(&self, neigh: &NeighAvail, cache: &mut MbCache, with_mvd: bool) {
        let b = self.mb.base;
        let (left_xy, top_xy, lt_xy, rt_xy) = self.neigh_xy(neigh);
        let list_count = if self.dq.sh.slice_type == B_SLICE { 2 } else { 1 };
        self.fill_cache_non_zero_count(neigh, cache);
        for l in 0..list_count {
            // left
            if neigh.left_avail != 0 && is_inter(neigh.left_type as u32) {
                let pm = &self.pic_mb[b + left_xy];
                let md = &self.mbs[left_xy];
                for (k, blk) in [3usize, 7, 11, 15].into_iter().enumerate() {
                    let ci = 6 * (k + 1);
                    cache.mv[l][ci] = pm.mv[l][blk];
                    cache.ref_idx[l][ci] = pm.ref_idx[l][blk];
                    if with_mvd {
                        cache.mvd[l][ci] = md.mvd[l][blk];
                    }
                }
            } else {
                let r = if neigh.left_avail == 0 { REF_NOT_AVAIL } else { REF_NOT_IN_LIST };
                for ci in [6usize, 12, 18, 24] {
                    cache.mv[l][ci] = [0; 2];
                    if with_mvd {
                        cache.mvd[l][ci] = [0; 2];
                    }
                    cache.ref_idx[l][ci] = r;
                }
            }
            // left-top
            if neigh.left_top_avail != 0 && is_inter(neigh.left_top_type as u32) {
                cache.mv[l][0] = self.pic_mb[b + lt_xy].mv[l][15];
                if with_mvd {
                    cache.mvd[l][0] = self.mbs[lt_xy].mvd[l][15];
                }
                cache.ref_idx[l][0] = self.pic_mb[b + lt_xy].ref_idx[l][15];
            } else {
                cache.mv[l][0] = [0; 2];
                if with_mvd {
                    cache.mvd[l][0] = [0; 2];
                }
                cache.ref_idx[l][0] = if neigh.left_top_avail == 0 { REF_NOT_AVAIL } else { REF_NOT_IN_LIST };
            }
            // top
            if neigh.top_avail != 0 && is_inter(neigh.top_type as u32) {
                let pm = &self.pic_mb[b + top_xy];
                for k in 0..4 {
                    cache.mv[l][1 + k] = pm.mv[l][12 + k];
                    cache.ref_idx[l][1 + k] = pm.ref_idx[l][12 + k];
                    if with_mvd {
                        cache.mvd[l][1 + k] = self.mbs[top_xy].mvd[l][12 + k];
                    }
                }
            } else {
                let r = if neigh.top_avail == 0 { REF_NOT_AVAIL } else { REF_NOT_IN_LIST };
                for k in 0..4 {
                    cache.mv[l][1 + k] = [0; 2];
                    if with_mvd {
                        cache.mvd[l][1 + k] = [0; 2];
                    }
                    cache.ref_idx[l][1 + k] = r;
                }
            }
            // right-top
            if neigh.right_top_avail != 0 && is_inter(neigh.right_top_type as u32) {
                cache.mv[l][5] = self.pic_mb[b + rt_xy].mv[l][12];
                if with_mvd {
                    cache.mvd[l][5] = self.mbs[rt_xy].mvd[l][12];
                }
                cache.ref_idx[l][5] = self.pic_mb[b + rt_xy].ref_idx[l][12];
            } else {
                cache.mv[l][5] = [0; 2];
                // 원본 CABAC 판도 right-top 의 mvd 는 0 으로 안 채움 (mvd 문맥이 안 읽음)
                cache.ref_idx[l][5] = if neigh.right_top_avail == 0 { REF_NOT_AVAIL } else { REF_NOT_IN_LIST };
            }
            // right-top 4x4 block unavailable
            for ci in [9usize, 21, 11, 17, 23] {
                cache.mv[l][ci] = [0; 2];
                if with_mvd {
                    cache.mvd[l][ci] = [0; 2];
                }
                cache.ref_idx[l][ci] = REF_NOT_AVAIL;
            }
        }
    }

    /// 원본 `WelsFillCacheInterCabac` (247) (mvd 캐시 포함) / `WelsFillCacheInter` (429)
    pub fn fill_cache_inter_cabac(&self, neigh: &NeighAvail, cache: &mut MbCache) {
        self.fill_cache_inter_impl(neigh, cache, true);
    }
    pub fn fill_cache_inter(&self, neigh: &NeighAvail, cache: &mut MbCache) {
        self.fill_cache_inter_impl(neigh, cache, false);
    }

    /// 원본 `WelsFillDirectCacheCabac` (388)
    pub fn fill_direct_cache_cabac(&self, neigh: &NeighAvail, cache: &mut MbCache) {
        let (left_xy, top_xy, lt_xy, rt_xy) = self.neigh_xy(neigh);
        cache.direct = [0; 30];
        if neigh.left_avail != 0 && is_inter(neigh.left_type as u32) {
            let d = &self.mbs[left_xy].direct;
            cache.direct[6] = d[3];
            cache.direct[12] = d[7];
            cache.direct[18] = d[11];
            cache.direct[24] = d[15];
        }
        if neigh.left_top_avail != 0 && is_inter(neigh.left_top_type as u32) {
            cache.direct[0] = self.mbs[lt_xy].direct[15];
        }
        if neigh.top_avail != 0 && is_inter(neigh.top_type as u32) {
            for k in 0..4 {
                cache.direct[1 + k] = self.mbs[top_xy].direct[12 + k];
            }
        }
        if neigh.right_top_avail != 0 && is_inter(neigh.right_top_type as u32) {
            cache.direct[5] = self.mbs[rt_xy].direct[12];
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 인트라 모드 구문 (decode_slice.cpp:382~644)
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `WelsMapNxNNeighToSampleNormal` (382) / `Constrain1` (403): 5x6 칸 `iSampleAvail` (0 으로 시작해 1 로 표시)
    pub fn map_nxn_neigh_to_sample(&self, neigh: &NeighAvail) -> [i32; 30] {
        let c1 = self.pps.constrained_intra_pred_flag;
        let ok = |avail: i32, t: i32| avail != 0 && (!c1 || is_intra(t as u32));
        let mut s = [0i32; 30];
        if ok(neigh.left_avail, neigh.left_type) {
            s[6] = 1;
            s[12] = 1;
            s[18] = 1;
            s[24] = 1;
        }
        if ok(neigh.left_top_avail, neigh.left_top_type) {
            s[0] = 1;
        }
        if ok(neigh.top_avail, neigh.top_type) {
            s[1] = 1;
            s[2] = 1;
            s[3] = 1;
            s[4] = 1;
        }
        if ok(neigh.right_top_avail, neigh.right_top_type) {
            s[5] = 1;
        }
        s
    }

    /// 원본 `WelsMap16x16NeighToSampleNormal` (423) / `Constrain1` (435): bit2 = 왼쪽, bit1 = 왼쪽위, bit0 = 위
    pub fn map_16x16_neigh_to_sample(&self, neigh: &NeighAvail) -> [u8; 4] {
        let c1 = self.pps.constrained_intra_pred_flag;
        let ok = |avail: i32, t: i32| avail != 0 && (!c1 || is_intra(t as u32));
        let mut v = 0u8;
        if ok(neigh.left_avail, neigh.left_type) {
            v = 1 << 2;
        }
        if ok(neigh.left_top_avail, neigh.left_top_type) {
            v |= 1 << 1;
        }
        if ok(neigh.top_avail, neigh.top_type) {
            v |= 1;
        }
        [v, 0, 0, 0]
    }

    /// 색차 예측 모드 읽기 + 검사 (원본 `ParseIntra4x4Mode` 501~521 와 8x8·16x16 의 같은 꼬리)
    fn parse_intra_chroma_mode_tail(&mut self, br: &mut BitReader<'_>, neigh_avail: u8) -> R<()> {
        let xy = self.cur_xy();
        let code: i32 = if self.pps.entropy_coding_mode_flag {
            let c = self.parse_intra_pred_mode_chroma_cabac(br, neigh_avail)?;
            if c > MAX_PRED_MODE_ID_CHROMA {
                return Err(mb_err(ERR_INFO_INVALID_I_CHROMA_PRED_MODE));
            }
            c
        } else {
            let c = br.get_ue()?; // intra_chroma_pred_mode
            if c > MAX_PRED_MODE_ID_CHROMA as u32 {
                return Err(mb_err(ERR_INFO_INVALID_I_CHROMA_PRED_MODE));
            }
            c as i32
        };
        let mut m = code as i8;
        self.mbs[xy].chroma_pred_mode = m;
        if m == -1 || check_intra_chroma_pred_mode(neigh_avail, &mut m) != 0 {
            return Err(mb_err(ERR_INFO_INVALID_I_CHROMA_PRED_MODE));
        }
        self.mbs[xy].chroma_pred_mode = m;
        Ok(())
    }

    /// `ST32 (&pIntraPredMode[mb][0], LD32 (&ipm[1 + 8 * 4]))` + [4],[5],[6]
    fn store_intra_pred_mode(&mut self, xy: usize, ipm: &[i8; 48]) {
        let m = &mut self.mbs[xy].intra_pred_mode;
        for k in 0..4 {
            m[k] = ipm[1 + 8 * 4 + k];
        }
        m[4] = ipm[4 + 8];
        m[5] = ipm[4 + 8 * 2];
        m[6] = ipm[4 + 8 * 3];
    }

    /// 원본 `ParseIntra4x4Mode` (decode_slice.cpp:447): 각 4x4 블록의 인트라 예측 모드를 읽어 `self.mbs[mb_xy].intra4x4_final_mode` 에 (엔트로피 방식에 따라 `cabac::`/`BitReader` 로 읽음)
    pub fn parse_intra4x4_mode(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, ipm: &mut [i8; 48]) -> R<()> {
        let xy = self.cur_xy();
        let mut avail = self.map_nxn_neigh_to_sample(neigh);
        let neigh_avail = ((avail[6] << 2) | (avail[0] << 1) | avail[1]) as u8;
        let cabac = self.pps.entropy_coding_mode_flag;
        for i in 0..16usize {
            let prev: i32 = if cabac { self.parse_intra_pred_mode_luma_cabac(br)? } else { br.get_one_bit()? as i32 };
            let pred = pred_intra4x4_mode(ipm, i as i32);
            let best: i32 = if cabac {
                if prev == -1 {
                    pred
                } else {
                    prev + i32::from(prev >= pred)
                }
            } else if prev != 0 {
                pred
            } else {
                let code = br.get_bits(3)? as i32;
                code + i32::from(code >= pred)
            };
            let mut best8 = best as i8;
            let fin = check_intra_nxn_pred_mode(&avail, &mut best8, i as i32, false);
            if fin == mb_err(ERR_INVALID_INTRA4X4_MODE) {
                return Err(mb_err(ERR_INFO_INVALID_I4X4_PRED_MODE));
            }
            self.mbs[xy].intra4x4_final_mode[tables::SCAN4[i] as usize] = fin as i8;
            ipm[tables::SCAN8[i] as usize] = best8;
            avail[tables::CACHE30_SCAN_IDX[i] as usize] = 1;
        }
        self.store_intra_pred_mode(xy, ipm);
        if self.sps.chroma_format_idc == 0 {
            return Ok(()); // no need parse chroma
        }
        self.parse_intra_chroma_mode_tail(br, neigh_avail)
    }

    /// 원본 `ParseIntra8x8Mode` (525)
    pub fn parse_intra8x8_mode(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, ipm: &mut [i8; 48]) -> R<()> {
        let xy = self.cur_xy();
        let mut avail = self.map_nxn_neigh_to_sample(neigh);
        // Top-Right : Left : Top-Left : Top
        let neigh_avail = ((avail[5] << 3) | (avail[6] << 2) | (avail[0] << 1) | avail[1]) as u8;
        self.mbs[xy].intra_nxn_avail_flag = neigh_avail;
        let cabac = self.pps.entropy_coding_mode_flag;
        for i in 0..4usize {
            let prev: i32 = if cabac { self.parse_intra_pred_mode_luma_cabac(br)? } else { br.get_one_bit()? as i32 };
            let pred = pred_intra4x4_mode(ipm, (i << 2) as i32);
            let best: i32 = if cabac {
                if prev == -1 {
                    pred
                } else {
                    prev + i32::from(prev >= pred)
                }
            } else if prev != 0 {
                pred
            } else {
                let code = br.get_bits(3)? as i32;
                code + i32::from(code >= pred)
            };
            let mut best8 = best as i8;
            let fin = check_intra_nxn_pred_mode(&avail, &mut best8, (i << 2) as i32, true);
            if fin == mb_err(ERR_INVALID_INTRA4X4_MODE) {
                return Err(mb_err(ERR_INFO_INVALID_I4X4_PRED_MODE));
            }
            for j in 0..4usize {
                self.mbs[xy].intra4x4_final_mode[tables::SCAN4[(i << 2) + j] as usize] = fin as i8;
                ipm[tables::SCAN8[(i << 2) + j] as usize] = best8;
                avail[tables::CACHE30_SCAN_IDX[(i << 2) + j] as usize] = 1;
            }
        }
        self.store_intra_pred_mode(xy, ipm);
        if self.sps.chroma_format_idc == 0 {
            return Ok(());
        }
        self.parse_intra_chroma_mode_tail(br, neigh_avail)
    }

    /// 원본 `ParseIntra16x16Mode` (610)
    pub fn parse_intra16x16_mode(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<()> {
        let xy = self.cur_xy();
        let neigh_avail = self.map_16x16_neigh_to_sample(neigh)[0];
        let mut m = self.mbs[xy].intra_pred_mode[7];
        let rc = check_intra16x16_pred_mode(neigh_avail, &mut m);
        self.mbs[xy].intra_pred_mode[7] = m;
        if rc != 0 {
            // invalid iPredMode, must stop decoding
            return Err(mb_err(ERR_INFO_INVALID_I16X16_PRED_MODE));
        }
        if self.sps.chroma_format_idc == 0 {
            return Ok(());
        }
        self.parse_intra_chroma_mode_tail(br, neigh_avail)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 잔차 (CABAC·CAVLC 공통 틀)
    // -----------------------------------------------------------------------------------------------------------------

    /// 4x4 잔차 블록 하나 (CABAC: `ParseResidualBlockCabac`, CAVLC: `WelsResidualBlockCavlc`)
    #[allow(clippy::too_many_arguments)]
    fn res4(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, cache: &mut MbCache, cabac: bool, index: i32, max_num: i32, scan: &[u8], prop: i32, off: usize, qp: u8) -> R<()> {
        if cabac {
            self.parse_residual_block_cabac(br, neigh, cache, index, max_num, scan, prop, off, qp)
        } else {
            self.residual_block_cavlc(br, cache, index, max_num, scan, prop, off, qp)
        }
    }

    /// 휘도·색차 잔차 전체 (원본의 `cbp != 0 || I16x16` 블록 안, QP 확정 뒤 부분). nzc 를 `mbs[xy].nzc` 에 저장.
    /// 원본 CABAC `…BaseMode0` 744~836 / CAVLC `WelsActualDecodeMbCavlc*` 1967~2066 (세 슬라이스 종류가 같은 로직)
    #[allow(clippy::too_many_arguments)]
    fn parse_residual_all(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, cache: &mut MbCache, cabac: bool, xy: usize, cbp_luma: u32, cbp_chroma: u32) -> R<()> {
        let typ = self.cur_mb_type();
        let intra = is_intra(typ);
        let base = xy * MB_COEFF_LIST_SIZE;
        let lq = self.mbs[xy].luma_qp as u8;
        let cq = [self.mbs[xy].chroma_qp[0] as u8, self.mbs[xy].chroma_qp[1] as u8];
        let ac_scan = &ZIGZAG_SCAN[1..]; // g_kuiZigzagScan + WELS_MAX (iScanIdxStart, 1)
        if typ == MB_TYPE_INTRA16X16 {
            // step1: Luma DC
            self.res4(br, neigh, cache, cabac, 0, 16, &tables::LUMA_DC_ZIGZAG_SCAN, I16_LUMA_DC, base, lq)?;
            // step2: Luma AC
            if cbp_luma != 0 {
                for i in 0..16usize {
                    self.res4(br, neigh, cache, cabac, i as i32, 15, ac_scan, I16_LUMA_AC, base + (i << 4), lq)?;
                }
                self.store_luma_nzc(xy, cache);
            } else {
                for r in 0..4 {
                    for c in 0..4 {
                        self.mbs[xy].nzc[r * 4 + c] = 0;
                    }
                }
            }
        } else if self.mbs[xy].transform_size_8x8_flag {
            let prop = if intra { LUMA_DC_AC_INTRA_8 } else { LUMA_DC_AC_INTER_8 };
            for id8 in 0..4usize {
                if cbp_luma & (1 << id8) != 0 {
                    if cabac {
                        self.parse_residual_block_cabac8x8(br, neigh, cache, (id8 << 2) as i32, 16, &ZIGZAG_SCAN8X8, prop, base + (id8 << 6), lq)?;
                    } else {
                        for id4 in 0..4usize {
                            self.residual_block_cavlc8x8(br, cache, ((id8 << 2) + id4) as i32, 16, &ZIGZAG_SCAN8X8, prop, base + (id8 << 6), id4 as i32, lq)?;
                        }
                    }
                } else {
                    zero_nzc_cache8(cache, id8);
                }
            }
            self.store_luma_nzc(xy, cache);
        } else {
            let prop = if intra { LUMA_DC_AC_INTRA } else { LUMA_DC_AC_INTER };
            for id8 in 0..4usize {
                if cbp_luma & (1 << id8) != 0 {
                    for idx in (id8 << 2)..(id8 << 2) + 4 {
                        // Luma (DC and AC decoding together)
                        self.res4(br, neigh, cache, cabac, idx as i32, 16, &ZIGZAG_SCAN, prop, base + (idx << 4), lq)?;
                    }
                } else {
                    zero_nzc_cache8(cache, id8);
                }
            }
            self.store_luma_nzc(xy, cache);
        }
        // chroma step1: DC
        if cbp_chroma == 1 || cbp_chroma == 2 {
            for (i, &q) in cq.iter().enumerate() {
                let prop = match (intra, i) {
                    (true, 0) => CHROMA_DC_U,
                    (true, _) => CHROMA_DC_V,
                    (false, 0) => CHROMA_DC_U_INTER,
                    (false, _) => CHROMA_DC_V_INTER,
                };
                self.res4(br, neigh, cache, cabac, (16 + (i << 2)) as i32, 4, &tables::CHROMA_DC_SCAN, prop, base + 256 + (i << 6), q)?;
            }
        }
        // step2: AC
        if cbp_chroma == 2 {
            for (i, &q) in cq.iter().enumerate() {
                let prop = match (intra, i) {
                    (true, 0) => CHROMA_AC_U,
                    (true, _) => CHROMA_AC_V,
                    (false, 0) => CHROMA_AC_U_INTER,
                    (false, _) => CHROMA_AC_V_INTER,
                };
                for index in (16 + (i << 2))..(16 + (i << 2)) + 4 {
                    self.res4(br, neigh, cache, cabac, index as i32, 15, ac_scan, prop, base + (index << 4), q)?;
                }
            }
            self.store_chroma_nzc(xy, cache);
        }
        Ok(())
    }

    /// `uiMbType` 가 I 슬라이스 종류 번호일 때의 공통 검사 (원본 `> 25`, 흑백에서 색차 있는 I16x16 종류 거절)
    fn check_intra_mb_type(&self, it: u32) -> R<()> {
        if it > 25 {
            return Err(mb_err(ERR_INFO_INVALID_MB_TYPE));
        }
        if self.sps.chroma_format_idc == 0 && ((5..=12).contains(&it) || (17..=24).contains(&it)) {
            return Err(mb_err(ERR_INFO_INVALID_MB_TYPE));
        }
        Ok(())
    }

    /// I16x16 종류 설정 공통 (원본: 종류·변환 크기·모드[7]·CBP 표). 돌려주는 값 = (CBP 휘도, CBP 색차)
    fn setup_intra16x16(&mut self, xy: usize, it: u32) -> (u32, u32) {
        self.set_cur_mb_type(MB_TYPE_INTRA16X16);
        self.mbs[xy].transform_size_8x8_flag = false;
        self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
        self.mbs[xy].intra_pred_mode[7] = ((it - 1) & 3) as i8;
        let cbp = I16_CBP_TABLE[((it - 1) >> 2) as usize];
        self.mbs[xy].cbp = cbp as i8;
        let chroma = if self.sps.chroma_format_idc != 0 { u32::from(cbp >> 4) } else { 0 };
        (u32::from(cbp) & 15, chroma)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // CABAC (decode_slice.cpp:646~1483)
    // -----------------------------------------------------------------------------------------------------------------

    /// CABAC 슬라이스의 skip 이 아닌 MB 의 본체 = 원본 `WelsDecodeMbCabacISliceBaseMode0` / `…PSliceBaseMode0` / `…BSliceBaseMode0`.
    /// `kind` = `I_SLICE`/`P_SLICE`/`B_SLICE`. 반환 = `uiEosFlag != 0`.
    fn decode_mb_cabac_base(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, kind: u8) -> R<bool> {
        let xy = self.cur_xy();
        let chroma_fmt = self.sps.chroma_format_idc;
        let mut cache = MbCache::new();
        let mut ipm = [0i8; 48];
        self.mbs[xy].inter_prediction_done_flag = 0;
        if kind == I_SLICE {
            self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
            self.mbs[xy].transform_size_8x8_flag = false;
            self.mbs[xy].residual_pred_flag = 0;
        }
        let t = match kind {
            P_SLICE => self.parse_mb_type_p_slice_cabac(br, neigh)?,
            B_SLICE => self.parse_mb_type_b_slice_cabac(br, neigh)?,
            _ => self.parse_mb_type_i_slice_cabac(br, neigh)?,
        };
        let mut inter = false;
        let mut it: u32 = 0;
        match kind {
            P_SLICE => {
                if t < 4 {
                    inter = true;
                } else {
                    it = t.wrapping_sub(5);
                }
            }
            B_SLICE => {
                if t < 23 {
                    inter = true;
                } else {
                    it = t.wrapping_sub(23);
                }
            }
            _ => it = t,
        }
        let mut cbp_luma = 0u32;
        let mut cbp_chroma = 0u32;
        if inter {
            // Inter mode
            if kind == P_SLICE {
                self.set_cur_mb_type(INTER_P_MB_TYPE_INFO[t as usize].typ);
                self.fill_cache_inter_cabac(neigh, &mut cache);
                self.parse_inter_p_motion_info_cabac(br, neigh, &mut cache)?;
            } else {
                self.set_cur_mb_type(INTER_B_MB_TYPE_INFO[t as usize].typ);
                self.fill_cache_inter_cabac(neigh, &mut cache);
                self.fill_direct_cache_cabac(neigh, &mut cache);
                self.parse_inter_b_motion_info_cabac(br, neigh, &mut cache)?;
            }
            self.mbs[xy].inter_prediction_done_flag = 0;
        } else {
            self.check_intra_mb_type(it)?;
            if it == 25 {
                // I_PCM
                self.parse_ipcm_info_cabac(br)?;
                self.dq.slice.last_delta_qp = 0;
                let eos = self.parse_end_of_slice_cabac(br)?;
                if eos != 0 {
                    self.cabac.engine.restore_to_bs(br);
                }
                return Ok(eos != 0);
            } else if it == 0 {
                // Intra4x4 / 8x8
                self.set_cur_mb_type(MB_TYPE_INTRA4X4);
                if self.pps.transform_8x8_mode_flag {
                    let f = self.parse_transform_size_8x8_flag_cabac(br, neigh)?;
                    self.mbs[xy].transform_size_8x8_flag = f;
                }
                if self.mbs[xy].transform_size_8x8_flag {
                    self.set_cur_mb_type(MB_TYPE_INTRA8X8);
                    self.fill_cache_intra_nxn(neigh, &mut cache, &mut ipm);
                    self.parse_intra8x8_mode(br, neigh, &mut ipm)?;
                } else {
                    self.fill_cache_intra_nxn(neigh, &mut cache, &mut ipm);
                    self.parse_intra4x4_mode(br, neigh, &mut ipm)?;
                }
            } else {
                // Intra16x16
                let (l, c) = self.setup_intra16x16(xy, it);
                cbp_luma = l;
                cbp_chroma = c;
                self.fill_cache_non_zero_count(neigh, &mut cache);
                self.parse_intra16x16_mode(br, neigh)?;
            }
        }
        self.zero_nzc(xy);
        self.mbs[xy].cbf_dc = 0; // I 슬라이스 원본은 여기서, P/B 는 MB 시작에서 0 (같은 값)

        let typ = self.cur_mb_type();
        if typ != MB_TYPE_INTRA16X16 {
            let cbp = self.parse_cbp_info_cabac(br, neigh)?;
            self.mbs[xy].cbp = cbp as i8;
            if cbp == 0 {
                self.dq.slice.last_delta_qp = 0;
            }
            cbp_chroma = if chroma_fmt != 0 { (self.mbs[xy].cbp as u32) >> 4 } else { 0 };
            cbp_luma = cbp & 15;
        }

        if self.mbs[xy].cbp != 0 || typ == MB_TYPE_INTRA16X16 {
            if typ != MB_TYPE_INTRA16X16 && kind != I_SLICE {
                let cbp_i = i32::from(self.mbs[xy].cbp);
                let part_ok = if kind == P_SLICE {
                    (MB_TYPE_16X16..=MB_TYPE_8X16).contains(&typ) || self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag
                } else {
                    (typ & MB_TYPE_16X16 != 0) || is_direct(typ) || (typ & MB_TYPE_16X8 != 0) || (typ & MB_TYPE_8X16 != 0) || self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag
                };
                let need = part_ok && typ != MB_TYPE_INTRA8X8 && typ != MB_TYPE_INTRA4X4 && (cbp_i & 0x0F) > 0 && self.pps.transform_8x8_mode_flag;
                if need {
                    let f = self.parse_transform_size_8x8_flag_cabac(br, neigh)?; // transform_size_8x8_flag
                    self.mbs[xy].transform_size_8x8_flag = f;
                }
            }
            self.zero_coef(xy);
            let dq = self.parse_delta_qp_cabac(br)?;
            self.apply_qp_delta(xy, dq)?;
            self.parse_residual_all(br, neigh, &mut cache, true, xy, cbp_luma, cbp_chroma)?;
        } else {
            self.set_qp_from_last(xy);
        }

        let eos = self.parse_end_of_slice_cabac(br)?;
        if eos != 0 {
            self.cabac.engine.restore_to_bs(br);
        }
        Ok(eos != 0)
    }

    /// 원본 `WelsDecodeMbCabacISlice` (853) = `WelsDecodeMbCabacISliceBaseMode0` (646)
    pub fn decode_mb_cabac_i_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let neigh = self.get_neighbor_avail_mb_type();
        self.decode_mb_cabac_base(br, &neigh, I_SLICE)
    }

    /// 원본 `WelsDecodeMbCabacPSlice` (1337)
    pub fn decode_mb_cabac_p_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let xy = self.cur_xy();
        self.mbs[xy].cbp = 0;
        self.mbs[xy].cbf_dc = 0;
        self.mbs[xy].chroma_pred_mode = C_PRED_DC;
        self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
        self.mbs[xy].transform_size_8x8_flag = false;
        let neigh = self.get_neighbor_avail_mb_type();
        let skip = self.parse_skip_flag_cabac(br, &neigh)?;
        if skip != 0 {
            self.set_cur_mb_type(MB_TYPE_SKIP);
            self.zero_nzc(xy);
            self.mbs[xy].inter_prediction_done_flag = 0;
            let b = self.mb.base;
            self.pic_mb[b + xy].ref_idx[0] = [0; MB_BLOCK4X4_NUM];
            self.mb.mb_ref_concealed = self.mb.rpl_error || self.mb.mb_ref_concealed || !self.ref0_complete(LIST_0);
            // predict mv
            let mv = self.pred_p_skip_mv_from_neighbor();
            for i in 0..MB_BLOCK4X4_NUM {
                self.pic_mb[b + xy].mv[0][i] = mv;
                self.mbs[xy].mvd[0][i] = [0; 2];
            }
            // reset rS
            self.set_qp_from_last(xy);
            // for neighboring CABAC usage
            self.dq.slice.last_delta_qp = 0;
            let eos = self.parse_end_of_slice_cabac(br)?;
            return Ok(eos != 0);
        }
        self.decode_mb_cabac_base(br, &neigh, P_SLICE)
    }

    /// 원본 `WelsDecodeMbCabacBSlice` (1402)
    pub fn decode_mb_cabac_b_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let xy = self.cur_xy();
        self.mbs[xy].cbp = 0;
        self.mbs[xy].cbf_dc = 0;
        self.mbs[xy].chroma_pred_mode = C_PRED_DC;
        self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
        self.mbs[xy].transform_size_8x8_flag = false;
        let neigh = self.get_neighbor_avail_mb_type();
        let skip = self.parse_skip_flag_cabac(br, &neigh)?;
        self.mbs[xy].direct = [0; MB_BLOCK4X4_NUM];
        if skip != 0 {
            self.set_cur_mb_type(MB_TYPE_SKIP | MB_TYPE_DIRECT);
            self.zero_nzc(xy);
            self.mbs[xy].inter_prediction_done_flag = 0;
            let b = self.mb.base;
            self.pic_mb[b + xy].ref_idx[LIST_0] = [0; MB_BLOCK4X4_NUM];
            self.pic_mb[b + xy].ref_idx[LIST_1] = [0; MB_BLOCK4X4_NUM];
            self.mb.mb_ref_concealed = self.mb.rpl_error || self.mb.mb_ref_concealed || !self.ref0_complete(LIST_0) || !self.ref0_complete(LIST_1);
            if self.mb.mb_ref_concealed {
                // Ref Picture for B-Slice is lost, B-Slice decoding cannot be continued!
                return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST));
            }
            // 직접 모드 mv·ref 예측 (원본 PredMvBDirectSpatial / PredBDirectTemporal; 어느 쪽인지는 inter 모듈이 슬라이스 머리로 고름)
            let mut cache = MbCache::new();
            self.predict_direct_motion(&mut cache, false)?;
            // reset rS
            self.set_qp_from_last(xy);
            // for neighboring CABAC usage
            self.dq.slice.last_delta_qp = 0;
            let eos = self.parse_end_of_slice_cabac(br)?;
            return Ok(eos != 0);
        }
        self.decode_mb_cabac_base(br, &neigh, B_SLICE)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // CAVLC (decode_slice.cpp:1784~3009)
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 CAVLC I_PCM 부분 (decode_slice.cpp:1822~1882, P·B 도 같음): 비트열의 바이트 정렬된 자리에서 384 바이트를 현재 그림에 복사
    fn cavlc_pcm(&mut self, br: &mut BitReader<'_>) -> R<()> {
        let xy = self.cur_xy();
        let mb_x = self.dq.mb_x as usize;
        let mb_y = self.dq.mb_y as usize;
        let pic = match self.dec_pic.or(self.dq.dec) {
            Some(p) => usize::from(p),
            None => return Err(mb_err(ERR_INFO_INVALID_ACCESS)),
        };
        let pg = *self.pics.get(pic).ok_or(mb_err(ERR_INFO_INVALID_ACCESS))?;
        let stride_l = pg.linesize[0] as usize;
        let stride_c = pg.linesize[1] as usize;
        self.set_cur_mb_type(MB_TYPE_INTRA_PCM);
        // step 1: locating bit-stream pointer [must align into integer byte] — 원본 `iIndex = ((-iLeftBits) >> 3) + 2` 이 가리키는 자리 = ceil(pos / 8)
        let start = br.pos().div_ceil(8);
        let end_buf = br.bits().div_ceil(8);
        // bounds check: I_PCM copies I_PCM_MB_SIZE_IN_BYTE (256 luma + 128 chroma) bytes directly from the bitstream buffer
        if (end_buf as i64) - (start as i64) < I_PCM_MB_SIZE_IN_BYTE as i64 {
            return Err(mb_err(ERR_INFO_BS_INCOMPLETE));
        }
        let src = br.buf().get(start..start + I_PCM_MB_SIZE_IN_BYTE).ok_or(mb_err(ERR_INFO_BS_INCOMPLETE))?;
        // step 2: copy pixel from bit-stream into fdec [reconstruction]
        let off_l = pg.data_off[0] + ((mb_x + mb_y * stride_l) << 4);
        let off_c = (mb_x + mb_y * stride_c) << 3;
        let off_u = pg.data_off[1] + off_c;
        let off_v = pg.data_off[2] + off_c;
        let mut s = 0usize;
        for i in 0..16usize {
            let d = off_l + i * stride_l;
            self.pix.get_mut(d..d + 16).ok_or(mb_err(ERR_INFO_INVALID_ACCESS))?.copy_from_slice(&src[s..s + 16]);
            s += 16;
        }
        for i in 0..8usize {
            let d = off_u + i * stride_c;
            self.pix.get_mut(d..d + 8).ok_or(mb_err(ERR_INFO_INVALID_ACCESS))?.copy_from_slice(&src[s..s + 8]);
            s += 8;
        }
        for i in 0..8usize {
            let d = off_v + i * stride_c;
            self.pix.get_mut(d..d + 8).ok_or(mb_err(ERR_INFO_INVALID_ACCESS))?.copy_from_slice(&src[s..s + 8]);
            s += 8;
        }
        let after = start + I_PCM_MB_SIZE_IN_BYTE;
        // step 3: update QP and pNonZeroCount (Rec. 9.2.1 for PCM, nzc=16)
        self.mbs[xy].luma_qp = 0;
        self.mbs[xy].chroma_qp = [0; 2];
        self.mbs[xy].nzc = [16; 24];
        // `InitReadBits (pBs, 0)`: 남은 바이트가 없으면 ERR_INFO_INVALID_ACCESS
        if (end_buf as i64) - (after as i64) <= 0 {
            return Err(ERR_INFO_INVALID_ACCESS);
        }
        br.set_pos(after * 8);
        Ok(())
    }

    /// 원본 `WelsActualDecodeMbCavlcISlice` / `…PSlice` (2114) / `…BSlice` (2668): skip 이 아닌 MB 한 개의 구문 (세 가지가 intra·잔차 부분은 같은 로직)
    fn cavlc_actual(&mut self, br: &mut BitReader<'_>, kind: u8) -> R<()> {
        let xy = self.cur_xy();
        let chroma_fmt = self.sps.chroma_format_idc;
        let neigh = self.get_neighbor_avail_mb_type();
        let mut cache = MbCache::new();
        let mut ipm = [0i8; 48];
        self.mbs[xy].inter_prediction_done_flag = 0;
        if kind == I_SLICE {
            self.mbs[xy].residual_pred_flag = 0;
            self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
            self.mbs[xy].transform_size_8x8_flag = false;
        }
        let t = br.get_ue()?; // uiMbType
        let mut inter = false;
        let mut it: u32 = 0;
        match kind {
            P_SLICE => {
                if t < 5 {
                    inter = true;
                } else {
                    it = t - 5;
                }
            }
            B_SLICE => {
                if t < 23 {
                    inter = true;
                } else {
                    it = t - 23;
                }
            }
            _ => it = t,
        }
        let mut cbp_luma = 0u32;
        let mut cbp_chroma = 0u32;
        if inter {
            if kind == P_SLICE {
                self.set_cur_mb_type(INTER_P_MB_TYPE_INFO[t as usize].typ);
                self.fill_cache_inter(&neigh, &mut cache);
                self.parse_inter_info(br, &mut cache)?;
            } else {
                self.set_cur_mb_type(INTER_B_MB_TYPE_INFO[t as usize].typ);
                self.fill_cache_inter(&neigh, &mut cache);
                self.parse_inter_b_info(br, &mut cache)?;
            }
            // residual_prediction_flag 는 SVC 전용 — AVC 는 늘 기본값 0
            self.mbs[xy].residual_pred_flag = 0;
            self.mbs[xy].inter_prediction_done_flag = 0;
        } else {
            self.check_intra_mb_type(it)?;
            if it == 25 {
                return self.cavlc_pcm(br);
            } else if it == 0 {
                self.set_cur_mb_type(MB_TYPE_INTRA4X4);
                if self.pps.transform_8x8_mode_flag {
                    let f = br.get_one_bit()?; // transform_size_8x8_flag
                    self.mbs[xy].transform_size_8x8_flag = f != 0;
                    if f != 0 {
                        self.set_cur_mb_type(MB_TYPE_INTRA8X8);
                    }
                }
                if !self.mbs[xy].transform_size_8x8_flag {
                    self.fill_cache_intra_nxn(&neigh, &mut cache, &mut ipm);
                    self.parse_intra4x4_mode(br, &neigh, &mut ipm)?;
                } else {
                    self.fill_cache_intra_nxn(&neigh, &mut cache, &mut ipm);
                    self.parse_intra8x8_mode(br, &neigh, &mut ipm)?;
                }
            } else {
                let (l, c) = self.setup_intra16x16(xy, it);
                cbp_luma = l;
                cbp_chroma = c;
                self.fill_cache_non_zero_count(&neigh, &mut cache);
                self.parse_intra16x16_mode(br, &neigh)?;
            }
        }

        let typ = self.cur_mb_type();
        if typ != MB_TYPE_INTRA16X16 {
            let cbp_code = br.get_ue()?; // coded_block_pattern
            if chroma_fmt != 0 && cbp_code > 47 {
                return Err(mb_err(ERR_INFO_INVALID_CBP));
            }
            if chroma_fmt == 0 && cbp_code > 15 {
                return Err(mb_err(ERR_INFO_INVALID_CBP));
            }
            let c = cbp_code as usize;
            let cbp: u8 = if typ == MB_TYPE_INTRA4X4 || typ == MB_TYPE_INTRA8X8 {
                if chroma_fmt != 0 {
                    tables::INTRA4X4_CBP_TABLE[c]
                } else {
                    tables::INTRA4X4_CBP_TABLE400[c]
                }
            } else if chroma_fmt != 0 {
                tables::INTER_CBP_TABLE[c]
            } else {
                tables::INTER_CBP_TABLE400[c]
            };
            self.mbs[xy].cbp = cbp as i8;
            cbp_chroma = u32::from(cbp >> 4);
            cbp_luma = u32::from(cbp & 15);
            if kind != I_SLICE {
                let part_ok = (MB_TYPE_16X16..=MB_TYPE_8X16).contains(&typ) || self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag;
                let need = part_ok && typ != MB_TYPE_INTRA8X8 && typ != MB_TYPE_INTRA4X4 && cbp_luma > 0 && self.pps.transform_8x8_mode_flag;
                if need {
                    let f = br.get_one_bit()?; // transform_size_8x8_flag
                    self.mbs[xy].transform_size_8x8_flag = f != 0;
                }
            }
        }

        self.zero_nzc(xy);
        if self.mbs[xy].cbp == 0 && typ != MB_TYPE_INTRA16X16 && typ != MB_TYPE_INTRA_BL {
            self.set_qp_from_last(xy);
        }

        if self.mbs[xy].cbp != 0 || typ == MB_TYPE_INTRA16X16 {
            self.zero_coef(xy);
            let dq = br.get_se()?; // mb_qp_delta
            self.apply_qp_delta(xy, dq)?;
            super::cavlc::bs_start_cavlc(br);
            self.parse_residual_all(br, &neigh, &mut cache, false, xy, cbp_luma, cbp_chroma)?;
            super::cavlc::bs_end_cavlc(br);
        }
        Ok(())
    }

    /// 슬라이스 끝 판정 + 비트열 부족 검사 (원본 `WelsDecodeMbCavlc*Slice` 끝 2098~2111): 반환 = `uiEosFlag`
    fn cavlc_eos_check(&mut self, br: &BitReader<'_>) -> R<bool> {
        let used = br.pos() as i64;
        let bits = br.bits() as i64;
        let mut eos = false;
        // sub 1, for stop bit
        if used == bits - 1 && self.dq.slice.mb_skip_run <= 0 {
            eos = true; // slice boundary
        }
        if used > bits - 1 {
            // When BS incomplete, as long as find it, SHOULD stop decoding to avoid mosaic or crash.
            return Err(mb_err(ERR_INFO_BS_INCOMPLETE));
        }
        Ok(eos)
    }

    /// 원본 `WelsDecodeMbCavlcISlice` (2073)
    pub fn decode_mb_cavlc_i_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        self.cavlc_actual(br, I_SLICE)?;
        self.cavlc_eos_check(br)
    }

    /// `mb_skip_run` 읽기 + 1 소모 (원본 `if (-1 == iMbSkipRun) {…} if (iMbSkipRun--)`): 이 MB 가 skip 이면 true
    fn cavlc_take_skip(&mut self, br: &mut BitReader<'_>, b_slice: bool) -> R<bool> {
        if self.dq.slice.mb_skip_run == -1 {
            let code = br.get_ue()?; // mb_skip_run
            self.dq.slice.mb_skip_run = code as i32;
            if self.dq.slice.mb_skip_run == -1 {
                return Err(mb_err(ERR_INFO_INVALID_MB_SKIP_RUN));
            }
            if b_slice {
                let total = (self.dq.mb_width * self.dq.mb_height - self.dq.mb_xy_index) as u32;
                if (self.dq.slice.mb_skip_run as u32) > total {
                    return Err(mb_err(ERR_INFO_INVALID_MB_SKIP_RUN));
                }
            }
        }
        let run = self.dq.slice.mb_skip_run;
        self.dq.slice.mb_skip_run = run.wrapping_sub(1);
        Ok(run != 0)
    }

    /// 원본 `WelsDecodeMbCavlcPSlice` (2457)
    pub fn decode_mb_cavlc_p_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let xy = self.cur_xy();
        self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
        self.mbs[xy].transform_size_8x8_flag = false;
        if self.cavlc_take_skip(br, false)? {
            self.set_cur_mb_type(MB_TYPE_SKIP);
            self.zero_nzc(xy);
            self.mbs[xy].inter_prediction_done_flag = 0;
            let b = self.mb.base;
            self.pic_mb[b + xy].ref_idx[0] = [0; MB_BLOCK4X4_NUM];
            self.mb.mb_ref_concealed = self.mb.rpl_error || self.mb.mb_ref_concealed || !self.ref0_complete(LIST_0);
            // predict iMv
            let mv = self.pred_p_skip_mv_from_neighbor();
            self.pic_mb[b + xy].mv[0] = [mv; MB_BLOCK4X4_NUM];
            // reset rS (AVC: bDefaultResidualPredFlag == 0 이므로 늘 실행)
            self.set_qp_from_last(xy);
            self.mbs[xy].cbp = 0;
        } else {
            self.cavlc_actual(br, P_SLICE)?;
        }
        self.cavlc_eos_check(br)
    }

    /// 원본 `WelsDecodeMbCavlcBSlice` (2551)
    pub fn decode_mb_cavlc_b_slice(&mut self, br: &mut BitReader<'_>) -> R<bool> {
        let xy = self.cur_xy();
        self.mbs[xy].no_sub_mb_part_size_less_than_8x8_flag = true;
        self.mbs[xy].transform_size_8x8_flag = false;
        if self.cavlc_take_skip(br, true)? {
            self.set_cur_mb_type(MB_TYPE_SKIP | MB_TYPE_DIRECT);
            self.zero_nzc(xy);
            self.mbs[xy].inter_prediction_done_flag = 0;
            let b = self.mb.base;
            self.pic_mb[b + xy].ref_idx[LIST_0] = [0; MB_BLOCK4X4_NUM];
            self.pic_mb[b + xy].ref_idx[LIST_1] = [0; MB_BLOCK4X4_NUM];
            self.mb.mb_ref_concealed = self.mb.rpl_error || self.mb.mb_ref_concealed || !self.ref0_complete(LIST_0) || !self.ref0_complete(LIST_1);
            // 원본은 여기서 은폐 시 오류를 돌려주는 코드가 주석 처리돼 있음 (CAVLC 판)
            let mut cache = MbCache::new();
            self.predict_direct_motion(&mut cache, false)?;
            // reset rS
            self.set_qp_from_last(xy);
            self.mbs[xy].cbp = 0;
        } else {
            self.cavlc_actual(br, B_SLICE)?;
        }
        self.cavlc_eos_check(br)
    }
}

/// `ST16 (&pNonZeroCount[g_kuiCache48CountScan4Idx[iId8x8 << 2]], 0)` + `… [(iId8x8 << 2) + 2]`: 8x8 블록 하나의 nzc 캐시 4칸을 0 으로
fn zero_nzc_cache8(cache: &mut MbCache, id8: usize) {
    let a = tables::CACHE_NZC_SCAN_IDX[id8 << 2] as usize;
    let b = tables::CACHE_NZC_SCAN_IDX[(id8 << 2) + 2] as usize;
    cache.nzc[a] = 0;
    cache.nzc[a + 1] = 0;
    cache.nzc[b] = 0;
    cache.nzc[b + 1] = 0;
}

/// 원본 `PredIntra4x4Mode` (parse_mb_syn_cavlc.cpp:544)
pub fn pred_intra4x4_mode(intra_pred_mode_cache: &[i8], idx4: i32) -> i32 {
    let s8 = tables::SCAN8.get(idx4 as usize).copied().unwrap_or(9) as usize;
    let top = intra_pred_mode_cache.get(s8 - 8).copied().unwrap_or(-1);
    let left = intra_pred_mode_cache.get(s8 - 1).copied().unwrap_or(-1);
    if left == -1 || top == -1 {
        2
    } else {
        i32::from(left.min(top))
    }
}

/// 원본 `CheckIntra16x16PredMode` (574): 0 = 정상, -1 = 오류. `mode` 는 바뀔 수 있음(DC 변형).
pub fn check_intra16x16_pred_mode(sample_avail: u8, mode: &mut i8) -> i32 {
    let left_avail = i32::from(sample_avail & 0x04);
    let left_top_avail = i32::from(sample_avail & 0x02);
    let top_avail = i32::from(sample_avail & 0x01);
    if *mode < 0 || *mode > MAX_PRED_MODE_ID_I16X16 {
        return -1;
    }
    if *mode == I16_PRED_DC {
        if left_avail != 0 && top_avail != 0 {
            return 0;
        } else if left_avail != 0 {
            *mode = I16_PRED_DC_L;
        } else if top_avail != 0 {
            *mode = I16_PRED_DC_T;
        } else {
            *mode = I16_PRED_DC_128;
        }
    } else {
        let pi = I16_PRED_INFO[*mode as usize];
        let ok = *mode == pi.pred_mode && left_avail >= i32::from(pi.left_avail) && top_avail >= i32::from(pi.top_avail) && left_top_avail >= i32::from(pi.left_top_avail);
        if !ok {
            return -1;
        }
    }
    0
}

/// 원본 `CheckIntraChromaPredMode` (603)
pub fn check_intra_chroma_pred_mode(sample_avail: u8, mode: &mut i8) -> i32 {
    let left_avail = i32::from(sample_avail & 0x04);
    let left_top_avail = i32::from(sample_avail & 0x02);
    let top_avail = i32::from(sample_avail & 0x01);
    if *mode == C_PRED_DC {
        if left_avail != 0 && top_avail != 0 {
            return 0;
        } else if left_avail != 0 {
            *mode = C_PRED_DC_L;
        } else if top_avail != 0 {
            *mode = C_PRED_DC_T;
        } else {
            *mode = C_PRED_DC_128;
        }
    } else {
        let pi = match CHROMA_PRED_INFO.get(*mode as usize) {
            Some(p) if *mode >= 0 => *p,
            _ => return -1,
        };
        let ok = *mode == pi.pred_mode && left_avail >= i32::from(pi.left_avail) && top_avail >= i32::from(pi.top_avail) && left_top_avail >= i32::from(pi.left_top_avail);
        if !ok {
            return -1;
        }
    }
    0
}

/// 원본 `CheckIntraNxNPredMode` (627): 최종 모드(0..=13) 또는 `generate_error_no(ERR_LEVEL_MB_DATA, ERR_INVALID_INTRA4X4_MODE)`.
/// `sample_avail` = 5x6 칸 (`map_nxn_neigh_to_sample` 결과에 지금까지 읽은 블록을 표시한 것), `index` = 블록 번호(8x8 이면 `i << 2`).
pub fn check_intra_nxn_pred_mode(sample_avail: &[i32], mode: &mut i8, index: i32, b8x8: bool) -> i32 {
    let err = generate_error_no(ERR_LEVEL_MB_DATA, ERR_INVALID_INTRA4X4_MODE);
    let idx = match tables::CACHE30_SCAN_IDX.get(index as usize) {
        Some(&v) => usize::from(v),
        None => return err,
    };
    let at = |i: usize| -> i32 { sample_avail.get(i).copied().unwrap_or(0) };
    let left_avail = at(idx - 1);
    let top_avail = at(idx - 6);
    let left_top_avail = at(idx - 7);
    let right_top_avail = at(idx - if b8x8 { 4 } else { 5 }); // Diff with 4x4 Pred
    if *mode < 0 || *mode > MAX_PRED_MODE_ID_I4X4 {
        return err;
    }
    let mut final_mode: i8;
    if *mode == I4_PRED_DC {
        if left_avail != 0 && top_avail != 0 {
            return i32::from(*mode);
        } else if left_avail != 0 {
            final_mode = I4_PRED_DC_L;
        } else if top_avail != 0 {
            final_mode = I4_PRED_DC_T;
        } else {
            final_mode = I4_PRED_DC_128;
        }
    } else {
        let pi = I4_PRED_INFO[*mode as usize];
        let ok = *mode == pi.pred_mode && left_avail >= i32::from(pi.left_avail) && top_avail >= i32::from(pi.top_avail) && left_top_avail >= i32::from(pi.left_top_avail);
        if !ok {
            return err;
        }
        final_mode = *mode;
        // if right-top unavailable, modify mode DDL and VL (padding rightmost pixel of top)
        if final_mode == I4_PRED_DDL && right_top_avail == 0 {
            final_mode = I4_PRED_DDL_TOP;
        } else if final_mode == I4_PRED_VL && right_top_avail == 0 {
            final_mode = I4_PRED_VL_TOP;
        }
    }
    i32::from(final_mode)
}

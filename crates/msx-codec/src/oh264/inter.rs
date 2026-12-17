// made in Kim.T.W. 수정일 : 2026-11-29
//! 인터 예측: 움직임 벡터 예측·직접 모드·보간·가중 예측·인터 복원 — **담당: inter 에이전트**.
//!
//! 원본:
//! - `decoder/core/src/mv_pred.cpp` (1183줄): `PredPSkipMvFromNeighbor` (158) `GetColocatedMb` (310) `PredMvBDirectSpatial` (392) `PredBDirectTemporal` (613) `PredMv` (706)
//!   `PredInter8x16Mv` (753) `PredInter16x8Mv` (776) `UpdateP16x16MotionInfo/RefIdx/MotionOnly` (797~870) `UpdateP16x8/8x16MotionInfo` (871~949) `FillSpatialDirect8x8Mv` (950)
//!   `FillTemporalDirect8x8Mv` (1077) `MapColToList0` (1158) `Update8x8RefIdx` (1175) + 헤더 인라인 (`mv_pred.h` 146~195: `GetMbType`, REF 검사 매크로).
//! - `common/src/mc.cpp` 의 **C 판만** (`McCopy*`, `McChroma_c`, `McLuma_c`(+ `McHorVer*`·`PixelAvg_c`)).
//! - `decoder/core/src/rec_mb.cpp` 의 인터 쪽 (217~1062): `GetRefPic` `BaseMC` `WeightPrediction` `BiWeightPrediction` `BiPrediction` `GetInterPred` `GetInterBPred`
//!   (가중치 계산은 `decoder_core.cpp` 의 `CreateImplicitWeightTable` (397) 와 `decode_slice.cpp` 의 `ComputeColocatedTemporalScaling` (3062)).
//! - `decode_slice.cpp` 의 `WelsMbInterSampleConstruction` (177) `WelsMbInterConstruction` (210) `WelsMbInterPrediction` (304) `CheckRefPics` (56),
//!   `common/src/deblocking_common.cpp::WelsNonZeroCount_c` (248).
//!
//! 가중 예측은 9.0.23 의 어셈 `oh_wp.asm` 이 아니라 **C 반복문**(rec_mb.cpp 의 `WeightPrediction` 본문)을 옮겼다.
//!
//! ## 설계 메모 (원본과 다르게 한 곳과 그 이유)
//! - 원본 `BaseMC` 는 예측을 현재 그림 MB 자리에 바로 쓰고 참조 그림을 읽는다. 여기서는 MB 임시 버퍼(`InterState.pred_*`, 줄 간격 휘도 16·색차 8)에 만들고
//!   **끝나면(오류여도) 현재 그림 MB 자리에 복사**한다. 시작할 때 그림 MB 자리를 임시 버퍼에 먼저 읽어 두므로, 도중에 오류가 나도 안 쓴 부분은 원본처럼 이전 내용 그대로다.
//! - B 슬라이스 `pTempDec` (그림 크기 임시 화면)는 MB 임시 버퍼 `InterState.tmp_*` 로 대신한다. 원본은 B_Bi_4x4 의 list1 휘도 임시 위치를 8x8 블록 원점의 두 배
//!   (rec_mb.cpp:1019 `pDstY2 + iBlk8X + iBlk8Y * stride`) 로 잡는데, 쓰고 곧바로 같은 위치에서 읽는 임시 영역이라 출력은 같으므로 올바른 위치를 쓴다.
//! - **원본의 이상한 동작을 그대로 옮겼다**: B 슬라이스에서 단일 방향 8x4·4x8 서브 블록은 가중 예측(`weighted_bipred_idc == 1`)을 **두 번째 파티션에만** 적용한다 (rec_mb.cpp:947, 997).
//!   (P 슬라이스 8x4·4x8 은 두 파티션 모두 적용.)
//! - 참조 그림 둘레는 `BaseMC` 가 mv 를 `[(-PADDING+2)*4, (폭+PADDING-19)*4]` 로 잘라 두므로(원본 그대로) 늘여 둔 32점(색차 16점) 안만 읽는다. 별도의 가장자리 보정 경로는 없다.
//!
//! ## 서명 메모 (뼈대와 달라진 곳 — 보고서 참고)
//! - `update_p16x8_motion_info`/`update_p8x16_motion_info` 의 `cache` 는 원본이 캐시를 **갱신**하므로 `&mut MbCache`.
//! - `pred_mv`/`pred_inter_*_mv` 의 `index` 는 원본 `iPartIdx` (0..15, 4x4 블록의 z 순서 번호)다 — 안에서 `CACHE30_SCAN_IDX[index]` 로 캐시 칸을 찾는다.
//! - 직접 모드는 원본처럼 낱개로 낸다: [`Dec::pred_mv_b_direct_spatial`]·[`Dec::pred_b_direct_temporal`] (돌려주는 [`DirectOut`] = 원본의 `iMvp`·`ref`·`subMbType`),
//!   [`Dec::fill_spatial_direct_8x8_mv`]·[`Dec::fill_temporal_direct_8x8_mv`]·[`Dec::map_col_to_list0`]. `predict_direct_motion` 은 그중 MB 통째 직접용 얇은 껍데기.
#![allow(clippy::too_many_arguments)]

use super::basis::INTER_B_SUB_MB_TYPE_INFO;
use super::errors::*;
use super::intra::{idct_four_res_add_pred, idct_res_add_pred8x8};
use super::tables::{CACHE30_SCAN_IDX, MB_COUNT_SCAN4_IDX, SCAN4};
use super::types::*;

/// inter 전용 상태: MB 임시 버퍼
#[derive(Clone, Copy)]
pub struct InterState {
    /// 예측 결과 임시: Y 16x16 (줄 간격 16), Cb 8x8, Cr 8x8 (줄 간격 8) (list0 쪽)
    pub pred_y: [u8; 256],
    pub pred_cb: [u8; 64],
    pub pred_cr: [u8; 64],
    /// 양방향의 list1 쪽 임시 (`pTempDec` 대신)
    pub tmp_y: [u8; 256],
    pub tmp_cb: [u8; 64],
    pub tmp_cr: [u8; 64],
}
impl Default for InterState {
    fn default() -> Self {
        Self { pred_y: [0; 256], pred_cb: [0; 64], pred_cr: [0; 64], tmp_y: [0; 256], tmp_cb: [0; 64], tmp_cr: [0; 64] }
    }
}

/// 직접 모드 예측의 결과 (원본 `PredMvBDirectSpatial`/`PredBDirectTemporal` 의 출력 인자 `iMvp[LIST_A][2]`, `ref[LIST_A]`, `subMbType`)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct DirectOut {
    pub mv: [[i16; 2]; 2],
    pub ref_idx: [i8; 2],
    pub sub_mb_type: u32,
}

/// 블록 내부 오류 번호 (원본에 해당 없는 불가능 상태): `ERR_INFO_MB_RECON_FAIL`
const ERR_RECON: i32 = ERR_INFO_MB_RECON_FAIL;

// ---------------------------------------------------------------------------------------------------------------------
// 순수 보간 층 — 시험: 무작위 참조 블록에 모든 (mvx&3, mvy&3)·블록 크기를 호출 → 출력 블록 해시 (원본 `McLuma_c`/`McChroma_c` 를 g++ 로 같은 입력에)
// ---------------------------------------------------------------------------------------------------------------------

#[inline]
fn clip1(x: i32) -> u8 {
    if x < 0 {
        0
    } else if x > 255 {
        255
    } else {
        x as u8
    }
}

// 6탭 보간 조각 `mc_h20`·`mc_v02`·`mc_hv22`(원본 `McHorVer20/02/22_c`)와 평균 `avg_blk`(원본 `PixelAvg_c`)는 msx-simd 로 옮겼다(구조조정 P6):
// 스칼라 판 `msx_simd::h264mc::scalar` 는 여기 있던 원본 이식 글자 그대로이고, SSE2 판은 그 판과 비트까지 같다(범위·폭이 안 맞는 호출은 스칼라로).
use msx_simd::h264mc::{avg_blk, mc_h20, mc_hv22, mc_v02};

/// 원본 `McCopy_c`
fn copy_blk(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
    for i in 0..h {
        let s = pos + i * ss;
        let d = dpos + i * ds;
        dst[d..d + w].copy_from_slice(&src[s..s + w]);
    }
}

/// 휘도 보간 본체: `pos` = 정수 위치로 이미 옮긴 블록 원점, `fx`·`fy` = mv & 3. 범위가 모자라면 아무것도 안 하고 false.
fn mc_luma_at(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, fx: usize, fy: usize, w: usize, h: usize) -> bool {
    if w == 0 || h == 0 || w > 16 || h > 16 {
        return false;
    }
    if pos < 2 * ss + 2 || pos + (h + 2) * ss + w + 3 > src.len() || dpos + (h - 1) * ds + w > dst.len() {
        return false;
    }
    let mut t1 = [0u8; 256];
    let mut t2 = [0u8; 256];
    match (fx, fy) {
        (0, 0) => copy_blk(src, pos, ss, dst, dpos, ds, w, h),
        (0, 1) => {
            mc_v02(src, pos, ss, &mut t1, 0, 16, w, h);
            avg_blk(dst, dpos, ds, src, pos, ss, &t1, 0, 16, w, h);
        }
        (0, 2) => mc_v02(src, pos, ss, dst, dpos, ds, w, h),
        (0, 3) => {
            mc_v02(src, pos, ss, &mut t1, 0, 16, w, h);
            avg_blk(dst, dpos, ds, src, pos + ss, ss, &t1, 0, 16, w, h);
        }
        (1, 0) => {
            mc_h20(src, pos, ss, &mut t1, 0, 16, w, h);
            avg_blk(dst, dpos, ds, src, pos, ss, &t1, 0, 16, w, h);
        }
        (1, 1) => {
            mc_h20(src, pos, ss, &mut t1, 0, 16, w, h);
            mc_v02(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (1, 2) => {
            mc_v02(src, pos, ss, &mut t1, 0, 16, w, h);
            mc_hv22(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (1, 3) => {
            mc_h20(src, pos + ss, ss, &mut t1, 0, 16, w, h);
            mc_v02(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (2, 0) => mc_h20(src, pos, ss, dst, dpos, ds, w, h),
        (2, 1) => {
            mc_h20(src, pos, ss, &mut t1, 0, 16, w, h);
            mc_hv22(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (2, 2) => mc_hv22(src, pos, ss, dst, dpos, ds, w, h),
        (2, 3) => {
            mc_h20(src, pos + ss, ss, &mut t1, 0, 16, w, h);
            mc_hv22(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (3, 0) => {
            mc_h20(src, pos, ss, &mut t1, 0, 16, w, h);
            avg_blk(dst, dpos, ds, src, pos + 1, ss, &t1, 0, 16, w, h);
        }
        (3, 1) => {
            mc_h20(src, pos, ss, &mut t1, 0, 16, w, h);
            mc_v02(src, pos + 1, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        (3, 2) => {
            mc_v02(src, pos + 1, ss, &mut t1, 0, 16, w, h);
            mc_hv22(src, pos, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
        _ => {
            // (3, 3)
            mc_h20(src, pos + ss, ss, &mut t1, 0, 16, w, h);
            mc_v02(src, pos + 1, ss, &mut t2, 0, 16, w, h);
            avg_blk(dst, dpos, ds, &t1, 0, 16, &t2, 0, 16, w, h);
        }
    }
    true
}

/// 색차 보간 본체 (원본 `McChroma_c`): `fx`·`fy` = mv & 7. 범위가 모자라면 false.
fn mc_chroma_at(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, fx: usize, fy: usize, w: usize, h: usize) -> bool {
    if w == 0 || h == 0 || w > 8 || h > 8 {
        return false;
    }
    if pos + h * ss + w + 1 > src.len() || dpos + (h - 1) * ds + w > dst.len() {
        return false;
    }
    if fx == 0 && fy == 0 {
        copy_blk(src, pos, ss, dst, dpos, ds, w, h);
        return true;
    }
    // g_kuiABCD[dy][dx] = { (8-dx)(8-dy), dx(8-dy), (8-dx)dy, dx*dy } — 가중 평균 본체는 msx-simd (구조조정 P6)
    msx_simd::h264mc::mc_chroma_bilinear(src, pos, ss, dst, dpos, ds, fx, fy, w, h);
    true
}

/// 원본 `McLuma_c(pSrc, iSrcStride, pDst, iDstStride, iMvX, iMvY, iWidth, iHeight)` (mc.cpp:335): 1/4 화소 휘도 보간. `src_off` = **정수 위치로 이미 옮기지 않은** 블록 원점
/// (함수 안에서 `mv >> 2` 를 더함; 이웃 읽기는 음의 쪽으로 2점, 양의 쪽으로 3점). 범위가 모자라면 아무것도 쓰지 않는다.
pub fn mc_luma(src: &[u8], src_off: usize, src_stride: usize, dst: &mut [u8], dst_off: usize, dst_stride: usize, mv_x: i16, mv_y: i16, width: i32, height: i32) {
    let pos = src_off as isize + (i32::from(mv_x) >> 2) as isize + (i32::from(mv_y) >> 2) as isize * src_stride as isize;
    if pos < 0 || width <= 0 || height <= 0 {
        return;
    }
    mc_luma_at(src, pos as usize, src_stride, dst, dst_off, dst_stride, (mv_x & 3) as usize, (mv_y & 3) as usize, width as usize, height as usize);
}

/// 원본 `McChroma_c` (mc.cpp:369, 1/8 화소 색차 보간). `src_off` 는 `mv >> 3` 를 더하기 전 원점.
pub fn mc_chroma(src: &[u8], src_off: usize, src_stride: usize, dst: &mut [u8], dst_off: usize, dst_stride: usize, mv_x: i16, mv_y: i16, width: i32, height: i32) {
    let pos = src_off as isize + (i32::from(mv_x) >> 3) as isize + (i32::from(mv_y) >> 3) as isize * src_stride as isize;
    if pos < 0 || width <= 0 || height <= 0 {
        return;
    }
    mc_chroma_at(src, pos as usize, src_stride, dst, dst_off, dst_stride, (mv_x & 7) as usize, (mv_y & 7) as usize, width as usize, height as usize);
}

/// 원본 `PixelAvg_c` (`pfSampleAveraging`): 두 예측의 평균 `(a + b + 1) >> 1`
pub fn sample_averaging(dst: &mut [u8], dst_off: usize, dst_stride: usize, a: &[u8], a_off: usize, a_stride: usize, b: &[u8], b_off: usize, b_stride: usize, width: i32, height: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    if dst_off + (h - 1) * dst_stride + w > dst.len() || a_off + (h - 1) * a_stride + w > a.len() || b_off + (h - 1) * b_stride + w > b.len() {
        return;
    }
    avg_blk(dst, dst_off, dst_stride, a, a_off, a_stride, b, b_off, b_stride, w, h);
}

/// 원본 `WeightPrediction` (rec_mb.cpp:303) 의 C 반복문 한 면: 단방향 가중 `((p * w + (1 << (logd - 1))) >> logd) + o` (logd < 1 이면 `p * w + o`), 클립 0..255
pub fn weight_uni(p: &mut [u8], off: usize, stride: usize, width: i32, height: i32, log2_denom: i32, weight: i32, offset: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    if off + (h - 1) * stride + w > p.len() {
        return;
    }
    for i in 0..h {
        for j in 0..w {
            let ix = off + i * stride + j;
            let px = i32::from(p[ix]);
            let t = if log2_denom >= 1 {
                px.wrapping_mul(weight).wrapping_add(1i32.wrapping_shl((log2_denom - 1) as u32)).wrapping_shr(log2_denom as u32).wrapping_add(offset)
            } else {
                px.wrapping_mul(weight).wrapping_add(offset)
            };
            p[ix] = clip1(t);
        }
    }
}

/// 원본 `BiWeightPrediction` (373) 의 C 반복문 한 면: `((a * w1 + b * w2 + (1 << logd)) >> (logd + 1)) + offset`, 클립.
/// `offset` 은 이미 합친 `(o1 + o2 + 1) >> 1`. 결과는 `a` 에 쓴다.
pub fn weight_bi(a: &mut [u8], a_off: usize, b: &[u8], b_off: usize, stride: usize, width: i32, height: i32, log2_denom: i32, w1: i32, w2: i32, offset: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    if a_off + (h - 1) * stride + w > a.len() || b_off + (h - 1) * stride + w > b.len() {
        return;
    }
    for i in 0..h {
        for j in 0..w {
            let pa = i32::from(a[a_off + i * stride + j]);
            let pb = i32::from(b[b_off + i * stride + j]);
            let t = pa
                .wrapping_mul(w1)
                .wrapping_add(pb.wrapping_mul(w2))
                .wrapping_add(1i32.wrapping_shl(log2_denom as u32))
                .wrapping_shr(log2_denom.wrapping_add(1) as u32)
                .wrapping_add(offset);
            a[a_off + i * stride + j] = clip1(t);
        }
    }
}

/// 참조 그림 면의 위치 (원본 `sMCRefMember` 의 `pSrc*`·`iSrcLine*`): 면은 한 덩어리 화소 영역 안 오프셋
#[derive(Clone, Copy, Default, Debug)]
pub struct McSrc {
    /// `pData[3]` = (0,0) 점 위치
    pub data_off: [usize; 3],
    /// `iLinesize[3]` (색차 둘은 같다고 보고 `[1]` 을 씀)
    pub linesize: [i32; 3],
}

/// 예측을 받을 면 (원본 `sMCRefMember` 의 `pDst*`): 휘도·Cb·Cr 임시 배열과 시작 위치·줄 간격
pub struct McDst<'a> {
    pub y: &'a mut [u8],
    pub u: &'a mut [u8],
    pub v: &'a mut [u8],
    pub y_off: usize,
    pub c_off: usize,
    pub y_stride: usize,
    pub c_stride: usize,
}

#[inline]
fn clip3(x: i32, lo: i32, hi: i32) -> i32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// 원본 `BaseMC` (rec_mb.cpp:244, 스레드 수 1 경로): 블록 하나를 한 참조에서 보간. `x_off`·`y_off` = 블록의 화면 위치(점), `mv` 1/4점,
/// `pic_w`·`pic_h` = `mb_width << 4` 등 (원본 `iPicWidth/Height`). 범위 밖이면 false (원본은 정의 안 된 동작).
pub fn base_mc(pix: &[u8], src: &McSrc, pic_w: i32, pic_h: i32, x_off: i32, y_off: i32, mv: [i16; 2], w: i32, h: i32, dst: &mut McDst<'_>) -> bool {
    let mut fx = (x_off.wrapping_shl(2)).wrapping_add(i32::from(mv[0]));
    let mut fy = (y_off.wrapping_shl(2)).wrapping_add(i32::from(mv[1]));
    fx = clip3(fx, (-(PADDING_LENGTH as i32) + 2) * 4, (pic_w.wrapping_add(PADDING_LENGTH as i32 - 19)).wrapping_mul(4));
    fy = clip3(fy, (-(PADDING_LENGTH as i32) + 2) * 4, (pic_h.wrapping_add(PADDING_LENGTH as i32 - 19)).wrapping_mul(4));
    let (ly, lc) = (src.linesize[0], src.linesize[1]);
    if ly < 0 || lc < 0 || w <= 0 || h <= 0 {
        return false;
    }
    let off_l = (fx >> 2) as isize + (fy >> 2) as isize * ly as isize;
    let off_c = (fx >> 3) as isize + (fy >> 3) as isize * lc as isize;
    let py = src.data_off[0] as isize + off_l;
    let pu = src.data_off[1] as isize + off_c;
    let pv = src.data_off[2] as isize + off_c;
    if py < 0 || pu < 0 || pv < 0 {
        return false;
    }
    let (cw, ch) = ((w >> 1) as usize, (h >> 1) as usize);
    mc_luma_at(pix, py as usize, ly as usize, dst.y, dst.y_off, dst.y_stride, (fx & 3) as usize, (fy & 3) as usize, w as usize, h as usize)
        && mc_chroma_at(pix, pu as usize, lc as usize, dst.u, dst.c_off, dst.c_stride, (fx & 7) as usize, (fy & 7) as usize, cw, ch)
        && mc_chroma_at(pix, pv as usize, lc as usize, dst.v, dst.c_off, dst.c_stride, (fx & 7) as usize, (fy & 7) as usize, cw, ch)
}

// ---------------------------------------------------------------------------------------------------------------------
// mv 예측 (순수 층, 캐시 기반)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `WelsMedian` (macros.h:154)
#[inline]
fn median3(a: i32, b: i32, c: i32) -> i16 {
    (a + b + c - a.min(b).min(c) - a.max(b).max(c)) as i16
}

/// 원본 `WELS_MIN_POSITIVE` (macros.h:97)
#[inline]
fn min_positive(x: i8, y: i8) -> i8 {
    if x >= 0 && y >= 0 {
        x.min(y)
    } else {
        x.max(y)
    }
}

/// 원본 `PredMv` (mv_pred.cpp:706): 이웃 캐시(`cache.mv`, `cache.ref_idx`)의 중앙값 예측.
/// `index` = 원본 `iPartIdx` (0..15, 4x4 블록 z 순서 번호; 캐시 칸은 `CACHE30_SCAN_IDX[index]`), `part_width` = 4x4 단위 폭 (1, 2, 4)
pub fn pred_mv(cache: &MbCache, list: usize, index: usize, part_width: i32, ref_idx: i8) -> [i16; 2] {
    let Some(&ci) = CACHE30_SCAN_IDX.get(index) else { return [0; 2] };
    if list >= LIST_A || !(0..=4).contains(&part_width) {
        return [0; 2];
    }
    let ci = usize::from(ci);
    let left = ci - 1;
    let top = ci - 6;
    let rt = top + part_width as usize;
    let lt = top - 1;
    let r = &cache.ref_idx[list];
    let m = &cache.mv[list];
    let left_ref = r[left];
    let top_ref = r[top];
    let rt_ref = r[rt];
    let lt_ref = r[lt];
    let mut diag_ref = rt_ref;
    let a = m[left];
    let b = m[top];
    let mut c = m[rt];
    if REF_NOT_AVAIL == diag_ref {
        diag_ref = lt_ref;
        c = m[lt];
    }
    let match_ref = i32::from(ref_idx == left_ref) + i32::from(ref_idx == top_ref) + i32::from(ref_idx == diag_ref);
    if REF_NOT_AVAIL == top_ref && REF_NOT_AVAIL == diag_ref && left_ref >= REF_NOT_IN_LIST {
        return a;
    }
    if 1 == match_ref {
        if ref_idx == left_ref {
            a
        } else if ref_idx == top_ref {
            b
        } else {
            c
        }
    } else {
        [median3(i32::from(a[0]), i32::from(b[0]), i32::from(c[0])), median3(i32::from(a[1]), i32::from(b[1]), i32::from(c[1]))]
    }
}

/// 원본 `PredInter8x16Mv` (753)
pub fn pred_inter_8x16_mv(cache: &MbCache, list: usize, index: usize, ref_idx: i8) -> [i16; 2] {
    if list >= LIST_A {
        return [0; 2];
    }
    if 0 == index {
        if ref_idx == cache.ref_idx[list][6] {
            return cache.mv[list][6];
        }
    } else {
        let mut diag_ref = cache.ref_idx[list][5]; // top-right
        let mut idx = 5;
        if REF_NOT_AVAIL == diag_ref {
            diag_ref = cache.ref_idx[list][2]; // top-left for 8*8 block(index 1)
            idx = 2;
        }
        if ref_idx == diag_ref {
            return cache.mv[list][idx];
        }
    }
    pred_mv(cache, list, index, 2, ref_idx)
}

/// 원본 `PredInter16x8Mv` (776)
pub fn pred_inter_16x8_mv(cache: &MbCache, list: usize, index: usize, ref_idx: i8) -> [i16; 2] {
    if list >= LIST_A {
        return [0; 2];
    }
    if 0 == index {
        if ref_idx == cache.ref_idx[list][1] {
            return cache.mv[list][1];
        }
    } else if ref_idx == cache.ref_idx[list][18] {
        return cache.mv[list][18];
    }
    pred_mv(cache, list, index, 4, ref_idx)
}

// ---------------------------------------------------------------------------------------------------------------------
// 작은 도우미 (PicMb·MbCache 에 값 채우기)
// ---------------------------------------------------------------------------------------------------------------------

#[inline]
fn scan4(idx: i32) -> Option<usize> {
    if idx < 0 {
        None
    } else {
        SCAN4.get(idx as usize).map(|&v| v as usize)
    }
}

#[inline]
fn cache30(idx: i32) -> Option<usize> {
    if idx < 0 {
        None
    } else {
        CACHE30_SCAN_IDX.get(idx as usize).map(|&v| v as usize)
    }
}

/// 2x2 4x4 블록(8x8) 네 칸에 mv 채우기: `s`, `s+1`, `s+4`, `s+5`
#[inline]
fn put_mv_2x2(pm: &mut PicMb, list: usize, s: usize, mv: [i16; 2]) {
    for k in [s, s + 1, s + 4, s + 5] {
        if let Some(e) = pm.mv[list].get_mut(k) {
            *e = mv;
        }
    }
}
#[inline]
fn put_ref_2x2(pm: &mut PicMb, list: usize, s: usize, r: i8) {
    for k in [s, s + 1, s + 4, s + 5] {
        if let Some(e) = pm.ref_idx[list].get_mut(k) {
            *e = r;
        }
    }
}
#[inline]
fn put_mvd_2x2(mb: &mut MbInfo, list: usize, s: usize, mvd: [i16; 2]) {
    for k in [s, s + 1, s + 4, s + 5] {
        if let Some(e) = mb.mvd[list].get_mut(k) {
            *e = mvd;
        }
    }
}
/// 캐시 칸 두 개 (`c`, `c+1`) 와 아래 줄 두 개 (`c+6`, `c+7`)
#[inline]
fn put_cache_mv_2x2(arr: &mut [[i16; 2]; 30], c: usize, mv: [i16; 2]) {
    for k in [c, c + 1, c + 6, c + 7] {
        if let Some(e) = arr.get_mut(k) {
            *e = mv;
        }
    }
}
#[inline]
fn put_cache_mv(arr: &mut [[i16; 2]; 30], c: usize, mv: [i16; 2]) {
    if let Some(e) = arr.get_mut(c) {
        *e = mv;
    }
}
#[inline]
fn put_cache_ref_2x2(arr: &mut [i8; 30], c: usize, r: i8) {
    for k in [c, c + 1, c + 6, c + 7] {
        if let Some(e) = arr.get_mut(k) {
            *e = r;
        }
    }
}

/// 현재 MB 의 이웃 정보 (원본 `PredPSkipMvFromNeighbor`/`PredMvBDirectSpatial` 앞머리: 사용 가능 여부·종류)
#[derive(Clone, Copy, Default)]
struct NbInfo {
    left_avail: bool,
    top_avail: bool,
    lt_avail: bool,
    rt_avail: bool,
    left_xy: usize,
    top_xy: usize,
    lt_xy: usize,
    rt_xy: usize,
    left_type: u32,
    top_type: u32,
    lt_type: u32,
    rt_type: u32,
}

/// 이웃 한 방향 목록의 mv·ref (A = 왼쪽, B = 위, C = 오른쪽 위, D = 왼쪽 위) — 원본의 `iMvA..D`, `iLeftRef..` (C 는 대각 치환 전)
#[derive(Clone, Copy, Default)]
struct NbMv {
    mv: [[i16; 2]; 4],
    refs: [i8; 4],
}

// ---------------------------------------------------------------------------------------------------------------------
// Dec 층
// ---------------------------------------------------------------------------------------------------------------------

/// 현재 MB 의 복원 자리 (원본 `WelsMbInterConstruction` 앞머리의 `pDstY/Cb/Cr`)
#[derive(Clone, Copy)]
struct MbGeom {
    xy: usize,
    mb_x: i32,
    mb_y: i32,
    pm_idx: usize,
    y_off: usize,
    c_off: [usize; 2],
    y_stride: usize,
    c_stride: usize,
}

impl Dec<'_> {
    // -----------------------------------------------------------------------------------------------------------------
    // 현재 MB 접근
    // -----------------------------------------------------------------------------------------------------------------

    /// 현재 MB 의 `pic_mb` 안 위치. 범위 안일 때만 `Some`
    fn cur_pm_idx(&self) -> Option<usize> {
        let dec = self.dq.dec?;
        let xy = usize::try_from(self.dq.mb_xy_index).ok()?;
        let idx = (usize::from(dec)).checked_mul(self.pic_mb_count)?.checked_add(xy)?;
        if idx < self.pic_mb.len() && xy < self.mbs.len() {
            Some(idx)
        } else {
            None
        }
    }

    /// 어떤 그림 `pic` 의 MB `xy` 의 `PicMb` (범위 밖이면 `None`)
    fn pm_of(&self, pic: u8, xy: usize) -> Option<&PicMb> {
        let idx = (usize::from(pic)).checked_mul(self.pic_mb_count)?.checked_add(xy)?;
        self.pic_mb.get(idx)
    }

    fn slice_idc_at(&self, xy: i32) -> Option<i32> {
        usize::try_from(xy).ok().and_then(|x| self.mbs.get(x)).map(|m| m.slice_idc)
    }

    /// 이웃 MB 사용 가능 여부·종류 (원본 `PredPSkipMvFromNeighbor` 158~216)
    fn nb_info(&self) -> NbInfo {
        let mut n = NbInfo::default();
        let Some(dec) = self.dq.dec else { return n };
        let cur_xy = self.dq.mb_xy_index;
        let (cx, cy, mbw) = (self.dq.mb_x, self.dq.mb_y, self.dq.mb_width);
        let Some(cur_idc) = self.slice_idc_at(cur_xy) else { return n };
        let same = |xy: i32| self.slice_idc_at(xy) == Some(cur_idc);
        if cx != 0 {
            n.left_xy = (cur_xy - 1) as usize;
            n.left_avail = same(cur_xy - 1);
        }
        if cy != 0 {
            let top_xy = cur_xy - mbw;
            n.top_xy = top_xy as usize;
            n.top_avail = same(top_xy);
            if cx != 0 {
                n.lt_xy = (top_xy - 1) as usize;
                n.lt_avail = same(top_xy - 1);
            }
            if cx != mbw - 1 {
                n.rt_xy = (top_xy + 1) as usize;
                n.rt_avail = same(top_xy + 1);
            }
        }
        let ty = |xy: usize| self.pm_of(dec, xy).map(|p| p.mb_type).unwrap_or(0);
        n.left_type = if cx != 0 && n.left_avail { ty(n.left_xy) } else { 0 };
        n.top_type = if cy != 0 && n.top_avail { ty(n.top_xy) } else { 0 };
        n.lt_type = if cx != 0 && cy != 0 && n.lt_avail { ty(n.lt_xy) } else { 0 };
        n.rt_type = if cx != mbw - 1 && cy != 0 && n.rt_avail { ty(n.rt_xy) } else { 0 };
        n
    }

    /// 이웃 네 곳의 mv·ref 읽기 (한 목록): 왼쪽 [3], 위 [12], 오른쪽 위 [12], 왼쪽 위 [15]
    fn nb_fetch(&self, n: &NbInfo, list: usize) -> NbMv {
        let mut o = NbMv::default();
        let Some(dec) = self.dq.dec else { return o };
        let items = [(n.left_avail, n.left_type, n.left_xy, 3usize), (n.top_avail, n.top_type, n.top_xy, 12), (n.rt_avail, n.rt_type, n.rt_xy, 12), (n.lt_avail, n.lt_type, n.lt_xy, 15)];
        for (k, &(avail, ty, xy, blk)) in items.iter().enumerate() {
            if avail && is_inter(ty) && let Some(pm) = self.pm_of(dec, xy) {
                o.mv[k] = pm.mv[list][blk];
                o.refs[k] = pm.ref_idx[list][blk];
                continue;
            }
            o.mv[k] = [0, 0];
            o.refs[k] = if !avail { REF_NOT_AVAIL } else { REF_NOT_IN_LIST };
        }
        o
    }

    /// 원본 `PredPSkipMvFromNeighbor` (158): P_Skip 의 mv 예측
    pub fn pred_p_skip_mv_from_neighbor(&self) -> [i16; 2] {
        let n = self.nb_info();
        let f = self.nb_fetch(&n, LIST_0);
        let (a, ra) = (f.mv[0], f.refs[0]);
        let (b, rb) = (f.mv[1], f.refs[1]);
        let (mut c, rc) = (f.mv[2], f.refs[2]);
        let (d, rd) = (f.mv[3], f.refs[3]);
        if REF_NOT_AVAIL == ra || (0 == ra && a == [0, 0]) {
            return [0, 0];
        }
        if REF_NOT_AVAIL == rb || (0 == rb && b == [0, 0]) {
            return [0, 0];
        }
        let mut diag = rc;
        if REF_NOT_AVAIL == diag {
            diag = rd;
            c = d;
        }
        if REF_NOT_AVAIL == rb && REF_NOT_AVAIL == diag && ra >= REF_NOT_IN_LIST {
            return a;
        }
        let m = i32::from(0 == ra) + i32::from(0 == rb) + i32::from(0 == diag);
        if 1 == m {
            if 0 == ra {
                a
            } else if 0 == rb {
                b
            } else {
                c
            }
        } else {
            [median3(i32::from(a[0]), i32::from(b[0]), i32::from(c[0])), median3(i32::from(a[1]), i32::from(b[1]), i32::from(c[1]))]
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // mv·ref 갱신 (UpdateP*)
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `UpdateP16x16MotionInfo` (797): 현재 그림 `PicMb` 의 mv/ref 를 16x16 에 채움
    pub fn update_p16x16_motion_info(&mut self, list: usize, ref_idx: i8, mv: [i16; 2]) {
        let Some(ci) = self.cur_pm_idx() else { return };
        if list >= LIST_A {
            return;
        }
        let pm = &mut self.pic_mb[ci];
        for i in (0..16).step_by(4) {
            let s = usize::from(SCAN4[i]);
            put_ref_2x2(pm, list, s, ref_idx);
            put_mv_2x2(pm, list, s, mv);
        }
    }

    /// 원본 `UpdateP16x16RefIdx` (829)
    pub fn update_p16x16_ref_idx(&mut self, list: usize, ref_idx: i8) {
        let Some(ci) = self.cur_pm_idx() else { return };
        if list >= LIST_A {
            return;
        }
        let pm = &mut self.pic_mb[ci];
        for i in (0..16).step_by(4) {
            put_ref_2x2(pm, list, usize::from(SCAN4[i]), ref_idx);
        }
    }

    /// 원본 `UpdateP16x16MotionOnly` (846)
    pub fn update_p16x16_motion_only(&mut self, list: usize, mv: [i16; 2]) {
        let Some(ci) = self.cur_pm_idx() else { return };
        if list >= LIST_A {
            return;
        }
        let pm = &mut self.pic_mb[ci];
        for i in (0..16).step_by(4) {
            put_mv_2x2(pm, list, usize::from(SCAN4[i]), mv);
        }
    }

    /// `UpdateP16x8MotionInfo`/`UpdateP8x16MotionInfo` 공통: 두 8x8 블록(`part_idx`, `part_idx + step`)
    fn update_p_two_motion_info(&mut self, cache: &mut MbCache, list: usize, mut part_idx: i32, step: i32, ref_idx: i8, mv: [i16; 2]) {
        let Some(ci) = self.cur_pm_idx() else { return };
        if list >= LIST_A {
            return;
        }
        for _ in 0..2 {
            let (Some(s), Some(c)) = (scan4(part_idx), cache30(part_idx)) else { return };
            // mb
            let pm = &mut self.pic_mb[ci];
            put_ref_2x2(pm, list, s, ref_idx);
            put_mv_2x2(pm, list, s, mv);
            // cache
            put_cache_ref_2x2(&mut cache.ref_idx[list], c, ref_idx);
            put_cache_mv_2x2(&mut cache.mv[list], c, mv);
            part_idx += step;
        }
    }

    /// 원본 `UpdateP16x8MotionInfo` (871): 현재 그림 `PicMb` 와 이웃 캐시를 함께 갱신 (`idx` = 원본 `iPartIdx`: 0 또는 8)
    pub fn update_p16x8_motion_info(&mut self, cache: &mut MbCache, list: usize, idx: i32, ref_idx: i8, mv: [i16; 2]) {
        self.update_p_two_motion_info(cache, list, idx, 4, ref_idx, mv);
    }
    /// 원본 `UpdateP8x16MotionInfo` (910): (`idx` = 원본 `iPartIdx`: 0 또는 4)
    pub fn update_p8x16_motion_info(&mut self, cache: &mut MbCache, list: usize, idx: i32, ref_idx: i8, mv: [i16; 2]) {
        self.update_p_two_motion_info(cache, list, idx, 8, ref_idx, mv);
    }

    /// 원본 `Update8x8RefIdx` (1175) / `UpdateP8x8RefIdxCabac` (parse_mb_syn_cabac.cpp:141, 캐시 인자는 안 쓰임)
    pub fn update_8x8_ref_idx(&mut self, part_idx: i32, list: usize, ref_idx: i8) {
        let Some(ci) = self.cur_pm_idx() else { return };
        let Some(s) = scan4(part_idx) else { return };
        if list >= LIST_A {
            return;
        }
        put_ref_2x2(&mut self.pic_mb[ci], list, s, ref_idx);
    }

    /// 원본 `UpdateP16x16DirectCabac` (parse_mb_syn_cabac.cpp:158): `pDirect` 16칸 = 1
    fn update_p16x16_direct(&mut self) {
        if self.cur_pm_idx().is_none() {
            return;
        }
        let xy = self.dq.mb_xy_index as usize;
        for i in (0..16).step_by(4) {
            let s = usize::from(SCAN4[i]);
            for k in [s, s + 1, s + 4, s + 5] {
                self.mbs[xy].direct[k] = 1;
            }
        }
    }

    /// 원본 `UpdateP8x8DirectCabac` (151)
    fn update_p8x8_direct(&mut self, part_idx: i32) {
        if self.cur_pm_idx().is_none() {
            return;
        }
        let Some(s) = scan4(part_idx) else { return };
        let xy = self.dq.mb_xy_index as usize;
        for k in [s, s + 1, s + 4, s + 5] {
            self.mbs[xy].direct[k] = 1;
        }
    }

    /// 원본 `UpdateP16x16MvdCabac` (170): `pMvd` 16칸 = mvd
    fn update_p16x16_mvd(&mut self, list: usize, mvd: [i16; 2]) {
        if self.cur_pm_idx().is_none() || list >= LIST_A {
            return;
        }
        let xy = self.dq.mb_xy_index as usize;
        for e in self.mbs[xy].mvd[list].iter_mut() {
            *e = mvd;
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 직접 모드
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `MapColToList0` (mv_pred.cpp:1158): 같은 자리 MB 의 list0 참조가 현재 list0 의 몇 번인지
    pub fn map_col_to_list0(&self, coloc_ref_index_l0: i8, ref0_count: i32) -> i8 {
        // 참조를 잃었으면 건너뜀
        if (self.error_code & DS_REF_LOST) == DS_REF_LOST {
            return 0;
        }
        let Some(Some(p1)) = self.ref_pic.ref_list[LIST_1].first().copied() else { return 0 };
        let Some(pic1) = self.pics.get(usize::from(p1)) else { return 0 };
        if coloc_ref_index_l0 < 0 {
            return 0;
        }
        let Some(Some(q)) = pic1.ref_pic[LIST_0].get(coloc_ref_index_l0 as usize).copied() else { return 0 };
        let Some(qp) = self.pics.get(usize::from(q)) else { return 0 };
        let poc = qp.frame_poc;
        let n = ref0_count.clamp(0, MAX_DPB_COUNT as i32) as usize;
        for i in 0..n {
            if let Some(Some(r)) = self.ref_pic.ref_list[LIST_0].get(i).copied()
                && self.pics.get(usize::from(r)).map(|pp| pp.frame_poc) == Some(poc)
            {
                return i as i8;
            }
        }
        0
    }

    /// 원본 `GetColocatedMb` (mv_pred.cpp:310): 같은 자리 MB 종류에서 현재 MB·서브 종류를 정하고 `self.dq.coloc_*` 캐시를 채운다.
    /// 돌려주는 값 = (`mbType`, `subMbType`).
    pub fn get_colocated_mb(&mut self) -> R<(u32, u32)> {
        let Some(ci) = self.cur_pm_idx() else { return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX)) };
        let xy = self.dq.mb_xy_index as usize;
        let cur_type = self.pic_mb[ci].mb_type;
        let is8x8 = cur_type & MB_TYPE_8X8 != 0;
        let mut mb_type = cur_type;
        let Some(Some(coloc)) = self.ref_pic.ref_list[LIST_1].first().copied() else {
            return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST));
        };
        let cm = match self.pm_of(coloc, xy) {
            Some(p) => *p,
            None => return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST)),
        };
        let mut coloc_type = cm.mb_type;
        if coloc_type == MB_TYPE_SKIP {
            // 같은 자리가 P_Skip
            coloc_type |= MB_TYPE_16X16 | MB_TYPE_P0L0 | MB_TYPE_P1L0;
        }
        let sub_mb_type;
        if coloc_type & MB_TYPE_8X8 != 0 && !self.sps.direct_8x8_inference_flag {
            sub_mb_type = SUB_MB_TYPE_4X4 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_8X8 | MB_TYPE_L0 | MB_TYPE_L1;
        } else if !is8x8 && (coloc_type & MB_TYPE_16X16 != 0 || is_intra(coloc_type)) {
            sub_mb_type = SUB_MB_TYPE_8X8 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_16X16 | MB_TYPE_L0 | MB_TYPE_L1;
        } else {
            sub_mb_type = SUB_MB_TYPE_8X8 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_8X8 | MB_TYPE_L0 | MB_TYPE_L1;
        }

        if is_intra(coloc_type) {
            self.dq.coloc_intra = [1; 16];
            return Ok((mb_type, sub_mb_type));
        }
        self.dq.coloc_intra = [0; 16];

        let has_l1 = coloc_type & MB_TYPE_L1 != 0;
        if mb_type & MB_TYPE_16X16 != 0 {
            let mv1 = if has_l1 { cm.mv[LIST_1][0] } else { [0, 0] };
            self.dq.coloc_mv[LIST_0][0] = cm.mv[LIST_0][0];
            self.dq.coloc_mv[LIST_1][0] = mv1;
            self.dq.coloc_ref_index[LIST_0][0] = cm.ref_idx[LIST_0][0];
            self.dq.coloc_ref_index[LIST_1][0] = if has_l1 { cm.ref_idx[LIST_1][0] } else { REF_NOT_IN_LIST };
        } else if !self.sps.direct_8x8_inference_flag {
            self.dq.coloc_mv[LIST_0] = cm.mv[LIST_0];
            self.dq.coloc_ref_index[LIST_0] = cm.ref_idx[LIST_0];
            if has_l1 {
                self.dq.coloc_mv[LIST_1] = cm.mv[LIST_1];
                self.dq.coloc_ref_index[LIST_1] = cm.ref_idx[LIST_1];
            } else {
                // 앞쪽 예측만
                self.dq.coloc_ref_index[LIST_1] = [REF_NOT_IN_LIST; 16];
            }
        } else {
            let n = if has_l1 { 2 } else { 1 };
            for l in 0..n {
                for (dst, srcb) in [(0usize, 0usize), (2, 3), (8, 12), (10, 15)] {
                    let mv = cm.mv[l][srcb];
                    let rf = cm.ref_idx[l][srcb];
                    for k in [dst, dst + 1, dst + 4, dst + 5] {
                        self.dq.coloc_mv[l][k] = mv;
                        self.dq.coloc_ref_index[l][k] = rf;
                    }
                }
            }
            if !has_l1 {
                self.dq.coloc_ref_index[1] = [REF_NOT_IN_LIST; 16];
            }
        }
        Ok((mb_type, sub_mb_type))
    }

    /// 원본 `FillSpatialDirect8x8Mv` (950): 공간 직접 8x8 블록(`idx8` = 4 의 배수) 하나의 mv 를 `PicMb`·`mvd` 에, 인자로 준 캐시가 있으면 캐시에도 채움.
    /// `mv_direct`·`ref_idx` = 원본 `pMvDirect`·`iRef`, `cache_mv`·`cache_mvd` = 원본 `pMotionVector`·`pMvdCache` (`None` = NULL)
    pub fn fill_spatial_direct_8x8_mv(
        &mut self,
        idx8: i32,
        part_count: i32,
        part_w: i32,
        sub_mb_type: u32,
        is_long_ref: bool,
        mv_direct: [[i16; 2]; 2],
        ref_idx: [i8; 2],
        mut cache_mv: Option<&mut [[[i16; 2]; 30]; 2]>,
        mut cache_mvd: Option<&mut [[[i16; 2]; 30]; 2]>,
    ) {
        let Some(ci) = self.cur_pm_idx() else { return };
        let xy = self.dq.mb_xy_index as usize;
        for j in 0..part_count {
            let part_idx = i32::from((idx8 + j * part_w) as i8);
            let (Some(s4), Some(c)) = (scan4(part_idx), cache30(part_idx)) else { return };
            let coloc_idx = s4;
            let sub8 = sub_mb_type & SUB_MB_TYPE_8X8 != 0;
            for l in 0..2 {
                if sub8 {
                    put_mv_2x2(&mut self.pic_mb[ci], l, s4, mv_direct[l]);
                    put_mvd_2x2(&mut self.mbs[xy], l, s4, [0, 0]);
                    if let Some(cm) = cache_mv.as_deref_mut() {
                        put_cache_mv_2x2(&mut cm[l], c, mv_direct[l]);
                    }
                    if let Some(cd) = cache_mvd.as_deref_mut() {
                        put_cache_mv_2x2(&mut cd[l], c, [0, 0]);
                    }
                } else {
                    self.pic_mb[ci].mv[l][s4] = mv_direct[l];
                    self.mbs[xy].mvd[l][s4] = [0, 0];
                    if let Some(cm) = cache_mv.as_deref_mut() {
                        put_cache_mv(&mut cm[l], c, mv_direct[l]);
                    }
                    if let Some(cd) = cache_mvd.as_deref_mut() {
                        put_cache_mv(&mut cd[l], c, [0, 0]);
                    }
                }
            }
            let nz = mv_direct[0] != [0, 0] || mv_direct[1] != [0, 0];
            if nz {
                let cr0 = self.dq.coloc_ref_index[LIST_0][coloc_idx];
                let cr1 = self.dq.coloc_ref_index[LIST_1][coloc_idx];
                let col_zero = 0 == self.dq.coloc_intra[coloc_idx] && !is_long_ref && (cr0 == 0 || (cr0 < 0 && cr1 == 0));
                let mv_list = if cr0 == 0 { LIST_0 } else { LIST_1 };
                let mv = self.dq.coloc_mv[mv_list][coloc_idx];
                if col_zero && ((i32::from(mv[0]) + 1) as u32 <= 2 && (i32::from(mv[1]) + 1) as u32 <= 2) {
                    for l in 0..2 {
                        if ref_idx[l] == 0 {
                            if sub8 {
                                put_mv_2x2(&mut self.pic_mb[ci], l, s4, [0, 0]);
                                put_mvd_2x2(&mut self.mbs[xy], l, s4, [0, 0]);
                                if let Some(cm) = cache_mv.as_deref_mut() {
                                    put_cache_mv_2x2(&mut cm[l], c, [0, 0]);
                                }
                                if let Some(cd) = cache_mvd.as_deref_mut() {
                                    put_cache_mv_2x2(&mut cd[l], c, [0, 0]);
                                }
                            } else {
                                self.pic_mb[ci].mv[l][s4] = [0, 0];
                                self.mbs[xy].mvd[l][s4] = [0, 0];
                                if let Some(cm) = cache_mv.as_deref_mut() {
                                    put_cache_mv(&mut cm[l], c, [0, 0]);
                                }
                                if let Some(cd) = cache_mvd.as_deref_mut() {
                                    put_cache_mv(&mut cd[l], c, [0, 0]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// 시간 직접 mv 비율 (`pSlice->iMvScale[LIST_0][ref]`): 범위 밖 ref 는 0
    fn mv_scale(&self, r: i8) -> i32 {
        if r < 0 {
            return 0;
        }
        i32::from(self.dq.slice.mv_scale[LIST_0].get(r as usize).copied().unwrap_or(0))
    }

    /// 원본 `FillTemporalDirect8x8Mv` (1077): 시간 직접 8x8 블록 하나. `mv_coloc_list` = 원본 `mvColoc` 가 가리키는 `iColocMv` 의 목록 (0 또는 1)
    pub fn fill_temporal_direct_8x8_mv(
        &mut self,
        idx8: i32,
        part_count: i32,
        part_w: i32,
        sub_mb_type: u32,
        ref_idx: [i8; 2],
        mv_coloc_list: usize,
        mut cache_mv: Option<&mut [[[i16; 2]; 30]; 2]>,
        mut cache_mvd: Option<&mut [[[i16; 2]; 30]; 2]>,
    ) {
        let Some(ci) = self.cur_pm_idx() else { return };
        let xy = self.dq.mb_xy_index as usize;
        let mv_list = mv_coloc_list.min(1);
        let mut mv_direct = [[0i16; 2]; 2];
        for j in 0..part_count {
            let part_idx = i32::from((idx8 + j * part_w) as i8);
            let (Some(s4), Some(c)) = (scan4(part_idx), cache30(part_idx)) else { return };
            let coloc_idx = s4;
            let mv = self.dq.coloc_mv[mv_list][coloc_idx];
            let sub8 = sub_mb_type & SUB_MB_TYPE_8X8 != 0;
            // L0
            if 0 == self.dq.coloc_intra[coloc_idx] {
                let sc = self.mv_scale(ref_idx[LIST_0]);
                mv_direct[LIST_0][0] = ((sc * i32::from(mv[0]) + 128) >> 8) as i16;
                mv_direct[LIST_0][1] = ((sc * i32::from(mv[1]) + 128) >> 8) as i16;
            }
            // L0 기록 후, L1 계산 (sub 8x8 은 `g_kuiScan4[iIdx8]` 칸의 intra 로 판단)
            let l1_intra = if sub8 { self.dq.coloc_intra[scan4(idx8).unwrap_or(0)] } else { self.dq.coloc_intra[coloc_idx] };
            for l in 0..2 {
                if l == 1 && 0 == l1_intra {
                    mv_direct[LIST_1][0] = mv_direct[LIST_0][0].wrapping_sub(mv[0]);
                    mv_direct[LIST_1][1] = mv_direct[LIST_0][1].wrapping_sub(mv[1]);
                }
                if sub8 {
                    put_mv_2x2(&mut self.pic_mb[ci], l, s4, mv_direct[l]);
                    put_mvd_2x2(&mut self.mbs[xy], l, s4, [0, 0]);
                    if let Some(cm) = cache_mv.as_deref_mut() {
                        put_cache_mv_2x2(&mut cm[l], c, mv_direct[l]);
                    }
                    if let Some(cd) = cache_mvd.as_deref_mut() {
                        put_cache_mv_2x2(&mut cd[l], c, [0, 0]);
                    }
                } else {
                    self.pic_mb[ci].mv[l][s4] = mv_direct[l];
                    self.mbs[xy].mvd[l][s4] = [0, 0];
                    if let Some(cm) = cache_mv.as_deref_mut() {
                        put_cache_mv(&mut cm[l], c, mv_direct[l]);
                    }
                    if let Some(cd) = cache_mvd.as_deref_mut() {
                        put_cache_mv(&mut cd[l], c, [0, 0]);
                    }
                }
            }
        }
    }

    /// 원본 `PredMvBDirectSpatial` (392): B 공간 직접 모드. 현재 MB 종류를 갱신하고 16x16 이면 mv·ref·direct·mvd 를 모두 기록,
    /// B_Skip/B_Direct_16x16 의 8x8 분할이면 서브 블록 별로 기록. (B_8x8 의 직접 서브 블록은 돌려준 값으로 호출 쪽이 `fill_*` 를 부른다.)
    pub fn pred_mv_b_direct_spatial(&mut self) -> R<DirectOut> {
        let Some(ci) = self.cur_pm_idx() else { return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX)) };
        let xy = self.dq.mb_xy_index as usize;
        let cur_type = self.pic_mb[ci].mb_type;
        let skip_or_direct = is_skip(cur_type) || is_direct(cur_type);
        let (mut mb_type, mut sub_mb_type) = self.get_colocated_mb()?;

        let n = self.nb_info();
        let mut mvp = [[0i16; 2]; 2];
        let mut rf = [0i8; 2];
        for l in 0..LIST_A {
            let f = self.nb_fetch(&n, l);
            let (a, ra) = (f.mv[0], f.refs[0]);
            let (b, rb) = (f.mv[1], f.refs[1]);
            let (mut c, rc) = (f.mv[2], f.refs[2]);
            let (d, rd) = (f.mv[3], f.refs[3]);
            let mut diag = rc;
            if REF_NOT_AVAIL == diag {
                diag = rd;
                c = d;
            }
            let ref_temp = min_positive(rb, diag);
            rf[l] = min_positive(ra, ref_temp);
            if rf[l] >= 0 {
                let match_count = u32::from(ra == rf[l]) + u32::from(rb == rf[l]) + u32::from(diag == rf[l]);
                if match_count == 1 {
                    mvp[l] = if ra == rf[l] {
                        a
                    } else if rb == rf[l] {
                        b
                    } else {
                        c
                    };
                } else {
                    mvp[l] = [median3(i32::from(a[0]), i32::from(b[0]), i32::from(c[0])), median3(i32::from(a[1]), i32::from(b[1]), i32::from(c[1]))];
                }
            } else {
                mvp[l] = [0, 0];
                rf[l] = REF_NOT_IN_LIST;
            }
        }
        if rf[LIST_0] <= REF_NOT_IN_LIST && rf[LIST_1] <= REF_NOT_IN_LIST {
            rf[LIST_0] = 0;
            rf[LIST_1] = 0;
        } else if rf[LIST_1] < 0 {
            mb_type &= !MB_TYPE_L1;
            sub_mb_type &= !MB_TYPE_L1;
        } else if rf[LIST_0] < 0 {
            mb_type &= !MB_TYPE_L0;
            sub_mb_type &= !MB_TYPE_L0;
        }
        self.pic_mb[ci].mb_type = mb_type;

        let is_long_ref = match self.ref_pic.ref_list[LIST_1].first().copied().flatten().and_then(|p| self.pics.get(usize::from(p))) {
            Some(p) => p.is_long_ref,
            None => return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST)),
        };

        if mb_type & MB_TYPE_16X16 != 0 {
            if mvp[0] != [0, 0] || mvp[1] != [0, 0] {
                let d = &self.dq;
                if 0 == d.coloc_intra[0]
                    && !is_long_ref
                    && ((d.coloc_ref_index[LIST_0][0] == 0 && (i32::from(d.coloc_mv[LIST_0][0][0]) + 1) as u32 <= 2 && (i32::from(d.coloc_mv[LIST_0][0][1]) + 1) as u32 <= 2)
                        || (d.coloc_ref_index[LIST_0][0] < 0
                            && d.coloc_ref_index[LIST_1][0] == 0
                            && (i32::from(d.coloc_mv[LIST_1][0][0]) + 1) as u32 <= 2
                            && (i32::from(d.coloc_mv[LIST_1][0][1]) + 1) as u32 <= 2))
                {
                    if 0 >= rf[0] {
                        mvp[LIST_0] = [0, 0];
                    }
                    if 0 >= rf[1] {
                        mvp[LIST_1] = [0, 0];
                    }
                }
            }
            self.update_p16x16_direct();
            for l in 0..LIST_A {
                self.update_p16x16_motion_info(l, rf[l], mvp[l]);
                self.update_p16x16_mvd(l, [0, 0]);
            }
        } else if skip_or_direct {
            let part_count = i32::from(INTER_B_SUB_MB_TYPE_INFO[0].part_count);
            let part_w = i32::from(INTER_B_SUB_MB_TYPE_INFO[0].part_width);
            for i in 0..4usize {
                let idx8 = (i << 2) as i32;
                self.mbs[xy].sub_mb_type[i] = sub_mb_type;
                self.update_8x8_ref_idx(idx8, LIST_0, rf[LIST_0]);
                self.update_8x8_ref_idx(idx8, LIST_1, rf[LIST_1]);
                self.update_p8x8_direct(idx8);
                let (cnt, pw) = if sub_mb_type & SUB_MB_TYPE_4X4 != 0 { (4, 1) } else { (part_count, part_w) };
                self.fill_spatial_direct_8x8_mv(idx8, cnt, pw, sub_mb_type, is_long_ref, mvp, rf, None, None);
            }
        }
        Ok(DirectOut { mv: mvp, ref_idx: rf, sub_mb_type })
    }

    /// 원본 `PredBDirectTemporal` (613): B 시간 직접 모드
    pub fn pred_b_direct_temporal(&mut self) -> R<DirectOut> {
        let Some(ci) = self.cur_pm_idx() else { return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX)) };
        let xy = self.dq.mb_xy_index as usize;
        let cur_type = self.pic_mb[ci].mb_type;
        let skip_or_direct = is_skip(cur_type) || is_direct(cur_type);
        let (mb_type, sub_mb_type) = self.get_colocated_mb()?;
        self.pic_mb[ci].mb_type = mb_type;

        let ref0_count = self.dq.sh.ref_count[LIST_0].min(i32::from(self.ref_pic.ref_count[LIST_0]));
        let mut mvp = [[0i16; 2]; 2];
        let mut rf = [0i8; 2];
        if mb_type & MB_TYPE_16X16 != 0 {
            rf[LIST_0] = 0;
            rf[LIST_1] = 0;
            self.update_p16x16_direct();
            self.update_p16x16_ref_idx(LIST_1, rf[LIST_1]);
            mvp = [[0; 2]; 2];
            if self.dq.coloc_intra[0] != 0 {
                self.update_p16x16_motion_only(LIST_0, mvp[LIST_0]);
                self.update_p16x16_motion_only(LIST_1, mvp[LIST_1]);
                self.update_p16x16_ref_idx(LIST_0, rf[LIST_0]);
            } else {
                rf[LIST_0] = 0;
                let mut mv = self.dq.coloc_mv[LIST_0][0];
                let coloc_ref_l0 = self.dq.coloc_ref_index[LIST_0][0];
                if coloc_ref_l0 >= 0 {
                    rf[LIST_0] = self.map_col_to_list0(coloc_ref_l0, ref0_count);
                } else {
                    mv = self.dq.coloc_mv[LIST_1][0];
                }
                self.update_p16x16_ref_idx(LIST_0, rf[LIST_0]);
                let sc = self.mv_scale(rf[LIST_0]);
                mvp[LIST_0][0] = ((sc * i32::from(mv[0]) + 128) >> 8) as i16;
                mvp[LIST_0][1] = ((sc * i32::from(mv[1]) + 128) >> 8) as i16;
                self.update_p16x16_motion_only(LIST_0, mvp[LIST_0]);
                mvp[LIST_1][0] = mvp[LIST_0][0].wrapping_sub(mv[0]);
                mvp[LIST_1][1] = mvp[LIST_0][1].wrapping_sub(mv[1]);
                self.update_p16x16_motion_only(LIST_1, mvp[LIST_1]);
            }
            self.update_p16x16_mvd(LIST_0, [0, 0]);
            self.update_p16x16_mvd(LIST_1, [0, 0]);
        } else if skip_or_direct {
            let part_count = i32::from(INTER_B_SUB_MB_TYPE_INFO[0].part_count);
            let part_w = i32::from(INTER_B_SUB_MB_TYPE_INFO[0].part_width);
            for i in 0..4usize {
                let idx8 = (i << 2) as i32;
                let s4 = scan4(idx8).unwrap_or(0);
                self.mbs[xy].sub_mb_type[i] = sub_mb_type;
                let mut mv_list = LIST_0;
                rf[LIST_1] = 0;
                self.update_8x8_ref_idx(idx8, LIST_1, rf[LIST_1]);
                if self.dq.coloc_intra[s4] != 0 {
                    rf[LIST_0] = 0;
                    self.update_8x8_ref_idx(idx8, LIST_0, rf[LIST_0]);
                    mvp = [[0; 2]; 2];
                } else {
                    rf[LIST_0] = 0;
                    let coloc_ref_l0 = self.dq.coloc_ref_index[LIST_0][s4];
                    if coloc_ref_l0 >= 0 {
                        rf[LIST_0] = self.map_col_to_list0(coloc_ref_l0, ref0_count);
                    } else {
                        mv_list = LIST_1;
                    }
                    self.update_8x8_ref_idx(idx8, LIST_0, rf[LIST_0]);
                }
                self.update_p8x8_direct(idx8);
                let (cnt, pw) = if sub_mb_type & SUB_MB_TYPE_4X4 != 0 { (4, 1) } else { (part_count, part_w) };
                self.fill_temporal_direct_8x8_mv(idx8, cnt, pw, sub_mb_type, rf, mv_list, None, None);
            }
        }
        Ok(DirectOut { mv: mvp, ref_idx: rf, sub_mb_type })
    }

    /// 현재 슬라이스 방식(`direct_spatial_mv_pred_flag`)에 따라 공간/시간 직접 모드 예측 (원본 `decode_slice.cpp:1453~1465` 등의 분기)
    pub fn pred_direct(&mut self) -> R<DirectOut> {
        if self.dq.sh.direct_spatial_mv_pred_flag != 0 {
            self.pred_mv_b_direct_spatial()
        } else {
            self.pred_b_direct_temporal()
        }
    }

    /// B 직접 모드 한 MB (B_Skip / B_Direct_16x16): `pred_direct` 를 부르고 결과 mv/ref 는 현재 그림 `PicMb` 에 이미 기록되어 있다.
    /// 뼈대 서명 유지용 얇은 껍데기 — 인자 `cache`·`direct_8x8_only` 는 쓰이지 않는다 (원본도 MB 통째 직접은 캐시를 안 건드림).
    /// B_8x8 의 직접 서브 블록은 `pred_direct` + `fill_spatial_direct_8x8_mv`/`fill_temporal_direct_8x8_mv` 를 직접 쓸 것 (CAVLC/CABAC 흐름이 달라서).
    pub fn predict_direct_motion(&mut self, _cache: &mut MbCache, _direct_8x8_only: bool) -> R<()> {
        self.pred_direct().map(|_| ())
    }

    /// 원본 `CreateImplicitWeightTable` (decoder_core.cpp:397): `weighted_bipred_idc == 2` 일 때 현재 슬라이스의 암시 가중치 표 (`self.dq.sh.pred_weight_table`)
    pub fn create_implicit_weight_table(&mut self) {
        if !(self.dq.use_weighted_bipred_idc && self.pps.weighted_bipred_idc == 2) {
            return;
        }
        let poc = self.dq.sh.pic_order_cnt_lsb;
        let l0 = self.ref_pic.ref_list[LIST_0].first().copied().flatten();
        let l1 = self.ref_pic.ref_list[LIST_1].first().copied().flatten();
        if let (Some(a), Some(b)) = (l0, l1)
            && let (Some(pa), Some(pb)) = (self.pics.get(usize::from(a)), self.pics.get(usize::from(b)))
            && self.dq.sh.ref_count[0] == 1
            && self.dq.sh.ref_count[1] == 1
            && i64::from(pa.frame_poc) + i64::from(pb.frame_poc) == 2 * i64::from(poc)
        {
            self.dq.use_weighted_bipred_idc = false;
            return;
        }
        self.dq.sh.pred_weight_table.luma_log2_weight_denom = 5;
        self.dq.sh.pred_weight_table.chroma_log2_weight_denom = 5;
        let c0 = self.dq.sh.ref_count[0].clamp(0, MAX_REF_PIC_COUNT as i32) as usize;
        let c1 = self.dq.sh.ref_count[1].clamp(0, MAX_REF_PIC_COUNT as i32) as usize;
        for r0 in 0..c0 {
            let Some(Some(p0)) = self.ref_pic.ref_list[LIST_0].get(r0).copied() else { continue };
            let Some(pic0) = self.pics.get(usize::from(p0)) else { continue };
            let (poc0, long0) = (pic0.frame_poc, pic0.is_long_ref);
            for r1 in 0..c1 {
                let Some(Some(p1)) = self.ref_pic.ref_list[LIST_1].get(r1).copied() else { continue };
                let Some(pic1) = self.pics.get(usize::from(p1)) else { continue };
                let (poc1, long1) = (pic1.frame_poc, pic1.is_long_ref);
                self.dq.sh.pred_weight_table.implicit_weight[r0][r1] = 32;
                if !long0 && !long1 {
                    let td = clip3(poc1.wrapping_sub(poc0), -128, 127);
                    if td != 0 {
                        let tb = clip3(poc.wrapping_sub(poc0), -128, 127);
                        let tx = (16384 + (td.abs() >> 1)) / td;
                        let dist_scale = (tb * tx + 32) >> 8;
                        if (-64..=128).contains(&dist_scale) {
                            self.dq.sh.pred_weight_table.implicit_weight[r0][r1] = 64 - dist_scale;
                        }
                    }
                }
            }
        }
    }

    /// 원본 `ComputeColocatedTemporalScaling` (decode_slice.cpp:3062): 시간 직접 모드용 `self.dq.slice.mv_scale`. 항상 true
    pub fn compute_colocated_temporal_scaling(&mut self) -> bool {
        if self.dq.sh.direct_spatial_mv_pred_flag == 0 {
            let ref_count = self.dq.sh.ref_count[LIST_0].clamp(0, MAX_DPB_COUNT as i32) as usize;
            let l1 = self.ref_pic.ref_list[LIST_1].first().copied().flatten();
            if let Some(p1) = l1 {
                let poc1 = self.pics.get(usize::from(p1)).map(|p| p.frame_poc).unwrap_or(0);
                for i in 0..ref_count {
                    if let Some(Some(p0)) = self.ref_pic.ref_list[LIST_0].get(i).copied() {
                        let poc0 = self.pics.get(usize::from(p0)).map(|p| p.frame_poc).unwrap_or(0);
                        let poc = self.dq.sh.pic_order_cnt_lsb;
                        let td = clip3(poc1.wrapping_sub(poc0), -128, 127);
                        if td == 0 {
                            self.dq.slice.mv_scale[LIST_0][i] = 1 << 8;
                        } else {
                            let tb = clip3(poc.wrapping_sub(poc0), -128, 127);
                            let tx = (16384 + (td.abs() >> 1)) / td;
                            self.dq.slice.mv_scale[LIST_0][i] = clip3((tb * tx + 32) >> 6, -1024, 1023) as i16;
                        }
                    }
                }
            }
        }
        true
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 인터 복원
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `CheckRefPics` (decode_slice.cpp:56): 이 슬라이스 종류에 필요한 참조 목록(짧은·긴)에 빈 칸이 없는가
    pub fn check_ref_pics(&self) -> bool {
        let list_count = if self.slice_type == B_SLICE { 2 } else { 1 };
        for list in 0..list_count {
            let sc = (usize::from(self.ref_pic.short_ref_count[list])).min(MAX_DPB_COUNT);
            if self.ref_pic.short_ref_list[list][..sc].iter().any(|p| p.is_none()) {
                return false;
            }
            let lc = (usize::from(self.ref_pic.long_ref_count[list])).min(MAX_DPB_COUNT);
            if self.ref_pic.long_ref_list[list][..lc].iter().any(|p| p.is_none()) {
                return false;
            }
        }
        true
    }

    /// 현재 MB 복원 자리와 범위 확인
    fn mb_geom(&self) -> R<MbGeom> {
        let dec = self.dq.dec.ok_or(ERR_RECON)? as usize;
        let pic = self.pics.get(dec).ok_or(ERR_RECON)?;
        let pm_idx = self.cur_pm_idx().ok_or(ERR_RECON)?;
        let xy = self.dq.mb_xy_index as usize;
        let (mb_x, mb_y) = (self.dq.mb_x, self.dq.mb_y);
        if mb_x < 0 || mb_y < 0 || pic.linesize[0] < 0 || pic.linesize[1] < 0 {
            return Err(ERR_RECON);
        }
        let (ys, cs) = (pic.linesize[0] as usize, pic.linesize[1] as usize);
        let (mx, my) = (mb_x as usize, mb_y as usize);
        let y_off = pic.data_off[0] + (my * ys + mx) * 16;
        let c_off = [pic.data_off[1] + (my * cs + mx) * 8, pic.data_off[2] + (my * cs + mx) * 8];
        if y_off + 15 * ys + 16 > self.pix.len() || c_off[0] + 7 * cs + 8 > self.pix.len() || c_off[1] + 7 * cs + 8 > self.pix.len() {
            return Err(ERR_RECON);
        }
        Ok(MbGeom { xy, mb_x, mb_y, pm_idx, y_off, c_off, y_stride: ys, c_stride: cs })
    }

    /// 현재 그림 MB 자리 → 임시 버퍼 (원본은 그림에 바로 쓰므로 안 덮어쓴 곳은 이전 내용이 남게)
    fn load_pred(&mut self, g: &MbGeom) {
        for r in 0..16 {
            let s = g.y_off + r * g.y_stride;
            self.inter.pred_y[r * 16..r * 16 + 16].copy_from_slice(&self.pix[s..s + 16]);
        }
        for r in 0..8 {
            let s = g.c_off[0] + r * g.c_stride;
            self.inter.pred_cb[r * 8..r * 8 + 8].copy_from_slice(&self.pix[s..s + 8]);
            let s = g.c_off[1] + r * g.c_stride;
            self.inter.pred_cr[r * 8..r * 8 + 8].copy_from_slice(&self.pix[s..s + 8]);
        }
    }

    /// 임시 버퍼 → 현재 그림 MB 자리
    fn store_pred(&mut self, g: &MbGeom) {
        for r in 0..16 {
            let s = g.y_off + r * g.y_stride;
            self.pix[s..s + 16].copy_from_slice(&self.inter.pred_y[r * 16..r * 16 + 16]);
        }
        for r in 0..8 {
            let s = g.c_off[0] + r * g.c_stride;
            self.pix[s..s + 8].copy_from_slice(&self.inter.pred_cb[r * 8..r * 8 + 8]);
            let s = g.c_off[1] + r * g.c_stride;
            self.pix[s..s + 8].copy_from_slice(&self.inter.pred_cr[r * 8..r * 8 + 8]);
        }
    }

    /// 원본 `GetRefPic` (rec_mb.cpp:217): 참조 번호 → 참조 그림 면 위치. 없으면 `ERR_INFO_REFERENCE_PIC_LOST`
    fn get_ref_pic(&self, ref_idx: i8, list: usize) -> R<McSrc> {
        let lost = generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST);
        if ref_idx >= 0
            && list < LIST_A
            && let Some(Some(p)) = self.ref_pic.ref_list[list].get(ref_idx as usize).copied()
            && let Some(pic) = self.pics.get(usize::from(p))
        {
            return Ok(McSrc { data_off: pic.data_off, linesize: pic.linesize });
        }
        Err(lost)
    }

    /// `BaseMC` 한 번: `which` 0 = `pred_*`, 1 = `tmp_*` 에. `dy`·`dc` = 임시 버퍼 안 휘도·색차 시작 위치
    fn mc_blk(&mut self, which: usize, src: &McSrc, x: i32, y: i32, mv: [i16; 2], w: i32, h: i32, dy: usize, dc: usize) -> R<()> {
        let mw = if self.dq.sh.mb_width > 0 { self.dq.sh.mb_width } else { self.dq.mb_width };
        let mh = if self.dq.sh.mb_height > 0 { self.dq.sh.mb_height } else { self.dq.mb_height };
        let (pw, ph) = (mw.wrapping_shl(4), mh.wrapping_shl(4));
        let it = &mut self.inter;
        let mut dst = if which == 0 {
            McDst { y: &mut it.pred_y, u: &mut it.pred_cb, v: &mut it.pred_cr, y_off: dy, c_off: dc, y_stride: 16, c_stride: 8 }
        } else {
            McDst { y: &mut it.tmp_y, u: &mut it.tmp_cb, v: &mut it.tmp_cr, y_off: dy, c_off: dc, y_stride: 16, c_stride: 8 }
        };
        if base_mc(self.pix, src, pw, ph, x, y, mv, w, h, &mut dst) {
            Ok(())
        } else {
            Err(ERR_RECON)
        }
    }

    /// 원본 `WeightPrediction` (rec_mb.cpp:303): `pred_*` 의 블록 하나에 명시 가중
    fn weight_pred(&mut self, list: usize, ref_idx: i32, w: i32, h: i32, dy: usize, dc: usize) {
        let t = &self.dq.sh.pred_weight_table;
        let it = &mut self.inter;
        if list >= LIST_A {
            return;
        }
        let pl = &t.pred_list[list];
        let ri = ref_idx as usize;
        let (Some(&wl), Some(&ol)) = (pl.luma_weight.get(ri), pl.luma_offset.get(ri)) else { return };
        weight_uni(&mut it.pred_y, dy, 16, w, h, t.luma_log2_weight_denom as i32, wl, ol);
        let denom = t.chroma_log2_weight_denom as i32;
        let (Some(cw), Some(co)) = (pl.chroma_weight.get(ri), pl.chroma_offset.get(ri)) else { return };
        weight_uni(&mut it.pred_cb, dc, 8, w >> 1, h >> 1, denom, cw[0], co[0]);
        weight_uni(&mut it.pred_cr, dc, 8, w >> 1, h >> 1, denom, cw[1], co[1]);
    }

    /// 원본 `BiWeightPrediction` (373): `pred_*` 와 `tmp_*` 의 같은 위치 블록을 가중 평균해 `pred_*` 에
    fn bi_weight_pred(&mut self, ref0: i32, ref1: i32, is_idc1: bool, w: i32, h: i32, dy: usize, dc: usize) {
        let t = &self.dq.sh.pred_weight_table;
        let it = &mut self.inter;
        let (r0, r1) = (ref0 as usize, ref1 as usize);
        let denom = t.luma_log2_weight_denom as i32;
        let (mut w1, mut o1, mut w2, mut o2);
        if is_idc1 {
            let (l0, l1) = (&t.pred_list[LIST_0], &t.pred_list[LIST_1]);
            let (Some(&a), Some(&b), Some(&c), Some(&d)) = (l0.luma_weight.get(r0), l0.luma_offset.get(r0), l1.luma_weight.get(r1), l1.luma_offset.get(r1)) else { return };
            (w1, o1, w2, o2) = (a, b, c, d);
        } else {
            let Some(&iw) = t.implicit_weight.get(r0).and_then(|row| row.get(r1)) else { return };
            w1 = iw;
            w2 = 64 - w1;
            (o1, o2) = (0, 0);
        }
        weight_bi(&mut it.pred_y, dy, &it.tmp_y, dy, 16, w, h, denom, w1, w2, (o1.wrapping_add(o2).wrapping_add(1)) >> 1);
        let cdenom = t.chroma_log2_weight_denom as i32;
        for k in 0..2 {
            if is_idc1 {
                let (l0, l1) = (&t.pred_list[LIST_0], &t.pred_list[LIST_1]);
                let (Some(a), Some(b)) = (l0.chroma_weight.get(r0), l1.chroma_weight.get(r1)) else { return };
                let (Some(c), Some(d)) = (l0.chroma_offset.get(r0), l1.chroma_offset.get(r1)) else { return };
                (w1, w2, o1, o2) = (a[k], b[k], c[k], d[k]);
            }
            let off = (o1.wrapping_add(o2).wrapping_add(1)) >> 1;
            if k == 0 {
                weight_bi(&mut it.pred_cb, dc, &it.tmp_cb, dc, 8, w >> 1, h >> 1, cdenom, w1, w2, off);
            } else {
                weight_bi(&mut it.pred_cr, dc, &it.tmp_cr, dc, 8, w >> 1, h >> 1, cdenom, w1, w2, off);
            }
        }
    }

    /// 원본 `BiPrediction` (434): 가중 없는 양방향 평균
    fn bi_pred(&mut self, w: i32, h: i32, dy: usize, dc: usize) {
        let it = &mut self.inter;
        weight_avg(&mut it.pred_y, &it.tmp_y, dy, 16, w, h);
        weight_avg(&mut it.pred_cb, &it.tmp_cb, dc, 8, w >> 1, h >> 1);
        weight_avg(&mut it.pred_cr, &it.tmp_cr, dc, 8, w >> 1, h >> 1);
    }

    /// 원본 `GetInterPred` (rec_mb.cpp:471, P 슬라이스): 현재 MB 의 예측을 만들어 현재 그림 (MB 자리)에 쓴다.
    /// 참조 그림이 비면 `ERR_INFO_REFERENCE_PIC_LOST` 를 돌려준다 (`WELS_B_MB_REC_VERIFY`).
    pub fn get_inter_pred(&mut self) -> R<()> {
        let g = self.mb_geom()?;
        self.load_pred(&g);
        let r = self.get_inter_pred_body(&g);
        self.store_pred(&g);
        r
    }

    fn get_inter_pred_body(&mut self, g: &MbGeom) -> R<()> {
        let pm = self.pic_mb[g.pm_idx];
        let mb_type = pm.mb_type;
        let (ox, oy) = (g.mb_x << 4, g.mb_y << 4);
        let wp = self.dq.use_weight_prediction_flag;
        match mb_type {
            MB_TYPE_SKIP | MB_TYPE_16X16 => {
                let mv = pm.mv[0][0];
                let r = pm.ref_idx[0][0];
                let s = self.get_ref_pic(r, LIST_0)?;
                self.mc_blk(0, &s, ox, oy, mv, 16, 16, 0, 0)?;
                if wp {
                    self.weight_pred(LIST_0, i32::from(r), 16, 16, 0, 0);
                }
            }
            MB_TYPE_16X8 => {
                for (i, idx) in [0usize, 8].into_iter().enumerate() {
                    let mv = pm.mv[0][idx];
                    let r = pm.ref_idx[0][idx];
                    let s = self.get_ref_pic(r, LIST_0)?;
                    let (dy, dc) = (i * 128, i * 32);
                    self.mc_blk(0, &s, ox, oy + (i as i32) * 8, mv, 16, 8, dy, dc)?;
                    if wp {
                        self.weight_pred(LIST_0, i32::from(r), 16, 8, dy, dc);
                    }
                }
            }
            MB_TYPE_8X16 => {
                for (i, idx) in [0usize, 2].into_iter().enumerate() {
                    let mv = pm.mv[0][idx];
                    let r = pm.ref_idx[0][idx];
                    let s = self.get_ref_pic(r, LIST_0)?;
                    let (dy, dc) = (i * 8, i * 4);
                    self.mc_blk(0, &s, ox + (i as i32) * 8, oy, mv, 8, 16, dy, dc)?;
                    if wp {
                        self.weight_pred(LIST_0, i32::from(r), 8, 16, dy, dc);
                    }
                }
            }
            MB_TYPE_8X8 | MB_TYPE_8X8_REF0 => {
                for i in 0..4usize {
                    let sub = self.mbs[g.xy].sub_mb_type[i];
                    let (bx, by) = ((i & 1) * 8, (i >> 1) * 8);
                    let (x0, y0) = (ox + bx as i32, oy + by as i32);
                    let iidx = ((i >> 1) << 3) + ((i & 1) << 1);
                    let r = pm.ref_idx[0][iidx];
                    let s = self.get_ref_pic(r, LIST_0)?;
                    let (dy0, dc0) = (by * 16 + bx, (by >> 1) * 8 + (bx >> 1));
                    match sub {
                        SUB_MB_TYPE_8X8 => {
                            self.mc_blk(0, &s, x0, y0, pm.mv[0][iidx], 8, 8, dy0, dc0)?;
                            if wp {
                                self.weight_pred(LIST_0, i32::from(r), 8, 8, dy0, dc0);
                            }
                        }
                        SUB_MB_TYPE_8X4 => {
                            self.mc_blk(0, &s, x0, y0, pm.mv[0][iidx], 8, 4, dy0, dc0)?;
                            if wp {
                                self.weight_pred(LIST_0, i32::from(r), 8, 4, dy0, dc0);
                            }
                            let (dy1, dc1) = (dy0 + 4 * 16, dc0 + 2 * 8);
                            self.mc_blk(0, &s, x0, y0 + 4, pm.mv[0][iidx + 4], 8, 4, dy1, dc1)?;
                            if wp {
                                self.weight_pred(LIST_0, i32::from(r), 8, 4, dy1, dc1);
                            }
                        }
                        SUB_MB_TYPE_4X8 => {
                            self.mc_blk(0, &s, x0, y0, pm.mv[0][iidx], 4, 8, dy0, dc0)?;
                            if wp {
                                self.weight_pred(LIST_0, i32::from(r), 4, 8, dy0, dc0);
                            }
                            let (dy1, dc1) = (dy0 + 4, dc0 + 2);
                            self.mc_blk(0, &s, x0 + 4, y0, pm.mv[0][iidx + 1], 4, 8, dy1, dc1)?;
                            if wp {
                                self.weight_pred(LIST_0, i32::from(r), 4, 8, dy1, dc1);
                            }
                        }
                        SUB_MB_TYPE_4X4 => {
                            for j in 0..4usize {
                                let jidx = ((j >> 1) << 2) + (j & 1);
                                let (b4x, b4y) = ((j & 1) * 4, (j >> 1) * 4);
                                let (dy, dc) = (dy0 + b4x + b4y * 16, dc0 + (b4x >> 1) + (b4y >> 1) * 8);
                                self.mc_blk(0, &s, x0 + b4x as i32, y0 + b4y as i32, pm.mv[0][iidx + jidx], 4, 4, dy, dc)?;
                                if wp {
                                    self.weight_pred(LIST_0, i32::from(r), 4, 4, dy, dc);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 원본 `GetInterBPred` (rec_mb.cpp:675, B 슬라이스)
    pub fn get_inter_b_pred(&mut self) -> R<()> {
        let g = self.mb_geom()?;
        self.load_pred(&g);
        let r = self.get_inter_b_pred_body(&g);
        self.store_pred(&g);
        r
    }

    fn get_inter_b_pred_body(&mut self, g: &MbGeom) -> R<()> {
        let pm = self.pic_mb[g.pm_idx];
        let t = pm.mb_type;
        let (ox, oy) = (g.mb_x << 4, g.mb_y << 4);
        let is1 = self.pps.weighted_bipred_idc == 1;
        let wbi = self.dq.use_weighted_bipred_idc;
        if t & MB_TYPE_16X16 != 0 {
            if t & MB_TYPE_L0 != 0 && t & MB_TYPE_L1 != 0 {
                let r0 = pm.ref_idx[LIST_0][0];
                let s0 = self.get_ref_pic(r0, LIST_0)?;
                self.mc_blk(0, &s0, ox, oy, pm.mv[LIST_0][0], 16, 16, 0, 0)?;
                let r1 = pm.ref_idx[LIST_1][0];
                let s1 = self.get_ref_pic(r1, LIST_1)?;
                self.mc_blk(1, &s1, ox, oy, pm.mv[LIST_1][0], 16, 16, 0, 0)?;
                if wbi {
                    self.bi_weight_pred(i32::from(r0), i32::from(r1), is1, 16, 16, 0, 0);
                } else {
                    self.bi_pred(16, 16, 0, 0);
                }
            } else {
                let list = if t & MB_TYPE_P0L0 != 0 { LIST_0 } else { LIST_1 };
                let r = pm.ref_idx[list][0];
                let s = self.get_ref_pic(r, list)?;
                self.mc_blk(0, &s, ox, oy, pm.mv[list][0], 16, 16, 0, 0)?;
                if is1 {
                    self.weight_pred(list, i32::from(r), 16, 16, 0, 0);
                }
            }
        } else if t & MB_TYPE_16X8 != 0 {
            for i in 0..2usize {
                let part_idx = i << 3;
                let mut list_count = 0;
                let mut last_list = LIST_0;
                let (dy, dc) = (i * 128, i * 32);
                for list in LIST_0..LIST_A {
                    if is_dir(t, i, list) {
                        let which = if list_count == 0 { 0 } else { 1 };
                        last_list = list;
                        let r = pm.ref_idx[list][part_idx];
                        let s = self.get_ref_pic(r, list)?;
                        self.mc_blk(which, &s, ox, oy + part_idx as i32, pm.mv[list][part_idx], 16, 8, dy, dc)?;
                        list_count += 1;
                    }
                }
                if list_count == 2 {
                    let (r0, r1) = (pm.ref_idx[LIST_0][part_idx], pm.ref_idx[LIST_1][part_idx]);
                    if wbi {
                        self.bi_weight_pred(i32::from(r0), i32::from(r1), is1, 16, 8, dy, dc);
                    } else {
                        self.bi_pred(16, 8, dy, dc);
                    }
                } else if list_count == 1 && is1 {
                    self.weight_pred(last_list, i32::from(pm.ref_idx[last_list][part_idx]), 16, 8, dy, dc);
                }
            }
        } else if t & MB_TYPE_8X16 != 0 {
            for i in 0..2usize {
                let part_idx = i << 1;
                let mut list_count = 0;
                let mut last_list = LIST_0;
                let (dy, dc) = (i * 8, i * 4);
                for list in LIST_0..LIST_A {
                    if is_dir(t, i, list) {
                        let which = if list_count == 0 { 0 } else { 1 };
                        last_list = list;
                        let r = pm.ref_idx[list][part_idx];
                        let s = self.get_ref_pic(r, list)?;
                        self.mc_blk(which, &s, ox + (i as i32) * 8, oy, pm.mv[list][part_idx], 8, 16, dy, dc)?;
                        list_count += 1;
                    }
                }
                if list_count == 2 {
                    let (r0, r1) = (pm.ref_idx[LIST_0][part_idx], pm.ref_idx[LIST_1][part_idx]);
                    if wbi {
                        self.bi_weight_pred(i32::from(r0), i32::from(r1), is1, 8, 16, dy, dc);
                    } else {
                        self.bi_pred(8, 16, dy, dc);
                    }
                } else if list_count == 1 && is1 {
                    self.weight_pred(last_list, i32::from(pm.ref_idx[last_list][part_idx]), 8, 16, dy, dc);
                }
            }
        } else if t & MB_TYPE_8X8 != 0 {
            for i in 0..4usize {
                self.get_inter_b_sub8x8(g, &pm, i, is1, wbi)?;
            }
        }
        Ok(())
    }

    /// B 슬라이스 8x8 분할의 서브 블록 하나 (`GetInterBPred` 839~1057)
    fn get_inter_b_sub8x8(&mut self, g: &MbGeom, pm: &PicMb, i: usize, is1: bool, wbi: bool) -> R<()> {
        let (ox, oy) = (g.mb_x << 4, g.mb_y << 4);
        let sub = self.mbs[g.xy].sub_mb_type[i];
        let (bx, by) = ((i & 1) * 8, (i >> 1) * 8);
        let (x0, y0) = (ox + bx as i32, oy + by as i32);
        let iidx = ((i >> 1) << 3) + ((i & 1) << 1);
        let (dy0, dc0) = (by * 16 + bx, (by >> 1) * 8 + (bx >> 1));
        let bi = sub & MB_TYPE_L0 != 0 && sub & MB_TYPE_L1 != 0;
        let list = if sub & MB_TYPE_L0 != 0 { LIST_0 } else { LIST_1 };
        let (s0, s1, r0, r1) = if bi {
            let r0 = pm.ref_idx[LIST_0][iidx];
            let s0 = self.get_ref_pic(r0, LIST_0)?;
            let r1 = pm.ref_idx[LIST_1][iidx];
            let s1 = self.get_ref_pic(r1, LIST_1)?;
            (s0, s1, r0, r1)
        } else {
            let s0 = self.get_ref_pic(pm.ref_idx[list][iidx], list)?;
            (s0, McSrc::default(), 0i8, 0i8)
        };
        let r_single = pm.ref_idx[list][iidx];

        if sub & SUB_MB_TYPE_8X8 != 0 {
            if bi {
                self.mc_blk(0, &s0, x0, y0, pm.mv[LIST_0][iidx], 8, 8, dy0, dc0)?;
                self.mc_blk(1, &s1, x0, y0, pm.mv[LIST_1][iidx], 8, 8, dy0, dc0)?;
                self.bi_or_avg(wbi, is1, r0, r1, 8, 8, dy0, dc0);
            } else {
                self.mc_blk(0, &s0, x0, y0, pm.mv[list][iidx], 8, 8, dy0, dc0)?;
                if is1 {
                    self.weight_pred(list, i32::from(r_single), 8, 8, dy0, dc0);
                }
            }
        } else if sub & SUB_MB_TYPE_8X4 != 0 {
            if bi {
                for k in 0..2usize {
                    let (dy, dc) = (dy0 + k * 4 * 16, dc0 + k * 2 * 8);
                    self.mc_blk(0, &s0, x0, y0 + (k as i32) * 4, pm.mv[LIST_0][iidx + 4 * k], 8, 4, dy, dc)?;
                    self.mc_blk(1, &s1, x0, y0 + (k as i32) * 4, pm.mv[LIST_1][iidx + 4 * k], 8, 4, dy, dc)?;
                    self.bi_or_avg(wbi, is1, r0, r1, 8, 4, dy, dc);
                }
            } else {
                self.mc_blk(0, &s0, x0, y0, pm.mv[list][iidx], 8, 4, dy0, dc0)?;
                let (dy1, dc1) = (dy0 + 4 * 16, dc0 + 2 * 8);
                self.mc_blk(0, &s0, x0, y0 + 4, pm.mv[list][iidx + 4], 8, 4, dy1, dc1)?;
                if is1 {
                    // 원본: 두 번째 파티션에만 가중 (rec_mb.cpp:947)
                    self.weight_pred(list, i32::from(r_single), 8, 4, dy1, dc1);
                }
            }
        } else if sub & SUB_MB_TYPE_4X8 != 0 {
            if bi {
                for k in 0..2usize {
                    let (dy, dc) = (dy0 + k * 4, dc0 + k * 2);
                    self.mc_blk(0, &s0, x0 + (k as i32) * 4, y0, pm.mv[LIST_0][iidx + k], 4, 8, dy, dc)?;
                    self.mc_blk(1, &s1, x0 + (k as i32) * 4, y0, pm.mv[LIST_1][iidx + k], 4, 8, dy, dc)?;
                    self.bi_or_avg(wbi, is1, r0, r1, 4, 8, dy, dc);
                }
            } else {
                self.mc_blk(0, &s0, x0, y0, pm.mv[list][iidx], 4, 8, dy0, dc0)?;
                let (dy1, dc1) = (dy0 + 4, dc0 + 2);
                self.mc_blk(0, &s0, x0 + 4, y0, pm.mv[list][iidx + 1], 4, 8, dy1, dc1)?;
                if is1 {
                    // 원본: 두 번째 파티션에만 가중 (rec_mb.cpp:997)
                    self.weight_pred(list, i32::from(r_single), 4, 8, dy1, dc1);
                }
            }
        } else if sub & SUB_MB_TYPE_4X4 != 0 {
            for j in 0..4usize {
                let jidx = ((j >> 1) << 2) + (j & 1);
                let (b4x, b4y) = ((j & 1) * 4, (j >> 1) * 4);
                let (dy, dc) = (dy0 + b4x + b4y * 16, dc0 + (b4x >> 1) + (b4y >> 1) * 8);
                let (x, y) = (x0 + b4x as i32, y0 + b4y as i32);
                if bi {
                    self.mc_blk(0, &s0, x, y, pm.mv[LIST_0][iidx + jidx], 4, 4, dy, dc)?;
                    self.mc_blk(1, &s1, x, y, pm.mv[LIST_1][iidx + jidx], 4, 4, dy, dc)?;
                    self.bi_or_avg(wbi, is1, r0, r1, 4, 4, dy, dc);
                } else {
                    self.mc_blk(0, &s0, x, y, pm.mv[list][iidx + jidx], 4, 4, dy, dc)?;
                    if is1 {
                        self.weight_pred(list, i32::from(r_single), 4, 4, dy, dc);
                    }
                }
            }
        }
        Ok(())
    }

    /// `bUseWeightedBiPredIdc ? BiWeightPrediction : BiPrediction`
    fn bi_or_avg(&mut self, wbi: bool, is1: bool, r0: i8, r1: i8, w: i32, h: i32, dy: usize, dc: usize) {
        if wbi {
            self.bi_weight_pred(i32::from(r0), i32::from(r1), is1, w, h, dy, dc);
        } else {
            self.bi_pred(w, h, dy, dc);
        }
    }

    /// 원본 `WelsMbInterSampleConstruction` (decode_slice.cpp:177): 잔차 IDCT 를 예측(현재 그림 MB 자리)에 더한다
    fn inter_sample_construction(&mut self, g: &MbGeom) {
        let nzc = self.mbs[g.xy].nzc;
        let t8 = self.mbs[g.xy].transform_size_8x8_flag;
        let cbase = g.xy * MB_COEFF_LIST_SIZE;
        if cbase + MB_COEFF_LIST_SIZE > self.coef.len() {
            return;
        }
        let (ys, cs) = (g.y_stride, g.c_stride);
        let coef = &mut self.coef[cbase..cbase + MB_COEFF_LIST_SIZE];
        let pix = &mut *self.pix;
        if t8 {
            for i in 0..4usize {
                let idx = usize::from(MB_COUNT_SCAN4_IDX[i << 2]);
                if nzc[idx] != 0 || nzc[idx + 1] != 0 || nzc[idx + 4] != 0 || nzc[idx + 5] != 0 {
                    let off = ((idx >> 2) << 2) * ys + ((idx % 4) << 2);
                    idct_res_add_pred8x8(pix, g.y_off + off, ys, &mut coef[i << 6..]);
                }
            }
        } else {
            idct_four_res_add_pred(pix, g.y_off, ys, &mut coef[0..], &nzc[0..]);
            idct_four_res_add_pred(pix, g.y_off + 8, ys, &mut coef[64..], &nzc[2..]);
            idct_four_res_add_pred(pix, g.y_off + 8 * ys, ys, &mut coef[128..], &nzc[8..]);
            idct_four_res_add_pred(pix, g.y_off + 8 * ys + 8, ys, &mut coef[192..], &nzc[10..]);
        }
        idct_four_res_add_pred(pix, g.c_off[0], cs, &mut coef[256..], &nzc[16..]);
        idct_four_res_add_pred(pix, g.c_off[1], cs, &mut coef[320..], &nzc[18..]);
    }

    /// 원본 `WelsMbInterConstruction` (decode_slice.cpp:210) = 예측(`get_inter*_pred`) + `WelsMbInterSampleConstruction` (잔차 IDCT 더하기) + `WelsNonZeroCount_c`
    /// (nzc 를 모두 0/1 로). 예측이 오류면 그 오류를 그대로 돌려주고 잔차는 더하지 않는다.
    pub fn mb_inter_construction(&mut self) -> R<()> {
        let g = self.mb_geom()?;
        if self.slice_type == P_SLICE {
            self.get_inter_pred()?;
        } else {
            self.get_inter_b_pred()?;
        }
        self.inter_sample_construction(&g);
        for v in self.mbs[g.xy].nzc.iter_mut() {
            *v = i8::from(*v != 0);
        }
        Ok(())
    }

    /// 원본 `WelsMbInterPrediction` (decode_slice.cpp:304): 예측만 (`cbp == 0` 인 인터 MB 용; `check_ref_pics` 는 호출 쪽이 먼저 부른다)
    pub fn mb_inter_prediction(&mut self) -> R<()> {
        if self.slice_type == P_SLICE {
            self.get_inter_pred()
        } else {
            self.get_inter_b_pred()
        }
    }
}

/// 원본 `BiPrediction` 의 한 면: `(a + b + 1) >> 1` 을 `a` 에 (클립은 항상 범위 안)
fn weight_avg(a: &mut [u8], b: &[u8], off: usize, stride: usize, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    if off + (h - 1) * stride + w > a.len() || off + (h - 1) * stride + w > b.len() {
        return;
    }
    for i in 0..h {
        for j in 0..w {
            let ix = off + i * stride + j;
            a[ix] = ((i32::from(a[ix]) + i32::from(b[ix]) + 1) >> 1) as u8;
        }
    }
}


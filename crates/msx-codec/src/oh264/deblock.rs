// made in Kim.T.W. 수정일 : 2026-11-28
//! 루프 필터(디블로킹)와 참조 그림 둘레 늘이기 — 원본 C 판과 비트까지 같게 옮김.
//!
//! 원본 (9.0.23 `third_party/openh264`):
//! - `decoder/core/src/deblocking.cpp`: 경계 세기 `DeblockingBSInsideMBAvsbase`(215)·`…8x8`(243)·`DeblockingBSInsideMBNormal`(259)·
//!   `DeblockingBSliceBSInsideMBNormal`(346)·`DeblockingBsMarginalMBAvcbase`(451)·`DeblockingBSliceBsMarginalMBAvcbase`(544)·`DeblockingAvailableNoInterlayer`(671),
//!   가장자리 필터 `FilteringEdgeLuma{H,V,IntraH,IntraV}`(688~748)·`FilteringEdgeChroma{H,V,IntraH,IntraV}`(749~882),
//!   MB 구동 `DeblockingInterMb`(885)·`FilteringEdgeLumaHV`(974)·`FilteringEdgeChromaHV`(1035)·`DeblockingIntraMb`(1129)·`WelsDeblockingMb`(1134),
//!   슬라이스 구동 `WelsDeblockingFilterSlice`(1215), alpha/beta/tc0 표(144~180), `g_kuiTableBIdx`·`g_kuiTableB8x8Idx`(182~205).
//! - `common/src/deblocking_common.cpp`: `DeblockLumaLt4_c`(5)·`DeblockLumaEq4_c`(39)·`DeblockChromaLt4_c`·`Eq4_c` 와 `…2_c`(한 면 판).
//! - `common/src/expand_pic.cpp`: `ExpandPictureLuma_c`·`ExpandPictureChroma_c`·`ExpandReferencingPicture`(388).
//!
//! 구성: (1) 순수 필터 층(화소 면 + 오프셋 + stride), (2) 경계 세기·MB·슬라이스 층 [`deblock_slice`] (`Dec` 와 무관, 단독 시험 가능),
//! (3) `Dec` 연결 [`Dec::deblocking_filter_slice`]·[`Dec::expand_referencing_picture`].
//!
//! 읽는 값 (원본 필드 → 여기): `pDec->pMbType/pMv/pRefIndex` = `PicMb`(그림별), `pCurDqLayer->pNzc/pTransformSize8x8Flag/pLumaQp/pChromaQp/pSliceIdc` = `MbInfo`.
//! **`MbInfo::nzc` 는 원본 `pNzc` (래스터 4x4 순서)** 이며 비영 여부와 `|` 조합만 쓴다. 원본은 스레드 수 1 이면 인터 MB 복원 뒤 `WelsNonZeroCount_c` 로
//! 0/1 로 맞추는데(decode_slice.cpp:241) 그건 복원 담당 몫이다 — 여기는 받은 값 그대로 원본 연산(`<<1` 포함)을 한다.
#![allow(clippy::too_many_arguments, clippy::needless_range_loop)]

use super::errors::*;
use super::tables::MB_COUNT_SCAN4_IDX;
use super::types::*;

/// deblock 전용 상태 (지금은 없음 — 필터는 값만 쓴다)
#[derive(Clone, Copy, Default)]
pub struct DeblockState {}

const LEFT_FLAG_MASK: u32 = 0x01;
const TOP_FLAG_MASK: u32 = 0x02;
/// 원본 `g_kuiAlphaTable[52 + 24]` (deblocking.cpp:144). 색인 = indexA + 12
const ALPHA_TABLE: [u8; 76] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13,
    15, 17, 20, 22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127,
    144, 162, 182, 203, 226, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
];
/// 원본 `g_kiBetaTable[52 + 24]` (155). 색인 = (qp + betaOffset) + 12
const BETA_TABLE: [i8; 76] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4,
    6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15,
    15, 16, 16, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18,
];
/// 원본 `g_kiTc0Table[52 + 24][4]` (166). 색인 = indexA + 12
const TC0_TABLE: [[i8; 4]; 76] = [
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 1, 1],
    [-1, 0, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 2, 3],
    [-1, 1, 2, 3],
    [-1, 2, 2, 3],
    [-1, 2, 2, 4],
    [-1, 2, 3, 4],
    [-1, 2, 3, 4],
    [-1, 3, 3, 5],
    [-1, 3, 4, 6],
    [-1, 3, 4, 6],
    [-1, 4, 5, 7],
    [-1, 4, 5, 8],
    [-1, 4, 6, 9],
    [-1, 5, 7, 10],
    [-1, 6, 8, 11],
    [-1, 6, 8, 13],
    [-1, 7, 10, 14],
    [-1, 8, 11, 16],
    [-1, 9, 12, 18],
    [-1, 10, 13, 20],
    [-1, 11, 15, 23],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
    [-1, 13, 17, 25],
];

/// 원본 `g_kuiTableBIdx[2][8]` (deblocking.cpp:182): [경계 방향][현재 MB 4칸 | 이웃 MB 4칸] (래스터 4x4 번호)
const TABLE_B_IDX: [[u8; 8]; 2] = [[0, 4, 8, 12, 3, 7, 11, 15], [0, 1, 2, 3, 12, 13, 14, 15]];
/// 원본 `g_kuiTableB8x8Idx[2][16]` (deblocking.cpp:194): [경계 방향][현재 MB 8칸 | 이웃 MB 8칸]
const TABLE_B8X8_IDX: [[u8; 16]; 2] = [[0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15], [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15]];

// ---------------------------------------------------------------------------------------------------------------------
// 순수 필터 층 — 원본 deblocking_common.cpp
// ---------------------------------------------------------------------------------------------------------------------

// 필터 몸통은 `msx_simd::h264` 로 옮겼다(구조조정 P6): 스칼라 기준 판 `msx_simd::h264::scalar` 는 여기 있던 원본 이식 글자 그대로이고,
// SSE2 판은 그와 비트까지 같다(그 크레이트의 시험). 아래 이름·인자·뜻(면 밖이면 아무것도 안 함 포함)은 그대로.

/// 원본 `DeblockLumaLt4_c` (deblocking_common.cpp:5): bS < 4 휘도. 수직 경계(`…V_c`)는 `stride_x = stride, stride_y = 1`, 수평 경계(`…H_c`)는 `1, stride`.
#[inline]
pub fn deblock_luma_lt4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
    msx_simd::h264::deblock_luma_lt4(pix, off, stride_x, stride_y, alpha, beta, tc);
}

/// 원본 `DeblockLumaEq4_c` (deblocking_common.cpp:39): bS == 4 휘도
#[inline]
pub fn deblock_luma_eq4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
    msx_simd::h264::deblock_luma_eq4(pix, off, stride_x, stride_y, alpha, beta);
}

/// 원본 `DeblockChromaLt42_c` (`…Lt4V2_c`/`H2_c`): 색차 한 면, bS < 4. 수직 경계 `stride_x = stride, stride_y = 1`, 수평 경계 `1, stride`.
#[inline]
pub fn deblock_chroma_lt4_plane(p: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
    msx_simd::h264::deblock_chroma_lt4(p, off, stride_x, stride_y, alpha, beta, tc);
}

/// 원본 `DeblockChromaEq42_c` (`…Eq4V2_c`/`H2_c`): 색차 한 면, bS == 4
#[inline]
pub fn deblock_chroma_eq4_plane(p: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
    msx_simd::h264::deblock_chroma_eq4(p, off, stride_x, stride_y, alpha, beta);
}

/// 원본 `DeblockChromaLt4_c` (`…Lt4V_c`/`H_c`): Cb·Cr 따로 받은 두 면에 같은 값으로 (두 면은 서로 독립이므로 한 면씩 해도 결과가 같다)
pub fn deblock_chroma_lt4(cb: &mut [u8], cr: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
    deblock_chroma_lt4_plane(cb, off, stride_x, stride_y, alpha, beta, tc);
    deblock_chroma_lt4_plane(cr, off, stride_x, stride_y, alpha, beta, tc);
}

/// 원본 `DeblockChromaEq4_c` (`…Eq4V_c`/`H_c`)
pub fn deblock_chroma_eq4(cb: &mut [u8], cr: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
    deblock_chroma_eq4_plane(cb, off, stride_x, stride_y, alpha, beta);
    deblock_chroma_eq4_plane(cr, off, stride_x, stride_y, alpha, beta);
}

// ---------------------------------------------------------------------------------------------------------------------
// 둘레 늘이기 — 원본 expand_pic.cpp
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `ExpandPictureLuma_c`(padding=32) / `ExpandPictureChroma_c`(padding=16) (expand_pic.cpp:285·333): 한 면의 둘레(`padding`점)를 가장자리 화소로 채움.
/// `off` = (0,0) 위치, `width`·`height` = 면 크기(점), `stride` = 줄 간격. 면 밖으로 나가는 크기면 아무것도 안 함.
pub fn expand_picture_plane(p: &mut [u8], off: usize, stride: usize, width: usize, height: usize, padding: usize) {
    if width == 0 || height == 0 {
        return;
    }
    let last = off + (height - 1) * stride;
    // 가장 낮은 칸: 맨 윗줄 - padding 줄의 왼쪽 padding 점. 가장 높은 칸: 맨 아랫줄 + padding 줄의 오른쪽 끝
    if off < padding * stride + padding || last + padding * stride + width + padding > p.len() {
        return;
    }
    let tl = p[off];
    let tr = p[off + width - 1];
    let bl = p[last];
    let br = p[last + width - 1];
    for i in 0..padding {
        let top = off - (1 + i) * stride;
        let bottom = last + (1 + i) * stride;
        p.copy_within(off..off + width, top);
        p.copy_within(last..last + width, bottom);
        p[top - padding..top].fill(tl);
        p[top + width..top + width + padding].fill(tr);
        p[bottom - padding..bottom].fill(bl);
        p[bottom + width..bottom + width + padding].fill(br);
    }
    for y in 0..height {
        let row = off + y * stride;
        let l = p[row];
        let r = p[row + width - 1];
        p[row - padding..row].fill(l);
        p[row + width..row + width + padding].fill(r);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 가장자리 필터 (SDeblockingFilter + FilteringEdge*)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `SDeblockingFilter` 중 가장자리마다 바뀌는 값 (`iLumaQP`·`iChromaQP[2]` 는 `int8_t`) 과 슬라이스 offset
#[derive(Clone, Copy)]
struct Flt {
    luma_qp: i32,
    chroma_qp: [i32; 2],
    alpha_off: i32,
    beta_off: i32,
}

impl Flt {
    /// 원본 `GET_ALPHA_BETA_FROM_QP` (deblocking.cpp:137): (alpha, beta, indexA)
    fn alpha_beta(&self, qp: i32) -> (i32, i32, i32) {
        let ia = qp + self.alpha_off;
        let alpha = i32::from(ALPHA_TABLE.get((ia + 12) as usize).copied().unwrap_or(0));
        let beta = i32::from(BETA_TABLE.get((qp + self.beta_off + 12) as usize).copied().unwrap_or(0));
        (alpha, beta, ia)
    }
}

/// 원본 `TC0_TBL_LOOKUP` (deblocking.cpp:207): `tc[k] = Tc0[indexA][bS[k] & 3] + bChroma` (`int8_t`)
fn tc0_lookup(index_a: i32, bs: &[u8; 4], chroma: i32) -> [i8; 4] {
    let row = TC0_TABLE.get((index_a + 12) as usize).copied().unwrap_or([-1, 0, 0, 0]);
    let mut tc = [0i8; 4];
    for k in 0..4 {
        tc[k] = (i32::from(row[(bs[k] & 3) as usize]) + chroma) as i8;
    }
    tc
}

/// 원본 `FilteringEdgeLumaV` (수직 경계 = 가로로 가로지름 → `…LT4Hor`) / `FilteringEdgeLumaH` (수평 경계 → `…LT4Ver`)
fn edge_luma(pix: &mut [u8], f: &Flt, off: usize, stride: isize, bs: &[u8; 4], vertical: bool) {
    let (alpha, beta, ia) = f.alpha_beta(f.luma_qp);
    if (alpha | beta) != 0 {
        let tc = tc0_lookup(ia, bs, 0);
        if vertical {
            deblock_luma_lt4(pix, off, 1, stride, alpha, beta, &tc);
        } else {
            deblock_luma_lt4(pix, off, stride, 1, alpha, beta, &tc);
        }
    }
}

/// 원본 `FilteringEdgeLumaIntraV`/`IntraH` (bS = 4)
fn edge_luma_intra(pix: &mut [u8], f: &Flt, off: usize, stride: isize, vertical: bool) {
    let (alpha, beta, _) = f.alpha_beta(f.luma_qp);
    if (alpha | beta) != 0 {
        if vertical {
            deblock_luma_eq4(pix, off, 1, stride, alpha, beta);
        } else {
            deblock_luma_eq4(pix, off, stride, 1, alpha, beta);
        }
    }
}

/// 원본 `FilteringEdgeChromaV`/`H` (`intra == false`, bS 는 `bs`) 와 `FilteringEdgeChromaIntraV`/`IntraH` (`intra == true`, bS = 4).
/// Cb·Cr QP 가 같으면 한 번에(`…LT4Hor`/`Ver`), 다르면 면마다(`…2`) — 결과는 같지만 원본 구조를 따름.
fn edge_chroma(pix: &mut [u8], f: &Flt, cb: usize, cr: usize, stride: isize, bs: &[u8; 4], vertical: bool, intra: bool) {
    let (sx, sy) = if vertical { (1, stride) } else { (stride, 1) };
    if f.chroma_qp[0] == f.chroma_qp[1] {
        let (alpha, beta, ia) = f.alpha_beta(f.chroma_qp[0]);
        if (alpha | beta) != 0 {
            if intra {
                deblock_chroma_eq4_plane(pix, cb, sx, sy, alpha, beta);
                deblock_chroma_eq4_plane(pix, cr, sx, sy, alpha, beta);
            } else {
                let tc = tc0_lookup(ia, bs, 1);
                deblock_chroma_lt4_plane(pix, cb, sx, sy, alpha, beta, &tc);
                deblock_chroma_lt4_plane(pix, cr, sx, sy, alpha, beta, &tc);
            }
        }
    } else {
        for i in 0..2 {
            let (alpha, beta, ia) = f.alpha_beta(f.chroma_qp[i]);
            if (alpha | beta) != 0 {
                let o = if i == 0 { cb } else { cr };
                if intra {
                    deblock_chroma_eq4_plane(pix, o, sx, sy, alpha, beta);
                } else {
                    let tc = tc0_lookup(ia, bs, 1);
                    deblock_chroma_lt4_plane(pix, o, sx, sy, alpha, beta, &tc);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 경계 세기
// ---------------------------------------------------------------------------------------------------------------------

/// 한 슬라이스를 필터하는 데 필요한 입력 (원본: `pCtx->pDec`·`pCurDqLayer`·`sRefPic`·슬라이스 머리)
pub struct DbkSlice<'a> {
    /// `iMbWidth`
    pub mb_width: i32,
    /// `pSps->uiTotalMbCount`
    pub total_mb_count: i32,
    /// `iFirstMbInSlice`
    pub first_mb: i32,
    /// `iTotalMbInCurSlice`
    pub total_in_slice: i32,
    /// `uiDisableDeblockingFilterIdc`
    pub filter_idc: u32,
    /// `iSliceAlphaC0Offset` / `iSliceBetaOffset` (`SDeblockingFilter` 에서 `int8_t` 로 줄어듦)
    pub alpha_off: i32,
    pub beta_off: i32,
    /// 슬라이스 종류가 B 인가 (`eSliceType == B_SLICE`)
    pub b_slice: bool,
    /// `pDec->pData[3]`: (0,0) 점 오프셋 (Y, U, V)
    pub data_off: [usize; 3],
    /// `pDec->iLinesize[0]`, `[1]`
    pub stride: [i32; 2],
    /// `sRefPic.pRefList[2][17]` (그림 번호; `None` = NULL)
    pub refs: &'a [[Option<u8>; MAX_DPB_COUNT]; LIST_A],
    /// 현재 그림 MB 정보 (`Dec::mbs`)
    pub mbs: &'a [MbInfo],
    /// 현재 그림의 보존 정보 (`pDec->pMbType/pMv/pRefIndex`)
    pub pm: &'a [PicMb],
}

/// `pRefPics[list][ref_idx]` (`ref_idx > REF_NOT_IN_LIST` 일 때만, 아니면 NULL)
#[inline]
fn rpic(s: &DbkSlice<'_>, list: usize, mb: usize, blk: usize) -> Option<u8> {
    let r = s.pm[mb].ref_idx[list][blk];
    if r > REF_NOT_IN_LIST {
        s.refs[list].get(r as usize).copied().flatten()
    } else {
        None
    }
}

/// `|a.x - b.x| >= 4 || |a.y - b.y| >= 4` (`ON_MB_BS_MV_DIFF`/`IN_MB_BS_MV_DIFF`)
#[inline]
fn mv_diff4(a: [i16; 2], b: [i16; 2]) -> bool {
    (i32::from(a[0]) - i32::from(b[0])).abs() >= 4 || (i32::from(a[1]) - i32::from(b[1])).abs() >= 4
}

/// 원본 `BS_EDGE`/`IN_BS_EDGE` (deblocking.cpp:129·134): `(bsx1 | x) << (bsx1 != 0)` 를 `uint8_t` 로
#[inline]
fn bs_edge(bsx1: i32, x: bool) -> u8 {
    ((bsx1 | i32::from(x)).wrapping_shl(u32::from(bsx1 != 0))) as u8
}

/// 바이트 4개 → 리틀엔디언 `uint32_t` (x86 에서 `*(uint32_t*)` 읽기와 같음)
#[inline]
fn ld32(b: &[i8], o: usize) -> u32 {
    u32::from_le_bytes([b[o] as u8, b[o + 1] as u8, b[o + 2] as u8, b[o + 3] as u8])
}

/// 원본 `DeblockingBSInsideMBAvsbase` (deblocking.cpp:215): 16x16 인터 MB, 4x4 변환. `nz` 의 OR 을 `shift` 만큼 왼쪽으로 (`uint32_t` 한꺼번에 시프트하는 점까지 그대로)
fn bs_inside_16x16(nz: &[i8; 24], nbs: &mut [[[u8; 4]; 4]; 2], shift: u32) {
    let n32 = [ld32(nz, 0), ld32(nz, 4), ld32(nz, 8), ld32(nz, 12)];
    for r in 0..4 {
        for k in 0..3 {
            nbs[0][k + 1][r] = ((i32::from(nz[4 * r + k]) | i32::from(nz[4 * r + k + 1])) << shift) as u8;
        }
    }
    for e in 1..4 {
        nbs[1][e] = ((n32[e - 1] | n32[e]) << shift).to_le_bytes();
    }
}

/// 원본 `DeblockingBSInsideMBAvsbase8x8` (deblocking.cpp:243)
fn bs_inside_16x16_8x8(nz: &[i8; 24], nbs: &mut [[[u8; 4]; 4]; 2], shift: u32) {
    let mut n8 = [0i8; 4];
    for i in 0..4 {
        let b = i << 2;
        n8[i] = (i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b])])
            | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 1])])
            | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 2])])
            | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 3])])) as i8;
    }
    let v0 = ((i32::from(n8[0]) | i32::from(n8[1])) << shift) as u8;
    let v1 = ((i32::from(n8[2]) | i32::from(n8[3])) << shift) as u8;
    nbs[0][2] = [v0, v0, v1, v1];
    let h0 = ((i32::from(n8[0]) | i32::from(n8[2])) << shift) as u8;
    let h1 = ((i32::from(n8[1]) | i32::from(n8[3])) << shift) as u8;
    nbs[1][2] = [h0, h0, h1, h1];
}

/// 원본 `DeblockingBSInsideMBNormal` (259, P 슬라이스) / `DeblockingBSliceBSInsideMBNormal` (346, B 슬라이스): 16x16 이 아닌 인터 MB 안쪽 경계
fn bs_inside_normal(s: &DbkSlice<'_>, mb: usize, nbs: &mut [[[u8; 4]; 4]; 2]) {
    let nz = &s.mbs[mb].nzc;
    let pm = &s.pm[mb];
    // 블록 i 와 n 이 다르면 true — P: 참조 그림·list0 mv, B: 두 목록 참조 쌍·mv (IN_SMB_EDGE_MV)
    let diff = |i: usize, n: usize| -> bool {
        if !s.b_slice {
            rpic(s, 0, mb, i) != rpic(s, 0, mb, n) || mv_diff4(pm.mv[0][i], pm.mv[0][n])
        } else {
            let (r0i, r1i) = (rpic(s, 0, mb, i), rpic(s, 1, mb, i));
            let (r0n, r1n) = (rpic(s, 0, mb, n), rpic(s, 1, mb, n));
            if (r0i == r0n && r1i == r1n) || (r0i == r1n && r1i == r0n) {
                let d00 = mv_diff4(pm.mv[0][i], pm.mv[0][n]);
                let d11 = mv_diff4(pm.mv[1][i], pm.mv[1][n]);
                let d01 = mv_diff4(pm.mv[0][i], pm.mv[1][n]);
                let d10 = mv_diff4(pm.mv[1][i], pm.mv[0][n]);
                if r0i != r1i {
                    if r0i == r0n {
                        d00 || d11
                    } else {
                        d01 || d10
                    }
                } else {
                    (d00 || d11) && (d01 || d10)
                }
            } else {
                true
            }
        }
    };
    if s.mbs[mb].transform_size_8x8_flag {
        let mut n8 = [0i8; 4];
        for i in 0..4 {
            let b = i << 2;
            n8[i] = (i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b])])
                | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 1])])
                | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 2])])
                | i32::from(nz[usize::from(MB_COUNT_SCAN4_IDX[b + 3])])) as i8;
        }
        let sc = |k: usize| usize::from(MB_COUNT_SCAN4_IDX[k]);
        // 수직
        let v = bs_edge(i32::from(n8[0]) | i32::from(n8[1]), diff(sc(1 << 2), sc(0)));
        nbs[0][2][0] = v;
        nbs[0][2][1] = v;
        let v = bs_edge(i32::from(n8[2]) | i32::from(n8[3]), diff(sc(3 << 2), sc(2 << 2)));
        nbs[0][2][2] = v;
        nbs[0][2][3] = v;
        // 수평
        let v = bs_edge(i32::from(n8[0]) | i32::from(n8[2]), diff(sc(2 << 2), sc(0)));
        nbs[1][2][0] = v;
        nbs[1][2][1] = v;
        let v = bs_edge(i32::from(n8[1]) | i32::from(n8[3]), diff(sc(3 << 2), sc(1 << 2)));
        nbs[1][2][2] = v;
        nbs[1][2][3] = v;
    } else {
        // 수직 경계 (왼쪽→오른쪽 이웃 블록 쌍), 행마다
        for r in 0..4 {
            for k in 0..3 {
                let bsx = (nz[4 * r + k] as u8) | (nz[4 * r + k + 1] as u8);
                nbs[0][k + 1][r] = bs_edge(i32::from(bsx), diff(4 * r + k + 1, 4 * r + k));
            }
        }
        // 수평 경계, 열마다
        for e in 1..4 {
            for c in 0..4 {
                let bsx = (nz[4 * (e - 1) + c] as u8) | (nz[4 * e + c] as u8);
                nbs[1][e][c] = bs_edge(i32::from(bsx), diff(4 * e + c, 4 * (e - 1) + c));
            }
        }
    }
}

/// 원본 `DeblockingBsMarginalMBAvcbase` (451, P) / `DeblockingBSliceBsMarginalMBAvcbase` (544, B): 이웃 MB 와의 경계 4칸 bS.
/// `edge` 0 = 왼쪽, 1 = 위쪽. `nb` = 이웃 MB 번호, `mb` = 현재 MB 번호
fn bs_marginal(s: &DbkSlice<'_>, edge: usize, nb: usize, mb: usize) -> [u8; 4] {
    let b_idx = &TABLE_B_IDX[edge];
    let b8_idx = &TABLE_B8X8_IDX[edge];
    let t8c = s.mbs[mb].transform_size_8x8_flag;
    let t8n = s.mbs[nb].transform_size_8x8_flag;
    let nzc = &s.mbs[mb].nzc;
    let nzn = &s.mbs[nb].nzc;
    let pmc = &s.pm[mb];
    let pmn = &s.pm[nb];
    // nz 검사 뒤의 bS: P = MB_BS_MV, B = 기본 1 + (참조 쌍이 맞으면) ON_MB_BS
    let bs_of = |ci: usize, ni: usize| -> u8 {
        if !s.b_slice {
            u8::from(rpic(s, 0, mb, ci) != rpic(s, 0, nb, ni) || mv_diff4(pmc.mv[0][ci], pmn.mv[0][ni]))
        } else {
            let p0 = rpic(s, 0, mb, ci);
            let q0 = rpic(s, 0, nb, ni);
            let p1 = rpic(s, 1, mb, ci);
            let q1 = rpic(s, 1, nb, ni);
            if (p0 == q0 && p1 == q1) || (p0 == q1 && p1 == q0) {
                let d00 = mv_diff4(pmc.mv[0][ci], pmn.mv[0][ni]);
                let d11 = mv_diff4(pmc.mv[1][ci], pmn.mv[1][ni]);
                let d01 = mv_diff4(pmc.mv[0][ci], pmn.mv[1][ni]);
                let d10 = mv_diff4(pmc.mv[1][ci], pmn.mv[0][ni]);
                u8::from(if p0 != p1 {
                    if p0 == q0 {
                        d00 || d11
                    } else {
                        d01 || d10
                    }
                } else {
                    (d00 || d11) && (d01 || d10)
                })
            } else {
                1
            }
        }
    };
    let mut bs = [0u8; 4];
    if t8c && t8n {
        for i in 0..2 {
            let mut nz = 0u8;
            for j in 0..4 {
                nz |= (i32::from(nzc[usize::from(b8_idx[4 * i + j])]) | i32::from(nzn[usize::from(b8_idx[8 + 4 * i + j])])) as u8;
            }
            let v = if nz != 0 { 2 } else { bs_of(usize::from(b8_idx[4 * i]), usize::from(b8_idx[8 + 4 * i])) };
            bs[2 * i] = v;
            bs[2 * i + 1] = v;
        }
    } else if t8c {
        for i in 0..2 {
            let mut nz = 0u8;
            for j in 0..4 {
                nz |= nzc[usize::from(b8_idx[4 * i + j])] as u8;
            }
            for j in 0..2 {
                let ni = usize::from(b_idx[4 + 2 * i + j]);
                bs[j + 2 * i] = if i32::from(nz) | i32::from(nzn[ni]) != 0 { 2 } else { bs_of(usize::from(b8_idx[4 * i]), ni) };
            }
        }
    } else if t8n {
        for i in 0..2 {
            let mut nz = 0u8;
            for j in 0..4 {
                nz |= nzn[usize::from(b8_idx[8 + 4 * i + j])] as u8;
            }
            for j in 0..2 {
                let ci = usize::from(b_idx[2 * i + j]);
                bs[j + 2 * i] = if i32::from(nz) | i32::from(nzc[ci]) != 0 { 2 } else { bs_of(ci, usize::from(b8_idx[8 + 4 * i])) };
            }
        }
    } else {
        for i in 0..4 {
            let ci = usize::from(b_idx[i]);
            let ni = usize::from(b_idx[4 + i]);
            bs[i] = if i32::from(nzc[ci]) | i32::from(nzn[ni]) != 0 { 2 } else { bs_of(ci, ni) };
        }
    }
    bs
}

/// 원본 `DeblockingAvailableNoInterlayer` (671): 비트 0 = 왼쪽 MB 와 경계 필터, 비트 1 = 위쪽
fn boundary_flags(s: &DbkSlice<'_>, mb_x: i32, mb_y: i32, mb: usize, filter_idc: u32) -> u32 {
    let (left, top);
    if filter_idc == 2 {
        left = mb_x > 0 && s.mbs[mb].slice_idc == s.mbs[mb - 1].slice_idc;
        top = mb_y > 0 && s.mbs[mb].slice_idc == s.mbs[mb - s.mb_width as usize].slice_idc;
    } else {
        left = mb_x > 0;
        top = mb_y > 0;
    }
    u32::from(left) | (u32::from(top) << 1)
}

// ---------------------------------------------------------------------------------------------------------------------
// MB 구동
// ---------------------------------------------------------------------------------------------------------------------

#[inline]
fn avg_qp(a: i32, b: i32) -> i32 {
    i32::from(((a + b + 1) >> 1) as i8)
}

/// 원본 `WelsDeblockingMb` (1134) + `DeblockingIntraMb`(1129) + `DeblockingInterMb`(885): MB 하나의 필터 (경계 세기 계산 포함)
fn deblock_mb(pix: &mut [u8], s: &DbkSlice<'_>, mb_x: i32, mb_y: i32, mb: usize, boundary: u32) {
    let cur_type = s.pm[mb].mb_type;
    let info = &s.mbs[mb];
    let t8 = info.transform_size_8x8_flag;
    let cur_lqp = i32::from(info.luma_qp);
    let cur_cqp = [i32::from(info.chroma_qp[0]), i32::from(info.chroma_qp[1])];
    let ls = s.stride[0] as isize;
    let lsuv = s.stride[1] as isize;
    let y0 = (s.data_off[0] as isize + ((mb_y as isize * ls + mb_x as isize) << 4)) as usize;
    let cb0 = (s.data_off[1] as isize + ((mb_y as isize * lsuv + mb_x as isize) << 3)) as usize;
    let cr0 = (s.data_off[2] as isize + ((mb_y as isize * lsuv + mb_x as isize) << 3)) as usize;
    let off_row = |base: usize, rows: usize, stride: isize| (base as isize + rows as isize * stride) as usize;
    let mut f = Flt { luma_qp: cur_lqp, chroma_qp: cur_cqp, alpha_off: i32::from(s.alpha_off as i8), beta_off: i32::from(s.beta_off as i8) };
    let left_mb = mb.wrapping_sub(1);
    let top_mb = mb.wrapping_sub(s.mb_width as usize);
    let bs3 = [3u8; 4];

    let is_intra_cur = matches!(cur_type, MB_TYPE_INTRA4X4 | MB_TYPE_INTRA8X8 | MB_TYPE_INTRA16X16 | MB_TYPE_INTRA_PCM);
    if is_intra_cur {
        // ---- FilteringEdgeLumaHV: 휘도 (왼쪽 경계 bS 4, 안쪽 bS 3) ----
        if boundary & LEFT_FLAG_MASK != 0 {
            f.luma_qp = avg_qp(cur_lqp, i32::from(s.mbs[left_mb].luma_qp));
            edge_luma_intra(pix, &f, y0, ls, true);
        }
        f.luma_qp = cur_lqp;
        if !t8 {
            edge_luma(pix, &f, y0 + 4, ls, &bs3, true);
        }
        edge_luma(pix, &f, y0 + 8, ls, &bs3, true);
        if !t8 {
            edge_luma(pix, &f, y0 + 12, ls, &bs3, true);
        }
        if boundary & TOP_FLAG_MASK != 0 {
            f.luma_qp = avg_qp(cur_lqp, i32::from(s.mbs[top_mb].luma_qp));
            edge_luma_intra(pix, &f, y0, ls, false);
        }
        f.luma_qp = cur_lqp;
        if !t8 {
            edge_luma(pix, &f, off_row(y0, 4, ls), ls, &bs3, false);
        }
        edge_luma(pix, &f, off_row(y0, 8, ls), ls, &bs3, false);
        if !t8 {
            edge_luma(pix, &f, off_row(y0, 12, ls), ls, &bs3, false);
        }
        // ---- FilteringEdgeChromaHV: 색차 ----
        if boundary & LEFT_FLAG_MASK != 0 {
            for i in 0..2 {
                f.chroma_qp[i] = avg_qp(cur_cqp[i], i32::from(s.mbs[left_mb].chroma_qp[i]));
            }
            edge_chroma(pix, &f, cb0, cr0, lsuv, &bs3, true, true);
        }
        f.chroma_qp = cur_cqp;
        edge_chroma(pix, &f, cb0 + 4, cr0 + 4, lsuv, &bs3, true, false);
        if boundary & TOP_FLAG_MASK != 0 {
            for i in 0..2 {
                f.chroma_qp[i] = avg_qp(cur_cqp[i], i32::from(s.mbs[top_mb].chroma_qp[i]));
            }
            edge_chroma(pix, &f, cb0, cr0, lsuv, &bs3, false, true);
        }
        f.chroma_qp = cur_cqp;
        edge_chroma(pix, &f, off_row(cb0, 4, lsuv), off_row(cr0, 4, lsuv), lsuv, &bs3, false, false);
        return;
    }

    // ---- 인터 MB ----
    let mut nbs = [[[0u8; 4]; 4]; 2];
    if boundary & LEFT_FLAG_MASK != 0 {
        nbs[0][0] = if is_intra(s.pm[left_mb].mb_type) { [4; 4] } else { bs_marginal(s, 0, left_mb, mb) };
    }
    if boundary & TOP_FLAG_MASK != 0 {
        nbs[1][0] = if is_intra(s.pm[top_mb].mb_type) { [4; 4] } else { bs_marginal(s, 1, top_mb, mb) };
    }
    // 스킵 MB 는 안쪽 경계 bS 가 전부 0 (nbs 초기값 그대로)
    if !is_skip(cur_type) {
        if cur_type & MB_TYPE_16X16 != 0 {
            if !t8 {
                bs_inside_16x16(&info.nzc, &mut nbs, 1);
            } else {
                bs_inside_16x16_8x8(&info.nzc, &mut nbs, 1);
            }
        } else {
            bs_inside_normal(s, mb, &mut nbs);
        }
    }

    let nz = |b: &[u8; 4]| u32::from_le_bytes(*b) != 0;
    // 수직 경계 (왼쪽, 안쪽 3개)
    if boundary & LEFT_FLAG_MASK != 0 {
        f.luma_qp = avg_qp(cur_lqp, i32::from(s.mbs[left_mb].luma_qp));
        for i in 0..2 {
            f.chroma_qp[i] = avg_qp(cur_cqp[i], i32::from(s.mbs[left_mb].chroma_qp[i]));
        }
        if nbs[0][0][0] == 0x04 {
            edge_luma_intra(pix, &f, y0, ls, true);
            edge_chroma(pix, &f, cb0, cr0, lsuv, &bs3, true, true);
        } else if nz(&nbs[0][0]) {
            edge_luma(pix, &f, y0, ls, &nbs[0][0], true);
            edge_chroma(pix, &f, cb0, cr0, lsuv, &nbs[0][0], true, false);
        }
    }
    f.luma_qp = cur_lqp;
    f.chroma_qp = cur_cqp;
    if nz(&nbs[0][1]) && !t8 {
        edge_luma(pix, &f, y0 + 4, ls, &nbs[0][1], true);
    }
    if nz(&nbs[0][2]) {
        edge_luma(pix, &f, y0 + 8, ls, &nbs[0][2], true);
        edge_chroma(pix, &f, cb0 + 4, cr0 + 4, lsuv, &nbs[0][2], true, false);
    }
    if nz(&nbs[0][3]) && !t8 {
        edge_luma(pix, &f, y0 + 12, ls, &nbs[0][3], true);
    }
    // 수평 경계 (위쪽, 안쪽 3개)
    if boundary & TOP_FLAG_MASK != 0 {
        f.luma_qp = avg_qp(cur_lqp, i32::from(s.mbs[top_mb].luma_qp));
        for i in 0..2 {
            f.chroma_qp[i] = avg_qp(cur_cqp[i], i32::from(s.mbs[top_mb].chroma_qp[i]));
        }
        if nbs[1][0][0] == 0x04 {
            edge_luma_intra(pix, &f, y0, ls, false);
            edge_chroma(pix, &f, cb0, cr0, lsuv, &bs3, false, true);
        } else if nz(&nbs[1][0]) {
            edge_luma(pix, &f, y0, ls, &nbs[1][0], false);
            edge_chroma(pix, &f, cb0, cr0, lsuv, &nbs[1][0], false, false);
        }
    }
    f.luma_qp = cur_lqp;
    f.chroma_qp = cur_cqp;
    if nz(&nbs[1][1]) && !t8 {
        edge_luma(pix, &f, off_row(y0, 4, ls), ls, &nbs[1][1], false);
    }
    if nz(&nbs[1][2]) {
        edge_luma(pix, &f, off_row(y0, 8, ls), ls, &nbs[1][2], false);
        edge_chroma(pix, &f, off_row(cb0, 4, lsuv), off_row(cr0, 4, lsuv), lsuv, &nbs[1][2], false, false);
    }
    if nz(&nbs[1][3]) && !t8 {
        edge_luma(pix, &f, off_row(y0, 12, ls), ls, &nbs[1][3], false);
    }
}

/// 원본 `WelsDeblockingFilterSlice` (deblocking.cpp:1215) 의 순수 판: 슬라이스의 MB 들을 순서대로 필터한다.
/// 돌려주는 값: 마지막으로 처리한 MB 의 `(mb_x, mb_y, mb_xy)` (원본이 `pCurDqLayer->iMbX/iMbY/iMbXyIndex` 에 남기는 값), `filter_idc` 가 0·2 가 아니면 `None`.
/// 입력이 면·배열 밖을 가리키면 `Err(ERR_INFO_INVALID_ACCESS)` (원본은 정의되지 않은 동작).
pub fn deblock_slice(pix: &mut [u8], s: &DbkSlice<'_>) -> R<Option<(i32, i32, i32)>> {
    if s.filter_idc != 0 && s.filter_idc != 2 {
        return Ok(None);
    }
    let w = s.mb_width;
    let total = s.total_mb_count;
    if w <= 0 || total <= 0 || total as usize > s.mbs.len() || total as usize > s.pm.len() || s.first_mb < 0 || s.first_mb >= total {
        return Err(ERR_INFO_INVALID_ACCESS);
    }
    // 면 안에 다 드는지: 마지막 MB 줄 아래·마지막 열 오른쪽까지 (루마 stride·색차 stride 로)
    let rows = (total + w - 1) / w;
    let ls = i64::from(s.stride[0]);
    let lsuv = i64::from(s.stride[1]);
    let need_y = s.data_off[0] as i64 + (i64::from(rows) * 16) * ls;
    let need_c = (s.data_off[1].max(s.data_off[2])) as i64 + (i64::from(rows) * 8) * lsuv;
    if ls < i64::from(w) * 16 || lsuv < i64::from(w) * 8 || need_y > pix.len() as i64 || need_c > pix.len() as i64 {
        return Err(ERR_INFO_INVALID_ACCESS);
    }
    let mut next = s.first_mb;
    let mut count = 0;
    let (mut mx, mut my, mut mxy);
    mx = next % w;
    my = next / w;
    mxy = next;
    loop {
        let flags = boundary_flags(s, mx, my, mxy as usize, s.filter_idc);
        deblock_mb(pix, s, mx, my, mxy as usize, flags);
        count += 1;
        if count >= s.total_in_slice {
            break;
        }
        next += 1;
        if next < 0 || next >= total {
            break;
        }
        mx = next % w;
        my = next / w;
        mxy = next;
    }
    Ok(Some((mx, my, mxy)))
}

impl Dec<'_> {
    /// 원본 `ExpandReferencingPicture` (expand_pic.cpp:388; 호출 decoder_core.cpp:2911): `pic` 의 Y(32점)·U·V(16점) 둘레를 채운다
    pub fn expand_referencing_picture(&mut self, pic: u8) {
        let Some(p) = self.pics.get(usize::from(pic)).copied() else {
            return;
        };
        let (w, h) = (p.width_in_pixel.max(0) as usize, p.height_in_pixel.max(0) as usize);
        let (wuv, huv) = (w >> 1, h >> 1);
        let ls = p.linesize[0].max(0) as usize;
        expand_picture_plane(self.pix, p.data_off[0], ls, w, h, PADDING_LENGTH);
        expand_picture_plane(self.pix, p.data_off[1], p.linesize[1].max(0) as usize, wuv, huv, CHROMA_PADDING_LENGTH);
        expand_picture_plane(self.pix, p.data_off[2], p.linesize[2].max(0) as usize, wuv, huv, CHROMA_PADDING_LENGTH);
    }

    /// 원본 `WelsDeblockingFilterSlice` (deblocking.cpp:1215) + `WelsDeblockingInitFilter` (1288): 방금 복원한 슬라이스(`self.dq`)의 MB 들을 필터.
    /// 복원 중인 그림 = `self.dec_pic`, 참조 목록 = `self.ref_pic.ref_list`, 슬라이스 머리 = `self.dq.sh`. FMO 는 안 쓰므로 다음 MB = +1.
    pub fn deblocking_filter_slice(&mut self) -> R<()> {
        let idc = self.dq.sh.disable_deblocking_filter_idc;
        if idc != 0 && idc != 2 {
            return Ok(());
        }
        let pic = self.dec_pic.or(self.dq.dec).ok_or(ERR_INFO_UNINIT)? as usize;
        let p = *self.pics.get(pic).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let count = self.pic_mb_count;
        let base = pic.checked_mul(count).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let pm = self.pic_mb.get(base..base + count).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mut total = self.sps.total_mb_count as i32;
        if total <= 0 {
            total = self.dq.mb_width * self.dq.mb_height;
        }
        let s = DbkSlice {
            mb_width: self.dq.mb_width,
            total_mb_count: total,
            first_mb: self.dq.sh.first_mb_in_slice,
            total_in_slice: self.dq.slice.total_mb_in_cur_slice,
            filter_idc: idc,
            alpha_off: self.dq.sh.slice_alpha_c0_offset,
            beta_off: self.dq.sh.slice_beta_offset,
            b_slice: self.dq.sh.slice_type == B_SLICE,
            data_off: p.data_off,
            stride: [p.linesize[0], p.linesize[1]],
            refs: &self.ref_pic.ref_list,
            mbs: &*self.mbs,
            pm,
        };
        let last = deblock_slice(&mut *self.pix, &s)?;
        if let Some((x, y, xy)) = last {
            self.dq.mb_x = x;
            self.dq.mb_y = y;
            self.dq.mb_xy_index = xy;
        }
        Ok(())
    }
}


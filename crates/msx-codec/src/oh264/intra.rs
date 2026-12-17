// made in Kim.T.W. 수정일 : 2026-11-29
//! 인트라 예측·역변환·복원 — **담당: intra 에이전트**.
//!
//! 원본: `decoder/core/src/get_intra_predictor.cpp` (4x4·8x8·16x16·색차 예측 `*_c` 전부, DC 변형(Left/Top/NA)·DDL/VL Top 변형 포함),
//! `decode_mb_aux.cpp` (`IdctResAddPred_c`·`IdctResAddPred8x8_c`·`GetI4LumaIChromaAddrTable`),
//! `rec_mb.cpp` 의 인트라 쪽 (`WelsFillRecNeededMbInfo`·`RecI8x8Mb/Luma`·`RecI4x4Mb/Luma/Chroma`·`RecI16x16Mb`) + `RecChroma`,
//! `decode_slice.cpp` 의 `WelsLumaDcDequantIdct` (246)·`WelsChromaDcIdct` (359)·`WelsMbIntraPredictionConstruction` (288),
//! `decoder.cpp` 의 `IdctFourResAddPred_` (1025)·`InitPredFunc` (1038: 모드 번호→함수 표, 순수 C 판).
//!
//! 이 모듈이 부르는 것: `tables`, `basis` 정도. 이 모듈을 부르는 것: `dcore::target_mb_construction` (인트라 MB), `mb`·`cavlc`·`cabac` (DC 역양자화·역변환),
//! `inter` (인터 MB 의 잔차 더하기에 IDCT).
//!
//! **순수 함수 층**(Dec 없이 시험): 화소 면 `&mut [u8]` + 시작 오프셋 + 줄 간격. 이웃 화소는 `off - stride`, `off - 1` 등 **음의 쪽**을 읽으므로 호출 쪽이 `off > stride` 임을 보장.
//! 범위를 벗어나는 호출은 아무것도 하지 않고 돌아온다(원본은 정의되지 않은 동작, 정상 해독에서는 일어나지 않음).
//! **Dec 층**: 현재 그림 면 = `self.pix` 안 `self.pics[dec].data_off[..]`.
//!
//! ## 다른 모듈이 알아 둘 점
//! - `MbInfo::nzc` 의 칸 번호는 원본 `pNzc[24]` 그대로: 휘도 0..15 는 **래스터(줄 간격 4)**, 색차는 Cb = 16,17,20,21 · Cr = 18,19,22,23 (`tables::MB_NON_ZERO_COUNT_IDX` 가 4x4 블록 번호→칸).
//!   (`IdctFourResAddPred_` 가 기준 칸에서 +0,+1,+4,+5 를 읽는다.)
//! - 잔차 계수는 `self.coef[mb_xy * 384 ..]` : 휘도 4x4 블록 `i`(= Z-순서 번호) 는 `[i*16 ..]` 래스터 16개, 8x8 블록 `i` 는 `[i*64 ..]`, Cb 는 256.., Cr 은 320.. . 이미 역양자화된 값(역양자화는 구문 해독 쪽,
//!   I16x16 휘도 DC·색차 DC 는 [`luma_dc_dequant_idct`]·[`chroma_dc_idct`] 를 구문 해독 중에 부름 — 원본과 같음).
//! - IDCT 는 계수 배열을 바꾸지 않는다 (원본 `pRs` 불변, 지우기는 호출 쪽 책임).
// 원본 C 의 인덱스 루프를 그대로 옮긴 곳이 많아 (줄·열 번호가 식에 들어감) needless_range_loop 은 끈다
#![allow(clippy::too_many_arguments, clippy::needless_range_loop)]

use super::errors::*;
use super::tables::{MB_NON_ZERO_COUNT_IDX, SCAN4, SCAN8};
use super::types::*;

/// intra 전용 상태
#[derive(Clone, Copy, Default)]
pub struct IntraState {
    /// 원본 `iDecBlockOffsetArray[24]`: 현재 그림 줄 간격 기준 4x4 블록(휘도 16 + Cb 4 + Cr 4)의 MB 안 화소 오프셋
    pub block_offset: [usize; 24],
    /// 원본 `pCurDqLayer->pPred[3]` (`WelsFillRecNeededMbInfo`): 현재 MB 의 Y·U·V 화소 위치 (`pix` 안 오프셋)
    pub pred_off: [usize; 3],
}

// ---------------------------------------------------------------------------------------------------------------------
// 보조
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `WelsClip1`
#[inline]
fn clip1(x: i32) -> u8 {
    x.clamp(0, 255) as u8
}

/// 블록 `w`x`h` 와 그 위·왼쪽 한 줄이 `len` 안에 있는지 (정상 입력에서는 항상 참)
#[inline]
fn fits(len: usize, off: usize, stride: usize, w: usize, h: usize) -> bool {
    stride >= 1 && off > stride && off.saturating_add((h - 1).saturating_mul(stride)).saturating_add(w) <= len
}

/// 블록(폭 `w`)을 줄마다 써 넣는다
#[inline]
fn store(p: &mut [u8], off: usize, stride: usize, w: usize, h: usize, blk: &[u8]) {
    for y in 0..h {
        let d = off + y * stride;
        p[d..d + w].copy_from_slice(&blk[y * w..y * w + w]);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 4x4 휘도 예측 (get_intra_predictor.cpp:51~330)
// ---------------------------------------------------------------------------------------------------------------------

/// 4x4 휘도 예측 (원본 `WelsI4x4LumaPred*_c`, 모드 번호 = `types::I4_PRED_*` — V,H,DC,DDL,DDR,VR,HD,VL,HU,DC_L,DC_T,DC_128,DDL_TOP,VL_TOP).
/// 모르는 모드 번호면 아무것도 안 함.
pub fn pred_i4x4(mode: i8, p: &mut [u8], off: usize, stride: usize) {
    if !fits(p.len(), off, stride, 4, 4) {
        return;
    }
    let top = off - stride;
    let t = |k: usize| i32::from(p[top + k]);
    let l = |y: usize| i32::from(p[off - 1 + y * stride]);
    let tl = i32::from(p[top - 1]);
    let mut blk = [0u8; 16];
    // 줄 4개를 `list` 의 시작 위치 네 곳에서 따온다 (원본 `LD32 (kuiList + n)`)
    let rows = |blk: &mut [u8; 16], list: &[u8], s: [usize; 4]| {
        for y in 0..4 {
            for x in 0..4 {
                blk[y * 4 + x] = list[s[y] + x];
            }
        }
    };
    match mode {
        I4_PRED_V => {
            for y in 0..4 {
                for x in 0..4 {
                    blk[y * 4 + x] = t(x) as u8;
                }
            }
        }
        I4_PRED_H => {
            for y in 0..4 {
                for x in 0..4 {
                    blk[y * 4 + x] = l(y) as u8;
                }
            }
        }
        I4_PRED_DC => {
            let m = ((l(0) + l(1) + l(2) + l(3) + t(0) + t(1) + t(2) + t(3) + 4) >> 3) as u8;
            blk = [m; 16];
        }
        I4_PRED_DC_L => {
            let m = ((l(0) + l(1) + l(2) + l(3) + 2) >> 2) as u8;
            blk = [m; 16];
        }
        I4_PRED_DC_T => {
            let m = ((t(0) + t(1) + t(2) + t(3) + 2) >> 2) as u8;
            blk = [m; 16];
        }
        I4_PRED_DC_128 => blk = [0x80; 16],
        I4_PRED_DDL => {
            let tt = [t(0), t(1), t(2), t(3), t(4), t(5), t(6), t(7)];
            let mut list = [0u8; 8];
            for i in 0..6 {
                list[i] = ((2 + tt[i] + tt[i + 2] + (tt[i + 1] << 1)) >> 2) as u8;
            }
            list[6] = ((2 + tt[6] + tt[7] + (tt[7] << 1)) >> 2) as u8;
            rows(&mut blk, &list, [0, 1, 2, 3]);
        }
        I4_PRED_DDL_TOP => {
            let (t0, t1, t2, t3) = (t(0), t(1), t(2), t(3));
            let t01 = 1 + t0 + t1;
            let t12 = 1 + t1 + t2;
            let t23 = 1 + t2 + t3;
            let t33 = 1 + (t3 << 1);
            let d3 = (t33 >> 1) as u8;
            let list = [((t01 + t12) >> 2) as u8, ((t12 + t23) >> 2) as u8, ((t23 + t33) >> 2) as u8, d3, d3, d3, d3, d3];
            rows(&mut blk, &list, [0, 1, 2, 3]);
        }
        I4_PRED_DDR => {
            let (l0, l1, l2, l3) = (l(0), l(1), l(2), l(3));
            let (t0, t1, t2, t3) = (t(0), t(1), t(2), t(3));
            let tl0 = 1 + tl + l0;
            let lt0 = 1 + tl + t0;
            let t01 = 1 + t0 + t1;
            let t12 = 1 + t1 + t2;
            let t23 = 1 + t2 + t3;
            let l01 = 1 + l0 + l1;
            let l12 = 1 + l1 + l2;
            let l23 = 1 + l2 + l3;
            let ddr0 = ((tl0 + lt0) >> 2) as u8;
            let ddr1 = ((lt0 + t01) >> 2) as u8;
            let ddr2 = ((t01 + t12) >> 2) as u8;
            let ddr3 = ((t12 + t23) >> 2) as u8;
            let ddr4 = ((tl0 + l01) >> 2) as u8;
            let ddr5 = ((l01 + l12) >> 2) as u8;
            let ddr6 = ((l12 + l23) >> 2) as u8;
            let list = [ddr6, ddr5, ddr4, ddr0, ddr1, ddr2, ddr3, 0];
            rows(&mut blk, &list, [3, 2, 1, 0]);
        }
        I4_PRED_VL => {
            let tt = [t(0), t(1), t(2), t(3), t(4), t(5), t(6)];
            let s = |i: usize| 1 + tt[i] + tt[i + 1]; // kuiT01 ~ kuiT56
            let list = [
                (s(0) >> 1) as u8,
                (s(1) >> 1) as u8,
                (s(2) >> 1) as u8,
                (s(3) >> 1) as u8,
                (s(4) >> 1) as u8,
                ((s(0) + s(1)) >> 2) as u8,
                ((s(1) + s(2)) >> 2) as u8,
                ((s(2) + s(3)) >> 2) as u8,
                ((s(3) + s(4)) >> 2) as u8,
                ((s(4) + s(5)) >> 2) as u8,
            ];
            rows(&mut blk, &list, [0, 5, 1, 6]);
        }
        I4_PRED_VL_TOP => {
            let (t0, t1, t2, t3) = (t(0), t(1), t(2), t(3));
            let t01 = 1 + t0 + t1;
            let t12 = 1 + t1 + t2;
            let t23 = 1 + t2 + t3;
            let t33 = 1 + (t3 << 1);
            let vl0 = (t01 >> 1) as u8;
            let vl1 = (t12 >> 1) as u8;
            let vl2 = (t23 >> 1) as u8;
            let vl3 = (t33 >> 1) as u8;
            let vl4 = ((t01 + t12) >> 2) as u8;
            let vl5 = ((t12 + t23) >> 2) as u8;
            let vl6 = ((t23 + t33) >> 2) as u8;
            let vl7 = vl3;
            let list = [vl0, vl1, vl2, vl3, vl3, vl4, vl5, vl6, vl7, vl7];
            rows(&mut blk, &list, [0, 5, 1, 6]);
        }
        I4_PRED_VR => {
            let (l0, l1, l2) = (l(0), l(1), l(2));
            let (t0, t1, t2, t3) = (t(0), t(1), t(2), t(3));
            let vr0 = ((1 + tl + t0) >> 1) as u8;
            let vr1 = ((1 + t0 + t1) >> 1) as u8;
            let vr2 = ((1 + t1 + t2) >> 1) as u8;
            let vr3 = ((1 + t2 + t3) >> 1) as u8;
            let vr4 = ((2 + l0 + (tl << 1) + t0) >> 2) as u8;
            let vr5 = ((2 + tl + (t0 << 1) + t1) >> 2) as u8;
            let vr6 = ((2 + t0 + (t1 << 1) + t2) >> 2) as u8;
            let vr7 = ((2 + t1 + (t2 << 1) + t3) >> 2) as u8;
            let vr8 = ((2 + tl + (l0 << 1) + l1) >> 2) as u8;
            let vr9 = ((2 + l0 + (l1 << 1) + l2) >> 2) as u8;
            let list = [vr8, vr0, vr1, vr2, vr3, vr9, vr4, vr5, vr6, vr7];
            rows(&mut blk, &list, [1, 6, 0, 5]);
        }
        I4_PRED_HU => {
            let (l0, l1, l2, l3) = (l(0), l(1), l(2), l(3));
            let l01 = 1 + l0 + l1;
            let l12 = 1 + l1 + l2;
            let l23 = 1 + l2 + l3;
            let l3b = l3 as u8;
            let list = [
                (l01 >> 1) as u8,
                ((l01 + l12) >> 2) as u8,
                (l12 >> 1) as u8,
                ((l12 + l23) >> 2) as u8,
                (l23 >> 1) as u8,
                ((1 + l23 + (l3 << 1)) >> 2) as u8,
                l3b,
                l3b,
                l3b,
                l3b,
            ];
            rows(&mut blk, &list, [0, 2, 4, 6]);
        }
        I4_PRED_HD => {
            let (l0, l1, l2, l3) = (l(0), l(1), l(2), l(3));
            let (t0, t1, t2) = (t(0), t(1), t(2));
            let tl0 = 1 + tl + l0;
            let lt0 = 1 + tl + t0;
            let t01 = 1 + t0 + t1;
            let t12 = 1 + t1 + t2;
            let l01 = 1 + l0 + l1;
            let l12 = 1 + l1 + l2;
            let l23 = 1 + l2 + l3;
            let hd0 = (tl0 >> 1) as u8;
            let hd1 = ((tl0 + lt0) >> 2) as u8;
            let hd2 = ((lt0 + t01) >> 2) as u8;
            let hd3 = ((t01 + t12) >> 2) as u8;
            let hd4 = (l01 >> 1) as u8;
            let hd5 = ((tl0 + l01) >> 2) as u8;
            let hd6 = (l12 >> 1) as u8;
            let hd7 = ((l01 + l12) >> 2) as u8;
            let hd8 = (l23 >> 1) as u8;
            let hd9 = ((l12 + l23) >> 2) as u8;
            let list = [hd8, hd9, hd6, hd7, hd4, hd5, hd0, hd1, hd2, hd3];
            rows(&mut blk, &list, [6, 4, 2, 0]);
        }
        _ => return,
    }
    store(p, off, stride, 4, 4, &blk);
}

// ---------------------------------------------------------------------------------------------------------------------
// 8x8 휘도 예측 (get_intra_predictor.cpp:331~790) — 이웃을 [1 2 1] 로 거른 뒤 예측 (H.264 8.3.2.2.1)
// ---------------------------------------------------------------------------------------------------------------------

/// 위쪽 거른 값 8개 `uiPixelFilterT[0..8]` (원본 V/DC/DDR/VR/HD 와 같은 식; `tl_avail` 거짓이면 `T[0]` 는 좌상 없이, `tr_avail` 거짓이면 `T[7]` 는 우상 없이)
fn filter_top8(p: &[u8], off: usize, stride: usize, tl_avail: bool, tr_avail: bool) -> [i32; 8] {
    let top = off - stride;
    let t = |k: usize| i32::from(p[top + k]);
    let mut f = [0i32; 8];
    f[0] = if tl_avail { (i32::from(p[top - 1]) + (t(0) << 1) + t(1) + 2) >> 2 } else { (t(0) * 3 + t(1) + 2) >> 2 };
    for i in 1..7 {
        f[i] = (t(i - 1) + (t(i) << 1) + t(i + 1) + 2) >> 2;
    }
    f[7] = if tr_avail { (t(6) + (t(7) << 1) + t(8) + 2) >> 2 } else { (t(6) + t(7) * 3 + 2) >> 2 };
    f
}

/// 왼쪽 거른 값 8개 `uiPixelFilterL[0..8]` (`tl_avail` 거짓이면 `L[0]` 는 좌상 없이)
fn filter_left8(p: &[u8], off: usize, stride: usize, tl_avail: bool) -> [i32; 8] {
    let l = |y: usize| i32::from(p[off - 1 + y * stride]);
    let mut f = [0i32; 8];
    f[0] = if tl_avail { (i32::from(p[off - stride - 1]) + (l(0) << 1) + l(1) + 2) >> 2 } else { (l(0) * 3 + l(1) + 2) >> 2 };
    for i in 1..7 {
        f[i] = (l(i - 1) + (l(i) << 1) + l(i + 1) + 2) >> 2;
    }
    f[7] = (l(6) + l(7) * 3 + 2) >> 2;
    f
}

/// 좌상 거른 값 `uiPixelFilterTL`
fn filter_tl8(p: &[u8], off: usize, stride: usize) -> i32 {
    (i32::from(p[off - 1]) + (i32::from(p[off - stride - 1]) << 1) + i32::from(p[off - stride]) + 2) >> 2
}

/// 위쪽 거른 값 16개 (DDL·VL: 우상까지). `top_right` 참이면 원본 `…DDL_c`/`…VL_c` (우상 8개를 그대로 거름, `T[15]` 는 끝 처리),
/// 거짓이면 `…DDLTop_c`/`…VLTop_c` (우상은 `p[7,-1]` 로 대체)
fn filter_top16(p: &[u8], off: usize, stride: usize, tl_avail: bool, top_right: bool) -> [i32; 16] {
    let top = off - stride;
    let t = |k: usize| i32::from(p[top + k]);
    let mut f = [0i32; 16];
    f[0] = if tl_avail { (i32::from(p[top - 1]) + (t(0) << 1) + t(1) + 2) >> 2 } else { (t(0) * 3 + t(1) + 2) >> 2 };
    if top_right {
        for i in 1..15 {
            f[i] = (t(i - 1) + (t(i) << 1) + t(i + 1) + 2) >> 2;
        }
        f[15] = (t(14) + t(15) * 3 + 2) >> 2;
    } else {
        for i in 1..7 {
            f[i] = (t(i - 1) + (t(i) << 1) + t(i + 1) + 2) >> 2;
        }
        f[7] = (t(6) + t(7) * 3 + 2) >> 2;
        for v in f.iter_mut().skip(8) {
            *v = t(7);
        }
    }
    f
}

/// 8x8 휘도 예측 (원본 `WelsI8x8LumaPred*_c`, 필터링된 이웃 사용, `tl_avail`·`tr_avail` = 좌상·우상 사용 가능).
/// 모드 번호 = `types::I4_PRED_*` (14가지 모두). 모르는 모드면 아무것도 안 함.
pub fn pred_i8x8(mode: i8, p: &mut [u8], off: usize, stride: usize, tl_avail: bool, tr_avail: bool) {
    if !fits(p.len(), off, stride, 8, 8) {
        return;
    }
    let mut blk = [0u8; 64];
    match mode {
        I4_PRED_V => {
            let ft = filter_top8(p, off, stride, tl_avail, tr_avail);
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = ft[x] as u8;
                }
            }
        }
        I4_PRED_H => {
            let fl = filter_left8(p, off, stride, tl_avail);
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = fl[y] as u8;
                }
            }
        }
        I4_PRED_DC => {
            let fl = filter_left8(p, off, stride, tl_avail);
            let ft = filter_top8(p, off, stride, tl_avail, tr_avail);
            let mut total: u32 = 0;
            for i in 0..8 {
                total += fl[i] as u32 + ft[i] as u32;
            }
            blk = [((total + 8) >> 4) as u8; 64];
        }
        I4_PRED_DC_L => {
            let fl = filter_left8(p, off, stride, tl_avail);
            let total: u32 = fl.iter().map(|&v| v as u32).sum();
            blk = [((total + 4) >> 3) as u8; 64];
        }
        I4_PRED_DC_T => {
            let ft = filter_top8(p, off, stride, tl_avail, tr_avail);
            let total: u32 = ft.iter().map(|&v| v as u32).sum();
            blk = [((total + 4) >> 3) as u8; 64];
        }
        I4_PRED_DC_128 => blk = [0x80; 64],
        I4_PRED_DDL | I4_PRED_DDL_TOP => {
            let f = filter_top16(p, off, stride, tl_avail, mode == I4_PRED_DDL);
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = if y == 7 && x == 7 {
                        ((f[14] + 3 * f[15] + 2) >> 2) as u8
                    } else {
                        ((f[y + x] + (f[y + x + 1] << 1) + f[y + x + 2] + 2) >> 2) as u8
                    };
                }
            }
        }
        I4_PRED_DDR => {
            // 좌상·위·왼쪽은 항상 사용 가능한 모드: T[0]·L[0] 는 좌상을 쓰는 식
            let tlf = filter_tl8(p, off, stride);
            let fl = filter_left8(p, off, stride, true);
            let ft = filter_top8(p, off, stride, true, tr_avail);
            for i in 0..8usize {
                for j in 0..8usize {
                    let v = if j + 1 < i {
                        // x < y-1 (8-98)
                        (fl[i - j - 2] + (fl[i - j - 1] << 1) + fl[i - j] + 2) >> 2
                    } else if j + 1 == i {
                        (tlf + (fl[0] << 1) + fl[1] + 2) >> 2
                    } else if j == i {
                        (ft[0] + (tlf << 1) + fl[0] + 2) >> 2
                    } else if j == i + 1 {
                        (tlf + (ft[0] << 1) + ft[1] + 2) >> 2
                    } else {
                        // x > y+1 (8-97)
                        (ft[j - i - 2] + (ft[j - i - 1] << 1) + ft[j - i] + 2) >> 2
                    };
                    blk[i * 8 + j] = v as u8;
                }
            }
        }
        I4_PRED_VL | I4_PRED_VL_TOP => {
            let f = filter_top16(p, off, stride, tl_avail, mode == I4_PRED_VL);
            for y in 0..8usize {
                for x in 0..8usize {
                    let k = x + (y >> 1);
                    blk[y * 8 + x] = if y & 1 == 0 { ((f[k] + f[k + 1] + 1) >> 1) as u8 } else { ((f[k] + (f[k + 1] << 1) + f[k + 2] + 2) >> 2) as u8 };
                }
            }
        }
        I4_PRED_VR => {
            let tlf = filter_tl8(p, off, stride);
            let fl = filter_left8(p, off, stride, true);
            let ft = filter_top8(p, off, stride, true, tr_avail);
            for i in 0..8i32 {
                for j in 0..8i32 {
                    let vr = (j << 1) - i;
                    let div = j - (i >> 1);
                    let v = if vr >= 0 {
                        if vr & 1 == 0 {
                            if div > 0 {
                                (ft[(div - 1) as usize] + ft[div as usize] + 1) >> 1
                            } else {
                                (tlf + ft[0] + 1) >> 1
                            }
                        } else if div > 1 {
                            (ft[(div - 2) as usize] + (ft[(div - 1) as usize] << 1) + ft[div as usize] + 2) >> 2
                        } else {
                            (tlf + (ft[0] << 1) + ft[1] + 2) >> 2
                        }
                    } else if vr == -1 {
                        (fl[0] + (tlf << 1) + ft[0] + 2) >> 2
                    } else if vr < -2 {
                        (fl[(-vr - 1) as usize] + (fl[(-vr - 2) as usize] << 1) + fl[(-vr - 3) as usize] + 2) >> 2
                    } else {
                        (fl[1] + (fl[0] << 1) + tlf + 2) >> 2
                    };
                    blk[(i * 8 + j) as usize] = v as u8;
                }
            }
        }
        I4_PRED_HU => {
            let fl = filter_left8(p, off, stride, tl_avail);
            for i in 0..8usize {
                for j in 0..8usize {
                    let hu = j + (i << 1);
                    let v = if hu < 13 {
                        let k = hu >> 1;
                        if hu & 1 == 0 {
                            (fl[k] + fl[k + 1] + 1) >> 1
                        } else {
                            (fl[k] + (fl[k + 1] << 1) + fl[k + 2] + 2) >> 2
                        }
                    } else if hu == 13 {
                        (fl[6] + 3 * fl[7] + 2) >> 2
                    } else {
                        fl[7]
                    };
                    blk[i * 8 + j] = v as u8;
                }
            }
        }
        I4_PRED_HD => {
            let tlf = filter_tl8(p, off, stride);
            let fl = filter_left8(p, off, stride, true);
            let ft = filter_top8(p, off, stride, true, tr_avail);
            for i in 0..8i32 {
                for j in 0..8i32 {
                    let hd = (i << 1) - j;
                    let div = i - (j >> 1);
                    let v = if hd >= 0 {
                        if hd & 1 == 0 {
                            if div == 0 {
                                (tlf + fl[0] + 1) >> 1
                            } else {
                                (fl[(div - 1) as usize] + fl[div as usize] + 1) >> 1
                            }
                        } else if div == 1 {
                            (tlf + (fl[0] << 1) + fl[1] + 2) >> 2
                        } else {
                            (fl[(div - 2) as usize] + (fl[(div - 1) as usize] << 1) + fl[div as usize] + 2) >> 2
                        }
                    } else if hd == -1 {
                        (fl[0] + (tlf << 1) + ft[0] + 2) >> 2
                    } else if hd < -2 {
                        (ft[(-hd - 1) as usize] + (ft[(-hd - 2) as usize] << 1) + ft[(-hd - 3) as usize] + 2) >> 2
                    } else {
                        (ft[1] + (ft[0] << 1) + tlf + 2) >> 2
                    };
                    blk[(i * 8 + j) as usize] = v as u8;
                }
            }
        }
        _ => return,
    }
    store(p, off, stride, 8, 8, &blk);
}

// ---------------------------------------------------------------------------------------------------------------------
// 16x16 휘도 · 색차 예측 (get_intra_predictor.cpp:858~1157)
// ---------------------------------------------------------------------------------------------------------------------

/// 평면 예측의 화소 읽기: 위쪽 줄 `col`(-1 = 좌상), 왼쪽 열 `row`(-1 = 좌상) — 원본 `pTop[k]`·`pLeft[k*stride]` (음수 첨자 포함)
#[inline]
fn top_at(p: &[u8], off: usize, stride: usize, col: i32) -> i32 {
    i32::from(p[(off as isize - stride as isize + col as isize) as usize])
}
#[inline]
fn left_at(p: &[u8], off: usize, stride: usize, row: i32) -> i32 {
    i32::from(p[(off as isize - 1 + row as isize * stride as isize) as usize])
}

/// 16x16 휘도 예측 (원본 `WelsI16x16LumaPred*_c`, 모드 = `types::I16_PRED_*`). 모르는 모드면 아무것도 안 함.
pub fn pred_i16x16(mode: i8, p: &mut [u8], off: usize, stride: usize) {
    if !fits(p.len(), off, stride, 16, 16) {
        return;
    }
    let mut blk = [0u8; 256];
    match mode {
        I16_PRED_V => {
            for y in 0..16 {
                for x in 0..16 {
                    blk[y * 16 + x] = top_at(p, off, stride, x as i32) as u8;
                }
            }
        }
        I16_PRED_H => {
            for y in 0..16 {
                let v = left_at(p, off, stride, y as i32) as u8;
                for x in 0..16 {
                    blk[y * 16 + x] = v;
                }
            }
        }
        I16_PRED_DC => {
            let mut sum = 0i32;
            for i in 0..16 {
                sum += left_at(p, off, stride, i) + top_at(p, off, stride, i);
            }
            blk = [((16 + sum) >> 5) as u8; 256];
        }
        I16_PRED_DC_T => {
            let mut sum = 0i32;
            for i in 0..16 {
                sum += top_at(p, off, stride, i);
            }
            blk = [((8 + sum) >> 4) as u8; 256];
        }
        I16_PRED_DC_L => {
            let mut sum = 0i32;
            for i in 0..16 {
                sum += left_at(p, off, stride, i);
            }
            blk = [((8 + sum) >> 4) as u8; 256];
        }
        I16_PRED_DC_128 => blk = [0x80; 256],
        I16_PRED_P => {
            let mut h = 0i32;
            let mut v = 0i32;
            for i in 0..8 {
                h += (i + 1) * (top_at(p, off, stride, 8 + i) - top_at(p, off, stride, 6 - i));
                v += (i + 1) * (left_at(p, off, stride, 8 + i) - left_at(p, off, stride, 6 - i));
            }
            let a = (left_at(p, off, stride, 15) + top_at(p, off, stride, 15)) << 4;
            let b = (5 * h + 32) >> 6;
            let c = (5 * v + 32) >> 6;
            for i in 0..16i32 {
                for j in 0..16i32 {
                    blk[(i * 16 + j) as usize] = clip1((a + b * (j - 7) + c * (i - 7) + 16) >> 5);
                }
            }
        }
        _ => return,
    }
    store(p, off, stride, 16, 16, &blk);
}

/// 색차 8x8 예측 (원본 `WelsIChromaPred*_c`, 모드 = `types::C_PRED_*`). 모르는 모드면 아무것도 안 함.
pub fn pred_chroma(mode: i8, p: &mut [u8], off: usize, stride: usize) {
    if !fits(p.len(), off, stride, 8, 8) {
        return;
    }
    let mut blk = [0u8; 64];
    match mode {
        C_PRED_V => {
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = top_at(p, off, stride, x as i32) as u8;
                }
            }
        }
        C_PRED_H => {
            for y in 0..8 {
                let v = left_at(p, off, stride, y as i32) as u8;
                for x in 0..8 {
                    blk[y * 8 + x] = v;
                }
            }
        }
        C_PRED_P => {
            let mut h = 0i32;
            let mut v = 0i32;
            for i in 0..4 {
                h += (i + 1) * (top_at(p, off, stride, 4 + i) - top_at(p, off, stride, 2 - i));
                v += (i + 1) * (left_at(p, off, stride, 4 + i) - left_at(p, off, stride, 2 - i));
            }
            let a = (left_at(p, off, stride, 7) + top_at(p, off, stride, 7)) << 4;
            let b = (17 * h + 16) >> 5;
            let c = (17 * v + 16) >> 5;
            for i in 0..8i32 {
                for j in 0..8i32 {
                    blk[(i * 8 + j) as usize] = clip1((a + b * (j - 3) + c * (i - 3) + 16) >> 5);
                }
            }
        }
        C_PRED_DC => {
            let t = |k: i32| top_at(p, off, stride, k);
            let l = |k: i32| left_at(p, off, stride, k);
            let m1 = ((t(0) + t(1) + t(2) + t(3) + l(0) + l(1) + l(2) + l(3) + 4) >> 3) as u8;
            let sum2 = t(4) + t(5) + t(6) + t(7);
            let sum3 = l(4) + l(5) + l(6) + l(7);
            let m2 = ((sum2 + 2) >> 2) as u8;
            let m3 = ((sum3 + 2) >> 2) as u8;
            let m4 = ((sum2 + sum3 + 4) >> 3) as u8;
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = match (y < 4, x < 4) {
                        (true, true) => m1,
                        (true, false) => m2,
                        (false, true) => m3,
                        (false, false) => m4,
                    };
                }
            }
        }
        C_PRED_DC_L => {
            let l = |k: i32| left_at(p, off, stride, k);
            let up = ((l(0) + l(1) + l(2) + l(3) + 2) >> 2) as u8;
            let dn = ((l(4) + l(5) + l(6) + l(7) + 2) >> 2) as u8;
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = if y < 4 { up } else { dn };
                }
            }
        }
        C_PRED_DC_T => {
            let t = |k: i32| top_at(p, off, stride, k);
            let m1 = ((t(0) + t(1) + t(2) + t(3) + 2) >> 2) as u8;
            let m2 = ((t(4) + t(5) + t(6) + t(7) + 2) >> 2) as u8;
            for y in 0..8 {
                for x in 0..8 {
                    blk[y * 8 + x] = if x < 4 { m1 } else { m2 };
                }
            }
        }
        C_PRED_DC_128 => blk = [0x80; 64],
        _ => return,
    }
    store(p, off, stride, 8, 8, &blk);
}

// ---------------------------------------------------------------------------------------------------------------------
// 역변환 (decode_mb_aux.cpp, decode_slice.cpp, decoder.cpp)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `IdctResAddPred_c` (decode_mb_aux.cpp:42): 4x4 역변환 + 예측에 더하기 (`rs` = 16개 계수, 래스터 순서). 계수 배열은 바꾸지 않는다 (원본 `pRs` 불변).
/// 중간값 `iSrc[16]` 은 원본이 `int16_t` 이므로 16비트로 자른다.
pub fn idct_res_add_pred(pred: &mut [u8], off: usize, stride: usize, rs: &mut [i16]) {
    if rs.len() < 16 || stride < 1 || off.saturating_add(3 * stride).saturating_add(4) > pred.len() {
        return;
    }
    // 본체는 msx-simd (구조조정 P6): 스칼라 판 = 옮기기 전 이 자리의 원본 이식 글자 그대로, SSE2 판은 비트까지 같음
    msx_simd::h264mc::idct4_add(pred, off, stride, &rs[..16]);
}

/// 원본 `IdctResAddPred8x8_c` (decode_mb_aux.cpp:79): 8x8 역변환(가로 → 세로) + 예측에 더하기. `rs` = 64개 계수 (래스터), 바뀌지 않음.
pub fn idct_res_add_pred8x8(pred: &mut [u8], off: usize, stride: usize, rs: &mut [i16]) {
    if rs.len() < 64 || stride < 1 || off.saturating_add(7 * stride).saturating_add(8) > pred.len() {
        return;
    }
    // 본체는 msx-simd (구조조정 P6): 가로·세로 1차원 변환의 16비트 자르기까지 스칼라 판(옮기기 전 이 자리의 코드)과 SSE2 판이 비트까지 같음
    msx_simd::h264mc::idct8_add(pred, off, stride, &rs[..64]);
}

/// 원본 `IdctFourResAddPred_<IdctResAddPred_c>` (decoder.cpp:1025): 4x4 블록 네 개(왼위·오른위·왼아래·오른아래) — `nzc` 칸 `[0],[1],[4],[5]` 중 0 이 아니거나
/// 해당 블록 DC 계수(`rs[0]`,`rs[16]`,`rs[32]`,`rs[48]`)가 0 이 아닌 것만. `rs` 는 이 8x8 영역의 계수 64개 (블록당 16), `nzc` 는 기준 칸부터의 조각 (6칸 이상).
pub fn idct_four_res_add_pred(pred: &mut [u8], off: usize, stride: usize, rs: &mut [i16], nzc: &[i8]) {
    if rs.len() < 64 || nzc.len() < 6 {
        return;
    }
    if nzc[0] != 0 || rs[0] != 0 {
        idct_res_add_pred(pred, off, stride, &mut rs[0..16]);
    }
    if nzc[1] != 0 || rs[16] != 0 {
        idct_res_add_pred(pred, off + 4, stride, &mut rs[16..32]);
    }
    if nzc[4] != 0 || rs[32] != 0 {
        idct_res_add_pred(pred, off + 4 * stride, stride, &mut rs[32..48]);
    }
    if nzc[5] != 0 || rs[48] != 0 {
        idct_res_add_pred(pred, off + 4 * stride + 4, stride, &mut rs[48..64]);
    }
}

/// 원본 `WelsLumaDcDequantIdct` (decode_slice.cpp:246): I16x16 휘도 DC 의 역변환(4x4 아다마르) + 역양자화. 결과는 각 4x4 블록의 첫 계수 자리(`block[16*n]`, n = 블록 번호)에 써진다 (`block` 은 256개 이상).
/// `dequant_dc` = 원본 `kiQMul` 그 자체: 스케일링 리스트를 쓰면 `pDequant_coeff4x4[0][qp][0]`, 아니면 `g_kuiDequantCoeff[qp][0] << 4` (= `tables::DEQUANT_COEFF[qp][0] << 4`).
/// `qp` 는 원본에서도 `kiQMul` 계산에만 쓰이므로 여기서는 쓰이지 않는다 (서명 유지용).
pub fn luma_dc_dequant_idct(block: &mut [i16], _qp: i32, dequant_dc: u16) {
    if block.len() < 256 {
        return;
    }
    const STRIDE: usize = 16;
    const X_OFF: [usize; 4] = [0, STRIDE, STRIDE << 2, 5 * STRIDE];
    const Y_OFF: [usize; 4] = [0, STRIDE << 1, STRIDE << 3, 10 * STRIDE];
    let q = i32::from(dequant_dc);
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let o = Y_OFF[i];
        let x1 = o + X_OFF[2];
        let x2 = STRIDE + o;
        let x3 = o + X_OFF[3];
        let z0 = i32::from(block[o]) + i32::from(block[x1]);
        let z1 = i32::from(block[o]) - i32::from(block[x1]);
        let z2 = i32::from(block[x2]) - i32::from(block[x3]);
        let z3 = i32::from(block[x2]) + i32::from(block[x3]);
        let i4 = i << 2;
        tmp[i4] = z0 + z3;
        tmp[i4 + 1] = z1 + z2;
        tmp[i4 + 2] = z1 - z2;
        tmp[i4 + 3] = z0 - z3;
    }
    let sc = |z: i32| (z.wrapping_mul(q).wrapping_add(1 << 5) >> 6) as i16;
    for i in 0..4 {
        let o = X_OFF[i];
        let i4 = 4 + i;
        let z0 = tmp[i] + tmp[4 + i4];
        let z1 = tmp[i] - tmp[4 + i4];
        let z2 = tmp[i4] - tmp[8 + i4];
        let z3 = tmp[i4] + tmp[8 + i4];
        block[o] = sc(z0 + z3);
        block[Y_OFF[1] + o] = sc(z1 + z2);
        block[Y_OFF[2] + o] = sc(z1 - z2);
        block[Y_OFF[3] + o] = sc(z0 - z3);
    }
}

/// 원본 `WelsChromaDcIdct` (decode_slice.cpp:359): 색차 DC 2x2 아다마르. `block[0]`,`[16]`,`[32]`,`[48]` 이 입력이자 출력 (49개 이상 필요).
pub fn chroma_dc_idct(block: &mut [i16]) {
    if block.len() < 49 {
        return;
    }
    let mut a = i32::from(block[0]);
    let b = i32::from(block[16]);
    let c = i32::from(block[32]);
    let d = i32::from(block[48]);
    let e = a - b;
    a += b;
    let b2 = c - d;
    let c2 = c + d;
    block[0] = (a + c2) as i16;
    block[16] = (e + b2) as i16;
    block[32] = (a - c2) as i16;
    block[48] = (e - b2) as i16;
}

/// 원본 `GetI4LumaIChromaAddrTable` (decode_mb_aux.cpp:169): 블록 번호 → MB 안 화소 오프셋. 휘도 16개(Z-순서), Cb 4개, Cr 4개 (색차는 `uv_stride`).
pub fn block_offset_table(y_stride: usize, uv_stride: usize) -> [usize; 24] {
    let mut t = [0usize; 24];
    let scan0 = usize::from(SCAN8[0]);
    for i in 0..16 {
        let a = usize::from(SCAN8[i]) - scan0;
        t[i] = ((a & 7) + y_stride * (a >> 3)) << 2;
    }
    for i in 0..4 {
        let a = usize::from(SCAN8[i]) - scan0;
        let v = ((a & 7) + uv_stride * (a >> 3)) << 2;
        t[16 + i] = v;
        t[20 + i] = v;
    }
    t
}

// ---------------------------------------------------------------------------------------------------------------------
// Dec 층
// ---------------------------------------------------------------------------------------------------------------------
impl Dec<'_> {
    /// 현재 복원 중인 그림 번호 (원본 `pCtx->pDec`)
    fn cur_pic_index(&self) -> Option<usize> {
        let p = self.dec_pic.or(self.dq.dec)? as usize;
        if p < self.pics.len() {
            Some(p)
        } else {
            None
        }
    }

    /// 원본 `GetI4LumaIChromaAddrTable` (decode_mb_aux.cpp:169) 를 현재 그림 줄 간격으로 (`iDecBlockOffsetArray`) — 슬라이스 시작에 dcore 가 부름.
    /// (`rec_*` 는 이 표에 기대지 않고 같은 계산을 직접 하므로 부르지 않아도 결과는 같다.)
    pub fn init_dec_block_offsets(&mut self) {
        if let Some(p) = self.cur_pic_index() {
            let ls = self.pics[p].linesize;
            self.intra.block_offset = block_offset_table(ls[0].max(0) as usize, ls[1].max(0) as usize);
        }
    }

    /// 원본 `WelsFillRecNeededMbInfo` (rec_mb.cpp:47): 현재 MB(`dq.mb_x`,`dq.mb_y`)의 줄 간격·화소 위치를 정한다 (`output` 참일 때만 위치 갱신).
    pub fn fill_rec_needed_mb_info(&mut self, output: bool) {
        if let Some((off, ls, cs)) = self.mb_pred_offsets() {
            self.dq.luma_stride = ls as i32;
            self.dq.chroma_stride = cs as i32;
            if output {
                self.intra.pred_off = off;
            }
        }
    }

    /// 현재 MB 의 (Y·U·V 화소 위치, 휘도 줄 간격, 색차 줄 간격)
    fn mb_pred_offsets(&self) -> Option<([usize; 3], usize, usize)> {
        let pic = &self.pics[self.cur_pic_index()?];
        let ls = pic.linesize[0];
        let cs = pic.linesize[1];
        if ls <= 0 || cs <= 0 || self.dq.mb_x < 0 || self.dq.mb_y < 0 {
            return None;
        }
        let (x, y) = (self.dq.mb_x as usize, self.dq.mb_y as usize);
        let (ls, cs) = (ls as usize, cs as usize);
        let y0 = pic.data_off[0] + ((y * ls + x) << 4);
        let u0 = pic.data_off[1] + ((y * cs + x) << 3);
        let v0 = pic.data_off[2] + ((y * cs + x) << 3);
        Some(([y0, u0, v0], ls, cs))
    }

    /// 원본 `WelsMbIntraPredictionConstruction` (decode_slice.cpp:288): 현재 MB(`self.dq.mb_xy_index`)가 I16x16/I8x8/I4x4 면 해당 `rec_*` 로 복원. `output` = 원본 `bOutput`
    pub fn mb_intra_prediction_construction(&mut self, output: bool) -> R<()> {
        let mb_xy = self.dq.mb_xy_index;
        if mb_xy < 0 {
            return Err(ERR_INFO_INVALID_ACCESS);
        }
        let mb_xy = mb_xy as usize;
        self.fill_rec_needed_mb_info(output);
        let pic = self.cur_pic_index().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let t = self.pic_mb.get(pic * self.pic_mb_count + mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?.mb_type;
        if t & MB_TYPE_INTRA16X16 != 0 {
            self.rec_i16x16_mb(mb_xy)
        } else if t & MB_TYPE_INTRA8X8 != 0 {
            self.rec_i8x8_mb(mb_xy)
        } else if t & MB_TYPE_INTRA4X4 != 0 {
            self.rec_i4x4_mb(mb_xy)
        } else {
            Ok(())
        }
    }

    /// 원본 `RecI4x4Mb` (rec_mb.cpp:117): 휘도 4x4 예측+잔차 16 블록 + 색차
    pub fn rec_i4x4_mb(&mut self, mb_xy: usize) -> R<()> {
        self.rec_i4x4_luma(mb_xy)?;
        self.rec_i4x4_chroma(mb_xy)
    }

    /// 원본 `RecI8x8Mb` (rec_mb.cpp:64)
    pub fn rec_i8x8_mb(&mut self, mb_xy: usize) -> R<()> {
        self.rec_i8x8_luma(mb_xy)?;
        self.rec_i4x4_chroma(mb_xy)
    }

    /// 원본 `RecI16x16Mb` (rec_mb.cpp:179)
    pub fn rec_i16x16_mb(&mut self, mb_xy: usize) -> R<()> {
        let ([y0, _, _], ys, _) = self.mb_pred_offsets().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mi = *self.mbs.get(mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let cbase = mb_xy.checked_mul(MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        // 휘도: 16x16 예측 + 8x8 네 덩어리 (왼위·오른위·왼아래·오른아래)
        pred_i16x16(mi.intra_pred_mode[7], self.pix, y0, ys);
        let rs = self.coef.get_mut(cbase..cbase + MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        idct_four_res_add_pred(self.pix, y0, ys, &mut rs[0..64], &mi.nzc[0..]);
        idct_four_res_add_pred(self.pix, y0 + 8, ys, &mut rs[64..128], &mi.nzc[2..]);
        idct_four_res_add_pred(self.pix, y0 + 8 * ys, ys, &mut rs[128..192], &mi.nzc[8..]);
        idct_four_res_add_pred(self.pix, y0 + 8 * ys + 8, ys, &mut rs[192..256], &mi.nzc[10..]);
        self.rec_i4x4_chroma_pred_only(mb_xy)?;
        self.rec_chroma(mb_xy)
    }

    /// 원본 `RecChroma` (rec_mb.cpp:1062): 색차 잔차 더하기 (`cbp >> 4` 가 1 또는 2 일 때). 예측은 이미 되어 있어야 함.
    pub fn rec_chroma(&mut self, mb_xy: usize) -> R<()> {
        let ([_, u0, v0], _, cs) = self.mb_pred_offsets().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mi = *self.mbs.get(mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let cbp_c = (mi.cbp as u8) >> 4;
        if cbp_c == 1 || cbp_c == 2 {
            let cbase = mb_xy.checked_mul(MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
            let rs = self.coef.get_mut(cbase..cbase + MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
            idct_four_res_add_pred(self.pix, u0, cs, &mut rs[256..320], &mi.nzc[16..]);
            idct_four_res_add_pred(self.pix, v0, cs, &mut rs[320..384], &mi.nzc[18..]);
        }
        Ok(())
    }

    /// 원본 `RecI4x4Luma` (rec_mb.cpp:127)
    fn rec_i4x4_luma(&mut self, mb_xy: usize) -> R<()> {
        let ([y0, _, _], ys, cs) = self.mb_pred_offsets().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mi = *self.mbs.get(mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let cbase = mb_xy.checked_mul(MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let bo = block_offset_table(ys, cs);
        let rs = self.coef.get_mut(cbase..cbase + MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        for i in 0..16 {
            let o = y0 + bo[i];
            let mode = mi.intra4x4_final_mode[usize::from(SCAN4[i])];
            pred_i4x4(mode, self.pix, o, ys);
            if mi.nzc[usize::from(MB_NON_ZERO_COUNT_IDX[i])] != 0 {
                idct_res_add_pred(self.pix, o, ys, &mut rs[i << 4..(i << 4) + 16]);
            }
        }
        Ok(())
    }

    /// 원본 `RecI8x8Luma` (rec_mb.cpp:73). `intra_nxn_avail_flag` 비트 (원본 주석 "Top-Right : Left : Top-Left : Top" = 0x08·0x04·0x02·0x01) 를 원본 식 그대로
    /// 8x8 블록 네 개의 (좌상, 우상) 사용 가능으로 바꾼다.
    fn rec_i8x8_luma(&mut self, mb_xy: usize) -> R<()> {
        let ([y0, _, _], ys, cs) = self.mb_pred_offsets().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mi = *self.mbs.get(mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let cbase = mb_xy.checked_mul(MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        let bo = block_offset_table(ys, cs);
        let f = mi.intra_nxn_avail_flag;
        let tl_avail = [f & 0x02 != 0, f & 0x01 != 0, f & 0x04 != 0, true];
        let tr_avail = [f & 0x01 != 0, f & 0x08 != 0, true, false];
        let rs = self.coef.get_mut(cbase..cbase + MB_COEFF_LIST_SIZE).ok_or(ERR_INFO_INVALID_ACCESS)?;
        for i in 0..4 {
            let o = y0 + bo[i << 2];
            let mode = mi.intra4x4_final_mode[usize::from(SCAN4[i << 2])];
            pred_i8x8(mode, self.pix, o, ys, tl_avail[i], tr_avail[i]);
            let idx = usize::from(MB_NON_ZERO_COUNT_IDX[i << 2]);
            if mi.nzc[idx] != 0 || mi.nzc[idx + 1] != 0 || mi.nzc[idx + 4] != 0 || mi.nzc[idx + 5] != 0 {
                idct_res_add_pred8x8(self.pix, o, ys, &mut rs[i << 6..(i << 6) + 64]);
            }
        }
        Ok(())
    }

    /// 원본 `RecI4x4Chroma` (rec_mb.cpp:162): 색차 예측(Cb, Cr 같은 모드) + `RecChroma`
    fn rec_i4x4_chroma(&mut self, mb_xy: usize) -> R<()> {
        self.rec_i4x4_chroma_pred_only(mb_xy)?;
        self.rec_chroma(mb_xy)
    }

    /// 색차 예측만 (Cb, Cr)
    fn rec_i4x4_chroma_pred_only(&mut self, mb_xy: usize) -> R<()> {
        let ([_, u0, v0], _, cs) = self.mb_pred_offsets().ok_or(ERR_INFO_INVALID_ACCESS)?;
        let mode = self.mbs.get(mb_xy).ok_or(ERR_INFO_INVALID_ACCESS)?.chroma_pred_mode;
        pred_chroma(mode, self.pix, u0, cs);
        pred_chroma(mode, self.pix, v0, cs);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 단독 시험 (ARCH.md §7-5): 원본 C 함수 출력과 비교. 기준 = `testdata/video/oh/unit_intra.txt` (`tools/oh_ref/unit_intra_ref.cpp` 가 만듦).
// 입력 생성기(xorshift32·fill_pix·fill_coef)는 C++ 쪽과 한 글자도 다르면 안 된다.
// ---------------------------------------------------------------------------------------------------------------------

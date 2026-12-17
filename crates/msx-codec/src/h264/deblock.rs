// made in Kim.T.W. 수정일 : 2026-11-28
//! 디블로킹 필터 (원본 `h264bsd_deblocking.c`, 일반 C 경로). 그림을 제자리에서 고친다.

use super::QP_C;
use super::image::Image;
use super::macroblock_layer::*;
use super::neighbour::NO_MB;

const ALPHAS: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20, 22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226, 255, 255,
];
const BETAS: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
const TC0: [[u8; 3]; 52] = [
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 1], [0, 0, 1], [0, 0, 1], [0, 0, 1], [0, 1, 1], [0, 1, 1], [1, 1, 1],
    [1, 1, 1], [1, 1, 1], [1, 1, 1], [1, 1, 2], [1, 1, 2], [1, 1, 2], [1, 1, 2], [1, 2, 3],
    [1, 2, 3], [2, 2, 3], [2, 2, 4], [2, 3, 4], [2, 3, 4], [3, 3, 5], [3, 4, 6], [3, 4, 6],
    [4, 5, 7], [4, 5, 8], [4, 6, 9], [5, 7, 10], [6, 8, 11], [6, 8, 13], [7, 10, 14], [8, 11, 16],
    [9, 12, 18], [10, 13, 20], [11, 15, 23], [13, 17, 25],
];
const MB4X4_INDEX: [usize; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];

const FILTER_LEFT_EDGE: u32 = 0x04;
const FILTER_TOP_EDGE: u32 = 0x02;
const FILTER_INNER_EDGE: u32 = 0x01;

const TOP: usize = 0;
const LEFT: usize = 1;
const INNER: usize = 2;

#[derive(Clone, Copy, Default)]
struct Threshold {
    tc0: [u8; 3],
    alpha: u32,
    beta: u32,
}

#[derive(Clone, Copy, Default)]
struct Bs {
    top: [u32; 16],
    left: [u32; 16],
}

fn is_intra(m: &MbStorage) -> bool {
    m.mb_type > P_8X8REF0
}

fn filtering_flags(mbs: &[MbStorage], cur: usize) -> u32 {
    let m = &mbs[cur];
    let mut flags = 0;
    if m.disable_deblocking_filter_idc != 1 {
        flags |= FILTER_INNER_EDGE;
        if m.mb_a != NO_MB && (m.disable_deblocking_filter_idc != 2 || m.slice_id == mbs[m.mb_a as usize].slice_id) {
            flags |= FILTER_LEFT_EDGE;
        }
        if m.mb_b != NO_MB && (m.disable_deblocking_filter_idc != 2 || m.slice_id == mbs[m.mb_b as usize].slice_id) {
            flags |= FILTER_TOP_EDGE;
        }
    }
    flags
}

fn mv_differs(a: Mv, b: Mv) -> bool {
    (i32::from(a.hor) - i32::from(b.hor)).unsigned_abs() >= 4 || (i32::from(a.ver) - i32::from(b.ver)).unsigned_abs() >= 4
}

fn inner_bs(m: &MbStorage, i1: usize, i2: usize) -> u32 {
    if m.total_coeff[i1] != 0 || m.total_coeff[i2] != 0 {
        2
    } else if mv_differs(m.mv[i1], m.mv[i2]) || m.ref_addr[i1 >> 2] != m.ref_addr[i2 >> 2] {
        1
    } else {
        0
    }
}

fn edge_bs(m1: &MbStorage, m2: &MbStorage, i1: usize, i2: usize) -> u32 {
    if m1.total_coeff[i1] != 0 || m2.total_coeff[i2] != 0 {
        2
    } else if m1.ref_addr[i1 >> 2] != m2.ref_addr[i2 >> 2] || mv_differs(m1.mv[i1], m2.mv[i2]) {
        1
    } else {
        0
    }
}

const A_TOP: [(usize, usize, usize); 12] = [(4, 2, 0), (5, 3, 1), (6, 6, 4), (7, 7, 5), (8, 8, 2), (9, 9, 3), (10, 12, 6), (11, 13, 7), (12, 10, 8), (13, 11, 9), (14, 14, 12), (15, 15, 13)];
const A_LEFT: [(usize, usize, usize); 12] = [(1, 1, 0), (2, 4, 1), (3, 5, 4), (5, 3, 2), (6, 6, 3), (7, 7, 6), (9, 9, 8), (10, 12, 9), (11, 13, 12), (13, 11, 10), (14, 14, 11), (15, 15, 14)];

fn coeff_bs(m: &MbStorage, a: usize, b: usize) -> u32 {
    if m.total_coeff[a] != 0 || m.total_coeff[b] != 0 { 2 } else { 0 }
}

/// 경계 세기를 구한다 (원본 `GetBoundaryStrengths`); 0 이 아닌 것이 있으면 `true`
fn boundary_strengths(mbs: &[MbStorage], cur: usize, bs: &mut Bs, flags: u32) -> bool {
    let m = &mbs[cur];
    let mut nonzero = false;
    if flags & FILTER_TOP_EDGE != 0 {
        let nb = &mbs[m.mb_b as usize];
        if is_intra(m) || is_intra(nb) {
            bs.top[..4].fill(4);
            nonzero = true;
        } else {
            bs.top[0] = edge_bs(m, nb, 0, 10);
            bs.top[1] = edge_bs(m, nb, 1, 11);
            bs.top[2] = edge_bs(m, nb, 4, 14);
            bs.top[3] = edge_bs(m, nb, 5, 15);
            if bs.top[..4].iter().any(|&v| v != 0) {
                nonzero = true;
            }
        }
    } else {
        bs.top[..4].fill(0);
    }
    if flags & FILTER_LEFT_EDGE != 0 {
        let nb = &mbs[m.mb_a as usize];
        if is_intra(m) || is_intra(nb) {
            for i in [0, 4, 8, 12] {
                bs.left[i] = 4;
            }
            nonzero = true;
        } else {
            bs.left[0] = edge_bs(m, nb, 0, 5);
            bs.left[4] = edge_bs(m, nb, 2, 7);
            bs.left[8] = edge_bs(m, nb, 8, 13);
            bs.left[12] = edge_bs(m, nb, 10, 15);
            if !nonzero && (bs.left[0] != 0 || bs.left[4] != 0 || bs.left[8] != 0 || bs.left[12] != 0) {
                nonzero = true;
            }
        }
    } else {
        for i in [0, 4, 8, 12] {
            bs.left[i] = 0;
        }
    }
    if is_intra(m) {
        for i in 4..16 {
            bs.top[i] = 3;
        }
        for i in [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15] {
            bs.left[i] = 3;
        }
        nonzero = true;
    } else {
        if num_mb_part(m.mb_type) == 1 {
            for &(i, a, b) in &A_TOP {
                bs.top[i] = coeff_bs(m, a, b);
            }
            for &(i, a, b) in &A_LEFT {
                bs.left[i] = coeff_bs(m, a, b);
            }
        } else if m.mb_type == P_L0_L0_16X8 {
            for &(i, a, b) in &A_TOP {
                if !(8..=11).contains(&i) {
                    bs.top[i] = coeff_bs(m, a, b);
                }
            }
            bs.top[8] = inner_bs(m, 8, 2);
            bs.top[9] = inner_bs(m, 9, 3);
            bs.top[10] = inner_bs(m, 12, 6);
            bs.top[11] = inner_bs(m, 13, 7);
            for &(i, a, b) in &A_LEFT {
                bs.left[i] = coeff_bs(m, a, b);
            }
        } else if m.mb_type == P_L0_L0_8X16 {
            for &(i, a, b) in &A_TOP {
                bs.top[i] = coeff_bs(m, a, b);
            }
            for &(i, a, b) in &A_LEFT {
                if ![2, 6, 10, 14].contains(&i) {
                    bs.left[i] = coeff_bs(m, a, b);
                }
            }
            bs.left[2] = inner_bs(m, 4, 1);
            bs.left[6] = inner_bs(m, 6, 3);
            bs.left[10] = inner_bs(m, 12, 9);
            bs.left[14] = inner_bs(m, 14, 11);
        } else {
            for i in 4..16 {
                bs.top[i] = inner_bs(m, MB4X4_INDEX[i], MB4X4_INDEX[i - 4]);
            }
            for i in [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15] {
                bs.left[i] = inner_bs(m, MB4X4_INDEX[i], MB4X4_INDEX[i - 1]);
            }
        }
        if !nonzero {
            let any_top = bs.top[4..16].iter().any(|&v| v != 0);
            let any_left = [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15].iter().any(|&i| bs.left[i] != 0);
            if any_top || any_left {
                nonzero = true;
            }
        }
    }
    nonzero
}

fn make_threshold(qp: i32, off_a: i32, off_b: i32) -> Threshold {
    let ia = qp.wrapping_add(off_a).clamp(0, 51) as usize;
    let ib = qp.wrapping_add(off_b).clamp(0, 51) as usize;
    Threshold { tc0: TC0[ia], alpha: u32::from(ALPHAS[ia]), beta: u32::from(BETAS[ib]) }
}

fn luma_thresholds(mbs: &[MbStorage], cur: usize, flags: u32) -> [Threshold; 3] {
    let m = &mbs[cur];
    let mut t = [Threshold::default(); 3];
    let qp = m.qp_y as i32;
    t[INNER] = make_threshold(qp, m.filter_offset_a, m.filter_offset_b);
    if flags & FILTER_TOP_EDGE != 0 {
        let q2 = mbs[m.mb_b as usize].qp_y as i32;
        t[TOP] = if q2 != qp { make_threshold((qp + q2 + 1) >> 1, m.filter_offset_a, m.filter_offset_b) } else { t[INNER] };
    }
    if flags & FILTER_LEFT_EDGE != 0 {
        let q2 = mbs[m.mb_a as usize].qp_y as i32;
        t[LEFT] = if q2 != qp { make_threshold((qp + q2 + 1) >> 1, m.filter_offset_a, m.filter_offset_b) } else { t[INNER] };
    }
    t
}

fn chroma_thresholds(mbs: &[MbStorage], cur: usize, flags: u32, cqp_off: i32) -> [Threshold; 3] {
    let m = &mbs[cur];
    let mut t = [Threshold::default(); 3];
    let qpc = |q: i32| QP_C[q.wrapping_add(cqp_off).clamp(0, 51) as usize] as i32;
    let qp = qpc(m.qp_y as i32);
    t[INNER] = make_threshold(qp, m.filter_offset_a, m.filter_offset_b);
    if flags & FILTER_TOP_EDGE != 0 {
        let q2 = mbs[m.mb_b as usize].qp_y as i32;
        t[TOP] = if q2 != m.qp_y as i32 { make_threshold((qp + qpc(q2) + 1) >> 1, m.filter_offset_a, m.filter_offset_b) } else { t[INNER] };
    }
    if flags & FILTER_LEFT_EDGE != 0 {
        let q2 = mbs[m.mb_a as usize].qp_y as i32;
        t[LEFT] = if q2 != m.qp_y as i32 { make_threshold((qp + qpc(q2) + 1) >> 1, m.filter_offset_a, m.filter_offset_b) } else { t[INNER] };
    }
    t
}

fn px(d: &[u8], p: usize, off: isize) -> i32 {
    i32::from(d[(p as isize + off) as usize])
}

fn put(d: &mut [u8], p: usize, off: isize, v: i32) {
    d[(p as isize + off) as usize] = v as u8;
}

/// 가로 방향으로 4줄을 보는 세로 가장자리(밝기)
fn filter_ver_luma_edge(d: &mut [u8], mut p: usize, bs: u32, t: &Threshold, stride: usize) {
    let (alpha, beta) = (t.alpha, t.beta);
    if bs < 4 {
        let tc = i32::from(t.tc0[bs as usize - 1]);
        let mut tmp = tc;
        for _ in 0..4 {
            let (p1, p0, q0, q1) = (px(d, p, -2), px(d, p, -1), px(d, p, 0), px(d, p, 1));
            if (p0 - q0).unsigned_abs() < alpha && (p1 - p0).unsigned_abs() < beta && (q1 - q0).unsigned_abs() < beta {
                let p2 = px(d, p, -3);
                let q2 = px(d, p, 2);
                if (p2 - p0).unsigned_abs() < beta {
                    let val = (p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1;
                    put(d, p, -2, p1 + val.clamp(-tc, tc));
                    tmp += 1;
                }
                if (q2 - q0).unsigned_abs() < beta {
                    let val = (q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1;
                    put(d, p, 1, q1 + val.clamp(-tc, tc));
                    tmp += 1;
                }
                let val = (((q0 - p0) << 2) + (p1 - q1) + 4) >> 3;
                let delta = val.clamp(-tmp, tmp);
                put(d, p, -1, (p0 + delta).clamp(0, 255));
                put(d, p, 0, (q0 - delta).clamp(0, 255));
                tmp = tc;
            }
            p += stride;
        }
    } else {
        for _ in 0..4 {
            let (p1, p0, q0, q1) = (px(d, p, -2), px(d, p, -1), px(d, p, 0), px(d, p, 1));
            if (p0 - q0).unsigned_abs() < alpha && (p1 - p0).unsigned_abs() < beta && (q1 - q0).unsigned_abs() < beta {
                let flag = (p0 - q0).unsigned_abs() < (alpha >> 2) + 2;
                let p2 = px(d, p, -3);
                let q2 = px(d, p, 2);
                if flag && (p2 - p0).unsigned_abs() < beta {
                    let tmp = p1 + p0 + q0;
                    put(d, p, -1, (p2 + 2 * tmp + q1 + 4) >> 3);
                    put(d, p, -2, (p2 + tmp + 2) >> 2);
                    let v = (2 * px(d, p, -4) + 3 * p2 + tmp + 4) >> 3;
                    put(d, p, -3, v);
                } else {
                    put(d, p, -1, (2 * p1 + p0 + q1 + 2) >> 2);
                }
                if flag && (q2 - q0).unsigned_abs() < beta {
                    let tmp = p0 + q0 + q1;
                    put(d, p, 0, (p1 + 2 * tmp + q2 + 4) >> 3);
                    put(d, p, 1, (tmp + q2 + 2) >> 2);
                    let v = (2 * px(d, p, 3) + 3 * q2 + tmp + 4) >> 3;
                    put(d, p, 2, v);
                } else {
                    put(d, p, 0, (2 * q1 + q0 + p1 + 2) >> 2);
                }
            }
            p += stride;
        }
    }
}

/// 세로 방향으로 `n` 열을 보는 가로 가장자리(밝기). `bs == 4` 는 `n == 16` 일 때만
fn filter_hor_luma(d: &mut [u8], mut p: usize, bs: u32, t: &Threshold, w: usize, n: usize) {
    let w = w as isize;
    let (alpha, beta) = (t.alpha, t.beta);
    if bs < 4 {
        let tc = i32::from(t.tc0[bs as usize - 1]);
        let mut tmp = tc;
        for _ in 0..n {
            let (p1, p0, q0, q1) = (px(d, p, -w * 2), px(d, p, -w), px(d, p, 0), px(d, p, w));
            if (p0 - q0).unsigned_abs() < alpha && (p1 - p0).unsigned_abs() < beta && (q1 - q0).unsigned_abs() < beta {
                let p2 = px(d, p, -w * 3);
                if (p2 - p0).unsigned_abs() < beta {
                    let val = (p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1;
                    put(d, p, -w * 2, p1 + val.clamp(-tc, tc));
                    tmp += 1;
                }
                let q2 = px(d, p, w * 2);
                if (q2 - q0).unsigned_abs() < beta {
                    let val = (q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1;
                    put(d, p, w, q1 + val.clamp(-tc, tc));
                    tmp += 1;
                }
                let val = (((q0 - p0) << 2) + (p1 - q1) + 4) >> 3;
                let delta = val.clamp(-tmp, tmp);
                put(d, p, -w, (p0 + delta).clamp(0, 255));
                put(d, p, 0, (q0 - delta).clamp(0, 255));
                tmp = tc;
            }
            p += 1;
        }
    } else {
        for _ in 0..n {
            let (p1, p0, q0, q1) = (px(d, p, -w * 2), px(d, p, -w), px(d, p, 0), px(d, p, w));
            if (p0 - q0).unsigned_abs() < alpha && (p1 - p0).unsigned_abs() < beta && (q1 - q0).unsigned_abs() < beta {
                let flag = (p0 - q0).unsigned_abs() < (alpha >> 2) + 2;
                let p2 = px(d, p, -w * 3);
                let q2 = px(d, p, w * 2);
                if flag && (p2 - p0).unsigned_abs() < beta {
                    let tmp = p1 + p0 + q0;
                    put(d, p, -w, (p2 + 2 * tmp + q1 + 4) >> 3);
                    put(d, p, -w * 2, (p2 + tmp + 2) >> 2);
                    let v = (2 * px(d, p, -w * 4) + 3 * p2 + tmp + 4) >> 3;
                    put(d, p, -w * 3, v);
                } else {
                    put(d, p, -w, (2 * p1 + p0 + q1 + 2) >> 2);
                }
                if flag && (q2 - q0).unsigned_abs() < beta {
                    let tmp = p0 + q0 + q1;
                    put(d, p, 0, (p1 + 2 * tmp + q2 + 4) >> 3);
                    put(d, p, w, (tmp + q2 + 2) >> 2);
                    let v = (2 * px(d, p, w * 3) + 3 * q2 + tmp + 4) >> 3;
                    put(d, p, w * 2, v);
                } else {
                    put(d, p, 0, (2 * q1 + q0 + p1 + 2) >> 2);
                }
            }
            p += 1;
        }
    }
}

/// 색차 한 점 (가장자리를 가로지르는 방향 `step`): 약한/강한 필터
fn chroma_pixel(d: &mut [u8], p: usize, step: isize, bs: u32, t: &Threshold) {
    let (p1, p0, q0, q1) = (px(d, p, -step * 2), px(d, p, -step), px(d, p, 0), px(d, p, step));
    if (p0 - q0).unsigned_abs() < t.alpha && (p1 - p0).unsigned_abs() < t.beta && (q1 - q0).unsigned_abs() < t.beta {
        if bs < 4 {
            let tc = i32::from(t.tc0[bs as usize - 1]) + 1;
            let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
            put(d, p, -step, (p0 + delta).clamp(0, 255));
            put(d, p, 0, (q0 - delta).clamp(0, 255));
        } else {
            put(d, p, -step, (2 * p1 + p0 + q1 + 2) >> 2);
            put(d, p, 0, (2 * q1 + q0 + p1 + 2) >> 2);
        }
    }
}

fn filter_ver_chroma_edge(d: &mut [u8], p: usize, bs: u32, t: &Threshold, w: usize) {
    chroma_pixel(d, p, 1, bs, t);
    chroma_pixel(d, p + w, 1, bs, t);
}

fn filter_hor_chroma(d: &mut [u8], p: usize, bs: u32, t: &Threshold, w: usize, n: usize) {
    for i in 0..n {
        chroma_pixel(d, p + i, w as isize, bs, t);
    }
}

/// 휘도 경계 하나(16점) — 네 4점 묶음의 bS `b` 가 모두 4 면 bS==4 필터, 모두 4 미만이면 bS<4 필터(bS 0 묶음은 tc −1 = 건너뜀)를
/// `msx_simd::h264` 커널로 한 번에. 섞였으면(원본 흐름에서는 나오지 않음) `fallback` 으로 옛 4점 묶음 함수를 그대로 부른다
fn luma_edge(d: &mut [u8], off: usize, sx: isize, sy: isize, b: [u32; 4], t: &Threshold, fallback: impl FnOnce(&mut [u8])) {
    if b == [0; 4] {
        return;
    }
    let (alpha, beta) = (t.alpha as i32, t.beta as i32);
    if b == [4; 4] {
        msx_simd::h264::deblock_luma_eq4(d, off, sx, sy, alpha, beta);
    } else if b.iter().all(|&x| x < 4) {
        let tc = b.map(|x| if x == 0 { -1 } else { t.tc0[x as usize - 1] as i8 });
        msx_simd::h264::deblock_luma_lt4(d, off, sx, sy, alpha, beta, &tc);
    } else {
        fallback(d);
    }
}

/// 색차 경계 하나(한 면 8점) — [`luma_edge`] 와 같은 방식 (bS<4 의 tc 는 원본처럼 tc0 + 1, bS 0 묶음은 0 = 건너뜀)
fn chroma_edge(d: &mut [u8], off: usize, sx: isize, sy: isize, b: [u32; 4], t: &Threshold, fallback: impl FnOnce(&mut [u8])) {
    if b == [0; 4] {
        return;
    }
    let (alpha, beta) = (t.alpha as i32, t.beta as i32);
    if b == [4; 4] {
        msx_simd::h264::deblock_chroma_eq4(d, off, sx, sy, alpha, beta);
    } else if b.iter().all(|&x| x < 4) {
        let tc = b.map(|x| if x == 0 { 0 } else { t.tc0[x as usize - 1] as i8 + 1 });
        msx_simd::h264::deblock_chroma_lt4(d, off, sx, sy, alpha, beta, &tc);
    } else {
        fallback(d);
    }
}

/// 한 MB 의 휘도 (구조조정 P6). 원본은 4줄 묶음마다 "세로 경계 넷 → 위 가로 경계" 차례지만, 가로 경계 v 가 읽고 쓰는 줄(4v−4..4v+3)은
/// 아래 묶음의 세로 경계가 건드리는 줄과 겹치지 않으므로 "세로 경계 4개(16줄씩) → 가로 경계 4개(16점씩)" 차례와 결과가 같다.
/// 그래서 경계 하나를 커널 한 번(16점)으로 거른다. 시험 `deblock::tests::filter_matches_the_old_order`·`tests::deblock_matches_the_c_reference`
fn filter_luma(d: &mut [u8], base: usize, bs: &Bs, t: &[Threshold; 3], width: usize) {
    for k in 0..4 {
        let th = &t[if k == 0 { LEFT } else { INNER }];
        let b = [bs.left[k], bs.left[4 + k], bs.left[8 + k], bs.left[12 + k]];
        let off = base + 4 * k;
        luma_edge(d, off, 1, width as isize, b, th, |d| {
            for (v, &bv) in b.iter().enumerate() {
                if bv != 0 {
                    filter_ver_luma_edge(d, off + v * 4 * width, bv, th, width);
                }
            }
        });
    }
    for v in 0..4 {
        let th = &t[if v == 0 { TOP } else { INNER }];
        let b = [bs.top[4 * v], bs.top[4 * v + 1], bs.top[4 * v + 2], bs.top[4 * v + 3]];
        let off = base + 4 * v * width;
        luma_edge(d, off, width as isize, 1, b, th, |d| {
            for (k, &bk) in b.iter().enumerate() {
                if bk != 0 {
                    filter_hor_luma(d, off + 4 * k, bk, th, width, 4);
                }
            }
        });
    }
}

/// 한 MB 의 색차 두 면 (구조조정 P6, [`filter_luma`] 와 같은 까닭으로 세로 경계 2개(8줄씩) → 가로 경계 2개(8점씩) 차례)
fn filter_chroma(d: &mut [u8], cb: usize, cr: usize, bs: &Bs, t: &[Threshold; 3], width: usize) {
    for plane in [cb, cr] {
        for (x, first, th) in [(0usize, 0usize, LEFT), (4, 2, INNER)] {
            let b = [bs.left[first], bs.left[first + 4], bs.left[first + 8], bs.left[first + 12]];
            let off = plane + x;
            chroma_edge(d, off, 1, width as isize, b, &t[th], |d| {
                for (r, &br) in b.iter().enumerate() {
                    if br != 0 {
                        filter_ver_chroma_edge(d, off + 2 * r * width, br, &t[th], width);
                    }
                }
            });
        }
        for v in 0..2 {
            let th = &t[if v == 0 { TOP } else { INNER }];
            let b = [bs.top[8 * v], bs.top[8 * v + 1], bs.top[8 * v + 2], bs.top[8 * v + 3]];
            let off = plane + 4 * v * width;
            chroma_edge(d, off, width as isize, 1, b, th, |d| {
                for (k, &bk) in b.iter().enumerate() {
                    if bk != 0 {
                        filter_hor_chroma(d, off + 2 * k, bk, th, width, 2);
                    }
                }
            });
        }
    }
}

/// 그림 전체에 디블로킹을 한다 (원본 `h264bsdFilterPicture`)
pub fn filter_picture(image: &mut Image<'_>, mbs: &[MbStorage]) {
    let w = image.width as usize;
    let pic_size = image.pic_size();
    for cur in 0..pic_size {
        let (row, col) = (cur / w, cur % w);
        let flags = filtering_flags(mbs, cur);
        if flags == 0 {
            continue;
        }
        let mut bs = Bs::default();
        if !boundary_strengths(mbs, cur, &mut bs, flags) {
            continue;
        }
        let t = luma_thresholds(mbs, cur, flags);
        filter_luma(image.data, row * w * 256 + col * 16, &bs, &t, w * 16);
        let t = chroma_thresholds(mbs, cur, flags, mbs[cur].chroma_qp_index_offset);
        let cb = pic_size * 256 + row * w * 64 + col * 8;
        filter_chroma(image.data, cb, cb + 64 * pic_size, &bs, &t, w * 8);
    }
}


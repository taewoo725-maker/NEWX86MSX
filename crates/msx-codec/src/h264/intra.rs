// made in Kim.T.W. 수정일 : 2026-11-28
//! 인트라 예측 (원본 `h264bsd_intra_prediction.c`, 일반 C 경로). 예측 결과는 매크로블록 버퍼 `data`(밝기 256 + Cb 64 + Cr 64)에 쓴다.

use super::image::{BLOCK_X, BLOCK_Y, Image};
use super::macroblock_layer::*;
use super::neighbour::*;
use super::{EMPTY_RESIDUAL, NOK, OK};

/// 이웃이 쓸 수 있는가 (같은 슬라이스이고, 제한된 인트라 예측이면 인터가 아닐 것)
fn avail(mbs: &[MbStorage], cur: u32, n: u32, constrained: bool) -> bool {
    is_neighbour_available(mbs, cur, n) && !(constrained && mb_part_pred_mode(mbs[n as usize].mb_type) == PRED_MODE_INTER)
}

/// 잔차를 예측에 더한다 (원본 `h264bsdAddResidual`); `block` 0~15 밝기, 16~23 크로마
pub fn add_residual(data: &mut [u8], residual: &[i32; 16], block: usize) {
    if residual[0] == EMPTY_RESIDUAL {
        return;
    }
    let (width, x, y, base) = if block < 16 {
        (16usize, BLOCK_X[block] as usize, BLOCK_Y[block] as usize, 0usize)
    } else {
        (8, BLOCK_X[block & 3] as usize, BLOCK_Y[block & 3] as usize, 0)
    };
    let _ = base;
    let o = y * width + x;
    for r in 0..4 {
        for c in 0..4 {
            let p = i32::from(data[o + r * width + c]);
            data[o + r * width + c] = (p + residual[r * 4 + c]).clamp(0, 255) as u8;
        }
    }
}

/// 이웃 화소를 모은다 (원본 `h264bsdGetNeighbourPels`): `above` 39 = 밝기 21(왼쪽 위 1 + 16 + 4) + Cb 9 + Cr 9, `left` 32 = 16 + 8 + 8
pub fn get_neighbour_pels(image: &Image<'_>, above: &mut [u8; 39], left: &mut [u8; 32], mb: u32) {
    if mb == 0 {
        return;
    }
    let w = image.width as usize;
    let pic_size = image.pic_size();
    let (row, col) = (mb as usize / w, mb as usize % w);
    let wl = w * 16;
    let luma = row * 16 * wl + col * 16;
    if row != 0 {
        let t = luma - (wl + 1);
        above[..21].copy_from_slice(&image.data[t..t + 21]);
    }
    if col != 0 {
        for i in 0..16 {
            left[i] = image.data[luma - 1 + i * wl];
        }
    }
    let wc = wl / 2;
    let cb = pic_size * 256 + row * 8 * wc + col * 8;
    if row != 0 {
        let t = cb - (wc + 1);
        above[21..30].copy_from_slice(&image.data[t..t + 9]);
        let t2 = t + pic_size * 64;
        above[30..39].copy_from_slice(&image.data[t2..t2 + 9]);
    }
    if col != 0 {
        for i in 0..8 {
            left[16 + i] = image.data[cb - 1 + i * wc];
            left[24 + i] = image.data[cb - 1 + i * wc + pic_size * 64];
        }
    }
}

/// 인트라 예측 전체 (원본 `h264bsdIntraPrediction`)
pub fn intra_prediction(mbs: &mut [MbStorage], cur: u32, layer: &MacroblockLayer, image: &mut Image<'_>, constrained: bool, data: &mut [u8; 384]) -> u32 {
    let mut above = [0u8; 39];
    let mut left = [0u8; 32];
    get_neighbour_pels(image, &mut above, &mut left, cur);
    let t = if mb_part_pred_mode(mbs[cur as usize].mb_type) == PRED_MODE_INTRA16X16 {
        intra16x16_prediction(mbs, cur, data, &layer.residual.level, &above, &left, constrained)
    } else {
        intra4x4_prediction(mbs, cur, data, layer, &above, &left, constrained)
    };
    if t != OK {
        return t;
    }
    let t = intra_chroma_prediction(mbs, cur, &mut data[256..], &layer.residual.level[16..], &above[21..], &left[16..], layer.mb_pred.intra_chroma_pred_mode, constrained);
    if t != OK {
        return t;
    }
    if mbs[cur as usize].decoded > 1 {
        return OK;
    }
    image.write_macroblock(cur, data);
    OK
}

fn mb_avail3(mbs: &[MbStorage], cur: u32, constrained: bool) -> (bool, bool, bool) {
    let m = &mbs[cur as usize];
    (avail(mbs, cur, m.mb_a, constrained), avail(mbs, cur, m.mb_b, constrained), avail(mbs, cur, m.mb_d, constrained))
}

pub fn intra16x16_prediction(mbs: &[MbStorage], cur: u32, data: &mut [u8], residual: &[[i32; 16]], above: &[u8], left: &[u8], constrained: bool) -> u32 {
    let (a, b, d) = mb_avail3(mbs, cur, constrained);
    // 위 화소 `above[-1]` 은 `above[0]`, `above+1` 이 그림 위쪽 첫 화소
    match pred_mode_intra16x16(mbs[cur as usize].mb_type) {
        0 => {
            if !b {
                return NOK;
            }
            for i in 0..16 {
                for j in 0..16 {
                    data[i * 16 + j] = above[1 + j];
                }
            }
        }
        1 => {
            if !a {
                return NOK;
            }
            for i in 0..16 {
                for j in 0..16 {
                    data[i * 16 + j] = left[i];
                }
            }
        }
        2 => {
            let sum = |s: &[u8]| s.iter().map(|&x| u32::from(x)).sum::<u32>();
            let t = if a && b {
                (sum(&above[1..17]) + sum(&left[..16]) + 16) >> 5
            } else if a {
                (sum(&left[..16]) + 8) >> 4
            } else if b {
                (sum(&above[1..17]) + 8) >> 4
            } else {
                128
            };
            data[..256].fill(t as u8);
        }
        _ => {
            if !a || !b || !d {
                return NOK;
            }
            plane16(data, above, left);
        }
    }
    for i in 0..16 {
        add_residual(data, &residual[i], i);
    }
    OK
}

fn plane16(data: &mut [u8], above: &[u8], left: &[u8]) {
    let ab = |i: i32| i32::from(above[(i + 1) as usize]);
    let lf = |i: i32| i32::from(left[i as usize]);
    let a = 16 * (ab(15) + lf(15));
    let mut b = 0;
    for i in 0..8 {
        b += (i + 1) * (ab(8 + i) - ab(6 - i));
    }
    b = (5 * b + 32) >> 6;
    let mut c = 0;
    for i in 0..7 {
        c += (i + 1) * (lf(8 + i) - lf(6 - i));
    }
    c += 8 * (lf(15) - ab(-1));
    c = (5 * c + 32) >> 6;
    for i in 0..16 {
        for j in 0..16 {
            let t = (a + b * (j - 7) + c * (i - 7) + 16) >> 5;
            data[(i * 16 + j) as usize] = t.clamp(0, 255) as u8;
        }
    }
}

/// 4×4 블록 `block` 의 이웃 화소 (원본 `Get4x4NeighbourPels`): `a[0..9]` = 왼쪽 위 + 위 8, `l[0..5]` = 왼쪽 위 + 왼쪽 4
fn get_4x4_neighbour_pels(a: &mut [u8; 9], l: &mut [u8; 5], data: &[u8], above: &[u8], left: &[u8], block: usize) {
    let (x, y) = (BLOCK_X[block] as usize, BLOCK_Y[block] as usize);
    if x == 0 {
        l[1..5].copy_from_slice(&left[y..y + 4]);
    } else {
        for k in 0..4 {
            l[1 + k] = data[y * 16 + x - 1 + 16 * k];
        }
    }
    if y == 0 {
        l[0] = above[x];
        a[0] = above[x];
        a[1..9].copy_from_slice(&above[x + 1..x + 9]);
    } else {
        a[1..9].copy_from_slice(&data[(y - 1) * 16 + x..(y - 1) * 16 + x + 8]);
        let v = if x == 0 { left[y - 1] } else { data[(y - 1) * 16 + x - 1] };
        l[0] = v;
        a[0] = v;
    }
}

fn determine_intra4x4_pred_mode(layer: &MacroblockLayer, available: bool, na: Neighbour, nb: Neighbour, index: usize, mb_a: &MbStorage, mb_b: &MbStorage) -> u32 {
    let mut mode1;
    if !available {
        mode1 = 2;
    } else {
        let m1 = if mb_part_pred_mode(mb_a.mb_type) == PRED_MODE_INTRA4X4 { u32::from(mb_a.intra4x4_pred_mode[usize::from(na.index)]) } else { 2 };
        let m2 = if mb_part_pred_mode(mb_b.mb_type) == PRED_MODE_INTRA4X4 { u32::from(mb_b.intra4x4_pred_mode[usize::from(nb.index)]) } else { 2 };
        mode1 = m1.min(m2);
    }
    if layer.mb_pred.prev_intra4x4_pred_mode_flag[index] == 0 {
        let rem = layer.mb_pred.rem_intra4x4_pred_mode[index];
        mode1 = if rem < mode1 { rem } else { rem + 1 };
    }
    mode1
}

pub fn intra4x4_prediction(mbs: &mut [MbStorage], cur: u32, data: &mut [u8], layer: &MacroblockLayer, above: &[u8], left: &[u8], constrained: bool) -> u32 {
    for block in 0..16usize {
        let na = neighbour_4x4_block_a(block);
        let n_a = get_neighbour_mb(mbs, cur, na.mb);
        let avail_a = avail(mbs, cur, n_a, constrained);
        let nb = neighbour_4x4_block_b(block);
        let n_b = get_neighbour_mb(mbs, cur, nb.mb);
        let avail_b = avail(mbs, cur, n_b, constrained);
        let mode = if avail_a && avail_b {
            determine_intra4x4_pred_mode(layer, true, na, nb, block, &mbs[n_a as usize], &mbs[n_b as usize])
        } else {
            determine_intra4x4_pred_mode(layer, false, na, nb, block, &MbStorage::zero(), &MbStorage::zero())
        };
        mbs[cur as usize].intra4x4_pred_mode[block] = mode as u8;
        let nc = neighbour_4x4_block_c(block);
        let avail_c = avail(mbs, cur, get_neighbour_mb(mbs, cur, nc.mb), constrained);
        let nd = neighbour_4x4_block_d(block);
        let avail_d = avail(mbs, cur, get_neighbour_mb(mbs, cur, nd.mb), constrained);
        let mut a = [0u8; 9];
        let mut l = [0u8; 5];
        get_4x4_neighbour_pels(&mut a, &mut l, data, above, left, block);
        let mut out = [0u8; 16];
        match mode {
            0 => {
                if !avail_b {
                    return NOK;
                }
                pred_vertical(&mut out, &a);
            }
            1 => {
                if !avail_a {
                    return NOK;
                }
                pred_horizontal(&mut out, &l);
            }
            2 => pred_dc(&mut out, &a, &l, avail_a, avail_b),
            3 => {
                if !avail_b {
                    return NOK;
                }
                if !avail_c {
                    a[5] = a[4];
                    a[6] = a[4];
                    a[7] = a[4];
                    a[8] = a[4];
                }
                pred_diag_down_left(&mut out, &a);
            }
            4 => {
                if !avail_a || !avail_b || !avail_d {
                    return NOK;
                }
                pred_diag_down_right(&mut out, &a, &l);
            }
            5 => {
                if !avail_a || !avail_b || !avail_d {
                    return NOK;
                }
                pred_vertical_right(&mut out, &a, &l);
            }
            6 => {
                if !avail_a || !avail_b || !avail_d {
                    return NOK;
                }
                pred_horizontal_down(&mut out, &a, &l);
            }
            7 => {
                if !avail_b {
                    return NOK;
                }
                if !avail_c {
                    a[5] = a[4];
                    a[6] = a[4];
                    a[7] = a[4];
                    a[8] = a[4];
                }
                pred_vertical_left(&mut out, &a);
            }
            _ => {
                if !avail_a {
                    return NOK;
                }
                pred_horizontal_up(&mut out, &l);
            }
        }
        let (x, y) = (BLOCK_X[block] as usize, BLOCK_Y[block] as usize);
        for r in 0..4 {
            data[(y + r) * 16 + x..(y + r) * 16 + x + 4].copy_from_slice(&out[r * 4..r * 4 + 4]);
        }
        add_residual(data, &layer.residual.level[block], block);
    }
    OK
}

pub fn intra_chroma_prediction(mbs: &[MbStorage], cur: u32, data: &mut [u8], residual: &[[i32; 16]], above: &[u8], left: &[u8], pred_mode: u32, constrained: bool) -> u32 {
    let (a, b, d) = mb_avail3(mbs, cur, constrained);
    let mut block = 16usize;
    for comp in 0..2usize {
        let ab = &above[comp * 9..];
        let lf = &left[comp * 8..];
        let dt = &mut data[comp * 64..];
        match pred_mode {
            0 => chroma_dc(dt, &ab[1..], lf, a, b),
            1 => {
                if !a {
                    return NOK;
                }
                for r in 0..8 {
                    dt[r * 8..r * 8 + 8].fill(lf[r]);
                }
            }
            2 => {
                if !b {
                    return NOK;
                }
                for r in 0..8 {
                    dt[r * 8..r * 8 + 8].copy_from_slice(&ab[1..9]);
                }
            }
            _ => {
                if !a || !b || !d {
                    return NOK;
                }
                chroma_plane(dt, ab, lf);
            }
        }
        for i in 0..4 {
            add_residual(&mut data[comp * 64..], &residual[comp * 4 + i], block);
            block += 1;
        }
    }
    OK
}

fn chroma_dc(data: &mut [u8], above: &[u8], left: &[u8], a: bool, b: bool) {
    let s = |x: &[u8]| x.iter().map(|&v| u32::from(v)).sum::<u32>();
    let (t1, t2);
    if a && b {
        t1 = (s(&above[0..4]) + s(&left[0..4]) + 4) >> 3;
        t2 = (s(&above[4..8]) + 2) >> 2;
    } else if b {
        t1 = (s(&above[0..4]) + 2) >> 2;
        t2 = (s(&above[4..8]) + 2) >> 2;
    } else if a {
        t1 = (s(&left[0..4]) + 2) >> 2;
        t2 = t1;
    } else {
        t1 = 128;
        t2 = 128;
    }
    for r in 0..4 {
        data[r * 8..r * 8 + 4].fill(t1 as u8);
        data[r * 8 + 4..r * 8 + 8].fill(t2 as u8);
    }
    let (t1, t2);
    if a {
        t1 = (s(&left[4..8]) + 2) >> 2;
        t2 = if b { (s(&above[4..8]) + s(&left[4..8]) + 4) >> 3 } else { t1 };
    } else if b {
        t1 = (s(&above[0..4]) + 2) >> 2;
        t2 = (s(&above[4..8]) + 2) >> 2;
    } else {
        t1 = 128;
        t2 = 128;
    }
    for r in 4..8 {
        data[r * 8..r * 8 + 4].fill(t1 as u8);
        data[r * 8 + 4..r * 8 + 8].fill(t2 as u8);
    }
}

/// `above[0]` 이 왼쪽 위(−1) 화소
fn chroma_plane(data: &mut [u8], above: &[u8], left: &[u8]) {
    let ab = |i: i32| i32::from(above[(i + 1) as usize]);
    let lf = |i: i32| i32::from(left[i as usize]);
    let mut a = 16 * (ab(7) + lf(7));
    let mut b = (ab(4) - ab(2)) + 2 * (ab(5) - ab(1)) + 3 * (ab(6) - ab(0)) + 4 * (ab(7) - ab(-1));
    b = (17 * b + 16) >> 5;
    let mut c = (lf(4) - lf(2)) + 2 * (lf(5) - lf(1)) + 3 * (lf(6) - lf(0)) + 4 * (lf(7) - ab(-1));
    c = (17 * c + 16) >> 5;
    a = a - 3 * c + 16;
    for r in 0..8 {
        let mut t = a - 3 * b;
        for col in 0..8 {
            data[r * 8 + col] = (t >> 5).clamp(0, 255) as u8;
            t += b;
        }
        a += c;
    }
}

// ---- 4×4 예측: `a` = [왼쪽 위, 위 0..7], `l` = [왼쪽 위, 왼쪽 0..3] ----

fn pred_vertical(out: &mut [u8; 16], a: &[u8; 9]) {
    for r in 0..4 {
        out[r * 4..r * 4 + 4].copy_from_slice(&a[1..5]);
    }
}

fn pred_horizontal(out: &mut [u8; 16], l: &[u8; 5]) {
    for r in 0..4 {
        out[r * 4..r * 4 + 4].fill(l[1 + r]);
    }
}

fn pred_dc(out: &mut [u8; 16], a: &[u8; 9], l: &[u8; 5], av_a: bool, av_b: bool) {
    let sa: u32 = a[1..5].iter().map(|&x| u32::from(x)).sum();
    let sl: u32 = l[1..5].iter().map(|&x| u32::from(x)).sum();
    let t = if av_a && av_b {
        (sa + sl + 4) >> 3
    } else if av_a {
        (sl + 2) >> 2
    } else if av_b {
        (sa + 2) >> 2
    } else {
        128
    };
    out.fill(t as u8);
}

fn pred_diag_down_left(d: &mut [u8; 16], a: &[u8; 9]) {
    let ab = |i: usize| u32::from(a[i + 1]);
    let f3 = |i: usize| ((ab(i) + 2 * ab(i + 1) + ab(i + 2) + 2) >> 2) as u8;
    d[0] = f3(0);
    d[1] = f3(1);
    d[4] = f3(1);
    d[2] = f3(2);
    d[5] = f3(2);
    d[8] = f3(2);
    d[3] = f3(3);
    d[6] = f3(3);
    d[9] = f3(3);
    d[12] = f3(3);
    d[7] = f3(4);
    d[10] = f3(4);
    d[13] = f3(4);
    d[11] = f3(5);
    d[14] = f3(5);
    d[15] = ((ab(6) + 3 * ab(7) + 2) >> 2) as u8;
}

fn pred_diag_down_right(d: &mut [u8; 16], a: &[u8; 9], l: &[u8; 5]) {
    // above[i] = a[i+1], above[-1] = a[0], left[i] = l[i+1], left[-1] = l[0]
    let ab = |i: i32| u32::from(a[(i + 1) as usize]);
    let lf = |i: i32| u32::from(l[(i + 1) as usize]);
    let v = ((ab(0) + 2 * ab(-1) + lf(0) + 2) >> 2) as u8;
    d[0] = v;
    d[5] = v;
    d[10] = v;
    d[15] = v;
    let v = ((ab(-1) + 2 * ab(0) + ab(1) + 2) >> 2) as u8;
    d[1] = v;
    d[6] = v;
    d[11] = v;
    let v = ((ab(0) + 2 * ab(1) + ab(2) + 2) >> 2) as u8;
    d[2] = v;
    d[7] = v;
    d[3] = ((ab(1) + 2 * ab(2) + ab(3) + 2) >> 2) as u8;
    let v = ((lf(-1) + 2 * lf(0) + lf(1) + 2) >> 2) as u8;
    d[4] = v;
    d[9] = v;
    d[14] = v;
    let v = ((lf(0) + 2 * lf(1) + lf(2) + 2) >> 2) as u8;
    d[8] = v;
    d[13] = v;
    d[12] = ((lf(1) + 2 * lf(2) + lf(3) + 2) >> 2) as u8;
}

fn pred_vertical_right(d: &mut [u8; 16], a: &[u8; 9], l: &[u8; 5]) {
    let ab = |i: i32| u32::from(a[(i + 1) as usize]);
    let lf = |i: i32| u32::from(l[(i + 1) as usize]);
    let v = ((ab(-1) + ab(0) + 1) >> 1) as u8;
    d[0] = v;
    d[9] = v;
    let v = ((ab(-1) + 2 * ab(0) + ab(1) + 2) >> 2) as u8;
    d[5] = v;
    d[14] = v;
    let v = ((ab(0) + 2 * ab(-1) + lf(0) + 2) >> 2) as u8;
    d[4] = v;
    d[13] = v;
    let v = ((ab(0) + ab(1) + 1) >> 1) as u8;
    d[1] = v;
    d[10] = v;
    let v = ((ab(0) + 2 * ab(1) + ab(2) + 2) >> 2) as u8;
    d[6] = v;
    d[15] = v;
    let v = ((ab(1) + ab(2) + 1) >> 1) as u8;
    d[2] = v;
    d[11] = v;
    d[7] = ((ab(1) + 2 * ab(2) + ab(3) + 2) >> 2) as u8;
    d[3] = ((ab(2) + ab(3) + 1) >> 1) as u8;
    d[8] = ((lf(1) + 2 * lf(0) + lf(-1) + 2) >> 2) as u8;
    d[12] = ((lf(2) + 2 * lf(1) + lf(0) + 2) >> 2) as u8;
}

fn pred_horizontal_down(d: &mut [u8; 16], a: &[u8; 9], l: &[u8; 5]) {
    let ab = |i: i32| u32::from(a[(i + 1) as usize]);
    let lf = |i: i32| u32::from(l[(i + 1) as usize]);
    let v = ((lf(-1) + lf(0) + 1) >> 1) as u8;
    d[0] = v;
    d[6] = v;
    let v = ((lf(-1) + 2 * lf(0) + lf(1) + 2) >> 2) as u8;
    d[5] = v;
    d[11] = v;
    let v = ((lf(0) + lf(1) + 1) >> 1) as u8;
    d[4] = v;
    d[10] = v;
    let v = ((lf(0) + 2 * lf(1) + lf(2) + 2) >> 2) as u8;
    d[9] = v;
    d[15] = v;
    let v = ((lf(1) + lf(2) + 1) >> 1) as u8;
    d[8] = v;
    d[14] = v;
    d[13] = ((lf(1) + 2 * lf(2) + lf(3) + 2) >> 2) as u8;
    d[12] = ((lf(2) + lf(3) + 1) >> 1) as u8;
    let v = ((ab(0) + 2 * ab(-1) + lf(0) + 2) >> 2) as u8;
    d[1] = v;
    d[7] = v;
    d[2] = ((ab(1) + 2 * ab(0) + ab(-1) + 2) >> 2) as u8;
    d[3] = ((ab(2) + 2 * ab(1) + ab(0) + 2) >> 2) as u8;
}

fn pred_vertical_left(d: &mut [u8; 16], a: &[u8; 9]) {
    let ab = |i: usize| u32::from(a[i + 1]);
    let f2 = |i: usize| ((ab(i) + ab(i + 1) + 1) >> 1) as u8;
    let f3 = |i: usize| ((ab(i) + 2 * ab(i + 1) + ab(i + 2) + 2) >> 2) as u8;
    d[0] = f2(0);
    d[1] = f2(1);
    d[2] = f2(2);
    d[3] = f2(3);
    d[4] = f3(0);
    d[5] = f3(1);
    d[6] = f3(2);
    d[7] = f3(3);
    d[8] = f2(1);
    d[9] = f2(2);
    d[10] = f2(3);
    d[11] = f2(4);
    d[12] = f3(1);
    d[13] = f3(2);
    d[14] = f3(3);
    d[15] = f3(4);
}

fn pred_horizontal_up(d: &mut [u8; 16], l: &[u8; 5]) {
    let lf = |i: usize| u32::from(l[i + 1]);
    d[0] = ((lf(0) + lf(1) + 1) >> 1) as u8;
    d[1] = ((lf(0) + 2 * lf(1) + lf(2) + 2) >> 2) as u8;
    d[2] = ((lf(1) + lf(2) + 1) >> 1) as u8;
    d[3] = ((lf(1) + 2 * lf(2) + lf(3) + 2) >> 2) as u8;
    d[4] = d[2];
    d[5] = d[3];
    d[6] = ((lf(2) + lf(3) + 1) >> 1) as u8;
    d[7] = ((lf(2) + 3 * lf(3) + 2) >> 2) as u8;
    d[8] = d[6];
    d[9] = d[7];
    for v in &mut d[10..16] {
        *v = lf(3) as u8;
    }
}

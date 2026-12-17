// made in Kim.T.W. 수정일 : 2026-11-28
//! 인터 예측의 화소 보간 (원본 `h264bsd_reconstruct.c`의 `h264bsdPredictSamples`). 원본은 그림 밖을 읽을 때 가장자리를 되풀이하는
//! 블록(`FillBlock`)을 만든 뒤 보간하는데, 여기서는 좌표를 그림 안으로 눌러(clamp) 같은 값을 읽는다 — 결과는 같다(기준 도구로 확인).

use super::macroblock_layer::Mv;

/// 참조 그림에서 좌표를 그림 안으로 눌러 읽는다
fn clamped(plane: &[u8], base: usize, w: i32, h: i32, x: i32, y: i32) -> i32 {
    let x = x.clamp(0, w - 1);
    let y = y.clamp(0, h - 1);
    i32::from(plane[base + (y * w + x) as usize])
}

fn clip1(v: i32) -> i32 {
    v.clamp(0, 255)
}

/// 6-탭 필터 (1, −5, 20, 20, −5, 1)
fn tap6(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

/// 한 파티션의 밝기·크로마 예측을 `data`(밝기 256 + Cb 64 + Cr 64)에 쓴다. `ref_pic` 은 참조 그림 전체, `ref_w`·`ref_h` 는 매크로블록 수.
///
/// 구조조정 P6: 옛 판은 점마다 6탭을 다시 계산했다(가운데 반 화소 `j` 는 점마다 가로 6탭 6번). 지금은 필요한 중간 면(가로·세로·가운데
/// 반 화소)을 파티션마다 한 번씩만 만들고 갈래표대로 면 하나를 복사하거나 둘을 평균한다. 창이 그림 안이면 눌러 읽기 없이 줄째 복사.
/// 정수 식이 같아 결과는 비트까지 같다
/// (시험 `reconstruct::tests` 가 옛 판과 무작위 비교, `tests::recon_matches_the_c_reference`·`inter_matches_the_c_reference` 가 C 와 비교)
#[allow(clippy::too_many_arguments)]
pub fn predict_samples(data: &mut [u8], mv: Mv, ref_pic: &[u8], ref_w: u32, ref_h: u32, xa: u32, ya: u32, part_x: u32, part_y: u32, part_w: u32, part_h: u32) {
    let (pw, ph) = ((part_w as usize).min(16), (part_h as usize).min(16));
    let x_frac = (i32::from(mv.hor) & 3) as usize;
    let y_frac = (i32::from(mv.ver) & 3) as usize;
    let w = (16 * ref_w) as i32;
    let h = (16 * ref_h) as i32;
    let x_int = xa as i32 + part_x as i32 + (i32::from(mv.hor) >> 2);
    let y_int = ya as i32 + part_y as i32 + (i32::from(mv.ver) >> 2);
    // 창: (ph+5)×(pw+5), 창[r][c] = 참조(x_int−2+c, y_int−2+r)
    let mut win = [[0u8; 21]; 21];
    let (x0, y0) = (x_int - 2, y_int - 2);
    if x0 >= 0 && y0 >= 0 && x0 + pw as i32 + 5 <= w && y0 + ph as i32 + 5 <= h {
        for (r, row) in win.iter_mut().enumerate().take(ph + 5) {
            let o = ((y0 + r as i32) * w + x0) as usize;
            row[..pw + 5].copy_from_slice(&ref_pic[o..o + pw + 5]);
        }
    } else {
        for (r, row) in win.iter_mut().enumerate().take(ph + 5) {
            for (c, v) in row.iter_mut().enumerate().take(pw + 5) {
                *v = clamped(ref_pic, 0, w, h, x0 + c as i32, y0 + r as i32) as u8;
            }
        }
    }
    // 갈래마다 "면 하나" 또는 "면 둘의 반올림 평균" (옛 판의 갈래표 그대로). 면: G = 창(정수 화소), B = 가로 반 화소,
    // H = 세로 반 화소, J = 가운데 반 화소 — 모두 [[u8; 21]; 21] 에 (x, y) 자리로 두고 (면, 가로 어긋남, 세로 어긋남) 으로 가리킨다
    let need_b = x_frac != 0 && y_frac != 2;
    let need_h = y_frac != 0 && x_frac != 2;
    let need_j = matches!((x_frac, y_frac), (1, 2) | (2, 1) | (2, 2) | (2, 3) | (3, 2));
    // hf[r][x] = 창 r 줄의 가로 6탭 (창 열 x..x+5) — j 는 창 0..ph+5 줄 모두, b 만이면 2..ph+3 줄
    let mut hf = [[0i32; 16]; 21];
    if need_b || need_j {
        let rows = if need_j { 0..ph + 5 } else { 2..ph + 3 };
        for (r, out) in hf.iter_mut().enumerate().take(rows.end).skip(rows.start) {
            let row = &win[r];
            for (x, v) in out.iter_mut().enumerate().take(pw) {
                *v = tap6(i32::from(row[x]), i32::from(row[x + 1]), i32::from(row[x + 2]), i32::from(row[x + 3]), i32::from(row[x + 4]), i32::from(row[x + 5]));
            }
        }
    }
    // B[y][x] = b_at(x, y), y = 0..=ph (b_at(x, y+1) 까지)
    let mut bp = [[0u8; 21]; 21];
    if need_b {
        for (y, out) in bp.iter_mut().enumerate().take(ph + 1) {
            for (x, v) in out.iter_mut().enumerate().take(pw) {
                *v = clip1((hf[y + 2][x] + 16) >> 5) as u8;
            }
        }
    }
    // H[y][c] = h_at(c, y) (창 열 c+2 의 세로 6탭), c = 0..=pw (h_at(x+1, y) 까지)
    let mut hp = [[0u8; 21]; 21];
    if need_h {
        for (y, out) in hp.iter_mut().enumerate().take(ph) {
            for (c, v) in out.iter_mut().enumerate().take(pw + 1) {
                let t = tap6(i32::from(win[y][c + 2]), i32::from(win[y + 1][c + 2]), i32::from(win[y + 2][c + 2]), i32::from(win[y + 3][c + 2]), i32::from(win[y + 4][c + 2]), i32::from(win[y + 5][c + 2]));
                *v = clip1((t + 16) >> 5) as u8;
            }
        }
    }
    // J[y][x] = j_at(x, y) (가로 6탭 줄의 세로 6탭)
    let mut jp = [[0u8; 21]; 21];
    if need_j {
        for (y, out) in jp.iter_mut().enumerate().take(ph) {
            for (x, v) in out.iter_mut().enumerate().take(pw) {
                *v = clip1((tap6(hf[y][x], hf[y + 1][x], hf[y + 2][x], hf[y + 3][x], hf[y + 4][x], hf[y + 5][x]) + 512) >> 10) as u8;
            }
        }
    }
    let g = |dx: usize, dy: usize| (&win, 2 + dx, 2 + dy);
    let (b, hh, j) = ((&bp, 0, 0), (&hp, 0, 0), (&jp, 0, 0));
    let (b1, h1) = ((&bp, 0, 1), (&hp, 1, 0)); // b_at(x, y+1), h_at(x+1, y)
    let (a, second) = match (x_frac, y_frac) {
        (0, 0) => (g(0, 0), None),
        (0, 1) => (g(0, 0), Some(hh)),
        (0, 2) => (hh, None),
        (0, 3) => (g(0, 1), Some(hh)),
        (1, 0) => (g(0, 0), Some(b)),
        (1, 1) => (b, Some(hh)),
        (1, 2) => (hh, Some(j)),
        (1, 3) => (hh, Some(b1)),
        (2, 0) => (b, None),
        (2, 1) => (b, Some(j)),
        (2, 2) => (j, None),
        (2, 3) => (j, Some(b1)),
        (3, 0) => (g(1, 0), Some(b)),
        (3, 1) => (b, Some(h1)),
        (3, 2) => (j, Some(h1)),
        _ => (h1, Some(b1)),
    };
    let (px, py) = (part_x as usize, part_y as usize);
    for y in 0..ph {
        let row = &mut data[(py + y) * 16 + px..(py + y) * 16 + px + pw];
        let ra = &a.0[y + a.2][a.1..a.1 + pw];
        match second {
            None => row.copy_from_slice(ra),
            Some(s) => {
                let rb = &s.0[y + s.2][s.1..s.1 + pw];
                for ((o, &va), &vb) in row.iter_mut().zip(ra).zip(rb) {
                    *o = ((u16::from(va) + u16::from(vb) + 1) >> 1) as u8;
                }
            }
        }
    }
    predict_chroma(data, xa + part_x, ya + part_y, part_w, part_h, mv, ref_pic, ref_w, ref_h, part_x, part_y);
}

#[allow(clippy::too_many_arguments)]
fn predict_chroma(data: &mut [u8], xal: u32, yal: u32, part_w: u32, part_h: u32, mv: Mv, ref_pic: &[u8], ref_w: u32, ref_h: u32, part_x: u32, part_y: u32) {
    let w = (8 * ref_w) as i32;
    let h = (8 * ref_h) as i32;
    let x_int = (xal >> 1) as i32 + (i32::from(mv.hor) >> 3);
    let y_int = (yal >> 1) as i32 + (i32::from(mv.ver) >> 3);
    let xf = i32::from(mv.hor) & 7;
    let yf = i32::from(mv.ver) & 7;
    let (cw, ch) = (((part_w >> 1) as usize).min(8), ((part_h >> 1) as usize).min(8));
    let plane = (256 * ref_w * ref_h) as usize;
    let dst0 = 256 + (part_y >> 1) as usize * 8 + (part_x >> 1) as usize;
    let (k00, k01, k10, k11) = ((8 - xf) * (8 - yf), xf * (8 - yf), (8 - xf) * yf, xf * yf);
    // (cw+1)×(ch+1) 창이 면 안이면 눌러 읽기 없이 (읽는 값은 같음)
    let inside = x_int >= 0 && y_int >= 0 && x_int + (cw as i32) < w && y_int + (ch as i32) < h;
    for comp in 0..2usize {
        let base = plane + comp * (64 * ref_w * ref_h) as usize;
        let mut win = [[0i32; 9]; 9];
        for (r, row) in win.iter_mut().enumerate().take(ch + 1) {
            if inside {
                let o = base + ((y_int + r as i32) * w + x_int) as usize;
                for (c, v) in row.iter_mut().enumerate().take(cw + 1) {
                    *v = i32::from(ref_pic[o + c]);
                }
            } else {
                for (c, v) in row.iter_mut().enumerate().take(cw + 1) {
                    *v = clamped(ref_pic, base, w, h, x_int + c as i32, y_int + r as i32);
                }
            }
        }
        for y in 0..ch {
            for x in 0..cw {
                let v = (k00 * win[y][x] + k01 * win[y][x + 1] + k10 * win[y + 1][x] + k11 * win[y + 1][x + 1] + 32) >> 6;
                data[dst0 + comp * 64 + y * 8 + x] = v as u8;
            }
        }
    }
}


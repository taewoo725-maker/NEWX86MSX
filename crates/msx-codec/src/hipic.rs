// made in Kim.T.W. 수정일 : 2026-12-23
//! 동영상 화질: 해독한 그림의 **화질 보정**(선명도·색)과, 원래 화질로 **겹쳐 그릴** 큰 RGB 그림 만들기.
//! 둘 다 일꾼 코어에서 돈다 ([`crate::mmplay::VideoJob`]). 해독기의 그림은 건드리지 않고 따로 놓은 자리에 쓴다(다음 프레임의 해독이 그 그림을 본다).

use crate::mp4conv::{Area, Pic};

/// `p` 의 밝기는 또렷하게(네 이웃과의 차이를 더함) + 대비 조금, 색은 조금 진하게 해서 `out` 에 씀. `out` 이 작으면 `false`
pub fn enhance(p: &Pic<'_>, out: &mut [u8]) -> bool {
    let (w, h) = (p.mbw as usize, p.mbh as usize);
    let y_len = w * h;
    let all = y_len + 2 * (w / 2) * (h / 2);
    if w < 3 || h < 3 || out.len() < all || p.yuv.len() < all {
        return false;
    }
    // 표 대신 16 비트 셈 (컴파일러가 여러 점을 한꺼번에 하게)
    let tone = |v: i16| (128 + (((v - 128) * 17) >> 4)).clamp(0, 255) as u8;
    for y in 0..h {
        let at = y * w;
        let row = &p.yuv[at..at + w];
        let up = &p.yuv[if y == 0 { at } else { at - w }..][..w];
        let down = &p.yuv[if y + 1 == h { at } else { at + w }..][..w];
        let o = &mut out[at..at + w];
        o[0] = tone(i16::from(row[0]));
        o[w - 1] = tone(i16::from(row[w - 1]));
        let mid = o[1..w - 1].iter_mut().zip(&row[1..w - 1]).zip(&row[..w - 2]).zip(&row[2..]).zip(&up[1..w - 1]).zip(&down[1..w - 1]);
        for (((((o, &c), &l), &r), &u), &d) in mid {
            let c = i16::from(c);
            let e = 4 * c - i16::from(l) - i16::from(r) - i16::from(u) - i16::from(d);
            // 아주 작은 차이(압축 잡음)는 키우지 않음
            let add = if e.abs() > 8 { (e * 3) >> 4 } else { 0 };
            *o = tone((c + add).clamp(0, 255));
        }
    }
    for (o, &s) in out[y_len..all].iter_mut().zip(&p.yuv[y_len..all]) {
        *o = (128 + (((i16::from(s) - 128) * 9) >> 3)).clamp(0, 255) as u8;
    }
    true
}

/// 큰 그림의 가로 상한
pub const HI_MAXW: usize = 1920;
/// 큰 그림의 점 수 상한
pub const HI_PIXELS: usize = 1920 * 1200;

/// MSX 그림 전체(가로 256 · 세로 `a.hh` 칸)를 `w`×`h` 점으로: 영상이 놓이는 자리 `a` 는 원본을 부드럽게(두 방향 섞기) 늘이고 나머지는 검정.
/// 점은 `0x00RRGGBB`. `dst` 가 작거나 `w` 가 넘치면 `false`
pub fn scale_hi(p: &Pic<'_>, a: &Area, dst: &mut [u32], w: usize, h: usize) -> bool {
    if a.hh == 0 {
        return false;
    }
    let (x0, x1) = (a.dx as usize * w / 256, (a.dx + a.dw) as usize * w / 256);
    let (y0, y1) = (a.dy as usize * h / a.hh as usize, (a.dy + a.dh) as usize * h / a.hh as usize);
    scale_rect(p, a, dst, (w, h), (x0, y0, x1, y1))
}

/// 영상 전체를 비율대로 `w`×`h` 화면 가득 (남는 곳은 검정) — 슈퍼임포즈의 전체 화면(Q)
pub fn scale_full(p: &Pic<'_>, dst: &mut [u32], w: usize, h: usize) -> bool {
    let (sw, sh) = (p.cw as usize, p.ch as usize);
    if sw == 0 || sh == 0 {
        return false;
    }
    let (tw, th) = if w * sh <= h * sw { (w, w * sh / sw) } else { (h * sw / sh, h) };
    let (x0, y0) = ((w - tw) / 2, (h - th) / 2);
    let a = Area { cl: p.cl, ct: p.ct, sw: p.cw, sh: p.ch, dx: 0, dy: 0, dw: 256, dh: 1, hh: 1 };
    scale_rect(p, &a, dst, (w, h), (x0, y0, x0 + tw, y0 + th))
}

/// V9990 그림(`w`×`h` 점, 화면은 4:3)에서 영상이 놓이는 네모 (x, y, 가로, 세로) — 위아래나 좌우에 띠 ([`crate::mp4play::Player::rgb32`] 와 같은 자리)
pub fn box43(sw: u32, sh: u32, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let (mut tw, mut th) = (w, h);
    if 3 * sw >= 4 * sh {
        th = (u64::from(h) * 4 * u64::from(sh) / (3 * u64::from(sw))) as u32;
    } else {
        tw = (u64::from(w) * 3 * u64::from(sw) / (4 * u64::from(sh))) as u32;
    }
    let (tw, th) = (tw.clamp(1, w), th.clamp(1, h));
    ((w - tw) / 2, (h - th) / 2, tw, th)
}

/// V9990 그림(`vw`×`vh` 점)을 `w`×`h` 점으로 크게: 영상 자리는 [`box43`] 과 같고 나머지는 검정
pub fn scale_v9(p: &Pic<'_>, dst: &mut [u32], (w, h): (usize, usize), (vw, vh): (u32, u32)) -> bool {
    if p.cw == 0 || p.ch == 0 || vw == 0 || vh == 0 {
        return false;
    }
    let (x, y, tw, th) = box43(p.cw, p.ch, vw, vh);
    let (px, py) = (|v: u32| v as usize * w / vw as usize, |v: u32| v as usize * h / vh as usize);
    let a = Area { cl: p.cl, ct: p.ct, sw: p.cw, sh: p.ch, dx: 0, dy: 0, dw: 256, dh: 1, hh: 1 };
    scale_rect(p, &a, dst, (w, h), (px(x), py(y), px(x + tw), py(y + th)))
}

/// `a` 의 원본 부분(`cl`·`ct`·`sw`·`sh`)을 `dst`(`w`×`h`)의 네모 `(x0, y0, x1, y1)` 에 늘이고 나머지는 검정
fn scale_rect(p: &Pic<'_>, a: &Area, dst: &mut [u32], (w, h): (usize, usize), (x0, y0, x1, y1): (usize, usize, usize, usize)) -> bool {
    let (mbw, mbh) = (p.mbw as usize, p.mbh as usize);
    let ylen = mbw * mbh;
    let cw = mbw / 2;
    let ulen = cw * (mbh / 2);
    if w == 0 || h == 0 || w > HI_MAXW || dst.len() < w * h || mbw < 2 || mbh < 2 || mbw > 4096 || p.yuv.len() < ylen + 2 * ulen || a.sw == 0 || a.sh == 0 {
        return false;
    }
    let dst = &mut dst[..w * h];
    dst.fill(0);
    let (x1, y1) = (x1.min(w), y1.min(h));
    if x1 <= x0 || y1 <= y0 {
        return true;
    }
    let (tw, th) = (x1 - x0, y1 - y0);
    // 가로: 점마다 왼쪽 원본 칸과 섞는 비(0~255)
    let mut col = [(0u16, 0u16); HI_MAXW];
    let step = ((u64::from(a.sw) << 16) / tw as u64) as i64;
    for (x, c) in col[..tw].iter_mut().enumerate() {
        let at = (x as i64 * step + step / 2 - 0x8000).max(0);
        let sx = a.cl as usize + (at >> 16) as usize;
        *c = if sx >= mbw - 1 { ((mbw - 2) as u16, 256) } else { (sx as u16, ((at >> 8) & 255) as u16) };
    }
    let hd = a.sh >= 720;
    let vstep = ((u64::from(a.sh) << 16) / th as u64) as i64;
    // 원본 한 줄은 가로로 한 번만 늘여 두고(늘인 두 줄을 기억) 화면 줄마다 세로로 섞음. 색은 두 줄에 한 번만 바뀜 (2026-12-23: 화면 줄마다 다 하던 것)
    let mut wide = [[0u8; HI_MAXW]; 2];
    let mut have = [usize::MAX; 2];
    let (mut ul, mut vl, mut yl) = ([0u8; HI_MAXW], [0u8; HI_MAXW], [0u8; HI_MAXW]);
    let mut have_c = usize::MAX;
    for y in 0..th {
        let at = (y as i64 * vstep + vstep / 2 - 0x8000).max(0);
        let sy = (a.ct as usize + (at >> 16) as usize).min(mbh - 1);
        let sy2 = (sy + 1).min(mbh - 1);
        let fy = ((at >> 8) & 255) as u16;
        // 짝수 줄은 0 번, 홀수 줄은 1 번 자리 (이웃한 두 줄은 늘 다른 자리)
        for r in [sy, sy2] {
            if have[r & 1] != r {
                have[r & 1] = r;
                let row = &p.yuv[r * mbw..r * mbw + mbw];
                for (o, &(sx, f)) in wide[r & 1][..tw].iter_mut().zip(&col[..tw]) {
                    let sx = usize::from(sx);
                    *o = ((u32::from(row[sx]) * (256 - u32::from(f)) + u32::from(row[sx + 1]) * u32::from(f)) >> 8) as u8;
                }
            }
        }
        for ((o, &s0), &s1) in yl[..tw].iter_mut().zip(&wide[sy & 1][..tw]).zip(&wide[sy2 & 1][..tw]) {
            // 합은 255 × 256 까지라 16 비트에 들어감
            *o = ((u16::from(s0) * (256 - fy)).wrapping_add(u16::from(s1) * fy) >> 8) as u8;
        }
        let cy = (sy / 2).min(mbh / 2 - 1);
        if have_c != cy {
            have_c = cy;
            let u = &p.yuv[ylen + cy * cw..ylen + cy * cw + cw];
            let v = &p.yuv[ylen + ulen + cy * cw..ylen + ulen + cy * cw + cw];
            for ((uo, vo), &(sx, _)) in ul[..tw].iter_mut().zip(&mut vl[..tw]).zip(&col[..tw]) {
                let c = (usize::from(sx) / 2).min(cw - 1);
                (*uo, *vo) = (u[c], v[c]);
            }
        }
        let out = &mut dst[(y0 + y) * w + x0..(y0 + y) * w + x1];
        msx_simd::yuv_to_rgb32(&yl[..tw], &ul[..tw], &vl[..tw], msx_simd::as_rgb32_mut(out), hd);
    }
    true
}


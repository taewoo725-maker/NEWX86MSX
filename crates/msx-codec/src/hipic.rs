// made in Kim.T.W. 수정일 : 2026-12-22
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
    let mut ylut = [0u8; 256];
    let mut clut = [0u8; 256];
    for v in 0..256i32 {
        ylut[v as usize] = (128 + (v - 128) * 17 / 16).clamp(0, 255) as u8;
        clut[v as usize] = (128 + (v - 128) * 9 / 8).clamp(0, 255) as u8;
    }
    for y in 0..h {
        let at = y * w;
        let row = &p.yuv[at..at + w];
        let up = &p.yuv[if y == 0 { at } else { at - w }..][..w];
        let down = &p.yuv[if y + 1 == h { at } else { at + w }..][..w];
        let o = &mut out[at..at + w];
        o[0] = ylut[usize::from(row[0])];
        o[w - 1] = ylut[usize::from(row[w - 1])];
        for x in 1..w - 1 {
            let c = i32::from(row[x]);
            let d = 4 * c - i32::from(row[x - 1]) - i32::from(row[x + 1]) - i32::from(up[x]) - i32::from(down[x]);
            // 아주 작은 차이(압축 잡음)는 키우지 않음
            let v = if d.abs() > 8 { (c + d * 3 / 16).clamp(0, 255) } else { c };
            o[x] = ylut[v as usize];
        }
    }
    for (o, &s) in out[y_len..all].iter_mut().zip(&p.yuv[y_len..all]) {
        *o = clut[usize::from(s)];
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
    let (mbw, mbh) = (p.mbw as usize, p.mbh as usize);
    let ylen = mbw * mbh;
    let cw = mbw / 2;
    let ulen = cw * (mbh / 2);
    if w == 0 || h == 0 || w > HI_MAXW || dst.len() < w * h || mbw < 2 || mbh < 2 || mbw > 4096 || p.yuv.len() < ylen + 2 * ulen || a.hh == 0 || a.sw == 0 || a.sh == 0 {
        return false;
    }
    let dst = &mut dst[..w * h];
    dst.fill(0);
    let (x0, x1) = (a.dx as usize * w / 256, (a.dx + a.dw) as usize * w / 256);
    let (y0, y1) = (a.dy as usize * h / a.hh as usize, (a.dy + a.dh) as usize * h / a.hh as usize);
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
    let (kr, kgu, kgv, kb) = if hd { (459, 55, 136, 541) } else { (409, 100, 208, 516) };
    let vstep = ((u64::from(a.sh) << 16) / th as u64) as i64;
    let mut line = [0u16; 4096];
    for y in 0..th {
        let at = (y as i64 * vstep + vstep / 2 - 0x8000).max(0);
        let sy = (a.ct as usize + (at >> 16) as usize).min(mbh - 1);
        let sy2 = (sy + 1).min(mbh - 1);
        let fy = ((at >> 8) & 255) as u32;
        let (r0, r1) = (&p.yuv[sy * mbw..sy * mbw + mbw], &p.yuv[sy2 * mbw..sy2 * mbw + mbw]);
        for ((l, &s0), &s1) in line[..mbw].iter_mut().zip(r0).zip(r1) {
            *l = ((u32::from(s0) * (256 - fy) + u32::from(s1) * fy) >> 8) as u16;
        }
        let cy = (sy / 2).min(mbh / 2 - 1);
        let u = &p.yuv[ylen + cy * cw..ylen + cy * cw + cw];
        let v = &p.yuv[ylen + ulen + cy * cw..ylen + ulen + cy * cw + cw];
        let out = &mut dst[(y0 + y) * w + x0..(y0 + y) * w + x1];
        for (o, &(sx, f)) in out.iter_mut().zip(&col[..tw]) {
            let sx = usize::from(sx);
            let f = u32::from(f);
            let yy = ((u32::from(line[sx]) * (256 - f) + u32::from(line[sx + 1]) * f) >> 8) as i32;
            let c = (sx / 2).min(cw - 1);
            let (d, e) = (i32::from(u[c]) - 128, i32::from(v[c]) - 128);
            let c = 298 * (yy - 16) + 128;
            let r = ((c + kr * e) >> 8).clamp(0, 255) as u32;
            let g = ((c - kgu * d - kgv * e) >> 8).clamp(0, 255) as u32;
            let b = ((c + kb * d) >> 8).clamp(0, 255) as u32;
            *o = r << 16 | g << 8 | b;
        }
    }
    true
}


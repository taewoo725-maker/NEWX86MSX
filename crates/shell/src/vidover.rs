// made in Kim.T.W. 수정일 : 2026-12-22
//! 동영상 **겹쳐 그리기**: MSX 화면을 그린 뒤, 영상이 써 넣은 그대로인 점에만 원래 화질의 그림을 덮는다.
//! MSX 프로그램이 위에 그린 것(표시줄·글자·메뉴)은 VRAM 이 달라지므로 그대로 보인다.

use msx_core::mmplay::Overlay;
use msx_core::vdp::Vdp;

/// MSX 그림이 뒤 버퍼에 놓인 자리 ([`crate::screen::Screen`] 의 값)
#[derive(Clone, Copy, Debug)]
pub struct Geo<'a> {
    pub w: u32,
    pub x0: u32,
    pub out_w: u32,
    /// 그림 칸의 줄 경계 (`Screen::row_y`)
    pub row_y: &'a [u32],
    pub voff: u32,
    pub disp_lines: u32,
    pub bgr: bool,
}

/// 지금 VDP 화면이 영상이 써 넣은 모드·쪽 그대로인가
pub fn matches(v: &Vdp<'_>, scr: i32) -> bool {
    let (mode, yjk) = match scr {
        5 => (0x06, false),
        6 => (0x08, false),
        7 => (0x0A, false),
        8 => (0x0E, false),
        12 => (0x0E, true),
        _ => return false,
    };
    v.reg[0] & 0x0E == mode
        && v.reg[1] & 0x40 != 0
        && (v.reg[25] & 0x08 != 0) == yjk
        && v.reg[2] & 0x60 == 0
        && v.reg[23] == 0
        && v.reg[26] == 0
        && v.reg[27] == 0
}

/// 뒤 버퍼의 줄 `rows.0..rows.1` 에 겹침. 그린 사각형 `(x0, y0, x1, y1)` (없으면 `None`)
pub fn draw(back: &mut [u32], g: &Geo<'_>, v: &Vdp<'_>, o: &Overlay<'_>, rows: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let (lines, stride) = (o.lines.min(g.disp_lines), o.stride as usize);
    let (pw, ph) = (o.w as usize, o.h as usize);
    if lines == 0 || pw == 0 || ph == 0 || o.pix.len() < pw * ph || g.out_w == 0 || !matches(v, o.scr) {
        return None;
    }
    // 화면 위치 조정 (R#18): 세로는 첫 줄 값, 가로는 줄마다
    let adj = |n: u8| if v.v9938 { (i32::from(n & 15) ^ 7) - 7 } else { 0 };
    let adj_v = adj(v.line_adj[0] >> 4);
    let row_of = |l: i32| -> u32 {
        let at = (l + adj_v).clamp(0, g.disp_lines as i32) as u32 + g.voff;
        g.row_y.get(at as usize).copied().unwrap_or(0)
    };
    // 큰 그림이 놓이는 화면 줄 (조정으로 밀려도 크기는 그대로)
    let top = i64::from(g.row_y[g.voff as usize]) + i64::from(adj_v) * i64::from(g.row_y[g.voff as usize + 1] - g.row_y[g.voff as usize]);
    let span = i64::from(g.row_y[(g.voff + lines) as usize] - g.row_y[g.voff as usize]).max(1);
    // 묶음: YJK(12)는 색을 네 점이 나눠 가져 4 바이트씩, 그 밖은 한 바이트씩
    let unit = if o.scr == 12 { 4 } else { 1 };
    let groups = stride / unit;
    let planar = matches!(o.scr, 7 | 8 | 12);
    if groups == 0 || o.key.len() < stride * lines as usize {
        return None;
    }
    let ow = g.out_w as usize;
    let mut drawn: Option<(u32, u32)> = None;
    for l in 0..lines {
        let (ya, yb) = (row_of(l as i32).max(rows.0), row_of(l as i32 + 1).min(rows.1));
        if ya >= yb {
            continue;
        }
        let base = l as usize * stride;
        let same = |k: usize| {
            (k * unit..k * unit + unit).all(|i| {
                let a = base + i;
                let p = if planar { (a >> 1) | ((a & 1) << 16) } else { a };
                v.vram.get(p) == Some(&o.key[a])
            })
        };
        let shift = i64::from(adj(v.line_adj[l as usize])) * i64::from(g.out_w) / 256;
        let mut k = 0usize;
        while k < groups {
            if !same(k) {
                k += 1;
                continue;
            }
            let start = k;
            while k < groups && same(k) {
                k += 1;
            }
            // 이어진 묶음 [start, k) → 화면 칸
            let xa = (start * ow / groups) as i64;
            let xb = (k * ow / groups) as i64;
            let (sa, sb) = ((xa + shift).clamp(0, ow as i64) as usize, (xb + shift).clamp(0, ow as i64) as usize);
            for y in ya..yb {
                let py = ((i64::from(y) - top).max(0) * ph as i64 / span).min(ph as i64 - 1) as usize;
                let src = &o.pix[py * pw..py * pw + pw];
                let at = (y * g.w + g.x0) as usize;
                let Some(dst) = back.get_mut(at + sa..at + sb) else { continue };
                // 가로: 16.16 고정소수점으로 한 칸씩
                let step = ((pw as u64) << 16) / ow as u64;
                let mut fx = (sa as i64 - shift).max(0) as u64 * step;
                for d in dst {
                    let c = src[((fx >> 16) as usize).min(pw - 1)];
                    *d = if g.bgr { c } else { (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16) & 0xFF };
                    fx += step;
                }
            }
            drawn = Some(drawn.map_or((ya, yb), |(a, b)| (a.min(ya), b.max(yb))));
        }
    }
    drawn.map(|(a, b)| (g.x0, a, g.x0 + g.out_w, b))
}


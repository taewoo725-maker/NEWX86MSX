// made in Kim.T.W. 수정일 : 2026-12-23
//! 동영상 **겹쳐 그리기**: MSX 화면을 그린 뒤, 영상이 써 넣은 그대로인 점에만 원래 화질의 그림을 덮는다.
//! MSX 프로그램이 위에 그린 것(표시줄·글자·메뉴)은 VRAM 이 달라지므로 그대로 보인다.

use msx_core::mmplay::{Overlay, V9_LINES};
use msx_core::v9990::{self, V9990};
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
    if o.full || lines == 0 || pw == 0 || ph == 0 || o.pix.len() < pw * ph || g.out_w == 0 || !matches(v, o.scr) {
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
    // 실제 칩은 짝수·홀수 번지를 나눠 담지만, VDP 가 이미 차례대로 풀어 담았으면(`il`) 그대로 읽음 (2026-12-23: 늘 나눠 읽어 SCREEN 7·8·12 에서 안 겹치던 것)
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
                let p = if planar && !v.il { (a >> 1) | ((a & 1) << 16) } else { a };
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

/// 영상 보기 단계: 열린 영상 없음 · 보통(처음 VDP 화면 그대로) · 슈퍼임포즈 · 노트북 화면 전체
pub const VIEW_SHUT: u8 = 0;
pub const VIEW_PLAIN: u8 = 1;
pub const VIEW_OVER: u8 = 2;
pub const VIEW_FULL: u8 = 3;

/// 다음 보기 단계: Q 마다 보통 → 슈퍼임포즈 → 전체 화면 → 보통 … 으로 돈다. `open` = 영상이 열려 있음,
/// `sup` = 슈퍼임포즈(P4 = 16)로 연 영상 (슈퍼임포즈에서 시작), `cart` = 카트리지 자체 화면 (밑에 VDP 그림이 없어 전체 화면과만 오감), `q` = Q 를 누름
pub fn next_view(now: u8, open: bool, sup: bool, cart: bool, q: bool) -> u8 {
    if !open {
        return VIEW_SHUT;
    }
    let now = match now {
        VIEW_SHUT if sup => VIEW_OVER,
        VIEW_SHUT => VIEW_PLAIN,
        _ => now,
    };
    let now = if cart { now.max(VIEW_OVER) } else { now };
    match (q, now) {
        (false, _) => now,
        (true, VIEW_PLAIN) => VIEW_OVER,
        (true, VIEW_OVER) => VIEW_FULL,
        (true, _) if cart => VIEW_OVER,
        (true, _) => VIEW_PLAIN,
    }
}

/// V9990 화면에서 영상 그림이 놓인 자리 (뒤 버퍼 화소)
#[derive(Clone, Copy, Debug)]
pub struct V9Geo<'a> {
    /// 화면 그림 칸
    pub x0: u32,
    pub y0: u32,
    pub out_w: u32,
    pub out_h: u32,
    /// 출력 점 → V9990 점, 출력 첫 줄의 V9990 줄, 출력 줄 수
    map: &'a [u16; v9990::FBW],
    line0: i32,
    rows: u32,
    /// 그림이 있는 가로 칸 (그림 칸 기준)
    xa: u32,
    xb: u32,
    /// 그 칸에 보이는 V9990 점의 범위 (좌우가 조금 잘려 나감)와 그림 전체의 점 수
    da: u32,
    db: u32,
    vw: u32,
}

impl V9Geo<'_> {
    /// 겹칠 큰 그림의 크기 (화면 밖으로 잘린 곳까지 V9990 그림 전체)
    pub fn size(&self) -> (u32, u32) {
        ((self.xb - self.xa) * self.vw / (self.db - self.da), V9_LINES * self.out_h / self.rows)
    }
}

/// 지금 V9990 화면이 영상(OPEN 의 13·14)이 켠 그대로면 그 자리
pub fn v9_geo<'a>(v: &'a V9990<'_>, scr: i32, (x0, y0, out_w, out_h): (u32, u32, u32, u32)) -> Option<V9Geo<'a>> {
    let (mode, vw) = match scr {
        13 => (0x97, 384),
        14 => (0xAA, 768),
        _ => return None,
    };
    let (map, line0, r6) = v.bitmap_view()?;
    let rows = u32::try_from(v.rows).ok().filter(|&r| r > 0)?;
    if r6 != mode || out_w == 0 || out_w as usize > MAX_W || out_h == 0 {
        return None;
    }
    let on = |x: &u32| map[*x as usize * v9990::FBW / out_w as usize] != v9990::NO_DOT;
    let xa = (0..out_w).find(on)?;
    let xb = (0..out_w).rev().find(on)? + 1;
    let dot = |x: u32| u32::from(map[x as usize * v9990::FBW / out_w as usize]);
    let (da, db) = (dot(xa), dot(xb - 1) + 1);
    if da >= db || db > vw {
        return None;
    }
    Some(V9Geo { x0, y0, out_w, out_h, map, line0, rows, xa, xb, da, db, vw })
}

const MAX_W: usize = 4096;

/// [`draw`] 의 V9990 판: 영상 점으로 표시된 곳에만 큰 그림을 덮음. `w` = 뒤 버퍼 가로
pub fn draw_v9(back: &mut [u32], w: u32, bgr: bool, g: &V9Geo<'_>, o: &Overlay<'_>, rows: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let (pw, ph, stride) = (o.w as usize, o.h as usize, o.stride as usize);
    let span = (g.xb - g.xa) as usize;
    if o.full || !matches!(o.scr, 13 | 14) || o.lines != V9_LINES || pw == 0 || ph == 0 || pw > MAX_W || o.pix.len() < pw * ph || o.key.len() < stride * V9_LINES as usize {
        return None;
    }
    let (ya, yb) = (rows.0.max(g.y0), rows.1.min(g.y0 + g.out_h));
    let mut px = [0u16; MAX_W];
    for (x, p) in px[..span].iter_mut().enumerate() {
        // 칸 가운데가 가리키는 V9990 점 → 큰 그림의 점
        let d2 = 2 * span as u64 * u64::from(g.da) + (2 * x as u64 + 1) * u64::from(g.db - g.da);
        *p = (d2 * pw as u64 / (2 * span as u64 * u64::from(g.vw))).min(pw as u64 - 1) as u16;
    }
    let straight = bgr && span > 0 && usize::from(px[span - 1] - px[0]) == span - 1 && px[..span].windows(2).all(|p| p[1] == p[0] + 1);
    // 이어진 영상 점 토막 (그림 칸 기준). 넘치면 나머지는 V9990 그림 그대로
    let mut runs = [(0u16, 0u16); 64];
    let (mut n, mut have) = (0usize, -1i64);
    let mut drawn: Option<(u32, u32)> = None;
    for y in ya..yb {
        let ry = i64::from(y - g.y0) * i64::from(g.rows) + i64::from(g.line0) * i64::from(g.out_h);
        let l = ry.div_euclid(i64::from(g.out_h));
        if !(0..i64::from(V9_LINES)).contains(&l) {
            continue;
        }
        if l != have {
            have = l;
            n = 0;
            let key = &o.key[l as usize * stride..][..stride];
            let mut start = None;
            for x in 0..=span {
                let hit = x < span && {
                    let d = usize::from(g.map[(x + g.xa as usize) * v9990::FBW / g.out_w as usize]);
                    key.get(d / 8).is_some_and(|b| b & (0x80 >> (d & 7)) != 0)
                };
                match (hit, start) {
                    (true, None) => start = Some(x),
                    (false, Some(s)) => {
                        if let Some(r) = runs.get_mut(n) {
                            *r = (s as u16, x as u16);
                            n += 1;
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        if n == 0 {
            continue;
        }
        let py = ((ry * ph as i64) / (i64::from(g.out_h) * i64::from(V9_LINES))).min(ph as i64 - 1) as usize;
        let src = &o.pix[py * pw..][..pw];
        let at = (y * w + g.x0 + g.xa) as usize;
        for &(a, b) in &runs[..n] {
            let (a, b) = (usize::from(a), usize::from(b));
            let Some(dst) = back.get_mut(at + a..at + b) else { continue };
            if straight {
                dst.copy_from_slice(&src[usize::from(px[a])..][..b - a]);
                continue;
            }
            for (d, &x) in dst.iter_mut().zip(&px[a..b]) {
                let c = src[usize::from(x)];
                *d = if bgr { c } else { (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16) & 0xFF };
            }
        }
        drawn = Some(drawn.map_or((y, y + 1), |(a, _)| (a, y + 1)));
    }
    drawn.map(|(a, b)| (g.x0 + g.xa, a, g.x0 + g.xb, b))
}

/// Q 안내 알림 카드의 (제목, 덧말): 지금 보기와 다음 Q 가 할 일. `cart` = 카트리지 자체 화면. 한국어·일본어 밖에는 영어
pub fn view_note(lang: u8, view: u8, cart: bool) -> (&'static str, &'static str) {
    if cart && view != VIEW_FULL {
        return match lang {
            0 => ("보통 화면", "Q 를 누르면 전체 화면"),
            2 => ("標準画面", "Q キーで全画面"),
            _ => ("Normal view", "Press Q for full screen"),
        };
    }
    match (lang, view) {
        (0, VIEW_PLAIN) => ("보통 화면", "Q 를 누르면 슈퍼임포즈"),
        (0, VIEW_OVER) => ("슈퍼임포즈", "Q 를 누르면 전체 화면"),
        (0, _) => ("전체 화면", "Q 를 누르면 보통 화면"),
        (2, VIEW_PLAIN) => ("標準画面", "Q キーでスーパーインポーズ"),
        (2, VIEW_OVER) => ("スーパーインポーズ", "Q キーで全画面"),
        (2, _) => ("全画面", "Q キーで標準画面"),
        (_, VIEW_PLAIN) => ("Normal view", "Press Q for superimpose"),
        (_, VIEW_OVER) => ("Superimpose", "Press Q for full screen"),
        _ => ("Full screen", "Press Q for normal view"),
    }
}

/// 표시줄이 화면 아래에서 차지하는 높이 (화면 점). `row_y` = MSX 줄 → 화면 줄, 영상 그림은 212 줄 가운데 앞 192 줄
pub fn bar_height(row_y: &[u32], voff: u32, disp_lines: u32, h: u32) -> u32 {
    let row = (voff + disp_lines * 192 / 212) as usize;
    row_y.get(row).map_or(0, |&y| h.saturating_sub(y))
}

/// 화면 전체용 그림([`Overlay::full`])을 뒤 버퍼 `w`×`h` 가득 올림 (크기가 다르면 가까운 점으로 늘임)
pub fn draw_full(back: &mut [u32], w: u32, h: u32, bgr: bool, o: &Overlay<'_>) -> bool {
    let (w, h, pw, ph) = (w as usize, h as usize, o.w as usize, o.h as usize);
    if !o.full || w == 0 || h == 0 || pw == 0 || ph == 0 || back.len() < w * h || o.pix.len() < pw * ph {
        return false;
    }
    let step = ((pw as u64) << 16) / w as u64;
    for (y, dst) in back[..w * h].chunks_exact_mut(w).enumerate() {
        let src = &o.pix[y * ph / h * pw..][..pw];
        if pw == w && bgr {
            dst.copy_from_slice(src);
            continue;
        }
        for (x, d) in dst.iter_mut().enumerate() {
            let c = src[((x as u64 * step) >> 16) as usize];
            *d = if bgr { c } else { (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16) & 0xFF };
        }
    }
    true
}


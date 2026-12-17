// made in Kim.T.W. 수정일 : 2026-12-03
//! 새 인터페이스(시안 2026-12-03)의 글꼴: Inter + Noto Sans KR, JetBrains Mono. `tools/uifont/mkuifont.py` 가 32 점 크기로 구운 4비트 알파 비트맵을
//! 부팅 때 한 번 풀어 두고([`load`]), 그릴 때 필요한 크기로 면적 평균해 줄여 그린다. 풀지 않았으면 새 창은 쓰지 않는다([`ready`]).

use crate::overlay::Canvas;

/// 글꼴 갈래 (시안의 굵기)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Regular,
    Semi,
    Bold,
    Mono,
    MonoBold,
}

const PACKED: [&[u8]; 5] = [
    include_bytes!("../data/uifont/ui400.uifz"),
    include_bytes!("../data/uifont/ui600.uifz"),
    include_bytes!("../data/uifont/ui700.uifz"),
    include_bytes!("../data/uifont/mono500.uifz"),
    include_bytes!("../data/uifont/mono700.uifz"),
];

const HEAD: usize = 16;
const REC: usize = 16;

/// 풀어 둔 글꼴 다섯 벌
pub struct Fonts {
    d: [&'static [u8]; 5],
}

static FONTS: hal::sref::StaticRef<Fonts> = hal::sref::StaticRef::new();

fn unpacked_len(p: &[u8]) -> usize {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize
}

/// [`load`] 에 줄 자리 크기
pub fn need() -> usize {
    PACKED.iter().map(|p| unpacked_len(p)).sum()
}

/// 글꼴을 `store` 에 푼다. 자리가 모자라거나 자료가 깨졌으면 `None` (옛 모양으로 남는다)
pub fn unpack(store: &'static mut [u8]) -> Option<Fonts> {
    let mut rest = store;
    let mut d: [&'static [u8]; 5] = [&[]; 5];
    for (slot, p) in d.iter_mut().zip(PACKED) {
        let n = unpacked_len(p);
        if rest.len() < n {
            return None;
        }
        let (a, b) = rest.split_at_mut(n);
        rest = b;
        if crate::pngdec::zlib_uncompress(a, &p[4..]) != Some(n) || !a.starts_with(b"UIF1") {
            return None;
        }
        *slot = a;
    }
    Some(Fonts { d })
}

/// 푼 글꼴을 쓰기 시작한다
pub fn install(f: &'static Fonts) {
    FONTS.set(Some(f));
}

pub fn ready() -> bool {
    FONTS.get().is_some()
}

fn data(f: Face) -> Option<&'static [u8]> {
    FONTS.get().map(|v| v.d[f as usize])
}

#[derive(Clone, Copy)]
struct Glyph<'a> {
    w: u32,
    h: u32,
    left: i32,
    top: i32,
    /// 1/16 점 (원본 크기)
    adv: u32,
    bits: &'a [u8],
}

fn le32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

struct Src<'a> {
    d: &'a [u8],
    em: u32,
    ascent: u32,
    line: u32,
    n: usize,
}

impl<'a> Src<'a> {
    fn new(d: &'a [u8]) -> Self {
        let le16 = |o: usize| u32::from(u16::from_le_bytes([d[o], d[o + 1]]));
        Self {
            d,
            em: le16(4).max(1),
            ascent: le16(6),
            line: le16(8),
            n: le32(d, 12) as usize,
        }
    }

    fn find(&self, cp: u32) -> Option<Glyph<'a>> {
        let (mut lo, mut hi) = (0, self.n);
        while lo < hi {
            let m = (lo + hi) / 2;
            let o = HEAD + m * REC;
            let c = le32(self.d, o);
            if c < cp {
                lo = m + 1;
            } else if c > cp {
                hi = m;
            } else {
                let (w, h) = (u32::from(self.d[o + 8]), u32::from(self.d[o + 9]));
                let at = HEAD + self.n * REC + le32(self.d, o + 4) as usize;
                let bits = self.d.get(at..at + (w.div_ceil(2) * h) as usize)?;
                let left = i32::from(self.d[o + 10] as i8);
                let top = i32::from(self.d[o + 11] as i8);
                let adv = u32::from(u16::from_le_bytes([self.d[o + 12], self.d[o + 13]]));
                return Some(Glyph {
                    w,
                    h,
                    left,
                    top,
                    adv,
                    bits,
                });
            }
        }
        None
    }

    /// 글자표에 없으면 보통 글꼴에서, 거기도 없으면 `?`
    fn glyph(&self, cp: u32) -> Option<(Glyph<'a>, u32)> {
        if let Some(g) = self.find(cp) {
            return Some((g, self.em));
        }
        if let Some(r) = data(Face::Regular).map(Src::new)
            && let Some(g) = r.find(cp)
        {
            return Some((g, r.em));
        }
        self.find(u32::from('?')).map(|g| (g, self.em))
    }
}

/// 크기 `px`(글자 크기, 화면 점)로 그릴 때의 글 폭
pub fn width(face: Face, s: &str, px: u32) -> u32 {
    let Some(d) = data(face) else { return 0 };
    let src = Src::new(d);
    let sum: u32 = s
        .chars()
        .filter_map(|ch| src.glyph(u32::from(ch)))
        .map(|(g, em)| g.adv * px * 16 / em)
        .sum();
    sum.div_ceil(256)
}

/// 원본 한 점의 진하기 0~15
fn alpha(g: &Glyph<'_>, x: u32, y: u32) -> u32 {
    let b = g.bits[(y * g.w.div_ceil(2) + x / 2) as usize];
    u32::from(if x & 1 == 0 { b >> 4 } else { b & 15 })
}

/// 글자 하나를 원본 → `px/em` 배로 면적 평균해 그린다. 좌표는 1/256 화면 점
fn blit(c: &mut Canvas<'_>, g: &Glyph<'_>, x256: i64, y256: i64, px: u32, em: u32, rgb: u32) {
    if g.w == 0 {
        return;
    }
    // 원본 한 점의 화면 크기 (1/256 점)
    let k = i64::from(px) * 256 / i64::from(em);
    if k <= 0 {
        return;
    }
    let (x0, y0) = (x256 + i64::from(g.left) * k, y256 + i64::from(g.top) * k);
    let (x1, y1) = (x0 + i64::from(g.w) * k, y0 + i64::from(g.h) * k);
    let (bx, by) = (x0.div_euclid(256), y0.div_euclid(256));
    let key = || {
        crate::damage::key(&[
            5,
            g.bits.as_ptr() as usize as u32,
            x256 as u32,
            y256 as u32,
            px,
            em,
            rgb,
        ])
    };
    if !crate::damage::op(
        c,
        bx,
        by,
        (x1 - 1).div_euclid(256) - bx + 1,
        (y1 - 1).div_euclid(256) - by + 1,
        key,
    ) {
        return;
    }
    for ty in y0.div_euclid(256)..=(y1 - 1).div_euclid(256) {
        for tx in x0.div_euclid(256)..=(x1 - 1).div_euclid(256) {
            let (l, t) = (tx * 256, ty * 256);
            let mut sum = 0i64;
            let mut sy = ((t - y0).max(0)) / k;
            while sy < i64::from(g.h) && y0 + sy * k < t + 256 {
                let oy = (y0 + (sy + 1) * k).min(t + 256) - (y0 + sy * k).max(t);
                let mut sx = ((l - x0).max(0)) / k;
                while sx < i64::from(g.w) && x0 + sx * k < l + 256 {
                    let ox = (x0 + (sx + 1) * k).min(l + 256) - (x0 + sx * k).max(l);
                    sum += ox * oy * i64::from(alpha(g, sx as u32, sy as u32));
                    sx += 1;
                }
                sy += 1;
            }
            let a = (sum * 255 / (15 * 256 * 256)) as u32;
            if a != 0 && tx >= 0 && ty >= 0 {
                c.blend(tx as u32, ty as u32, a.min(255), rgb);
            }
        }
    }
}

/// 높이 `h` 인 칸(윗변 `y`) 안에서 세로 가운데로 글을 그린다. 폭이 `max` 를 넘으면 뒤를 `…` 로 줄인다. 그린 폭
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas<'_>,
    face: Face,
    x: u32,
    y: u32,
    h: u32,
    s: &str,
    px: u32,
    color: [u8; 3],
    max: u32,
) -> u32 {
    let Some(d) = data(face) else { return 0 };
    let src = Src::new(d);
    let rgb = crate::ui::rgb(color);
    let k = i64::from(px) * 256 / i64::from(src.em);
    let base = i64::from(y) * 256 + (i64::from(h) * 256 - i64::from(src.line) * k) / 2;
    let cut = width(face, s, px) > max;
    let limit = if cut {
        max.saturating_sub(width(face, "…", px))
    } else {
        max
    };
    let mut pen = i64::from(x) * 256;
    let end = |pen: i64| ((pen - i64::from(x) * 256 + 255) / 256) as u32;
    let _ = src.ascent; // 글자의 top 이 이미 윗변 기준
    for ch in s.chars() {
        let Some((g, em)) = src.glyph(u32::from(ch)) else {
            continue;
        };
        let adv = i64::from(g.adv) * i64::from(px) * 16 / i64::from(em);
        if end(pen + adv) > limit {
            break;
        }
        blit(c, &g, pen, base, px, em, rgb);
        pen += adv;
    }
    if cut && let Some((g, em)) = src.glyph(u32::from('…')) {
        blit(c, &g, pen, base, px, em, rgb);
        pen += i64::from(g.adv) * i64::from(px) * 16 / i64::from(em);
    }
    end(pen)
}

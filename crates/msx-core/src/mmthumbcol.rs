// made in Kim.T.W. 수정일 : 2026-12-23
//! X86 Multimedia **색 썸네일** (34h THUMBFMT + 31h 플래그 bit2, 약속은 `docs\X86MM_영상썸네일_명령_설계_20261220.md` "색 썸네일" 절).
//! MSX 가 준 크기(최대 192×54)와 16색 색표에 맞춰 장면을 줄이고(칸 평균 RGB) → 밝기를 늘리고 → 오차 확산으로 색표 번호를 고른다. 모두 정수 계산이고 MSX·해독기를 모른다.
//! 방법은 X86MV 가 실제 영상으로 고른 것(`시험\색썸네일_기준.py`)이고, 밝기 폭이 좁은 장면만 다르다([`Lift::new`]).

use crate::mmthumb::{MvFmt, MvKind};
use crate::vdp::yjk_line;

/// 색 그림의 최대 가로·세로 (점)
pub const CW: usize = 192;
pub const CH: usize = 54;
/// 색 그림 한 장의 최대 바이트 수 (한 바이트에 두 점)
pub const CPIC_BYTES: usize = CW * CH / 2;
/// 34h 인자 수: 가로 1 + 세로 1 + 색표 32
pub const FMT_ARGS: usize = 34;

/// 그림이 놓인 네모 (왼쪽, 위, 오른쪽 다음, 아래 다음)
pub type Rect = (u32, u32, u32, u32);

/// MSX 가 34h 로 준 모양. 0 으로 채우면 "받은 적 없음"
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThumbFmt {
    pub w: u8,
    pub h: u8,
    /// 색표 16칸 × 2바이트 (`0RRR0BBB`, `00000GGG`)
    pub pal: [u8; 32],
}

impl ThumbFmt {
    pub const NONE: Self = Self { w: 0, h: 0, pal: [0; 32] };

    /// 34h 인자에서 (안 쓰는 비트는 지움 — 같은 색표면 같은 값이 되게)
    pub fn from_args(a: &[u8; FMT_ARGS]) -> Self {
        let mut f = Self { w: a[0], h: a[1], pal: [0; 32] };
        for i in 0..16 {
            f.pal[2 * i] = a[2 + 2 * i] & 0x77;
            f.pal[2 * i + 1] = a[3 + 2 * i] & 0x07;
        }
        f
    }

    /// 가로 짝수 2~192, 세로 1~54
    pub fn ok(&self) -> bool {
        self.w >= 2 && self.w & 1 == 0 && usize::from(self.w) <= CW && self.h >= 1 && usize::from(self.h) <= CH
    }

    /// 캐시 열쇠에 넣을 값 (크기 + 색표). 밝기 그림은 0
    pub fn sig(&self) -> u32 {
        let mut b = [0u8; FMT_ARGS];
        b[0] = self.w;
        b[1] = self.h;
        b[2..].copy_from_slice(&self.pal);
        crate::mmthumbcache::hash2(&b).0 | 1
    }

    /// 색표 → 8비트 RGB
    fn rgb(&self) -> [[i32; 3]; 16] {
        core::array::from_fn(|i| pal_rgb(&self.pal[2 * i..]).map(i32::from))
    }
}

/// MSX2 팔레트 두 바이트(`0RRR0BBB`, `00000GGG`) → 8비트 RGB
fn pal_rgb(p: &[u8]) -> [u8; 3] {
    [(p[0] >> 4) & 7, p[1] & 7, p[0] & 7].map(|v| (u32::from(v) * 255 / 7) as u8)
}

/// MV 프레임 `buf` 의 한 줄 `y` 를 RGB 로 (`out` 앞 `fmt.w` 칸)
fn mv_row(fmt: &MvFmt, buf: &[u8], pal: &[[u8; 3]; 16], y: usize, out: &mut [[u8; 3]; 512]) {
    match fmt.kind {
        MvKind::Tile2 => {
            for tx in 0..32usize {
                let a = ((y >> 3) * 32 + tx) * 8 + (y & 7);
                let (pat, col) = (buf[a], buf[6144 + a]);
                let (fg, bg) = (pal[usize::from(col >> 4)], pal[usize::from(col & 15)]);
                for k in 0..8 {
                    out[tx * 8 + k] = if pat >> (7 - k) & 1 != 0 { fg } else { bg };
                }
            }
        }
        MvKind::Pal4 => {
            let n = fmt.w as usize / 2;
            for (x, &b) in buf[y * n..(y + 1) * n].iter().enumerate() {
                out[2 * x] = pal[usize::from(b >> 4)];
                out[2 * x + 1] = pal[usize::from(b & 15)];
            }
        }
        MvKind::Pal2 => {
            for (x, &b) in buf[y * 128..(y + 1) * 128].iter().enumerate() {
                for k in 0..4 {
                    out[4 * x + k] = pal[usize::from(b >> (6 - 2 * k) & 3)];
                }
            }
        }
        MvKind::Grb => {
            for (o, &b) in out.iter_mut().zip(&buf[y * 256..(y + 1) * 256]) {
                let (g, r, bl) = (u32::from(b >> 5), u32::from(b >> 2 & 7), u32::from(b & 3));
                *o = [(r * 255 / 7) as u8, (g * 255 / 7) as u8, (bl * 255 / 3) as u8];
            }
        }
        MvKind::Yjk4 | MvKind::Yjk5 => {
            let yae = fmt.kind == MvKind::Yjk4;
            let mut raw = [0u8; 256];
            raw.copy_from_slice(&buf[y * 256..(y + 1) * 256]);
            if yae {
                raw.iter_mut().for_each(|b| *b &= !8); // 색표로 칠한 점도 밝기로 봄 (밝기 썸네일과 같음)
            }
            let (mut rgb, mut idx) = ([[0u8; 3]; 256], [0u8; 256]);
            yjk_line(&raw, yae, &mut rgb, &mut idx);
            out[..256].copy_from_slice(&rgb);
        }
    }
}

/// MV 프레임 한 장을 `w`×`h` 칸의 평균 RGB(`dst`, 칸마다 3바이트)로 줄임. 놓는 자리는 밝기 썸네일(`mv_luma`)과 같다.
/// 돌려줌: 그림이 놓인 네모. `buf` 가 `fmt.rd` 보다 짧으면 `None`
pub fn mv_rgb(fmt: &MvFmt, buf: &[u8], dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<Rect> {
    if buf.len() < fmt.rd || w == 0 || h == 0 || dst.len() < (w * h * 3) as usize {
        return None;
    }
    let mut pal = [[0u8; 3]; 16];
    match fmt.kind {
        MvKind::Tile2 => (1..16).for_each(|i| pal[i] = pal_rgb(&buf[fmt.pal + (i - 1) * 2..])), // 0번은 검정
        MvKind::Pal4 | MvKind::Pal2 => (0..16).for_each(|i| pal[i] = pal_rgb(&buf[fmt.pal + i * 2..])),
        _ => {}
    }
    // 보이는 비율은 4:3 (칸 전체를 16:9 로 봄)
    let tw = if letterbox { (w * 3 / 4).max(1) } else { w };
    let ox = (w - tw) / 2;
    dst[..(w * h * 3) as usize].fill(0);
    let mut line = [[0u8; 3]; 512];
    for y in 0..h {
        let sy0 = y * 192 / h;
        let sy1 = ((y + 1) * 192).div_ceil(h).clamp(sy0 + 1, 192);
        let mut col = [[0u32; 3]; 512];
        for sy in sy0..sy1 {
            mv_row(fmt, buf, &pal, sy as usize, &mut line);
            for (c, p) in col[..fmt.w as usize].iter_mut().zip(&line) {
                for k in 0..3 {
                    c[k] += u32::from(p[k]);
                }
            }
        }
        for x in 0..tw {
            let sx0 = x * fmt.w / tw;
            let sx1 = ((x + 1) * fmt.w).div_ceil(tw).clamp(sx0 + 1, fmt.w);
            let n = (sx1 - sx0) * (sy1 - sy0);
            let o = ((y * w + ox + x) * 3) as usize;
            for k in 0..3 {
                dst[o + k] = (col[sx0 as usize..sx1 as usize].iter().map(|c| c[k]).sum::<u32>() / n) as u8;
            }
        }
    }
    Some((ox, 0, ox + tw, h))
}

fn luma(c: &[u8]) -> i32 {
    (77 * i32::from(c[0]) + 150 * i32::from(c[1]) + 29 * i32::from(c[2])) >> 8
}

/// 장면의 밝기를 늘리는 값: `lo` 를 0 으로 `gain`(/256) 배, 색 차이는 `cgain`(/256) 배까지
struct Lift {
    lo: i32,
    gain: i32,
    cgain: i32,
}

impl Lift {
    /// 밝기 분포의 2 %~98 % 를 0~255 로. 폭이 40 보다 좁으면 40 으로 보되, 그 40 칸을 장면의 원래 밝기만큼 옮겨 놓는다 — 아래에만 맞추면 온통 밝은 장면이 새까매지므로
    fn new(hist: &[u32; 256]) -> Self {
        let n: u32 = hist.iter().sum();
        let pct = |p: u32| -> i32 {
            let want = (n * p / 100).max(1);
            let mut acc = 0u32;
            for (i, &c) in hist.iter().enumerate() {
                acc += c;
                if acc >= want {
                    return i as i32;
                }
            }
            255
        };
        let (mut lo, hi) = (pct(2), pct(98));
        let mut span = hi - lo;
        if span < 40 {
            lo -= (40 - span) * ((lo + hi) / 2) / 255;
            span = 40;
        }
        let gain = 255 * 256 / span;
        Self { lo, gain, cgain: gain.min(410) }
    }

    fn apply(&self, c: &[u8]) -> [i32; 3] {
        let y = luma(c);
        let y2 = ((y - self.lo) * self.gain / 256).clamp(0, 255);
        let s = (90 + y2 * 256 / 110).min(256); // 어두운 점은 색을 줄임 (.35 + Y/110)
        core::array::from_fn(|k| (y2 + (i32::from(c[k]) - y) * self.cgain * s / 65536).clamp(0, 255))
    }
}

/// 색표에서 가장 가까운 칸
fn near(pal: &[[i32; 3]; 16], c: [i32; 3]) -> usize {
    let mut best = (i32::MAX, 0usize);
    for (i, p) in pal.iter().enumerate() {
        let (r, g, b) = (p[0] - c[0], p[1] - c[1], p[2] - c[2]);
        let d = 77 * r * r + 150 * g * g + 29 * b * b;
        if d < best.0 {
            best = (d, i);
        }
    }
    best.1
}

/// 평균 RGB(`rgb`, 점마다 3바이트) → 색표 번호 그림(`out`, 한 바이트에 두 점). 네모 `r` 밖은 검정에 가장 가까운 색.
/// `flat` 이면(플래그 bit1) 밝기를 늘리지 않는다
pub fn pack_color(rgb: &[u8], r: Rect, fmt: &ThumbFmt, flat: bool, out: &mut [u8]) {
    let (w, h) = (usize::from(fmt.w), usize::from(fmt.h));
    let (x0, y0, x1, y1) = (r.0 as usize, r.1 as usize, (r.2 as usize).min(w), (r.3 as usize).min(h));
    let pal = fmt.rgb();
    let black = near(&pal, [0; 3]) as u8;
    out[..w * h / 2].fill(black << 4 | black);
    let lift = (!flat).then(|| {
        let mut hist = [0u32; 256];
        for y in y0..y1 {
            for c in rgb[(y * w + x0) * 3..(y * w + x1) * 3].as_chunks::<3>().0 {
                hist[luma(c) as usize] += 1;
            }
        }
        Lift::new(&hist)
    });
    // 오차 확산: 다음 점 7, 아랫줄 3·5·1 (/16), 오차의 0.6 만 넘기고 한 점에 더하는 것은 ±28 까지. 칸 번호는 x + 1
    let (mut cur, mut next) = ([[0i32; 3]; CW + 2], [[0i32; 3]; CW + 2]);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = y * w + x;
            let c = &rgb[p * 3..p * 3 + 3];
            let base = lift.as_ref().map_or_else(|| core::array::from_fn(|k| i32::from(c[k])), |l| l.apply(c));
            let v: [i32; 3] = core::array::from_fn(|k| (base[k] + ((cur[x + 1][k] * 154 + 2048) >> 12).clamp(-28, 28)).clamp(0, 255));
            let i = near(&pal, v);
            let b = &mut out[p / 2];
            *b = if p & 1 == 0 { *b & 0x0F | (i as u8) << 4 } else { *b & 0xF0 | i as u8 };
            for k in 0..3 {
                let e = v[k] - pal[i][k];
                cur[x + 2][k] += e * 7;
                next[x][k] += e * 3;
                next[x + 1][k] += e * 5;
                next[x + 2][k] += e;
            }
        }
        cur = next;
        next = [[0; 3]; CW + 2];
    }
}

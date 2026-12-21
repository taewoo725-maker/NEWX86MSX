// made in Kim.T.W. 수정일 : 2026-12-21
//! 화면 글꼴 — 9.0.23 `kernel/font_data.c` 의 내장 `font_small`(Galmuri11, SIL OFL — `data/LICENSE-Galmuri-OFL.txt`).
//! 1비트 점글꼴: 줄 높이 16, 기준선 14, 글자 3358개(라틴·한글·가나 등). 데이터는 `tools/fontgen/mkfont.py` 가 C 표에서 뽑는다.
//!
//! 글자표(`font_small.tab`)는 12바이트씩 `cp u32 · off u32 · adv u8 · bpr u8 · 0 · 0`(cp 오름차순, 9.0.23 `FontGlyph`)이고
//! 비트맵(`font_small.bits`)의 `off` 에서 16줄 × `bpr` 바이트가 이어진다(줄마다 왼쪽 비트가 맨 왼쪽 점).
//!
//! **USB 글꼴 파일**(U-20, 9.0.23 `fe.c` `fx_install`): 설정 `Font=<이름>`(`-` 또는 없음 = 내장)이면 부팅 때 `\fonts\<이름>`(`.x8f`, 9.0.23
//! `tools/mkfont.py` 꼴 — GothicKR·HappyKR·NotoSansKR)을 읽어 [`install`] 한다. 그러면 [`SMALL`] 을 쓰는 모든 그리기가 그 파일의 작은 글꼴(줄 높이 16,
//! 4비트 알파 = 부드러운 글꼴)을 쓰고, 배율 2 에서는 파일의 아홉째 글꼴(줄 높이 32)을 그대로 그린다(9.0.23 `font_small_hd`).
//! 파일이 틀리면 내장 글꼴 그대로 (9.0.23 `fx_err` 2 머리 틀림 · 3 글꼴 표 틀림).

/// 글자 하나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// 가로 폭(점)
    pub adv: u8,
    bpr: u8,
    off: u32,
}

/// 글꼴
pub struct Font {
    tab: &'static [u8],
    bits: &'static [u8],
    /// 줄 높이
    pub height: u32,
    /// 기준선(위에서부터)
    pub ascent: u32,
    /// 4비트 알파(부드러운 글꼴, 9.0.23 `UiFont.aa`). 아니면 1비트 점글꼴
    aa: bool,
    /// 배율 2 에서 대신 그리는 두 배 글꼴 (글자표, 비트맵, 줄 높이, 기준선) — 9.0.23 `UiFont.hd`
    hd: Option<(&'static [u8], &'static [u8], u32, u32)>,
    /// 내장 글꼴: USB 글꼴이 [`install`] 되어 있으면 그것을 씀
    swap: bool,
}

const REC: usize = 12;

/// 내장 작은 글꼴(줄 높이 16)
pub static SMALL: Font = Font {
    tab: include_bytes!("../data/font_small.tab"),
    bits: include_bytes!("../data/font_small.bits"),
    height: 16,
    ascent: 14,
    aa: false,
    hd: None,
    swap: true,
};

/// X86 Multimedia TEXT(30h) 용 1비트 점글꼴 — 글자표·비트맵을 그대로 읽는다(USB 글꼴로 바뀌지 않음).
/// 9.0.23 `font_t9`(Galmuri9, 줄 높이 10, 20503자). C 처럼 큰 글꼴은 끼우지 않는다(`mmtext_font_big` 을 끼우는 곳이 없음).
pub struct TextTable {
    tab: &'static [u8],
    bits: &'static [u8],
    height: i32,
}

impl msx_core::mmtext::TextFont for TextTable {
    fn height(&self) -> i32 {
        self.height
    }
    fn aa(&self) -> bool {
        false
    }
    fn glyph(&self, cp: u32) -> Option<msx_core::mmtext::Glyph> {
        let (mut lo, mut hi) = (0isize, (self.tab.len() / REC) as isize - 1);
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let r = &self.tab[mid as usize * REC..mid as usize * REC + REC];
            let c = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
            if c == cp {
                return Some(msx_core::mmtext::Glyph {
                    off: u32::from_le_bytes([r[4], r[5], r[6], r[7]]),
                    adv: r[8],
                    bpr: r[9],
                });
            }
            if c < cp {
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        None
    }
    fn bits(&self) -> &[u8] {
        self.bits
    }
}

/// TEXT 작은 글꼴 (`font_t9`, Galmuri9)
pub static TEXT_SMALL: TextTable = TextTable {
    tab: include_bytes!("../data/font_t9.tab"),
    bits: include_bytes!("../data/font_t9.bits"),
    height: 10,
};

/// USB 에서 읽은 글꼴 (없으면 내장)
static USB_FONT: hal::sref::StaticRef<Font> = hal::sref::StaticRef::new();

/// USB 글꼴을 끼우거나(`Some`) 내장으로 돌아간다(`None`). 글꼴 줄 높이는 16 이어야 한다([`parse_x8f`] 가 확인).
pub fn install(f: Option<&'static Font>) {
    USB_FONT.set(f.filter(|f| f.height == SMALL.height));
}

impl Font {
    fn src(&self) -> &Font {
        if self.swap
            && let Some(f) = USB_FONT.get()
        {
            return f;
        }
        self
    }

    /// 글자 수
    pub fn count(&self) -> usize {
        self.src().tab.len() / REC
    }

    fn rec(&self, i: usize) -> (u32, Glyph) {
        let r = &self.tab[i * REC..i * REC + REC];
        let cp = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
        (
            cp,
            Glyph {
                off: u32::from_le_bytes([r[4], r[5], r[6], r[7]]),
                adv: r[8],
                bpr: r[9],
            },
        )
    }

    /// 코드 포인트 `cp` 의 글자(9.0.23 `font_glyph`: 이진 탐색). 없으면 `None`.
    pub fn glyph(&self, cp: u32) -> Option<Glyph> {
        let f = self.src();
        let (mut lo, mut hi) = (0isize, (f.tab.len() / REC) as isize - 1);
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let (c, g) = f.rec(mid as usize);
            if c == cp {
                return Some(g);
            }
            if c < cp {
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        None
    }

    /// 글자 없으면 '?' 로 (9.0.23 `draw_glyph`)
    pub fn glyph_or_q(&self, cp: u32) -> Option<Glyph> {
        self.glyph(cp).or_else(|| self.glyph(u32::from(b'?')))
    }

    /// 글자 `g` 의 `r` 줄 `c` 칸 진하기 0~15 (9.0.23 `glyph_a`: 1비트 글꼴은 0 또는 15)
    pub fn alpha(&self, g: Glyph, r: u32, c: u32) -> u8 {
        let f = self.src();
        if f.aa {
            let at = g.off as usize + r as usize * usize::from(g.bpr) + (c >> 1) as usize;
            let v = f.bits.get(at).copied().unwrap_or(0);
            if c & 1 != 0 { v & 15 } else { v >> 4 }
        } else {
            let at = g.off as usize + r as usize * usize::from(g.bpr) + (c >> 3) as usize;
            if f.bits.get(at).is_some_and(|b| b & (0x80 >> (c & 7)) != 0) {
                15
            } else {
                0
            }
        }
    }

    /// 글자 `g` 의 `r` 줄 `c` 칸이 켜져 있는가 (부드러운 글꼴은 반 넘게 진하면)
    pub fn pixel(&self, g: Glyph, r: u32, c: u32) -> bool {
        self.alpha(g, r, c) >= 8
    }

    /// 배율 2 에서 대신 그리는 두 배 글꼴 (9.0.23 `UiFont.hd` — 파일 글꼴의 아홉째)
    pub fn hd(&self) -> Option<Font> {
        let f = self.src();
        f.hd.map(|(tab, bits, height, ascent)| Font {
            tab,
            bits,
            height,
            ascent,
            aa: f.aa,
            hd: None,
            swap: false,
        })
    }

    /// 문자열(UTF-8)의 가로 폭(점)
    pub fn text_width(&self, s: &str) -> u32 {
        s.chars()
            .map(|ch| self.glyph_or_q(ch as u32).map_or(0, |g| u32::from(g.adv)))
            .sum()
    }
}

/// 설정 `Font=` (9.0.23 `fx_pref`·`fx_seen`): 고른 글꼴 파일 이름(`fonts\` 안), `-` = 내장. 줄이 없으면 내장이고 저장할 때도 안 씀
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontPref {
    name: [u8; 63],
    len: u8,
    seen: bool,
}

impl FontPref {
    /// 설정에 `Font=` 줄이 없음
    pub const NONE: FontPref = FontPref {
        name: [0; 63],
        len: 0,
        seen: false,
    };

    /// `Font=` 값 (9.0.23: `-` = 내장, 그 밖은 파일 이름 — 63 바이트까지, 경로 글자 `\` `/` 는 받지 않음 → 내장)
    pub fn parse(v: &str) -> Self {
        let v = v.trim();
        let mut p = FontPref {
            seen: true,
            ..Self::NONE
        };
        if v != "-" && !v.contains(['\\', '/']) && v.len() <= p.name.len() {
            p.name[..v.len()].copy_from_slice(v.as_bytes());
            p.len = v.len() as u8;
        }
        p
    }

    /// 고른 파일 이름 (내장이면 `None`)
    pub fn file(&self) -> Option<&str> {
        (self.len > 0)
            .then(|| core::str::from_utf8(&self.name[..usize::from(self.len)]).unwrap_or(""))
    }

    /// 설정 파일에 쓸 값 (9.0.23 `ini_put(b, "Font", fx_pref[0] ? fx_pref : "-")` — 줄이 있었을 때만)
    pub fn ini_value(&self) -> Option<&str> {
        self.seen.then(|| self.file().unwrap_or("-"))
    }
}

/// 글꼴 파일 최대 크기 (9.0.23 `FX_MAX` = 4 MiB + 128 KiB)
pub const X8F_MAX: usize = (4 << 20) + (128 << 10);

/// x8f 를 못 읽은 까닭 (9.0.23 `fx_err`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X8fError {
    /// 머리 틀림 (`X8F1`·글꼴 수 3·4·7·8·9) — `fx_err = 2`
    Header,
    /// 글꼴 표 틀림 (줄 높이·글자 수·위치) — `fx_err = 3`
    Table,
}

fn u32le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// 9.0.23 `fx_install` 의 파일 검사: `X8F1` + 글꼴 수(3·4·7·8·9) + 글꼴마다 28 바이트(줄 높이·기준선·글자 수·aa·글자표 위치·비트맵 위치·비트맵 길이).
/// 줄 높이는 차례대로 16·21·21·16·16·21·21·16·32 이어야 한다. 돌려주는 [`Font`] = 첫째(작은 글꼴, 줄 높이 16) + 아홉째(두 배, 있으면).
pub fn parse_x8f(buf: &'static [u8]) -> Result<Font, X8fError> {
    const WANT_H: [u32; 9] = [16, 21, 21, 16, 16, 21, 21, 16, 32];
    let n = buf.len();
    if n < 8 + 28 * 3 || &buf[..4] != b"X8F1" {
        return Err(X8fError::Header);
    }
    let nfont = u32le(&buf[4..]);
    if !matches!(nfont, 3 | 4 | 7 | 8 | 9) || n < 8 + 28 * nfont as usize {
        return Err(X8fError::Header);
    }
    /// (글자표, 비트맵, 줄 높이, 기준선, 부드러운 글꼴)
    type Sub = (&'static [u8], &'static [u8], u32, u32, bool);
    let mut f: [Option<Sub>; 9] = [None; 9];
    for (i, slot) in f.iter_mut().enumerate().take(nfont as usize) {
        let m = &buf[8 + 28 * i..8 + 28 * i + 28];
        let (h, asc, cnt, aa, to, bo, bl) = (
            u32le(m),
            u32le(&m[4..]),
            u32le(&m[8..]) as usize,
            u32le(&m[12..]),
            u32le(&m[16..]) as usize,
            u32le(&m[20..]) as usize,
            u32le(&m[24..]) as usize,
        );
        if h != WANT_H[i]
            || cnt == 0
            || to & 3 != 0
            || to > n
            || cnt > (n - to) / 12
            || bo > n
            || bl > n - bo
        {
            return Err(X8fError::Table);
        }
        *slot = Some((&buf[to..to + cnt * 12], &buf[bo..], h, asc, aa != 0));
    }
    let Some((tab, bits, height, ascent, aa)) = f[0] else {
        return Err(X8fError::Table);
    };
    let hd = f[8].map(|(t, b, h, a, _)| (t, b, h, a));
    Ok(Font {
        tab,
        bits,
        height,
        ascent,
        aa,
        hd,
        swap: false,
    })
}


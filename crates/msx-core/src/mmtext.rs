// made in Kim.T.W. 수정일 : 2026-11-27
//! X86 Multimedia 글자 그리기 (영상 포트 30h TEXT, 9.0.23 `mmtext.c`·`mmtext.h`).
//! 글자 부호(UTF-8·CP949·UTF-16LE/BE)로 받은 문자열을 Galmuri 점글꼴로 1비트 비트맵으로 그려 돌려준다.
//! 글꼴 데이터는 이 크레이트가 갖지 않고 부르는 쪽이 [`TextFont`] 로 준다(9.0.23 `font_t9`·`mmtext_font_big`). CP949 표는 여기에 있다.

/// 입력 최대 바이트
pub const MAXLEN: usize = 200;
/// 비트맵 최대 폭(픽셀)
pub const MAXW: i32 = 512;
pub const MAXH: i32 = 16;
/// 결과 앞머리: 쓴 바이트 수, 그린 글자 수, 폭(2), 높이
pub const HDR: usize = 5;
/// 결과 상자 크기
pub const OUTMAX: usize = HDR + (MAXW as usize / 8) * MAXH as usize;

/// 글자 하나의 모양 위치 (9.0.23 `FontGlyph`)
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    /// 칸 너비(점)
    pub adv: u8,
    /// 한 줄 바이트 수
    pub bpr: u8,
    /// `bits` 안 시작 위치
    pub off: u32,
}

/// 점글꼴 (9.0.23 `UiFont`)
pub trait TextFont {
    /// 줄 높이
    fn height(&self) -> i32;
    /// `true` 면 4비트 알파(부드러운 글꼴), `false` 면 1비트 점글꼴
    fn aa(&self) -> bool;
    /// 부호 `cp` 의 글자 (없으면 `None`)
    fn glyph(&self, cp: u32) -> Option<Glyph>;
    /// 모양 자료
    fn bits(&self) -> &[u8];
}

impl core::fmt::Debug for dyn TextFont + '_ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("dyn TextFont")
    }
}

static CP949: &[u8; 126 * 190 * 2] = include_bytes!("cp949.bin");

const BAD: u32 = 0xFFFF_FFFF;

fn cp949_at(i: usize) -> u16 {
    u16::from_le_bytes([CP949[i * 2], CP949[i * 2 + 1]])
}

/// 한 글자 읽기. 돌려줌 = (쓴 바이트 수, 부호). `s` 가 비면 0. 부호 `BAD` = 깨진·그릴 수 없는 글자 → ?
fn next_char(code: i32, s: &[u8]) -> (usize, u32) {
    let n = s.len();
    if n == 0 {
        return (0, 0);
    }
    let b = s[0];
    match code {
        0 => {
            // UTF-8
            if b < 0x80 {
                return (1, u32::from(b));
            }
            let len = if (0xC2..=0xDF).contains(&b) {
                2
            } else if (0xE0..=0xEF).contains(&b) {
                3
            } else if (0xF0..=0xF4).contains(&b) {
                4
            } else {
                0
            };
            if len == 0 || len > n {
                return (1, BAD);
            }
            let mut v = u32::from(b & (0xFFu8 >> (len + 1)));
            for &c in &s[1..len] {
                if c & 0xC0 != 0x80 {
                    return (1, BAD);
                }
                v = (v << 6) | u32::from(c & 0x3F);
            }
            if (len == 3 && v < 0x800) || (len == 4 && v < 0x10000) || v > 0x10_FFFF || (0xD800..=0xDFFF).contains(&v) {
                return (len, BAD);
            }
            (len, if v > 0xFFFF { BAD } else { v }) // BMP 밖은 글꼴에 없음 → ?
        }
        1 => {
            // CP949
            if b < 0x80 {
                return (1, u32::from(b));
            }
            if b == 0x80 || b == 0xFF || n < 2 {
                return (1, BAD);
            }
            let t = s[1];
            if t < 0x41 || t == 0xFF {
                return (1, BAD);
            }
            let u = cp949_at((usize::from(b) - 0x81) * 190 + (usize::from(t) - 0x41));
            (2, if u != 0 { u32::from(u) } else { BAD })
        }
        _ => {
            // UTF-16 (2: LE, 3: BE)
            if n < 2 {
                return (1, BAD);
            }
            let rd = |a: u8, b: u8| if code == 2 { u32::from(a) | u32::from(b) << 8 } else { u32::from(b) | u32::from(a) << 8 };
            let u = rd(s[0], s[1]);
            if (0xD800..=0xDBFF).contains(&u) {
                if n >= 4 {
                    let w = rd(s[2], s[3]);
                    if (0xDC00..=0xDFFF).contains(&w) {
                        return (4, BAD);
                    }
                }
                return (2, BAD);
            }
            if (0xDC00..=0xDFFF).contains(&u) {
                return (2, BAD);
            }
            (2, u)
        }
    }
}

fn px_on(f: &dyn TextFont, g: &Glyph, r: usize, c: usize) -> bool {
    let bits = f.bits();
    let bpr = usize::from(g.bpr);
    let base = g.off as usize;
    let a = if f.aa() {
        let v = bits.get(base + r * bpr + (c >> 1)).copied().unwrap_or(0);
        if c & 1 != 0 { v & 15 } else { v >> 4 }
    } else if bits.get(base + r * bpr + (c >> 3)).copied().unwrap_or(0) & (0x80 >> (c & 7)) != 0 {
        15
    } else {
        0
    };
    a >= 8
}

/// 글자 그리기: 부호 `code`(0 UTF-8, 1 CP949, 2 UTF-16LE, 3 UTF-16BE), 높이 `height`(8~16), 최대 폭 `maxw`(0 이면 512).
/// `small` = 기본 글꼴(Galmuri9), `big` = 높이 11 이상에 쓰는 글꼴(Galmuri11, 없으면 기본). 결과는 `out`(앞머리 5 + 줄마다 ceil(폭/8) 바이트 × 높이).
/// 돌려줌 = 결과 바이트 수 (0 = 오류: 높이 8~16 밖, 부호 0~3 밖, 길이 200 초과, 상자가 작음)
pub fn draw(code: i32, height: i32, maxw: i32, input: &[u8], out: &mut [u8], small: &dyn TextFont, big: Option<&dyn TextFont>) -> usize {
    let n = input.len();
    if !(0..=3).contains(&code) || !(8..=MAXH).contains(&height) || n > MAXLEN {
        return 0;
    }
    let mut f = small;
    if height >= 11
        && let Some(b) = big
    {
        f = b;
    }
    if f.height() > MAXH {
        f = small;
    }
    let maxw = if maxw <= 0 || maxw > MAXW { MAXW } else { maxw };
    let h = f.height() as usize;
    let bpr = MAXW as usize / 8;
    if out.len() < HDR + bpr * h {
        return 0;
    }
    let bm = &mut out[HDR..];
    bm[..bpr * h].fill(0);
    let q = f.glyph(u32::from(b'?'));
    let (mut x, mut used, mut drawn, mut i) = (0i32, 0usize, 0usize, 0usize);
    while i < n {
        let (k, cp) = next_char(code, &input[i..]);
        if k == 0 {
            break;
        }
        if cp == 0xFEFF || (cp < 0x20 && cp != BAD) {
            // 글자 순서 표시·제어 글자는 건너뜀
            i += k;
            used = i;
            continue;
        }
        let g = if cp == BAD { None } else { f.glyph(cp) };
        let g = g.or(q); // 없는 글자·깨진 바이트 = ?
        let adv = g.map_or(6, |g| i32::from(g.adv));
        if x + adv > maxw {
            break; // 폭 제한: 글자 단위로 자름
        }
        if let Some(g) = g {
            let cap = i32::from(g.bpr) * if f.aa() { 2 } else { 8 };
            let w = if adv < cap { adv } else { cap };
            for r in 0..h {
                for c in 0..w as usize {
                    if px_on(f, &g, r, c) {
                        let xx = x as usize + c;
                        bm[r * bpr + (xx >> 3)] |= 0x80u8 >> (xx & 7);
                    }
                }
            }
        }
        x += adv;
        i += k;
        used = i;
        drawn += 1;
    }
    let rowb = (x as usize).div_ceil(8); // 줄마다 ceil(폭/8) 바이트로 좁혀 앞으로 모음
    for r in 0..h {
        bm.copy_within(r * bpr..r * bpr + rowb, r * rowb);
    }
    out[0] = used as u8;
    out[1] = drawn as u8;
    out[2] = x as u8;
    out[3] = (x >> 8) as u8;
    out[4] = h as u8;
    HDR + rowb * h
}


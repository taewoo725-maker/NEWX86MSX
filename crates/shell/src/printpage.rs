// made in Kim.T.W. 수정일 : 2026-12-29
//! 도트 프린터(엡손 FX-80 호환, MSX 프린터) 인쇄 바이트를 점 종이로 푼다 (9.0.23 `fe_prnview.inc` 의 `pv_run` 을 옮기고
//! 기울임(ESC 4/5)·리본 색(ESC r)을 더함), 그 종이를 PNG 로 만든다.
//!
//! 쪽 = 1080 x 792 점 (가로 120 dpi, 세로 72 dpi), 점 하나 4 비트 (0 = 종이, 1.. = [`INK`] 번호 + 1).
//! 쪽이 많으면 가장 나중 [`PAGES`] 쪽만 그린다.

use crate::prnfont::FONT;

pub const W: usize = 1080;
/// 글자는 8 inch(80 자)에서 줄 바꿈
const TW: i32 = 960;
/// 쪽 길이의 가장 큰 값 (12 inch) · 보통 길이 (11 inch)
pub const H: usize = 864;
const H11: usize = 792;
pub const PAGES: usize = 5;
const ROW: usize = W / 2;
/// 종이 그림 자리 크기 (바이트)
pub const PAPER_BYTES: usize = ROW * H * PAGES;

/// 리본 색 (ESC r n: 0 검정, 1 자홍, 2 청록, 3 보라, 4 노랑, 5 빨강, 6 초록)
pub const INK: [[u8; 3]; 7] = [
    [26, 26, 32],
    [176, 40, 132],
    [20, 128, 180],
    [112, 56, 160],
    [204, 140, 20],
    [196, 40, 52],
    [30, 130, 70],
];

#[derive(Clone, Copy, Default)]
pub struct Opts<'a> {
    /// 한글 자모를 한 글자로 모아 찍는다
    pub korean: bool,
    /// 기종 BIOS 의 8x8 글꼴표 (0x80 이상 글자·그래픽 기호·한글 자모)
    pub cg: Option<&'a [u8; 2048]>,
    /// 12 inch 용지
    pub long: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Info {
    /// 인쇄 전체의 쪽 수
    pub total: usize,
    /// 그림에 담은 첫 쪽과 쪽 수
    pub base: usize,
    pub n: usize,
    /// 담은 쪽마다 길이 (점)
    pub len: [u16; PAGES],
    /// 담은 종이 전체 높이 · 인쇄 머리가 있는 줄
    pub height: usize,
    pub head: usize,
}

/// 종이의 점 (0 = 종이)
pub fn dot(paper: &[u8], x: usize, y: usize) -> u8 {
    let b = paper[y * ROW + x / 2];
    if x & 1 == 0 { b >> 4 } else { b & 15 }
}

struct Run<'p, 'o> {
    paper: Option<&'p mut [u8]>,
    o: Opts<'o>,
    base: usize,
    page: usize,
    x: i32,
    y: i32,
    ls: i32,
    lsp: i32,
    cw: i32,
    wide: bool,
    pl: i32,
    skip: i32,
    bold: bool,
    uline: bool,
    italic: bool,
    sup: u8,
    ink: u8,
    /// 지금 쪽에 점이 있는가
    any: bool,
    /// 지금 쪽이 종이 그림에서 시작하는 줄
    yb: usize,
    info: Info,
}

impl Run<'_, '_> {
    fn dot(&mut self, x: i32, y: i32) {
        if x < 0 || x >= W as i32 || y < 0 {
            return;
        }
        self.any = true;
        if self.page < self.base {
            return;
        }
        let y = y as usize + self.yb;
        let Some(p) = self.paper.as_deref_mut() else { return };
        if y >= H * PAGES {
            return;
        }
        let b = &mut p[y * ROW + x as usize / 2];
        let v = self.ink + 1;
        *b = if x & 1 == 0 { *b & 0x0F | v << 4 } else { *b & 0xF0 | v };
    }

    fn close_page(&mut self) {
        if self.page >= self.base && self.page - self.base < PAGES {
            self.info.len[self.page - self.base] = self.pl as u16;
            self.yb += self.pl as usize;
        }
    }

    fn new_page(&mut self) {
        self.close_page();
        self.page += 1;
        self.y = 0;
        self.any = false;
    }

    fn advance(&mut self, n: i32) {
        self.y += n;
        if self.y >= self.pl || (self.skip > 0 && self.y + self.skip >= self.pl) {
            self.new_page();
        }
    }

    fn wd(&self) -> i32 {
        if self.wide { self.cw * 2 } else { self.cw }
    }

    /// 줄이 넘치면 다음 줄로
    fn wrap(&mut self, need: i32, tall: &mut bool) {
        if self.x + need > TW {
            self.x = 0;
            self.advance(self.ls + if *tall { 10 } else { 0 });
            *tall = false;
        }
    }

    /// 6x11 글꼴 한 자
    fn ascii(&mut self, c: u8) {
        let wd = self.wd();
        let gw = (wd / 6).max(1) + i32::from(self.bold);
        let gy = self.y + match self.sup {
            1 => -2,
            2 => 3,
            _ => 0,
        };
        if c != 0x20 {
            let g = &FONT[usize::from(c - 0x20)];
            for r in 0..11 {
                let lean = if self.italic { (10 - r) / 3 } else { 0 };
                for k in 0..6 {
                    if g[r as usize] & (0x20 >> k) != 0 {
                        for q in 0..gw {
                            self.dot(self.x + k * wd / 6 + q + lean, gy + r);
                        }
                    }
                }
            }
        }
        if self.uline {
            for q in 0..wd {
                self.dot(self.x + q, self.y + 11);
            }
        }
        self.x += wd;
    }

    /// BIOS 8x8 글꼴을 (x0, y0, w, h) 칸에 맞춰 (줄이면 겹치는 줄·열을 합쳐 가는 획이 빠지지 않게)
    fn cg_box(&mut self, code: u8, x0: i32, y0: i32, w: i32, h: i32, bold: bool) {
        let Some(cg) = self.o.cg else { return };
        if w < 1 || h < 1 {
            return;
        }
        let g = &cg[usize::from(code) * 8..][..8];
        for dy in 0..h {
            let r0 = dy * 8 / h;
            let r1 = ((dy + 1) * 8 / h).max(r0 + 1).min(8);
            let rows = g[r0 as usize..r1 as usize].iter().fold(0u8, |a, b| a | b);
            for dx in 0..w {
                let c0 = dx * 8 / w;
                let c1 = ((dx + 1) * 8 / w).max(c0 + 1).min(8);
                if (c0..c1).any(|c| rows & (0x80 >> c) != 0) {
                    self.dot(x0 + dx, y0 + dy);
                    if bold {
                        self.dot(x0 + dx + 1, y0 + dy);
                    }
                }
            }
        }
    }

    /// 한글 한 글자 (두 칸 폭, 22 점 높이)
    fn syllable(&mut self, ini: u8, v: [u8; 2], f: [u8; 2]) {
        let hw = self.wd();
        let (x, y) = (self.x, self.y);
        let fin = f[0] != 0;
        if !(0xA1..=0xA5).contains(&v[0]) {
            // ㅏ ㅓ ㅣ …: 초성 왼쪽 위, 모음 오른쪽 길게, 받침 아래
            if ini != 0 {
                self.cg_box(ini, x, y, hw, 11, true);
            }
            self.cg_box(v[0], x + hw - 3, y, hw, if f[1] != 0 { 11 } else { 22 }, true);
            if fin {
                self.cg_box(f[0], x, y + 11, hw, 11, true);
            }
            if f[1] != 0 {
                self.cg_box(f[1], x + hw, y + 11, hw, 11, true);
            }
        } else {
            // ㅗ ㅜ ㅡ …: 초성 위, 모음 가로, 받침 아래 (겹모음이면 뒤 모음이 오른쪽에 길게)
            let (top, mh) = if fin { (7, 6) } else { (10, 10) };
            let by = y + top + mh;
            if ini != 0 {
                self.cg_box(ini, x + hw / 2, y, hw, top, true);
            }
            if v[1] != 0 {
                self.cg_box(v[0], x, y + top, hw, mh, true);
                self.cg_box(v[1], x + hw, y, hw, top + mh + 2, true);
            } else {
                self.cg_box(v[0], x, y + top, 2 * hw, mh, true);
            }
            if fin {
                self.cg_box(f[0], x, by + 1, hw, 22 - top - mh - 1, true);
            }
            if f[1] != 0 {
                self.cg_box(f[1], x + hw, by + 1, hw, 22 - top - mh - 1, true);
            }
        }
        self.x += 2 * hw;
    }

    /// 그림 한 열: 8 비트, 위가 MSB
    fn column(&mut self, x: i32, b: u8) {
        for k in 0..8 {
            if b & (0x80 >> k) != 0 {
                self.dot(x, self.y + k);
            }
        }
    }
}

fn is_cons(c: u8) -> bool {
    (0x86..=0x98).contains(&c)
}

fn is_vowel(c: u8) -> bool {
    (0x99..=0xA6).contains(&c)
}

fn vowel_pair(a: u8, b: u8) -> bool {
    matches!((a, b), (0xA1, 0x99 | 0x9A | 0xA6) | (0xA3, 0x9D | 0x9E | 0xA6) | (0xA5, 0xA6))
}

/// 받침이 될 수 있는 자음 (ㄸ ㅃ ㅉ 은 못 됨)
fn final_ok(c: u8) -> bool {
    is_cons(c) && !matches!(c, 0x8A | 0x8E | 0x93)
}

fn final_pair(a: u8, b: u8) -> bool {
    matches!((a, b), (0x86, 0x8F) | (0x88, 0x92 | 0x98) | (0x8B, 0x86 | 0x8C | 0x8D | 0x8F | 0x96..=0x98) | (0x8D, 0x8F))
}

fn run<'p, 'o>(d: &[u8], o: Opts<'o>, paper: Option<&'p mut [u8]>, base: usize) -> Run<'p, 'o> {
    let mut r = Run {
        paper,
        o,
        base,
        page: 0,
        x: 0,
        y: 0,
        ls: 12,
        lsp: 12,
        cw: 12,
        wide: false,
        pl: if o.long { H } else { H11 } as i32,
        skip: 0,
        bold: false,
        uline: false,
        italic: false,
        sup: 0,
        ink: 0,
        any: false,
        yb: 0,
        info: Info::default(),
    };
    let hmode = o.korean && o.cg.is_some();
    let mut vt = [0i32; 16];
    let mut ht = [0i32; 32];
    let (mut nvt, mut nht) = (0, 0);
    // 지금 줄에 키 큰 글자(한글)가 있는가
    let mut tall = false;
    let mut i = 0;
    let n = d.len();
    let next = |i: &mut usize| {
        let v = d.get(*i).copied();
        *i += 1;
        v
    };
    let digits = |s: &[u8]| s.iter().try_fold(0usize, |v, &c| c.is_ascii_digit().then(|| v * 10 + usize::from(c - b'0')));
    while i < n {
        let c = d[i];
        i += 1;
        if c == 0x1B {
            let Some(e) = next(&mut i) else { break };
            if matches!(e, b'K' | b'L' | b'Y' | b'Z' | b'*') {
                let m = if e == b'*' { next(&mut i).unwrap_or(0) } else { 0 };
                let (Some(lo), Some(hi)) = (next(&mut i), next(&mut i)) else { break };
                let cols = usize::from(lo) | usize::from(hi) << 8;
                let (dpi, bpc) = match e {
                    b'K' => (60, 1),
                    b'L' | b'Y' => (120, 1),
                    b'Z' => (240, 1),
                    _ => match m {
                        0..8 => ([60, 120, 120, 240, 80, 72, 90, 144][usize::from(m)], 1),
                        32 => (60, 3),
                        33 => (120, 3),
                        38 => (90, 3),
                        39 => (180, 3),
                        _ => (360, 3),
                    },
                };
                for col in 0..cols {
                    if i + bpc > n {
                        break;
                    }
                    let px = r.x + (col * 120 / dpi) as i32;
                    if bpc == 1 {
                        r.column(px, d[i]);
                    } else {
                        for k in 0..24 {
                            if d[i + k / 8] & (0x80 >> (k & 7)) != 0 {
                                r.dot(px, r.y + (k * 2 / 5) as i32);
                            }
                        }
                    }
                    i += bpc;
                }
                r.x += (cols * 120 / dpi) as i32;
                continue;
            }
            // NEC·MSX 프린터: ESC S nnnn = 8 점 그림 (60 dpi), ESC T nn = 줄 간격 nn/144 inch
            if e == b'S' || e == b'T' {
                let len = if e == b'S' { 4 } else { 2 };
                if let Some(v) = d.get(i..i + len).and_then(digits) {
                    i += len;
                    if e == b'T' {
                        r.ls = (v as i32 / 2).max(1);
                        continue;
                    }
                    let mut col = 0;
                    while col < v && i < n {
                        r.column(r.x + col as i32 * 2, d[i]);
                        r.column(r.x + col as i32 * 2 + 1, d[i]);
                        col += 1;
                        i += 1;
                    }
                    r.x += v as i32 * 2;
                    continue;
                }
            }
            // MSX 컬러 프린터의 ESC V (3 + 4 + 3 자리): 읽어 넘김
            if e == b'V'
                && let Some(s) = d.get(i..i + 7)
                && s.iter().all(u8::is_ascii_digit)
            {
                let v = digits(&s[..3]).unwrap_or(0);
                i = (i + 7 + v * 8).min(n);
                continue;
            }
            match e {
                b'@' => {
                    (r.ls, r.lsp, r.cw, r.pl, r.skip) = (12, 12, 12, if r.o.long { H } else { H11 } as i32, 0);
                    (r.wide, r.bold, r.uline, r.italic, r.sup, r.ink) = (false, false, false, false, 0, 0);
                    (nvt, nht) = (0, 0);
                }
                b'A' => r.lsp = i32::from(next(&mut i).unwrap_or(12)).max(1),
                b'2' => r.ls = r.lsp,
                b'0' => r.ls = 9,
                b'1' => r.ls = 7,
                b'3' => r.ls = (i32::from(next(&mut i).unwrap_or(36)) / 3).max(1),
                b'J' => {
                    let v = i32::from(next(&mut i).unwrap_or(0)) / 3;
                    r.advance(v);
                }
                b'M' => r.cw = 10,
                b'P' => r.cw = 12,
                b'W' => r.wide = next(&mut i).unwrap_or(0) & 1 != 0,
                b'E' | b'G' => r.bold = true,
                b'F' | b'H' => r.bold = false,
                b'4' => r.italic = true,
                b'5' => r.italic = false,
                b'-' => r.uline = next(&mut i).unwrap_or(0) & 1 != 0,
                b'S' => r.sup = if next(&mut i).unwrap_or(0) & 1 != 0 { 2 } else { 1 },
                b'T' => r.sup = 0,
                b'r' => {
                    let v = next(&mut i).unwrap_or(0);
                    let v = if v.is_ascii_digit() { v - b'0' } else { v };
                    r.ink = if usize::from(v) < INK.len() { v } else { 0 };
                }
                b'C' => {
                    let v = i32::from(next(&mut i).unwrap_or(0));
                    let len = if v == 0 { i32::from(next(&mut i).unwrap_or(11)) * 72 } else { v * r.ls };
                    r.pl = len.max(r.ls).min(H as i32);
                    r.skip = 0;
                }
                b'N' => {
                    r.skip = i32::from(next(&mut i).unwrap_or(0)) * r.ls;
                    if r.skip >= r.pl {
                        r.skip = 0;
                    }
                }
                b'O' => r.skip = 0,
                b'B' | b'D' => {
                    let mut k = 0;
                    while let Some(v) = next(&mut i) {
                        if v == 0 {
                            break;
                        }
                        if e == b'B' && k < vt.len() {
                            vt[k] = i32::from(v) * r.ls;
                            k += 1;
                        } else if e == b'D' && k < ht.len() {
                            ht[k] = i32::from(v);
                            k += 1;
                        }
                    }
                    if e == b'B' { nvt = k } else { nht = k }
                }
                // 인자가 하나 붙는 명령은 읽고 버림
                b'Q' | b'R' | b'a' | b'c' | b'i' | b'l' | b'n' | b'o' | b'p' | b's' | b'x' | b'y' | b'!' | b'/' | b'=' | b'%' | b'+' | b'&' => i += 1,
                _ => {}
            }
            continue;
        }
        if hmode && (is_vowel(c) || (is_cons(c) && d.get(i).is_some_and(|&v| is_vowel(v)))) {
            let at = |p: usize| d.get(p).copied().unwrap_or(0);
            let mut p = i - 1;
            let (mut ini, mut v, mut f) = (0, [0u8; 2], [0u8; 2]);
            if is_cons(at(p)) {
                ini = at(p);
                p += 1;
            }
            v[0] = at(p);
            p += 1;
            if is_vowel(at(p)) && vowel_pair(v[0], at(p)) {
                v[1] = at(p);
                p += 1;
            }
            if final_ok(at(p)) && !is_vowel(at(p + 1)) {
                f[0] = at(p);
                p += 1;
                if final_ok(at(p)) && final_pair(f[0], at(p)) && !is_vowel(at(p + 1)) {
                    f[1] = at(p);
                    p += 1;
                }
            }
            r.wrap(2 * r.wd(), &mut tall);
            r.syllable(ini, v, f);
            tall = true;
            i = p;
            continue;
        }
        match c {
            0x0D => r.x = 0,
            0x0A => {
                r.advance(r.ls + if tall { 10 } else { 0 });
                tall = false;
            }
            0x0B => match vt[..nvt].iter().find(|&&t| t > r.y) {
                Some(&t) => r.advance(t - r.y),
                None if nvt > 0 => r.new_page(),
                None => r.advance(r.ls),
            },
            0x0C => {
                r.new_page();
                r.x = 0;
                tall = false;
            }
            0x08 => r.x = (r.x - r.wd()).max(0),
            0x09 => {
                let wd = r.wd();
                if nht == 0 {
                    r.x = (r.x / (wd * 8) + 1) * wd * 8;
                } else if let Some(&t) = ht[..nht].iter().find(|&&t| t * wd > r.x) {
                    r.x = t * wd;
                }
            }
            // 0x01 xx: 그래픽 기호 (xx = 0x40 + 기호 번호)
            0x01 => {
                if let Some(x) = next(&mut i)
                    && (0x40..0x60).contains(&x)
                {
                    let wd = r.wd();
                    r.wrap(wd, &mut tall);
                    r.cg_box(x - 0x40, r.x, r.y + 1, wd, 9, r.bold);
                    r.x += wd;
                }
            }
            0x0E => r.wide = true,
            0x14 => r.wide = false,
            0x0F => r.cw = 7,
            0x12 => r.cw = 12,
            0x20..=0x7E => {
                r.wrap(r.wd(), &mut tall);
                r.ascii(c);
            }
            0x80.. => {
                let wd = r.wd();
                r.wrap(wd, &mut tall);
                r.cg_box(c, r.x, r.y + 1, wd, 9, r.bold);
                r.x += wd;
            }
            _ => {}
        }
    }
    r
}

/// 인쇄 바이트가 몇 쪽인가 (점을 찍은 내용이 없으면 0, 끝의 빈 쪽은 뺌)
pub fn pages(d: &[u8]) -> usize {
    let r = run(d, Opts::default(), None, usize::MAX);
    r.page + usize::from(r.any)
}

/// 인쇄 바이트를 `paper`([`PAPER_BYTES`] 바이트)에 그린다
pub fn render(d: &[u8], o: Opts<'_>, paper: &mut [u8]) -> Info {
    // 먼저 쪽 수를 센다 (끝의 빈 쪽은 뺌)
    let count = run(d, o, None, usize::MAX);
    let total = (count.page + usize::from(count.any)).max(1);
    let base = total.saturating_sub(PAGES);
    paper.fill(0);
    let mut r = run(d, o, Some(paper), base);
    let head = r.yb + r.y.max(0) as usize;
    if r.page < total {
        r.close_page();
    }
    let mut info = r.info;
    info.total = total;
    info.base = base;
    info.n = total - base;
    info.height = info.len[..info.n].iter().map(|&v| usize::from(v)).sum::<usize>().clamp(1, H * PAGES);
    info.head = head.min(info.height);
    info
}

/// PNG 한 쪽의 가장 큰 크기 (세로는 120 dpi 로 늘려 5/3 배)
pub const PNG_MAX: usize = ((W + 2 * EDGE) / 2 + 1) * (H * 5 / 3) + 4096;
/// 연속 용지의 구멍 띠 너비 (점, 0.75 inch)
pub const EDGE: usize = 90;

struct Out<'a> {
    b: &'a mut [u8],
    n: usize,
    crc: u32,
}

impl Out<'_> {
    fn put(&mut self, v: &[u8]) {
        self.b[self.n..self.n + v.len()].copy_from_slice(v);
        self.n += v.len();
        for &x in v {
            self.crc ^= u32::from(x);
            for _ in 0..8 {
                self.crc = self.crc >> 1 ^ (0xEDB8_8320 & (self.crc & 1).wrapping_neg());
            }
        }
    }
    fn chunk(&mut self, len: usize, name: &[u8; 4]) {
        self.put(&(len as u32).to_be_bytes());
        self.crc = !0;
        self.put(name);
    }
    fn end(&mut self) {
        let c = !self.crc;
        self.put(&c.to_be_bytes());
    }
}

/// 종이의 `top` 줄부터 `rows` 줄(한 쪽)을 4 비트 색표 PNG 로 (압축 없는 deflate). `out` 은 [`PNG_MAX`] 이상. 돌려주는 것 = 길이
pub fn png(paper: &[u8], top: usize, rows: usize, holes: bool, mono: bool, out: &mut [u8]) -> usize {
    let edge = if holes { EDGE } else { 0 };
    let wide = W + 2 * edge;
    let tall = rows * 5 / 3;
    let line = wide / 2 + 1;
    let raw = line * tall;
    let blocks = raw.div_ceil(0xFFFF).max(1);
    let mut o = Out { b: out, n: 0, crc: 0 };
    o.put(b"\x89PNG\r\n\x1a\n");
    o.chunk(13, b"IHDR");
    o.put(&(wide as u32).to_be_bytes());
    o.put(&(tall as u32).to_be_bytes());
    o.put(&[4, 3, 0, 0, 0]);
    o.end();
    // 색표: 0 종이, 1.. 리본 색, 그 뒤 구멍 띠·구멍·접는 선
    o.chunk((INK.len() + 4) * 3, b"PLTE");
    o.put(&[255, 255, 255]);
    for c in &INK {
        o.put(if mono { &INK[0] } else { c });
    }
    o.put(&[0xee, 0xeb, 0xe0, 0x20, 0x24, 0x3c, 0xc0, 0xbc, 0xac]);
    o.end();
    o.chunk(2 + raw + blocks * 5 + 4, b"IDAT");
    o.put(&[0x78, 0x01]);
    let (mut a, mut b) = (1u32, 0u32);
    let mut left = raw;
    let mut in_block = 0;
    let mut emit = |o: &mut Out<'_>, v: &[u8]| {
        let mut v = v;
        for &x in v {
            a = (a + u32::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        while !v.is_empty() {
            if in_block == 0 {
                let len = left.min(0xFFFF);
                o.put(&[u8::from(len == left)]);
                o.put(&(len as u16).to_le_bytes());
                o.put(&(!(len as u16)).to_le_bytes());
                in_block = len;
                left -= len;
            }
            let k = v.len().min(in_block);
            o.put(&v[..k]);
            in_block -= k;
            v = &v[k..];
        }
    };
    for r in 0..tall {
        let y = top + r * 3 / 5;
        emit(&mut o, &[0]);
        if holes {
            let mut strip = [0u8; EDGE / 2];
            for right in [false, true] {
                for (i, b) in strip.iter_mut().enumerate() {
                    let px = |x: usize| -> u8 {
                        // 접는 점선은 종이 쪽 가장자리
                        if x == if right { 0 } else { EDGE - 1 } && y % 8 < 4 {
                            return 10;
                        }
                        let (dx, dy) = (x.abs_diff(EDGE / 2), (y % 36).abs_diff(18));
                        if dx * dx + dy * dy * 3 <= 81 { 9 } else { 8 }
                    };
                    *b = px(2 * i) << 4 | px(2 * i + 1);
                }
                emit(&mut o, &strip);
                if !right {
                    emit(&mut o, &paper[y * ROW..][..ROW]);
                }
            }
        } else {
            emit(&mut o, &paper[y * ROW..][..ROW]);
        }
    }
    o.put(&(b << 16 | a).to_be_bytes());
    o.end();
    o.chunk(0, b"IEND");
    o.end();
    o.n
}


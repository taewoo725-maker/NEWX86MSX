// made in Kim.T.W. 수정일 : 2026-12-06
//! 게임 데이터베이스: 원래 있던 `Databases\msxromdb.xml` 안에 롬(`<dump>`)마다 되는 기종과 쓰는 음원을 적는다.
//! 꼴은 `<dump>` 끝의 `<x86msx>OXXO FS</x86msx>` — 기종 4자는 turboR·MSX2+·MSX2·MSX1 차례로 `O`(됨)·`X`(안 됨)·`?`(모름),
//! 음원은 `F`(FM)·`A`(MSX-AUDIO)·`M`(MoonSound)·`S`(SCC), 없으면 `-`. 원래 항목(제목·회사·종류)은 건드리지 않는다.
//! DB 에 없는 롬은 `<software x86msx="added">` 로 덧붙인다 (`<type>` 이 없으므로 카트리지 종류 판정은 그대로).

use msx_core::profile::Profile;
use msx_core::romdb::Hex;

pub const PATH: &str = "Databases/msxromdb.xml";
/// 읽고 고치는 칸의 크기
pub const MAX: usize = 4 << 20;

pub const TIERS: [&str; 4] = ["turboR", "MSX2+", "MSX2", "MSX1"];
pub const SOUNDS: [(u8, u8, &str); 4] = [
    (1, b'F', "FM"),
    (2, b'A', "MSX-AUDIO"),
    (4, b'M', "MoonSound"),
    (8, b'S', "SCC"),
];

/// 지금 날짜·시각 `연월일시분` (예 202612061432), 0 = 모름. 새 항목을 만들 때 적는다
static NOW: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// PC 시계 `[연, 월, 일, 시, 분, 초]` 를 기억한다 (껍데기가 부름)
pub fn set_now(tm: [i32; 6]) {
    // 연 네 자리 · 월·일·시·분 두 자리씩
    let ymdhm = (tm[0].clamp(0, 9999) as u64) * 100_000_000
        + tm[1..5]
            .iter()
            .fold(0u64, |a, &x| a * 100 + x.clamp(0, 99) as u64);
    NOW.store(ymdhm, core::sync::atomic::Ordering::Relaxed);
}

/// `연월일시분` 을 "2026-12-06 14:32" 로. 쓴 길이 (`k` = 0 이면 0)
pub fn date_text(k: u64, out: &mut [u8; 16]) -> usize {
    if k == 0 {
        return 0;
    }
    let (y, mo, d, h, mi) = (
        k / 100_000_000,
        k / 1_000_000 % 100,
        k / 10_000 % 100,
        k / 100 % 100,
        k % 100,
    );
    let mut w = Out(out, 0);
    let _ =
        core::fmt::Write::write_fmt(&mut w, format_args!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"));
    w.1
}

const DATE_OPEN: &[u8] = b"<x86msxdate>";

/// 롬(`at` = 해시 자리)을 DB 에 더한 날짜·시각 (`연월일시분`, 없으면 0)
pub fn date_at(xml: &[u8], at: usize) -> u64 {
    let Some(end) = dump_end(xml, at) else {
        return 0;
    };
    let Some(a) = pos(&xml[at..end], DATE_OPEN) else {
        return 0;
    };
    let body = &xml[at + a + DATE_OPEN.len()..end];
    let mut v = 0u64;
    let mut n = 0;
    for &c in body.iter().take_while(|&&c| c != b'<') {
        if c.is_ascii_digit() && n < 12 {
            v = v * 10 + u64::from(c - b'0');
            n += 1;
        }
    }
    if n == 12 { v } else { 0 }
}

const OPEN: &[u8] = b"<x86msx>";
const CLOSE: &[u8] = b"</x86msx>";
const ADDED: &[u8] = b"<software x86msx=\"added\">";
const HASH: &[u8] = b"<hash algo=\"sha1\">";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub machines: [u8; 4],
    /// [`SOUNDS`] 의 비트
    pub sound: u8,
}

impl Entry {
    pub const NONE: Self = Self {
        machines: [b'?'; 4],
        sound: 0,
    };
}

/// 지금 기종의 자리 ([`TIERS`] 의 번호)
pub fn tier(prof: &Profile<'_>) -> usize {
    if prof.s1990 {
        0
    } else if prof.vdp.contains("9958") {
        1
    } else if prof.vdp.contains("9938") {
        2
    } else {
        3
    }
}

fn pos(h: &[u8], n: &[u8]) -> Option<usize> {
    let first = *n.first()?;
    let mut i = 0;
    while i + n.len() <= h.len() {
        let k = h[i..=h.len() - n.len()].iter().position(|&b| b == first)?;
        i += k;
        if &h[i..i + n.len()] == n {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn rpos(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).rposition(|w| w == n)
}

/// 해시 글자가 시작하는 자리
fn hash_at(xml: &[u8], hex: &Hex) -> Option<usize> {
    let mut i = 0;
    loop {
        let k = pos(&xml[i..], hex)?;
        i += k;
        if i > 0 && xml[i - 1] == b'>' {
            return Some(i);
        }
        i += 1;
    }
}

/// `at` 을 담은 `<dump>` 의 `</dump>` 자리
fn dump_end(xml: &[u8], at: usize) -> Option<usize> {
    pos(&xml[at..], b"</dump>").map(|k| at + k)
}

/// `<dump>` 안의 `<x86msx>…</x86msx>` 의 `[시작, 끝)`
fn tag_span(xml: &[u8], at: usize, end: usize) -> Option<(usize, usize)> {
    let a = at + pos(&xml[at..end], OPEN)?;
    let b = a + pos(&xml[a..end], CLOSE)? + CLOSE.len();
    Some((a, b))
}

fn parse(body: &[u8]) -> Option<Entry> {
    let machines: [u8; 4] = body.get(..4)?.try_into().ok()?;
    let rest = &body[4..];
    let sound = SOUNDS
        .iter()
        .filter(|x| rest.contains(&x.1))
        .fold(0, |a, x| a | x.0);
    Some(Entry { machines, sound })
}

fn entry_at(xml: &[u8], at: usize) -> Option<Entry> {
    let end = dump_end(xml, at)?;
    let (a, b) = tag_span(xml, at, end)?;
    parse(&xml[a + OPEN.len()..b - CLOSE.len()])
}

pub fn find(xml: &[u8], hex: &Hex) -> Option<Entry> {
    entry_at(xml, hash_at(xml, hex)?)
}

/// 지금 기종에서는 안 되고 다른 기종에서는 될 때, 되는 기종의 비트 (비트 n = [`TIERS`] n). 알릴 것이 없으면 `None`
pub fn only_on(e: Entry, tier: usize) -> Option<u8> {
    let ok = (0..4)
        .filter(|&k| e.machines[k] == b'O')
        .fold(0u8, |a, k| a | 1 << k);
    (e.machines[tier.min(3)] == b'X' && ok != 0).then_some(ok)
}

struct Out<'a>(&'a mut [u8], usize);

impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len().min(self.0.len() - self.1);
        self.0[self.1..self.1 + n].copy_from_slice(&s.as_bytes()[..n]);
        self.1 += n;
        Ok(())
    }
}

/// 기종 비트를 "MSX1, MSX2" 꼴(낮은 기종부터)로. 쓴 길이
pub fn tier_names(mask: u8, out: &mut [u8]) -> usize {
    use core::fmt::Write;
    let mut w = Out(out, 0);
    for k in (0..4).rev().filter(|&k| mask & 1 << k != 0) {
        let sep = if w.1 > 0 { ", " } else { "" };
        let _ = write!(w, "{sep}{}", TIERS[k]);
    }
    w.1
}

/// 음원 비트를 "FM, SCC" 꼴로. 쓴 길이
pub fn sound_names(mask: u8, out: &mut [u8]) -> usize {
    use core::fmt::Write;
    let mut w = Out(out, 0);
    for x in SOUNDS.iter().filter(|x| mask & x.0 != 0) {
        let sep = if w.1 > 0 { ", " } else { "" };
        let _ = write!(w, "{sep}{}", x.2);
    }
    w.1
}

fn tag_text(e: Entry, out: &mut [u8; 32]) -> usize {
    let mut n = 0;
    let mut put = |s: &[u8]| {
        out[n..n + s.len()].copy_from_slice(s);
        n += s.len();
    };
    put(OPEN);
    put(&e.machines);
    put(b" ");
    for x in SOUNDS.iter().filter(|x| e.sound & x.0 != 0) {
        put(&[x.1]);
    }
    if e.sound == 0 {
        put(b"-");
    }
    put(CLOSE);
    n
}

/// `buf[a..b]` 를 `new` 로 바꾼다. 넘치면 `false` (아무것도 안 바꿈)
fn splice(buf: &mut [u8], len: &mut usize, a: usize, b: usize, new: &[u8]) -> bool {
    let n = *len - (b - a) + new.len();
    if n > buf.len() {
        return false;
    }
    buf.copy_within(b..*len, a + new.len());
    buf[a..a + new.len()].copy_from_slice(new);
    *len = n;
    true
}

/// 롬 하나의 정보를 적는다(`Some`) / 지운다(`None`). DB 에 없는 롬에 적으면 `name` 으로 덧붙이고, 덧붙인 항목을 지우면 항목째 없앤다.
/// 고칠 수 없으면(자리 부족·모르는 꼴) `false`
pub fn set(buf: &mut [u8], len: &mut usize, hex: &Hex, e: Option<Entry>, name: &str) -> bool {
    let xml = &buf[..*len];
    let mut tag = [0u8; 32];
    let tn = e.map_or(0, |e| tag_text(e, &mut tag));
    if let Some(at) = hash_at(xml, hex) {
        let Some(end) = dump_end(xml, at) else {
            return false;
        };
        let span = tag_span(xml, at, end);
        if e.is_none()
            && let Some(a) = rpos(&xml[..at], b"<software")
            && xml[a..].starts_with(ADDED)
            && let Some(k) = pos(&xml[at..], b"</software>")
        {
            let mut b = at + k + b"</software>".len();
            b += usize::from(xml.get(b) == Some(&b'\n'));
            return splice(buf, len, a, b, b"");
        }
        let (a, b) = span.unwrap_or((end, end));
        return splice(buf, len, a, b, &tag[..tn]);
    }
    let Some(e) = e else { return true };
    let Some(close) = rpos(xml, b"</softwaredb>") else {
        return false;
    };
    let mut block = [0u8; 1024];
    let mut w = Out(&mut block, 0);
    {
        use core::fmt::Write;
        let _ = w.write_str("<software x86msx=\"added\">\n\t<title>");
        for c in name.chars().take(160) {
            let mut one = [0u8; 4];
            let _ = w.write_str(match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                c if c < ' ' => " ",
                c => c.encode_utf8(&mut one),
            });
        }
        let _ = w.write_str("</title>\n\t<system>MSX</system>\n\t<dump><rom><hash algo=\"sha1\">");
        let _ = w.write_str(core::str::from_utf8(hex).unwrap_or(""));
        let _ = w.write_str("</hash></rom>");
        let n = tag_text(e, &mut tag);
        let _ = w.write_str(core::str::from_utf8(&tag[..n]).unwrap_or(""));
        let mut d = [0u8; 16];
        let dn = date_text(NOW.load(core::sync::atomic::Ordering::Relaxed), &mut d);
        if dn > 0 {
            let _ = w.write_str("<x86msxdate>");
            let _ = w.write_str(core::str::from_utf8(&d[..dn]).unwrap_or(""));
            let _ = w.write_str("</x86msxdate>");
        }
        let _ = w.write_str("</dump>\n</software>\n");
    }
    let n = w.1;
    splice(buf, len, close, close, &block[..n])
}

/// 지금 조건(기종 `tier`, 켜져 있는 음원 `sound`)으로 잘 됨을 등록한다. 다른 기종 칸은 둔다
pub fn register(
    buf: &mut [u8],
    len: &mut usize,
    hex: &Hex,
    tier: usize,
    sound: u8,
    name: &str,
) -> bool {
    let mut e = find(&buf[..*len], hex).unwrap_or(Entry::NONE);
    e.machines[tier.min(3)] = b'O';
    e.sound |= sound;
    set(buf, len, hex, Some(e), name)
}

const KIND_OPEN: &[u8] = b"<x86msxkind>";
const KIND_CLOSE: &[u8] = b"</x86msxkind>";
/// 구분 표시의 글: 번호 1 = 유틸, 2 = DSK, 3 = 하드 (0 = 롬은 표시 없음)
const KIND_NAMES: [&[u8]; 3] = [b"util", b"dsk", b"hdd"];

/// 롬(`at` = 해시 자리)의 구분. 항목은 `msxromdb.xml` 에 그대로 두므로 카트리지 종류 판정은 바뀌지 않는다
pub fn kind_at(xml: &[u8], at: usize) -> usize {
    let Some(end) = dump_end(xml, at) else {
        return 0;
    };
    let Some(a) = pos(&xml[at..end], KIND_OPEN) else {
        return 0;
    };
    let body = &xml[at + a + KIND_OPEN.len()..end];
    KIND_NAMES
        .iter()
        .position(|n| body.starts_with(n))
        .map_or(0, |i| i + 1)
}

/// 롬의 구분을 바꾼다 (0 롬 · 1 유틸 · 2 DSK · 3 하드). 롬이 없거나 자리가 모자라면 `false`
pub fn set_kind(buf: &mut [u8], len: &mut usize, hex: &Hex, kind: usize) -> bool {
    let xml = &buf[..*len];
    let Some(at) = hash_at(xml, hex) else {
        return false;
    };
    let Some(end) = dump_end(xml, at) else {
        return false;
    };
    let (a, b) = match pos(&xml[at..end], KIND_OPEN) {
        Some(a) => match pos(&xml[at + a..end], KIND_CLOSE) {
            Some(b) => (at + a, at + a + b + KIND_CLOSE.len()),
            None => return false,
        },
        None => (end, end),
    };
    let mut tag = [0u8; 40];
    let mut n = 0;
    if let Some(name) = kind.checked_sub(1).and_then(|i| KIND_NAMES.get(i)) {
        for part in [KIND_OPEN, name, KIND_CLOSE] {
            tag[n..n + part.len()].copy_from_slice(part);
            n += part.len();
        }
    }
    splice(buf, len, a, b, &tag[..n])
}

/// 탐색기에서 연 게임이 DB 에 없으면 덧붙인다 (기종·음원은 모름). 디스크는 게임 중 저장으로 내용이 바뀌므로
/// 같은 이름의 DSK 항목이 있으면 더하지 않는다. 덧붙였으면 `true`
pub fn add_new(buf: &mut [u8], len: &mut usize, hex: &Hex, name: &str, dsk: bool) -> bool {
    if hash_at(&buf[..*len], hex).is_some() {
        return false;
    }
    if dsk {
        let mut from = 0;
        while let Some((at, next)) = next(&buf[..*len], from) {
            let xml = &buf[..*len];
            if kind_at(xml, at) == 2 {
                let mut t = [0u8; 640];
                let k = unescape(title_at(xml, at), &mut t);
                if t[..k]
                    .iter()
                    .copied()
                    .eq(name.chars().take(160).collect_bytes())
                {
                    return false;
                }
            }
            from = next;
        }
    }
    set(buf, len, hex, Some(Entry::NONE), name) && (!dsk || set_kind(buf, len, hex, 2))
}

/// 글자들을 UTF-8 바이트로 (할당 없이)
trait CollectBytes: Iterator<Item = char> + Sized {
    fn collect_bytes(self) -> impl Iterator<Item = u8> {
        self.flat_map(|c| {
            let mut b = [0u8; 4];
            let n = c.encode_utf8(&mut b).len();
            b.into_iter().take(n)
        })
    }
}
impl<I: Iterator<Item = char>> CollectBytes for I {}

/// `from` 뒤의 다음 덤프: `(첫 해시 자리, 다음 찾을 자리)`. 목록을 만들 때 쓴다 (테이프는 덤프 하나에 해시가 둘)
pub fn next(xml: &[u8], from: usize) -> Option<(usize, usize)> {
    let at = from + pos(xml.get(from..)?, HASH)? + HASH.len();
    (at + 40 <= xml.len()).then(|| (at, dump_end(xml, at).unwrap_or(at + 40)))
}

/// 목록의 롬 하나. 글은 XML 그대로(`&amp;` 등은 [`unescape`])
pub struct Row<'a> {
    pub hex: Hex,
    pub title: &'a [u8],
    pub company: &'a [u8],
    pub year: &'a [u8],
    pub ty: &'a [u8],
    /// x86msx 가 덧붙인 항목
    pub added: bool,
    pub entry: Option<Entry>,
    /// DB 에 더한 날짜·시각 (`연월일시분`, 모르면 0)
    pub date: u64,
}

/// 그 롬을 담은 `<software>` 의 시작 자리
fn software_at(xml: &[u8], at: usize) -> usize {
    let mut end = at;
    loop {
        match rpos(&xml[..end], b"<software") {
            Some(a) if matches!(xml.get(a + 9), Some(b'>' | b' ')) => return a,
            Some(a) => end = a,
            None => return 0,
        }
    }
}

/// `<name …>글</name>` 의 글 (없으면 빈 조각)
fn field<'a>(s: &'a [u8], open: &[u8]) -> &'a [u8] {
    let Some(a) = pos(s, open) else { return &[] };
    let rest = &s[a + open.len()..];
    let Some(gt) = rest.iter().position(|&b| b == b'>') else {
        return &[];
    };
    let rest = &rest[gt + 1..];
    &rest[..rest.iter().position(|&b| b == b'<').unwrap_or(rest.len())]
}

/// 제목만 (찾기용)
pub fn title_at(xml: &[u8], at: usize) -> &[u8] {
    field(&xml[software_at(xml, at)..at], b"<title")
}

pub fn row(xml: &[u8], at: usize) -> Row<'_> {
    let a = software_at(xml, at);
    let head = &xml[a..at];
    let dump = rpos(head, b"<dump>").map_or(head, |d| &head[d..]);
    Row {
        hex: xml
            .get(at..at + 40)
            .and_then(|s| s.try_into().ok())
            .unwrap_or([b'0'; 40]),
        title: field(head, b"<title"),
        company: field(head, b"<company"),
        year: field(head, b"<year"),
        ty: field(dump, b"<type"),
        added: head.starts_with(ADDED),
        entry: entry_at(xml, at),
        date: date_at(xml, at),
    }
}

/// `&amp;` 같은 표기를 글자로. 쓴 길이 (글자 중간에서 자르지 않음)
pub fn unescape(s: &[u8], out: &mut [u8]) -> usize {
    const E: [(&[u8], u8); 5] = [
        (b"&amp;", b'&'),
        (b"&lt;", b'<'),
        (b"&gt;", b'>'),
        (b"&quot;", b'"'),
        (b"&apos;", b'\''),
    ];
    let (mut i, mut n) = (0, 0);
    while i < s.len() && n < out.len() {
        match E.iter().find(|e| s[i..].starts_with(e.0)) {
            Some(e) => {
                out[n] = e.1;
                i += e.0.len();
            }
            None => {
                // 원래 DB 의 제목에는 탭이 섞여 있기도 함
                out[n] = if s[i] < b' ' { b' ' } else { s[i] };
                i += 1;
            }
        }
        n += 1;
    }
    match core::str::from_utf8(&out[..n]) {
        Ok(_) => n,
        Err(e) => e.valid_up_to(),
    }
}


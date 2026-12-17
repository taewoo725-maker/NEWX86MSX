// made in Kim.T.W. 수정일 : 2026-12-13
//! MIDI 파일의 "종류" — 곡이 어떤 음원을 보고 만들어졌나 (GS·SC-88·XG·GM·GM2·MT-32 …) 를 파일 앞부분으로 알아낸다 (마스터님 2026-12-13).
//!
//! - [`classify`] — SMF 앞부분([`HEAD`] 바이트까지)의 sysex·조절값을 보고 판정. 표식이 없으면 파일 이름의 낱말로 짐작(`XG?`),
//!   그것도 없으면 10 번 채널 드럼과 음색 바꿈이 있으면 `GM?`, 아니면 `-`. SMF 가 아니면 `?`.
//! - [`Memo`] — 경로(볼륨·폴더·이름 지문)와 크기별로 알아낸 것을 기억 (폴더를 다시 열어도 다시 읽지 않음).
//! - [`plan`] — 보이는 줄 중 기억에 있는 것은 바로 채우고, 읽어야 할 다음 하나를 고른다 (읽기는 부르는 쪽이 IO 코어에 걸어 둔다).
//! - [`draw_tag`] — 목록 줄의 작은 색 이름표.
//!
//! 판정은 순수 함수라 호스트에서 시험한다. 16 KiB 를 한 번 훑는 데 수 µs 남짓.

use crate::browse_ui::{BADTXT, CARD, FAINT, Scale};
use crate::overlay::Canvas;
use crate::status;
use crate::uifont::{self, Face};

/// 판정에 읽는 앞부분 크기 — 형식 1 의 설정 트랙(GS 리셋·XG 켜기 등)이 들어가기에 넉넉하다
pub const HEAD: usize = 16 << 10;

/// 음원 갈래
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fam {
    Gm,
    Gm2,
    Gs,
    /// GS 이면서 SC-88 의 표식 (System Mode Set · 음색 지도 CC#32=2)
    Sc88,
    /// GS 이면서 SC-88Pro 의 표식 (EFX 주소 40 03 xx · CC#32=3)
    Sc88Pro,
    /// GS 이면서 SC-8850 의 표식 (CC#32=4)
    Sc8850,
    Xg,
    /// Roland LA (MT-32·CM-64, 기기 번호 16)
    Mt32,
}

const FAMS: [Fam; 8] = [Fam::Gm, Fam::Gm2, Fam::Gs, Fam::Sc88, Fam::Sc88Pro, Fam::Sc8850, Fam::Xg, Fam::Mt32];

/// 판정 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MidiType {
    /// SMF 가 아님 (`?`)
    Bad,
    /// 표식도 짐작도 없음 (`-`)
    Plain,
    /// 파일 안의 표식으로 앎
    Sure(Fam),
    /// 이름·쓰임새로 짐작 (`XG?`)
    Guess(Fam),
}

impl MidiType {
    /// 목록에 보일 글
    pub fn label(self) -> &'static str {
        const SURE: [&str; 8] = ["GM", "GM2", "GS", "SC-88", "88Pro", "SC-8850", "XG", "MT-32"];
        const GUESS: [&str; 8] = ["GM?", "GM2?", "GS?", "SC-88?", "88Pro?", "SC-8850?", "XG?", "MT-32?"];
        match self {
            Self::Bad => "?",
            Self::Plain => "-",
            Self::Sure(f) => SURE[f as usize],
            Self::Guess(f) => GUESS[f as usize],
        }
    }

    /// [`label`](Self::label) 의 거꾸로 (목록 칸이 글로 들고 있어서). 모르는 글이면 `None`
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Bad, Self::Plain]
            .into_iter()
            .chain(FAMS.iter().map(|&f| Self::Sure(f)))
            .chain(FAMS.iter().map(|&f| Self::Guess(f)))
            .find(|t| t.label() == s)
    }

    /// 한 바이트로 (기억표)
    fn code(self) -> u8 {
        match self {
            Self::Bad => 1,
            Self::Plain => 2,
            Self::Sure(f) => 0x10 | f as u8,
            Self::Guess(f) => 0x20 | f as u8,
        }
    }

    fn of_code(c: u8) -> Option<Self> {
        let f = FAMS.get(usize::from(c & 0x0f)).copied();
        match c {
            1 => Some(Self::Bad),
            2 => Some(Self::Plain),
            0x10..=0x1f => f.map(Self::Sure),
            0x20..=0x2f => f.map(Self::Guess),
            _ => None,
        }
    }

    /// 이름표 색 `(바탕, 글)` — 회사별로: Roland GS 주황, Yamaha XG 보라, GM 초록, GM2 청록, LA 호박. 짐작은 테두리만
    pub fn colors(self) -> ([u8; 3], [u8; 3]) {
        let fam = match self {
            Self::Bad => return (CARD, BADTXT),
            Self::Plain => return (CARD, FAINT),
            Self::Sure(f) | Self::Guess(f) => f,
        };
        match fam {
            Fam::Gs | Fam::Sc88 | Fam::Sc88Pro | Fam::Sc8850 => ([0x5c, 0x26, 0x1e], [0xff, 0x9a, 0x7a]),
            Fam::Xg => ([0x33, 0x27, 0x74], [0xb4, 0xa6, 0xff]),
            Fam::Gm => ([0x17, 0x4a, 0x38], [0x6e, 0xe7, 0xa8]),
            Fam::Gm2 => ([0x13, 0x44, 0x54], [0x6c, 0xd8, 0xf0]),
            Fam::Mt32 => ([0x52, 0x3e, 0x10], [0xff, 0xd0, 0x7a]),
        }
    }
}

/// 파일 안에서 본 것
#[derive(Default, Debug)]
struct Seen {
    gs: u32,
    xg: u32,
    mt: u32,
    gm: bool,
    gm2: bool,
    /// GS·XG 중 먼저 나온 것 (수가 같을 때)
    first_xg: Option<bool>,
    /// SC 단계: 2 = SC-88, 3 = 88Pro, 4 = SC-8850
    sc: u8,
    /// 음색 지도 CC#32 (1~4) 의 가장 큰 값
    map: u8,
    drums: bool,
    prog: bool,
}

impl Seen {
    fn sysex(&mut self, b: &[u8]) {
        match b {
            // Roland GS (모델 42): DT1/RQ1 — 주소 00 00 7F = System Mode Set (SC-88 부터), 40 03 xx = EFX (SC-88Pro 부터)
            [0x41, _, 0x42, 0x11 | 0x12, a @ ..] => {
                self.gs += 1;
                self.first_xg.get_or_insert(false);
                match a {
                    [0x00, 0x00, 0x7f, ..] => self.sc = self.sc.max(2),
                    [0x40, 0x03, ..] => self.sc = self.sc.max(3),
                    _ => {}
                }
            }
            // Roland LA (모델 16): MT-32·CM-64
            [0x41, _, 0x16, 0x11 | 0x12, ..] => self.mt += 1,
            // Yamaha XG (모델 4C): 매개변수 바꿈(1n)·덩이(0n)
            [0x43, dev, 0x4c, ..] if dev & 0xe0 == 0 => {
                self.xg += 1;
                self.first_xg.get_or_insert(true);
            }
            // 범용 비실시간: GM 켜기 09 01 · GM2 켜기 09 03
            [0x7e, _, 0x09, 0x01, ..] => self.gm = true,
            [0x7e, _, 0x09, 0x03, ..] => self.gm2 = true,
            _ => {}
        }
    }

    fn chan(&mut self, st: u8, d: &[u8]) {
        match (st & 0xf0, d) {
            (0x90, [_, v, ..]) if st & 0x0f == 9 && *v > 0 => self.drums = true,
            (0xc0, _) => self.prog = true,
            (0xb0, [32, v, ..]) if (1..=4).contains(v) => self.map = self.map.max(*v),
            _ => {}
        }
    }

    /// 표식으로 아는 갈래
    fn fam(&self) -> Option<Fam> {
        if self.gs > 0 || self.xg > 0 {
            let xg = match self.xg.cmp(&self.gs) {
                core::cmp::Ordering::Greater => true,
                core::cmp::Ordering::Less => false,
                core::cmp::Ordering::Equal => self.first_xg == Some(true),
            };
            if xg {
                return Some(Fam::Xg);
            }
            return Some(match self.sc.max(self.map) {
                4 => Fam::Sc8850,
                3 => Fam::Sc88Pro,
                2 => Fam::Sc88,
                _ => Fam::Gs,
            });
        }
        if self.mt > 0 {
            Some(Fam::Mt32)
        } else if self.gm2 {
            Some(Fam::Gm2)
        } else if self.gm {
            Some(Fam::Gm)
        } else {
            None
        }
    }
}

/// 가변 길이 수 (최대 4 바이트) → (값, 바이트 수)
fn varlen(b: &[u8]) -> Option<(usize, usize)> {
    let mut v = 0usize;
    for (i, &x) in b.iter().take(4).enumerate() {
        v = (v << 7) | usize::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// 트랙 하나 (잘려 있어도 되는 데까지)
fn track(t: &[u8], s: &mut Seen) {
    let (mut i, mut run) = (0usize, 0u8);
    while i < t.len() {
        let Some((_, n)) = varlen(&t[i..]) else { return };
        i += n;
        let Some(&b) = t.get(i) else { return };
        let st = if b & 0x80 != 0 {
            i += 1;
            b
        } else if run != 0 {
            run
        } else {
            return;
        };
        match st {
            0xf0 | 0xf7 => {
                run = 0;
                let Some((len, n)) = varlen(t.get(i..).unwrap_or(&[])) else { return };
                i += n;
                let body = &t[i.min(t.len())..(i + len).min(t.len())];
                match (st, body) {
                    (0xf0, _) => s.sysex(body),
                    (_, [0xf0, rest @ ..]) => s.sysex(rest),
                    _ => {}
                }
                i += len;
            }
            0xff => {
                run = 0;
                let Some(&ty) = t.get(i) else { return };
                let Some((len, n)) = varlen(t.get(i + 1..).unwrap_or(&[])) else { return };
                if ty == 0x2f {
                    return;
                }
                i += 1 + n + len;
            }
            0x80..=0xef => {
                run = st;
                let n = if matches!(st & 0xf0, 0xc0 | 0xd0) { 1 } else { 2 };
                let Some(d) = t.get(i..i + n) else { return };
                s.chan(st, d);
                i += n;
            }
            _ => return,
        }
    }
}

/// SMF(또는 RIFF RMID 안의 SMF) 앞부분을 훑는다. SMF 가 아니면 `None`
fn scan(d: &[u8]) -> Option<Seen> {
    let d = if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"RMID") {
        let at = d.windows(4).take(256).position(|w| w == b"MThd")?;
        &d[at..]
    } else {
        d
    };
    if !d.starts_with(b"MThd") || d.len() < 14 {
        return None;
    }
    let hl = u32::from_be_bytes(d[4..8].try_into().ok()?) as usize;
    let fmt = u16::from_be_bytes([d[8], d[9]]);
    let ntrk = usize::from(u16::from_be_bytes([d[10], d[11]]));
    if hl < 6 || fmt > 2 {
        return None;
    }
    let mut s = Seen::default();
    let (mut p, mut k) = (8 + hl, 0);
    while k < ntrk && p + 8 <= d.len() {
        let len = u32::from_be_bytes(d[p + 4..p + 8].try_into().ok()?) as usize;
        let body = &d[p + 8..(p + 8).saturating_add(len).min(d.len())];
        if &d[p..p + 4] == b"MTrk" {
            track(body, &mut s);
            k += 1;
        }
        p = (p + 8).saturating_add(len);
    }
    Some(s)
}

/// 이름의 낱말로 짐작 (확장자 빼고, 대소문자 무시). 낱말 앞뒤가 다른 글자(영문자끼리·숫자끼리)와 붙어 있으면 아님
pub fn name_hint(name: &str) -> Option<Fam> {
    const HINTS: [(&str, Fam); 22] = [
        ("SC-8850", Fam::Sc8850),
        ("SC8850", Fam::Sc8850),
        ("8850", Fam::Sc8850),
        ("SC-88PRO", Fam::Sc88Pro),
        ("SC88PRO", Fam::Sc88Pro),
        ("88PRO", Fam::Sc88Pro),
        ("SC-88", Fam::Sc88),
        ("SC88", Fam::Sc88),
        ("SC-55", Fam::Gs),
        ("SC55", Fam::Gs),
        ("GS", Fam::Gs),
        ("XG", Fam::Xg),
        ("MU", Fam::Xg),
        ("GM2", Fam::Gm2),
        ("GM", Fam::Gm),
        ("MT-32", Fam::Mt32),
        ("MT32", Fam::Mt32),
        ("CM-64", Fam::Mt32),
        ("CM64", Fam::Mt32),
        ("CM-32L", Fam::Mt32),
        ("CM32L", Fam::Mt32),
        ("LA", Fam::Mt32),
    ];
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s).as_bytes();
    let class = |c: u8| -> u8 {
        if c.is_ascii_alphabetic() {
            1
        } else if c.is_ascii_digit() {
            2
        } else {
            0
        }
    };
    for (h, fam) in HINTS {
        let h = h.as_bytes();
        let (hf, hl) = (class(h[0]), class(h[h.len() - 1]));
        let hit = (0..=stem.len().saturating_sub(h.len())).filter(|_| stem.len() >= h.len()).any(|i| {
            if !stem[i..i + h.len()].eq_ignore_ascii_case(h) {
                return false;
            }
            let before = i.checked_sub(1).map_or(0, |j| class(stem[j]));
            let after = stem.get(i + h.len()).map_or(0, |&c| class(c));
            // "MU" 는 뒤에 숫자가 와야 (MU80·MU2000 — "MUSIC" 은 아님)
            let mu_ok = h != b"MU" || after == 2;
            before != hf && after != hl && mu_ok
        });
        if hit {
            return Some(fam);
        }
    }
    None
}

/// 파일 이름과 앞부분([`HEAD`] 바이트까지면 충분)으로 판정
pub fn classify(name: &str, head: &[u8]) -> MidiType {
    let Some(s) = scan(&head[..head.len().min(HEAD)]) else {
        return MidiType::Bad;
    };
    if let Some(f) = s.fam() {
        return MidiType::Sure(f);
    }
    if let Some(f) = name_hint(name) {
        return MidiType::Guess(f);
    }
    if s.drums && s.prog { MidiType::Guess(Fam::Gm) } else { MidiType::Plain }
}

/// 경로·크기별로 알아낸 종류 (차면 오래된 것부터 덮음)
pub struct Memo {
    e: [(u64, u64, u8); Memo::N],
    next: usize,
}

impl Default for Memo {
    fn default() -> Self {
        Self::new()
    }
}

impl Memo {
    pub const N: usize = 256;

    pub const fn new() -> Self {
        Self { e: [(0, 0, 0); Self::N], next: 0 }
    }

    /// `key` = [`crate::typecache::key`] (볼륨·폴더·이름), 크기가 다르면 다른 파일
    pub fn find(&self, key: u64, size: u64) -> Option<MidiType> {
        self.e.iter().find(|e| e.2 != 0 && e.0 == key && e.1 == size).and_then(|e| MidiType::of_code(e.2))
    }

    pub fn add(&mut self, key: u64, size: u64, t: MidiType) {
        if let Some(e) = self.e.iter_mut().find(|e| e.2 != 0 && e.0 == key) {
            *e = (key, size, t.code());
            return;
        }
        self.e[self.next] = (key, size, t.code());
        self.next = (self.next + 1) % Self::N;
    }
}

/// 보이는 줄 `(항목, 열쇠, 크기)` 중 아직 모르는(`known` 이 `false`) 것: 기억에 있으면 `fill` 로 바로 채우고,
/// 처음으로 기억에 없는 항목을 돌려준다 (그것만 읽으면 됨 — 한 번에 하나라 큰 폴더도 목록은 빠르다). 다 알면 `None`
pub fn plan(
    rows: impl Iterator<Item = (usize, u64, u64)>,
    known: impl Fn(usize) -> bool,
    memo: &Memo,
    mut fill: impl FnMut(usize, MidiType),
) -> Option<usize> {
    let mut first = None;
    for (i, key, size) in rows {
        if known(i) {
            continue;
        }
        match memo.find(key, size) {
            Some(t) => fill(i, t),
            None => first = first.or(Some(i)),
        }
    }
    first
}

/// 이름표 폭 (가장 긴 글 `SC-8850?` 이 드는 고정 폭 — 종류를 몰라도 이름 끝은 늘 같은 자리)
pub(crate) fn tag_w(k: Scale) -> u32 {
    uifont::width(Face::Semi, "SC-8850?", k.p(11)) + k.p(14)
}

/// 이름표 하나: 오른쪽 끝 `right`, 줄 `(y, h)`. 짐작(`?`)은 테두리만, `-`·`?` 는 글만. 돌려줌 = 차지한 폭
pub(crate) fn draw_tag(c: &mut Canvas<'_>, k: Scale, right: u32, y: u32, h: u32, t: MidiType) -> u32 {
    let p = |v: u32| k.p(v);
    let s = t.label();
    let (bg, fg) = t.colors();
    let tw = uifont::width(Face::Semi, s, p(11));
    let (gw, gh) = (tw + p(14), p(18).min(h));
    let (gx, gy) = (right.saturating_sub(gw), y + h.saturating_sub(gh) / 2);
    match t {
        MidiType::Sure(_) => status::rrect(c, gx, gy, gw, gh, p(5), bg),
        MidiType::Guess(_) => crate::browse_ui::boxed(c, gx, gy, gw, gh, p(5), k.line(), fg, CARD),
        _ => {}
    }
    uifont::draw(c, Face::Semi, gx + p(7), gy, gh, s, p(11), fg, tw + p(2));
    gw
}


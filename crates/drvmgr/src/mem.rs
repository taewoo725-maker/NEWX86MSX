// made in Kim.T.W. 수정일 : 2026-12-19
//! PC 마다의 기억 `DRV\<블록>\PCMEM.INI` — "이 PC 의 이 칩에서 이 드라이버 파일이 IP 까지 됐다/안 됐다".
//!
//! 한 줄에 하나 (사람이 읽을 수 있게, 손으로 지워도 됨):
//! ```text
//! good <PC 지문 16자> <칩 vid:did> <파일> <sha256 64자>
//! fail <PC 지문 16자> <칩 vid:did> <파일> <sha256 64자> <까닭>
//! ```
//! 같은 (PC, 칩)의 `good` 은 하나만(새 것이 옛 것을 바꾼다). 된 파일은 그 `fail` 줄이 지워지고, 실패한 파일은 그 `good` 줄이 지워진다.
//! 줄이 [`MAX_LINES`] 를 넘으면 오래된(앞) 줄부터 버린다. 쓰기는 X86MSX 가 IO 코어의 파일 서비스로 기다리지 않고 한다.

use crate::ini::Name;
use crate::sha256;

/// 기억 파일 이름 (블록 폴더 안)
pub const FILE: &str = "PCMEM.INI";
/// 줄 수 한도
pub const MAX_LINES: usize = 64;
/// 파일 크기 한도
pub const MAX_BYTES: usize = 12 * 1024;
const HEAD: &str = "; X86MSX driver block memory (one line per PC) - good = reached an IP address, fail = did not\r\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Good,
    Fail,
}

/// 한 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rec<'a> {
    pub kind: Kind,
    pub pc: [u8; 8],
    pub chip: (u16, u16),
    pub file: &'a str,
    pub sha: [u8; 32],
    /// 실패 까닭 (한 낱말, `good` 은 빈 글)
    pub why: &'a str,
}

fn hex8(s: &str) -> Option<[u8; 8]> {
    let b = s.as_bytes();
    if b.len() != 16 {
        return None;
    }
    let mut o = [0u8; 8];
    for (i, v) in o.iter_mut().enumerate() {
        *v = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(o)
}

/// 한 줄을 읽는다 (설명·틀린 줄은 `None`)
pub fn parse_line(l: &str) -> Option<Rec<'_>> {
    let mut w = l.split_ascii_whitespace();
    let kind = match w.next()? {
        "good" => Kind::Good,
        "fail" => Kind::Fail,
        _ => return None,
    };
    let pc = hex8(w.next()?)?;
    let (v, d) = w.next()?.split_once(':')?;
    let chip = (u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?);
    let file = w.next()?;
    let sha = sha256::from_hex(w.next()?)?;
    let why = w.next().unwrap_or("");
    Some(Rec { kind, pc, chip, file, sha, why })
}

fn lines(text: &[u8]) -> impl Iterator<Item = Rec<'_>> {
    core::str::from_utf8(text).unwrap_or("").lines().filter_map(parse_line)
}

/// 이 PC·칩에서 IP 까지 됐던 파일 (마지막 `good`)
pub fn good_for(text: &[u8], pc: [u8; 8], chip: (u16, u16)) -> Option<(Name, [u8; 32])> {
    lines(text).filter(|r| r.kind == Kind::Good && r.pc == pc && r.chip == chip).last().and_then(|r| Some((Name::new(r.file)?, r.sha)))
}

/// 이 PC·칩에서 이 지문의 파일이 실패로 적혀 있나
pub fn failed(text: &[u8], pc: [u8; 8], chip: (u16, u16), sha: &[u8; 32]) -> bool {
    lines(text).any(|r| r.kind == Kind::Fail && r.pc == pc && r.chip == chip && &r.sha == sha)
}

struct Out<'a> {
    b: &'a mut [u8],
    n: usize,
    over: bool,
}

impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let e = self.n + s.len();
        if e > self.b.len() {
            self.over = true;
            return Err(core::fmt::Error);
        }
        self.b[self.n..e].copy_from_slice(s.as_bytes());
        self.n = e;
        Ok(())
    }
}

fn put(o: &mut Out<'_>, r: &Rec<'_>) -> core::fmt::Result {
    use core::fmt::Write;
    let k = if r.kind == Kind::Good { "good" } else { "fail" };
    write!(o, "{k} ")?;
    for b in r.pc {
        write!(o, "{b:02x}")?;
    }
    let h = sha256::to_hex(&r.sha);
    write!(o, " {:04x}:{:04x} {} {}", r.chip.0, r.chip.1, r.file, core::str::from_utf8(&h).unwrap_or(""))?;
    if r.kind == Kind::Fail {
        write!(o, " {}", if r.why.is_empty() { "-" } else { r.why })?;
    }
    o.write_str("\r\n")
}

/// 옛 글 `text` 에 `rec` 를 더한 새 글을 `out` 에 쓴다 (길이). 넘치면 `None`.
pub fn update(text: &[u8], rec: &Rec<'_>, out: &mut [u8]) -> Option<usize> {
    let same_pc = |r: &Rec<'_>| r.pc == rec.pc && r.chip == rec.chip;
    // 남길 줄: 같은 (PC, 칩)의 good(새 good 이면), 같은 파일 지문의 반대 줄, 같은 줄은 뺀다
    let keep = |r: &Rec<'_>| {
        if !same_pc(r) {
            return true;
        }
        match (rec.kind, r.kind) {
            (Kind::Good, Kind::Good) => false,
            (Kind::Good, Kind::Fail) => r.sha != rec.sha,
            (Kind::Fail, Kind::Good) => r.sha != rec.sha,
            (Kind::Fail, Kind::Fail) => r.sha != rec.sha,
        }
    };
    let total = lines(text).filter(|r| keep(r)).count();
    let skip = (total + 1).saturating_sub(MAX_LINES);
    let mut o = Out { b: out, n: 0, over: false };
    core::fmt::Write::write_str(&mut o, HEAD).ok()?;
    for r in lines(text).filter(|r| keep(r)).skip(skip) {
        put(&mut o, &r).ok()?;
    }
    put(&mut o, rec).ok()?;
    (!o.over).then_some(o.n)
}


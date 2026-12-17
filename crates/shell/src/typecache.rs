// made in Kim.T.W. 수정일 : 2026-12-09
//! 파일 고르기 창의 ROMtype 칸에서 알아낸 값을 적어 두었다가 다시 쓴다 (`Databases/ROMTYPE.TXT`).
//! 9.0.23 에는 없는 것: 롬을 볼 때마다 다시 읽는 것이 느려서 2026-12-04 마스터님 지시로 넣음.
//!
//! 파일 모양: 첫 줄 [`HEADER`], 그 뒤 한 줄에 `열쇠(16진 16자) TAB 크기 TAB 종류`. 열쇠는 볼륨·폴더·이름의 지문이고,
//! 크기가 달라지면 다른 파일로 본다. 자리가 차면 앞(오래된) 줄부터 버린다. 머리 줄이 다르면(판이 다르면) 통째로 버린다.

use core::fmt::Write;

pub const PATH: &str = "Databases/ROMTYPE.TXT";
/// 추정 방법이 바뀌면 숫자를 올린다 (옛 값을 버림)
pub const HEADER: &str = concat!("#ROMTYPE 2 ", env!("CARGO_PKG_VERSION"), "\n");
/// 적어 두는 글의 최대 크기 (한 번에 저장할 수 있는 64 KiB 안)
pub const CAP: usize = 60 << 10;

/// 볼륨·폴더·이름의 지문 (FNV-1a 64)
pub fn key(vol: usize, dir: &str, name: &str) -> u64 {
    [&[vol as u8][..], dir.as_bytes(), b"/", name.as_bytes()]
        .iter()
        .flat_map(|p| p.iter())
        .fold(0xCBF2_9CE4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
        })
}

/// 적어 둔 것 (글 그대로 들고 있음)
pub struct Store {
    buf: &'static mut [u8],
    len: usize,
    /// 파일을 한 번 읽어 보았는가
    pub loaded: bool,
    /// 저장할 새 값이 있는가
    pub dirty: bool,
}

struct Line {
    b: [u8; 64],
    n: usize,
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.n + s.len();
        self.b
            .get_mut(self.n..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.n = end;
        Ok(())
    }
}

impl Store {
    pub fn new(buf: &'static mut [u8]) -> Self {
        let mut s = Self {
            buf,
            len: 0,
            loaded: false,
            dirty: false,
        };
        s.clear();
        s
    }

    fn clear(&mut self) {
        let h = HEADER.as_bytes();
        let n = h.len().min(self.buf.len());
        self.buf[..n].copy_from_slice(&h[..n]);
        self.len = n;
    }

    /// 저장할 글
    pub fn text(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// 파일에서 읽은 글을 받아들인다 (머리 줄이 다르면 버림, 잘린 마지막 줄은 뺌)
    pub fn load(&mut self, data: &[u8]) {
        self.loaded = true;
        self.clear();
        if !data.starts_with(HEADER.as_bytes()) || data.len() > self.buf.len() {
            return;
        }
        let end = data.iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
        self.buf[..end].copy_from_slice(&data[..end]);
        self.len = end;
    }

    /// 줄의 (시작, 끝(줄바꿈 다음)) — `prefix` 로 시작하는 줄
    fn line_of(&self, prefix: &[u8]) -> Option<(usize, usize)> {
        let mut at = 0;
        for l in self.buf[..self.len].split_inclusive(|&c| c == b'\n') {
            if l.starts_with(prefix) {
                return Some((at, at + l.len()));
            }
            at += l.len();
        }
        None
    }

    fn prefix(key: u64) -> Line {
        let mut l = Line { b: [0; 64], n: 0 };
        let _ = write!(l, "{key:016x}\t");
        l
    }

    /// 적어 둔 종류. 크기가 다르면 없는 것으로
    pub fn find(&self, key: u64, size: u64) -> Option<&str> {
        let p = Self::prefix(key);
        let (a, b) = self.line_of(&p.b[..p.n])?;
        let rest = core::str::from_utf8(&self.buf[a + p.n..b])
            .ok()?
            .trim_end_matches('\n');
        let (sz, label) = rest.split_once('\t')?;
        (sz.parse::<u64>().ok() == Some(size) && !label.is_empty()).then_some(label)
    }

    fn remove(&mut self, a: usize, b: usize) {
        self.buf.copy_within(b..self.len, a);
        self.len -= b - a;
    }

    /// 적는다. 같은 열쇠의 옛 줄은 지우고, 자리가 없으면 앞 줄부터 버린다
    pub fn add(&mut self, key: u64, size: u64, label: &str) {
        if label.is_empty() || label.contains(['\t', '\n']) {
            return;
        }
        let mut l = Self::prefix(key);
        if writeln!(l, "{size}\t{label}").is_err() {
            return;
        }
        let p = Self::prefix(key);
        if let Some((a, b)) = self.line_of(&p.b[..p.n]) {
            self.remove(a, b);
        }
        let head = HEADER.len();
        while self.len + l.n > self.buf.len() {
            let Some(i) = self.buf[head..self.len].iter().position(|&c| c == b'\n') else {
                return;
            };
            self.remove(head, head + i + 1);
        }
        self.buf[self.len..self.len + l.n].copy_from_slice(&l.b[..l.n]);
        self.len += l.n;
        self.dirty = true;
    }
}

/// zip 파일의 끝부분(`tail`)만 보고, 안의 파일이 **모두** 32 KiB 이하이고 롬이 하나라도 있으면 `true` (종류가 그냥 "ROM").
/// 목록(central directory)이 끝부분에 다 들어 있지 않거나 모양이 이상하면 `false` — 그때는 지금처럼 통째로 읽는다.
/// `file_len` = zip 파일 전체 크기.
pub fn zip_all_small(tail: &[u8], file_len: u64) -> bool {
    let u16le = |p: usize| tail.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32le = |p: usize| {
        tail.get(p..p + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let Some(end) = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06"))
    else {
        return false;
    };
    let (Some(count), Some(cd_len), Some(cd_off)) =
        (u16le(end + 10), u32le(end + 12), u32le(end + 16))
    else {
        return false;
    };
    let tail_start = file_len.saturating_sub(tail.len() as u64);
    if count == 0
        || u64::from(cd_off) < tail_start
        || u64::from(cd_off) + u64::from(cd_len) > file_len
    {
        return false;
    }
    let mut at = (u64::from(cd_off) - tail_start) as usize;
    let mut rom = false;
    for _ in 0..count {
        if !tail.get(at..).is_some_and(|t| t.starts_with(b"PK\x01\x02")) {
            return false;
        }
        let (Some(size), Some(n), Some(x), Some(c)) = (
            u32le(at + 24),
            u16le(at + 28),
            u16le(at + 30),
            u16le(at + 32),
        ) else {
            return false;
        };
        if size > 32_768 {
            return false;
        }
        let Some(name) = tail.get(at + 46..at + 46 + usize::from(n)) else {
            return false;
        };
        rom |= name.len() > 4
            && [b".rom", b".mx1", b".mx2"]
                .iter()
                .any(|e| name[name.len() - 4..].eq_ignore_ascii_case(*e));
        at += 46 + usize::from(n) + usize::from(x) + usize::from(c);
    }
    rom
}


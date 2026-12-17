// made in Kim.T.W. 수정일 : 2026-12-04
//! 폴더 목록 조각의 꾸러미 형식. IO 코어가 버퍼에 채워 주고, 메인이 [`entries`] 로 하나씩 읽는다.
//!
//! 한 항목: `[종류 u8][크기 u64 LE][고친 때 u32 LE][이름 길이 u16 LE][이름 UTF-8 …]` (종류 1 = 파일, 2 = 폴더). 이름은 [`crate::NAME_BYTES`] 까지.

/// 항목 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
}

/// 목록의 항목 하나. `name` 은 꾸러미 안을 가리킨다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub kind: Kind,
    pub size: u64,
    /// 고친 날짜·시각 (FAT 꼴 `날짜 << 16 | 시각`, 모르면 0)
    pub mtime: u32,
    pub name: &'a str,
}

/// 항목 하나의 꾸러미 크기.
pub const fn packed_len(name_len: usize) -> usize {
    1 + 8 + 4 + 2 + name_len
}

/// `out` 앞에 항목 하나를 쓴다. 자리가 모자라거나 이름이 한도를 넘으면 `None`, 아니면 쓴 바이트 수.
pub fn pack(out: &mut [u8], kind: Kind, size: u64, name: &str) -> Option<usize> {
    pack_at(out, kind, size, 0, name)
}

/// [`pack`] 에 고친 때를 더한 것
pub fn pack_at(out: &mut [u8], kind: Kind, size: u64, mtime: u32, name: &str) -> Option<usize> {
    let n = packed_len(name.len());
    if name.len() > crate::NAME_BYTES || out.len() < n {
        return None;
    }
    out[0] = if kind == Kind::Dir { 2 } else { 1 };
    out[1..9].copy_from_slice(&size.to_le_bytes());
    out[9..13].copy_from_slice(&mtime.to_le_bytes());
    out[13..15].copy_from_slice(&(name.len() as u16).to_le_bytes());
    out[15..n].copy_from_slice(name.as_bytes());
    Some(n)
}

/// 꾸러미(`buf`)의 항목들을 차례로 돌려준다. 깨진 곳에서 멈춘다.
pub fn entries(buf: &[u8]) -> Entries<'_> {
    Entries { buf }
}

pub struct Entries<'a> {
    buf: &'a [u8],
}

impl<'a> Iterator for Entries<'a> {
    type Item = Entry<'a>;

    fn next(&mut self) -> Option<Entry<'a>> {
        let b = self.buf;
        if b.len() < 15 {
            return None;
        }
        let n = usize::from(u16::from_le_bytes([b[13], b[14]]));
        if b.len() < 15 + n {
            self.buf = &[];
            return None;
        }
        let kind = match b[0] {
            1 => Kind::File,
            2 => Kind::Dir,
            _ => {
                self.buf = &[];
                return None;
            }
        };
        let size = u64::from_le_bytes([b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8]]);
        let mtime = u32::from_le_bytes([b[9], b[10], b[11], b[12]]);
        let Ok(name) = core::str::from_utf8(&b[15..15 + n]) else {
            self.buf = &[];
            return None;
        };
        self.buf = &b[15 + n..];
        Some(Entry { kind, size, mtime, name })
    }
}


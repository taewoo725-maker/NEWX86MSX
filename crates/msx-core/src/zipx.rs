// made in Kim.T.W. 수정일 : 2026-12-07
//! zip 안의 파일 꺼내기 (9.0.23 `kernel/zipx.c` 의 zip 쪽 이식 — 롬·디스크 이미지 등을 zip 째로 열 때).
//!
//! 중앙 디렉터리를 읽어 확장자가 맞는 파일을 꺼낸다 (저장 0 또는 deflate 8, 풀이는 [`crate::gunzip::inflate`] = tinf 이식).
//! 순수 계산이라 힙을 안 쓴다: 호출 쪽이 `out` 버퍼를 준다. 동작은 C 와 같다 — 폴더 칸(끝 `/`)은 건너뜀, 이름은 폴더를 뺀 끝 이름,
//! 맞는 파일이 여럿이면 이름순(대소문자 무시)으로 정렬해 `nth` 번째(개수로 나눈 나머지), 정렬 대상은 64개까지, CRC 는 검사하지 않음.
//! ARJ·LZH/LHA/PMA·LZS·7z 묶음(`arcx.c`)은 [`crate::arcx`] — 그쪽의 같은 이름 함수가 맨 앞 글자로 나눠 zip 이면 여기로 넘긴다 (9.0.23 `zip_*` 와 같은 길).
//!
//! `exts` = `"rom|mx1|mx2"` 처럼 `|` 로 나눈 확장자 (빈 글 = 아무 파일).

use crate::gunzip::inflate;

/// 오류 (9.0.23 `ZIPX_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZipError {
    /// 깨졌거나 zip 이 아님 (-1)
    Bad,
    /// 맞는 파일이 없음 (-2)
    None,
    /// `out` 보다 큼 (-3)
    Big,
    /// 저장·deflate 가 아닌 방식 (-4)
    Method,
}

impl ZipError {
    /// 9.0.23 의 `ZIPX_*` 수
    pub fn code(self) -> i32 {
        match self {
            ZipError::Bad => -1,
            ZipError::None => -2,
            ZipError::Big => -3,
            ZipError::Method => -4,
        }
    }
}

fn rd16(b: &[u8], i: usize) -> u32 {
    u32::from(b[i]) | (u32::from(b[i + 1]) << 8)
}

fn rd32(b: &[u8], i: usize) -> u32 {
    rd16(b, i) | (rd16(b, i + 2) << 16)
}

fn lower(c: u8) -> u8 {
    c.to_ascii_lowercase()
}

fn ext_match(name: &[u8], exts: &str) -> bool {
    if exts.is_empty() {
        return true;
    }
    let nl = name.len();
    let mut d = nl;
    while d > 0 && name[d - 1] != b'.' && name[d - 1] != b'/' {
        d -= 1;
    }
    if d == 0 || name[d - 1] != b'.' {
        return false;
    }
    let ext = &name[d..];
    exts.split('|').any(|e| e.len() == ext.len() && e.bytes().zip(ext).all(|(a, b)| lower(a) == lower(*b)))
}

/// 중앙 디렉터리 끝 기록(PK 5 6)을 찾아 (항목 수, 중앙 디렉터리 위치)
fn cd_find(zip: &[u8]) -> Result<(u32, u32), ZipError> {
    if zip.len() < 22 {
        return Err(ZipError::Bad);
    }
    let mut e = zip.len() as i64 - 22;
    let stop = (e - 65536).max(0);
    while e >= stop && !(zip[e as usize] == b'P' && zip[e as usize + 1] == b'K' && zip[e as usize + 2] == 5 && zip[e as usize + 3] == 6) {
        e -= 1;
    }
    if e < stop {
        return Err(ZipError::Bad);
    }
    let e = e as usize;
    Ok((rd16(zip, e + 10), rd32(zip, e + 16)))
}

/// 중앙 디렉터리 항목 하나
#[derive(Clone, Copy)]
struct Ent<'z> {
    method: u32,
    csize: u32,
    usize: u32,
    time: u32,
    date: u32,
    lho: u32,
    name: &'z [u8],
    /// 이 항목의 중앙 디렉터리 위치
    here: u32,
    /// 다음 항목 위치
    next: u32,
}

fn ent_at(zip: &[u8], cd: u32) -> Result<Ent<'_>, ZipError> {
    let c = cd as usize;
    if u64::from(cd) + 46 > zip.len() as u64 || rd32(zip, c) != 0x0201_4B50 {
        return Err(ZipError::Bad);
    }
    let nl = rd16(zip, c + 28);
    let xl = rd16(zip, c + 30);
    let cl = rd16(zip, c + 32);
    // C 는 이름 영역 검사를 안 한다(밖이면 쓰레기를 읽음) — 여기서는 밖이면 깨진 것으로
    let nm = zip.get(c + 46..c + 46 + nl as usize).ok_or(ZipError::Bad)?;
    Ok(Ent {
        method: rd16(zip, c + 10),
        csize: rd32(zip, c + 20),
        usize: rd32(zip, c + 24),
        time: rd16(zip, c + 12),
        date: rd16(zip, c + 14),
        lho: rd32(zip, c + 42),
        name: nm,
        here: cd,
        next: cd.wrapping_add(46 + nl + xl + cl),
    })
}

/// 항목 내용을 `out` 앞에 푼다 (`out.len()` 가 상한). 풀린 크기
fn unpack(zip: &[u8], e: &Ent<'_>, out: &mut [u8]) -> Result<usize, ZipError> {
    if e.usize as usize > out.len() {
        return Err(ZipError::Big);
    }
    let lho = e.lho as usize;
    if lho as u64 + 30 > zip.len() as u64 || rd32(zip, lho) != 0x0403_4B50 {
        return Err(ZipError::Bad);
    }
    let data = lho as u64 + 30 + u64::from(rd16(zip, lho + 26)) + u64::from(rd16(zip, lho + 28));
    if data + u64::from(e.csize) > zip.len() as u64 {
        return Err(ZipError::Bad);
    }
    let src = &zip[data as usize..(data + u64::from(e.csize)) as usize];
    match e.method {
        0 => {
            if e.csize != e.usize {
                return Err(ZipError::Bad);
            }
            out[..src.len()].copy_from_slice(src);
        }
        8 => {
            let dl = inflate(out, src).map_err(|_| ZipError::Bad)?;
            if dl != e.usize as usize {
                return Err(ZipError::Bad);
            }
        }
        _ => return Err(ZipError::Method),
    }
    Ok(e.usize as usize)
}

/// 경로를 뺀 끝 이름을 `name` 에 (NUL 로 끝맺음, 최대 `name.len()-1` 바이트). 쓴 길이
fn put_base_name(full: &[u8], name: &mut [u8]) -> usize {
    if name.is_empty() {
        return 0;
    }
    let mut b = full.len();
    while b > 0 && full[b - 1] != b'/' {
        b -= 1;
    }
    let mut k = 0;
    for &c in &full[b..] {
        if k + 1 >= name.len() {
            break;
        }
        name[k] = c;
        k += 1;
    }
    name[k] = 0;
    k
}

/// 확장자가 맞는 첫 파일을 `out` 에 푼다 (9.0.23 `zip_extract`). 돌려주는 값 = (풀린 크기, `name` 에 쓴 이름 길이)
pub fn extract(zip: &[u8], exts: &str, out: &mut [u8], name: &mut [u8]) -> Result<(usize, usize), ZipError> {
    let (count, mut cd) = cd_find(zip)?;
    for _ in 0..count {
        let e = ent_at(zip, cd)?;
        cd = e.next;
        if e.name.last() == Some(&b'/') || !ext_match(e.name, exts) {
            continue;
        }
        let nlen = put_base_name(e.name, name);
        return unpack(zip, &e, out).map(|n| (n, nlen));
    }
    Err(ZipError::None)
}

/// 맞는 파일들의 중앙 디렉터리 위치를 이름순(대소문자 무시)으로 `pos` 에 (최대 64개). 개수
fn sorted(zip: &[u8], exts: &str, pos: &mut [u32; 64]) -> Result<usize, ZipError> {
    let (count, mut cd) = cd_find(zip)?;
    let mut n = 0usize;
    for _ in 0..count {
        let e = ent_at(zip, cd)?;
        cd = e.next;
        if e.name.last() == Some(&b'/') || !ext_match(e.name, exts) || n >= 64 {
            continue;
        }
        let mut k = n;
        n += 1;
        while k > 0 {
            let p = ent_at(zip, pos[k - 1])?;
            if ci_cmp(p.name, e.name) <= 0 {
                break;
            }
            pos[k] = pos[k - 1];
            k -= 1;
        }
        pos[k] = e.here;
    }
    Ok(n)
}

fn ci_cmp(a: &[u8], b: &[u8]) -> i32 {
    let mut i = 0;
    while i < a.len() && i < b.len() {
        let (x, y) = (i32::from(lower(a[i])), i32::from(lower(b[i])));
        if x != y {
            return x - y;
        }
        i += 1;
    }
    a.len() as i32 - b.len() as i32
}

/// 맞는 파일이 여러 개면 이름순으로 `nth` 번째(개수로 나눈 나머지)를 푼다 (9.0.23 `zip_extract_nth`). 돌려주는 값 = (풀린 크기, 이름 길이, 맞는 파일 개수)
pub fn extract_nth(zip: &[u8], exts: &str, nth: i32, out: &mut [u8], name: &mut [u8]) -> Result<(usize, usize, usize), ZipError> {
    let mut pos = [0u32; 64];
    let n = sorted(zip, exts, &mut pos)?;
    if n == 0 {
        return Err(ZipError::None);
    }
    let n_i = n as i32;
    let e = ent_at(zip, pos[(((nth % n_i) + n_i) % n_i) as usize])?;
    let nlen = put_base_name(e.name, name);
    unpack(zip, &e, out).map(|sz| (sz, nlen, n))
}

/// [`names`] 가 채우는 한 칸
#[derive(Clone, Copy)]
pub struct NameInfo {
    name: [u8; 48],
    len: usize,
    /// 풀었을 때 크기
    pub usize: u32,
    /// 수정 시각: 날짜 16비트 << 16 | 시간 16비트 (DOS 꼴)
    pub dos: u32,
}

impl NameInfo {
    pub const EMPTY: NameInfo = NameInfo { name: [0; 48], len: 0, usize: 0, dos: 0 };
    /// 폴더를 뺀 이름 (47 바이트까지 — 길면 앞을 줄이고 확장자를 남김)
    pub fn name(&self) -> &[u8] {
        &self.name[..self.len]
    }

    /// 이름 칸에 바이트 하나 덧붙임 (47 바이트까지, `crate::arcx` 가 씀)
    pub(crate) fn push(&mut self, c: u8) {
        if self.len < 47 {
            self.name[self.len] = c;
            self.len += 1;
        }
    }
}

/// 맞는 파일들의 이름·크기·시각 (9.0.23 `zip_names_ex`, `zip_extract_nth` 와 같은 이름순). 채운 개수 (`out.len()` 까지)
pub fn names(zip: &[u8], exts: &str, out: &mut [NameInfo]) -> Result<usize, ZipError> {
    let mut pos = [0u32; 64];
    let n = sorted(zip, exts, &mut pos)?;
    for (i, o) in out.iter_mut().enumerate().take(n) {
        let e = ent_at(zip, pos[i])?;
        let nm = e.name;
        let nl = nm.len();
        let mut b = nl;
        while b > 0 && nm[b - 1] != b'/' {
            b -= 1;
        }
        let fl = nl - b;
        let mut ex = 0usize; // 이름이 47자를 넘으면 확장자(.dsk 등)가 잘려 '형식' 칸이 비던 것 — 앞을 줄이고 확장자는 남김
        if fl > 47 {
            let mut j = nl;
            while j > b + 1 && nl - j < 8 {
                if nm[j - 1] == b'.' {
                    ex = nl - j + 1;
                    break;
                }
                j -= 1;
            }
        }
        let mut k = 0usize;
        if ex != 0 {
            let mut j = b;
            while j < nl - ex && k < 47 - ex {
                o.name[k] = nm[j];
                k += 1;
                j += 1;
            }
            let mut j = nl - ex;
            while j < nl && k < 47 {
                o.name[k] = nm[j];
                k += 1;
                j += 1;
            }
        } else {
            let mut j = b;
            while j < nl && k < 47 {
                o.name[k] = nm[j];
                k += 1;
                j += 1;
            }
        }
        o.len = k;
        o.usize = e.usize;
        o.dos = (e.date << 16) | e.time;
    }
    Ok(n.min(out.len()))
}

/// [`list`] 가 알리는 항목 (9.0.23 `ZipEnt`)
#[derive(Clone, Copy)]
pub struct ZipEnt {
    name: [u8; 256],
    len: usize,
    pub dir: bool,
    pub size: u32,
    /// 0 = 날짜 모름
    pub year: u16,
    pub mon: u8,
    pub day: u8,
    pub hour: u8,
    pub min: u8,
}

impl ZipEnt {
    /// 이 폴더 바로 아래의 이름 (255 바이트까지)
    pub fn name(&self) -> &[u8] {
        &self.name[..self.len]
    }

    /// 빈 항목에 이름(255 바이트까지)을 넣어 만든다 (`crate::arcx` 가 씀)
    pub(crate) fn with_name(nm: &[u8]) -> Self {
        let l = nm.len().min(255);
        let mut z = ZipEnt { name: [0; 256], len: l, dir: false, size: 0, year: 0, mon: 0, day: 0, hour: 0, min: 0 };
        z.name[..l].copy_from_slice(&nm[..l]);
        z
    }
}

fn slash(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

/// 폴더처럼 보기 (9.0.23 `zip_list`): `dir` = zip 안 폴더 ("" = 맨 위, "a/b" = 끝 빗금 없이). 바로 아래 항목을 하나씩 `cb` 로 알림
/// (같은 폴더 이름이 여러 번 올 수 있으니 받는 쪽이 거름, `cb` 가 true 를 돌려주면 멈춤)
pub fn list(zip: &[u8], dir: &str, cb: &mut dyn FnMut(&ZipEnt) -> bool) -> Result<(), ZipError> {
    let (count, mut cd) = cd_find(zip)?;
    let d = dir.as_bytes();
    let pl = d.len();
    for _ in 0..count {
        let e = ent_at(zip, cd)?;
        cd = e.next;
        let nm = e.name;
        let nl = nm.len();
        let mut o = 0usize;
        if pl != 0 {
            if nl <= pl + 1 {
                continue;
            }
            let mut k = 0;
            while k < pl && lower(nm[k]) == lower(d[k]) {
                k += 1;
            }
            if k < pl || !slash(nm[pl]) {
                continue;
            }
            o = pl + 1;
        }
        let mut k = o;
        while k < nl && !slash(nm[k]) {
            k += 1;
        }
        if k == o {
            continue; // 폴더 자신
        }
        let l = (k - o).min(255);
        let mut z = ZipEnt { name: [0; 256], len: l, dir: k < nl, size: 0, year: 0, mon: 0, day: 0, hour: 0, min: 0 };
        z.name[..l].copy_from_slice(&nm[o..o + l]);
        z.size = if z.dir { 0 } else { e.usize };
        z.year = (1980 + (e.date >> 9)) as u16;
        z.mon = ((e.date >> 5) & 15) as u8;
        z.day = (e.date & 31) as u8;
        z.hour = (e.time >> 11) as u8;
        z.min = ((e.time >> 5) & 63) as u8;
        if z.mon == 0 || z.day == 0 {
            z.year = 0; // 날짜 모름
        }
        if cb(&z) {
            break;
        }
    }
    Ok(())
}

/// zip 안 전체 경로 (`a/b/c.txt`, `\` 도 `/` 로 보고 대소문자 무시)의 파일을 `out` 에 푼다 (9.0.23 `zip_read`). 풀린 크기
pub fn read(zip: &[u8], path: &str, out: &mut [u8]) -> Result<usize, ZipError> {
    let (count, mut cd) = cd_find(zip)?;
    let p = path.as_bytes();
    for _ in 0..count {
        let e = ent_at(zip, cd)?;
        cd = e.next;
        let nm = e.name;
        if nm.len() != p.len() {
            continue;
        }
        if !nm.iter().zip(p).all(|(&a, &b)| if slash(a) { slash(b) } else { lower(a) == lower(b) }) {
            continue;
        }
        return unpack(zip, &e, out);
    }
    Err(ZipError::None)
}


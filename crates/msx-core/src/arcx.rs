// made in Kim.T.W. 수정일 : 2026-11-28
//! ARJ·LZH/LHA/PMA·LZS·7z 묶음 안의 파일 꺼내기 (9.0.23 `kernel/arcx.c` 이식) + zip 과 한 길로 나누기 (9.0.23 `zip_*` 머리의 `arc_kind`).
//!
//! 이 파일의 `extract`·`extract_nth`·`names`·`list`·`read` 는 C 의 `zip_extract` 등과 같다: 맨 앞 글자로 ARJ·LHA·7z 면 여기서,
//! 아니면 [`crate::zipx`] 로 넘긴다. 묶음 안 목록(머리글)을 한 번 훑어 표로 만들고 그 표로 찾고 푼다.
//! - ARJ: 저장(0)·방법 1~3(LZ77+허프만, unarj 식)·4(빠른). 풀린 뒤 CRC32 확인. 암호·여러 조각은 [`ZipError::Method`].
//! - LHA 머리글(.LZH·.LHA·.PMA·.LZS, 0·1·2 단계): -lh0-·-lz4-·-pm0- 저장, -lh4-~-lh7- 은 ARJ 엔진, -lh1-·-pm1-·-pm2-·-lzs-·-lz5- 는
//!   lhasa 해독기([`lha`]). 풀린 뒤 CRC16 확인.
//! - 7z: 저장·LZMA·LZMA2·BZip2 ([`sz`]). 압축된 머리글도 됨. 암호·필터·여러 조각은 [`ZipError::Method`].
//!
//! 순수 계산이라 힙을 안 쓴다: 큰 작업 자리(LZMA 창 8 MiB, BZip2 표 3.6 MB 등)는 부르는 쪽이 [`Work::new`] 로 준다
//! (C 는 정적 변수 — 한 번에 하나만 풂). 그 자리는 부름 사이에 지우지 않는다 (C 의 정적 표처럼).

use crate::zipx::{self, NameInfo, ZipEnt, ZipError};

mod lha;
mod sz;

/// 묶음 안 항목 표 크기 (C `ARC_MAX`)
pub const ARC_MAX: usize = 512;
const ENT_W: usize = 12;
const LPOOL: usize = 16 * 1024;
const SZPOOL: usize = 64 << 10;
const A_NC: usize = 510;
const A_NT: usize = 19;
const A_NPT: usize = 0x80;
const A_CBIT: u32 = 9;
const A_THRESHOLD: u32 = 3;

pub(crate) const fn crc32_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}
static CRC32: [u32; 256] = crc32_table();

/// 표준 CRC32 (ARJ·zip·7z)
pub fn crc32(p: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in p {
        c = CRC32[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

fn crc16_lha(p: &[u8]) -> u16 {
    let mut c = 0u16;
    for &b in p {
        c ^= u16::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xA001 } else { c >> 1 };
        }
    }
    c
}

fn gb(d: &[u8], i: usize) -> u8 {
    d.get(i).copied().unwrap_or(0)
}
fn rd16(d: &[u8], i: usize) -> u32 {
    u32::from(gb(d, i)) | (u32::from(gb(d, i + 1)) << 8)
}
fn rd32(d: &[u8], i: usize) -> u32 {
    rd16(d, i) | (rd16(d, i + 2) << 16)
}
fn lower(c: u8) -> u8 {
    c.to_ascii_lowercase()
}
fn slash(c: u8) -> bool {
    c == b'/' || c == b'\\'
}
fn g(s: &[u32], i: usize) -> u32 {
    s.get(i).copied().unwrap_or(0)
}
fn sv(s: &mut [u32], i: usize, v: u32) {
    if let Some(x) = s.get_mut(i) {
        *x = v;
    }
}

/// 유닉스 시각 → DOS 날짜·시각 (날짜 16비트 << 16 | 시간 16비트). 1980 년 앞이면 0
pub(crate) fn unix_to_dos(t: u32) -> u32 {
    let (mut days, r) = (t / 86400, t % 86400);
    let leap = |y: i32| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let mut y = 1970i32;
    loop {
        let yl = if leap(y) { 366 } else { 365 };
        if days < yl {
            break;
        }
        days -= yl;
        y += 1;
    }
    const MD: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut mo = 0usize;
    loop {
        let ml = MD[mo] + u32::from(mo == 1 && leap(y));
        if days < ml {
            break;
        }
        days -= ml;
        mo += 1;
    }
    if y < 1980 {
        return 0;
    }
    let dt = (((y - 1980) as u32) << 9) | (((mo + 1) as u32) << 5) | (days + 1);
    let tm = ((r / 3600) << 11) | ((r / 60 % 60) << 5) | (r % 60 / 2);
    (dt << 16) | tm
}

/// 맨 앞 글자로 묶음 종류 (C `arc_kind`): 0 = ARJ·LHA·7z 아님 (zip 으로 봄), 1 = ARJ, 2 = LHA 머리글(.LZH·.LHA·.PMA·.LZS), 3 = 7z
pub fn kind(d: &[u8]) -> u8 {
    let len = d.len();
    if len >= 32 && d[..6] == [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C] {
        return 3;
    }
    if len >= 4 && d[0] == 0x60 && d[1] == 0xEA {
        return 1;
    }
    if len >= 26 && d[2] == b'-' && d[6] == b'-' && (d[3] == b'p' || d[3] == b'l') && d[20] <= 2 && lha_method_ok(&d[2..7]) {
        return 2;
    }
    0
}

fn lha_method_ok(m: &[u8]) -> bool {
    if m[0] != b'-' || m[4] != b'-' {
        return false;
    }
    if m[1] == b'l' && m[2] == b'h' && m[3] == b'd' {
        return true;
    }
    (m[1] == b'p' && m[2] == b'm' && (b'0'..=b'2').contains(&m[3])) || (m[1] == b'l' && m[2] == b'h' && (b'0'..=b'7').contains(&m[3])) || (m[1] == b'l' && m[2] == b'z' && (m[3] == b's' || m[3] == b'5' || m[3] == b'4'))
}

// LHA 방법 번호 (C enum)
const M_STORE: u32 = 0;
const M_PM1: u32 = 1;
const M_PM2: u32 = 2;
const M_LH1: u32 = 3;
const M_LH4: u32 = 4;
const M_LH5: u32 = 5;
const M_LH6: u32 = 6;
const M_LH7: u32 = 7;
const M_LZS: u32 = 8;
const M_LZ5: u32 = 9;
const M_BAD: u32 = 255;

fn lha_method(m: &[u8]) -> u32 {
    if gb(m, 0) != b'-' || gb(m, 4) != b'-' {
        return M_BAD;
    }
    match (gb(m, 1), gb(m, 2), gb(m, 3)) {
        (b'p', b'm', b'0') => M_STORE,
        (b'p', b'm', b'1') => M_PM1,
        (b'p', b'm', b'2') => M_PM2,
        (b'p', b'm', _) => M_BAD,
        (b'l', b'h', b'0') => M_STORE,
        (b'l', b'h', b'1') => M_LH1,
        (b'l', b'h', b'4') => M_LH4,
        (b'l', b'h', b'5') => M_LH5,
        (b'l', b'h', b'6') => M_LH6,
        (b'l', b'h', b'7') => M_LH7,
        (b'l', b'z', b's') => M_LZS,
        (b'l', b'z', b'5') => M_LZ5,
        (b'l', b'z', b'4') => M_STORE,
        _ => M_BAD,
    }
}

/// 묶음 안 항목 하나 (C `ArcEnt`). 이름은 `src`(0 = 묶음 자체, 1 = LHA 이름 모음, 2 = 7z 이름 모음)의 `[noff, noff+nlen)`
#[derive(Clone, Copy, Default)]
pub(crate) struct Ent {
    pub src: u32,
    pub noff: u32,
    pub nlen: u32,
    /// 1 ARJ, 2 LHA, 3 7z
    pub kind: u32,
    pub method: u32,
    pub dir: u32,
    /// 암호·조각 등 못 푸는 것
    pub bad: u32,
    pub data: u32,
    pub csize: u32,
    pub usize: u32,
    pub dos: u32,
    pub crc: u32,
}

/// 항목 표와 이름 모음
pub(crate) struct Tab<'w> {
    e: &'w mut [u32],
    pub n: usize,
    lpool: &'w mut [u8],
    lpn: usize,
    pub szpool: &'w mut [u8],
    pub szpn: usize,
}

impl Tab<'_> {
    fn get(&self, i: usize) -> Ent {
        let b = i * ENT_W;
        let w = |k| g(self.e, b + k);
        Ent { src: w(0), noff: w(1), nlen: w(2), kind: w(3), method: w(4), dir: w(5), bad: w(6), data: w(7), csize: w(8), usize: w(9), dos: w(10), crc: w(11) }
    }
    pub fn push(&mut self, e: &Ent) {
        if self.n >= ARC_MAX {
            return;
        }
        let b = self.n * ENT_W;
        for (k, v) in [e.src, e.noff, e.nlen, e.kind, e.method, e.dir, e.bad, e.data, e.csize, e.usize, e.dos, e.crc].into_iter().enumerate() {
            sv(self.e, b + k, v);
        }
        self.n += 1;
    }
    fn name<'s>(&'s self, a: &'s [u8], e: &Ent) -> &'s [u8] {
        let s: &[u8] = match e.src {
            0 => a,
            1 => self.lpool,
            _ => self.szpool,
        };
        s.get(e.noff as usize..(e.noff + e.nlen) as usize).unwrap_or(&[])
    }
}

/// ARJ 허프만 표 (C `aj_left`·`aj_right`·`aj_ctab`·`aj_ptab`·`aj_clen`·`aj_plen`)
struct Aj<'w> {
    left: &'w mut [u32],
    right: &'w mut [u32],
    ctab: &'w mut [u32],
    ptab: &'w mut [u32],
    clen: &'w mut [u8],
    plen: &'w mut [u8],
}

/// 묶음 풀기 작업 자리 (C 의 정적 변수들). [`Work::BYTES`] 바이트 + [`Work::WORDS`] 개 u32 를 부르는 쪽이 준다
pub struct Work<'w> {
    t: Tab<'w>,
    s: sz::Tabs<'w>,
    hdr: &'w mut [u8],
    lz: sz::Lz<'w>,
    aj: Aj<'w>,
    lh: lha::Bufs<'w>,
}

fn take<'a, T>(s: &mut &'a mut [T], n: usize) -> &'a mut [T] {
    let t = core::mem::take(s);
    let (a, b) = t.split_at_mut(n);
    *s = b;
    a
}

impl<'w> Work<'w> {
    /// 바이트 자리 크기 (약 8.8 MiB: LZMA 창 8 MiB·풀린 7z 머리글 256 KiB·이름 모음 등)
    pub const BYTES: usize = sz::WIN + sz::HDR + SZPOOL + LPOOL + sz::BZSEL + 6 * 260 + lha::RING + lha::BUF + 3 * sz::MAXN + sz::MAXF + 2 * sz::MAXS + A_NC + A_NPT + 256 + 64;
    /// u32 자리 크기 (약 1.15 M 개 = 4.6 MB: BZip2 표·LZMA 확률·항목 표 등)
    pub const WORDS: usize = sz::TT
        + sz::PR_N
        + ARC_MAX * ENT_W
        + sz::MAXF * sz::FW
        + 3 * sz::MAXF
        + 3 * sz::MAXS
        + 3 * sz::MAXN
        + 2 * 6 * 24
        + 6 * 258
        + 4 * A_NC
        + 4096
        + 256
        + lha::LH1_NODES * 5
        + lha::LH1_CODES
        + 2 * lha::LH1_NODES;

    /// 자리를 나눠 만든다. 모자라면 `None`. 처음에는 0 으로 채운 자리를 줄 것 (C 정적 변수처럼)
    pub fn new(bytes: &'w mut [u8], words: &'w mut [u32]) -> Option<Self> {
        if bytes.len() < Self::BYTES || words.len() < Self::WORDS {
            return None;
        }
        let mut b = bytes;
        let mut w = words;
        let t = Tab { e: take(&mut w, ARC_MAX * ENT_W), n: 0, lpool: take(&mut b, LPOOL), lpn: 0, szpool: take(&mut b, SZPOOL), szpn: 0 };
        let s = sz::Tabs {
            f: take(&mut w, sz::MAXF * sz::FW),
            nf: 0,
            nsub: take(&mut w, sz::MAXF),
            fcrc: take(&mut w, sz::MAXF),
            fcrcdef: take(&mut b, sz::MAXF),
            psize: take(&mut w, sz::MAXF),
            ssize: take(&mut w, sz::MAXS),
            scrc: take(&mut w, sz::MAXS),
            sdef: take(&mut b, sz::MAXS),
            tcrc: take(&mut w, sz::MAXS),
            tdef: take(&mut b, sz::MAXS),
            es: take(&mut b, sz::MAXN),
            ef: take(&mut b, sz::MAXN),
            zdef: take(&mut b, sz::MAXN),
            noff: take(&mut w, sz::MAXN),
            nlen: take(&mut w, sz::MAXN),
            zdos: take(&mut w, sz::MAXN),
            alen: 0,
        };
        let hdr = take(&mut b, sz::HDR);
        let lz = sz::Lz {
            win: take(&mut b, sz::WIN),
            pr: take(&mut w, sz::PR_N),
            tt: take(&mut w, sz::TT),
            bsel: take(&mut b, sz::BZSEL),
            blen: take(&mut b, 6 * 260),
            blim: take(&mut w, 6 * 24),
            bbas: take(&mut w, 6 * 24),
            bperm: take(&mut w, 6 * 258),
        };
        let aj = Aj { left: take(&mut w, 2 * A_NC), right: take(&mut w, 2 * A_NC), ctab: take(&mut w, 4096), ptab: take(&mut w, 256), clen: take(&mut b, A_NC), plen: take(&mut b, A_NPT) };
        let lh = lha::Bufs {
            ring: take(&mut b, lha::RING),
            buf: take(&mut b, lha::BUF),
            nodes: take(&mut w, lha::LH1_NODES * 5),
            leaf_nodes: take(&mut w, lha::LH1_CODES),
            groups: take(&mut w, lha::LH1_NODES),
            leader: take(&mut w, lha::LH1_NODES),
            off_lookup: take(&mut b, 256),
            off_len: take(&mut b, 64),
        };
        Some(Self { t, s, hdr, lz, aj, lh })
    }
}

// ---------------------------------------------------------------- 머리글 훑기
fn scan_arj(d: &[u8], t: &mut Tab<'_>) -> Result<(), ZipError> {
    let len = d.len();
    let mut p = 0usize;
    t.n = 0;
    loop {
        if p + 4 > len || d[p] != 0x60 || d[p + 1] != 0xEA {
            return Err(ZipError::Bad);
        }
        let hs = rd16(d, p + 2) as usize;
        if hs == 0 {
            return Ok(());
        }
        if !(30..=2600).contains(&hs) || p + 4 + hs + 4 > len {
            return Err(ZipError::Bad);
        }
        let h = p + 4;
        let fhs = usize::from(d[h]);
        let mut q = p + 4 + hs + 4;
        if fhs < 30 || fhs >= hs {
            return Err(ZipError::Bad);
        }
        loop {
            if q + 2 > len {
                return Err(ZipError::Bad);
            }
            let e = rd16(d, q) as usize;
            q += 2;
            if e == 0 {
                break;
            }
            q += e + 4;
        }
        let ftype = d[h + 6];
        if ftype == 2 {
            p = q;
            continue;
        }
        let cs = rd32(d, h + 12) as usize;
        if q > len || cs > len - q {
            return Err(ZipError::Bad);
        }
        if (ftype == 0 || ftype == 1 || ftype == 3) && t.n < ARC_MAX {
            let mut nl = 0usize;
            while fhs + nl < hs && d[h + fhs + nl] != 0 {
                nl += 1;
            }
            t.push(&Ent {
                src: 0,
                noff: (h + fhs) as u32,
                nlen: nl as u32,
                kind: 1,
                method: u32::from(d[h + 5]),
                dir: u32::from(ftype == 3),
                bad: u32::from(d[h + 4] & 0x05 != 0),
                data: q as u32,
                csize: cs as u32,
                usize: rd32(d, h + 16),
                dos: rd32(d, h + 8),
                crc: rd32(d, h + 20),
            });
        }
        p = q + cs;
    }
}

fn scan_lha(d: &[u8], t: &mut Tab<'_>) -> Result<(), ZipError> {
    let len = d.len();
    let mut p = 0usize;
    t.n = 0;
    t.lpn = 0;
    while p < len && d[p] != 0 {
        if p + 24 > len || d[p + 2] != b'-' || d[p + 6] != b'-' {
            return Err(ZipError::Bad);
        }
        let lvl = d[p + 20];
        let mut ps = rd32(d, p + 7) as usize;
        let os = rd32(d, p + 11);
        let mut dos = rd32(d, p + 15);
        let (mut nm, mut dir): (Option<usize>, Option<usize>) = (None, None);
        let (mut nl, mut dl) = (0usize, 0usize);
        let mut hs = usize::from(d[p]);
        let data;
        let crcpos;
        if lvl == 0 || lvl == 1 {
            let nlen = usize::from(d[p + 21]);
            if hs < 20 || p + 2 + hs > len || 22 + nlen + 2 > hs + 2 {
                return Err(ZipError::Bad);
            }
            nm = Some(p + 22);
            nl = nlen;
            crcpos = p + 22 + nlen;
            let mut dt = p + 2 + hs;
            if lvl == 1 {
                if 22 + nlen + 5 > hs + 2 {
                    return Err(ZipError::Bad);
                }
                let mut q = p + hs;
                let mut extsum = 0usize;
                loop {
                    if q + 2 > len {
                        return Err(ZipError::Bad);
                    }
                    let es = rd16(d, q) as usize;
                    if es == 0 {
                        break;
                    }
                    if es < 3 || q + es + 2 > len {
                        return Err(ZipError::Bad);
                    }
                    if d[q + 2] == 1 {
                        nm = Some(q + 3);
                        nl = es - 3;
                    } else if d[q + 2] == 2 {
                        dir = Some(q + 3);
                        dl = es - 3;
                    }
                    extsum += es;
                    q += es;
                }
                dt = q + 2;
                if ps < extsum {
                    return Err(ZipError::Bad);
                }
                ps -= extsum;
            }
            data = dt;
        } else if lvl == 2 {
            hs = rd16(d, p) as usize;
            if hs < 26 || p + hs > len {
                return Err(ZipError::Bad);
            }
            dos = unix_to_dos(rd32(d, p + 15));
            crcpos = p + 21;
            data = p + hs;
            let mut q = p + 24;
            loop {
                if q + 2 > p + hs {
                    break;
                }
                let es = rd16(d, q) as usize;
                if es == 0 {
                    break;
                }
                if es < 3 || q + es > p + hs {
                    return Err(ZipError::Bad);
                }
                if d[q + 2] == 1 {
                    nm = Some(q + 3);
                    nl = es - 3;
                } else if d[q + 2] == 2 {
                    dir = Some(q + 3);
                    dl = es - 3;
                }
                q += es;
            }
        } else {
            return Err(ZipError::Bad);
        }
        if ps > len - data {
            return Err(ZipError::Bad);
        }
        if t.n < ARC_MAX
            && let Some(nmo) = nm
        {
            let (mut src, mut noff, mut nn) = (0u32, nmo as u32, nl);
            let mut skip = false;
            if dl != 0 {
                if t.lpn + dl + nl + 2 > LPOOL {
                    skip = true;
                } else {
                    let o = t.lpn;
                    let mut k = 0usize;
                    let dir = dir.unwrap_or(0);
                    for i in 0..dl {
                        let c = gb(d, dir + i);
                        t.lpool[o + k] = if c == 0xFF { b'/' } else { c };
                        k += 1;
                    }
                    if k != 0 && t.lpool[o + k - 1] != b'/' {
                        t.lpool[o + k] = b'/';
                        k += 1;
                    }
                    for i in 0..nl {
                        t.lpool[o + k] = gb(d, nmo + i);
                        k += 1;
                    }
                    src = 1;
                    noff = o as u32;
                    nn = k;
                    t.lpn += k;
                }
            }
            if !skip {
                let method = lha_method(&d[p + 2..p + 7]);
                let isdir = d[p + 3] == b'l' && d[p + 4] == b'h' && d[p + 5] == b'd';
                t.push(&Ent {
                    src,
                    noff,
                    nlen: nn as u32 & 0xFFFF,
                    kind: 2,
                    method,
                    dir: u32::from(isdir),
                    bad: u32::from(method == M_BAD && !isdir),
                    data: data as u32,
                    csize: ps as u32,
                    usize: os,
                    dos,
                    crc: rd16(d, crcpos),
                });
            }
        }
        p = data + ps;
    }
    Ok(())
}

fn scan(d: &[u8], w: &mut Work<'_>) -> Result<(), ZipError> {
    match kind(d) {
        1 => scan_arj(d, &mut w.t),
        2 => scan_lha(d, &mut w.t),
        3 => sz::scan(d, w),
        _ => Err(ZipError::Bad),
    }
}

// ---------------------------------------------------------------- ARJ 풀기 (방법 1~4, LHA -lh4-~-lh7-)
#[derive(Clone, Copy)]
enum Loc {
    T(usize),
    L(usize),
    R(usize),
}

/// `aj_make_table`
fn make_table(nchar: usize, bitlen: &[u8], tablebits: u32, table: &mut [u32], tablesize: u32, left: &mut [u32], right: &mut [u32]) -> bool {
    let mut count = [0u16; 17];
    let mut weight = [0u16; 17];
    let mut start = [0u16; 18];
    for &l in bitlen.iter().take(nchar) {
        if l > 16 {
            return false;
        }
        count[usize::from(l)] = count[usize::from(l)].wrapping_add(1);
    }
    count[0] = 0; // C 는 count[1..16] 만 0 으로 시작 — count[0] 은 쓰지 않음
    start[1] = 0;
    for i in 1..=16usize {
        start[i + 1] = (u32::from(start[i]) + (u32::from(count[i]) << (16 - i))) as u16;
    }
    if start[17] != 0 {
        return false;
    }
    let jut = 16 - tablebits;
    let mut i = 1usize;
    while i as u32 <= tablebits {
        start[i] >>= jut;
        weight[i] = (1u32 << (tablebits - i as u32)) as u16;
        i += 1;
    }
    while i <= 16 {
        weight[i] = (1u32 << (16 - i)) as u16;
        i += 1;
    }
    let mut i = u32::from(start[tablebits as usize + 1]) >> jut;
    if i != 0 {
        let k = 1u32 << tablebits;
        while i != k {
            sv(table, i as usize, 0);
            i += 1;
        }
    }
    let mut avail = nchar as u32;
    let mask = 1u32 << (15 - tablebits);
    for (ch, &bl) in bitlen.iter().enumerate().take(nchar) {
        let len = u32::from(bl);
        if len == 0 {
            continue;
        }
        let nextcode = u32::from(start[len as usize]) + u32::from(weight[len as usize]);
        if len <= tablebits {
            if nextcode > tablesize {
                return false;
            }
            for i in u32::from(start[len as usize])..nextcode {
                sv(table, i as usize, ch as u32);
            }
        } else {
            let mut k = u32::from(start[len as usize]);
            let mut p = Loc::T((k >> jut) as usize);
            let mut i = len - tablebits;
            let get = |p: Loc, table: &[u32], left: &[u32], right: &[u32]| match p {
                Loc::T(x) => g(table, x),
                Loc::L(x) => g(left, x),
                Loc::R(x) => g(right, x),
            };
            let set = |p: Loc, v: u32, table: &mut [u32], left: &mut [u32], right: &mut [u32]| match p {
                Loc::T(x) => sv(table, x, v),
                Loc::L(x) => sv(left, x, v),
                Loc::R(x) => sv(right, x, v),
            };
            while i != 0 {
                if get(p, &*table, &*left, &*right) == 0 {
                    if avail as usize >= 2 * A_NC - 2 {
                        return false;
                    }
                    sv(right, avail as usize, 0);
                    sv(left, avail as usize, 0);
                    set(p, avail, &mut *table, &mut *left, &mut *right);
                    avail += 1;
                }
                let v = get(p, &*table, &*left, &*right) as usize;
                if v >= 2 * A_NC {
                    return false;
                }
                p = if k & mask != 0 { Loc::R(v) } else { Loc::L(v) };
                k <<= 1;
                i -= 1;
            }
            set(p, ch as u32, &mut *table, &mut *left, &mut *right);
        }
        start[len as usize] = nextcode as u16;
    }
    true
}

/// 비트 읽기 + 내보내기 (C `AjCtx`)
struct AjRun<'a, 'w> {
    t: &'a mut Aj<'w>,
    inp: &'a [u8],
    inpos: u32,
    bitbuf: u32,
    bits: i32,
    err: bool,
    out: &'a mut [u8],
    outn: u32,
    /// 거리 부호 수·그 개수를 적는 비트 수 (ARJ·lh6 = 17·5, lh4·lh5 = 15·4, lh7 = 18·5)
    np: u32,
    pbit: u32,
}

impl AjRun<'_, '_> {
    fn fill(&mut self) {
        let inlen = self.inp.len() as u32;
        while self.bits <= 24 {
            let mut b = 0u32;
            if self.inpos < inlen {
                b = u32::from(self.inp[self.inpos as usize]);
            } else if self.inpos > inlen + 8 {
                self.err = true;
            }
            self.inpos = self.inpos.wrapping_add(1);
            self.bitbuf |= b << (24 - self.bits);
            self.bits += 8;
        }
    }
    fn peek16(&mut self) -> u32 {
        self.fill();
        self.bitbuf >> 16
    }
    fn skip(&mut self, n: u32) {
        self.fill();
        self.bitbuf = self.bitbuf.checked_shl(n).unwrap_or(0);
        self.bits -= n as i32;
    }
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek16() >> (16 - n);
        self.skip(n);
        v
    }

    fn read_pt_len(&mut self, nn: usize, nbit: u32, i_special: i32) -> bool {
        let n = self.get(nbit) as usize;
        if n == 0 {
            let c = self.get(nbit);
            self.t.plen[..nn].fill(0);
            self.t.ptab[..256].fill(c);
        } else {
            if n > nn {
                return false;
            }
            let mut i = 0usize;
            while i < n {
                let bb = self.peek16();
                let mut c = bb >> 13;
                if c == 7 {
                    let mut mask = 1u32 << 12;
                    while mask & bb != 0 {
                        mask >>= 1;
                        c += 1;
                    }
                }
                self.skip(if c < 7 { 3 } else { c - 3 });
                if c > 16 {
                    return false;
                }
                self.t.plen[i] = c as u8;
                i += 1;
                if i as i32 == i_special {
                    let mut c = self.get(2) as i32;
                    loop {
                        c -= 1;
                        if c < 0 || i >= nn {
                            break;
                        }
                        self.t.plen[i] = 0;
                        i += 1;
                    }
                }
            }
            while i < nn {
                self.t.plen[i] = 0;
                i += 1;
            }
            let Aj { left, right, ptab, plen, .. } = &mut *self.t;
            if !make_table(nn, plen, 8, ptab, 256, left, right) {
                return false;
            }
        }
        true
    }

    fn read_c_len(&mut self) -> bool {
        let n = self.get(A_CBIT) as usize;
        if n == 0 {
            let c = self.get(A_CBIT);
            self.t.clen[..A_NC].fill(0);
            self.t.ctab[..4096].fill(c);
        } else {
            if n > A_NC {
                return false;
            }
            let mut i = 0usize;
            while i < n {
                let bb = self.peek16();
                let mut c = g(self.t.ptab, (bb >> 8) as usize) as usize;
                if c >= A_NT {
                    let mut mask = 1u32 << 7;
                    loop {
                        c = if bb & mask != 0 { g(self.t.right, c) } else { g(self.t.left, c) } as usize;
                        mask >>= 1;
                        if !(c >= A_NT && mask != 0) {
                            break;
                        }
                    }
                    if c >= A_NT {
                        return false;
                    }
                }
                self.skip(u32::from(self.t.plen[c]));
                if c <= 2 {
                    let mut c = if c == 0 {
                        1
                    } else if c == 1 {
                        self.get(4) as i32 + 3
                    } else {
                        self.get(A_CBIT) as i32 + 20
                    };
                    loop {
                        c -= 1;
                        if c < 0 || i >= A_NC {
                            break;
                        }
                        self.t.clen[i] = 0;
                        i += 1;
                    }
                } else {
                    self.t.clen[i] = (c - 2) as u8;
                    i += 1;
                }
            }
            while i < A_NC {
                self.t.clen[i] = 0;
                i += 1;
            }
            let Aj { left, right, ctab, clen, .. } = &mut *self.t;
            if !make_table(A_NC, clen, 12, ctab, 4096, left, right) {
                return false;
            }
        }
        true
    }

    fn decode_c(&mut self) -> i32 {
        let bb = self.peek16();
        let mut j = g(self.t.ctab, (bb >> 4) as usize) as usize;
        if j >= A_NC {
            let mut mask = 1u32 << 3;
            loop {
                j = if bb & mask != 0 { g(self.t.right, j) } else { g(self.t.left, j) } as usize;
                mask >>= 1;
                if !(j >= A_NC && mask != 0) {
                    break;
                }
            }
            if j >= A_NC {
                return -1;
            }
        }
        self.skip(u32::from(self.t.clen[j]));
        j as i32
    }

    fn decode_p(&mut self) -> i32 {
        let bb = self.peek16();
        let mut j = g(self.t.ptab, (bb >> 8) as usize) as usize;
        let np = self.np as usize;
        if j >= np {
            let mut mask = 1u32 << 7;
            loop {
                j = if bb & mask != 0 { g(self.t.right, j) } else { g(self.t.left, j) } as usize;
                mask >>= 1;
                if !(j >= np && mask != 0) {
                    break;
                }
            }
            if j >= np {
                return -1;
            }
        }
        self.skip(u32::from(self.t.plen[j]));
        let mut j = j as u32;
        if j != 0 {
            j -= 1;
            j = (1u32 << j).wrapping_add(self.get(j));
        }
        j as i32
    }

    fn copy(&mut self, dist: u32, n: u32) -> bool {
        let outmax = self.out.len() as u32;
        if dist == 0 || dist > self.outn || n > outmax - self.outn {
            return false;
        }
        for _ in 0..n {
            let o = self.outn as usize;
            self.out[o] = self.out[o - dist as usize];
            self.outn += 1;
        }
        true
    }

    /// 방법 1~3 (`aj_decode`)
    fn decode(&mut self, origsize: u32) -> bool {
        let mut blocksize = 0u32;
        let (np, pbit) = (self.np as usize, self.pbit);
        while self.outn < origsize {
            if self.err {
                return false;
            }
            if blocksize == 0 {
                blocksize = self.get(16);
                if !self.read_pt_len(A_NT, 5, 3) || !self.read_c_len() || !self.read_pt_len(np, pbit, -1) {
                    return false;
                }
            }
            blocksize = blocksize.wrapping_sub(1);
            let c = self.decode_c();
            if c < 0 {
                return false;
            }
            if c <= 255 {
                if self.outn as usize >= self.out.len() {
                    return false;
                }
                self.out[self.outn as usize] = c as u8;
                self.outn += 1;
            } else {
                let n = c as u32 - (256 - A_THRESHOLD);
                let i = self.decode_p();
                if i < 0 || !self.copy(i as u32 + 1, n) {
                    return false;
                }
            }
        }
        self.outn == origsize
    }

    fn fast_len(&mut self) -> u32 {
        let (mut plus, mut pwr) = (0u32, 1u32);
        let mut width = 0;
        while width < 7 {
            if self.get(1) == 0 {
                break;
            }
            plus += pwr;
            pwr <<= 1;
            width += 1;
        }
        (if width != 0 { self.get(width) } else { 0 }) + plus
    }

    fn fast_ptr(&mut self) -> u32 {
        let (mut plus, mut pwr) = (0u32, 1u32 << 9);
        let mut width = 9;
        while width < 13 {
            if self.get(1) == 0 {
                break;
            }
            plus += pwr;
            pwr <<= 1;
            width += 1;
        }
        self.get(width) + plus
    }

    /// 방법 4 (`aj_decode_f`)
    fn decode_f(&mut self, origsize: u32) -> bool {
        while self.outn < origsize {
            if self.err {
                return false;
            }
            let c = self.fast_len();
            if c == 0 {
                if self.outn as usize >= self.out.len() {
                    return false;
                }
                let v = self.get(8) as u8;
                self.out[self.outn as usize] = v;
                self.outn += 1;
            } else {
                let n = c - 1 + A_THRESHOLD;
                let i = self.fast_ptr();
                if !self.copy(i + 1, n) {
                    return false;
                }
            }
        }
        self.outn == origsize
    }
}

fn aj_new<'a, 'w>(t: &'a mut Aj<'w>, inp: &'a [u8], out: &'a mut [u8], np: u32, pbit: u32) -> AjRun<'a, 'w> {
    AjRun { t, inp, inpos: 0, bitbuf: 0, bits: 0, err: false, out, outn: 0, np, pbit }
}

/// 항목 하나 풀기 (C `unpack`)
fn unpack(a: &[u8], e: &Ent, out: &mut [u8], w: &mut Work<'_>) -> Result<(), ZipError> {
    if e.usize as usize > out.len() {
        return Err(ZipError::Big);
    }
    if e.bad != 0 {
        return Err(ZipError::Method);
    }
    if e.kind == 3 {
        return sz::unpack(a, e, out, w);
    }
    let us = e.usize as usize;
    let src = a.get(e.data as usize..(e.data as usize + e.csize as usize)).unwrap_or(&[]);
    if e.kind == 1 {
        if e.method == 0 {
            if e.csize != e.usize {
                return Err(ZipError::Bad);
            }
            out[..us].copy_from_slice(src);
        } else if (1..=4).contains(&e.method) {
            let mut r = aj_new(&mut w.aj, src, out, 17, 5);
            let ok = if e.method == 4 { r.decode_f(e.usize) } else { r.decode(e.usize) };
            if !ok {
                return Err(ZipError::Bad);
            }
        } else {
            return Err(ZipError::Method);
        }
        if crc32(&out[..us]) != e.crc {
            return Err(ZipError::Bad);
        }
    } else {
        if e.dir != 0 {
            if e.usize != 0 {
                return Err(ZipError::Bad);
            }
        } else if e.method == M_STORE {
            if e.csize != e.usize {
                return Err(ZipError::Bad);
            }
            out[..us].copy_from_slice(src);
        } else if e.method != M_BAD {
            if !pm_decode(e, src, out, w) {
                return Err(ZipError::Bad);
            }
        } else {
            return Err(ZipError::Method);
        }
        if crc16_lha(&out[..us]) != e.crc as u16 {
            return Err(ZipError::Bad);
        }
    }
    Ok(())
}

/// C `pm_decode`: -lh4-~-lh7- 은 ARJ 엔진(거리 부호 수만 바꿔), 나머지는 lhasa
fn pm_decode(e: &Ent, src: &[u8], out: &mut [u8], w: &mut Work<'_>) -> bool {
    if (M_LH4..=M_LH7).contains(&e.method) {
        let np = match e.method {
            M_LH7 => 18,
            M_LH6 => 17,
            _ => 15,
        };
        let pbit = if e.method == M_LH5 || e.method == M_LH4 { 4 } else { 5 };
        return aj_new(&mut w.aj, src, out, np, pbit).decode(e.usize);
    }
    let m = match e.method {
        M_PM1 => lha::M::Pm1,
        M_PM2 => lha::M::Pm2,
        M_LH1 => lha::M::Lh1,
        M_LZS => lha::M::Lzs,
        M_LZ5 => lha::M::Lz5,
        _ => return false,
    };
    lha::decode(m, src, e.usize, out, &mut w.lh)
}

// ---------------------------------------------------------------- zipx.c 와 같은 모양의 함수들
fn ext_match(nm: &[u8], exts: &str) -> bool {
    if exts.is_empty() {
        return true;
    }
    let nl = nm.len();
    let mut d = nl;
    while d > 0 && nm[d - 1] != b'.' && !slash(nm[d - 1]) {
        d -= 1;
    }
    if d == 0 || nm[d - 1] != b'.' {
        return false;
    }
    let ext = &nm[d..];
    exts.split('|').any(|x| x.len() == ext.len() && x.bytes().zip(ext).all(|(a, b)| lower(a) == lower(*b)))
}

fn base_off(nm: &[u8]) -> usize {
    let mut b = nm.len();
    while b > 0 && !slash(nm[b - 1]) {
        b -= 1;
    }
    b
}

fn put_base(nm: &[u8], name: &mut [u8]) -> usize {
    if name.is_empty() {
        return 0;
    }
    let mut k = 0;
    for &c in &nm[base_off(nm)..] {
        if k + 1 >= name.len() {
            break;
        }
        name[k] = c;
        k += 1;
    }
    name[k] = 0;
    k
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

/// 맞는 파일을 이름순으로 `pos` 에 (64 개까지). 개수
fn pick(a: &[u8], t: &Tab<'_>, exts: &str, pos: &mut [usize; 64]) -> usize {
    let mut n = 0usize;
    for i in 0..t.n {
        let e = t.get(i);
        let nm = t.name(a, &e);
        if e.dir != 0 || !ext_match(nm, exts) || n >= 64 {
            continue;
        }
        let mut k = n;
        n += 1;
        while k > 0 {
            let pe = t.get(pos[k - 1]);
            if ci_cmp(t.name(a, &pe), nm) <= 0 {
                break;
            }
            pos[k] = pos[k - 1];
            k -= 1;
        }
        pos[k] = i;
    }
    n
}

fn arc_extract(a: &[u8], exts: &str, out: &mut [u8], name: &mut [u8], w: &mut Work<'_>) -> Result<(usize, usize), ZipError> {
    scan(a, w)?;
    for i in 0..w.t.n {
        let e = w.t.get(i);
        if e.dir != 0 || !ext_match(w.t.name(a, &e), exts) {
            continue;
        }
        let nl = put_base(w.t.name(a, &e), name);
        unpack(a, &e, out, w)?;
        return Ok((e.usize as usize, nl));
    }
    Err(ZipError::None)
}

fn arc_extract_nth(a: &[u8], exts: &str, nth: i32, out: &mut [u8], name: &mut [u8], w: &mut Work<'_>) -> Result<(usize, usize, usize), ZipError> {
    scan(a, w)?;
    let mut pos = [0usize; 64];
    let n = pick(a, &w.t, exts, &mut pos);
    if n == 0 {
        return Err(ZipError::None);
    }
    let ni = n as i32;
    let e = w.t.get(pos[(((nth % ni) + ni) % ni) as usize]);
    let nl = put_base(w.t.name(a, &e), name);
    unpack(a, &e, out, w)?;
    Ok((e.usize as usize, nl, n))
}

fn arc_names(a: &[u8], exts: &str, out: &mut [NameInfo], w: &mut Work<'_>) -> Result<usize, ZipError> {
    scan(a, w)?;
    let mut pos = [0usize; 64];
    let n = pick(a, &w.t, exts, &mut pos);
    for (i, o) in out.iter_mut().enumerate().take(n) {
        let e = w.t.get(pos[i]);
        let nm = w.t.name(a, &e);
        let (b, nl) = (base_off(nm), nm.len());
        let fl = nl - b;
        let mut ex = 0usize;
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
        *o = NameInfo::EMPTY;
        if ex != 0 {
            for &c in nm[b..nl - ex].iter().take(47 - ex) {
                o.push(c);
            }
            for &c in &nm[nl - ex..] {
                o.push(c);
            }
        } else {
            for &c in &nm[b..] {
                o.push(c);
            }
        }
        o.usize = e.usize;
        o.dos = e.dos;
    }
    Ok(n.min(out.len()))
}

fn arc_list(a: &[u8], dir: &str, cb: &mut dyn FnMut(&ZipEnt) -> bool, w: &mut Work<'_>) -> Result<(), ZipError> {
    scan(a, w)?;
    let d = dir.as_bytes();
    let pl = d.len();
    for i in 0..w.t.n {
        let e = w.t.get(i);
        let nm = w.t.name(a, &e);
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
            continue;
        }
        let mut z = ZipEnt::with_name(&nm[o..k]);
        z.dir = k < nl || e.dir != 0;
        z.size = if z.dir { 0 } else { e.usize };
        let (dt, tm) = (e.dos >> 16, e.dos & 0xFFFF);
        z.year = (1980 + (dt >> 9)) as u16;
        z.mon = ((dt >> 5) & 15) as u8;
        z.day = (dt & 31) as u8;
        z.hour = (tm >> 11) as u8;
        z.min = ((tm >> 5) & 63) as u8;
        if z.mon == 0 || z.day == 0 {
            z.year = 0;
        }
        if cb(&z) {
            break;
        }
    }
    Ok(())
}

fn arc_read(a: &[u8], path: &str, out: &mut [u8], w: &mut Work<'_>) -> Result<usize, ZipError> {
    scan(a, w)?;
    let p = path.as_bytes();
    for i in 0..w.t.n {
        let e = w.t.get(i);
        let nm = w.t.name(a, &e);
        if nm.len() != p.len() || e.dir != 0 {
            continue;
        }
        if !nm.iter().zip(p).all(|(&x, &y)| if slash(x) { slash(y) } else { lower(x) == lower(y) }) {
            continue;
        }
        unpack(a, &e, out, w)?;
        return Ok(e.usize as usize);
    }
    Err(ZipError::None)
}

/// 확장자가 맞는 첫 파일을 `out` 에 푼다 (9.0.23 `zip_extract`: ARJ·LHA·7z 면 `arc_extract`). (풀린 크기, `name` 에 쓴 이름 길이)
pub fn extract(a: &[u8], exts: &str, out: &mut [u8], name: &mut [u8], w: &mut Work<'_>) -> Result<(usize, usize), ZipError> {
    if kind(a) != 0 { arc_extract(a, exts, out, name, w) } else { zipx::extract(a, exts, out, name) }
}

/// 맞는 파일이 여럿이면 이름순으로 `nth` 번째 (9.0.23 `zip_extract_nth`). (풀린 크기, 이름 길이, 맞는 파일 개수)
pub fn extract_nth(a: &[u8], exts: &str, nth: i32, out: &mut [u8], name: &mut [u8], w: &mut Work<'_>) -> Result<(usize, usize, usize), ZipError> {
    if kind(a) != 0 { arc_extract_nth(a, exts, nth, out, name, w) } else { zipx::extract_nth(a, exts, nth, out, name) }
}

/// 맞는 파일들의 이름·크기·시각 (9.0.23 `zip_names_ex`). 채운 개수
pub fn names(a: &[u8], exts: &str, out: &mut [NameInfo], w: &mut Work<'_>) -> Result<usize, ZipError> {
    if kind(a) != 0 { arc_names(a, exts, out, w) } else { zipx::names(a, exts, out) }
}

/// 폴더처럼 보기 (9.0.23 `zip_list`)
pub fn list(a: &[u8], dir: &str, cb: &mut dyn FnMut(&ZipEnt) -> bool, w: &mut Work<'_>) -> Result<(), ZipError> {
    if kind(a) != 0 { arc_list(a, dir, cb, w) } else { zipx::list(a, dir, cb) }
}

/// 묶음 안 전체 경로의 파일을 `out` 에 (9.0.23 `zip_read`). 풀린 크기
pub fn read(a: &[u8], path: &str, out: &mut [u8], w: &mut Work<'_>) -> Result<usize, ZipError> {
    if kind(a) != 0 { arc_read(a, path, out, w) } else { zipx::read(a, path, out) }
}


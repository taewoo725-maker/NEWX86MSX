// made in Kim.T.W. 수정일 : 2026-12-30
//! 가상 하드 — USB 폴더를 FAT12·FAT16 하드 디스크(MBR + 파티션 하나)로 보이게 한다 (9.0.23 `kernel\vfat.c`·`vfat.h`, `msxfat.c` 의 `mf_make83`).
//!
//! 이미지 파일을 만들지 않는다. 마운트할 때 폴더를 훑어 부트 섹터·FAT·디렉터리를 메모리에 만들고, 파일 내용 섹터는 읽을 때마다
//! 호스트([`VfHost`])의 그 파일에서 그 자리만 읽는다. MSX 가 쓴 섹터는 FAT·루트·부트 섹터는 메모리에서 바로 고치고, 자료 영역은
//! 덮개(overlay, [`VfPool`])에 둔다. [`Vf::sync`] 는 지금 FAT·디렉터리를 다시 읽어 바뀐 파일만 호스트에 다시 쓰고, 없어진 파일은 지우고,
//! 새 디렉터리는 만든다. 배치(클러스터 번호)는 마운트하는 동안 그대로라 MSX 가 기억한 FAT·디렉터리와 어긋나지 않는다.
//!
//! 9.0.23 C 와 다른 점(결과 비트는 같음): 파일 읽기 캐시·선읽기(`vf_rc_*`, 소리 끊김 방지용 성능 장치)는 여기 두지 않고 호스트 구현의 몫이다.
//! 호스트 읽기는 끝나지 않았을 수 있어(비동기 USB) [`VfIo::Pending`] 을 돌려주면 `read` 가 [`VfErr::Pending`] 으로 올려 보낸다(나중에 다시).
//! 할당이 없는 구조(no_std)라 큰 배열은 부르는 쪽이 준다([`VfArena`]·[`VfWork`]·[`VfPool`]).

#![allow(clippy::needless_range_loop, clippy::manual_div_ceil, unused_assignments)]

/// 호스트(USB) 쪽 폴더 항목 한 개
#[derive(Clone, Copy)]
pub struct VfHostEnt {
    /// 이름 (UTF-8, 끝 NUL). 긴 이름 가능
    pub name: [u8; 256],
    pub is_dir: bool,
    pub size: u32,
    /// FAT 날짜·시각 (0 = 모름)
    pub date: u16,
    pub time: u16,
}

impl VfHostEnt {
    pub const EMPTY: VfHostEnt = VfHostEnt { name: [0; 256], is_dir: false, size: 0, date: 0, time: 0 };

    /// 이름 바이트 (NUL 앞까지)
    pub fn name_bytes(&self) -> &[u8] {
        let n = self.name.iter().position(|&b| b == 0).unwrap_or(256);
        &self.name[..n]
    }

    /// 이름을 넣는다 (255 바이트까지)
    pub fn set_name(&mut self, s: &[u8]) {
        let n = s.len().min(255);
        self.name[..n].copy_from_slice(&s[..n]);
        self.name[n] = 0;
    }
}

/// 호스트 파일 읽기 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VfIo {
    Ok,
    Fail,
    /// 아직 안 끝남 — 나중에 같은 요청을 다시
    Pending,
}

/// 가상 하드가 USB 를 만지는 길 (9.0.23 `VfHost`). 경로는 UTF-8 바이트, 구분은 역슬래시 (`0:\VMFolder\NEXTORA\SUB`)
pub trait VfHost {
    /// 폴더 항목 목록(`.`·`..` 가 있어도 됨 — 이 모듈이 거름). 항목 수, 실패 -1
    fn list(&mut self, path: &[u8], out: &mut [VfHostEnt]) -> i32;
    /// `off` 부터 `buf.len()` 바이트. 파일 끝을 넘는 부분은 0 으로 채워 주면 됨
    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> VfIo;
    /// 파일을 만들거나 덮어씀. 성공 true
    fn write(&mut self, path: &[u8], data: &[u8]) -> bool;
    /// 기다리지 않는 [`VfHost::write`]: 끝났으면 `Some(성공)`, 아직이면 `None` (되쓰기는 덮개를 비우지 않고 멈췄다가 다음에 같은 내용으로 다시 부른다). 기본은 `write`
    fn write_nb(&mut self, path: &[u8], data: &[u8]) -> Option<bool> {
        Some(self.write(path, data))
    }
    fn mkdir(&mut self, path: &[u8]) -> bool;
    fn del(&mut self, path: &[u8]) -> bool;
    /// 시계(ms). 없어도 됨 (`sync` 의 시간 제한에 씀)
    fn now_ms(&mut self) -> Option<u32> {
        None
    }
}

/// 읽기·쓰기 실패
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VfErr {
    /// 범위 밖·호스트 실패·덮개 가득
    Fail,
    /// 호스트 읽기가 아직 안 끝남 — 같은 읽기를 나중에 다시
    Pending,
}

/// 형식
pub const VF_AUTO: i32 = 0;
pub const VF_DOS1: i32 = 1;
pub const VF_FAT12: i32 = 2;
pub const VF_FAT16: i32 = 3;

/// 한 볼륨의 파일 수·폴더 수 한도 (9.0.23 `VF_MAX_FILES`·`VF_MAX_DIRS`)
pub const VF_MAX_FILES: usize = 16384;
pub const VF_MAX_DIRS: usize = 2048;
/// 문자열 자리 크기 (이름들) — C 의 작업 메모리 2 MiB 에서 나머지 몫과 같은 규모
pub const VF_STR_CAP: usize = 1 << 20;
/// 한 번에 훑는 폴더 항목 수
pub const VF_ENTS: usize = 1024;
/// 되쓰기에서 디렉터리 항목 수 한도
pub const NE_MAX: usize = VF_MAX_FILES + VF_MAX_DIRS;
/// 되쓰기에서 MSX 가 쓴 긴 이름 모음 크기
pub const NE_POOL: usize = 1 << 20;

const DOS1_MAX_SPC: u32 = 32;
const LFN_MAXU: usize = 255;

/// 파일 하나 (9.0.23 `VfFile`)
#[derive(Clone, Copy)]
pub struct VfFile {
    pub parent: u16,
    pub n83: [u8; 11],
    pub alive: bool,
    pub seen: bool,
    /// 이 항목 앞에 두는 VFAT 긴 이름 조각 수
    pub nl: u8,
    pub size: u32,
    pub date: u16,
    pub time: u16,
    /// 문자열 자리 안 호스트 이름 위치
    pub host: u32,
}

impl VfFile {
    pub const ZERO: VfFile = VfFile { parent: 0, n83: [0; 11], alive: false, seen: false, nl: 0, size: 0, date: 0, time: 0, host: 0 };
}

/// 폴더 하나 (9.0.23 `VfDir`)
#[derive(Clone, Copy)]
pub struct VfDir {
    pub parent: u16,
    pub n83: [u8; 11],
    pub alive: bool,
    pub nl: u8,
    pub host: u32,
}

impl VfDir {
    pub const ZERO: VfDir = VfDir { parent: 0, n83: [0; 11], alive: false, nl: 0, host: 0 };
}

/// 되쓰기 때 MSX 가 만든 디렉터리 항목 (9.0.23 `NewEnt`)
#[derive(Clone, Copy)]
pub struct NewEnt {
    pub parent: u16,
    pub n83: [u8; 11],
    pub attr: u8,
    pub clus: u32,
    pub size: u32,
    /// `ne_pool` 안 긴 이름 위치 + 1 (0 = 조각 없음)
    pub lfn: u32,
}

impl NewEnt {
    pub const ZERO: NewEnt = NewEnt { parent: 0, n83: [0; 11], attr: 0, clus: 0, size: 0, lfn: 0 };
}

/// 볼륨 하나가 쓰는 큰 배열들 (부르는 쪽이 정적 메모리 등으로 준다)
pub struct VfArena<'a> {
    /// FAT 한 벌 (256 섹터 = FAT16 클러스터 65525 개)
    pub fat: &'a mut [u8],
    /// 루트 디렉터리 (512 항목 = 32 섹터)
    pub rootd: &'a mut [u8],
    /// 자료 클러스터 → 호스트 파일 번호 + 1 (65536)
    pub own: &'a mut [u16],
    /// 그 파일 안 클러스터 번호 (65536)
    pub cidx: &'a mut [u16],
    pub files: &'a mut [VfFile],
    pub dirs: &'a mut [VfDir],
    pub strs: &'a mut [u8],
}

/// 마운트·되쓰기가 잠깐 쓰는 자리 (볼륨들이 함께 씀 — 한 번에 한 볼륨만 일함)
pub struct VfWork<'a> {
    pub ents: &'a mut [VfHostEnt],
    pub dcnt: &'a mut [u32],
    pub dfirst: &'a mut [u16],
    pub ffirst: &'a mut [u16],
    pub ne: &'a mut [NewEnt],
    pub ne_pool: &'a mut [u8],
    pub ne_host: &'a mut [i16],
}

const PK_NONE: u32 = 0xFFFF_FFFF;

/// 덮개(쓴 자료 섹터) 공용 자리. 볼륨 여럿이 함께 씀
pub struct VfPool<'a> {
    pd: &'a mut [u8],
    pk: &'a mut [u32],
    ph: &'a mut [i32],
    pcap: u32,
    pn: u32,
    pdead: u32,
    phmask: u32,
}

fn hsh(mut k: u32) -> u32 {
    k ^= k >> 16;
    k = k.wrapping_mul(0x045D_9F3B);
    k ^= k >> 16;
    k
}

impl<'a> VfPool<'a> {
    /// `pd` = 섹터 자료(512 바이트씩), `pk` = 열쇠, `ph` = 해시 표(칸 수는 2 의 거듭제곱이어야 하고 섹터 수의 2 배 이상이면 가득 찰 일이 없음)
    pub fn new(pd: &'a mut [u8], pk: &'a mut [u32], ph: &'a mut [i32]) -> Self {
        let mut hc = 1usize;
        while hc * 2 <= ph.len() {
            hc *= 2;
        }
        let cap = (pd.len() / 512).min(pk.len()).min(hc / 2).min(i32::MAX as usize) as u32;
        let phmask = (hc as u32).wrapping_sub(1);
        for x in ph.iter_mut().take(hc) {
            *x = -1;
        }
        Self { pd, pk, ph, pcap: cap, pn: 0, pdead: 0, phmask }
    }

    pub fn used(&self) -> u32 {
        self.pn - self.pdead
    }

    pub fn cap(&self) -> u32 {
        self.pcap
    }

    fn find(&self, key: u32) -> i32 {
        if self.pcap == 0 {
            return -1;
        }
        let mut i = hsh(key) & self.phmask;
        loop {
            let s = self.ph[i as usize];
            if s < 0 {
                return -1;
            }
            if self.pk[s as usize] == key {
                return s;
            }
            i = (i + 1) & self.phmask;
        }
    }

    fn rehash(&mut self) {
        for i in 0..=self.phmask as usize {
            self.ph[i] = -1;
        }
        for s in 0..self.pn {
            if self.pk[s as usize] == PK_NONE {
                continue;
            }
            let mut i = hsh(self.pk[s as usize]) & self.phmask;
            while self.ph[i as usize] >= 0 {
                i = (i + 1) & self.phmask;
            }
            self.ph[i as usize] = s as i32;
        }
    }

    fn compact(&mut self) {
        let mut w = 0u32;
        for s in 0..self.pn {
            if self.pk[s as usize] == PK_NONE {
                continue;
            }
            if w != s {
                self.pk[w as usize] = self.pk[s as usize];
                self.pd.copy_within(s as usize * 512..s as usize * 512 + 512, w as usize * 512);
            }
            w += 1;
        }
        self.pn = w;
        self.pdead = 0;
        self.rehash();
    }

    fn put(&mut self, key: u32, b: &[u8]) -> bool {
        let mut s = self.find(key);
        if s < 0 {
            if self.pn >= self.pcap {
                if self.pdead == 0 {
                    return false;
                }
                self.compact();
            }
            s = self.pn as i32;
            self.pn += 1;
            self.pk[s as usize] = key;
            let mut i = hsh(key) & self.phmask;
            while self.ph[i as usize] >= 0 {
                i = (i + 1) & self.phmask;
            }
            self.ph[i as usize] = s;
        }
        self.pd[s as usize * 512..s as usize * 512 + 512].copy_from_slice(&b[..512]);
        true
    }

    fn del(&mut self, key: u32) {
        let s = self.find(key);
        if s >= 0 {
            self.pk[s as usize] = PK_NONE;
            self.pdead += 1;
        }
    }

    fn unmount_id(&mut self, id: u32) {
        for s in 0..self.pn {
            let k = self.pk[s as usize];
            if k != PK_NONE && (k >> 24) == id {
                self.pk[s as usize] = PK_NONE;
                self.pdead += 1;
            }
        }
        self.compact();
    }
}

/// 경로 만들기용 고정 자리 (C 의 `char path[512]`: 511 바이트까지)
#[derive(Clone)]
struct Path {
    b: [u8; 512],
    n: usize,
}

impl Path {
    fn new() -> Self {
        Self { b: [0; 512], n: 0 }
    }

    fn set(&mut self, s: &[u8]) {
        self.n = 0;
        self.cat(s);
    }

    fn cat(&mut self, s: &[u8]) {
        for &c in s {
            if self.n >= 511 {
                break;
            }
            self.b[self.n] = c;
            self.n += 1;
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
}

fn w16(p: &mut [u8], x: u32) {
    p[0] = x as u8;
    p[1] = (x >> 8) as u8;
}

fn w32(p: &mut [u8], x: u32) {
    w16(p, x);
    w16(&mut p[2..], x >> 16);
}

fn r16(p: &[u8]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 8
}

fn r32(p: &[u8]) -> u32 {
    r16(p) | r16(&p[2..]) << 16
}

// ---------------- 8.3 이름 (msxfat.c) ----------------

fn in_ok(c: u8) -> bool {
    b"!#$%&'()-@^_`{}~".contains(&c)
}

/// 긴 이름 → 8+3 (대문자, 못 쓰는 글자 '_'). 줄이거나 바꿨으면 true (9.0.23 `mf_make83`)
pub fn mf_make83(name: &[u8], raw: &mut [u8; 11]) -> bool {
    *raw = [b' '; 11];
    let mut dot: Option<usize> = None;
    for (i, &c) in name.iter().enumerate() {
        if c == b'.' {
            dot = Some(i);
        }
    }
    if dot == Some(0) {
        dot = None; // ".profile" 같은 이름: 점 앞이 없음
    }
    let mut lossy = false;
    let mut k = 0usize;
    let end = dot.unwrap_or(name.len());
    let mut i = 0;
    while i < end {
        let mut c = name[i];
        if c == b' ' || c == b'.' {
            lossy = true;
            i += 1;
            continue;
        }
        if c.is_ascii_lowercase() {
            c -= 32;
        } else if !(c.is_ascii_uppercase() || c.is_ascii_digit() || in_ok(c)) {
            let orig = name[i];
            c = b'_';
            lossy = true;
            if orig >= 0x80 {
                while i + 1 < name.len() && name[i + 1] & 0xC0 == 0x80 {
                    i += 1;
                }
            }
        }
        if k < 8 {
            raw[k] = c;
            k += 1;
        } else {
            lossy = true;
        }
        i += 1;
    }
    if k == 0 {
        raw[0] = b'_';
        lossy = true;
    }
    if let Some(d) = dot {
        k = 8;
        let mut i = d + 1;
        while i < name.len() {
            let mut c = name[i];
            if c == b' ' {
                lossy = true;
                i += 1;
                continue;
            }
            if c.is_ascii_lowercase() {
                c -= 32;
            } else if !(c.is_ascii_uppercase() || c.is_ascii_digit() || in_ok(c)) {
                let orig = name[i];
                c = b'_';
                lossy = true;
                if orig >= 0x80 {
                    while i + 1 < name.len() && name[i + 1] & 0xC0 == 0x80 {
                        i += 1;
                    }
                }
            }
            if k < 11 {
                raw[k] = c;
                k += 1;
            } else {
                lossy = true;
            }
            i += 1;
        }
    }
    lossy
}

/// 8.3 이름 11 바이트 → "NAME.EXT" (out 에 쓰고 길이)
fn n83_str(n: &[u8; 11], out: &mut [u8; 13]) -> usize {
    let mut k = 0;
    for &c in n.iter().take(8) {
        if c == b' ' {
            break;
        }
        out[k] = c;
        k += 1;
    }
    if n[8] != b' ' {
        out[k] = b'.';
        k += 1;
        for &c in &n[8..11] {
            if c == b' ' {
                break;
            }
            out[k] = c;
            k += 1;
        }
    }
    k
}

// ---------------- VFAT 긴 이름 ----------------

/// UTF-8 → UTF-16 (BMP 밖은 대리쌍). 잘못된 바이트는 '?'. 단위 수 (max 까지)
fn u8_to_u16(s: &[u8], o: &mut [u16], max: usize) -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < s.len() && s[i] != 0 && n < max {
        let mut c = u32::from(s[i]);
        let mut len = 1usize;
        let mut ok = true;
        if c < 0x80 {
            len = 1;
        } else if (0xC2..0xE0).contains(&c) {
            c &= 0x1F;
            len = 2;
        } else if c & 0xF0 == 0xE0 {
            c &= 0x0F;
            len = 3;
        } else if (0xF0..=0xF4).contains(&c) {
            c &= 0x07;
            len = 4;
        } else {
            ok = false;
        }
        let mut j = 1;
        while ok && j < len {
            match s.get(i + j) {
                Some(&b) if b & 0xC0 == 0x80 => c = c << 6 | u32::from(b & 0x3F),
                _ => ok = false,
            }
            j += 1;
        }
        if !ok {
            o[n] = u16::from(b'?');
            n += 1;
            i += 1;
            continue;
        }
        i += len;
        if c >= 0x10000 {
            if n + 2 > max {
                break;
            }
            c -= 0x10000;
            o[n] = (0xD800 | (c >> 10)) as u16;
            o[n + 1] = (0xDC00 | (c & 0x3FF)) as u16;
            n += 2;
        } else if (0xD800..=0xDFFF).contains(&c) {
            o[n] = u16::from(b'?');
            n += 1;
        } else {
            o[n] = c as u16;
            n += 1;
        }
    }
    n
}

/// UTF-16 → UTF-8 호스트 파일 이름. 못 쓰는 글자(`\ / : * ? " < > |` 제어문자)는 '_', 끝의 공백·점은 뺌. 길이 (0 = 쓸 수 없는 이름). out 끝에 NUL
fn u16_to_u8(u: &[u16], out: &mut [u8], max: usize) -> usize {
    let mut k = 0usize;
    let mut i = 0usize;
    while i < u.len() {
        let mut c = u32::from(u[i]);
        if (0xD800..0xDC00).contains(&c) && i + 1 < u.len() && (0xDC00..0xE000).contains(&u32::from(u[i + 1])) {
            c = 0x10000 + ((c - 0xD800) << 10) + (u32::from(u[i + 1]) - 0xDC00);
            i += 1;
        } else if (0xD800..0xE000).contains(&c) {
            c = u32::from(b'_');
        }
        if c < 0x20 || matches!(c as u8 as char, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && c < 0x80 {
            c = u32::from(b'_');
        }
        let len = if c < 0x80 {
            1
        } else if c < 0x800 {
            2
        } else if c < 0x10000 {
            3
        } else {
            4
        };
        if k + len > max - 1 {
            break;
        }
        match len {
            1 => {
                out[k] = c as u8;
                k += 1;
            }
            2 => {
                out[k] = (0xC0 | c >> 6) as u8;
                out[k + 1] = (0x80 | (c & 0x3F)) as u8;
                k += 2;
            }
            3 => {
                out[k] = (0xE0 | c >> 12) as u8;
                out[k + 1] = (0x80 | (c >> 6 & 0x3F)) as u8;
                out[k + 2] = (0x80 | (c & 0x3F)) as u8;
                k += 3;
            }
            _ => {
                out[k] = (0xF0 | c >> 18) as u8;
                out[k + 1] = (0x80 | (c >> 12 & 0x3F)) as u8;
                out[k + 2] = (0x80 | (c >> 6 & 0x3F)) as u8;
                out[k + 3] = (0x80 | (c & 0x3F)) as u8;
                k += 4;
            }
        }
        i += 1;
    }
    while k > 0 && (out[k - 1] == b' ' || out[k - 1] == b'.') {
        k -= 1;
    }
    out[k] = 0;
    k
}

/// 8.3 이름 11 바이트의 검사합 (rrca + add)
fn lfn_sum(n: &[u8]) -> u8 {
    let mut s = 0u8;
    for &c in n.iter().take(11) {
        s = ((s & 1) << 7).wrapping_add(s >> 1).wrapping_add(c);
    }
    s
}

const LFN_POS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

/// 조각 하나 (ord = 1.. , 마지막 = nl 이면 0x40 표시)
fn lfn_slot(e: &mut [u8], name: &[u8], n83: &[u8; 11], ord: usize, nl: usize) {
    let mut u = [0u16; LFN_MAXU + 2];
    let n = u8_to_u16(name, &mut u, LFN_MAXU);
    e[..32].fill(0);
    e[0] = (ord | if ord == nl { 0x40 } else { 0 }) as u8;
    e[11] = 0x0F;
    e[13] = lfn_sum(n83);
    for (i, &p) in LFN_POS.iter().enumerate() {
        let x = (ord - 1) * 13 + i;
        let ch = if x < n {
            u[x]
        } else if x == n {
            0x0000
        } else {
            0xFFFF
        };
        w16(&mut e[p..], u32::from(ch));
    }
}

fn dos1_boot_at(b: &mut [u8], drive0: u8, org: usize) {
    const CODE: [u8; 78] = [
        0xD0, // 1E RET NC
        0xED, 0x73, 0x5E, 0xC0, // 1F LD (C05Eh),SP
        0x36, 0x59, 0x23, 0x36, 0xC0, // 23 LD (HL),C059h
        0x31, 0x1F, 0xF5, // 28 LD SP,F51Fh
        0x1E, 0x00, 0x0E, 0x0E, 0xCD, 0x7D, 0xF3, // 2B LD E,드라이브 / LD C,0Eh / CALL F37Dh
        0x11, 0x60, 0xC0, 0x0E, 0x0F, 0xCD, 0x7D, 0xF3, // 32 FCB 열기
        0x3C, 0x28, 0x1C, // 3A INC A / JR Z,C059h
        0x11, 0x00, 0x01, 0x0E, 0x1A, 0xCD, 0x7D, 0xF3, // 3D DTA = 0100h
        0x21, 0x01, 0x00, 0x22, 0x6E, 0xC0, // 45 레코드 크기 1
        0x21, 0x00, 0x3F, 0x11, 0x60, 0xC0, 0x0E, 0x27, 0xCD, 0x7D, 0xF3, // 4B 3F00h 바이트 읽기
        0xC3, 0x00, 0x01, // 56 JP 0100h
        0xED, 0x7B, 0x5E, 0xC0, 0xC9, // 59 LD SP,(C05Eh) / RET
        0x00, 0x00, // 5E SP 저장
        0x00, b'M', b'S', b'X', b'D', b'O', b'S', b' ', b' ', b'S', b'Y', b'S', // 60 FCB
    ];
    let mut c = CODE;
    let len = c.len();
    // C000h 기준 절대 주소(되돌아갈 곳·SP 저장·FCB)는 옮긴 만큼 더함
    let sh = org as i32 - 0x1E;
    let mut i = 0usize;
    while i + 1 < len {
        if c[i + 1] == 0xC0 && matches!(c[i], 0x5E | 0x60 | 0x6E) && i > 0 && matches!(c[i - 1], 0x73 | 0x7B | 0x11 | 0x22) {
            c[i] = (i32::from(c[i]) + sh) as u8;
        }
        if c[i] == 0x59 && i > 0 && c[i - 1] == 0x36 && c[i + 1] == 0x23 {
            c[i] = (i32::from(c[i]) + sh) as u8;
        }
        i += 1;
    }
    c[0x2C - 0x1E] = drive0;
    b[org..0x1FE].fill(0);
    b[org..org + len].copy_from_slice(&c);
}

fn put_ent(e: &mut [u8], n83: &[u8], attr: u8, clus: u32, size: u32, date: u16, time: u16) {
    e[..32].fill(0);
    e[..11].copy_from_slice(&n83[..11]);
    e[11] = attr;
    w16(&mut e[22..], u32::from(time));
    let d = if date != 0 { date } else { (2026 - 1980) << 9 | 1 << 5 | 1 };
    w16(&mut e[24..], u32::from(d));
    w16(&mut e[26..], clus);
    w32(&mut e[28..], size);
}

/// 형식마다 MB 범위
pub fn vf_min_mb(kind: i32) -> u32 {
    if kind == VF_FAT16 {
        3
    } else {
        1
    }
}

pub fn vf_max_mb(kind: i32) -> u32 {
    if kind == VF_FAT16 {
        4095
    } else if kind == VF_FAT12 {
        32
    } else {
        15
    }
}

fn find_nul(b: &[u8]) -> usize {
    b.iter().position(|&x| x == 0).unwrap_or(b.len())
}

/// 마운트한 가상 하드 하나 (9.0.23 `Vf`)
pub struct Vf<'a> {
    a: VfArena<'a>,
    /// 호스트 폴더 경로 (예: `0:\VMFolder\NEXTORA`)
    root: [u8; 256],
    root_n: usize,
    /// 덮개 열쇠 (0~15)
    pub id: u32,
    /// VF_DOS1 / VF_FAT12 / VF_FAT16 (정해진 것)
    pub kind: i32,
    /// FAT12 DOS2 볼륨인데 MSXDOS.SYS+COMMAND.COM 도 있음 → DOS1 이 읽는 모양
    pub dos1geo: bool,
    pub part_start: u32,
    pub part_secs: u32,
    pub total: u32,
    pub spc: u32,
    pub fatsz: u32,
    pub root_ents: u32,
    pub root_secs: u32,
    pub first_fat: u32,
    pub first_root: u32,
    pub first_data: u32,
    pub nclus: u32,
    pub clb: u32,
    boot: [u8; 512],
    nfiles: usize,
    ndirs: usize,
    nstr: usize,
    pub lfn: bool,
    /// 마지막 sync 뒤 쓴 것이 있음
    pub dirty: bool,
    /// 섹터 쓰기를 받을 때마다 +1 (되풀이 감김) — 셸이 "마지막 쓰기에서 얼마나 지났나"(쉬는 중에만 USB 에 되쓰기)를 보는 데 쓴다
    pub wr_seq: u32,
    /// 폴더가 너무 커서 일부를 못 담음
    pub trunc: bool,
    /// 마운트 때 쓴 클러스터
    pub used_clus: u32,
    /// 폴더 전체가 차지할 클러스터 (마운트가 "full" 로 실패해도 채워짐)
    pub need_clus: u32,
    mounted: bool,
    /// 진단(앱 기록): MSX 가 파일 맨 앞을 읽은 파일(= 열어 읽기 시작)과 되쓴 파일 — 파일 번호 + 1 (`(번호, 되씀)`, 0 = 빈칸), 가져가는 쪽이 비움
    log: core::cell::Cell<[(u16, bool); 8]>,
    log_n: core::cell::Cell<usize>,
}

/// 되쓰기 결과 (9.0.23 `vf_sync2` 의 반환 + `err`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VfSync {
    /// 다시 쓴·만든·지운 수
    pub written: u32,
    /// 마지막 오류 이유 ("entries"·"big"·"chain"·"files"·"names"·"write"), 없으면 빈 글
    pub err: &'static str,
    /// 시간 제한·읽기 대기로 멈춤 (`dirty` 가 남음 — 이어서 부르면 됨)
    pub partial: bool,
}

struct DIt {
    d: usize,
    stage: u8,
    j: usize,
    sub: i32,
}

impl<'a> Vf<'a> {
    pub fn new(a: VfArena<'a>) -> Self {
        Self {
            a,
            root: [0; 256],
            root_n: 0,
            id: 0,
            kind: 0,
            dos1geo: false,
            part_start: 0,
            part_secs: 0,
            total: 0,
            spc: 0,
            fatsz: 0,
            root_ents: 0,
            root_secs: 0,
            first_fat: 0,
            first_root: 0,
            first_data: 0,
            nclus: 0,
            clb: 0,
            boot: [0; 512],
            nfiles: 0,
            ndirs: 0,
            nstr: 0,
            lfn: false,
            dirty: false,
            wr_seq: 0,
            trunc: false,
            used_clus: 0,
            need_clus: 0,
            mounted: false,
            log: core::cell::Cell::new([(0, false); 8]),
            log_n: core::cell::Cell::new(0),
        }
    }

    pub fn is_mounted(&self) -> bool {
        self.mounted
    }

    /// 앱 기록에 파일 하나 (바로 앞과 같으면 안 넣음, 가득이면 버림)
    fn log_file(&self, f: usize, wrote: bool) {
        let e = (f as u16 + 1, wrote);
        let (mut l, n) = (self.log.get(), self.log_n.get());
        if n > 0 && l[n - 1] == e {
            return;
        }
        if n < l.len() {
            l[n] = e;
            self.log.set(l);
            self.log_n.set(n + 1);
        }
    }

    /// 앱 기록을 가져가고 비움: `cb(마운트 폴더 아래 경로, 크기, 되씀)` — 경로 구분은 역슬래시
    pub fn take_log(&mut self, mut cb: impl FnMut(&[u8], u32, bool)) {
        let mut p = Path::new();
        let l = self.log.get();
        for &(f, w) in &l[..self.log_n.get()] {
            let f = usize::from(f) - 1;
            if f >= self.nfiles {
                continue;
            }
            self.file_path(f, &mut p);
            let all = &p.b[..p.n];
            let rel = all.get(self.root_n..).unwrap_or(all);
            let rel = rel.strip_prefix(b"\\").unwrap_or(rel);
            cb(rel, self.a.files[f].size, w);
        }
        self.log_n.set(0);
    }

    pub fn nfiles(&self) -> usize {
        self.nfiles
    }

    pub fn ndirs(&self) -> usize {
        self.ndirs
    }

    fn is_fat16(&self) -> bool {
        self.kind == VF_FAT16
    }

    fn fat_get(&self, c: u32) -> u32 {
        if self.is_fat16() {
            return r16(&self.a.fat[c as usize * 2..]);
        }
        let o = (c * 3 / 2) as usize;
        let x = r16(&self.a.fat[o..]);
        if c & 1 != 0 {
            x >> 4
        } else {
            x & 0xFFF
        }
    }

    fn fat_set(&mut self, c: u32, val: u32) {
        if self.is_fat16() {
            w16(&mut self.a.fat[c as usize * 2..], val);
            return;
        }
        let o = (c * 3 / 2) as usize;
        if c & 1 != 0 {
            self.a.fat[o] = (self.a.fat[o] & 0x0F) | (val << 4) as u8;
            self.a.fat[o + 1] = (val >> 4) as u8;
        } else {
            self.a.fat[o] = val as u8;
            self.a.fat[o + 1] = (self.a.fat[o + 1] & 0xF0) | ((val >> 8) & 0x0F) as u8;
        }
    }

    fn fat_eoc(&self, x: u32) -> bool {
        if self.is_fat16() {
            x >= 0xFFF8
        } else {
            x >= 0xFF8
        }
    }

    fn eoc(&self) -> u32 {
        if self.is_fat16() {
            0xFFFF
        } else {
            0xFFF
        }
    }

    fn sadd(&mut self, s: &[u8]) -> u32 {
        let n = s.len() + 1;
        if self.nstr + n > self.a.strs.len() {
            return 0xFFFF_FFFF;
        }
        self.a.strs[self.nstr..self.nstr + s.len()].copy_from_slice(s);
        self.a.strs[self.nstr + s.len()] = 0;
        self.nstr += n;
        (self.nstr - n) as u32
    }

    fn host_name(&self, off: u32) -> &[u8] {
        let s = &self.a.strs[off as usize..];
        &s[..find_nul(s)]
    }

    fn dir_path(&self, d: usize, out: &mut Path) {
        if d == 0 {
            out.set(&self.root[..self.root_n]);
            return;
        }
        self.dir_path(self.a.dirs[d].parent as usize, out);
        out.cat(b"\\");
        out.cat(self.host_name(self.a.dirs[d].host));
    }

    fn file_path(&self, f: usize, out: &mut Path) {
        self.dir_path(self.a.files[f].parent as usize, out);
        out.cat(b"\\");
        out.cat(self.host_name(self.a.files[f].host));
    }

    fn n83_used(&self, parent: usize, n: &[u8; 11]) -> bool {
        for i in 0..self.nfiles {
            let f = &self.a.files[i];
            if f.alive && f.parent as usize == parent && f.n83 == *n {
                return true;
            }
        }
        for i in 1..self.ndirs {
            let d = &self.a.dirs[i];
            if d.alive && d.parent as usize == parent && d.n83 == *n {
                return true;
            }
        }
        false
    }

    /// 호스트 이름 → 같은 디렉터리 안에서 겹치지 않는 8.3 이름 (안 맞으면 NAME~1.EXT)
    fn make_n83(&self, parent: usize, name: &[u8], n: &mut [u8; 11]) {
        let lossy = mf_make83(name, n);
        if !lossy && !self.n83_used(parent, n) {
            return;
        }
        let base = *n;
        for k in 1..1000u32 {
            let mut t = [0u8; 8];
            let mut tl = 0;
            t[tl] = b'~';
            tl += 1;
            if k >= 100 {
                t[tl] = b'0' + (k / 100) as u8;
                tl += 1;
            }
            if k >= 10 {
                t[tl] = b'0' + (k / 10 % 10) as u8;
                tl += 1;
            }
            t[tl] = b'0' + (k % 10) as u8;
            tl += 1;
            let mut bl = 0;
            while bl < 8 && base[bl] != b' ' {
                bl += 1;
            }
            if bl > 8 - tl {
                bl = 8 - tl;
            }
            *n = base;
            n[..8].fill(b' ');
            n[..bl].copy_from_slice(&base[..bl]);
            n[bl..bl + tl].copy_from_slice(&t[..tl]);
            if !self.n83_used(parent, n) {
                return;
            }
        }
    }

    /// 이 호스트 이름이 8.3 이름과 글자 그대로 같지 않으면 필요한 조각 수, 같으면 0
    fn lfn_need(&self, name: &[u8], n83: &[u8; 11]) -> u8 {
        if !self.lfn {
            return 0;
        }
        let mut t = [0u8; 13];
        let tl = n83_str(n83, &mut t);
        if &t[..tl] == name {
            return 0;
        }
        let mut u = [0u16; LFN_MAXU + 2];
        let n = u8_to_u16(name, &mut u, LFN_MAXU);
        if n != 0 {
            ((n + 12) / 13) as u8
        } else {
            0
        }
    }

    fn geom(&mut self, mb: u32) -> bool {
        if mb < vf_min_mb(self.kind) || mb > vf_max_mb(self.kind) {
            return false;
        }
        self.total = mb * 2048;
        self.part_start = 1;
        self.part_secs = self.total - 1;
        let d1 = self.kind == VF_DOS1 || self.dos1geo;
        self.root_ents = if d1 { 112 } else { 512 };
        self.root_secs = self.root_ents * 32 / 512;
        let f16 = self.is_fat16();
        let part = self.part_secs;
        let mut spc = 1u32;
        let mut fatsz = 1u32;
        let mut cl = 0u32;
        while spc <= 128 {
            let c = part / spc;
            fatsz = if f16 { (c * 2 + 4 + 511) / 512 } else { ((c * 3).div_ceil(2) + 3 + 511) / 512 };
            // (c*3+1)/2 와 같음
            if part < 1 + 2 * fatsz + self.root_secs + spc {
                spc <<= 1;
                continue;
            }
            cl = (part - 1 - 2 * fatsz - self.root_secs) / spc;
            if d1 {
                if cl <= 1022 && fatsz <= 3 {
                    break;
                }
            } else if (f16 && cl < 65525) || (!f16 && cl < 4085) {
                break;
            }
            spc <<= 1;
        }
        if spc > 128 || cl == 0 {
            return false;
        }
        if d1 && spc > DOS1_MAX_SPC {
            return false;
        }
        if f16 && cl < 4085 {
            return false;
        }
        if !f16 {
            fatsz = ((cl + 2) * 3 / 2 + 1 + 511) / 512; // 실제 클러스터 수로 다시
        } else {
            fatsz = ((cl + 2) * 2 + 511) / 512;
        }
        self.spc = spc;
        self.fatsz = fatsz;
        self.nclus = cl;
        self.clb = spc * 512;
        self.first_fat = self.part_start + 1;
        self.first_root = self.first_fat + 2 * fatsz;
        self.first_data = self.first_root + self.root_secs;
        if self.first_data + cl * spc > self.total {
            self.nclus = (self.total - self.first_data) / spc;
        }
        true
    }

    fn make_boot(&mut self, label: &[u8; 12]) {
        let f16 = self.is_fat16();
        let (kind, dos1geo, spc, fatsz, root_ents, part_secs, part_start, id) = (self.kind, self.dos1geo, self.spc, self.fatsz, self.root_ents, self.part_secs, self.part_start, self.id);
        let b = &mut self.boot;
        b.fill(0);
        b[0] = 0xEB;
        b[1] = if f16 { 0x3C } else { 0xFE };
        b[2] = 0x90;
        let oem: &[u8; 8] = if kind == VF_DOS1 {
            b"X86MSX  "
        } else if f16 {
            b"NEXTOR20"
        } else {
            b"MSXDOS20"
        };
        b[3..11].copy_from_slice(oem);
        w16(&mut b[0x0B..], 512);
        b[0x0D] = spc as u8;
        w16(&mut b[0x0E..], 1);
        b[0x10] = 2;
        w16(&mut b[0x11..], root_ents);
        if part_secs < 65536 {
            w16(&mut b[0x13..], part_secs);
        } else {
            w32(&mut b[0x20..], part_secs);
        }
        b[0x15] = 0xF8;
        w16(&mut b[0x16..], fatsz);
        w16(&mut b[0x18..], 32);
        w16(&mut b[0x1A..], 16);
        if f16 {
            w32(&mut b[0x1C..], part_start);
            b[0x24] = 0x80;
            b[0x26] = 0x29;
            w32(&mut b[0x27..], 0x5838_4D53u32.wrapping_add(id));
            for i in 0..11 {
                b[0x2B + i] = if label[i] != 0 { label[i] } else { b' ' };
            }
            b[0x36..0x3E].copy_from_slice(b"FAT16   ");
            b[0x3E] = 0xC9;
        } else if kind == VF_FAT12 {
            // MSX-DOS2 모양 (dskimg.c 와 같음)
            w16(&mut b[0x1C..], part_start);
            b[0x1E] = 0x18;
            b[0x1F] = 0x1E;
            b[0x20..0x26].copy_from_slice(b"VOL_ID");
            b[0x26] = 0;
            w32(&mut b[0x27..], 0x5838_4D53u32.wrapping_add(id));
            b[0x3E] = 0xC9;
            if dos1geo {
                dos1_boot_at(b, 0, 0x3E); // Nextor 가 DOS1 모드로 떨어지면 MSXDOS.SYS 로 부팅
            }
        } else {
            // MSX-DOS1 모양
            w16(&mut b[0x1C..], part_start);
            dos1_boot_at(b, 0, 0x1E);
        }
        b[510] = 0x55;
        b[511] = 0xAA;
    }

    // ---- 디렉터리 항목 꺼내기 ----
    /// 돌려주는 값: 0 = 끝, 1 = "."·"..", 2 + j = 하위 디렉터리 j, 10000 + j = 파일 j, -1 = 긴 이름 조각
    fn dit_next(&self, it: &mut DIt, e: &mut [u8]) -> i32 {
        loop {
            if it.stage == 0 {
                if it.d > 0 && it.j < 2 {
                    let mut n = [b' '; 11];
                    n[0] = b'.';
                    if it.j != 0 {
                        n[1] = b'.';
                    }
                    put_ent(e, &n, 0x10, 0, 0, 0, 0);
                    it.j += 1;
                    return 1;
                }
                it.stage = 1;
                it.j = 1;
                it.sub = -1;
            }
            if it.stage == 1 {
                if it.sub < 0 {
                    while it.j < self.ndirs && !(self.a.dirs[it.j].alive && self.a.dirs[it.j].parent as usize == it.d) {
                        it.j += 1;
                    }
                    if it.j >= self.ndirs {
                        it.stage = 2;
                        it.j = 0;
                        it.sub = -1;
                        continue;
                    }
                    it.sub = i32::from(self.a.dirs[it.j].nl);
                }
                let q = &self.a.dirs[it.j];
                if it.sub > 0 {
                    lfn_slot(e, self.host_name(q.host), &q.n83, it.sub as usize, q.nl as usize);
                    it.sub -= 1;
                    return -1;
                }
                put_ent(e, &q.n83, 0x10, 0, 0, 0, 0);
                it.sub = -1;
                let r = 2 + it.j as i32;
                it.j += 1;
                return r;
            }
            if it.stage == 2 {
                if it.sub < 0 {
                    while it.j < self.nfiles && !(self.a.files[it.j].alive && self.a.files[it.j].parent as usize == it.d) {
                        it.j += 1;
                    }
                    if it.j >= self.nfiles {
                        it.stage = 3;
                        continue;
                    }
                    it.sub = i32::from(self.a.files[it.j].nl);
                }
                let q = &self.a.files[it.j];
                if it.sub > 0 {
                    lfn_slot(e, self.host_name(q.host), &q.n83, it.sub as usize, q.nl as usize);
                    it.sub -= 1;
                    return -1;
                }
                put_ent(e, &q.n83, 0x20, 0, q.size, q.date, q.time);
                it.sub = -1;
                let r = 10000 + it.j as i32;
                it.j += 1;
                return r;
            }
            return 0;
        }
    }

    fn count_slots(&self, dcnt: &mut [u32]) {
        for x in dcnt.iter_mut().take(VF_MAX_DIRS) {
            *x = 0;
        }
        for j in 1..self.ndirs {
            if self.a.dirs[j].alive {
                dcnt[self.a.dirs[j].parent as usize] += 1 + u32::from(self.a.dirs[j].nl);
            }
        }
        for j in 0..self.nfiles {
            if self.a.files[j].alive {
                dcnt[self.a.files[j].parent as usize] += 1 + u32::from(self.a.files[j].nl);
            }
        }
    }

    /// 칸 수가 한도를 넘는 디렉터리는 뒤쪽 항목부터 긴 이름 조각을 뺌
    fn lfn_trim(&mut self, dcnt: &mut [u32]) {
        for d in 0..self.ndirs {
            let lim = if d == 0 { self.root_ents - 1 } else { 65536 - 2 };
            if dcnt[d] <= lim {
                continue;
            }
            let mut j = self.nfiles;
            while j > 0 && dcnt[d] > lim {
                j -= 1;
                if self.a.files[j].parent as usize == d && self.a.files[j].nl != 0 {
                    dcnt[d] -= u32::from(self.a.files[j].nl);
                    self.a.files[j].nl = 0;
                }
            }
            let mut j = self.ndirs;
            while j > 1 && dcnt[d] > lim {
                j -= 1;
                if self.a.dirs[j].parent as usize == d && self.a.dirs[j].nl != 0 {
                    dcnt[d] -= u32::from(self.a.dirs[j].nl);
                    self.a.dirs[j].nl = 0;
                }
            }
        }
    }

    fn clusters_needed(&self, dcnt: &[u32]) -> u32 {
        let mut total = 0u32;
        for d in 1..self.ndirs {
            total += ((2 + dcnt[d]) * 32).div_ceil(self.clb);
        }
        for f in 0..self.nfiles {
            total += self.a.files[f].size.div_ceil(self.clb);
        }
        total
    }

    /// 폴더 전체가 이 형식에서 차지할 MB (올림). 설정 용량과 견줘 모자란 만큼을 안내
    pub fn need_mb(&self) -> u32 {
        (((u64::from(self.need_clus) * u64::from(self.clb)) + (1 << 20) - 1) >> 20) as u32
    }

    /// 폴더 `root` 를 `size_mb` MB 하드로 마운트. `lfn` = VFAT 긴 이름 조각을 만듦 (DOS1 형식·DOS1 모양에서는 늘 안 만듦).
    /// 실패하면 이유 글("size"·"folder"·"root"·"full"·"memory")
    #[allow(clippy::too_many_arguments)]
    pub fn mount(&mut self, pool: &mut VfPool, host: &mut dyn VfHost, w: &mut VfWork, root: &[u8], size_mb: u32, kind: i32, id: u32, lfn: bool) -> Result<(), &'static str> {
        // 9.0.23 은 memset(v, 0) — 큰 배열 쪽 포인터는 보존
        let a = core::mem::replace(
            &mut self.a,
            VfArena { fat: &mut [], rootd: &mut [], own: &mut [], cidx: &mut [], files: &mut [], dirs: &mut [], strs: &mut [] },
        );
        *self = Vf::new(a);
        self.root_n = root.len().min(255);
        self.root[..self.root_n].copy_from_slice(&root[..self.root_n]);
        self.id = id & 15;
        self.kind = if kind == VF_AUTO { vf_auto_kind(host, w, root, size_mb) } else { kind };
        let mut size_mb = size_mb;
        if self.kind == VF_FAT12 && size_mb <= vf_max_mb(VF_DOS1) {
            // 루트에 MSXDOS.SYS 와 COMMAND.COM 이 다 있으면 DOS1 모드 부팅도 되게
            let ln = host.list(root, &mut w.ents[..256]);
            let (mut a1, mut c1) = (false, false);
            for i in 0..ln.max(0) as usize {
                let e = &w.ents[i];
                let mut r = [0u8; 11];
                if e.is_dir || mf_make83(e.name_bytes(), &mut r) {
                    continue;
                }
                if &r == b"MSXDOS  SYS" {
                    a1 = true;
                }
                if &r == b"COMMAND COM" {
                    c1 = true;
                }
            }
            self.dos1geo = a1 && c1;
        }
        self.lfn = lfn && self.kind != VF_DOS1 && !self.dos1geo;
        if size_mb > vf_max_mb(self.kind) {
            size_mb = vf_max_mb(self.kind);
        }
        if size_mb < vf_min_mb(self.kind) {
            size_mb = vf_min_mb(self.kind);
        }
        if !self.geom(size_mb) {
            return Err("size");
        }
        if self.a.fat.len() < 256 * 512 || self.a.rootd.len() < 512 * 32 || self.a.own.len() < 65536 || self.a.cidx.len() < 65536 || self.a.files.len() < VF_MAX_FILES || self.a.dirs.len() < VF_MAX_DIRS {
            return Err("memory");
        }
        let fs = self.fatsz as usize * 512;
        self.a.fat[..fs].fill(0);
        let rs = self.root_secs as usize * 512;
        self.a.rootd[..rs].fill(0);
        self.a.own[..65536].fill(0);
        self.a.cidx[..65536].fill(0);
        self.nstr = 1;
        self.a.strs[0] = 0;
        // 폴더 훑기 (넓이 우선): dirs[0] = 루트
        self.ndirs = 1;
        self.a.dirs[0] = VfDir { parent: 0, n83: [0; 11], alive: true, nl: 0, host: 0 };
        let emax = w.ents.len().min(VF_ENTS);
        let mut path = Path::new();
        let mut d = 0usize;
        while d < self.ndirs {
            self.dir_path(d, &mut path);
            let n = host.list(path.as_bytes(), &mut w.ents[..emax]);
            if n >= emax as i32 {
                self.trunc = true;
            }
            if n < 0 {
                if d == 0 {
                    return Err("folder");
                }
                d += 1;
                continue;
            }
            for pass in 0..2 {
                // 디렉터리 먼저
                for i in 0..n as usize {
                    let e = w.ents[i];
                    let nm = e.name_bytes();
                    if nm.is_empty() || nm[0] == b'.' || e.is_dir != (pass == 0) {
                        continue;
                    }
                    if pass == 0 {
                        if self.ndirs >= VF_MAX_DIRS {
                            self.trunc = true;
                            continue;
                        }
                        let host_off = self.sadd(nm);
                        if host_off == 0xFFFF_FFFF {
                            continue;
                        }
                        let mut n83 = [0u8; 11];
                        self.make_n83(d, nm, &mut n83);
                        let nl = self.lfn_need(nm, &n83);
                        let nd = self.ndirs;
                        self.a.dirs[nd] = VfDir { parent: d as u16, n83, alive: true, nl, host: host_off };
                        self.ndirs += 1;
                    } else {
                        if self.nfiles >= VF_MAX_FILES {
                            self.trunc = true;
                            continue;
                        }
                        let host_off = self.sadd(nm);
                        if host_off == 0xFFFF_FFFF {
                            continue;
                        }
                        let mut n83 = [0u8; 11];
                        self.make_n83(d, nm, &mut n83);
                        let nl = self.lfn_need(nm, &n83);
                        let nf = self.nfiles;
                        self.a.files[nf] = VfFile { parent: d as u16, n83, alive: true, seen: false, nl, size: e.size, date: e.date, time: e.time, host: host_off };
                        self.nfiles += 1;
                    }
                }
            }
            d += 1;
        }
        // 긴 이름 조각까지 센 칸 수. 루트가 모자라면 뒤쪽 항목의 조각부터 뺌
        {
            let dcnt = &mut *w.dcnt;
            self.count_slots(dcnt);
            self.lfn_trim(dcnt);
            self.need_clus = self.clusters_needed(dcnt);
            if 1 + dcnt[0] > self.root_ents {
                return Err("root");
            }
        }
        // 클러스터 배치: 디렉터리 → 파일 (이어서)
        let mut next = 2u32;
        let last = self.nclus + 2;
        let f0 = if self.is_fat16() { 0xFFF8 } else { 0xFF8 };
        self.fat_set(0, f0);
        let e0 = self.eoc();
        self.fat_set(1, e0);
        for d in 1..self.ndirs {
            let nc = ((2 + w.dcnt[d]) * 32).div_ceil(self.clb);
            if next + nc > last {
                return Err("full");
            }
            w.dfirst[d] = next as u16;
            for k in 0..nc {
                let v = if k + 1 < nc { next + k + 1 } else { e0 };
                self.fat_set(next + k, v);
            }
            next += nc;
        }
        for f in 0..self.nfiles {
            let nc = self.a.files[f].size.div_ceil(self.clb);
            w.ffirst[f] = 0;
            if nc == 0 {
                continue;
            }
            if next + nc > last || nc > 65535 {
                return Err("full");
            }
            w.ffirst[f] = next as u16;
            for k in 0..nc {
                let v = if k + 1 < nc { next + k + 1 } else { e0 };
                self.fat_set(next + k, v);
                self.a.own[(next + k) as usize] = (f + 1) as u16;
                self.a.cidx[(next + k) as usize] = k as u16;
            }
            next += nc;
        }
        self.used_clus = next - 2;
        // 볼륨 이름 = 폴더 이름
        let mut label = [b' '; 12];
        label[11] = 0;
        {
            let mut nm = &self.root[..self.root_n];
            for (i, &c) in self.root[..self.root_n].iter().enumerate() {
                if c == b'\\' || c == b'/' || c == b':' {
                    nm = &self.root[i + 1..self.root_n];
                }
            }
            for (i, &c) in nm.iter().take(11).enumerate() {
                label[i] = if c.is_ascii_lowercase() { c - 32 } else { c };
            }
        }
        self.make_boot(&label);
        // 루트 디렉터리
        {
            let mut ro = 0usize;
            let mut e = [0u8; 32];
            let mut tmp = [0u8; 32];
            put_ent(&mut tmp, &label[..11], 0x08, 0, 0, 0, 0);
            self.a.rootd[ro..ro + 32].copy_from_slice(&tmp);
            ro += 32;
            let mut rit = DIt { d: 0, stage: 0, j: 0, sub: -1 };
            loop {
                let wv = self.dit_next(&mut rit, &mut e);
                if wv == 0 {
                    break;
                }
                if wv >= 10000 {
                    w16(&mut e[26..], u32::from(w.ffirst[(wv - 10000) as usize]));
                } else if wv >= 2 {
                    w16(&mut e[26..], u32::from(w.dfirst[(wv - 2) as usize]));
                }
                self.a.rootd[ro..ro + 32].copy_from_slice(&e);
                ro += 32;
            }
        }
        // 하위 디렉터리 내용 → 덮개
        let mut sec = [0u8; 512];
        for d in 1..self.ndirs {
            let mut c = u32::from(w.dfirst[d]);
            let mut idx = 0u32;
            let mut it = DIt { d, stage: 0, j: 0, sub: -1 };
            let mut fin = false;
            while c >= 2 && c < last {
                for s in 0..self.spc {
                    sec.fill(0);
                    for k in 0..16usize {
                        let e = &mut sec[k * 32..k * 32 + 32];
                        let wv = if fin { 0 } else { self.dit_next(&mut it, e) };
                        if wv == 0 {
                            fin = true;
                            idx += 1;
                            continue;
                        }
                        if wv < 0 {
                            idx += 1;
                            continue;
                        }
                        if wv == 1 {
                            let v = if idx == 0 {
                                u32::from(w.dfirst[d])
                            } else if self.a.dirs[d].parent != 0 {
                                u32::from(w.dfirst[self.a.dirs[d].parent as usize])
                            } else {
                                0
                            };
                            w16(&mut e[26..], v);
                        } else if wv >= 10000 {
                            w16(&mut e[26..], u32::from(w.ffirst[(wv - 10000) as usize]));
                        } else {
                            w16(&mut e[26..], u32::from(w.dfirst[(wv - 2) as usize]));
                        }
                        idx += 1;
                    }
                    // 전부 0 인 섹터(폴더 끝 뒤 빈 칸)는 덮개에 넣지 않는다 — 덮개에 없는 폴더 섹터는 읽으면 0 이다.
                    // 큰 용량(클러스터 64 KB)에서 폴더마다 빈 섹터 128 개를 넣으면 폴더 백여 개로 덮개(8 MB)가 차 마운트가 실패했다
                    if sec.iter().any(|&b| b != 0) {
                        let key = self.pkey(self.first_data + (c - 2) * self.spc + s);
                        if !pool.put(key, &sec) {
                            return Err("memory");
                        }
                    }
                }
                let nx = self.fat_get(c);
                if self.fat_eoc(nx) {
                    break;
                }
                c = nx;
            }
        }
        self.mounted = true;
        Ok(())
    }

    fn pkey(&self, lba: u32) -> u32 {
        self.id << 24 | lba
    }

    /// 덮개에서 이 볼륨 것을 버림 (먼저 `sync`)
    pub fn unmount(&mut self, pool: &mut VfPool) {
        if !self.mounted {
            return;
        }
        pool.unmount_id(self.id);
        self.mounted = false;
    }

    fn make_mbr(&self, b: &mut [u8]) {
        b[..512].fill(0);
        let e = &mut b[446..462];
        e[0] = 0x80; // 부팅 파티션
        e[1] = 0xFE;
        e[2] = 0xFF;
        e[3] = 0xFF;
        e[4] = if self.is_fat16() {
            if self.part_secs >= 65536 {
                0x06
            } else {
                0x04
            }
        } else {
            0x01
        };
        e[5] = 0xFE;
        e[6] = 0xFF;
        e[7] = 0xFF;
        w32(&mut e[8..], self.part_start);
        w32(&mut e[12..], self.part_secs);
        b[510] = 0x55;
        b[511] = 0xAA;
    }

    /// 섹터 하나 읽기
    pub fn read(&self, pool: &VfPool, host: &mut dyn VfHost, lba: u32, buf: &mut [u8; 512]) -> Result<(), VfErr> {
        if !self.mounted || lba >= self.total {
            return Err(VfErr::Fail);
        }
        if lba == 0 {
            self.make_mbr(buf);
            return Ok(());
        }
        if lba < self.part_start {
            buf.fill(0);
            return Ok(());
        }
        if lba == self.part_start {
            buf.copy_from_slice(&self.boot);
            return Ok(());
        }
        if lba < self.first_fat {
            buf.fill(0);
            return Ok(());
        }
        if lba < self.first_root {
            let o = ((lba - self.first_fat) % self.fatsz) as usize * 512;
            buf.copy_from_slice(&self.a.fat[o..o + 512]);
            return Ok(());
        }
        if lba < self.first_data {
            let o = (lba - self.first_root) as usize * 512;
            buf.copy_from_slice(&self.a.rootd[o..o + 512]);
            return Ok(());
        }
        let s = pool.find(self.pkey(lba));
        if s >= 0 {
            buf.copy_from_slice(&pool.pd[s as usize * 512..s as usize * 512 + 512]);
            return Ok(());
        }
        let rel = lba - self.first_data;
        let c = rel / self.spc + 2;
        buf.fill(0);
        if c < self.nclus + 2 && self.a.own[c as usize] != 0 {
            let f = self.a.own[c as usize] as usize - 1;
            let off = u32::from(self.a.cidx[c as usize]) * self.clb + (rel % self.spc) * 512;
            if off < self.a.files[f].size {
                let n = (self.a.files[f].size - off).min(512) as usize;
                let mut p = Path::new();
                self.file_path(f, &mut p);
                match host.read_at(p.as_bytes(), off, &mut buf[..n]) {
                    VfIo::Ok => {}
                    VfIo::Fail => return Err(VfErr::Fail),
                    VfIo::Pending => return Err(VfErr::Pending),
                }
                if off == 0 {
                    self.log_file(f, false);
                }
                // 3.8.0 (A-1): MSX-DOS 1.03 의 MSXDOS.SYS 는 시작하자마자 스택을 9000h 에 둠 — 한글 MSX 에서 멈춰서
                // MSX 가 읽는 내용에서만 LD SP,9000h 를 C200h 로 (호스트 파일은 그대로)
                if off == 0 && n > 0x13A && self.kind == VF_DOS1 && self.a.files[f].parent == 0 && self.a.files[f].n83 == *b"MSXDOS  SYS" && buf[0] == 0xC3 && buf[0x138] == 0x31 && buf[0x139] == 0x00 && buf[0x13A] == 0x90 {
                    buf[0x13A] = 0xC2;
                }
            }
        }
        Ok(())
    }

    /// 섹터 하나 쓰기. 덮개가 가득이면 실패
    pub fn write(&mut self, pool: &mut VfPool, lba: u32, buf: &[u8; 512]) -> Result<(), VfErr> {
        if !self.mounted || lba >= self.total {
            return Err(VfErr::Fail);
        }
        self.dirty = true;
        self.wr_seq = self.wr_seq.wrapping_add(1);
        if lba < self.part_start {
            return Ok(()); // MBR 은 바꾸지 않음 (FDISK 막음)
        }
        if lba == self.part_start {
            self.boot.copy_from_slice(buf);
            return Ok(());
        }
        if lba < self.first_fat {
            return Ok(());
        }
        if lba < self.first_root {
            let o = ((lba - self.first_fat) % self.fatsz) as usize * 512;
            self.a.fat[o..o + 512].copy_from_slice(buf);
            return Ok(());
        }
        if lba < self.first_data {
            let o = (lba - self.first_root) as usize * 512;
            self.a.rootd[o..o + 512].copy_from_slice(buf);
            return Ok(());
        }
        if pool.put(self.pkey(lba), buf) {
            Ok(())
        } else {
            Err(VfErr::Fail)
        }
    }

    fn cluster_clean(&self, pool: &VfPool, c: u32) -> bool {
        for s in 0..self.spc {
            if pool.find(self.pkey(self.first_data + (c - 2) * self.spc + s)) >= 0 {
                return false;
            }
        }
        true
    }

    /// 바뀐 것을 호스트에 반영 (시간 제한 없음)
    pub fn sync(&mut self, pool: &mut VfPool, host: &mut dyn VfHost, w: &mut VfWork, tmp: &mut [u8]) -> VfSync {
        self.sync2(pool, host, w, tmp, 0)
    }

    /// `budget_ms > 0` 이면 호스트 일을 하나 끝낼 때마다 시간을 보고, 넘으면 멈춤 (`dirty` 를 남겨 다음에 이어서). 최소 한 가지는 함
    pub fn sync2(&mut self, pool: &mut VfPool, host: &mut dyn VfHost, w: &mut VfWork, tmp: &mut [u8], budget_ms: u32) -> VfSync {
        let t0 = if budget_ms != 0 { host.now_ms().unwrap_or(0) } else { 0 };
        let mut res = VfSync { written: 0, err: "", partial: false };
        if !self.mounted || !self.dirty {
            return res;
        }
        // 1. 지금 디렉터리 나무 읽기 (항목 0 = 루트)
        let mut nn = 1usize;
        w.ne[0] = NewEnt::ZERO;
        w.ne_host[0] = 0;
        let mut ne_pn = 0usize;
        let mut sec = [0u8; 512];
        let mut d = 0usize;
        while d < nn {
            if d != 0 && w.ne[d].attr & 0x10 == 0 {
                d += 1;
                continue;
            }
            let mut c = if d != 0 { w.ne[d].clus } else { 0 };
            let mut guard = 0u32;
            let secs = if d != 0 { 0 } else { self.root_secs };
            let mut lu = [0u16; 20 * 13 + 1];
            let mut lnl = 0usize;
            let mut lexp = 0usize;
            let mut lck = 0u8;
            let mut k = 0u32;
            loop {
                let lba;
                if d == 0 {
                    if k >= secs {
                        break;
                    }
                    lba = self.first_root + k;
                } else {
                    if c < 2 || c >= self.nclus + 2 || guard > 65536 {
                        if c != 0 || k == 0 {
                            res.err = "chain"; // 폴더를 끝까지 못 봄: 못 본 파일을 "없어짐"으로 지우면 안 된다
                        }
                        break;
                    }
                    guard += 1;
                    lba = self.first_data + (c - 2) * self.spc + k % self.spc;
                    if k % self.spc == self.spc - 1 {
                        let nx = self.fat_get(c);
                        c = if self.fat_eoc(nx) { 0 } else { nx };
                    }
                }
                match self.read(pool, host, lba, &mut sec) {
                    Ok(()) => {}
                    Err(VfErr::Pending) => {
                        res.partial = true;
                        return self.sync_partial(pool, res);
                    }
                    Err(VfErr::Fail) => {
                        res.err = "read"; // 못 본 항목이 있다: 아래에서 지우지 않는다
                        break;
                    }
                }
                let mut end = false;
                for i in 0..16usize {
                    let e = &sec[i * 32..i * 32 + 32];
                    if e[0] == 0 {
                        end = true;
                        break;
                    }
                    if e[0] != 0xE5 && e[11] == 0x0F {
                        // 긴 이름 조각
                        let ord = (e[0] & 0x3F) as usize;
                        if e[0] & 0x40 != 0 {
                            lnl = ord;
                            lexp = ord;
                            lck = e[13];
                        }
                        if lexp != 0 && ord == lexp && (1..=20).contains(&ord) && e[13] == lck && !(e[0] & 0x40 != 0 && ord != lnl) {
                            for (x, &p) in LFN_POS.iter().enumerate() {
                                lu[(ord - 1) * 13 + x] = r16(&e[p..]) as u16;
                            }
                            lexp -= 1;
                        } else {
                            lexp = 0;
                            lnl = 0;
                        }
                        continue;
                    }
                    let have_l = lnl > 0 && lexp == 0;
                    let gl = lnl;
                    lnl = 0;
                    lexp = 0;
                    if e[0] == 0xE5 || e[0] == b'.' || e[11] & 0x08 != 0 {
                        continue;
                    }
                    if nn >= NE_MAX.min(w.ne.len()) {
                        res.err = "entries";
                        break;
                    }
                    let mut q = NewEnt { parent: d as u16, n83: [0; 11], attr: e[11], clus: r16(&e[26..]), size: r32(&e[28..]), lfn: 0 };
                    q.n83.copy_from_slice(&e[..11]);
                    if have_l && lfn_sum(e) == lck {
                        let ul = gl * 13;
                        let mut z = 0usize;
                        while z < ul && lu[z] != 0 {
                            z += 1; // 0000 끝, FFFF 채움은 끝 앞에서 이미 끊김
                        }
                        let mut nb = [0u8; LFN_MAXU * 4 + 1];
                        let bl = u16_to_u8(&lu[..z], &mut nb, 256);
                        if bl != 0 && ne_pn + bl < w.ne_pool.len() {
                            w.ne_pool[ne_pn..ne_pn + bl + 1].copy_from_slice(&nb[..bl + 1]);
                            q.lfn = ne_pn as u32 + 1;
                            ne_pn += bl + 1;
                        }
                    }
                    if q.n83[0] == 0x05 {
                        q.n83[0] = 0xE5;
                    }
                    w.ne[nn] = q;
                    nn += 1;
                }
                if end {
                    break;
                }
                k += 1;
            }
            d += 1;
        }
        // 2. 디렉터리 → 호스트 디렉터리 (없으면 만듦)
        let mut p = Path::new();
        let over = |host: &mut dyn VfHost| budget_ms != 0 && host.now_ms().is_some_and(|n| n.wrapping_sub(t0) >= budget_ms);
        for i in 1..nn {
            w.ne_host[i] = -1;
            if w.ne[i].attr & 0x10 == 0 {
                continue;
            }
            let hp = w.ne_host[w.ne[i].parent as usize];
            if hp < 0 {
                continue;
            }
            let mut f: i32 = -1;
            for j in 1..self.ndirs {
                if self.a.dirs[j].alive && self.a.dirs[j].parent as i32 == i32::from(hp) && self.a.dirs[j].n83 == w.ne[i].n83 {
                    f = j as i32;
                    break;
                }
            }
            if f < 0 && self.ndirs < VF_MAX_DIRS {
                let mut nm = [0u8; 13];
                let nl = n83_str(&w.ne[i].n83, &mut nm);
                let name_off = {
                    let ne_i = w.ne[i];
                    if ne_i.lfn != 0 {
                        let s = &w.ne_pool[ne_i.lfn as usize - 1..];
                        let n = find_nul(s);
                        self.sadd(&s[..n])
                    } else {
                        self.sadd(&nm[..nl])
                    }
                };
                if name_off != 0xFFFF_FFFF {
                    let nd = self.ndirs;
                    self.a.dirs[nd] = VfDir { parent: hp as u16, n83: w.ne[i].n83, alive: true, nl: 0, host: name_off };
                    f = nd as i32;
                    self.ndirs += 1;
                    self.dir_path(nd, &mut p);
                    if !host.mkdir(p.as_bytes()) {
                        // 못 만든 폴더를 만든 것으로 치면 다시 만들지 않아 그 안의 파일이 끝까지 실패한다
                        self.ndirs -= 1;
                        res.err = "write";
                        continue;
                    }
                    res.written += 1;
                    if over(host) {
                        res.partial = true;
                        return self.sync_partial(pool, res);
                    }
                }
            }
            if f < 0 {
                res.err = "dirs"; // 자리가 없어 못 만든 폴더: 그 안의 파일도 못 쓴다
            }
            w.ne_host[i] = f as i16;
        }
        // 3. 파일: 바뀐 것만 다시 씀
        for j in 0..self.nfiles {
            self.a.files[j].seen = false;
        }
        for i in 1..nn {
            if w.ne[i].attr & 0x10 != 0 {
                continue;
            }
            let hp = w.ne_host[w.ne[i].parent as usize];
            if hp < 0 {
                continue;
            }
            let mut f: i32 = -1;
            for j in 0..self.nfiles {
                if self.a.files[j].alive && self.a.files[j].parent as i32 == i32::from(hp) && self.a.files[j].n83 == w.ne[i].n83 {
                    f = j as i32;
                    break;
                }
            }
            let nc = w.ne[i].size.div_ceil(self.clb);
            let mut same = f >= 0 && self.a.files[f as usize].size == w.ne[i].size;
            if same {
                // 클러스터 줄이 그 파일 그대로이고 덮개에 쓴 것이 없음
                let mut c = w.ne[i].clus;
                let mut k = 0;
                while k < nc && same {
                    if c < 2 || c >= self.nclus + 2 || self.a.own[c as usize] as i32 != f + 1 || u32::from(self.a.cidx[c as usize]) != k || !self.cluster_clean(pool, c) {
                        same = false;
                    } else {
                        let nx = self.fat_get(c);
                        c = if self.fat_eoc(nx) { 0 } else { nx };
                    }
                    k += 1;
                }
            }
            if f >= 0 {
                self.a.files[f as usize].seen = true;
            }
            if same {
                continue;
            }
            let size = w.ne[i].size as usize;
            if size > tmp.len() {
                res.err = "big";
                continue;
            }
            // 내용 모으기
            let mut c = w.ne[i].clus;
            let mut got = 0usize;
            let mut bad = false;
            let mut pending = false;
            while got < size {
                if c < 2 || c >= self.nclus + 2 {
                    bad = true;
                    break;
                }
                let mut s = 0;
                while s < self.spc && got < size {
                    match self.read(pool, host, self.first_data + (c - 2) * self.spc + s, &mut sec) {
                        Ok(()) => {}
                        Err(VfErr::Pending) => {
                            pending = true;
                            bad = true;
                            break;
                        }
                        Err(VfErr::Fail) => {
                            bad = true;
                            break;
                        }
                    }
                    let n = (size - got).min(512);
                    tmp[got..got + n].copy_from_slice(&sec[..n]);
                    got += n;
                    s += 1;
                }
                if bad {
                    break;
                }
                let nx = self.fat_get(c);
                c = if self.fat_eoc(nx) { 0 } else { nx };
            }
            if pending {
                // 호스트 읽기가 아직 — 이미 한 일은 기록돼 있으니 다음에 이어서
                res.partial = true;
                return self.sync_partial(pool, res);
            }
            if bad {
                res.err = "chain";
                continue;
            }
            if f < 0 {
                // 새 파일: 호스트 이름 = 긴 이름 조각이 있으면 그 이름, 없으면 8.3 이름
                if self.nfiles >= VF_MAX_FILES {
                    res.err = "files";
                    continue;
                }
                let mut nm = [0u8; 13];
                let nl = n83_str(&w.ne[i].n83, &mut nm);
                let ne_i = w.ne[i];
                let name_off = if ne_i.lfn != 0 {
                    let s = &w.ne_pool[ne_i.lfn as usize - 1..];
                    let n = find_nul(s);
                    self.sadd(&s[..n])
                } else {
                    self.sadd(&nm[..nl])
                };
                if name_off == 0xFFFF_FFFF {
                    res.err = "names";
                    continue;
                }
                let nf = self.nfiles;
                self.a.files[nf] = VfFile { parent: hp as u16, n83: ne_i.n83, alive: true, seen: true, nl: 0, size: 0, date: 0, time: 0, host: name_off };
                f = nf as i32;
                self.nfiles += 1;
            }
            let fu = f as usize;
            // 이 USB 파일을 덮어쓰면 옛 내용이 사라진다: 다른 항목이 물려받아 쓰는 조각(이름을 바꾼 옛 파일 등)을 먼저 덮개로 옮겨 둔다
            match self.save_inherited(pool, host, fu, w.ne[i].clus) {
                Ok(()) => {}
                Err(VfErr::Pending) => {
                    res.partial = true;
                    return self.sync_partial(pool, res);
                }
                Err(VfErr::Fail) => {
                    res.err = "cover";
                    continue;
                }
            }
            self.file_path(fu, &mut p);
            // 쓰기가 끝났다는 답을 받은 뒤에만 덮개를 비운다 (아직이면 여기서 멈추고 다음 되쓰기 때 같은 내용으로 다시 물음 — 실패해도 자료를 잃지 않음)
            match host.write_nb(p.as_bytes(), &tmp[..size]) {
                Some(true) => {}
                Some(false) => {
                    res.err = "write";
                    continue;
                }
                None => {
                    res.partial = true;
                    return self.sync_partial(pool, res);
                }
            }
            res.written += 1;
            self.log_file(fu, true);
            self.a.files[fu].size = size as u32;
            for k in 2..self.nclus + 2 {
                if self.a.own[k as usize] as i32 == f + 1 {
                    self.a.own[k as usize] = 0;
                }
            }
            let mut c = w.ne[i].clus;
            let mut k = 0;
            while k < nc && c >= 2 && c < self.nclus + 2 {
                self.a.own[c as usize] = (f + 1) as u16;
                self.a.cidx[c as usize] = k as u16;
                for s in 0..self.spc {
                    let key = self.pkey(self.first_data + (c - 2) * self.spc + s);
                    pool.del(key);
                }
                let nx = self.fat_get(c);
                c = if self.fat_eoc(nx) { 0 } else { nx };
                k += 1;
            }
            if over(host) {
                res.partial = true;
                return self.sync_partial(pool, res); // 다음 프레임에 이어서
            }
        }
        // 4. 없어진 파일은 호스트에서도 지움. 이번에 하나라도 못 썼으면 지우지 않는다 — 이름을 바꾼 파일이면 옛 이름의 것이 하나뿐인 원본이다
        for j in 0..if res.err.is_empty() { self.nfiles } else { 0 } {
            if !self.a.files[j].alive || self.a.files[j].seen {
                continue;
            }
            if w.ne_host[0] < 0 {
                break;
            }
            // 같은 긴 이름으로 새로 쓴 파일이 있으면 (별명만 달라진 경우) 호스트 파일은 지우지 않음
            let mut same_host = false;
            let jn = self.host_name(self.a.files[j].host);
            let mut k = 0;
            while k < self.nfiles && !same_host {
                let q = &self.a.files[k];
                if k != j && q.alive && q.seen && q.parent == self.a.files[j].parent && self.host_name(q.host) == jn {
                    same_host = true;
                }
                k += 1;
            }
            self.file_path(j, &mut p);
            if !same_host {
                host.del(p.as_bytes());
            }
            self.a.files[j].alive = false;
            for k in 2..self.nclus + 2 {
                if self.a.own[k as usize] as usize == j + 1 {
                    self.a.own[k as usize] = 0;
                }
            }
            res.written += 1;
            if over(host) {
                res.partial = true;
                return self.sync_partial(pool, res);
            }
        }
        if pool.pdead > pool.pcap / 4 {
            pool.compact();
        }
        self.dirty = res.err == "write"; // USB 쓰기가 안 된 것은 다음에 다시 (자료는 덮개·원본에 남아 있음)
        res
    }

    /// USB 파일 `f` 의 내용 가운데, 새로 쓸 줄(첫 클러스터 `first`)의 같은 자리가 아닌 곳에서 아직 쓰이는 클러스터를 덮개에 옮긴다.
    /// 답을 기다리느라 여러 번 불러도 된다 (덮개에 있는 것은 건너뜀)
    fn save_inherited(&mut self, pool: &mut VfPool, host: &mut dyn VfHost, f: usize, first: u32) -> Result<(), VfErr> {
        const KEEP: u16 = 0xFFFF; // 새 줄에서도 같은 자리인 클러스터 (파일 번호는 16384 까지라 겹치지 않음)
        let me = f as u16 + 1;
        let (mut c, mut k) = (first, 0u32);
        while c >= 2 && c < self.nclus + 2 && k <= self.nclus {
            if self.a.own[c as usize] == me && u32::from(self.a.cidx[c as usize]) == k {
                self.a.own[c as usize] = KEEP;
            }
            let nx = self.fat_get(c);
            c = if self.fat_eoc(nx) { 0 } else { nx };
            k += 1;
        }
        let mut r = Ok(());
        let mut sec = [0u8; 512];
        'all: for c in 2..self.nclus + 2 {
            if self.a.own[c as usize] != me || self.fat_get(c) == 0 {
                continue; // 남의 것이거나 지금은 아무도 안 씀
            }
            for s in 0..self.spc {
                let lba = self.first_data + (c - 2) * self.spc + s;
                if pool.find(self.pkey(lba)) >= 0 {
                    continue;
                }
                if let Err(e) = self.read(pool, host, lba, &mut sec) {
                    r = Err(e);
                    break 'all;
                }
                if !pool.put(self.pkey(lba), &sec) {
                    r = Err(VfErr::Fail);
                    break 'all;
                }
            }
        }
        for o in &mut self.a.own[..] {
            if *o == KEEP {
                *o = me;
            }
        }
        r
    }

    fn sync_partial(&mut self, pool: &mut VfPool, res: VfSync) -> VfSync {
        if pool.pdead > pool.pcap / 4 {
            pool.compact();
        }
        res
    }

    /// DOS 짧은 경로의 파일 → 호스트 전체 경로·크기 (X86MV 소리 파일 재생). 찾으면 경로 길이
    pub fn find_file(&self, path: &[u8], out: &mut [u8]) -> Option<(usize, u32)> {
        if out.len() < 2 {
            return None;
        }
        let Node::File(i) = self.locate(path)? else { return None };
        let mut p = Path::new();
        self.file_path(i, &mut p);
        let n = p.n.min(out.len() - 1);
        out[..n].copy_from_slice(&p.b[..n]);
        out[n] = 0;
        Some((n, self.a.files[i].size))
    }

    /// DOS 짧은 경로의 파일·폴더 → 호스트의 이름(긴 이름, UTF-8)을 `out` 에. 못 찾거나 `out` 이 작으면 `None`
    pub fn long_name(&self, path: &[u8], out: &mut [u8]) -> Option<usize> {
        let off = match self.locate(path)? {
            Node::File(i) => self.a.files[i].host,
            Node::Dir(i) => self.a.dirs[i].host,
        };
        let name = self.host_name(off);
        out.get_mut(..name.len())?.copy_from_slice(name);
        Some(name.len())
    }

    /// DOS 짧은 경로가 가리키는 항목 (마지막 마디는 파일 먼저, 없으면 폴더)
    fn locate(&self, path: &[u8]) -> Option<Node> {
        if !self.mounted {
            return None;
        }
        let mut path = path;
        if path.len() >= 2 && path[1] == b':' {
            path = &path[2..];
        }
        let mut cur = 0usize;
        while path.first() == Some(&b'\\') {
            path = &path[1..];
        }
        loop {
            let e = path.iter().position(|&c| c == b'\\').unwrap_or(path.len());
            let mut k = [0u8; 11];
            if !lfn_part(&path[..e], &mut k) {
                return None;
            }
            if e == path.len() {
                for i in 0..self.nfiles {
                    let f = &self.a.files[i];
                    if f.alive && f.parent as usize == cur && f.n83 == k {
                        return Some(Node::File(i));
                    }
                }
            }
            let mut dirhit: Option<usize> = None;
            for i in 1..self.ndirs {
                let dd = &self.a.dirs[i];
                if dd.alive && dd.parent as usize == cur && dd.n83 == k {
                    dirhit = Some(i);
                    break;
                }
            }
            if e == path.len() {
                return dirhit.map(Node::Dir);
            }
            cur = dirhit?;
            path = &path[e + 1..];
            while path.first() == Some(&b'\\') {
                path = &path[1..];
            }
            if path.is_empty() {
                return None;
            }
        }
    }
}

/// [`Vf::locate`] 가 찾은 것 (표의 번호)
enum Node {
    File(usize),
    Dir(usize),
}

/// DOS 경로 한 마디 → 8.3 11 바이트 (대문자, 마지막 점 뒤가 확장자)
fn lfn_part(s: &[u8], o: &mut [u8; 11]) -> bool {
    *o = [b' '; 11];
    let mut k = 0usize;
    let mut dot: i32 = -1;
    for (i, &c) in s.iter().enumerate() {
        if c == b'.' {
            dot = i as i32;
        }
    }
    for (i, &c0) in s.iter().enumerate() {
        let c = if c0.is_ascii_lowercase() { c0 - 32 } else { c0 };
        if i as i32 == dot {
            k = 8;
            continue;
        }
        if dot >= 0 && i as i32 > dot {
            if k < 11 {
                o[k] = c;
                k += 1;
            }
        } else if k < 8 {
            o[k] = c;
            k += 1;
        }
    }
    !s.is_empty()
}

/// 폴더에 맞는 형식 (`VF_AUTO` 일 때): MSXDOS.SYS 만 있으면 DOS1, 그 밖 FAT16 (작으면 FAT12)
pub fn vf_auto_kind(host: &mut dyn VfHost, w: &mut VfWork, root: &[u8], size_mb: u32) -> i32 {
    let n = host.list(root, &mut w.ents[..256]);
    let (mut dos1, mut dos2) = (false, false);
    for i in 0..n.max(0) as usize {
        let e = &w.ents[i];
        let mut r = [0u8; 11];
        if e.is_dir || mf_make83(e.name_bytes(), &mut r) {
            continue;
        }
        if &r == b"MSXDOS  SYS" {
            dos1 = true;
        }
        if &r == b"MSXDOS2 SYS" || &r == b"NEXTOR  SYS" {
            dos2 = true;
        }
    }
    if dos1 && !dos2 {
        return VF_DOS1;
    }
    if dos1 && size_mb <= vf_max_mb(VF_DOS1) {
        return VF_FAT12; // DOS1·DOS2 파일이 같이 있고 작으면 FAT12 (DOS1 도 읽는 모양으로)
    }
    if size_mb < vf_min_mb(VF_FAT16) {
        VF_FAT12
    } else {
        VF_FAT16
    }
}


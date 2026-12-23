// made in Kim.T.W. 수정일 : 2026-12-23
//! X86MM 영상 썸네일 **결과 캐시** (메모리 미리 만들기, 설계: `docs/X86MM_영상썸네일_명령_설계_20261220.md` "결과 캐시·앞서 만들기" 절).
//! 한 번 만든 결과(밝기 그림 1795 바이트, 색 그림 최대 5187 바이트)를 (파일 식별자, 파일 크기, 위치 n, 플래그, 색 그림이면 크기·색표)로 기억해 두고 같은 요청이 오면 계산 없이 돌려준다.
//! 파일 식별자는 경로를 두 가지 32비트 해시(64비트)로 접은 값이다 — 경로 그대로(최대 1100 바이트)를 항목마다 들고 있지 않으려고.
//! 자리는 호출 쪽이 따로 잡아 준다(`ThumbCache::set_store`) — 못 잡으면 캐시만 꺼지고 나머지는 그대로 돈다. 0 으로 채운 메모리도 유효하다(전부 "비어 있음").

use crate::mmthumb::RES_MAX;

/// 한 번에 기억하는 최대 개수 (색 그림까지 담는 5187 B × 64 ≈ 332 KB). 넘으면 가장 오래 안 쓴 것부터 버린다
pub const CACHE_MAX: usize = 64;
/// 항목 하나의 수명 (ms). 파일이 같은 크기로 바뀌어도 이 시간이 지나면 다시 만든다 (시계가 없으면 수명 검사를 하지 않음)
pub const TTL_MS: u32 = 30 * 60 * 1000;

/// 캐시 열쇠: 파일(경로 해시 둘 + 크기) + 위치 n + 플래그(bit0 레터박스·bit1 대비 끔·bit2 색) + 색 그림의 크기·색표
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub h0: u32,
    pub h1: u32,
    pub fsize: u32,
    pub pos: u8,
    pub flags: u8,
    /// 색 그림의 크기·색표 ([`crate::mmthumbcol::ThumbFmt::sig`]), 밝기 그림은 0
    pub fmt: u32,
}

impl Key {
    pub const ZERO: Key = Key { h0: 0, h1: 0, fsize: 0, pos: 0, flags: 0, fmt: 0 };
}

/// 경로(끝 NUL 없음)와 요청 인자에서 열쇠를 만든다 (`fmt` = 색 그림의 크기·색표 값, 밝기 그림은 0)
pub fn key_of(path: &[u8], fsize: u32, pos: u8, flags: u8, fmt: u32) -> Key {
    let (h0, h1) = hash2(path);
    Key { h0, h1, fsize, pos, flags: flags & 7, fmt }
}

/// 두 갈래 32 비트 해시 (FNV-1a 와 곱셈·회전 해시)
pub fn hash2(b: &[u8]) -> (u32, u32) {
    let (mut a, mut c) = (0x811C_9DC5u32, 0x9E37_79B9u32);
    for &x in b {
        a = (a ^ u32::from(x)).wrapping_mul(0x0100_0193);
        c = (c.rotate_left(5) ^ u32::from(x)).wrapping_mul(0x85EB_CA6B);
    }
    (a, c ^ (b.len() as u32).wrapping_mul(0xC2B2_AE35))
}

/// 캐시 한 칸. 0 으로 채우면 비어 있음
#[derive(Clone, Copy)]
pub struct ThumbEnt {
    pub res: [u8; RES_MAX],
    k: Key,
    born: u32,
    seq: u32,
    used: u8,
    /// 만드는 데 걸린 시간(ms) — 시험판 기록용
    #[cfg(feature = "usb-route")]
    pub cost: u16,
}

impl ThumbEnt {
    pub const fn zero() -> Self {
        Self {
            res: [0; RES_MAX],
            k: Key::ZERO,
            born: 0,
            seq: 0,
            used: 0,
            #[cfg(feature = "usb-route")]
            cost: 0,
        }
    }
}

/// 캐시 본체 (`Thumb` 안). 자리가 없으면 아무것도 기억하지 않는다
pub struct ThumbCache {
    ents: Option<&'static mut [ThumbEnt]>,
    seq: u32,
    /// 무효화 세대 — 지울 때마다 +1. 만들기를 시작할 때의 값과 끝날 때가 다르면 그 결과는 버린다
    epoch: u32,
    stamp: u32,
    wseq: u32,
}

impl ThumbCache {
    pub const fn new() -> Self {
        Self { ents: None, seq: 0, epoch: 0, stamp: 0, wseq: 0 }
    }

    /// 캐시 자리를 달고 비운다 (`CACHE_MAX` 를 넘는 칸은 안 씀). 빈 조각이면 캐시 꺼짐
    pub fn set_store(&mut self, mem: Option<&'static mut [ThumbEnt]>) {
        self.ents = mem.filter(|m| !m.is_empty());
        self.clear();
    }

    /// 쓸 수 있는 칸 수 (0 = 캐시 꺼짐)
    pub fn capacity(&self) -> usize {
        self.ents.as_deref().map_or(0, |e| e.len().min(CACHE_MAX))
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// 전부 무효 (USB 바뀜·RESET·하드 카드 바뀜·가상 하드 쓰기)
    pub fn clear(&mut self) {
        if let Some(e) = self.ents.as_deref_mut() {
            for x in e.iter_mut() {
                x.used = 0;
            }
        }
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// USB 상태 표시(`stamp`: 바뀜 번호·있음 여부)와 가상 하드 쓰기 번호(`wseq`)를 받아, 달라졌으면 전부 무효. 처음 받는 값은 기준으로만 삼는다
    pub fn sync(&mut self, stamp: u32, wseq: u32) {
        if stamp != self.stamp || wseq != self.wseq {
            self.stamp = stamp;
            self.wseq = wseq;
            self.clear();
        }
    }

    fn alive(e: &ThumbEnt, k: &Key, now: Option<u32>) -> bool {
        e.used != 0 && e.k == *k && now.is_none_or(|t| t.wrapping_sub(e.born) < TTL_MS || e.born == 0)
    }

    /// 열쇠가 맞는 칸 번호 (쓴 차례를 갱신함)
    pub fn find(&mut self, k: &Key, now: Option<u32>) -> Option<usize> {
        let cap = self.capacity();
        let i = self.ents.as_deref()?[..cap].iter().position(|e| Self::alive(e, k, now))?;
        self.seq = self.seq.wrapping_add(1);
        let s = self.seq;
        self.ents.as_deref_mut()?[i].seq = s;
        Some(i)
    }

    /// 있는지만 (쓴 차례를 안 바꿈)
    pub fn has(&self, k: &Key, now: Option<u32>) -> bool {
        let cap = self.capacity();
        self.ents.as_deref().is_some_and(|e| e[..cap].iter().any(|x| Self::alive(x, k, now)))
    }

    /// 새로 채울 칸: 빈 칸이 먼저, 없으면 가장 오래 안 쓴 칸
    pub fn victim(&self) -> Option<usize> {
        let cap = self.capacity();
        let e = &self.ents.as_deref()?[..cap];
        if let Some(i) = e.iter().position(|x| x.used == 0) {
            return Some(i);
        }
        let mut best = 0usize;
        for (i, x) in e.iter().enumerate() {
            if (x.seq.wrapping_sub(e[best].seq) as i32) < 0 {
                best = i;
            }
        }
        (!e.is_empty()).then_some(best)
    }

    /// 칸 `i` 의 결과
    pub fn res(&self, i: usize) -> Option<&[u8; RES_MAX]> {
        self.ents.as_deref()?.get(i).map(|e| &e.res)
    }

    /// 칸 `i` 를 비워 두고(채우는 도중에 읽히지 않게) 그림 자리를 빌려 준다
    pub fn begin_fill(&mut self, i: usize) -> Option<&mut [u8; RES_MAX]> {
        let e = self.ents.as_deref_mut()?.get_mut(i)?;
        e.used = 0;
        Some(&mut e.res)
    }

    /// 칸 `i` 를 열쇠 `k` 의 결과로 확정 (`begin_fill` 로 채운 뒤)
    pub fn commit(&mut self, i: usize, k: &Key, now: Option<u32>, _cost_ms: u32) {
        self.seq = self.seq.wrapping_add(1);
        let s = self.seq;
        if let Some(e) = self.ents.as_deref_mut().and_then(|e| e.get_mut(i)) {
            e.k = *k;
            e.born = now.unwrap_or(0);
            e.seq = s;
            e.used = 1;
            #[cfg(feature = "usb-route")]
            {
                e.cost = _cost_ms.min(65535) as u16;
            }
        }
    }

    /// 칸 `i` 를 만드는 데 걸린 시간 (시험판)
    #[cfg(feature = "usb-route")]
    pub fn cost(&self, i: usize) -> u32 {
        self.ents.as_deref().and_then(|e| e.get(i)).map_or(0, |e| u32::from(e.cost))
    }

    /// 쓰고 있는 칸 수 (시험용)
    pub fn used(&self) -> usize {
        let cap = self.capacity();
        self.ents.as_deref().map_or(0, |e| e[..cap].iter().filter(|x| x.used != 0).count())
    }
}

impl Default for ThumbCache {
    fn default() -> Self {
        Self::new()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-21
//! IO 코어의 읽기 창고 (저장장치 원초 개편 3단계, `docs/저장장치_원초개편_설계_20261221.md` 원칙 2).
//!
//! 파일 서버([`crate::Server`])가 읽기 요청을 받으면 이 창고에서 먼저 찾는다. 창고는 [`BLK`] 바이트 블록 묶음이고,
//! **IO 코어 한 곳에서만** 만진다(메인은 지금처럼 요청만 한다) — 그래서 잠금·세대 확인이 필요 없다.
//!
//! - **흐름 알아보기 (리눅스 미리 읽기 모양):** 같은 파일을 블록 순서대로 읽는 것을 [`STREAMS`] 개까지 따로 기억한다
//!   (영상 파일 하나를 화면·소리 두 자리에서 읽어도, 다른 파일을 끼워 읽어도 흐름이 안 끊김).
//!   바로 다음 블록을 읽으면 미리 읽는 창을 [`WIN_START`] 블록으로 열고, 앞으로 나아갈 때마다 두 배로 [`WIN_MAX`] 까지 넓힌다.
//! - **쉬는 틈 채우기:** 요청이 없을 때 [`ReadCache::prefetch`] 가 가장 뒤처진 흐름의 다음 블록 **하나**를 읽는다.
//!   USB 명령 하나가 [`BLK`] 로 짧아서, MSX 가 기다리는 요청은 길어야 블록 하나 읽는 동안만 기다린다(USB BOT 는 명령이 하나씩).
//! - **쓰기:** 제자리 쓰기는 창고의 그 자리에도 써 넣고(실패면 그 파일을 잊음), 통째 저장·지우기는 그 파일을 잊는다.
//!   경로는 대소문자를 가리지 않고 비교한다(FAT).

use crate::{PATH_MAX, Store};
use core::sync::atomic::{AtomicU32, Ordering};
use fs::Error;

/// 블록 크기 (USB 명령 하나)
pub const BLK: usize = 64 << 10;
/// 블록 칸 최대 수
pub const MAX_BLOCKS: usize = 256;
/// 창고에 쓸 메모리 (이만큼 주면 칸을 다 씀)
pub const BYTES: usize = BLK * MAX_BLOCKS;
/// 함께 기억하는 흐름 수
pub const STREAMS: usize = 4;
/// 이어 읽기를 알아본 뒤 처음 여는 창 (블록)
pub const WIN_START: u32 = 4;
/// 창의 끝 (블록) — 64 KiB × 32 = 2 MiB, 영상(약 0.3 MB/초)이면 약 7초 앞
pub const WIN_MAX: u32 = 32;
/// 이만큼 이하의 파일은 처음 닿을 때 쉬는 틈에 **통째로** 받아 두고 지킨다 (설계 3-3 "쉬는 시간 채우기", 2026-12-21:
/// X86MIDI 가 메모리가 모자랄 때 곡 파일 여러 자리를 수백 B 씩 오가며 읽음 — 흐름 4 개로는 못 따라감)
pub const SMALL_MAX: u64 = 2 << 20;

/// 진단 셈 (늘기만 함): 창고에서 바로 답한 블록 / 창고에 없어 그 자리에서 읽은 블록 / 미리 읽은 블록 / 미리 읽기 실패 / 쓰기로 잊은 블록
pub static STATS: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
pub const ST_HIT: usize = 0;
pub const ST_MISS: usize = 1;
pub const ST_AHEAD: usize = 2;
pub const ST_AHEAD_FAIL: usize = 3;
pub const ST_DROP: usize = 4;

/// 진단: 마지막 놓침 [`MISS_KEEP`] 개 — 칸마다 `블록 << 32 | 같은 파일 흐름의 pos(없으면 FFFF_FFFF) 아래 16 비트 << 16 | fill 아래 16 비트`
/// (영상 재생 중 왜 놓쳤나: 흐름 밖으로 뛴 읽기인지, 미리 읽기가 못 따라간 것인지 — 2026-12-21 usb1221h 영상 `hd stall` 1.3 초/10 초)
pub const MISS_KEEP: usize = 8;
pub static MISS_AT: [core::sync::atomic::AtomicU64; MISS_KEEP] = [const { core::sync::atomic::AtomicU64::new(0) }; MISS_KEEP];
pub static MISS_N: AtomicU32 = AtomicU32::new(0);

fn count(i: usize, n: u32) {
    STATS[i].fetch_add(n, Ordering::Relaxed);
}

/// 경로 지문 (ASCII 대소문자 무시, 0 = "없음"이라 안 나옴)
pub fn key_of(path: &str) -> u64 {
    path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)) | 1
}

#[derive(Clone, Copy)]
struct Meta {
    /// 파일 지문 (0 = 빈 칸)
    key: u64,
    blk: u32,
    /// 칸에 든 바이트 (파일 끝 블록이면 [`BLK`] 보다 짧음)
    len: u32,
    used: u32,
}

const EMPTY: Meta = Meta { key: 0, blk: 0, len: 0, used: 0 };

struct Stream {
    /// 0 = 빈 흐름
    key: u64,
    path: [u8; PATH_MAX],
    plen: usize,
    /// 읽는 쪽이 마지막으로 읽은 블록
    pos: u32,
    /// 다음에 미리 읽을 블록 (`pos` 뒤)
    fill: u32,
    /// 미리 읽는 창 (블록, 0 = 아직 이어 읽기를 못 알아봄)
    win: u32,
    used: u32,
    /// 파일 끝에 닿았거나 읽기가 실패해 더 미리 읽지 않음
    stop: bool,
    /// 작은 파일 통째 받기: 파일의 블록 수 (0 = 보통 흐름). 이 흐름은 파일의 어느 자리를 읽어도 이어지고, 블록 0..whole 을 다 받아 지킨다
    whole: u32,
}

const NO_STREAM: Stream = Stream { key: 0, path: [0; PATH_MAX], plen: 0, pos: 0, fill: 0, win: 0, used: 0, stop: false, whole: 0 };

/// 읽기 창고. 메모리는 부른 쪽이 준다([`BYTES`] 권장, 블록 단위로 씀).
pub struct ReadCache<'a> {
    buf: &'a mut [u8],
    n: usize,
    meta: [Meta; MAX_BLOCKS],
    st: [Stream; STREAMS],
    tick: u32,
    /// 크다고(> [`SMALL_MAX`]) 알아본 파일 지문 몇 개 — 하드 이미지의 띄엄띄엄 읽기마다 크기를 다시 묻지 않게
    big: [u64; 8],
    big_at: usize,
}

impl<'a> ReadCache<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        let n = (buf.len() / BLK).min(MAX_BLOCKS);
        Self { buf, n, meta: [EMPTY; MAX_BLOCKS], st: [NO_STREAM; STREAMS], tick: 0, big: [0; 8], big_at: 0 }
    }

    /// 블록 칸 수
    pub fn blocks(&self) -> usize {
        self.n
    }

    fn now(&mut self) -> u32 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn find(&self, key: u64, blk: u32) -> Option<usize> {
        (0..self.n).find(|&i| self.meta[i].key == key && self.meta[i].blk == blk)
    }

    /// 이어 읽는 흐름이 곧 읽을(또는 미리 읽어 둔) 블록인가 — 밀어내지 않음 (띄엄띄엄 읽기의 흐름은 지키지 않음)
    fn kept(&self, m: &Meta) -> bool {
        self.st.iter().any(|s| s.key != 0 && s.key == m.key && (if s.whole > 0 { m.blk < s.whole } else { s.win > 0 && m.blk >= s.pos && m.blk < s.fill }))
    }

    /// 새 블록을 받을 칸: 빈 칸, 아니면 흐름이 안 쥔 칸 중 가장 오래 안 쓴 것, 그것도 없으면 가장 오래 안 쓴 칸
    fn victim(&self) -> usize {
        if let Some(i) = (0..self.n).find(|&i| self.meta[i].key == 0) {
            return i;
        }
        let age = |i: usize| self.tick.wrapping_sub(self.meta[i].used);
        let free = (0..self.n).filter(|&i| !self.kept(&self.meta[i])).max_by_key(|&i| age(i));
        free.unwrap_or_else(|| (0..self.n).max_by_key(|&i| age(i)).unwrap_or(0))
    }

    /// 블록 `blk` 를 저장소에서 칸 하나에 읽어 넣고 칸 번호
    fn load<S: Store>(&mut self, store: &mut S, key: u64, path: &str, blk: u32) -> Result<usize, Error> {
        let v = self.victim();
        self.meta[v] = EMPTY;
        let n = store.read(path, u64::from(blk) * BLK as u64, &mut self.buf[v * BLK..(v + 1) * BLK])?;
        let t = self.now();
        self.meta[v] = Meta { key, blk, len: n.min(BLK) as u32, used: t };
        Ok(v)
    }

    /// 파일 서버의 읽기: `path` 의 `offset` 부터 `out` 을 채우고 읽은 바이트 수 (파일 끝에서 잘림). 창고에 없는 블록은 그 자리에서 읽어 넣는다
    pub fn read<S: Store>(&mut self, store: &mut S, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let end = offset.saturating_add(out.len() as u64);
        if self.n == 0 || out.is_empty() || end / BLK as u64 >= u64::from(u32::MAX) {
            return store.read(path, offset, out);
        }
        let key = key_of(path);
        let mut done = 0usize;
        let mut last = (offset / BLK as u64) as u32;
        // 처음 보는 파일이 작으면 통째 받기 흐름으로 (크기 묻기는 처음 한 번만 — 흐름이 있으면 안 물음)
        let mut small = None;
        if !self.big.contains(&key) && !self.st.iter().any(|s| s.key == key) && self.find(key, last).is_none()
            && let Ok(sz) = store.size(path)
        {
            if sz <= SMALL_MAX {
                small = Some(sz.div_ceil(BLK as u64).max(1) as u32);
            } else {
                self.big[self.big_at % 8] = key;
                self.big_at += 1;
            }
        }
        while done < out.len() {
            let pos = offset + done as u64;
            let blk = (pos / BLK as u64) as u32;
            let inb = (pos % BLK as u64) as usize;
            last = blk;
            let i = match self.find(key, blk) {
                Some(i) => {
                    count(ST_HIT, 1);
                    i
                }
                None => {
                    count(ST_MISS, 1);
                    // 진단: 놓친 블록과 그때 같은 파일 흐름의 자리 (흐름은 많아야 4 개)
                    let mut near = 0xFFFF_FFFFu32;
                    let mut gap = u32::MAX;
                    for s in &self.st {
                        if s.key == key && s.pos.abs_diff(blk) < gap {
                            gap = s.pos.abs_diff(blk);
                            near = (s.pos & 0xFFFF) << 16 | (s.fill & 0xFFFF);
                        }
                    }
                    let k = MISS_N.fetch_add(1, Ordering::Relaxed) as usize % MISS_KEEP;
                    MISS_AT[k].store(u64::from(blk) << 32 | u64::from(near), Ordering::Relaxed);
                    self.load(store, key, path, blk)?
                }
            };
            let t = self.now();
            self.meta[i].used = t;
            let len = self.meta[i].len as usize;
            if inb >= len {
                break; // 파일 끝 밖
            }
            let n = (len - inb).min(out.len() - done);
            out[done..done + n].copy_from_slice(&self.buf[i * BLK + inb..i * BLK + inb + n]);
            done += n;
            if len < BLK {
                break; // 파일 끝 블록
            }
        }
        self.note(key, path, last, small);
        Ok(done)
    }

    /// 읽는 쪽이 블록 `blk` 를 읽었다: 그 흐름을 앞으로 옮기거나(창을 넓힘) 새 흐름으로 기억
    fn note(&mut self, key: u64, path: &str, blk: u32, small: Option<u32>) {
        let t = self.now();
        // 통째 받는 작은 파일: 어느 자리를 읽어도 그 흐름 (옮기지 않음)
        if let Some(s) = self.st.iter_mut().find(|s| s.key == key && s.whole > 0) {
            s.used = t;
            return;
        }
        // 이어지는 흐름: 같은 파일에서 바로 앞·같은·바로 다음 블록이거나 미리 읽어 둔 범위 안. 여럿이면 가장 가까운 것
        let near = (0..STREAMS)
            .filter(|&k| {
                let s = &self.st[k];
                s.key == key && blk.saturating_add(1) >= s.pos && blk <= s.pos.saturating_add(1).max(s.fill)
            })
            .min_by_key(|&k| blk.abs_diff(self.st[k].pos));
        if let Some(k) = near {
            let s = &mut self.st[k];
            if blk > s.pos {
                s.win = if s.win == 0 { WIN_START } else { s.win.saturating_mul(2).min(WIN_MAX) };
                s.pos = blk;
            }
            if s.fill <= s.pos {
                s.fill = s.pos.saturating_add(1);
            }
            s.used = t;
            return;
        }
        if path.len() > PATH_MAX {
            return;
        }
        // 새 흐름: 빈 흐름, 아니면 아직 이어 읽기로 못 알아본 흐름(띄엄띄엄 읽기) 중 가장 오래된 것, 그것도 없으면 가장 오래 안 쓴 흐름 자리
        // (하드 이미지의 띄엄띄엄 읽기가 영상 흐름을 밀어내지 않게)
        let age = |k: usize| t.wrapping_sub(self.st[k].used);
        let k = (0..STREAMS)
            .find(|&k| self.st[k].key == 0)
            .or_else(|| (0..STREAMS).filter(|&k| self.st[k].win == 0 && self.st[k].whole == 0).max_by_key(|&k| age(k)))
            .unwrap_or_else(|| (0..STREAMS).max_by_key(|&k| age(k)).unwrap_or(0));
        let s = &mut self.st[k];
        s.key = key;
        s.path[..path.len()].copy_from_slice(path.as_bytes());
        s.plen = path.len();
        s.pos = blk;
        s.fill = blk.saturating_add(1);
        s.win = 0;
        s.used = t;
        s.stop = false;
        s.whole = small.unwrap_or(0);
    }

    /// 쉬는 틈에 부름: 가장 뒤처진 흐름의 다음 블록 하나를 미리 읽는다. 한 일이 있으면 `true`
    pub fn prefetch<S: Store>(&mut self, store: &mut S) -> bool {
        if self.n == 0 {
            return false;
        }
        // 작은 파일 통째 받기가 먼저 (블록 몇 개뿐 — 다 받으면 그 파일은 다시 USB 를 안 감)
        let spare = (0..self.n).filter(|&i| self.meta[i].key == 0 || !self.kept(&self.meta[i])).count();
        for k in 0..STREAMS {
            let (key, whole) = (self.st[k].key, self.st[k].whole);
            if key == 0 || whole == 0 || self.st[k].stop {
                continue;
            }
            let Some(blk) = (0..whole).find(|&b| self.find(key, b).is_none()) else { continue };
            if spare <= self.n / 4 {
                return false;
            }
            let mut pb = [0u8; PATH_MAX];
            let plen = self.st[k].plen;
            pb[..plen].copy_from_slice(&self.st[k].path[..plen]);
            let Ok(path) = core::str::from_utf8(&pb[..plen]) else {
                self.st[k].stop = true;
                continue;
            };
            match self.load(store, key, path, blk) {
                Ok(i) => {
                    count(ST_AHEAD, 1);
                    if (self.meta[i].len as usize) < BLK {
                        self.st[k].whole = self.st[k].whole.min(blk + 1); // 파일이 생각보다 짧음
                    }
                }
                Err(_) => {
                    count(ST_AHEAD_FAIL, 1);
                    self.st[k].stop = true;
                }
            }
            return true;
        }
        let mut best: Option<(usize, u32)> = None;
        for (k, s) in self.st.iter_mut().enumerate() {
            if s.key == 0 || s.stop || s.win == 0 || s.whole > 0 {
                continue;
            }
            if s.fill <= s.pos {
                s.fill = s.pos.saturating_add(1);
            }
            let lead = s.fill - s.pos - 1;
            if lead < s.win && best.is_none_or(|(_, l)| lead < l) {
                best = Some((k, lead));
            }
        }
        let Some((k, _)) = best else { return false };
        // MSX 가 바로 읽을 블록 자리를 남긴다: 흐름이 안 쥔 칸이 4분의 1 이하면 더 미리 읽지 않음 (제 흐름 블록을 밀어내며 헛돌지 않게)
        let spare = (0..self.n).filter(|&i| self.meta[i].key == 0 || !self.kept(&self.meta[i])).count();
        if spare <= self.n / 4 {
            return false;
        }
        // 이미 든 블록은 건너뜀 (창 안에서)
        let (key, limit) = (self.st[k].key, self.st[k].pos.saturating_add(self.st[k].win).saturating_add(1));
        while self.st[k].fill < limit && self.find(key, self.st[k].fill).is_some() {
            self.st[k].fill += 1;
        }
        let blk = self.st[k].fill;
        if blk >= limit || blk == u32::MAX {
            return true;
        }
        let mut pb = [0u8; PATH_MAX];
        let plen = self.st[k].plen;
        pb[..plen].copy_from_slice(&self.st[k].path[..plen]);
        let Ok(path) = core::str::from_utf8(&pb[..plen]) else {
            self.st[k].stop = true;
            return false;
        };
        match self.load(store, key, path, blk) {
            Ok(i) => {
                count(ST_AHEAD, 1);
                let s = &mut self.st[k];
                s.fill = blk + 1;
                if (self.meta[i].len as usize) < BLK {
                    s.stop = true; // 파일 끝
                }
            }
            Err(_) => {
                count(ST_AHEAD_FAIL, 1);
                self.st[k].stop = true;
            }
        }
        true
    }

    /// 파일 `path` 를 잊는다 (통째 저장·지우기·쓰기 실패)
    pub fn forget(&mut self, path: &str) {
        let key = key_of(path);
        let mut n = 0;
        for m in self.meta[..self.n].iter_mut().filter(|m| m.key == key) {
            *m = EMPTY;
            n += 1;
        }
        count(ST_DROP, n);
        for s in self.st.iter_mut().filter(|s| s.key == key) {
            s.key = 0;
        }
        for b in self.big.iter_mut().filter(|b| **b == key) {
            *b = 0; // 저장으로 크기가 바뀌었을 수 있음
        }
    }

    /// 제자리 쓰기가 성공했다: 창고에 든 그 자리도 새 내용으로
    pub fn wrote(&mut self, path: &str, offset: u64, data: &[u8]) {
        let key = key_of(path);
        for i in 0..self.n {
            let m = self.meta[i];
            if m.key != key {
                continue;
            }
            let b0 = u64::from(m.blk) * BLK as u64;
            let (lo, hi) = (offset.max(b0), offset.saturating_add(data.len() as u64).min(b0 + u64::from(m.len)));
            if lo < hi {
                let (d, s) = ((lo - b0) as usize, (lo - offset) as usize);
                let n = (hi - lo) as usize;
                self.buf[i * BLK + d..i * BLK + d + n].copy_from_slice(&data[s..s + n]);
            }
        }
    }

    /// 모두 잊는다 (USB 메모리가 빠지거나 바뀜)
    pub fn clear(&mut self) {
        self.meta = [EMPTY; MAX_BLOCKS];
        self.big = [0; 8];
        for s in self.st.iter_mut() {
            s.key = 0;
        }
    }
}


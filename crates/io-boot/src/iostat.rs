// made in Kim.T.W. 수정일 : 2026-12-01
//! USB 파일 접근 통계 (시스템 보기 > 성능 > 디스크, 9.0.23 `g_io_ms_tot`·`io_ring`).
//!
//! IO 코어가 요청 하나를 끝낼 때마다 걸린 시간·읽기/쓰기 횟수·최근 기록을 쌓고, 메인 코어는 읽기만 한다(원자값만 — 락 없음).
//! 창이 닫혀 있어도 쌓는 비용은 몇 번의 원자 덧셈뿐이다.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// 최근 기록 칸 수 (9.0.23 `IOR_N`)
pub const RING_N: usize = 12;

static BUSY_TSC: AtomicU64 = AtomicU64::new(0);
static READS: AtomicU32 = AtomicU32::new(0);
static WRITES: AtomicU32 = AtomicU32::new(0);
static RING_NEXT: AtomicU32 = AtomicU32::new(0);

struct Slot {
    at: AtomicU64,
    dur: AtomicU64,
    /// 비트 0 = 쓰기, 비트 8.. = 경로 길이
    meta: AtomicU32,
    path: [AtomicU64; 5],
}

#[allow(clippy::declare_interior_mutable_const)]
const SLOT: Slot = Slot { at: AtomicU64::new(0), dur: AtomicU64::new(0), meta: AtomicU32::new(0), path: [const { AtomicU64::new(0) }; 5] };
static RING: [Slot; RING_N] = [SLOT; RING_N];

/// 한 걸음에 쓴 시간(TSC 틱)만 더한다 (블록 이미지 서버처럼 읽기·쓰기를 가르지 않는 일)
pub fn add_busy(dt: u64) {
    BUSY_TSC.fetch_add(dt, Relaxed);
}

/// 파일 요청 하나를 기록한다. `dt` = 걸린 TSC 틱, `now` = 끝난 때의 TSC. 쓰기이거나 `slow` (20 ms 넘은 읽기) 일 때만 최근 기록에 남긴다.
pub fn note(write: bool, path: &[u8], now: u64, dt: u64, slow: bool) {
    BUSY_TSC.fetch_add(dt, Relaxed);
    if write {
        WRITES.fetch_add(1, Relaxed);
    } else {
        READS.fetch_add(1, Relaxed);
    }
    if write || slow {
        let k = RING_NEXT.fetch_add(1, Relaxed) as usize % RING_N;
        let s = &RING[k];
        let n = path.len().min(40);
        let mut buf = [0u8; 40];
        buf[..n].copy_from_slice(&path[..n]);
        for (i, a) in s.path.iter().enumerate() {
            let mut w = [0u8; 8];
            w.copy_from_slice(&buf[i * 8..i * 8 + 8]);
            a.store(u64::from_le_bytes(w), Relaxed);
        }
        s.at.store(now, Relaxed);
        s.dur.store(dt, Relaxed);
        s.meta.store(u32::from(write) | ((n as u32) << 8), Relaxed);
    }
}

/// 최근 기록 한 줄
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub at: u64,
    pub dur: u64,
    pub write: bool,
    pub path: [u8; 40],
    pub plen: usize,
}

/// 누적값 (TSC 틱 단위 시간, 읽기·쓰기 횟수)
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub busy_tsc: u64,
    pub reads: u32,
    pub writes: u32,
}

pub fn totals() -> Totals {
    Totals { busy_tsc: BUSY_TSC.load(Relaxed), reads: READS.load(Relaxed), writes: WRITES.load(Relaxed) }
}

/// 최근 기록을 오래된 것부터 `out` 에 채우고 개수를 돌려준다.
pub fn recent(out: &mut [Entry; RING_N]) -> usize {
    let next = RING_NEXT.load(Relaxed);
    let cnt = (next as usize).min(RING_N);
    let first = next as usize - cnt;
    for (i, o) in out.iter_mut().enumerate().take(cnt) {
        let s = &RING[(first + i) % RING_N];
        let meta = s.meta.load(Relaxed);
        let mut p = [0u8; 40];
        for (j, a) in s.path.iter().enumerate() {
            p[j * 8..j * 8 + 8].copy_from_slice(&a.load(Relaxed).to_le_bytes());
        }
        *o = Entry { at: s.at.load(Relaxed), dur: s.dur.load(Relaxed), write: meta & 1 != 0, path: p, plen: ((meta >> 8) as usize).min(40) };
    }
    cnt
}

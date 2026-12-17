// made in Kim.T.W. 수정일 : 2026-11-24
//! 버퍼 풀 + 반환 링 — 코어 사이에 큰 데이터(화면 프레임·소리 블록)를 **복사·할당·공유 없이** 넘긴다.
//!
//! 기획안 결정 C ②(더블 버퍼 + 세대 번호)와 §8-4 "버퍼 풀 + 반환 링"을 한 구조로 만든 것:
//! - 버퍼 `N`개를 미리 잡아 둔다(정적 자리, 프레임 경로 할당 0 — 결정 F).
//! - **쓰는 쪽**은 빈 버퍼를 받아(`acquire`) 채운 뒤 세대 번호와 함께 내보낸다(`publish`).
//! - **읽는 쪽**은 다 찬 버퍼를 받아(`take` / `take_latest`) 읽고, 손잡이를 놓으면 빈 버퍼 링으로 **되돌아간다**.
//! - 버퍼 번호는 두 개의 한쪽 쓰기 링([`SpscRing`])으로만 오간다: 빈 링(읽는 쪽 → 쓰는 쪽), 찬 링(쓰는 쪽 → 읽는 쪽).
//!   그래서 **한 버퍼는 언제나 한 쪽만 가진다**(소유권 이동). 락도, 같은 메모리를 동시에 만지는 일도 없다.
//! - `N = 2`이면 더블 버퍼, `N = 3`이면 쓰는 쪽이 읽는 쪽을 기다리지 않는 트리플 버퍼.
//! - 쓰는 쪽이 빈 버퍼를 못 받으면(읽는 쪽이 다 쥐고 있음) `None` — 기다리거나 그 프레임을 건너뛴다(속도 조절 신호).

use crate::ring::{Consumer, Producer, SpscRing};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

/// 버퍼 `N`개짜리 풀. `static`으로 만든다.
pub struct BufPool<T, const N: usize> {
    bufs: UnsafeCell<[T; N]>,
    /// 빈 버퍼 번호: 읽는 쪽이 넣고 쓰는 쪽이 꺼낸다.
    free: SpscRing<usize, N>,
    /// 다 찬 버퍼 (번호, 세대): 쓰는 쪽이 넣고 읽는 쪽이 꺼낸다.
    full: SpscRing<(usize, u64), N>,
    /// 살아 있는 손잡이 수 (0이면 다시 나눌 수 있음 — 리셋·기종 변경 뒤 다시 쓰기).
    handles: AtomicU8,
}

// SAFETY: 버퍼 하나는 번호가 링을 통해 넘어간 쪽만 만진다(acquire/publish/take/drop 규약). 링이 Release/Acquire 로
// 번호를 넘기므로, 앞 주인의 쓰기는 다음 주인이 번호를 받은 뒤에 보인다.
unsafe impl<T: Send, const N: usize> Sync for BufPool<T, N> {}

impl<T: Copy + Send, const N: usize> BufPool<T, N> {
    /// 모든 버퍼를 `init`으로 채운 풀.
    pub const fn new(init: T) -> Self {
        assert!(N >= 2, "버퍼는 2개 이상");
        Self { bufs: UnsafeCell::new([init; N]), free: SpscRing::new(), full: SpscRing::new(), handles: AtomicU8::new(0) }
    }
}

impl<T, const N: usize> BufPool<T, N> {
    fn slot(&self, i: usize) -> *mut T {
        debug_assert!(i < N);
        // SAFETY: i < N. 배열 전체가 아니라 칸 하나의 포인터만 만든다(다른 칸을 다른 코어가 쓰는 중일 수 있음).
        unsafe { (self.bufs.get() as *mut T).add(i) }
    }
}

impl<T: Send, const N: usize> BufPool<T, N> {
    /// 쓰는 쪽·읽는 쪽 손잡이. 이미 나눠져 있으면 `None`. 두 손잡이가 모두 사라지면 다시 나눌 수 있고,
    /// 그때 모든 버퍼가 다시 비어 있는 상태로 시작한다(내용은 지난 값 그대로).
    pub fn split(&self) -> Option<(Writer<'_, T, N>, Reader<'_, T, N>)> {
        if self.handles.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return None;
        }
        // 두 링의 손잡이는 Writer·Reader 가 가지므로, 둘 다 사라졌으면 링도 다시 나눌 수 있다(남은 번호는 링이 버림).
        let (Some((free_p, free_c)), Some((full_p, full_c))) = (self.free.split(), self.full.split()) else {
            self.handles.store(0, Ordering::Release);
            return None;
        };
        for i in 0..N {
            // 링 크기가 N 이라 넘치지 않는다.
            let _ = free_p.push(i);
        }
        Some((Writer { pool: self, free: free_c, full: full_p }, Reader { pool: self, full: full_c, free: free_p }))
    }
}

/// 쓰는 쪽 (하나뿐, 다른 코어로 보낼 수 있음).
pub struct Writer<'a, T, const N: usize> {
    pool: &'a BufPool<T, N>,
    free: Consumer<'a, usize, N>,
    full: Producer<'a, (usize, u64), N>,
}

impl<T, const N: usize> Drop for Writer<'_, T, N> {
    fn drop(&mut self) {
        self.pool.handles.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 쓰는 중인 버퍼. [`Writer::publish`]로 내보내거나, 그냥 놓으면 빈 버퍼로 되돌린다(아무도 안 봄).
pub struct WriteBuf<'w, 'a, T, const N: usize> {
    w: &'w Writer<'a, T, N>,
    idx: usize,
    published: bool,
}

impl<'a, T: Send, const N: usize> Writer<'a, T, N> {
    /// 빈 버퍼 하나. 없으면 `None`(읽는 쪽이 다 쥐고 있음 → 기다리거나 이번 프레임 건너뛰기).
    pub fn acquire(&self) -> Option<WriteBuf<'_, 'a, T, N>> {
        self.free.pop().map(|idx| WriteBuf { w: self, idx, published: false })
    }

    /// 다 쓴 버퍼를 세대 번호(예: 프레임 번호)와 함께 읽는 쪽에 내보낸다.
    pub fn publish(&self, mut b: WriteBuf<'_, 'a, T, N>, generation: u64) {
        b.published = true;
        // 찬 링 크기가 N 이고 버퍼는 N 개뿐이라 넘치지 않는다.
        let _ = self.full.push((b.idx, generation));
    }
}

impl<T, const N: usize> core::ops::Deref for WriteBuf<'_, '_, T, N> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: 이 버퍼 번호는 지금 쓰는 쪽만 가진다.
        unsafe { &*self.w.pool.slot(self.idx) }
    }
}

impl<T, const N: usize> core::ops::DerefMut for WriteBuf<'_, '_, T, N> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: 위와 같음. &mut self 라 이 손잡이를 통한 참조도 하나뿐.
        unsafe { &mut *self.w.pool.slot(self.idx) }
    }
}

impl<T, const N: usize> Drop for WriteBuf<'_, '_, T, N> {
    fn drop(&mut self) {
        if !self.published {
            // 내보내지 않은 버퍼는 빈 버퍼로 되돌릴 길이 쓰는 쪽에는 없다(빈 링은 읽는 쪽이 넣는 링).
            // 그래서 "찬 링에 세대 u64::MAX 로" 넣어 읽는 쪽이 읽지 않고 바로 되돌리게 한다.
            let _ = self.w.full.push((self.idx, u64::MAX));
        }
    }
}

/// 읽는 쪽 (하나뿐, 다른 코어로 보낼 수 있음).
pub struct Reader<'a, T, const N: usize> {
    pool: &'a BufPool<T, N>,
    full: Consumer<'a, (usize, u64), N>,
    free: Producer<'a, usize, N>,
}

impl<T, const N: usize> Drop for Reader<'_, T, N> {
    fn drop(&mut self) {
        self.pool.handles.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 읽는 중인 버퍼. 놓으면 빈 버퍼 링으로 되돌아간다(반환 링).
pub struct ReadBuf<'r, 'a, T, const N: usize> {
    r: &'r Reader<'a, T, N>,
    idx: usize,
    generation: u64,
}

impl<'a, T: Send, const N: usize> Reader<'a, T, N> {
    fn give_back(&self, idx: usize) {
        // 빈 링 크기가 N 이라 넘치지 않는다.
        let _ = self.free.push(idx);
    }

    /// 다음으로 찬 버퍼(내보낸 순서대로). 없으면 `None`.
    pub fn take(&self) -> Option<ReadBuf<'_, 'a, T, N>> {
        loop {
            let (idx, generation) = self.full.pop()?;
            if generation == u64::MAX {
                self.give_back(idx); // 쓰는 쪽이 버린 버퍼
                continue;
            }
            return Some(ReadBuf { r: self, idx, generation });
        }
    }

    /// 가장 최근에 찬 버퍼 하나만(앞의 것은 읽지 않고 되돌림). 화면처럼 "최신 것만 보면 되는" 경우.
    pub fn take_latest(&self) -> Option<ReadBuf<'_, 'a, T, N>> {
        let mut best = self.take()?;
        while let Some(next) = self.take() {
            best = next; // 앞의 것은 drop 되며 되돌아간다
        }
        Some(best)
    }
}

impl<T, const N: usize> ReadBuf<'_, '_, T, N> {
    /// 쓰는 쪽이 붙인 세대 번호.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

impl<T, const N: usize> core::ops::Deref for ReadBuf<'_, '_, T, N> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: 이 버퍼 번호는 지금 읽는 쪽만 가진다(쓰는 쪽은 번호를 되돌려 받기 전에는 못 만짐).
        unsafe { &*self.r.pool.slot(self.idx) }
    }
}

impl<T, const N: usize> Drop for ReadBuf<'_, '_, T, N> {
    fn drop(&mut self) {
        let _ = self.r.free.push(self.idx);
    }
}


// made in Kim.T.W. 수정일 : 2026-12-21
//! 한쪽만 쓰는 고정 크기 링 (결정 C ①, §8-4 "유한 링의 차 있는 정도가 속도 신호").
//!
//! [`SpscRing::split`]은 한 번에 한 쌍의 손잡이만 준다. [`Producer`]·[`Consumer`]는 다른 코어로
//! 보낼 수 있지만(`Send`) 나눠 가질 수는 없어서(`!Sync`, 복제 없음) **쓰는 쪽·읽는 쪽이 늘 하나**다.
//! 두 손잡이가 모두 사라지면 남은 값을 버리고 다시 나눌 수 있다.

use core::cell::{Cell, UnsafeCell};
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

#[repr(align(64))]
struct Pad(AtomicUsize);

pub struct SpscRing<T, const N: usize> {
    buf: [UnsafeCell<MaybeUninit<T>>; N],
    /// 읽는 쪽이 다음에 읽을 번호 (읽는 쪽만 씀)
    head: Pad,
    /// 쓰는 쪽이 다음에 쓸 번호 (쓰는 쪽만 씀)
    tail: Pad,
    /// 살아 있는 손잡이 수 (0이면 다시 나눌 수 있음)
    handles: AtomicU8,
}

// SAFETY: 칸 하나는 쓰는 쪽이 tail 을 올리기 전까지만 쓰고, 읽는 쪽은 그 뒤(Acquire)에만 읽는다.
unsafe impl<T: Send, const N: usize> Sync for SpscRing<T, N> {}

impl<T: Copy + Send, const N: usize> Default for SpscRing<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Send, const N: usize> SpscRing<T, N> {
    pub const fn new() -> Self {
        assert!(N > 0);
        Self {
            buf: [const { UnsafeCell::new(MaybeUninit::uninit()) }; N],
            head: Pad(AtomicUsize::new(0)),
            tail: Pad(AtomicUsize::new(0)),
            handles: AtomicU8::new(0),
        }
    }

    /// 쓰는 쪽·읽는 쪽 손잡이. 이미 나눠져 있으면 `None`.
    pub fn split(&self) -> Option<(Producer<'_, T, N>, Consumer<'_, T, N>)> {
        if self.handles.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return None;
        }
        // 이전 손잡이가 모두 사라진 뒤에만 여기 온다 → 지금은 이 호출만 링을 만진다. 남은 값을 버린다.
        // (손잡이 Drop 에서 하면 "수 줄이기"와 "되감기" 사이에 split 이 끼어들어 head 가 뒤로 갈 수 있었다.)
        self.head.0.store(self.tail.0.load(Ordering::Acquire), Ordering::Release);
        Some((Producer { r: self, _not_sync: PhantomData }, Consumer { r: self, _not_sync: PhantomData }))
    }

    /// 들어 있는 개수 (진단용 — 두 쪽이 움직이는 중이면 대략값).
    pub fn len(&self) -> usize {
        self.tail.0.load(Ordering::Acquire).wrapping_sub(self.head.0.load(Ordering::Acquire))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 쓰는 쪽 (하나뿐).
pub struct Producer<'a, T, const N: usize> {
    r: &'a SpscRing<T, N>,
    _not_sync: PhantomData<Cell<()>>,
}

impl<T: Copy + Send, const N: usize> Producer<'_, T, N> {
    /// 넣는다. 가득 차면 `Err(v)` — 부르는 쪽이 기다리거나(속도 조절) 버린다.
    pub fn push(&self, v: T) -> Result<(), T> {
        let r = self.r;
        let t = r.tail.0.load(Ordering::Relaxed);
        let h = r.head.0.load(Ordering::Acquire);
        if t.wrapping_sub(h) >= N {
            return Err(v);
        }
        // SAFETY: t 번 칸은 아직 읽는 쪽에 공개되지 않았다(tail 을 올리기 전).
        unsafe { (*r.buf[t % N].get()).write(v) };
        r.tail.0.store(t.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// 빈 칸 수.
    pub fn free(&self) -> usize {
        N - self.r.len().min(N)
    }
}

impl<T, const N: usize> Drop for Producer<'_, T, N> {
    fn drop(&mut self) {
        // 손잡이 수만 줄인다. 남은 값은 다음 split 이 버린다.
        self.r.handles.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 읽는 쪽 (하나뿐).
pub struct Consumer<'a, T, const N: usize> {
    r: &'a SpscRing<T, N>,
    _not_sync: PhantomData<Cell<()>>,
}

impl<T: Copy + Send, const N: usize> Consumer<'_, T, N> {
    /// 꺼낸다. 비었으면 `None`.
    pub fn pop(&self) -> Option<T> {
        let r = self.r;
        let h = r.head.0.load(Ordering::Relaxed);
        let t = r.tail.0.load(Ordering::Acquire);
        if h == t {
            return None;
        }
        // SAFETY: h 번 칸은 쓰는 쪽이 tail 을 올리며(Release) 공개했고, head 를 올리기 전까지 쓰는 쪽은 안 건드린다.
        let v = unsafe { (*r.buf[h % N].get()).assume_init_read() };
        r.head.0.store(h.wrapping_add(1), Ordering::Release);
        Some(v)
    }

    /// 다음에 꺼낼 것을 꺼내지 않고 본다. 비었으면 `None`.
    pub fn peek(&self) -> Option<T> {
        let r = self.r;
        let h = r.head.0.load(Ordering::Relaxed);
        let t = r.tail.0.load(Ordering::Acquire);
        if h == t {
            return None;
        }
        // SAFETY: `pop` 과 같다 (h 번 칸은 공개됐고 head 를 안 올렸으니 쓰는 쪽이 안 건드림). T 는 Copy 라 복사해 읽어도 칸은 그대로
        Some(unsafe { (*r.buf[h % N].get()).assume_init_read() })
    }
}

impl<T, const N: usize> Drop for Consumer<'_, T, N> {
    fn drop(&mut self) {
        self.r.handles.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 큰 값을 **옮기지 않고 칸 안에서** 쓰고 읽는 한쪽만 쓰는 링 (MIDI 음원 일꾼의 입력 줄·소리 줄 — 칸 하나가 수십 KiB).
///
/// [`SlotRing::split`]은 `&mut` 로 빌려 손잡이 한 쌍을 주므로 쓰는 쪽·읽는 쪽이 늘 하나다.
pub struct SlotRing<T, const N: usize> {
    buf: UnsafeCell<[T; N]>,
    head: Pad,
    tail: Pad,
}

// SAFETY: 칸 하나는 쓰는 쪽이 tail 을 올리기 전까지만 쓰고(Release), 읽는 쪽은 그 뒤(Acquire)부터 head 를 올릴 때까지만 만진다.
unsafe impl<T: Send, const N: usize> Sync for SlotRing<T, N> {}

impl<T: Send, const N: usize> SlotRing<T, N> {
    pub const fn new(init: [T; N]) -> Self {
        assert!(N > 0);
        Self { buf: UnsafeCell::new(init), head: Pad(AtomicUsize::new(0)), tail: Pad(AtomicUsize::new(0)) }
    }

    /// 쓰는 쪽·읽는 쪽 손잡이 (빈 링으로 시작). 링을 `&mut` 로 빌리므로 한 번에 한 쌍뿐이다
    pub fn split(&mut self) -> (SlotTx<'_, T, N>, SlotRx<'_, T, N>) {
        *self.head.0.get_mut() = 0;
        *self.tail.0.get_mut() = 0;
        let r: &Self = self;
        (SlotTx { r, _not_sync: PhantomData }, SlotRx { r, _not_sync: PhantomData })
    }

    fn len(&self) -> usize {
        self.tail.0.load(Ordering::Acquire).wrapping_sub(self.head.0.load(Ordering::Acquire))
    }

    /// `at` 번 칸의 주소 (배열 전체의 참조는 만들지 않음 — 다른 칸을 다른 코어가 만지고 있을 수 있다)
    fn cell(&self, at: usize) -> *mut T {
        // SAFETY: at % N 은 배열 안
        unsafe { self.buf.get().cast::<T>().add(at % N) }
    }
}

/// [`SlotRing`] 의 쓰는 쪽 (하나뿐)
pub struct SlotTx<'a, T, const N: usize> {
    r: &'a SlotRing<T, N>,
    _not_sync: PhantomData<Cell<()>>,
}

impl<T: Send, const N: usize> SlotTx<'_, T, N> {
    /// 아직 읽히지 않고 들어 있는 칸 수
    pub fn len(&self) -> usize {
        self.r.len().min(N)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn free(&self) -> usize {
        N - self.len()
    }

    /// 다음에 쓸 빈 칸 (가득 차면 `None`). 지난번에 읽힌 값이 남아 있으니 필요한 것은 모두 다시 쓰고 [`SlotTx::commit`]
    pub fn slot(&mut self) -> Option<&mut T> {
        let t = self.r.tail.0.load(Ordering::Relaxed);
        if t.wrapping_sub(self.r.head.0.load(Ordering::Acquire)) >= N {
            return None;
        }
        // SAFETY: t 번 칸은 아직 읽는 쪽에 공개되지 않았다. 손잡이가 하나이고 `&mut self` 를 빌리므로 겹치는 참조가 없다
        Some(unsafe { &mut *self.r.cell(t) })
    }

    /// [`SlotTx::slot`] 으로 쓴 칸을 읽는 쪽에 내놓는다 (빈 칸이 없으면 아무 일도 안 함)
    pub fn commit(&mut self) {
        if self.free() > 0 {
            let t = self.r.tail.0.load(Ordering::Relaxed);
            self.r.tail.0.store(t.wrapping_add(1), Ordering::Release);
        }
    }
}

/// [`SlotRing`] 의 읽는 쪽 (하나뿐)
pub struct SlotRx<'a, T, const N: usize> {
    r: &'a SlotRing<T, N>,
    _not_sync: PhantomData<Cell<()>>,
}

impl<T: Send, const N: usize> SlotRx<'_, T, N> {
    pub fn len(&self) -> usize {
        self.r.len().min(N)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 맨 앞 칸 (비었으면 `None`). 다 읽었으면 [`SlotRx::pop`]
    pub fn front(&mut self) -> Option<&mut T> {
        let h = self.r.head.0.load(Ordering::Relaxed);
        if h == self.r.tail.0.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: h 번 칸은 쓰는 쪽이 공개했고 head 를 올리기 전까지 쓰는 쪽은 안 건드린다. 손잡이가 하나이고 `&mut self` 를 빌린다
        Some(unsafe { &mut *self.r.cell(h) })
    }

    /// 맨 앞 칸을 비워 쓰는 쪽에 돌려준다 (비었으면 아무 일도 안 함)
    pub fn pop(&mut self) {
        if !self.is_empty() {
            let h = self.r.head.0.load(Ordering::Relaxed);
            self.r.head.0.store(h.wrapping_add(1), Ordering::Release);
        }
    }
}

#[allow(dead_code)]
fn _assert_traits() {
    fn send<X: Send>() {}
    send::<Producer<'static, u64, 4>>();
    send::<Consumer<'static, u64, 4>>();
}


// made in Kim.T.W. 수정일 : 2026-11-28
//! 부팅 때 한 번 만든 'static 값을 화면 그리는 곳 어디서나 볼 수 있게 두는 칸 (`unsafe` 를 이 층에만 가둠).
//!
//! 쓰는 곳: USB 에서 읽은 글꼴(`fonts\*.x8f`)·아이콘(`Icons\*.png`) — 위층(`shell` 라이브러리)은 `forbid(unsafe_code)` 라
//! 'static 참조를 바꿔 끼울 수 있는 칸이 여기 있어야 한다. 값은 바뀌지 않는 `'static` 영역(`alloc_pages`)이고 칸은 포인터 하나라 원자적이다.

use core::sync::atomic::{AtomicPtr, Ordering};

/// `Option<&'static T>` 하나를 담는 칸 (읽기·바꾸기 모두 원자적)
pub struct StaticRef<T: 'static>(AtomicPtr<T>);

impl<T: Sync + 'static> StaticRef<T> {
    /// 빈 칸
    pub const fn new() -> Self {
        Self(AtomicPtr::new(core::ptr::null_mut()))
    }

    /// 칸에 넣거나(`Some`) 비운다(`None`)
    pub fn set(&self, v: Option<&'static T>) {
        self.0.store(v.map_or(core::ptr::null_mut(), |r| (r as *const T).cast_mut()), Ordering::Release);
    }

    /// 지금 칸의 값
    pub fn get(&self) -> Option<&'static T> {
        let p = self.0.load(Ordering::Acquire);
        // SAFETY: 칸에 들어가는 포인터는 `set` 이 받은 `&'static T` 뿐(또는 null)이고, 그 값은 끝까지 살아 있으며 공유 참조로만 쓰인다(`T: Sync`).
        unsafe { p.cast_const().as_ref() }
    }
}

impl<T: Sync + 'static> Default for StaticRef<T> {
    fn default() -> Self {
        Self::new()
    }
}


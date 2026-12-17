// made in Kim.T.W. 수정일 : 2026-11-28
//! 받은 바이트 영역(보통 `alloc_pages` 의 'static 페이지)에 값을 놓아 그 값의 참조로 바꾸는 안전한 함수 (구조조정 P4 단계 4).
//!
//! 셸은 큰 장치·버퍼(칩·합성기·하드 캐시 …)를 스택에 두지 않으려고 페이지를 따로 잡아 그 자리에 값을 쓴다. 그 `unsafe`
//! (포인터 바꾸기·`write`·`from_raw_parts_mut`)를 이 층에만 두고, 위층(`shell`)은 `deny(unsafe_code)` 로 이 함수만 부른다.
//! 영역 빌림(`&'a mut [u8]`)을 통째로 넘겨받으므로 같은 영역을 다른 데서 다시 볼 수 없고, 놓은 값은 버려지지 않는다(drop 없음 — 'static 영역에 끝까지 둠).

use core::mem::size_of;

/// `buf` 앞에 `v` 를 놓고 그 참조를 준다. 영역이 작거나 정렬이 맞지 않으면 `v` 를 돌려준다.
pub fn place<T>(buf: &mut [u8], v: T) -> Result<&mut T, T> {
    let p = buf.as_mut_ptr().cast::<T>();
    if buf.len() < size_of::<T>() || !p.is_aligned() {
        return Err(v);
    }
    // SAFETY: `p` 는 길이·정렬을 확인한 `buf` 의 앞이고, `buf` 의 배타 빌림을 결과가 그대로 이어받는다(수명 'a). 한 번만 쓴다.
    unsafe {
        p.write(v);
        Ok(&mut *p)
    }
}

/// `buf` 앞에 `v` 의 사본 `n` 개를 깔아 조각으로 준다 (0 바이트가 유효하다고 보장 못 하는 타입용). 작거나 정렬이 안 맞으면 `None`.
pub fn place_filled<T: Copy>(buf: &mut [u8], n: usize, v: T) -> Option<&mut [T]> {
    let p = buf.as_mut_ptr().cast::<T>();
    if !p.is_aligned() || buf.len() < n.checked_mul(size_of::<T>())? {
        return None;
    }
    for i in 0..n {
        // SAFETY: `i < n` 이고 `n` 칸이 `buf` 안에 들어감을 위에서 확인했다. 칸마다 한 번씩만 쓴다.
        unsafe { p.add(i).write(v) };
    }
    // SAFETY: `n` 칸을 모두 유효한 `T` 로 채웠고, `buf` 의 배타 빌림을 결과가 이어받는다.
    Some(unsafe { core::slice::from_raw_parts_mut(p, n) })
}

/// 0 바이트가 유효한 값인 타입 (정수와 그 배열). 이 크레이트 밖에서는 구현할 수 없다(봉인).
pub trait Zeroable: sealed::Sealed + Sized {}

mod sealed {
    pub trait Sealed {}
}

macro_rules! zeroable {
    ($($t:ty),*) => {$(impl sealed::Sealed for $t {} impl Zeroable for $t {})*};
}
zeroable!(u8, i8, u16, i16, u32, i32, u64, i64, usize, isize);
impl<T: Zeroable, const N: usize> sealed::Sealed for [T; N] {}
impl<T: Zeroable, const N: usize> Zeroable for [T; N] {}

/// `buf` 의 앞을 정수(또는 그 배열) `T` 의 조각 `n` 개로 본다 — 내용은 그대로라 0 으로 채운 새 페이지면 모두 0. 작거나 정렬이 안 맞으면 `None`.
pub fn zeroed_slice<T: Zeroable>(buf: &mut [u8], n: usize) -> Option<&mut [T]> {
    let need = n.checked_mul(size_of::<T>())?;
    if buf.len() < need || !buf.as_ptr().cast::<T>().is_aligned() {
        return None;
    }
    let b = &mut buf[..need];
    // SAFETY: `T: Zeroable` 는 정수·그 배열뿐이라 어떤 바이트 값도 유효하다(영역 내용은 그대로 — `alloc_pages` 영역이면 0). 길이·정렬을 확인했다.
    let (pre, mid, _) = unsafe { b.align_to_mut::<T>() };
    if !pre.is_empty() || mid.len() < n {
        return None;
    }
    Some(&mut mid[..n])
}


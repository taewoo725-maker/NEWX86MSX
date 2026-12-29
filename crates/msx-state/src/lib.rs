// made in Kim.T.W. 수정일 : 2026-11-28
//! 상태 저장의 바탕 — 필드 방문 트레이트(`Field`·`Visit`)와 원시 값(`Prim`)·값 줄(`Leaf`/`Sl`)·`st_fields!` (구조조정 P2).
//!
//! 원래 `msx-core/src/state.rs` 의 앞부분이다. 칩 크레이트(`msx-audio`·`msx-video`)가 자기 구조체의 [`Field`] 를 구현해야 하므로
//! msx-core 아래 층으로 떼었다(새 크레이트는 msx-core 에 의존하지 않음). 저장·크기 세기·불러오기(`Saver`·`Loader`)와 파일 형식은 msx-core 의 `state` 에 그대로 있고,
//! msx-core 는 이것들을 `msx_core::state::*` 로 다시 내보낸다(셸·다른 크레이트의 길은 그대로). 동작은 옮기기 전과 같다.
#![no_std]
#![forbid(unsafe_code)]

/// 값 하나의 종류(기록의 종류 바이트)
pub trait Prim: Copy {
    const KIND: u8;
    const SIZE: usize;
    fn put(self, b: &mut [u8]);
    fn get(b: &[u8]) -> Self;
}

macro_rules! prim_int {
    ($($t:ty = $k:expr),* $(,)?) => {$(
        impl Prim for $t {
            const KIND: u8 = $k;
            const SIZE: usize = core::mem::size_of::<$t>();
            fn put(self, b: &mut [u8]) {
                b.copy_from_slice(&self.to_le_bytes());
            }
            fn get(b: &[u8]) -> Self {
                let mut a = [0u8; core::mem::size_of::<$t>()];
                a.copy_from_slice(b);
                <$t>::from_le_bytes(a)
            }
        }
        impl Field for $t {
            fn st(&mut self, v: &mut dyn Visit, name: &str) {
                v.leaf(name, &mut Sl(core::slice::from_mut(self)));
            }
        }
    )*};
}
prim_int!(u8 = 1, i8 = 2, u16 = 3, i16 = 4, u32 = 5, i32 = 6, u64 = 7, i64 = 8);

/// `msx-types` 의 단위 새 타입(구조조정 P3-2 Wave 0): 기록은 **안쪽 정수와 똑같다**(같은 `KIND`·`SIZE`·바이트).
/// 그래서 칩·기계 필드를 맨 정수에서 새 타입으로 바꿔도 R 형식 상태 파일과 9.0.23 `.sta` 가져오기 결과가 바이트까지 같다.
macro_rules! prim_newtype {
    ($($t:ty: $inner:ty),* $(,)?) => {$(
        impl Prim for $t {
            const KIND: u8 = <$inner as Prim>::KIND;
            const SIZE: usize = <$inner as Prim>::SIZE;
            fn put(self, b: &mut [u8]) {
                <$inner as Prim>::put(self.get(), b);
            }
            fn get(b: &[u8]) -> Self {
                <$t>::new(<$inner as Prim>::get(b))
            }
        }
        impl Field for $t {
            fn st(&mut self, v: &mut dyn Visit, name: &str) {
                v.leaf(name, &mut Sl(core::slice::from_mut(self)));
            }
        }
    )*};
}
prim_newtype!(
    msx_types::Cycles: u64,
    msx_types::Ticks: u64,
    msx_types::Samples: u32,
    msx_types::Addr16: u16,
    msx_types::Port: u16,
    msx_types::Bank: u16,
    msx_types::Rgb32: u32,
    msx_types::Lba: u64,
    msx_types::ClusterNo: u32,
);

impl Prim for bool {
    const KIND: u8 = 9;
    const SIZE: usize = 1;
    fn put(self, b: &mut [u8]) {
        b[0] = u8::from(self);
    }
    fn get(b: &[u8]) -> Self {
        b[0] != 0
    }
}
impl Field for bool {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(core::slice::from_mut(self)));
    }
}
impl Prim for f64 {
    const KIND: u8 = 10;
    const SIZE: usize = 8;
    fn put(self, b: &mut [u8]) {
        b.copy_from_slice(&self.to_bits().to_le_bytes());
    }
    fn get(b: &[u8]) -> Self {
        f64::from_bits(u64::get(b))
    }
}
impl Field for f64 {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(core::slice::from_mut(self)));
    }
}
/// `usize` 는 늘 64 비트로 적는다
impl Prim for usize {
    const KIND: u8 = 11;
    const SIZE: usize = 8;
    fn put(self, b: &mut [u8]) {
        (self as u64).put(b);
    }
    fn get(b: &[u8]) -> Self {
        u64::get(b) as usize
    }
}
impl Field for usize {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(core::slice::from_mut(self)));
    }
}

/// 같은 종류 값들의 줄 하나(기록 하나)
pub trait Leaf {
    fn kind(&self) -> u8;
    fn count(&self) -> usize;
    /// 파일의 값 `n` 개를 받을 수 있는가 (길이가 달라도 되는 것만 고쳐 씀 — 상태 저장의 메모리 영역)
    fn fits(&self, n: usize) -> bool {
        n == self.count()
    }
    fn elem(&self) -> usize;
    /// `out.len() == count * elem`
    fn put(&self, out: &mut [u8]);
    fn get(&mut self, src: &[u8]);
}

/// 값 줄 손잡이
pub struct Sl<'s, T>(pub &'s mut [T]);

impl<T: Prim> Leaf for Sl<'_, T> {
    fn kind(&self) -> u8 {
        T::KIND
    }
    fn count(&self) -> usize {
        self.0.len()
    }
    fn elem(&self) -> usize {
        T::SIZE
    }
    fn put(&self, out: &mut [u8]) {
        for (x, b) in self.0.iter().zip(out.chunks_exact_mut(T::SIZE)) {
            x.put(b);
        }
    }
    fn get(&mut self, src: &[u8]) {
        for (x, b) in self.0.iter_mut().zip(src.chunks_exact(T::SIZE)) {
            *x = T::get(b);
        }
    }
}

/// 방문하는 쪽: 저장(쓰기)·크기 세기·불러오기
pub trait Visit {
    /// 불러오는 중인가 (열거형을 바이트로 바꿔 적은 곳이 되돌릴 때)
    fn loading(&self) -> bool;
    /// 새 덩이 시작(앞 덩이는 닫힘)
    fn chunk(&mut self, tag: [u8; 4]);
    /// 이름 앞에 붙일 마디 (구조체 안으로)
    fn enter(&mut self, name: &str);
    fn leave(&mut self);
    fn leaf(&mut self, name: &str, l: &mut dyn Leaf);
}

/// 저장할 수 있는 것: 필드들을 이름과 함께 방문한다
pub trait Field {
    fn st(&mut self, v: &mut dyn Visit, name: &str);
}

impl<T: Prim, const N: usize> Field for [T; N] {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(&mut self[..]));
    }
}
impl<T: Prim, const N: usize, const M: usize> Field for [[T; N]; M] {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(self.as_flattened_mut()));
    }
}
impl<T: Prim, const N: usize, const M: usize, const K: usize> Field for [[[T; N]; M]; K] {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(self.as_flattened_mut().as_flattened_mut()));
    }
}
impl<T: Prim> Field for &mut [T] {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.leaf(name, &mut Sl(&mut self[..]));
    }
}
impl<A: Prim + Field, B: Prim + Field> Field for (A, B) {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.enter(name);
        self.0.st(v, "0");
        self.1.st(v, "1");
        v.leave();
    }
}

/// 구조체 배열: 이름 `name.0`, `name.1`, …
pub fn each<T: Field>(a: &mut [T], v: &mut dyn Visit, name: &str) {
    v.enter(name);
    for (i, x) in a.iter_mut().enumerate() {
        let mut b = [0u8; 8];
        x.st(v, idx(i, &mut b));
    }
    v.leave();
}

/// 배열 번호를 이름 마디로 (`0`, `1`, …). 구조체 배열 방문([`each`])과 칩 크레이트(FM Towns 채널 이름)가 쓴다.
pub fn idx(mut i: usize, b: &mut [u8; 8]) -> &str {
    let mut n = 8;
    loop {
        n -= 1;
        b[n] = b'0' + (i % 10) as u8;
        i /= 10;
        if i == 0 || n == 0 {
            break;
        }
    }
    core::str::from_utf8(&b[n..]).unwrap_or("?")
}

/// 열거형 필드: 바이트로 적고, 불러올 때 `from` 으로 되돌린다(모르는 값이면 그대로 둠)
pub fn en<T: Copy>(v: &mut dyn Visit, name: &str, x: &mut T, to: fn(T) -> u8, from: fn(u8) -> Option<T>) {
    let mut k = to(*x);
    k.st(v, name);
    if v.loading()
        && let Some(y) = from(k)
    {
        *x = y;
    }
}

/// 필드 여럿을 이름 그대로: `fields!(v, self, a, b, c)`
#[macro_export]
macro_rules! st_fields {
    ($v:expr, $s:expr; $($f:ident),* $(,)?) => {
        $( $crate::Field::st(&mut $s.$f, $v, stringify!($f)); )*
    };
}


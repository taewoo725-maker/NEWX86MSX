// made in Kim.T.W. 수정일 : 2026-11-28
//! 에뮬레이터 크레이트들이 함께 쓰는 단위 새 타입 (구조조정 P3-1, 개선안 §3-3).
//!
//! 지금 코드는 시간·주소·포트·색·섹터를 모두 맨 정수(`u64`·`u16`·`u8`·`u32`)로 넘기고, 단위를 바꿀 때마다 `as` 를 쓴다.
//! 이 크레이트는 그 값들에 이름을 붙인 얇은 껍데기만 둔다. 모두 `#[repr(transparent)]` 이고 메서드는 `#[inline]` 이라
//! 실행 비용은 0 이다(같은 기계어). 아무것에도 의존하지 않으며(no_std, `forbid(unsafe_code)`), 아직 다른 크레이트가 쓰지 않는다 —
//! 각 크레이트가 이 타입으로 옮겨 가는 일은 P3-2(`docs\구조조정_P3_계획_20261128.md`).
//!
//! 규칙:
//! - 단위가 다른 것끼리는 섞이지 않는다: `Cycles + Ticks`, `Cycles + u64` 는 컴파일되지 않는다. 맨 정수와는 `new`·`get`·`From` 으로만 오간다.
//! - 덧셈·뺄셈은 안쪽 정수와 똑같이 동작한다(`+`·`-` 는 정수의 `+`·`-` 그대로, `wrapping_*`·`saturating_*`·`checked_*` 도 같은 뜻).
//!   그래서 지금 코드를 이 타입으로 바꿔도 결과 비트가 같다.
//! - 값이 잘릴 수 있는 변환만 `TryFrom` 이고(예: `Lba` → `u32`), 넓어지는 변환은 `From` 이다. `as` 는 쓰지 않는다.
#![no_std]
#![forbid(unsafe_code)]

/// 안쪽 정수 하나를 감싼 새 타입과 공통 메서드(`new`·`get`·`ZERO`·`MAX`, 안쪽 정수와의 `From` 양방향)를 만든다.
macro_rules! newtype {
    ($(#[$m:meta])* $name:ident($t:ty)) => {
        $(#[$m])*
        #[repr(transparent)]
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
        pub struct $name($t);

        impl $name {
            /// 0
            pub const ZERO: Self = Self(0);
            /// 안쪽 정수의 가장 큰 값
            pub const MAX: Self = Self(<$t>::MAX);

            /// 맨 정수에서
            #[inline]
            pub const fn new(v: $t) -> Self {
                Self(v)
            }
            /// 맨 정수로
            #[inline]
            pub const fn get(self) -> $t {
                self.0
            }
        }

        impl From<$t> for $name {
            #[inline]
            fn from(v: $t) -> Self {
                Self(v)
            }
        }

        impl From<$name> for $t {
            #[inline]
            fn from(v: $name) -> $t {
                v.0
            }
        }
    };
}

/// 같은 단위끼리의 덧셈·뺄셈(`+ - += -=`)과 `wrapping_*`·`saturating_*`·`checked_*` 를 붙인다. 안쪽 정수의 연산 그대로.
macro_rules! arith {
    ($name:ident) => {
        impl core::ops::Add for $name {
            type Output = Self;
            #[inline]
            fn add(self, r: Self) -> Self {
                Self(self.0 + r.0)
            }
        }
        impl core::ops::Sub for $name {
            type Output = Self;
            #[inline]
            fn sub(self, r: Self) -> Self {
                Self(self.0 - r.0)
            }
        }
        impl core::ops::AddAssign for $name {
            #[inline]
            fn add_assign(&mut self, r: Self) {
                self.0 += r.0;
            }
        }
        impl core::ops::SubAssign for $name {
            #[inline]
            fn sub_assign(&mut self, r: Self) {
                self.0 -= r.0;
            }
        }

        impl $name {
            /// 넘치면 감아 돈다
            #[inline]
            pub const fn wrapping_add(self, r: Self) -> Self {
                Self(self.0.wrapping_add(r.0))
            }
            /// 모자라면 감아 돈다 (지금 코드의 `now.wrapping_sub(t)`)
            #[inline]
            pub const fn wrapping_sub(self, r: Self) -> Self {
                Self(self.0.wrapping_sub(r.0))
            }
            /// 넘치면 MAX
            #[inline]
            pub const fn saturating_add(self, r: Self) -> Self {
                Self(self.0.saturating_add(r.0))
            }
            /// 모자라면 0 (지금 코드의 `now.saturating_sub(since)`)
            #[inline]
            pub const fn saturating_sub(self, r: Self) -> Self {
                Self(self.0.saturating_sub(r.0))
            }
            /// 넘치면 `None`
            #[inline]
            pub const fn checked_add(self, r: Self) -> Option<Self> {
                match self.0.checked_add(r.0) {
                    Some(v) => Some(Self(v)),
                    None => None,
                }
            }
            /// 모자라면 `None`
            #[inline]
            pub const fn checked_sub(self, r: Self) -> Option<Self> {
                match self.0.checked_sub(r.0) {
                    Some(v) => Some(Self(v)),
                    None => None,
                }
            }
        }
    };
}

pub mod addr;
pub mod color;
pub mod disk;
pub mod time;

pub use addr::{Addr16, Bank, Port};
pub use color::Rgb32;
pub use disk::{ClusterNo, Lba};
pub use time::{Cycles, MSX_CLOCK_HZ, SAMPLE_RATE_HZ, Samples, Ticks};

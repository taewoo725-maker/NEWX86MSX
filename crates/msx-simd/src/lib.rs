// made in Kim.T.W. 수정일 : 2026-11-29
//! SIMD 커널 계층 (구조조정 개선안 §4-3, P1). `unsafe`·SIMD·asm 은 이 크레이트 안에만 두고, 밖에는 **안전한 함수만** 공개한다.
//!
//! - 고르기: 처음 한 번 [`Features::detect`](CPUID 1·7, AVX 계열은 OSXSAVE + XCR0 XMM·YMM) → 수준([`Level`]) 하나를 원자적으로 정함 →
//!   그 수준의 함수 포인터 표로 부른다. 셸은 부팅 때 [`init`] 을 부르고, 부르기 전에 커널이 먼저 불리면 그때 감지한다(결과는 같음).
//! - 모든 커널에 기준 [`scalar`] 판이 있고, SSE2·AVX2 판은 스칼라 판과 비트까지 같다(이 크레이트의 시험: 무작위 수만 줄·전수·경계·홀수 폭·정렬 안 된 주소).
//! - SIMD 판은 `global_asm!`(Win64 규약 함수)이다: UEFI 타깃은 소프트 플로트라 컴파일러가 SSE 를 꺼 두어 `core::arch` 내장 함수 +
//!   `#[target_feature]` 를 거절하기 때문(자세히는 `sse2.rs` 머리말). 호스트 시험도 같은 어셈을 돌린다.
//! - UEFI 빌드의 `memcpy`/`memset` 도 여기서 덮는다(ERMSB 면 `rep movsb/stosb` — `mem.rs`).
//! - 제품판에는 고르기 스위치가 없다. 시험판만 `force-scalar` feature(셸 `simd-scalar`)로 늘 스칼라(와 옛 memcpy 길)를 고를 수 있다.
//! - 공개 커널의 점은 [`msx_types::Rgb32`] 조각이다(구조조정 P3-2 Wave 2 B3). 커널 안쪽(스칼라·SSE2·AVX2 판과 그 비교 시험)은 맨 `u32` 그대로이고,
//!   두 모양 사이는 같은 메모리를 다시 보는 것뿐이다(`Rgb32` 는 `repr(transparent)` — [`as_rgb32`]).
//! - 커널 목록·검증·측정: `docs\msx-simd_설계_20261128.md`.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[cfg(not(target_arch = "x86_64"))]
compile_error!("msx-simd 는 x86-64 전용 (X86MSX 의 호스트·UEFI 타깃 모두 x86-64)");

pub mod aac;
mod avx2;
mod detect;
pub mod fx;
pub mod h264;
pub mod h264mc;
mod mem;
pub mod scalar;
mod sse2;

use core::sync::atomic::{AtomicU8, Ordering};

pub use detect::{Features, Regs};
pub use mem::erms_enabled;
use msx_types::Rgb32;

/// 고른 커널 묶음의 수준
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Level {
    /// 스칼라 Rust (기준 판)
    Scalar = 1,
    /// SSE2 (x86-64 기본)
    Sse2 = 2,
    /// AVX2 (CPUID + XCR0 YMM 확인)
    Avx2 = 3,
}

impl Level {
    /// 이름 (시험판 기록용)
    pub fn name(self) -> &'static str {
        match self {
            Level::Scalar => "scalar",
            Level::Sse2 => "sse2",
            Level::Avx2 => "avx2",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            3 => Level::Avx2,
            2 => Level::Sse2,
            _ => Level::Scalar,
        }
    }

    /// 기능 → 고를 수준 (순수 규칙: AVX2 → SSE2 → 스칼라. `force-scalar` 면 늘 스칼라)
    pub fn choose(f: Features) -> Self {
        if false {
            Level::Scalar
        } else if f.avx2 {
            Level::Avx2
        } else if f.sse2 {
            Level::Sse2
        } else {
            Level::Scalar
        }
    }
}

type YuvFn = fn(&[u8], &[u8], &[u8], &mut [u32], bool);
type PackFn = fn(&[u32], &mut [u8]);
type SumFn = fn(&[&[u8]], &mut [u16]);

/// 커널 함수 표 (수준마다 하나)
struct Kernels {
    yuv_to_rgb32: YuvFn,
    rgb32_to_v9_15: PackFn,
    sum_rows_u8: SumFn,
}

/// AVX2 판을 안전한 함수 포인터로 감싼 것. 이 함수들은 [`TABLES`] 의 AVX2 칸에만 있고, 그 칸은 [`Level::choose`] 가
/// `Features::avx2`(CPUID AVX2 + OSXSAVE + XCR0 YMM)일 때만 고른다 — 그래서 여기 닿았다면 AVX2 를 쓸 수 있다.
fn yuv_to_rgb32_avx2(y: &[u8], u: &[u8], v: &[u8], out: &mut [u32], hd: bool) {
    // SAFETY: 위 설명 — AVX2 칸은 감지로 AVX2 를 확인한 뒤에만 고른다.
    unsafe { avx2::yuv_to_rgb32(y, u, v, out, hd) }
}

fn rgb32_to_v9_15_avx2(rgb: &[u32], out: &mut [u8]) {
    // SAFETY: yuv_to_rgb32_avx2 와 같음.
    unsafe { avx2::rgb32_to_v9_15(rgb, out) }
}

fn sum_rows_u8_avx2(rows: &[&[u8]], out: &mut [u16]) {
    // SAFETY: yuv_to_rgb32_avx2 와 같음.
    unsafe { avx2::sum_rows_u8(rows, out) }
}

static TABLES: [Kernels; 3] = [
    Kernels { yuv_to_rgb32: scalar::yuv_to_rgb32, rgb32_to_v9_15: scalar::rgb32_to_v9_15, sum_rows_u8: scalar::sum_rows_u8 },
    Kernels { yuv_to_rgb32: sse2::yuv_to_rgb32, rgb32_to_v9_15: sse2::rgb32_to_v9_15, sum_rows_u8: sse2::sum_rows_u8 },
    Kernels { yuv_to_rgb32: yuv_to_rgb32_avx2, rgb32_to_v9_15: rgb32_to_v9_15_avx2, sum_rows_u8: sum_rows_u8_avx2 },
];

/// 0 = 아직 안 정함, 그 밖 = [`Level`] 값. 한 번 정하면 바뀌지 않는다
static LEVEL: AtomicU8 = AtomicU8::new(0);

/// CPU 기능을 감지해 커널 수준을 정한다(처음 한 번만 정해지고, 다시 불러도 같은 값). 셸이 부팅 때 부른다
pub fn init() -> Level {
    let f = Features::detect();
    // memcpy/memset 의 ERMSB 길 (UEFI 빌드에서만 C 이름으로 쓰임 — mem.rs). 강제 스칼라면 옛 3단 rep
    mem::set_erms(f.erms && !false);
    let want = Level::choose(f) as u8;
    match LEVEL.compare_exchange(0, want, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Level::from_u8(want),
        Err(cur) => Level::from_u8(cur),
    }
}

/// 지금 고른 수준 (아직 안 정했으면 여기서 감지)
pub fn level() -> Level {
    match LEVEL.load(Ordering::Acquire) {
        0 => init(),
        v => Level::from_u8(v),
    }
}

/// 이 코어에서 다시 감지한 CPU 기능 (시험판 기록용 — 고르기에는 [`init`] 이 정한 값을 씀)
pub fn features() -> Features {
    Features::detect()
}

/// 커널별로 쓰는 판 이름 (시험판 기록용)
pub fn kernel_names() -> &'static str {
    match level() {
        Level::Scalar => "yuv_to_rgb32=scalar rgb32_to_v9_15=scalar sum_rows_u8=scalar",
        Level::Sse2 => "yuv_to_rgb32=sse2 rgb32_to_v9_15=sse2 sum_rows_u8=sse2",
        Level::Avx2 => "yuv_to_rgb32=avx2 rgb32_to_v9_15=avx2 sum_rows_u8=avx2",
    }
}

#[inline]
fn table() -> &'static Kernels {
    &TABLES[level() as usize - 1]
}

/// `&[Rgb32]` 를 같은 메모리의 `&[u32]` 로 본다 (커널 안쪽은 맨 `u32` — 스칼라·SSE2·AVX2 판과 그 비교 시험이 그대로 쓰도록)
#[inline]
fn rgb_as_u32(s: &[Rgb32]) -> &[u32] {
    // SAFETY: `Rgb32` 는 `#[repr(transparent)] struct Rgb32(u32)`(msx-types `newtype!`) — 크기·정렬·비트 배치가 `u32` 와 같다.
    // 포인터·길이·수명은 원래 조각 그대로라 같은 메모리를 같은 길이만큼 빌린다.
    unsafe { core::slice::from_raw_parts(s.as_ptr().cast::<u32>(), s.len()) }
}

/// `&mut [Rgb32]` 를 같은 메모리의 `&mut [u32]` 로 본다
#[inline]
fn rgb_as_u32_mut(s: &mut [Rgb32]) -> &mut [u32] {
    // SAFETY: [`rgb_as_u32`] 와 같음(repr(transparent) 이라 배치가 같음). 거꾸로 `u32` 를 써 넣어도 `Rgb32` 는 모든 `u32` 값이 유효한 값이고
    // (안쪽 필드에 불변 조건 없음), 원래 `&mut` 를 이 함수가 빌리는 동안 다른 길로는 닿을 수 없다.
    unsafe { core::slice::from_raw_parts_mut(s.as_mut_ptr().cast::<u32>(), s.len()) }
}

/// 맨 `u32` 점 줄(0x00RRGGBB)을 같은 메모리의 [`Rgb32`] 줄로 본다 — 작업 메모리를 아직 `u32` 로 가진 쪽(`mmv9::V9Mem`)이 위 커널을 부를 때.
/// 복사 없음(같은 포인터·길이). 거꾸로(`Rgb32` → `u32`)는 공개하지 않는다
#[inline]
pub fn as_rgb32(s: &[u32]) -> &[Rgb32] {
    // SAFETY: [`rgb_as_u32`] 의 반대 방향 — `Rgb32` 는 `#[repr(transparent)]` 라 `u32` 와 배치가 같고, 모든 `u32` 값이 유효한 `Rgb32` 다.
    unsafe { core::slice::from_raw_parts(s.as_ptr().cast::<Rgb32>(), s.len()) }
}

/// [`as_rgb32`] 의 `&mut` 판
#[inline]
pub fn as_rgb32_mut(s: &mut [u32]) -> &mut [Rgb32] {
    // SAFETY: [`as_rgb32`] 와 같음. `Rgb32` 로 써 넣은 값도 그대로 `u32` 이고, 빌리는 동안 원래 `&mut` 로는 닿지 못한다.
    unsafe { core::slice::from_raw_parts_mut(s.as_mut_ptr().cast::<Rgb32>(), s.len()) }
}

/// YUV 한 줄 → [`Rgb32`](0x00RRGGBB) (V9990 영상 출력 `Player::rgb32`, 9.0.23 `v9_yuv2rgb`). `n` = 네 조각 중 가장 짧은 길이, 그 뒤 `out` 은 그대로.
/// 결과는 [`scalar::yuv_to_rgb32`] 와 비트까지 같다
#[inline]
pub fn yuv_to_rgb32(y: &[u8], u: &[u8], v: &[u8], out: &mut [Rgb32], hd: bool) {
    (table().yuv_to_rgb32)(y, u, v, rgb_as_u32_mut(out), hd)
}

/// [`Rgb32`](0x00RRGGBB) 한 줄 → V9990 화면 13 16비트 색(낮은 바이트 먼저) (`mmv9::frame_bar`, 9.0.23 `v9_pack15`). `n` = min(`rgb.len()`, `out.len()/2`).
/// 결과는 [`scalar::rgb32_to_v9_15`] 와 비트까지 같다
#[inline]
pub fn rgb32_to_v9_15(rgb: &[Rgb32], out: &mut [u8]) {
    (table().rgb32_to_v9_15)(rgb_as_u32(rgb), out)
}

/// 세로 합 `out[i] = Σ rows[k][i]` (u16 감아 더하기, `n` = min(`out.len()`, 각 줄 길이), 줄이 없으면 0) — 영상 상자 평균의 줄 먼저 더하기.
/// 결과는 [`scalar::sum_rows_u8`] 와 비트까지 같다
#[inline]
pub fn sum_rows_u8(rows: &[&[u8]], out: &mut [u16]) {
    (table().sum_rows_u8)(rows, out)
}

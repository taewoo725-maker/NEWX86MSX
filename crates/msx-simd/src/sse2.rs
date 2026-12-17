// made in Kim.T.W. 수정일 : 2026-11-28
//! SSE2 판 — `global_asm!` 함수(Win64 호출 규약)와 그 안전한 겉함수. 9.0.23 `v9_conv.asm` 과 같은 방식(워드 쌍 `pmaddwd`)으로 8점씩, 남는 점은 [`crate::scalar`].
//!
//! 왜 내장 함수(`core::arch` + `#[target_feature]`)가 아니라 어셈인가: UEFI 타깃 `x86_64-unknown-uefi` 는 소프트 플로트 ABI 라
//! 컴파일러 코드 생성에서 SSE 가 꺼져 있고(`--print cfg` 의 target_feature 는 `fxsr` 뿐), `#[target_feature(enable = "sse2")]` 를
//! "enabling the `sse` target feature on the current target is unsupported" 로 거절한다. 그러나 CPU·펌웨어는 SSE 를 켜 둔다
//! (UEFI 규격 x64: 펌웨어가 SSE 를 켬 — 9.0.23 C 도 같은 자리에서 SSE2 어셈을 씀). 그래서 함수 전체를 어셈으로 두고 Rust 는 부르기만 한다.
//! 호스트 시험도 **같은 어셈**을 돌리므로 시험한 코드 = 제품에 들어가는 코드.
//!
//! 레지스터: Win64 에서 xmm6~15 는 부른 쪽이 지켜 달라는 레지스터라 쓰면 스택에 저장·복원한다. rsi 도 같음.

use crate::scalar;

/// 색 변환 상수 (어셈이 오프셋으로 읽음 — 32 바이트 정렬이라 SSE 메모리 피연산자에 그대로 씀)
#[repr(C, align(32))]
pub(crate) struct YuvK {
    /// 워드 쌍 (298, kr) ×4 — R = y·298 + v·kr                      (+0)
    kr: [i16; 8],
    /// (298, kb) — B = y·298 + u·kb                                  (+16)
    kb: [i16; 8],
    /// (298, kg1) — G = y·298 + u·kg1 …                              (+32)
    kg1: [i16; 8],
    /// (kg2, 0) — … + v·kg2                                         (+48)
    kg2: [i16; 8],
    /// 16 ×8 (y−16)                                                  (+64)
    c16: [i16; 8],
    /// 128 ×8 (u·v −128)                                             (+80)
    c128: [i16; 8],
    /// 128 ×4 (반올림, 32비트)                                        (+96)
    r128: [i32; 4],
    /// 255 ×8 (AVX2 판의 자르기)                                       (+112)
    c255: [i16; 8],
}

const fn yuv_k(kr: i16, kb: i16, kg1: i16, kg2: i16) -> YuvK {
    YuvK {
        kr: [298, kr, 298, kr, 298, kr, 298, kr],
        kb: [298, kb, 298, kb, 298, kb, 298, kb],
        kg1: [298, kg1, 298, kg1, 298, kg1, 298, kg1],
        kg2: [kg2, 0, kg2, 0, kg2, 0, kg2, 0],
        c16: [16; 8],
        c128: [128; 8],
        r128: [128; 4],
        c255: [255; 8],
    }
}

/// SD 계수 (409·516·−100·−208) / HD 계수 (459·541·−55·−136) — [`scalar::yuv_to_rgb32_px`] 와 같은 값
pub(crate) static K_SD: YuvK = yuv_k(409, 516, -100, -208);
pub(crate) static K_HD: YuvK = yuv_k(459, 541, -55, -136);

/// V9990 15비트 묶기 가면 (32비트 칸 8개씩 — SSE2 는 앞 16 바이트만)
#[repr(C, align(32))]
pub(crate) struct PackK {
    b5: [u32; 8],
    r5: [u32; 8],
    g5: [u32; 8],
}

pub(crate) static K_PACK: PackK = PackK { b5: [0x1F; 8], r5: [0x3E0; 8], g5: [0x7C00; 8] };

/// 어셈 인자 (구조체 하나의 주소를 rcx 로)
#[repr(C)]
pub(crate) struct YuvArgs {
    pub y: *const u8,
    pub u: *const u8,
    pub v: *const u8,
    pub out: *mut u32,
    /// 묶음 수 (SSE2 = 8점, AVX2 = 16점)
    pub blocks: usize,
    pub k: *const YuvK,
}

#[repr(C)]
pub(crate) struct PackArgs {
    pub rgb: *const u32,
    pub out: *mut u8,
    pub blocks: usize,
    pub k: *const PackK,
}

#[repr(C)]
pub(crate) struct SumArgs {
    /// 줄 시작 주소 표
    pub rows: *const *const u8,
    pub nrows: usize,
    pub out: *mut u16,
    /// 묶음 수 (SSE2 = 16열, AVX2 = 32열)
    pub blocks: usize,
    /// 0 = 0 에서 시작, 1 = `out` 에 있던 값에 더함 (줄이 많아 나눠 부를 때)
    pub acc: usize,
}

// SAFETY(어셈 전체): 각 함수는 인자 구조체가 말하는 범위(묶음 수 × 묶음 크기)만 읽고 쓴다. Win64 규약을 지킨다(쓰는 xmm6~9·rsi 는 저장·복원,
// 스택은 저장 칸만, 방향 플래그 안 건드림). 정렬: 상수 표는 32 바이트 정렬, 자료는 movdqu/movq 로 정렬 요구 없음.
core::arch::global_asm!(
    ".text",
    ".p2align 4",
    ".globl msx_simd_yuv_sse2",
    "msx_simd_yuv_sse2:",
    "sub rsp, 72",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rax, qword ptr [rcx + 32]",
    "mov rdx, qword ptr [rcx + 40]",
    "test rax, rax",
    "jz 9f",
    "pxor xmm7, xmm7",
    "movdqa xmm8, xmmword ptr [rdx + 64]",
    "movdqa xmm9, xmmword ptr [rdx + 80]",
    "2:",
    "movq xmm0, qword ptr [r8]",
    "movq xmm1, qword ptr [r9]",
    "movq xmm2, qword ptr [r10]",
    "punpcklbw xmm0, xmm7",
    "punpcklbw xmm1, xmm7",
    "punpcklbw xmm2, xmm7",
    "psubw xmm0, xmm8", // y-16
    "psubw xmm1, xmm9", // u-128
    "psubw xmm2, xmm9", // v-128
    // R = (y,v)·(298,kr)
    "movdqa xmm3, xmm0",
    "punpcklwd xmm3, xmm2",
    "movdqa xmm4, xmm0",
    "punpckhwd xmm4, xmm2",
    "pmaddwd xmm3, xmmword ptr [rdx]",
    "pmaddwd xmm4, xmmword ptr [rdx]",
    "paddd xmm3, xmmword ptr [rdx + 96]",
    "paddd xmm4, xmmword ptr [rdx + 96]",
    "psrad xmm3, 8",
    "psrad xmm4, 8",
    "packssdw xmm3, xmm4",
    "packuswb xmm3, xmm3", // R 바이트 8개
    // B = (y,u)·(298,kb)
    "movdqa xmm4, xmm0",
    "punpcklwd xmm4, xmm1",
    "movdqa xmm5, xmm0",
    "punpckhwd xmm5, xmm1",
    "pmaddwd xmm4, xmmword ptr [rdx + 16]",
    "pmaddwd xmm5, xmmword ptr [rdx + 16]",
    "paddd xmm4, xmmword ptr [rdx + 96]",
    "paddd xmm5, xmmword ptr [rdx + 96]",
    "psrad xmm4, 8",
    "psrad xmm5, 8",
    "packssdw xmm4, xmm5",
    "packuswb xmm4, xmm4", // B 바이트 8개
    // G = (y,u)·(298,kg1) + (v,0)·(kg2,0)
    "movdqa xmm5, xmm0",
    "punpcklwd xmm5, xmm1",
    "punpckhwd xmm0, xmm1",
    "pmaddwd xmm5, xmmword ptr [rdx + 32]",
    "pmaddwd xmm0, xmmword ptr [rdx + 32]",
    "movdqa xmm6, xmm2",
    "punpcklwd xmm6, xmm7",
    "punpckhwd xmm2, xmm7",
    "pmaddwd xmm6, xmmword ptr [rdx + 48]",
    "pmaddwd xmm2, xmmword ptr [rdx + 48]",
    "paddd xmm5, xmm6",
    "paddd xmm0, xmm2",
    "paddd xmm5, xmmword ptr [rdx + 96]",
    "paddd xmm0, xmmword ptr [rdx + 96]",
    "psrad xmm5, 8",
    "psrad xmm0, 8",
    "packssdw xmm5, xmm0",
    "packuswb xmm5, xmm5", // G 바이트 8개
    // 0x00RRGGBB (바이트 순서 B G R 0)
    "punpcklbw xmm4, xmm5",
    "punpcklbw xmm3, xmm7",
    "movdqa xmm0, xmm4",
    "punpcklwd xmm0, xmm3",
    "punpckhwd xmm4, xmm3",
    "movdqu xmmword ptr [r11], xmm0",
    "movdqu xmmword ptr [r11 + 16], xmm4",
    "add r8, 8",
    "add r9, 8",
    "add r10, 8",
    "add r11, 32",
    "dec rax",
    "jnz 2b",
    "9:",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "add rsp, 72",
    "ret",
    // ---- 0x00RRGGBB → 15비트 (8점씩): b=(c>>3)&0x1F | (c>>14)&0x3E0 | (c>>1)&0x7C00, packssdw 로 워드 (값 ≤ 0x7FFF)
    ".p2align 4",
    ".globl msx_simd_pack15_sse2",
    "msx_simd_pack15_sse2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    "mov rdx, qword ptr [rcx + 24]",
    "test rax, rax",
    "jz 9f",
    "movdqa xmm5, xmmword ptr [rdx]",
    "2:",
    "movdqu xmm0, xmmword ptr [r8]",
    "movdqu xmm1, xmmword ptr [r8 + 16]",
    "movdqa xmm2, xmm0",
    "psrld xmm2, 3",
    "pand xmm2, xmm5",
    "movdqa xmm3, xmm0",
    "psrld xmm3, 14",
    "pand xmm3, xmmword ptr [rdx + 32]",
    "por xmm2, xmm3",
    "psrld xmm0, 1",
    "pand xmm0, xmmword ptr [rdx + 64]",
    "por xmm0, xmm2",
    "movdqa xmm2, xmm1",
    "psrld xmm2, 3",
    "pand xmm2, xmm5",
    "movdqa xmm3, xmm1",
    "psrld xmm3, 14",
    "pand xmm3, xmmword ptr [rdx + 32]",
    "por xmm2, xmm3",
    "psrld xmm1, 1",
    "pand xmm1, xmmword ptr [rdx + 64]",
    "por xmm1, xmm2",
    "packssdw xmm0, xmm1",
    "movdqu xmmword ptr [r9], xmm0",
    "add r8, 32",
    "add r9, 16",
    "dec rax",
    "jnz 2b",
    "9:",
    "ret",
    // ---- 세로 합 (16열씩): out[i] (+)= Σ rows[j][i]
    ".p2align 4",
    ".globl msx_simd_sumrows_sse2",
    "msx_simd_sumrows_sse2:",
    "push rsi",
    "mov rsi, qword ptr [rcx + 32]",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "xor eax, eax",
    "pxor xmm5, xmm5",
    "test r11, r11",
    "jz 9f",
    "2:",
    "test rsi, rsi",
    "jz 3f",
    "movdqu xmm0, xmmword ptr [r10]",
    "movdqu xmm1, xmmword ptr [r10 + 16]",
    "jmp 4f",
    "3:",
    "pxor xmm0, xmm0",
    "pxor xmm1, xmm1",
    "4:",
    "xor edx, edx",
    "test r9, r9",
    "jz 6f",
    "5:",
    "mov rcx, qword ptr [r8 + rdx*8]",
    "movdqu xmm2, xmmword ptr [rcx + rax]",
    "movdqa xmm3, xmm2",
    "punpcklbw xmm2, xmm5",
    "punpckhbw xmm3, xmm5",
    "paddw xmm0, xmm2",
    "paddw xmm1, xmm3",
    "inc rdx",
    "cmp rdx, r9",
    "jb 5b",
    "6:",
    "movdqu xmmword ptr [r10], xmm0",
    "movdqu xmmword ptr [r10 + 16], xmm1",
    "add rax, 16",
    "add r10, 32",
    "dec r11",
    "jnz 2b",
    "9:",
    "pop rsi",
    "ret",
);

unsafe extern "win64" {
    fn msx_simd_yuv_sse2(a: *const YuvArgs);
    fn msx_simd_pack15_sse2(a: *const PackArgs);
    fn msx_simd_sumrows_sse2(a: *const SumArgs);
}

/// [`scalar::yuv_to_rgb32`] 의 SSE2 판
pub fn yuv_to_rgb32(y: &[u8], u: &[u8], v: &[u8], out: &mut [u32], hd: bool) {
    let n = out.len().min(y.len()).min(u.len()).min(v.len());
    let blocks = n / 8;
    if blocks > 0 {
        let a = YuvArgs { y: y.as_ptr(), u: u.as_ptr(), v: v.as_ptr(), out: out.as_mut_ptr(), blocks, k: if hd { &K_HD } else { &K_SD } };
        // SAFETY: 어셈은 y·u·v 의 [0, 8·blocks) 바이트를 읽고 out 의 [0, 8·blocks) 칸을 쓴다 — 8·blocks ≤ n ≤ 각 조각 길이.
        // SSE2 는 x86-64 의 기본 기능이고 펌웨어·OS 가 켜 둔다 (이 판은 Features::sse2 일 때만 고름).
        unsafe { msx_simd_yuv_sse2(&a) }
    }
    let i = blocks * 8;
    scalar::yuv_to_rgb32(&y[i..n], &u[i..n], &v[i..n], &mut out[i..n], hd);
}

/// [`scalar::rgb32_to_v9_15`] 의 SSE2 판
pub fn rgb32_to_v9_15(rgb: &[u32], out: &mut [u8]) {
    let n = rgb.len().min(out.len() / 2);
    let blocks = n / 8;
    if blocks > 0 {
        let a = PackArgs { rgb: rgb.as_ptr(), out: out.as_mut_ptr(), blocks, k: &K_PACK };
        // SAFETY: rgb 의 [0, 8·blocks) 칸을 읽고 out 의 [0, 16·blocks) 바이트를 쓴다 — 8·blocks ≤ n.
        unsafe { msx_simd_pack15_sse2(&a) }
    }
    let i = blocks * 8;
    scalar::rgb32_to_v9_15(&rgb[i..n], &mut out[2 * i..2 * n]);
}

/// 한 번에 넘기는 줄 수 (스택의 주소 표 크기). 더 많으면 나눠 더함
pub(crate) const ROWS_PER_CALL: usize = 16;

/// 세로 합을 `blk` 열 묶음 어셈 `f` 로 (줄이 많으면 [`ROWS_PER_CALL`] 개씩 나눠 더함), 꼬리는 스칼라. SSE2·AVX2 판이 같이 씀
pub(crate) fn sum_rows_with(rows: &[&[u8]], out: &mut [u16], blk: usize, f: unsafe extern "win64" fn(*const SumArgs)) {
    let n = rows.iter().fold(out.len(), |n, r| n.min(r.len()));
    let blocks = n / blk;
    if blocks > 0 && !rows.is_empty() {
        for (gi, g) in rows.chunks(ROWS_PER_CALL).enumerate() {
            let mut ptrs = [core::ptr::null::<u8>(); ROWS_PER_CALL];
            for (p, r) in ptrs.iter_mut().zip(g) {
                *p = r.as_ptr();
            }
            let a = SumArgs { rows: ptrs.as_ptr(), nrows: g.len(), out: out.as_mut_ptr(), blocks, acc: usize::from(gi > 0) };
            // SAFETY: 어셈은 각 줄의 [0, blk·blocks) 바이트를 읽고 out 의 [0, blk·blocks) 칸을 읽고 쓴다 — blk·blocks ≤ n ≤ 각 줄·out 길이.
            // 주소 표는 g.len() 칸까지만 읽음. 호출 쪽(f 를 고른 곳)이 그 명령 집합을 쓸 수 있음을 보장한다.
            unsafe { f(&a) }
        }
    }
    let i = if rows.is_empty() { 0 } else { blocks * blk };
    tail_sum(rows, &mut out[i..n], i);
}

/// [`scalar::sum_rows_u8`] 의 SSE2 판 (16열씩)
pub fn sum_rows_u8(rows: &[&[u8]], out: &mut [u16]) {
    sum_rows_with(rows, out, 16, msx_simd_sumrows_sse2);
}

/// 꼬리: `out[k] = Σ rows[..][from + k]` (스칼라 판과 같은 감아 더하기)
fn tail_sum(rows: &[&[u8]], out: &mut [u16], from: usize) {
    out.fill(0);
    for r in rows {
        for (o, &b) in out.iter_mut().zip(&r[from..]) {
            *o = o.wrapping_add(u16::from(b));
        }
    }
}

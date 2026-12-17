// made in Kim.T.W. 수정일 : 2026-11-28
//! AVX2 판 — `global_asm!`(Win64) 16점·32열씩. [`crate::Features::avx2`](CPUID AVX2 + OSXSAVE + XCR0 YMM)일 때만 표에 들어가 불린다.
//! 어셈인 까닭은 [`crate::sse2`] 머리말과 같음(UEFI 타깃은 소프트 플로트라 `#[target_feature]` 를 거절).
//!
//! 256비트 풀기(unpack)·묶기(pack)는 128비트 반쪽마다 따로 움직인다: 풀기 뒤 묶기로 점 순서가 되돌아오고(점 0~15),
//! 마지막 합치기에서 반쪽을 `vperm2i128`/`vpermq` 로 바꿔 끼운다. 함수 끝에서 `vzeroupper`(SSE 코드로 돌아갈 때 느려짐 방지).
//! 남는 점은 SSE2 판(8점)과 스칼라 판으로.

use crate::sse2::{self, K_HD, K_PACK, K_SD, PackArgs, SumArgs, YuvArgs};

// SAFETY(어셈 전체): sse2.rs 와 같음 — 인자 구조체가 말하는 범위만 읽고 쓰며, Win64 규약을 지킨다(xmm6~9 아래 128비트는 저장·복원,
// ymm 위 절반은 Win64 에서 지킬 필요가 없음, 끝에 vzeroupper). VEX 메모리 피연산자는 정렬 요구 없음.
core::arch::global_asm!(
    ".text",
    ".p2align 4",
    ".globl msx_simd_yuv_avx2",
    "msx_simd_yuv_avx2:",
    "sub rsp, 72",
    "vmovdqu xmmword ptr [rsp], xmm6",
    "vmovdqu xmmword ptr [rsp + 16], xmm7",
    "vmovdqu xmmword ptr [rsp + 32], xmm8",
    "vmovdqu xmmword ptr [rsp + 48], xmm9",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rax, qword ptr [rcx + 32]",
    "mov rdx, qword ptr [rcx + 40]",
    "test rax, rax",
    "jz 9f",
    "vpxor xmm7, xmm7, xmm7", // ymm7 = 0 (VEX 128 은 위 절반을 0 으로)
    "vbroadcasti128 ymm8, xmmword ptr [rdx + 64]", // 16
    "vbroadcasti128 ymm9, xmmword ptr [rdx + 80]", // 128
    "2:",
    "vpmovzxbw ymm0, xmmword ptr [r8]",
    "vpmovzxbw ymm1, xmmword ptr [r9]",
    "vpmovzxbw ymm2, xmmword ptr [r10]",
    "vpsubw ymm0, ymm0, ymm8", // y-16
    "vpsubw ymm1, ymm1, ymm9", // u-128
    "vpsubw ymm2, ymm2, ymm9", // v-128
    // R
    "vbroadcasti128 ymm6, xmmword ptr [rdx]",
    "vpunpcklwd ymm3, ymm0, ymm2", // 점 0~3 | 8~11
    "vpunpckhwd ymm4, ymm0, ymm2", // 점 4~7 | 12~15
    "vpmaddwd ymm3, ymm3, ymm6",
    "vpmaddwd ymm4, ymm4, ymm6",
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 96]",
    "vpaddd ymm3, ymm3, ymm6",
    "vpaddd ymm4, ymm4, ymm6",
    "vpsrad ymm3, ymm3, 8",
    "vpsrad ymm4, ymm4, 8",
    "vpackssdw ymm3, ymm3, ymm4", // R 워드, 점 0~15 순서
    // B
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 16]",
    "vpunpcklwd ymm4, ymm0, ymm1",
    "vpunpckhwd ymm5, ymm0, ymm1",
    "vpmaddwd ymm4, ymm4, ymm6",
    "vpmaddwd ymm5, ymm5, ymm6",
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 96]",
    "vpaddd ymm4, ymm4, ymm6",
    "vpaddd ymm5, ymm5, ymm6",
    "vpsrad ymm4, ymm4, 8",
    "vpsrad ymm5, ymm5, 8",
    "vpackssdw ymm4, ymm4, ymm5", // B 워드
    // G
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 32]",
    "vpunpcklwd ymm5, ymm0, ymm1",
    "vpunpckhwd ymm0, ymm0, ymm1",
    "vpmaddwd ymm5, ymm5, ymm6",
    "vpmaddwd ymm0, ymm0, ymm6",
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 48]",
    "vpunpcklwd ymm1, ymm2, ymm7",
    "vpunpckhwd ymm2, ymm2, ymm7",
    "vpmaddwd ymm1, ymm1, ymm6",
    "vpmaddwd ymm2, ymm2, ymm6",
    "vpaddd ymm5, ymm5, ymm1",
    "vpaddd ymm0, ymm0, ymm2",
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 96]",
    "vpaddd ymm5, ymm5, ymm6",
    "vpaddd ymm0, ymm0, ymm6",
    "vpsrad ymm5, ymm5, 8",
    "vpsrad ymm0, ymm0, 8",
    "vpackssdw ymm5, ymm5, ymm0", // G 워드
    // 0~255 로 자르기 (워드 그대로)
    "vbroadcasti128 ymm6, xmmword ptr [rdx + 112]",
    "vpmaxsw ymm3, ymm3, ymm7",
    "vpminsw ymm3, ymm3, ymm6",
    "vpmaxsw ymm4, ymm4, ymm7",
    "vpminsw ymm4, ymm4, ymm6",
    "vpmaxsw ymm5, ymm5, ymm7",
    "vpminsw ymm5, ymm5, ymm6",
    // 워드 B | G<<8, 그다음 (BG, R) 를 32비트로
    "vpsllw ymm5, ymm5, 8",
    "vpor ymm4, ymm4, ymm5",
    "vpunpcklwd ymm0, ymm4, ymm3", // 점 0~3 | 8~11
    "vpunpckhwd ymm1, ymm4, ymm3", // 점 4~7 | 12~15
    "vperm2i128 ymm2, ymm0, ymm1, 0x20", // 점 0~7
    "vperm2i128 ymm0, ymm0, ymm1, 0x31", // 점 8~15
    "vmovdqu ymmword ptr [r11], ymm2",
    "vmovdqu ymmword ptr [r11 + 32], ymm0",
    "add r8, 16",
    "add r9, 16",
    "add r10, 16",
    "add r11, 64",
    "dec rax",
    "jnz 2b",
    "9:",
    "vzeroupper",
    "vmovdqu xmm6, xmmword ptr [rsp]",
    "vmovdqu xmm7, xmmword ptr [rsp + 16]",
    "vmovdqu xmm8, xmmword ptr [rsp + 32]",
    "vmovdqu xmm9, xmmword ptr [rsp + 48]",
    "add rsp, 72",
    "ret",
    // ---- 15비트 묶기 (16점씩)
    ".p2align 4",
    ".globl msx_simd_pack15_avx2",
    "msx_simd_pack15_avx2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    "mov rdx, qword ptr [rcx + 24]",
    "test rax, rax",
    "jz 9f",
    "vmovdqu ymm4, ymmword ptr [rdx]", // 0x1F
    "vmovdqu ymm5, ymmword ptr [rdx + 32]", // 0x3E0
    "2:",
    "vmovdqu ymm0, ymmword ptr [r8]", // 점 0~7
    "vmovdqu ymm1, ymmword ptr [r8 + 32]", // 점 8~15
    "vpsrld ymm2, ymm0, 3",
    "vpand ymm2, ymm2, ymm4",
    "vpsrld ymm3, ymm0, 14",
    "vpand ymm3, ymm3, ymm5",
    "vpor ymm2, ymm2, ymm3",
    "vpsrld ymm0, ymm0, 1",
    "vpand ymm0, ymm0, ymmword ptr [rdx + 64]",
    "vpor ymm0, ymm0, ymm2",
    "vpsrld ymm2, ymm1, 3",
    "vpand ymm2, ymm2, ymm4",
    "vpsrld ymm3, ymm1, 14",
    "vpand ymm3, ymm3, ymm5",
    "vpor ymm2, ymm2, ymm3",
    "vpsrld ymm1, ymm1, 1",
    "vpand ymm1, ymm1, ymmword ptr [rdx + 64]",
    "vpor ymm1, ymm1, ymm2",
    "vpackssdw ymm0, ymm0, ymm1", // 64비트 칸 = [a0~3, b8~11, a4~7, b12~15]
    "vpermq ymm0, ymm0, 0xD8", // → [0, 2, 1, 3]
    "vmovdqu ymmword ptr [r9], ymm0",
    "add r8, 64",
    "add r9, 32",
    "dec rax",
    "jnz 2b",
    "9:",
    "vzeroupper",
    "ret",
    // ---- 세로 합 (32열씩)
    ".p2align 4",
    ".globl msx_simd_sumrows_avx2",
    "msx_simd_sumrows_avx2:",
    "push rsi",
    "mov rsi, qword ptr [rcx + 32]",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "xor eax, eax",
    "test r11, r11",
    "jz 9f",
    "2:",
    "test rsi, rsi",
    "jz 3f",
    "vmovdqu ymm0, ymmword ptr [r10]",
    "vmovdqu ymm1, ymmword ptr [r10 + 32]",
    "jmp 4f",
    "3:",
    "vpxor xmm0, xmm0, xmm0",
    "vpxor xmm1, xmm1, xmm1",
    "4:",
    "xor edx, edx",
    "test r9, r9",
    "jz 6f",
    "5:",
    "mov rcx, qword ptr [r8 + rdx*8]",
    "vpmovzxbw ymm2, xmmword ptr [rcx + rax]",
    "vpmovzxbw ymm3, xmmword ptr [rcx + rax + 16]",
    "vpaddw ymm0, ymm0, ymm2",
    "vpaddw ymm1, ymm1, ymm3",
    "inc rdx",
    "cmp rdx, r9",
    "jb 5b",
    "6:",
    "vmovdqu ymmword ptr [r10], ymm0",
    "vmovdqu ymmword ptr [r10 + 32], ymm1",
    "add rax, 32",
    "add r10, 64",
    "dec r11",
    "jnz 2b",
    "9:",
    "vzeroupper",
    "pop rsi",
    "ret",
);

unsafe extern "win64" {
    fn msx_simd_yuv_avx2(a: *const YuvArgs);
    fn msx_simd_pack15_avx2(a: *const PackArgs);
    fn msx_simd_sumrows_avx2(a: *const SumArgs);
}

/// [`crate::scalar::yuv_to_rgb32`] 의 AVX2 판.
///
/// # Safety
/// AVX2 를 쓸 수 있는 CPU·펌웨어(XCR0 YMM)에서만 부를 것 ([`crate::Features::avx2`]).
pub unsafe fn yuv_to_rgb32(y: &[u8], u: &[u8], v: &[u8], out: &mut [u32], hd: bool) {
    let n = out.len().min(y.len()).min(u.len()).min(v.len());
    let blocks = n / 16;
    if blocks > 0 {
        let a = YuvArgs { y: y.as_ptr(), u: u.as_ptr(), v: v.as_ptr(), out: out.as_mut_ptr(), blocks, k: if hd { &K_HD } else { &K_SD } };
        // SAFETY: [0, 16·blocks) 만 읽고 씀 (16·blocks ≤ n). AVX2 사용 가능은 호출 쪽 약속.
        unsafe { msx_simd_yuv_avx2(&a) }
    }
    let i = blocks * 16;
    sse2::yuv_to_rgb32(&y[i..n], &u[i..n], &v[i..n], &mut out[i..n], hd);
}

/// [`crate::scalar::rgb32_to_v9_15`] 의 AVX2 판.
///
/// # Safety
/// AVX2 를 쓸 수 있는 CPU·펌웨어에서만 부를 것 ([`crate::Features::avx2`]).
pub unsafe fn rgb32_to_v9_15(rgb: &[u32], out: &mut [u8]) {
    let n = rgb.len().min(out.len() / 2);
    let blocks = n / 16;
    if blocks > 0 {
        let a = PackArgs { rgb: rgb.as_ptr(), out: out.as_mut_ptr(), blocks, k: &K_PACK };
        // SAFETY: rgb [0, 16·blocks) 칸 읽기, out [0, 32·blocks) 바이트 쓰기 (16·blocks ≤ n). AVX2 는 호출 쪽 약속.
        unsafe { msx_simd_pack15_avx2(&a) }
    }
    let i = blocks * 16;
    sse2::rgb32_to_v9_15(&rgb[i..n], &mut out[2 * i..2 * n]);
}

/// [`crate::scalar::sum_rows_u8`] 의 AVX2 판 (32열씩, 꼬리는 스칼라).
///
/// # Safety
/// AVX2 를 쓸 수 있는 CPU·펌웨어에서만 부를 것 ([`crate::Features::avx2`]).
pub unsafe fn sum_rows_u8(rows: &[&[u8]], out: &mut [u16]) {
    sse2::sum_rows_with(rows, out, 32, msx_simd_sumrows_avx2);
}

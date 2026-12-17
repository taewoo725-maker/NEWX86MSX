// made in Kim.T.W. 수정일 : 2026-11-29
//! AAC 해독의 `f32` 핫 루프 커널 (구조조정 P6): SBR QMF 창 곱·합(`sbr_qmf.c`)과 복소 FFT 의 radix-2·4 한 단(`cfft.c` `passf2pos`·`passf4pos`).
//! 공개 함수는 안전하고, 기준은 [`scalar`] 판(= 옮기기 전 `msx_codec::aac` 의 식 글자 그대로)이다. SSE2 판은 그 판과 **비트까지 같다**(시험 `aac::tests`).
//!
//! 비트까지 같게 하는 길: SSE2 `mulps`·`addps`·`subps` 는 스칼라 `f32` 곱·덧셈·뺄셈과 같은 IEEE 단정밀 반올림이고(FMA 안 씀, MXCSR 기본),
//! 합은 원본과 **같은 차례(왼쪽부터)** 로 더한다. 차이가 날 수 있는 곳은 부호 있는 0 뿐이라 `a − b` 는 늘 `subps` 로 하고
//! (`−(x − y)` 와 `y − x` 는 0 의 부호가 달라서 `t4` 는 뺄셈 둘을 따로 한 뒤 칸을 섞는다), 복소 곱의 `re·w0 − im·w1` 만 `im·w1` 의 부호를 뒤집어 더한다
//! (`a − b` = `a + (−b)` 는 IEEE 에서 비트까지 같다).
//! UEFI 타깃은 소프트 플로트라 컴파일러가 SSE 를 못 쓴다 — 그래서 어셈이다(자세히는 [`crate::sse2`] 머리말). 그 대신 이득이 크다:
//! 소프트 플로트의 `f32` 곱·덧셈 하나가 함수 호출 수십 명령이다.
//!
//! - [`qmf_win`]: 창 곱·합 `out[k] = Σₜ v[voff[t]+k]·c[coff[t] + stride·k]` (첫 항은 `0 +` 없이 곱 그대로, 다음 항들을 왼쪽부터 더함).
//!   분석 32(5항, c 간격 2)·합성 32(10항, c 간격 2)·합성 64(10항, c 간격 1)가 모두 이 모양이라 표(`voff`·`coff`)만 달리 부른다.
//!   `c` 는 `f32` 의 비트(`u32` 표 그대로 — 원본 `QMF_C`).
//! - [`passf4pos`]·[`passf2pos`]: 복소수 `[re, im]` 줄에서 `ido` 가 1 이거나 짝수일 때 SSE2, 그 밖(홀수 `ido` > 1)은 스칼라 판.

use crate::{Level, level};

type Complex = [f32; 2];

/// 기준 판: 옮기기 전 `msx_codec::aac` 의 식 글자 그대로
pub mod scalar {
    use super::Complex;

    #[inline]
    fn tf(u: u32) -> f32 {
        f32::from_bits(u)
    }

    /// 창 곱·합 (원본 `sbr_qmf_analysis_32`·`sbr_qmf_synthesis_32/64` 의 `u[n] = x·c + x·c + …`, 왼쪽부터)
    pub fn qmf_win(v: &[f32], c: &[u32], voff: &[usize], coff: &[usize], stride: usize, out: &mut [f32]) {
        for (k, o) in out.iter_mut().enumerate() {
            let mut acc = v[voff[0] + k] * tf(c[coff[0] + stride * k]);
            for t in 1..voff.len() {
                acc += v[voff[t] + k] * tf(c[coff[t] + stride * k]);
            }
            *o = acc;
        }
    }

    /// 복소 곱 (원본 `ComplexMult`, 부동소수점 빌드)
    #[inline]
    fn complex_mult(x1: f32, x2: f32, c1: f32, c2: f32) -> (f32, f32) {
        (x1 * c1 + x2 * c2, x2 * c1 - x1 * c2)
    }

    /// 원본 `passf2pos` (`ido == 1` 은 원본에서도 빈 가지)
    pub fn passf2pos(ido: usize, l1: usize, cc: &[Complex], ch: &mut [Complex], wa: &[Complex]) {
        if ido == 1 {
        } else {
            for k in 0..l1 {
                let ah = k * ido;
                let ac = 2 * k * ido;
                for i in 0..ido {
                    ch[ah + i][0] = cc[ac + i][0] + cc[ac + i + ido][0];
                    let t2r = cc[ac + i][0] - cc[ac + i + ido][0];
                    ch[ah + i][1] = cc[ac + i][1] + cc[ac + i + ido][1];
                    let t2i = cc[ac + i][1] - cc[ac + i + ido][1];
                    let (a, b) = complex_mult(t2i, t2r, wa[i][0], wa[i][1]);
                    ch[ah + i + l1 * ido][1] = a;
                    ch[ah + i + l1 * ido][0] = b;
                }
            }
        }
    }

    /// 원본 `passf4pos`
    pub fn passf4pos(ido: usize, l1: usize, cc: &[Complex], ch: &mut [Complex], wa1: &[Complex], wa2: &[Complex], wa3: &[Complex]) {
        if ido == 1 {
            for k in 0..l1 {
                let ac = 4 * k;
                let ah = k;
                let t2r = cc[ac][0] + cc[ac + 2][0];
                let t1r = cc[ac][0] - cc[ac + 2][0];
                let t2i = cc[ac][1] + cc[ac + 2][1];
                let t1i = cc[ac][1] - cc[ac + 2][1];
                let t3r = cc[ac + 1][0] + cc[ac + 3][0];
                let t4i = cc[ac + 1][0] - cc[ac + 3][0];
                let t3i = cc[ac + 3][1] + cc[ac + 1][1];
                let t4r = cc[ac + 3][1] - cc[ac + 1][1];
                ch[ah][0] = t2r + t3r;
                ch[ah + 2 * l1][0] = t2r - t3r;
                ch[ah][1] = t2i + t3i;
                ch[ah + 2 * l1][1] = t2i - t3i;
                ch[ah + l1][0] = t1r + t4r;
                ch[ah + 3 * l1][0] = t1r - t4r;
                ch[ah + l1][1] = t1i + t4i;
                ch[ah + 3 * l1][1] = t1i - t4i;
            }
        } else {
            for k in 0..l1 {
                let ac = 4 * k * ido;
                let ah = k * ido;
                for i in 0..ido {
                    let t2r = cc[ac + i][0] + cc[ac + i + 2 * ido][0];
                    let t1r = cc[ac + i][0] - cc[ac + i + 2 * ido][0];
                    let t2i = cc[ac + i][1] + cc[ac + i + 2 * ido][1];
                    let t1i = cc[ac + i][1] - cc[ac + i + 2 * ido][1];
                    let t3r = cc[ac + i + ido][0] + cc[ac + i + 3 * ido][0];
                    let t4i = cc[ac + i + ido][0] - cc[ac + i + 3 * ido][0];
                    let t3i = cc[ac + i + 3 * ido][1] + cc[ac + i + ido][1];
                    let t4r = cc[ac + i + 3 * ido][1] - cc[ac + i + ido][1];
                    let c2r = t1r + t4r;
                    let c4r = t1r - t4r;
                    let c2i = t1i + t4i;
                    let c4i = t1i - t4i;
                    ch[ah + i][0] = t2r + t3r;
                    let c3r = t2r - t3r;
                    ch[ah + i][1] = t2i + t3i;
                    let c3i = t2i - t3i;
                    let (a, b) = complex_mult(c2i, c2r, wa1[i][0], wa1[i][1]);
                    ch[ah + i + l1 * ido][1] = a;
                    ch[ah + i + l1 * ido][0] = b;
                    let (a, b) = complex_mult(c3i, c3r, wa2[i][0], wa2[i][1]);
                    ch[ah + i + 2 * l1 * ido][1] = a;
                    ch[ah + i + 2 * l1 * ido][0] = b;
                    let (a, b) = complex_mult(c4i, c4r, wa3[i][0], wa3[i][1]);
                    ch[ah + i + 3 * l1 * ido][1] = a;
                    ch[ah + i + 3 * l1 * ido][0] = b;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// SSE2 어셈
// ---------------------------------------------------------------------------------------------------------------------

#[repr(C)]
struct WinArgs {
    v: *const f32,
    c: *const u32,
    out: *mut f32,
    voff: *const usize,
    coff: *const usize,
    /// 출력 개수 (4 의 배수)
    n: usize,
    terms: usize,
    /// c 간격 (1 또는 2)
    cstride: usize,
}

/// 상수 (16 바이트 정렬 — 어셈이 `pand`/`xorps` 메모리 피연산자로 씀)
#[repr(C, align(16))]
struct K {
    /// 칸 0·2 가 전부 1 (복소수 둘 중 실수 칸)                      (+0)
    m02: [u32; 4],
    /// 칸 1·3 가 전부 1 (허수 칸)                                   (+16)
    m13: [u32; 4],
    /// 칸 0·2 의 부호 비트                                          (+32)
    sign02: [u32; 4],
}

static KC: K = K { m02: [!0, 0, !0, 0], m13: [0, !0, 0, !0], sign02: [0x8000_0000, 0, 0x8000_0000, 0] };

#[repr(C)]
struct PassArgs {
    cc: *const f32,
    ch: *mut f32,
    w1: *const f32,
    w2: *const f32,
    w3: *const f32,
    ido: usize,
    l1: usize,
    k: *const K,
}

/// 복소 곱 한 번(원본 `complex_mult(ci, cr, w0, w1)`): 입력 `$x` = (re, im) 둘 묶음, 출력 re = re·w0 − im·w1, im = im·w0 + re·w1.
/// `$w` = 비틀림 표 시작 주소 레지스터(`r10` = 바이트 위치), 결과를 `$dst` 에 저장. 쓰는 레지스터: xmm2·xmm3·xmm5, rcx = 상수 포인터
macro_rules! tw {
    ($x:literal, $w:literal, $dst:literal) => {
        concat!(
            "movups xmm2, xmmword ptr [", $w, " + r10]\n",
            "pshufd xmm3, xmm2, 0xA0\n",
            "pshufd xmm2, xmm2, 0xF5\n",
            "pshufd xmm5, ", $x, ", 0xB1\n",
            "mulps ", $x, ", xmm3\n",
            "mulps xmm5, xmm2\n",
            "xorps xmm5, xmmword ptr [rcx + 32]\n",
            "addps ", $x, ", xmm5\n",
            "movups xmmword ptr [", $dst, "], ", $x, "\n",
        )
    };
}

// SAFETY(어셈 전체): 각 함수는 인자 구조체가 말하는 범위만 읽고 쓴다 — 겉함수가 그 범위가 조각 안임을 확인한 뒤에만 부른다.
// Win64 규약: 쓰는 비휘발 레지스터(rbx·rdi·rsi·r12~r14)는 push/pop 으로 저장·복원, xmm 은 0~5 만(휘발성), 방향 플래그 안 건드림.
// 메모리 접근은 정렬 무관(movups·movq)이거나 16 바이트 정렬된 정적 상수 `KC`(`pand`/`xorps` 메모리 피연산자).
core::arch::global_asm!(
    ".text",
    // ---- 창 곱·합: rcx = &WinArgs
    ".p2align 4",
    ".globl msx_aac_win_sse2",
    "msx_aac_win_sse2:",
    "push rbx",
    "push rdi",
    "push rsi",
    "push r12",
    "push r13",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rdx, qword ptr [rcx + 32]",
    "mov rax, qword ptr [rcx + 40]",
    "mov rsi, qword ptr [rcx + 48]",
    "mov rbx, qword ptr [rcx + 56]",
    "xor edi, edi",
    "1:",
    "xor ecx, ecx",
    "2:",
    "mov r12, qword ptr [r11 + rcx*8]",
    "add r12, rdi",
    "movups xmm1, xmmword ptr [r8 + r12*4]",
    "mov r13, qword ptr [rdx + rcx*8]",
    "cmp rbx, 2",
    "je 3f",
    "add r13, rdi",
    "movups xmm2, xmmword ptr [r9 + r13*4]",
    "jmp 4f",
    "3:",
    "lea r13, [r13 + rdi*2]",
    "movups xmm2, xmmword ptr [r9 + r13*4]",
    "movups xmm3, xmmword ptr [r9 + r13*4 + 16]",
    "shufps xmm2, xmm3, 0x88",
    "4:",
    "mulps xmm1, xmm2",
    "test rcx, rcx",
    "jnz 5f",
    "movaps xmm0, xmm1",
    "jmp 6f",
    "5:",
    "addps xmm0, xmm1",
    "6:",
    "inc rcx",
    "cmp rcx, rsi",
    "jb 2b",
    "movups xmmword ptr [r10 + rdi*4], xmm0",
    "add rdi, 4",
    "cmp rdi, rax",
    "jb 1b",
    "pop r13",
    "pop r12",
    "pop rsi",
    "pop rdi",
    "pop rbx",
    "ret",
    // ---- radix-4, ido 짝수(>=2): 복소수 둘씩. rcx = &PassArgs → 상수 포인터로 바꿔 씀
    ".p2align 4",
    ".globl msx_aac_pass4_sse2",
    "msx_aac_pass4_sse2:",
    "push rbx",
    "push rdi",
    "push rsi",
    "push r12",
    "push r13",
    "push r14",
    "mov rsi, qword ptr [rcx]",
    "mov rdi, qword ptr [rcx + 8]",
    "mov r12, qword ptr [rcx + 16]",
    "mov r13, qword ptr [rcx + 24]",
    "mov r14, qword ptr [rcx + 32]",
    "mov r8, qword ptr [rcx + 40]",
    "mov r9, qword ptr [rcx + 48]",
    "mov rcx, qword ptr [rcx + 56]",
    "shl r8, 3",
    "mov r11, r8",
    "imul r11, r9",
    "10:",
    "xor r10d, r10d",
    "11:",
    "lea rax, [rsi + r10]",
    "movups xmm0, xmmword ptr [rax]",
    "movups xmm1, xmmword ptr [rax + r8]",
    "lea rbx, [rax + r8*2]",
    "movups xmm2, xmmword ptr [rbx]",
    "movups xmm3, xmmword ptr [rbx + r8]",
    "movaps xmm4, xmm0",
    "addps xmm4, xmm2",
    "subps xmm0, xmm2",
    "movaps xmm5, xmm1",
    "addps xmm5, xmm3",
    "pshufd xmm1, xmm1, 0xB1",
    "pshufd xmm3, xmm3, 0xB1",
    "movaps xmm2, xmm3",
    "subps xmm2, xmm1",
    "subps xmm1, xmm3",
    "pand xmm2, xmmword ptr [rcx]",
    "pand xmm1, xmmword ptr [rcx + 16]",
    "por xmm2, xmm1",
    "movaps xmm1, xmm0",
    "addps xmm1, xmm2",
    "subps xmm0, xmm2",
    "movaps xmm3, xmm4",
    "addps xmm3, xmm5",
    "subps xmm4, xmm5",
    "lea rbx, [rdi + r10]",
    "movups xmmword ptr [rbx], xmm3",
    "lea rax, [rbx + r11*2]",
    tw!("xmm1", "r12", "rbx + r11"),
    tw!("xmm4", "r13", "rax"),
    tw!("xmm0", "r14", "rax + r11"),
    "add r10, 16",
    "cmp r10, r8",
    "jb 11b",
    "lea rsi, [rsi + r8*4]",
    "add rdi, r8",
    "dec r9",
    "jnz 10b",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rsi",
    "pop rdi",
    "pop rbx",
    "ret",
    // ---- radix-4, ido == 1: k 마다 복소수 넷(c0..c3)을 한 개씩. rcx = &PassArgs (l1 = [rcx+48])
    ".p2align 4",
    ".globl msx_aac_pass4_ido1_sse2",
    "msx_aac_pass4_ido1_sse2:",
    "mov rax, qword ptr [rcx]",
    "mov rdx, qword ptr [rcx + 8]",
    "mov r9, qword ptr [rcx + 48]",
    "mov r11, r9",
    "shl r11, 3",
    "20:",
    "movq xmm0, qword ptr [rax]",
    "movq xmm1, qword ptr [rax + 8]",
    "movq xmm2, qword ptr [rax + 16]",
    "movq xmm3, qword ptr [rax + 24]",
    "movaps xmm4, xmm0",
    "addps xmm4, xmm2",
    "subps xmm0, xmm2",
    "movaps xmm5, xmm1",
    "addps xmm5, xmm3",
    "pshufd xmm1, xmm1, 0xB1",
    "pshufd xmm3, xmm3, 0xB1",
    "movaps xmm2, xmm3",
    "subps xmm2, xmm1",
    "subps xmm1, xmm3",
    "movss xmm1, xmm2",
    "movaps xmm2, xmm4",
    "addps xmm2, xmm5",
    "movq qword ptr [rdx], xmm2",
    "subps xmm4, xmm5",
    "lea r8, [rdx + r11*2]",
    "movq qword ptr [r8], xmm4",
    "movaps xmm2, xmm0",
    "addps xmm2, xmm1",
    "movq qword ptr [rdx + r11], xmm2",
    "subps xmm0, xmm1",
    "movq qword ptr [r8 + r11], xmm0",
    "add rax, 32",
    "add rdx, 8",
    "dec r9",
    "jnz 20b",
    "ret",
    // ---- radix-2, ido 짝수(>=2)
    ".p2align 4",
    ".globl msx_aac_pass2_sse2",
    "msx_aac_pass2_sse2:",
    "push rbx",
    "push rdi",
    "push rsi",
    "push r12",
    "mov rsi, qword ptr [rcx]",
    "mov rdi, qword ptr [rcx + 8]",
    "mov r12, qword ptr [rcx + 16]",
    "mov r8, qword ptr [rcx + 40]",
    "mov r9, qword ptr [rcx + 48]",
    "mov rcx, qword ptr [rcx + 56]",
    "shl r8, 3",
    "mov r11, r8",
    "imul r11, r9",
    "30:",
    "xor r10d, r10d",
    "31:",
    "lea rax, [rsi + r10]",
    "movups xmm0, xmmword ptr [rax]",
    "movups xmm1, xmmword ptr [rax + r8]",
    "movaps xmm4, xmm0",
    "addps xmm4, xmm1",
    "subps xmm0, xmm1",
    "lea rbx, [rdi + r10]",
    "movups xmmword ptr [rbx], xmm4",
    tw!("xmm0", "r12", "rbx + r11"),
    "add r10, 16",
    "cmp r10, r8",
    "jb 31b",
    "lea rsi, [rsi + r8*2]",
    "add rdi, r8",
    "dec r9",
    "jnz 30b",
    "pop r12",
    "pop rsi",
    "pop rdi",
    "pop rbx",
    "ret",
);

unsafe extern "win64" {
    fn msx_aac_win_sse2(a: *const WinArgs);
    fn msx_aac_pass4_sse2(a: *const PassArgs);
    fn msx_aac_pass4_ido1_sse2(a: *const PassArgs);
    fn msx_aac_pass2_sse2(a: *const PassArgs);
}

// ---------------------------------------------------------------------------------------------------------------------
// 안전한 겉함수
// ---------------------------------------------------------------------------------------------------------------------

#[inline]
fn use_simd() -> bool {
    level() != Level::Scalar
}

/// 창 곱·합 `out[k] = Σₜ v[voff[t]+k]·f32(c[coff[t] + stride·k])` (첫 항은 곱 그대로, 다음은 왼쪽부터 더함). `stride` 는 1 또는 2.
/// 읽는 칸이 조각 안이고 `out.len()` 이 4 의 배수이고 항이 1 개 이상이면 SSE2, 아니면 스칼라 판(그쪽은 범위를 넘으면 panic). [`scalar::qmf_win`] 과 비트까지 같다
pub fn qmf_win(v: &[f32], c: &[u32], voff: &[usize], coff: &[usize], stride: usize, out: &mut [f32]) {
    let n = out.len();
    let ok = use_simd()
        && (1..=2).contains(&stride)
        && n > 0
        && n.is_multiple_of(4)
        && !voff.is_empty()
        && voff.len() == coff.len()
        && voff.iter().all(|&o| o.checked_add(n).is_some_and(|e| e <= v.len()))
        && coff.iter().all(|&o| stride.checked_mul(n).and_then(|m| m.checked_add(o)).is_some_and(|e| e <= c.len()));
    if !ok {
        return scalar::qmf_win(v, c, voff, coff, stride, out);
    }
    let a = WinArgs { v: v.as_ptr(), c: c.as_ptr(), out: out.as_mut_ptr(), voff: voff.as_ptr(), coff: coff.as_ptr(), n, terms: voff.len(), cstride: stride };
    // SAFETY: 위 검사로 항마다 v 의 `voff[t] .. +n` 이, c 의 `coff[t] .. coff[t] + stride·n` (간격 2 는 출력 4 개에 8 개를 읽음 — 마지막 읽기가 정확히 이 끝) 이
    // 조각 안이고 out 은 n 개를 쓴다 — 어셈은 그 범위만 읽고 쓴다. SSE2 는 `use_simd`(수준이 스칼라가 아님 = 감지됨)에서만 부른다.
    unsafe { msx_aac_win_sse2(&a) }
}

#[inline]
fn pass_ok(ido: usize, l1: usize, radix: usize, cc: usize, ch: usize, ws: &[usize]) -> bool {
    use_simd()
        && ido >= 1
        && l1 >= 1
        && (ido == 1 || ido.is_multiple_of(2))
        && radix.checked_mul(l1).and_then(|m| m.checked_mul(ido)).is_some_and(|total| cc >= total && ch >= total)
        && (ido == 1 || ws.iter().all(|&w| w >= ido))
}

/// 복소 FFT radix-4 한 단 (원본 `passf4pos`). `ido` 가 1 이거나 짝수이고 조각이 충분하면 SSE2. [`scalar::passf4pos`] 와 비트까지 같다
pub fn passf4pos(ido: usize, l1: usize, cc: &[Complex], ch: &mut [Complex], wa1: &[Complex], wa2: &[Complex], wa3: &[Complex]) {
    if !pass_ok(ido, l1, 4, cc.len(), ch.len(), &[wa1.len(), wa2.len(), wa3.len()]) {
        return scalar::passf4pos(ido, l1, cc, ch, wa1, wa2, wa3);
    }
    let a = PassArgs { cc: cc.as_ptr().cast(), ch: ch.as_mut_ptr().cast(), w1: wa1.as_ptr().cast(), w2: wa2.as_ptr().cast(), w3: wa3.as_ptr().cast(), ido, l1, k: &KC };
    // SAFETY: pass_ok 로 cc·ch 가 4·l1·ido 개 이상, ido ≥ 2 면 비틀림 줄이 ido 개 이상 — 어셈은 cc 의 `4·l1·ido` 개를 읽고 ch 의 `4·l1·ido` 개를 쓰며
    // 비틀림은 `ido` 개(짝수 ido 라 2 개씩)만 읽는다. cc·ch 는 서로 다른 조각(`&`·`&mut`)이라 겹치지 않는다.
    unsafe {
        if ido == 1 {
            msx_aac_pass4_ido1_sse2(&a)
        } else {
            msx_aac_pass4_sse2(&a)
        }
    }
}

/// 복소 FFT radix-2 한 단 (원본 `passf2pos`, `ido == 1` 은 원본처럼 아무것도 안 함). `ido` 가 짝수이고 조각이 충분하면 SSE2. [`scalar::passf2pos`] 와 비트까지 같다
pub fn passf2pos(ido: usize, l1: usize, cc: &[Complex], ch: &mut [Complex], wa: &[Complex]) {
    if ido == 1 {
        return;
    }
    if !pass_ok(ido, l1, 2, cc.len(), ch.len(), &[wa.len()]) {
        return scalar::passf2pos(ido, l1, cc, ch, wa);
    }
    let a = PassArgs { cc: cc.as_ptr().cast(), ch: ch.as_mut_ptr().cast(), w1: wa.as_ptr().cast(), w2: core::ptr::null(), w3: core::ptr::null(), ido, l1, k: &KC };
    // SAFETY: passf4pos 와 같음(cc·ch 는 2·l1·ido 개, 비틀림 ido 개).
    unsafe { msx_aac_pass2_sse2(&a) }
}


// made in Kim.T.W. 수정일 : 2026-11-28
//! `memcpy`/`memset` (UEFI 빌드만 덮어씀). 구조조정 개선안 §4-2 "memcpy/memset(no_std 기본 구현) → rep movsb/stosb(ERMSB)".
//!
//! - 지금까지 UEFI 빌드의 `memcpy`/`memset` 은 compiler_builtins 의 x86-64 판(약한 심볼): 앞 `rep movsb` 로 8 바이트 맞춤 → `rep movsq` → 꼬리 `rep movsb`.
//!   (EFI 를 역어셈해 확인. compiler_builtins 는 미리 빌드된 것이라 `ermsb` 판이 아님)
//! - 이 판: CPU 가 ERMSB(CPUID.7.0:EBX[9])면 `rep movsb`/`rep stosb` 한 번, 아니면 **위와 같은 3단 rep**. 고르는 깃발은 [`crate::init`] 이 켠다
//!   (켜기 전·시험판 `force-scalar` 에서는 옛 방식) — 어느 쪽이든 결과 바이트는 같고, 다른 건 속도뿐.
//! - 위험 검토: ① 재귀 없음(어셈이라 컴파일러가 안에서 memcpy 를 부를 수 없음) ② 심볼: compiler_builtins 의 것은 약한(weak) 정의라 이 강한 정의가 이김 —
//!   호스트(Windows) 빌드에서는 C 런타임 memcpy 와 부딪히므로 `memcpy`/`memset` 이름은 `target_os = "uefi"` 일 때만 내보내고, 시험은 같은 몸통을
//!   `msx_simd_memcpy`/`msx_simd_memset` 이름으로 부른다 ③ LTO: 어셈은 LTO 와 무관하게 그대로 들어감 ④ Win64 규약: rdi·rsi 는 지켜야 하는 레지스터라 저장·복원,
//!   방향 플래그는 규약상 0. 겹치는 복사(memmove)는 compiler_builtins 그대로.

use core::sync::atomic::{AtomicU8, Ordering};

/// 1 = ERMSB 길 (`rep movsb`/`rep stosb` 한 번), 0 = 3단 rep (compiler_builtins 와 같은 방식)
static ERMS: AtomicU8 = AtomicU8::new(0);

/// [`crate::init`] 이 부름: ERMSB 길을 켜고 끔
pub(crate) fn set_erms(on: bool) {
    ERMS.store(u8::from(on), Ordering::Relaxed);
}

/// 지금 ERMSB 길인지 (시험판 기록용)
pub fn erms_enabled() -> bool {
    ERMS.load(Ordering::Relaxed) != 0
}

// SAFETY(어셈 전체): Win64 규약 — memcpy(rcx=dst, rdx=src, r8=n) → rax=dst, memset(rcx=dst, edx=값, r8=n) → rax=dst.
// rdi·rsi 는 r9·r10 에 저장했다가 되돌림. 쓰는 범위는 정확히 dst[0, n) (읽기는 src[0, n)). 깃발 읽기는 1 바이트 원자 읽기와 같음(x86 정렬된 바이트 읽기).
core::arch::global_asm!(
    ".text",
    ".p2align 4",
    ".globl msx_simd_memcpy",
    "msx_simd_memcpy:",
    "mov rax, rcx",
    "mov r9, rdi",
    "mov r10, rsi",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    "test byte ptr [rip + {erms}], 1",
    "jnz 2f",
    // 3단: head = min((-dst) & 7, n), 그다음 8 바이트 묶음, 꼬리
    "mov rdx, rdi",
    "neg rdx",
    "and rdx, 7",
    "cmp rdx, rcx",
    "cmova rdx, rcx",
    "sub r8, rdx",
    "mov rcx, rdx",
    "rep movsb",
    "mov rcx, r8",
    "shr rcx, 3",
    "rep movsq",
    "mov rcx, r8",
    "and rcx, 7",
    "2:",
    "rep movsb",
    "mov rdi, r9",
    "mov rsi, r10",
    "ret",
    ".p2align 4",
    ".globl msx_simd_memset",
    "msx_simd_memset:",
    "mov r11, rcx",
    "mov r9, rdi",
    "mov rdi, rcx",
    "movzx eax, dl",
    "mov rcx, r8",
    "test byte ptr [rip + {erms}], 1",
    "jnz 2f",
    "mov r10, 0x0101010101010101",
    "imul rax, r10",
    "mov rdx, rdi",
    "neg rdx",
    "and rdx, 7",
    "cmp rdx, rcx",
    "cmova rdx, rcx",
    "sub r8, rdx",
    "mov rcx, rdx",
    "rep stosb",
    "mov rcx, r8",
    "shr rcx, 3",
    "rep stosq",
    "mov rcx, r8",
    "and rcx, 7",
    "2:",
    "rep stosb",
    "mov rax, r11",
    "mov rdi, r9",
    "ret",
    erms = sym ERMS,
);

// UEFI 빌드에서만 C 이름으로 내보냄 (compiler_builtins 의 약한 정의를 덮음). 호스트에는 C 런타임 것이 있으므로 내보내지 않는다
#[cfg(target_os = "uefi")]
core::arch::global_asm!(".text", ".globl memcpy", "memcpy:", "jmp msx_simd_memcpy", ".globl memset", "memset:", "jmp msx_simd_memset");


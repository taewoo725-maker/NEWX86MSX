// made in Kim.T.W. 수정일 : 2026-11-28
//! CPU 기능 감지 (CPUID leaf 1·7, AVX 계열은 OSXSAVE + XCR0 의 XMM·YMM 비트까지).
//!
//! CPUID 비트만 보고 AVX 명령을 쓰면 OS(여기서는 펌웨어)가 YMM 상태 저장을 켜지 않았을 때 `#UD` 로 죽는다.
//! 그래서 AVX/AVX2 는 ① CPUID.1:ECX[28] AVX ② CPUID.1:ECX[27] OSXSAVE(= CR4.OSXSAVE 가 켜짐) ③ `XGETBV(0)` 의 비트 1(XMM)·2(YMM)
//! 가 모두 있을 때만 "쓸 수 있음"으로 본다 (Intel SDM Vol.1 §14.3 "Detection of Intel AVX Instructions").
//! 이 크레이트는 CR4·XCR0 를 바꾸지 않는다(펌웨어가 켠 상태를 그대로 따름).

/// 감지한 CPU 기능 (쓸 수 있는 것만 `true`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features {
    /// SSE2 (CPUID.1:EDX[26]) — x86-64 에서는 늘 있음
    pub sse2: bool,
    /// SSSE3 (CPUID.1:ECX[9])
    pub ssse3: bool,
    /// SSE4.1 (CPUID.1:ECX[19])
    pub sse41: bool,
    /// OS(펌웨어)가 XMM·YMM 상태를 켬: OSXSAVE 이고 XCR0 & 6 == 6
    pub os_ymm: bool,
    /// AVX 를 쓸 수 있음 (CPUID AVX + `os_ymm`)
    pub avx: bool,
    /// AVX2 를 쓸 수 있음 (CPUID.7.0:EBX[5] + `avx`)
    pub avx2: bool,
    /// 빠른 `rep movsb/stosb` (ERMSB, CPUID.7.0:EBX[9]) — 지금은 표시만 (설계 문서 §memcpy)
    pub erms: bool,
    /// 짧은 `rep movsb` 도 빠름 (FSRM, CPUID.7.0:EDX[4]) — 표시만
    pub fsrm: bool,
}

/// CPUID 에서 읽은 날 값 (시험에서 가짜 값을 넣어 고르는 규칙을 확인하려고 나눔)
#[derive(Clone, Copy, Debug, Default)]
pub struct Regs {
    /// CPUID.0:EAX (가장 큰 기본 leaf)
    pub max_leaf: u32,
    /// CPUID.1:ECX
    pub l1_ecx: u32,
    /// CPUID.1:EDX
    pub l1_edx: u32,
    /// CPUID.7.0:EBX (max_leaf < 7 이면 0)
    pub l7_ebx: u32,
    /// CPUID.7.0:EDX (max_leaf < 7 이면 0)
    pub l7_edx: u32,
    /// `XGETBV(0)` — OSXSAVE 가 없으면 읽지 않음(`None`)
    pub xcr0: Option<u64>,
}

impl Features {
    /// 날 값 → 쓸 수 있는 기능 (순수 계산)
    pub fn from_regs(r: Regs) -> Self {
        let bit = |v: u32, n: u32| v >> n & 1 != 0;
        let has7 = r.max_leaf >= 7;
        let osxsave = bit(r.l1_ecx, 27);
        let os_ymm = osxsave && r.xcr0.is_some_and(|x| x & 6 == 6);
        let avx = bit(r.l1_ecx, 28) && os_ymm;
        Self {
            sse2: bit(r.l1_edx, 26),
            ssse3: bit(r.l1_ecx, 9),
            sse41: bit(r.l1_ecx, 19),
            os_ymm,
            avx,
            avx2: avx && has7 && bit(r.l7_ebx, 5),
            erms: has7 && bit(r.l7_ebx, 9),
            fsrm: has7 && bit(r.l7_edx, 4),
        }
    }

    /// 지금 코어에서 CPUID·XGETBV 로 감지
    pub fn detect() -> Self {
        Self::from_regs(read_regs())
    }
}

fn read_regs() -> Regs {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // CPUID 는 x86-64 에서 늘 있고 부작용이 없다 (이 툴체인에서는 안전한 함수)
    let (l0, l1) = (__cpuid(0), __cpuid(1));
    let (l7_ebx, l7_edx) = if l0.eax >= 7 {
        let l7 = __cpuid_count(7, 0); // leaf 7 이 있음을 확인함
        (l7.ebx, l7.edx)
    } else {
        (0, 0)
    };
    let xcr0 = if l1.ecx >> 27 & 1 != 0 { Some(xgetbv0()) } else { None };
    Regs { max_leaf: l0.eax, l1_ecx: l1.ecx, l1_edx: l1.edx, l7_ebx, l7_edx, xcr0 }
}

/// `XGETBV` ECX=0 (XCR0). CPUID.1:ECX[27] OSXSAVE 를 확인한 뒤에만 부른다 (없으면 `#UD`).
fn xgetbv0() -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: OSXSAVE(CR4.OSXSAVE=1)일 때 XGETBV(0)은 늘 허용되고 메모리·스택을 건드리지 않는다. 호출 쪽(read_regs)이 그 비트를 확인했다.
    unsafe {
        core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    u64::from(hi) << 32 | u64::from(lo)
}

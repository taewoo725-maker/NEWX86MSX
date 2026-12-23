// made in Kim.T.W. 수정일 : 2026-12-23
//! L1 HAL — 펌웨어(UEFI)와 하드웨어를 만지는 유일한 층 (기획안 §2-2 결정 A).
//!
//! 위층(rt-*, msx-core …)은 UEFI를 직접 부르지 않는다. 펌웨어 호출이 필요한 함수는
//! [`BspToken`]을 인자로 받게 해서, 메인 코어(BSP)가 아닌 곳에서는 부를 수 없게 한다.
#![no_std]

/// 메인 코어(BSP)만 가질 수 있는 열쇠.
///
/// 만들 수 있는 곳은 부팅 진입점 한 곳뿐이고(`unsafe fn new`), `Send`·`Sync`가 아니므로
/// 다른 코어(일꾼)로 넘길 수도, 일꾼이 도는 작업 안에서 참조할 수도 없다.
///
/// ```compile_fail
/// // 일꾼으로 보내는 작업(Send + Sync 필요)에 열쇠를 담으면 컴파일이 안 된다.
/// fn needs_send<T: Send>(_: T) {}
/// let t = unsafe { hal::BspToken::new() };
/// needs_send(t);
/// ```
///
/// ```compile_fail
/// fn needs_sync<T: Sync>(_: &T) {}
/// let t = unsafe { hal::BspToken::new() };
/// needs_sync(&t);
/// ```
pub struct BspToken {
    _not_send: core::marker::PhantomData<*const ()>,
}

impl BspToken {
    /// # Safety
    /// 부팅 진입점(BSP)에서 단 한 번만 만들어야 한다. (호스트 시험에서는 메인 스레드에서 한 번)
    pub unsafe fn new() -> Self {
        Self { _not_send: core::marker::PhantomData }
    }
}

/// 화면에 올릴 네모 `(x0, y0, x1, y1)` 을 `w`×`h` 안으로 자름. 조금 넘친 요청을 통째로 버리면 그 장이 화면에 안 올라가 앞 그림의 자국이 남는다 (2026-12-23)
pub fn clip_rect(r: (u32, u32, u32, u32), w: u32, h: u32) -> (u32, u32, u32, u32) {
    (r.0.min(w), r.1.min(h), r.2.min(w), r.3.min(h))
}

/// 시각 원천 — TSC.
pub mod time {
    /// CPU 타임스탬프 카운터.
    #[inline]
    pub fn tsc() -> u64 {
        // Miri(동시성·UB 검사기)는 RDTSC 를 흉내 내지 못한다 — 검사 중에는 0(시간 통계만 영향).
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: RDTSC는 링 0/3 모두 허용되며 부작용이 없다.
            unsafe { core::arch::x86_64::_rdtsc() }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            0
        }
    }
}

/// CPU 기능: 쉬는 코어 재우기(발열·전력, 기획안 §8-5 0-D-2 배운 점 3).
pub mod cpu {
    use core::sync::atomic::{AtomicU64, Ordering};

    /// 새 스택에서 `f(arg)` 를 부르고 돌아온다 (S1: 펌웨어가 준 스택은 작아 — OVMF 약 128 KiB — 기계 구조체가 못 들어감).
    /// `f` 는 MS x64 규약(`efiapi`), 인자는 RCX.
    ///
    /// # Safety
    /// `stack` 은 이 호출 동안 다른 곳에서 쓰지 않는 메모리, `f` 는 돌아오는 함수.
    #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
    pub unsafe fn call_on_stack(stack: &mut [u8], f: extern "efiapi" fn(*mut core::ffi::c_void), arg: *mut core::ffi::c_void) {
        let top = stack.as_mut_ptr_range().end;
        // SAFETY: 호출자 약속. RSP 를 R12(호출 뒤에도 보존되는 레지스터)에 두고, 새 스택 꼭대기를 16 바이트로 맞추고
        // 그림자 공간 32 바이트를 둔 뒤 부르고, 돌아와서 RSP 를 되돌린다.
        unsafe {
            core::arch::asm!(
                "mov r12, rsp",
                "mov rsp, {top}",
                "and rsp, -16",
                "sub rsp, 32",
                "call {f}",
                "mov rsp, r12",
                top = in(reg) top,
                f = in(reg) f,
                in("rcx") arg,
                out("r12") _,
                clobber_abi("efiapi"),
            );
        }
    }

    /// 잠깐 재운다: 기다리는 고리가 헛돌아 열이 나지 않게. 최대 `ticks`(TSC) 동안 자고, 더 일찍 깰 수도 있으므로 호출자가 다시 확인한다.
    /// 시간을 정해 재우는 명령(AMD MONITORX/MWAITX, Intel WAITPKG 의 TPAUSE — 둘 다 인터럽트 없이 깸)이 있는 CPU 의 UEFI 에서만 잔다. 그 밖은 PAUSE (지금까지와 같음).
    #[inline]
    pub fn nap(ticks: u32) -> bool {
        // 이 코어의 클럭 상한 맞추기 (열 막기 — 상한이 없으면 바로 돌아옴)
        #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
        crate::uefi::cap_apply();
        #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
        match timed_wait() {
            TimedWait::Mwaitx => {
                static LINE: AtomicU64 = AtomicU64::new(0);
                // SAFETY: CPUID 로 확인한 CPU, 링 0. MONITORX(0F 01 FA)는 주소를 지켜보기만 한다.
                // MWAITX(0F 01 FB): eax=힌트 0(C1), ecx=2(시간 제한 켬), ebx=TSC 틱. rbx 는 컴파일러가 쓰므로 바꿔 넣고 되돌린다.
                unsafe {
                    core::arch::asm!(".byte 0x0f, 0x01, 0xfa", in("rax") LINE.as_ptr(), in("ecx") 0, in("edx") 0, options(nostack, preserves_flags));
                    core::arch::asm!(
                        "xchg {t}, rbx",
                        ".byte 0x0f, 0x01, 0xfb",
                        "xchg {t}, rbx",
                        t = inout(reg) u64::from(ticks.max(1)) => _,
                        in("eax") 0,
                        in("ecx") 2,
                        options(nostack, preserves_flags)
                    );
                }
                return true;
            }
            TimedWait::Tpause => {
                let end = crate::time::tsc().wrapping_add(u64::from(ticks.max(1)));
                // SAFETY: CPUID 로 확인한 CPU. TPAUSE(66 0F AE /6): ecx=0(C0.2), edx:eax=깰 TSC. 깃발(CF)만 바꾼다.
                unsafe {
                    core::arch::asm!(".byte 0x66, 0x0f, 0xae, 0xf1", in("ecx") 0, in("eax") end as u32, in("edx") (end >> 32) as u32, options(nostack));
                }
                return true;
            }
            TimedWait::None => {}
        }
        let _ = ticks;
        core::hint::spin_loop();
        false
    }

    /// 시간을 정해 재우는 방법
    #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
    #[derive(Clone, Copy)]
    enum TimedWait {
        None,
        Mwaitx,
        Tpause,
    }

    /// 이 CPU 에서 쓸 수 있는 것 (CPUID 8000_0001h ECX 29 = MONITORX, 7.0 ECX 5 = WAITPKG). 한 번 보고 적어 둔다.
    #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
    fn timed_wait() -> TimedWait {
        use core::arch::x86_64::{__cpuid, __cpuid_count};
        static KNOWN: AtomicU64 = AtomicU64::new(0);
        let mut k = KNOWN.load(Ordering::Relaxed);
        if k == 0 {
            #[allow(unused_unsafe)]
            // SAFETY: CPUID 는 부작용이 없다.
            let (mwaitx, waitpkg) = unsafe {
                (
                    __cpuid(0x8000_0000).eax >= 0x8000_0001 && __cpuid(0x8000_0001).ecx & (1 << 29) != 0,
                    __cpuid(0).eax >= 7 && __cpuid_count(7, 0).ecx & (1 << 5) != 0,
                )
            };
            k = if mwaitx {
                2
            } else if waitpkg {
                3
            } else {
                1
            };
            KNOWN.store(k, Ordering::Relaxed);
        }
        match k {
            2 => TimedWait::Mwaitx,
            3 => TimedWait::Tpause,
            _ => TimedWait::None,
        }
    }

    /// 쉬는 방식.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WaitKind {
        /// PAUSE만 (어디서나 됨, 코어는 계속 깨어 있음)
        Pause,
        /// Intel MONITOR/MWAIT (링 0 전용)
        MonitorMwait,
        /// AMD MONITORX/MWAITX
        MonitorxMwaitx,
    }

    /// 쓸 수 있는 쉬는 방식을 고른다. `ring0`가 아니면(호스트 시험) 늘 `Pause`.
    pub fn detect_wait(ring0: bool) -> WaitKind {
        // Miri 는 CPUID 를 흉내 내지 못한다. 검사 중에는 늘 PAUSE.
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::__cpuid;
            #[allow(unused_unsafe)]
            // SAFETY: CPUID는 부작용이 없다.
            let (l1, ext_max) = unsafe { (__cpuid(1), __cpuid(0x8000_0000).eax) };
            #[allow(unused_unsafe)]
            // SAFETY: 위와 같음.
            let e1 = if ext_max >= 0x8000_0001 { unsafe { __cpuid(0x8000_0001).ecx } } else { 0 };
            if ring0 && l1.ecx & (1 << 3) != 0 {
                return WaitKind::MonitorMwait;
            }
            // MONITORX/MWAITX는 링 3에서도 OS가 막지 않으면 되지만, 호스트 시험에서는 쓰지 않는다.
            if ring0 && e1 & (1 << 29) != 0 {
                return WaitKind::MonitorxMwaitx;
            }
        }
        let _ = ring0;
        WaitKind::Pause
    }

    /// MWAIT 잠 깊이 힌트. 일 없는 일꾼은 깊이 재운다(2026-12-17 LG 그램 열): CPUID.5 EDX 가 C3 단계를 알리면 0x20(요즘 인텔의 C6),
    /// C2 만 있으면 0x10, 아니면 0(C1). 깨는 데 수백 µs 가 걸려도 일꾼 일(화면 확대·음원 합성)의 마감은 프레임 단위라 괜찮다.
    #[cfg(target_arch = "x86_64")]
    fn deep_hint() -> u32 {
        {
            static HINT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
            let mut v = HINT.load(Ordering::Relaxed);
            if v == u32::MAX {
                #[allow(unused_unsafe)]
                // SAFETY: CPUID는 부작용이 없다.
                let d = unsafe {
                    if core::arch::x86_64::__cpuid(0).eax >= 5 { core::arch::x86_64::__cpuid(5).edx } else { 0 }
                };
                v = if d >> 12 & 0xF != 0 { 0x20 } else if d >> 8 & 0xF != 0 { 0x10 } else { 0 };
                HINT.store(v, Ordering::Relaxed);
            }
            v
        }
    }

    /// `word`가 `old`와 같은 동안 잠깐 쉰다. 깨어난 뒤에는 호출자가 다시 확인해야 한다
    /// (MWAIT은 인터럽트 등으로 그냥 깨어날 수 있다).
    #[inline]
    pub fn wait_change(kind: WaitKind, word: &AtomicU64, old: u64) {
        // 이 코어의 클럭 상한 맞추기 (열 막기 — 상한이 없으면 바로 돌아옴)
        #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
        crate::uefi::cap_apply();
        match kind {
            WaitKind::Pause => core::hint::spin_loop(),
            #[cfg(target_arch = "x86_64")]
            WaitKind::MonitorMwait => {
                let p = word as *const AtomicU64 as usize;
                // SAFETY: 링 0에서만 고르는 방식(detect_wait). MONITOR는 주소를 지켜보기만 한다.
                unsafe { core::arch::asm!("monitor", in("rax") p, in("ecx") 0, in("edx") 0, options(nostack, preserves_flags)) };
                if word.load(Ordering::Acquire) == old {
                    // SAFETY: 위와 같음. 힌트는 CPU 가 알려 준 깊이(`deep_hint`), 인터럽트 없이도 지켜보는 줄이 바뀌면 깬다.
                    unsafe { core::arch::asm!("mwait", in("eax") deep_hint(), in("ecx") 0, options(nostack, preserves_flags)) };
                }
            }
            #[cfg(target_arch = "x86_64")]
            WaitKind::MonitorxMwaitx => {
                let p = word as *const AtomicU64 as usize;
                // SAFETY: MONITORX(0F 01 FA): rax=주소, ecx=확장 0, edx=힌트 0.
                unsafe { core::arch::asm!(".byte 0x0f, 0x01, 0xfa", in("rax") p, in("ecx") 0, in("edx") 0, options(nostack, preserves_flags)) };
                if word.load(Ordering::Acquire) == old {
                    // SAFETY: MWAITX(0F 01 FB): eax=힌트 0, ecx=0(시간 제한 없음 → ebx 안 씀).
                    unsafe { core::arch::asm!(".byte 0x0f, 0x01, 0xfb", in("eax") 0, in("ecx") 0, options(nostack, preserves_flags)) };
                }
            }
            #[cfg(not(target_arch = "x86_64"))]
            _ => core::hint::spin_loop(),
        }
    }

    /// 지금 코어의 APIC ID. 코어가 많은 CPU(APIC ID 256 이상)를 위해 x2APIC ID(CPUID 0xB)를 먼저 쓰고,
    /// 없으면 초기 APIC ID(CPUID 1, EBX[31:24], 8비트). 펌웨어 `GetProcessorInfo`의 ProcessorId 와 같은 값.
    pub fn apic_id() -> u32 {
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::{__cpuid, __cpuid_count};
            #[allow(unused_unsafe)]
            // SAFETY: CPUID는 부작용이 없다.
            let (max, l1) = unsafe { (__cpuid(0).eax, __cpuid(1)) };
            if max >= 0xB {
                #[allow(unused_unsafe)]
                // SAFETY: 위와 같음.
                let b = unsafe { __cpuid_count(0xB, 0) };
                if b.ebx & 0xFFFF != 0 {
                    return b.edx;
                }
            }
            l1.ebx >> 24
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            0
        }
    }

    /// 코어 종류 (하이브리드 CPU — Intel 12세대 이후 등).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CoreType {
        /// 하이브리드가 아니거나 알 수 없음 (모든 코어가 같은 종류로 봄)
        Uniform,
        /// P 코어 (성능)
        Performance,
        /// E 코어 (효율)
        Efficient,
    }

    /// 지금 코어의 위치 정보 — **그 코어에서 직접** CPUID 로 읽는다(다른 코어의 값은 못 읽음).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Topology {
        pub apic: u32,
        pub core_type: CoreType,
        /// L3 캐시를 같이 쓰는 묶음 번호(칩렛·CCD 등). 같은 값끼리 L3 공유. 모르면 0(모두 한 묶음).
        pub l3_id: u32,
    }

    /// 지금 코어의 [`Topology`]. 펌웨어를 부르지 않으므로 일꾼 코어에서 불러도 된다.
    pub fn topology() -> Topology {
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::{__cpuid, __cpuid_count};
            let apic = apic_id();
            #[allow(unused_unsafe)]
            // SAFETY: CPUID는 부작용이 없다.
            let (v0, ext_max) = unsafe { (__cpuid(0), __cpuid(0x8000_0000).eax) };
            let max = v0.eax;
            let intel = (v0.ebx, v0.edx, v0.ecx) == (0x756e_6547, 0x4965_6e69, 0x6c65_746e); // "GenuineIntel"
            // 하이브리드: CPUID 7.EDX[15], 코어 종류: CPUID 0x1A.EAX[31:24] (0x40 = P, 0x20 = E)
            let mut core_type = CoreType::Uniform;
            if max >= 0x1A {
                #[allow(unused_unsafe)]
                // SAFETY: 위와 같음.
                let (l7, l1a) = unsafe { (__cpuid_count(7, 0), __cpuid_count(0x1A, 0)) };
                if l7.edx & (1 << 15) != 0 {
                    core_type = match l1a.eax >> 24 {
                        0x40 => CoreType::Performance,
                        0x20 => CoreType::Efficient,
                        _ => CoreType::Uniform,
                    };
                }
            }
            // L3 공유 범위: Intel 은 CPUID 4, AMD 는 0x8000001D (같은 형식). EAX[25:14]+1 = 공유하는 논리 코어 수.
            let leaf = if intel && max >= 4 {
                Some(4)
            } else if !intel && ext_max >= 0x8000_001D {
                Some(0x8000_001D)
            } else {
                None
            };
            let mut l3_id = 0;
            if let Some(leaf) = leaf {
                for sub in 0..16 {
                    #[allow(unused_unsafe)]
                    // SAFETY: 위와 같음.
                    let c = unsafe { __cpuid_count(leaf, sub) };
                    if c.eax & 0x1F == 0 {
                        break;
                    }
                    if (c.eax >> 5) & 7 == 3 {
                        let sharing = ((c.eax >> 14) & 0xFFF) + 1;
                        let shift = u32::BITS - (sharing - 1).leading_zeros(); // 올림 log2
                        l3_id = apic.checked_shr(shift).unwrap_or(0);
                        break;
                    }
                }
            }
            Topology { apic, core_type, l3_id }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Topology { apic: 0, core_type: CoreType::Uniform, l3_id: 0 }
        }
    }
}

/// 장치 레지스터(MMIO) 읽기·쓰기 — volatile. 펌웨어를 부르지 않으므로 어느 코어에서나 쓸 수 있다
/// (예: 예약 코어가 xHCI 를 전담할 때).
pub mod mmio {
    /// 레지스터 영역 하나.
    #[derive(Clone, Copy)]
    pub struct Mmio {
        base: usize,
    }

    impl Mmio {
        /// # Safety
        /// `base`는 장치 레지스터 영역의 시작 주소(그대로 접근 가능하게 매핑됨)여야 하고, 이후 읽기·쓰기의
        /// 위치는 그 영역 안이어야 한다(UEFI 는 메모리를 그대로 매핑하므로 PCI BAR 물리 주소를 쓴다).
        pub const unsafe fn new(base: u64) -> Self {
            Self { base: base as usize }
        }
        pub fn read8(&self, off: usize) -> u8 {
            // SAFETY: new 의 약속.
            unsafe { core::ptr::read_volatile((self.base + off) as *const u8) }
        }
        pub fn write8(&self, off: usize, v: u8) {
            // SAFETY: new 의 약속.
            unsafe { core::ptr::write_volatile((self.base + off) as *mut u8, v) }
        }
        pub fn read16(&self, off: usize) -> u16 {
            // SAFETY: new 의 약속(2 바이트 정렬 위치).
            unsafe { core::ptr::read_volatile((self.base + off) as *const u16) }
        }
        pub fn write16(&self, off: usize, v: u16) {
            // SAFETY: new 의 약속(2 바이트 정렬 위치).
            unsafe { core::ptr::write_volatile((self.base + off) as *mut u16, v) }
        }
        pub fn read32(&self, off: usize) -> u32 {
            // SAFETY: new 의 약속.
            unsafe { core::ptr::read_volatile((self.base + off) as *const u32) }
        }
        pub fn write32(&self, off: usize, v: u32) {
            // SAFETY: new 의 약속.
            unsafe { core::ptr::write_volatile((self.base + off) as *mut u32, v) }
        }
        /// 64비트 레지스터를 32비트 두 번(아래 → 위)으로 읽는다(32비트만 받는 컨트롤러도 있음).
        pub fn read64(&self, off: usize) -> u64 {
            u64::from(self.read32(off)) | (u64::from(self.read32(off + 4)) << 32)
        }
        /// 64비트 레지스터를 32비트 두 번(아래 → 위)으로 쓴다.
        pub fn write64(&self, off: usize, v: u64) {
            self.write32(off, v as u32);
            self.write32(off + 4, (v >> 32) as u32);
        }
        /// 이 영역 안 `off`부터의 새 영역.
        pub fn sub(&self, off: usize) -> Self {
            Self { base: self.base + off }
        }
    }
}

/// ACPI DMAR(VT-d) 표 해석·소리 DMA 허락 판정 — 순수 계산 (9.0.23 `uefi/vtd.c`). 펌웨어 쪽은 `uefi::vtd`.
pub mod dmar;

/// CPU·타이머 계산(TSC 주파수·교정 수학·MTRR 읽기·열 센서 해석) — 순수 함수. 쓰는 쪽은 `uefi`.
pub mod cpuinfo;
/// PCI 설정 공간 순수 해석(BAR 값·기능 목록 따라가기) — 호스트에서 시험된다. 쓰는 쪽은 `uefi::bus::PciDev`.
pub mod pci_core;
/// HD Audio 순수 계산(연결 목록 range·응답 걸러내기·죽은 코덱 판정·GPIO verb·퀴크 표·진단 모음) — 호스트에서 시험된다.
pub mod hda_core;
/// ALC298 뒤의 스피커 앰프 켜는 값 (LG 그램·갤럭시북)
pub mod hda_amp;
/// ACPI 직접 끄기 값 풀이
pub mod acpi_s5;
/// 기종 특수 처리(BOARD 블록)와 내장 처리 사이의 연결부 (순수 코드)
pub mod board_hook;
/// 부팅 때 만든 'static 값을 바꿔 끼우는 칸 (USB 글꼴·아이콘 — 위층은 `unsafe` 금지)
pub mod sref;
/// 받은 바이트 영역에 값을 놓아 참조로 바꾸는 안전한 함수 (셸의 큰 장치·버퍼 — 위층은 `unsafe` 금지, 구조조정 P4)
pub mod place;
/// virtio-snd 출력 드라이버(virtio 1.2 §5.14, QEMU·KVM 가상 소리) — 레지스터·DMA 를 트레이트로 가려 호스트에서 가짜 장치로 시험된다.
pub mod virtio_snd;
/// virtio-snd 의 UEFI 붙임(PCI 1AF4:1059 찾기·BAR·DMA 잡기·끝내기)
#[cfg(target_os = "uefi")]
pub mod virtio_snd_pci;

/// I2C 터치패드의 순수한 부분(보고서 설명자·보고 풀기)과 메인 ↔ IO 코어 넘김 칸 — 레지스터 쪽은 `uefi::i2ctp`
pub mod tpcore;
/// 터치패드 블록(TOUCH .DRV)을 붙박이 I2C 터치패드 길에 붙이는 순수한 부분 (블록 먼저·안 되면 붙박이, 걸음 고리, 지킴이)
pub mod tpblock;

#[cfg(target_os = "uefi")]
pub mod uefi;

/// HD Audio 출력 (S1c) — 펌웨어가 아니라 PCI·MMIO 직접. 기다림만 펌웨어 Stall.
#[cfg(target_os = "uefi")]
pub mod hda;


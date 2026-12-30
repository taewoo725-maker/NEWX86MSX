// made in Kim.T.W. 수정일 : 2026-12-30
//! UEFI 경계 — 펌웨어 표·콘솔·대기·MP Services. 모든 공개 함수는 [`BspToken`]을 요구한다(메인 코어 전용).
//!
//! 구조체는 필요한 칸까지만 UEFI 규격 순서대로 정의한다.

use crate::BspToken;
use core::ffi::c_void;
use core::sync::atomic::{AtomicPtr, Ordering};

pub type Status = usize;
pub type Event = *mut c_void;
pub const SUCCESS: Status = 0;

#[repr(C)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
struct SimpleTextOutput {
    reset: *const c_void,
    output_string: extern "efiapi" fn(this: *mut SimpleTextOutput, s: *const u16) -> Status,
}

#[repr(C)]
struct InputKey {
    scan_code: u16,
    unicode_char: u16,
}

#[repr(C)]
struct SimpleTextInput {
    reset: extern "efiapi" fn(this: *mut SimpleTextInput, extended_verification: u8) -> Status,
    read_key_stroke: extern "efiapi" fn(this: *mut SimpleTextInput, key: *mut InputKey) -> Status,
    wait_for_key: Event,
}

#[repr(C)]
struct BootServices {
    hdr: TableHeader,
    f: [*const c_void; 44],
}
const BS_CREATE_EVENT: usize = 7;
const BS_WAIT_FOR_EVENT: usize = 9;
const BS_STALL: usize = 28;
const BS_LOCATE_PROTOCOL: usize = 37;

#[repr(C)]
pub struct SystemTable {
    hdr: TableHeader,
    firmware_vendor: *const u16,
    firmware_revision: u32,
    console_in_handle: *mut c_void,
    con_in: *mut SimpleTextInput,
    console_out_handle: *mut c_void,
    con_out: *mut SimpleTextOutput,
    standard_error_handle: *mut c_void,
    std_err: *mut SimpleTextOutput,
    runtime_services: *mut c_void,
    boot_services: *mut BootServices,
    number_of_table_entries: usize,
    configuration_table: *const ConfigTable,
}

#[repr(C)]
struct ConfigTable {
    guid: [u8; 16],
    table: *const c_void,
}

const ACPI20_GUID: [u8; 16] = [0x71, 0xe8, 0x68, 0x88, 0xf1, 0xe4, 0xd3, 0x11, 0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81];

/// ACPI 표 하나를 찾는다(XSDT 우선, 없으면 RSDT). 서명 4글자가 맞고 길이가 `min_len` 이상인 첫 표의 (주소, 길이). 없으면 `None`.
fn find_acpi_table(t: &BspToken, sig: &[u8; 4], min_len: usize) -> Option<(*const u8, usize)> {
    let s = st(t);
    // SAFETY: 펌웨어 설정 표(number_of_table_entries 개), ACPI 표는 펌웨어 메모리에 그대로 있음. 길이·서명을 확인하며 읽기만.
    unsafe {
        let mut rsdp: *const u8 = core::ptr::null();
        for i in 0..s.number_of_table_entries {
            let e = &*s.configuration_table.add(i);
            if e.guid == ACPI20_GUID {
                rsdp = e.table as *const u8;
            }
        }
        if rsdp.is_null() || core::slice::from_raw_parts(rsdp, 8) != b"RSD PTR " {
            return None;
        }
        let rd32 = |p: *const u8| u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]);
        let rd64 = |p: *const u8| u64::from(rd32(p)) | (u64::from(rd32(p.add(4))) << 32);
        // XSDT (ACPI 2.0+) 또는 RSDT
        let (sdt, wide) = if *rsdp.add(15) >= 2 && rd64(rsdp.add(24)) != 0 {
            (rd64(rsdp.add(24)) as usize as *const u8, true)
        } else {
            (rd32(rsdp.add(16)) as usize as *const u8, false)
        };
        if sdt.is_null() {
            return None;
        }
        let len = rd32(sdt.add(4)) as usize;
        let step = if wide { 8 } else { 4 };
        let mut off = 36;
        while off + step <= len {
            let p = if wide { rd64(sdt.add(off)) as usize } else { rd32(sdt.add(off)) as usize } as *const u8;
            off += step;
            if p.is_null() || core::slice::from_raw_parts(p, 4) != sig {
                continue;
            }
            let tl = rd32(p.add(4)) as usize;
            if tl >= min_len {
                return Some((p, tl));
            }
        }
        None
    }
}

/// 교정에 쓸 수 있는 기준 시계 (ACPI PM 타이머 3.579545 MHz · HPET).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefClock {
    /// PM 타이머 I/O 포트, 32비트 여부
    PmIo(u16, bool),
    /// PM 타이머가 **메모리 주소 공간**(FADT `X_PM_TMR_BLK` ASID 0 — HW-reduced 가 아닌 최근 기기), 32비트 여부
    PmMem(u64, bool),
    /// HPET 기준 주소, 주기(펨토초), 64비트 카운터 여부
    Hpet(u64, u32, bool),
}

/// FADT 의 PM 타이머 위치(없으면 `None`: HW-reduced ACPI — FADT flags 비트 20 — 이거나 필드 없음).
fn pm_timer_clock(t: &BspToken) -> Option<RefClock> {
    let (p, flen) = find_acpi_table(t, b"FACP", 80)?;
    // SAFETY: find_acpi_table 이 길이를 확인했고 필드마다 길이를 다시 본다. 읽기만.
    unsafe {
        let rd32 = |q: *const u8| u32::from_le_bytes([*q, *q.add(1), *q.add(2), *q.add(3)]);
        let rd64 = |q: *const u8| u64::from(rd32(q)) | (u64::from(rd32(q.add(4))) << 32);
        let flags = if flen >= 116 { rd32(p.add(112)) } else { 0 };
        if flags & (1 << 20) != 0 {
            return None; // HW_REDUCED_ACPI: PM 타이머 없음
        }
        let ext32 = flags & (1 << 8) != 0; // TMR_VAL_EXT
        // X_PM_TMR_BLK (ACPI 표 5.9 GAS): 주소 공간 1 = I/O, 0 = 메모리. 없거나 0 이면 PM_TMR_BLK(I/O)
        if flen >= 220 {
            let (asid, a) = (*p.add(208), rd64(p.add(212)));
            if a != 0 {
                if asid == 1 && a <= 0xFFFF {
                    return Some(RefClock::PmIo(a as u16, ext32));
                }
                if asid == 0 && a & 3 == 0 {
                    return Some(RefClock::PmMem(a, ext32));
                }
            }
        }
        let a = rd32(p.add(76));
        if a != 0 && a <= 0xFFFF {
            return Some(RefClock::PmIo(a as u16, ext32));
        }
        None
    }
}

/// ACPI HPET 표(메모리 주소 공간만)에서 HPET 위치·주기. 카운터가 멈춰 있어도(펌웨어가 안 켬) 여기서는 모른다 — 측정 단계에서 걸러진다.
fn hpet_clock(t: &BspToken) -> Option<RefClock> {
    let (p, _) = find_acpi_table(t, b"HPET", 56)?;
    // SAFETY: 표 길이 ≥ 56 확인. HPET 레지스터는 펌웨어가 정한 MMIO(읽기만, 정렬된 64비트).
    unsafe {
        let rd32 = |q: *const u8| u32::from_le_bytes([*q, *q.add(1), *q.add(2), *q.add(3)]);
        if *p.add(40) != 0 {
            return None; // I/O 공간이면 HPET 규격이 아님
        }
        let base = u64::from(rd32(p.add(44))) | (u64::from(rd32(p.add(48))) << 32);
        if base == 0 || base & 7 != 0 {
            return None;
        }
        let gcap = (base as usize as *const u64).read_volatile();
        let period = (gcap >> 32) as u32;
        crate::cpuinfo::hpet_hz(period)?;
        Some(RefClock::Hpet(base, period, gcap & (1 << 13) != 0))
    }
}

impl RefClock {
    fn hz(self) -> u64 {
        match self {
            RefClock::PmIo(..) | RefClock::PmMem(..) => 3_579_545,
            RefClock::Hpet(_, period, _) => crate::cpuinfo::hpet_hz(period).unwrap_or(1),
        }
    }

    fn mask(self) -> u64 {
        match self {
            RefClock::PmIo(_, e) | RefClock::PmMem(_, e) => {
                if e {
                    0xFFFF_FFFF
                } else {
                    0x00FF_FFFF
                }
            }
            RefClock::Hpet(_, _, wide) => {
                if wide {
                    u64::MAX
                } else {
                    0xFFFF_FFFF
                }
            }
        }
    }

    fn read(self) -> u64 {
        // SAFETY: FADT·HPET 표가 알려 준 PM 타이머 포트/MMIO 와 HPET 주 카운터(오프셋 0xF0)를 읽기만 한다.
        let v = unsafe {
            match self {
                RefClock::PmIo(p, _) => u64::from(inl(p)),
                RefClock::PmMem(a, _) => u64::from((a as usize as *const u32).read_volatile()),
                RefClock::Hpet(b, _, _) => ((b + 0xF0) as usize as *const u64).read_volatile(),
            }
        };
        v & self.mask()
    }

    /// 카운터가 실제로 움직이는지(몇 번 읽어서). 안 움직이면 교정에 못 쓴다(HPET 을 펌웨어가 안 켠 경우 등).
    fn ticking(self) -> bool {
        let a = self.read();
        (0..20_000).any(|_| self.read() != a)
    }

    /// `ms` 밀리초 동안 TSC 와 이 시계를 같은 순간에 읽어 TSC Hz. 안 움직이면 `None`.
    /// 끝 시각은 반복문 마지막 읽기 직후의 TSC 와 그 읽기 값을 짝지어 읽기 지연이 한쪽으로 쏠리지 않게 한다.
    fn measure(self, ms: u64) -> Option<u64> {
        let (mask, target) = (self.mask(), self.hz() * ms / 1000);
        let p0 = self.read();
        let t0 = crate::time::tsc();
        for _ in 0..5_000_000u32 {
            let p = self.read();
            let t1 = crate::time::tsc();
            let el = p.wrapping_sub(p0) & mask;
            if el >= target {
                return crate::cpuinfo::hz_from_pair(t1 - t0, el, self.hz());
            }
        }
        None
    }
}

/// TSC 보정 방법
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TscMethod {
    /// ACPI PM 타이머(I/O 또는 메모리 주소)와 짝지어 60 ms × 3 (가운데 값)
    PmTimer,
    /// HPET 과 짝지어 60 ms × 3 (가운데 값) — PM 타이머가 없는 기기(HW-reduced 등)
    Hpet,
    /// CPUID 15h (결정 클럭 × 비율)
    Cpuid15,
    /// CPUID 15h 인데 결정 클럭이 0 → SDM 표 19-91 의 모델별 값
    Cpuid15Table,
    /// `MSR_PLATFORM_INFO[15:8]` × 버스 클럭 (Intel Nehalem 이후, 가상 머신 아님)
    PlatformInfo,
    /// 펌웨어 Stall 40 ms × 3 중 가장 짧게 걸린 것(Stall 은 "최소" 시간이라 길게 잡히는 쪽으로 틀리므로 최소값)
    Stall,
    /// 기준 시계 값이 CPUID·Stall 과 1 % 넘게 달라 Stall 값을 씀 (QEMU-in-WSL 에서 봄)
    StallPmDisagree,
}

/// 마지막 [`tsc_calibrate`] 의 근거 값들(진단 로그용 — 화면에 안 띄움).
#[derive(Debug, Clone, Copy, Default)]
pub struct TscReport {
    /// 기준 시계(PM 타이머/HPET)로 잰 값. 없으면 0
    pub ref_hz: u64,
    /// 기준 시계 이름 (0 없음 · 1 PM I/O · 2 PM 메모리 · 3 HPET)
    pub ref_kind: u8,
    /// CPUID 16h 기본 주파수 MHz — **표시용**(SDM: 실제 값이 아님, 계산에 안 씀). 없으면 0
    pub base_mhz: u32,
    /// CPUID 15h 로 계산한 값(없으면 0), 출처는 [`crate::cpuinfo::CpuidSrc`]
    pub cpuid_hz: u64,
    pub cpuid_src: u8,
    /// Stall 로 잰 값(교차 확인을 했을 때만, 없으면 0)
    pub stall_hz: u64,
    /// CPUID 0x80000007 EDX[8]: 불변(invariant) TSC
    pub invariant: bool,
    pub family: u32,
    pub model: u32,
    /// 보정에 걸린 대략의 시간(마이크로초, TSC 로 측정)
    pub took_us: u64,
}

fn inl(port: u16) -> u32 {
    let v: u32;
    // SAFETY: x86 포트 입력 — ACPI PM 타이머 포트만(FADT 가 알려 준 것).
    unsafe { core::arch::asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack, preserves_flags)) };
    v
}

/// Stall 로 TSC 초당 틱: 40 ms × 3 번 중 가장 적게 흐른 값. 펌웨어 Stall 은 "**최소** 그 시간"만 보장해서 한 번 잰 값은 Hz 가 크게 나오는 쪽으로 틀린다.
fn stall_min_hz(t: &BspToken) -> u64 {
    let mut m = u64::MAX;
    for _ in 0..3 {
        let t0 = crate::time::tsc();
        stall(t, 40_000);
        m = m.min(crate::time::tsc() - t0);
    }
    crate::cpuinfo::stall_hz_from_min(m, 40_000)
}

/// CPUID 로 얻은 정보.
struct CpuidTsc {
    /// 15h 로 계산한 TSC Hz
    hz: Option<(u64, crate::cpuinfo::CpuidSrc)>,
    family: u32,
    model: u32,
    /// 불변 TSC (0x80000007 EDX[8])
    invariant: bool,
    /// 16h 기본 주파수 MHz(표시용)
    base_mhz: u32,
    /// `MSR_PLATFORM_INFO` 를 읽어도 되는 CPU 인지
    platform_info_ok: bool,
}

#[allow(unused_unsafe)]
fn cpuid_tsc() -> CpuidTsc {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // SAFETY: CPUID 는 부작용이 없다.
    unsafe {
        let v0 = __cpuid(0);
        let max = v0.eax;
        let intel = (v0.ebx, v0.edx, v0.ecx) == (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
        let v1 = __cpuid(1);
        let (family, model) = crate::cpuinfo::family_model(v1.eax);
        let l15 = if max >= 0x15 { __cpuid_count(0x15, 0) } else { core::arch::x86_64::CpuidResult { eax: 0, ebx: 0, ecx: 0, edx: 0 } };
        let base_mhz = if intel && max >= 0x16 { __cpuid_count(0x16, 0).eax & 0xFFFF } else { 0 };
        let invariant = __cpuid(0x8000_0000).eax >= 0x8000_0007 && __cpuid(0x8000_0007).edx & (1 << 8) != 0;
        CpuidTsc {
            hz: crate::cpuinfo::cpuid_tsc_hz(max, (l15.eax, l15.ebx, l15.ecx), family, model, intel),
            family,
            model,
            invariant,
            base_mhz,
            platform_info_ok: crate::cpuinfo::platform_info_allowed(intel, v1.ecx & (1 << 31) != 0, family, model),
        }
    }
}

/// TSC 초당 틱을 가장 믿을 만한 방법으로 (9.0.23 은 Stall 100 ms 한 번뿐).
///
/// 순서: ① 기준 시계 — ACPI PM 타이머(I/O 포트 또는 메모리 주소) → HPET: TSC 와 같은 순간에 읽어 60 ms × 3 번의 가운데 값
/// (SMI 가 한 번 끼어도 가운데 값이 흡수; 예전 200 ms × 3 = 0.6 s 에서 단축 — 3.58 MHz 에서 60 ms = 21 만 틱이라 ±1 틱 오차는 5 ppm).
/// ② 교차 확인 — CPUID 15h/16h 계산값이 있으면 그것과(공짜), 없으면 Stall(최소 3회 40 ms)과 1 % 안에서 맞는지. 어긋나면 Stall 값을 쓴다(9.0.23 과 같은 안전장치).
/// ③ 기준 시계가 없거나 못 쓰면: CPUID 15h(결정 클럭 0 이면 표 19-91) → `MSR_PLATFORM_INFO[15:8]`×버스 클럭(Intel Nehalem 이후, 가상 머신 제외) → Stall(최소 3회).
/// CPUID 16h 는 SDM 이 "실제 값 아님"이라 계산에 쓰지 않고 [`TscReport::base_mhz`] 표시만.
/// AMD 는 CPUID 15h 가 없다 → PM 타이머/HPET → Stall.
/// QEMU 에서 Stall 한 번은 실행마다 ±5 % 흔들렸음 (11-24) — 두 시계를 같은 순간에 읽으면 그 사이 멈춤과 상관없다.
pub fn tsc_calibrate(t: &BspToken) -> (u64, TscMethod) {
    let began = crate::time::tsc();
    let ci = cpuid_tsc();
    let cpuid = ci.hz;
    let mut rep = TscReport { invariant: ci.invariant, family: ci.family, model: ci.model, base_mhz: ci.base_mhz, ..TscReport::default() };
    if let Some((hz, src)) = cpuid {
        rep.cpuid_hz = hz;
        rep.cpuid_src = src as u8 + 1;
    }
    let (hz, method) = 'pick: {
        // ① 기준 시계
        let clocks = [pm_timer_clock(t), hpet_clock(t)];
        for c in clocks.iter().flatten() {
            if !c.ticking() {
                continue;
            }
            let mut r = [0u64; 3];
            let mut ok = true;
            for x in &mut r {
                match c.measure(60) {
                    Some(v) => *x = v,
                    None => ok = false,
                }
            }
            if !ok {
                continue;
            }
            let hz = crate::cpuinfo::median3(r);
            let (kind, m) = match c {
                RefClock::PmIo(..) => (1, TscMethod::PmTimer),
                RefClock::PmMem(..) => (2, TscMethod::PmTimer),
                RefClock::Hpet(..) => (3, TscMethod::Hpet),
            };
            rep.ref_hz = hz;
            rep.ref_kind = kind;
            // ② 교차 확인
            if cpuid.is_some() {
                if let Some((ch, _)) = cpuid
                    && crate::cpuinfo::agree(hz, ch, 10)
                {
                    break 'pick (hz, m);
                }
            } else {
                let st = stall_min_hz(t);
                rep.stall_hz = st;
                if crate::cpuinfo::agree(hz, st, 10) {
                    break 'pick (hz, m);
                }
                break 'pick (st, TscMethod::StallPmDisagree);
            }
            // CPUID 와 어긋남 → 어느 쪽이 맞는지 Stall 이 가른다(9.0.23 과 같은 값)
            let st = stall_min_hz(t);
            rep.stall_hz = st;
            break 'pick (st, TscMethod::StallPmDisagree);
        }
        // ③ 기준 시계가 없다
        if let Some((hz, src)) = cpuid {
            break 'pick (hz, if src == crate::cpuinfo::CpuidSrc::Crystal { TscMethod::Cpuid15 } else { TscMethod::Cpuid15Table });
        }
        // MSR_PLATFORM_INFO(0xCE) × 버스 클럭: CPUID·모델 문을 통과한 Intel 에서만 읽는다(#GP 방지)
        if ci.platform_info_ok
            && let Some(hz) = crate::cpuinfo::platform_info_tsc_hz(rdmsr(0xCE), ci.family, ci.model)
        {
            break 'pick (hz, TscMethod::PlatformInfo);
        }
        let st = stall_min_hz(t);
        rep.stall_hz = st;
        (st, TscMethod::Stall)
    };
    // 근거 값 남기기는 시험판(진단 로그)만
    let _ = (rep, began);
    (hz, method)
}

/// 저장장치(블록 장치) — 길 A′ 조사용, 읽기만.
#[path = "uefi_blk.rs"]
pub mod blk;
/// PCI·펌웨어 USB 장치·장치 경로 — IO1-0 조사용, 읽기만.
#[path = "uefi_bus.rs"]
pub mod bus;
/// 화면(GOP)·EDID — S1a.
#[path = "uefi_gop.rs"]
pub mod gop;
/// 화면이 지금 그리는 줄 읽기 (화면 맞추기) — 읽기만.
#[path = "uefi_vsync.rs"]
pub mod vsync;
/// 부팅 볼륨 파일 읽기(LoadedImage → Simple File System) — S1a. 쓰기는 없음.
#[path = "uefi_file.rs"]
pub mod file;
/// UEFI 변수: USB 늘리기를 위한 "다음 한 번은 펌웨어 USB 로" 표시.
#[path = "uefi_nv.rs"]
pub mod nv;

/// 알림 함수 모양 (`EFI_EVENT_NOTIFY`)
pub type TimerNotify = extern "efiapi" fn(ev: *mut c_void, ctx: *mut c_void);

/// 주기 타이머 시작(`period_ms` 마다 `notify` — TPL_CALLBACK). 펌웨어가 프로그램이 멈춘 동안에도 불러 준다.
/// 제품판도 쓴다: 소리 멈춤 감시(`hda::hda_watch` — 메인 고리가 멈추면 소리 링을 0 으로 채워 되풀이 소리를 막음).
pub fn timer_start(t: &BspToken, period_ms: u64, notify: TimerNotify) -> bool {
    // SAFETY: CreateEvent(7)·SetTimer(8) 함수 모양은 규격대로. 종류 = EVT_TIMER | EVT_NOTIFY_SIGNAL (0x8000_0000 | 0x200), TPL_CALLBACK = 8.
    unsafe {
        let ce: extern "efiapi" fn(u32, usize, TimerNotify, *const c_void, *mut *mut c_void) -> Status = core::mem::transmute(bs_fn(t, 7));
        let set: extern "efiapi" fn(*mut c_void, u32, u64) -> Status = core::mem::transmute(bs_fn(t, 8));
        let mut ev: *mut c_void = core::ptr::null_mut();
        if ce(0x8000_0200, 8, notify, core::ptr::null(), &mut ev) != SUCCESS {
            return false;
        }
        set(ev, 1, period_ms * 10_000) == SUCCESS // TimerPeriodic = 1, 100 ns 단위
    }
}
/// [`timer_start_stoppable`] 로 건 주기 타이머 (펌웨어 이벤트 손잡이)
pub struct TimerHandle(usize);

/// [`timer_start`] 와 같되 나중에 [`timer_stop`] 으로 끌 수 있다 (부팅 타이틀처럼 잠깐만 도는 것).
pub fn timer_start_stoppable(t: &BspToken, period_ms: u64, notify: TimerNotify) -> Option<TimerHandle> {
    // SAFETY: CreateEvent(7)·SetTimer(8)·CloseEvent(11) 함수 모양은 규격대로. 종류 = EVT_TIMER | EVT_NOTIFY_SIGNAL, TPL_CALLBACK = 8.
    unsafe {
        let ce: extern "efiapi" fn(u32, usize, TimerNotify, *const c_void, *mut *mut c_void) -> Status = core::mem::transmute(bs_fn(t, 7));
        let set: extern "efiapi" fn(*mut c_void, u32, u64) -> Status = core::mem::transmute(bs_fn(t, 8));
        let close: extern "efiapi" fn(*mut c_void) -> Status = core::mem::transmute(bs_fn(t, 11));
        let mut ev: *mut c_void = core::ptr::null_mut();
        if ce(0x8000_0200, 8, notify, core::ptr::null(), &mut ev) != SUCCESS || ev.is_null() {
            return None;
        }
        if set(ev, 1, period_ms * 10_000) != SUCCESS {
            close(ev);
            return None;
        }
        Some(TimerHandle(ev as usize))
    }
}

/// [`timer_start_stoppable`] 로 건 타이머를 끄고 없앤다. 돌아온 뒤에는 알림 함수가 다시 불리지 않는다.
pub fn timer_stop(t: &BspToken, h: TimerHandle) {
    // SAFETY: SetTimer(8, TimerCancel = 0)·CloseEvent(11) 함수 모양은 규격대로. 손잡이는 위에서 만든 것이고 여기서 한 번만 닫는다(값으로 받아 없앰).
    unsafe {
        let set: extern "efiapi" fn(*mut c_void, u32, u64) -> Status = core::mem::transmute(bs_fn(t, 8));
        let close: extern "efiapi" fn(*mut c_void) -> Status = core::mem::transmute(bs_fn(t, 11));
        let ev = h.0 as *mut c_void;
        set(ev, 0, 0);
        close(ev);
    }
}
/// 펌웨어 파일 시스템 볼륨 여러 개(목록·범위 읽기) — USB 고르기 펌웨어 길.
#[path = "uefi_sfs.rs"]
pub mod sfs;
/// PS/2 키보드 직접 받기 — S1b.
#[path = "uefi_ps2.rs"]
pub mod ps2;
/// 펌웨어 USB 위의 부트 키보드 — S1b.
#[path = "uefi_usbkbd.rs"]
pub mod usbkbd;
/// 펌웨어 길의 마우스·게임패드·펌웨어 포인터(I2C 터치패드 등) — 입력 장치 이식.
#[path = "uefi_hidin.rs"]
pub mod hidin;
/// I2C 터치패드(HID over I2C, AMD DesignWare) — 입력 장치 이식.
#[path = "uefi_i2ctp.rs"]
pub mod i2ctp;
/// 부팅 전 DMA 보호(VT-d) PC 에서 소리 DMA 영역 허락받기 — 9.0.23 `uefi/vtd.c`.
#[path = "uefi_vtd.rs"]
pub mod vtd;

/// 모든 장치 연결 (9.0.23 `efi_main`: 다른 디스크와 USB 도 보이게 — ConnectController(모든 손잡이, 재귀)).
pub fn connect_all(t: &BspToken) {
    let mut hs = [core::ptr::null_mut(); 1024];
    // AllHandles = 0: LocateHandleBuffer(0, null, …) 은 bus::handles_with 와 모양이 달라 여기서 직접
    // SAFETY: LocateHandleBuffer·ConnectController·FreePool 함수 모양은 규격대로.
    unsafe {
        let lhb: extern "efiapi" fn(u32, *const Guid, *const c_void, *mut usize, *mut *mut *mut c_void) -> Status =
            core::mem::transmute(bs_fn(t, 36));
        let conn: extern "efiapi" fn(*mut c_void, *const c_void, *const c_void, u8) -> Status = core::mem::transmute(bs_fn(t, 30));
        let free: extern "efiapi" fn(*mut c_void) -> Status = core::mem::transmute(bs_fn(t, 6));
        let (mut n, mut p): (usize, *mut *mut c_void) = (0, core::ptr::null_mut());
        if lhb(0, core::ptr::null(), core::ptr::null(), &mut n, &mut p) != SUCCESS || p.is_null() {
            return;
        }
        let k = n.min(hs.len());
        for (i, h) in hs.iter_mut().enumerate().take(k) {
            *h = *p.add(i);
        }
        free(p.cast());
        for &h in &hs[..k] {
            conn(h, core::ptr::null(), core::ptr::null(), 1);
        }
    }
}

#[repr(C)]
pub(crate) struct Guid(u32, u16, u16, [u8; 8]);
const MP_SERVICES_GUID: Guid = Guid(0x3fdd_a605, 0xa76e, 0x4f46, [0xad, 0x29, 0x12, 0xf4, 0x53, 0x1b, 0x3d, 0x08]);

/// 일꾼 코어에서 돌릴 함수 (펌웨어를 부르면 안 됨 — 계산·원자 연산만).
pub type ApProcedure = extern "efiapi" fn(arg: *mut c_void);

/// `EFI_PROCESSOR_INFORMATION` 앞부분(규격 순서). 펌웨어에 따라 뒤에 확장 칸을 더 쓸 수 있어
/// 받을 자리는 넉넉하게 잡는다([`Mp::processor_info`]).
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessorInformation {
    processor_id: u64,
    status_flag: u32,
    package: u32,
    core: u32,
    thread: u32,
}
const PROCESSOR_AS_BSP_BIT: u32 = 1 << 0;
const PROCESSOR_ENABLED_BIT: u32 = 1 << 1;
const PROCESSOR_HEALTH_STATUS_BIT: u32 = 1 << 2;

/// 코어 하나의 정보.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuInfo {
    /// APIC ID (펌웨어가 알려 주는 값)
    pub apic_id: u64,
    pub is_bsp: bool,
    pub enabled: bool,
    pub healthy: bool,
    pub package: u32,
    pub core: u32,
    pub thread: u32,
}

#[repr(C)]
struct MpServices {
    get_number_of_processors: extern "efiapi" fn(this: *mut MpServices, total: *mut usize, enabled: *mut usize) -> Status,
    get_processor_info: extern "efiapi" fn(this: *mut MpServices, processor_number: usize, info: *mut ProcessorInformation) -> Status,
    startup_all_aps: extern "efiapi" fn(
        this: *mut MpServices,
        procedure: ApProcedure,
        single_thread: u8,
        wait_event: Event,
        timeout_us: usize,
        arg: *mut c_void,
        failed_cpus: *mut *mut usize,
    ) -> Status,
    startup_this_ap: extern "efiapi" fn(
        this: *mut MpServices,
        procedure: ApProcedure,
        processor_number: usize,
        wait_event: Event,
        timeout_us: usize,
        arg: *mut c_void,
        finished: *mut u8,
    ) -> Status,
    switch_bsp: *const c_void,
    enable_disable_ap: *const c_void,
    who_am_i: extern "efiapi" fn(this: *mut MpServices, processor_number: *mut usize) -> Status,
}

static SYSTEM_TABLE: AtomicPtr<SystemTable> = AtomicPtr::new(core::ptr::null_mut());
static IMAGE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

/// 진입점에서 한 번: 시스템 표를 기억하고 메인 코어 열쇠를 만든다.
///
/// # Safety
/// UEFI 진입점(BSP)에서 펌웨어가 준 시스템 표로 단 한 번만 부른다.
pub unsafe fn init(st: *mut SystemTable) -> BspToken {
    SYSTEM_TABLE.store(st, Ordering::Release);
    // SAFETY: 호출자 약속(진입점에서 한 번).
    unsafe { BspToken::new() }
}

/// [`init`] + 이 프로그램의 이미지 손잡이도 기억한다(부팅 볼륨 찾기 — [`file`]).
///
/// # Safety
/// [`init`] 과 같음. `image` 는 진입점이 받은 값.
pub unsafe fn init_with_image(st: *mut SystemTable, image: *mut c_void) -> BspToken {
    IMAGE.store(image, Ordering::Release);
    // SAFETY: 호출자 약속.
    unsafe { init(st) }
}

pub(crate) fn image(_t: &BspToken) -> *mut c_void {
    IMAGE.load(Ordering::Acquire)
}

const BS_ALLOCATE_PAGES: usize = 2;
const BS_SET_WATCHDOG_TIMER: usize = 29;

/// 펌웨어 감시 타이머 끄기 (9.0.23 `SetWatchdogTimer(0)` — 안 끄면 5분 뒤 재부팅).
pub fn watchdog_off(t: &BspToken) {
    // SAFETY: SetWatchdogTimer 함수 모양은 규격대로.
    let f: extern "efiapi" fn(usize, u64, usize, *const u16) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_SET_WATCHDOG_TIMER)) };
    f(0, 0, 0, core::ptr::null());
}

/// 펌웨어 감시 타이머 걸기: `secs` 초 안에 [`watchdog_off`] 로 풀지 않으면 펌웨어가 PC 를 다시 시작한다.
/// 드라이버 블록을 켜는 동안만 쓴다 (켜다 멈춘 블록 → 저절로 다시 시작 → 다음 부팅은 그 블록을 건너뜀, 마스터님 2026-12-18).
/// 감시 코드는 펌웨어 몫(0~0xFFFF) 밖의 값.
pub fn watchdog_arm(t: &BspToken, secs: usize) {
    // SAFETY: SetWatchdogTimer 함수 모양은 규격대로.
    let f: extern "efiapi" fn(usize, u64, usize, *const u16) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_SET_WATCHDOG_TIMER)) };
    f(secs, 0x1_0000, 0, core::ptr::null());
}

/// 콘솔 화면 지우기 (ConOut ClearScreen).
pub fn clear_screen(t: &BspToken) {
    let co = st(t).con_out;
    if co.is_null() {
        return;
    }
    // SAFETY: SIMPLE_TEXT_OUTPUT 의 7번째 칸(0부터 6) = ClearScreen.
    unsafe {
        let f = *(co as *const *const c_void).add(6);
        let f: extern "efiapi" fn(*mut SimpleTextOutput) -> Status = core::mem::transmute(f);
        f(co);
    }
}

/// 펌웨어 메모리 지도에서 (쓸 수 있는 메모리 전체, 남은 메모리) 바이트를 센다 (UEFI `GetMemoryMap`, 시스템 보기 성능 > 메모리).
/// `buf` = 지도를 받을 자리(64 KiB 정도 — 모자라면 `None`). 전체 = 적재 코드·자료·부팅 코드·자료·런타임·남는 메모리·ACPI 회수 가능, 남음 = 남는 메모리.
pub fn memory_totals(t: &BspToken, buf: &mut [u8]) -> Option<(u64, u64)> {
    const BS_GET_MEMORY_MAP: usize = 4;
    let mut size = buf.len();
    let (mut key, mut dsz, mut dver) = (0usize, 0usize, 0u32);
    // SAFETY: GetMemoryMap 함수 모양은 규격대로 (크기·지도·열쇠·서술자 크기·판 — 크기와 지도는 `buf` 안).
    let f: extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_GET_MEMORY_MAP)) };
    if f(&mut size, buf.as_mut_ptr(), &mut key, &mut dsz, &mut dver) != SUCCESS || dsz < 40 {
        return None;
    }
    let (mut total, mut free) = (0u64, 0u64);
    let mut off = 0;
    while off + 40 <= size.min(buf.len()) {
        let ty = u32::from_le_bytes(buf[off..off + 4].try_into().ok()?);
        let pages = u64::from_le_bytes(buf[off + 24..off + 32].try_into().ok()?);
        let bytes = pages * 4096;
        if matches!(ty, 1..=7 | 9) {
            total += bytes;
        }
        if ty == 7 {
            free += bytes;
        }
        off += dsz;
    }
    Some((total, free))
}

/// 부팅 때 한 번 쓰는 큰 메모리 (`AllocatePages`, EfiLoaderData). `below_4g` 면 4 GiB 아래.
/// 0 으로 채워 돌려준다. 돌려주지 않는다(프로그램 끝까지 씀 — RT2 의 "부팅 때 한 번 잡음").
pub fn alloc_pages(t: &BspToken, bytes: usize, below_4g: bool) -> Option<&'static mut [u8]> {
    let pages = bytes.div_ceil(4096);
    // SAFETY: AllocatePages 함수 모양은 규격대로. 종류 0 = AnyPages, 1 = MaxAddress. 메모리 종류 2 = LoaderData.
    let f: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_ALLOCATE_PAGES)) };
    let mut addr: u64 = if below_4g { 0xFFFF_FFFF } else { 0 };
    if f(u32::from(below_4g), 2, pages, &mut addr) != SUCCESS || addr == 0 {
        return None;
    }
    // SAFETY: 펌웨어가 방금 준 pages×4 KiB 영역, 이 프로그램만 쓴다(돌려주지 않음).
    let s = unsafe { core::slice::from_raw_parts_mut(addr as usize as *mut u8, pages * 4096) };
    s.fill(0);
    Some(&mut s[..bytes])
}

/// 드라이버 블록(.DRV)을 올릴 메모리 (`AllocatePages`, **EfiLoaderCode** — 펌웨어의 실행 금지(NX) 정책은 보통 Data 에만 건다).
/// 그래도 페이지 표에 실행 금지 비트가 있으면 [`allow_exec`] 로 지운다. 0 으로 채움, 돌려주지 않음.
pub fn alloc_code_pages(t: &BspToken, bytes: usize) -> Option<&'static mut [u8]> {
    let pages = bytes.div_ceil(4096);
    // SAFETY: AllocatePages 함수 모양은 규격대로. 종류 0 = AnyPages, 메모리 종류 1 = LoaderCode.
    let f: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_ALLOCATE_PAGES)) };
    let mut addr: u64 = 0;
    if f(0, 1, pages, &mut addr) != SUCCESS || addr == 0 {
        return None;
    }
    // SAFETY: 펌웨어가 방금 준 pages×4 KiB 영역, 이 프로그램만 쓴다(돌려주지 않음).
    let s = unsafe { core::slice::from_raw_parts_mut(addr as usize as *mut u8, pages * 4096) };
    s.fill(0);
    allow_exec(base_of(s), (pages * 4096) as u64);
    Some(&mut s[..bytes])
}

fn base_of(s: &[u8]) -> u64 {
    s.as_ptr() as u64
}

/// 지금 페이지 표에서 이 범위를 가리키는 모든 단계 항목의 실행 금지 비트(63)를 지운다. 지운 항목 수.
/// (다른 코어도 같은 페이지 표를 쓴다 — 실행 허용만 넓히는 일이라 그쪽 TLB 가 낡아도 해가 없다)
pub fn allow_exec(base: u64, size: u64) -> u32 {
    const ADDR: u64 = 0x000F_FFFF_FFFF_F000;
    const XD: u64 = 1 << 63;
    let tbl = |e: u64| (e & ADDR) as usize as *mut u64;
    let (cr0, cr3, cr4): (u64, u64, u64);
    // SAFETY: ring 0 제어 레지스터 읽기.
    unsafe {
        core::arch::asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        core::arch::asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
        core::arch::asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    }
    let la57 = (cr4 >> 12) & 1 != 0;
    let mut n = 0u32;
    let mut clr = |e: *mut u64| {
        // SAFETY: 아래에서 확인한 현재 페이지 표 항목
        unsafe {
            if *e & XD != 0 {
                *e &= !XD;
                n += 1;
            }
        }
    };
    // SAFETY: WP 끄기 (펌웨어 페이지 표가 읽기 전용일 수 있음) — 끝에서 되돌림. 표는 같은 주소 매핑.
    unsafe {
        core::arch::asm!("mov cr0, {}", in(reg) cr0 & !(1 << 16), options(nostack, preserves_flags));
        let mut a = base & !0xFFF;
        while a < base + size {
            let mut pml4 = tbl(cr3);
            if la57 {
                let e5 = pml4.add(((a >> 48) & 511) as usize);
                if *e5 & 1 == 0 {
                    break;
                }
                clr(e5);
                pml4 = tbl(*e5);
            }
            let e4 = pml4.add(((a >> 39) & 511) as usize);
            if *e4 & 1 == 0 {
                break;
            }
            clr(e4);
            let e3 = tbl(*e4).add(((a >> 30) & 511) as usize);
            if *e3 & 1 == 0 {
                break;
            }
            clr(e3);
            if *e3 & 0x80 != 0 {
                a = (a | ((1 << 30) - 1)) + 1;
                continue;
            }
            let e2 = tbl(*e3).add(((a >> 21) & 511) as usize);
            if *e2 & 1 == 0 {
                break;
            }
            clr(e2);
            if *e2 & 0x80 != 0 {
                a = (a | 0x1F_FFFF) + 1;
                continue;
            }
            let e1 = tbl(*e2).add(((a >> 12) & 511) as usize);
            if *e1 & 1 != 0 {
                clr(e1);
            }
            a += 0x1000;
        }
        core::arch::asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
        core::arch::asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags)); // TLB 비우기
    }
    n
}

/// SMBIOS 구조 영역 (3.0 표 먼저, 없으면 2.x). PC 지문(시스템 UUID)에 쓴다. 없으면 `None`.
pub fn smbios_structs(t: &BspToken) -> Option<&'static [u8]> {
    const SMBIOS3: [u8; 16] = [0x44, 0x15, 0xfd, 0xf2, 0x94, 0x97, 0x2c, 0x4a, 0x99, 0x2e, 0xe5, 0xbb, 0xcf, 0x20, 0xe3, 0x94];
    const SMBIOS2: [u8; 16] = [0x31, 0x2d, 0x9d, 0xeb, 0x88, 0x2d, 0xd3, 0x11, 0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d];
    let s = st(t);
    // SAFETY: 펌웨어 설정 표와 그것이 가리키는 SMBIOS 진입점(펌웨어 메모리). 앵커 글자·길이를 확인하며 읽기만.
    unsafe {
        let find = |g: &[u8; 16]| (0..s.number_of_table_entries).map(|i| &*s.configuration_table.add(i)).find(|e| e.guid == *g).map(|e| e.table as *const u8);
        let rd32 = |p: *const u8| u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]);
        if let Some(e) = find(&SMBIOS3).filter(|e| !e.is_null() && core::slice::from_raw_parts(*e, 5) == b"_SM3_") {
            let len = rd32(e.add(12)) as usize;
            let addr = u64::from(rd32(e.add(16))) | (u64::from(rd32(e.add(20))) << 32);
            if addr != 0 && (1..0x10_0000).contains(&len) {
                return Some(core::slice::from_raw_parts(addr as usize as *const u8, len));
            }
        }
        let e = find(&SMBIOS2).filter(|e| !e.is_null() && core::slice::from_raw_parts(*e, 4) == b"_SM_")?;
        let len = usize::from(u16::from_le_bytes([*e.add(0x16), *e.add(0x17)]));
        let addr = rd32(e.add(0x18)) as usize;
        (addr != 0 && len > 0).then(|| core::slice::from_raw_parts(addr as *const u8, len))
    }
}

/// `slot` 마다 한 번만 잡아 프로그램 끝까지 두는 큰 자리. 다시 부르면 같은 자리를 준다 (기종을 바꿔 앱을 새로 만들 때 또 잡지 않으려고).
/// 부르는 쪽 약속: 앞서 이 `slot` 으로 받은 조각을 더는 쓰지 않을 때만 다시 부른다 (메인 코어, 앱을 새로 만드는 때).
pub fn alloc_pages_keep(t: &BspToken, slot: &core::sync::atomic::AtomicUsize, bytes: usize) -> Option<&'static mut [u8]> {
    use core::sync::atomic::Ordering::Relaxed;
    if slot.load(Relaxed) == 0 {
        slot.store(alloc_pages(t, bytes, false)?.as_mut_ptr() as usize, Relaxed);
    }
    // SAFETY: `slot` 의 주소는 바로 위에서 `alloc_pages` 가 준 `bytes` 바이트 이상의 자리(쪽 단위, 돌려주지 않음)다. `BspToken` 이 있으니
    // 메인 코어이고, 앞서 준 조각은 부르는 쪽이 더 쓰지 않는다는 약속(위 설명)으로 겹쳐 쓰이지 않는다.
    Some(unsafe { core::slice::from_raw_parts_mut(slot.load(Relaxed) as *mut u8, bytes) })
}

/// [`alloc_pages_fit`] 이 쓰는 자리 하나의 주소와 크기
pub struct Keep {
    at: core::sync::atomic::AtomicUsize,
    cap: core::sync::atomic::AtomicUsize,
}

impl Keep {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self { at: core::sync::atomic::AtomicUsize::new(0), cap: core::sync::atomic::AtomicUsize::new(0) }
    }
}

/// [`alloc_pages_keep`] 의 크기가 달라질 수 있는 판: 앞서 잡은 자리가 넉넉하면 0 으로 지워 다시 주고, 모자라면 새로 잡는다
/// (옛 자리는 버림 — 드문 일). 부르는 쪽 약속은 [`alloc_pages_keep`] 과 같다.
pub fn alloc_pages_fit(t: &BspToken, slot: &Keep, bytes: usize) -> Option<&'static mut [u8]> {
    use core::sync::atomic::Ordering::Relaxed;
    if slot.at.load(Relaxed) == 0 || slot.cap.load(Relaxed) < bytes {
        let mem = alloc_pages(t, bytes, false)?;
        slot.at.store(mem.as_mut_ptr() as usize, Relaxed);
        slot.cap.store(bytes, Relaxed);
        return Some(mem);
    }
    // SAFETY: `at` 은 `alloc_pages` 가 준 `cap` 바이트 이상의 자리(돌려주지 않음)이고 `bytes <= cap` 이다. 메인 코어(`BspToken`)이며,
    // 앞서 준 조각은 부르는 쪽이 더 쓰지 않는다는 약속으로 겹쳐 쓰이지 않는다.
    let mem = unsafe { core::slice::from_raw_parts_mut(slot.at.load(Relaxed) as *mut u8, bytes) };
    mem.fill(0);
    Some(mem)
}

/// [`alloc_pages`]·[`alloc_u32`] 로 받은 메모리를 펌웨어에 돌려준다 (잠깐만 쓰는 큰 자리 — 부팅 타이틀).
/// 받은 조각을 통째로(처음부터) 넘겨야 한다. 값으로 받아 없애므로 돌려준 뒤에는 쓸 길이 없다. 쪽 경계에서 시작하지 않으면 아무것도 안 하고 `false`.
pub fn free_pages(t: &BspToken, mem: &'static mut [u8]) -> bool {
    let (addr, pages) = (mem.as_mut_ptr() as usize, mem.len().div_ceil(4096));
    if addr == 0 || addr % 4096 != 0 || pages == 0 {
        return false;
    }
    // SAFETY: FreePages(3) 함수 모양은 규격대로. `mem` 은 AllocatePages 가 준 영역의 처음부터이고(위 약속), 유일한 빌림을 값으로 받아 여기서 끝낸다.
    let f: extern "efiapi" fn(u64, usize) -> Status = unsafe { core::mem::transmute(bs_fn(t, 3)) };
    f(addr as u64, pages) == SUCCESS
}

/// [`free_pages`] 의 32비트 판.
pub fn free_u32(t: &BspToken, mem: &'static mut [u32]) -> bool {
    let n = mem.len() * 4;
    // SAFETY: 같은 메모리를 바이트로 다시 본다 — 유일한 빌림을 값으로 받았으므로 겹치는 빌림이 없다.
    free_pages(t, unsafe { core::slice::from_raw_parts_mut(mem.as_mut_ptr().cast::<u8>(), n) })
}

/// [`alloc_pages`] 의 32비트 판 (화면 뒷버퍼 — 화소 `n` 개).
pub fn alloc_u32(t: &BspToken, n: usize, below_4g: bool) -> Option<&'static mut [u32]> {
    let b = alloc_pages(t, n * 4, below_4g)?;
    // SAFETY: AllocatePages 는 4 KiB 정렬(u32 정렬 충족), 길이 n×4 바이트, 0 으로 채워짐(u32 로 유효).
    Some(unsafe { core::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<u32>(), n) })
}

// ---------------------------------------------------------------- 메모리 형식 (WC) — 9.0.23 `pat_setup`·`set_mem_type`
fn rdmsr(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: ring 0 MSR 읽기 (PAT 0x277 만 씀).
    unsafe { core::arch::asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags)) };
    (u64::from(hi) << 32) | u64::from(lo)
}
fn wrmsr(msr: u32, v: u64) {
    // SAFETY: ring 0 MSR 쓰기 (PAT 0x277 만 씀).
    unsafe { core::arch::asm!("wrmsr", in("ecx") msr, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nostack, preserves_flags)) };
}

/// PAT 항목 1 = WC (9.0.23 `pat_setup`). 이 코어만 (일꾼 코어는 화면 메모리를 안 만짐).
pub fn pat_setup_wc(_t: &BspToken) {
    let pat = (rdmsr(0x277) & !(0xFF << 8)) | (0x01 << 8);
    // SAFETY: 캐시를 비운 뒤 PAT 바꾸기 (규격 권장 순서).
    unsafe { core::arch::asm!("wbinvd", options(nostack, preserves_flags)) };
    wrmsr(0x277, pat);
}

/// UEFI 공식 길로 화면 메모리를 WC 로 지정한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WcOfficial {
    /// `EFI_PCI_ROOT_BRIDGE_IO_PROTOCOL` 이 없다
    NoProtocol,
    /// 어느 루트 브리지도 WRITE_COMBINE 을 지원한다고 하지 않음(`GetAttributes`)
    Unsupported,
    /// 지원하지만 `SetAttributes` 가 실패(마지막 상태)
    Failed(Status),
    /// 성공 — 펌웨어가 MTRR·페이지 표를 맞췄다
    Set,
}

const PCI_ROOT_BRIDGE_IO_GUID: Guid = Guid(0x2F70_7EBB, 0x4A1A, 0x11D4, [0x9A, 0x38, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]);
/// `EFI_PCI_ATTRIBUTE_MEMORY_WRITE_COMBINE` (UEFI 2.10 §14.2.17)
const PCI_ATTR_MEMORY_WRITE_COMBINE: u64 = 0x80;

/// 화면 메모리 `[base, base+size)` 를 **UEFI 공식 길**(`PciRootBridgeIo.GetAttributes`/`SetAttributes(WRITE_COMBINE, base, len)`)로 WC 로 지정해 본다.
/// 캐시 속성 변경(MTRR 전 코어 동기·페이지 표 갱신)을 펌웨어(CPU 아키텍처 프로토콜)가 하므로 직접 MSR 를 쓰는 것보다 안전하다
/// (심층 문서 TOP 1). 지원 안 하거나 실패하면 아무것도 바뀌지 않고 이유만 돌려준다 — 호출한 쪽은 기존 길([`pat_setup_wc`]·[`set_mem_type`])을 그대로 쓴다.
/// 범위는 4 KiB 로 맞춘다. 실기 효과(Blt 시간)는 QEMU 로 못 본다.
pub fn fb_wc_official(t: &BspToken, base: u64, size: u64) -> WcOfficial {
    if base == 0 || size == 0 {
        return WcOfficial::Unsupported;
    }
    // SAFETY: LocateHandleBuffer(ByProtocol=2)·FreePool 함수 모양은 규격대로. 얻은 손잡이로 규격 구조체의 함수 칸(GetAttributes 120, SetAttributes 128 바이트 뒤)을 부른다.
    unsafe {
        let lhb: extern "efiapi" fn(u32, *const Guid, *const c_void, *mut usize, *mut *mut *mut c_void) -> Status = core::mem::transmute(bs_fn(t, 36));
        let free: extern "efiapi" fn(*mut c_void) -> Status = core::mem::transmute(bs_fn(t, 6));
        let (mut n, mut p): (usize, *mut *mut c_void) = (0, core::ptr::null_mut());
        if lhb(2, &PCI_ROOT_BRIDGE_IO_GUID, core::ptr::null(), &mut n, &mut p) != SUCCESS || p.is_null() || n == 0 {
            return WcOfficial::NoProtocol;
        }
        let mut result = WcOfficial::Unsupported;
        for i in 0..n {
            let proto = handle_protocol(t, *p.add(i), &PCI_ROOT_BRIDGE_IO_GUID);
            if proto.is_null() {
                continue;
            }
            type Get = extern "efiapi" fn(*mut c_void, *mut u64, *mut u64) -> Status;
            type Set = extern "efiapi" fn(*mut c_void, u64, *mut u64, *mut u64) -> Status;
            let get: Get = core::mem::transmute(*(proto.cast::<*const c_void>().add(15)));
            let set: Set = core::mem::transmute(*(proto.cast::<*const c_void>().add(16)));
            let (mut sup, mut cur) = (0u64, 0u64);
            if get(proto, &mut sup, &mut cur) != SUCCESS || sup & PCI_ATTR_MEMORY_WRITE_COMBINE == 0 {
                continue;
            }
            let mut b = base & !0xFFF;
            let mut len = (base + size).div_ceil(0x1000) * 0x1000 - b;
            let s = set(proto, PCI_ATTR_MEMORY_WRITE_COMBINE, &mut b, &mut len);
            if s == SUCCESS {
                result = WcOfficial::Set;
                break;
            }
            result = WcOfficial::Failed(s);
        }
        free(p.cast());
        result
    }
}

/// 지금 코어의 CPU 온도(섭씨) — **읽기 전용, 소비처 없음**. Intel `IA32_THERM_STATUS`(0x19C) 디지털 눈금 + TjMax(0x1A2).
/// [`crate::cpuinfo::intel_thermal_msr_allowed`] 문(GenuineIntel·가상 머신 아님·디지털 열 센서·family 6 Nehalem 이후)을 통과한 CPU 에서만 MSR 를 읽는다
/// (예외 처리기가 없어 `#GP` 면 멈추므로). AMD 는 SMN 이 필요해 여기서는 `None`. 센서 값이 유효하지 않아도 `None`.
pub fn read_core_temp_c() -> Option<i32> {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // SAFETY: CPUID 는 부작용이 없다.
    #[allow(unused_unsafe)]
    let (intel, hyp, c6, fm) = unsafe {
        let v0 = __cpuid(0);
        let v1 = __cpuid(1);
        let intel = (v0.ebx, v0.edx, v0.ecx) == (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
        let c6 = if v0.eax >= 6 { __cpuid_count(6, 0).eax } else { 0 };
        (intel, v1.ecx & (1 << 31) != 0, c6, crate::cpuinfo::family_model(v1.eax))
    };
    if !crate::cpuinfo::intel_thermal_msr_allowed(intel, hyp, c6, fm.0, fm.1) {
        return None;
    }
    // 0x19C 는 아키텍처 MSR(CPUID.6:EAX[0] 문 통과). 0x1A2 는 문서화된 모델에서만 읽고 나머지는 TjMax 100 ℃ 가정.
    crate::cpuinfo::intel_core_temp_c(rdmsr(0x19C), crate::cpuinfo::tj_max_for(fm.1, || rdmsr(0x1A2)))
}

/// 지금 정한 클럭 상한 (배수, ×100 MHz). 0 = 막지 않음 (온도를 못 읽는 CPU·AMD·가상 머신은 늘 0).
static CAP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// 그 CPU 의 가장 높은 배수
static CAP_TOP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// 상한의 바닥: 소리(음원 합성)가 밀리지 않게 2.0 GHz 아래로는 내리지 않는다
const CAP_FLOOR: u32 = crate::board_hook::CAP_FLOOR;

/// 펌웨어가 기본 속도보다 낮게 묶어 둔 배수 (0 = 아직 안 봄, [`NO_BOOST`] = 풀 것 없음, 그 밖 = 푸는 중이고 이것이 바닥).
/// 2026-12-23 IdeaPad(i7 2.7 GHz, 터보 있음)가 늘 2.4 GHz 로 돌았음 — 운영체제가 `IA32_PERF_CTL` 로 올려 주기를 기다리는 상태
static STOCK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const NO_BOOST: u32 = u32::MAX;

/// 시험판 로그: (펌웨어가 준 배수, 최고 배수, `IA32_PERF_CTL`, 터보 막힘). 푸는 CPU 가 아니면 `None`
pub fn boost_info() -> Option<(u32, u32, u64, bool)> {
    let s = STOCK.load(Ordering::Relaxed);
    if s == 0 || s == NO_BOOST {
        return None;
    }
    Some((s, CAP_TOP.load(Ordering::Relaxed), rdmsr(0x199), rdmsr(0x1A0) >> 38 & 1 != 0))
}

/// 열 막기 (2026-12-17 LG 그램: 쉬고 있어도 4.5 GHz 로 94℃, 팬 안 돎. 터보 끄기 비트는 안 먹혔음). 메인 코어에서 1 초쯤마다 부른다.
/// 온도에 따라 클럭 상한을 내리고 올린다: 65℃ 이상 -4, 55℃ 이상 -2, 48℃ 아래 +1. 온도를 읽을 수 있는 Intel 실기에서만.
/// 상한은 코어마다 따로라서 각 코어가 쉴 때 [`cap_apply`] 로 자기 것을 맞춘다. 돌려주는 값 = 지금 상한 (0 = 없음).
pub fn heat_guard() -> u32 {
    let mut cap = CAP.load(Ordering::Relaxed);
    let Some(temp) = read_core_temp_c() else { return cap };
    let mut top = CAP_TOP.load(Ordering::Relaxed);
    if top == 0 {
        // 옛 Atom(27h·35h·36h)은 이 레지스터(1ADh)가 문서에 없다 — 없는 것을 읽으면 그 자리에서 멈춘다
        #[allow(unused_unsafe)]
        // SAFETY: CPUID 는 부작용이 없다.
        let sig = unsafe { core::arch::x86_64::__cpuid(1).eax };
        if matches!(crate::cpuinfo::family_model(sig).1, 0x27 | 0x35 | 0x36) {
            return cap;
        }
        // 터보 최고 배수 (1 코어). 말이 안 되는 값이면 막지 않는다
        top = (rdmsr(0x1AD) & 0xFF) as u32;
        if !(CAP_FLOOR..=80).contains(&top) {
            return cap;
        }
        CAP_TOP.store(top, Ordering::Relaxed);
    }
    let mut stock = STOCK.load(Ordering::Relaxed);
    if stock == 0 {
        stock = NO_BOOST;
        // SpeedStep 이 있고 HWP 는 안 켜진 CPU 만 (켜졌으면 CPU 가 알아서 올림)
        if core::arch::x86_64::__cpuid(1).ecx & (1 << 7) != 0 && !hwp_on() {
            let ratio = |m: u32| (rdmsr(m) >> 8 & 0xFF) as u32;
            let (status, ctl, base) = (ratio(0x198), ratio(0x199), ratio(0xCE));
            if crate::board_hook::boost_wanted(status, ctl, base, top) {
                stock = ctl;
            }
        }
        STOCK.store(stock, Ordering::Relaxed);
    }
    if stock != NO_BOOST {
        cap = crate::board_hook::boost_next(temp, if cap == 0 { stock } else { cap }, stock, top);
        CAP.store(cap, Ordering::Relaxed);
        cap_apply();
        return cap;
    }
    let now = if cap == 0 { top } else { cap };
    // 기종 블록(BOARD)이 값을 주면 확인해서 쓰고, 아니면 내장 계산 (`board_hook::next_cap`). 1 초마다 메인 코어에서만 — `cap_apply` 는 블록을 부르지 않는다
    let next = crate::board_hook::next_cap(temp, now, top);
    if next != now || cap != 0 {
        cap = next;
        CAP.store(cap, Ordering::Relaxed);
    }
    cap_apply();
    cap
}

/// 지금 코어에 클럭 상한을 맞춘다 (바뀐 때만 MSR 을 씀). 상한이 정해진 적 없으면 아무것도 안 함.
/// HWP 가 있으면 (꺼져 있으면 켜고) `IA32_HWP_REQUEST` 의 최고 성능을, 없으면 `IA32_PERF_CTL` 의 배수를 정한다.
pub fn cap_apply() {
    static DONE: [core::sync::atomic::AtomicU8; 256] = [const { core::sync::atomic::AtomicU8::new(0) }; 256];
    let cap = CAP.load(Ordering::Relaxed);
    let top = CAP_TOP.load(Ordering::Relaxed);
    if cap == 0 || top == 0 {
        return;
    }
    let slot = &DONE[(crate::cpu::apic_id() & 0xFF) as usize];
    if u32::from(slot.load(Ordering::Relaxed)) == cap {
        return;
    }
    slot.store(cap as u8, Ordering::Relaxed);
    let stock = STOCK.load(Ordering::Relaxed);
    if stock != 0 && stock != NO_BOOST {
        wrmsr(0x199, u64::from(cap) << 8); // 묶인 것을 푸는 CPU: HWP 를 켜지 않고 배수만
    } else if core::arch::x86_64::__cpuid(6).eax & (1 << 7) != 0 {
        // 펌웨어가 HWP 를 안 켜 두면 `IA32_PERF_CTL` 은 무시된다 (LG 그램 실측 2026-12-17: 2.0 GHz 를 써도 4.5 GHz). 리눅스처럼 직접 켠다 — 다시 부팅할 때까지 유지
        if rdmsr(0x770) & 1 == 0 {
            wrmsr(0x770, 1);
        }
        // 성능 단계는 코어 종류마다 눈금이 달라서 그 코어의 최고값(0x771)에 견줘 정한다
        let high = rdmsr(0x771) & 0xFF;
        let max = (high * u64::from(cap) / u64::from(top)).clamp(1, 255);
        let req = rdmsr(0x774);
        let min = (req & 0xFF).min(max);
        // 원하는 값(23:16) 0 = CPU 가 알아서, 42 = 패키지 값 따르기 끔
        wrmsr(0x774, (req & !0x0000_0400_00FF_FFFF) | min | (max << 8));
    } else if core::arch::x86_64::__cpuid(1).ecx & (1 << 7) != 0 {
        wrmsr(0x199, u64::from(cap) << 8);
    }
}

/// HWP(하드웨어가 클럭 고르기)가 켜져 있는가
pub fn hwp_on() -> bool {
    core::arch::x86_64::__cpuid(6).eax & (1 << 7) != 0 && rdmsr(0x770) & 1 != 0
}

fn outl(port: u16, v: u32) {
    // SAFETY: x86 포트 출력 — PCI 설정 주소 포트 0xCF8 에만(아래 SMN 읽기).
    unsafe { core::arch::asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack, preserves_flags)) };
}

/// AMD Zen 의 CPU 온도 Tctl(밀리도, m°C) — **읽기 전용, 소비처 없음**. SMN(루트 컴플렉스 00:00.0 의 PCI 설정 0x60 Index / 0x64 Data)으로 레지스터 0x59800 을 읽는다
/// (근거: Linux `amd_node.c`·`k10temp.c`, 자료 `smn\smn-access.md`). [`crate::cpuinfo::amd_smn_thermal_allowed`] 문(AuthenticAMD · 가상 머신 아님 ·
/// 17h/60h Renoir · 19h/50h~5Fh Cezanne · 19h/70h~7Fh Phoenix 만)을 통과하고, 00:00.0 의 장치 ID 가 그 모델 표(1630/14E8)와 일치할 때만 접근한다. 읽은 뒤 인덱스(0x60)와 0xCF8 을 원래 값으로 되돌린다.
/// **근거 수준**: Phoenix 만 PPR 이 SMN·TJ_SEL 을 명시. Renoir·Cezanne 는 PPR 이 GPU 레지스터 별칭으로만 적어 Linux/FreeBSD(2차 자료) 근거 — 실기(#1 Renoir) 확인 필요. 설정 공간은 레거시 0xCF8/0xCFC 길(메인 코어, 읽기만 — 다른 코어·장치가 같은 Index/Data 쌍을 동시에 쓰지 않는다는 보장은 없어 부팅 초기에 한 번 쓸 것).
/// Family 15h(0xB8/0xBC)는 지원하지 않는다.
///
/// **2단계 게이트**: 확인된 모델(`Evidence::Confirmed`)은 00:00.0 장치 ID 일치까지 검사. 그 밖의 Zen 17h/19h/1Ah(`Evidence::Analogous`, 대입)는 루트 ID 표가 없어
/// 장치 ID 검사 없이 벤더(1022)만 보고 읽되, 값이 0/0xFFFFFFFF 이거나 −40~150 ℃ 밖이면 `None`. 근거는 Linux `k10temp.c` 의 `ZEN_REPORTED_TEMP_CTRL_BASE`
/// ("Common for Zen CPU families (Family 17h, 19h and 1Ah)") 뿐이다 — 호출자·로그는 `evidence` 로 구분한다. Tctl 만(CCD 온도는 안 읽음).
pub fn read_amd_tctl_mc() -> Option<crate::cpuinfo::AmdTemp> {
    use core::arch::x86_64::__cpuid;
    // SAFETY: CPUID 는 부작용이 없다.
    #[allow(unused_unsafe)]
    let (amd, hyp, fm) = unsafe {
        let v0 = __cpuid(0);
        let v1 = __cpuid(1);
        ((v0.ebx, v0.edx, v0.ecx) == (0x6874_7541, 0x6974_6e65, 0x444d_4163), v1.ecx & (1 << 31) != 0, crate::cpuinfo::family_model(v1.eax))
    };
    if !crate::cpuinfo::amd_smn_thermal_allowed(amd, hyp, fm.0, fm.1) {
        return None;
    }
    let (evidence, want) = crate::cpuinfo::amd_smn_plan(fm.0, fm.1)?;
    let cfg = |reg: u32| 0x8000_0000u32 | (reg & 0xFC); // 버스 0 · 장치 0 · 기능 0
    let saved_cf8 = inl(0xCF8);
    outl(0xCF8, cfg(0));
    let id = inl(0xCFC);
    let r = if id & 0xFFFF == 0x1022 && want.is_none_or(|w| (id >> 16) as u16 == w) {
        outl(0xCF8, cfg(0x60));
        let old_index = inl(0xCFC); // 다른 드라이버·펌웨어가 쓰던 인덱스를 되돌려 놓기 위해
        outl(0xCFC, 0x0005_9800);
        outl(0xCF8, cfg(0x64));
        let v = inl(0xCFC);
        outl(0xCF8, cfg(0x60));
        outl(0xCFC, old_index);
        crate::cpuinfo::amd_tctl_checked(v).map(|tctl_mc| crate::cpuinfo::AmdTemp { tctl_mc, evidence })
    } else {
        None // 벤더가 AMD 가 아니거나(대입 경로), 확인된 모델인데 루트 컴플렉스 장치 ID 가 표와 다르면 읽지 않는다
    };
    outl(0xCF8, saved_cf8);
    r
}

/// 펌웨어 페이지 표 항목을 고쳐 메모리 형식 지정 (9.0.23 `set_mem_type`): `attr` 0x08 = WC(PAT 항목 1, [`pat_setup_wc`] 뒤), 0x18 = UC.
/// 1 GiB 페이지는 2 MiB 로 나누고, 2 MiB 페이지는 통째로(9.0.23 과 같음). 고친 페이지 수.
pub fn set_mem_type(t: &BspToken, base: u64, size: u64, attr: u64) -> u32 {
    const ADDR: u64 = 0x000F_FFFF_FFFF_F000;
    let tbl = |e: u64| (e & ADDR) as usize as *mut u64;
    let (cr0, cr3, cr4): (u64, u64, u64);
    // SAFETY: ring 0 제어 레지스터 읽기.
    unsafe {
        core::arch::asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        core::arch::asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
        core::arch::asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    }
    let la57 = (cr4 >> 12) & 1 != 0;
    // SAFETY: WP 끄기 (펌웨어 페이지 표가 읽기 전용일 수 있음) — 끝에서 되돌림.
    unsafe { core::arch::asm!("mov cr0, {}", in(reg) cr0 & !(1 << 16), options(nostack, preserves_flags)) };
    let mut count = 0u32;
    let top = tbl(cr3);
    let mut a = base & !0xFFF;
    // SAFETY: 지금 쓰는 페이지 표를 따라가며 항목의 형식 비트(PWT·PCD·PAT)만 바꿈. 표 주소는 항목이 가리키는 그대로(같은 주소 매핑).
    unsafe {
        while a < base + size {
            let mut pml4 = top;
            if la57 {
                let e5 = top.add(((a >> 48) & 511) as usize);
                if *e5 & 1 == 0 {
                    a = (a | ((1 << 48) - 1)) + 1;
                    continue;
                }
                pml4 = tbl(*e5);
            }
            let e4 = pml4.add(((a >> 39) & 511) as usize);
            if *e4 & 1 == 0 {
                a = (a | ((1 << 39) - 1)) + 1;
                continue;
            }
            let e3 = tbl(*e4).add(((a >> 30) & 511) as usize);
            if *e3 & 1 == 0 {
                a = (a | ((1 << 30) - 1)) + 1;
                continue;
            }
            if *e3 & 0x80 != 0 {
                // 1 GiB 페이지 → 2 MiB 페이지 512 개
                let Some(pd) = alloc_pages(t, 4096, true) else { break };
                let pd = pd.as_mut_ptr() as *mut u64;
                let old = *e3;
                let gb = old & 0x000F_FFFF_C000_0000;
                let keep = old & (0x1FF | (1 << 12) | (1 << 63));
                for i in 0..512u64 {
                    *pd.add(i as usize) = (gb + (i << 21)) | keep;
                }
                *e3 = (pd as u64) | (old & 0x7);
            }
            let e2 = tbl(*e3).add(((a >> 21) & 511) as usize);
            if *e2 & 1 == 0 {
                a = (a | 0x1F_FFFF) + 1;
                continue;
            }
            if *e2 & 0x80 != 0 {
                *e2 = (*e2 & !(0x18 | (1 << 12))) | attr; // 2 MiB 페이지 (PAT 비트 12)
                a = (a | 0x1F_FFFF) + 1;
            } else {
                let e1 = tbl(*e2).add(((a >> 12) & 511) as usize);
                if *e1 & 1 != 0 {
                    *e1 = (*e1 & !(0x18 | 0x80)) | attr; // 4 KiB 페이지 (PAT 비트 7)
                }
                a += 0x1000;
            }
            count += 1;
        }
        core::arch::asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
        core::arch::asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags)); // TLB 비우기
        core::arch::asm!("wbinvd", options(nostack, preserves_flags));
    }
    count
}

/// `LocateProtocol` — 없으면 null.
pub(crate) fn locate_protocol(t: &BspToken, g: &Guid) -> *mut c_void {
    // SAFETY: LocateProtocol 함수 모양은 규격대로.
    let f: extern "efiapi" fn(*const Guid, *const c_void, *mut *mut c_void) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_LOCATE_PROTOCOL)) };
    let mut p: *mut c_void = core::ptr::null_mut();
    if f(g, core::ptr::null(), &mut p) == SUCCESS { p } else { core::ptr::null_mut() }
}

/// `HandleProtocol` — 없으면 null.
pub(crate) fn handle_protocol(t: &BspToken, h: *mut c_void, g: &Guid) -> *mut c_void {
    // SAFETY: HandleProtocol 함수 모양은 규격대로.
    let f: extern "efiapi" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, 16)) };
    let mut p: *mut c_void = core::ptr::null_mut();
    if f(h, g, &mut p) == SUCCESS { p } else { core::ptr::null_mut() }
}

/// TSC 초당 틱 (9.0.23 과 같은 방법: Stall 100 ms 동안의 TSC × 10).
pub fn tsc_hz(t: &BspToken) -> u64 {
    let t0 = crate::time::tsc();
    stall(t, 100_000);
    (crate::time::tsc() - t0) * 10
}

fn st(_t: &BspToken) -> &'static SystemTable {
    // SAFETY: init 이후에만 BspToken 이 존재하고, 시스템 표는 부팅 서비스 동안 유효하다.
    unsafe { &*SYSTEM_TABLE.load(Ordering::Acquire) }
}

fn bs_fn(t: &BspToken, idx: usize) -> *const c_void {
    // SAFETY: 부팅 서비스 표의 규격 위치.
    unsafe { (*st(t).boot_services).f[idx] }
}

#[repr(C)]
struct EfiTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    pad1: u8,
    nanosecond: u32,
    time_zone: i16,
    daylight: u8,
    pad2: u8,
}

#[repr(C)]
struct RuntimeServices {
    hdr: TableHeader,
    /// 0 = GetTime, 1 = SetTime, …
    f: [*const c_void; 14],
}

/// PC 시계(펌웨어 런타임 `GetTime`)를 `[연, 월, 일, 시, 분, 초]` 로. 못 읽으면 `None`. 값은 PC 메인보드 시계(보통 현지 시각) 그대로.
pub fn get_time(t: &BspToken) -> Option<[i32; 6]> {
    let rs = st(t).runtime_services as *const RuntimeServices;
    if rs.is_null() {
        return None;
    }
    // SAFETY: 런타임 서비스 표는 펌웨어가 부팅 서비스 종료 전에 유지하고 GetTime 은 첫 칸(규격 위치). 함수 모양은 규격대로(EFI_TIME 16 바이트, capabilities 는 안 씀).
    let f: extern "efiapi" fn(*mut EfiTime, *mut c_void) -> Status = unsafe { core::mem::transmute((*rs).f[0]) };
    let mut e = EfiTime { year: 0, month: 0, day: 0, hour: 0, minute: 0, second: 0, pad1: 0, nanosecond: 0, time_zone: 0, daylight: 0, pad2: 0 };
    if f(&mut e, core::ptr::null_mut()) != SUCCESS || e.year < 1980 || e.month == 0 || e.day == 0 {
        return None;
    }
    Some([i32::from(e.year), i32::from(e.month), i32::from(e.day), i32::from(e.hour), i32::from(e.minute), i32::from(e.second)])
}

/// PC 를 차갑게 다시 시작한다 (펌웨어 런타임 `ResetSystem`, 9.0.23 `P.reboot`). 돌아오지 않는다 — 돌아오면 실패(런타임 서비스 없음)
pub fn reset_cold(t: &BspToken) {
    let rs = st(t).runtime_services as *const RuntimeServices;
    if rs.is_null() {
        return;
    }
    // SAFETY: 런타임 서비스 표의 10번 = ResetSystem (규격 위치). 함수 모양은 규격대로(종류 0 = ResetCold, 상태 0, 자료 없음).
    let f: extern "efiapi" fn(u32, usize, usize, *const c_void) = unsafe { core::mem::transmute((*rs).f[10]) };
    f(0, 0, 0, core::ptr::null());
}

fn inw(port: u16) -> u16 {
    let v: u16;
    // SAFETY: x86 포트 읽기 — FADT 가 알려 준 ACPI 레지스터에만(아래 `acpi_off`).
    unsafe { core::arch::asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack, preserves_flags)) };
    v
}

fn outw(port: u16, v: u16) {
    // SAFETY: x86 포트 쓰기 — FADT 가 알려 준 ACPI 레지스터에만(아래 `acpi_off`).
    unsafe { core::arch::asm!("out dx, ax", in("dx") port, in("ax") v, options(nomem, nostack, preserves_flags)) };
}

fn outb(port: u16, v: u8) {
    // SAFETY: x86 포트 쓰기 — FADT 가 알려 준 ACPI 레지스터·SMI_CMD 에만(아래 `acpi_off`).
    unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags)) };
}

/// 호스트 브리지(00:00.0)·소리 장치(00:1F.3)의 PCI 0x2C (하위 회사 | 하위 장치 << 16). 없으면 0 이나 0xFFFFFFFF. 기종 블록(BOARD)에 줄 사실을 모을 때와 직접 끄기 판정에 쓴다.
pub fn board_pci_subs() -> [u32; 2] {
    [0x8000_002Cu32, 0x8000_FB2C].map(|a| {
        outl(0xCF8, a);
        let v: u32;
        // SAFETY: PCI 설정 자료 포트 0xCFC 읽기.
        unsafe { core::arch::asm!("in eax, dx", in("dx") 0xCFCu16, out("eax") v, options(nomem, nostack, preserves_flags)) };
        v
    })
}

// ---------------------------------------------------------------- 기종 블록(BOARD)에 허락하는 포트 입출력
// 블록이 부르는 포트는 여기서 걸러진다: 설정 공간 포트(0xCF8~0xCFF)·인터럽트 컨트롤러(0x20·0x21·0xA0·0xA1)·시간(0x40~0x43)·CMOS(0x70·0x71)·
// 키보드 컨트롤러(0x60·0x64)는 막는다 (읽으면 0xFF/0, 쓰면 버림). 나머지(ACPI·SMI·EC 0x62/0x66/0x68/0x6C 등)는 블록 몫이다.
fn board_port_ok(port: u16) -> bool {
    !matches!(port, 0x20 | 0x21 | 0xA0 | 0xA1 | 0x40..=0x43 | 0x60 | 0x64 | 0x70 | 0x71 | 0xCF8..=0xCFF)
}

/// 기종 블록용 포트 읽기 (막힌 포트는 모두 1)
pub fn board_inb(port: u16) -> u8 {
    if !board_port_ok(port) {
        return 0xFF;
    }
    let v: u8;
    // SAFETY: x86 포트 읽기 — 기종 블록이 부른 것 (위 거름을 지난 포트만)
    unsafe { core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags)) };
    v
}
pub fn board_inw(port: u16) -> u16 {
    if !board_port_ok(port) {
        return 0xFFFF;
    }
    inw(port)
}
pub fn board_inl(port: u16) -> u32 {
    if !board_port_ok(port) {
        return 0xFFFF_FFFF;
    }
    inl(port)
}
pub fn board_outb(port: u16, v: u8) {
    if board_port_ok(port) {
        outb(port, v)
    }
}
pub fn board_outw(port: u16, v: u16) {
    if board_port_ok(port) {
        outw(port, v)
    }
}
pub fn board_outl(port: u16, v: u32) {
    if board_port_ok(port) {
        outl(port, v)
    }
}

/// 직접 끄는 PC 인가 (내장 표): 호스트 브리지(00:00.0) 또는 소리 장치(00:1F.3)의 하위 회사 번호가 LG 1854 또는 Lenovo 17AA.
/// 펌웨어의 "끄기"가 다시 켜기가 되는 PC 를 가리는 데만 쓴다 (마스터님 LG 그램 16Z90S 실측 2026-12-17, 회사 Lenovo 2번 노트북 2026-12-18 — 둘 다 인텔 무선랜을 켠 PC. 다른 PC 는 펌웨어 끄기 그대로).
/// 기종 블록(BOARD)이 "직접 끄기"를 더해 줄 수 있다 (`board_hook::direct_off_wanted`) — 이 내장 표는 블록이 실기에서 증명될 때까지 같은 판의 대비책으로 남는다.
fn direct_off_machine() -> bool {
    board_pci_subs().iter().any(|&v| matches!(v & 0xFFFF, 0x1854 | 0x17AA))
}

/// 직접 끄기에 쓸 ACPI 값 (순수 값 — `board_hook` 에 있다)
pub type AcpiOff = crate::board_hook::OffInfo;

/// FADT 와 DSDT `_S5_` 에서 직접 끄기 값을 모은다. 직접 끄는 PC(내장 표 또는 블록 계획)가 아니거나 값이 없으면 `None`.
pub fn acpi_off_info(t: &BspToken) -> Option<AcpiOff> {
    if !crate::board_hook::direct_off_wanted(direct_off_machine()) {
        return None;
    }
    let (f, flen) = find_acpi_table(t, b"FACP", 116)?;
    // SAFETY: find_acpi_table 이 길이(116 이상)를 확인. DSDT 는 FADT 가 가리키는 펌웨어 메모리, 서명·길이를 확인하고 읽기만.
    unsafe {
        let rd8 = |o: usize| *f.add(o);
        let rd32 = |p: *const u8| u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)]);
        let port = |o: usize| u16::try_from(rd32(f.add(o))).unwrap_or(0);
        let x = if flen >= 148 { u64::from(rd32(f.add(140))) | (u64::from(rd32(f.add(144))) << 32) } else { 0 };
        let dsdt = if x != 0 { x } else { u64::from(rd32(f.add(40))) } as usize as *const u8;
        if dsdt.is_null() || core::slice::from_raw_parts(dsdt, 4) != b"DSDT" {
            return None;
        }
        let len = rd32(dsdt.add(4)) as usize;
        if !(36..0x40_0000).contains(&len) {
            return None;
        }
        let slp = crate::acpi_s5::parse_s5(core::slice::from_raw_parts(dsdt.add(36), len - 36))?;
        let info = AcpiOff {
            smi: port(48),
            enable: rd8(52),
            evt: [port(56), port(60)],
            evt_len: rd8(88),
            cnt: [port(64), port(68)],
            gpe: [port(80), port(84)],
            gpe_len: [rd8(92), rd8(93)],
            slp,
        };
        (info.cnt[0] != 0).then_some(info)
    }
}

/// `board_hook::off_sequence` 가 쓰는 실제 포트·펌웨어 기다림
struct RealPorts<'a>(&'a BspToken);

impl crate::board_hook::PortIo for RealPorts<'_> {
    fn inw(&mut self, port: u16) -> u16 {
        inw(port)
    }
    fn outw(&mut self, port: u16, v: u16) {
        outw(port, v)
    }
    fn outb(&mut self, port: u16, v: u8) {
        outb(port, v)
    }
    fn stall_us(&mut self, us: u32) {
        stall(self.0, us as usize)
    }
}

/// 펌웨어에 부탁하지 않고 직접 끈다 (내장 순서 `board_hook::off_sequence`): ACPI 켜기 → 깨우기 신호(PM1·GPE) 끄고 지우기 → SLP_TYP|SLP_EN. 꺼지면 돌아오지 않는다.
fn acpi_off(t: &BspToken, a: &AcpiOff) {
    crate::board_hook::off_sequence(&mut RealPorts(t), a, crate::board_hook::BUILTIN_WAIT_US);
}

/// PC 전원을 끈다 (펌웨어 런타임 `ResetSystem` 종류 2 = ResetShutdown, 9.0.23 `P.poweroff`). 돌아오지 않는다 — 돌아오면 실패
pub fn power_off(t: &BspToken) {
    // LG·Lenovo 노트북은 펌웨어 끄기가 다시 켜기가 됨 — 깨우기 신호를 지우고 직접 끄고, 안 꺼지면 아래 펌웨어 길로
    if let Some(a) = acpi_off_info(t) {
        // 기종 블록(BOARD)에 먼저 묻는다: 블록이 순서를 했으면(안 꺼졌다면 안 꺼진 것) 내장 순서는 되풀이하지 않고 펌웨어 끄기로, 블록이 없거나 못 하면 내장 순서
        if !crate::board_hook::run_block_off(&a) {
            acpi_off(t, &a);
        }
    }
    let rs = st(t).runtime_services as *const RuntimeServices;
    if rs.is_null() {
        return;
    }
    // SAFETY: `reset_cold` 와 같음 (런타임 서비스 표의 10번 = ResetSystem, 종류 2 = 끄기).
    let f: extern "efiapi" fn(u32, usize, usize, *const c_void) = unsafe { core::mem::transmute((*rs).f[10]) };
    f(2, 0, 0, core::ptr::null());
}

/// PC 시계(펌웨어 런타임 `SetTime`)를 `[연, 월, 일, 시, 분, 초]` 로 바꾼다 (9.0.23 `P.set_time` — 인터넷 시간 맞춤이 부름). 바꿨으면 `true`.
/// 시간대·일광 절약 칸은 `GetTime` 으로 읽은 값을 그대로 둔다(못 읽으면 "지정 안 함" 2047).
pub fn set_time(t: &BspToken, tm: [i32; 6]) -> bool {
    let rs = st(t).runtime_services as *const RuntimeServices;
    if rs.is_null() || !(1980..=9999).contains(&tm[0]) || !(1..=12).contains(&tm[1]) || !(1..=31).contains(&tm[2]) || !(0..24).contains(&tm[3]) || !(0..60).contains(&tm[4]) || !(0..60).contains(&tm[5]) {
        return false;
    }
    // SAFETY: 런타임 서비스 표의 0번 = GetTime, 1번 = SetTime (규격 위치). 함수 모양은 규격대로(EFI_TIME 16 바이트).
    let get: extern "efiapi" fn(*mut EfiTime, *mut c_void) -> Status = unsafe { core::mem::transmute((*rs).f[0]) };
    // SAFETY: 위와 같다.
    let set: extern "efiapi" fn(*mut EfiTime) -> Status = unsafe { core::mem::transmute((*rs).f[1]) };
    let mut e = EfiTime { year: 0, month: 0, day: 0, hour: 0, minute: 0, second: 0, pad1: 0, nanosecond: 0, time_zone: 2047, daylight: 0, pad2: 0 };
    if get(&mut e, core::ptr::null_mut()) != SUCCESS {
        e.time_zone = 2047;
        e.daylight = 0;
    }
    (e.year, e.month, e.day, e.hour, e.minute, e.second, e.nanosecond) = (tm[0] as u16, tm[1] as u8, tm[2] as u8, tm[3] as u8, tm[4] as u8, tm[5] as u8, 0);
    set(&mut e) == SUCCESS
}

/// 마이크로초 대기 (펌웨어).
pub fn stall(t: &BspToken, us: usize) {
    // SAFETY: Stall 함수 모양은 규격대로.
    let f: extern "efiapi" fn(usize) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_STALL)) };
    f(us);
}

/// 키를 하나 누를 때까지 기다린다(펌웨어 ConIn). 결과 화면을 읽을 시간을 주는 데 쓴다.
/// 먼저 입력 버퍼를 비워서, 부팅 중에 눌린 키(부팅 메뉴 키 등) 때문에 바로 넘어가지 않게 한다.
pub fn wait_key(t: &BspToken) {
    let s = st(t);
    let ci = s.con_in;
    if ci.is_null() {
        return;
    }
    // SAFETY: WaitForEvent 함수 모양은 규격대로.
    let wfe: extern "efiapi" fn(usize, *const Event, *mut usize) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_WAIT_FOR_EVENT)) };
    // SAFETY: 펌웨어가 준 ConIn.
    unsafe { ((*ci).reset)(ci, 0) };
    let mut idx = 0usize;
    let mut key = InputKey { scan_code: 0, unicode_char: 0 };
    // SAFETY: 펌웨어가 준 ConIn 과 그 키 이벤트.
    unsafe {
        let ev = (*ci).wait_for_key;
        if wfe(1, &ev, &mut idx) == SUCCESS {
            let _ = ((*ci).read_key_stroke)(ci, &mut key);
        }
    }
}

/// 눌린 키 하나를 막지 않고 읽는다(펌웨어 ConIn): (스캔 코드, 글자). 없으면 `None`.
/// S1a 의 끝내기 키용 — 실제 MSX 키 입력은 S1b(PS/2·USB 직접).
pub fn read_key(t: &BspToken) -> Option<(u16, u16)> {
    let ci = st(t).con_in;
    if ci.is_null() {
        return None;
    }
    let mut key = InputKey { scan_code: 0, unicode_char: 0 };
    // SAFETY: 펌웨어가 준 ConIn.
    (unsafe { ((*ci).read_key_stroke)(ci, &mut key) } == SUCCESS).then_some((key.scan_code, key.unicode_char))
}

/// 콘솔 출력기 (`core::fmt::Write`). 할당 없음.
pub struct Console<'a> {
    t: &'a BspToken,
    buf: [u16; 160],
    n: usize,
}

impl<'a> Console<'a> {
    pub fn new(t: &'a BspToken) -> Self {
        Self { t, buf: [0; 160], n: 0 }
    }
    pub fn flush(&mut self) {
        self.buf[self.n] = 0;
        // 점검·오류 글은 시험판에서만 화면에 냄 — 제품판은 아무 글도 안 냄 (마스터님 2026-12-17)
        let _ = self.t;
        self.n = 0;
    }
}

impl core::fmt::Write for Console<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for c in s.chars() {
            if self.n >= self.buf.len() - 2 {
                self.flush();
            }
            if c == '\n' {
                self.buf[self.n] = u16::from(b'\r');
                self.n += 1;
            }
            self.buf[self.n] = if (c as u32) < 0x1_0000 { c as u16 } else { u16::from(b'?') };
            self.n += 1;
        }
        Ok(())
    }
}

impl Drop for Console<'_> {
    fn drop(&mut self) {
        if self.n > 0 {
            self.flush();
        }
    }
}

/// MP Services (다른 코어 깨우기).
pub struct Mp {
    p: *mut MpServices,
}

impl Mp {
    /// MP Services를 찾는다. 없으면 `None`(코어 1개로 동작 = 물러서기).
    pub fn locate(t: &BspToken) -> Option<Self> {
        // SAFETY: LocateProtocol 함수 모양은 규격대로.
        let f: extern "efiapi" fn(*const Guid, *const c_void, *mut *mut c_void) -> Status =
            unsafe { core::mem::transmute(bs_fn(t, BS_LOCATE_PROTOCOL)) };
        let mut p: *mut c_void = core::ptr::null_mut();
        if f(&MP_SERVICES_GUID, core::ptr::null(), &mut p) == SUCCESS && !p.is_null() {
            Some(Self { p: p as *mut MpServices })
        } else {
            None
        }
    }

    /// (전체, 켜진) 코어 수 — 메인 코어 포함.
    pub fn count(&self, _t: &BspToken) -> (usize, usize) {
        let (mut total, mut enabled) = (1usize, 1usize);
        // SAFETY: 펌웨어가 준 MP Services.
        unsafe { ((*self.p).get_number_of_processors)(self.p, &mut total, &mut enabled) };
        (total, enabled)
    }

    /// 지금 코어(메인)의 처리기 번호.
    pub fn who_am_i(&self, _t: &BspToken) -> Option<usize> {
        let mut n = 0usize;
        // SAFETY: 펌웨어가 준 MP Services.
        let s = unsafe { ((*self.p).who_am_i)(self.p, &mut n) };
        (s == SUCCESS).then_some(n)
    }

    /// 입출력 전담으로 떼어 둘 코어 ([`crate::cpuinfo::spare_core`]). 파일 서비스(io-boot)와 일꾼 배치(rt-sched)가 같은 답을 써야 한다.
    pub fn spare_cpu(&self, t: &BspToken) -> Option<usize> {
        let (total, _) = self.count(t);
        let bsp = self.who_am_i(t)?;
        let main = self.processor_info(t, bsp).map(|c| (c.package, c.core));
        let usable = (0..total).filter(|&n| n != bsp).filter_map(|n| match self.processor_info(t, n) {
            Some(c) => (c.enabled && c.healthy && !c.is_bsp).then_some((n, Some((c.package, c.core)))),
            None => Some((n, None)),
        });
        crate::cpuinfo::spare_core(main, usable)
    }

    /// 처리기 `n`의 정보. 못 읽으면 `None`.
    pub fn processor_info(&self, _t: &BspToken, n: usize) -> Option<CpuInfo> {
        // 펌웨어가 확장 칸(UEFI 2.7+)까지 쓸 수 있으므로 넉넉한 자리(256 B)를 주고 앞부분만 읽는다.
        #[repr(C, align(8))]
        struct Room([u8; 256]);
        let mut room = Room([0; 256]);
        let p = room.0.as_mut_ptr() as *mut ProcessorInformation;
        // SAFETY: 펌웨어가 준 MP Services, 자리는 구조체보다 충분히 크고 8바이트 정렬.
        let s = unsafe { ((*self.p).get_processor_info)(self.p, n, p) };
        if s != SUCCESS {
            return None;
        }
        // SAFETY: 위 호출이 성공하면 앞부분이 채워진다. 정렬은 Room 이 보장.
        let i = unsafe { p.read() };
        Some(CpuInfo {
            apic_id: i.processor_id,
            is_bsp: i.status_flag & PROCESSOR_AS_BSP_BIT != 0,
            enabled: i.status_flag & PROCESSOR_ENABLED_BIT != 0,
            healthy: i.status_flag & PROCESSOR_HEALTH_STATUS_BIT != 0,
            package: i.package,
            core: i.core,
            thread: i.thread,
        })
    }

    /// 처리기 `n` 하나에서 `procedure(arg)`를 돌리고 **끝날 때까지 기다린다**(최대 `timeout_us`).
    /// 시작 전 코어 조사(각 코어에서 CPUID 읽기)처럼 금방 끝나는 일에 쓴다.
    ///
    /// # Safety
    /// `procedure`는 펌웨어를 부르지 않아야 하고, `arg`는 호출이 끝날 때까지 유효해야 한다.
    pub unsafe fn run_this_blocking(&self, _t: &BspToken, procedure: ApProcedure, n: usize, arg: *mut c_void, timeout_us: usize) -> Status {
        // SAFETY: 호출자 약속. wait_event 가 null 이면 규격상 막는 호출.
        unsafe { ((*self.p).startup_this_ap)(self.p, procedure, n, core::ptr::null_mut(), timeout_us, arg, core::ptr::null_mut()) }
    }

    /// 처리기 `n` 하나에서 `procedure(arg)`를 **막지 않고** 시작한다(일꾼은 스스로 끝날 때까지 돈다).
    /// 코어마다 따로 띄워야 예약 코어(무선랜 등)를 뺄 수 있다(기획안 §2-1 ①, 9.0.23 C도 같은 방식).
    ///
    /// # Safety
    /// `procedure`는 펌웨어를 부르지 않아야 하고, `arg`는 일꾼이 끝날 때까지 유효해야 한다.
    pub unsafe fn start_this_nonblocking(&self, t: &BspToken, procedure: ApProcedure, n: usize, arg: *mut c_void) -> Status {
        // SAFETY: CreateEvent 함수 모양은 규격대로. 종류 0(알림 없음) 이벤트 — 코어마다 하나씩 필요.
        let ce: extern "efiapi" fn(u32, usize, *const c_void, *const c_void, *mut Event) -> Status =
            unsafe { core::mem::transmute(bs_fn(t, BS_CREATE_EVENT)) };
        let mut ev: Event = core::ptr::null_mut();
        let s = ce(0, 8, core::ptr::null(), core::ptr::null(), &mut ev);
        if s != SUCCESS {
            return s;
        }
        // SAFETY: 호출자 약속. finished 는 비차단 호출에서 쓰지 않으므로 null.
        unsafe { ((*self.p).startup_this_ap)(self.p, procedure, n, ev, 0, arg, core::ptr::null_mut()) }
    }
}

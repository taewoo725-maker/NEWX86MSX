// made in Kim.T.W. 수정일 : 2026-12-19
//! I2C 터치패드 (HID over I2C, AMD DesignWare I2C) — 9.0.23 `uefi/i2cdiag.c` 의 3.8.8~4.0.15 부분 (`i2c_tp_init`·`hid_probe`·`parse_rdesc`·`tp_read_one`·`i2c_tp_read`).
//!
//! 노트북 터치패드가 USB·PS/2·펌웨어 포인터 어디에도 안 잡힐 때의 마지막 길:
//! 1. ACPI 표(DSDT·SSDT 의 AML)를 바이트로 훑어 AMD I2C 컨트롤러(`AMDI001x`)의 이름·메모리 주소(Memory32Fixed), I2C 장치(I2cSerialBus: 주소·속도·컨트롤러 이름),
//!    터치패드의 INT 선(GpioInt 핀)과 AMD GPIO 컨트롤러(`AMDI003x`)의 주소를 찾는다.
//! 2. 그 컨트롤러(DesignWare I2C 마스터 레지스터를 직접)로 HID 설명자(레지스터 0x0001, 안 되면 0x0020)를 읽고, 보고서 설명자·전원 켜기·리셋을 한다.
//! 3. 보고서 설명자에서 상대 마우스(단추·X·Y·휠) 자리를 찾고, 새 보고가 있을 때(INT 선이 낮을 때, GPIO 를 못 찾으면 같은 보고가 연달아 오면 버림)만 읽어 이동량을 쌓는다.
//!
//! 2026-12-18: **인텔도 시도한다** — PS/2 마우스가 없을 때만 (2번 시험 PC Lenovo 처럼 터치패드가 I2C 에만 있는 노트북).
//! 인텔 LPSS I2C 는 같은 DesignWare 이고, 리눅스 `intel-lpss`·`i2c-designware` 순서대로 PCI(0:15.x·0:19.x)에서 찾아 D0·메모리 켜기·리셋 풀기(개인 레지스터 0x204 = 7)를 한 뒤,
//! 클럭이 120 MHz 로 정해져 있어 ACPI 가 400 kHz 이상이라 하면 빠른 속도로 읽는다(메인 코어 읽기 시간을 짧게). 인텔 INT 선(GPIO)은 아직 안 읽는다.
//! AMD 는 9.0.23 그대로. 진단 화면용 정보·`I2C_TP.TXT` 덤프는 옮기지 않았다 (어디까지 갔는지만 [`Probe`] 로 알려 줌 — 시험판 기록용).
//! 실제 AMD 노트북 없이는 확인할 수 없다 — 코드는 9.0.23 을 그대로 따랐다.
//!
//! 2026-12-18 (밤): **읽기를 IO 코어로** (CLAUDE.md 1번 — MSX 는 멈추지 않아야). 찾기·켜기([`init`])는 부팅 때 메인 코어가 그대로 하고,
//! [`install`] 로 넘김 칸에 넣는다. IO 코어 고리가 [`io_step`] 을 부르기 시작하면 메인은 다음 프레임에 장치를 맡기고,
//! 그 뒤로는 IO 코어가 기다리지 않는 읽기(FIFO 에 명령을 걸어 두고 걸음마다 조금씩)로 보고를 받아 [`crate::tpcore::Share`] 에 쌓는다.
//! 메인은 [`main_poll`] 로 그 칸을 원자 바꾸기로 가져가기만 한다 (I2C 를 만지지 않음). IO 코어가 없거나 끝나면 메인이 프레임마다 한 번 읽는다.
//! 읽기 쪽 기다림은 모두 TSC (펌웨어 Stall 은 찾기 때만).

use crate::BspToken;
pub use crate::tpcore::Stat;
use crate::tpblock::{self, Guard, Pick};
use crate::tpcore::{Filter, Hand, OWN_MAIN, Share, StatBox, TpMap, parse_rdesc};
use drvabi::touch::{FLAG_HAS_GPIO, FLAG_TOUCH_ID, FLAG_WAKE_DONE, GPIO_REGION, KIND_AMD, KIND_INTEL_ACPI, KIND_INTEL_PCI, TouchAttach, TouchDesc, TouchEngine, TouchHw, TouchMove, TouchSource};
use core::cell::UnsafeCell;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, Ordering};

const CTL_MAX: usize = 6;
const DEV_MAX: usize = 16;

#[derive(Clone, Copy)]
struct DwCtl {
    name: [u8; 5],
    base: u32,
    /// ACPI 이름 (`AMDI0010`·`INT3442` …, 7~8 자 + 0) — 터치패드 블록을 고르는 데 쓴다. 모르면 0
    hid: [u8; 9],
    /// 인텔 PCI 로 찾은 컨트롤러의 (장치 << 3 | 기능), 아니면 `u32::MAX`
    bdf: u32,
}

#[derive(Clone, Copy)]
struct I2cDev {
    addr: u16,
    /// ACPI 가 말한 속도 (Hz), 터치패드 ID(_HID·_CID) 장치 안에 있었나
    speed: u32,
    touch: bool,
    src: [u8; 5],
    gpin: i32,
    gpol: i32,
}

/// PCI 설정 읽기 (버스 0, 포트 0xCF8·0xCFC — 읽기만)
fn pci_rd(dev: u8, func: u8, off: u8) -> u32 {
    let a = 0x8000_0000u32 | u32::from(dev) << 11 | u32::from(func) << 8 | u32::from(off & 0xFC);
    let v: u32;
    // SAFETY: PCI 설정 주소·자료 포트(0xCF8·0xCFC) — 주소 쓰고 자료 읽기만.
    unsafe {
        core::arch::asm!("out dx, eax", in("dx") 0xCF8u16, in("eax") a, options(nomem, nostack, preserves_flags));
        core::arch::asm!("in eax, dx", in("dx") 0xCFCu16, out("eax") v, options(nomem, nostack, preserves_flags));
    }
    v
}

/// PCI 설정 쓰기 (버스 0) — 인텔 LPSS 깨우기에만
fn pci_wr(dev: u8, func: u8, off: u8, v: u32) {
    let a = 0x8000_0000u32 | u32::from(dev) << 11 | u32::from(func) << 8 | u32::from(off & 0xFC);
    // SAFETY: PCI 설정 주소·자료 포트. LPSS 의 명령·전원 레지스터에만 쓴다.
    unsafe {
        core::arch::asm!("out dx, eax", in("dx") 0xCF8u16, in("eax") a, options(nomem, nostack, preserves_flags));
        core::arch::asm!("out dx, eax", in("dx") 0xCFCu16, in("eax") v, options(nomem, nostack, preserves_flags));
    }
}

fn rd32(p: &[u8], i: usize) -> u32 {
    match p.get(i..i + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}
fn rd64(p: &[u8], i: usize) -> u64 {
    u64::from(rd32(p, i)) | (u64::from(rd32(p, i + 4)) << 32)
}
fn at(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}
fn is_touch(s: &[u8]) -> bool {
    const T: [&[u8]; 11] = [b"PNP0C50", b"ACPI0C50", b"ELAN", b"SYNA", b"ALPS", b"CYAP", b"MSFT0001", b"FTCS", b"GXTP", b"SYNP", b"DLL"];
    T.iter().any(|t| s.starts_with(t))
}
fn nm_ok(p: &[u8], i: usize) -> bool {
    (0..4).all(|k| matches!(at(p, i + k), b'A'..=b'Z' | b'0'..=b'9' | b'_'))
}
/// `Name(_HID, ...)` 값이 터치패드 ID 인가 (문자열 "ELAN900C" 또는 EISA ID PNP0C50)
fn hid_value_is_touch(p: &[u8], i: usize) -> bool {
    if at(p, i) == 0x0D {
        let mut sv = [0u8; 8];
        let mut k = 0;
        while k < 8 && at(p, i + 1 + k) != 0 {
            sv[k] = at(p, i + 1 + k);
            k += 1;
        }
        return is_touch(&sv[..k]);
    }
    if at(p, i) == 0x0C {
        return rd32(p, i + 1) == 0x500C_D041;
    }
    false
}

/// 찾은 ACPI 정보
struct Found {
    ctls: [DwCtl; CTL_MAX],
    nctls: usize,
    devs: [I2cDev; DEV_MAX],
    ndevs: usize,
    gpio_base: u32,
}

/// 표 하나(AML)를 훑는다 (9.0.23 `scan_aml2`)
fn scan_aml(t: &[u8], f: &mut Found) {
    let len = rd32(t, 4) as usize;
    if !(44..=0x100_0000).contains(&len) || len > t.len() {
        return;
    }
    let t = &t[..len];
    let (mut last_hid, mut last_hid_touch) = (0usize, false);
    let mut i = 40usize;
    while i + 24 < len {
        let is_hid = t[i] == b'_' && t[i + 1] == b'H' && t[i + 2] == b'I' && t[i + 3] == b'D';
        if is_hid && i + 12 < len {
            last_hid = i;
            last_hid_touch = hid_value_is_touch(t, i + 4);
        }
        // 인텔 노트북은 _HID 를 메서드로 바꾸고 _CID "PNP0C50" 만 고정인 일이 많다 (Lenovo)
        if t[i] == b'_' && t[i + 1] == b'C' && t[i + 2] == b'I' && t[i + 3] == b'D' && i + 12 < len && hid_value_is_touch(t, i + 4) {
            last_hid_touch = true;
        }
        // 장치: Name(_HID, "AMDI001x")
        // 인텔 LPSS I2C 가 ACPI 모드일 때(PCI 에서 숨김): INT33C2·INT33C3·INT3432·INT3433·INT3442~INT3447
        let intel_acpi = is_hid
            && t[i + 4] == 0x0D
            && t[i + 12] == 0
            && matches!(&t[i + 5..i + 12], b"INT33C2" | b"INT33C3" | b"INT3432" | b"INT3433" | b"INT3442" | b"INT3443" | b"INT3444" | b"INT3445" | b"INT3446" | b"INT3447");
        if is_hid && t[i + 4] == 0x0D && (&t[i + 5..i + 12] == b"AMDI001" || intel_acpi) && f.nctls < CTL_MAX {
            let mut c = DwCtl { name: [b'?', 0, 0, 0, 0], base: 0, hid: [0; 9], bdf: u32::MAX };
            c.hid[..7].copy_from_slice(&t[i + 5..i + 12]);
            if t[i - 1] == 0x08 && i > 6 && nm_ok(t, i - 5) {
                c.name = [t[i - 5], t[i - 4], t[i - 3], t[i - 2], 0];
            }
            let mut j = i + 14;
            while j + 8 < len && j < i + 220 {
                if t[j] == b'_' && t[j + 1] == b'H' && t[j + 2] == b'I' && t[j + 3] == b'D' {
                    break; // 다음 장치
                }
                if t[j] == 0x86 && t[j + 1] == 0x09 && t[j + 2] == 0x00 && c.base == 0 {
                    c.base = rd32(t, j + 4); // Memory32Fixed
                }
                j += 1;
            }
            f.ctls[f.nctls] = c;
            f.nctls += 1;
        }
        // AMD GPIO 컨트롤러: _HID "AMDI003x" / "AMD0030" → 메모리 주소
        if is_hid && t[i + 4] == 0x0D && f.gpio_base == 0 && (&t[i + 5..i + 12] == b"AMDI003" || &t[i + 5..i + 12] == b"AMD0030") {
            let mut j = i + 14;
            while j + 8 < len && j < i + 220 {
                if t[j] == b'_' && t[j + 1] == b'H' && t[j + 2] == b'I' && t[j + 3] == b'D' {
                    break;
                }
                if t[j] == 0x86 && t[j + 1] == 0x09 && t[j + 2] == 0x00 {
                    f.gpio_base = rd32(t, j + 4);
                    break;
                }
                j += 1;
            }
        }
        // I2cSerialBusV2: 8E len(2) rev(1) srcidx(1) type=1 flags(1) tflags(2) trev(1) tlen(2) speed(4) addr(2) ... 원본 이름
        if t[i] == 0x8E && t[i + 3] == 0x01 && t[i + 5] == 0x01 && f.ndevs < DEV_MAX {
            let dl = usize::from(t[i + 1]) | (usize::from(t[i + 2]) << 8);
            let tl = usize::from(at(t, i + 10)) | (usize::from(at(t, i + 11)) << 8);
            if !(14..=80).contains(&dl) || tl < 6 || tl > dl {
                i += 1;
                continue;
            }
            let addr = u16::from(at(t, i + 16)) | (u16::from(at(t, i + 17)) << 8);
            let sp = rd32(t, i + 12);
            if addr == 0 || addr > 0x7F || !(10_000..=3_400_000).contains(&sp) {
                i += 1;
                continue;
            }
            let src_at = i + 12 + tl; // 원본 문자열 "\_SB.I2CC"
            let mut n = 0;
            while n < 24 && at(t, src_at + n) != 0 && src_at + n < len {
                n += 1;
            }
            if at(t, src_at + n) != 0 || src_at + n >= len {
                i += 1;
                continue;
            }
            let mut d = I2cDev { addr, speed: sp, touch: last_hid_touch, src: [b'?', 0, 0, 0, 0], gpin: -1, gpol: 1 };
            let _ = last_hid;
            // 같은 _CRS 근처의 GpioInt(0x8C): 8C len(2) rev type=0 gflags(2) iflags(2) cfg(1) drive(2) debounce(2) pintable-off(2) ...
            'g: for dir in 0..2 {
                for k in 1..200i64 {
                    let j = if dir == 1 { i as i64 - k } else { i as i64 + 20 + k };
                    if j < 36 || j + 24 >= len as i64 {
                        continue;
                    }
                    let g = &t[j as usize..];
                    let gl = usize::from(g[1]) | (usize::from(g[2]) << 8);
                    if g[0] != 0x8C || g[3] != 1 || g[4] != 0 || !(18..=60).contains(&gl) {
                        continue;
                    }
                    let po = usize::from(g[14]) | (usize::from(g[15]) << 8);
                    if po + 2 > gl + 3 {
                        continue;
                    }
                    let pin = i32::from(at(g, po)) | (i32::from(at(g, po + 1)) << 8);
                    if (0..256).contains(&pin) {
                        d.gpin = pin;
                        d.gpol = i32::from((g[7] >> 1) & 3);
                        break 'g;
                    }
                }
            }
            if n >= 4 && nm_ok(t, src_at + n - 4) {
                d.src = [t[src_at + n - 4], t[src_at + n - 3], t[src_at + n - 2], t[src_at + n - 1], 0];
            }
            let dup = f.devs[..f.ndevs].iter().any(|o| o.addr == addr && o.src == d.src);
            if !dup {
                f.devs[f.ndevs] = d;
                f.ndevs += 1;
            }
        }
        i += 1;
    }
}

/// ACPI 루트 표(XSDT 우선, 없으면 RSDT)와 8 바이트 항목인지. (9.0.23: ACPI 2.0 표 → 1.0 표 순서로 RSDP 를 찾음)
fn acpi_root(t: &BspToken) -> Option<(&'static [u8], bool)> {
    const ACPI10_GUID: [u8; 16] = [0x30, 0x2d, 0x9d, 0xeb, 0x88, 0x2d, 0xd3, 0x11, 0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d];
    let s = super::st(t);
    // SAFETY: 펌웨어 설정 표(number_of_table_entries 개). ACPI 표는 펌웨어 메모리에 그대로 있고 서명·길이를 확인하며 읽기만 한다.
    unsafe {
        let mut rsdp: *const u8 = core::ptr::null();
        'f: for pass in 0..2 {
            for i in 0..s.number_of_table_entries {
                let e = &*s.configuration_table.add(i);
                if e.guid == if pass == 1 { ACPI10_GUID } else { super::ACPI20_GUID } {
                    rsdp = e.table as *const u8;
                    break 'f;
                }
            }
        }
        if rsdp.is_null() || core::slice::from_raw_parts(rsdp, 8) != b"RSD PTR " {
            return None;
        }
        let r = core::slice::from_raw_parts(rsdp, 36);
        let (addr, wide) = if r[15] >= 2 && rd64(r, 24) != 0 { (rd64(r, 24) as usize, true) } else { (rd32(r, 16) as usize, false) };
        if addr == 0 {
            return None;
        }
        let rl = rd32(core::slice::from_raw_parts(addr as *const u8, 8), 4) as usize;
        if !(36..=0x10_0000).contains(&rl) {
            return None;
        }
        Some((core::slice::from_raw_parts(addr as *const u8, rl), wide))
    }
}

/// ACPI 의 SSDT 와 DSDT(FADT 가 가리킴)를 모두 훑는다 (9.0.23 `scan_acpi2`)
fn scan_acpi(t: &BspToken, f: &mut Found) {
    let Some((sdt, wide)) = acpi_root(t) else { return };
    let rl = sdt.len();
    let step = if wide { 8 } else { 4 };
    let mut o = 36;
    while o + step <= rl {
        let addr = if wide { rd64(sdt, o) as usize } else { rd32(sdt, o) as usize };
        o += step;
        if addr == 0 {
            continue;
        }
        // SAFETY: ACPI 표는 펌웨어 메모리에 그대로 있다. 머리 8 바이트로 서명·길이를 읽고 그 길이까지만 본다(읽기만).
        let head = unsafe { core::slice::from_raw_parts(addr as *const u8, 8) };
        let len = rd32(head, 4) as usize;
        if !(36..=0x100_0000).contains(&len) {
            continue;
        }
        // SAFETY: 위에서 읽은 길이만큼이 표다.
        let tbl = unsafe { core::slice::from_raw_parts(addr as *const u8, len) };
        if &tbl[..4] == b"SSDT" {
            scan_aml(tbl, f);
        } else if &tbl[..4] == b"FACP" {
            let fl = len;
            let d = if fl >= 148 && rd64(tbl, 140) != 0 {
                rd64(tbl, 140)
            } else if fl >= 44 {
                u64::from(rd32(tbl, 40))
            } else {
                0
            };
            if d != 0 {
                // SAFETY: FADT 가 가리키는 DSDT — 머리에서 길이를 읽고 그만큼만.
                let h = unsafe { core::slice::from_raw_parts(d as usize as *const u8, 8) };
                let dl = rd32(h, 4) as usize;
                if (44..=0x100_0000).contains(&dl) {
                    // SAFETY: 위 길이만큼이 DSDT.
                    let dt = unsafe { core::slice::from_raw_parts(d as usize as *const u8, dl) };
                    scan_aml(dt, f);
                }
            }
        }
    }
}

/// DesignWare I2C 마스터 (레지스터를 직접). 기다림은 TSC 로만 (펌웨어를 안 불러 IO 코어에서도 쓴다)
struct Dw {
    base: usize,
    /// 400 kHz (인텔 120 MHz 클럭일 때만)
    fast: bool,
    /// TSC 틱 / 마이크로초
    tpu: u64,
}

/// 기다리지 않는 읽기 하나 (IO 코어가 걸음마다 조금씩 진행)
struct RdOp {
    n: usize,
    sent: usize,
    got: usize,
    buf: [u8; 32],
    /// 시작한 TSC
    t0: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RdStep {
    Busy,
    Done,
    Fail,
}

impl Dw {
    fn rg(&self, off: usize) -> u32 {
        // SAFETY: ACPI 가 알려 준 I2C 컨트롤러 메모리 영역(DesignWare, 읽기 전에 ID 레지스터로 확인한 뒤에만 씀).
        unsafe { read_volatile((self.base + off) as *const u32) }
    }
    fn wg(&self, off: usize, v: u32) {
        // SAFETY: 위와 같음 — ID(0xFC)가 DesignWare I2C 로 확인된 컨트롤러에만 쓴다.
        unsafe { write_volatile((self.base + off) as *mut u32, v) }
    }
    /// 마이크로초 기다림 (TSC 돌기 — 짧은 것만: 20~50 us)
    fn delay(&self, us: u64) {
        let end = crate::time::tsc().wrapping_add(us.saturating_mul(self.tpu));
        while (crate::time::tsc().wrapping_sub(end) as i64) < 0 {
            core::hint::spin_loop();
        }
    }
    fn wait_en(&self, want: u32) -> bool {
        for _ in 0..2000 {
            if self.rg(0x9C) & 1 == want {
                return true;
            }
            self.delay(50);
        }
        false
    }
    fn setup(&self, addr: u16) -> bool {
        self.wg(0x6C, 0);
        if !self.wait_en(0) {
            return false;
        }
        self.wg(0x00, if self.fast { 0x65 } else { 0x63 }); // 마스터, 표준(1)·빠른(2) 속도, 재시작 허용, 슬레이브 끔
        self.wg(0x30, 0); // 인터럽트 마스크
        self.wg(0x04, u32::from(addr) & 0x3FF);
        self.wg(0x14, 0x3A0);
        self.wg(0x18, 0x400); // 표준 속도 SCL 높음·낮음 (입력 클럭 100~150MHz 에서 50~80kHz)
        if self.fast {
            // 120 MHz 에서 400 kHz — 리눅스 i2c_dw_scl_hcnt/lcnt 그대로: (0.6+0.3 us)×120 - 3 = 105, (1.3+0.3 us)×120 - 1 = 191
            self.wg(0x1C, 105);
            self.wg(0x20, 191);
            if self.rg(0x7C) & 0xFFFF <= 1 {
                self.wg(0x7C, 28); // SDA 붙잡기 230 ns (리눅스 spt_i2c_info)
            }
        }
        self.wg(0x38, 0);
        self.wg(0x3C, 0); // RX/TX 문턱
        let _ = self.rg(0x40);
        let _ = self.rg(0x54); // 인터럽트·중단 지우기
        self.wg(0x6C, 1);
        self.wait_en(1)
    }
    /// 쓰기 `w`, 이어서 (재시작) 읽기 `r.len()`. 성공하면 `true` (부팅 때 찾기용 — 끝날 때까지 돈다)
    fn xfer(&self, w: &[u8], r: &mut [u8]) -> bool {
        let (nw, nr) = (w.len(), r.len());
        let total = nw + nr;
        let (mut sent, mut got, mut spin) = (0usize, 0usize, 0u32);
        while got < nr || sent < total {
            if self.rg(0x34) & 0x40 != 0 {
                let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
                return false;
            }
            while sent < total && self.rg(0x74) < 6 {
                let mut cmd;
                if sent < nw {
                    cmd = u32::from(w[sent]);
                } else {
                    cmd = 0x100;
                    if sent == nw && nw > 0 {
                        cmd |= 0x400;
                    }
                    if sent == total - 1 {
                        cmd |= 0x200;
                    }
                }
                if sent == total - 1 && nr == 0 {
                    cmd |= 0x200;
                }
                self.wg(0x10, cmd);
                sent += 1;
            }
            while got < nr && self.rg(0x78) > 0 {
                r[got] = (self.rg(0x10) & 0xFF) as u8;
                got += 1;
            }
            if got >= nr && sent >= total {
                break;
            }
            self.delay(20);
            spin += 1;
            if spin > 20_000 {
                return false;
            }
        }
        for _ in 0..500 {
            if self.rg(0x70) & 1 == 0 {
                break; // 끝날 때까지
            }
            self.delay(20);
        }
        if self.rg(0x34) & 0x40 != 0 {
            let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
            return false;
        }
        true
    }
    /// 한 번에 걸어 둘 수 있는 읽기 바이트 수 (FIFO 깊이 — 리눅스 `i2c_dw_set_fifo_size`, 레지스터 0xF4). 모르면 6 (전과 같음)
    fn depth(&self) -> usize {
        let p = self.rg(0xF4);
        if p == 0 || p == u32::MAX {
            return 6;
        }
        let (tx, rx) = (((p >> 16) & 0xFF) + 1, ((p >> 8) & 0xFF) + 1);
        tx.min(rx).clamp(2, 32) as usize
    }
    /// 기다리지 않는 읽기 한 걸음: 받은 바이트를 꺼내고, 빈 FIFO 만큼 읽기 명령을 더 건다 (걸어 둔 것 ≤ `depth` — 걸음 사이가 길어도 RX 가 넘치지 않음)
    fn rd_step(&self, op: &mut RdOp, depth: usize, now: u64) -> RdStep {
        if self.rg(0x34) & 0x40 != 0 {
            let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
            return RdStep::Fail;
        }
        while op.got < op.n && self.rg(0x78) > 0 {
            op.buf[op.got] = (self.rg(0x10) & 0xFF) as u8;
            op.got += 1;
        }
        while op.sent < op.n && op.sent - op.got < depth && (self.rg(0x74) as usize) < depth {
            self.wg(0x10, if op.sent == op.n - 1 { 0x300 } else { 0x100 });
            op.sent += 1;
        }
        if op.got >= op.n && self.rg(0x70) & 1 == 0 {
            if self.rg(0x34) & 0x40 != 0 {
                let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
                return RdStep::Fail;
            }
            return RdStep::Done;
        }
        // 200 ms 넘게 안 끝나면 버림 (표준 속도 32 바이트도 6 ms 안팎)
        if now.wrapping_sub(op.t0) > self.tpu.saturating_mul(200_000) {
            return RdStep::Fail;
        }
        RdStep::Busy
    }
}

fn gpio_raw(gpio_base: u32, pin: i32) -> u32 {
    // SAFETY: ACPI 가 알려 준 AMD GPIO 컨트롤러 메모리 영역의 핀 레지스터(읽기만).
    unsafe { read_volatile((gpio_base as usize + pin as usize * 4) as *const u32) }
}

/// IO 코어: INT 선을 보는 주기, INT 선이 없을 때 읽는 주기 (보고가 2 초 넘게 없으면 느린 쪽), 읽기 오류 뒤 쉬는 시간 (마이크로초)
const IO_INT_US: u32 = 1000;
const IO_POLL_US: u32 = 4000;
const IO_IDLE_US: u32 = 8000;
const ERR_US: u64 = 1_000_000;
/// 통계를 공개하는 주기 (마이크로초)
const PUB_US: u64 = 100_000;

/// 찾아서 켠 I2C 터치패드. 부팅 때 메인이 찾고([`init`]) [`install`] 로 넘기면, IO 코어가 돌 때는 IO 코어가 읽는다([`io_step`]).
pub struct I2cTp {
    dw: Dw,
    addr: u16,
    gpio_base: u32,
    gpin: i32,
    gpol: i32,
    depth: usize,
    filt: Filter,
    stat: Stat,
    /// 진행 중인 읽기 (IO 코어), 그 읽기를 INT 선을 보고 시작했나
    op: Option<RdOp>,
    op_gpio: bool,
    /// 메인이 읽을 때의 시각 (ms)
    next_ms: u32,
    act_ms: u32,
    seen_total: u32,
    /// IO 코어가 읽을 때의 시각 (TSC): 다음 읽기, 마지막 보고, 마지막 통계 공개
    next_t: u64,
    act_t: u64,
    pub_t: u64,
    /// 터치패드 블록(.DRV)이 읽기를 맡았으면 그 엔진 (이때 위의 붙박이 읽기 칸들은 쓰지 않는다). 블록이 멈추면 `None` (이 부팅은 터치패드 없음)
    eng: Option<&'static mut dyn TouchEngine>,
    guard: Guard,
}

impl I2cTp {
    fn use_gpio(&self) -> bool {
        self.gpio_base != 0 && self.gpin >= 0 && gpio_raw(self.gpio_base, self.gpin) != 0xFFFF_FFFF
    }

    /// 지금까지의 읽기 통계 (INT 선 상태는 지금 값)
    fn stat_now(&mut self) -> Stat {
        if let Some(e) = self.eng.as_deref_mut() {
            let mut s = tpblock::stat_of(&e.stat());
            s.io = self.stat.io;
            s.max_step_kt = s.max_step_kt.max(self.stat.max_step_kt);
            return s;
        }
        let mut s = self.stat;
        (s.pin, s.pol, s.reg) = (self.gpin, self.gpol, self.use_gpio().then(|| gpio_raw(self.gpio_base, self.gpin)));
        s
    }

    /// 블록 걸음 (기다리지 않음 — 시간 한도는 블록과 `tpblock::drive` 가 지킨다). 블록이 죽었거나 자꾸 한도를 넘기면 블록을 멈춘다
    fn blk_steps(&mut self, calls: u32, max_us: u64) {
        let Some(e) = self.eng.as_deref_mut() else { return };
        let tpu = self.dw.tpu.max(1);
        let guard = &mut self.guard;
        let mut trip = false;
        let dead = tpblock::drive(
            e,
            calls,
            max_us,
            tpu,
            crate::time::tsc,
            |m: &TouchMove| SHARE.push(m.dx, m.dy, m.dz, (m.has_btn != 0).then_some(m.btn)),
            |us| trip |= guard.note(us, crate::time::tsc() / tpu),
        );
        if dead || trip {
            // 블록을 멈춘다 (컨트롤러는 그대로 둠). 이 부팅은 터치패드 없음 — 붙박이 읽기는 이 길로는 이어받지 못한다(보고서 설명자를 블록이 쥐고 있음)
            e.power_off(true);
            self.eng = None;
            self.filt.maxin = 0;
            self.stat.errors = self.stat.errors.wrapping_add(1000);
            SHARE.release_buttons();
        }
    }

    /// 메인이 읽을 때 (IO 코어가 없을 때): 프레임마다 블록 걸음을 몇 번(읽기가 이어질 때만, 최대 약 0.4 ms) 부른다
    fn blk_main(&mut self, now_ms: u32) {
        if self.stat.io {
            // IO 코어가 끝나 돌아왔다
            self.stat.io = false;
            self.stat.period_us = 0;
            if let Some(e) = self.eng.as_deref_mut() {
                e.handover(false);
            }
            SHARE.release_buttons();
        }
        self.blk_steps(tpblock::MAIN_MAX_CALLS, tpblock::MAIN_MAX_US);
        if now_ms.wrapping_sub(self.pub_t as u32) >= 100 {
            self.pub_t = u64::from(now_ms);
            let s = self.stat_now();
            STATS.store(&s);
        }
    }

    /// IO 코어 한 걸음: 블록 걸음 한 번
    fn blk_io(&mut self) {
        if !self.stat.io {
            self.stat.io = true;
            if let Some(e) = self.eng.as_deref_mut() {
                e.handover(true);
            }
            SHARE.release_buttons();
        }
        self.blk_steps(1, 0);
    }

    /// 읽기를 시작해도 되나 (INT 선이 있으면 "보고 있음"일 때만). 시작하면 `op` 를 만든다.
    fn begin(&mut self, now: u64) -> bool {
        if self.filt.maxin == 0 {
            return false;
        }
        self.stat.polls = self.stat.polls.wrapping_add(1);
        let gpio = self.use_gpio();
        if gpio {
            let lv = ((gpio_raw(self.gpio_base, self.gpin) >> 16) & 1) as i32;
            let act = if self.gpol == 0 { 1 } else { 0 }; // 활성 낮음(1)이면 0일 때 보고 있음
            if lv != act {
                self.stat.idle = self.stat.idle.wrapping_add(1);
                return false;
            }
        }
        self.op = Some(RdOp { n: self.filt.maxin, sent: 0, got: 0, buf: [0; 32], t0: now });
        self.op_gpio = gpio;
        true
    }

    /// 읽기가 끝났다 (`Done`·`Fail`): 거르고 풀어 [`SHARE`] 에 쌓는다. 오류면 `false`
    fn finish(&mut self, r: RdStep, now: u64) -> bool {
        let Some(op) = self.op.take() else { return true };
        let kt = (now.wrapping_sub(op.t0) / 1000) as u32;
        self.stat.max_kt = self.stat.max_kt.max(kt);
        if r != RdStep::Done {
            self.stat.errors = self.stat.errors.wrapping_add(1);
            self.dw.setup(self.addr);
            return false;
        }
        if let Some((dx, dy, dz, b)) = self.filt.take(&op.buf, self.op_gpio, &mut self.stat) {
            SHARE.push(dx, dy, dz, b);
        }
        true
    }

    /// 메인이 읽을 때 (IO 코어가 없을 때): 프레임마다 **한 번만** 읽는다 (끝날 때까지 기다림 — 빠른 속도 약 1 ms).
    /// 4.0.15: 보고가 없는 2 초 넘게는 100 ms 에 한 번만(INT 선이 없을 때), 읽기 오류 뒤에는 1 초 쉰다.
    fn main_read(&mut self, now_ms: u32) {
        if self.eng.is_some() {
            self.blk_main(now_ms);
            return;
        }
        if self.stat.io {
            // IO 코어가 끝나 돌아왔다 — 하던 읽기는 버리고 컨트롤러를 다시 맞춘다
            self.stat.io = false;
            self.stat.period_us = 0;
            if self.op.take().is_some() {
                self.dw.setup(self.addr);
            }
            SHARE.release_buttons();
        }
        if self.stat.reports != self.seen_total {
            self.seen_total = self.stat.reports;
            self.act_ms = now_ms;
        }
        if (now_ms.wrapping_sub(self.next_ms) as i32) < 0 {
            return;
        }
        let t0 = crate::time::tsc();
        if self.begin(t0) {
            let r = loop {
                let Some(op) = self.op.as_mut() else { break RdStep::Fail };
                match self.dw.rd_step(op, self.depth, crate::time::tsc()) {
                    RdStep::Busy => self.dw.delay(20),
                    r => break r,
                }
            };
            if !self.finish(r, crate::time::tsc()) {
                self.next_ms = now_ms.wrapping_add(1000);
            } else if self.stat.reports != self.seen_total {
                self.seen_total = self.stat.reports;
                self.act_ms = now_ms;
            } else if now_ms.wrapping_sub(self.act_ms) > 2000 && !self.use_gpio() {
                self.next_ms = now_ms.wrapping_add(100);
            }
        }
        if now_ms.wrapping_sub(self.pub_t as u32) >= 100 {
            self.pub_t = u64::from(now_ms);
            STATS.store(&self.stat_now());
        }
    }

    /// IO 코어 한 걸음: 읽는 중이면 조금 진행, 아니면 때가 됐을 때 새 읽기를 시작 (한 걸음에 보고 하나까지 — 기다리지 않음)
    fn io_poll(&mut self, now: u64) {
        if self.eng.is_some() {
            self.blk_io();
            return;
        }
        let tpu = self.dw.tpu;
        let us = move |n: u64| n.saturating_mul(tpu);
        if !self.stat.io {
            // 메인에게서 넘겨받음 — 메인은 읽기를 끝내고 넘기므로 진행 중인 것이 없다
            self.stat.io = true;
            (self.next_t, self.act_t, self.pub_t) = (now, now, now);
            SHARE.release_buttons();
        }
        if let Some(op) = self.op.as_mut() {
            let r = self.dw.rd_step(op, self.depth, now);
            if r == RdStep::Busy {
                return;
            }
            if !self.finish(r, now) {
                self.next_t = now.wrapping_add(us(ERR_US));
            } else if self.stat.reports != self.seen_total {
                self.seen_total = self.stat.reports;
                self.act_t = now;
            }
            return;
        }
        if (now.wrapping_sub(self.next_t) as i64) < 0 {
            return;
        }
        let gpio = self.use_gpio();
        let period = if gpio {
            IO_INT_US
        } else if now.wrapping_sub(self.act_t) > us(2_000_000) {
            IO_IDLE_US
        } else {
            IO_POLL_US
        };
        self.stat.period_us = period;
        self.next_t = now.wrapping_add(us(u64::from(period)));
        if self.begin(now)
            && let Some(op) = self.op.as_mut()
        {
            let _ = self.dw.rd_step(op, self.depth, now); // 첫 명령들을 건다 (끝은 다음 걸음들에서)
        }
    }
}

/// 터치패드 블록이 레지스터를 만지는 길 (붙박이 쪽): 컨트롤러·GPIO 메모리를 주소 그대로(UEFI 1:1 지도) 읽고 쓴다. 영역 규칙은 `drvabi::touch` 위쪽 설명.
/// GPIO 는 읽기만 된다 (INT 선). 영역 밖은 읽으면 0(GPIO 는 0xFFFF_FFFF), 쓰면 버림.
#[derive(Clone, Copy)]
struct RawHw {
    ctl: usize,
    gpio: usize,
    /// 인텔 PCI 컨트롤러의 (장치 << 3 | 기능), 아니면 `u32::MAX`
    bdf: u32,
    tpu: u64,
}

impl TouchHw for RawHw {
    fn r32(&self, off: u32) -> u32 {
        if off >= GPIO_REGION {
            let o = (off & 0x7FFF_FFFF) as usize;
            if self.gpio == 0 || o >= 0x1000 || o & 3 != 0 {
                return 0xFFFF_FFFF;
            }
            // SAFETY: ACPI 가 알려 준 AMD GPIO 컨트롤러 메모리 영역 안의 레지스터(읽기만, 4 KiB 안).
            return unsafe { read_volatile((self.gpio + o) as *const u32) };
        }
        if self.ctl == 0 || off >= 0x1000 || off & 3 != 0 {
            return 0;
        }
        // SAFETY: 읽기 전에 ID 레지스터로 DesignWare 로 확인한 I2C 컨트롤러 메모리 영역 안(4 KiB 안).
        unsafe { read_volatile((self.ctl + off as usize) as *const u32) }
    }
    fn w32(&self, off: u32, v: u32) {
        if self.ctl == 0 || off >= 0x1000 || off & 3 != 0 {
            return; // GPIO 영역(`off` 가 큼) 쓰기는 버린다
        }
        // SAFETY: 위와 같음 — 확인된 DesignWare I2C 컨트롤러 영역 안.
        unsafe { write_volatile((self.ctl + off as usize) as *mut u32, v) }
    }
    fn cfg_r(&self, off: u32) -> u32 {
        if self.bdf == u32::MAX || off >= 0x100 {
            return 0;
        }
        pci_rd((self.bdf >> 3) as u8 & 31, (self.bdf & 7) as u8, off as u8)
    }
    fn cfg_w(&self, off: u32, v: u32) {
        if self.bdf == u32::MAX || off >= 0x100 {
            return;
        }
        pci_wr((self.bdf >> 3) as u8 & 31, (self.bdf & 7) as u8, off as u8, v);
    }
    fn tsc(&self) -> u64 {
        crate::time::tsc()
    }
    fn delay_us(&self, us: u32) {
        let end = crate::time::tsc().wrapping_add(u64::from(us).saturating_mul(self.tpu));
        while (crate::time::tsc().wrapping_sub(end) as i64) < 0 {
            core::hint::spin_loop();
        }
    }
    fn log(&self, _s: &str) {}
}

struct HwCell(UnsafeCell<RawHw>);
// SAFETY: 부팅 때 메인 코어가 블록을 붙이기 전에 한 번 쓰고, 그 뒤로는 읽기만 한다 (블록은 한 코어에서만 부름).
unsafe impl Sync for HwCell {}
static HW: HwCell = HwCell(UnsafeCell::new(RawHw { ctl: 0, gpio: 0, bdf: u32::MAX, tpu: 1 }));

/// 블록 길을 정한다 (붙이는 쪽이 `init` 앞에, 메인 코어에서). 정하지 않으면 붙박이만 쓴다.
struct SrcCell(UnsafeCell<Option<&'static dyn TouchSource>>);
// SAFETY: 부팅 때 `init` 앞에서 메인 코어가 한 번 쓰고 `init`(메인 코어)만 읽는다.
unsafe impl Sync for SrcCell {}
static SRC: SrcCell = SrcCell(UnsafeCell::new(None));

/// 터치패드 블록 쪽(드라이버 관리자)을 알린다 — [`init`] 이 컨트롤러·장치를 찾으면 먼저 이쪽에 맞는 블록이 있는지 묻는다
pub fn set_block_source(_t: &BspToken, s: &'static dyn TouchSource) {
    // SAFETY: 부팅 때 `init` 앞, 메인 코어 하나에서만 부른다.
    unsafe { *SRC.0.get() = Some(s) };
}

fn block_source() -> Option<&'static dyn TouchSource> {
    // SAFETY: 위 `SrcCell` 설명 — 쓰기는 `init` 앞에 끝났다.
    unsafe { *SRC.0.get() }
}

fn set_hw(h: RawHw) -> &'static RawHw {
    // SAFETY: 부팅 때 `init`(메인 코어)만 부르고, 앞서 만든 블록 엔진은 버려진 뒤(못 켜졌을 때)거나 아직 없다.
    unsafe {
        *HW.0.get() = h;
        &*HW.0.get()
    }
}

/// 장치 칸 — [`HAND`] 가 말하는 한쪽만 만진다
struct DevCell(UnsafeCell<Option<I2cTp>>);
// SAFETY: 칸은 `HAND` 의 상태가 정한 한쪽 코어만 만진다 (메인 = OWN_MAIN 일 때 `main_poll`·`install`, IO = OWN_IO 일 때 `io_step`).
// 넘김은 compare_exchange(AcqRel) 로 이어져 앞 쪽의 쓰기가 뒤 쪽에 보인다. 칸 안은 MMIO 주소·수만 있다.
unsafe impl Sync for DevCell {}

static DEV: DevCell = DevCell(UnsafeCell::new(None));
static HAND: Hand = Hand::new();
static SHARE: Share = Share::new();
static STATS: StatBox = StatBox::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// 부팅 때 찾은 터치패드를 넘김 칸에 넣는다 (메인). 이 뒤로 읽기는 [`main_poll`]·[`io_step`] 이 한다.
pub fn install(_t: &BspToken, tp: I2cTp) {
    if INSTALLED.load(Ordering::Acquire) || HAND.owner() != OWN_MAIN {
        return;
    }
    // SAFETY: 아직 설치 전이고 상태가 OWN_MAIN — IO 코어는 OWN_POSTED 를 본 뒤에만 칸을 만지는데 메인이 아직 맡기지 않았다.
    unsafe { *DEV.0.get() = Some(tp) };
    STATS.store(&Stat { pin: -1, ..Stat::default() });
    INSTALLED.store(true, Ordering::Release);
}

/// 메인이 프레임마다: 쌓인 (dx, dy, 휠, 단추)를 가져간다. 기다리지 않는다 — IO 코어가 돌면 장치를 맡기고 [`Share`] 만 본다.
/// IO 코어가 없을 때(코어가 적은 PC·부팅 USB 를 못 넘겨받음)만 메인이 직접, 프레임마다 한 번 읽는다.
pub fn main_poll(_t: &BspToken, now_ms: u32) -> (i32, i32, i32, u8) {
    if !INSTALLED.load(Ordering::Acquire) {
        return (0, 0, 0, 0);
    }
    if HAND.main_turn() {
        // SAFETY: `main_turn` 이 참 = 상태 OWN_MAIN 이고 IO 코어가 돌지 않는다 — 이 프레임 동안 메인만 칸을 만진다.
        if let Some(tp) = unsafe { (*DEV.0.get()).as_mut() } {
            tp.main_read(now_ms);
        }
    }
    SHARE.take()
}

/// IO 코어 고리에서 걸음마다 (펌웨어를 부르지 않는다 — MMIO·TSC 만). 터치패드가 없으면 바로 돌아온다.
pub fn io_step() {
    if !INSTALLED.load(Ordering::Acquire) || !HAND.io_enter() {
        return;
    }
    let t0 = crate::time::tsc();
    // SAFETY: `io_enter` 가 참 = 상태 OWN_IO — IO 코어만 칸을 만진다 (메인은 OWN_MAIN 으로 돌아올 때까지 안 만짐).
    let Some(tp) = (unsafe { (*DEV.0.get()).as_mut() }) else { return };
    tp.io_poll(t0);
    let now = crate::time::tsc();
    tp.stat.max_step_kt = tp.stat.max_step_kt.max((now.wrapping_sub(t0) / 1000) as u32);
    if now.wrapping_sub(tp.pub_t) >= PUB_US.saturating_mul(tp.dw.tpu) {
        tp.pub_t = now;
        STATS.store(&tp.stat_now());
    }
}

/// IO 코어 고리가 끝날 때 (컨트롤러를 돌려주기 전): 터치패드를 메인에 돌려준다. 이 뒤로 메인이 프레임마다 한 번 읽는다.
pub fn io_release() {
    HAND.io_exit();
}

/// 터치패드를 찾아 넣었는가
pub fn present() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

/// 읽는 쪽이 마지막으로 공개한 통계 (시험판 기록용, 0.1 초마다 새로워짐)
pub fn stat() -> Stat {
    STATS.load()
}

/// 찾기가 어디까지 갔는지 (시험판 기록용 — 9.0.23 에는 진단 화면이 있었음)
#[derive(Clone, Copy, Default)]
pub struct Probe {
    pub amd: bool,
    /// 인텔 LPSS 컨트롤러 (PCI 0:15.x·0:19.x): (장치·기능, 장치 ID, 메모리 주소, DesignWare ID) (시험판 기록)
    pub lpss: [(u8, u16, u32, u32); 6],
    pub nlpss: usize,
    /// 인텔: 이미 PS/2 마우스가 있어 안 찾음
    pub skip_ps2: bool,
    /// 쓴 장치: 터치 표시, ACPI 속도, 빠른 속도로 읽음
    pub touch: bool,
    pub speed: u32,
    pub fast: bool,
    /// HID 설명자의 제조사·제품 번호, 리셋 답을 기다린 횟수
    pub vid: u16,
    pub pid: u16,
    pub reset_wait: u32,
    /// HID 설명자 30 바이트, 보고서 설명자 앞 128 바이트, 마우스 보고 번호
    pub hid_raw: [u8; 30],
    pub rdesc_raw: [[u8; 32]; 4],
    pub rid: u8,
    /// ACPI 에서 찾은 I2C 컨트롤러·I2C 장치 수
    pub ctls: usize,
    pub devs: usize,
    /// 앞 4 장치의 (주소, 컨트롤러 이름)
    pub dev: [(u16, [u8; 5]); 4],
    pub gpio_base: u32,
    /// DesignWare ID 가 맞은 컨트롤러 수, 아니었던 마지막 ID
    pub dw_ok: u32,
    pub dw_bad_id: u32,
    /// 컨트롤러 켜기 실패, HID 설명자 읽기 실패, 설명자 모양 이상 (횟수)
    pub setup_fail: u32,
    pub hid_fail: u32,
    pub hid_bad: u32,
    /// 설명자까지 읽은 장치: 주소, INT 핀, 입력 보고 최대 길이, 보고서 설명자 (설명자가 말한 길이, 읽은 길이)
    pub addr: u16,
    pub gpin: i32,
    pub maxin: usize,
    pub rdesc: (usize, usize),
    /// 상대 마우스 자리를 찾았는가 (= 터치패드 사용)
    pub mouse: bool,
    /// 터치패드 블록: 0 = 블록 쪽이 없음(붙박이만), 1 = 블록이 읽음, 음수 = 블록이 못 켜져 붙박이로 (`drvabi::touch::PROBE_*`, -100 = 맞는 블록 없음)
    pub blk: i32,
}

/// 인텔 LPSS 컨트롤러 이름 (리눅스·DSDT 차례: 0:15.0~3 = I2C0~3, 0:19.2 = I2C4, 0:19.1 = I2C5)
fn lpss_name(dev: u8, func: u8) -> [u8; 5] {
    let n = match (dev, func) {
        (0x15, f) => b'0' + f,
        (0x19, 2) => b'4',
        (0x19, 1) => b'5',
        _ => b'?',
    };
    [b'I', b'2', b'C', n, 0]
}

/// 인텔 LPSS 컨트롤러 깨우기 (리눅스 `intel-lpss`): D0, 메모리 켜기, 개인 레지스터(0x200) 리셋 풀기. 메모리 주소(없으면 0)
fn lpss_wake(t: &BspToken, dev: u8, func: u8) -> u32 {
    let lo = pci_rd(dev, func, 0x10);
    if lo & 1 != 0 {
        return 0; // 입출력 주소 — LPSS 가 아님
    }
    let hi = if lo & 6 == 4 { pci_rd(dev, func, 0x14) } else { 0 };
    if hi != 0 || lo & !0xFFF == 0 {
        return 0; // 4 GiB 위는 안 씀 (펌웨어 쪽 1:1 지도가 4 GiB 아래만 확실)
    }
    // 전원 관리 능력 찾기 → D0
    if pci_rd(dev, func, 4) & (1 << 20) != 0 {
        let mut c = (pci_rd(dev, func, 0x34) & 0xFC) as u8;
        for _ in 0..16 {
            if c < 0x40 {
                break;
            }
            let v = pci_rd(dev, func, c);
            if v & 0xFF == 1 {
                let pm = pci_rd(dev, func, c + 4);
                if pm & 3 != 0 {
                    pci_wr(dev, func, c + 4, pm & !3);
                    super::stall(t, 10_000);
                }
                break;
            }
            c = ((v >> 8) & 0xFC) as u8;
        }
    }
    let cmd = pci_rd(dev, func, 4);
    if cmd & 2 == 0 {
        pci_wr(dev, func, 4, (cmd & 0xFFFF) | 2);
    }
    let base = (lo & !0xFFF) as usize;
    // SAFETY: 방금 켠 LPSS 메모리 영역의 개인 레지스터 — 리눅스 intel_lpss_init_dev 와 같게: RESETS(0x204) 0 → 7, REMAP_ADDR(0x240) = 자기 주소.
    unsafe {
        let r = (base + 0x204) as *mut u32;
        write_volatile(r, 0);
        write_volatile(r, 7);
        write_volatile((base + 0x240) as *mut u32, lo & !0xFFF);
        write_volatile((base + 0x244) as *mut u32, 0);
    }
    super::stall(t, 1000);
    lo & !0xFFF
}

/// I2C 터치패드 찾기·켜기 (9.0.23 `i2c_tp_init` + `hid_probe`). 못 찾으면 `None`. 없으면 바로 돌아온다.
/// `have_ps2_mouse`: 인텔에서는 PS/2 마우스(터치패드)가 이미 켜졌으면 손대지 않는다.
pub fn init(t: &BspToken, p: &mut Probe, have_ps2_mouse: bool) -> Option<I2cTp> {
    // SAFETY: CPUID 는 x86_64 에서 항상 쓸 수 있다.
    let c = core::arch::x86_64::__cpuid(0);
    let amd = c.ebx == 0x6874_7541 && c.edx == 0x6974_6E65 && c.ecx == 0x444D_4163;
    let intel = c.ebx == 0x756E_6547 && c.edx == 0x4965_6E69 && c.ecx == 0x6C65_746E;
    p.amd = amd;
    if !amd && !intel {
        return None;
    }
    if intel && have_ps2_mouse {
        p.skip_ps2 = true;
        return None;
    }
    let mut f = Found {
        ctls: [DwCtl { name: [0; 5], base: 0, hid: [0; 9], bdf: u32::MAX }; CTL_MAX],
        nctls: 0,
        devs: [I2cDev { addr: 0, speed: 0, touch: false, src: [0; 5], gpin: -1, gpol: 1 }; DEV_MAX],
        ndevs: 0,
        gpio_base: 0,
    };
    scan_acpi(t, &mut f);
    // I2C 기다림은 TSC 로 (IO 코어에서도 쓰게 — 펌웨어 Stall 없이). 1 ms 로 잰다 (Stall 은 "최소" 라 조금 길게 나옴 = 기다림이 조금 길어질 뿐)
    let t0 = crate::time::tsc();
    super::stall(t, 1000);
    let tpu = (crate::time::tsc().wrapping_sub(t0) / 1000).max(1);
    (p.ctls, p.devs, p.gpio_base) = (f.nctls, f.ndevs, f.gpio_base);
    for (o, d) in p.dev.iter_mut().zip(&f.devs[..f.ndevs]) {
        *o = (d.addr, d.src);
    }
    if intel {
        f.gpio_base = 0; // 인텔 GPIO 는 AMD 와 달라 INT 선을 안 읽는다
        // PCI 에 보이는 컨트롤러가 먼저: DSDT 에는 쓰지 않는 ACPI 모드 예비 장치(INT344x)도 들어 있어 칸을 다 채울 수 있다 (2026-12-18 2번 PC: 6 칸이 차서 0:15.0 을 못 넣었음)
        let acpi_ctls = (f.ctls, f.nctls);
        f.nctls = 0;
        for (dev, func) in [(0x15u8, 0u8), (0x15, 1), (0x15, 2), (0x15, 3), (0x19, 1), (0x19, 2)] {
            let id = pci_rd(dev, func, 0);
            if id & 0xFFFF != 0x8086 {
                continue;
            }
            let class = pci_rd(dev, func, 8) >> 16;
            if class != 0x0C80 && class != 0x1180 {
                continue; // 직렬 버스(0C80)·신호 처리(1180, 스카이레이크~카비레이크)만
            }
            let base = lpss_wake(t, dev, func);
            // SAFETY: 위에서 켠 LPSS I2C 메모리 영역의 ID 레지스터(읽기만).
            let comp = if base != 0 { unsafe { read_volatile((base as usize + 0xFC) as *const u32) } } else { 0 };
            if p.nlpss < p.lpss.len() {
                p.lpss[p.nlpss] = (dev << 3 | func, (id >> 16) as u16, base, comp);
                p.nlpss += 1;
            }
            if base != 0 && comp == 0x4457_0140 && f.nctls < CTL_MAX {
                let name = lpss_name(dev, func);
                // 같은 이름(I2C0 …)의 ACPI 컨트롤러가 있으면 그 이름을, 없으면 첫 ACPI 컨트롤러의 것을 (블록 고르기용)
                let hid = acpi_ctls.0[..acpi_ctls.1].iter().find(|c| c.name == name).or(acpi_ctls.0[..acpi_ctls.1].first()).map_or([0; 9], |c| c.hid);
                f.ctls[f.nctls] = DwCtl { name, base, hid, bdf: u32::from(dev) << 3 | u32::from(func) };
                f.nctls += 1;
            }
        }
        if f.nctls == 0 {
            (f.ctls, f.nctls) = acpi_ctls; // PCI 에서 숨긴 노트북 (ACPI 모드)
        }
        // 터치 표시가 있는 장치만 (없으면 모두 — HID 설명자 모양으로 거름)
        if f.devs[..f.ndevs].iter().any(|d| d.touch) {
            let mut k = 0;
            for i in 0..f.ndevs {
                if f.devs[i].touch {
                    f.devs[k] = f.devs[i];
                    k += 1;
                }
            }
            f.ndevs = k;
        }
        // 이름이 맞는 컨트롤러가 없는 장치는 이름 없음으로 → 모든 컨트롤러에서 시도
        for i in 0..f.ndevs {
            let src = f.devs[i].src;
            if !f.ctls[..f.nctls].iter().any(|c| c.name == src) {
                f.devs[i].src = [b'?', 0, 0, 0, 0];
            }
        }
    }
    if f.nctls == 0 || f.ndevs == 0 {
        return None;
    }
    let first_named = f.devs[0].src[0] != b'?';
    for c in 0..f.nctls {
        let ctl = f.ctls[c];
        if ctl.base == 0 {
            continue;
        }
        if first_named && !intel {
            // 이름이 맞는 컨트롤러만
            let m = f.devs[..f.ndevs].iter().any(|d| d.src == ctl.name);
            if !m && f.ndevs > 0 {
                continue;
            }
        }
        let mut dw = Dw { base: ctl.base as usize, fast: false, tpu };
        let comp = dw.rg(0xFC);
        if comp != 0x4457_0140 {
            p.dw_bad_id = comp;
            continue; // 3.9.2: DesignWare I2C 로 확인되기 전에는 쓰지 않음
        }
        p.dw_ok += 1;
        for d in 0..f.ndevs {
            let dev = f.devs[d];
            if if intel { dev.src[0] != b'?' && dev.src != ctl.name } else { dev.src != ctl.name && first_named } {
                continue;
            }
            // 터치패드 블록 먼저 (있으면). 못 켜지면 같은 부팅 안에서 아래 붙박이 길로 이어간다
            if let Some(src) = block_source() {
                let att = TouchAttach {
                    desc: TouchDesc {
                        kind: if amd {
                            KIND_AMD
                        } else if ctl.bdf != u32::MAX {
                            KIND_INTEL_PCI
                        } else {
                            KIND_INTEL_ACPI
                        },
                        flags: (u32::from(dev.touch) * FLAG_TOUCH_ID) | (u32::from(f.gpio_base != 0) * FLAG_HAS_GPIO) | (u32::from(ctl.bdf != u32::MAX) * FLAG_WAKE_DONE),
                        i2c_addr: dev.addr,
                        speed_hz: dev.speed,
                        gpio_pin: dev.gpin,
                        gpio_pol: dev.gpol,
                        tpu,
                        pci_bdf: if ctl.bdf == u32::MAX { u32::MAX } else { ctl.bdf },
                        ..TouchDesc::default()
                    },
                    hid: ctl.hid,
                };
                let hw = set_hw(RawHw { ctl: ctl.base as usize, gpio: f.gpio_base as usize, bdf: ctl.bdf, tpu });
                match tpblock::pick(Some(src), &att, hw) {
                    Pick::Block(eng, info) => {
                        (p.vid, p.pid, p.maxin, p.rdesc, p.mouse, p.rid) = (info.vid, info.pid, info.maxin as usize, (info.rdesc_len as usize, info.rdesc_got as usize), true, info.rid as u8);
                        (p.addr, p.gpin, p.touch, p.speed, p.fast, p.reset_wait, p.hid_raw, p.blk) = (dev.addr, dev.gpin, dev.touch, dev.speed, info.fast != 0, info.reset_wait, info.hid_raw, 1);
                        return Some(I2cTp {
                            dw,
                            addr: dev.addr,
                            gpio_base: f.gpio_base,
                            gpin: dev.gpin,
                            gpol: dev.gpol,
                            depth: 6,
                            filt: Filter::new(TpMap::default(), 0),
                            stat: Stat { pin: dev.gpin, pol: dev.gpol, ..Stat::default() },
                            op: None,
                            op_gpio: false,
                            next_ms: 0,
                            act_ms: 0,
                            seen_total: 0,
                            next_t: 0,
                            act_t: 0,
                            pub_t: 0,
                            eng: Some(eng),
                            guard: Guard::default(),
                        });
                    }
                    Pick::BuiltIn(c) => p.blk = c,
                }
            }
            dw.fast = intel && dev.speed >= 400_000;
            if !dw.setup(dev.addr) {
                p.setup_fail += 1;
                continue;
            }
            let mut hid = [0u8; 30];
            let mut bad = !dw.xfer(&[0x01, 0x00], &mut hid); // HID 설명자 레지스터 (ACPI _DSM 이 다른 값을 줄 수도 있음)
            if bad {
                // 일부 장치는 설명자 레지스터가 0x0020
                if dw.setup(dev.addr) {
                    bad = !dw.xfer(&[0x20, 0x00], &mut hid);
                }
                if bad {
                    p.hid_fail += 1;
                    continue;
                }
            }
            let len = u16::from(hid[0]) | (u16::from(hid[1]) << 8);
            let ver = u16::from(hid[2]) | (u16::from(hid[3]) << 8);
            if len != 30 || ver != 0x0100 {
                p.hid_bad += 1;
                continue;
            }
            let h_rdlen = usize::from(hid[4]) | (usize::from(hid[5]) << 8);
            let h_rdreg = u16::from(hid[6]) | (u16::from(hid[7]) << 8);
            let h_maxin = usize::from(hid[10]) | (usize::from(hid[11]) << 8);
            let h_cmdreg = u16::from(hid[16]) | (u16::from(hid[17]) << 8);
            let h_vid = u16::from(hid[20]) | (u16::from(hid[21]) << 8);
            let h_pid = u16::from(hid[22]) | (u16::from(hid[23]) << 8);
            (p.vid, p.pid) = (h_vid, h_pid);
            // 리눅스 i2c-hid 퀴크: ELAN(04F3) 은 리셋 뒤 다시 켜기를 보내면 망가진다 (I2C_HID_QUIRK_NO_WAKEUP_AFTER_RESET)
            let no_wake_after_reset = h_vid == 0x04F3;
            // 보고서 설명자
            let mut rdesc = [0u8; 1024];
            let mut rdesc_len = 0;
            if h_rdlen != 0 && h_rdlen <= rdesc.len() && dw.xfer(&h_rdreg.to_le_bytes(), &mut rdesc[..h_rdlen]) {
                rdesc_len = h_rdlen;
            }
            // 전원 켜기 (SET_POWER ON): 명령 레지스터, 명령 0x0800
            let pw = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x08];
            dw.xfer(&pw, &mut []);
            if intel {
                super::stall(t, 60_000); // 리눅스 i2c_hid_set_power: 켠 뒤 60 ms
            }
            // 4.0.1: 리셋 (RESET 0x0100) 뒤 장치가 보내는 2바이트 0을 읽음. 찬 부팅에서 터치패드가 리셋 전엔 조용한 경우가 있어
            super::stall(t, 5000);
            let rs = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x01];
            if dw.xfer(&rs, &mut []) {
                for _ in 0..60 {
                    // 최대 약 0.6 초
                    let mut sb = [0xFFu8; 2];
                    super::stall(t, 10_000);
                    if !dw.xfer(&[], &mut sb) {
                        dw.setup(dev.addr);
                        continue;
                    }
                    p.reset_wait += 1;
                    if sb == [0, 0] {
                        break;
                    }
                }
            }
            if !no_wake_after_reset {
                dw.xfer(&pw, &mut []); // 리셋 뒤 다시 전원 켜기
            }
            super::stall(t, if intel { 60_000 } else { 5000 });
            let map = parse_rdesc(&rdesc[..rdesc_len]);
            (p.addr, p.gpin, p.maxin, p.rdesc, p.mouse) = (dev.addr, dev.gpin, h_maxin, (h_rdlen, rdesc_len), map.ok);
            // 시험판 기록: 설명자 그대로. (GET_REPORT 로 직접 묻기는 뺐다 — 2026-12-18 1218p: ELAN 이 그 뒤로 보고를 안 보냄)
            p.hid_raw = hid;
            for (k, row) in p.rdesc_raw.iter_mut().enumerate() {
                let (a, b) = ((k * 32).min(rdesc_len), (k * 32 + 32).min(rdesc_len));
                row[..b - a].copy_from_slice(&rdesc[a..b]);
            }
            p.rid = map.rid;
            (p.touch, p.speed, p.fast) = (dev.touch, dev.speed, dw.fast);
            if !map.ok {
                if intel {
                    continue; // 터치스크린 등 — 다음 장치
                }
                return None; // 상대 마우스가 아님 (9.0.23: present = state==1 && hm.ok)
            }
            let depth = dw.depth();
            return Some(I2cTp {
                dw,
                addr: dev.addr,
                gpio_base: f.gpio_base,
                gpin: dev.gpin,
                gpol: dev.gpol,
                depth,
                filt: Filter::new(map, h_maxin),
                stat: Stat { pin: dev.gpin, pol: dev.gpol, ..Stat::default() },
                op: None,
                op_gpio: false,
                next_ms: 0,
                act_ms: 0,
                seen_total: 0,
                next_t: 0,
                act_t: 0,
                pub_t: 0,
                eng: None,
                guard: Guard::default(),
            });
        }
    }
    None
}

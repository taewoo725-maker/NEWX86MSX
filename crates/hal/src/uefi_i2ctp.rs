// made in Kim.T.W. 수정일 : 2026-12-18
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

use crate::BspToken;
use core::ptr::{read_volatile, write_volatile};

const CTL_MAX: usize = 6;
const DEV_MAX: usize = 16;

#[derive(Clone, Copy)]
struct DwCtl {
    name: [u8; 5],
    base: u32,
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
            let mut c = DwCtl { name: [b'?', 0, 0, 0, 0], base: 0 };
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

/// DesignWare I2C 마스터 (레지스터를 직접)
struct Dw {
    base: usize,
    /// 400 kHz (인텔 120 MHz 클럭일 때만)
    fast: bool,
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
    fn wait_en(&self, t: &BspToken, want: u32) -> bool {
        for _ in 0..2000 {
            if self.rg(0x9C) & 1 == want {
                return true;
            }
            super::stall(t, 50);
        }
        false
    }
    fn setup(&self, t: &BspToken, addr: u16) -> bool {
        self.wg(0x6C, 0);
        if !self.wait_en(t, 0) {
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
        self.wait_en(t, 1)
    }
    /// 쓰기 `w`, 이어서 (재시작) 읽기 `r.len()`. 성공하면 `true`
    fn xfer(&self, t: &BspToken, w: &[u8], r: &mut [u8]) -> bool {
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
            super::stall(t, 20);
            spin += 1;
            if spin > 20_000 {
                return false;
            }
        }
        for _ in 0..500 {
            if self.rg(0x70) & 1 == 0 {
                break; // 끝날 때까지
            }
            super::stall(t, 20);
        }
        if self.rg(0x34) & 0x40 != 0 {
            let _ = (self.rg(0x80), self.rg(0x54), self.rg(0x40));
            return false;
        }
        true
    }
}

/// 보고서 설명자에서 찾은 상대 마우스 위치 (9.0.23 `parse_rdesc` 의 `HidMouse`)
#[derive(Clone, Copy, Default)]
struct TpMap {
    ok: bool,
    rid: u8,
    bpos: [i32; 3],
    xpos: i32,
    xsz: i32,
    ypos: i32,
    ysz: i32,
    wpos: i32,
    wsz: i32,
    rel: bool,
}

fn parse_rdesc(rd: &[u8]) -> TpMap {
    let mut hm = TpMap { bpos: [-1; 3], xpos: -1, ypos: -1, wpos: -1, ..Default::default() };
    let (mut up, mut rsz, mut rcnt, mut rid) = (0u32, 0i32, 0i32, 0usize);
    let mut us = [0u32; 16];
    let mut nus = 0usize;
    let (mut umin, mut _umax) = (-1i32, -1i32);
    let mut hbits = [0i32; 256];
    let mut i = 0usize;
    while i < rd.len() {
        let b = rd[i];
        if b == 0xFE {
            i += 3 + if i + 1 < rd.len() { usize::from(rd[i + 1]) } else { 0 };
            continue;
        }
        let mut sz = usize::from(b & 3);
        if sz == 3 {
            sz = 4;
        }
        let (ty, tag) = ((b >> 2) & 3, b >> 4);
        let mut v = 0u32;
        for k in 0..sz {
            if i + 1 + k < rd.len() {
                v |= u32::from(rd[i + 1 + k]) << (8 * k);
            }
        }
        i += 1 + sz;
        if ty == 1 {
            match tag {
                0 => up = v,
                7 => rsz = v as i32,
                8 => rid = (v & 255) as usize,
                9 => rcnt = v as i32,
                _ => {}
            }
        } else if ty == 2 {
            if tag == 0 && nus < 16 {
                us[nus] = v;
                nus += 1;
            } else if tag == 1 {
                umin = v as i32;
            } else if tag == 2 {
                _umax = v as i32;
            }
        } else if ty == 0 {
            if tag == 8 {
                // Input
                for e in 0..rcnt.max(0) {
                    let u = if nus > 0 { us[if (e as usize) < nus { e as usize } else { nus - 1 }] } else if umin >= 0 { (umin + e) as u32 } else { 0 };
                    let pos = hbits[rid] + e * rsz;
                    if v & 1 == 0 && (!hm.ok || usize::from(hm.rid) == rid) {
                        if up == 9 && (1..=3).contains(&u) && rsz == 1 {
                            hm.bpos[(u - 1) as usize] = pos;
                        } else if up == 1 && u == 0x30 {
                            (hm.xpos, hm.xsz, hm.rel, hm.rid) = (pos, rsz, v & 4 != 0, rid as u8);
                        } else if up == 1 && u == 0x31 {
                            (hm.ypos, hm.ysz) = (pos, rsz);
                        } else if up == 1 && u == 0x38 {
                            (hm.wpos, hm.wsz) = (pos, rsz);
                        }
                    }
                }
                hbits[rid] += rcnt * rsz;
                if hm.xpos >= 0 && hm.ypos >= 0 && hm.rel && !hm.ok {
                    hm.ok = true;
                }
            }
            if matches!(tag, 8..=0xC) {
                nus = 0;
                umin = -1;
                _umax = -1;
            }
        }
    }
    hm
}

fn get_bits(b: &[u8], pos: i32, sz: i32, sgn: bool) -> i32 {
    let mut v = 0u32;
    for i in 0..sz.clamp(0, 32) {
        let p = (pos + i) as usize;
        if b.get(p >> 3).is_some_and(|&x| (x >> (p & 7)) & 1 != 0) {
            v |= 1 << i;
        }
    }
    if sgn && sz < 32 && sz > 0 && (v >> (sz - 1)) & 1 != 0 {
        v |= !0u32 << sz;
    }
    v as i32
}

/// 찾아서 켠 I2C 터치패드
pub struct I2cTp {
    dw: Dw,
    addr: u16,
    gpio_base: u32,
    gpin: i32,
    gpol: i32,
    maxin: usize,
    map: TpMap,
    acc: (i32, i32, i32),
    btn: u8,
    prev: [u8; 32],
    prev_ok: bool,
    next_ms: u32,
    act_ms: u32,
    seen_total: u32,
    /// 받은 보고 수·읽기 실패 수 (진단)
    pub reports: u32,
    pub xerr: u32,
    /// 시험판 기록용 (동작에는 안 씀)
    pub stat: Stat,
}

/// 읽기가 어디서 걸러지는지 (시험판 기록용)
#[derive(Clone, Copy, Default)]
pub struct Stat {
    /// 읽으려 한 횟수, 그 가운데 INT 선이 "보고 있음"이 아니어서 안 읽은 횟수
    pub polls: u32,
    pub idle: u32,
    /// 읽었지만 길이가 이상해 버림, 앞과 같아 버림 (GPIO 없을 때), 다른 보고 번호
    pub short: u32,
    pub same: u32,
    pub other: u32,
    /// 쌓은 이동량의 크기 합, 마지막으로 읽은 앞 8 바이트(버린 것 포함)
    pub moved: u32,
    pub last: [u8; 8],
    /// 한 번 읽기에 걸린 가장 긴 시간 (TSC 천 단위 — 메인 코어가 기다린 시간)
    pub max_kt: u32,
    /// INT 선: 핀 번호, 극성, 핀 레지스터 값 (GPIO 를 안 쓰면 `None`)
    pub pin: i32,
    pub pol: i32,
    pub reg: Option<u32>,
}

fn gpio_raw(gpio_base: u32, pin: i32) -> u32 {
    // SAFETY: ACPI 가 알려 준 AMD GPIO 컨트롤러 메모리 영역의 핀 레지스터(읽기만).
    unsafe { read_volatile((gpio_base as usize + pin as usize * 4) as *const u32) }
}

impl I2cTp {
    fn use_gpio(&self) -> bool {
        self.gpio_base != 0 && self.gpin >= 0 && gpio_raw(self.gpio_base, self.gpin) != 0xFFFF_FFFF
    }

    /// 지금까지의 읽기 통계 (INT 선 상태는 지금 값)
    pub fn stat(&self) -> Stat {
        let mut s = self.stat;
        (s.pin, s.pol, s.reg) = (self.gpin, self.gpol, self.use_gpio().then(|| gpio_raw(self.gpio_base, self.gpin)));
        s
    }

    /// 한 번 읽어 쌓음 (보고가 있으면 `true`) — 9.0.23 `tp_read_one`
    fn read_one(&mut self, t: &BspToken) -> bool {
        if self.maxin == 0 {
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
        let mut b = [0u8; 32];
        if self.maxin > 32 {
            self.maxin = 32;
        }
        let t0 = crate::time::tsc();
        let ok = self.dw.xfer(t, &[], &mut b[..self.maxin]);
        let kt = (crate::time::tsc().wrapping_sub(t0) / 1000) as u32;
        self.stat.max_kt = self.stat.max_kt.max(kt);
        if !ok {
            self.xerr += 1;
            self.dw.setup(t, self.addr);
            return false;
        }
        self.stat.last.copy_from_slice(&b[..8]);
        let len = usize::from(b[0]) | (usize::from(b[1]) << 8);
        if len < 3 || len > self.maxin {
            self.stat.short = self.stat.short.wrapping_add(1);
            return false;
        }
        if !gpio {
            let same = self.prev_ok && b[..len] == self.prev[..len];
            self.prev = b;
            self.prev_ok = true;
            if same {
                self.stat.same = self.stat.same.wrapping_add(1);
                return false;
            }
        }
        self.reports += 1;
        if self.map.ok && b[2] != self.map.rid {
            self.stat.other = self.stat.other.wrapping_add(1);
        }
        if self.map.ok && b[2] == self.map.rid {
            let d = &b[3..];
            let (x, y) = (get_bits(d, self.map.xpos, self.map.xsz, true), get_bits(d, self.map.ypos, self.map.ysz, true));
            self.acc.0 += x;
            self.acc.1 += y;
            self.stat.moved = self.stat.moved.wrapping_add(x.unsigned_abs().wrapping_add(y.unsigned_abs()));
            if self.map.wpos >= 0 {
                self.acc.2 += get_bits(d, self.map.wpos, self.map.wsz, true);
            }
            let mut bt = 0u8;
            for (k, &p) in self.map.bpos.iter().enumerate() {
                if p >= 0 {
                    bt |= (get_bits(d, p, 1, false) as u8 & 1) << k;
                }
            }
            self.btn = bt;
        }
        true
    }

    /// 쌓인 움직임을 가져간다 (이동 x·y·휠, 단추). `now_ms` = 밀리초 시계 (9.0.23 `i2c_tp_read`).
    /// 4.0.15: 읽기는 한 번에 수 ms~수십 ms 걸릴 수 있어(표준 속도 + 펌웨어 Stall) 보고가 없는 2 초 넘게는 100 ms 에 한 번만, 읽기 오류 뒤에는 1 초 쉰다.
    pub fn read(&mut self, t: &BspToken, now_ms: u32) -> (i32, i32, i32, u8) {
        if self.reports != self.seen_total {
            self.seen_total = self.reports;
            self.act_ms = now_ms;
        }
        if (now_ms.wrapping_sub(self.next_ms) as i32) >= 0 {
            let xe = self.xerr;
            for _ in 0..4 {
                if !self.read_one(t) {
                    break;
                }
            }
            let t1 = now_ms; // 9.0.23 은 읽은 뒤 시계를 다시 읽는다; 프레임 단위라 같은 값으로 충분
            if self.xerr != xe {
                self.next_ms = t1.wrapping_add(1000);
            } else if self.reports != self.seen_total {
                self.seen_total = self.reports;
                self.act_ms = t1;
            } else if t1.wrapping_sub(self.act_ms) > 2000 && !self.use_gpio() {
                self.next_ms = t1.wrapping_add(100);
            }
        }
        let r = (self.acc.0, self.acc.1, self.acc.2, self.btn);
        self.acc = (0, 0, 0);
        r
    }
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
        ctls: [DwCtl { name: [0; 5], base: 0 }; CTL_MAX],
        nctls: 0,
        devs: [I2cDev { addr: 0, speed: 0, touch: false, src: [0; 5], gpin: -1, gpol: 1 }; DEV_MAX],
        ndevs: 0,
        gpio_base: 0,
    };
    scan_acpi(t, &mut f);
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
                f.ctls[f.nctls] = DwCtl { name: lpss_name(dev, func), base };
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
        let mut dw = Dw { base: ctl.base as usize, fast: false };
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
            dw.fast = intel && dev.speed >= 400_000;
            if !dw.setup(t, dev.addr) {
                p.setup_fail += 1;
                continue;
            }
            let mut hid = [0u8; 30];
            let mut bad = !dw.xfer(t, &[0x01, 0x00], &mut hid); // HID 설명자 레지스터 (ACPI _DSM 이 다른 값을 줄 수도 있음)
            if bad {
                // 일부 장치는 설명자 레지스터가 0x0020
                if dw.setup(t, dev.addr) {
                    bad = !dw.xfer(t, &[0x20, 0x00], &mut hid);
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
            if h_rdlen != 0 && h_rdlen <= rdesc.len() && dw.xfer(t, &h_rdreg.to_le_bytes(), &mut rdesc[..h_rdlen]) {
                rdesc_len = h_rdlen;
            }
            // 전원 켜기 (SET_POWER ON): 명령 레지스터, 명령 0x0800
            let pw = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x08];
            dw.xfer(t, &pw, &mut []);
            if intel {
                super::stall(t, 60_000); // 리눅스 i2c_hid_set_power: 켠 뒤 60 ms
            }
            // 4.0.1: 리셋 (RESET 0x0100) 뒤 장치가 보내는 2바이트 0을 읽음. 찬 부팅에서 터치패드가 리셋 전엔 조용한 경우가 있어
            super::stall(t, 5000);
            let rs = [h_cmdreg as u8, (h_cmdreg >> 8) as u8, 0x00, 0x01];
            if dw.xfer(t, &rs, &mut []) {
                for _ in 0..60 {
                    // 최대 약 0.6 초
                    let mut sb = [0xFFu8; 2];
                    super::stall(t, 10_000);
                    if !dw.xfer(t, &[], &mut sb) {
                        dw.setup(t, dev.addr);
                        continue;
                    }
                    p.reset_wait += 1;
                    if sb == [0, 0] {
                        break;
                    }
                }
            }
            if !no_wake_after_reset {
                dw.xfer(t, &pw, &mut []); // 리셋 뒤 다시 전원 켜기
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
            return Some(I2cTp {
                dw,
                addr: dev.addr,
                gpio_base: f.gpio_base,
                gpin: dev.gpin,
                gpol: dev.gpol,
                maxin: h_maxin,
                map,
                acc: (0, 0, 0),
                btn: 0,
                prev: [0; 32],
                prev_ok: false,
                next_ms: 0,
                act_ms: 0,
                seen_total: 0,
                reports: 0,
                xerr: 0,
                stat: Stat::default(),
            });
        }
    }
    None
}

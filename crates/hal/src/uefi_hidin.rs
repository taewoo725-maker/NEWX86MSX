// made in Kim.T.W. 수정일 : 2026-12-30
//! 펌웨어 길의 마우스·게임패드·펌웨어 포인터 — 9.0.23 `uefi/usbmouse.c`·`uefi/usbpad.c` 와 같은 길 (입력 장치 이식).
//!
//! 펌웨어 USB 스택(`EFI_USB_IO`, 허브 포함)은 그대로 두고:
//! - **마우스**: 인터페이스가 HID 마우스이면 (1) 펌웨어 마우스 드라이버(`EFI_SIMPLE_POINTER`)가 붙어 있으면 그대로 두고 상태만 읽고(BIOS 설정 화면에서
//!   움직이는 마우스는 이 길로 반드시 움직임), (2) 아니면 펌웨어 드라이버를 떼고 보고 서술자를 읽어 인터럽트 IN 보고를 직접 받는다(`own` = 설정 `MouseDriver`).
//! - **게임패드**: HID 보고 서술자가 조이스틱·게임패드이거나 Xbox 360 유선(클래스 FF/5D/01)이면 드라이버는 그대로 두고 인터럽트 IN 보고를 받는다.
//! - **USB 가 아닌 펌웨어 포인터**(I2C 터치패드 등): 8042 가 없을 때만(있으면 펌웨어 PS/2 터치패드 드라이버가 키보드 바이트를 가로챔) 상태를 읽는다.
//!
//! 이 모듈은 **보고 서술자 해석을 하지 않는다**(hal 은 계산 부분을 모름): 새 인터페이스를 찾으면 `classify(자리, 서술자, 정보)` 를 불러 껍데기가
//! 해석·기억하고 종류를 돌려주게 한다. 받은 보고는 자리별 고리에 쌓아 두었다가 [`poll`] 이 `out(자리, 사건)` 으로 넘긴다.
//! 콜백(펌웨어 타이머 문맥)은 고리에 넣기만 한다 — `usbkbd` 와 같은 구조.

use super::{SUCCESS, Status, bs_fn};
use crate::BspToken;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

const BS_CONNECT_CONTROLLER: usize = 30;
const BS_DISCONNECT_CONTROLLER: usize = 31;

type Callback = extern "efiapi" fn(data: *mut c_void, len: usize, ctx: *mut c_void, status: u32) -> Status;

#[repr(C)]
struct UsbIo {
    control_transfer: extern "efiapi" fn(this: *mut UsbIo, req: *const [u8; 8], dir: u32, timeout_ms: u32, data: *mut c_void, len: usize, status: *mut u32) -> Status,
    bulk_transfer: *const c_void,
    async_interrupt_transfer: extern "efiapi" fn(this: *mut UsbIo, ep: u8, new: u8, interval: usize, len: usize, cb: Option<Callback>, ctx: *mut c_void) -> Status,
    sync_interrupt_transfer: *const c_void,
    isochronous_transfer: *const c_void,
    async_isochronous_transfer: *const c_void,
    get_device_descriptor: *const c_void,
    get_config_descriptor: *const c_void,
    get_interface_descriptor: extern "efiapi" fn(this: *mut UsbIo, desc: *mut [u8; 9]) -> Status,
    get_endpoint_descriptor: extern "efiapi" fn(this: *mut UsbIo, index: u8, desc: *mut [u8; 7]) -> Status,
}

#[repr(C)]
struct SimplePointerState {
    x: i32,
    y: i32,
    z: i32,
    left: u8,
    right: u8,
}

#[repr(C)]
struct SimplePointer {
    reset: *const c_void,
    get_state: extern "efiapi" fn(this: *mut SimplePointer, st: *mut SimplePointerState) -> Status,
    wait_for_input: *const c_void,
    mode: *const c_void,
}

const USB_IO_GUID: super::Guid = super::Guid(0x2b2f_68d6, 0x0cd2, 0x44cf, [0x8e, 0x8b, 0xbb, 0xa2, 0x0b, 0x1b, 0x5b, 0x75]);
const SIMPLE_POINTER_GUID: super::Guid = super::Guid(0x3187_8c87, 0x0b75, 0x11d5, [0x9a, 0x4f, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d]);

/// 자리 수 (9.0.23: 마우스 4 + 게임패드 4)
pub const MAX_SLOT: usize = 8;
const RING: usize = 64;
/// 보고 한 개 최대 바이트 (인터럽트 IN 최대 패킷 64)
const REP_WORDS: usize = 8;
const MAX_SKIP: usize = 32;

/// 자리의 종류
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// HID 마우스 (보고를 직접 받음)
    Mouse,
    /// 펌웨어 마우스 드라이버(Simple Pointer)로 읽는 마우스 — USB 마우스 또는 USB 가 아닌 터치패드
    Pointer,
    /// 게임패드·조이스틱 (HID 또는 Xbox 360)
    Pad,
}

/// 껍데기가 `classify` 에서 돌려주는 판단
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// 이 인터페이스는 쓰지 않음 (기억해 두고 다시 묻지 않음)
    Skip,
    /// 마우스. `boot` = 부트 마우스(03/01/02)처럼 부트 프로토콜(0)로 바꿔 쓴다
    Mouse { boot: bool },
    /// 게임패드
    Pad,
}

/// 새로 찾은 인터페이스 정보
#[derive(Debug, Clone, Copy)]
pub struct IfaceInfo {
    /// 인터페이스 번호
    pub iface: u8,
    pub sub_class: u8,
    pub protocol: u8,
    /// Xbox 360 유선 (클래스 FF/5D/01 — 보고 서술자가 없음)
    pub xbox360: bool,
}

/// [`poll`] 이 넘기는 사건
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    /// 인터럽트 IN 보고 한 개 (마우스·패드)
    Report(&'a [u8]),
    /// 펌웨어 포인터의 이동량·단추 (오른쪽·아래 +, 휠 위 +; 단추 1 왼쪽 · 2 오른쪽)
    Motion { dx: i32, dy: i32, dz: i32, buttons: u8 },
    /// 장치가 뽑힘 (자리가 비워짐) — 껍데기도 그 자리의 기억을 지운다
    Gone,
}

struct Slot {
    used: AtomicBool,
    kind: AtomicU8,
    handle: AtomicUsize,
    io: AtomicUsize,
    sp: AtomicUsize,
    ep: AtomicU32,
    interval: AtomicU32,
    len: AtomicU32,
    iface: AtomicU32,
    error: AtomicBool,
    rep: [[AtomicU64; REP_WORDS]; RING],
    rep_len: [AtomicU8; RING],
    head: AtomicU32,
    tail: AtomicU32,
    /// 펌웨어 포인터의 마지막 단추 (상태가 안 바뀌면 NOT_READY 라 이전 값 유지)
    btn: AtomicU8,
    /// 이 자리를 USB 가 아닌 펌웨어 포인터로 찾았는가
    nonusb: AtomicBool,
}

static SLOTS: [Slot; MAX_SLOT] = [const {
    Slot {
        used: AtomicBool::new(false),
        kind: AtomicU8::new(0),
        handle: AtomicUsize::new(0),
        io: AtomicUsize::new(0),
        sp: AtomicUsize::new(0),
        ep: AtomicU32::new(0),
        interval: AtomicU32::new(0),
        len: AtomicU32::new(0),
        iface: AtomicU32::new(0),
        error: AtomicBool::new(false),
        rep: [const { [const { AtomicU64::new(0) }; REP_WORDS] }; RING],
        rep_len: [const { AtomicU8::new(0) }; RING],
        head: AtomicU32::new(0),
        tail: AtomicU32::new(0),
        btn: AtomicU8::new(0),
        nonusb: AtomicBool::new(false),
    }
}; MAX_SLOT];

static SKIP: [AtomicUsize; MAX_SKIP] = [const { AtomicUsize::new(0) }; MAX_SKIP];
static N_SKIP: AtomicUsize = AtomicUsize::new(0);
static LAST_N: AtomicUsize = AtomicUsize::new(usize::MAX);
static LAST_SIG: AtomicUsize = AtomicUsize::new(0);

fn kind_of(s: &Slot) -> Option<Kind> {
    match s.kind.load(Ordering::Relaxed) {
        1 => Some(Kind::Mouse),
        2 => Some(Kind::Pointer),
        3 => Some(Kind::Pad),
        _ => None,
    }
}

/// 펌웨어 타이머 문맥: 고리에 넣기만 (가득 차면 가장 새 칸을 덮어씀)
extern "efiapi" fn callback(data: *mut c_void, len: usize, ctx: *mut c_void, status: u32) -> Status {
    let s = &SLOTS[(ctx as usize) % MAX_SLOT];
    if status != 0 {
        s.error.store(true, Ordering::Release);
        return SUCCESS;
    }
    if data.is_null() || len == 0 {
        return SUCCESS;
    }
    let n = len.min(REP_WORDS * 8);
    let mut h = s.head.load(Ordering::Relaxed);
    if h.wrapping_sub(s.tail.load(Ordering::Acquire)) >= RING as u32 {
        h = h.wrapping_sub(1);
    }
    let e = h as usize % RING;
    for (w, word) in s.rep[e].iter().enumerate() {
        let mut b = [0u8; 8];
        for (i, o) in b.iter_mut().enumerate() {
            let k = w * 8 + i;
            if k < n {
                // SAFETY: 펌웨어가 준 보고 len 바이트.
                *o = unsafe { *(data as *const u8).add(k) };
            }
        }
        word.store(u64::from_le_bytes(b), Ordering::Relaxed);
    }
    s.rep_len[e].store(n as u8, Ordering::Relaxed);
    s.head.store(h.wrapping_add(1), Ordering::Release);
    SUCCESS
}

fn usb_io(t: &BspToken, h: *mut c_void) -> *mut UsbIo {
    super::handle_protocol(t, h, &USB_IO_GUID) as *mut UsbIo
}

fn skipped(h: usize) -> bool {
    (0..N_SKIP.load(Ordering::Relaxed).min(MAX_SKIP)).any(|i| SKIP[i].load(Ordering::Relaxed) == h)
}

fn add_skip(h: usize) {
    let n = N_SKIP.load(Ordering::Relaxed);
    if n < MAX_SKIP {
        SKIP[n].store(h, Ordering::Relaxed);
        N_SKIP.store(n + 1, Ordering::Relaxed);
    }
}

fn has_8042() -> bool {
    let v: u8;
    // SAFETY: x86 포트 입력 — 8042 상태 포트(64h)만 읽는다.
    unsafe { core::arch::asm!("in al, dx", out("al") v, in("dx") 0x64u16, options(nomem, nostack, preserves_flags)) };
    v != 0xFF
}

/// 첫 인터럽트 IN 끝점: (주소, 간격, 최대 패킷). 없으면 `None`.
fn find_int_in(io: *mut UsbIo, n_ep: u8) -> Option<(u8, usize, usize)> {
    for i in 0..n_ep {
        let mut d = [0u8; 7];
        // SAFETY: 펌웨어 UsbIo — 이미 읽어 둔 끝점 서술자 복사.
        if unsafe { ((*io).get_endpoint_descriptor)(io, i, &mut d) } != SUCCESS {
            continue;
        }
        if d[2] & 0x80 != 0 && d[3] & 3 == 3 {
            let mut interval = if d[6] != 0 { usize::from(d[6]) } else { 8 };
            if interval > 32 {
                interval = 8;
            }
            let mut mps = usize::from(u16::from_le_bytes([d[4], d[5]]) & 0x7FF);
            if mps == 0 || mps > 64 {
                mps = 64;
            }
            return Some((d[2], interval, mps));
        }
    }
    None
}

fn disconnect(t: &BspToken, h: *mut c_void) {
    // SAFETY: DisconnectController(손잡이, 모든 드라이버, 모든 자식).
    unsafe {
        let disc: extern "efiapi" fn(*mut c_void, *mut c_void, *mut c_void) -> Status = core::mem::transmute(bs_fn(t, BS_DISCONNECT_CONTROLLER));
        disc(h, core::ptr::null_mut(), core::ptr::null_mut());
    }
}

fn connect(t: &BspToken, h: *mut c_void) {
    // SAFETY: ConnectController(손잡이, 드라이버 없음 = 자동, 장치 경로 없음, 재귀).
    unsafe {
        let conn: extern "efiapi" fn(*mut c_void, *const c_void, *const c_void, u8) -> Status = core::mem::transmute(bs_fn(t, BS_CONNECT_CONTROLLER));
        conn(h, core::ptr::null(), core::ptr::null(), 1);
    }
}

fn reset_slot(s: &Slot) {
    s.head.store(0, Ordering::Relaxed);
    s.tail.store(0, Ordering::Relaxed);
    s.error.store(false, Ordering::Relaxed);
    s.btn.store(0, Ordering::Relaxed);
    s.nonusb.store(false, Ordering::Relaxed);
    s.sp.store(0, Ordering::Relaxed);
}

/// 인터럽트 전송을 시작해 자리를 쓰는 중으로. 실패하면 `false` (자리는 안 씀).
#[allow(clippy::too_many_arguments)]
fn start_transfer(k: usize, h: *mut c_void, io: *mut UsbIo, kind: u8, iface: u8, ep: u8, interval: usize, mps: usize) -> bool {
    let s = &SLOTS[k];
    reset_slot(s);
    s.kind.store(kind, Ordering::Relaxed);
    s.handle.store(h as usize, Ordering::Relaxed);
    s.io.store(io as usize, Ordering::Relaxed);
    s.ep.store(u32::from(ep), Ordering::Relaxed);
    s.interval.store(interval as u32, Ordering::Relaxed);
    s.len.store(mps as u32, Ordering::Relaxed);
    s.iface.store(u32::from(iface), Ordering::Relaxed);
    // SAFETY: 비동기 인터럽트 전송 시작 — 콜백은 정적 함수, 문맥 = 자리 번호.
    let ok = unsafe { ((*io).async_interrupt_transfer)(io, ep, 1, interval, mps, Some(callback), k as *mut c_void) } == SUCCESS;
    if ok {
        s.used.store(true, Ordering::Release);
    }
    ok
}

fn add_pointer(k: usize, h: *mut c_void, sp: *mut SimplePointer, iface: u8) {
    let s = &SLOTS[k];
    reset_slot(s);
    s.kind.store(2, Ordering::Relaxed);
    s.handle.store(h as usize, Ordering::Relaxed);
    s.io.store(0, Ordering::Relaxed);
    s.sp.store(sp as usize, Ordering::Relaxed);
    s.iface.store(u32::from(iface), Ordering::Relaxed);
    s.nonusb.store(iface == 0xFE, Ordering::Relaxed);
    let mut st = SimplePointerState { x: 0, y: 0, z: 0, left: 0, right: 0 };
    // SAFETY: GetState — 쌓인 것 비우기.
    unsafe { ((*sp).get_state)(sp, &mut st) };
    s.used.store(true, Ordering::Release);
}

fn free_slot() -> Option<usize> {
    // 막 뽑혀 "뽑힘"을 아직 안 알린 자리는 쓰지 않는다: 쓰면 그 알림이 새 장치를 지운다
    let gone = GONE.load(Ordering::Acquire);
    SLOTS.iter().enumerate().position(|(i, s)| gone & (1 << i) == 0 && !s.used.load(Ordering::Relaxed))
}

/// 장치 경로에서 (USB 마디가 있는가, ACPI PNP0Fxx = 펌웨어 PS/2 마우스인가)
fn path_flags(path: &[u8]) -> (bool, bool) {
    let (mut usb, mut ps2) = (false, false);
    let mut i = 0usize;
    while i + 4 <= path.len() {
        let (ty, sub, len) = (path[i], path[i + 1], usize::from(u16::from_le_bytes([path[i + 2], path[i + 3]])));
        if len < 4 {
            break;
        }
        if ty == 3 && matches!(sub, 5 | 0x0F | 0x10) {
            usb = true; // USB, USB 클래스, USB WWID
        }
        if ty == 2 && sub == 1 && len >= 8 && i + 8 <= path.len() {
            let hid = u32::from_le_bytes([path[i + 4], path[i + 5], path[i + 6], path[i + 7]]);
            if hid & 0xFFFF == 0x41D0 && (hid >> 24) & 0xFF == 0x0F {
                ps2 = true;
            }
        }
        i += len;
    }
    (usb, ps2)
}

/// 펌웨어 포인터 모두 찾기 (USB 핸들의 자식에 붙는 펌웨어도 있음). USB 가 아닌 것은 8042 가 없을 때만. 찾은 수.
fn scan_pointers(t: &BspToken) -> usize {
    let mut hs = [core::ptr::null_mut(); 32];
    let n = super::bus::handles_with(t, &SIMPLE_POINTER_GUID, &mut hs);
    let mut c = 0;
    for &h in &hs[..n] {
        if SLOTS.iter().any(|s| s.used.load(Ordering::Relaxed) && s.handle.load(Ordering::Relaxed) == h as usize) {
            continue;
        }
        let sp = super::handle_protocol(t, h, &SIMPLE_POINTER_GUID) as *mut SimplePointer;
        if sp.is_null() {
            continue;
        }
        let (usb, ps2) = path_flags(super::bus::device_path(t, h));
        let iface = if usb {
            0xFF
        } else if !ps2 && !has_8042() {
            0xFE // 3.8.6: USB 가 아닌 펌웨어 포인터 (I2C 터치패드 등). 3.9.2: 8042 가 있으면 뺌
        } else {
            continue;
        };
        if let Some(k) = free_slot() {
            add_pointer(k, h, sp, iface);
            c += 1;
        }
    }
    c
}

/// 새 USB 인터페이스 찾기 — USB 장치 구성이 그대로면 아무것도 안 함 (9.0.23 `scan`). 쓰는 자리 수.
/// `own` = 설정 `MouseDriver` 가 1 이상(펌웨어 마우스 드라이버를 떼고 직접 받음). `classify(자리, 보고 서술자, 정보)` 는 새로 본 HID 인터페이스마다 한 번.
pub fn scan(t: &BspToken, own: bool, mut classify: impl FnMut(usize, &[u8], &IfaceInfo) -> Class) -> usize {
    let mut hs = [core::ptr::null_mut(); 128];
    let n = super::bus::handles_with(t, &USB_IO_GUID, &mut hs);
    let sig = hs[..n].iter().fold(0usize, |a, &h| a.wrapping_mul(31).wrapping_add(h as usize));
    if n == LAST_N.load(Ordering::Relaxed) && sig == LAST_SIG.load(Ordering::Relaxed) {
        return count();
    }
    LAST_N.store(n, Ordering::Relaxed);
    LAST_SIG.store(sig, Ordering::Relaxed);
    // 없어진 장치는 기억에서 지움
    let mut i = 0;
    while i < N_SKIP.load(Ordering::Relaxed).min(MAX_SKIP) {
        let v = SKIP[i].load(Ordering::Relaxed);
        if hs[..n].iter().any(|&h| h as usize == v) {
            i += 1;
        } else {
            let last = N_SKIP.load(Ordering::Relaxed) - 1;
            SKIP[i].store(SKIP[last].load(Ordering::Relaxed), Ordering::Relaxed);
            N_SKIP.store(last, Ordering::Relaxed);
        }
    }
    // 뽑힌 장치 자리 비우기 (사건 Gone 은 다음 poll 에서)
    for (idx, s) in SLOTS.iter().enumerate() {
        if !s.used.load(Ordering::Relaxed) {
            continue;
        }
        let h = s.handle.load(Ordering::Relaxed);
        let present = if s.sp.load(Ordering::Relaxed) != 0 && s.iface.load(Ordering::Relaxed) >= 0xFE {
            let sp = super::handle_protocol(t, h as *mut c_void, &SIMPLE_POINTER_GUID);
            sp as usize == s.sp.load(Ordering::Relaxed)
        } else {
            hs[..n].iter().any(|&x| x as usize == h)
        };
        if !present {
            s.used.store(false, Ordering::Release);
            GONE.fetch_or(1 << idx, Ordering::AcqRel);
        }
    }
    // 펌웨어 포인터 (마우스 드라이버를 직접 읽는 설정이 아닐 때)
    let mut fw_any = false;
    if !own {
        scan_pointers(t);
        fw_any = SLOTS.iter().any(|s| s.used.load(Ordering::Relaxed) && s.sp.load(Ordering::Relaxed) != 0);
    }
    for &h in &hs[..n] {
        if SLOTS.iter().any(|s| s.used.load(Ordering::Relaxed) && s.handle.load(Ordering::Relaxed) == h as usize) || skipped(h as usize) {
            continue;
        }
        let io = usb_io(t, h);
        if io.is_null() {
            continue;
        }
        let mut d = [0u8; 9];
        // SAFETY: 이미 읽어 둔 인터페이스 서술자 복사.
        if unsafe { ((*io).get_interface_descriptor)(io, &mut d) } != SUCCESS {
            continue;
        }
        let (class, sub, proto, iface, n_ep) = (d[5], d[6], d[7], d[2], d[4]);
        let boot_kbd = class == 3 && sub == 1 && proto == 1;
        let hid = class == 3 && !boot_kbd;
        let xbox360 = class == 0xFF && sub == 0x5D && proto == 0x01;
        if !hid && !xbox360 {
            add_skip(h as usize);
            continue;
        }
        let boot_mouse = sub == 1 && proto == 2;
        // (1) 펌웨어 마우스 드라이버가 붙어 있으면 그대로 두고 읽는다
        if hid && !own {
            let sp = super::handle_protocol(t, h, &SIMPLE_POINTER_GUID) as *mut SimplePointer;
            if !sp.is_null() {
                if let Some(k) = free_slot() {
                    add_pointer(k, h, sp, iface);
                    continue;
                }
            } else if fw_any && boot_mouse {
                continue; // 펌웨어가 다른 핸들로 읽고 있음: 떼지 않음
            }
        }
        let Some(k) = free_slot() else { break };
        // 보고 서술자 (Xbox 360 은 없음)
        let mut desc = [0u8; 1024];
        let mut dl = 0usize;
        if !xbox360 {
            let mut st = 0u32;
            let req = [0x81, 6, 0x00, 0x22, iface, 0, 0x00, 0x04];
            // SAFETY: 컨트롤 전송 — 보고 서술자 읽기(장치 → 호스트), 버퍼는 위 desc.
            let r = unsafe { ((*io).control_transfer)(io, &req, 0, 1000, desc.as_mut_ptr().cast(), desc.len(), &mut st) };
            if r == SUCCESS {
                dl = desc.len();
                while dl > 0 && desc[dl - 1] == 0 {
                    dl -= 1;
                }
            } else if !boot_mouse {
                add_skip(h as usize);
                continue;
            }
        }
        let info = IfaceInfo { iface, sub_class: sub, protocol: proto, xbox360 };
        let c = classify(k, &desc[..dl], &info);
        let started = match c {
            Class::Skip => false,
            Class::Mouse { boot } => {
                let Some((ep, interval, mps)) = find_int_in(io, n_ep) else {
                    add_skip(h as usize);
                    continue;
                };
                disconnect(t, h); // 펌웨어 마우스 드라이버 떼어내기
                let mut st = 0u32;
                if boot || boot_mouse {
                    // 3.0.7: 부트 마우스는 BIOS 처럼 부트 프로토콜(0)로 (Logitech Unifying 수신기는 보고 프로토콜로 바꾸면 아무것도 안 보냄)
                    let req = [0x21, 0x0B, 0, 0, iface, 0, 0, 0];
                    // SAFETY: SET_PROTOCOL(부트).
                    unsafe { ((*io).control_transfer)(io, &req, 2, 1000, core::ptr::null_mut(), 0, &mut st) };
                }
                let idle = [0x21, 0x0A, 0, 0, iface, 0, 0, 0];
                // SAFETY: SET_IDLE(0).
                unsafe { ((*io).control_transfer)(io, &idle, 2, 1000, core::ptr::null_mut(), 0, &mut st) };
                let ok = start_transfer(k, h, io, 1, iface, ep, interval, mps);
                if !ok {
                    connect(t, h);
                }
                ok
            }
            Class::Pad => {
                let Some((ep, interval, mps)) = find_int_in(io, n_ep) else {
                    add_skip(h as usize);
                    continue;
                };
                if class == 3 {
                    let idle = [0x21, 0x0A, 0, 0, iface, 0, 0, 0];
                    let mut st = 0u32;
                    // SAFETY: SET_IDLE(0).
                    unsafe { ((*io).control_transfer)(io, &idle, 2, 1000, core::ptr::null_mut(), 0, &mut st) };
                }
                start_transfer(k, h, io, 3, iface, ep, interval, mps)
            }
        };
        if !started {
            add_skip(h as usize);
        }
    }
    count()
}

/// 뽑힌 자리 표시 (비트 = 자리 번호) — 다음 [`poll`] 이 `Event::Gone` 으로 알림
static GONE: AtomicU32 = AtomicU32::new(0);

/// 쓰는 자리 수
pub fn count() -> usize {
    SLOTS.iter().filter(|s| s.used.load(Ordering::Relaxed)).count()
}

/// 자리의 종류 (안 쓰면 `None`)
pub fn slot_kind(k: usize) -> Option<Kind> {
    let s = SLOTS.get(k)?;
    if s.used.load(Ordering::Relaxed) { kind_of(s) } else { None }
}

/// 자리가 USB 가 아닌 펌웨어 포인터(I2C 터치패드 등)인가
pub fn slot_is_nonusb(k: usize) -> bool {
    SLOTS.get(k).is_some_and(|s| s.used.load(Ordering::Relaxed) && s.nonusb.load(Ordering::Relaxed))
}

/// 받은 보고·펌웨어 포인터 상태를 `out(자리, 사건)` 으로 넘긴다 (9.0.23 `mouse_usb_poll`·`pad_usb_poll`). 전송 오류면 다시 시작.
pub fn poll(_t: &BspToken, mut out: impl FnMut(usize, Event<'_>)) {
    let gone = GONE.swap(0, Ordering::AcqRel);
    for (i, s) in SLOTS.iter().enumerate() {
        if gone & (1 << i) != 0 {
            out(i, Event::Gone);
        }
        if !s.used.load(Ordering::Acquire) {
            continue;
        }
        let sp = s.sp.load(Ordering::Relaxed) as *mut SimplePointer;
        if !sp.is_null() {
            let mut st = SimplePointerState { x: 0, y: 0, z: 0, left: 0, right: 0 };
            // SAFETY: 펌웨어 포인터 상태 읽기(바뀐 게 없으면 NOT_READY).
            if unsafe { ((*sp).get_state)(sp, &mut st) } == SUCCESS {
                let b = u8::from(st.left != 0) | if st.right != 0 { 2 } else { 0 };
                s.btn.store(b, Ordering::Relaxed);
                out(i, Event::Motion { dx: st.x, dy: st.y, dz: st.z, buttons: b });
            }
            continue;
        }
        let mut tl = s.tail.load(Ordering::Relaxed);
        while tl != s.head.load(Ordering::Acquire) {
            let e = tl as usize % RING;
            let mut r = [0u8; REP_WORDS * 8];
            for w in 0..REP_WORDS {
                r[w * 8..w * 8 + 8].copy_from_slice(&s.rep[e][w].load(Ordering::Relaxed).to_le_bytes());
            }
            let n = usize::from(s.rep_len[e].load(Ordering::Relaxed)).min(r.len());
            tl = tl.wrapping_add(1);
            s.tail.store(tl, Ordering::Release);
            out(i, Event::Report(&r[..n]));
        }
        if s.error.swap(false, Ordering::AcqRel) {
            let io = s.io.load(Ordering::Relaxed) as *mut UsbIo;
            let ep = s.ep.load(Ordering::Relaxed) as u8;
            // SAFETY: 이 자리에서 시작한 전송을 멈추고 다시 시작.
            unsafe {
                ((*io).async_interrupt_transfer)(io, ep, 0, 0, 0, None, core::ptr::null_mut());
                ((*io).async_interrupt_transfer)(io, ep, 1, s.interval.load(Ordering::Relaxed) as usize, s.len.load(Ordering::Relaxed) as usize, Some(callback), i as *mut c_void);
            }
        }
    }
}

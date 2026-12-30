// made in Kim.T.W. 수정일 : 2026-12-30
//! USB 키보드 — 펌웨어 USB 스택(`EFI_USB_IO`) 위에서 부트 보고를 직접 받기. 9.0.23 `uefi/usbkbd.c` 와 같은 길 (S1b).
//!
//! 펌웨어 USB 스택(컨트롤러·허브·저장장치)은 그대로 두고, 키보드 인터페이스(HID 부트 키보드 3/1/1)에서만
//! 펌웨어 키보드 드라이버를 떼고 SET_PROTOCOL(부트)·SET_IDLE(0) 뒤 비동기 인터럽트 전송으로 8 바이트 보고를 받는다
//! → 누름과 뗌을 모두 안다. 콜백(펌웨어 타이머 문맥)은 보고를 장치별 고리에 넣기만 하고, 메인이 [`poll`] 로 꺼낸다.

use super::{SUCCESS, Status, bs_fn};
use crate::BspToken;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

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

const MAX_KBD: usize = 8;
const RING: usize = 64;

struct Slot {
    used: AtomicBool,
    handle: AtomicUsize,
    io: AtomicUsize,
    ep: AtomicU32,
    interval: AtomicU32,
    rep: [AtomicU64; RING],
    head: AtomicU32,
    tail: AtomicU32,
    error: AtomicBool,
}

static SLOTS: [Slot; MAX_KBD] = [const {
    Slot {
        used: AtomicBool::new(false),
        handle: AtomicUsize::new(0),
        io: AtomicUsize::new(0),
        ep: AtomicU32::new(0),
        interval: AtomicU32::new(0),
        rep: [const { AtomicU64::new(0) }; RING],
        head: AtomicU32::new(0),
        tail: AtomicU32::new(0),
        error: AtomicBool::new(false),
    }
}; MAX_KBD];
/// 뽑힌 칸 (비트 = 칸 번호) — 다음 [`poll`] 이 "모두 뗌" 보고로 알림
static GONE: AtomicU32 = AtomicU32::new(0);
static LAST_N: AtomicUsize = AtomicUsize::new(usize::MAX);
static LAST_SIG: AtomicUsize = AtomicUsize::new(0);

/// 펌웨어 타이머 문맥: 고리에 넣기만 (가득 차면 바로 앞 칸을 덮어씀 — 마지막 "모두 뗌" 보고를 잃지 않게)
extern "efiapi" fn callback(data: *mut c_void, len: usize, ctx: *mut c_void, status: u32) -> Status {
    let s = &SLOTS[(ctx as usize) % MAX_KBD];
    if status != 0 {
        s.error.store(true, Ordering::Release);
        return SUCCESS;
    }
    if data.is_null() || len < 3 {
        return SUCCESS;
    }
    // SAFETY: 위에서 3 바이트 이상임을 봤다.
    if unsafe { *(data as *const u8).add(2) } == 1 {
        return SUCCESS; // 키가 너무 많이 눌림(롤오버 오류): 키 정보가 없는 보고 — 넘기면 다음 보고에서 누르고 있던 키가 새로 눌린 것이 된다
    }
    let mut r = [0u8; 8];
    for (i, b) in r.iter_mut().enumerate() {
        if i < len {
            // SAFETY: 펌웨어가 준 보고 len 바이트.
            *b = unsafe { *(data as *const u8).add(i) };
        }
    }
    let mut h = s.head.load(Ordering::Relaxed);
    if h.wrapping_sub(s.tail.load(Ordering::Acquire)) >= RING as u32 {
        h = h.wrapping_sub(1);
    }
    s.rep[h as usize % RING].store(u64::from_le_bytes(r), Ordering::Relaxed);
    s.head.store(h.wrapping_add(1), Ordering::Release);
    SUCCESS
}

fn usb_io(t: &BspToken, h: *mut c_void) -> *mut UsbIo {
    const USB_IO_GUID: super::Guid = super::Guid(0x2b2f_68d6, 0x0cd2, 0x44cf, [0x8e, 0x8b, 0xbb, 0xa2, 0x0b, 0x1b, 0x5b, 0x75]);
    super::handle_protocol(t, h, &USB_IO_GUID) as *mut UsbIo
}

fn start_kbd(t: &BspToken, h: *mut c_void, io: *mut UsbIo, iface: u8, n_ep: u8) -> bool {
    let Some(k) = SLOTS.iter().position(|s| !s.used.load(Ordering::Relaxed)) else { return false };
    let (mut ep, mut interval) = (0u8, 8usize);
    for i in 0..n_ep {
        let mut d = [0u8; 7];
        // SAFETY: 펌웨어 UsbIo — 이미 읽어 둔 끝점 서술자 복사.
        if unsafe { ((*io).get_endpoint_descriptor)(io, i, &mut d) } != SUCCESS {
            continue;
        }
        if d[2] & 0x80 != 0 && d[3] & 3 == 3 {
            ep = d[2];
            interval = if d[6] != 0 { usize::from(d[6]) } else { 8 };
            if interval > 32 {
                interval = 8;
            }
            break;
        }
    }
    if ep == 0 {
        return false;
    }
    // SAFETY: 펌웨어 함수 모양은 규격대로. 키보드 인터페이스 손잡이에서 펌웨어 드라이버만 뗌(장치는 그대로).
    unsafe {
        let disc: extern "efiapi" fn(*mut c_void, *mut c_void, *mut c_void) -> Status = core::mem::transmute(bs_fn(t, BS_DISCONNECT_CONTROLLER));
        disc(h, core::ptr::null_mut(), core::ptr::null_mut());
        let mut st = 0u32;
        let set_proto = [0x21, 0x0B, 0, 0, iface, 0, 0, 0]; // SET_PROTOCOL(부트)
        ((*io).control_transfer)(io, &set_proto, 2, 1000, core::ptr::null_mut(), 0, &mut st);
        let set_idle = [0x21, 0x0A, 0, 0, iface, 0, 0, 0]; // SET_IDLE(0)
        ((*io).control_transfer)(io, &set_idle, 2, 1000, core::ptr::null_mut(), 0, &mut st);
    }
    let s = &SLOTS[k];
    s.head.store(0, Ordering::Relaxed);
    s.tail.store(0, Ordering::Relaxed);
    s.error.store(false, Ordering::Relaxed);
    s.handle.store(h as usize, Ordering::Relaxed);
    s.io.store(io as usize, Ordering::Relaxed);
    s.ep.store(u32::from(ep), Ordering::Relaxed);
    s.interval.store(interval as u32, Ordering::Relaxed);
    // SAFETY: 비동기 인터럽트 전송 시작 — 콜백은 정적 함수, 문맥 = 칸 번호.
    let ok = unsafe { ((*io).async_interrupt_transfer)(io, ep, 1, interval, 8, Some(callback), k as *mut c_void) } == SUCCESS;
    if !ok {
        // SAFETY: 실패하면 펌웨어 드라이버를 돌려줌.
        unsafe {
            let conn: extern "efiapi" fn(*mut c_void, *const c_void, *const c_void, u8) -> Status = core::mem::transmute(bs_fn(t, BS_CONNECT_CONTROLLER));
            conn(h, core::ptr::null(), core::ptr::null(), 1);
        }
        return false;
    }
    s.used.store(true, Ordering::Release);
    true
}

/// USB 키보드 찾기 (USB 장치 구성이 그대로면 아무것도 안 함 — 9.0.23 `scan`). 쓰는 키보드 수.
pub fn scan(t: &BspToken) -> usize {
    const USB_IO_GUID: super::Guid = super::Guid(0x2b2f_68d6, 0x0cd2, 0x44cf, [0x8e, 0x8b, 0xbb, 0xa2, 0x0b, 0x1b, 0x5b, 0x75]);
    let mut hs = [core::ptr::null_mut(); 128];
    let n = super::bus::handles_with(t, &USB_IO_GUID, &mut hs);
    let sig = hs[..n].iter().fold(0usize, |a, &h| a.wrapping_mul(31).wrapping_add(h as usize));
    if n == LAST_N.load(Ordering::Relaxed) && sig == LAST_SIG.load(Ordering::Relaxed) {
        return count();
    }
    LAST_N.store(n, Ordering::Relaxed);
    LAST_SIG.store(sig, Ordering::Relaxed);
    // 뽑힌 키보드 정리
    for (i, s) in SLOTS.iter().enumerate() {
        if s.used.load(Ordering::Relaxed) && !hs[..n].iter().any(|&h| h as usize == s.handle.load(Ordering::Relaxed)) {
            s.used.store(false, Ordering::Release);
            GONE.fetch_or(1 << i, Ordering::AcqRel); // 누른 채 뽑은 키가 남지 않게
        }
    }
    for &h in &hs[..n] {
        if SLOTS.iter().any(|s| s.used.load(Ordering::Relaxed) && s.handle.load(Ordering::Relaxed) == h as usize) {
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
        if d[5] == 3 && d[6] == 1 && d[7] == 1 {
            start_kbd(t, h, io, d[2], d[4]);
        }
    }
    count()
}

/// 쓰는 USB 키보드 수
pub fn count() -> usize {
    SLOTS.iter().filter(|s| s.used.load(Ordering::Relaxed)).count()
}

/// 받은 보고를 꺼내 `out(키보드 번호, 보고)` 로 (9.0.23 `kbd_usb_poll`). 전송 오류면 "모두 뗌"을 넣고 다시 시작.
pub fn poll(_t: &BspToken, mut out: impl FnMut(usize, &[u8; 8])) {
    let gone = GONE.swap(0, Ordering::AcqRel);
    for (i, s) in SLOTS.iter().enumerate() {
        if gone & (1 << i) != 0 {
            out(i, &[0; 8]);
        }
        if !s.used.load(Ordering::Acquire) {
            continue;
        }
        let mut tl = s.tail.load(Ordering::Relaxed);
        while tl != s.head.load(Ordering::Acquire) {
            let r = s.rep[tl as usize % RING].load(Ordering::Relaxed).to_le_bytes();
            tl = tl.wrapping_add(1);
            s.tail.store(tl, Ordering::Release);
            out(i, &r);
        }
        if s.error.swap(false, Ordering::AcqRel) {
            out(i, &[0; 8]); // 다시 시작하는 동안 뗀 키를 잃지 않게
            let io = s.io.load(Ordering::Relaxed) as *mut UsbIo;
            let ep = s.ep.load(Ordering::Relaxed) as u8;
            // SAFETY: 이 칸에서 시작한 전송을 멈추고 다시 시작.
            unsafe {
                ((*io).async_interrupt_transfer)(io, ep, 0, 0, 0, None, core::ptr::null_mut());
                ((*io).async_interrupt_transfer)(io, ep, 1, s.interval.load(Ordering::Relaxed) as usize, 8, Some(callback), i as *mut c_void);
            }
        }
    }
}

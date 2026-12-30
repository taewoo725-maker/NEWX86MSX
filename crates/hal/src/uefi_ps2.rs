// made in Kim.T.W. 수정일 : 2026-12-30
//! PS/2 키보드(8042) 직접 받기 — 9.0.23 `uefi/main.c` 의 `detach_ps2_driver`·`kbc_init`·`kbd_revive`·`kbc_timer_init`·`kbc_poll` (S1b).
//!
//! 펌웨어 PS/2 키보드 드라이버(ACPI PNP0303/030B)를 떼고, 8042 를 세트 1 번역으로 켠 뒤
//! 펌웨어 타이머(2 ms, TPL_NOTIFY)와 프레임 고리 양쪽에서 포트 60h 를 읽어 고리에 넣는다.
//! 타이머가 넣고(생산자 하나) 메인이 꺼낸다(소비자 하나) — 같은 코어, TPL 로 겹치지 않게.
//! PS/2 마우스(보조 장치)는 9.0.23 `kernel/ps2aux.inc` 와 같이 켠다: 펌웨어 마우스 드라이버(ACPI PNP0F03/0F13)를 떼고, 휠(IntelliMouse) 켜고 보내기 시작.
//! IRQ12 는 쓰지 않고(명령 바이트에서 끔) 키보드와 같은 읽기에서 상태 비트 5(보조 데이터)면 보조 고리에 모아 [`take_aux`] 로 넘긴다.

use super::{Event, Guid, SUCCESS, Status, bs_fn};
use crate::BspToken;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};

const BS_RAISE_TPL: usize = 0;
const BS_RESTORE_TPL: usize = 1;
const BS_CREATE_EVENT: usize = 7;
const BS_SET_TIMER: usize = 8;
const BS_DISCONNECT_CONTROLLER: usize = 31;
const TPL_NOTIFY: usize = 16;

const TEXT_IN_GUID: Guid = Guid(0x3874_77c1, 0x69c7, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const SIMPLE_POINTER_GUID: Guid = Guid(0x3187_8c87, 0x0b75, 0x11d5, [0x9a, 0x4f, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d]);
const DEVICE_PATH_GUID: Guid = Guid(0x0957_6e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

#[inline]
fn inb(port: u16) -> u8 {
    let v: u8;
    // SAFETY: x86 포트 입력 — 8042 포트(60h·64h)와 지연용 80h 만 쓴다.
    unsafe { core::arch::asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack, preserves_flags)) };
    v
}
#[inline]
fn outb(port: u16, v: u8) {
    // SAFETY: x86 포트 출력 — 8042 포트(60h·64h)만.
    unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags)) };
}

const RING: usize = 512;
static RAW: [AtomicU16; RING] = [const { AtomicU16::new(0) }; RING];
static HEAD: AtomicU16 = AtomicU16::new(0);
static TAIL: AtomicU16 = AtomicU16::new(0);
static LOST: AtomicU32 = AtomicU32::new(0);
/// 고리가 가득 차 버린 바이트 (아직 알리지 않은 것): 키보드 것이 있었나, 마우스 것 몇 개
static KEY_LOST: AtomicBool = AtomicBool::new(false);
static AUX_LOST: AtomicU32 = AtomicU32::new(0);
static TICKS: AtomicU32 = AtomicU32::new(0);
static HAVE: AtomicBool = AtomicBool::new(false);

// 보조(마우스) 바이트 고리: 메인이 넣고 메인이 꺼낸다
const AUX_RING: usize = 256;
static AUX: [AtomicU8; AUX_RING] = [const { AtomicU8::new(0) }; AUX_RING];
static AUX_HEAD: AtomicU16 = AtomicU16::new(0);
static AUX_TAIL: AtomicU16 = AtomicU16::new(0);
/// 보조 고리 맨 뒤에서 잃은 바이트 수 ([`take_aux`] 가 가져감)
static AUX_DROP: AtomicU32 = AtomicU32::new(0);
static MOUSE_OK: AtomicBool = AtomicBool::new(false);
static MOUSE_SIZE: AtomicU8 = AtomicU8::new(3);
/// 마우스 켜기 단계별 응답 (시험판 기록): [명령 바이트+1(0 = 못 읽음), F6 답, 리셋 FF 답 3 개, 리셋 뒤 F6 답, ID+1, F4 답]
static MOUSE_DIAG: [AtomicU8; 8] = [const { AtomicU8::new(0) }; 8];

/// 날 바이트를 고리에 넣는다 (`aux` = 상태 비트 5). 타이머가 없을 때(시작 중)나 TPL_NOTIFY 안에서만.
fn push_raw(v: u8, aux: bool) {
    let h = HEAD.load(Ordering::Relaxed);
    let nh = (h + 1) & (RING as u16 - 1);
    if nh == TAIL.load(Ordering::Acquire) {
        LOST.fetch_add(1, Ordering::Relaxed);
        if aux {
            AUX_LOST.fetch_add(1, Ordering::Relaxed);
        } else {
            KEY_LOST.store(true, Ordering::Relaxed);
        }
        return;
    }
    RAW[usize::from(h)].store(u16::from(v) | if aux { 0x100 } else { 0 }, Ordering::Relaxed);
    HEAD.store(nh, Ordering::Release);
}

/// 8042 에서 쌓인 바이트를 고리로 (TPL_NOTIFY 에서만 — 타이머 또는 [`poll`] 의 RaiseTPL 안)
fn read_hw() {
    for _ in 0..32 {
        let st = inb(0x64);
        if st == 0xFF || st & 1 == 0 {
            break;
        }
        let v = inb(0x60);
        push_raw(v, st & 0x20 != 0);
    }
}

extern "efiapi" fn tick(_ev: Event, _ctx: *mut c_void) {
    TICKS.fetch_add(1, Ordering::Relaxed);
    if HAVE.load(Ordering::Relaxed) {
        read_hw();
    }
}

fn wait_write() {
    for _ in 0..200_000 {
        if inb(0x64) & 2 == 0 {
            break;
        }
        let _ = inb(0x80);
    }
}

fn kbd_cmd(v: u8) -> bool {
    for _ in 0..3 {
        wait_write();
        outb(0x60, v);
        for _ in 0..60_000 {
            let st = inb(0x64);
            if st == 0xFF {
                return false;
            }
            if st & 1 == 0 {
                let _ = inb(0x80);
                continue;
            }
            let d = inb(0x60);
            if st & 0x20 != 0 {
                continue;
            }
            if d == 0xFA {
                return true;
            }
            if d == 0xFE {
                break; // 다시 보내 달라고 함
            }
        }
    }
    false
}

fn cfg_read() -> Option<u8> {
    wait_write();
    outb(0x64, 0x20);
    for _ in 0..60_000 {
        let st = inb(0x64);
        if st & 1 != 0 {
            let v = inb(0x60);
            if st & 0x20 == 0 {
                return Some(v);
            }
        } else {
            let _ = inb(0x80);
        }
    }
    None
}

/// 명령 바이트를 **두 번 이어 같을 때만** 믿는다 (리눅스 `i8042_controller_init` 과 같음): 켤 때 키를 누르고 있으면 그 키의 바이트가 답 자리에 끼어든다.
/// 잘못 짝지어진 답이 뒤에 남을 수 있어 끝나면 비운다 (아직 아무도 키를 안 읽는 때라 잃을 것이 없다)
fn cfg_read_stable() -> Option<u8> {
    let mut last = cfg_read()?;
    for _ in 0..8 {
        let v = cfg_read()?;
        if v == last {
            break;
        }
        last = v;
    }
    let mut quiet = 0;
    for _ in 0..4000 {
        if inb(0x64) & 1 != 0 {
            let _ = inb(0x60);
            quiet = 0;
        } else {
            let _ = inb(0x80);
            quiet += 1;
            if quiet >= 100 {
                break; // 약 0.1 ms 조용함
            }
        }
    }
    Some(last)
}

/// 펌웨어 PS/2 키보드 드라이버 떼기 (ConIn 중 장치 경로에 ACPI PNP0303/030B 가 있는 것)
fn detach_firmware_driver(t: &BspToken) -> u32 {
    let mut hs = [core::ptr::null_mut(); 32];
    let n = super::bus::handles_with(t, &TEXT_IN_GUID, &mut hs);
    let mut detached = 0;
    for &h in &hs[..n] {
        let mut p = super::handle_protocol(t, h, &DEVICE_PATH_GUID) as *const u8;
        if p.is_null() {
            continue;
        }
        for _ in 0..32 {
            // SAFETY: 펌웨어 장치 경로 — 노드 머리(종류·하위·길이) 읽고 길이만큼 넘어감.
            let (ty, sub, len) = unsafe { (*p, *p.add(1), u16::from_le_bytes([*p.add(2), *p.add(3)])) };
            if ty == 0x7F && sub == 0xFF {
                break;
            }
            if ty == 2 && sub == 1 && len >= 12 {
                // SAFETY: ACPI 노드의 HID 4 바이트(머리 뒤).
                let hid = unsafe { u32::from_le_bytes([*p.add(4), *p.add(5), *p.add(6), *p.add(7)]) };
                if hid == 0x0303_41D0 || hid == 0x030B_41D0 {
                    // SAFETY: DisconnectController(손잡이, 모든 드라이버, 모든 자식).
                    let f: extern "efiapi" fn(*mut c_void, *mut c_void, *mut c_void) -> Status =
                        unsafe { core::mem::transmute(bs_fn(t, BS_DISCONNECT_CONTROLLER)) };
                    if f(h, core::ptr::null_mut(), core::ptr::null_mut()) == SUCCESS {
                        detached += 1;
                    }
                }
            }
            if len < 4 {
                break;
            }
            // SAFETY: 같은 장치 경로 안의 다음 노드.
            p = unsafe { p.add(usize::from(len)) };
        }
    }
    detached
}

/// 펌웨어 PS/2 마우스 드라이버 떼기 (Simple Pointer 중 장치 경로에 ACPI PNP0F03/0F13 이 있는 것 — 9.0.23 `detach_ps2_mouse`)
fn detach_firmware_mouse(t: &BspToken) {
    let mut hs = [core::ptr::null_mut(); 32];
    let n = super::bus::handles_with(t, &SIMPLE_POINTER_GUID, &mut hs);
    for &h in &hs[..n] {
        let path = super::bus::device_path(t, h);
        let mut i = 0usize;
        while i + 4 <= path.len() {
            let (ty, sub, len) = (path[i], path[i + 1], usize::from(u16::from_le_bytes([path[i + 2], path[i + 3]])));
            if len < 4 {
                break;
            }
            if ty == 2 && sub == 1 && len >= 12 && i + 8 <= path.len() {
                let hid = u32::from_le_bytes([path[i + 4], path[i + 5], path[i + 6], path[i + 7]]);
                if hid == 0x0F03_41D0 || hid == 0x0F13_41D0 {
                    // SAFETY: DisconnectController(손잡이, 모든 드라이버, 모든 자식).
                    let f: extern "efiapi" fn(*mut c_void, *mut c_void, *mut c_void) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_DISCONNECT_CONTROLLER)) };
                    f(h, core::ptr::null_mut(), core::ptr::null_mut());
                }
            }
            i += len;
        }
    }
}

/// 1 ms 에 TSC 가 몇 오르나 ([`mouse_init`] 이 펌웨어 Stall 1 ms 로 잰다. 0 = 아직 모름 → 옛 횟수 기다림)
static TSC_PER_MS: AtomicU32 = AtomicU32::new(0);
/// 마우스 켜기에 걸린 ms (시험판 기록)
static MOUSE_MS: AtomicU32 = AtomicU32::new(0);
/// 보조 장치 답 기다림 (ms): 보통 명령의 FA (리눅스 libps2 200 ms 보다 조금 넉넉히), 리셋의 FA, 리셋 뒤 AA(자가 시험 — 터치패드는 0.5 초 안팎)
const ACK_MS: u32 = 300;
const RESET_ACK_MS: u32 = 500;
const BAT_MS: u32 = 2000;

/// 보조 장치 응답 하나 (상태 비트 5 가 선 바이트). 그사이 들어온 키보드 바이트는 고리에 넣는다. 9.0.23 `aux_read`.
/// 시간으로 끊는다 (2026-12-18 1번 노트북: 옛 40 만 번 돌기가 포트가 느린 PC 에서 한 번에 약 1.5 초 — 마우스 없는 PC 에서 다섯 번 = 7.4 초 멈춤)
fn aux_read_ms(ms: u32) -> Option<u8> {
    let per = u64::from(TSC_PER_MS.load(Ordering::Relaxed));
    let t0 = crate::time::tsc();
    let limit = per * u64::from(ms);
    // TSC 를 모르면 옛 횟수 그대로, 알면 시간이 끝낸다 (횟수는 TSC 가 멎은 PC 를 위한 바닥 — 1 µs 포트로도 수십 초)
    let tries: u32 = if per == 0 { 400_000 } else { 20_000_000 };
    for _ in 0..tries {
        if per != 0 && crate::time::tsc().wrapping_sub(t0) > limit {
            return None;
        }
        let st = inb(0x64);
        if st == 0xFF {
            return None;
        }
        if st & 1 == 0 {
            let _ = inb(0x80);
            continue;
        }
        let v = inb(0x60);
        if st & 0x20 != 0 {
            return Some(v);
        }
        push_raw(v, false);
    }
    None
}

fn aux_read() -> Option<u8> {
    aux_read_ms(ACK_MS)
}

fn aux_send(v: u8) {
    wait_write();
    outb(0x64, 0xD4);
    wait_write();
    outb(0x60, v);
}

fn aux_cmd(v: u8) -> bool {
    aux_send(v);
    aux_read() == Some(0xFA)
}

/// PS/2 마우스 켜기 (9.0.23 `ps2_mouse_init`): 보조 장치 켜기 → 명령 바이트(보조 클럭 켬·보조 IRQ 끔) → 기본값(F6) → 휠 켜기(200·100·80) →
/// ID 읽기(3·4 = 휠, 묶음 4 바이트) → 보내기 시작(F4). 마우스가 없으면 보조 장치를 다시 끈다. 타이머를 켜기 전에 부른다.
fn mouse_init(t: &BspToken) -> bool {
    if inb(0x64) == 0xFF {
        return false;
    }
    // 기다림을 시간으로 재려고 TSC 빠르기를 한 번 잰다 (펌웨어 Stall 1 ms — 몇 % 틀려도 기다림 길이에만 영향)
    let c0 = crate::time::tsc();
    super::stall(t, 1000);
    let per = crate::time::tsc().wrapping_sub(c0);
    TSC_PER_MS.store(u32::try_from(per).unwrap_or(0), Ordering::Relaxed);
    let t0 = crate::time::tsc();
    let ok = mouse_init_inner();
    if let Some(ms) = crate::time::tsc().wrapping_sub(t0).checked_div(per) {
        MOUSE_MS.store(u32::try_from(ms).unwrap_or(u32::MAX), Ordering::Relaxed);
    }
    ok
}

fn mouse_init_inner() -> bool {
    wait_write();
    outb(0x64, 0xA8); // 보조 장치 켜기
    let cb = cfg_read_stable();
    if let Some(c) = cb {
        // 보조 클럭 켜기, 보조 IRQ12 끔, 키보드 IRQ1 켬. 키보드 클럭(비트 4)·번역(비트 6)은 읽은 값과 상관없이 켠다 — 잘못 읽어도 키보드가 꺼지지 않게
        let c = (c & !0x32) | 0x41;
        wait_write();
        outb(0x64, 0x60);
        wait_write();
        outb(0x60, c);
    }
    MOUSE_DIAG[0].store(cb.map_or(0, |c| c.wrapping_add(1)), Ordering::Relaxed);
    let mut ok = cb.is_some() && aux_cmd(0xF6);
    MOUSE_DIAG[1].store(u8::from(ok), Ordering::Relaxed);
    // 답이 없으면 리눅스 psmouse 처럼 리셋(FF → FA AA 00) 뒤 한 번 더 (2026-12-18 2번 PC Lenovo: 터치패드 안 잡힘).
    // 리셋에 아무 답도 없으면(첫 바이트 없음) 보조 장치가 없는 것 — AA·00 과 두 번째 F6 은 기다리지 않는다 (1번 노트북 7.4 초)
    if !ok && cb.is_some() {
        aux_send(0xFF);
        let a = aux_read_ms(RESET_ACK_MS);
        MOUSE_DIAG[2].store(a.unwrap_or(0xEE), Ordering::Relaxed);
        if a.is_some() {
            // FA 다음 AA(자가 시험 끝)는 늦게 옴. FA 가 아닌 바이트(FE·FC·AA 바로)여도 리눅스처럼 이어서 본다
            let b = if a == Some(0xAA) { a } else { aux_read_ms(BAT_MS) };
            MOUSE_DIAG[3].store(b.unwrap_or(0xEE), Ordering::Relaxed);
            let c = if b.is_some() { aux_read() } else { None };
            MOUSE_DIAG[4].store(c.unwrap_or(0xEE), Ordering::Relaxed);
            ok = aux_cmd(0xF6);
        } else {
            MOUSE_DIAG[3].store(0xEE, Ordering::Relaxed);
            MOUSE_DIAG[4].store(0xEE, Ordering::Relaxed);
        }
        MOUSE_DIAG[5].store(u8::from(ok), Ordering::Relaxed);
    }
    if ok {
        for v in [200u8, 100, 80] {
            aux_cmd(0xF3);
            aux_cmd(v);
        }
        let id = if aux_cmd(0xF2) { aux_read() } else { None };
        MOUSE_DIAG[6].store(id.map_or(0, |v| v.wrapping_add(1)), Ordering::Relaxed);
        MOUSE_SIZE.store(if matches!(id, Some(3 | 4)) { 4 } else { 3 }, Ordering::Relaxed);
        ok = aux_cmd(0xF4); // 보내기 시작
        MOUSE_DIAG[7].store(u8::from(ok), Ordering::Relaxed);
    }
    if !ok {
        wait_write();
        outb(0x64, 0xA7); // 마우스 없음: 보조 장치 끔
    }
    MOUSE_OK.store(ok, Ordering::Relaxed);
    ok
}

/// 마우스 켜기 단계별 응답 (시험판 기록) — [`MOUSE_DIAG`] 차례
pub fn mouse_diag() -> [u8; 8] {
    core::array::from_fn(|i| MOUSE_DIAG[i].load(Ordering::Relaxed))
}

/// 마우스 켜기에 걸린 ms (시험판 기록, TSC 를 못 쟀으면 0)
pub fn mouse_init_ms() -> u32 {
    MOUSE_MS.load(Ordering::Relaxed)
}

/// 마우스 묶음 크기 (3 = 기본, 4 = 휠)
pub fn mouse_packet_size() -> usize {
    usize::from(MOUSE_SIZE.load(Ordering::Relaxed))
}

/// 쌓인 보조(마우스) 바이트를 꺼내 `out` 으로. [`poll`] 이 키 바이트를 꺼낼 때 모아 둔 것이다.
/// 돌려주는 값 = 방금 준 것 **뒤에서** 잃은 바이트 수 (고리가 가득 찬 뒤의 것만 버리므로 잃은 자리는 늘 맨 뒤). 부른 쪽이 묶음을 다시 맞춘다
pub fn take_aux(mut out: impl FnMut(u8)) -> u32 {
    let mut tl = AUX_TAIL.load(Ordering::Relaxed);
    while tl != AUX_HEAD.load(Ordering::Acquire) {
        out(AUX[usize::from(tl)].load(Ordering::Relaxed));
        tl = (tl + 1) & (AUX_RING as u16 - 1);
    }
    AUX_TAIL.store(tl, Ordering::Release);
    AUX_DROP.swap(0, Ordering::Relaxed)
}

/// 아직 안 꺼낸 바이트가 하나도 없는가 (마우스가 정말 쉬는 중인지 — 메인이 오래 멈췄던 것과 가린다)
pub fn idle() -> bool {
    TAIL.load(Ordering::Relaxed) == HEAD.load(Ordering::Acquire) && AUX_TAIL.load(Ordering::Relaxed) == AUX_HEAD.load(Ordering::Acquire)
}

/// 시작 결과 (진단)
#[derive(Debug, Clone, Copy, Default)]
pub struct Ps2Info {
    /// 8042 가 있음
    pub present: bool,
    /// 뗀 펌웨어 드라이버 수
    pub detached: u32,
    /// 설정 바이트 (바꾸기 전, 뒤) — 9.0.23 진단과 같은 값
    pub cfg0: Option<u8>,
    pub cfg1: Option<u8>,
    /// F6(기본값)·F4(스캔 시작) 응답
    pub f6: bool,
    pub f4: bool,
    pub timer: bool,
    /// PS/2 마우스(터치패드)가 켜졌음
    pub mouse: bool,
}

/// 시작: 펌웨어 드라이버 떼기 → 8042 켜기(마우스 끔, 번역 켬, F6·F4) → 2 ms 타이머.
pub fn start(t: &BspToken) -> Ps2Info {
    let mut info = Ps2Info { detached: detach_firmware_driver(t), ..Default::default() };
    if inb(0x64) == 0xFF {
        return info;
    }
    info.present = true;
    for _ in 0..1000 {
        if inb(0x64) & 2 == 0 {
            break;
        }
    }
    outb(0x64, 0xA7); // 마우스(보조 포트) 끄기
    for _ in 0..64 {
        if inb(0x64) & 1 == 0 {
            break;
        }
        let _ = inb(0x60);
    }
    // 9.0.23 kbd_revive: 첫째 포트 켜기, 첫째 클럭 켜기 + 번역(세트 2→1) 켜기, 기본값·스캔 시작
    wait_write();
    outb(0x64, 0xAE);
    info.cfg0 = cfg_read_stable();
    if let Some(cb) = info.cfg0 {
        let cb = (cb & !0x10) | 0x40;
        wait_write();
        outb(0x64, 0x60);
        wait_write();
        outb(0x60, cb);
        info.cfg1 = cfg_read();
    }
    info.f6 = kbd_cmd(0xF6);
    info.f4 = kbd_cmd(0xF4);
    detach_firmware_mouse(t);
    info.mouse = mouse_init(t); // 3.0: PS/2 마우스·터치패드가 있으면 켬
    HAVE.store(true, Ordering::Release);
    // 2 ms 타이머 (EVT_TIMER | EVT_NOTIFY_SIGNAL, TPL_NOTIFY)
    // SAFETY: CreateEvent·SetTimer 함수 모양은 규격대로. tick 은 정적 함수, 문맥 없음.
    unsafe {
        let ce: extern "efiapi" fn(u32, usize, extern "efiapi" fn(Event, *mut c_void), *mut c_void, *mut Event) -> Status =
            core::mem::transmute(bs_fn(t, BS_CREATE_EVENT));
        let st: extern "efiapi" fn(Event, u32, u64) -> Status = core::mem::transmute(bs_fn(t, BS_SET_TIMER));
        let mut ev: Event = core::ptr::null_mut();
        if ce(0x8000_0000 | 0x0000_0200, TPL_NOTIFY, tick, core::ptr::null_mut(), &mut ev) == SUCCESS && !ev.is_null() {
            info.timer = st(ev, 1, 20_000) == SUCCESS;
        }
    }
    info
}

/// 쌓인 키 바이트를 꺼내 `out` 으로 (9.0.23 `kbc_poll`). 보조(마우스) 바이트는 [`take_aux`] 용 고리에 모아 둠.
pub fn poll(t: &BspToken, mut out: impl FnMut(u8)) {
    if !HAVE.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: RaiseTPL·RestoreTPL — 타이머와 같이 읽지 않게.
    unsafe {
        let raise: extern "efiapi" fn(usize) -> usize = core::mem::transmute(bs_fn(t, BS_RAISE_TPL));
        let restore: extern "efiapi" fn(usize) = core::mem::transmute(bs_fn(t, BS_RESTORE_TPL));
        let old = raise(TPL_NOTIFY);
        read_hw();
        restore(old);
    }
    let mut tl = TAIL.load(Ordering::Relaxed);
    while tl != HEAD.load(Ordering::Acquire) {
        let w = RAW[usize::from(tl)].load(Ordering::Relaxed);
        tl = (tl + 1) & (RING as u16 - 1);
        if w & 0x100 == 0 {
            out(w as u8);
        } else {
            let h = AUX_HEAD.load(Ordering::Relaxed);
            let nh = (h + 1) & (AUX_RING as u16 - 1);
            if AUX_DROP.load(Ordering::Relaxed) == 0 && nh != AUX_TAIL.load(Ordering::Acquire) {
                AUX[usize::from(h)].store(w as u8, Ordering::Relaxed);
                AUX_HEAD.store(nh, Ordering::Release);
            } else {
                AUX_DROP.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    TAIL.store(tl, Ordering::Release);
    // 고리가 가득 차 잃은 것: 자리는 위에서 TAIL 을 옮겨야 나므로 잃은 자리는 늘 방금 꺼낸 것의 맨 뒤다. 옮긴 **뒤에** 세야
    // 그 사이 타이머가 더 잃은 것까지 같은 자리로 들어간다 (옮긴 뒤 다시 가득 차려면 512 바이트가 더 와야 함)
    let (kl, al) = (KEY_LOST.swap(false, Ordering::Relaxed), AUX_LOST.swap(0, Ordering::Relaxed));
    if al != 0 {
        AUX_DROP.fetch_add(al, Ordering::Relaxed);
    }
    if kl {
        out(0xFF); // 키보드의 "넘침" 바이트와 같은 뜻: 뗌을 잃었을 수 있으니 모든 키를 뗀 것으로 (키 앞단이 처리)
    }
}

/// (잃은 바이트 수, 타이머 횟수) — 진단
pub fn stats() -> (u32, u32) {
    (LOST.load(Ordering::Relaxed), TICKS.load(Ordering::Relaxed))
}

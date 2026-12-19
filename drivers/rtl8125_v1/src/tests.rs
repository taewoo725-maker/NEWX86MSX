// made in Kim.T.W. 수정일 : 2026-12-19
//! RTL8125_v1 호스트 시험: 함수 표 머리·진입점·열기 거절·켜기 실패(칩이 안 답함)·멈춘 뒤 동작. 실제 칩 흐름(레지스터·서술자 순서 비교)은
//! `nic-pci` 의 `tests_block` 이 가짜 칩으로 내장 드라이버와 나란히 확인한다.

use crate::abi::{self, TABLE, entry};
use drvabi::lan::{self, LanApi, LanStats};
use drvabi::{ABI_V1, CLASS_LAN, DEV_FAILED, DRV_MAGIC, ENTRY_MAGIC, DrvFiles, HOST_MAGIC, HostApi, Ctx, pack, unpack};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// 블록 상태는 정적이라 시험을 한 줄로 세운다
static LOCK: Mutex<()> = Mutex::new(());
static CLOCK: AtomicU32 = AtomicU32::new(0);
static DMA: AtomicU32 = AtomicU32::new(0);

extern "efiapi" fn r8(_: Ctx, _: u32) -> u8 {
    0xFF
}
extern "efiapi" fn r16(_: Ctx, _: u32) -> u16 {
    0xFFFF
}
extern "efiapi" fn r32(_: Ctx, _: u32) -> u32 {
    0xFFFF_FFFF
}
extern "efiapi" fn w8(_: Ctx, _: u32, _: u8) {}
extern "efiapi" fn w16(_: Ctx, _: u32, _: u16) {}
extern "efiapi" fn w32(_: Ctx, _: u32, _: u32) {}
extern "efiapi" fn dr(_: Ctx, _: usize, out: *mut u8, n: usize) {
    // SAFETY: 블록이 준 칸
    unsafe { core::ptr::write_bytes(out, 0, n) };
}
extern "efiapi" fn dw(_: Ctx, _: usize, _: *const u8, _: usize) {}
extern "efiapi" fn da(_: Ctx, off: usize) -> u64 {
    0x1000_0000 + off as u64
}
extern "efiapi" fn ds(_: Ctx) -> usize {
    DMA.load(Ordering::Relaxed) as usize
}
extern "efiapi" fn ms(_: Ctx) -> u32 {
    CLOCK.fetch_add(1, Ordering::Relaxed)
}
extern "efiapi" fn us(_: Ctx, _: u32) {}
extern "efiapi" fn fence(_: Ctx) {}
extern "efiapi" fn log(_: Ctx, _: *const u8, _: usize) {}
extern "efiapi" fn cfg_r(_: Ctx, _: u32) -> u32 {
    0
}
extern "efiapi" fn cfg_w(_: Ctx, _: u32, _: u32) {}
extern "efiapi" fn fatal(_: Ctx, _: *const u8, _: usize) {}

/// 칩이 아무 말도 안 하는(읽으면 전부 1) 호스트 표
fn dead_host() -> HostApi {
    HostApi {
        magic: HOST_MAGIC,
        abi_version: ABI_V1,
        size: core::mem::size_of::<HostApi>() as u32,
        _pad: 0,
        ctx: core::ptr::null_mut(),
        r8,
        r16,
        r32,
        w8,
        w16,
        w32,
        dma_read: dr,
        dma_write: dw,
        dma_addr: da,
        dma_size: ds,
        ms,
        delay_us: us,
        fence,
        log,
        cfg_read: cfg_r,
        cfg_write: cfg_w,
        fatal,
        reserved: [0; 16],
    }
}

fn files() -> DrvFiles {
    DrvFiles { count: 0, _pad: 0, files: [drvabi::FileRef { ptr: core::ptr::null(), len: 0 }; drvabi::MAX_FILES] }
}

fn api() -> &'static LanApi {
    // SAFETY: 진입점이 주는 정적 표
    unsafe { &*(entry(ENTRY_MAGIC, 1) as *const LanApi) }
}

#[test]
fn table_header() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let t = api();
    assert_eq!((t.magic, t.abi_version, t.class), (DRV_MAGIC, ABI_V1, CLASS_LAN));
    assert_eq!(t.size as usize, core::mem::size_of::<LanApi>());
    assert_eq!(t.bus, lan::LAN_BUS_PCI);
    assert_eq!(t.bar, lan::BAR_FIRST_MEM);
    assert_eq!(t.dma_bytes as usize, crate::desc::MEM_BYTES);
    assert!(core::ptr::eq(t, &TABLE.0));
    // SAFETY: 표가 가리키는 정적 값
    let (name, ids) = unsafe { (core::slice::from_raw_parts(t.name, t.name_len), core::slice::from_raw_parts(t.ids, t.ids_len)) };
    assert!(core::str::from_utf8(name).is_ok() && !name.is_empty());
    assert_eq!(ids, &abi::IDS[..]);
    assert!(ids.iter().all(|i| crate::chips::lookup(i.vendor, i.device).is_some_and(|d| d.family == abi::FAMILY)));
}

#[test]
fn entry_refuses_strangers() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(entry(0, 1), 0);
    assert_eq!(entry(ENTRY_MAGIC, 0), 0);
    assert_eq!(entry(ENTRY_MAGIC ^ 1, 1), 0);
}

#[test]
fn open_refuses_bad_host_and_small_dma() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    abi::reset_for_test();
    let t = api();
    let f = files();
    assert_eq!((t.open)(core::ptr::null(), core::ptr::null(), &f), -1);
    let mut h = dead_host();
    h.magic = 0;
    assert_eq!((t.open)(&h, core::ptr::null(), &f), -1);
    let mut h = dead_host();
    h.size = 8;
    assert_eq!((t.open)(&h, core::ptr::null(), &f), -1);
    let h = dead_host();
    DMA.store(4096, Ordering::Relaxed);
    assert_eq!((t.open)(&h, core::ptr::null(), &f), -3);
    // 모자라게 열려 실패한 뒤에는 켤 수 없다
    assert_eq!(unpack((t.start)()), (DEV_FAILED, lan::LAN_ERR_NOT_OPEN));
}

#[test]
fn start_without_open_fails_and_calls_are_harmless() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    abi::reset_for_test();
    let t = api();
    assert_eq!((t.start)(), pack(DEV_FAILED, lan::LAN_ERR_NOT_OPEN));
    let mut buf = [0u8; 2048];
    assert_eq!((t.tx)(buf.as_ptr(), 60), 0);
    assert_eq!((t.rx)(buf.as_mut_ptr(), buf.len()), 0);
    assert_eq!((t.link)(), 0);
    let mut mac = [9u8; 6];
    (t.mac)(mac.as_mut_ptr());
    assert_eq!(mac, [0; 6]);
    let mut s = LanStats { rx_ok: 7, ..LanStats::default() };
    (t.stats)(&mut s);
    assert_eq!(s, LanStats::default());
    (t.stop)();
    (t.stop)();
}

#[test]
fn dead_chip_start_fails_cleanly() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    abi::reset_for_test();
    let t = api();
    let h = dead_host();
    let f = files();
    DMA.store(crate::desc::MEM_BYTES as u32, Ordering::Relaxed);
    assert_eq!((t.open)(&h, core::ptr::null(), &f), 0);
    let (kind, code) = unpack((t.start)());
    assert_eq!(kind, DEV_FAILED);
    assert!(code > 0 && code != lan::LAN_ERR_NOT_OPEN, "code {code}");
    // 켜지지 않았으니 나머지 부름은 아무 일도 안 한다
    let mut buf = [0u8; 64];
    assert_eq!((t.tx)(buf.as_ptr(), 60), 0);
    assert_eq!((t.rx)(buf.as_mut_ptr(), 64), 0);
    assert_eq!((t.link)(), 0);
    (t.stop)();
}

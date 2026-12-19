// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 함수 표([`drvabi::HostApi`])로 칩 버스·DMA 메모리를 만들고, 유선랜 함수 표([`drvabi::lan::LanApi`])를 내준다.
//!
//! - [`HostBus`]: `Hw`(레지스터)와 `Mem`(DMA)을 호스트 함수로 — 접근 한 번이 호스트 함수 한 번이다(순서·값을 바꾸지 않는다).
//!   시계: 호스트 표 v1 에는 µs 시계가 없어 `ms()` 로 만든다(같은 ms 안에서는 `delay_us` 로 쓴 만큼 더해 되돌아가지 않게, 49 일 넘어 돌아도 이어지게).
//! - [`TABLE`]: 함수 표 v1. 드라이버 상태는 이 파일 하나에 하나(정적 메모리, 할당자 없음).
//! - 호스트는 부팅 때 메인 코어에서 `open`·`start` 를 부르고, 그 뒤 IO 코어가 `link`·`tx`·`rx`·`stats` 를, 끝낼 때 `stop` 을 부른다(겹쳐 부르지 않는다).
//! - `stop` 뒤에는 `link`·`tx`·`rx` 가 아무것도 안 한다(DMA 를 풀어도 칩을 건드리지 않게).

use core::cell::{Cell, UnsafeCell};
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use drvabi::lan::{self, BAR_FIRST_MEM, LAN_BUS_PCI, LanApi, LanStats};
use drvabi::{ABI_V1, CLASS_LAN, DEV_FAILED, DEV_READY, DRV_MAGIC, DrvFiles, HOST_MAGIC, HostApi, PciId, pack};

use crate::chips::Family;
use crate::rtl::Rtl;
use crate::rtl::{Failed, InitError};
use crate::{Hw, Mem, desc};

/// 이 블록의 판 (`RTL8125_v1`)
pub const DRV_VERSION: u32 = 1;
/// 칩 이름
pub const NAME: &str = "Realtek RTL8125 2.5GbE (PCIe LAN)";
/// 맡는 장치
pub static IDS: [PciId; 2] = [PciId { vendor: 0x10EC, device: 0x8125 }, PciId { vendor: 0x10EC, device: 0x3000 }];
/// 이 블록이 켜는 계열
pub const FAMILY: Family = Family::Rtl8125;

/// 호스트 함수로 만든 칩 버스 + DMA 메모리
pub struct HostBus {
    h: *const HostApi,
    last_ms: Cell<u32>,
    wraps: Cell<u32>,
    sub_us: Cell<u32>,
}

impl HostBus {
    /// `h` 는 프로그램 끝까지 살아 있는 v1 이상 호스트 표여야 한다 ([`host_ok`] 로 확인한 것)
    pub fn new(h: *const HostApi) -> Self {
        Self { h, last_ms: Cell::new(0), wraps: Cell::new(0), sub_us: Cell::new(0) }
    }

    #[inline(always)]
    fn api(&self) -> &HostApi {
        // SAFETY: `new` 의 약속 — 호스트 표는 끝까지 살아 있고 확인을 마쳤다.
        unsafe { &*self.h }
    }
}

/// 호스트 표가 v1 이상인가 (표지·판·크기)
///
/// # Safety
/// `h` 는 널이거나 읽을 수 있는 호스트 표(앞 12 바이트 이상)여야 한다.
pub unsafe fn host_ok(h: *const HostApi) -> bool {
    if h.is_null() {
        return false;
    }
    // SAFETY: 널이 아닌 호스트 표 — 앞 세 칸(표지·판·크기)만 먼저 읽는다.
    let (m, v, s) = unsafe { ((*h).magic, (*h).abi_version, (*h).size) };
    m == HOST_MAGIC && v >= ABI_V1 && s as usize >= core::mem::size_of::<HostApi>()
}

impl Hw for HostBus {
    #[inline]
    fn r8(&self, off: usize) -> u8 {
        let h = self.api();
        (h.r8)(h.ctx, off as u32)
    }
    #[inline]
    fn r16(&self, off: usize) -> u16 {
        let h = self.api();
        (h.r16)(h.ctx, off as u32)
    }
    #[inline]
    fn r32(&self, off: usize) -> u32 {
        let h = self.api();
        (h.r32)(h.ctx, off as u32)
    }
    #[inline]
    fn w8(&self, off: usize, v: u8) {
        let h = self.api();
        (h.w8)(h.ctx, off as u32, v)
    }
    #[inline]
    fn w16(&self, off: usize, v: u16) {
        let h = self.api();
        (h.w16)(h.ctx, off as u32, v)
    }
    #[inline]
    fn w32(&self, off: usize, v: u32) {
        let h = self.api();
        (h.w32)(h.ctx, off as u32, v)
    }
    fn delay_us(&self, us: u32) {
        let h = self.api();
        (h.delay_us)(h.ctx, us);
        self.sub_us.set(self.sub_us.get().saturating_add(us).min(999));
    }
    fn now_us(&self) -> u64 {
        let h = self.api();
        let m = (h.ms)(h.ctx);
        let last = self.last_ms.get();
        if m != last {
            if m < last {
                self.wraps.set(self.wraps.get() + 1);
            }
            self.last_ms.set(m);
            self.sub_us.set(0);
        }
        ((u64::from(self.wraps.get()) << 32 | u64::from(m)) * 1000) + u64::from(self.sub_us.get())
    }
}

impl Mem for HostBus {
    fn dev_base(&self) -> u64 {
        let h = self.api();
        (h.dma_addr)(h.ctx, 0)
    }
    fn size(&self) -> usize {
        let h = self.api();
        (h.dma_size)(h.ctx)
    }
    fn r32(&self, off: usize) -> u32 {
        let mut b = [0u8; 4];
        self.read(off, &mut b);
        u32::from_le_bytes(b)
    }
    fn w32(&self, off: usize, v: u32) {
        self.write(off, &v.to_le_bytes());
    }
    fn read(&self, off: usize, out: &mut [u8]) {
        let h = self.api();
        (h.dma_read)(h.ctx, off, out.as_mut_ptr(), out.len())
    }
    fn write(&self, off: usize, data: &[u8]) {
        let h = self.api();
        (h.dma_write)(h.ctx, off, data.as_ptr(), data.len())
    }
}

// ---------------------------------------------------------------- 드라이버 하나 (정적 메모리)
type Drv = Rtl<HostBus, HostBus>;

struct Slot {
    d: UnsafeCell<MaybeUninit<Drv>>,
    live: AtomicBool,
}
// SAFETY: 호스트는 한 번에 한 코어에서만 부른다(부팅 때 메인 → 그 뒤 IO 코어, 겹치지 않음 — drvabi 약속).
unsafe impl Sync for Slot {}

static SLOT: Slot = Slot { d: UnsafeCell::new(MaybeUninit::uninit()), live: AtomicBool::new(false) };
/// `stop` 을 불렀나 (그 뒤 칩·DMA 를 만지지 않는다)
static STOPPED: AtomicBool = AtomicBool::new(false);
/// 호스트 표 (`open` 이 확인해 둔 것 — 패닉 때도 알릴 곳)
pub static HOST: AtomicPtr<HostApi> = AtomicPtr::new(core::ptr::null_mut());

/// 살아 있고 멈추지 않은 드라이버 (`link`·`tx`·`rx`)
fn drv() -> Option<&'static mut Drv> {
    if !SLOT.live.load(Ordering::Acquire) || STOPPED.load(Ordering::Acquire) {
        return None;
    }
    drv_any()
}

/// 살아 있는 드라이버 (멈춘 뒤에도 — `mac`·`stats`)
fn drv_any() -> Option<&'static mut Drv> {
    if !SLOT.live.load(Ordering::Acquire) {
        return None;
    }
    // SAFETY: `live` 면 `start` 가 값을 써 넣었다. 부르는 쪽은 한 번에 하나다(위 Sync 설명).
    Some(unsafe { (*SLOT.d.get()).assume_init_mut() })
}

fn drop_old() {
    if SLOT.live.swap(false, Ordering::AcqRel) {
        // SAFETY: `live` 였으니 값이 있다 (칩은 호스트가 이미 껐다).
        unsafe { (*SLOT.d.get()).assume_init_drop() };
    }
}

/// 초기화 실패 → 호스트에 알리는 번호 (drvabi `LAN_ERR_*`)
pub fn err_code(e: InitError) -> i32 {
    match e {
        InitError::Unsupported | InitError::NoCaps | InitError::Features | InitError::Queue => lan::LAN_ERR_UNSUPPORTED,
        InitError::NoResponse => lan::LAN_ERR_NO_RESPONSE,
        InitError::ResetTimeout => lan::LAN_ERR_RESET_TIMEOUT,
        InitError::UnknownChip8125(_) => lan::LAN_ERR_UNKNOWN_CHIP,
        InitError::BadMac => lan::LAN_ERR_BAD_MAC,
        InitError::MemTooSmall => lan::LAN_ERR_MEM_TOO_SMALL,
        InitError::BadMem => lan::LAN_ERR_BAD_MEM,
        InitError::PhyTimeout => lan::LAN_ERR_PHY_TIMEOUT,
    }
}

extern "efiapi" fn t_open(host: *const HostApi, _usb: *const lan::UsbApi, _files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 주소 (drvabi 약속)
    if !unsafe { host_ok(host) } {
        return -1;
    }
    // SAFETY: 위에서 확인한 호스트 표
    let dma = unsafe { ((*host).dma_size)((*host).ctx) };
    if dma < desc::MEM_BYTES {
        return -3; // DMA 영역이 모자람 (호스트가 `dma_bytes` 만큼 잡아야 함)
    }
    drop_old();
    STOPPED.store(false, Ordering::Release);
    HOST.store(host as *mut HostApi, Ordering::Release);
    0
}

extern "efiapi" fn t_start() -> u64 {
    let h = HOST.load(Ordering::Acquire) as *const HostApi;
    if h.is_null() {
        return pack(DEV_FAILED, lan::LAN_ERR_NOT_OPEN);
    }
    drop_old();
    STOPPED.store(false, Ordering::Release);
    // OpenBSD rge: PCIe 확장 설정 0x70C 의 위쪽 바이트 조정 (nic-pci `uefi::start` 가 하던 일). 확장 설정을 못 읽는 플랫폼(0 또는 전부 1)이면 하지 않는다.
    // SAFETY: 위에서 확인한 호스트 표.
    let api = unsafe { &*h };
    let v = (api.cfg_read)(api.ctx, 0x70C);
    if v != 0 && v != 0xFFFF_FFFF {
        (api.cfg_write)(api.ctx, 0x70C, (v & !0x3F00_0000) | 0x2700_0000);
    }

    match Drv::init(HostBus::new(h), HostBus::new(h), FAMILY) {
        Ok(d) => {
            // SAFETY: 빈 칸에 한 번 써 넣는다 (`drop_old` 로 비웠다).
            unsafe { (*SLOT.d.get()).write(d) };
            SLOT.live.store(true, Ordering::Release);
            pack(DEV_READY, 0)
        }
        Err(Failed { err, .. }) => pack(DEV_FAILED, err_code(err)),
    }
}

extern "efiapi" fn t_mac(out: *mut u8) {
    if out.is_null() {
        return;
    }
    let m = drv_any().map_or([0; 6], |d| d.mac());
    // SAFETY: 호스트가 준 6 바이트 칸.
    unsafe { core::ptr::copy_nonoverlapping(m.as_ptr(), out, 6) };
}

extern "efiapi" fn t_link() -> u64 {
    let Some(d) = drv() else { return 0 };
    let up = d.link();
    let i = d.link_info();
    lan::link_pack(up, i.full_duplex, if up { u32::from(i.mbps) } else { 0 })
}

extern "efiapi" fn t_tx(p: *const u8, len: usize) -> u32 {
    if p.is_null() || len == 0 {
        return 0;
    }
    let Some(d) = drv() else { return 0 };
    // SAFETY: 호스트가 준 `len` 바이트 프레임.
    u32::from(d.tx(unsafe { core::slice::from_raw_parts(p, len) }))
}

extern "efiapi" fn t_rx(p: *mut u8, cap: usize) -> usize {
    if p.is_null() || cap == 0 {
        return 0;
    }
    let Some(d) = drv() else { return 0 };
    // SAFETY: 호스트가 준 `cap` 바이트 칸.
    d.rx(unsafe { core::slice::from_raw_parts_mut(p, cap) })
}

extern "efiapi" fn t_stats(out: *mut LanStats) {
    if out.is_null() {
        return;
    }
    let s = match drv_any() {
        Some(d) => {
            let s = d.stats();
            LanStats {
                rx_ok: s.rx_ok,
                tx_ok: s.tx_ok,
                rx_bad: s.rx_bad,
                tx_full: s.tx_full,
                resets: s.resets,
                link_changes: s.link_changes,
                link_mbps: s.link_mbps,
                link_full: u32::from(s.link_full),
                last_isr: s.last_isr,
                last_reset_why: s.last_reset_why,
                first: s.first,
                dead: u32::from(d.is_dead()),
            }
        }
        None => LanStats::default(),
    };
    // SAFETY: 호스트가 준 `LanStats` 칸.
    unsafe { core::ptr::write(out, s) };
}

extern "efiapi" fn t_stop() {
    if STOPPED.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(d) = drv_any() {
        d.stop();
    }
}

/// 정적 표 감싸개 (`LanApi` 는 포인터를 가져 그대로는 정적 값이 될 수 없다)
#[repr(transparent)]
pub struct Table(pub LanApi);
// SAFETY: 표 안의 포인터는 이미지 안 상수(이름·장치 표)를 가리키고 바뀌지 않는다.
unsafe impl Sync for Table {}

/// 유선랜 함수 표 v1
pub static TABLE: Table = Table(LanApi {
    magic: DRV_MAGIC,
    abi_version: ABI_V1,
    size: core::mem::size_of::<LanApi>() as u32,
    class: CLASS_LAN,
    drv_version: DRV_VERSION,
    _pad: 0,
    name: NAME.as_ptr(),
    name_len: NAME.len(),
    ids: IDS.as_ptr(),
    ids_len: IDS.len(),
    bar: BAR_FIRST_MEM,       // 내장 드라이버와 같은 고르기: 처음 나오는 메모리 BAR
    dma_below_4g: 1,
    bar_uc_bytes: 0x2000,
    dma_bytes: desc::MEM_BYTES as u64,
    bus: LAN_BUS_PCI,
    _bus_pad: 0,
    open: t_open,
    start: t_start,
    mac: t_mac,
    link: t_link,
    tx: t_tx,
    rx: t_rx,
    stats: t_stats,
    stop: t_stop,
    reserved: [0; 16],
});

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    &TABLE.0 as *const LanApi as usize
}

/// 호스트 시험용: 상태를 처음으로
#[cfg(test)]
pub fn reset_for_test() {
    drop_old();
    STOPPED.store(false, Ordering::Release);
    HOST.store(core::ptr::null_mut(), Ordering::Release);
}

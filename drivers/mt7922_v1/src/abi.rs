// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 함수 표([`drvabi::HostApi`])로 칩 버스를 만들고, 드라이버 함수 표([`drvabi::DrvApi`])를 내준다.
//!
//! - [`HostBus`]: `rtw_io::Bus` 를 호스트 함수로 — 레지스터·DMA·시계·기록 한 번이 호스트 함수 한 번이다(순서·값을 바꾸지 않는다).
//! - [`TABLE`]: 드라이버 함수 표 v1. 드라이버 상태(`Mt7921`)는 이 파일 하나에 하나(정적 메모리, 할당자 없음).
//! - 호스트는 부팅 때 메인 코어에서 `open`·`start` 를 부르고, 그 뒤 IO 코어가 나머지를 부른다(겹쳐 부르지 않는다).
//! - 자료 파일(BLOCK.INI `Data=` 순서): 0 = 패치 펌웨어, 1 = RAM 펌웨어, 2 = 사용 허락 글(드라이버는 안 읽음).
//! - BAR·UC·DMA 값은 붙박이 길(`io-boot` `wifisvc::start` 의 MediaTek 갈래)과 같다: BAR0, 앞 1 MiB UC, DMA 2 MiB(4 GiB 아래).

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use drvabi::{
    ABI_V1, AS_DONE, AS_FAILED, AS_IDLE, AS_WORKING, ApC, DEV_FAILED, DEV_OFF, DEV_READY, DEV_STARTING, DRV_MAGIC, DrvApi, DrvFiles, HOST_MAGIC, HostApi, KeyC,
    LS_ASSOCIATING, LS_CONNECTED, LS_FAILED, LS_HANDSHAKE, LS_NOTFOUND, LS_SCANNING, PciId, pack, unpack,
};

use crate::dev::{AssocState, DevState, KeyInfo, LinkState, LogSink, WifiDev};
use crate::dot11::Ap;
use crate::mt7921::{CHIPS, Chip, DMA_NEED, Files, Kind, Mt7921};

// ---------------------------------------------------------------- 이 블록의 칩 (칩마다 다른 곳은 여기뿐)
/// 이 블록의 판 (`MT7922_v1`)
pub const DRV_VERSION: u32 = 1;
/// 칩 표(`mt7921::CHIPS`)에서 이 블록이 쓰는 줄
pub const CHIP_ROW: usize = 0;
/// 그 줄의 칩 갈래 (시험이 표와 맞는지 본다)
pub const KIND: Kind = Kind::Mt7922;
/// 칩 이름 (붙박이 칩 표의 `label` 과 같은 글)
pub const NAME: &str = "MediaTek MT7922 (Wi-Fi)";
/// 맡는 장치 (칩 표 줄의 `devices` 와 같다)
pub static IDS: [PciId; 2] = [PciId { vendor: 0x14C3, device: 0x0616 }, PciId { vendor: 0x14C3, device: 0x7922 }];
// ----------------------------------------------------------------

fn chip() -> &'static Chip {
    &CHIPS[CHIP_ROW]
}

/// 호스트 함수로 만든 칩 버스
pub struct HostBus {
    h: *const HostApi,
}

impl HostBus {
    /// `h` 는 프로그램 끝까지 살아 있는 v1 이상 호스트 표여야 한다 ([`host_ok`] 로 확인한 것)
    pub fn new(h: *const HostApi) -> Self {
        Self { h }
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

impl LogSink for HostBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        let mut l = Line { b: [0; 200], n: 0 };
        let _ = core::fmt::Write::write_fmt(&mut l, a);
        let h = self.api();
        (h.log)(h.ctx, l.b.as_ptr(), l.n);
    }
}

/// 기록 한 줄을 모으는 칸 (넘치면 자른다)
struct Line {
    b: [u8; 200],
    n: usize,
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

impl crate::rtw_io::Bus for HostBus {
    #[inline]
    fn r8(&mut self, off: u32) -> u8 {
        let h = self.api();
        (h.r8)(h.ctx, off)
    }
    #[inline]
    fn r16(&mut self, off: u32) -> u16 {
        let h = self.api();
        (h.r16)(h.ctx, off)
    }
    #[inline]
    fn r32(&mut self, off: u32) -> u32 {
        let h = self.api();
        (h.r32)(h.ctx, off)
    }
    #[inline]
    fn w8(&mut self, off: u32, v: u8) {
        let h = self.api();
        (h.w8)(h.ctx, off, v)
    }
    #[inline]
    fn w16(&mut self, off: u32, v: u16) {
        let h = self.api();
        (h.w16)(h.ctx, off, v)
    }
    #[inline]
    fn w32(&mut self, off: u32, v: u32) {
        let h = self.api();
        (h.w32)(h.ctx, off, v)
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        let h = self.api();
        (h.dma_read)(h.ctx, off, out.as_mut_ptr(), out.len())
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        let h = self.api();
        (h.dma_write)(h.ctx, off, data.as_ptr(), data.len())
    }
    fn dma_addr(&self, off: usize) -> u32 {
        let h = self.api();
        (h.dma_addr)(h.ctx, off) as u32
    }
    fn dma_size(&self) -> usize {
        let h = self.api();
        (h.dma_size)(h.ctx)
    }
    fn ms(&mut self) -> u32 {
        let h = self.api();
        (h.ms)(h.ctx)
    }
    fn delay_us(&mut self, us: u32) {
        let h = self.api();
        (h.delay_us)(h.ctx, us)
    }
    fn fence(&mut self) {
        let h = self.api();
        (h.fence)(h.ctx)
    }
}

// ---------------------------------------------------------------- 드라이버 하나 (정적 메모리)
struct Slot {
    d: UnsafeCell<MaybeUninit<Mt7921<'static, HostBus>>>,
    live: AtomicBool,
}
// SAFETY: 호스트는 한 번에 한 코어에서만 부른다(부팅 때 메인 → 그 뒤 IO 코어, 겹치지 않음 — drvabi 약속).
unsafe impl Sync for Slot {}

static SLOT: Slot = Slot { d: UnsafeCell::new(MaybeUninit::uninit()), live: AtomicBool::new(false) };
/// 패닉 때 알릴 호스트 표
pub static HOST: AtomicPtr<HostApi> = AtomicPtr::new(core::ptr::null_mut());

fn drv() -> Option<&'static mut Mt7921<'static, HostBus>> {
    if !SLOT.live.load(Ordering::Acquire) {
        return None;
    }
    // SAFETY: `live` 면 `open` 이 값을 써 넣었다. 부르는 쪽은 한 번에 하나다(위 Sync 설명).
    Some(unsafe { (*SLOT.d.get()).assume_init_mut() })
}

fn file(f: &DrvFiles, i: usize) -> &'static [u8] {
    if i >= f.count as usize || i >= f.files.len() {
        return &[];
    }
    let r = f.files[i];
    if r.ptr.is_null() || r.len == 0 {
        return &[];
    }
    // SAFETY: 호스트는 자료 파일을 프로그램 끝까지 풀지 않는다(drvabi 약속) — 주소·길이 그대로.
    unsafe { core::slice::from_raw_parts(r.ptr, r.len) }
}

extern "efiapi" fn t_open(host: *const HostApi, files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 주소 (drvabi 약속)
    if !unsafe { host_ok(host) } || files.is_null() {
        return -1;
    }
    HOST.store(host as *mut HostApi, Ordering::Release);
    // SAFETY: 널이 아닌 자료 묶음 (호스트가 끝까지 둔다).
    let f = unsafe { &*files };
    let (patch, ram) = (file(f, 0), file(f, 1));
    if patch.is_empty() || ram.is_empty() {
        return -2; // 펌웨어가 없음 (붙박이 길은 이때 칩을 켜지 않는다)
    }
    let bus = HostBus::new(host);
    if (bus.api().dma_size)(bus.api().ctx) < DMA_NEED {
        return -3; // DMA 영역이 모자람 (호스트가 `dma_bytes` 만큼 잡아야 함)
    }
    if SLOT.live.swap(false, Ordering::AcqRel) {
        // 다시 연다: 앞 값을 치운다 (칩은 호스트가 이미 껐다)
        // SAFETY: `live` 였으니 값이 있다.
        unsafe { (*SLOT.d.get()).assume_init_drop() };
    }
    // SAFETY: 빈 칸에 한 번 써 넣는다.
    unsafe { (*SLOT.d.get()).write(Mt7921::new(bus, Files { patch, ram }, chip())) };
    SLOT.live.store(true, Ordering::Release);
    0
}

/// 이 드라이버에는 선택 사항이 없다 (붙박이 mt7921 도 없음)
extern "efiapi" fn t_set_opt(_id: u32, _val: u32) -> u32 {
    0
}

extern "efiapi" fn t_begin() {
    if let Some(d) = drv() {
        d.begin();
    }
}

fn dev_pack(s: DevState) -> u64 {
    match s {
        DevState::Off => pack(DEV_OFF, 0),
        DevState::Starting => pack(DEV_STARTING, 0),
        DevState::Ready => pack(DEV_READY, 0),
        DevState::Failed(c) => pack(DEV_FAILED, c),
    }
}

extern "efiapi" fn t_start() -> u64 {
    match drv() {
        Some(d) => dev_pack(d.start()),
        None => pack(DEV_FAILED, 0),
    }
}

extern "efiapi" fn t_power_off() {
    if let Some(d) = drv() {
        d.power_off();
    }
}

extern "efiapi" fn t_poll(now: u32) {
    if let Some(d) = drv() {
        d.poll(now);
    }
}

extern "efiapi" fn t_state() -> u64 {
    drv().map_or(pack(DEV_OFF, 0), |d| dev_pack(d.state()))
}

extern "efiapi" fn t_mac(out: *mut u8) {
    if out.is_null() {
        return;
    }
    let m = drv().map_or([0; 6], |d| d.mac());
    // SAFETY: 호스트가 준 6 바이트 칸.
    unsafe { core::ptr::copy_nonoverlapping(m.as_ptr(), out, 6) };
}

extern "efiapi" fn t_scan_start() -> u32 {
    drv().is_some_and(|d| d.scan_start()) as u32
}

extern "efiapi" fn t_scanning() -> u32 {
    drv().is_some_and(|d| d.scanning()) as u32
}

extern "efiapi" fn t_ap_count() -> u32 {
    drv().map_or(0, |d| d.aps().len() as u32)
}

/// 이 블록의 `Ap` → 약속 모양
pub fn ap_to_c(a: &Ap) -> ApC {
    ApC { ssid: a.ssid, ssid_len: a.ssid_len, bssid: a.bssid, chan: a.chan, freq: a.freq, rssi: a.rssi, cap: a.cap, sec: a.sec, rsn_len: a.rsn_len, rsn: a.rsn }
}

/// 약속 모양 → 이 블록의 `Ap` (길이는 칸 크기로 자른다)
pub fn ap_from_c(c: &ApC) -> Ap {
    Ap { ssid: c.ssid, ssid_len: c.ssid_len.min(32), bssid: c.bssid, chan: c.chan, freq: c.freq, rssi: c.rssi, sec: c.sec, cap: c.cap, rsn: c.rsn, rsn_len: c.rsn_len.min(48) }
}

extern "efiapi" fn t_ap_get(i: u32, out: *mut ApC) -> u32 {
    let Some(d) = drv() else { return 0 };
    let Some(a) = d.aps().get(i as usize) else { return 0 };
    if out.is_null() {
        return 0;
    }
    // SAFETY: 호스트가 준 칸 하나.
    unsafe { out.write(ap_to_c(a)) };
    1
}

extern "efiapi" fn t_assoc_start(ap: *const ApC, ssid: *const u8, len: usize) -> u32 {
    let Some(d) = drv() else { return 0 };
    if ap.is_null() || (ssid.is_null() && len > 0) || len > 32 {
        return 0;
    }
    // SAFETY: 호스트가 준 공유기 한 칸과 `len` 바이트 SSID.
    let (a, s) = unsafe { (ap_from_c(&*ap), if len == 0 { &[][..] } else { core::slice::from_raw_parts(ssid, len) }) };
    d.assoc_start(&a, s) as u32
}

extern "efiapi" fn t_assoc_state() -> u64 {
    match drv().map(|d| d.assoc_state()) {
        None | Some(AssocState::Idle) => pack(AS_IDLE, 0),
        Some(AssocState::Working) => pack(AS_WORKING, 0),
        Some(AssocState::Done) => pack(AS_DONE, 0),
        Some(AssocState::Failed(c)) => pack(AS_FAILED, c),
    }
}

extern "efiapi" fn t_install_key(k: *const KeyC) -> u32 {
    let Some(d) = drv() else { return 0 };
    if k.is_null() {
        return 0;
    }
    // SAFETY: 호스트가 준 키 한 칸.
    let k = unsafe { &*k };
    d.install_key(&KeyInfo { pairwise: k.pairwise != 0, idx: k.idx, key: k.key, len: k.len, peer: k.peer, cipher_ccmp: k.cipher_ccmp != 0 }) as u32
}

extern "efiapi" fn t_port_open(open: u32) {
    if let Some(d) = drv() {
        d.port_open(open != 0);
    }
}

extern "efiapi" fn t_disassoc() {
    if let Some(d) = drv() {
        d.disassoc();
    }
}

extern "efiapi" fn t_tx_eth(p: *const u8, len: usize) -> u32 {
    let Some(d) = drv() else { return 0 };
    if p.is_null() {
        return 0;
    }
    // SAFETY: 호스트가 준 `len` 바이트.
    d.tx_eth(unsafe { core::slice::from_raw_parts(p, len) }) as u32
}

extern "efiapi" fn t_rx_eth(p: *mut u8, cap: usize) -> usize {
    let Some(d) = drv() else { return 0 };
    if p.is_null() {
        return 0;
    }
    // SAFETY: 호스트가 준 `cap` 바이트 칸.
    d.rx_eth(unsafe { core::slice::from_raw_parts_mut(p, cap) })
}

extern "efiapi" fn t_link_lost() -> u32 {
    drv().is_some_and(|d| d.link_lost()) as u32
}

extern "efiapi" fn t_link_note(st: u64, ap: *const ApC) {
    let Some(d) = drv() else { return };
    let (k, c) = unpack(st);
    let s = match k {
        LS_SCANNING => LinkState::Scanning,
        LS_ASSOCIATING => LinkState::Associating,
        LS_HANDSHAKE => LinkState::Handshake,
        LS_CONNECTED => LinkState::Connected,
        LS_NOTFOUND => LinkState::NotFound,
        LS_FAILED => LinkState::Failed(c),
        _ => LinkState::Idle, // LS_IDLE·모르는 값
    };
    // SAFETY: 널이 아니면 호스트가 준 공유기 한 칸.
    let a = if ap.is_null() { Ap::EMPTY } else { ap_from_c(unsafe { &*ap }) };
    d.link_note(s, &a);
}

/// 정적 표 감싸개 (`DrvApi` 는 포인터를 가져 그대로는 정적 값이 될 수 없다)
#[repr(transparent)]
pub struct Table(pub DrvApi);
// SAFETY: 표 안의 포인터는 이미지 안 상수(이름·장치 표)를 가리키고 바뀌지 않는다.
unsafe impl Sync for Table {}

/// 드라이버 함수 표 v1
pub static TABLE: Table = Table(DrvApi {
    magic: DRV_MAGIC,
    abi_version: ABI_V1,
    size: core::mem::size_of::<DrvApi>() as u32,
    class: drvabi::CLASS_WIFI,
    drv_version: DRV_VERSION,
    _pad: 0,
    name: NAME.as_ptr(),
    name_len: NAME.len(),
    ids: IDS.as_ptr(),
    ids_len: IDS.len(),
    bar: 0,                  // MediaTek: 레지스터는 BAR0 (붙박이 길과 같음)
    dma_below_4g: 1,         // 붙박이 길도 4 GiB 위 DMA 는 거절한다 (서술자 주소 32 비트)
    bar_uc_bytes: 0x10_0000, // 붙박이 길의 `set_mem_type(.., 0x10_0000, UC)` (MediaTek 갈래)
    dma_bytes: 512 * 4096,   // 붙박이 길의 `DMA_PAGES` (2 MiB — 드라이버가 쓰는 것은 앞 `DMA_NEED` 512 KiB)
    open: t_open,
    set_opt: t_set_opt,
    begin: t_begin,
    start: t_start,
    power_off: t_power_off,
    poll: t_poll,
    state: t_state,
    mac: t_mac,
    scan_start: t_scan_start,
    scanning: t_scanning,
    ap_count: t_ap_count,
    ap_get: t_ap_get,
    assoc_start: t_assoc_start,
    assoc_state: t_assoc_state,
    install_key: t_install_key,
    port_open: t_port_open,
    disassoc: t_disassoc,
    tx_eth: t_tx_eth,
    rx_eth: t_rx_eth,
    link_lost: t_link_lost,
    link_note: t_link_note,
    reserved: [0; 16],
});

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    &TABLE.0 as *const DrvApi as usize
}

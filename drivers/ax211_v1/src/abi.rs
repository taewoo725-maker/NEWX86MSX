// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 함수 표([`drvabi::HostApi`])로 칩 버스를 만들고, 드라이버 함수 표([`drvabi::DrvApi`])를 내준다.
//!
//! - [`HostBus`]: `rtw_io::Bus` 를 호스트 함수로 — 레지스터·DMA·시계·기록 한 번이 호스트 함수 한 번이다(순서·값을 바꾸지 않는다).
//! - [`TABLE`]: 드라이버 함수 표 v1. 드라이버 상태(`Iwl`)는 이 파일 하나에 하나(정적 메모리, 할당자 없음).
//! - 호스트는 부팅 때 메인 코어에서 `open`·`start` 를 부르고, 그 뒤 IO 코어가 나머지를 부른다(겹쳐 부르지 않는다).
//! - 칩 표 줄 고르기: `open` 때 PCI 설정 공간 0 번(제조사·장치 번호)을 읽어 [`IDS`] 안의 번호면 그 줄(`iwl::find_chip`)을 쓴다.
//!   펌웨어 파일은 칩 표의 이름(`DRV\IWLWIFI\…`)의 끝 이름을 [`DATA`](BLOCK.INI `Data=` 순서)에서 찾아 같은 칸에 넣는다 — 없는 칸은 빈 조각
//!   (붙박이와 같다: 칩이 HW_REV·RF 번호로 고른 칸이 비면 `IWL.fw res=fail why=missing` 으로 켜기 실패 → 호스트가 붙박이로).

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use drvabi::{
    ABI_V1, AS_DONE, AS_FAILED, AS_IDLE, AS_WORKING, ApC, DEV_FAILED, DEV_OFF, DEV_READY, DEV_STARTING, DRV_MAGIC, DrvApi, DrvFiles, HOST_MAGIC, HostApi, KeyC,
    LS_ASSOCIATING, LS_CONNECTED, LS_FAILED, LS_HANDSHAKE, LS_NOTFOUND, LS_SCANNING, PciId, pack, unpack,
};

use crate::dev::{AssocState, DevState, KeyInfo, LinkState, LogSink, WifiDev};
use crate::dnote;
use crate::dot11::Ap;
use crate::iwl::{self, Chip, DMA_NEED, Files, Iwl};

/// 이 블록의 판 (`AX211_v1`)
pub const DRV_VERSION: u32 = 1;
/// 칩 이름 (붙박이 칩 표의 `label` 과 같은 글)
pub const NAME: &str = "Intel Wi-Fi 6E AX211 (Wi-Fi)";
/// 맡는 장치 (block.psd1 `Ids=` 와 같은 순서 — 시험이 확인)
pub static IDS: [PciId; 7] = [PciId { vendor: 0x8086, device: 0x7AF0 }, PciId { vendor: 0x8086, device: 0x7F70 }, PciId { vendor: 0x8086, device: 0x51F0 }, PciId { vendor: 0x8086, device: 0x54F0 }, PciId { vendor: 0x8086, device: 0x7A70 }, PciId { vendor: 0x8086, device: 0x51F1 }, PciId { vendor: 0x8086, device: 0x7E40 }];
/// 자료 파일 이름 (block.psd1 `Data=` = BLOCK.INI `Data=` 순서 — 시험이 확인). 펌웨어 폴더 `펌웨어\IWLWIFI\` 의 파일
pub const DATA: [&str; 5] = ["iwlwifi-so-a0-gf-a0-89.ucode", "iwlwifi-so-a0-gf-a0.pnvm", "iwlwifi-ma-b0-gf-a0-89.ucode", "iwlwifi-ma-b0-gf-a0.pnvm", "LICENCE.iwlwifi_firmware.txt"];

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
    d: UnsafeCell<MaybeUninit<Iwl<'static, HostBus>>>,
    live: AtomicBool,
}
// SAFETY: 호스트는 한 번에 한 코어에서만 부른다(부팅 때 메인 → 그 뒤 IO 코어, 겹치지 않음 — drvabi 약속).
unsafe impl Sync for Slot {}

static SLOT: Slot = Slot { d: UnsafeCell::new(MaybeUninit::uninit()), live: AtomicBool::new(false) };
/// 패닉 때 알릴 호스트 표
pub static HOST: AtomicPtr<HostApi> = AtomicPtr::new(core::ptr::null_mut());

fn drv() -> Option<&'static mut Iwl<'static, HostBus>> {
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

/// 이 블록이 맡는 장치의 칩 표 줄 (`IDS` 밖이면 없음)
pub fn chip_for(vendor: u16, device: u16) -> Option<&'static Chip> {
    if !IDS.contains(&PciId { vendor, device }) {
        return None;
    }
    iwl::find_chip(vendor, device)
}

/// 칩 표 파일 이름(`DRV\IWLWIFI\이름`) → `Data=` 의 몇 번째 (없으면 `None`)
pub fn data_index(path: &str) -> Option<usize> {
    if path.is_empty() {
        return None;
    }
    let base = path.rsplit('\\').next().unwrap_or(path);
    DATA.iter().position(|d| d.eq_ignore_ascii_case(base))
}

/// 칩 표 줄의 펌웨어·PNVM 칸에 자료 파일을 넣는다 (붙박이에서 셸이 USB 에서 읽어 `set_iwl_files` 로 주던 것과 같은 칸)
pub fn files_for(chip: &Chip, f: &DrvFiles) -> Files<'static> {
    let get = |p: &str| data_index(p).map_or(&[][..], |i| file(f, i));
    Files {
        fw: [get(chip.fw_files[0]), get(chip.fw_files[1]), get(chip.fw_files[2])],
        pnvm: [get(chip.pnvm_files[0]), get(chip.pnvm_files[1]), get(chip.pnvm_files[2])],
    }
}

extern "efiapi" fn t_open(host: *const HostApi, files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 주소 (drvabi 약속)
    if !unsafe { host_ok(host) } || files.is_null() {
        return -1;
    }
    HOST.store(host as *mut HostApi, Ordering::Release);
    // SAFETY: 널이 아닌 자료 묶음 (호스트가 끝까지 둔다).
    let f = unsafe { &*files };
    #[cfg_attr(not(feature = "diag"), allow(unused_mut))] // 단계 기록(`dnote`)만 빌려 쓴다
    let mut bus = HostBus::new(host);
    if (bus.api().dma_size)(bus.api().ctx) < DMA_NEED {
        return -3; // DMA 영역이 모자람 (호스트가 `dma_bytes` 만큼 잡아야 함)
    }
    // 어느 장치인가: PCI 설정 공간 0 번 (켜는 동안은 호스트가 읽어 준다 — drvabi 약속). 못 읽었고 맡는 번호가 하나뿐이면 그것
    let id = (bus.api().cfg_read)(bus.api().ctx, 0);
    let (v, d) = (id as u16, (id >> 16) as u16);
    let chip = match chip_for(v, d) {
        Some(c) => c,
        None if IDS.len() == 1 && (v == 0 || v == 0xFFFF) => match chip_for(IDS[0].vendor, IDS[0].device) {
            Some(c) => c,
            None => return -2,
        },
        None => {
            dnote!(bus, "IWLBLK.open res=fail why=device dev={:04x}:{:04x}", v, d);
            return -2; // 이 블록이 맡지 않는 장치 → 호스트가 다음 후보·붙박이로
        }
    };
    let fl = files_for(chip, f);
    dnote!(
        bus,
        "IWLBLK.open res=ok dev={:04x}:{:04x} chip=\"{}\" data={} fw={}/{}/{} pnvm={}/{}/{}",
        v,
        d,
        chip.name,
        f.count,
        fl.fw[0].len(),
        fl.fw[1].len(),
        fl.fw[2].len(),
        fl.pnvm[0].len(),
        fl.pnvm[1].len(),
        fl.pnvm[2].len()
    );
    if SLOT.live.swap(false, Ordering::AcqRel) {
        // 다시 연다: 앞 값을 치운다 (칩은 호스트가 이미 껐다)
        // SAFETY: `live` 였으니 값이 있다.
        unsafe { (*SLOT.d.get()).assume_init_drop() };
    }
    // SAFETY: 빈 칸에 한 번 써 넣는다.
    unsafe { (*SLOT.d.get()).write(Iwl::new(bus, fl, chip)) };
    SLOT.live.store(true, Ordering::Release);
    0
}

/// 선택 사항: 인텔 드라이버는 없다 (모르는 번호 = 0)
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

/// 약속 모양 → 이 블록의 `Ap`
pub fn ap_from_c(c: &ApC) -> Ap {
    Ap { ssid: c.ssid, ssid_len: c.ssid_len, bssid: c.bssid, chan: c.chan, freq: c.freq, rssi: c.rssi, sec: c.sec, cap: c.cap, rsn: c.rsn, rsn_len: c.rsn_len }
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
    bar: 0,                     // 인텔: 레지스터는 BAR0 — 4cb55aba `wifisvc` 와 같음
    dma_below_4g: 1,            // 드라이버가 32비트 장치 주소를 씀 (붙박이도 4 GiB 위면 거절)
    bar_uc_bytes: 0x4000,       // 4cb55aba 의 `set_mem_type(.., 0x4000, UC)` (인텔 2세대·3세대)
    dma_bytes: DMA_NEED as u64, // 4 MiB (`iwl::DMA_NEED`, 붙박이 `DMA_PAGES_IWL` 과 같음)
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

// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선랜(QCA9377/QCA6174 = `wifi` 크레이트의 ath10k 드라이버, RTL8822CE·RTL8821CE·RTL8822BE·RTL8723DE = rtw 드라이버, MediaTek MT7922·MT7921·MT7902 = mt7921 드라이버, 인텔 AX200·AX201·AX210·AX211 = iwl 드라이버, 인텔 AC 3165·7265D = iwl7 드라이버)을 UEFI 에 붙인다 (3차 W1).
//!
//! 순서: 메인 코어가 `start_mode` 에서 PCI 장치를 찾아 넘겨받고(펌웨어 드라이버 떼기) → BAR0 를 UC 로 → DMA 영역(2 MiB) → 칩을 켠다(리셋·펌웨어·HTC·WMI, 몇 초 — 9.0.23 도 같은 시점에 메인 코어에서
//! 멈춰서 했다) → 성공하면 IO 코어가 `WifiRt::step` 으로 스캔·접속·데이터를 기다리지 않고 진행한다. 실패하면 칩을 끄고(깨우기 해제) 잡은 것을 풀고 펌웨어에 돌려준다 — 에뮬은 계속한다.
//! IP 스택은 USB·PCI 유선과 같은 `net::Net` 이고, 랜카드 자리에 [`WifiRt`](`net::Nic`)가 들어간다(무선이 켜져 있으면 유선은 쓰지 않는다 — 9.0.23 처럼 한쪽만 켠다).
//! 펌웨어 호출(PCI 설정 공간)은 켜는 동안(메인 코어)만 하고, 그 뒤 IO 코어는 MMIO·DMA 메모리·포트만 만진다.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use hal::BspToken;
use hal::mmio::Mmio;
use hal::uefi::bus::{DmaBuf, PciDev};
use wifi::ath10k::{Ath10k, Bus, Files};
use wifi::auto::{BootJoin, FastAp, FastRes, Plan};
use wifi::dev::{AssocState, DevState, KeyInfo, LinkState, LogSink, WifiDev, WifiLink};
use wifi::dot11::{Ap, ApList};
use wifi::iwl::{self, Iwl};
use wifi::iwl7::{self, Iwl7};
use wifi::mt7921::{self, Mt7921};
use wifi::rtw::{self, Rtw};

/// 무선을 켤 때 쓰는 파일 (USB 의 `DRV\ATH10K\firmware-6.bin`·`board-2.bin`을 부팅 전에 읽어 둔 것)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WifiSetup {
    pub fw: &'static [u8],
    pub board2: &'static [u8],
}

/// DMA 영역 쪽 수 (9.0.23 `512u * 4096u`)
const DMA_PAGES: usize = 512;
/// 인텔 칩만 4 MiB (펌웨어 77 조각 합 1.45 MB 를 DMA 에 그대로 둔다 — `wifi::iwl::DMA_NEED`)
const DMA_PAGES_IWL: usize = iwl::DMA_NEED / 4096;
/// ath10k 가 알아보는 장치 번호 (QCA9377·QCA6174 …)
const DEVICES: [u16; 5] = [0x0042, 0x003E, 0x0040, 0x0041, 0x0046];

/// Realtek 칩 표 (`wifi::rtw::CHIPS`) — 셸이 이 표의 파일 이름으로 USB 에서 읽어 건넨다
pub use wifi::rtw::CHIPS as RTW_CHIPS;
/// 칩 표 줄마다 [펌웨어 주소, 길이, PHY 표 주소, 길이] — 부팅 전에 읽어 둔 것. 비어 있으면 그 칩은 안 켠다.
static RTW_FILES: [[AtomicUsize; 4]; RTW_CHIPS.len()] = [const { [const { AtomicUsize::new(0) }; 4] }; RTW_CHIPS.len()];

/// 칩 표 `idx` 줄의 파일을 건넨다 (`start` 보다 먼저, 메인 코어에서). 둘 다 `'static`(프로그램 끝까지 안 풀리는 메모리)이어야 한다.
pub fn set_rtw_files(idx: usize, fw: &'static [u8], phy: &'static [u8]) {
    let Some(f) = RTW_FILES.get(idx) else { return };
    f[0].store(fw.as_ptr() as usize, Ordering::Relaxed);
    f[1].store(fw.len(), Ordering::Relaxed);
    f[2].store(phy.as_ptr() as usize, Ordering::Relaxed);
    f[3].store(phy.len(), Ordering::Relaxed);
}

fn rtw_slice(ptr: &AtomicUsize, len: &AtomicUsize) -> &'static [u8] {
    let (p, n) = (ptr.load(Ordering::Relaxed), len.load(Ordering::Relaxed));
    if p == 0 || n == 0 {
        return &[];
    }
    // SAFETY: `set_rtw_files` 가 건넨 `'static` 조각의 주소·길이 그대로다(둘을 같이 쓰고, 메인 코어가 `start` 전에 한 번만 건넨다).
    unsafe { core::slice::from_raw_parts(p as *const u8, n) }
}

/// MediaTek 칩 표 (`wifi::mt7921::CHIPS`) — 셸이 이 표의 파일 이름으로 USB 에서 읽어 건넨다
pub use wifi::mt7921::CHIPS as MT_CHIPS;
/// 칩 표 줄마다 [패치 주소, 길이, RAM 주소, 길이] — 부팅 전에 읽어 둔 것. 비어 있으면 그 칩은 안 켠다.
static MT_FILES: [[AtomicUsize; 4]; MT_CHIPS.len()] = [const { [const { AtomicUsize::new(0) }; 4] }; MT_CHIPS.len()];

/// MediaTek 칩 표 `idx` 줄의 파일을 건넨다 (`start` 보다 먼저, 메인 코어에서). 둘 다 `'static` 이어야 한다.
pub fn set_mt_files(idx: usize, patch: &'static [u8], ram: &'static [u8]) {
    let Some(f) = MT_FILES.get(idx) else { return };
    f[0].store(patch.as_ptr() as usize, Ordering::Relaxed);
    f[1].store(patch.len(), Ordering::Relaxed);
    f[2].store(ram.as_ptr() as usize, Ordering::Relaxed);
    f[3].store(ram.len(), Ordering::Relaxed);
}

/// 인텔 칩 표 (`wifi::iwl::CHIPS`) — 셸이 줄마다 `fw_files`·`pnvm_files` 의 파일들을 USB 에서 읽어 건넨다
pub use wifi::iwl::CHIPS as IWL_CHIPS;
/// 인텔 칩 표 한 줄 (셸이 파일 이름을 읽는 데)
pub use wifi::iwl::Chip as IwlChip;
/// 칩 표 줄마다 파일 6 개(펌웨어 3 + PNVM 3)의 [주소, 길이] — 없는 파일은 0. 칩이 HW_REV·RF 번호로 그중 한 칸을 고른다.
static IWL_FILES: [[AtomicUsize; 12]; IWL_CHIPS.len()] = [const { [const { AtomicUsize::new(0) }; 12] }; IWL_CHIPS.len()];

/// 인텔 칩 표 `idx` 줄의 `file` 번째 파일을 건넨다 (0~2 = `fw_files`, 3~5 = `pnvm_files` 순서; `start` 보다 먼저, 메인 코어에서). `'static` 이어야 한다.
pub fn set_iwl_files(idx: usize, file: usize, data: &'static [u8]) {
    let Some(f) = IWL_FILES.get(idx) else { return };
    if file >= 6 {
        return;
    }
    f[file * 2].store(data.as_ptr() as usize, Ordering::Relaxed);
    f[file * 2 + 1].store(data.len(), Ordering::Relaxed);
}

/// 이 PC 에 있는 무선 칩 (부팅 때 셸이 그 칩의 파일만 읽게): 칩 표마다 있는 줄 표시(비트 = 표 번호)
#[derive(Clone, Copy, Default)]
pub struct WifiPresent {
    pub rtw: u32,
    pub mt: u32,
    pub iwl: u32,
    pub qca: bool,
    /// 그 Qualcomm 장치의 PCI 번호 (003E·0041 이면 셸이 `ATH10K_QCA6174` 펌웨어 폴더를 먼저 읽는다)
    pub qca_dev: u16,
    /// 무선 장치 (아는 칩 먼저 — `start` 가 고르는 차례와 같음, 없으면 PCI 분류 02:80 인 첫 장치)
    pub dev: Option<PciDev>,
}

/// PCI 목록에서 무선 칩을 찾는다 (메인 코어, 부팅 때)
pub fn wifi_present(pcis: &[Option<PciDev>]) -> WifiPresent {
    let mut w = WifiPresent::default();
    let mut first: [Option<PciDev>; 4] = [None; 4];
    for p in pcis.iter().flatten() {
        if let Some(i) = RTW_CHIPS.iter().position(|c| wifi::rtw::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c))) {
            w.rtw |= 1 << i;
            first[0].get_or_insert(*p);
        }
        if let Some(i) = MT_CHIPS.iter().position(|c| mt7921::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c))) {
            w.mt |= 1 << i;
            first[1].get_or_insert(*p);
        }
        if let Some(i) = IWL_CHIPS.iter().position(|c| iwl::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c))) {
            w.iwl |= 1 << i;
            first[2].get_or_insert(*p);
        }
        if p.vendor == 0x168C && DEVICES.contains(&p.device) {
            w.qca = true;
            if w.qca_dev == 0 {
                w.qca_dev = p.device;
            }
            first[3].get_or_insert(*p);
        }
    }
    w.dev = first.iter().flatten().next().copied().or_else(|| pcis.iter().flatten().find(|p| p.class.0 == 0x02 && p.class.1 == 0x80).copied());
    w
}

/// 무선 장치인가 (아는 칩 표에 있거나 PCI 분류 02:80 = 그 밖의 네트워크 = 거의 모두 무선랜)
pub fn is_wifi_dev(p: &PciDev) -> bool {
    wifi::rtw::find_chip(p.vendor, p.device).is_some()
        || mt7921::find_chip(p.vendor, p.device).is_some()
        || iwl::find_chip(p.vendor, p.device).is_some()
        || (p.vendor == 0x168C && DEVICES.contains(&p.device))
        || (p.class.0 == 0x02 && p.class.1 == 0x80)
}

/// 이 PC 의 무선 카드 모두 (`out` 에 채운 수). 첫째 = 지금까지 쓰던 카드(`wifi_present` 의 `dev` — 기본 카드), 나머지는 PCI 차례.
/// 카드가 둘 이상이면 셸이 하나를 골라 [`set_wifi_card`] 로 알린다 — 고른 카드만 켜고 나머지는 손대지 않는다.
pub fn wifi_cards(pcis: &[Option<PciDev>], out: &mut [Option<PciDev>]) -> usize {
    let mut n = 0;
    let first = wifi_present(pcis).dev;
    for p in first.iter().chain(pcis.iter().flatten().filter(|p| is_wifi_dev(p) && first.is_none_or(|f| pack(&f) != pack(p)))) {
        if n == out.len() {
            break;
        }
        out[n] = Some(*p);
        n += 1;
    }
    n
}

/// 카드 이름 (짧게: `RTL8822CE`·`MT7922`·`AX210`·`AC 3165`·`QCA9377`). 모르는 칩은 빈 글 (셸이 번호로 적음)
pub fn wifi_card_name(vendor: u16, device: u16) -> &'static str {
    let full = if let Some(c) = wifi::rtw::find_chip(vendor, device) {
        c.name
    } else if let Some(c) = mt7921::find_chip(vendor, device) {
        c.name
    } else if let Some(c) = iwl::find_chip(vendor, device) {
        if c.name.contains("-AC ") {
            return match device {
                0x095A | 0x095B => "AC 7265",
                _ => "AC 3165",
            };
        }
        c.name
    } else if vendor == 0x168C && DEVICES.contains(&device) {
        return match device {
            0x0042 | 0x0046 => "QCA9377",
            0x003E => "QCA6174",
            _ => "QCA",
        };
    } else {
        return "";
    };
    full.rsplit(' ').next().unwrap_or(full)
}

/// 고른 카드 자리 (0 = 안 고름: 지금처럼 칩 표 차례의 첫 칩)
static WANT: AtomicU32 = AtomicU32::new(0);

fn pack(p: &PciDev) -> u32 {
    1 << 31 | ((p.seg as u32) & 0x7F) << 24 | ((p.bus as u32) & 0xFF) << 16 | ((p.dev as u32) & 0xFF) << 8 | ((p.func as u32) & 0xFF)
}

/// 셸이 부르는 곳 (부팅 중, `start_mode` 앞, 메인 코어): 무선 카드가 둘 이상일 때 켤 카드 하나. 다른 카드는 켜지 않는다
pub fn set_wifi_card(d: &PciDev) {
    WANT.store(pack(d), Ordering::Release);
}

/// 무선이 켜져 있나(칩이 `Ready`) — 셸이 어느 창을 쓸지 가리는 데
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// 칩 이름은 정해져 있다
pub(crate) const CHIP_NAME: &str = "Qualcomm QCA9377 (Wi-Fi)";

/// 무선이 켜져 IP 스택이 무선 위에서 도는가
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------- 시험판 기록 (IO 코어에서 만든 줄도 메인이 가져가 껍데기 기록에 쓴다)

/// 칩에 붙는 버스: BAR0 MMIO + 넘겨받은 DMA 영역 + TSC 시계 + 포트 입출력. PCI 설정 공간은 켜는 동안만(`t` 가 있을 때) 펌웨어로 읽는다.
pub(crate) struct PciBus {
    dev: PciDev,
    /// 켜는 동안만 유효한 메인 코어 토큰 (켠 뒤 `detach` 로 비움)
    t: *const BspToken,
    m: Mmio,
    dma: DmaBuf,
    ticks_per_us: u64,
}

impl LogSink for PciBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        let _ = a;
    }
}

impl Bus for PciBus {
    fn r32(&mut self, off: u32) -> u32 {
        self.m.read32(off as usize)
    }
    fn w32(&mut self, off: u32, v: u32) {
        self.m.write32(off as usize, v);
    }
    fn cfg_read(&mut self, off: u32) -> u32 {
        if self.t.is_null() {
            return 0;
        }
        // SAFETY: `t` 는 켜는 함수가 메인 코어에서 잡은 토큰의 주소이고, 그 함수가 끝나기 전에(`detach`) 비운다.
        let t = unsafe { &*self.t };
        self.dev.cfg_read32(t, off).unwrap_or(0)
    }
    fn cfg_write(&mut self, off: u32, v: u32) {
        if self.t.is_null() {
            return;
        }
        // SAFETY: 위와 같다.
        let t = unsafe { &*self.t };
        let _ = self.dev.cfg_write32(t, off, v);
    }
    // 칩이 준 주소로 오프셋을 계산하는 읽기가 있어서(엉뚱한 값이 와도) 범위를 벗어나면 패닉(= 에뮬 정지) 대신 0 을 돌려주고 쓰기는 버린다.
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        if off.checked_add(out.len()).is_none_or(|e| e > self.dma.len()) {
            out.fill(0);
            return;
        }
        self.dma.read_bytes(off, out);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        if off.checked_add(data.len()).is_none_or(|e| e > self.dma.len()) {
            return;
        }
        self.dma.write_bytes(off, data);
    }
    fn dma_addr(&self, off: usize) -> u32 {
        self.dma.dev_at(off) as u32
    }
    fn dma_size(&self) -> usize {
        self.dma.len()
    }
    fn ms(&mut self) -> u32 {
        (hal::time::tsc() / (self.ticks_per_us * 1000)) as u32
    }
    fn delay_us(&mut self, us: u32) {
        let end = hal::time::tsc() + u64::from(us) * self.ticks_per_us;
        while hal::time::tsc() < end {
            core::hint::spin_loop();
        }
    }
    fn inb(&mut self, port: u16) -> u8 {
        let v: u8;
        // SAFETY: 포트 입력(Lenovo EC 의 ACPI 포트 0x62·0x66 — 9.0.23 과 같은 접근).
        unsafe { core::arch::asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack, preserves_flags)) };
        v
    }
    fn outb(&mut self, port: u16, v: u8) {
        // SAFETY: 위와 같음.
        unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags)) };
    }
    fn board_wifi_on(&mut self) -> Option<bool> {
        hal::board_hook::wifi_switch_on()
    }
    fn fence(&mut self) {
        // SAFETY: 순서 울타리.
        unsafe { core::arch::x86_64::_mm_mfence() };
    }
    fn detach(&mut self) {
        self.t = core::ptr::null();
    }
}

/// Realtek rtw88 칩이 보는 버스: 레지스터는 BAR2(MMIO)에서 8·16·32 비트로, DMA·시계는 ath10k 와 같은 것을 쓴다. PCI 설정 공간·포트는 안 쓴다.
impl wifi::rtw_io::Bus for PciBus {
    fn r8(&mut self, off: u32) -> u8 {
        self.m.read8(off as usize)
    }
    fn r16(&mut self, off: u32) -> u16 {
        self.m.read16(off as usize)
    }
    fn r32(&mut self, off: u32) -> u32 {
        self.m.read32(off as usize)
    }
    fn w8(&mut self, off: u32, v: u8) {
        self.m.write8(off as usize, v);
    }
    fn w16(&mut self, off: u32, v: u16) {
        self.m.write16(off as usize, v);
    }
    fn w32(&mut self, off: u32, v: u32) {
        self.m.write32(off as usize, v);
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        Bus::dma_read(self, off, out);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        Bus::dma_write(self, off, data);
    }
    fn dma_addr(&self, off: usize) -> u32 {
        Bus::dma_addr(self, off)
    }
    fn dma_size(&self) -> usize {
        Bus::dma_size(self)
    }
    fn ms(&mut self) -> u32 {
        Bus::ms(self)
    }
    fn delay_us(&mut self, us: u32) {
        Bus::delay_us(self, us);
    }
    fn fence(&mut self) {
        Bus::fence(self);
    }
}

/// 켜진 칩 드라이버: QCA(ath10k)·Realtek(rtw)·MediaTek(mt7921)·인텔(iwl). `WifiLink` 가 이 하나를 다룬다.
#[allow(clippy::large_enum_variant)] // 할당자가 없고 켠 무선은 통째로 한 번 잡은 페이지에 들어간다 — 상자로 감쌀 곳이 없다
pub(crate) enum Chip {
    Ath(Ath10k<'static, PciBus>),
    Rtw(Rtw<'static, PciBus>),
    Mt(Mt7921<'static, PciBus>),
    Iwl(Iwl<'static, PciBus>),
    Iwl7(Iwl7<'static, PciBus>),
    /// USB 의 드라이버 블록(.DRV) — `DRV\WIFI\<블록>\`
    Blk(crate::wifiblk::Blk),
    /// USB 무선 동글 + 그 블록(.DRV, `DRV\WIFI\MT7610U\`) — 컨트롤러는 걸음마다 잠깐 건다 ([`WifiRt::bind_usb`])
    Usb(crate::usbwifi::UsbChip),
}

impl Chip {
    /// 칩을 켠다(막고 끝까지 — 메인 코어, 부팅 중)
    fn start(&mut self) -> DevState {
        match self {
            Chip::Ath(c) => c.start(),
            Chip::Rtw(c) => c.start(),
            Chip::Mt(c) => c.start(),
            Chip::Iwl(c) => c.start(),
            Chip::Iwl7(c) => c.start(),
            Chip::Blk(c) => c.dev.start(),
            Chip::Usb(c) => c.start(),
        }
    }
    fn bus_detach(&mut self) {
        match self {
            Chip::Ath(c) => c.bus_detach(),
            Chip::Blk(c) => Bus::detach(&mut c.bus),
            _ => {}
        }
    }
    fn power_off(&mut self) {
        match self {
            Chip::Ath(c) => c.power_off(),
            Chip::Rtw(c) => c.power_off(),
            Chip::Mt(c) => c.power_off(),
            Chip::Iwl(c) => c.power_off(),
            Chip::Iwl7(c) => c.power_off(),
            Chip::Blk(c) => c.dev.power_off(),
            Chip::Usb(c) => c.power_off(),
        }
    }
    /// PCI 칩이면 그 버스, USB 동글이면 그 USB 길
    #[allow(clippy::result_large_err)] // 둘 다 돌려받을 값 그 자체 (상자로 감쌀 할당자가 없다), 끌 때 한 번만 부름
    fn into_bus(self) -> Result<PciBus, io_usb::xhci::wifipipe::UsbWifiPipe> {
        match self {
            Chip::Ath(c) => Ok(c.into_bus()),
            Chip::Rtw(c) => Ok(c.into_bus()),
            Chip::Mt(c) => Ok(c.into_bus()),
            Chip::Iwl(c) => Ok(c.into_bus()),
            Chip::Iwl7(c) => Ok(c.into_bus()),
            Chip::Blk(c) => Ok(c.bus),
            Chip::Usb(c) => Err(c.pipe),
        }
    }
}

impl WifiDev for Chip {
    fn name(&self) -> &'static str {
        match self {
            Chip::Ath(c) => c.name(),
            Chip::Rtw(c) => c.name(),
            Chip::Mt(c) => c.name(),
            Chip::Iwl(c) => c.name(),
            Chip::Iwl7(c) => c.name(),
            Chip::Blk(c) => c.dev.name(),
            Chip::Usb(c) => c.name(),
        }
    }
    fn mac(&self) -> [u8; 6] {
        match self {
            Chip::Ath(c) => c.mac(),
            Chip::Rtw(c) => c.mac(),
            Chip::Mt(c) => c.mac(),
            Chip::Iwl(c) => c.mac(),
            Chip::Iwl7(c) => c.mac(),
            Chip::Blk(c) => c.dev.mac(),
            Chip::Usb(c) => c.mac(),
        }
    }
    fn poll(&mut self, now: u32) {
        match self {
            Chip::Ath(c) => c.poll(now),
            Chip::Rtw(c) => c.poll(now),
            Chip::Mt(c) => c.poll(now),
            Chip::Iwl(c) => c.poll(now),
            Chip::Iwl7(c) => c.poll(now),
            Chip::Blk(c) => c.dev.poll(now),
            Chip::Usb(c) => c.poll(now),
        }
    }
    fn state(&self) -> DevState {
        match self {
            Chip::Ath(c) => c.state(),
            Chip::Rtw(c) => c.state(),
            Chip::Mt(c) => c.state(),
            Chip::Iwl(c) => c.state(),
            Chip::Iwl7(c) => c.state(),
            Chip::Blk(c) => c.dev.state(),
            Chip::Usb(c) => c.state(),
        }
    }
    fn scan_start(&mut self) -> bool {
        match self {
            Chip::Ath(c) => c.scan_start(),
            Chip::Rtw(c) => c.scan_start(),
            Chip::Mt(c) => c.scan_start(),
            Chip::Iwl(c) => c.scan_start(),
            Chip::Iwl7(c) => c.scan_start(),
            Chip::Blk(c) => c.dev.scan_start(),
            Chip::Usb(c) => c.scan_start(),
        }
    }
    fn scanning(&self) -> bool {
        match self {
            Chip::Ath(c) => c.scanning(),
            Chip::Rtw(c) => c.scanning(),
            Chip::Mt(c) => c.scanning(),
            Chip::Iwl(c) => c.scanning(),
            Chip::Iwl7(c) => c.scanning(),
            Chip::Blk(c) => c.dev.scanning(),
            Chip::Usb(c) => c.scanning(),
        }
    }
    fn aps(&self) -> &ApList {
        match self {
            Chip::Ath(c) => c.aps(),
            Chip::Rtw(c) => c.aps(),
            Chip::Mt(c) => c.aps(),
            Chip::Iwl(c) => c.aps(),
            Chip::Iwl7(c) => c.aps(),
            Chip::Blk(c) => c.dev.aps(),
            Chip::Usb(c) => c.aps(),
        }
    }
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        match self {
            Chip::Ath(c) => c.assoc_start(ap, ssid),
            Chip::Rtw(c) => c.assoc_start(ap, ssid),
            Chip::Mt(c) => c.assoc_start(ap, ssid),
            Chip::Iwl(c) => c.assoc_start(ap, ssid),
            Chip::Iwl7(c) => c.assoc_start(ap, ssid),
            Chip::Blk(c) => c.dev.assoc_start(ap, ssid),
            Chip::Usb(c) => c.assoc_start(ap, ssid),
        }
    }
    fn assoc_state(&self) -> AssocState {
        match self {
            Chip::Ath(c) => c.assoc_state(),
            Chip::Rtw(c) => c.assoc_state(),
            Chip::Mt(c) => c.assoc_state(),
            Chip::Iwl(c) => c.assoc_state(),
            Chip::Iwl7(c) => c.assoc_state(),
            Chip::Blk(c) => c.dev.assoc_state(),
            Chip::Usb(c) => c.assoc_state(),
        }
    }
    fn install_key(&mut self, k: &KeyInfo) -> bool {
        match self {
            Chip::Ath(c) => c.install_key(k),
            Chip::Rtw(c) => c.install_key(k),
            Chip::Mt(c) => c.install_key(k),
            Chip::Iwl(c) => c.install_key(k),
            Chip::Iwl7(c) => c.install_key(k),
            Chip::Blk(c) => c.dev.install_key(k),
            Chip::Usb(c) => c.install_key(k),
        }
    }
    fn port_open(&mut self, open: bool) {
        match self {
            Chip::Ath(c) => c.port_open(open),
            Chip::Rtw(c) => c.port_open(open),
            Chip::Mt(c) => c.port_open(open),
            Chip::Iwl(c) => c.port_open(open),
            Chip::Iwl7(c) => c.port_open(open),
            Chip::Blk(c) => c.dev.port_open(open),
            Chip::Usb(c) => c.port_open(open),
        }
    }
    fn disassoc(&mut self) {
        match self {
            Chip::Ath(c) => c.disassoc(),
            Chip::Rtw(c) => c.disassoc(),
            Chip::Mt(c) => c.disassoc(),
            Chip::Iwl(c) => c.disassoc(),
            Chip::Iwl7(c) => c.disassoc(),
            Chip::Blk(c) => c.dev.disassoc(),
            Chip::Usb(c) => c.disassoc(),
        }
    }
    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        match self {
            Chip::Ath(c) => c.tx_eth(eth),
            Chip::Rtw(c) => c.tx_eth(eth),
            Chip::Mt(c) => c.tx_eth(eth),
            Chip::Iwl(c) => c.tx_eth(eth),
            Chip::Iwl7(c) => c.tx_eth(eth),
            Chip::Blk(c) => c.dev.tx_eth(eth),
            Chip::Usb(c) => c.tx_eth(eth),
        }
    }
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        match self {
            Chip::Ath(c) => c.rx_eth(buf),
            Chip::Rtw(c) => c.rx_eth(buf),
            Chip::Mt(c) => c.rx_eth(buf),
            Chip::Iwl(c) => c.rx_eth(buf),
            Chip::Iwl7(c) => c.rx_eth(buf),
            Chip::Blk(c) => c.dev.rx_eth(buf),
            Chip::Usb(c) => c.rx_eth(buf),
        }
    }
    fn link_note(&mut self, st: LinkState, ap: &wifi::dot11::Ap) {
        match self {
            Chip::Ath(c) => c.link_note(st, ap),
            Chip::Rtw(c) => c.link_note(st, ap),
            Chip::Mt(c) => c.link_note(st, ap),
            Chip::Iwl(c) => c.link_note(st, ap),
            Chip::Iwl7(c) => c.link_note(st, ap),
            Chip::Blk(c) => c.dev.link_note(st, ap),
            Chip::Usb(c) => c.link_note(st, ap),
        }
    }

    fn link_lost(&self) -> bool {
        match self {
            Chip::Ath(c) => c.link_lost(),
            Chip::Rtw(c) => c.link_lost(),
            Chip::Mt(c) => c.link_lost(),
            Chip::Iwl(c) => c.link_lost(),
            Chip::Iwl7(c) => c.link_lost(),
            Chip::Blk(c) => c.dev.link_lost(),
            Chip::Usb(c) => c.link_lost(),
        }
    }
}

/// 켜져 있는 무선: 접속을 이끄는 공통 계층(`WifiLink`)이 칩을 소유한다.
pub(crate) struct WifiRt {
    pub(crate) link: WifiLink<Chip>,
    /// PCI 칩 (USB 동글이면 `None`)
    pci: Option<PciDev>,
    /// 블록 드라이버일 때만: 지킴이 (됨·안 됨을 한 번 정한다)
    watch: Option<drvmgr::wifi::Watch>,
    /// 부팅 자동 접속 (셸이 [`set_wifi_boot`] 로 건넨 계획이 있을 때) — 칩이 켜지자마자 IO 코어가 접속한다
    auto: Option<BootJoin>,
    /// 마지막 걸음의 무선 스위치
    auto_on: bool,
    /// 이 접속에서 IP 를 받은 것을 이미 알렸다
    ip_seen: bool,
}

// ---------------------------------------------------------------- 부팅 자동 접속 계획 · 빠른 다시 접속 기억

static BOOT_PLAN: AtomicPtr<Plan> = AtomicPtr::new(core::ptr::null_mut());

/// 셸이 부르는 곳 (부팅 중, `start_mode` 앞, 메인 코어): 자동 접속 계획 (저장한 곳 이름·암호, 이 PC 의 기억, PC 지문).
/// 무선을 켤 때 IO 쪽이 베껴 가고 이 자리의 이름·암호는 지운다.
pub fn set_wifi_boot(p: &'static mut Plan) {
    BOOT_PLAN.store(p, Ordering::Release);
}

/// 계획을 가져가 자동 접속을 만든다 (한 번). 원래 자리의 이름·암호는 지움
fn take_boot_join() -> Option<BootJoin> {
    // SAFETY: `set_wifi_boot` 이 넣은 'static 값 (또는 널). 여기서 한 번만 꺼내고(널로 바꿈) 셸은 넘긴 뒤 다시 만지지 않는다.
    let p = unsafe { BOOT_PLAN.swap(core::ptr::null_mut(), Ordering::AcqRel).as_mut() }?;
    let j = BootJoin::new(*p);
    p.wipe();
    Some(j)
}

/// IP 를 준 공유기 알림 (IO 코어가 쓰고 메인이 가져감): 0 빔 · 1 쓰는 중 · 2 있음 · 3 메인이 읽는 중
static FAST_ST: AtomicU8 = AtomicU8::new(0);
struct FastSlot(UnsafeCell<(FastAp, FastRes, u32)>);
// SAFETY: `FAST_ST` 로 쓰는 쪽(IO 코어)과 읽는 쪽(메인)이 같은 때 칸을 만지지 않는다 (1·3 은 한쪽만 잡음).
unsafe impl Sync for FastSlot {}
static FAST: FastSlot = FastSlot(UnsafeCell::new((
    FastAp { tag: [0; 4], bssid: [0; 6], chan: 0, freq: 0, cap: 0, rsn: [0; 48], rsn_len: 0 },
    FastRes::None,
    0,
)));

/// IO 코어: 기억할 공유기를 내놓는다. 메인이 읽는 중이면 `false` (다음 걸음에 다시)
fn fast_put(v: (FastAp, FastRes, u32)) -> bool {
    let cas = |from: u8| FAST_ST.compare_exchange(from, 1, Ordering::Acquire, Ordering::Relaxed).is_ok();
    if !cas(0) && !cas(2) {
        return false;
    }
    // SAFETY: 상태 1 = 이 코어만 칸을 만진다
    unsafe { *FAST.0.get() = v };
    FAST_ST.store(2, Ordering::Release);
    true
}

/// 메인 코어: IP 를 준 공유기 (새로 나왔을 때 한 번) — `(공유기, 바로 가기 결과, 칩이 켜진 뒤 IP 까지 ms)`. 기다리지 않는다
pub fn wifi_fast_take() -> Option<(FastAp, FastRes, u32)> {
    FAST_ST.compare_exchange(2, 3, Ordering::Acquire, Ordering::Relaxed).ok()?;
    // SAFETY: 상태 3 = 메인만 칸을 만진다
    let v = unsafe { *FAST.0.get() };
    FAST_ST.store(0, Ordering::Release);
    Some(v)
}

/// 창이 묻는 무선 상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WifiStatus {
    /// 칩이 쓸 수 있나(`Ready`)
    pub ready: bool,
    /// 칩 실패 단계 번호(0 = 실패 아님)
    pub fail: u16,
    /// 9.0.23 `uefi_wifi_state` 와 같은 수: 0 미지정 1 연결 중 2 연결됨 3 공유기 못 찾음 4 접속 실패
    pub state: u8,
    /// 접속 진행 세부 (0 대기 · 1 찾는 중 · 2 결합 중 · 3 악수 중 · 4 연결됨 · 5 못 찾음 · 6 실패)
    pub step: u8,
    /// 실패 코드(접속 실패일 때)
    pub fail_code: i16,
    pub scanning: bool,
    pub ap_count: u8,
    /// 보내고 받은 데이터 프레임 수
    pub tx: u32,
    pub rx: u32,
    /// 접속한(또는 하는) 공유기 이름·세기
    pub ssid: [u8; 33],
    pub ssid_len: u8,
    pub rssi: i8,
}

impl Default for WifiStatus {
    fn default() -> Self {
        Self { ready: false, fail: 0, state: 0, step: 0, fail_code: 0, scanning: false, ap_count: 0, tx: 0, rx: 0, ssid: [0; 33], ssid_len: 0, rssi: 0 }
    }
}

/// 찾은 공유기 한 줄 (창 목록)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WifiAp {
    pub ssid: [u8; 33],
    pub ssid_len: u8,
    pub rssi: i8,
    /// 0 열림 · 1 WEP/암호 · 2 WPA · 3 WPA2
    pub sec: u8,
    pub chan: u8,
}

impl Default for WifiAp {
    fn default() -> Self {
        Self { ssid: [0; 33], ssid_len: 0, rssi: 0, sec: 0, chan: 0 }
    }
}

impl WifiRt {
    /// 장치 목록에 보일 칩 이름
    pub(crate) fn chip_name(&self) -> &'static str {
        match self.link.dev {
            Chip::Ath(_) => CHIP_NAME,
            Chip::Rtw(ref c) => c.chip().label,
            Chip::Mt(ref c) => c.chip().label,
            Chip::Iwl(ref c) => c.chip().label,
            Chip::Iwl7(ref c) => c.chip().label,
            Chip::Blk(ref c) => c.label,
            Chip::Usb(ref c) => c.label,
        }
    }

    pub(crate) fn mac(&self) -> [u8; 6] {
        self.link.dev.mac()
    }

    /// IO 코어가 반복마다 부른다(기다리지 않음)
    pub(crate) fn step(&mut self, now_ms: u64) {
        self.link.step(now_ms as u32);
    }

    /// 부팅 자동 접속 한 걸음 + IP 를 받으면 기억할 공유기를 내놓는다 (IO 코어, 기다리지 않음).
    /// `on` = 무선 스위치, `has_ip` = 무선 IP 스택이 주소를 받았나
    pub(crate) fn auto_step(&mut self, now_ms: u64, on: bool, has_ip: bool) {
        let now = now_ms as u32;
        self.auto_on = on;
        if let Some(a) = self.auto.as_mut() {
            a.step(&mut self.link, on, now, &mut |_x| {
            });
        }
        let up = has_ip && self.link.state() == LinkState::Connected;
        if up && !self.ip_seen {
            let ready_at = self.auto.as_ref().map_or(0, |a| a.ready_at);
            let since = if ready_at != 0 { now.wrapping_sub(ready_at) } else { 0 };
            if let Some(a) = self.auto.as_ref() {
                let f = FastAp::from_ap(wifi::auto::net_tag(&a.salt(), self.link.ssid()), self.link.target());
                self.ip_seen = fast_put((f, a.fast_result(&f), since));
            } else {
                self.ip_seen = true;
            }
        } else if !up {
            self.ip_seen = false;
        }
    }

    /// 블록 드라이버 지킴이 한 걸음 (IO 코어, `has_ip` = 무선 IP 스택이 주소를 받았나). 결론은 원자 값으로 셸에.
    pub(crate) fn watch(&mut self, now_ms: u64, has_ip: bool) {
        let Some(w) = self.watch.as_mut() else { return };
        let l = &self.link;
        if let Some(v) = w.step(now_ms as u32, l.dev.state(), l.state(), l.dev.scanning(), l.dev.aps().len(), has_ip) {
            if matches!(self.link.dev, Chip::Usb(_)) {
                crate::usbwifi::set_verdict(v);
            } else {
                crate::wifiblk::set_verdict(v);
            }
        }
    }

    pub(crate) fn status(&self) -> WifiStatus {
        let l = &self.link;
        let ds = l.dev.state();
        let (ready, fail) = match ds {
            DevState::Ready => (true, 0),
            DevState::Failed(c) => (false, c as u16),
            _ => (false, 0),
        };
        let (step, fail_code) = match l.state() {
            LinkState::Idle => (0, 0),
            LinkState::Scanning => (1, 0),
            LinkState::Associating => (2, 0),
            LinkState::Handshake => (3, 0),
            LinkState::Connected => (4, 0),
            LinkState::NotFound => (5, 0),
            LinkState::Failed(c) => (6, c as i16),
        };
        let mut s = WifiStatus {
            ready,
            fail,
            state: l.state().code() as u8,
            step,
            fail_code,
            scanning: l.dev.scanning(),
            ap_count: l.dev.aps().len() as u8,
            tx: l.tx_frames,
            rx: l.rx_frames,
            ssid: [0; 33],
            ssid_len: 0,
            rssi: 0,
        };
        let ss = l.ssid();
        s.ssid[..ss.len()].copy_from_slice(ss);
        s.ssid_len = ss.len() as u8;
        if l.state() != LinkState::Idle {
            s.rssi = l.target().rssi.clamp(-127, 0) as i8;
        }
        // 부팅 자동 접속이 찾는 중(접속 계층은 아직 쉼·바로 가기 실패 뒤): 창·셸 자동 접속에는 "찾는 중" 으로 (셸이 끼어들지 않게)
        if self.auto_on
            && self.auto.as_ref().is_some_and(BootJoin::busy)
            && matches!(l.state(), LinkState::Idle | LinkState::NotFound | LinkState::Failed(_))
        {
            (s.state, s.step, s.fail_code) = (1, 1, 0);
        }
        s
    }

    pub(crate) fn ap(&self, i: usize) -> Option<WifiAp> {
        let a = self.link.dev.aps().get(i)?;
        let mut o = WifiAp { ssid: [0; 33], ssid_len: a.ssid_len, rssi: a.rssi.clamp(-127, 0) as i8, sec: a.sec, chan: a.chan as u8 };
        o.ssid = a.ssid;
        Some(o)
    }

    pub(crate) fn scan(&mut self) -> bool {
        self.link.dev.scan_start()
    }

    /// 손으로(창·셸 자동 접속) 접속: 부팅 자동 접속은 손을 뗀다
    pub(crate) fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        if let Some(a) = self.auto.as_mut() {
            a.cancel();
        }
        self.link.connect(ssid, pass)
    }

    /// 끊기 (창·스위치 끔): 부팅 자동 접속도 그만
    pub(crate) fn disconnect(&mut self) {
        if let Some(a) = self.auto.as_mut() {
            a.cancel();
        }
        self.link.disconnect();
    }

    /// 칩을 멈춘다(DMA 를 끊는다): 콜드 리셋 비트를 켜 둔다. IO 코어가 끝날 때.
    pub(crate) fn stop(&mut self) {
        self.link.disconnect();
        self.link.dev.power_off();
    }

    /// 돌려준다(칩은 이미 `stop` 됨): DMA 풀기 + 펌웨어 드라이버 다시 붙이기
    pub(crate) fn free(self, t: &BspToken) -> hal::uefi::Status {
        let WifiRt { link, pci, .. } = self;
        match link.into_dev().into_bus() {
            Ok(bus) => {
                bus.dma.free(t);
                pci.map_or(hal::uefi::SUCCESS, |p| p.give_back(t))
            }
            Err(pipe) => {
                pipe.free(t);
                hal::uefi::SUCCESS
            }
        }
    }

    /// USB 동글이면 이 걸음 동안 쓸 컨트롤러를 건다 (IO 코어 `net_step`, 걸음 끝에 [`Self::unbind_usb`]). PCI 칩이면 아무것도 안 함
    pub(crate) fn bind_usb(&mut self, x: &mut io_usb::xhci::Xhci) {
        if let Chip::Usb(c) = &mut self.link.dev {
            c.bind(x);
        }
    }
    pub(crate) fn unbind_usb(&mut self) {
        if let Chip::Usb(c) = &mut self.link.dev {
            c.unbind();
        }
    }
}

impl net::Nic for WifiRt {
    fn mac(&self) -> [u8; 6] {
        self.link.dev.mac()
    }
    fn link(&mut self) -> bool {
        net::Nic::link(&mut self.link)
    }
    fn tx(&mut self, frame: &[u8]) -> bool {
        net::Nic::tx(&mut self.link, frame)
    }
    fn rx(&mut self, buf: &mut [u8]) -> usize {
        net::Nic::rx(&mut self.link, buf)
    }
}

/// 무선 장치를 찾아 켠다(메인 코어). 못 찾거나 못 켜면 `None` — 잡은 것은 모두 풀고 펌웨어에 돌려준 뒤다.
pub(crate) fn start(t: &BspToken, pcis: &[Option<PciDev>], ws: WifiSetup, ticks_per_us: u64) -> Option<&'static mut WifiRt> {
    let tpu = ticks_per_us.max(1);
    // 단계 기록은 이 함수 안에서도 같은 줄 통로로
    let note = |a: core::fmt::Arguments<'_>| {
        let _ = a;
    };
    // 카드가 둘 이상이라 셸이 하나를 골랐으면 그 카드만 본다 (다른 카드는 켜지 않음 — 켜진 무선은 늘 하나)
    let want = WANT.load(Ordering::Acquire);
    let one: [Option<PciDev>; 1];
    let pcis: &[Option<PciDev>] = match pcis.iter().flatten().find(|p| want != 0 && pack(p) == want) {
        Some(d) => {
            note(format_args!("wifi.card start only {:04x}:{:04x} at {}:{}.{} (other wireless cards stay off)", d.vendor, d.device, d.bus, d.dev, d.func));
            one = [Some(*d)];
            &one
        }
        None => pcis,
    };
    // 드라이버 블록(USB 의 `DRV\WIFI\<블록>\`)이 이 PC 의 칩을 맡으면 먼저 켜 본다. 다 안 되면 아래 붙박이 드라이버 (블록이 없으면 지금과 똑같다)
    if let Some(plan) = crate::wifiblk::plan()
        && let Some(dev) = pcis.iter().flatten().find(|p| (p.vendor, p.device) == plan.chip)
    {
        for (i, c) in plan.cands.iter().enumerate() {
            let Some(c) = c else { continue };
            if let Some(rt) = start_block(t, *dev, plan, c, tpu, &note) {
                crate::wifiblk::set_used(i);
                return Some(rt);
            }
            crate::wifiblk::set_start_failed(i);
        }
        note(format_args!("DRVM.fallback to=built-in why=no_block_started"));
    }
    // Realtek 칩 표에 있는 장치를 먼저 본다 — 파일이 건네졌고 장치가 있을 때만. 없으면 QCA.
    let rtl = pcis.iter().flatten().find_map(|p| {
        let i = RTW_CHIPS.iter().position(|c| wifi::rtw::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c)))?;
        Some((*p, i))
    });
    let (rtw_fw, rtw_phy, rtw_chip) = match rtl {
        Some((_, i)) => (rtw_slice(&RTW_FILES[i][0], &RTW_FILES[i][1]), rtw_slice(&RTW_FILES[i][2], &RTW_FILES[i][3]), Some(&RTW_CHIPS[i])),
        None => (&[][..], &[][..], None),
    };
    let is_rtw = rtl.is_some() && !rtw_fw.is_empty() && !rtw_phy.is_empty();
    let rtl = rtl.map(|(p, _)| p);
    // MediaTek 칩 표도 같은 방식 (파일이 건네졌고 장치가 있을 때만)
    let mtk = pcis.iter().flatten().find_map(|p| {
        let i = MT_CHIPS.iter().position(|c| mt7921::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c)))?;
        Some((*p, i))
    });
    let (mt_patch, mt_ram, mt_chip) = match mtk {
        Some((_, i)) => (rtw_slice(&MT_FILES[i][0], &MT_FILES[i][1]), rtw_slice(&MT_FILES[i][2], &MT_FILES[i][3]), Some(&MT_CHIPS[i])),
        None => (&[][..], &[][..], None),
    };
    let use_mt = !is_rtw && mtk.is_some() && !mt_patch.is_empty() && !mt_ram.is_empty();
    let mtk = mtk.map(|(p, _)| p);
    // 인텔은 맨 뒤 — 칩 표 줄의 파일 3 개 중 하나라도 건네졌을 때만 (어느 것을 쓸지는 칩이 HW_REV 로 고르고, 없으면 `IWL.fw res=fail why=missing` 로 남긴다)
    let intel = pcis.iter().flatten().find_map(|p| {
        let i = IWL_CHIPS.iter().position(|c| iwl::find_chip(p.vendor, p.device).is_some_and(|f| core::ptr::eq(f, c)))?;
        Some((*p, i))
    });
    let (iwl_files, iwl_chip) = match intel {
        Some((_, i)) => {
            let f = &IWL_FILES[i];
            (
                iwl::Files {
                    fw: [rtw_slice(&f[0], &f[1]), rtw_slice(&f[2], &f[3]), rtw_slice(&f[4], &f[5])],
                    pnvm: [rtw_slice(&f[6], &f[7]), rtw_slice(&f[8], &f[9]), rtw_slice(&f[10], &f[11])],
                },
                Some(&IWL_CHIPS[i]),
            )
        }
        None => (iwl::Files::default(), None),
    };
    let use_iwl = !is_rtw && !use_mt && intel.is_some() && iwl_files.fw.iter().any(|f| !f.is_empty());
    let intel = intel.map(|(p, _)| p);
    let has_qca = pcis.iter().flatten().any(|p| p.vendor == 0x168C && DEVICES.contains(&p.device));
    if let (Some(c), false) = (rtw_chip, is_rtw) {
        note(format_args!("wifi: {} found but {} / {} missing - Wi-Fi stays off", c.name, c.fw_file, c.phy_file));
        if !has_qca && !use_mt {
            return None;
        }
    }
    if let (Some(c), false) = (mt_chip, use_mt || is_rtw) {
        note(format_args!("wifi: {} found but {} / {} missing - Wi-Fi stays off", c.name, c.patch_file, c.ram_file));
        if !has_qca && !use_iwl {
            return None;
        }
    }
    if let (Some(c), false) = (iwl_chip, use_iwl || use_mt || is_rtw) {
        note(format_args!("wifi: {} found but no {} - Wi-Fi stays off", c.name, c.fw_files[0]));
        if !has_qca {
            return None;
        }
    }
    let found = if is_rtw {
        rtl
    } else if use_mt {
        mtk
    } else if use_iwl {
        intel
    } else {
        pcis.iter().flatten().find(|p| p.vendor == 0x168C && DEVICES.contains(&p.device)).copied()
    };
    let Some(dev) = found else {
        note(format_args!("wifi: no QCA6174/QCA9377 (168C:0042 ...), Realtek RTL8822CE/RTL8821CE/RTL8822BE/RTL8723DE (10EC:C822/C821/B822/D723), MediaTek MT7922/MT7921/MT7902 (14C3:0616/7922/7961/0608/7902) or Intel AX200/AX201/AX210/AX211 (8086:2723/xxF0/2725/51F0/7AF0/7E40) / AC 3165/7265 (8086:3165/3166/095A/095B) PCI device - Wi-Fi stays off"));
        // 모르는 무선랜(PCI 분류 02:80)이 있으면 번호를 남긴다 — 새 칩을 더할 때 쓴다
        for p in pcis.iter().flatten().filter(|p| p.class.0 == 0x02 && p.class.1 == 0x80) {
            note(format_args!("wifi: unsupported wireless {:04x}:{:04x} at {}:{}.{}", p.vendor, p.device, p.bus, p.dev, p.func));
        }
        return None;
    };
    note(format_args!("wifi: {} {:04x}:{:04x} at {}:{}.{}", if is_rtw {
            "RTL"
        } else if use_mt {
            "MTK"
        } else if use_iwl {
            "IWL"
        } else {
            "QCA"
        }, dev.vendor, dev.device, dev.bus, dev.dev, dev.func));
    if !is_rtw && !use_mt && !use_iwl && ws.fw.is_empty() {
        note(format_args!("wifi: DRV\\ATH10K\\firmware-6.bin not found - Wi-Fi stays off"));
        return None;
    }
    // 레지스터 BAR: QCA·MediaTek·인텔은 BAR0, Realtek rtw88 은 BAR2(BAR0 는 I/O 창)
    let bar_no = if is_rtw { 2 } else { 0 };
    let Some(bar) = dev.bar(t, bar_no).filter(|b| !b.io) else {
        note(format_args!("wifi: BAR{bar_no} not usable"));
        return None;
    };
    let s = dev.take_over_nic(t);
    if s != hal::uefi::SUCCESS {
        note(format_args!("wifi: DisconnectController status={s:#x}"));
        return None;
    }
    let _ = dev.enable_bus_master(t);
    // BAR0(2 MiB)를 UC 로 강제 — 캐시되면 FW_IND 읽기가 낡은 0 이고 리셋 쓰기도 늦게 간다 (9.0.23 8.7.53)
    // 인텔 7000 집안(1세대)은 BAR0 가 8 KiB
    let gen1 = use_iwl && iwl_chip.is_some_and(|c| c.kind.gen1());
    let _ = hal::uefi::set_mem_type(t, bar.addr, if gen1 { 0x2000 } else if use_iwl { 0x4000 } else if is_rtw { 0x1_0000 } else if use_mt { 0x10_0000 } else { 0x20_0000 }, 0x18);
    let pages = if gen1 { iwl7::DMA_NEED / 4096 } else if use_iwl { DMA_PAGES_IWL } else { DMA_PAGES };
    let Some(dma) = dev.dma_alloc(t, pages) else {
        note(format_args!("wifi: DMA buffer ({} pages) failed", pages));
        let _ = dev.give_back(t);
        return None;
    };
    if dma.dev + dma.len() as u64 > 0x1_0000_0000 {
        note(format_args!("wifi: DMA address {:#x} is above 4 GiB - the chip cannot use it", dma.dev));
        dma.free(t);
        let _ = dev.give_back(t);
        return None;
    }
    let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<WifiRt>(), false) else {
        note(format_args!("wifi: runtime memory failed"));
        dma.free(t);
        let _ = dev.give_back(t);
        return None;
    };
    // SAFETY: BAR0 는 방금 설정 공간에서 읽은 이 장치의 메모리 BAR 물리 주소(UEFI 는 그대로 매핑).
    let m = unsafe { Mmio::new(bar.addr) };
    let bus = PciBus { dev, t: t as *const BspToken, m, dma, ticks_per_us: tpu };
    let chip: Chip = if let (true, Some(c)) = (is_rtw, rtw_chip) {
        Chip::Rtw(Rtw::new(bus, rtw::Files { fw: rtw_fw, phy: rtw_phy }, c))
    } else if let (true, Some(c)) = (use_mt, mt_chip) {
        Chip::Mt(Mt7921::new(bus, mt7921::Files { patch: mt_patch, ram: mt_ram }, c))
    } else if let (true, Some(c)) = (gen1, iwl_chip) {
        // 1세대는 파일 하나 (`iwlwifi-7265D-29.ucode` — 켜기용·본 펌웨어가 같이 들어 있다)
        Chip::Iwl7(Iwl7::new(bus, iwl_files.fw[0], c))
    } else if let (true, Some(c)) = (use_iwl, iwl_chip) {
        Chip::Iwl(Iwl::new(bus, iwl_files, c))
    } else {
        Chip::Ath(Ath10k::new(bus, Files { fw: ws.fw, board2: ws.board2 }))
    };
    let seed = hal::time::tsc();
    let rt = WifiRt { link: WifiLink::new(chip, seed ^ (seed << 21)), pci: Some(dev), watch: None, auto: None, auto_on: false, ip_seen: false };
    let p = mem.as_mut_ptr().cast::<WifiRt>();
    // SAFETY: `mem` 은 0 으로 채운 새 영역(4 KiB 정렬, 크기 충분, 안 돌려줌). 값을 한 번 써 넣고 `'static` 로 빌린다(이 메모리는 이 값 말고 아무도 안 만진다).
    let rt: &'static mut WifiRt = unsafe {
        p.write(rt);
        &mut *p
    };
    let st = rt.link.dev.start(); // 몇 초 걸림 — 켜는 동안 메인 코어는 여기서 기다린다
    rt.link.dev.bus_detach();
    if st != DevState::Ready {
        note(format_args!("wifi: start failed: {st:?}"));
        // 칩 끄기 + DMA 풀기 + 펌웨어에 돌려주기. 값은 'static 자리에 있으므로 읽어 내어 푼다.
        let _ = release(rt, t);
        return None;
    }
    rt.auto = take_boot_join(); // 켜진 뒤에만 가져감 (켜기에 실패한 후보가 계획을 버리지 않게)
    ACTIVE.store(true, Ordering::Relaxed);
    Some(rt)
}

/// 칩을 멈추고 DMA 를 풀고 펌웨어 드라이버를 다시 붙인다 (켜진 무선을 끝낼 때). 값은 `'static` 자리에서 한 번만 읽어 내어 푼다.
pub(crate) fn release(w: &'static mut WifiRt, t: &BspToken) -> hal::uefi::Status {
    w.stop();
    ACTIVE.store(false, Ordering::Relaxed);
    // SAFETY: 이 자리의 값은 `start` 가 쓴 것이고, 여기서 한 번만 읽어 간다(호출한 쪽은 이 참조를 더 쓰지 않는다 — 소유권을 넘겼다).
    let owned = unsafe { core::ptr::read(w) };
    owned.free(t)
}

/// USB 무선 동글 블록으로 켠다 (메인 코어, 부팅 중, USB 열거 뒤). PCIe 블록([`start_block`])과 같이 "시도 중" 표시 + 30 초 감시 타이머 안에서
/// 1·2 단계를 걸음으로 돌린다 (걸음 하나 = 블록 호출 예산 안). 못 켜면 USB 길을 풀고 `None` + 이 PC 의 "안 되는 파일" 에 적는다.
pub(crate) fn start_usb(t: &BspToken, x: &mut io_usb::xhci::Xhci, pipe: io_usb::xhci::wifipipe::UsbWifiPipe, plan: &crate::usbwifi::UsbWifiPlan, ticks_per_us: u64) -> Option<&'static mut WifiRt> {
    use crate::usbwifi::{MacMasked, St, USB_WIFI_KEY, set_state};
    let tpu = ticks_per_us.max(1);
    let ms = |t0: u64| (hal::time::tsc() - t0) / (tpu * 1000);
    let note = |a: core::fmt::Arguments<'_>| {
        let _ = a;
    };
    let (vid, pid) = pipe.vendor_product();
    if !plan.ids.iter().any(|i| (i.vendor, i.device) == (vid, pid)) {
        note(format_args!("usbwifi.start {:04x}:{:04x} res=skip why=not_served file={}", vid, pid, plan.file));
        set_state(St::NotUsed, 0);
        pipe.free(t);
        return None;
    }
    let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<WifiRt>(), false) else {
        note(format_args!("usbwifi.start file={} res=fail why=memory", plan.file));
        set_state(St::NotUsed, 0);
        pipe.free(t);
        return None;
    };
    let port = pipe.port();
    let chip = Chip::Usb(crate::usbwifi::UsbChip::new(drvmgr::usbwifi::UsbWifiDev::new(plan.blk, plan.label), pipe, plan.label));
    let seed = hal::time::tsc();
    let rt = WifiRt { link: WifiLink::new(chip, seed ^ (seed << 21)), pci: None, watch: Some(drvmgr::wifi::Watch::default()), auto: None, auto_on: false, ip_seen: false };
    let p = mem.as_mut_ptr().cast::<WifiRt>();
    // SAFETY: `start` 와 같다 (0 으로 채운 새 영역, 안 돌려줌, 이 값만 쓴다)
    let rt: &'static mut WifiRt = unsafe {
        p.write(rt);
        &mut *p
    };
    // 켜다 멈추면 다음 부팅이 이 파일을 건너뛰게 + 감시 타이머 (PCIe 블록과 같음)
    crate::wifiblk::mark_try(t, USB_WIFI_KEY, &plan.sha);
    hal::uefi::watchdog_arm(t, BLOCK_START_WATCHDOG_S);
    note(format_args!("usbwifi.start {:04x}:{:04x} port={} file={} watchdog={}s", vid, pid, port, plan.file, BLOCK_START_WATCHDOG_S));
    let t0 = hal::time::tsc();
    // 걸음 한계: 감시 타이머보다 짧게 (20 초) — 걸음 하나는 60 ms 예산이라 넘을 일은 없다
    let (mut steps, mut st) = (0u32, DevState::Off);
    while ms(t0) < 20_000 {
        rt.bind_usb(x);
        rt.link.dev.poll(ms(0) as u32);
        rt.unbind_usb();
        steps += 1;
        st = rt.link.dev.state();
        if matches!(st, DevState::Ready | DevState::Failed(_)) {
            break;
        }
    }
    hal::uefi::watchdog_off(t);
    crate::wifiblk::clear_try(t);
    let took = ms(t0);
    if st != DevState::Ready {
        let code = match st {
            DevState::Failed(c) => c as u16,
            _ => 0xFFFF,
        };
        note(format_args!("usbwifi.start file={} res=fail state={:?} steps={} ms={} -> failed_on_this_pc", plan.file, st, steps, took));
        // 실패한 요청이 무엇이든 동글이 아직 살아 있나 한 번 본다 (장치 상태·설정·서술자 번호·제조사 읽기) — 다음 실기 LOG 로 원인을 가린다
        if let Chip::Usb(c) = &mut rt.link.dev {
            c.pipe.diag(x, note);
        }
        crate::wifiblk::mark_bad(t, USB_WIFI_KEY, &plan.sha);
        set_state(St::Failed, code);
        let _ = release(rt, t);
        return None;
    }
    note(format_args!("usbwifi.start file={} res=ok steps={} ms={} mac={}", plan.file, steps, took, MacMasked(rt.mac())));
    set_state(St::Ready, 0);
    rt.auto = take_boot_join();
    ACTIVE.store(true, Ordering::Relaxed);
    Some(rt)
}

/// 블록 드라이버 하나를 켠다 (메인 코어, 부팅 중). 못 켜면 칩을 끄고 돌려준 뒤 `None` + 이 PC 의 "안 되는 파일" 에 적는다.
/// 드라이버 블록 열기·켜기에 주는 최대 시간 (초). 붙박이 드라이버가 가장 느린 칩에서도 몇 초면 켜지므로 넉넉히 30 초
const BLOCK_START_WATCHDOG_S: usize = 30;

fn start_block(t: &BspToken, dev: PciDev, plan: &crate::wifiblk::BlockPlan, c: &crate::wifiblk::BlockCand, tpu: u64, note: &dyn Fn(core::fmt::Arguments<'_>)) -> Option<&'static mut WifiRt> {
    let api = c.api;
    note(format_args!("DRVM.start file={} bar={} uc={:#x} dma={} below4g={}", c.file, api.bar, api.bar_uc_bytes, api.dma_bytes, api.dma_below_4g));
    let Some(bar) = dev.bar(t, u8::try_from(api.bar).unwrap_or(9)).filter(|b| !b.io) else {
        note(format_args!("DRVM.start file={} res=fail why=bar", c.file));
        return None;
    };
    let s = dev.take_over_nic(t);
    if s != hal::uefi::SUCCESS {
        note(format_args!("DRVM.start file={} res=fail why=take_over status={s:#x}", c.file));
        return None;
    }
    let _ = dev.enable_bus_master(t);
    if api.bar_uc_bytes != 0 {
        let _ = hal::uefi::set_mem_type(t, bar.addr, api.bar_uc_bytes, 0x18);
    }
    let pages = (api.dma_bytes as usize).div_ceil(4096).clamp(1, 4096);
    let Some(dma) = dev.dma_alloc(t, pages) else {
        note(format_args!("DRVM.start file={} res=fail why=dma pages={pages}", c.file));
        let _ = dev.give_back(t);
        return None;
    };
    if api.dma_below_4g != 0 && dma.dev + dma.len() as u64 > 0x1_0000_0000 {
        note(format_args!("DRVM.start file={} res=fail why=dma_above_4g", c.file));
        dma.free(t);
        let _ = dev.give_back(t);
        return None;
    }
    let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<WifiRt>(), false) else {
        note(format_args!("DRVM.start file={} res=fail why=memory", c.file));
        dma.free(t);
        let _ = dev.give_back(t);
        return None;
    };
    // SAFETY: 이 장치의 메모리 BAR 물리 주소(UEFI 는 그대로 매핑).
    let m = unsafe { Mmio::new(bar.addr) };
    let bus = PciBus { dev, t: t as *const BspToken, m, dma, ticks_per_us: tpu };
    let chip = Chip::Blk(crate::wifiblk::Blk::new(c, bus, plan.files));
    let seed = hal::time::tsc();
    let rt = WifiRt { link: WifiLink::new(chip, seed ^ (seed << 21)), pci: Some(dev), watch: Some(drvmgr::wifi::Watch::default()), auto: None, auto_on: false, ip_seen: false };
    let p = mem.as_mut_ptr().cast::<WifiRt>();
    // SAFETY: `start` 와 같다 (0 으로 채운 새 영역, 안 돌려줌, 이 값만 쓴다). 자리가 정해진 뒤 호스트 표 ctx 를 맞춘다.
    let rt: &'static mut WifiRt = unsafe {
        p.write(rt);
        &mut *p
    };
    let Chip::Blk(b) = &mut rt.link.dev else { unreachable!() };
    // 켜다 멈추면 다음 부팅이 이 파일을 건너뛰게 — 바로 앞에 표시, 돌아오면 지움.
    // 그리고 감시 타이머: 열기·켜기가 BLOCK_START_WATCHDOG_S 안에 안 돌아오면 펌웨어가 PC 를 다시 시작한다
    // (사람이 전원을 누르지 않아도 다음 부팅에서 이 블록을 건너뛰고 보호 판·붙박이로 감 — 마스터님 2026-12-18)
    crate::wifiblk::mark_try(t, plan.chip, &c.sha);
    hal::uefi::watchdog_arm(t, BLOCK_START_WATCHDOG_S);
    note(format_args!("DRVM.watchdog file={} on={}s", c.file, BLOCK_START_WATCHDOG_S));
    let r = b.open();
    if r != 0 {
        hal::uefi::watchdog_off(t);
        crate::wifiblk::clear_try(t);
        note(format_args!("DRVM.start file={} res=fail why=open code={r}", c.file));
        crate::wifiblk::mark_bad(t, plan.chip, &c.sha);
        let _ = release(rt, t);
        return None;
    }
    let st = rt.link.dev.start();
    hal::uefi::watchdog_off(t);
    crate::wifiblk::clear_try(t);
    rt.link.dev.bus_detach();
    if st != DevState::Ready {
        note(format_args!("DRVM.start file={} res=fail why=start state={st:?}", c.file));
        crate::wifiblk::mark_bad(t, plan.chip, &c.sha);
        let _ = release(rt, t);
        return None;
    }
    note(format_args!("DRVM.start file={} res=ok mac={:02x?}", c.file, rt.mac()));
    rt.auto = take_boot_join(); // 켜진 뒤에만 가져감 (켜기에 실패한 후보가 계획을 버리지 않게)
    ACTIVE.store(true, Ordering::Relaxed);
    Some(rt)
}

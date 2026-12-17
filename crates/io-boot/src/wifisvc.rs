// made in Kim.T.W. 수정일 : 2026-12-08
//! 무선랜(QCA9377/QCA6174 = `wifi` 크레이트의 ath10k 드라이버, RTL8822CE = rtw 드라이버)을 UEFI 에 붙인다 (3차 W1).
//!
//! 순서: 메인 코어가 `start_mode` 에서 PCI 장치를 찾아 넘겨받고(펌웨어 드라이버 떼기) → BAR0 를 UC 로 → DMA 영역(2 MiB) → 칩을 켠다(리셋·펌웨어·HTC·WMI, 몇 초 — 9.0.23 도 같은 시점에 메인 코어에서
//! 멈춰서 했다) → 성공하면 IO 코어가 `WifiRt::step` 으로 스캔·접속·데이터를 기다리지 않고 진행한다. 실패하면 칩을 끄고(깨우기 해제) 잡은 것을 풀고 펌웨어에 돌려준다 — 에뮬은 계속한다.
//! IP 스택은 USB·PCI 유선과 같은 `net::Net` 이고, 랜카드 자리에 [`WifiRt`](`net::Nic`)가 들어간다(무선이 켜져 있으면 유선은 쓰지 않는다 — 9.0.23 처럼 한쪽만 켠다).
//! 펌웨어 호출(PCI 설정 공간)은 켜는 동안(메인 코어)만 하고, 그 뒤 IO 코어는 MMIO·DMA 메모리·포트만 만진다.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hal::BspToken;
use hal::mmio::Mmio;
use hal::uefi::bus::{DmaBuf, PciDev};
use wifi::ath10k::{Ath10k, Bus, Files};
use wifi::dev::{AssocState, DevState, KeyInfo, LinkState, LogSink, WifiDev, WifiLink};
use wifi::dot11::{Ap, ApList};
use wifi::rtw::{self, Rtw};

/// 무선을 켤 때 쓰는 파일 (USB 의 `DRV\ATH10K\firmware-6.bin`·`board-2.bin`을 부팅 전에 읽어 둔 것)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WifiSetup {
    pub fw: &'static [u8],
    pub board2: &'static [u8],
}

/// DMA 영역 쪽 수 (9.0.23 `512u * 4096u`)
const DMA_PAGES: usize = 512;
/// ath10k 가 알아보는 장치 번호 (QCA9377·QCA6174 …)
/// RTL8822CE (rtw88)
const RTW_VENDOR: u16 = 0x10EC;
const RTW_DEVICE: u16 = 0xC822;
const DEVICES: [u16; 5] = [0x0042, 0x003E, 0x0040, 0x0041, 0x0046];

/// RTL8822CE 펌웨어·PHY 표 (USB 의 `DRV\\rtw8822c_fw.bin`·`rtw8822c_phy.bin` 을 부팅 전에 읽어 둔 것). 셸이 `set_rtw_files` 로 건넨다 — 비어 있으면 RTL 칩은 안 켠다.
static RTW_FW: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));
static RTW_PHY: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));

/// RTL8822CE 용 파일을 건넨다 (`start` 보다 먼저, 메인 코어에서). 둘 다 `'static`(프로그램 끝까지 안 풀리는 메모리)이어야 한다.
pub fn set_rtw_files(fw: &'static [u8], phy: &'static [u8]) {
    RTW_FW.0.store(fw.as_ptr() as usize, Ordering::Relaxed);
    RTW_FW.1.store(fw.len(), Ordering::Relaxed);
    RTW_PHY.0.store(phy.as_ptr() as usize, Ordering::Relaxed);
    RTW_PHY.1.store(phy.len(), Ordering::Relaxed);
}

fn rtw_slice(a: &(AtomicUsize, AtomicUsize)) -> &'static [u8] {
    let (p, n) = (a.0.load(Ordering::Relaxed), a.1.load(Ordering::Relaxed));
    if p == 0 || n == 0 {
        return &[];
    }
    // SAFETY: `set_rtw_files` 가 건넨 `'static` 조각의 주소·길이 그대로다(둘을 같이 쓰고, 메인 코어가 `start` 전에 한 번만 건넨다).
    unsafe { core::slice::from_raw_parts(p as *const u8, n) }
}

/// 무선이 켜져 있나(칩이 `Ready`) — 셸이 어느 창을 쓸지 가리는 데
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// 칩 이름은 정해져 있다
pub(crate) const CHIP_NAME: &str = "Qualcomm QCA9377 (Wi-Fi)";
pub(crate) const CHIP_NAME_RTW: &str = "Realtek RTL8822CE (Wi-Fi)";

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
    fn fence(&mut self) {
        // SAFETY: 순서 울타리.
        unsafe { core::arch::x86_64::_mm_mfence() };
    }
    fn detach(&mut self) {
        self.t = core::ptr::null();
    }
}

/// RTL8822CE 가 보는 버스: 레지스터는 BAR2(MMIO)에서 8·16·32 비트로, DMA·시계는 ath10k 와 같은 것을 쓴다. PCI 설정 공간·포트는 안 쓴다.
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

/// 켜진 칩 드라이버: QCA(ath10k) 또는 Realtek(rtw). `WifiLink` 가 이 하나를 다룬다.
#[allow(clippy::large_enum_variant)] // 할당자가 없고 켠 무선은 통째로 한 번 잡은 페이지에 들어간다 — 상자로 감쌀 곳이 없다
pub(crate) enum Chip {
    Ath(Ath10k<'static, PciBus>),
    Rtw(Rtw<'static, PciBus>),
}

impl Chip {
    /// 칩을 켠다(막고 끝까지 — 메인 코어, 부팅 중)
    fn start(&mut self) -> DevState {
        match self {
            Chip::Ath(c) => c.start(),
            Chip::Rtw(c) => c.start(),
        }
    }
    fn bus_detach(&mut self) {
        if let Chip::Ath(c) = self {
            c.bus_detach();
        }
    }
    fn power_off(&mut self) {
        match self {
            Chip::Ath(c) => c.power_off(),
            Chip::Rtw(c) => c.power_off(),
        }
    }
    fn into_bus(self) -> PciBus {
        match self {
            Chip::Ath(c) => c.into_bus(),
            Chip::Rtw(c) => c.into_bus(),
        }
    }
}

impl WifiDev for Chip {
    fn name(&self) -> &'static str {
        match self {
            Chip::Ath(c) => c.name(),
            Chip::Rtw(c) => c.name(),
        }
    }
    fn mac(&self) -> [u8; 6] {
        match self {
            Chip::Ath(c) => c.mac(),
            Chip::Rtw(c) => c.mac(),
        }
    }
    fn poll(&mut self, now: u32) {
        match self {
            Chip::Ath(c) => c.poll(now),
            Chip::Rtw(c) => c.poll(now),
        }
    }
    fn state(&self) -> DevState {
        match self {
            Chip::Ath(c) => c.state(),
            Chip::Rtw(c) => c.state(),
        }
    }
    fn scan_start(&mut self) -> bool {
        match self {
            Chip::Ath(c) => c.scan_start(),
            Chip::Rtw(c) => c.scan_start(),
        }
    }
    fn scanning(&self) -> bool {
        match self {
            Chip::Ath(c) => c.scanning(),
            Chip::Rtw(c) => c.scanning(),
        }
    }
    fn aps(&self) -> &ApList {
        match self {
            Chip::Ath(c) => c.aps(),
            Chip::Rtw(c) => c.aps(),
        }
    }
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        match self {
            Chip::Ath(c) => c.assoc_start(ap, ssid),
            Chip::Rtw(c) => c.assoc_start(ap, ssid),
        }
    }
    fn assoc_state(&self) -> AssocState {
        match self {
            Chip::Ath(c) => c.assoc_state(),
            Chip::Rtw(c) => c.assoc_state(),
        }
    }
    fn install_key(&mut self, k: &KeyInfo) -> bool {
        match self {
            Chip::Ath(c) => c.install_key(k),
            Chip::Rtw(c) => c.install_key(k),
        }
    }
    fn port_open(&mut self, open: bool) {
        match self {
            Chip::Ath(c) => c.port_open(open),
            Chip::Rtw(c) => c.port_open(open),
        }
    }
    fn disassoc(&mut self) {
        match self {
            Chip::Ath(c) => c.disassoc(),
            Chip::Rtw(c) => c.disassoc(),
        }
    }
    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        match self {
            Chip::Ath(c) => c.tx_eth(eth),
            Chip::Rtw(c) => c.tx_eth(eth),
        }
    }
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        match self {
            Chip::Ath(c) => c.rx_eth(buf),
            Chip::Rtw(c) => c.rx_eth(buf),
        }
    }
    fn link_note(&mut self, st: LinkState, ap: &wifi::dot11::Ap) {
        match self {
            Chip::Ath(c) => c.link_note(st, ap),
            Chip::Rtw(c) => c.link_note(st, ap),
        }
    }

    fn link_lost(&self) -> bool {
        match self {
            Chip::Ath(c) => c.link_lost(),
            Chip::Rtw(c) => c.link_lost(),
        }
    }
}

/// 켜져 있는 무선: 접속을 이끄는 공통 계층(`WifiLink`)이 칩을 소유한다.
pub(crate) struct WifiRt {
    pub(crate) link: WifiLink<Chip>,
    pci: PciDev,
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
            Chip::Rtw(_) => CHIP_NAME_RTW,
        }
    }

    pub(crate) fn mac(&self) -> [u8; 6] {
        self.link.dev.mac()
    }

    /// IO 코어가 반복마다 부른다(기다리지 않음)
    pub(crate) fn step(&mut self, now_ms: u64) {
        self.link.step(now_ms as u32);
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

    pub(crate) fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        self.link.connect(ssid, pass)
    }

    pub(crate) fn disconnect(&mut self) {
        self.link.disconnect();
    }

    /// 칩을 멈춘다(DMA 를 끊는다): 콜드 리셋 비트를 켜 둔다. IO 코어가 끝날 때.
    pub(crate) fn stop(&mut self) {
        self.link.disconnect();
        self.link.dev.power_off();
    }

    /// 돌려준다(칩은 이미 `stop` 됨): DMA 풀기 + 펌웨어 드라이버 다시 붙이기
    pub(crate) fn free(self, t: &BspToken) -> hal::uefi::Status {
        let WifiRt { link, pci } = self;
        let bus = link.into_dev().into_bus();
        bus.dma.free(t);
        pci.give_back(t)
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
    // Realtek RTL8822CE(10EC:C822) 를 먼저 본다 — 파일이 건네졌고 장치가 있을 때만. 없으면 QCA.
    let (rtw_fw, rtw_phy) = (rtw_slice(&RTW_FW), rtw_slice(&RTW_PHY));
    let rtl = pcis.iter().flatten().find(|p| p.vendor == RTW_VENDOR && p.device == RTW_DEVICE).copied();
    let is_rtw = rtl.is_some() && !rtw_fw.is_empty() && !rtw_phy.is_empty();
    if rtl.is_some() && !is_rtw {
        note(format_args!("wifi: RTL8822CE found but DRV\\rtw8822c_fw.bin / rtw8822c_phy.bin missing - Wi-Fi stays off"));
        if !pcis.iter().flatten().any(|p| p.vendor == 0x168C && DEVICES.contains(&p.device)) {
            return None;
        }
    }
    let found = if is_rtw { rtl } else { pcis.iter().flatten().find(|p| p.vendor == 0x168C && DEVICES.contains(&p.device)).copied() };
    let Some(dev) = found else {
        note(format_args!("wifi: no QCA6174/QCA9377 (168C:0042 ...) or RTL8822CE (10EC:C822) PCI device - Wi-Fi stays off"));
        return None;
    };
    note(format_args!("wifi: {} {:04x}:{:04x} at {}:{}.{}", if is_rtw { "RTL" } else { "QCA" }, dev.vendor, dev.device, dev.bus, dev.dev, dev.func));
    if !is_rtw && ws.fw.is_empty() {
        note(format_args!("wifi: DRV\\ATH10K\\firmware-6.bin not found - Wi-Fi stays off"));
        return None;
    }
    // 레지스터 BAR: QCA 는 BAR0, RTL8822CE 는 BAR2(BAR0 는 I/O 창)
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
    let _ = hal::uefi::set_mem_type(t, bar.addr, if is_rtw { 0x1_0000 } else { 0x20_0000 }, 0x18);
    let Some(dma) = dev.dma_alloc(t, DMA_PAGES) else {
        note(format_args!("wifi: DMA buffer ({} pages) failed", DMA_PAGES));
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
    let chip: Chip = if is_rtw {
        Chip::Rtw(Rtw::new(bus, rtw::Files { fw: rtw_fw, phy: rtw_phy }))
    } else {
        Chip::Ath(Ath10k::new(bus, Files { fw: ws.fw, board2: ws.board2 }))
    };
    let seed = hal::time::tsc();
    let rt = WifiRt { link: WifiLink::new(chip, seed ^ (seed << 21)), pci: dev };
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

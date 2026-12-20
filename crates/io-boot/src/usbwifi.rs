// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 무선 동글 블록(.DRV, `DRV\WIFI\MT7610U\`) 을 켜고 IO 코어에서 돌리는 곳.
//!
//! - 셸이 부팅 때 블록을 올려 [`set_usb_wifi_block`] 으로 건넨다 (메인 코어, USB 를 넘겨받기 전).
//! - `start_mode` 가 USB 를 열거한 뒤 동글 길([`UsbWifiPipe`])이 있으면, PCIe 블록과 같이 **메인 코어·부팅 중**에
//!   "시도 중" 표시 + 30 초 감시 타이머를 걸고 1·2 단계(펌웨어·MAC/BBP/RF)를 걸음으로 돌린다. 걸음 하나는 블록 호출 예산
//!   (`drvmgr::usbwifi`: 제어 64·벌크 16 번, 60 ms) 안이다.
//! - 켜진 뒤(찾기·접속·데이터)는 IO 코어가 `net_step` 에서 걸음마다 USB 손잡이를 잠깐 걸어(`bind`) 부른다 — MSX·소리는 기다리지 않는다.
//! - 결과(없음·켜짐·실패·지킴이 결론)는 원자 값 하나로 셸에 ([`usb_wifi_result`]). 셸이 `PCMEM.INI` 에 비동기로 적는다.

use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use drvabi::PciId;
use drvmgr::usbwifi::{UsbWifiBlock, UsbWifiDev};
use drvmgr::wifi::Verdict;
use io_usb::xhci::Xhci;
use io_usb::xhci::wifipipe::UsbWifiPipe;
use wifi::dev::{AssocState, DevState, KeyInfo, LinkState, WifiDev};
use wifi::dot11::{Ap, ApList};

/// 셸이 올려 둔 USB 무선 블록 (부팅 동안 한 번)
pub struct UsbWifiPlan {
    /// `open` 까지 마친 블록
    pub blk: &'static UsbWifiBlock,
    /// 블록이 맡는 USB `vid:pid`
    pub ids: &'static [PciId],
    /// 파일 이름 (`MT7610U_v1.DRV`)
    pub file: &'static str,
    /// 장치 목록에 보일 이름
    pub label: &'static str,
    pub sha: [u8; 32],
    /// 셸이 고른 무선 카드가 이 동글이다 → PCIe 무선은 켜지 않는다 (동글이 안 되면 같은 부팅에서 PCIe 로)
    pub chosen: bool,
}

/// "시도 중"·"안 되는 파일" 표시의 칩 열쇠 — USB 동글은 PCI 번호가 없어 (0, 0) (셸 `drvboot` 과 같은 값)
pub const USB_WIFI_KEY: (u16, u16) = (0, 0);

static PLAN: AtomicPtr<UsbWifiPlan> = AtomicPtr::new(core::ptr::null_mut());

/// 셸이 부르는 곳: USB 무선 블록을 건넨다 (`start_mode` 앞, 메인 코어)
pub fn set_usb_wifi_block(p: &'static UsbWifiPlan) {
    PLAN.store(core::ptr::from_ref(p).cast_mut(), Ordering::Release);
}

pub(crate) fn plan() -> Option<&'static UsbWifiPlan> {
    // SAFETY: `set_usb_wifi_block` 이 넣은 'static 값 (또는 널)
    unsafe { PLAN.load(Ordering::Acquire).as_ref() }
}

/// 블록 안 기록 줄 → 시험판 기록 (블록 호출은 부팅 땐 메인 코어, 그 뒤엔 IO 코어 한 곳에서만 — 줄 통로의 쓰는 쪽은 늘 하나)
pub fn usb_wifi_log(b: &[u8]) {
    let _ = b;
}

// ---------------------------------------------------------------- 결과 (셸이 읽음)
/// 하위 8 비트 = 상태 ([`St`]), 8~15 = 지킴이 결론 (0 아직 1 됨 2 칩실패 3 공유기못봄 4 IP못받음), 16~31 = 실패 코드
static RESULT: AtomicU32 = AtomicU32::new(0);

/// USB 무선 블록 상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum St {
    /// 아직 (IO 쪽이 안 정함)
    Pending,
    /// 동글이 없거나 맡지 않는 동글 — 블록을 안 씀 (결과를 적지 않음)
    NotUsed,
    /// 1·2 단계를 마치고 켜졌다
    Ready,
    /// 켜기 실패 (이 PC 에서 안 되는 파일로 적힘)
    Failed,
}

/// 셸이 보는 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbWifiResult {
    pub st: St,
    /// 지킴이 결론 (0 = 아직)
    pub verdict: u8,
    pub code: u16,
}

pub fn usb_wifi_result() -> UsbWifiResult {
    let v = RESULT.load(Ordering::Acquire);
    let st = match v & 0xFF {
        1 => St::NotUsed,
        2 => St::Ready,
        3 => St::Failed,
        _ => St::Pending,
    };
    UsbWifiResult { st, verdict: (v >> 8) as u8, code: (v >> 16) as u16 }
}

pub(crate) fn set_state(st: St, code: u16) {
    let s = match st {
        St::Pending => 0,
        St::NotUsed => 1,
        St::Ready => 2,
        St::Failed => 3,
    };
    let old = RESULT.load(Ordering::Relaxed);
    RESULT.store((old & 0xFF00) | s | u32::from(code) << 16, Ordering::Release);
}

pub(crate) fn set_verdict(v: Verdict) {
    let c: u32 = match v {
        Verdict::Good => 1,
        Verdict::DevFailed => 2,
        Verdict::NoAps => 3,
        Verdict::NoIp => 4,
    };
    RESULT.fetch_or(c << 8, Ordering::Release);
}

// ---------------------------------------------------------------- 칩 (WifiDev)
/// 켠 USB 동글: 블록 바꾸개 + USB 길. 컨트롤러 손잡이는 걸음 동안만 걸린다 ([`Self::bind`])
pub(crate) struct UsbChip {
    pub(crate) dev: UsbWifiDev,
    pub(crate) pipe: UsbWifiPipe,
    x: *mut Xhci,
    begun: bool,
    pub(crate) label: &'static str,
}

impl UsbChip {
    pub(crate) fn new(dev: UsbWifiDev, pipe: UsbWifiPipe, label: &'static str) -> Self {
        Self { dev, pipe, x: core::ptr::null_mut(), begun: false, label }
    }
    /// 이 걸음 동안 쓸 컨트롤러 (같은 코어, 걸음이 끝나면 [`Self::unbind`])
    pub(crate) fn bind(&mut self, x: &mut Xhci) {
        self.x = x;
    }
    pub(crate) fn unbind(&mut self) {
        self.x = core::ptr::null_mut();
    }
    /// 막고 켜기는 쓰지 않는다 (켜기는 `poll` 걸음으로만) — 지금 상태만
    pub(crate) fn start(&mut self) -> DevState {
        self.state()
    }
    /// 끄기: 접속만 끊는다 (동글 자체는 컨트롤러를 멈출 때 USB 가 끊김)
    pub(crate) fn power_off(&mut self) {
        self.run(UsbWifiDev::disassoc);
    }
    /// 손잡이가 걸려 있고 동글이 살아 있으면 USB 를 쓰게, 아니면 USB 없이 (블록 바꾸개가 "안 됨" 값을 돌려줌)
    fn run<R>(&mut self, f: impl FnOnce(&mut UsbWifiDev) -> R) -> R {
        let Self { dev, pipe, x, .. } = self;
        if x.is_null() || pipe.is_gone() {
            return f(dev);
        }
        // SAFETY: `bind` 가 이 걸음 동안 건 컨트롤러 (같은 코어, 걸음 끝에 `unbind`). 다른 곳은 그동안 이 칸을 만지지 않는다
        let x = unsafe { &mut **x };
        let mut io = pipe.io(x);
        dev.with_io(&mut io, f)
    }
}

impl WifiDev for UsbChip {
    fn name(&self) -> &'static str {
        self.dev.name()
    }
    fn mac(&self) -> [u8; 6] {
        self.dev.mac()
    }
    fn poll(&mut self, now: u32) {
        if !self.begun {
            self.begun = self.run(UsbWifiDev::begin);
            if !self.begun {
                return;
            }
        }
        self.run(|d| d.poll(now));
    }
    fn state(&self) -> DevState {
        if self.pipe.is_gone() {
            return DevState::Failed(98);
        }
        self.dev.state()
    }
    fn scan_start(&mut self) -> bool {
        self.run(UsbWifiDev::scan_start)
    }
    fn scanning(&self) -> bool {
        self.dev.scanning()
    }
    fn aps(&self) -> &ApList {
        self.dev.aps()
    }
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        self.run(|d| d.assoc_start(ap, ssid))
    }
    fn assoc_state(&self) -> AssocState {
        self.dev.assoc_state()
    }
    fn install_key(&mut self, k: &KeyInfo) -> bool {
        self.run(|d| d.install_key(k))
    }
    fn port_open(&mut self, open: bool) {
        self.run(|d| d.port_open(open));
    }
    fn disassoc(&mut self) {
        self.run(UsbWifiDev::disassoc);
    }
    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        self.run(|d| d.tx_eth(eth))
    }
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        self.run(|d| d.rx_eth(buf))
    }
    fn link_lost(&self) -> bool {
        self.pipe.is_gone() || self.dev.link_lost()
    }
    fn link_note(&mut self, st: LinkState, ap: &Ap) {
        self.dev.link_note(st, ap);
    }
}

/// MAC 뒤 세 바이트를 가린 글 (기록용)
pub(crate) struct MacMasked(pub [u8; 6]);

impl core::fmt::Display for MacMasked {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:02x}:{:02x}:{:02x}:**:**:**", self.0[0], self.0[1], self.0[2])
    }
}

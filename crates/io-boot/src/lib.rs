// made in Kim.T.W. 수정일 : 2026-12-30
//! 예약 코어 파일 서비스 켜기·끄기 (UEFI): 에뮬 껍데기(S1)와 시험 프로그램이 같이 쓰는 "한 번에 켜는" 묶음.
//!
//! [`Storage::start`]:
//! 1. USB 저장장치**만** 있는 xHCI 컨트롤러를 고른다(방법 ⓪ — 키보드·허브·마우스 같은 다른 USB 장치가 같이 있으면 건드리지 않는다)
//! 2. 그 컨트롤러를 넘겨받고(펌웨어 드라이버는 떼어짐) 디스크 위의 FAT/exFAT 를 연다(`fs::volume::Volume`)
//! 3. 메인이 아닌 코어 하나(예약 코어)에서 `io-svc` 서버를 돌린다
//!
//! [`Storage::start_boot`] 는 같은 일을 **부팅 USB 가 달린 컨트롤러**에 한다(키보드·마우스·허브가 같이 있어도 된다 — 우리 드라이버가 아는 것만 있으면).
//! 키보드·마우스는 IO 코어가 살펴서 사건을 링으로 메인에 넘긴다([`Storage::poll_key_report`]·[`Storage::poll_mouse`]) —
//! 컨트롤러는 한 코어만 만져야 하므로 메인이 직접 읽지 않는다. 넘겨받은 뒤에는 펌웨어의 부팅 볼륨·키 입력이 **더 안 된다**
//! (파일은 서비스로, 키는 이 링으로) — 껍데기는 필요한 것을 펌웨어로 다 읽은 뒤에 켜야 한다.
//!
//! 그다음 메인은 [`Storage::client`] 로 요청만 넣는다(기다리지 않음). [`Storage::stop`] 은 서비스를 멈추고 컨트롤러를 펌웨어에 돌려준다.
//! 쓰기는 기본으로 **막혀 있다**([`Storage::allow_writes`] 로 명시적으로 켠다).
//!
//! 네트워크(N3): 같은 컨트롤러에 USB 랜(Realtek·CDC-ECM)이 있고 [`NetSetup`] 을 주면 IO 코어가 랜카드와 IP 스택(`net::Net`)도 돌리고, 메인은
//! [`Storage::take_net`] 으로 받은 [`NetProxy`] 를 MSX 네트워크 카트리지의 호스트로 쓴다(요청 → IO 코어 → 답). 알릴 일은 [`Storage::net_event`].
#![no_std]

use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use fs::volume::Volume;
use fs::{BlockRead, BlockWrite, IoError};
use hal::BspToken;
use hal::uefi::blk::{BlockDev, Bus, block_devices};
use hal::uefi::bus::{PciDev, UsbIface, device_path, path_is_under, pci_devices, usb_interfaces};
use hal::uefi::{Mp, Status};
use rt_sched::ring::{Consumer, Producer, SpscRing};
use usb_host::hid::MouseEvent;
use usb_host::padmap::{Kind as PadKind, PadState};
use io_svc::blockio::{BlockClient, BlockServer, BlockShared, Step as BlkStep};
use io_svc::filedev::{FileDev, Lend};
use io_svc::stall::StallWatch;
use io_svc::{Client, Server, Shared, Store};
use io_usb::blk::UsbDisk;
use io_usb::xhci::{Attach, Holder, Kbd, Midi, Mouse, Msc, Nic as UsbNic, Pad, Replug, StickEvent, Takers, Xhci};
use nic_pci::uefi::PciNic;

mod audiosvc;
mod camsvc;
pub use camsvc::{PIXELS as CAMERA_PIXELS, camera};
pub mod iostat;
/// 무선이 공유기와 붙는 중 (진단판: 이 동안 펌웨어 변수 쓰기를 미룸)
pub fn wifi_connecting() -> bool {
    wifi::dev::CONNECTING.load(Ordering::Relaxed)
}
mod lanblk;
mod netsvc;
mod usbwifi;
mod wifiblk;
mod wifisvc;
pub use audiosvc::{AudioPort, OutDiag as AudioOutDiag, set_usb_sound_hook};
pub use lanblk::{LanPlan, LanResult, lan_block_result, lan_present, lan_try_guard, set_lan_block};
pub use nic_pci::uefi::LanBlockInit;
pub use usbwifi::{St as UsbWifiSt, USB_WIFI_KEY, UsbWifiPlan, UsbWifiResult, set_usb_wifi_block, usb_wifi_log, usb_wifi_result};
pub use wifiblk::{BlockCand, BlockPlan, set_wifi_block, wifi_block_result, wifi_block_used};
pub use wifisvc::{WifiPresent, is_wifi_dev, set_wifi_card, wifi_card_name, wifi_cards, wifi_present};
pub use io_usb::xhci::mouse_raw as usb_mouse_raw; // 시험판: USB 마우스 처음 보고들 (M590 진단)
pub use wifisvc::{set_wifi_boot, wifi_fast_take};
/// 부팅 자동 접속 계획·빠른 다시 접속 기억 글 (셸이 만들고 읽음)
pub use wifi::auto as wifi_auto;
pub use wifisvc::{IWL_CHIPS, IwlChip, MT_CHIPS, RTW_CHIPS, WifiAp, WifiSetup, set_iwl_files, set_mt_files, set_rtw_files, WifiStatus, is_active as wifi_active};
pub use net::{LastLease, Manual};
pub use netsvc::{NetProxy, NetStatus};

/// 한 번에 주고받는 데이터 최대 바이트(= 블록 캐시의 블록 크기).
pub const CH: usize = 65536;
/// 큰 파일 모음 버퍼 크기(S2d 상태 저장 — 카트리지 16 MiB + 매퍼 RAM 4 MiB 기계까지)
pub const STAGE: usize = 32 << 20;
/// 대기할 수 있는 요청 수.
pub const Q: usize = 8;
/// 메인 코어가 쓰는 요청 손잡이 종류.
pub type Svc = Client<'static, CH, Q>;

static SH: Shared<CH, Q> = Shared::new();
/// IO 코어가 읽은 키·마우스 사건을 메인에 넘기는 링.
/// 키보드 원본 보고(8 바이트: 수식 키·예약·키 6개) — 해석은 받는 쪽이 한다.
static KEYS: SpscRing<[u8; 8], 64> = SpscRing::new();
static MICE: SpscRing<MouseEvent, 64> = SpscRing::new();
/// 게임패드·조이스틱 상태(해석한 것 — 장치 종류와 함께). 메인이 최신 것만 보면 된다.
static PADS: SpscRing<(PadKind, PadState), 16> = SpscRing::new();
/// USB MIDI 보내기(메인 → IO 코어, MIDI 바이트 흐름)·받기(IO 코어 → 메인).
static MIDI_TX: SpscRing<u8, 2048> = SpscRing::new();
static MIDI_RX: SpscRing<u8, 1024> = SpscRing::new();

/// 켜지 못한 이유. `NoController`·`NoMp`·`NoCore` 는 아무것도 건드리지 않았다는 뜻(펌웨어 그대로).
#[derive(Debug)]
pub enum StartError {
    /// USB 저장장치만 있는 xHCI 컨트롤러가 없다
    NoController,
    NoMp,
    /// 메인 말고 쓸 수 있는 코어가 없다
    NoCore,
    /// 컨트롤러를 못 넘겨받았다(펌웨어에 돌려줬다)
    TakeOver(io_usb::xhci::Error),
    /// 넘겨받았지만 저장장치를 못 찾았다(돌려줬다)
    NoStorage { unsupported: u8 },
    /// FAT/exFAT 를 못 열었다(돌려줬다)
    Mount(fs::Error),
    /// 이미 한 번 켰다
    AlreadyStarted,
    /// 부팅 USB 가 쓰지 않고 둔 USB3 허브 뒤에 있다 — 돌려줬다 (모르는 장치는 이유가 안 됨: 그냥 지나침)
    UnsupportedDevices { unsupported: u8 },
    /// 부팅 장치가 USB 디스크가 아니거나 어느 컨트롤러 밑인지 못 찾았다
    NoBootController,
    /// 예약 코어가 제때 시작하지 않았다(컨트롤러는 펌웨어에 돌려줬다 — 코어가 뒤늦게 와도 아무것도 만지지 않고 끝난다)
    CoreStart,
}

/// 끄지 못한 이유.
#[derive(Debug)]
pub enum StopError {
    /// IO 코어가 제시간에 멈추지 않았다(컨트롤러는 그대로 둠 — 재부팅하면 복구)
    CoreStuck,
}

/// `Storage::stop` 의 각 기다림 상한 (µs): IO 코어가 **움직이는 동안**은 예전처럼 길게 기다린다 (끝낼 때 데이터가 깨지는 것이 멈춤보다 나쁨)
pub const STOP_HARD_US: u64 = 30_000_000;
/// 진행 표지가 이만큼 안 바뀌면 IO 코어가 멈춘 것으로 보고 끊는다 (µs). USB 전송 한 번의 제한이 5 초이고 그 뒤 끝점 복구와
/// 다시 시도가 이어질 수 있으며(그 사이 표지가 안 오를 수 있음), 소리·카메라 정리도 한 구간에서 오래 걸릴 수 있다.
/// 멈춤 오탐은 쓰는 도중 끝내 데이터를 깨므로 5 초+복구보다 훨씬 긴 20 초로 둔다.
pub const STOP_STALL_US: u64 = 20_000_000;

/// 쓰기를 허락하는 깃발. 꺼져 있으면 `Msc` 가 WRITE 를 거절한다(읽기 전용).
static WRITES_OK: AtomicBool = AtomicBool::new(false);

/// USB 디스크에 쓰기를 허락한다(기본은 막힘). 필요한 파일만 쓰는 호출 쪽이 책임진다.
/// (요청 손잡이를 빌려 쓰는 동안에도 부를 수 있게 [`Storage`] 의 메서드가 아니라 자유 함수다.)
pub fn allow_writes() {
    WRITES_OK.store(true, Ordering::Release);
}

/// 마지막 USB 쓰기가 쓰기 보호 장치 때문에 실패했는가 (저장 실패의 이유를 "쓰기 보호"로 알리는 데 쓴다)
pub fn write_protected() -> bool {
    io_usb::blk::WRITE_PROTECTED.load(Ordering::Relaxed)
}

/// 컨트롤러와 저장장치를 통째로 가진 디스크(IO 코어로 옮겨 간다).
struct OwnDisk {
    x: Xhci,
    m: Msc,
}

impl BlockRead for OwnDisk {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        UsbDisk { x: &mut self.x, m: &mut self.m }.read(lba, buf)
    }
}

impl BlockWrite for OwnDisk {
    fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), IoError> {
        if WRITES_OK.load(Ordering::Acquire) {
            self.m.enable_writes();
        }
        UsbDisk { x: &mut self.x, m: &mut self.m }.write(lba, buf)
    }
    fn flush(&mut self) -> Result<(), IoError> {
        UsbDisk { x: &mut self.x, m: &mut self.m }.flush()
    }
}

/// 둘째 USB 메모리의 디스크: 컨트롤러와 장치는 [`IoState`] 가 갖고, 일하는 동안에만 가리켜 준다. 읽기 전용.
struct Lent {
    x: *mut Xhci,
    m: *mut Msc,
}

impl Lent {
    const NONE: Self = Self { x: core::ptr::null_mut(), m: core::ptr::null_mut() };
}

impl BlockRead for Lent {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        // SAFETY: `lend2` 가 IO 코어에서 방금 만든 포인터를 넣고 일이 끝나면 비운다. 그 사이 다른 곳은 컨트롤러·장치를 만지지 않는다.
        match unsafe { (self.x.as_mut(), self.m.as_mut()) } {
            (Some(x), Some(m)) => UsbDisk { x, m }.read(lba, buf),
            _ => Err(IoError),
        }
    }
}

impl BlockWrite for Lent {
    fn write(&mut self, _lba: u64, _buf: &[u8]) -> Result<(), IoError> {
        Err(IoError)
    }
    fn flush(&mut self) -> Result<(), IoError> {
        Ok(())
    }
}

/// 둘째 USB 메모리: 장치 손잡이(처음부터 잡아 둠), 연 볼륨, 지켜보기 상태
#[derive(Default)]
struct Second {
    m: Option<Msc>,
    vol: Option<Volume<Lent>>,
    replug: Replug,
}

/// 둘째 볼륨을 한 번의 일 동안만 쓴다. 장치나 볼륨이 없으면 `NotFound`.
fn lend2<R>(x: &mut Xhci, two: &mut Second, f: impl FnOnce(&mut Volume<Lent>) -> Result<R, fs::Error>) -> Result<R, fs::Error> {
    let (Some(m), Some(v)) = (two.m.as_mut().filter(|m| m.attached()), two.vol.as_mut()) else { return Err(fs::Error::NotFound) };
    *v.disk_mut() = Lent { x, m };
    let r = f(v);
    *v.disk_mut() = Lent::NONE;
    r
}

/// 둘째 USB 에 붙은 장치의 볼륨을 연다(FAT/exFAT 가 아니면 `None`)
fn mount2(x: &mut Xhci, m: &mut Msc) -> Option<Volume<Lent>> {
    let mut v = Volume::mount(Lent { x, m }).ok()?;
    *v.disk_mut() = Lent::NONE;
    Some(v)
}

/// 걸음 저장의 걸음 종류 수 (0 검사, 1 자료, 2 확정, 3 전환, 4 옛것 풀기)
pub const SAVE_STAGES: usize = 5;
/// 걸음 저장: 종류마다 걸음 수와 가장 오래 걸린 걸음(시계 틱 ÷ 1024) — 진단 기록 `save steps` 줄
pub static SAVE_STEP_N: [AtomicU32; SAVE_STAGES] = [const { AtomicU32::new(0) }; SAVE_STAGES];
pub static SAVE_STEP_MAX: [AtomicU32; SAVE_STAGES] = [const { AtomicU32::new(0) }; SAVE_STAGES];

/// 둘째 USB 메모리의 경로 머리 (`2:` 또는 `2:/…`). 이 머리가 붙은 요청만 둘째로 간다.
pub const DRIVE2: &str = "2:";

fn on_second(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(DRIVE2)?;
    if rest.is_empty() { Some("") } else { rest.strip_prefix('/') }
}

/// 파일 서비스가 보는 저장소: 경로 머리로 부팅 USB 와 둘째 USB 를 나눈다. 둘째는 읽기만.
struct Drives<'a> {
    boot: &'a mut Volume<OwnDisk>,
    two: &'a mut Second,
}

const READ_ONLY: fs::Error = fs::Error::Unsupported("second drive is read only");

impl Store for Drives<'_> {
    fn size(&mut self, path: &str) -> Result<u64, fs::Error> {
        match on_second(path) {
            Some(p) => lend2(&mut self.boot.disk_mut().x, self.two, |v| Store::size(v, p)),
            None => Store::size(self.boot, path),
        }
    }
    fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, fs::Error> {
        match on_second(path) {
            Some(p) => lend2(&mut self.boot.disk_mut().x, self.two, |v| Store::read(v, p, offset, out)),
            None => Store::read(self.boot, path, offset, out),
        }
    }
    fn list(&mut self, path: &str, skip: u32, out: &mut [u8]) -> Result<(u32, usize, bool), fs::Error> {
        match on_second(path) {
            Some(p) => lend2(&mut self.boot.disk_mut().x, self.two, |v| Store::list(v, p, skip, out)),
            None => Store::list(self.boot, path, skip, out),
        }
    }
    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), fs::Error> {
        match on_second(path) {
            Some(_) => Err(READ_ONLY),
            None => Store::save(self.boot, path, data),
        }
    }
    fn save_step(&mut self, path: &str, data: &[u8], job: &mut fs::SaveJob) -> Result<bool, fs::Error> {
        match on_second(path) {
            Some(_) => Err(READ_ONLY),
            None => {
                let stage = usize::from(job.stage()).min(SAVE_STAGES - 1);
                let a = hal::time::tsc();
                let r = Store::save_step(self.boot, path, data, job);
                let t = (hal::time::tsc().wrapping_sub(a) >> 10).min(u64::from(u32::MAX)) as u32;
                SAVE_STEP_N[stage].fetch_add(1, Ordering::Relaxed);
                SAVE_STEP_MAX[stage].fetch_max(t, Ordering::Relaxed);
                r
            }
        }
    }
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), fs::Error> {
        match on_second(path) {
            Some(_) => Err(READ_ONLY),
            None => Store::write_at(self.boot, path, offset, data),
        }
    }
    fn mkdir(&mut self, path: &str) -> Result<(), fs::Error> {
        match on_second(path) {
            Some(_) => Err(READ_ONLY),
            None => Store::mkdir(self.boot, path),
        }
    }
    fn remove(&mut self, path: &str) -> Result<(), fs::Error> {
        match on_second(path) {
            Some(_) => Err(READ_ONLY),
            None => Store::remove(self.boot, path),
        }
    }
}

/// USB 메모리가 빠지거나 꽂힐 때마다 하나씩 는다. 메인은 이 값이 바뀌면 읽어 둔 폴더 목록을 버린다.
static MEDIA_GEN: AtomicU32 = AtomicU32::new(0);

/// 둘째 USB 메모리를 지금 읽을 수 있는가. IO 코어가 쓰고 메인이 읽는다.
static SECOND_IN: AtomicBool = AtomicBool::new(false);

/// 붙어 있는 게임패드 (비트 0 = 첫째, 비트 1 = 둘째). IO 코어가 쓰고 메인이 읽는다.
static PAD_MASK: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn store_pad_mask(a: &Option<Pad>, b: &Option<Pad>) {
    let on = |p: &Option<Pad>| u8::from(p.as_ref().is_some_and(Pad::attached));
    PAD_MASK.store(on(a) | (on(b) << 1), Ordering::Release);
}

/// 넘겨받은 컨트롤러에 지금 붙어 있는 키보드·마우스 (비트 0 = 마우스 하나라도, 비트 1 = 키보드 하나라도). IO 코어가 쓰고 메인이 읽는다.
static INPUT_MASK: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// 키보드·마우스 손잡이 수 (넘겨받을 때 붙어 있던 것 + 켠 뒤 꽂을 것을 위한 빈 손잡이)
const INPUTS: usize = 2;

fn store_input_mask(kbds: &[Option<Kbd>], mice: &[Option<Mouse>]) {
    let m = mice.iter().flatten().any(Mouse::attached);
    let k = kbds.iter().flatten().any(Kbd::attached);
    INPUT_MASK.store(u8::from(m) | (u8::from(k) << 1), Ordering::Release);
}

/// 예약 코어로 넘기는 상태(소유권 이동: 메인이 넣고 → 코어가 쓰고 → 코어가 끝난 뒤 메인이 되찾음).
struct IoState {
    vol: Volume<OwnDisk>,
    /// 부팅 때 연 볼륨의 표식과, USB 메모리를 뺐다 꽂는 것을 지켜보는 상태·다음 살필 시각(TSC)
    vol_ident: u64,
    replug: Replug,
    next_watch: u64,
    /// 부팅 USB 가 "죽음"으로 표시된 것을 이미 본 상태(뽑힘으로 요청이 막 실패했을 때 0.5 초를 기다리지 않고 한 번 바로 살피려고)
    dead_seen: bool,
    two: Second,
    srv: Server<'static, CH, Q>,
    /// 키보드·마우스 손잡이: 넘겨받을 때 붙어 있던 것과 켠 뒤 꽂을 것을 위한 빈 것 (부팅 방식만, 빈 것은 `attached() == false`).
    /// 무선 수신기는 키보드 칸이 장치를 들고 마우스 칸이 같은 슬롯을 같이 쓴다
    kbds: [Option<Kbd>; INPUTS],
    mice: [Option<Mouse>; INPUTS],
    /// USB 메모리 손잡이가 둘 다 차 있을 때 새 키보드·마우스·패드를 잡는 빈 장치 버퍼와 그 지켜보기 상태
    holder: Option<Holder>,
    new_replug: Replug,
    pad: Option<Pad>,
    /// 같은 컨트롤러의 둘째 패드 (포트 B)
    pad2: Option<Pad>,
    midi: Option<Midi>,
    /// 보내기가 한 번 실패하면 더 보내지 않는다(뽑혔거나 멎은 장치가 IO 코어를 계속 붙잡지 않게 — 받기는 계속)
    midi_dead: bool,
    /// USB 오디오(재생) — 같은 컨트롤러에 있고 `Xhci::enable_audio` 로 열거했을 때(소리 백엔드 둘째). 멈춘 채 붙어 있다가 셸이 `AudioPort::start` 로 켠다
    audio: Option<audiosvc::AudioCore>,
    /// USB 카메라 — 같은 컨트롤러에 있을 때. 메인이 켜 달라고 할 때만 돈다
    camera: Option<camsvc::CameraCore>,
    midi_out: Option<Consumer<'static, u8, 2048>>,
    midi_in: Option<Producer<'static, u8, 1024>>,
    pad_tx: Option<Producer<'static, (PadKind, PadState), 16>>,
    key_tx: Option<Producer<'static, [u8; 8], 64>>,
    mouse_tx: Option<Producer<'static, MouseEvent, 64>>,
    /// USB 랜(켰을 때만). `net` 은 유선의 IP 스택, `ionic` 은 그 스택이 부르는 랜카드 손잡이(따로 잡은 메모리 안)
    nic: Option<UsbNic>,
    /// PCI 랜카드(USB 랜이 없을 때) — 유선 IP 스택을 같이 씀. 컨트롤러 없이 IO 코어가 레지스터·메모리만 만진다
    pcinic: Option<PciNic>,
    net: Option<net::Net<'static>>,
    ionic: *mut netsvc::IoNic,
    /// 무선랜 — 유선과 **함께** 돌며 IP 스택(`wnet`)·주소가 따로 (메인 코어가 켠 뒤 IO 코어가 접속·데이터를 기다리지 않고 진행)
    wifi: Option<&'static mut wifisvc::WifiRt>,
    wnet: Option<net::Net<'static>>,
    wionic: *mut netsvc::IoNic,
    /// 지금 인터넷 길이 무선 ([`net::use_wifi`])
    route_wifi: bool,
    ticks_per_us: u64,
}

impl IoState {
    /// 랜카드·IP 스택을 한 걸음 돌린다(받기·타이머) + 메인이 보낸 요청 처리 + 망 상태·알림 공개. 기다리지 않는다.
    fn net_step(&mut self) {
        let p: *mut Self = self;
        // SAFETY: `self` 에서 방금 만든 포인터. 컨트롤러(`vol`)와 `net_step_on` 이 만지는 칸은 겹치지 않는다.
        unsafe { Self::net_step_on(p, &mut (*p).vol.disk_mut().x) }
    }

    /// # Safety
    /// `p` 의 `nic`·`pcinic`·`net`·`ionic`·`wifi`·`wnet`·`wionic`·`route_wifi` 칸을 이 호출 동안 다른 곳이 만지지 않아야 한다(`vol` 은 건드리지 않는다).
    unsafe fn net_step_on(p: *mut Self, x: &mut Xhci) {
        // SAFETY: 함수 조건. 칸 하나씩만 빌린다.
        let (nic, pcinic, net, ionic, wifi, wnet, wionic, route_wifi, ticks_per_us) = unsafe {
            (&mut (*p).nic, &mut (*p).pcinic, &mut (*p).net, &(*p).ionic, &mut (*p).wifi, &mut (*p).wnet, &(*p).wionic, &mut (*p).route_wifi, &(*p).ticks_per_us)
        };
        if net.is_none() && wnet.is_none() {
            return;
        }
        let now_ms = hal::time::tsc() / ((*ticks_per_us).max(1) * 1000);
        // 메인이 보낸 요청이 와 있으면, 아래에서 칩·스택을 돌리는 일(`w.step`·`n.poll`, 한 번에 수 ms) 앞에서 먼저 답한다.
        // 메인은 그동안 스핀으로 기다리므로(MSX 프레임이 멈춤) 요청 → 답 사이를 한 걸음 몫으로 줄인다. 길은 지난 걸음에 정한 것을 그대로 쓴다.
        // 단 프레임을 내보내야 하는 요청(보내기·열기 등)은 랜카드 손잡이를 맞춘 뒤의 뒤쪽 `serve` 에 맡긴다 (여기서는 `IoNic` 이 널이라 보내기가 버려짐 — `pending_early`)
        if netsvc::pending_early() {
            if let Some(w) = wifi.as_deref_mut() {
                w.bind_usb(x);
            }
            netsvc::serve(net.as_mut(), wnet.as_mut(), *route_wifi, wifi.as_deref_mut());
            if let Some(w) = wifi.as_deref_mut() {
                w.unbind_usb();
            }
        }
        // SAFETY: `ionic`·`wionic` 은 `start_mode` 가 잡아 둔 서로 다른 메모리의 `IoNic`(없으면 널)이고 IO 코어만 만진다. 포인터는 이 걸음 동안만 맞춰 두고 끝나면 비운다.
        let (mut io, mut wio) = unsafe { (ionic.as_mut(), wionic.as_mut()) };
        let (wired_on, wifi_on) = netsvc::switches();
        // 끄면 주소까지 지우고(무선은 접속도 끊고), 켜면 주소를 처음부터 받는다. 바뀌었으면 `true`
        let switch = |n: &mut net::Net<'static>, io: &mut netsvc::IoNic, on: bool| {
            let changed = io.set_off(!on);
            if changed {
                if on { n.renew() } else { n.shut() }
            }
            changed
        };
        // 유선
        if let (Some(n), Some(io)) = (net.as_mut(), io.as_deref_mut()) {
            switch(n, io, wired_on);
            if let Some(p) = pcinic.as_mut() {
                io.set_pci(p);
                if p.is_block() && n.diag().1 {
                    lanblk::note_ip(); // 블록으로 켠 유선에서 IP 를 받았다 (셸이 PCMEM.INI 에 "됨" 으로)
                }
            } else if let Some(u) = nic.as_mut() {
                io.set(x, u);
            }
            n.poll(now_ms);
        }
        // 무선: 칩 이벤트·접속 진행(기다리지 않음) + 받기
        // USB 동글이면 이 걸음 동안만 컨트롤러를 건다 (아래 `unbind_usb` 까지 — 찾기·접속·보내기·받기가 모두 이 안)
        if let Some(w) = wifi.as_deref_mut() {
            w.bind_usb(x);
        }
        if let (Some(w), Some(n), Some(io)) = (wifi.as_mut(), wnet.as_mut(), wio.as_deref_mut()) {
            w.step(now_ms);
            if switch(n, io, wifi_on) && !wifi_on {
                w.disconnect();
            }
            io.set_wifi(w);
            n.poll(now_ms);
        }
        // 인터넷 길 고르기: 둘 다 되면 유선, 아니면 되는 쪽. 바뀌면 옛 길의 연결은 끊는다
        let side = |n: &Option<net::Net<'static>>, on: bool| {
            let (link, has_ip) = n.as_ref().map_or((false, false), |n| (n.diag().0, n.diag().1));
            net::SideNow { have: n.is_some(), on, up: link && has_ip }
        };
        let to_wifi = net::use_wifi(side(net, wired_on), side(wnet, wifi_on));
        if to_wifi != *route_wifi {
            if let Some(old) = if *route_wifi { wnet.as_mut() } else { net.as_mut() } {
                old.drop_conns();
            }
            *route_wifi = to_wifi;
            netsvc::ROUTE_WIFI.store(to_wifi, core::sync::atomic::Ordering::Relaxed);
            netsvc::NET_EVENT.store(true, core::sync::atomic::Ordering::Release);
        }
        netsvc::serve(net.as_mut(), wnet.as_mut(), to_wifi, wifi.as_deref_mut());
        // 꺼진 쪽은 주소가 남지 않는다 (켤 때부터 꺼져 있던 수동 주소·창에서 주소 설정을 보낸 뒤도)
        for (n, on) in [(net.as_mut(), wired_on), (wnet.as_mut(), wifi_on)] {
            if let Some(n) = n.filter(|n| !on && n.ipinfo() != [0; 20]) {
                n.shut();
            }
        }
        if let Some(w) = wifi.as_deref_mut() {
            let has_ip = wnet.as_ref().is_some_and(|n| n.diag().1);
            w.watch(now_ms, has_ip);
            w.auto_step(now_ms, wifi_on, has_ip); // 부팅 자동 접속 (칩이 켜지자마자, 메인 고리를 기다리지 않음) + IP 를 준 공유기 기억
            netsvc::publish_wifi(&w.status());
            netsvc::publish_snap(w, wnet.as_mut(), now_ms as u32);
            w.unbind_usb();
        }
        for (i, n) in [net.as_mut(), wnet.as_mut()].into_iter().enumerate() {
            let Some(n) = n else { continue };
            let st = net_core_state(n);
            netsvc::SIDE_STATE[i].store(st, core::sync::atomic::Ordering::Relaxed);
            netsvc::publish_lease(i, n.lease());
            let routed = (i == 1) == to_wifi;
            if routed {
                netsvc::NET_STATE.store(st, core::sync::atomic::Ordering::Relaxed);
            }
            if n.take_event() && routed {
                netsvc::NET_EVENT.store(true, core::sync::atomic::Ordering::Release);
            }
        }
        if let Some(io) = io {
            io.clear();
        }
        if let Some(io) = wio {
            io.clear();
        }
    }

    /// 카메라 한 걸음(켜고 끄기 + 도착한 것 받기). 소리 다음에 부른다.
    fn camera_step(&mut self) {
        if let Some(c) = self.camera.as_mut() {
            c.step(&mut self.vol.disk_mut().x, hal::time::tsc());
        }
    }

    /// USB 오디오 한 걸음(요청 처리 + 주기적 `service`). 기다리지 않는다.
    fn audio_step(&mut self) {
        if let Some(a) = self.audio.as_mut() {
            a.step(&mut self.vol.disk_mut().x, hal::time::tsc());
        }
    }

    /// 붙어 있던 USB 오디오 장치가 빠졌는지 본다 (0.5 초마다). 빠지면 슬롯·버퍼를 정리하고 소리 상태를 비운다. 새로 꽂힌 것은 지켜보기들이 빈 버퍼에 붙인다.
    fn audio_gone_step(&mut self) {
        let Some(a) = self.audio.as_mut() else { return };
        if !a.attached() {
            return;
        }
        let ids = a.slot_mut().dev.as_ref().map(io_usb::xhci::UsbAudio::vendor_product);
        let Some((g, was_running)) = self.vol.disk_mut().x.watch_audio(a.slot_mut()) else { return };
        a.on_detached(was_running);
        for st in [&mut self.replug, &mut self.two.replug, &mut self.new_replug] {
            st.mark_empty(g);
        }
        let _ = ids;
    }

    /// USB 메모리가 빠졌는지·다시 꽂혔는지 0.5 초마다 살핀다. 다시 꽂힌 것이 같은 볼륨이면 읽어 둔 것을 버리고 이어 쓴다(다른 볼륨이면 쓰지 않는다).
    fn stick_step(&mut self) {
        let now = hal::time::tsc();
        // 요청이 뽑힘으로 막 실패해 죽음 표시가 켜졌으면 0.5 초를 기다리지 않고 바로 한 번 살핀다(메인이 USB 를 기다리는 시간을 줄임)
        let dead = {
            let m = &self.vol.disk_mut().m;
            m.is_dead() && m.slot() != 0
        };
        let urgent = dead && !self.dead_seen;
        self.dead_seen = dead;
        if now < self.next_watch && !urgent {
            return;
        }
        self.next_watch = now + self.ticks_per_us.saturating_mul(500_000);
        self.pad_step();
        self.input_step();
        self.audio_gone_step();
        self.second_step();
        self.new_step();
        let d = self.vol.disk_mut();
        let pads = &mut [self.pad.as_mut(), self.pad2.as_mut()];
        let take = &mut Takers { pads, kbds: &mut self.kbds, mice: &mut self.mice, audio: self.audio.as_mut().map(audiosvc::AudioCore::slot_mut) };
        let Some(ev) = d.x.watch_stick(&mut d.m, &mut self.replug, self.two.m.as_ref(), take) else { return };
        if let StickEvent::Device { what, vid, pid } = ev {
            // 부팅 USB 가 빠진 동안 그 자리 지켜보기가 받은 새 장치(저장장치 아님): 저장장치 일로 세지 않는다
            self.device_attached("boot slot", what, vid, pid);
            return;
        }
        MEDIA_GEN.fetch_add(1, Ordering::AcqRel);
        self.srv.forget_cache(); // 읽기 창고: 빠졌거나 다른 것이 꽂혔을 수 있음
        // 시험판 기록: IO 코어에서 만든 줄을 메인이 가져가는 통(무선 기록과 같은 통)
        if ev != StickEvent::Attached {
            STICK_OUT.store(true, Ordering::Release);
            return;
        }
        self.vol.forget_cache();
        let ident = self.vol.ident();
        let same = ident.ok() == Some(self.vol_ident);
        if !same {
            self.refused();
        }
        STICK_OUT.store(!same, Ordering::Release);
    }

    /// 부팅 USB 자리에 다른 볼륨이 꽂혔다: 둘째 자리가 비어 있으면 그리로 옮겨 쓰고 부팅 자리는 계속 기다린다. 아니면 쓰지 않는다.
    fn refused(&mut self) {
        let d = self.vol.disk_mut();
        match self.two.m.as_mut().filter(|m| m.slot() == 0) {
            Some(spare) => {
                core::mem::swap(&mut d.m, spare);
                spare.disable_writes();
                self.two.vol = mount2(&mut d.x, spare);
                self.two.replug = Replug::default();
                self.replug = Replug::default();
                SECOND_IN.store(self.two.vol.is_some(), Ordering::Release);
            }
            None => d.m.refuse(),
        }
    }

    /// 붙어 있는 게임패드가 빠졌는지 본다. 새로 꽂힌 것은 [`Self::second_step`] 이 빈 손잡이에 붙인다.
    fn pad_step(&mut self) {
        let x = &mut self.vol.disk_mut().x;
        for p in [self.pad.as_mut(), self.pad2.as_mut()].into_iter().flatten() {
            if let Some(g) = x.watch_pad(p) {
                for st in [&mut self.replug, &mut self.two.replug, &mut self.new_replug] {
                    st.mark_empty(g);
                }
            }
        }
        store_pad_mask(&self.pad, &self.pad2);
    }

    /// 붙어 있는 키보드·마우스(무선 수신기)가 빠졌는지 본다. 빠지면 슬롯만 돌려주고 손잡이는 빈 채로 두어 다시 꽂을 때 쓴다.
    /// 눌린 채 빠진 키·단추가 남지 않게 빈 보고를 하나씩 메인에 넘긴다. 새로 꽂힌 것은 지켜보기들이 빈 손잡이에 붙인다.
    fn input_step(&mut self) {
        let x = &mut self.vol.disk_mut().x;
        let mut gone = [None; INPUTS * 2];
        let mut n = 0;
        for (i, k) in self.kbds.iter_mut().enumerate().filter_map(|(i, k)| Some((i as u8, k.as_mut()?))) {
            if let Some(g) = x.watch_kbd(k) {
                gone[n] = Some(g);
                n += 1;
                if let Some(tx) = self.key_tx.as_ref() {
                    let _ = tx.push([0, i, 0, 0, 0, 0, 0, 0]); // 이 키보드의 모든 키 뗌
                }
            }
        }
        for m in self.mice.iter_mut().flatten() {
            let shared_gone = gone[..n].iter().flatten().any(|g| m.drop_shared(g.slot));
            let own = if shared_gone { None } else { x.watch_mouse(m) };
            if let Some(g) = own {
                gone[n] = Some(g);
                n += 1;
            }
            if shared_gone || own.is_some() {
                if let Some(tx) = self.mouse_tx.as_ref() {
                    let _ = tx.push(MouseEvent::default()); // 단추 뗌
                }
            }
        }
        for g in gone[..n].iter().flatten() {
            for st in [&mut self.replug, &mut self.two.replug, &mut self.new_replug] {
                st.mark_empty(*g);
            }
        }
        store_input_mask(&self.kbds, &self.mice);
    }

    /// USB 메모리 손잡이가 둘 다 차 있을 때만(그때는 아무 지켜보기도 빈 자리를 보지 않는다): 새로 꽂힌 키보드·마우스·패드를 잡는다.
    fn new_step(&mut self) {
        let d = self.vol.disk_mut();
        // 부팅 자리가 비었으면 그 지켜보기가, 둘째 자리가 비었고 부팅 USB 가 살아 있으면 둘째 지켜보기가 빈 자리를 본다 (`second_step`)
        let others_scan = d.m.slot() == 0 || (d.m.attached() && self.two.m.as_ref().is_some_and(|m| m.slot() == 0));
        let (Some(h), false) = (self.holder.as_mut(), others_scan) else {
            self.new_replug = Replug::default(); // 다른 지켜보기가 보는 동안의 일은 모르니 처음부터
            return;
        };
        let pads = &mut [self.pad.as_mut(), self.pad2.as_mut()];
        let take = &mut Takers { pads, kbds: &mut self.kbds, mice: &mut self.mice, audio: self.audio.as_mut().map(audiosvc::AudioCore::slot_mut) };
        let Some(ev) = d.x.watch_new(h, &mut self.new_replug, [Some(&d.m), self.two.m.as_ref()], take) else { return };
        match ev {
            StickEvent::Device { what, vid, pid } => self.device_attached("new", what, vid, pid),
            _ => {}
        }
    }

    /// 새로 꽂힌 것이 저장장치가 아니었을 때: 패드·키보드·마우스 표시를 고치고 시험판 기록 줄을 남긴다.
    #[allow(unused_variables)]
    fn device_attached(&mut self, by: &str, what: Attach, vid: u16, pid: u16) {
        store_pad_mask(&self.pad, &self.pad2);
        store_input_mask(&self.kbds, &self.mice);
    }

    /// 둘째 USB 메모리가 꽂혔는지·빠졌는지 본다. 부팅 USB 가 빠져 있는 동안에는 새로 꽂힌 것을 부팅 자리가 먼저 받는다.
    fn second_step(&mut self) {
        let d = self.vol.disk_mut();
        let Some(m2) = self.two.m.as_mut() else { return };
        if m2.slot() == 0 && !d.m.attached() {
            return;
        }
        let pads = &mut [self.pad.as_mut(), self.pad2.as_mut()];
        let take = &mut Takers { pads, kbds: &mut self.kbds, mice: &mut self.mice, audio: self.audio.as_mut().map(audiosvc::AudioCore::slot_mut) };
        let Some(ev) = d.x.watch_stick(m2, &mut self.two.replug, Some(&d.m), take) else { return };
        if let StickEvent::Device { what, vid, pid } = ev {
            // 저장장치가 아니었다(키보드·마우스·패드·그 밖): USB 메모리 일로 보지 않는다
            self.device_attached("second slot", what, vid, pid);
            return;
        }
        MEDIA_GEN.fetch_add(1, Ordering::AcqRel);
        self.srv.forget_cache(); // 읽기 창고: 둘째 USB 가 빠졌거나 바뀜
        self.two.vol = match ev {
            StickEvent::Attached => mount2(&mut d.x, m2),
            _ => None,
        };
        SECOND_IN.store(self.two.vol.is_some(), Ordering::Release);
    }

    /// 같은 컨트롤러의 키보드·마우스 사건을 읽어 메인으로 넘긴다(기다리지 않음).
    fn poll_inputs(&mut self) {
        let p: *mut Self = self;
        // SAFETY: `self` 에서 방금 만든 포인터. 컨트롤러(`vol`)와 `poll_inputs_on` 이 만지는 칸은 겹치지 않는다.
        unsafe { Self::poll_inputs_on(p, &mut (*p).vol.disk_mut().x) }
    }

    /// # Safety
    /// `p` 의 입력·MIDI 칸을 이 호출 동안 다른 곳이 만지지 않아야 한다(`vol` 은 건드리지 않는다).
    unsafe fn poll_inputs_on(p: *mut Self, x: &mut Xhci) {
        hal::uefi::i2ctp::io_step(); // I2C 터치패드(있을 때): 한 걸음만, 기다리지 않음
        // SAFETY: 함수 조건.
        let (kbds, key_tx) = unsafe { (&mut (*p).kbds, &(*p).key_tx) };
        // SAFETY: 위와 같음.
        let (pad, pad2, pad_tx, mice, mouse_tx) = unsafe { (&mut (*p).pad, &mut (*p).pad2, &(*p).pad_tx, &mut (*p).mice, &(*p).mouse_tx) };
        // SAFETY: 위와 같음.
        let (midi, midi_out, midi_dead, midi_in) = unsafe { (&mut (*p).midi, &mut (*p).midi_out, &mut (*p).midi_dead, &(*p).midi_in) };
        // 고리가 가득이면 꺼내지 않고 장치에 둔다 — 버리면 맨 끝의 "뗌"이 사라져 눌린 채 남는다
        for (i, k, tx) in kbds.iter_mut().enumerate().filter_map(|(i, k)| Some((i as u8, k.as_mut()?, key_tx.as_ref()?))) {
            while tx.free() > 0
                && let Some(mut r) = k.poll_report(x)
            {
                if r[2] == 1 {
                    continue; // 롤오버 오류 보고(키가 너무 많음): 키 정보가 없으므로 넘기지 않는다 (펌웨어 길 `usbkbd` 와 같음)
                }
                r[1] = i; // 늘 0 인 칸에 몇째 키보드인지 (키보드 + 숫자판처럼 둘일 때 서로의 키를 떼지 않게)
                let _ = tx.push(r);
            }
        }
        for (idx, pad) in [pad.as_mut(), pad2.as_mut()].into_iter().enumerate() {
            if let (Some(p), Some(tx)) = (pad, pad_tx.as_ref()) {
                let kind = p.usage_kind();
                while tx.free() > 0
                    && let Some(st) = p.poll(x)
                {
                    if tx.push((kind, PadState { idx: idx as u8, ..st })).is_err() {
                        break; // 가득이면 버린다(메인은 최신 것만 보면 된다)
                    }
                }
            }
        }
        for (m, tx) in mice.iter_mut().flatten().filter_map(|m| Some((m, mouse_tx.as_ref()?))) {
            if tx.free() > 0
                && let Some(e) = m.poll(x) {
                let _ = tx.push(e);
            }
        }
        // USB MIDI: 메인이 넣은 바이트를 장치로(작은 묶음), 장치가 보낸 바이트를 메인으로. 보내기에 실패하면 그 묶음은 버린다.
        if let Some(d) = midi.as_mut() {
            if let Some(rx) = midi_out.as_mut() {
                let mut b = [0u8; 64];
                let mut n = 0;
                while n < b.len()
                    && let Some(v) = rx.pop()
                {
                    b[n] = v;
                    n += 1;
                }
                if n > 0 && !*midi_dead && d.send(x, &b[..n]).is_err() {
                    *midi_dead = true; // 이 묶음과 앞으로의 것은 버린다(다음 재시작 때 다시 시도)
                }
            }
            if let Some(tx) = midi_in.as_ref() {
                d.poll(x, &mut |_cable, bytes| {
                    for &v in bytes {
                        let _ = tx.push(v);
                    }
                });
            }
        }
    }
}

/// 파일 일(USB 메모리 전송)을 기다리는 동안 부르는 것: 키보드·마우스·패드·MIDI, 네트워크, USB 소리.
/// 저장장치·볼륨(`vol`·`two`)과 파일 서버(`srv`)는 만지지 않는다.
fn io_between(state: usize, x: &mut Xhci) {
    // 긴 전송·재시도를 기다리는 동안에도 "IO 코어가 움직인다" 를 알린다 (끝내기 기다림의 멈춤 오탐 방지)
    IO_PROG.fetch_add(1, Ordering::Relaxed);
    let p = state as *mut IoState;
    // SAFETY: `io_core` 가 파일 일 바로 앞에서 자기 상태의 포인터를 걸고 끝나면 푼다. 같은 코어이고, 그 사이 파일 쪽은
    // `vol`·`two`·`srv` 칸만 빌리고 있어 여기서 만지는 칸과 겹치지 않는다.
    unsafe {
        IoState::poll_inputs_on(p, x);
        IoState::net_step_on(p, x);
        if let Some(a) = (*p).audio.as_mut() {
            a.step(x, hal::time::tsc());
        }
        if let Some(c) = (*p).camera.as_mut() {
            c.service(x);
        }
    }
}

struct IoCtx {
    st: UnsafeCell<Opt0<IoState>>,
    /// 0 = 아직, 1 = IO 코어가 시작함, 2 = 메인이 늦은 시작을 포기(코어가 뒤늦게 와도 아무것도 만지지 않고 끝)
    started: AtomicU8,
    exited: AtomicBool,
}

// SAFETY: st 는 "메인이 넣음 → 코어 시작 → exited 뒤 메인이 꺼냄" 순서로 한 코어만 만진다(started/exited 가 순서를 이어 준다).
unsafe impl Sync for IoCtx {}

/// IO 코어가 어느 일에 들어가는지 남긴다 (제품판은 아무것도 안 함)
#[inline(always)]
fn io_at(_n: u32) {
    IO_PROG.fetch_add(1, Ordering::Relaxed); // 제품판도: 끝내기 기다림이 "IO 코어가 아직 움직이는가" 를 봄 (`StallWatch`)
}

/// IO 코어 진행 표지: 고리를 돌 때·끝내기 정리 구간에 들어갈 때마다 오른다. 메인이 `Storage::stop` 에서 "한동안 안 바뀌면 멈춘 것" 으로 본다
static IO_PROG: AtomicU32 = AtomicU32::new(0);

/// 표시등용: (읽기 명령 수, 쓰기 명령 수, 지금 하는 일 0 없음·1 읽기·2 쓰기) — 직접 구동하는 USB 저장장치만 센다.
pub fn stick_io() -> (u32, u32, u32) {
    use io_usb::xhci::{STICK_NOW, STICK_READS, STICK_WRITES};
    (STICK_READS.load(Ordering::Relaxed), STICK_WRITES.load(Ordering::Relaxed), STICK_NOW.load(Ordering::Relaxed))
}

/// USB 메모리가 빠져 있거나, 다시 꽂힌 것이 다른 볼륨이라 쓰지 않는 동안 `true`. IO 코어가 쓰고 메인이 읽는다.
static STICK_OUT: AtomicBool = AtomicBool::new(false);

/// [`STICK_OUT`] 을 어느 코어에서든 읽는다: 메인이 USB 요청 답을 기다리다가 그 사이 USB 가 빠지면 더 기다리지 않으려고 쓴다
pub fn stick_out() -> bool {
    STICK_OUT.load(Ordering::Acquire)
}

/// `Option<T>` 처럼 쓰되 "없음" 이 모든 바이트 0 인 칸 (2026-12-12). `Option` 의 없음 표시(niche)가 0 이 아니면 큰 정적 칸이
/// 통째로 실행 파일에 실린다 — 이 칸은 0 으로 잡혀 파일에 안 실린다. 정적 칸 전용(놓을 때 안의 값을 버리지 않음 — `static` 은 놓이지 않는다).
struct Opt0<T> {
    has: bool,
    v: core::mem::MaybeUninit<T>,
}

impl<T> Opt0<T> {
    const fn none() -> Self {
        Self { has: false, v: core::mem::MaybeUninit::uninit() }
    }
    fn as_mut(&mut self) -> Option<&mut T> {
        // SAFETY: `has` 가 참이면 `v` 는 `put` 이 넣은 값이다 (`take` 가 꺼내면 `has` 를 먼저 끈다).
        if self.has { Some(unsafe { self.v.assume_init_mut() }) } else { None }
    }
    fn take(&mut self) -> Option<T> {
        if !self.has {
            return None;
        }
        self.has = false;
        // SAFETY: 위와 같다 — 넣은 값을 한 번만 꺼낸다(`has` 를 껐으니 다시 읽지 않음).
        Some(unsafe { self.v.assume_init_read() })
    }
    fn put(&mut self, x: T) {
        drop(self.take());
        self.v.write(x);
        self.has = true;
    }
}

static IO: IoCtx = IoCtx { st: UnsafeCell::new(Opt0::none()), started: AtomicU8::new(0), exited: AtomicBool::new(false) };

/// 예약 코어에서 도는 IO 루프. 펌웨어를 부르지 않는다(MMIO·DMA·링만).
/// 진단판: IO 코어 한 바퀴의 일마다 걸린 시간 (시계 틱 합·가장 긺). 셸이 10 초마다 [`io_core_times`] 로 꺼내고 비운다 (2026-12-21:
/// 창고 놓침 0 인데 MSX 가 3~4 ms 씩 150 번 기다린 까닭 — 어느 일이 요청 답을 늦추나)
pub const IOT_STEP: usize = 0;
pub const IOT_PREFETCH: usize = 1;
pub const IOT_NAP: usize = 2;
pub const IOT_BLK: usize = 3;
pub const IOT_INPUT: usize = 4;
pub const IOT_NET: usize = 5;
pub const IOT_AUDIO: usize = 6;
pub const IOT_STICK: usize = 7;
pub const IOT_N: usize = 8;
pub const IOT_NAMES: [&str; IOT_N] = ["file request", "read ahead", "nap", "block server", "inputs", "net", "audio+camera", "stick check"];

extern "efiapi" fn io_core(_arg: *mut c_void) {
    // 메인이 시작 대기를 포기했으면(2) 상태는 이미 돌려줬다 — 만지지 않고 끝낸다
    if IO.started.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    // SAFETY: 메인이 상태를 넣은 뒤에 이 코어를 시작했고, exited 를 볼 때까지 메인은 만지지 않는다.
    let Some(s) = (unsafe { (*IO.st.get()).as_mut() }) else {
        IO.exited.store(true, Ordering::Release);
        return;
    };
    // 마지막으로 파일 요청을 처리한 때 (한동안 요청이 없으면 더 길게 쉰다)
    let mut last_did = hal::time::tsc();
    loop {
        let t0 = hal::time::tsc();
        io_at(1);
        // 긴 읽기·쓰기 동안에도 키·네트워크·소리가 이어지게 (`io_between`)
        let p: *mut IoState = s;
        // SAFETY: 방금 만든 포인터. 파일 일이 도는 동안에는 `srv`·`vol`·`two` 칸만 빌린다.
        let step = unsafe {
            (*p).vol.disk_mut().x.set_idle(io_between, p as usize);
            let st = (*p).srv.step(&mut Drives { boot: &mut (*p).vol, two: &mut (*p).two });
            // 요청이 없으면 읽기 창고가 이어 읽는 파일의 다음 블록 하나를 미리 읽는다 (64 KiB 한 번 — MSX 가 기다리는 요청은 길어야 이만큼 늦음)
            let st = if st == io_svc::Step::Idle && (*p).srv.prefetch(&mut Drives { boot: &mut (*p).vol, two: &mut (*p).two }) { io_svc::Step::Did } else { st };
            st
        };
        match step {
            io_svc::Step::Stop => {
                s.vol.disk_mut().x.clear_idle();
                break;
            }
            io_svc::Step::Did => {
                last_did = hal::time::tsc();
                // 시스템 보기 > 디스크: 요청 하나의 걸린 시간·읽기/쓰기·최근 기록 (원자값 몇 개)
                if let Some(n) = s.srv.take_note() {
                    let now = hal::time::tsc();
                    let dt = now.wrapping_sub(t0);
                    iostat::note(n.write, &n.path[..usize::from(n.plen)], now, dt, dt >= s.ticks_per_us.saturating_mul(20_000));
                }
            }
            // 할 일이 없으면 재운다(발열): 요청이 오가는 중에는 0.05 ms, 50 ms 넘게 요청이 없었으면 0.25 ms. 블록 이미지 서버가 도는 동안은 바로 다음 걸음으로.
            // USB 소리는 1 ms 마다 채우므로 이 길이로는 늦지 않는다. 못 재우는 CPU 는 PAUSE 한 번 (전과 같음)
            io_svc::Step::Idle if BLK.state.load(Ordering::Acquire) != B_RUNNING => {
                let quiet = hal::time::tsc().wrapping_sub(last_did) > s.ticks_per_us.saturating_mul(50_000);
                let us = if quiet { 250 } else { 50 };
                hal::cpu::nap(s.ticks_per_us.saturating_mul(us).min(u64::from(u32::MAX)) as u32);
            }
            io_svc::Step::Idle | io_svc::Step::Busy => core::hint::spin_loop(),
        }
        io_at(2);
        blk_poll(s); // 블록 이미지 서버(있을 때): 반복마다 한 걸음만 — 파일 서버·키 입력이 굶지 않게
        s.vol.disk_mut().x.clear_idle();
        io_at(3);
        s.poll_inputs(); // 요청이 계속 와도 키가 굶지 않게 매번
        io_at(4);
        s.net_step(); // USB 랜(켰을 때): 받기·타이머·메인의 네트워크 요청
        io_at(5);
        s.audio_step(); // USB 오디오(켰을 때): 요청 처리 + 1 ms 마다 TD 채우기
        s.camera_step(); // USB 카메라(창을 열었을 때만)
        io_at(6);
        s.stick_step(); // USB 메모리 빼기·다시 꽂기
    }
    // 끝내기 정리 구간 번호 (시험판 기록: 끝낼 때 멈추면 어느 장치인지 — 2026-12-12)
    io_at(7);
    // 소리 스트림을 멈춘다(컨트롤러를 돌려주기 전에)
    if let Some(a) = s.audio.as_mut() {
        a.shutdown(&mut s.vol.disk_mut().x);
    }
    if let Some(c) = s.camera.as_mut() {
        c.shutdown(&mut s.vol.disk_mut().x);
    }
    io_at(8);
    // 랜카드 DMA 를 멈춘다(컨트롤러를 돌려주기 전에)
    if let Some(n) = s.nic.as_mut() {
        n.stop(&mut s.vol.disk_mut().x, &mut |_| {});
    }
    io_at(9);
    if let Some(p) = s.pcinic.as_mut() {
        p.stop();
    }
    io_at(10);
    if let Some(w) = s.wifi.as_mut() {
        w.stop();
    }
    hal::uefi::i2ctp::io_release(); // 터치패드를 메인에 돌려줌 (이 뒤로 메인이 프레임마다 한 번 읽음)
    IO.exited.store(true, Ordering::Release);
}

// ---------------------------------------------------------------------------------------------------------------------
// 블록 이미지 서버 (저장장치 개편 R4b): 열린 이미지 파일 하나를 `io_svc::blockio` 로 서비스한다. 기존 파일 서비스·`HdCache` 와 따로 쓴다.

/// 거울 칸 수 × 블록 `8*BW` = 8 × 64 KiB(`CH` 와 같다 — `HdCache` 블록과 같은 크기).
const BN: usize = 8;
const BW: usize = CH / 8;
/// 쓰기 링 길이(≥ 덮개 `BM`)·읽기 요청 링 길이·완료 링 길이(≥ 묶음 `BS`)
const BQW: usize = 64;
const BQR: usize = 16;
const BQA: usize = 128;
/// 메인 덮개 칸 수(최근 쓴 섹터)
const BM: usize = 64;
/// 서버가 한 번에 모으는 섹터 수(= 한 블록 64 KiB)
const BS: usize = CH / 512;
const _: () = assert!(BS * 512 >= CH && BQA >= BS && BQW >= BM && BW * 8 == CH);

type BShared = BlockShared<BN, BW, BQW, BQR, BQA>;
type BDev = FileDev<VolLend>;
type BSrv = BlockServer<'static, BDev, BN, BW, BQW, BQR, BQA, BS>;
/// 메인 코어가 쓰는 블록 이미지 손잡이(`Storage::open_block_image` 가 준다).
pub type BlkClient = BlockClient<'static, BM, BN, BW, BQW, BQR, BQA>;

/// 거울(512 KiB)·링 셋. 한 번만 나눌 수 있다 — 한 부팅에 이미지는 한 번만 열린다.
static BSH: BShared = BShared::new();

/// IO 코어의 볼륨을 블록 서버 장치에 **한 걸음 동안만** 빌려 주는 손잡이.
struct VolLend {
    vol: Option<NonNull<Volume<OwnDisk>>>,
}

impl VolLend {
    fn set(&mut self, v: &mut Volume<OwnDisk>) {
        self.vol = Some(NonNull::from(v));
    }
    fn clear(&mut self) {
        self.vol = None;
    }
}

impl Lend for VolLend {
    type S = Volume<OwnDisk>;
    fn lend<R>(&mut self, f: impl FnOnce(&mut Self::S) -> R) -> Option<R> {
        let mut p = self.vol?;
        // SAFETY: `set` 은 IO 코어가 `step` 바로 앞에서 방금 만든 `&mut IoState.vol` 로 부르고 `step` 뒤에 `clear` 한다. 그 사이에는 같은 코어의
        // 이 호출만 볼륨을 만지므로(파일 서버·키 입력은 `step` 이 끝난 뒤) 별칭 `&mut` 가 없다. `None` 이면 여기까지 오지 않는다.
        Some(f(unsafe { p.as_mut() }))
    }
}

/// 넘김 칸의 상태(메인 ↔ IO 코어). 칸(`srv`)은 상태가 말해 주는 한쪽만 만진다.
const B_FREE: u8 = 0; // 비었다 — 메인만 만진다
const B_POSTED: u8 = 1; // 메인이 서버를 넣어 뒀다 — 이제 코어 것(메인은 만지지 않음)
const B_RUNNING: u8 = 2; // 코어가 집어 들어 돌린다
const B_STOP_REQ: u8 = 3; // 메인이 멈춤을 요청 — 코어가 마저 처리하고 B_STOPPED 로
const B_STOPPED: u8 = 4; // 코어가 끝냈다 — 다시 메인 것(메인이 꺼내 FREE 로)

struct BlkCtx {
    state: AtomicU8,
    srv: UnsafeCell<Opt0<BSrv>>,
}

// SAFETY: `srv` 는 `state` 가 정한 한쪽만 만진다(FREE·STOPPED = 메인, POSTED·RUNNING·STOP_REQ = IO 코어). 소유 이동 지점은 모두
// `state` 의 Release 저장 → Acquire 읽기(또는 compare_exchange)로 이어져, 앞 쪽의 쓰기가 뒤 쪽에 보이고 같은 시각에 두 코어가 만지는 일이 없다.
unsafe impl Sync for BlkCtx {}

static BLK: BlkCtx = BlkCtx { state: AtomicU8::new(B_FREE), srv: UnsafeCell::new(Opt0::none()) };

/// 정리할 때 마저 처리해 줄 `step` 최대 횟수(메인이 계속 요청을 넣어도 끝나게)
const BLK_DRAIN_STEPS: usize = 256;

/// IO 루프에서 반복마다 부른다. 상태에 따라: 집어 들기(POSTED→RUNNING) / 한 걸음(RUNNING) / 정리(STOP_REQ→STOPPED).
fn blk_poll(s: &mut IoState) {
    match BLK.state.load(Ordering::Acquire) {
        B_RUNNING => blk_steps(s, 1),
        B_POSTED => {
            // 메인이 같은 때에 STOP_REQ 를 걸 수 있어 compare_exchange(덮어쓰지 않음)
            let _ = BLK.state.compare_exchange(B_POSTED, B_RUNNING, Ordering::AcqRel, Ordering::Acquire);
            s.srv.forget_cache(); // 읽기 창고: 블록 서버는 파일 서버를 거치지 않고 이미지에 쓴다 — 그 파일의 옛 블록이 남지 않게
        }
        B_STOP_REQ => {
            // 밀린 쓰기·읽기를 마저 처리하고 장치 flush(write_at 이 이미 flush 하므로 사실상 no-op) 뒤 넘겨 준다
            blk_steps(s, BLK_DRAIN_STEPS);
            if let Some(b) = blk_srv() {
                let _ = io_svc::blockio::BlockDev::flush(b.dev_mut());
            }
            s.srv.forget_cache(); // 위와 같은 까닭 (블록 서버가 쓴 뒤)
            BLK.state.store(B_STOPPED, Ordering::Release);
        }
        _ => {}
    }
}

/// 코어가 서버를 쥐고 있는 상태(POSTED·RUNNING·STOP_REQ)에서만 부른다.
fn blk_srv() -> Option<&'static mut BSrv> {
    // SAFETY: 호출은 IO 코어에서, `state` 가 POSTED/RUNNING/STOP_REQ 일 때뿐이다 — 이때 메인은 칸을 만지지 않는다(BlkCtx 의 Sync 근거).
    unsafe { (*BLK.srv.get()).as_mut() }
}

/// 서버를 최대 `n` 걸음(할 일이 없으면 일찍 끝) 돌린다. 걸음 동안만 볼륨을 빌려 준다.
fn blk_steps(s: &mut IoState, n: usize) {
    let Some(b) = blk_srv() else { return };
    b.dev_mut().lender_mut().set(&mut s.vol);
    for _ in 0..n {
        let t0 = hal::time::tsc();
        if b.step() == BlkStep::Idle {
            break;
        }
        iostat::add_busy(hal::time::tsc().wrapping_sub(t0)); // 하드 이미지 섹터 일도 USB 활성 시간에 넣는다
    }
    b.dev_mut().lender_mut().clear();
}

/// 블록 이미지를 못 연 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockOpenError {
    /// 이미 열려 있다(닫는 중 포함)
    Busy,
    /// 한 부팅에 한 번만 열 수 있다(거울·링이 이미 나눠졌다 — 닫은 뒤에도 다시 못 연다)
    AlreadyUsed,
    /// 경로가 비었거나 [`io_svc::PATH_MAX`] 초과, 크기 < 512
    BadArgs,
    /// IO 코어가 제때 집어 가지 않았다(상태는 그대로 — 다시 못 열고, 끄면 정리된다)
    Timeout,
}

/// 블록 이미지를 못 닫은 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockCloseError {
    /// 열려 있지 않다
    NotOpen,
    /// IO 코어가 제시간에 멈추지 않았다
    CoreStuck,
}

/// 블록 서버를 멈추고 거둔다(메인에서). 열려 있지 않으면 `Ok(false)`, 거뒀으면 `Ok(true)`, IO 코어가 안 답하면 `Err`.
fn block_shutdown(clk: &Clock, limit_us: u64) -> Result<bool, ()> {
    loop {
        match BLK.state.load(Ordering::Acquire) {
            B_FREE => return Ok(false),
            B_STOPPED | B_STOP_REQ => break,
            // 코어가 같은 때에 POSTED→RUNNING 으로 바꿔도 되도록 compare_exchange 로 STOP_REQ 를 건다(실패하면 다시 읽는다)
            st @ (B_POSTED | B_RUNNING) => {
                if BLK.state.compare_exchange(st, B_STOP_REQ, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                    break;
                }
            }
            _ => return Err(()),
        }
    }
    if !wait_until_alive(clk, limit_us, || BLK.state.load(Ordering::Acquire) == B_STOPPED) {
        return Err(());
    }
    // SAFETY: STOPPED = 코어가 서버를 놓았다(Release 저장을 Acquire 로 봤다). 이제 메인만 만진다.
    drop(unsafe { (*BLK.srv.get()).take() });
    BLK.state.store(B_FREE, Ordering::Release);
    Ok(true)
}

pub use io_usb::xhci::{Clock, DiagSink};

/// 단계 기록 받는 함수를 등록한다(시험판 전용 — xHCI 넘겨받기와 PCI 랜카드 넘겨받기가 같은 함수로 기록한다. 제품판은 빈 함수).
pub fn set_diag_sink(f: DiagSink) {
    io_usb::xhci::set_diag_sink(f);
    nic_pci::set_diag_sink(f);
}

/// PCI 랜카드 통계(시험판 진단 줄용). 랜카드가 PCI 가 아니면 전부 0. 어느 코어에서나 부를 수 있다.
pub fn pci_nic_snapshot() -> nic_pci::Snapshot {
    nic_pci::snapshot()
}

/// 이미 아는 TSC 주파수(Hz)로 시계를 만든다(껍데기가 이미 보정한 값을 그대로 쓸 때).
pub fn clock_from_hz(tsc_hz: u64) -> Clock {
    Clock { ticks_per_us: (tsc_hz / 1_000_000).max(1) }
}

/// TSC 틱 수를 20 ms 로 맞춰 본다.
pub fn calibrate(t: &BspToken) -> Clock {
    let a = hal::time::tsc();
    hal::uefi::stall(t, 20_000);
    Clock { ticks_per_us: ((hal::time::tsc() - a) / 20_000).max(1) }
}

fn wait_until(clk: &Clock, us: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = hal::time::tsc() + us * clk.ticks_per_us;
    loop {
        if f() {
            return true;
        }
        if hal::time::tsc() > end {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// `wait_until` 인데 IO 코어 진행 표지가 `STOP_STALL_US` 동안 안 변하면 상한(`hard_us`) 전에도 `false`
fn wait_until_alive(clk: &Clock, hard_us: u64, mut f: impl FnMut() -> bool) -> bool {
    let per = clk.ticks_per_us.max(1);
    let t0 = hal::time::tsc();
    let mut w = StallWatch::new(IO_PROG.load(Ordering::Relaxed), 0, STOP_STALL_US);
    loop {
        if f() {
            return true;
        }
        let el = hal::time::tsc().wrapping_sub(t0) / per;
        if el > hard_us || w.step(IO_PROG.load(Ordering::Relaxed), el) {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// 방법 ⓪ 후보: xHCI 컨트롤러 중 그 밑에 USB 저장장치가 있고 그 밖의 USB 장치(허브 제외 안 함 — 허브도 "다른 장치")가 없는 것.
fn pick(t: &BspToken, pcis: &[Option<PciDev>], usbs: &[Option<UsbIface>], blks: &[Option<BlockDev>]) -> Option<PciDev> {
    for c in pcis.iter().flatten().filter(|c| c.is_usb_controller() && c.class.2 == 0x30) {
        let cp = device_path(t, c.handle);
        let other = usbs
            .iter()
            .flatten()
            .filter(|u| path_is_under(device_path(t, u.handle), cp))
            .filter(|u| u.class != 0x08 && u.class != 0x09)
            .count();
        let disk = blks
            .iter()
            .flatten()
            .find(|b| b.info.bus == Bus::Usb && !b.info.partition && b.info.present && path_is_under(device_path(t, b.handle), cp));
        if other == 0 && disk.is_some() {
            return Some(*c);
        }
    }
    None
}

/// 부팅 장치(`boot_path`)가 달린 xHCI 컨트롤러. 다른 USB 장치가 같이 있어도 된다(나중에 [`Xhci::enumerate`] 로 지원 여부를 본다).
fn pick_boot(t: &BspToken, pcis: &[Option<PciDev>], boot_path: &[u8]) -> Option<PciDev> {
    pcis.iter().flatten().filter(|c| c.is_usb_controller() && c.class.2 == 0x30).find(|c| path_is_under(boot_path, device_path(t, c.handle))).copied()
}

/// 켜진 파일 서비스. 메인 코어가 가진다.
pub struct Storage {
    client: Svc,
    keys: Consumer<'static, [u8; 8], 64>,
    mice: Consumer<'static, MouseEvent, 64>,
    pads: Consumer<'static, (PadKind, PadState), 16>,
    midi_tx: Producer<'static, u8, 2048>,
    midi_rx: Consumer<'static, u8, 1024>,
    cpu: usize,
    clk: Clock,
    exfat: bool,
    has_kbd: bool,
    has_mouse: bool,
    has_midi: bool,
    has_audio: bool,
    /// 네트워크 호스트(켰을 때) — `take_net` 으로 한 번 꺼내 간다
    net: Option<NetProxy>,
}

/// 네트워크를 켤 때 주는 설정 (9.0.23 `NetManual`·`NetIP`·`NetMask`·`NetGW`·`NetDNS`·`NetBootWait`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetSetup {
    /// 유선의 `Some` = 수동 주소, `None` = DHCP
    pub manual: Option<Manual>,
    /// 무선의 수동 주소 (유선과 따로)
    pub wifi_manual: Option<Manual>,
    /// 지난번에 DHCP 로 받은 것 (유선·무선) — 연결될 때 그 주소부터 요청하고, 대답이 없으면 기한이 남은 동안 그대로 쓴다
    pub last: Option<net::LastLease>,
    pub wifi_last: Option<net::LastLease>,
    /// 부팅 중 롬이 주소를 기다려 주는 최대 시간(ms, 0 = 안 기다림)
    pub boot_wait_ms: u32,
    /// 무선랜을 켠다 — 파일은 부팅 전에 읽어 둔 것. 유선(USB·PCI)과 함께 돈다. `None` = 무선 안 씀
    pub wifi: Option<WifiSetup>,
}

/// 망 상태를 `NET_*` 수로.
fn net_core_state(n: &mut net::Net<'static>) -> u8 {
    use msx_core::netcard::NetHost;
    n.net_state() as u8
}

/// 어느 컨트롤러를 넘겨받을지.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// USB 저장장치만 있는 컨트롤러(방법 ⓪)
    Alone,
    /// 부팅 USB 가 달린 컨트롤러(방법 ①: 키보드·마우스·허브도 같이)
    Boot,
}

impl Storage {
    /// USB 디스크를 넘겨받아 예약 코어에서 파일 서비스를 켠다. 실패하면 (코어가 안 시작된 경우만 빼고) 컨트롤러를 펌웨어에 돌려준다.
    pub fn start(t: &BspToken, clk: Clock) -> Result<Self, StartError> {
        Self::start_mode(t, clk, Mode::Alone, None)
    }

    /// 부팅 USB 가 달린 컨트롤러를 넘겨받아 서비스를 켠다. 키보드·마우스는 [`Storage::poll_key_report`]·[`Storage::poll_mouse`] 로 받는다.
    /// **이 뒤로 펌웨어의 부팅 볼륨 읽기와 펌웨어 키 입력(USB 키보드)은 쓸 수 없다** — 필요한 파일은 미리 읽어 둘 것.
    /// 같은 컨트롤러의 모르는 장치는 지나친다(설정하지 않음). 게임패드는 아는 장치 — [`Storage::poll_pad`].
    pub fn start_boot(t: &BspToken, clk: Clock) -> Result<Self, StartError> {
        Self::start_mode(t, clk, Mode::Boot, None)
    }

    /// [`Storage::start_boot`] + 같은 컨트롤러의 USB 랜(Realtek·CDC-ECM)으로 네트워크 서비스를 켠다. USB 랜이 없거나 켜지 못하면 네트워크만 빼고 그대로 시작한다
    /// ([`Storage::take_net`] 이 `None`). (`start_boot` 는 USB 랜이 있어도 쓰지 않고 놓아 준다.)
    pub fn start_boot_net(t: &BspToken, clk: Clock, setup: NetSetup) -> Result<Self, StartError> {
        Self::start_mode(t, clk, Mode::Boot, Some(setup))
    }

    fn start_mode(t: &BspToken, clk: Clock, mode: Mode, net_setup: Option<NetSetup>) -> Result<Self, StartError> {
        let mut pcis: [Option<PciDev>; 256] = [None; 256];
        let np = pci_devices(t, &mut pcis);
        let mut usbs: [Option<UsbIface>; 64] = [None; 64];
        let nu = usb_interfaces(t, &mut usbs);
        let mut blks: [Option<BlockDev>; 32] = [None; 32];
        let nb = block_devices(t, &mut blks);
        let (mut boot_ports, mut n_ports) = ([0u8; 8], 0usize);
        let ctrl = if mode == Mode::Boot {
            let dev = hal::uefi::file::boot_device_handle(t).ok_or(StartError::NoBootController)?;
            let bp = device_path(t, dev);
            n_ports = usb_host::devpath::usb_ports(bp, &mut boot_ports);
            pick_boot(t, &pcis[..np], bp).ok_or(StartError::NoBootController)?
        } else {
            pick(t, &pcis[..np], &usbs[..nu], &blks[..nb]).ok_or(StartError::NoController)?
        };
        let mp = Mp::locate(t).ok_or(StartError::NoMp)?;
        let cpu = mp.spare_cpu(t).ok_or(StartError::NoCore)?;
        let (client, mut server) = SH.open().ok_or(StartError::AlreadyStarted)?;
        // 큰 파일(상태 저장) 모음 버퍼 — 못 잡으면 큰 파일 저장만 안 됨(NO_SPACE)
        if let Some(stage) = hal::uefi::alloc_pages(t, STAGE, false) {
            server.set_stage(stage);
        }
        // 읽기 창고 (저장장치 개편 3단계, 16 MiB) — 못 잡으면 창고 없이 예전처럼 읽기마다 USB
        if let Some(mem) = hal::uefi::alloc_pages(t, io_svc::rdcache::BYTES, false) {
            server.set_cache(mem);
        }
        // 작은 통째 저장(설정·SRAM·기록)을 걸음으로 나눌 곳 (개편 6단계) — 못 잡으면 그 저장은 예전처럼 한 번에
        if let Some(mem) = hal::uefi::alloc_pages(t, CH, false) {
            server.set_save_buf(mem);
        }
        let (key_tx, key_rx) = KEYS.split().ok_or(StartError::AlreadyStarted)?;
        let (mouse_tx, mouse_rx) = MICE.split().ok_or(StartError::AlreadyStarted)?;
        let (pad_tx, pad_rx) = PADS.split().ok_or(StartError::AlreadyStarted)?;

        let mut x = Xhci::start(t, ctrl, clk).map_err(StartError::TakeOver)?;
        // USB 오디오(소리 백엔드 둘째): 열거 전에 켜야 한다. 붙기만 하고 쓰기 전까지는 멈춰 있다(셸이 HDA 가 안 될 때 `AudioPort::start`).
        // 켜면 소리 장치가 "모르는 장치"가 아니게 되어, 헤드셋이 같이 꽂힌 컨트롤러도 넘겨받을 수 있다.
        x.enable_audio(mode == Mode::Boot);
        if n_ports > 0 {
            x.set_boot_port(boot_ports[0].wrapping_add(1)); // 부팅 USB 의 루트 포트(장치 경로는 0부터, 열거는 1부터) — 그 포트가 켜질 때까지 우선 기다린다
        }
        let mut found = x.enumerate(t);
        // 저장장치가 여럿이면 부팅 장치(장치 경로의 USB 포트와 같은 위치)를 고른다. 못 찾으면 첫 장치.
        let mut sticks: [Option<Msc>; 4] = [found.msc.take(), found.msc_more[0].take(), found.msc_more[1].take(), found.msc_more[2].take()];
        let pick_idx = if mode == Mode::Boot && n_ports > 0 {
            sticks.iter().position(|m| m.as_ref().is_some_and(|m| usb_host::devpath::matches(&boot_ports[..n_ports], m.port(), m.route())))
        } else {
            None
        };
        let idx = pick_idx.or_else(|| sticks.iter().position(Option::is_some));
        let Some(idx) = idx else {
            x.report();
            let _ = x.stop_and_give_back(t);
            return Err(StartError::NoStorage { unsupported: found.unsupported });
        };
        let mut m = sticks[idx].take().expect("선택한 칸");
        // 둘째 USB 메모리: 부팅 때 같이 꽂혀 있던 첫 것을 쓰고, 없으면 나중에 꽂을 것을 위한 빈 손잡이를 지금 잡아 둔다(부팅 방식만)
        let mut second: Option<Msc> = None;
        for other in sticks.into_iter().flatten() {
            if second.is_none() && mode == Mode::Boot {
                second = Some(other);
            } else {
                other.free(t);
            }
        }
        if second.is_none() && mode == Mode::Boot {
            second = x.spare_msc(t);
        }
        let (kbd, mouse, pad, midi) = (found.kbd.take(), found.mouse.take(), found.pad.take(), found.midi.take());
        let pad2 = found.pad2.take();
        let audio_dev = found.audio.take();
        let camera_dev = found.camera.take();
        // 모르는 장치(카드 리더·게임기 아닌 제조사 고유 장치 …)는 그냥 지나친다: 키보드·마우스·패드·USB 메모리(와 지원하는 MIDI·소리·랜)만 쓴다 (2026-12-03 마스터님 결정).
        // 그 장치들은 설정하지 않은 채 두며, 넘겨받는 동안 펌웨어에서도 끊긴다. 필요한 장치가 생기면 그때 드라이버를 더한다.
        // 쓰지 않고 둔 USB3 허브 뒤에 부팅 장치가 있으면 돌려준다 (키보드는 USB2 쪽 허브로 보이므로 그 뒤에 있을 수 없음)
        let lost = usb_host::devpath::boot_behind_ignored_hub(found.usb3_hubs, n_ports, pick_idx.is_some());
        if mode == Mode::Boot && lost {
            if let Some(k) = kbd {
                k.free(t);
            }
            if let Some(o) = mouse {
                o.free(t);
            }
            if let Some(p) = pad {
                p.free(t);
            }
            if let Some(p) = pad2 {
                p.free(t);
            }
            if let Some(d) = midi {
                d.free(t);
            }
            if let Some(a) = audio_dev {
                a.free(t);
            }
            if let Some(c) = camera_dev {
                c.free(t);
            }
            if let Some(n) = found.nic.take() {
                n.free(t);
            }
            m.free(t);
            x.report();
            let _ = x.stop_and_give_back(t);
            return Err(StartError::UnsupportedDevices { unsupported: found.unsupported.max(1) });
        }
        // 방법 ⓪ 은 키보드·마우스가 없는 컨트롤러라 보통 없다. 방법 ① 이 아니면 버린다.
        let (kbd, mouse, pad, midi) = if mode == Mode::Boot {
            (kbd, mouse, pad, midi)
        } else {
            if let Some(d) = midi {
                d.free(t);
            }
            if let Some(k) = kbd {
                k.free(t);
            }
            if let Some(o) = mouse {
                o.free(t);
            }
            if let Some(p) = pad {
                p.free(t);
            }
            (None, None, None, None)
        };
        let pad2 = if mode == Mode::Boot {
            pad2
        } else {
            if let Some(p) = pad2 {
                p.free(t);
            }
            None
        };
        // 소리 복사 사본 링(IO 코어만 만진다). 못 잡으면 USB 오디오 없이 계속.
        // 부팅 때 장치가 없어도 (소리를 켰으면) 빈 버퍼 한 벌을 잡아 둔다 — 뒤에 꽂힌 USB 오디오를 IO 코어가 그대로 붙이게 (펌웨어·할당 없이)
        let audio_slot = match audio_dev {
            Some(a) => Some(io_usb::xhci::AudioSlot { dev: Some(a), spare: None }),
            None if mode == Mode::Boot => x.spare_audio(t).map(|s| io_usb::xhci::AudioSlot { dev: None, spare: Some(s) }),
            None => None,
        };
        let audio = match audio_slot {
            Some(a) => match hal::uefi::alloc_pages(t, audiosvc::RING_FRAMES * 4, false) {
                // SAFETY: AllocatePages 는 4 KiB 정렬(i16 정렬 충족)·0 으로 채운 영역을 주고, 길이는 RING_FRAMES × 4 바이트 = RING_FRAMES × 2 개의 i16 이다. 이 손잡이만 쓴다(돌려주지 않음).
                Some(b) => Some(audiosvc::AudioCore::new(a, unsafe { core::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<i16>(), audiosvc::RING_FRAMES * 2) }, clk.ticks_per_us)),
                None => {
                    a.free(t);
                    None
                }
            },
            None => None,
        };
        let has_audio = audio.is_some();
        // USB 랜: 네트워크를 켰고 같은 컨트롤러에 있으면 켠다(칩 초기화 — 수십~수백 ms). 아니면 놓아 준다.
        let mut nic = found.nic.take();
        // USB 무선 동글 (MT7610U 의 USB 길 — 열거 때 잡아 둠): 셸이 블록을 올려 두었을 때만 쓴다
        let mut usb_wifi = found.usb_wifi_pipe.take();
        let mut net_state: Option<(net::Net<'static>, *mut netsvc::IoNic)> = None;
        // 무선랜: 켜 달라고 했고 장치가 있으면 켠다. 유선(USB·PCI)과 **함께** 돌며 IP 스택·주소가 따로다 (마스터님 2026-12-08). 못 켜면(파일·칩 문제) 유선만.
        let mut wifi_rt: Option<&'static mut wifisvc::WifiRt> = None;
        let mut wnet_state: Option<(net::Net<'static>, *mut netsvc::IoNic)> = None;
        if mode == Mode::Boot
            && let Some(setup) = net_setup
            && let Some(ws) = setup.wifi
        {
            // 고른 카드가 USB 동글이면 그것 먼저, 아니면 PCIe 먼저. 먼저 것이 안 되면 같은 부팅에서 다른 쪽 (켜진 무선은 늘 하나)
            let uplan = usbwifi::plan();
            if uplan.is_some_and(|p| p.chosen)
                && let (Some(pl), Some(pp)) = (uplan, usb_wifi.take())
            {
                wifi_rt = wifisvc::start_usb(t, &mut x, pp, pl, clk.ticks_per_us);
            }
            if wifi_rt.is_none() {
                wifi_rt = wifisvc::start(t, &pcis[..np], ws, clk.ticks_per_us);
            }
            if wifi_rt.is_none()
                && let (Some(pl), Some(pp)) = (uplan, usb_wifi.take())
            {
                wifi_rt = wifisvc::start_usb(t, &mut x, pp, pl, clk.ticks_per_us);
            }
            if let Some(w) = wifi_rt.as_mut() {
                wnet_state = make_net(t, &clk, NetSetup { manual: setup.wifi_manual, last: setup.wifi_last, ..setup }, w.mac());
                if wnet_state.is_none() {
                    w.stop(); // IP 스택 메모리를 못 잡음: 칩만 멈추고(DMA 는 프로그램 끝까지 둠) 유선만
                    wifi_rt = None;
                }
            }
        }
        // 쓰지 않은 동글 길은 푼다 (블록이 있었으면 "안 씀" 으로 — 셸이 결과를 적지 않게)
        if let Some(pp) = usb_wifi.take() {
            pp.free(t);
        }
        if usbwifi::plan().is_some() && usbwifi::usb_wifi_result().st == usbwifi::St::Pending {
            usbwifi::set_state(usbwifi::St::NotUsed, 0);
        }
        if let Some(n) = nic.as_mut()
            && mode == Mode::Boot
            && let Some(setup) = net_setup
        {
            net_state = start_net(t, &mut x, n, &clk, setup);
        }
        if net_state.is_none()
            && let Some(n) = nic.take()
        {
            n.free(t);
        }
        // PCI 랜카드(Realtek RTL8168/8111·RTL8125): 부팅 USB 컨트롤러에 켜진 USB 랜이 없을 때만 넘겨받는다(USB 랜 우선 — 꽂은 동글이 곧 사용자의 선택).
        // 못 켜면 카드는 펌웨어에 돌려준 뒤이고 네트워크만 빠진 채 계속한다.
        let mut pcinic: Option<PciNic> = None;
        if net_state.is_none()
            && mode == Mode::Boot
            && let Some(setup) = net_setup
        {
            if let Some((dev, id)) = nic_pci::uefi::find(&pcis[..np]) {
                // 유선랜 블록(DRV\LAN)이 이 카드를 맡으면 먼저 블록으로, 안 되면 같은 부팅에서 내장 드라이버로 (`nic_pci::uefi::start_with`)
                let blk = lanblk::plan_for(dev.vendor, dev.device);
                lanblk::set_tpu(clk.ticks_per_us);
                let (started, bfail) = nic_pci::uefi::start_with(t, dev, id, clk.ticks_per_us, blk);
                lanblk::note_start(blk.is_some(), started.as_ref().is_ok_and(PciNic::is_block), bfail);
                if let Ok(p) = started {
                    net_state = make_net(t, &clk, setup, p.mac());
                    if net_state.is_none() {
                        let _ = p.free(t);
                    } else {
                        pcinic = Some(p);
                    }
                }
            } else {
                nic_pci::uefi::note_unsupported(&pcis[..np]);
            }
        }
        let wired_card = match (&nic, &pcinic) {
            (Some(n), _) => Some(netsvc::WiredCard { chip: n.chip_name(), mac: n.mac(), pci: false }),
            (None, Some(p)) => Some(netsvc::WiredCard { chip: p.label(), mac: p.mac(), pci: true }),
            (None, None) => None,
        };
        let wifi_card = wifi_rt.as_ref().map(|w| (w.chip_name(), w.mac()));
        let net_proxy = (net_state.is_some() || wnet_state.is_some()).then(|| NetProxy::new(clk.ticks_per_us, net_setup.map_or(0, |s| s.boot_wait_ms), wired_card, wifi_card));
        let (net_core, ionic) = match net_state {
            Some((n, p)) => (Some(n), p),
            None => (None, core::ptr::null_mut()),
        };
        let (wnet_core, wionic) = match wnet_state {
            Some((n, p)) => (Some(n), p),
            None => (None, core::ptr::null_mut()),
        };
        let (has_kbd, has_mouse, has_midi) = (kbd.is_some(), mouse.is_some(), midi.as_ref().is_some_and(Midi::can_send));
        let (midi_tx, midi_out) = MIDI_TX.split().ok_or(StartError::AlreadyStarted)?;
        let (midi_in, midi_rx) = MIDI_RX.split().ok_or(StartError::AlreadyStarted)?;
        // 먼저 빌려서 열어 본다 — 못 열면 컨트롤러를 돌려줄 수 있게(열어 둔 채 넘기면 실패 때 잃는다)
        let exfat = match Volume::mount(UsbDisk { x: &mut x, m: &mut m }) {
            Ok(v) => v.is_exfat(),
            Err(e) => {
                if let Some(k) = kbd {
                    k.free(t);
                }
                if let Some(o) = mouse {
                    o.free(t);
                }
                if let Some(p) = pad {
                    p.free(t);
                }
                if let Some(p) = pad2 {
                    p.free(t);
                }
                if let Some(d) = midi {
                    d.free(t);
                }
                if let Some(a) = audio {
                    a.free(t);
                }
                if let Some(n) = nic {
                    n.free(t);
                }
                if let Some(p) = pcinic {
                    let _ = p.free(t);
                }
                if let Some(w) = wifi_rt {
                    let _ = wifisvc::release(w, t);
                }
                m.free(t);
                x.report();
                let _ = x.stop_and_give_back(t);
                return Err(StartError::Mount(e));
            }
        };
        let mut vol = match Volume::mount(OwnDisk { x, m }) {
            Ok(v) => v,
            Err(e) => return Err(StartError::Mount(e)), // 방금 같은 디스크가 열렸으니 사실상 오지 않는다
        };
        let vol_ident = vol.ident().unwrap_or(0);
        let mut two = Second { m: second, vol: None, replug: Replug::default() };
        if let Some(m2) = two.m.as_mut().filter(|m| m.attached()) {
            two.vol = mount2(&mut vol.disk_mut().x, m2);
        }
        SECOND_IN.store(two.vol.is_some(), Ordering::Release);
        // 켠 뒤에 꽂을 패드·키보드·마우스(무선 수신기를 뺐다 다시 꽂기 포함)를 위한 빈 손잡이도 지금 잡아 둔다(부팅 방식만).
        // 넘겨받을 때 붙어 있던 것 말고도 키보드·마우스 하나씩은 늘 빈 것이 있다. IO 코어는 메모리를 새로 잡지 못하므로 여기서.
        let (mut pad, mut pad2) = (pad, pad2);
        let mut kbds: [Option<Kbd>; INPUTS] = [kbd, None];
        let mut mice: [Option<Mouse>; INPUTS] = [mouse, None];
        let mut holder = None;
        if mode == Mode::Boot {
            let x = &mut vol.disk_mut().x;
            pad = pad.or_else(|| x.spare_pad(t));
            pad2 = pad2.or_else(|| x.spare_pad(t));
            for k in kbds.iter_mut().filter(|k| k.is_none()) {
                *k = x.spare_kbd(t);
            }
            for m in mice.iter_mut().filter(|m| m.is_none()) {
                *m = x.spare_mouse(t);
            }
            holder = x.spare_holder(t);
            x.spare_hubs(t, 4);
        }
        store_pad_mask(&pad, &pad2);
        store_input_mask(&kbds, &mice);
        // 카메라(부팅 방식만): 받을 메모리를 지금 잡아 둔다. 못 잡으면 카메라 없이 계속.
        let camera = match camera_dev {
            Some(c) if mode == Mode::Boot => match (hal::uefi::alloc_pages(t, camsvc::WORK_BYTES, false), hal::uefi::alloc_pages(t, camsvc::OUT_BYTES, false)) {
                // SAFETY: AllocatePages 는 4 KiB 정렬·0 으로 채운 영역을 주고 길이는 요청한 바이트 이상. 두 영역은 서로 다르고 돌려주지 않으며 `CameraCore` 만 쓴다(만든 장은 `camera::read` 의 약속대로).
                (Some(w), Some(o)) => Some(camsvc::CameraCore::new(c, unsafe { core::slice::from_raw_parts_mut(w.as_mut_ptr().cast::<u8>(), camsvc::WORK_BYTES) }, unsafe { core::slice::from_raw_parts_mut(o.as_mut_ptr().cast::<u32>(), camsvc::OUT_BYTES / 4) }, clk.ticks_per_us)),
                _ => {
                    c.free(t);
                    None
                }
            },
            Some(c) => {
                c.free(t);
                None
            }
            None => None,
        };
        // SAFETY: IO 코어를 시작하기 전이라 메인만 만진다.
        unsafe { (*IO.st.get()).put(IoState { vol, vol_ident, replug: Replug::default(), next_watch: 0, dead_seen: false, two, srv: server, kbds, mice, holder, new_replug: Replug::default(), pad, pad2, midi, midi_dead: false, audio, camera, midi_out: Some(midi_out), midi_in: Some(midi_in), pad_tx: Some(pad_tx), key_tx: Some(key_tx), mouse_tx: Some(mouse_tx), nic, pcinic, net: net_core, ionic, wifi: wifi_rt, wnet: wnet_core, wionic, route_wifi: false, ticks_per_us: clk.ticks_per_us }) };
        // SAFETY: io_core 는 펌웨어를 부르지 않고, 상태는 'static.
        let s = unsafe { mp.start_this_nonblocking(t, io_core, cpu, core::ptr::null_mut()) };
        if s != hal::uefi::SUCCESS {
            // 코어가 시작되지 않았으니 상태를 되찾아 돌려줄 수 있다
            // SAFETY: 코어가 시작되지 않았다(시작 요청 자체가 실패).
            if let Some(st) = unsafe { (*IO.st.get()).take() } {
                free_state(st, t);
            }
            return Err(StartError::CoreStart);
        }
        if !wait_until(&clk, 1_000_000, || IO.started.load(Ordering::Acquire) == 1) {
            // 늦게 시작하는 코어가 상태를 만지지 못하게 먼저 막는다(0 → 2). 이미 시작했으면(1) 그대로 계속.
            if IO.started.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                // 코어는 앞으로 상태를 만지지 않으므로 되찾아 컨트롤러를 펌웨어에 돌려준다 (A묶음 P2: 예전엔 컨트롤러를 쥔 채 오류만 냈다)
                // SAFETY: 코어가 시작하지 않았고(2 가 된 뒤에는 시작해도 바로 끝남) 메인만 만진다.
                if let Some(st) = unsafe { (*IO.st.get()).take() } {
                    free_state(st, t);
                }
                return Err(StartError::CoreStart);
            }
        }
        Ok(Self { client, keys: key_rx, mice: mouse_rx, pads: pad_rx, midi_tx, midi_rx, cpu, clk, exfat, has_kbd, has_mouse, has_midi, has_audio, net: net_proxy })
    }

    /// USB 오디오를 켜고 끌 손잡이. 장치가 붙어 있을 때만(`has_audio` 이고 지금 꽂혀 있음 — 뒤에 꽂힌 장치도 잡힌다). 셸 `AudioOut` 어댑터가 가진다(복사 가능, 늘 같은 하나를 가리킴).
    pub fn audio_port(&self) -> Option<AudioPort> {
        (self.has_audio && AudioPort::attached()).then(AudioPort::new)
    }

    /// USB 오디오 손잡이 — 지금 꽂혀 있지 않아도 IO 코어가 오디오 자리(장치 또는 뒤에 꽂힐 빈 버퍼)를 들고 있으면 준다.
    /// 셸이 부팅 때 하나 받아 두고, 꽂힘·빠짐은 [`AudioPort::present`] 로 프레임마다 본다(실행 중 출력 전환).
    pub fn audio_port_any(&self) -> Option<AudioPort> {
        self.has_audio.then(AudioPort::new)
    }

    /// 같은 컨트롤러의 USB 키보드가 있는가(방법 ① 일 때). 있으면 펌웨어 키 입력은 못 쓰니 [`Storage::poll_key_report`] 로 받는다.
    pub fn has_keyboard(&self) -> bool {
        self.has_kbd
    }

    /// 넘겨받을 때 같은 컨트롤러에 USB 마우스가 있었는가 (켠 뒤 꽂거나 뺀 것은 [`Storage::mouse_now`])
    pub fn has_mouse(&self) -> bool {
        self.has_mouse
    }

    /// 지금 넘겨받은 컨트롤러에 USB 마우스(무선 수신기 포함)가 붙어 있는가. 켠 뒤에 꽂거나 뺀 것도 따른다.
    pub fn mouse_now(&self) -> bool {
        INPUT_MASK.load(Ordering::Acquire) & 1 != 0
    }

    /// 지금 넘겨받은 컨트롤러에 USB 키보드(무선 수신기 포함)가 붙어 있는가. 켠 뒤에 꽂거나 뺀 것도 따른다.
    pub fn keyboard_now(&self) -> bool {
        INPUT_MASK.load(Ordering::Acquire) & 2 != 0
    }

    /// 같은 컨트롤러의 게임패드·조이스틱(·서술자로 해석되는 비부트 마우스/태블릿)이 있는가.
    /// 켠 뒤에 꽂거나 뺀 것도 따른다. 비트 0 = 첫째 패드, 비트 1 = 둘째.
    pub fn pad_mask(&self) -> u8 {
        PAD_MASK.load(Ordering::Acquire)
    }

    /// 같은 컨트롤러에 USB MIDI 장치가 있는가(보낼 수 있을 때).
    pub fn has_midi(&self) -> bool {
        self.has_midi
    }

    /// 네트워크 서비스가 켜졌나(유선이든 무선이든)
    pub fn has_net(&self) -> bool {
        self.net.is_some()
    }

    /// 켜진 유선·무선 (유선 랜카드, 무선랜)
    pub fn net_cards(&self) -> (bool, bool) {
        self.net.as_ref().map_or((false, false), |p| (p.has_wired(), p.is_wifi()))
    }

    /// 켜진 유선 랜카드가 PCI 카드인가(아니면 USB 랜). 유선이 안 켜졌으면 `false`.
    pub fn net_is_pci(&self) -> bool {
        self.net.as_ref().is_some_and(NetProxy::is_pci)
    }

    /// MSX 네트워크 카트리지의 호스트로 쓸 대리자를 꺼낸다(한 번). 네트워크가 안 켜졌으면 `None`.
    pub fn take_net(&mut self) -> Option<NetProxy> {
        self.net.take()
    }

    /// 네트워크에 알릴 일(자료 도착·상태 바뀜)이 있었나 — 있었으면 `true` 를 한 번 돌려주고 지운다. 참이면 `msx::net_event`.
    pub fn net_event(&mut self) -> bool {
        netsvc::NET_EVENT.swap(false, Ordering::AcqRel)
    }

    /// MIDI 바이트를 USB MIDI 장치로 보내도록 넘긴다(IO 코어가 보냄). 들어간 바이트 수 — 가득이면 나머지는 안 들어감. 기다리지 않는다.
    pub fn midi_send(&mut self, bytes: &[u8]) -> usize {
        if !self.has_midi {
            return 0;
        }
        bytes.iter().take_while(|&&b| self.midi_tx.push(b).is_ok()).count()
    }

    /// USB MIDI 장치가 보낸 바이트 하나(오래된 것부터). 기다리지 않는다.
    pub fn midi_recv(&mut self) -> Option<u8> {
        self.midi_rx.pop()
    }

    /// IO 코어가 읽어 둔 패드 상태 하나(오래된 것부터). 기다리지 않는다.
    pub fn poll_pad(&mut self) -> Option<(PadKind, PadState)> {
        self.pads.pop()
    }

    /// IO 코어가 읽어 둔 키보드 보고 하나(원본 8 바이트: 수식 키 + 예약 + 키 6개). 기다리지 않는다(프레임마다 비울 때까지 불러도 됨).
    /// 펌웨어 USB 키보드 보고와 같은 모양이라 같은 해석기에 그대로 넣으면 된다.
    pub fn poll_key_report(&mut self) -> Option<[u8; 8]> {
        self.keys.pop()
    }

    /// IO 코어가 읽어 둔 마우스 사건 하나. 기다리지 않는다.
    pub fn poll_mouse(&mut self) -> Option<MouseEvent> {
        self.mice.pop()
    }

    /// 파일 요청 손잡이(메인 코어용, 기다리지 않음).
    pub fn client(&mut self) -> &mut Svc {
        &mut self.client
    }

    /// 예약 코어의 처리기 번호.
    pub fn cpu(&self) -> usize {
        self.cpu
    }

    pub fn is_exfat(&self) -> bool {
        self.exfat
    }

    pub fn clock(&self) -> Clock {
        self.clk
    }

    /// USB 안의 이미지 파일 `path`(크기 `size` 바이트 — 호출 쪽이 이미 `ask_size` 로 안 값)를 **블록 서버**로 열어, 메인용 손잡이를 돌려준다.
    /// IO 코어가 서버를 집어 가 돌리기 시작한 뒤(최대 2 초 기다림)에 돌아온다. 기존 파일 서비스·`HdCache` 와 따로 돌며 그대로 쓸 수 있다.
    ///
    /// - 쓰기는 `write_ok` 가 `true` 일 때만(아니면 서버가 `code::WRITE_DENIED` 로 거절하고 이미지는 그대로) **그리고** [`allow_writes`] 가 불려 있어야 한다
    ///   (이 함수는 [`allow_writes`] 를 대신 부르지 않는다 — 옵트인은 호출 쪽 책임). 이미지는 절대 늘지 않는다(알려 준 크기 밖은 `RANGE`).
    /// - 닫기 전에 메인이 `client.service()` 를 부르며 `flush_state() == Clean` 이 될 때까지 기다려야 한다([`Storage::close_block_image`]).
    /// - 한 부팅에 한 번만 열 수 있다(닫은 뒤 다시 열기는 `AlreadyUsed`).
    pub fn open_block_image(&mut self, path: &str, size: u64, write_ok: bool) -> Result<BlkClient, BlockOpenError> {
        if BLK.state.load(Ordering::Acquire) != B_FREE {
            return Err(BlockOpenError::Busy);
        }
        let dev = FileDev::new(VolLend { vol: None }, path, size, write_ok).ok_or(BlockOpenError::BadArgs)?;
        let (client, server) = BSH.open::<_, BM, BS>(dev, size / 512).ok_or(BlockOpenError::AlreadyUsed)?;
        // SAFETY: state == FREE 라 코어는 칸을 만지지 않고, 넣는 쪽은 메인 하나뿐이다(`&mut self`).
        unsafe { (*BLK.srv.get()).put(server) };
        BLK.state.store(B_POSTED, Ordering::Release); // 여기서부터 칸은 코어 것
        if !wait_until(&self.clk, 2_000_000, || BLK.state.load(Ordering::Acquire) != B_POSTED) {
            return Err(BlockOpenError::Timeout);
        }
        Ok(client)
    }

    /// 부팅 USB 메모리를 지금 읽고 쓸 수 있는가. 빠져 있으면 요청을 넣지 말고 바로 실패로 답한다.
    pub fn stick_present(&self) -> bool {
        !stick_out()
    }

    /// 둘째 USB 메모리의 파일을 지금 읽을 수 있는가([`DRIVE2`] 경로)
    pub fn second_present(&self) -> bool {
        SECOND_IN.load(Ordering::Acquire)
    }

    /// USB 메모리 빠짐·꽂힘의 세대 (바뀌었으면 읽어 둔 폴더 목록은 옛것)
    pub fn media_gen(&self) -> u32 {
        MEDIA_GEN.load(Ordering::Acquire)
    }

    /// 블록 서버를 멈추고 거둔다. **먼저** 메인이 `BlkClient::service()` 를 부르며 `flush_state() == Clean` 을 기다릴 것
    /// (덮개에 남은 쓰기는 이 호출 뒤 어디로도 가지 않는다). 코어는 링에 이미 실린 쓰기·읽기만 마저 처리한다. 닫은 뒤 손잡이는 버린다.
    pub fn close_block_image(&mut self) -> Result<(), BlockCloseError> {
        match block_shutdown(&self.clk, STOP_HARD_US) {
            Ok(true) => Ok(()),
            Ok(false) => Err(BlockCloseError::NotOpen),
            Err(()) => Err(BlockCloseError::CoreStuck),
        }
    }

    /// 서비스를 멈추고 컨트롤러를 펌웨어에 돌려준다. 돌려받은 상태 코드를 돌려준다.
    /// 블록 이미지가 열려 있으면 먼저 닫는다(`close_block_image` 와 같은 주의).
    /// 장치가 뽑혔으면 IO 코어가 복구를 포기하기까지 몇 초 걸릴 수 있다.
    pub fn stop(mut self, t: &BspToken) -> Result<Status, StopError> {
        let clk = self.clk;
        // 블록 이미지 서버가 있으면 먼저 멈춘다(파일 서버·볼륨이 아직 살아 있을 때). 덮개에 남은 것은 껍데기가 미리 `flush_state()` 로 비웠어야 한다.
        if block_shutdown(&clk, STOP_HARD_US).is_err() {
            return Err(StopError::CoreStuck);
        }
        // 요청 링이 가득(느린 USB 에 쓰기가 밀림)이면 IO 코어가 움직이는 동안 기다렸다 넣는다 (고정 5 초로 끊으면 쓰는 중에 끝남)
        let client = &mut self.client;
        let sent = wait_until_alive(&clk, STOP_HARD_US, || client.stop().is_ok());
        if !sent || !wait_until_alive(&clk, STOP_HARD_US, || IO.exited.load(Ordering::Acquire)) {
            return Err(StopError::CoreStuck);
        }
        // SAFETY: IO 코어가 끝났다(exited). 이제 메인만 만진다.
        let Some(st) = (unsafe { (*IO.st.get()).take() }) else {
            return Err(StopError::CoreStuck);
        };
        WRITES_OK.store(false, Ordering::Release);
        Ok(free_state(st, t))
    }
}

/// USB 랜을 켜고(칩 초기화) IP 스택을 만든다. 실패하면 `None`(랜카드는 부른 쪽이 놓아 준다).
fn start_net(t: &BspToken, x: &mut Xhci, nic: &mut UsbNic, clk: &Clock, setup: NetSetup) -> Option<(net::Net<'static>, *mut netsvc::IoNic)> {
    if !nic.start(x, &mut |_| {}) {
        return None;
    }
    make_net(t, clk, setup, nic.mac())
}

/// IP 스택(`net::Net`)과 랜카드 손잡이(`IoNic`)를 큰 메모리에 만든다(USB 랜·PCI 랜 공통). 메모리를 못 잡으면 `None`.
fn make_net(t: &BspToken, clk: &Clock, setup: NetSetup, mac: [u8; 6]) -> Option<(net::Net<'static>, *mut netsvc::IoNic)> {
    let mem = hal::uefi::alloc_pages(t, core::mem::size_of::<netsvc::NetMem>(), false)?;
    let p = mem.as_mut_ptr().cast::<netsvc::NetMem>();
    // SAFETY: `mem` 은 0 으로 채운 새 영역(4 KiB 정렬, 크기 충분, 안 돌려줌)이다. `bufs` 는 0 이 유효한 값이고 `aux`·`ionic` 은 여기서 값을 써 넣는다.
    // 필드마다 한 번씩만 `&'static mut` 로 빌리고, 이 메모리는 IO 코어 말고는 만지지 않는다.
    let (bufs, aux, ionic) = unsafe {
        core::ptr::addr_of_mut!((*p).aux).write(net::NetAux::new());
        core::ptr::addr_of_mut!((*p).ionic).write(netsvc::IoNic::new(mac));
        (&mut *core::ptr::addr_of_mut!((*p).bufs), &mut *core::ptr::addr_of_mut!((*p).aux), &mut *core::ptr::addr_of_mut!((*p).ionic))
    };
    let ionic_ptr: *mut netsvc::IoNic = ionic;
    // SAFETY: 같은 메모리의 `ionic` 을 스택이 `&'static mut dyn Nic` 로 들고, IO 코어가 이 포인터로 같은 객체의 포인터 칸만 맞춘다(걸음 사이에는 스택이 안 부름).
    let nic_ref: &'static mut netsvc::IoNic = unsafe { &mut *ionic_ptr };
    let tsc = hal::time::tsc();
    let mut n = net::Net::new(bufs, aux, nic_ref, tsc ^ (tsc << 17), tsc / (clk.ticks_per_us.max(1) * 1000));
    n.set_config(setup.manual);
    if let Some(l) = setup.last {
        n.set_last(l);
    }
    Some((n, ionic_ptr))
}

/// 상태를 풀어 키보드·마우스·디스크 버퍼를 돌려주고 컨트롤러를 펌웨어에 돌려준다(IO 코어가 서 있을 때만).
fn free_state(st: IoState, t: &BspToken) -> Status {
    let IoState { vol, two, kbds, mice, holder, pad, pad2, midi, audio, camera, nic, pcinic, wifi, net, wnet, .. } = st;
    if let Some(c) = camera {
        c.into_dev().free(t);
    }
    drop(net);
    drop(wnet);
    if let Some(a) = audio {
        a.free(t);
    }
    if let Some(w) = wifi {
        let _ = wifisvc::release(w, t); // 칩 멈춤 + DMA 풀기 + 펌웨어 드라이버 다시 붙이기
    }
    if let Some(n) = nic {
        n.free(t);
    }
    if let Some(p) = pcinic {
        let _ = p.free(t); // 칩 멈춤 + DMA 풀기 + 펌웨어 드라이버 다시 붙이기
    }
    if let Some(d) = midi {
        d.free(t);
    }
    for k in kbds.into_iter().flatten() {
        k.free(t);
    }
    for o in mice.into_iter().flatten() {
        o.free(t);
    }
    if let Some(h) = holder {
        h.free(t);
    }
    if let Some(p) = pad {
        p.free(t);
    }
    if let Some(p) = pad2 {
        p.free(t);
    }
    if let Some(m2) = two.m {
        m2.free(t);
    }
    let OwnDisk { x, m } = vol.into_inner();
    m.free(t);
    x.stop_and_give_back(t)
}


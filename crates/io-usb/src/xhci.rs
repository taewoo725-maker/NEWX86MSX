// made in Kim.T.W. 수정일 : 2026-12-30
//! xHCI 컨트롤러 하나를 넘겨받아 USB 대용량 저장장치(BOT)를 읽는다 — IO1-1·IO1-2 (`docs\IO1_USB저장장치_설계안.md`).
//!
//! 순서: [`Xhci::start`](펌웨어 드라이버 떼기 → 소유권 넘겨받기 → 멈춤·리셋 → 링·문맥 표 설정 → 돌리기)
//! → [`Xhci::attach_storage`](포트 찾기·리셋 → 슬롯 받기 → 주소 주기 → 서술자 → 설정 → bulk 끝점)
//! → [`Msc::read`](BOT: CBW → 데이터 → CSW) → [`Msc::free`] → [`Xhci::stop_and_give_back`](멈춤·리셋 → 펌웨어 드라이버 다시 붙이기).
//!
//! 인터럽트 없이 폴링한다. 쓰기(WRITE)는 아직 하지 않는다(설계안 §5 — 읽기 전용 단계).

use hal::BspToken;
use hal::mmio::Mmio;
use hal::uefi::bus::{DmaBuf, PciDev};
use usb_host::asix;
use usb_host::bot::{self, CswStatus, Tags};
use usb_host::cdc_ecm;
use usb_host::ctx::{self, EpType, Speed};
use usb_host::desc::{self, DeviceDesc, MscBot};
use usb_host::hid;
use usb_host::hotplug;
use usb_host::midi;
use usb_host::{hidpad, padmap};
use usb_host::r8152;
use usb_host::hub as hub_mod;
use usb_host::ring::{EventRing, ProducerRing, TrbRead, TrbWrite};
use usb_host::scsi;
use usb_host::usbwifi;
use usb_host::trb::{Trb, TrbType, code, ctl};
use usb_host::xhci_logic::{self as logic, AbortCtl, CmdResult, EpCtl, EpState, PortMap, PortTrack, PortVerdict};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

// ---------------------------------------------------------------- 단계 기록 (실기 진단)
// 넘겨받기의 각 단계·값을 위쪽(껍데기의 부팅 기록 `bootlog`)으로 흘려 보낸다. `io-usb` 는 껍데기를 모르므로 함수 하나를 등록받는다.
// 메인 코어(`start` 를 부른 코어)에서만 보낸다 — 예약 코어에서 불러도 껍데기 기록은 코어 안전하지 않으므로 거른다.
// 시험판 전용(feature `diag`): 제품판에서는 `dnote!`·`dstage!` 가 펼쳐지지 않아(인자 식도 계산하지 않음) 기록 줄을 만들지도,
// 기록만을 위한 레지스터 읽기도 하지 않고, `set_diag_sink` 는 빈 함수다.

/// 기록 받는 함수: `stage`=true 면 새 단계(`bootlog::diag_stage`), 아니면 단계 안의 한 줄(`diag_note`).
pub type DiagSink = fn(stage: bool, line: &str);

/// 저장장치 표시등용: 지금까지 한 읽기·쓰기 명령 수와 지금 하고 있는 일(0 없음, 1 읽기, 2 쓰기). IO 코어가 쓰고 메인이 읽는다.
pub static STICK_READS: AtomicU32 = AtomicU32::new(0);
pub static STICK_WRITES: AtomicU32 = AtomicU32::new(0);
pub static STICK_NOW: AtomicU32 = AtomicU32::new(0);

/// 제품판: 단계 기록이 없다(등록해도 아무것도 안 함)
#[inline(always)]
pub fn set_diag_sink(_f: DiagSink) {}

/// 제품판: 아무것도 안 함
#[inline(always)]
pub fn set_io_diag_sink(_f: fn(&str)) {}

// 제품판: 인자를 타입 검사만 하고(쓰지 않는 변수 경고가 안 나게) 계산하지 않는다 — `if false` 가지는 컴파일러가 지운다.
macro_rules! dnote {
    ($($a:tt)*) => {
        if false {
            let _ = format_args!($($a)*);
        }
    };
}
macro_rules! dstage {
    ($($a:tt)*) => {
        if false {
            let _ = format_args!($($a)*);
        }
    };
}

// USB 오디오(UAC1·UAC2 재생, 등시성 OUT) — 위의 진단 매크로를 쓰므로 그 뒤에 둔다
mod audio;
pub use audio::{AudioSlot, AudioSpare, NAME_MAX as AUDIO_NAME_MAX, UsbAudio};

// USB 카메라(UVC, 등시성 IN)
mod video;
pub use video::{CameraStats, UsbCamera};

// USB 메모리를 뺐다 다시 꽂기 (IO 코어에서, 펌웨어 없이)
mod replug;
/// USB 무선 동글의 벌크 길 4개 (명령·BE 보내기, 받은 프레임·MCU 응답 받기) — drvabi `usbwifi::UsbWifiIo`
pub mod wifipipe;
pub use replug::{Attach, Gone, Holder, Replug, StickEvent, Takers};

/// DMA 버퍼 위의 TRB 링 메모리(volatile).
pub struct DmaTrbs(DmaBuf);

impl TrbRead for DmaTrbs {
    fn len(&self) -> usize {
        self.0.len() / 16
    }
    fn read(&self, i: usize) -> Trb {
        let o = i * 16;
        Trb { param: self.0.read64(o), status: self.0.read32(o + 8), control: self.0.read32(o + 12) }
    }
}

impl TrbWrite for DmaTrbs {
    fn write_param_status(&mut self, i: usize, param: u64, status: u32) {
        let o = i * 16;
        self.0.write64(o, param);
        self.0.write32(o + 8, status);
    }
    fn write_control(&mut self, i: usize, control: u32) {
        self.0.write32(i * 16 + 12, control);
    }
}

/// 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NoBar,
    Alloc,
    /// 기다리다 시간 초과(무엇을 기다렸는지)
    Timeout(&'static str),
    /// 컨트롤러가 심각한 오류 표시(HSE)
    HostError,
    /// 명령 실패(완료 코드)
    Command(u8),
    /// 전송 실패(완료 코드)
    Transfer(u8),
    /// 연결된 장치 없음
    NoDevice,
    /// 아직 지원하지 않음(무엇)
    Unsupported(&'static str),
    /// BOT 상태 오류
    Bot,
    Ring,
}

// 운영 레지스터(op)
const USBCMD: usize = 0x00;
const USBSTS: usize = 0x04;
const CRCR: usize = 0x18;
const DCBAAP: usize = 0x30;
const CONFIG: usize = 0x38;
const PAGESIZE: usize = 0x08;
/// CRCR 낮은 dword 비트: 명령 링 중단(CA, RW1S)·명령 링 도는 중(CRR, 읽기 전용)
const CRCR_CA: u32 = 1 << 2;
const CRCR_CRR: u32 = 1 << 3;
const CMD_RS: u32 = 1 << 0;
const CMD_HCRST: u32 = 1 << 1;
const STS_HCH: u32 = 1 << 0;
const STS_HSE: u32 = 1 << 2;
const STS_CNR: u32 = 1 << 11;
// 포트
const PORTSC_CCS: u32 = 1 << 0;
const PORTSC_CSC: u32 = 1 << 17;
const PORTSC_PR: u32 = 1 << 4;
const PORTSC_PP: u32 = 1 << 9;
/// 포트 링크 상태 쓰기 허가(LWS) — PLS 를 쓸 때 같이
const PORTSC_LWS: u32 = 1 << 16;
const PORTSC_PRC: u32 = 1 << 21;
const PORTSC_WRC: u32 = 1 << 19;
/// Warm Port Reset (USB3, RW1S)
const PORTSC_WPR: u32 = 1 << 31;
const PORTSC_CHANGES: u32 = 0x7f << 17;
/// 다시 쓸 때 살려 둘 비트(전원·표시등). PED(쓰면 꺼짐)와 변화 비트(1 쓰면 지움)는 빼고 쓴다.
const PORTSC_KEEP: u32 = PORTSC_PP | (3 << 14);
// 인터럽터 0 (rt + 0x20)
const IR0: usize = 0x20;
const ERSTSZ: usize = 0x08;
const ERSTBA: usize = 0x10;
const ERDP: usize = 0x18;
const ERDP_EHB: u64 = 1 << 3;

const RING_PAGES: usize = 1; // 256 TRB
/// 한 번에 읽는 최대 바이트(데이터 버퍼 크기)
pub const MAX_IO: usize = 1 << 20;
/// 저장장치에 한 번(BOT 명령 하나)에 읽고 쓰는 크기. 자료 버퍼를 64 KiB 경계에 맞춰 두므로 이 크기까지는 TRB 하나로 끝난다
/// (여러 TRB 묶음을 피한다 — 2026-12-04 실기 1번(AMD 1022:1639)에서 32~64 KiB 읽기가 실패하던 것의 대책)
pub const IO_CHUNK: usize = 0x1_0000;
/// 자료 버퍼 쪽수: [`MAX_IO`] + 64 KiB 경계에 맞추는 여유
const DATA_PAGES: usize = MAX_IO / 4096 + 16;
/// 켜는 슬롯 수 상한(허브와 그 뒤 장치까지 쓰도록. 컨트롤러가 더 적으면 그만큼). 장치 문맥 표(DCBAA)는 한 쪽(256 칸)이라 넉넉하다.
const SLOTS: u8 = 64;
/// 쓰지 않고 들고만 있는 장치(허브·지원 안 하는 것) 칸 수
const DEVS: usize = 16;
/// USB MIDI 받기 한 번의 최대 바이트 (고속 벌크 한 묶음)
const MIDI_IN_MAX: usize = 512;

/// 마우스 보고 받기 길이: 끝점 한 묶음 (부트 방식으로 안 바뀌고 8 바이트 넘게 보내는 마우스가 있어 8 로 고정하면 매번 넘침 오류)
fn mouse_len(i: &desc::HidKbd) -> usize {
    usize::from(i.max_packet & 0x7FF).clamp(8, 64)
}

/// 열거가 한 번에 살피는 루트 포트 수 상한
const MAX_ENUM_PORTS: usize = 64;
/// 영상 알림 고리 칸 수
const VIDEO_Q: usize = 256;
/// 오류 기록 칸 수(실패 보고용 — `Xhci::report`)
const ERR_LOG: usize = 64;

/// 시간(TSC 틱/µs).
#[derive(Clone, Copy)]
pub struct Clock {
    pub ticks_per_us: u64,
}

impl Clock {
    /// 지금까지의 시간(µs, TSC 로부터).
    fn now_us(&self) -> u64 {
        hal::time::tsc() / self.ticks_per_us.max(1)
    }

    fn wait(&self, us: u64, mut f: impl FnMut() -> bool) -> bool {
        let end = hal::time::tsc() + us * self.ticks_per_us;
        loop {
            if f() {
                return true;
            }
            if hal::time::tsc() > end {
                return f();
            }
            core::hint::spin_loop();
        }
    }
}

/// 전송 하나가 오래 걸리는 동안 다른 장치를 돌보는 일 (`usize` = [`Xhci::set_idle`] 에 준 인자)
pub type IdleFn = fn(usize, &mut Xhci);
/// 그 일을 부르는 간격(µs)
const IDLE_US: u64 = 500;

/// 넘겨받은 xHCI 컨트롤러.
pub struct Xhci {
    pci: PciDev,
    op: Mmio,
    rt: Mmio,
    db: Mmio,
    clk: Clock,
    /// 문맥 64바이트(HCCPARAMS1.CSZ)
    pub ctx64: bool,
    pub ports: u8,
    /// USB2 포트 구간(처음, 끝)과 USB3 포트 구간 — 연결 포트가 어느 쪽인지 보여 주기용
    pub version: u16,
    /// 소유권 넘기기 결과: (BIOS 소유였음, 넘겨받음)
    pub handoff: (bool, bool),
    dcbaa: DmaBuf,
    scratch_arr: Option<DmaBuf>,
    scratch: Option<DmaBuf>,
    cmd: ProducerRing<DmaTrbs>,
    evt: EventRing<DmaTrbs>,
    erst: DmaBuf,
    /// 쓰지 않는 장치(허브·지원 안 하는 것)
    devs: [Option<Dev>; DEVS],
    /// 다른 장치용으로 받아 둔 전송 완료 알림
    pending: [Trb; 64],
    pending_n: usize,
    /// 카메라 영상 끝점 (슬롯, DCI; 슬롯 0 = 없음)과 그 알림만 담는 고리(처음 자리, 개수), 넘쳐서 버린 수
    video_ep: (u8, usize),
    video_q: [Trb; VIDEO_Q],
    video_head: usize,
    video_n: usize,
    video_lost: u32,
    /// 전송을 기다리는 동안 부를 일([`Xhci::set_idle`]) 과 그 인자, 다음에 부를 때(µs)
    idle: Option<(IdleFn, usize)>,
    idle_next: u64,
    /// 전송 하나의 시간 한도(µs). 보통 5 s ([`logic::TRANSFER_TIMEOUT_US`]) — USB 무선 블록이 부르는 동안만 짧게 ([`wifipipe`])
    xfer_limit_us: u64,
    /// PCI (제조사, 장치)
    ids: (u16, u16),
    /// Supported Protocol 확장 능력에서 안 USB2/USB3 포트 구분
    proto: PortMap,
    /// 명령 링을 못 살렸다(Command Abort 뒤에도 CRR 이 안 내려감) 또는 HSE — 이후 명령은 바로 실패, 돌려줄 때 HCRST
    dead: bool,
    /// Soft Retry(Reset Endpoint TSP=1)를 써도 되는 컨트롤러인가
    soft_retry_ok: bool,
    /// 부팅 USB 가 달린 루트 포트(1부터, 0 = 모름) — 열거가 이 포트를 우선 기다린다
    boot_port: u8,
    /// 열거 때 USB 오디오를 붙인다([`Xhci::enable_audio`], 기본 끔)
    audio_ok: bool,
    /// 최근 오류(종류 0 명령·1 전송, 슬롯, 끝점, 완료 코드) 고리와 지금까지 센 개수·명령·전송 수
    err_log: [(u8, u8, u8, u8); ERR_LOG],
    err_n: u32,
    n_cmd: u32,
    n_xfer: u32,
    /// 전송을 기다리다 연결이 사라진 것을 본 루트 포트(번호 = 칸). 거기 걸리는 새 전송은 기다리지 않고 바로 `NoDevice`.
    /// 포트에 연결이 다시 보이면(다시 꽂음) 그때 지운다. 번호는 루트 포트다(허브 뒤 장치의 `d.port` 도 그 허브가 달린 루트 포트).
    /// 허브 뒤 장치만 뽑으면 루트 포트의 CCS 가 1 로 남아 감지되지 않고 기존 5 s 경로로 간다(허브째 뽑으면 빠르게 잡힘)
    gone_ports: [bool; 256],
    /// 연결 바뀜을 본 루트 포트 (다시 리셋할 때까지) — 그 밑의 허브가 답하지 않으면 허브째 뺐다 꽂은 것
    root_chg: [bool; 256],
    /// 대신 보내 달라는 CLEAR_FEATURE(ENDPOINT_HALT) (슬롯, 끝점 주소)
    clear_req: Option<(u8, u8)>,
    /// `devs` 의 허브마다: 빠졌나·새로 붙었나 (`replug.rs`)
    hub_st: [replug::HubSt; DEVS],
}

impl Xhci {
    /// 넘겨받기 + 초기화. 실패하면 펌웨어 드라이버를 다시 붙이고 오류를 돌려준다(되돌림).
    pub fn start(t: &BspToken, pci: PciDev, clk: Clock) -> Result<Self, Error> {
        dstage!("xhci.pci");
        dnote!("xhci pci {:04X}:{:04X} progif={:02X} sub={:04X}:{:04X} {}:{}.{}", pci.vendor, pci.device, pci.class.2, pci.cfg_read32(t, 0x2C).unwrap_or(0) & 0xffff, pci.cfg_read32(t, 0x2C).unwrap_or(0) >> 16, pci.bus, pci.dev, pci.func);
        let bar = pci.bar0_address(t).ok_or(Error::NoBar)?;
        dnote!("xhci bar0={bar:X}");
        dstage!("xhci.disc");
        if pci.take_over_prepare(t) != hal::uefi::SUCCESS {
            dnote!("xhci DisconnectController failed");
            return Err(Error::Unsupported("DisconnectController failed"));
        }
        match Self::init(t, pci, bar, clk) {
            Ok(x) => Ok(x),
            Err(e) => {
                dnote!("xhci start failed: {e:?}");
                dump_regs(bar);
                halt_reset(bar, &clk); // 우리가 걸어 둔 링·DMA 를 그대로 두고 펌웨어에 돌려주지 않는다
                let s = pci.give_back(t);
                dnote!("xhci give_back status={s:#x}");
                Err(e)
            }
        }
    }

    /// 부팅 USB 가 달린 루트 포트(1부터)를 알려 준다 — 열거가 그 포트가 켜질 때까지 더 오래 기다린다(장치 경로의 첫 USB 노드 + 1).
    pub fn set_boot_port(&mut self, port: u8) {
        self.boot_port = port;
    }

    fn init(t: &BspToken, pci: PciDev, bar: u64, clk: Clock) -> Result<Self, Error> {
        let t0 = clk.now_us();
        let _ = pci.enable_bus_master(t);
        // SAFETY: BAR0 = xHCI 레지스터 영역(UEFI 는 그대로 매핑). 아래 접근은 규격의 레지스터 위치만.
        let cap = unsafe { Mmio::new(bar) };
        let cap0 = cap.read32(0);
        let caplen = (cap0 & 0xff) as usize;
        let version = (cap0 >> 16) as u16;
        let hcs1 = cap.read32(0x04);
        let hcs2 = cap.read32(0x08);
        let hcc1 = cap.read32(0x10);
        let hcs3 = cap.read32(0x0C);
        let hcc2 = cap.read32(0x1C);
        let dboff = (cap.read32(0x14) & !3) as usize;
        let rtsoff = (cap.read32(0x18) & !0x1f) as usize;
        let op = cap.sub(caplen);
        let rt = cap.sub(rtsoff);
        let db = cap.sub(dboff);
        let ports = (hcs1 >> 24) as u8;
        let max_slots = (hcs1 & 0xff) as u8;
        let ctx64 = hcc1 & (1 << 2) != 0;
        dnote!("xhci ver={version:04X} hcs={hcs1:X}/{hcs2:X}/{hcs3:X} hcc={hcc1:X}/{hcc2:X} ports={ports} slots={max_slots}");

        // 확장 능력: USB Legacy Support 위치, Supported Protocol(포트별 USB2/USB3)
        let (legsup, proto) = Self::ext_caps(&cap, hcc1);
        dnote!("xhci legsup@{} protocol caps={}", legsup.unwrap_or(0), proto.known);

        // 1. 소유권 넘겨받기(USB Legacy Support)
        dstage!("xhci.own");
        let handoff = match legsup {
            Some(off) => Self::legacy_handoff(&cap, off, clk),
            None => (false, true),
        };
        // 같은 PCI 에 Intel EHCI 가 있으면 USB2 포트를 xHCI 쪽으로 돌린다(H81·Panther Point 등 — 안 하면 USB2 장치가 안 보인다)
        Self::intel_port_switch(t, &pci);
        // 컨트롤러가 준비(CNR=0)될 때까지(Linux: 최대 5 s) — 준비 전엔 레지스터를 건드리면 안 된다
        let cnr_ok = clk.wait(5_000_000, || op.read32(USBSTS) & STS_CNR == 0);
        dnote!("xhci cnr_wait ok={cnr_ok} sts={:X} cmd={:X}", op.read32(USBSTS), op.read32(USBCMD));

        // 2. 멈춤 → 리셋 (HCRST 를 쓴 직후 1 ms 쉼 — Intel 에서 드문 먹통 회피)
        dstage!("xhci.halt");
        op.write32(USBCMD, op.read32(USBCMD) & !CMD_RS);
        if !clk.wait(500_000, || op.read32(USBSTS) & STS_HCH != 0) {
            return Err(Error::Timeout("halt"));
        }
        dstage!("xhci.hcrst");
        op.write32(USBCMD, CMD_HCRST);
        clk.wait(logic::HCRST_SETTLE_US, || false);
        if !clk.wait(1_000_000, || op.read32(USBCMD) & CMD_HCRST == 0 && op.read32(USBSTS) & STS_CNR == 0) {
            return Err(Error::Timeout("reset"));
        }
        dnote!("xhci reset done +{}us", clk.now_us() - t0);
        // 쪽 크기: 4 KiB(비트 0) 지원해야 한다 — 우리 링·문맥·스크래치패드는 4 KiB 단위
        let pagesize = op.read32(PAGESIZE);
        if pagesize & 1 == 0 {
            dnote!("xhci pagesize={pagesize:X} (4K unsupported)");
            return Err(Error::Unsupported("page size"));
        }

        // 3. 슬롯 수, 장치 문맥 표(DCBAA), 임시 공간(scratchpad)
        dstage!("xhci.ring");
        let slots = max_slots.min(SLOTS);
        op.write32(CONFIG, u32::from(slots));
        let dcbaa = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
        let n_scratch = (((hcs2 >> 21) & 0x1f) << 5 | ((hcs2 >> 27) & 0x1f)) as usize;
        let (mut scratch_arr, mut scratch) = (None, None);
        if n_scratch > 0 {
            if n_scratch > 512 {
                return Err(Error::Unsupported("too many scratchpad buffers"));
            }
            let arr = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
            let bufs = pci.dma_alloc(t, n_scratch).ok_or(Error::Alloc)?;
            for i in 0..n_scratch {
                arr.write64(i * 8, bufs.dev_at(i * 4096));
            }
            // 컨트롤러가 no-snoop 으로 읽을 수 있으므로 0·주소 표를 CPU 캐시에서 메모리로 확정한다(사양 §4.20 / Table 4-11)
            bufs.flush_cache();
            arr.flush_cache();
            dcbaa.write64(0, arr.dev);
            scratch_arr = Some(arr);
            scratch = Some(bufs);
        }
        dcbaa.flush_cache();
        op.write64(DCBAAP, dcbaa.dev);

        // 4. 명령 링
        let cmd_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        let cmd_dev = cmd_buf.dev;
        let cmd = ProducerRing::new(DmaTrbs(cmd_buf), cmd_dev).map_err(|_| Error::Ring)?;
        op.write64(CRCR, cmd_dev | 1);

        // 5. 이벤트 링(조각 하나) + ERST
        let evt_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        let evt_dev = evt_buf.dev;
        let evt_n = evt_buf.len() / 16;
        let evt = EventRing::new(DmaTrbs(evt_buf), evt_dev);
        let erst = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
        erst.write64(0, evt_dev);
        erst.write32(8, evt_n as u32);
        let ir = rt.sub(IR0);
        ir.write32(ERSTSZ, 1);
        ir.write64(ERDP, evt_dev);
        ir.write64(ERSTBA, erst.dev);

        // 6. 포트 전원(포트 전원 제어가 있는 컨트롤러) — 켠 뒤 20 ms(사양 p405)
        if hcc1 & (1 << 3) != 0 {
            let mut powered = false;
            for p in 1..=ports {
                let o = 0x400 + 0x10 * (usize::from(p) - 1);
                let sc = op.read32(o);
                if sc & PORTSC_PP == 0 {
                    op.write32(o, (sc & PORTSC_KEEP) | PORTSC_PP);
                    powered = true;
                }
            }
            if powered {
                clk.wait(20_000, || false);
            }
        }

        // 7. 돌리기 (인터럽트 끔 — 폴링)
        dstage!("xhci.run");
        op.write32(USBCMD, CMD_RS);
        if !clk.wait(200_000, || op.read32(USBSTS) & STS_HCH == 0) {
            return Err(Error::Timeout("run"));
        }
        dnote!("xhci running +{}us sts={:X}", clk.now_us() - t0, op.read32(USBSTS));
        let mut x = Self {
            pci,
            op,
            rt,
            db,
            clk,
            ctx64,
            ports,
            version,
            handoff,
            dcbaa,
            scratch_arr,
            scratch,
            cmd,
            evt,
            erst,
            devs: [const { None }; DEVS],
            pending: [Trb { param: 0, status: 0, control: 0 }; 64],
            pending_n: 0,
            video_ep: (0, 0),
            video_q: [Trb { param: 0, status: 0, control: 0 }; VIDEO_Q],
            video_head: 0,
            video_n: 0,
            video_lost: 0,
            idle: None,
            idle_next: 0,
            xfer_limit_us: logic::TRANSFER_TIMEOUT_US,
            ids: (pci.vendor, pci.device),
            proto,
            dead: false,
            soft_retry_ok: logic::soft_retry_allowed(pci.vendor, pci.device),
            boot_port: 0,
            audio_ok: false,
            gone_ports: [false; 256],
            root_chg: [false; 256],
            clear_req: None,
            hub_st: [replug::HubSt::default(); DEVS],
            err_log: [(0, 0, 0, 0); ERR_LOG],
            err_n: 0,
            n_cmd: 0,
            n_xfer: 0,
        };
        // 명령 링이 도는지: 빈 명령 하나
        let r = x.command(Trb::noop_command());
        dnote!("xhci noop cmd {:?} +{}us", r.as_ref().map(|_| ()), clk.now_us() - t0);
        r?;
        Ok(x)
    }

    /// xHCI 확장 능력 목록을 한 번 훑어 USB Legacy Support(ID 1) 위치와 Supported Protocol(ID 2)로 포트별 USB2/USB3 를 알아낸다.
    fn ext_caps(cap: &Mmio, hcc1: u32) -> (Option<usize>, PortMap) {
        let mut off = ((hcc1 >> 16) as usize) * 4;
        let (mut legsup, mut map) = (None, PortMap::default());
        for _ in 0..64 {
            if off == 0 {
                break;
            }
            let d0 = cap.read32(off);
            if d0 & 0xff == 1 && legsup.is_none() {
                legsup = Some(off);
            }
            if let Some((major, first, count)) = logic::parse_protocol(d0, cap.read32(off + 8)) {
                map.add(major, first, count);
                dnote!("xhci proto usb{major}.{:02X} ports {first}..+{count}", (d0 >> 16) & 0xff);
            }
            let next = ((d0 >> 8) & 0xff) as usize;
            if next == 0 {
                break;
            }
            off += next * 4;
        }
        (legsup, map)
    }

    /// Intel xHCI 에서 USB2·USB3 포트를 EHCI 쪽에서 xHCI 쪽으로 넘기는 PCI 설정 레지스터(XUSB2PR 0xD0 ← USB2PRM 0xD4, USB3_PSSEN 0xD8 ← USB3PRM 0xDC).
    /// 같은 시스템에 Intel EHCI(클래스 0C0320)가 있을 때만(Linux `usb_enable_intel_xhci_ports`). 해 놓으면 USB2 장치가 xHCI 에 보인다.
    fn intel_port_switch(t: &BspToken, pci: &PciDev) {
        if pci.vendor != 0x8086 {
            return;
        }
        let mut pcis: [Option<PciDev>; 256] = [None; 256];
        let n = hal::uefi::bus::pci_devices(t, &mut pcis);
        let ehci = pcis[..n].iter().flatten().any(|d| d.vendor == 0x8086 && d.class == (0x0C, 0x03, 0x20));
        dnote!("xhci intel ehci_present={ehci}");
        if !logic::intel_port_switch_needed(pci.vendor, pci.cfg_read32(t, 0x2C).unwrap_or(0), ehci) {
            return;
        }
        for (from, to) in logic::INTEL_PORT_SWITCH {
            if let Some(v) = pci.cfg_read32(t, from) {
                let ok = pci.cfg_write32(t, to, v);
                dnote!("xhci intel port switch {from:X}={v:X} -> {to:X} ok={ok}");
            }
        }
    }

    /// xHCI 확장 능력의 USB Legacy Support: OS 소유 표시를 세우고 BIOS 소유가 풀리기를 기다린 뒤, SMI 를 끈다.
    /// 돌려주는 값: (원래 BIOS 소유였는지, 넘겨받았는지).
    /// BIOS 가 안 풀면 시간 초과 뒤 강제로 BIOS 소유를 끄고 OS 소유를 세운다(Linux `quirk_usb_handoff_xhci`).
    fn legacy_handoff(cap: &Mmio, off: usize, clk: Clock) -> (bool, bool) {
        let d0 = cap.read32(off);
        let bios = d0 & (1 << 16) != 0;
        // OS 소유 비트(바이트 3, 비트 24)를 세운다 — 32비트로 쓰되 BIOS 비트는 그대로.
        cap.write32(off, d0 | (1 << 24));
        let mut ok = clk.wait(1_000_000, || cap.read32(off) & (1 << 16) == 0);
        let mut forced = false;
        if !ok {
            // 1 초 안에 안 풀었다 — 강제로 가져온다
            let d = cap.read32(off);
            cap.write32(off, (d | (1 << 24)) & !(1 << 16));
            ok = cap.read32(off) & (1 << 16) == 0;
            forced = true;
        }
        // USBLEGCTLSTS: SMI 켜기 비트(0,4,13,14,15)를 끄고 상태 비트(29..31, 1 쓰면 지움)를 지운다.
        let c = cap.read32(off + 4);
        cap.write32(off + 4, (c & !0xE011) | 0xE000_0000);
        dnote!("xhci handoff legsup {d0:08X} -> {:08X} bios_owned={bios} forced={forced} ok={ok} ctl={c:08X}", cap.read32(off));
        (bios, ok)
    }

    fn ir(&self) -> Mmio {
        self.rt.sub(IR0)
    }

    /// 이벤트 하나를 기다린다(최대 `us`).
    fn next_event(&mut self, us: u64) -> Option<Trb> {
        let end = hal::time::tsc() + us * self.clk.ticks_per_us;
        loop {
            if let Some(e) = self.evt.pop() {
                self.ir().write64(ERDP, self.evt.dequeue_addr() | ERDP_EHB);
                return Some(e);
            }
            if self.op.read32(USBSTS) & STS_HSE != 0 || hal::time::tsc() > end {
                return None;
            }
            core::hint::spin_loop();
        }
    }

    /// 지금 시각(µs).
    fn now_us(&self) -> u64 {
        self.clk.now_us()
    }

    /// 최근 오류 고리에 한 줄 남긴다(종류 0 명령·1 전송, 슬롯, 끝점, 완료 코드 — 시간 초과는 0xFF, 걷어냄 실패 0xFE).
    fn note_err(&mut self, kind: u8, slot: u8, dci: usize, c: u8) {
        self.err_log[self.err_n as usize % ERR_LOG] = (kind, slot, dci as u8, c);
        self.err_n = self.err_n.wrapping_add(1);
    }

    /// 명령 하나를 보내고 완료를 기다린다. 성공이면 완료 이벤트(슬롯 번호 등)를 돌려준다.
    /// 평소 한도 5 s(사양엔 수치가 없다 — Linux 5 s, EDK2 10 s). 넘으면 Command Abort 로 명령 링을 되살리고(`abort_command`), 그래도 안 되면 `dead`.
    pub fn command(&mut self, t: Trb) -> Result<Trb, Error> {
        if self.dead {
            return Err(Error::Timeout("controller dead"));
        }
        // 멈춘 컨트롤러·시스템 오류 상태에 명령을 밀어 넣지 않는다(EDK2 `XhcCmdTransfer` 와 같은 사전 검사)
        let sts = self.op.read32(USBSTS);
        if sts & STS_HSE != 0 {
            self.dead = true;
            return Err(Error::HostError);
        }
        if sts & STS_HCH != 0 {
            return Err(Error::Timeout("controller halted"));
        }
        let kind = t.trb_type();
        let addr = self.cmd.push(t).map_err(|_| Error::Ring)?;
        self.db.write32(0, 0);
        self.n_cmd = self.n_cmd.wrapping_add(1);
        let deadline = self.now_us() + logic::CMD_TIMEOUT_US; // 다른 알림이 와도 늘리지 않는다
        loop {
            let left = deadline.saturating_sub(self.now_us());
            let Some(e) = (if left == 0 { None } else { self.next_event(left) }) else {
                return Err(self.command_timed_out(kind));
            };
            if e.trb_type() == TrbType::CommandCompletion as u8 && e.param == addr {
                let _ = self.cmd.retire_to(addr);
                let c = e.completion_code();
                if c != code::SUCCESS {
                    self.note_err(0, e.slot_id(), 0, c);
                }
                return if c == code::SUCCESS { Ok(e) } else { Err(Error::Command(c)) };
            }
            self.stash(e); // 다른 이벤트: 전송 알림은 보관, 나머지(포트 상태 변화 등)는 버림
        }
    }

    /// 명령이 5 s 안에 안 끝났다(또는 HSE) → 명령 링을 중단해 되살린다. 오류를 돌려준다.
    fn command_timed_out(&mut self, kind: u8) -> Error {
        self.note_err(0, 0, 0, 0xFF);
        if self.op.read32(USBSTS) & STS_HSE != 0 {
            self.dead = true;
            dnote!("cmd type={kind} HSE sts={:X}", self.op.read32(USBSTS));
            return Error::HostError;
        }
        let ok = logic::abort_command(&mut CmdAbort { x: self }, logic::ABORT_CRR_US);
        dnote!("cmd type={kind} timeout abort_ok={ok} crcr={:X}", self.op.read32(CRCR));
        if !ok {
            self.dead = true;
        }
        Error::Timeout("command")
    }

    fn portsc(&self, p: u8) -> u32 {
        self.op.read32(0x400 + 0x10 * (usize::from(p) - 1))
    }

    fn set_portsc(&self, p: u8, v: u32) {
        self.op.write32(0x400 + 0x10 * (usize::from(p) - 1), v);
    }

    /// 루트 포트 `p`를 리셋한다(`warm` = USB3 Warm Reset). 끝나길 기다리고 변화 표시를 지우고 회복 시간을 둔다. 리셋이 끝났으면 `true`
    /// (켜졌는지는 PED 로 따로 본다 — PRC 는 실패해도 선다).
    fn port_reset(&mut self, p: u8, warm: bool) -> bool {
        self.root_chg[usize::from(p)] = false;
        self.gone_ports[usize::from(p)] = false; // 새로 잡으려는 포트: 이전 "빠짐" 표시를 버린다
        let sc = self.portsc(p);
        self.set_portsc(p, (sc & PORTSC_KEEP) | if warm { PORTSC_WPR } else { PORTSC_PR });
        let _ = self.portsc(p); // 쓰기를 밀어 낸다
        let limit = if warm { 1_000_000 } else { 500_000 };
        let done = self.clk.wait(limit, || {
            let s = self.portsc(p);
            s & PORTSC_PR == 0 && s & (PORTSC_PRC | PORTSC_WRC) != 0
        });
        let sc = self.portsc(p);
        self.set_portsc(p, (sc & PORTSC_KEEP) | (sc & PORTSC_CHANGES)); // 변화 표시 지우기
        if done {
            self.clk.wait(logic::PORT_RESET_RECOVERY_US, || false); // 리셋 뒤 회복 시간
        }
        done
    }

    /// 루트 포트 `p` 를 켠 뒤 변화 표시를 지우고 PORTSC 를 돌려준다(속도 읽기용).
    fn port_finish(&mut self, p: u8) -> u32 {
        let sc = self.portsc(p);
        self.set_portsc(p, (sc & PORTSC_KEEP) | (sc & PORTSC_CHANGES));
        self.portsc(p)
    }

    /// 전송 링에 TRB 들을 넣고, 그 묶음이 끝날 때까지 기다린다. (완료 코드, 남은 바이트)
    /// 기다리는 동안 다른 끝점(키보드 등)의 완료 알림이 오면 따로 보관한다.
    /// 오류로 끝나면(STALL·Babble·Transaction Error 등 — 끝점이 Halted) 끝점을 복구해 두고(`recover_endpoint`) 그 코드를 그대로 돌려준다.
    /// 시간 초과(5 s)면 Stop Endpoint 로 걸린 TD 를 걷어내고(그 사이 끝났으면 성공으로 처리) `Err(Timeout)`. `oc` = 이 장치의 출력 문맥(끝점 상태 읽기).
    /// 기다리는 동안 장치가 달린 루트 포트 `port` 의 연결이 없고 PLS=RxDetect 인 채 50 ms 이어지면(`logic::port_absent`, 뽑음; Inactive·Compliance 같은 링크 오류는 제외 — 5 s 경로의 웜리셋 복구를 살린다) 5 s 를 다 기다리지 않고 같은 걷어내기를 한 뒤 `Err(NoDevice)`.
    /// 빠진 것으로 알려진 포트에는 새 전송도 걸지 않고 바로 `Err(NoDevice)` (포트에 연결이 다시 보이면 평소대로).
    /// EP0(제어)도 같다 — 복구 없이 두면 STALL 한 번에 이후 제어 요청마다 시간 초과가 쌓인다.
    fn transfer(&mut self, slot: u8, port: u8, dci: usize, ring: &mut ProducerRing<DmaTrbs>, oc: &DmaBuf, trbs: &[Trb]) -> Result<(u8, u32), Error> {
        if port != 0 && self.gone_ports[usize::from(port)] {
            if logic::still_gone(self.portsc(port)) {
                return Err(Error::NoDevice); // 뽑힌 장치: 걸지 않는다(걸어 봐야 5 s 를 기다리게 된다)
            }
            self.gone_ports[usize::from(port)] = false; // 다시 꽂혔다
        }
        let mut addrs = [0u64; 32];
        // 앞 전송의 늦은 알림이 남아 있으면 이번 것으로 잘못 보지 않게 버린다 (`transfer` 로 거는 끝점에는 그 밖에 걸린 것이 없다)
        self.purge_pending(slot, dci);
        for (i, &t) in trbs.iter().enumerate() {
            addrs[i] = ring.push(t).map_err(|_| Error::Ring)?;
        }
        let n = trbs.len();
        let last = addrs[n - 1];
        self.db.write32(usize::from(slot) * 4, dci as u32);
        self.n_xfer = self.n_xfer.wrapping_add(1);
        let mut deadline = self.now_us() + self.xfer_limit_us;
        let mut gone = logic::GoneWatch::new(self.now_us());
        let mut vanished = false;
        let done = loop {
            // 기다리는 동안 다른 장치를 돌본다. 그 일이 이벤트 링을 비우면 이번 알림도 보관함에 들어가므로 거기부터 본다
            self.run_idle();
            if port != 0 && gone.due(self.now_us()) && gone.feed(self.now_us(), self.portsc(port)) {
                self.gone_ports[usize::from(port)] = true;
                vanished = true;
                break None;
            }
            let kept = self.pending[..self.pending_n].iter().position(|e| e.slot_id() == slot && usize::from(e.endpoint_id()) == dci && addrs[..n].contains(&e.param));
            let e = match kept {
                Some(i) => {
                    let e = self.pending[i];
                    self.pending.copy_within(i + 1..self.pending_n, i);
                    self.pending_n -= 1;
                    e
                }
                None => {
                    let left = deadline.saturating_sub(self.now_us());
                    let wait = left.min(if self.idle.is_some() { IDLE_US } else { logic::GONE_POLL_US }); // 연결을 살필 수 있게 길게 막히지 않는다
                    match self.next_event(wait) {
                        Some(e) => e,
                        None if self.now_us() < deadline && self.op.read32(USBSTS) & STS_HSE == 0 => continue,
                        None => break None,
                    }
                }
            };
            if e.trb_type() != TrbType::TransferEvent as u8 {
                continue;
            }
            if e.slot_id() != slot || usize::from(e.endpoint_id()) != dci || !addrs[..n].contains(&e.param) {
                self.stash(e); // 다른 장치·끝점의 알림 — 나중에 그쪽이 가져간다
                continue;
            }
            // 이 전송이 나아갔을 때만 시간을 다시 준다. 남의 알림(USB 소리는 2 ms 마다)으로 늘리면 답 없는 장치를 끝없이 기다린다
            deadline = self.now_us() + self.xfer_limit_us;
            let c = e.completion_code();
            if e.param == last || c != code::SUCCESS {
                let _ = ring.retire_to(last);
                break Some((c, e.residual()));
            }
        };
        match done {
            Some((c, res)) if code::is_ok(c) => Ok((c, res)),
            Some((c, res)) => {
                self.note_err(1, slot, dci, c);
                let _ = self.recover_endpoint(slot, dci, ring, Some(oc));
                Ok((c, res)) // 호출 쪽이 완료 코드를 오류로 바꾼다(끝점은 이미 되살려 둠)
            }
            None => {
                if self.op.read32(USBSTS) & STS_HSE != 0 {
                    self.dead = true;
                    self.note_err(3, slot, dci, 4);
                    return Err(Error::HostError);
                }
                self.note_err(1, slot, dci, if vanished { 0xFD } else { 0xFF });
                // 마지막 순간에 끝났을 수 있다(EDK2: Stop 이 이미 끝났다고 하면 성공) — 먼저 이벤트를 비워 본다
                self.pump();
                let early = self.take_done(slot, dci, last);
                let stopped = self.recover_endpoint_keep_events(slot, dci, ring, Some(oc));
                // Stop 을 기다리는 동안 끝났다면 이제 와 있다
                let late = early.or_else(|| self.take_done(slot, dci, last));
                self.purge_pending(slot, dci);
                dnote!("xfer {} slot={slot} dci={dci} port={port} recover={stopped} completed_meanwhile={}", if vanished { "device gone" } else { "timeout" }, late.is_some());
                match late {
                    Some(e) => {
                        let _ = ring.retire_to(last);
                        Ok((e.completion_code(), e.residual()))
                    }
                    None if vanished => Err(Error::NoDevice),
                    None => Err(Error::Timeout("transfer")),
                }
            }
        }
    }

    /// 전송을 기다리는 동안 `f(ctx, self)` 를 [`IDLE_US`] 마다 부르게 한다. `f` 안에서 거는 전송은 `f` 를 다시 부르지 않는다.
    /// `f` 는 지금 전송 중인 장치(저장장치)의 끝점을 만지면 안 된다. 다 쓰면 [`Xhci::clear_idle`].
    pub fn set_idle(&mut self, f: IdleFn, ctx: usize) {
        self.idle = Some((f, ctx));
    }

    pub fn clear_idle(&mut self) {
        self.idle = None;
    }

    fn run_idle(&mut self) {
        if self.idle.is_none() || self.now_us() < self.idle_next {
            return;
        }
        if let Some((f, ctx)) = self.idle.take() {
            f(ctx, self);
            self.idle = Some((f, ctx));
            self.idle_next = self.now_us() + IDLE_US;
        }
    }

    /// 보관한 알림 중 이 TD 의 마지막 TRB 가 성공으로 끝났다는 것이 있으면 꺼낸다.
    fn take_done(&mut self, slot: u8, dci: usize, last: u64) -> Option<Trb> {
        let i = self.pending[..self.pending_n]
            .iter()
            .position(|e| e.slot_id() == slot && usize::from(e.endpoint_id()) == dci && e.param == last && code::is_ok(e.completion_code()))?;
        let e = self.pending[i];
        self.pending.copy_within(i + 1..self.pending_n, i);
        self.pending_n -= 1;
        Some(e)
    }

    /// 끝점 되살리기(복구하면서 걸린 요청은 버림): 끝점 상태를 출력 문맥에서 읽어 Halted 면 Reset Endpoint, Running 이면 Stop Endpoint,
    /// 그다음 읽을 자리를 링의 다음 쓸 칸으로 옮긴다(Set TR Dequeue). 상태를 못 읽는 경로(`oc` 가 `None`)는 Reset·Stop 을 둘 다 시도한다.
    /// CLEAR_FEATURE(ENDPOINT_HALT)는 보내지 않는다(제어 끝점은 필요 없고, 다른 끝점은 위 계층이 따로). 성공 여부를 돌려준다.
    fn recover_endpoint(&mut self, slot: u8, dci: usize, ring: &mut ProducerRing<DmaTrbs>, oc: Option<&DmaBuf>) -> bool {
        let ok = self.recover_endpoint_keep_events(slot, dci, ring, oc);
        self.purge_pending(slot, dci); // 세운 전송의 늦은 완료 알림 버리기
        ok
    }

    /// [`Self::recover_endpoint`] 인데 보관한 알림은 그대로 둔다(호출 쪽이 먼저 훑어볼 때).
    fn recover_endpoint_keep_events(&mut self, slot: u8, dci: usize, ring: &mut ProducerRing<DmaTrbs>, oc: Option<&DmaBuf>) -> bool {
        let (ptr, cycle) = ring.enqueue_state();
        let c64 = self.ctx64;
        let ok = logic::recover_ep(&mut EpAdapter { x: self, slot, dci: dci as u8, ptr, cycle, oc, c64 });
        if ok {
            ring.discard_in_flight();
        } else {
            dnote!("ep recover failed slot={slot} dci={dci}");
        }
        ok
    }

    /// 보관 중인 전송 알림 중 `slot`·`dci` 것을 버린다.
    fn purge_pending(&mut self, slot: u8, dci: usize) {
        let mut w = 0;
        for r in 0..self.pending_n {
            let e = self.pending[r];
            if !(e.slot_id() == slot && usize::from(e.endpoint_id()) == dci) {
                self.pending[w] = e;
                w += 1;
            }
        }
        self.pending_n = w;
    }

    /// 다른 장치용 전송 완료 알림 보관. 가득 차면 여럿 쌓인 끝점(소리처럼 계속 흐르는 것)의 가장 오래된 것을 버린다 —
    /// 키보드·마우스·패드는 늘 하나만 걸려 있어 그 하나를 버리면 다시 걸지 못해 그 장치가 멎는다.
    fn stash(&mut self, e: Trb) {
        if e.trb_type() != TrbType::TransferEvent as u8 {
            return;
        }
        if self.video_ep.0 != 0 && e.slot_id() == self.video_ep.0 && usize::from(e.endpoint_id()) == self.video_ep.1 {
            if self.video_n == VIDEO_Q {
                self.video_head = (self.video_head + 1) % VIDEO_Q;
                self.video_n -= 1;
                self.video_lost = self.video_lost.wrapping_add(1);
            }
            self.video_q[(self.video_head + self.video_n) % VIDEO_Q] = e;
            self.video_n += 1;
            return;
        }
        if self.pending_n == self.pending.len() {
            let i = logic::stash_victim(&self.pending, |e| (e.slot_id(), e.endpoint_id()));
            self.pending.copy_within(i + 1.., i);
            self.pending_n -= 1;
        }
        self.pending[self.pending_n] = e;
        self.pending_n += 1;
    }

    /// 영상 알림을 받을 끝점을 정한다(`(0, 0)` = 끔). 담아 둔 것은 버린다.
    fn video_open(&mut self, slot: u8, dci: usize) {
        self.video_ep = (slot, dci);
        (self.video_head, self.video_n, self.video_lost) = (0, 0, 0);
    }

    fn video_event(&mut self) -> Option<Trb> {
        if self.video_n == 0 {
            return None;
        }
        let e = self.video_q[self.video_head];
        self.video_head = (self.video_head + 1) % VIDEO_Q;
        self.video_n -= 1;
        Some(e)
    }

    fn video_lost(&self) -> u32 {
        self.video_lost
    }

    /// 이벤트 링에 쌓인 것을 전부 꺼내 전송 알림은 보관한다(기다리지 않음).
    pub fn pump(&mut self) {
        while let Some(e) = self.evt.pop() {
            self.ir().write64(ERDP, self.evt.dequeue_addr() | ERDP_EHB);
            self.stash(e);
        }
    }

    /// 슬롯 `slot`, 끝점 `dci`의 보관된 전송 알림 하나를 꺼낸다.
    fn take_pending(&mut self, slot: u8, dci: usize) -> Option<Trb> {
        let i = self.pending[..self.pending_n].iter().position(|e| e.slot_id() == slot && usize::from(e.endpoint_id()) == dci)?;
        let e = self.pending[i];
        self.pending.copy_within(i + 1..self.pending_n, i);
        self.pending_n -= 1;
        Some(e)
    }

    /// 장치 하나를 붙인다: 슬롯 → 주소 → EP0 → 장치·설정 서술자. `route`·`parent`·`tier`는 허브 뒤 장치용.
    /// 실패하면 슬롯을 Disable Slot 으로 돌려주고(Default 로 남으면 새 슬롯을 막는다) 한 번 더 시도한다(EDK2 `XHC_INIT_DEVICE_SLOT_RETRIES`=1, 간격 100 ms).
    /// 루트 포트 바로 밑 장치는 두 번째 시도 앞에서 포트를 리셋한다.
    fn address_device(&mut self, t: &BspToken, port: u8, speed: Speed, route: u32, parent: Option<(u8, u8)>, tier: u8) -> Result<Dev, Error> {
        let mut last = Error::NoDevice;
        for attempt in 0..2u8 {
            match self.address_device_once(t, port, speed, route, parent, tier) {
                Ok(d) => return Ok(d),
                Err(e) => {
                    dnote!("addr p{port} r{route:X} try{attempt} failed {e:?}");
                    last = e;
                    if self.dead || matches!(e, Error::Alloc | Error::Unsupported(_) | Error::HostError | Error::Ring) {
                        break;
                    }
                    self.clk.wait(100_000, || false);
                    if attempt == 0 && route == 0 && tier == 0 {
                        let ok = self.port_reset(port, false);
                        dnote!("addr p{port} re-reset ok={ok} sc={:X}", self.portsc(port));
                    }
                }
            }
        }
        Err(last)
    }

    /// 슬롯 반납(실패한 주소 주기·열거 뒤). 성공 여부. DCBAA 칸을 0 으로, 10 ms 쉼(EDK2·Linux 와 같게).
    fn disable_slot(&mut self, slot: u8) -> bool {
        let ok = self.command(Trb::disable_slot(slot)).is_ok();
        self.dcbaa.write64(usize::from(slot) * 8, 0);
        self.clk.wait(10_000, || false);
        ok
    }

    /// 실패한 장치 하나 정리: 슬롯을 돌려주고, 컨트롤러가 더는 안 쓸 때만 버퍼를 푼다(돌려주기에 실패했으면 컨트롤러가 아직 읽을 수 있어 그냥 둔다).
    fn discard_dev(&mut self, t: &BspToken, d: Dev) {
        if self.disable_slot(d.slot) && !self.dead {
            d.free(t);
        }
    }

    fn address_device_once(&mut self, t: &BspToken, port: u8, speed: Speed, route: u32, parent: Option<(u8, u8)>, tier: u8) -> Result<Dev, Error> {
        let slot = self.command(Trb::enable_slot())?.slot_id();
        let pci = self.pci;
        let alloc = |pages| pci.dma_alloc(t, pages);
        let (Some(out_ctx), Some(in_ctx), Some(io), Some(ep0_buf)) = (alloc(1), alloc(1), alloc(1), alloc(RING_PAGES)) else {
            self.disable_slot(slot);
            return Err(Error::Alloc); // (일부만 잡혔다면 그 버퍼는 샌다 — 메모리가 바닥난 상황)
        };
        let ep0_dev = ep0_buf.dev;
        let Ok(ep0) = ProducerRing::new(DmaTrbs(ep0_buf), ep0_dev) else {
            self.disable_slot(slot);
            return Err(Error::Ring);
        };
        self.dcbaa.write64(usize::from(slot) * 8, out_ctx.dev);
        let c64 = self.ctx64;
        let mps0 = speed.ep0_max_packet();
        put_ctx(&in_ctx, 0, ctx::input_control(0b11, 0), c64);
        put_ctx(&in_ctx, 1, ctx::slot_ext(speed, port, 1, route, parent, None), c64);
        put_ctx(&in_ctx, 2, ctx::endpoint(EpType::Control, mps0, 0, 0, ep0_dev, 8), c64);
        let mut d = Dev {
            slot,
            port,
            speed,
            route,
            tier,
            tt: parent,
            out_ctx,
            in_ctx,
            io,
            ep0,
            device: DeviceDesc { usb_version: 0, max_packet0: 0, vendor: 0, product: 0, i_product: 0, configs: 0 },
            cfg: [0; 512],
            cfg_len: 0,
            hub_ports: 0,
        };
        match self.address_steps(&mut d, mps0, ep0_dev) {
            Ok(()) => Ok(d),
            Err(e) => {
                self.discard_dev(t, d);
                Err(e)
            }
        }
    }

    /// Address Device 와 서술자 읽기(`address_device_once` 의 뒷부분 — 실패하면 부른 쪽이 슬롯을 돌려준다).
    fn address_steps(&mut self, d: &mut Dev, mut mps0: u16, ep0_dev: u64) -> Result<(), Error> {
        let (slot, speed, c64) = (d.slot, d.speed, self.ctx64);
        self.command(Trb::address_device(d.in_ctx.dev, slot))?;
        // SET_ADDRESS 직후 장치 회복 시간(USB2 §9.2.6.3 2 ms, Linux·TinyUSB 10 ms — 사양은 소프트웨어가 잰다고만 함)
        self.clk.wait(logic::SET_ADDRESS_RECOVERY_US, || false);
        // 장치 서술자 앞 8바이트 → 전속(Full)이면 EP0 최대 패킷 고치기
        let mut d8 = [0u8; 8];
        d.control_in(self, desc::get_descriptor(1, 0, 8), &mut d8)?;
        if speed == Speed::Full && u16::from(d8[7]) != mps0 && d8[7] != 0 {
            mps0 = u16::from(d8[7]);
            d.in_ctx.zero();
            put_ctx(&d.in_ctx, 0, ctx::input_control(0b10, 0), c64);
            put_ctx(&d.in_ctx, 2, ctx::endpoint(EpType::Control, mps0, 0, 0, ep0_dev, 8), c64);
            self.command(Trb { param: d.in_ctx.dev, status: 0, control: ((TrbType::EvaluateContext as u32) << 10) | (u32::from(slot) << 24) })?;
        }
        let mut d18 = [0u8; 18];
        d.control_in(self, desc::get_descriptor(1, 0, 18), &mut d18)?;
        d.device = desc::parse_device(&d18).ok_or(Error::Unsupported("bad device descriptor"))?;
        let mut h = [0u8; 9];
        d.control_in(self, desc::get_descriptor(2, 0, 9), &mut h)?;
        let total = usize::from(u16::from_le_bytes([h[2], h[3]])).min(d.cfg.len());
        let mut cfg = [0u8; 512];
        d.control_in(self, desc::get_descriptor(2, 0, total as u16), &mut cfg[..total])?;
        d.cfg = cfg;
        d.cfg_len = total;
        Ok(())
    }

    /// 붙은 장치를 모두 찾아 분류한다: 허브는 풀어서 그 뒤 장치까지, USB 저장장치(BOT)·HID 키보드는 사용 준비,
    /// 나머지는 "지원 안 함"으로 센다(이 컨트롤러를 넘겨받아도 되는지 판단하는 재료).
    ///
    /// 포트는 "처음 한 번 훑기"가 아니라 상태가 날 때까지 돌며 본다(Redox 구조 + 포트 상태 변화 재처리): HCRST 뒤 모든 포트가 다시 연결을 잡는 동안
    /// ① 연결이 100 ms 안정돼야(디바운스) 손댄다 ② USB3 는 CCS=0 이어도 링크 훈련 중이면 기다린다 ③ Inactive/Compliance 에 갇히면 Warm Reset ④ 리셋은 PED=1 로 확인.
    /// 부팅 USB 의 루트 포트(`set_boot_port`)가 켜질 때까지 최대 3 s, 모르면 최대 1.5 s 보되, 모든 포트가 잠잠하면 0.5~0.6 s 뒤에 끝낸다.
    pub fn enumerate(&mut self, t: &BspToken) -> Found {
        let mut f = Found::default();
        dstage!("xhci.enum");
        let n = usize::from(self.ports).min(MAX_ENUM_PORTS);
        let hint = usize::from(self.boot_port);
        let (min_us, max_us) = if hint != 0 { (600_000, 3_000_000) } else { (500_000, 1_500_000) };
        let mut track = [PortTrack::default(); MAX_ENUM_PORTS];
        let mut done = [false; MAX_ENUM_PORTS];
        const LOG_AT: [u64; 5] = [0, 100_000, 300_000, 600_000, 1_000_000];
        let mut next_log = 0;
        let t0 = self.now_us();
        loop {
            let now = self.now_us() - t0;
            if next_log < LOG_AT.len() && now >= LOG_AT[next_log] {
                self.log_ports(now / 1000);
                next_log += 1;
            }
            let mut busy = false;
            for p in 1..=n {
                if done[p - 1] {
                    continue;
                }
                let port = p as u8;
                let usb3 = self.proto.is_usb3(port);
                let sc = self.portsc(port);
                match logic::judge(&mut track[p - 1], sc, usb3, now) {
                    PortVerdict::Absent => {}
                    PortVerdict::Wait => busy = true,
                    v @ (PortVerdict::Reset | PortVerdict::WarmReset) => {
                        busy = true;
                        let warm = v == PortVerdict::WarmReset;
                        let ok = self.port_reset(port, warm);
                        dnote!("p{p} {} reset done={ok} sc={sc:X} -> {:X}", if warm { "warm" } else { "hot" }, self.portsc(port));
                    }
                    PortVerdict::SetRxDetect => {
                        busy = true;
                        let sc = self.portsc(port);
                        self.set_portsc(port, (sc & PORTSC_KEEP) | (u32::from(logic::pls::RX_DETECT) << 5) | PORTSC_LWS);
                        dnote!("p{p} disabled -> RxDetect sc={sc:X}");
                    }
                    PortVerdict::GaveUp => {
                        done[p - 1] = true;
                        f.unsupported += 1;
                        f.last_error = Some(Error::Timeout("port enable"));
                        dnote!("p{p} gave up sc={:X}", self.portsc(port));
                    }
                    PortVerdict::Ready => {
                        done[p - 1] = true;
                        let sc = self.port_finish(port);
                        match Speed::from_portsc_for(sc, usb3) {
                            None => {
                                f.unsupported += 1;
                                f.last_error = Some(Error::Unsupported("port speed"));
                                dnote!("p{p} unknown speed psiv={} sc={sc:X}", (sc >> 10) & 0xf);
                            }
                            Some(speed) => {
                                dnote!("p{p} up {speed:?} psiv={} usb3={usb3} +{}ms", (sc >> 10) & 0xf, now / 1000);
                                match self.address_device(t, port, speed, 0, None, 0) {
                                    Ok(d) => self.probe(t, &mut f, d),
                                    Err(e) => {
                                        f.unsupported += 1;
                                        f.last_error = Some(e);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let boot_ok = hint == 0 || hint > n || done[hint - 1];
            if now >= max_us || (now >= min_us && !busy && boot_ok) {
                break;
            }
            self.clk.wait(10_000, || false);
        }
        dnote!(
            "enum done +{}ms devs={} hubs={} unsup={} msc={} kbd={} mouse={} pad={} last={:?} lastdev={:04X}:{:04X}",
            (self.now_us() - t0) / 1000,
            f.devices,
            f.hubs,
            f.unsupported,
            f.msc.is_some(),
            f.kbd.is_some(),
            f.mouse.is_some(),
            f.pad.is_some(),
            f.last_error,
            f.last_unsupported.0,
            f.last_unsupported.1
        );
        f
    }

    /// 눈에 띄는 포트(연결됐거나 RxDetect 가 아닌 것)의 PORTSC 를 한 줄씩 남긴다(열거 시작 0·100·300·600·1000 ms).
    fn log_ports(&self, ms: u64) {
        for p in 1..=self.ports.min(MAX_ENUM_PORTS as u8) {
            let sc = self.portsc(p);
            if sc & PORTSC_CCS != 0 || logic::portsc_pls(sc) != logic::pls::RX_DETECT {
                dnote!("t={ms}ms p{p} sc={sc:08X} ccs={} ped={} pr={} pls={} psiv={} usb3={}", sc & 1, (sc >> 1) & 1, (sc >> 4) & 1, logic::portsc_pls(sc), (sc >> 10) & 0xf, self.proto.is_usb3(p));
            }
        }
    }

    /// 붙은 장치 하나를 종류에 따라 처리한다.
    fn probe(&mut self, t: &BspToken, f: &mut Found, mut d: Dev) {
        dnote!("dev p{} r{:X} {:04X}:{:04X} {:?} cls={}", d.port, d.route, d.device.vendor, d.device.product, d.speed, d.cfg.get(9 + 5).copied().unwrap_or(0));
        f.devices += 1;
        let cfg = d.cfg;
        let cfg = &cfg[..d.cfg_len];
        if let Some((cv, ..)) = desc::find_hub(cfg)
            && d.speed.is_super()
        {
            // USB3(SuperSpeed) 허브: 그 뒤의 SuperSpeed 장치(USB3 메모리)를 붙인다. 실패하면 예전처럼 쓰지 않고 둔 허브로 센다
            // ("모르는 장치"로 세지 않음 — 같은 허브의 USB2 쪽이 따로 보여 키보드·마우스는 그쪽에 있음)
            f.hubs += 1;
            if let Err(e) = self.setup_hub3(t, f, &mut d, cv) {
                dnote!("hub3 p{} r{:X} failed {:?} - USB3 hub ignored", d.port, d.route, e);
                f.usb3_hubs += 1;
            }
            self.keep(d);
        } else if let Some((cv, ..)) = desc::find_hub(cfg) {
            f.hubs += 1;
            if let Err(e) = self.setup_hub(t, f, &mut d, cv) {
                f.last_error = Some(e);
                f.unsupported += 1;
            }
            self.keep(d);
        } else if desc::find_msc_bot(cfg).is_some() && (f.msc.is_none() || f.msc_more.iter().any(Option::is_none)) {
            match self.setup_msc(t, d) {
                Ok(m) if f.msc.is_none() => f.msc = Some(m),
                Ok(m) => {
                    if let Some(slot) = f.msc_more.iter_mut().find(|s| s.is_none()) {
                        *slot = Some(m);
                    }
                    f.extra_msc += 1;
                    f.unsupported += 1;
                }
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.kbd.is_none() && desc::find_hid_keyboard(cfg).is_some() {
            let combo = match (desc::find_hid_keyboard(cfg), desc::find_hid_mouse(cfg)) {
                (Some(k), Some(m)) if f.mouse.is_none() && k.iface != m.iface && k.config_value == m.config_value => Some((k, m)),
                _ => None,
            };
            if let Some((ki, mi)) = combo {
                match self.setup_kbd_mouse(t, d, ki, mi) {
                    Ok((k, m)) => {
                        f.kbd = Some(k);
                        f.mouse = Some(m);
                    }
                    Err(e) => {
                        f.last_error = Some(e);
                        f.unsupported += 1;
                    }
                }
            } else {
                match self.setup_kbd(t, d) {
                    Ok(k) => f.kbd = Some(k),
                    Err(e) => {
                        f.last_error = Some(e);
                        f.unsupported += 1;
                    }
                }
            }
        } else if f.mouse.is_none() && desc::find_hid_mouse(cfg).is_some() {
            match self.setup_mouse(t, d) {
                Ok(m) => f.mouse = Some(m),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if (f.pad.is_none() || f.pad2.is_none()) && (desc::find_xbox360(cfg).is_some() || desc::find_hid_generic(cfg).is_some()) && !(self.audio_ok && usb_host::uac::find_audio(cfg).is_some()) {
            match self.setup_pad(t, d) {
                Ok(p) if f.pad.is_none() => f.pad = Some(p),
                Ok(p) => f.pad2 = Some(p),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.nic.is_none() && r8152_id(d.device.vendor, d.device.product) && desc::find_vendor_bulk(cfg).is_some() {
            match self.setup_nic(t, d) {
                Ok(n) => f.nic = Some(n),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.nic.is_none() && asix::is_asix(d.device.vendor, d.device.product) && desc::find_vendor_bulk(cfg).is_some() {
            // ASIX AX88772/AX88179 USB 랜 (9.0.23 `usbnic_asix.c` 이식 — C 판에서도 미시험)
            match self.setup_nic_asix(t, d) {
                Ok(n) => f.nic = Some(n),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.usb_wifi.is_none()
            && let Some(id) = usbwifi::lookup(d.device.vendor, d.device.product)
            && let Some(eps) = usbwifi::find_vendor_eps(cfg)
        {
            // USB 무선 동글 (MT7610U …): 칩은 켜지 않고 번호만 읽은 뒤 벌크 길 4개를 잡아 둔다. 켜는 일은 USB 무선 블록 몫 (IO 코어, "모르는 장치"로 세지 않음)
            let seen = self.peek_usb_wifi(&mut d, id, &eps);
            f.usb_wifi = Some(seen);
            if seen.rev.is_some_and(usbwifi::mt76x0_rev_ok) {
                match self.setup_usb_wifi(t, d, seen) {
                    Ok(p) => {
                        dnote!("usbwifi p{} rings=ok (cmd {:02X} be {:02X} rx {:02X} resp {:02X})", p.port(), p.roles.cmd, p.roles.ac[0], p.roles.rx, p.roles.cmd_resp);
                        f.usb_wifi_pipe = Some(p);
                    }
                    Err((e, d)) => {
                        dnote!("usbwifi rings=fail {:?}", e);
                        f.last_error = Some(e);
                        self.keep(d);
                    }
                }
            } else {
                self.keep(d);
            }
        } else if f.midi.is_none() && desc::find_midi(cfg).is_some() {
            match self.setup_midi(t, d) {
                Ok(m) => f.midi = Some(m),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.camera.is_none() && usb_host::uvc::is_video(cfg) {
            // 카메라(마이크가 함께 있는 웹캠도 여기서): 켜지 않고 준비만. 쓸 수 없는 모양이면 그대로 둔다("모르는 장치"로 세지 않음)
            match self.setup_camera(t, d) {
                Ok(c) => f.camera = Some(c),
                Err(d) => self.keep(d),
            }
        } else if f.audio.is_none() && self.wants_audio(cfg) {
            // USB 오디오(UAC1·UAC2 재생). MIDI 를 함께 가진 장치는 위의 MIDI 가 먼저 가져간다(장치 하나 = 드라이버 하나)
            match self.setup_audio(t, d) {
                Ok(a) => f.audio = Some(a),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if f.nic.is_none() && self.ecm_config(&mut d) {
            // USB 랜(CDC-ECM, 표준 클래스). 설정이 여럿이면(QEMU usb-net 은 RNDIS 와 ECM 둘) ECM 이 있는 설정을 골라 읽어 둔다
            match self.setup_nic_ecm(t, d) {
                Ok(n) => f.nic = Some(n),
                Err(e) => {
                    f.last_error = Some(e);
                    f.unsupported += 1;
                }
            }
        } else if desc::ignorable(d.device.vendor, cfg) {
            // 웹캠·블루투스·지문 인식기 …: "모르는 장치"로 세지 않고, 설정하지 않은 채 둔다(끝점이 없어 사건도 없음)
            dnote!("p{} {:04X}:{:04X} ignored (not used by MSX)", d.port, d.device.vendor, d.device.product);
            self.keep(d);
        } else {
            f.unsupported += 1;
            f.last_unsupported = (d.device.vendor, d.device.product);
            self.keep(d);
        }
    }

    /// 쓰지 않는 장치(허브·지원 안 하는 장치)는 컨트롤러를 멈출 때까지 들고 있다가 그때 버퍼를 돌려준다.
    /// USB 무선 동글을 알아보기만 한다: 설정 고르기 → 칩 번호(ASIC_VERSION)·MAC 판(MAC_CSR0) 읽기 두 번. 쓰기는 없다.
    /// 첫 읽기가 안 되면 둘째는 하지 않는다 (부팅이 제어 전송 시간 초과를 두 번 기다리지 않게).
    fn peek_usb_wifi(&mut self, d: &mut Dev, id: &'static usbwifi::UsbWifiId, eps: &usbwifi::VendorEps) -> UsbWifiSeen {
        let mut s = UsbWifiSeen { vid: id.vid, pid: id.pid, chip: id.chip, port: d.port, route: d.route, eps: *eps, rev: None, mac_rev: None, configured: false };
        s.configured = d.control_out(self, desc::set_configuration(eps.config_value)).is_ok();
        let rd = |x: &mut Self, d: &mut Dev, addr: u32| {
            let mut v = [0u8; 4];
            d.control_in(x, usbwifi::mt76_read32(addr), &mut v).ok().map(|()| u32::from_le_bytes(v))
        };
        if s.configured {
            s.rev = rd(self, d, usbwifi::MT76_ASIC_VERSION);
            if s.rev.is_some() {
                s.mac_rev = rd(self, d, usbwifi::MT76_MAC_CSR0);
            }
        }
        let roles = usbwifi::mt76_roles(eps).is_some();
        dnote!(
            "usbwifi p{} r{:X} {:04X}:{:04X} {} cfg={} if={} in={:02X?} out={:02X?} mps={}/{} roles={} set_cfg={} rev={:08X} macrev={:08X} chip_ok={}",
            s.port,
            s.route,
            s.vid,
            s.pid,
            s.chip,
            eps.config_value,
            eps.iface,
            eps.ins(),
            eps.outs(),
            eps.in_max_packet,
            eps.out_max_packet,
            roles,
            s.configured,
            s.rev.unwrap_or(0xFFFF_FFFF),
            s.mac_rev.unwrap_or(0xFFFF_FFFF),
            s.rev.is_some_and(usbwifi::mt76x0_rev_ok)
        );
        s
    }

    fn keep(&mut self, d: Dev) {
        if let Some(slot) = self.devs.iter_mut().find(|s| s.is_none()) {
            *slot = Some(d);
        }
        // 자리가 없으면 버퍼가 새지만(부팅 서비스 메모리, 재부팅이면 회수) 8개를 넘는 장치는 이 단계에서 드물다.
    }

    /// USB2 허브: 설정 → 서술자 → 슬롯 문맥에 허브 표시. 메모리를 잡지 않아 켠 뒤 새로 꽂은 허브에도 쓴다.
    fn hub_configure(&mut self, hub: &mut Dev, config_value: u8) -> Result<hub_mod::HubDesc, Error> {
        hub.control_out(self, desc::set_configuration(config_value))?;
        let mut hd = [0u8; 9];
        hub.control_in(self, hub_mod::get_hub_descriptor(false, 9), &mut hd)?;
        let h = hub_mod::parse_hub_desc(&hd, false).ok_or(Error::Unsupported("bad hub descriptor"))?;
        // 슬롯 문맥: 지금 출력 문맥을 복사해 허브 표시·포트 수를 넣고 Configure Endpoint(슬롯만)
        let c64 = self.ctx64;
        hub.in_ctx.zero();
        put_ctx(&hub.in_ctx, 0, ctx::input_control(1, 0), c64);
        let mut sc = [0u32; 8];
        for (i, v) in sc.iter_mut().enumerate() {
            *v = hub.out_ctx.read32(ctx::output_offset(0, c64) + i * 4);
        }
        sc[0] |= 1 << 26;
        sc[1] = (sc[1] & 0x00ff_ffff) | (u32::from(h.ports) << 24);
        if hub.speed == Speed::High {
            // 고속 허브는 번역기 생각 시간(TTT)을 슬롯 문맥에 넣는다(첫 Configure Endpoint 에서만 반영됨 — 사양 §4.5.2)
            sc[2] = (sc[2] & !(3 << 16)) | (u32::from(h.think_time) << 16);
        }
        put_ctx(&hub.in_ctx, 1, sc, c64);
        self.command(Trb::configure_endpoint(hub.in_ctx.dev, hub.slot))?;
        hub.hub_ports = h.ports;
        Ok(h)
    }

    /// USB2 허브의 포트마다 전원 켜기
    fn hub_power(&mut self, hub: &mut Dev) {
        for port in 1..=hub.hub_ports {
            let _ = hub.control_out(self, hub_mod::set_port_feature(port, hub_mod::feature::PORT_POWER));
        }
    }

    /// 허브: 설정 → 서술자 → 슬롯 문맥에 허브 표시 → 포트마다 전원·리셋 → 뒤 장치 붙이기. USB2 허브만(USB3 허브는 [`Xhci::probe`] 가 쓰지 않고 둠).
    fn setup_hub(&mut self, t: &BspToken, f: &mut Found, hub: &mut Dev, config_value: u8) -> Result<(), Error> {
        let h = self.hub_configure(hub, config_value)?;
        f.hub_ports += h.ports;
        if hub.tier >= 4 {
            return Err(Error::Unsupported("hub nesting too deep"));
        }
        self.hub_power(hub);
        let powered_us = u64::from(h.power_good_ms.max(100)) * 1000;
        self.clk.wait(powered_us, || false);
        self.hub_settle(hub, h.ports, powered_us);
        for port in 1..=h.ports {
            let mut st = [0u8; 4];
            // 포트 하나가 답하지 않아도 나머지 포트는 본다
            if hub.control_in(self, hub_mod::get_port_status(port), &mut st).is_err() {
                f.unsupported += 1;
                continue;
            }
            dnote!("hub p{} r{:X} port {}: status {:02X?}", hub.port, hub.route, port, st);
            if !hub_mod::parse_port_status(&st).connected {
                continue;
            }
            let mut tries = 0u8;
            'again: loop {
            if hub.control_out(self, hub_mod::set_port_feature(port, hub_mod::feature::PORT_RESET)).is_err() {
                f.unsupported += 1;
                break 'again;
            }
            let mut ps = hub_mod::parse_port_status(&st);
            for _ in 0..50 {
                self.clk.wait(10_000, || false);
                if hub.control_in(self, hub_mod::get_port_status(port), &mut st).is_err() {
                    break;
                }
                ps = hub_mod::parse_port_status(&st);
                if ps.c_reset || !ps.reset {
                    break;
                }
            }
            let _ = hub.control_out(self, hub_mod::clear_port_feature(port, hub_mod::feature::C_PORT_RESET));
            let _ = hub.control_out(self, hub_mod::clear_port_feature(port, hub_mod::feature::C_PORT_CONNECTION));
            if !ps.enabled {
                f.unsupported += 1;
                break 'again;
            }
            self.clk.wait(logic::PORT_RESET_RECOVERY_US, || false);
            let child_speed = match ps.speed2() {
                2 => Speed::Low,
                3 => Speed::High,
                _ => Speed::Full,
            };
            // 저속·전속 장치는 고속 허브(또는 그 밑 전속 허브가 물려받은 번역기)를 거친다
            let parent = if child_speed == Speed::High {
                None
            } else if hub.speed == Speed::High {
                Some((hub.slot, port))
            } else {
                hub.tt
            };
            let route = hub_mod::route_string(hub.route, hub.tier, port);
            match self.address_device(t, hub.port, child_speed, route, parent, hub.tier + 1) {
                Ok(d) => {
                    // 전속으로 올라온 고속 동글(서술자는 512): 허브 포트를 다시 리셋해 고속 협상을 다시 해 본다. 두 번 해도 전속이면 아래 길(건너뜀)
                    if usbwifi::full_speed_retry(d.speed, d.device.usb_version, d.device.vendor, d.device.product, &d.cfg[..d.cfg_len], tries) {
                        tries += 1;
                        dnote!("usbwifi p{} speed retry {}/{} spd={:?} hubport={}", d.port, tries, usbwifi::SPEED_RETRIES, d.speed, port);
                        self.discard_dev(t, d);
                        continue 'again;
                    }
                    if tries > 0 {
                        dnote!("usbwifi p{} speed after {} retries = {:?}", d.port, tries, d.speed);
                    }
                    self.probe(t, f, d);
                }
                Err(e) => {
                    f.unsupported += 1;
                    f.last_error = Some(e);
                }
            }
            break 'again;
            }
        }
        Ok(())
    }

    /// USB3 허브: 설정 → 서술자 → 슬롯 문맥에 허브 표시. (포트 수, 전원 안정 ms)
    fn hub3_configure(&mut self, hub: &mut Dev, config_value: u8) -> Result<(u8, u16), Error> {
        if hub.tier >= 4 {
            return Err(Error::Unsupported("hub nesting too deep"));
        }
        hub.control_out(self, desc::set_configuration(config_value))?;
        let mut hd = [0u8; crate::hub3::SS_HUB_DESC_LEN as usize];
        hub.control_in(self, crate::hub3::get_ss_hub_descriptor(), &mut hd)?;
        let h = hub_mod::parse_hub_desc(&hd, false).ok_or(Error::Unsupported("bad SS hub descriptor"))?;
        if hd[1] != crate::hub3::DT_SS_HUB || h.ports == 0 {
            return Err(Error::Unsupported("bad SS hub descriptor"));
        }
        let ports = h.ports.min(15);
        // 슬롯 문맥: 지금 출력 문맥을 복사해 허브 표시·포트 수를 넣고 Configure Endpoint(슬롯만). SS 는 TT 칸 없음
        let c64 = self.ctx64;
        hub.in_ctx.zero();
        put_ctx(&hub.in_ctx, 0, ctx::input_control(1, 0), c64);
        let mut sc = [0u32; 8];
        for (i, v) in sc.iter_mut().enumerate() {
            *v = hub.out_ctx.read32(ctx::output_offset(0, c64) + i * 4);
        }
        put_ctx(&hub.in_ctx, 1, crate::hub3::hub_slot_ctx(sc, ports), c64);
        self.command(Trb::configure_endpoint(hub.in_ctx.dev, hub.slot))?;
        hub.hub_ports = ports;
        Ok((ports, h.power_good_ms))
    }

    /// USB3(SuperSpeed) 허브: 설정 → SS 허브 서술자(0x2A) → 슬롯 문맥에 허브 표시 → SET_HUB_DEPTH → 포트 전원·안정 →
    /// 연결된 포트 리셋(갇혔으면 따뜻한 리셋) → 뒤 장치를 SuperSpeed 로 붙이기. 순서는 [`crate::hub3`] (USB 3.x 10장, Linux hub.c).
    /// 기다림은 모두 끝이 있다: 전원·안정 ≤ 약 1 s, 포트 리셋 ≤ 0.8 s × 2.
    fn setup_hub3(&mut self, t: &BspToken, f: &mut Found, hub: &mut Dev, config_value: u8) -> Result<(), Error> {
        let t0 = self.now_us();
        let (ports, power_good_ms) = self.hub3_configure(hub, config_value)?;
        f.hub_ports += ports;
        dnote!("hub3 p{} r{:X} ports={} depth={} pwr={}ms", hub.port, hub.route, ports, hub.tier, power_good_ms);
        // 허브 깊이: 루트 포트 바로 밑 허브 = 0 (Linux `hdev->level - 1`)
        let depth = hub.tier;
        let (mask, settle_us) = crate::hub3::power_and_settle(&mut Hub3Io { x: self, d: hub }, depth, ports, power_good_ms)?;
        dnote!("hub3 p{} r{:X} settled +{}ms mask={:X}", hub.port, hub.route, settle_us / 1000, mask);
        for port in 1..=ports {
            if let Ok(ps) = crate::hub3::port_status(&mut Hub3Io { x: self, d: hub }, port) {
                dnote!("hub3 p{} r{:X} port {}: st={:04X} ch={:04X} link={} conn={} en={}", hub.port, hub.route, port, ps.raw_status, ps.raw_change, ps.link, ps.connected as u8, ps.enabled as u8);
            }
            if mask & (1 << port) == 0 {
                continue;
            }
            let r = crate::hub3::reset_port(&mut Hub3Io { x: self, d: hub }, port);
            let r = match r {
                Ok(r) => r,
                Err(e) => {
                    f.unsupported += 1;
                    f.last_error = Some(e);
                    continue;
                }
            };
            dnote!(
                "hub3 p{} r{:X} port {}: reset warm={} ok={} st={:04X} ch={:04X} link={} speed={}",
                hub.port,
                hub.route,
                port,
                r.warm as u8,
                r.ok as u8,
                r.after.raw_status,
                r.after.raw_change,
                r.after.link,
                r.after.speed
            );
            if !r.ok {
                if r.after.connected {
                    f.unsupported += 1;
                }
                continue;
            }
            self.clk.wait(logic::PORT_RESET_RECOVERY_US, || false);
            // SuperSpeed 허브 뒤는 SuperSpeed 장치뿐(USB2 장치는 같은 허브의 USB2 쪽에 보인다), 번역기 없음, 루트 포트는 허브의 루트 포트
            let route = hub_mod::route_string(hub.route, hub.tier, port);
            match self.address_device(t, hub.port, Speed::Super, route, None, hub.tier + 1) {
                Ok(d) => self.probe(t, f, d),
                Err(e) => {
                    f.unsupported += 1;
                    f.last_error = Some(e);
                }
            }
        }
        dnote!("hub3 p{} r{:X} done +{}ms", hub.port, hub.route, (self.now_us() - t0) / 1000);
        Ok(())
    }

    /// 늦게 붙는 장치(무선 수신기 등)를 놓치지 않게: 허브 포트의 연결 모양이 100 ms 동안 그대로일 때까지 기다린다.
    /// 전원을 켠 뒤(`us` = 이미 지난 시간) 적어도 0.5 s, 길어야 1 s.
    fn hub_settle(&mut self, hub: &mut Dev, ports: u8, mut us: u64) {
        let (mut seen, mut quiet) = (0u32, 0u64);
        while us < 1_000_000 && (us < 500_000 || quiet < 100_000) {
            let mut mask = 0u32;
            for port in 1..=ports.min(31) {
                let mut st = [0u8; 4];
                if hub.control_in(self, hub_mod::get_port_status(port), &mut st).is_ok() && hub_mod::parse_port_status(&st).connected {
                    mask |= 1 << port;
                }
            }
            quiet = if mask == seen { quiet + 50_000 } else { 0 };
            seen = mask;
            self.clk.wait(50_000, || false);
            us += 50_000;
        }
    }

    /// 긴 설정 서술자(카메라)를 통째로 읽는다. 제어용 버퍼를 잠깐 큰 것으로 바꾼다. 읽은 바이트 수(실패 0).
    fn read_big_config(&mut self, t: &BspToken, d: &mut Dev, cfg: &mut [u8]) -> usize {
        let Some(big) = self.pci.dma_alloc(t, 3) else { return 0 };
        let small = core::mem::replace(&mut d.io, big);
        let mut head = [0u8; 9];
        let mut n = 0;
        if d.control_in(self, desc::get_descriptor(2, 0, 9), &mut head).is_ok() {
            let total = usize::from(u16::from_le_bytes([head[2], head[3]])).min(cfg.len());
            if d.control_in(self, desc::get_descriptor(2, 0, total as u16), &mut cfg[..total]).is_ok() {
                n = total;
            }
        }
        core::mem::replace(&mut d.io, small).free(t);
        n
    }

    /// 장치가 아직 없는 빈 저장장치 손잡이: 버퍼·링만 미리 잡아 둔다. 넘겨받은 뒤(펌웨어를 못 부를 때) 둘째 USB 메모리를 [`Xhci::watch_stick`] 으로 잡는 데 쓴다.
    pub fn spare_msc(&mut self, t: &BspToken) -> Option<Msc> {
        let d = self.spare_dev(t)?;
        let pci = self.pci;
        let alloc = |pages| pci.dma_alloc(t, pages);
        let (data, bin_buf, bout_buf) = (alloc(DATA_PAGES)?, alloc(RING_PAGES)?, alloc(RING_PAGES)?);
        let (bin_dev, bout_dev) = (bin_buf.dev, bout_buf.dev);
        Some(Msc {
            d,
            data,
            bin: Some(ProducerRing::new(DmaTrbs(bin_buf), bin_dev).ok()?),
            bout: Some(ProducerRing::new(DmaTrbs(bout_buf), bout_dev).ok()?),
            dci_in: 0,
            dci_out: 0,
            tags: Tags::default(),
            info: None,
            blocks: 0,
            block_size: 0,
            writes_enabled: false,
            dead: true,
            revived: 0,
            resets: 0,
            lost_at: None,
        })
    }

    /// 슬롯이 아직 없는 장치 버퍼 한 벌.
    fn spare_dev(&mut self, t: &BspToken) -> Option<Dev> {
        let pci = self.pci;
        let alloc = |pages| pci.dma_alloc(t, pages);
        let (out_ctx, in_ctx, io, ep0_buf) = (alloc(1)?, alloc(1)?, alloc(1)?, alloc(RING_PAGES)?);
        let ep0_dev = ep0_buf.dev;
        Some(Dev {
            slot: 0,
            port: 0,
            speed: Speed::High,
            route: 0,
            tier: 0,
            tt: None,
            out_ctx,
            in_ctx,
            io,
            ep0: ProducerRing::new(DmaTrbs(ep0_buf), ep0_dev).ok()?,
            device: DeviceDesc { usb_version: 0, max_packet0: 0, vendor: 0, product: 0, i_product: 0, configs: 0 },
            cfg: [0; 512],
            cfg_len: 0,
            hub_ports: 0,
        })
    }

    /// 저장장치(BOT): 설정 → bulk 끝점 → INQUIRY·준비 확인·용량.
    fn setup_msc(&mut self, t: &BspToken, d: Dev) -> Result<Msc, Error> {
        let cfg = d.cfg;
        let info = desc::find_msc_bot(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no BOT mass storage interface"))?;
        let pci = self.pci;
        let alloc = |pages| pci.dma_alloc(t, pages).ok_or(Error::Alloc);
        let data = alloc(DATA_PAGES)?;
        let (bin_buf, bout_buf) = (alloc(RING_PAGES)?, alloc(RING_PAGES)?);
        let (bin_dev, bout_dev) = (bin_buf.dev, bout_buf.dev);
        let mut m = Msc {
            d,
            data,
            bin: Some(ProducerRing::new(DmaTrbs(bin_buf), bin_dev).map_err(|_| Error::Ring)?),
            bout: Some(ProducerRing::new(DmaTrbs(bout_buf), bout_dev).map_err(|_| Error::Ring)?),
            dci_in: ctx::dci(info.bulk_in.addr),
            dci_out: ctx::dci(info.bulk_out.addr),
            tags: Tags::default(),
            info: Some(info),
            blocks: 0,
            block_size: 0,
            writes_enabled: false,
            dead: false,
            revived: 0,
            resets: 0,
            lost_at: None,
        };
        self.msc_bring_up(&mut m)?;
        Ok(m)
    }

    /// 주소를 받은 저장장치를 깨운다: 설정 → bulk 끝점 → INQUIRY·준비 확인·용량. 링은 비운 상태로 들어온다.
    /// 메모리를 새로 잡지 않으므로 IO 코어에서도 부를 수 있다(처음 열거와 다시 꽂기 공용).
    fn msc_bring_up(&mut self, m: &mut Msc) -> Result<(), Error> {
        let info = m.info.ok_or(Error::NoDevice)?;
        m.d.control_out(self, desc::set_configuration(info.config_value))?;
        if info.alt != 0 {
            m.d.control_out(self, desc::set_interface(info.iface, info.alt))?;
        }
        let (dci_in, dci_out) = (m.dci_in, m.dci_out);
        let bin_dev = m.bin.as_ref().ok_or(Error::Ring)?.start().0;
        let bout_dev = m.bout.as_ref().ok_or(Error::Ring)?.start().0;
        let c64 = self.ctx64;
        let d = &mut m.d;
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(1 | (1 << dci_in) | (1 << dci_out), 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, dci_in.max(dci_out) as u8, d.route, d.tt, None), c64);
        put_ctx(&d.in_ctx, 1 + dci_in, ctx::endpoint(EpType::BulkIn, info.bulk_in.max_packet, info.bulk_in.max_burst, 0, bin_dev, 3072), c64);
        put_ctx(&d.in_ctx, 1 + dci_out, ctx::endpoint(EpType::BulkOut, info.bulk_out.max_packet, info.bulk_out.max_burst, 0, bout_dev, 3072), c64);
        self.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot))?;
        let mut inq = [0u8; 36];
        m.bot_in(self, &scsi::inquiry(36), &mut inq)?;
        for _ in 0..10 {
            if m.bot_none(self, &scsi::test_unit_ready()).is_ok() {
                break;
            }
            let mut s = [0u8; 18];
            let _ = m.bot_in(self, &scsi::request_sense(18), &mut s);
            self.clk.wait(100_000, || false);
        }
        let mut cap = [0u8; 8];
        m.bot_in(self, &scsi::read_capacity10(), &mut cap)?;
        let (blocks, bs) = scsi::parse_capacity10(&cap).ok_or(Error::Unsupported("capacity > 2 TiB"))?;
        m.blocks = blocks;
        m.block_size = bs;
        Ok(())
    }

    fn setup_kbd(&mut self, t: &BspToken, mut d: Dev) -> Result<Kbd, Error> {
        let cfg = d.cfg;
        let info = desc::find_hid_keyboard(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no HID keyboard"))?;
        self.hid_prelude(&mut d, &info, true)?;
        Ok(Kbd { pipe: self.hid_pipe(t, d, info, 8)?, state: hid::Keyboard::new() })
    }

    fn setup_mouse(&mut self, t: &BspToken, mut d: Dev) -> Result<Mouse, Error> {
        let cfg = d.cfg;
        let info = desc::find_hid_mouse(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no HID mouse"))?;
        d.control_out(self, desc::set_configuration(info.config_value))?;
        let (b, i) = self.hid_iface_setup(&mut d, &info, true);
        self.mouse_diag(&mut d, &info, b, i);
        Ok(Mouse { pipe: self.hid_pipe(t, d, info, mouse_len(&info))?, state: hid::Mouse::new() })
    }

    /// 게임패드·조이스틱: Xbox 360 유선(FF/5D/01) 또는 일반 HID(보고 서술자를 받아 해석). 쓸 수 없는 HID(키보드류·모르는 용도)는 지원 안 함.
    fn setup_pad(&mut self, t: &BspToken, mut d: Dev) -> Result<Pad, Error> {
        let cfg = d.cfg;
        let c = &cfg[..d.cfg_len];
        if let Some(x) = desc::find_xbox360(c) {
            let info = desc::HidKbd { config_value: x.config_value, iface: x.iface, ep_addr: x.in_ep, max_packet: x.in_max_packet, interval: x.interval };
            d.control_out(self, desc::set_configuration(info.config_value))?;
            return Ok(Pad { pipe: self.hid_pipe(t, d, info, 32)?, kind: PadKind::Xbox360, map: padmap::ReportMap::default(), hp: hidpad::HidPad::xinput(), last: [0; 16] });
        }
        let (info, len, map, hp) = self.hid_pad_probe(&mut d)?;
        Ok(Pad { pipe: self.hid_pipe(t, d, info, len)?, kind: PadKind::Hid, map, hp, last: [0; 16] })
    }

    /// 일반 HID 패드: 설정 선택 → 보고 서술자를 받아 해석. 메모리를 잡지 않아 켠 뒤 새로 꽂은 패드에도 쓴다.
    fn hid_pad_probe(&mut self, d: &mut Dev) -> Result<(desc::HidKbd, usize, padmap::ReportMap, hidpad::HidPad), Error> {
        let cfg = d.cfg;
        let g = desc::find_hid_generic(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no pad interface"))?;
        let info = desc::HidKbd { config_value: g.config_value, iface: g.iface, ep_addr: g.ep_addr, max_packet: g.max_packet, interval: g.interval };
        d.control_out(self, desc::set_configuration(info.config_value))?;
        let mut rd = [0u8; 1024];
        let n = usize::from(g.report_desc_len).min(rd.len());
        d.control_in(self, hid::get_report_descriptor(info.iface, n as u16), &mut rd[..n])?;
        let map = padmap::ReportMap::parse(&rd[..n]).ok_or(Error::Unsupported("HID report descriptor"))?;
        let hp = hidpad::HidPad::parse(&rd[..n]).unwrap_or_default();
        let mut map = map;
        if hp.kind != hidpad::PadType::None && matches!(map.kind, padmap::Kind::Other | padmap::Kind::Keyboard) {
            map.kind = padmap::Kind::Gamepad; // 첫 모음은 다른 것(소비자 키·제조사용)이고 뒤 모음이 패드 (9.0.23 은 패드 해석이 되면 받았음)
        }
        if !matches!(map.kind, padmap::Kind::Joystick | padmap::Kind::Gamepad | padmap::Kind::Mouse | padmap::Kind::Pointer) {
            return Err(Error::Unsupported("HID device kind"));
        }
        let len = map.max_report_bytes.clamp(1, 64);
        dnote!("pad if{} ep {:02X} mps {} int {} report {} bytes, usage {:?}, gamepad {}", info.iface, info.ep_addr, info.max_packet, info.interval, len, map.kind, hp.kind != hidpad::PadType::None);
        for (i, line) in rd[..n].chunks(32).enumerate() {
            dnote!("pad desc {:03X}: {:02X?}", i * 32, line);
        }
        Ok((info, len, map, hp))
    }

    /// 장치가 아직 없는 빈 패드 손잡이: 버퍼·링만 미리 잡아 둔다. 켠 뒤에 꽂은 패드를 [`Xhci::watch_stick`] 이 여기에 잡는다.
    pub fn spare_pad(&mut self, t: &BspToken) -> Option<Pad> {
        let pipe = self.spare_pipe(t)?;
        Some(Pad { pipe, kind: PadKind::Hid, map: padmap::ReportMap::default(), hp: hidpad::HidPad::default(), last: [0; 16] })
    }

    /// 장치가 아직 없는 빈 키보드 손잡이 (버퍼·링만). 켠 뒤에 꽂은 키보드·무선 수신기를 [`Xhci::watch_stick`]·[`Xhci::watch_new`] 가 여기에 잡는다.
    pub fn spare_kbd(&mut self, t: &BspToken) -> Option<Kbd> {
        Some(Kbd { pipe: self.spare_pipe(t)?, state: hid::Keyboard::new() })
    }

    /// 장치가 아직 없는 빈 마우스 손잡이 (버퍼·링만). [`Xhci::spare_kbd`] 와 같은 쓰임.
    pub fn spare_mouse(&mut self, t: &BspToken) -> Option<Mouse> {
        Some(Mouse { pipe: self.spare_pipe(t)?, state: hid::Mouse::new() })
    }

    /// 빈 HID 파이프: 장치 버퍼 한 벌 + 인터럽트 IN 링·받는 버퍼. 펌웨어로 메모리를 잡으므로 메인 코어(넘겨받기 전)에서만 부른다.
    fn spare_pipe(&mut self, t: &BspToken) -> Option<HidPipe> {
        let d = self.spare_dev(t)?;
        let pci = self.pci;
        let (ring_buf, rep) = (pci.dma_alloc(t, RING_PAGES)?, pci.dma_alloc(t, 1)?);
        let ring_dev = ring_buf.dev;
        let inr = InRing::new(ProducerRing::new(DmaTrbs(ring_buf), ring_dev).ok()?, rep, 3, 0x81, 8, false);
        let info = desc::HidKbd { config_value: 0, iface: 0, ep_addr: 0x81, max_packet: 8, interval: 10 };
        Some(HidPipe { d: Some(d), shared: false, slot: 0, ids: (0, 0), inr, info })
    }

    /// 주소까지 준 장치 `from` 이 키보드·마우스(·둘 다인 무선 수신기)면 빈 손잡이에 붙인다 — 처음 열거와 같은 설정
    /// (설정 선택 → 부트 프로토콜 → SET_IDLE → 시험판 마우스 진단 → 인터럽트 IN 끝점). 붙이면 `from` 에는 손잡이가 갖고 있던 빈 장치 버퍼가 남는다.
    /// 펌웨어를 부르지 않고 메모리를 새로 잡지 않는다(IO 코어). `Ok(None)` = 맞는 빈 손잡이가 없다.
    fn adopt_input(&mut self, from: &mut Dev, kind: &hotplug::NewDev, kbds: &mut [Option<Kbd>], mice: &mut [Option<Mouse>]) -> Result<Option<replug::Attach>, Error> {
        let look = |p: &HidPipe| hotplug::Spare { free: p.slot == 0, own_dev: p.d.is_some() };
        let mut ks = [hotplug::Spare::default(); 4];
        let mut ms = [hotplug::Spare::default(); 4];
        for (s, k) in ks.iter_mut().zip(kbds.iter()) {
            *s = k.as_ref().map_or_else(hotplug::Spare::default, |k| look(&k.pipe));
        }
        for (s, m) in ms.iter_mut().zip(mice.iter()) {
            *s = m.as_ref().map_or_else(hotplug::Spare::default, |m| look(&m.pipe));
        }
        let (ki, mi) = hotplug::pick(kind, &ks[..kbds.len().min(4)], &ms[..mice.len().min(4)]);
        let (kinfo, minfo) = match *kind {
            hotplug::NewDev::KbdMouse { kbd, mouse } => (ki.map(|_| kbd), mi.map(|_| mouse)),
            hotplug::NewDev::Kbd(k) => (ki.map(|_| k), None),
            hotplug::NewDev::Mouse(m) => (None, mi.map(|_| m)),
            _ => (None, None),
        };
        // 고른 칸 (pick 이 준 번호는 Some 이 든 칸)
        let mut kh = ki.and_then(|i| kbds[i].as_mut()).filter(|_| kinfo.is_some());
        let mut mh = mi.and_then(|i| mice[i].as_mut()).filter(|_| minfo.is_some());
        let (kinfo, minfo) = (kinfo.filter(|_| kh.is_some()), minfo.filter(|_| mh.is_some()));
        // 장치 버퍼는 키보드 칸 것(있으면), 아니면 마우스 칸 것. 실패하면 다시 바꿔 놓아 부른 쪽이 슬롯을 돌려주게 한다
        let (slot, ids) = match (kh.as_deref_mut(), mh.as_deref_mut()) {
            (Some(k), m) => {
                let d = k.pipe.d.as_mut().ok_or(Error::NoDevice)?;
                core::mem::swap(d, from);
                if let Err(e) = self.input_bring_up(d, kinfo.zip(Some(&mut k.pipe.inr)), minfo.zip(m.map(|m| &mut m.pipe.inr))) {
                    core::mem::swap(d, from);
                    return Err(e);
                }
                (d.slot, (d.device.vendor, d.device.product))
            }
            (None, Some(m)) => {
                let d = m.pipe.d.as_mut().ok_or(Error::NoDevice)?;
                core::mem::swap(d, from);
                if let Err(e) = self.input_bring_up(d, None, minfo.zip(Some(&mut m.pipe.inr))) {
                    core::mem::swap(d, from);
                    return Err(e);
                }
                (d.slot, (d.device.vendor, d.device.product))
            }
            (None, None) => return Ok(None),
        };
        if let (Some(k), Some(info)) = (kh, kinfo) {
            (k.pipe.slot, k.pipe.ids, k.pipe.info, k.pipe.shared) = (slot, ids, info, false);
            k.state = hid::Keyboard::new();
        }
        if let (Some(m), Some(info)) = (mh, minfo) {
            // 무선 수신기의 마우스 쪽은 키보드 칸의 장치를 같이 쓴다
            (m.pipe.slot, m.pipe.ids, m.pipe.info, m.pipe.shared) = (slot, ids, info, kinfo.is_some());
            m.state = hid::Mouse::new();
        }
        Ok(Some(match (kinfo.is_some(), minfo.is_some()) {
            (true, true) => replug::Attach::KbdMouse,
            (true, false) => replug::Attach::Kbd,
            _ => replug::Attach::Mouse,
        }))
    }

    /// 키보드·마우스 인터페이스(둘 중 있는 것)를 켠다. 링은 손잡이가 갖고 있던 것을 다시 쓴다.
    fn input_bring_up(&mut self, d: &mut Dev, k: Option<(desc::HidKbd, &mut InRing)>, m: Option<(desc::HidKbd, &mut InRing)>) -> Result<(), Error> {
        let cv = k.as_ref().map(|k| k.0.config_value).or(m.as_ref().map(|m| m.0.config_value)).ok_or(Error::NoDevice)?;
        d.control_out(self, desc::set_configuration(cv))?;
        let mut entries = 0usize;
        if let Some((ki, inr)) = k {
            let _ = self.hid_iface_setup(d, &ki, true);
            let ring = inr.reuse(ctx::dci(ki.ep_addr), ki.ep_addr, 8, d.tt.is_none());
            entries = ctx::dci(ki.ep_addr);
            self.config_in_ep(d, &ki, ring, entries)?;
        }
        if let Some((mi, inr)) = m {
            let (b, i) = self.hid_iface_setup(d, &mi, true);
            self.mouse_diag(d, &mi, b, i);
            let ring = inr.reuse(ctx::dci(mi.ep_addr), mi.ep_addr, mouse_len(&mi), d.tt.is_none());
            entries = entries.max(ctx::dci(mi.ep_addr));
            self.config_in_ep(d, &mi, ring, entries)?;
        }
        Ok(())
    }

    /// 주소까지 준 장치 `from` 이 게임패드·조이스틱이면 빈 손잡이 `pad` 에 붙인다. 붙이면 `from` 에는 `pad` 가 갖고 있던 빈 버퍼가 남는다.
    /// 펌웨어를 부르지 않는다(IO 코어). `Unsupported` = 패드가 아님.
    fn adopt_pad(&mut self, from: &mut Dev, pad: &mut Pad) -> Result<(), Error> {
        let cfg = from.cfg;
        let (info, len, kind, map, hp) = if let Some(x) = desc::find_xbox360(&cfg[..from.cfg_len]) {
            let info = desc::HidKbd { config_value: x.config_value, iface: x.iface, ep_addr: x.in_ep, max_packet: x.in_max_packet, interval: x.interval };
            from.control_out(self, desc::set_configuration(info.config_value))?;
            (info, 32, PadKind::Xbox360, padmap::ReportMap::default(), hidpad::HidPad::xinput())
        } else {
            let (info, len, map, hp) = self.hid_pad_probe(from)?;
            if !matches!(map.kind, padmap::Kind::Joystick | padmap::Kind::Gamepad) {
                return Err(Error::Unsupported("not a gamepad"));
            }
            (info, len, PadKind::Hid, map, hp)
        };
        let d = pad.pipe.d.as_mut().ok_or(Error::NoDevice)?;
        core::mem::swap(d, from);
        let ring_dev = pad.pipe.inr.reuse(ctx::dci(info.ep_addr), info.ep_addr, len, d.tt.is_none());
        let r = self.config_in_ep(d, &info, ring_dev, ctx::dci(info.ep_addr));
        if r.is_err() {
            // 다시 바꿔 놓아 부른 쪽이 슬롯을 돌려주게
            core::mem::swap(d, from);
            return r;
        }
        (pad.pipe.slot, pad.pipe.ids, pad.pipe.info) = (d.slot, (d.device.vendor, d.device.product), info);
        (pad.kind, pad.map, pad.hp, pad.last) = (kind, map, hp, [0; 16]);
        Ok(())
    }

    /// USB MIDI: 설정(+대체 설정) → 벌크 IN/OUT 끝점.
    fn setup_midi(&mut self, t: &BspToken, mut d: Dev) -> Result<Midi, Error> {
        let cfg = d.cfg;
        let info = desc::find_midi(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no MIDI interface"))?;
        d.control_out(self, desc::set_configuration(info.config_value))?;
        if info.alt != 0 {
            d.control_out(self, desc::set_interface(info.iface, info.alt))?;
        }
        let pci = self.pci;
        let c64 = self.ctx64;
        let mut flags = 1u32;
        let mut max_dci = 1usize;
        let mut inr = None;
        let mut out = None;
        d.in_ctx.zero();
        if info.in_ep != 0 {
            let ring_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
            let rep = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
            let (dci, ring_dev) = (ctx::dci(info.in_ep), ring_buf.dev);
            flags |= 1 << dci;
            max_dci = max_dci.max(dci);
            put_ctx(&d.in_ctx, 1 + dci, ctx::endpoint(EpType::BulkIn, info.in_max_packet, 0, 0, ring_dev, 512), c64);
            inr = Some(InRing::new(ProducerRing::new(DmaTrbs(ring_buf), ring_dev).map_err(|_| Error::Ring)?, rep, dci, info.in_ep, usize::from(info.in_max_packet).clamp(64, MIDI_IN_MAX), d.tt.is_none()));
        }
        if info.out_ep != 0 {
            let ring_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
            let buf = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
            let (dci, ring_dev) = (ctx::dci(info.out_ep), ring_buf.dev);
            flags |= 1 << dci;
            max_dci = max_dci.max(dci);
            put_ctx(&d.in_ctx, 1 + dci, ctx::endpoint(EpType::BulkOut, info.out_max_packet, 0, 0, ring_dev, 512), c64);
            out = Some(OutRing { ring: ProducerRing::new(DmaTrbs(ring_buf), ring_dev).map_err(|_| Error::Ring)?, buf, dci });
        }
        put_ctx(&d.in_ctx, 0, ctx::input_control(flags, 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, max_dci as u8, d.route, d.tt, None), c64);
        self.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot))?;
        Ok(Midi { d, inr, out, enc: midi::Encoder::new(0), info })
    }

    /// 벌크 IN/OUT 끝점 한 쌍을 켜고 링을 만든다 (USB 랜 공통). `rx_len` = 벌크 IN 요청 길이.
    fn nic_rings(&mut self, t: &BspToken, d: &mut Dev, info: &desc::VendorBulk, rx_len: usize) -> Result<(InRing, OutRing), Error> {
        let pci = self.pci;
        let c64 = self.ctx64;
        // 받기 버퍼: 한 쪽보다 크면(ASIX 24 KiB) 두 배를 잡고 64 KiB 경계를 넘지 않는 자리를 쓴다(TRB 하나의 버퍼는 64 KiB 경계를 넘으면 안 됨)
        let rx_pages = rx_len.div_ceil(4096).max(1);
        let in_ring = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        let in_rep = pci.dma_alloc(t, if rx_pages > 1 { rx_pages * 2 } else { 1 }).ok_or(Error::Alloc)?;
        let in_off = if rx_pages > 1 && (in_rep.dev & 0xFFFF) as usize + rx_len > 0x1_0000 { 0x1_0000 - (in_rep.dev & 0xFFFF) as usize } else { 0 };
        let (out_ring, out_buf) = (pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?, pci.dma_alloc(t, 1).ok_or(Error::Alloc)?);
        let (dci_in, dci_out) = (ctx::dci(info.in_ep), ctx::dci(info.out_ep));
        let (in_dev, out_dev) = (in_ring.dev, out_ring.dev);
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(1 | (1 << dci_in) | (1 << dci_out), 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, dci_in.max(dci_out) as u8, d.route, d.tt, None), c64);
        put_ctx(&d.in_ctx, 1 + dci_in, ctx::endpoint(EpType::BulkIn, info.in_max_packet, 0, 0, in_dev, 1024), c64);
        put_ctx(&d.in_ctx, 1 + dci_out, ctx::endpoint(EpType::BulkOut, info.out_max_packet, 0, 0, out_dev, 1024), c64);
        self.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot))?;
        let mut inr = InRing::new(ProducerRing::new(DmaTrbs(in_ring), in_dev).map_err(|_| Error::Ring)?, in_rep, dci_in, info.in_ep, rx_len, d.tt.is_none());
        inr.off = in_off;
        Ok((
            inr,
            OutRing { ring: ProducerRing::new(DmaTrbs(out_ring), out_dev).map_err(|_| Error::Ring)?, buf: out_buf, dci: dci_out },
        ))
    }

    /// Realtek RTL8152/8153 USB 랜: 설정 → 벌크 IN/OUT 끝점. (칩 초기화는 [`Nic::start`])
    fn setup_nic(&mut self, t: &BspToken, mut d: Dev) -> Result<Nic, Error> {
        let cfg = d.cfg;
        let info = desc::find_vendor_bulk(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no vendor bulk interface"))?;
        d.control_out(self, desc::set_configuration(info.config_value))?;
        let (inr, out) = self.nic_rings(t, &mut d, &info, r8152::RX_BUF)?;
        let super_speed = d.speed.is_super();
        Ok(Nic { d, inr, out, drv: r8152::R8152::new(), ecm: None, asix: None, info, super_speed })
    }

    /// ASIX AX88772/AX88179 USB 랜: 설정 → 벌크 IN/OUT 끝점(받기 요청 24 KiB). (칩 초기화는 [`Nic::start`])
    fn setup_nic_asix(&mut self, t: &BspToken, mut d: Dev) -> Result<Nic, Error> {
        let cfg = d.cfg;
        let info = desc::find_vendor_bulk(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no vendor bulk interface"))?;
        d.control_out(self, desc::set_configuration(info.config_value))?;
        let (inr, out) = self.nic_rings(t, &mut d, &info, asix::RX_BUF)?;
        let super_speed = d.speed.is_super();
        Ok(Nic { d, inr, out, drv: r8152::R8152::new(), ecm: None, asix: Some(asix::Asix::new()), info, super_speed })
    }

    /// 이 장치에 CDC-ECM 설정이 있나. 첫 설정에 없고 설정이 여럿이면 둘째 이후를 읽어 `d.cfg` 를 그 설정으로 바꾼다.
    fn ecm_config(&mut self, d: &mut Dev) -> bool {
        if cdc_ecm::find_ecm(&d.cfg[..d.cfg_len]).is_some() {
            return true;
        }
        for idx in 1..d.device.configs {
            let mut h = [0u8; 9];
            if d.control_in(self, desc::get_descriptor(2, idx, 9), &mut h).is_err() {
                continue;
            }
            let total = usize::from(u16::from_le_bytes([h[2], h[3]])).min(d.cfg.len());
            let mut cfg = [0u8; 512];
            if d.control_in(self, desc::get_descriptor(2, idx, total as u16), &mut cfg[..total]).is_err() {
                continue;
            }
            if cdc_ecm::find_ecm(&cfg[..total]).is_some() {
                d.cfg = cfg;
                d.cfg_len = total;
                return true;
            }
        }
        false
    }

    /// USB 랜 CDC-ECM: 설정 → MAC 문자열 → 데이터 인터페이스 대체 설정(벌크 켜짐) → 패킷 필터 → 벌크 끝점. 링크는 항상 위로 본다(통지 끝점은 안 읽음).
    fn setup_nic_ecm(&mut self, t: &BspToken, mut d: Dev) -> Result<Nic, Error> {
        let cfg = d.cfg;
        let e = cdc_ecm::find_ecm(&cfg[..d.cfg_len]).ok_or(Error::Unsupported("no CDC-ECM interface"))?;
        d.control_out(self, desc::set_configuration(e.config_value))?;
        let mut mac = [0u8; 6];
        if e.mac_string != 0 {
            let mut b = [0u8; 64];
            if d.control_in(self, cdc_ecm::get_string(e.mac_string, 0x0409, 64), &mut b).is_ok() {
                mac = cdc_ecm::parse_mac_string(&b).unwrap_or(mac);
            }
        }
        if mac == [0; 6] {
            return Err(Error::Unsupported("CDC-ECM without MAC address"));
        }
        d.control_out(self, desc::set_interface(e.data_iface, e.data_alt))?;
        let _ = d.control_out(self, cdc_ecm::set_packet_filter(e.comm_iface, cdc_ecm::FILTER_DEFAULT)); // 일부 장치는 거절(stall) — 그대로 진행
        let info = desc::VendorBulk { config_value: e.config_value, iface: e.data_iface, in_ep: e.in_ep, in_max_packet: e.in_max_packet, out_ep: e.out_ep, out_max_packet: e.out_max_packet };
        let (inr, out) = self.nic_rings(t, &mut d, &info, 2048)?;
        let super_speed = d.speed.is_super();
        Ok(Nic { d, inr, out, drv: r8152::R8152::new(), ecm: Some(EcmState { mac }), asix: None, info, super_speed })
    }

    /// HID 장치 공통 앞 단계: 설정 → (부트 장치면) 부트 프로토콜·유휴 0.
    fn hid_prelude(&mut self, d: &mut Dev, info: &desc::HidKbd, boot: bool) -> Result<(), Error> {
        d.control_out(self, desc::set_configuration(info.config_value))?;
        let _ = self.hid_iface_setup(d, info, boot);
        Ok(())
    }

    /// 인터페이스 하나의 부트 프로토콜·유휴 0 설정(설정 선택은 하지 않음).
    /// 돌려주는 값 = (부트 프로토콜 전환이 받아들여졌나, SET_IDLE 이 받아들여졌나) — 시험판 마우스 진단용
    fn hid_iface_setup(&mut self, d: &mut Dev, info: &desc::HidKbd, boot: bool) -> (bool, bool) {
        let b = !boot || d.control_out(self, hid::set_boot_protocol(info.iface)).is_ok(); // 이미 부트면 거절해도 됨
        let i = d.control_out(self, hid::set_idle(info.iface)).is_ok(); // 일부 장치는 거절(stall)
        (b, i)
    }

    /// 시험판 USB 마우스 진단 (2026-12-18 마스터님 "M590 무선 동글이 안 맞음"): 설정 안 모든 인터페이스, 고른 통로,
    /// 부트 전환·SET_IDLE 결과, 지금 프로토콜(GET_PROTOCOL), 보고 서술자. 제품판은 아무것도 하지 않는다.
    #[allow(unused_variables)]
    fn mouse_diag(&mut self, d: &mut Dev, mi: &desc::HidKbd, boot_ok: bool, idle_ok: bool) {
    }

    /// 인터럽트 IN 끝점 하나를 켜고 보고 `len` 바이트를 받는 파이프를 만든다.
    fn hid_pipe(&mut self, t: &BspToken, d: Dev, info: desc::HidKbd, len: usize) -> Result<HidPipe, Error> {
        let inr = self.hid_in_ring(t, &d, &info, len, ctx::dci(info.ep_addr))?;
        let (slot, ids) = (d.slot, (d.device.vendor, d.device.product));
        Ok(HidPipe { d: Some(d), shared: false, slot, ids, inr, info })
    }

    /// 인터럽트 IN 끝점의 설정 명령 (링은 부른 쪽이 마련한 것).
    fn config_in_ep(&mut self, d: &Dev, info: &desc::HidKbd, ring_dev: u64, entries: usize) -> Result<(), Error> {
        let dci = ctx::dci(info.ep_addr);
        let c64 = self.ctx64;
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(1 | (1 << dci), 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, entries.max(dci) as u8, d.route, d.tt, None), c64);
        let iv = ctx::xhci_interval(d.speed, info.interval);
        put_ctx(&d.in_ctx, 1 + dci, ctx::endpoint(EpType::InterruptIn, info.max_packet, 0, iv, ring_dev, 8), c64);
        self.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot))?;
        Ok(())
    }

    /// 인터럽트 IN 끝점 하나를 켠다. `entries` = 이 장치에서 지금까지 켠 끝점 중 가장 큰 번호(슬롯 문맥에 필요).
    fn hid_in_ring(&mut self, t: &BspToken, d: &Dev, info: &desc::HidKbd, len: usize, entries: usize) -> Result<InRing, Error> {
        let pci = self.pci;
        let ring_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        let rep = pci.dma_alloc(t, 1).ok_or(Error::Alloc)?;
        let ring_dev = ring_buf.dev;
        let dci = ctx::dci(info.ep_addr);
        self.config_in_ep(d, info, ring_dev, entries)?;
        Ok(InRing::new(ProducerRing::new(DmaTrbs(ring_buf), ring_dev).map_err(|_| Error::Ring)?, rep, dci, info.ep_addr, len, d.tt.is_none()))
    }

    /// 키보드와 마우스가 한 장치의 서로 다른 인터페이스에 있는 경우(무선 수신기 등): 한 슬롯에 두 끝점을 켠다.
    fn setup_kbd_mouse(&mut self, t: &BspToken, mut d: Dev, ki: desc::HidKbd, mi: desc::HidKbd) -> Result<(Kbd, Mouse), Error> {
        self.hid_prelude(&mut d, &ki, true)?;
        let (b, i) = self.hid_iface_setup(&mut d, &mi, true);
        self.mouse_diag(&mut d, &mi, b, i);
        let kin = self.hid_in_ring(t, &d, &ki, 8, ctx::dci(ki.ep_addr))?;
        let min = self.hid_in_ring(t, &d, &mi, 8, ctx::dci(ki.ep_addr).max(ctx::dci(mi.ep_addr)))?;
        let (slot, ids) = (d.slot, (d.device.vendor, d.device.product));
        let kbd = Kbd { pipe: HidPipe { d: Some(d), shared: false, slot, ids, inr: kin, info: ki }, state: hid::Keyboard::new() };
        let mouse = Mouse { pipe: HidPipe { d: None, shared: true, slot, ids, inr: min, info: mi }, state: hid::Mouse::new() };
        Ok((kbd, mouse))
    }

    /// 멈추고 리셋한 뒤 버퍼를 풀고 펌웨어 드라이버를 다시 붙인다(되돌림).
    pub fn stop_and_give_back(self, t: &BspToken) -> hal::uefi::Status {
        let op = self.op;
        dstage!("xhci.giveback");
        op.write32(USBCMD, op.read32(USBCMD) & !CMD_RS);
        self.clk.wait(500_000, || op.read32(USBSTS) & STS_HCH != 0);
        op.write32(USBCMD, CMD_HCRST);
        self.clk.wait(logic::HCRST_SETTLE_US, || false);
        self.clk.wait(1_000_000, || op.read32(USBCMD) & CMD_HCRST == 0 && op.read32(USBSTS) & STS_CNR == 0);
        let Self { pci, dcbaa, scratch_arr, scratch, cmd, evt, erst, devs, .. } = self;
        for d in devs.into_iter().flatten() {
            d.free(t);
        }
        cmd.into_mem().0.free(t);
        evt.into_mem().0.free(t);
        erst.free(t);
        dcbaa.free(t);
        if let Some(b) = scratch {
            b.free(t);
        }
        if let Some(b) = scratch_arr {
            b.free(t);
        }
        let s = pci.give_back(t);
        dnote!("xhci give_back (ConnectController) status={s:#x}");
        s
    }

    /// 실패 보고(넘겨받기를 포기하고 돌려주기 전에 부른다): 레지스터·포트·최근 오류를 단계 기록으로 남긴다
    /// (`docs\베어메탈_xHCI_USB_심층_20261127.md` §8-4 의 진단 항목 — 명령·전송 오류 고리, USBSTS·CRCR, 포트 PORTSC).
    pub fn report(&self) {
        dnote!(
            "xhci rpt {:04X}:{:04X} sts={:X} cmd={:X} crcr={:X} dead={} cmds={} xfers={} errs={}",
            self.ids.0,
            self.ids.1,
            self.op.read32(USBSTS),
            self.op.read32(USBCMD),
            self.op.read32(CRCR),
            self.dead,
            self.n_cmd,
            self.n_xfer,
            self.err_n
        );
        self.log_ports(0);
        let n = (self.err_n as usize).min(ERR_LOG);
        for i in 0..n {
            let (k, slot, dci, c) = self.err_log[(self.err_n as usize - n + i) % ERR_LOG];
            dnote!("xhci err#{i} {} slot={slot} dci={dci} code={c}", ["cmd", "xfer", "disk", "dead"][usize::from(k).min(3)]);
        }
    }
}

/// 명령 링 중단에 [`Xhci`] 를 빌려 쓰는 어댑터(`usb_host::xhci_logic::abort_command` 용).
struct CmdAbort<'a> {
    x: &'a mut Xhci,
}

impl AbortCtl for CmdAbort<'_> {
    fn request_abort(&mut self) {
        // CA 는 RW1S — 읽기·수정·쓰기를 하지 말고 이 비트만 쓴다(포인터·RCS 는 쓰지 않음)
        self.x.op.write32(CRCR, CRCR_CA);
    }
    fn crr_active(&mut self) -> bool {
        self.x.op.read32(CRCR) & CRCR_CRR != 0
    }
    fn pause_us(&mut self, us: u64) {
        self.x.clk.wait(us, || false);
    }
    fn drain_events(&mut self) {
        self.x.pump();
    }
    fn restart_ring(&mut self) {
        // 명령은 하나씩만 걸므로 중단 뒤 링은 비어 있다 → 통째로 처음 상태로 되돌리고 CRCR 에 다시 쓴다(CRR=0 일 때만 쓸 수 있음)
        self.x.cmd.reset();
        let (base, cycle) = self.x.cmd.start();
        self.x.op.write64(CRCR, base | u64::from(cycle));
    }
}

/// 끝점 복구에 [`Xhci`] 를 빌려 쓰는 어댑터(`usb_host::xhci_logic::recover_ep` 용). `ptr`·`cycle` = 링의 다음 쓸 칸(Set TR Dequeue 가 가리킬 곳).
struct EpAdapter<'a> {
    x: &'a mut Xhci,
    slot: u8,
    dci: u8,
    ptr: u64,
    cycle: bool,
    oc: Option<&'a DmaBuf>,
    c64: bool,
}

impl EpAdapter<'_> {
    fn run(&mut self, t: Trb) -> CmdResult {
        match self.x.command(t) {
            Ok(_) => CmdResult::Ok,
            Err(Error::Command(c)) => CmdResult::from_code(c),
            Err(_) => CmdResult::Timeout,
        }
    }
}

impl EpCtl for EpAdapter<'_> {
    fn ep_state(&mut self) -> EpState {
        self.oc.map_or(EpState::Unknown, |b| EpState::from_ctx_dword0(b.read32(ctx::output_offset(usize::from(self.dci), self.c64))))
    }
    fn reset_ep(&mut self) -> CmdResult {
        self.run(Trb::reset_endpoint(self.slot, self.dci))
    }
    fn stop_ep(&mut self) -> CmdResult {
        self.run(Trb::stop_endpoint(self.slot, self.dci))
    }
    fn set_tr_dequeue(&mut self) -> CmdResult {
        self.run(Trb::set_tr_dequeue(self.ptr, self.cycle, self.slot, self.dci))
    }
}

/// 시작에 실패한 컨트롤러를 펌웨어에 돌려주기 전에 멈추고 리셋한다 ([`Xhci::stop_and_give_back`] 과 같은 순서 — `PciDev::give_back` 의 조건).
fn halt_reset(bar: u64, clk: &Clock) {
    // SAFETY: BAR0 = xHCI 레지스터 영역(`init` 가 이미 같은 주소로 접근함).
    let cap = unsafe { Mmio::new(bar) };
    let op = cap.sub((cap.read32(0) & 0xff) as usize);
    op.write32(USBCMD, op.read32(USBCMD) & !CMD_RS);
    clk.wait(500_000, || op.read32(USBSTS) & STS_HCH != 0);
    op.write32(USBCMD, CMD_HCRST);
    clk.wait(logic::HCRST_SETTLE_US, || false);
    clk.wait(1_000_000, || op.read32(USBCMD) & CMD_HCRST == 0 && op.read32(USBSTS) & STS_CNR == 0);
}

/// 넘겨받기에 실패했을 때 컨트롤러 레지스터를 한 번 남긴다(`init` 가 `Self` 를 만들기 전에 실패한 경우용).
fn dump_regs(bar: u64) {
    // SAFETY: BAR0 = xHCI 레지스터 영역(`init` 가 이미 같은 주소로 접근함).
    let cap = unsafe { Mmio::new(bar) };
    let op = cap.sub((cap.read32(0) & 0xff) as usize);
    dnote!("xhci regs cmd={:X} sts={:X} crcr={:X} dcbaap={:X} config={:X} pagesize={:X}", op.read32(USBCMD), op.read32(USBSTS), op.read32(CRCR), op.read32(DCBAAP), op.read32(CONFIG), op.read32(PAGESIZE));
}

// SAFETY(다른 코어로 넘기기): Xhci·Msc 의 읽기 경로(`command`·`transfer`·`Msc::read*`)는 MMIO·DMA 버퍼만 만지고
// 펌웨어를 부르지 않는다. 펌웨어를 부르는 것(`start`·`enumerate`·`free`·`stop_and_give_back`)은 모두
// `&BspToken`을 받으므로 메인 코어에서만 부를 수 있다(BspToken 은 다른 코어로 못 감). 한 번에 한 코어만 가진다
// (소유권 이동). 그래서 예약 코어로 옮겨 IO 를 전담시켜도 안전하다(IO1-4).
unsafe impl Send for Xhci {}
// SAFETY: 위와 같음.
unsafe impl Send for Msc {}
// SAFETY: 위와 같음.
unsafe impl Send for Kbd {}
// SAFETY: 위와 같음.
unsafe impl Send for Mouse {}
// SAFETY: 위와 같음.
unsafe impl Send for Pad {}
// SAFETY: 위와 같음.
unsafe impl Send for Midi {}
// SAFETY: 위와 같음.
unsafe impl Send for Nic {}
// SAFETY: 위와 같음(`UsbAudio::start`·`service`·`stop` 도 MMIO·DMA 만).
unsafe impl Send for UsbAudio {}

/// 입력 문맥 버퍼의 `index`번 문맥(0 = 입력 제어, 1 = 슬롯, 1+DCI = 끝점)에 값 8칸을 쓴다.
fn put_ctx(buf: &DmaBuf, index: usize, c: [u32; 8], c64: bool) {
    let o = ctx::input_offset(index, c64);
    for (i, v) in c.iter().enumerate() {
        buf.write32(o + i * 4, *v);
    }
}

/// 붙인 장치 하나(슬롯·주소·EP0·서술자).
pub struct Dev {
    pub slot: u8,
    /// 루트 포트 번호(허브 뒤 장치도 그 허브가 달린 루트 포트)
    pub port: u8,
    pub speed: Speed,
    /// 허브 경로(루트 바로 밑이면 0)
    pub route: u32,
    /// 이 장치 위의 허브 단수(루트 바로 밑 = 0)
    pub tier: u8,
    /// 저속·전속일 때 번역기 역할을 하는 고속 허브의 (슬롯, 포트)
    pub tt: Option<(u8, u8)>,
    out_ctx: DmaBuf,
    in_ctx: DmaBuf,
    /// CBW(0)·CSW(512)·제어 데이터(1024..)
    io: DmaBuf,
    ep0: ProducerRing<DmaTrbs>,
    pub device: DeviceDesc,
    cfg: [u8; 512],
    cfg_len: usize,
    /// 허브로 설정했으면 포트 수(아니면 0) — 뺐다 꽂기를 지켜볼 때 쓴다
    hub_ports: u8,
}

/// [`crate::hub3`] 이 허브에 제어 요청을 보내는 길: 이 컨트롤러 + 허브 장치.
struct Hub3Io<'a> {
    x: &'a mut Xhci,
    d: &'a mut Dev,
}

impl crate::hub3::HubIo for Hub3Io<'_> {
    type Err = Error;
    fn ctrl_in(&mut self, setup: [u8; 8], buf: &mut [u8]) -> Result<(), Error> {
        self.d.control_in(self.x, setup, buf)
    }
    fn ctrl_out(&mut self, setup: [u8; 8]) -> Result<(), Error> {
        self.d.control_out(self.x, setup)
    }
    fn wait_us(&mut self, us: u64) {
        self.x.clk.wait(us, || false);
    }
}

const IO_CSW: usize = 512;
const IO_CTRL: usize = 1024;

impl Dev {
    /// 제어 요청을 시도하고, 전송 오류(USB Transaction Error)면 같은 요청을 10 ms 쉬고 다시(최대 3번 — TinyUSB 의 ① 단계).
    /// STALL 은 다시 해 봐야 소용없고(장치가 거절), 시간 초과는 이미 5 s 를 썼으므로 재시도하지 않는다. 오류 때마다 `transfer` 가 EP0 를 복구해 둔다.
    fn control_retry(&mut self, x: &mut Xhci, mut f: impl FnMut(&mut Self, &mut Xhci) -> Result<(), Error>) -> Result<(), Error> {
        let mut n = 0;
        loop {
            match f(self, x) {
                Err(Error::Transfer(c)) if c == code::USB_TRANSACTION && n < 2 => {
                    n += 1;
                    x.clk.wait(10_000, || false);
                }
                r => return r,
            }
        }
    }

    /// 제어 IN: 준비(IN) → 데이터(IN) → 상태(OUT).
    fn control_in(&mut self, x: &mut Xhci, setup: desc::Setup, out: &mut [u8]) -> Result<(), Error> {
        self.control_retry(x, |d, x| {
            let len = out.len() as u32;
            // 짧게 답하면 뒤쪽에 앞 요청의 찌꺼기가 남지 않게
            out.fill(0);
            d.io.write_bytes(IO_CTRL, out);
            let trbs = [Trb::setup_stage(setup, 3), Trb::data_stage(d.io.dev_at(IO_CTRL), len, true), Trb::status_stage(false)];
            let (c, _) = x.transfer(d.slot, d.port, 1, &mut d.ep0, &d.out_ctx, &trbs)?;
            if c != code::SUCCESS && c != code::SHORT_PACKET {
                return Err(Error::Transfer(c));
            }
            d.io.read_bytes(IO_CTRL, out);
            Ok(())
        })
    }

    /// 제어 OUT(데이터 있음): 준비 → 데이터(OUT) → 상태(IN).
    fn control_out_data(&mut self, x: &mut Xhci, setup: desc::Setup, data: &[u8]) -> Result<(), Error> {
        if data.len() > 1024 {
            return Err(Error::Unsupported("control data too large"));
        }
        self.control_retry(x, |d, x| {
            d.io.write_bytes(IO_CTRL, data);
            let trbs = [Trb::setup_stage(setup, 2), Trb::data_stage(d.io.dev_at(IO_CTRL), data.len() as u32, false), Trb::status_stage(true)];
            let (c, _) = x.transfer(d.slot, d.port, 1, &mut d.ep0, &d.out_ctx, &trbs)?;
            if c != code::SUCCESS {
                return Err(Error::Transfer(c));
            }
            Ok(())
        })
    }

    /// 제어(데이터 없음): 준비 → 상태(IN).
    fn control_out(&mut self, x: &mut Xhci, setup: desc::Setup) -> Result<(), Error> {
        self.control_retry(x, |d, x| {
            let trbs = [Trb::setup_stage(setup, 0), Trb::status_stage(true)];
            let (c, _) = x.transfer(d.slot, d.port, 1, &mut d.ep0, &d.out_ctx, &trbs)?;
            if c != code::SUCCESS {
                return Err(Error::Transfer(c));
            }
            Ok(())
        })
    }

    fn free(self, t: &BspToken) {
        self.out_ctx.free(t);
        self.in_ctx.free(t);
        self.io.free(t);
        self.ep0.into_mem().0.free(t);
    }
}

/// [`Xhci::enumerate`] 결과.
#[derive(Default)]
pub struct Found {
    /// 찾은 장치 수(허브 포함)
    pub devices: u8,
    pub hubs: u8,
    /// 쓰지 않고 둔 USB3(SuperSpeed) 허브 수 — 부팅 장치가 그 뒤에 있으면 못 찾으므로 부팅 장치를 고르는 쪽이 본다
    pub usb3_hubs: u8,
    /// 허브 포트 수 합
    pub hub_ports: u8,
    /// 지원하지 않거나 준비에 실패한 장치 수 — 0 이 아니면 이 컨트롤러는 넘겨받기에 부적합(그 장치를 잃음)
    pub unsupported: u8,
    /// 마지막으로 지원 안 한 장치의 (제조사, 제품)
    pub last_unsupported: (u16, u16),
    pub last_error: Option<Error>,
    pub msc: Option<Msc>,
    /// 같은 컨트롤러의 다른 USB 저장장치(`msc` 말고 더 있을 때, 최대 3개) — 부팅 장치를 고를 때 쓴다.
    pub msc_more: [Option<Msc>; 3],
    /// `msc_more` 에 담긴 수(= `unsupported` 에도 센다 — 기존 시험이 그대로 SKIP 하도록. 부팅 장치를 고르는 쪽은 이만큼 뺀다)
    pub extra_msc: u8,
    pub kbd: Option<Kbd>,
    pub mouse: Option<Mouse>,
    pub pad: Option<Pad>,
    /// 같은 컨트롤러의 둘째 게임패드 (MSX 조이스틱 포트 B 용)
    pub pad2: Option<Pad>,
    /// USB 카메라 (켜지 않은 채)
    pub camera: Option<UsbCamera>,
    pub midi: Option<Midi>,
    pub nic: Option<Nic>,
    /// USB 오디오(재생) — [`Xhci::enable_audio`] 로 켰을 때만
    pub audio: Option<UsbAudio>,
    /// USB 무선 동글 (알아보기만 함 — 칩은 꺼진 채)
    pub usb_wifi: Option<UsbWifiSeen>,
    /// 그 동글의 USB 길 (벌크 링 4개를 잡았을 때만) — USB 무선 블록이 IO 코어에서 쓴다
    pub usb_wifi_pipe: Option<wifipipe::UsbWifiPipe>,
}

/// 부팅 열거에서 본 USB 무선 동글 하나 (칩을 켜지 않고 읽은 것)
#[derive(Clone, Copy, Debug)]
pub struct UsbWifiSeen {
    pub vid: u16,
    pub pid: u16,
    /// 짧은 칩 이름 (`MT7610U`)
    pub chip: &'static str,
    /// 루트 포트·허브 경로 (카드 목록의 "자리")
    pub port: u8,
    pub route: u32,
    pub eps: usbwifi::VendorEps,
    /// ASIC_VERSION (읽지 못하면 `None`)
    pub rev: Option<u32>,
    pub mac_rev: Option<u32>,
    /// SET_CONFIGURATION 이 됐는가
    pub configured: bool,
}

/// 장치→호스트 방향(인터럽트·벌크 IN) 끝점 하나: 보고·꾸러미 한 개를 받아 두는 요청을 항상 걸어 둔다.
struct InRing {
    ring: ProducerRing<DmaTrbs>,
    /// 받는 DMA 버퍼
    rep: DmaBuf,
    dci: usize,
    /// 요청이 걸려 있는지
    armed: bool,
    /// 요청 길이(바이트, 한 쪽 이내)
    len: usize,
    /// 끝점 주소(장치 쪽 CLEAR_FEATURE 용)
    addr: u8,
    /// 번역기(TT) 뒤가 아니라서 Soft Retry 를 써도 되는가
    soft_ok: bool,
    /// 연속 오류 수(성공하면 0)
    errs: u8,
    /// 이 시각(µs) 전에는 다시 걸지 않는다(오류 뒤 물러서기) — 0 = 바로
    hold_until: u64,
    /// STALL 로 끝났다 → 장치 쪽 CLEAR_FEATURE(ENDPOINT_HALT)가 필요
    need_clear: bool,
    /// 오류가 20번 이어졌다 — 더는 걸지 않는다(끊긴 장치)
    gave_up: bool,
    /// 받는 자리의 `rep` 안 시작 위치 (보통 0, 큰 버퍼는 64 KiB 경계를 피한 자리)
    off: usize,
}

impl InRing {
    fn new(ring: ProducerRing<DmaTrbs>, rep: DmaBuf, dci: usize, addr: u8, len: usize, soft_ok: bool) -> Self {
        Self { ring, rep, dci, armed: false, len, addr, soft_ok, errs: 0, hold_until: 0, need_clear: false, gave_up: false, off: 0 }
    }

    /// 같은 링·버퍼를 새 장치의 끝점에 다시 쓴다. 돌려주는 값 = 링 시작 주소.
    fn reuse(&mut self, dci: usize, addr: u8, len: usize, soft_ok: bool) -> u64 {
        self.ring.reset();
        (self.dci, self.addr, self.len, self.soft_ok) = (dci, addr, len, soft_ok);
        (self.armed, self.errs, self.hold_until, self.need_clear, self.gave_up) = (false, 0, 0, false, false);
        self.ring.start().0
    }

    /// 완료된 것이 있으면 `r`에 채우고 받은 바이트 수를 돌려준다. 그 뒤 다음 요청을 다시 건다. 기다리지 않는다.
    /// 오류로 끝나면(한 번 케이블이 흔들려도 입력 장치가 영구히 죽지 않게): Transaction Error 는 Soft Retry(Reset Endpoint TSP=1 → 같은 TD 다시, 3번까지),
    /// 그 밖(STALL·Babble·소프트 재시도 소진)은 끝점 복구(Reset/Stop + Set TR Dequeue) 뒤 점점 길게 쉬었다가(10 ms…1 s) 다시 걸고, STALL 이면 장치 쪽 멈춤도 풀게 표시한다.
    /// `oc` = 이 장치의 출력 문맥(끝점 상태 읽기, 모르면 `None`).
    fn poll_len(&mut self, x: &mut Xhci, slot: u8, oc: Option<&DmaBuf>, r: &mut [u8]) -> Option<usize> {
        x.pump();
        let mut got = None;
        if self.armed
            && let Some(e) = x.take_pending(slot, self.dci)
        {
            let c = e.completion_code();
            if code::is_ok(c) {
                let _ = self.ring.retire_to(e.param);
                self.armed = false;
                self.errs = 0;
                let n = self.len.min(r.len());
                self.rep.read_bytes(self.off, &mut r[..n]);
                got = Some(self.len.saturating_sub(e.residual() as usize).min(n));
            } else {
                self.on_error(x, slot, oc, e);
            }
        }
        if !self.armed && !self.gave_up && self.ring.free() > 0 && (self.hold_until == 0 || x.now_us() >= self.hold_until) {
            self.hold_until = 0;
            self.rep.zero();
            let trb = Trb::normal(self.rep.dev + self.off as u64, self.len as u32, ctl::IOC | ctl::ISP);
            if self.ring.push(trb).is_ok() {
                x.db.write32(usize::from(slot) * 4, self.dci as u32);
                self.armed = true;
            }
        }
        got
    }

    /// 완료 이벤트 `e` 가 오류였을 때.
    fn on_error(&mut self, x: &mut Xhci, slot: u8, oc: Option<&DmaBuf>, e: Trb) {
        let c = e.completion_code();
        self.errs = self.errs.saturating_add(1);
        x.note_err(1, slot, self.dci, c);
        if code::is_stopped(c) {
            // 우리가 세운 것(복구가 걷어낸 TD)의 알림 — 아무 일 없음
            let _ = self.ring.retire_to(e.param);
            self.armed = false;
            return;
        }
        // Soft Retry: TD 는 링에 그대로 두고(armed 유지), 토글을 보존한 채 Halted → Stopped 로 하고 도어벨 — 같은 TD 를 다시 시도한다
        if c == code::USB_TRANSACTION && self.soft_ok && x.soft_retry_ok && self.errs <= 3 && x.command(Trb::reset_endpoint_tsp(slot, self.dci as u8)).is_ok() {
            x.db.write32(usize::from(slot) * 4, self.dci as u32);
            return;
        }
        let _ = self.ring.retire_to(e.param);
        self.armed = false;
        let ok = x.recover_endpoint(slot, self.dci, &mut self.ring, oc);
        // STALL 말고도 끝점을 되살리면 우리 쪽 순번이 0 이 된다: 장치 쪽도 맞춘다(안 맞추면 다음 보고 하나가 조용히 버려짐 — 키 뗌이면 눌린 채).
        // 끊긴 장치에 되풀이하지 않게 처음 몇 번만
        if c == code::STALL || self.errs <= 4 {
            self.need_clear = true;
        }
        self.hold_until = x.now_us() + logic::error_backoff_us(self.errs);
        if self.errs == 1 || self.errs >= 20 {
            dnote!("in-ep error slot={slot} dci={} code={c} errs={} recovered={ok}", self.dci, self.errs);
        }
        if self.errs >= 20 {
            self.gave_up = true;
        }
    }

    /// STALL 이었다면 장치 쪽 끝점 멈춤을 푼다(CLEAR_FEATURE(ENDPOINT_HALT)). `d` = 이 끝점이 속한 장치(없으면 못 함).
    fn clear_if_needed(&mut self, x: &mut Xhci, slot: u8, d: Option<&mut Dev>) {
        if self.need_clear {
            self.need_clear = false;
            if let Some(d) = d {
                let _ = d.control_out(x, desc::clear_halt(self.addr));
            } else {
                x.clear_req = Some((slot, self.addr)); // 무선 수신기의 마우스 쪽: 장치를 들고 있는 키보드 쪽이 대신 보낸다
            }
        }
    }

    fn poll(&mut self, x: &mut Xhci, slot: u8, oc: Option<&DmaBuf>, r: &mut [u8]) -> bool {
        self.poll_len(x, slot, oc, r).is_some()
    }

    fn free(self, t: &BspToken) {
        self.ring.into_mem().0.free(t);
        self.rep.free(t);
    }
}

/// HID 장치 하나의 인터럽트 IN 파이프(키보드·마우스·패드 공통).
struct HidPipe {
    /// 장치 자원. 한 장치의 둘째 인터페이스(키보드+마우스 수신기의 마우스 쪽)는 `None` — 첫째 쪽이 들고 있다.
    d: Option<Dev>,
    /// 이 파이프의 장치는 다른 파이프(수신기의 키보드 쪽)가 들고 있다 — `d` 는 있어도 이 장치 것이 아니다(켠 뒤 꽂을 마우스용 빈 버퍼)
    shared: bool,
    /// 0 = 장치 없음(빈 손잡이 또는 빠짐)
    slot: u8,
    ids: (u16, u16),
    inr: InRing,
    info: desc::HidKbd,
}

impl HidPipe {
    fn poll(&mut self, x: &mut Xhci, r: &mut [u8]) -> bool {
        if self.slot == 0 {
            return false; // 빈 손잡이 (도어벨 0 은 명령 링이라 울리면 안 됨)
        }
        let own = if self.shared { None } else { self.d.as_mut() };
        let got = self.inr.poll(x, self.slot, own.as_ref().map(|d| &d.out_ctx), r);
        if let (Some((s, addr)), Some(_)) = (x.clear_req, own.as_ref())
            && s == self.slot
        {
            x.clear_req = None;
            if let Some(d) = self.d.as_mut() {
                let _ = d.control_out(x, desc::clear_halt(addr));
            }
        }
        let own = if self.shared { None } else { self.d.as_mut() };
        self.inr.clear_if_needed(x, self.slot, own);
        got
    }

    /// 장치가 빠졌다: 슬롯 번호를 지운다(슬롯 반납은 부른 쪽). 버퍼·링은 다음에 꽂을 장치를 위해 그대로 둔다.
    fn detach(&mut self) {
        self.slot = 0;
        if let Some(d) = self.d.as_mut().filter(|_| !self.shared) {
            d.slot = 0;
        }
        self.shared = false;
    }

    fn free(self, t: &BspToken) {
        let Self { d, inr, .. } = self;
        if let Some(d) = d {
            d.free(t);
        }
        inr.free(t);
    }
}

/// 붙인 HID 부트 키보드. [`Kbd::poll`]로 키 사건을 받는다.
pub struct Kbd {
    pipe: HidPipe,
    state: hid::Keyboard,
}

impl Kbd {
    pub fn vendor_product(&self) -> (u16, u16) {
        self.pipe.ids
    }

    pub fn info(&self) -> desc::HidKbd {
        self.pipe.info
    }

    /// 장치가 붙어 있는가 (아니면 나중에 꽂을 것을 위한 빈 손잡이)
    pub fn attached(&self) -> bool {
        self.pipe.slot != 0
    }

    /// 새 보고가 있으면 원본 8바이트(수식 키 + 예약 + 키 6개)를 그대로 돌려준다. 기다리지 않는다.
    /// 호출 쪽이 자기 방식으로 해석할 때(껍데기의 `UsbKbd` 처럼) 쓴다. `poll` 과 섞어 쓰지 않는다(상태가 따로 가지 않는다).
    pub fn poll_report(&mut self, x: &mut Xhci) -> Option<[u8; 8]> {
        let mut r = [0u8; 8];
        self.pipe.poll(x, &mut r).then_some(r)
    }

    /// 새 키 사건이 있으면 `out`에 채워 개수를 돌려준다. 기다리지 않는다(프레임마다 불러도 됨).
    pub fn poll(&mut self, x: &mut Xhci, out: &mut [hid::KeyEvent; hid::MAX_EVENTS]) -> usize {
        let mut r = [0u8; 8];
        if self.pipe.poll(x, &mut r) { self.state.update(&r, out) } else { 0 }
    }

    pub fn free(self, t: &BspToken) {
        self.pipe.free(t);
    }
}

/// 붙인 HID 부트 마우스. [`Mouse::poll`]로 이동·단추 사건을 받는다.
pub struct Mouse {
    pipe: HidPipe,
    state: hid::Mouse,
}

impl Mouse {
    pub fn vendor_product(&self) -> (u16, u16) {
        self.pipe.ids
    }

    /// 장치가 붙어 있는가 (아니면 나중에 꽂을 것을 위한 빈 손잡이)
    pub fn attached(&self) -> bool {
        self.pipe.slot != 0
    }

    /// 무선 수신기의 마우스 쪽이고 그 장치(슬롯 `slot`)가 빠졌으면 빈 손잡이로 돌린다. 돌렸으면 `true`.
    pub fn drop_shared(&mut self, slot: u8) -> bool {
        if slot == 0 || !self.pipe.shared || self.pipe.slot != slot {
            return false;
        }
        self.pipe.detach();
        true
    }

    /// 새 보고가 있으면(이동·단추·휠 변화) 돌려준다. 기다리지 않는다(프레임마다 불러도 됨).
    pub fn poll(&mut self, x: &mut Xhci) -> Option<hid::MouseEvent> {
        let mut r = [0u8; 8];
        if !self.pipe.poll(x, &mut r) {
            return None;
        }
        // 처음 보고 몇 개를 그대로 남긴다 (메인 코어가 시험판 기록 줄로 — M590 진단)
        let k = MOUSE_RAW_N.fetch_add(1, Ordering::Relaxed) as usize;
        if let Some(slot) = MOUSE_RAW.get(k) {
            slot.store(u64::from_le_bytes(r), Ordering::Relaxed);
        }
        self.state.update(&r)
    }

    pub fn free(self, t: &BspToken) {
        self.pipe.free(t);
    }
}

/// USB 마우스가 보낸 처음 보고 8 개(8 바이트씩)와 받은 보고 수 — IO 코어가 쓰고 메인 코어가 [`mouse_raw`] 로 읽어 기록 줄로 남긴다
static MOUSE_RAW: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static MOUSE_RAW_N: AtomicU32 = AtomicU32::new(0);

/// (받은 USB 마우스 보고 수, 처음 8 개 보고) — 시험판 진단
pub fn mouse_raw() -> (u32, [u64; 8]) {
    (MOUSE_RAW_N.load(Ordering::Relaxed), core::array::from_fn(|i| MOUSE_RAW[i].load(Ordering::Relaxed)))
}

/// 패드 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadKind {
    /// 일반 HID(보고 서술자 해석)
    Hid,
    /// Xbox 360 유선(FF/5D/01)
    Xbox360,
}

/// 붙인 게임패드·조이스틱(·서술자로 해석되는 비부트 마우스/태블릿). [`Pad::poll`]로 상태를 받는다.
pub struct Pad {
    pipe: HidPipe,
    kind: PadKind,
    map: padmap::ReportMap,
    /// 9.0.23 `hidpad.c` 방식 해석 (MSX 조이스틱 비트) — 껍데기가 쓰는 값은 이쪽
    hp: hidpad::HidPad,
    /// 마지막으로 받은 보고의 앞부분 (시험판 기록용)
    last: [u8; 16],
}

impl Pad {
    pub fn last_report(&self) -> [u8; 16] {
        self.last
    }

    /// 장치가 붙어 있는가 (아니면 나중에 꽂을 것을 위한 빈 손잡이)
    pub fn attached(&self) -> bool {
        self.pipe.slot != 0
    }

    pub fn vendor_product(&self) -> (u16, u16) {
        self.pipe.ids
    }

    pub fn kind(&self) -> PadKind {
        self.kind
    }

    /// 일반 HID 일 때 보고 서술자가 말하는 장치 용도(조이스틱·게임패드·마우스 …). Xbox 360 은 `Gamepad`.
    pub fn usage_kind(&self) -> padmap::Kind {
        match self.kind {
            PadKind::Hid => self.map.kind,
            PadKind::Xbox360 => padmap::Kind::Gamepad,
        }
    }

    /// 새 보고가 있으면 해석한 상태를 돌려준다. 기다리지 않는다(프레임마다 불러도 됨).
    pub fn poll(&mut self, x: &mut Xhci) -> Option<padmap::PadState> {
        let mut r = [0u8; 64];
        if !self.attached() || !self.pipe.poll(x, &mut r) {
            return None;
        }
        self.last.copy_from_slice(&r[..16]);
        let st = match self.kind {
            PadKind::Hid => self.map.decode(&r),
            PadKind::Xbox360 => padmap::xbox360(&r),
        };
        if self.hp.kind == hidpad::PadType::None {
            return st.map(|s| padmap::PadState { joy: -1, ..s }); // 게임패드로 풀리지 않는 장치(마우스 모양 등)
        }
        let j = self.hp.decode(&r)?; // 이 패드의 보고가 아니면 버림 (9.0.23 과 같음)
        // 비트 8~11 = 앞 단추 넷(`hidpad::FACE_*`, 창의 패드 그림용) — 낮은 8 비트는 그대로 MSX 값
        let f = i16::from(self.hp.face(&r));
        Some(padmap::PadState { joy: i16::from(j) | (f << 8), ..st.unwrap_or_default() })
    }

    pub fn free(self, t: &BspToken) {
        self.pipe.free(t);
    }
}

/// 호스트→장치 벌크 OUT 끝점.
struct OutRing {
    ring: ProducerRing<DmaTrbs>,
    buf: DmaBuf,
    dci: usize,
}

/// Realtek RTL8152/8153 계열 USB 유선 랜 장치 ID(9.0.23 `nicdb.c`, 표는 `usb-host::r8152::is_r8152`).
fn r8152_id(vid: u16, pid: u16) -> bool {
    r8152::is_r8152(vid, pid)
}

/// 한 줄 기록을 만드는 작은 버퍼(할당 없음).
struct Line {
    b: [u8; 96],
    n: usize,
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        Ok(())
    }
}

/// [`r8152::Env`] 를 우리 xHCI 위에 놓은 것 — 한 번 부르는 동안만 빌려 쓴다.
struct NicEnv<'a> {
    x: &'a mut Xhci,
    d: &'a mut Dev,
    inr: &'a mut InRing,
    out: &'a mut OutRing,
    sink: &'a mut dyn FnMut(&str),
}

impl r8152::Env for NicEnv<'_> {
    fn ctl(&mut self, write: bool, value: u16, index: u16, buf: &mut [u8]) -> Result<(), u32> {
        let l = (buf.len() as u16).to_le_bytes();
        let (v, i) = (value.to_le_bytes(), index.to_le_bytes());
        let r = if write {
            self.d.control_out_data(self.x, [0x40, 0x05, v[0], v[1], i[0], i[1], l[0], l[1]], buf)
        } else {
            self.d.control_in(self.x, [0xC0, 0x05, v[0], v[1], i[0], i[1], l[0], l[1]], buf)
        };
        r.map_err(|e| if let Error::Transfer(c) = e { u32::from(c) } else { 0xFFFF })
    }

    fn clear_halt(&mut self, ep: u8) -> u32 {
        // 컨트롤러 쪽 끝점(토글·읽을 자리)부터 되살리고, 그다음 장치 쪽 멈춤을 푼다.
        let slot = self.d.slot;
        if ep & 0x80 != 0 {
            if self.x.recover_endpoint(slot, self.inr.dci, &mut self.inr.ring, Some(&self.d.out_ctx)) {
                self.inr.armed = false; // 걸려 있던 요청은 버려졌다 → 다음 poll 에서 다시 건다
            }
        } else {
            let _ = self.x.recover_endpoint(slot, self.out.dci, &mut self.out.ring, Some(&self.d.out_ctx));
        }
        match self.d.control_out(self.x, desc::clear_halt(ep)) {
            Ok(()) => 0,
            Err(Error::Transfer(c)) => u32::from(c),
            Err(_) => 0xFFFF,
        }
    }

    fn port_reset(&mut self) -> Option<u32> {
        None
    }

    fn bulk_out(&mut self, _ep: u8, data: &[u8], _timeout_ms: u32) -> Result<(), r8152::BulkErr> {
        self.out.buf.write_bytes(0, data);
        let trbs = [Trb::normal(self.out.buf.dev, data.len() as u32, ctl::IOC)];
        match self.x.transfer(self.d.slot, self.d.port, self.out.dci, &mut self.out.ring, &self.d.out_ctx, &trbs) {
            Ok((c, _)) if c == code::SUCCESS => Ok(()),
            Ok((c, _)) => Err(r8152::BulkErr::Other(u32::from(c), 0)),
            Err(Error::Timeout(_)) => Err(r8152::BulkErr::Timeout),
            Err(_) => Err(r8152::BulkErr::Other(0xFFFF, 0)),
        }
    }

    /// 걸어 둔 벌크 IN 요청이 끝났으면 그 데이터를, 아니면 시간 초과로 돌려준다(기다리지 않음 — `timeout_ms` 는 쓰지 않는다).
    fn bulk_in(&mut self, _ep: u8, buf: &mut [u8], _timeout_ms: u32) -> Result<usize, r8152::BulkErr> {
        let got = self.inr.poll_len(self.x, self.d.slot, Some(&self.d.out_ctx), buf);
        self.inr.clear_if_needed(self.x, 0, Some(&mut *self.d));
        match got {
            Some(n) => Ok(n),
            None => Err(r8152::BulkErr::Timeout),
        }
    }

    fn stall_us(&mut self, us: u32) {
        self.x.clk.wait(u64::from(us), || false);
    }

    fn now_ms(&mut self) -> u32 {
        (hal::time::tsc() / (self.x.clk.ticks_per_us * 1000)) as u32
    }

    fn log(&mut self, s: &str) {
        (self.sink)(s);
    }

    fn log_hex(&mut self, key: &str, v: u32) {
        use core::fmt::Write;
        let mut l = Line { b: [0; 96], n: 0 };
        let _ = write!(l, "{key}={v:X}");
        (self.sink)(core::str::from_utf8(&l.b[..l.n]).unwrap_or("?"));
    }
}

impl asix::Env for NicEnv<'_> {
    fn vreq(&mut self, write: bool, cmd: u8, value: u16, index: u16, buf: &mut [u8]) -> Result<(), u32> {
        let l = (buf.len() as u16).to_le_bytes();
        let (v, i) = (value.to_le_bytes(), index.to_le_bytes());
        let r = if write {
            let s = [0x40, cmd, v[0], v[1], i[0], i[1], l[0], l[1]];
            if buf.is_empty() { self.d.control_out(self.x, s) } else { self.d.control_out_data(self.x, s, buf) }
        } else {
            self.d.control_in(self.x, [0xC0, cmd, v[0], v[1], i[0], i[1], l[0], l[1]], buf)
        };
        r.map_err(|e| if let Error::Transfer(c) = e { u32::from(c) } else { 0xFFFF })
    }
}

/// 붙인 USB 랜(Realtek·ASIX·CDC-ECM). [`Nic::start`] 로 칩을 켠 뒤 [`Nic::send`]/[`Nic::recv`] 로 이더넷 프레임을 주고받는다.
/// 칩에 가는 제어 전송 순서는 9.0.23 C 드라이버와 같다(`usb-host::r8152` 의 시험이 9.0.23 기준값과 대조).
pub struct Nic {
    d: Dev,
    inr: InRing,
    out: OutRing,
    drv: r8152::R8152,
    /// CDC-ECM 이면 그 상태 (칩 드라이버 `drv` 는 안 씀)
    ecm: Option<EcmState>,
    /// ASIX 면 그 드라이버 (칩 드라이버 `drv` 는 안 씀)
    asix: Option<asix::Asix>,
    pub info: desc::VendorBulk,
    super_speed: bool,
}

/// CDC-ECM 랜의 상태 (프레임이 곧 벌크 전송이라 따로 둘 것이 적다)
struct EcmState {
    mac: [u8; 6],
}

impl Nic {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    fn with_env<R>(&mut self, x: &mut Xhci, sink: &mut dyn FnMut(&str), f: impl FnOnce(&mut r8152::R8152, &mut NicEnv<'_>) -> R) -> R {
        let Self { d, inr, out, drv, .. } = self;
        let mut env = NicEnv { x, d, inr, out, sink };
        f(drv, &mut env)
    }

    /// ASIX 드라이버로 부른다 (ASIX 가 아니면 `None`)
    fn with_asix<R>(&mut self, x: &mut Xhci, sink: &mut dyn FnMut(&str), f: impl FnOnce(&mut asix::Asix, &mut NicEnv<'_>) -> R) -> Option<R> {
        let Self { d, inr, out, asix, .. } = self;
        let a = asix.as_mut()?;
        let mut env = NicEnv { x, d, inr, out, sink };
        Some(f(a, &mut env))
    }

    /// 칩 이름 (상태 창·기록용)
    pub fn chip_name(&self) -> &'static str {
        let (vid, pid) = self.vendor_product();
        if self.ecm.is_some() {
            "USB CDC-ECM"
        } else if self.asix.is_some() {
            asix::chip_name(vid, pid)
        } else {
            "Realtek RTL8152/8153"
        }
    }

    /// 칩을 찾아 켠다(기록은 `sink` 로 줄 단위). 블로킹이며 수십~수백 ms 걸릴 수 있다(예약 코어나 시작 단계에서 부른다). 성공하면 `true`.
    pub fn start(&mut self, x: &mut Xhci, sink: &mut dyn FnMut(&str)) -> bool {
        let (vid, pid) = self.vendor_product();
        if let Some(e) = &self.ecm {
            // CDC-ECM: 켜기는 열거 때 끝났다(설정·대체 설정·패킷 필터)
            if false {
                let m = e.mac;
                let mut l = Line { b: [0; 96], n: 0 };
                let _ = core::fmt::Write::write_fmt(&mut l, format_args!("NET.usb ecm res=found vid={vid:X} pid={pid:X} mac={:02X}{:02X}{:02X}{:02X}{:02X}{:02X}", m[0], m[1], m[2], m[3], m[4], m[5]));
                sink(core::str::from_utf8(&l.b[..l.n]).unwrap_or("?"));
            }
            return true;
        }
        let info = r8152::Attach {
            vid,
            pid,
            bcd_usb: if self.super_speed { 0x0300 } else { 0x0200 },
            ep_in: self.info.in_ep,
            ep_out: self.info.out_ep,
            mps_out: self.info.out_max_packet,
        };
        if let Some(ok) = self.with_asix(x, sink, |drv, env| {
            if !drv.probe(env, info) {
                return false;
            }
            let mut guard = 0;
            loop {
                let r = drv.step(env);
                guard += 1;
                if r != 0 || guard >= 20 {
                    return r == 1;
                }
            }
        }) {
            return ok;
        }
        self.with_env(x, sink, |drv, env| {
            if !drv.probe(env, info) {
                return false;
            }
            let mut guard = 0;
            loop {
                let r = drv.step(env);
                guard += 1;
                if r != 0 || guard >= 20 {
                    return r == 1;
                }
            }
        })
    }

    pub fn mac(&self) -> [u8; 6] {
        match (&self.ecm, &self.asix) {
            (Some(e), _) => e.mac,
            (None, Some(a)) => a.mac(),
            _ => self.drv.mac(),
        }
    }

    /// 칩 판 번호(1~9, Realtek). CDC-ECM 은 0
    pub fn chip_version(&self) -> u8 {
        self.drv.version()
    }

    /// 케이블 연결 여부(Realtek 은 0.5초마다 칩에 물어봄, CDC-ECM 은 항상 연결로 본다).
    pub fn link(&mut self, x: &mut Xhci) -> bool {
        if self.ecm.is_some() {
            return true;
        }
        if let Some(l) = self.with_asix(x, &mut |_| {}, |drv, env| drv.link(env)) {
            return l;
        }
        self.with_env(x, &mut |_| {}, |drv, env| drv.link(env))
    }

    /// 프레임 하나 보내기(이더넷 헤더부터, CRC 제외). 성공하면 `true`.
    pub fn send(&mut self, x: &mut Xhci, frame: &[u8]) -> bool {
        if self.ecm.is_some() {
            let n = frame.len();
            if n == 0 || n > 1600 {
                return false;
            }
            // 프레임 하나 = 전송 하나. 끝점 최대 크기의 배수면 길이 0 패킷이 필요한데, 한 바이트 덧붙여(이더넷 패딩) 피한다(Realtek 쪽과 같은 방법)
            let mps = usize::from(self.info.out_max_packet.max(64));
            let len = if n.is_multiple_of(mps) { n + 1 } else { n };
            self.out.buf.write_bytes(0, frame);
            if len > n {
                self.out.buf.write_bytes(n, &[0]);
            }
            let trbs = [Trb::normal(self.out.buf.dev, len as u32, ctl::IOC)];
            return matches!(x.transfer(self.d.slot, self.d.port, self.out.dci, &mut self.out.ring, &self.d.out_ctx, &trbs), Ok((c, _)) if c == code::SUCCESS);
        }
        if let Some(r) = self.with_asix(x, &mut |_| {}, |drv, env| drv.tx(env, frame) == 0) {
            return r;
        }
        self.with_env(x, &mut |_| {}, |drv, env| drv.tx(env, frame) == 0)
    }

    /// 받은 프레임이 있으면 `out` 에 담고 길이를 돌려준다. 0 = 없음. 기다리지 않는다.
    pub fn recv(&mut self, x: &mut Xhci, out: &mut [u8]) -> usize {
        x.pump();
        if self.ecm.is_some() {
            let got = self.inr.poll_len(x, self.d.slot, Some(&self.d.out_ctx), out).unwrap_or(0);
            self.inr.clear_if_needed(x, 0, Some(&mut self.d));
            return got;
        }
        if let Some(n) = self.with_asix(x, &mut |_| {}, |drv, env| drv.rx(env, out)) {
            return n;
        }
        self.with_env(x, &mut |_| {}, |drv, env| drv.rx(env, out))
    }

    pub fn diag(&mut self, x: &mut Xhci, sink: &mut dyn FnMut(&str)) {
        if self.ecm.is_some() {
            return;
        }
        if self.with_asix(x, sink, |drv, env| drv.diag(env)).is_some() {
            return;
        }
        self.with_env(x, sink, |drv, env| drv.diag(env));
    }

    /// 칩의 DMA 를 멈춘다(끄기·돌려주기 전에).
    pub fn stop(&mut self, x: &mut Xhci, sink: &mut dyn FnMut(&str)) {
        if self.ecm.is_some() {
            return;
        }
        if self.with_asix(x, sink, |drv, env| drv.stop(env)).is_some() {
            return;
        }
        self.with_env(x, sink, |drv, env| drv.stop(env));
    }

    pub fn free(self, t: &BspToken) {
        let Self { d, inr, out, .. } = self;
        d.free(t);
        inr.free(t);
        out.ring.into_mem().0.free(t);
        out.buf.free(t);
    }
}

/// 붙인 USB MIDI 장치. 받기 [`Midi::poll`], 보내기 [`Midi::send`].
pub struct Midi {
    d: Dev,
    inr: Option<InRing>,
    out: Option<OutRing>,
    enc: midi::Encoder,
    pub info: desc::MidiIf,
}

impl Midi {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    pub fn can_send(&self) -> bool {
        self.out.is_some()
    }

    /// 장치가 보낸 MIDI 를 꾸러미마다 `f(케이블, 바이트들)` 로 준다. 기다리지 않는다. 받은 꾸러미 수를 돌려준다.
    pub fn poll(&mut self, x: &mut Xhci, f: &mut dyn FnMut(u8, &[u8])) -> usize {
        let Some(inr) = self.inr.as_mut() else { return 0 };
        let mut r = [0u8; MIDI_IN_MAX];
        let got = inr.poll(x, self.d.slot, Some(&self.d.out_ctx), &mut r);
        inr.clear_if_needed(x, 0, Some(&mut self.d));
        if got { midi::parse_events(&r, f) } else { 0 }
    }

    /// MIDI 바이트 흐름(러닝 스테이터스·시스템 익스클루시브 포함)을 장치에 보낸다. 전송이 끝날 때까지 기다린다(작은 묶음 단위).
    pub fn send(&mut self, x: &mut Xhci, bytes: &[u8]) -> Result<(), Error> {
        let slot = self.d.slot;
        let out = self.out.as_mut().ok_or(Error::NoDevice)?;
        let mut pkt = [0u8; 256];
        let mut n = 0usize;
        let mut it = bytes.iter();
        loop {
            let b = it.next();
            if let Some(&b) = b
                && let Some(p) = self.enc.push(b)
            {
                pkt[n..n + 4].copy_from_slice(&p);
                n += 4;
            }
            if n > 0 && (n == pkt.len() || b.is_none()) {
                out.buf.write_bytes(0, &pkt[..n]);
                let trbs = [Trb::normal(out.buf.dev, n as u32, ctl::IOC)];
                let (c, _) = x.transfer(slot, self.d.port, out.dci, &mut out.ring, &self.d.out_ctx, &trbs)?;
                if c != code::SUCCESS {
                    return Err(Error::Transfer(c));
                }
                n = 0;
            }
            if b.is_none() {
                return Ok(());
            }
        }
    }

    pub fn free(self, t: &BspToken) {
        let Self { d, inr, out, .. } = self;
        d.free(t);
        if let Some(i) = inr {
            i.free(t);
        }
        if let Some(o) = out {
            o.ring.into_mem().0.free(t);
            o.buf.free(t);
        }
    }
}

/// 쓰기 보호 장치에 WRITE 를 보냈을 때 돌려주는 `Error::Unsupported` 의 글
pub const WRITE_PROTECTED_MSG: &str = "write protected";

/// 붙인 USB 대용량 저장장치.
pub struct Msc {
    d: Dev,
    /// 읽기 데이터(최대 MAX_IO)
    data: DmaBuf,
    bin: Option<ProducerRing<DmaTrbs>>,
    bout: Option<ProducerRing<DmaTrbs>>,
    dci_in: usize,
    dci_out: usize,
    tags: Tags,
    pub info: Option<MscBot>,
    pub blocks: u64,
    pub block_size: u32,
    /// 쓰기를 허락했는지. 기본 false — [`Msc::enable_writes`]로 **명시적으로** 켜야 WRITE 명령을 보낸다(실수로 USB 를 쓰지 않게).
    writes_enabled: bool,
    /// 복구가 안 되는 상태(장치를 뽑았거나 응답 없음) — 이후 요청은 기다리지 않고 바로 `NoDevice`
    dead: bool,
    /// 꽂힌 채 죽은 장치를 다시 잡아 본 횟수 (켜 있는 동안 [`REVIVES`] 번까지 — 되풀이해 잡지 않게)
    revived: u8,
    /// 명령이 성공하지 못한 채 이어서 한 포트 리셋 횟수 ([`PORT_RESETS`] 까지, 명령이 되면 0)
    resets: u8,
    /// 제자리 살리기가 실패한 자리 (묶음, 포트) — [`Xhci::watch_stick`] 이 빠진 것으로 알리고 다시 잡는다
    lost_at: Option<(usize, u8)>,
}

/// BOT 리셋으로도 안 될 때 그 자리에서 포트를 리셋해 다시 잡는 횟수 (명령이 하나도 안 된 채 이어서)
const PORT_RESETS: u8 = 3;

impl Msc {
    /// 쓰기를 허락한다(이 장치에 WRITE(10)·SYNCHRONIZE CACHE 를 보낼 수 있게 됨).
    pub fn enable_writes(&mut self) {
        self.writes_enabled = true;
    }

    /// 쓰기 허락을 다시 끈다.
    pub fn disable_writes(&mut self) {
        self.writes_enabled = false;
    }

    pub fn slot(&self) -> u8 {
        self.d.slot
    }
    pub fn port(&self) -> u8 {
        self.d.port
    }
    /// 허브를 거치면 그 경로 문자열(루트에 바로 붙었으면 0).
    pub fn route(&self) -> u32 {
        self.d.route
    }
    pub fn speed(&self) -> Speed {
        self.d.speed
    }
    pub fn device(&self) -> DeviceDesc {
        self.d.device
    }

    /// 자료 버퍼에서 쓰는 자리의 시작: 장치 주소가 64 KiB 경계에 오게 (그래야 [`IO_CHUNK`] 까지 TRB 하나)
    fn doff(&self) -> usize {
        ((0x1_0000 - (self.data.dev & 0xffff)) & 0xffff) as usize
    }

    /// bulk 전송 하나(64 KiB 경계에서 TRB 를 나눠 묶음으로). `dev` = 장치 주소, `len` 바이트.
    fn bulk(&mut self, x: &mut Xhci, dir_in: bool, dev: u64, len: usize) -> Result<u32, Error> {
        let mut trbs = [Trb::default(); 32];
        let mut n = 0usize;
        let (mut a, end) = (dev, dev + len as u64);
        let mps = self.info.map_or(512, |i| if dir_in { i.bulk_in.max_packet } else { i.bulk_out.max_packet });
        while a < end {
            let boundary = (a | 0xffff) + 1;
            let chunk = (boundary.min(end) - a) as u32;
            if n == trbs.len() {
                return Err(Error::Unsupported("transfer too large"));
            }
            // TD Size: 이 TRB 뒤에 남은 패킷 수 (xHCI §4.11.2.4 — 여러 TRB 묶음에서 컨트롤러가 쓴다)
            let done = (a + u64::from(chunk) - dev) as u32;
            trbs[n] = Trb::normal(a, chunk, ctl::ISP | ctl::CHAIN).with_td_size(usb_host::trb::td_size(len as u32, done, mps, done as usize == len));
            n += 1;
            a += u64::from(chunk);
        }
        if n == 0 {
            return Ok(0);
        }
        trbs[n - 1].control = (trbs[n - 1].control & !ctl::CHAIN) | ctl::IOC;
        let (slot, dci) = (self.d.slot, if dir_in { self.dci_in } else { self.dci_out });
        let ring = (if dir_in { self.bin.as_mut() } else { self.bout.as_mut() }).ok_or(Error::NoDevice)?;
        let (c, residual) = x.transfer(slot, self.d.port, dci, ring, &self.d.out_ctx, &trbs[..n])?;
        if c != code::SUCCESS && c != code::SHORT_PACKET {
            return Err(Error::Transfer(c));
        }
        Ok(residual)
    }

    /// 장치를 뽑았거나 복구가 안 돼 더는 못 쓰는 상태인가.
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// 벌크 끝점 하나 되살리기: 컨트롤러 쪽(Reset/Stop Endpoint + 읽을 자리 옮기기) → 장치 쪽 CLEAR_FEATURE(ENDPOINT_HALT).
    fn clear_ep(&mut self, x: &mut Xhci, dir_in: bool) -> bool {
        let Some(info) = self.info else { return false };
        let (dci, addr) = if dir_in { (self.dci_in, info.bulk_in.addr) } else { (self.dci_out, info.bulk_out.addr) };
        let slot = self.d.slot;
        let Some(ring) = (if dir_in { self.bin.as_mut() } else { self.bout.as_mut() }) else { return false };
        let ok = x.recover_endpoint(slot, dci, ring, Some(&self.d.out_ctx));
        let cleared = self.d.control_out(x, desc::clear_halt(addr)).is_ok();
        ok && cleared
    }

    /// BOT 리셋 복구(규격 5.3.4): Bulk-Only Mass Storage Reset → 양쪽 끝점 되살리기. 하나라도 안 되면 `false`.
    fn reset_recovery(&mut self, x: &mut Xhci) -> bool {
        let iface = self.info.map_or(0, |i| i.iface);
        if self.d.control_out(x, desc::bot_reset(iface)).is_err() {
            return false; // 리셋 요청에도 답이 없으면 뽑힌 장치 — 나머지 복구는 시간만 더 쓴다
        }
        let a = self.clear_ep(x, true);
        let b = self.clear_ep(x, false);
        a && b
    }

    /// BOT 한 번(실패하면 리셋 복구까지 하고 오류를 돌려준다). 복구가 안 되면 장치를 "죽은 것"으로 표시한다.
    fn bot(&mut self, x: &mut Xhci, cdb: &[u8], len: usize, dir_in: bool) -> Result<CswStatus, Error> {
        if self.dead {
            return Err(Error::NoDevice);
        }
        // 표시등: 읽기(28h·88h)·쓰기(2Ah·8Ah) 명령만 센다
        let rw = match cdb.first().copied().unwrap_or(0) {
            0x28 | 0x88 => 1,
            0x2A | 0x8A => 2,
            _ => 0,
        };
        if rw != 0 {
            if rw == 1 { &STICK_READS } else { &STICK_WRITES }.fetch_add(1, Ordering::Relaxed);
            STICK_NOW.store(rw, Ordering::Relaxed);
        }
        let r = self.bot_once(x, cdb, len, dir_in);
        if rw != 0 {
            STICK_NOW.store(0, Ordering::Relaxed);
        }
        // 기록(시험판이 읽음): 전송·BOT 오류(1), 장치가 명령을 실패로 답함(3). 캐시 없는 장치의 SYNCHRONIZE CACHE(35h) 실패는 보통 일
        let op = cdb.first().copied().unwrap_or(0);
        match &r {
            Err(e) if !matches!(e, Error::Unsupported(_)) => x.note_err(2, self.d.slot, usize::from(op), 1),
            Ok(s) if !matches!(s, CswStatus::Passed { .. }) && op != 0x35 => x.note_err(2, self.d.slot, usize::from(op), 3),
            _ => {}
        }
        if matches!(r, Err(Error::NoDevice)) {
            // 뽑혔다(전송 기다림에서 연결이 사라진 것을 봄): 리셋 복구·포트 리셋은 시간만 쓴다. 바로 죽은 것으로 두면 `watch_stick` 이 치운다
            self.dead = true;
            x.note_err(3, self.d.slot, usize::from(op), 6);
            return r;
        }
        if let Err(e) = &r
            && !matches!(e, Error::Unsupported(_))
            && !self.reset_recovery(x)
        {
            // BOT 리셋에도 답이 없다(제어 끝점까지 전송 오류): 리눅스 `usb_stor_port_reset` → `usb_reset_device` 처럼
            // 포트를 리셋해 같은 장치를 그 자리에서 다시 잡는다. 되면 부른 쪽(`with_retry`)이 같은 명령을 다시 한다 (2026-12-21 실기: 영상 재생 중 끊김)
            let n = self.resets.saturating_add(1);
            let again = self.resets < PORT_RESETS && {
                self.resets = PORT_RESETS; // 다시 잡는 동안(그 안의 설정 명령이 실패해도) 거듭 리셋하지 않게
                let ok = x.reset_stick(self);
                self.resets = n;
                ok
            };
            if again {
                x.note_err(3, self.d.slot, usize::from(op), 5);
            } else {
                self.dead = true;
                x.note_err(3, self.d.slot, usize::from(op), 2);
            }
        } else if matches!(r, Ok(CswStatus::Passed { .. })) {
            self.resets = 0;
        }
        r
    }

    /// 일을 하고, 전송·BOT 오류면 (복구된 뒤) 감지 데이터로 장치 상태를 치우고 다시 한다(최대 3번). 뽑힌 장치면 바로 포기.
    fn with_retry<T>(&mut self, x: &mut Xhci, mut f: impl FnMut(&mut Self, &mut Xhci) -> Result<T, Error>) -> Result<T, Error> {
        let mut last = Error::Bot;
        for _ in 0..3 {
            match f(self, x) {
                Ok(v) => return Ok(v),
                Err(e) if matches!(e, Error::Transfer(_) | Error::Timeout(_) | Error::Bot) => {
                    last = e;
                    if self.dead {
                        break;
                    }
                    let mut sense = [0u8; 18]; // UNIT ATTENTION 같은 일회성 상태를 치운다(결과는 무시)
                    let _ = self.bot_in(x, &scsi::request_sense(18), &mut sense);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// BOT 한 번: CBW → (데이터) → CSW. 규격 5.3.3: 데이터 단계가 STALL 이면 끝점을 풀고 CSW 를 읽는다. CSW 가 STALL 이면 풀고 한 번 더 읽는다.
    fn bot_once(&mut self, x: &mut Xhci, cdb: &[u8], len: usize, dir_in: bool) -> Result<CswStatus, Error> {
        let tag = self.tags.next_tag();
        let lun = 0;
        self.d.io.write_bytes(0, &bot::cbw(tag, len as u32, dir_in, lun, cdb));
        self.bulk(x, false, self.d.io.dev, 31)?;
        if len > 0 {
            match self.bulk(x, dir_in, self.data.dev + self.doff() as u64, len) {
                Err(Error::Transfer(c)) if c == code::STALL => {
                    if !self.clear_ep(x, dir_in) {
                        return Err(Error::Transfer(c));
                    }
                }
                r => {
                    r?;
                }
            }
        }
        match self.bulk(x, true, self.d.io.dev_at(IO_CSW), 13) {
            Err(Error::Transfer(c)) if c == code::STALL => {
                if !self.clear_ep(x, true) {
                    return Err(Error::Transfer(c));
                }
                self.bulk(x, true, self.d.io.dev_at(IO_CSW), 13)?;
            }
            r => {
                r?;
            }
        }
        let mut csw = [0u8; 13];
        self.d.io.read_bytes(IO_CSW, &mut csw);
        bot::parse_csw(&csw, tag).map_err(|_| Error::Bot)
    }

    fn bot_in(&mut self, x: &mut Xhci, cdb: &[u8], out: &mut [u8]) -> Result<(), Error> {
        match self.bot(x, cdb, out.len(), true)? {
            CswStatus::Passed { .. } => {
                self.data.read_bytes(self.doff(), out);
                Ok(())
            }
            _ => Err(Error::Bot),
        }
    }

    fn bot_none(&mut self, x: &mut Xhci, cdb: &[u8]) -> Result<(), Error> {
        match self.bot(x, cdb, 0, true)? {
            CswStatus::Passed { .. } => Ok(()),
            _ => Err(Error::Bot),
        }
    }

    /// `lba`부터 `blocks`개 블록을 읽어 `out`에 담는다(최대 [`MAX_IO`] 바이트).
    pub fn read(&mut self, x: &mut Xhci, lba: u64, blocks: u16, out: &mut [u8]) -> Result<(), Error> {
        self.with_retry(x, |m, x| m.read_once(x, lba, blocks, out))
    }

    fn read_once(&mut self, x: &mut Xhci, lba: u64, blocks: u16, out: &mut [u8]) -> Result<(), Error> {
        let len = usize::from(blocks) * self.block_size as usize;
        if len > MAX_IO || out.len() < len || lba > u64::from(u32::MAX) {
            return Err(Error::Unsupported("read size"));
        }
        match self.bot(x, &scsi::read10(lba as u32, blocks), len, true)? {
            CswStatus::Passed { residue: 0 } => {
                self.data.read_bytes(self.doff(), &mut out[..len]);
                Ok(())
            }
            _ => Err(Error::Bot),
        }
    }

    /// `src`(블록 크기의 배수, 최대 [`MAX_IO`])를 `lba`부터 쓴다. [`Msc::enable_writes`] 전에는 거절한다.
    /// 장치 캐시에만 있을 수 있으므로 순서가 중요하면 [`Msc::flush`]를 부른다.
    pub fn write(&mut self, x: &mut Xhci, lba: u64, src: &[u8]) -> Result<(), Error> {
        self.with_retry(x, |m, x| m.write_once(x, lba, src))
    }

    fn write_once(&mut self, x: &mut Xhci, lba: u64, src: &[u8]) -> Result<(), Error> {
        if !self.writes_enabled {
            return Err(Error::Unsupported("writes not enabled"));
        }
        let bs = self.block_size as usize;
        if bs == 0 || src.is_empty() || !src.len().is_multiple_of(bs) || src.len() > MAX_IO || lba > u64::from(u32::MAX) {
            return Err(Error::Unsupported("write size"));
        }
        let blocks = (src.len() / bs) as u16;
        self.data.write_bytes(self.doff(), src);
        match self.bot(x, &scsi::write10(lba as u32, blocks), src.len(), false)? {
            CswStatus::Passed { residue: 0 } => Ok(()),
            CswStatus::Failed { .. } => {
                // 감지 키 7(DATA PROTECT) = 쓰기 보호 장치. 다시 해 봐야 소용없으므로 재시도하지 않는 오류로 돌려, 위에서 "쓰기 보호"로 알릴 수 있게 한다
                let mut sense = [0u8; 18];
                if self.bot_in(x, &scsi::request_sense(18), &mut sense).is_ok() && scsi::parse_sense(&sense).is_some_and(|(key, ..)| key == 7) {
                    return Err(Error::Unsupported(WRITE_PROTECTED_MSG));
                }
                Err(Error::Bot)
            }
            _ => Err(Error::Bot),
        }
    }

    /// 장치 캐시의 쓰기를 매체에 확정한다(SYNCHRONIZE CACHE). 이 명령을 모르는 장치(캐시 없음)는 "성공"으로 본다.
    pub fn flush(&mut self, x: &mut Xhci) -> Result<(), Error> {
        self.with_retry(x, |m, x| m.flush_once(x))
    }

    fn flush_once(&mut self, x: &mut Xhci) -> Result<(), Error> {
        if !self.writes_enabled {
            return Err(Error::Unsupported("writes not enabled"));
        }
        match self.bot(x, &scsi::synchronize_cache10(), 0, true)? {
            CswStatus::Passed { .. } => Ok(()),
            CswStatus::Failed { .. } => {
                let mut sense = [0u8; 18];
                self.bot_in(x, &scsi::request_sense(18), &mut sense)?;
                // 감지 키 5(ILLEGAL REQUEST) = 이 명령을 모름 → 캐시가 없는 장치
                if scsi::parse_sense(&sense).is_some_and(|(key, ..)| key == 5) { Ok(()) } else { Err(Error::Bot) }
            }
            CswStatus::PhaseError => Err(Error::Bot),
        }
    }

    /// 마지막으로 읽은 데이터 앞 `len`바이트의 확인값(FNV-1a 64) — 복사 없이 맞는지 볼 때.
    pub fn data_checksum(&self, len: usize) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut b = [0u8; 256];
        let mut off = 0;
        while off < len.min(MAX_IO) {
            let n = (len - off).min(b.len());
            self.data.read_bytes(self.doff() + off, &mut b[..n]);
            for &x in &b[..n] {
                h = (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
            }
            off += n;
        }
        h
    }

    /// 데이터를 복사하지 않고 읽기만(시간 재기용).
    pub fn read_only(&mut self, x: &mut Xhci, lba: u64, blocks: u16) -> Result<(), Error> {
        self.with_retry(x, |m, x| m.read_only_once(x, lba, blocks))
    }

    fn read_only_once(&mut self, x: &mut Xhci, lba: u64, blocks: u16) -> Result<(), Error> {
        let len = usize::from(blocks) * self.block_size as usize;
        if len > MAX_IO || lba > u64::from(u32::MAX) {
            return Err(Error::Unsupported("read size"));
        }
        match self.bot(x, &scsi::read10(lba as u32, blocks), len, true)? {
            CswStatus::Passed { residue: 0 } => Ok(()),
            _ => Err(Error::Bot),
        }
    }

    /// 버퍼를 돌려준다(컨트롤러를 멈추기 전·후 어느 쪽이든, 장치가 더 쓰지 않을 때).
    pub fn free(self, t: &BspToken) {
        let Self { d, data, bin, bout, .. } = self;
        d.free(t);
        data.free(t);
        if let Some(r) = bin {
            r.into_mem().0.free(t);
        }
        if let Some(r) = bout {
            r.into_mem().0.free(t);
        }
    }
}

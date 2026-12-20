// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 무선 블록(WIFI 종류의 USB 변형)의 약속(함수표). `DRV\WIFI\MT7610U\` 처럼 WIFI 폴더에 놓이지만 PCIe 무선 표([`crate::DrvApi`])와는 **다른 표**다
//! (80 바이트 머리는 같고, 그 뒤 첫 칸 `variant` 가 [`VARIANT_USB_WIFI`] 이면 이 표). 마스터님 결정 2026-12-19 ("약속에 더해").
//!
//! 옛 X86MSX 와의 사이 (새 표를 더해도 아무것도 안 깨지게):
//! - 옛 호스트는 WIFI 표의 80 바이트 자리부터 함수 21 칸이 이미지 안 주소인지, 크기가 `DrvApi` 와 같은지 본다 — 이 표는 그 자리에 작은 수(`variant`)가 있고
//!   크기도 달라서 **"size"·"fn" 으로 깨끗이 거절**된다 (같은 부팅에서 다른 후보·붙박이로). 장치 번호도 USB 것이라 PCI 장치와 맞지 않는다.
//! - 새 블록은 `open` 에서 호스트 표의 표지·판·크기를 보고, 모자라면 음수를 돌려주고 아무것도 안 한다.
//! - 이미 있는 표·자리(`DrvApi`·`HostApi`·`usbsound` …)는 하나도 바꾸지 않았다 — 이 파일만 더했다.
//!
//! 나누는 선 (USB 오디오와 같은 생각, 마스터님 규칙: MSX·소리는 USB 를 기다리지 않는다):
//! - 블록 = 칩 이야기 전부 (레지스터 차례·펌웨어·MCU·MAC/BBP/RF 표·802.11 프레임). 켜기는 `begin` 뒤 `poll` 걸음으로만 — `start`(막고 켜기)는 쓰지 않는다.
//! - 호스트 = USB 길만: 제조사 제어 요청, 논리 끝점의 벌크 OUT, 걸어 둔 벌크 IN 에서 꾸러미 하나 꺼내기(기다리지 않음). 모두 **IO 코어**에서,
//!   부를 때마다 **예산**(제어 요청 수·벌크 수·벽시계) 안에서만 대신 보내 준다. 예산을 넘으면 [`USB_BUDGET`] 을 돌려준다.
//!
//! v1 자리는 영원히 바꾸지 않는다 (아래 `const _` 검사). 늘릴 때는 뒤의 `reserved` 를 헐어 쓴다.

use crate::{ApC, Ctx, DrvFiles, KeyC, PciId};

/// 머리 80 바이트 바로 뒤 첫 칸의 값 — 이 표가 USB 무선 변형임을 알린다 ("UFIW")
pub const VARIANT_USB_WIFI: u32 = u32::from_le_bytes(*b"UFIW");
/// 함수 칸이 시작하는 바이트 자리 (머리 80 + `variant`·빈칸 8)
pub const USB_WIFI_FN_OFF: usize = 88;
/// v1 함수 칸 수 (`open` … `link_note`, PCIe 무선 표와 같은 21 칸·같은 차례)
pub const USB_WIFI_FNS: usize = 21;

/// 반환(음수): 예산(횟수·시간)을 넘김
pub const USB_BUDGET: i32 = -1;
/// 반환(음수): 허락하지 않은 요청 (제조사 요청 0x40·0xC0 만 허락)
pub const USB_FORBIDDEN: i32 = -2;
/// 반환(음수): 장치가 없음 (빠짐·IO 코어 밖에서 부름)
pub const USB_NO_DEVICE: i32 = -3;
/// 반환(음수): 장치 오류 — `USB_DEV_BASE - 완료 코드` (예 STALL 6 → -0x106, 시간 초과 0xFF → -0x1FF)
pub const USB_DEV_BASE: i32 = -0x100;

/// 한 번 부를 때(블록 함수 하나)마다 새로 매기는 예산
pub const MAX_CTL: u32 = 64;
pub const MAX_BULK: u32 = 16;
/// 한 번 부를 때의 벽시계 한도 (ms)
pub const MAX_WALL_MS: u32 = 60;
/// 제어 요청 하나의 시간 한도 (ms)
pub const CTL_TIMEOUT_MS: u32 = 100;
/// 벌크 OUT 하나의 시간 한도 (ms)
pub const BULK_TIMEOUT_MS: u32 = 100;
/// 제어 요청 자료 최대 바이트 (MCU IVB 64, 레지스터 4)
pub const MAX_CTL_LEN: usize = 64;
/// 벌크 OUT 최대 바이트 (펌웨어 조각 14.6 KB)
pub const MAX_BULK_LEN: usize = 16384;
/// 짧은 기다림 최대 (µs)
pub const MAX_DELAY_US: u32 = 100;

/// 논리 보내기 끝점: 0 = MCU 명령·펌웨어, 1..4 = BE·BK·VI·VO, 5 = HCCA (서술자의 보내기 끝점 차례)
pub const EP_OUT_CMD: u32 = 0;
pub const EP_OUT_AC_BE: u32 = 1;
/// 논리 받기 끝점: 0 = 받은 프레임, 1 = MCU 응답
pub const EP_IN_RX: u32 = 0;
pub const EP_IN_CMD_RESP: u32 = 1;

/// 호스트가 블록에게 주는 것 (v1)
#[repr(C)]
pub struct UsbWifiHost {
    /// [`crate::HOST_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<UsbWifiHost>()`
    pub size: u32,
    pub _pad: u32,
    pub ctx: Ctx,
    /// 제조사 제어 요청 하나 (방향 = `req_type` 비트 7). ≥ 0 = 옮긴 바이트, 음수 = `USB_*`
    pub ctl: extern "efiapi" fn(ctx: Ctx, req_type: u8, req: u8, value: u16, index: u16, buf: *mut u8, len: u16, timeout_ms: u32) -> i32,
    /// 논리 보내기 끝점 `ep` 로 벌크 OUT 하나 (끝날 때까지, 한도 [`BULK_TIMEOUT_MS`]). 0 = 됨, 음수 = `USB_*`
    pub bulk_out: extern "efiapi" fn(ctx: Ctx, ep: u32, p: *const u8, len: usize, timeout_ms: u32) -> i32,
    /// 논리 받기 끝점 `ep` 에 와 있는 꾸러미 하나 → 바이트 수 (0 = 아직 없음, 기다리지 않음), 음수 = `USB_*`
    pub bulk_in: extern "efiapi" fn(ctx: Ctx, ep: u32, out: *mut u8, cap: usize) -> i64,
    /// 단조 증가 ms 시계
    pub ms: extern "efiapi" fn(ctx: Ctx) -> u32,
    /// 짧은 기다림 (≤ [`MAX_DELAY_US`], 넘으면 잘림)
    pub delay_us: extern "efiapi" fn(ctx: Ctx, us: u32),
    /// 기록 한 줄 (제품판은 버린다)
    pub log: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// 패닉 알림 (돌아온 뒤 블록은 멈춘다)
    pub fatal: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    pub reserved: [usize; 16],
}

/// USB 무선 블록이 호스트에게 주는 함수 표 (v1). 머리 80 바이트는 [`crate::DrvApi`] 와 같다 (`bar`·`dma_bytes` 0, `ids` = USB `vid:pid`).
/// 함수 21 칸의 뜻은 [`crate::DrvApi`] 와 같다 — 다른 것은 `open` 이 [`UsbWifiHost`] 를 받는 것과 `start` 를 쓰지 않는 것(늘 `DEV_FAILED`).
#[repr(C)]
pub struct UsbWifiApi {
    pub magic: u32,
    pub abi_version: u32,
    pub size: u32,
    /// [`crate::CLASS_WIFI`]
    pub class: u32,
    pub drv_version: u32,
    pub _pad: u32,
    pub name: *const u8,
    pub name_len: usize,
    pub ids: *const PciId,
    pub ids_len: usize,
    pub bar: u32,
    pub dma_below_4g: u32,
    pub bar_uc_bytes: u64,
    pub dma_bytes: u64,
    /// [`VARIANT_USB_WIFI`]
    pub variant: u32,
    pub _vpad: u32,
    pub open: extern "efiapi" fn(host: *const UsbWifiHost, files: *const DrvFiles) -> i32,
    pub set_opt: extern "efiapi" fn(id: u32, val: u32) -> u32,
    pub begin: extern "efiapi" fn(),
    pub start: extern "efiapi" fn() -> u64,
    pub power_off: extern "efiapi" fn(),
    pub poll: extern "efiapi" fn(now: u32),
    pub state: extern "efiapi" fn() -> u64,
    pub mac: extern "efiapi" fn(out: *mut u8),
    pub scan_start: extern "efiapi" fn() -> u32,
    pub scanning: extern "efiapi" fn() -> u32,
    pub ap_count: extern "efiapi" fn() -> u32,
    pub ap_get: extern "efiapi" fn(i: u32, out: *mut ApC) -> u32,
    pub assoc_start: extern "efiapi" fn(ap: *const ApC, ssid: *const u8, len: usize) -> u32,
    pub assoc_state: extern "efiapi" fn() -> u64,
    pub install_key: extern "efiapi" fn(k: *const KeyC) -> u32,
    pub port_open: extern "efiapi" fn(open: u32),
    pub disassoc: extern "efiapi" fn(),
    pub tx_eth: extern "efiapi" fn(p: *const u8, len: usize) -> u32,
    pub rx_eth: extern "efiapi" fn(p: *mut u8, cap: usize) -> usize,
    pub link_lost: extern "efiapi" fn() -> u32,
    pub link_note: extern "efiapi" fn(st: u64, ap: *const ApC),
    pub reserved: [usize; 16],
}

// ---------------------------------------------------------------- 호스트 쪽 손잡이 (io-usb 가 구현하고 drvmgr 가 블록에 잇는다)
/// 블록에게 주는 USB 길 (호스트 쪽 실제 EP0·벌크 링). 모두 IO 코어에서만
pub trait UsbWifiIo {
    /// 제어 요청 하나 → ≥ 0 옮긴 바이트, 음수 = [`USB_DEV_BASE`] − 완료 코드
    fn ctl(&mut self, req_type: u8, req: u8, value: u16, index: u16, buf: &mut [u8], timeout_ms: u32) -> i32;
    /// 벌크 OUT 하나 → 0 = 됨, 음수
    fn bulk_out(&mut self, ep: u32, data: &[u8], timeout_ms: u32) -> i32;
    /// 와 있는 벌크 IN 꾸러미 하나 → 바이트 (0 = 없음), 음수
    fn bulk_in(&mut self, ep: u32, buf: &mut [u8]) -> i64;
    fn ms(&mut self) -> u32;
    fn delay_us(&mut self, us: u32);
}

// ---------------------------------------------------------------- v1 자리 못 박기 (바뀌면 빌드가 멈춘다)
const _: () = {
    assert!(core::mem::offset_of!(UsbWifiHost, ctx) == 16);
    assert!(core::mem::offset_of!(UsbWifiHost, ctl) == 24);
    assert!(core::mem::offset_of!(UsbWifiHost, fatal) == 24 + 8 * 6);
    assert!(core::mem::size_of::<UsbWifiHost>() == 24 + 8 * 7 + 8 * 16);
    assert!(core::mem::offset_of!(UsbWifiApi, class) == 12);
    assert!(core::mem::offset_of!(UsbWifiApi, name) == 24);
    assert!(core::mem::offset_of!(UsbWifiApi, bar) == 56);
    assert!(core::mem::offset_of!(UsbWifiApi, dma_bytes) == 72);
    assert!(core::mem::offset_of!(UsbWifiApi, variant) == crate::V1_FN_OFF);
    assert!(core::mem::offset_of!(UsbWifiApi, open) == USB_WIFI_FN_OFF);
    assert!(core::mem::offset_of!(UsbWifiApi, link_note) == USB_WIFI_FN_OFF + 8 * (USB_WIFI_FNS - 1));
    assert!(core::mem::size_of::<UsbWifiApi>() == USB_WIFI_FN_OFF + 8 * USB_WIFI_FNS + 8 * 16);
};


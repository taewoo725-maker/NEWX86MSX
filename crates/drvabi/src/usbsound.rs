// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 오디오 블록(SOUND 종류의 USB 변형)의 약속(함수표). `DRV\SOUND\USBAUDIO\` 처럼 SOUND 폴더에 놓이지만 HDA 코덱 블록([`crate::sound::SoundApi`])과는 **다른 표**다
//! (80 바이트 머리는 같고, 그 뒤 첫 칸 `variant` 가 [`VARIANT_USB_AUDIO`] 이면 이 표).
//!
//! 나누는 선 (마스터님 규칙: 소리는 끊기거나 밀리면 안 된다 — 등시성 박자는 호스트가 쥔다):
//! - 블록이 하는 일 = **준비만**: 설정 서술자 해석, 대체 설정·표본율 고르기, UAC2 클록 협상(RANGE), 시작 순서(SET_INTERFACE·표본율), 멈춤, 음 끄기.
//!   결과는 [`UsbSoundPlan`] (끝점 계획) 한 칸으로 돌려준다.
//! - 호스트가 쥐는 것 = 등시성 일정(TD·도어벨·피드백 속도 맞춤)·패킷 만들기·재샘플링·링·IO 코어 루프·끝점 되살리기. 블록은 이 길에 손댈 방법이 없다.
//! - 블록이 쓸 수 있는 호스트 함수는 제어 전송 하나(`ctl`)와 시계·기록뿐이다. `ctl` 은 호스트가 **허락한 요청만**(오디오 클래스 요청·SET_INTERFACE)
//!   **횟수·시간 예산** 안에서 대신 보내 준다.
//! - 블록 함수는 `plan`(부팅 열거, 메인 코어)·`start`·`stop`·`mute`(소리 시작·끝·음 끄기 때 IO 코어, 소리가 나는 동안의 패킷 만들기가 아님)에서만 불린다.
//!   IO 코어에서 불릴 때는 펌웨어를 부르지 않는다 (UEFI 변수·감시 타이머는 `plan` 둘레의 부팅 때만).
//!
//! v1 자리는 영원히 바꾸지 않는다 (아래 `const _` 검사). 늘릴 때는 뒤의 `reserved` 를 헐어 쓴다.

use crate::sound::BlockResult;
use crate::{Ctx, DrvFiles, PciId};

/// 머리 80 바이트 바로 뒤 첫 칸의 값 — 이 표가 USB 오디오 변형임을 알린다 (HDA 소리 표에는 이 자리에 함수 주소가 있다)
pub const VARIANT_USB_AUDIO: u32 = 0x5553_4241; // "ABSU"
/// 함수 칸이 시작하는 바이트 자리 (머리 80 + `variant`·빈칸 8)
pub const USB_SOUND_FN_OFF: usize = 88;
/// v1 함수 칸 수 (`open`·`plan`·`start`·`stop`·`mute`)
pub const USB_SOUND_FNS: usize = 5;

/// `plan` 반환: 계획을 썼다
pub const PLAN_OK: i32 = 0;
/// `plan` 반환: 내 장치가 아니다 (재생 PCM 스트림이 없음 등) — 호스트는 내장 해석으로 간다
pub const PLAN_NOT_MINE: i32 = 1;
/// `plan` 반환(음수): 협상 실패·예산 넘김 — 호스트는 같은 부팅에서 내장 해석으로 간다
pub const PLAN_FAILED: i32 = -1;

/// `ctl` 반환(음수): 예산(횟수·시간)을 넘김
pub const CTL_BUDGET: i32 = -1;
/// `ctl` 반환(음수): 허락하지 않은 요청 (오디오 클래스 요청·SET_INTERFACE 만 허락)
pub const CTL_FORBIDDEN: i32 = -2;
/// `ctl` 반환(음수): 장치 오류 — `CTL_DEV_BASE - 완료 코드` (예 STALL 6 → -0x106, 시간 초과 0xFF → -0x1FF)
pub const CTL_DEV_BASE: i32 = -0x100;

/// 한 번 부를 때(`plan`·`start`·`stop`·`mute`)마다 새로 매기는 예산
pub const MAX_CTL: u32 = 24;
/// 한 번 부를 때의 벽시계 한도 (ms)
pub const MAX_WALL_MS: u32 = 600;
/// 제어 전송 하나의 시간 한도 (ms)
pub const CTL_TIMEOUT_MS: u32 = 100;
/// 제어 전송 데이터 최대 바이트 (UAC2 RANGE 최대 8 범위 = 98)
pub const MAX_CTL_LEN: usize = 128;

/// 설정 서술자 최대 길이 (호스트 `Dev.cfg` 크기)
pub const MAX_CFG: usize = 512;

/// 플랜의 `flags` 비트
pub const F_EXACT: u8 = 1;
/// UAC1 끝점 표본율 SET_CUR 를 받는다 (EP_GENERAL D0)
pub const F_SR_CONTROL: u8 = 2;
/// UAC2 클록 표본율을 호스트가 바꿀 수 있다
pub const F_CLOCK_PROG: u8 = 4;
/// MaxPacketsOnly (표시만)
pub const F_MAX_PACKETS_ONLY: u8 = 8;

/// 붙은 USB 장치 정보 (호스트가 `plan` 에 준다)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsbDevInfo {
    pub vid: u16,
    pub pid: u16,
    pub bcd_usb: u16,
    /// xHCI 속도 번호 (1 = 전속, 2 = 저속, 3 = 고속, 4 = 초고속)
    pub speed: u8,
    pub _pad: u8,
    pub reserved: [u32; 4],
}

/// 끝점 계획 — 블록이 `plan` 으로 채우고, 호스트가 등시성 일정(TD·피드백)을 짜는 데 그대로 쓴다. `start`·`stop`·`mute` 에 다시 돌려준다.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsbSoundPlan {
    /// 1 = UAC1, 2 = UAC2
    pub version: u8,
    /// SET_CONFIGURATION 값 (호스트가 이미 보냈다)
    pub config_value: u8,
    /// AudioControl 인터페이스 번호
    pub ac_iface: u8,
    /// AudioStreaming 인터페이스·대체 설정
    pub iface: u8,
    pub alt: u8,
    /// 등시성 OUT 끝점 주소
    pub ep: u8,
    /// 동기 방식 (1 비동기, 2 적응, 3 동기)
    pub sync: u8,
    /// `F_*` 비트
    pub flags: u8,
    pub max_packet: u16,
    /// 버스트 수 − 1
    pub burst: u8,
    pub mult: u8,
    pub interval: u8,
    /// 피드백 IN 끝점 주소 (0 = 없음)
    pub fb_ep: u8,
    pub fb_interval: u8,
    pub fb_refresh: u8,
    pub fb_max_packet: u16,
    pub _p0: u16,
    /// 장치 쪽 PCM: 표본율(Hz)·채널·표본 칸 바이트·실제 비트
    pub rate: u32,
    pub channels: u8,
    pub subslot: u8,
    pub bits: u8,
    pub _p1: u8,
    /// UAC2 클록 원천 번호 (0 = 없음)
    pub clock: u8,
    /// UAC2 클록 선택기 번호 (0 = 없음)·고를 핀
    pub selector: u8,
    pub selector_pin: u8,
    /// 음 끄기 기능 단위 번호 (0 = 없음)
    pub mute_unit: u8,
    /// 음 끄기 채널 비트 (0 = 마스터, 1·2 = 왼쪽·오른쪽)
    pub mute_bits: u16,
    pub _p2: u16,
    /// 호스트가 쓰는 칸 (블록은 건드리지 않는다 — 어느 블록의 계획인지)
    pub host_tag: u32,
    pub reserved: [u32; 7],
}

/// 호스트가 블록에게 주는 것 (v1)
#[repr(C)]
pub struct UsbSoundHost {
    /// [`crate::HOST_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<UsbSoundHost>()`
    pub size: u32,
    pub _pad: u32,
    pub ctx: Ctx,
    /// 제어 전송 하나 (방향은 `req_type` 비트 7: 1 = 읽기). 돌려주는 값 ≥ 0 = 옮긴 바이트, 음수 = [`CTL_BUDGET`]·[`CTL_FORBIDDEN`]·[`CTL_DEV_BASE`] − 코드
    pub ctl: extern "efiapi" fn(ctx: Ctx, req_type: u8, req: u8, value: u16, index: u16, buf: *mut u8, len: u16, timeout_ms: u32) -> i32,
    /// 단조 증가 ms 시계 (호스트 실제 시계)
    pub ms: extern "efiapi" fn(ctx: Ctx) -> u32,
    /// 기록 한 줄 (제품판은 버린다)
    pub log: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// 패닉 알림 (돌아온 뒤 블록은 멈춘다)
    pub fatal: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    pub reserved: [usize; 16],
}

/// USB 오디오 블록이 호스트에게 주는 함수 표 (v1). 머리 80 바이트는 [`crate::DrvApi`] 와 같다 (`bar`·`dma_bytes` 0).
/// `ids` 는 USB `vid:pid` 목록 (비어 있으면 BLOCK.INI 의 `USBCLASS:01/02` 같은 분류만으로 맡는다).
#[repr(C)]
pub struct UsbSoundApi {
    pub magic: u32,
    pub abi_version: u32,
    pub size: u32,
    /// [`crate::CLASS_SOUND`]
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
    /// [`VARIANT_USB_AUDIO`]
    pub variant: u32,
    pub _vpad: u32,
    /// 호스트 표·자료 파일을 받아 둔다 (0 = 됨, 음수 = 못 함). 장치는 아직 안 만진다.
    pub open: extern "efiapi" fn(host: *const UsbSoundHost, files: *const DrvFiles) -> i32,
    /// 설정 서술자(`cfg`, `cfg_len` 바이트)를 읽고 협상해 `out` 에 끝점 계획을 쓴다 → [`PLAN_OK`]·[`PLAN_NOT_MINE`]·[`PLAN_FAILED`]
    pub plan: extern "efiapi" fn(dev: *const UsbDevInfo, cfg: *const u8, cfg_len: usize, out: *mut UsbSoundPlan) -> i32,
    /// 스트림 시작 직전의 장치 준비 (클록·SET_INTERFACE·표본율) → 장치가 실제로 쓰는 표본율 (≥ 1), 음수 = 실패
    pub start: extern "efiapi" fn(plan: *const UsbSoundPlan) -> i64,
    /// 스트림을 멈춘 뒤 대체 설정 0 (대역폭 돌려줌) → 0 = 됨
    pub stop: extern "efiapi" fn(plan: *const UsbSoundPlan) -> i32,
    /// 음 끄기·켜기 (`on` 0/1) → 1 = 장치가 맡음, 0 = 장치에 방법이 없음(호스트가 0 을 보낸다)
    pub mute: extern "efiapi" fn(plan: *const UsbSoundPlan, on: u32) -> i32,
    pub reserved: [usize; 16],
}

// ---------------------------------------------------------------- 호스트 쪽 손잡이 (io-usb 가 부르고 drvmgr 가 구현)
/// 블록에게 주는 제어 전송 길 (호스트 쪽 실제 EP0)
pub trait UsbCtl {
    /// 제어 전송 하나 → ≥ 0 옮긴 바이트, 음수 = [`CTL_DEV_BASE`] − 완료 코드
    fn ctl(&mut self, req_type: u8, req: u8, value: u16, index: u16, buf: &mut [u8], timeout_ms: u32) -> i32;
    fn ms(&mut self) -> u32;
}

/// USB 오디오 블록 묶음 (호스트가 `io-usb` 에 거는 갈고리). 모든 오류는 [`BlockResult::Failed`]·`None`·`false` 로만 돌려준다 — 부른 쪽이 같은 부팅에서 내장 해석으로 돌아간다.
pub trait UsbSoundHook: Sync {
    /// 장치 하나의 협상. `Done` 이면 `out` 에 계획. `NotMine`(내 `Ids=` 가 아니거나 블록이 아니라고 함)·`Failed` 면 내장 해석
    fn plan(&self, dev: &UsbDevInfo, cfg: &[u8], io: &mut dyn UsbCtl, out: &mut UsbSoundPlan) -> BlockResult;
    /// 시작 준비 → 장치 표본율. `None` = 실패 (호스트가 내장 시작 순서를 대신 한다)
    fn start(&self, plan: &UsbSoundPlan, io: &mut dyn UsbCtl) -> Option<u32>;
    fn stop(&self, plan: &UsbSoundPlan, io: &mut dyn UsbCtl) -> bool;
    /// `Some(true)` = 장치가 맡음, `Some(false)` = 방법 없음, `None` = 블록 실패(내장으로)
    fn mute(&self, plan: &UsbSoundPlan, on: bool, io: &mut dyn UsbCtl) -> Option<bool>;
    /// 호스트가 블록의 계획을 검사에서 거부했다 (세어 두기만 — 기본은 아무것도 안 함)
    fn refused(&self) {}
}

// ---------------------------------------------------------------- v1 자리 못 박기 (바뀌면 빌드가 멈춘다)
const _: () = {
    assert!(core::mem::size_of::<UsbDevInfo>() == 24);
    assert!(core::mem::size_of::<UsbSoundPlan>() == 68);
    assert!(core::mem::offset_of!(UsbSoundPlan, max_packet) == 8);
    assert!(core::mem::offset_of!(UsbSoundPlan, rate) == 20);
    assert!(core::mem::offset_of!(UsbSoundPlan, clock) == 28);
    assert!(core::mem::offset_of!(UsbSoundPlan, host_tag) == 36);
    assert!(core::mem::offset_of!(UsbSoundHost, ctx) == 16);
    assert!(core::mem::offset_of!(UsbSoundHost, ctl) == 24);
    assert!(core::mem::size_of::<UsbSoundHost>() == 24 + 8 * 4 + 8 * 16);
    assert!(core::mem::offset_of!(UsbSoundApi, class) == 12);
    assert!(core::mem::offset_of!(UsbSoundApi, name) == 24);
    assert!(core::mem::offset_of!(UsbSoundApi, bar) == 56);
    assert!(core::mem::offset_of!(UsbSoundApi, dma_bytes) == 72);
    assert!(core::mem::offset_of!(UsbSoundApi, variant) == crate::V1_FN_OFF);
    assert!(core::mem::offset_of!(UsbSoundApi, open) == USB_SOUND_FN_OFF);
    assert!(core::mem::offset_of!(UsbSoundApi, mute) == USB_SOUND_FN_OFF + 8 * (USB_SOUND_FNS - 1));
    assert!(core::mem::size_of::<UsbSoundApi>() == USB_SOUND_FN_OFF + 8 * USB_SOUND_FNS + 8 * 16);
};


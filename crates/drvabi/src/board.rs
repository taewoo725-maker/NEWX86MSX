// made in Kim.T.W. 수정일 : 2026-12-19
//! 기종 특수 처리 블록(BOARD, 종류 번호 5)의 약속(함수표). 이 종류를 맡은 일꾼만 이 파일을 고친다 (2026-12-18 나눔).
//!
//! BOARD 블록 = "이 PC(제조사·모델) 때문에 다르게 해야 하는 일"을 한 파일에 담은 것 (LG·Lenovo 직접 끄기, 그램 열 막기, Lenovo EC 무선 스위치 …).
//! - 표 머리는 다른 종류와 같은 80 바이트 ([`crate::DrvApi`] 앞부분), 표 전체 크기도 `DrvApi` 와 같다 (그래서 공통 적재기가 그대로 받는다).
//! - 블록이 불리는 때는 **부팅(고르기·`probe`)**, **끝내기(`power_off`)**, **1 초마다 열 확인(`thermal_poll`, 메인 코어)**, **무선 켜기(`wifi_switch`, 부팅)** 뿐이다.
//!   프레임 고리·모든 코어의 쉬는 길(`cap_apply`)·소리 길에서는 절대 부르지 않는다. 모든 함수는 곧 돌아온다(기다림은 한도가 있다).
//! - 하드웨어는 [`crate::HostApi`] 의 `ms`·`delay_us`·`log` 와, 아래 포트·MMIO 칸([`SLOT_IN8`] …, `HostApi::reserved` 앞 8 칸)으로만 만진다.
//!   칸이 0 이면 호스트가 그 일을 허락하지 않은 것 → 블록은 0 을 읽은 것으로 보고 일을 멈춘다(돌려주는 값 음수).
//! - 블록이 실패(음수)·이상한 값을 주면 호스트는 지금의 내장 처리로 간다 (블록이 없는 PC 와 같음).

use core::ffi::c_void;

use crate::{DrvFiles, HostApi};

/// 호스트 표 `reserved` 칸 번호: 포트·MMIO. 값은 `extern "efiapi"` 함수 주소 (0 = 없음)
pub const SLOT_IN8: usize = 0;
pub const SLOT_IN16: usize = 1;
pub const SLOT_IN32: usize = 2;
pub const SLOT_OUT8: usize = 3;
pub const SLOT_OUT16: usize = 4;
pub const SLOT_OUT32: usize = 5;
pub const SLOT_MMIO_R32: usize = 6;
pub const SLOT_MMIO_W32: usize = 7;
/// 포트·MMIO 칸 수
pub const SLOTS: usize = 8;

/// 포트 읽기: `(ctx, 포트) -> 값`
pub type PortIn8 = extern "efiapi" fn(ctx: *mut c_void, port: u16) -> u8;
pub type PortIn16 = extern "efiapi" fn(ctx: *mut c_void, port: u16) -> u16;
pub type PortIn32 = extern "efiapi" fn(ctx: *mut c_void, port: u16) -> u32;
/// 포트 쓰기: `(ctx, 포트, 값)`
pub type PortOut8 = extern "efiapi" fn(ctx: *mut c_void, port: u16, v: u8);
pub type PortOut16 = extern "efiapi" fn(ctx: *mut c_void, port: u16, v: u16);
pub type PortOut32 = extern "efiapi" fn(ctx: *mut c_void, port: u16, v: u32);
/// 물리 주소 MMIO 32 비트 읽기·쓰기 (호스트가 허락한 주소 범위만 — 아니면 0 읽기·쓰기 버림)
pub type MmioR32 = extern "efiapi" fn(ctx: *mut c_void, addr: u64) -> u32;
pub type MmioW32 = extern "efiapi" fn(ctx: *mut c_void, addr: u64, v: u32);

/// 호스트가 부팅 때 모아 블록에 주는 PC 사실 (블록은 SMBIOS·PCI 를 직접 읽지 않는다). 글은 0 으로 끝난다.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardFacts {
    /// `size_of::<BoardFacts>()`
    pub size: u32,
    pub _pad: u32,
    /// 호스트 브리지 00:00.0 의 PCI 0x2C (아래 16 비트 = 하위 회사, 위 16 = 하위 장치). 없으면 0
    pub sub_host: u32,
    /// 소리 장치 00:1F.3 의 PCI 0x2C. 없으면 0
    pub sub_audio: u32,
    /// 무선랜 장치의 PCI 0x2C. 없으면 0 (예: Lenovo 모듈 0x0901_17AA)
    pub sub_wifi: u32,
    /// 첫 그래픽 장치 vid | did << 16
    pub gpu: u32,
    /// 1 인텔, 2 AMD, 0 그 밖
    pub cpu_vendor: u32,
    /// family << 16 | model << 8 | stepping
    pub cpu_fms: u32,
    /// SMBIOS 형식 1 제조사 (예 "LG Electronics", "LENOVO")
    pub smbios_vendor: [u8; 32],
    /// SMBIOS 형식 1 제품 이름 (예 "16Z90S-GA5VK", "82DQ")
    pub smbios_product: [u8; 48],
    /// SMBIOS 형식 1 버전 (예 "Lenovo V14-ARE")
    pub smbios_version: [u8; 48],
    /// SMBIOS 형식 2 보드 제품
    pub smbios_board: [u8; 32],
    pub uuid: [u8; 16],
    pub _rsv: [u64; 4],
}

impl BoardFacts {
    pub const EMPTY: BoardFacts = BoardFacts {
        size: core::mem::size_of::<BoardFacts>() as u32,
        _pad: 0,
        sub_host: 0,
        sub_audio: 0,
        sub_wifi: 0,
        gpu: 0,
        cpu_vendor: 0,
        cpu_fms: 0,
        smbios_vendor: [0; 32],
        smbios_product: [0; 48],
        smbios_version: [0; 48],
        smbios_board: [0; 32],
        uuid: [0; 16],
        _rsv: [0; 4],
    };
}

/// 글 칸(0 으로 끝) 의 내용 바이트
pub fn cstr(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// 끄기 방식 `off_mode`: 0 = 코어 기본(펌웨어 끄기, 내장 표가 따로 정함), 1 = 직접 S5 + 깨우기 신호 지우기, 2 = 직접 S5 만
pub const OFF_DEFAULT: u32 = 0;
pub const OFF_DIRECT_CLEAR: u32 = 1;
pub const OFF_DIRECT_ONLY: u32 = 2;

/// `BoardPlan::flags` 비트: 이 블록이 `thermal_poll` 을 한다
pub const PLAN_THERMAL: u32 = 1;
/// `BoardPlan::flags` 비트: 이 블록이 `wifi_switch` 를 한다
pub const PLAN_WIFI_SWITCH: u32 = 2;

/// `probe` 가 채워 주는 계획 (값 묶음)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    /// 블록이 아는 `BoardPlan` 크기 (코어는 아는 만큼만 읽음)
    pub size: u32,
    pub flags: u32,
    /// `OFF_*`
    pub off_mode: u32,
    /// 직접 끄기 뒤 펌웨어 끄기까지 기다릴 ms (0 = 코어 기본 2000, 최대 10000)
    pub off_wait_ms: u32,
    pub _rsv: [u64; 4],
}

impl BoardPlan {
    pub const EMPTY: BoardPlan = BoardPlan { size: core::mem::size_of::<BoardPlan>() as u32, flags: 0, off_mode: 0, off_wait_ms: 0, _rsv: [0; 4] };
}

/// 직접 끄기에 쓸 ACPI 값 (코어가 FADT 와 DSDT `_S5_` 에서 모아 준다)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffInfo {
    pub smi: u16,
    pub enable: u8,
    pub evt_len: u8,
    pub evt: [u16; 2],
    pub cnt: [u16; 2],
    pub gpe: [u16; 2],
    pub gpe_len: [u8; 2],
    pub slp: [u8; 2],
    /// 끝에 기다릴 ms
    pub wait_ms: u32,
}

/// `power_off` 돌려주는 값: 순서를 끝까지 했다 (PC 가 꺼졌어야 함. 돌아왔다면 안 꺼진 것 — 코어는 펌웨어 끄기로 간다)
pub const OFF_DONE: i32 = 1;
/// 이 PC 일이 아니거나 아무것도 안 했다 (코어는 내장 순서로 간다)
pub const OFF_NOT_MINE: i32 = 0;

/// 열 확인 입력 (메인 코어, 1 초마다)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThermIn {
    /// 코어 온도 (섭씨)
    pub temp_c: i32,
    /// 지금 클럭 상한 (배수, ×100 MHz). 막은 적 없으면 `top`
    pub now: u32,
    /// 그 CPU 의 가장 높은 배수
    pub top: u32,
    /// 코어가 지키는 바닥 배수 (2.0 GHz = 20)
    pub floor: u32,
}

/// `wifi_switch` 의 명령: 읽기(상태 확인)·켜기
pub const WIFI_SW_READ: u32 = 0;
pub const WIFI_SW_ON: u32 = 1;

/// BOARD 표의 함수 칸 수 (v1 에서 쓰는 것). 나머지 16 칸은 0 이어야 한다
pub const BOARD_FNS: usize = 5;

/// 기종 블록이 호스트에게 주는 함수 표 (v1). 크기·머리 자리는 [`crate::DrvApi`] 와 같다 (`const` 검사).
#[repr(C)]
pub struct BoardApi {
    pub magic: u32,
    pub abi_version: u32,
    pub size: u32,
    /// [`crate::CLASS_BOARD`]
    pub class: u32,
    pub drv_version: u32,
    pub _pad: u32,
    pub name: *const u8,
    pub name_len: usize,
    /// BOARD 는 PCI 장치가 없다: 0 개
    pub ids: *const crate::PciId,
    pub ids_len: usize,
    /// 0xFFFF_FFFF (BAR 없음)
    pub bar: u32,
    pub dma_below_4g: u32,
    pub bar_uc_bytes: u64,
    /// 0 (DMA 없음)
    pub dma_bytes: u64,
    /// 호스트 표·자료 파일을 받아 준비 (0 = 됨, 음수 = 못 함). 하드웨어는 안 만진다.
    pub open: extern "efiapi" fn(host: *const HostApi, files: *const DrvFiles) -> i32,
    /// 부팅 때 한 번(순수 계산, 1 ms 안): 이 PC 가 내 일인가. 1 = 내 일(계획 채움), 0 = 아님, 음수 = 오류
    pub probe: extern "efiapi" fn(facts: *const BoardFacts, plan: *mut BoardPlan) -> i32,
    /// 끝내기: 직접 끄기 순서를 포트 칸으로 한다. [`OFF_DONE`] / [`OFF_NOT_MINE`] / 음수(아무것도 안 하고 실패)
    pub power_off: extern "efiapi" fn(info: *const OffInfo) -> i32,
    /// 1 초마다(메인 코어): 새 클럭 상한(배수)을 `out` 에. 1 = 값 줌, 0 = 코어 기본 계산으로, 음수 = 오류. `budget_us` = 쓸 수 있는 시간(마이크로초)
    pub thermal_poll: extern "efiapi" fn(tin: *const ThermIn, out: *mut u32, budget_us: u32) -> i32,
    /// 무선 켜기 때(부팅): [`WIFI_SW_READ`] = 켜져 있으면 1·꺼짐 0·모름 음수, [`WIFI_SW_ON`] = 켜고 확인해 1·못 켬 0·할 수 없음 음수
    pub wifi_switch: extern "efiapi" fn(op: u32) -> i32,
    /// 앞으로 쓸 함수 칸 (0)
    pub fn_rsv: [usize; 16],
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

const _: () = {
    assert!(core::mem::size_of::<BoardApi>() == core::mem::size_of::<crate::DrvApi>());
    assert!(core::mem::offset_of!(BoardApi, class) == 12);
    assert!(core::mem::offset_of!(BoardApi, open) == crate::V1_FN_OFF);
    assert!(core::mem::offset_of!(BoardApi, wifi_switch) == crate::V1_FN_OFF + 8 * (BOARD_FNS - 1));
    assert!(core::mem::offset_of!(BoardApi, fn_rsv) == crate::V1_FN_OFF + 8 * BOARD_FNS);
    assert!(core::mem::size_of::<BoardFacts>() == 32 + 32 + 48 + 48 + 32 + 16 + 32);
    assert!(core::mem::size_of::<BoardPlan>() == 48);
    assert!(core::mem::size_of::<OffInfo>() == 24);
    assert!(core::mem::size_of::<ThermIn>() == 16);
    assert!(SLOTS <= 16);
};


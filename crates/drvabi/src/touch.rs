// made in Kim.T.W. 수정일 : 2026-12-19
//! 터치패드 블록(TOUCH, 종류 번호 3)의 약속(함수표). 이 종류를 맡은 일꾼만 이 파일을 고친다 (2026-12-18 나눔).
//!
//! 터치패드 블록 = "I2C 컨트롤러 + HID-over-I2C 한 벌". 코어(X86MSX)는 ACPI 표를 훑어 컨트롤러·장치 자리를 찾아 [`TouchDesc`] 로 건네고,
//! 블록은 레지스터를 [`crate::HostApi`] 의 읽기·쓰기 함수로만 만진다 (주소를 쥐지 않는다).
//!
//! 지역 번호 규칙 (HostApi v1 을 바꾸지 않으려고 정한 약속): `r32/w32` 의 `off` 가
//! - `0 ..= 0x0FFF` → I2C 컨트롤러 영역 (DesignWare 레지스터 + 인텔 LPSS 개인 레지스터 0x200~)
//! - `GPIO_REGION | off` → GPIO 컨트롤러 영역 (AMD: 핀 `n` 의 레지스터 = `n*4`). GPIO 가 없으면 0xFFFF_FFFF 가 읽힌다.
//!
//! 시간 규칙 (CLAUDE.md 1·2·3): [`TouchApi::step`] 은 **기다리지 않고** 자기 시간 한도 안에서 돌아온다 (`delay_us`·`cfg_*` 를 부르지 않음).
//! `delay_us`·`cfg_*` 는 [`TouchApi::probe`] (부팅 때 메인 코어)에서만 쓴다.
//!
//! 판 규칙: v1 의 자리·크기는 영원히 바꾸지 않는다 (아래 `const _` 검사). 늘릴 때는 `reserved` 를 헐어 쓰고 `abi_version` 을 올린다.

use crate::{DrvFiles, HostApi, PciId};

/// `r32/w32` 의 `off` 에 이 값을 더하면 GPIO 영역
pub const GPIO_REGION: u32 = 0x8000_0000;
/// I2C 컨트롤러 영역 크기 (이보다 큰 `off` 는 읽으면 0, 쓰면 버림)
pub const CTL_REGION_BYTES: u32 = 0x1000;
/// 터치 표의 함수 칸 수 (`open` … `power_off`)
pub const TOUCH_V1_FNS: usize = 6;
/// 함수 칸이 시작하는 자리 (머리 80 바이트 뒤)
pub const TOUCH_FN_OFF: usize = 80;

/// 컨트롤러 종류 ([`TouchDesc::kind`])
pub const KIND_AMD: u32 = 1;
/// 인텔 LPSS (PCI 에 보이는 것) — 블록이 깨우기도 한다 (`FLAG_WAKE_DONE` 이 없으면)
pub const KIND_INTEL_PCI: u32 = 2;
/// 인텔 LPSS 가 ACPI 모드 (PCI 에서 숨김) — 깨우기 없음
pub const KIND_INTEL_ACPI: u32 = 3;

/// `TouchDesc::flags`: 터치패드 ID(_HID·_CID)를 가진 장치였다
pub const FLAG_TOUCH_ID: u32 = 1;
/// GPIO 영역을 열어 주었다 (INT 선을 읽을 수 있다)
pub const FLAG_HAS_GPIO: u32 = 2;
/// 코어가 이미 LPSS 를 깨웠다 (D0·메모리 켜기·개인 레지스터) — 블록은 깨우지 않는다
pub const FLAG_WAKE_DONE: u32 = 4;

/// `probe` 가 돌려주는 값 (0 = 됨, 음수 = 못 함 — 코어는 붙박이 길로 넘어간다)
pub const PROBE_OK: i32 = 0;
pub const PROBE_NOT_DW: i32 = -2;
pub const PROBE_SETUP: i32 = -3;
pub const PROBE_HID_READ: i32 = -4;
pub const PROBE_HID_BAD: i32 = -5;
pub const PROBE_NOT_MOUSE: i32 = -6;
pub const PROBE_NOT_OPEN: i32 = -7;
pub const PROBE_TIMEOUT: i32 = -8;

/// `step` 의 돌려주는 값 (비트)
pub const STEP_MOVE: u32 = 1;
pub const STEP_BUSY: u32 = 2;
pub const STEP_ERR: u32 = 4;
pub const STEP_DEAD: u32 = 8;

/// 코어가 블록에게 넘기는 것 (고정 크기). 주소는 없다.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchDesc {
    pub kind: u32,
    pub flags: u32,
    pub i2c_addr: u16,
    pub _p: u16,
    /// ACPI 가 말한 속도 (Hz)
    pub speed_hz: u32,
    /// GpioInt 핀 (-1 = 없음), 극성
    pub gpio_pin: i32,
    pub gpio_pol: i32,
    /// 코어가 잰 TSC 틱 / 마이크로초
    pub tpu: u64,
    /// 인텔 PCI 일 때 (bus<<8 | dev<<3 | func), 아니면 0xFFFF_FFFF — 설정 공간 함수(`cfg_*`)가 이 장치를 가리킨다
    pub pci_bdf: u32,
    pub _pad: u32,
    pub reserved: [u64; 4],
}

/// `probe` 가 알려 주는 것 (시험판 기록용 — 붙박이 `Probe` 와 같은 내용)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchInfo {
    pub vid: u16,
    pub pid: u16,
    /// 보고서 설명자가 말한 길이, 읽은 길이
    pub rdesc_len: u32,
    pub rdesc_got: u32,
    /// 입력 보고 최대 길이
    pub maxin: u32,
    /// 상대 마우스 자리를 찾았나 (1 = 예)
    pub mouse_ok: u32,
    pub rid: u32,
    /// 빠른 속도(400 kHz)로 읽나
    pub fast: u32,
    /// 리셋 뒤 답을 기다린 횟수
    pub reset_wait: u32,
    pub hid_raw: [u8; 30],
    pub _pad: [u8; 2],
    pub reserved: [u64; 4],
}

impl TouchInfo {
    pub const EMPTY: TouchInfo = TouchInfo {
        vid: 0,
        pid: 0,
        rdesc_len: 0,
        rdesc_got: 0,
        maxin: 0,
        mouse_ok: 0,
        rid: 0,
        fast: 0,
        reset_wait: 0,
        hid_raw: [0; 30],
        _pad: [0; 2],
        reserved: [0; 4],
    };
}

/// 새 보고 하나에서 풀어낸 움직임
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchMove {
    pub dx: i32,
    pub dy: i32,
    pub dz: i32,
    pub btn: u8,
    /// 1 = `btn` 이 맞다 (마우스 보고), 0 = 단추는 모름
    pub has_btn: u8,
    pub _p: [u8; 2],
}

/// 읽기 통계 (`tpcore::Stat` 과 같은 내용, 자리를 못 박은 모양)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchStat {
    pub polls: u32,
    pub idle: u32,
    pub reports: u32,
    pub errors: u32,
    pub short: u32,
    pub same: u32,
    pub other: u32,
    pub moved: u32,
    pub last: [u8; 8],
    pub max_kt: u32,
    pub max_step_kt: u32,
    pub pin: i32,
    pub pol: i32,
    pub reg: u32,
    pub reg_valid: u32,
    pub io: u32,
    pub period_us: u32,
    /// `step` 이 자기 시간 한도를 넘긴 횟수 (블록이 직접 잼)
    pub over_budget: u32,
    /// 읽기 오류 뒤 컨트롤러를 다시 맞춘 횟수
    pub recover: u32,
    pub reserved: [u32; 4],
}

/// 터치패드 블록의 함수 표 (v1) — 머리 80 바이트는 [`crate::DrvApi`] 와 같다
#[repr(C)]
pub struct TouchApi {
    /// [`crate::DRV_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<TouchApi>()`
    pub size: u32,
    /// [`crate::CLASS_TOUCH`]
    pub class: u32,
    pub drv_version: u32,
    pub _pad: u32,
    pub name: *const u8,
    pub name_len: usize,
    /// PCI 번호 표 (터치 블록은 ACPI 이름으로 맡으므로 보통 0 칸 — 장치 번호는 BLOCK.INI 의 `Ids=ACPI:...`)
    pub ids: *const PciId,
    pub ids_len: usize,
    /// 쓰지 않음 (0)
    pub bar: u32,
    pub dma_below_4g: u32,
    pub bar_uc_bytes: u64,
    /// 터치패드는 DMA 를 안 쓴다 (0)
    pub dma_bytes: u64,
    /// 호스트 표·자료 파일을 받아 준비 (0 = 됨). 칩은 안 만진다.
    pub open: extern "efiapi" fn(host: *const HostApi, files: *const DrvFiles) -> i32,
    /// 컨트롤러 깨우기·HID 설명자·보고서 설명자·전원·리셋 (부팅 때 메인 코어, 최대 2 초, `delay_us` 쓸 수 있음). 여러 번 불러도 된다(처음부터 다시).
    pub probe: extern "efiapi" fn(d: *const TouchDesc, info: *mut TouchInfo) -> i32,
    /// 한 걸음 (기다리지 않음, 시간 한도 `budget_us` 마이크로초 안). 돌려주는 값은 `STEP_*` 비트
    pub step: extern "efiapi" fn(budget_us: u32, out: *mut TouchMove) -> u32,
    /// 읽는 코어가 바뀐다 (1 = IO 코어로, 0 = 메인으로): 하던 읽기를 버리고 컨트롤러를 다시 맞춘다 (기다리지 않고 걸음 안에서)
    pub handover: extern "efiapi" fn(to_io: u32),
    /// 통계
    pub stat: extern "efiapi" fn(out: *mut TouchStat),
    /// 멈춤: `abort` = 1 이면 컨트롤러를 그대로 두고 (붙박이 길이 이어받음), 0 이면 장치를 재우고 컨트롤러를 끈다
    pub power_off: extern "efiapi" fn(abort: u32),
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// 블록이 하드웨어를 만지는 길 (호스트 쪽 구현 — 붙박이 쪽은 실제 레지스터, 시험은 가짜). 모든 칸은 곧 돌아온다.
pub trait TouchHw: Sync {
    /// 레지스터 읽기·쓰기 (`off` 규칙은 이 파일 위쪽)
    fn r32(&self, off: u32) -> u32;
    fn w32(&self, off: u32, v: u32);
    /// PCI 설정 공간 (인텔 LPSS 깨우기용 — `probe` 때만)
    fn cfg_r(&self, off: u32) -> u32;
    fn cfg_w(&self, off: u32, v: u32);
    /// TSC 틱
    fn tsc(&self) -> u64;
    /// 마이크로초 기다림 (`probe` 때만)
    fn delay_us(&self, us: u32);
    /// 기록 한 줄
    fn log(&self, s: &str);
}

/// 코어가 블록 쪽에 묻는 것: 이 컨트롤러·장치에 맞는 블록이 있나
#[derive(Clone, Copy, Debug, Default)]
pub struct TouchAttach {
    pub desc: TouchDesc,
    /// 컨트롤러의 ACPI 이름 (`AMDI0010` 등, 7~8 자 + 0). 모르면 0
    pub hid: [u8; 9],
}

/// 블록 쪽(드라이버 관리자)이 하는 일 — 붙박이 터치패드 코드가 "블록 먼저"를 물을 때 쓴다. 안 되면 `Err` (붙박이 길로)
pub trait TouchSource: Sync {
    #[allow(clippy::mut_from_ref)] // 엔진은 호스트가 정적 칸에 두고 끝까지 쓴다 — `&self` 가 아니라 정적 칸이 가진다
    fn attach(&self, att: &TouchAttach, hw: &'static dyn TouchHw) -> Result<(&'static mut dyn TouchEngine, TouchInfo), i32>;
}

/// 켜진 블록 하나 (호스트가 부르는 쪽 모양)
pub trait TouchEngine {
    /// 한 걸음 (기다리지 않음). `STEP_*` 비트
    fn step(&mut self, budget_us: u32, out: &mut TouchMove) -> u32;
    fn handover(&mut self, to_io: bool);
    fn stat(&mut self) -> TouchStat;
    fn power_off(&mut self, abort: bool);
}

// ---------------------------------------------------------------- v1 자리 못 박기
const _: () = {
    assert!(core::mem::size_of::<TouchDesc>() == 72);
    assert!(core::mem::size_of::<TouchInfo>() == 96);
    assert!(core::mem::size_of::<TouchMove>() == 16);
    assert!(core::mem::size_of::<TouchStat>() == 96);
    assert!(core::mem::offset_of!(TouchApi, class) == 12);
    assert!(core::mem::offset_of!(TouchApi, name) == 24);
    assert!(core::mem::offset_of!(TouchApi, dma_bytes) == 72);
    assert!(core::mem::offset_of!(TouchApi, open) == TOUCH_FN_OFF);
    assert!(core::mem::offset_of!(TouchApi, power_off) == TOUCH_FN_OFF + 8 * (TOUCH_V1_FNS - 1));
    assert!(core::mem::size_of::<TouchApi>() == TOUCH_FN_OFF + 8 * TOUCH_V1_FNS + 8 * 16);
    assert!(TOUCH_FN_OFF == crate::V1_FN_OFF);
};


// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록(.DRV)과 X86MSX 사이의 약속(ABI) — 두 쪽이 주고받는 C 모양 함수 표.
//!
//! - 드라이버 블록 = USB 의 `DRV\<종류>\<칩>\<칩>_v<N>.DRV` 파일 하나 (종류 = WIFI·SOUND·TOUCH·LAN). Rust 로 만든 PE(x86_64-unknown-uefi) 이지만 펌웨어가 실행하지 않고
//!   X86MSX 의 작은 PE 적재기(`drvmgr::pe`)가 메모리에 펼쳐(재배치만, 가져오기 없음) 진입점을 부른다.
//! - 진입점: [`EntryFn`] — `(ENTRY_MAGIC, 호스트가 아는 가장 높은 ABI 판)` 을 받아 [`DrvApi`] 표의 주소를 돌려준다(못 하면 0).
//!   펌웨어가 실수로 실행하면 첫 인자가 [`ENTRY_MAGIC`] 이 아니므로 아무것도 하지 않고 0 을 돌려준다.
//! - 드라이버는 UEFI 서비스를 부르지 않는다. 하드웨어는 모두 [`HostApi`] 의 함수로(MMIO·DMA·시계·기록).
//! - 할당자 없음, 패닉은 [`HostApi::fatal`] 로 알리고 멈춘다(경계를 넘어 풀리지 않는다 — panic=abort).
//!
//! **판(버전) 규칙**: v1 의 자리·크기는 영원히 바꾸지 않는다(아래 `const _` 검사가 지킨다). 늘릴 때는 뒤의 `reserved` 를 헐어 쓰고
//! `abi_version` 을 올린다. 호스트는 옛 판(1 …)을 늘 받아 준다 — 옛 .DRV 파일이 새 X86MSX 에서도 그대로 돈다.
#![no_std]
#![forbid(unsafe_code)]

use core::ffi::c_void;

/// 드라이버 표 표지 "XDRV"
pub const DRV_MAGIC: u32 = u32::from_le_bytes(*b"XDRV");
/// 호스트 표 표지 "XHST"
pub const HOST_MAGIC: u32 = u32::from_le_bytes(*b"XHST");
/// 진입점 첫 인자 ("X86MSXDR")
pub const ENTRY_MAGIC: u64 = u64::from_le_bytes(*b"X86MSXDR");
/// 첫 판
pub const ABI_V1: u32 = 1;
/// 이 X86MSX 가 아는 가장 높은 판
pub const ABI_MAX: u32 = ABI_V1;

/// 호스트 쪽 손잡이 (드라이버는 내용을 모르고 되돌려 줄 뿐)
pub type Ctx = *mut c_void;

/// 진입점 모양: `(ENTRY_MAGIC, 호스트 ABI 판)` → `*const DrvApi` 를 `usize` 로 (0 = 못 함)
pub type EntryFn = extern "efiapi" fn(magic: u64, host_abi: u64) -> usize;

/// 호스트가 드라이버에게 주는 함수 표 (v1). 드라이버는 `abi_version`·`size` 를 보고 아는 칸만 쓴다.
#[repr(C)]
pub struct HostApi {
    /// [`HOST_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<HostApi>()` (판이 오르면 커진다)
    pub size: u32,
    pub _pad: u32,
    /// 모든 함수의 첫 인자로 되돌려 줄 값
    pub ctx: Ctx,
    /// 레지스터 읽기·쓰기 (BAR + `off`, 8·16·32 비트 각각 한 번의 접근)
    pub r8: extern "efiapi" fn(ctx: Ctx, off: u32) -> u8,
    pub r16: extern "efiapi" fn(ctx: Ctx, off: u32) -> u16,
    pub r32: extern "efiapi" fn(ctx: Ctx, off: u32) -> u32,
    pub w8: extern "efiapi" fn(ctx: Ctx, off: u32, v: u8),
    pub w16: extern "efiapi" fn(ctx: Ctx, off: u32, v: u16),
    pub w32: extern "efiapi" fn(ctx: Ctx, off: u32, v: u32),
    /// DMA 영역(장치와 같이 쓰는 메모리) 안 `off` 에서 `len` 바이트 읽기·쓰기 (범위 밖은 0 읽기·쓰기 버림)
    pub dma_read: extern "efiapi" fn(ctx: Ctx, off: usize, out: *mut u8, len: usize),
    pub dma_write: extern "efiapi" fn(ctx: Ctx, off: usize, data: *const u8, len: usize),
    /// DMA 영역 안 `off` 의 장치 주소
    pub dma_addr: extern "efiapi" fn(ctx: Ctx, off: usize) -> u64,
    pub dma_size: extern "efiapi" fn(ctx: Ctx) -> usize,
    /// 단조 증가 ms 시계
    pub ms: extern "efiapi" fn(ctx: Ctx) -> u32,
    /// 마이크로초 기다림 (짧은 레지스터 간격용)
    pub delay_us: extern "efiapi" fn(ctx: Ctx, us: u32),
    /// 메모리 울타리 (DMA 쓰기가 장치에 보이게)
    pub fence: extern "efiapi" fn(ctx: Ctx),
    /// 단계 기록 한 줄 (UTF-8, 줄바꿈 없음). 제품판 호스트는 버린다.
    pub log: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// PCI 설정 공간 읽기·쓰기 — 켜는 동안(`open`·`start`, 메인 코어)만 된다. 그 뒤는 0 읽기·쓰기 버림
    pub cfg_read: extern "efiapi" fn(ctx: Ctx, off: u32) -> u32,
    pub cfg_write: extern "efiapi" fn(ctx: Ctx, off: u32, v: u32),
    /// 드라이버 안의 패닉: 글을 남긴다 (돌아온 뒤 드라이버는 멈춘다)
    pub fatal: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// 드라이버가 쓰는 자료 파일 하나 (BLOCK.INI 의 `Data=` 순서). 호스트가 프로그램 끝까지 풀지 않는다.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FileRef {
    pub ptr: *const u8,
    pub len: usize,
}

/// 자료 파일 최대 수
pub const MAX_FILES: usize = 8;

/// 자료 파일 묶음
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrvFiles {
    pub count: u32,
    pub _pad: u32,
    pub files: [FileRef; MAX_FILES],
}

/// 이 드라이버가 맡는 PCI 장치 번호
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciId {
    pub vendor: u16,
    pub device: u16,
}

/// 찾은 공유기 하나 (`wifi::dot11::Ap` 와 같은 내용, 자리를 못 박은 모양)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApC {
    pub ssid: [u8; 33],
    pub ssid_len: u8,
    pub bssid: [u8; 6],
    pub chan: u32,
    pub freq: u32,
    pub rssi: i32,
    pub cap: u16,
    pub sec: u8,
    pub rsn_len: u8,
    pub rsn: [u8; 48],
}

impl ApC {
    pub const EMPTY: ApC = ApC { ssid: [0; 33], ssid_len: 0, bssid: [0; 6], chan: 0, freq: 0, rssi: 0, cap: 0, sec: 0, rsn_len: 0, rsn: [0; 48] };
}

/// 칩에 넣을 키 (`wifi::dev::KeyInfo` 와 같은 내용)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyC {
    /// 1 = 쌍 키, 0 = 그룹 키
    pub pairwise: u8,
    pub idx: u8,
    pub len: u8,
    /// 1 = CCMP
    pub cipher_ccmp: u8,
    pub peer: [u8; 6],
    pub _pad: [u8; 2],
    pub key: [u8; 32],
}

// ---------------------------------------------------------------- 상태 값 (u64 = 아래 32비트 종류 + 위 32비트 부호 있는 번호)
/// 칩 상태 종류 (`DevState`)
pub const DEV_OFF: u32 = 0;
pub const DEV_STARTING: u32 = 1;
pub const DEV_READY: u32 = 2;
pub const DEV_FAILED: u32 = 3;
/// 결합 상태 종류 (`AssocState`)
pub const AS_IDLE: u32 = 0;
pub const AS_WORKING: u32 = 1;
pub const AS_DONE: u32 = 2;
pub const AS_FAILED: u32 = 3;
/// 접속 단계 종류 (`LinkState`, `link_note` 로)
pub const LS_IDLE: u32 = 0;
pub const LS_SCANNING: u32 = 1;
pub const LS_ASSOCIATING: u32 = 2;
pub const LS_HANDSHAKE: u32 = 3;
pub const LS_CONNECTED: u32 = 4;
pub const LS_NOTFOUND: u32 = 5;
pub const LS_FAILED: u32 = 6;

/// 종류·번호를 u64 하나로
pub const fn pack(kind: u32, code: i32) -> u64 {
    (kind as u64) | ((code as u32 as u64) << 32)
}

/// u64 하나를 종류·번호로
pub const fn unpack(v: u64) -> (u32, i32) {
    (v as u32, (v >> 32) as u32 as i32)
}

// ---------------------------------------------------------------- 장치 종류 (종류 폴더 `DRV\<종류>\<블록>\`)
/// 무선랜 (`DRV\WIFI\`)
pub const CLASS_WIFI: u32 = 1;
/// 소리 코덱 (`DRV\SOUND\`) — 자리만 잡아 둠
pub const CLASS_SOUND: u32 = 2;
/// 터치패드 (`DRV\TOUCH\`) — 자리만 잡아 둠
pub const CLASS_TOUCH: u32 = 3;
/// 유선랜 (`DRV\LAN\`) — 자리만 잡아 둠
pub const CLASS_LAN: u32 = 4;
/// 기종 특수 처리 (`DRV\BOARD\`) — 자리만 잡아 둠 (아직 올리지 않음)
pub const CLASS_BOARD: u32 = 5;

/// 종류 번호 ↔ 폴더 이름
pub const fn class_folder(class: u32) -> Option<&'static str> {
    match class {
        CLASS_WIFI => Some("WIFI"),
        CLASS_SOUND => Some("SOUND"),
        CLASS_TOUCH => Some("TOUCH"),
        CLASS_LAN => Some("LAN"),
        CLASS_BOARD => Some("BOARD"),
        _ => None,
    }
}

/// 폴더(또는 BLOCK.INI `Class=`) 이름 → 종류 번호 (대소문자 상관없음)
pub fn class_of(name: &str) -> Option<u32> {
    [CLASS_WIFI, CLASS_SOUND, CLASS_TOUCH, CLASS_LAN, CLASS_BOARD].into_iter().find(|&c| class_folder(c).is_some_and(|f| f.eq_ignore_ascii_case(name.trim())))
}

/// `set_opt` 번호: RF 보정 오류를 켜기 실패로 볼지 (값 1 = 예, 기본). 가짜 칩 시험에서만 0 으로
pub const OPT_RFK_STRICT: u32 = 1;

/// 드라이버가 호스트에게 주는 함수 표 (v1). 함수는 모두 곧 돌아온다(`start` 만 켜기 끝까지 — 부팅 때 메인 코어).
/// 드라이버 상태는 .DRV 하나에 하나(정적 메모리)다.
#[repr(C)]
pub struct DrvApi {
    /// [`DRV_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<DrvApi>()` (그 판의 크기)
    pub size: u32,
    /// 장치 종류 ([`CLASS_WIFI`] …) — 블록이 놓인 종류 폴더(`DRV\WIFI\` …)와 같아야 한다
    pub class: u32,
    /// 블록 판 번호 (`_v1` 의 1)
    pub drv_version: u32,
    pub _pad: u32,
    /// 칩 이름 (UTF-8, 이미지 안)
    pub name: *const u8,
    pub name_len: usize,
    /// 맡는 PCI 장치 번호 표 (이미지 안)
    pub ids: *const PciId,
    pub ids_len: usize,
    /// 레지스터가 있는 BAR 번호
    pub bar: u32,
    /// 1 = DMA 영역이 4 GiB 아래여야 함
    pub dma_below_4g: u32,
    /// BAR 앞에서 UC 로 둘 바이트 수
    pub bar_uc_bytes: u64,
    /// DMA 영역 바이트 수
    pub dma_bytes: u64,
    /// 호스트 표와 자료 파일을 받아 준비 (0 = 됨, 음수 = 못 함). 칩은 아직 안 만진다.
    pub open: extern "efiapi" fn(host: *const HostApi, files: *const DrvFiles) -> i32,
    /// 선택 사항 (모르는 번호는 0 을 돌려준다)
    pub set_opt: extern "efiapi" fn(id: u32, val: u32) -> u32,
    /// 켜기를 시작만 한다 (진행은 `poll`)
    pub begin: extern "efiapi" fn(),
    /// 막고 끝까지 켠다 → 상태 ([`pack`])
    pub start: extern "efiapi" fn() -> u64,
    /// 칩을 멈춘다 (DMA 끊기)
    pub power_off: extern "efiapi" fn(),
    pub poll: extern "efiapi" fn(now: u32),
    /// 칩 상태 ([`pack`], 종류 `DEV_*`)
    pub state: extern "efiapi" fn() -> u64,
    /// MAC 6 바이트를 `out` 에
    pub mac: extern "efiapi" fn(out: *mut u8),
    pub scan_start: extern "efiapi" fn() -> u32,
    pub scanning: extern "efiapi" fn() -> u32,
    pub ap_count: extern "efiapi" fn() -> u32,
    /// `i` 번째 공유기를 `out` 에 (없으면 0)
    pub ap_get: extern "efiapi" fn(i: u32, out: *mut ApC) -> u32,
    pub assoc_start: extern "efiapi" fn(ap: *const ApC, ssid: *const u8, len: usize) -> u32,
    /// 결합 상태 ([`pack`], 종류 `AS_*`)
    pub assoc_state: extern "efiapi" fn() -> u64,
    pub install_key: extern "efiapi" fn(k: *const KeyC) -> u32,
    pub port_open: extern "efiapi" fn(open: u32),
    pub disassoc: extern "efiapi" fn(),
    pub tx_eth: extern "efiapi" fn(p: *const u8, len: usize) -> u32,
    /// 받은 이더넷 프레임을 `p` 에 (길이, 0 = 없음)
    pub rx_eth: extern "efiapi" fn(p: *mut u8, cap: usize) -> usize,
    pub link_lost: extern "efiapi" fn() -> u32,
    /// 접속 단계 알림 ([`pack`], 종류 `LS_*`)
    pub link_note: extern "efiapi" fn(st: u64, ap: *const ApC),
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// v1 표의 함수 칸 수 (`open` … `link_note`)
pub const V1_FNS: usize = 21;
/// v1 표에서 함수 칸이 시작하는 바이트 자리
pub const V1_FN_OFF: usize = 80;

// ---------------------------------------------------------------- v1 자리 못 박기 (바뀌면 빌드가 멈춘다)
const _: () = {
    assert!(core::mem::size_of::<ApC>() == 104);
    assert!(core::mem::size_of::<KeyC>() == 44);
    assert!(core::mem::size_of::<FileRef>() == 16);
    assert!(core::mem::size_of::<DrvFiles>() == 8 + 16 * MAX_FILES);
    assert!(core::mem::offset_of!(ApC, chan) == 40);
    assert!(core::mem::offset_of!(ApC, rsn) == 56);
    assert!(core::mem::offset_of!(KeyC, key) == 12);
    assert!(core::mem::offset_of!(HostApi, ctx) == 16);
    assert!(core::mem::offset_of!(HostApi, r8) == 24);
    assert!(core::mem::offset_of!(HostApi, fatal) == 24 + 8 * 16);
    assert!(core::mem::size_of::<HostApi>() == 24 + 8 * 17 + 8 * 16);
    assert!(core::mem::offset_of!(DrvApi, class) == 12);
    assert!(core::mem::offset_of!(DrvApi, name) == 24);
    assert!(core::mem::offset_of!(DrvApi, open) == V1_FN_OFF);
    assert!(core::mem::offset_of!(DrvApi, link_note) == V1_FN_OFF + 8 * (V1_FNS - 1));
    assert!(core::mem::size_of::<DrvApi>() == V1_FN_OFF + 8 * V1_FNS + 8 * 16);
};

pub mod sound;
pub mod touch;
pub mod lan;
pub mod board;
pub mod usbsound;
pub mod usbwifi;


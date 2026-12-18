// made in Kim.T.W. 수정일 : 2026-12-19
//! 유선랜 블록(LAN, 종류 번호 4)의 약속(함수표). 이 종류를 맡은 일꾼만 이 파일을 고친다 (2026-12-18 나눔).
//!
//! 무선랜 `DrvApi` 와 **앞 80 바이트(공통 머리)가 같다** (표지·판·크기·종류·블록 판·이름·장치 표·BAR·DMA). 그 뒤가 종류마다 다르다:
//! 버스 종류(`bus`)와 함수 칸 8 개([`LanApi`]). 호스트는 `class == CLASS_LAN` 일 때만 이 모양으로 읽는다.
//!
//! 지킬 것 (CLAUDE.md 1·2·3):
//! - `tx`·`rx`·`link`·`stats` 는 **기다리지 않는다** (IO 코어가 걸음마다 부름). `delay_us` 는 `start`·`stop` 안에서만 쓴다.
//! - 메인 코어는 `open`·`start`·`stop` 외에는 블록을 부르지 않는다.
//! - 한 번에 한 코어만 부른다 (부팅 때 메인 → 그 뒤 IO 코어).
//!
//! 판(버전) 규칙: v1 의 자리·크기는 영원히 바꾸지 않는다 (아래 `const _` 검사). 늘릴 때는 뒤의 `reserved` 를 헐어 쓴다.

use crate::{Ctx, DrvFiles, HostApi, V1_FN_OFF};

/// 버스 종류: PCI (장치 번호 표 = PCI 제조사:장치)
pub const LAN_BUS_PCI: u32 = 1;
/// 버스 종류: USB (장치 번호 표 = USB vid:pid — 아직 호스트가 없음, 설계만)
pub const LAN_BUS_USB: u32 = 2;

/// 공통 머리의 `bar` 값: "처음 나오는 메모리 BAR" (지금 내장 드라이버 `nic_pci::uefi::start` 와 같은 고르기)
pub const BAR_FIRST_MEM: u32 = 0xFFFF_FFFE;
/// 공통 머리의 `bar` 값: BAR 없음 (USB 블록)
pub const BAR_NONE: u32 = 0xFFFF_FFFF;

/// 유선랜 v1 표의 함수 칸 수 (`open` … `stop`)
pub const LAN_V1_FNS: usize = 8;
/// 유선랜 표에서 함수 칸이 시작하는 바이트 자리 (공통 머리 80 + `bus`·빈칸 8)
pub const LAN_FN_OFF: usize = V1_FN_OFF + 8;

/// `start` 상태 번호(`pack(DEV_FAILED, 번호)` 의 번호) — 칩 켜기 실패 까닭
pub const LAN_ERR_UNSUPPORTED: i32 = 1;
pub const LAN_ERR_NO_RESPONSE: i32 = 2;
pub const LAN_ERR_RESET_TIMEOUT: i32 = 3;
pub const LAN_ERR_UNKNOWN_CHIP: i32 = 4;
pub const LAN_ERR_BAD_MAC: i32 = 5;
pub const LAN_ERR_MEM_TOO_SMALL: i32 = 6;
pub const LAN_ERR_BAD_MEM: i32 = 7;
pub const LAN_ERR_PHY_TIMEOUT: i32 = 8;
/// `open` 을 안 부르고 `start` 를 부름
pub const LAN_ERR_NOT_OPEN: i32 = 20;

/// 통계 한 벌 (`nic_pci::Snapshot` 과 같은 칸 + 죽음 깃발). 값은 `start` 뒤 누적. 모두 u32 (48 바이트)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LanStats {
    pub rx_ok: u32,
    pub tx_ok: u32,
    pub rx_bad: u32,
    pub tx_full: u32,
    /// 복구(재초기화) 횟수
    pub resets: u32,
    pub link_changes: u32,
    /// 지금 링크 속도 (Mbps, 0 = 끊김)
    pub link_mbps: u32,
    /// 1 = 전이중
    pub link_full: u32,
    /// 마지막으로 본 인터럽트 상태 값
    pub last_isr: u32,
    /// 마지막 복구 까닭 번호 (0 = 없음)
    pub last_reset_why: u32,
    /// 처음으로 일이 일어난 깃발: 1 = 링크 올라옴, 2 = 첫 송신 완료, 4 = 첫 수신
    pub first: u32,
    /// 1 = 칩이 응답을 포기함 (호스트가 내장 드라이버로 바꾸거나 끈다)
    pub dead: u32,
}

/// `link` 반환값 꾸미기: 위 32비트 = Mbps, 아래 비트 0 = 연결, 비트 1 = 전이중
pub const fn link_pack(up: bool, full: bool, mbps: u32) -> u64 {
    ((mbps as u64) << 32) | (up as u64) | ((full as u64) << 1)
}

/// `link` 반환값 풀기: (연결, 전이중, Mbps)
pub const fn link_unpack(v: u64) -> (bool, bool, u32) {
    (v & 1 != 0, v & 2 != 0, (v >> 32) as u32)
}

/// 유선랜 블록이 호스트에게 주는 함수 표 (v1). `DrvApi` 와 앞 80 바이트가 같다.
#[repr(C)]
pub struct LanApi {
    /// [`crate::DRV_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<LanApi>()`
    pub size: u32,
    /// [`crate::CLASS_LAN`]
    pub class: u32,
    pub drv_version: u32,
    pub _pad: u32,
    pub name: *const u8,
    pub name_len: usize,
    /// 맡는 장치 번호 표 (PCI 면 제조사:장치)
    pub ids: *const crate::PciId,
    pub ids_len: usize,
    /// 레지스터 BAR 번호 ([`BAR_FIRST_MEM`] = 처음 메모리 BAR, [`BAR_NONE`] = 없음)
    pub bar: u32,
    /// 1 = DMA 영역이 4 GiB 아래여야 함
    pub dma_below_4g: u32,
    /// BAR 앞에서 UC 로 둘 바이트 수 (BAR 보다 크면 호스트가 BAR 크기로 줄인다)
    pub bar_uc_bytes: u64,
    /// DMA 영역 바이트 수 (USB 는 0)
    pub dma_bytes: u64,
    /// [`LAN_BUS_PCI`]·[`LAN_BUS_USB`]
    pub bus: u32,
    pub _bus_pad: u32,
    /// 호스트 표(·USB 면 [`UsbApi`])·자료 파일을 받아 준비 (0 = 됨, 음수 = 못 함). 칩은 아직 안 만진다. PCI 블록은 `usb` 를 널로 받는다.
    pub open: extern "efiapi" fn(host: *const HostApi, usb: *const UsbApi, files: *const DrvFiles) -> i32,
    /// 막고 끝까지 켠다 (부팅, 메인 코어) → `pack(DEV_READY|DEV_FAILED, 까닭)`
    pub start: extern "efiapi" fn() -> u64,
    /// MAC 6 바이트를 `out` 에
    pub mac: extern "efiapi" fn(out: *mut u8),
    /// 링크 상태 ([`link_pack`]). 기다리지 않는다
    pub link: extern "efiapi" fn() -> u64,
    /// 이더넷 프레임 하나 보내기 (1 = 줄에 올림, 0 = 가득·너무 큼·죽음). 기다리지 않는다
    pub tx: extern "efiapi" fn(p: *const u8, len: usize) -> u32,
    /// 받은 프레임 하나를 `p`(용량 `cap`)에 (길이, 0 = 없음). 기다리지 않는다
    pub rx: extern "efiapi" fn(p: *mut u8, cap: usize) -> usize,
    /// 통계를 `out` 에
    pub stats: extern "efiapi" fn(out: *mut LanStats),
    /// 송수신 DMA 를 멈추고 칩을 끈다 (이 뒤에야 호스트가 DMA 를 푼다). 두 번 불러도 된다
    pub stop: extern "efiapi" fn(),
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// USB 랜 블록에게 코어(xHCI)가 대신 해 주는 전송 부탁 (설계만 — 아직 호스트·블록이 없음. v1 자리는 이 모양으로 못 박지 않았다:
/// 첫 USB 블록을 만들 때 `LanApi::open` 을 쓰는 블록과 호스트가 함께 확인하고, 틀리면 USB 블록만 `_v2` 로).
#[repr(C)]
pub struct UsbApi {
    pub magic: u32,
    pub abi_version: u32,
    pub size: u32,
    pub _pad: u32,
    pub ctx: Ctx,
    pub vid: u16,
    pub pid: u16,
    pub bcd_usb: u16,
    pub _p: u16,
    pub ep_in: u8,
    pub ep_out: u8,
    pub mps_out: u16,
    pub _p2: u32,
    /// 제조사 제어 전송 (끝날 때까지, `timeout_ms` 안). 음수 = 실패
    pub ctl: extern "efiapi" fn(ctx: Ctx, req_type: u8, req: u8, value: u16, index: u16, buf: *mut u8, len: u16, timeout_ms: u32) -> i32,
    pub clear_halt: extern "efiapi" fn(ctx: Ctx, ep: u8) -> u32,
    /// 0 = 못 함
    pub port_reset: extern "efiapi" fn(ctx: Ctx) -> u32,
    /// 벌크 OUT 을 건다 (링이 차면 0 — 기다리지 않음)
    pub bulk_out: extern "efiapi" fn(ctx: Ctx, ep: u8, p: *const u8, len: usize) -> i32,
    /// 걸어 둔 벌크 IN 의 완료만 본다 (없으면 0, 기다리지 않음)
    pub bulk_in_poll: extern "efiapi" fn(ctx: Ctx, ep: u8, p: *mut u8, cap: usize) -> isize,
    pub reserved: [usize; 16],
}

// ---------------------------------------------------------------- v1 자리 못 박기 (바뀌면 빌드가 멈춘다)
const _: () = {
    assert!(core::mem::size_of::<LanStats>() == 48);
    assert!(core::mem::offset_of!(LanApi, class) == 12);
    assert!(core::mem::offset_of!(LanApi, name) == 24);
    assert!(core::mem::offset_of!(LanApi, bar) == 56);
    assert!(core::mem::offset_of!(LanApi, dma_bytes) == 72);
    assert!(core::mem::offset_of!(LanApi, bus) == V1_FN_OFF);
    assert!(core::mem::offset_of!(LanApi, open) == LAN_FN_OFF);
    assert!(core::mem::offset_of!(LanApi, stop) == LAN_FN_OFF + 8 * (LAN_V1_FNS - 1));
    assert!(core::mem::size_of::<LanApi>() == LAN_FN_OFF + 8 * LAN_V1_FNS + 8 * 16);
};


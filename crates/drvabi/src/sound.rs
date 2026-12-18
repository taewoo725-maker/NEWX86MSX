// made in Kim.T.W. 수정일 : 2026-12-19
//! 소리 블록(SOUND, 종류 번호 2)의 약속(함수표) — HDA 코덱을 켠 직후 한 번 하는 준비(GPIO·COEF·앰프)를 블록으로.
//!
//! 규칙 (마스터님):
//! - 블록은 **시작 때 준비만** 한다. 소리가 나는 길(링·DMA·섞기·멈춤 감시)은 호스트의 공통 HDA 코드에 남는다 — 블록이 거기에 손댈 길이 없다
//!   (호스트가 주는 표는 [`SoundHost`] 하나, MMIO·DMA·PCI 함수가 아예 없다).
//! - 블록 함수는 **부팅·reopen·끝내기** 에서만 불린다. 이어폰 같은 런타임 일은 [`SoundPlan`] 자료로 넘기고 호스트가 되풀이한다 (v1 호스트는 비어 있어야 받는다).
//! - 블록이 없거나 실패하면 호스트가 내장 표(지금은 ALC298)나 일반 경로로 간다.
//!
//! 머리 80 바이트는 [`crate::DrvApi`] 와 같은 자리다 (표지·판·크기·종류·이름·`ids`…). `ids` 는 PCI 번호가 아니라 **코덱** 벤더:장치 (예 10EC:0298) 이다.
//! v1 자리는 영원히 바꾸지 않는다 (아래 검사가 지킨다).

use crate::{Ctx, DrvFiles, PciId};

/// 머리 다음, 함수 칸이 시작하는 자리 (`DrvApi` 와 같음)
pub const SOUND_FN_OFF: usize = 80;
/// v1 함수 칸 수 (`open` … `close`)
pub const SOUND_FNS: usize = 6;

/// 판정 점수: 이 코덱 것이 아님
pub const PROBE_NO: u32 = 0;
/// 코덱 벤더·장치만 맞음
pub const PROBE_VID: u32 = 50;
/// 벤더·장치·서브시스템까지 정확히 맞음
pub const PROBE_EXACT: u32 = 100;

/// `SoundHost::verb` 의 돌림값
pub const VERB_OK: i32 = 0;
/// 응답 없음 (코덱이 죽었거나 시간 초과) — 블록은 계속해도 된다
pub const VERB_NO_REPLY: i32 = -1;
/// 금지된 verb (스트림·형식·코덱 리셋 …)
pub const VERB_FORBIDDEN: i32 = -2;
/// 예산(verb 수·지연 합·시간)을 넘음 — 이 뒤 모든 호출은 곧바로 이 값
pub const VERB_BUDGET: i32 = -3;

/// `init` 한 번의 한도 (지금 최대 = ALC298 앰프 4개 켜기 524 verb 의 약 4 배)
pub const INIT_MAX_VERBS: u32 = 2048;
/// `init` 지연 합 (ms)
pub const INIT_MAX_DELAY_MS: u32 = 300;
/// `init` 벽시계 (ms)
pub const INIT_MAX_WALL_MS: u32 = 1000;
/// `close` 한도 (4개 끄기 = 56 verb)
pub const CLOSE_MAX_VERBS: u32 = 512;
/// `close` 지연 합 (ms)
pub const CLOSE_MAX_DELAY_MS: u32 = 200;
/// `delay_us` 한 번 최대 (µs, 넘으면 잘림)
pub const DELAY_MAX_US: u32 = 100_000;

/// 블록이 호스트에게 이 코덱을 알려 받는 정보 (하드웨어를 만지지 않고 본다)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodecInfo {
    /// 코덱 주소 (0..14)
    pub cad: u8,
    /// 오디오 기능 그룹 노드
    pub afg: u8,
    pub _pad: [u8; 2],
    /// 코덱 ID (벤더 16 + 장치 16)
    pub vid: u32,
    /// 서브시스템 ID (F20h)
    pub ssid: u32,
    /// 리비전 (모르면 0)
    pub rev: u32,
    /// GPIO 수 (모르면 0)
    pub gpio_count: u32,
}

/// 핀 하나 (v1 호스트는 `pick_pins`·`after_paths` 를 부르지 않는다 — 자리만)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinInfo {
    pub nid: u8,
    pub dev: u8,
    pub conn: u8,
    pub _pad: u8,
    pub config: u32,
    pub pincaps: u32,
}

/// verb 하나 (노드 + 20비트 내용)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerbC {
    pub nid: u8,
    pub _pad: [u8; 3],
    pub payload: u32,
}

/// 블록이 `init` 에서 호스트에게 넘기는 "자료" — 호스트가 나중에 자기 메모리에서 되풀이한다 (블록 코드는 다시 안 부름).
/// v1 호스트는 **비어 있는 것(개수 0)만** 받는다 (비어 있지 않으면 그 `init` 은 실패로 본다 — 아직 되풀이 길이 없으므로).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundPlan {
    /// 이어폰이 꽂힐 때
    pub hp_in: [VerbC; 16],
    pub hp_in_n: u32,
    pub _pad0: u32,
    /// 빠질 때
    pub hp_out: [VerbC; 16],
    pub hp_out_n: u32,
    pub _pad1: u32,
    pub reserved: [usize; 8],
}

impl SoundPlan {
    pub const EMPTY: SoundPlan = SoundPlan { hp_in: [VerbC { nid: 0, _pad: [0; 3], payload: 0 }; 16], hp_in_n: 0, _pad0: 0, hp_out: [VerbC { nid: 0, _pad: [0; 3], payload: 0 }; 16], hp_out_n: 0, _pad1: 0, reserved: [0; 8] };

    /// v1 호스트가 받을 수 있는 모양인가 (되풀이 자료 없음)
    pub fn is_empty(&self) -> bool {
        self.hp_in_n == 0 && self.hp_out_n == 0
    }
}

/// 호스트가 소리 블록에게 주는 함수 표 (v1). `DrvApi` 용 [`crate::HostApi`](MMIO·DMA·PCI)는 **주지 않는다** — verb 만 보낼 수 있다.
#[repr(C)]
pub struct SoundHost {
    /// [`crate::HOST_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<SoundHost>()`
    pub size: u32,
    pub _pad: u32,
    /// 모든 함수의 첫 인자로 되돌려 줄 값
    pub ctx: Ctx,
    /// verb 하나 (코덱 주소는 호스트가 고정 — 다른 코덱을 못 만진다). 0 = 됨(`resp` 에 응답), -1 = 응답 없음, -2 = 금지, -3 = 예산 끝
    pub verb: extern "efiapi" fn(ctx: Ctx, nid: u8, payload: u32, resp: *mut u32) -> i32,
    /// Realtek COEF 쓰기 (노드 0x20 에 5h 번호 → 4h 값, `hda.rs` 의 `coef()` 와 같은 순서). 돌림값은 `verb` 와 같다
    pub coef_write: extern "efiapi" fn(ctx: Ctx, index: u16, value: u16) -> i32,
    /// 마이크로초 기다림 (한 번 [`DELAY_MAX_US`] 로 잘림, 지연 합 예산에 든다)
    pub delay_us: extern "efiapi" fn(ctx: Ctx, us: u32),
    /// 단조 증가 ms 시계
    pub ms: extern "efiapi" fn(ctx: Ctx) -> u32,
    /// 단계 기록 한 줄 (UTF-8)
    pub log: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// 블록 안 패닉: 글을 남긴다 (돌아온 뒤 블록은 멈춘다)
    pub fatal: extern "efiapi" fn(ctx: Ctx, p: *const u8, len: usize),
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// 블록이 호스트에게 주는 함수 표 (v1). 함수는 모두 곧 돌아온다 (verb·지연은 호스트가 예산으로 막는다).
#[repr(C)]
pub struct SoundApi {
    /// [`crate::DRV_MAGIC`]
    pub magic: u32,
    pub abi_version: u32,
    /// `size_of::<SoundApi>()`
    pub size: u32,
    /// [`crate::CLASS_SOUND`]
    pub class: u32,
    /// 블록 판 번호 (`_v1` 의 1)
    pub drv_version: u32,
    pub _pad: u32,
    pub name: *const u8,
    pub name_len: usize,
    /// 맡는 **코덱** 벤더:장치 표 (이미지 안)
    pub ids: *const PciId,
    pub ids_len: usize,
    /// 0 (소리 블록은 MMIO 가 없다)
    pub bar: u32,
    /// 0
    pub dma_below_4g: u32,
    /// 0
    pub bar_uc_bytes: u64,
    /// 0 (DMA 없음)
    pub dma_bytes: u64,
    // ---- 소리 함수 (자리 80 부터)
    /// 호스트 표와 자료 파일을 받아 준비 (0 = 됨, 음수 = 못 함). 코덱은 아직 안 만진다.
    pub open: extern "efiapi" fn(host: *const SoundHost, files: *const DrvFiles) -> i32,
    /// 이 코덱이 내 것인가 ([`PROBE_NO`]·[`PROBE_VID`]·[`PROBE_EXACT`]). 하드웨어를 만지지 않는다(정보만 봄)
    pub probe: extern "efiapi" fn(c: *const CodecInfo) -> u32,
    /// AFG D0 직후, 위젯 훑기 전 (내장 표의 `on_open` 자리). 0 = 됨, 음수 = 못 함. `plan` 에 런타임 자료를 채울 수 있다
    pub init: extern "efiapi" fn(c: *const CodecInfo, plan: *mut SoundPlan) -> i32,
    /// 선택: 핀 고르기 손보기 (v1 호스트는 부르지 않는다, v1 블록은 0 을 돌려준다)
    pub pick_pins: extern "efiapi" fn(c: *const CodecInfo, pins: *const PinInfo, n: u32, order: *mut u8) -> u32,
    /// 선택: 핀·DAC 경로가 켜진 뒤 (v1 호스트는 부르지 않는다, v1 블록은 0)
    pub after_paths: extern "efiapi" fn(c: *const CodecInfo, used: *const PinInfo, n: u32) -> i32,
    /// 끝낼 때, 핀을 끈 뒤 (내장 표의 `on_close` 자리 — 앰프 끄기). 0 = 됨
    pub close: extern "efiapi" fn(c: *const CodecInfo) -> i32,
    /// 다음 판을 위한 빈 칸 (0)
    pub reserved: [usize; 16],
}

/// 블록 안의 소리 verb 를 막는 규칙 (호스트의 `verb` 안에서 쓴다): 스트림·채널(706h·F06h 쓰기), 변환기 형식(2h), 채널 수(72Dh), 디지털 변환기(70Dh), 코덱 리셋(7FFh).
/// 읽기(Fxxh)와 GPIO·COEF·EAPD·핀 제어·전원·앰프(3h)·핀 기본 설정·연결 선택 등은 허용.
pub const fn verb_forbidden(payload: u32) -> bool {
    let p = payload & 0xF_FFFF;
    if p >> 16 == 0x2 {
        return true; // 변환기 형식
    }
    matches!(p >> 8, 0x706 | 0x72D | 0x70D | 0x7FF)
}

/// 블록이 코덱에게 verb 를 보내는 길 (호스트 쪽 구현이 막고 세어 준다). `cad`·`afg` 는 구현이 고정한다.
pub trait BlockIo {
    /// verb 하나. `Some(응답)` / `None` = 응답 없음
    fn verb(&mut self, nid: u8, payload: u32) -> Option<u32>;
    /// 마이크로초 기다림
    fn delay_us(&mut self, us: u32);
    /// 단조 ms
    fn ms(&mut self) -> u32;
    /// 기록 한 줄
    fn log(&mut self, _line: &str) {}
}

/// 블록을 부른 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockResult {
    /// 이 코덱 것이 아님 (`probe` 0) — 내장 표로
    NotMine,
    /// 블록이 준비를 끝냄 — 내장 표는 쓰지 않는다
    Done,
    /// 블록이 못 함 (음수·예산 넘김·패닉) — 호스트가 내장 표로 돌아간다
    Failed,
}

/// 호스트의 HDA 쪽이 "블록에게 먼저 묻기" 에 쓰는 손잡이. 블록이 없는 호스트(시험)는 이것을 안 건다.
pub trait SoundHook: Sync {
    /// AFG D0 직후 (`probe` → `init`)
    fn init(&self, c: &CodecInfo, io: &mut dyn BlockIo) -> BlockResult;
    /// 끝낼 때 (`close`)
    fn close(&self, c: &CodecInfo, io: &mut dyn BlockIo) -> BlockResult;
}

// ---------------------------------------------------------------- v1 자리 못 박기 (바뀌면 빌드가 멈춘다)
const _: () = {
    assert!(core::mem::size_of::<CodecInfo>() == 20);
    assert!(core::mem::size_of::<PinInfo>() == 12);
    assert!(core::mem::size_of::<VerbC>() == 8);
    assert!(core::mem::size_of::<SoundPlan>() == 16 * 8 + 8 + 16 * 8 + 8 + 8 * 8);
    assert!(core::mem::offset_of!(SoundHost, ctx) == 16);
    assert!(core::mem::offset_of!(SoundHost, verb) == 24);
    assert!(core::mem::offset_of!(SoundHost, fatal) == 24 + 8 * 5);
    assert!(core::mem::size_of::<SoundHost>() == 24 + 8 * 6 + 8 * 16);
    assert!(core::mem::offset_of!(SoundApi, class) == 12);
    assert!(core::mem::offset_of!(SoundApi, name) == 24);
    assert!(core::mem::offset_of!(SoundApi, ids) == 40);
    assert!(core::mem::offset_of!(SoundApi, open) == SOUND_FN_OFF);
    assert!(core::mem::offset_of!(SoundApi, close) == SOUND_FN_OFF + 8 * (SOUND_FNS - 1));
    assert!(core::mem::size_of::<SoundApi>() == SOUND_FN_OFF + 8 * SOUND_FNS + 8 * 16);
    // 머리는 DrvApi 와 같은 자리
    assert!(core::mem::offset_of!(SoundApi, bar) == core::mem::offset_of!(crate::DrvApi, bar));
    assert!(core::mem::offset_of!(SoundApi, dma_bytes) == core::mem::offset_of!(crate::DrvApi, dma_bytes));
};


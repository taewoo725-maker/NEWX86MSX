// made in Kim.T.W. 수정일 : 2026-12-27
//! 제품판 부팅 도우미 — 시험판 [`bootlog`](bootlog.rs)(feature `diag`)과 같은 이름의 함수를 가진, 진단이 빠진 판.
//!
//! 기억속에규칙 4장: 부팅 단계 기록·진행 화면·패닉 큰 글씨 화면·멈춤 감시 화면·지난 부팅 기록(UEFI 변수)·안전 모드·시험용 후크는
//! 시험판에만 있다. 여기 남는 것은 emu 로서 필요한 것뿐이다.
//! - 소리 멈춤 감시 타이머(100 ms 마다 `hal::hda::hda_watch` — 메인 고리가 멈추면 소리 링을 0 으로 채워 되풀이 소리를 막는 안전 동작)
//! - 부팅 경고는 화면에 내지 않음 (제품판은 점검·오류 글 없음 — 마스터님 2026-12-17)
//! - 패닉: 소리 멈춤 + 정지 (최소)
//!
//! `diag_stage`·`diag_note` 는 빈 함수라(인라인) 부르는 쪽의 글 만들기도 컴파일러가 지운다.
#![allow(unsafe_code)] // 펌웨어 타이머 알림 함수

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use hal::BspToken;
use hal::uefi::gop::{Gop, ModeNow};

pub const SKIP_WC: u32 = 2;
pub const SKIP_SOUND: u32 = 4;

static TSC_HZ: AtomicU64 = AtomicU64::new(0);
/// 첫 MSX 프레임이 나왔다 — 그 뒤 경고는 화면 알림(`shell::wnote`)이 맡는다
static RUN: AtomicBool = AtomicBool::new(false);
static BSP_APIC: AtomicU32 = AtomicU32::new(u32::MAX);

fn apic_id() -> u32 {
    // CPUID 는 부작용이 없다.
    let r = core::arch::x86_64::__cpuid(1);
    r.ebx >> 24
}

/// 시작 때 한 번: 소리 멈춤 감시 타이머를 건다.
pub fn init(t: &BspToken) {
    BSP_APIC.store(apic_id(), Ordering::Relaxed);
    hal::uefi::timer_start(t, 100, tick);
}

/// TSC 주파수를 알게 된 뒤 (소리 멈춤 감시에 필요)
pub fn set_tsc_hz(hz: u64) {
    TSC_HZ.store(hz, Ordering::Relaxed);
}

/// 제품판: 기록 파일이 없다
#[inline(always)]
pub fn configure(_file_on: bool) {}

/// 제품판: 진행 화면이 없다
#[inline(always)]
pub fn screen_changed(_g: Gop, _mn: ModeNow) {}

/// 제품판: 단계 기록이 없다 — 부팅 타이틀에만 "한 단계 나아갔다"고 알린다 (방이 조금 밝아진다)
#[inline(always)]
pub fn diag_stage(_name: &str) {
    crate::titleboot::stage();
}

/// 제품판: 단계 기록이 없다 — 부팅 타이틀에만 알린다
#[inline(always)]
pub fn diag_stage_risky(_name: &str) {
    crate::titleboot::stage();
}

/// 제품판: 설명 줄이 없다 (`format_args!` 는 만들어지기만 하고 쓰이지 않아 지워진다)
#[inline(always)]
pub fn diag_note(_args: core::fmt::Arguments<'_>) {}

/// 진단판 전용 기다림 기록의 빈 판 (제품판)
pub fn diag_waited(_since: u64, _what: &str) {}

/// 제품판: 부팅 볼륨 쓰기 여부를 볼 기록 파일이 없다
#[inline(always)]
pub fn diag_fs_busy(_ok: bool) {}

/// 제품판: 넘겨받은 뒤 이어 쓸 기록 파일이 없다
#[inline(always)]
pub fn late_begin() {}

/// 제품판: 기록 머리가 없다
#[inline(always)]
pub fn note_no_io_core() {}

/// 제품판: 안전 모드가 없다
#[inline(always)]
pub fn skip(_flag: u32) -> bool {
    false
}

/// 제품판은 점검·오류 글을 화면에 내지 않음 (마스터님 2026-12-17). 부르는 쪽이 시험판과 같도록 이름만 둠.
pub fn diag_warn(_args: core::fmt::Arguments<'_>) {}

/// 경고를 다시 보여 주며 기다리는 것도 시험판만
pub fn hold_warnings(_t: &BspToken, _secs: u32) {}

/// 첫 MSX 프레임이 나왔다
/// 실행 중 멈춤 감시는 시험판 전용
#[inline(always)]
pub fn run_beat(_at: u32) {}

/// 제품판에는 멈춤 띠가 없다
pub fn take_band_clear() -> bool {
    false
}
pub fn alive_msx(_cycles: u64, _paused: bool) {}
pub fn alive_ps2() {}
/// 시험판의 "USB 를 기다리는 중" 표시 (제품판은 아무것도 안 함)
pub fn usb_wait(_on: bool) {}

pub fn rec(_args: core::fmt::Arguments<'_>) {}
pub fn rec_now(_args: core::fmt::Arguments<'_>) {}
pub fn rec_soft(_args: core::fmt::Arguments<'_>) {}

pub fn boot_ok() {
    RUN.store(true, Ordering::Relaxed);
}

/// 끝내기(F10 → 끝내기): 소리를 멈춘다
pub fn exit_ok() {
    hal::hda::hda_stop();
}

/// 제품판 패닉 처리기 본체 (최소): 소리 되풀이를 막고 멈춘다.
pub fn panic_report(_info: &core::panic::PanicInfo<'_>) -> ! {
    hal::hda::hda_stop();
    loop {
        core::hint::spin_loop();
    }
}

/// 펌웨어 타이머(100 ms): 소리 멈춤 감시(≈167 ms) — 메인 고리가 멈추면 링만 0 으로 채워 되풀이 소리를 막는다
extern "efiapi" fn tick(_ev: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) {
    hal::hda::hda_watch(TSC_HZ.load(Ordering::Relaxed));
}


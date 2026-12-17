// made in Kim.T.W. 수정일 : 2026-12-04
//! 제품판 부팅 도우미 — 시험판 [`bootlog`](bootlog.rs)(feature `diag`)과 같은 이름의 함수를 가진, 진단이 빠진 판.
//!
//! 기억속에규칙 4장: 부팅 단계 기록·진행 화면·패닉 큰 글씨 화면·멈춤 감시 화면·지난 부팅 기록(UEFI 변수)·안전 모드·시험용 후크는
//! 시험판에만 있다. 여기 남는 것은 emu 로서 필요한 것뿐이다.
//! - 소리 멈춤 감시 타이머(100 ms 마다 `hal::hda::hda_watch` — 메인 고리가 멈추면 소리 링을 0 으로 채워 되풀이 소리를 막는 안전 동작)
//! - 사용자에게 알릴 부팅 경고(요청한 기종을 못 읽어 C-BIOS 로 시작함 등): 펌웨어 글 화면에 쓰고, 첫 MSX 프레임 앞에서 몇 초 다시 보여 줌
//! - 패닉: 소리 멈춤 + 정지 (최소)
//!
//! `diag_stage`·`diag_note` 는 빈 함수라(인라인) 부르는 쪽의 글 만들기도 컴파일러가 지운다.
#![allow(unsafe_code)] // 패닉 처리기가 쓰는 BspToken 다시 만들기와 부팅 경고 칸 — 메인 고리 밖(패닉)에서도 보는 전역

use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use hal::BspToken;
use hal::uefi::gop::{Gop, ModeNow};

pub const SKIP_WC: u32 = 2;
pub const SKIP_SOUND: u32 = 4;

static TSC_HZ: AtomicU64 = AtomicU64::new(0);
/// 첫 MSX 프레임이 나왔다 — 그 뒤 경고는 화면 알림(`shell::wnote`)이 맡는다
static RUN: AtomicBool = AtomicBool::new(false);
static BSP_APIC: AtomicU32 = AtomicU32::new(u32::MAX);

/// 부팅 경고 몇 줄 (첫 프레임 앞에서 다시 보여 줄 것)
const WARN_N: usize = 6;
const WARN_LEN: usize = 160;
struct Warns {
    b: [[u8; WARN_LEN]; WARN_N],
    len: [usize; WARN_N],
    n: usize,
}
struct Cell(core::cell::UnsafeCell<Warns>);
// SAFETY: 메인 코어(BSP)만 만진다(`tok` 이 다른 코어를 거른다). 타이머 알림은 이것을 건드리지 않는다.
unsafe impl Sync for Cell {}
static WARNS: Cell = Cell(core::cell::UnsafeCell::new(Warns {
    b: [[0; WARN_LEN]; WARN_N],
    len: [0; WARN_N],
    n: 0,
}));

fn apic_id() -> u32 {
    // CPUID 는 부작용이 없다.
    let r = core::arch::x86_64::__cpuid(1);
    r.ebx >> 24
}

/// 메인 코어에서만 열쇠를 준다
fn tok() -> Option<BspToken> {
    let b = BSP_APIC.load(Ordering::Relaxed);
    if b != u32::MAX && b != apic_id() {
        return None;
    }
    // SAFETY: 메인 코어(진입점과 같은 코어)에서만 만든다. `BspToken` 은 상태가 없는 열쇠.
    Some(unsafe { BspToken::new() })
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

/// 제품판: 단계 기록이 없다
#[inline(always)]
pub fn diag_stage(_name: &str) {}

/// 제품판: 단계 기록이 없다
#[inline(always)]
pub fn diag_stage_risky(_name: &str) {}

/// 제품판: 설명 줄이 없다 (`format_args!` 는 만들어지기만 하고 쓰이지 않아 지워진다)
#[inline(always)]
pub fn diag_note(_args: core::fmt::Arguments<'_>) {}

/// 제품판: 부팅 볼륨 쓰기 여부를 볼 기록 파일이 없다
#[inline(always)]
pub fn diag_fs_busy(_ok: bool) {}

/// 제품판: 넘겨받은 뒤 이어 쓸 기록 파일이 없다
#[inline(always)]
pub fn late_begin() {}

/// 제품판: 안전 모드가 없다
#[inline(always)]
pub fn skip(_flag: u32) -> bool {
    false
}

/// 사용자에게 알릴 부팅 경고: 첫 프레임 전이면 펌웨어 글 화면에 쓰고 모아 둔다. 그 뒤(실행 중)에는 화면 알림(`wnote`)이 따로 알리므로 아무것도 안 함.
pub fn diag_warn(args: core::fmt::Arguments<'_>) {
    if RUN.load(Ordering::Relaxed) {
        return;
    }
    let Some(t) = tok() else { return };
    // SAFETY: 위 `Cell` 의 약속(메인 코어 전용).
    let w = unsafe { &mut *WARNS.0.get() };
    if w.n < WARN_N {
        let mut c = Cut {
            b: &mut w.b[w.n],
            n: 0,
        };
        let _ = c.write_fmt(args);
        w.len[w.n] = c.n;
        w.n += 1;
    }
    let mut con = hal::uefi::Console::new(&t);
    let _ = con.write_str("! ");
    let _ = con.write_fmt(args);
    let _ = con.write_str("\n");
}

/// 첫 MSX 프레임 직전: 경고가 있었으면 글 화면에 다시 모아 몇 초 보여 준다(키를 누르면 바로 넘어감). 경고가 없으면 아무것도 안 함.
pub fn hold_warnings(t: &BspToken, secs: u32) {
    // SAFETY: 위 `Cell` 의 약속(메인 코어 전용).
    let w = unsafe { &*WARNS.0.get() };
    if w.n == 0 || RUN.load(Ordering::Relaxed) {
        return;
    }
    hal::uefi::clear_screen(t);
    {
        let mut con = hal::uefi::Console::new(t);
        let _ = con.write_str("X86MSX WARNING\n\n");
        for i in 0..w.n {
            let _ = con.write_str(core::str::from_utf8(&w.b[i][..w.len[i]]).unwrap_or("?"));
            let _ = con.write_str("\n\n");
        }
        let _ = con.write_str("(the boot continues in a few seconds - any key to skip)\n");
    }
    for _ in 0..secs * 10 {
        hal::uefi::stall(t, 100_000);
        if hal::uefi::read_key(t).is_some() {
            break;
        }
    }
}

/// 첫 MSX 프레임이 나왔다
/// 실행 중 멈춤 감시는 시험판 전용
#[inline(always)]
pub fn run_beat(_at: u32) {}
pub fn alive_msx(_cycles: u64, _paused: bool) {}
pub fn alive_ps2() {}
/// 시험판의 "USB 를 기다리는 중" 표시 (제품판은 아무것도 안 함)
pub fn usb_wait(_on: bool) {}

pub fn rec(_args: core::fmt::Arguments<'_>) {}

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

/// 넘치면 자르는 글 모으개
struct Cut<'a> {
    b: &'a mut [u8; WARN_LEN],
    n: usize,
}
impl Write for Cut<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for (i, ch) in s.char_indices() {
            let k = ch.len_utf8();
            if self.n + k > self.b.len() {
                break;
            }
            self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[i..i + k]);
            self.n += k;
        }
        Ok(())
    }
}

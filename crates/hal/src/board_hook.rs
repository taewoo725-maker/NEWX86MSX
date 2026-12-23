// made in Kim.T.W. 수정일 : 2026-12-23
//! 기종 특수 처리(BOARD 블록)와 내장 처리 사이의 연결부 — 순수 코드라 PC(호스트)에서 시험한다.
//!
//! 규칙: "블록에 먼저 묻고, 블록이 없거나 못 하면 지금의 내장 처리". 내장 처리는 이 파일의 순수 함수([`off_sequence`]·[`heat_next`])로 옮겨 두었고
//! `uefi.rs` 가 그것을 부른다(순서·값은 옛 코드와 같다 — `tests` 가 포트 쓰기 순서를 못 박는다).
//! 블록은 부팅 때 `shell` 이 고르고 [`BoardHooks`] 표로 알려 준다. 안 알리면(블록 없음) 모든 것이 옛날과 똑같다.
//!
//! 블록을 부르는 자리는 **끝내기(`power_off`)·1 초 열 확인(`heat_guard`)·무선 켜기** 셋뿐이다. 모든 코어의 쉬는 길(`cap_apply`)·프레임 고리는 부르지 않는다.
use core::sync::atomic::{AtomicPtr, Ordering};

/// 직접 끄기에 쓸 ACPI 값 (FADT 와 DSDT `_S5_` 에서 모은 것)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffInfo {
    pub smi: u16,
    pub enable: u8,
    pub evt: [u16; 2],
    pub evt_len: u8,
    pub cnt: [u16; 2],
    pub gpe: [u16; 2],
    pub gpe_len: [u8; 2],
    pub slp: (u8, u8),
}

/// 포트 입출력 + 기다림 (실기는 x86 포트·펌웨어 Stall, 시험은 기록하는 가짜)
pub trait PortIo {
    fn inw(&mut self, port: u16) -> u16;
    fn outw(&mut self, port: u16, v: u16);
    fn outb(&mut self, port: u16, v: u8);
    fn stall_us(&mut self, us: u32);
}

/// 내장 직접 끄기가 마지막에 기다리는 시간 (펌웨어 끄기로 가기 전)
pub const BUILTIN_WAIT_US: u32 = 2_000_000;

/// 직접 끄는 순서 (옛 `uefi::acpi_off` 와 같다): ACPI 켜기 → 깨우기 신호(PM1·GPE) 끄고 지우기 → SLP_TYP|SLP_EN → `wait_us` 기다림.
pub fn off_sequence(io: &mut dyn PortIo, a: &OffInfo, wait_us: u32) {
    if io.inw(a.cnt[0]) & 1 == 0 && a.smi != 0 && a.enable != 0 {
        io.outb(a.smi, a.enable);
        for _ in 0..300 {
            if io.inw(a.cnt[0]) & 1 != 0 {
                break;
            }
            io.stall_us(10_000);
        }
    }
    // 켜져 있는 깨우기 신호가 있으면 꺼지자마자 다시 켜진다
    for &e in a.evt.iter().filter(|&&p| p != 0 && a.evt_len >= 4) {
        io.outw(e + u16::from(a.evt_len / 2), 0);
        io.outw(e, 0xFFFF);
    }
    for (&g, &n) in a.gpe.iter().zip(&a.gpe_len).filter(|&(&g, &n)| g != 0 && n >= 2) {
        for i in 0..u16::from(n / 2) {
            io.outb(g + u16::from(n / 2) + i, 0);
            io.outb(g + i, 0xFF);
        }
    }
    for (&c, typ) in a.cnt.iter().zip([a.slp.0, a.slp.1]).filter(|&(&c, _)| c != 0) {
        let v = (io.inw(c) & !(7 << 10) & !(1 << 13)) | (u16::from(typ) << 10);
        io.outw(c, v);
        io.outw(c, v | (1 << 13));
    }
    io.stall_us(wait_us);
}

/// 열 막기 문턱 (옛 `heat_guard` 상수): 65℃ 이상 -4, 55℃ 이상 -2, 48℃ 아래 +1
pub const HEAT_HI_C: i32 = 65;
pub const HEAT_MID_C: i32 = 55;
pub const HEAT_LO_C: i32 = 48;
/// 상한의 바닥: 소리(음원 합성)가 밀리지 않게 2.0 GHz 아래로는 내리지 않는다
pub const CAP_FLOOR: u32 = 20;

/// 내장 열 막기 한 걸음: 지금 상한 `now` 에서 다음 상한 (`CAP_FLOOR..=top`)
pub fn heat_next(temp: i32, now: u32, top: u32) -> u32 {
    if temp >= HEAT_HI_C {
        now.saturating_sub(4)
    } else if temp >= HEAT_MID_C {
        now.saturating_sub(2)
    } else if temp < HEAT_LO_C {
        now + 1
    } else {
        now
    }
    .clamp(CAP_FLOOR, top)
}

/// 펌웨어가 기본 속도보다 낮은 배수에 묶어 둔 CPU 를 풀 때의 한 걸음 (`stock` = 펌웨어가 준 배수, `top` = 터보 최고).
/// 65℃ 까지 +2 씩 올리고, 72℃ 부터 -2, 80℃ 부터 -4. 펌웨어가 준 값 아래로는 안 내림
pub fn boost_next(temp: i32, now: u32, stock: u32, top: u32) -> u32 {
    let n = match temp {
        80.. => now.saturating_sub(4),
        72.. => now.saturating_sub(2),
        66.. => now,
        _ => now + 2,
    };
    n.min(top).max(stock)
}

/// 풀어 줄 CPU 인가: 지금 배수(`status`)와 펌웨어가 정한 배수(`ctl`)가 모두 기본 배수(`base`)보다 낮고, 최고 배수가 기본 이상
pub fn boost_wanted(status: u32, ctl: u32, base: u32, top: u32) -> bool {
    (8..base).contains(&status) && (8..base).contains(&ctl) && base <= top && top <= 80
}

/// 블록이 끝내기에서 한 일
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookOff {
    /// 순서를 끝까지 했다 (돌아왔다면 안 꺼진 것 → 내장 순서는 건너뛰고 펌웨어 끄기로)
    Done,
    /// 이 PC 일이 아니거나 실패 → 내장 순서로
    NotMine,
}

/// 끝내기 함수: `(직접 끄기 값, 기다릴 ms)`
pub type PowerOffFn = fn(&OffInfo, u32) -> HookOff;
/// 열 확인 함수: `(온도, 지금 상한, 최고 배수, 바닥)` → 새 상한 (None = 코어 기본)
pub type ThermalFn = fn(i32, u32, u32, u32) -> Option<u32>;

/// 부팅 때 고른 BOARD 블록을 코어에 알리는 표. 함수는 평범한 Rust 함수 (블록 호출·값 확인은 `shell` 쪽 연결부가 한다)
#[derive(Clone, Copy)]
pub struct BoardHooks {
    /// 블록 계획의 끄기 방식: 0 = 블록이 정하지 않음 (내장 표가 정함), 그 밖 = 직접 끄기 길
    pub off_mode: u32,
    /// 직접 끄고 기다릴 ms (0 = 기본 2000, 최대 10000)
    pub off_wait_ms: u32,
    /// 끝내기: 블록에게 직접 끄기를 시킨다
    pub power_off: Option<PowerOffFn>,
    /// 열 확인: `(온도, 지금 상한, 최고 배수, 바닥)` → 새 상한 (None = 코어 기본)
    pub thermal: Option<ThermalFn>,
    /// 무선 스위치: 0 = 읽기, 1 = 켜기 → 켜져 있음 1·꺼짐 0·모름 음수
    pub wifi_switch: Option<fn(u32) -> i32>,
}

static HOOKS: AtomicPtr<BoardHooks> = AtomicPtr::new(core::ptr::null_mut());

/// 고른 블록을 알린다 (부팅 때 메인 코어, 프로그램 끝까지 산다)
pub fn set_hooks(h: &'static BoardHooks) {
    HOOKS.store(core::ptr::from_ref(h).cast_mut(), Ordering::Release);
}

/// 알린 블록을 잊는다 (시험·되돌리기용)
pub fn clear_hooks() {
    HOOKS.store(core::ptr::null_mut(), Ordering::Release);
}

fn hooks() -> Option<&'static BoardHooks> {
    let p = HOOKS.load(Ordering::Acquire);
    // SAFETY: `set_hooks` 가 넣은 `&'static BoardHooks` 이거나 널
    unsafe { p.as_ref() }
}

/// 직접 끄는 PC 인가: 블록이 그렇다고 했거나, 내장 표(`builtin`: LG 1854·Lenovo 17AA)가 그렇다고 하면 참.
/// 블록은 더하기만 한다 — 내장 표를 뺄 수는 없다 (실기에서 증명되기 전까지 내장은 같은 판의 대비책).
pub fn direct_off_wanted(builtin: bool) -> bool {
    builtin || hooks().is_some_and(|h| h.off_mode != 0)
}

/// 블록에게 직접 끄기를 시킨다. 블록이 순서를 했으면 `true` (그러면 내장 순서는 건너뛴다).
pub fn run_block_off(a: &OffInfo) -> bool {
    let Some(h) = hooks() else { return false };
    let Some(f) = h.power_off else { return false };
    let ms = if h.off_wait_ms == 0 { BUILTIN_WAIT_US / 1000 } else { h.off_wait_ms.min(10_000) };
    f(a, ms) == HookOff::Done
}

/// 열 확인 한 걸음: 블록이 값을 주면 확인(`CAP_FLOOR..=top`, 한 걸음에 ±4 이내)해서 쓰고, 아니면 내장 [`heat_next`].
pub fn next_cap(temp: i32, now: u32, top: u32) -> u32 {
    if let Some(f) = hooks().and_then(|h| h.thermal)
        && let Some(n) = f(temp, now, top, CAP_FLOOR)
        && (CAP_FLOOR..=top).contains(&n)
        && n.abs_diff(now) <= 4
    {
        return n;
    }
    heat_next(temp, now, top)
}

/// 무선 스위치를 블록으로 켠다. `Some(true)` = 켜져 확인됨, `Some(false)` = 블록이 해 봤지만 못 켬 (내장 방법을 또 돌리지 않는다 — 같은 EC 를 두 번 기다리지 않게),
/// `None` = 블록이 없거나 할 수 없음 (내장 방법이 그대로 한다)
pub fn wifi_switch_on() -> Option<bool> {
    let f = hooks()?.wifi_switch?;
    match f(1) {
        1 => Some(true),
        0 => Some(false),
        _ => None,
    }
}


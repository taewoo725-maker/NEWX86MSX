// made in Kim.T.W. 수정일 : 2026-12-19
//! 터치패드 블록(TOUCH 종류 .DRV)을 붙박이 I2C 터치패드 길에 붙이는 순수한 부분 — "블록 먼저, 안 되면 붙박이" 고르기, 걸음 돌리기, 지킴이.
//! 레지스터를 만지는 쪽(`uefi::i2ctp`)과 블록을 올리는 쪽(`drvmgr::touch`)은 `drvabi::touch` 의 약속만 본다. 호스트에서 시험한다.
//!
//! - [`pick`]: 블록 쪽에 묻고 되면 블록, 안 되면(블록 없음·켜기 실패) 붙박이 — 같은 부팅 안에서 바로 이어 붙박이를 쓴다.
//! - [`drive`]: 블록의 `step` 을 부르는 고리 — 시간 한도가 있고, 메인 코어(IO 코어 없음)에서도 한 프레임에 쓰는 시간이 작다.
//! - [`Guard`]: 걸음이 자꾸 한도를 넘으면(10 초 안에 50 번) 블록을 멈추고 붙박이로 돌린다.

use crate::tpcore::Stat;
use drvabi::touch::{STEP_BUSY, STEP_DEAD, STEP_MOVE, TouchAttach, TouchEngine, TouchHw, TouchInfo, TouchMove, TouchSource, TouchStat};

/// 걸음 하나의 시간 한도 (마이크로초) — IO 코어 길과 메인 길이 같다
pub const BUDGET_US: u32 = 200;
/// 메인 코어가 한 프레임에 블록 걸음을 부르는 최대 횟수·최대 시간 (마이크로초) — 읽기가 이어질 때만 더 부른다
pub const MAIN_MAX_CALLS: u32 = 8;
pub const MAIN_MAX_US: u64 = 400;
/// 지킴이: 이 시간(마이크로초) 안에 한도를 넘긴 걸음이 이만큼 되면 멈춘다
pub const GUARD_WINDOW_US: u64 = 10_000_000;
pub const GUARD_LIMIT: u32 = 50;

/// 블록을 쓰나, 붙박이를 쓰나
pub enum Pick {
    Block(&'static mut dyn TouchEngine, TouchInfo),
    /// 붙박이로 — 0 = 블록 쪽이 없음, 음수 = 블록이 못 켜져서 (`PROBE_*`)
    BuiltIn(i32),
}

/// 블록 먼저 묻는다
pub fn pick(src: Option<&dyn TouchSource>, att: &TouchAttach, hw: &'static dyn TouchHw) -> Pick {
    let Some(src) = src else { return Pick::BuiltIn(0) };
    match src.attach(att, hw) {
        Ok((e, info)) => Pick::Block(e, info),
        Err(c) => Pick::BuiltIn(if c < 0 { c } else { -1 }),
    }
}

/// 블록 통계를 붙박이 통계 모양으로
pub fn stat_of(s: &TouchStat) -> Stat {
    Stat {
        polls: s.polls,
        idle: s.idle,
        reports: s.reports,
        errors: s.errors,
        short: s.short,
        same: s.same,
        other: s.other,
        moved: s.moved,
        last: s.last,
        max_kt: s.max_kt,
        max_step_kt: s.max_step_kt,
        pin: s.pin,
        pol: s.pol,
        reg: (s.reg_valid != 0).then_some(s.reg),
        io: s.io != 0,
        period_us: s.period_us,
    }
}

/// 걸음 고리. 새 움직임이 나올 때마다 `push` 를 부르고, 블록이 죽었으면(`STEP_DEAD`) `true` 를 돌려준다.
/// `calls` 번까지, 그리고 `max_us` 마이크로초(`clock` 은 TSC 틱, `tpu` 틱/마이크로초)를 넘기기 전까지만 — 읽기가 이어질 때(`STEP_BUSY`)만 되풀이한다.
/// 걸음마다 쓴 시간을 `on_step(마이크로초)` 로 알린다 (지킴이 용).
pub fn drive(
    e: &mut dyn TouchEngine,
    calls: u32,
    max_us: u64,
    tpu: u64,
    mut clock: impl FnMut() -> u64,
    mut push: impl FnMut(&TouchMove),
    mut on_step: impl FnMut(u64),
) -> bool {
    let t0 = clock();
    let tpu = tpu.max(1);
    for _ in 0..calls.max(1) {
        let s0 = clock();
        let mut mv = TouchMove::default();
        let f = e.step(BUDGET_US, &mut mv);
        let s1 = clock();
        on_step(s1.wrapping_sub(s0) / tpu);
        if f & STEP_DEAD != 0 {
            return true;
        }
        if f & STEP_MOVE != 0 {
            push(&mv);
        }
        if f & STEP_BUSY == 0 || s1.wrapping_sub(t0) / tpu >= max_us {
            break;
        }
    }
    false
}

/// 지킴이: 한도(`BUDGET_US` 의 2 배)를 넘긴 걸음을 센다
#[derive(Clone, Copy, Default)]
pub struct Guard {
    start: u64,
    n: u32,
    pub total_over: u32,
}

impl Guard {
    /// 걸음 하나가 `elapsed_us` 걸렸다. 멈춰야 하면 `true`
    pub fn note(&mut self, elapsed_us: u64, now_us: u64) -> bool {
        if elapsed_us <= u64::from(BUDGET_US) * 2 {
            return false;
        }
        self.total_over = self.total_over.wrapping_add(1);
        if self.n == 0 || now_us.wrapping_sub(self.start) > GUARD_WINDOW_US {
            (self.start, self.n) = (now_us, 0);
        }
        self.n += 1;
        self.n >= GUARD_LIMIT
    }
}


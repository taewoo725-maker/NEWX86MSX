// made in Kim.T.W. 수정일 : 2026-12-13
//! MIDI 합성을 일꾼 코어에 **기다리지 않고** 맡기는 다리 ([`msx_core::msx::Fork::spawn`] ↔ [`rt_sched::Pool::spawn_job`]).
//!
//! MSX 보호(CLAUDE.md 1·2번): MIDI 음원이 느려도 MSX 프레임은 음원을 기다리지 않는다. 맡긴 일은 일꾼이 쥔 동안 메인이 그 값을 만지지 않는 약속(`Fork::spawn` 문서)이다.
#![allow(unsafe_code)] // 수명을 지운 일 포인터 하나를 일꾼에 건넴 — 맡긴 일이 끝나기(poll)나 거두기(cancel) 전에는 메인이 그 일을 만지지 않는다
// 이 파일에 쓰는 unsafe 는 모두 위 한 줄(일 포인터)과 정적 칸(`Cell`)뿐이다

use core::cell::UnsafeCell;
use msx_core::msx::Job;
use hal::BspToken;
use rt_sched::{AsyncJob, Pool};

/// 일꾼에 건네는 일 한 칸: 수명을 지운 일 포인터
struct Adapter {
    p: Option<*mut (dyn Job + 'static)>,
}

// SAFETY: 포인터가 가리키는 일(`Job`)은 `Send` 이고, 맡긴 동안 메인이 만지지 않는다(`Fork::spawn` 약속).
unsafe impl Send for Adapter {}

impl AsyncJob for Adapter {
    fn run(&mut self) {
        if let Some(p) = self.p {
            // SAFETY: `spawn` 이 넘긴 살아 있는 일이고, 메인은 끝(poll)·거둠(cancel) 전에 이를 만지지 않는다.
            unsafe { (*p).run() }
        }
    }
}

/// 칸마다 하나씩 (일꾼이 돌리는 동안 주소가 그대로여야 해서 정적). 한 칸에 일이 둘 겹치지 않는다(`spawn_job` 이 바쁜 칸을 거절).
struct Cells(UnsafeCell<[Adapter; rt_sched::JOIN_SLOTS]>);

// SAFETY: 메인 코어가 `spawn` 때만 쓰고, 그때 칸은 비어 있다(풀이 확인). 일꾼은 맡긴 뒤 자기 칸의 포인터로 읽기만 한다.
unsafe impl Sync for Cells {}

static CELLS: Cells = Cells(UnsafeCell::new([const { Adapter { p: None } }; rt_sched::JOIN_SLOTS]));

/// `job` 을 `slot` 의 일꾼에 맡긴다. 못 맡기면(일꾼 없음·칸 참) `false`.
pub fn spawn(pool: &Pool, t: &BspToken, slot: usize, job: &mut dyn Job) -> bool {
    if slot >= rt_sched::JOIN_SLOTS {
        return false;
    }
    // SAFETY: 수명만 지운다. 일은 `MidiPipe` 처럼 한 자리에 고정된 값이고, 끝나기(poll)·거두기(cancel) 전에 옮기거나 버려지지 않는다.
    let p: *mut (dyn Job + 'static) = unsafe { core::mem::transmute::<&mut dyn Job, *mut (dyn Job + 'static)>(job) };
    // SAFETY: 위와 같은 까닭으로 포인터는 일이 끝날 때까지 유효하고, 칸이 비어 있을 때만 쓴다 (바쁜 칸이면 풀이 거절하고 칸 값은 안 쓰임).
    unsafe {
        let cell = &mut (*CELLS.0.get())[slot];
        if !pool_slot_free(pool, t, slot) {
            return false;
        }
        cell.p = Some(p);
        let ok = pool.spawn_job(t, slot, cell as *mut Adapter as *mut (dyn AsyncJob + 'static));
        if !ok {
            cell.p = None;
        }
        ok
    }
}

/// 칸이 비어 있나 (끝난 일이 거두어졌거나 맡긴 일이 없음) — 바쁘면 칸의 포인터를 덮어쓰면 안 된다
fn pool_slot_free(pool: &Pool, t: &BspToken, slot: usize) -> bool {
    pool.poll_job(t, slot)
}

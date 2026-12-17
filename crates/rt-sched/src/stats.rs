// made in Kim.T.W. 수정일 : 2026-11-24
//! 통계 내보내기 — 시스템 보기 > 성능, 온도 관리(RT3), 실측 기록용 (기획안 §2-1 ① "코어별 사용률 표시 유지").
//!
//! - [`Pool::snapshot`]으로 그 순간의 누적 값을 찍고, 두 스냅샷의 차이([`Snapshot::usage_since`])로 그 구간의
//!   코어별·등급별 **사용률**, 헛깨어남, Task 수, 메인이 대신 한 수, 마감에 기다린 수를 얻는다.
//! - 누적 값은 각 일꾼이 **자기 칸에만** 쓰고(결정 C), 여기서는 읽기만 한다 → 어느 코어에서 불러도 되고 일꾼을 방해하지 않는다.
//! - 부동소수 없음(결정 F): 사용률은 **천분율**(0..=1000, 예: 875 = 87.5 %).
//! - 할당 없음: 고정 크기 배열(일꾼 최대 [`MAX_WORKERS`]개).

use crate::{MAX_WORKERS, Pool, TIERS};
use core::sync::atomic::Ordering;

/// 일꾼 하나의 누적 값.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkerSnap {
    pub tasks: u64,
    pub items: u64,
    pub busy_ticks: u64,
    pub idle_waits: u64,
    pub apic: u32,
    pub tier: u8,
}

/// 한 순간의 누적 값 전부.
#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    /// 찍은 시각(TSC)
    pub tsc: u64,
    /// 시작한 일꾼 수
    pub workers: usize,
    /// 지금 일을 받는 일꾼 수(온도 관리로 줄였으면 더 작음)
    pub active: usize,
    pub w: [WorkerSnap; MAX_WORKERS],
    pub main_items: u64,
    pub task_fallback: u64,
    pub task_late_waits: u64,
}

/// 두 스냅샷 사이 구간의 사용량.
#[derive(Debug, Clone, Copy)]
pub struct Usage {
    /// 구간 길이(TSC). 0이면 사용률은 모두 0.
    pub ticks: u64,
    pub workers: usize,
    pub active: usize,
    /// 일꾼별 사용률(천분율)
    pub worker_permille: [u16; MAX_WORKERS],
    /// 등급별 일꾼 수
    pub tier_workers: [usize; TIERS],
    /// 등급별 평균 사용률(천분율)
    pub tier_permille: [u16; TIERS],
    /// 전체 일꾼 평균 사용률(천분율)
    pub avg_permille: u16,
    /// 가장 바쁜 일꾼의 사용률(천분율) — 한 코어만 바쁘면 평균이 낮아도 이 값이 높다
    pub max_permille: u16,
    /// 일꾼이 할 일이 없어 쉬러 간 횟수 합(MWAIT 면 그만큼 잠들었다 깸 → 많으면 헛깨어남이 많다는 신호)
    pub idle_waits: u64,
    /// 일꾼이 한 Task 수
    pub worker_tasks: u64,
    /// 일꾼이 한 par_for 항목 수 / 메인이 한 수
    pub worker_items: u64,
    pub main_items: u64,
    /// 마감에 아무도 안 잡아 메인이 직접 한 Task 수 (많으면 일꾼이 부족하거나 늦게 깸)
    pub task_fallback: u64,
    /// 마감에 일꾼이 아직 하고 있어 메인이 기다린 횟수 (소리 끊김 위험 신호)
    pub task_late_waits: u64,
}

/// `busy / ticks`를 천분율로 (넘치지 않게 u128, 1000 상한).
fn permille(busy: u64, ticks: u64) -> u16 {
    if ticks == 0 {
        return 0;
    }
    let p = (u128::from(busy) * 1000 / u128::from(ticks)).min(1000);
    p as u16
}

impl Pool {
    /// 지금의 누적 값을 찍는다. 어느 코어에서 불러도 된다(읽기만 함).
    pub fn snapshot(&self) -> Snapshot {
        let n = self.workers_started().min(MAX_WORKERS);
        let mut w = [WorkerSnap::default(); MAX_WORKERS];
        for (id, slot) in w.iter_mut().enumerate().take(n) {
            let s = &self.stats[id];
            *slot = WorkerSnap {
                tasks: s.tasks.load(Ordering::Relaxed),
                items: s.items.load(Ordering::Relaxed),
                busy_ticks: s.busy_ticks.load(Ordering::Relaxed),
                idle_waits: s.idle_waits.load(Ordering::Relaxed),
                apic: s.apic.load(Ordering::Relaxed),
                tier: s.tier.load(Ordering::Relaxed),
            };
        }
        Snapshot {
            tsc: hal::time::tsc(),
            workers: n,
            active: self.workers_active(),
            w,
            main_items: self.main.items.load(Ordering::Relaxed),
            task_fallback: self.main.task_fallback.load(Ordering::Relaxed),
            task_late_waits: self.main.task_late_waits.load(Ordering::Relaxed),
        }
    }
}

impl Snapshot {
    /// `earlier`부터 이 스냅샷까지의 사용량. 누적 값은 줄지 않으므로 차이는 늘 0 이상(혹시 거꾸로면 0).
    pub fn usage_since(&self, earlier: &Snapshot) -> Usage {
        let ticks = self.tsc.saturating_sub(earlier.tsc);
        let n = self.workers;
        let mut u = Usage {
            ticks,
            workers: n,
            active: self.active,
            worker_permille: [0; MAX_WORKERS],
            tier_workers: [0; TIERS],
            tier_permille: [0; TIERS],
            avg_permille: 0,
            max_permille: 0,
            idle_waits: 0,
            worker_tasks: 0,
            worker_items: 0,
            main_items: self.main_items.saturating_sub(earlier.main_items),
            task_fallback: self.task_fallback.saturating_sub(earlier.task_fallback),
            task_late_waits: self.task_late_waits.saturating_sub(earlier.task_late_waits),
        };
        let mut tier_sum = [0u64; TIERS];
        let mut all_sum = 0u64;
        for id in 0..n {
            let (a, b) = (&self.w[id], &earlier.w[id]);
            // earlier 에 없던 일꾼(그 사이 시작)은 0부터 센다.
            let b = if id < earlier.workers { *b } else { WorkerSnap::default() };
            let p = permille(a.busy_ticks.saturating_sub(b.busy_ticks), ticks);
            u.worker_permille[id] = p;
            u.max_permille = u.max_permille.max(p);
            all_sum += u64::from(p);
            let k = usize::from(a.tier).min(TIERS - 1);
            u.tier_workers[k] += 1;
            tier_sum[k] += u64::from(p);
            u.idle_waits += a.idle_waits.saturating_sub(b.idle_waits);
            u.worker_tasks += a.tasks.saturating_sub(b.tasks);
            u.worker_items += a.items.saturating_sub(b.items);
        }
        for k in 0..TIERS {
            if u.tier_workers[k] > 0 {
                u.tier_permille[k] = (tier_sum[k] / u.tier_workers[k] as u64) as u16;
            }
        }
        if n > 0 {
            u.avg_permille = (all_sum / n as u64) as u16;
        }
        u
    }
}


// made in Kim.T.W. 수정일 : 2026-11-28
//! 시간표 (단계 2a). 정답지: 9.0.23 `src/sched.h`.
//!
//! 시계는 Z80 클럭(3.579545 MHz) 하나 — `Z80::cycles`. 장치는 "이 시각에 불러 줘"를 예약하고,
//! CPU 명령 고리는 명령마다 `now >= next` 한 번만 비교한다(예약이 없으면 `next` = 최댓값).
//! 사건은 **번호**([`Event`])로만 가리킨다 — 상태 저장에 함수 포인터를 넣지 않기 위해.
//! 같은 시각이면 번호가 작은 사건이 먼저(결정성). 처리 중에 다시 예약해도 된다.
//! 시각은 [`Cycles`](Z80 클럭 수, 구조조정 P3-2). 상태 기록은 `u64` 와 바이트까지 같다(msx-state 의 `Prim`).

use msx_types::Cycles;

/// 사건 번호. **새 장치는 끝에만 더한다**(앞 번호는 바꾸지 않음 — 상태 저장 호환, 9.0.23 과 같은 번호).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Event {
    /// 시험용
    Test = 0,
    /// Geo3D: VDP 가 놀 때 명령 하나씩
    Geo3d = 1,
}

impl Event {
    /// 번호 → 사건 (모르는 번호는 `None`)
    pub const fn from_index(i: u32) -> Option<Self> {
        match i {
            0 => Some(Self::Test),
            1 => Some(Self::Geo3d),
            _ => None,
        }
    }
}

/// 사건 자리 수 (9.0.23 `EV_COUNT`)
pub const EV_COUNT: usize = 32;

/// 시간표.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sched {
    when: [Cycles; EV_COUNT],
    armed: u32,
    /// 가장 이른 예약 시각 (없으면 `Cycles::MAX`)
    pub next: Cycles,
}

impl Default for Sched {
    fn default() -> Self {
        Self::new()
    }
}

impl Sched {
    pub const fn new() -> Self {
        Self { when: [Cycles::ZERO; EV_COUNT], armed: 0, next: Cycles::MAX }
    }

    fn recalc(&mut self) {
        let mut n = Cycles::MAX;
        let mut a = self.armed;
        while a != 0 {
            let i = a.trailing_zeros() as usize;
            n = n.min(self.when[i]);
            a &= a - 1;
        }
        self.next = n;
    }

    /// `ev`를 `when`에 예약 (이미 있으면 시각을 바꿈).
    pub fn set(&mut self, ev: Event, when: Cycles) {
        let i = ev as usize;
        self.when[i] = when;
        self.armed |= 1 << i;
        // 9.0.23 과 같이: 더 이르면 next 만 낮춤 (이미 예약된 사건의 시각을 늦춘 경우 next 는 그대로 — pop 이 바로잡음)
        if when < self.next {
            self.next = when;
        }
    }

    /// 예약 취소.
    pub fn cancel(&mut self, ev: Event) {
        let b = 1u32 << ev as u32;
        if self.armed & b != 0 {
            self.armed &= !b;
            self.recalc();
        }
    }

    pub fn pending(&self, ev: Event) -> bool {
        self.armed >> ev as u32 & 1 != 0
    }

    /// 예약된 시각 (없으면 `None`)
    pub fn when(&self, ev: Event) -> Option<Cycles> {
        self.pending(ev).then_some(self.when[ev as usize])
    }

    /// `now`까지 된 사건 하나를 꺼낸다(꺼낸 사건은 예약이 풀림). 같은 시각이면 번호가 작은 것부터.
    pub fn pop(&mut self, now: Cycles) -> Option<Event> {
        if now < self.next {
            return None;
        }
        let mut best: Option<usize> = None;
        let mut bw = Cycles::MAX;
        let mut a = self.armed;
        while a != 0 {
            let i = a.trailing_zeros() as usize;
            if self.when[i] <= now && self.when[i] < bw {
                bw = self.when[i];
                best = Some(i);
            }
            a &= a - 1;
        }
        let i = best?;
        self.armed &= !(1 << i);
        self.recalc();
        Event::from_index(i as u32)
    }

    /// 상태 저장용: (when, armed)
    pub fn raw(&self) -> (&[Cycles; EV_COUNT], u32) {
        (&self.when, self.armed)
    }
}

impl crate::state::Field for Sched {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; when, armed, next);
        v.leave();
    }
}


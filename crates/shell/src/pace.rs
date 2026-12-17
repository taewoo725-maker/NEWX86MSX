// made in Kim.T.W. 수정일 : 2026-12-16
//! 프레임 박자 [`Pace`] — 메인 고리의 시간 마감·속도·통계 숫자를 한 묶음으로 (구조조정 P4 단계 5-1).
//!
//! 옛 `main_loop` 의 지역 변수 11 개(`target`·`frame_tsc`·`frames`·`late`·`resync`·`busy`·`paused`·`next_scan`·
//! `speed_pct`·`speed_max`·`turbo_hold`)를 이름 그대로 필드로 옮겼다. 동작은 같고, 매크로(`frame_core!` 등)를
//! 메서드로 바꿀 때(단계 5-3) 이 묶음 하나만 빌리면 되게 하려는 준비다.

/// 프레임 고리의 박자와 통계. 시간은 모두 TSC 틱.
#[derive(Debug, Clone)]
pub struct Pace {
    /// 한 프레임의 TSC 틱 수 (`tsc_hz * FRAME_T / Z80_HZ`)
    pub frame_tsc: u64,
    /// 다음 프레임을 시작할 마감 시각
    pub target: u64,
    /// 지금까지 돌린 프레임 수
    pub frames: u64,
    /// 마감을 넘긴 프레임 수
    pub late: u64,
    /// 4 프레임 넘게 밀려 마감을 다시 맞춘 횟수
    pub resync: u64,
    /// 프레임 안에서 일한 TSC 합 (바쁨 %)
    pub busy: u64,
    /// 화면 위 메뉴에 머문 시간(기계가 멈춤) — 속도·바쁨·프레임 틈에서 뺀다
    pub paused: u64,
    /// 다음 장치 다시 찾기(스캔) 시각
    pub next_scan: u64,
    /// 목표 속도 % (10~1000, 9.0.23 `speed`)
    pub speed_pct: u64,
    /// 최대 속도(기다리지 않음)
    pub speed_max: bool,
    /// 누르는 동안만 최대
    pub turbo_hold: bool,
    /// 앞 프레임이 제한 없이 돌았음 (최대 속도·디스크 읽기·인쇄) — 소리를 내지 않고 화면도 기다리지 않는다
    pub free_run: bool,
}

impl Pace {
    /// 시작 시각 `now` 에서 첫 마감을 잡는다. 장치 스캔은 2 초 뒤.
    pub fn new(frame_tsc: u64, tsc_hz: u64, now: u64) -> Self {
        Self {
            frame_tsc,
            target: now,
            frames: 0,
            late: 0,
            resync: 0,
            busy: 0,
            paused: 0,
            next_scan: now + tsc_hz * 2,
            speed_pct: 100,
            speed_max: false,
            turbo_hold: false,
            free_run: false,
        }
    }
}


// made in Kim.T.W. 수정일 : 2026-12-16
//! 화면 맞추기 (9.0.23 `vs_wait` 4.0.29·8.0.21) 와 화면이 부드러운지 재기.
//!
//! 화면이 다 그려진 바로 뒤(수직 귀선. 높이를 모르면 전체 줄의 8.5% 앞)에 위에서 아래로 복사하면, 복사가 화면 주사보다 빨라 찢김이 없다.
//! 화면 주파수가 MSX 프레임과 1.5% 안이면 화면이 박자가 된다(타이머 대신) — 두 시계가 엇갈려 생기는 물결·밀림이 없어진다.
//! 그 밖에는 타이머 박자 그대로 두고 복사 시점만 맞춘다. 신호가 5 번 이어 안 오면 끈다.
//!
//! 하드웨어 읽기는 [`Beam`] 뒤에 가려 호스트에서 가짜 화면으로 시험한다.

use core::fmt::{self, Write};

/// 화면 읽기
pub trait Beam {
    /// 지금 시각 (TSC)
    fn now(&mut self) -> u64;
    /// 지금 그리는 줄 번호. 귀선 비트만 있는 길이면 None
    fn line(&mut self) -> Option<u32>;
    /// 귀선 중인가 (줄 번호가 없는 길만 씀)
    fn retrace(&mut self) -> bool;
}

/// 한 번에 모은 값 (10 초 줄)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// 화면에 올린 프레임
    pub shown: u32,
    /// 복사하는 동안 화면 주사가 복사 자리를 가로지른 프레임 (찢김)
    pub torn: u32,
    /// 마지막으로 찢긴 자리: 복사 앞·뒤의 주사 줄, 복사한 줄 범위
    pub torn_at: (u32, u32, u32, u32),
    /// 이미 늦어 기다리지 않고 올린 프레임
    pub late: u32,
    /// 앞 프레임과의 틈이 화면 1.5 장을 넘은 프레임 (같은 그림이 두 번 보임)
    pub doubled: u32,
    /// 기다린 횟수 (화면에 올리지 않은 프레임도 기다림 — 평균은 이 수로 나눔)
    pub waits: u32,
    pub wait_sum: u64,
    pub wait_max: u64,
    pub copy_sum: u64,
    pub copy_max: u64,
    pub gap_min: u64,
    pub gap_max: u64,
    pub gap_sum: u64,
    pub gaps: u32,
}

/// 화면 맞추기 상태
pub struct VSync<B: Beam> {
    pub beam: B,
    tsc_hz: u64,
    /// 본 줄 번호 최대 (= 전체 줄 수 - 1 쯤)
    vmax: u32,
    /// 화면 한 장 TSC (0 = 모름 = 끔)
    period: u64,
    /// 지난번에 화면 시작을 잡은 시각 (0 = 모름)
    last: u64,
    /// 지난번에 화면에 올린 시각
    shown_at: u64,
    fails: u32,
    /// 화면에 보이는 줄 수를 아는 경우 (0 = 모름)
    visible: u32,
    /// 프레임 시작부터 복사 앞까지 걸린 시간 (천천히 줄어드는 최댓값)
    work: u64,
    pub stats: Stats,
}

/// 신호를 기다리는 한도 (ms)
const LIMIT_MS: u64 = 40;

impl<B: Beam> VSync<B> {
    /// 이 길이 40~100 Hz 로 도는지 재 보고, 맞으면 주기까지 재서 돌려준다
    pub fn probe(beam: B, tsc_hz: u64) -> Option<Self> {
        let mut v = Self {
            beam,
            tsc_hz: tsc_hz.max(1),
            vmax: 0,
            period: 0,
            last: 0,
            shown_at: 0,
            fails: 0,
            visible: 0,
            work: 0,
            stats: Stats::default(),
        };
        let ms = v.tsc_hz / 1000;
        // 줄 번호 길: 먼저 50 ms 동안 전체 줄 수를 배운다 (한 번도 안 되감기면 줄 번호가 아님)
        if v.beam.line().is_some() {
            let t0 = v.beam.now();
            let (mut prev, mut wraps) = (0, 0);
            while v.beam.now().saturating_sub(t0) < ms * 50 {
                let cur = v.beam.line()?;
                if cur < 4000 {
                    v.vmax = v.vmax.max(cur);
                    if prev > cur && prev - cur > 100 {
                        wraps += 1;
                    }
                    prev = cur;
                }
                core::hint::spin_loop();
            }
            if v.vmax <= 200 || wraps == 0 || wraps > 6 {
                return None;
            }
        }
        if !v.wait_edge() {
            return None;
        }
        let mut prev = v.beam.now();
        for _ in 0..6 {
            if !v.wait_edge() {
                return None;
            }
            let now = v.beam.now();
            let d = (now - prev) / ms.max(1);
            prev = now;
            if !(10..=24).contains(&d) {
                return None;
            }
        }
        let m0 = v.beam.now();
        for _ in 0..30 {
            if !v.wait_edge() {
                return None;
            }
        }
        let now = v.beam.now();
        v.period = (now - m0) / 30;
        v.last = now;
        (v.period >= v.tsc_hz / 100 && v.period <= v.tsc_hz / 40).then_some(v)
    }

    pub fn is_on(&self) -> bool {
        self.period != 0
    }

    /// 화면 주파수 (Hz x 100)
    pub fn hz100(&self) -> u64 {
        self.tsc_hz.checked_mul(100).and_then(|x| x.checked_div(self.period)).unwrap_or(0)
    }

    pub fn vmax(&self) -> u32 {
        self.vmax
    }

    /// 화면 높이(GOP 모드의 줄 수)를 알려 준다. 전체 줄과 10% 안이면 패널 원래 해상도로 보고 그 끝(귀선 시작)에서 복사한다.
    /// 그보다 앞에서 시작하면 복사가 아직 그리는 중인 아래 줄을 앞질러 맨 아래가 찢어진다.
    pub fn set_height(&mut self, h: u32) {
        let total = self.vmax + 1;
        self.visible = if h < total && (total - h) * 10 <= total { h } else { 0 };
    }

    /// 복사를 시작할 줄: 보이는 줄 끝, 모르면 화면 시작보다 전체 줄의 8.5% 앞 (9.0.23)
    fn threshold(&self) -> u32 {
        if self.visible != 0 {
            self.visible
        } else {
            self.vmax - self.vmax * 85 / 1000
        }
    }

    /// 다음 복사 시점까지 돌며 기다림. 40 ms 안에 안 오면 false
    fn wait_edge(&mut self) -> bool {
        let lim = self.tsc_hz / 1000 * LIMIT_MS;
        let t0 = self.beam.now();
        if self.beam.line().is_some() {
            let (mut armed, mut prev) = (false, 0);
            loop {
                let cur = self.beam.line().unwrap_or(0);
                // 귀선은 짧아 (20 줄 = 0.3 ms) 놓칠 수 있다: 되감겼으면 방금 지난 것으로 본다 (한 장을 더 기다리지 않게)
                if armed && cur + 300 < prev {
                    return true;
                }
                if cur < self.threshold() {
                    armed = true;
                } else if armed && cur < 4000 {
                    return true;
                }
                prev = cur;
                core::hint::spin_loop();
                if self.beam.now().saturating_sub(t0) > lim {
                    return false;
                }
            }
        }
        for want in [false, true] {
            while self.beam.retrace() != want {
                core::hint::spin_loop();
                if self.beam.now().saturating_sub(t0) > lim {
                    return false;
                }
            }
        }
        true
    }

    /// 화면이 MSX 의 박자가 될 수 있는가 (`frame` = MSX 한 프레임 TSC, 1.5% 안)
    pub fn locks(&self, frame: u64) -> bool {
        self.period != 0 && self.period.abs_diff(frame) * 1000 < frame * 15
    }

    /// 복사 바로 앞: 다음 화면 시작까지 기다린다. `f0` = 이 프레임을 시작한 시각, `frame` = MSX 한 프레임 TSC. 기다린 TSC 를 돌려준다.
    pub fn before_copy(&mut self, f0: u64, frame: u64) -> u64 {
        // 화면이 MSX 보다 느리면 (50 Hz 화면에 60 Hz 기종) 기다리지 않는다 — MSX 가 느려지면 안 됨
        if self.period == 0 || self.period > frame + frame / 50 {
            return 0;
        }
        let t0 = self.beam.now();
        self.work = t0.saturating_sub(f0).max(self.work - self.work / 256);
        // 맞출 때를 이미 놓쳤으면 (아주 조금이라도) 다음 장을 기다리지 않고 바로 올린다 — 기다리면 한 프레임이 두 배가 되어 소리가 끊긴다
        let since = t0.saturating_sub(self.last);
        if self.last != 0 && since >= self.period {
            // 한 장 안쪽으로 늦었으면 박자는 그대로, 그보다 늦었으면 다음 프레임에 다시 맞춤
            self.last = if since < self.period * 2 { self.last + self.period } else { 0 };
            self.stats.late += 1;
            return 0;
        }
        if self.wait_edge() {
            self.fails = 0;
            self.last = self.beam.now();
        } else {
            self.fails += 1;
            if self.fails >= 5 {
                self.period = 0;
            }
        }
        let w = self.beam.now().saturating_sub(t0);
        self.stats.waits += 1;
        self.stats.wait_sum += w;
        self.stats.wait_max = self.stats.wait_max.max(w);
        w
    }

    /// 화면이 박자일 때 다음 프레임을 시작할 시각 (그때까지는 부르는 쪽이 쉬며 키를 받는다)
    pub fn next_start(&self, now: u64) -> u64 {
        let spare = self.work + self.tsc_hz / 250; // 일한 시간 + 4 ms (소리 합성이 무거운 프레임도 맞출 수 있게)
        if self.last == 0 || spare >= self.period {
            return now;
        }
        (self.last + self.period - spare).max(now)
    }

    /// 복사 끝: `t0`·`l0` = 복사 앞 시각·줄, `rows` = 복사한 줄 범위
    pub fn after_copy(&mut self, t0: u64, l0: Option<u32>, rows: (u32, u32)) {
        let now = self.beam.now();
        let copy = now.saturating_sub(t0);
        let s = &mut self.stats;
        s.shown += 1;
        s.copy_sum += copy;
        s.copy_max = s.copy_max.max(copy);
        if self.shown_at != 0 {
            let gap = now.saturating_sub(self.shown_at);
            s.gap_min = if s.gaps == 0 { gap } else { s.gap_min.min(gap) };
            s.gap_max = s.gap_max.max(gap);
            s.gap_sum += gap;
            s.gaps += 1;
            if self.period != 0 && gap > self.period + self.period / 2 {
                s.doubled += 1;
            }
        }
        self.shown_at = now;
        if let (Some(l0), Some(l1)) = (l0, self.beam.line())
            && self.period != 0
            && copy < self.period
            && torn(l0, l1, rows, self.vmax + 1)
        {
            s.torn += 1;
            s.torn_at = (l0, l1, rows.0, rows.1);
        }
    }

    /// 이번 프레임은 올린 것이 없음 — 다음에 올릴 때 틈을 재지 않는다
    pub fn nothing_shown(&mut self) {
        self.shown_at = 0;
    }

    /// 10 초 줄을 쓰고 값을 비운다
    pub fn report(&mut self, frame: u64, w: &mut dyn Write) -> fmt::Result {
        let s = core::mem::take(&mut self.stats);
        let us = |t: u64| t / (self.tsc_hz / 1_000_000).max(1);
        let ms10 = |t: u64| us(t) / 100;
        let n = u64::from(s.shown.max(1));
        let g = u64::from(s.gaps.max(1));
        let (hz, msx) = (self.hz100(), self.tsc_hz * 100 / frame.max(1));
        write!(
            w,
            "vsync 10s: screen {}.{:02} Hz, MSX {}.{:02} Hz, {}; shown {}, torn {}, late {}, doubled {}; gap min {}.{} avg {}.{} max {}.{} ms; wait avg {} max {} us; copy avg {} max {} us",
            hz / 100,
            hz % 100,
            msx / 100,
            msx % 100,
            if self.period == 0 { "off" } else if self.locks(frame) { "screen leads" } else { "timer leads" },
            s.shown,
            s.torn,
            s.late,
            s.doubled,
            ms10(s.gap_min) / 10,
            ms10(s.gap_min) % 10,
            ms10(s.gap_sum / g) / 10,
            ms10(s.gap_sum / g) % 10,
            ms10(s.gap_max) / 10,
            ms10(s.gap_max) % 10,
            us(s.wait_sum / u64::from(s.waits.max(1))),
            us(s.wait_max),
            us(s.copy_sum / n),
            us(s.copy_max),
        )?;
        if s.torn != 0 {
            let (a, b, y0, y1) = s.torn_at;
            write!(w, "; torn at beam {a}-{b}, rows {y0}-{y1}")?;
        }
        Ok(())
    }
}

/// 줄 `l0` 에서 `l1` 로 주사가 가는 동안 `rows` 를 위에서 아래로 고르게 복사했다면 둘이 만났는가 (`total` = 전체 줄)
pub fn torn(l0: u32, l1: u32, rows: (u32, u32), total: u32) -> bool {
    let t = i64::from(total.max(1));
    let ahead = (i64::from(l0) - i64::from(rows.0)).rem_euclid(t); // 시작 때 주사가 복사 자리보다 앞선 줄
    let moved = (i64::from(l1) - i64::from(l0)).rem_euclid(t);
    let end = ahead + moved - (i64::from(rows.1) - i64::from(rows.0));
    end < 0 || end >= t
}


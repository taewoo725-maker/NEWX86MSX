// made in Kim.T.W. 수정일 : 2026-12-01
//! 시간 재기 — 9.0.23 `fe.c` 의 구간별 시간(PF_*, DIAG "time share/worst")과 소리 끊김 기록(`snd_glitch_check` → LOG\SNDGLITCH.TXT) (S1d).
//!
//! 프레임마다 구간(코어·소리·화면·입력·쉼)별로 TSC 를 더해 두고, 프레임 끝에:
//! - 1 초 창: 구간별 몫(%)과 가장 긴 한 프레임(ms) — 9.0.23 share/worst
//! - 소리 모자람·넘침이 늘었으면 그 순간을 기록: 시각, 종류, 목표 지연, 프레임 간격, **그 프레임의** 구간별 ms (9.0.23 8.0.201 `this-frame`)
//! - 일한 시간(쉼 뺀) 분포 — 단계 0-D-5 프레임 시간 기준선, 화면 구간 = 0-D-1 작업 크기(줄 그리기를 일꾼에 넘길지 판단)
//!
//! 순수 계산(시각은 부르는 쪽이 TSC 로 줌) — 호스트 시험.

/// 구간
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Sec {
    /// MSX 한 프레임 (Z80·VDP·소리 합성·섞기)
    Core = 0,
    /// 소리 링 쓰기 (HDA)
    Audio = 1,
    /// 화면 그리기 + Blt
    Video = 2,
    /// 키 받기·처리
    Input = 3,
    /// 다음 프레임까지 기다림
    Idle = 4,
}
pub const N_SEC: usize = 5;
pub const SEC_NAMES: [&str; N_SEC + 1] = ["core", "audio", "video", "input", "idle", "other"];

/// 끊김 한 번의 기록
#[derive(Debug, Clone, Copy, Default)]
pub struct Glitch {
    /// 시작 뒤 ms
    pub t_ms: u32,
    /// true = 모자람(UNDER), false = 넘침(OVER)
    pub under: bool,
    pub lat: i32,
    /// 앞 프레임 끝 → 이 프레임 끝 (ms)
    pub gap_ms: u32,
    /// 그 프레임의 구간별 ms (마지막 = other: 잰 구간 밖 — 펌웨어·SMI)
    pub ms: [u32; N_SEC + 1],
}

/// 성능 그래프 기록 길이 (초, 9.0.23 `PERF_N`)
pub const HIST_N: usize = 60;

/// 시간 재기 상태
pub struct Perf {
    tsc_hz: u64,
    t0: u64,
    acc: [u64; N_SEC],
    frame_acc: [u64; N_SEC],
    prev_end: u64,
    win_start: u64,
    win_acc: [u64; N_SEC],
    win_worst: [u64; N_SEC],
    /// 지난 1 초 창의 몫(천분율)·가장 긴 한 프레임(µs)
    pub share: [u32; N_SEC + 1],
    pub worst_us: [u32; N_SEC],
    /// 본체 코어가 일한 몫 % 의 최근 [`HIST_N`] 초 (오래된 것부터, 시스템 보기 성능 그래프 — 9.0.23 `sp_main`)
    pub hist: [u8; HIST_N],
    /// 채워진 칸 수
    pub hist_n: usize,
    prev_under: u32,
    prev_over: u32,
    pub glitches: [Glitch; 16],
    pub n_glitch: u32,
    /// 일한 시간(쉼 뺀) 분포: 1 ms 칸 0..=31 (마지막 = 31 ms 이상)
    pub busy_hist: [u32; 32],
    /// 화면 구간 분포 (0-D-1)
    pub video_hist: [u32; 32],
    pub frames: u64,
    pub max_gap_us: u32,
    pub sum_busy: u64,
    pub max_busy: u64,
}

impl Perf {
    pub fn new(tsc_hz: u64, now: u64) -> Self {
        Self {
            tsc_hz: tsc_hz.max(1),
            t0: now,
            acc: [0; N_SEC],
            frame_acc: [0; N_SEC],
            prev_end: now,
            win_start: now,
            win_acc: [0; N_SEC],
            win_worst: [0; N_SEC],
            share: [0; N_SEC + 1],
            worst_us: [0; N_SEC],
            hist: [0; HIST_N],
            hist_n: 0,
            prev_under: 0,
            prev_over: 0,
            glitches: [Glitch::default(); 16],
            n_glitch: 0,
            busy_hist: [0; 32],
            video_hist: [0; 32],
            frames: 0,
            max_gap_us: 0,
            sum_busy: 0,
            max_busy: 0,
        }
    }

    fn us(&self, ticks: u64) -> u64 {
        ticks * 1_000_000 / self.tsc_hz
    }

    /// 구간 시간 더하기 (TSC 틱)
    pub fn add(&mut self, s: Sec, ticks: u64) {
        self.frame_acc[s as usize] += ticks;
    }

    /// 프레임 끝 (`now` = TSC). `under`·`over` = 소리 모자람·넘침 누계, `lat` = 목표 지연.
    pub fn frame_end(&mut self, now: u64, under: u32, over: u32, lat: i32) {
        let gap = now.saturating_sub(self.prev_end);
        self.prev_end = now;
        let gap_us = self.us(gap) as u32;
        self.max_gap_us = self.max_gap_us.max(gap_us);
        let mut ms = [0u32; N_SEC + 1];
        let mut sum = 0u64;
        for k in 0..N_SEC {
            let v = self.frame_acc[k];
            ms[k] = (self.us(v) / 1000) as u32;
            sum += v;
            self.acc[k] += v;
            self.win_acc[k] += v;
            self.win_worst[k] = self.win_worst[k].max(v);
        }
        ms[N_SEC] = (self.us(gap.saturating_sub(sum)) / 1000) as u32;
        let busy = sum - self.frame_acc[Sec::Idle as usize];
        let busy_ms = (self.us(busy) / 1000) as usize;
        self.busy_hist[busy_ms.min(31)] += 1;
        let video_ms = (self.us(self.frame_acc[Sec::Video as usize]) / 1000) as usize;
        self.video_hist[video_ms.min(31)] += 1;
        self.sum_busy += busy;
        self.max_busy = self.max_busy.max(busy);
        self.frames += 1;
        if under != self.prev_under || over != self.prev_over {
            let g = Glitch {
                t_ms: (self.us(now - self.t0) / 1000) as u32,
                under: under != self.prev_under,
                lat,
                gap_ms: gap_us / 1000,
                ms,
            };
            self.glitches[(self.n_glitch as usize) % self.glitches.len()] = g;
            self.n_glitch += 1;
            self.prev_under = under;
            self.prev_over = over;
        }
        self.frame_acc = [0; N_SEC];
        // 1 초 창
        let win = now.saturating_sub(self.win_start);
        if win >= self.tsc_hz {
            let mut s = 0u64;
            for k in 0..N_SEC {
                self.share[k] = (self.win_acc[k] * 1000 / win) as u32;
                s += self.win_acc[k];
                self.worst_us[k] = self.us(self.win_worst[k]) as u32;
            }
            self.share[N_SEC] = (win.saturating_sub(s) * 1000 / win) as u32;
            // 일한 몫 = 100% − 쉼 (기다림) 몫
            let busy = 100u32
                .saturating_sub(self.share[Sec::Idle as usize] / 10)
                .min(100) as u8;
            self.hist.copy_within(1.., 0);
            self.hist[HIST_N - 1] = busy;
            self.hist_n = (self.hist_n + 1).min(HIST_N);
            self.win_start = now;
            self.win_acc = [0; N_SEC];
            self.win_worst = [0; N_SEC];
        }
    }

    /// 화면 위 메뉴에서 돌아옴(기계가 멈춰 있던 동안): 다음 프레임 틈·1 초 창을 `now` 부터 다시 센다(메뉴 시간이 성능 기록에 안 들어가게)
    pub fn resume(&mut self, now: u64) {
        self.prev_end = now;
        self.win_start = now;
        self.win_acc = [0; N_SEC];
        self.win_worst = [0; N_SEC];
        self.frame_acc = [0; N_SEC];
    }

    /// 전체 평균 일한 시간 (µs/프레임)
    pub fn avg_busy_us(&self) -> u64 {
        self.us(self.sum_busy).checked_div(self.frames).unwrap_or(0)
    }
    pub fn max_busy_us(&self) -> u64 {
        self.us(self.max_busy)
    }
    /// 전체 구간별 µs/프레임
    pub fn avg_us(&self, s: Sec) -> u64 {
        self.us(self.acc[s as usize])
            .checked_div(self.frames)
            .unwrap_or(0)
    }
}


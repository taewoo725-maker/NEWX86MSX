// made in Kim.T.W. 수정일 : 2026-12-16
//! 앱 기록 (시험판 로그): X86 응용프로그램(X86MIDI·X86FC·X86 Multimedia 프로그램 등)이 MSX 에서 돌 때 "왜 안 되는지" 볼 수 있게
//! 에뮬레이터만 아는 사실을 `app:` 줄로 남긴다. 프레임마다 숫자 몇 개만 보고, 일이 있을 때만 적는다.
//!
//! - 파일: 가상 하드에서 MSX 가 맨 앞부터 읽기 시작한 파일(= 프로그램 실행·자료 열기)과 되쓴 파일
//! - 키: 누른 키의 행을 MSX 프로그램이 20 프레임 동안 한 번도 안 읽어 억지로 뗀 것 (= 그 누름을 프로그램이 못 봄)
//! - 인터럽트: 인터럽트를 50 ms 넘게 꺼 둔 것 (그동안 키·타이머·음악이 멈춤), HALT 로 멈춘 것
//! - MSX-MIDI: 1 초마다 타이머 틱을 놓친 수(깃발을 제때 안 지움), 10 초마다 보낸 바이트·틱 요약

use core::fmt::Arguments;

/// 한 프레임의 숫자 (에뮬레이터에서 읽어 넣음)
#[derive(Clone, Copy, Default)]
pub struct Snap {
    pub midi_on: bool,
    /// MSX-MIDI 누적 값 (되풀이 감김): 보낸 바이트, 타이머 틱, 놓친 틱, 프로그램이 깃발을 지운 수
    pub tx: u32,
    pub ticks: u32,
    pub missed: u32,
    pub clears: u32,
    /// 인터럽트 꺼짐: 지난 프레임 이후 **끝난** 것 가운데 가장 긴 줄 수, 지금 이어지는 중인 줄 수, 한 프레임 줄 수
    pub di_done: u32,
    pub di_run: u32,
    pub frame_lines: u32,
    /// 프레임 끝 CPU: HALT 중인가, 인터럽트 켜짐, PC
    pub halted: bool,
    pub iff1: bool,
    pub pc: u16,
    /// 못 읽힌 키 (누적 수, 마지막 키 스캔 코드, 행)
    pub unread: u32,
    pub unread_key: u16,
    pub unread_row: i8,
    /// MSX-MIDI 진단 누적 (되풀이 감김): 가득 차서 버린 바이트, "보내기 준비 안 됨" 으로 읽은 횟수, 실기 속도로 보내는 중인가
    pub tx_drop: u32,
    pub tx_busy: u32,
    pub real_speed: bool,
    /// 맡김 길 쿠션 (프레임) — MIDI 가 소리가 되기까지 더 기다리는 프레임 수 (지연 계산용)
    pub cushion: u8,
}

/// MIDI 한 프레임에 이만큼보다 많이 보내면 실기(31250 bps)가 한 프레임(1/60 초)에 못 보내는 양 (`midi.rs` `BURST_BYTES`)
const BURST_BYTES: u32 = 52;

/// MIDI 자세한 기록 1 초 묶음 (프로그램이 MIDI 를 보내는 동안만 적음)
#[derive(Clone, Copy, Default)]
struct MidiSec {
    bytes: u32,
    frames: u32,
    peak: u32,
    busy: u32,
    drop: u32,
    bursts: u32,
    /// 이 묶음에서 가장 길게 이어서 보낸 프레임 수
    run: u32,
    cur_run: u32,
}

#[derive(Default)]
pub struct AppLog {
    /// MIDI 자세한 기록: 1 초 묶음, 보내기가 없던 프레임 수(조용한 시간), 켠 뒤 지난 프레임, 이번 10 초에 적은 폭주 줄 수
    msec: MidiSec,
    midi_idle: u32,
    total_frames: u32,
    burst_lines: u32,
    started: bool,
    last: Snap,
    frames: u32,
    /// 이번 1 초 안에 끝난 가장 긴 인터럽트 꺼짐(줄)
    di_sec: u32,
    /// 아직 안 끝난 긴 꺼짐을 이미 알렸음
    di_long: bool,
    /// 10 초 묶음: 보낸 바이트, 틱, 놓침, 지움
    win: (u32, u32, u32, u32),
    win_frames: u32,
    /// 보낸 것 없이 타이머만 쓴 10 초 구간이 몇 번 이어졌나
    quiet: u32,
    hung: bool,
    /// MIDI 합성 맡김 10 초 묶음 (프레임마다 그 프레임 몫을 더함, `backlog` 는 가장 큰 값)
    pipe: PipeSum,
    pipe_frames: u32,
    /// 소리 빔 줄을 적은 수 (부팅 한 번에 40 줄까지)
    gap_lines: u32,
    /// 전면창 파일 연주 10 초 묶음 (곡이 도는 프레임만)
    play: PipeSum,
    play_frames: u32,
}

/// MIDI 합성 세는 값 묶음 ([`msx_core::msx::PipeStat`] 를 10 초 동안 더함)
#[derive(Clone, Copy, Default)]
struct PipeSum {
    launched: u32,
    late: u32,
    dropped: u32,
    cushion: u32,
    paired: u32,
    inline: u32,
    synth_dropped: u32,
    backlog: u32,
    under: u32,
    skipped: u32,
    /// 끝난 판이 일꾼에서 돈 시간 (눈금): 합·잰 판 수·가장 긴 것, 판에 붙은 도우미 수 가장 많은 것
    busy: u64,
    timed: u32,
    max: u64,
    helpers: u32,
}

impl PipeSum {
    fn add(&mut self, s: &msx_core::msx::PipeStat) {
        self.launched += s.launched;
        self.late += s.late;
        self.dropped += s.dropped;
        self.cushion += s.cushion;
        self.paired += s.paired;
        self.inline += s.inline;
        self.synth_dropped += s.synth_dropped;
        self.backlog = self.backlog.max(s.backlog);
        self.under += s.under;
        self.skipped += s.skipped;
        self.busy = self.busy.saturating_add(s.busy_ticks);
        self.timed += s.timed;
        self.max = self.max.max(s.max_ticks);
        self.helpers = self.helpers.max(s.helpers);
    }

    /// 판당 일꾼 시간 평균·가장 긴 것 (0.01 ms 단위, 못 쟀으면 0)
    fn block_ms100(&self, hz: u64) -> (u64, u64) {
        if hz == 0 || self.timed == 0 {
            return (0, 0);
        }
        let to = |t: u64| (u128::from(t) * 100_000 / u128::from(hz)) as u64;
        (to(self.busy / u64::from(self.timed)), to(self.max))
    }
}

/// 스캔 코드(PS/2 세트 1, 확장 = +0x80) 이름 — 자주 묻는 키만
fn key_name(k: u16) -> &'static str {
    match k {
        0x01 => "ESC",
        0x1C => "Enter",
        0x39 => "Space",
        0x0E => "BS",
        0x0F => "Tab",
        0xC8 => "Up",
        0xD0 => "Down",
        0xCB => "Left",
        0xCD => "Right",
        0x3B..=0x44 => "F-key",
        _ => "",
    }
}

impl AppLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// MIDI 합성 세는 값 (프레임마다 그 프레임 몫을 넘김 — 어느 고리든: MSX 가 돌 때·창·전면창·일시 정지). 10 초마다, 맡겼거나 늦었거나 이 코어가 만들었으면 한 줄 —
    /// 늦은 프레임은 쿠션으로 메웠거나(`cushion`) MIDI 만 그 프레임 빈 것이고 MSX 는 기다리지 않았다. `inline` = 무거운 롬 음원을 맡김 길 없이 만든 프레임(MSX 가 기다림)
    /// `hz` = 판당 일꾼 시간을 ms 로 바꿀 시계 눈금 (초당, 0 = 못 잼)
    pub fn pipe(&mut self, st: &msx_core::msx::PipeStat, hz: u64, out: &mut dyn FnMut(Arguments<'_>)) {
        // 소리 빔 감시 (2026-12-16): 크게 나던 MIDI 소리가 0.15 초 넘게 조용했다가 다시 남 — 그동안 어느 단계가 비었는지 (부팅 한 번에 40 줄까지)
        if st.gaps > 0 && self.gap_lines < 40 {
            self.gap_lines += 1;
            let g = st.gap;
            out(format_args!(
                "app: midi sound gap {} ms (at synth frame {}): {} quiet frames, {} exactly zero; worker path {}, chunk taken {}, chunk marked silent {}, worker late {}, cushion empty {}, synth skipped as idle {}, sound shed {}; MSX sent {} MIDI bytes ({} note-on) meanwhile; peak before {} after {}",
                g.frames * 1000 / 60, g.at, g.frames, g.zero, g.piped, g.took, g.silent_chunk, g.late, g.under, g.idle, g.shed, g.bytes, g.note_on, g.before, g.after
            ));
        }
        self.pipe.add(st);
        self.pipe_frames += 1;
        if self.pipe_frames >= 600 {
            let p = self.pipe;
            if p.launched > 0 || p.late > 0 || p.inline > 0 || p.synth_dropped > 0 {
                let (avg, max) = p.block_ms100(hz);
                out(format_args!(
                    "app: midi synth 10s: {} blocks given to the worker core, {} frames the worker was late (MSX did not wait): {} filled from the cushion, {} cushion empty (sound came later, no samples zeroed), {} frames of samples skipped, {} frames made on this core, {} MIDI bytes dropped, {} messages dropped at the synth MIDI IN, backlog {} bytes, {} blocks split inside the synth with a helper core, worker time per block avg {}.{:02} ms max {}.{:02} ms, helper workers per block {}",
                    p.launched, p.late, p.cushion, p.under, p.skipped, p.inline, p.dropped, p.synth_dropped, p.backlog, p.paired,
                    avg / 100, avg % 100, max / 100, max % 100, p.helpers
                ));
            }
            self.pipe = PipeSum::default();
            self.pipe_frames = 0;
        }
    }

    /// 이번 프레임에 파일 연주 요약 줄을 쓰나 (기기 이름을 그때만 구하려고)
    pub fn file_play_due(&self) -> bool {
        self.play_frames + 1 >= 600
    }

    /// 전면창 파일 연주 요약: 곡이 도는 프레임마다 `on` = (기계 칸 번호, 그 기기 이름)과 그 프레임의 세는 값. 10 초마다 한 줄 —
    /// 기기, 합성이 어디서 됐나(일꾼 / 이 코어 / 롬 음원 일 없음), 늦은 프레임·쿠션으로 메운 것·쿠션이 비어 늦게 나간 것·건너뛴 표본, 버린 바이트·메시지, 음원 MIDI IN 줄에 쌓인 바이트(가장 큰 값)
    /// 기기 이름은 줄을 쓸 프레임([`Self::file_play_due`])에만 채워 넘기면 된다
    pub fn file_play(&mut self, on: Option<(usize, &str)>, st: &msx_core::msx::PipeStat, out: &mut dyn FnMut(Arguments<'_>)) {
        let Some((dev, name)) = on else {
            self.play = PipeSum::default();
            self.play_frames = 0;
            return;
        };
        self.play.add(st);
        self.play_frames += 1;
        if self.play_frames >= 600 {
            let p = self.play;
            let at = if p.launched > 0 && p.inline == 0 {
                "on the worker core"
            } else if p.inline > 0 && p.launched == 0 {
                "on this core (MSX waits)"
            } else if p.inline > 0 {
                "on the worker core and this core"
            } else {
                "light (no ROM synth work)"
            };
            out(format_args!(
                "app: midi file 10s: device {} ({name}) synth {at}: {} blocks to the worker, {} late frames, {} cushion fills, {} cushion empty (sound came later, no samples zeroed), {} frames of samples skipped, {} frames made on this core, {} MIDI bytes dropped, {} messages dropped at the synth MIDI IN, backlog {} bytes",
                dev + 1,
                p.launched,
                p.late,
                p.cushion,
                p.under,
                p.skipped,
                p.inline,
                p.dropped,
                p.synth_dropped,
                p.backlog
            ));
            self.play = PipeSum::default();
            self.play_frames = 0;
        }
    }

    /// 프레임 끝마다. 적을 것이 있으면 `out` 으로 한 줄씩
    pub fn frame(&mut self, s: &Snap, out: &mut dyn FnMut(Arguments<'_>)) {
        if !self.started {
            self.started = true;
            self.last = *s;
            return;
        }
        let lpf = s.frame_lines.max(1);
        let ms = |lines: u32| lines * 1000 / (lpf * 60);
        // 키
        if s.unread != self.last.unread {
            let n = key_name(s.unread_key);
            out(format_args!(
                "app: key {:02X} {} (row {}) pressed, but the MSX program did not read that keyboard row for 20 frames - this press was lost",
                s.unread_key, n, s.unread_row
            ));
        }
        // 멈춤 (HALT + 인터럽트 꺼짐)
        let hung = s.halted && !s.iff1;
        if hung && !self.hung {
            out(format_args!("app: MSX stopped - HALT with interrupts off at PC {:04X} (program hung)", s.pc));
        }
        self.hung = hung;
        // 인터럽트 꺼짐: 끝난 것을 1 초에 한 번, 50 ms(3 프레임) 넘으면 (여러 초에 걸쳐도 끝났을 때 한 번, 전체 길이로).
        // 끝나지 않고 5 초를 넘기면 그때 한 번 먼저 알림
        self.di_sec = self.di_sec.max(s.di_done);
        if s.di_run == 0 {
            self.di_long = false;
        } else if s.di_run >= 5 * 60 * lpf && !self.di_long && !hung {
            self.di_long = true;
            out(format_args!(
                "app: MSX interrupts have been off for over {} ms and are still off (keyboard, timers and music wait meanwhile)",
                ms(s.di_run)
            ));
        }
        // MSX-MIDI
        let d = (
            s.tx.wrapping_sub(self.last.tx),
            s.ticks.wrapping_sub(self.last.ticks),
            s.missed.wrapping_sub(self.last.missed),
            s.clears.wrapping_sub(self.last.clears),
        );
        self.win = (self.win.0 + d.0, self.win.1 + d.1, self.win.2 + d.2, self.win.3 + d.3);
        // MIDI 자세한 기록: 보낸 프레임·한 프레임 최대·실기가 못 보낼 만큼 몰아 보낸 프레임·"보내기 준비 안 됨" 으로 기다린 횟수·조용하다 다시 시작한 때
        self.total_frames = self.total_frames.wrapping_add(1);
        if s.midi_on {
            let sent = d.0;
            let busy = s.tx_busy.wrapping_sub(self.last.tx_busy);
            let drop = s.tx_drop.wrapping_sub(self.last.tx_drop);
            if sent > 0 {
                if self.midi_idle >= 30 {
                    out(format_args!(
                        "app: midi first bytes at frame {} after {} ms of quiet ({} bytes in that frame)",
                        self.total_frames,
                        self.midi_idle * 1000 / 60,
                        sent
                    ));
                }
                self.midi_idle = 0;
                self.msec.bytes += sent;
                self.msec.frames += 1;
                self.msec.peak = self.msec.peak.max(sent);
                self.msec.cur_run += 1;
                self.msec.run = self.msec.run.max(self.msec.cur_run);
                if sent > BURST_BYTES {
                    self.msec.bursts += 1;
                    if self.burst_lines < 5 {
                        self.burst_lines += 1;
                        out(format_args!(
                            "app: midi burst at frame {}: {} bytes in one frame (31250 bps carries about {}), TX-not-ready polls {}, dropped {}",
                            self.total_frames, sent, BURST_BYTES, busy, drop
                        ));
                    }
                }
            } else {
                self.midi_idle = self.midi_idle.saturating_add(1);
                self.msec.cur_run = 0;
            }
            self.msec.busy += busy;
            self.msec.drop += drop;
        }
        self.frames += 1;
        self.win_frames += 1;
        if self.frames >= 60 {
            if s.midi_on && (self.msec.bytes > 0 || self.msec.busy > 0 || self.msec.drop > 0) {
                let m = self.msec;
                out(format_args!(
                    "app: midi detail 1s: {} bytes in {} of 60 frames, busiest frame {} bytes, longest run {} frames, {} frames over what 31250 bps carries, TX-not-ready polls {}, dropped {}, {} speed, MIDI path delay about {} ms (cushion {} + pipe 1 frames, not counting the sound card)",
                    m.bytes,
                    m.frames,
                    m.peak,
                    m.run,
                    m.bursts,
                    m.busy,
                    m.drop,
                    if s.real_speed { "real" } else { "fast" },
                    (u32::from(s.cushion) + 1) * 1000 / 60,
                    s.cushion
                ));
            }
            self.msec = MidiSec::default();
            if self.di_sec >= 3 * lpf && !hung {
                out(format_args!(
                    "app: MSX interrupts were off for {} ms in a row (keyboard, timers and music wait meanwhile)",
                    ms(self.di_sec)
                ));
            }
            self.di_sec = 0;
            self.frames = 0;
        }
        // 프로그램이 MIDI 를 쓰는 동안(보내거나 깃발을 지움)만 적는다. 안 쓰는 부팅·BIOS 중의 타이머 틱은 놓쳐도 이상한 것이 아님
        if self.win_frames >= 600 || (self.win_frames.is_multiple_of(60) && (self.win.0 > 0 || self.quiet == 0) && self.win.2 > 0 && self.win.3 > 0) {
            let (tx, ticks, missed, clears) = self.win;
            // 보낸 바이트가 없이 타이머만 쓰는 프로그램(게임의 박자)은 처음 한 줄 뒤로 1 분에 한 줄 — 매초 줄이 부팅 기록 자리를 다 차지하지 않게
            let quiet_due = tx == 0 && self.quiet.is_multiple_of(6);
            if tx == 0 && clears > 0 {
                self.quiet += 1;
            } else if tx > 0 {
                self.quiet = 0;
            }
            if s.midi_on && (tx > 0 || (clears > 0 && quiet_due)) {
                let secs = self.win_frames.div_ceil(60);
                out(format_args!(
                    "app: midi {secs}s: sent {tx} bytes, timer {ticks} ticks ({}/s), program cleared {clears}, missed {missed}{}",
                    ticks / secs.max(1),
                    if missed > 0 && clears > 0 { " - timer interrupts came faster than the program handled them" } else { "" }
                ));
            }
            self.win = (0, 0, 0, 0);
            self.win_frames = 0;
            self.burst_lines = 0;
        }
        self.last = *s;
    }
}

/// 가상 하드 파일 한 건 (`vol` 0~5 = 하드 1~6)
pub fn file(vol: usize, path: &[u8], size: u32, wrote: bool, out: &mut dyn FnMut(Arguments<'_>)) {
    let p = core::str::from_utf8(path).unwrap_or("?");
    if wrote {
        out(format_args!("app: hard {} saved {} ({} B)", vol + 1, p, size));
    } else {
        out(format_args!("app: hard {} read {} ({} B) from the start", vol + 1, p, size));
    }
}


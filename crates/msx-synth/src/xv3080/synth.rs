// made in Kim.T.W. 수정일 : 2026-12-13
//! XV-3080 (GM 모드) 을 GS 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 로 도는 보드를 48 kHz 로 바꿔 주고(거르는 변환, [`crate::resample`])
//! 24비트 소리를 16비트로 줄인다. JV-1080·SC-8850 껍데기와 같은 틀이다.
//! 보드는 gearmulator `88emu` 의 `boards/miig5.cpp` 이식 (GPL-3.0), 이 파일은 그 바깥 껍데기.
//! 소리 크기 맞춤은 Nuked-SC55-P256 의 `LevelMatchDb()` 생각(같은 곡에서 모델마다 dB 를 더해 SC-55 크기에 맞춤)을 따라 기기 크기 맞춤 표 [`crate::level`] 한 곳에서 한다.
//!
//! 롬(CPU 256 KiB · 프로그램 2 MiB · 풀어 둔 웨이브 32 MiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`, 웨이브는 복사하지 않는다 — P256 의 "제자리 매핑"과 같다).
//! 켜는 시간표(8 초 → 공장 초기화 → GM 키, 약 15 초어치)는 `render` 가 표본마다 밟으므로 `start` 는 바로 돌아온다. 그동안 들어온 MIDI 는 줄에서 기다린다.
//! 소리를 내지 않고 먼저 켜 두려면 [`Xv3080Synth::boot_run`] 을 조금씩(예: 512 표본) 시간 몫 안에서 부른다.

use super::board::{BoardRoms, Xv3080, CPU_ROM_SIZE, PROGRAM_ROM_SIZE, SAMPLE_RATE, WAVE_SIZE};
use crate::gs::{CharLcd, GsSynth};
use crate::sc8850::par::ParRun;

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;
/// GM 모드라 GS 리셋 대신 GM System On
const GM_ON: [u8; 6] = [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];

/// 24비트 보드 출력을 16비트로 줄일 때의 배수 (1/256 단위, `v * GAIN_Q8 >> 16`, 256 = 1 배 = SC-8850 껍데기의 `>> 8` 와 같음). 넘치면 자른다(포화).
/// 2026-12-13: 예전의 320(+1.9 dB, 한 음으로 SC-8850 에 맞춘 값)은 기기 크기 맞춤 표 [`crate::level`] 로 옮겼다 — 모든 기기를 같은 곡들로 SC-55mkII 에 맞춤
pub const GAIN_Q8: i32 = 256;

/// 전면창 단추 번호 — JV-1080 그림과 같은 자리라 같은 번호를 쓴다 ([`crate::jv1080::synth::btn`]: PATCH·RHYTHM·PERFORM·UTILITY·EDIT·WRITE·숫자 1~8·SETUP)
pub use crate::jv1080::synth::btn;

/// 단추 번호 → 앞면 스위치 행렬 코드 (행 * 8 + 열). 2026-12-13 PC 시험(진짜 롬으로 켜고 GM·PATCH 화면에서 하나씩 눌러 LCD 를 읽음)으로 찾은 값:
/// PATCH 0x06 · RHYTHM 0x05 · PERFORM 0x07 · UTILITY 0x17 ("UTIL WRITE COPY INIT XFER PROTECT") · EDIT 자리 = 0x28 (편집 첫 쪽 TVA — 0x28~0x2f 가 편집 쪽 여덟 개) ·
/// WRITE 자리 = ENTER 0x26 · 1~4 = 0x00~0x03 (톤 고르기 — PATCH 에서 0x01 은 "tone=-2--") · 5 = 커서 ◀ 0x22 (GM 에서 part=2 → 1) · 6 = 커서 ▶ 0x1c (part=1 → 2) ·
/// 7 = 값 − 0x1a · 8 = 값 + 0x1d (Piano 1 → Piano 1w) · SETUP = SYSTEM 0x16 ("SYSTEM … SETUP")
pub const KEY_OF: [u8; btn::COUNT] = [0x06, 0x05, 0x07, 0x17, 0x28, 0x26, 0x00, 0x01, 0x02, 0x03, 0x22, 0x1c, 0x1a, 0x1d, 0x16];

/// 롬으로 도는 XV-3080
pub struct Xv3080Synth {
    board: Xv3080,
    cpu: &'static [u8],
    program: &'static [u8],
    wave: &'static [u8],
    ready: bool,
    frac: u32,
    steps: u32,
    rs: crate::resample::Resampler,
    par: Option<&'static (dyn ParRun + Sync)>,
    /// 지난 단추 판 (바뀐 비트만 앞면 키로)
    btn: u32,
}

impl Default for Xv3080Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Xv3080Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self {
            board: Xv3080::new(),
            cpu: &[],
            program: &[],
            wave: &[],
            ready: false,
            frac: 0,
            steps: 0,
            rs: crate::resample::Resampler::new(),
            par: None,
            btn: 0,
        }
    }

    /// 두 XP 의 목소리 준비를 나란히 할 길을 끼운다 (`None` 이면 혼자 차례로). 소리는 비트까지 같다.
    pub fn set_par(&mut self, par: Option<&'static (dyn ParRun + Sync)>) {
        self.par = par;
    }

    /// 롬을 물리고 전원을 켠다 (공장 초기화 뒤 GM 모드, 원본 기본값). 크기가 틀리면 `false`.
    pub fn start(&mut self, cpu: &'static [u8], program: &'static [u8], wave: &'static [u8]) -> bool {
        if cpu.len() != CPU_ROM_SIZE || program.len() != PROGRAM_ROM_SIZE || wave.len() != WAVE_SIZE {
            return false;
        }
        self.cpu = cpu;
        self.program = program;
        self.wave = wave;
        let roms = BoardRoms { cpu, program, wave };
        if !self.board.setup(&roms, true) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.steps = 0;
        self.btn = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// 켜는 시간표가 끝나 GM 모드인가
    pub fn booted(&self) -> bool {
        self.board.booted()
    }

    /// 켜는 시간표를 소리 없이 `samples` 표본(32 kHz)까지 밟는다 — 부르는 쪽이 시간 몫 안에서 조금씩 (예: 512 표본 ≈ 16 ms 어치).
    /// 다 켜졌으면 바로 `true` (그 뒤는 `render` 가 잇는다).
    pub fn boot_run(&mut self, samples: u32) -> bool {
        if !self.ready {
            return false;
        }
        let roms = BoardRoms { cpu: self.cpu, program: self.program, wave: self.wave };
        for _ in 0..samples {
            if self.board.booted() {
                break;
            }
            match self.par {
                Some(p) => self.board.render_sample_par(&roms, p),
                None => self.board.render_sample(&roms),
            };
            self.steps = self.steps.wrapping_add(1);
        }
        self.board.booted()
    }

    /// 보드 (진단용 읽기)
    pub fn board(&self) -> &Xv3080 {
        &self.board
    }

    fn pull(&mut self) {
        let roms = BoardRoms { cpu: self.cpu, program: self.program, wave: self.wave };
        let (l, r) = match self.par {
            Some(p) => self.board.render_sample_par(&roms, p),
            None => self.board.render_sample(&roms),
        };
        self.steps = self.steps.wrapping_add(1);
        let g = |v: i32| ((i64::from(v) * i64::from(GAIN_Q8)) >> 16).clamp(-32767, 32767) as i32;
        self.rs.push(g(l), g(r));
    }
}

impl GsSynth for Xv3080Synth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.board.midi_in(b);
        }
    }

    fn reset(&mut self) {
        for b in GM_ON {
            self.midi(b);
        }
    }

    fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len());
        for i in 0..n {
            if !self.ready {
                l[i] = 0;
                r[i] = 0;
                continue;
            }
            self.frac = self.frac.wrapping_add(STEP);
            while self.frac >= 0x10000 {
                self.frac -= 0x10000;
                self.pull();
            }
            (l[i], r[i]) = self.rs.out(self.frac);
        }
    }

    fn model_name(&self) -> &'static str {
        "XV-3080"
    }

    fn close(&mut self) {
        self.ready = false;
    }

    fn steps(&self) -> u32 {
        self.steps
    }

    fn voices(&self) -> Option<u8> {
        Some(self.board.active_voices())
    }

    fn char_lcd(&self) -> Option<CharLcd> {
        let l = self.board.lcd();
        (self.ready && l.on()).then(|| (l.text(), *l.cgram()))
    }

    fn par(&self) -> Option<&'static (dyn ParRun + Sync)> {
        self.par
    }

    fn midi_dropped(&self) -> u32 {
        self.board.midi_in_dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.board.midi_in_backlog() as u32
    }

    /// 앞면 단추 (바뀐 비트만 스위치 행렬 키로). 켜는 시간표 도중에는 받지 않는다
    fn set_buttons(&mut self, mask: u32) {
        if !self.ready || !self.board.booted() {
            return;
        }
        let keys = mask & ((1 << btn::COUNT) - 1);
        let diff = keys ^ self.btn;
        for (i, &code) in KEY_OF.iter().enumerate() {
            if diff >> i & 1 != 0 {
                self.board.set_key(code, keys >> i & 1 != 0);
            }
        }
        self.btn = keys;
    }
}

impl core::fmt::Debug for Xv3080Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Xv3080Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}

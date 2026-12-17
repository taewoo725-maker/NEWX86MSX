// made in Kim.T.W. 수정일 : 2026-12-13
//! MV-30 을 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 보드를 48 kHz 로 바꾸고([`crate::resample`]) 24비트 소리를 16비트로 줄인다.
//! JV-1080 껍데기(`jv1080/synth.rs`)와 같은 틀이다. 보드는 gearmulator `88emu` 의 `boards/mv30.cpp` 이식 (GPL-3.0).
//!
//! MV-30 은 GM·GS 음원이 아니다: 8 파트 (켜면 파트 1~7 = 채널 1~7 의 음색 1~7, 파트 8 = 채널 10 의 리듬). 프로그램 체인지는
//! 그 파트의 음색(지금 곡의 음색 128 개 중 하나)을 고르고, CC7·CC10 이 레벨·팬. 시스템 익스클루시브는 받지 않는다.
//!
//! 부팅(시스템 디스크에서 OS 읽기)은 에뮬레이션으로 약 19 초다. `render` 만 불러도 실시간으로 켜지지만, MSX 가 멈추지 않게
//! 호출 쪽이 [`Mv30Synth::boot_step`] 을 시간을 나눠 불러 빨리 켤 수 있다. 켜지기 전 MIDI 는 줄에서 기다린다.
//! 롬(부트 16 KiB · 디스크 720 KiB · 풀어 둔 웨이브 4 MiB · LCD 글꼴 1 KiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`).

use super::board::{BootProgress, Mv30, Roms, BOOT_SIZE, SAMPLE_RATE, WAVE_SPACE};
use super::lcd;
use crate::gs::GsSynth;

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;

/// 보드의 24비트 출력(DAC 16비트 × 256)을 16비트로 줄일 때의 배수 (1/256 단위, 256 = 1 배). 넘치면 자른다(포화).
/// 기기 사이 크기 맞춤은 이 값이 아니라 기기 크기 맞춤 표 [`crate::level`] 한 곳에서 한다 (2026-12-13)
pub const GAIN_Q8: i32 = 256;

/// 전면창 단추 번호 (`set_buttons` 판의 비트 번호) — X86MIDI MV-30 그림의 단추 차례
pub mod btn {
    /// F1~F4 = 0..=3
    pub const F1: u8 = 0;
    /// 숫자 1~9 = 4..=12, 0 = 13
    pub const NUM1: u8 = 4;
    pub const NUM0: u8 = 13;
    /// `.` (EXIT 로 씀) · ENT
    pub const DOT: u8 = 14;
    pub const ENT: u8 = 15;
    /// REW · FF · STOP · PLAY · REC
    pub const REW: u8 = 16;
    pub const FF: u8 = 17;
    pub const STOP: u8 = 18;
    pub const PLAY: u8 = 19;
    pub const REC: u8 = 20;
    /// 단추 수
    pub const COUNT: usize = 21;
}

/// 단추 번호 → 앞면 스위치 번호 ([`super::board::button`]). 그림의 `.` 는 실물 숫자판에 없어 EXIT 로, REW·FF 는 마디 −/+, STOP 은 START/STOP
pub const KEY_OF: [u8; btn::COUNT] = {
    use super::board::button as b;
    [
        b::F1,
        b::F2,
        b::F3,
        b::F4,
        b::NUM1,
        b::NUM2,
        b::NUM3,
        b::NUM4,
        b::NUM5,
        b::NUM6,
        b::NUM7,
        b::NUM8,
        b::NUM9,
        b::NUM0,
        b::EXIT,
        b::ENTER,
        b::MEASURE_DEC,
        b::MEASURE_INC,
        b::START_STOP,
        b::PLAY,
        b::RECORD,
    ]
};

/// 롬으로 도는 MV-30
pub struct Mv30Synth {
    board: Mv30,
    boot: &'static [u8],
    disk: &'static [u8],
    waves: &'static [u8],
    font: &'static [u8],
    ready: bool,
    frac: u32,
    steps: u32,
    rs: crate::resample::Resampler,
}

impl Default for Mv30Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Mv30Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self {
            board: Mv30::new(),
            boot: &[],
            disk: &[],
            waves: &[],
            font: &[],
            ready: false,
            frac: 0,
            steps: 0,
            rs: crate::resample::Resampler::new(),
        }
    }

    fn roms(&self) -> Roms<'static> {
        Roms { boot: self.boot, disk: self.disk, waves: self.waves, font: self.font }
    }

    /// 롬을 물리고 전원을 넣는다 (바로 돌아옴 — 부팅은 `boot_step`·`render` 가 밟는다). 크기가 틀리면 `false`.
    /// `waves` 는 [`super::board::descramble_wave`] 로 A~F 를 풀어 둔 4 MiB, `font` 는 없으면 빈 조각.
    pub fn start(&mut self, boot: &'static [u8], disk: &'static [u8], waves: &'static [u8], font: &'static [u8]) -> bool {
        if boot.len() != BOOT_SIZE || waves.len() < WAVE_SPACE {
            return false;
        }
        self.boot = boot;
        self.disk = disk;
        self.waves = waves;
        self.font = font;
        let roms = self.roms();
        if !self.board.setup(&roms) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.steps = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// 부팅을 최대 `max_samples` (32 kHz 표본) 만큼 소리 없이 돌린다. 끝났으면 `true`
    pub fn boot_step(&mut self, max_samples: u32) -> bool {
        if !self.ready {
            return false;
        }
        let roms = self.roms();
        let done = self.board.boot_step(&roms, max_samples);
        if self.board.boot_progress().failed {
            self.ready = false;
        }
        done
    }

    /// OS 가 켜져 MIDI 를 받나
    pub fn booted(&self) -> bool {
        self.board.booted()
    }

    /// 부팅 진행
    pub fn boot_progress(&self) -> BootProgress {
        self.board.boot_progress()
    }

    /// 보드 (진단용 읽기)
    pub fn board(&self) -> &Mv30 {
        &self.board
    }

    /// 앞면 스위치 전부 (비트 n = [`super::board::button`] n)
    pub fn set_panel(&mut self, buttons: u64) {
        if self.ready {
            self.board.set_buttons(buttons);
        }
    }

    /// 다이얼
    pub fn turn_dial(&mut self, detents: i32) {
        if self.ready {
            self.board.turn_dial(detents);
        }
    }

    /// 240 × 64 LCD 그림 (줄당 30 바이트, 왼쪽 점 = 높은 비트). 꺼져 있으면 `false`
    pub fn lcd_bitmap(&self, out: &mut [u8; lcd::BYTES]) -> bool {
        if !self.ready {
            return false;
        }
        self.board.lcd_bitmap(self.font, out);
        true
    }

    /// LCD 가 바뀔 때마다 느는 수 (바뀐 때만 다시 그리기)
    pub fn lcd_generation(&self) -> u32 {
        self.board.lcd().generation()
    }

    fn pull(&mut self) {
        let roms = self.roms();
        let (l, r) = self.board.render_sample(&roms);
        self.steps = self.steps.wrapping_add(1);
        let g = |v: i32| ((i64::from(v) * i64::from(GAIN_Q8)) >> 16).clamp(-32767, 32767) as i32;
        self.rs.push(g(l), g(r));
    }
}

impl GsSynth for Mv30Synth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.board.midi_in(b);
        }
    }

    /// GS 리셋이 없는 모듈이라 16 채널 모두에 All Sound/Notes Off·Reset All Controllers 를 보낸다
    fn reset(&mut self) {
        for ch in 0..16u8 {
            for m in [[0xB0 | ch, 123, 0], [0xB0 | ch, 121, 0]] {
                for b in m {
                    self.midi(b);
                }
            }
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
        "MV-30"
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

    fn midi_dropped(&self) -> u32 {
        self.board.midi_dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.board.midi_backlog() as u32
    }

    /// 전면창 단추 판 (비트 n = [`btn`] n — [`KEY_OF`] 로 앞면 스위치에). 켜지기 전에는 받지 않는다. 스위치를 직접 누르려면 [`Mv30Synth::set_panel`]
    fn set_buttons(&mut self, mask: u32) {
        if self.ready && self.board.booted() {
            let mut panel = 0u64;
            for (i, &code) in KEY_OF.iter().enumerate() {
                if mask >> i & 1 != 0 {
                    panel |= 1 << code;
                }
            }
            self.board.set_buttons(panel);
        }
    }

    fn lcd_wide_gen(&self) -> Option<u32> {
        self.ready.then(|| self.lcd_generation())
    }

    fn lcd_wide(&self, out: &mut [u8; crate::gs::WIDE_BYTES]) -> bool {
        self.lcd_bitmap(out)
    }
}

impl core::fmt::Debug for Mv30Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mv30Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}

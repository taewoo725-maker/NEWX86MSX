// made in Kim.T.W. 수정일 : 2026-12-13
//! JV-1080 (GM 모드) 을 GS 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 로 도는 보드를 48 kHz 로 바꿔 주고(거르는 변환, [`crate::resample`])
//! 24비트 소리를 16비트로 줄인다. SC-8850 껍데기(`sc8850/synth.rs`)와 같은 틀이다.
//! 보드는 gearmulator `88emu` 의 `boards/nu10b.cpp` 이식 (GPL-3.0), 이 파일은 그 바깥 껍데기 (원본 `hardwareDevice.cpp` 의 Nu10b 갈래에 해당).
//!
//! 롬(CPU 64 KiB · 프로그램 1 MiB · 풀어 둔 웨이브 8 MiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`).
//! 웨이브 롬 칩 4 개를 푸는 것은 [`super::board::descramble_waves`] (덩어리마다 나눠 하려면 `descramble_wave_block`).
//! 켜는 시간표(공장 초기화 → SHIFT + PERFORM)는 `render` 가 표본마다 밟으므로 `start` 는 바로 돌아온다. 그동안 들어온 MIDI 는 줄에서 기다린다.

use super::board::{BoardRoms, Jv1080, CPU_ROM_SIZE, PROGRAM_ROM_SIZE, SAMPLE_RATE, WAVE_SIZE};
use super::gate_array::key;
use crate::gs::{CharLcd, GsSynth};

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;
/// GM 모드라 GS 리셋 대신 GM System On
const GM_ON: [u8; 6] = [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];

/// 24비트 보드 출력을 16비트로 줄일 때의 배수 (1/256 단위, 256 = 1 배 = SC-8850 껍데기의 `>> 8` 와 같음). 넘치면 자른다(포화).
/// 2026-12-13: 예전의 384(+3.5 dB, 한 음으로 SC-8850 에 맞춘 값)는 기기 크기 맞춤 표 [`crate::level`] 로 옮겼다 — 모든 기기를 같은 곡들로 SC-55mkII 에 맞춤
pub const GAIN_Q8: i32 = 256;

/// 전면창 단추 번호 (`set_buttons` 판의 비트) — 그림 `X86MIDI_20_JV1080.png` 의 단추 차례
pub mod btn {
    pub const PATCH: u8 = 0;
    pub const RHYTHM: u8 = 1;
    pub const PERFORM: u8 = 2;
    pub const UTILITY: u8 = 3;
    pub const EDIT: u8 = 4;
    pub const WRITE: u8 = 5;
    /// 숫자 단추 1~8 = 6..=13
    pub const NUM1: u8 = 6;
    pub const SETUP: u8 = 14;
    /// 단추 수
    pub const COUNT: usize = 15;
}

/// 단추 번호 → 앞면 스위치 행렬 코드 (행 * 8 + 열). 2026-12-13 PC 시험(LCD 를 읽어 하나씩 눌러 봄)으로 찾은 값:
/// PATCH 0x0e · RHYTHM 0x16 · PERFORM 0x06 · UTILITY 0x04 (원본 이름) · EDIT 자리 = 0x0c (MASTER 효과 스위치 쪽) · WRITE 자리 = ENTER 0x1f ·
/// 1~4 = 0x01·0x02·0x09·0x11 (PATCH 에서 누르면 '*' 편집 표시 — 톤 스위치로 봄) · 5 = 0x19 커서 ◀ · 6 = 0x1c 커서 ▶ · 7 = 0x18 값 − · 8 = 0x1b 값 + ·
/// SETUP = 0x13 (MIDI·시스템 설정 쪽)
pub const KEY_OF: [u8; btn::COUNT] = [
    key::PATCH,
    0x16,
    key::PERFORM,
    key::UTILITY,
    0x0c,
    key::ENTER,
    0x01,
    0x02,
    0x09,
    0x11,
    0x19,
    key::CURSOR_RIGHT,
    0x18,
    0x1b,
    0x13,
];

/// 앞면 EXIT 키의 스위치 행렬 코드 (그림에는 없는 단추 — 2026-12-13 PC 시험: GM 모드 UTILITY 의 "[Press ENTER]" 쪽에서 0x1e 만 GM 연주 화면으로 돌아감)
const KEY_EXIT: u8 = 0x1e;
/// 누르기 전에 EXIT 를 먼저 누르는 모드 단추 (PATCH·RHYTHM·PERFORM)
const MODE_KEYS: u32 = 1 << btn::PATCH | 1 << btn::RHYTHM | 1 << btn::PERFORM;

/// `set_buttons` 판에서 CUTOFF 값(0~127)이 놓이는 자리
pub const CC_CUT_SHIFT: u32 = 16;
/// RESO 값(0~127) 자리
pub const CC_RES_SHIFT: u32 = 23;
/// 판에 CUTOFF·RESO 값이 들어 있다는 표시 (없으면 값은 그대로 둔다 — 창을 닫으며 모두 뗄 때)
pub const CC_VALID: u32 = 1 << 30;
/// CUTOFF·RESO 손잡이의 처음 값 (가운데 = 바꾸지 않음)
pub const CC_CENTER: u8 = 64;

/// 손잡이 값을 단추 판 비트로
pub const fn cc_bits(cutoff: u8, reso: u8) -> u32 {
    CC_VALID | ((cutoff as u32 & 0x7f) << CC_CUT_SHIFT) | ((reso as u32 & 0x7f) << CC_RES_SHIFT)
}

/// 롬으로 도는 JV-1080
pub struct Jv1080Synth {
    board: Jv1080,
    cpu: &'static [u8],
    program: &'static [u8],
    wave: &'static [u8],
    ready: bool,
    frac: u32,
    steps: u32,
    rs: crate::resample::Resampler,
    /// 지난 단추 판 (바뀐 비트만 앞면 키로)
    btn: u32,
    /// 지금 CUTOFF(CC74)·RESO(CC71) 값 (처음 64 = 보낸 적 없음)
    cc: [u8; 2],
    /// 아직 흐름에 넣지 못한 손잡이 (비트 0 = CUTOFF, 1 = RESO). 곡의 메시지 한가운데에는 끼우지 않고 메시지 사이에서 넣는다
    cc_due: u8,
    /// 손잡이 CC 를 넣던 채널 (16 채널을 다 넣기 전에 곡 메시지가 끼면 여기서 이어 간다)
    cc_ch: [u8; 2],
}

impl Default for Jv1080Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Jv1080Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self {
            board: Jv1080::new(),
            cpu: &[],
            program: &[],
            wave: &[],
            ready: false,
            frac: 0,
            steps: 0,
            rs: crate::resample::Resampler::new(),
            btn: 0,
            cc: [CC_CENTER; 2],
            cc_due: 0,
            cc_ch: [0; 2],
        }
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
        self.cc = [CC_CENTER; 2];
        self.cc_due = 0;
        self.rs.design(SAMPLE_RATE);
        true
    }

    /// 켜는 시간표가 끝나 GM 모드인가
    pub fn booted(&self) -> bool {
        self.board.booted()
    }

    /// 보드 (진단용 읽기)
    pub fn board(&self) -> &Jv1080 {
        &self.board
    }

    /// 밀린 손잡이 CC 를 곡 흐름의 메시지 사이에 넣는다 (곡이 메시지 한가운데면 다음 바이트 뒤로 미룸)
    fn flush_cc(&mut self) {
        for (k, cc) in [(0usize, 74u8), (1, 71)] {
            while self.cc_due >> k & 1 != 0 {
                let ch = self.cc_ch[k];
                if !self.board.midi_in_message(&[0xB0 | ch, cc, self.cc[k]]) {
                    return;
                }
                if ch >= 15 {
                    self.cc_due &= !(1 << k);
                } else {
                    self.cc_ch[k] = ch + 1;
                }
            }
        }
    }

    /// 줄이 차서 버린 MIDI 메시지 수
    pub fn midi_dropped(&self) -> u32 {
        self.board.midi_in_dropped()
    }

    fn pull(&mut self) {
        let roms = BoardRoms { cpu: self.cpu, program: self.program, wave: self.wave };
        let (l, r) = self.board.render_sample(&roms);
        self.steps = self.steps.wrapping_add(1);
        let g = |v: i32| ((i64::from(v) * i64::from(GAIN_Q8)) >> 16).clamp(-32767, 32767) as i32;
        self.rs.push(g(l), g(r));
    }
}

impl GsSynth for Jv1080Synth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.board.midi_in(b);
            if self.cc_due != 0 {
                self.flush_cc();
            }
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
        "JV-1080"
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

    fn midi_dropped(&self) -> u32 {
        self.board.midi_in_dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.board.midi_in_backlog() as u32
    }

    /// 앞면 단추(바뀐 비트만 스위치 행렬 키로)와 CUTOFF·RESO 손잡이(바뀌면 16 채널 모두에 CC74·CC71). 켜는 시간표 도중에는 키를 받지 않는다.
    /// CC 는 곡 흐름의 메시지 사이에만 끼운다 — 곡이 메시지 한가운데(예: `90 3C` 까지 온 뒤 프레임이 끝남)일 때 끼우면 노트가 깨지고 달리는 상태가 바뀐다
    fn set_buttons(&mut self, mask: u32) {
        if !self.ready {
            return;
        }
        let keys = mask & ((1 << btn::COUNT) - 1);
        if self.board.booted() {
            let diff = keys ^ self.btn;
            for (i, &code) in KEY_OF.iter().enumerate() {
                if diff >> i & 1 != 0 {
                    let down = keys >> i & 1 != 0;
                    // 모드 단추(PATCH·RHYTHM·PERFORM)는 먼저 EXIT 를 한 번 누른다: 그림에 EXIT 단추가 없어, GM 모드에서 UTILITY 를 누르면 뜨는
                    // "GM … [Press ENTER]" 같은 쪽에 들어가면 펌웨어가 모드 단추를 받지 않아 전면창 단추가 모두 안 먹는 것처럼 보였다 (2026-12-13).
                    // 연주 화면에서 EXIT 는 아무 일도 안 한다
                    if down && MODE_KEYS >> i & 1 != 0 {
                        self.board.set_key(KEY_EXIT, true);
                        self.board.set_key(KEY_EXIT, false);
                    }
                    self.board.set_key(code, down);
                }
            }
            self.btn = keys;
        }
        if mask & CC_VALID != 0 {
            let want = [(mask >> CC_CUT_SHIFT & 0x7f) as u8, (mask >> CC_RES_SHIFT & 0x7f) as u8];
            for (k, &w) in want.iter().enumerate() {
                if w != self.cc[k] {
                    // 16 채널 다 다시 (넣던 중에 값이 또 바뀌어도 처음부터 새 값으로)
                    self.cc[k] = w;
                    self.cc_due |= 1 << k;
                    self.cc_ch[k] = 0;
                }
            }
            // 곡이 메시지 한가운데면 미룬다 (곡 바이트가 들어올 때 `midi` 에서 다시)
            self.flush_cc();
        }
    }
}

impl core::fmt::Debug for Jv1080Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Jv1080Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}

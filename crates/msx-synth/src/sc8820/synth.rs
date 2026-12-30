// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8820 을 GS 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 로 도는 보드를 48 kHz 로 바꿔 주고(거르는 변환, [`crate::resample`]) 24비트 소리를 16비트로 줄인다.
//! gearmulator `88emu` 의 `boards/sc8820.cpp` 이식(GPL-3.0)을 감싼다.
//! 롬(CPU 64 KiB · 프로그램 2 MiB · 웨이브 16 MiB + 8 MiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`).

use super::board::{BoardRoms, Button, Sc8820, SAMPLE_RATE};
use crate::gs::GsSynth;
use crate::sc8850::par::ParRun;

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;
const GS_RESET: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7];

/// 롬으로 도는 SC-8820
pub struct Sc8820Synth {
    board: Sc8820,
    cpu: &'static [u8],
    program: &'static [u8],
    wave0: &'static [u8],
    wave1: &'static [u8],
    ready: bool,
    frac: u32,
    prev: [i32; 2],
    cur: [i32; 2],
    steps: u32,
    /// 48 kHz 변환기 (2026-12-12 선형 보간 → 거르는 변환, [`crate::resample`])
    rs: crate::resample::Resampler,
    /// 몰려 온 MIDI: 보드의 받는 자리가 빌 때마다 이어 넣는다 (자리가 없으면 보드가 말없이 버렸음)
    wire: crate::wire::WireQueue,
    /// 앞 단추 판 (바뀐 단추만 핀에 넣으려고)
    btn: u32,
    /// 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 두 코어에 나눌 길 (`None` 이면 혼자 차례로 — 소리는 같다)
    par: Option<&'static (dyn ParRun + Sync)>,
}

/// 전면창 단추 판의 SC-8820 단추 비트 (88emu `sc8820.cpp` 와 같음): 0 = INST MAP (PE6), 1 = VOLUME 누르기 = PREVIEW (PE7) — 2026-12-12
pub const BTN_INST_MAP: u8 = 0;
/// VOLUME 손잡이 누르기 (견본 음)
pub const BTN_VOLUME_PUSH: u8 = 1;

impl Default for Sc8820Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc8820Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self {
            board: Sc8820::new(),
            cpu: &[],
            program: &[],
            wave0: &[],
            wave1: &[],
            ready: false,
            frac: 0,
            prev: [0; 2],
            cur: [0; 2],
            steps: 0,
            rs: crate::resample::Resampler::new(),
            wire: crate::wire::WireQueue::new(),
            btn: 0,
            par: None,
        }
    }

    /// LSP 와 XP 목소리 준비를 나란히 돌릴 길을 끼운다 (`None` 이면 혼자). 소리는 비트까지 같다. 껍데기가 일꾼 풀로 만든 [`ParRun`] 을 준다.
    pub fn set_par(&mut self, par: Option<&'static (dyn ParRun + Sync)>) {
        self.par = par;
    }

    /// 롬을 물리고 전원을 켠다. 크기가 틀리면 `false` (CPU 64 KiB · 프로그램 2 MiB · 웨이브0 16 MiB · 웨이브1 8 MiB).
    pub fn start(
        &mut self,
        cpu: &'static [u8],
        program: &'static [u8],
        wave0: &'static [u8],
        wave1: &'static [u8],
    ) -> bool {
        let roms = BoardRoms::new(cpu, program, wave0, wave1);
        if !roms.sizes_ok() {
            return false;
        }
        self.cpu = cpu;
        self.program = program;
        self.wave0 = wave0;
        self.wave1 = wave1;
        if !self.board.setup(&roms) {
            return false;
        }
        self.ready = true;
        self.frac = 0;
        self.prev = [0; 2];
        self.cur = [0; 2];
        self.steps = 0;
        self.rs.design(SAMPLE_RATE);
        self.wire.clear();
        true
    }

    /// 기다리는 바이트를 보드에 자리가 있는 만큼
    fn drain(&mut self) {
        while self.wire.backlog() > 0 && self.board.midi_room() {
            let Some(b) = self.wire.tick(0) else { break };
            self.board.usb_midi_in0(&[b]);
        }
    }

    fn pull(&mut self) {
        self.drain();
        let roms = BoardRoms::new(self.cpu, self.program, self.wave0, self.wave1);
        let (l, r) = match self.par {
            Some(p) => self.board.render_sample_par(&roms, p),
            None => self.board.render_sample(&roms),
        };
        self.steps = self.steps.wrapping_add(1);
        self.prev = self.cur;
        self.cur = [(l >> 8).clamp(-32767, 32767), (r >> 8).clamp(-32767, 32767)];
        self.rs.push(self.cur[0], self.cur[1]);
    }

    /// 앞면 램프 16비트 (원본 `leds()`)
    pub fn leds(&self) -> u16 {
        self.board.leds()
    }
}

impl GsSynth for Sc8820Synth {
    fn ready(&self) -> bool {
        self.ready
    }

    fn midi(&mut self, b: u8) {
        if self.ready {
            self.wire.push(b);
            self.drain();
        }
    }

    fn midi_dropped(&self) -> u32 {
        self.wire.dropped()
    }

    fn midi_backlog(&self) -> u32 {
        self.wire.backlog()
    }

    fn reset(&mut self) {
        for b in GS_RESET {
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
        "SC-8820"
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

    fn par(&self) -> Option<&'static (dyn ParRun + Sync)> {
        self.par
    }

    fn set_buttons(&mut self, mask: u32) {
        // 0 번은 전원이 아니라 INST MAP (이 기종에는 전원 단추 입력이 없음)
        let changed = (mask ^ self.btn) & 3;
        self.btn = mask & 3;
        if !self.ready || changed == 0 {
            return;
        }
        for (bit, b) in [(BTN_INST_MAP, Button::InstMap), (BTN_VOLUME_PUSH, Button::VolumePush)] {
            if changed & (1 << bit) != 0 {
                self.board.set_button(b, mask & (1 << bit) != 0);
            }
        }
    }
}

impl core::fmt::Debug for Sc8820Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc8820Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}


// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8850 을 GS 음원 자리([`GsSynth`])에 꽂는 껍데기: 32 kHz 로 도는 보드를 48 kHz 로 바꿔 주고(거르는 변환, [`crate::resample`]) 24비트 소리를 16비트로 줄인다.
//! 롬(CPU 64 KiB · 데이터 플래시 2 MiB · 웨이브 32 MiB)은 호출 쪽이 끝까지 들고 있다가 빌려 준다 (`'static`).
//! 프로그램 플래시 1 MiB 는 보드가 복사해 가진다 (펌웨어가 지우고 쓰는 곳).

use super::par::ParRun;
use super::board::{BoardRoms, CPU_ROM_SIZE, DATA_ROM_SIZE, PROGRAM_ROM_SIZE, SAMPLE_RATE, Sc8850, WAVE_SIZE};
use crate::gs::GsSynth;

/// 32 kHz → 48 kHz 한 표본이 32 kHz 표본을 얼마나 먹나 (16.16 고정소수점)
const STEP: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;
const GS_RESET: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7];

/// 이 판에 SC-8850 이 들어 있나 (빼는 판의 `synth_off.rs` 는 `false`)
pub const AVAILABLE: bool = true;

/// 롬으로 도는 SC-8850
pub struct Sc8850Synth {
    board: Sc8850,
    cpu: &'static [u8],
    data: &'static [u8],
    wave: &'static [u8],
    ready: bool,
    frac: u32,
    prev: [i32; 2],
    cur: [i32; 2],
    steps: u32,
    /// 48 kHz 변환기 (2026-12-12 선형 보간 → 거르는 변환, [`crate::resample`])
    rs: crate::resample::Resampler,
    /// 몰려 온 MIDI: 보드의 받는 자리가 빌 때마다 이어 넣는다 (자리가 없으면 보드가 말없이 버렸음)
    wire: crate::wire::WireQueue,
    par: Option<&'static (dyn ParRun + Sync)>,
    /// 앞 단추 판 (값 다이얼 비트 [`ENC_DEC`]·[`ENC_INC`] 가 새로 눌린 때만 한 칸 돌리려고)
    btn: u32,
}

/// 전면창 단추 판에서 값 다이얼을 한 칸 돌리는 비트 (누를 때마다 −1·+1). 0~20 은 [`super::board::Button`] 순서 (88emu `sc8850.h` 와 같음)
pub const ENC_DEC: u8 = 30;
/// 값 다이얼 +1 비트
pub const ENC_INC: u8 = 31;

impl Default for Sc8850Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc8850Synth {
    /// 꺼진 상태
    pub const fn new() -> Self {
        Self {
            board: Sc8850::new(),
            cpu: &[],
            data: &[],
            wave: &[],
            ready: false,
            frac: 0,
            prev: [0; 2],
            cur: [0; 2],
            steps: 0,
            rs: crate::resample::Resampler::new(),
            wire: crate::wire::WireQueue::new(),
            par: None,
            btn: 0,
        }
    }

    /// 두 XP 를 나란히 돌릴 길을 끼운다 (`None` 이면 혼자 차례로). 소리는 비트까지 같다. 껍데기가 일꾼 풀로 만든 [`ParRun`] 을 준다.
    pub fn set_par(&mut self, par: Option<&'static (dyn ParRun + Sync)>) {
        self.par = par;
    }

    /// 롬을 물리고 전원을 켠다. 크기가 틀리면 `false` (CPU 64 KiB · 프로그램 1 MiB · 데이터 2 MiB · 웨이브 32 MiB).
    pub fn start(
        &mut self,
        cpu: &'static [u8],
        program: &[u8],
        data: &'static [u8],
        wave: &'static [u8],
    ) -> bool {
        if cpu.len() != CPU_ROM_SIZE
            || program.len() != PROGRAM_ROM_SIZE
            || data.len() != DATA_ROM_SIZE
            || wave.len() != WAVE_SIZE
        {
            return false;
        }
        self.cpu = cpu;
        self.data = data;
        self.wave = wave;
        let roms = BoardRoms::new(cpu, data, wave);
        if !self.board.setup(&roms, program, false) {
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
        let roms = BoardRoms::new(self.cpu, self.data, self.wave);
        let (l, r) = match self.par {
            Some(p) => self.board.render_sample_par(&roms, p),
            None => self.board.render_sample(&roms),
        };
        self.steps = self.steps.wrapping_add(1);
        self.prev = self.cur;
        self.cur = [(l >> 8).clamp(-32767, 32767), (r >> 8).clamp(-32767, 32767)];
        self.rs.push(self.cur[0], self.cur[1]);
    }

    /// 앞면 LCD (160x64, 한 점 한 바이트 0/1). `out` 은 10240 바이트 이상이어야 한다.
    pub fn render_lcd(&self, out: &mut [u8]) {
        self.board.render_lcd(out);
    }
}

impl GsSynth for Sc8850Synth {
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
        "SC-8850"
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
        // 21 단추는 판 그대로 (0 번 EDIT 는 전원이 아님), 다이얼 비트는 새로 눌린 때 한 칸 (2026-12-12)
        if !self.ready {
            self.btn = mask;
            return;
        }
        let new = mask & !self.btn;
        self.btn = mask;
        self.board.set_buttons(mask & ((1 << super::board::BUTTON_COUNT) - 1));
        if new & (1 << ENC_DEC) != 0 {
            self.board.turn_encoder(-1);
        }
        if new & (1 << ENC_INC) != 0 {
            self.board.turn_encoder(1);
        }
    }

    fn lcd_bits(&self, out: &mut [u8; crate::gs::GFX_BYTES]) -> Option<(u8, u8)> {
        const W: usize = super::lcd::LCD_WIDTH;
        const H: usize = super::lcd::LCD_HEIGHT;
        let mut px = [0u8; W * H];
        self.board.render_lcd(&mut px);
        crate::gs::pack_bits(&px, W, H, out);
        Some((W as u8, H as u8))
    }
}

impl core::fmt::Debug for Sc8850Synth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc8850Synth").field("ready", &self.ready).finish_non_exhaustive()
    }
}


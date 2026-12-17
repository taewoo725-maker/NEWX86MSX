// made in Kim.T.W. 수정일 : 2026-12-16
//! 에뮬에 꽂는 LA 음원 한 벌: 실기 보드 + 아날로그 출력(48 kHz) + MIDI 를 울릴 시각 + 앞면 화면·단추.
//!
//! 약 2 MiB 라 `Box` 나 펌웨어 페이지에 놓는다. 켠 뒤에는 펌웨어가 부팅할 시간이 필요하므로 [`LaUnit::boot`] 를
//! 여러 번에 나눠 불러 미리 돌려 둔다 (MSX 가 멈추지 않게).

use super::analog::{Analog, Circuit};
use super::board::{LaBoard, Model, button};

/// PCM 롬의 가장 큰 크기
const PCM_MAX: usize = 0x10_0000;
const QUEUE: usize = 8192;
/// 부팅에 돌려 두는 32 kHz 표본 수 (2 초)
pub const BOOT_SAMPLES: u32 = 64_000;
/// 이만큼(32 kHz 표본) 조용하면 쉬는 것으로 본다 (1.5 초)
const QUIET_SAMPLES: u32 = 48_000;
/// 크기 맞춤(Q15): 같은 곡에서 예전 소리(Munt)와 같은 크기가 되게 — MIDI 기기 크기 표를 그대로 쓰려고
const LEVEL_Q15: i64 = 19_300;

/// 앞면 단추 번호(`mt32::panel::bit`)의 "내리기" 쪽
const DOWN: [(u32, u32); 4] = [(16, button::SOUND_GROUP), (17, button::VOLUME), (19, button::SOUND), (20, button::MASTER_VOLUME)];
/// "올리기·내리기" 한 번에 손잡이가 도는 양 (음색 묶음은 8 칸이라 128)
const fn knob_step(button: u32) -> i32 {
    match button {
        button::SOUND_GROUP => 128,
        button::SOUND => 16,
        _ => 51,
    }
}

/// LA 음원 한 벌
pub struct LaUnit {
    board: LaBoard,
    analog: Analog,
    pcm: [u8; PCM_MAX],
    pcm_len: usize,
    /// (울릴 32 kHz 시각, 바이트) 고리
    queue: [(u32, u8); QUEUE],
    head: usize,
    len: usize,
    now: u32,
    quiet: u32,
    booting: u32,
    panel_prev: u32,
    /// MIDI 흐름에서 지켜보는 것: (실행 상태, 첫 데이터)
    status: u8,
    data1: Option<u8>,
    /// 파트 1~8 · 리듬에 눌린 마지막 세기와 눌린 음 수 (앞면 막대)
    velocity: [u8; 9],
    held: [u8; 9],
}

impl Default for LaUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl LaUnit {
    /// 빈 것. 쓰기 전에 [`LaUnit::setup`]
    pub const fn new() -> Self {
        Self {
            board: LaBoard::new(),
            analog: Analog::new(Circuit::La),
            pcm: [0; PCM_MAX],
            pcm_len: 0,
            queue: [(0, 0); QUEUE],
            head: 0,
            len: 0,
            now: 0,
            quiet: 0,
            booting: 0,
            panel_prev: 0,
            status: 0,
            data1: None,
            velocity: [0; 9],
            held: [0; 9],
        }
    }

    /// 롬을 올린다. 크기가 맞지 않으면 `false`
    pub fn setup(&mut self, model: Model, control: &[u8], pcm: &[u8], reverb: &[u8]) -> bool {
        if pcm.len() != model.pcm_size() || !self.board.setup(model, control, reverb) {
            return false;
        }
        self.pcm[..pcm.len()].copy_from_slice(pcm);
        self.pcm_len = pcm.len();
        // 새 보드만 회로를 안다 (원본 Auto 와 같이)
        let circuit = match model {
            Model::Mt32New | Model::Cm32l => Circuit::La,
            Model::Mt32Old | Model::Cm32ln => Circuit::Flat,
        };
        self.analog.reset(circuit);
        self.head = 0;
        self.len = 0;
        self.now = 0;
        self.quiet = 0;
        self.booting = BOOT_SAMPLES;
        self.panel_prev = 0;
        self.status = 0;
        self.data1 = None;
        self.velocity = [0; 9];
        self.held = [0; 9];
        true
    }

    /// 부팅을 `samples` 표본만큼 미리 돌린다. 다 끝났으면 `true`
    pub fn boot(&mut self, samples: u32) -> bool {
        for _ in 0..samples.min(self.booting) {
            self.board.render_sample(&self.pcm[..self.pcm_len]);
        }
        self.booting = self.booting.saturating_sub(samples);
        self.booting == 0
    }

    /// MIDI 바이트를 지금부터 `ahead` 표본(32 kHz) 뒤에 보드의 MIDI IN 에 넣는다
    pub fn midi(&mut self, bytes: &[u8], ahead: u32) {
        let at = self.now.wrapping_add(ahead);
        for &b in bytes {
            self.watch(b);
            if self.len < QUEUE {
                self.queue[(self.head + self.len) % QUEUE] = (at, b);
                self.len += 1;
            }
        }
        if !bytes.is_empty() {
            self.quiet = 0;
        }
    }

    /// 앞면 막대용으로 음 누름·뗌만 본다 (채널 2~9 = 파트 1~8, 채널 10 = 리듬)
    fn watch(&mut self, b: u8) {
        if b >= 0xf8 {
            return;
        }
        if b & 0x80 != 0 {
            self.status = if b < 0xf0 { b } else { 0 };
            self.data1 = None;
            return;
        }
        let kind = self.status & 0xf0;
        if kind != 0x80 && kind != 0x90 && kind != 0xb0 {
            return;
        }
        let Some(first) = self.data1.take() else {
            self.data1 = Some(b);
            return;
        };
        let channel = self.status & 15;
        if !(1..=9).contains(&channel) {
            return;
        }
        let part = usize::from(channel - 1);
        if kind == 0x90 && b != 0 {
            self.velocity[part] = b;
            self.held[part] = self.held[part].saturating_add(1);
        } else if kind != 0xb0 {
            self.held[part] = self.held[part].saturating_sub(1);
        } else if first == 123 || first == 120 {
            self.held[part] = 0;
        }
    }

    fn sample(&mut self) -> (i32, i32) {
        while self.len > 0 {
            let (at, b) = self.queue[self.head];
            if (self.now.wrapping_sub(at) as i32) < 0 || !self.board.midi_in(b) {
                break;
            }
            self.head = (self.head + 1) % QUEUE;
            self.len -= 1;
        }
        self.now = self.now.wrapping_add(1);
        let (l, r) = self.board.render_sample(&self.pcm[..self.pcm_len]);
        if l.abs() < 8.0 && r.abs() < 8.0 {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        ((l * 256.0) as i32, (r * 256.0) as i32)
    }

    /// 48 kHz 스테레오 인터리브 `out.len() / 2` 표본
    pub fn render(&mut self, out: &mut [i16]) {
        // 회로를 잠깐 꺼내 두고 보드를 빌린다
        let mut analog = core::mem::replace(&mut self.analog, Analog::new(Circuit::Flat));
        for frame in out.as_chunks_mut::<2>().0 {
            let (l, r) = analog.render(|| self.sample());
            frame[0] = ((i64::from(l) * LEVEL_Q15) >> 15).clamp(-32768, 32767) as i16;
            frame[1] = ((i64::from(r) * LEVEL_Q15) >> 15).clamp(-32768, 32767) as i16;
        }
        self.analog = analog;
    }

    /// 넣을 MIDI 가 남았거나 소리가 나는 중인가
    pub fn is_active(&self) -> bool {
        self.len > 0 || self.quiet < QUIET_SAMPLES
    }

    /// 화면 20 글자와 MIDI 표시등. `active_mark` 는 울리는 파트 자리에 쓸 글자
    pub fn lcd(&self, active_mark: u8) -> ([u8; 20], bool) {
        let mut text = *self.board.lcd().text();
        for c in &mut text {
            if !(0x20..0x7f).contains(c) {
                *c = active_mark;
            }
        }
        (text, self.board.leds() & 1 != 0)
    }

    /// 파트 1~8 · 리듬의 막대 (눌린 음이 있으면 마지막 세기)
    pub fn levels(&self) -> [u8; 9] {
        core::array::from_fn(|i| if self.held[i] > 0 { self.velocity[i] } else { 0 })
    }

    /// 쓰고 있는 부분음 수
    pub fn voices(&self) -> u8 {
        if self.quiet >= QUIET_SAMPLES { 0 } else { self.board.active_partials() }
    }

    /// 앞면 단추 판 (`mt32::panel::bit` 번호). 올리기 쪽은 실기 단추를 누른 채 있고, 새로 눌릴 때 손잡이를 한 걸음 돌린다
    pub fn set_panel_buttons(&mut self, mask: u32) {
        let new = mask & !self.panel_prev;
        self.panel_prev = mask;
        let mut matrix = mask & 0x1fff;
        for (down, base) in DOWN {
            if mask & (1 << down) != 0 {
                matrix |= 1 << base;
            }
            if new & (1 << down) != 0 {
                self.turn(-knob_step(base));
            }
        }
        for base in [button::SOUND_GROUP, button::VOLUME, button::SOUND, button::MASTER_VOLUME] {
            if new & (1 << base) != 0 {
                self.turn(knob_step(base));
            }
        }
        self.board.set_buttons(matrix);
        self.quiet = 0;
    }

    fn turn(&mut self, steps: i32) {
        let k = (i32::from(self.board.knob()) + steps).clamp(0, i32::from(super::board::KNOB_MAX));
        self.board.set_knob(k as u16);
    }

    /// 리버브 크기 (1.0 = 실기 그대로)
    pub fn set_reverb_scale(&mut self, scale: f32) {
        self.board.set_reverb_scale(scale);
    }
}

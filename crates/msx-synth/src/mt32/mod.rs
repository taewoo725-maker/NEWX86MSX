// made in Kim.T.W. 수정일 : 2026-12-16
//! Roland MT-32 / CM-32L 음원 — Munt `mt32emu` 2.7.2(LGPL-2.1+, X86MSX 9.0.23 에 들어 있는 사본) 을 옮긴 것.
//!
//! X86MSX 의 `mt32w.cpp` 가 만드는 구성 그대로다: 정수 표본 렌더러(`RendererType_BIT16S`, 정수 LA32)·32 부분음·
//! 아날로그 출력 `AnalogOutputMode_ACCURATE`(48 kHz, 필터는 f32)·`DefaultMidiStreamParser` 로 MIDI 바이트를 받음·
//! DAC 입력 방식·리버브 이득을 바꿀 수 있음. ROM 이미지는 부르는 쪽이 슬라이스로 준다 (저작권 때문에 저장소에 없음).
//!
//! ```ignore
//! let mut synth = Box::new(Synth::new());          // 약 1.5 MiB — 스택에 두지 말 것
//! synth.open(&control_rom, &pcm_rom)?;             // 제어 ROM 64 KiB(MT-32 2.x 는 128 KiB), PCM ROM 512 KiB(MT-32) / 1 MiB(CM-32L)
//! synth.parse_stream(&[0x91, 0x3C, 0x64]);          // MIDI 바이트 (SysEx 포함, 조각나도 됨)
//! synth.render(&mut stereo_48khz);                  // 인터리브 L,R i16
//! ```
//!
//! 실기 보드 흉내([`crate::la::unit::LaUnit`])를 [`Synth::attach_board`] 로 꽂으면 MIDI·소리·화면·단추를 그 보드가 맡는다
//! (리버브 롬까지 있을 때. 없으면 아래의 Munt 방식 그대로).
//!
//! 옮기지 않은 것: 실수 표본 렌더러(`RendererType_FLOAT`: `LA32FloatWaveGenerator`·실수 리버브·실수 아날로그), 표본 속도
//! 변환기(`SampleRateConverter`), 반쪽 ROM 합치기(`ROMImage::makeROMImage(file1, file2)`), 보고 콜백(`ReportHandler`;
//! 디버그 출력·LCD 메시지 알림), 사건 큐의 동적 SysEx 저장소(고리 저장소로 대신), C 인터페이스, 테스트용 접근자.
//!
//! 실수 연산은 아날로그 단의 LPF(ACCURATE·OVERSAMPLED 방식)와 이득 계산뿐이며 f32 덧셈·곱셈만 쓴다(SSE, libm 없음).
//! C 와 같은 연산 순서를 지키고 곱셈-덧셈 융합을 쓰지 않아야 비트까지 같다 (Rust 는 융합하지 않는다).

#![allow(clippy::needless_range_loop, clippy::too_many_arguments, clippy::manual_range_contains, clippy::new_without_default, clippy::excessive_precision,
    clippy::needless_late_init, clippy::collapsible_if, clippy::collapsible_match, clippy::explicit_counter_loop, clippy::if_same_then_else,
    clippy::needless_return, clippy::while_let_loop, clippy::manual_clamp, clippy::manual_div_ceil, clippy::absurd_extreme_comparisons)]

pub mod analog;
pub mod core;
pub mod display;
pub mod la32;
pub mod midi;
pub mod panel;
pub mod part;
pub mod render;
pub mod reverb;
pub mod rom;
pub mod synth;
pub mod tables;
pub mod voice;

pub use analog::{ANALOG_ACCURATE, ANALOG_COARSE, ANALOG_DIGITAL_ONLY, ANALOG_OVERSAMPLED};
pub use render::{DAC_GENERATION1, DAC_GENERATION2, DAC_NICE, DAC_PURE};
pub use synth::OpenError;

use self::analog::Analog;
use self::core::{Core, PARTIAL_COUNT};
use self::midi::{short_message_length, MidiQueue, MidiSink, StreamParser};
use self::render::Streams;

/// `Synth::render` 한 번에 만드는 DAC 열의 최대 길이 (`MAX_SAMPLES_PER_RUN`)
pub const MAX_SAMPLES_PER_RUN: usize = 4096;
/// 32 kHz 가 MT-32 의 내부 표본 속도 (`SAMPLE_RATE`)
pub const SAMPLE_RATE: u32 = 32000;
/// 부분음 수 (`DEFAULT_MAX_PARTIALS`)
pub const MAX_PARTIALS: usize = PARTIAL_COUNT;

/// MIDI 지연 방식 (`MIDIDelayMode`)
pub const MIDI_DELAY_IMMEDIATE: u8 = 0;
pub const MIDI_DELAY_SHORT_MESSAGES_ONLY: u8 = 1;
pub const MIDI_DELAY_ALL: u8 = 2;

const MIDI_DATA_TRANSFER_RATE: f64 = (SAMPLE_RATE as f64) / 31250.0 * 8.0;

/// 부분음 상태 (`PartialState`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartialState {
    Inactive = 0,
    Attack = 1,
    Sustain = 2,
    Release = 3,
}

struct RenderTmp {
    non_reverb_left: [i16; MAX_SAMPLES_PER_RUN],
    non_reverb_right: [i16; MAX_SAMPLES_PER_RUN],
    reverb_dry_left: [i16; MAX_SAMPLES_PER_RUN],
    reverb_dry_right: [i16; MAX_SAMPLES_PER_RUN],
    reverb_wet_left: [i16; MAX_SAMPLES_PER_RUN],
    reverb_wet_right: [i16; MAX_SAMPLES_PER_RUN],
}

/// MT-32 / CM-32L 합성기 하나 (`Synth` + `DefaultMidiStreamParser`).
///
/// 크기는 1,508,720 바이트(약 1.44 MiB): PCM 해독표 1 MiB(`[i16; 524288]`), RAM 그림 둘(각 69035 B), 제어 ROM 64 KiB,
/// MIDI 큐 80 KiB(SysEx 저장소 64 KiB), 해석기 버퍼 32 KiB, 렌더 임시 48 KiB, 리버브 지연선 32 KiB, 부분음 32×480 B·폴리·캐시 36 KiB.
/// 한 덩어리로 놓는다 (`Box::leak(Box::new(Synth::new()))` — 만드는 동안 스택이 넉넉한 스레드에서; `new` 는 `const fn`).
pub struct Synth {
    core: Core,
    queue: MidiQueue,
    parser: StreamParser,
    analog: Analog,
    tmp: RenderTmp,
    output_gain: f32,
    reverb_output_gain: f32,
    /// 실기 보드 (있으면 소리를 이쪽이 냄)
    board: Option<&'static mut crate::la::unit::LaUnit>,
}

struct SynthSink<'a> {
    core: &'a mut Core,
    queue: &'a mut MidiQueue,
    /// 사건 시각 (MT-32 표본 번호). `parse_stream` 은 지금 렌더한 자리, `parse_stream_at` 은 그 뒤 얼마
    at: u32,
}

impl SynthSink<'_> {
    fn add_midi_interface_delay(&mut self, len: u32, timestamp: u32) -> u32 {
        let mut timestamp = timestamp;
        let transfer_time = (len as f64 * MIDI_DATA_TRANSFER_RATE) as u32;
        if (timestamp.wrapping_sub(self.core.last_received_midi_event_timestamp) as i32) < 0 {
            timestamp = self.core.last_received_midi_event_timestamp;
        }
        timestamp = timestamp.wrapping_add(transfer_time);
        self.core.last_received_midi_event_timestamp = timestamp;
        timestamp
    }
}

impl MidiSink for SynthSink<'_> {
    fn handle_short_message(&mut self, msg: u32) {
        // Synth::playMsg(msg, timestamp) — 시각은 부른 쪽이 정함 (`parse_stream` 이면 renderedSampleCount)
        let mut timestamp = self.at;
        if self.core.midi_delay_mode != MIDI_DELAY_IMMEDIATE {
            timestamp = self.add_midi_interface_delay(short_message_length(msg), timestamp);
        }
        if !self.core.activated {
            self.core.activated = true;
        }
        self.queue.push_short_message(msg, timestamp);
    }

    fn handle_sysex(&mut self, data: &[u8]) {
        let mut timestamp = self.at;
        if self.core.midi_delay_mode == MIDI_DELAY_ALL {
            timestamp = self.add_midi_interface_delay(data.len() as u32, timestamp);
        }
        if !self.core.activated {
            self.core.activated = true;
        }
        self.queue.push_sysex(data, timestamp);
    }

    fn handle_system_realtime(&mut self, _realtime: u8) {}
}

impl Synth {
    /// 닫힌 합성기. 크기가 커서 `Box` 에 넣을 때도 스레드 스택이 넉넉해야 한다 (테스트는 큰 스택 스레드).
    pub const fn new() -> Self {
        Synth {
            core: Core::new(),
            queue: MidiQueue::new(),
            parser: StreamParser::new(),
            analog: Analog::new(),
            tmp: RenderTmp {
                non_reverb_left: [0; MAX_SAMPLES_PER_RUN],
                non_reverb_right: [0; MAX_SAMPLES_PER_RUN],
                reverb_dry_left: [0; MAX_SAMPLES_PER_RUN],
                reverb_dry_right: [0; MAX_SAMPLES_PER_RUN],
                reverb_wet_left: [0; MAX_SAMPLES_PER_RUN],
                reverb_wet_right: [0; MAX_SAMPLES_PER_RUN],
            },
            output_gain: 1.0,
            reverb_output_gain: 1.0,
            board: None,
        }
    }

    /// 실기 보드를 꽂는다 (롬을 올리고 부팅까지 끝낸 것). 다시 [`Synth::open`] 하면 빠진다
    pub fn attach_board(&mut self, unit: &'static mut crate::la::unit::LaUnit) {
        unit.set_reverb_scale(self.reverb_output_gain);
        self.board = Some(unit);
    }

    /// 실기 보드로 소리를 내는 중인가
    pub fn has_board(&self) -> bool {
        self.board.is_some()
    }

    /// `Synth::open(control, pcm, DEFAULT_MAX_PARTIALS, AnalogOutputMode_ACCURATE)` — X86MSX 의 구성
    pub fn open(&mut self, control_rom: &[u8], pcm_rom: &[u8]) -> Result<(), OpenError> {
        self.open_with(control_rom, pcm_rom, ANALOG_ACCURATE)
    }

    /// 아날로그 출력 방식을 고르는 열기 (`ANALOG_*`)
    pub fn open_with(&mut self, control_rom: &[u8], pcm_rom: &[u8], analog_mode: u8) -> Result<(), OpenError> {
        self.board = None;
        self.queue.reset();
        self.core.open_roms(control_rom, pcm_rom, &mut self.analog, analog_mode, self.output_gain, self.reverb_output_gain)
    }

    pub fn close(&mut self) {
        self.board = None;
        self.core.close();
    }

    /// 앞면 단추 판 ([`panel::bit`] 번호, 0 = 모두 뗌) — 실물 단추가 하는 일을 흉내 낸다 (2026-12-12)
    pub fn set_panel_buttons(&mut self, mask: u32) {
        if let Some(b) = self.board.as_deref_mut() {
            b.set_panel_buttons(mask);
            return;
        }
        self.core.panel_buttons(mask);
    }

    /// 전면창용 LCD 20 글자: 바뀐 것을 반영해(`checkDisplayStateUpdated`) 지금 글을 돌려준다. 소리에는 영향 없음. 열리지 않았으면 `None`
    pub fn panel_lcd(&mut self) -> Option<[u8; 20]> {
        self.panel_lcd_led().map(|(t, _)| t)
    }

    /// [`Synth::panel_lcd`] + MIDI 표시등 (MIDI 를 받으면 잠깐 켜짐, 실물 LED 와 같은 값)
    pub fn panel_lcd_led(&mut self) -> Option<([u8; 20], bool)> {
        if !self.core.opened {
            return None;
        }
        if let Some(b) = self.board.as_deref() {
            return Some(b.lcd(display::ACTIVE_PART_INDICATOR));
        }
        self.core.display_check_updated();
        let mut t = [0u8; 21];
        let led = self.core.display_get_state(&mut t, false);
        let mut o = [0u8; 20];
        o.copy_from_slice(&t[..20]);
        Some((o, led))
    }

    /// 전면창 파트 막대: 파트 1~8·리듬마다 지금 울리는 음의 가장 큰 세기 (0~127, 소리 없으면 0)
    pub fn panel_levels(&self) -> [u8; 9] {
        if let Some(b) = self.board.as_deref() {
            return b.levels();
        }
        let mut o = [0u8; 9];
        let (mut k, mut v) = ([0u8; 32], [0u8; 32]);
        for (p, x) in o.iter_mut().enumerate() {
            let n = self.playing_notes(p, &mut k, &mut v).min(32);
            *x = v[..n].iter().copied().max().unwrap_or(0).min(127);
        }
        o
    }

    /// 전면창 VOICES: 지금 쓰고 있는 부분음 수 (0~32). 열리지 않았으면 `None`
    pub fn panel_voices(&self) -> Option<u8> {
        if let Some(b) = self.board.as_deref() {
            return Some(b.voices());
        }
        self.core.opened.then(|| MAX_PARTIALS.saturating_sub(self.core.free_partial_count() as usize) as u8)
    }

    /// 고른 파트 (0~4, 리듬 = 8) — 전면창 표시용
    pub fn panel_part(&self) -> u8 {
        self.core.panel.part
    }

    pub fn is_open(&self) -> bool {
        self.core.opened
    }

    /// 제어 ROM 짧은 이름 (`ctrl_mt32_1_07` 따위; 열린 뒤에만 뜻이 있음)
    pub fn control_rom_name(&self) -> &'static str {
        self.core.control_rom_short_name()
    }

    // ---------- 설정 ----------
    pub fn set_dac_input_mode(&mut self, mode: u8) {
        self.core.dac_input_mode = mode;
    }

    pub fn set_midi_delay_mode(&mut self, mode: u8) {
        self.core.midi_delay_mode = mode;
    }

    pub fn set_output_gain(&mut self, gain: f32) {
        let g = if gain < 0.0 { -gain } else { gain };
        self.output_gain = g;
        if self.core.opened {
            self.analog.set_synth_output_gain(g);
        }
    }

    /// 리버브 출력 이득 (X86MSX: `mt32w_fx(pct)` = `pct / 100.0f`)
    pub fn set_reverb_output_gain(&mut self, gain: f32) {
        let g = if gain < 0.0 { -gain } else { gain };
        self.reverb_output_gain = g;
        if let Some(b) = self.board.as_deref_mut() {
            b.set_reverb_scale(g);
        }
        if self.core.opened {
            self.analog.set_reverb_output_gain(g, self.core.reverb_mt32_compatible);
        }
    }

    pub fn set_reversed_stereo_enabled(&mut self, enabled: bool) {
        self.core.reversed_stereo_enabled = enabled;
    }

    pub fn set_nice_amp_ramp_enabled(&mut self, enabled: bool) {
        self.core.nice_amp_ramp = enabled;
    }

    pub fn set_nice_panning_enabled(&mut self, enabled: bool) {
        self.core.nice_panning = enabled;
    }

    pub fn set_nice_partial_mixing_enabled(&mut self, enabled: bool) {
        self.core.nice_partial_mixing = enabled;
    }

    /// 마스터 음량 덮어쓰기 (255 = 쓰지 않음)
    pub fn set_master_volume_override(&mut self, volume_override: u8) {
        self.core.master_volume_override = volume_override;
        if self.core.opened && volume_override <= synth::DEFAULT_MASTER_VOLUME {
            self.core.ram[core::SYSTEM_OFF + 22] = volume_override;
            self.core.refresh_system_master_vol();
        }
    }

    pub fn set_part_volume_override(&mut self, part: u8, volume_override: u8) {
        if self.core.opened && part < 9 {
            self.core.part_set_volume_override(usize::from(part), volume_override);
        }
    }

    // ---------- MIDI 입력 ----------
    /// MIDI 바이트 흐름을 넣는다 (`DefaultMidiStreamParser::parseStream`). 짧은 메시지·SysEx·실행 상태·조각난 SysEx 를 해석해 큐에 쌓는다.
    pub fn parse_stream(&mut self, stream: &[u8]) {
        if let Some(b) = self.board.as_deref_mut() {
            b.midi(stream, 0);
            return;
        }
        let at = self.core.rendered_sample_count;
        let mut sink = SynthSink { core: &mut self.core, queue: &mut self.queue, at };
        self.parser.parse_stream(&mut sink, stream);
    }

    /// [`Self::parse_stream`] 과 같되, 사건을 지금 렌더한 자리에서 `ahead` 표본(32 kHz) 뒤에 울린다 (`parseStream_At`).
    /// 한 프레임 안에서 MSX 가 보낸 시각을 살려 넘기면 음이 프레임 경계에 몰리지 않는다 (리듬이 고름, 늘 한 프레임 늦음).
    pub fn parse_stream_at(&mut self, stream: &[u8], ahead: u32) {
        if let Some(b) = self.board.as_deref_mut() {
            b.midi(stream, ahead);
            return;
        }
        let at = self.core.rendered_sample_count.wrapping_add(ahead);
        let mut sink = SynthSink { core: &mut self.core, queue: &mut self.queue, at };
        self.parser.parse_stream(&mut sink, stream);
    }

    /// 큐에 쌓인 사건을 시각과 상관없이 모두 연주 (`flushMIDIQueue`)
    pub fn flush_midi_queue(&mut self) {
        loop {
            let ev = match self.queue.peek() {
                Some(e) => e,
                None => break,
            };
            self.core.queue_nonempty = true;
            match ev.sysex_off {
                None => self.core.play_msg_now(ev.len_or_msg),
                Some(off) => {
                    let data = self.queue.sysex_data(off, ev.len_or_msg);
                    self.core.play_sysex_now(data);
                }
            }
            self.queue.drop_event();
        }
        self.core.queue_nonempty = false;
        self.core.last_received_midi_event_timestamp = self.core.rendered_sample_count;
    }

    // ---------- 렌더 ----------
    /// 스테레오 인터리브(L,R) `i16` 로 `out.len() / 2` 표본을 만든다 (`Synth::render(Bit16s *, len)`).
    pub fn render(&mut self, out: &mut [i16]) {
        let len = out.len() / 2;
        if let Some(b) = self.board.as_deref_mut() {
            b.render(out);
            return;
        }
        if !self.core.opened {
            for v in out.iter_mut() {
                *v = 0;
            }
            return;
        }
        if !self.core.activated {
            let n = self.analog.dac_streams_length(len as u32);
            self.core.rendered_sample_count = self.core.rendered_sample_count.wrapping_add(n);
            self.analog.skip(len as u32);
            for v in out[..len * 2].iter_mut() {
                *v = 0;
            }
            self.core.display_check_updated();
            return;
        }
        let mut done = 0usize;
        while done < len {
            let this_pass = (len - done).min(MAX_SAMPLES_PER_RUN);
            let dac_len = self.analog.dac_streams_length(this_pass as u32) as usize;
            {
                let t = &mut self.tmp;
                let mut st = Streams {
                    non_reverb_left: &mut t.non_reverb_left,
                    non_reverb_right: &mut t.non_reverb_right,
                    reverb_dry_left: &mut t.reverb_dry_left,
                    reverb_dry_right: &mut t.reverb_dry_right,
                    reverb_wet_left: &mut t.reverb_wet_left,
                    reverb_wet_right: &mut t.reverb_wet_right,
                };
                self.core.do_render_streams(&mut self.queue, &mut st, dac_len);
            }
            let t = &self.tmp;
            self.analog.process(
                &mut out[done * 2..(done + this_pass) * 2],
                &t.non_reverb_left,
                &t.non_reverb_right,
                &t.reverb_dry_left,
                &t.reverb_dry_right,
                &t.reverb_wet_left,
                &t.reverb_wet_right,
                this_pass,
            );
            done += this_pass;
        }
    }

    /// DAC 열 여섯 개(32 kHz, 아날로그 단 이전)를 만든다 (`renderStreams`). 버퍼는 모두 `len` 이상이어야 한다.
    pub fn render_streams(
        &mut self,
        non_reverb_left: &mut [i16],
        non_reverb_right: &mut [i16],
        reverb_dry_left: &mut [i16],
        reverb_dry_right: &mut [i16],
        reverb_wet_left: &mut [i16],
        reverb_wet_right: &mut [i16],
        len: usize,
    ) {
        if !self.core.opened {
            for b in [non_reverb_left, non_reverb_right, reverb_dry_left, reverb_dry_right, reverb_wet_left, reverb_wet_right] {
                for v in b[..len].iter_mut() {
                    *v = 0;
                }
            }
            return;
        }
        let mut st = Streams { non_reverb_left, non_reverb_right, reverb_dry_left, reverb_dry_right, reverb_wet_left, reverb_wet_right };
        self.core.do_render_streams(&mut self.queue, &mut st, len);
    }

    // ---------- 상태 ----------
    /// 지금까지 만든 DAC 표본 수 (`getInternalRenderedSampleCount`)
    pub fn rendered_sample_count(&self) -> u32 {
        self.core.rendered_sample_count
    }

    /// 연주 중(활성)인가: 큐에 사건이 있거나 부분음·리버브 꼬리가 남아 있음 (`isActive`; 한가하면 `activated` 를 내린다)
    pub fn is_active(&mut self) -> bool {
        if let Some(b) = self.board.as_deref() {
            return b.is_active();
        }
        self.core.queue_nonempty = !self.queue.is_empty();
        self.core.is_active_now()
    }

    pub fn is_activated(&self) -> bool {
        self.core.activated
    }

    pub fn has_active_partials(&self) -> bool {
        self.core.has_active_partials()
    }

    pub fn free_partial_count(&self) -> u32 {
        self.core.free_partial_count()
    }

    /// 부분음 `i` 의 상태 (`getPartialStates`)
    pub fn partial_state(&self, i: usize) -> PartialState {
        if !self.core.opened || i >= PARTIAL_COUNT || !self.core.p_is_active(i) {
            return PartialState::Inactive;
        }
        // PARTIAL_PHASE_TO_STATE: 0..3 어택, 4·5 서스테인, 6 릴리스, 7 꺼짐
        match self.core.partials[i].tva.phase {
            0..=3 => PartialState::Attack,
            4..=5 => PartialState::Sustain,
            6 => PartialState::Release,
            _ => PartialState::Inactive,
        }
    }

    /// 부분음 상태를 2비트씩 담은 바이트 (`getPartialStates(Bit8u *)`)
    pub fn packed_partial_states(&self, out: &mut [u8; (PARTIAL_COUNT + 3) / 4]) {
        for quart in 0..out.len() {
            let mut packed = 0u8;
            for i in 0..4 {
                let n = 4 * quart + i;
                if n >= PARTIAL_COUNT {
                    break;
                }
                packed |= ((self.partial_state(n) as u8) & 3) << (2 * i);
            }
            out[quart] = packed;
        }
    }

    /// 파트별 소리 나는 중(해제 중이 아닌 부분음이 있음) 비트 집합 (`getPartStates()`)
    pub fn part_states(&self) -> u32 {
        if !self.core.opened {
            return 0;
        }
        let mut bits = 0u32;
        for p in (0..9).rev() {
            bits = (bits << 1) | u32::from(self.core.part_active_non_releasing_partial_count(p) > 0);
        }
        bits
    }

    /// 파트 `part` 의 지금 눌린 음 (`getPlayingNotes`): (건반, 세기) 를 `keys`·`velocities` 에 쓰고 개수를 돌려준다
    pub fn playing_notes(&self, part: usize, keys: &mut [u8], velocities: &mut [u8]) -> usize {
        let mut n = 0usize;
        if self.core.opened && part < 9 {
            let mut cur = self.core.parts[part].first_poly;
            while let Some(p) = cur {
                let poly = &self.core.polys[usize::from(p)];
                if n < keys.len() && n < velocities.len() {
                    keys[n] = poly.key as u8;
                    velocities[n] = poly.velocity as u8;
                }
                n += 1;
                cur = poly.next;
            }
        }
        n
    }

    /// 파트의 현재 악기 이름 (10 글자 + 0)
    pub fn patch_name(&self, part: usize) -> Option<&[u8; 11]> {
        if !self.core.opened || part > 8 {
            None
        } else {
            Some(self.core.patch_name(part))
        }
    }

    /// LCD 20 글자(+0)를 `target` 에 쓰고 MIDI 표시등 상태를 돌려준다 (`getDisplayState`)
    pub fn display_state(&mut self, target: &mut [u8; 21], narrow_lcd: bool) -> bool {
        if !self.core.opened {
            for v in target[..20].iter_mut() {
                *v = b' ';
            }
            target[20] = 0;
            return false;
        }
        self.core.display_get_state(target, narrow_lcd)
    }

    /// `mt32ram` 그림(`MemParams` 포장 구조체 그대로의 69035 바이트) — 검사용
    pub fn ram_image(&self) -> &[u8] {
        &self.core.ram
    }

    /// 제어 ROM 바이트 (해독 표시 검사용)
    pub fn control_rom_image(&self) -> &[u8] {
        &self.core.ctrl
    }

    /// PCM ROM 해독표 (`pcmROMData`) — 검사용
    pub fn pcm_rom_decoded(&self) -> &[i16] {
        &self.core.pcm[..self.core.pcm_size]
    }

    /// PCM 파형 항목 (addr, len, loop, 제어 ROM 안 오프셋) — 검사용
    pub fn pcm_wave_entry(&self, i: usize) -> (u32, u32, bool, usize) {
        let w = &self.core.pcm_waves[i];
        (w.addr, w.len, w.looped, w.ctrl_off)
    }

    pub fn pcm_wave_count(&self) -> usize {
        usize::from(self.core.rom_map().pcm_count)
    }

    /// 지금 쓰는 리버브 방식 0..3, 꺼짐 = None
    pub fn reverb_mode(&self) -> Option<u8> {
        self.core.reverb_mode
    }

    /// 부분음 `i` 의 TVA 단계 (활성이 아니면 None) — 검사용
    pub fn partial_tva_phase(&self, i: usize) -> Option<i32> {
        if self.core.p_is_active(i) {
            Some(self.core.partials[i].tva.phase)
        } else {
            None
        }
    }

    pub fn partial_owner_part(&self, i: usize) -> i32 {
        self.core.partials[i].owner_part
    }

    /// 기능표 비트 (검사용): 제어 ROM 기능표의 13개 표지를 0..12 비트에 담는다
    pub fn feature_bits(&self) -> u32 {
        let f = self.core.features();
        u32::from(f.quirk_base_pitch_overflow)
            | u32::from(f.quirk_pitch_envelope_overflow) << 1
            | u32::from(f.quirk_ring_modulation_no_mix) << 2
            | u32::from(f.quirk_tva_zero_env_levels) << 3
            | u32::from(f.quirk_pan_mult) << 4
            | u32::from(f.quirk_key_shift) << 5
            | u32::from(f.quirk_tvf_base_cutoff_limit) << 6
            | u32::from(f.quirk_fast_pitch_changes) << 7
            | u32::from(f.quirk_display_custom_message_priority) << 8
            | u32::from(f.old_mt32_display_features) << 9
            | u32::from(f.new_gen_note_cancellation) << 10
            | u32::from(f.default_reverb_mt32_compatible) << 11
            | u32::from(f.old_mt32_analog_lpf) << 12
    }

    /// X86MSX 의 `gm_mt32_real(1)`: 롬 이름으로 DAC 세대를 고른다 (구형 MT-32 1.xx·BlueRidge = 1세대, 그 밖 = 2세대)
    pub fn set_dac_real_for_loaded_rom(&mut self) {
        let n = self.control_rom_name();
        let gen1 = n.starts_with("ctrl_mt32_1_") || n.starts_with("ctrl_mt32_bl");
        self.set_dac_input_mode(if gen1 { DAC_GENERATION1 } else { DAC_GENERATION2 });
    }
}

// 상태가 수 MiB 라 `{:?}` 로 찍지 않는다 (`Msx` 의 Debug 가 이 칸을 지나가게만)
impl ::core::fmt::Debug for Synth {
    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
        f.write_str("Synth")
    }
}

impl Default for Synth {
    fn default() -> Self {
        Self::new()
    }
}

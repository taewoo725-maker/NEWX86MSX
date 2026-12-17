// made in Kim.T.W. 수정일 : 2026-12-16
//! 본체 표시창(LCD 20자)과 MIDI 표시등 상태 — `Display.cpp`.
//!
//! 소리에는 영향이 없다. 상태는 연주한 표본 수(`renderedSampleCount`)를 시계로 쓴다.

use super::core::Core;

pub const LCD_TEXT_SIZE: usize = 20;
const TIMBRE_NAME_SIZE: usize = 10;

const MASTER_VOLUME_WITH_DELIMITER: &[u8] = b"|  0";
const MASTER_VOLUME_WITH_DELIMITER_AND_PREFIX: &[u8] = b"|vol:  0";
const RHYTHM_PART_CODE: u8 = b'R';
const FIELD_DELIMITER: u8 = b'|';
pub(super) const ACTIVE_PART_INDICATOR: u8 = 1;
const DISPLAYED_VOICE_PARTS_COUNT: usize = 5;
const SOUND_GROUP_NAME_WITH_DELIMITER_SIZE: usize = 8;
const BLINK_TIME_MILLIS: u32 = 80;
const SAMPLE_RATE: u32 = 32000;
const BLINK_TIME_FRAMES: u32 = BLINK_TIME_MILLIS * SAMPLE_RATE / 1000;
const SCHEDULED_DISPLAY_MODE_RESET_FRAMES: u32 = 41943;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Main,
    StartupMessage,
    ProgramChange,
    CustomMessage,
    ErrorMessage,
}

pub struct Display {
    last_led_state: bool,
    lcd_dirty: bool,
    lcd_update_signalled: bool,
    last_rhythm_part_state: bool,
    voice_part_states: [bool; 8],
    last_program_change_part_index: u8,
    last_program_change_sound_group_name: [u8; SOUND_GROUP_NAME_WITH_DELIMITER_SIZE],
    last_program_change_timbre_name: [u8; TIMBRE_NAME_SIZE],
    mode: Mode,
    display_reset_timestamp: u32,
    display_reset_scheduled: bool,
    midi_message_led_reset_timestamp: u32,
    midi_message_played_since_last_reset: bool,
    rhythm_state_reset_timestamp: u32,
    rhythm_note_played_since_last_reset: bool,
    display_buffer: [u8; LCD_TEXT_SIZE],
    custom_message_buffer: [u8; LCD_TEXT_SIZE],
}

fn copy_null_terminated_string(dst: &mut [u8], src: &[u8], limit: usize) {
    for i in 0..limit {
        let c = src[i];
        if c == 0 {
            break;
        }
        dst[i] = c;
    }
}

impl Display {
    pub const fn new() -> Self {
        Display {
            last_led_state: false,
            lcd_dirty: false,
            lcd_update_signalled: false,
            last_rhythm_part_state: false,
            voice_part_states: [false; 8],
            last_program_change_part_index: 0,
            last_program_change_sound_group_name: [0; SOUND_GROUP_NAME_WITH_DELIMITER_SIZE],
            last_program_change_timbre_name: [0; TIMBRE_NAME_SIZE],
            mode: Mode::StartupMessage,
            display_reset_timestamp: 0,
            display_reset_scheduled: false,
            midi_message_led_reset_timestamp: 0,
            midi_message_played_since_last_reset: false,
            rhythm_state_reset_timestamp: 0,
            rhythm_note_played_since_last_reset: false,
            display_buffer: [0; LCD_TEXT_SIZE],
            custom_message_buffer: [b' '; LCD_TEXT_SIZE],
        }
    }
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

fn should_reset_timer(scheduled: u32, now: u32) -> bool {
    (scheduled.wrapping_sub(now) as i32) < 0
}

fn maybe_reset_timer(timer_state: &mut bool, scheduled: u32, now: u32) {
    if *timer_state && should_reset_timer(scheduled, now) {
        *timer_state = false;
    }
}

impl Core {
    /// `new Display(synth)` — 시작 메시지로 채우고 되돌리기 예약
    pub fn display_init(&mut self) {
        let mut d = Display::new();
        self.display_schedule_reset_on(&mut d);
        let off = usize::from(self.rom_map().startup_message);
        d.display_buffer.copy_from_slice(&self.ctrl[off..off + LCD_TEXT_SIZE]);
        d.custom_message_buffer = [b' '; LCD_TEXT_SIZE];
        d.voice_part_states = [false; 8];
        self.display = d;
    }

    fn display_schedule_reset_on(&self, d: &mut Display) {
        d.display_reset_timestamp = self.rendered_sample_count.wrapping_add(SCHEDULED_DISPLAY_MODE_RESET_FRAMES);
        d.display_reset_scheduled = true;
    }

    pub(super) fn display_schedule_reset(&mut self) {
        self.display.display_reset_timestamp = self.rendered_sample_count.wrapping_add(SCHEDULED_DISPLAY_MODE_RESET_FRAMES);
        self.display.display_reset_scheduled = true;
    }

    /// `Display::checkDisplayStateUpdated` (렌더러가 한 판마다 부름). 알림 콜백은 없으므로 결과는 버린다.
    pub fn display_check_updated(&mut self) {
        let now = self.rendered_sample_count;
        let d = &mut self.display;
        let mut led = d.midi_message_played_since_last_reset;
        maybe_reset_timer(&mut d.midi_message_played_since_last_reset, d.midi_message_led_reset_timestamp, now);
        let mut part_index = 0;
        while !led && part_index < 8 {
            led = d.voice_part_states[part_index];
            part_index += 1;
        }
        d.last_led_state = led;
        if d.display_reset_scheduled && should_reset_timer(d.display_reset_timestamp, now) {
            self.display_set_main_display_mode();
        }
        let d = &mut self.display;
        if d.last_rhythm_part_state != d.rhythm_note_played_since_last_reset && d.mode == Mode::Main {
            d.lcd_dirty = true;
        }
        d.last_rhythm_part_state = d.rhythm_note_played_since_last_reset;
        maybe_reset_timer(&mut d.rhythm_note_played_since_last_reset, d.rhythm_state_reset_timestamp, now);
        let lcd_updated = d.lcd_dirty && !d.lcd_update_signalled;
        if lcd_updated {
            d.lcd_update_signalled = true;
        }
    }

    /// `Display::getDisplayState`: 20자를 `target[..20]` 에 쓰고 [target[20] = 0], MIDI 표시등 상태를 돌려준다
    pub fn display_get_state(&mut self, target: &mut [u8; LCD_TEXT_SIZE + 1], narrow_lcd: bool) -> bool {
        if self.display.lcd_update_signalled {
            self.display.lcd_dirty = false;
            self.display.lcd_update_signalled = false;
            let old = self.old_mt32_display_features;
            let master_vol = u32::from(self.system_master_vol());
            let sysex_error_off = usize::from(self.rom_map().sysex_error_message);
            let d = &mut self.display;
            match d.mode {
                Mode::CustomMessage => {
                    if old {
                        d.display_buffer = d.custom_message_buffer;
                    } else {
                        let src = d.custom_message_buffer;
                        copy_null_terminated_string(&mut d.display_buffer, &src, LCD_TEXT_SIZE);
                    }
                }
                Mode::ErrorMessage => {
                    d.display_buffer.copy_from_slice(&self.ctrl[sysex_error_off..sysex_error_off + LCD_TEXT_SIZE]);
                }
                Mode::ProgramChange => {
                    let mut w = 0usize;
                    d.display_buffer[w] = b'1' + d.last_program_change_part_index;
                    w += 1;
                    d.display_buffer[w] = FIELD_DELIMITER;
                    w += 1;
                    if narrow_lcd {
                        // writePosition[TIMBRE_NAME_SIZE] = 0
                        d.display_buffer[w + TIMBRE_NAME_SIZE] = 0;
                    } else {
                        let name = d.last_program_change_sound_group_name;
                        d.display_buffer[w..w + SOUND_GROUP_NAME_WITH_DELIMITER_SIZE].copy_from_slice(&name);
                        w += SOUND_GROUP_NAME_WITH_DELIMITER_SIZE;
                    }
                    let tn = d.last_program_change_timbre_name;
                    copy_null_terminated_string(&mut d.display_buffer[w..], &tn, TIMBRE_NAME_SIZE);
                }
                Mode::Main => {
                    let mut w = 0usize;
                    for part_index in 0..DISPLAYED_VOICE_PARTS_COUNT {
                        d.display_buffer[w] = if d.voice_part_states[part_index] { ACTIVE_PART_INDICATOR } else { b'1' + part_index as u8 };
                        w += 1;
                        d.display_buffer[w] = b' ';
                        w += 1;
                    }
                    d.display_buffer[w] = if d.last_rhythm_part_state { ACTIVE_PART_INDICATOR } else { RHYTHM_PART_CODE };
                    w += 1;
                    d.display_buffer[w] = b' ';
                    w += 1;
                    if narrow_lcd {
                        d.display_buffer[w..w + MASTER_VOLUME_WITH_DELIMITER.len()].copy_from_slice(MASTER_VOLUME_WITH_DELIMITER);
                        w += MASTER_VOLUME_WITH_DELIMITER.len();
                        d.display_buffer[w] = 0;
                    } else {
                        d.display_buffer[w..w + MASTER_VOLUME_WITH_DELIMITER_AND_PREFIX.len()].copy_from_slice(MASTER_VOLUME_WITH_DELIMITER_AND_PREFIX);
                        w += MASTER_VOLUME_WITH_DELIMITER_AND_PREFIX.len();
                    }
                    let mut mv = master_vol;
                    while mv > 0 {
                        w -= 1;
                        d.display_buffer[w] = b'0' + (mv % 10) as u8;
                        mv /= 10;
                    }
                }
                Mode::StartupMessage => {}
            }
        }
        target[..LCD_TEXT_SIZE].copy_from_slice(&self.display.display_buffer);
        target[LCD_TEXT_SIZE] = 0;
        self.display.last_led_state
    }

    pub fn display_set_main_display_mode(&mut self) {
        self.display.display_reset_scheduled = false;
        self.display.mode = Mode::Main;
        self.display.lcd_dirty = true;
    }

    pub fn display_midi_message_played(&mut self) {
        self.display.midi_message_played_since_last_reset = true;
        self.display.midi_message_led_reset_timestamp = self.rendered_sample_count.wrapping_add(BLINK_TIME_FRAMES);
    }

    pub fn display_rhythm_note_played(&mut self) {
        self.display.rhythm_note_played_since_last_reset = true;
        self.display.rhythm_state_reset_timestamp = self.rendered_sample_count.wrapping_add(BLINK_TIME_FRAMES);
        self.display_midi_message_played();
        if self.old_mt32_display_features && self.display.mode == Mode::CustomMessage {
            self.display_set_main_display_mode();
        }
    }

    pub fn display_voice_part_state_changed(&mut self, part_index: usize, activated: bool) {
        if self.display.mode == Mode::Main {
            self.display.lcd_dirty = true;
        }
        self.display.voice_part_states[part_index] = activated;
        if self.old_mt32_display_features && self.display.mode == Mode::CustomMessage {
            self.display_set_main_display_mode();
        }
    }

    pub fn display_master_volume_changed(&mut self) {
        if self.display.mode == Mode::Main {
            self.display.lcd_dirty = true;
        }
    }

    pub fn display_program_changed(&mut self, part_index: usize) {
        if !self.old_mt32_display_features && (self.display.mode == Mode::CustomMessage || self.display.mode == Mode::ErrorMessage) {
            return;
        }
        self.display.mode = Mode::ProgramChange;
        self.display.lcd_dirty = true;
        self.display_schedule_reset();
        self.display.last_program_change_part_index = part_index as u8;
        let group = self.patch_timbre_group(part_index);
        let num = self.patch_timbre_num(part_index);
        let name = self.sound_group_name(group, num);
        self.display.last_program_change_sound_group_name = name.unwrap_or([0; SOUND_GROUP_NAME_WITH_DELIMITER_SIZE]);
        let instr = self.parts[part_index].current_instr;
        self.display.last_program_change_timbre_name.copy_from_slice(&instr[..TIMBRE_NAME_SIZE]);
    }

    pub fn display_checksum_error_occurred(&mut self) {
        if self.display.mode != Mode::ErrorMessage {
            self.display.mode = Mode::ErrorMessage;
            self.display.lcd_dirty = true;
        }
        if self.old_mt32_display_features {
            self.display_schedule_reset();
        } else {
            self.display.display_reset_scheduled = false;
        }
    }

    /// `Display::customDisplayMessageReceived`: 참이면 LCD 메시지가 받아들여진 것
    pub fn display_custom_message_received(&mut self, message: &[u8], start_index: u32, length: u32) -> bool {
        let mut length = length;
        if self.old_mt32_display_features {
            for i in 0..LCD_TEXT_SIZE {
                let mut c = if (i as u32) < length { message[i] } else { b' ' };
                if !(32..=127).contains(&c) {
                    c = b' ';
                }
                self.display.custom_message_buffer[i] = c;
            }
            let d = &self.display;
            if !self.features().quirk_display_custom_message_priority && (d.mode == Mode::ProgramChange || d.mode == Mode::ErrorMessage) {
                return false;
            }
        } else {
            if start_index > 0x80 {
                return false;
            }
            if start_index == 0x80 {
                if self.display.mode != Mode::ProgramChange {
                    self.display_set_main_display_mode();
                }
                return false;
            }
            self.display.display_reset_scheduled = false;
            if (start_index as usize) < LCD_TEXT_SIZE {
                if length > LCD_TEXT_SIZE as u32 - start_index {
                    length = LCD_TEXT_SIZE as u32 - start_index;
                }
                let s = start_index as usize;
                self.display.custom_message_buffer[s..s + length as usize].copy_from_slice(&message[..length as usize]);
            }
        }
        self.display.mode = Mode::CustomMessage;
        self.display.lcd_dirty = true;
        true
    }

    /// 앞면 단추 흉내가 보이는 잠깐 글 ([`super::panel`], 2026-12-12): 실물 펌웨어가 단추 글을 늘 앞세우듯 음색 글 위에도 덮어 쓰고, 조금 뒤 원래 화면으로
    pub(super) fn display_panel_message(&mut self, t: &[u8; LCD_TEXT_SIZE]) {
        self.display.custom_message_buffer.copy_from_slice(t);
        self.display.mode = Mode::CustomMessage;
        self.display.lcd_dirty = true;
        self.display_schedule_reset();
    }

    /// `Display::displayControlMessageReceived`
    pub fn display_control_message_received(&mut self, message_bytes: &[u8]) {
        let length = message_bytes.len();
        let empty_message = [0u8; 1];
        if self.old_mt32_display_features {
            if length == 1 {
                let buf = self.display.custom_message_buffer;
                self.display_custom_message_received(&buf, 0, LCD_TEXT_SIZE as u32);
            } else {
                self.display_custom_message_received(&empty_message, 0, 0);
            }
        } else if length == 2 {
            self.display_custom_message_received(&empty_message, u32::from(message_bytes[1]) << 7, 0);
        } else if length == 1 {
            self.display.custom_message_buffer[0] = 0;
            self.display_custom_message_received(&empty_message, 0x80, 0);
        }
    }
}

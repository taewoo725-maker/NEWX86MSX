// made in Kim.T.W. 수정일 : 2026-12-07
//! MIDI 사건 큐(`MidiEventQueue`)와 바이트 흐름 해석기(`MidiStreamParser`·`DefaultMidiStreamParser`).
//!
//! 큐의 SysEx 자료는 C 의 `BufferedSysexDataStorage`(고리 모양 저장소)와 같은 방식으로 고정 배열에 둔다
//! (X86MSX 는 `DynamicSysexDataStorage` — 사건마다 `new` — 를 쓰므로, 저장소가 가득 차면 거절한다는 점만 다르다).

pub const MIDI_EVENT_QUEUE_SIZE: usize = 1024;
pub const SYSEX_STORAGE_SIZE: usize = 64 * 1024;
pub const MAX_STREAM_BUFFER_SIZE: usize = 32768;

#[derive(Clone, Copy)]
pub struct MidiEvent {
    /// SysEx 자료의 저장소 안 위치 (`sysexData`), 짧은 메시지면 None
    pub sysex_off: Option<u32>,
    /// `sysexLength` 또는 `shortMessageData` (같은 자리를 나눠 씀)
    pub len_or_msg: u32,
    pub timestamp: u32,
}

pub struct MidiQueue {
    ring: [MidiEvent; MIDI_EVENT_QUEUE_SIZE],
    storage: [u8; SYSEX_STORAGE_SIZE],
    storage_start: u32,
    storage_end: u32,
    start_position: u32,
    end_position: u32,
}

const RING_MASK: u32 = (MIDI_EVENT_QUEUE_SIZE - 1) as u32;

impl MidiQueue {
    pub const fn new() -> Self {
        MidiQueue {
            ring: [MidiEvent { sysex_off: None, len_or_msg: 0, timestamp: 0 }; MIDI_EVENT_QUEUE_SIZE],
            storage: [0; SYSEX_STORAGE_SIZE],
            storage_start: 0,
            storage_end: 0,
            start_position: 0,
            end_position: 0,
        }
    }

    pub fn reset(&mut self) {
        self.start_position = 0;
        self.end_position = 0;
    }

    fn allocate(&mut self, sysex_length: u32) -> Option<u32> {
        let size = SYSEX_STORAGE_SIZE as u32;
        let my_start = self.storage_start;
        let mut my_end = self.storage_end;
        if my_start > my_end {
            if my_start - my_end <= sysex_length {
                return None;
            }
        } else if size - my_end < sysex_length {
            if my_start == my_end {
                if size <= sysex_length {
                    return None;
                }
                if my_start != 0 {
                    self.storage_start = 0;
                }
            } else if my_start <= sysex_length {
                return None;
            }
            my_end = 0;
        }
        self.storage_end = my_end + sysex_length;
        Some(my_end)
    }

    pub fn push_short_message(&mut self, short_message_data: u32, timestamp: u32) -> bool {
        let new_end = (self.end_position + 1) & RING_MASK;
        if self.start_position == new_end {
            return false;
        }
        self.ring[self.end_position as usize] = MidiEvent { sysex_off: None, len_or_msg: short_message_data, timestamp };
        self.end_position = new_end;
        true
    }

    pub fn push_sysex(&mut self, sysex: &[u8], timestamp: u32) -> bool {
        let new_end = (self.end_position + 1) & RING_MASK;
        if self.start_position == new_end {
            return false;
        }
        let len = sysex.len() as u32;
        let off = match self.allocate(len) {
            Some(o) => o,
            None => return false,
        };
        self.storage[off as usize..(off + len) as usize].copy_from_slice(sysex);
        self.ring[self.end_position as usize] = MidiEvent { sysex_off: Some(off), len_or_msg: len, timestamp };
        self.end_position = new_end;
        true
    }

    pub fn peek(&self) -> Option<MidiEvent> {
        if self.is_empty() {
            None
        } else {
            Some(self.ring[self.start_position as usize])
        }
    }

    /// 사건의 SysEx 자료
    pub fn sysex_data(&self, off: u32, len: u32) -> &[u8] {
        &self.storage[off as usize..(off + len) as usize]
    }

    pub fn drop_event(&mut self) {
        if self.is_empty() {
            return;
        }
        let e = self.ring[self.start_position as usize];
        if let Some(off) = e.sysex_off {
            // reclaimUnused
            if self.storage_start == off {
                self.storage_start = off + e.len_or_msg;
            } else if off == 0 {
                self.storage_start = e.len_or_msg;
            }
        }
        self.start_position = (self.start_position + 1) & RING_MASK;
    }

    pub fn is_empty(&self) -> bool {
        self.start_position == self.end_position
    }
}

impl Default for MidiQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// 해석기가 해석 결과를 넘기는 곳 (`MidiReceiver`)
pub trait MidiSink {
    fn handle_short_message(&mut self, message: u32);
    fn handle_sysex(&mut self, data: &[u8]);
    fn handle_system_realtime(&mut self, realtime: u8);
}

/// 바이트 흐름 해석기 (`MidiStreamParserImpl`). 버퍼는 최대 32768 바이트 고정 (C 는 1000 에서 시작해 필요하면 32768 로 키움).
pub struct StreamParser {
    running_status: u8,
    buffer: [u8; MAX_STREAM_BUFFER_SIZE],
    size: u32,
}

/// 짧은 MIDI 메시지 길이 (`Synth::getShortMessageLength`)
pub fn short_message_length(msg: u32) -> u32 {
    if (msg & 0xF0) == 0xF0 {
        return match msg & 0xFF {
            0xF1 | 0xF3 => 2,
            0xF2 => 3,
            _ => 1,
        };
    }
    if (msg & 0xE0) == 0xC0 {
        2
    } else {
        3
    }
}

impl StreamParser {
    pub const fn new() -> Self {
        StreamParser { running_status: 0, buffer: [0; MAX_STREAM_BUFFER_SIZE], size: 0 }
    }

    pub fn parse_stream<S: MidiSink>(&mut self, sink: &mut S, stream: &[u8]) {
        let mut pos = 0usize;
        let mut length = stream.len();
        while length > 0 {
            let s = &stream[pos..];
            let parsed;
            if 0xF8 <= s[0] {
                sink.handle_system_realtime(s[0]);
                parsed = 1;
            } else if self.size > 0 {
                if self.buffer[0] == 0xF0 {
                    parsed = self.parse_sysex_fragment(sink, s);
                } else {
                    parsed = self.parse_short_message_data_bytes(sink, s);
                }
            } else if s[0] == 0xF0 {
                self.running_status = 0;
                parsed = self.parse_sysex(sink, s);
            } else {
                parsed = self.parse_short_message_status(s);
            }
            pos += parsed;
            length -= parsed;
        }
    }

    fn check_stream_buffer_capacity(&self, _preserve_content: bool) -> bool {
        (self.size as usize) < MAX_STREAM_BUFFER_SIZE
    }

    fn process_status_byte(&mut self, status: &mut u8) -> bool {
        if *status < 0x80 {
            if self.running_status < 0x80 {
                return false;
            }
            *status = self.running_status;
            return true;
        } else if *status < 0xF0 {
            self.running_status = *status;
        } else if *status < 0xF8 {
            self.running_status = 0;
        }
        false
    }

    fn parse_short_message_status(&mut self, stream: &[u8]) -> usize {
        let mut status = stream[0];
        let parsed_length = if self.process_status_byte(&mut status) { 0 } else { 1 };
        if 0x80 <= status {
            self.buffer[0] = status;
            self.size += 1;
        }
        parsed_length
    }

    fn parse_short_message_data_bytes<S: MidiSink>(&mut self, sink: &mut S, stream: &[u8]) -> usize {
        let short_message_length = short_message_length(u32::from(self.buffer[0]));
        let mut parsed_length = 0usize;
        let mut length = stream.len();
        let mut i = 0usize;
        while self.size < short_message_length && length > 0 {
            length -= 1;
            let data_byte = stream[i];
            i += 1;
            if data_byte < 0x80 {
                self.buffer[self.size as usize] = data_byte;
                self.size += 1;
            } else if data_byte < 0xF8 {
                self.size = 0;
                return parsed_length;
            } else {
                sink.handle_system_realtime(data_byte);
            }
            parsed_length += 1;
        }
        if self.size < short_message_length {
            return parsed_length;
        }
        let mut short_message = u32::from(self.buffer[0]);
        for k in 1..short_message_length {
            short_message |= u32::from(self.buffer[k as usize]) << (k << 3);
        }
        sink.handle_short_message(short_message);
        self.size = 0;
        parsed_length
    }

    fn parse_sysex<S: MidiSink>(&mut self, sink: &mut S, stream: &[u8]) -> usize {
        let length = stream.len();
        let mut sysex_length = 1usize;
        while sysex_length < length {
            let next_byte = stream[sysex_length];
            sysex_length += 1;
            if 0x80 <= next_byte {
                if next_byte == 0xF7 {
                    sink.handle_sysex(&stream[..sysex_length]);
                    return sysex_length;
                }
                if 0xF8 <= next_byte {
                    sysex_length -= 1;
                    break;
                }
                return sysex_length - 1;
            }
        }
        self.size = sysex_length as u32;
        if self.check_stream_buffer_capacity(false) {
            self.buffer[..sysex_length].copy_from_slice(&stream[..sysex_length]);
        } else {
            self.buffer[0] = stream[0];
            self.size = MAX_STREAM_BUFFER_SIZE as u32;
        }
        sysex_length
    }

    fn parse_sysex_fragment<S: MidiSink>(&mut self, sink: &mut S, stream: &[u8]) -> usize {
        let length = stream.len();
        let mut parsed_length = 0usize;
        while parsed_length < length {
            let next_byte = stream[parsed_length];
            parsed_length += 1;
            if next_byte < 0x80 {
                if self.check_stream_buffer_capacity(true) {
                    self.buffer[self.size as usize] = next_byte;
                    self.size += 1;
                }
                continue;
            }
            if 0xF8 <= next_byte {
                sink.handle_system_realtime(next_byte);
                continue;
            }
            if next_byte != 0xF7 {
                self.size = 0;
                parsed_length -= 1;
                break;
            }
            if self.check_stream_buffer_capacity(true) {
                self.buffer[self.size as usize] = next_byte;
                self.size += 1;
                sink.handle_sysex(&self.buffer[..self.size as usize]);
                self.size = 0;
                break;
            }
            self.size = 0;
            break;
        }
        parsed_length
    }
}

impl Default for StreamParser {
    fn default() -> Self {
        Self::new()
    }
}

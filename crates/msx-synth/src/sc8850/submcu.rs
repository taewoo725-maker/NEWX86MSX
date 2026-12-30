// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8850 보조 MCU(M37640E8, USB 담당) 모형.
//!
//! 이식 원본: gearmulator `source/ronaldo/88emu/88lib/mcu/sc8850_submcu.{h,cpp}` (GPL-3.0).
//!
//! 본체 CPU(SH7016)와 USB 사이에서 일하는 보조 MCU 의 눈에 보이는 동작만 흉내 낸다.
//! M740 명령을 실제로 돌리지는 않는다(내려받는 32 KiB 프로그램은 USB-MIDI 일만 한다).
//!
//! - 부팅: 모니터 버전 -> FB/FC/FE 주고받기 -> 32 KiB 프로그램 받기 -> 설정 -> FF -> 실행 단계.
//! - 실행 단계: 우편함으로 4바이트 USB-MIDI 꾸러미를 주고받는다. 케이블은 4개(A-D 파트 묶음).
//! - 밖으로 나가는 꾸러미는 케이블마다 MIDI 로 풀어 `pop_midi_out` 으로 하나씩 내 준다.
//!
//! 힙을 쓰지 않는다. C++ 의 `std::deque`/`std::vector` 는 고정 크기 링으로 바꿨고, 가득 차면
//! 새 것을 버리고 세어 둔다. `std::function` 인터럽트 출력구는 `kick_interrupts` 에 넘기는
//! 닫힘으로 바꿨다. 상태가 바뀌는 호출(`host_read`/`host_write`/`tick`/`midi_in*`/
//! `request_transmit`) 뒤에 보드가 `kick_interrupts` 를 불러 준다(`needs_kick` 으로 먼저 물어볼 수 있다).

/// 내려받는 프로그램 크기.
pub const PROGRAM_SIZE: usize = 0x8000;
/// USB 인식이 끝나기까지 `tick` 횟수.
pub const ENUMERATION_DELAY_TICKS: u32 = 4410;
/// USB-MIDI 가상 케이블 수(파트 묶음 A-D).
pub const CABLE_COUNT: usize = 4;
/// 우편함 수신(보조 MCU -> SH) 주소 경계. 이 주소부터 읽는 쪽 채널이다.
pub const RX_BASE: u32 = 0x0058_0000;
/// 우편함 송신(SH -> 보조 MCU) 주소.
pub const TX_BASE: u32 = 0x0054_0000;

/// SH 쪽으로 쌓아 두는 우편함 바이트 칸 수(꾸러미 256개).
pub const TO_HOST_CAP: usize = 1024;
/// 인식이 끝나기 전에 쌓아 두는 꾸러미 칸 수.
pub const PENDING_CAP: usize = 64;
/// 나가는 MIDI 바이트 링 크기.
pub const MIDI_OUT_BYTES: usize = 2048;
/// 나가는 MIDI 메시지 링 크기.
pub const MIDI_OUT_EVENTS: usize = 256;
/// 케이블 하나가 모으는 SysEx 최대 길이(넘으면 그 SysEx 는 버린다).
pub const SYSEX_MAX: usize = 512;

/// 부팅 방식. 8820 은 설정 쓰기 없이 IFSEL(태그 9)을 읽고, 케이블이 2개다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BootProtocol {
    /// SC-8850.
    Sc8850,
    /// SC-8820.
    Sc8820,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BootState {
    VersionHigh,
    VersionLow,
    Program,
    Configuration,
    FinalReply,
    Runtime,
}

#[derive(Clone, Copy)]
struct MailboxByte {
    tag: u8,
    value: u8,
    packet_start: bool,
}

impl MailboxByte {
    const ZERO: Self = Self { tag: 0, value: 0, packet_start: false };
}

/// 들어오는 MIDI 의 케이블별 해석 상태(달리기 상태와 SysEx 모으기).
#[derive(Clone, Copy)]
struct CableParser {
    in_sysex: bool,
    sysex_chunk: [u8; 3],
    sysex_chunk_size: u8,
    running_status: u8,
    message_status: u8,
    message_data: [u8; 2],
    message_data_size: u8,
    message_data_expected: u8,
}

impl CableParser {
    const fn new() -> Self {
        Self {
            in_sysex: false,
            sysex_chunk: [0; 3],
            sysex_chunk_size: 0,
            running_status: 0,
            message_status: 0,
            message_data: [0; 2],
            message_data_size: 0,
            message_data_expected: 0,
        }
    }
}

/// 나가는 MIDI 메시지 하나의 머리(바이트는 별도 바이트 링에 있다).
#[derive(Clone, Copy)]
struct EventMeta {
    port: u8,
    len: u16,
}

/// 나가는 MIDI 메시지 줄(메시지 링 + 바이트 링).
struct MidiOutQueue {
    bytes: [u8; MIDI_OUT_BYTES],
    byte_head: usize,
    byte_len: usize,
    meta: [EventMeta; MIDI_OUT_EVENTS],
    meta_head: usize,
    meta_len: usize,
    dropped: u32,
}

impl MidiOutQueue {
    const fn new() -> Self {
        Self {
            bytes: [0; MIDI_OUT_BYTES],
            byte_head: 0,
            byte_len: 0,
            meta: [EventMeta { port: 0, len: 0 }; MIDI_OUT_EVENTS],
            meta_head: 0,
            meta_len: 0,
            dropped: 0,
        }
    }

    fn clear(&mut self) {
        self.byte_head = 0;
        self.byte_len = 0;
        self.meta_head = 0;
        self.meta_len = 0;
    }

    /// 메시지를 통째로 넣는다. 자리가 모자라면 통째로 버린다.
    fn push(&mut self, port: u8, data: &[u8]) {
        if self.meta_len >= MIDI_OUT_EVENTS || MIDI_OUT_BYTES - self.byte_len < data.len() {
            self.dropped = self.dropped.wrapping_add(1);
            return;
        }
        for &b in data {
            let at = (self.byte_head + self.byte_len) % MIDI_OUT_BYTES;
            self.bytes[at] = b;
            self.byte_len += 1;
        }
        let at = (self.meta_head + self.meta_len) % MIDI_OUT_EVENTS;
        self.meta[at] = EventMeta { port, len: data.len() as u16 };
        self.meta_len += 1;
    }

    fn pop(&mut self, out: &mut [u8]) -> Option<(u8, usize)> {
        if self.meta_len == 0 {
            return None;
        }
        let m = self.meta[self.meta_head];
        let len = m.len as usize;
        // 받는 쪽이 작으면 넘치는 바이트는 버린다(메시지는 어쨌든 꺼낸다).
        for i in 0..len {
            let b = self.bytes[self.byte_head];
            self.byte_head = (self.byte_head + 1) % MIDI_OUT_BYTES;
            if i < out.len() {
                out[i] = b;
            }
        }
        self.byte_len -= len;
        self.meta_head = (self.meta_head + 1) % MIDI_OUT_EVENTS;
        self.meta_len -= 1;
        Some((m.port, len.min(out.len())))
    }
}

const M_STARTOFSYSEX: u8 = 0xf0;
const M_ENDOFSYSEX: u8 = 0xf7;

/// MIDI 상태 바이트로 메시지 길이(상태 바이트 포함)를 구한다. `MidiBufferParser::lengthFromStatusByte`.
const fn length_from_status(sb: u8) -> u32 {
    match sb & 0xf0 {
        0x80 | 0x90 | 0xa0 | 0xb0 | 0xe0 => 3,
        0xc0 | 0xd0 => 2,
        _ => match sb {
            M_STARTOFSYSEX | M_ENDOFSYSEX => 0,
            0xf1 | 0xf3 => 2,
            0xf2 => 3,
            _ => 1,
        },
    }
}

/// 나가는 꾸러미 -> MIDI 메시지 해석기(케이블마다 하나). `synthLib::MidiBufferParser` 와 같다.
#[derive(Clone, Copy)]
struct OutParser {
    sysex: bool,
    sysex_overflow: bool,
    sysex_len: usize,
    sysex_buf: [u8; SYSEX_MAX],
    pending: [u8; 3],
    pending_len: u32,
    running_status: u8,
}

impl OutParser {
    const fn new() -> Self {
        Self {
            sysex: false,
            sysex_overflow: false,
            sysex_len: 0,
            sysex_buf: [0; SYSEX_MAX],
            pending: [0; 3],
            pending_len: 0,
            running_status: 0,
        }
    }

    fn flush_sysex(&mut self, port: u8, out: &mut MidiOutQueue) {
        self.sysex = false;
        if self.sysex_len == 0 {
            return;
        }
        if self.sysex_overflow || self.sysex_len >= SYSEX_MAX {
            out.dropped = out.dropped.wrapping_add(1);
        } else {
            // 끝 F7 은 늘 붙인다(버퍼에는 F7 이 들어오지 않는다).
            self.sysex_buf[self.sysex_len] = M_ENDOFSYSEX;
            out.push(port, &self.sysex_buf[..=self.sysex_len]);
        }
        self.sysex_len = 0;
        self.sysex_overflow = false;
    }

    fn flush_event(&mut self, port: u8, out: &mut MidiOutQueue) {
        let n = (length_from_status(self.pending[0]) as usize).min(3);
        out.push(port, &self.pending[..n]);
        self.pending_len = 0;
    }

    fn write(&mut self, d: u8, port: u8, out: &mut MidiOutQueue) {
        if d == M_STARTOFSYSEX {
            self.flush_sysex(port, out);
            self.sysex = true;
            self.running_status = 0;
            self.pending_len = 0;
            self.sysex_buf[0] = d;
            self.sysex_len = 1;
            return;
        }
        if self.sysex {
            if d == M_ENDOFSYSEX {
                self.flush_sysex(port, out);
                return;
            }
            if d < 0x80 {
                if self.sysex_len < SYSEX_MAX - 1 {
                    self.sysex_buf[self.sysex_len] = d;
                    self.sysex_len += 1;
                } else {
                    self.sysex_overflow = true;
                }
                return;
            }
            if d >= 0xf0 {
                // SysEx 중간에 끼어든 실시간(과 F1-F6)은 따로 내보낸다.
                out.push(port, &[d]);
                return;
            }
            self.flush_sysex(port, out); // 끊긴 SysEx
        }
        if d >= 0xf8 {
            // 실시간은 어디서든 올 수 있고 진행 중인 메시지를 건드리지 않는다.
            out.push(port, &[d]);
            return;
        }
        if d >= 0x80 {
            self.pending_len = 0; // 상태 바이트는 덜 끝난 메시지를 끊는다.
        }
        if self.pending_len == 0 {
            if d < 0x80 {
                // 달리기 상태.
                if self.running_status == 0 {
                    return;
                }
                self.pending[0] = self.running_status;
                self.pending[1] = d;
                self.pending_len = 2;
                if length_from_status(self.running_status) == self.pending_len {
                    self.flush_event(port, out);
                }
                return;
            }
            self.running_status = if d <= 0xef { d } else { 0 };
            self.pending[0] = d;
        } else if self.pending_len == 1 {
            self.pending[1] = d;
        } else if self.pending_len == 2 {
            self.pending[2] = d;
        }
        self.pending_len = (self.pending_len + 1).min(4);
        if length_from_status(self.pending[0]) == self.pending_len {
            self.flush_event(port, out);
        }
    }
}

/// 데이터 바이트 수(채널 메시지와 시스템 공통).
const fn midi_data_length(status: u8) -> u8 {
    if status < 0x80 {
        return 0;
    }
    if status < 0xf0 {
        return if status & 0xe0 == 0xc0 { 1 } else { 2 };
    }
    match status {
        0xf1 | 0xf3 => 1,
        0xf2 => 2,
        _ => 0,
    }
}

/// USB-MIDI 꾸러미 머리(CIN)에서 실린 MIDI 바이트 수.
const fn usb_midi_length(cin: u8) -> u8 {
    match cin & 0x0f {
        0x02 | 0x06 | 0x0c | 0x0d => 2,
        0x03 | 0x04 | 0x07 | 0x08 | 0x09 | 0x0a | 0x0b | 0x0e => 3,
        0x05 | 0x0f => 1,
        _ => 0,
    }
}

/// SC-8850 / SC-8820 USB 보조 MCU.
pub struct Sc8850SubMcu {
    protocol: BootProtocol,
    boot_state: BootState,
    to_host: [MailboxByte; TO_HOST_CAP],
    to_host_head: usize,
    to_host_len: usize,
    pending_packets: [[u8; 4]; PENDING_CAP],
    pending_head: usize,
    pending_len: usize,
    uploaded: [u8; PROGRAM_SIZE],
    uploaded_len: usize,
    midi_out: MidiOutQueue,
    out_parsers: [OutParser; CABLE_COUNT],
    output_packet: [u8; 4],
    output_packet_size: u8,
    configuration: u8,
    transmit_irq_pending: bool,
    receive_request_outstanding: bool,
    transmit_request_outstanding: bool,
    enumeration_delay: u32,
    ready: bool,
    cables: [CableParser; CABLE_COUNT],
    dropped_packets: u32,
}

impl Sc8850SubMcu {
    /// 새로 켠 상태(= `reset` 직후).
    pub const fn new(protocol: BootProtocol) -> Self {
        let mut s = Self {
            protocol,
            boot_state: BootState::VersionHigh,
            to_host: [MailboxByte::ZERO; TO_HOST_CAP],
            to_host_head: 0,
            to_host_len: 0,
            pending_packets: [[0; 4]; PENDING_CAP],
            pending_head: 0,
            pending_len: 0,
            uploaded: [0; PROGRAM_SIZE],
            uploaded_len: 0,
            midi_out: MidiOutQueue::new(),
            out_parsers: [OutParser::new(); CABLE_COUNT],
            output_packet: [0; 4],
            output_packet_size: 0,
            configuration: 0,
            transmit_irq_pending: false,
            receive_request_outstanding: false,
            transmit_request_outstanding: false,
            enumeration_delay: 0,
            ready: false,
            cables: [CableParser::new(); CABLE_COUNT],
            dropped_packets: 0,
        };
        s.enqueue_initial_boot();
        s
    }

    /// 전원을 새로 넣은 것처럼 되돌린다(부팅 방식은 그대로, 버린 개수는 유지).
    pub fn reset(&mut self) {
        self.boot_state = BootState::VersionHigh;
        self.to_host_head = 0;
        self.to_host_len = 0;
        self.pending_head = 0;
        self.pending_len = 0;
        self.uploaded_len = 0;
        self.midi_out.clear();
        self.out_parsers = [OutParser::new(); CABLE_COUNT];
        self.output_packet = [0; 4];
        self.output_packet_size = 0;
        self.configuration = 0;
        self.transmit_irq_pending = false;
        self.receive_request_outstanding = false;
        self.transmit_request_outstanding = false;
        self.enumeration_delay = 0;
        self.ready = false;
        self.cables = [CableParser::new(); CABLE_COUNT];
        self.enqueue_initial_boot();
    }

    /// 모니터 버전, 이어서 모니터 동기 바이트. SH 는 버전을 적어 둘 뿐이고 갱신 여부는 FB/FC/FE 로 정한다.
    const fn enqueue_initial_boot(&mut self) {
        self.enqueue_boot(0xe0, 0x00);
        self.enqueue_boot(0xf0, 0x00);
        self.enqueue_boot(0x00, 0xfb);
    }

    const fn push_to_host(&mut self, m: MailboxByte) -> bool {
        if self.to_host_len >= TO_HOST_CAP {
            return false;
        }
        let at = (self.to_host_head + self.to_host_len) % TO_HOST_CAP;
        self.to_host[at] = m;
        self.to_host_len += 1;
        true
    }

    fn pop_to_host(&mut self) -> Option<MailboxByte> {
        if self.to_host_len == 0 {
            return None;
        }
        let m = self.to_host[self.to_host_head];
        self.to_host_head = (self.to_host_head + 1) % TO_HOST_CAP;
        self.to_host_len -= 1;
        Some(m)
    }

    fn front_to_host(&self) -> Option<MailboxByte> {
        if self.to_host_len == 0 { None } else { Some(self.to_host[self.to_host_head]) }
    }

    const fn enqueue_boot(&mut self, tag: u8, value: u8) {
        self.push_to_host(MailboxByte { tag, value, packet_start: false });
    }

    const fn enqueue_status(&mut self, value: u8) {
        self.push_to_host(MailboxByte { tag: 0x00, value, packet_start: true });
    }

    /// 부팅이 끝나고 실행 단계에 들어왔는가.
    pub fn boot_complete(&self) -> bool {
        self.boot_state == BootState::Runtime
    }

    /// USB 인식이 끝났는가.
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// SH 가 아직 안 읽어 간 입력(우편함 바이트 + 인식 전에 쌓인 꾸러미 수).
    pub fn input_backlog(&self) -> usize {
        self.to_host_len + self.pending_len
    }

    /// 지금까지 받은 프로그램(최대 32 KiB).
    pub fn uploaded_program(&self) -> &[u8] {
        &self.uploaded[..self.uploaded_len]
    }

    /// 자리가 없어 버린 USB 꾸러미 수.
    pub fn dropped_packets(&self) -> u32 {
        self.dropped_packets
    }

    /// 자리가 없어 버린 나가는 MIDI 메시지 수(SysEx 가 너무 긴 경우 포함).
    pub fn dropped_midi_out(&self) -> u32 {
        self.midi_out.dropped
    }

    /// SH 가 우편함을 읽는다. 주소 0x580000 이상이 수신 채널이고, 홀수 주소가 상태 포트다.
    pub fn host_read(&mut self, address: u32) -> u8 {
        let receive_channel = address >= RX_BASE;
        let status_port = address & 1 != 0;
        if !receive_channel {
            // 채널 0(SH -> UIPC)은 쓰기를 바로 소비하므로 IBF 는 SH 에게 한 번도 서 있지 않다.
            return if status_port { 0x00 } else { 0xff };
        }
        if status_port {
            return match self.front_to_host() {
                None => 0x00,
                Some(v) => v.tag | if v.packet_start { 0x04 } else { 0x00 } | 0x01,
            };
        }
        let Some(value) = self.pop_to_host() else {
            return 0xff;
        };
        self.receive_request_outstanding = false;
        if self.boot_state == BootState::FinalReply && value.value == 0xff {
            self.enter_runtime();
        }
        value.value
    }

    /// SH 가 우편함에 쓴다. 0x580000 이상은 무시한다. 실행 단계에서 A0=1 로 쓴 바이트가 꾸러미의 첫 바이트다.
    pub fn host_write(&mut self, address: u32, value: u8) {
        if address >= RX_BASE {
            return;
        }
        match self.boot_state {
            BootState::VersionHigh => {
                self.enqueue_boot(0x00, 0xfc);
                self.boot_state = BootState::VersionLow;
                return;
            }
            BootState::VersionLow => {
                // 외부 프로그램은 휘발성 SRAM 에 있어서 전원을 켜면 늘 같은 32 KiB 를 다시 받는다.
                self.enqueue_boot(0x00, 0xfe);
                self.boot_state = BootState::Program;
                return;
            }
            BootState::Program => {
                if self.uploaded_len < PROGRAM_SIZE {
                    self.uploaded[self.uploaded_len] = value;
                    self.uploaded_len += 1;
                }
                if self.uploaded_len == PROGRAM_SIZE {
                    if self.protocol == BootProtocol::Sc8820 {
                        // 8820 은 설정 쓰기 없이 태그 9 로 IFSEL 을 읽는다. 0 이면 USB.
                        self.enqueue_boot(0x90, 0x00);
                        self.enqueue_boot(0x00, 0xff);
                        self.boot_state = BootState::FinalReply;
                    } else {
                        self.enqueue_boot(0x00, 0xf0);
                        self.boot_state = BootState::Configuration;
                    }
                }
                return;
            }
            BootState::Configuration => {
                self.configuration = value;
                self.enqueue_boot(0x00, 0xff);
                self.boot_state = BootState::FinalReply;
                return;
            }
            BootState::FinalReply => return,
            BootState::Runtime => {}
        }
        self.transmit_request_outstanding = false;

        // PutUsbMidi 는 첫 바이트를 A0=1 별칭으로, 나머지 셋을 A0=0 으로 쓴다.
        if address & 1 != 0 {
            self.output_packet_size = 0;
        }
        if (self.output_packet_size as usize) < self.output_packet.len() {
            self.output_packet[self.output_packet_size as usize] = value;
            self.output_packet_size += 1;
        }
        if self.output_packet_size as usize == self.output_packet.len() {
            self.consume_output_packet();
            self.output_packet_size = 0;
        } else {
            // 한 꾸러미의 나머지 바이트는 펌웨어가 하나씩 넘긴다. 다 쓴 꾸러미는 따로 부르지 않고,
            // 보드가 자기 출력 링이 비지 않았을 때만 다시 요청한다.
            self.request_transmit();
        }
    }

    fn enter_runtime(&mut self) {
        self.boot_state = BootState::Runtime;
        // 진짜 MCU 는 프로그램을 시작하고 인식을 마친 뒤에 설정 완료를 알린다. 미루는 것이 중요하다:
        // SH 의 마지막 모니터 읽기 안에서 알리면 로더가 실행 큐 포인터를 내놓기 전에 끼어든다.
        self.enumeration_delay = ENUMERATION_DELAY_TICKS;
    }

    /// 일정 간격(원본은 보드가 정한 주기)마다 부른다. 인식 지연을 세다가 끝나면 준비 완료를 알린다.
    pub fn tick(&mut self) {
        if self.boot_state != BootState::Runtime || self.ready {
            return;
        }
        if self.enumeration_delay != 0 {
            self.enumeration_delay -= 1;
            if self.enumeration_delay != 0 {
                return;
            }
        }
        self.ready = true;
        // 태그 0, 꾸러미 시작, 값 0 이 기본 "USB 준비" 사건이다.
        self.enqueue_status(0x00);
        while self.pending_len != 0 {
            let p = self.pending_packets[self.pending_head];
            self.pending_head = (self.pending_head + 1) % PENDING_CAP;
            self.pending_len -= 1;
            self.enqueue_usb_packet(p);
        }
    }

    /// 인터럽트를 보낼 일이 남았는가(`kick_interrupts` 를 부를 만한가).
    pub fn needs_kick(&self) -> bool {
        self.boot_state == BootState::Runtime
            && self.ready
            && ((self.to_host_len != 0 && !self.receive_request_outstanding)
                || (self.transmit_irq_pending && !self.transmit_request_outstanding))
    }

    /// 수준 감지 우편함 알림을 다시 시도한다. SH 가 게이트 어레이의 해당 원인을 켠 뒤에도 부른다.
    ///
    /// `receive`/`transmit` 은 보드의 인터럽트 올리기이고, 받아들여졌으면 `true` 를 돌려준다.
    pub fn kick_interrupts(&mut self, receive: &mut dyn FnMut() -> bool, transmit: &mut dyn FnMut() -> bool) {
        if self.boot_state != BootState::Runtime || !self.ready {
            return;
        }
        if self.to_host_len != 0 && !self.receive_request_outstanding && receive() {
            self.receive_request_outstanding = true;
        }
        if self.transmit_irq_pending && !self.transmit_request_outstanding && transmit() {
            self.transmit_irq_pending = false;
            self.transmit_request_outstanding = true;
        }
    }

    /// 보내기 인터럽트를 요청한다(보드의 출력 링이 비지 않았을 때). 실제 올리기는 `kick_interrupts` 에서.
    pub fn request_transmit(&mut self) {
        if self.boot_state != BootState::Runtime
            || !self.ready
            || self.transmit_irq_pending
            || self.transmit_request_outstanding
        {
            return;
        }
        self.transmit_irq_pending = true;
    }

    /// 케이블 0 으로 MIDI 바이트 하나.
    pub fn midi_in(&mut self, value: u8) {
        self.consume_midi_byte(0, value);
    }

    /// 케이블 0 으로 MIDI 바이트들.
    pub fn midi_in_data(&mut self, data: &[u8]) {
        self.midi_in_cable(0, data);
    }

    /// 케이블 `cable` 로 MIDI 바이트들. 없는 케이블(8820 은 2 이상)은 무시한다.
    pub fn midi_in_cable(&mut self, cable: u8, data: &[u8]) {
        let count = if self.protocol == BootProtocol::Sc8820 { 2 } else { CABLE_COUNT };
        if cable as usize >= count {
            return;
        }
        for &b in data {
            self.consume_midi_byte(cable, b);
        }
    }

    /// 바이트 하나가 만드는 꾸러미(많아야 둘)를 버리지 않고 받을 자리가 있나
    pub fn midi_room(&self) -> bool {
        if self.boot_state != BootState::Runtime || !self.ready { self.pending_len + 4 <= PENDING_CAP } else { TO_HOST_CAP - self.to_host_len >= 32 }
    }

    fn enqueue_usb_packet(&mut self, packet: [u8; 4]) {
        if self.boot_state != BootState::Runtime || !self.ready {
            if self.pending_len >= PENDING_CAP {
                self.dropped_packets = self.dropped_packets.wrapping_add(1);
                return;
            }
            let at = (self.pending_head + self.pending_len) % PENDING_CAP;
            self.pending_packets[at] = packet;
            self.pending_len += 1;
            return;
        }
        if TO_HOST_CAP - self.to_host_len < 4 {
            self.dropped_packets = self.dropped_packets.wrapping_add(1);
            return;
        }
        for (i, &b) in packet.iter().enumerate() {
            self.push_to_host(MailboxByte { tag: 0x50, value: b, packet_start: i == 0 });
        }
    }

    /// USB-MIDI 사건 꾸러미: 첫 바이트는 `(cable << 4) | CIN`. 펌웨어가 케이블을 파트 묶음 A-D 로 보낸다.
    fn emit_input_packet(&mut self, cable: u8, cin: u8, a: u8, b: u8, c: u8) {
        self.enqueue_usb_packet([((cable & 0x0f) << 4) | (cin & 0x0f), a, b, c]);
    }

    fn consume_midi_byte(&mut self, cable: u8, value: u8) {
        let ci = cable as usize;

        if value >= 0xf8 {
            self.emit_input_packet(cable, 0x0f, value, 0, 0);
            return;
        }

        if self.cables[ci].in_sysex {
            if value == 0xf7 {
                let p = &mut self.cables[ci];
                p.sysex_chunk[p.sysex_chunk_size as usize] = value;
                p.sysex_chunk_size += 1;
                self.finish_sysex(cable);
                return;
            }
            if value < 0x80 {
                let p = &mut self.cables[ci];
                p.sysex_chunk[p.sysex_chunk_size as usize] = value;
                p.sysex_chunk_size += 1;
                if p.sysex_chunk_size as usize == p.sysex_chunk.len() {
                    let c = p.sysex_chunk;
                    p.sysex_chunk_size = 0;
                    self.emit_input_packet(cable, 0x04, c[0], c[1], c[2]);
                }
                return;
            }
            // 실시간이 아닌 상태 바이트는 끝나지 않은 SysEx 를 버린다.
            let p = &mut self.cables[ci];
            p.in_sysex = false;
            p.sysex_chunk_size = 0;
        }

        if value & 0x80 != 0 {
            let p = &mut self.cables[ci];
            p.message_data_size = 0;
            p.message_status = value;
            if value == 0xf0 {
                p.running_status = 0;
                p.in_sysex = true;
                p.sysex_chunk[0] = value;
                p.sysex_chunk_size = 1;
                return;
            }
            p.running_status = if value >= 0xf0 { 0 } else { value };
            p.message_data_expected = midi_data_length(value);
            if p.message_data_expected == 0 {
                let cin = if value == 0xf7 { 0x05 } else { 0x0f };
                p.message_status = 0;
                self.emit_input_packet(cable, cin, value, 0, 0);
            }
            return;
        }

        let p = &mut self.cables[ci];
        if p.message_status == 0 {
            if p.running_status == 0 {
                return;
            }
            p.message_status = p.running_status;
            p.message_data_expected = midi_data_length(p.message_status);
        }
        if (p.message_data_size as usize) < p.message_data.len() {
            p.message_data[p.message_data_size as usize] = value;
            p.message_data_size += 1;
        }
        if p.message_data_size == p.message_data_expected {
            self.finish_midi_message(cable);
        }
    }

    fn finish_midi_message(&mut self, cable: u8) {
        let p = &mut self.cables[cable as usize];
        let mut cin = p.message_status >> 4;
        if p.message_status >= 0xf0 {
            cin = if p.message_data_expected == 2 { 0x03 } else { 0x02 };
        }
        // 안 쓰는 바이트는 앞 메시지의 찌꺼기가 아니라 0 으로 채운다.
        let status = p.message_status;
        let d0 = p.message_data[0];
        let d1 = if p.message_data_expected > 1 { p.message_data[1] } else { 0 };
        p.message_data_size = 0;
        p.message_status = p.running_status;
        p.message_data_expected = midi_data_length(p.message_status);
        self.emit_input_packet(cable, cin, status, d0, d1);
    }

    fn finish_sysex(&mut self, cable: u8) {
        let p = &mut self.cables[cable as usize];
        let n = p.sysex_chunk_size;
        let cin = 0x04 + n;
        let c = p.sysex_chunk;
        p.in_sysex = false;
        p.sysex_chunk_size = 0;
        self.emit_input_packet(
            cable,
            cin,
            c[0],
            if n > 1 { c[1] } else { 0 },
            if n > 2 { c[2] } else { 0 },
        );
    }

    fn consume_output_packet(&mut self) {
        let cable = (self.output_packet[0] >> 4) as usize;
        let count = if self.protocol == BootProtocol::Sc8820 { 2 } else { CABLE_COUNT };
        if cable >= count {
            return;
        }
        let length = usb_midi_length(self.output_packet[0]) as usize;
        for i in 0..length {
            let d = self.output_packet[1 + i];
            self.out_parsers[cable].write(d, cable as u8, &mut self.midi_out);
        }
    }

    /// 밖으로 나갈 MIDI 메시지 하나를 `out` 에 꺼낸다. `(케이블, 길이)` 를 돌려주고 없으면 `None`.
    /// SysEx 는 F0..F7 전체가 한 메시지다. `out` 보다 긴 메시지는 앞부분만 담긴다.
    pub fn pop_midi_out(&mut self, out: &mut [u8]) -> Option<(u8, usize)> {
        self.midi_out.pop(out)
    }

    /// 꺼내지 않은 나가는 MIDI 메시지 수.
    pub fn midi_out_pending(&self) -> usize {
        self.midi_out.meta_len
    }
}


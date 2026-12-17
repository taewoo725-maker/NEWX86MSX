// made in Kim.T.W. 수정일 : 2026-12-10
//! SC-88 보조 MCU 모형.
//!
//! 이식 원본: gearmulator `source/ronaldo/88emu/88lib/mcu/sc88_submcu.{h,cpp}` (GPL-3.0).
//!
//! 본체 CPU(H8/500)는 MIDI 바이트를 직접 보지 못한다. 따로 있는 보조 MCU가
//! 입력 세 곳(IN A, IN B, COMPUTER)의 바이트를 읽어 해석하고,
//! 다 만든 기록(`Record`)을 우편함으로 넘겨 준다. 이 파일이 그 보조 MCU 역할이다.
//!
//! - 입력 하나마다 달리기 상태(running status)와 시스템 익스클루시브 모으기 상태를 따로 가진다.
//! - 우편함 자체(공유 RAM, IRQ2, 읽으면 확인하는 약속, 받는 속도 맞추기)는 보드가 맡는다.
//! - 보내는 쪽 고리(송신 링)는 DIN MIDI 속도(31250 baud)로 여기서 비운다.
//!
//! 동작을 멈추지 않게 하려고 힙을 쓰지 않는다. C++ 의 `std::function` 출력구와 `std::deque`,
//! `std::vector` 는 모두 고정 크기 배열로 바꿨다.
//!
//! - 기록은 [`Sc88SubMcu::pop_record`] 로 하나씩 꺼낸다.
//! - 밖으로 나가는 MIDI 바이트는 [`Sc88SubMcu::pop_midi_out`] 이나
//!   [`Sc88SubMcu::read_midi_out`] 으로 꺼낸다.

/// 입력 개수: IN A, IN B, COMPUTER.
pub const SOURCE_COUNT: usize = 3;

/// 송신 링 읽기 위치가 들어 있는 공유 RAM 주소.
pub const TX_READ: usize = 0xd4;
/// 송신 링 쓰기 위치가 들어 있는 공유 RAM 주소.
pub const TX_WRITE: usize = 0xd5;

/// 보조 MCU 공유 RAM 창(256바이트). 보드가 가지고 있다가 호출 때마다 빌려 준다.
pub type SharedRam = [u8; 0x100];

/// 기록 하나에 실리는 덩어리의 최대 크기(7비트 포인터라서 0x7f).
pub const MAX_PAYLOAD: usize = 0x7f;

/// 기록 대기줄 크기. DT1 하나가 두 덩어리, RQ1 한 개가 한 기록이다.
/// 보드가 와이어 속도로 꺼내므로 64개면 충분하다. 넘치면 새 기록을 버린다(`dropped_records`).
pub const RECORD_QUEUE_CAP: usize = 64;
/// 대기줄 끝의 몇 칸은 E1(송신 깨우기)만 쓸 수 있게 남겨 둔다.
const RECORD_RESERVE: usize = 4;

/// 나가는 MIDI 바이트 줄 크기. 넘치면 새 바이트를 버린다(`dropped_midi_out`).
pub const MIDI_OUT_CAP: usize = 1024;

/// 송신 링에서 아직 안 보낸 꾸러미를 담는 줄 크기.
/// 링이 156바이트이고 꾸러미는 4바이트 이상이므로 동시에 39개를 넘을 수 없다.
pub const OUT_QUEUE_CAP: usize = 40;
/// 꾸러미 하나의 최대 길이(링 크기 때문에 실제로는 148 이하).
const OUT_PACKET_MAX: usize = 152;

/// 한 입력에서 모아 두는 SysEx 의 최대 크기(펌웨어가 받아 주는 크기보다 크다).
const MAX_SYSEX_BYTES: usize = 0x100;

const OP_SYSEX_CONTINUE: u8 = 0xe7;
const OP_SYSEX_ERROR: u8 = 0xe0;
const OP_SYSEX_UNI_NON_RT: u8 = 0xee;
const OP_SYSEX_UNI_RT: u8 = 0xef;

/// 우편함 기록 하나. ISR(00:0bc2)이 읽는 모양 그대로다.
#[derive(Clone, Copy)]
pub struct Record {
    /// 선로에서 오는 데 걸린 바이트 수.
    pub wire_bytes: u8,
    /// 우편함 명령 번호.
    pub command: u8,
    /// 비트 0-3 채널, 4-5 입력, 6 뒤에 더 있음, 7 벌크 경로.
    pub channel: u8,
    /// 데이터 1, 벌크이면 실린 길이.
    pub param1: u8,
    /// 데이터 2, 벌크이면 공유 RAM 포인터.
    pub param2: u8,
    payload: [u8; MAX_PAYLOAD],
    payload_len: u8,
}

impl Record {
    /// 빈 기록(wire_bytes 3).
    pub const fn new() -> Self {
        Self {
            wire_bytes: 3,
            command: 0,
            channel: 0,
            param1: 0,
            param2: 0,
            payload: [0; MAX_PAYLOAD],
            payload_len: 0,
        }
    }

    /// 벌크 덩어리. 기록을 올릴 때 공유 RAM 의 `param2` 자리에 복사한다. 일반 메시지는 비어 있다.
    pub fn payload(&self) -> &[u8] {
        &self.payload[..self.payload_len as usize]
    }

    fn set_payload(&mut self, data: &[u8]) {
        let n = data.len().min(MAX_PAYLOAD);
        self.payload[..n].copy_from_slice(&data[..n]);
        self.payload_len = n as u8;
    }
}

impl Default for Record {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Source {
    running_status: u8,
    data: [u8; 2],
    have: u8,
    bytes_this_message: u8,
    in_sysex: bool,
    sysex_overrun: bool,
    sysex: [u8; MAX_SYSEX_BYTES],
    sysex_len: usize,
}

impl Source {
    const fn new() -> Self {
        Self {
            running_status: 0,
            data: [0; 2],
            have: 0,
            bytes_this_message: 0,
            in_sysex: false,
            sysex_overrun: false,
            sysex: [0; MAX_SYSEX_BYTES],
            sysex_len: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct OutputPacket {
    bytes: [u8; OUT_PACKET_MAX],
    len: usize,
    end: u8,
    offset: usize,
}

impl OutputPacket {
    const fn new() -> Self {
        Self {
            bytes: [0; OUT_PACKET_MAX],
            len: 0,
            end: 0,
            offset: 0,
        }
    }
}

/// 기록 대기줄(고정 링).
struct RecordQueue {
    items: [Record; RECORD_QUEUE_CAP],
    head: usize,
    len: usize,
    dropped: u32,
}

impl RecordQueue {
    const fn new() -> Self {
        Self {
            items: [Record::new(); RECORD_QUEUE_CAP],
            head: 0,
            len: 0,
            dropped: 0,
        }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// 일반 기록이 쓸 수 있는 빈 칸 수.
    fn free(&self) -> usize {
        (RECORD_QUEUE_CAP - RECORD_RESERVE).saturating_sub(self.len)
    }

    fn push_raw(&mut self, r: &Record) -> bool {
        if self.len >= RECORD_QUEUE_CAP {
            self.dropped = self.dropped.wrapping_add(1);
            return false;
        }
        let at = (self.head + self.len) % RECORD_QUEUE_CAP;
        self.items[at] = *r;
        self.len += 1;
        true
    }

    /// 일반 기록: 남겨 둔 칸은 건드리지 않는다. 가득이면 새 기록을 버린다.
    fn push(&mut self, r: &Record) {
        if self.free() == 0 {
            self.dropped = self.dropped.wrapping_add(1);
            return;
        }
        self.push_raw(r);
    }

    fn pop(&mut self) -> Option<Record> {
        if self.len == 0 {
            return None;
        }
        let r = self.items[self.head];
        self.head = (self.head + 1) % RECORD_QUEUE_CAP;
        self.len -= 1;
        Some(r)
    }
}

/// 주소 블록과 가운데 주소로 펌웨어의 명령 번호를 만든다. 모르는 블록은 0.
fn address_opcode(block: u8, middle: u8) -> u8 {
    let family = match block {
        0x00 => 0x20,
        0x08 => 0x28,
        0x0c => 0x30,
        0x0f => 0x38,
        0x10 => 0x10,
        0x18 => 0x18,
        0x20 => 0x40,
        0x21 => 0x50,
        0x22 => 0xa0,
        0x23 => 0xb0,
        0x24 => 0xb1,
        0x25 => 0xb2,
        0x26 => 0xb3,
        0x27 => 0xb4,
        0x28 => 0x48,
        0x29 => 0x58,
        0x2a => 0xa8,
        0x2b => 0xb8,
        0x40 => 0x60,
        0x41 => 0x80,
        0x48 => 0x68,
        0x49 => 0x88,
        0x50 => 0x70,
        0x51 => 0x90,
        0x58 => 0x78,
        0x59 => 0x98,
        _ => return 0,
    };
    family | (middle >> 4)
}

/// SC-88 / SC-88Pro 보조 MCU.
pub struct Sc88SubMcu {
    out_queue: [OutputPacket; OUT_QUEUE_CAP],
    out_head: usize,
    out_len: usize,
    midi_out: [u8; MIDI_OUT_CAP],
    midi_out_head: usize,
    midi_out_len: usize,
    output_phase: u32,
    output_pause: u32,
    records: RecordQueue,
    dropped_midi_out: u32,
    stage_offset: u16,
    stage_capacity: u16,
    sources: [Source; SOURCE_COUNT],
}

impl Sc88SubMcu {
    /// `stage_offset`/`stage_capacity`: 보드가 벌크 덩어리에 내주는 공유 RAM 창(우편함 레지스터 바깥).
    pub const fn new(stage_offset: u16, stage_capacity: u16) -> Self {
        Self {
            out_queue: [OutputPacket::new(); OUT_QUEUE_CAP],
            out_head: 0,
            out_len: 0,
            midi_out: [0; MIDI_OUT_CAP],
            midi_out_head: 0,
            midi_out_len: 0,
            output_phase: 0,
            output_pause: 0,
            records: RecordQueue::new(),
            dropped_midi_out: 0,
            stage_offset,
            stage_capacity,
            sources: [Source::new(); SOURCE_COUNT],
        }
    }

    /// 모든 상태를 처음으로 되돌린다(대기줄 포함, 버린 개수는 유지).
    pub fn reset(&mut self) {
        self.sources = [Source::new(); SOURCE_COUNT];
        self.records.clear();
        self.out_head = 0;
        self.out_len = 0;
        self.midi_out_head = 0;
        self.midi_out_len = 0;
        self.output_phase = 0;
        self.output_pause = 0;
    }

    /// 대기줄이 가득 차서 버린 기록 수.
    pub fn dropped_records(&self) -> u32 {
        self.records.dropped
    }

    /// 나가는 MIDI 줄이 가득 차서 버린 바이트 수.
    pub fn dropped_midi_out(&self) -> u32 {
        self.dropped_midi_out
    }

    /// 보드가 아직 안 꺼낸 기록 수.
    pub fn pending_records(&self) -> usize {
        self.records.len
    }

    /// 다음 우편함 기록을 꺼낸다. 없으면 `None`.
    pub fn pop_record(&mut self) -> Option<Record> {
        self.records.pop()
    }

    /// 나가는 MIDI 바이트 하나를 꺼낸다. 없으면 `None`.
    pub fn pop_midi_out(&mut self) -> Option<u8> {
        if self.midi_out_len == 0 {
            return None;
        }
        let b = self.midi_out[self.midi_out_head];
        self.midi_out_head = (self.midi_out_head + 1) % MIDI_OUT_CAP;
        self.midi_out_len -= 1;
        Some(b)
    }

    /// 나가는 MIDI 바이트를 `out` 에 가능한 만큼 꺼내고 개수를 돌려준다.
    pub fn read_midi_out(&mut self, out: &mut [u8]) -> usize {
        let mut n = 0;
        while n < out.len() {
            match self.pop_midi_out() {
                Some(b) => {
                    out[n] = b;
                    n += 1;
                }
                None => break,
            }
        }
        n
    }

    fn write_midi_out(&mut self, b: u8) {
        if self.midi_out_len >= MIDI_OUT_CAP {
            self.dropped_midi_out = self.dropped_midi_out.wrapping_add(1);
            return;
        }
        let at = (self.midi_out_head + self.midi_out_len) % MIDI_OUT_CAP;
        self.midi_out[at] = b;
        self.midi_out_len += 1;
    }

    /// 송신 링을 처음 상태(0x24)로 둔다. 두 펌웨어 모두 링이 0xc0 에서 0x24 로 돌아온다.
    pub fn start_output(&mut self, ram: &mut SharedRam) {
        ram[TX_READ] = 0x24;
        ram[TX_WRITE] = 0x24;
        self.out_head = 0;
        self.out_len = 0;
        self.output_phase = 0;
        self.output_pause = 0;
    }

    /// 펌웨어가 쓰기 위치를 `write` 로 올렸을 때 부른다. 새 꾸러미를 복사해 둔다.
    ///
    /// 앞에 길이 바이트가 있고 꾸러미는 4바이트 단위로 채워진다.
    /// 받는 우편함도 같은 RAM 을 쓰므로 올리는 순간에 복사해 둔다.
    pub fn commit_output(&mut self, ram: &SharedRam, write: u8) {
        let mut pos = ram[TX_WRITE];
        if !(0x24..0xc0).contains(&pos) || !(0x24..0xc0).contains(&write) || pos == write {
            return;
        }
        let available = (write as usize + 0x9c - pos as usize) % 0x9c;
        let length = ram[pos as usize] as usize;
        if length == 0 || ((length + 4) & !3) != available || length > OUT_PACKET_MAX {
            return;
        }
        if self.out_len >= OUT_QUEUE_CAP {
            return;
        }
        let at = (self.out_head + self.out_len) % OUT_QUEUE_CAP;
        let packet = &mut self.out_queue[at];
        packet.end = write;
        packet.len = length;
        packet.offset = 0;
        for slot in packet.bytes.iter_mut().take(length) {
            pos += 1;
            if pos == 0xc0 {
                pos = 0x24;
            }
            *slot = ram[pos as usize];
        }
        self.out_len += 1;
    }

    /// 표본 하나마다 부른다. 31250 baud 로 바이트를 하나씩 내보낸다.
    pub fn clock_output(&mut self, ram: &mut SharedRam, sample_rate: u32) {
        if self.output_pause != 0 {
            self.output_pause -= 1;
            return;
        }
        if self.out_len == 0 {
            self.output_phase = 0;
            return;
        }
        let head = self.out_head;
        let packet = self.out_queue[head];
        let mut offset = packet.offset;
        if offset == 0 && packet.len == 3 && packet.bytes[0] == 0xff && packet.bytes[1] == 0 {
            // FF 00 xx 는 보조 MCU 지연 명령이다. MIDI 시스템 리셋이 아니다.
            self.output_pause = (packet.bytes[2] as u64 * sample_rate as u64 / 1000) as u32;
            offset = packet.len;
        } else {
            self.output_phase = self.output_phase.wrapping_add(3125); // 한 바이트 10비트
            if self.output_phase < sample_rate {
                return;
            }
            self.output_phase -= sample_rate;
            self.write_midi_out(packet.bytes[offset]);
            offset += 1;
        }
        self.out_queue[head].offset = offset;
        if offset == packet.len {
            ram[TX_READ] = packet.end;
            self.out_head = (self.out_head + 1) % OUT_QUEUE_CAP;
            self.out_len -= 1;
            // E1: 송신 링 자리를 기다리는 펌웨어 작업을 깨운다(SC-88 00:0cc7).
            let mut ready = Record::new();
            ready.command = 0xe1;
            ready.wire_bytes = 0;
            self.records.push_raw(&ready);
        }
    }

    /// 입력 `source`(0..3)에서 온 선로 바이트 하나. 다 만든 기록은 `pop_record` 로 나온다.
    pub fn midi_in(&mut self, source: u8, byte: u8) {
        let si = source as usize;
        if si >= SOURCE_COUNT {
            return;
        }
        // 실시간 바이트는 어디서든 올 수 있고 모으기 상태를 건드리지 않는다. 그냥 삼킨다.
        if byte >= 0xf8 {
            return;
        }
        let stage_offset = self.stage_offset;
        let stage_capacity = self.stage_capacity;
        let q = &mut self.records;
        let s = &mut self.sources[si];

        s.bytes_this_message = s.bytes_this_message.wrapping_add(1);

        if byte >= 0x80 {
            // 실시간이 아닌 상태 바이트는 진행 중인 SysEx 를 끝낸다. F7 만 유효한 메시지로 만든다.
            if s.in_sysex {
                s.in_sysex = false;
                if byte == 0xf7 && !s.sysex_overrun {
                    end_of_sysex(q, stage_offset, stage_capacity, source, &s.sysex[..s.sysex_len]);
                    s.sysex_len = 0;
                    return;
                }
                s.sysex_len = 0;
            }
            if byte == 0xf0 {
                s.in_sysex = true;
                s.sysex_overrun = false;
                s.sysex[0] = byte;
                s.sysex_len = 1;
                s.running_status = 0;
                s.bytes_this_message = 1;
                return;
            }
            if byte >= 0xf1 {
                // 시스템 공통(F1-F6): 달리기 상태만 지운다.
                s.running_status = 0;
                s.have = 0;
                s.bytes_this_message = 0;
                return;
            }
            s.running_status = byte;
            s.have = 0;
            s.bytes_this_message = 1;
            return;
        }

        // 데이터 바이트.
        if s.in_sysex {
            if s.sysex_len >= MAX_SYSEX_BYTES {
                s.sysex_overrun = true;
            } else {
                s.sysex[s.sysex_len] = byte;
                s.sysex_len += 1;
            }
            return;
        }
        if s.running_status == 0 {
            return;
        }
        s.data[s.have as usize] = byte;
        s.have += 1;
        let status = s.running_status & 0xf0;
        let need = if status == 0xc0 || status == 0xd0 { 1 } else { 2 };
        if s.have >= need {
            // 채널 음성 메시지 완성: 명령 = (상태 >> 4) - 7.
            let mut r = Record::new();
            r.command = (status >> 4) - 7;
            r.channel = (s.running_status & 0x0f) | (source << 4);
            r.param1 = s.data[0];
            r.param2 = if s.have > 1 { s.data[1] } else { 0 };
            r.wire_bytes = s.bytes_this_message.max(1);
            s.have = 0;
            s.bytes_this_message = 0;
            q.push(&r);
        }
    }
}

fn checksum_ok(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b)) & 0x7f == 0
}

/// F7 로 끝난 SysEx 하나를 분류해 기록으로 만든다. `sx` 는 F0 부터 체크섬까지(F7 은 없음).
fn end_of_sysex(q: &mut RecordQueue, off: u16, cap: u16, source: u8, sx: &[u8]) {
    if sx.len() < 3 {
        return;
    }
    // 범용 메시지(GM System On / Master Volume)는 원시 전달.
    if sx[1] == 0x7e || sx[1] == 0x7f {
        if sx[1] == 0x7e && sx.len() >= 5 && sx[3] == 0x09 {
            raw_transfer(q, off, cap, source, OP_SYSEX_UNI_NON_RT, sx);
        } else if sx[1] == 0x7f && sx.len() >= 7 && sx[3] == 0x04 && sx[4] == 0x01 {
            raw_transfer(q, off, cap, source, OP_SYSEX_UNI_RT, sx);
        }
        return;
    }
    // 야마하 XG: Pro 펌웨어의 EC.
    if sx[1] == 0x43 {
        if sx.len() >= 8 && sx[2] == 0x10 && sx[3] == 0x4c {
            raw_transfer(q, off, cap, source, 0xec, sx);
        }
        return;
    }
    // 롤랜드 DT1 / RQ1.
    if sx[1] != 0x41 {
        return;
    }
    if sx.len() < 6 {
        return;
    }
    // 화면 블록(0x10 대)은 모델 ID 0x45 로 온다.
    let display_model = sx[3] == 0x45 && sx.len() >= 7 && (sx[5] & 0xf0) == 0x10;
    if sx[3] != 0x42 && !display_model {
        return;
    }
    if sx[4] == 0x11 {
        if sx[3] == 0x42 {
            request(q, off, source, sx);
        }
        return;
    }
    if sx[4] != 0x12 {
        return;
    }
    decoded_transfer(q, off, cap, source, sx);
}

/// 롤랜드 RQ1: F0 41 dev 42 11 a1 a2 a3 s1 s2 s3 sum. 답은 CPU 가 만든다.
/// 길이 바이트의 7번 비트를 세운 벌크 기록으로 올리고, 헤더(41 dev 42 11)를 그대로 싣는다.
fn request(q: &mut RecordQueue, off: u16, source: u8, sx: &[u8]) {
    const RQ1_SIZE: usize = 12;
    const ADDR: usize = 5;
    if sx.len() != RQ1_SIZE {
        return;
    }
    if !checksum_ok(&sx[ADDR..]) {
        let mut e = Record::new();
        e.command = OP_SYSEX_ERROR;
        e.channel = source << 4;
        e.param1 = 3;
        e.wire_bytes = (RQ1_SIZE + 1) as u8;
        q.push(&e);
        return;
    }
    let middle = sx[ADDR + 1];
    let command = address_opcode(sx[ADDR], middle);
    if command == 0 {
        return;
    }
    let mut r = Record::new();
    r.command = command;
    r.channel = 0x80 | (source << 4) | (middle & 0x0f);
    r.param1 = 0x80 | (RQ1_SIZE as u8 - 1);
    r.param2 = off as u8;
    r.set_payload(&sx[1..]);
    r.wire_bytes = (RQ1_SIZE + 1) as u8;
    q.push(&r);
}

/// 원시 전달: 제조사 바이트부터 끝까지를 그대로 싣는다.
fn raw_transfer(q: &mut RecordQueue, off: u16, cap: u16, source: u8, command: u8, sx: &[u8]) {
    let length = sx.len() - 1;
    if length > MAX_PAYLOAD.min(cap as usize) {
        return;
    }
    let mut r = Record::new();
    r.command = command;
    r.channel = 0x80 | (source << 4);
    r.param1 = length as u8;
    r.param2 = off as u8;
    r.set_payload(&sx[1..]);
    r.wire_bytes = (sx.len() + 1) as u8;
    q.push(&r);
}

/// 롤랜드 DT1: F0 41 dev 42 12 a1 a2 a3 data.. sum. 풀어서 덩어리(<=0x7f)로 나눠 올린다.
fn decoded_transfer(q: &mut RecordQueue, off: u16, cap: u16, source: u8, sx: &[u8]) {
    const ADDR: usize = 5;
    const HEADER: usize = 4;
    // 펌웨어가 받아 주는 최대 크기(00:0daa).
    const MAX_LEN: usize = 0x8a + 7 - 1;
    let src = source << 4;
    if sx.len() < ADDR + 4 {
        return;
    }
    // 체크섬이 안 맞으면 E0(Check Sum Error) 기록.
    if !checksum_ok(&sx[ADDR..]) {
        let mut e = Record::new();
        e.command = OP_SYSEX_ERROR;
        e.channel = src;
        e.param1 = 3;
        e.wire_bytes = (sx.len() + 1).min(255) as u8;
        q.push(&e);
        return;
    }
    let body = sx.len() - ADDR;
    let mut command = sx[ADDR];
    let mut src_bits = src;
    if command < 0x10 {
        command = 0x20;
    }
    // 모듈 B 주소(0x50-0x5f)는 A 주소 + IN B 로 바꾸고 체크섬을 맞춘다.
    let mut address_delta = 0u8;
    if (0x50..=0x5f).contains(&command) {
        command -= 0x10;
        src_bits = 1 << 4;
        address_delta = 0x10;
    }
    let chunk_max = MAX_PAYLOAD.min(cap as usize);
    if chunk_max == 0 {
        return;
    }
    let len = HEADER + body;
    if len > MAX_LEN {
        return;
    }
    let mut staged = [0u8; MAX_LEN];
    staged[HEADER..len].copy_from_slice(&sx[ADDR..]);
    if address_delta != 0 {
        staged[HEADER] = command;
        staged[len - 1] = (staged[len - 1].wrapping_add(address_delta)) & 0x7f;
    }
    // 덩어리가 다 들어갈 자리가 없으면 하나도 올리지 않는다(반쪽 전송 방지).
    let chunks = len.div_ceil(chunk_max);
    if q.free() < chunks {
        q.dropped = q.dropped.wrapping_add(1);
        return;
    }
    let mut sent = 0;
    let mut first = true;
    while sent < len {
        let take = (len - sent).min(chunk_max);
        let more = sent + take < len;
        let mut r = Record::new();
        r.command = if first { command } else { OP_SYSEX_CONTINUE };
        r.channel = 0x80 | src_bits | if more { 0x40 } else { 0 };
        r.param1 = take as u8;
        r.param2 = off as u8;
        r.set_payload(&staged[sent..sent + take]);
        // 선로 비용: 첫 덩어리는 5바이트 머리(헤더 4바이트 대신), 마지막은 F7 하나가 더 붙는다.
        let mut wire = take;
        if first {
            wire += ADDR - HEADER;
        }
        if !more {
            wire += 1;
        }
        r.wire_bytes = wire.min(255) as u8;
        q.push(&r);
        sent += take;
        first = false;
    }
}


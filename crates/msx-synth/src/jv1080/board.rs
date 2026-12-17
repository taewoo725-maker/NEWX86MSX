// made in Kim.T.W. 수정일 : 2026-12-13
//! JV-1080 메인보드(Nu10b)를 GM 음원으로 — SH7034 CPU · 프로그램 롬 · XP 음원 칩 하나 · 게이트 어레이를 묶는다.
//! gearmulator `88emu` 의 `boards/nu10b.cpp` · `nu10b.h` 이식 (GPL-3.0). 웨이브 롬 풀기는 `rom/rom.cpp` 의 `WaveRom`
//! (SC-88 과 같은 `Pcm16` 배선, 우리 [`crate::sc88::descramble`]), MIDI 입력 늦춤은 `synthLib/midiRateLimiter.cpp` 에서 이 보드가 쓰는 만큼.
//! 부품(`sc8850::sh2` 의 SH7034, `sc88::xp`)은 이미 옮겨 둔 것을 쓴다.
//!
//! 주소 지도 (구역 1~4 는 +0x0800_0000 에 16비트 그림자, 펌웨어는 주로 그림자를 쓴다):
//! - 00000000 온칩 ROM 64 KiB · 01000000 DRAM 128 KiB (구역 1 안에서 되풀이) · 02000000 프로그램 롬 1 MiB
//! - 02280000 카드 창 512 KiB (카드 없음, 램처럼) · 02300000 작업 SRAM 64 KiB · 02380000 전지 SRAM 64 KiB
//! - 04000000 XP 레지스터 (0x4000) · 04380000 게이트 어레이 (아래 6비트) · 0FFF0000 온칩 RAM (칩이 그림자를 비춘다)
//!
//! 인터럽트: 게이트 어레이 → IRQ5 (키·100 Hz 제어 틱·1 kHz RTOS 틱), XP 사건 → IRQ7. MIDI 입출력은 CPU 의 SCI0.
//! 화면은 원본처럼 만들지 않는다: DMAC 채널 0 이 외부 요청으로 게이트 어레이의 화면 레지스터에 쓰는 것을 DREQ0 펄스(800 상태에 한 바이트)로 흘려 보낼 뿐이다.
//!
//! 앞면이 없다: 원본처럼 켜는 동안 정해진 시간표로 키를 누른다 (원하면 펌웨어의 공장 초기화, 그다음 SHIFT + PERFORM = GM 모드).
//! 원본은 생성자 안에서 그 시간표를 다 돌리지만, 여기서는 [`Jv1080::render_sample`] 이 표본마다 시간표를 한 걸음씩 밟는다
//! (같은 표본 수에 같은 키, 부르는 쪽이 멈추지 않는다). 다 끝나기 전(`booted() == false`)에 들어온 MIDI 는 줄에 남아 있다가 끝난 뒤 들어간다.
//!
//! 힙이 없다: [`Jv1080`] 은 약 1.4 MiB 라 호출 쪽이 한 번 놓는다 (`new` 는 `const`). 롬(CPU 64 KiB · 프로그램 1 MiB · 풀어 둔 웨이브 8 MiB)은
//! 호출 쪽이 들고 있다가 빌려 준다 ([`BoardRoms`]).
//!
//! 원본과 다른 점:
//! - 스케줄러 대신 보드가 사건 시각(RTOS 틱·제어 틱·화면 DMA)을 들고 그 시각에서 CPU 를 끊어 처리한다 (처리 시각은 같다: 사건 시각 뒤 첫 명령 경계).
//! - MIDI 입력 늦춤은 바이트 줄 하나다 (3125 바이트/초, GM·GS 리셋 뒤 0.05 초 쉼). 원본의 사건 단위 줄·러닝 스테이터스 다시 만들기·
//!   재생 위치 끊김(`transportDiscontinuity`) 처리는 없다 (바이트가 들어온 그대로 간다).
//! - MIDI 출력은 `std::vector` 대신 고정 링 (1024 바이트, 가득 차면 버림).

use super::gate_array::{key, GateArray};
use crate::sc8850::sh2::bus::{CLS_CS1, CLS_CS3, CLS_DRAM};
use crate::sc8850::sh2::m7034::dmac::RS_SHIFT;
use crate::sc8850::sh2::{Host, Machine7034, Pins};
use crate::sc88::descramble::{descramble_block, BLOCK};
use crate::sc88::xp::{PhysicalWaveRomWidth, SerialBus, WaveRoms, Xp, WAVE_CHIP_SELECTS};

/// 표본 속도 (XP 의 24.576 MHz ÷ 768)
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u32 = 20_000_000;
/// 표본 하나에 CPU 상태 625 개
pub const STATES_PER_SAMPLE: u64 = (CPU_CLOCK_HZ / SAMPLE_RATE) as u64;
/// CPU 온칩 롬 크기
pub const CPU_ROM_SIZE: usize = 0x1_0000;
/// 프로그램 롬 크기
pub const PROGRAM_ROM_SIZE: usize = 0x10_0000;
/// 웨이브 롬 칩 하나 (IC 4 개)
pub const WAVE_CHIP_SIZE: usize = 0x20_0000;
/// 웨이브 롬 칩 수
pub const WAVE_CHIPS: usize = 4;
/// 풀어 둔 웨이브 롬 전체
pub const WAVE_SIZE: usize = WAVE_CHIP_SIZE * WAVE_CHIPS;

const DRAM_BASE: u32 = 0x0100_0000;
const DRAM_SIZE: usize = 0x2_0000;
const PROGRAM_BASE: u32 = 0x0200_0000;
const CARD_BASE: u32 = 0x0228_0000;
const CARD_SIZE: usize = 0x8_0000;
const WORK_SRAM_BASE: u32 = 0x0230_0000;
const BATTERY_SRAM_BASE: u32 = 0x0238_0000;
const SRAM_SIZE: usize = 0x1_0000;
const XP_BASE: u32 = 0x0400_0000;
const XP_SIZE: u32 = 0x4000;
const GA_BASE: u32 = 0x0438_0000;
/// 게이트 어레이 칸 (원본 `Bus::kLineSize`)
const GA_LINE: u32 = 0x80;
const ONCHIP_RAM_BASE: u32 = 0x0FFF_0000;
const ONCHIP_RAM_SIZE: usize = 0x1_0000;

const IRQ_GATE_ARRAY: u8 = 5;
const IRQ_XP: u8 = 7;

/// RTOS 틱은 전원부터 돈다. 100 Hz 제어 틱은 LFO 박자이고, 부팅 코드가 처음 3 초 동안은 받을 준비가 안 되어 있다.
const TIMER_TICK_STATES: u64 = (CPU_CLOCK_HZ / 1000) as u64;
const CONTROL_TICK_STATES: u64 = (CPU_CLOCK_HZ / 100) as u64;
const CONTROL_TICK_HOLD_OFF: u64 = 3 * CPU_CLOCK_HZ as u64;
/// 화면 명령 하나에 DREQ0 펄스 하나, 약 40 us
const LCD_DMA_BYTE_STATES: u64 = 800;

/// 앞면은 100 Hz 로 훑는다: 한 번 훑는 동안 닫혀 있어야 누름, 열려 있어야 뗌
const KEY_HOLD: u32 = SAMPLE_RATE * 40 / 1000;
const KEY_GAP: u32 = SAMPLE_RATE * 90 / 1000;

/// AN1 은 백업 전지(펌웨어는 0x1ff~0x2cc 를 받아들임), AN0 은 메모리 카드 전지 (카드 없음)
const BACKUP_BATTERY: u16 = 0x266;

/// MIDI 선 빠르기 (31.25 kbaud = 3125 바이트/초). 3125 / 32000 = 25 / 256 이라 1/256 바이트 단위로 센다.
const MIDI_CREDIT_PER_SAMPLE: u32 = 25;
const MIDI_CREDIT_ONE: u32 = 256;
/// GM·GS 리셋 뒤 쉬는 표본 수 (0.05 초)
const MIDI_RESET_PAUSE: u32 = SAMPLE_RATE / 20;
const MIDI_IN_CAP: usize = 4096;
pub(crate) const MIDI_OUT_CAP: usize = 1024;

const NONE: u64 = u64::MAX;

// ---------------------------------------------------------------------------------------------
// 롬
// ---------------------------------------------------------------------------------------------

/// 보드가 빌려 쓰는 롬 모음
#[derive(Clone, Copy)]
pub struct BoardRoms<'a> {
    /// CPU 온칩 롬 64 KiB
    pub cpu: &'a [u8],
    /// 프로그램 롬 1 MiB
    pub program: &'a [u8],
    /// 풀어 둔 웨이브 롬 8 MiB ([`descramble_waves`])
    pub wave: &'a [u8],
}

impl BoardRoms<'_> {
    /// XP 가 보는 웨이브 롬: 8 MiB 한 덩어리를 칩 선택선 0 에 (원본 `mapWaveRom(0, …, 8 MiB, bits16)`)
    fn waves(&self) -> WaveRoms<'_> {
        let mut cs: [&[u8]; WAVE_CHIP_SELECTS] = [&[]; WAVE_CHIP_SELECTS];
        cs[0] = self.wave;
        WaveRoms { cs }
    }
}

/// 웨이브 롬 칩 4 개(각 2 MiB, 핀 순서 그대로 뜬 것)를 풀어 `out`(8 MiB)에 차례로 놓는다. SC-88 과 같은 배선이라 같은 풀기를 쓴다.
/// 크기가 틀리면 `false`. 1 MiB 덩어리마다 따로 풀리므로 부르는 쪽이 [`descramble_wave_block`] 으로 나눠 해도 된다.
pub fn descramble_waves(chips: [&[u8]; WAVE_CHIPS], out: &mut [u8]) -> bool {
    if out.len() != WAVE_SIZE || chips.iter().any(|c| c.len() != WAVE_CHIP_SIZE) {
        return false;
    }
    for block in 0..WAVE_SIZE / BLOCK {
        if !descramble_wave_block(chips, block, out) {
            return false;
        }
    }
    true
}

/// [`descramble_waves`] 의 한 조각 (`block` = 0..8, 1 MiB 씩)
pub fn descramble_wave_block(chips: [&[u8]; WAVE_CHIPS], block: usize, out: &mut [u8]) -> bool {
    let per_chip = WAVE_CHIP_SIZE / BLOCK;
    let (chip, part) = (block / per_chip, block % per_chip);
    if chip >= WAVE_CHIPS || chips[chip].len() != WAVE_CHIP_SIZE || out.len() != WAVE_SIZE {
        return false;
    }
    let src = &chips[chip][part * BLOCK..(part + 1) * BLOCK];
    let start = block * BLOCK;
    descramble_block(src, &mut out[start..start + BLOCK])
}

// ---------------------------------------------------------------------------------------------
// 작은 도구
// ---------------------------------------------------------------------------------------------

/// 큰 끝 N 바이트 읽기 (범위를 벗어나면 전부 1)
#[inline(always)]
fn be<const N: usize>(s: &[u8], off: usize) -> u32 {
    if off + N > s.len() {
        return u32::MAX >> (32 - 8 * N as u32);
    }
    let mut v = 0u32;
    let mut i = 0;
    while i < N {
        v = (v << 8) | s[off + i] as u32;
        i += 1;
    }
    v
}

/// 큰 끝 N 바이트 쓰기 (범위를 벗어나면 무시)
#[inline(always)]
fn put<const N: usize>(s: &mut [u8], off: usize, v: u32) {
    if off + N > s.len() {
        return;
    }
    let mut i = 0;
    while i < N {
        s[off + i] = (v >> (8 * (N - 1 - i))) as u8;
        i += 1;
    }
}

/// 고정 크기 바이트 링 (가득 차면 새것을 버린다). XV-3080 보드도 쓴다.
pub(crate) struct Ring<const CAP: usize> {
    buf: [u8; CAP],
    head: usize,
    len: usize,
}

impl<const CAP: usize> Ring<CAP> {
    pub(crate) const fn new() -> Self {
        Self { buf: [0; CAP], head: 0, len: 0 }
    }
    pub(crate) fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    pub(crate) fn push(&mut self, v: u8) {
        if self.len < CAP {
            self.buf[(self.head + self.len) % CAP] = v;
            self.len += 1;
        }
    }
    pub(crate) fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let v = self.buf[self.head];
        self.head = (self.head + 1) % CAP;
        self.len -= 1;
        Some(v)
    }
    pub(crate) fn len(&self) -> usize {
        self.len
    }
}

// ---------------------------------------------------------------------------------------------
// MIDI 입력 늦춤 (원본 `MidiRateLimiter`: 3125 바이트/초, 순서 지킴, 리셋 뒤 0.05 초)
// ---------------------------------------------------------------------------------------------

/// 상태 바이트 뒤에 오는 데이터 바이트 수 (F0·F7·실시간은 0)
const fn midi_data_len(st: u8) -> u8 {
    match st & 0xf0 {
        0xc0 | 0xd0 => 1,
        0x80..=0xe0 => 2,
        _ => match st {
            0xf1 | 0xf3 => 1,
            0xf2 => 2,
            _ => 0,
        },
    }
}

struct MidiIn {
    queue: Ring<MIDI_IN_CAP>,
    /// 들어오는 쪽 달리는 상태 (보내는 쪽이 생략한 상태 바이트를 채운다, 0 = 없음)
    in_status: u8,
    /// 모으는 중인 메시지 (상태 + 데이터 최대 2)
    msg: [u8; 3],
    msg_len: u8,
    /// 들어오는 SysEx 안인가 · 줄이 모자라 이 SysEx 를 버리는 중인가 · 앞은 넣고 뒤를 잘랐나
    in_sysex: bool,
    sysex_skip: bool,
    sysex_cut: bool,
    /// 줄(선)에 마지막으로 넣은 채널 상태 (같으면 상태 바이트를 빼고 넣는다 — 원본 `MidiRateLimiter` 의 running status, 0 = 없음)
    wire_status: u8,
    /// 줄이 차서 버린 메시지 수 (메시지째로만 버린다)
    dropped: u32,
    /// 보낼 수 있는 몫 (1/256 바이트)
    credit: u32,
    /// 리셋 뒤 남은 쉼 (표본)
    pause: u32,
    /// 지금 나가는 SysEx 의 앞 11 바이트와 길이 (GM·GS 리셋 알아보기)
    sysex: [u8; 11],
    sysex_len: usize,
    out_sysex: bool,
}

impl MidiIn {
    const fn new() -> Self {
        Self {
            queue: Ring::new(),
            in_status: 0,
            msg: [0; 3],
            msg_len: 0,
            in_sysex: false,
            sysex_skip: false,
            sysex_cut: false,
            wire_status: 0,
            dropped: 0,
            credit: 0,
            pause: 0,
            sysex: [0; 11],
            sysex_len: 0,
            out_sysex: false,
        }
    }

    fn free(&self) -> usize {
        MIDI_IN_CAP - self.queue.len()
    }

    /// 메시지 사이인가 (모으는 메시지도, 들어오는 SysEx 도 없다) — 여기서만 다른 메시지를 끼워 넣을 수 있다
    fn at_boundary(&self) -> bool {
        self.msg_len == 0 && !self.in_sysex
    }

    /// 다 모인 채널·시스템 공통 메시지를 줄에 넣는다. 자리가 모자라면 메시지째 버린다 (반쪽 메시지는 펌웨어의 해석을 어긋나게 한다).
    /// 채널 메시지는 줄의 달리는 상태와 같으면 상태 바이트를 뺀다 (원본 `MidiRateLimiter::beginEvent`).
    fn put_message(&mut self, m: &[u8]) {
        let Some(&st) = m.first() else { return };
        let channel = (0x80..0xf0).contains(&st);
        let skip = usize::from(channel && st == self.wire_status);
        // SysEx 가 잘려 F7 하나를 남겨 둬야 하는 때가 아니어도 한 칸은 실시간 바이트 몫으로 남긴다
        if m.len() - skip >= self.free() {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        for &b in &m[skip..] {
            self.queue.push(b);
        }
        self.wire_status = if channel { st } else { 0 };
    }

    /// 보내는 쪽 바이트 하나 (달리는 상태를 쓴 흐름도 받음). 메시지가 다 모이면 줄에 넣는다
    fn feed(&mut self, b: u8) {
        if b >= 0xf8 {
            // 실시간 바이트는 어디에 끼어도 되고 상태를 바꾸지 않는다
            if self.free() > 1 {
                self.queue.push(b);
            }
            return;
        }
        if self.in_sysex {
            if b < 0x80 {
                if !self.sysex_skip && !self.sysex_cut {
                    if self.free() > 2 {
                        self.queue.push(b);
                    } else {
                        // 남은 자리는 끝 F7 몫: 펌웨어가 SysEx 끝을 보도록 뒤만 자른다 (검사합이 틀려 버려진다)
                        self.sysex_cut = true;
                        self.dropped = self.dropped.saturating_add(1);
                    }
                }
                return;
            }
            self.in_sysex = false;
            if !self.sysex_skip {
                // F7 이 아닌 상태 바이트로 끝나도 줄에는 F7 로 닫는다
                self.queue.push(0xf7);
            }
            if b == 0xf7 {
                return;
            }
        }
        if b >= 0x80 {
            self.msg_len = 0;
            match b {
                0xf0 => {
                    self.in_status = 0;
                    self.in_sysex = true;
                    self.sysex_cut = false;
                    self.wire_status = 0;
                    self.sysex_skip = self.free() <= 2;
                    if self.sysex_skip {
                        self.dropped = self.dropped.saturating_add(1);
                    } else {
                        self.queue.push(0xf0);
                    }
                    return;
                }
                0xf7 => return, // 짝 없는 F7
                _ => {}
            }
            self.in_status = if b < 0xf0 { b } else { 0 };
            self.msg[0] = b;
            self.msg_len = 1;
            if midi_data_len(b) == 0 {
                // F6 같은 데이터 없는 시스템 공통
                self.msg_len = 0;
                self.put_message(&[b]);
            }
            return;
        }
        // 데이터 바이트
        if self.msg_len == 0 {
            if self.in_status == 0 {
                return; // 상태 없는 데이터는 버린다
            }
            self.msg[0] = self.in_status;
            self.msg_len = 1;
        }
        self.msg[usize::from(self.msg_len)] = b;
        self.msg_len += 1;
        if self.msg_len > midi_data_len(self.msg[0]) {
            let m = self.msg;
            let n = usize::from(self.msg_len);
            self.msg_len = 0;
            self.put_message(&m[..n]);
        }
    }

    fn clear(&mut self) {
        *self = Self::new();
    }

    /// 표본 하나만큼 선에 내보낸다. 보낸 바이트마다 `send`.
    fn process_sample(&mut self, send: &mut dyn FnMut(u8)) {
        if self.pause > 0 {
            self.pause -= 1;
            return;
        }
        if self.queue.len() == 0 {
            return;
        }
        self.credit += MIDI_CREDIT_PER_SAMPLE;
        while self.credit >= MIDI_CREDIT_ONE {
            let Some(b) = self.queue.pop() else { break };
            self.credit -= MIDI_CREDIT_ONE;
            self.note_sent(b);
            send(b);
        }
    }

    /// 나간 바이트로 SysEx 를 따라가다 GM 리셋(F0 7E xx 09 xx F7)·GS 리셋(F0 41 xx 42 12 40 00 7F 00 xx F7)이 끝나면 쉼을 건다
    fn note_sent(&mut self, b: u8) {
        if b == 0xf0 {
            self.out_sysex = true;
            self.sysex_len = 0;
        }
        if !self.out_sysex {
            return;
        }
        if self.sysex_len < self.sysex.len() {
            self.sysex[self.sysex_len] = b;
        }
        self.sysex_len += 1;
        if b == 0xf7 {
            self.out_sysex = false;
            let s = &self.sysex;
            let gm = self.sysex_len == 6 && s[1] == 0x7e && s[3] == 0x09;
            let gs = self.sysex_len == 11
                && s[1] == 0x41
                && s[3] == 0x42
                && s[4] == 0x12
                && s[5] == 0x40
                && s[6] == 0
                && s[7] == 0x7f
                && s[8] == 0;
            if gm || gs {
                self.pause = MIDI_RESET_PAUSE;
            }
        } else if b != 0xf0 && (0x80..0xf8).contains(&b) {
            // 다른 상태 바이트가 오면 SysEx 는 끝난 것 (실시간 바이트 F8~FF 는 사이에 끼어도 된다)
            self.out_sysex = false;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 켜는 시간표 (원본 `boot`)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// 표본 n 개를 돈다
    Wait(u32),
    /// 키를 누르거나 뗀다
    Key(u8, bool),
}

/// 키 한 번 누르고 떼기 (원본 `tap`)
macro_rules! tap {
    ($k:expr) => {
        [Step::Key($k, true), Step::Wait(KEY_HOLD), Step::Key($k, false), Step::Wait(KEY_GAP)]
    };
}

/// 펌웨어의 공장 초기화: UTILITY, 오른쪽으로 일곱 쪽 가서 FACTORY, ENTER 로 고르고 ENTER 로 실행.
/// 사용자 메모리는 쓰기 보호로 시작하므로 WRITE=[UTILITY] / CANCEL=[EXIT] 를 묻는다: UTILITY 로 쓰면 COMPLETE, PATCH 로 연주 화면.
const FACTORY_STEPS: usize = 4 + 4 * 7 + 4 + 4 + 1 + 4 + 1 + 4 + 1;
/// `seq` 네 칸을 `s[n..]` 에 넣는다
const fn put4(s: &mut [Step; FACTORY_STEPS], n: usize, seq: [Step; 4]) -> usize {
    let mut i = 0;
    while i < 4 {
        s[n + i] = seq[i];
        i += 1;
    }
    n + 4
}

const fn factory_steps() -> [Step; FACTORY_STEPS] {
    let mut s = [Step::Wait(0); FACTORY_STEPS];
    let mut n = put4(&mut s, 0, tap!(key::UTILITY));
    let mut i = 0;
    while i < 7 {
        n = put4(&mut s, n, tap!(key::CURSOR_RIGHT));
        i += 1;
    }
    n = put4(&mut s, n, tap!(key::ENTER));
    n = put4(&mut s, n, tap!(key::ENTER));
    s[n] = Step::Wait(SAMPLE_RATE * 3 / 2);
    n = put4(&mut s, n + 1, tap!(key::UTILITY));
    s[n] = Step::Wait(SAMPLE_RATE);
    n = put4(&mut s, n + 1, tap!(key::PATCH));
    s[n] = Step::Wait(SAMPLE_RATE * 7 / 10);
    s
}

/// 앞: 4 초 기다림 (제어 틱이 돌고 인트로가 연주 화면으로 넘어갈 때까지 아무것도 누르지 않는다)
const INTRO: [Step; 1] = [Step::Wait(4 * SAMPLE_RATE)];
/// 뒤: SHIFT 를 누른 채 PERFORM = GM 모드
const GM_MODE: [Step; 8] = [
    Step::Key(key::SHIFT, true),
    Step::Wait(KEY_HOLD),
    Step::Key(key::PERFORM, true),
    Step::Wait(KEY_HOLD),
    Step::Key(key::PERFORM, false),
    Step::Wait(KEY_GAP),
    Step::Key(key::SHIFT, false),
    Step::Wait(SAMPLE_RATE),
];
const FACTORY: [Step; FACTORY_STEPS] = factory_steps();

/// 시간표 한 칸을 고른다 (`factory` 이면 공장 초기화를 사이에 넣는다). 끝을 넘으면 `None`.
fn boot_step(factory: bool, index: usize) -> Option<Step> {
    let mut i = index;
    if i < INTRO.len() {
        return Some(INTRO[i]);
    }
    i -= INTRO.len();
    if factory {
        if i < FACTORY.len() {
            return Some(FACTORY[i]);
        }
        i -= FACTORY.len();
    }
    GM_MODE.get(i).copied()
}

/// 시간표 전체 길이 (표본) — 시험·진행 표시용
pub fn boot_samples(factory: bool) -> u64 {
    let mut total = 0u64;
    let mut i = 0;
    while let Some(s) = boot_step(factory, i) {
        if let Step::Wait(n) = s {
            total += u64::from(n);
        }
        i += 1;
    }
    total
}

// ---------------------------------------------------------------------------------------------
// 메모리와 버스
// ---------------------------------------------------------------------------------------------

/// 보드가 가진 램
struct Mem {
    dram: [u8; DRAM_SIZE],
    card: [u8; CARD_SIZE],
    work: [u8; SRAM_SIZE],
    battery: [u8; SRAM_SIZE],
    onchip: [u8; ONCHIP_RAM_SIZE],
}

impl Mem {
    const fn new() -> Self {
        Self {
            dram: [0; DRAM_SIZE],
            card: [0; CARD_SIZE],
            work: [0; SRAM_SIZE],
            battery: [0; SRAM_SIZE],
            onchip: [0; ONCHIP_RAM_SIZE],
        }
    }
}

/// CPU 버스에 붙은 것들 ([`Host`] 를 구현) — 한 번 달릴 때마다 보드의 칸을 빌려 만든다.
/// 칩이 거울·그림자를 본래 주소로 돌려주므로 여기서는 본래 주소만 안다.
struct Bus<'a> {
    ga: &'a mut GateArray,
    mem: &'a mut Mem,
    xp: &'a mut Xp,
    midi_out: &'a mut Ring<MIDI_OUT_CAP>,
    cpu_rom: &'a [u8],
    program: &'a [u8],
    waves: WaveRoms<'a>,
}

impl Bus<'_> {
    #[inline(always)]
    fn read_n<const N: usize>(&mut self, a: u32) -> u32 {
        let lo = a & 0xffff;
        match a >> 16 {
            0x0000 => be::<N>(self.cpu_rom, lo as usize),
            0x0100..=0x0101 => be::<N>(&self.mem.dram, (a - DRAM_BASE) as usize),
            0x0200..=0x020f => be::<N>(self.program, (a - PROGRAM_BASE) as usize),
            0x0228..=0x022f => be::<N>(&self.mem.card, (a - CARD_BASE) as usize),
            0x0230 => be::<N>(&self.mem.work, lo as usize),
            0x0238 => be::<N>(&self.mem.battery, lo as usize),
            0x0400 if lo < XP_SIZE => {
                if N == 1 {
                    return u32::from(self.xp.host_read8(lo as u16, &self.waves));
                }
                // XP 는 16비트 레지스터를 한 번에 읽는다 (긴낱말은 둘)
                let mut v = 0u32;
                let mut i = 0;
                while i < N {
                    v = (v << 16) | u32::from(self.xp.host_read((lo + i as u32) as u16, &self.waves));
                    i += 2;
                }
                v
            }
            0x0438 if lo < GA_LINE => {
                let mut v = 0u32;
                for i in 0..N {
                    v = (v << 8) | u32::from(self.ga.read((lo + i as u32) as u8));
                }
                v
            }
            0x0fff => be::<N>(&self.mem.onchip, (a - ONCHIP_RAM_BASE) as usize),
            _ => u32::MAX >> (32 - 8 * N as u32),
        }
    }

    #[inline(always)]
    fn write_n<const N: usize>(&mut self, a: u32, v: u32) {
        let lo = a & 0xffff;
        match a >> 16 {
            0x0100..=0x0101 => put::<N>(&mut self.mem.dram, (a - DRAM_BASE) as usize, v),
            0x0228..=0x022f => put::<N>(&mut self.mem.card, (a - CARD_BASE) as usize, v),
            0x0230 => put::<N>(&mut self.mem.work, lo as usize, v),
            0x0238 => put::<N>(&mut self.mem.battery, lo as usize, v),
            0x0400 if lo < XP_SIZE => {
                if N == 1 {
                    self.xp.host_write8(lo as u16, v as u8);
                    return;
                }
                let mut i = 0;
                while i < N {
                    self.xp.host_write((lo + i as u32) as u16, (v >> (8 * (N - 2 - i))) as u16);
                    i += 2;
                }
            }
            0x0438 if lo < GA_LINE => {
                for i in 0..N {
                    self.ga.write((lo + i as u32) as u8, (v >> (8 * (N - 1 - i))) as u8);
                }
            }
            0x0fff => put::<N>(&mut self.mem.onchip, (a - ONCHIP_RAM_BASE) as usize, v),
            // 롬·그 밖: 쓰기는 버린다
            _ => {}
        }
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, a: u32) -> u8 {
        self.read_n::<1>(a) as u8
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.write_n::<1>(a, u32::from(v));
    }
    fn read16(&mut self, a: u32) -> u16 {
        self.read_n::<2>(a) as u16
    }
    fn read32(&mut self, a: u32) -> u32 {
        self.read_n::<4>(a)
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.write_n::<2>(a, u32::from(v));
    }
    fn write32(&mut self, a: u32, v: u32) {
        self.write_n::<4>(a, v);
    }
    fn take_pins(&mut self) -> Pins {
        let mut p = Pins::NONE;
        p.irq[IRQ_GATE_ARRAY as usize] = self.ga.take_irq_change();
        p.irq[IRQ_XP as usize] = self.xp.take_irq_change();
        p
    }
    fn serial_tx(&mut self, ch: u8, byte: u8, _mpb: bool, _at: u64) {
        if ch == 0 {
            self.midi_out.push(byte);
        }
    }
    fn adc_sample(&mut self, ch: u8) -> Option<u16> {
        Some(if ch == 1 { BACKUP_BATTERY } else { 0 })
    }
}

/// 보드 칸들을 빌려 [`Bus`] 를 만든다 (`machine` 은 빌리지 않는다)
macro_rules! bus {
    ($s:expr, $roms:expr) => {
        Bus {
            ga: &mut $s.ga,
            mem: &mut $s.mem,
            xp: &mut $s.xp,
            midi_out: &mut $s.midi_out,
            cpu_rom: $roms.cpu,
            program: $roms.program,
            waves: $roms.waves(),
        }
    };
}

/// 보드가 CPU 밖에서 바꾼 IRQ 선을 CPU 에 전한다
fn flush_pins(machine: &mut Machine7034, ga: &mut GateArray, xp: &mut Xp) {
    if let Some(l) = ga.take_irq_change() {
        machine.set_irq_pin(IRQ_GATE_ARRAY, l);
    }
    if let Some(l) = xp.take_irq_change() {
        machine.set_irq_pin(IRQ_XP, l);
    }
}

/// DMAC 채널 0 이 외부 요청 방식으로 게이트 어레이의 화면 레지스터를 목적지로 하고 있나
fn lcd_dma_wanted(machine: &Machine7034) -> bool {
    let d = machine.dmac34();
    if !d.enabled(0) || ((d.chcr(0) >> RS_SHIFT) & 0xf) != 0 {
        return false;
    }
    let target = d.dar(0) & 0x07ff_ffff;
    (GA_BASE..GA_BASE + 0x40).contains(&target)
}

// ---------------------------------------------------------------------------------------------
// 보드
// ---------------------------------------------------------------------------------------------

/// JV-1080 보드 한 장 (GM 모드로 돈다)
pub struct Jv1080 {
    /// SH7034, MCU 모드 2 (온칩 ROM 켬)
    machine: Machine7034,
    xp: Xp,
    ga: GateArray,
    mem: Mem,
    midi_in: MidiIn,
    midi_out: Ring<MIDI_OUT_CAP>,
    timer_due: u64,
    control_due: u64,
    lcd_due: u64,
    cycle_target: u64,
    /// 켜는 시간표: 다음 칸 번호, 지금 기다림의 남은 표본, 공장 초기화를 넣나
    boot_index: usize,
    boot_wait: u32,
    factory_reset: bool,
    booted: bool,
    valid: bool,
}

impl Default for Jv1080 {
    fn default() -> Self {
        Self::new()
    }
}

impl Jv1080 {
    /// 빈 보드. 쓰기 전에 [`Jv1080::setup`] 을 부른다. 크므로 호출 쪽이 한 번 놓는다.
    pub const fn new() -> Self {
        Self {
            machine: Machine7034::new(2),
            xp: Xp::new(),
            ga: GateArray::new(),
            mem: Mem::new(),
            midi_in: MidiIn::new(),
            midi_out: Ring::new(),
            timer_due: NONE,
            control_due: NONE,
            lcd_due: NONE,
            cycle_target: 0,
            boot_index: 0,
            boot_wait: 0,
            factory_reset: true,
            booted: false,
            valid: false,
        }
    }

    /// 버스를 짜고 전원을 켠 뒤 켜는 시간표를 건다 (시간표는 [`Jv1080::render_sample`] 이 밟는다).
    /// 롬 크기가 틀리면 `false`. `factory_reset` 이면 GM 모드 전에 펌웨어의 공장 초기화를 돌린다 (전지 SRAM 이 비어 있을 때 맞는 길, 원본 기본값).
    pub fn setup(&mut self, roms: &BoardRoms<'_>, factory_reset: bool) -> bool {
        if roms.cpu.len() != CPU_ROM_SIZE || roms.program.len() != PROGRAM_ROM_SIZE || roms.wave.len() != WAVE_SIZE {
            return false;
        }
        self.machine.init(2);
        let m = &mut *self.machine;
        m.map_memory(DRAM_BASE, DRAM_SIZE as u32, CLS_DRAM);
        let mut a = DRAM_BASE + DRAM_SIZE as u32;
        while a < DRAM_BASE + 0x0100_0000 {
            m.mirror(a, DRAM_SIZE as u32, DRAM_BASE);
            a += DRAM_SIZE as u32;
        }
        m.map_memory(PROGRAM_BASE, PROGRAM_ROM_SIZE as u32, CLS_CS1);
        // 카드 창·작업 SRAM·전지 SRAM. 카드 꽂이는 비어 있다.
        m.map_memory(CARD_BASE, CARD_SIZE as u32, CLS_CS1);
        m.map_memory(WORK_SRAM_BASE, SRAM_SIZE as u32, CLS_CS1);
        m.map_memory(BATTERY_SRAM_BASE, SRAM_SIZE as u32, CLS_CS1);
        m.map_device(XP_BASE, XP_SIZE, CLS_CS3);
        m.map_device(GA_BASE, GA_LINE, CLS_CS3);
        m.set_noexec(XP_BASE, XP_SIZE, true);
        m.set_noexec(GA_BASE, GA_LINE, true);
        for area in 1..=4u32 {
            m.mirror(0x0800_0000 + area * 0x0100_0000, 0x0100_0000, area * 0x0100_0000);
        }
        m.invalidate_all();

        self.xp.map_wave_rom(0, PhysicalWaveRomWidth::Bits16, 0, 0);
        self.mem = Mem::new();
        self.factory_reset = factory_reset;
        self.valid = true;
        self.reset(roms);
        true
    }

    /// 전원을 다시 넣고 켜는 시간표를 처음부터 (램은 처음으로, 전지 SRAM 은 그대로)
    pub fn reset(&mut self, roms: &BoardRoms<'_>) {
        if !self.valid {
            return;
        }
        {
            let mut bus = bus!(self, roms);
            self.machine.reset(&mut bus);
        }
        // 포트 B 의 카드 감지 입력: 어느 꽂이에도 카드 없음
        self.machine.ports34_set_input_b(0);
        self.xp.reset();
        self.ga.reset();
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);
        self.midi_in.clear();
        self.midi_out.clear();
        self.lcd_due = NONE;
        // CPU 의 상태 계수기는 리셋해도 줄지 않는다: 표본 걸음을 거기에 다시 맞춘다
        self.cycle_target = self.machine.now();
        self.timer_due = self.cycle_target + TIMER_TICK_STATES;
        self.control_due = self.cycle_target + CONTROL_TICK_HOLD_OFF;
        self.boot_index = 0;
        self.boot_wait = 0;
        self.booted = false;
    }

    // ---- 입출력 ------------------------------------------------------------------------

    /// 보드가 쓸 수 있는 상태인가 (`setup` 이 성공했나)
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// 켜는 시간표(GM 모드 고르기)가 끝났나. 그 전에 들어온 MIDI 는 기다린다.
    pub fn booted(&self) -> bool {
        self.booted
    }

    /// CPU 가 지금까지 쓴 상태 수 (리셋해도 줄지 않는다)
    pub fn cycles(&self) -> u64 {
        self.machine.now()
    }

    /// CPU (진단용 읽기)
    pub fn machine(&self) -> &Machine7034 {
        &self.machine
    }

    /// 게이트 어레이 (진단용 읽기)
    pub fn gate_array(&self) -> &GateArray {
        &self.ga
    }

    /// CPU 가 보는 주소의 긴낱말 (진단용; 장치 창을 읽으면 그 장치가 반응하므로 메모리에만 쓴다)
    pub fn debug_read32(&mut self, roms: &BoardRoms<'_>, addr: u32) -> u32 {
        let mut bus = bus!(self, roms);
        self.machine.bus_read32(&mut bus, addr)
    }

    /// 앞면 글자 LCD (읽기 전용 — 소리와 무관)
    pub fn lcd(&self) -> &super::lcd::Lcd {
        self.ga.lcd()
    }

    /// 지금 소리 내는 목소리 수 (읽기 전용)
    pub fn active_voices(&self) -> u8 {
        self.xp.active_voices()
    }

    /// 전지 SRAM 64 KiB (사용자 메모리·설정; 저장하려면 이것을 꺼낸다)
    pub fn battery_sram(&self) -> &[u8] {
        &self.mem.battery
    }

    /// 전지 SRAM 을 되돌린다 (`setup` 뒤, 크기가 64 KiB 가 아니면 무시). 다음 [`Jv1080::reset`] 부터 펌웨어가 본다.
    pub fn load_battery_sram(&mut self, data: &[u8]) {
        if data.len() == SRAM_SIZE {
            self.mem.battery.copy_from_slice(data);
        }
    }

    /// MIDI IN 으로 바이트 하나 (줄에 넣었다가 31.25 kbaud 빠르기로 SCI0 에 들어간다)
    /// 보내는 쪽이 달리는 상태를 쓰든 안 쓰든 받아 메시지째 줄에 넣고, 줄에는 달리는 상태로 줄여 넣는다 (진짜 시퀀서처럼 — 31.25 kbaud 선에 더 많이 실린다).
    /// 줄이 차면 메시지째 버린다 ([`Self::midi_in_dropped`]).
    pub fn midi_in(&mut self, b: u8) {
        if self.valid {
            self.midi_in.feed(b);
        }
    }

    /// 다 모인 채널 메시지 하나를 흐름에 끼워 넣는다 (앞면 손잡이 CC 같은 것). 보내는 쪽 흐름이 메시지 한가운데면 `false` (안 넣음 —
    /// [`Self::midi_in_at_boundary`] 가 참이 된 뒤 다시). 보내는 쪽의 달리는 상태는 건드리지 않는다.
    pub fn midi_in_message(&mut self, m: &[u8]) -> bool {
        if !self.valid {
            return true;
        }
        if !self.midi_in.at_boundary() {
            return false;
        }
        self.midi_in.put_message(m);
        true
    }

    /// 보내는 쪽 흐름이 메시지 사이인가
    pub fn midi_in_at_boundary(&self) -> bool {
        self.midi_in.at_boundary()
    }

    /// 줄이 차서 버린 메시지 수 (켠 뒤 모두)
    pub fn midi_in_dropped(&self) -> u32 {
        self.midi_in.dropped
    }

    /// 아직 SCI0 에 들어가지 않은 MIDI 입력 양
    pub fn midi_in_backlog(&self) -> usize {
        self.midi_in.queue.len()
    }

    /// MIDI OUT 으로 나간 바이트 하나
    pub fn pop_midi_out(&mut self) -> Option<u8> {
        self.midi_out.pop()
    }

    /// 앞면 키 하나 (시간표 밖에서 쓰려면; `code` = 행 * 8 + 열, [`super::gate_array::key`])
    pub fn set_key(&mut self, code: u8, pressed: bool) {
        self.ga.set_key(code, pressed);
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);
    }

    // ---- 표본 ---------------------------------------------------------------------------

    /// 켜는 시간표를 이번 표본 앞까지 밟는다
    fn advance_boot(&mut self) {
        while !self.booted && self.boot_wait == 0 {
            match boot_step(self.factory_reset, self.boot_index) {
                Some(Step::Wait(n)) => self.boot_wait = n,
                Some(Step::Key(k, p)) => self.set_key(k, p),
                None => {
                    self.booted = true;
                    // 켜는 동안 나간 것은 곡과 상관없다
                    self.midi_out.clear();
                }
            }
            self.boot_index += 1;
        }
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값). 롬은 호출마다 빌려 준다.
    pub fn render_sample(&mut self, roms: &BoardRoms<'_>) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.advance_boot();
        if self.booted {
            let mut bus = bus!(self, roms);
            let machine = &mut self.machine;
            self.midi_in.process_sample(&mut |b| machine.sci_receive(&mut bus, 0, b));
        }
        if self.lcd_due == NONE && lcd_dma_wanted(&self.machine) {
            self.lcd_due = self.machine.now() + 1;
        }
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);

        // 표본 하나 = CPU 상태 625 개. 사건(틱 둘·화면 DMA)이 있는 시각에서 CPU 를 끊는다.
        self.cycle_target += STATES_PER_SAMPLE;
        {
            let target = self.cycle_target;
            let mut bus = bus!(self, roms);
            let machine = &mut self.machine;
            let (timer_due, control_due, lcd_due) = (&mut self.timer_due, &mut self.control_due, &mut self.lcd_due);
            loop {
                let now = machine.now();
                if now >= target {
                    break;
                }
                let due = (*timer_due).min(*control_due).min(*lcd_due);
                if due <= now {
                    if *lcd_due == due {
                        *lcd_due = NONE;
                        if lcd_dma_wanted(machine) {
                            machine.set_dreq(0, true);
                            machine.set_dreq(0, false);
                            *lcd_due = due + LCD_DMA_BYTE_STATES;
                        }
                    } else if *control_due == due {
                        bus.ga.control_tick();
                        *control_due = due + CONTROL_TICK_STATES;
                    } else {
                        bus.ga.timer_tick();
                        *timer_due = due + TIMER_TICK_STATES;
                    }
                    flush_pins(machine, bus.ga, bus.xp);
                    continue;
                }
                machine.run(&mut bus, target.min(due) - now);
            }
        }

        self.xp.step(&roms.waves());
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);
        if self.boot_wait > 0 {
            self.boot_wait -= 1;
        }
        let dsp = &self.xp.dsp;
        if dsp.serial_output_count(SerialBus::B) >= 2 {
            let out = dsp.serial_output(SerialBus::B);
            (out[0], out[1])
        } else {
            (0, 0)
        }
    }
}

impl core::fmt::Debug for Jv1080 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Jv1080").field("valid", &self.valid).field("booted", &self.booted).finish_non_exhaustive()
    }
}


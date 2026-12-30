// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8850 보드 — SH7016 CPU · 프로그램/데이터 플래시 · XP 둘 · LSP · 게이트 어레이 · 서브 MCU(USB) · SED1335 화면을 묶는다.
//! gearmulator `88emu` 의 `boards/sc8850.cpp` · `sc8850.h` 이식 (GPL-3.0). 부품(`sh2` · `submcu` · `lcd` · `sc88::xp` · `sc88::lsp`)은 이미 옮겨 둔 것을 쓴다.
//!
//! 주소 지도 (바깥 24비트 + 온칩, 128바이트 칸):
//! - 00000000-0000FFFF 온칩 ROM(CPU 부팅 롬 64 KiB) · 00200000-003FFFFF 프로그램 플래시 1 MiB(윗 절반은 같은 것의 그림자)
//! - 00400000-007FFFFF CS1 램 · 00800000-00BFFFFF CS2 램 · 00C00000-00CFFFFF CS3 램 · 00D00000-00EFFFFF 데이터 플래시 2 MiB · 00F00000-00FFFFFF CS3 그림자
//! - 01000000-0107FFFF 작업 램(DRAM) · FFFFF000-FFFFFBFF 온칩 램
//! - 램 창 안에 박힌 장치: 500000 화면(홀수 = 명령, 짝수 = 데이터) · 540000/580000 USB 우편함 · 5C0000 LSP · 6C0000 게이트 어레이 · A00000/A80000 XP0/XP1
//!
//! 인터럽트: XP0 → IRQ0, XP1 → IRQ1, 게이트 어레이 → IRQ2. 화면 그림은 DMAC 채널 1 이 DREQ1 펄스(16 상태에 한 바이트)로 데이터 포트에 옮긴다.
//!
//! 힙이 없다: [`Sc8850`] 은 약 12 MiB(CS 램 9 MiB + 프로그램 플래시 1 MiB 가 대부분)라 호출 쪽이 한 번 놓는다 (`new` 는 `const`).
//! 롬은 호출 쪽이 들고 있다가 빌려 준다 ([`BoardRoms`]): CPU 부팅 롬 64 KiB, 데이터 플래시 2 MiB(원본도 읽기 전용), 웨이브 롬 32 MiB(풀어 둔 것).
//! 프로그램 플래시 1 MiB 만 보드가 가진다 (원본에서 펌웨어가 지우고 쓰는 곳이라서). [`Sc8850::program_flash`] 로 꺼내 저장할 수 있다.
//!
//! 원본과 다른 점:
//! - 스케줄러 대신 보드가 "다음 사건 시각"(게이트 타이머 둘, 화면 DMA)을 들고 CPU 를 그 시각에서 끊어 처리한다 (처리 시각은 같다: 사건 시각 뒤 첫 명령 경계).
//! - 해독 캐시가 없어 `invalidate_*` 가 필요 없다. 플래시 읽기는 모드에 따라 호스트(이 파일)가 직접 답한다.
//! - 장치가 접근 한 번 안에서 IRQ 선을 내렸다 올리면(`acknowledgeGateIrq` 뒤 곧바로 다음 사건) 핀에는 마지막 값만 전해진다 (레벨 감지에서는 같고, 모서리 감지에서는 모서리 하나가 합쳐진다).
//! - SCI MIDI 출력은 `std::vector` 대신 고정 링(각 1024 바이트, 가득 차면 버림)이다. 서브 MCU 의 MIDI 출력은 `pop_midi_out`.
//! - 두 XP 는 원본처럼 한 칩씩 차례로 돌리고 직렬 입력은 한 표본 늦게 먹인다 (`Xp::step_linked` 는 쓰지 않는다).

#![allow(clippy::needless_range_loop)]

use super::lcd::{Sc8850Lcd, Tc160g22af};
use super::par::{ParRun, SerialRun};
use super::sh2::bus::{CLS_CS0, CLS_CS1, CLS_CS2, CLS_CS3, CLS_DRAM};
use super::sh2::dmac::RS_SHIFT;
use super::sh2::{ChipModel, Host, Machine, Pins};
use super::submcu::{BootProtocol, Sc8850SubMcu};
use crate::sc88::lsp::Lsp;
use crate::sc88::xp::{PhysicalWaveRomWidth, SerialBus, WaveRoms, Xp, WAVE_CHIP_SELECTS};
use core::cell::RefCell;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u32 = 28_224_000;
/// 표본 하나에 CPU 상태 882 개
pub const STATES_PER_SAMPLE: u64 = (CPU_CLOCK_HZ / SAMPLE_RATE) as u64;
/// CPU 부팅 롬 크기
pub const CPU_ROM_SIZE: usize = 0x1_0000;
/// 프로그램 플래시 크기
pub const PROGRAM_ROM_SIZE: usize = 0x10_0000;
/// 프로그램 플래시 지우기 블록
pub const PROGRAM_ERASE_BLOCK: usize = 0x1_0000;
/// 데이터 플래시 크기
pub const DATA_ROM_SIZE: usize = 0x20_0000;
/// 작업 램 크기
pub const WORK_RAM_SIZE: usize = 0x8_0000;
/// CS1 램 크기 (원본 `map_ram(0x400000, 0x400000)`)
pub const CS1_RAM_SIZE: usize = 0x40_0000;
/// CS2 램 크기
pub const CS2_RAM_SIZE: usize = 0x40_0000;
/// CS3 램 크기
pub const CS3_RAM_SIZE: usize = 0x10_0000;
/// 바깥 램 세 칸이 실제로 들고 있는 크기 (각각). 펌웨어가 안 쓰는 칸이라 줄였다 — 밖은 읽으면 0, 쓰면 버림 (`ram_extent` 로 확인)
pub const RAM_KEPT: usize = 0x1_0000;
/// 웨이브 롬 칩 선택선 하나의 크기 (4 MiB, 8 조각 = 32 MiB)
pub const WAVE_CHUNK: usize = 0x40_0000;
/// 웨이브 롬 전체 최소 크기
pub const WAVE_SIZE: usize = 0x200_0000;
/// 화면 폭·높이
pub const LCD_WIDTH: usize = 160;
pub const LCD_HEIGHT: usize = 64;
/// 목소리 제어(100 Hz)·롬 플레이 제어(1 kHz) 속도
const VOICE_CONTROL_RATE: u32 = SAMPLE_RATE / 320;
const ROM_PLAY_CONTROL_RATE: u32 = SAMPLE_RATE / 32;
const PROGRAM_FLASH_BASE: u32 = 0x0020_0000;
const WORK_RAM_BASE: u32 = 0x0100_0000;
/// 화면 DMA: DREQ1 펄스 사이의 상태 수
const LCD_DMA_BYTE_STATES: u64 = 16;
const NONE: u64 = u64::MAX;
const SCI_OUT_CAP: usize = 1024;
const PANEL_QUEUE: usize = 32;

const REG_LCD_COMMAND: u8 = Tc160g22af::REGISTER_LCD_COMMAND;
const REG_LCD_DATA: u8 = Tc160g22af::REGISTER_LCD_DATA;
const REG_IRQ_SOURCE: u8 = Tc160g22af::REGISTER_IRQ_SOURCE;
const REG_ENCODER_DELTA: u8 = Tc160g22af::REGISTER_ENCODER_DELTA;
const REG_KEY_DATA: u8 = Tc160g22af::REGISTER_KEY_DATA;
const GATE_TIMER_ENABLE: [u8; 2] = [0x1a, 0x1b];
const GATE_TIMER_SOURCE: [u8; 2] = [10, 11];
const GATE_TIMER_PERIOD: [u64; 2] =
    [(CPU_CLOCK_HZ / VOICE_CONTROL_RATE) as u64, (CPU_CLOCK_HZ / ROM_PLAY_CONTROL_RATE) as u64];
/// USB 서브 MCU 인터럽트의 게이트 어레이 원인 (받기 = 바깥 1번, 보내기 = 바깥 0번)
const USB_RX_SOURCE: u8 = Tc160g22af::external_irq_source(1);
const USB_TX_SOURCE: u8 = Tc160g22af::external_irq_source(0);

/// 앞면 입력 (서비스 설명서 순서). SW1~SW19 는 다이오드 행렬, 값 누름(`ValuePush`)·미리듣기(`PreviewPush`)는 게이트 어레이 직결 핀이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    Edit = 0,
    PartLeft,
    PartRight,
    Drum,
    Variation,
    Instrument,
    Effects,
    Exit,
    Enter,
    Shift,
    Solo,
    Mute,
    Dec,
    Inc,
    F1,
    F2,
    F3,
    F4,
    InstMap,
    ValuePush,
    PreviewPush,
}

/// 앞면 입력 개수
pub const BUTTON_COUNT: u32 = 21;
const BUTTON_MASK: u32 = (1 << BUTTON_COUNT) - 1;

/// 버튼 비트 (`set_buttons` 용)
pub const fn button_bit(b: Button) -> u32 {
    1 << (b as u8)
}

/// 앞면 LED (`leds()` 의 비트 번호)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Led {
    Edit = 0,
    Drum,
    Effects,
    Shift,
    Solo,
    Mute,
}

/// 앞면 버튼이 게이트 어레이 키 꾸러미에서 차지하는 (SS, PD)
const PANEL_POSITIONS: [(u8, u8); BUTTON_COUNT as usize] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (1, 1),
    (2, 1),
    (3, 1),
    (1, 2),
    (2, 2),
    (3, 2),
    (1, 3),
    (2, 3),
    (3, 3),
    (3, 4),
    (3, 5),
    (0, 4),
    (0, 3),
    (0, 2),
    (0, 1),
    (0, 0),
    (0, 7), // 값 누름 / ENCSW
    (1, 7), // 볼륨 누름: 미리듣기 / VOLSW
];

/// MIDI 가 들어오는 길 (뒷면 선택기가 AN0 에 거는 전압으로 펌웨어가 안다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiTransport {
    Usb,
    Sci,
}

/// 보드가 빌려 쓰는 롬 모음
#[derive(Clone, Copy)]
pub struct BoardRoms<'a> {
    /// CPU 부팅 롬 64 KiB (온칩 ROM)
    pub cpu: &'a [u8],
    /// 데이터 플래시 2 MiB (읽기 전용)
    pub data: &'a [u8],
    /// 웨이브 롬 (칩 선택선마다 4 MiB 조각)
    pub wave: WaveRoms<'a>,
}

impl<'a> BoardRoms<'a> {
    /// `wave` 한 덩어리(풀어 둔 32 MiB)를 4 MiB 씩 8 조각으로 나눈다.
    pub fn new(cpu: &'a [u8], data: &'a [u8], wave: &'a [u8]) -> Self {
        BoardRoms { cpu, data, wave: WaveRoms::from_chunks(wave, WAVE_CHUNK) }
    }

    fn wave_len(&self) -> usize {
        self.wave.cs.iter().map(|c| c.len()).sum()
    }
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

/// 바깥 램 읽기: 우리가 들고 있는 앞부분 밖은 "쓴 적 없는 램"이라 0 (원본은 4 MiB 를 다 들고 있었으나 펌웨어는 앞부분도 안 씀)
#[inline(always)]
fn be_ram<const N: usize>(s: &[u8], off: usize) -> u32 {
    if off + N > s.len() {
        return 0;
    }
    be::<N>(s, off)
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

/// 바이트 링 (가득 차면 새것을 버린다)
struct ByteRing {
    buf: [u8; SCI_OUT_CAP],
    head: usize,
    len: usize,
}

impl ByteRing {
    pub(super) const fn new() -> Self {
        Self { buf: [0; SCI_OUT_CAP], head: 0, len: 0 }
    }
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    fn push(&mut self, v: u8) {
        if self.len < SCI_OUT_CAP {
            self.buf[(self.head + self.len) % SCI_OUT_CAP] = v;
            self.len += 1;
        }
    }
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let v = self.buf[self.head];
        self.head = (self.head + 1) % SCI_OUT_CAP;
        self.len -= 1;
        Some(v)
    }
}

/// 앞면 이벤트 줄 (32 칸, 가득 차면 새것을 버린다)
struct Queue32 {
    buf: [u8; PANEL_QUEUE],
    head: usize,
    len: usize,
}

impl Queue32 {
    pub(super) const fn new() -> Self {
        Self { buf: [0; PANEL_QUEUE], head: 0, len: 0 }
    }
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    fn push(&mut self, v: u8) {
        if self.len < PANEL_QUEUE {
            self.buf[(self.head + self.len) % PANEL_QUEUE] = v;
            self.len += 1;
        }
    }
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let v = self.buf[self.head];
        self.head = (self.head + 1) % PANEL_QUEUE;
        self.len -= 1;
        Some(v)
    }
}

// ---------------------------------------------------------------------------------------------
// 프로그램 플래시 (LH28F800)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum FlashMode {
    ReadArray,
    ReadId,
    ReadStatus,
    EraseSetup,
    ProgramSetup,
    LockSetup,
}

/// 플래시 명령 상태 (내용은 [`Mem::prog`])
pub(super) struct Flash {
    pub(super) mode: FlashMode,
    status: u16,
    pending_address: u32,
    pending_high: u8,
}

impl Flash {
    pub(super) const fn new() -> Self {
        Self { mode: FlashMode::ReadArray, status: 0x0080, pending_address: 0xffff_ffff, pending_high: 0xff }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    /// 한 바이트 읽기. `offset` 은 플래시 안쪽 위치 (1 MiB 로 되풀이)
    pub(super) fn read8(&self, prog: &[u8], offset: usize) -> u8 {
        let offset = offset & (PROGRAM_ROM_SIZE - 1);
        let word: u16 = match self.mode {
            FlashMode::ReadArray => return prog[offset],
            // Sharp LH28F800SGE-L70: 제조사 B0h, 장치 50h
            FlashMode::ReadId => match offset & !1 {
                0 => 0x00b0,
                2 => 0x0050,
                _ => 0xffff,
            },
            FlashMode::ReadStatus | FlashMode::EraseSetup | FlashMode::ProgramSetup | FlashMode::LockSetup => self.status,
        };
        (if offset & 1 != 0 { word } else { word >> 8 }) as u8
    }

    pub(super) fn write8(&mut self, prog: &mut [u8], offset: usize, value: u8) {
        let offset = (offset & (PROGRAM_ROM_SIZE - 1)) as u32;
        if offset & 1 == 0 {
            self.pending_address = offset;
            self.pending_high = value;
            return;
        }
        let even = offset - 1;
        let high = if self.pending_address == even { self.pending_high } else { 0 };
        self.pending_address = 0xffff_ffff;
        self.write_word(prog, even as usize, (u16::from(high) << 8) | u16::from(value));
    }

    fn write_word(&mut self, prog: &mut [u8], offset: usize, value: u16) {
        if self.mode == FlashMode::ProgramSetup {
            // 프로그램은 1 을 0 으로만 바꾼다
            prog[offset] &= (value >> 8) as u8;
            prog[offset + 1] &= value as u8;
            self.status = 0x0080;
            self.mode = FlashMode::ReadStatus;
            return;
        }
        match value as u8 {
            0xff => self.mode = FlashMode::ReadArray,
            0x90 => self.mode = FlashMode::ReadId,
            0x70 => self.mode = FlashMode::ReadStatus,
            0x50 => {
                self.status = 0x0080;
                self.mode = FlashMode::ReadStatus;
            }
            0x20 => self.mode = FlashMode::EraseSetup,
            0x40 => self.mode = FlashMode::ProgramSetup,
            0x60 => self.mode = FlashMode::LockSetup,
            0xd0 => {
                if self.mode == FlashMode::EraseSetup {
                    let block = offset & !(PROGRAM_ERASE_BLOCK - 1);
                    prog[block..block + PROGRAM_ERASE_BLOCK].fill(0xff);
                }
                self.status = 0x0080;
                self.mode = FlashMode::ReadStatus;
            }
            _ => {
                self.status = 0x00a0;
                self.mode = FlashMode::ReadStatus;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 보드의 작은 상태 (게이트 어레이 · 앞면 · 사건 시각 · 핀)
// ---------------------------------------------------------------------------------------------

pub(super) struct Io {
    /// 장치 접근 시각 (`device_time`)
    pub(super) now: u64,
    /// 장치가 바꾼 IRQ 핀 (CPU 쪽에 아직 안 전한 것)
    pub(super) pins: Pins,
    pub(super) gate: Tc160g22af,
    pub(super) gate_irq_pending: bool,
    led_port_written: bool,
    gate_queued: u16,
    panel_buttons: u32,
    panel_cursor: u8,
    panel_events: Queue32,
    encoder_events: Queue32,
    /// 게이트 타이머 둘의 다음 시각 (없으면 NONE)
    pub(super) timer_due: [u64; 2],
    /// 화면 DMA 의 다음 DREQ 시각 (없으면 NONE)
    lcd_dma_due: u64,
    flash: Flash,
    midi_out: [ByteRing; 2],
    /// AN0 에 걸린 전압 (SELV): USB 는 만점, MIDI 는 접지
    selv: u16,
}

impl Io {
    pub(super) const fn new() -> Self {
        Self {
            now: 0,
            pins: Pins::NONE,
            gate: Tc160g22af::new(),
            gate_irq_pending: false,
            led_port_written: false,
            gate_queued: 0,
            panel_buttons: 0,
            panel_cursor: 0,
            panel_events: Queue32::new(),
            encoder_events: Queue32::new(),
            timer_due: [NONE; 2],
            lcd_dma_due: NONE,
            flash: Flash::new(),
            midi_out: [ByteRing::new(), ByteRing::new()],
            selv: 0x03ff,
        }
    }

    /// 전원을 다시 넣은 상태 (A/D 입력 전압(`selv`)은 그대로)
    fn power_cycle(&mut self) {
        let selv = self.selv;
        self.now = 0;
        self.pins = Pins::NONE;
        self.gate.reset();
        self.gate_irq_pending = false;
        self.led_port_written = false;
        self.gate_queued = 0;
        self.panel_buttons = 0;
        self.panel_cursor = 0;
        self.panel_events.clear();
        self.encoder_events.clear();
        self.timer_due = [NONE; 2];
        self.lcd_dma_due = NONE;
        self.flash.reset();
        self.midi_out[0].clear();
        self.midi_out[1].clear();
        self.selv = selv;
    }

    fn set_gate_level(&mut self, level: bool) {
        if self.gate.set_irq_level(level) {
            self.pins.irq[2] = Some(level);
        }
    }

    /// 게이트 어레이 인터럽트 원인을 올린다 (이미 하나가 걸려 있으면 줄 세운다). 원인이 막혀 있으면 `false`.
    pub(super) fn queue_gate_irq(&mut self, source: u8) -> bool {
        if source < Tc160g22af::IRQ_SOURCE_COUNT && self.gate.read(0x10 + u16::from(source)) == 0 {
            return false;
        }
        if self.gate_irq_pending {
            self.gate_queued |= 1u16 << source;
            return true;
        }
        self.gate.write(u16::from(REG_IRQ_SOURCE), source);
        self.gate_irq_pending = true;
        self.set_gate_level(true);
        true
    }

    fn acknowledge_gate_irq(&mut self) {
        self.gate_irq_pending = false;
        self.set_gate_level(false);
        if let Some(p) = self.panel_events.pop() {
            self.gate.write(u16::from(REG_KEY_DATA), p);
            self.queue_gate_irq(Tc160g22af::IRQ_SOURCE_KEY);
            return;
        }
        if let Some(d) = self.encoder_events.pop() {
            self.gate.write(u16::from(REG_ENCODER_DELTA), d);
            self.queue_gate_irq(Tc160g22af::IRQ_SOURCE_ENCODER);
            return;
        }
        if self.gate_queued != 0 {
            let source = self.gate_queued.trailing_zeros() as u8;
            self.gate_queued &= !(1u16 << source);
            self.queue_gate_irq(source);
        }
    }

    pub(super) fn gate_read(&mut self, reg: u8) -> u8 {
        let r = u16::from(reg);
        if reg == REG_KEY_DATA {
            if self.gate_irq_pending && self.gate.read(u16::from(REG_IRQ_SOURCE)) == Tc160g22af::IRQ_SOURCE_KEY {
                let v = self.gate.read(r);
                self.acknowledge_gate_irq();
                return v;
            }
            // IRQ 를 켜기 전 부팅 스캔은 사건 꾸러미가 아니라 차례로 돌아가는 행렬 위치를 기대한다
            return if self.gate_irq_pending { self.gate.read(r) } else { self.panel_event() };
        }
        if reg == REG_ENCODER_DELTA
            && self.gate_irq_pending
            && self.gate.read(u16::from(REG_IRQ_SOURCE)) == Tc160g22af::IRQ_SOURCE_ENCODER
        {
            let v = self.gate.read(r);
            self.acknowledge_gate_irq();
            return v;
        }
        if reg == REG_IRQ_SOURCE {
            let v = if self.gate_irq_pending { self.gate.read(r) } else { 0 };
            if self.gate_irq_pending && v != 0 && v != 1 {
                self.acknowledge_gate_irq();
            }
            return v;
        }
        self.gate.read(r)
    }

    /// 쓰기. USB 인터럽트를 다시 시도해야 하면 `true`
    pub(super) fn gate_write(&mut self, reg: u8, val: u8) -> bool {
        self.gate.write(u16::from(reg), val);
        if reg == REG_LCD_COMMAND || reg == REG_LCD_DATA {
            self.led_port_written = true;
        }
        // 0 이 아닌 쓰기는 부팅 순서에 맞춘 어림이다 (원인마다 따로 허용하는 것으로 확인된 것은 아니다). 원인 10·11 이 목소리 제어·롬 플레이.
        for t in 0..2 {
            if reg == GATE_TIMER_ENABLE[t] && val != 0 {
                self.arm_gate_timer(t);
            }
        }
        reg == 0x12 || reg == 0x13
    }

    fn arm_gate_timer(&mut self, t: usize) {
        if self.timer_due[t] == NONE {
            self.timer_due[t] = self.now + GATE_TIMER_PERIOD[t];
        }
    }

    pub(super) fn gate_timer_fired(&mut self, t: usize, when: u64) {
        self.timer_due[t] = NONE;
        if self.gate.read(u16::from(GATE_TIMER_ENABLE[t])) == 0 {
            return; // 꺼짐: 다시 쓸 때까지 선다
        }
        self.queue_gate_irq(GATE_TIMER_SOURCE[t]);
        self.timer_due[t] = when + GATE_TIMER_PERIOD[t];
    }

    fn queue_panel_event(&mut self, index: u32, pressed: bool) {
        if self.gate.read(0x10) == 0 {
            return;
        }
        let (ss, pd) = PANEL_POSITIONS[index as usize];
        let direct = pd == 7;
        let packet = (if pressed == direct { 0x80 } else { 0x00 }) | (ss << 3) | pd;
        if self.gate_irq_pending {
            self.panel_events.push(packet);
            return;
        }
        self.gate.write(u16::from(REG_KEY_DATA), packet);
        self.queue_gate_irq(Tc160g22af::IRQ_SOURCE_KEY);
    }

    pub(super) fn set_button(&mut self, index: u32, pressed: bool) {
        if index >= BUTTON_COUNT {
            return;
        }
        let mask = 1u32 << index;
        if ((self.panel_buttons & mask) != 0) == pressed {
            return;
        }
        if pressed {
            self.panel_buttons |= mask;
        } else {
            self.panel_buttons &= !mask;
        }
        self.queue_panel_event(index, pressed);
    }

    pub(super) fn set_buttons(&mut self, bitmap: u32) {
        let next = bitmap & BUTTON_MASK;
        let changed = next ^ self.panel_buttons;
        self.panel_buttons = next;
        for index in 0..BUTTON_COUNT {
            if changed & (1 << index) != 0 {
                self.queue_panel_event(index, next & (1 << index) != 0);
            }
        }
    }

    pub(super) fn turn_encoder(&mut self, delta: i8) {
        if delta == 0 || self.gate.read(0x11) == 0 {
            return;
        }
        if self.gate_irq_pending {
            self.encoder_events.push(delta as u8);
            return;
        }
        self.gate.write(u16::from(REG_ENCODER_DELTA), delta as u8);
        self.queue_gate_irq(Tc160g22af::IRQ_SOURCE_ENCODER);
    }

    pub(super) fn leds(&self) -> u8 {
        if !self.led_port_written {
            return 0;
        }
        let data = self.gate.read(u16::from(REG_LCD_DATA));
        let command = self.gate.read(u16::from(REG_LCD_COMMAND));
        let bit = |port: u8, port_bit: u8, led: Led| if port & (1 << port_bit) != 0 { 0u8 } else { 1u8 << (led as u8) };
        bit(data, 0, Led::Edit)
            | bit(data, 1, Led::Drum)
            | bit(data, 2, Led::Effects)
            | bit(command, 2, Led::Shift)
            | bit(command, 0, Led::Solo)
            | bit(command, 1, Led::Mute)
    }

    /// 부팅 스캔용: 행렬 위치를 하나씩 돌려가며 눌림 상태를 꾸러미로 만든다.
    /// 꾸러미: 위 비트 7 = 놓임(1)/눌림(0), 비트 6..3 = SS, 비트 2..0 = PD. 직결 핀(PD 7)은 반대 극성.
    fn panel_event(&mut self) -> u8 {
        let mut scan = [0x7fu8, 0x7f, 0xff, 0xff];
        for index in 0..BUTTON_COUNT as usize {
            if self.panel_buttons & (1 << index) != 0 {
                let (ss, pd) = PANEL_POSITIONS[index];
                if pd == 7 {
                    scan[ss as usize] |= 0x80;
                } else {
                    scan[ss as usize] &= !(1u8 << pd);
                }
            }
        }
        let index = self.panel_cursor;
        self.panel_cursor = (self.panel_cursor + 1) & 31;
        let ss = index >> 3;
        let pd = index & 7;
        let released = scan[ss as usize] & (1 << pd) != 0;
        (if released { 0x80 } else { 0x00 }) | (ss << 3) | pd
    }
}

/// 서브 MCU 인터럽트를 게이트 어레이에 올릴 일이 남았으면 올린다
fn kick_usb(usb: &mut Sc8850SubMcu, io: &mut Io) {
    if !usb.needs_kick() {
        return;
    }
    let io = RefCell::new(io);
    usb.kick_interrupts(&mut || io.borrow_mut().queue_gate_irq(USB_RX_SOURCE), &mut || {
        io.borrow_mut().queue_gate_irq(USB_TX_SOURCE)
    });
}

// ---------------------------------------------------------------------------------------------
// 메모리와 버스
// ---------------------------------------------------------------------------------------------

/// 보드가 가진 램과 프로그램 플래시
struct Mem {
    prog: [u8; PROGRAM_ROM_SIZE],
    cs1: [u8; RAM_KEPT],
    cs2: [u8; RAM_KEPT],
    cs3: [u8; RAM_KEPT],
    work: [u8; WORK_RAM_SIZE],
    onchip: [u8; 0xC00],
}

impl Mem {
    pub(super) const fn new() -> Self {
        Self {
            prog: [0xff; PROGRAM_ROM_SIZE],
            cs1: [0; RAM_KEPT],
            cs2: [0; RAM_KEPT],
            cs3: [0; RAM_KEPT],
            work: [0; WORK_RAM_SIZE],
            onchip: [0; 0xC00],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dev {
    None,
    Lcd,
    Usb,
    Lsp,
    Ga,
    Xp(usize),
}

/// CS1·CS2 램 창 안에서 `a` 가 어느 장치 칸인지
#[inline]
fn dev_at(a: u32) -> Dev {
    let lo = a & 0xffff;
    match a >> 16 {
        0x50 if lo < 0x80 => Dev::Lcd,
        0x54 | 0x58 if lo < 0x80 => Dev::Usb,
        0x5c if lo < 0x80 => Dev::Lsp,
        0x6c if lo < 0x80 => Dev::Ga,
        0xa0 if lo < 0x4000 => Dev::Xp(0),
        0xa8 if lo < 0x4000 => Dev::Xp(1),
        _ => Dev::None,
    }
}

/// CPU 버스에 붙은 것들 ([`Host`] 를 구현) — 한 번 달릴 때마다 보드의 칸을 빌려 만든다
struct Bus<'a> {
    io: &'a mut Io,
    mem: &'a mut Mem,
    xp: &'a mut [Xp; 2],
    lsp: &'a mut Lsp,
    lcd: &'a mut Sc8850Lcd,
    usb: &'a mut Sc8850SubMcu,
    cpu_rom: &'a [u8],
    data: &'a [u8],
    waves: WaveRoms<'a>,
}

impl Bus<'_> {
    fn xp_irq(&mut self, n: usize) {
        if let Some(l) = self.xp[n].take_irq_change() {
            self.io.pins.irq[n] = Some(l);
        }
    }

    fn kick(&mut self) {
        kick_usb(self.usb, self.io);
    }

    fn dev_read8(&mut self, d: Dev, a: u32) -> u8 {
        match d {
            Dev::Lcd => {
                if a & 1 != 0 {
                    0
                } else {
                    self.lcd.read_data()
                }
            }
            Dev::Usb => {
                let v = self.usb.host_read(a);
                self.kick();
                v
            }
            Dev::Lsp => self.lsp.host_read((a & 0xf) as u16),
            Dev::Ga => self.io.gate_read(a as u8),
            Dev::Xp(n) => {
                let v = self.xp[n].host_read8(a as u16, &self.waves);
                self.xp_irq(n);
                v
            }
            Dev::None => 0xff,
        }
    }

    fn dev_write8(&mut self, d: Dev, a: u32, v: u8) {
        match d {
            Dev::Lcd => {
                if a & 1 != 0 {
                    self.lcd.write_command(v);
                } else {
                    self.lcd.write_data(v);
                }
            }
            Dev::Usb => {
                self.usb.host_write(a, v);
                self.kick();
            }
            Dev::Lsp => self.lsp.host_write((a & 0xf) as u16, v),
            Dev::Ga => {
                if self.io.gate_write(a as u8, v) {
                    self.kick();
                }
            }
            Dev::Xp(n) => {
                self.xp[n].host_write8(a as u16, v);
                self.xp_irq(n);
            }
            Dev::None => {}
        }
    }

    fn dev_read<const N: usize>(&mut self, d: Dev, a: u32) -> u32 {
        if let (Dev::Xp(n), true) = (d, N >= 2) {
            // XP 는 16비트 레지스터를 한 번에 읽는다 (긴낱말은 둘)
            let mut v = 0u32;
            let mut i = 0;
            while i < N {
                let w = self.xp[n].host_read((a + i as u32) as u16, &self.waves);
                self.xp_irq(n);
                v = (v << 16) | u32::from(w);
                i += 2;
            }
            return v;
        }
        let mut v = 0u32;
        for i in 0..N {
            v = (v << 8) | u32::from(self.dev_read8(d, a + i as u32));
        }
        v
    }

    fn dev_write<const N: usize>(&mut self, d: Dev, a: u32, val: u32) {
        if let (Dev::Xp(n), true) = (d, N >= 2) {
            let mut i = 0;
            while i < N {
                let w = (val >> (8 * (N - 2 - i))) as u16;
                self.xp[n].host_write((a + i as u32) as u16, w);
                self.xp_irq(n);
                i += 2;
            }
            return;
        }
        for i in 0..N {
            self.dev_write8(d, a + i as u32, (val >> (8 * (N - 1 - i))) as u8);
        }
    }

    #[inline(always)]
    fn read_n<const N: usize>(&mut self, a: u32) -> u32 {
        match a >> 16 {
            0x0000 => be::<N>(self.cpu_rom, a as usize),
            0x0020..=0x003f => {
                if self.io.flash.mode == FlashMode::ReadArray {
                    be::<N>(&self.mem.prog, (a - PROGRAM_FLASH_BASE) as usize & (PROGRAM_ROM_SIZE - 1))
                } else {
                    let mut v = 0u32;
                    for i in 0..N {
                        let off = (a - PROGRAM_FLASH_BASE) as usize + i;
                        v = (v << 8) | u32::from(self.io.flash.read8(&self.mem.prog, off));
                    }
                    v
                }
            }
            0x0040..=0x00bf => match dev_at(a) {
                Dev::None => {
                    let ram: &[u8] = if a < 0x80_0000 { &self.mem.cs1 } else { &self.mem.cs2 };
                    be_ram::<N>(ram, (a & 0x3f_ffff) as usize)
                }
                d => self.dev_read::<N>(d, a),
            },
            0x00c0..=0x00cf | 0x00f0..=0x00ff => be_ram::<N>(&self.mem.cs3, (a & 0xf_ffff) as usize),
            0x00d0..=0x00ef => be::<N>(self.data, (a - 0xd0_0000) as usize),
            0x0100..=0x0107 => be::<N>(&self.mem.work, (a & 0x7_ffff) as usize),
            0xffff => be::<N>(&self.mem.onchip, a.wrapping_sub(0xffff_f000) as usize),
            _ => u32::MAX >> (32 - 8 * N as u32),
        }
    }

    #[inline(always)]
    fn write_n<const N: usize>(&mut self, a: u32, v: u32) {
        match a >> 16 {
            0x0020..=0x003f => {
                for i in 0..N {
                    let off = (a - PROGRAM_FLASH_BASE) as usize + i;
                    self.io.flash.write8(&mut self.mem.prog, off, (v >> (8 * (N - 1 - i))) as u8);
                }
            }
            0x0040..=0x00bf => match dev_at(a) {
                Dev::None => {
                    let ram: &mut [u8] = if a < 0x80_0000 { &mut self.mem.cs1 } else { &mut self.mem.cs2 };
                    put::<N>(ram, (a & 0x3f_ffff) as usize, v);
                }
                d => self.dev_write::<N>(d, a, v),
            },
            0x00c0..=0x00cf | 0x00f0..=0x00ff => put::<N>(&mut self.mem.cs3, (a & 0xf_ffff) as usize, v),
            0x0100..=0x0107 => put::<N>(&mut self.mem.work, (a & 0x7_ffff) as usize, v),
            0xffff => put::<N>(&mut self.mem.onchip, a.wrapping_sub(0xffff_f000) as usize, v),
            // 온칩 ROM·데이터 플래시(ROM)·그 밖: 쓰기는 버린다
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
    fn device_time(&mut self, now: u64) {
        self.io.now = now;
    }
    fn take_pins(&mut self) -> Pins {
        core::mem::replace(&mut self.io.pins, Pins::NONE)
    }
    fn serial_tx(&mut self, ch: u8, byte: u8, _mpb: bool, _at: u64) {
        // MIDI OUT 2 = SCI0, MIDI OUT 1 = SCI1
        self.io.midi_out[usize::from(ch & 1)].push(byte);
    }
    fn adc_sample(&mut self, ch: u8) -> Option<u16> {
        if ch == 0 {
            Some(self.io.selv)
        } else {
            None
        }
    }
}

/// 보드 칸들을 빌려 [`Bus`] 를 만든다 (`machine` 은 빌리지 않는다)
macro_rules! bus {
    ($s:expr, $roms:expr) => {
        Bus {
            io: &mut $s.io,
            mem: &mut $s.mem,
            xp: &mut $s.xp,
            lsp: &mut $s.lsp,
            lcd: &mut $s.lcd,
            usb: &mut $s.usb,
            cpu_rom: $roms.cpu,
            data: $roms.data,
            waves: $roms.wave,
        }
    };
}

/// 모은 핀 변화를 CPU 에 전한다 (CPU 가 안 돌 때 보드가 바꾼 것)
fn flush_pins(machine: &mut Machine, io: &mut Io) {
    if io.pins == Pins::NONE {
        return;
    }
    let p = core::mem::replace(&mut io.pins, Pins::NONE);
    for n in 0..8 {
        if let Some(low) = p.irq[n] {
            machine.set_irq_pin(n as u8, low);
        }
    }
}

/// DMAC 채널 1 이 외부 요청 방식으로 화면 데이터 포트를 목적지로 하고 있나
fn lcd_dma_wanted(machine: &Machine) -> bool {
    let rs = (machine.dmac_chcr(1) >> RS_SHIFT) & 0xf; // 0, 2, 3 = 외부 요청
    machine.dmac_enabled(1) && (rs == 0 || rs == 2 || rs == 3) && machine.dmac_dar(1) == 0x0050_0000
}

/// SC-8850 보드 한 장
pub struct Sc8850 {
    machine: Machine,
    xp: [Xp; 2],
    lsp: Lsp,
    lcd: Sc8850Lcd,
    usb: Sc8850SubMcu,
    io: Io,
    mem: Mem,
    xp_enabled: [bool; 2],
    lsp_enabled: bool,
    xp0_sdia: [i32; 8],
    xp0_sdib: [i32; 2],
    xp1_sdia: [i32; 8],
    cycle_target: u64,
    midi_transport: MidiTransport,
    valid: bool,
}

impl Default for Sc8850 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc8850 {
    /// 빈 보드. 쓰기 전에 [`Sc8850::setup`] 을 부른다. 약 3 MiB 라서 호출 쪽이 한 번 놓는다.
    pub const fn new() -> Self {
        Self {
            machine: Machine::new(),
            xp: [Xp::new(), Xp::new()],
            lsp: Lsp::new(),
            lcd: Sc8850Lcd::new(),
            usb: Sc8850SubMcu::new(BootProtocol::Sc8850),
            io: Io::new(),
            mem: Mem::new(),
            xp_enabled: [false; 2],
            lsp_enabled: true,
            xp0_sdia: [0; 8],
            xp0_sdib: [0; 2],
            xp1_sdia: [0; 8],
            cycle_target: 0,
            midi_transport: MidiTransport::Usb,
            valid: false,
        }
    }

    /// 버스를 짜고 전원을 켠다. `program` = 프로그램 플래시 1 MiB 의 처음 내용 (복사해 둔다).
    /// 롬 크기가 틀리면 `false`. `factory_reset` 이면 원본처럼 "SHIFT + PART<" 로 초기화를 한 번 돌린 뒤(약 10 초어치 표본, 두 XP 는 쉼) 다시 부팅한다.
    pub fn setup(&mut self, roms: &BoardRoms<'_>, program: &[u8], factory_reset: bool) -> bool {
        if roms.cpu.len() != CPU_ROM_SIZE || program.len() != PROGRAM_ROM_SIZE || roms.data.len() != DATA_ROM_SIZE {
            return false;
        }
        self.mem.prog.copy_from_slice(program);
        self.machine.init(ChipModel::Sh7016, 2);
        let m = &mut self.machine;
        // 프로그램 플래시: CS0 의 2 MiB 창 (윗 절반은 같은 것의 그림자)
        m.map_memory(PROGRAM_FLASH_BASE, 0x20_0000, CLS_CS0);
        m.map_memory(0x0040_0000, 0x40_0000, CLS_CS1);
        m.map_memory(0x0080_0000, 0x40_0000, CLS_CS2);
        m.map_memory(0x00c0_0000, 0x10_0000, CLS_CS3);
        // 데이터 플래시 (읽기 전용) · CS3 의 윗 그림자
        m.map_memory(0x00d0_0000, 0x20_0000, CLS_CS3);
        m.map_memory(0x00f0_0000, 0x10_0000, CLS_CS3);
        m.map_memory(WORK_RAM_BASE, WORK_RAM_SIZE as u32, CLS_DRAM);
        // 램 창 안에 박힌 장치들
        m.map_device(0x0050_0000, 0x80, CLS_CS1);
        m.map_device(0x0054_0000, 0x80, CLS_CS1);
        m.map_device(0x0058_0000, 0x80, CLS_CS1);
        m.map_device(0x005c_0000, 0x80, CLS_CS1);
        m.map_device(0x006c_0000, 0x80, CLS_CS1);
        m.map_device(0x00a0_0000, 0x4000, CLS_CS2);
        m.map_device(0x00a8_0000, 0x4000, CLS_CS2);
        m.invalidate_all();

        let have_wave = roms.wave_len() > 0;
        if roms.wave_len() >= WAVE_SIZE {
            for xp in self.xp.iter_mut() {
                for cs in 0..WAVE_CHIP_SELECTS {
                    xp.map_wave_rom(cs, PhysicalWaveRomWidth::Bits16, 2, 0);
                }
            }
        }
        self.xp_enabled = [have_wave, have_wave];
        self.valid = true;
        self.reset(roms);
        if factory_reset {
            self.run_factory_reset(roms);
        }
        true
    }

    /// 전원을 다시 넣는다 (프로그램 플래시와 램 내용은 그대로, 나머지는 처음으로)
    pub fn power_cycle(&mut self, roms: &BoardRoms<'_>) {
        if !self.valid {
            return;
        }
        for xp in self.xp.iter_mut() {
            xp.reset();
            let _ = xp.take_irq_change();
        }
        self.lsp.clear();
        self.lcd.reset();
        self.io.power_cycle();
        self.usb.reset();
        self.xp0_sdia = [0; 8];
        self.xp0_sdib = [0; 2];
        self.xp1_sdia = [0; 8];
        {
            let mut bus = bus!(self, roms);
            self.machine.reset(&mut bus);
        }
        self.io.pins = Pins::NONE;
        self.set_midi_transport(self.midi_transport);
    }

    /// 전원을 다시 넣고 표본 걸음 시각을 CPU 시각에 맞춘다
    pub fn reset(&mut self, roms: &BoardRoms<'_>) {
        self.power_cycle(roms);
        // CPU 의 상태 계수기는 리셋해도 줄지 않는다: 표본 걸음을 거기에 다시 맞춘다
        self.cycle_target = self.machine.now();
    }

    /// 공장 초기화: SHIFT 를 누른 채 PART< 를 누르고("Initialize Sure?") ENTER 로 실행. 두 XP 와 LSP 는 쉰다 (듣는 이가 없다).
    fn run_factory_reset(&mut self, roms: &BoardRoms<'_>) {
        if !self.valid {
            return;
        }
        const BOOT_WAIT: u32 = 8 * SAMPLE_RATE;
        const MODIFIER_LEAD: u32 = SAMPLE_RATE / 20; // 50 ms
        const CHORD_HOLD: u32 = SAMPLE_RATE / 10; // 100 ms
        const KEY_GAP: u32 = SAMPLE_RATE / 4; // 250 ms
        const EXECUTE_HOLD: u32 = SAMPLE_RATE / 10; // 100 ms
        const EXECUTE_SETTLE: u32 = 2 * SAMPLE_RATE;

        let xp_enabled = self.xp_enabled;
        let lsp_enabled = self.lsp_enabled;
        self.xp_enabled = [false, false];
        self.lsp_enabled = false;

        self.run_samples(roms, BOOT_WAIT);
        self.set_button(Button::Shift, true);
        self.run_samples(roms, MODIFIER_LEAD);
        self.set_button(Button::PartLeft, true);
        self.run_samples(roms, CHORD_HOLD);
        self.set_button(Button::PartLeft, false);
        self.run_samples(roms, MODIFIER_LEAD);
        self.set_button(Button::Shift, false);
        self.run_samples(roms, KEY_GAP);

        self.set_button(Button::Enter, true);
        self.run_samples(roms, EXECUTE_HOLD);
        self.set_button(Button::Enter, false);
        self.run_samples(roms, EXECUTE_SETTLE);

        self.xp_enabled = xp_enabled;
        self.lsp_enabled = lsp_enabled;

        // 새로 초기화된 프로그램 플래시 설정으로 다시 부팅
        self.reset(roms);
    }

    fn run_samples(&mut self, roms: &BoardRoms<'_>, n: u32) {
        for _ in 0..n {
            self.render_sample(roms);
        }
    }

    // ---- 입출력 ------------------------------------------------------------------------

    /// 보드가 쓸 수 있는 상태인가 (`setup` 이 성공했나)
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// CPU 가 지금까지 쓴 상태 수 (리셋해도 줄지 않는다)
    pub fn cycles(&self) -> u64 {
        self.machine.now()
    }

    /// 앞면 화면
    pub fn lcd(&self) -> &Sc8850Lcd {
        &self.lcd
    }

    /// 화면을 160x64 흑백 그림(한 점에 한 바이트, 0/1)으로 그린다. `out` 은 `LCD_WIDTH * LCD_HEIGHT` 바이트 이상.
    pub fn render_lcd(&self, out: &mut [u8]) {
        self.lcd.render_mono(out);
    }

    /// 게이트 어레이 (읽기)
    pub fn gate_array(&self) -> &Tc160g22af {
        &self.io.gate
    }

    /// 앞면 LED (켜짐 = 1, [`Led`] 비트 순서). 펌웨어가 LED 포트를 쓰기 전에는 0.
    /// LED 는 게이트 어레이의 쓰지 않는 화면 포트로 몬다 (낮을 때 켜짐): EDIT·DRUM·EFFECTS 는 0x39 비트 0~2, SHIFT·SOLO·MUTE 는 0x38 비트 2·0·1.
    pub fn leds(&self) -> u8 {
        self.io.leds()
    }

    /// 지금 소리 내는 목소리 수 (XP 두 칩 합, 읽기 전용)
    pub fn active_voices(&self) -> u8 {
        self.xp[0].active_voices().saturating_add(self.xp[1].active_voices())
    }

    /// 프로그램 플래시 내용 (공장 초기화·펌웨어 설정이 쓴 것을 저장하려면 이것을 꺼낸다)
    pub fn program_flash(&self) -> &[u8] {
        &self.mem.prog
    }

    /// 램 네 곳(CS1, CS2, CS3, 작업 램)에서 0 이 아닌 마지막 바이트의 위치 + 1 (쓴 적이 없으면 0). 램 크기를 줄여도 되는지 재는 용도.
    pub fn ram_extent(&self) -> [usize; 4] {
        let ext = |s: &[u8]| s.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
        [ext(&self.mem.cs1), ext(&self.mem.cs2), ext(&self.mem.cs3), ext(&self.mem.work)]
    }

    /// 앞면 버튼 하나
    pub fn set_button(&mut self, b: Button, pressed: bool) {
        self.io.set_button(u32::from(b as u8), pressed);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// 앞면 버튼 번호(0..21)로
    pub fn set_button_index(&mut self, index: u32, pressed: bool) {
        self.io.set_button(index, pressed);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// 앞면 버튼 비트판 (눌림 = 1, [`button_bit`] 순서)
    pub fn set_buttons(&mut self, bitmap: u32) {
        self.io.set_buttons(bitmap);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// 값 다이얼
    pub fn turn_encoder(&mut self, delta: i8) {
        self.io.turn_encoder(delta);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// MIDI 가 들어오는 길을 바꾼다 (USB 는 AN0 만점, MIDI 는 접지: 펌웨어는 부팅 때 읽는다)
    pub fn set_midi_transport(&mut self, t: MidiTransport) {
        self.midi_transport = t;
        self.io.selv = if t == MidiTransport::Usb { 0x03ff } else { 0 };
    }

    /// 지금 길
    pub fn midi_transport(&self) -> MidiTransport {
        self.midi_transport
    }

    /// 진짜 MIDI 단자(SCI `port` 0/1)로 한 바이트
    pub fn midi_in(&mut self, port: u8, value: u8) {
        if !self.valid {
            return;
        }
        let empty = BoardRoms { cpu: &[], data: &[], wave: WaveRoms::EMPTY };
        // SCI 가 부르는 호스트 쪽은 직렬 송신 알림뿐이라 롬이 필요 없다
        let mut bus = bus!(self, empty);
        self.machine.sci_receive_byte(&mut bus, usize::from(port & 1), value, false, false, false);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// USB-MIDI 가상 케이블 `cable`(0~3, 파트 묶음 A~D)로 MIDI 바이트들
    pub fn usb_midi_in(&mut self, cable: u8, data: &[u8]) {
        self.usb.midi_in_cable(cable, data);
        kick_usb(&mut self.usb, &mut self.io);
        flush_pins(&mut self.machine, &mut self.io);
    }

    /// 케이블 0 으로
    pub fn usb_midi_in0(&mut self, data: &[u8]) {
        self.usb_midi_in(0, data);
    }

    /// MIDI 바이트를 더 받을 자리가 있나 (없으면 버려짐)
    pub fn midi_room(&self) -> bool {
        self.usb.midi_room()
    }

    /// SH 가 아직 안 읽어 간 USB 입력 양
    pub fn midi_in_backlog(&self) -> usize {
        self.usb.input_backlog()
    }

    /// USB 로 나가는 MIDI 메시지 하나 `(케이블, 길이)` (SysEx 는 F0..F7 전체)
    pub fn pop_midi_out(&mut self, out: &mut [u8]) -> Option<(u8, usize)> {
        self.usb.pop_midi_out(out)
    }

    /// 진짜 MIDI OUT 으로 나간 바이트 하나 (SCI0 = OUT 2 를 먼저, 그다음 SCI1 = OUT 1)
    pub fn pop_physical_midi_out(&mut self) -> Option<u8> {
        self.io.midi_out[0].pop().or_else(|| self.io.midi_out[1].pop())
    }

    /// 두 XP 를 돌릴지 (둘 다 같이)
    pub fn set_xp_enabled(&mut self, on: bool) {
        self.xp_enabled = [on, on];
    }

    /// LSP 를 돌릴지
    pub fn set_lsp_enabled(&mut self, on: bool) {
        self.lsp_enabled = on;
    }

    // ---- 표본 ---------------------------------------------------------------------------

    /// 작업 램의 긴낱말 (범위 밖은 0)
    fn work_ram_read32(&self, addr: u32) -> u32 {
        let end = WORK_RAM_BASE + WORK_RAM_SIZE as u32;
        if addr < WORK_RAM_BASE || addr.wrapping_add(3) >= end {
            return 0;
        }
        be::<4>(&self.mem.work, (addr - WORK_RAM_BASE) as usize)
    }

    /// 서브 MCU(USB) 보내기 요청: 펌웨어 USB 일꾼이 쓰는 RTOS 큐 5번에 읽을 것이 있을 때만
    fn tick_usb(&mut self) {
        if !self.usb.ready() {
            return;
        }
        // 큐 표 기준은 0x105334c, 항목 폭 0x68, 읽기·쓰기 위치는 +0x10/+0x12. 두 위치가 다를 때만 원인 2 를 요청하면 놀 때 IRQ 폭풍이 없다.
        let table = self.work_ram_read32(0x0105_334c);
        let queue = table.wrapping_add(5 * 0x68);
        let end = WORK_RAM_BASE + WORK_RAM_SIZE as u32;
        if table < WORK_RAM_BASE || queue.wrapping_add(0x15) >= end {
            return;
        }
        let data = self.work_ram_read32(queue + 0x0c);
        let indices = self.work_ram_read32(queue + 0x10);
        let read_index = (indices >> 16) as u16;
        let write_index = indices as u16;
        let capacity = (self.work_ram_read32(queue + 0x14) >> 16) as u16;
        if data < WORK_RAM_BASE || data >= end || capacity == 0 || read_index >= capacity || write_index >= capacity {
            return;
        }
        if read_index != write_index {
            self.usb.request_transmit();
            kick_usb(&mut self.usb, &mut self.io);
        }
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값). 롬은 호출마다 빌려 준다. 늘 혼자(차례로) 한다.
    pub fn render_sample(&mut self, roms: &BoardRoms<'_>) -> (i32, i32) {
        self.render_sample_par(roms, &SerialRun)
    }

    /// [`Sc8850::render_sample`] 과 같되 두 XP 의 한 표본을 `par` 로 나란히 돌린다. 결과는 비트까지 같다.
    pub fn render_sample_par(&mut self, roms: &BoardRoms<'_>, par: &dyn ParRun) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.usb.tick();
        kick_usb(&mut self.usb, &mut self.io);
        self.tick_usb();
        if self.io.lcd_dma_due == NONE && lcd_dma_wanted(&self.machine) {
            self.io.lcd_dma_due = self.machine.now() + 1;
        }
        flush_pins(&mut self.machine, &mut self.io);

        // 표본 하나 = CPU 상태 882 개. 사건(게이트 타이머·화면 DMA)이 있는 시각에서 CPU 를 끊는다.
        self.cycle_target += STATES_PER_SAMPLE;
        {
            let target = self.cycle_target;
            let mut bus = bus!(self, roms);
            let machine = &mut self.machine;
            loop {
                let now = machine.now();
                if now >= target {
                    break;
                }
                let mut due = bus.io.lcd_dma_due;
                let mut which = 2usize;
                for t in 0..2 {
                    if bus.io.timer_due[t] < due {
                        due = bus.io.timer_due[t];
                        which = t;
                    }
                }
                if due <= now {
                    match which {
                        2 => {
                            bus.io.lcd_dma_due = NONE;
                            if lcd_dma_wanted(machine) {
                                machine.dmac_set_dreq(1, true);
                                machine.dmac_set_dreq(1, false);
                                bus.io.lcd_dma_due = due + LCD_DMA_BYTE_STATES;
                            }
                        }
                        t => bus.io.gate_timer_fired(t, due),
                    }
                    flush_pins(machine, bus.io);
                    continue;
                }
                machine.run(&mut bus, target.min(due) - now);
            }
        }

        self.lcd.flush();
        self.xp[0].dsp.set_serial_input(SerialBus::A, &self.xp0_sdia);
        self.xp[0].dsp.set_serial_input(SerialBus::B, &self.xp0_sdib);
        self.xp[1].dsp.set_serial_input(SerialBus::A, &self.xp1_sdia);
        // 같은 표본의 XP0(+LSP) 와 XP1 은 서로 만지는 값이 없다 (직렬 낱말은 한 표본씩 늦춰 건넨다). 그래서 나란히 돌려도 비트가 같다.
        // XP0 는 보조 칩. SDOC 두 낱말(반 걸음)이 LSP 로 간다. 붙들린 SDIB 마디는 오른쪽을 슬롯 0, 왼쪽을 슬롯 128 에서 되돌려 받는다.
        // XP 는 낱말을 위 18비트로 보내고 LSP 는 그 18비트를 받는다 (0x3932 = 0x0010).
        const SEND_BITS: i32 = !0x3f;
        let [x0, x1] = &mut self.xp;
        let [en0, en1] = self.xp_enabled;
        let lsp_enabled = self.lsp_enabled;
        let lsp = &mut self.lsp;
        let wave = &roms.wave;
        let mut lsp_out = (0i32, 0i32);
        {
            // 일꾼 쪽: XP0 한 표본 + LSP. LSP 는 이번 표본의 XP0 출력을 받으므로 같은 쪽에서 이어 한다.
            let mut job = || {
                if en0 {
                    x0.step(wave);
                }
                let sdoc = x0.dsp.serial_output(SerialBus::C);
                if lsp_enabled && x0.dsp.serial_output_count(SerialBus::C) >= 2 {
                    lsp_out = lsp.process((sdoc[0] & SEND_BITS, sdoc[1] & SEND_BITS));
                }
            };
            let mut main = || {
                if en1 {
                    x1.step(wave);
                }
            };
            if en0 && en1 {
                par.par2(&mut job, &mut main);
            } else {
                job();
                main();
            }
        }
        if self.xp_enabled[0]
            && let Some(l) = self.xp[0].take_irq_change()
        {
            self.machine.set_irq_pin(0, l);
        }
        if self.xp_enabled[1]
            && let Some(l) = self.xp[1].take_irq_change()
        {
            self.machine.set_irq_pin(1, l);
        }

        // LSP 결과는 비트 31~8 에 있고 XP 의 받는 마디는 부호 있는 24비트다 (Pro 의 SDIA 되돌림과 같은 8비트 정렬)
        self.xp0_sdib = [lsp_out.0 >> 8, lsp_out.1 >> 8];
        {
            let n = self.xp[1].dsp.serial_output_count(SerialBus::A);
            let words = self.xp[1].dsp.serial_output(SerialBus::A);
            for (i, w) in self.xp0_sdia.iter_mut().enumerate() {
                *w = if n > i { words[i] } else { 0 };
            }
        }
        // XP1 은 DAC/마스터 칩: 경계 흐름 전체를 차려 준다
        {
            let n = self.xp[0].dsp.serial_output_count(SerialBus::A);
            let words = self.xp[0].dsp.serial_output(SerialBus::A);
            for (i, w) in self.xp1_sdia.iter_mut().enumerate() {
                *w = if n > i { words[i] } else { 0 };
            }
        }
        let dsp = &self.xp[1].dsp;
        if self.xp_enabled[1] && dsp.serial_output_count(SerialBus::C) >= 2 {
            let out = dsp.serial_output(SerialBus::C);
            (out[0], out[1])
        } else {
            (0, 0)
        }
    }
}

impl core::fmt::Debug for Sc8850 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc8850").field("valid", &self.valid).finish_non_exhaustive()
    }
}

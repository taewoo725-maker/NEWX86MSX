// made in Kim.T.W. 수정일 : 2026-12-13
//! MV-30 보드 — 80C196KB CPU · HG62E33B08F 게이트 어레이 · 램 512 KiB · 부트 롬 16 KiB · LP → TVF → RCC 소리 · uPD72068 플로피 ·
//! T6963C LCD · TC23SC060 앞면판. gearmulator `88emu` 의 `boards/mv30.cpp` 이식 (GPL-3.0).
//!
//! 운영체제는 롬이 아니라 시스템 디스크(720 KiB)에 있다: 부트 롬이 플로피 제어기와 게이트 어레이 DMA 로 램에 읽어 들인다.
//! 이 진짜 부팅을 그대로 돌린다 (약 19 초 — 부트 롬이 4.6 초 기다린 뒤 6 초 동안 읽고, OS 가 램을 살피고 다시 기다린 뒤 앞면판 훑기를 켠다).
//! 한 번에 오래 막지 않도록 [`Mv30::boot_step`] 으로 조금씩 나눠 돌린다.
//!
//! 힙이 없다: 보드는 약 1.4 MiB 라 호출 쪽이 한 번 놓는다 (`new` 는 `const`). 롬(부트 16 KiB · 디스크 720 KiB · 풀어 둔 웨이브 4 MiB ·
//! LCD 글꼴 1 KiB)은 호출 쪽이 들고 있다가 [`Roms`] 로 빌려 준다.
//!
//! 메모리 지도 (게이트 어레이 뱅크, 물리 = 뱅크 × 0x400 + 창 안 주소):
//! 뱅크 000-3FF 램 (512 KiB 꽂힘) · 400-77F 주변 장치 쪽 (부트 롬은 474 를 고름) · 780- 부트 롬 (16 KiB 반복).
//! 주변 장치 쪽 (474 기준): +0000 RCC · +0800/0801 앞면판 색인/데이터 · +1000/1001 FDC 상태/FIFO · +1800 LP · +2800/2802 LCD · +3000 TVF.
//! CPU 핀: EXTINT(P0.7) = LP 인터럽트, EXTINT1(P2.2) = 게이트 어레이. P0.5/P0.6 = 다이얼 방향/사건 (HSO2 낮음이 지움), ACH0 = P1.0-2 로 고른 페이더,
//! P1.3 = 출력 막음, P2.3 = 디스크 바뀜, P2.5 = 펌웨어의 TC, HSI0 = 발 스위치, HSI1/2 = 카드 B/A (높음 = 빔). MIDI 는 CPU 직렬 포트.
//!
//! 원본과 다른 점:
//! - 원본은 CPU 의 버스 장치 콜백으로 게이트 어레이·포트 출력 훅을 바로 부른다. 여기서는 MCS-96 의 "뱅크 모드"
//!   ([`Mcs96::enable_code_banks`])가 포트 1·2·HSO 가 바뀐 명령 뒤에 멈추고 보드가 따라간다 (같은 순서, 다음 명령 전).
//! - MIDI 입력: 원본(88emu)은 크기 제한 없는 줄을 3125 B/s 로 넣는다. 여기서는 16 KiB 고리에 **메시지 단위로만** 받는다
//!   (넘치면 메시지 통째로 버리고 [`Mv30::midi_dropped`] 에 센다 — 메시지 도중에 끊기는 일이 없다). 러닝 스테이터스는 풀어서 넣는다.
//!   OS 가 MIDI 를 받기 전(부팅 중)에는 줄에서 기다린다 (원본 OS 는 그동안 받은 것을 버린다). 시스템 익스클루시브는 MV-30 소리 쪽이
//!   보지 않으므로(설명서 6-35) 받지 않는다. Nuked-SC55-P256 의 88emu 연결(바이트를 잃지 않는 줄, 메시지 단위 전달)과 같은 생각이다.
//! - 카드 슬롯·테이프 싱크·메트로놈·아날로그 출력단은 없다 (원본도 카드 말고는 없음).

use crate::cm32p::lp::Lp;
use crate::cm32p::mcs96::{Host, Mcs96, Pins, Variant, OUT_HSO, OUT_PORT1, OUT_PORT2};
use crate::cm32p::rcc::Rcc;

use super::fdc::{self, Fdc, Taken};
use super::gate::{self, Gate};
use super::lcd::{self, Lcd};
use super::tvf::Tvf;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 발진 (12 MHz)
pub const CPU_CLOCK: u32 = 12_000_000;
/// CPU 상태 속도 (발진 2 주기 = 상태 하나)
pub const CPU_STATE_RATE: u32 = CPU_CLOCK / 2;
const STATES_PER_US: u32 = CPU_STATE_RATE / 1_000_000;
/// 램 크기
pub const RAM_SIZE: usize = 0x8_0000;
/// 부트 롬 크기
pub const BOOT_SIZE: usize = 0x4000;
/// 시스템 디스크 크기
pub const DISK_SIZE: usize = fdc::DISK_SIZE;
/// 풀어 둔 웨이브 공간 크기 (LP 가 보는 4 MiB)
pub const WAVE_SPACE: usize = 0x40_0000;
/// 웨이브 롬 하나 크기
pub const WAVE_SIZE: usize = 0x8_0000;
/// 웨이브 롬 A~F 가 놓이는 자리 (0x280000·0x380000 은 카드 자리)
pub const WAVE_BASE: [usize; 6] = [0x00_0000, 0x10_0000, 0x20_0000, 0x30_0000, 0x08_0000, 0x18_0000];
/// 페이더 최대값
pub const FADER_MAX: u16 = 0x3ff;
/// 부팅을 포기하는 에뮬레이션 시간 (초)
pub const BOOT_LIMIT_SECONDS: u32 = 40;

const RAM_BANKS: u16 = 0x400;
const IO_BANK: i32 = 0x474;
const IRQ_PANEL: u32 = 1;
const IRQ_FDC: u32 = 2;
const PANEL_TICK_SAMPLES: u32 = SAMPLE_RATE / 1000;
/// OS 의 모드 바이트 (OS 1.08·1.091 모두 데이터 뱅크 0A1 의 0x61B5): 0 = 시작 중, 0xFF = 화면 바꾸는 중
const OS_MODE_ADDRESS: usize = 0xa1 * 0x400 + (0x61b5 - 0x4000);
/// MIDI 선 속도 (바이트/초)
const MIDI_RATE: u32 = 3125;
/// MIDI 입력 고리 크기 (2 의 거듭제곱)
const MIDI_IN: usize = 16 * 1024;
const MIDI_OUT: usize = 256;

/// 곡 메모리의 파트 설정 (Play 화면이 보여 주는 배열, OS 1.08·1.091 같은 자리 — 원본이 MIDI 로 바꿔 보며 찾음)
const PART_TIMBRE: usize = 0x2defd;
const PART_OUTPUT: usize = 0x2df06;
const PART_LEVEL: usize = 0x2df0f;
const PART_PAN: usize = 0x2df18;
const PART_VOICE_RESERVE: usize = 0x2df21;
const PART_CHANNEL: usize = 0x2df2a;
const TIMBRES: usize = 0x2df32;
const TIMBRE_SIZE: usize = 0x38;

/// 앞면 스위치 번호 (TC23SC060 이 알리는 대로: 훑기 줄 × 8 + 칸). [`Mv30::set_buttons`] 의 비트 번호
pub mod button {
    pub const PATTERN_EDIT: u8 = 0;
    pub const UP: u8 = 2;
    pub const ENTER: u8 = 3;
    pub const CTRL: u8 = 4;
    pub const NUM0: u8 = 5;
    pub const TRACK1: u8 = 6;
    pub const JUMP: u8 = 7;
    pub const TRACK_EDIT: u8 = 8;
    pub const LEFT: u8 = 10;
    pub const NUM3: u8 = 11;
    pub const COMPU: u8 = 12;
    pub const NUM2: u8 = 13;
    pub const TRACK2: u8 = 14;
    pub const F1: u8 = 15;
    pub const SYSTEM: u8 = 16;
    pub const RIGHT: u8 = 18;
    pub const NUM6: u8 = 19;
    pub const MANUAL: u8 = 20;
    pub const NUM5: u8 = 21;
    pub const TRACK3: u8 = 22;
    pub const F2: u8 = 23;
    pub const DISK: u8 = 24;
    pub const DOWN: u8 = 26;
    pub const NUM9: u8 = 27;
    pub const SONG_SELECT: u8 = 28;
    pub const NUM8: u8 = 29;
    pub const TRACK4: u8 = 30;
    pub const F3: u8 = 31;
    pub const PATTERN_MICROSCOPE: u8 = 32;
    pub const PATTERN_REAL_TIME: u8 = 33;
    pub const INSERT: u8 = 34;
    pub const RECORD: u8 = 35;
    pub const STATUS: u8 = 36;
    pub const NUM1: u8 = 37;
    pub const TRACK5: u8 = 38;
    pub const F4: u8 = 39;
    pub const TRACK_MICROSCOPE: u8 = 40;
    pub const TRACK_REAL_TIME: u8 = 41;
    pub const DELETE: u8 = 42;
    pub const MEASURE_DEC: u8 = 43;
    pub const LOCATE: u8 = 44;
    pub const NUM4: u8 = 45;
    pub const TRACK6: u8 = 46;
    pub const F5: u8 = 47;
    pub const TIMBRE_EDIT: u8 = 48;
    pub const COMPU_MIX: u8 = 49;
    pub const START_STOP: u8 = 51;
    pub const MARK: u8 = 52;
    pub const NUM7: u8 = 53;
    pub const TRACK7: u8 = 54;
    pub const EXIT: u8 = 55;
    pub const CHAIN_LOAD: u8 = 56;
    pub const PLAY: u8 = 57;
    pub const MEASURE_INC: u8 = 59;
    pub const TEMPO: u8 = 60;
    pub const SHIFT: u8 = 61;
    pub const TRACK8: u8 = 62;
}

/// 빌려 주는 롬
#[derive(Clone, Copy)]
pub struct Roms<'a> {
    /// 부트 롬 16 KiB (`mv30_boot_1.03.bin`)
    pub boot: &'a [u8],
    /// 시스템 디스크 720 KiB (`mv30_system_1.091.img` 또는 1.08)
    pub disk: &'a [u8],
    /// 풀어 둔 웨이브 공간 4 MiB ([`descramble_wave`])
    pub waves: &'a [u8],
    /// T6963C CG 롬 1 KiB (`mv30_lcd_font.bin`, 없으면 빈 조각 — 롬 글자가 빈칸)
    pub font: &'a [u8],
}

/// 웨이브 롬 `index`(0~5 = A~F; A~C 는 CM-32P 의 웨이브 롬 셋과 같은 칩) 를 풀어 공간에 놓는다. 공간은 먼저 0xFF 로 채워 둘 것.
pub fn descramble_wave(index: usize, raw: &[u8], space: &mut [u8]) -> bool {
    index < 6 && space.len() >= WAVE_SPACE && crate::cm32p::wave::descramble_at(raw, WAVE_BASE[index], space)
}

/// 파트 하나 (곡 메모리에서 읽은 값)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Part {
    /// 0~127 = 음색 1~128, 0x80 = 리듬 음색
    pub timbre: u8,
    /// 0~4: Dry · Rev · Cho · Dir1 · Dir2
    pub output: u8,
    pub level: u8,
    /// -7 (7L) ~ 7 (R7)
    pub pan: i8,
    pub voice_reserve: u8,
    /// 0~15, 그 위 = 받는 채널 없음
    pub channel: u8,
}

/// 리듬 음색 값
pub const RHYTHM_TIMBRE: u8 = 0x80;

/// 바이트 고리 줄
#[derive(Clone)]
struct Ring<const N: usize> {
    buf: [u8; N],
    r: usize,
    w: usize,
}

impl<const N: usize> Ring<N> {
    const fn new() -> Self {
        Self { buf: [0; N], r: 0, w: 0 }
    }
    fn clear(&mut self) {
        self.r = 0;
        self.w = 0;
    }
    fn len(&self) -> usize {
        self.w.wrapping_sub(self.r)
    }
    fn room(&self) -> usize {
        N - self.len()
    }
    fn push(&mut self, b: u8) {
        if self.len() < N {
            self.buf[self.w & (N - 1)] = b;
            self.w = self.w.wrapping_add(1);
        }
    }
    fn pop(&mut self) -> Option<u8> {
        if self.r == self.w {
            return None;
        }
        let b = self.buf[self.r & (N - 1)];
        self.r = self.r.wrapping_add(1);
        Some(b)
    }
}

/// MIDI 바이트를 메시지로 모으는 것 (러닝 스테이터스를 풀어 완성된 메시지만 내준다)
#[derive(Clone, Copy)]
struct Assembler {
    status: u8,
    data: [u8; 2],
    have: u8,
    in_sysex: bool,
}

impl Assembler {
    const fn new() -> Self {
        Self { status: 0, data: [0; 2], have: 0, in_sysex: false }
    }

    fn data_len(status: u8) -> u8 {
        match status & 0xf0 {
            0xc0 | 0xd0 => 1,
            0x80..=0xe0 => 2,
            _ => match status {
                0xf1 | 0xf3 => 1,
                0xf2 => 2,
                _ => 0,
            },
        }
    }

    /// 바이트 하나. 메시지가 완성되면 (길이, 바이트) 를 돌려준다
    fn feed(&mut self, b: u8) -> Option<(usize, [u8; 3])> {
        if b >= 0xf8 {
            return Some((1, [b, 0, 0])); // 실시간: 어디서나 홀로
        }
        if b == 0xf0 {
            self.in_sysex = true;
            self.status = 0;
            return None;
        }
        if b & 0x80 != 0 {
            self.in_sysex = false;
            if b == 0xf7 {
                return None;
            }
            self.have = 0;
            if b >= 0xf0 {
                self.status = 0; // 시스템 공통은 러닝 스테이터스를 지운다
                let n = Self::data_len(b);
                if n == 0 {
                    return Some((1, [b, 0, 0]));
                }
                self.status = b;
                return None;
            }
            self.status = b;
            return None;
        }
        if self.in_sysex || self.status == 0 {
            return None; // 시스템 익스클루시브 몸통·상태 없는 데이터는 버림
        }
        self.data[usize::from(self.have)] = b;
        self.have += 1;
        let n = Self::data_len(self.status);
        if self.have < n {
            return None;
        }
        self.have = 0;
        let msg = [self.status, self.data[0], self.data[1]];
        if self.status >= 0xf0 {
            self.status = 0;
        }
        Some((1 + usize::from(n), msg))
    }
}

/// CPU 밖의 장치 전부 (버스가 빌려 쓴다)
struct Dev {
    ram: [u8; RAM_SIZE],
    /// 명령을 해독한 적 있는 램 줄 (128 바이트)
    code_lines: [u64; RAM_SIZE / 128 / 64],
    fetch: bool,
    gate: Gate,
    lp: Lp,
    tvf: Tvf,
    rcc: Rcc,
    lp_regs: [u8; 0x100],
    rcc_delay: [i32; 4],
    fdc: Fdc,
    tc_line: bool,
    lcd: Lcd,
    // TC23SC060
    panel: [u8; 0x80],
    panel_index: u8,
    keys: [u8; 8],
    keys_prev: [u8; 8],
    key_fifo: [u8; 16],
    key_head: u8,
    key_count: u8,
    panel_irq: bool,
    /// OS 가 앞면판 훑기를 켰다 (보드가 PC 로 OS 인지 본다)
    scan_on_pending: bool,
    // 페이더·다이얼·발 스위치
    faders: [u16; 8],
    fader_select: u8,
    dial_pending: i32,
    enc_event: bool,
    enc_negative: bool,
    enc_clear: bool,
    lp_irq: bool,
    output_mute: bool,
    midi_out: Ring<MIDI_OUT>,
    // 핀 알림
    pins: Pins,
    dirty: bool,
}

impl Dev {
    const fn new() -> Self {
        Self {
            ram: [0; RAM_SIZE],
            code_lines: [0; RAM_SIZE / 128 / 64],
            fetch: false,
            gate: Gate::new(),
            lp: Lp::new(),
            tvf: Tvf::new(true),
            rcc: Rcc::new(),
            lp_regs: [0; 0x100],
            rcc_delay: [0; 4],
            fdc: Fdc::new(STATES_PER_US, 250_000),
            tc_line: false,
            lcd: Lcd::new(),
            panel: [0; 0x80],
            panel_index: 0,
            keys: [0; 8],
            keys_prev: [0; 8],
            key_fifo: [0; 16],
            key_head: 0,
            key_count: 0,
            panel_irq: false,
            scan_on_pending: false,
            faders: [FADER_MAX; 8],
            fader_select: 0,
            dial_pending: 0,
            enc_event: false,
            enc_negative: false,
            enc_clear: false,
            lp_irq: false,
            output_mute: true,
            midi_out: Ring::new(),
            pins: Pins::NONE,
            dirty: false,
        }
    }

    fn port0(&self) -> u8 {
        // ACH0 은 고른 페이더를 가운데와 비교해 디지털로도 읽힌다
        let mut v = if self.faders[usize::from(self.fader_select)] >= 0x200 { 0x01 } else { 0 };
        if self.enc_negative {
            v |= 0x20;
        }
        if self.enc_event {
            v |= 0x40;
        }
        if self.lp_irq {
            v |= 0x80;
        }
        v
    }

    fn port2(&self) -> u8 {
        // P2.2 = 게이트 어레이 INT, P2.3 = 디스크 바뀜 (디스크는 늘 꽂혀 있어 0)
        if self.gate.irq() { 0xf7 } else { 0xf3 }
    }

    /// 바뀐 핀을 모아 가져간다
    fn take_pins(&mut self) -> Pins {
        if !self.dirty {
            return Pins::NONE;
        }
        self.dirty = false;
        let mut p = core::mem::replace(&mut self.pins, Pins::NONE);
        if self.gate.line_changed {
            self.gate.line_changed = false;
            p.ext1 = Some((core::mem::take(&mut self.gate.line_rose), self.gate.irq()));
            p.port2 = Some(self.port2());
        }
        if self.gate.banks_dirty {
            self.gate.banks_dirty = false;
            p.code_banks = Some(self.gate.code_banks());
        }
        p
    }

    fn lp_pins(&mut self) {
        let rearm = self.lp.take_irq_rearm();
        self.lp_irq = self.lp.irq_level();
        self.pins.ext0 = Some((rearm, self.lp_irq));
        self.pins.port0 = Some(self.port0());
        self.dirty = true;
    }

    fn gate_touched(&mut self) {
        if self.gate.line_changed || self.gate.banks_dirty {
            self.dirty = true;
        }
    }

    fn fdc_irq(&mut self) {
        if self.fdc.take_irq_fell() {
            self.gate.set_source(IRQ_FDC, false);
        }
        let l = self.fdc.irq();
        self.gate.set_source(IRQ_FDC, l);
        self.gate_touched();
    }

    #[inline]
    fn mark_fetch(&mut self, physical: usize) {
        let l = physical >> 7;
        self.code_lines[l >> 6] |= 1 << (l & 63);
    }

    /// 램 쓰기: 해독한 적 있는 줄이면 CPU 에 알린다 (그 줄 표시는 지움)
    #[inline]
    fn note_ram_write(&mut self, physical: usize) -> bool {
        let l = physical >> 7;
        let bit = 1u64 << (l & 63);
        if self.code_lines[l >> 6] & bit == 0 {
            return false;
        }
        self.code_lines[l >> 6] &= !bit;
        true
    }

    fn update_panel_irq(&mut self) {
        let l = self.panel_irq && self.panel[0x70] & 0x80 != 0;
        self.gate.set_source(IRQ_PANEL, l);
        self.gate_touched();
    }

    fn panel_read(&mut self, reg: u8) -> u8 {
        if reg < 8 {
            return self.keys[usize::from(reg)];
        }
        if reg == 0x78 {
            if self.key_count == 0 {
                return 0;
            }
            let result = 0x80 | self.key_fifo[usize::from(self.key_head)];
            // 사건을 가져가면 인터럽트 확인, 남은 것이 있으면 다시 올린다
            self.panel_irq = false;
            self.update_panel_irq();
            self.key_head = (self.key_head + 1) & 15;
            self.key_count -= 1;
            self.panel_irq = self.key_count != 0;
            self.update_panel_irq();
            return result;
        }
        self.panel[usize::from(reg & 0x7f)]
    }

    fn panel_write(&mut self, reg: u8, v: u8) {
        self.panel[usize::from(reg & 0x7f)] = v;
        if reg != 0x70 {
            return;
        }
        self.update_panel_irq();
        // 부트 롬은 바로 훑기를 켜고, OS 는 시작하는 동안 껐다가 앞면판을 받을 준비가 되면 켠다
        if v & 0x80 != 0 {
            self.scan_on_pending = true;
            self.pins.stop = true;
            self.dirty = true;
        }
    }

    fn panel_tick(&mut self) {
        if self.panel[0x70] & 0x80 != 0 {
            for row in 0..8 {
                let pressed = self.keys[row] & !self.keys_prev[row];
                self.keys_prev[row] = self.keys[row];
                for col in 0..8 {
                    if pressed & (1 << col) == 0 || usize::from(self.key_count) >= self.key_fifo.len() {
                        continue;
                    }
                    self.key_fifo[usize::from((self.key_head + self.key_count) & 15)] = (row * 8 + col) as u8;
                    self.key_count += 1;
                }
            }
            self.panel_irq = self.key_count != 0;
            self.update_panel_irq();
        }
        // IC14 의 두 플립플롭은 HSO2 지움 펄스까지 사건 하나를 잡아 둔다
        if !self.enc_event && !self.enc_clear && self.dial_pending != 0 {
            self.enc_event = true;
            self.enc_negative = self.dial_pending < 0;
            self.dial_pending += if self.enc_negative { 1 } else { -1 };
            self.pins.port0 = Some(self.port0());
            self.dirty = true;
        }
    }

    fn lp_read(&mut self, off: u8, waves: &[u8]) -> u8 {
        // 주소 5번 비트가 LP 자신의 웨이브 데이터 포트(1)와 보드의 것을 바꾼다: 01 은 09-0B 에 적어 둔 주소로 웨이브 롬을 읽고,
        // 21 은 LP 가 답한다. 20-FF 의 나머지는 쓴 값을 돌려준다
        if off == 0x01 {
            let staged = u32::from(self.lp_regs[9]) | (u32::from(self.lp_regs[10]) << 8) | (u32::from(self.lp_regs[11]) << 16);
            let address = (((staged >> 6) + 2) & 0x3ffff) | (u32::from(self.lp_regs[3]) << 16);
            return waves.get(address as usize).copied().unwrap_or(0xff);
        }
        if off == 0x21 {
            let v = self.lp.read(1, waves);
            self.lp_pins();
            return v;
        }
        if off < 0x20 {
            let v = self.lp.read(off, waves);
            self.lp_pins();
            return v;
        }
        self.lp_regs[usize::from(if off < 0x40 { off - 0x20 } else { off })]
    }

    fn peripheral_read(&mut self, off: u16, roms: &Roms) -> u8 {
        match off {
            0..=0x7ff => self.rcc.read(off),
            0x801 => {
                let r = self.panel_index;
                self.panel_read(r)
            }
            0x1000 => self.fdc.read_status(),
            0x1001 => {
                let v = self.fdc.read_fifo();
                self.fdc_irq();
                v
            }
            0x1800..=0x18ff => self.lp_read((off - 0x1800) as u8, roms.waves),
            0x2800 | 0x2802 => self.lcd.read((off - 0x2800) >> 1),
            0x3000..=0x30ff => self.tvf.read(off - 0x3000),
            _ => 0xff,
        }
    }

    fn peripheral_write(&mut self, off: u16, v: u8, roms: &Roms) {
        match off {
            0..=0x7ff => self.rcc.write(off, v),
            0x800 => self.panel_index = v & 0x7f,
            0x801 => {
                let r = self.panel_index;
                self.panel_write(r, v);
            }
            0x1000 => {
                self.fdc.write_aux_command(v);
                self.fdc_irq();
            }
            0x1001 => {
                self.fdc.write_fifo(roms.disk, v);
                self.fdc_irq();
            }
            0x1800..=0x18ff => {
                let o = (off - 0x1800) as u8;
                self.lp_regs[usize::from(o)] = v;
                if o < 0x20 {
                    self.lp.write(o, v);
                    self.lp_pins();
                }
            }
            0x2800 | 0x2802 => self.lcd.write((off - 0x2800) >> 1, v),
            0x3000..=0x30ff => self.tvf.write(off - 0x3000, v),
            _ => {}
        }
    }

    fn read_memory(&mut self, address: u16, fetch: bool, roms: &Roms) -> u8 {
        let bank = self.gate.bank(usize::from(address >> 14) + if fetch { 0 } else { 4 });
        let offset = u32::from(address) & (gate::WINDOW_SIZE - 1);
        if bank < RAM_BANKS {
            let p = (u32::from(bank) * gate::BANK_UNIT + offset) as usize;
            if p >= RAM_SIZE {
                return 0xff;
            }
            if fetch {
                self.mark_fetch(p);
            }
            return self.ram[p];
        }
        if bank < gate::BOOT_BANK {
            if fetch {
                return 0xff;
            }
            let off = ((i32::from(bank) - IO_BANK) * gate::BANK_UNIT as i32 + offset as i32) as u16;
            return self.peripheral_read(off, roms);
        }
        roms.boot.get(((u32::from(bank) * gate::BANK_UNIT + offset) as usize) & (BOOT_SIZE - 1)).copied().unwrap_or(0xff)
    }

    fn write_memory(&mut self, address: u16, v: u8, roms: &Roms) {
        let bank = self.gate.bank(usize::from(address >> 14) + 4);
        let offset = u32::from(address) & (gate::WINDOW_SIZE - 1);
        if bank < RAM_BANKS {
            let p = (u32::from(bank) * gate::BANK_UNIT + offset) as usize;
            if p < RAM_SIZE {
                self.ram[p] = v;
                if self.note_ram_write(p) {
                    self.pins.code_written = Some(p as u32);
                    self.dirty = true;
                }
            }
        } else if bank < gate::BOOT_BANK {
            let off = ((i32::from(bank) - IO_BANK) * gate::BANK_UNIT as i32 + offset as i32) as u16;
            self.peripheral_write(off, v, roms);
        }
    }
}

/// CPU 버스 ([`Host`])
struct Bus<'a, 'r> {
    dev: &'a mut Dev,
    roms: &'a Roms<'r>,
}

#[inline]
fn in_gate_regs(a: u16) -> bool {
    (gate::REGISTER_BASE..gate::REGISTER_BASE + gate::REGISTER_COUNT).contains(&a)
}

impl Host for Bus<'_, '_> {
    fn read8(&mut self, a: u16) -> u8 {
        let fetch = self.dev.fetch;
        if !fetch && in_gate_regs(a) {
            let v = self.dev.gate.read((a - gate::REGISTER_BASE) as u8);
            self.dev.gate_touched();
            return v;
        }
        self.dev.read_memory(a, fetch, self.roms)
    }

    fn write8(&mut self, a: u16, v: u8) {
        if in_gate_regs(a) {
            self.dev.gate.write((a - gate::REGISTER_BASE) as u8, v);
            self.dev.gate_touched();
            return;
        }
        self.dev.write_memory(a, v, self.roms);
    }

    fn read16(&mut self, a: u16) -> Option<u16> {
        // 한 램 창 안의 낱말이 흔한 경우
        let word = if a & 0x3fff != 0x3fff && a >= gate::REGISTER_BASE + gate::REGISTER_COUNT {
            let p = self.dev.gate.physical(a, false) as usize;
            if p < RAM_SIZE - 1 {
                u16::from(self.dev.ram[p]) | (u16::from(self.dev.ram[p + 1]) << 8)
            } else {
                u16::from(self.read8(a)) | (u16::from(self.read8(a.wrapping_add(1))) << 8)
            }
        } else {
            u16::from(self.read8(a)) | (u16::from(self.read8(a.wrapping_add(1))) << 8)
        };
        if a == gate::EXTINT1_VECTOR {
            let w = self.dev.gate.vector(word);
            self.dev.gate_touched();
            return Some(w);
        }
        Some(word)
    }

    fn set_fetch(&mut self, on: bool) {
        self.dev.fetch = on;
    }

    fn serial_tx(&mut self, byte: u8) {
        self.dev.midi_out.push(byte);
    }

    fn take_pins(&mut self) -> Pins {
        self.dev.take_pins()
    }
}

/// 부팅이 어디까지 왔나 ([`Mv30::boot_progress`])
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootProgress {
    /// 에뮬레이션 시간 (ms)
    pub emulated_ms: u32,
    /// 디스크에서 읽은 섹터 수 (끝까지 약 1400)
    pub sectors: u32,
    /// 부트 롬이 디스크에서 읽은 OS 로 넘어갔나
    pub os_running: bool,
    /// MIDI 를 받는 상태가 되었나 (끝)
    pub ready: bool,
    /// 시간 안에 못 켜져 포기했나
    pub failed: bool,
}

/// MV-30 보드 한 장
pub struct Mv30 {
    cpu: Mcs96,
    dev: Dev,
    midi_in: Ring<MIDI_IN>,
    asm: Assembler,
    midi_acc: u32,
    midi_dropped: u32,
    samples: u64,
    os_ready: bool,
    os_ready_sample: u64,
    cycle_target: u64,
    cycle_frac: u32,
    valid: bool,
    booted: bool,
    boot_failed: bool,
}

impl Default for Mv30 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mv30 {
    /// 빈 보드. 쓰기 전에 [`Mv30::setup`].
    pub const fn new() -> Self {
        Self {
            cpu: Mcs96::new(Variant::Kb80C196),
            dev: Dev::new(),
            midi_in: Ring::new(),
            asm: Assembler::new(),
            midi_acc: 0,
            midi_dropped: 0,
            samples: 0,
            os_ready: false,
            os_ready_sample: 0,
            cycle_target: 0,
            cycle_frac: 0,
            valid: false,
            booted: false,
            boot_failed: false,
        }
    }

    /// 롬 크기를 보고 버스를 짠 뒤 전원을 넣는다 (부팅은 [`Mv30::boot_step`] 이나 `render_sample` 이 밟는다). 틀리면 `false`
    pub fn setup(&mut self, roms: &Roms) -> bool {
        if roms.boot.len() != BOOT_SIZE || fdc::cylinders(roms.disk) == 0 || roms.waves.len() < WAVE_SPACE {
            self.valid = false;
            return false;
        }
        self.cpu.init(Variant::Kb80C196);
        // 레지스터 파일 위는 모두 보드: 게이트 어레이 쪽(0x0100)과 뱅크 창 네 개
        self.cpu.map_device(0x0100, 0xff00);
        self.cpu.enable_code_banks(10);
        self.valid = true;
        self.reset();
        true
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// 전원을 다시 넣는다 (시스템 디스크는 꽂힌 채)
    pub fn reset(&mut self) {
        if !self.valid {
            return;
        }
        let d = &mut self.dev;
        d.ram.fill(0);
        d.code_lines.fill(0);
        d.fetch = false;
        d.gate.reset();
        d.lp.reset();
        d.tvf.reset();
        d.rcc.reset();
        // 31번 목소리 둘째 갈래의 쓰기 주소도 프레임 경계에서 넘겨받는다 (펌웨어가 쉬는 자리↔쓰는 자리를 바꿀 때 한 표본 딸깍 막기, `Rcc::set_voice31_leg1_latch`)
        d.rcc.set_voice31_leg1_latch(true);
        d.lp_regs.fill(0);
        d.rcc_delay = [0; 4];
        d.fdc.reset();
        d.fdc.set_data_rate(250_000);
        d.fdc.set_ready(true);
        d.tc_line = false;
        d.lcd.reset();
        d.panel.fill(0);
        d.panel_index = 0;
        d.keys_prev = [0; 8];
        d.key_fifo = [0; 16];
        d.key_head = 0;
        d.key_count = 0;
        d.panel_irq = false;
        d.scan_on_pending = false;
        d.fader_select = 0;
        d.dial_pending = 0;
        d.enc_event = false;
        d.enc_negative = false;
        d.enc_clear = false;
        d.lp_irq = false;
        d.output_mute = true;
        d.midi_out.clear();
        d.pins = Pins::NONE;
        d.dirty = true;
        self.cpu.invalidate_all();
        self.cpu.reset();
        self.cpu.set_port_input(1, 0xff);
        // 발 스위치 뗌(Q3 로 낮음), 카드 없음(HSI1·2 높음), HSI3 높음
        self.cpu.set_hsi_input(0, false);
        self.cpu.set_hsi_input(1, true);
        self.cpu.set_hsi_input(2, true);
        self.cpu.set_hsi_input(3, true);
        self.cpu.set_analog_input(0, self.dev.faders[0]);
        let mut p = self.dev.take_pins();
        p.port0 = Some(self.dev.port0());
        p.port2 = Some(self.dev.port2());
        self.cpu.apply_pin_set(p);
        self.midi_in.clear();
        self.asm = Assembler::new();
        self.midi_acc = 0;
        self.samples = 0;
        self.os_ready = false;
        self.os_ready_sample = 0;
        self.cycle_target = self.cpu.now();
        self.cycle_frac = 0;
        self.booted = false;
        self.boot_failed = false;
    }

    // ---- 부팅 ----

    /// 부트 롬이 디스크에서 읽은 OS 로 넘어갔나 (지금 명령 창이 램)
    pub fn os_running(&self) -> bool {
        self.dev.gate.bank(usize::from(self.cpu.pc() >> 14)) < RAM_BANKS
    }

    /// OS 가 다 켜져 MIDI 를 받는다: 앞면판 훑기와 MIDI 수신기를 켜고 화면에 들어갔다
    pub fn os_ready(&self) -> bool {
        if !self.os_ready || !self.cpu.serial_receive_enabled() {
            return false;
        }
        let mode = self.dev.ram[OS_MODE_ADDRESS];
        (mode != 0 && mode != 0xff) || self.samples - self.os_ready_sample >= u64::from(SAMPLE_RATE / 4)
    }

    /// 부팅이 끝났나 (한 번 끝나면 계속 참)
    pub fn booted(&self) -> bool {
        self.booted
    }

    /// 부팅이 얼마나 왔나
    pub fn boot_progress(&self) -> BootProgress {
        BootProgress {
            emulated_ms: (self.samples * 1000 / u64::from(SAMPLE_RATE)) as u32,
            sectors: self.dev.fdc.sectors_read(),
            os_running: self.valid && self.os_running(),
            ready: self.booted,
            failed: self.boot_failed,
        }
    }

    /// 부팅을 최대 `max_samples` 표본(32 kHz)만큼 돌린다 (소리는 버림). 끝났으면 `true`. 시간 안에 못 켜지면 [`BootProgress::failed`].
    /// MSX 가 멈추지 않게 호출 쪽이 시간을 나눠 부른다.
    pub fn boot_step(&mut self, roms: &Roms, max_samples: u32) -> bool {
        let mut n = 0;
        while self.valid && !self.booted && !self.boot_failed && n < max_samples {
            let _ = self.render_sample(roms);
            n += 1;
        }
        self.booted
    }

    fn check_boot(&mut self) {
        if self.booted || self.boot_failed {
            return;
        }
        if self.os_ready() {
            self.booted = true;
        } else if self.samples >= u64::from(BOOT_LIMIT_SECONDS) * u64::from(SAMPLE_RATE) {
            self.boot_failed = true;
        }
    }

    // ---- CPU 와 시간 ----

    fn handle_outputs(&mut self) {
        let w = self.cpu.take_out_written();
        if w & OUT_PORT1 != 0 {
            // P1.0-2 가 IC18 (BU4051) 로 페이더를 고르고, P1.3 이 출력을 막는다
            let v = self.cpu.port_output(1);
            self.dev.fader_select = v & 7;
            self.dev.output_mute = v & 0x08 != 0;
            self.cpu.set_analog_input(0, self.dev.faders[usize::from(v & 7)]);
            let p0 = self.dev.port0();
            self.cpu.set_port_input(0, p0);
        }
        if w & OUT_PORT2 != 0 {
            // P2.5 는 펌웨어 자신의 TC (게이트 어레이 것 옆에): 짧은 섹터를 끝낼 때 쓴다
            let tc = self.cpu.port_output(2) & 0x20 != 0;
            if tc {
                self.dev.gate.dma_stop();
            }
            if tc != self.dev.tc_line {
                self.dev.tc_line = tc;
                self.dev.fdc.set_terminal_count(tc);
                self.dev.fdc_irq();
            }
        }
        if w & OUT_HSO != 0 {
            // HSO2 낮음이 다이얼 래치를 지운다. HSO0/1/3 은 메트로놈 (없음)
            let h = self.cpu.hso_output();
            self.dev.enc_clear = h & 0x04 == 0;
            if self.dev.enc_clear && self.dev.enc_event {
                self.dev.enc_event = false;
                let p0 = self.dev.port0();
                self.cpu.set_port_input(0, p0);
            }
        }
        if self.dev.scan_on_pending {
            self.dev.scan_on_pending = false;
            if self.os_running() && !self.os_ready {
                self.os_ready = true;
                self.os_ready_sample = self.samples;
            }
        }
        self.apply_dev_pins();
    }

    fn apply_dev_pins(&mut self) {
        let p = self.dev.take_pins();
        if p != Pins::NONE {
            self.cpu.apply_pin_set(p);
        }
    }

    fn run_cpu_for_sample(&mut self, roms: &Roms) {
        self.cycle_target += u64::from(CPU_STATE_RATE / SAMPLE_RATE);
        self.cycle_frac += CPU_STATE_RATE % SAMPLE_RATE;
        if self.cycle_frac >= SAMPLE_RATE {
            self.cycle_frac -= SAMPLE_RATE;
            self.cycle_target += 1;
        }
        let before = self.cpu.now();
        while self.cpu.now() < self.cycle_target {
            let left = self.cycle_target - self.cpu.now();
            let mut bus = Bus { dev: &mut self.dev, roms };
            self.cpu.run(left, &mut bus);
            self.handle_outputs();
        }
        // FDC 는 CPU 가 쓴 상태 수로 시간을 잰다. DRQ 가 여기서 램에 바이트를 놓는다
        let elapsed = (self.cpu.now() - before) as u32;
        let Dev { fdc, gate, ram, code_lines, tc_line, .. } = &mut self.dev;
        let cpu = &mut self.cpu;
        fdc.advance(roms.disk, elapsed, *tc_line, &mut |b| {
            if !gate.dma_active() || !gate.dma_to_memory() {
                return Taken::No;
            }
            let p = (gate.dma_address() as usize) & (RAM_SIZE - 1);
            ram[p] = b;
            let l = p >> 7;
            let bit = 1u64 << (l & 63);
            if code_lines[l >> 6] & bit != 0 {
                code_lines[l >> 6] &= !bit;
                cpu.invalidate_code_physical(p as u32);
            }
            if gate.dma_step() { Taken::Last } else { Taken::Yes }
        });
        self.dev.fdc_irq();
        self.apply_dev_pins();
    }

    fn render_audio_frame(&mut self, roms: &Roms) -> (i32, i32) {
        let d = &mut self.dev;
        let voices = d.lp.render_sample(roms.waves);
        let rearm = d.lp.take_irq_rearm();
        let level = d.lp.irq_level();
        if rearm || level != d.lp_irq {
            d.lp_irq = level;
            let p = Pins { ext0: Some((rearm, level)), port0: Some(d.port0()), ..Pins::NONE };
            self.cpu.apply_pin_set(p);
        }
        let d = &mut self.dev;
        // 칩 사이 목소리 버스는 보낸 쪽 표본의 1~17 비트를 나르고 부호는 더 위 비트에서 가져온다: LP 의 21 번 → TVF, TVF 의 23 번 → RCC
        let bus_tap = |s: i32, sign_bit: u32| -> i32 {
            let b = s as u32;
            let word = ((b >> 1) & 0x1ffff) | (((b >> sign_bit) & 1) << 17);
            word as i32 - if word & 0x20000 != 0 { 0x40000 } else { 0 }
        };
        let mut tvf_in = [0i32; 32];
        for (t, &v) in tvf_in.iter_mut().zip(voices.iter()) {
            *t = bus_tap(v, 21);
        }
        let mut tvf_out = [0i32; 32];
        d.tvf.process_frame(&tvf_in, &mut tvf_out);
        // TVF → RCC 는 직렬이고 네 칸 깊이: 칸마다 네 칸 앞 표본이 온다 (처음 넷은 지난 표본의 마지막 넷)
        let mut rcc_in = [0i32; 32];
        for (v, r) in rcc_in.iter_mut().enumerate() {
            *r = core::mem::replace(&mut d.rcc_delay[v & 3], bus_tap(tvf_out[v], 23));
        }
        let Some(frame) = d.rcc.process_frame(rcc_in) else {
            return (0, 0);
        };

        if d.output_mute {
            return (0, 0);
        }
        // 펌웨어가 MIX L/R 을 RCC 칸 6·7 에 둔다. 부호 있는 16비트 DAC 값을 보드들 공통의 24비트 꽉 찬 값으로
        (frame.serial_load_words[6] * 256, frame.serial_load_words[7] * 256)
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 24비트 꽉 찬 값). 부팅 중에는 출력이 막혀 0 이다
    pub fn render_sample(&mut self, roms: &Roms) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.samples += 1;
        // MIDI 는 OS 가 받을 때만 선 속도로 넣는다 (그 전에는 줄에서 기다림)
        if self.booted {
            self.midi_acc += MIDI_RATE;
            if self.midi_acc >= SAMPLE_RATE {
                if let Some(b) = self.midi_in.pop() {
                    self.midi_acc -= SAMPLE_RATE;
                    self.cpu.receive_serial(b);
                } else {
                    self.midi_acc = SAMPLE_RATE;
                }
            }
        }
        if self.samples.is_multiple_of(u64::from(PANEL_TICK_SAMPLES)) {
            self.dev.panel_tick();
            self.apply_dev_pins();
        }
        self.run_cpu_for_sample(roms);
        let out = self.render_audio_frame(roms);
        self.check_boot();
        out
    }

    /// 지금까지 만든 표본 수
    pub fn samples(&self) -> u64 {
        self.samples
    }

    // ---- MIDI ----

    /// MIDI IN 으로 바이트 하나. 메시지가 완성될 때 통째로 줄에 넣는다 (러닝 스테이터스는 풀어서). 자리가 없으면 그 메시지를 버리고 센다.
    /// 시스템 익스클루시브는 받지 않는다 (MV-30 소리 쪽이 보지 않음)
    pub fn midi_in(&mut self, b: u8) {
        let Some((n, msg)) = self.asm.feed(b) else {
            return;
        };
        if self.midi_in.room() < n {
            self.midi_dropped = self.midi_dropped.wrapping_add(1);
            return;
        }
        for &x in &msg[..n] {
            self.midi_in.push(x);
        }
    }

    /// 아직 CPU 에 못 들어간 MIDI 바이트 수
    pub fn midi_backlog(&self) -> usize {
        self.midi_in.len()
    }

    /// 줄이 넘쳐 버린 메시지 수
    pub fn midi_dropped(&self) -> u32 {
        self.midi_dropped
    }

    /// MIDI OUT 으로 나온 바이트 하나
    pub fn midi_out(&mut self) -> Option<u8> {
        self.dev.midi_out.pop()
    }

    // ---- 앞면판 ----

    /// 모든 스위치 (비트 n = [`button`] n)
    pub fn set_buttons(&mut self, buttons: u64) {
        for (row, k) in self.dev.keys.iter_mut().enumerate() {
            *k = (buttons >> (row * 8)) as u8;
        }
    }

    /// 다이얼 돌리기 (양수 = 시계 방향)
    pub fn turn_dial(&mut self, detents: i32) {
        self.dev.dial_pending = (self.dev.dial_pending + detents).clamp(-32768, 32767);
    }

    /// 트랙 페이더 0~7 (0..=FADER_MAX)
    pub fn set_fader(&mut self, index: usize, value: u16) {
        if index >= 8 {
            return;
        }
        self.dev.faders[index] = value.min(FADER_MAX);
        if index == usize::from(self.dev.fader_select) {
            self.cpu.set_analog_input(0, self.dev.faders[index]);
            let p0 = self.dev.port0();
            self.cpu.set_port_input(0, p0);
        }
    }

    /// 발 스위치
    pub fn set_footswitch(&mut self, pressed: bool) {
        self.cpu.set_hsi_input(0, pressed);
    }

    /// TC23SC060 의 LED 낱말 (0~15, 켜진 비트 = 켬)
    pub fn led_register(&self, index: usize) -> u8 {
        self.dev.panel[0x08 + (index & 15)]
    }

    /// 출력이 막혀 있나 (P1.3)
    pub fn output_muted(&self) -> bool {
        self.dev.output_mute
    }

    // ---- 화면 ----

    /// LCD 제어기 (그리기는 [`Lcd::render`] — 글꼴은 [`Roms::font`])
    pub fn lcd(&self) -> &Lcd {
        &self.dev.lcd
    }

    /// 240 × 64 점 그림 (한 점 한 비트, 줄당 30 바이트, 왼쪽 점 = 높은 비트)
    pub fn lcd_bitmap(&self, font: &[u8], out: &mut [u8; lcd::BYTES]) {
        self.dev.lcd.render(font, out);
    }

    // ---- OS 곡 메모리 ----

    /// 지금 곡의 파트 8 개 (OS 가 다 켜지기 전에는 `None`)
    pub fn parts(&self) -> Option<[Part; 8]> {
        if !self.os_ready() {
            return None;
        }
        let r = &self.dev.ram;
        let mut out = [Part::default(); 8];
        for (p, o) in out.iter_mut().enumerate() {
            *o = Part {
                timbre: r[PART_TIMBRE + p],
                output: r[PART_OUTPUT + p],
                level: r[PART_LEVEL + p],
                pan: r[PART_PAN + p] as i8,
                voice_reserve: r[PART_VOICE_RESERVE + p],
                channel: r[PART_CHANNEL + p],
            };
        }
        Some(out)
    }

    /// 음색 `t`(0~127) 의 이름 12 글자
    pub fn timbre_name(&self, t: usize) -> [u8; 12] {
        let mut n = [b' '; 12];
        let a = TIMBRES + (t & 127) * TIMBRE_SIZE;
        n.copy_from_slice(&self.dev.ram[a..a + 12]);
        n
    }

    // ---- 진단 ----

    /// 지금 소리 내는 LP 목소리 수
    pub fn active_voices(&self) -> u8 {
        self.dev.lp.active_voice_count() as u8
    }

    /// 램 (진단·시험용)
    pub fn ram(&self) -> &[u8; RAM_SIZE] {
        &self.dev.ram
    }

    /// 디스크에서 읽은 섹터 수
    pub fn sectors_read(&self) -> u32 {
        self.dev.fdc.sectors_read()
    }

    /// 게이트 어레이 창 뱅크 (0-3 명령, 4-7 데이터)
    pub fn bank(&self, window: usize) -> u16 {
        self.dev.gate.bank(window)
    }

    /// CPU PC
    pub fn pc(&self) -> u16 {
        self.cpu.pc()
    }
}

impl core::fmt::Debug for Mv30 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mv30").field("valid", &self.valid).field("booted", &self.booted).finish_non_exhaustive()
    }
}


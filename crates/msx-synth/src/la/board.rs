// made in Kim.T.W. 수정일 : 2026-12-16
//! Roland LA 보드 한 장 — gearmulator `88emu` 의 `boards/laBoard` 이식 (GPL-3.0).
//!
//! 8095 한 개가 LA32 소리 칩과 Boss 리버브 게이트 어레이를 다루고, 쓰기 전용 걸쇠를 거쳐 SED1200 화면을 쓰며,
//! 2 × 8 스위치 행렬과 (MT-32 에서는) VOLUME 손잡이를 A/D 로 읽는다. CM-32L 은 같은 보드를 창 없는 상자에 넣은 것.
//!
//! 메모리 배치:
//! - 0000-0FFF  뱅크·제어 걸쇠, 리버브·LCD 레지스터, 스위치, LA32
//! - 1000-7FFF  제어 롬
//! - 8000-BFFF  뱅크 창: 제어 롬, 작업 램
//! - C000-FFFF  작업 램 (뱅크 10h 와 같은 16 KiB)
//!
//! 보드는 두 세대다. 옛 MT-32(1.x 펌웨어)는 16 비트 버스의 C8095-90 — LA32 가 워드 단위, 리버브 값이 한 비트 위,
//! DAC 배선이 한 비트 위, VCA 없음. 새 MT-32(2.x) · CM-32L · CM-32LN 은 8 비트 버스의 P8098 / 80C198 — LA32 가 바이트 단위,
//! LA32 출력이 오디오 버스에 한 비트 돌아 연결, PWM 으로 움직이는 VCA.
//!
//! [`LaBoard`] 는 약 900 KiB 라 `Box` 나 펌웨어 페이지에 놓고 쓴다. PCM 롬은 부를 때 빌려 받는다.

use super::la32::La32;
use super::lcd::Lcd;
use super::reverb::Reverb;
use crate::cm32p::mcs96::{Host, Mcs96, Pins, Variant};

/// 표본 속도 (Hz)
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 발진 주파수
const CPU_CLOCK: u32 = 12_000_000;
/// LA32 의 칸 속도 (16.384 MHz / 16)
const LA32_SLOT_RATE: i64 = 16_384_000 / 16;
/// MIDI 바이트 속도
const MIDI_RATE: u32 = 3125;
/// 새 보드의 리버브 되돌림 비율 (합치는 저항 6.8k / 10k)
const REVERB_RETURN_NEW: f32 = 6.8 / 10.0;
/// VCA 의 0 근처 죽은 구간 (PWM 눈금)
const LA_OFFSET_COUNTS: f32 = 3.36;
/// R39/C44 평활 (32 kHz 한 걸음): 1 - exp(-1 / (32000 × 8.2 ms))
const VCA_ALPHA: f32 = f32::from_bits(0x3b79_4800);

const RAM_SIZE: usize = 0x4000;
const CONTROL_MAX: usize = 0x20000;
/// 리버브 롬 크기
pub const REVERB_SIZE: usize = 0x8000;
/// 램이 놓인 물리 주소 (해독 캐시 열쇠 10h << 14)
const RAM_PHYS: u32 = 0x40000;
const MIDI_IN: usize = 4096;
const MIDI_OUT: usize = 256;

/// 기종
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    /// 옛 보드 MT-32 (펌웨어 1.x)
    Mt32Old,
    /// 새 보드 MT-32 (펌웨어 2.x)
    Mt32New,
    /// CM-32L
    Cm32l,
    /// CM-32LN (80C198)
    Cm32ln,
}

impl Model {
    /// 제어 롬 크기
    pub const fn control_size(self) -> usize {
        match self {
            Model::Mt32New => 0x20000,
            _ => 0x10000,
        }
    }

    /// PCM 롬 크기
    pub const fn pcm_size(self) -> usize {
        match self {
            Model::Mt32Old | Model::Mt32New => 0x80000,
            _ => 0x10_0000,
        }
    }
}

/// 앞면 스위치의 행렬 자리 (비트 번호)
pub mod button {
    /// PART 1
    pub const PART1: u32 = 0;
    /// PART 2
    pub const PART2: u32 = 1;
    /// PART 3
    pub const PART3: u32 = 2;
    /// SOUND GROUP
    pub const SOUND_GROUP: u32 = 3;
    /// VOLUME
    pub const VOLUME: u32 = 4;
    /// PART 4
    pub const PART4: u32 = 8;
    /// PART 5
    pub const PART5: u32 = 9;
    /// RHYTHM
    pub const RHYTHM: u32 = 10;
    /// SOUND
    pub const SOUND: u32 = 11;
    /// MASTER VOLUME
    pub const MASTER_VOLUME: u32 = 12;
}

/// VOLUME 손잡이의 끝 값
pub const KNOB_MAX: u16 = 1023;

struct Fifo<const N: usize> {
    buf: [u8; N],
    head: usize,
    len: usize,
}

impl<const N: usize> Fifo<N> {
    const fn new() -> Self {
        Self { buf: [0; N], head: 0, len: 0 }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    fn push(&mut self, b: u8) -> bool {
        if self.len == N {
            return false;
        }
        self.buf[(self.head + self.len) % N] = b;
        self.len += 1;
        true
    }

    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let b = self.buf[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some(b)
    }
}

/// CPU 가 LA32 보다 앞서 달리는 구간
#[derive(Clone, Copy, Default)]
struct Ahead {
    active: bool,
    count: u32,
    stepped: u32,
    remainder: i64,
    start: u64,
}

/// CPU 를 뺀 보드의 모든 것
struct Hw {
    model: Model,
    state_rate: u32,
    la32: La32,
    reverb: Reverb,
    lcd: Lcd,
    control: [u8; CONTROL_MAX],
    reverb_rom: [u8; REVERB_SIZE],
    ram: [u8; RAM_SIZE],
    ram_high: [u8; RAM_SIZE],
    /// 램의 128 바이트 줄마다: 명령으로 해독한 적이 있나
    code_lines: [bool; 2 * RAM_SIZE / 128],
    lcd_buffer: [u8; 256],
    lcd_len: usize,
    midi_in: Fifo<MIDI_IN>,
    midi_out: Fifo<MIDI_OUT>,
    midi_acc: u32,
    buttons: [u8; 2],
    bank: u8,
    control_latch: u8,
    reverb_time: u8,
    reverb_level: u8,
    port0: u8,
    knob: u16,
    cpu_remainder: i64,
    ahead: Ahead,
    vca_control: f32,
    dac: [i32; 6],
    reverb_scale: f32,
}

impl Hw {
    fn is_old(&self) -> bool {
        self.model == Model::Mt32Old
    }

    fn control_len(&self) -> usize {
        self.model.control_size()
    }

    fn read_bank(&self, offset: usize) -> u8 {
        let at = usize::from(self.bank) * 0x4000;
        if at < self.control_len() {
            return self.control[at + offset];
        }
        match self.bank {
            0x10 => self.ram[offset],
            0x11 => self.ram_high[offset],
            _ => 0xff,
        }
    }

    /// 지금 진행 중인 명령이 속한 칸 (앞서 달리기 시작부터 센다)
    fn ahead_slot(&self, now: u64) -> u32 {
        let per_slot = i64::from(self.state_rate);
        let elapsed = now.wrapping_sub(self.ahead.start) as i64;
        let owed = (elapsed + 1) * LA32_SLOT_RATE - self.ahead.remainder;
        if owed <= per_slot {
            return 0;
        }
        ((owed + per_slot - 1) / per_slot - 1) as u32
    }

    fn update_reverb(&mut self) {
        let (time, level, latch) = (u32::from(self.reverb_time), u32::from(self.reverb_level), u32::from(self.control_latch));
        let (t, l, mode) = if self.is_old() {
            ((time >> 1) & 7, (level & 6) | ((time >> 4) & 1), ((latch >> 1) & 2) | ((level >> 3) & 1))
        } else {
            (time & 7, ((level & 3) << 1) | ((time >> 3) & 1), (latch & 2) | ((level >> 2) & 1))
        };
        // 리버브 롬 A14 는 high 로 묶여 있다
        self.reverb.set_parameters(&self.reverb_rom, 4 | mode, t, l);
    }

    fn flush_lcd(&mut self, control: u8) {
        self.lcd.write_control(control);
        for i in 0..self.lcd_len {
            self.lcd.write_data(self.lcd_buffer[i]);
        }
        self.lcd_len = 0;
    }

    fn take_irq_pins(&mut self) -> Pins {
        Pins { ext0: Some(self.la32.take_irq()), ..Pins::NONE }
    }
}

/// CPU 가 보는 버스
struct Bus<'a> {
    hw: &'a mut Hw,
    pcm: &'a [u8],
    now: u64,
    pins: Pins,
    fetching: bool,
}

impl<'a> Bus<'a> {
    fn new(hw: &'a mut Hw, pcm: &'a [u8]) -> Self {
        Self { hw, pcm, now: 0, pins: Pins::NONE, fetching: false }
    }

    fn write_la32(&mut self, offset: u32, value: u8) {
        // 아래 바이트는 걸어 둘 뿐이다. 나머지는 칩이 제 칸에서 봐야 하므로, CPU 가 앞서 있으면 그 앞 칸까지 칩을 따라오게 한다
        let latch_only = (offset & 0x1c0) != 0x1c0 && (offset & 1) == 0;
        if self.hw.ahead.active && !latch_only {
            let slot = self.hw.ahead_slot(self.now).min(self.hw.ahead.count.saturating_sub(1));
            while self.hw.ahead.stepped < slot {
                self.hw.la32.step_slot(self.pcm);
                self.hw.ahead.stepped += 1;
            }
            if slot + 1 < self.hw.ahead.count {
                self.hw.ahead.count = slot + 1;
                self.hw.cpu_remainder = self.hw.ahead.remainder + i64::from(self.hw.ahead.count) * i64::from(self.hw.state_rate);
                self.pins.run_limit = Some(self.hw.ahead.start.wrapping_add((self.hw.cpu_remainder / LA32_SLOT_RATE) as u64));
            }
        }
        self.hw.la32.write(offset, value);
        self.pins.ext0 = Some(self.hw.la32.take_irq());
    }

    fn write_ram(&mut self, high: bool, offset: usize, value: u8) {
        let ram = if high { &mut self.hw.ram_high } else { &mut self.hw.ram };
        ram[offset] = value;
        let at = if high { RAM_SIZE } else { 0 } + offset;
        if core::mem::take(&mut self.hw.code_lines[at / 128]) {
            self.pins.code_written = Some(RAM_PHYS + at as u32);
        }
    }

    fn mark_code(&mut self, at: usize) {
        if self.fetching {
            self.hw.code_lines[at / 128] = true;
        }
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, a: u16) -> u8 {
        let a = usize::from(a);
        match a {
            0xc000.. => {
                self.mark_code(a - 0xc000);
                self.hw.ram[a - 0xc000]
            }
            0x8000..=0xbfff => {
                match self.hw.bank {
                    0x10 => self.mark_code(a - 0x8000),
                    0x11 => self.mark_code(RAM_SIZE + a - 0x8000),
                    _ => {}
                }
                self.hw.read_bank(a - 0x8000)
            }
            // 스위치 행렬: 0200-027F 거울 전체, 주소 비트 1·2 로 두 묶음 (낮으면 눌림)
            0x0200..=0x027f => {
                let select = (a >> 1) & 15;
                let mut v = 0xff;
                if select & 2 == 0 {
                    v &= self.hw.buttons[0];
                }
                if select & 1 == 0 {
                    v &= self.hw.buttons[1];
                }
                v
            }
            // 화면 걸쇠는 쓰기 전용, 바쁨 표시는 0 으로 읽힌다
            0x0380..=0x03ff => 0,
            // 옛 보드는 16 비트 버스라 CPU 의 A0 가 칩에 닿지 않는다
            0x0c00..=0x0fff if self.hw.is_old() => self.hw.la32.read(((a - 0x0c00) >> 1) as u32),
            0x0c00..=0x0dff => self.hw.la32.read((a - 0x0c00) as u32),
            _ => 0xff,
        }
    }

    fn write8(&mut self, a: u16, value: u8) {
        let a = usize::from(a);
        match a {
            0x0100..=0x017f => {
                self.hw.bank = value;
                self.pins.code_banks = Some([0, 1, u16::from(value), 0x10]);
            }
            0x0200..=0x027f => {
                self.hw.control_latch = value;
                self.hw.update_reverb();
            }
            // 펌웨어가 시작할 때 CAh 를 한두 번 쓰고 마는 곳 (게이트 어레이가 무엇을 두는지 모름)
            0x0280..=0x02ff => {}
            0x0300..=0x037f => {
                if self.hw.lcd_len < self.hw.lcd_buffer.len() {
                    self.hw.lcd_buffer[self.hw.lcd_len] = value;
                    self.hw.lcd_len += 1;
                }
            }
            0x0380..=0x03ff => self.hw.flush_lcd(value),
            0x0400 => {
                self.hw.reverb_time = value;
                self.hw.update_reverb();
            }
            0x0800 => {
                self.hw.reverb_level = value;
                self.hw.update_reverb();
            }
            0x0c00..=0x0fff if self.hw.is_old() => self.write_la32(((a - 0x0c00) >> 1) as u32, value),
            0x0c00..=0x0dff => self.write_la32((a - 0x0c00) as u32, value),
            0x8000..=0xbfff => match self.hw.bank {
                0x10 => self.write_ram(false, a - 0x8000, value),
                0x11 => self.write_ram(true, a - 0x8000, value),
                _ => {}
            },
            0xc000.. => self.write_ram(false, a - 0xc000, value),
            _ => {}
        }
    }

    fn serial_tx(&mut self, byte: u8) {
        let _ = self.hw.midi_out.push(byte);
    }

    fn device_time(&mut self, now: u64) {
        self.now = now;
    }

    fn take_pins(&mut self) -> Pins {
        core::mem::replace(&mut self.pins, Pins::NONE)
    }

    fn set_fetch(&mut self, on: bool) {
        self.fetching = on;
    }
}

/// LA 보드 한 장
pub struct LaBoard {
    cpu: Mcs96,
    hw: Hw,
    valid: bool,
}

/// 새 보드의 오디오 버스 배선: O15 는 부호 그대로, O13~O0 는 한 칸 위, O14 는 SD0 로
fn rotate_new_board_bus(word: i32) -> i32 {
    let w = word as u16;
    i32::from(((w & 0x8000) | ((w << 1) & 0x7ffe) | ((w >> 14) & 1)) as i16)
}

/// 옛 보드의 DAC 입력은 한 비트 위 (비트 14 는 버려진다)
fn shift_old_board_dac(word: i32) -> i32 {
    let w = word as u16;
    i32::from(((w & 0x8000) | ((w << 1) & 0x7ffe)) as i16)
}

impl Default for LaBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl LaBoard {
    /// 빈 보드. 쓰기 전에 [`LaBoard::setup`]
    pub const fn new() -> Self {
        Self {
            cpu: Mcs96::new(Variant::I8x9x),
            hw: Hw {
                model: Model::Cm32l,
                state_rate: CPU_CLOCK / 3,
                la32: La32::new(),
                reverb: Reverb::new(),
                lcd: Lcd::new(),
                control: [0; CONTROL_MAX],
                reverb_rom: [0; REVERB_SIZE],
                ram: [0; RAM_SIZE],
                ram_high: [0; RAM_SIZE],
                code_lines: [false; 2 * RAM_SIZE / 128],
                lcd_buffer: [0; 256],
                lcd_len: 0,
                midi_in: Fifo::new(),
                midi_out: Fifo::new(),
                midi_acc: 0,
                buttons: [0xff; 2],
                bank: 0,
                control_latch: 0,
                reverb_time: 0,
                reverb_level: 0,
                port0: 0,
                knob: KNOB_MAX,
                cpu_remainder: 0,
                ahead: Ahead { active: false, count: 0, stepped: 0, remainder: 0, start: 0 },
                vca_control: 0.0,
                dac: [0; 6],
                reverb_scale: 1.0,
            },
            valid: false,
        }
    }

    /// 제어 롬과 리버브 롬을 올리고 버스를 짠 뒤 리셋한다. 크기가 틀리면 `false`
    pub fn setup(&mut self, model: Model, control: &[u8], reverb_rom: &[u8]) -> bool {
        self.valid = false;
        if control.len() != model.control_size() || reverb_rom.len() != REVERB_SIZE {
            return false;
        }
        self.hw.model = model;
        // NMOS 8095/8098 은 상태 하나가 발진 3 주기, CHMOS 80C198 (CM-32LN) 은 2 주기
        let (variant, divider) = if model == Model::Cm32ln { (Variant::Kb80C196, 2) } else { (Variant::I8x9x, 3) };
        self.hw.state_rate = CPU_CLOCK / divider;
        self.hw.control[..control.len()].copy_from_slice(control);
        self.hw.reverb_rom.copy_from_slice(reverb_rom);
        self.hw.knob = KNOB_MAX;
        self.cpu.init(variant);
        self.cpu.map_device(0x0000, 0x1000);
        self.cpu.load(0x1000, &control[0x1000..0x8000]);
        self.cpu.map_rom(0x1000, 0x7000);
        // 뱅크 창과 작업 램은 보드가 지닌다
        self.cpu.map_device(0x8000, 0x8000);
        self.cpu.enable_code_banks_unwatched(14);
        self.valid = true;
        self.reset();
        true
    }

    /// 롬이 올라가 있나
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// 기종
    pub fn model(&self) -> Model {
        self.hw.model
    }

    /// 전원을 다시 넣은 상태로 (손잡이 자리는 그대로)
    pub fn reset(&mut self) {
        if !self.valid {
            return;
        }
        let hw = &mut self.hw;
        hw.ram.fill(0);
        hw.ram_high.fill(0);
        hw.code_lines.fill(false);
        hw.lcd_len = 0;
        hw.buttons = [0xff; 2];
        hw.bank = 0;
        hw.control_latch = 0;
        hw.reverb_time = 0;
        hw.reverb_level = 0;
        // 옛 보드는 P0.5 를 22k 로 끌어올린다
        hw.port0 = if hw.is_old() { 0x20 } else { 0x00 };
        hw.cpu_remainder = 0;
        hw.ahead = Ahead::default();
        // C44 는 방전된 채 시작: 펌웨어가 PWM 을 내리며 서서히 커진다
        hw.vca_control = 0.0;
        hw.dac = [0; 6];
        hw.midi_in.clear();
        hw.midi_out.clear();
        hw.midi_acc = 0;
        hw.lcd.reset();
        hw.la32.reset();
        hw.reverb.reset();
        // 원본은 롬을 실은 뒤 모드 0 의 처음 프로그램에서 시작한다
        hw.reverb.set_parameters(&hw.reverb_rom, 0, 0, 0);
        for (window, key) in [0u16, 1, 0, 0x10].into_iter().enumerate() {
            self.cpu.set_code_bank(window, key);
        }
        self.cpu.invalidate_all();
        self.cpu.reset();
        self.cpu.set_port_input(0, self.hw.port0);
        self.cpu.set_port_input(2, 0xff);
        // MT-32 의 VOLUME 손잡이는 아날로그 7 번
        self.cpu.set_analog_input(7, self.hw.knob);
    }

    /// MIDI IN 으로 한 바이트 (3125 B/s 로 CPU 에 들어감). 줄이 가득 차면 버림
    pub fn midi_in(&mut self, b: u8) -> bool {
        self.hw.midi_in.push(b)
    }

    /// 지난 표본에서 DAC 가 바꾼 여섯 값 (SYN1 왼/오, SYN2 왼/오, REV 왼/오)
    pub fn dac_buses(&self) -> [i32; 6] {
        self.hw.dac
    }

    /// 지금 켜진 부분음 수 (화면 표시용)
    pub fn active_partials(&self) -> u8 {
        self.hw.la32.active_partials()
    }

    /// 리버브 되돌림 크기 (1.0 = 실기 그대로)
    pub fn set_reverb_scale(&mut self, scale: f32) {
        self.hw.reverb_scale = scale.max(0.0);
    }

    /// MIDI OUT 으로 나온 바이트 하나
    pub fn midi_out(&mut self) -> Option<u8> {
        self.hw.midi_out.pop()
    }

    /// 화면
    pub fn lcd(&self) -> &Lcd {
        &self.hw.lcd
    }

    /// 앞면 불 (비트 0 = MIDI MESSAGE)
    pub fn leds(&self) -> u8 {
        u8::from(self.valid && self.hw.control_latch & 1 != 0)
    }

    /// 눌린 스위치들 ([`button`] 의 비트)
    pub fn set_buttons(&mut self, buttons: u32) {
        for b in 0..16u32 {
            let mask = 1u8 << (b & 7);
            let group = &mut self.hw.buttons[(b >> 3) as usize];
            if buttons & (1 << b) != 0 {
                *group &= !mask;
            } else {
                *group |= mask;
            }
        }
    }

    /// VOLUME/VALUE 손잡이 (0~[`KNOB_MAX`])
    pub fn set_knob(&mut self, position: u16) {
        self.hw.knob = position.min(KNOB_MAX);
        if self.valid {
            self.cpu.set_analog_input(7, self.hw.knob);
        }
    }

    /// 손잡이 자리
    pub fn knob(&self) -> u16 {
        self.hw.knob
    }

    fn run_cpu(&mut self, pcm: &[u8]) {
        if self.hw.cpu_remainder < LA32_SLOT_RATE {
            return;
        }
        let states = (self.hw.cpu_remainder / LA32_SLOT_RATE) as u64;
        let used = self.cpu.run(states, &mut Bus::new(&mut self.hw, pcm));
        self.hw.cpu_remainder -= used as i64 * LA32_SLOT_RATE;
    }

    fn step_slot(&mut self, pcm: &[u8]) {
        self.hw.la32.step_slot(pcm);
        let pins = self.hw.take_irq_pins();
        self.cpu.apply_pin_set(pins);
    }

    /// 32 kHz 표본 하나. 돌려주는 값은 DAC 뒤 아날로그 합 + VCA (DAC 눈금 단위, 양자화하지 않음)
    pub fn render_sample(&mut self, pcm: &[u8]) -> (f32, f32) {
        if !self.valid {
            return (0.0, 0.0);
        }
        self.hw.midi_acc += MIDI_RATE;
        if self.hw.midi_acc >= SAMPLE_RATE {
            self.hw.midi_acc -= SAMPLE_RATE;
            if let Some(b) = self.hw.midi_in.pop() {
                self.cpu.receive_serial(b);
            }
        }
        // LA32 의 32 칸과 나란히 CPU 를 돌린다. 둘이 만나는 곳은 SH3, 레지스터 접근, INT 셋뿐이라
        // INT 가 조용할 것이 확실한 칸은 CPU 를 한꺼번에 앞서 돌리고 칩이 뒤따른다.
        let mut slot = 0;
        while slot < 32 {
            self.hw.port0 = (self.hw.port0 & !0x10) | (self.hw.la32.sh3() << 4);
            self.cpu.set_port_input(0, self.hw.port0);
            let to_sh3 = 16 - (slot & 15);
            let quiet = if to_sh3 < 2 { 0 } else { self.hw.la32.quiet_slots_ahead(to_sh3) };
            if quiet < 2 {
                self.hw.cpu_remainder += i64::from(self.hw.state_rate);
                self.run_cpu(pcm);
                self.step_slot(pcm);
                slot += 1;
                continue;
            }
            self.hw.ahead =
                Ahead { active: true, count: quiet, stepped: 0, remainder: self.hw.cpu_remainder, start: self.cpu.now() };
            self.hw.cpu_remainder += i64::from(quiet) * i64::from(self.hw.state_rate);
            self.run_cpu(pcm);
            self.hw.ahead.active = false;
            while self.hw.ahead.stepped < self.hw.ahead.count {
                self.step_slot(pcm);
                self.hw.ahead.stepped += 1;
            }
            slot += self.hw.ahead.count;
        }
        // SYN1 (리버브가 듣는 부분음) · SYN2 (마른 부분음) · REV 세 갈래
        let mut buses = self.hw.la32.output();
        if !self.hw.is_old() {
            buses = buses.map(rotate_new_board_bus);
        }
        let wet = self.hw.reverb.render_frame(&self.hw.reverb_rom, (buses[2], buses[6]));
        let mut dac = [buses[2], buses[6], buses[3], buses[7], wet.0, wet.1];
        if self.hw.is_old() {
            dac = dac.map(shift_old_board_dac);
        }
        self.hw.dac = dac;
        let back = if self.hw.is_old() { 1.0 } else { REVERB_RETURN_NEW } * self.hw.reverb_scale;
        let mix = |syn1: i32, syn2: i32, rev: i32| (syn1 + syn2) as f32 + rev as f32 * back;
        let gain = self.apply_vca();
        (mix(dac[0], dac[2], dac[4]) * gain, mix(dac[1], dac[3], dac[5]) * gain)
    }

    fn apply_vca(&mut self) -> f32 {
        // 옛 보드는 VCA 가 없다: 펌웨어가 부분음을 디지털로 줄이고 PWM 핀은 어디에도 가지 않는다
        if self.hw.is_old() {
            return 1.0;
        }
        let target = 1.0 - f32::from(self.cpu.pwm_duty()) / 255.0;
        self.hw.vca_control += (target - self.hw.vca_control) * VCA_ALPHA;
        let offset = LA_OFFSET_COUNTS / 255.0;
        ((self.hw.vca_control - offset) / (1.0 - offset)).clamp(0.0, 1.0)
    }
}

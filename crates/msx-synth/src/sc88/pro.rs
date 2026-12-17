// made in Kim.T.W. 수정일 : 2026-12-13
//! SC-88Pro 보드 — SC-88 과 같은 H8/510 CPU · XP 음색 칩 · 서브 MCU 에 효과 칩 LSP 가 붙는다.
//! gearmulator `88emu` 의 `boards/sc88pro.cpp` 이식 (GPL-3.0). 같은 보드에 세 제품이 올라간다 ([`Variant`]):
//! SC-88Pro(와 머리 없는 VE-GS Pro) · SK-88Pro(건반, 건반·조절기는 안 달림) · SC-880(점 화면, SRAM 256 KiB).
//!
//! 주소 24비트 쪽 지도 (페이지 = 주소 >> 16):
//! - 00~7F 펌웨어 롬 (Pro 1 MiB, SK-88Pro·SC-880 2 MiB — 이미지 크기마다 되풀이)
//! - C0~C7 SRAM (Pro·SK 64 KiB 되풀이, SC-880 256 KiB = C0~C3 이고 한 번 되풀이) · C8 XP · E0~E7 서브 MCU(앞 0x100 바이트) · EF 게이트 어레이 · F0 LSP
//!
//! 힙이 없다: [`Sc88Pro`] 는 약 2.3 MiB 라 호출 쪽이 펌웨어 페이지에 한 번 놓는다 (`new` 는 `const`).
//! 롬은 호출 쪽이 들고 있다가 빌려 준다: 펌웨어(글자 짝 바로잡힘)와 핀 순서를 푼 웨이브 롬 20 MiB (세 제품이 같은 웨이브 세트).
//! 제품은 [`Sc88Pro::setup_variant`] 로 고른다. [`Sc88Pro::setup`] 은 예전처럼 SC-88Pro (펌웨어가 머리 없는 판이면 VE-GS Pro).

use super::h8500::{BusClass, ChipModel, H8500, Host, Pins};
use super::lsp::Lsp;
use crate::sc8850::par::{ParRun, SerialRun};
pub use super::sc880_lcd::{LCD_HEIGHT, LCD_WIDTH};
use super::sc880_lcd::Sc880Lcd;
use super::submcu::{Record, Sc88SubMcu, TX_WRITE};
use super::xp::{PhysicalWaveRomWidth, SerialBus, WaveRoms, Xp};
use crate::cm32p::board::Lcd;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u64 = 10_000_000;
/// 펌웨어 롬 크기 (SC-88Pro)
pub const ROM_SIZE: usize = 0x10_0000;
/// SK-88Pro 와 SC-880 의 펌웨어 롬 크기
pub const ROM_SIZE_2M: usize = 0x20_0000;
/// SK-88Pro 프로그램 EPROM 크기 (이것과 SC-88Pro 컨트롤 롬으로 2 MiB 이미지를 짠다)
pub const SK_PROGRAM_SIZE: usize = 0x8_0000;
/// SC-88Pro·SK-88Pro 의 SRAM 크기
const SRAM_SIZE: usize = 0x1_0000;
/// SC-880 의 SRAM 크기 (페이지 C0~C3 를 채우고 한 번 되풀이)
const SRAM_SIZE_880: usize = 0x4_0000;
/// 배열 크기: 가장 큰 SRAM
const SRAM_MAX: usize = SRAM_SIZE_880;

/// 같은 보드가 올라가는 제품
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// SC-88Pro (펌웨어가 머리 없는 판이면 VE-GS Pro 로 자동 인식)
    Sc88Pro,
    /// SK-88Pro 건반 (2 MiB 이미지는 [`build_sk88pro_image`] 로 짠다)
    Sk88Pro,
    /// SC-880 (2 MiB 컨트롤 롬, SRAM 256 KiB, 점 화면)
    Sc880,
}

impl Variant {
    /// 이 제품의 펌웨어 롬 크기
    pub const fn rom_size(self) -> usize {
        match self {
            Variant::Sc88Pro => ROM_SIZE,
            Variant::Sk88Pro | Variant::Sc880 => ROM_SIZE_2M,
        }
    }

    const fn sram_size(self) -> usize {
        match self {
            Variant::Sc880 => SRAM_SIZE_880,
            _ => SRAM_SIZE,
        }
    }

    /// 배터리 전압을 재는 아날로그 입력 채널 (SK-88Pro 만 2)
    const fn battery_channel(self) -> u8 {
        match self {
            Variant::Sk88Pro => 2,
            _ => 0,
        }
    }
}

/// SC-88Pro 앞면 단추 자리 (`set_buttons` 비트 번호). 0 번은 안 달린 자리다.
/// 2026-12-12 진짜 롬(SC-88 1.01·SC-88Pro)으로 비트를 하나씩 눌러 확인한 것 더함 (시험 `lower_row_preview_mute_and_eq_on_pro_and_sk88pro`):
/// MUTE 는 SC-55 번호표의 5 (LCD 에는 안 보이고 소리만 꺼짐), 1 은 Pro 에서 SC-88 MAP (이름 앞에 `'` = SC-88 맵 음색 — 처음엔 PART EQ 로 봤으나
/// 88emu `sc88pro.h` 표·Nuked-SC55-P256 과 맞춰 고침), SC-88 에서는 같은 자리가 EQ 단추 (88emu `sc88types.h`, 화면엔 안 보임),
/// PREVIEW 는 7 (견본 음이 남), 아래 흔들단추 넷은 24·25 / 26·27 / 28·29 / 30·31.
/// 24 = EFX (SC-88 은 USER INST 쪽 화면), 25 = SELECT (편집 화면 쪽 넘기기), 그 화면에서 26~31 은 세 값의 −/+ (ATTACK·DECAY·RELEASE 자리, EFX 화면에서는 TYPE 등).
#[allow(missing_docs)]
pub mod pro_button {
    pub const SC88_MAP: u8 = 1;
    /// SC-88(Pro 아님) 의 EQ 단추 — Pro 의 SC-88 MAP 과 같은 자리
    pub const EQ: u8 = 1;
    pub const SC55_MAP: u8 = 2;
    pub const INST_L: u8 = 3;
    pub const INST_R: u8 = 4;
    pub const MUTE: u8 = 5;
    pub const INST_ALL: u8 = 6;
    pub const PREVIEW: u8 = 7;
    pub const EFX: u8 = 24;
    pub const SELECT: u8 = 25;
    pub const LOW2_L: u8 = 26;
    pub const LOW2_R: u8 = 27;
    pub const LOW3_L: u8 = 28;
    pub const LOW3_R: u8 = 29;
    pub const LOW4_L: u8 = 30;
    pub const LOW4_R: u8 = 31;
}

/// SK-88Pro 앞면 단추 자리 (2026-12-12 진짜 롬으로 MUTE 5·SC-88 MAP 7·EFX 30·SELECT 31 확인 — 6·7 이름은 88emu `sc88pro.h` 표대로 SC-55 MAP·SC-88 MAP.
/// 이 매트릭스에는 PREVIEW 가 없다)
#[allow(missing_docs)]
pub mod sk_button {
    pub const SHIFT: u8 = 3;
    pub const ALL: u8 = 4;
    pub const MUTE: u8 = 5;
    pub const SC55_MAP: u8 = 6;
    pub const SC88_MAP: u8 = 7;
    pub const PART_L: u8 = 12;
    pub const EFX: u8 = 30;
    pub const SELECT: u8 = 31;
}

/// SC-880 앞면 단추 자리 (펌웨어 스위치 시험표 순서). 세로 줄은 낮을 때 골라진다.
#[allow(missing_docs)]
pub mod sc880_button {
    pub const WRITE: u8 = 0;
    pub const ENTER: u8 = 1;
    pub const INFO: u8 = 2;
    pub const EXIT: u8 = 3;
    pub const DIAL_INC: u8 = 4;
    pub const PREVIEW: u8 = 6;
    pub const DIAL_PUSH: u8 = 7;
    pub const TONE: u8 = 8;
    pub const SYSTEM: u8 = 9;
    pub const RHYTHM: u8 = 10;
    pub const UTILITY: u8 = 11;
    pub const DIAL_DEC: u8 = 12;
    pub const PERF: u8 = 16;
    pub const MFX: u8 = 17;
    pub const PATCH: u8 = 18;
    pub const EDIT: u8 = 19;
    pub const RIGHT: u8 = 20;
    pub const PART_L: u8 = 24;
    pub const LEFT: u8 = 25;
    pub const UP: u8 = 26;
    pub const DOWN: u8 = 27;
    pub const PART_R: u8 = 28;
}

/// SK-88Pro 의 2 MiB 이미지를 짠다 (원본 `buildSk88ProImage`): 프로그램 EPROM 512 KiB 의 앞 128 KiB 는 벡터표와 000000 쪽 코드,
/// 그 뒤 000000 의 20000~FFFFF 는 SC-88Pro 컨트롤 롬(CPU 순서, 1 MiB)의 같은 자리(음색 자료), EPROM 전체가 100000 에 한 번 더 놓인다.
/// 둘 다 글자 짝이 바로잡힌 CPU 순서여야 한다. `out` 은 정확히 2 MiB. 크기가 틀리면 `false`.
pub fn build_sk88pro_image(program: &[u8], sc88pro_control: &[u8], out: &mut [u8]) -> bool {
    const LOW_CODE: usize = 0x2_0000;
    const MIRROR: usize = 0x10_0000;
    if program.len() != SK_PROGRAM_SIZE || sc88pro_control.len() != ROM_SIZE || out.len() != ROM_SIZE_2M {
        return false;
    }
    out.fill(0xff);
    out[..LOW_CODE].copy_from_slice(&program[..LOW_CODE]);
    out[LOW_CODE..ROM_SIZE].copy_from_slice(&sc88pro_control[LOW_CODE..]);
    out[MIRROR..MIRROR + SK_PROGRAM_SIZE].copy_from_slice(program);
    true
}
/// 웨이브 롬 전체 크기 (A 8 MiB + B 8 MiB + C 4 MiB)
pub const WAVE_SIZE: usize = 20 * 1024 * 1024;
/// 웨이브 롬을 칩 선택선에 나눠 거는 조각 크기
pub const WAVE_WINDOW: usize = 0x40_0000;
const CYCLES_PER_SAMPLE: u64 = CPU_CLOCK_HZ / SAMPLE_RATE as u64;
const CYCLES_FRAC: u32 = (CPU_CLOCK_HZ % SAMPLE_RATE as u64) as u32;
const POWER_ON_MIDI_DELAY: u32 = SAMPLE_RATE;
const ANALOG_BATTERY: u16 = 0x2a0;
const P5_STRAPS: u8 = 0x2d;
const LCD_READY_DELAY: u64 = 12;
const MIDI_BITS_PER_BYTE: u32 = 10;
const MIDI_BAUD: u32 = 31_250;
const SM_WINDOW: u16 = 0x100;
const SYSEX_STAGE: u16 = 0x14;
const SM_VERSION_HI: u16 = 0xC0;
const SM_VERSION_LO: u16 = 0xC1;
const SM_START: u16 = 0xC2;
const SM_COMMAND: u16 = 0xDC;
const SM_CHANNEL: u16 = 0xDD;
const SM_PARAM1: u16 = 0xDE;
const SM_PARAM2: u16 = 0xDF;
const SM_SEMAPHORE: u16 = 0xFD;
const SM_PANEL_DATA: u16 = 0xFE;
const GA_LEDS: u16 = 0xC100;
const GA_LED_CONTROL: u16 = 0xC101;
const GA_IRQ_STATUS: u16 = 0xC104;
const GA_IRQ_MASK: u16 = 0xC105;
const GA_LCD_START: u16 = 0xC11E;
const GA_LCD_INSTR: u16 = 0xC11F;
const GA_LCD_DATA: u16 = 0xC120;
const GA_LCD_DATA_END: u16 = 0xC12C;
const LCD_BURST: usize = (GA_LCD_DATA_END - GA_LCD_DATA + 1) as usize;
const IRQ_GA: usize = 0;
const IRQ_XP: usize = 1;
const IRQ_SUB: usize = 2;
/// LSP 로 보내는 XP 낱말의 위 18비트만 쓴다
const SEND_MASK: i32 = !0x3f;
/// SCI 로 받는 MIDI 줄 (바이트)
const SERIAL_Q: usize = 255;
/// 바이트 사이 표본 수 (31250 baud, 10비트 = 320 µs)
const SERIAL_GAP: u8 = 10;

/// 보드의 작은 상태들
struct Io {
    now: u64,
    pins: Pins,
    scan_column: u8,
    leds: u8,
    led_control: u8,
    buttons: u32,
    ga_int: [bool; 4],
    ga_irq_mask: u8,
    ga_int_trigger: u8,
    lcd_instr: u8,
    lcd_staged: u8,
    lcd_buffer: [u8; LCD_BURST],
    lcd_due: u64,
    sub_started: bool,
    mailbox: Record,
    mailbox_full: bool,
    midi_wire_delay: u32,
    midi_wire_frac: u32,
    /// P3DR 에 마지막으로 쓴 값 (비트 7 = LSP 되돌림 허용)
    p3dr: u8,
    /// P6DR 비트 0 (SC-88Pro 의 대기 처리 루틴이 내리고 올림)
    lcd_enabled: bool,
}

impl Io {
    const fn new() -> Self {
        Self {
            now: 0,
            pins: Pins::NONE,
            scan_column: 0,
            leds: 0,
            led_control: 0,
            buttons: 0,
            ga_int: [false; 4],
            ga_irq_mask: 0x0f,
            ga_int_trigger: 0,
            lcd_instr: 0,
            lcd_staged: 0,
            lcd_buffer: [0; LCD_BURST],
            lcd_due: u64::MAX,
            sub_started: false,
            mailbox: Record::new(),
            mailbox_full: false,
            midi_wire_delay: 0,
            midi_wire_frac: 0,
            p3dr: 0,
            lcd_enabled: true,
        }
    }

    fn ga_set_int(&mut self, line: usize, level: bool) -> bool {
        if line < self.ga_int.len() {
            if level && !self.ga_int[line] && self.ga_irq_mask & (1 << line) == 0 {
                self.ga_int_trigger = (line + 1) as u8;
            }
            self.ga_int[line] = level;
        }
        self.ga_int_trigger != 0
    }

    fn irq(&mut self, line: usize, level: bool) {
        self.pins.irq[line] = Some((false, level));
    }
}

/// 미뤄 둔 LSP 한 표본의 입력
#[derive(Clone, Copy)]
struct LspPend {
    /// XP B 줄 두 낱말 (위 18비트)
    send: (i32, i32),
    /// 그 표본 때 되돌림 문(P3 비트 7)이 열려 있었나
    gate: bool,
}

/// 미뤄 둔 LSP 한 표본을 하고, 다음 XP 표본 앞에 A 줄로 넣을 값을 `back` 에. 미룬 것이 없으면 아무것도 안 함
fn lsp_run(lsp: &mut Lsp, pend: &mut Option<LspPend>, back: &mut Option<[i32; 2]>) {
    if let Some(p) = pend.take() {
        let ret = lsp.process(p.send);
        *back = Some(if p.gate { [ret.0 >> 8, ret.1 >> 8] } else { [0, 0] });
    }
}

/// CPU 버스에 붙은 장치들 ([`Host`] 를 구현) — 한 번 달릴 때마다 `Sc88Pro` 의 칸을 빌려 만든다
struct Bus<'a> {
    io: &'a mut Io,
    xp: &'a mut Xp,
    sub: &'a mut Sc88SubMcu,
    lsp: &'a mut Lsp,
    lsp_pend: &'a mut Option<LspPend>,
    lsp_back: &'a mut Option<[i32; 2]>,
    sram: &'a mut [u8; SRAM_MAX],
    sram_mask: usize,
    variant: Variant,
    sub_ram: &'a mut [u8; SM_WINDOW as usize],
    lcd: &'a mut Lcd,
    glcd: &'a mut Sc880Lcd,
    rom: &'a [u8],
    roms: WaveRoms<'a>,
}

impl Bus<'_> {
    fn xp_irq(&mut self) {
        if let Some(l) = self.xp.take_irq_change() {
            self.io.irq(IRQ_XP, l);
        }
    }

    fn ext_read8(&mut self, addr: u32) -> u8 {
        let off = addr as u16;
        match addr >> 16 {
            0x00..=0x7f => self.rom.get(addr as usize & self.rom.len().wrapping_sub(1)).copied().unwrap_or(0xff),
            0xc0..=0xc7 => self.sram[addr as usize & 0x7_ffff & self.sram_mask],
            0xc8 => {
                let v = self.xp.host_read8(off, &self.roms);
                self.xp_irq();
                v
            }
            0xe0..=0xe7 => self.sub_read(off),
            0xef => self.ga_read(off),
            0xf0 => {
                // 미뤄 둔 LSP 표본을 먼저 (차례대로라면 이미 돌았을 것)
                lsp_run(self.lsp, self.lsp_pend, self.lsp_back);
                self.lsp.host_read(off & 0xf)
            }
            _ => 0xff,
        }
    }

    fn ext_write8(&mut self, addr: u32, v: u8) {
        let off = addr as u16;
        match addr >> 16 {
            0xc0..=0xc7 => self.sram[addr as usize & 0x7_ffff & self.sram_mask] = v,
            0xc8 => {
                self.xp.host_write8(off, v);
                self.xp_irq();
            }
            0xe0..=0xe7 => self.sub_write(off, v),
            0xef => self.ga_write(off, v),
            0xf0 => {
                lsp_run(self.lsp, self.lsp_pend, self.lsp_back);
                self.lsp.host_write(off & 0xf, v)
            }
            _ => {}
        }
    }

    fn sub_read(&mut self, a: u16) -> u8 {
        match a {
            SM_VERSION_HI => 0x01,
            SM_VERSION_LO => 0x23,
            SM_COMMAND => {
                self.io.irq(IRQ_SUB, false);
                self.io.mailbox_full = false;
                self.io.mailbox.command
            }
            SM_CHANNEL => self.io.mailbox.channel,
            SM_PARAM1 => self.io.mailbox.param1,
            SM_PARAM2 => self.io.mailbox.param2,
            SM_SEMAPHORE => 0x80,
            SM_PANEL_DATA => {
                let mut rows = 0xffu8;
                for col in 0..4 {
                    if self.io.scan_column & (1 << col) != 0 {
                        rows &= !((self.io.buttons >> (col * 8)) as u8);
                    }
                }
                rows
            }
            _ => {
                if a < SM_WINDOW {
                    self.sub_ram[usize::from(a)]
                } else {
                    0xff
                }
            }
        }
    }

    fn sub_write(&mut self, a: u16, v: u8) {
        if a >= SM_WINDOW {
            return;
        }
        if usize::from(a) == TX_WRITE {
            self.sub.commit_output(self.sub_ram, v);
        }
        self.sub_ram[usize::from(a)] = v;
        match a {
            SM_START => {
                self.sub.start_output(self.sub_ram);
                self.io.sub_started = true;
            }
            // SC-88Pro 는 세로 줄을 하나만 높이고, SC-880 은 고른 줄을 낮춘다 (0E 0D 0B 07, 쉴 때 0F)
            SM_PANEL_DATA => self.io.scan_column = (if self.variant == Variant::Sc880 { !v } else { v }) & 0x0f,
            _ => {}
        }
    }

    fn ga_read(&mut self, a: u16) -> u8 {
        match a {
            GA_LEDS => self.io.leds,
            GA_LED_CONTROL => self.io.led_control,
            GA_IRQ_MASK => self.io.ga_irq_mask,
            GA_IRQ_STATUS => {
                let s = self.io.ga_int_trigger;
                self.io.ga_int_trigger = 0;
                self.io.irq(IRQ_GA, false);
                s
            }
            _ => 0xff,
        }
    }

    fn ga_write(&mut self, a: u16, v: u8) {
        match a {
            GA_LEDS => self.io.leds = v,
            GA_LED_CONTROL => self.io.led_control = v,
            GA_IRQ_MASK => self.io.ga_irq_mask = v,
            GA_LCD_INSTR => self.io.lcd_instr = v,
            GA_LCD_START => self.lcd_burst(v & 1 != 0),
            GA_LCD_DATA..=GA_LCD_DATA_END => {
                let idx = usize::from(a - GA_LCD_DATA);
                self.io.lcd_buffer[idx] = v;
                if idx >= usize::from(self.io.lcd_staged) {
                    self.io.lcd_staged = (idx + 1) as u8;
                }
            }
            _ => {}
        }
    }

    fn lcd_burst(&mut self, data_only: bool) {
        // SC-880 은 같은 길에 글자 모듈 대신 점 화면이 달린다
        let graphic = self.variant == Variant::Sc880;
        if !data_only {
            if graphic {
                self.glcd.write_instruction(self.io.lcd_instr);
            } else {
                self.lcd.write(false, self.io.lcd_instr);
            }
        }
        for i in 0..usize::from(self.io.lcd_staged) {
            if graphic {
                self.glcd.write_data(self.io.lcd_buffer[i]);
            } else {
                self.lcd.write(true, self.io.lcd_buffer[i]);
            }
        }
        self.io.lcd_staged = 0;
        self.io.lcd_due = self.io.now + LCD_READY_DELAY;
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        self.ext_read8(addr)
    }

    fn write8(&mut self, addr: u32, v: u8) {
        self.ext_write8(addr, v);
    }

    fn port_read(&mut self, port: u8, _value: u8) -> u8 {
        match port {
            3 => self.io.p3dr,
            4 => 0x00,
            5 => P5_STRAPS,
            // 호환 지도 줄: 낮게 읽혀야 원래 지도가 된다
            7 => 0xf3,
            // 비트 1 = XP 인터럽트 선 (낮을 때 요청)
            8 if self.xp.interrupt_state() => 0xfd,
            8 => 0xff,
            // 안 달린 입력은 위로 당겨져 있다
            _ => 0xff,
        }
    }

    fn port_write(&mut self, port: u8, dr: u8, _ddr: u8) -> Option<u8> {
        if port == 3 {
            self.io.p3dr = dr;
        } else if port == 6 && self.variant == Variant::Sc88Pro {
            // 대기 처리 루틴이 P6DR 비트 0 을 내리고 올린다 (SK-88Pro 는 아래 넷을 숫자로 쓰고 SC-880 이 어디에 거는지는 모른다)
            self.io.lcd_enabled = dr & 1 != 0;
        }
        Some(dr)
    }

    fn adc_sample(&mut self, ch: u8) -> Option<u16> {
        Some(if ch == self.variant.battery_channel() { ANALOG_BATTERY } else { 0 })
    }

    fn device_time(&mut self, now: u64) {
        self.io.now = now;
    }

    fn take_pins(&mut self) -> Pins {
        core::mem::replace(&mut self.io.pins, Pins::NONE)
    }
}

/// 한 번 달릴 때마다 보드의 칸들을 빌려 [`Bus`] 를 만든다 (칸마다 따로 빌려야 하므로 함수가 아니라 글 바꿈이다)
macro_rules! make_bus {
    ($s:ident, $rom:expr, $roms:expr) => {
        Bus {
            io: &mut $s.io,
            xp: &mut $s.xp,
            sub: &mut $s.sub,
            lsp: &mut $s.lsp,
            lsp_pend: &mut $s.lsp_pend,
            lsp_back: &mut $s.lsp_back,
            sram: &mut $s.sram,
            sram_mask: $s.variant.sram_size() - 1,
            variant: $s.variant,
            sub_ram: &mut $s.sub_ram,
            lcd: &mut $s.lcd,
            glcd: &mut $s.glcd,
            rom: $rom,
            roms: *$roms,
        }
    };
}

/// SC-88Pro 보드 한 장
pub struct Sc88Pro {
    h8: H8500,
    xp: Xp,
    sub: Sc88SubMcu,
    lsp: Lsp,
    /// 미뤄 둔 LSP 한 표본 (앞 표본의 XP 보내기와 그때의 되돌림 문). 다음 표본의 XP 목소리 준비와 동시에 하거나, CPU 가 LSP 를 만지기 직전에 한다
    lsp_pend: Option<LspPend>,
    /// 다음 XP 표본 앞에 A 줄로 넣을 LSP 되돌림 (예전에는 LSP 바로 뒤에 넣던 것)
    lsp_back: Option<[i32; 2]>,
    lcd: Lcd,
    io: Io,
    sram: [u8; SRAM_MAX],
    sub_ram: [u8; SM_WINDOW as usize],
    glcd: Sc880Lcd,
    variant: Variant,
    cycle_target: u64,
    cycle_frac: u32,
    samples_rendered: u32,
    xp_enabled: bool,
    valid: bool,
    /// 패널 서브 MCU 가 없는 머리 없는 기종(VE-GS Pro): MIDI 를 H8 의 SCI 로 받는다
    serial_midi: bool,
    serial_q: [u8; SERIAL_Q],
    serial_head: u8,
    serial_len: u8,
    serial_wait: u8,
}

impl Default for Sc88Pro {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc88Pro {
    /// 빈 보드. 쓰기 전에 [`Sc88Pro::setup`] 을 부른다.
    pub const fn new() -> Self {
        Self {
            h8: H8500::new(ChipModel::H8_510, 4),
            xp: Xp::new(),
            sub: Sc88SubMcu::new(SYSEX_STAGE, SM_COMMAND - SYSEX_STAGE),
            lsp: Lsp::new(),
            lsp_pend: None,
            lsp_back: None,
            lcd: Lcd::new(),
            io: Io::new(),
            sram: [0; SRAM_MAX],
            sub_ram: [0; SM_WINDOW as usize],
            glcd: Sc880Lcd::new(),
            variant: Variant::Sc88Pro,
            cycle_target: 0,
            cycle_frac: 0,
            samples_rendered: 0,
            xp_enabled: true,
            valid: false,
            serial_midi: false,
            serial_q: [0; SERIAL_Q],
            serial_head: 0,
            serial_len: 0,
            serial_wait: 0,
        }
    }

    /// 버스를 짜고 전원을 켠다 (SC-88Pro, 펌웨어가 머리 없는 판이면 VE-GS Pro). `rom` = 펌웨어 1 MiB, `wave_len` = 웨이브 롬 전체 크기 (4 MiB 칩 선택선 개수를 정함).
    /// 롬 크기가 틀리면 `false`
    pub fn setup(&mut self, rom: &[u8], wave_len: usize) -> bool {
        self.setup_variant(rom, wave_len, Variant::Sc88Pro)
    }

    /// 제품을 골라 버스를 짜고 전원을 켠다. `rom` 크기는 제품마다 다르다 ([`Variant::rom_size`]: Pro 1 MiB, SK-88Pro·SC-880 2 MiB). 크기가 틀리면 `false`.
    /// 공장 초기화는 하지 않는다 (필요하면 [`Sc88Pro::factory_reset`]).
    pub fn setup_variant(&mut self, rom: &[u8], wave_len: usize, variant: Variant) -> bool {
        if rom.len() != variant.rom_size() || wave_len < WAVE_WINDOW {
            return false;
        }
        if self.variant != variant {
            self.sram.fill(0);
        }
        self.variant = variant;
        let rom_len = rom.len();
        self.h8.init(ChipModel::H8_510, 4);
        // 마스크 롬: 페이지 0 은 레지스터 칸(0xFE80~) 앞까지, 페이지 1 부터 끝까지
        self.h8.map_memory(0x0_0000, 0xfe80, BusClass::W16S2, 0);
        self.h8.map_memory(0x1_0000, (rom_len - 0x1_0000) as u32, BusClass::W16S2, 0);
        // 롬 되풀이 칸(데이터 읽기용)과 나머지는 보드의 페이지 풀이
        self.h8.map_device(rom_len as u32, 0x80_0000 - rom_len as u32, BusClass::W16S2, 0);
        self.h8.map_device(0xc0_0000, 0x9_0000, BusClass::W16S2, 0);
        self.h8.map_device(0xe0_0000, 0x8_0000, BusClass::W16S3, 0);
        self.h8.map_device(0xef_0000, 0x2_0000, BusClass::W16S3, 0);
        self.h8.invalidate_all();
        for cs in 0..5usize.min(wave_len / WAVE_WINDOW) {
            self.xp.map_wave_rom(cs, PhysicalWaveRomWidth::Bits16, 0, 0);
        }
        self.valid = true;
        self.serial_midi = serial_midi_rom(rom);
        self.power_cycle(rom, &WaveRoms::EMPTY);
        true
    }

    /// 전원을 다시 넣은 상태로 (배터리 램은 그대로)
    pub fn power_cycle(&mut self, rom: &[u8], roms: &WaveRoms<'_>) {
        if !self.valid {
            return;
        }
        self.xp.reset();
        {
            let mut bus = make_bus!(self, rom, roms);
            self.h8.reset(&mut bus);
        }
        self.h8.adc_set_input(usize::from(self.variant.battery_channel()), ANALOG_BATTERY);
        self.lcd.reset();
        self.glcd.reset();
        self.lsp.clear();
        self.lsp_pend = None;
        self.lsp_back = None;
        self.samples_rendered = 0;
        self.serial_head = 0;
        self.serial_len = 0;
        self.serial_wait = 0;
        self.cycle_target = self.h8.now();
        self.cycle_frac = 0;
        self.io = Io::new();
        self.sub_ram.fill(0);
        self.sub.reset();
    }

    /// 앞면 버튼 비트판 (눌림 = 1). 비트 번호는 제품마다 다르다 ([`pro_button`] · [`sk_button`] · [`sc880_button`] 의 번호).
    /// SC-88Pro 의 0 번은 안 달린 자리라 무시한다.
    pub fn set_buttons(&mut self, bitmap: u32) {
        self.io.buttons = if self.variant == Variant::Sc88Pro { bitmap & !1 } else { bitmap };
    }

    /// 지금 제품
    pub fn variant(&self) -> Variant {
        self.variant
    }

    /// 서브 MCU 기록 대기줄이 차서 버린 기록 수 (진단)
    pub fn midi_dropped(&self) -> u32 {
        self.sub.dropped_records()
    }

    /// 한 곳(`source` 0~2)에서 온 MIDI 바이트. 서브 MCU 가 없는 기종은 SCI 로 보낼 줄에 쌓는다 (`source` 0 은 SCI0, 1 은 SCI1)
    pub fn midi_in(&mut self, source: u8, byte: u8) {
        if self.serial_midi {
            if usize::from(self.serial_len) < SERIAL_Q {
                let at = (usize::from(self.serial_head) + usize::from(self.serial_len)) % SERIAL_Q;
                self.serial_q[at] = byte;
                self.serial_len += 1;
            }
            return;
        }
        self.sub.midi_in(source, byte);
    }

    /// 서브 MCU 없이 SCI 로 MIDI 를 받는 기종인지 (VE-GS Pro)
    pub fn uses_serial_midi(&self) -> bool {
        self.serial_midi
    }

    /// 서브 MCU 가 내보낸 MIDI OUT 바이트 하나
    pub fn midi_out(&mut self) -> Option<u8> {
        self.sub.pop_midi_out()
    }

    /// 서비스 LCD
    pub fn lcd(&self) -> &Lcd {
        &self.lcd
    }

    /// 지금 소리 내는 목소리 수 (XP 한 칩, 읽기 전용)
    pub fn active_voices(&self) -> u8 {
        self.xp.active_voices()
    }

    /// 점 화면 (SC-880 만 쓴다. 다른 제품은 빈 화면)
    pub fn graphic_lcd(&self) -> &Sc880Lcd {
        &self.glcd
    }

    /// 점 화면을 그림으로 그린다 (SC-880): 한 점에 한 바이트 (0/1), 가로 [`LCD_WIDTH`] x 세로 [`LCD_HEIGHT`], `out` 은 그 곱 이상.
    pub fn render_lcd(&self, out: &mut [u8]) {
        self.glcd.render_mono(out);
    }

    /// 점 화면이 있는 제품인가 (SC-880)
    pub fn has_graphic_lcd(&self) -> bool {
        self.variant == Variant::Sc880
    }

    /// 대기 처리가 P6DR 비트 0 으로 화면을 끄고 켠 상태 (SC-88Pro 만 뜻이 있음)
    pub fn lcd_enabled(&self) -> bool {
        self.io.lcd_enabled
    }

    /// 앞면 LED 레지스터(게이트 어레이 C100)를 그대로. 제품별로 풀이한 값은 [`Sc88Pro::lamps`]
    pub fn leds(&self) -> u8 {
        self.io.leds
    }

    /// 제품에 맞게 풀이한 램프 (켜짐 = 1). SC-88Pro: 비트 0~7 = LDD0~7 (7 은 초록), 비트 8 = 빨간 User Inst (LDS0 이 1 이면 전부 꺼짐).
    /// SK-88Pro: ALL·MUTE·SC-55 MAP·SC-88 MAP 이 LDD4~7 이라 4 칸 내려 보인다.
    /// SC-880: 비트 0~7 = UTILITY SYSTEM EDIT M-FX PERFORM PATCH TONE RHYTHM, 비트 8 = WRITE, 비트 9 = INFO (WRITE·INFO 는 C101 비트 0·1 이 낮을 때).
    pub fn lamps(&self) -> u16 {
        let (leds, ctl) = (self.io.leds, self.io.led_control);
        match self.variant {
            Variant::Sk88Pro => u16::from(leds >> 4),
            Variant::Sc880 => u16::from(leds) | ((u16::from(!ctl) & 3) << 8),
            Variant::Sc88Pro if ctl & 1 != 0 => 0,
            Variant::Sc88Pro => u16::from(leds) | ((u16::from(ctl) & 2) << 7),
        }
    }

    /// 공장 초기화: 매뉴얼의 앞면 단추 순서를 실제 단추 행렬로 눌러 배터리 램을 처음 상태로 만들고 전원을 다시 넣는다 (원본 `runFactoryReset`).
    /// 소리 없이 약 15 초 어치를 돈다. 머리 없는 VE-GS Pro 는 단추가 없어 아무 일도 안 한다. 배터리 램이 빈 새 보드에서 한 번 부른다.
    /// - SC-880: UTILITY, 오른쪽 5쪽, 아래, ENTER, ENTER (Factory Preset > All > Sure?)
    /// - SK-88Pro: SHIFT 를 누른 채 PART 왼쪽, 떼고 ALL
    /// - SC-88Pro: SELECT 를 누른 채 INST 양쪽 화살표, 떼고 INST ALL 로 `Init. All`, 그 뒤 켜진 MAP 램프를 SC-55 MAP 단추로 꺼 Native 로
    pub fn factory_reset(&mut self, rom: &[u8], roms: &WaveRoms<'_>) {
        if !self.valid || self.serial_midi {
            return;
        }
        const BOOT_WAIT: u32 = 8 * SAMPLE_RATE;
        const MODIFIER_LEAD: u32 = SAMPLE_RATE / 20;
        const CHORD_HOLD: u32 = SAMPLE_RATE / 10;
        const KEY_GAP: u32 = SAMPLE_RATE / 4;
        const EXECUTE_HOLD: u32 = SAMPLE_RATE / 10;
        const EXECUTE_SETTLE: u32 = 2 * SAMPLE_RATE;
        let bit = |n: u8| 1u32 << n;
        let xp_was = self.xp_enabled;
        self.xp_enabled = false;
        self.run_samples(BOOT_WAIT, rom, roms);
        match self.variant {
            Variant::Sc880 => {
                let press = |b: &mut Self, n: u8| {
                    b.set_buttons(bit(n));
                    b.run_samples(EXECUTE_HOLD, rom, roms);
                    b.set_buttons(0);
                    b.run_samples(KEY_GAP, rom, roms);
                };
                press(self, sc880_button::UTILITY);
                for _ in 0..5 {
                    press(self, sc880_button::RIGHT);
                }
                press(self, sc880_button::DOWN);
                press(self, sc880_button::ENTER);
                press(self, sc880_button::ENTER);
                self.run_samples(EXECUTE_SETTLE, rom, roms);
            }
            Variant::Sk88Pro => {
                self.set_buttons(bit(sk_button::SHIFT));
                self.run_samples(MODIFIER_LEAD, rom, roms);
                self.set_buttons(bit(sk_button::SHIFT) | bit(sk_button::PART_L));
                self.run_samples(CHORD_HOLD, rom, roms);
                self.set_buttons(bit(sk_button::SHIFT));
                self.run_samples(MODIFIER_LEAD, rom, roms);
                self.set_buttons(0);
                self.run_samples(KEY_GAP, rom, roms);
                self.set_buttons(bit(sk_button::ALL));
                self.run_samples(EXECUTE_HOLD, rom, roms);
                self.set_buttons(0);
                self.run_samples(EXECUTE_SETTLE, rom, roms);
            }
            Variant::Sc88Pro => {
                self.set_buttons(bit(pro_button::SELECT));
                self.run_samples(MODIFIER_LEAD, rom, roms);
                self.set_buttons(bit(pro_button::SELECT) | bit(pro_button::INST_L) | bit(pro_button::INST_R));
                self.run_samples(CHORD_HOLD, rom, roms);
                self.set_buttons(bit(pro_button::SELECT));
                self.run_samples(MODIFIER_LEAD, rom, roms);
                self.set_buttons(0);
                self.run_samples(KEY_GAP, rom, roms);
                self.set_buttons(bit(pro_button::INST_ALL));
                self.run_samples(EXECUTE_HOLD, rom, roms);
                self.set_buttons(0);
                self.run_samples(EXECUTE_SETTLE, rom, roms);
                // 공장 초기화는 고른 호환 지도를 남겨 두므로 (SC-88 MAP), 매뉴얼의 기본인 Native 로 두 지도 램프(LDD2·3)를 끈다
                for _ in 0..3 {
                    if self.io.leds & 0x0c == 0 {
                        break;
                    }
                    self.set_buttons(bit(pro_button::SC55_MAP));
                    self.run_samples(CHORD_HOLD, rom, roms);
                    self.set_buttons(0);
                    self.run_samples(KEY_GAP, rom, roms);
                }
            }
        }
        self.xp_enabled = xp_was;
        self.power_cycle(rom, roms);
    }

    fn run_samples(&mut self, n: u32, rom: &[u8], roms: &WaveRoms<'_>) {
        for _ in 0..n {
            self.render_sample(rom, roms);
        }
    }

    /// XP 를 돌릴지
    pub fn set_xp_enabled(&mut self, on: bool) {
        self.xp_enabled = on;
    }

    /// 지금까지 만든 표본 수
    pub fn samples_rendered(&self) -> u32 {
        self.samples_rendered
    }

    /// SCI 로 받는 기종: 줄에서 바이트를 하나씩 전선 간격으로 SCI0 에 넣는다 (전원이 켜진 뒤 1 초는 기다림)
    fn pump_serial(&mut self, rom: &[u8], roms: &WaveRoms<'_>) {
        if !self.serial_midi || self.serial_len == 0 || self.samples_rendered < POWER_ON_MIDI_DELAY {
            return;
        }
        if self.serial_wait != 0 {
            self.serial_wait -= 1;
            return;
        }
        let byte = self.serial_q[usize::from(self.serial_head)];
        self.serial_head = ((usize::from(self.serial_head) + 1) % SERIAL_Q) as u8;
        self.serial_len -= 1;
        self.serial_wait = SERIAL_GAP;
        let mut bus = make_bus!(self, rom, roms);
        self.h8.sci_receive_byte(&mut bus, 0, byte, false, false);
    }

    fn pump_midi_in(&mut self) {
        if !self.io.sub_started || self.samples_rendered < POWER_ON_MIDI_DELAY {
            return;
        }
        if self.io.midi_wire_delay != 0 {
            self.io.midi_wire_delay -= 1;
            return;
        }
        if self.io.mailbox_full {
            return;
        }
        let Some(rec) = self.sub.pop_record() else { return };
        self.io.mailbox = rec;
        for (i, &b) in rec.payload().iter().enumerate() {
            let at = usize::from(SYSEX_STAGE) + i;
            if at < SM_WINDOW as usize {
                self.sub_ram[at] = b;
            }
        }
        self.io.mailbox_full = true;
        self.h8.set_irq_pin(IRQ_SUB as u8, true);
        let units = u32::from(rec.wire_bytes) * SAMPLE_RATE * MIDI_BITS_PER_BYTE + self.io.midi_wire_frac;
        self.io.midi_wire_delay = units / MIDI_BAUD;
        self.io.midi_wire_frac = units % MIDI_BAUD;
    }

    fn run_to(&mut self, target: u64, rom: &[u8], roms: &WaveRoms<'_>) {
        while self.h8.now() < target {
            let now = self.h8.now();
            if self.io.lcd_due <= now {
                self.io.lcd_due = u64::MAX;
                self.io.ga_set_int(0, false);
                let level = self.io.ga_set_int(0, true);
                self.h8.set_irq_pin(IRQ_GA as u8, level);
                continue;
            }
            let end = target.min(self.io.lcd_due);
            let mut bus = make_bus!(self, rom, roms);
            self.h8.run(&mut bus, end - now);
        }
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값)
    pub fn render_sample(&mut self, rom: &[u8], roms: &WaveRoms<'_>) -> (i32, i32) {
        self.render_sample_par(rom, roms, &SerialRun)
    }

    /// [`Sc88Pro::render_sample`] 과 같되 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 `par` 로 나란히 한다. 결과는 비트까지 같다.
    pub fn render_sample_par(&mut self, rom: &[u8], roms: &WaveRoms<'_>, par: &dyn ParRun) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.samples_rendered = self.samples_rendered.saturating_add(1);
        self.sub.clock_output(&mut self.sub_ram, SAMPLE_RATE);
        self.pump_midi_in();
        self.pump_serial(rom, roms);
        self.cycle_target += CYCLES_PER_SAMPLE;
        self.cycle_frac += CYCLES_FRAC;
        if self.cycle_frac >= SAMPLE_RATE {
            self.cycle_frac -= SAMPLE_RATE;
            self.cycle_target += 1;
        }
        self.run_to(self.cycle_target, rom, roms);
        if !self.xp_enabled {
            lsp_run(&mut self.lsp, &mut self.lsp_pend, &mut self.lsp_back);
            return (0, 0);
        }
        {
            // 앞 표본의 LSP(일꾼 쪽) 와 이번 표본의 XP 목소리 준비(이 코어)는 서로 만지는 값이 없다 — 나란히 해도 차례로 한 것과 같다.
            // 이번 표본 출력(C 줄)은 이번 LSP 를 기다리지 않으므로 LSP 를 한 표본 미뤄도 소리는 같다 (LSP 되돌림은 다음 XP 의 A 줄로만 감)
            let (lsp, pend, back, xp) = (&mut self.lsp, &mut self.lsp_pend, &mut self.lsp_back, &mut self.xp);
            let busy = pend.is_some();
            let mut job = || lsp_run(lsp, pend, back);
            let mut main = || xp.step_voices(roms);
            if busy {
                par.par2(&mut job, &mut main);
            } else {
                main();
            }
        }
        if let Some(b) = self.lsp_back.take() {
            self.xp.dsp.set_serial_input(SerialBus::A, &b);
        }
        self.xp.step_dsp();
        if let Some(l) = self.xp.take_irq_change() {
            self.h8.set_irq_pin(IRQ_XP as u8, l);
        }
        let out = self.xp.output_frame();
        // 효과 칩: B 줄의 두 낱말(위 18비트)을 LSP 에 보내고, 되돌림이 허락되면 24비트 값을 8비트 낮춰 A 줄로 돌려준다 (되돌림 문은 지금 값으로)
        let dsp = &self.xp.dsp;
        let n = dsp.serial_output_count(SerialBus::B);
        let bus_b = dsp.serial_output(SerialBus::B);
        let send = (if n > 0 { bus_b[0] & SEND_MASK } else { 0 }, if n > 1 { bus_b[1] & SEND_MASK } else { 0 });
        self.lsp_pend = Some(LspPend { send, gate: self.io.p3dr & 0x80 != 0 });
        out
    }
}

impl core::fmt::Debug for Sc88Pro {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc88Pro").field("valid", &self.valid).finish_non_exhaustive()
    }
}

/// 펌웨어의 인터럽트 벡터로 알아본다: IRQ2(벡터 37)가 안 쓰는 칸(벡터 2)과 같으면 서브 MCU 가 없는 기종이다 (원본 `m_serialMidi`)
fn serial_midi_rom(rom: &[u8]) -> bool {
    let vec = |v: usize| rom.get(v * 4 + 1..v * 4 + 4).map(|p| (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]));
    vec(37).is_some() && vec(37) == vec(2)
}

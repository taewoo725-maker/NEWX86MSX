// made in Kim.T.W. 수정일 : 2026-12-13
//! SC-88 보드 — H8/510 CPU · XP 음색 칩 · 서브 MCU(MIDI·패널) · 게이트 어레이(LCD·LED·인터럽트)를 묶는다.
//! gearmulator `88emu` 의 `boards/sc88.cpp` 이식 (GPL-3.0). SC-88 · SC-88VL · XPGS 를 다룬다.
//! XPGS(G-800 / XP-GS 카드)는 서브 MCU·LCD 가 없는 머리 없는 보드다: MIDI 는 H8 의 SCI0·SCI1 로 오가고, XP 인터럽트는 IRQ0 로 들어온다.
//!
//! 힙이 없다: `Sc88` 은 약 2 MiB 라 호출 쪽이 펌웨어 페이지에 한 번 놓는다 (`new` 는 `const`).
//! 펌웨어 롬 512 KiB 와 웨이브 롬(2 MiB 짜리 칩 넷, 8 MiB)은 호출 쪽이 들고 있다가 [`Sc88::setup`]·[`Sc88::render_sample`] 에 빌려 준다.
//!
//! 원본과 다른 점 (소리·동작에는 영향 없는 것만):
//! - 게이트 어레이 LCD 준비 펄스는 원본 스케줄러 대신 "12 상태 뒤" 시각을 보드가 들고 있다가 CPU 를 그 시각에서 끊어 처리한다.
//! - MIDI 입력은 원본의 `addMidiEvent`(해석된 이벤트)가 아니라 바이트로 서브 MCU 에 넣는다 ([`Sc88::midi_in`]).
//! - MIDI 출력은 서브 MCU 가 내는 원본 바이트다 ([`Sc88::midi_out`]).

use super::h8500::{BusClass, ChipModel, H8500, Host, Pins};
use super::submcu::{Record, Sc88SubMcu, TX_WRITE};
use super::xp::{PhysicalWaveRomWidth, WaveRoms, Xp};
use crate::cm32p::board::Lcd;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u64 = 10_000_000;
/// 펌웨어 롬 크기
pub const ROM_SIZE: usize = 0x8_0000;
/// 웨이브 롬 칩 하나의 크기
pub const WAVE_CHIP_SIZE: usize = 0x20_0000;
/// 한 표본 동안의 CPU 상태 수와 나머지
const CYCLES_PER_SAMPLE: u64 = CPU_CLOCK_HZ / SAMPLE_RATE as u64;
const CYCLES_FRAC: u32 = (CPU_CLOCK_HZ % SAMPLE_RATE as u64) as u32;
/// 전원을 켠 뒤 이 표본 수가 지날 때까지 MIDI 를 붙들어 둔다 (펌웨어가 파트 상태를 다시 짜는 동안)
const POWER_ON_MIDI_DELAY: u32 = SAMPLE_RATE;
/// A/D 채널 0 의 기본값 (배터리 전압)
const ANALOG_BATTERY: u16 = 0x2a0;
/// P5DR: 보드 설정 스트랩
const P5DR_STRAPS: u8 = 0x2d;
/// LCD 쓰기와 준비 펄스 사이 (CPU 상태)
const LCD_READY_DELAY: u64 = 12;
/// MIDI 한 바이트의 비트 수와 속도
const MIDI_BITS_PER_BYTE: u32 = 10;
const MIDI_BAUD: u32 = 31_250;
/// 포트 1~8 의 데이터 레지스터 자리 (0xFE80 + 값)
const PORT_DR_OFFSET: [u8; 9] = [0, 0x02, 0x03, 0x06, 0x07, 0x0a, 0x0b, 0x0e, 0x0f];
/// 서브 MCU 창 크기와 SysEx 중간 보관 자리
const SM_WINDOW: u16 = 0x100;
const SYSEX_STAGE_OFFSET: u16 = 0x10;
const SM_VERSION_HI: u16 = 0xC0;
const SM_VERSION_LO: u16 = 0xC1;
const SM_START: u16 = 0xC2;
const SM_COMMAND: u16 = 0xDC;
const SM_CHANNEL: u16 = 0xDD;
const SM_PARAM1: u16 = 0xDE;
const SM_PARAM2: u16 = 0xDF;
const SM_SEMAPHORE: u16 = 0xFD;
const SM_PANEL_DATA: u16 = 0xFE;
const SM_PANEL_CTRL: u16 = 0xFF;
/// 게이트 어레이 레지스터
const GA_LEDS: u16 = 0xC100;
const GA_IRQ_STATUS: u16 = 0xC104;
const GA_IRQ_MASK: u16 = 0xC105;
const GA_LCD_START: u16 = 0xC11E;
const GA_LCD_INSTR: u16 = 0xC11F;
const GA_LCD_DATA: u16 = 0xC120;
const GA_LCD_DATA_END: u16 = 0xC12C;
const LCD_BURST: usize = (GA_LCD_DATA_END - GA_LCD_DATA + 1) as usize;
/// 바깥 인터럽트 핀 (IRQ0 = 게이트 어레이, IRQ1 = XP, IRQ2 = 서브 MCU)
const IRQ_GA: usize = 0;
const IRQ_XP: usize = 1;
const IRQ_SUB: usize = 2;
/// XPGS: SCI 로 받는 MIDI 줄 (바이트, 포트마다)
const SERIAL_Q: usize = 255;
/// XPGS: 전선에서 한 바이트가 지나는 시간 (32 kHz 표본 10 개 = 312 us, MIDI 한 바이트 320 us)
const SERIAL_GAP: u8 = 10;
/// XPGS: SCI 로 내보낸 MIDI 바이트 보관 크기 (포트마다)
const SERIAL_OUT_CAP: usize = 1024;

/// 바이트 링 (가득 차면 새것을 버린다)
struct ByteRing {
    buf: [u8; SERIAL_OUT_CAP],
    head: usize,
    len: usize,
}

impl ByteRing {
    const fn new() -> Self {
        Self { buf: [0; SERIAL_OUT_CAP], head: 0, len: 0 }
    }

    fn push(&mut self, v: u8) {
        if self.len < SERIAL_OUT_CAP {
            self.buf[(self.head + self.len) % SERIAL_OUT_CAP] = v;
            self.len += 1;
        }
    }

    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let v = self.buf[self.head];
        self.head = (self.head + 1) % SERIAL_OUT_CAP;
        self.len -= 1;
        Some(v)
    }
}

/// 앞면 버튼 번호 (비트 위치, 열 = 번호 / 8)
pub mod button {
    pub const POWER: u32 = 0;
    pub const INST_L: u32 = 3;
    pub const INST_R: u32 = 4;
    pub const INST_ALL: u32 = 6;
    pub const SELECT: u32 = 25;
}

/// 보드의 작은 상태들 (CPU 버스 쪽에서 만지는 것)
struct Io {
    vl: bool,
    /// XPGS 보드 (서브 MCU·게이트 어레이 없음)
    xpgs: bool,
    /// XPGS: SCI0·SCI1 로 내보낸 MIDI 바이트
    midi_out: [ByteRing; 2],
    now: u64,
    pins: Pins,
    scan_column: u8,
    panel_ctrl: u8,
    leds: u8,
    buttons: u32,
    ga_int: [bool; 4],
    ga_irq_mask: u8,
    ga_int_trigger: u8,
    lcd_instr: u8,
    lcd_staged: u8,
    lcd_buffer: [u8; LCD_BURST],
    /// LCD 준비 펄스를 올릴 CPU 시각
    lcd_due: u64,
    sub_started: bool,
    mailbox: Record,
    mailbox_full: bool,
    midi_wire_delay: u32,
    midi_wire_frac: u32,
}

impl Io {
    const fn new() -> Self {
        Self {
            vl: false,
            xpgs: false,
            midi_out: [ByteRing::new(), ByteRing::new()],
            now: 0,
            pins: Pins::NONE,
            scan_column: 0,
            panel_ctrl: 0,
            leds: 0,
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
        }
    }

    /// 게이트 어레이 선 `line` 을 바꾼다. 돌려주는 값 = IRQ0 에 줄 수준 (한 번이라도 걸린 게 남았나)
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

/// CPU 버스에 붙은 장치들 ([`Host`] 를 구현) — 한 번 달릴 때마다 `Sc88` 의 칸을 빌려 만든다
struct Bus<'a> {
    io: &'a mut Io,
    xp: &'a mut Xp,
    sub: &'a mut Sc88SubMcu,
    sram: &'a mut [u8; 0x1_0000],
    sub_ram: &'a mut [u8; SM_WINDOW as usize],
    lcd: &'a mut Lcd,
    rom: &'a [u8],
    roms: WaveRoms<'a>,
}

impl Bus<'_> {
    fn xp_irq(&mut self) {
        if let Some(l) = self.xp.take_irq_change() {
            self.io.irq(if self.io.xpgs { IRQ_GA } else { IRQ_XP }, l);
        }
    }

    fn ext_read8(&mut self, addr: u32) -> u8 {
        let off = addr as u16;
        match addr >> 16 {
            0 => {
                if off < 0x8000 {
                    self.rom.get(usize::from(off)).copied().unwrap_or(0xff)
                } else {
                    self.sram[usize::from(off)]
                }
            }
            1..=7 => self.rom.get(addr as usize & (ROM_SIZE - 1)).copied().unwrap_or(0xff),
            8 => self.sram[usize::from(off)],
            0xe => {
                if off >= 0x4000 {
                    self.sram[usize::from(off)]
                } else {
                    let v = self.xp.host_read8(off, &self.roms);
                    self.xp_irq();
                    v
                }
            }
            0xf => self.ga_read(off),
            _ => 0xff,
        }
    }

    fn ext_write8(&mut self, addr: u32, v: u8) {
        let off = addr as u16;
        match addr >> 16 {
            0 => {
                if off >= 0x8000 {
                    self.sram[usize::from(off)] = v;
                }
            }
            8 => self.sram[usize::from(off)] = v,
            0xe => {
                if off >= 0x4000 {
                    self.sram[usize::from(off)] = v;
                } else {
                    self.xp.host_write8(off, v);
                    self.xp_irq();
                }
            }
            0xf => self.ga_write(off, v),
            _ => {}
        }
    }

    fn sub_read(&mut self, a: u16) -> u8 {
        match a {
            SM_VERSION_HI => 0x01,
            SM_VERSION_LO => 0x23,
            SM_COMMAND => {
                // 명령을 읽으면 받았다는 뜻: IRQ2 를 내리고 우편함을 비운다
                self.io.irq(IRQ_SUB, false);
                self.io.mailbox_full = false;
                self.io.mailbox.command
            }
            SM_CHANNEL => self.io.mailbox.channel,
            SM_PARAM1 => self.io.mailbox.param1,
            SM_PARAM2 => self.io.mailbox.param2,
            SM_SEMAPHORE => 0x80,
            SM_PANEL_DATA => {
                // 아래 4비트가 열 선택 (하나만 1), 행은 낮을 때 눌림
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
            SM_PANEL_DATA => self.io.scan_column = v & 0x0f,
            SM_PANEL_CTRL => self.io.panel_ctrl = v,
            _ => {}
        }
    }

    fn ga_read(&mut self, a: u16) -> u8 {
        if self.io.xpgs {
            return 0xff;
        }
        if a < SM_WINDOW {
            return self.sub_read(a);
        }
        match a {
            GA_LEDS => self.io.leds,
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
        if self.io.xpgs {
            return;
        }
        if a < SM_WINDOW {
            self.sub_write(a, v);
            return;
        }
        match a {
            GA_LEDS => self.io.leds = v,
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

    /// 보관해 둔 것을 LCD 로 보낸다: 데이터만이 아니면 명령 바이트 먼저, 그다음 글자들
    fn lcd_burst(&mut self, data_only: bool) {
        if !data_only {
            self.lcd.write(false, self.io.lcd_instr);
        }
        for i in 0..usize::from(self.io.lcd_staged) {
            self.lcd.write(true, self.io.lcd_buffer[i]);
        }
        self.io.lcd_staged = 0;
        self.io.lcd_due = self.io.now + LCD_READY_DELAY;
    }

    fn port_read_at(&mut self, addr: u16, value: u8) -> u8 {
        if self.io.xpgs {
            // G-800 보드의 입력 단자 값 (부팅 때 한 번 읽음)
            match addr {
                0xfe86 => return 0x0f,
                0xfe87 => return 0xfe,
                0xfe8b | 0xfe8e => return 0xff,
                _ => {}
            }
        }
        match addr {
            0xfe86 | 0xfe87 => 0x00,
            0xfe8a => P5DR_STRAPS,
            0xfe8f => {
                // 비트 1 = XP 인터럽트 선 (낮을 때 요청). 핸들러가 이 비트로 끝을 안다
                if self.xp.interrupt_state() { value & !0x02 } else { value | 0x02 }
            }
            _ => value,
        }
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        self.ext_read8(addr)
    }

    fn write8(&mut self, addr: u32, v: u8) {
        self.ext_write8(addr, v);
    }

    fn reg_read8(&mut self, addr: u16) -> u8 {
        if addr >= 0xff20 { self.ext_read8(u32::from(addr)) } else { 0xff }
    }

    fn reg_write8(&mut self, addr: u16, v: u8) {
        if addr >= 0xff20 {
            self.ext_write8(u32::from(addr), v);
        }
    }

    fn port_read(&mut self, port: u8, value: u8) -> u8 {
        let off = PORT_DR_OFFSET.get(usize::from(port)).copied().unwrap_or(0);
        self.port_read_at(0xfe80 + u16::from(off), value)
    }

    fn port_write(&mut self, port: u8, dr: u8, _ddr: u8) -> Option<u8> {
        // 래치를 핀에 되비춘다 (아무것도 안 달린 포트는 마지막에 쓴 값이 읽힘)
        if port == 6 && self.io.vl {
            // SC-88VL 의 LCD 전원선 — 겉모습 전용이라 따로 하는 일 없음
        }
        Some(dr)
    }

    fn serial_tx(&mut self, ch: u8, byte: u8, _at: u64) {
        // XPGS 는 MIDI 출력이 SCI0·SCI1 에서 바로 나온다 (다른 보드는 서브 MCU 가 맡으므로 쓰지 않음)
        if self.io.xpgs {
            self.io.midi_out[usize::from(ch & 1)].push(byte);
        }
    }

    fn adc_sample(&mut self, ch: u8) -> Option<u16> {
        Some(if ch == 0 { ANALOG_BATTERY } else { 0 })
    }

    fn device_time(&mut self, now: u64) {
        self.io.now = now;
    }

    fn take_pins(&mut self) -> Pins {
        core::mem::replace(&mut self.io.pins, Pins::NONE)
    }
}

/// SC-88 보드 한 장
pub struct Sc88 {
    h8: H8500,
    xp: Xp,
    sub: Sc88SubMcu,
    lcd: Lcd,
    io: Io,
    sram: [u8; 0x1_0000],
    sub_ram: [u8; SM_WINDOW as usize],
    cycle_target: u64,
    cycle_frac: u32,
    samples_rendered: u32,
    xp_enabled: bool,
    valid: bool,
    /// XPGS: SCI0·SCI1 로 보낼 MIDI 줄과 전선 간격 기다림
    serial_q: [[u8; SERIAL_Q]; 2],
    serial_head: [u8; 2],
    serial_len: [u8; 2],
    serial_wait: [u8; 2],
}

impl Default for Sc88 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc88 {
    /// 빈 보드. 쓰기 전에 [`Sc88::setup`] 을 부른다.
    pub const fn new() -> Self {
        Self {
            h8: H8500::new(ChipModel::H8_510, 4),
            xp: Xp::new(),
            sub: Sc88SubMcu::new(SYSEX_STAGE_OFFSET, 0x80 - SYSEX_STAGE_OFFSET),
            lcd: Lcd::new(),
            io: Io::new(),
            sram: [0; 0x1_0000],
            sub_ram: [0; SM_WINDOW as usize],
            cycle_target: 0,
            cycle_frac: 0,
            samples_rendered: 0,
            xp_enabled: true,
            valid: false,
            serial_q: [[0; SERIAL_Q]; 2],
            serial_head: [0; 2],
            serial_len: [0; 2],
            serial_wait: [0; 2],
        }
    }

    /// 버스를 짜고 전원을 켠다. `rom` = 펌웨어 512 KiB, `wave_len` = 웨이브 롬 전체 크기 (2 MiB 칩 개수를 정함), `vl` = SC-88VL.
    /// 롬 크기가 틀리면 `false`
    pub fn setup(&mut self, rom: &[u8], wave_len: usize, vl: bool) -> bool {
        self.setup_model(rom, wave_len, vl, false)
    }

    /// XPGS(G-800 / XP-GS 카드)로 버스를 짜고 전원을 켠다. `wave_len` = 웨이브 롬 전체 크기 (SC-88 의 칩 넷 + XP-GS 카드 칩 하나 = 2 MiB 칩 5 개, 10 MiB).
    /// MIDI 는 [`Sc88::midi_in`] 의 `source` 0·1 이 SCI0·SCI1 로 들어가고, 나가는 MIDI 는 [`Sc88::pop_physical_midi_out`] 으로 꺼낸다.
    pub fn setup_xpgs(&mut self, rom: &[u8], wave_len: usize) -> bool {
        self.setup_model(rom, wave_len, false, true)
    }

    fn setup_model(&mut self, rom: &[u8], wave_len: usize, vl: bool, xpgs: bool) -> bool {
        if rom.len() != ROM_SIZE {
            return false;
        }
        self.h8.init(ChipModel::H8_510, 4);
        self.io.vl = vl;
        self.io.xpgs = xpgs;
        // 마스크 롬: 페이지 0 의 아래쪽과 페이지 1~7
        self.h8.map_memory(0x0_0000, 0x8000, BusClass::W16S2, 0);
        self.h8.map_memory(0x1_0000, (ROM_SIZE - 0x1_0000) as u32, BusClass::W16S2, 0);
        // 나머지는 보드의 페이지 풀이
        self.h8.map_device(0x0_8000, 0xfe80 - 0x8000, BusClass::W16S2, 0);
        self.h8.map_device(0x8_0000, 0x1_0000, BusClass::W16S2, 0);
        self.h8.map_device(0xe_0000, 0x1_0000, BusClass::W16S3, 0);
        self.h8.map_device(0xf_0000, 0x1_0000, BusClass::W16S3, 0);
        self.h8.invalidate_all();
        for chip in 0..(wave_len / WAVE_CHIP_SIZE).min(8) {
            self.xp.map_wave_rom(chip, PhysicalWaveRomWidth::Bits16, 0, 0);
        }
        self.valid = true;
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
            let mut bus = Bus {
                io: &mut self.io,
                xp: &mut self.xp,
                sub: &mut self.sub,
                sram: &mut self.sram,
                sub_ram: &mut self.sub_ram,
                lcd: &mut self.lcd,
                rom,
                roms: *roms,
            };
            self.h8.reset(&mut bus);
        }
        self.h8.adc_set_input(0, ANALOG_BATTERY);
        self.lcd.reset();
        self.samples_rendered = 0;
        self.cycle_target = self.h8.now();
        self.cycle_frac = 0;
        let vl = self.io.vl;
        let xpgs = self.io.xpgs;
        self.io = Io::new();
        self.io.vl = vl;
        self.io.xpgs = xpgs;
        self.serial_head = [0; 2];
        self.serial_len = [0; 2];
        self.serial_wait = [0; 2];
        self.sub_ram.fill(0);
        self.sub.reset();
    }

    /// 앞면 버튼 비트판 (눌림 = 1, [`button`])
    pub fn set_buttons(&mut self, bitmap: u32) {
        self.io.buttons = bitmap;
    }

    /// 서브 MCU 기록 대기줄이 차서 버린 기록 수 (진단)
    pub fn midi_dropped(&self) -> u32 {
        self.sub.dropped_records()
    }

    /// 한 곳(`source` 0~2: MIDI IN A·B·내부)에서 온 MIDI 바이트
    pub fn midi_in(&mut self, source: u8, byte: u8) {
        if self.io.xpgs {
            // 서브 MCU 가 없다: SCI 로 보낼 줄에 쌓는다 (`source` 의 홀짝이 SCI0/SCI1)
            let p = usize::from(source & 1);
            if usize::from(self.serial_len[p]) < SERIAL_Q {
                let at = (usize::from(self.serial_head[p]) + usize::from(self.serial_len[p])) % SERIAL_Q;
                self.serial_q[p][at] = byte;
                self.serial_len[p] += 1;
            }
            return;
        }
        self.sub.midi_in(source, byte);
    }

    /// XPGS 보드인지
    pub fn is_xpgs(&self) -> bool {
        self.io.xpgs
    }

    /// XPGS: 진짜 MIDI OUT 으로 나간 바이트 하나 (SCI0 를 먼저, 그다음 SCI1). 다른 보드는 늘 `None`
    pub fn pop_physical_midi_out(&mut self) -> Option<u8> {
        self.io.midi_out[0].pop().or_else(|| self.io.midi_out[1].pop())
    }

    /// 서브 MCU 가 내보낸 MIDI OUT 바이트 하나 (없으면 `None`)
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

    /// 앞면 LED
    pub fn leds(&self) -> u8 {
        self.io.leds
    }

    /// XP 를 돌릴지 (공장 초기화 같은 조용한 준비 동안만 끈다)
    pub fn set_xp_enabled(&mut self, on: bool) {
        self.xp_enabled = on;
    }

    /// 지금까지 만든 표본 수
    pub fn samples_rendered(&self) -> u32 {
        self.samples_rendered
    }

    /// XPGS: 줄에서 바이트를 하나씩 전선 간격으로 SCI 에 넣는다 (전원이 켜진 뒤 1 초는 기다림)
    fn pump_serial(&mut self, rom: &[u8], roms: &WaveRoms<'_>) {
        if self.samples_rendered < POWER_ON_MIDI_DELAY {
            return;
        }
        for p in 0..2usize {
            if self.serial_wait[p] != 0 {
                self.serial_wait[p] -= 1;
                continue;
            }
            if self.serial_len[p] == 0 {
                continue;
            }
            let byte = self.serial_q[p][usize::from(self.serial_head[p])];
            self.serial_head[p] = ((usize::from(self.serial_head[p]) + 1) % SERIAL_Q) as u8;
            self.serial_len[p] -= 1;
            self.serial_wait[p] = SERIAL_GAP;
            let mut bus = Bus {
                io: &mut self.io,
                xp: &mut self.xp,
                sub: &mut self.sub,
                sram: &mut self.sram,
                sub_ram: &mut self.sub_ram,
                lcd: &mut self.lcd,
                rom,
                roms: *roms,
            };
            self.h8.sci_receive_byte(&mut bus, p, byte, false, false);
        }
    }

    fn pump_midi_in(&mut self) {
        if !self.io.sub_started || self.samples_rendered < POWER_ON_MIDI_DELAY {
            return;
        }
        // 선 위에서 실제로 도착했을 시각까지 붙들어 둔다 (에뮬레이터 속도로 넣으면 펌웨어 링 버퍼가 넘침)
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
            let at = usize::from(rec.param2) + i;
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
                // LCD 준비 펄스: 게이트 어레이 선 0 을 내렸다 올림
                self.io.ga_set_int(0, false);
                let level = self.io.ga_set_int(0, true);
                self.h8.set_irq_pin(IRQ_GA as u8, level);
                continue;
            }
            let end = target.min(self.io.lcd_due);
            let mut bus = Bus {
                io: &mut self.io,
                xp: &mut self.xp,
                sub: &mut self.sub,
                sram: &mut self.sram,
                sub_ram: &mut self.sub_ram,
                lcd: &mut self.lcd,
                rom,
                roms: *roms,
            };
            self.h8.run(&mut bus, end - now);
        }
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값)
    pub fn render_sample(&mut self, rom: &[u8], roms: &WaveRoms<'_>) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.samples_rendered = self.samples_rendered.saturating_add(1);
        if self.io.xpgs {
            self.pump_serial(rom, roms);
        } else {
            self.sub.clock_output(&mut self.sub_ram, SAMPLE_RATE);
            self.pump_midi_in();
        }
        self.cycle_target += CYCLES_PER_SAMPLE;
        self.cycle_frac += CYCLES_FRAC;
        if self.cycle_frac >= SAMPLE_RATE {
            self.cycle_frac -= SAMPLE_RATE;
            self.cycle_target += 1;
        }
        self.run_to(self.cycle_target, rom, roms);
        if !self.xp_enabled {
            return (0, 0);
        }
        self.xp.step(roms);
        if let Some(l) = self.xp.take_irq_change() {
            self.h8.set_irq_pin(if self.io.xpgs { IRQ_GA } else { IRQ_XP } as u8, l);
        }
        self.xp.output_frame()
    }

    /// 공장 초기화: 실제 펌웨어에 패널 조작(SELECT 를 누른 채 INSTRUMENT 두 화살표 → ALL)을 시켜 배터리 램을 깨끗이 만든 뒤 전원을 다시 넣는다.
    /// 약 11 초 분량의 조용한 준비 동안 XP 는 돌리지 않는다.
    pub fn factory_reset(&mut self, rom: &[u8], roms: &WaveRoms<'_>) {
        if !self.valid {
            return;
        }
        const BOOT_WAIT: u32 = 8 * SAMPLE_RATE;
        const MODIFIER_LEAD: u32 = SAMPLE_RATE / 5;
        const CHORD_HOLD: u32 = SAMPLE_RATE / 2;
        const KEY_GAP: u32 = SAMPLE_RATE / 4;
        const EXECUTE_HOLD: u32 = SAMPLE_RATE / 10;
        const EXECUTE_SETTLE: u32 = 2 * SAMPLE_RATE;
        let select = 1u32 << button::SELECT;
        let (l, r, all) = (1u32 << button::INST_L, 1u32 << button::INST_R, 1u32 << button::INST_ALL);
        let xp = self.xp_enabled;
        self.xp_enabled = false;
        let run = |s: &mut Self, n: u32| {
            for _ in 0..n {
                s.render_sample(rom, roms);
            }
        };
        run(self, BOOT_WAIT);
        self.set_buttons(select);
        run(self, MODIFIER_LEAD);
        self.set_buttons(select | l | r);
        run(self, CHORD_HOLD);
        self.set_buttons(select);
        run(self, MODIFIER_LEAD);
        self.set_buttons(0);
        run(self, KEY_GAP);
        self.set_buttons(all);
        run(self, EXECUTE_HOLD);
        self.set_buttons(0);
        run(self, EXECUTE_SETTLE);
        self.xp_enabled = xp;
        self.power_cycle(rom, roms);
    }
}

impl core::fmt::Debug for Sc88 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc88").field("valid", &self.valid).finish_non_exhaustive()
    }
}

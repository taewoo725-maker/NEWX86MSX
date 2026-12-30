// made in Kim.T.W. 수정일 : 2026-12-30
//! SC-8820 보드 — SH7016 CPU · 프로그램 롬 · XP 하나 · LSP · 서브 MCU(USB)를 묶는다. 화면(LCD)은 없다.
//! gearmulator `88emu` 의 `boards/sc8820.cpp` · `sc8820.h` 이식 (GPL-3.0). 부품은 이미 옮겨 둔 것을 쓴다
//! (`sc8850::sh2` · `sc8850::submcu` · `sc88::xp` · `sc88::lsp`).
//!
//! 주소 지도 (128바이트 칸):
//! - 00000000-0000FFFF 온칩 ROM(CPU 부팅 롬 64 KiB) · 00D00000-00EFFFFF 프로그램 롬 2 MiB (CS3, 읽기 전용)
//! - 01000000-01FFFFFF 작업 램 512 KiB (0x80000 마다 되풀이) · FFFFF000-FFFFFBFF 온칩 램
//! - 장치: 500000 LSP · 540000/580000 서브 MCU(USB 우편함) · 900000 XP (0x4000)
//!
//! 인터럽트: XP → IRQ0, USB 보내기 → IRQ1, USB 받기 → IRQ2 (원본처럼 내렸다 올린다).
//! 포트: 포트 E 의 PE6/PE7 이 InstMap/VolumePush 단추, PE12 가 LSP 되돌림 문, 포트 A·E 쓰기가 앞면 램프.
//!
//! 힙이 없다: [`Sc8820`] 은 약 1.4 MiB (SH-2 267 KB + XP 270 KB + LSP 272 KB + 작업 램 512 KB + 서브 MCU)라 호출 쪽이 한 번 놓는다 (`new` 는 `const`).
//! 롬은 호출 쪽이 들고 있다가 빌려 준다 ([`BoardRoms`]): CPU 롬 64 KiB · 프로그램 롬 2 MiB · 웨이브 롬 16 MiB(칩 선택 0) + 8 MiB(칩 선택 1).
//!
//! 원본과 다른 점:
//! - 원본 `MidiRateLimiter`(3125 바이트/초 늦춤)는 없다. SC-8850 보드처럼 서브 MCU 에 바로 넣는다.
//! - 서브 MCU 의 IRQ 올리기는 접근 한 번 안에서 내렸다 올리면 핀에는 마지막 값만 전해지므로, "내림"을 바로, "올림"을 한 상태 뒤(보드 사건)로 나눠 전한다.
//! - SCI 로 들어오는 MIDI 입력은 원본에도 없다 (입력은 USB 케이블 0/1 뿐). MIDI 출력은 SCI0 바이트 링(1024, 가득 차면 버림)과 서브 MCU 의 `pop_midi_out`.

#![allow(clippy::needless_range_loop)]

use crate::sc8850::sh2::bus::{CLS_CS1, CLS_CS2, CLS_CS3, CLS_DRAM};
use crate::sc8850::sh2::{ChipModel, Host, Machine, Pins, Port};
use crate::sc8850::submcu::{BootProtocol, Sc8850SubMcu};
use crate::sc88::lsp::Lsp;
use crate::sc8850::par::{ParRun, SerialRun};
use crate::sc88::xp::{PhysicalWaveRomWidth, SerialBus, WaveRoms, Xp};
use core::cell::RefCell;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u32 = 28_224_000;
/// 표본 하나에 CPU 상태 882 개
pub const STATES_PER_SAMPLE: u64 = (CPU_CLOCK_HZ / SAMPLE_RATE) as u64;
/// CPU 부팅 롬 크기
pub const CPU_ROM_SIZE: usize = 0x1_0000;
/// 프로그램 롬 크기
pub const PROGRAM_ROM_SIZE: usize = 0x20_0000;
/// 웨이브 롬 0 (칩 선택 0) 크기
pub const WAVE0_SIZE: usize = 0x100_0000;
/// 웨이브 롬 1 (칩 선택 1) 크기
pub const WAVE1_SIZE: usize = 0x80_0000;
/// 작업 램 크기 (같은 모양이 0x80000 마다 되풀이)
pub const WORK_RAM_SIZE: usize = 0x8_0000;
const PROGRAM_BASE: u32 = 0x00d0_0000;
const WORK_RAM_BASE: u32 = 0x0100_0000;
const WORK_RAM_WINDOW: u32 = 0x0100_0000;
const NONE: u64 = u64::MAX;
const SCI_OUT_CAP: usize = 1024;
/// 서브 MCU 인터럽트가 걸리는 IRQ 핀: 보내기 = 1, 받기 = 2
const IRQ_TX: usize = 1;
const IRQ_RX: usize = 2;
/// LSP 로 보내는 XP 낱말은 위 18비트만 쓴다 (0x3932 = 0x0010)
const SEND_BITS: i32 = !0x3f;
/// 포트 E 12번 핀: LSP 되돌림 문 (IC29)
const PE_LSP_GATE: u16 = 0x1000;

/// 앞면 단추
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    InstMap,
    VolumePush,
}

/// 보드가 빌려 쓰는 롬 모음
#[derive(Clone, Copy)]
pub struct BoardRoms<'a> {
    /// CPU 부팅 롬 64 KiB (온칩 ROM)
    pub cpu: &'a [u8],
    /// 프로그램 롬 2 MiB
    pub program: &'a [u8],
    /// 웨이브 롬 16 MiB (칩 선택 0)
    pub wave0: &'a [u8],
    /// 웨이브 롬 8 MiB (칩 선택 1)
    pub wave1: &'a [u8],
}

impl<'a> BoardRoms<'a> {
    /// 롬 넷을 묶는다 (크기 검사는 [`Sc8820::setup`] 이 한다).
    pub const fn new(cpu: &'a [u8], program: &'a [u8], wave0: &'a [u8], wave1: &'a [u8]) -> Self {
        BoardRoms { cpu, program, wave0, wave1 }
    }

    /// 크기가 모두 맞나
    pub const fn sizes_ok(&self) -> bool {
        self.cpu.len() == CPU_ROM_SIZE
            && self.program.len() == PROGRAM_ROM_SIZE
            && self.wave0.len() == WAVE0_SIZE
            && self.wave1.len() == WAVE1_SIZE
    }

    /// XP 가 읽는 칩 선택선별 조각 (0 = 16 MiB, 1 = 8 MiB)
    fn waves(&self) -> WaveRoms<'a> {
        let mut cs: [&'a [u8]; 8] = [&[]; 8];
        cs[0] = self.wave0;
        cs[1] = self.wave1;
        WaveRoms { cs }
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
    const fn new() -> Self {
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

// ---------------------------------------------------------------------------------------------
// 보드의 작은 상태
// ---------------------------------------------------------------------------------------------

struct Io {
    /// 장치 접근 시각 (`device_time`)
    now: u64,
    /// 장치가 바꾼 IRQ 핀 (CPU 쪽에 아직 안 전한 것)
    pins: Pins,
    /// `pins` 에 아직 전하지 않은 변화가 있을 수 있나 (없으면 CPU 쪽이 핀 확인을 건너뛴다)
    pins_dirty: bool,
    /// 포트 A·E 데이터 래치 (쓰기 훅이 받은 값)
    pa_dr: u16,
    pe_dr: u16,
    lamp_rows: [u8; 3],
    /// 서브 MCU IRQ 펄스의 "올림" 시각 (IRQ1, IRQ2 순서, 없으면 NONE)
    pulse_due: [u64; 2],
    sci_out: ByteRing,
}

impl Io {
    const fn new() -> Self {
        Self {
            now: 0,
            pins: Pins::NONE,
            pins_dirty: false,
            pa_dr: 0,
            pe_dr: 0,
            lamp_rows: [0; 3],
            pulse_due: [NONE; 2],
            sci_out: ByteRing::new(),
        }
    }

    fn power_cycle(&mut self) {
        self.now = 0;
        self.pins = Pins::NONE;
        self.pins_dirty = false;
        self.pa_dr = 0;
        self.pe_dr = 0;
        self.lamp_rows = [0; 3];
        self.pulse_due = [NONE; 2];
        self.sci_out.clear();
    }

    /// 원본 `set_irq_pin(n, false); set_irq_pin(n, true)`: 내림은 지금, 올림은 한 상태 뒤
    fn pulse(&mut self, irq: usize) {
        self.pins.irq[irq] = Some(false);
        self.pins_dirty = true;
        let slot = irq - IRQ_TX;
        if self.pulse_due[slot] == NONE {
            self.pulse_due[slot] = self.now + 1;
        }
    }

    /// 포트 A/E 쓰기 뒤 램프 줄을 고친다 (원본 `updateLamps`)
    fn update_lamps(&mut self) {
        let e = self.pe_dr;
        let columns = (((e >> 1) & 1) | ((e & 1) << 1) | ((e >> 1) & 4) | ((e & 4) << 1)) as u8;
        if e & 0x8000 == 0 {
            self.lamp_rows[0] = columns;
        }
        if e & 0x4000 == 0 {
            self.lamp_rows[1] = columns;
        }
        if self.pa_dr & 0x8000 == 0 {
            self.lamp_rows[2] = columns;
        }
        self.lamp_rows[2] = (self.lamp_rows[2] & 0x0f) | if e & 0x10 != 0 { 0 } else { 0x10 };
    }

    fn leds(&self) -> u16 {
        let r = &self.lamp_rows;
        u16::from(r[0])
            | (u16::from(r[1]) << 4)
            | ((u16::from(r[2]) & 2) << 7)
            | ((u16::from(r[2]) & 8) << 6)
            | ((u16::from(r[2]) & 0x10) << 6)
    }
}

/// 서브 MCU 인터럽트를 올릴 일이 남았으면 올린다 (받기 → IRQ2, 보내기 → IRQ1)
fn kick_usb(usb: &mut Sc8850SubMcu, io: &mut Io) {
    if !usb.needs_kick() {
        return;
    }
    let io = RefCell::new(io);
    usb.kick_interrupts(
        &mut || {
            io.borrow_mut().pulse(IRQ_RX);
            true
        },
        &mut || {
            io.borrow_mut().pulse(IRQ_TX);
            true
        },
    );
}

// ---------------------------------------------------------------------------------------------
// 메모리와 버스
// ---------------------------------------------------------------------------------------------

struct Mem {
    work: [u8; WORK_RAM_SIZE],
    onchip: [u8; 0xC00],
}

impl Mem {
    const fn new() -> Self {
        Self { work: [0; WORK_RAM_SIZE], onchip: [0; 0xC00] }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dev {
    None,
    Usb,
    Lsp,
    Xp,
}

/// 장치 칸 (0x500000 LSP · 0x540000/0x580000 서브 MCU · 0x900000 XP)
#[inline]
fn dev_at(a: u32) -> Dev {
    let lo = a & 0xffff;
    match a >> 16 {
        0x50 if lo < 0x80 => Dev::Lsp,
        0x54 | 0x58 if lo < 0x80 => Dev::Usb,
        0x90 if lo < 0x4000 => Dev::Xp,
        _ => Dev::None,
    }
}

/// CPU 버스에 붙은 것들 ([`Host`] 를 구현) — 한 번 달릴 때마다 보드의 칸을 빌려 만든다
struct Bus<'a> {
    io: &'a mut Io,
    mem: &'a mut Mem,
    xp: &'a mut Xp,
    lsp: &'a mut Lsp,
    lsp_pend: &'a mut Option<(i32, i32)>,
    lsp_return: &'a mut [i32; 2],
    usb: &'a mut Sc8850SubMcu,
    cpu_rom: &'a [u8],
    program: &'a [u8],
    waves: WaveRoms<'a>,
}

impl Bus<'_> {
    fn xp_irq(&mut self) {
        if let Some(l) = self.xp.take_irq_change() {
            self.io.pins.irq[0] = Some(l);
            self.io.pins_dirty = true;
        }
    }

    fn dev_read8(&mut self, d: Dev, a: u32) -> u8 {
        match d {
            Dev::Usb => {
                let v = self.usb.host_read(a);
                kick_usb(self.usb, self.io);
                v
            }
            Dev::Lsp => {
                // 미뤄 둔 LSP 표본을 먼저 (차례대로라면 이미 돌았을 것)
                lsp_run(self.lsp, self.lsp_pend, self.lsp_return);
                self.lsp.host_read((a & 0xf) as u16)
            }
            Dev::Xp => {
                let v = self.xp.host_read8(a as u16, &self.waves);
                self.xp_irq();
                v
            }
            Dev::None => 0xff,
        }
    }

    fn dev_write8(&mut self, d: Dev, a: u32, v: u8) {
        match d {
            Dev::Usb => {
                self.usb.host_write(a, v);
                kick_usb(self.usb, self.io);
            }
            Dev::Lsp => {
                lsp_run(self.lsp, self.lsp_pend, self.lsp_return);
                self.lsp.host_write((a & 0xf) as u16, v)
            }
            Dev::Xp => {
                self.xp.host_write8(a as u16, v);
                self.xp_irq();
            }
            Dev::None => {}
        }
    }

    fn dev_read<const N: usize>(&mut self, d: Dev, a: u32) -> u32 {
        if let (Dev::Xp, true) = (d, N >= 2) {
            // XP 는 16비트 레지스터를 한 번에 읽는다 (긴낱말은 둘)
            let mut v = 0u32;
            let mut i = 0;
            while i < N {
                let w = self.xp.host_read((a + i as u32) as u16, &self.waves);
                self.xp_irq();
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
        if let (Dev::Xp, true) = (d, N >= 2) {
            let mut i = 0;
            while i < N {
                let w = (val >> (8 * (N - 2 - i))) as u16;
                self.xp.host_write((a + i as u32) as u16, w);
                self.xp_irq();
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
            0x0050 | 0x0054 | 0x0058 | 0x0090 => self.dev_read::<N>(dev_at(a), a),
            0x00d0..=0x00ef => be::<N>(self.program, (a - PROGRAM_BASE) as usize),
            0x0100..=0x01ff => be::<N>(&self.mem.work, (a & (WORK_RAM_SIZE as u32 - 1)) as usize),
            0xffff => be::<N>(&self.mem.onchip, a.wrapping_sub(0xffff_f000) as usize),
            _ => u32::MAX >> (32 - 8 * N as u32),
        }
    }

    #[inline(always)]
    fn write_n<const N: usize>(&mut self, a: u32, v: u32) {
        match a >> 16 {
            0x0050 | 0x0054 | 0x0058 | 0x0090 => self.dev_write::<N>(dev_at(a), a, v),
            0x0100..=0x01ff => put::<N>(&mut self.mem.work, (a & (WORK_RAM_SIZE as u32 - 1)) as usize, v),
            0xffff => put::<N>(&mut self.mem.onchip, a.wrapping_sub(0xffff_f000) as usize, v),
            // 온칩 ROM·프로그램 롬(ROM)·그 밖: 쓰기는 버린다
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
    fn pins_pending(&self) -> bool {
        self.io.pins_dirty
    }
    fn take_pins(&mut self) -> Pins {
        self.io.pins_dirty = false;
        core::mem::replace(&mut self.io.pins, Pins::NONE)
    }
    fn serial_tx(&mut self, ch: u8, byte: u8, _mpb: bool, _at: u64) {
        // MIDI OUT = SCI0 (SCI1 은 원본도 쓰지 않는다)
        if ch == 0 {
            self.io.sci_out.push(byte);
        }
    }
    fn port_write(&mut self, port: Port, dr: u16, _ior: u16) {
        match port {
            Port::A => {
                self.io.pa_dr = dr;
                self.io.update_lamps();
            }
            Port::E => {
                self.io.pe_dr = dr;
                self.io.update_lamps();
            }
            _ => {}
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
            lsp_pend: &mut $s.lsp_pend,
            lsp_return: &mut $s.lsp_return,
            usb: &mut $s.usb,
            cpu_rom: $roms.cpu,
            program: $roms.program,
            waves: $roms.waves(),
        }
    };
}

/// 미뤄 둔 LSP 한 표본(앞 표본의 XP 보내기)을 한다. 결과(비트 31~8)를 XP 의 24비트 입력에 맞춰 `ret` 에. 미룬 것이 없으면 아무것도 안 함
fn lsp_run(lsp: &mut Lsp, pend: &mut Option<(i32, i32)>, ret: &mut [i32; 2]) {
    if let Some(s) = pend.take() {
        let e = lsp.process(s);
        *ret = [e.0 >> 8, e.1 >> 8];
    }
}

/// 모은 핀 변화를 CPU 에 전한다 (CPU 가 안 돌 때 보드가 바꾼 것)
fn flush_pins(machine: &mut Machine, io: &mut Io) {
    if io.pins == Pins::NONE {
        return;
    }
    io.pins_dirty = false;
    let p = core::mem::replace(&mut io.pins, Pins::NONE);
    for n in 0..8 {
        if let Some(low) = p.irq[n] {
            machine.set_irq_pin(n as u8, low);
        }
    }
}

/// SC-8820 보드 한 장
pub struct Sc8820 {
    machine: Machine,
    xp: Xp,
    lsp: Lsp,
    usb: Sc8850SubMcu,
    io: Io,
    mem: Mem,
    lsp_return: [i32; 2],
    /// 미뤄 둔 LSP 한 표본의 입력 (앞 표본의 XP 보내기). 다음 표본의 XP 목소리 준비와 동시에 하거나(`render_sample_par`), CPU 가 LSP 를 만지기 직전에 한다
    lsp_pend: Option<(i32, i32)>,
    cycle_target: u64,
    button_pins: u16,
    xp_enabled: bool,
    valid: bool,
}

impl Default for Sc8820 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc8820 {
    /// 빈 보드. 쓰기 전에 [`Sc8820::setup`] 을 부른다. 약 1.4 MiB 라서 호출 쪽이 한 번 놓는다.
    pub const fn new() -> Self {
        Self {
            machine: Machine::new(),
            xp: Xp::new(),
            lsp: Lsp::new(),
            usb: Sc8850SubMcu::new(BootProtocol::Sc8820),
            io: Io::new(),
            mem: Mem::new(),
            lsp_return: [0; 2],
            lsp_pend: None,
            cycle_target: 0,
            button_pins: 0xffff,
            xp_enabled: true,
            valid: false,
        }
    }

    /// 버스를 짜고 전원을 켠다. 롬 크기가 틀리면 `false`.
    pub fn setup(&mut self, roms: &BoardRoms<'_>) -> bool {
        if !roms.sizes_ok() {
            return false;
        }
        self.machine.init(ChipModel::Sh7016, 2);
        let m = &mut self.machine;
        // 프로그램 롬: CS3 의 읽기 전용 2 MiB
        m.map_memory(PROGRAM_BASE, PROGRAM_ROM_SIZE as u32, CLS_CS3);
        // 작업 램 512 KiB 가 0x80000 마다 되풀이 (01000000-01FFFFFF)
        m.map_memory(WORK_RAM_BASE, WORK_RAM_WINDOW, CLS_DRAM);
        m.map_device(0x0050_0000, 0x80, CLS_CS1);
        m.map_device(0x0054_0000, 0x80, CLS_CS1);
        m.map_device(0x0058_0000, 0x80, CLS_CS1);
        m.map_device(0x0090_0000, 0x4000, CLS_CS2);
        self.xp.map_wave_rom(0, PhysicalWaveRomWidth::Bits16, 0, 0);
        self.xp.map_wave_rom(1, PhysicalWaveRomWidth::Bits16, 0, 0);
        self.valid = true;
        self.reset(roms);
        true
    }

    /// 전원을 다시 넣는다 (램은 그대로)
    pub fn reset(&mut self, roms: &BoardRoms<'_>) {
        if !self.valid {
            return;
        }
        self.xp.reset();
        let _ = self.xp.take_irq_change();
        self.lsp.clear();
        self.usb.reset();
        self.lsp_return = [0; 2];
        self.lsp_pend = None;
        self.io.power_cycle();
        self.button_pins = 0xffff;
        {
            let mut bus = bus!(self, roms);
            self.machine.reset(&mut bus);
        }
        self.io.pins = Pins::NONE;
        self.io.pins_dirty = false;
        self.machine.set_port_pins(Port::E, self.button_pins);
        // CPU 의 상태 계수기는 리셋해도 줄지 않는다: 표본 걸음을 거기에 다시 맞춘다
        self.cycle_target = self.machine.now();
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

    /// 앞면 단추 (InstMap = PE6, VolumePush = PE7, 누르면 낮음)
    pub fn set_button(&mut self, button: Button, pressed: bool) {
        let mask: u16 = if button == Button::InstMap { 0x40 } else { 0x80 };
        if pressed {
            self.button_pins &= !mask;
        } else {
            self.button_pins |= mask;
        }
        self.machine.set_port_pins(Port::E, self.button_pins);
    }

    /// 앞면 램프 16비트 (포트 A·E 쓰기에서 풀어낸 것, 원본 `leds()`)
    pub fn leds(&self) -> u16 {
        self.io.leds()
    }

    /// 지금 소리 내는 목소리 수 (XP 한 칩, 읽기 전용)
    pub fn active_voices(&self) -> u8 {
        self.xp.active_voices()
    }

    /// 포트 E 데이터 래치 (PE12 = LSP 되돌림 문)
    pub fn port_e(&self) -> u16 {
        self.io.pe_dr
    }

    /// USB-MIDI 가상 케이블 `cable`(0 = 파트 묶음 A, 1 = B)로 MIDI 바이트들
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

    /// 진짜 MIDI OUT(SCI0)으로 나간 바이트 하나
    pub fn pop_physical_midi_out(&mut self) -> Option<u8> {
        self.io.sci_out.pop()
    }

    /// 서브 MCU (읽기)
    pub fn sub_mcu(&self) -> &Sc8850SubMcu {
        &self.usb
    }

    /// XP·LSP 를 돌릴지 (CPU 만 재고 싶을 때 끈다)
    pub fn set_xp_enabled(&mut self, on: bool) {
        self.xp_enabled = on;
    }

    // ---- 표본 ---------------------------------------------------------------------------

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값). 롬은 호출마다 빌려 준다.
    pub fn render_sample(&mut self, roms: &BoardRoms<'_>) -> (i32, i32) {
        self.render_sample_par(roms, &SerialRun)
    }

    /// [`Sc8820::render_sample`] 과 같되 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 `par` 로 나란히 한다. 결과는 비트까지 같다.
    pub fn render_sample_par(&mut self, roms: &BoardRoms<'_>, par: &dyn ParRun) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.usb.tick();
        kick_usb(&mut self.usb, &mut self.io);
        flush_pins(&mut self.machine, &mut self.io);

        // 표본 하나 = CPU 상태 882 개. 서브 MCU IRQ 의 "올림" 시각에서 CPU 를 끊는다.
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
                let mut due = NONE;
                let mut which = 0usize;
                for s in 0..2 {
                    if bus.io.pulse_due[s] < due {
                        due = bus.io.pulse_due[s];
                        which = s;
                    }
                }
                if due <= now {
                    // 내림이 먼저 전해진 뒤 올림
                    flush_pins(machine, bus.io);
                    bus.io.pulse_due[which] = NONE;
                    machine.set_irq_pin((IRQ_TX + which) as u8, true);
                    continue;
                }
                machine.run(&mut bus, target.min(due) - now);
            }
        }

        if !self.xp_enabled {
            lsp_run(&mut self.lsp, &mut self.lsp_pend, &mut self.lsp_return);
            return (0, 0);
        }
        let waves = roms.waves();
        {
            // 앞 표본의 LSP(일꾼 쪽) 와 이번 표본의 XP 목소리 준비(이 코어)는 서로 만지는 값이 없다 — 나란히 해도 차례로 한 것과 같다.
            // 이번 표본 출력(D 줄)은 이번 LSP 를 기다리지 않으므로 LSP 를 한 표본 미뤄도 소리는 같다 (LSP 결과는 다음 XP 의 SDIA 로만 감)
            let (lsp, pend, ret, xp) = (&mut self.lsp, &mut self.lsp_pend, &mut self.lsp_return, &mut self.xp);
            let busy = pend.is_some();
            let mut job = || lsp_run(lsp, pend, ret);
            let mut main = || xp.step_voices(&waves);
            if busy {
                par.par2(&mut job, &mut main);
            } else {
                main();
            }
        }
        // PE12 가 IC29 를 열어야 LSP 결과가 XP 의 SDIA 로 간다 (닫혀도 LSP 는 돈다)
        let back = if self.io.pe_dr & PE_LSP_GATE != 0 { self.lsp_return } else { [0; 2] };
        self.xp.dsp.set_serial_input(SerialBus::A, &back);
        self.xp.step_dsp();
        if let Some(l) = self.xp.take_irq_change() {
            self.machine.set_irq_pin(0, l);
        }
        let dsp = &self.xp.dsp;
        let n = dsp.serial_output_count(SerialBus::B);
        let send = dsp.serial_output(SerialBus::B);
        self.lsp_pend = Some((if n > 0 { send[0] & SEND_BITS } else { 0 }, if n > 1 { send[1] & SEND_BITS } else { 0 }));
        let dsp = &self.xp.dsp;
        if dsp.serial_output_count(SerialBus::D) >= 2 {
            let out = dsp.serial_output(SerialBus::D);
            (out[0], out[1])
        } else {
            (0, 0)
        }
    }
}

impl core::fmt::Debug for Sc8820 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc8820").field("valid", &self.valid).finish_non_exhaustive()
    }
}


// made in Kim.T.W. 수정일 : 2026-12-13
//! Hitachi SH-2 (SH7016 · SH7042) · SH-1 (SH7034) CPU 와 온칩 주변장치 — gearmulator `cpu/sh2`, `cpu/sh` 이식
//! (Roland SC-8850 의 메인 CPU, JV-1080 의 SH7034, XV-3080 의 SH7042A).
//!
//! 원본: gearmulator (GPL-3.0) `source/cpu/sh2/` 의 cpu · exec · machine · bus · chip · intc · bsc · dmac · mtu · cmt · sci · adc · wdt · ports 와
//! `cpu/sh/` 의 decode · insn · op, `cpu/common/` 의 core · sched · iomux · pagedbus.
//! 같은 동작(명령 결과, 예외·인터럽트 순서, 상태 수, 타이머 시각)을 지키되 아래 점이 다르다.
//!
//! - `no_std`, 힙 없음. 모두 고정 배열이고 [`Machine::new`] 는 `const fn` 이다. 객체가 크므로(약 270 KB) 한 번만 잡아 두고 [`Machine::init`] 으로 되돌린다.
//! - 칩 바깥과 온칩 ROM·RAM 의 메모리는 [`Host`] 가 맡는다. 이 객체는 128바이트 칸마다 "버스 종류·메모리/장치/레지스터/없음"만 적어 둔다.
//! - 해독 캐시와 스레디드 코드는 없다 (명령마다 바로 해독한다). `invalidate_*` 는 보드 코드 이식용으로 남겨 둔 빈 함수다.
//! - 원본의 스케줄러·콜백 대신 고정 사건 표를 두고 [`Machine::run`] 이 시각이 되면 직접 처리한다. 보드 사건은 [`Machine::schedule_host_event`] / [`Host::on_event`].
//! - 직렬 송신·포트 쓰기·A/D 표본·DACK/DRAK·WDTOVF 는 콜백 대신 [`Host`] 메서드다. 장치가 바꾼 핀(IRQ·NMI·DREQ)은 [`Host::take_pins`] 로 돌려준다.
//! - 온칩 모듈의 DMA 요청은 다음 명령 경계에서 처리한다 (원본은 요청 즉시).
//! - SH7016 · SH7042 · SH7034 만 있다 (SH7014/7017 없음, 플래시 레지스터 없음). MTU 출력 핀은 [`Machine::mtu_output`] 으로 묻는다.
//! - SH7042 (SH7040 계열, SH7014 의 윗집합) 는 같은 [`Machine`] 이 칩 종류로 고른다: 256 KB 마스크 ROM, 4 KB RAM, DMAC 4채널(DMATCR 24비트),
//!   MTU 5채널, A/D 변환기 둘, 포트 A-F ([`ports7042`]), 자기 인터럽트 배치 ([`intc::LAYOUT_SH7042`]).
//! - SH7034 (SH-1) 은 같은 [`Machine`] 이 칩 종류로 갈라 돌린다: 주소 A0-A27 만 풀고 64 KB 쪽 표로 거울(그림자)을 두며,
//!   SH-2 에만 있는 명령은 정의 안 된 코드다. 주변장치(ITU·BSC·DMAC·포트)는 [`m7034`] 에 있고 [`Machine7034`] 가 겉 모양이다.
//!
//! 시간은 "상태"(발진 1주기) 단위, SC-8850 은 28.224 MHz.

#![allow(clippy::needless_range_loop, clippy::collapsible_if)]

pub mod adc;
pub mod bsc;
pub mod bus;
pub mod cmt;
pub mod cpu;
pub mod dmac;
pub mod exec;
pub mod intc;
pub mod mtu;
pub mod ports;
pub mod ports7042;
pub mod sci;
pub mod wdt;
pub mod m7034;

pub use adc::Adc;
pub use bsc::Bsc;
pub use bus::{AccessClass, BusTiming};
pub use cmt::Cmt;
pub use cpu::{CpuState, Regs, HOST_SLOTS};
pub use dmac::Dmac;
pub use intc::{irq, Intc, IntcLayout};
pub use m7034::Machine7034;
pub use mtu::Mtu;
pub use ports::{PinFunction, Port, Ports};
pub use ports7042::{Port7042, Ports7042};
pub use sci::Sci;
pub use wdt::Wdt;

use bus::{
    CLS_ONCHIP_RAM, CLS_ONCHIP_ROM, CLS_PERIPH16, CLS_PERIPH16_S3, CLS_PERIPH8, K_REG, LINES, ONCHIP_BASE, UNMAPPED_ATTR,
};
use cpu::Events;

/// 칩 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipModel {
    Sh7016,
    /// SH-1. JV-1080 의 CPU.
    Sh7034,
    /// SH7040 계열 (A 마스크). XV-3080 의 CPU.
    Sh7042,
}

/// 칩 구성 (온칩 ROM·RAM 크기와 레지스터 영역).
#[derive(Clone, Copy, Debug)]
pub struct ChipConfig {
    pub model: ChipModel,
    pub rom_size: u32,
    pub ram_size: u32,
    pub ram_base: u32,
    pub regfield_base: u32,
    pub regfield_size: u32,
    /// 운영 모드 (MD2-0 중 쓰는 값): 0, 1 = 온칩 ROM 없음(CS0 폭 8/16), 2 = 온칩 ROM, 3 = 단일 칩
    pub mode: u8,
    /// SH-1 명령 집합: SH-2 에서 더한 명령은 정의 안 된 코드
    pub sh1: bool,
    /// 칩이 푸는 주소 비트 (SH7034: A0-A27)
    pub addr_mask: u32,
}

impl ChipConfig {
    pub const fn sh7016(mode: u8) -> Self {
        ChipConfig {
            model: ChipModel::Sh7016,
            rom_size: 0x1_0000,
            ram_size: 0xC00,
            ram_base: 0xFFFF_F000,
            regfield_base: 0xFFFF_8000,
            regfield_size: 0x800,
            mode,
            sh1: false,
            addr_mask: 0xFFFF_FFFF,
        }
    }
    /// SH7034: 64 KB 마스크 ROM (영역 0), 레지스터 H'5FFFE00, 4 KB RAM 의 그림자가 H'F000000-H'FFFFFFF 를 채운다
    /// (펌웨어는 H'FFFF000 을 쓰므로 영역 맨 위 64 KB 쪽을 RAM 으로 잡고 나머지에 거울로 비춘다). 모드 0/1 = ROM 없음, 2 = 온칩 ROM.
    pub const fn sh7034(mode: u8) -> Self {
        ChipConfig {
            model: ChipModel::Sh7034,
            rom_size: 0x1_0000,
            ram_size: 0x1_0000,
            ram_base: 0x0FFF_0000,
            regfield_base: 0x05FF_FE00,
            regfield_size: 0x200,
            mode,
            sh1: true,
            addr_mask: 0x0FFF_FFFF,
        }
    }
    /// SH7042: SH7014 의 윗집합. 256 KB 마스크 ROM (A 마스크), 4 KB RAM.
    pub const fn sh7042(mode: u8) -> Self {
        ChipConfig {
            model: ChipModel::Sh7042,
            rom_size: 0x4_0000,
            ram_size: 0x1000,
            ram_base: 0xFFFF_F000,
            regfield_base: 0xFFFF_8000,
            regfield_size: 0x800,
            mode,
            sh1: false,
            addr_mask: 0xFFFF_FFFF,
        }
    }
    pub const fn for_model(model: ChipModel, mode: u8) -> Self {
        match model {
            ChipModel::Sh7016 => Self::sh7016(mode),
            ChipModel::Sh7034 => Self::sh7034(mode),
            ChipModel::Sh7042 => Self::sh7042(mode),
        }
    }
    pub const fn rom_enabled(&self) -> bool {
        self.mode >= 2 && self.rom_size != 0
    }
    pub const fn cs0_16bit(&self) -> bool {
        self.mode == 1
    }
}

/// 장치가 접근 중에 바꾼 핀. `None` = 그대로.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pins {
    /// IRQn 핀 (참 = 낮음)
    pub irq: [Option<bool>; 8],
    /// NMI 핀 (참 = 높음)
    pub nmi: Option<bool>,
    /// DREQn 핀 (참 = 낮음)
    pub dreq: [Option<bool>; 2],
    /// IRQn 이 접근 하나 안에서 내려갔다가 다시 섰다 (비트 n). 모서리 감지에서 새 모서리가 되도록 CPU 쪽은 내림 → 올림을 차례로 본다.
    /// `irq[n]` 보다 먼저 처리한다 (원본은 콜백이 두 번 불린다)
    pub irq_pulse: u8,
}

impl Pins {
    pub const NONE: Pins = Pins { irq: [None; 8], nmi: None, dreq: [None; 2], irq_pulse: 0 };
}

/// 칩 바깥 세계: 메모리·장치와 칩이 내보내는 신호를 받는 쪽. 주소는 큰 끝(big-endian) 버스 기준이다.
pub trait Host {
    fn read8(&mut self, addr: u32) -> u8;
    fn write8(&mut self, addr: u32, value: u8);
    fn read16(&mut self, addr: u32) -> u16 {
        ((self.read8(addr) as u16) << 8) | self.read8(addr.wrapping_add(1)) as u16
    }
    fn read32(&mut self, addr: u32) -> u32 {
        ((self.read16(addr) as u32) << 16) | self.read16(addr.wrapping_add(2)) as u32
    }
    fn write16(&mut self, addr: u32, value: u16) {
        self.write8(addr, (value >> 8) as u8);
        self.write8(addr.wrapping_add(1), value as u8);
    }
    fn write32(&mut self, addr: u32, value: u32) {
        self.write16(addr, (value >> 16) as u16);
        self.write16(addr.wrapping_add(2), value as u16);
    }
    /// 장치 창에 닿기 전에 지금 상태 시각을 알린다.
    fn device_time(&mut self, _now: u64) {}
    /// 가져갈 핀 변화가 있을 수 있나. `false` 면 CPU 쪽이 `take_pins` 를 건너뛴다 (모르면 `true`).
    fn pins_pending(&self) -> bool {
        true
    }
    /// 장치 접근 뒤 바뀐 핀을 가져간다.
    fn take_pins(&mut self) -> Pins {
        Pins::NONE
    }
    /// SCI 가 프레임 하나를 끝까지 보냈다 (`at` = 끝난 상태 시각).
    fn serial_tx(&mut self, _ch: u8, _byte: u8, _mpb: bool, _at: u64) {}
    /// 포트 레지스터(DR, IOR)가 바뀌었다.
    fn port_write(&mut self, _port: Port, _dr: u16, _ior: u16) {}
    /// A/D 표본 잡기 때 ANn 값(10비트)을 주려면 `Some`.
    fn adc_sample(&mut self, _ch: u8) -> Option<u16> {
        None
    }
    /// 워치독 넘침으로 WDTOVF 핀이 낮아진다.
    fn wdtovf(&mut self, _at: u64) {}
    /// DACKn 핀 수준.
    fn dack(&mut self, _ch: u8, _high: bool) {}
    /// DRAKn 핀 수준.
    fn drak(&mut self, _ch: u8, _high: bool) {}
    /// [`Machine::schedule_host_event`] 로 올린 사건이 때가 됐다.
    fn on_event(&mut self, _slot: u8, _when: u64, _now: u64) {}
    /// 레지스터 영역에서 칩이 맡지 않은 주소의 읽기·쓰기.
    fn reg_read8(&mut self, _addr: u32) -> u8 {
        0xFF
    }
    fn reg_write8(&mut self, _addr: u32, _value: u8) {}
}

/// `&mut dyn Host` 도 호스트다 (드문 길이 `dyn` 으로 받은 것을 제네릭 길로 넘길 때 쓴다).
impl<'a> Host for &'a mut (dyn Host + 'a) {
    fn read8(&mut self, addr: u32) -> u8 {
        (**self).read8(addr)
    }
    fn write8(&mut self, addr: u32, value: u8) {
        (**self).write8(addr, value);
    }
    fn read16(&mut self, addr: u32) -> u16 {
        (**self).read16(addr)
    }
    fn read32(&mut self, addr: u32) -> u32 {
        (**self).read32(addr)
    }
    fn write16(&mut self, addr: u32, value: u16) {
        (**self).write16(addr, value);
    }
    fn write32(&mut self, addr: u32, value: u32) {
        (**self).write32(addr, value);
    }
    fn device_time(&mut self, now: u64) {
        (**self).device_time(now);
    }
    fn pins_pending(&self) -> bool {
        (**self).pins_pending()
    }
    fn take_pins(&mut self) -> Pins {
        (**self).take_pins()
    }
    fn serial_tx(&mut self, ch: u8, byte: u8, mpb: bool, at: u64) {
        (**self).serial_tx(ch, byte, mpb, at);
    }
    fn port_write(&mut self, port: Port, dr: u16, ior: u16) {
        (**self).port_write(port, dr, ior);
    }
    fn adc_sample(&mut self, ch: u8) -> Option<u16> {
        (**self).adc_sample(ch)
    }
    fn wdtovf(&mut self, at: u64) {
        (**self).wdtovf(at);
    }
    fn dack(&mut self, ch: u8, high: bool) {
        (**self).dack(ch, high);
    }
    fn drak(&mut self, ch: u8, high: bool) {
        (**self).drak(ch, high);
    }
    fn on_event(&mut self, slot: u8, when: u64, now: u64) {
        (**self).on_event(slot, when, now);
    }
    fn reg_read8(&mut self, addr: u32) -> u8 {
        (**self).reg_read8(addr)
    }
    fn reg_write8(&mut self, addr: u32, value: u8) {
        (**self).reg_write8(addr, value);
    }
}

/// 시스템 레지스터 (SBYCR).
#[derive(Clone, Copy, Debug)]
pub struct SysRegs {
    pub sbycr: u8,
}

impl SysRegs {
    pub const fn new() -> Self {
        SysRegs { sbycr: 0x1F }
    }
}

impl Default for SysRegs {
    fn default() -> Self {
        Self::new()
    }
}

pub const SBYCR: u32 = 0xFFFF_8614;
pub const CCR: u32 = 0xFFFF_8740;

const O_NONE: u8 = 0;
const O_INTC: u8 = 1;
const O_BSC: u8 = 2;
const O_DMAC: u8 = 3;
const O_MTU: u8 = 4;
const O_CMT: u8 = 5;
const O_WDT: u8 = 6;
const O_SCI0: u8 = 7;
const O_SCI1: u8 = 8;
const O_ADC: u8 = 9;
const O_PORTS: u8 = 10;
const O_SYS: u8 = 11;
// SH7034 쪽 주인 (m7034)
const O_BSC34: u8 = 12;
const O_DMAC34: u8 = 13;
const O_ITU: u8 = 14;
const O_PORTS34: u8 = 15;
const O_WDT34: u8 = 16;
const O_SCI34_0: u8 = 17;
const O_SCI34_1: u8 = 18;
const O_ADC34: u8 = 19;
// SH7042 쪽 주인
const O_ADC1: u8 = 20;
const O_PORTS42: u8 = 21;

const REG_BYTES: usize = 0x800;

const fn fill_owner(o: &mut [u8; REG_BYTES], base: u32, len: usize, id: u8) {
    let s = (base - 0xFFFF_8000) as usize;
    let mut i = 0;
    while i < len {
        o[s + i] = id;
        i += 1;
    }
}

const fn build_owners() -> [u8; REG_BYTES] {
    let mut o = [O_NONE; REG_BYTES];
    fill_owner(&mut o, intc::IPR_BASE, 0x14, O_INTC);
    fill_owner(&mut o, bsc::BCR1, 8, O_BSC);
    fill_owner(&mut o, bsc::DCR, 8, O_BSC);
    fill_owner(&mut o, dmac::DMAOR, 2, O_DMAC);
    fill_owner(&mut o, dmac::CH_BASE[0], 16, O_DMAC);
    fill_owner(&mut o, dmac::CH_BASE[1], 16, O_DMAC);
    fill_owner(&mut o, mtu::TSTR, 2, O_MTU);
    fill_owner(&mut o, mtu::BASE[0], 16, O_MTU);
    fill_owner(&mut o, mtu::BASE[1], 3, O_MTU);
    fill_owner(&mut o, mtu::BASE[1] + 4, 8, O_MTU);
    fill_owner(&mut o, mtu::BASE[2], 3, O_MTU);
    fill_owner(&mut o, mtu::BASE[2] + 4, 8, O_MTU);
    fill_owner(&mut o, cmt::BASE, 14, O_CMT);
    fill_owner(&mut o, wdt::TCSR, 4, O_WDT);
    fill_owner(&mut o, sci::BASE0, 6, O_SCI0);
    fill_owner(&mut o, sci::BASE1, 6, O_SCI1);
    fill_owner(&mut o, adc::BASE, 8, O_ADC);
    fill_owner(&mut o, adc::ADCSR, 2, O_ADC);
    let mut i = 0;
    while i < ports::REG_COUNT {
        fill_owner(&mut o, ports::reg_addr(i), 2, O_PORTS);
        i += 1;
    }
    fill_owner(&mut o, SBYCR, 1, O_SYS);
    fill_owner(&mut o, CCR, 2, O_SYS);
    o
}

/// SH7042 의 레지스터 주인 표 (원본 `Machine` 이 SH7042 에서 IoMux 에 거는 것): SH7016 과 같은 모듈에 DMAC 채널 2·3, MTU 채널 3·4 덩어리,
/// 둘째 A/D, SH7016 포트 대신 [`Ports7042`] (플래시·DTC 레지스터 포함). A/D 0번은 H'FFFF8400 에 있다.
const fn build_owners_7042() -> [u8; REG_BYTES] {
    let mut o = [O_NONE; REG_BYTES];
    fill_owner(&mut o, intc::IPR_BASE, 0x14, O_INTC);
    fill_owner(&mut o, bsc::BCR1, 8, O_BSC);
    fill_owner(&mut o, bsc::DCR, 8, O_BSC);
    fill_owner(&mut o, dmac::DMAOR, 2, O_DMAC);
    let mut c = 0;
    while c < dmac::MAX_CHANNELS {
        fill_owner(&mut o, dmac::CH_BASE[c], 16, O_DMAC);
        c += 1;
    }
    fill_owner(&mut o, mtu::TSTR, 2, O_MTU);
    fill_owner(&mut o, mtu::BASE[0], 16, O_MTU);
    fill_owner(&mut o, mtu::BASE[1], 3, O_MTU);
    fill_owner(&mut o, mtu::BASE[1] + 4, 8, O_MTU);
    fill_owner(&mut o, mtu::BASE[2], 3, O_MTU);
    fill_owner(&mut o, mtu::BASE[2] + 4, 8, O_MTU);
    fill_owner(&mut o, mtu::BASE34, mtu::SPAN34 as usize, O_MTU);
    fill_owner(&mut o, cmt::BASE, 14, O_CMT);
    fill_owner(&mut o, wdt::TCSR, 4, O_WDT);
    fill_owner(&mut o, sci::BASE0, 6, O_SCI0);
    fill_owner(&mut o, sci::BASE1, 6, O_SCI1);
    fill_owner(&mut o, adc::BASE_7042, 8, O_ADC);
    fill_owner(&mut o, adc::BASE_7042 + 0x10, 1, O_ADC);
    fill_owner(&mut o, adc::BASE_7042 + 0x12, 1, O_ADC);
    fill_owner(&mut o, adc::BASE_7042 + 8, 8, O_ADC1);
    fill_owner(&mut o, adc::BASE_7042 + 0x11, 1, O_ADC1);
    fill_owner(&mut o, adc::BASE_7042 + 0x13, 1, O_ADC1);
    fill_owner(&mut o, ports7042::PADR, ports7042::BLOCK_SIZE as usize, O_PORTS42);
    fill_owner(&mut o, ports7042::FLASH, 4, O_PORTS42);
    fill_owner(&mut o, ports7042::DTC, 16, O_PORTS42);
    fill_owner(&mut o, SBYCR, 1, O_SYS);
    fill_owner(&mut o, CCR, 2, O_SYS);
    o
}

/// 칩 종류의 레지스터 주인 표
const fn owners_for(model: ChipModel) -> [u8; REG_BYTES] {
    match model {
        ChipModel::Sh7034 => m7034::build_owners(),
        ChipModel::Sh7042 => build_owners_7042(),
        ChipModel::Sh7016 => build_owners(),
    }
}

/// 칩 종류의 인터럽트 배치
const fn intc_for(model: ChipModel) -> Intc {
    match model {
        ChipModel::Sh7034 => Intc::with_layout(&intc::LAYOUT_SH7034),
        ChipModel::Sh7042 => Intc::with_layout(&intc::LAYOUT_SH7042),
        ChipModel::Sh7016 => Intc::new(),
    }
}

/// 칩 종류의 A/D 변환기 둘 (SH7042 만 둘째가 쓰인다)
const fn adc_for(model: ChipModel) -> [Adc; 2] {
    match model {
        ChipModel::Sh7042 => [Adc::sh7042(0), Adc::sh7042(1)],
        _ => [Adc::new(), Adc::sh7042(1)],
    }
}

const fn is_7042(model: ChipModel) -> bool {
    matches!(model, ChipModel::Sh7042)
}

/// SH-2 (SH7016) 한 개와 그 온칩 주변장치.
pub struct Machine {
    cfg: ChipConfig,
    /// SH7034: 칸 속성을 64 KB 쪽 표로 찾는다 (`pages` → 칸 묶음 번호, `attr` 는 묶음마다 512칸).
    paged: bool,
    attr: [u8; LINES],
    pages: [u16; m7034::PAGES],
    page_base: [u32; m7034::SLOTS],
    slots: u16,
    bus: BusTiming,
    cpu: CpuState,
    ev: Events,
    owners: [u8; REG_BYTES],
    intc: Intc,
    bsc: Bsc,
    dmac: Dmac,
    mtu: Mtu,
    cmt: Cmt,
    wdt: Wdt,
    sci: [Sci; 2],
    /// A/D 변환기 (SH7042 는 둘, 나머지는 0번만)
    adc: [Adc; 2],
    ports: Ports,
    ports42: Ports7042,
    sys: SysRegs,
    resets: u32,
    itu: m7034::Itu,
    bsc34: m7034::Bsc7034,
    dmac34: m7034::Dmac7034,
    ports34: m7034::Ports7034,
}

impl Machine {
    /// 운영 모드 2 (온칩 ROM 있음)의 SH7016.
    pub const fn new() -> Self {
        Self::with_mode(2)
    }

    pub const fn with_mode(mode: u8) -> Self {
        Self::with_config(ChipConfig::sh7016(mode))
    }

    /// 칩 구성 `cfg` 로 만든다 (SH7016 또는 SH7034).
    pub const fn with_config(cfg: ChipConfig) -> Self {
        let mode = cfg.mode;
        let paged = matches!(cfg.model, ChipModel::Sh7034);
        let mut m = Machine {
            cfg,
            paged,
            attr: [UNMAPPED_ATTR; LINES],
            pages: [m7034::NO_SLOT; m7034::PAGES],
            page_base: [0; m7034::SLOTS],
            slots: 0,
            bus: BusTiming::new(),
            cpu: CpuState::new(),
            ev: Events::new(),
            owners: owners_for(cfg.model),
            intc: intc_for(cfg.model),
            bsc: Bsc::new(),
            dmac: Dmac::with_channels(if is_7042(cfg.model) { 4 } else { 2 }),
            mtu: Mtu::with_channels(if is_7042(cfg.model) { 5 } else { 3 }),
            cmt: Cmt::new(),
            wdt: Wdt::new(),
            sci: [Sci::new(0), Sci::new(1)],
            adc: adc_for(cfg.model),
            ports: Ports::new(mode),
            ports42: Ports7042::new(),
            sys: SysRegs::new(),
            resets: 0,
            itu: m7034::Itu::new(),
            bsc34: m7034::Bsc7034::new(),
            dmac34: m7034::Dmac7034::new(),
            ports34: m7034::Ports7034::new(),
        };
        if paged {
            m.build_map_7034();
            m.bsc34.install_classes(&mut m.bus);
        } else {
            m.build_map();
            m.bsc.install_classes(&mut m.bus, &m.cfg);
        }
        m
    }

    /// 칩 안쪽 칸 배치: 레지스터 영역, 온칩 RAM, 온칩 ROM (모드 2 이상). 나머지는 보드가 `map_*` 으로 붙인다.
    const fn build_map(&mut self) {
        let c = self.cfg;
        self.map_kind(c.regfield_base, c.regfield_size, CLS_PERIPH16, K_REG);
        // 8비트 주변 영역 (SCI 등), 상태 3 의 16비트 영역 (DMAC·BSC 뒤쪽, 캐시 컨트롤)
        self.map_kind(0xFFFF_8180, 0x80, CLS_PERIPH8, K_REG);
        self.map_kind(0xFFFF_8680, 0x80, CLS_PERIPH16_S3, K_REG);
        self.map_kind(0xFFFF_8700, 0x100, CLS_PERIPH16_S3, K_REG);
        self.set_noexec(c.regfield_base, c.regfield_size, true);
        self.map_memory(c.ram_base, c.ram_size_aligned(), CLS_ONCHIP_RAM);
        if c.rom_enabled() {
            self.map_memory(0, c.rom_size, CLS_ONCHIP_ROM);
        }
    }

    /// 모든 상태를 전원 투입 직후 값으로 (큰 임시 값 없이).
    pub fn init(&mut self, model: ChipModel, mode: u8) {
        self.cfg = ChipConfig::for_model(model, mode);
        self.paged = matches!(model, ChipModel::Sh7034);
        for a in self.attr.iter_mut() {
            *a = UNMAPPED_ATTR;
        }
        self.pages = [m7034::NO_SLOT; m7034::PAGES];
        self.slots = 0;
        self.owners = owners_for(model);
        self.bus = BusTiming::new();
        self.cpu = CpuState::new();
        self.ev = Events::new();
        self.intc = intc_for(model);
        self.bsc = Bsc::new();
        self.dmac = Dmac::with_channels(if is_7042(model) { 4 } else { 2 });
        self.mtu = Mtu::with_channels(if is_7042(model) { 5 } else { 3 });
        self.cmt = Cmt::new();
        self.wdt = Wdt::new();
        self.sci = [Sci::new(0), Sci::new(1)];
        self.adc = adc_for(model);
        self.ports = Ports::new(mode);
        self.ports42 = Ports7042::new();
        self.sys = SysRegs::new();
        self.resets = 0;
        self.itu = m7034::Itu::new();
        self.bsc34 = m7034::Bsc7034::new();
        self.dmac34 = m7034::Dmac7034::new();
        self.ports34 = m7034::Ports7034::new();
        if self.paged {
            self.build_map_7034();
            self.bsc34.install_classes(&mut self.bus);
        } else {
            self.build_map();
            self.bsc.install_classes(&mut self.bus, &self.cfg);
        }
    }

    pub const fn cfg(&self) -> &ChipConfig {
        &self.cfg
    }

    pub const fn cpu(&self) -> &CpuState {
        &self.cpu
    }

    pub fn cpu_mut(&mut self) -> &mut CpuState {
        &mut self.cpu
    }

    pub const fn regs(&self) -> &Regs {
        &self.cpu.regs
    }

    /// 안쪽 리셋(워치독 포함)이 일어난 횟수.
    pub const fn resets(&self) -> u32 {
        self.resets
    }

    pub const fn bus_timing(&self) -> &BusTiming {
        &self.bus
    }

    /// 모듈과 CPU 를 모두 리셋한다 (전원 리셋 또는 RES 핀).
    pub fn reset(&mut self, host: &mut dyn Host) {
        self.reset_internal(host, false);
    }

    /// 칩 전체를 안쪽에서 리셋한다. `by_watchdog` 이면 RSTCSR 과 포트는 그대로 둔다.
    pub(crate) fn reset_internal(&mut self, host: &mut dyn Host, by_watchdog: bool) {
        if self.paged {
            return self.reset_internal_7034(host, by_watchdog);
        }
        self.resets += 1;
        self.intc_reset();
        self.bsc_reset();
        self.dmac_reset();
        self.mtu_reset();
        self.cmt_reset();
        self.wdt_reset(by_watchdog);
        self.sci_reset(0);
        self.sci_reset(1);
        self.adc_reset(0);
        let sh7042 = is_7042(self.cfg.model);
        if sh7042 {
            self.adc_reset(1);
        }
        if !by_watchdog {
            self.ports.reset();
            if sh7042 {
                self.ports42.reset();
            }
        }
        self.sys = SysRegs::new();
        self.cpu.standby_request = false;
        self.set_cache_control(0);
        self.cpu_reset(host);
    }

    // --- 레지스터 영역 -------------------------------------------------------------

    fn owner(&self, a: u32) -> u8 {
        self.owners[(a.wrapping_sub(self.cfg.regfield_base) as usize) & (REG_BYTES - 1)]
    }

    fn sys_read8(&mut self, a: u32) -> u8 {
        if a == SBYCR {
            self.sys.sbycr
        } else if a == CCR + 1 {
            self.cpu.ccr & 0x1F
        } else {
            0
        }
    }

    fn sys_write8(&mut self, a: u32, v: u8) {
        if a == SBYCR {
            self.sys.sbycr = v;
            self.cpu.standby_request = v & 0x80 != 0;
        } else if a == CCR + 1 {
            self.set_cache_control(v & 0x1F);
        }
    }

    pub(crate) fn reg_read8(&mut self, host: &mut dyn Host, a: u32) -> u8 {
        match self.owner(a) {
            O_INTC => self.intc_read8(a),
            O_BSC => self.bsc_read8(a),
            O_DMAC => self.dmac_read8(a),
            O_MTU => self.mtu_read8(host, a),
            O_CMT => self.cmt_read8(a),
            O_WDT => self.wdt_read8(host, a),
            O_SCI0 => self.sci_read8(host, 0, a),
            O_SCI1 => self.sci_read8(host, 1, a),
            O_ADC => self.adc_read8(host, 0, a),
            O_ADC1 => self.adc_read8(host, 1, a),
            O_PORTS => self.ports_read8(a),
            O_PORTS42 => self.ports42.read8(a),
            O_SYS => self.sys_read8(a),
            O_BSC34 => self.bsc34_read8(a),
            O_DMAC34 => self.dmac34_read8(a),
            O_ITU => self.itu_read8(a),
            O_PORTS34 => self.ports34_read8(a),
            O_WDT34 => self.wdt_read8(host, m7034::rebase_wdt(a)),
            O_SCI34_0 => self.sci_read8(host, 0, m7034::rebase_sci(0, a)),
            O_SCI34_1 => self.sci_read8(host, 1, m7034::rebase_sci(1, a)),
            O_ADC34 => self.adc_read8(host, 0, m7034::rebase_adc(a)),
            _ => host.reg_read8(a),
        }
    }

    pub(crate) fn reg_write8(&mut self, host: &mut dyn Host, a: u32, v: u8) {
        match self.owner(a) {
            O_INTC => self.intc_write8(a, v),
            O_BSC => self.bsc_write8(a, v),
            O_DMAC => self.dmac_write8(a, v),
            O_MTU => self.mtu_write8(host, a, v),
            O_CMT => self.cmt_write8(a, v),
            O_WDT => {} // 바이트 쓰기는 무시
            O_SCI0 => self.sci_write8(host, 0, a, v),
            O_SCI1 => self.sci_write8(host, 1, a, v),
            O_ADC => self.adc_write8(host, 0, a, v),
            O_ADC1 => self.adc_write8(host, 1, a, v),
            O_PORTS => self.ports_write8(host, a, v),
            O_PORTS42 => self.ports42.write8(a, v),
            O_SYS => self.sys_write8(a, v),
            O_BSC34 => self.bsc34_write8(a, v),
            O_DMAC34 => self.dmac34_write8(a, v),
            O_ITU => self.itu_write8(a, v),
            O_PORTS34 => self.ports34_write8(host, a, v),
            O_WDT34 => {} // 바이트 쓰기는 무시
            O_SCI34_0 => self.sci_write8(host, 0, m7034::rebase_sci(0, a), v),
            O_SCI34_1 => self.sci_write8(host, 1, m7034::rebase_sci(1, a), v),
            O_ADC34 => self.adc_write8(host, 0, m7034::rebase_adc(a), v),
            _ => host.reg_write8(a, v),
        }
    }

    pub(crate) fn reg_read16(&mut self, host: &mut dyn Host, a: u32) -> u16 {
        let o = self.owner(a);
        if o == self.owner(a.wrapping_add(1)) {
            match o {
                O_INTC => return self.intc_read16(a),
                O_BSC => return self.bsc_read16(a),
                O_DMAC => return self.dmac_read16(a),
                O_MTU => return self.mtu_read16(host, a),
                O_CMT => return self.cmt_read16(a),
                O_ADC => return self.adc_read16(host, 0, a),
                O_ADC1 => return self.adc_read16(host, 1, a),
                O_PORTS => return self.ports_read16(a),
                O_PORTS42 => return self.ports42.read16(a),
                O_BSC34 => return self.bsc34_read16(a),
                O_DMAC34 => return self.dmac34_read16(a),
                O_ITU => return self.itu_read16(a),
                O_PORTS34 => return self.ports34_read16(a),
                O_ADC34 => return self.adc_read16(host, 0, m7034::rebase_adc(a)),
                _ => {}
            }
        }
        let hi = self.reg_read8(host, a) as u16;
        let lo = self.reg_read8(host, a.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    pub(crate) fn reg_write16(&mut self, host: &mut dyn Host, a: u32, v: u16) {
        let o = self.owner(a);
        if o == self.owner(a.wrapping_add(1)) {
            match o {
                O_INTC => return self.intc_write16(a, v),
                O_BSC => return self.bsc_write16(a, v),
                O_DMAC => return self.dmac_write16(a, v),
                O_MTU => return self.mtu_write16(host, a, v),
                O_CMT => return self.cmt_write16(a, v),
                O_WDT => return self.wdt_write16(host, a, v),
                O_PORTS => return self.ports_write16(host, a, v),
                O_PORTS42 => return self.ports42.write16(a, v),
                O_BSC34 => return self.bsc34_write16(a, v),
                O_DMAC34 => return self.dmac34_write16(a, v),
                O_ITU => return self.itu_write16(a, v),
                O_PORTS34 => return self.ports34_write16(host, a, v),
                O_WDT34 => return self.wdt_write16(host, m7034::rebase_wdt(a), v),
                _ => {}
            }
        }
        self.reg_write8(host, a, (v >> 8) as u8);
        self.reg_write8(host, a.wrapping_add(1), v as u8);
    }

    pub(crate) fn reg_read32(&mut self, host: &mut dyn Host, a: u32) -> u32 {
        if self.owner(a) == O_DMAC && self.owner(a.wrapping_add(3)) == O_DMAC {
            return self.dmac_read32(a);
        }
        if self.owner(a) == O_PORTS42 && self.owner(a.wrapping_add(3)) == O_PORTS42 {
            return self.ports42.read32(a);
        }
        let hi = self.reg_read16(host, a) as u32;
        let lo = self.reg_read16(host, a.wrapping_add(2)) as u32;
        (hi << 16) | lo
    }

    pub(crate) fn reg_write32(&mut self, host: &mut dyn Host, a: u32, v: u32) {
        let o = self.owner(a);
        if o == O_DMAC && self.owner(a.wrapping_add(3)) == O_DMAC {
            return self.dmac_write32(a, v);
        }
        if o == O_PORTS42 && self.owner(a.wrapping_add(3)) == O_PORTS42 {
            return self.ports42.write32(a, v);
        }
        if o == O_WDT || o == O_WDT34 {
            return; // 긴낱말 쓰기는 무시
        }
        self.reg_write16(host, a, (v >> 16) as u16);
        self.reg_write16(host, a.wrapping_add(2), v as u16);
    }
}

impl Machine {
    /// SH7042 포트 (진단용 읽기)
    pub const fn ports7042(&self) -> &Ports7042 {
        &self.ports42
    }

    /// SH7042 포트 `p` 의 입력 핀 수준 (리셋하면 모두 높음으로 돌아간다 — 보드가 리셋 뒤에 다시 준다)
    pub fn set_ports7042_input(&mut self, p: Port7042, levels: u32) {
        self.ports42.set_input(p, levels);
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

impl ChipConfig {
    /// 온칩 RAM 크기를 128바이트 칸에 맞춘 값 (0xC00 은 이미 맞다).
    const fn ram_size_aligned(&self) -> u32 {
        (self.ram_size + 0x7F) & !0x7F
    }
}

const _: u32 = ONCHIP_BASE;

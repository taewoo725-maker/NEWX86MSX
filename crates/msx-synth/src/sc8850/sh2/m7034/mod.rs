// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7034 (SH-1) 칩 — gearmulator (GPL-3.0) `source/cpu/sh2/machine7034.hpp`, `chip.hpp` (SH7034 구성),
//! `common/pagedbus.hpp` (64 KB 쪽과 거울) 이식. 주변장치는 `itu.cpp`, `bsc7034.cpp`, `dmac7034.cpp`, `ports7034.cpp` 를 옮긴 하위 모듈에 있다.
//!
//! 같은 [`Machine`] 이 칩 종류로 갈라 돌린다 (CPU·명령 해석·버스·INTC·SCI·A/D·WDT 는 SH7016 과 같은 코드).
//! - 주소 공간 (SH7032/34 설명서 표 8.3): A26-A24 가 영역 0-7 (각 16 MB), A27 은 바깥 영역의 8비트(0)·16비트(1) 그림자.
//!   칩은 A0-A27 만 풀어서 데이터·명령 주소를 `0x0FFF_FFFF` 로 자른다.
//! - 온칩: 64 KB 마스크 ROM (영역 0, 모드 2, 두 그림자 모두), 레지스터 H'5FFFE00-H'5FFFFFF (3상태),
//!   4 KB RAM 은 영역 7 의 A27 = 1 쪽 (관례상 H'FFFF000; 64 KB 쪽 하나로 잡고 H'F000000-H'FFFFFFF 에 거울).
//! - 칸 속성은 64 KB 쪽 표(`pages`)가 칸 묶음 번호를 가리키고, 묶음마다 128바이트 칸 512개 속성을 둔다 (고정 배열, 힙 없음).
//!   거울 쪽은 같은 묶음을 가리키며, 호스트에는 묶음의 본래 주소가 넘어간다.
//! - SCI·A/D·WDT 는 SH7016 모듈을 그대로 쓰고 레지스터 주소만 옮겨 부른다 (`rebase_*`).
//! - 다른 점: 원본은 모듈의 DMA 요청을 즉시 처리하지만 여기서는 다음 명령 경계에서 처리한다 (SH7016 과 같음).
//!   UBC·TPC 는 레지스터만 있고, ITU 의 TIOR·동기·PWM·버퍼 모드는 저장만 한다 (원본과 같음).

pub mod bsc;
pub mod dmac;
pub mod itu;
pub mod ports;

pub use bsc::Bsc7034;
pub use dmac::Dmac7034;
pub use itu::Itu;
pub use ports::Ports7034;

use super::bus::{A_NOEXEC, CLS_ONCHIP_RAM, CLS_ONCHIP_ROM, CLS_PERIPH16_S3, K_REG, UNMAPPED_ATTR};
use super::{adc, sci, wdt, ChipConfig, ChipModel, Host, Machine};
use super::{O_ADC34, O_BSC34, O_DMAC34, O_INTC, O_ITU, O_NONE, O_PORTS34, O_SCI34_0, O_SCI34_1, O_WDT34, REG_BYTES};
use core::ops::{Deref, DerefMut};

/// 64 KB 쪽 수 (A0-A27 = 256 MB).
pub(crate) const PAGES: usize = 0x1000;
/// 칸 묶음 수 (묶음 하나 = 64 KB = 128바이트 칸 512개). 서로 다른 쪽을 이만큼 붙일 수 있다 (32 MB).
pub(crate) const SLOTS: usize = 512;
pub(crate) const NO_SLOT: u16 = 0xFFFF;
const SLOT_SHIFT: usize = 9;

pub const SCI_BASE: [u32; 2] = [0x05FF_FEC0, 0x05FF_FEC8];
pub const ADC_BASE: u32 = 0x05FF_FEE0;
pub const WDT_BASE: u32 = 0x05FF_FFB8;
/// 영역 0 의 A27 = 1 그림자 (온칩 ROM 이 비친다).
pub const ROM_SHADOW: u32 = 0x0800_0000;
/// 온칩 RAM 그림자가 차지하는 영역 7 (A27 = 1).
pub const RAM_AREA: u32 = 0x0F00_0000;

/// SH7034 WDT 주소 → SH7016 모듈이 쓰는 주소.
pub(crate) const fn rebase_wdt(a: u32) -> u32 {
    a.wrapping_sub(WDT_BASE).wrapping_add(wdt::TCSR)
}

pub(crate) const fn rebase_sci(ch: usize, a: u32) -> u32 {
    let to = if ch == 0 { sci::BASE0 } else { sci::BASE1 };
    a.wrapping_sub(SCI_BASE[ch]).wrapping_add(to)
}

pub(crate) const fn rebase_adc(a: u32) -> u32 {
    a.wrapping_sub(ADC_BASE).wrapping_add(adc::BASE)
}

const fn fill(o: &mut [u8; REG_BYTES], base: u32, len: usize, id: u8) {
    let s = (base - 0x05FF_FE00) as usize;
    let mut i = 0;
    while i < len {
        o[s + i] = id;
        i += 1;
    }
}

/// H'5FFFE00 부터의 레지스터 주인 표.
pub(crate) const fn build_owners() -> [u8; REG_BYTES] {
    let mut o = [O_NONE; REG_BYTES];
    fill(&mut o, SCI_BASE[0], 6, O_SCI34_0);
    fill(&mut o, SCI_BASE[1], 6, O_SCI34_1);
    fill(&mut o, ADC_BASE, 10, O_ADC34);
    fill(&mut o, itu::BASE, 0x40, O_ITU);
    fill(&mut o, dmac::BASE, 0x40, O_DMAC34);
    fill(&mut o, 0x05FF_FF84, 10, O_INTC); // IPRA-IPRE
    fill(&mut o, 0x05FF_FF8E, 2, O_INTC); // ICR
    fill(&mut o, ports::UBC, 10, O_PORTS34);
    fill(&mut o, bsc::BASE, 0x14, O_BSC34);
    fill(&mut o, WDT_BASE, 4, O_WDT34);
    fill(&mut o, ports::SBYCR, 1, O_PORTS34);
    fill(&mut o, ports::PADR, 0x12, O_PORTS34);
    fill(&mut o, ports::CASCR, 2, O_PORTS34);
    fill(&mut o, ports::TPC, 8, O_PORTS34);
    o
}

impl Machine {
    /// 인터럽트 컨트롤러 (배치·IPR·요청 보기).
    pub const fn intc(&self) -> &super::Intc {
        &self.intc
    }

    // --- 쪽 표 (원본 `PagedBus`) ---------------------------------------------------

    /// 쪽 `page` 에 새 칸 묶음을 준다 (모자라면 `NO_SLOT`).
    const fn new_slot(&mut self, page: usize) -> u16 {
        if self.slots as usize >= SLOTS {
            return NO_SLOT;
        }
        let s = self.slots;
        self.slots += 1;
        self.page_base[s as usize] = (page as u32) << 16;
        let mut i = 0;
        while i < (1 << SLOT_SHIFT) {
            self.attr[((s as usize) << SLOT_SHIFT) + i] = UNMAPPED_ATTR;
            i += 1;
        }
        self.pages[page] = s;
        s
    }

    /// 범위의 칸 속성을 바꾼다. `op` 0 = 넣기 (없는 쪽은 새로 잡는다), 1 = OR, 2 = AND (없는 쪽은 건너뛴다).
    pub(crate) const fn paged_set_lines(&mut self, base: u32, size: u32, v: u8, op: u8) {
        let mut a = base & !0x7F;
        let mut n = (size as u64 + 0x7F) >> 7;
        while n > 0 {
            let m = a & self.cfg.addr_mask;
            let page = (m >> 16) as usize;
            let mut slot = self.pages[page];
            if slot == NO_SLOT && op == 0 {
                slot = self.new_slot(page);
            }
            if slot != NO_SLOT {
                let i = ((slot as usize) << SLOT_SHIFT) | ((m >> 7) & 0x1FF) as usize;
                self.attr[i] = match op {
                    0 => v,
                    1 => self.attr[i] | v,
                    _ => self.attr[i] & v,
                };
            }
            a = a.wrapping_add(0x80);
            n -= 1;
        }
    }

    /// SH7034 의 칸 찾기: A27 까지 자르고 쪽 표를 거친다. 호스트에는 칸 묶음의 본래 주소를 준다.
    #[inline]
    pub(crate) fn resolve_paged(&self, a: u32) -> (u8, u32) {
        let m = a & self.cfg.addr_mask;
        let s = self.pages[(m >> 16) as usize & (PAGES - 1)];
        if s == NO_SLOT {
            return (UNMAPPED_ATTR, m);
        }
        let s = s as usize;
        (self.attr[(s << SLOT_SHIFT) | ((m >> 7) & 0x1FF) as usize], self.page_base[s] | (m & 0xFFFF))
    }

    /// 거울: `base` 부터 `size` 바이트의 쪽이 `target` 쪽에 붙은 것을 보인다 (64 KB 단위, 원본 `Bus::mirror`).
    /// 아직 붙지 않은 쪽은 비어 있는 채로 비친다. SH7034 에서만 뜻이 있다 (SH7016 은 아무 일도 안 한다).
    pub const fn mirror(&mut self, base: u32, size: u32, target: u32) {
        if !self.paged {
            return;
        }
        let mask = self.cfg.addr_mask;
        let b = ((base & mask) >> 16) as usize;
        let t = ((target & mask) >> 16) as usize;
        let n = (size >> 16) as usize;
        let mut i = 0;
        while i < n && b + i < PAGES && t + i < PAGES {
            self.pages[b + i] = self.pages[t + i];
            i += 1;
        }
    }

    /// 칩 안쪽 배치: 레지스터, 온칩 RAM 과 그 거울, 온칩 ROM 과 A27 그림자 (모드 2).
    pub(crate) const fn build_map_7034(&mut self) {
        let c = self.cfg;
        self.map_kind(c.regfield_base, c.regfield_size, CLS_PERIPH16_S3, K_REG);
        self.paged_set_lines(c.regfield_base, c.regfield_size, A_NOEXEC, 1);
        self.map_memory(c.ram_base, c.ram_size, CLS_ONCHIP_RAM);
        let mut a = RAM_AREA;
        while a < c.ram_base {
            self.mirror(a, 0x1_0000, c.ram_base);
            a += 0x1_0000;
        }
        if c.rom_enabled() {
            self.map_memory(0, c.rom_size, CLS_ONCHIP_ROM);
            self.mirror(ROM_SHADOW, c.rom_size, 0);
        }
    }

    /// SH7034 의 리셋. 워치독(수동) 리셋은 BSC·PFC·포트를 그대로 둔다 (4.2.1).
    pub(crate) fn reset_internal_7034(&mut self, host: &mut dyn Host, by_watchdog: bool) {
        self.resets += 1;
        self.intc_reset();
        if !by_watchdog {
            self.bsc34_reset();
        }
        self.dmac34_reset();
        self.itu_reset();
        self.wdt_reset(by_watchdog);
        self.sci_reset(0);
        self.sci_reset(1);
        self.adc_reset(0);
        if !by_watchdog {
            self.ports34_reset();
        }
        self.cpu_reset(host);
    }
}

/// SH7034 한 개 (원본 `Machine7034`). 속은 SH7034 로 만든 [`Machine`] 이고 `Deref` 로 그 기능을 모두 쓴다
/// (`run`, `step`, `reset`, `map_memory`, `map_device`, `set_noexec`, `mirror`, `set_irq_pin`, `set_nmi_pin`,
/// `sci_receive_byte`, `set_adc_input`, `schedule_host_event`, `bus_read*` ...).
/// 객체가 크므로 보드는 한 번만 잡아 두고 [`Machine7034::init`] 으로 되돌린다.
pub struct Machine7034 {
    m: Machine,
}

impl Machine7034 {
    pub const SCI0: u32 = SCI_BASE[0];
    pub const SCI1: u32 = SCI_BASE[1];
    pub const ADC: u32 = ADC_BASE;
    pub const WDT: u32 = WDT_BASE;
    pub const ROM_SHADOW: u32 = ROM_SHADOW;
    pub const RAM_AREA: u32 = RAM_AREA;

    /// 운영 모드 `mode` (0/1 = 온칩 ROM 없음, 2 = 온칩 ROM).
    pub const fn new(mode: u8) -> Self {
        Machine7034 { m: Machine::with_config(ChipConfig::sh7034(mode)) }
    }

    /// 모든 상태를 전원 투입 직후 값으로 (보드가 붙인 칸도 지워진다).
    pub fn init(&mut self, mode: u8) {
        self.m.init(ChipModel::Sh7034, mode);
    }

    pub const fn machine(&self) -> &Machine {
        &self.m
    }

    pub fn machine_mut(&mut self) -> &mut Machine {
        &mut self.m
    }

    /// RXD 에 바이트 하나 (오류 없는 비동기 프레임).
    pub fn sci_receive(&mut self, host: &mut dyn Host, ch: usize, byte: u8) {
        self.m.sci_receive_byte(host, ch, byte, false, false, false);
    }

    /// DREQn 핀 (참 = 낮음, 채널 0·1).
    pub fn set_dreq(&mut self, ch: usize, low: bool) {
        self.m.dmac34_set_dreq(ch, low);
    }
}

impl Default for Machine7034 {
    fn default() -> Self {
        Self::new(2)
    }
}

impl Deref for Machine7034 {
    type Target = Machine;
    fn deref(&self) -> &Machine {
        &self.m
    }
}

impl DerefMut for Machine7034 {
    fn deref_mut(&mut self) -> &mut Machine {
        &mut self.m
    }
}

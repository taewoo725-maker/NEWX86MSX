// made in Kim.T.W. 수정일 : 2026-12-13
//! 인터럽트 컨트롤러 (원본 `intc.cpp`, `intc.hpp`; SH7014 설명서 6장의 SH7016 판, SH7032/34 설명서 5장의 SH7034 판).
//!
//! 원천: NMI(모서리, 수준 16), IRQn 핀(ICR 에 따라 수준 또는 모서리), 온칩 모듈 요청.
//! 우선순위: 원천의 IPR 반바이트(0 = 막음), 같으면 칩의 기본 순서(표의 차례). 이긴 것을 (수준, 벡터)로 CPU 에 낸다.
//! 모서리로 잡은 IRQ 요청은 받아들여지거나 ISR 깃발에 0 을 쓰면 내려간다.
//! 모듈 요청을 DMAC 으로 돌려놓은 원천은 CPU 에 보이지 않는다 (DMAC 이 처리한다).
//! 어떤 원천이 있는지, 벡터·IPR 자리·레지스터 주소는 칩마다 [`IntcLayout`] 이 정한다 (원본 `intc_layout`).

use super::cpu::PEND_DMA;
use super::Machine;

/// 인터럽트 원천 번호 (원본 `IrqSrc` 중 SH7016 에 있는 것, 기본 우선순위 차례).
pub mod irq {
    pub const IRQ0: usize = 0;
    pub const IRQ1: usize = 1;
    pub const IRQ2: usize = 2;
    pub const IRQ3: usize = 3;
    pub const IRQ6: usize = 4;
    pub const IRQ7: usize = 5;
    pub const DEI0: usize = 6;
    pub const DEI1: usize = 7;
    pub const TGI0A: usize = 8;
    pub const TGI0B: usize = 9;
    pub const TGI0C: usize = 10;
    pub const TGI0D: usize = 11;
    pub const TCI0V: usize = 12;
    pub const TGI1A: usize = 13;
    pub const TGI1B: usize = 14;
    pub const TCI1V: usize = 15;
    pub const TCI1U: usize = 16;
    pub const TGI2A: usize = 17;
    pub const TGI2B: usize = 18;
    pub const TCI2V: usize = 19;
    pub const TCI2U: usize = 20;
    pub const ERI0: usize = 21;
    pub const RXI0: usize = 22;
    pub const TXI0: usize = 23;
    pub const TEI0: usize = 24;
    pub const ERI1: usize = 25;
    pub const RXI1: usize = 26;
    pub const TXI1: usize = 27;
    pub const TEI1: usize = 28;
    pub const ADI: usize = 29;
    pub const CMI0: usize = 30;
    pub const CMI1: usize = 31;
    pub const ITI: usize = 32;
    /// 버스 상태 컨트롤러의 리프레시 비교 일치
    pub const CMI: usize = 33;
    // 여기부터 SH7034 에만 있는 원천 (ITU 의 IMIAn/IMIBn/OVIn 은 TGInA/TGInB/TCInV 이름을 쓴다).
    pub const IRQ4: usize = 34;
    pub const IRQ5: usize = 35;
    pub const DEI2: usize = 36;
    pub const DEI3: usize = 37;
    pub const TGI3A: usize = 38;
    pub const TGI3B: usize = 39;
    pub const TCI3V: usize = 40;
    pub const TGI4A: usize = 41;
    pub const TGI4B: usize = 42;
    pub const TCI4V: usize = 43;
    /// 버스 상태 컨트롤러의 패리티 오류
    pub const PEI: usize = 44;
    // 여기부터 SH7042 에만 있는 원천 (MTU 채널 3·4 의 TGRC/D, 둘째 A/D, DTC, MTU 출력 허가).
    pub const TGI3C: usize = 45;
    pub const TGI3D: usize = 46;
    pub const TGI4C: usize = 47;
    pub const TGI4D: usize = 48;
    /// 둘째 A/D 변환기
    pub const ADI1: usize = 49;
    /// DTC 소프트웨어 기동 끝
    pub const SWDTEND: usize = 50;
    /// MTU 출력 허가
    pub const OEI: usize = 51;
    pub const COUNT: usize = 52;
}
use irq::COUNT;

/// 원천 하나의 자리. `vector` 0 = 이 칩에 없는 원천.
#[derive(Clone, Copy, Debug)]
pub struct SrcInfo {
    pub vector: u8,
    /// IPR 번호
    pub ipr: u8,
    /// IPR 안의 반바이트 위치 (12, 8, 4, 0)
    pub shift: u8,
    /// 같은 수준끼리의 기본 순서 (0 = 가장 높음)
    pub rank: u8,
}

/// 칩 하나의 인터럽트 배치 (원본 `IntcLayout`).
#[derive(Clone, Copy, Debug)]
pub struct IntcLayout {
    pub src: [SrcInfo; COUNT],
    /// IPRA 주소 (IPRB.. 는 +2 씩)
    pub ipr_base: u32,
    pub ipr_count: u32,
    /// ICR: NMIL 비트 15, NMIE 비트 8, IRQnS 는 `pin_bit` 자리
    pub icr: u32,
    /// ISR 주소 (0 = 없음, SH7034)
    pub isr: u32,
    /// ICR 의 쓸 수 있는 비트
    pub icr_mask: u16,
    /// IRQn 의 ICR/ISR 비트 (`NO_PIN` = 핀 없음)
    pub pin_bit: [u8; 8],
    /// IRQn 의 원천
    pub pin_src: [usize; 8],
}

const NO_PIN: u8 = 0xFF;

/// (원천, 벡터, IPR 번호, 반바이트 위치) 를 기본 우선순위 차례로 늘어놓은 표에서 배치를 만든다.
#[allow(clippy::too_many_arguments)]
const fn make_layout(
    entries: &[(usize, u8, u8, u8)],
    ipr_base: u32,
    ipr_count: u32,
    icr: u32,
    isr: u32,
    icr_mask: u16,
    pin_bit: [u8; 8],
    pin_src: [usize; 8],
) -> IntcLayout {
    let mut src = [SrcInfo { vector: 0, ipr: 0, shift: 0, rank: 0xFF }; COUNT];
    let mut i = 0;
    while i < entries.len() {
        let (s, vector, ipr, shift) = entries[i];
        src[s] = SrcInfo { vector, ipr, shift, rank: i as u8 };
        i += 1;
    }
    IntcLayout { src, ipr_base, ipr_count, icr, isr, icr_mask, pin_bit, pin_src }
}

use irq::*;

/// SH7016 (SH7014 설명서 표 6.3, ADI 는 138).
pub const LAYOUT_SH7016: IntcLayout = make_layout(
    &[
        (IRQ0, 64, 0, 12),
        (IRQ1, 65, 0, 8),
        (IRQ2, 66, 0, 4),
        (IRQ3, 67, 0, 0),
        (IRQ6, 70, 1, 4),
        (IRQ7, 71, 1, 0),
        (DEI0, 72, 2, 12),
        (DEI1, 76, 2, 8),
        (TGI0A, 88, 3, 12),
        (TGI0B, 89, 3, 12),
        (TGI0C, 90, 3, 12),
        (TGI0D, 91, 3, 12),
        (TCI0V, 92, 3, 8),
        (TGI1A, 96, 3, 4),
        (TGI1B, 97, 3, 4),
        (TCI1V, 100, 3, 0),
        (TCI1U, 101, 3, 0),
        (TGI2A, 104, 4, 12),
        (TGI2B, 105, 4, 12),
        (TCI2V, 108, 4, 8),
        (TCI2U, 109, 4, 8),
        (ERI0, 128, 5, 4),
        (RXI0, 129, 5, 4),
        (TXI0, 130, 5, 4),
        (TEI0, 131, 5, 4),
        (ERI1, 132, 5, 0),
        (RXI1, 133, 5, 0),
        (TXI1, 134, 5, 0),
        (TEI1, 135, 5, 0),
        (ADI, 138, 6, 12),
        (CMI0, 144, 6, 4),
        (CMI1, 148, 6, 0),
        (ITI, 152, 7, 12),
        (CMI, 153, 7, 12),
    ],
    0xFFFF_8348,
    8,
    0xFFFF_8358,
    0xFFFF_835A,
    0x01F3,
    [7, 6, 5, 4, NO_PIN, NO_PIN, 1, 0],
    [IRQ0, IRQ1, IRQ2, IRQ3, IRQ0, IRQ0, IRQ6, IRQ7],
);

/// SH7034 (SH7032/34 설명서 표 5.3, 5.4): IPRA-IPRE 는 H'5FFFF84, ICR 은 H'5FFFF8E (IRQ0S..IRQ7S 가 비트 7..0), ISR 없음.
pub const LAYOUT_SH7034: IntcLayout = make_layout(
    &[
        (IRQ0, 64, 0, 12),
        (IRQ1, 65, 0, 8),
        (IRQ2, 66, 0, 4),
        (IRQ3, 67, 0, 0),
        (IRQ4, 68, 1, 12),
        (IRQ5, 69, 1, 8),
        (IRQ6, 70, 1, 4),
        (IRQ7, 71, 1, 0),
        (DEI0, 72, 2, 12),
        (DEI1, 74, 2, 12),
        (DEI2, 76, 2, 8),
        (DEI3, 78, 2, 8),
        (TGI0A, 80, 2, 4),
        (TGI0B, 81, 2, 4),
        (TCI0V, 82, 2, 4),
        (TGI1A, 84, 2, 0),
        (TGI1B, 85, 2, 0),
        (TCI1V, 86, 2, 0),
        (TGI2A, 88, 3, 12),
        (TGI2B, 89, 3, 12),
        (TCI2V, 90, 3, 12),
        (TGI3A, 92, 3, 8),
        (TGI3B, 93, 3, 8),
        (TCI3V, 94, 3, 8),
        (TGI4A, 96, 3, 4),
        (TGI4B, 97, 3, 4),
        (TCI4V, 98, 3, 4),
        (ERI0, 100, 3, 0),
        (RXI0, 101, 3, 0),
        (TXI0, 102, 3, 0),
        (TEI0, 103, 3, 0),
        (ERI1, 104, 4, 12),
        (RXI1, 105, 4, 12),
        (TXI1, 106, 4, 12),
        (TEI1, 107, 4, 12),
        (PEI, 108, 4, 8),
        (ADI, 109, 4, 8),
        (ITI, 112, 4, 4),
        (CMI, 113, 4, 4),
    ],
    0x05FF_FF84,
    5,
    0x05FF_FF8E,
    0,
    0x01FF,
    [7, 6, 5, 4, 3, 2, 1, 0],
    [IRQ0, IRQ1, IRQ2, IRQ3, IRQ4, IRQ5, IRQ6, IRQ7],
);

/// SH7042 (SH7040 설명서 표 6.3, 6.4): SH7014 판에 IRQ4/5, DMAC 2/3, MTU 3/4, 둘째 A/D (A 마스크: ADI1 137), DTC (SWDTEND 140),
/// MTU 출력 허가 (OEI 156) 를 더한 것. 레지스터 주소는 SH7016 과 같고 IRQ4·IRQ5 핀이 있다.
pub const LAYOUT_SH7042: IntcLayout = make_layout(
    &[
        (IRQ0, 64, 0, 12),
        (IRQ1, 65, 0, 8),
        (IRQ2, 66, 0, 4),
        (IRQ3, 67, 0, 0),
        (IRQ4, 68, 1, 12),
        (IRQ5, 69, 1, 8),
        (IRQ6, 70, 1, 4),
        (IRQ7, 71, 1, 0),
        (DEI0, 72, 2, 12),
        (DEI1, 76, 2, 8),
        (DEI2, 80, 2, 4),
        (DEI3, 84, 2, 0),
        (TGI0A, 88, 3, 12),
        (TGI0B, 89, 3, 12),
        (TGI0C, 90, 3, 12),
        (TGI0D, 91, 3, 12),
        (TCI0V, 92, 3, 8),
        (TGI1A, 96, 3, 4),
        (TGI1B, 97, 3, 4),
        (TCI1V, 100, 3, 0),
        (TCI1U, 101, 3, 0),
        (TGI2A, 104, 4, 12),
        (TGI2B, 105, 4, 12),
        (TCI2V, 108, 4, 8),
        (TCI2U, 109, 4, 8),
        (TGI3A, 112, 4, 4),
        (TGI3B, 113, 4, 4),
        (TGI3C, 114, 4, 4),
        (TGI3D, 115, 4, 4),
        (TCI3V, 116, 4, 0),
        (TGI4A, 120, 5, 12),
        (TGI4B, 121, 5, 12),
        (TGI4C, 122, 5, 12),
        (TGI4D, 123, 5, 12),
        (TCI4V, 124, 5, 8),
        (ERI0, 128, 5, 4),
        (RXI0, 129, 5, 4),
        (TXI0, 130, 5, 4),
        (TEI0, 131, 5, 4),
        (ERI1, 132, 5, 0),
        (RXI1, 133, 5, 0),
        (TXI1, 134, 5, 0),
        (TEI1, 135, 5, 0),
        (ADI, 136, 6, 12),
        (ADI1, 137, 6, 12),
        (SWDTEND, 140, 6, 8),
        (CMI0, 144, 6, 4),
        (CMI1, 148, 6, 0),
        (ITI, 152, 7, 12),
        (CMI, 153, 7, 12),
        (OEI, 156, 7, 8),
    ],
    0xFFFF_8348,
    8,
    0xFFFF_8358,
    0xFFFF_835A,
    0x01FF,
    [7, 6, 5, 4, 3, 2, 1, 0],
    [IRQ0, IRQ1, IRQ2, IRQ3, IRQ4, IRQ5, IRQ6, IRQ7],
);

/// SH7016 의 IPR·ICR·ISR 주소 (레지스터 주인 표용).
pub const IPR_BASE: u32 = LAYOUT_SH7016.ipr_base;
pub const IPR_COUNT: u32 = LAYOUT_SH7016.ipr_count;
pub const ICR: u32 = LAYOUT_SH7016.icr;
pub const ISR: u32 = LAYOUT_SH7016.isr;

/// 인터럽트 컨트롤러 상태.
#[derive(Clone, Copy, Debug)]
pub struct Intc {
    layout: &'static IntcLayout,
    pub ipr: [u16; 8],
    icr: u16,
    isr: u16,
    nmi_high: bool,
    pin_low: [bool; 8],
    req: [bool; COUNT],
    dma_route: [bool; COUNT],
}

impl Intc {
    /// SH7016 배치.
    pub const fn new() -> Self {
        Self::with_layout(&LAYOUT_SH7016)
    }

    pub const fn with_layout(layout: &'static IntcLayout) -> Self {
        Intc { layout, ipr: [0; 8], icr: 0, isr: 0, nmi_high: true, pin_low: [false; 8], req: [false; COUNT], dma_route: [false; COUNT] }
    }

    /// 원천 `src` 의 요청이 올라 있나.
    pub const fn request(&self, src: usize) -> bool {
        self.req[src]
    }

    pub const fn icr(&self) -> u16 {
        self.icr | if self.nmi_high { 0x8000 } else { 0 }
    }

    pub const fn isr(&self) -> u16 {
        self.isr
    }

    /// 원천 `src` 의 우선순위 수준.
    pub const fn level_of(&self, src: usize) -> u8 {
        let i = self.layout.src[src];
        ((self.ipr[i.ipr as usize] >> i.shift) & 0xF) as u8
    }

    /// 원천의 벡터 (0 = 이 칩에 없음).
    pub const fn vector_of(&self, src: usize) -> u8 {
        self.layout.src[src].vector
    }

    pub const fn layout(&self) -> &'static IntcLayout {
        self.layout
    }

    const fn pin_mask(&self, n: usize) -> u16 {
        let b = self.layout.pin_bit[n];
        if b == NO_PIN {
            0
        } else {
            1 << b
        }
    }
}

impl Default for Intc {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn intc_reset(&mut self) {
        self.intc.ipr = [0; 8];
        self.intc.icr = 0;
        self.intc.isr = 0;
        self.intc.req = [false; COUNT];
        self.intc.dma_route = [false; COUNT];
        self.intc_update();
    }

    // --- 모듈 쪽 ---------------------------------------------------------------

    /// 모듈이 원천 `src` 의 요청을 올리거나 내린다.
    pub(crate) fn set_request(&mut self, src: usize, active: bool) {
        if self.intc.req[src] == active {
            return;
        }
        self.intc.req[src] = active;
        if active && self.intc.dma_route[src] {
            self.raise(PEND_DMA); // DMAC 이 다음 명령 경계에서 처리한다
        }
        self.intc_update();
    }

    /// 원천을 DMAC 으로 돌린다 (돌려 둔 동안 CPU 에 보이지 않는다).
    pub(crate) fn set_dma_route(&mut self, src: usize, on: bool) {
        self.intc.dma_route[src] = on;
        self.intc_update();
    }

    // --- 핀 쪽 -----------------------------------------------------------------

    /// IRQn 핀(`n` = 0..7 중 칩에 있는 것) 수준을 바꾼다. `low` 가 참이면 핀이 낮음(요청).
    pub fn set_irq_pin(&mut self, n: u8, low: bool) {
        let n = n as usize;
        if n >= 8 || self.intc.layout.pin_bit[n] == NO_PIN {
            return;
        }
        let was_low = self.intc.pin_low[n];
        self.intc.pin_low[n] = low;
        let bit = self.intc.pin_mask(n);
        if self.intc.icr & bit != 0 {
            // 모서리 감지: 떨어지는 모서리는 받아들여지거나 지워질 때까지 붙잡힌다.
            if low && !was_low {
                self.intc.isr |= bit;
            }
        } else if low {
            self.intc.isr |= bit;
        } else {
            self.intc.isr &= !bit;
        }
        self.intc.req[self.intc.layout.pin_src[n]] = self.intc.isr & bit != 0;
        self.intc_update();
    }

    /// NMI 핀 수준 (참 = 높음). 설정한 모서리가 오면 NMI 를 걸고 DMAC 을 멈춘다. 걸었으면 참.
    pub fn set_nmi_pin(&mut self, high: bool) -> bool {
        let rising = self.intc.icr & 0x0100 != 0;
        let fire = high != self.intc.nmi_high && high == rising;
        if fire {
            self.request_nmi();
            self.dmac_on_nmi();
        }
        self.intc.nmi_high = high;
        fire
    }

    /// 가장 높은 수준의 요청 (같으면 표의 앞쪽)을 CPU 에 낸다. 막힌(수준 0) 것과 DMAC 으로 돌린 것은 내지 않는다.
    pub(crate) fn intc_update(&mut self) {
        let mut best_level = 0u8;
        let mut best_vector = 0u8;
        let mut best_rank = 0xFFu8;
        let mut best_pin = false;
        for i in 0..COUNT {
            if !self.intc.req[i] || self.intc.dma_route[i] {
                continue;
            }
            let info = self.intc.layout.src[i];
            if info.vector == 0 {
                continue;
            }
            let level = ((self.intc.ipr[info.ipr as usize] >> info.shift) & 0xF) as u8;
            if level > best_level || (level == best_level && level != 0 && info.rank < best_rank) {
                best_level = level;
                best_vector = info.vector;
                best_rank = info.rank;
                best_pin = (64..=71).contains(&info.vector);
            }
        }
        self.cpu_set_irq(best_level, best_vector, best_pin);
    }

    /// CPU 가 벡터 `vector` 를 받아들였다: 모서리로 잡은 IRQ 요청을 거둔다.
    pub(crate) fn irq_acknowledged(&mut self, vector: u8) {
        for n in 0..8 {
            let bit = self.intc.pin_mask(n);
            if bit == 0 || self.intc.layout.src[self.intc.layout.pin_src[n]].vector != vector {
                continue;
            }
            if self.intc.icr & bit != 0 {
                self.intc.isr &= !bit;
                self.intc.req[self.intc.layout.pin_src[n]] = false;
            }
        }
        self.intc_update();
    }

    /// 수준 감지 핀: 요청이 핀을 따른다.
    fn resample_pins(&mut self) {
        for n in 0..8 {
            let bit = self.intc.pin_mask(n);
            if bit == 0 || self.intc.icr & bit != 0 {
                continue;
            }
            if self.intc.pin_low[n] {
                self.intc.isr |= bit;
            } else {
                self.intc.isr &= !bit;
            }
            self.intc.req[self.intc.layout.pin_src[n]] = self.intc.pin_low[n];
        }
    }

    // --- 레지스터 --------------------------------------------------------------

    pub(crate) fn intc_read16(&mut self, addr: u32) -> u16 {
        let l = self.intc.layout;
        if (l.ipr_base..l.ipr_base + l.ipr_count * 2).contains(&addr) {
            return self.intc.ipr[((addr - l.ipr_base) >> 1) as usize];
        }
        if addr == l.icr {
            return self.intc.icr();
        }
        if l.isr != 0 && addr == l.isr {
            return self.intc.isr;
        }
        0
    }

    pub(crate) fn intc_write16(&mut self, addr: u32, value: u16) {
        let l = self.intc.layout;
        if (l.ipr_base..l.ipr_base + l.ipr_count * 2).contains(&addr) {
            self.intc.ipr[((addr - l.ipr_base) >> 1) as usize] = value;
            self.intc_update();
            return;
        }
        if addr == l.icr {
            self.intc.icr = value & l.icr_mask;
            self.resample_pins();
            self.intc_update();
            return;
        }
        if l.isr != 0 && addr == l.isr {
            // 1 로 읽은 깃발에 0 을 쓰면 모서리로 잡은 요청이 내려간다.
            let clear = self.intc.isr & !value;
            for n in 0..8 {
                let bit = self.intc.pin_mask(n);
                if bit != 0 && clear & bit != 0 && self.intc.icr & bit != 0 {
                    self.intc.isr &= !bit;
                    self.intc.req[self.intc.layout.pin_src[n]] = false;
                }
            }
            self.intc_update();
        }
    }

    pub(crate) fn intc_read8(&mut self, addr: u32) -> u8 {
        let w = self.intc_read16(addr & !1);
        if addr & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub(crate) fn intc_write8(&mut self, addr: u32, value: u8) {
        let base = addr & !1;
        let old = self.intc_read16(base);
        let w = if addr & 1 != 0 { (old & 0xFF00) | value as u16 } else { (old & 0x00FF) | ((value as u16) << 8) };
        self.intc_write16(base, w);
    }
}

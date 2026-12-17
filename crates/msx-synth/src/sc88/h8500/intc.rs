// made in Kim.T.W. 수정일 : 2026-12-10
//! 인터럽트 컨트롤러 (원본 `intc.cpp`; H8/510 설명서 5장, DTE 레지스터 6.2.5, H8/570 설명서 5장).
//!
//! 요청 원천은 NMI·IRQ 핀과 온칩 모듈이다. 모듈(또는 IRQ 묶음)마다 IPRA-IPRD 의 3비트 우선 수준(0 = 막힘, 7 = 가장 높음)이 있다.
//! 같은 수준이면 칩 표의 순서(rank)가 정한다. 고른 요청을 `(수준, 벡터)` 로 CPU 에 올리고, CPU 는 마스크보다 높을 때 받아들인다.
//!
//! 칩마다 원천 수·벡터·레지스터 자리가 달라서 `IntcLayout` 표 하나로 H8/510, H8/532, H8/570 을 모두 처리한다.

use super::{ChipModel, H8500};

/// 인터럽트 원천 번호 (모든 칩의 합집합. 칩에 없는 것은 표에서 `ABSENT`).
pub mod irq {
    pub const IRQ0: usize = 0;
    pub const WDT: usize = 1;
    pub const IRQ1: usize = 2;
    pub const IRQ2: usize = 3;
    pub const IRQ3: usize = 4;
    pub const FRT1_ICI: usize = 5;
    pub const FRT1_OCIA: usize = 6;
    pub const FRT1_OCIB: usize = 7;
    pub const FRT1_FOVI: usize = 8;
    pub const FRT2_ICI: usize = 9;
    pub const FRT2_OCIA: usize = 10;
    pub const FRT2_OCIB: usize = 11;
    pub const FRT2_FOVI: usize = 12;
    pub const FRT3_ICI: usize = 13;
    pub const FRT3_OCIA: usize = 14;
    pub const FRT3_OCIB: usize = 15;
    pub const FRT3_FOVI: usize = 16;
    pub const TMR_CMIA: usize = 17;
    pub const TMR_CMIB: usize = 18;
    pub const TMR_OVI: usize = 19;
    pub const SCI1_ERI: usize = 20;
    pub const SCI1_RXI: usize = 21;
    pub const SCI1_TXI: usize = 22;
    pub const SCI2_ERI: usize = 23;
    pub const SCI2_RXI: usize = 24;
    pub const SCI2_TXI: usize = 25;
    pub const ADI: usize = 26;
    pub const PWM_OCF0: usize = 27;
    pub const PWM_OCF1: usize = 28;
    pub const PWM_OCF2: usize = 29;
    /// ISF0..ISF15 (H8/570)
    pub const ISF0: usize = 30;
    pub const COUNT: usize = 46;

    /// ISF 번호 `n` (0..15) 의 원천 번호.
    pub const fn isf(n: usize) -> usize {
        ISF0 + (n & 15)
    }
}

use irq::COUNT;

/// 원천 하나의 고정 설명.
#[derive(Clone, Copy, Debug)]
pub struct IrqSrcInfo {
    /// 예외 벡터 번호 (최소 모드 주소 / 2)
    pub vector: u8,
    /// IPR 레지스터 번호 0..3 (A..D)
    pub ipr: u8,
    /// 수준이 비트 6-4 (참) 인가, 2-0 (거짓) 인가
    pub ipr_high: bool,
    /// 같은 수준 안의 차례 (0 이 먼저). `ABSENT` = 이 칩에 없음
    pub rank: u8,
    /// DTE 레지스터 번호 0..3, DTC 를 못 시작하면 0xFF
    pub dte: u8,
    pub dte_bit: u8,
}

impl IrqSrcInfo {
    pub const ABSENT: u8 = 0xFF;
}

const fn s(vector: u8, ipr: u8, high: bool, rank: u8, dte: u8, bit: u8) -> IrqSrcInfo {
    IrqSrcInfo { vector, ipr, ipr_high: high, rank, dte, dte_bit: bit }
}

const fn s0(vector: u8, ipr: u8, high: bool, rank: u8) -> IrqSrcInfo {
    s(vector, ipr, high, rank, 0xFF, 0)
}

const N: IrqSrcInfo = IrqSrcInfo { vector: 0, ipr: 0, ipr_high: false, rank: IrqSrcInfo::ABSENT, dte: 0xFF, dte_bit: 0 };

/// 한 칩의 인터럽트 컨트롤러 배치. 레지스터 주소 0 = 그 레지스터 없음 (다른 레지스터에서 `set_irq0_enable` 따위로 구동).
#[derive(Clone, Copy, Debug)]
pub struct IntcLayout {
    pub ipr_base: u32,
    pub dte_base: u32,
    pub nmicr: u32,
    pub irqcr: u32,
    pub src: [IrqSrcInfo; COUNT],
}

/// H8/510: 표 5-2 (벡터·IPR 비트), 표 6-3 (DTE 비트). IPRA-D H'FF00-03, DTEA-D H'FF08-0B, NMICR H'FF1C, IRQCR H'FF1D.
pub const H8510_LAYOUT: IntcLayout = IntcLayout {
    ipr_base: 0xFF00,
    dte_base: 0xFF08,
    nmicr: 0xFF1C,
    irqcr: 0xFF1D,
    src: [
        s(0x40 / 2, 0, true, 0, 0, 4),
        s0(0x42 / 2, 0, true, 1),
        s(0x48 / 2, 0, false, 2, 0, 0),
        s(0x4A / 2, 0, false, 3, 0, 1),
        s(0x4C / 2, 0, false, 4, 0, 2),
        s(0x50 / 2, 1, true, 5, 1, 4),
        s(0x52 / 2, 1, true, 6, 1, 5),
        s(0x54 / 2, 1, true, 7, 1, 6),
        s0(0x56 / 2, 1, true, 8),
        s(0x58 / 2, 1, false, 9, 1, 0),
        s(0x5A / 2, 1, false, 10, 1, 1),
        s(0x5C / 2, 1, false, 11, 1, 2),
        s0(0x5E / 2, 1, false, 12),
        N,
        N,
        N,
        N,
        s(0x60 / 2, 2, true, 13, 2, 4),
        s(0x62 / 2, 2, true, 14, 2, 5),
        s0(0x64 / 2, 2, true, 15),
        s0(0x68 / 2, 2, false, 16),
        s(0x6A / 2, 2, false, 17, 2, 1),
        s(0x6C / 2, 2, false, 18, 2, 2),
        s0(0x70 / 2, 3, true, 19),
        s(0x72 / 2, 3, true, 20, 3, 5),
        s(0x74 / 2, 3, true, 21, 3, 6),
        s(0x78 / 2, 3, false, 22, 3, 0),
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
    ],
};

/// H8/532: 표 5-2. IPRA-D H'FFF0-F3, DTEA-D H'FFF4-F7. NMICR·IRQCR 없음 (IRQ0/1 은 P1CR 에서 `set_irq_enable` 로).
pub const H8532_LAYOUT: IntcLayout = IntcLayout {
    ipr_base: 0xFFF0,
    dte_base: 0xFFF4,
    nmicr: 0,
    irqcr: 0,
    src: [
        s0(32, 0, true, 0),
        N,
        s0(33, 0, false, 2),
        N,
        N,
        s0(36, 1, true, 3),
        s0(37, 1, true, 4),
        s0(38, 1, true, 5),
        s0(39, 1, true, 6),
        s0(40, 1, false, 7),
        s0(41, 1, false, 8),
        s0(42, 1, false, 9),
        s0(43, 1, false, 10),
        s0(44, 2, true, 11),
        s0(45, 2, true, 12),
        s0(46, 2, true, 13),
        s0(47, 2, true, 14),
        s0(48, 2, false, 15),
        s0(49, 2, false, 16),
        s0(50, 2, false, 17),
        s0(52, 3, true, 18),
        s0(53, 3, true, 19),
        s0(54, 3, true, 20),
        N,
        N,
        N,
        s0(56, 3, false, 21),
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
    ],
};

/// H8/570: 표 5.2, 5.3. IPRA-D H'FF40-43, DTEA-D H'FF44-47. IRQ0E·NMIEG 는 SYSCR1 에서 들어온다.
pub const H8570_LAYOUT: IntcLayout = IntcLayout {
    ipr_base: 0xFF40,
    dte_base: 0xFF44,
    nmicr: 0,
    irqcr: 0,
    src: [
        s0(0x80 / 4, 0, true, 0),
        s0(0x88 / 4, 0, true, 1),
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        N,
        s0(0xE0 / 4, 3, true, 21),
        s0(0xE4 / 4, 3, true, 22),
        s0(0xE8 / 4, 3, true, 23),
        N,
        N,
        N,
        s0(0xF0 / 4, 3, false, 24),
        s0(0x90 / 4, 0, false, 2),
        s0(0x94 / 4, 0, false, 3),
        s0(0x98 / 4, 0, false, 4),
        s0(0xA0 / 4, 1, false, 5),
        s0(0xA4 / 4, 1, false, 6),
        s0(0xA8 / 4, 1, false, 7),
        s0(0xAC / 4, 1, false, 8),
        s0(0xB0 / 4, 1, true, 9),
        s0(0xB4 / 4, 1, true, 10),
        s0(0xB8 / 4, 1, true, 11),
        s0(0xBC / 4, 1, true, 12),
        s0(0xC0 / 4, 2, false, 13),
        s0(0xC4 / 4, 2, false, 14),
        s0(0xC8 / 4, 2, false, 15),
        s0(0xCC / 4, 2, false, 16),
        s0(0xD0 / 4, 2, true, 17),
        s0(0xD4 / 4, 2, true, 18),
        s0(0xD8 / 4, 2, true, 19),
        s0(0xDC / 4, 2, true, 20),
    ],
};

/// 칩에 맞는 배치.
pub const fn intc_layout_for(model: ChipModel) -> &'static IntcLayout {
    match model {
        ChipModel::H8_510 => &H8510_LAYOUT,
        ChipModel::H8_532 => &H8532_LAYOUT,
        ChipModel::H8_570 => &H8570_LAYOUT,
    }
}

const fn edge_latched(s: usize) -> bool {
    s == irq::IRQ1 || s == irq::IRQ2 || s == irq::IRQ3
}

/// DTC 벡터 표 주소 (최소 모드 바이트 주소). DTC 를 못 시작하는 원천은 0 (표 6-4).
pub const fn dtc_vector_addr(src: usize) -> u32 {
    match src {
        irq::IRQ0 => 0xC0,
        irq::IRQ1 => 0xC8,
        irq::IRQ2 => 0xCA,
        irq::IRQ3 => 0xCC,
        irq::FRT1_ICI => 0xD0,
        irq::FRT1_OCIA => 0xD2,
        irq::FRT1_OCIB => 0xD4,
        irq::FRT2_ICI => 0xD8,
        irq::FRT2_OCIA => 0xDA,
        irq::FRT2_OCIB => 0xDC,
        irq::TMR_CMIA => 0xE0,
        irq::TMR_CMIB => 0xE2,
        irq::SCI1_RXI => 0xEA,
        irq::SCI1_TXI => 0xEC,
        irq::SCI2_RXI => 0xF2,
        irq::SCI2_TXI => 0xF4,
        irq::ADI => 0xF8,
        _ => 0,
    }
}

/// DTC 로 가는 요청을 받는 쪽.
pub const DTC_NONE: u8 = 0;
/// 칩 안의 DTC (H8/510).
pub const DTC_BUILTIN: u8 = 1;
/// 시험용 가짜 DTC: 받은 요청을 기록만 한다.
pub const DTC_FAKE: u8 = 2;

/// 인터럽트 컨트롤러 상태.
#[derive(Clone, Copy, Debug)]
pub struct Intc {
    pub lay: &'static IntcLayout,
    req: [bool; COUNT],
    latched: [bool; COUNT],
    irq_pin_low: [bool; 4],
    nmi_pin_high: bool,
    ipr: [u8; 4],
    dte: [u8; 4],
    nmicr: u8,
    irqcr: u8,
    /// DTE 가 켜진 요청을 누가 받나 (`DTC_*`).
    pub dtc_mode: u8,
    /// `DTC_FAKE` 일 때 받은 요청 수, 마지막 원천, 마지막 벡터.
    pub fake_calls: u32,
    pub fake_last: usize,
    pub fake_vec: u8,
}

impl Intc {
    pub const fn new(model: ChipModel) -> Self {
        Intc {
            lay: intc_layout_for(model),
            req: [false; COUNT],
            latched: [false; COUNT],
            irq_pin_low: [false; 4],
            nmi_pin_high: true,
            ipr: [0; 4],
            dte: [0; 4],
            nmicr: 0xFE,
            irqcr: 0xF0,
            dtc_mode: if matches!(model, ChipModel::H8_510) { DTC_BUILTIN } else { DTC_NONE },
            fake_calls: 0,
            fake_last: COUNT,
            fake_vec: 0,
        }
    }

    /// 모듈 요청 상태.
    pub fn request(&self, src: usize) -> bool {
        self.req[src]
    }

    pub fn present(&self, src: usize) -> bool {
        self.lay.src[src].rank != IrqSrcInfo::ABSENT
    }

    /// 원천 `src` 의 우선 수준 (IPR).
    pub fn level_of(&self, src: usize) -> u8 {
        let i = &self.lay.src[src];
        (self.ipr[i.ipr as usize] >> (if i.ipr_high { 4 } else { 0 })) & 7
    }

    pub fn dtc_enabled(&self, src: usize) -> bool {
        let i = &self.lay.src[src];
        i.dte != 0xFF && (self.dte[i.dte as usize] >> i.dte_bit) & 1 != 0
    }

    pub fn ipr(&self, i: usize) -> u8 {
        self.ipr[i]
    }

    pub fn dte(&self, i: usize) -> u8 {
        self.dte[i]
    }

    pub fn nmicr(&self) -> u8 {
        self.nmicr
    }

    pub fn irqcr(&self) -> u8 {
        self.irqcr
    }

    fn irq_enabled(&self, n: usize) -> bool {
        (self.irqcr >> n) & 1 != 0
    }

    pub(crate) fn reset(&mut self) {
        self.req = [false; COUNT];
        self.latched = [false; COUNT];
        self.ipr = [0; 4];
        self.dte = [0; 4];
        self.nmicr = 0xFE;
        self.irqcr = 0xF0;
    }

    /// NMI 모서리 선택을 다른 레지스터에서 정한다 (H8/570 의 SYSCR1).
    pub fn set_nmi_edge(&mut self, rising: bool) {
        self.nmicr = 0xFE | rising as u8;
    }

    /// 레지스터 읽기 (주소는 16비트 절대 주소).
    pub(crate) fn read8(&self, addr: u32) -> u8 {
        let l = self.lay;
        if addr >= l.ipr_base && addr < l.ipr_base + 4 {
            return self.ipr[(addr - l.ipr_base) as usize];
        }
        if addr >= l.dte_base && addr < l.dte_base + 4 {
            return self.dte[(addr - l.dte_base) as usize];
        }
        if l.nmicr != 0 && addr == l.nmicr {
            return self.nmicr;
        }
        if l.irqcr != 0 && addr == l.irqcr {
            return self.irqcr;
        }
        0xFF
    }
}

impl H8500 {
    /// 가장 높은 요청을 CPU 에 올린다. 수준이 같으면 표의 rank 가 정한다.
    pub(crate) fn intc_update(&mut self) {
        let mut best_level = 0u8;
        let mut best_rank = 0xFFu8;
        let mut best: i32 = -1;
        for s in 0..COUNT {
            if !self.intc.req[s] && !self.intc.latched[s] {
                continue;
            }
            let info = self.intc.lay.src[s];
            if info.rank == IrqSrcInfo::ABSENT {
                continue;
            }
            // DTC 로 가는 모듈 요청은 넘기고 CPU 와 다투지 않는다 (DTC 가 모듈 깃발을 지운다). 횟수가 다 된 래치는 늘 CPU 로 간다.
            if self.intc.req[s] && !self.intc.latched[s] && self.intc.dtc_enabled(s) && self.dtc_request(s, info.vector) {
                continue;
            }
            let lvl = self.intc.level_of(s);
            if lvl > best_level || (lvl == best_level && best >= 0 && info.rank < best_rank) {
                best_level = lvl;
                best_rank = info.rank;
                best = s as i32;
            }
        }
        if best < 0 || best_level == 0 {
            self.cpu_set_irq(0, 0);
            return;
        }
        let v = self.intc.lay.src[best as usize].vector;
        self.cpu_set_irq(best_level, v);
    }

    /// DTC 가 횟수를 다 채웠을 때: DTE 비트·모듈 깃발과 상관없이 CPU 인터럽트 하나를 건다 (받아들이면 지워진다).
    pub fn raise_cpu_interrupt(&mut self, src: usize) {
        self.intc.latched[src] = true;
        self.intc_update();
    }

    /// 모듈이 수준 감지 요청을 올리거나 내린다 (깃발 AND 허용).
    pub fn set_request(&mut self, src: usize, active: bool) {
        if self.intc.req[src] == active {
            return;
        }
        self.intc.req[src] = active;
        self.intc_update();
    }

    /// IRQn 핀 수준 (참 = 낮음 = 요청). n = 0..3.
    pub fn set_irq_pin(&mut self, n: u8, low: bool) {
        let n = n as usize;
        if n > 3 {
            return;
        }
        let was_low = self.intc.irq_pin_low[n];
        self.intc.irq_pin_low[n] = low;
        if !self.intc.irq_enabled(n) {
            return;
        }
        if n == 0 {
            self.set_request(irq::IRQ0, low);
        } else if low && !was_low {
            self.set_request(irq::IRQ1 + n - 1, true);
        }
    }

    pub fn set_irq0_enable(&mut self, on: bool) {
        self.set_irq_enable(0, on);
    }

    /// 칩이 IRQ 허용을 다른 레지스터에 두는 경우 (H8/532 의 P1CR, H8/570 의 SYSCR1).
    pub fn set_irq_enable(&mut self, n: u8, on: bool) {
        let n = n as usize;
        if n > 3 {
            return;
        }
        self.intc.irqcr = (self.intc.irqcr & !(1 << n)) | ((on as u8) << n);
        if n == 0 {
            let low = self.intc.irq_pin_low[0];
            self.set_request(irq::IRQ0, on && low);
        } else if !on {
            self.set_request(irq::IRQ1 + n - 1, false);
        }
    }

    /// NMI 핀 수준 (참 = 높음). 고른 모서리에서 NMI 를 건다.
    pub fn set_nmi_pin(&mut self, high: bool) {
        let was_high = self.intc.nmi_pin_high;
        self.intc.nmi_pin_high = high;
        let rising_selected = self.intc.nmicr & 1 != 0;
        let edge = if rising_selected { high && !was_high } else { !high && was_high };
        if edge {
            self.request_nmi();
        }
    }

    pub(crate) fn intc_write8(&mut self, addr: u32, value: u8) {
        let l = self.intc.lay;
        if addr >= l.ipr_base && addr < l.ipr_base + 4 {
            // 설명서: 새 수준은 쓴 명령 뒤 2상태에 듣지만 여기서는 바로 적용한다.
            self.intc.ipr[(addr - l.ipr_base) as usize] = value & 0x77;
            self.intc_update();
        } else if addr >= l.dte_base && addr < l.dte_base + 4 {
            self.intc.dte[(addr - l.dte_base) as usize] = value;
            self.intc_update();
        } else if l.nmicr != 0 && addr == l.nmicr {
            self.intc.nmicr = 0xFE | (value & 1);
        } else if l.irqcr != 0 && addr == l.irqcr {
            self.intc.irqcr = 0xF0 | (value & 0x0F);
            let on0 = self.intc.irq_enabled(0) && self.intc.irq_pin_low[0];
            self.set_request(irq::IRQ0, on0);
            for n in 1..=3usize {
                if !self.intc.irq_enabled(n) {
                    self.set_request(irq::IRQ1 + n - 1, false);
                }
            }
        }
    }

    /// CPU 가 인터럽트 예외를 시작했다: 모서리 래치 요청을 내리고 다음 요청을 올린다.
    pub(crate) fn irq_acknowledged(&mut self, vector: u8) {
        for s in 0..COUNT {
            let info = self.intc.lay.src[s];
            if info.rank == IrqSrcInfo::ABSENT || info.vector != vector {
                continue;
            }
            // 벡터를 나눠 쓰는 원천이 있다 (H8/510 의 감시 타이머는 IRQ0 에 탄다): 실제로 요청한 쪽만 지운다.
            if !self.intc.req[s] && !self.intc.latched[s] {
                continue;
            }
            if edge_latched(s) {
                self.intc.req[s] = false;
            }
            self.intc.latched[s] = false;
            break;
        }
        self.intc_update();
    }

    /// 시험용: DTC 대신 가짜 받는 쪽을 쓴다 (켜면 요청을 기록만 한다, 끄면 칩 안의 DTC).
    pub fn set_fake_dtc(&mut self, on: bool) {
        self.intc.dtc_mode = if on {
            DTC_FAKE
        } else if matches!(self.cfg.model, ChipModel::H8_510) {
            DTC_BUILTIN
        } else {
            DTC_NONE
        };
    }
}

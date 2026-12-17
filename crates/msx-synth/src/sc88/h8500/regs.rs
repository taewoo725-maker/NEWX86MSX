// made in Kim.T.W. 수정일 : 2026-12-10
//! 온칩 레지스터 영역: 칩마다 다른 배치, 바이트마다 주인(주변장치)을 적어 둔 표, 읽기·쓰기 길 안내, 칩 리셋 (원본 `machine.hpp`, `common/iomux.hpp`).
//!
//! 주변장치가 맡지 않은 바이트는 [`Host::reg_read8`] / [`Host::reg_write8`] 로 보드에 넘긴다 (보드가 레지스터 영역 뒤쪽을 RAM 으로 쓰는 경우).
//! 워드 접근은 두 바이트 접근으로 갈라진다 (16비트 레지스터의 TEMP 래치 규칙을 지키려고). 단 감시 타이머는 워드 쓰기를 통째로 받는다.

use super::intc::{intc_layout_for, irq};
use super::{ChipModel, Host, H8500};

/// 레지스터 영역 크기의 위쪽 한계 (H8/510 의 H'180 바이트).
pub const OWNER_SIZE: usize = 0x180;

/// 칩마다 다른 주변장치 위치.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub model: ChipModel,
    pub regbase: u32,
    pub frt_base: [u32; 3],
    pub tmr_base: u32,
    pub wdt_tcsr: u32,
    pub wdt_rst: u32,
    pub sci_base: [u32; 2],
    pub adc_base: u32,
    pub ports_base: u32,
    pub pwm570_base: u32,
}

/// 칩에 맞는 배치.
pub const fn layout(model: ChipModel) -> Layout {
    match model {
        // H8/510: FRT H'FEA0/FEB0, 8비트 타이머 H'FEC0, WDT H'FF10 (RSTCSR H'FF1E), SCI H'FEC8/FED0, A/D H'FE90, 포트 H'FE80.
        ChipModel::H8_510 => Layout {
            model,
            regbase: 0xFE80,
            frt_base: [0xFEA0, 0xFEB0, 0xFFB0],
            tmr_base: 0xFEC0,
            wdt_tcsr: 0xFF10,
            wdt_rst: 0xFF1E,
            sci_base: [0xFEC8, 0xFED0],
            adc_base: 0xFE90,
            ports_base: 0xFE80,
            pwm570_base: 0xFEA0,
        },
        // H8/532: FRT H'FF90/A0/B0, 8비트 타이머 H'FFD0, WDT H'FFEC (RSTCSR 없음), SCI H'FFD8, A/D H'FFE0, 포트 H'FF80.
        ChipModel::H8_532 => Layout {
            model,
            regbase: 0xFF80,
            frt_base: [0xFF90, 0xFFA0, 0xFFB0],
            tmr_base: 0xFFD0,
            wdt_tcsr: 0xFFEC,
            wdt_rst: 0,
            sci_base: [0xFFD8, 0xFED0],
            adc_base: 0xFFE0,
            ports_base: 0xFF80,
            pwm570_base: 0xFEA0,
        },
        // H8/570: WDT H'FE8A (RSTCSR H'FF4E), SCI H'FE98, A/D H'FE80, PWM H'FEA0. FRT·8비트 타이머는 없다.
        ChipModel::H8_570 => Layout {
            model,
            regbase: 0xFE80,
            frt_base: [0xFEA0, 0xFEB0, 0xFFB0],
            tmr_base: 0xFEC0,
            wdt_tcsr: 0xFE8A,
            wdt_rst: 0xFF4E,
            sci_base: [0xFE98, 0xFED0],
            adc_base: 0xFE80,
            ports_base: 0xFE80,
            pwm570_base: 0xFEA0,
        },
    }
}

// 주인 번호.
pub(crate) const OW_NONE: u8 = 0;
pub(crate) const OW_INTC: u8 = 1;
pub(crate) const OW_FRT0: u8 = 2; // 2, 3, 4
pub(crate) const OW_TMR: u8 = 5;
pub(crate) const OW_WDT: u8 = 6;
pub(crate) const OW_SCI0: u8 = 7; // 7, 8
pub(crate) const OW_ADC: u8 = 9;
pub(crate) const OW_PORTS: u8 = 10;
pub(crate) const OW_SYS510: u8 = 11;
pub(crate) const OW_PWM570: u8 = 12;
pub(crate) const OW_ISP: u8 = 13;
pub(crate) const OW_PORTS570: u8 = 14;
pub(crate) const OW_SYS570: u8 = 15;
pub(crate) const OW_PWM532: u8 = 16;
pub(crate) const OW_SYS532: u8 = 17;

const fn assign(t: &mut [u8; OWNER_SIZE], regbase: u32, addr: u32, len: u32, id: u8) {
    if addr == 0 {
        return;
    }
    let mut a = addr;
    while a < addr + len {
        if a >= regbase && ((a - regbase) as usize) < OWNER_SIZE {
            t[(a - regbase) as usize] = id;
        }
        a += 1;
    }
}

/// 바이트마다 주인을 적은 표를 만든다.
pub(crate) const fn build_owners(model: ChipModel, lay: &Layout) -> [u8; OWNER_SIZE] {
    let mut t = [OW_NONE; OWNER_SIZE];
    let rb = lay.regbase;
    let il = intc_layout_for(model);
    assign(&mut t, rb, il.ipr_base, 4, OW_INTC);
    assign(&mut t, rb, il.dte_base, 4, OW_INTC);
    assign(&mut t, rb, il.nmicr, 1, OW_INTC);
    assign(&mut t, rb, il.irqcr, 1, OW_INTC);
    match model {
        ChipModel::H8_510 => {
            assign(&mut t, rb, lay.frt_base[0], 10, OW_FRT0);
            assign(&mut t, rb, lay.frt_base[1], 10, OW_FRT0 + 1);
            assign(&mut t, rb, lay.tmr_base, 5, OW_TMR);
            assign(&mut t, rb, lay.wdt_tcsr, 2, OW_WDT);
            assign(&mut t, rb, lay.wdt_rst, 2, OW_WDT);
            assign(&mut t, rb, lay.sci_base[0], 6, OW_SCI0);
            assign(&mut t, rb, lay.sci_base[1], 6, OW_SCI0 + 1);
            assign(&mut t, rb, lay.adc_base, 10, OW_ADC);
            assign(&mut t, rb, lay.ports_base, 16, OW_PORTS);
            assign(&mut t, rb, 0xFED8, 1, OW_SYS510);
            assign(&mut t, rb, 0xFF14, 1, OW_SYS510);
            assign(&mut t, rb, 0xFF16, 2, OW_SYS510);
            assign(&mut t, rb, 0xFF19, 3, OW_SYS510);
        }
        ChipModel::H8_532 => {
            assign(&mut t, rb, 0xFFFE, 2, OW_PORTS);
            assign(&mut t, rb, lay.frt_base[0], 10, OW_FRT0);
            assign(&mut t, rb, lay.frt_base[1], 10, OW_FRT0 + 1);
            assign(&mut t, rb, lay.frt_base[2], 10, OW_FRT0 + 2);
            assign(&mut t, rb, lay.tmr_base, 5, OW_TMR);
            assign(&mut t, rb, lay.wdt_tcsr, 2, OW_WDT);
            assign(&mut t, rb, lay.sci_base[0], 6, OW_SCI0);
            assign(&mut t, rb, lay.adc_base, 10, OW_ADC);
            assign(&mut t, rb, lay.ports_base, 16, OW_PORTS);
            assign(&mut t, rb, 0xFFC0, 12, OW_PWM532);
            assign(&mut t, rb, 0xFFF8, 5, OW_SYS532);
        }
        ChipModel::H8_570 => {
            assign(&mut t, rb, lay.sci_base[0], 6, OW_SCI0);
            assign(&mut t, rb, lay.adc_base, 10, OW_ADC);
            assign(&mut t, rb, lay.wdt_tcsr, 2, OW_WDT);
            assign(&mut t, rb, lay.wdt_rst, 2, OW_WDT);
            assign(&mut t, rb, lay.pwm570_base, 14, OW_PWM570);
            assign(&mut t, rb, 0xFEB0, 16, OW_ISP);
            assign(&mut t, rb, 0xFF18, 2, OW_ISP);
            assign(&mut t, rb, 0xFF28, 2, OW_ISP);
            assign(&mut t, rb, 0xFE8C, 12, OW_PORTS570);
            assign(&mut t, rb, 0xFF2C, 12, OW_PORTS570);
            assign(&mut t, rb, 0xFF23, 3, OW_SYS570);
            assign(&mut t, rb, 0xFF48, 5, OW_SYS570);
        }
    }
    t
}

impl H8500 {
    #[inline]
    pub(crate) fn owner_of(&self, a16: u32) -> u8 {
        let off = a16.wrapping_sub(self.cfg.regfield_base) as usize;
        if off < OWNER_SIZE {
            self.owners[off]
        } else {
            OW_NONE
        }
    }

    /// 레지스터 영역 바이트 읽기 (주소의 아래 16비트로 본다).
    pub(crate) fn reg_read8(&mut self, host: &mut dyn Host, a: u32) -> u8 {
        let a = a & 0xFFFF;
        match self.owner_of(a) {
            OW_INTC => self.intc.read8(a),
            OW_FRT0 => self.frt_read8(0, a),
            3 => self.frt_read8(1, a),
            4 => self.frt_read8(2, a),
            OW_TMR => self.tmr_read8(a),
            OW_WDT => self.wdt_read8(host, a),
            OW_SCI0 => self.sci_read8(host, 0, a),
            8 => self.sci_read8(host, 1, a),
            OW_ADC => self.adc_read8(host, a),
            OW_PORTS => self.ports_read8(host, a),
            OW_SYS510 => self.sys510.read8(a),
            OW_PWM570 => self.pwm_read8(host, a),
            OW_ISP => self.isp_read8(a),
            OW_PORTS570 => self.ports570.read8(a),
            OW_SYS570 => self.sys570.read8(a),
            OW_PWM532 => self.pwm532.read8(a),
            OW_SYS532 => self.sys532.read8(a),
            _ => host.reg_read8(a as u16),
        }
    }

    pub(crate) fn reg_write8(&mut self, host: &mut dyn Host, a: u32, v: u8) {
        let a = a & 0xFFFF;
        match self.owner_of(a) {
            OW_INTC => self.intc_write8(a, v),
            OW_FRT0 => self.frt_write8(0, a, v),
            3 => self.frt_write8(1, a, v),
            4 => self.frt_write8(2, a, v),
            OW_TMR => self.tmr_write8(a, v),
            OW_WDT => {} // 감시 타이머는 바이트 쓰기를 받지 않는다
            OW_SCI0 => self.sci_write8(host, 0, a, v),
            8 => self.sci_write8(host, 1, a, v),
            OW_ADC => self.adc_write8(host, a, v),
            OW_PORTS => self.ports_write8(host, a, v),
            OW_SYS510 => self.sys510.write8(a, v),
            OW_PWM570 => self.pwm_write8(host, a, v),
            OW_ISP => self.isp_write8(host, a, v),
            OW_PORTS570 => self.ports570_write8(host, a, v),
            OW_SYS570 => self.sys570_write8(a, v),
            OW_PWM532 => self.pwm532.write8(a, v),
            OW_SYS532 => self.sys532_write8(a, v),
            _ => host.reg_write8(a as u16, v),
        }
    }

    pub(crate) fn reg_read16(&mut self, host: &mut dyn Host, a: u32) -> u16 {
        let hi = self.reg_read8(host, a) as u16;
        let lo = self.reg_read8(host, a.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    pub(crate) fn reg_write16(&mut self, host: &mut dyn Host, a: u32, v: u16) {
        let a16 = a & 0xFFFF;
        let o = self.owner_of(a16);
        if o == OW_WDT && self.owner_of(a16 + 1) == OW_WDT {
            self.wdt_write16(host, a16, v);
        } else if o == OW_PWM570 && self.owner_of(a16 + 1) == OW_PWM570 {
            self.pwm_write16(host, a16, v);
        } else {
            self.reg_write8(host, a, (v >> 8) as u8);
            self.reg_write8(host, a.wrapping_add(1), v as u8);
        }
    }

    /// 칩 전체 리셋. `by_watchdog` 는 감시 타이머가 낸 내부 리셋 (RSTCSR 의 WRST/RSTOE 를 지킨다).
    pub(crate) fn machine_reset(&mut self, host: &mut dyn Host, by_watchdog: bool) {
        self.count_reset();
        self.intc.reset();
        self.intc_update();
        for i in 0..3 {
            self.frt_reset(i);
        }
        self.tmr_reset();
        self.wdt_reset(by_watchdog);
        self.sci_reset(0);
        self.sci_reset(1);
        self.adc_reset();
        self.ports.reset();
        self.sys510.reset();
        self.dtc_reset();
        match self.cfg.model {
            ChipModel::H8_532 => {
                self.pwm532.reset();
                self.sys532_reset();
            }
            ChipModel::H8_570 => {
                self.pwm_reset();
                self.isp_reset_regs();
                self.ports570.reset();
                self.sys570_reset();
            }
            ChipModel::H8_510 => {}
        }
        self.cpu_reset(host);
    }

    /// 외부 리셋 (RES 핀): 칩 전체를 처음 상태로 돌리고 벡터 0 에서 PC 를 읽는다.
    pub fn reset(&mut self, host: &mut dyn Host) {
        self.machine_reset(host, false);
    }
}

// 안 쓰는 이름 경고 방지용 참조.
const _: usize = irq::COUNT;

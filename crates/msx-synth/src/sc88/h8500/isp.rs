// made in Kim.T.W. 수정일 : 2026-12-10
//! H8/570 의 ISP(지능형 보조 프로세서) 쪽 CPU 레지스터 (원본 `isp_regs.cpp`; 설명서 부록 B).
//!
//! ISP 의 프로그램은 흉내 내지 않는다. 그 일은 보드가 맡고, 이 장치는 양쪽이 공유하는 약속만 담는다.
//!   H'FEB0/1 ISFH/ISFL  인터럽트 상태 깃발 (끈적임; ISP 가 세우고 CPU 가 0 을 써서 지운다). CPU 에는 ISF & IEF 로 간다 (ISF0-15 -> irq::isf(n)).
//!   H'FEB2-4 IOF2/1/0   입출력 깃발 (읽기 전용 핀 영상)    H'FEB5 EGF  모서리 감지 깃발
//!   H'FEB6/7 ICFH/ICFL  연결 깃발 (CPU 와 ISP 의 약속 비트)  H'FEB8/9 IEFH/IEFL  인터럽트 허용 깃발
//!   H'FEBA/B IOIEH/IOIEL  H'FEBC/D CLEH/CLEL (ICF 읽으면 지움 허용)  H'FEBF EVER
//!   H'FF18 IPR (ISP 메모리 접근 페이지)  H'FF19 ICSR (IRST: 리셋 붙잡기)  H'FF28/9 FEDGE/REDGE
//! DR0-DR31 (H'FEC0-H'FEFF) 은 ISP 모델 몫이다.

use super::intc::irq;
use super::{Host, H8500};

const FLAG_BASE: u32 = 0xFEB0;
const IPR: u32 = 0xFF18;
const ICSR: u32 = 0xFF19;
const FEDGE: u32 = 0xFF28;
const REDGE: u32 = 0xFF29;

/// ISP 레지스터.
#[derive(Clone, Copy, Debug)]
pub struct IspRegs {
    isf: u16,
    iof: u16,
    icf: u16,
    ief: u16,
    ioie: u16,
    cle: u16,
    iof0: u8,
    egf: u8,
    ever: u8,
    ipr: u8,
    icsr: u8,
    fedge: u8,
    redge: u8,
}

impl IspRegs {
    pub const fn new() -> Self {
        IspRegs { isf: 0, iof: 0, icf: 0, ief: 0, ioie: 0, cle: 0, iof0: 0, egf: 0, ever: 0, ipr: 0, icsr: 0x20, fedge: 0, redge: 0 }
    }

    pub const fn isf_pending(&self, n: usize) -> bool {
        (self.isf >> (n & 15)) & 1 != 0
    }
    pub const fn icf(&self, n: usize) -> bool {
        (self.icf >> (n & 15)) & 1 != 0
    }
    pub const fn isp_reset_held(&self) -> bool {
        self.icsr & 0x20 != 0
    }
    pub const fn ipr(&self) -> u8 {
        self.ipr
    }
    pub const fn isf(&self) -> u16 {
        self.isf
    }
    pub const fn ief(&self) -> u16 {
        self.ief
    }

    /// ISP 쪽: 연결 깃발 `n` (0..15)을 세우거나 내린다.
    pub fn set_icf(&mut self, n: usize, level: bool) {
        let n = n & 15;
        if level {
            self.icf |= 1 << n;
        } else {
            self.icf &= !(1 << n);
        }
    }
}

impl H8500 {
    fn isp_update_delivery(&mut self) {
        let deliver = self.isp.isf & self.isp.ief;
        for n in 0..16usize {
            self.set_request(irq::isf(n), (deliver >> n) & 1 != 0);
        }
    }

    /// ISP 쪽: 인터럽트 상태 깃발 `n` 을 세우거나 내린다.
    pub fn isp_raise_isf(&mut self, n: usize, level: bool) {
        let n = n & 15;
        if level {
            self.isp.isf |= 1 << n;
        } else {
            self.isp.isf &= !(1 << n);
        }
        self.isp_update_delivery();
    }

    pub(crate) fn isp_reset_regs(&mut self) {
        self.isp = IspRegs::new();
        self.isp_update_delivery();
    }

    pub(crate) fn isp_read8(&mut self, addr: u32) -> u8 {
        let i = &mut self.isp;
        match addr {
            a if a == FLAG_BASE => (i.isf >> 8) as u8,
            a if a == FLAG_BASE + 1 => i.isf as u8,
            a if a == FLAG_BASE + 2 => (i.iof >> 8) as u8,
            a if a == FLAG_BASE + 3 => i.iof as u8,
            a if a == FLAG_BASE + 4 => i.iof0,
            a if a == FLAG_BASE + 5 => i.egf,
            a if a == FLAG_BASE + 6 => {
                let v = (i.icf >> 8) as u8;
                i.icf &= !((i.cle >> 8) << 8); // CLEH: 읽으면 지움
                v
            }
            a if a == FLAG_BASE + 7 => {
                let v = i.icf as u8;
                i.icf &= !(i.cle & 0xFF);
                v
            }
            a if a == FLAG_BASE + 8 => (i.ief >> 8) as u8,
            a if a == FLAG_BASE + 9 => i.ief as u8,
            a if a == FLAG_BASE + 0xA => (i.ioie >> 8) as u8,
            a if a == FLAG_BASE + 0xB => i.ioie as u8,
            a if a == FLAG_BASE + 0xC => (i.cle >> 8) as u8,
            a if a == FLAG_BASE + 0xD => i.cle as u8,
            a if a == FLAG_BASE + 0xF => i.ever,
            IPR => i.ipr,
            ICSR => i.icsr,
            FEDGE => i.fedge,
            REDGE => i.redge,
            _ => 0xFF,
        }
    }

    pub(crate) fn isp_write8(&mut self, host: &mut dyn Host, addr: u32, v: u8) {
        match addr {
            a if a == FLAG_BASE || a == FLAG_BASE + 1 => {
                // 핸들러는 자기 비트를 0 으로 되써서 확인한다. 펌웨어는 일부러 1 을 써서 ISF 를 걸기도 하므로 쓴 값을 그대로 받는다.
                let shift = if a == FLAG_BASE { 8 } else { 0 };
                let prev = self.isp.isf;
                self.isp.isf = (self.isp.isf & !(0xFFu16 << shift)) | ((v as u16) << shift);
                self.isp_update_delivery();
                let cleared = prev & !self.isp.isf;
                for n in 0..16 {
                    if (cleared >> n) & 1 != 0 {
                        host.isp_isf_clear(n as u8);
                    }
                }
                self.apply_pins(host);
            }
            a if a == FLAG_BASE + 6 => self.isp.icf = (self.isp.icf & 0x00FF) | ((v as u16) << 8),
            a if a == FLAG_BASE + 7 => self.isp.icf = (self.isp.icf & 0xFF00) | v as u16,
            a if a == FLAG_BASE + 8 => {
                self.isp.ief = (self.isp.ief & 0x00FF) | ((v as u16) << 8);
                self.isp_update_delivery();
            }
            a if a == FLAG_BASE + 9 => {
                self.isp.ief = (self.isp.ief & 0xFF00) | v as u16;
                self.isp_update_delivery();
            }
            a if a == FLAG_BASE + 0xA => self.isp.ioie = (self.isp.ioie & 0x00FF) | ((v as u16) << 8),
            a if a == FLAG_BASE + 0xB => self.isp.ioie = (self.isp.ioie & 0xFF00) | v as u16,
            a if a == FLAG_BASE + 0xC => self.isp.cle = (self.isp.cle & 0x00FF) | ((v as u16) << 8),
            a if a == FLAG_BASE + 0xD => self.isp.cle = (self.isp.cle & 0xFF00) | v as u16,
            a if a == FLAG_BASE + 0xF => self.isp.ever = v & 0x07,
            IPR => self.isp.ipr = v,
            ICSR => {
                let was = self.isp.isp_reset_held();
                self.isp.icsr = v & 0x3F;
                let now = self.isp.isp_reset_held();
                if was != now {
                    host.isp_reset(now);
                    self.apply_pins(host);
                }
            }
            FEDGE => self.isp.fedge = v,
            REDGE => self.isp.redge = v,
            _ => {}
        }
    }
}

impl Default for IspRegs {
    fn default() -> Self {
        Self::new()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! 데이터 전송 컨트롤러 (원본 `dtc.cpp`; H8/510 설명서 6장).
//!
//! DTE 비트가 켜진 인터럽트는 CPU 대신 DTC 를 시작한다. DTC 는 DTC 벡터표(최소 모드 H'C0-H'F9, 최대 모드 H'180-H'1F3, 0 페이지)에서
//! 레지스터 정보표 주소를 읽고, 네 워드를 쓴다.
//!   DTMR (TA+0)  Sz(15) SI(14) DI(13): 워드/바이트 전송, 원본·목적지 증가
//!   DTSR (TA+2)  원본 주소 (0 페이지)     DTDR (TA+4) 목적지 주소 (0 페이지)     DTCR (TA+6) 남은 횟수 (0 = 65536)
//! 바이트 또는 워드 하나를 옮기고, 올린 주소와 줄인 횟수를 되쓰고, 요청한 모듈의 깃발을 지우고,
//! 횟수가 0 이 되면 원천 자신의 벡터로 CPU 인터럽트를 건다. 전송 동안 CPU 는 멈춘다:
//! 26 + 2*SI + 2*DI + Ms + Md 상태 (표 6-5. Ms/Md 는 16비트 2상태 메모리면 2, 8비트 3상태 영역·레지스터 영역이면 바이트 3, 워드 6).
//! 요청은 인터럽트 컨트롤러에서 줄을 서고 다음 명령 경계에서 처리된다 (전송은 명령 중간에 끼지 않는다).

use super::intc::{dtc_vector_addr, irq, DTC_BUILTIN, DTC_FAKE};
use super::timing::BusClass;
use super::{Host, H8500};

/// DTC 상태.
#[derive(Clone, Copy, Debug)]
pub struct Dtc {
    pending: u64,
    vector: [u8; irq::COUNT],
    transfers: u64,
}

impl Dtc {
    pub const fn new() -> Self {
        Dtc { pending: 0, vector: [0; irq::COUNT], transfers: 0 }
    }
}

impl H8500 {
    /// 지금까지 한 전송 수.
    pub fn dtc_transfers(&self) -> u64 {
        self.dtc.transfers
    }

    /// DTC 가 기다리는 요청이 있나.
    pub fn dtc_pending(&self) -> bool {
        self.dtc.pending != 0
    }

    /// DTE 가 켜진 요청. DTC 가 받으면 참.
    pub(crate) fn dtc_request(&mut self, src: usize, vector: u8) -> bool {
        match self.intc.dtc_mode {
            DTC_BUILTIN => {
                if dtc_vector_addr(src) == 0 {
                    return false;
                }
                self.dtc.pending |= 1u64 << src;
                self.request_break(); // 다음 명령 경계에서 전송한다
                self.dtc.vector[src] = vector;
                true
            }
            DTC_FAKE => {
                self.intc.fake_calls += 1;
                self.intc.fake_last = src;
                self.intc.fake_vec = vector;
                true
            }
            _ => false,
        }
    }

    fn dtc_access_states(&self, addr: u32, word: bool) -> u32 {
        match self.bus_class(addr) {
            BusClass::W16S2 => 2,
            BusClass::W16S3 => 3,
            BusClass::W8S2 => {
                if word {
                    4
                } else {
                    2
                }
            }
            BusClass::W8S3 => {
                if word {
                    6
                } else {
                    3
                }
            }
        }
    }

    /// 줄 선 전송을 모두 한다. 명령 경계에서 부른다.
    pub fn dtc_service(&mut self, host: &mut dyn Host) {
        while self.dtc.pending != 0 {
            // IrqSrc 순서 = 표 5-2 우선 순서.
            let s = self.dtc.pending.trailing_zeros() as usize;
            self.dtc.pending &= !(1u64 << s);
            let v = self.dtc.vector[s];
            self.dtc_transfer(host, s, v);
        }
    }

    fn dtc_transfer(&mut self, host: &mut dyn Host, src: usize, vector: u8) {
        let max = self.cpu.max_mode;
        let va = dtc_vector_addr(src);
        let ta = self.bus_read16(host, if max { va * 2 + 2 } else { va }) as u32;
        let a2 = |o: u32| (ta.wrapping_add(o)) & 0xFFFF;
        let dtmr = self.bus_read16(host, ta);
        let mut dtsr = self.bus_read16(host, a2(2));
        let mut dtdr = self.bus_read16(host, a2(4));
        let mut dtcr = self.bus_read16(host, a2(6));
        let word = dtmr & 0x8000 != 0;
        let si = dtmr & 0x4000 != 0;
        let di = dtmr & 0x2000 != 0;
        let data: u16;
        if word {
            data = self.bus_read16(host, dtsr as u32);
            self.bus_write16(host, dtdr as u32, data);
        } else {
            data = self.bus_read8(host, dtsr as u32) as u16;
            self.bus_write8(host, dtdr as u32, data as u8);
        }
        let mut states = 26 + self.dtc_access_states(dtsr as u32, word) + self.dtc_access_states(dtdr as u32, word);
        if si {
            dtsr = dtsr.wrapping_add(if word { 2 } else { 1 });
            self.bus_write16(host, a2(2), dtsr);
            states += 2;
        }
        if di {
            dtdr = dtdr.wrapping_add(if word { 2 } else { 1 });
            self.bus_write16(host, a2(4), dtdr);
            states += 2;
        }
        dtcr = dtcr.wrapping_sub(1);
        self.bus_write16(host, a2(6), dtcr);
        self.stall(states as u64);
        self.dtc.transfers += 1;
        // 요청이 지워진다: 온칩 원천은 모듈 깃발, IRQ1-IRQ3 은 래치된 핀 요청.
        self.dtc_clear(host, src, data);
        if src == irq::IRQ1 || src == irq::IRQ2 || src == irq::IRQ3 {
            self.irq_acknowledged(vector);
        }
        if dtcr == 0 {
            self.raise_cpu_interrupt(src);
        }
    }

    /// DTC 가 처리한 원천의 모듈 깃발을 지운다. `data` 는 옮긴 값 (SCI TXI 는 TDR 에 쓸 바이트).
    fn dtc_clear(&mut self, host: &mut dyn Host, src: usize, data: u16) {
        match src {
            irq::FRT1_ICI | irq::FRT1_OCIA | irq::FRT1_OCIB => self.frt_dtc_clear(0, src),
            irq::FRT2_ICI | irq::FRT2_OCIA | irq::FRT2_OCIB => self.frt_dtc_clear(1, src),
            irq::TMR_CMIA | irq::TMR_CMIB => self.tmr_dtc_clear(src),
            irq::SCI1_RXI => {
                self.sci_dtc_read_rdr(0);
            }
            irq::SCI2_RXI => {
                self.sci_dtc_read_rdr(1);
            }
            irq::SCI1_TXI => self.sci_dtc_wrote_tdr(host, 0, data as u8),
            irq::SCI2_TXI => self.sci_dtc_wrote_tdr(host, 1, data as u8),
            irq::ADI => self.adc_dtc_clear(host),
            _ => {}
        }
    }

    pub(crate) fn dtc_reset(&mut self) {
        self.dtc.pending = 0;
    }
}

impl Default for Dtc {
    fn default() -> Self {
        Self::new()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-13
//! SH7034 직접 메모리 접근 컨트롤러, 채널 4개 — gearmulator (GPL-3.0) `source/cpu/sh2/dmac7034.cpp`, `dmac7034.hpp` 이식
//! (SH7032/34 설명서 9장).
//!
//! 채널 n 레지스터는 H'5FFFF40 + 16n: +0 SAR, +4 DAR (32비트, 16비트 반쪽 둘), +A TCR (16비트, 0 = 65,536번),
//! +E CHCR (DM1 DM0 SM1 SM0 RS3-RS0 | AM AL DS TM TS IE TE DE). 공통 DMAOR 는 H'5FFFF48: PR1 PR0 (비트 9-8) | AE NMIF DME.
//! TE·AE·NMIF 는 1 로 읽은 뒤 0 을 쓰면 지워진다.
//!
//! 전송 한 단위 (TS 에 따라 바이트·낱말) = SAR 읽기 + DAR 쓰기, 두 접근의 버스 종류 상태 수를 CPU 에 `stall` 로 물린다.
//! 요청: 자동(RS = C) 은 켠 뒤 3상태에 사건으로 시작해 버스트(TM = 1)나 사이클 훔치기, DREQ (RS = 0, 2, 3; 채널 0·1) 는
//! [`Machine::dmac34_set_dreq`], 온칩 모듈 요청(RXIn·TXIn·IMIA0-3·ADI)은 다음 명령 경계에서 처리하고 모듈의 깃발을 거둔다
//! (원본은 요청 즉시). 우선순위: PR = 00 은 0 > 3 > 2 > 1, PR = 01 은 1 > 3 > 2 > 0, 돌림(1x)은 00 처럼.
//! 단일 주소 모드는 SH7016 처럼 근사한다 (DACK 쪽도 SAR/DAR 로 접근하되 세지 않고 시간도 안 든다).

use super::super::bus::{A_CLASS_MASK, A_KIND_SHIFT, K_UNMAPPED};
use super::super::cpu::{EV_DMAC, PEND_DMA};
use super::super::intc::irq;
use super::super::{Host, Machine};

pub const CHANNELS: usize = 4;
pub const BASE: u32 = 0x05FF_FF40;
pub const DMAOR: u32 = 0x05FF_FF48;
// CHCR 비트
pub const DE: u16 = 1 << 0;
pub const TE: u16 = 1 << 1;
pub const IE: u16 = 1 << 2;
pub const TS: u16 = 1 << 3;
pub const TM: u16 = 1 << 4;
pub const DS: u16 = 1 << 5;
pub const RS_SHIFT: u32 = 8;
const SM_SHIFT: u32 = 12;
const DM_SHIFT: u32 = 14;
// DMAOR 비트
pub const DME: u16 = 1 << 0;
pub const NMIF: u16 = 1 << 1;
pub const AE: u16 = 1 << 2;
const PR_MASK: u16 = 0x0300;
const REQUEST_LATENCY: u64 = 3;
const CYCLE_STEAL_GAP: u64 = 1;
const ADDR_MASK: u32 = 0x0FFF_FFFF;
const DEI: [usize; CHANNELS] = [irq::DEI0, irq::DEI1, irq::DEI2, irq::DEI3];
const ORDER0: [usize; CHANNELS] = [0, 3, 2, 1];
const ORDER1: [usize; CHANNELS] = [1, 3, 2, 0];

#[derive(Clone, Copy, Debug)]
struct Chan {
    sar: u32,
    dar: u32,
    tcr: u16,
    chcr: u16,
    te_read: bool,
    dreq_low: bool,
    dreq_edge: bool,
}

impl Chan {
    const fn new() -> Self {
        Chan { sar: 0, dar: 0, tcr: 0, chcr: 0, te_read: false, dreq_low: false, dreq_edge: false }
    }
}

/// DMAC 상태.
#[derive(Clone, Copy, Debug)]
pub struct Dmac7034 {
    ch: [Chan; CHANNELS],
    dmaor: u16,
    dmaor_read: u16,
    routed: [bool; irq::COUNT],
    event: bool,
    transfers: u64,
}

impl Dmac7034 {
    pub const fn new() -> Self {
        Dmac7034 { ch: [Chan::new(); CHANNELS], dmaor: 0, dmaor_read: 0, routed: [false; irq::COUNT], event: false, transfers: 0 }
    }

    /// 표 9.3: RS → 온칩 모듈 요청.
    const fn module_source(chcr: u16) -> Option<usize> {
        match (chcr >> RS_SHIFT) & 0xF {
            0x4 => Some(irq::RXI0),
            0x5 => Some(irq::TXI0),
            0x6 => Some(irq::RXI1),
            0x7 => Some(irq::TXI1),
            0x8 => Some(irq::TGI0A),
            0x9 => Some(irq::TGI1A),
            0xA => Some(irq::TGI2A),
            0xB => Some(irq::TGI3A),
            0xD => Some(irq::ADI),
            _ => None, // DREQ (0, 2, 3), 자동 (C), 금지
        }
    }

    const fn external(chcr: u16) -> bool {
        let rs = (chcr >> RS_SHIFT) & 0xF;
        rs == 0 || rs == 2 || rs == 3
    }

    const fn order(&self) -> &'static [usize; CHANNELS] {
        if (self.dmaor & PR_MASK) >> 8 == 1 {
            &ORDER1
        } else {
            &ORDER0
        }
    }

    /// DE, DME 가 서고 TE, NMIF, AE 는 없다.
    pub const fn enabled(&self, ch: usize) -> bool {
        let c = &self.ch[ch & 3];
        c.chcr & DE != 0 && c.chcr & TE == 0 && self.dmaor & DME != 0 && self.dmaor & (NMIF | AE) == 0
    }

    const fn ready(&self, ch: usize) -> bool {
        if !self.enabled(ch) {
            return false;
        }
        let c = &self.ch[ch];
        if (c.chcr >> RS_SHIFT) & 0xF == 0xC {
            return true;
        }
        if ch < 2 && Self::external(c.chcr) {
            return if c.chcr & DS != 0 { c.dreq_edge } else { c.dreq_low };
        }
        false
    }

    const fn any_ready(&self) -> bool {
        self.ready(0) || self.ready(1) || self.ready(2) || self.ready(3)
    }

    pub const fn sar(&self, ch: usize) -> u32 {
        self.ch[ch & 3].sar
    }
    pub const fn dar(&self, ch: usize) -> u32 {
        self.ch[ch & 3].dar
    }
    pub const fn tcr(&self, ch: usize) -> u16 {
        self.ch[ch & 3].tcr
    }
    pub const fn chcr(&self, ch: usize) -> u16 {
        self.ch[ch & 3].chcr
    }
    pub const fn dmaor(&self) -> u16 {
        self.dmaor
    }
    pub const fn transfers(&self) -> u64 {
        self.transfers
    }
}

impl Default for Dmac7034 {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn dmac34_reset(&mut self) {
        self.cancel_event(EV_DMAC);
        let d = &mut self.dmac34;
        d.event = false;
        for c in d.ch.iter_mut() {
            let low = c.dreq_low;
            *c = Chan::new();
            c.dreq_low = low;
        }
        d.dmaor = 0;
        d.dmaor_read = 0;
        for ch in 0..CHANNELS {
            self.dmac34_update_irq(ch);
        }
        self.dmac34_update_routes();
    }

    /// DMAC 의 채널 상태 (보드용).
    pub const fn dmac34(&self) -> &Dmac7034 {
        &self.dmac34
    }

    fn dmac34_update_routes(&mut self) {
        let mut want = [false; irq::COUNT];
        for c in self.dmac34.ch.iter() {
            if c.chcr & DE != 0 {
                if let Some(s) = Dmac7034::module_source(c.chcr) {
                    want[s] = true;
                }
            }
        }
        for i in 0..irq::COUNT {
            if want[i] != self.dmac34.routed[i] {
                self.dmac34.routed[i] = want[i];
                self.set_dma_route(i, want[i]);
            }
        }
    }

    fn dmac34_update_irq(&mut self, ch: usize) {
        let c = self.dmac34.ch[ch];
        self.set_request(DEI[ch], c.chcr & TE != 0 && c.chcr & IE != 0);
    }

    fn dmac34_kick(&mut self) {
        self.dmac34_update_routes();
        for ch in 0..CHANNELS {
            if self.dmac34.enabled(ch) {
                if let Some(s) = Dmac7034::module_source(self.dmac34.ch[ch].chcr) {
                    if self.intc.request(s) {
                        self.raise(PEND_DMA);
                    }
                }
            }
        }
        if self.dmac34.event {
            return;
        }
        if self.dmac34.any_ready() {
            self.dmac34.event = true;
            let t = self.cpu.cyc + REQUEST_LATENCY;
            self.schedule_event(EV_DMAC, t);
        }
    }

    pub(crate) fn dmac34_event(&mut self, host: &mut dyn Host) {
        self.dmac34.event = false;
        let ord = self.dmac34.order();
        for &ch in ord.iter() {
            if !self.dmac34.ready(ch) {
                continue;
            }
            self.dmac34_run_channel(host, ch);
            self.dmac34.ch[ch].dreq_edge = false;
            break;
        }
        if self.dmac34.any_ready() {
            self.dmac34.event = true;
            let t = self.cpu.cyc + CYCLE_STEAL_GAP;
            self.schedule_event(EV_DMAC, t);
        }
    }

    fn dmac34_run_channel(&mut self, host: &mut dyn Host, ch: usize) {
        if self.dmac34.ch[ch].chcr & TM != 0 {
            while self.dmac34_transfer_unit(host, ch) {}
        } else {
            self.dmac34_transfer_unit(host, ch);
        }
    }

    /// 모듈 요청을 가진 채널을 처리하고 모듈의 깃발을 거둔다 (다음 명령 경계에서 불린다).
    pub(crate) fn dmac34_serve_modules(&mut self, host: &mut dyn Host) {
        let mut served = [false; irq::COUNT];
        for ch in 0..CHANNELS {
            if !self.dmac34.enabled(ch) {
                continue;
            }
            let Some(s) = Dmac7034::module_source(self.dmac34.ch[ch].chcr) else { continue };
            if !self.intc.request(s) {
                continue;
            }
            self.dmac34_run_channel(host, ch);
            served[s] = true;
        }
        // 전송이 요청을 끊는다 (9.3.2).
        for s in 0..irq::COUNT {
            if !served[s] {
                continue;
            }
            match s {
                irq::TGI0A | irq::TGI1A | irq::TGI2A | irq::TGI3A => self.itu_dmac_clear(s),
                irq::ADI => self.adc_dmac_activated(host),
                irq::RXI0 => {
                    self.sci_dma_read_rdr(host, 0);
                }
                irq::RXI1 => {
                    self.sci_dma_read_rdr(host, 1);
                }
                irq::TXI0 => self.sci_dma_wrote_tdr(host, 0),
                irq::TXI1 => self.sci_dma_wrote_tdr(host, 1),
                _ => {}
            }
        }
    }

    /// NMI: NMIF 를 세우고 모든 채널을 멈춘다.
    pub(crate) fn dmac34_on_nmi(&mut self) {
        self.dmac34.dmaor |= NMIF;
        self.cancel_event(EV_DMAC);
        self.dmac34.event = false;
    }

    /// DREQn 핀 (참 = 낮음). 채널 0, 1 만.
    pub fn dmac34_set_dreq(&mut self, ch: usize, low: bool) {
        if ch >= 2 {
            return;
        }
        let c = &mut self.dmac34.ch[ch];
        if low && !c.dreq_low {
            c.dreq_edge = true;
        }
        c.dreq_low = low;
        self.dmac34_kick();
    }

    fn dmac34_address_error(&self, addr: u32, bytes: u32) -> bool {
        if addr & (bytes - 1) != 0 {
            return true;
        }
        (self.attr_of(addr & ADDR_MASK) >> A_KIND_SHIFT) & 3 == K_UNMAPPED
    }

    fn dmac34_cost(&self, addr: u32, bytes: u32) -> u32 {
        let cls = self.attr_of(addr) & A_CLASS_MASK;
        self.bus.classes[cls as usize].cycles(bytes)
    }

    /// 전송 한 단위. 채널이 멈추면 (TE, 주소 오류) 거짓.
    fn dmac34_transfer_unit(&mut self, host: &mut dyn Host, ch: usize) -> bool {
        let c = self.dmac34.ch[ch];
        let chcr = c.chcr;
        let bytes: u32 = if chcr & TS != 0 { 2 } else { 1 };
        let rs = (chcr >> RS_SHIFT) & 0xF;
        let src_dack = rs == 3;
        let dst_dack = rs == 2;
        let amask = !(bytes - 1) & ADDR_MASK;
        let mut err = false;
        if !src_dack && self.dmac34_address_error(c.sar, bytes) {
            err = true;
        }
        if !dst_dack && self.dmac34_address_error(c.dar, bytes) {
            err = true;
        }
        if bytes == 2 {
            let v = self.bus_read16(host, c.sar & amask);
            self.bus_write16(host, c.dar & amask, v);
        } else {
            let v = self.bus_read8(host, c.sar & ADDR_MASK);
            self.bus_write8(host, c.dar & ADDR_MASK, v);
        }
        let mut states = 0;
        if !src_dack {
            states += self.dmac34_cost(c.sar & ADDR_MASK, bytes);
        }
        if !dst_dack {
            states += self.dmac34_cost(c.dar & ADDR_MASK, bytes);
        }
        self.stall(states as u64);
        let sm = (chcr >> SM_SHIFT) & 3;
        let dm = (chcr >> DM_SHIFT) & 3;
        let step = |mode: u16| match mode {
            1 => bytes,
            2 => 0u32.wrapping_sub(bytes),
            _ => 0,
        };
        let d = &mut self.dmac34.ch[ch];
        if !src_dack {
            d.sar = d.sar.wrapping_add(step(sm));
        }
        if !dst_dack {
            d.dar = d.dar.wrapping_add(step(dm));
        }
        d.tcr = d.tcr.wrapping_sub(1);
        let tcr = d.tcr;
        self.dmac34.transfers += 1;
        if err {
            self.dmac34.dmaor |= AE;
            self.cancel_event(EV_DMAC);
            self.dmac34.event = false;
            self.request_dma_address_error();
            return false;
        }
        if tcr == 0 {
            self.dmac34.ch[ch].chcr |= TE;
            self.dmac34_update_irq(ch);
            return false;
        }
        true
    }

    // --- 레지스터 ---------------------------------------------------------------

    pub(crate) fn dmac34_read16(&mut self, addr: u32) -> u16 {
        let off = addr.wrapping_sub(BASE);
        let ch = ((off >> 4) & 3) as usize;
        let d = &mut self.dmac34;
        let c = &mut d.ch[ch];
        match off & 0xE {
            0x0 => (c.sar >> 16) as u16,
            0x2 => c.sar as u16,
            0x4 => (c.dar >> 16) as u16,
            0x6 => c.dar as u16,
            0x8 => {
                if ch != 0 {
                    return 0;
                }
                d.dmaor_read |= d.dmaor & (AE | NMIF);
                d.dmaor
            }
            0xA => c.tcr,
            0xE => {
                if c.chcr & TE != 0 {
                    c.te_read = true;
                }
                c.chcr
            }
            _ => 0,
        }
    }

    pub(crate) fn dmac34_read8(&mut self, addr: u32) -> u8 {
        let w = self.dmac34_read16(addr & !1);
        if addr & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub(crate) fn dmac34_write16(&mut self, addr: u32, value: u16) {
        let off = addr.wrapping_sub(BASE);
        let ch = ((off >> 4) & 3) as usize;
        let c = &mut self.dmac34.ch[ch];
        match off & 0xE {
            0x0 => c.sar = (c.sar & 0x0000_FFFF) | ((value as u32) << 16),
            0x2 => c.sar = (c.sar & 0xFFFF_0000) | value as u32,
            0x4 => c.dar = (c.dar & 0x0000_FFFF) | ((value as u32) << 16),
            0x6 => c.dar = (c.dar & 0xFFFF_0000) | value as u32,
            0x8 => {
                if ch == 0 {
                    self.dmac34_write_dmaor(value);
                }
            }
            0xA => c.tcr = value,
            0xE => self.dmac34_write_chcr(ch, value),
            _ => {}
        }
    }

    pub(crate) fn dmac34_write8(&mut self, addr: u32, value: u8) {
        let base = addr & !1;
        let old = self.dmac34_read16(base);
        let w = if addr & 1 != 0 { (old & 0xFF00) | value as u16 } else { (old & 0x00FF) | ((value as u16) << 8) };
        self.dmac34_write16(base, w);
    }

    fn dmac34_write_chcr(&mut self, ch: usize, value: u16) {
        let c = &mut self.dmac34.ch[ch];
        let mut te = c.chcr & TE != 0;
        if te && value & TE == 0 && c.te_read {
            te = false; // 1 로 읽고 0 을 썼다
        }
        c.te_read = false;
        c.chcr = (value & !TE) | if te { TE } else { 0 };
        self.dmac34_update_irq(ch);
        self.dmac34_kick();
    }

    fn dmac34_write_dmaor(&mut self, value: u16) {
        let d = &mut self.dmac34;
        let mut flags = d.dmaor & (AE | NMIF);
        flags &= !(d.dmaor_read & !value & (AE | NMIF));
        d.dmaor_read = 0;
        d.dmaor = (value & (DME | PR_MASK)) | flags;
        self.dmac34_kick();
    }
}

// made in Kim.T.W. 수정일 : 2026-12-13
//! 직접 메모리 접근 컨트롤러 (원본 `dmac.cpp`; SH7014 설명서 9장, 채널 2개, DMATCR 16비트 — SH7042 는 채널 4개, DMATCR 24비트).
//!
//! 채널 n 레지스터는 H'FFFF86C0 + 16n: +0 SAR, +4 DAR, +8 DMATCR(0 = 65,536번), +C CHCR. 공통 DMAOR 는 H'FFFF86B0 (DME, NMIF, AE).
//! 전송 한 단위 = SAR 읽기 + DAR 쓰기 (이중 주소). 드는 시간은 두 접근의 버스 종류별 상태 수이고 CPU 에 `stall` 로 물린다.
//! 요청: 자동(RS=4), 외부 DREQ(RS=0,2,3), 온칩 모듈(RS>=6: MTU TGIA, ADI, SCI TXI/RXI).
//! 자동·외부는 사건(요청 뒤 3상태, 단위 사이 1상태)으로, 모듈 요청은 다음 명령 경계에서 처리한다 (원본은 요청 즉시 처리한다).
//! 근사: 단일 주소 모드는 이중 전송으로 흉내 내고 DACK 쪽 주소는 세지 않고 시간도 안 든다. 버스트는 한 덩어리로 끝낸다.
//! 주소 오류(맞지 않는 정렬, 8비트 주변의 긴낱말, 해독 밖 주소)는 그 단위를 마친 뒤 AE 를 세우고 CPU 에 DMA 주소 오류를 건다.

use super::bus::{A_KIND_SHIFT, CLS_PERIPH8, K_UNMAPPED, A_CLASS_MASK};
use super::cpu::EV_DMAC;
use super::intc::irq;
use super::{Host, Machine};

pub const DMAOR: u32 = 0xFFFF_86B0;
pub const CH_BASE: [u32; MAX_CHANNELS] = [0xFFFF_86C0, 0xFFFF_86D0, 0xFFFF_86E0, 0xFFFF_86F0];
/// 채널 수의 최대 (SH7042)
pub const MAX_CHANNELS: usize = 4;
/// 채널마다의 전송 끝 인터럽트 원천
const DEI: [usize; MAX_CHANNELS] = [irq::DEI0, irq::DEI1, irq::DEI2, irq::DEI3];
const SAR: u32 = 0;
const DAR: u32 = 4;
const DMATCR: u32 = 8;
const DE: u32 = 1;
const TE: u32 = 2;
const IE: u32 = 4;
const TM: u32 = 1 << 5;
const DS: u32 = 1 << 6;
const AL: u32 = 1 << 16;
const AM: u32 = 1 << 17;
const RL: u32 = 1 << 18;
const TS_SHIFT: u32 = 3;
pub const RS_SHIFT: u32 = 8;
const SM_SHIFT: u32 = 12;
const DM_SHIFT: u32 = 14;
const CHCR_MASK: u32 = 0x0007_FF7F;
const DME: u16 = 1;
const NMIF: u16 = 2;
const AE: u16 = 4;
/// 요청을 본 뒤 전송이 시작되기까지, 단위 사이에 CPU 가 버스를 쓰는 시간 (9.3.5).
const REQUEST_LATENCY: u64 = 3;
const CYCLE_STEAL_GAP: u64 = 1;

#[derive(Clone, Copy, Debug)]
struct Chan {
    sar: u32,
    dar: u32,
    tcr: u32,
    chcr: u32,
    te_read: bool,
    dreq_low: bool,
    dreq_edge: bool,
}

impl Chan {
    const fn new() -> Self {
        Chan { sar: 0, dar: 0, tcr: 0, chcr: 0, te_read: false, dreq_low: false, dreq_edge: false }
    }
}

/// DMA 컨트롤러.
#[derive(Clone, Copy, Debug)]
pub struct Dmac {
    ch: [Chan; MAX_CHANNELS],
    /// 채널 수 (SH7016 2, SH7042 4)
    channels: usize,
    /// DMATCR 의 비트 (채널 2개 = 16비트, 4개 = 24비트)
    tcr_mask: u32,
    dmaor: u16,
    dmaor_read: u16,
    routed: [bool; irq::COUNT],
    event: bool,
    transfers: u64,
}

impl Dmac {
    pub const fn new() -> Self {
        Self::with_channels(2)
    }

    /// 채널 `channels` 개 (2 = SH7016, 4 = SH7042)
    pub const fn with_channels(channels: usize) -> Self {
        Dmac {
            ch: [Chan::new(); MAX_CHANNELS],
            channels,
            tcr_mask: if channels > 2 { 0xFF_FFFF } else { 0xFFFF },
            dmaor: 0,
            dmaor_read: 0,
            routed: [false; irq::COUNT],
            event: false,
            transfers: 0,
        }
    }

    /// 채널 수
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// 표 9.4: RS → 모듈 요청 원천. 9·A (MTU 채널 3·4) 는 SH7042 에만 있다 (SH7014 에서는 금지 값).
    const fn module_source(&self, chcr: u32) -> Option<usize> {
        match (chcr >> RS_SHIFT) & 0xF {
            0x6 => Some(irq::TGI0A),
            0x7 => Some(irq::TGI1A),
            0x8 => Some(irq::TGI2A),
            0x9 if self.channels > 2 => Some(irq::TGI3A),
            0xA if self.channels > 2 => Some(irq::TGI4A),
            0xB => Some(irq::ADI),
            0xC => Some(irq::TXI0),
            0xD => Some(irq::RXI0),
            0xE => Some(irq::TXI1),
            0xF => Some(irq::RXI1),
            _ => None,
        }
    }

    const fn external(chcr: u32) -> bool {
        let rs = (chcr >> RS_SHIFT) & 0xF;
        rs == 0 || rs == 2 || rs == 3
    }

    /// 9.3.1: DE, DME 가 서고 TE, NMIF, AE 는 없다.
    pub const fn enabled(&self, ch: usize) -> bool {
        let c = &self.ch[ch & 3];
        c.chcr & DE != 0 && c.chcr & TE == 0 && self.dmaor & DME != 0 && self.dmaor & (NMIF | AE) == 0
    }

    const fn ready(&self, ch: usize) -> bool {
        if !self.enabled(ch) {
            return false;
        }
        let c = &self.ch[ch];
        let rs = (c.chcr >> RS_SHIFT) & 0xF;
        if rs == 4 {
            return true;
        }
        if Self::external(c.chcr) {
            return if c.chcr & DS != 0 { c.dreq_edge } else { c.dreq_low };
        }
        false
    }

    const fn any_ready(&self) -> bool {
        let mut ch = 0;
        while ch < self.channels {
            if self.ready(ch) {
                return true;
            }
            ch += 1;
        }
        false
    }

    pub const fn chcr(&self, ch: usize) -> u32 {
        self.ch[ch & 3].chcr
    }
    pub const fn sar(&self, ch: usize) -> u32 {
        self.ch[ch & 3].sar
    }
    pub const fn dar(&self, ch: usize) -> u32 {
        self.ch[ch & 3].dar
    }
    pub const fn dmatcr(&self, ch: usize) -> u32 {
        self.ch[ch & 3].tcr
    }
    pub const fn dmaor(&self) -> u16 {
        self.dmaor
    }
    pub const fn transfers(&self) -> u64 {
        self.transfers
    }

    const fn peek32(&self, addr: u32) -> u32 {
        let c = &self.ch[(((addr - CH_BASE[0]) >> 4) & 3) as usize];
        match addr & 0xC {
            SAR => c.sar,
            DAR => c.dar,
            DMATCR => c.tcr,
            _ => c.chcr & CHCR_MASK,
        }
    }
}

impl Default for Dmac {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub(crate) fn dmac_reset(&mut self) {
        self.cancel_event(EV_DMAC);
        let d = &mut self.dmac;
        d.event = false;
        for c in d.ch.iter_mut() {
            c.sar = 0;
            c.dar = 0;
            c.tcr = 0;
            c.chcr = 0;
            c.te_read = false;
            c.dreq_edge = false;
        }
        d.dmaor = 0;
        d.dmaor_read = 0;
        for ch in 0..self.dmac.channels {
            self.dmac_update_irq(ch);
        }
        self.dmac_update_routes();
    }

    /// 지금 DMAC 가 보는 DMA 원천 경로를 INTC 에 맞춘다.
    fn dmac_update_routes(&mut self) {
        let mut want = [false; irq::COUNT];
        for c in self.dmac.ch.iter() {
            if c.chcr & DE != 0 {
                if let Some(s) = self.dmac.module_source(c.chcr) {
                    want[s] = true;
                }
            }
        }
        for i in 0..irq::COUNT {
            if want[i] != self.dmac.routed[i] {
                self.dmac.routed[i] = want[i];
                self.set_dma_route(i, want[i]);
            }
        }
    }

    fn dmac_update_irq(&mut self, ch: usize) {
        let c = self.dmac.ch[ch];
        self.set_request(DEI[ch], c.chcr & TE != 0 && c.chcr & IE != 0);
    }

    /// 요청을 다시 살핀다: 모듈 요청은 다음 명령 경계에 처리하게 하고 자동·외부는 사건을 올린다.
    fn dmac_kick(&mut self, routes: bool) {
        if routes {
            self.dmac_update_routes();
        }
        for ch in 0..self.dmac.channels {
            if self.dmac.enabled(ch) {
                if let Some(s) = self.dmac.module_source(self.dmac.ch[ch].chcr) {
                    if self.intc.request(s) {
                        self.raise(super::cpu::PEND_DMA);
                    }
                }
            }
        }
        if self.dmac.event {
            return;
        }
        if self.dmac.any_ready() {
            self.dmac.event = true;
            let t = self.cpu.cyc + REQUEST_LATENCY;
            self.schedule_event(EV_DMAC, t);
        }
    }

    pub(crate) fn dmac_event(&mut self, host: &mut dyn Host) {
        self.dmac.event = false;
        for ch in 0..self.dmac.channels {
            if !self.dmac.ready(ch) {
                continue;
            }
            let chcr = self.dmac.ch[ch].chcr;
            if Dmac::external(chcr) {
                // DRAK: 받아들인 표본마다 한 번 (RL 이 극성).
                let active_low = chcr & RL != 0;
                host.drak(ch as u8, !active_low);
                host.drak(ch as u8, active_low);
            }
            self.dmac_run_channel(host, ch);
            self.dmac.ch[ch].dreq_edge = false;
            break;
        }
        if self.dmac.any_ready() {
            self.dmac.event = true;
            let t = self.cpu.cyc + CYCLE_STEAL_GAP;
            self.schedule_event(EV_DMAC, t);
        }
    }

    fn dmac_run_channel(&mut self, host: &mut dyn Host, ch: usize) {
        if self.dmac.ch[ch].chcr & TM != 0 {
            while self.dmac_transfer_unit(host, ch) {}
        } else {
            self.dmac_transfer_unit(host, ch);
        }
    }

    /// 모듈 요청을 가진 채널을 처리하고 모듈의 요청 깃발을 거둔다 (다음 명령 경계에서 불린다).
    pub(crate) fn dmac_serve_modules(&mut self, host: &mut dyn Host) {
        if self.paged {
            return self.dmac34_serve_modules(host);
        }
        let mut served = [false; irq::COUNT];
        for ch in 0..self.dmac.channels {
            if !self.dmac.enabled(ch) {
                continue;
            }
            let Some(s) = self.dmac.module_source(self.dmac.ch[ch].chcr) else { continue };
            if !self.intc.request(s) {
                continue;
            }
            self.dmac_run_channel(host, ch);
            served[s] = true;
        }
        // 전송이 요청을 끊는다 (9.3.2).
        for s in 0..irq::COUNT {
            if !served[s] {
                continue;
            }
            match s {
                irq::TGI0A | irq::TGI1A | irq::TGI2A => self.mtu_dmac_clear(host, s),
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

    /// NMI: NMIF 를 세우고 모든 채널을 멈춘다 (9.2.5).
    pub(crate) fn dmac_on_nmi(&mut self) {
        if self.paged {
            return self.dmac34_on_nmi();
        }
        self.dmac.dmaor |= NMIF;
        self.cancel_event(EV_DMAC);
        self.dmac.event = false;
    }

    /// DREQ 핀 (참 = 낮음). 채널 0, 1 만 (SH7042 의 DREQ2·3 은 이 보드들에 없다).
    pub fn dmac_set_dreq(&mut self, ch: usize, low: bool) {
        if self.paged {
            return self.dmac34_set_dreq(ch, low);
        }
        if ch >= 2 {
            return;
        }
        let c = &mut self.dmac.ch[ch];
        if low && !c.dreq_low {
            c.dreq_edge = true;
        }
        c.dreq_low = low;
        self.dmac_kick(false);
    }

    /// 표 5.5: 어긋난 정렬, 8비트 주변 영역의 긴낱말, 해독 밖 주소.
    fn dmac_address_error(&self, addr: u32, bytes: u32) -> bool {
        if addr & (bytes - 1) != 0 {
            return true;
        }
        let at = self.attr_of(addr);
        if (at >> A_KIND_SHIFT) & 3 == K_UNMAPPED {
            return true;
        }
        bytes == 4 && at & A_CLASS_MASK == CLS_PERIPH8
    }

    /// 전송 한 단위. 채널이 멈추면(TE, 주소 오류) 거짓.
    fn dmac_transfer_unit(&mut self, host: &mut dyn Host, ch: usize) -> bool {
        let c = self.dmac.ch[ch];
        let chcr = c.chcr;
        let ts = (chcr >> TS_SHIFT) & 3;
        let bytes: u32 = match ts {
            1 => 2,
            2 => 4,
            _ => 1,
        };
        let rs = (chcr >> RS_SHIFT) & 0xF;
        let src_dack = rs == 3;
        let dst_dack = rs == 2;
        let single = src_dack || dst_dack;
        let amask = !(bytes - 1);
        let mut err = false;
        if !src_dack && self.dmac_address_error(c.sar, bytes) {
            err = true;
        }
        if !dst_dack && self.dmac_address_error(c.dar, bytes) {
            err = true;
        }
        let al = chcr & AL != 0;
        let dack_on_read = single || chcr & AM == 0;
        host.dack(ch as u8, !al);
        let data = match bytes {
            2 => self.bus_read16(host, c.sar & amask) as u32,
            4 => self.bus_read32(host, c.sar & amask),
            _ => self.bus_read8(host, c.sar) as u32,
        };
        host.dack(ch as u8, if dack_on_read { al } else { !al });
        match bytes {
            2 => self.bus_write16(host, c.dar & amask, data as u16),
            4 => self.bus_write32(host, c.dar & amask, data),
            _ => self.bus_write8(host, c.dar, data as u8),
        }
        if !dack_on_read {
            host.dack(ch as u8, al);
        }
        // 버스 시간: 이중 주소는 두 접근, 단일 주소는 하나 (9.3.4).
        let mut states = 0u32;
        if !src_dack {
            let at = self.attr_of(c.sar) & A_CLASS_MASK;
            states += self.bus.access_cycles(c.sar, at, bytes, false);
        }
        if !dst_dack {
            let at = self.attr_of(c.dar) & A_CLASS_MASK;
            states += self.bus.access_cycles(c.dar, at, bytes, true);
        }
        self.stall(states as u64);
        let sm = (chcr >> SM_SHIFT) & 3;
        let dm = (chcr >> DM_SHIFT) & 3;
        let d = &mut self.dmac.ch[ch];
        if !src_dack {
            d.sar = d.sar.wrapping_add(match sm {
                1 => bytes,
                2 => 0u32.wrapping_sub(bytes),
                _ => 0,
            });
        }
        if !dst_dack {
            d.dar = d.dar.wrapping_add(match dm {
                1 => bytes,
                2 => 0u32.wrapping_sub(bytes),
                _ => 0,
            });
        }
        d.tcr = d.tcr.wrapping_sub(1) & self.dmac.tcr_mask;
        self.dmac.transfers += 1;
        if err {
            // 9.3.6: 단위는 끝났고 레지스터는 갱신됐다. AE 를 세우고 모든 채널을 멈춘다.
            self.dmac.dmaor |= AE;
            self.cancel_event(EV_DMAC);
            self.dmac.event = false;
            self.request_dma_address_error();
            return false;
        }
        if self.dmac.ch[ch].tcr == 0 {
            self.dmac.ch[ch].chcr |= TE;
            self.dmac_update_irq(ch);
            return false;
        }
        true
    }

    // --- 레지스터 ---------------------------------------------------------------

    pub(crate) fn dmac_read32(&mut self, addr: u32) -> u32 {
        if addr < CH_BASE[0] {
            return ((self.dmac_read16(addr) as u32) << 16) | self.dmac_read16(addr + 2) as u32;
        }
        let v = self.dmac.peek32(addr & !3);
        if addr & 0xC == 0xC && v & TE != 0 {
            self.dmac.ch[(((addr - CH_BASE[0]) >> 4) & 3) as usize].te_read = true;
        }
        v
    }

    pub(crate) fn dmac_read16(&mut self, addr: u32) -> u16 {
        if addr < CH_BASE[0] {
            if addr & !1 != DMAOR {
                return 0xFFFF;
            }
            self.dmac.dmaor_read |= self.dmac.dmaor & (AE | NMIF);
            return self.dmac.dmaor;
        }
        let v = self.dmac.peek32(addr & !3);
        if addr & 2 != 0 {
            if addr & 0xC == 0xC && v & TE != 0 {
                self.dmac.ch[(((addr - CH_BASE[0]) >> 4) & 3) as usize].te_read = true;
            }
            return v as u16;
        }
        (v >> 16) as u16
    }

    pub(crate) fn dmac_read8(&mut self, addr: u32) -> u8 {
        let w = self.dmac_read16(addr & !1);
        if addr & 1 != 0 {
            w as u8
        } else {
            (w >> 8) as u8
        }
    }

    pub(crate) fn dmac_write32(&mut self, addr: u32, value: u32) {
        if addr < CH_BASE[0] {
            self.dmac_write16(addr, (value >> 16) as u16);
            self.dmac_write16(addr + 2, value as u16);
            return;
        }
        self.dmac_write_reg(addr & !3, value, 0xFFFF_FFFF);
    }

    pub(crate) fn dmac_write16(&mut self, addr: u32, value: u16) {
        if addr < CH_BASE[0] {
            if addr & !1 == DMAOR {
                self.dmac_write_dmaor(value);
            }
            return;
        }
        let shift = if addr & 2 != 0 { 0 } else { 16 };
        self.dmac_write_reg(addr & !3, (value as u32) << shift, 0xFFFFu32 << shift);
    }

    pub(crate) fn dmac_write8(&mut self, addr: u32, value: u8) {
        if addr < CH_BASE[0] {
            if addr & !1 != DMAOR {
                return;
            }
            let d = self.dmac.dmaor;
            let w = if addr & 1 != 0 { (d & 0xFF00) | value as u16 } else { (d & 0x00FF) | ((value as u16) << 8) };
            self.dmac_write_dmaor(w);
            return;
        }
        let shift = 8 * (3 - (addr & 3));
        self.dmac_write_reg(addr & !3, (value as u32) << shift, 0xFFu32 << shift);
    }

    fn dmac_write_reg(&mut self, addr: u32, value: u32, mask: u32) {
        let ch = (((addr - CH_BASE[0]) >> 4) & 3) as usize;
        let tcr_mask = self.dmac.tcr_mask;
        let c = &mut self.dmac.ch[ch];
        match addr & 0xC {
            SAR => c.sar = (c.sar & !mask) | (value & mask),
            DAR => c.dar = (c.dar & !mask) | (value & mask),
            DMATCR => c.tcr = ((c.tcr & !mask) | (value & mask)) & tcr_mask,
            _ => self.dmac_write_chcr(ch, value, mask),
        }
    }

    fn dmac_write_chcr(&mut self, ch: usize, value: u32, mask: u32) {
        let c = &mut self.dmac.ch[ch];
        let nv = ((c.chcr & !mask) | (value & mask)) & CHCR_MASK & !TE;
        let mut te = c.chcr & TE != 0;
        if mask & TE != 0 {
            if te && value & TE == 0 && c.te_read {
                te = false;
            }
            c.te_read = false;
        }
        c.chcr = nv | if te { TE } else { 0 };
        self.dmac_update_irq(ch);
        self.dmac_kick(true);
    }

    fn dmac_write_dmaor(&mut self, value: u16) {
        let d = &mut self.dmac;
        let mut flags = d.dmaor & (AE | NMIF);
        flags &= !(d.dmaor_read & !value & (AE | NMIF));
        d.dmaor_read = 0;
        d.dmaor = (value & DME) | flags;
        self.dmac_kick(true);
    }
}

impl Machine {
    /// 채널 `ch` 의 CHCR (읽기 값, 깃발 읽음 표시는 건드리지 않는다).
    pub const fn dmac_chcr(&self, ch: usize) -> u32 {
        self.dmac.chcr(ch)
    }
    pub const fn dmac_enabled(&self, ch: usize) -> bool {
        self.dmac.enabled(ch)
    }
    pub const fn dmac_sar(&self, ch: usize) -> u32 {
        self.dmac.sar(ch)
    }
    pub const fn dmac_dar(&self, ch: usize) -> u32 {
        self.dmac.dar(ch)
    }
    pub const fn dmac_dmatcr(&self, ch: usize) -> u32 {
        self.dmac.dmatcr(ch)
    }
    pub const fn dmac_dmaor(&self) -> u16 {
        self.dmac.dmaor()
    }
    pub const fn dmac_transfers(&self) -> u64 {
        self.dmac.transfers()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! 직렬 통신 인터페이스 (원본 `sci.cpp`; SH7014 설명서 12장).
//!
//! 채널 둘 (채널 0 은 H'FFFF81A0, 채널 1 은 H'FFFF81B0): +0 SMR (리셋 H'00), +1 BRR (H'FF), +2 SCR (H'00),
//! +3 TDR (H'FF), +4 SSR (H'84; TDRE..PER 는 1 로 읽은 뒤 0 을 쓰면 지워짐), +5 RDR (읽기 전용).
//!
//! 비트 시간(상태): 비동기 32 * 4^n * (N + 1), 동기 4 * 4^n * (N + 1). 한 프레임 = 시작 + 7/8 데이터 + 패리티(또는 MPB) + 1/2 정지
//! (동기는 8비트).
//! 송신: TDR 과 송신 시프트 레지스터가 이중 버퍼다. TE 가 켜진 채 TDRE 를 지우면(또는 DMAC 이 TDR 에 쓰면) 시프트 레지스터가
//! 비는 즉시 적재되어 TDRE 가 다시 1(TXI)이 되고, 바이트는 프레임이 끝날 때 보드로 나간다 ([`Host::serial_tx`]).
//! 프레임 끝에 TDRE 가 1 이면 TEND 가 선다(TEI). TE 를 끄면 가던 프레임은 버려진다.
//! 수신: 보드가 프레임을 넣고([`Machine::sci_receive_byte`]) 전선이 프레임 시간 간격으로 하나씩 전달한다 (표 12.13):
//! RDRF 가 선 채 프레임이 끝나면 잃고 ORER, 프레임·패리티 오류는 RDR 로 옮기되 RDRF 는 세우지 않는다.
//! 멀티프로세서 형식에서는 MPB 를 SSR 에 잡고, MPIE 가 켜져 있으면 MPB = 0 인 프레임은 지나간다.
//! TXI = TIE & TDRE, RXI = RIE & RDRF, ERI = RIE & (ORER|FER|PER), TEI = TEIE & TEND.

use super::cpu::{EV_SCI_RX0, EV_SCI_TX0};
use super::intc::irq;
use super::{Host, Machine};

pub const BASE0: u32 = 0xFFFF_81A0;
pub const BASE1: u32 = 0xFFFF_81B0;
const SMR_CA: u8 = 0x80;
const SMR_CHR: u8 = 0x40;
const SMR_PE: u8 = 0x20;
const SMR_STOP: u8 = 0x08;
const SMR_MP: u8 = 0x04;
const SCR_TIE: u8 = 0x80;
const SCR_RIE: u8 = 0x40;
const SCR_TE: u8 = 0x20;
const SCR_RE: u8 = 0x10;
const SCR_MPIE: u8 = 0x08;
const SCR_TEIE: u8 = 0x04;
const SCR_CKE1: u8 = 0x02;
const SCR_CKE0: u8 = 0x01;
const SSR_TDRE: u8 = 0x80;
const SSR_RDRF: u8 = 0x40;
const SSR_ORER: u8 = 0x20;
const SSR_FER: u8 = 0x10;
const SSR_PER: u8 = 0x08;
const SSR_TEND: u8 = 0x04;
const SSR_MPB: u8 = 0x02;
const SSR_MPBT: u8 = 0x01;
const SSR_ERRORS: u8 = SSR_ORER | SSR_FER | SSR_PER;

/// 수신 대기줄 크기 (전선 위에서 기다리는 프레임 수). 넘치면 새 프레임은 버린다.
pub const RX_QUEUE: usize = 256;
const RXF_FER: u8 = 1;
const RXF_PER: u8 = 2;
const RXF_MPB: u8 = 4;

/// 직렬 포트 한 채널.
#[derive(Clone, Copy, Debug)]
pub struct Sci {
    base: u32,
    smr: u8,
    brr: u8,
    scr: u8,
    tdr: u8,
    ssr: u8,
    rdr: u8,
    flags_read: u8,
    ext_bit_states: u64,
    tsr: u8,
    tsr_mpb: bool,
    tx_end: u64,
    rx_buf: [u8; RX_QUEUE],
    rx_flag: [u8; RX_QUEUE],
    rx_head: usize,
    rx_len: usize,
    rx_end: u64,
    now: u64,
}

impl Sci {
    pub const fn new(ch: usize) -> Self {
        Sci {
            base: if ch == 0 { BASE0 } else { BASE1 },
            smr: 0,
            brr: 0xFF,
            scr: 0,
            tdr: 0xFF,
            ssr: SSR_TDRE | SSR_TEND,
            rdr: 0,
            flags_read: 0,
            ext_bit_states: 0,
            tsr: 0xFF,
            tsr_mpb: false,
            tx_end: 0,
            rx_buf: [0; RX_QUEUE],
            rx_flag: [0; RX_QUEUE],
            rx_head: 0,
            rx_len: 0,
            rx_end: 0,
            now: 0,
        }
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    /// 전선에서 기다리는 프레임 수.
    pub const fn rx_pending(&self) -> usize {
        self.rx_len
    }

    /// 외부 직렬 클록(SCK, CKE1 = 1)의 비트당 상태 수. 0 이면 안쪽 공식을 쓴다.
    pub fn set_external_bit_time(&mut self, states: u64) {
        self.ext_bit_states = states;
    }

    /// SCK 가 클록을 내보내는가 (표 12.9).
    pub const fn sck_output(&self) -> bool {
        self.scr & SCR_CKE1 == 0 && (self.smr & SMR_CA != 0 || self.scr & SCR_CKE0 != 0)
    }

    /// 비트 하나의 상태 수.
    pub const fn bit_states(&self) -> u64 {
        if self.scr & SCR_CKE1 != 0 && self.ext_bit_states != 0 {
            return self.ext_bit_states;
        }
        let n = 1u64 << (2 * (self.smr & 3) as u32);
        let base = if self.smr & SMR_CA != 0 { 4 } else { 32 };
        base * n * (self.brr as u64 + 1)
    }

    /// 프레임 하나의 상태 수.
    pub const fn frame_states(&self) -> u64 {
        if self.smr & SMR_CA != 0 {
            return 8 * self.bit_states();
        }
        let data = if self.smr & SMR_CHR != 0 { 7 } else { 8 };
        let extra = if self.smr & (SMR_MP | SMR_PE) != 0 { 1 } else { 0 };
        let stop = if self.smr & SMR_STOP != 0 { 2 } else { 1 };
        (1 + data + extra + stop) * self.bit_states()
    }

    const fn seven_bit(&self) -> bool {
        self.smr & SMR_CHR != 0 && self.smr & SMR_CA == 0
    }

    const fn mp_format(&self) -> bool {
        self.smr & SMR_MP != 0 && self.smr & SMR_CA == 0
    }

    /// 동기식에서 수신 오류 깃발이 서 있으면 송신이 멈춘다 (12.5.5).
    const fn tx_allowed(&self) -> bool {
        !(self.smr & SMR_CA != 0 && self.ssr & SSR_ERRORS != 0)
    }

    const fn tsr_busy(&self, now: u64) -> bool {
        self.tx_end != 0 && now < self.tx_end
    }

    fn rx_push(&mut self, byte: u8, flag: u8) {
        if self.rx_len >= RX_QUEUE {
            return;
        }
        let i = (self.rx_head + self.rx_len) % RX_QUEUE;
        self.rx_buf[i] = byte;
        self.rx_flag[i] = flag;
        self.rx_len += 1;
    }

    fn rx_pop(&mut self) -> (u8, u8) {
        let i = self.rx_head;
        self.rx_head = (self.rx_head + 1) % RX_QUEUE;
        self.rx_len -= 1;
        (self.rx_buf[i], self.rx_flag[i])
    }
}

impl Machine {
    pub(crate) fn sci_reset(&mut self, ch: usize) {
        self.cancel_event(EV_SCI_TX0 + ch);
        self.cancel_event(EV_SCI_RX0 + ch);
        let ext = self.sci[ch].ext_bit_states;
        self.sci[ch] = Sci::new(ch);
        self.sci[ch].ext_bit_states = ext;
        self.sci_update_requests(ch);
    }

    fn sci_update_requests(&mut self, ch: usize) {
        let s = self.sci[ch];
        let b = irq::ERI0 + 4 * ch;
        self.set_request(b + 2, s.scr & SCR_TIE != 0 && s.ssr & SSR_TDRE != 0);
        self.set_request(b + 1, s.scr & SCR_RIE != 0 && s.ssr & SSR_RDRF != 0);
        self.set_request(b, s.scr & SCR_RIE != 0 && s.ssr & SSR_ERRORS != 0);
        self.set_request(b + 3, s.scr & SCR_TEIE != 0 && s.ssr & SSR_TEND != 0);
    }

    fn sci_schedule_tx(&mut self, ch: usize, when: u64) {
        self.cancel_event(EV_SCI_TX0 + ch);
        self.schedule_event(EV_SCI_TX0 + ch, when);
    }

    fn sci_schedule_rx(&mut self, ch: usize, when: u64) {
        self.cancel_event(EV_SCI_RX0 + ch);
        self.schedule_event(EV_SCI_RX0 + ch, when);
    }

    /// 송신·수신 상태를 `now` 까지 맞춘다: 끝나는 시각이 지난 프레임을 마무리한다.
    fn sci_sync(&mut self, host: &mut dyn Host, ch: usize, now: u64) {
        if now < self.sci[ch].now {
            return;
        }
        self.sci[ch].now = now;
        if self.sci[ch].tx_end != 0 && now >= self.sci[ch].tx_end {
            let ended = self.sci[ch].tx_end;
            self.sci[ch].tx_end = 0;
            let (b, mpb) = (self.sci[ch].tsr, self.sci[ch].tsr_mpb);
            host.serial_tx(ch as u8, b, mpb, ended);
            self.apply_pins(host);
            // 프레임 끝에서 TDRE = 0 이면 이어서 보내고, 1 이면 TEND 가 서고 쉰다 (12.3.2 3단계).
            let s = self.sci[ch];
            if s.scr & SCR_TE != 0 && s.ssr & SSR_TDRE == 0 && s.tx_allowed() {
                self.sci_start_tx_frame(ch, ended);
            } else if s.ssr & SSR_TDRE != 0 {
                self.sci[ch].ssr |= SSR_TEND;
            }
        }
        while self.sci[ch].rx_end != 0 && now >= self.sci[ch].rx_end {
            let at = self.sci[ch].rx_end;
            self.sci_complete_rx_frame(ch, at);
        }
        self.sci_update_requests(ch);
    }

    /// TDR → TSR: 프레임이 `at` 에 시작하고 TDRE 는 1 로 돌아간다 (TXI).
    fn sci_start_tx_frame(&mut self, ch: usize, at: u64) {
        let s = &mut self.sci[ch];
        s.tsr = if s.seven_bit() { s.tdr & 0x7F } else { s.tdr };
        s.tsr_mpb = s.mp_format() && s.ssr & SSR_MPBT != 0;
        s.tx_end = at + s.frame_states();
        s.ssr |= SSR_TDRE;
        let end = s.tx_end;
        self.sci_schedule_tx(ch, end);
    }

    /// TE 가 켜져 있고 시프트 레지스터가 비어 있고 TDRE = 0 이면 프레임을 시작한다.
    fn sci_try_start_tx(&mut self, ch: usize, now: u64) {
        let s = &self.sci[ch];
        if s.scr & SCR_TE != 0 && s.ssr & SSR_TDRE == 0 && !s.tsr_busy(now) && s.tx_allowed() {
            self.sci_start_tx_frame(ch, now);
        }
    }

    fn sci_complete_rx_frame(&mut self, ch: usize, at: u64) {
        let s = &mut self.sci[ch];
        let (byte, flag) = s.rx_pop();
        let mut fer = flag & RXF_FER != 0;
        let mut per = flag & RXF_PER != 0;
        let mpb = flag & RXF_MPB != 0;
        if s.scr & SCR_RE != 0 {
            // RE = 0 이면 프레임은 지나가고 깃발과 RDR 은 그대로다 (12.2.6).
            if s.smr & SMR_CA != 0 {
                fer = false;
                per = false;
            } else if s.mp_format() || s.smr & SMR_PE == 0 {
                per = false;
            }
            let mp_bit = if s.smr & SMR_CA != 0 { false } else { mpb };
            let mut skip = false;
            if s.mp_format() {
                // MPB 는 프레임의 멀티프로세서 비트를 잡는다 (12.2.7).
                s.ssr = (s.ssr & !SSR_MPB) | if mp_bit { SSR_MPB } else { 0 };
                if s.scr & SCR_MPIE != 0 {
                    if mp_bit {
                        s.scr &= !SCR_MPIE;
                    } else {
                        skip = true; // 데이터 프레임은 지나간다
                    }
                }
            }
            if !skip {
                if s.ssr & SSR_ERRORS != 0 {
                    // 오류 깃발이 서 있는 동안은 받지 않지만 검사는 계속한다 (선 끊김이면 FER 가 다시 선다).
                    if fer {
                        s.ssr |= SSR_FER;
                    }
                    if per {
                        s.ssr |= SSR_PER;
                    }
                } else if s.ssr & SSR_RDRF != 0 {
                    // 표 12.13: 오버런, RSR 은 옮겨지지 않고 RDR 은 이전 값을 지킨다.
                    s.ssr |= SSR_ORER;
                    if fer {
                        s.ssr |= SSR_FER;
                    }
                    if per {
                        s.ssr |= SSR_PER;
                    }
                } else {
                    s.rdr = if s.seven_bit() { byte & 0x7F } else { byte };
                    if fer {
                        s.ssr |= SSR_FER;
                    }
                    if per {
                        s.ssr |= SSR_PER;
                    }
                    if !fer && !per {
                        s.ssr |= SSR_RDRF; // 표 12.11: 데이터는 옮기고 RDRF 는 깨끗할 때만
                    }
                }
            }
        }
        // 전선에 다음 프레임이 있으면 이 프레임 바로 뒤에 시작한다.
        s.rx_end = if s.rx_len == 0 { 0 } else { at + s.frame_states() };
        let end = s.rx_end;
        if end != 0 {
            self.sci_schedule_rx(ch, end);
        }
    }

    pub(crate) fn sci_event(&mut self, host: &mut dyn Host, ch: usize, now: u64) {
        self.sci_sync(host, ch, now);
    }

    /// RXD 에 프레임이 도착했다. 프레임은 줄을 서서 전선이 전달하듯 프레임 시간 간격으로 끝난다.
    /// `mpb` 는 멀티프로세서 비트, `framing_error` 는 정지 비트가 0 (선 끊김은 H'00 + 프레임 오류), `parity_error` 는 패리티 오류.
    pub fn sci_receive_byte(&mut self, host: &mut dyn Host, ch: usize, byte: u8, mpb: bool, framing_error: bool, parity_error: bool) {
        let ch = ch & 1;
        let now = self.cpu.cyc;
        self.sci_sync(host, ch, now);
        let flag = (framing_error as u8 * RXF_FER) | (parity_error as u8 * RXF_PER) | (mpb as u8 * RXF_MPB);
        self.sci[ch].rx_push(byte, flag);
        if self.sci[ch].rx_end == 0 {
            // 줄이 비어 있었다: 이 프레임이 지금 시작한다.
            let end = now + self.sci[ch].frame_states();
            self.sci[ch].rx_end = end;
            self.sci_schedule_rx(ch, end);
        }
    }

    /// 외부 직렬 클록의 비트 주기를 정한다 (CKE1 = 1).
    pub fn sci_set_external_bit_time(&mut self, ch: usize, states: u64) {
        self.sci[ch & 1].set_external_bit_time(states);
    }

    /// DMAC 이 TDR 에 값을 썼다: TDRE (와 TEND) 를 지운다 (12.2.7).
    pub(crate) fn sci_dma_wrote_tdr(&mut self, host: &mut dyn Host, ch: usize) {
        let now = self.cpu.cyc;
        self.sci_sync(host, ch, now);
        if self.sci[ch].scr & SCR_TE != 0 {
            self.sci[ch].ssr &= !(SSR_TDRE | SSR_TEND);
            self.sci_try_start_tx(ch, now);
        }
        self.sci_update_requests(ch);
    }

    /// DMAC 이 RDR 을 읽었다: RDRF 를 지운다.
    pub(crate) fn sci_dma_read_rdr(&mut self, host: &mut dyn Host, ch: usize) -> u8 {
        let now = self.cpu.cyc;
        self.sci_sync(host, ch, now);
        self.sci[ch].ssr &= !SSR_RDRF;
        self.sci_update_requests(ch);
        self.sci[ch].rdr
    }

    /// `now` 시각의 SSR 값.
    pub fn sci_ssr(&mut self, host: &mut dyn Host, ch: usize, now: u64) -> u8 {
        self.sci_sync(host, ch & 1, now);
        self.sci[ch & 1].ssr
    }

    pub(crate) fn sci_read8(&mut self, host: &mut dyn Host, ch: usize, addr: u32) -> u8 {
        let now = self.cpu.cyc;
        self.sci_sync(host, ch, now);
        let s = &mut self.sci[ch];
        match addr.wrapping_sub(s.base) {
            0 => s.smr,
            1 => s.brr,
            2 => s.scr,
            3 => s.tdr,
            4 => {
                s.flags_read |= s.ssr & 0xF8; // 1 로 보인 깃발은 지울 수 있게 된다
                s.ssr
            }
            5 => s.rdr,
            _ => 0xFF,
        }
    }

    pub(crate) fn sci_write8(&mut self, host: &mut dyn Host, ch: usize, addr: u32, v: u8) {
        let now = self.cpu.cyc;
        self.sci_sync(host, ch, now);
        match addr.wrapping_sub(self.sci[ch].base) {
            0 => self.sci[ch].smr = v,
            1 => self.sci[ch].brr = v,
            2 => {
                let old = self.sci[ch].scr;
                self.sci[ch].scr = v;
                if v & SCR_TE == 0 && old & SCR_TE != 0 {
                    // TE 1 → 0: 송신부는 상태와 상관없이 초기화된다 (12.5.4): 가던 프레임은 버려지고 TDRE·TEND 가 선다.
                    self.cancel_event(EV_SCI_TX0 + ch);
                    self.sci[ch].tx_end = 0;
                    self.sci[ch].ssr |= SSR_TDRE | SSR_TEND;
                }
                self.sci_update_requests(ch);
            }
            // TDRE 와 상관없이 쓸 수 있다 (기다리던 바이트는 덮어쓴다).
            3 => self.sci[ch].tdr = v,
            4 => {
                // TDRE RDRF ORER FER PER: 1 로 읽은 깃발에 0 을 쓰면 지워진다. TEND·MPB 는 읽기 전용, MPBT 는 보통 비트.
                let s = &mut self.sci[ch];
                let mut cleared = 0u8;
                let mut bit = 0x08u8;
                while bit != 0 {
                    if v & bit == 0 && s.flags_read & bit != 0 {
                        cleared |= bit;
                    }
                    bit <<= 1;
                }
                if s.scr & SCR_TE == 0 {
                    cleared &= !SSR_TDRE; // TE = 0 인 동안 TDRE 는 1 에 묶인다 (12.2.6)
                }
                s.ssr &= !cleared;
                s.flags_read &= !cleared;
                s.ssr = (s.ssr & !SSR_MPBT) | (v & SSR_MPBT);
                if cleared & SSR_TDRE != 0 {
                    s.ssr &= !SSR_TEND;
                }
                if cleared & (SSR_TDRE | SSR_ERRORS) != 0 {
                    self.sci_try_start_tx(ch, now);
                }
                self.sci_update_requests(ch);
            }
            _ => {}
        }
    }
}

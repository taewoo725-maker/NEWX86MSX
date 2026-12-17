// made in Kim.T.W. 수정일 : 2026-12-10
//! 직렬 통신 인터페이스 (원본 `sci.cpp`; H8/510 설명서 13장).
//!
//! 레지스터 (채널 1 은 H'FEC8, 채널 2 는 H'FED0): +0 SMR (리셋 H'04), +1 BRR (H'FF), +2 SCR (H'0C), +3 TDR (H'FF),
//! +4 SSR (H'87; 깃발은 1 로 읽은 뒤 0 을 쓰면 지워진다), +5 RDR (읽기 전용).
//!
//! 비트 시간(상태): 비동기 32 * 4^n * (N + 1), 동기 4 * 4^n * (N + 1). 한 프레임 = 시작 + 7/8 데이터 + 패리티 + 1/2 정지 (동기는 8비트).
//!
//! 송신: TDR 과 송신 시프트 레지스터가 이중 버퍼다. TE 가 켜진 채 TDRE 를 지우면 시프트 레지스터가 비는 즉시 적재된다
//! (TDRE 가 다시 1, TXI). 바이트는 프레임이 끝날 때 보드로 나간다 ([`Host::serial_tx`]). TE 를 처음 켜면 1 만 담긴 프레임 하나를 내보낸다.
//! 수신: 보드가 바이트를 넣고([`H8500::sci_receive_byte`]), 전선이 프레임 시간 간격으로 하나씩 전달한다.
//! RDRF 가 아직 선 채 프레임이 끝나면 ORER 로 잃는다. 프레임·패리티 오류는 FER/PER 를 세우고 RDR 는 갱신한다 (표 13-10).
//! TXI = TIE & TDRE, RXI = RIE & RDRF, ERI = RIE & (ORER|FER|PER).

use super::cpu::{EV_SCI_RX0, EV_SCI_TX0};
use super::intc::irq;
use super::regs::Layout;
use super::{Host, H8500};

pub const SMR_CA: u8 = 0x80;
pub const SMR_CHR: u8 = 0x40;
pub const SMR_PE: u8 = 0x20;
pub const SMR_OE: u8 = 0x10;
pub const SMR_STOP: u8 = 0x08;
pub const SCR_TIE: u8 = 0x80;
pub const SCR_RIE: u8 = 0x40;
pub const SCR_TE: u8 = 0x20;
pub const SCR_RE: u8 = 0x10;
pub const SCR_CKE1: u8 = 0x02;
pub const SCR_CKE0: u8 = 0x01;
pub const SSR_TDRE: u8 = 0x80;
pub const SSR_RDRF: u8 = 0x40;
pub const SSR_ORER: u8 = 0x20;
pub const SSR_FER: u8 = 0x10;
pub const SSR_PER: u8 = 0x08;

/// 수신 대기줄 크기 (전선 위에서 기다리는 프레임 수). 넘치면 새 프레임은 버린다.
pub const RX_QUEUE: usize = 256;

/// 직렬 포트 한 채널.
#[derive(Clone, Copy, Debug)]
pub struct Sci {
    base: u32,
    /// 첫 IRQ 원천 번호 (ERI, RXI, TXI 순)
    src: usize,
    smr: u8,
    brr: u8,
    scr: u8,
    tdr: u8,
    ssr: u8,
    rdr: u8,
    flags_read: u8,
    ext_bit_states: u64,
    tsr: u8,
    tsr_valid: bool,
    tx_end: u64,
    rx_buf: [u8; RX_QUEUE],
    /// 프레임 오류(1)·패리티 오류(2) 표시
    rx_flag: [u8; RX_QUEUE],
    rx_head: usize,
    rx_len: usize,
    rx_end: u64,
    now: u64,
}

impl Sci {
    pub const fn new(lay: &Layout, ch: usize) -> Self {
        Sci {
            base: lay.sci_base[ch],
            src: irq::SCI1_ERI + 3 * ch,
            smr: 0x04,
            brr: 0xFF,
            scr: 0x0C,
            tdr: 0xFF,
            ssr: 0x87,
            rdr: 0,
            flags_read: 0,
            ext_bit_states: 0,
            tsr: 0xFF,
            tsr_valid: false,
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
        let parity = if self.smr & SMR_PE != 0 { 1 } else { 0 };
        let stop = if self.smr & SMR_STOP != 0 { 2 } else { 1 };
        (1 + data + parity + stop) * self.bit_states()
    }

    const fn tsr_busy(&self, now: u64) -> bool {
        self.tx_end != 0 && now < self.tx_end
    }

    /// `ssr` 값 (SSR 의 아래 3비트는 1).
    pub const fn ssr(&self) -> u8 {
        self.ssr | 0x07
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

impl H8500 {
    fn sci_update_requests(&mut self, ch: usize) {
        let s = self.sci[ch];
        self.set_request(s.src + 2, s.scr & SCR_TIE != 0 && s.ssr & SSR_TDRE != 0);
        self.set_request(s.src + 1, s.scr & SCR_RIE != 0 && s.ssr & SSR_RDRF != 0);
        self.set_request(s.src, s.scr & SCR_RIE != 0 && s.ssr & (SSR_ORER | SSR_FER | SSR_PER) != 0);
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
            if self.sci[ch].tsr_valid {
                let b = self.sci[ch].tsr;
                host.serial_tx(ch as u8, b, ended);
                self.apply_pins(host);
            }
            self.sci[ch].tsr_valid = false;
            // 이어 보내기: 그 사이에 바이트가 쓰이고 TDRE 가 지워졌으면 프레임 경계에서 바로 시작한다.
            if self.sci[ch].scr & SCR_TE != 0 && self.sci[ch].ssr & SSR_TDRE == 0 {
                self.sci_start_tx_frame(ch, ended);
            }
        }
        while self.sci[ch].rx_end != 0 && now >= self.sci[ch].rx_end {
            let at = self.sci[ch].rx_end;
            self.sci_complete_rx_frame(host, ch, at);
        }
    }

    fn sci_start_tx_frame(&mut self, ch: usize, at: u64) {
        let s = &mut self.sci[ch];
        s.tsr = if s.smr & SMR_CHR != 0 && s.smr & SMR_CA == 0 { s.tdr & 0x7F } else { s.tdr };
        s.tsr_valid = true;
        s.tx_end = at + s.frame_states();
        s.ssr |= SSR_TDRE;
        let end = s.tx_end;
        self.sci_schedule_tx(ch, end);
        self.sci_update_requests(ch);
    }

    fn sci_complete_rx_frame(&mut self, host: &mut dyn Host, ch: usize, at: u64) {
        let (byte, flag) = self.sci[ch].rx_pop();
        let mut fer = flag & 1 != 0;
        let mut per = flag & 2 != 0;
        let mut hook = false;
        {
            let s = &mut self.sci[ch];
            if s.scr & SCR_RE != 0 {
                if s.smr & SMR_CA != 0 {
                    fer = false;
                    per = false;
                } else if s.smr & SMR_PE == 0 {
                    per = false;
                }
                if s.ssr & SSR_RDRF != 0 {
                    // 오버런: 수신 시프트 레지스터 내용은 옮겨지지 않는다.
                    s.ssr |= SSR_ORER;
                    if fer {
                        s.ssr |= SSR_FER;
                    }
                    if per {
                        s.ssr |= SSR_PER;
                    }
                } else {
                    s.rdr = if s.smr & SMR_CHR != 0 && s.smr & SMR_CA == 0 { byte & 0x7F } else { byte };
                    if fer || per {
                        if fer {
                            s.ssr |= SSR_FER;
                        }
                        if per {
                            s.ssr |= SSR_PER;
                        }
                    } else {
                        s.ssr |= SSR_RDRF;
                    }
                }
                hook = true;
            }
            // 전선에 다음 프레임이 있으면 이 프레임 바로 뒤에 시작한다.
            s.rx_end = if s.rx_len == 0 { 0 } else { at + s.frame_states() };
        }
        let end = self.sci[ch].rx_end;
        if end != 0 {
            self.sci_schedule_rx(ch, end);
        }
        self.sci_update_requests(ch);
        if hook {
            host.serial_rx_done(ch as u8);
            self.apply_pins(host);
        }
    }

    pub(crate) fn sci_event(&mut self, host: &mut dyn Host, ch: usize, now: u64) {
        self.sci_sync(host, ch, now);
    }

    pub(crate) fn sci_tx_event(&mut self, host: &mut dyn Host, ch: usize, _when: u64, now: u64) {
        self.sci_event(host, ch, now);
    }

    pub(crate) fn sci_rx_event(&mut self, host: &mut dyn Host, ch: usize, _when: u64, now: u64) {
        self.sci_event(host, ch, now);
    }

    /// RXD 에 바이트가 도착했다. 프레임은 줄을 서서 전선이 전달하듯 프레임 시간 간격으로 끝난다.
    /// `framing_error` 는 정지 비트가 0 (선 끊김은 H'00 + 프레임 오류), `parity_error` 는 패리티 비트가 틀림.
    pub fn sci_receive_byte(&mut self, host: &mut dyn Host, ch: usize, byte: u8, framing_error: bool, parity_error: bool) {
        let now = self.cpu.cycles;
        self.sci_sync(host, ch, now);
        let flag = framing_error as u8 | ((parity_error as u8) << 1);
        self.sci[ch].rx_push(byte, flag);
        if self.sci[ch].rx_end == 0 {
            // 줄이 비어 있었다: 이 프레임이 지금 시작한다.
            let end = now + self.sci[ch].frame_states();
            self.sci[ch].rx_end = end;
            self.sci_schedule_rx(ch, end);
        }
    }

    /// DTC 가 TDR 에 값을 썼다 (TDRE 를 지운다).
    pub(crate) fn sci_dtc_wrote_tdr(&mut self, host: &mut dyn Host, ch: usize, value: u8) {
        let now = self.cpu.cycles;
        self.sci_sync(host, ch, now);
        self.sci[ch].tdr = value;
        self.sci[ch].ssr &= !SSR_TDRE;
        if self.sci[ch].scr & SCR_TE != 0 && !self.sci[ch].tsr_busy(now) {
            self.sci_start_tx_frame(ch, now);
        }
        self.sci_update_requests(ch);
    }

    /// DTC 가 RDR 을 읽었다 (RDRF 를 지운다).
    pub(crate) fn sci_dtc_read_rdr(&mut self, ch: usize) -> u8 {
        self.sci[ch].ssr &= !SSR_RDRF;
        self.sci_update_requests(ch);
        self.sci[ch].rdr
    }

    /// `now` 시각의 SSR 값.
    pub fn sci_ssr(&mut self, host: &mut dyn Host, ch: usize, now: u64) -> u8 {
        self.sci_sync(host, ch, now);
        self.sci[ch].ssr | 0x07
    }

    pub(crate) fn sci_reset(&mut self, ch: usize) {
        self.cancel_event(EV_SCI_TX0 + ch);
        self.cancel_event(EV_SCI_RX0 + ch);
        let s = &mut self.sci[ch];
        s.smr = 0x04;
        s.brr = 0xFF;
        s.scr = 0x0C;
        s.tdr = 0xFF;
        s.ssr = 0x87;
        s.rdr = 0;
        s.flags_read = 0;
        s.tsr = 0xFF;
        s.tsr_valid = false;
        s.tx_end = 0;
        s.rx_head = 0;
        s.rx_len = 0;
        s.rx_end = 0;
        s.now = 0;
        self.sci_update_requests(ch);
    }

    pub(crate) fn sci_read8(&mut self, host: &mut dyn Host, ch: usize, addr: u32) -> u8 {
        let now = self.cpu.cycles;
        self.sci_sync(host, ch, now);
        let s = &mut self.sci[ch];
        match addr.wrapping_sub(s.base) {
            0 => s.smr | 0x04,
            1 => s.brr,
            2 => s.scr | 0x0C,
            3 => s.tdr,
            4 => {
                s.flags_read |= s.ssr & 0xF8;
                s.ssr | 0x07
            }
            5 => s.rdr,
            _ => 0xFF,
        }
    }

    pub(crate) fn sci_write8(&mut self, host: &mut dyn Host, ch: usize, addr: u32, v: u8) {
        let now = self.cpu.cycles;
        self.sci_sync(host, ch, now);
        let off = addr.wrapping_sub(self.sci[ch].base);
        match off {
            0 => self.sci[ch].smr = v | 0x04,
            1 => self.sci[ch].brr = v,
            2 => {
                let old = self.sci[ch].scr;
                self.sci[ch].scr = v | 0x0C;
                let scr = self.sci[ch].scr;
                if scr & SCR_TE != 0 && old & SCR_TE == 0 {
                    // TE 0 -> 1: 데이터 앞에 1 만 담긴 프레임 하나가 나간다.
                    self.sci[ch].tsr_valid = false;
                    let end = now + self.sci[ch].frame_states();
                    self.sci[ch].tx_end = end;
                    self.sci_schedule_tx(ch, end);
                } else if scr & SCR_TE == 0 && old & SCR_TE != 0 {
                    // TE 를 끄면 TDRE 가 선다. 시프트 레지스터는 프레임을 끝낸다.
                    self.sci[ch].ssr |= SSR_TDRE;
                }
                self.sci_update_requests(ch);
            }
            // TDRE 와 상관없이 쓸 수 있다 (기다리던 바이트는 덮어쓴다).
            3 => self.sci[ch].tdr = v,
            4 => {
                let s = &mut self.sci[ch];
                let mut cleared = 0u8;
                let mut bit = 0x08u8;
                while bit != 0 {
                    if v & bit == 0 && s.flags_read & bit != 0 {
                        cleared |= bit;
                    }
                    bit <<= 1;
                }
                s.ssr &= !cleared;
                s.flags_read &= !cleared;
                if cleared & SSR_TDRE != 0 && s.scr & SCR_TE != 0 && !s.tsr_busy(now) {
                    self.sci_start_tx_frame(ch, now);
                }
                self.sci_update_requests(ch);
            }
            _ => {}
        }
    }
}

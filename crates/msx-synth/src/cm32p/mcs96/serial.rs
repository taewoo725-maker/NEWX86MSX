// made in Kim.T.W. 수정일 : 2026-12-13
//! A/D 변환기와 직렬 포트 (원본 `periphAdcSerial.cpp` 이식).

use super::periph::IrqSrc;
use super::{Host, Mcs96, EV_ADC, EV_SERIAL};

impl Mcs96 {
    // --- A/D ----------------------------------------------------------------------------------

    /// 아날로그 입력 `ch`(0-7) 의 값(10비트, 넘으면 03FFh 로 자른다).
    pub fn set_analog_input(&mut self, ch: u8, v: u16) {
        if (ch as usize) < self.p.analog.len() {
            self.p.analog[ch as usize] = v.min(0x03FF);
        }
    }

    /// 변환 중인가.
    pub fn adc_busy(&self) -> bool {
        self.p.adc_busy
    }

    /// 시작 방식이 "트리거"일 때 HSO 등이 변환을 시작시킨다.
    pub(crate) fn start_adc(&mut self) {
        let channel = self.p.adc_command & 0x07;
        self.p.adc_sample = self.p.analog[channel as usize];
        self.p.adc_duration = if self.cpu.kb {
            if self.p.ioc2 & 0x10 != 0 { 91 } else { 158 }
        } else {
            88
        };
        self.p.adc_started = self.p_now();
        self.p.adc_busy = true;
        self.p.adc_result_low = (self.p.adc_result_low & 0xC0) | channel;
        self.reschedule_adc();
    }

    fn finish_adc(&mut self) {
        let channel = self.p.adc_command & 0x07;
        self.p.adc_result_low = channel | (((self.p.adc_sample & 0x03) as u8) << 6);
        self.p.adc_result_high = (self.p.adc_sample >> 2) as u8;
        self.p.adc_busy = false;
        self.request_interrupt(IrqSrc::Adc);
    }

    pub(crate) fn reschedule_adc(&mut self) {
        self.cancel_event(EV_ADC);
        if self.p.paused || !self.p.adc_busy {
            return;
        }
        let when = self.to_cpu_time(self.p.adc_started + self.p.adc_duration as u64);
        self.schedule_event(EV_ADC, when);
    }

    pub(crate) fn on_adc(&mut self) {
        if self.p.adc_busy {
            self.finish_adc();
        }
    }

    // --- 직렬 -----------------------------------------------------------------------------------

    /// 비트 하나의 길이(상태). 외부 클럭이면 0.
    fn serial_bit_period(&self) -> u64 {
        if self.p.baud_rate & 0x8000 == 0 {
            return 0;
        }
        let divisor = (self.p.baud_rate & 0x7FFF) as u64 + 1;
        let asynchronous = self.p.serial_control & 3 != 0;
        if self.cpu.kb {
            return divisor * if asynchronous { 16 } else { 2 };
        }
        let oscillator_clocks = divisor * if asynchronous { 64 } else { 4 };
        oscillator_clocks.div_ceil(3)
    }

    pub(crate) fn abort_serial(&mut self) {
        self.p.serial_tx_active = false;
        self.p.serial_tx_pending = false;
        self.cancel_event(EV_SERIAL);
        self.p.serial_status |= 0x08;
        self.p.serial_tx_line = true;
    }

    pub(crate) fn start_serial(&mut self, value: u8) {
        self.p.serial_status &= !0x08;
        if self.cpu.kb && self.p.serial_tx_active {
            self.p.serial_pending_tx = value;
            self.p.serial_tx_pending = true;
            return;
        }
        self.p.serial_tx = value;
        self.p.serial_tx_active = true;
        self.p.serial_tx_bit = 0;
        let mode = self.p.serial_control & 3;
        self.p.serial_stop_bit = if mode >= 2 {
            10
        } else if mode != 0 {
            9
        } else {
            8
        };
        self.p.serial_tx_line = if mode != 0 { false } else { (self.p.serial_tx & 1) != 0 };
        self.p.serial_external_count = 0;
        let now = self.p_now();
        self.reschedule_serial(now);
    }

    /// 비트 시간 하나(또는 외부 클럭 한 주기)가 지났다.
    fn advance_serial(&mut self, host: &mut dyn Host) {
        if !self.p.serial_tx_active {
            return;
        }
        let kb = self.cpu.kb;
        let mode = self.p.serial_control & 3;
        self.p.serial_tx_bit += 1;
        let bit = self.p.serial_tx_bit;
        if bit < self.p.serial_stop_bit {
            if mode == 0 {
                self.p.serial_tx_line = (self.p.serial_tx & (1u8 << bit)) != 0;
            } else if bit <= 8 && !(mode == 1 && (self.p.serial_control & 0x04) != 0 && bit == 8) {
                self.p.serial_tx_line = (self.p.serial_tx & (1u8 << (bit - 1))) != 0;
            } else {
                let data_mask: u8 = if mode == 1 { 0x7F } else { 0xFF };
                let parity = (self.p.serial_control & 0x04) != 0 && mode != 2;
                let mut ones: u8 = 0;
                let mut bits = self.p.serial_tx & data_mask;
                while bits != 0 {
                    ones += bits & 1;
                    bits >>= 1;
                }
                self.p.serial_tx_line = if parity { (ones & 1) != 0 } else { (self.p.serial_control & 0x10) != 0 };
            }
        } else if bit == self.p.serial_stop_bit {
            self.p.serial_tx_line = true;
            self.p.serial_control &= !0x10;
            self.p.serial_status |= 0x20;
            self.request_interrupt(IrqSrc::Serial);
            if kb {
                self.request_interrupt(IrqSrc::SerialTransmit);
            }
            host.serial_tx(self.p.serial_tx);
        } else if self.p.serial_tx_pending {
            self.p.serial_tx = self.p.serial_pending_tx;
            self.p.serial_tx_pending = false;
            self.p.serial_tx_bit = 0;
            self.p.serial_stop_bit = if mode >= 2 {
                10
            } else if mode != 0 {
                9
            } else {
                8
            };
            self.p.serial_tx_line = if mode != 0 { false } else { (self.p.serial_tx & 1) != 0 };
        } else {
            self.p.serial_tx_active = false;
            self.p.serial_status |= 0x08;
        }
    }

    pub(crate) fn reschedule_serial(&mut self, from: u64) {
        self.cancel_event(EV_SERIAL);
        if self.p.paused || !self.p.serial_tx_active {
            return;
        }
        let period = self.serial_bit_period();
        if period == 0 {
            return; // 외부 클럭
        }
        let when = self.to_cpu_time(from + period);
        self.schedule_event(EV_SERIAL, when);
    }

    pub(crate) fn on_serial(&mut self, when: u64, host: &mut dyn Host) {
        self.advance_serial(host);
        // 비트 클럭은 프레임을 넘고 대기 중인 다음 바이트로 넘어가도 위상을 지킨다.
        let from = when - self.p.paused_total;
        self.reschedule_serial(from);
    }

    /// 외부 직렬 클럭(보오율 레지스터 15번 비트가 0)의 한 주기.
    pub fn serial_clock_transition(&mut self, host: &mut dyn Host) {
        if !self.p.serial_tx_active || (self.p.baud_rate & 0x8000) != 0 {
            return;
        }
        let divisor = (self.p.baud_rate & 0x7FFF) as u32 + 1;
        let threshold = divisor * if (self.p.serial_control & 3) != 0 { 8 } else { 1 };
        self.p.serial_external_count += 1;
        if self.p.serial_external_count >= threshold {
            self.p.serial_external_count = 0;
            self.advance_serial(host);
        }
    }

    /// 직렬 한 프레임을 받았다(KB 에서는 9번 비트가 아홉째 데이터 비트).
    pub fn receive_serial_frame(&mut self, value: u16) {
        if self.cpu.kb && (self.p.serial_control & 0x08) == 0 {
            return;
        }
        if self.p.serial_rx_full {
            self.p.serial_status |= 0x04;
        }
        self.p.serial_rx = value as u8;
        self.p.serial_rx_full = true;
        let mode = self.p.serial_control & 3;
        if mode >= 2 && !(mode == 3 && (self.p.serial_control & 0x04) != 0) {
            if value & 0x100 != 0 {
                self.p.serial_status |= 0x80;
            } else {
                self.p.serial_status &= !0x80;
            }
        }
        if mode == 2 && (value & 0x100) == 0 {
            return;
        }
        self.p.serial_status |= 0x40;
        self.request_interrupt(IrqSrc::Serial);
        if self.cpu.kb {
            self.request_interrupt(IrqSrc::SerialReceive);
        }
    }

    /// 직렬 포트로 한 바이트가 들어왔다(MIDI 입력 등).
    pub fn receive_serial(&mut self, byte: u8) {
        self.receive_serial_frame(byte as u16);
    }

    /// 수신기가 켜져 있나 (SP_CON 의 REN). 꺼져 있으면 KB 는 들어온 바이트를 버린다.
    pub fn serial_receive_enabled(&self) -> bool {
        (self.p.serial_control & 0x08) != 0
    }

    /// 송신기가 동작 중인가.
    pub fn serial_tx_active(&self) -> bool {
        self.p.serial_tx_active
    }
}

// made in Kim.T.W. 수정일 : 2026-12-13
//! 온칩 주변장치 몸체: SFR 창, 인터럽트 우선순위, 포트, 전원 끄기 (원본 `periph.cpp`/`periph.hpp` 이식).
//!
//! SFR 은 레지스터 파일 02h-17h 에 있다(KB 는 WSR 로 세 창을 바꾼다). 이 블록이 인터럽트 대기·마스크를
//! 가지고 있고 CPU 는 [`Mcs96::arbitrate`] 로 물어본다. 시간 기반 장치(타이머1, A/D, 직렬, PWM, 감시)는
//! 상태 시계 위의 "게으른" 모델이고 각자 다음 변화 시각을 사건 표에 하나씩 올린다.
//! 원본의 콜백(포트 출력·PWM·HSO·직렬선 훅)은 CM-32P 가 쓰지 않아 뺐다. 직렬 송신 한 바이트 끝만 [`Host::serial_tx`] 로 알린다.

use super::{Mcs96, Variant};
use super::{EV_ADC, EV_PWM, EV_SERIAL, EV_TIMER1, EV_WATCHDOG};

/// 인터럽트 요청 번호(원본 `IrqSrc`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum IrqSrc {
    Timer = 0,
    Adc = 1,
    HsiData = 2,
    Hso = 3,
    Hsi0 = 4,
    SoftwareTimer = 5,
    Serial = 6,
    External0 = 7,
    // 아래는 80C196KB 만
    SerialTransmit = 8,
    SerialReceive = 9,
    HsiFifoFour = 10,
    Timer2Capture = 11,
    Timer2Overflow = 12,
    External1 = 13,
    HsiFifoFull = 14,
    Nmi = 15,
}

#[derive(Clone, Copy)]
pub(crate) struct HsiEntry {
    pub time: u16,
    pub events: u8,
}

#[derive(Clone, Copy)]
pub(crate) struct HsoEntry {
    pub time: u16,
    pub command: u8,
    pub active: bool,
}

const HSO_NONE: HsoEntry = HsoEntry { time: 0, command: 0, active: false };

/// 주변장치가 가진 값 전부.
pub(crate) struct Periph {
    pub paused: bool,
    pub paused_since: u64,
    pub paused_total: u64,

    // 인터럽트
    pub pending_low: u8,
    pub pending_high: u8,
    pub mask_high: u8,
    pub nmi_pending: bool,
    pub nmi_input: bool,
    pub external_input: [bool; 2],

    // 타이머
    pub timer1: u16,
    pub timer2: u16,
    pub timer2_capture: u16,
    pub timer1_presc: u8,
    pub timer1_synced: u64,
    pub timer2_clock_input: bool,
    pub timer2_reset_input: bool,
    pub timer2_up_down_input: bool,
    pub timer2_capture_input: bool,

    pub ioc0: u8,
    pub ioc1: u8,
    pub ioc2: u8,
    pub ios0: u8,
    pub ios1: u8,
    pub ios2: u8,

    // 포트
    pub port_input: [u8; 3],
    pub port_latch: [u8; 3],
    pub port_driven: [u8; 3],

    // A/D
    pub analog: [u16; 8],
    pub adc_command: u8,
    pub adc_result_low: u8,
    pub adc_result_high: u8,
    pub adc_sample: u16,
    pub adc_started: u64,
    pub adc_duration: u32,
    pub adc_busy: bool,

    // PWM
    pub pwm_shadow: u8,
    pub pwm_active: u8,
    pub pwm_counter: u8,
    pub pwm_presc: u8,
    pub pwm_synced: u64,
    pub pwm_output: bool,

    // KB 창 / HSI / HSO
    pub window_select: u8,
    pub window_control: u8,
    pub program_pulse_width: u8,
    pub hsi_mode: u8,
    pub hsi_input: [bool; 4],
    pub hsi_transition_count: [u8; 4],
    pub hsi_fifo: [HsiEntry; 8],
    pub hsi_count: u8,
    pub hsi_read_latch: u16,
    pub hsi_read_latch_valid: bool,
    pub hsi_status: u8,
    pub hso_time: u16,
    pub hso_command: u8,
    pub hso_cam: [HsoEntry; 8],
    pub hso_holding: HsoEntry,
    pub hso_holding_valid: bool,
    pub processing_hso: bool,

    // 직렬
    pub serial_rx: u8,
    pub serial_tx: u8,
    pub serial_pending_tx: u8,
    pub serial_control: u8,
    pub serial_status: u8,
    pub baud_rate: u16,
    pub baud_high_byte: bool,
    pub serial_rx_full: bool,
    pub serial_tx_active: bool,
    pub serial_tx_pending: bool,
    pub serial_tx_line: bool,
    pub serial_tx_bit: u8,
    pub serial_stop_bit: u8,
    pub serial_external_count: u32,

    // 감시 타이머
    pub watchdog: u8,
    pub watchdog_key: u8,
    pub watchdog_enabled: bool,
    pub watchdog_started: u64,
}

impl Periph {
    pub(crate) const fn new(_variant: Variant) -> Self {
        Periph {
            paused: false,
            paused_since: 0,
            paused_total: 0,
            pending_low: 0,
            pending_high: 0,
            mask_high: 0,
            nmi_pending: false,
            nmi_input: false,
            external_input: [false; 2],
            timer1: 0,
            timer2: 0,
            timer2_capture: 0,
            timer1_presc: 0,
            timer1_synced: 0,
            timer2_clock_input: false,
            timer2_reset_input: false,
            timer2_up_down_input: false,
            timer2_capture_input: false,
            ioc0: 0,
            ioc1: 0,
            ioc2: 0,
            ios0: 0,
            ios1: 0,
            ios2: 0,
            port_input: [0; 3],
            port_latch: [0; 3],
            port_driven: [0; 3],
            analog: [0; 8],
            adc_command: 0,
            adc_result_low: 0,
            adc_result_high: 0,
            adc_sample: 0,
            adc_started: 0,
            adc_duration: 0,
            adc_busy: false,
            pwm_shadow: 0,
            pwm_active: 0,
            pwm_counter: 0,
            pwm_presc: 0,
            pwm_synced: 0,
            pwm_output: false,
            window_select: 0,
            window_control: 0,
            program_pulse_width: 0,
            hsi_mode: 0,
            hsi_input: [false; 4],
            hsi_transition_count: [0; 4],
            hsi_fifo: [HsiEntry { time: 0, events: 0 }; 8],
            hsi_count: 0,
            hsi_read_latch: 0,
            hsi_read_latch_valid: false,
            hsi_status: 0,
            hso_time: 0,
            hso_command: 0,
            hso_cam: [HSO_NONE; 8],
            hso_holding: HSO_NONE,
            hso_holding_valid: false,
            processing_hso: false,
            serial_rx: 0,
            serial_tx: 0,
            serial_pending_tx: 0,
            serial_control: 0,
            serial_status: 0,
            baud_rate: 0,
            baud_high_byte: false,
            serial_rx_full: false,
            serial_tx_active: false,
            serial_tx_pending: false,
            serial_tx_line: true,
            serial_tx_bit: 0,
            serial_stop_bit: 0,
            serial_external_count: 0,
            watchdog: 0,
            watchdog_key: 0,
            watchdog_enabled: false,
            watchdog_started: 0,
        }
    }
}

impl Mcs96 {
    /// 주변장치 시간: 상태 시계. 전원 끄기 동안은 서 있는다.
    pub(crate) fn p_now(&self) -> u64 {
        (if self.p.paused { self.p.paused_since } else { self.cpu.cycles }) - self.p.paused_total
    }

    pub(crate) fn to_cpu_time(&self, p: u64) -> u64 {
        p + self.p.paused_total
    }

    pub(crate) fn update_irq(&mut self) {
        self.reeval_irq();
    }

    pub(crate) fn reset_sfrs(&mut self) {
        let kb = self.cpu.kb;
        self.cancel_event(EV_TIMER1);
        self.cancel_event(EV_ADC);
        self.cancel_event(EV_SERIAL);
        self.cancel_event(EV_PWM);
        self.cancel_event(EV_WATCHDOG);
        let p = &mut self.p;
        p.paused = false;
        p.paused_since = 0;
        p.paused_total = 0;
        let now = self.cpu.cycles;
        let p = &mut self.p;

        p.pending_low = 0;
        p.pending_high = 0;
        p.mask_high = 0;
        p.nmi_pending = false;
        p.nmi_input = false;
        p.external_input = [false; 2];
        p.hsi_input = [false; 4];
        p.hsi_transition_count = [0; 4];
        p.timer2_clock_input = false;
        p.timer2_reset_input = false;
        p.timer2_up_down_input = false;
        p.timer2_capture_input = false;

        p.timer1 = 0;
        p.timer2 = 0;
        p.timer2_capture = 0;
        p.timer1_presc = 0;
        p.timer1_synced = now;

        p.ioc0 = 0;
        p.ioc1 = if kb { 0x21 } else { 0x01 };
        p.ioc2 = 0;
        p.ios0 = 0;
        p.ios1 = 0;
        p.ios2 = 0;

        p.port_input = [0xFF; 3];
        p.port_latch = [0xFF; 3];
        p.port_latch[2] = 0xC1;
        p.analog = [0; 8];

        p.adc_command = 0;
        p.adc_result_low = if kb { 0xF0 } else { 0 };
        p.adc_result_high = if kb { 0x7F } else { 0 };
        p.adc_sample = 0;
        p.adc_started = 0;
        p.adc_duration = 0;
        p.adc_busy = false;

        p.pwm_shadow = 0;
        p.pwm_active = 0;
        p.pwm_counter = 0;
        p.pwm_presc = 0;
        p.pwm_synced = now;
        p.pwm_output = false;

        p.window_select = 0;
        p.window_control = 0;
        p.program_pulse_width = 0;
        p.hsi_mode = if kb { 0xFF } else { 0 };
        p.hsi_fifo = [HsiEntry { time: 0, events: 0 }; 8];
        p.hsi_count = 0;
        p.hsi_read_latch = 0;
        p.hsi_read_latch_valid = false;
        p.hsi_status = 0;
        p.hso_time = 0;
        p.hso_command = 0;
        p.hso_cam = [HSO_NONE; 8];
        p.hso_holding = HSO_NONE;
        p.hso_holding_valid = false;
        p.processing_hso = false;

        p.serial_rx = 0;
        p.serial_tx = 0;
        p.serial_pending_tx = 0;
        p.serial_control = if kb { 0x0B } else { 0 };
        p.serial_status = if kb { 0x08 } else { 0 };
        p.baud_rate = 0;
        p.baud_high_byte = false;
        p.serial_rx_full = false;
        p.serial_tx_active = false;
        p.serial_tx_pending = false;
        p.serial_tx_line = true;
        p.serial_tx_bit = 0;
        p.serial_stop_bit = 0;
        p.serial_external_count = 0;

        p.watchdog = 0;
        p.watchdog_key = 0;
        p.watchdog_enabled = false;
        p.watchdog_started = 0;

        self.reschedule_all();
        self.update_irq();
    }

    fn reschedule_all(&mut self) {
        self.reschedule_timer1();
        self.reschedule_adc();
        let now = self.p_now();
        self.reschedule_serial(now);
        self.reschedule_pwm();
        self.reschedule_watchdog();
    }

    // --- 전원 끄기: 블록의 시계가 선다 --------------------------------------------------------

    pub(crate) fn on_power_down(&mut self, entering: bool) {
        if entering {
            if self.p.paused {
                return;
            }
            let now = self.p_now();
            self.sync_timer1(now);
            self.sync_pwm(now);
            self.p.paused = true;
            self.p.paused_since = self.cpu.cycles;
            // 변환 중이던 것은 버린다.
            self.p.adc_busy = false;
            self.p.adc_result_low &= !0x08;
            self.cancel_event(EV_ADC);
            self.cancel_event(EV_TIMER1);
            self.cancel_event(EV_SERIAL);
            self.cancel_event(EV_PWM);
            self.cancel_event(EV_WATCHDOG);
            return;
        }
        if !self.p.paused {
            return;
        }
        self.p.paused_total += self.cpu.cycles - self.p.paused_since;
        self.p.paused = false;
        self.reschedule_all();
    }

    // --- SFR 창 ---------------------------------------------------------------------------

    pub(crate) fn read_sfr(&mut self, address: u8) -> u8 {
        let kb = self.cpu.kb;
        if kb && address == 0x14 {
            return self.p.window_select | self.p.window_control;
        }
        if !kb || self.p.window_select == 0 {
            return self.read_window0(address);
        }
        if self.p.window_select == 15 {
            return self.read_window15(address);
        }
        if self.p.window_select == 14 && address == 0x04 {
            return self.p.program_pulse_width;
        }
        0xFF
    }

    pub(crate) fn write_sfr(&mut self, address: u8, value: u8) {
        let kb = self.cpu.kb;
        if kb && address == 0x14 {
            let window = value & 0x0F;
            if window == 0 || window == 14 || window == 15 {
                self.p.window_select = window;
                self.p.window_control = value & 0xF0;
            }
            return;
        }
        if !kb || self.p.window_select == 0 {
            self.write_window0(address, value);
        } else if self.p.window_select == 15 {
            self.write_window15(address, value);
        } else if self.p.window_select == 14 && address == 0x04 {
            self.p.program_pulse_width = value;
        }
    }

    fn read_window0(&mut self, address: u8) -> u8 {
        let kb = self.cpu.kb;
        match address {
            0x02 => {
                let sampling = self.p.adc_busy && (self.p_now() - self.p.adc_started) >= 8;
                (self.p.adc_result_low & !0x08) | if sampling { 0x08 } else { 0 }
            }
            0x03 => self.p.adc_result_high,
            0x04 | 0x05 => self.read_hsi_time(address),
            0x06 => self.p.hsi_status,
            0x07 => {
                self.p.serial_rx_full = false;
                self.p.serial_rx
            }
            0x09 => self.p.pending_low,
            0x0A => self.timer1() as u8,
            0x0B => (self.timer1() >> 8) as u8,
            0x0C => self.p.timer2 as u8,
            0x0D => (self.p.timer2 >> 8) as u8,
            0x0E => self.read_port(0),
            0x0F => self.read_port(1),
            0x10 => self.read_port(2),
            0x11 => {
                let value = self.p.serial_status;
                self.p.serial_status &= if kb { 0x88 } else { 0x80 };
                value
            }
            0x12 => {
                if kb { self.p.pending_high } else { 0xFF }
            }
            0x13 => {
                if kb { self.p.mask_high & 0x7F } else { 0xFF }
            }
            0x15 => self.p.ios0,
            0x16 => {
                let value = self.p.ios1;
                self.p.ios1 &= 0xC0;
                value
            }
            0x17 if kb => {
                let value = self.p.ios2;
                self.p.ios2 = 0;
                value
            }
            _ => 0xFF,
        }
    }

    fn write_window0(&mut self, address: u8, value: u8) {
        let kb = self.cpu.kb;
        match address {
            0x02 => {
                self.p.adc_command = value & 0x0F;
                if value & 0x08 != 0 {
                    self.start_adc();
                }
            }
            0x03 => self.p.hsi_mode = value,
            0x04 => self.p.hso_time = (self.p.hso_time & 0xFF00) | value as u16,
            0x05 => {
                self.p.hso_time = (self.p.hso_time & 0x00FF) | ((value as u16) << 8);
                let now = self.p_now();
                self.sync_timer1(now);
                self.commit_hso_cam();
                self.reschedule_timer1();
            }
            0x06 => self.p.hso_command = value,
            0x07 => self.start_serial(value),
            0x09 => {
                self.p.pending_low = value;
                self.update_irq();
            }
            0x0A => {
                self.p.watchdog = value;
                if kb {
                    if self.p.watchdog_key == 0 && value == 0x1E {
                        self.p.watchdog_key = 1;
                    } else if self.p.watchdog_key == 1 && value == 0xE1 {
                        self.p.watchdog_enabled = true;
                        self.p.watchdog_started = self.p_now();
                        self.p.watchdog_key = 0;
                        self.reschedule_watchdog();
                    } else {
                        self.p.watchdog_key = 0;
                    }
                }
            }
            0x0B => {
                if kb {
                    if value & 0x80 != 0 {
                        self.clear_hso_cam();
                    }
                    let now = self.p_now();
                    self.sync_pwm(now);
                    self.p.ioc2 = value & 0x7F;
                    self.reschedule_pwm();
                    self.reschedule_timer1();
                }
            }
            0x0C => {
                if kb {
                    self.p.timer2 = (self.p.timer2 & 0xFF00) | value as u16;
                }
            }
            0x0D => {
                if kb {
                    self.p.timer2 = (self.p.timer2 & 0x00FF) | ((value as u16) << 8);
                    self.process_hso_matches(true);
                }
            }
            0x0E => {
                if !self.p.baud_high_byte {
                    self.p.baud_rate = (self.p.baud_rate & 0xFF00) | value as u16;
                } else {
                    self.p.baud_rate = (self.p.baud_rate & 0x00FF) | ((value as u16) << 8);
                }
                self.p.baud_high_byte = !self.p.baud_high_byte;
            }
            0x0F => {
                self.p.port_latch[1] = value;
                self.out_event(super::OUT_PORT1);
            }
            0x10 => {
                self.p.port_latch[2] = value & 0xE1;
                self.out_event(super::OUT_PORT2);
            }
            0x11 => {
                if (self.p.serial_control ^ value) & 3 != 0 {
                    self.abort_serial();
                }
                self.p.serial_control = value & 0x1F;
            }
            0x12 => {
                if kb {
                    self.p.pending_high = value;
                    self.update_irq();
                }
            }
            0x13 => {
                if kb {
                    self.p.mask_high = value & 0x7F;
                    self.update_irq();
                }
            }
            0x15 => self.write_ioc0(value),
            0x16 => {
                self.p.ioc1 = value;
                self.update_irq();
            }
            0x17 => {
                let now = self.p_now();
                self.sync_pwm(now);
                self.p.pwm_shadow = value;
                self.reschedule_pwm();
            }
            _ => {}
        }
    }

    fn read_window15(&mut self, address: u8) -> u8 {
        match address {
            0x02 => self.p.adc_command,
            0x03 => self.p.hsi_mode,
            0x04 => self.p.hso_time as u8,
            0x05 => (self.p.hso_time >> 8) as u8,
            0x06 => self.p.hso_command,
            0x07 => self.p.serial_tx,
            0x0A => (self.watchdog_counter() >> 8) as u8,
            0x0B => self.p.ioc2 | 0x80,
            0x0C => self.p.timer2_capture as u8,
            0x0D => (self.p.timer2_capture >> 8) as u8,
            0x11 => self.p.serial_control,
            0x15 => self.p.ioc0 | 0x02,
            0x16 => self.p.ioc1,
            0x17 => self.p.pwm_shadow,
            _ => 0xFF,
        }
    }

    fn hsi_first_or_new(&mut self) {
        if self.p.hsi_count == 0 {
            self.p.hsi_count = 1;
            self.p.hsi_fifo[0] = HsiEntry { time: 0, events: 0 };
        }
    }

    fn write_window15(&mut self, address: u8, value: u8) {
        match address {
            0x02 => self.p.adc_result_low = value,
            0x03 => self.p.adc_result_high = value,
            0x04 => {
                self.hsi_first_or_new();
                self.p.hsi_fifo[0].time = (self.p.hsi_fifo[0].time & 0xFF00) | value as u16;
                self.update_hsi_status();
            }
            0x05 => {
                self.hsi_first_or_new();
                self.p.hsi_fifo[0].time = (self.p.hsi_fifo[0].time & 0x00FF) | ((value as u16) << 8);
                self.update_hsi_status();
            }
            0x06 => {
                self.hsi_first_or_new();
                self.p.hsi_fifo[0].events = value & 0x55;
                self.update_hsi_status();
            }
            0x07 => self.p.serial_rx = value,
            0x0A => {
                let now = self.p_now();
                self.sync_timer1(now);
                self.p.timer1 = (self.p.timer1 & 0xFF00) | value as u16;
                self.p.timer1_presc = 0;
                self.reschedule_timer1();
            }
            0x0B => {
                let now = self.p_now();
                self.sync_timer1(now);
                self.p.timer1 = (self.p.timer1 & 0x00FF) | ((value as u16) << 8);
                self.p.timer1_presc = 0;
                self.reschedule_timer1();
            }
            0x0C => self.p.timer2_capture = (self.p.timer2_capture & 0xFF00) | value as u16,
            0x0D => self.p.timer2_capture = (self.p.timer2_capture & 0x00FF) | ((value as u16) << 8),
            0x11 => self.p.serial_status |= value & 0xFC,
            0x15 => {
                let changed = (self.p.ios0 ^ value) & 0x3F;
                self.set_hso_output(changed & !value, false);
                self.set_hso_output(changed & value, true);
            }
            0x16 => self.p.ios1 |= value & 0x3F,
            0x17 => self.p.ios2 |= value,
            _ => {}
        }
    }

    /// KB 의 둘째 PSW 낱말(INT_MASK1 + WSR). PUSHA/POPA 가 저장한다.
    pub(crate) fn aux_psw(&self) -> u16 {
        if self.cpu.kb {
            self.p.mask_high as u16 | (((self.p.window_select | self.p.window_control) as u16) << 8)
        } else {
            0
        }
    }

    pub(crate) fn set_aux_psw(&mut self, value: u16) {
        if !self.cpu.kb {
            return;
        }
        self.p.mask_high = (value & 0x7F) as u8;
        let wsr = (value >> 8) as u8;
        let window = wsr & 0x0F;
        if window == 0 || window == 14 || window == 15 {
            self.p.window_select = window;
            self.p.window_control = wsr & 0xF0;
        }
        self.update_irq();
    }

    // --- 인터럽트 ----------------------------------------------------------------------------

    /// 다음 경계에서 받아들일 요청이 있으면 돌려준다(PSW.I 는 부른 쪽이 본다).
    pub(crate) fn arbitrate(&self) -> Option<super::cpu::Irq> {
        use super::cpu::Irq;
        let kb = self.cpu.kb;
        if !kb && self.p.nmi_pending {
            return Some(Irq { vector: 0x0000, maskable: false, indirect: false, source: IrqSrc::Nmi as u8 });
        }
        // 명령 경계마다 묻고 거의 항상 보고할 게 없다: 가장 높은 요청을 찾기 전에 나간다.
        if kb && (self.p.pending_high & (self.p.mask_high | 0x80)) != 0 {
            let mut source = 15i32;
            while source >= 8 {
                let bit = 1u8 << (source - 8);
                let enabled = source == 15 || (self.p.mask_high & bit) != 0;
                if (self.p.pending_high & bit) != 0 && enabled {
                    return Some(Irq {
                        vector: (0x2030 + (source - 8) * 2) as u16,
                        maskable: source != 15,
                        indirect: true,
                        source: source as u8,
                    });
                }
                source -= 1;
            }
        }
        let enabled_low = self.p.pending_low & (self.cpu.psw as u8);
        if enabled_low == 0 {
            return None;
        }
        let mut source = 7i32;
        while source >= 0 {
            let bit = 1u8 << source;
            if enabled_low & bit != 0 {
                return Some(Irq { vector: (0x2000 + source * 2) as u16, maskable: true, indirect: true, source: source as u8 });
            }
            source -= 1;
        }
        None
    }

    pub(crate) fn acknowledge(&mut self, irq: super::cpu::Irq) {
        if irq.source < 8 {
            self.p.pending_low &= !(1u8 << irq.source);
        } else if irq.source < 16 && self.cpu.kb {
            self.p.pending_high &= !(1u8 << (irq.source - 8));
        } else if irq.source == IrqSrc::Nmi as u8 {
            self.p.nmi_pending = false;
        }
        self.update_irq();
    }

    /// 주변장치 쪽에서 인터럽트를 요청한다.
    pub fn request_interrupt(&mut self, source: IrqSrc) {
        let s = source as u8;
        if s < 8 {
            self.p.pending_low |= 1u8 << s;
        } else if self.cpu.kb {
            self.p.pending_high |= 1u8 << (s - 8);
        } else if source == IrqSrc::Nmi {
            self.p.nmi_pending = true;
        }
        self.update_irq();
    }

    /// 외부 인터럽트 핀 `n`(0 = EXTINT) 의 전압 높낮이.
    pub fn set_external_interrupt_input(&mut self, n: u8, level: bool) {
        let line = n as usize;
        if line >= 2 {
            return;
        }
        let rising = !self.p.external_input[line] && level;
        self.p.external_input[line] = level;
        if !rising {
            return;
        }
        if !self.cpu.kb {
            if line == 0 && (self.p.ioc1 & 0x02) == 0 {
                self.request_interrupt(IrqSrc::External0);
            }
            return;
        }
        if line == 0 {
            if self.p.ioc1 & 0x02 != 0 {
                self.wake();
                self.request_interrupt(IrqSrc::External0);
            }
        } else {
            if self.cpu.power_down && (self.p.ioc1 & 0x02) != 0 {
                return;
            }
            self.wake();
            self.request_interrupt(IrqSrc::External1);
            if self.p.ioc1 & 0x02 == 0 {
                self.request_interrupt(IrqSrc::External0);
            }
        }
    }

    /// NMI 핀.
    pub fn set_nmi_input(&mut self, level: bool) {
        if !self.cpu.power_down && !self.p.nmi_input && level {
            if self.cpu.kb {
                self.request_interrupt(IrqSrc::Nmi);
            } else {
                self.p.nmi_pending = true;
                self.update_irq();
            }
        }
        self.p.nmi_input = level;
    }

    // --- 포트 ------------------------------------------------------------------------------------

    fn read_port(&self, port: usize) -> u8 {
        let p = &self.p;
        if port == 0 {
            return p.port_input[0];
        }
        if port == 2 && !self.cpu.kb {
            // NMOS 8x9x 는 EXTINT 가 래치와 상관없이 P2.2 읽기에 섞여 나온다.
            let multiplexed = if p.external_input[0] { 0x1E } else { 0x1A };
            return (p.port_input[2] | 0x25) & (p.port_latch[2] | multiplexed);
        }
        if port == 2 {
            return (p.port_latch[2] & 0x21) | (p.port_input[2] & 0x1E) | (p.port_input[2] & p.port_latch[2] & 0xC0);
        }
        (p.port_input[port] & p.port_latch[port] & !p.port_driven[port]) | (p.port_input[port] & p.port_driven[port])
    }

    /// 포트 `port`(0-2) 핀에 걸린 값.
    pub fn set_port_input(&mut self, port: u8, v: u8) {
        let port = port as usize;
        if port >= 3 {
            return;
        }
        if self.cpu.kb && port == 2 && (self.p.port_input[2] & 0x80) == 0 && (v & 0x80) != 0 {
            self.p.timer2_capture = self.p.timer2;
            self.request_interrupt(IrqSrc::Timer2Capture);
        }
        self.p.port_input[port] = v;
        if port == 2 {
            self.p.timer2_up_down_input = (v & 0x40) != 0;
        }
    }

    /// 핀이 래치를 이기는 보드(P1 의 플립플롭 등)에서 그 비트를 "구동됨"으로 표시한다.
    pub fn set_port_driven_mask(&mut self, port: u8, mask: u8) {
        if (port as usize) < 3 {
            self.p.port_driven[port as usize] = mask;
        }
    }

    /// 포트의 출력 래치 값.
    pub fn port_output(&self, port: u8) -> u8 {
        if (port as usize) < 3 { self.p.port_latch[port as usize] } else { 0xFF }
    }

    /// 대기 중인 인터럽트 요청(낮은 바이트 / 높은 바이트, 높은 쪽은 KB).
    pub fn interrupt_pending_low(&self) -> u8 {
        self.p.pending_low
    }

    pub fn interrupt_pending_high(&self) -> u8 {
        self.p.pending_high
    }

    /// 전원 끄기(IDLPD #2) 상태인가.
    pub fn power_down(&self) -> bool {
        self.cpu.power_down
    }

    /// HSO 출력 6핀의 현재 값.
    pub fn hso_output(&self) -> u8 {
        self.p.ios0 & 0x3F
    }
}

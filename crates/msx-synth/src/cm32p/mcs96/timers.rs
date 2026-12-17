// made in Kim.T.W. 수정일 : 2026-12-13
//! 타이머1 / HSO / HSI / PWM / 감시 타이머 (원본 `periphTimers.cpp` 이식).

use super::periph::{HsiEntry, HsoEntry, IrqSrc};
use super::{Mcs96, EV_PWM, EV_TIMER1, EV_WATCHDOG};

/// 타이머1 은 여덟 상태에 하나씩 올라간다.
const TIMER1_DIVIDER: u64 = 8;
const HSO_NONE: HsoEntry = HsoEntry { time: 0, command: 0, active: false };

impl Mcs96 {
    // --- 타이머1 / HSO ----------------------------------------------------------------------

    /// 타이머1 을 0 으로 감기게 하는 틱, 또는 CAM 항목에 처음 닿는 틱까지의 수.
    fn ticks_to_next_timer1_event(&self) -> u32 {
        let mut best = 0x10000u32 - self.p.timer1 as u32;
        for e in self.p.hso_cam.iter() {
            if !e.active || (e.command & 0x40) != 0 {
                continue; // 타이머2 기준 항목은 타이머2 틱에서
            }
            let mut d = e.time.wrapping_sub(self.p.timer1) as u32;
            if d == 0 {
                d = 0x10000;
            }
            best = best.min(d);
        }
        best
    }

    pub(crate) fn sync_timer1(&mut self, now: u64) {
        if now <= self.p.timer1_synced {
            return;
        }
        let elapsed = now - self.p.timer1_synced;
        self.p.timer1_synced = now;
        let scaled = self.p.timer1_presc as u64 + elapsed;
        let mut increments = scaled / TIMER1_DIVIDER;
        self.p.timer1_presc = (scaled % TIMER1_DIVIDER) as u8;
        while increments != 0 {
            let k = increments.min(self.ticks_to_next_timer1_event() as u64);
            self.p.timer1 = self.p.timer1.wrapping_add(k as u16);
            increments -= k;
            if self.p.timer1 == 0 {
                self.timer1_overflow();
            }
            self.process_hso_matches(false);
        }
    }

    pub(crate) fn reschedule_timer1(&mut self) {
        self.cancel_event(EV_TIMER1);
        if self.p.paused {
            return;
        }
        let t = self.p.timer1_synced + self.ticks_to_next_timer1_event() as u64 * TIMER1_DIVIDER - self.p.timer1_presc as u64;
        let when = self.to_cpu_time(t);
        self.schedule_event(EV_TIMER1, when);
    }

    pub(crate) fn on_timer1(&mut self) {
        let now = self.p_now();
        self.sync_timer1(now);
        self.reschedule_timer1();
    }

    fn timer1_overflow(&mut self) {
        self.p.ios1 |= 0x20;
        if self.p.ioc1 & 0x04 != 0 {
            self.request_interrupt(IrqSrc::Timer);
        }
    }

    fn timer2_overflow(&mut self) {
        self.p.ios1 |= 0x10;
        if self.p.ioc1 & 0x08 != 0 {
            self.request_interrupt(IrqSrc::Timer);
        }
        if self.cpu.kb {
            self.request_interrupt(IrqSrc::Timer2Overflow);
        }
    }

    fn timer2_counts_down(&self) -> bool {
        self.cpu.kb && (self.p.ioc2 & 0x02) != 0 && self.p.timer2_up_down_input
    }

    /// 타이머2 의 틱 한 번(보드가 선택된 전이마다 한 번 부른다).
    pub fn timer2_clock_transition(&mut self) {
        let old = self.p.timer2;
        let wide = self.p.ioc2 & 0x20 != 0;
        if self.timer2_counts_down() {
            self.p.timer2 = self.p.timer2.wrapping_sub(1);
            if (wide && old == 0x8000) || (!wide && old == 0) {
                self.timer2_overflow();
            }
        } else {
            self.p.timer2 = self.p.timer2.wrapping_add(1);
            if (wide && old == 0x7FFF) || (!wide && old == 0xFFFF) {
                self.timer2_overflow();
            }
        }
        self.process_hso_matches(true);
    }

    pub(crate) fn timer2_reset_event(&mut self) {
        self.p.timer2 = 0;
        self.process_hso_matches(true);
    }

    pub(crate) fn write_ioc0(&mut self, value: u8) {
        if value & 0x02 != 0 {
            self.timer2_reset_event();
        }
        self.p.ioc0 = value & !0x02;
    }

    pub fn set_timer2_clock_input(&mut self, level: bool, host: &mut dyn super::Host) {
        if self.p.timer2_clock_input == level {
            return;
        }
        self.p.timer2_clock_input = level;
        if !self.cpu.power_down && (self.p.ioc0 & 0x80) == 0 {
            self.timer2_clock_transition();
        }
        if level {
            self.serial_clock_transition(host);
        }
    }

    pub fn set_timer2_reset_input(&mut self, level: bool) {
        if !self.cpu.power_down && !self.p.timer2_reset_input && level && (self.p.ioc0 & 0x28) == 0x08 {
            self.timer2_reset_event();
        }
        self.p.timer2_reset_input = level;
    }

    pub fn set_timer2_up_down_input(&mut self, level: bool) {
        self.p.timer2_up_down_input = level;
        if level {
            self.p.port_input[2] |= 0x40;
        } else {
            self.p.port_input[2] &= !0x40;
        }
    }

    pub fn set_timer2_capture_input(&mut self, level: bool) {
        if self.cpu.kb && !self.cpu.power_down && !self.p.timer2_capture_input && level {
            self.p.timer2_capture = self.p.timer2;
            self.request_interrupt(IrqSrc::Timer2Capture);
        }
        self.p.timer2_capture_input = level;
    }

    pub(crate) fn commit_hso_cam(&mut self) {
        for i in 0..self.p.hso_cam.len() {
            if self.p.hso_cam[i].active {
                continue;
            }
            self.p.hso_cam[i] = HsoEntry { time: self.p.hso_time, command: self.p.hso_command, active: true };
            if self.p.hso_cam.iter().all(|e| e.active) {
                self.p.ios0 |= 0x40;
            }
            return;
        }
        self.p.hso_holding = HsoEntry { time: self.p.hso_time, command: self.p.hso_command, active: true };
        self.p.hso_holding_valid = true;
        self.p.ios0 |= 0xC0;
    }

    pub(crate) fn clear_hso_cam(&mut self) {
        self.p.hso_cam = [HSO_NONE; 8];
        self.p.hso_holding = HSO_NONE;
        self.p.hso_holding_valid = false;
        self.p.ios0 &= 0x3F;
    }

    pub(crate) fn process_hso_matches(&mut self, timer2: bool) {
        if self.p.processing_hso {
            return;
        }
        self.p.processing_hso = true;
        let mut matches = [false; 8];
        let cmp = if timer2 { self.p.timer2 } else { self.p.timer1 };
        for (i, m) in matches.iter_mut().enumerate() {
            let e = &self.p.hso_cam[i];
            *m = e.active && (((e.command & 0x40) != 0) == timer2) && e.time == cmp;
        }
        for (i, m) in matches.iter().enumerate() {
            if *m {
                self.trigger_hso(i);
            }
        }
        self.p.processing_hso = false;
    }

    fn trigger_hso(&mut self, slot: usize) {
        if slot >= self.p.hso_cam.len() || !self.p.hso_cam[slot].active {
            return;
        }
        let kb = self.cpu.kb;
        let command = self.p.hso_cam[slot].command;
        let locked = kb && (command & 0x80) != 0 && (self.p.ioc2 & 0x40) != 0;
        if !locked {
            self.p.hso_cam[slot].active = false;
            self.p.ios0 &= !0x40;
        }
        let action = command & 0x0F;
        if action <= 5 {
            if kb {
                self.p.ios2 |= 1u8 << action;
            }
            self.set_hso_output(1u8 << action, (command & 0x20) != 0);
        } else if action == 6 || action == 7 {
            let mask = if action == 6 { 0x03 } else { 0x0C };
            if kb {
                self.p.ios2 |= mask;
            }
            self.set_hso_output(mask, (command & 0x20) != 0);
        } else if (8..=11).contains(&action) {
            self.p.ios1 |= 1u8 << (action & 3);
        } else if action == 14 {
            if kb {
                self.p.ios2 |= 0x40;
            }
            self.timer2_reset_event();
        } else if action == 15 {
            if kb {
                self.p.ios2 |= 0x80;
            }
            self.start_adc();
        }
        if command & 0x10 != 0 {
            self.request_interrupt(if command & 0x08 != 0 { IrqSrc::SoftwareTimer } else { IrqSrc::Hso });
        }
        if !locked {
            self.transfer_hso_holding();
        }
    }

    pub(crate) fn set_hso_output(&mut self, mask: u8, state: bool) {
        let before = self.p.ios0;
        if state {
            self.p.ios0 |= mask & 0x3F;
        } else {
            self.p.ios0 &= !(mask & 0x3F);
        }
        if self.p.ios0 != before {
            self.out_event(super::OUT_HSO);
        }
    }

    fn transfer_hso_holding(&mut self) {
        if !self.p.hso_holding_valid {
            return;
        }
        for i in 0..self.p.hso_cam.len() {
            if self.p.hso_cam[i].active {
                continue;
            }
            self.p.hso_cam[i] = self.p.hso_holding;
            self.p.hso_cam[i].active = true;
            self.p.hso_holding = HSO_NONE;
            self.p.hso_holding_valid = false;
            self.p.ios0 &= !0x80;
            if self.p.hso_cam.iter().all(|e| e.active) {
                self.p.ios0 |= 0x40;
            }
            return;
        }
    }

    // --- HSI ------------------------------------------------------------------------------------

    /// HSI 핀 `n`(0-3) 의 전압 높낮이.
    pub fn set_hsi_input(&mut self, n: u8, level: bool) {
        let pin = n as usize;
        if pin >= 4 || self.p.hsi_input[pin] == level {
            return;
        }
        self.p.hsi_input[pin] = level;
        let state_bit = 2u8 << (pin * 2);
        if level {
            self.p.hsi_status |= state_bit;
        } else {
            self.p.hsi_status &= !state_bit;
        }
        if self.cpu.power_down {
            return;
        }
        if pin == 0 && level {
            self.request_interrupt(IrqSrc::Hsi0);
            if (self.p.ioc0 & 0x28) == 0x28 {
                self.timer2_reset_event();
            }
        }
        if pin == 1 && (self.p.ioc0 & 0x80) != 0 {
            self.timer2_clock_transition();
        }
        if (self.p.ioc0 & (1u8 << (pin * 2))) == 0 {
            return;
        }
        let mode = (self.p.hsi_mode >> (pin * 2)) & 3;
        let mut capture = (mode == 1 && level) || (mode == 2 && !level) || mode == 3;
        if mode == 0 && level {
            self.p.hsi_transition_count[pin] = (self.p.hsi_transition_count[pin] + 1) & 7;
            capture = self.p.hsi_transition_count[pin] == 0;
        }
        if capture {
            self.push_hsi(pin);
        }
    }

    fn push_hsi(&mut self, pin: usize) {
        let now = self.p_now();
        self.sync_timer1(now);
        let event = 1u8 << (pin * 2);
        let count = self.p.hsi_count as usize;
        if count != 0 && self.p.hsi_fifo[count - 1].time == self.p.timer1 {
            self.p.hsi_fifo[count - 1].events |= event;
            self.update_hsi_status();
            return;
        }
        if count == self.p.hsi_fifo.len() {
            return;
        }
        let old_count = self.p.hsi_count;
        self.p.hsi_fifo[count] = HsiEntry { time: self.p.timer1, events: event };
        self.p.hsi_count += 1;
        self.update_hsi_status();
        if old_count == 0 && (self.p.ioc1 & 0x80) == 0 {
            self.request_interrupt(IrqSrc::HsiData);
        }
        if self.cpu.kb && old_count < 5 && self.p.hsi_count >= 5 {
            self.request_interrupt(IrqSrc::HsiFifoFour);
        }
        if old_count < 7 && self.p.hsi_count >= 7 {
            if self.cpu.kb {
                self.request_interrupt(IrqSrc::HsiFifoFull);
            }
            if self.p.ioc1 & 0x80 != 0 {
                self.request_interrupt(IrqSrc::HsiData);
            }
        }
    }

    fn pop_hsi(&mut self) {
        if self.p.hsi_count == 0 {
            return;
        }
        let refill = self.p.hsi_count > 1;
        for i in 1..self.p.hsi_count as usize {
            self.p.hsi_fifo[i - 1] = self.p.hsi_fifo[i];
        }
        self.p.hsi_count -= 1;
        self.update_hsi_status();
        if refill && (self.p.ioc1 & 0x80) == 0 {
            self.request_interrupt(IrqSrc::HsiData);
        }
    }

    pub(crate) fn update_hsi_status(&mut self) {
        let events = if self.p.hsi_count != 0 { self.p.hsi_fifo[0].events } else { 0 };
        self.p.hsi_status = (self.p.hsi_status & 0xAA) | events;
        if self.p.hsi_count != 0 {
            self.p.ios1 |= 0x80;
        } else {
            self.p.ios1 &= !0x80;
        }
        if self.p.hsi_count >= 7 {
            self.p.ios1 |= 0x40;
        } else {
            self.p.ios1 &= !0x40;
        }
    }

    pub(crate) fn read_hsi_time(&mut self, address: u8) -> u8 {
        if !self.p.hsi_read_latch_valid {
            if self.p.hsi_count == 0 {
                return 0xFF;
            }
            self.p.hsi_read_latch = self.p.hsi_fifo[0].time;
            self.p.hsi_read_latch_valid = true;
        }
        if address == 0x04 {
            return self.p.hsi_read_latch as u8;
        }
        let value = (self.p.hsi_read_latch >> 8) as u8;
        self.p.hsi_read_latch_valid = false;
        self.pop_hsi();
        value
    }

    // --- PWM -------------------------------------------------------------------------------------

    fn pwm_divider(&self) -> u64 {
        if self.cpu.kb && (self.p.ioc2 & 0x04) != 0 { 2 } else { 1 }
    }

    pub(crate) fn sync_pwm(&mut self, now: u64) {
        if now <= self.p.pwm_synced {
            return;
        }
        let elapsed = now - self.p.pwm_synced;
        self.p.pwm_synced = now;
        let divider = self.pwm_divider();
        let scaled = self.p.pwm_presc as u64 + elapsed;
        let increments = scaled / divider;
        self.p.pwm_presc = (scaled % divider) as u8;
        if increments == 0 {
            return;
        }
        // 8비트 카운터가 한 바퀴 돌 때마다 듀티를 그림자에서 다시 읽고 출력을 올린다. 듀티에 닿으면 내린다.
        // 마지막 한 바퀴만 상태에 영향을 준다.
        let begin = self.p.pwm_counter as u64;
        let end = begin + increments;
        self.p.pwm_counter = end as u8;
        if end >= 0x100 {
            self.p.pwm_active = self.p.pwm_shadow;
            self.p.pwm_output = self.p.pwm_active != 0 && self.p.pwm_counter < self.p.pwm_active;
        } else if (self.p.pwm_active as u64) > begin && (self.p.pwm_active as u64) <= end {
            self.p.pwm_output = false;
        }
    }

    /// 듣는 쪽(훅)이 없으니, 새 듀티를 잡는 한 바퀴 시각만 대기 중일 때 사건으로 올린다.
    pub(crate) fn reschedule_pwm(&mut self) {
        self.cancel_event(EV_PWM);
        if self.p.paused {
            return;
        }
        let divider = self.pwm_divider();
        if self.p.pwm_shadow != self.p.pwm_active {
            let ticks = 0x100u64 - self.p.pwm_counter as u64;
            let when = self.to_cpu_time(self.p.pwm_synced + ticks * divider - self.p.pwm_presc as u64);
            self.schedule_event(EV_PWM, when);
        }
    }

    pub(crate) fn on_pwm(&mut self) {
        let now = self.p_now();
        self.sync_pwm(now);
        self.reschedule_pwm();
    }

    /// PWM 출력 핀(IOC1.0 이 켜져 있어야 한다).
    pub fn pwm_output(&mut self) -> bool {
        let now = self.p_now();
        self.sync_pwm(now);
        (self.p.ioc1 & 0x01) != 0 && self.p.pwm_output
    }

    pub fn pwm_counter(&mut self) -> u8 {
        let now = self.p_now();
        self.sync_pwm(now);
        self.p.pwm_counter
    }

    /// 지금 쓰이는 PWM 듀티(0-255). 보드가 아날로그 쪽 VCA 를 계산할 때 쓴다.
    pub fn pwm_duty(&mut self) -> u8 {
        let now = self.p_now();
        self.sync_pwm(now);
        self.p.pwm_active
    }

    // --- 감시 타이머 (KB) --------------------------------------------------------------------------

    pub(crate) fn watchdog_counter(&self) -> u32 {
        if !self.p.watchdog_enabled {
            return 0;
        }
        (self.p_now() - self.p.watchdog_started).min(0xFFFF) as u32
    }

    pub(crate) fn reschedule_watchdog(&mut self) {
        self.cancel_event(EV_WATCHDOG);
        if self.p.paused || !self.cpu.kb || !self.p.watchdog_enabled {
            return;
        }
        let when = self.to_cpu_time(self.p.watchdog_started + 0x10000);
        self.schedule_event(EV_WATCHDOG, when);
    }

    pub(crate) fn on_watchdog(&mut self) {
        if !self.p.watchdog_enabled {
            return;
        }
        // 감시 타이머가 넘치면 칩 안쪽은 모두 리셋과 같다.
        self.reset();
    }

    // --- 읽기 전용 확인 ------------------------------------------------------------------------------

    /// 타이머1 의 지금 값.
    pub fn timer1(&mut self) -> u16 {
        let now = self.p_now();
        self.sync_timer1(now);
        self.p.timer1
    }

    pub fn timer2(&self) -> u16 {
        self.p.timer2
    }

    pub fn timer2_capture(&self) -> u16 {
        self.p.timer2_capture
    }

    pub fn hsi_fifo_count(&self) -> u32 {
        self.p.hsi_count as u32
    }

    pub fn watchdog_enabled(&self) -> bool {
        self.p.watchdog_enabled
    }
}

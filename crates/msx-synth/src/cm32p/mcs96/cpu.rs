// made in Kim.T.W. 수정일 : 2026-12-13
//! CPU 몸체: 레지스터 파일, 인터럽트 진입, 실행 반복, 사건 처리 (원본 `cpu.cpp`, `machine.hpp`, `sched.hpp`, `core.hpp`).
//!
//! 실행은 "조각(slice)" 단위다. 조각은 정해진 시각까지(또는 인터럽트·재우기 같은 멈춤 조건이 생길 때까지)
//! 명령을 이어서 실행하고 명령 경계에서 끝난다. 사건은 조각이 끝난 경계에서 처리한다.

use super::decode::{self, OP_UNFILLED};
use super::{
    Host, Mcs96, EV_ADC, EV_COUNT, EV_PWM, EV_SERIAL, EV_TIMER1, EV_WATCHDOG, NEVER, PSW_FLAG_BITS, PSW_I,
    PSW_X, RESET_PC,
};

/// 조각 멈춤 조건 비트.
pub(crate) const PEND_IRQ: u32 = 1 << 0;
/// IDLPD 가 실행되어 잠들었다.
pub(crate) const PEND_SLEEP: u32 = 1 << 1;
/// 한 명령 뒤에 경계를 두어야 한다(인터럽트 진입·EI 직후).
pub(crate) const PEND_HOLDOFF: u32 = 1 << 3;

const MAX_SLICE: u64 = 1 << 24;
const RAM_BASE: u8 = 0x18;
const SFR_END: u8 = 0x18;
pub(crate) const SP_REG: u8 = 0x18;

/// 받아들일 인터럽트 후보.
#[derive(Clone, Copy)]
pub(crate) struct Irq {
    /// 벡터 표 주소(간접) 또는 목적지 자체.
    pub vector: u16,
    /// PSW.I 의 영향을 받는가.
    pub maskable: bool,
    /// 벡터 표에서 목적지를 읽는가.
    pub indirect: bool,
    /// 확인 응답할 요청 번호.
    pub source: u8,
}

impl Mcs96 {
    // --- 레지스터 파일 (0000h-00FFh: 0, SFR 02h-17h, 레지스터 RAM 18h-FFh) ----------------

    fn slow_reg8(&mut self, a: u8) -> u8 {
        if a < 2 {
            return 0;
        }
        if a == 0x08 {
            return self.cpu.psw as u8;
        }
        if a < SFR_END {
            return self.read_sfr(a);
        }
        self.cpu.ram[(a - RAM_BASE) as usize]
    }

    fn slow_set_reg8(&mut self, a: u8, v: u8) {
        if a < 2 {
            return;
        }
        if a == 0x08 {
            self.set_psw((self.cpu.psw & PSW_FLAG_BITS) | v as u16);
            return;
        }
        if a < SFR_END {
            self.write_sfr(a, v);
            return;
        }
        self.cpu.ram[(a - RAM_BASE) as usize] = v;
    }

    #[inline]
    pub(crate) fn reg8(&mut self, a: u8) -> u8 {
        if a >= RAM_BASE {
            self.cpu.ram[(a - RAM_BASE) as usize]
        } else {
            self.slow_reg8(a)
        }
    }

    #[inline]
    pub(crate) fn reg16(&mut self, a: u8) -> u16 {
        let a = a & 0xFE;
        if a >= RAM_BASE {
            let i = (a - RAM_BASE) as usize;
            u16::from_le_bytes([self.cpu.ram[i], self.cpu.ram[i + 1]])
        } else {
            let lo = self.slow_reg8(a) as u16;
            let hi = self.slow_reg8(a + 1) as u16;
            lo | (hi << 8)
        }
    }

    #[inline]
    pub(crate) fn set_reg8(&mut self, a: u8, v: u8) {
        if a >= RAM_BASE {
            self.cpu.ram[(a - RAM_BASE) as usize] = v;
        } else {
            self.slow_set_reg8(a, v);
        }
    }

    #[inline]
    pub(crate) fn set_reg16(&mut self, a: u8, v: u16) {
        let a = a & 0xFE;
        if a >= RAM_BASE {
            let i = (a - RAM_BASE) as usize;
            let b = v.to_le_bytes();
            self.cpu.ram[i] = b[0];
            self.cpu.ram[i + 1] = b[1];
        } else {
            self.slow_set_reg8(a, v as u8);
            self.slow_set_reg8(a + 1, (v >> 8) as u8);
        }
    }

    #[inline]
    pub(crate) fn sp(&mut self) -> u16 {
        self.reg16(SP_REG)
    }

    #[inline]
    pub(crate) fn set_sp(&mut self, v: u16) {
        self.set_reg16(SP_REG, v);
    }

    /// PSW 를 통째로 바꾼다(X 비트는 항상 0). 인터럽트 허용 상태가 바뀔 수 있으니 다시 따져 본다.
    pub(crate) fn set_psw(&mut self, v: u16) {
        self.cpu.psw = v & !PSW_X;
        self.reeval_irq();
    }

    // --- 데이터 접근: 0100h 아래는 레지스터 파일, 위는 버스 ----------------------------------

    #[inline]
    pub(crate) fn rd8(&mut self, host: &mut dyn Host, a: u16) -> u8 {
        if a < 0x100 {
            self.reg8(a as u8)
        } else {
            self.bus_read8(host, a)
        }
    }

    #[inline]
    pub(crate) fn rd16(&mut self, host: &mut dyn Host, a: u16) -> u16 {
        if a < 0x100 {
            self.reg16(a as u8)
        } else {
            self.bus_read16(host, a)
        }
    }

    #[inline]
    pub(crate) fn wr8(&mut self, host: &mut dyn Host, a: u16, v: u8) {
        if a < 0x100 {
            self.set_reg8(a as u8, v);
        } else {
            self.bus_write8(host, a, v);
        }
    }

    #[inline]
    pub(crate) fn wr16(&mut self, host: &mut dyn Host, a: u16, v: u16) {
        if a < 0x100 {
            self.set_reg16(a as u8, v);
        } else {
            self.bus_write16(host, a, v);
        }
    }

    pub(crate) fn push16(&mut self, host: &mut dyn Host, v: u16) {
        let s = self.sp().wrapping_sub(2);
        self.set_sp(s);
        self.wr16(host, s, v);
    }

    pub(crate) fn pop16(&mut self, host: &mut dyn Host) -> u16 {
        let s = self.sp();
        let v = self.rd16(host, s);
        self.set_sp(s.wrapping_add(2));
        v
    }

    #[inline]
    pub(crate) fn external(a: u16) -> bool {
        a >= 0x100
    }

    // --- 멈춤 조건 ---------------------------------------------------------------------

    #[inline]
    pub(crate) fn raise(&mut self, bit: u32) {
        self.cpu.pending |= bit;
    }

    #[inline]
    pub(crate) fn clear_pending(&mut self, bit: u32) {
        self.cpu.pending &= !bit;
    }

    /// 다음 명령 하나는 인터럽트 없이 실행한다.
    pub(crate) fn hold_off(&mut self) {
        self.cpu.holdoff = true;
        self.raise(PEND_HOLDOFF);
    }

    /// 받아들일 만한 인터럽트가 있는지 다시 본다.
    pub(crate) fn reeval_irq(&mut self) {
        let ok = match self.arbitrate() {
            Some(irq) => !irq.maskable || (self.cpu.psw & PSW_I) != 0,
            None => false,
        };
        if ok {
            self.raise(PEND_IRQ);
        } else {
            self.clear_pending(PEND_IRQ);
        }
    }

    /// 쉬기·전원 끄기에서 깨어난다(허용된 인터럽트나 깨움 핀).
    pub(crate) fn wake(&mut self) {
        let was_down = self.cpu.power_down;
        self.cpu.idle = false;
        self.cpu.power_down = false;
        self.clear_pending(PEND_SLEEP);
        if was_down {
            self.on_power_down(false);
        }
    }

    /// IDLPD: 코어를 세운다. `power_down` 이면 주변장치 시계도 선다.
    pub(crate) fn sleep(&mut self, power_down: bool) {
        self.cpu.idle = true;
        self.raise(PEND_SLEEP);
        if power_down && !self.cpu.power_down {
            self.cpu.power_down = true;
            self.on_power_down(true);
        }
    }

    // --- 리셋 ----------------------------------------------------------------------------

    pub(crate) fn reset_architectural_state(&mut self) {
        self.cpu.pc = RESET_PC;
        self.cpu.psw = 0;
        self.cpu.ram.fill(0xFF);
        self.cpu.holdoff = false;
        self.cpu.idle = false;
        self.cpu.power_down = false;
    }

    /// 외부 리셋(RESET 핀): CPU 와 SFR 를 리셋 상태로 되돌린다. 시계는 그대로 간다.
    pub fn reset(&mut self) {
        self.reset_architectural_state();
        self.cpu.pending = 0;
        self.reset_sfrs();
        self.reeval_irq();
        self.cpu.resets += 1;
    }

    /// 리셋한 횟수.
    pub fn resets(&self) -> u64 {
        self.cpu.resets
    }

    /// 지금까지 지난 총 상태 수.
    pub fn now(&self) -> u64 {
        self.cpu.cycles
    }

    // --- 인터럽트 진입 --------------------------------------------------------------------

    pub(crate) fn enter_interrupt(&mut self, host: &mut dyn Host, irq: Irq) -> u32 {
        let pc = self.cpu.pc;
        self.push16(host, pc);
        let sp = self.sp();
        let ext = Self::external(sp);
        self.cpu.pc = if irq.indirect { self.rd16(host, irq.vector) } else { irq.vector };
        // 하드웨어는 인터럽트 서비스의 첫 명령을 실행한 뒤에야 다음 요청을 받는다.
        self.hold_off();
        self.cpu.idle = false;
        if !self.cpu.power_down {
            self.clear_pending(PEND_SLEEP);
        }
        decode::interrupt_entry(self.cpu.kb, ext)
    }

    fn take_interrupt(&mut self, host: &mut dyn Host) -> bool {
        let irq = match self.arbitrate() {
            Some(i) => i,
            None => return false,
        };
        if irq.maskable && (self.cpu.psw & PSW_I) == 0 {
            return false;
        }
        self.acknowledge(irq);
        let cost = self.enter_interrupt(host, irq);
        self.cpu.cycles += cost as u64;
        self.reeval_irq();
        true
    }

    // --- 사건 표 (원본 스케줄러 대신) -----------------------------------------------------

    /// 가장 이른 사건 시각, 없으면 `NEVER`.
    pub(crate) fn next_event_time(&self) -> u64 {
        let mut best = NEVER;
        for i in 0..EV_COUNT {
            if self.ev.on[i] && self.ev.when[i] < best {
                best = self.ev.when[i];
            }
        }
        best
    }

    pub(crate) fn cancel_event(&mut self, kind: usize) {
        self.ev.on[kind] = false;
    }

    /// `kind` 사건을 절대 시각 `when` 에 올린다(이미 있으면 덮어쓰기 전에 `cancel_event` 를 부를 것).
    /// 지금 달리는 조각의 끝보다 이르면 그 조각을 자른다(CPU 쓰기가 만든 사건이 바로 뒤에 처리되도록).
    pub(crate) fn schedule_event(&mut self, kind: usize, when: u64) {
        let before = self.next_event_time();
        self.ev.on[kind] = true;
        self.ev.when[kind] = when;
        self.ev.seq[kind] = self.ev.next_seq;
        self.ev.next_seq += 1;
        if when < before {
            self.cut_slice(when);
        }
    }

    /// 달리는 조각을 절대 시각 `at` 이후 첫 명령 경계에서 끝낸다.
    pub(crate) fn cut_slice(&mut self, at: u64) {
        if !self.cpu.in_slice {
            return;
        }
        let now = self.cpu.cycles as i64;
        let left = self.cpu.slice_end as i64 - now;
        let remaining = (at as i64 - now).max(0);
        if remaining >= left {
            return;
        }
        self.cpu.slice_end = (now + remaining) as u64;
        self.cpu.cut = true;
    }

    /// 시각이 된 사건을 시각·등록 순서대로 모두 처리한다.
    fn run_due(&mut self, now: u64, host: &mut dyn Host) {
        loop {
            let mut best = EV_COUNT;
            for i in 0..EV_COUNT {
                if !self.ev.on[i] {
                    continue;
                }
                if best == EV_COUNT
                    || self.ev.when[i] < self.ev.when[best]
                    || (self.ev.when[i] == self.ev.when[best] && self.ev.seq[i] < self.ev.seq[best])
                {
                    best = i;
                }
            }
            if best == EV_COUNT || self.ev.when[best] > now {
                return;
            }
            let when = self.ev.when[best];
            self.ev.on[best] = false;
            match best {
                EV_TIMER1 => self.on_timer1(),
                EV_ADC => self.on_adc(),
                EV_SERIAL => self.on_serial(when, host),
                EV_PWM => self.on_pwm(),
                EV_WATCHDOG => self.on_watchdog(),
                _ => {}
            }
        }
    }

    // --- 실행 반복 ---------------------------------------------------------------------------

    /// 조각 하나를 실행한다. 돌려주는 값은 쓴 상태 수.
    fn run_slice(&mut self, host: &mut dyn Host, slice: u64, arbitrated: bool) -> u64 {
        if !arbitrated {
            self.reeval_irq();
        }
        let start = self.cpu.cycles;
        self.cpu.slice_end = start + slice;
        self.cpu.in_slice = true;
        if self.cpu.power_down || self.cpu.idle {
            // 쉬는 중: 허용된 인터럽트(또는 깨움 핀)가 올 때까지 코어는 서 있고 시간만 간다.
            if self.cpu.pending & PEND_IRQ != 0 {
                if !self.cpu.holdoff {
                    self.take_interrupt(host);
                } else {
                    self.cpu.holdoff = false;
                    self.cpu.cycles += 1;
                }
            } else {
                self.cpu.cycles += slice.max(1);
            }
            return self.end_slice(start);
        }
        // 요청은 명령 앞 경계에서 받아들인다. 직전 명령(또는 인터럽트 진입)이 한 명령만
        // 막았다면 그 명령은 혼자 실행되어 그 뒤 경계를 확인한다.
        let mut serviced = false;
        if !self.cpu.holdoff && (self.cpu.pending & PEND_IRQ) != 0 {
            serviced = self.take_interrupt(host);
        }
        if !serviced || (self.cpu.slice_end > self.cpu.cycles && self.cpu.pending == 0) {
            if self.cpu.holdoff {
                self.cpu.holdoff = false;
                self.raise(PEND_HOLDOFF);
            }
            loop {
                let st = self.exec(host);
                self.cpu.cycles += st as u64;
                if !(self.cpu.slice_end > self.cpu.cycles && self.cpu.pending == 0) {
                    break;
                }
            }
        }
        self.clear_pending(PEND_HOLDOFF);
        self.end_slice(start)
    }

    fn end_slice(&mut self, start: u64) -> u64 {
        self.cpu.in_slice = false;
        self.cpu.cycles - start
    }

    /// 명령 하나(또는 인터럽트 진입 하나)만 실행한다. 쓴 상태 수를 돌려준다.
    pub fn step(&mut self, host: &mut dyn Host) -> u32 {
        if self.cpu.power_down || self.cpu.idle {
            // 얼어 있어도 호출한 쪽에 상태 하나는 준다(깨움 핀을 계속 보도록).
            self.reeval_irq();
            if self.cpu.pending & PEND_IRQ == 0 {
                self.cpu.cycles += 1;
                return 1;
            }
        }
        self.run_slice(host, 0, false) as u32
    }

    /// 경계에서 받아들일 인터럽트가 있으면 진입한다(다시 따져 본 뒤).
    fn poll(&mut self, host: &mut dyn Host) -> u64 {
        self.reeval_irq();
        self.poll_arbitrated(host)
    }

    /// 요청 상태가 이미 최신일 때의 `poll`.
    fn poll_arbitrated(&mut self, host: &mut dyn Host) -> u64 {
        if self.cpu.holdoff || (self.cpu.pending & PEND_IRQ) == 0 {
            return 0;
        }
        let start = self.cpu.cycles;
        self.cpu.slice_end = start;
        self.cpu.in_slice = true;
        self.take_interrupt(host);
        self.end_slice(start)
    }

    fn run_after_poll(&mut self, host: &mut dyn Host, states: u64) -> u64 {
        let mut used = 0;
        let mut arbitrated = true;
        while used < states {
            let slice = (states - used).min(MAX_SLICE);
            used += self.run_slice(host, slice, arbitrated);
            arbitrated = false;
            if self.cpu.cut {
                self.cpu.cut = false;
                break;
            }
        }
        used
    }

    /// 최소 `states` 상태만큼 기계를 앞으로 돌린다. 온칩 타이머·직렬·A/D·HSO 사건과 인터럽트를
    /// 모두 지킨다. 실제로 지난 상태 수를 돌려준다(명령 경계까지 가므로 조금 더 갈 수 있다).
    pub fn run(&mut self, states: u64, host: &mut dyn Host) -> u64 {
        let start = self.cpu.cycles;
        self.cpu.run_end = start + states;
        // 호출한 쪽이 핀이나 레지스터를 만졌을 수 있으니 먼저 다시 따져 본다.
        self.run_due(self.cpu.cycles, host);
        self.poll(host);
        while self.cpu.cycles < self.cpu.run_end {
            let next = self.next_event_time().min(self.cpu.run_end);
            let want = if next > self.cpu.cycles { next - self.cpu.cycles } else { 1 };
            self.run_after_poll(host, want);
            self.run_due(self.cpu.cycles, host);
            self.poll_arbitrated(host);
        }
        self.cpu.cycles - start
    }

    /// 해독 칸을 채워 돌려준다(처음 실행하는 주소).
    pub(super) fn fill_cell(&mut self, host: &mut dyn Host, pc: u16) -> decode::Cell {
        let kb = self.cpu.kb;
        let banked = self.banked;
        if banked {
            host.set_fetch(true);
        }
        let cell = {
            let mut f = |i: u32| self.bus_read8(host, pc.wrapping_add(i as u16));
            decode::decode(&mut f, kb)
        };
        if banked {
            host.set_fetch(false);
        }
        self.mark_code(pc);
        self.mark_code(pc.wrapping_add(cell.len as u16).wrapping_sub(1));
        debug_assert!(cell.op != OP_UNFILLED);
        self.cells[pc as usize] = cell;
        cell
    }

    /// ADDC/SUBC 의 Z 를 설명서의 끈끈이 방식으로 할지(기본 false: 현재 낱말 기준, 실제 8097 과 같음).
    pub fn set_sticky_carry_zero(&mut self, enabled: bool) {
        self.cpu.sticky_cz = enabled;
    }
}

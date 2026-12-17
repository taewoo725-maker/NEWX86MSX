// made in Kim.T.W. 수정일 : 2026-12-13
//! JV-1080 게이트 어레이 — 앞면 스위치 행렬 훑기, 앞면 입력 포트, IRQ5 하나에 묶인 세 사건(키·100 Hz 제어 틱·1 kHz RTOS 틱).
//! gearmulator `88emu` 의 `boards/nu10b.cpp` · `nu10b.h` (GPL-3.0) 에서 게이트 어레이 부분(`gateArrayRead`, `deliverIrq`,
//! `acknowledgeIrq`, `setKey`, `onTimerTick`, `onControlTick`)을 옮겼다.
//!
//! 원본과 다른 점:
//! - IRQ 콜백 대신 [`GateArray::take_irq_change`] 로 선 변화를 꺼낸다 (보드가 CPU 핀에 전한다).
//!   한 번의 접근 안에서 받음(선 내림) 뒤 곧바로 다음 사건(선 올림)이 오면 핀에는 마지막 값만 간다 (레벨 감지에서는 같다).
//! - 키 사건 줄은 `std::deque` 대신 고정 링 ([`KEY_QUEUE`] 칸, 가득 차면 새것을 버림).
//! - 화면(LCD): 원본은 만들지 않았지만, 우리는 두 화면 레지스터(0x38 명령·0x39 자료)에 오는 바이트로 글자 LCD 를 따라간다 ([`super::lcd`], 2026-12-13).

use super::lcd::{Lcd, REG_CMD, REG_DATA};

/// 레지스터 수 (주소의 아래 6비트)
pub const REGISTERS: usize = 64;
/// 0x00~0x03 = 스위치 행렬의 행 (한 행에 8 열)
pub const SCAN_ROWS: u8 = 4;
/// 앞면 입력 포트 0 (PREVIEW·INC·DEC, 활성 낮음, 비트 0 은 LED 를 몬다)
pub const PORT_IN0: u8 = 0x3a;
/// 앞면 입력 포트 1 (VALUE 다이얼의 스위치)
pub const PORT_IN1: u8 = 0x3b;
/// 인터럽트 원인
pub const IRQ_STATUS: u8 = 0x3c;
/// 키 사건 코드
pub const IRQ_KEY: u8 = 0x3e;

/// 원인 값: 키
pub const SOURCE_KEY: u8 = 0x00;
/// 원인 값: 100 Hz 제어 틱 (LFO 박자)
pub const SOURCE_CONTROL_TICK: u8 = 0x08;
/// 원인 값: 1 kHz RTOS 틱
pub const SOURCE_TIMER_TICK: u8 = 0x09;

/// 키 사건 줄 칸 수
pub const KEY_QUEUE: usize = 64;

/// 키 코드 (행 * 8 + 열). 사건은 누름이면 비트 7 이 서고 뗌이면 없다.
pub mod key {
    pub const UTILITY: u8 = 0x04;
    pub const PERFORM: u8 = 0x06;
    pub const PATCH: u8 = 0x0e;
    pub const CURSOR_RIGHT: u8 = 0x1c;
    pub const SHIFT: u8 = 0x1d;
    pub const ENTER: u8 = 0x1f;
}

/// 고정 크기 바이트 링 (가득 차면 새것을 버린다)
#[derive(Clone, Copy)]
struct KeyRing {
    buf: [u8; KEY_QUEUE],
    head: usize,
    len: usize,
}

impl KeyRing {
    const fn new() -> Self {
        Self { buf: [0; KEY_QUEUE], head: 0, len: 0 }
    }
    fn push(&mut self, v: u8) {
        if self.len < KEY_QUEUE {
            self.buf[(self.head + self.len) % KEY_QUEUE] = v;
            self.len += 1;
        }
    }
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let v = self.buf[self.head];
        self.head = (self.head + 1) % KEY_QUEUE;
        self.len -= 1;
        Some(v)
    }
}

/// 게이트 어레이 한 개
pub struct GateArray {
    regs: [u8; REGISTERS],
    /// 인터럽트를 기다리는 키 사건
    keys: KeyRing,
    /// 눌려 있는 키 (펌웨어의 시험 모드는 행렬의 행을 직접 읽는다)
    held: u32,
    irq_pending: bool,
    timer_pending: bool,
    control_pending: bool,
    /// IRQ5 선 (참 = 요청)
    line: bool,
    /// CPU 핀에 이미 전한 값
    reported: bool,
    /// 앞면 글자 LCD (전면창이 읽음 — 소리와 무관)
    lcd: Lcd,
}

impl Default for GateArray {
    fn default() -> Self {
        Self::new()
    }
}

impl GateArray {
    pub const fn new() -> Self {
        Self {
            regs: [0; REGISTERS],
            keys: KeyRing::new(),
            held: 0,
            irq_pending: false,
            timer_pending: false,
            control_pending: false,
            line: false,
            reported: false,
            lcd: Lcd::new(),
        }
    }

    /// 전원 투입 상태 (선은 내려가고 그 변화도 전할 것으로 남는다)
    pub fn reset(&mut self) {
        let reported = self.reported;
        *self = Self::new();
        self.reported = reported;
    }

    /// 레지스터 읽기 (`reg` 는 아래 6비트). 원인·키 코드를 읽으면 사건을 받은 것으로 친다.
    pub fn read(&mut self, reg: u8) -> u8 {
        let reg = reg & (REGISTERS as u8 - 1);
        if reg < SCAN_ROWS {
            return (self.held >> (u32::from(reg) * 8)) as u8;
        }
        let value = self.regs[usize::from(reg)];
        match reg {
            PORT_IN0 => return 0xfe,
            PORT_IN1 => return 0xff,
            // 틱은 원인을 읽으면 받은 것, 키는 코드를 읽어야 받은 것
            IRQ_STATUS if self.irq_pending && value != SOURCE_KEY => self.acknowledge(),
            IRQ_KEY if self.irq_pending && self.regs[usize::from(IRQ_STATUS)] == SOURCE_KEY => self.acknowledge(),
            _ => {}
        }
        value
    }

    /// 레지스터 쓰기 (그냥 담아 둔다)
    pub fn write(&mut self, reg: u8, value: u8) {
        let reg = reg & (REGISTERS as u8 - 1);
        self.regs[usize::from(reg)] = value;
        match reg {
            REG_CMD => self.lcd.command(value),
            REG_DATA => self.lcd.data(value),
            _ => {}
        }
    }

    /// 앞면 글자 LCD
    pub fn lcd(&self) -> &Lcd {
        &self.lcd
    }

    /// 레지스터 값 그대로 (부수 효과 없음, 진단용)
    pub fn peek(&self, reg: u8) -> u8 {
        self.regs[usize::from(reg & (REGISTERS as u8 - 1))]
    }

    /// 키 하나를 누르거나 뗀다 (`code` = 행 * 8 + 열, 0..32)
    pub fn set_key(&mut self, code: u8, pressed: bool) {
        let code = code & 0x1f;
        if pressed {
            self.held |= 1 << code;
        } else {
            self.held &= !(1 << code);
        }
        self.keys.push(if pressed { code | 0x80 } else { code });
        if !self.irq_pending {
            self.deliver();
        }
    }

    /// 눌려 있는 키 판
    pub fn held_keys(&self) -> u32 {
        self.held
    }

    /// 1 kHz RTOS 틱이 왔다
    pub fn timer_tick(&mut self) {
        self.timer_pending = true;
        if !self.irq_pending {
            self.deliver();
        }
    }

    /// 100 Hz 제어 틱이 왔다
    pub fn control_tick(&mut self) {
        self.control_pending = true;
        if !self.irq_pending {
            self.deliver();
        }
    }

    /// 모두 IRQ5 를 나눠 쓰고, 펌웨어가 받을 때까지 선이 서 있다. 키가 먼저, 다음 제어 틱, 그다음 RTOS 틱.
    fn deliver(&mut self) {
        if let Some(k) = self.keys.pop() {
            self.regs[usize::from(IRQ_STATUS)] = SOURCE_KEY;
            self.regs[usize::from(IRQ_KEY)] = k;
        } else if self.control_pending {
            self.control_pending = false;
            self.regs[usize::from(IRQ_STATUS)] = SOURCE_CONTROL_TICK;
        } else if self.timer_pending {
            self.timer_pending = false;
            self.regs[usize::from(IRQ_STATUS)] = SOURCE_TIMER_TICK;
        } else {
            return;
        }
        self.irq_pending = true;
        self.line = true;
    }

    fn acknowledge(&mut self) {
        self.irq_pending = false;
        self.line = false;
        self.deliver();
    }

    /// IRQ5 선의 지금 값 (참 = 요청)
    pub fn irq_line(&self) -> bool {
        self.line
    }

    /// CPU 핀에 전한 값과 달라졌으면 새 값을 `Some` 으로 주고 전한 것으로 적는다
    pub fn take_irq_change(&mut self) -> Option<bool> {
        if self.line != self.reported {
            self.reported = self.line;
            Some(self.line)
        } else {
            None
        }
    }
}


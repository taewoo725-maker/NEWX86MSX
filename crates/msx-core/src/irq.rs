// made in Kim.T.W. 수정일 : 2026-12-25
//! 인터럽트 선 (단계 2a). 정답지: 9.0.23 `src/irqline.h`, `msx_irq_set`.
//!
//! 장치마다 선 하나(비트). 장치는 자기 선만 올리고 내린다. CPU /INT = 모든 선의 OR.
//! **선을 바꾸는 시점**은 9.0.23 의 `sync_int` 호출 위치와 같아야 동작이 같다(기획안 §8-10).

/// 인터럽트 선 번호 (9.0.23 과 같은 순서 — 새 장치는 끝에만).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum IrqLine {
    /// TMS9918/V99x8: 수직 귀선·줄 일치
    Vdp = 0,
    /// Gfx9000
    V9990,
    /// SFG (YM2151/YM2164) 타이머 — IM 2 벡터
    Opm,
    /// MoonSound FM 타이머
    Opl4,
    /// MSX-MIDI (8251·8253)
    Midi,
    /// 네트워크 카트리지
    Net,
    /// RS-232C 카트리지
    Rs232,
    /// SFG 의 YM2148 MIDI UART
    SfgMidi,
    /// Music Module 의 MC6850 MIDI UART
    MmMidi,
    /// Makoto (YM2608) 타이머·ADPCM
    Makoto,
    /// Y8960 (MSX-TIMER · OPL2 · OPM)
    Y8960,
}

/// 선 수 (9.0.23 `IRQ_COUNT`)
pub const IRQ_COUNT: usize = 11;

/// 모든 선의 상태.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IrqLines(u32);

impl IrqLines {
    pub const fn new() -> Self {
        Self(0)
    }
    /// 한 선을 올리거나 내린다. 돌려주는 값 = CPU /INT (선이 하나라도 올라가 있으면 true).
    pub fn set(&mut self, line: IrqLine, on: bool) -> bool {
        let b = 1u32 << line as u32;
        if on {
            self.0 |= b;
        } else {
            self.0 &= !b;
        }
        self.any()
    }
    pub fn get(&self, line: IrqLine) -> bool {
        self.0 >> line as u32 & 1 != 0
    }
    /// CPU /INT
    pub fn any(&self) -> bool {
        self.0 != 0
    }
    pub fn bits(&self) -> u32 {
        self.0
    }
}

impl crate::state::Field for IrqLines {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        self.0.st(v, name);
    }
}


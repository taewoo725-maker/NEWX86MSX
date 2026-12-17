// made in Kim.T.W. 수정일 : 2026-12-10
//! H8/532 전용 레지스터 묶음: 8비트 PWM 타이머 셋과, H8/510 과 다른 시스템 제어 레지스터 (원본 `h8532_regs.cpp`; H8/532 설명서 부록 B).
//!
//! PWM 출력은 레지스터 모델만 있다. 카운터(TCNT)는 펌웨어가 가끔 읽어서 소프트웨어 작업의 위상을 맞추므로 저장만 한다.
//! 이 트리에서 PWM 핀을 파형으로 듣는 곳은 없다. 보드가 필요하면 `duty()` 로 읽어 직류 수준으로 본다.

use super::H8500;

const PWM_BASE: u32 = 0xFFC0;
/// 채널 수.
pub const PWM_CHANNELS: usize = 3;

/// PWM 1-3 (H'FFC0, H'FFC4, H'FFC8): TCR, DTR, TCNT 가 네 칸 간격.
#[derive(Clone, Copy, Debug)]
pub struct Pwm532 {
    tcr: [u8; PWM_CHANNELS],
    dtr: [u8; PWM_CHANNELS],
    tcnt: [u8; PWM_CHANNELS],
}

impl Pwm532 {
    pub const fn new() -> Self {
        Pwm532 { tcr: [0x38; PWM_CHANNELS], dtr: [0; PWM_CHANNELS], tcnt: [0; PWM_CHANNELS] }
    }

    pub const fn duty(&self, ch: usize) -> u8 {
        if ch < PWM_CHANNELS {
            self.dtr[ch]
        } else {
            0
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    pub(crate) fn read8(&self, addr: u32) -> u8 {
        let off = addr.wrapping_sub(PWM_BASE);
        let ch = (off >> 2) as usize;
        if ch >= PWM_CHANNELS {
            return 0xFF;
        }
        match off & 3 {
            0 => self.tcr[ch],
            1 => self.dtr[ch],
            2 => self.tcnt[ch],
            _ => 0xFF,
        }
    }

    pub(crate) fn write8(&mut self, addr: u32, v: u8) {
        let off = addr.wrapping_sub(PWM_BASE);
        let ch = (off >> 2) as usize;
        if ch >= PWM_CHANNELS {
            return;
        }
        match off & 3 {
            0 => self.tcr[ch] = v,
            1 => self.dtr[ch] = v,
            2 => self.tcnt[ch] = v,
            _ => {}
        }
    }
}

/// 평범한 시스템 제어 레지스터: WCR H'FFF8, RAMCR H'FFF9, MDCR H'FFFA, SBYCR H'FFFB, P1CR H'FFFC.
/// H8/532 에는 IRQCR 이 없어서 P1CR 이 IRQ0/IRQ1 허용을 갖는다 (쓰면 인터럽트 컨트롤러에 닿는다).
#[derive(Clone, Copy, Debug)]
pub struct SysRegs532 {
    mode: u8,
    wcr: u8,
    ramcr: u8,
    sbycr: u8,
    p1cr: u8,
}

impl SysRegs532 {
    pub const fn new(mode: u8) -> Self {
        SysRegs532 { mode, wcr: 0xF3, ramcr: 0xFF, sbycr: 0x7F, p1cr: 0x80 }
    }

    /// RAMCR.RAME. 꺼지면 온칩 RAM 주소는 바깥 버스로 떨어진다 (보드가 [`H8500::map_memory`] 등으로 다시 배치할 일이다).
    pub const fn ram_enabled(&self) -> bool {
        self.ramcr & 0x80 != 0
    }
    pub const fn wcr(&self) -> u8 {
        self.wcr
    }
    pub const fn p1cr(&self) -> u8 {
        self.p1cr
    }
    pub const fn sbycr(&self) -> u8 {
        self.sbycr
    }

    pub(crate) fn read8(&self, addr: u32) -> u8 {
        match addr {
            0xFFF8 => self.wcr,
            0xFFF9 => self.ramcr,
            0xFFFA => 0xF8 | (self.mode & 7), // MDCR: 아래 3비트 = 모드 핀, 나머지는 1
            0xFFFB => self.sbycr,
            0xFFFC => self.p1cr,
            _ => 0xFF,
        }
    }
}

impl H8500 {
    pub(crate) fn sys532_reset(&mut self) {
        self.sys532 = SysRegs532::new(self.cfg.mode);
        self.set_irq_enable(0, false);
        self.set_irq_enable(1, false);
    }

    pub(crate) fn sys532_write8(&mut self, addr: u32, value: u8) {
        match addr {
            0xFFF8 => self.sys532.wcr = value | 0xF0,
            0xFFF9 => self.sys532.ramcr = value | 0x7F, // RAME 만 쓸 수 있다
            0xFFFB => self.sys532.sbycr = value | 0x78,
            0xFFFC => {
                self.sys532.p1cr = value;
                self.set_irq_enable(0, value & 0x20 != 0);
                self.set_irq_enable(1, value & 0x40 != 0);
            }
            _ => {} // MDCR 은 읽기 전용
        }
    }
}

impl Default for Pwm532 {
    fn default() -> Self {
        Self::new()
    }
}

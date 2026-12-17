// made in Kim.T.W. 수정일 : 2026-12-10
//! LSP 효과 DSP 칩(후지쯔 MB87837). SC-88Pro·SC-8820·SC-8850 이 쓴다.
//!
//! 원본: gearmulator `ronaldo/custom_chips/lsp` (GPL-3.0). 해석기만 옮겼고
//! JIT 은 옮기지 않았다. 힙을 쓰지 않고, 칩 전체가 값 하나로 들어 있다.
//! 크기는 약 280 KiB 라서 보드 구조체 안에 넣어 두거나 정적 영역에 두는 것이 좋다.
//!
//! 쓰는 법: 호스트(H8)가 `host_write` 로 프로그램을 올리고 설정을 쓰면 돌기 시작한다.
//! 샘플마다 `process` 를 한 번 부른다.

pub mod common;
pub mod interp;
pub mod program;

pub use common::*;
pub use program::Program;

/// 스테레오 한 프레임: (왼쪽, 오른쪽).
pub type SampleFrame = (i32, i32);

/// 호스트 레지스터 번호.
pub mod host_reg {
    /// 쓰면 모아 둔 낱말을 확정한다.
    pub const ADDR_LO: u16 = 0x00;
    /// 주소 윗바이트.
    pub const ADDR_HI: u16 = 0x01;
    /// 데이터 아랫바이트.
    pub const DATA_LO: u16 = 0x02;
    /// 데이터 가운데 바이트(읽으면 준비 상태).
    pub const DATA_MID: u16 = 0x03;
    /// 데이터 윗바이트.
    pub const DATA_HI: u16 = 0x04;
    /// 설정.
    pub const CONFIG: u16 = 0x06;
    /// 읽기 주소 아랫바이트.
    pub const READ_LO: u16 = 0x08;
    /// 읽기 주소 윗바이트.
    pub const READ_HI: u16 = 0x09;
}

/// LSP 칩 하나.
pub struct Lsp {
    config: u16,
    running: bool,
    host_latch: u32,
    host_read_addr: u16,
    program: Program,
    runtime: Runtime,
}

impl Lsp {
    /// 새 칩(멈춘 상태, 프로그램 없음).
    pub const fn new() -> Self {
        Self {
            config: 0,
            running: false,
            host_latch: 0,
            host_read_addr: 0,
            program: Program::new(),
            runtime: Runtime::new(),
        }
    }

    /// 전원을 새로 넣은 상태로 되돌린다.
    pub fn clear(&mut self) {
        self.program.clear();
        self.runtime.clear();
        self.config = 0;
        self.running = false;
        self.host_latch = 0;
        self.host_read_addr = 0;
    }

    /// 바깥 지연 RAM만 지운다.
    pub fn clear_eram(&mut self) {
        self.runtime.clear_eram();
    }

    /// 호스트가 레지스터를 읽는다(바이트 단위).
    pub fn host_read(&self, reg: u16) -> u8 {
        let value = self.read_iram(self.host_read_addr);
        match reg {
            host_reg::DATA_MID => 0x00,
            host_reg::ADDR_LO => value as u8,
            host_reg::ADDR_HI => (value >> 8) as u8,
            host_reg::DATA_LO => (value >> 16) as u8,
            _ => 0x00,
        }
    }

    /// 호스트가 레지스터에 쓴다(바이트 단위).
    pub fn host_write(&mut self, reg: u16, value: u8) {
        let v = value as u32;
        match reg {
            host_reg::DATA_LO => self.host_latch = (self.host_latch & 0xff_ff00) | v,
            host_reg::DATA_MID => self.host_latch = (self.host_latch & 0xff_00ff) | (v << 8),
            host_reg::DATA_HI => self.host_latch = (self.host_latch & 0x00_ffff) | (v << 16),
            host_reg::ADDR_HI | host_reg::READ_HI => {
                self.host_read_addr = (self.host_read_addr & 0x00ff) | ((v << 8) as u16);
            }
            host_reg::READ_LO => self.host_read_addr = (self.host_read_addr & 0xff00) | v as u16,
            host_reg::CONFIG => self.apply_config(self.host_latch as u16),
            host_reg::ADDR_LO => {
                self.host_read_addr = (self.host_read_addr & 0xff00) | v as u16;
                self.write_iram(self.host_read_addr, (self.host_latch & 0xff_ffff) as i32);
            }
            _ => {}
        }
    }

    /// 링(아래쪽)과 프로그램(위쪽)에 직접 쓴다.
    pub fn write_iram(&mut self, addr: u16, word: i32) {
        let a = (addr as u32) & (HOST_IRAM_SIZE - 1);
        if a < IRAM_PROGRAM_BASE {
            self.runtime.iram[a as usize] = word & 0xff_ffff;
        } else {
            self.program.write(a - IRAM_PROGRAM_BASE, word);
        }
    }

    /// 링(아래쪽)과 프로그램(위쪽)에서 직접 읽는다.
    pub fn read_iram(&self, addr: u16) -> i32 {
        let a = (addr as u32) & (HOST_IRAM_SIZE - 1);
        if a < IRAM_PROGRAM_BASE {
            self.runtime.iram[a as usize]
        } else {
            self.program.read(a - IRAM_PROGRAM_BASE)
        }
    }

    /// 마지막으로 쓴 설정 값.
    pub fn config(&self) -> u16 {
        self.config
    }

    /// 돌고 있는가.
    pub fn running(&self) -> bool {
        self.running
    }

    /// 호스트가 쓸 만한 프로그램을 썼는가.
    pub fn has_program(&self) -> bool {
        self.program.has_program
    }

    /// 프로그램이 바뀌어 다시 해독해야 하는가.
    pub fn program_tainted(&self) -> bool {
        self.program.tainted()
    }

    /// 바뀐 프로그램을 지금 적용한다.
    pub fn cache_program(&mut self) {
        if self.program.tainted() {
            self.program.cache_program();
        }
    }

    /// 한 패스만 돌린다(들어온 값은 `set_audio_in` 으로 먼저 넣는다).
    pub fn run_program(&mut self) {
        interp::run_program(&self.program, &mut self.runtime);
    }

    /// 들어오는 소리를 정한다.
    pub fn set_audio_in(&mut self, l: i32, r: i32) {
        self.runtime.audio_in_l = l;
        self.runtime.audio_in_r = r;
    }

    /// 마지막으로 나간 소리.
    pub fn audio_out(&self) -> SampleFrame {
        (self.runtime.audio_out_l, self.runtime.audio_out_r)
    }

    /// 한 프레임을 넣고 한 프레임을 받는다. 멈췄거나 프로그램이 없으면 무음이다.
    pub fn process(&mut self, input: SampleFrame) -> SampleFrame {
        if !self.running || !self.program.has_program {
            return (0, 0);
        }
        self.runtime.audio_in_l = input.0;
        self.runtime.audio_in_r = input.1;
        self.cache_program();
        self.run_program();
        (self.runtime.audio_out_l, self.runtime.audio_out_r)
    }

    /// 상태(시험·진단용).
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// 프로그램(시험·진단용).
    pub fn program(&self) -> &Program {
        &self.program
    }

    // 설정 비트 1 이나 12 가 서 있으면 멈춘다. 나머지 비트는 눈에 띄는 일이 없다.
    fn apply_config(&mut self, config: u16) {
        self.config = config;
        let run = (config & 0x1002) == 0;
        if run && self.program.tainted() {
            self.program.cache_program();
        }
        self.running = run;
    }
}

impl Default for Lsp {
    fn default() -> Self {
        Self::new()
    }
}

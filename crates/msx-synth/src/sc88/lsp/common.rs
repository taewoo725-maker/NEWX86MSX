// made in Kim.T.W. 수정일 : 2026-12-10
//! LSP 칩(후지쯔 MB87837)의 공통 상수와 작은 계산 함수들.
//!
//! 원본: gearmulator `ronaldo/custom_chips/lsp/lsp_common.h` (GPL-3.0).
//! 한 샘플에 명령 384개를 24비트로 계산하고, 안쪽 링 128칸과
//! 바깥 지연 RAM 64K칸을 가진다.

/// 프로그램 한 벌의 명령 수.
pub const PROGRAM_WORDS: usize = 384;
/// 호스트 주소에서 프로그램 0번 칸이 시작하는 곳.
pub const IRAM_PROGRAM_BASE: u32 = 0x80;
/// 호스트가 보는 주소 공간 크기(링 + 프로그램).
pub const HOST_IRAM_SIZE: u32 = 0x200;
/// 안쪽 링 칸 수.
pub const DATA_RING_SIZE: usize = 0x80;
/// 안쪽 링 주소 마스크.
pub const DATA_RING_MASK: u32 = 0x7f;
/// 바깥 지연 RAM 칸 수.
pub const ERAM_SIZE: usize = 0x10000;
/// 바깥 지연 RAM 주소 마스크.
pub const ERAM_MASK: u32 = 0xffff;
/// 왼쪽·오른쪽을 가르는 명령 번호(프로그램 반).
pub const CHANNEL_SPLIT: u32 = (PROGRAM_WORDS / 2) as u32;

/// 24비트 부호 있는 범위로 자른다.
pub const fn clamp24(v: i64) -> i32 {
    if v > 0x7f_ffff {
        0x7f_ffff
    } else if v < -0x80_0000 {
        -0x80_0000
    } else {
        v as i32
    }
}

/// 아래 24비트를 부호 확장한다.
pub const fn sign_extend24(x: i32) -> i32 {
    (((x as u32) << 8) as i32) >> 8
}

/// 바깥 RAM에 쓸 때 부동소수 낱말이 담을 수 있는 정밀도로 낮춘다.
pub const fn eram_quantize(v: i32) -> i32 {
    let m = v ^ (v >> 31);
    if m < 0x2000 {
        v
    } else if m < 0x8000 {
        v & !3
    } else if m < 0x20000 {
        (v & !0xf) | ((v & 1) * 3)
    } else {
        v & !0x3f
    }
}

/// 명령 종류.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// 아무 일 없음.
    Skip,
    /// 곱해서 더하기.
    Mac,
    /// 곱셈.
    Mul,
    /// 레지스터 특수 명령.
    Special,
}

/// 저장·특수 명령이 읽는 누산기 값.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Src {
    /// 없음.
    None,
    /// A 누산기(24비트로 자름).
    ASat,
    /// B 누산기(24비트로 자름).
    BSat,
    /// A 누산기(부호 확장만).
    ARaw,
}

/// 점프 종류. 점프 특수 명령 바로 다음 명령이 들고 있다.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Jump {
    /// 없음.
    None,
    /// 항상.
    Always,
    /// 음수일 때.
    IfNegative,
    /// 음수가 아닐 때.
    IfNonNegative,
    /// 반 패스 건너뛰기(바로, 조건 없음).
    Skip,
}

/// 특수 레지스터 번호(rr & 0x1f).
pub mod slot {
    /// 음수면 점프.
    pub const JUMP_IF_NEGATIVE: u8 = 0x0d;
    /// 음수가 아니면 점프.
    pub const JUMP_IF_NON_NEGATIVE: u8 = 0x0e;
    /// 항상 점프.
    pub const JUMP_ALWAYS: u8 = 0x0f;
    /// 바깥 RAM 쓰기 래치.
    pub const ERAM_WRITE_LATCH: u8 = 0x10;
    /// 반 패스 건너뛰기.
    pub const SKIP_TO_HALF: u8 = 0x12;
    /// 두 번째 탭 오프셋과 계수 1.
    pub const ERAM_TAP_AND_COEF1: u8 = 0x13;
    /// 곱셈 계수 1.
    pub const MUL_COEF1: u8 = 0x14;
    /// 곱셈 계수 2.
    pub const MUL_COEF2: u8 = 0x15;
    /// 링 0x76에 저장.
    pub const RING76: u8 = 0x16;
    /// 소리 내보내기.
    pub const AUDIO_OUT: u8 = 0x18;
    /// 바깥 RAM 읽기(0x1a..=0x1d).
    pub const ERAM_READ0: u8 = 0x1a;
    /// 소리 들이기.
    pub const AUDIO_IN: u8 = 0x1e;
    /// 소리 들이기(링 0x7f에 저장).
    pub const AUDIO_IN2: u8 = 0x1f;
}

/// 해독된 명령 하나.
///
/// 계수 바이트와 바깥 RAM 주소는 프로그램의 살아 있는 표에서 읽는다.
#[derive(Clone, Copy)]
pub struct Instr {
    /// 명령 윗바이트.
    pub ii: u8,
    /// 명령 가운데 바이트.
    pub rr: u8,
    /// 계수(아랫바이트, 부호 있음).
    pub cc: i8,
    /// 종류.
    pub op: Op,
    /// 읽을 누산기.
    pub src: Src,
    /// 링 오프셋.
    pub mem_offs: u8,
    /// 곱한 뒤 오른쪽 시프트(5 또는 7).
    pub scaler: u8,
    /// 즉값 시프트(7/12/17/22, 0이면 없음).
    pub imm_shift: u8,
    /// 누산기에 쓰는가.
    pub writes_acc: bool,
    /// 목적지가 B인가.
    pub acc_b: bool,
    /// 더하지 않고 바꾸는가.
    pub replace: bool,
    /// 절댓값 처리.
    pub abs: bool,
    /// 계수 0이라 누산기가 그대로인 경우.
    pub zero_coef: bool,
    /// 곱셈의 아래쪽 절반.
    pub mul_lower: bool,
    /// 곱셈 결과 부호 뒤집기.
    pub mul_negate: bool,
    /// 계수 2 사용.
    pub mul_coef2: bool,
    /// 계수 바이트 자체가 곱수.
    pub mul_cc_coef: bool,
    /// 곱셈 결과가 0.
    pub mul_zero: bool,
    /// 특수 번호.
    pub slot: u8,
    /// 슬롯 0x10 중 쓰기 제어가 없는 것.
    pub imm50d0: bool,
    /// 원본 값을 다음 명령의 곱수로 넘기는가.
    pub latches_src: bool,
    /// 곱셈·50/d0의 피연산자 링 오프셋.
    pub op_mem: u8,
    /// 피연산자 즉값 시프트.
    pub op_imm_shift: u8,
    /// 피연산자가 래치에서 오는가.
    pub op_from_latch: bool,
    /// 아래쪽 절반 곱셈 묶음의 첫 피연산자 필드.
    pub lower_run_mem: u8,
    /// 점프 종류.
    pub jump: Jump,
    /// 점프 목적지.
    pub jump_dest: u16,
    /// 바깥 RAM 읽기.
    pub eram_read: bool,
    /// 바깥 RAM 쓰기.
    pub eram_write: bool,
    /// 두 번째 탭으로 읽기.
    pub eram_second_tap: bool,
}

impl Instr {
    /// 빈 명령.
    pub const fn new() -> Self {
        Self {
            ii: 0,
            rr: 0,
            cc: 0,
            op: Op::Skip,
            src: Src::None,
            mem_offs: 0,
            scaler: 7,
            imm_shift: 0,
            writes_acc: false,
            acc_b: false,
            replace: false,
            abs: false,
            zero_coef: false,
            mul_lower: false,
            mul_negate: false,
            mul_coef2: false,
            mul_cc_coef: false,
            mul_zero: false,
            slot: 0,
            imm50d0: false,
            latches_src: false,
            op_mem: 0,
            op_imm_shift: 0,
            op_from_latch: false,
            lower_run_mem: 0,
            jump: Jump::None,
            jump_dest: 0,
            eram_read: false,
            eram_write: false,
            eram_second_tap: false,
        }
    }
}

impl Default for Instr {
    fn default() -> Self {
        Self::new()
    }
}

/// 샘플마다 바뀌는 상태 전부.
pub struct Runtime {
    /// 들어온 왼쪽 소리.
    pub audio_in_l: i32,
    /// 들어온 오른쪽 소리.
    pub audio_in_r: i32,
    /// 나간 왼쪽 소리.
    pub audio_out_l: i32,
    /// 나간 오른쪽 소리.
    pub audio_out_r: i32,
    /// 누산기 흐름: A는 0..3, B는 3..6.
    pub accs: [i32; 6],
    /// 바깥 RAM에서 읽은 값.
    pub eram_read_value: i32,
    /// 슬롯 0x10 쓰기 래치.
    pub eram_write_latch: i32,
    /// 슬롯 0x13 두 번째 탭 오프셋.
    pub eram_second_tap_offs: i32,
    /// 슬롯 0x14 곱셈 계수 1.
    pub multipl_coef1: i32,
    /// 슬롯 0x15 곱셈 계수 2.
    pub multipl_coef2: i32,
    /// 슬롯 0x18 내보낼 값.
    pub audio_out: i32,
    /// 슬롯 0x1e 들어온 값.
    pub audio_in: i32,
    /// 점프가 대기 중인가(0 또는 1).
    pub jump_pending: i32,
    /// 아래쪽 곱셈이 쓸 곱수 입력.
    pub mul_input: i32,
    /// 링 회전 위치(샘플마다 1씩 감소).
    pub buffer_pos: u8,
    /// 바깥 RAM 위치(샘플마다 1씩 감소).
    pub eram_pos: u16,
    /// 안쪽 링.
    pub iram: [i32; DATA_RING_SIZE],
    /// 바깥 지연 RAM.
    pub eram: [i32; ERAM_SIZE],
}

impl Runtime {
    /// 전부 0인 상태.
    pub const fn new() -> Self {
        Self {
            audio_in_l: 0,
            audio_in_r: 0,
            audio_out_l: 0,
            audio_out_r: 0,
            accs: [0; 6],
            eram_read_value: 0,
            eram_write_latch: 0,
            eram_second_tap_offs: 0,
            multipl_coef1: 0,
            multipl_coef2: 0,
            audio_out: 0,
            audio_in: 0,
            jump_pending: 0,
            mul_input: 0,
            buffer_pos: 0,
            eram_pos: 0,
            iram: [0; DATA_RING_SIZE],
            eram: [0; ERAM_SIZE],
        }
    }

    /// 전부 0으로 되돌린다.
    pub fn clear(&mut self) {
        self.audio_in_l = 0;
        self.audio_in_r = 0;
        self.audio_out_l = 0;
        self.audio_out_r = 0;
        self.accs = [0; 6];
        self.eram_read_value = 0;
        self.eram_write_latch = 0;
        self.eram_second_tap_offs = 0;
        self.multipl_coef1 = 0;
        self.multipl_coef2 = 0;
        self.audio_out = 0;
        self.audio_in = 0;
        self.jump_pending = 0;
        self.mul_input = 0;
        self.buffer_pos = 0;
        self.eram_pos = 0;
        self.iram = [0; DATA_RING_SIZE];
        self.eram.fill(0);
    }

    /// 바깥 RAM만 지운다.
    pub fn clear_eram(&mut self) {
        self.eram.fill(0);
        self.eram_pos = 0;
        self.eram_read_value = 0;
    }

    /// 링에서 읽는다.
    pub fn read_ring(&self, mem_offs: u8) -> i32 {
        self.iram[((mem_offs as u32 + self.buffer_pos as u32) & DATA_RING_MASK) as usize]
    }

    /// 링에 쓴다.
    pub fn write_ring(&mut self, mem_offs: u8, value: i32) {
        self.iram[((mem_offs as u32 + self.buffer_pos as u32) & DATA_RING_MASK) as usize] = value;
    }

    /// 패스 끝: 두 링이 한 칸씩 뒤로 간다.
    pub fn end_of_pass(&mut self) {
        self.audio_out_l = self.audio_out;
        self.buffer_pos = (self.buffer_pos.wrapping_sub(1)) & DATA_RING_MASK as u8;
        self.eram_pos = self.eram_pos.wrapping_sub(1);
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

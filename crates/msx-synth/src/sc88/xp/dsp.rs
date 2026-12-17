// made in Kim.T.W. 수정일 : 2026-12-13
//! XP 안의 효과 DSP — 프로그램 288 칸, 안쪽 램 3 쪽(IRAM1·2·3), 바깥 램(ERAM) 65536 낱말.
//!
//! 원본: gearmulator `ronaldo/custom_chips/xp/{xp_dsp.cpp, xp_dsp.h, xp_dsp_ops.h, xp_dsp_state.h, xp_dsp_naive.cpp}` (GPL-3.0).
//! 원본에는 코드를 미리 번역해 두는 JIT 길이 따로 있지만 여기서는 쓰지 않는다. 풀이 길(naive) 하나만 옮겼다.
//! 풀이 길은 칸마다 PRAM·CRAM 낱말을 그때그때 풀어서 돌리므로 "프로그램을 다시 짜는" 단계가 필요 없다.
//!
//! 계산 규칙: 안쪽 램은 24비트, 누산기는 29비트로 돌아 감기고, 곱은 29비트로 포화하며, 나눗셈은 0 쪽으로 버린다.
//! 믹서 보내기(목소리 → IRAM)는 원본이 "프레임 앞에서 한꺼번에 더하기"로 빠르게 하는 길도 있는데,
//! 결과가 같으니 여기서는 원본 풀이 길처럼 DSP 한 칸마다 해당 보내기를 더한다.
//!
//! 빠르게 돌리는 길(`Dsp::step`)은 풀이 길(`execute_slot`, `step_linked` 와 시험의 기준이 쓴다)과 결과가 비트까지 같다.
//! 프로그램 낱말을 쓸 때 한 번만 풀어 두고, 래치·누산기를 레지스터에 두며, 아무 일도 안 하는 칸은 건너뛰고,
//! 프로그램이 안 건드리는 IRAM 칸으로 가는 믹서 보내기는 프레임 앞에서 한꺼번에 더한다 (건드리는 칸은 제 순서대로).
//! 시험 `fast_frame_matches_reference_on_random_programs` 가 무작위 프로그램으로 두 길을 맞춰 본다.

use core::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

/// 프로그램 칸 수 (PRAM·CRAM 같은 칸 수)
pub const PROGRAM_SLOTS: usize = 288;
/// 한 프레임에 돌 수 있는 DSP 칸 수의 위쪽 한계
pub const EXECUTION_SLOTS: usize = 256;
/// 안쪽 램 한 쪽의 낱말 수
pub const IRAM_SLOTS: usize = 64;
/// 바깥 램 낱말 수
pub const ERAM_WORDS: usize = 0x10000;
/// 직렬 한 줄에 한 프레임에 실리는 낱말 수
pub const SERIAL_WORDS: usize = 32;
/// 직렬 줄 수 (A, B, C, D)
pub const SERIAL_BUSES: usize = 4;
/// 0x3932 의 이 비트가 켜지면 B/C/D 를 다른 방식으로 묶는다 (XP3)
pub const ALTERNATE_BCD_PACKING_3932: u16 = 0x0020;

/// 직렬 줄 이름
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialBus {
    /// A 줄 (SDOA·SDIA)
    A = 0,
    /// B 줄
    B = 1,
    /// C 줄 (SC-88 은 여기에 왼쪽·오른쪽이 같이 실린다)
    C = 2,
    /// D 줄
    D = 3,
}

/// 믹서 보내기 한 번: 어느 IRAM 칸에 얼마를 더하나
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixerSend {
    /// 목적지 IRAM 칸 (0..64)
    pub destination: usize,
    /// 더할 값 (부호 있음)
    pub contribution: i64,
}

/// 한 프레임의 믹서 보내기: 목소리 64 x 보내기 4
pub type MixerFrame = [[MixerSend; 4]; 64];

/// 한 프레임 돌리는 방법
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepRequest {
    /// DSP 프로그램을 돌릴지
    pub execute_program: bool,
    /// 직렬 입력을 받을지
    pub serial_input_enabled: bool,
    /// 0x3924 값
    pub serial_audio0_config: u16,
    /// 0x3926 값
    pub serial_audio1_config: u16,
    /// 직렬 출력을 내보낼지
    pub serial_output_enabled: bool,
    /// 이 프레임에 돌 칸 수 (목소리 수 x 4, 많아야 256)
    pub execution_slots: usize,
}

impl StepRequest {
    /// 아무것도 안 하는 기본 요청 (프로그램 정지, 칸 256)
    pub const fn new() -> Self {
        StepRequest {
            execute_program: false,
            serial_input_enabled: false,
            serial_audio0_config: 0xffff,
            serial_audio1_config: 0xffff,
            serial_output_enabled: false,
            execution_slots: EXECUTION_SLOTS,
        }
    }
}

impl Default for StepRequest {
    fn default() -> Self {
        Self::new()
    }
}

/// 바깥 램 읽기 예약 하나 (몇 칸 뒤에 값이 래치에 들어오나)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingEramRead {
    /// 남은 칸 수 (음수면 비어 있음)
    pub countdown: i32,
    /// 들어올 값
    pub value: i32,
}

/// DSP 의 작은 상태 (래치·카운터·직렬 줄). 크기가 1 KB 쯤이라 통째로 만들어 대입해도 된다.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DspRegs {
    /// 누산기 (매 칸 29비트로 부호 확장)
    pub accumulator: i64,
    /// IRAM 읽기 래치
    pub iram_read_latch: i64,
    /// 곱 결과 래치 (29비트 포화)
    pub multiply_result_latch: i64,
    /// 곱 되먹임 래치
    pub multiply_feedback_latch: i64,
    /// ERAM 읽기 래치
    pub eram_read_latch: i64,
    /// ERAM 쓰기 대기 값
    pub eram_pending_write_value: i64,
    /// IRAM3 변수 래치
    pub iram3_parameter_latch: u16,
    /// 누산기로 정한 ERAM 오프셋
    pub eram_indexed_offset: u16,
    /// ERAM 명령의 첫 낱말이 이미 왔나
    pub eram_prefix_pending: u8,
    /// 대기 중인 ERAM 접근이 쓰기인가
    pub eram_pending_write: u8,
    /// ERAM 오프셋 위쪽 비트
    pub eram_offset_high: u8,
    /// IRAM1·2 중 어느 쪽을 믹서가 쓰는지 (프레임마다 뒤집힘)
    pub iram_sel_phase: u8,
    /// 앞선 곱이 음수 소수부를 버렸나 (D~F 연산이 1~2 를 더 뺀다)
    pub multiply_negative_fraction: u8,
    /// ERAM 읽기 예약 2 개
    pub pending_eram_reads: [PendingEramRead; 2],
    /// ERAM 기준 위치 (프레임마다 1 줄어듦)
    pub eram_pos: u32,
    /// 이번 프레임에 내보낸 IRAM 낱말 자리
    pub output_word_position: u32,
    /// B/C/D 중 다음에 내보낼 줄 (0..3)
    pub dac_port_position: u8,
    /// 비트 0/1: OUTP0/1 높낮이, 비트 2: OUTP0 떨어짐 래치
    pub output_pins: u8,
    /// 이번 프레임에 믹서가 이미 지운 IRAM 칸 (비트마다 한 칸)
    pub mixer_initialized: u64,
    /// 직렬 입력 받은 자리 (A, B)
    pub serial_input_node: [i64; 2],
    /// 직렬 입력 낱말 수 (A, B)
    pub serial_input_count: [u32; 2],
    /// 직렬 입력 읽은 자리 (A, B)
    pub serial_input_index: [u32; 2],
    /// 직렬 출력 낱말 수 (A~D)
    pub serial_output_count: [u32; SERIAL_BUSES],
    /// 직렬 입력 낱말 (A, B)
    pub serial_input: [[i32; SERIAL_WORDS]; 2],
    /// 직렬 출력 낱말 (A~D)
    pub serial_output: [[i32; SERIAL_WORDS]; SERIAL_BUSES],
}

impl DspRegs {
    /// 전부 0 인 처음 상태 (원본 `Dsp` 를 새로 만들었을 때와 같다)
    pub const fn new() -> Self {
        DspRegs {
            accumulator: 0,
            iram_read_latch: 0,
            multiply_result_latch: 0,
            multiply_feedback_latch: 0,
            eram_read_latch: 0,
            eram_pending_write_value: 0,
            iram3_parameter_latch: 0,
            eram_indexed_offset: 0,
            eram_prefix_pending: 0,
            eram_pending_write: 0,
            eram_offset_high: 0,
            iram_sel_phase: 0,
            multiply_negative_fraction: 0,
            pending_eram_reads: [PendingEramRead { countdown: -1, value: 0 }; 2],
            eram_pos: 0,
            output_word_position: 0,
            dac_port_position: 0,
            output_pins: 0,
            mixer_initialized: 0,
            serial_input_node: [0; 2],
            serial_input_count: [0; 2],
            serial_input_index: [0; 2],
            serial_output_count: [0; SERIAL_BUSES],
            serial_input: [[0; SERIAL_WORDS]; 2],
            serial_output: [[0; SERIAL_WORDS]; SERIAL_BUSES],
        }
    }
}

impl Default for DspRegs {
    fn default() -> Self {
        Self::new()
    }
}

/// DSP 가 돌리는 동안 읽고 쓰는 모든 것
#[derive(Clone)]
pub struct DspState {
    /// 래치·카운터·직렬 줄
    pub r: DspRegs,
    /// 안쪽 램: `[0]` IRAM1 (믹서/DSP 가 번갈아 쓰는 쪽), `[1]` IRAM2, `[2]` IRAM3 (램프 변수·목표), `[3]` 안 씀 (칸 번호 계산이 2비트로 끝나게 둔 빈 쪽)
    pub iram: [[u32; IRAM_SLOTS]; 4],
    /// 바깥 램 (24비트 낱말, 1 MB 중 256 KB)
    pub eram: [u32; ERAM_WORDS],
}

impl DspState {
    /// 전부 0 인 처음 상태
    pub const fn new() -> Self {
        DspState {
            r: DspRegs::new(),
            iram: [[0; IRAM_SLOTS]; 4],
            eram: [0; ERAM_WORDS],
        }
    }

    /// 제자리에서 전부 0 으로 되돌린다 (큰 값을 스택에 만들지 않는다)
    pub fn clear(&mut self) {
        self.r = DspRegs::new();
        for page in self.iram.iter_mut() {
            page.fill(0);
        }
        self.eram.fill(0);
    }
}

impl Default for DspState {
    fn default() -> Self {
        Self::new()
    }
}

/// 한 프레임 안에서 칸 번호를 따라가는 상태 (`cycle`·`pc` 는 풀이 길만 쓴다)
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct FrameContext {
    request: StepRequest,
    cycle: usize,
    pc: usize,
}

// ---------------------------------------------------------------------------------------------
// 산술 도우미 (xp_dsp_ops.h)
// ---------------------------------------------------------------------------------------------

/// `bits` 비트 값을 부호 있는 수로 넓힌다
pub(super) const fn sign_extend(value: u64, bits: u32) -> i64 {
    let mask = (1u64 << bits) - 1;
    let value = value & mask;
    (value ^ (1u64 << (bits - 1))).wrapping_sub(1u64 << (bits - 1)) as i64
}

pub(super) fn saturate(value: i64, bits: u32) -> i64 {
    let minimum = -(1i64 << (bits - 1));
    let maximum = (1i64 << (bits - 1)) - 1;
    value.clamp(minimum, maximum)
}

pub(super) fn encode24(value: i64) -> u32 {
    (saturate(value, 24) as u32) & 0x00ff_ffff
}

/// 직렬 낱말 하나를 B/C/D 에 어떻게 싣는지 (SC-88 은 쓰지 않음, 8850 용)
pub fn encode_bcd_packet(word: i32, serial_format_3932: u16) -> u32 {
    let word = (word as u32) & 0x00ff_ffff;
    if (serial_format_3932 & ALTERNATE_BCD_PACKING_3932) == 0 {
        let sign = (word >> 23) & 1;
        return (sign << 19) | (sign << 18) | ((word >> 6) & 0x0003_ffff);
    }
    let high = (word >> 21) & 7;
    (high << 17) | (high << 14) | ((word >> 7) & 0x0000_3fff)
}

/// IRAM3 변수 칸 수 (0x3926 의 위쪽 바이트 아래 5비트)
pub fn iram3_partition_count(serial_audio1_config: u16) -> u8 {
    ((serial_audio1_config >> 8) & 0x1f) as u8
}

fn iram3_parameter_read_boundary(partition_count: u8) -> u8 {
    (IRAM_SLOTS as u8).wrapping_sub(partition_count)
}

fn decode_cram_immediate(cram: u16) -> i64 {
    let mut result = sign_extend((cram & 0x7fff) as u64, 15);
    if (cram & 0x8000) != 0 {
        result *= 1i64 << 13;
    }
    result
}

fn cram_coefficient(cram: u16) -> i64 {
    const SHIFTS: [u32; 4] = [0, 1, 2, 4];
    sign_extend((cram & 0x3fff) as u64, 14) * (1i64 << SHIFTS[(cram >> 14) as usize])
}

/// 곱이 버린 소수부가 음수였나: 정확한 곱이 음수이고 분모(2^shift)로 나누어떨어지지 않음
fn multiply_negative_fraction(numerator: i64, shift: u32) -> bool {
    numerator < 0 && (numerator & ((1i64 << shift) - 1)) != 0
}

fn mixer_iram(s: &mut DspState) -> &mut [u32; IRAM_SLOTS] {
    if s.r.iram_sel_phase != 0 {
        &mut s.iram[1]
    } else {
        &mut s.iram[0]
    }
}

fn queue_eram_read(r: &mut DspRegs, value: i32, countdown: i32) {
    for pending in r.pending_eram_reads.iter_mut() {
        if pending.countdown >= 0 {
            continue;
        }
        pending.value = value;
        pending.countdown = countdown;
        return;
    }
}

fn consume_serial_input(r: &mut DspRegs, bus: SerialBus) -> i64 {
    let port = bus as usize;
    if r.serial_input_index[port] < r.serial_input_count[port] {
        r.serial_input_node[port] = r.serial_input[port][r.serial_input_index[port] as usize] as i64;
        r.serial_input_index[port] += 1;
    }
    r.serial_input_node[port]
}

fn replace_mixer(s: &mut DspState, destination: usize, value: i64) {
    if destination >= IRAM_SLOTS {
        return;
    }
    mixer_iram(s)[destination] = encode24(value);
    s.r.mixer_initialized |= 1u64 << destination;
}

fn accumulate_mixer(s: &mut DspState, destination: usize, value: i64) {
    if destination >= IRAM_SLOTS {
        return;
    }
    if (s.r.mixer_initialized & (1u64 << destination)) == 0 {
        replace_mixer(s, destination, 0);
    }
    let current = sign_extend(mixer_iram(s)[destination] as u64, 24);
    mixer_iram(s)[destination] = encode24(current + value);
}

fn begin_frame(s: &mut DspState, request: &StepRequest) -> FrameContext {
    let mut context = FrameContext { request: *request, cycle: 0, pc: 0 };
    context.request.execution_slots = request.execution_slots.min(EXECUTION_SLOTS);
    s.r.serial_input_index = [0; 2];
    s.r.serial_output_count = [0; SERIAL_BUSES];
    s.r.output_word_position = 0;
    s.r.dac_port_position = 0;
    s.r.output_pins &= 3;
    context
}

/// 프레임 끝: 프로그램을 돌렸으면 ERAM 기준이 1 줄고, IRAM 쪽은 프로그램이 멈춰 있어도 뒤집힌다.
fn end_frame(s: &mut DspState, context: &FrameContext) {
    if context.request.execute_program {
        s.r.eram_pos = s.r.eram_pos.wrapping_sub(1) & 0xffff;
    }
    s.r.iram_sel_phase = if s.r.iram_sel_phase == 0 { 1 } else { 0 };
}

// ---------------------------------------------------------------------------------------------
// 풀이 길 (xp_dsp_naive.cpp)
// ---------------------------------------------------------------------------------------------

/// 한 칸이 읽는 래치 모음 (칸 계산 함수가 `DspRegs` 통째가 아니라 이 작은 값만 보게 한다).
/// 빠른 길은 프레임 동안 이 값을 지역 변수로 들고 있다가 끝에 `DspRegs` 에 돌려 쓴다.
#[derive(Clone, Copy)]
struct Latch {
    iram_read_latch: i64,
    multiply_result_latch: i64,
    multiply_feedback_latch: i64,
    eram_read_latch: i64,
    iram3_parameter_latch: u16,
    multiply_negative_fraction: u8,
}

impl Latch {
    #[inline(always)]
    fn of(r: &DspRegs) -> Self {
        Latch {
            iram_read_latch: r.iram_read_latch,
            multiply_result_latch: r.multiply_result_latch,
            multiply_feedback_latch: r.multiply_feedback_latch,
            eram_read_latch: r.eram_read_latch,
            iram3_parameter_latch: r.iram3_parameter_latch,
            multiply_negative_fraction: r.multiply_negative_fraction,
        }
    }
}

#[inline(always)]
fn execute_primary(r: &Latch, function: u8, mode: u8, cram: u16, accumulator: i64) -> i64 {
    match function {
        1 => accumulator,
        2 => accumulator + r.iram_read_latch,
        3 => accumulator + r.multiply_result_latch,
        4 => r.iram_read_latch,
        5 => r.multiply_result_latch,
        6 => -accumulator,
        7 => r.iram_read_latch - accumulator,
        8 => r.multiply_result_latch - accumulator,
        9 => r.iram_read_latch + r.multiply_result_latch,
        10 => accumulator.min(r.iram_read_latch),
        11 => accumulator.max(r.iram_read_latch),
        12 => {
            if mode == 2 {
                return accumulator + (r.multiply_result_latch >> 13);
            }
            if mode == 3 {
                r.multiply_result_latch >> 13
            } else {
                accumulator
            }
        }
        13 => {
            if mode == 0 {
                return accumulator;
            }
            const ACCUMULATOR_MASK: i64 = (1i64 << 29) - 1;
            // 비트 15 가 있으면 부호 없는 15비트 값을 보호 비트 쪽으로 민다. 없으면 24비트 길에 맞춰 부호 확장한다 (XP3 확인).
            let mut immediate = if (cram & 0x8000) != 0 {
                ((cram & 0x7fff) as i64) << 13
            } else {
                sign_extend((cram & 0x7fff) as u64, 15) & 0x00ff_ffff
            };
            immediate &= ACCUMULATOR_MASK;
            let acc = accumulator & ACCUMULATOR_MASK;
            if mode == 1 {
                acc & immediate
            } else if mode == 2 {
                acc | immediate
            } else {
                acc ^ immediate
            }
        }
        14 => {
            let immediate = decode_cram_immediate(cram);
            if mode == 0 {
                return accumulator.min(immediate);
            }
            let same_sign = (accumulator < 0) == (immediate < 0);
            if mode == 2 {
                return if same_sign { accumulator.min(immediate) } else { accumulator.max(immediate) };
            }
            if mode == 3 {
                return if same_sign { accumulator.max(immediate) } else { accumulator.min(immediate) };
            }
            accumulator.max(immediate)
        }
        15 => {
            let immediate = decode_cram_immediate(cram);
            match mode {
                0 => accumulator + immediate,
                1 => r.iram_read_latch + immediate,
                2 => r.multiply_result_latch + immediate,
                _ => -accumulator + immediate,
            }
        }
        _ => accumulator,
    }
}

/// 곱을 발행했는지·다음 곱 값·음수 소수부·곱 입력을 같이 돌려주는 묶음
struct MultiplyOut {
    issued: bool,
    next: i64,
    negative_fraction: bool,
    input: i64,
}

/// 병렬 ALU (op 0x30): 곱 발행과 누산 연산, 뒤처리를 한 칸에 한다.
#[inline(always)]
fn execute_parallel(r: &Latch, cram: u16, accumulator: i64, m: &mut MultiplyOut) -> i64 {
    if (cram & 0x0200) != 0 {
        let input_select = ((cram >> 4) & 3) as usize;
        let inputs = [r.multiply_feedback_latch, saturate(accumulator, 24), r.iram_read_latch, r.eram_read_latch];
        m.input = inputs[input_select];
        let saturated = saturate(accumulator, 24);
        let factor_select = (cram >> 6) & 3;
        let mut factor: i64 = match factor_select {
            0 => (saturated & 0x0fff) << 3,
            1 => (saturated & 0x7f_ffff) >> 8,
            2 => saturated >> 8,
            _ => sign_extend(r.iram3_parameter_latch as u64, 16),
        };
        if (cram & 0x0100) != 0 {
            factor = 0x7fff - factor;
            if factor_select >= 2 {
                factor -= 0x8000;
            }
        }
        const SHIFTS: [u32; 4] = [0, 1, 2, 4];
        let numerator = (m.input * factor) * (1i64 << SHIFTS[(cram >> 14) as usize]);
        m.next = saturate(numerator / 32768, 29);
        m.negative_fraction = multiply_negative_fraction(numerator, 15);
        m.issued = true;
    }

    let nf1 = i64::from(r.multiply_negative_fraction != 0);
    let mut result = accumulator;
    match cram & 0x0f {
        0 => result = accumulator + r.multiply_result_latch + r.iram_read_latch,
        2 => result = accumulator + r.iram_read_latch,
        3 => result = accumulator + r.multiply_result_latch,
        4 => result = r.iram_read_latch,
        5 => result = r.multiply_result_latch,
        6 => result = -accumulator,
        7 => result = r.iram_read_latch - accumulator,
        8 => result = r.multiply_result_latch - accumulator,
        9 => result = r.iram_read_latch + r.multiply_result_latch,
        10 => result = accumulator.min(r.iram_read_latch),
        11 => result = accumulator.max(r.iram_read_latch),
        12 => result = r.iram_read_latch + r.multiply_result_latch - accumulator,
        // D~F 는 앞선 곱이 버린 음수 소수부도 함께 뺀다 (XP3 확인).
        13 => result = accumulator + r.multiply_result_latch - r.iram_read_latch - nf1,
        14 => result = r.multiply_result_latch - r.iram_read_latch - accumulator - nf1 * 2,
        15 => result = r.multiply_result_latch - r.iram_read_latch - nf1 * 2,
        _ => {}
    }

    match (cram >> 11) & 7 {
        1 => {
            if result < 0 {
                result = -result;
            }
        }
        2 => result = sign_extend(result as u64, 24),
        3 => result = (result * 2) | (((result >> 23) ^ (result >> 6) ^ (result >> 1)) & 1),
        4 => {
            result &= 0x00ff_ffff;
            if (((result >> 23) ^ (result >> 22)) & 1) != 0 {
                result ^= 0x007f_ffff;
            }
            result = sign_extend(result as u64, 24);
        }
        5 => {
            result = sign_extend(result as u64, 24);
            if result < 0 {
                result = !result;
            }
        }
        _ => {}
    }
    if (cram & 0x0400) != 0 {
        result = sign_extend(result as u64, 24);
    }
    result
}

/// 바깥 램 예약을 한 칸 앞당기고, 첫 낱말이 열어 둔 명령의 둘째 낱말이면 접근한다 (새 명령은 열지 않는 칸용).
#[inline(always)]
fn settle_eram(r: &mut DspRegs, eram: &mut [u32; ERAM_WORDS], l: &mut Latch, eram_field: u16) {
    for pending in r.pending_eram_reads.iter_mut() {
        if pending.countdown < 0 {
            continue;
        }
        pending.countdown -= 1;
        if pending.countdown != 0 {
            continue;
        }
        l.eram_read_latch = pending.value as i64;
        pending.countdown = -1;
    }
    if r.eram_prefix_pending != 0 {
        let offset = ((r.eram_offset_high as u32) << 9) | (eram_field & 0x01ff) as u32;
        let address = (r.eram_pos.wrapping_add(offset) & 0xffff) as usize;
        if r.eram_pending_write != 0 {
            eram[address] = encode24(r.eram_pending_write_value);
        } else {
            let value = sign_extend(eram[address] as u64, 24) as i32;
            queue_eram_read(r, value, 1);
        }
        r.eram_prefix_pending = 0;
    }
}

fn branch_taken(acc: i64, condition: u8) -> bool {
    match condition {
        0 => acc == 0,
        1 => acc != 0,
        3 | 5 | 13 | 14 => true,
        6 | 8 => acc >= 0,
        7 | 9 => acc < 0,
        10 => acc > 0,
        11 => acc <= 0,
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// 빠른 길 (한 프레임 통째) — 풀이 길 `execute_slot` 과 결과가 비트까지 같다 (시험이 무작위 프로그램으로 맞춰 본다)
// ---------------------------------------------------------------------------------------------
// 달라지는 점은 계산 순서가 아니라 일을 하는 방식뿐이다:
// - 프로그램 낱말은 쓸 때 한 번만 풀어 `Pre` 로 들고 있다 (칸마다 풀지 않는다). 곱 계수도 미리 구해 둔다.
// - 래치·누산기·IRAM 은 프레임 동안 지역 변수에 두고 끝에 `DspState` 로 돌려 쓴다 (칸마다 메모리를 오가지 않는다).
// - IRAM1·2·3 의 주소 풀이(쪽·위상 따라 갈라지는 것)는 표로 한 번에 한다.
// - 프레임에 변하지 않는 값(IRAM3 변수 칸 수, 직렬 설정)은 프레임 앞에서 한 번만 풀어 둔다.
// - 아무 일도 안 하는 칸(NOP)은 곧바로 지나가고, 바깥 램·입출력은 해당 칸에서만 일한다.

/// 이 칸이 아무 일도 안 한다 (저장·입출력·바깥 램·함수·곱 없음)
const F_NOP: u8 = 1;
/// 바깥 램 명령의 첫 낱말을 준비한다 (`eram & 0x180`)
const F_ERAM: u8 = 2;
/// IRAM 읽기 (store == 1)
const F_READ: u8 = 4;
/// IRAM 쓰기 (store == 2 또는 3)
const F_WRITE: u8 = 8;
/// 직렬·DAC 입출력이나 OUTP 핀을 만진다 (`io_ctrl` 이 0 도 3 도 아님)
const F_IO: u8 = 16;
/// 곱을 발행한다 (함수 1~12)
const F_MULT: u8 = 32;
/// 메모리 주소가 IRAM3 쪽이다 (`memaddr >= 0xc0`)
const F_IRAM3: u8 = 64;
/// 함수 0 의 op 0x20 (누산기로 정한 바깥 램 읽기)
const F_OP20: u8 = 128;

/// `Pre::kind`: 일반 길
const KIND_GENERIC: u8 = 0;
/// `Pre::kind`: 함수 1~11·13~15 (곱 발행과 누산 연산)
const KIND_SIMPLE: u8 = 1;
/// `Pre::kind`: 병렬 ALU (op 0x30)
const KIND_PARALLEL: u8 = 2;
/// `Pre::kind`: 함수 0 의 op 0x00 (누산기를 그대로 두고 안쪽 램 읽기·쓰기만 한다)
const KIND_MOVE: u8 = 3;

/// 믹서 프레임의 목소리 수 (`MixerFrame` 의 길이)
const MAX_MIXER_VOICES: usize = 64;

/// 안쪽 램 주소를 한 번에 풀어 주는 표: `[위상][memaddr]` → `[[u32; 64]; 4]` 의 평평한 번호 (쪽 * 64 + 칸).
/// 00-7f: 쪽 = 비트6 XOR 위상, 칸 = 아래 6비트. 80-bf: 쪽 = 비트5, 칸 = 0x20 + 아래 5비트. c0-ff: IRAM3(쪽 2).
const fn iram_flat_index(phase: u8, memaddr: u8) -> u8 {
    if memaddr < 0x80 {
        let bank = ((memaddr >> 6) ^ phase) & 1;
        return bank * 64 + (memaddr & 0x3f);
    }
    if memaddr < 0xc0 {
        let bank = (memaddr >> 5) & 1;
        return bank * 64 + 0x20 + (memaddr & 0x1f);
    }
    128 + (memaddr & 0x3f)
}

/// PRAM·CRAM 낱말 한 칸을 미리 푼 것
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Pre {
    /// 곱 계수 (`cram_coefficient`)
    coef: i32,
    cram: u16,
    eram: u16,
    io_ctrl: u8,
    store: u8,
    memaddr: u8,
    op: u8,
    flags: u8,
    /// 빠른 길로 갈 수 있는 종류 (`KIND_*`)
    kind: u8,
    /// 위상 0·1 에서의 안쪽 램 평평한 번호
    addr: [u8; 2],
}

impl Pre {
    /// 전부 0 인 낱말과 계수를 푼 것
    pub(super) const ZERO: Pre =
        Pre { coef: 0, cram: 0, eram: 0, io_ctrl: 0, store: 0, memaddr: 0, op: 0, flags: F_NOP, kind: KIND_GENERIC, addr: [0, 64] };

    pub(super) fn decode(word: u32, cram: u16) -> Pre {
        let word = word & 0x0fff_ffff;
        let io_ctrl = ((word >> 25) & 7) as u8;
        let eram = ((word >> 16) & 0x01ff) as u16;
        let store = ((word >> 14) & 3) as u8;
        let memaddr = ((word >> 6) & 0xff) as u8;
        let op = (word & 0x3f) as u8;
        let function = op & 0x0f;
        let mut flags = 0u8;
        if (eram & 0x0180) != 0 {
            flags |= F_ERAM;
        }
        if store == 1 {
            flags |= F_READ;
        } else if store >= 2 {
            flags |= F_WRITE;
        }
        if io_ctrl != 0 && io_ctrl != 3 {
            flags |= F_IO;
        }
        if (1..=12).contains(&function) {
            flags |= F_MULT;
        }
        if store == 1 && memaddr >= 0xc0 {
            flags |= F_IRAM3;
        }
        if op == 0x20 {
            flags |= F_OP20;
        }
        if flags == 0 && function == 0 && op != 0x10 && op != 0x30 {
            flags = F_NOP;
        }
        // 바깥 램·입출력·IRAM3 변수·분기가 없는 흔한 칸은 갈래가 적은 빠른 길로 보낸다 (함수 12 는 직렬 입력을 읽어서 뺀다)
        let plain = (flags & (F_ERAM | F_IO | F_IRAM3 | F_OP20)) == 0;
        let kind = if !plain || flags == F_NOP {
            KIND_GENERIC
        } else if function != 0 && function != 12 {
            KIND_SIMPLE
        } else if op == 0x30 {
            KIND_PARALLEL
        } else if function == 0 && op == 0x00 {
            KIND_MOVE
        } else {
            KIND_GENERIC
        };
        Pre {
            coef: cram_coefficient(cram) as i32,
            cram,
            eram,
            io_ctrl,
            store,
            memaddr,
            op,
            flags,
            kind,
            addr: [iram_flat_index(0, memaddr), iram_flat_index(1, memaddr)],
        }
    }
}

/// 믹서가 한 칸에 더한다. 첫 보내기면 칸을 0 에서 시작한다. 이미 24비트로 담긴 값에 0 을 더해도 그대로라서 갈래 없이 쓴다.
#[inline(always)]
fn deposit_local(mix: &mut [u32; IRAM_SLOTS], initialized: &mut u64, send: MixerSend) {
    let destination = send.destination;
    if destination >= IRAM_SLOTS {
        return;
    }
    let bit = 1u64 << destination;
    if send.contribution == 0 {
        // 쉬는 목소리: 첫 보내기만 칸을 0 으로 지우고, 나머지는 할 일이 없다
        if (*initialized & bit) == 0 {
            *initialized |= bit;
            mix[destination] = 0;
        }
        return;
    }
    let base = if (*initialized & bit) == 0 { 0 } else { sign_extend(mix[destination] as u64, 24) };
    *initialized |= bit;
    mix[destination] = encode24(base + send.contribution);
}

/// 입출력 칸 (`execute_io` 와 같다). `processing` 은 처리 쪽 IRAM.
#[inline(always)]
fn io_local(
    r: &mut DspRegs,
    processing: &[u32; IRAM_SLOTS],
    io_ctrl: u8,
    serial_state_enabled: bool,
    serial_output_enabled: bool,
    serial_audio0_config: u16,
    serial_audio1_config: u16,
) {
    if io_ctrl == 1 {
        if serial_state_enabled {
            let bus = SerialBus::A as usize;
            if serial_output_enabled && (r.serial_output_count[bus] as usize) < SERIAL_WORDS {
                let word = (r.output_word_position as usize) & (IRAM_SLOTS - 1);
                let value = sign_extend(processing[word] as u64, 24) as i32;
                let count = r.serial_output_count[bus] as usize;
                r.serial_output[bus][count] = value;
                r.serial_output_count[bus] += 1;
            }
            r.output_word_position = r.output_word_position.wrapping_add(1);
        }
    } else if io_ctrl == 2 {
        if serial_state_enabled {
            let bus = SerialBus::B as usize + r.dac_port_position as usize;
            let word = (r.output_word_position as usize) & (IRAM_SLOTS - 1);
            let descriptor =
                if r.dac_port_position == 0 { (serial_audio0_config >> 8) as u8 } else { serial_audio1_config as u8 };
            if serial_output_enabled && (descriptor & 0xc0) != 0 && (r.serial_output_count[bus] as usize) < SERIAL_WORDS {
                let value = sign_extend(processing[word] as u64, 24) as i32;
                let count = r.serial_output_count[bus] as usize;
                r.serial_output[bus][count] = value;
                r.serial_output_count[bus] += 1;
            }
            r.dac_port_position += 1;
            r.output_word_position = r.output_word_position.wrapping_add(1);
            if r.dac_port_position == 3 {
                r.dac_port_position = 0;
            }
        }
    } else if io_ctrl >= 4 {
        let levels = io_ctrl & 3;
        if (r.output_pins & 1) != 0 && (levels & 1) == 0 {
            r.output_pins |= 4;
        }
        r.output_pins = (r.output_pins & 4) | levels;
    }
}

/// 빠른 길 한 프레임의 진행 자리. 프레임을 칸 몇 개씩 끊어 돌릴 수 있게 (두 칩이 직렬로 이어진 XV-3080, [`Dsp::step_linked`])
/// 칸 사이에 지니는 값을 여기 둔다. 끊지 않고 한 번에 돌리면 예전 `run_frame` 과 하는 일이 같다.
pub(super) struct Cursor {
    /// 다음에 돌 칸 (0..slots)
    cycle: usize,
    slots: usize,
    pc: usize,
    phase: usize,
    acc: i64,
    l: Latch,
    initialized: u64,
    eram_busy: bool,
    deferred: [u8; MAX_MIXER_VOICES],
    any_deferred: bool,
}

/// 직렬 A 줄로 이어진 상대 칩 (빠른 길이 칸마다 묻는다). 이어지지 않은 칩은 [`NoLink`] — 그 길은 예전과 똑같이 컴파일된다.
pub(super) trait Link {
    /// 이어졌나 (아니면 아래 함수는 불리지 않는다)
    const ON: bool;
    /// 칸 `cycle` 을 돌기 직전 (그 앞 칸들은 다 끝남)
    fn progress(&mut self, cycle: usize);
    /// 칸 `cycle` 이 SDIA 받는 자리를 읽는다: 그 값, 또는 상대가 아직 거기까지 못 와서 모르면 `None` (그 칸 앞에서 멈춘다)
    fn node(&mut self, cycle: usize) -> Option<i64>;
    /// 칸 `cycle` 에서 A 줄로 낱말 하나를 냈다
    fn produce(&mut self, cycle: usize, value: i32);
}

/// 이어지지 않은 칩
pub(super) struct NoLink;

impl Link for NoLink {
    const ON: bool = false;
    #[inline(always)]
    fn progress(&mut self, _cycle: usize) {}
    #[inline(always)]
    fn node(&mut self, _cycle: usize) -> Option<i64> {
        None
    }
    #[inline(always)]
    fn produce(&mut self, _cycle: usize, _value: i32) {}
}

/// 프레임 하나를 통째로 돌린다 (`begin_frame` 과 `end_frame` 사이). 칸 수는 `begin_frame` 이 256 이하로 줄여 둔 값이다.
fn run_frame(
    s: &mut DspState,
    pre: &[Pre; PROGRAM_SLOTS],
    mix_touch: u64,
    request: &StepRequest,
    slots: usize,
    mixer: Option<&MixerFrame>,
) {
    let mut c = run_begin(s, mix_touch, request, slots, mixer);
    run_slots(s, pre, request, mixer, &mut c, &mut NoLink);
    run_end(s, &c);
}

/// 빠른 길 프레임 시작: 프로그램이 안 건드리는 칸으로 가는 믹서 보내기를 먼저 더하고 진행 자리를 만든다
fn run_begin(s: &mut DspState, mix_touch: u64, request: &StepRequest, slots: usize, mixer: Option<&MixerFrame>) -> Cursor {
    let phase = usize::from(s.r.iram_sel_phase != 0);
    let iram = &mut s.iram;
    let run = request.execute_program;
    let mut initialized = s.r.mixer_initialized;
    // 바깥 램 읽기 예약이나 접두 낱말이 남아 있으면 모든 칸이 그것을 앞당겨야 한다
    let eram_busy = s.r.eram_prefix_pending != 0
        || s.r.pending_eram_reads[0].countdown >= 0
        || s.r.pending_eram_reads[1].countdown >= 0;
    // 믹서 보내기 (XP3 은 보내기 A 를 4v 번째 칸 앞, B·C 를 4v+2 번째 앞, D 를 4v+3 번째 앞에 더한다).
    // 프로그램이 그 칸(IRAM 믹서 쪽)을 읽거나 쓰지 않으면 칸의 앞뒤 순서가 결과에 안 닿으므로 프레임 앞에서 한꺼번에 더한다.
    // 프로그램이 건드리는 칸(`mix_touch` 비트)으로 가는 보내기만 남겨 두었다가 제 칸 앞에서 더한다.
    let mut deferred = [0u8; MAX_MIXER_VOICES];
    let mut any_deferred = false;
    if let Some(frame) = mixer {
        let mix = &mut iram[phase];
        // 칸 네 개가 다 이번 프레임 안인 목소리들
        for (sends, later_slot) in frame.iter().zip(deferred.iter_mut()).take(slots / 4) {
            let mut later = 0u8;
            for (k, send) in sends.iter().enumerate() {
                if ((mix_touch >> (send.destination & 63)) & 1) != 0 {
                    later |= 1 << k;
                } else {
                    deposit_local(mix, &mut initialized, *send);
                }
            }
            *later_slot = later;
            any_deferred |= later != 0;
        }
        // 칸 수가 4 의 배수가 아니면 끝 목소리는 앞의 보내기만 들어간다 (A 는 첫 칸, B·C 는 셋째 칸까지 있어야)
        let tail = slots % 4;
        if tail != 0 {
            let voice = slots / 4;
            let sends = &frame[voice];
            let count = if tail >= 3 { 3 } else { 1 };
            let mut later = 0u8;
            for (k, send) in sends.iter().enumerate().take(count) {
                if ((mix_touch >> (send.destination & 63)) & 1) != 0 {
                    later |= 1 << k;
                } else {
                    deposit_local(mix, &mut initialized, *send);
                }
            }
            deferred[voice] = later;
            any_deferred |= later != 0;
        }
    }
    Cursor {
        cycle: 0,
        slots,
        // 프로그램이 멈춰 있으면 칸 번호를 끝 밖에 두어 모든 칸이 곧바로 지나가게 한다 (믹서 보내기는 위에서 이미 처리됐다)
        pc: if run { 0 } else { PROGRAM_SLOTS },
        phase,
        acc: s.r.accumulator,
        l: Latch::of(&s.r),
        initialized,
        eram_busy,
        deferred,
        any_deferred,
    }
}

/// 빠른 길 프레임 끝: 지역에 두었던 래치·누산기를 돌려 쓴다
fn run_end(s: &mut DspState, c: &Cursor) {
    s.r.mixer_initialized = c.initialized;
    s.r.accumulator = c.acc;
    s.r.iram_read_latch = c.l.iram_read_latch;
    s.r.multiply_result_latch = c.l.multiply_result_latch;
    s.r.multiply_feedback_latch = c.l.multiply_feedback_latch;
    s.r.eram_read_latch = c.l.eram_read_latch;
    s.r.iram3_parameter_latch = c.l.iram3_parameter_latch;
    s.r.multiply_negative_fraction = c.l.multiply_negative_fraction;
}

/// 빠른 길 칸 돌리기: `c.cycle` 부터 끝까지. 이어진 칩(`L::ON`)이 상대가 아직 못 낸 SDIA 낱말을 읽어야 하면 그 칸 앞에서 멈추고 `false`.
/// 끝까지 돌았으면 `true`. 멈춘 자리에서 다시 부르면 이어 돈다 (결과는 한 번에 돈 것과 같다).
#[inline(always)]
fn run_slots<L: Link>(s: &mut DspState, pre: &[Pre; PROGRAM_SLOTS], request: &StepRequest, mixer: Option<&MixerFrame>, c: &mut Cursor, link: &mut L) -> bool {
    let phase = c.phase;
    let slots = c.slots;
    let start = c.cycle;
    let iram = &mut s.iram;
    let mut acc = c.acc;
    let mut l = c.l;
    let mut initialized = c.initialized;
    let mut eram_busy = c.eram_busy;
    let deferred = &c.deferred;
    let mut pc = c.pc;
    let mut stopped = slots;
    // 칸 돌리기. 보낼 것이 남은 프레임(`$defer`)과 아닌 프레임을 따로 찍어 흔한 길의 변수를 줄인다.
    macro_rules! slot_loop {
        ($defer:expr) => {
    for cycle in start..slots {
        // 이어진 칩: 상대가 낸 SDIA 낱말을 이 칸에서 읽어야 하는데 아직 모르면 이 칸 앞에서 멈춘다 (믹서 보내기도 이 칸 것은 아직 안 함)
        let mut link_node = 0i64;
        if L::ON {
            link.progress(cycle);
            if pc < PROGRAM_SLOTS {
                let p = &pre[pc];
                if (p.flags & F_MULT) != 0 && p.op == 12 {
                    match link.node(cycle) {
                        Some(v) => link_node = v,
                        None => {
                            stopped = cycle;
                            break;
                        }
                    }
                }
            }
        }
        if $defer {
            if let Some(frame) = mixer {
                let sends = &frame[cycle >> 2];
                let later = deferred[cycle >> 2];
                let mix = &mut iram[phase];
                match cycle & 3 {
                    0 if (later & 1) != 0 => deposit_local(mix, &mut initialized, sends[0]),
                    2 => {
                        if (later & 2) != 0 {
                            deposit_local(mix, &mut initialized, sends[1]);
                        }
                        if (later & 4) != 0 {
                            deposit_local(mix, &mut initialized, sends[2]);
                        }
                    }
                    3 if (later & 8) != 0 => deposit_local(mix, &mut initialized, sends[3]),
                    _ => {}
                }
            }
        }
        if pc >= PROGRAM_SLOTS {
            continue;
        }

        let p = &pre[pc];
        let f = p.flags;
        if (f & F_NOP) != 0 && !eram_busy {
            // 풀이 길은 이런 칸에서도 누산기를 29비트로 다듬는다 (이미 다듬어져 있으면 그대로)
            acc = sign_extend(acc as u64, 29);
            pc += 1;
            continue;
        }
        let op = p.op;
        let cram = p.cram;

        // 흔한 칸(바깥 램 명령·입출력·분기 없음)은 갈래를 줄인 빠른 길로 간다. 계산은 아래 일반 길과 같다.
        if p.kind != KIND_GENERIC {
            if eram_busy {
                // 바깥 램 예약 앞당김과 둘째 낱말 처리 (일반 길의 같은 대목과 같다. 이 칸은 바깥 램 명령을 열지 않는다)
                settle_eram(&mut s.r, &mut s.eram, &mut l, p.eram);
                eram_busy = s.r.eram_prefix_pending != 0
                    || s.r.pending_eram_reads[0].countdown >= 0
                    || s.r.pending_eram_reads[1].countdown >= 0;
            }
            let flat = p.addr[phase] as usize;
            let mut iram_read_value: i64 = 0;
            let mut loads_iram_read_latch = false;
            if (f & F_READ) != 0 {
                iram_read_value = sign_extend(iram[flat >> 6][flat & 63] as u64, 24);
                loads_iram_read_latch = true;
            } else if (f & F_WRITE) != 0 {
                let value = if p.store == 2 { l.eram_read_latch } else { acc };
                iram[flat >> 6][flat & 63] = encode24(value);
            }
            let mode = op >> 4;
            let mut m = MultiplyOut { issued: false, next: 0, negative_fraction: false, input: 0 };
            let next_accumulator = if p.kind == KIND_SIMPLE {
                if (f & F_MULT) != 0 {
                    m.input = match mode {
                        0 => l.multiply_feedback_latch,
                        1 => saturate(acc, 24),
                        2 => l.iram_read_latch,
                        _ => l.eram_read_latch,
                    };
                    let numerator = m.input * i64::from(p.coef);
                    m.next = saturate(numerator / 8192, 29);
                    m.negative_fraction = multiply_negative_fraction(numerator, 13);
                    m.issued = true;
                }
                execute_primary(&l, op & 0x0f, mode, cram, acc)
            } else if p.kind == KIND_PARALLEL {
                execute_parallel(&l, cram, acc, &mut m)
            } else {
                acc
            };
            acc = sign_extend(next_accumulator as u64, 29);
            if loads_iram_read_latch {
                l.iram_read_latch = iram_read_value;
            }
            if m.issued {
                l.multiply_result_latch = m.next;
                l.multiply_negative_fraction = u8::from(m.negative_fraction);
                l.multiply_feedback_latch = m.input;
            }
            pc += 1;
            continue;
        }

        // 바깥 램: 예약 앞당김과 명령 (`execute_eram`)
        let mut eram_port_busy = false;
        if eram_busy || (f & F_ERAM) != 0 {
            for pending in s.r.pending_eram_reads.iter_mut() {
                if pending.countdown < 0 {
                    continue;
                }
                pending.countdown -= 1;
                if pending.countdown != 0 {
                    continue;
                }
                l.eram_read_latch = pending.value as i64;
                pending.countdown = -1;
            }
            if s.r.eram_prefix_pending != 0 {
                let offset = ((s.r.eram_offset_high as u32) << 9) | (p.eram & 0x01ff) as u32;
                let address = (s.r.eram_pos.wrapping_add(offset) & 0xffff) as usize;
                if s.r.eram_pending_write != 0 {
                    s.eram[address] = encode24(s.r.eram_pending_write_value);
                } else {
                    let value = sign_extend(s.eram[address] as u64, 24) as i32;
                    queue_eram_read(&mut s.r, value, 1);
                }
                s.r.eram_prefix_pending = 0;
                eram_port_busy = true;
            } else if (f & F_ERAM) != 0 {
                s.r.eram_prefix_pending = 1;
                s.r.eram_pending_write = u8::from((p.eram & 0x0100) != 0);
                s.r.eram_offset_high = (p.eram & 0x7f) as u8;
                s.r.eram_pending_write_value = if (p.eram & 0x0080) != 0 { acc } else { l.iram_read_latch };
            }
            eram_busy = s.r.eram_prefix_pending != 0
                || s.r.pending_eram_reads[0].countdown >= 0
                || s.r.pending_eram_reads[1].countdown >= 0;
        }

        // 안쪽 램 읽기·쓰기
        let flat = p.addr[phase] as usize;
        let mut iram_read_value: i64 = 0;
        let mut loads_iram_read_latch = false;
        let mut new_parameter: Option<u16> = None;
        if (f & F_READ) != 0 {
            let cell = iram[flat >> 6][flat & 63];
            iram_read_value = sign_extend(cell as u64, 24);
            if (f & F_IRAM3) != 0 && (p.memaddr & 0x3f) >= iram3_parameter_read_boundary(iram3_partition_count(request.serial_audio1_config)) {
                // IRAM3 의 변수 칸을 읽으면 읽기 래치는 그대로고 변수 래치가 바뀐다
                new_parameter = Some(((cell >> 10) & 0xffff) as u16);
            } else {
                loads_iram_read_latch = true;
            }
        } else if (f & F_WRITE) != 0 {
            let value = if p.store == 2 { l.eram_read_latch } else { acc };
            iram[flat >> 6][flat & 63] = encode24(value);
        }
        let words_a = s.r.serial_output_count[SerialBus::A as usize];
        if (f & F_IO) != 0 {
            io_local(
                &mut s.r,
                &iram[phase ^ 1],
                p.io_ctrl,
                request.serial_input_enabled,
                request.serial_input_enabled && request.serial_output_enabled,
                request.serial_audio0_config,
                request.serial_audio1_config,
            );
            if L::ON && s.r.serial_output_count[SerialBus::A as usize] != words_a {
                link.produce(cycle, s.r.serial_output[SerialBus::A as usize][words_a as usize]);
            }
        }

        let mode = op >> 4;
        let function = op & 0x0f;
        let mut m = MultiplyOut { issued: false, next: 0, negative_fraction: false, input: 0 };
        if (f & F_MULT) != 0 {
            m.input = match mode {
                0 => l.multiply_feedback_latch,
                1 => saturate(acc, 24),
                2 => l.iram_read_latch,
                _ => l.eram_read_latch,
            };
            let mut coefficient_input = m.input;
            if function == 12 {
                if mode < 2 {
                    let port = if mode == 0 { SerialBus::A } else { SerialBus::B };
                    coefficient_input = if L::ON && mode == 0 { link_node } else { s.r.serial_input_node[port as usize] };
                } else {
                    coefficient_input = l.multiply_feedback_latch;
                }
            }
            let numerator = coefficient_input * i64::from(p.coef);
            m.next = saturate(numerator / 8192, 29);
            m.negative_fraction = multiply_negative_fraction(numerator, 13);
            m.issued = true;
        }

        let mut next_accumulator = acc;
        let mut branch = false;
        let mut branch_target = 0usize;
        if function != 0 {
            next_accumulator = execute_primary(&l, function, mode, cram, acc);
        } else if op == 0x30 {
            next_accumulator = execute_parallel(&l, cram, acc, &mut m);
        } else if (f & F_OP20) != 0 {
            if !eram_port_busy {
                s.r.eram_indexed_offset = ((acc >> 12) & 0xffff) as u16;
                let address = (s.r.eram_pos.wrapping_add(s.r.eram_indexed_offset as u32) & 0xffff) as usize;
                let value = sign_extend(s.eram[address] as u64, 24) as i32;
                queue_eram_read(&mut s.r, value, 2);
                eram_busy = true;
            }
        } else if op == 0x10 {
            let branch_control = ((cram >> 8) & 0x3f) as u8;
            branch = branch_taken(acc, branch_control >> 2);
            branch_target =
                if (branch_control & 2) != 0 { pc + 1 + (cram & 0xff) as usize } else { (cram & 0xff) as usize };
        }

        acc = sign_extend(next_accumulator as u64, 29);
        if let Some(parameter) = new_parameter {
            l.iram3_parameter_latch = parameter;
        }
        if loads_iram_read_latch {
            l.iram_read_latch = iram_read_value;
        }
        if m.issued {
            l.multiply_result_latch = m.next;
            l.multiply_negative_fraction = u8::from(m.negative_fraction);
            l.multiply_feedback_latch = m.input;
        }
        if request.serial_input_enabled && (f & F_IO) != 0 {
            if p.io_ctrl == 1 {
                // 이어진 칩의 A 줄 받는 자리는 상대 칩이 채운다 (쌓아 둔 입력을 들이지 않는다 — 풀이 길의 `consume_staged_bus_a = false`)
                if !L::ON {
                    consume_serial_input(&mut s.r, SerialBus::A);
                }
            } else if p.io_ctrl == 2 && s.r.dac_port_position == 1 {
                consume_serial_input(&mut s.r, SerialBus::B);
            }
        }
        pc = if branch { branch_target } else { pc + 1 };
    }
        };
    }
    if c.any_deferred {
        slot_loop!(true);
    } else {
        slot_loop!(false);
    }

    c.cycle = stopped;
    c.pc = pc;
    c.acc = acc;
    c.l = l;
    c.initialized = initialized;
    c.eram_busy = eram_busy;
    stopped == slots
}

// ---------------------------------------------------------------------------------------------
// Dsp 본체 (xp_dsp.cpp)
// ---------------------------------------------------------------------------------------------

/// 효과 DSP: 프로그램(PRAM·CRAM) 과 돌리는 상태
#[derive(Clone)]
pub struct Dsp {
    /// PRAM — 28비트 낱말 288 개
    pub(super) pram: [u32; PROGRAM_SLOTS],
    /// CRAM — 16비트 계수·즉값 288 개
    pub(super) cram: [u16; PROGRAM_SLOTS],
    /// 낱말을 미리 푼 것 (빠른 길이 쓴다). `write_pram`·`write_cram` 이 맞춰 둔다.
    pre: [Pre; PROGRAM_SLOTS],
    /// 프로그램의 어느 칸이 믹서가 쓰는 쪽 IRAM(위상 0 이면 IRAM1, 1 이면 IRAM2)을 읽거나 쓰나. 안 그러면 믹서 보내기를 프레임 앞에서 한꺼번에 더해도 결과가 같다.
    mix_touch: [u64; 2],
    /// 돌리는 중의 모든 상태
    pub state: DspState,
}

impl Dsp {
    /// 전부 0 인 처음 상태. 크기는 약 260 KB 다 (ERAM 256 KB 가 대부분).
    pub const fn new() -> Self {
        Dsp { pram: [0; PROGRAM_SLOTS], cram: [0; PROGRAM_SLOTS], pre: [Pre::ZERO; PROGRAM_SLOTS], mix_touch: [0; 2], state: DspState::new() }
    }

    /// 제자리에서 처음 상태로. ERAM 읽기 래치는 원본 `Dsp::reset()` 처럼 가장 작은 24비트 값(-0x800000)이 된다.
    /// (XP 칩의 `reset()` 은 이 함수를 부르지 않고 0 으로 돌린다 — 원본 `State{}` 대입과 같다.)
    pub fn reset(&mut self) {
        self.clear();
        self.state.r.eram_read_latch = -0x80_0000;
    }

    /// 제자리에서 전부 0 으로
    pub fn clear(&mut self) {
        self.pram.fill(0);
        self.cram.fill(0);
        self.pre.fill(Pre::ZERO);
        self.mix_touch = [0; 2];
        self.state.clear();
    }

    /// PRAM 쓰기 (28비트만 남김)
    pub fn write_pram(&mut self, slot: usize, value: u32) {
        if slot >= PROGRAM_SLOTS {
            return;
        }
        self.pram[slot] = value & 0x0fff_ffff;
        self.pre[slot] = Pre::decode(self.pram[slot], self.cram[slot]);
        for phase in 0..2 {
            self.mix_touch[phase] = self.pre.iter().filter(|p| (p.flags & (F_READ | F_WRITE)) != 0 && usize::from(p.addr[phase] >> 6) == phase).fold(0u64, |m, p| m | (1u64 << (p.addr[phase] & 63)));
        }
    }

    /// CRAM 쓰기
    pub fn write_cram(&mut self, slot: usize, value: u16) {
        if slot >= PROGRAM_SLOTS {
            return;
        }
        self.cram[slot] = value;
        self.pre[slot] = Pre::decode(self.pram[slot], self.cram[slot]);
    }

    /// 프레임 시작: 믹서가 지운 칸 표시를 비운다
    pub fn begin_mixer_frame(&mut self) {
        self.state.r.mixer_initialized = 0;
    }

    /// 믹서가 IRAM 칸을 값으로 바꿔 쓴다 (첫 보내기)
    pub fn replace_mixer(&mut self, destination: usize, value: i64) {
        replace_mixer(&mut self.state, destination, value);
    }

    /// 믹서가 IRAM 칸에 더한다 (그 칸의 첫 보내기이면 먼저 0 으로 지움)
    pub fn accumulate_mixer(&mut self, destination: usize, value: i64) {
        accumulate_mixer(&mut self.state, destination, value);
    }

    /// IRAM3 목표 쓰기 (호스트 0x3300 창). 변수 칸이면 현재값까지 바꾸고, 아니면 목표 10비트만 바꾼다.
    pub fn set_iram3_target(&mut self, index: usize, target: u16, partition_count: u8) {
        if index >= IRAM_SLOTS {
            return;
        }
        // 목표 창은 호스트 낱말 64 개지만 변수 램은 주소 5비트만 닿는다: 위쪽 절반은 아래쪽 절반과 같은 칸이다.
        let parameter = index & 0x1f;
        let slot = parameter | 0x20;
        let target = (target & 0x03ff) as u32;
        if parameter < partition_count as usize {
            self.state.iram[2][slot] = target;
            return;
        }
        self.state.iram[2][slot] = (self.state.iram[2][slot] & !0x03ff) | target;
    }

    /// IRAM3 변수들을 목표 쪽으로 한 걸음 옮긴다 (표본 시계 홀수마다 한 번).
    pub fn step_iram3_ramps(&mut self, rates: &[u16; 4], partition_count: u8, rounding_phase: u8) {
        let reverse_four_bits = |value: u8| -> u8 {
            let v = ((value & 0x5) << 1) | ((value & 0xa) >> 1);
            ((v << 2) | (v >> 2)) & 0xf
        };
        let threshold = reverse_four_bits(rounding_phase & 0xf);
        for parameter in (partition_count as usize)..(IRAM_SLOTS / 2) {
            let slot = parameter | 0x20;
            let cell = self.state.iram[2][slot] & 0x03ff_ffff;
            let low = cell & 0x03ff;
            let current = sign_extend((cell >> 10) as u64, 16);
            // 0x200 은 안 쓰는 가장 작은 목표 부호다. XP3 은 그때 현재값을 그대로 둔다.
            if low == 0x0200 {
                continue;
            }
            let exact_target = sign_extend(low as u64, 10) * 64;
            let direction = exact_target - current;
            if direction == 0 {
                continue;
            }
            // 반복 26비트 목표를 부호 있는 16비트 변수 길로 줄이면, 양수이고 최대가 아닌 목표 부호에서만 +1 이 붙는다.
            let rounded_target = exact_target + i64::from(low > 0 && low < 0x01ff);
            let mut difference = rounded_target - current;
            // 목표보다 현재가 한 칸 위인 것은 올림 목표와 겹친다. 끝점 비교기는 음수 오차 2 를 곱셈기에 넣어 아래로 한 칸 모자란 것과 대칭이 되게 한다.
            if direction < 0 && difference == 0 {
                difference = -2;
            }
            let magnitude = difference.unsigned_abs() as u32;
            let product = magnitude.wrapping_mul(rates[slot & 3] as u32);
            let mut delta = (product >> 17) as i32;
            let mut fraction = (((product & 0x1_ffff) + 0x1000) >> 13) as u8;
            if fraction == 16 {
                delta += 1;
                fraction = 0;
            }
            if (difference > 0 && threshold < fraction) || (difference < 0 && fraction != 0 && threshold >= 16 - fraction) {
                delta += 1;
            }
            let mut next = current + if direction < 0 { -(delta as i64) } else { delta as i64 };
            if (direction > 0 && next > exact_target) || (direction < 0 && next < exact_target) {
                next = exact_target;
            }
            self.state.iram[2][slot] = (((next as u32) & 0xffff) << 10) | low;
        }
    }

    /// 보드가 직렬 입력(A 또는 B 줄)을 채워 준다. 낱말은 24비트로 부호 확장되어 저장된다.
    pub fn set_serial_input(&mut self, bus: SerialBus, words: &[i32]) {
        let port = bus as usize;
        if port >= 2 {
            return;
        }
        let count = words.len().min(SERIAL_WORDS);
        self.state.r.serial_input_count[port] = count as u32;
        for i in 0..count {
            self.state.r.serial_input[port][i] = sign_extend(words[i] as u32 as u64, 24) as i32;
        }
    }

    /// 직렬 출력 한 줄의 낱말들 (앞에서 `serial_output_count` 개만 이번 프레임 값)
    pub fn serial_output(&self, bus: SerialBus) -> &[i32; SERIAL_WORDS] {
        &self.state.r.serial_output[bus as usize]
    }

    /// 직렬 출력 한 줄의 이번 프레임 낱말 수
    pub fn serial_output_count(&self, bus: SerialBus) -> usize {
        self.state.r.serial_output_count[bus as usize] as usize
    }

    /// 직렬 입력 한 줄(A, B) 의 낱말들
    pub fn serial_input(&self, bus: SerialBus) -> &[i32; SERIAL_WORDS] {
        &self.state.r.serial_input[bus as usize & 1]
    }

    /// 직렬 입력 한 줄(A, B) 의 보드가 채운 낱말 수
    pub fn serial_input_count(&self, bus: SerialBus) -> usize {
        self.state.r.serial_input_count[bus as usize & 1] as usize
    }

    /// 직렬 입력 받는 자리(A, B) 의 지금 값
    pub fn serial_input_node(&self, bus: SerialBus) -> i32 {
        self.state.r.serial_input_node[bus as usize & 1] as i32
    }

    /// ERAM 기준 위치
    pub fn eram_pos(&self) -> u32 {
        self.state.r.eram_pos
    }

    /// 지금 믹서가 쓰는 쪽이 IRAM2 인가
    pub fn iram_sel_phase(&self) -> bool {
        self.state.r.iram_sel_phase != 0
    }

    /// OUTP 핀 (비트 0/1: 높낮이, 비트 2: OUTP0 떨어짐 래치)
    pub fn output_pins(&self) -> u8 {
        self.state.r.output_pins
    }

    /// 한 프레임을 돌린다. `mixer` 가 `Some` 이면 칸마다 그 칸의 믹서 보내기를 IRAM 에 더한다.
    pub fn step(&mut self, request: &StepRequest, mixer: Option<&MixerFrame>) {
        let context = begin_frame(&mut self.state, request);
        let phase = usize::from(self.state.r.iram_sel_phase != 0);
        run_frame(&mut self.state, &self.pre, self.mix_touch[phase], request, context.request.execution_slots, mixer);
        end_frame(&mut self.state, &context);
    }

    /// 같은 표본 시계를 쓰는 두 XP 의 DSP 한 프레임 (XV-3080). 완성된 A 줄 낱말은 그 칸이 끝나자마자 상대의 SDIA 받는 자리에 보이고,
    /// 두 칸이 서로의 옛 값을 다 읽은 뒤에 바뀐다 (풀이 길 기준 `step_linked_reference` 와 비트까지 같다).
    /// 빠른 길로 칩마다 이어 돌다가, 상대가 아직 못 낸 낱말을 읽을 칸에서 멈추고 상대 칩으로 넘어간다 (이 코어 혼자).
    pub fn step_linked(
        a: &mut Dsp,
        a_request: &StepRequest,
        a_mixer: Option<&MixerFrame>,
        b: &mut Dsp,
        b_request: &StepRequest,
        b_mixer: Option<&MixerFrame>,
    ) {
        let board = LinkBoard::new();
        let mut ha = a.linked_begin(a_request, a_mixer, &board, 0, false);
        let mut hb = b.linked_begin(b_request, b_mixer, &board, 1, false);
        let (mut da, mut db) = (false, false);
        // 한 번 돌 때마다 적어도 한쪽이 한 칸은 나아간다 (둘 다 멈출 수는 없다 — 멈춘 칸 번호가 서로 상대보다 작아야 하므로)
        for _round in 0..2 * EXECUTION_SLOTS + 4 {
            if !da {
                da = a.linked_run(&mut ha, a_mixer);
            }
            if !db {
                db = b.linked_run(&mut hb, b_mixer);
            }
            if da && db {
                break;
            }
        }
        Self::linked_finish(a, &ha, b, &hb, &board);
    }

    /// [`Dsp::step_linked`] 을 두 코어로: 이 칩 몫 하나를 끝까지 돈다. 상대 칩 몫([`Dsp::linked_half`], 다른 `side`)이 **다른 코어에서 동시에** 돌아야 한다
    /// (상대가 아직 못 낸 낱말은 기다린다 — 혼자 차례로 부르면 멈춰 버린다). 두 몫이 다 끝나면 [`Dsp::linked_half_finish`].
    /// `board` 는 [`LinkBoard::new`] 로 이 프레임마다 새로 (또는 [`LinkBoard::clear`]) — 두 몫이 같은 것을 본다.
    pub fn linked_half(&mut self, request: &StepRequest, mixer: Option<&MixerFrame>, board: &LinkBoard, side: usize) -> LinkedHalf {
        let mut h = self.linked_begin(request, mixer, board, side & 1, true);
        while !self.linked_run(&mut h, mixer) {}
        LinkedHalf(h.request)
    }

    /// 두 몫([`Dsp::linked_half`])이 다 끝난 뒤: 프레임 동안 상대가 낸 마지막 낱말을 받는 자리에 남긴다 (한 칸씩 나란히 돈 것과 같은 끝 상태)
    pub fn linked_half_finish(a: &mut Dsp, ha: &LinkedHalf, b: &mut Dsp, hb: &LinkedHalf, board: &LinkBoard) {
        Self::finish_node(a, &ha.0, &board.side[1]);
        Self::finish_node(b, &hb.0, &board.side[0]);
    }

    fn linked_begin<'b>(&mut self, request: &StepRequest, mixer: Option<&MixerFrame>, board: &'b LinkBoard, side: usize, wait: bool) -> Linked<'b> {
        let context = begin_frame(&mut self.state, request);
        let phase = usize::from(self.state.r.iram_sel_phase != 0);
        let cursor = run_begin(&mut self.state, self.mix_touch[phase], &context.request, context.request.execution_slots, mixer);
        Linked {
            request: context.request,
            context,
            cursor,
            port: Port {
                me: &board.side[side],
                other: &board.side[side ^ 1],
                wait,
                enabled: request.serial_input_enabled,
                node: self.state.r.serial_input_node[SerialBus::A as usize],
                seen: 0,
            },
            done: false,
        }
    }

    /// 멈출 때까지 (또는 끝까지) 돈다. 끝났으면 `true`
    fn linked_run(&mut self, h: &mut Linked<'_>, mixer: Option<&MixerFrame>) -> bool {
        if h.done {
            return true;
        }
        if !run_slots(&mut self.state, &self.pre, &h.request, mixer, &mut h.cursor, &mut h.port) {
            return false;
        }
        run_end(&mut self.state, &h.cursor);
        end_frame(&mut self.state, &h.context);
        h.port.me.progress.store(usize::MAX, Ordering::Release);
        h.done = true;
        true
    }

    fn linked_finish(a: &mut Dsp, ha: &Linked<'_>, b: &mut Dsp, hb: &Linked<'_>, board: &LinkBoard) {
        Self::finish_node(a, &ha.request, &board.side[1]);
        Self::finish_node(b, &hb.request, &board.side[0]);
    }

    fn finish_node(d: &mut Dsp, request: &StepRequest, other: &LinkSide) {
        let n = other.count.load(Ordering::Acquire);
        if request.serial_input_enabled && n > 0 {
            d.state.r.serial_input_node[SerialBus::A as usize] = i64::from(other.value[n - 1].load(Ordering::Relaxed));
        }
    }

}

/// 두 XP 의 DSP 를 이은 한 프레임에서 칩마다 A 줄로 낸 낱말 기록과 진행 칸 ([`Dsp::step_linked`]·[`Dsp::linked_half`]).
/// 원자 값이라 두 칩을 서로 다른 코어에서 동시에 돌려도 된다 (값은 칸 번호와 함께 적고, 상대는 자기 칸보다 앞의 것만 본다).
pub struct LinkBoard {
    side: [LinkSide; 2],
}

/// 칩 하나 몫 (다른 칩 몫과 캐시 줄을 나누지 않게 떨어뜨림)
#[repr(align(128))]
struct LinkSide {
    /// 이 칸 번호 앞에서 낼 낱말은 다 냈다 (끝나면 `usize::MAX`)
    progress: AtomicUsize,
    /// 낸 낱말 수
    count: AtomicUsize,
    cycle: [AtomicUsize; SERIAL_WORDS],
    value: [AtomicI32; SERIAL_WORDS],
}

impl LinkSide {
    const fn new() -> Self {
        Self {
            progress: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            cycle: [const { AtomicUsize::new(0) }; SERIAL_WORDS],
            value: [const { AtomicI32::new(0) }; SERIAL_WORDS],
        }
    }
}

impl LinkBoard {
    /// 빈 기록
    pub const fn new() -> Self {
        Self { side: [LinkSide::new(), LinkSide::new()] }
    }

    /// 다음 프레임 앞에 비운다 (두 몫이 다 끝난 뒤에만)
    pub fn clear(&self) {
        for s in &self.side {
            s.progress.store(0, Ordering::Relaxed);
            s.count.store(0, Ordering::Relaxed);
        }
    }
}

impl Default for LinkBoard {
    fn default() -> Self {
        Self::new()
    }
}

/// [`Dsp::linked_half`] 가 끝난 몫 ([`Dsp::linked_half_finish`] 에 넘긴다)
pub struct LinkedHalf(StepRequest);

/// 칩 하나 몫의 진행 (한 프레임)
struct Linked<'b> {
    request: StepRequest,
    context: FrameContext,
    cursor: Cursor,
    port: Port<'b>,
    done: bool,
}

/// [`Link`] 를 [`LinkBoard`] 로
struct Port<'b> {
    me: &'b LinkSide,
    other: &'b LinkSide,
    /// 상대가 다른 코어에서 동시에 돈다: 모르는 낱말은 기다린다 (아니면 멈추고 돌아감)
    wait: bool,
    /// 이 칩의 직렬 입력이 켜졌나 (꺼졌으면 상대 낱말이 받는 자리에 안 들어온다)
    enabled: bool,
    /// 받는 자리 (프레임 앞 값에서 상대 낱말을 칸 차례로 들여 간다)
    node: i64,
    /// 상대 낱말 중 이미 들인 수
    seen: usize,
}

impl Link for Port<'_> {
    const ON: bool = true;
    /// 칸마다 알리지 않는다 (상대가 지켜보는 줄을 칸마다 건드리면 두 코어가 그 줄을 주고받느라 느려진다) —
    /// 진행은 낱말을 낸 뒤·SDIA 를 읽을 때·멈출 때·끝날 때만 알린다. 상대는 "이 칸 앞의 낱말은 다 나왔다"만 알면 되므로 그것으로 넉넉하다
    #[inline(always)]
    fn progress(&mut self, _cycle: usize) {}
    fn node(&mut self, cycle: usize) -> Option<i64> {
        // 내 진행부터 알린다: 상대가 나를 기다리며 멈춰 있을 수 있다 (둘 다 기다리는 일은 없다 — 서로 상대보다 앞 칸에서 멈춰야 하므로)
        self.me.progress.store(cycle, Ordering::Release);
        while self.other.progress.load(Ordering::Acquire) < cycle {
            if !self.wait {
                return None;
            }
            core::hint::spin_loop();
        }
        if self.enabled {
            let n = self.other.count.load(Ordering::Acquire);
            while self.seen < n && self.other.cycle[self.seen].load(Ordering::Relaxed) < cycle {
                self.node = i64::from(self.other.value[self.seen].load(Ordering::Relaxed));
                self.seen += 1;
            }
        }
        Some(self.node)
    }
    fn produce(&mut self, cycle: usize, value: i32) {
        let i = self.me.count.load(Ordering::Relaxed);
        if i < SERIAL_WORDS {
            self.me.value[i].store(value, Ordering::Relaxed);
            self.me.cycle[i].store(cycle, Ordering::Relaxed);
            self.me.count.store(i + 1, Ordering::Release);
        }
        // 이 칸에서 상대에게 보이는 것은 이 낱말뿐이라 이 칸까지 다 한 것으로 알려도 된다
        self.me.progress.store(cycle + 1, Ordering::Release);
    }
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}


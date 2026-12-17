// made in Kim.T.W. 수정일 : 2026-12-13
//! RCC — Roland 맞춤 출력 칩 (CM-32P 에서 LP 32 목소리를 받아 위치·크기·리버브·코러스를 섞고 직렬 DAC 로 내보냄).
//!
//! 원본: gearmulator `source/ronaldo/custom_chips/rcc/{rcc.h, rcc.cpp, rccBus.cpp}` (GPL-3.0) 를 Rust 로 옮김.
//! 정수(고정소수점) 계산만 쓰며 원본과 같은 순서·같은 비트 폭으로 계산한다(24비트 값, 29비트 누산, 포화).
//!
//! 쓰임: 보드가 `0x1080..0x10ff` 읽기·쓰기를 [`Rcc::read`]·[`Rcc::write`] 로 넘기고,
//! 32000 Hz 마다 LP 의 32 목소리를 [`Rcc::process_frame`] 에 넣어 [`Frame`] 을 받는다.
//! 보드는 `serial_load_words[2]` 를 왼쪽, `[0]` 을 오른쪽 16비트 부호 DAC 값으로 쓴다.
//!
//! 힙·`unsafe` 없음. 안의 지연 메모리(DRAM) 가 256 KB 라서, 이 칩을 품은 값은 스택에 두지 말고
//! `static` 이나 보드 구조체 안에 둘 것.

const RAM_B_SIZE: usize = 256;
const DRAM_SIZE: usize = 65536;
const WORD24_MASK: u32 = 0x00ff_ffff;
const WORD29_MASK: u32 = 0x1fff_ffff;

/// 한 번의 [`Rcc::process_frame`] 결과: 직렬 DAC 에 올리는 16비트 부호 값 8 개(프로그램 순서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// 직렬 적재 값. 보드는 `[2]` = 왼쪽, `[0]` = 오른쪽으로 읽는다.
    pub serial_load_words: [i32; 8],
}

/// 곱셈 계수: 하위 8비트(부호 있는 계수) 와 비트 8(곱을 4비트 오른쪽으로 밀기).
#[derive(Clone, Copy)]
struct Gain {
    coefficient: u8,
    shift_four: bool,
}

impl Gain {
    const ZERO: Gain = Gain { coefficient: 0, shift_four: false };
}

#[derive(Clone, Copy)]
struct Gains {
    pub voice: [[Gain; 2]; 32],
    pub voice28_base: Gain,
    pub voice28_routed_sum: Gain,
    pub mix_base: Gain,
    pub mix_base_update: Gain,
    pub diffuser_feedback: [Gain; 3],
    pub diffuser_input: [Gain; 3],
    pub reverb_damped_feedback: Gain,
    pub reverb_damping_history: Gain,
    pub reverb_feedback_base: Gain,
    pub reverb_feedback_gain: Gain,
    pub reverb_filtered_input: Gain,
    pub reverb_input: Gain,
    pub reverb_input_first_mix: Gain,
    pub reverb_input_history0: Gain,
    pub reverb_input_history_mix: Gain,
    pub reverb_mix: [Gain; 2],
    pub reverb_return: [[Gain; 6]; 2],
    pub reverb_return_gain1: Gain,
    pub reverb_return_with_dry0: Gain,
    pub reverb_return_with_send1: Gain,
    pub reverb_send_seed0: Gain,
    pub reverb_tail_input: Gain,
    pub reverb_tail_storage1: Gain,
    pub tail_feedback: [Gain; 3],
    pub tail_input: [Gain; 3],
    pub chorus_delay_input: Gain,
    pub chorus_input_first_mix: Gain,
    pub chorus_input_gain: Gain,
    pub chorus_input_mix: Gain,
    pub chorus_input_residual: Gain,
    pub chorus_phase: [Gain; 4],
    pub chorus_phase_base1: Gain,
    pub chorus_phase_feedback2: Gain,
    pub chorus_phase_residual1: Gain,
    pub chorus_return_gain: [Gain; 2],
    pub chorus_return_mix: [Gain; 2],
    pub chorus_return_with_input0: Gain,
    pub chorus_return_with_send1: Gain,
    pub chorus_send_capture1: Gain,
    pub chorus_send_complement0: Gain,
    pub chorus_send_seed: [Gain; 2],
    pub chorus_to_reverb: [Gain; 2],
    pub phase_fold: [Gain; 4],
    pub previous_chorus_return: [Gain; 4],
    pub previous_chorus_with_send: [Gain; 2],
    pub ramp_candidate: [Gain; 2],
    pub ramp_increment0: Gain,
    pub ramp_limit: [Gain; 2],
    pub ramp_next: [Gain; 2],
    pub ramp_range_capture1: Gain,
    pub output: [Gain; 8],
    pub output_bus_seed1: Gain,
    pub output_capture1: Gain,
    pub output_seed: [Gain; 8],
    pub aux_delay_transfer2: Gain,
}

impl Gains {
    const fn new() -> Self {
        Self {
            voice: [[Gain::ZERO; 2]; 32],
            voice28_base: Gain::ZERO,
            voice28_routed_sum: Gain::ZERO,
            mix_base: Gain::ZERO,
            mix_base_update: Gain::ZERO,
            diffuser_feedback: [Gain::ZERO; 3],
            diffuser_input: [Gain::ZERO; 3],
            reverb_damped_feedback: Gain::ZERO,
            reverb_damping_history: Gain::ZERO,
            reverb_feedback_base: Gain::ZERO,
            reverb_feedback_gain: Gain::ZERO,
            reverb_filtered_input: Gain::ZERO,
            reverb_input: Gain::ZERO,
            reverb_input_first_mix: Gain::ZERO,
            reverb_input_history0: Gain::ZERO,
            reverb_input_history_mix: Gain::ZERO,
            reverb_mix: [Gain::ZERO; 2],
            reverb_return: [[Gain::ZERO; 6]; 2],
            reverb_return_gain1: Gain::ZERO,
            reverb_return_with_dry0: Gain::ZERO,
            reverb_return_with_send1: Gain::ZERO,
            reverb_send_seed0: Gain::ZERO,
            reverb_tail_input: Gain::ZERO,
            reverb_tail_storage1: Gain::ZERO,
            tail_feedback: [Gain::ZERO; 3],
            tail_input: [Gain::ZERO; 3],
            chorus_delay_input: Gain::ZERO,
            chorus_input_first_mix: Gain::ZERO,
            chorus_input_gain: Gain::ZERO,
            chorus_input_mix: Gain::ZERO,
            chorus_input_residual: Gain::ZERO,
            chorus_phase: [Gain::ZERO; 4],
            chorus_phase_base1: Gain::ZERO,
            chorus_phase_feedback2: Gain::ZERO,
            chorus_phase_residual1: Gain::ZERO,
            chorus_return_gain: [Gain::ZERO; 2],
            chorus_return_mix: [Gain::ZERO; 2],
            chorus_return_with_input0: Gain::ZERO,
            chorus_return_with_send1: Gain::ZERO,
            chorus_send_capture1: Gain::ZERO,
            chorus_send_complement0: Gain::ZERO,
            chorus_send_seed: [Gain::ZERO; 2],
            chorus_to_reverb: [Gain::ZERO; 2],
            phase_fold: [Gain::ZERO; 4],
            previous_chorus_return: [Gain::ZERO; 4],
            previous_chorus_with_send: [Gain::ZERO; 2],
            ramp_candidate: [Gain::ZERO; 2],
            ramp_increment0: Gain::ZERO,
            ramp_limit: [Gain::ZERO; 2],
            ramp_next: [Gain::ZERO; 2],
            ramp_range_capture1: Gain::ZERO,
            output: [Gain::ZERO; 8],
            output_bus_seed1: Gain::ZERO,
            output_capture1: Gain::ZERO,
            output_seed: [Gain::ZERO; 8],
            aux_delay_transfer2: Gain::ZERO,
        }
    }
}

#[derive(Clone, Copy)]
struct Routing {
    pub voice28_routed_sum_write: usize,
    pub voice_read: [[usize; 2]; 32],
    pub voice_write: [[usize; 2]; 32],
    pub mix_base_sample: usize,
    pub mix_base_update_sample: usize,
    pub mix_base_update_write: usize,
    pub reverb_dry_sample: [usize; 2],
    pub reverb_mix_write: [usize; 2],
    pub reverb_send_sample: [usize; 2],
    pub reverb_send_seed_write0: usize,
    pub chorus_crossfeed_sample: usize,
    pub chorus_fold_source: [usize; 4],
    pub chorus_input_first_mix_write: usize,
    pub chorus_input_first_sample: usize,
    pub chorus_input_mix_write: usize,
    pub chorus_input_residual_write: usize,
    pub chorus_input_sample: usize,
    pub chorus_input_second_sample: usize,
    pub chorus_phase_base: [usize; 4],
    pub chorus_phase_base_sample1: usize,
    pub chorus_phase_feedback_sample2: usize,
    pub chorus_phase_feedback_write2: usize,
    pub chorus_phase_fold_write1: usize,
    pub chorus_phase_offset_sample: [usize; 4],
    pub chorus_phase_residual_write1: usize,
    pub chorus_phase_write: [usize; 4],
    pub chorus_return_mix_write: [usize; 2],
    pub chorus_return_send_sample: [usize; 2],
    pub chorus_send_capture_write1: usize,
    pub chorus_send_input0: usize,
    pub chorus_send_sample: [usize; 2],
    pub chorus_send_seed_write: [usize; 2],
    pub chorus_to_reverb_sample: [usize; 2],
    pub chorus_to_reverb_write: [usize; 2],
    pub previous_chorus_return_sample2: usize,
    pub previous_chorus_return_write2: usize,
    pub ramp_increment_sample: [usize; 2],
    pub ramp_limit_sample: [usize; 2],
    pub ramp_next_write: [usize; 2],
    pub ramp_range_capture_write1: usize,
    pub ramp_range_sample1: usize,
    pub ramp_reset_sample: [usize; 2],
    pub ramp_state: [usize; 2],
    pub output_bias: [usize; 8],
    pub output_bus_sample1: usize,
    pub output_bus_seed_write1: usize,
    pub output_capture_write1: usize,
    pub output_seed_sample1: usize,
    pub output_seed_write: [usize; 8],
    pub output_signal: [usize; 8],
    pub aux_delay_gain_sample: [usize; 2],
    pub aux_delay_source2: usize,
}

impl Routing {
    const fn new() -> Self {
        Self {
            voice28_routed_sum_write: 0,
            voice_read: [[0; 2]; 32],
            voice_write: [[0; 2]; 32],
            mix_base_sample: 0,
            mix_base_update_sample: 0,
            mix_base_update_write: 0,
            reverb_dry_sample: [0; 2],
            reverb_mix_write: [0; 2],
            reverb_send_sample: [0; 2],
            reverb_send_seed_write0: 0,
            chorus_crossfeed_sample: 0,
            chorus_fold_source: [0; 4],
            chorus_input_first_mix_write: 0,
            chorus_input_first_sample: 0,
            chorus_input_mix_write: 0,
            chorus_input_residual_write: 0,
            chorus_input_sample: 0,
            chorus_input_second_sample: 0,
            chorus_phase_base: [0; 4],
            chorus_phase_base_sample1: 0,
            chorus_phase_feedback_sample2: 0,
            chorus_phase_feedback_write2: 0,
            chorus_phase_fold_write1: 0,
            chorus_phase_offset_sample: [0; 4],
            chorus_phase_residual_write1: 0,
            chorus_phase_write: [0; 4],
            chorus_return_mix_write: [0; 2],
            chorus_return_send_sample: [0; 2],
            chorus_send_capture_write1: 0,
            chorus_send_input0: 0,
            chorus_send_sample: [0; 2],
            chorus_send_seed_write: [0; 2],
            chorus_to_reverb_sample: [0; 2],
            chorus_to_reverb_write: [0; 2],
            previous_chorus_return_sample2: 0,
            previous_chorus_return_write2: 0,
            ramp_increment_sample: [0; 2],
            ramp_limit_sample: [0; 2],
            ramp_next_write: [0; 2],
            ramp_range_capture_write1: 0,
            ramp_range_sample1: 0,
            ramp_reset_sample: [0; 2],
            ramp_state: [0; 2],
            output_bias: [0; 8],
            output_bus_sample1: 0,
            output_bus_seed_write1: 0,
            output_capture_write1: 0,
            output_seed_sample1: 0,
            output_seed_write: [0; 8],
            output_signal: [0; 8],
            aux_delay_gain_sample: [0; 2],
            aux_delay_source2: 0,
        }
    }
}

/// 지연 구간 하나의 결과(안쪽 값과 바깥 값).
struct DelaySection {
    internal: u32,
    output: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhaseFold {
    Positive,
    Negative,
}

/// 한 프레임 안에서만 쓰는 단계 사이 임시 값(프레임이 끝나면 버림).
struct ProgramFrame {
    voice_products: [[u32; 2]; 32],
    mix_base: u32,
    output0_signal: u32,
    output0_bias: u32,
    output1_signal: u32,
    reverb_predelay_sample: u32,
    output2_signal: u32,
    output2_bias: u32,
    output3_signal: u32,
    output3_bias: u32,
    output4_signal: u32,
    output4_bias: u32,
    chorus_fold0_source: u32,
}

impl ProgramFrame {
    const fn new() -> Self {
        Self {
            voice_products: [[0; 2]; 32],
            mix_base: 0,
            output0_signal: 0,
            output0_bias: 0,
            output1_signal: 0,
            reverb_predelay_sample: 0,
            output2_signal: 0,
            output2_bias: 0,
            output3_signal: 0,
            output3_bias: 0,
            output4_signal: 0,
            output4_bias: 0,
            chorus_fold0_source: 0,
        }
    }
}

/// RCC 칩 본체.
pub struct Rcc {
    // 프레임 경계에서 넘겨받는 값(호스트 쓰기가 끼어들어도 살아 있어야 함).
    pending_voice_sums: [u32; 2],
    previous_chorus: [u32; 2],
    previous_mix_base: u32,
    previous_mix_sample: u32,
    previous_ram_address: usize,
    /// 31번 목소리 둘째 갈래 합을 쓸 곳(앞 프레임 끝의 주소) — [`Rcc::set_voice31_leg1_latch`] 가 켤 때만 쓴다
    previous_leg1_address: usize,
    /// 31번 목소리 둘째 갈래도 첫 갈래처럼 앞 프레임의 쓰기 주소로 넘길지 (MV-30 만 켬, CM-32P 는 원본 그대로 끔)
    latch_leg1: bool,
    previous_delay_high: u16,
    previous_delay_read: u16,
    delay_counter: u16,
    has_previous_frame: bool,
    /// 지연 메모리 (24비트 값을 u32 에 담음).
    dram: [u32; DRAM_SIZE],
    dram_word_mask: u16,
    /// 레지스터 0..15. D0 짧은 모드, D2 입력 부호, D6 출력 켬(직렬 비움 해제) 등.
    registers: [u8; 16],
    read_capture: u32,
    ram_a: [u32; 32],
    gains: Gains,
    routing: Routing,
    /// 쓰지 않는 비트까지 읽어 돌려주려고 18비트 원본을 보관.
    host_parameters: [u32; RAM_B_SIZE],
    /// 지연 탭(파라미터 비트 17:14 를 4개씩 모음).
    delay_taps: [u16; RAM_B_SIZE / 4],
}

impl Default for Rcc {
    fn default() -> Self {
        Self::new()
    }
}

impl Rcc {
    /// 새 칩(리셋 직후와 같은 상태). `const` 라서 `static` 에 둘 수 있다.
    pub const fn new() -> Self {
        Self {
            pending_voice_sums: [0; 2],
            previous_chorus: [0; 2],
            previous_mix_base: 0,
            previous_mix_sample: 0,
            previous_ram_address: 0,
            previous_leg1_address: 0,
            latch_leg1: false,
            previous_delay_high: 0,
            previous_delay_read: 0,
            delay_counter: 0xbbbb,
            has_previous_frame: false,
            dram: [0; DRAM_SIZE],
            dram_word_mask: 0x3fff,
            registers: [0; 16],
            read_capture: 0,
            ram_a: [0; 32],
            gains: Gains::new(),
            routing: Routing::new(),
            host_parameters: [0; RAM_B_SIZE],
            delay_taps: [0; RAM_B_SIZE / 4],
        }
    }

    /// 전원 켠 상태로 되돌림(지연 메모리 포함). DRAM 폭 마스크는 그대로 둔다(원본과 같음).
    pub fn reset(&mut self) {
        self.registers = [0; 16];
        self.read_capture = 0;
        self.ram_a = [0; 32];
        self.gains = Gains::new();
        self.routing = Routing::new();
        self.host_parameters = [0; RAM_B_SIZE];
        self.delay_taps = [0; RAM_B_SIZE / 4];
        self.pending_voice_sums = [0; 2];
        self.previous_chorus = [0; 2];
        self.previous_mix_base = 0;
        self.previous_mix_sample = 0;
        self.previous_ram_address = 0;
        self.previous_leg1_address = 0;
        self.previous_delay_high = 0;
        self.previous_delay_read = 0;
        self.delay_counter = 0xbbbb;
        self.has_previous_frame = false;
        self.dram.fill(0);
    }

    /// 31번 목소리 둘째 갈래의 넘겨받은 합을 첫 갈래처럼 앞 프레임 끝의 쓰기 주소(파라미터 1)로 넣는다.
    /// 켜지 않으면 원본(gearmulator)처럼 지금 주소로 넣는다. MV-30 펌웨어는 31번을 쉬는 자리(읽기·쓰기 RAM 0)에서
    /// 쓰는 자리로 옮길 때 읽기 주소(파라미터 FF)를 먼저 바꾸고 쓰기 주소(파라미터 1)를 나중에 바꾸는데, 그 사이가 표본 경계에 걸리면
    /// 쉬는 자리의 합(RAM 0 의 내림 셈값)이 새 쓰기 자리(출력 7 신호 RAM 31)에 한 표본 들어가 오른쪽에 큰 딸깍이 난다.
    /// 리셋해도 이 설정은 그대로 둔다.
    pub fn set_voice31_leg1_latch(&mut self, on: bool) {
        self.latch_leg1 = on;
    }

    /// 지연 메모리 주소 폭(기본 0x3fff 워드).
    pub fn set_dram_word_mask(&mut self, mask: u16) {
        self.dram_word_mask = mask;
    }

    /// 호스트 읽기(주소 하위 4비트만 본다).
    pub fn read(&self, addr: u16) -> u8 {
        self.read_bus(addr) as u8
    }

    /// 호스트 쓰기(주소 하위 4비트만 본다). 오프셋 4 = RAM A 쓰기, 6 = 파라미터 쓰기, 8·0xA = 읽기 적재.
    pub fn write(&mut self, addr: u16, v: u8) {
        let offset = (addr & 0x0f) as u8;
        self.registers[offset as usize] = v;
        match offset {
            8 => self.load_readback(self.ram_a[(v & 31) as usize]),
            0x0a => self.load_readback(self.host_parameters[v as usize]),
            4 => self.commit_host_write(true, v),
            6 => self.commit_host_write(false, v),
            _ => {}
        }
    }

    /// 16비트 버스 읽기(상위 바이트는 D1 이 켜져 있으면 0xff).
    pub fn read_bus(&self, addr: u16) -> u16 {
        let low = match addr & 0x0f {
            0 => (self.read_capture >> 16) as u8,
            1 => (self.read_capture >> 8) as u8,
            2 => self.read_capture as u8,
            _ => 0xff,
        };
        let high = if self.registers[0x0d] & 2 != 0 { 0xff } else { (self.read_capture >> 8) as u8 };
        (u16::from(high) << 8) | u16::from(low)
    }

    /// 16비트 버스 쓰기. D0 이 켜져 있거나 `g217` 이면 오프셋 0·0xC 에서 두 바이트를 한꺼번에 쓴다.
    pub fn write_bus(&mut self, addr: u16, data: u16, g217: bool) {
        // 모든 값은 이 쓰기 이전의 모드로 정한다(쓰다가 D0 을 꺼도 두 쪽 모두 옛 모드로 처리).
        let mode_m = (self.registers[0x0d] & 1 != 0) || g217;
        let low = data as u8;
        let selected = if mode_m { (data >> 8) as u8 } else { low };
        match addr & 0x0f {
            0 => {
                self.write(0, selected);
                if mode_m {
                    self.write(1, low);
                }
            }
            2 => self.write(2, selected),
            0x0c => {
                self.write(0x0c, selected);
                if mode_m {
                    self.write(0x0d, low);
                }
            }
            1 | 4 | 6 | 8 | 0x0a | 0x0d => self.write(addr, low),
            _ => {}
        }
    }

    fn load_readback(&mut self, word: u32) {
        // 읽기 전용 보관 칸(쓰기 준비 칸을 덮지 않음).
        self.read_capture = word & WORD24_MASK;
    }

    fn host_payload(&self) -> u32 {
        (u32::from(self.registers[0]) << 16) | (u32::from(self.registers[1]) << 8) | u32::from(self.registers[2])
    }

    fn commit_host_write(&mut self, ram_a: bool, address: u8) {
        let index = if ram_a { (address & 31) as usize } else { address as usize };
        let word = self.host_payload() & if ram_a { 0x00ff_ffff } else { 0x3_ffff };
        if ram_a {
            self.ram_a[index] = word;
        } else {
            self.host_parameters[index] = word;
            self.decode_parameter(address, word);
            let shift = (3 - (index & 3) as u32) * 4;
            let tap = &mut self.delay_taps[index >> 2];
            *tap = (*tap & !(15u16 << shift)) | ((((word >> 14) & 15) as u16) << shift);
        }
    }

    /// 파라미터 한 칸(18비트)을 곱셈 계수·RAM 주소로 풀어 둔다.
    fn decode_parameter(&mut self, parameter: u8, word: u32) {
        let gain = Gain { coefficient: word as u8, shift_four: word & 0x100 != 0 };
        let address = ((word >> 9) & 31) as usize;
        match parameter {
            0 => { self.routing.voice_write[31][0] = address; }
            1 => { self.gains.previous_chorus_return[2] = gain; self.routing.voice_write[31][1] = address; }
            2 => { self.gains.mix_base = gain; self.routing.mix_base_sample = address; }
            3 => { self.gains.previous_chorus_return[3] = gain; self.routing.previous_chorus_return_write2 = address; }
            4 => { self.gains.voice[0][0] = gain; self.routing.voice_read[0][0] = address; }
            5 => { self.gains.voice[0][1] = gain; self.routing.voice_read[0][1] = address; }
            6 => { self.routing.voice_write[0][0] = address; }
            7 => { self.gains.reverb_return[0][0] = gain; self.routing.voice_write[0][1] = address; }
            8 => { self.gains.output_bus_seed1 = gain; self.routing.output_bus_sample1 = address; }
            9 => { self.gains.output_capture1 = gain; }
            10 => { self.routing.output_bus_seed_write1 = address; }
            11 => { self.gains.reverb_return[0][1] = gain; self.routing.output_capture_write1 = address; }
            12 => { self.gains.voice[1][0] = gain; self.routing.voice_read[1][0] = address; }
            13 => { self.gains.voice[1][1] = gain; self.routing.voice_read[1][1] = address; }
            14 => { self.routing.voice_write[1][0] = address; }
            15 => { self.gains.reverb_return[0][2] = gain; self.routing.voice_write[1][1] = address; }
            16 => { self.gains.chorus_send_seed[0] = gain; self.routing.chorus_send_input0 = address; }
            17 => { self.gains.chorus_input_first_mix = gain; self.routing.chorus_send_sample[0] = address; }
            18 => { self.gains.reverb_return[0][3] = gain; self.routing.chorus_send_seed_write[0] = address; }
            19 => { self.gains.previous_chorus_with_send[0] = gain; self.routing.chorus_input_first_mix_write = address; }
            20 => { self.gains.reverb_return[0][4] = gain; }
            21 => { self.gains.voice[2][0] = gain; self.routing.voice_read[2][0] = address; }
            22 => { self.gains.voice[2][1] = gain; self.routing.voice_read[2][1] = address; }
            23 => { self.routing.voice_write[2][0] = address; }
            24 => { self.gains.chorus_send_complement0 = gain; self.routing.voice_write[2][1] = address; }
            25 => { self.gains.output_seed[0] = gain; self.routing.output_signal[0] = address; }
            26 => { self.gains.reverb_return[0][5] = gain; }
            27 => { self.gains.reverb_return[1][0] = gain; self.routing.output_seed_write[0] = address; }
            28 => { self.gains.output[0] = gain; self.routing.output_bias[0] = address; }
            29 => { self.gains.chorus_to_reverb[0] = gain; self.routing.chorus_to_reverb_sample[0] = address; }
            31 => { self.gains.reverb_return[1][1] = gain; self.routing.chorus_to_reverb_write[0] = address; }
            32 => { self.gains.voice[3][0] = gain; self.routing.voice_read[3][0] = address; }
            33 => { self.gains.voice[3][1] = gain; self.routing.voice_read[3][1] = address; }
            34 => { self.routing.voice_write[3][0] = address; }
            35 => { self.gains.reverb_return[1][2] = gain; self.routing.voice_write[3][1] = address; }
            36 => { self.gains.voice[4][0] = gain; self.routing.voice_read[4][0] = address; }
            37 => { self.gains.voice[4][1] = gain; self.routing.voice_read[4][1] = address; }
            38 => { self.gains.reverb_return[1][3] = gain; self.routing.voice_write[4][0] = address; }
            39 => { self.routing.voice_write[4][1] = address; }
            40 => { self.gains.reverb_return[1][4] = gain; }
            42 => { self.gains.voice[5][0] = gain; self.routing.voice_read[5][0] = address; }
            43 => { self.gains.voice[5][1] = gain; self.routing.voice_read[5][1] = address; }
            44 => { self.gains.reverb_return[1][5] = gain; self.routing.voice_write[5][0] = address; }
            45 => { self.routing.voice_write[5][1] = address; }
            46 => { self.gains.reverb_return_with_dry0 = gain; self.routing.reverb_dry_sample[0] = address; }
            47 => { self.gains.reverb_send_seed0 = gain; }
            48 => { self.routing.reverb_send_sample[0] = address; }
            49 => { self.gains.reverb_mix[0] = gain; self.routing.reverb_send_seed_write0 = address; }
            50 => { self.gains.reverb_input_first_mix = gain; self.routing.aux_delay_gain_sample[0] = address; }
            51 => { self.routing.reverb_mix_write[0] = address; }
            52 => { self.gains.voice[6][0] = gain; self.routing.voice_read[6][0] = address; }
            53 => { self.gains.voice[6][1] = gain; self.routing.voice_read[6][1] = address; }
            54 => { self.routing.voice_write[6][0] = address; }
            55 => { self.routing.voice_write[6][1] = address; }
            56 => { self.gains.reverb_return_gain1 = gain; self.routing.reverb_send_sample[1] = address; }
            57 => { self.gains.reverb_input = gain; }
            58 => { self.gains.reverb_return_with_send1 = gain; self.routing.output_seed_sample1 = address; }
            59 => { self.gains.output_seed[1] = gain; self.routing.output_signal[1] = address; }
            60 => { self.gains.output[1] = gain; }
            61 => { self.routing.output_seed_write[1] = address; }
            62 => { self.gains.voice[7][0] = gain; self.routing.voice_read[7][0] = address; }
            63 => { self.gains.reverb_input_history0 = gain; self.routing.voice_read[7][1] = address; }
            64 => { self.gains.voice[7][1] = gain; self.routing.voice_write[7][0] = address; }
            65 => { self.gains.reverb_input_history_mix = gain; self.routing.ramp_increment_sample[0] = address; }
            66 => { self.gains.ramp_increment0 = gain; self.routing.voice_write[7][1] = address; }
            67 => { self.gains.reverb_filtered_input = gain; }
            68 => { self.gains.voice[8][0] = gain; self.routing.voice_read[8][0] = address; }
            69 => { self.gains.voice[8][1] = gain; self.routing.voice_read[8][1] = address; }
            70 => { self.routing.voice_write[8][0] = address; }
            71 => { self.routing.voice_write[8][1] = address; }
            72 => { self.routing.ramp_state[0] = address; }
            73 => { self.gains.ramp_candidate[0] = gain; self.routing.reverb_dry_sample[1] = address; }
            74 => { self.gains.reverb_mix[1] = gain; self.routing.ramp_limit_sample[0] = address; }
            75 => { self.gains.ramp_limit[0] = gain; self.routing.voice_read[9][0] = address; }
            76 => { self.gains.voice[9][0] = gain; self.routing.reverb_mix_write[1] = address; }
            77 => { self.gains.ramp_next[0] = gain; self.routing.ramp_reset_sample[0] = address; }
            78 => { self.routing.voice_write[9][0] = address; }
            79 => { self.gains.diffuser_input[0] = gain; self.routing.ramp_next_write[0] = address; }
            80 => { self.gains.voice[9][1] = gain; self.routing.voice_read[9][1] = address; }
            82 => { self.gains.diffuser_feedback[0] = gain; self.routing.voice_write[9][1] = address; }
            84 => { self.gains.diffuser_input[1] = gain; }
            85 => { self.gains.voice[10][0] = gain; self.routing.voice_read[10][0] = address; }
            86 => { self.gains.voice[10][1] = gain; self.routing.voice_read[10][1] = address; }
            87 => { self.routing.voice_write[10][0] = address; }
            88 => { self.routing.voice_write[10][1] = address; }
            89 => { self.gains.output_seed[2] = gain; }
            90 => { self.routing.output_signal[2] = address; }
            91 => { self.routing.output_seed_write[2] = address; }
            92 => { self.gains.output[2] = gain; self.routing.output_bias[2] = address; }
            93 => { self.gains.diffuser_feedback[1] = gain; }
            94 => { self.gains.voice[11][0] = gain; self.routing.voice_read[11][0] = address; }
            95 => { self.gains.diffuser_input[2] = gain; self.routing.voice_read[11][1] = address; }
            96 => { self.gains.voice[11][1] = gain; self.routing.voice_write[11][0] = address; }
            98 => { self.gains.diffuser_feedback[2] = gain; self.routing.voice_write[11][1] = address; }
            100 => { self.gains.voice[12][0] = gain; self.routing.voice_read[12][0] = address; }
            101 => { self.gains.voice[12][1] = gain; self.routing.voice_read[12][1] = address; }
            102 => { self.routing.voice_write[12][0] = address; }
            103 => { self.routing.voice_write[12][1] = address; }
            104 => { self.gains.chorus_send_seed[1] = gain; }
            105 => { self.gains.reverb_feedback_base = gain; self.routing.chorus_send_sample[1] = address; }
            106 => { self.gains.chorus_send_capture1 = gain; self.routing.chorus_send_seed_write[1] = address; }
            107 => { self.gains.reverb_damping_history = gain; }
            108 => { self.routing.chorus_send_capture_write1 = address; }
            109 => { self.gains.previous_chorus_with_send[1] = gain; self.routing.previous_chorus_return_sample2 = address; }
            110 => { self.routing.chorus_to_reverb_sample[1] = address; }
            111 => { self.gains.chorus_to_reverb[1] = gain; }
            112 => { self.gains.reverb_feedback_gain = gain; self.routing.voice_read[13][0] = address; }
            113 => { self.gains.voice[13][0] = gain; self.routing.chorus_to_reverb_write[1] = address; }
            114 => { self.gains.voice[13][1] = gain; self.routing.voice_read[13][1] = address; }
            115 => { self.gains.reverb_damped_feedback = gain; self.routing.voice_write[13][0] = address; }
            116 => { self.routing.voice_write[13][1] = address; }
            117 => { self.gains.reverb_tail_input = gain; }
            118 => { self.gains.voice[14][0] = gain; self.routing.voice_read[14][0] = address; }
            119 => { self.gains.voice[14][1] = gain; self.routing.voice_read[14][1] = address; }
            120 => { self.gains.tail_input[0] = gain; self.routing.voice_write[14][0] = address; }
            121 => { self.gains.output_seed[3] = gain; self.routing.voice_write[14][1] = address; }
            122 => { self.routing.output_signal[3] = address; }
            123 => { self.gains.tail_feedback[0] = gain; self.routing.output_seed_write[3] = address; }
            124 => { self.gains.output[3] = gain; self.routing.output_bias[3] = address; }
            125 => { self.gains.voice[15][0] = gain; self.routing.voice_read[15][0] = address; }
            126 => { self.gains.voice[15][1] = gain; self.routing.voice_read[15][1] = address; }
            127 => { self.routing.voice_write[15][0] = address; }
            128 => { self.routing.voice_write[15][1] = address; }
            129 => { self.routing.ramp_state[1] = address; }
            130 => { self.gains.ramp_candidate[1] = gain; self.routing.ramp_increment_sample[1] = address; }
            131 => { self.routing.ramp_limit_sample[1] = address; }
            132 => { self.gains.ramp_limit[1] = gain; }
            133 => { self.gains.voice[16][0] = gain; self.routing.voice_read[16][0] = address; }
            134 => { self.gains.ramp_next[1] = gain; self.routing.ramp_reset_sample[1] = address; }
            135 => { self.routing.voice_write[16][0] = address; }
            136 => { self.routing.ramp_next_write[1] = address; }
            137 => { self.gains.voice[16][1] = gain; self.routing.voice_read[16][1] = address; }
            138 => { self.gains.tail_input[1] = gain; self.routing.ramp_range_sample1 = address; }
            139 => { self.gains.ramp_range_capture1 = gain; self.routing.voice_write[16][1] = address; }
            140 => { self.gains.voice[17][0] = gain; self.routing.voice_read[17][0] = address; }
            141 => { self.gains.tail_feedback[1] = gain; self.routing.ramp_range_capture_write1 = address; }
            142 => { self.routing.voice_write[17][0] = address; }
            143 => { self.gains.voice[17][1] = gain; self.routing.voice_read[17][1] = address; }
            144 => { self.routing.chorus_input_second_sample = address; }
            145 => { self.routing.voice_write[17][1] = address; }
            146 => { self.gains.chorus_input_mix = gain; self.routing.chorus_input_first_sample = address; }
            147 => { self.gains.voice[18][0] = gain; self.routing.voice_read[18][0] = address; }
            148 => { self.gains.tail_input[2] = gain; self.routing.chorus_input_mix_write = address; }
            149 => { self.routing.voice_write[18][0] = address; }
            150 => { self.gains.voice[18][1] = gain; self.routing.voice_read[18][1] = address; }
            152 => { self.gains.tail_feedback[2] = gain; self.routing.voice_write[18][1] = address; }
            153 => { self.gains.output_seed[4] = gain; }
            154 => { self.routing.output_signal[4] = address; }
            155 => { self.gains.reverb_tail_storage1 = gain; self.routing.output_seed_write[4] = address; }
            156 => { self.gains.output[4] = gain; self.routing.output_bias[4] = address; }
            157 => { self.gains.voice[19][0] = gain; self.routing.voice_read[19][0] = address; }
            158 => { self.gains.voice[19][1] = gain; self.routing.voice_read[19][1] = address; }
            159 => { self.routing.voice_write[19][0] = address; }
            160 => { self.routing.voice_write[19][1] = address; }
            161 => { self.routing.chorus_fold_source[0] = address; }
            162 => { self.gains.phase_fold[0] = gain; self.routing.chorus_phase_base[0] = address; }
            163 => { self.routing.voice_read[20][0] = address; }
            164 => { self.gains.voice[20][0] = gain; self.routing.chorus_phase_write[0] = address; }
            166 => { self.routing.voice_write[20][0] = address; }
            167 => { self.gains.voice[20][1] = gain; self.routing.voice_read[20][1] = address; }
            168 => { self.routing.aux_delay_gain_sample[1] = address; }
            169 => { self.routing.voice_write[20][1] = address; }
            171 => { self.gains.voice[21][0] = gain; self.routing.voice_read[21][0] = address; }
            172 => { self.gains.voice[21][1] = gain; self.routing.voice_read[21][1] = address; }
            173 => { self.routing.voice_write[21][0] = address; }
            174 => { self.routing.voice_write[21][1] = address; }
            176 => { self.gains.aux_delay_transfer2 = gain; self.routing.aux_delay_source2 = address; }
            177 => { self.routing.chorus_phase_base_sample1 = address; }
            178 => { self.gains.chorus_phase_base1 = gain; }
            179 => { self.gains.voice[22][0] = gain; self.routing.voice_read[22][0] = address; }
            180 => { self.gains.voice[22][1] = gain; self.routing.voice_read[22][1] = address; }
            181 => { self.routing.voice_write[22][0] = address; }
            182 => { self.routing.voice_write[22][1] = address; }
            183 => { self.routing.chorus_fold_source[1] = address; }
            184 => { self.gains.phase_fold[1] = gain; }
            185 => { self.routing.chorus_phase_offset_sample[1] = address; }
            186 => { self.gains.chorus_phase[1] = gain; self.routing.chorus_phase_fold_write1 = address; }
            187 => { self.gains.output_seed[5] = gain; self.routing.output_signal[5] = address; }
            188 => { self.gains.output[5] = gain; self.routing.output_bias[5] = address; }
            189 => { self.routing.output_seed_write[5] = address; }
            191 => { self.gains.voice[23][0] = gain; self.routing.voice_read[23][0] = address; }
            192 => { self.gains.voice[23][1] = gain; self.routing.voice_read[23][1] = address; }
            193 => { self.gains.chorus_return_gain[0] = gain; self.routing.voice_write[23][0] = address; }
            194 => { self.routing.voice_write[23][1] = address; }
            195 => { self.gains.voice[24][0] = gain; self.routing.voice_read[24][0] = address; }
            196 => { self.gains.voice[24][1] = gain; self.routing.voice_read[24][1] = address; }
            197 => { self.routing.voice_write[24][0] = address; }
            198 => { self.gains.chorus_phase_residual1 = gain; self.routing.voice_write[24][1] = address; }
            199 => { self.routing.chorus_input_sample = address; }
            200 => { self.gains.chorus_return_with_input0 = gain; self.routing.chorus_phase_residual_write1 = address; }
            201 => { self.gains.chorus_input_gain = gain; self.routing.chorus_return_send_sample[0] = address; }
            202 => { self.gains.chorus_return_mix[0] = gain; }
            203 => { self.gains.chorus_return_gain[1] = gain; }
            204 => { self.routing.chorus_return_mix_write[0] = address; }
            205 => { self.gains.voice[25][0] = gain; self.routing.voice_read[25][0] = address; }
            206 => { self.gains.voice[25][1] = gain; self.routing.voice_read[25][1] = address; }
            207 => { self.routing.voice_write[25][0] = address; }
            208 => { self.routing.voice_write[25][1] = address; }
            209 => { self.gains.chorus_input_residual = gain; self.routing.chorus_return_send_sample[1] = address; }
            210 => { self.gains.chorus_return_with_send1 = gain; self.routing.chorus_crossfeed_sample = address; }
            211 => { self.gains.chorus_delay_input = gain; self.routing.chorus_input_residual_write = address; }
            212 => { self.gains.chorus_return_mix[1] = gain; }
            214 => { self.routing.chorus_return_mix_write[1] = address; }
            215 => { self.gains.voice[26][0] = gain; self.routing.voice_read[26][0] = address; }
            216 => { self.gains.voice[26][1] = gain; self.routing.voice_read[26][1] = address; }
            217 => { self.routing.voice_write[26][0] = address; }
            218 => { self.routing.voice_write[26][1] = address; }
            219 => { self.gains.output_seed[6] = gain; self.routing.output_signal[6] = address; }
            220 => { self.gains.output[6] = gain; self.routing.output_bias[6] = address; }
            221 => { self.routing.output_seed_write[6] = address; }
            223 => { self.gains.voice[27][0] = gain; self.routing.voice_read[27][0] = address; }
            224 => { self.gains.voice[27][1] = gain; self.routing.voice_read[27][1] = address; }
            225 => { self.routing.voice_write[27][0] = address; }
            226 => { self.routing.voice_write[27][1] = address; }
            227 => { self.gains.voice28_base = gain; self.routing.chorus_fold_source[2] = address; }
            228 => { self.gains.phase_fold[2] = gain; self.routing.chorus_phase_base[2] = address; }
            229 => { self.gains.mix_base_update = gain; self.routing.mix_base_update_sample = address; }
            230 => { self.gains.voice[28][0] = gain; }
            231 => { self.routing.mix_base_update_write = address; }
            232 => { self.gains.voice28_routed_sum = gain; self.routing.chorus_fold_source[3] = address; }
            233 => { self.gains.phase_fold[3] = gain; self.routing.chorus_phase_base[3] = address; }
            234 => { self.routing.voice28_routed_sum_write = address; }
            235 => { self.gains.chorus_phase_feedback2 = gain; self.routing.chorus_phase_feedback_sample2 = address; }
            236 => { self.gains.chorus_phase[3] = gain; self.routing.chorus_phase_offset_sample[3] = address; }
            237 => { self.routing.chorus_phase_feedback_write2 = address; }
            238 => { self.routing.chorus_phase_write[3] = address; }
            239 => { self.gains.voice[29][0] = gain; self.routing.voice_read[29][0] = address; }
            240 => { self.gains.voice[29][1] = gain; self.routing.voice_read[29][1] = address; }
            241 => { self.routing.voice_write[29][0] = address; }
            242 => { self.routing.voice_write[29][1] = address; }
            245 => { self.gains.voice[30][0] = gain; self.routing.voice_read[30][0] = address; }
            246 => { self.gains.voice[30][1] = gain; self.routing.voice_read[30][1] = address; }
            247 => { self.routing.voice_write[30][0] = address; }
            248 => { self.routing.voice_write[30][1] = address; }
            249 => { self.gains.output_seed[7] = gain; self.routing.output_signal[7] = address; }
            251 => { self.routing.output_seed_write[7] = address; }
            252 => { self.gains.output[7] = gain; self.routing.output_bias[7] = address; }
            254 => { self.gains.voice[31][0] = gain; self.routing.voice_read[31][0] = address; }
            255 => { self.gains.voice[31][1] = gain; self.routing.voice_read[31][1] = address; }
            _ => {}
        }
    }

    /// 목소리 32 개(부호 있는 18비트)를 넣어 한 프레임을 계산한다.
    /// D0(짧은 모드)가 켜져 있으면 계산하지 않고 `None`. D6 이 꺼져 있으면 전부 0 인 프레임.
    pub fn process_frame(&mut self, voices: [i32; 32]) -> Option<Frame> {
        if self.registers[0x0d] & 1 != 0 {
            return None;
        }
        self.delay_counter = self.delay_counter.wrapping_sub(1);
        if !self.has_previous_frame {
            // 첫 프레임이 쓰는 이전 값 준비.
            self.previous_ram_address = self.routing.voice_write[31][0];
            self.previous_leg1_address = self.routing.voice_write[31][1];
            self.previous_delay_high = self.delay_taps[0] & 0xf000;
            self.has_previous_frame = true;
        }
        let output = self.run_program(&voices);
        Some(if self.registers[0x0d] & 0x40 != 0 { output } else { Frame::default() })
    }

    fn prepare_voices(&self, voices: &[i32; 32]) -> [[u32; 2]; 32] {
        let mut products = [[0u32; 2]; 32];
        let sign_mask: u32 = if self.registers[0x0d] & 4 != 0 { 0 } else { 0x20000 };
        for voice in 0..32 {
            let sample = ((voices[voice] as u32 & 0x3ffff) ^ sign_mask) << 6;
            // 28번 목소리는 곱셈이 한 갈래뿐.
            let leg_count = if voice == 28 { 1 } else { 2 };
            for leg in 0..leg_count {
                let gain = self.gains.voice[voice][leg];
                products[voice][leg] = align_product(multiply24x8(sample, gain.coefficient), gain.shift_four);
            }
        }
        products
    }

    fn run_program(&mut self, voices: &[i32; 32]) -> Frame {
        let mut frame = ProgramFrame::new();
        self.run_input_stage(&mut frame, voices);
        self.run_reverb_stage(&mut frame);
        self.run_chorus_stage(&mut frame)
    }

    fn run_input_stage(&mut self, frame: &mut ProgramFrame, voices: &[i32; 32]) {
        self.ram_a[self.previous_ram_address] = self.pending_voice_sums[0];
        let leg1 = if self.latch_leg1 { self.previous_leg1_address } else { self.routing.voice_write[31][1] };
        self.ram_a[leg1] = self.pending_voice_sums[1];

        let previous_mix_base = self.previous_mix_base;
        let previous_chorus_tap2 = self.previous_chorus[0];
        let previous_chorus_return2 = multiply_add(
            previous_mix_base,
            previous_chorus_tap2,
            self.gains.previous_chorus_return[2]);
        let mix_base_sample = self.ram_a[self.routing.mix_base_sample];
        self.ram_a[self.routing.previous_chorus_return_write2] = previous_chorus_return2;

        frame.voice_products = self.prepare_voices(voices);
        self.mix_voices(&frame.voice_products, 0, 1);

        frame.mix_base = multiply_add(mix_base_sample, self.previous_mix_sample, self.gains.mix_base);
        let output1_bus_sample = self.ram_a[self.routing.output_bus_sample1];
        self.ram_a[self.routing.output_bus_seed_write1] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_bus_seed1);
        self.ram_a[self.routing.output_capture_write1] = multiply_subtract(frame.mix_base, output1_bus_sample, self.gains.output_capture1);

        let voice01_leg1_input = self.ram_a[self.routing.voice_read[1][1]];
        self.write_voice_pair(
            [self.ram_a[self.routing.voice_read[1][0]], voice01_leg1_input],
            frame.voice_products[1],
            self.routing.voice_write[1]);

        let chorus_send0_input = self.ram_a[self.routing.chorus_send_input0];
        let chorus_send0_sample = self.ram_a[self.routing.chorus_send_sample[0]];
        self.ram_a[self.routing.chorus_send_seed_write[0]] = multiply_add(frame.mix_base, voice01_leg1_input, self.gains.chorus_send_seed[0]);
        let chorus_input_first_mix = multiply_add(
            chorus_send0_sample,
            chorus_send0_input,
            self.gains.chorus_input_first_mix);
        self.ram_a[self.routing.chorus_input_first_mix_write] = chorus_input_first_mix;

        self.mix_voices(&frame.voice_products, 2, 3);

        frame.output0_signal = self.ram_a[self.routing.output_signal[0]];
        self.ram_a[self.routing.output_seed_write[0]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_seed[0]);

        frame.output0_bias = self.ram_a[self.routing.output_bias[0]];
        let chorus_to_reverb0_sample = self.ram_a[self.routing.chorus_to_reverb_sample[0]];
        let previous_chorus_tap3 = self.previous_chorus[1];
        let previous_chorus_return3 = multiply_add(
            previous_mix_base,
            previous_chorus_tap3,
            self.gains.previous_chorus_return[3]);
        let previous_chorus_with_send0 = multiply_add(
            previous_chorus_return3,
            chorus_send0_sample,
            self.gains.previous_chorus_with_send[0]);
        let chorus_send0_complement = multiply_subtract(
            frame.mix_base,
            previous_chorus_with_send0,
            self.gains.chorus_send_complement0);
        let chorus_to_reverb0 = multiply_subtract(
            chorus_to_reverb0_sample,
            chorus_send0_complement,
            self.gains.chorus_to_reverb[0]);
        self.ram_a[self.routing.chorus_to_reverb_write[0]] = chorus_to_reverb0;

        self.mix_voices(&frame.voice_products, 3, 6);

        let reverb_dry0_sample = self.ram_a[self.routing.reverb_dry_sample[0]];
        let reverb_send0_sample = self.ram_a[self.routing.reverb_send_sample[0]];
        self.ram_a[self.routing.reverb_send_seed_write0] = multiply_add(frame.mix_base, reverb_dry0_sample, self.gains.reverb_send_seed0);
        let previous_delay_high = self.previous_delay_high;

        let reverb_return0 = self.mix_reverb_return(
            frame.mix_base,
            [
                self.read_delay(previous_delay_high | (self.delay_taps[0] & 0x0fff)), self.read_delay(self.delay_taps[1]),
                self.read_delay(self.delay_taps[2]), self.read_delay(self.delay_taps[3]), self.read_delay(self.delay_taps[4])
            ],
            self.gains.reverb_return[0]);
        let reverb_return0_with_dry = multiply_add(
            reverb_dry0_sample,
            reverb_return0,
            self.gains.reverb_return_with_dry0);
        let aux_delay_gain0_sample = self.ram_a[self.routing.aux_delay_gain_sample[0]];

        self.ram_a[self.routing.reverb_mix_write[0]] = multiply_add(
            reverb_return0_with_dry,
            reverb_send0_sample,
            self.gains.reverb_mix[0]);

        self.mix_voices(&frame.voice_products, 6, 7);

        let reverb_send1_sample = self.ram_a[self.routing.reverb_send_sample[1]];
        let output1_seed = multiply_add(frame.mix_base, self.ram_a[self.routing.output_seed_sample1], self.gains.output_seed[1]);
        frame.output1_signal = self.ram_a[self.routing.output_signal[1]];
        self.ram_a[self.routing.output_seed_write[1]] = output1_seed;

        let voice07_leg1_input = self.ram_a[self.routing.voice_read[7][1]];
        self.ram_a[self.routing.voice_write[7][0]] = add_product(self.ram_a[self.routing.voice_read[7][0]], frame.voice_products[7][0]);
        let ramp0_increment_sample = self.ram_a[self.routing.ramp_increment_sample[0]];
        self.ram_a[self.routing.voice_write[7][1]] = add_product(voice07_leg1_input, frame.voice_products[7][1]);

        let reverb_return1 = self.mix_reverb_return(
            frame.mix_base,
            [
                self.read_delay(self.delay_taps[5]), self.read_delay(self.delay_taps[6]), self.read_delay(self.delay_taps[7]),
                self.read_delay(self.delay_taps[8]), self.read_delay(self.delay_taps[9])
            ],
            self.gains.reverb_return[1]);

        let reverb_input_history0 = multiply_add(
            frame.mix_base,
            self.read_delay(self.delay_taps[12]),
            self.gains.reverb_input_history0);
        let reverb_input_history_mix = multiply_add(
            reverb_input_history0,
            self.read_delay(self.delay_taps[11]),
            self.gains.reverb_input_history_mix);
        let previous_delay_read = self.previous_delay_read;
        let aux_delay_transfer0 = multiply_add_raw(frame.mix_base,
            self.read_dram(previous_delay_read), (aux_delay_gain0_sample >> 16) as u8, true);

        self.write_delay(self.delay_taps[13], aux_delay_transfer0);

        let reverb_input_first_mix = multiply_add(frame.mix_base, reverb_send0_sample, self.gains.reverb_input_first_mix);
        let reverb_input = multiply_add(reverb_input_first_mix, reverb_send1_sample, self.gains.reverb_input);
        self.write_delay(self.delay_taps[15], reverb_input);

        self.mix_voices(&frame.voice_products, 8, 9);

        let ramp0_state = self.ram_a[self.routing.ramp_state[0]];
        let reverb_dry1_sample = self.ram_a[self.routing.reverb_dry_sample[1]];
        let reverb_return1_gain = multiply_add(frame.mix_base, reverb_return1, self.gains.reverb_return_gain1);
        let reverb_return1_with_send = multiply_add(
            reverb_return1_gain,
            reverb_send1_sample,
            self.gains.reverb_return_with_send1);
        let ramp0_limit_sample = self.ram_a[self.routing.ramp_limit_sample[0]];
        let voice09_leg0_input = self.ram_a[self.routing.voice_read[9][0]];
        self.ram_a[self.routing.reverb_mix_write[1]] = multiply_subtract(
            reverb_return1_with_send,
            reverb_dry1_sample,
            self.gains.reverb_mix[1]);

        frame.reverb_predelay_sample = self.read_delay(self.delay_taps[16]);
        self.write_delay(self.delay_taps[17], multiply_add(reverb_input_history_mix, reverb_input, self.gains.reverb_filtered_input));

        let ramp0_reset_sample = self.ram_a[self.routing.ramp_reset_sample[0]];
        self.ram_a[self.routing.voice_write[9][0]] = add_product(voice09_leg0_input, frame.voice_products[9][0]);

        let ramp0_increment = multiply_add(ramp0_increment_sample, ramp0_increment_sample, self.gains.ramp_increment0);
        let ramp0_candidate = multiply_subtract(ramp0_increment, ramp0_state, self.gains.ramp_candidate[0]);
        let ramp0_wrapped = wrap_ramp(
            ramp0_candidate,
            ramp0_limit_sample,
            ramp0_reset_sample,
            self.gains.ramp_limit[0]);
        self.ram_a[self.routing.ramp_next_write[0]] = multiply_add(ramp0_wrapped, voice09_leg0_input, self.gains.ramp_next[0]);

        self.ram_a[self.routing.voice_write[9][1]] = add_product(self.ram_a[self.routing.voice_read[9][1]], frame.voice_products[9][1]);

    }

    fn run_reverb_stage(&mut self, frame: &mut ProgramFrame) {
        self.mix_voices(&frame.voice_products, 10, 11);

        frame.output2_signal = self.ram_a[self.routing.output_signal[2]];
        self.ram_a[self.routing.output_seed_write[2]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_seed[2]);

        let reverb_diffuser0 = process_delay_section(
            frame.reverb_predelay_sample,
            self.read_delay(self.delay_taps[18]),
            self.gains.diffuser_input[0],
            self.gains.diffuser_feedback[0]);
        let reverb_diffuser1 = process_delay_section(
            reverb_diffuser0.output,
            self.read_delay(self.delay_taps[19]),
            self.gains.diffuser_input[1],
            self.gains.diffuser_feedback[1]);
        self.write_delay(self.delay_taps[20], reverb_diffuser0.internal);
        self.write_delay(self.delay_taps[21], reverb_diffuser1.internal);

        frame.output2_bias = self.ram_a[self.routing.output_bias[2]];
        self.mix_voices(&frame.voice_products, 11, 13);

        let reverb_diffuser2 = process_delay_section(
            reverb_diffuser1.output,
            self.read_delay(self.delay_taps[22]),
            self.gains.diffuser_input[2],
            self.gains.diffuser_feedback[2]);
        self.write_delay(self.delay_taps[24], reverb_diffuser2.internal);

        let chorus_send1_sample = self.ram_a[self.routing.chorus_send_sample[1]];
        self.ram_a[self.routing.chorus_send_seed_write[1]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.chorus_send_seed[1]);
        let chorus_send1_capture = multiply_subtract(frame.mix_base, chorus_send1_sample, self.gains.chorus_send_capture1);
        self.ram_a[self.routing.chorus_send_capture_write1] = chorus_send1_capture;
        let previous_chorus_return2_sample = self.ram_a[self.routing.previous_chorus_return_sample2];
        let chorus_to_reverb1_sample = self.ram_a[self.routing.chorus_to_reverb_sample[1]];
        let previous_chorus_with_send1 = multiply_add(
            previous_chorus_return2_sample,
            chorus_send1_capture,
            self.gains.previous_chorus_with_send[1]);
        let chorus_to_reverb1 = multiply_add(
            previous_chorus_with_send1,
            chorus_to_reverb1_sample,
            self.gains.chorus_to_reverb[1]);
        let voice13_leg0_input = self.ram_a[self.routing.voice_read[13][0]];
        self.ram_a[self.routing.chorus_to_reverb_write[1]] = chorus_to_reverb1;

        self.write_voice_pair(
            [voice13_leg0_input, self.ram_a[self.routing.voice_read[13][1]]],
            frame.voice_products[13],
            self.routing.voice_write[13]);
        let voice14_leg1_input = self.ram_a[self.routing.voice_read[14][1]];
        self.write_voice_pair(
            [self.ram_a[self.routing.voice_read[14][0]], voice14_leg1_input],
            frame.voice_products[14],
            self.routing.voice_write[14]);

        frame.output3_signal = self.ram_a[self.routing.output_signal[3]];
        self.ram_a[self.routing.output_seed_write[3]] = multiply_add(frame.mix_base, voice14_leg1_input, self.gains.output_seed[3]);

        frame.output3_bias = self.ram_a[self.routing.output_bias[3]];
        self.mix_voices(&frame.voice_products, 15, 16);

        let reverb_feedback_base = multiply_add(frame.mix_base, frame.mix_base, self.gains.reverb_feedback_base);
        let reverb_damping_history = multiply_add(
            reverb_feedback_base,
            self.read_delay(self.delay_taps[25]),
            self.gains.reverb_damping_history);
        let reverb_feedback_gain = multiply_add(
            frame.mix_base,
            self.read_delay(self.delay_taps[26]),
            self.gains.reverb_feedback_gain);
        let reverb_damped_feedback = multiply_add(
            reverb_damping_history,
            reverb_feedback_gain,
            self.gains.reverb_damped_feedback);
        let reverb_tail_input = multiply_add(
            reverb_damped_feedback,
            reverb_diffuser2.output,
            self.gains.reverb_tail_input);
        let reverb_tail0 = process_delay_section(
            reverb_tail_input,
            self.read_delay(self.delay_taps[27]),
            self.gains.tail_input[0],
            self.gains.tail_feedback[0]);
        self.write_delay(self.delay_taps[28], reverb_feedback_gain);
        self.write_delay(self.delay_taps[29], reverb_damped_feedback);
        self.write_delay(self.delay_taps[30], reverb_tail0.internal);
        self.write_delay(self.delay_taps[31], reverb_tail0.output);

        let ramp1_state = self.ram_a[self.routing.ramp_state[1]];
        let ramp1_increment_sample = self.ram_a[self.routing.ramp_increment_sample[1]];
        let ramp1_limit_sample = self.ram_a[self.routing.ramp_limit_sample[1]];
        let ramp1_reset_sample = self.ram_a[self.routing.ramp_reset_sample[1]];
        self.ram_a[self.routing.voice_write[16][0]] = add_product(self.ram_a[self.routing.voice_read[16][0]], frame.voice_products[16][0]);

        let ramp1_candidate = multiply_subtract(ramp1_increment_sample, ramp1_state, self.gains.ramp_candidate[1]);
        let ramp1_wrapped = wrap_ramp(
            ramp1_candidate,
            ramp1_limit_sample,
            ramp1_reset_sample,
            self.gains.ramp_limit[1]);
        self.ram_a[self.routing.ramp_next_write[1]] = multiply_add(ramp1_wrapped, ramp1_candidate, self.gains.ramp_next[1]);

        let ramp1_range_sample = self.ram_a[self.routing.ramp_range_sample1];
        self.ram_a[self.routing.voice_write[16][1]] = add_product(self.ram_a[self.routing.voice_read[16][1]], frame.voice_products[16][1]);

        let voice17_leg0_input = self.ram_a[self.routing.voice_read[17][0]];
        self.ram_a[self.routing.ramp_range_capture_write1] = multiply_add(frame.mix_base, ramp1_range_sample, self.gains.ramp_range_capture1);

        self.ram_a[self.routing.voice_write[17][0]] = add_product(voice17_leg0_input, frame.voice_products[17][0]);
        let chorus_input_second_sample = self.ram_a[self.routing.chorus_input_second_sample];
        self.ram_a[self.routing.voice_write[17][1]] = add_product(self.ram_a[self.routing.voice_read[17][1]], frame.voice_products[17][1]);

        let chorus_input_first_sample = self.ram_a[self.routing.chorus_input_first_sample];
        let chorus_input_mix = multiply_add(
            chorus_input_first_sample,
            chorus_input_second_sample,
            self.gains.chorus_input_mix);
        let voice18_leg0_input = self.ram_a[self.routing.voice_read[18][0]];
        self.ram_a[self.routing.chorus_input_mix_write] = chorus_input_mix;

        self.ram_a[self.routing.voice_write[18][0]] = add_product(voice18_leg0_input, frame.voice_products[18][0]);
        self.ram_a[self.routing.voice_write[18][1]] = add_product(self.ram_a[self.routing.voice_read[18][1]], frame.voice_products[18][1]);

        frame.output4_signal = self.ram_a[self.routing.output_signal[4]];
        self.ram_a[self.routing.output_seed_write[4]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_seed[4]);

        frame.output4_bias = self.ram_a[self.routing.output_bias[4]];
        self.mix_voices(&frame.voice_products, 19, 20);

        let reverb_tail1 = process_delay_section(
            self.read_delay(self.delay_taps[33]),
            self.read_delay(self.delay_taps[32]),
            self.gains.tail_input[1],
            self.gains.tail_feedback[1]);
        let reverb_tail2 = process_delay_section(
            self.read_delay(self.delay_taps[35]),
            self.read_delay(self.delay_taps[34]),
            self.gains.tail_input[2],
            self.gains.tail_feedback[2]);
        self.write_delay(self.delay_taps[36], reverb_tail1.output);
        self.write_delay(self.delay_taps[37], reverb_tail2.internal);
        self.write_delay(self.delay_taps[38], reverb_tail2.output);
        self.write_delay(self.delay_taps[39], multiply_subtract(frame.mix_base, reverb_tail1.internal, self.gains.reverb_tail_storage1));

        frame.chorus_fold0_source = self.ram_a[self.routing.chorus_fold_source[0]];

    }

    fn run_chorus_stage(&mut self, frame: &mut ProgramFrame) -> Frame {
        let chorus_phase0_base = self.ram_a[self.routing.chorus_phase_base[0]];
        let voice20_leg0_input = self.ram_a[self.routing.voice_read[20][0]];
        let chorus_phase0 = fold_phase(
            chorus_phase0_base,
            frame.chorus_fold0_source,
            self.gains.phase_fold[0],
            PhaseFold::Positive);
        self.ram_a[self.routing.chorus_phase_write[0]] = chorus_phase0;

        self.ram_a[self.routing.voice_write[20][0]] = add_product(voice20_leg0_input, frame.voice_products[20][0]);
        let aux_delay_gain1_sample = self.ram_a[self.routing.aux_delay_gain_sample[1]];
        self.ram_a[self.routing.voice_write[20][1]] = add_product(self.ram_a[self.routing.voice_read[20][1]], frame.voice_products[20][1]);
        self.mix_voices(&frame.voice_products, 21, 22);
        let aux_delay_source2 = self.ram_a[self.routing.aux_delay_source2];
        let chorus_phase1_base_sample = self.ram_a[self.routing.chorus_phase_base_sample1];
        self.mix_voices(&frame.voice_products, 22, 23);

        let chorus_fold1_source = self.ram_a[self.routing.chorus_fold_source[1]];
        let chorus_phase1_offset_sample = self.ram_a[self.routing.chorus_phase_offset_sample[1]];
        let chorus_phase1_base = multiply_add(frame.mix_base, chorus_phase1_base_sample, self.gains.chorus_phase_base1);
        let chorus_phase1_fold = fold_phase(
            chorus_phase1_base,
            chorus_fold1_source,
            self.gains.phase_fold[1],
            PhaseFold::Negative);
        self.ram_a[self.routing.chorus_phase_fold_write1] = chorus_phase1_fold;

        let output5_signal = self.ram_a[self.routing.output_signal[5]];
        let output5_bias = self.ram_a[self.routing.output_bias[5]];
        self.ram_a[self.routing.output_seed_write[5]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_seed[5]);

        let chorus_tap0 = self.read_chorus_tap(chorus_phase0);
        let aux_delay_transfer1 = multiply_add_raw(frame.mix_base,
            self.read_delay(self.delay_taps[40]), (aux_delay_gain1_sample >> 16) as u8, true);

        self.write_delay(self.delay_taps[43], aux_delay_transfer1);
        self.write_delay(self.delay_taps[44], multiply_add(aux_delay_source2, frame.mix_base, self.gains.aux_delay_transfer2));

        self.mix_voices(&frame.voice_products, 23, 25);

        let chorus_phase1 = multiply_subtract(
            chorus_phase1_fold,
            chorus_phase1_offset_sample,
            self.gains.chorus_phase[1]);
        let chorus_input_sample = self.ram_a[self.routing.chorus_input_sample];
        self.ram_a[self.routing.chorus_phase_residual_write1] = multiply_add(
            chorus_phase1,
            chorus_phase1,
            self.gains.chorus_phase_residual1);

        let chorus_return0_send_sample = self.ram_a[self.routing.chorus_return_send_sample[0]];
        let chorus_return0_gain = multiply_add(frame.mix_base, chorus_tap0, self.gains.chorus_return_gain[0]);
        let chorus_return0_with_input = multiply_add(
            chorus_return0_gain,
            chorus_input_sample,
            self.gains.chorus_return_with_input0);
        let chorus_return_mix0 = multiply_subtract(
            chorus_return0_with_input,
            chorus_return0_send_sample,
            self.gains.chorus_return_mix[0]);
        self.ram_a[self.routing.chorus_return_mix_write[0]] = chorus_return_mix0;

        self.mix_voices(&frame.voice_products, 25, 26);

        let chorus_input_gain = multiply_add(frame.mix_base, chorus_input_sample, self.gains.chorus_input_gain);
        let chorus_return1_send_sample = self.ram_a[self.routing.chorus_return_send_sample[1]];
        let chorus_crossfeed_sample = self.ram_a[self.routing.chorus_crossfeed_sample];
        self.ram_a[self.routing.chorus_input_residual_write] = multiply_add(chorus_input_gain, frame.mix_base, self.gains.chorus_input_residual);

        let chorus_return1_gain = multiply_add(
            frame.mix_base,
            self.read_chorus_tap(chorus_phase1),
            self.gains.chorus_return_gain[1]);
        let chorus_return1_with_send = multiply_add(
            chorus_return1_gain,
            chorus_return1_send_sample,
            self.gains.chorus_return_with_send1);
        let chorus_return_mix1 = multiply_add(
            chorus_return1_with_send,
            chorus_crossfeed_sample,
            self.gains.chorus_return_mix[1]);

        self.ram_a[self.routing.chorus_return_mix_write[1]] = chorus_return_mix1;

        self.mix_voices(&frame.voice_products, 26, 27);

        let output6_signal = self.ram_a[self.routing.output_signal[6]];
        let output6_bias = self.ram_a[self.routing.output_bias[6]];
        self.ram_a[self.routing.output_seed_write[6]] = multiply_add(frame.mix_base, frame.mix_base, self.gains.output_seed[6]);

        let voice27_leg1_input = self.ram_a[self.routing.voice_read[27][1]];
        self.write_voice_pair(
            [self.ram_a[self.routing.voice_read[27][0]], voice27_leg1_input],
            frame.voice_products[27],
            self.routing.voice_write[27]);

        let chorus_fold2_source = self.ram_a[self.routing.chorus_fold_source[2]];
        let chorus_phase2_base = self.ram_a[self.routing.chorus_phase_base[2]];
        let mix_base_update_sample = self.ram_a[self.routing.mix_base_update_sample];
        self.ram_a[self.routing.mix_base_update_write] = multiply_add(
            mix_base_update_sample,
            chorus_phase2_base,
            self.gains.mix_base_update);

        let voice28_base = multiply_add(chorus_fold2_source, voice27_leg1_input, self.gains.voice28_base);
        let voice28_leg0_sum = add_product(voice28_base, frame.voice_products[28][0]);
        let chorus_fold3_source = self.ram_a[self.routing.chorus_fold_source[3]];
        let chorus_phase3_base = self.ram_a[self.routing.chorus_phase_base[3]];
        self.ram_a[self.routing.voice28_routed_sum_write] = multiply_add(voice28_leg0_sum, frame.mix_base, self.gains.voice28_routed_sum);

        self.write_delay(self.delay_taps[53], multiply_add(chorus_input_gain, chorus_crossfeed_sample, self.gains.chorus_delay_input));

        let chorus_phase2_feedback_sample = self.ram_a[self.routing.chorus_phase_feedback_sample2];
        let chorus_phase2 = fold_phase(
            chorus_phase2_base,
            chorus_fold2_source,
            self.gains.phase_fold[2],
            PhaseFold::Positive);
        let chorus_phase2_feedback = multiply_subtract(
            chorus_phase2_feedback_sample,
            chorus_phase2,
            self.gains.chorus_phase_feedback2);
        let chorus_phase3_offset_sample = self.ram_a[self.routing.chorus_phase_offset_sample[3]];
        self.ram_a[self.routing.chorus_phase_feedback_write2] = chorus_phase2_feedback;
        let chorus_phase3_fold = fold_phase(
            chorus_phase3_base,
            chorus_fold3_source,
            self.gains.phase_fold[3],
            PhaseFold::Negative);
        let chorus_phase3 = multiply_subtract(
            chorus_phase3_offset_sample,
            chorus_phase3_fold,
            self.gains.chorus_phase[3]);
        self.ram_a[self.routing.chorus_phase_write[3]] = chorus_phase3;

        self.mix_voices(&frame.voice_products, 29, 30);
        let voice30_leg1_input = self.ram_a[self.routing.voice_read[30][1]];
        self.write_voice_pair(
            [self.ram_a[self.routing.voice_read[30][0]], voice30_leg1_input],
            frame.voice_products[30],
            self.routing.voice_write[30]);

        let output7_signal = self.ram_a[self.routing.output_signal[7]];
        self.ram_a[self.routing.output_seed_write[7]] = multiply_add(frame.mix_base, voice30_leg1_input, self.gains.output_seed[7]);

        self.pending_voice_sums[0] = add_product(self.ram_a[self.routing.voice_read[31][0]], frame.voice_products[31][0]);
        let voice31_leg1_input = self.ram_a[self.routing.voice_read[31][1]];
        self.pending_voice_sums[1] = add_product(voice31_leg1_input, frame.voice_products[31][1]);

        let chorus_taps23 = self.read_chorus_pair([chorus_phase2, chorus_phase3]);

        self.previous_chorus[1] = chorus_taps23[1];
        self.previous_mix_base = frame.mix_base;
        self.previous_chorus[0] = chorus_taps23[0];
        self.previous_ram_address = self.routing.voice_write[31][0];
        self.previous_leg1_address = self.routing.voice_write[31][1];
        self.previous_delay_high = self.delay_taps[0] & 0xf000;
        self.previous_mix_sample = voice31_leg1_input;
        self.previous_delay_read = self.delay_taps[63].wrapping_add(self.delay_counter);

        let output7_bias = self.ram_a[self.routing.output_bias[7]];
        self.mix_outputs(
            [frame.output0_bias, frame.mix_base, frame.output2_bias, frame.output3_bias, frame.output4_bias, output5_bias, output6_bias, output7_bias],
            [
                frame.output0_signal, frame.output1_signal, frame.output2_signal, frame.output3_signal, frame.output4_signal, output5_signal,
                output6_signal, output7_signal
            ])
    }

    fn mix_voices(&mut self, products: &[[u32; 2]; 32], first: usize, end: usize) {
        for voice in first..end {
            let reads = self.routing.voice_read[voice];
            let inputs = [self.ram_a[reads[0]], self.ram_a[reads[1]]];
            self.write_voice_pair(inputs, products[voice], self.routing.voice_write[voice]);
        }
    }

    /// 입력은 호출 쪽에서 두 목적지를 덮어쓰기 전에 잡아 둔 값.
    fn write_voice_pair(&mut self, inputs: [u32; 2], products: [u32; 2], destinations: [usize; 2]) {
        for i in 0..2 {
            self.ram_a[destinations[i]] = add_product(inputs[i], products[i]);
        }
    }

    fn mix_reverb_return(&self, base: u32, samples: [u32; 5], gains: [Gain; 6]) -> u32 {
        let mut sum = base;
        for i in 0..3 {
            sum = multiply_add(sum, samples[i], gains[i]);
        }
        sum = multiply_add(base, sum, gains[3]);
        for i in 3..5 {
            sum = multiply_add(sum, samples[i], gains[i + 1]);
        }
        sum
    }

    fn mix_outputs(&self, biases: [u32; 8], signals: [u32; 8]) -> Frame {
        let mut frame = Frame::default();
        let configuration = self.registers[0x0d];
        for i in 0..8 {
            let sum = multiply_add(biases[i], signals[i], self.gains.output[i]);
            frame.serial_load_words[i] = output_word(sum, configuration);
        }
        frame
    }

    fn read_chorus_tap(&self, phase: u32) -> u32 {
        let offset = ((phase >> 12) as u16) | if phase & 0x80_0000 != 0 { 0xf000 } else { 0 };
        let offset = u32::from(offset);
        interpolate(phase, self.read_delay(offset), self.read_delay(offset + 1))
    }

    fn read_chorus_pair(&self, phases: [u32; 2]) -> [u32; 2] {
        [self.read_chorus_tap(phases[0]), self.read_chorus_tap(phases[1])]
    }

    #[inline]
    fn read_dram(&self, address: impl Into<u32>) -> u32 {
        self.dram[(address.into() & u32::from(self.dram_word_mask)) as usize]
    }

    #[inline]
    fn read_delay(&self, offset: impl Into<u32>) -> u32 {
        self.read_dram(offset.into().wrapping_add(u32::from(self.delay_counter)))
    }

    #[inline]
    fn write_delay(&mut self, offset: impl Into<u32>, sample: u32) {
        let index = offset.into().wrapping_add(u32::from(self.delay_counter)) & u32::from(self.dram_word_mask);
        self.dram[index as usize] = sample;
    }
}

/// 29비트 결과를 24비트 부호 범위로 포화.
fn saturate_result(result29: u32) -> u32 {
    let word = result29 & WORD29_MASK;
    let signed = ((word << 3) as i32) >> 3;
    if signed > 0x7f_ffff {
        0x7f_ffff
    } else if signed < -0x80_0000 {
        0x80_0000
    } else {
        word & WORD24_MASK
    }
}

/// 24비트 부호 값 x 8비트 부호 계수.
fn multiply24x8(operand: u32, coefficient: u8) -> u32 {
    let operand = ((operand << 8) as i32) >> 8;
    operand.wrapping_mul(i32::from(coefficient as i8)) as u32
}

fn shift_product(product: u32) -> u32 {
    ((product as i32) >> 4) as u32
}

fn accumulate(a24: u32, formatted32: u32, carry: u32) -> u32 {
    let a = (a24 & WORD24_MASK) | if a24 & 0x80_0000 != 0 { 0x1f00_0000 } else { 0 };
    a.wrapping_add(formatted32 >> 3).wrapping_add(carry) & WORD29_MASK
}

fn accumulate_saturated(a24: u32, formatted32: u32, carry: u32) -> u32 {
    saturate_result(accumulate(a24, formatted32, carry))
}

fn align_product(product: u32, shift_four: bool) -> u32 {
    if shift_four {
        shift_product(product)
    } else {
        product
    }
}

fn add_product(addend: u32, formatted: u32) -> u32 {
    accumulate_saturated(addend, formatted, u32::from((formatted & 7) >= 4 + (formatted >> 31)))
}

fn subtract_product(addend: u32, formatted: u32) -> u32 {
    let complemented = !formatted;
    accumulate_saturated(addend, complemented, u32::from((complemented & 7) >= 3 + (complemented >> 31)))
}

fn multiply_add_raw(addend: u32, input: u32, coefficient: u8, shift_four: bool) -> u32 {
    add_product(addend, align_product(multiply24x8(input, coefficient), shift_four))
}

fn multiply_subtract_raw(addend: u32, input: u32, coefficient: u8, shift_four: bool) -> u32 {
    subtract_product(addend, align_product(multiply24x8(input, coefficient), shift_four))
}

#[inline]
fn multiply_add(addend: u32, input: u32, gain: Gain) -> u32 {
    multiply_add_raw(addend, input, gain.coefficient, gain.shift_four)
}

#[inline]
fn multiply_subtract(addend: u32, input: u32, gain: Gain) -> u32 {
    multiply_subtract_raw(addend, input, gain.coefficient, gain.shift_four)
}

fn fold_phase(base: u32, source: u32, gain: Gain, direction: PhaseFold) -> u32 {
    let product = multiply24x8(source, gain.coefficient);
    let complement = ((product & 0x8000_0000) != 0) == (direction == PhaseFold::Positive);
    let aligned = align_product(product, gain.shift_four);
    let formatted = if complement { !aligned } else { aligned };
    let threshold = 4 + (formatted >> 31) - u32::from(complement);
    accumulate_saturated(base, formatted, u32::from((formatted & 7) >= threshold))
}

fn wrap_ramp(candidate: u32, limit: u32, reset: u32, gain: Gain) -> u32 {
    let complemented = !align_product(multiply24x8(limit, gain.coefficient), gain.shift_four);
    // 포화 전 29비트 부호로 비교한다.
    let test = accumulate(candidate, complemented, u32::from((complemented & 7) >= 3 + (complemented >> 31)));
    if test & 0x1000_0000 != 0 {
        candidate
    } else {
        reset
    }
}

fn process_delay_section(input: u32, delayed: u32, input_gain: Gain, feedback_gain: Gain) -> DelaySection {
    let internal = multiply_add(input, delayed, input_gain);
    DelaySection { internal, output: multiply_add(delayed, internal, feedback_gain) }
}

fn interpolate(phase: u32, first: u32, adjacent: u32) -> u32 {
    let fraction = (((phase >> 5) & 0x7f) | ((phase >> 16) & 0x80)) as u8;
    // 원본의 반올림·포화 두 번을 그대로 유지(음수 비율 포함).
    let first = multiply_subtract_raw(first, first, fraction, true);
    multiply_add_raw(first, adjacent, fraction, true)
}

fn output_word(feedback: u32, configuration: u8) -> i32 {
    // D6 은 직렬 최상위 비트만 비운다(보드 출력 음소거는 process_frame 이 따로 함).
    let word = (feedback >> 8) & if configuration & 0x40 != 0 { 0xffff } else { 0x7fff };
    i32::from(word as u16 as i16)
}


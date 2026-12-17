// made in Kim.T.W. 수정일 : 2026-11-28
//! LA32 칩 — `LA32Ramp.cpp`, `LA32WaveGenerator.cpp` (정수 방식 `LA32IntPartialPair`).
//!
//! 부호 없는 32비트 계산은 C 와 같이 돌아 감기게(wrapping) 한다. 실수 방식(`LA32FloatWaveGenerator`)은 옮기지 않았다
//! (X86MSX 는 `RendererType_BIT16S` 만 쓴다).

use super::tables::{T_EXP9, T_LOGSIN9};

const TARGET_SHIFTS: u32 = 18;
const MAX_CURRENT: u32 = 0xFF << TARGET_SHIFTS;
const INTERRUPT_TIME: i32 = 7;

/// 진폭·차단 주파수 램프 (`LA32Ramp`)
#[derive(Clone, Copy)]
pub struct Ramp {
    pub current: u32,
    large_target: u32,
    large_increment: u32,
    descending: bool,
    interrupt_countdown: i32,
    interrupt_raised: bool,
}

impl Ramp {
    pub const fn new() -> Self {
        Ramp { current: 0, large_target: 0, large_increment: 0, descending: false, interrupt_countdown: 0, interrupt_raised: false }
    }

    pub fn start_ramp(&mut self, target: u8, increment: u8) {
        if increment == 0 {
            self.large_increment = 0;
        } else {
            let exp_arg = u32::from(increment & 0x7F);
            let mut li = 8191 - u32::from(T_EXP9[(!(exp_arg << 6) & 511) as usize]);
            li <<= exp_arg >> 3;
            li += 64;
            li >>= 9;
            self.large_increment = li;
        }
        self.descending = (increment & 0x80) != 0;
        if self.descending {
            self.large_increment += 1;
        }
        self.large_target = u32::from(target) << TARGET_SHIFTS;
        self.interrupt_countdown = 0;
        self.interrupt_raised = false;
    }

    pub fn next_value(&mut self) -> u32 {
        if self.interrupt_countdown > 0 {
            self.interrupt_countdown -= 1;
            if self.interrupt_countdown == 0 {
                self.interrupt_raised = true;
            }
        } else if self.large_increment != 0 {
            if self.descending {
                if self.large_increment > self.current {
                    self.current = self.large_target;
                    self.interrupt_countdown = INTERRUPT_TIME;
                } else {
                    self.current -= self.large_increment;
                    if self.current <= self.large_target {
                        self.current = self.large_target;
                        self.interrupt_countdown = INTERRUPT_TIME;
                    }
                }
            } else if MAX_CURRENT.wrapping_sub(self.current) < self.large_increment {
                self.current = self.large_target;
                self.interrupt_countdown = INTERRUPT_TIME;
            } else {
                self.current += self.large_increment;
                if self.current >= self.large_target {
                    self.current = self.large_target;
                    self.interrupt_countdown = INTERRUPT_TIME;
                }
            }
        }
        self.current
    }

    pub fn check_interrupt(&mut self) -> bool {
        let was = self.interrupt_raised;
        self.interrupt_raised = false;
        was
    }

    pub fn reset(&mut self) {
        self.current = 0;
        self.large_target = 0;
        self.large_increment = 0;
        self.descending = false;
        self.interrupt_countdown = 0;
        self.interrupt_raised = false;
    }

    pub fn is_below_current(&self, target: u8) -> bool {
        (u32::from(target) << TARGET_SHIFTS) < self.current
    }
}

impl Default for Ramp {
    fn default() -> Self {
        Self::new()
    }
}

const SINE_SEGMENT_RELATIVE_LENGTH: u32 = 1 << 18;
const MIDDLE_CUTOFF_VALUE: u32 = 128 << 18;
const RESONANCE_DECAY_THRESHOLD_CUTOFF_VALUE: u32 = 144 << 18;
const MAX_CUTOFF_VALUE: u32 = 240 << 18;

/// 로그 표본 (`LogSample`): 부호는 `negative`
#[derive(Clone, Copy)]
pub struct LogSample {
    pub log_value: u16,
    pub negative: bool,
}

const SILENCE: LogSample = LogSample { log_value: 65535, negative: false };

#[inline]
fn interpolate_exp(fract: u16) -> u16 {
    let exp_tab_index = usize::from(fract >> 3);
    let extra_bits = u32::from(!fract & 7);
    let entry2 = 8191 - u32::from(T_EXP9[exp_tab_index]);
    let entry1 = if exp_tab_index == 0 { 8191 } else { 8191 - u32::from(T_EXP9[exp_tab_index - 1]) };
    (entry2 + (((entry1.wrapping_sub(entry2)).wrapping_mul(extra_bits)) >> 3)) as u16
}

#[inline]
fn unlog(ls: LogSample) -> i16 {
    let int_log_value = u32::from(ls.log_value >> 12);
    let frac_log_value = ls.log_value & 4095;
    let sample = (u32::from(interpolate_exp(frac_log_value)) >> int_log_value) as i16;
    if !ls.negative {
        sample
    } else {
        sample.wrapping_neg()
    }
}

#[inline]
fn add_log_samples(a: &mut LogSample, b: LogSample) {
    let v = u32::from(a.log_value) + u32::from(b.log_value);
    a.log_value = if v < 65536 { v as u16 } else { 65535 };
    a.negative = a.negative != b.negative;
}

const RES_AMP_DECAY_FACTORS: [u8; 8] = [31, 16, 12, 8, 5, 3, 2, 1];

// phase
const POSITIVE_RISING_SINE_SEGMENT: u8 = 0;
const POSITIVE_LINEAR_SEGMENT: u8 = 1;
const POSITIVE_FALLING_SINE_SEGMENT: u8 = 2;
const NEGATIVE_FALLING_SINE_SEGMENT: u8 = 3;
const NEGATIVE_LINEAR_SEGMENT: u8 = 4;
const NEGATIVE_RISING_SINE_SEGMENT: u8 = 5;
// resonance phase
const POSITIVE_FALLING_RESONANCE_SINE_SEGMENT: u8 = 1;
const NEGATIVE_FALLING_RESONANCE_SINE_SEGMENT: u8 = 2;
const NEGATIVE_RISING_RESONANCE_SINE_SEGMENT: u8 = 3;

/// 파형 발생기 하나 (`LA32WaveGenerator`)
#[derive(Clone, Copy)]
pub struct WaveGen {
    active: bool,
    sawtooth_waveform: bool,
    amp: u32,
    pitch: u16,
    resonance: u8,
    pulse_width: u8,
    cutoff_val: u32,
    /// PCM 파형이면 `Some(PCM 표 안의 시작 위치)` (C 의 `pcmWaveAddress` 포인터)
    pcm_wave_address: Option<usize>,
    pcm_wave_length: u32,
    pcm_wave_looped: bool,
    pcm_wave_interpolated: bool,
    pub wave_position: u32,
    square_wave_position: u32,
    resonance_sine_position: u32,
    resonance_amp_subtraction: u32,
    res_amp_decay_factor: u32,
    pcm_interpolation_factor: u32,
    phase: u8,
    resonance_phase: u8,
    square_log_sample: LogSample,
    resonance_log_sample: LogSample,
    first_pcm_log_sample: LogSample,
    second_pcm_log_sample: LogSample,
}

impl WaveGen {
    pub const fn new() -> Self {
        WaveGen {
            active: false,
            sawtooth_waveform: false,
            amp: 0,
            pitch: 0,
            resonance: 0,
            pulse_width: 0,
            cutoff_val: 0,
            pcm_wave_address: None,
            pcm_wave_length: 0,
            pcm_wave_looped: false,
            pcm_wave_interpolated: false,
            wave_position: 0,
            square_wave_position: 0,
            resonance_sine_position: 0,
            resonance_amp_subtraction: 0,
            res_amp_decay_factor: 0,
            pcm_interpolation_factor: 0,
            phase: 0,
            resonance_phase: 0,
            square_log_sample: SILENCE,
            resonance_log_sample: SILENCE,
            first_pcm_log_sample: SILENCE,
            second_pcm_log_sample: SILENCE,
        }
    }

    fn get_sample_step(&self) -> u32 {
        let mut s = u32::from(interpolate_exp(!self.pitch & 4095));
        s <<= self.pitch >> 12;
        s >>= 8;
        s &= !1;
        s
    }

    fn get_resonance_wave_length_factor(effective_cutoff_value: u32) -> u32 {
        let mut f = u32::from(interpolate_exp((!effective_cutoff_value & 4095) as u16));
        f <<= effective_cutoff_value >> 12;
        f
    }

    fn get_high_linear_length(&self, effective_cutoff_value: u32) -> u32 {
        let mut effective_pulse_width_value = 0u32;
        if self.pulse_width > 128 {
            effective_pulse_width_value = u32::from(self.pulse_width - 128) << 6;
        }
        let mut high_linear_length = 0u32;
        if effective_pulse_width_value < effective_cutoff_value {
            let exp_arg = effective_cutoff_value - effective_pulse_width_value;
            high_linear_length = u32::from(interpolate_exp((!exp_arg & 4095) as u16));
            high_linear_length <<= 7 + (exp_arg >> 12);
            high_linear_length = high_linear_length.wrapping_sub(2 * SINE_SEGMENT_RELATIVE_LENGTH);
        }
        high_linear_length
    }

    fn compute_positions(&mut self, high_linear_length: u32, low_linear_length: u32, resonance_wave_length_factor: u32) {
        let p = (self.wave_position >> 8).wrapping_mul(resonance_wave_length_factor >> 4);
        self.square_wave_position = p;
        self.resonance_sine_position = p;
        if self.square_wave_position < SINE_SEGMENT_RELATIVE_LENGTH {
            self.phase = POSITIVE_RISING_SINE_SEGMENT;
            return;
        }
        self.square_wave_position -= SINE_SEGMENT_RELATIVE_LENGTH;
        if self.square_wave_position < high_linear_length {
            self.phase = POSITIVE_LINEAR_SEGMENT;
            return;
        }
        self.square_wave_position -= high_linear_length;
        if self.square_wave_position < SINE_SEGMENT_RELATIVE_LENGTH {
            self.phase = POSITIVE_FALLING_SINE_SEGMENT;
            return;
        }
        self.square_wave_position -= SINE_SEGMENT_RELATIVE_LENGTH;
        self.resonance_sine_position = self.square_wave_position;
        if self.square_wave_position < SINE_SEGMENT_RELATIVE_LENGTH {
            self.phase = NEGATIVE_FALLING_SINE_SEGMENT;
            return;
        }
        self.square_wave_position -= SINE_SEGMENT_RELATIVE_LENGTH;
        if self.square_wave_position < low_linear_length {
            self.phase = NEGATIVE_LINEAR_SEGMENT;
            return;
        }
        self.square_wave_position -= low_linear_length;
        self.phase = NEGATIVE_RISING_SINE_SEGMENT;
    }

    fn advance_position(&mut self) {
        self.wave_position = self.wave_position.wrapping_add(self.get_sample_step());
        self.wave_position %= 4 * SINE_SEGMENT_RELATIVE_LENGTH;
        let effective_cutoff_value =
            if self.cutoff_val > MIDDLE_CUTOFF_VALUE { (self.cutoff_val - MIDDLE_CUTOFF_VALUE) >> 10 } else { 0 };
        let resonance_wave_length_factor = Self::get_resonance_wave_length_factor(effective_cutoff_value);
        let high_linear_length = self.get_high_linear_length(effective_cutoff_value);
        let low_linear_length = (resonance_wave_length_factor << 8)
            .wrapping_sub(4 * SINE_SEGMENT_RELATIVE_LENGTH)
            .wrapping_sub(high_linear_length);
        self.compute_positions(high_linear_length, low_linear_length, resonance_wave_length_factor);
        self.resonance_phase =
            (((self.resonance_sine_position >> 18) + if self.phase > POSITIVE_FALLING_SINE_SEGMENT { 2 } else { 0 }) & 3) as u8;
    }

    fn generate_next_square_wave_log_sample(&mut self) {
        let mut v: u32 = match self.phase {
            POSITIVE_RISING_SINE_SEGMENT | NEGATIVE_FALLING_SINE_SEGMENT => u32::from(T_LOGSIN9[((self.square_wave_position >> 9) & 511) as usize]),
            POSITIVE_FALLING_SINE_SEGMENT | NEGATIVE_RISING_SINE_SEGMENT => u32::from(T_LOGSIN9[(!(self.square_wave_position >> 9) & 511) as usize]),
            _ => 0,
        };
        v <<= 2;
        v = v.wrapping_add(self.amp >> 10);
        if self.cutoff_val < MIDDLE_CUTOFF_VALUE {
            v = v.wrapping_add((MIDDLE_CUTOFF_VALUE - self.cutoff_val) >> 9);
        }
        self.square_log_sample.log_value = if v < 65536 { v as u16 } else { 65535 };
        self.square_log_sample.negative = self.phase >= NEGATIVE_FALLING_SINE_SEGMENT;
    }

    fn generate_next_resonance_wave_log_sample(&mut self) {
        let mut v: u32 = if self.resonance_phase == POSITIVE_FALLING_RESONANCE_SINE_SEGMENT || self.resonance_phase == NEGATIVE_RISING_RESONANCE_SINE_SEGMENT {
            u32::from(T_LOGSIN9[(!(self.resonance_sine_position >> 9) & 511) as usize])
        } else {
            u32::from(T_LOGSIN9[((self.resonance_sine_position >> 9) & 511) as usize])
        };
        v <<= 2;
        v = v.wrapping_add(self.amp >> 10);
        let decay_factor = if self.phase < NEGATIVE_FALLING_SINE_SEGMENT { self.res_amp_decay_factor } else { self.res_amp_decay_factor + 1 };
        v = v.wrapping_add(self.resonance_amp_subtraction.wrapping_add(((self.resonance_sine_position >> 4).wrapping_mul(decay_factor)) >> 8));
        if self.phase == POSITIVE_RISING_SINE_SEGMENT || self.phase == NEGATIVE_FALLING_SINE_SEGMENT {
            v = v.wrapping_add(u32::from(T_LOGSIN9[((self.square_wave_position >> 9) & 511) as usize]) << 2);
        } else if self.phase == POSITIVE_FALLING_SINE_SEGMENT || self.phase == NEGATIVE_RISING_SINE_SEGMENT {
            v = v.wrapping_add(u32::from(T_LOGSIN9[(!(self.square_wave_position >> 9) & 511) as usize]) << 3);
        }
        if self.cutoff_val < MIDDLE_CUTOFF_VALUE {
            v = v.wrapping_add(31743 + ((MIDDLE_CUTOFF_VALUE - self.cutoff_val) >> 9));
        } else if self.cutoff_val < RESONANCE_DECAY_THRESHOLD_CUTOFF_VALUE {
            let sine_ix = ((self.cutoff_val - MIDDLE_CUTOFF_VALUE) >> 13) as usize;
            v = v.wrapping_add(u32::from(T_LOGSIN9[sine_ix]) << 2);
        }
        v = v.wrapping_sub(1 << 12);
        self.resonance_log_sample.log_value = if v < 65536 { v as u16 } else { 65535 };
        self.resonance_log_sample.negative = self.resonance_phase >= NEGATIVE_FALLING_RESONANCE_SINE_SEGMENT;
    }

    fn generate_next_sawtooth_cosine_log_sample(&self) -> LogSample {
        let sawtooth_cosine_position = self.wave_position.wrapping_add(1 << 18);
        let lv = if (sawtooth_cosine_position & (1 << 18)) > 0 {
            T_LOGSIN9[(!(sawtooth_cosine_position >> 9) & 511) as usize]
        } else {
            T_LOGSIN9[((sawtooth_cosine_position >> 9) & 511) as usize]
        };
        LogSample { log_value: lv << 2, negative: (sawtooth_cosine_position & (1 << 19)) != 0 }
    }

    fn pcm_sample_to_log_sample(&self, pcm_sample: i16) -> LogSample {
        let mut v: u32 = (32787 - (i32::from(pcm_sample) & 32767)) as u32;
        v <<= 1;
        v = v.wrapping_add(self.amp >> 10);
        LogSample { log_value: if v < 65536 { v as u16 } else { 65535 }, negative: pcm_sample < 0 }
    }

    fn generate_next_pcm_wave_log_samples(&mut self, pcm: &[i16]) {
        let base = self.pcm_wave_address.unwrap_or(0);
        self.pcm_interpolation_factor = (self.wave_position & 255) >> 1;
        let mut pcm_wave_table_ix = self.wave_position >> 8;
        self.first_pcm_log_sample = self.pcm_sample_to_log_sample(pcm[base + pcm_wave_table_ix as usize]);
        if self.pcm_wave_interpolated {
            pcm_wave_table_ix += 1;
            if pcm_wave_table_ix < self.pcm_wave_length {
                self.second_pcm_log_sample = self.pcm_sample_to_log_sample(pcm[base + pcm_wave_table_ix as usize]);
            } else if self.pcm_wave_looped {
                pcm_wave_table_ix -= self.pcm_wave_length;
                self.second_pcm_log_sample = self.pcm_sample_to_log_sample(pcm[base + pcm_wave_table_ix as usize]);
            } else {
                self.second_pcm_log_sample = SILENCE;
            }
        } else {
            self.second_pcm_log_sample = SILENCE;
        }
        let mut pcm_sample_step = u32::from(interpolate_exp(!self.pitch & 4095));
        pcm_sample_step <<= self.pitch >> 12;
        pcm_sample_step >>= 9;
        self.wave_position = self.wave_position.wrapping_add(pcm_sample_step);
        if self.wave_position >= (self.pcm_wave_length << 8) {
            if self.pcm_wave_looped {
                self.wave_position -= self.pcm_wave_length << 8;
            } else {
                self.deactivate();
            }
        }
    }

    pub fn init_synth(&mut self, sawtooth_waveform: bool, pulse_width: u8, resonance: u8) {
        self.sawtooth_waveform = sawtooth_waveform;
        self.pulse_width = pulse_width;
        self.resonance = resonance;
        self.wave_position = 0;
        self.square_wave_position = 0;
        self.phase = POSITIVE_RISING_SINE_SEGMENT;
        self.resonance_sine_position = 0;
        self.resonance_phase = 0;
        self.resonance_amp_subtraction = (32 - u32::from(resonance)) << 10;
        self.res_amp_decay_factor = u32::from(RES_AMP_DECAY_FACTORS[usize::from(resonance >> 2)]) << 2;
        self.pcm_wave_address = None;
        self.active = true;
    }

    pub fn init_pcm(&mut self, address: usize, length: u32, looped: bool, interpolated: bool) {
        self.pcm_wave_address = Some(address);
        self.pcm_wave_length = length;
        self.pcm_wave_looped = looped;
        self.pcm_wave_interpolated = interpolated;
        self.wave_position = 0;
        self.active = true;
    }

    pub fn generate_next_sample(&mut self, pcm: &[i16], amp: u32, pitch: u16, cutoff: u32) {
        if !self.active {
            return;
        }
        self.amp = amp;
        self.pitch = pitch;
        if self.is_pcm_wave() {
            self.generate_next_pcm_wave_log_samples(pcm);
            return;
        }
        self.cutoff_val = if cutoff > MAX_CUTOFF_VALUE { MAX_CUTOFF_VALUE } else { cutoff };
        self.generate_next_square_wave_log_sample();
        self.generate_next_resonance_wave_log_sample();
        if self.sawtooth_waveform {
            let cosine = self.generate_next_sawtooth_cosine_log_sample();
            add_log_samples(&mut self.square_log_sample, cosine);
            add_log_samples(&mut self.resonance_log_sample, cosine);
        }
        self.advance_position();
    }

    fn get_output_log_sample(&self, first: bool) -> LogSample {
        if !self.is_active() {
            return SILENCE;
        }
        if self.is_pcm_wave() {
            return if first { self.first_pcm_log_sample } else { self.second_pcm_log_sample };
        }
        if first {
            self.square_log_sample
        } else {
            self.resonance_log_sample
        }
    }

    pub fn deactivate(&mut self) {
        self.active = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_pcm_wave(&self) -> bool {
        self.pcm_wave_address.is_some()
    }

    fn pcm_interpolation_factor(&self) -> u32 {
        self.pcm_interpolation_factor
    }
}

impl Default for WaveGen {
    fn default() -> Self {
        Self::new()
    }
}

/// 한 쌍 (`LA32IntPartialPair`): 주(MASTER)·종(SLAVE) 파형 발생기, 링 변조·혼합 표지
#[derive(Clone, Copy)]
pub struct PartialPair {
    pub master: WaveGen,
    pub slave: WaveGen,
    ring_modulated: bool,
    mixed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PairType {
    Master,
    Slave,
}

fn unlog_and_mix_wg_output(wg: &WaveGen) -> i16 {
    if !wg.is_active() {
        return 0;
    }
    let first_sample = unlog(wg.get_output_log_sample(true));
    let second_sample = unlog(wg.get_output_log_sample(false));
    if wg.is_pcm_wave() {
        return (i32::from(first_sample) + (((i32::from(second_sample) - i32::from(first_sample)) * wg.pcm_interpolation_factor() as i32) >> 7)) as i16;
    }
    (i32::from(first_sample) + i32::from(second_sample)) as i16
}

#[inline]
fn produce_distorted_sample(sample: i16) -> i16 {
    if (sample & 0x2000) == 0 {
        sample & 0x1fff
    } else {
        sample | !0x1fff
    }
}

impl PartialPair {
    pub const fn new() -> Self {
        PartialPair { master: WaveGen::new(), slave: WaveGen::new(), ring_modulated: false, mixed: false }
    }

    pub fn init(&mut self, ring_modulated: bool, mixed: bool) {
        self.ring_modulated = ring_modulated;
        self.mixed = mixed;
    }

    pub fn init_synth(&mut self, which: PairType, sawtooth_waveform: bool, pulse_width: u8, resonance: u8) {
        match which {
            PairType::Master => self.master.init_synth(sawtooth_waveform, pulse_width, resonance),
            PairType::Slave => self.slave.init_synth(sawtooth_waveform, pulse_width, resonance),
        }
    }

    pub fn init_pcm(&mut self, which: PairType, address: usize, length: u32, looped: bool) {
        match which {
            PairType::Master => self.master.init_pcm(address, length, looped, true),
            PairType::Slave => {
                let interpolated = !self.ring_modulated;
                self.slave.init_pcm(address, length, looped, interpolated)
            }
        }
    }

    pub fn generate_next_sample(&mut self, pcm: &[i16], which: PairType, amp: u32, pitch: u16, cutoff: u32) {
        match which {
            PairType::Master => self.master.generate_next_sample(pcm, amp, pitch, cutoff),
            PairType::Slave => self.slave.generate_next_sample(pcm, amp, pitch, cutoff),
        }
    }

    pub fn next_out_sample(&self) -> i16 {
        if !self.ring_modulated {
            return (i32::from(unlog_and_mix_wg_output(&self.master)) + i32::from(unlog_and_mix_wg_output(&self.slave))) as i16;
        }
        let master_sample = unlog_and_mix_wg_output(&self.master);
        let slave_sample = if self.slave.is_pcm_wave() {
            unlog(self.slave.get_output_log_sample(true))
        } else {
            unlog_and_mix_wg_output(&self.slave)
        };
        let ring_modulated_sample =
            ((i32::from(produce_distorted_sample(master_sample)) * i32::from(produce_distorted_sample(slave_sample))) >> 13) as i16;
        if self.mixed {
            (i32::from(master_sample) + i32::from(ring_modulated_sample)) as i16
        } else {
            ring_modulated_sample
        }
    }

    pub fn deactivate(&mut self, which: PairType) {
        match which {
            PairType::Master => self.master.deactivate(),
            PairType::Slave => self.slave.deactivate(),
        }
    }

    pub fn is_active(&self, which: PairType) -> bool {
        match which {
            PairType::Master => self.master.is_active(),
            PairType::Slave => self.slave.is_active(),
        }
    }
}

impl Default for PartialPair {
    fn default() -> Self {
        Self::new()
    }
}

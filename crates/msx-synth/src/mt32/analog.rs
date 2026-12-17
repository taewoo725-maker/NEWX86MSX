// made in Kim.T.W. 수정일 : 2026-12-07
//! 아날로그 출력단 모의 (`Analog.cpp`, 정수 표본 `AnalogImpl<IntSampleEx>`).
//!
//! DAC 출력(32 kHz)에 건조 신호·리버브 젖은 신호를 이득과 함께 섞고, 방식에 따라 저역 통과 필터(LPF)로 48 kHz(ACCURATE),
//! 96 kHz(OVERSAMPLED), 32 kHz(COARSE·DIGITAL_ONLY)로 내보낸다. ACCURATE·OVERSAMPLED 의 필터는 단정밀도 실수(f32)로 계산한다
//! (C 와 같은 연산 순서, 곱셈-덧셈 융합 없음). 실수 표본 렌더러용 `AnalogImpl<FloatSample>` 은 옮기지 않았다.

use super::reverb::clip_sample_ex;

pub const ANALOG_DIGITAL_ONLY: u8 = 0;
pub const ANALOG_COARSE: u8 = 1;
pub const ANALOG_ACCURATE: u8 = 2;
pub const ANALOG_OVERSAMPLED: u8 = 3;

const COARSE_LPF_INT_FRACTION_BITS: u32 = 14;
const COARSE_LPF_INT_TAPS_MT32: [i32; 9] = [20848, -3609, -2589, 2943, -1827, 887, -385, 180, -114];
const COARSE_LPF_INT_TAPS_CM32L: [i32; 9] = [21965, -6608, 590, 1084, -1142, 812, -510, 314, -204];

static ACCURATE_LPF_TAPS_MT32: [f32; 49] = [
    0.003429281, 0.025929869, 0.096587777, 0.228884848, 0.372413431, 0.412386503, 0.263980018,
    -0.014504962, -0.237394528, -0.257043496, -0.103436603, 0.063996095, 0.124562333, 0.083703206,
    0.013921662, -0.033475018, -0.046239712, -0.029310921, 0.00126585, 0.021060961, 0.017925605,
    0.003559874, -0.005105248, -0.005647917, -0.004157918, -0.002065664, 0.00158747, 0.003762585,
    0.001867137, -0.001090028, -0.001433979, -0.00022367, 4.34308E-05, -0.000247827, 0.000157087,
    0.000605823, 0.000197317, -0.000370511, -0.000261202, 9.96069E-05, 9.85073E-05, -5.28754E-05,
    -1.00912E-05, 7.69943E-05, 2.03162E-05, -5.67967E-05, -3.30637E-05, 1.61958E-05, 1.73041E-05,
];
static ACCURATE_LPF_TAPS_CM32L: [f32; 49] = [
    0.003917452, 0.030693861, 0.116424199, 0.275101674, 0.43217361, 0.431247894, 0.183255659,
    -0.174955671, -0.354240244, -0.212401714, 0.072259178, 0.204655344, 0.108336211, -0.039099027,
    -0.075138174, -0.026261906, 0.00582663, 0.003052193, 0.00613657, 0.017017951, 0.008732535,
    -0.011027427, -0.012933664, 0.001158097, 0.006765958, 0.00046778, -0.002191106, 0.001561017,
    0.001842871, -0.001996876, -0.002315836, 0.000980965, 0.001817454, -0.000243272, -0.000972848,
    0.000149941, 0.000498886, -0.000204436, -0.000347415, 0.000142386, 0.000249137, -4.32946E-05,
    -0.000131231, 3.88575E-07, 4.48813E-05, -1.31906E-06, -1.03499E-05, 7.71971E-06, 2.86721E-06,
];

const CM32L_REVERB_TO_LA32_ANALOG_OUTPUT_GAIN_FACTOR: f32 = 0.68;
const OUTPUT_GAIN_FRACTION_BITS: u32 = 8;
const OUTPUT_GAIN_MULTIPLIER: f32 = (1u32 << OUTPUT_GAIN_FRACTION_BITS) as f32;

const COARSE_LPF_DELAY_LINE_LENGTH: usize = 8;
const ACCURATE_LPF_DELAY_LINE_LENGTH: usize = 16;
const ACCURATE_LPF_NUMBER_OF_PHASES: u32 = 3;
const ACCURATE_LPF_PHASE_INCREMENT_REGULAR: u32 = 2;
const ACCURATE_LPF_PHASE_INCREMENT_OVERSAMPLED: u32 = 1;
const ACCURATE_LPF_DELTAS_REGULAR: [[u32; 3]; 3] = [[0, 0, 0], [1, 1, 0], [1, 2, 1]];
const ACCURATE_LPF_DELTAS_OVERSAMPLED: [[u32; 3]; 3] = [[0, 0, 0], [1, 0, 0], [1, 0, 1]];

/// 저역 통과 필터 하나(왼쪽 또는 오른쪽 채널)
struct Lpf {
    mode: u8,
    old_mt32: bool,
    // COARSE
    coarse_ring: [i32; COARSE_LPF_DELAY_LINE_LENGTH],
    // ACCURATE / OVERSAMPLED
    accurate_ring: [f32; ACCURATE_LPF_DELAY_LINE_LENGTH],
    ring_position: usize,
    phase: u32,
    phase_increment: u32,
}

impl Lpf {
    const fn new(mode: u8, old_mt32: bool) -> Self {
        Lpf {
            mode,
            old_mt32,
            coarse_ring: [0; COARSE_LPF_DELAY_LINE_LENGTH],
            accurate_ring: [0.0; ACCURATE_LPF_DELAY_LINE_LENGTH],
            ring_position: 0,
            phase: 0,
            phase_increment: if mode == ANALOG_OVERSAMPLED { ACCURATE_LPF_PHASE_INCREMENT_OVERSAMPLED } else { ACCURATE_LPF_PHASE_INCREMENT_REGULAR },
        }
    }

    fn accurate(&self) -> bool {
        self.mode == ANALOG_ACCURATE || self.mode == ANALOG_OVERSAMPLED
    }

    fn process_float(&mut self, in_sample: f32) -> f32 {
        const DELAY_LINE_MASK: usize = ACCURATE_LPF_DELAY_LINE_LENGTH - 1;
        let taps: &[f32; 49] = if self.old_mt32 { &ACCURATE_LPF_TAPS_MT32 } else { &ACCURATE_LPF_TAPS_CM32L };
        let mut sample: f32 =
            if self.phase == 0 { taps[ACCURATE_LPF_DELAY_LINE_LENGTH * ACCURATE_LPF_NUMBER_OF_PHASES as usize] * self.accurate_ring[self.ring_position] } else { 0.0 };
        if !self.has_next_sample() {
            self.accurate_ring[self.ring_position] = in_sample;
        }
        let mut tap_ix = self.phase as usize;
        for delay_sample_ix in 0..ACCURATE_LPF_DELAY_LINE_LENGTH {
            sample += taps[tap_ix] * self.accurate_ring[(delay_sample_ix + self.ring_position) & DELAY_LINE_MASK];
            tap_ix += ACCURATE_LPF_NUMBER_OF_PHASES as usize;
        }
        self.phase += self.phase_increment;
        if ACCURATE_LPF_NUMBER_OF_PHASES <= self.phase {
            self.phase -= ACCURATE_LPF_NUMBER_OF_PHASES;
            self.ring_position = self.ring_position.wrapping_sub(1) & DELAY_LINE_MASK;
        }
        ACCURATE_LPF_NUMBER_OF_PHASES as f32 * sample
    }

    fn process(&mut self, in_sample: i32) -> i32 {
        match self.mode {
            ANALOG_COARSE => {
                const DELAY_LINE_MASK: usize = COARSE_LPF_DELAY_LINE_LENGTH - 1;
                let taps: &[i32; 9] = if self.old_mt32 { &COARSE_LPF_INT_TAPS_MT32 } else { &COARSE_LPF_INT_TAPS_CM32L };
                let mut sample = taps[COARSE_LPF_DELAY_LINE_LENGTH].wrapping_mul(self.coarse_ring[self.ring_position]);
                self.coarse_ring[self.ring_position] = i32::from(clip_sample_ex(in_sample));
                for i in 0..COARSE_LPF_DELAY_LINE_LENGTH {
                    sample = sample.wrapping_add(taps[i].wrapping_mul(self.coarse_ring[(i + self.ring_position) & DELAY_LINE_MASK]));
                }
                self.ring_position = self.ring_position.wrapping_sub(1) & DELAY_LINE_MASK;
                sample >> COARSE_LPF_INT_FRACTION_BITS
            }
            ANALOG_ACCURATE | ANALOG_OVERSAMPLED => self.process_float(in_sample as f32) as i32,
            _ => in_sample,
        }
    }

    fn has_next_sample(&self) -> bool {
        self.accurate() && self.phase_increment <= self.phase
    }

    fn estimate_in_sample_count(&self, out_samples: u32) -> u32 {
        if !self.accurate() {
            return out_samples;
        }
        let cycle_count = out_samples / ACCURATE_LPF_NUMBER_OF_PHASES;
        let remainder = out_samples - cycle_count * ACCURATE_LPF_NUMBER_OF_PHASES;
        let deltas = if self.mode == ANALOG_OVERSAMPLED { &ACCURATE_LPF_DELTAS_OVERSAMPLED } else { &ACCURATE_LPF_DELTAS_REGULAR };
        cycle_count * self.phase_increment + deltas[remainder as usize][self.phase as usize]
    }

    fn add_position_increment(&mut self, position_increment: u32) {
        if self.accurate() {
            self.phase = (self.phase + position_increment * self.phase_increment) % ACCURATE_LPF_NUMBER_OF_PHASES;
        }
    }
}

fn get_int_output_gain(output_gain: f32) -> i32 {
    (if OUTPUT_GAIN_MULTIPLIER < output_gain { OUTPUT_GAIN_MULTIPLIER } else { output_gain } * OUTPUT_GAIN_MULTIPLIER) as i32
}

/// 아날로그 출력단 (`AnalogImpl<IntSampleEx>`)
pub struct Analog {
    left: Lpf,
    right: Lpf,
    synth_gain: i32,
    reverb_gain: i32,
}

impl Analog {
    pub const fn new() -> Self {
        Analog { left: Lpf::new(ANALOG_ACCURATE, false), right: Lpf::new(ANALOG_ACCURATE, false), synth_gain: 0, reverb_gain: 0 }
    }

    /// `Analog::createAnalog(mode, oldMT32AnalogLPF)`
    pub fn create(&mut self, mode: u8, old_mt32_analog_lpf: bool) {
        self.left = Lpf::new(mode, old_mt32_analog_lpf);
        self.right = Lpf::new(mode, old_mt32_analog_lpf);
        self.synth_gain = 0;
        self.reverb_gain = 0;
    }

    pub fn dac_streams_length(&self, output_length: u32) -> u32 {
        self.left.estimate_in_sample_count(output_length)
    }

    pub fn set_synth_output_gain(&mut self, synth_gain: f32) {
        self.synth_gain = get_int_output_gain(synth_gain);
    }

    pub fn set_reverb_output_gain(&mut self, reverb_gain: f32, mt32_reverb_compatibility_mode: bool) {
        let actual = if mt32_reverb_compatibility_mode { reverb_gain } else { reverb_gain * CM32L_REVERB_TO_LA32_ANALOG_OUTPUT_GAIN_FACTOR };
        self.reverb_gain = get_int_output_gain(actual);
    }

    /// 출력 `out_length` 표본(스테레오 짝)을 만들지 않고 필터 위상만 앞으로 보낸다 (`process(NULL, ...)`)
    pub fn skip(&mut self, out_length: u32) {
        self.left.add_position_increment(out_length);
        self.right.add_position_increment(out_length);
    }

    /// `process()`: DAC 열 여섯 개에서 `out_length` 개의 스테레오 표본을 `out_stream` 에 쓴다.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        out_stream: &mut [i16],
        non_reverb_left: &[i16],
        non_reverb_right: &[i16],
        reverb_dry_left: &[i16],
        reverb_dry_right: &[i16],
        reverb_wet_left: &[i16],
        reverb_wet_right: &[i16],
        out_length: usize,
    ) {
        let mut ni = 0usize;
        for o in 0..out_length {
            let out_sample_l;
            let out_sample_r;
            if self.left.has_next_sample() {
                out_sample_l = self.left.process(0);
                out_sample_r = self.right.process(0);
            } else {
                let in_sample_l = (i32::from(non_reverb_left[ni]) + i32::from(reverb_dry_left[ni]))
                    .wrapping_mul(self.synth_gain)
                    .wrapping_add(i32::from(reverb_wet_left[ni]).wrapping_mul(self.reverb_gain));
                let in_sample_r = (i32::from(non_reverb_right[ni]) + i32::from(reverb_dry_right[ni]))
                    .wrapping_mul(self.synth_gain)
                    .wrapping_add(i32::from(reverb_wet_right[ni]).wrapping_mul(self.reverb_gain));
                ni += 1;
                out_sample_l = self.left.process(in_sample_l >> OUTPUT_GAIN_FRACTION_BITS);
                out_sample_r = self.right.process(in_sample_r >> OUTPUT_GAIN_FRACTION_BITS);
            }
            out_stream[2 * o] = clip_sample_ex(out_sample_l);
            out_stream[2 * o + 1] = clip_sample_ex(out_sample_r);
        }
    }
}

impl Default for Analog {
    fn default() -> Self {
        Self::new()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! XP 목소리 엔진과 호스트 창구가 같이 쓰는 상수·표·고정소수점 도우미.
//!
//! 원본: gearmulator `ronaldo/custom_chips/xp/xp_voice_common.h` (GPL-3.0).
//! 모든 계산은 원본과 같은 정수 연산이다. 부호 있는 오른쪽 밀기는 산술 밀기다.

use super::VoiceState;

pub(super) const VOICE_WIDE_STRIDE: u16 = 4;
pub(super) const VOICE_NARROW_STRIDE: u16 = 2;
pub(super) const WAVE_BUFFER_END: u16 = 0x0c00;
pub(super) const TVA_GAIN_END: u16 = 0x2800;
pub(super) const CRAM_END: u16 = 0x2e40;
pub(super) const IRAM_END: u16 = 0x3300;
pub(super) const IRAM3_TARGETS_END: u16 = 0x3380;
pub(super) const PRAM_END: u16 = 0x3880;
pub(super) const MIXER_END: u16 = 0x3c00;
pub(super) const WAVE_ROM_APERTURE_END: u16 = 0x4000;
pub(super) const VOICE_ADDRESS_MASK: u32 = 0x0f_ffff;
pub(super) const PLAYBACK_STARTING: u32 = 0x10000;
pub(super) const PLAYBACK_RUNNING: u32 = 0x30000;
pub(super) const RAMP_RATE_MASK: u32 = 0x00fff;
pub(super) const RAMP_INTERVAL_MASK: u32 = 0x03000;
pub(super) const RAMP_CURVE_MASK: u32 = 0x0c000;
pub(super) const RAMP_TRUNK_COMPLETE: u32 = 0x04000;
pub(super) const RAMP_EVENT_ARM: u32 = 0x10000;
pub(super) const RAMP_HOLD: u32 = 0x20000;
pub(super) const RAMP_ACKNOWLEDGE: u32 = 1;
pub(super) const RAMP_FIELD_MASK: u32 = 0x3ffff;
pub(super) const RAMP_SCRATCH_MASK: u32 = 0xfffff;
pub(super) const ADDRESS_PHASE_MASK: u32 = 0x3ffff;
pub(super) const ADDRESS_PHASE_FRACTION_MASK: u32 = 0x03fff;
pub(super) const DPCM_MASK: u32 = 0x3ffff;
pub(super) const FILTER_MASK: u32 = 0xff_ffff;
pub(super) const MIXER_DESTINATION_MASK: u16 = 0x003f;
pub(super) const MIXER_LEVEL_SHIFT: u32 = 6;
pub(super) const MIXER_PRODUCT_SHIFT: u32 = 9;

/// `round(0x4000 * 2^(index / 256))` — 원본은 시작할 때 부동소수로 채우지만, 여기서는 같은 값을 미리 구워 둔다.
pub(super) static PITCH_MANTISSA: [u16; 256] = [
    16384, 16428, 16473, 16518, 16562, 16607, 16652, 16697, 16743, 16788, 16834, 16879, 16925, 16971, 17017, 17063,
    17109, 17156, 17202, 17249, 17296, 17343, 17390, 17437, 17484, 17531, 17579, 17627, 17674, 17722, 17770, 17819,
    17867, 17915, 17964, 18013, 18061, 18110, 18160, 18209, 18258, 18308, 18357, 18407, 18457, 18507, 18557, 18607,
    18658, 18708, 18759, 18810, 18861, 18912, 18963, 19015, 19066, 19118, 19170, 19222, 19274, 19326, 19379, 19431,
    19484, 19537, 19590, 19643, 19696, 19750, 19803, 19857, 19911, 19965, 20019, 20073, 20127, 20182, 20237, 20292,
    20347, 20402, 20457, 20513, 20568, 20624, 20680, 20736, 20792, 20849, 20905, 20962, 21019, 21076, 21133, 21190,
    21247, 21305, 21363, 21421, 21479, 21537, 21595, 21654, 21713, 21772, 21831, 21890, 21949, 22009, 22068, 22128,
    22188, 22248, 22309, 22369, 22430, 22491, 22552, 22613, 22674, 22735, 22797, 22859, 22921, 22983, 23045, 23108,
    23170, 23233, 23296, 23359, 23423, 23486, 23550, 23614, 23678, 23742, 23806, 23871, 23936, 24001, 24066, 24131,
    24196, 24262, 24328, 24394, 24460, 24526, 24593, 24659, 24726, 24793, 24860, 24928, 24995, 25063, 25131, 25199,
    25268, 25336, 25405, 25474, 25543, 25612, 25681, 25751, 25821, 25891, 25961, 26031, 26102, 26173, 26244, 26315,
    26386, 26458, 26530, 26601, 26674, 26746, 26818, 26891, 26964, 27037, 27110, 27184, 27258, 27332, 27406, 27480,
    27554, 27629, 27704, 27779, 27855, 27930, 28006, 28082, 28158, 28234, 28311, 28388, 28464, 28542, 28619, 28697,
    28774, 28852, 28931, 29009, 29088, 29167, 29246, 29325, 29405, 29484, 29564, 29644, 29725, 29805, 29886, 29967,
    30048, 30130, 30212, 30293, 30376, 30458, 30541, 30623, 30706, 30790, 30873, 30957, 31041, 31125, 31209, 31294,
    31379, 31464, 31549, 31635, 31720, 31806, 31893, 31979, 32066, 32153, 32240, 32327, 32415, 32503, 32591, 32679,
];

pub(super) const fn width_mask(width: u8) -> u32 {
    (1u32 << width) - 1
}

/// `width` 비트 값을 부호 있는 수로 넓힌다.
pub(super) const fn sign_extend(value: u32, width: u32) -> i32 {
    let sign = 1u32 << (width - 1);
    (value ^ sign).wrapping_sub(sign) as i32
}

pub(super) fn saturate_signed24(value: i64) -> i32 {
    value.clamp(-0x80_0000, 0x7f_ffff) as i32
}

pub(super) fn saturate_signed16(value: i64) -> i32 {
    value.clamp(-0x8000, 0x7fff) as i32
}

/// 음높이 값(18비트) → 한 샘플에 나아가는 걸음(Q16, 아래 2비트는 디더 몫).
pub(super) fn decode_pitch(pitch: u32) -> u32 {
    if pitch == 0 {
        return 0;
    }
    let index = ((pitch >> 6) & 0xff) as usize;
    let fraction = pitch & 0x3f;
    let a = ((64 - fraction) * PITCH_MANTISSA[index] as u32) >> 2;
    // 다음 옥타브 끝점은 0x8000 이라 257번째 항목이 필요 없다.
    let next = if index + 1 == PITCH_MANTISSA.len() { 0x8000 } else { PITCH_MANTISSA[index + 1] as u32 };
    let b = (fraction * next) >> 2;
    let octave_shift = (!(pitch >> 14)) & 0x0f;
    ((a + b) >> 1) >> octave_shift
}

/// TVF-F 계수(0x2200). 걸음보다 합의 한 비트를 더 남기고, 맨 아래 비트는 늘 0 이다.
pub(super) fn decode_tvf_coefficient(pitch: u32) -> u32 {
    if pitch == 0 {
        return 0;
    }
    let index = ((pitch >> 6) & 0xff) as usize;
    let fraction = pitch & 0x3f;
    let a = ((64 - fraction) * PITCH_MANTISSA[index] as u32) >> 2;
    let next = if index + 1 == PITCH_MANTISSA.len() { 0x8000 } else { PITCH_MANTISSA[index + 1] as u32 };
    let b = (fraction * next) >> 2;
    let octave_shift = (!(pitch >> 14)) & 0x0f;
    (((a + b) << 1) >> octave_shift) & (RAMP_SCRATCH_MASK & !1)
}

pub(super) fn unpack_address_phase(packed: u32) -> u32 {
    ((packed & 0x0f) << 14) | ((packed >> 4) & ADDRESS_PHASE_FRACTION_MASK)
}

pub(super) fn pack_address_phase(linear: u32) -> u32 {
    ((linear & ADDRESS_PHASE_FRACTION_MASK) << 4) | ((linear >> 14) & 0x0f)
}

pub(super) fn reverse_two_bits(value: u8) -> u8 {
    ((value & 1) << 1) | ((value & 2) >> 1)
}

pub(super) fn ramp_divider_mask(control: u32) -> u32 {
    match (control & RAMP_INTERVAL_MASK) >> 12 {
        0 => 0,
        1 => 7,
        2 => 31,
        _ => 127,
    }
}

/// 느린 램프의 서비스 횟수: 느린 카운터를 간격만큼 민 값. 서비스마다 맨 아래 비트가 뒤집힌다.
pub(super) fn ramp_service_count(control: u32, slow_counter: u64) -> u64 {
    match (control & RAMP_INTERVAL_MASK) >> 12 {
        0 => slow_counter,
        1 => slow_counter >> 3,
        2 => slow_counter >> 5,
        _ => slow_counter >> 7,
    }
}

pub(super) fn calculate_linear_ramp_step(current: u32, target: u32, control: u32) -> u32 {
    let difference = target as i32 - current as i32;
    let step = (((difference >> 3) as i64) * (control & RAMP_RATE_MASK) as i64) >> 10;
    ((step * 2 + if difference > 0 { 1 } else { 0 }) as u32) & RAMP_SCRATCH_MASK
}

pub(super) fn step_linear_ramp(current: &mut u32, target: u32, scratch: u32, parity: u8) {
    if *current == target {
        return;
    }
    let ascending = *current < target;
    let step = sign_extend(scratch, 20);
    let delta = ((step + if ascending { parity as i32 } else { 0 }) >> 1) as i64;
    let mut next = *current as i64 + delta;
    if (ascending && next > target as i64) || (!ascending && next < target as i64) {
        next = target as i64;
    }
    *current = (next as u32) & RAMP_FIELD_MASK;
}

pub(super) fn step_log_ramp(current: &mut u32, target: u32, control: u32, quantum: u32, parity: u8) {
    if *current == target {
        return;
    }
    let difference = target as i32 - *current as i32;
    let scaled = difference / quantum as i32;
    let step = ((((scaled >> 3) as i64) * (control & RAMP_RATE_MASK) as i64) >> 10) * quantum as i64;
    let correction = if quantum > 1 { (quantum >> 1) as i64 } else { parity as i64 };
    let mut next = *current as i64 + step;
    if (difference > 0 && next < target as i64) || ((control & RAMP_RATE_MASK) == 0 && *current != target) {
        next += correction;
    }
    let mask = if quantum > 1 { RAMP_SCRATCH_MASK } else { RAMP_FIELD_MASK } as i64;
    if next < 0 {
        next = 0;
    } else if next > mask {
        next &= mask;
    }
    if quantum > 1 {
        next &= !1;
    }
    *current = next as u32;
}

/// 앰프와 앰프 변조를 합친 값 (0x2300).
pub(super) fn combine_amp(v: &VoiceState) -> u32 {
    if (v.amp_mod_ramp_1900 & 0x04000) != 0 {
        let sum = (v.amp_current_1e00.wrapping_add(v.amp_mod_current_1d00) as u64) << 2;
        return sum.min((RAMP_SCRATCH_MASK & !1) as u64) as u32;
    }
    let product = (((v.amp_current_1e00 >> 3) as u64) * ((v.amp_mod_current_1d00 >> 4) as u64)) >> 8;
    (product & !1u64).min((RAMP_SCRATCH_MASK & !1) as u64) as u32
}

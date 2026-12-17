// made in Kim.T.W. 수정일 : 2026-11-28
//! 부분음(Partial)과 그 엔벨로프 — `Partial.cpp`, `TVA.cpp`, `TVF.cpp`, `TVP.cpp`.
//!
//! 모두 `Core` 의 메서드이고 부분음은 번호로 가리킨다. C 의 `generateNextSample(MASTER, getAmpValue(), tvp->nextPitch(),
//! getCutoffValue())` 같은 호출은 인자 평가 순서가 정해져 있지 않은데, X86MSX 의 UEFI 판(clang, MS ABI)과 기준 해시를 만든
//! g++ 모두 오른쪽에서 왼쪽으로 평가하므로 여기서도 차단 주파수 → 음높이 → 진폭 순으로 계산한다.

use super::core::*;
use super::la32::PairType;
use super::tables::*;

const PAN_NUMERATOR_MASTER: [u8; 15] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7];
const PAN_NUMERATOR_SLAVE: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 7, 7, 7, 7, 7, 7, 7];

/// `PAN_FACTORS[i] = Bit32s(0.5 + i * 8192.0 / 14)`
fn get_pan_factor(pan_setting: i32) -> i32 {
    if pan_setting <= 0 {
        return 0;
    }
    let i = pan_setting.min(14);
    (i * 8192 + 7) / 14
}

const BIAS_LEVEL_TO_AMP_SUBTRACTION_COEFF: [u8; 13] = [255, 187, 137, 100, 74, 54, 40, 29, 21, 15, 10, 5, 0];

#[inline]
fn lv(i: usize) -> i32 {
    i32::from(T_LEVEL[i.min(100)])
}

fn mult_bias(bias_level: u8, bias: i32) -> i32 {
    (bias * i32::from(BIAS_LEVEL_TO_AMP_SUBTRACTION_COEFF[(usize::from(bias_level)).min(12)])) >> 5
}

fn calc_bias_amp_subtraction(bias_point: u8, bias_level: u8, key: i32) -> i32 {
    if (bias_point & 0x40) == 0 {
        let bias = i32::from(bias_point) + 33 - key;
        if bias > 0 {
            return mult_bias(bias_level, bias);
        }
    } else {
        let mut bias = i32::from(bias_point) - 31 - key;
        if bias < 0 {
            bias = -bias;
            return mult_bias(bias_level, bias);
        }
    }
    0
}

fn calc_bias_amp_subtractions(pp: &PP, key: i32) -> i32 {
    let s1 = calc_bias_amp_subtraction(pp.tva_bias_point1(), pp.tva_bias_level1(), key);
    if s1 > 255 {
        return 255;
    }
    let s2 = calc_bias_amp_subtraction(pp.tva_bias_point2(), pp.tva_bias_level2(), key);
    if s2 > 255 {
        return 255;
    }
    let s = s1 + s2;
    if s > 255 {
        return 255;
    }
    s
}

fn calc_velo_amp_subtraction(velo_sensitivity: u8, velocity: u32) -> i32 {
    let mut velocity_mult = i32::from(velo_sensitivity) - 50;
    let abs_velocity_mult = velocity_mult.abs();
    velocity_mult = ((velocity_mult.wrapping_mul(velocity as i32 - 64)) as u32).wrapping_shl(2) as i32;
    abs_velocity_mult - (velocity_mult >> 8)
}

fn calc_key_time_subtraction(env_time_keyfollow: u8, key: i32) -> i32 {
    if env_time_keyfollow == 0 {
        return 0;
    }
    (key - 60) >> (5 - i32::from(env_time_keyfollow))
}

// ---- TVP 표 ----
const LOWER_DURATION_TO_DIVISOR: [u16; 8] = [34078, 37162, 40526, 44194, 48194, 52556, 57312, 62499];
const PITCH_KEYFOLLOW_MULT: [i16; 17] = [-8192, -4096, -2048, 0, 1024, 2048, 3072, 4096, 5120, 6144, 7168, 8192, 10240, 12288, 16384, 8198, 8226];
const KEY_TO_PITCH_TABLE: [u16; 68] = [
    0, 341, 683, 1024, 1365, 1707, 2048, 2389, 2731, 3072, 3413, 3755, 4096, 4437, 4779, 5120, 5461, 5803, 6144, 6485, 6827, 7168, 7509, 7851, 8192,
    8533, 8875, 9216, 9557, 9899, 10240, 10581, 10923, 11264, 11605, 11947, 12288, 12629, 12971, 13312, 13653, 13995, 14336, 14677, 15019, 15360,
    15701, 16043, 16384, 16725, 17067, 17408, 17749, 18091, 18432, 18773, 19115, 19456, 19797, 20139, 20480, 20821, 21163, 21504, 21845, 22187,
    22528, 22869,
];
const NOMINAL_PROCESS_TIMER_PERIOD_SAMPLES: i32 = 32000 / 4000;
const PROCESS_TIMER_TICKS_PER_SAMPLE_X16_1N2_GEN: i32 = (500000 << 4) / 32000;
const PROCESS_TIMER_TICKS_PER_SAMPLE_X16_3_GEN: i32 = (750000 << 4) / 32000;

fn key_to_pitch(key: u32) -> i16 {
    let k = key as i32;
    let idx = ((k - 60).unsigned_abs() as usize).min(67);
    let pitch = KEY_TO_PITCH_TABLE[idx] as i16;
    if key < 60 {
        -pitch
    } else {
        pitch
    }
}

fn coarse_to_pitch(coarse: u8) -> i32 {
    (i32::from(coarse) - 36) * 4096 / 12
}

fn fine_to_pitch(fine: u8) -> i32 {
    (i32::from(fine) - 50) * 4096 / 1200
}

fn calc_velo_mult(velo_sensitivity: u8, velocity: u32) -> u32 {
    if velo_sensitivity == 0 {
        return 21845;
    }
    let reversed_velocity = 127u32.wrapping_sub(velocity);
    let scaled_reversed_velocity = if velo_sensitivity > 3 {
        (reversed_velocity << 8) >> ((3i32 - i32::from(velo_sensitivity)) & 0x1f)
    } else {
        reversed_velocity << (5 + u32::from(velo_sensitivity))
    };
    (32768u32.wrapping_sub(scaled_reversed_velocity).wrapping_mul(21845)) >> 15
}

fn calc_target_pitch_offset_without_lfo(pp: &PP, level_index: usize, velocity: u32) -> i32 {
    let velo_mult = calc_velo_mult(pp.pitch_env_velo_sensitivity(), velocity) as i32;
    let t = i32::from(pp.pitch_env_level(level_index)) - 50;
    (t.wrapping_mul(velo_mult)) >> (16 - i32::from(pp.pitch_env_depth()))
}

fn normalise(val: &mut u32) -> u8 {
    let mut left_shifts = 0u8;
    while left_shifts < 31 {
        if (*val & 0x8000_0000) != 0 {
            break;
        }
        *val <<= 1;
        left_shifts += 1;
    }
    left_shifts
}

// ---- TVF 표·함수 ----
const TVF_PHASE_2: i32 = 2;
const TVF_PHASE_SUSTAIN: u32 = 5;
const TVF_PHASE_RELEASE: u32 = 6;
const TVF_PHASE_DONE: u32 = 7;

fn calc_base_cutoff(pp: &PP, base_pitch: u32, key: u32, quirk_tvf_base_cutoff_limit: bool) -> u8 {
    const BIAS_LEVEL_TO_BIAS_MULT: [i8; 15] = [85, 42, 21, 16, 10, 5, 2, 0, -2, -5, -10, -16, -21, -74, -85];
    const KEYFOLLOW_MULT21: [i8; 17] = [-21, -10, -5, 0, 2, 5, 8, 10, 13, 16, 18, 21, 26, 32, 42, 21, 21];
    let mut base_cutoff = i32::from(KEYFOLLOW_MULT21[usize::from(pp.tvf_keyfollow())]) - i32::from(KEYFOLLOW_MULT21[usize::from(pp.pitch_keyfollow())]);
    base_cutoff *= key as i32 - 60;
    let bias_point = i32::from(pp.tvf_bias_point());
    if (bias_point & 0x40) == 0 {
        let mut bias = bias_point + 33 - key as i32;
        if bias > 0 {
            bias = -bias;
            base_cutoff += bias * i32::from(BIAS_LEVEL_TO_BIAS_MULT[(usize::from(pp.tvf_bias_level())).min(14)]);
        }
    } else {
        let bias = bias_point - 31 - key as i32;
        if bias < 0 {
            base_cutoff += bias * i32::from(BIAS_LEVEL_TO_BIAS_MULT[(usize::from(pp.tvf_bias_level())).min(14)]);
        }
    }
    base_cutoff += (i32::from(pp.tvf_cutoff()) << 4) - 800;
    if base_cutoff >= 0 {
        let pitch_delta_thing = (base_pitch >> 4) as i32 + base_cutoff - 3584;
        if pitch_delta_thing > 0 {
            base_cutoff -= pitch_delta_thing;
        }
    } else if quirk_tvf_base_cutoff_limit {
        if base_cutoff <= -0x400 {
            base_cutoff = -400;
        }
    } else if base_cutoff < -2048 {
        base_cutoff = -2048;
    }
    base_cutoff += 2056;
    base_cutoff >>= 4;
    if base_cutoff > 255 {
        base_cutoff = 255;
    }
    base_cutoff as u8
}

impl Core {
    // ================= 부분음 판정 =================
    #[inline]
    fn p_has_ring_modulating_slave(&self, i: usize) -> bool {
        let p = &self.partials[i];
        p.pair.is_some() && p.structure_position == 0 && (p.mix_type == 1 || p.mix_type == 2)
    }

    #[inline]
    pub fn p_is_ring_modulating_slave(&self, i: usize) -> bool {
        let p = &self.partials[i];
        p.pair.is_some() && p.structure_position == 1 && (p.mix_type == 1 || p.mix_type == 2)
    }

    #[inline]
    fn p_is_ring_modulating_no_mix(&self, i: usize) -> bool {
        let p = &self.partials[i];
        p.pair.is_some() && ((p.structure_position == 1 && p.mix_type == 1) || p.mix_type == 2)
    }

    #[inline]
    pub fn p_is_pcm(&self, i: usize) -> bool {
        self.partials[i].pcm_wave.is_some()
    }

    #[inline]
    pub fn p_is_active(&self, i: usize) -> bool {
        self.partials[i].owner_part > -1
    }

    /// 이 부분음이 쓰는 캐시 (`*patchCache`)
    #[inline]
    fn p_cache(&self, i: usize) -> &PatchCache {
        let p = &self.partials[i];
        if p.patch_cache == CACHE_BACKUP {
            &p.cache_backup
        } else {
            &self.caches[usize::from(p.patch_cache >> 2)][usize::from(p.patch_cache & 3)]
        }
    }

    fn poly_key(&self, i: usize) -> u32 {
        self.polys[self.partials[i].poly.unwrap_or(0) as usize].key
    }

    fn poly_velocity(&self, i: usize) -> u32 {
        self.polys[self.partials[i].poly.unwrap_or(0) as usize].velocity
    }

    fn poly_can_sustain(&self, i: usize) -> bool {
        self.polys[self.partials[i].poly.unwrap_or(0) as usize].sustain
    }

    pub fn part_volume(&self, part: usize) -> u8 {
        let vo = self.parts[part].volume_override;
        if vo <= 100 {
            vo
        } else {
            self.patch_output_level(part)
        }
    }

    fn pcm_ctrl_struct_off(&self, i: usize) -> Option<usize> {
        self.partials[i].pcm_wave.map(|w| self.pcm_waves[usize::from(w)].ctrl_off)
    }

    // ================= Partial =================
    pub fn partial_activate(&mut self, i: usize, part: i32) {
        self.partials[i].owner_part = part;
    }

    pub fn partial_deactivate(&mut self, i: usize) {
        if !self.p_is_active(i) {
            return;
        }
        self.partials[i].owner_part = -1;
        self.partial_manager_partial_deactivated(i);
        if let Some(poly) = self.partials[i].poly {
            self.poly_partial_deactivated(usize::from(poly), i as u8);
        }
        if self.p_is_ring_modulating_slave(i) {
            let pair = self.partials[i].pair.unwrap_or(0) as usize;
            self.partials[pair].la32.deactivate(PairType::Slave);
        } else {
            self.partials[i].la32.deactivate(PairType::Master);
            if self.p_has_ring_modulating_slave(i) {
                let pair = self.partials[i].pair.unwrap_or(0) as usize;
                self.partial_deactivate(pair);
                self.partials[i].pair = None;
            }
        }
        if let Some(pair) = self.partials[i].pair {
            self.partials[usize::from(pair)].pair = None;
        }
    }

    /// `Partial::startPartial`: `cache` = 쓸 캐시 위치, `rhythm_off` = 리듬 악기 설정(있으면 `ram` 안 오프셋)
    pub fn partial_start(&mut self, i: usize, part: usize, poly: u8, cache: CacheRef, rhythm_off: Option<usize>, pair_partial: Option<u8>) {
        let mut pair_partial = pair_partial;
        self.partials[i].patch_cache = cache;
        self.partials[i].poly = Some(poly);
        let c = *self.p_cache(i);
        self.partials[i].mix_type = c.structure_mix as i32;
        self.partials[i].structure_position = c.structure_position;
        let mut pan_setting: u8 = match rhythm_off {
            Some(off) => self.ram[off + 2],
            None => self.patch_panpot(part),
        };
        if self.partials[i].mix_type == 3 {
            if self.partials[i].structure_position == 0 {
                pan_setting = PAN_NUMERATOR_MASTER[(usize::from(pan_setting)).min(14)] << 1;
            } else {
                pan_setting = PAN_NUMERATOR_SLAVE[(usize::from(pan_setting)).min(14)] << 1;
            }
            self.partials[i].mix_type = 0;
            pair_partial = None;
        } else if !self.nice_panning {
            pan_setting &= 0x0E;
        }
        let left = if self.reversed_stereo_enabled { 14 - i32::from(pan_setting) } else { i32::from(pan_setting) };
        let right = 14 - left;
        self.partials[i].left_pan_value = get_pan_factor(left);
        self.partials[i].right_pan_value = get_pan_factor(right);
        if !self.nice_partial_mixing && (i & 4) != 0 {
            self.partials[i].left_pan_value = -self.partials[i].left_pan_value;
            self.partials[i].right_pan_value = -self.partials[i].right_pan_value;
        }
        if c.pcm_partial {
            let mut pcm_num = c.pcm;
            if self.rom_map().pcm_count > 128 && c.waveform > 1 {
                pcm_num += 128;
            }
            self.partials[i].pcm_num = pcm_num;
            self.partials[i].pcm_wave = Some(pcm_num as u16);
        } else {
            self.partials[i].pcm_wave = None;
        }
        let velocity = self.polys[usize::from(poly)].velocity as i32;
        let mut pulse_width_val = (velocity - 64) * (i32::from(c.src_partial.pulse_width_velo_sensitivity()) - 7)
            + i32::from(T_PW[(usize::from(c.src_partial.pulse_width())).min(100)]);
        if pulse_width_val < 0 {
            pulse_width_val = 0;
        } else if pulse_width_val > 255 {
            pulse_width_val = 255;
        }
        self.partials[i].pulse_width_val = pulse_width_val;
        self.partials[i].pair = pair_partial;
        self.partials[i].already_outputed = false;
        self.tva_reset(i, part, c.partial_param, rhythm_off);
        self.tvp_reset(i, part, c.partial_param);
        let base_pitch = self.partials[i].tvp.base_pitch;
        self.tvf_reset(i, c.partial_param, base_pitch);
        let pair_type;
        let use_pair_index;
        if self.p_is_ring_modulating_slave(i) {
            pair_type = PairType::Slave;
            use_pair_index = self.partials[i].pair.unwrap_or(0) as usize;
        } else {
            pair_type = PairType::Master;
            let ring = self.p_has_ring_modulating_slave(i);
            let mixed = self.partials[i].mix_type == 1;
            self.partials[i].la32.init(ring, mixed);
            use_pair_index = i;
        }
        if self.p_is_pcm(i) {
            let w = self.pcm_waves[self.partials[i].pcm_wave.unwrap_or(0) as usize];
            self.partials[use_pair_index].la32.init_pcm(pair_type, w.addr as usize, w.len, w.looped);
        } else {
            let resonance = c.src_partial.tvf_resonance().wrapping_add(1);
            self.partials[use_pair_index].la32.init_synth(
                pair_type,
                (c.waveform & 1) != 0,
                self.partials[i].pulse_width_val as u8,
                resonance,
            );
        }
        if !self.p_has_ring_modulating_slave(i) {
            self.partials[i].la32.deactivate(PairType::Slave);
        }
    }

    pub fn partial_start_abort(&mut self, i: usize) {
        self.tva_start_abort(i);
    }

    pub fn partial_start_decay_all(&mut self, i: usize) {
        self.tva_start_decay(i);
        self.tvp_start_decay(i);
        self.tvf_start_decay(i);
    }

    pub fn partial_should_reverb(&self, i: usize) -> bool {
        if !self.p_is_active(i) {
            return false;
        }
        self.p_cache(i).reverb
    }

    /// `Partial::backupCache(cache)`: 이 부분음이 그 캐시(`cache_ref`)를 쓰고 있으면 복사해 두고 사본을 쓴다
    pub fn partial_backup_cache(&mut self, i: usize, cache_ref: CacheRef) {
        if self.partials[i].patch_cache == cache_ref {
            let c = self.caches[usize::from(cache_ref >> 2)][usize::from(cache_ref & 3)];
            self.partials[i].cache_backup = c;
            self.partials[i].patch_cache = CACHE_BACKUP;
        }
    }

    fn partial_get_amp_value(&mut self, i: usize) -> u32 {
        let amp_ramp_val = 67117056u32.wrapping_sub(self.partials[i].amp_ramp.next_value());
        if self.partials[i].amp_ramp.check_interrupt() {
            self.tva_handle_interrupt(i);
        }
        amp_ramp_val
    }

    fn partial_get_cutoff_value(&mut self, i: usize) -> u32 {
        if self.p_is_pcm(i) {
            return 0;
        }
        let cutoff_modifier_ramp_val = self.partials[i].cutoff_modifier_ramp.next_value();
        if self.partials[i].cutoff_modifier_ramp.check_interrupt() {
            self.tvf_handle_interrupt(i);
        }
        (u32::from(self.partials[i].tvf.base_cutoff) << 18).wrapping_add(cutoff_modifier_ramp_val)
    }

    fn partial_can_produce_output(&self, i: usize) -> bool {
        if !self.p_is_active(i) || self.partials[i].already_outputed || self.p_is_ring_modulating_slave(i) {
            return false;
        }
        if self.partials[i].poly.is_none() {
            return false;
        }
        true
    }

    fn partial_generate_next_sample(&mut self, i: usize) -> bool {
        if !self.partials[i].tva.playing || !self.partials[i].la32.is_active(PairType::Master) {
            self.partial_deactivate(i);
            return false;
        }
        // 인자 평가 순서: 오른쪽에서 왼쪽 (차단 주파수, 음높이, 진폭)
        let cutoff = self.partial_get_cutoff_value(i);
        let pitch = self.tvp_next_pitch(i);
        let amp = self.partial_get_amp_value(i);
        self.partials[i].la32.generate_next_sample(&self.pcm, PairType::Master, amp, pitch, cutoff);
        if self.p_has_ring_modulating_slave(i) {
            let pair = self.partials[i].pair.unwrap_or(0) as usize;
            let cutoff = self.partial_get_cutoff_value(pair);
            let pitch = self.tvp_next_pitch(pair);
            let amp = self.partial_get_amp_value(pair);
            self.partials[i].la32.generate_next_sample(&self.pcm, PairType::Slave, amp, pitch, cutoff);
            if !self.partials[pair].tva.playing || !self.partials[i].la32.is_active(PairType::Slave) {
                self.partial_deactivate(pair);
                if self.partials[i].mix_type == 2 {
                    self.partial_deactivate(i);
                    return false;
                }
            }
        }
        true
    }

    /// `Partial::produceOutput`: 왼·오 버퍼에 더해 쓴다. 쓸 수 없는 상태면 false.
    pub fn partial_produce_output(&mut self, i: usize, left: &mut [i16], right: &mut [i16], length: usize) -> bool {
        if !self.partial_can_produce_output(i) {
            return false;
        }
        self.partials[i].already_outputed = true;
        let mut pos = 0usize;
        self.partials[i].sample_num = 0;
        while (self.partials[i].sample_num as usize) < length {
            if !self.partial_generate_next_sample(i) {
                break;
            }
            let sample = i32::from(self.partials[i].la32.next_out_sample());
            let left_out = ((sample * self.partials[i].left_pan_value) >> 13) + i32::from(left[pos]);
            let right_out = ((sample * self.partials[i].right_pan_value) >> 13) + i32::from(right[pos]);
            left[pos] = super::reverb::clip_sample_ex(left_out);
            right[pos] = super::reverb::clip_sample_ex(right_out);
            pos += 1;
            self.partials[i].sample_num += 1;
        }
        self.partials[i].sample_num = 0;
        true
    }

    // ================= TVA =================
    fn tva_start_ramp(&mut self, i: usize, new_target: u8, new_increment: u8, new_phase: i32) {
        self.partials[i].tva.target = new_target;
        self.partials[i].tva.phase = new_phase;
        self.partials[i].amp_ramp.start_ramp(new_target, new_increment);
    }

    fn tva_end(&mut self, i: usize, new_phase: i32) {
        self.partials[i].tva.phase = new_phase;
        self.partials[i].tva.playing = false;
    }

    #[allow(clippy::too_many_arguments)]
    fn tva_calc_basic_amp(
        &self,
        i: usize,
        pp: &PP,
        part_volume: u8,
        rhythm_off: Option<usize>,
        bias_amp_subtraction: i32,
        velo_amp_subtraction: i32,
        expression: u8,
        has_ring_mod_quirk: bool,
    ) -> i32 {
        let mut amp: i32 = 155;
        let skip = if has_ring_mod_quirk { self.p_is_ring_modulating_no_mix(i) } else { self.p_is_ring_modulating_slave(i) };
        if !skip {
            amp -= i32::from(T_MVOL[(usize::from(self.system_master_vol())).min(100)]);
            if amp < 0 {
                return 0;
            }
            amp -= lv(usize::from(part_volume));
            if amp < 0 {
                return 0;
            }
            amp -= lv(usize::from(expression));
            if amp < 0 {
                return 0;
            }
            if let Some(r) = rhythm_off {
                amp -= lv(usize::from(self.ram[r + 1]));
                if amp < 0 {
                    return 0;
                }
            }
        }
        amp -= bias_amp_subtraction;
        if amp < 0 {
            return 0;
        }
        amp -= lv(usize::from(pp.tva_level()));
        if amp < 0 {
            return 0;
        }
        amp -= velo_amp_subtraction;
        if amp < 0 {
            return 0;
        }
        if amp > 155 {
            amp = 155;
        }
        amp -= i32::from(pp.tvf_resonance() >> 1);
        if amp < 0 {
            return 0;
        }
        amp
    }

    fn tva_basic_amp_now(&self, i: usize) -> i32 {
        let t = &self.partials[i].tva;
        let pp = self.pp(t.partial_param);
        let part = usize::from(t.part);
        self.tva_calc_basic_amp(
            i,
            &pp,
            self.part_volume(part),
            t.rhythm_temp,
            t.bias_amp_subtraction,
            t.velo_amp_subtraction,
            self.parts[part].expression,
            self.features().quirk_ring_modulation_no_mix,
        )
    }

    pub fn tva_reset(&mut self, i: usize, part: usize, pp_off: usize, rhythm_off: Option<usize>) {
        let key = self.poly_key(i) as i32;
        let velocity = self.poly_velocity(i);
        let pp = self.pp(pp_off);
        {
            let t = &mut self.partials[i].tva;
            t.part = part as u8;
            t.partial_param = pp_off;
            t.rhythm_temp = rhythm_off;
            t.playing = true;
            t.key_time_subtraction = calc_key_time_subtraction(pp.tva_env_time_keyfollow(), key);
            t.bias_amp_subtraction = calc_bias_amp_subtractions(&pp, key);
            t.velo_amp_subtraction = calc_velo_amp_subtraction(pp.tva_velo_sensitivity(), velocity);
        }
        let mut new_target = self.tva_basic_amp_now(i);
        let new_phase;
        if pp.tva_env_time(0) == 0 {
            new_target += i32::from(pp.tva_env_level(0));
            new_phase = TVA_PHASE_ATTACK;
        } else {
            new_phase = TVA_PHASE_BASIC;
        }
        self.partials[i].amp_ramp.reset();
        self.tva_start_ramp(i, new_target as u8, 0x80 | 127, new_phase);
    }

    pub fn tva_start_abort(&mut self, i: usize) {
        self.tva_start_ramp(i, 64, 0x80 | 127, TVA_PHASE_RELEASE);
    }

    pub fn tva_start_decay(&mut self, i: usize) {
        if self.partials[i].tva.phase >= TVA_PHASE_RELEASE {
            return;
        }
        let pp = self.pp(self.partials[i].tva.partial_param);
        let new_increment: u8 = if pp.tva_env_time(4) == 0 { 1 } else { (-i32::from(pp.tva_env_time(4))) as u8 };
        self.tva_start_ramp(i, 0, new_increment, TVA_PHASE_RELEASE);
    }

    pub fn tva_handle_interrupt(&mut self, i: usize) {
        self.tva_next_phase(i);
    }

    pub fn tva_recalc_sustain(&mut self, i: usize) {
        let pp = self.pp(self.partials[i].tva.partial_param);
        if self.partials[i].tva.phase != TVA_PHASE_SUSTAIN || pp.tva_env_level(3) == 0 {
            return;
        }
        let mut new_target = self.tva_basic_amp_now(i);
        new_target += i32::from(pp.tva_env_level(3));
        let target_delta = new_target - i32::from(self.partials[i].tva.target);
        let descending = target_delta < 0;
        let mut new_increment: u8 = if !descending {
            (i32::from(T_ENV[usize::from(target_delta as u8)]) - 2) as u8
        } else {
            ((i32::from(T_ENV[((-target_delta) as u8) as usize]) - 2) | 0x80) as u8
        };
        if self.nice_amp_ramp && (descending != self.partials[i].amp_ramp.is_below_current(new_target as u8)) {
            new_increment ^= 0x80;
        }
        self.tva_start_ramp(i, new_target as u8, new_increment, TVA_PHASE_SUSTAIN - 1);
    }

    fn tva_next_phase(&mut self, i: usize) {
        let (phase, playing) = (self.partials[i].tva.phase, self.partials[i].tva.playing);
        if phase >= TVA_PHASE_DEAD || !playing {
            return;
        }
        let pp = self.pp(self.partials[i].tva.partial_param);
        let mut new_phase = phase + 1;
        if new_phase == TVA_PHASE_DEAD {
            self.tva_end(i, new_phase);
            return;
        }
        let mut all_levels_zero_from_now_on = false;
        if pp.tva_env_level(3) == 0 {
            if new_phase == TVA_PHASE_4 {
                all_levels_zero_from_now_on = true;
            } else if !self.features().quirk_tva_zero_env_levels && pp.tva_env_level(2) == 0 {
                if new_phase == TVA_PHASE_3 {
                    all_levels_zero_from_now_on = true;
                } else if pp.tva_env_level(1) == 0 {
                    if new_phase == TVA_PHASE_2 {
                        all_levels_zero_from_now_on = true;
                    } else if pp.tva_env_level(0) == 0 && new_phase == TVA_PHASE_ATTACK {
                        all_levels_zero_from_now_on = true;
                    }
                }
            }
        }
        let mut new_target: i32;
        let mut new_increment: i32 = 0;
        let env_point_index = phase as usize;
        if !all_levels_zero_from_now_on {
            new_target = self.tva_basic_amp_now(i);
            if new_phase == TVA_PHASE_SUSTAIN || new_phase == TVA_PHASE_RELEASE {
                if pp.tva_env_level(3) == 0 {
                    self.tva_end(i, new_phase);
                    return;
                }
                if !self.poly_can_sustain(i) {
                    new_phase = TVA_PHASE_RELEASE;
                    new_target = 0;
                    new_increment = -i32::from(pp.tva_env_time(4));
                    if new_increment == 0 {
                        new_increment = 1;
                    }
                } else {
                    new_target += i32::from(pp.tva_env_level(3));
                    new_increment = 0;
                }
            } else {
                new_target += i32::from(pp.tva_env_level(env_point_index));
            }
        } else {
            new_target = 0;
        }
        if (new_phase != TVA_PHASE_SUSTAIN && new_phase != TVA_PHASE_RELEASE) || all_levels_zero_from_now_on {
            let mut env_time_setting = i32::from(pp.tva_env_time(env_point_index));
            if new_phase == TVA_PHASE_ATTACK {
                env_time_setting -= (self.poly_velocity(i) as i32 - 64) >> (6 - i32::from(pp.tva_env_time_velo_sensitivity()));
                if env_time_setting <= 0 && pp.tva_env_time(env_point_index) != 0 {
                    env_time_setting = 1;
                }
            } else {
                env_time_setting -= self.partials[i].tva.key_time_subtraction;
            }
            if env_time_setting > 0 {
                let mut target_delta = new_target - i32::from(self.partials[i].tva.target);
                if target_delta <= 0 {
                    if target_delta == 0 {
                        target_delta = -1;
                        new_target -= 1;
                        if new_target < 0 {
                            target_delta = 1;
                            new_target = -new_target;
                        }
                    }
                    target_delta = -target_delta;
                    new_increment = i32::from(T_ENV[usize::from(target_delta as u8)]) - env_time_setting;
                    if new_increment <= 0 {
                        new_increment = 1;
                    }
                    new_increment |= 0x80;
                } else {
                    new_increment = i32::from(T_ENV[usize::from(target_delta as u8)]) - env_time_setting;
                    if new_increment <= 0 {
                        new_increment = 1;
                    }
                }
            } else {
                new_increment = if new_target >= i32::from(self.partials[i].tva.target) { 0x80 | 127 } else { 127 };
            }
            if new_increment == 0 {
                new_increment = 1;
            }
        }
        self.tva_start_ramp(i, new_target as u8, new_increment as u8, new_phase);
    }

    // ================= TVP =================
    pub fn tvp_reset(&mut self, i: usize, part: usize, pp_off: usize) {
        let pp = self.pp(pp_off);
        let key = self.poly_key(i);
        let velocity = self.poly_velocity(i);
        let base_pitch = self.tvp_calc_base_pitch(i, &pp, part, key);
        let current_pitch_offset = calc_target_pitch_offset_without_lfo(&pp, 0, velocity);
        let t = &mut self.partials[i].tvp;
        t.part = part as u8;
        t.partial_param = pp_off;
        t.time_elapsed = 0;
        t.process_timer_increment = 0;
        t.base_pitch = base_pitch;
        t.current_pitch_offset = current_pitch_offset;
        t.target_pitch_offset_without_lfo = current_pitch_offset;
        t.phase = 0;
        if pp.pitch_env_time_keyfollow() != 0 {
            t.time_keyfollow_subtraction = ((key.wrapping_sub(60)) as i32 >> (5 - i32::from(pp.pitch_env_time_keyfollow()))) as i8;
        } else {
            t.time_keyfollow_subtraction = 0;
        }
        t.lfo_pitch_offset = 0;
        t.counter = 0;
        t.pitch = base_pitch as u16;
        t.pitch_offset_change_per_big_tick = 0;
        t.target_pitch_offset_reached_big_tick = 0;
        t.shifts = 0;
    }

    fn tvp_calc_base_pitch(&self, i: usize, pp: &PP, part: usize, key: u32) -> u32 {
        let f = self.features();
        let mut base_pitch: i32 = i32::from(key_to_pitch(key));
        base_pitch = (base_pitch * i32::from(PITCH_KEYFOLLOW_MULT[(usize::from(pp.pitch_keyfollow())).min(16)])) >> 13;
        base_pitch += coarse_to_pitch(pp.pitch_coarse());
        base_pitch += fine_to_pitch(pp.pitch_fine());
        if f.quirk_key_shift {
            base_pitch += coarse_to_pitch(self.patch_key_shift(part).wrapping_add(12));
        }
        base_pitch += fine_to_pitch(self.patch_fine_tune(part));
        if let Some(off) = self.pcm_ctrl_struct_off(i) {
            let lsb = i32::from(self.ctrl[off + 2]);
            let msb = i32::from(self.ctrl[off + 3]);
            base_pitch += (msb << 8) | lsb;
        } else if (pp.waveform() & 1) == 0 {
            base_pitch += 37133;
        } else {
            base_pitch += 33037;
        }
        if f.quirk_base_pitch_overflow {
            base_pitch &= 0xffff;
        } else if base_pitch < 0 {
            base_pitch = 0;
        } else if base_pitch > 59392 {
            base_pitch = 59392;
        }
        base_pitch as u32
    }

    fn tvp_update_pitch(&mut self, i: usize) {
        let t = self.partials[i].tvp;
        let pp = self.pp(t.partial_param);
        let mut new_pitch: i32 = (t.base_pitch as i32).wrapping_add(t.current_pitch_offset);
        let pcm_len_odd = match self.pcm_ctrl_struct_off(i) {
            Some(off) => (self.ctrl[off + 1] & 0x01) != 0,
            None => false,
        };
        if !self.p_is_pcm(i) || !pcm_len_odd {
            new_pitch += self.master_tune_pitch_delta;
        }
        if (pp.pitch_bender_enabled() & 1) != 0 {
            new_pitch += self.parts[usize::from(t.part)].pitch_bend;
        }
        if self.features().quirk_pitch_envelope_overflow {
            new_pitch &= 0xffff;
        } else if new_pitch < 0 {
            new_pitch = 0;
        }
        if new_pitch > 59392 {
            new_pitch = 59392;
        }
        self.partials[i].tvp.pitch = new_pitch as u16;
        self.tva_recalc_sustain(i);
    }

    fn tvp_target_pitch_offset_reached(&mut self, i: usize) {
        {
            let t = &mut self.partials[i].tvp;
            t.current_pitch_offset = t.target_pitch_offset_without_lfo + i32::from(t.lfo_pitch_offset);
        }
        let phase = self.partials[i].tvp.phase;
        match phase {
            3 | 4 => {
                let t = self.partials[i].tvp;
                let pp = self.pp(t.partial_param);
                let mut new_lfo_pitch_offset =
                    (i32::from(self.parts[usize::from(t.part)].modulation) * i32::from(pp.pitch_lfo_mod_sensitivity())) >> 7;
                new_lfo_pitch_offset = (new_lfo_pitch_offset + i32::from(pp.pitch_lfo_depth())) << 1;
                if t.pitch_offset_change_per_big_tick > 0 {
                    new_lfo_pitch_offset = -new_lfo_pitch_offset;
                }
                self.partials[i].tvp.lfo_pitch_offset = new_lfo_pitch_offset as i16;
                let target_pitch_offset = t.target_pitch_offset_without_lfo + i32::from(self.partials[i].tvp.lfo_pitch_offset);
                self.tvp_setup_pitch_change(i, target_pitch_offset, (101 - i32::from(pp.pitch_lfo_rate())) as u8);
                self.tvp_update_pitch(i);
            }
            6 => self.tvp_update_pitch(i),
            _ => self.tvp_next_phase(i),
        }
    }

    fn tvp_next_phase(&mut self, i: usize) {
        self.partials[i].tvp.phase += 1;
        let t = self.partials[i].tvp;
        let pp = self.pp(t.partial_param);
        let env_index = if t.phase == 6 { 4 } else { t.phase as usize };
        let velocity = self.poly_velocity(i);
        let target = calc_target_pitch_offset_without_lfo(&pp, env_index, velocity);
        self.partials[i].tvp.target_pitch_offset_without_lfo = target;
        let mut change_duration = i32::from(pp.pitch_env_time(env_index - 1));
        change_duration -= i32::from(t.time_keyfollow_subtraction);
        if change_duration > 0 {
            self.tvp_setup_pitch_change(i, target, change_duration as u8);
            self.tvp_update_pitch(i);
        } else {
            self.tvp_target_pitch_offset_reached(i);
        }
    }

    fn tvp_setup_pitch_change(&mut self, i: usize, target_pitch_offset: i32, change_duration: u8) {
        let t = &mut self.partials[i].tvp;
        let negative_delta = target_pitch_offset < t.current_pitch_offset;
        let mut pitch_offset_delta = target_pitch_offset.wrapping_sub(t.current_pitch_offset);
        if !(-32768..=32767).contains(&pitch_offset_delta) {
            pitch_offset_delta = 32767;
        }
        if negative_delta {
            pitch_offset_delta = -pitch_offset_delta;
        }
        let mut abs_pitch_offset_delta: u32 = ((pitch_offset_delta & 0xFFFF) as u32) << 16;
        let normalisation_shifts = normalise(&mut abs_pitch_offset_delta);
        abs_pitch_offset_delta >>= 1;
        let change_duration = change_duration.wrapping_sub(1);
        let upper_duration = u32::from(change_duration >> 3);
        t.shifts = u32::from(normalisation_shifts) + upper_duration + 2;
        let divisor: u16 = LOWER_DURATION_TO_DIVISOR[usize::from(change_duration & 7)];
        let mut new_pitch_offset_change_per_big_tick: i16 = (((abs_pitch_offset_delta & 0xFFFF_0000) / u32::from(divisor)) >> 1) as i16;
        if negative_delta {
            new_pitch_offset_change_per_big_tick = new_pitch_offset_change_per_big_tick.wrapping_neg();
        }
        t.pitch_offset_change_per_big_tick = new_pitch_offset_change_per_big_tick;
        let current_big_tick = (t.time_elapsed >> 8) as i32;
        // 12 - upperDuration 는 부호 없는 계산 → x86 처럼 5비트만 쓴다
        let mut duration_in_big_ticks = i32::from(divisor) >> (12u32.wrapping_sub(upper_duration) & 31);
        if duration_in_big_ticks > 32767 {
            duration_in_big_ticks = 32767;
        }
        t.target_pitch_offset_reached_big_tick = (current_big_tick + duration_in_big_ticks) as u16;
    }

    pub fn tvp_start_decay(&mut self, i: usize) {
        let t = &mut self.partials[i].tvp;
        t.phase = 5;
        t.lfo_pitch_offset = 0;
        t.target_pitch_offset_reached_big_tick = (t.time_elapsed >> 8) as u16;
    }

    pub fn tvp_next_pitch(&mut self, i: usize) -> u16 {
        if self.partials[i].tvp.counter == 0 {
            let r = self.rand();
            let ticks = if self.features().quirk_fast_pitch_changes {
                PROCESS_TIMER_TICKS_PER_SAMPLE_X16_3_GEN
            } else {
                PROCESS_TIMER_TICKS_PER_SAMPLE_X16_1N2_GEN
            };
            let t = &mut self.partials[i].tvp;
            t.time_elapsed = t.time_elapsed.wrapping_add(t.process_timer_increment as u32) & 0x00FF_FFFF;
            t.counter = NOMINAL_PROCESS_TIMER_PERIOD_SAMPLES + (r & 3);
            t.process_timer_increment = (ticks * t.counter) >> 4;
            self.tvp_process(i);
        }
        let t = &mut self.partials[i].tvp;
        t.counter -= 1;
        t.pitch
    }

    fn tvp_process(&mut self, i: usize) {
        let t = self.partials[i].tvp;
        if t.phase == 0 {
            self.tvp_target_pitch_offset_reached(i);
            return;
        }
        if t.phase == 5 {
            self.tvp_next_phase(i);
            return;
        }
        if t.phase > 7 {
            self.tvp_update_pitch(i);
            return;
        }
        let mut negative_big_ticks_remaining: i16 = ((t.time_elapsed >> 8).wrapping_sub(u32::from(t.target_pitch_offset_reached_big_tick))) as i16;
        if negative_big_ticks_remaining >= 0 {
            self.tvp_target_pitch_offset_reached(i);
            return;
        }
        let mut right_shifts = t.shifts as i32;
        if right_shifts > 13 {
            right_shifts -= 13;
            negative_big_ticks_remaining = (i32::from(negative_big_ticks_remaining) >> (right_shifts & 0x1F)) as i16;
            right_shifts = 13;
        }
        let mut new_result: i32 = (i32::from(negative_big_ticks_remaining).wrapping_mul(i32::from(t.pitch_offset_change_per_big_tick))) >> (right_shifts & 0x1F);
        new_result = new_result.wrapping_add(t.target_pitch_offset_without_lfo.wrapping_add(i32::from(t.lfo_pitch_offset)));
        self.partials[i].tvp.current_pitch_offset = new_result;
        self.tvp_update_pitch(i);
    }

    // ================= TVF =================
    fn tvf_start_ramp(&mut self, i: usize, new_target: u8, new_increment: u8, new_phase: u32) {
        self.partials[i].tvf.target = new_target;
        self.partials[i].tvf.phase = new_phase;
        self.partials[i].cutoff_modifier_ramp.start_ramp(new_target, new_increment);
    }

    pub fn tvf_reset(&mut self, i: usize, pp_off: usize, base_pitch: u32) {
        let pp = self.pp(pp_off);
        let key = self.poly_key(i);
        let velocity = self.poly_velocity(i);
        let base_cutoff = calc_base_cutoff(&pp, base_pitch, key, self.features().quirk_tvf_base_cutoff_limit);
        let mut new_level_mult: i32 = (velocity * u32::from(pp.tvf_env_velo_sensitivity())) as i32;
        new_level_mult >>= 6;
        new_level_mult += 109 - i32::from(pp.tvf_env_velo_sensitivity());
        new_level_mult += (key as i32 - 60) >> (4 - i32::from(pp.tvf_env_depth_keyfollow()));
        if new_level_mult < 0 {
            new_level_mult = 0;
        }
        new_level_mult *= i32::from(pp.tvf_env_depth());
        new_level_mult >>= 6;
        if new_level_mult > 255 {
            new_level_mult = 255;
        }
        let key_time_subtraction = if pp.tvf_env_time_keyfollow() != 0 { (key as i32 - 60) >> (5 - i32::from(pp.tvf_env_time_keyfollow())) } else { 0 };
        {
            let t = &mut self.partials[i].tvf;
            t.partial_param = pp_off;
            t.base_cutoff = base_cutoff;
            t.level_mult = new_level_mult as u32;
            t.key_time_subtraction = key_time_subtraction;
        }
        let new_target = (new_level_mult * i32::from(pp.tvf_env_level(0))) >> 8;
        let env_time_setting = i32::from(pp.tvf_env_time(0)) - key_time_subtraction;
        let mut new_increment: i32;
        if env_time_setting <= 0 {
            new_increment = 0x80 | 127;
        } else {
            new_increment = i32::from(T_ENV[(new_target as usize).min(255)]) - env_time_setting;
            if new_increment <= 0 {
                new_increment = 1;
            }
        }
        self.partials[i].cutoff_modifier_ramp.reset();
        self.tvf_start_ramp(i, new_target as u8, new_increment as u8, (TVF_PHASE_2 - 1) as u32);
    }

    pub fn tvf_handle_interrupt(&mut self, i: usize) {
        self.tvf_next_phase(i);
    }

    pub fn tvf_start_decay(&mut self, i: usize) {
        if self.partials[i].tvf.phase >= TVF_PHASE_RELEASE {
            return;
        }
        let pp = self.pp(self.partials[i].tvf.partial_param);
        if pp.tvf_env_time(4) == 0 {
            self.tvf_start_ramp(i, 0, 1, TVF_PHASE_DONE - 1);
        } else {
            self.tvf_start_ramp(i, 0, (-i32::from(pp.tvf_env_time(4))) as u8, TVF_PHASE_DONE - 1);
        }
    }

    fn tvf_next_phase(&mut self, i: usize) {
        let t = self.partials[i].tvf;
        let pp = self.pp(t.partial_param);
        let new_phase = t.phase + 1;
        match new_phase {
            TVF_PHASE_DONE => {
                self.tvf_start_ramp(i, 0, 0, new_phase);
                return;
            }
            TVF_PHASE_SUSTAIN | TVF_PHASE_RELEASE => {
                if !self.poly_can_sustain(i) {
                    self.partials[i].tvf.phase = new_phase;
                    self.tvf_start_decay(i);
                    return;
                }
                let target = ((t.level_mult * u32::from(pp.tvf_env_level(3))) >> 8) as u8;
                self.tvf_start_ramp(i, target, 0, new_phase);
                return;
            }
            _ => {}
        }
        let env_point_index = t.phase as usize;
        let env_time_setting = i32::from(pp.tvf_env_time(env_point_index)) - t.key_time_subtraction;
        let mut new_target = ((t.level_mult * u32::from(pp.tvf_env_level(env_point_index))) >> 8) as i32;
        let mut new_increment: i32;
        if env_time_setting > 0 {
            let mut target_delta = new_target - i32::from(t.target);
            if target_delta == 0 {
                if new_target == 0 {
                    target_delta = 1;
                    new_target = 1;
                } else {
                    target_delta = -1;
                    new_target -= 1;
                }
            }
            new_increment = i32::from(T_ENV[(target_delta.unsigned_abs() as usize).min(255)]) - env_time_setting;
            if new_increment <= 0 {
                new_increment = 1;
            }
            if target_delta < 0 {
                new_increment |= 0x80;
            }
        } else {
            new_increment = if new_target >= i32::from(t.target) { 0x80 | 127 } else { 127 };
        }
        self.tvf_start_ramp(i, new_target as u8, new_increment as u8, new_phase);
    }
}

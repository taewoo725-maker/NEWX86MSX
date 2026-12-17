// made in Kim.T.W. 수정일 : 2026-12-10
//! XP 목소리 원천 단계 — 여덟 칸 파형 FIFO, 지수 캐시, 쪼개 담은 위상 레지스터를 호스트에 보이는 상태 그대로 재현한다.
//!
//! 원본: gearmulator `ronaldo/custom_chips/xp/xp_voice.cpp` (GPL-3.0).
//! FIFO 는 보간기가 읽는 "풀어 둔 표본 캐시"를 겸한다 (원본이 롬을 탭마다 읽는 것보다 빠르다고 재 본 구조).
//! 파형 롬은 읽는 호출에 `&WaveRoms` 로 받는다 (이 칩은 롬을 들고 있지 않다).

use super::common::*;
use super::interp::INTERPOLATION;
use super::{wave_control as wc, Regs, SampleFormat, VoicePhase, VoiceState, WaveRoms};

/// 목소리 한 번 걸음의 결과: 보간 표본과 필터를 돌릴 때인지
#[derive(Clone, Copy, Default)]
pub(super) struct StepResult {
    pub sample: i32,
    pub filter_due: bool,
}

fn voice_loop_at_or_before_end(v: &VoiceState) -> bool {
    (v.sample_loop_0200 & VOICE_ADDRESS_MASK) <= (v.sample_end_0300 & VOICE_ADDRESS_MASK)
}

/// 프로그램된 재생 방향에서 루프 점이 끝보다 앞인가 (거꾸로 목소리는 루프에서 끝으로 내려간다).
/// 지금 방향이 아니라 프로그램된 방향이다: 왕복 루프가 되돌아오는 중이어도 같은 체제로 본다.
fn voice_loop_before_end_in_direction(v: &VoiceState) -> bool {
    let lp = v.sample_loop_0200 & VOICE_ADDRESS_MASK;
    let end = v.sample_end_0300 & VOICE_ADDRESS_MASK;
    if (v.wave_control_0000 & wc::REVERSE) != 0 {
        lp >= end
    } else {
        lp <= end
    }
}

/// 주소가 지금 내려가는 중인가 (거꾸로 비트와 방향 상태 비트의 XOR)
pub(super) fn voice_address_runs_reverse(v: &VoiceState) -> bool {
    ((v.wave_control_0000 & wc::REVERSE) != 0) != ((v.wave_control_0000 & wc::DIRECTION_STATE) != 0)
}

fn encode_voice_sample(v: &VoiceState, mantissa: u8, exponent: u8) -> u16 {
    if v.format != SampleFormat::FceDpcm {
        return mantissa as u16;
    }
    ((exponent as u16) << 8) | mantissa as u16
}

pub(super) fn decode_voice_delta(v: &VoiceState, encoded: u16) -> i32 {
    if v.format == SampleFormat::Ldpcm {
        let code = encoded as u8 as i8 as i32;
        let magnitude = code.unsigned_abs();
        let shift = magnitude >> 4;
        let expanded = if shift == 0 { magnitude & 0x0f } else { ((magnitude & 0x0f) + 0x10) << (shift - 1) };
        return ((expanded << 6) as i32).wrapping_mul(if code < 0 { -1 } else { 1 });
    }

    let mantissa = encoded as u8 as i8 as i32;
    let mut exponent = ((encoded >> 8) & 0x0f) as u32;
    if v.format == SampleFormat::FceDpcmExponent0 {
        exponent = 0;
    } else if exponent > 10 {
        // 예약된 FCE-DPCM 지수 11~15 는 아직 흉내 내지 않는다 (원본도 변화량 0).
        return 0;
    }
    mantissa.wrapping_mul((1u32 << exponent) as i32)
}

/// 3탭 보간. 누산값(18비트) x4 에 탭 세 개를 더하고 20비트로 돌려 감은 뒤 이득만큼 민다.
pub(super) fn interpolate_voice(v: &VoiceState, phase: u32) -> i32 {
    let ratio = ((phase & ADDRESS_PHASE_FRACTION_MASK) >> 7) as usize;
    let consumer = (phase >> 14) as usize;
    let mut extended: i64 = (sign_extend(v.dpcm_accumulator_0c00, 18) as i64) * 4;
    // 표본 형식은 목소리가 도는 내내 고정이라 탭마다 고르지 않고 한 번만 고른다.
    match v.format {
        SampleFormat::Ldpcm => {
            for tap in 0..3 {
                let delta = decode_voice_delta(v, v.wave_circular_buffer_0800[(consumer + tap) & 7]) as i64;
                let product = (INTERPOLATION[tap][ratio] as i64 * delta) >> 8;
                extended += (product * 4) >> 4;
            }
        }
        SampleFormat::FceDpcmExponent0 => {
            for tap in 0..3 {
                let mantissa = v.wave_circular_buffer_0800[(consumer + tap) & 7] as u8 as i8 as i64;
                let product = (INTERPOLATION[tap][ratio] as i64 * mantissa * 64) >> 8;
                extended += (product * 4) >> 10;
            }
        }
        SampleFormat::FceDpcm => {
            for tap in 0..3 {
                let encoded = v.wave_circular_buffer_0800[(consumer + tap) & 7];
                let mantissa = encoded as u8 as i8 as i64;
                let exponent = ((encoded >> 8) & 0x0f) as u32;
                // 예약 지수 11~15 는 보간에서도 뺀다.
                if exponent <= 10 {
                    let product = (INTERPOLATION[tap][ratio] as i64 * mantissa * 64) >> 8;
                    extended += (product * 4) >> (10 - exponent);
                }
            }
        }
    }

    let gain = (v.playback_state_config_1000 >> 3) & 3;
    let wrapped = sign_extend((extended as u32) & 0xf_ffff, 20);
    wrapped >> (3 - gain)
}

impl Regs {
    /// 이 목소리의 파형 버스가 16비트인가 (롬 칩 선택 설명자 비트 0)
    pub(super) fn voice_uses_16bit_wave_bus(&self, v: &VoiceState) -> bool {
        let chip_select = ((v.wave_control_0000 >> 4) & 7) as usize;
        (self.wave_rom_config[chip_select] & 1) != 0
    }

    pub(super) fn read_voice_wave_byte(&self, v: &VoiceState, address: u32, roms: &WaveRoms) -> u8 {
        let chip_select = ((v.wave_control_0000 >> 4) & 7) as usize;
        let cfg = &self.rom_cfg[chip_select];
        let bank = ((v.wave_control_0000 & 0x0f) as usize) >> cfg.voice_bank_shift;
        let mut voice_address = (address & VOICE_ADDRESS_MASK) as usize;
        if !self.voice_uses_16bit_wave_bus(v) && cfg.wide {
            voice_address &= !1usize;
        }
        let address = (bank << 20) | voice_address;
        match roms.cs[chip_select].get(address) {
            Some(b) => *b,
            None => 0,
        }
    }

    fn read_voice_sample_from_cache(&self, v: &VoiceState, address: u32, roms: &WaveRoms) -> u16 {
        let exponent_index = (address >> 4) & 3;
        let exponent = (v.wave_fetch_state_0400 >> (exponent_index * 4)) & 0x0f;
        encode_voice_sample(v, self.read_voice_wave_byte(v, address, roms), exponent as u8)
    }

    fn read_exponent_cache(&self, v: &VoiceState, address: u32, roms: &WaveRoms) -> u16 {
        if v.format != SampleFormat::FceDpcm {
            return 0;
        }
        let address = (address & !0x3f) >> 5;
        let low = self.read_voice_wave_byte(v, address, roms);
        let high = self.read_voice_wave_byte(v, address + 1, roms);
        (low as u16) | ((high as u16) << 8)
    }

    fn refresh_exponent_cache_after_advance(&self, v: &mut VoiceState, looped: bool, roms: &WaveRoms) {
        if !looped {
            let boundary = if voice_address_runs_reverse(v) { 0x3f } else { 0 };
            if (v.sample_current_0100 & 0x3f) != boundary {
                return;
            }
        }
        v.wave_fetch_state_0400 =
            (v.wave_fetch_state_0400 & 0x0f_0000) | self.read_exponent_cache(v, v.sample_current_0100, roms) as u32;
    }

    /// 주소를 한 칸 나아가게 하고, 루프로 되돌아갔으면 true. 루프 표지 사건도 여기서 일으킨다.
    pub(super) fn advance_voice_address(&mut self, vi: usize, v: &mut VoiceState) -> bool {
        let reverse = voice_address_runs_reverse(v);
        // SC-88 XP 에서 잰 것: 루프 표지는 가져오는 16비트 "낱말" 단위로 칸마다 검사한다. 루프 점이 든 낱말의 두 칸이 다 해당된다.
        let address = v.sample_current_0100 & VOICE_ADDRESS_MASK;
        let lp = v.sample_loop_0200 & VOICE_ADDRESS_MASK;
        let passed_loop_marker = if reverse { (address & !1) <= lp } else { (address | 1) >= lp };
        if passed_loop_marker {
            self.raise_voice_loop_marker_event(vi, v);
        }

        let direction_state = (v.wave_control_0000 & wc::DIRECTION_STATE) != 0;
        let boundary = if direction_state { v.sample_loop_0200 } else { v.sample_end_0300 };
        // 루프 점이 끝 뒤면 끝 낱말을 통째로(두 칸) 쓰고 나서 뛴다. 루프가 끝과 같거나 앞이면 끝 칸 자리에서 돌아간다.
        let whole_end_word =
            self.voice_uses_16bit_wave_bus(v) && !reverse && !direction_state && !voice_loop_at_or_before_end(v);
        let at_boundary = if whole_end_word {
            ((v.sample_current_0100 | 1) & VOICE_ADDRESS_MASK) == ((boundary | 1) & VOICE_ADDRESS_MASK)
                && (v.sample_current_0100 & 1) != 0
        } else {
            (v.sample_current_0100 & VOICE_ADDRESS_MASK) == (boundary & VOICE_ADDRESS_MASK)
        };
        if at_boundary {
            if (v.wave_control_0000 & wc::ALTERNATE_LOOP) != 0 {
                v.wave_control_0000 ^= wc::DIRECTION_STATE;
                return false;
            }
            if (v.sample_loop_0200 & VOICE_ADDRESS_MASK) == (v.sample_end_0300 & VOICE_ADDRESS_MASK) {
                return false;
            }
            v.sample_current_0100 = (if direction_state { v.sample_end_0300 } else { v.sample_loop_0200 }) & VOICE_ADDRESS_MASK;
            return true;
        }

        if reverse {
            v.sample_current_0100 = v.sample_current_0100.wrapping_sub(1) & VOICE_ADDRESS_MASK;
        } else {
            v.sample_current_0100 = v.sample_current_0100.wrapping_add(1) & VOICE_ADDRESS_MASK;
        }
        false
    }

    /// 생산자의 롬 접근 한 번 (SC-88 XP 에서 잰 것): 목소리 주소가 든 16비트 낱말(8비트 버스면 한 칸)을 `slot` 부터 FIFO 에 쓴다.
    /// 앞으로 가면 주소부터 낱말 끝까지, 거꾸로면 낱말 처음까지 준다. 홀수 칸에서 들어간 가져오기는 그 한 칸만 주고
    /// 다음 가져오기가 정렬된 낱말이 된다. 돌려주는 값은 FIFO 에 쓴 칸 수.
    fn fetch_voice_word(&mut self, vi: usize, v: &mut VoiceState, slot: usize, limit: usize, roms: &WaveRoms) -> usize {
        let reverse = voice_address_runs_reverse(v);
        let wide = self.voice_uses_16bit_wave_bus(v);
        let loop_before_end = voice_loop_before_end_in_direction(v);
        let end = v.sample_end_0300 & VOICE_ADDRESS_MASK;
        let parked = (v.sample_loop_0200 & VOICE_ADDRESS_MASK) == end;
        let mut cells = 0usize;
        while cells < limit {
            let address = v.sample_current_0100 & VOICE_ADDRESS_MASK;
            let last_cell_of_word =
                !wide || (loop_before_end && !(parked && address == end) && (((address & 1) != 0) != reverse));
            let past_end = wide && !loop_before_end && cells > 0 && (end & 1) == 0 && address == end.wrapping_add(1);
            // 루프 점이 끝 뒤이고 홀수 주소에서 시작한 쌍은, 둘째 칸이 롬 바이트가 아니라 가수 FB (첫 칸 주소의 지수 아래) 로 나온다.
            let odd_pair_second = wide && !loop_before_end && cells > 0 && (address & 1) == 0;
            let value: u16 = if past_end {
                v.wave_circular_buffer_0800[(slot + cells - 1) & 7]
            } else if odd_pair_second {
                let exponent = (v.wave_fetch_state_0400 >> ((((address.wrapping_sub(1)) >> 4) & 3) * 4)) & 0x0f;
                encode_voice_sample(v, 0xfb, exponent as u8)
            } else {
                self.read_voice_sample_from_cache(v, v.sample_current_0100, roms)
            };
            v.wave_circular_buffer_0800[(slot + cells) & 7] = value;
            let looped = self.advance_voice_address(vi, v);
            self.refresh_exponent_cache_after_advance(v, looped, roms);
            cells += 1;
            if last_cell_of_word || (looped && loop_before_end) || cells == 2 {
                break;
            }
        }
        cells
    }

    fn refill_voice_fifo(&mut self, vi: usize, v: &mut VoiceState, roms: &WaveRoms) {
        let pointer = ((v.wave_fetch_state_0400 >> 16) & 0x0f) as usize;
        let cells = self.fetch_voice_word(vi, v, pointer & 7, 2, roms);
        v.wave_fetch_state_0400 = ((((pointer + cells) & 0x0f) as u32) << 16) | (v.wave_fetch_state_0400 & 0xffff);
    }

    /// 루프 점이 끝 뒤인 16비트 미리 채우기: 낱말 네 번 가져오기. 끝이 든 낱말은 한 번 더 가져오고
    /// (끝 뒤 표본은 끝 표본으로 막음) 그다음 루프 점으로 뛴다. 평소 재생은 끝 낱말을 되풀이하지 않는다.
    fn preload_forward_loop_words(&mut self, vi: usize, v: &mut VoiceState, max_cells: usize, roms: &WaveRoms) -> usize {
        let lp = v.sample_loop_0200 & VOICE_ADDRESS_MASK;
        let end = v.sample_end_0300 & VOICE_ADDRESS_MASK;
        let mut pointer = v.sample_current_0100 & VOICE_ADDRESS_MASK;
        let mut block = pointer >> 6;
        let mut cells = 0usize;
        let mut entry = true;
        let mut replay = false;
        let mut replay_base = 0u32;
        let mut word = 0;
        while word < 4 && cells < max_cells {
            let base = if replay { replay_base } else { pointer & !1 };
            let holds_end = base <= end && end <= base + 1;
            let mut address = if entry { pointer } else { base };
            while address <= base + 1 && cells < max_cells {
                let read = if holds_end { address.min(end) } else { address };
                if (read >> 6) != block {
                    // 지수 캐시는 읽는 64바이트 덩어리를 따라간다
                    block = read >> 6;
                    v.sample_current_0100 = read;
                    self.refresh_exponent_cache_after_advance(v, true, roms);
                }
                if read >= lp {
                    self.raise_voice_loop_marker_event(vi, v);
                }
                let sample = self.read_voice_sample_from_cache(v, read, roms);
                v.wave_circular_buffer_0800[cells] = sample;
                cells += 1;
                address += 1;
            }
            entry = false;
            if replay {
                replay = false;
                pointer = lp;
                entry = true;
            } else if holds_end {
                replay = true;
                replay_base = base;
            } else {
                pointer += 2;
            }
            word += 1;
        }
        v.sample_current_0100 = pointer;
        if (pointer >> 6) != block {
            self.refresh_exponent_cache_after_advance(v, true, roms);
        }
        cells
    }

    /// 목소리 한 칸: 시작 단계(preload → initialize → starting)를 지나 running 에서 표본을 만든다.
    pub(super) fn step_voice_source(&mut self, vi: usize, v: &mut VoiceState, roms: &WaveRoms) -> StepResult {
        self.raise_voice_mute_event(vi, v);

        if v.phase == VoicePhase::Preload {
            // 뮤트 요청으로 시작한 목소리는 뮤트 상태가 서기 전에는 미리 채우지 않는다 (사건을 가리면 영영 시작 못 함).
            if (v.wave_control_0000 & (wc::MUTE_REQUEST | wc::MUTE_STATUS)) == wc::MUTE_REQUEST {
                v.phase = VoicePhase::Initialize;
                return StepResult::default();
            }
            if (v.wave_control_0000 & wc::LDPCM_FORMAT) != 0 {
                v.format = SampleFormat::Ldpcm;
            } else if (v.wave_control_0000 & wc::FCE_DPCM_EXPONENT0_OR_PRODUCER_LIVE) != 0 {
                v.format = SampleFormat::FceDpcmExponent0;
            } else {
                v.format = SampleFormat::FceDpcm;
            }

            // 원본 TODO: 롬 설명자 비트 1, 8비트 롬에서 16비트 가져오기, 재생 카운터가 0 이 아닌 시작, ldpcmProducerModifier 는
            // 아직 따로 흉내 내지 않고 보통 미리 채우기 길을 따른다.
            if (v.wave_control_0000 & wc::WAVE_ENGINE_HALT) == 0 {
                let reverse = voice_address_runs_reverse(v);
                let wide = self.voice_uses_16bit_wave_bus(v);
                // 미리 채우기는 16비트 버스에서 낱말 네 번(여덟 칸, 앞으로 가다 홀수 칸에서 시작하면 한 칸 적게, 거꾸로면 일곱 칸에 홀수 시작이면 한 칸 더)
                // 이고 8비트 버스에서는 일곱 칸. 호스트가 남긴 소비자 위치가 이를 제한한다 (위치 1~9 는 생산자 자리가 없음).
                let mut preload_count = v.wave_circular_buffer_0800.len() - 1;
                if wide {
                    preload_count = v.wave_circular_buffer_0800.len();
                    let consumer = (v.address_fraction_0e00 & 0x0f) as usize;
                    if consumer != 0 {
                        let available = if (consumer & 8) == 0 {
                            0
                        } else if reverse {
                            (consumer.wrapping_sub(9) | 1).wrapping_add((v.sample_current_0100 & 1) as usize)
                        } else {
                            consumer & 6
                        };
                        preload_count = preload_count.min(available);
                    }
                }

                if preload_count == 0 {
                    // 소비자 위치 1~9 는 생산자 자리를 남기지 않는다. 칩은 0x0400 을 그대로 두고 다음 시작까지 파형 길을 막힘으로 표시한다.
                    v.wave_control_0000 |= wc::PRODUCER_BLOCKED;
                } else {
                    // 12 사이클 목소리 칸 안에 지수 바이트 한두 쌍과 가수 읽기 최대 여덟 번이 든다.
                    v.wave_fetch_state_0400 = self.read_exponent_cache(v, v.sample_current_0100, roms) as u32;
                    let start = v.sample_current_0100 & VOICE_ADDRESS_MASK;
                    let lp = v.sample_loop_0200 & VOICE_ADDRESS_MASK;
                    let end = v.sample_end_0300 & VOICE_ADDRESS_MASK;
                    // 루프 점이 끝 뒤면 끝 낱말을 먼저 되풀이한다. 보통 루프(끝과 같거나 앞)는 순서대로 채운다.
                    if self.voice_uses_16bit_wave_bus(v)
                        && !reverse
                        && (v.wave_control_0000 & wc::ALTERNATE_LOOP) == 0
                        && lp > end
                        && start <= end
                    {
                        preload_count = self.preload_forward_loop_words(vi, v, preload_count, roms);
                    } else {
                        // 낱말이 감김(wrap)에 잘리면 첫 칸만 쓰고 미리 채우기가 끝난다.
                        let mut cells = 0usize;
                        let words = if wide { 4 } else { 7 };
                        let mut word = 0;
                        while word < words && cells < preload_count {
                            let before = v.sample_current_0100 & VOICE_ADDRESS_MASK;
                            let fetched = self.fetch_voice_word(vi, v, cells, preload_count - cells, roms);
                            cells += fetched;
                            let after = v.sample_current_0100 & VOICE_ADDRESS_MASK;
                            let wrapped = if reverse { after > before } else { after < before };
                            if fetched == 1 && wrapped && voice_loop_before_end_in_direction(v) {
                                break;
                            }
                            word += 1;
                        }
                        preload_count = cells;
                    }
                    // 미리 채우기는 센 칸만 쓴다. 그다음 칸은 첫 보충까지 원래 값을 지닌다 (홀수 시작, 거꾸로 시작, 감김에 잘린 경우).
                    v.wave_fetch_state_0400 = ((preload_count as u32) << 16) | (v.wave_fetch_state_0400 & 0xffff);
                    // 생산자가 미리 채우기를 마친 뒤에야 칩이 이 표지를 얹는다.
                    v.wave_control_0000 |= wc::FCE_DPCM_EXPONENT0_OR_PRODUCER_LIVE;
                }
            }

            v.phase = VoicePhase::Initialize;
            return StepResult::default();
        }

        if v.phase == VoicePhase::Initialize {
            let pitch = v.pitch_current_1b00;
            let tvf_f = v.tvf_f_current_1c00;
            if v.pitch_ramp_1700 == 0x04005 && v.pitch_destination_1200 == v.pitch_current_1b00 {
                v.pitch_current_1b00 &= !RAMP_ACKNOWLEDGE;
            }
            if v.tvf_f_ramp_1800 == 0x04005 && v.tvf_f_destination_1300 == v.tvf_f_current_1c00 {
                v.tvf_f_current_1c00 &= !RAMP_ACKNOWLEDGE;
            }
            if v.amp_ramp_1a00 == 0x04005 && v.amp_destination_1500 == v.amp_current_1e00 {
                v.amp_current_1e00 &= !RAMP_ACKNOWLEDGE;
            }
            v.pitch_increment_0d00 = decode_pitch(pitch);
            v.tvf_f_coefficient_2200 = decode_tvf_coefficient(tvf_f);
            let pitch_target = v.pitch_destination_1200 & !RAMP_ACKNOWLEDGE;
            if (v.pitch_ramp_1700 & RAMP_HOLD) == 0
                && (((self.sample_clock >> 3) as u32) & ramp_divider_mask(v.pitch_ramp_1700)) == 0
                && v.pitch_current_1b00 != pitch_target
            {
                let curve = v.pitch_ramp_1700 & RAMP_CURVE_MASK;
                let parity = (((self.sample_clock >> 3) ^ 1) & 1) as u8;
                if curve == 0x04000 {
                    let step = calculate_linear_ramp_step(v.pitch_current_1b00, pitch_target, v.pitch_ramp_1700);
                    step_linear_ramp(&mut v.pitch_current_1b00, pitch_target, step, parity);
                } else {
                    step_log_ramp(&mut v.pitch_current_1b00, pitch_target, v.pitch_ramp_1700, 1, parity);
                }
            }
            v.playback_state_config_1000 = PLAYBACK_STARTING | (v.playback_state_config_1000 & 0x1f);
            v.phase = VoicePhase::Starting;
            return StepResult::default();
        }

        if v.phase == VoicePhase::Starting {
            let target = v.tvf_f_destination_1300 & !RAMP_ACKNOWLEDGE;
            if (v.tvf_f_ramp_1800 & RAMP_HOLD) == 0
                && (((self.sample_clock >> 3) as u32) & ramp_divider_mask(v.tvf_f_ramp_1800)) == 0
                && v.tvf_f_current_1c00 != target
            {
                let curve = v.tvf_f_ramp_1800 & RAMP_CURVE_MASK;
                let parity = (((self.sample_clock >> 3) ^ 1) & 1) as u8;
                if curve == 0x04000 {
                    let step = calculate_linear_ramp_step(v.tvf_f_current_1c00, target, v.tvf_f_ramp_1800);
                    step_linear_ramp(&mut v.tvf_f_current_1c00, target, step, parity);
                } else {
                    step_log_ramp(&mut v.tvf_f_current_1c00, target, v.tvf_f_ramp_1800, 1, parity);
                }
            }
            v.playback_state_config_1000 = PLAYBACK_RUNNING | (v.playback_state_config_1000 & 0x1f);
            v.phase = VoicePhase::Running;
            return StepResult::default();
        }

        if v.phase != VoicePhase::Running {
            return StepResult::default();
        }

        let playback_counter = (v.playback_state_config_1000 + 1) & 7;
        v.playback_state_config_1000 = PLAYBACK_RUNNING | (v.playback_state_config_1000 & 0x18) | playback_counter;
        if (v.wave_control_0000 & (wc::WAVE_ENGINE_HALT | wc::PRODUCER_BLOCKED)) != 0
            || (v.wave_control_0000 & (wc::MUTE_REQUEST | wc::MUTE_STATUS)) == wc::MUTE_REQUEST
        {
            if playback_counter == 6 {
                v.pitch_increment_0d00 = decode_pitch(v.pitch_current_1b00);
            }
            self.step_voice_ramps(vi, v);
            // 뮤트·정지한 목소리는 생산자만 멈춘다. 필터와 TVA 는 얼어붙은 위상의 표본으로 계속 돌아, 믹서 칸이
            // 스무 프레임쯤에 걸쳐 그 입력에 대한 필터 응답으로 자리 잡고 매 프레임 그것을 받는다.
            if (v.wave_control_0000 & (wc::WAVE_ENGINE_HALT | wc::MUTE_STATUS)) != 0 {
                return StepResult {
                    sample: interpolate_voice(v, unpack_address_phase(v.address_fraction_0e00)),
                    filter_due: true,
                };
            }
            return StepResult::default();
        }

        let phase = unpack_address_phase(v.address_fraction_0e00);
        // RAM M 은 보간 읽기 셋, DPCM 읽기 최대 넷, 생산자 쓰기 최대 넷을 본다.
        let interpolated_sample = interpolate_voice(v, phase);
        // 읽을 수 있는 0x0e00 아래 Q16 비트는 칩 전체 네 프레임 위상으로 순서 디더링된다. 문턱 순서는 표본 시계의
        // 아래 두 비트를 뒤집은 0,2,1,3 이다 (SC-88 XP 에서 프레임 단위로 일치 확인).
        let dither_phase = (self.sample_clock & 3) as u8;
        let phase_increment =
            (v.pitch_increment_0d00 >> 2) + u32::from((v.pitch_increment_0d00 & 3) > reverse_two_bits(dither_phase) as u32);
        let next_phase = phase + phase_increment;
        v.address_fraction_0e00 = pack_address_phase(next_phase & ADDRESS_PHASE_MASK);

        let cell_count = (next_phase >> 14) - (phase >> 14);
        let consumer = (phase >> 14) as usize;
        for cell in 0..cell_count as usize {
            let delta = decode_voice_delta(v, v.wave_circular_buffer_0800[(consumer + cell) & 7]);
            v.dpcm_accumulator_0c00 = v.dpcm_accumulator_0c00.wrapping_add(delta as u32) & DPCM_MASK;
        }

        if self.voice_uses_16bit_wave_bus(v) {
            // 생산자는 소비자 걸음이 아니라 "여유"를 따라 채운다: FIFO 에 한 낱말 들어갈 자리가 있는 동안 가져오고,
            // 소비자보다 앞선 포인터는 여덟 칸 중 많아야 여섯. 쌍 경계를 지날 때마다 한 번 채우는 "걸음" 규칙은
            // 채울 때마다 두 칸이 나올 때만 맞고, 홀수 루프 점으로 뛴 한 칸짜리 낱말 뒤에는 루프마다 한 칸씩 어긋난다.
            for _ in 0..4 {
                let pointer = (v.wave_fetch_state_0400 >> 16) & 0x0f;
                if (pointer.wrapping_sub(next_phase >> 14) & 0x0f) > 6 {
                    break;
                }
                self.refill_voice_fifo(vi, v, roms);
            }
        } else {
            for _ in 0..cell_count {
                self.refill_voice_fifo(vi, v, roms);
            }
        }
        if playback_counter == 6 {
            v.pitch_increment_0d00 = decode_pitch(v.pitch_current_1b00);
        }
        self.step_voice_ramps(vi, v);
        StepResult { sample: interpolated_sample, filter_due: true }
    }
}

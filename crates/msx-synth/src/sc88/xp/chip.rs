// made in Kim.T.W. 수정일 : 2026-12-10
//! XP 한 프레임(표본 하나) 진행 — 사건(인터럽트) 처리, 다섯 램프, 필터, TVA, 믹서.
//!
//! 원본: gearmulator `ronaldo/custom_chips/xp/xp.cpp` (GPL-3.0). 원본의 호스트 콜백은 없고,
//! 인터럽트 선은 [`Xp::irq_level`]·[`Xp::take_irq_change`] 로 읽는다.

use super::common::*;
use super::dsp::{iram3_partition_count, MixerSend, StepRequest};
use super::{filter_config as fc, irq_reason as reason, wave_control as wc, Regs, VoicePhase, VoiceState, WaveRoms, Xp};
use super::voice::StepResult;

/// 램프 한 가족의 필드 묶음 (서비스 한 번에 필요한 것)
struct RampFamily<'a> {
    control: &'a mut u32,
    current: &'a mut u32,
    destination: &'a mut u32,
    /// 선형 걸음 레지스터 (없는 가족은 `None`)
    step: Option<&'a mut u32>,
    reason: u8,
    /// TVF-Q 는 4, 나머지는 1
    quantum: u32,
    /// TVF-F 와 앰프의 선형 곡선은 마지막 걸음 서비스에서 바로 끝을 알린다
    linear_reports_in_service: bool,
}

impl Regs {
    /// 사건 하나를 받아들인다. 선이 이미 서 있거나 이번 걸음에 이미 하나 받았으면 막힘으로 표시하고 false.
    fn accept_voice_event(&mut self, vi: usize, reason: u8) -> bool {
        if self.interrupt || self.irq_event_accepted_this_step {
            self.irq_blocked_event = true;
            return false;
        }
        self.irq_event_accepted_this_step = true;
        self.irq_status = ((vi as u16) << 8) | reason as u16;
        // 호스트의 확인(acknowledge)은 표본 프레임 걸음 사이에 일어난다고 본다. 여기서 다시 시도한 생산자는
        // 나중 서비스이므로 레벨 인터럽트를 다시 세운다.
        self.interrupt = true;
        true
    }

    pub(super) fn raise_voice_loop_marker_event(&mut self, vi: usize, v: &mut VoiceState) {
        if (v.wave_control_0000 & wc::LOOP_EVENT_INHIBIT) != 0 {
            return;
        }
        if (v.wave_control_0000 & wc::IRQ_ENABLE) == 0 || (self.irq_config_mask & (1 << 5)) == 0 {
            return;
        }
        // SC-88 XP 에서 잰 것: 왕복 루프에서 이유 6 을 고르면 표지가 전혀 안 선다. 왕복이 아니면 일반 루프처럼 이유 5.
        if (v.wave_control_0000 & (wc::ALTERNATE_LOOP | wc::LOOP_REASON6)) == (wc::ALTERNATE_LOOP | wc::LOOP_REASON6) {
            return;
        }
        let why = if (v.wave_control_0000 & wc::LOOP_REASON6) != 0 {
            reason::ALTERNATE_PLAYBACK_MARKER
        } else {
            reason::PLAYBACK_MARKER
        };
        let event = ((vi as u16) << 8) | why as u16;
        // 이미 인터럽트를 가진 목소리의 연속 표지는 그 사건에 합쳐지며 두 단계 표지만 나아간다. 다른 목소리의 표지는 막힌다.
        if !(self.interrupt && self.irq_status == event) && !self.accept_voice_event(vi, why) {
            return;
        }
        // 생산자의 두 단계 표지: 처음 해당되면 비트 17, 다음에는 비트 16 이 서서 더 이상 사건을 막는다.
        v.wave_control_0000 |= if (v.wave_control_0000 & wc::LOOP_MARKER_FIRST_STAGE) != 0 {
            wc::LOOP_EVENT_INHIBIT
        } else {
            wc::LOOP_MARKER_FIRST_STAGE
        };
    }

    fn raise_voice_ramp_terminal_event(&mut self, vi: usize, control: &mut u32, why: u8) {
        // 비트 16 이 그 램프의 끝 사건을 무장시킨다 (TVF-Q/TVF-F/음높이/앰프변조/앰프 = 0/1/2/3/4). 전달하면 비트 17 이 서고 그 램프가 멈춘다.
        if (*control & RAMP_EVENT_ARM) == 0 || (self.irq_config_mask & (1u16 << why)) == 0 {
            return;
        }
        if !self.accept_voice_event(vi, why) {
            return;
        }
        *control |= RAMP_HOLD;
    }

    pub(super) fn raise_voice_mute_event(&mut self, vi: usize, v: &mut VoiceState) {
        if (v.wave_control_0000 & (wc::MUTE_REQUEST | wc::MUTE_STATUS)) != wc::MUTE_REQUEST {
            return;
        }
        // 뮤트 요청은 목소리의 IRQ 허용과 상관없이 사건을 일으키고 전달되면 상태를 세운다. 가려진 사건은 상태를 못 세우고 목소리도 시작 못 한다.
        if (self.irq_config_mask & (1u16 << reason::MUTE_TRANSITION)) == 0 {
            return;
        }
        if !self.accept_voice_event(vi, reason::MUTE_TRANSITION) {
            return;
        }
        v.wave_control_0000 |= wc::MUTE_STATUS;
    }

    /// 램프 다섯 중 하나의 자기 칸 서비스. SC-88 XP 에서 가족마다 잰 규칙:
    /// - 선형 램프만 첫 서비스에서 목적지를 확인하고 걸음을 잡는다 (잡고 있어도). 앰프변조·TVF-Q 는 걸음 레지스터가 없어 확인하지 않는다.
    /// - 잡힌(hold) 램프는 아무것도 안 한다.
    /// - 끝 검사는 칸마다 서비스 분주기 앞에서 한다: 로그 곡선(모든 가족)과 음높이 선형은 목표에 닿은 서비스의 다음 칸에서 알리고,
    ///   TVF-F·앰프의 선형은 마지막 걸음 서비스 안에서 알린다.
    /// - 반올림은 서비스마다 번갈아 가고 (서비스 횟수 = 카운터를 간격만큼 민 값), TVF-Q 는 4 단위로 걸으며 반 단위 보정이 고정이다.
    fn service_log_linear_ramp(&mut self, vi: usize, ramp: RampFamily, counter: u64) {
        let RampFamily { control, current, destination, step, reason, quantum, linear_reports_in_service } = ramp;
        let pending = (*destination & RAMP_ACKNOWLEDGE) == 0;
        let target =
            if quantum == 4 { ((*destination & !RAMP_ACKNOWLEDGE) << 2) & RAMP_SCRATCH_MASK } else { *destination & !RAMP_ACKNOWLEDGE };
        let linear = step.is_some() && (*control & RAMP_CURVE_MASK) == 0x04000;
        if pending && linear {
            *destination |= RAMP_ACKNOWLEDGE;
            if let Some(s) = step {
                *s = calculate_linear_ramp_step(*current, target, *control);
            }
            return;
        }
        if (*control & RAMP_HOLD) != 0 {
            return;
        }
        if !(linear && linear_reports_in_service) && *current == target {
            self.raise_voice_ramp_terminal_event(vi, control, reason);
            return;
        }
        if ((counter as u32) & ramp_divider_mask(*control)) != 0 {
            return;
        }
        let parity = if quantum == 4 { 0u8 } else { ((ramp_service_count(*control, counter) ^ 1) & 1) as u8 };
        if linear {
            if let Some(s) = step {
                step_linear_ramp(current, target, *s, parity);
            }
            if linear_reports_in_service && *current == target {
                self.raise_voice_ramp_terminal_event(vi, control, reason);
            }
        } else {
            step_log_ramp(current, target, *control, quantum, parity);
        }
    }

    /// 재생 카운터(1000 의 아래 3비트)가 이 목소리의 램프 서비스 하나를 고른다:
    /// 홀수는 앰프, 짝수 0·2·4·6 은 앰프변조·TVF-Q·TVF-F·음높이.
    pub(super) fn step_voice_ramps(&mut self, vi: usize, v: &mut VoiceState) {
        let playback_counter = (v.playback_state_config_1000 & 7) as u8;
        let slow_counter = self.sample_clock >> 3;
        let amp_counter = self.sample_clock >> 1;

        match playback_counter {
            6 => {
                // 음높이
                let target = v.pitch_destination_1200 & !RAMP_ACKNOWLEDGE;
                if (v.pitch_destination_1200 & RAMP_ACKNOWLEDGE) == 0 || v.pitch_current_1b00 != target {
                    v.pitch_increment_0d00 = decode_pitch(v.pitch_current_1b00);
                }
                self.service_log_linear_ramp(
                    vi,
                    RampFamily {
                        control: &mut v.pitch_ramp_1700,
                        current: &mut v.pitch_current_1b00,
                        destination: &mut v.pitch_destination_1200,
                        step: Some(&mut v.pitch_step_2400),
                        reason: reason::PITCH_TERMINAL,
                        quantum: 1,
                        linear_reports_in_service: false,
                    },
                    slow_counter,
                );
                return;
            }
            0 => {
                // 앰프 변조
                self.service_log_linear_ramp(
                    vi,
                    RampFamily {
                        control: &mut v.amp_mod_ramp_1900,
                        current: &mut v.amp_mod_current_1d00,
                        destination: &mut v.amp_mod_destination_1400,
                        step: None,
                        reason: reason::AMP_MOD_TERMINAL,
                        quantum: 1,
                        linear_reports_in_service: false,
                    },
                    slow_counter,
                );
                return;
            }
            2 => {
                // TVF-Q
                self.service_log_linear_ramp(
                    vi,
                    RampFamily {
                        control: &mut v.tvf_q_ramp_1600,
                        current: &mut v.tvf_q_current_2100,
                        destination: &mut v.tvf_q_destination_1100,
                        step: None,
                        reason: reason::TVF_Q_TERMINAL,
                        quantum: 4,
                        linear_reports_in_service: false,
                    },
                    slow_counter,
                );
                return;
            }
            4 => {
                // TVF-F: 계수는 이 서비스에서 걸음 "앞"의 현재값으로 풀고 (0x2200 은 이전 현재값의 풀이를 읽는다), 프레임의 다른 곳에서는 풀지 않는다.
                v.tvf_f_coefficient_2200 = decode_tvf_coefficient(v.tvf_f_current_1c00);
                self.service_log_linear_ramp(
                    vi,
                    RampFamily {
                        control: &mut v.tvf_f_ramp_1800,
                        current: &mut v.tvf_f_current_1c00,
                        destination: &mut v.tvf_f_destination_1300,
                        step: Some(&mut v.tvf_f_step_2500),
                        reason: reason::TVF_F_TERMINAL,
                        quantum: 1,
                        linear_reports_in_service: true,
                    },
                    slow_counter,
                );
                return;
            }
            1 | 3 | 5 | 7 => {}
            _ => return,
        }

        // 앰프 칸은 들어온 현재값으로 이득을 내놓고 나서 앰프를 나아가게 한다. 그래서 앰프 변조는 다음 표본에 0x2300 에 보이고,
        // 앰프 자체는 그곳에서 앰프 칸 하나(표본 둘) 만큼 늦다.
        v.combined_amp_2300 = combine_amp(v);
        let curve = ((v.amp_ramp_1a00 & RAMP_CURVE_MASK) >> 14) as u8;
        let held = (v.amp_ramp_1a00 & RAMP_HOLD) != 0;
        let tick_due = ((amp_counter as u32) & ramp_divider_mask(v.amp_ramp_1a00)) == 0;
        // 줄기(trunk) 진입은 잡히지 않은 곡선 2 제어 쓰기의 몫이다. 나중의 목적지 쓰기는 다시 들어가지 않는다.
        if v.amp_curve2_entry_pending {
            // 현재의 절반에서 비트 1·2 를 지운 값 (진입 현재값 1FE72, 1FCEE, 1FB6F, 1F9F6, 1F599 에서 FF39, FE75, FDB5, FCF9, FACD 로 확인).
            v.amp_destination_1500 = ((v.amp_current_1e00 >> 3) << 2) | RAMP_ACKNOWLEDGE;
            // 진입 칸이 그 자체로 서비스이고(분주 0 이면 매 칸, 그 위는 분주 주기마다 두 프레임 창) 램프가 안 잡혔을 때만 누산을 0 으로 한다.
            // 아니면 누산이 남아 첫 서비스가 속도로 쓰고 -1 보초값으로 조향한다.
            if !held && tick_due {
                v.amp_step_2600 = 0;
            }
            v.amp_curve2_entry_pending = false;
            return;
        }
        if curve < 2 {
            // 앰프 반올림은 목소리가 아니라 칩 자신의 앰프 카운터 서비스마다 번갈아 간다 (호스트 프레임 둘을 더 앞두고 시작하면 뒤집힘).
            self.service_log_linear_ramp(
                vi,
                RampFamily {
                    control: &mut v.amp_ramp_1a00,
                    current: &mut v.amp_current_1e00,
                    destination: &mut v.amp_destination_1500,
                    step: Some(&mut v.amp_step_2600),
                    reason: reason::AMP_TERMINAL,
                    quantum: 1,
                    linear_reports_in_service: true,
                },
                amp_counter,
            );
            return;
        }

        // 줄기 (곡선 2 쓰기는 쓴 때부터 곡선 3 으로 읽힌다). 잡힌 램프는 누산을 그대로 둔다. 끝 검사는 앰프 칸마다 서비스 분주기 앞에서 하고,
        // 0 에서 잡히면 램프가 끝난 것이므로 칸마다 알린다 (조용한 목소리에 가한 해제, 첫 알림이 막혔던 목소리도 호스트에 닿게). 0 검사는 절반값이라 1 도 0 으로 센다.
        // 알림 자체는 아무것도 건드리지 않고 전달의 잡기는 다음 칸부터 듣는다: 알리는 칸에 닿은 서비스는 그대로 돈다.
        if held {
            return;
        }
        if (v.amp_current_1e00 >> 1) == 0 {
            self.raise_voice_ramp_terminal_event(vi, &mut v.amp_ramp_1a00, reason::AMP_TERMINAL);
        }
        if !tick_due {
            return;
        }
        // 현재를 0 으로 데려오는 서비스는 여느 서비스처럼 조향하고 알리지 않는다. 다음 칸이 알리고, 0 에서의 서비스는 0 경계 걸음을 쓴다
        // (속도 먼저라 1 이 보초값으로 0 에 닿고, 음수 속도는 서비스마다 비율만큼 감속, 0 이나 양수 속도는 -1 보초값으로 바뀜). 전달의 잡기가 누산을 얼릴 때까지.
        let parity = ((ramp_service_count(v.amp_ramp_1a00, amp_counter) ^ 1) & 1) as i32;
        let rate = (v.amp_ramp_1a00 & RAMP_RATE_MASK) as i32;
        let accumulator = sign_extend(v.amp_step_2600, 20);
        let previous = v.amp_current_1e00;
        let mut next = previous as i64 + ((accumulator + parity) >> 1) as i64;
        if next < 0 || next > RAMP_FIELD_MASK as i64 {
            next = 0;
        }
        v.amp_current_1e00 = next as u32;
        if (previous >> 1) == 0 {
            let value = if accumulator < 0 { (accumulator as i64 + rate as i64).min(-1) } else { -1 };
            v.amp_step_2600 = (value as u32) & RAMP_SCRATCH_MASK;
            return;
        }
        // 줄기 램프는 위쪽으로 조향하지 않는다. 문턱 위에서는 누산이 비율만큼 감속하고 아래에서는 가속하며, 어느 쪽이든 -1 보초값으로 막혀서
        // 문턱 아래로 내려가는 램프는 돌아 감기지 않고 0 으로 기어간다.
        let threshold = v.amp_destination_1500 & !RAMP_ACKNOWLEDGE;
        let steered = if previous > threshold { accumulator - rate } else { accumulator + rate };
        v.amp_step_2600 = ((steered as i64).min(-1) as u32) & RAMP_SCRATCH_MASK;
    }
}

/// 샹벌린 필터 한 걸음. 두 계수는 부호 없는 Q19, 연산마다 부호 있는 24비트 상태 영역에서 따로 포화한다.
/// 계수 곱은 0 쪽으로 버리고 (음수에서 산술 밀기와 1 다름), 곱셈기는 각 계수의 위 16비트만 쓴다 (아래 4비트는 곱에 닿지 않음).
pub(super) fn step_voice_filter(v: &mut VoiceState, input: i32, mode: u32) -> i32 {
    let old_bp = sign_extend(v.filter_bp_2800, 24);
    let old_lp = sign_extend(v.filter_lp_2900, 24);
    let frequency = v.tvf_f_coefficient_2200 & RAMP_SCRATCH_MASK;
    let damping = v.tvf_q_current_2100 & RAMP_SCRATCH_MASK;

    let multiply = |value: i32, coefficient: u32| -> i64 { (value as i64 * (coefficient & !0xf) as i64) / (1i64 << 19) };
    let next_lp = saturate_signed24(old_lp as i64 + multiply(old_bp, frequency)) as i64;
    // 하이패스 중간값은 -800000 이 아니라 -7FFFFF 로 대칭 포화한다 (레일에서 잰 것).
    let high_pass =
        (input as i64 - next_lp - multiply(old_bp, damping)).clamp(-((1i64 << 23) - 1), (1i64 << 23) - 1) as i32;
    let next_bp = saturate_signed24(old_bp as i64 + multiply(high_pass, frequency));
    v.filter_lp_2900 = (next_lp as u32) & FILTER_MASK;
    v.filter_bp_2800 = (next_bp as u32) & FILTER_MASK;

    match mode & 3 {
        0 => next_lp as i32,
        1 => next_bp,
        2 => high_pass,
        _ => saturate_signed24(high_pass as i64 - next_lp),
    }
}

pub(super) fn apply_tva(v: &VoiceState, input: i32) -> i32 {
    let gain = (v.tva_gain_2700 as u32) << 4;
    saturate_signed24((input as i64 * gain as i64) / (1i64 << 19))
}

fn add24(a: i32, b: i32) -> i32 {
    saturate_signed24(a as i64 + b as i64)
}

fn boost16(value: i32, booster: u32) -> i32 {
    saturate_signed16(value as i64 * (1i64 << booster))
}

/// 변조기만 부호 있는 Q15 로 자르고, 반송파는 필터의 24비트 영역을 지킨다 (그래서 링 변조가 큰 이득 신호를 16비트로 눌러 버리지 않는다).
fn ring(modulator: i32, carrier: i32) -> i32 {
    saturate_signed24((saturate_signed16(modulator as i64) as i64 * carrier as i64) / (1i64 << 15))
}

/// 짝지은 두 목소리의 필터 (구조 1~9). 합은 24비트 신호 영역에 두고 부스터와 링 변조만 16비트로 자른다.
pub(super) fn step_paired_voice_filter(owner: &mut VoiceState, partner: &mut VoiceState, owner_input: i32, partner_input: i32) {
    let structure = ((owner.filter_config_2000 & fc::STRUCTURE_MASK) >> 12) + 1;
    let owner_mode = (owner.filter_config_2000 & fc::MODE_MASK) >> 10;
    let partner_mode = (owner.filter_config_2000 & fc::PAIRED_SECOND_MODE_MASK) >> 8;
    let booster = (owner.filter_config_2000 & fc::BOOSTER_MASK) >> 6;

    let output = match structure {
        2 => {
            let a = add24(apply_tva(owner, owner_input), partner_input);
            let o = step_voice_filter(owner, a, owner_mode);
            step_voice_filter(partner, o, partner_mode)
        }
        3 => {
            let a = add24(apply_tva(owner, owner_input), partner_input);
            let o = boost16(step_voice_filter(owner, a, owner_mode), booster);
            step_voice_filter(partner, o, partner_mode)
        }
        4 => {
            let a = boost16(add24(apply_tva(owner, owner_input), partner_input), booster);
            let o = step_voice_filter(owner, a, owner_mode);
            step_voice_filter(partner, o, partner_mode)
        }
        5 => {
            let a = ring(apply_tva(owner, owner_input), partner_input);
            let o = step_voice_filter(owner, a, owner_mode);
            step_voice_filter(partner, o, partner_mode)
        }
        6 => {
            let a = add24(ring(apply_tva(owner, owner_input), partner_input), partner_input);
            let o = step_voice_filter(owner, a, owner_mode);
            step_voice_filter(partner, o, partner_mode)
        }
        7 => {
            let f = step_voice_filter(owner, owner_input, owner_mode);
            let r = ring(apply_tva(owner, f), partner_input);
            step_voice_filter(partner, r, partner_mode)
        }
        8 => {
            let f = step_voice_filter(owner, owner_input, owner_mode);
            let r = add24(ring(apply_tva(owner, f), partner_input), partner_input);
            step_voice_filter(partner, r, partner_mode)
        }
        9 => {
            let f = step_voice_filter(owner, owner_input, owner_mode);
            let fp = step_voice_filter(partner, partner_input, partner_mode);
            ring(apply_tva(owner, f), fp)
        }
        10 => {
            let fp = step_voice_filter(partner, partner_input, partner_mode);
            let f = step_voice_filter(owner, owner_input, owner_mode);
            add24(ring(apply_tva(owner, f), fp), fp)
        }
        _ => 0,
    };

    owner.filter_output_2a00 = (apply_tva(partner, output) as u32) & FILTER_MASK;
    partner.filter_output_2a00 = 0;
}

/// 0x2700 TVA 이득은 프레임의 TVA 곱셈 앞에서 갱신된다. 시작(starting) 단계부터 매끄럽게 하고, 미리 채우기·초기화 단계는 펌웨어가 심은 값을 지닌다.
/// 한 프레임에 간격의 여덟 분의 일을 반 내림으로 메운다: 이득은 더 높은 목표에 4 모자라게, 더 낮은 목표에 3 위에서 멈춘다 (0 → 1933 은 192F, → 0 은 3).
pub(super) fn step_tva_gain(v: &mut VoiceState) {
    let gain = v.tva_gain_2700 as i32;
    let target = ((v.combined_amp_2300 & RAMP_SCRATCH_MASK) >> 4) as i32;
    v.tva_gain_2700 = (gain + (((target - gain) * 2 + 7) >> 4)) as u16;
}

fn update_tva_before_audio(v: &mut VoiceState) {
    // 리셋에 잡힌 목소리는 펌웨어가 심은 TVA 이득을 그대로 지닌다 (백 프레임을 잡아도, 늦게 시작해도 칩이 깎지 않는다).
    if v.reset_released && (v.phase == VoicePhase::Starting || v.phase == VoicePhase::Running) {
        step_tva_gain(v);
    }
}

impl Xp {
    /// 한 프레임의 목소리 단계: 프레임 하나를 통째로 커밋한다. 켜진 목소리마다 DSP 칸 넷(3 마스터 클록씩)을 쓰므로
    /// 64 목소리 설정은 768 마스터 클록이다. 믹서는 목소리 칸이 0x2a00 을 덮어쓰기 전에 앞 프레임의 값을 먹는다.
    pub(super) fn prepare_sample(&mut self, roms: &WaveRoms) {
        self.regs.irq_event_accepted_this_step = false;
        self.regs.irq_blocked_event = false;
        let voice_count = (((self.regs.highest_voice & 0x3f) as usize) + 1).min(super::MAX_VOICES);
        self.frame_voices = voice_count;
        self.prepare_mixer(voice_count);

        let mut i = 0usize;
        while i < voice_count {
            let structure = (self.voices[i].filter_config_2000 & fc::STRUCTURE_MASK) >> 12;
            let paired = (i & 1) == 0
                && i + 1 < voice_count
                && (self.voices[i].filter_config_2000 & fc::PAIR_ROLE) != 0
                && (1..=9).contains(&structure);
            if paired {
                let (lo, hi) = self.voices.split_at_mut(i + 1);
                let voice = &mut lo[i];
                let partner = &mut hi[0];
                let mut owner_step = StepResult::default();
                let mut partner_step = StepResult::default();
                if voice.reset_released {
                    update_tva_before_audio(voice);
                    owner_step = self.regs.step_voice_source(i, voice, roms);
                } else {
                    voice.filter_bp_2800 = 0;
                    voice.filter_lp_2900 = 0;
                    voice.filter_output_2a00 = 0;
                }
                if partner.reset_released {
                    update_tva_before_audio(partner);
                    partner_step = self.regs.step_voice_source(i + 1, partner, roms);
                } else {
                    partner.filter_bp_2800 = 0;
                    partner.filter_lp_2900 = 0;
                    partner.filter_output_2a00 = 0;
                }
                if owner_step.filter_due || partner_step.filter_due {
                    step_paired_voice_filter(
                        voice,
                        partner,
                        if owner_step.filter_due { owner_step.sample } else { 0 },
                        if partner_step.filter_due { partner_step.sample } else { 0 },
                    );
                }
                i += 1;
            } else {
                let voice = &mut self.voices[i];
                if voice.reset_released {
                    update_tva_before_audio(voice);
                    let result = self.regs.step_voice_source(i, voice, roms);
                    if result.filter_due {
                        let mode = (voice.filter_config_2000 & fc::MODE_MASK) >> 10;
                        let filtered = step_voice_filter(voice, result.sample, mode);
                        voice.filter_output_2a00 = (apply_tva(voice, filtered) as u32) & FILTER_MASK;
                    }
                } else {
                    voice.filter_bp_2800 = 0;
                    voice.filter_lp_2900 = 0;
                    voice.filter_output_2a00 = 0;
                }
            }
            i += 1;
        }

        let dsp_running = (self.regs.dsp_control & 4) != 0;
        if dsp_running && (self.regs.sample_clock & 1) != 0 {
            let partitions = iram3_partition_count(self.regs.serial_audio_config[1]);
            self.dsp.step_iram3_ramps(&self.regs.iram3_ramp_rates, partitions, (self.regs.sample_clock >> 1) as u8);
        }
    }

    pub(super) fn dsp_step_request(&self) -> StepRequest {
        StepRequest {
            execute_program: (self.regs.dsp_control & 4) != 0,
            serial_input_enabled: (self.regs.dsp_control & 2) != 0,
            serial_audio0_config: self.regs.serial_audio_config[0],
            serial_audio1_config: self.regs.serial_audio_config[1],
            serial_output_enabled: (self.regs.dsp_control & 3) == 3,
            execution_slots: self.frame_voices * 4,
        }
    }

    pub(super) fn finish_sample(&mut self) {
        self.regs.sample_clock += 1;
        self.update_interrupt_line();
    }

    /// 한 프레임에 필요한 믹서 보내기를 계산해 `frame` 에 채운다. IRAM1/2 는 믹서의 핑퐁 표본 쪽이다.
    /// 목적지는 이번 프레임의 첫 보내기에서만 지워지므로 레벨 0 보내기도 0 을 쓰고, 어디에도 안 가리킨 IRAM 칸은 값을 지닌다.
    pub(super) fn prepare_mixer(&mut self, voice_count: usize) {
        self.dsp.begin_mixer_frame();
        for vi in 0..voice_count {
            let voice = &self.voices[vi];
            let output = sign_extend(voice.filter_output_2a00, 24);
            let sends = &mut self.frame[vi];
            if output == 0 {
                // 조용한 목소리도 목적지를 차지한다 (프레임의 첫 보내기가 칸을 지운다). 합에는 아무것도 더하지 않는다.
                for send_index in 0..4 {
                    let destination = (voice.mixer_3a00[send_index] & MIXER_DESTINATION_MASK) as usize;
                    sends[send_index] = MixerSend { destination, contribution: 0 };
                }
                continue;
            }
            // 한 목소리의 보내기 C 와 D 는 읽고-고쳐-쓰기 한 쌍으로 넣는다: 같은 칸이면 둘 다 옛 값을 읽고 D 의 쓰기만 남아 C 는 더하는 것이 없다.
            let cd_share_slot =
                (voice.mixer_3a00[2] & MIXER_DESTINATION_MASK) == (voice.mixer_3a00[3] & MIXER_DESTINATION_MASK);
            for send_index in 0..4 {
                let send = voice.mixer_3a00[send_index];
                let destination = (send & MIXER_DESTINATION_MASK) as usize;
                let level = (send >> MIXER_LEVEL_SHIFT) as u32;
                let contribution = if send_index == 2 && cd_share_slot {
                    0
                } else {
                    (output as i64 * level as i64) / (1i64 << MIXER_PRODUCT_SHIFT)
                };
                sends[send_index] = MixerSend { destination, contribution };
            }
        }
        // 목소리 수 밖의 항목은 DSP 칸 수가 닿지 않으므로 쓰지도 읽지도 않는다 (원본은 0 으로 비운다).
    }
}

// made in Kim.T.W. 수정일 : 2026-12-13
//! TVF — Roland MB87424 (D-70·MV-30 의 32 목소리 필터 + 증폭기). gearmulator `ronaldo/custom_chips/tvf/tvf_emulator.cpp` 이식 (GPL-3.0).
//!
//! 목소리마다 상태 변수 필터(LP·HP·BP, 공진) 하나와 증폭(TVA) 하나, 그리고 두 목소리를 묶는 네 가지 구조(혼자·직렬·앞 링·뒤 링).
//! 자르는 주파수와 이득은 칩 안에서 목표값까지 미끄러진다(글라이드). 계산은 칩처럼 24비트 누산기·14×18 곱셈기 하나로 한다.
//! 원본과 같은 정수 계산을 그대로 옮겼다 (64비트 중간값, 24비트 포화, 부호 뒤집힘 제한).
//!
//! 바이트 버스: MV-30 은 작은 끝(little endian) 순서로 붙어 있다 (`new(true)`).
//!
//! 호스트 쓰기 지도 (원본 머리 주석 요약):
//! - 00·04·08·0C: 목소리별 24비트 (BP 적분기 · 결과 낱말 · 감쇠+모드 깃발 · LP 적분기)
//! - 10/12: 목소리 켜짐 비트맵 (위/아래) · 14: 램프 훑기 범위 · 16: 출력 합치기 방식 · 18: 글라이드 속도
//! - 20·24·28·2C·30·34: 목소리별 20비트 (자르는 값·이득 · 그 걸음 · 그 목표)
//! - 40~7E: 위와 같은 자리를 "읽기 포트"로 고름 (쓴 값 = 목소리 번호)
//! - 24/20비트 값은 두 낱말로 나눠 쓰고, +2 를 먼저 쓰고 +0 을 쓸 때 들어간다

/// 목소리 칸 수
pub const VOICE_SLOTS: usize = 32;

const MUL_UNITY: i64 = 0x4000;
const TARGET_FULL_STEP: u32 = 1 << 19;
const TARGET_VALUE: u32 = 0x7ffff;

/// 목소리 하나의 칩 안 램 (램 A 24비트 4 낱말 · 램 B 20비트 6 낱말)
#[derive(Clone, Copy, Default)]
struct Voice {
    svf_band: i32,
    result: i32,
    filter_control: u32,
    svf_low: i32,
    cutoff_current: u32,
    gain_current: u32,
    cutoff_step: i32,
    gain_step: i32,
    cutoff_target: u32,
    gain_target: u32,
}

const VOICE_ZERO: Voice = Voice {
    svf_band: 0,
    result: 0,
    filter_control: 0,
    svf_low: 0,
    cutoff_current: 0,
    gain_current: 0,
    cutoff_step: 0,
    gain_step: 0,
    cutoff_target: 0,
    gain_target: 0,
};

/// 14×18 곱셈기 하나: 신호(18비트 작업 크기) × Q14 계수, 위 25비트 (`>> 8`) 가 칩 크기로 떨어진다
#[inline]
fn mul18x14(signal: i64, coeff: i64) -> i64 {
    (signal * coeff) >> 8
}

/// TVA 곱: 작업 크기에서 부호 있는 19비트로 감긴 뒤 칩 크기(`* 64`)
#[inline]
fn tva_product(signal: i64, gain: i64) -> i64 {
    let raw = (((signal * gain) >> 14) as u32) & 0x7ffff;
    i64::from((raw ^ 0x40000) as i32 - 0x40000) * 64
}

#[inline]
fn sign_extend24(raw: u32) -> i32 {
    (raw ^ 0x80_0000) as i32 - 0x80_0000
}

#[inline]
fn sat24(v: i64) -> i32 {
    v.clamp(-(1 << 23), (1 << 23) - 1) as i32
}

/// 24비트 덧셈기: 부호 뒤집힘을 막는다
#[inline]
fn add_audio(acc: i64, term: i64) -> i32 {
    let result = sign_extend24((acc + term) as u32 & 0xff_ffff);
    if acc >= 0 && term >= 0 && result < 0 {
        return 0x7f_ffff;
    }
    if acc < 0 && term < 0 && result >= 0 {
        return -0x80_0000;
    }
    result
}

#[inline]
fn mac(acc: i64, sig: i64, coeff: i64) -> i32 {
    add_audio(acc, mul18x14(sig, coeff))
}

/// 적분: 합 전체의 부호가 뒤집히면 막는다
#[inline]
fn integrate(acc: i64, signal: i64, coefficient: i64) -> i32 {
    let sum = acc + mul18x14(signal, coefficient);
    let result = sign_extend24(sum as u32 & 0xff_ffff);
    if sum < 0 && result >= 0 {
        return -0x80_0000;
    }
    if sum >= 0 && result < 0 {
        return 0x7f_ffff;
    }
    result
}

/// 링 곱: A 를 부호 있는 15비트로 자르고 아래 한 비트를 버린 뒤 위 25비트
#[inline]
fn ring_mac(acc: i64, a: i64, b: i64) -> i32 {
    let a = a.clamp(-16384, 16383);
    add_audio(acc, i64::from(sign_extend24((((a >> 1) * b) >> 7) as u32 & 0xff_ffff)))
}

#[inline]
fn write_reg24(value: u16, fraction: u8) -> u32 {
    (u32::from(value) << 8) | u32::from(fraction)
}

#[inline]
fn write_reg20(value: u16, fraction: u8) -> u32 {
    (u32::from(value) << 4) | u32::from(fraction >> 4)
}

fn glide_step(dist20: i32, rate: u8) -> i32 {
    if rate & 0x1f == 0 {
        return dist20 | 1;
    }
    if rate & 0x1f == 0x1f {
        return (dist20 >> 10) | 1;
    }
    const MANT: [i64; 4] = [16, 13, 11, 9];
    let shift = (rate >> 2) & 7;
    // 마지막 속도 묶음은 홀수 가수를 짝수로 내린다 (속도 29·30 이 12·10)
    let mantissa = if shift == 7 { MANT[usize::from(rate & 3)] & !1 } else { MANT[usize::from(rate & 3)] };
    let step = (i64::from(dist20) * mantissa) >> (6 + shift);
    step as i32 | 1
}

/// 거리를 4 의 배수로 자른 뒤 속도로 걸음을 정한다 (끝 비교는 소수 니블을 지킨다)
fn arm_glide(cur20: i32, tgt20: i32, rate: u8) -> i32 {
    let dist = ((tgt20 & !15) - (cur20 & 0x7ffff)) & !3;
    glide_step(dist, rate)
}

/// MB87424 한 개
#[derive(Clone)]
pub struct Tvf {
    global: [u8; 0x80],
    voices: [Voice; VOICE_SLOTS],
    active_mask: u32,
    ramp_scan: u16,
    glide_rate: u8,
    ramp_parameter: u32,
    audio_control: u8,
    output_latch: i32,
    bus_latch: i32,
    filter_latch: i32,
    selected_voice: u8,
    host_fraction: u8,
    port_reg: u8,
    port_voice: u8,
    port_latch: u32,
    little_endian_bus: bool,
}

impl Tvf {
    /// 새 칩 (`little_endian_bus` = 바이트 버스가 작은 끝 순서)
    pub const fn new(little_endian_bus: bool) -> Self {
        Self {
            global: [0; 0x80],
            voices: [VOICE_ZERO; VOICE_SLOTS],
            active_mask: 0,
            ramp_scan: 0,
            glide_rate: 0,
            ramp_parameter: 0,
            audio_control: 0,
            output_latch: 0,
            bus_latch: 0,
            filter_latch: 0,
            selected_voice: 0,
            host_fraction: 0,
            port_reg: 0,
            port_voice: 0,
            port_latch: 0,
            little_endian_bus,
        }
    }

    /// 전원 넣은 상태 (버스 순서는 그대로)
    pub fn reset(&mut self) {
        *self = Self::new(self.little_endian_bus);
    }

    /// 바이트 쓰기 (홀수 자리를 쓸 때 낱말이 들어간다)
    pub fn write(&mut self, offset: u16, value: u8) {
        let offset = offset & 0x7f;
        self.global[usize::from(offset)] = value;
        if offset & 1 != 0 {
            let prev = self.global[usize::from(offset - 1)];
            let word = if self.little_endian_bus {
                u16::from(prev) | (u16::from(value) << 8)
            } else {
                (u16::from(prev) << 8) | u16::from(value)
            };
            self.write16(offset - 1, word);
        }
    }

    fn write16(&mut self, offset: u16, value: u16) {
        match offset {
            0x10 => {
                self.active_mask = (self.active_mask & 0xffff) | (u32::from(value) << 16);
                return;
            }
            0x12 => {
                self.active_mask = (self.active_mask & 0xffff_0000) | u32::from(value);
                return;
            }
            0x14 => {
                self.ramp_scan = value;
                return;
            }
            0x16 => {
                self.audio_control = (value & 7) as u8;
                return;
            }
            0x18 => {
                self.glide_rate = value as u8;
                return;
            }
            0x1a | 0x1c | 0x1e => return,
            _ => {}
        }
        // 읽기 포트 고르기 (쓰기 목소리도 같이 고른다)
        if offset >= 0x40 {
            self.selected_voice = (value & 0x1f) as u8;
            self.host_fraction = 0;
            self.port_reg = if offset < 0x60 { (offset & 0x0c) as u8 } else { 0x20 | (offset & 0x1c) as u8 };
            self.port_voice = (value & 0x1f) as u8;
            self.port_latch = self.read_port24();
            return;
        }
        // 꼬리 낱말은 공유 입력 래치만 바꾼다
        if (offset < 0x10 || (0x20..0x38).contains(&offset)) && offset & 2 != 0 {
            self.host_fraction = (value >> 8) as u8;
            return;
        }
        let f = self.host_fraction;
        let rate = self.glide_rate;
        let v = &mut self.voices[usize::from(self.selected_voice)];
        match offset {
            0x00 => v.svf_band = sign_extend24(write_reg24(value, f)),
            0x04 => v.result = sign_extend24(write_reg24(value, f)),
            0x08 => v.filter_control = write_reg24(value, f),
            0x0c => v.svf_low = sign_extend24(write_reg24(value, f)),
            0x20 => v.cutoff_current = write_reg20(value, f),
            0x24 => v.gain_current = write_reg20(value, f),
            0x28 | 0x2c => {
                // 부호 있는 20비트 걸음 (글라이드 도중에도 바꿀 수 있음)
                let raw = write_reg20(value, f) & 0xfffff;
                let step = (raw ^ 0x80000) as i32 - 0x80000;
                if offset < 0x2c {
                    v.cutoff_step = step;
                } else {
                    v.gain_step = step;
                }
            }
            0x30 => {
                v.cutoff_target = write_reg20(value, f);
                let r = if v.cutoff_target & TARGET_FULL_STEP != 0 { 0 } else { rate };
                v.cutoff_step = arm_glide(v.cutoff_current as i32, (v.cutoff_target & TARGET_VALUE) as i32, r);
            }
            0x34 => {
                v.gain_target = write_reg20(value, f);
                let r = if v.gain_target & TARGET_FULL_STEP != 0 { 0 } else { rate };
                v.gain_step = arm_glide(v.gain_current as i32, (v.gain_target & TARGET_VALUE) as i32, r);
            }
            _ => {}
        }
    }

    fn read_port24(&self) -> u32 {
        let v = &self.voices[usize::from(self.port_voice)];
        match self.port_reg {
            0x00 => v.svf_band as u32 & 0xff_ffff,
            0x04 => v.result as u32 & 0xff_ffff,
            0x08 => v.filter_control & 0xff_ffff,
            0x0c => v.svf_low as u32 & 0xff_ffff,
            0x20 => v.cutoff_current & 0xfffff,
            0x24 => v.gain_current & 0xfffff,
            0x28 => v.cutoff_step as u32 & 0xfffff,
            0x2c => v.gain_step as u32 & 0xfffff,
            0x30 => v.cutoff_target & 0xfffff,
            0x34 => v.gain_target & 0xfffff,
            0x38 => 0x0f_ffff,
            0x3c => self.port_latch,
            _ => 0,
        }
    }

    /// 바이트 읽기: 고른 값의 래치 (A1 만 해독 — 아래 16비트 / 위 8비트)
    pub fn read(&self, offset: u16) -> u8 {
        let offset = offset & 0x7f;
        let v24 = self.port_latch;
        let lane = if offset & 2 != 0 { (v24 >> 16) as u16 } else { v24 as u16 };
        if self.little_endian_bus {
            if offset & 1 != 0 { (lane >> 8) as u8 } else { lane as u8 }
        } else if offset & 1 != 0 {
            lane as u8
        } else {
            (lane >> 8) as u8
        }
    }

    /// 합치기 방식에서 이 목소리의 합을 다음으로 넘기나
    #[inline]
    fn keep_sum(audio_control: u8, voice: usize) -> bool {
        match audio_control {
            0 => false,
            1 => voice & 1 != 0,
            2 => voice & 3 != 0,
            3 => voice & 7 != 0,
            4 => voice != 0,
            _ => true,
        }
    }

    /// 이 목소리 자리에서 완성된 합을 버스로 내보내나
    #[inline]
    fn emit(audio_control: u8, voice: usize) -> bool {
        match audio_control {
            0 => true,
            1 => voice & 1 == 1,
            2 => voice & 3 == 3,
            3 => voice & 7 == 7,
            4 => voice == 31,
            _ => false,
        }
    }

    fn advance_ramps(&mut self) {
        let first = usize::from((self.ramp_scan >> 8) & 31);
        let last = usize::from(self.ramp_scan & 31);
        let active = self.active_mask;
        let mut ramp_voice = first;
        let mut wrapped = false;
        let adv = |current: u32, step: i32, target: u32, retained: u32| -> u32 {
            let mut next = (current & 0x7ffff) as i32 + step;
            let endpoint = (target & 0x7ffff) as i32;
            if (step >= 0 && next >= endpoint) || (step < 0 && next <= endpoint) {
                next = endpoint & !15;
            }
            (next as u32 & 0x7ffff) | retained
        };
        for _ in 0..VOICE_SLOTS {
            let param = self.ramp_parameter;
            let v = &mut self.voices[ramp_voice];
            if active & (1 << ramp_voice) != 0 {
                if param == 0 {
                    v.cutoff_current = adv(v.cutoff_current, v.cutoff_step, v.cutoff_target, v.gain_current & 0x80000);
                } else {
                    v.gain_current = adv(v.gain_current, v.gain_step, v.gain_target, v.gain_current & 0x80000);
                }
            }
            wrapped = ramp_voice == last;
            if wrapped {
                ramp_voice = first;
                self.ramp_parameter ^= 1;
            } else {
                ramp_voice = (ramp_voice + 1) & 31;
            }
        }
        if !wrapped {
            self.ramp_parameter ^= 1;
        }
    }

    /// 한 표본: 목소리 32 개 입력(버스 값) → 출력 버스 32 칸
    pub fn process_frame(&mut self, input: &[i32; VOICE_SLOTS], out: &mut [i32; VOICE_SLOTS]) {
        let active_mask = self.active_mask;
        let ac = self.audio_control;
        let mut index = 0;
        while index < VOICE_SLOTS {
            let (lo, hi) = self.voices.split_at_mut(index + 1);
            let va = &mut lo[index];
            let vb = &mut hi[0];
            let active_a = (active_mask >> index) & 1 != 0;
            let active_b = (active_mask >> (index + 1)) & 1 != 0;
            let input_a = i64::from(input[index]);
            let input_b = i64::from(input[index + 1]);
            let gain_a = i64::from((va.gain_current >> 4) as u16 as i16);
            let gain_b = i64::from((vb.gain_current >> 4) as u16 as i16);
            let f_a = i64::from((va.cutoff_current & 0x7ffc0) >> 4);
            let f_b = i64::from((vb.cutoff_current & 0x7ffc0) >> 4);
            let q_a = i64::from((va.filter_control >> 8) & 0x1fff) << 2;
            let q_b = i64::from((vb.filter_control >> 8) & 0x1fff) << 2;
            let mode_a = (va.filter_control & 0x06) >> 1;
            let mode_b = (vb.filter_control & 0x06) >> 1;
            // 구조: 0 혼자 · 1 직렬 · 2 앞 링 · 3 뒤 링
            let st = (va.filter_control & 0x18) >> 3;
            let bypass = va.filter_control & 0x01 != 0;

            // 1: 앞 TVA A
            let pre_tva = if st == 2 { gain_a } else { MUL_UNITY };
            let mut out_a = i64::from(mac(0, input_a, pre_tva));
            // 2: A + B 섞기 (직렬은 B 를 14비트 길로)
            let mut out_b = if st == 1 {
                i64::from(ring_mac(out_a, 16383, input_b))
            } else {
                let mix = if st == 1 { out_a as i32 } else { 0 };
                i64::from(mac(i64::from(mix), input_b, MUL_UNITY))
            };
            // 3: 앞 링
            let pre_ring = if st == 2 { if bypass { out_b as i32 } else { 0 } } else { out_b as i32 };
            let ring_a = if st == 2 && active_a { out_a >> 6 } else { 0 };
            out_b = i64::from(ring_mac(i64::from(pre_ring), ring_a, out_b >> 6));
            let pre_filter_result = out_b as i32;

            // 4~7: TVF A
            va.svf_low = integrate(i64::from(va.svf_low), i64::from(va.svf_band >> 6), f_a);
            let mut high_a = integrate(i64::from(va.svf_low), i64::from(va.svf_band >> 6), q_a);
            let src_a = if st == 1 || st == 2 { i64::from(va.result) } else { out_a };
            high_a = sat24(src_a - i64::from(high_a));
            va.svf_band = integrate(i64::from(va.svf_band), i64::from(high_a >> 6), f_a);
            self.filter_latch = match mode_a {
                0 => va.svf_low,
                1 => high_a,
                2 => va.svf_band,
                _ => self.filter_latch,
            };
            if st == 0 || st == 3 {
                out_a = i64::from(self.filter_latch);
            } else {
                out_b = i64::from(self.filter_latch);
            }

            // 8~B: TVF B
            vb.svf_low = integrate(i64::from(vb.svf_low), i64::from(vb.svf_band >> 6), f_b);
            let mut high_b = integrate(i64::from(vb.svf_low), i64::from(vb.svf_band >> 6), q_b);
            high_b = sat24(out_b - i64::from(high_b));
            vb.svf_band = integrate(i64::from(vb.svf_band), i64::from(high_b >> 6), f_b);
            self.filter_latch = match mode_b {
                0 => vb.svf_low,
                1 => high_b,
                2 => vb.svf_band,
                _ => self.filter_latch,
            };
            out_b = i64::from(self.filter_latch);

            // C: 뒤 TVA A
            if st == 0 || st == 3 {
                out_a = tva_product(out_a >> 6, gain_a);
            }
            // D: 뒤 링
            let post_ring = if st == 3 { if bypass { out_b as i32 } else { 0 } } else { out_b as i32 };
            let ring_a = if st == 3 && active_a { out_a >> 6 } else { 0 };
            out_b = i64::from(ring_mac(i64::from(post_ring), ring_a, out_b >> 6));
            let ring_result = out_b as i32;
            // E: TVA B (뒤 링은 예전 램 낱말을 먼저 쓴다)
            let tva_in = if st == 3 { i64::from(va.result) } else { out_b };
            out_b = tva_product(tva_in >> 6, gain_b);

            let previous_output = self.output_latch;
            va.result = if st == 3 {
                ring_result
            } else if st == 1 || st == 2 {
                pre_filter_result
            } else if active_a {
                (out_a >> 6) as i32
            } else {
                0
            };
            let keep_a = Self::keep_sum(ac, index);
            if st == 0 && keep_a {
                va.result = sat24(i64::from(va.result) + i64::from(previous_output));
            }
            let coupled_carry = if ac == 0 { index == 0 } else { keep_a };
            let carry = if st != 0 {
                if coupled_carry { previous_output } else { 0 }
            } else if Self::keep_sum(ac, index + 1) {
                va.result
            } else {
                0
            };
            let b_part = if active_b { out_b >> 6 } else { 0 };
            vb.result = sat24(b_part + i64::from(carry));
            self.output_latch = vb.result;
            if st == 0 && Self::emit(ac, index) {
                self.bus_latch = va.result;
            }
            out[index] = self.bus_latch;
            if Self::emit(ac, index + 1) {
                self.bus_latch = vb.result;
            }
            out[index + 1] = self.bus_latch;
            index += 2;
        }
        // 계수는 이번 표본 소리에 쓰인 뒤에 램프가 나아간다
        self.advance_ramps();
    }
}


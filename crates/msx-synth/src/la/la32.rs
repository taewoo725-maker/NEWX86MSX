// made in Kim.T.W. 수정일 : 2026-12-16
//! LA32 — MT-32 · CM-32L 의 소리 칩 (Roland R15229896 / Fujitsu MB87136A). gearmulator `custom_chips/la32` 이식.
//!
//! 32 칸을 돌아가며 계산한다: 칸마다 사각/톱니파(공명 로우패스) 또는 PCM 읽기, 포락선 램프 두 개, 팬, 링 변조.
//! 결과는 스테레오 버스 네 쌍에 더해진다. 프레임(32 칸) 하나가 32 kHz 표본 하나다.
//!
//! 원저작자 고지 (원본 la32.cpp):
//!   la32Lib 는 Nuked-MT32 의 la32.cpp/la32.h 에서 나왔다. Copyright (C) 2024, 2025 nukeykt.
//!   GNU General Public License 2 또는 그 뒤 판. 칩 디캡: John McMaster (siliconprawn.org).
//!
//! 원본과 다른 점 (동작은 비트까지 같다):
//! - `no_std`, 힙 없음. PCM 롬은 부를 때 빌려 받는다.
//! - INT 콜백 대신 [`La32::take_irq`] 로 보드가 선 상태를 가져간다.
//! - D-550 전용 기능(롬 창 · 주소 XOR · 버스 지연 쓰기)은 MT-32 계열 보드가 쓰지 않아 옮기지 않았다.

use super::la32_tables::{EXP, LOGSIN};

/// exp 표에 아래 3 비트 보간까지 미리 넣은 것: 12 비트 소수부 → 가수
static EXP_MANTISSA: [u16; 4096] = {
    let mut t = [0u16; 4096];
    let mut i = 0;
    while i < 4096 {
        let m0 = EXP[i >> 3] as u32;
        let m1 = EXP[(i >> 3) + 1] as u32;
        t[i] = (m0 + (((m1 - m0) * (i as u32 & 7)) >> 3)) as u16;
        i += 1;
    }
    t
};

/// 호스트가 적는 포락선 램프 하나
#[derive(Clone, Copy, Default)]
struct Ramp {
    target: u8,
    down: bool,
    rate: u8,
}

/// PCM 읽기 창 하나
#[derive(Clone, Copy, Default)]
struct WaveWindow {
    size_log2: u8,
    looped: bool,
}

/// 칸 하나의 레지스터 (r0~r4 를 풀어 둔 것). PCM 과 신스 보기는 같은 워드에서 나온다
#[derive(Clone, Copy, Default)]
struct Regs {
    ramp: [Ramp; 2],
    octave: u8,
    fraction: u16,
    is_pcm: bool,
    ring: bool,
    output_pair: u8,
    pan: u8,
    page: [u8; 2],
    interpolate: bool,
    wave: [WaveWindow; 2],
    pulse_width: u8,
    cutoff: u8,
    sawtooth: bool,
    resonance: u8,
    resonance_decay: u8,
}

/// 칸 하나가 프레임 사이에 지니는 것
#[derive(Clone, Copy, Default)]
struct State {
    ramp_counter: [u32; 2],
    phase: u32,
    pcm_ended: [bool; 2],
}

/// 칸 8 개가 함께 쓰는 변조값 (펄스폭 · 컷오프 · 진폭)
#[derive(Clone, Copy, Default)]
struct ModGroup {
    target: [u16; 3],
    state: [u16; 3],
}

const MOD_PULSE_WIDTH: usize = 0;
const MOD_CUTOFF: usize = 1;
const MOD_AMPLITUDE: usize = 2;

/// 1C0h~1C3h 의 전체 설정
#[derive(Clone, Copy, Default)]
struct Config {
    grouping: [u8; 4],
    schedule_mode: u8,
    active_source: u8,
    pcm_format: bool,
    ramp_b_preset: u8,
}

/// LA32 칩
pub struct La32 {
    regs: [Regs; 32],
    state: [State; 32],
    ramp_step: [[u32; 2]; 32],
    modulation: [ModGroup; 4],
    config: Config,
    cycle: u32,
    low_byte: u8,
    inactive_history: u8,
    prev_output: i32,
    group_mod: [u16; 3],
    summing: [i32; 8],
    finished: [i32; 8],
    irq_line: bool,
    irq_fell: bool,
    irq_pending: bool,
    ack_pending: bool,
    ack_cycle: u32,
    ack_line_cycle: u32,
    irq_status: u8,
}

// ---- 로그 영역 산술: 14 비트 덧셈기와 자리올림 ----

/// 낮은 `bits` 를 부호 있는 수로
#[inline]
fn sign_extend(v: u32, bits: u32) -> i32 {
    ((v << (32 - bits)) as i32) >> (32 - bits)
}

/// 칩의 부호 반전 (1 의 보수)
#[inline]
fn negated(v: u32, bits: u32) -> u32 {
    let mask = if bits >= 32 { u32::MAX } else { (1 << bits) - 1 };
    v ^ mask
}

#[inline]
fn sine_level(logsin: u32) -> u32 {
    logsin ^ 0x3fff
}

#[derive(Clone, Copy)]
struct Sum14 {
    low: u32,
    carry: bool,
}

#[inline]
fn add14(a: u32, b: u32, carry_in: u32) -> Sum14 {
    let s = a.wrapping_add(b).wrapping_add(carry_in);
    Sum14 { low: s & 0x3fff, carry: (s >> 14) & 1 != 0 }
}

#[inline]
fn gated(s: Sum14) -> u32 {
    if s.carry { s.low } else { 0 }
}

/// 로그 곱: a + b + 1 - 4000h, 무음에서 잘림
#[inline]
fn log_mul(a: u32, b: u32) -> u32 {
    gated(add14(a, b, 1))
}

/// 부호를 붙이기에 너무 작은 결과
#[inline]
fn too_quiet_for_sign(s: Sum14) -> bool {
    (s.low & 0x3800) == 0 || !s.carry
}

/// 2000h 가 0 인 두 값을 더해 양 끝에서 포화
fn add_offset_saturating(a: u32, b: u32) -> u32 {
    let s = add14(a, b, 0);
    let mut r = s.low & 0x1fff;
    if s.carry && s.low & 0x2000 != 0 {
        r |= 0x1fff;
    }
    if !s.carry && s.low & 0x2000 == 0 {
        r = 0;
    }
    if s.carry {
        r |= 0x2000;
    }
    r
}

#[inline]
fn page_mask(size_log2: u8) -> u32 {
    (127 << size_log2) & 127
}

const MOD_UNITY: u32 = 0x7ffe;

#[inline]
fn mod_gain(word: u32) -> u32 {
    (word >> 1) & 0x3ffe
}

/// 2^(v/4096) × 8, 26 비트
#[inline]
fn exp2_fixed(v: u32) -> u32 {
    (u32::from(EXP_MANTISSA[(v & 4095) as usize]) << ((v >> 12) & 15)) >> 9
}

/// 14 비트 로그값 → 선형 표본
#[inline]
fn to_linear(log: u32, negative: bool) -> u32 {
    let linear = exp2_fixed(log << 2);
    if negative { !linear } else { linear }
}

/// 1/4 파장 표를 11 비트 위상으로 접어 읽기
#[inline]
fn folded_logsin(index: u32) -> u32 {
    let mut q = index & 0x1ff;
    if index & 0x200 != 0 {
        q ^= 0x1ff;
    }
    u32::from(LOGSIN[(q & 0x1ff) as usize])
}

/// 칩의 곱셈기: 부호 있는 14 비트 × 8 비트
#[inline]
fn mul14x8(a: i32, b: i32) -> i32 {
    sign_extend(a as u32, 14) * sign_extend(b as u32, 8)
}

// ---- PCM 읽기 ----

fn pcm_address(ph: u32, page: u32, mask: u32) -> u32 {
    let mut a = (ph & 0x7ff) << 1;
    a |= (mask & page) << 12;
    a |= ((mask ^ 127) & (ph >> 11)) << 12;
    if page & 0x80 != 0 {
        a |= 0x80000;
    }
    a
}

/// 한 번짜리 읽기가 창을 넘었으면 끝. 돌려주는 값은 "지금 소리를 막는가"
fn advance_window(ph: u32, mask: u32, looped: bool, ended: &mut bool) -> bool {
    if (ph >> 11) & mask != 0 && !looped {
        *ended = true;
    }
    *ended && !looped
}

fn read_pcm(pcm: &[u8], address: u32) -> u8 {
    let n = pcm.len();
    if n == 0 {
        return 0xff;
    }
    let a = address as usize;
    if n.is_power_of_two() { pcm[a & (n - 1)] } else { pcm[a % n] }
}

/// 14 비트 로그 크기와 부호
#[derive(Clone, Copy)]
struct PcmSample {
    log: u32,
    negative: bool,
}

// ---- 신스: 컷오프와 공명 ----

fn clip_to_13_bits(s: Sum14) -> u32 {
    if s.low & 0x2000 != 0 || s.carry { 0x1fff } else { s.low & 0x1fff }
}

fn cutoff_for_resonance(s: Sum14) -> u32 {
    let mut c = s.low & 0x1fff;
    if s.carry || s.low & 0x3c00 == 0x3c00 {
        c = 0x1bff;
    }
    if !s.carry && s.low & 0x2000 == 0 {
        c = 0;
    }
    c | 0x2000
}

struct Resonance {
    product_low: i32,
    product_high: i32,
    sum18: u32,
    carry18: bool,
    below: bool,
    above: bool,
    sine_index: u32,
    logsin: u32,
}

fn resonance_wave(ramp: u32, cutoff_linear: u32) -> Resonance {
    let product_low = mul14x8(ramp as i32, ((cutoff_linear >> 4) & 127) as i32);
    let product_high = mul14x8(ramp as i32, ((cutoff_linear >> 11) & 127) as i32);

    let s16 = ((product_low >> 8) as u32 & 0xffff) + ((product_high >> 1) as u32 & 0xffff);
    let sum16 = s16 & 0xffff;
    let carry16 = (s16 >> 16) & 1 != 0;
    let s18 = ((product_low >> 8) as u32 & 0x3ffff) + ((product_high >> 1) as u32 & 0x3ffff);
    let sum18 = s18 & 0x3ffff;
    let carry18 = (s18 >> 18) & 1 != 0;

    let high_bits = (product_high >> 8) as u32 & 0x1e00;
    let below = !(carry16 || sum16 & 0xfc00 != 0 || high_bits != 0);
    let bit_high = (product_high >> 8) & (1 << 12) != 0;
    let bit_low = (product_low >> 8) & (1 << 15) != 0;
    let above = !(!carry16 && !(bit_high ^ bit_low)) && high_bits == 0x1e00 && sum16 & 0xfc00 == 0xfc00;

    let sine_index = (sum16 >> 1) & 0x7ff;
    Resonance { product_low, product_high, sum18, carry18, below, above, sine_index, logsin: folded_logsin(sine_index) }
}

/// 8 칸을 함께 도는 변조값 평활기 한 걸음
fn smooth_towards(state: u32, target: u32) -> u16 {
    let difference = ((target >> 2) & 0x3ffe) + negated((state >> 1) & 0x3fff, 14) + 1;
    let positive = difference & 0x4000 != 0;
    let mut step = (difference >> 6) & 0xff;
    if !positive {
        step |= 0xff00;
    }
    let mut next = state + step;
    if positive {
        next += 1;
    }
    (next & 0x7fff) as u16
}

fn ramp_step_size(r: Ramp) -> u32 {
    let step = exp2_fixed(u32::from(r.rate) << 9);
    if r.rate == 0 {
        return step & !8;
    }
    if r.down { negated(step, 26) } else { step }
}

/// 램프를 한 프레임 앞으로. (14 비트 레벨, 목표에 닿았는가)
#[inline]
fn step_ramp(r: Ramp, step: u32, counter: &mut u32, inactive: bool, inactive_level: u32) -> (u32, bool) {
    let hold = r.rate == 0;
    if hold && !inactive {
        return (*counter >> 12, false);
    }
    let target = u32::from(r.target);
    let sum = counter.wrapping_add(step);
    let at_target = ((sum >> 18) & 0xff) >= target;
    let stop = if step & 0x200_0000 != 0 {
        sum & 0x400_0000 == 0 || !at_target
    } else {
        sum & 0x400_0000 != 0 || at_target
    };
    let reached = !inactive && !hold && stop;
    let mut result = if reached { 0 } else { sum & 0xffff };
    if !reached && !inactive {
        result |= sum & 0x3ff_0000;
    }
    if inactive {
        result |= inactive_level;
    }
    if reached {
        result |= target << 18;
    }
    *counter = result & 0x3ff_ffff;
    let mut level = *counter;
    if reached {
        level &= !0xffff;
    }
    (level >> 12, reached)
}

/// 칸 켜짐 기록(8 비트)을 한 칸 밀기
fn next_inactive_history(history: u8, slot: u32, config: &Config, pitch_inactive: bool) -> u8 {
    let grouping = u32::from(config.grouping[((slot >> 3) & 3) as usize]);
    let source = u32::from(config.active_source);
    let direct = match config.schedule_mode {
        1 => slot & 0x18 == 0,
        2 => slot & 0x08 == 0,
        3 => slot & 0x10 == 0,
        _ => true,
    };
    let period_log2;
    let mut replay_tap = 0;
    if direct {
        period_log2 = match config.schedule_mode {
            0 => grouping,
            3 => (source + 1) & 3,
            _ => source,
        };
    } else {
        if source == 3 {
            return history;
        }
        period_log2 = source;
        replay_tap = if grouping & 2 != 0 { 0 } else { [7u32, 3, 1, 0][source as usize] };
    }
    if slot & ((1 << period_log2) - 1) != 0 {
        return history;
    }
    let bit = if replay_tap != 0 { (history >> replay_tap) & 1 != 0 } else { pitch_inactive };
    (history << 1) | u8::from(bit)
}

/// 칸의 파형을 뒤집는가 (네 칸마다 되풀이)
fn sign_flip(slot: u32, schedule_mode: u8) -> bool {
    let s = (slot + 2) & 31;
    let bit1 = s & 2 != 0;
    let bit2 = s & 4 != 0;
    if schedule_mode == 3 && !(2..18).contains(&s) {
        return !bit1;
    }
    !(bit1 ^ bit2)
}

impl Default for La32 {
    fn default() -> Self {
        Self::new()
    }
}

impl La32 {
    /// 새 칩
    pub const fn new() -> Self {
        const RAMP: Ramp = Ramp { target: 0, down: false, rate: 0 };
        const WINDOW: WaveWindow = WaveWindow { size_log2: 0, looped: false };
        const REGS: Regs = Regs {
            ramp: [RAMP; 2],
            octave: 0,
            fraction: 0,
            is_pcm: false,
            ring: false,
            output_pair: 0,
            pan: 0,
            page: [0; 2],
            interpolate: false,
            wave: [WINDOW; 2],
            pulse_width: 0,
            cutoff: 0,
            sawtooth: false,
            resonance: 0,
            resonance_decay: 0,
        };
        Self {
            regs: [REGS; 32],
            state: [State { ramp_counter: [0; 2], phase: 0, pcm_ended: [false; 2] }; 32],
            // rate 0 의 걸음: exp2_fixed(0) & !8 = 0
            ramp_step: [[0; 2]; 32],
            modulation: [ModGroup { target: [0; 3], state: [0; 3] }; 4],
            config: Config { grouping: [0; 4], schedule_mode: 0, active_source: 0, pcm_format: false, ramp_b_preset: 0 },
            cycle: 0,
            low_byte: 0,
            inactive_history: 0,
            prev_output: 0,
            group_mod: [0; 3],
            summing: [0; 8],
            finished: [0; 8],
            irq_line: false,
            irq_fell: false,
            irq_pending: false,
            ack_pending: false,
            ack_cycle: 0,
            ack_line_cycle: 0,
            irq_status: 0,
        }
    }

    /// 리셋
    pub fn reset(&mut self) {
        self.regs = [Regs::default(); 32];
        self.state = [State::default(); 32];
        for (s, r) in self.ramp_step.iter_mut().zip(self.regs.iter()) {
            *s = [ramp_step_size(r.ramp[0]), ramp_step_size(r.ramp[1])];
        }
        self.modulation = [ModGroup::default(); 4];
        self.config = Config::default();
        self.cycle = 0;
        self.low_byte = 0;
        self.inactive_history = 0;
        self.prev_output = 0;
        self.group_mod = [0; 3];
        self.summing = [0; 8];
        self.finished = [0; 8];
        self.irq_status = 0;
        self.ack_pending = false;
        self.ack_cycle = 0;
        self.ack_line_cycle = 0;
        self.irq_pending = false;
        self.set_irq(false);
    }

    fn set_irq(&mut self, level: bool) {
        if self.irq_line == level {
            return;
        }
        if !level {
            self.irq_fell = true;
        }
        self.irq_line = level;
    }

    /// INT 선: (지난번 가져간 뒤 내려간 적이 있는가, 지금 높이). 보드는 내려간 적이 있으면 CPU 핀을 먼저 내렸다가
    /// 지금 높이를 넣는다 (한 칸 안에서 내렸다 다시 올리면 CPU 는 새 모서리를 본다).
    pub fn take_irq(&mut self) -> (bool, bool) {
        (core::mem::take(&mut self.irq_fell), self.irq_line)
    }

    /// 지금 켜진 칸 수 (피치 레지스터의 옥타브가 F 가 아닌 칸 — 화면 표시용)
    pub fn active_partials(&self) -> u8 {
        self.regs.iter().filter(|r| r.octave != 0xf && r.octave != 0).count() as u8
    }

    /// SH3: 프레임마다 두 번 바뀌는 선
    pub fn sh3(&self) -> u8 {
        ((self.cycle >> 4) & 1) as u8
    }

    /// 마지막으로 끝난 프레임의 버스 네 쌍 (왼쪽 0~3, 오른쪽 4~7)
    pub fn output(&self) -> [i32; 8] {
        self.finished.map(|v| v.clamp(-32768, 32767))
    }

    /// 읽기: 인터럽트 상태
    pub fn read(&self, offset: u32) -> u8 {
        if offset & 0x1c0 != 0x1c0 { self.irq_status } else { 0xff }
    }

    /// 쓰기: 주소 [8:6] 레지스터 묶음, [5:1] 칸, [0] 바이트. 아래 바이트는 걸어 두고 위 바이트에서 적용 + 인터럽트 확인
    pub fn write(&mut self, offset: u32, data: u8) {
        if offset & 0x1c0 == 0x1c0 {
            self.write_control(offset & 3, data);
            return;
        }
        if offset & 1 == 0 {
            self.low_byte = data;
            return;
        }
        self.commit_word(offset, (u16::from(data) << 8) | u16::from(self.low_byte));
        self.acknowledge_irq();
    }

    fn acknowledge_irq(&mut self) {
        if !self.irq_pending {
            return;
        }
        self.ack_pending = false;
        self.irq_pending = false;
        self.set_irq(false);
    }

    fn write_control(&mut self, index: u32, data: u8) {
        match index {
            0 => {
                #[allow(clippy::needless_range_loop)]
                for g in 0..4 {
                    self.config.grouping[g] = (data >> (g * 2)) & 3;
                }
            }
            1 => {
                self.config.schedule_mode = (data >> 4) & 3;
                self.config.active_source = (data >> 2) & 3;
                self.config.pcm_format = data & 0x40 != 0;
            }
            3 => self.config.ramp_b_preset = data >> 4,
            _ => {}
        }
    }

    fn commit_word(&mut self, offset: u32, word: u16) {
        let reg = (offset >> 6) & 7;
        let slot = ((offset >> 1) & 31) as usize;
        if reg < 5 {
            let r = &mut self.regs[slot];
            let ramp = Ramp { target: (word >> 8) as u8, down: word & 0x80 != 0, rate: (word & 0x7f) as u8 };
            match reg {
                0 => r.ramp[0] = ramp,
                1 => {
                    r.page = [(word >> 8) as u8, word as u8];
                    r.cutoff = (word >> 8) as u8;
                    r.pulse_width = word as u8;
                }
                2 => r.ramp[1] = ramp,
                3 => {
                    r.octave = (word >> 12) as u8;
                    r.fraction = word & 0xfff;
                }
                _ => {
                    let window = |n: u16| WaveWindow { size_log2: (n & 7) as u8, looped: n & 8 != 0 };
                    r.is_pcm = word & 0x80 != 0;
                    r.ring = word & 0x20 != 0;
                    r.output_pair = ((word >> 3) & 3) as u8;
                    r.pan = (word & 7) as u8;
                    r.interpolate = word & 0x40 != 0;
                    r.wave = [window(word >> 12), window((word >> 8) & 15)];
                    r.sawtooth = word & 0x40 != 0;
                    r.resonance = ((word >> 8) & 31) as u8;
                    r.resonance_decay = ((word >> 13) & 7) as u8;
                }
            }
            self.ramp_step[slot] = [ramp_step_size(r.ramp[0]), ramp_step_size(r.ramp[1])];
        } else if reg == 5 {
            let group = &mut self.modulation[(slot >> 3) & 3];
            let index = slot & 7;
            if index < 3 {
                group.target[index] = word;
            } else if index >= 5 {
                group.state[index - 5] = word;
            }
        }
    }

    /// 앞으로 `max`(32 이하) 칸 가운데 INT 를 건드리지 않는 것이 확실한 칸 수 (그 사이 레지스터 쓰기가 없을 때)
    pub fn quiet_slots_ahead(&self, max: u32) -> u32 {
        if self.ack_pending {
            return 0;
        }
        if self.irq_pending {
            return max;
        }
        let mut history = self.inactive_history;
        for ahead in 0..max {
            let cycle = (self.cycle + ahead) & 31;
            let regs = &self.regs[cycle as usize];
            let state = &self.state[cycle as usize];
            history = next_inactive_history(history, cycle, &self.config, regs.octave == 0xf);
            if history & 1 != 0 {
                continue;
            }
            for i in 0..2 {
                if regs.ramp[i].rate == 0 {
                    continue;
                }
                let mut counter = state.ramp_counter[i];
                if step_ramp(regs.ramp[i], self.ramp_step[cycle as usize][i], &mut counter, false, 0).1 {
                    return ahead;
                }
            }
            if !regs.is_pcm {
                continue;
            }
            let loop2 = if regs.interpolate { regs.wave[0].looped } else { regs.wave[1].looped };
            if regs.wave[0].looped && loop2 {
                continue;
            }
            let phase = state.phase + exp2_fixed((u32::from(regs.octave) << 12) | u32::from(regs.fraction));
            let mut ph = (phase >> 8) & 0x3ffff;
            let mut ended = state.pcm_ended[0];
            let mut mask = page_mask(regs.wave[0].size_log2);
            if advance_window(ph, mask, regs.wave[0].looped, &mut ended) {
                return ahead;
            }
            if regs.interpolate {
                ph = (ph + 1) & 0x3ffff;
            } else {
                mask = page_mask(regs.wave[1].size_log2);
            }
            let mut ended = state.pcm_ended[1];
            if advance_window(ph, mask, loop2, &mut ended) {
                return ahead;
            }
        }
        max
    }

    /// 칸 하나 계산
    pub fn step_slot(&mut self, pcm: &[u8]) {
        if self.ack_pending {
            if self.cycle >= self.ack_line_cycle {
                self.set_irq(false);
            }
            if self.cycle >= self.ack_cycle {
                self.ack_pending = false;
                self.irq_pending = false;
            }
        }

        let slot = self.cycle as usize;
        if self.config.schedule_mode == 0 {
            let grouping = self.config.grouping[(slot >> 3) & 3];
            if self.cycle & ((1 << grouping) - 1) == 0 {
                self.inactive_history = (self.inactive_history << 1) | u8::from(self.regs[slot].octave == 0xf);
            }
        } else {
            self.inactive_history = next_inactive_history(self.inactive_history, self.cycle, &self.config, self.regs[slot].octave == 0xf);
        }

        if self.cycle == 0 {
            self.finished = self.summing;
            self.summing = [0; 8];
        }

        let regs = self.regs[slot];
        let inactive = self.inactive_history & 1 != 0;

        // 꺼진 칸(램프 B 시작값 0): 소리도 사건도 없다. 램프의 소수부만 계속 센다
        if inactive && self.config.ramp_b_preset == 0 {
            let step = self.ramp_step[slot];
            let state = &mut self.state[slot];
            for (c, s) in state.ramp_counter.iter_mut().zip(step) {
                *c = c.wrapping_add(s) & 0xffff;
            }
            state.phase = 0;
            state.pcm_ended = [false; 2];
            self.prev_output = 0;
            self.finish_slot();
            return;
        }

        let mut tv = [0u32; 2];
        for i in 0..2 {
            let inactive_level = if i == 1 { u32::from(self.config.ramp_b_preset) << 22 } else { 0 };
            let (level, reached) =
                step_ramp(regs.ramp[i], self.ramp_step[slot][i], &mut self.state[slot].ramp_counter[i], inactive, inactive_level);
            tv[i] = level;
            if reached && !self.irq_pending {
                self.irq_status = (0xc0 | self.cycle | ((i as u32) << 5)) as u8;
                self.irq_pending = true;
                self.set_irq(true);
            }
        }

        let p = exp2_fixed((u32::from(regs.octave) << 12) | u32::from(regs.fraction));
        let mut phase = self.state[slot].phase.wrapping_add(p);
        if inactive {
            phase = 0;
            self.state[slot].pcm_ended = [false; 2];
        }
        self.state[slot].phase = phase & 0x3ff_ffff;

        let flip = sign_flip(self.cycle, self.config.schedule_mode);
        let value = if regs.is_pcm {
            self.voice_pcm(pcm, &regs, tv, phase, flip)
        } else {
            self.voice_synth(&regs, tv, phase, flip)
        };
        self.add_to_bus(value, regs.pan, regs.output_pair);
        self.finish_slot();
    }

    /// 칸마다 끝에 하는 일: 묶음 평활기와 칸 번호
    fn finish_slot(&mut self) {
        let in_group = self.cycle & 7;
        if (1..=3).contains(&in_group) {
            let index = (in_group - 1) as usize;
            let group = &mut self.modulation[(self.cycle >> 3) as usize];
            group.state[index] = smooth_towards(u32::from(self.group_mod[index]), u32::from(group.target[index]));
        }
        if in_group == 7 {
            let next = &self.modulation[(((self.cycle >> 3) + 1) & 3) as usize];
            self.group_mod = next.state.map(|v| v & 0x7fff);
        }
        self.cycle = (self.cycle + 1) & 31;
        if self.cycle == 0 && self.ack_pending && self.ack_cycle >= 32 {
            self.ack_cycle -= 32;
            self.ack_line_cycle = self.ack_line_cycle.saturating_sub(32);
        }
    }

    /// 칸 출력을 팬에 따라 버스 쌍에 더하기. 팬 7 은 오른쪽이 없다
    fn add_to_bus(&mut self, value: i32, pan: u8, pair: u8) {
        let left = mul14x8(value, (i32::from(pan) * 73) >> 2);
        let pair = usize::from(pair & 3);
        self.summing[pair] += (left + 0x40) >> 7;
        if pan == 7 {
            return;
        }
        let left_negated = !left;
        let right = value + (left_negated >> 7) + ((left_negated >> 6) & 1);
        self.summing[pair | 4] += right;
    }

    /// 링 단계: 짝 칸의 합을 붙들었다가 홀 칸에서 곱한다
    fn ring_output(&mut self, sum: i32, ring: bool) -> i32 {
        let odd = self.cycle & 1 != 0;
        let modulator = self.prev_output;
        self.prev_output = sum;
        if !ring {
            return sum;
        }
        if !odd {
            return 0;
        }
        let mut high = (sum >> 7) & 127;
        if sum & 0x2000 != 0 {
            high |= 128;
        }
        (mul14x8(modulator, high) >> 6) + (mul14x8(modulator, sum & 127) >> 13)
    }

    /// 두 파를 섞어 링 단계로
    fn mix_waves(&mut self, w1: u32, w2: u32, ring: bool) -> i32 {
        let a = sign_extend(w1 >> 5, 15);
        let b = sign_extend(w2 >> 5, 15);
        self.ring_output((a >> 1) + b + (a & 1), ring)
    }

    fn read_sample(&self, pcm: &[u8], address: u32, muted: bool) -> PcmSample {
        let first = u32::from(read_pcm(pcm, address));
        let second = u32::from(read_pcm(pcm, address | 1));
        let mut s = PcmSample { log: 0, negative: first & 0x80 != 0 };
        if muted {
            return s;
        }
        if self.config.pcm_format {
            s.log = (second & 0x3f) | ((first & 0x7f) << 6) | ((second & 0x40) << 7);
        } else if first & 0x3f != 0 {
            s.log = 0x2000;
        }
        s
    }

    fn queue_pcm_event(&mut self, ended1: bool, ended2: bool) {
        if self.irq_pending || !(ended1 || ended2) {
            return;
        }
        self.irq_status = (0x40 | ((self.cycle + 1) & 31) | if ended1 { 0 } else { 0x20 }) as u8;
        self.irq_pending = true;
        self.set_irq(true);
    }

    /// PCM 칸: 보간이면 같은 파형의 다음 표본, 아니면 두 번째 파형
    fn voice_pcm(&mut self, pcm: &[u8], regs: &Regs, tv: [u32; 2], phase: u32, flip: bool) -> i32 {
        let slot = self.cycle as usize;
        let interpolate = regs.interpolate;
        let gain1 = log_mul(tv[0], mod_gain(MOD_UNITY));
        let gain2 = log_mul(tv[1], mod_gain(MOD_UNITY));
        let mut ph = (phase >> 8) & 0x3ffff;

        let mut mask = page_mask(regs.wave[0].size_log2);
        let muted1 = advance_window(ph, mask, regs.wave[0].looped, &mut self.state[slot].pcm_ended[0]);
        let address1 = pcm_address(ph, u32::from(regs.page[0]), mask);

        let mut page2 = u32::from(regs.page[0]);
        let mut loop2 = regs.wave[0].looped;
        if interpolate {
            ph = (ph + 1) & 0x3ffff;
        } else {
            mask = page_mask(regs.wave[1].size_log2);
            loop2 = regs.wave[1].looped;
            page2 = u32::from(regs.page[1]);
        }
        let muted2 = advance_window(ph, mask, loop2, &mut self.state[slot].pcm_ended[1]);

        self.queue_pcm_event(muted1, muted2);

        if gain1 < 0x400 && (interpolate || gain2 < 0x400) {
            self.prev_output = 0;
            return 0;
        }

        let address2 = pcm_address(ph, page2, mask);

        let s1 = self.read_sample(pcm, address1, muted1);
        let level1 = add14(s1.log, gain1, 1);
        let quiet1 = too_quiet_for_sign(level1) && interpolate;
        let w1 = to_linear(gated(level1), !quiet1 && (flip ^ s1.negative));

        let s2 = self.read_sample(pcm, address2, muted2);
        let level2 = add14(s2.log, if interpolate { gain1 } else { gain2 }, 1);
        let quiet2 = too_quiet_for_sign(level2);
        let w2 = to_linear(gated(level2), !quiet2 && (flip ^ s2.negative));

        if !interpolate {
            return self.mix_waves(w1, w2, regs.ring);
        }

        let interp = ((phase >> 1) & 127) as i32;
        let o1 = mul14x8((w1 as i32) >> 6, interp ^ 127) >> 7;
        let o2 = mul14x8((w2 as i32) >> 6, interp) >> 7;
        self.prev_output = o1 + o2;
        if regs.ring && self.cycle & 1 == 0 {
            return 0;
        }
        self.prev_output
    }

    /// 신스 칸: 로그 사인 읽기 두 번 — 바탕 파형과 그 위의 공명
    fn voice_synth(&mut self, regs: &Regs, tv: [u32; 2], phase: u32, flip: bool) -> i32 {
        let sawtooth = regs.sawtooth;
        let ring = regs.ring;

        let pulse_width = add_offset_saturating(u32::from(regs.pulse_width) << 6, mod_gain(u32::from(self.group_mod[MOD_PULSE_WIDTH])));
        let pulse_threshold = (pulse_width >> 2) | 0x2000;
        let cutoff_base = add_offset_saturating(u32::from(regs.cutoff) << 6, mod_gain(u32::from(self.group_mod[MOD_CUTOFF])));

        let cutoff_sum = add14(cutoff_base, tv[0] & 0x3fff, 0);
        let cutoff_clipped = clip_to_13_bits(cutoff_sum);
        let cutoff = cutoff_for_resonance(cutoff_sum);

        let cutoff_linear = exp2_fixed(((cutoff & 0x1fff) << 2) | 0x8000);

        let above_pulse = add14(cutoff, negated(pulse_threshold, 14), 1).carry;
        let lower = if above_pulse { pulse_threshold } else { cutoff };
        let resonance_offset = (exp2_fixed(((negated(lower, 12) | 0x1000) << 2) | 0x8003) >> 4) & 0x7fff;

        let amp_word = if ring && self.cycle & 1 != 0 { MOD_UNITY } else { u32::from(self.group_mod[MOD_AMPLITUDE]) };
        let amplitude = log_mul(tv[1] & 0x3fff, mod_gain(amp_word));
        let amp_cutoff = log_mul(amplitude, cutoff_clipped << 1);

        if amp_cutoff < 0x400 {
            self.prev_output = 0;
            return 0;
        }

        let mut saw_position = (phase >> 6) & 0xfff;
        if phase & 0x40000 != 0 {
            saw_position |= 0x3000;
        }
        let inverted_phase = negated((phase >> 3) & 0xffff, 16);
        let offset_phase = (inverted_phase + resonance_offset + 0x10001) & 0x1ffff;
        let second = offset_phase & 0x10000 != 0;

        let res_a = resonance_wave(saw_position, cutoff_linear);
        let res_b = resonance_wave(offset_phase >> 3, cutoff_linear);
        let out_a = if second { res_a.above } else { res_a.below };
        let out_b = if second { res_b.above } else { res_b.below };

        let mut base_index = (inverted_phase >> 5) & 0x7ff;
        if base_index & 0x200 != 0 {
            base_index ^= 0x400;
        }
        base_index ^= 0x200;
        if !sawtooth {
            base_index &= !0x400;
        }
        let base_negative = base_index & 0x400 != 0;
        let base_logsin = folded_logsin(base_index);

        let gain_index = if cutoff & 0x1c00 == 0 { (cutoff >> 1) & 0x1ff } else { 0x1ff };
        let resonance_gain = u32::from(LOGSIN[gain_index as usize]);

        let segment_index = if second { res_b.sine_index } else { res_a.sine_index };
        let resonance_negative = !(base_negative ^ (segment_index & 0x400 == 0));

        let base_wave = if sawtooth { sine_level(base_logsin) } else { 0x3fff };
        let wave1_level = log_mul(base_wave, amp_cutoff);

        let mut resonance_level = u32::from(regs.resonance) << 8;
        if regs.resonance != 0 {
            resonance_level |= 0x2000;
        }
        let resonance_amp = log_mul(resonance_level, sine_level(resonance_gain));
        let resonance_at_amp = log_mul(resonance_amp, wave1_level);

        let term_a = if out_a {
            (res_a.logsin ^ 0x1fff) << 1
        } else if second {
            0x3fff
        } else {
            sine_level(res_a.logsin)
        };
        let resonance_shaped = log_mul(resonance_at_amp, term_a);

        let mut range_terms = 0;
        if out_b {
            range_terms |= sine_level(res_b.logsin);
        }
        if out_a {
            range_terms |= sine_level(res_a.logsin);
        }
        if !out_a && !out_b {
            range_terms |= 0x3fff;
        }
        let wave1 = log_mul(wave1_level, range_terms);

        let mut decay_factor = [127u32, 64, 48, 32, 20, 12, 8, 4][usize::from(regs.resonance_decay & 7)];
        if second {
            decay_factor += 1;
        }

        let decay_position = if second {
            let mut d = (res_b.sum18 >> 5) & 0x1ff;
            let high = (res_b.product_high >> 8) as u32 & 0xffff;
            let same_sign = !((high & 0x1000 != 0) ^ ((res_b.product_low >> 8) & 0x8000 != 0));
            let overflowed = !(same_sign && !res_b.carry18);
            let use_upper = overflowed && high & 0x800 != 0;
            d |= (if use_upper { (res_b.sum18 >> 14) & 15 } else { 0 }) << 9;
            (((!d) & 0x1fff) + 1) << 1
        } else {
            let mut d = (res_a.sum18 >> 5) & 0x1ff;
            let high = (res_a.product_high >> 8) as u32 & 0xffff;
            let in_range = !(res_a.carry18 || high & 0x800 != 0);
            d |= (if in_range { (res_a.sum18 >> 14) & 15 } else { 15 }) << 9;
            d << 1
        };

        let product = (decay_position & 0x3fff) * decay_factor;
        let decay_small = product >> 16 == 0;
        let inverse = negated(((product + 1) >> 2) & 0x3fff, 14);
        let mut attenuation = inverse & 0x3ff;
        if decay_small {
            attenuation |= inverse & 0x3c00;
        }
        let resonance_decayed = log_mul(resonance_shaped, attenuation);

        let term_b = if out_b {
            (res_b.logsin ^ 0x1fff) << 1
        } else if second {
            sine_level(res_b.logsin)
        } else {
            0x3fff
        };
        let wave2_sum = add14(resonance_decayed, term_b, 1);
        let wave2 = gated(wave2_sum);
        let quiet2 = too_quiet_for_sign(wave2_sum);

        let w1 = to_linear(wave1, flip ^ (base_negative ^ second));
        let w2 = to_linear(wave2, !quiet2 && (flip ^ resonance_negative));

        self.mix_waves(w1, w2, ring)
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! LP — Roland MB87420 기반 PCM 재생 칩 (CM-32P 의 32 목소리).
//!
//! 원본: gearmulator `ronaldo/custom_chips/lp/lp.cpp` (GPL-3.0). 원 연구는 ValleyBell. 코러스·트레몰로 목소리는 원본도 아직 흉내 내지 않는다.
//!
//! 원본과 달리 `no_std`·힙 없음이다. 바뀐 점은 둘뿐이다.
//! - 파형 롬(`&[u8]`)을 들고 있지 않고, 롬을 읽는 호출(`read`, `render_sample`)에 인자로 넘긴다.
//! - 인터럽트 콜백이 없다. 지금 선의 높낮이를 [`Lp::irq_level`] 로 읽는다. 보드는 `write`·`read`·`render_sample` 뒤에
//!   이 값을 CPU 에 전해 주면 된다. 원본은 "내렸다 올림"으로 새 가장자리를 만드는데, 값만 보면 그 가장자리를 놓치므로
//!   [`Lp::take_irq_rearm`] 이 `true` 이면 먼저 선을 한 번 내렸다가 [`Lp::irq_level`] 값을 주면 원본과 똑같다.

mod interp;

use interp::INTERPOLATION_ROM;

/// 목소리 하나의 상태 (안쪽 램에서 뽑아 낸 값, 검사·시험용)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceState {
    /// 현재 볼륨 (26비트)
    pub volume: i32,
    /// 뱅크·모드 바이트 (아래 2비트는 뺀 값)
    pub bank_mode: u8,
    /// 한 샘플마다 나아가는 걸음 (14비트 소수)
    pub step: u16,
    /// 엔벨로프 속도 바이트
    pub envelope_rate: u8,
    /// 엔벨로프 목표 바이트
    pub envelope_target: u8,
    /// 현재 주소 (위 18비트 = 롬 바이트, 아래 14비트 = 소수)
    pub address: u32,
    /// 끝 주소 (4바이트 단위)
    pub end: u16,
    /// 루프 주소 (4바이트 단위)
    pub loop_addr: u16,
    /// DPCM 누적값 (부호 있는 12비트)
    pub predictor: i32,
    /// 켜져 있는지
    pub enabled: bool,
}

/// 목소리별 안쪽 상태 (램에 없는 것)
#[derive(Clone, Copy)]
struct VoiceRuntime {
    enabled: bool,
    /// 왕복 루프에서 되돌아오는 중이면 true
    play_direction: bool,
    envelope_active: bool,
}

const IDLE: VoiceRuntime = VoiceRuntime { enabled: false, play_direction: false, envelope_active: false };

const VOICES: usize = 32;
/// 램 한 쪽 크기 (16비트 낱말 136개 — 목소리당 4개 + 여유)
pub const LP1_RAM_WORDS: usize = 136;

/// LP 칩 본체
#[derive(Clone)]
pub struct Lp {
    lp1_ram_a: [u16; LP1_RAM_WORDS],
    lp1_ram_b: [u16; LP1_RAM_WORDS],
    lp2_ram: [u16; VOICES],
    runtime: [VoiceRuntime; VOICES],
    registers: [u8; 0x100],
    irq_queue: [u8; VOICES],
    selected: u8,
    irq_read: u8,
    irq_write: u8,
    irq_count: u8,
    irq_voice: u8,
    irq_current_valid: bool,
    readback: u16,
    irq_line: bool,
    irq_rearm: bool,
}

impl Default for Lp {
    fn default() -> Self {
        Self::new()
    }
}

/// 롬에서 한 바이트 (범위 밖은 0xff)
#[inline]
fn read_rom(rom: &[u8], address: u32) -> u8 {
    match rom.get(address as usize) {
        Some(&b) => b,
        None => 0xff,
    }
}

/// 12비트로 접어 부호 붙이기
#[inline]
fn wrap12(v: i32) -> i32 {
    let v = (v as u32) & 0xfff;
    if v & 0x800 != 0 {
        v as i32 - 0x1000
    } else {
        v as i32
    }
}

/// 롬 주소 한 칸 나아가기 (끝·루프 경계 처리)
#[inline]
fn advance_address(addr: &mut u32, return_leg: &mut bool, alternate: bool, first_step: i32, repeat: u32, end: u32) {
    let boundary = if *return_leg { repeat } else { end };
    let at_boundary = *addr == boundary;
    if !alternate && at_boundary {
        *addr = repeat;
    } else if !at_boundary {
        let d = if *return_leg { first_step.wrapping_neg() } else { first_step };
        *addr = addr.wrapping_add(d as u32) & 0x3ffff;
    }
    *return_leg = alternate && (*return_leg != at_boundary);
}

impl Lp {
    /// 목소리 수
    pub const VOICE_COUNT: usize = VOICES;

    /// 새로 만든다 (리셋 상태, `const` 에서도 쓸 수 있음)
    pub const fn new() -> Self {
        Self {
            lp1_ram_a: [0; LP1_RAM_WORDS],
            lp1_ram_b: [0; LP1_RAM_WORDS],
            lp2_ram: [0; VOICES],
            runtime: [IDLE; VOICES],
            registers: [0; 0x100],
            irq_queue: [0; VOICES],
            selected: 0,
            irq_read: 0,
            irq_write: 0,
            irq_count: 0,
            irq_voice: 0,
            irq_current_valid: false,
            readback: 0,
            irq_line: false,
            irq_rearm: false,
        }
    }

    /// 전원을 다시 넣은 상태로
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    // ---- 인터럽트 선 ----

    /// 인터럽트 선의 지금 높낮이
    #[inline]
    pub fn irq_level(&self) -> bool {
        self.irq_line
    }

    /// 선이 "내렸다 다시 올라간" 일이 있었으면 true 를 주고 표시를 지운다 (보드 설명은 모듈 머리말)
    #[inline]
    pub fn take_irq_rearm(&mut self) -> bool {
        let r = self.irq_rearm;
        self.irq_rearm = false;
        r
    }

    fn irq_pulse(&mut self) {
        self.irq_line = true;
        self.irq_rearm = true;
    }

    fn irq_clear(&mut self) {
        self.irq_line = false;
        self.irq_rearm = false;
    }

    // ---- 램 접근 ----

    fn parameter_word(&self, voice: usize, word: usize) -> u16 {
        if voice >= VOICES || word >= 8 {
            return 0;
        }
        if word < 4 {
            self.lp1_ram_a[voice * 4 + word]
        } else {
            self.lp1_ram_b[voice * 4 + (word - 4)]
        }
    }

    fn set_parameter_word(&mut self, voice: usize, word: usize, value: u16) {
        if voice >= VOICES || word >= 8 {
            return;
        }
        if word < 4 {
            self.lp1_ram_a[voice * 4 + word] = value;
        } else {
            self.lp1_ram_b[voice * 4 + (word - 4)] = value;
        }
    }

    fn current_address(&self, voice: usize) -> u32 {
        self.lp1_ram_b[voice * 4] as u32 | ((self.lp1_ram_b[voice * 4 + 1] as u32) << 16)
    }

    fn predictor(&self, voice: usize) -> i32 {
        if voice >= VOICES {
            return 0;
        }
        let v = (self.lp2_ram[voice] & 0x0fff) as i32;
        if v & 0x800 != 0 {
            v - 0x1000
        } else {
            v
        }
    }

    fn set_predictor(&mut self, voice: usize, value: i32) {
        if voice < VOICES {
            self.lp2_ram[voice] = (value as u16) & 0x0fff;
        }
    }

    fn reg16(&self, offset: usize) -> u16 {
        self.registers[offset] as u16 | ((self.registers[offset + 1] as u16) << 8)
    }

    // ---- CPU 쪽 레지스터 ----

    /// 레지스터 읽기 (`offset` 아래 2비트만 쓴다). 1번은 파형 롬을 읽으므로 `rom` 이 필요하다.
    pub fn read(&mut self, offset: u8, rom: &[u8]) -> u8 {
        match offset & 3 {
            0 => {
                let result = self.irq_voice;
                if self.irq_current_valid {
                    if self.irq_count != 0 {
                        self.irq_voice = self.irq_queue[self.irq_read as usize];
                        self.irq_read = ((self.irq_read as usize + 1) % VOICES) as u8;
                        self.irq_count -= 1;
                        self.irq_pulse();
                    } else {
                        self.irq_current_valid = false;
                        self.irq_clear();
                    }
                }
                result
            }
            1 => {
                let bank = (self.registers[3] & 0x3c) as u32;
                let address = self.registers[9] as u32 | ((self.registers[10] as u32) << 8) | ((self.registers[11] as u32) << 16);
                let address = (((address >> 6) + 2) & 0x3ffff) | (bank << 16);
                read_rom(rom, address)
            }
            2 => self.readback as u8,
            _ => (self.readback >> 8) as u8,
        }
    }

    /// 레지스터 쓰기
    pub fn write(&mut self, offset: u8, data: u8) {
        self.registers[offset as usize] = data;
        let sel = self.selected as usize;
        if offset < 0x10 {
            match offset {
                0x00 => self.set_parameter_word(sel, 0, self.reg16(0)),
                0x02 => self.set_parameter_word(sel, 1, self.reg16(2)),
                0x04 => self.set_parameter_word(sel, 2, self.reg16(4)),
                0x06 => {
                    let value = self.reg16(6);
                    self.set_parameter_word(sel, 3, value);
                    // 쓸 때마다 새 구간이 시작된다. 속도 00 은 끝났다는 신호 없이 그대로 붙든다.
                    let rt = &mut self.runtime[sel];
                    rt.envelope_active = rt.enabled && (value & 0xff) != 0;
                }
                0x08 => self.set_parameter_word(sel, 4, self.reg16(8)),
                0x0a => self.set_parameter_word(sel, 5, self.reg16(10)),
                0x0c => self.set_parameter_word(sel, 6, self.reg16(12)),
                0x0e => self.set_parameter_word(sel, 7, self.reg16(14)),
                _ => {}
            }
            return;
        }

        match offset {
            0x11 | 0x13 | 0x15 | 0x17 => {
                let first = (((offset >> 1) & 3) * 8) as usize;
                for i in 0..8usize {
                    let enabled = data & (1 << i) != 0;
                    if enabled && !self.runtime[first + i].enabled {
                        self.runtime[first + i].play_direction = false;
                        self.runtime[first + i].envelope_active = true;
                        self.set_predictor(first + i, 0);
                    }
                    self.runtime[first + i].enabled = enabled;
                }
            }
            0x10 => self.readback = self.parameter_word((data & 0x1f) as usize, 0),
            0x12 => self.readback = self.parameter_word((data & 0x1f) as usize, 1),
            0x14 => self.readback = self.parameter_word((data & 0x1f) as usize, 2),
            0x16 => self.readback = self.parameter_word((data & 0x1f) as usize, 3),
            0x18 => self.readback = self.parameter_word((data & 0x1f) as usize, 4),
            0x1a => self.readback = self.parameter_word((data & 0x1f) as usize, 5),
            0x1c => self.readback = self.parameter_word((data & 0x1f) as usize, 6),
            0x1e => self.readback = self.parameter_word((data & 0x1f) as usize, 7),
            0x1f => self.selected = data & 0x1f,
            _ => {}
        }
    }

    // ---- 한 샘플 만들기 ----

    /// 32 목소리의 한 샘플씩을 만든다 (꺼진 목소리는 0). `rom` 은 파형 롬.
    pub fn render_sample(&mut self, rom: &[u8]) -> [i32; 32] {
        let mut result = [0i32; VOICES];
        for i in 0..VOICES {
            if !self.runtime[i].enabled {
                continue;
            }
            let b = i * 4;
            let w0 = self.lp1_ram_a[b];
            let w1 = self.lp1_ram_a[b + 1];
            let step = self.lp1_ram_a[b + 2] as u32;
            let envelope = self.lp1_ram_a[b + 3];
            let mut volume = w0 as i32 | (((w1 & 0x03ff) as i32) << 16);
            let bank_mode = ((w1 >> 8) as u8) & 0xfc;
            let envelope_rate = envelope as u8;
            let envelope_target = (envelope >> 8) as u8;
            let voice_address = self.current_address(i);
            let end = self.lp1_ram_b[b + 2] as u32;
            let loop_w = self.lp1_ram_b[b + 3] as u32;

            let high_phase = (voice_address >> 14) & 0x3ffff;
            let old_sub = voice_address & 0x3fff;
            let interp_phase = ((old_sub >> 7) & 0x7f) as usize;
            let alternate = bank_mode & 0x80 != 0;
            let sub_phase = old_sub + step;
            let crossed = (sub_phase >> 14) as usize;
            let rom_bank = (((bank_mode & 0x3c) >> 2) as u32) << 18;
            let first_step: i32 = if bank_mode & 0x40 != 0 { -1 } else { 1 };
            let loop_address = loop_w << 2;
            let end_address = end << 2;
            // 루프 주소의 바이트는 DPCM 기준점이고, 되풀이는 그다음 바이트부터 시작한다 (원본 주석 참고).
            let repeat = if loop_address == end_address {
                loop_address
            } else {
                loop_address.wrapping_add(first_step as u32) & 0x3ffff
            };

            // 세 보간점과 넘어간 바이트 수만큼만 읽으면 된다 (최대 5)
            let fetches = if crossed > 3 { crossed.min(5) } else { 3 };
            let mut deltas = [0i32; 5];
            let mut address = high_phase;
            let mut return_leg = self.runtime[i].play_direction;
            let mut next_address = address;
            let mut next_return_leg = return_leg;
            for (fetch, d) in deltas.iter_mut().enumerate().take(fetches) {
                *d = decode_sample(read_rom(rom, rom_bank | address) as i8);
                advance_address(&mut address, &mut return_leg, alternate, first_step, repeat, end_address);
                if crossed == fetch + 1 {
                    next_address = address;
                    next_return_leg = return_leg;
                }
            }

            let initial = self.predictor(i);
            let mut reference = initial;
            for d in deltas.iter().take(crossed) {
                reference = wrap12(reference + *d);
            }
            let mut sample = initial;
            for (tap, d) in deltas.iter().enumerate().take(3) {
                sample += (INTERPOLATION_ROM[tap][interp_phase] as i32 * *d) >> 12;
            }
            self.set_predictor(i, reference);

            let new_addr = (next_address << 14) | (sub_phase & 0x3fff);
            self.lp1_ram_b[b] = new_addr as u16;
            self.lp1_ram_b[b + 1] = (new_addr >> 16) as u16;
            self.runtime[i].play_direction = next_return_leg;

            let target = Self::envelope_level(envelope_target);
            let increment = Self::envelope_increment(envelope_rate);
            let mut env_active = self.runtime[i].envelope_active;
            if envelope_rate == 0 || envelope_rate == 0xff {
                if envelope_rate == 0xff {
                    volume = target;
                }
                env_active = false;
            }
            let increasing = volume < target;
            let decreasing = volume > target;
            let segment_active = env_active;
            let mut complete = false;
            if increasing || decreasing {
                volume += if increasing { increment } else { -increment };
                let overshot = (increasing && volume >= target) || (decreasing && volume <= target);
                if overshot {
                    volume = target;
                    env_active = false;
                    complete = true;
                } else {
                    env_active = envelope_rate != 0;
                }
            } else {
                env_active = false;
                complete = segment_active;
            }
            self.runtime[i].envelope_active = env_active;
            if complete {
                self.signal_envelope_complete(i as u8);
            }
            self.lp1_ram_a[b] = volume as u16;
            self.lp1_ram_a[b + 1] = (w1 & 0xfc00) | (((volume as u32) >> 16) & 0x03ff) as u16;
            result[i] = ((sample as i64 * (volume >> 10) as i64) >> 10) as i32;
        }
        result
    }

    fn signal_envelope_complete(&mut self, voice: u8) {
        if !self.irq_current_valid {
            self.irq_voice = voice;
            self.irq_current_valid = true;
            self.irq_pulse();
        } else if (self.irq_count as usize) < VOICES {
            self.irq_queue[self.irq_write as usize] = voice;
            self.irq_write = ((self.irq_write as usize + 1) % VOICES) as u8;
            self.irq_count += 1;
        }
    }

    // ---- 곡선 ----

    /// 엔벨로프 목표 바이트 → 볼륨 (시프트·가수 논리로 만든 실측 곡선)
    pub fn envelope_level(value: u8) -> i32 {
        if value < 0x30 {
            return 0;
        }
        let mantissa = 0x10 | (value & 0x0f) as u32;
        let shift = (value >> 4) as i32 - 7;
        let units = if shift >= 0 { mantissa << shift } else { mantissa >> -shift };
        (units << 13) as i32
    }

    /// 엔벨로프 속도 바이트 → 한 샘플당 볼륨 증가량
    pub fn envelope_increment(value: u8) -> i32 {
        if value == 0 {
            return 0;
        }
        if value < 0x80 {
            return ((8u32 | (value & 7) as u32) << (3 + (value >> 3) as u32)) as i32;
        }
        let group = ((value - 0x80) >> 3) as u32;
        let mantissa = 16u32 - (value & 7) as u32;
        if group < 15 {
            (mantissa << (14 - group)) as i32
        } else {
            (8u32 - (value & 7) as u32) as i32
        }
    }

    /// 보간 계수 (`tap` 0..3, `phase` 아래 7비트). 칸이 없으면 0.
    pub fn interpolation_weight(tap: usize, phase: u8) -> i32 {
        match INTERPOLATION_ROM.get(tap) {
            Some(row) => row[(phase & 0x7f) as usize] as i32,
            None => 0,
        }
    }

    // ---- 들여다보기 ----

    /// 그 목소리가 켜져 있는가
    pub fn voice_enabled(&self, voice: usize) -> bool {
        voice < VOICES && self.runtime[voice].enabled
    }

    /// 켜진 목소리 수
    pub fn active_voice_count(&self) -> usize {
        self.runtime.iter().filter(|r| r.enabled).count()
    }

    /// 목소리 상태 (범위 밖이면 전부 0)
    pub fn voice_state(&self, voice: usize) -> VoiceState {
        if voice >= VOICES {
            return VoiceState::default();
        }
        let bank_volume = self.parameter_word(voice, 1);
        let envelope = self.parameter_word(voice, 3);
        VoiceState {
            volume: self.current_volume(voice),
            bank_mode: ((bank_volume >> 8) & 0xfc) as u8,
            step: self.parameter_word(voice, 2),
            envelope_rate: envelope as u8,
            envelope_target: (envelope >> 8) as u8,
            address: self.current_address(voice),
            end: self.parameter_word(voice, 6),
            loop_addr: self.parameter_word(voice, 7),
            predictor: self.predictor(voice),
            enabled: self.runtime[voice].enabled,
        }
    }

    fn current_volume(&self, voice: usize) -> i32 {
        self.parameter_word(voice, 0) as i32 | (((self.parameter_word(voice, 1) & 0x03ff) as i32) << 16)
    }

    /// 인터럽트 번호가 읽기를 기다리는 중인가
    pub fn interrupt_active(&self) -> bool {
        self.irq_current_valid
    }

    /// 줄 서 있는 인터럽트 수
    pub fn queued_interrupts(&self) -> usize {
        self.irq_count as usize
    }

    /// 램 A (볼륨·모드·걸음·엔벨로프, 목소리당 4낱말)
    pub fn lp1_ram_a(&self) -> &[u16; LP1_RAM_WORDS] {
        &self.lp1_ram_a
    }

    /// 램 B (주소·끝·루프, 목소리당 4낱말)
    pub fn lp1_ram_b(&self) -> &[u16; LP1_RAM_WORDS] {
        &self.lp1_ram_b
    }

    /// 램 2 (목소리별 12비트 DPCM 누적값)
    pub fn lp2_ram(&self) -> &[u16; VOICES] {
        &self.lp2_ram
    }
}

/// 로그식 DPCM 한 바이트를 차분값으로 풀기
#[inline]
fn decode_sample(data: i8) -> i32 {
    let d = data as i32;
    let value = d.abs();
    let shift = (value >> 4) as u32;
    let value = value & 0x0f;
    let mag = if shift != 0 { (0x10 + value) << (shift - 1) } else { value };
    if d < 0 {
        -mag
    } else {
        mag
    }
}

// made in Kim.T.W. 수정일 : 2026-12-10
//! XP 의 호스트 창구 — CPU 가 0x0000~0x3fff 창으로 읽고 쓰는 레지스터 (넓은 레지스터는 16비트 두 번에 걸쳐 읽고 쓴다).
//!
//! 원본: gearmulator `ronaldo/custom_chips/xp/xp_host.cpp` (GPL-3.0).
//! SC-88 보드는 페이지 0xE 의 0x0000~0x3fff 를 바이트 단위로 [`Xp::host_read8`]·[`Xp::host_write8`] 에 넘긴다.
//! 읽기만 파형 롬을 만질 수 있으므로 읽는 호출은 `&WaveRoms` 를 받는다 (쓰기는 롬과 무관).

use super::common::*;
use super::{host_address as addr, wave_control as wc, VoicePhase, VoiceState, WaveRoms, Xp, MAX_VOICES};
use super::dsp::{iram3_partition_count, IRAM_SLOTS, PROGRAM_SLOTS};

/// 목소리 하나의 "넓은" 레지스터를 뱅크 번호로 찾는다 (값 자리와 비트 폭). 없는 뱅크는 `None`.
fn voice_wide_field(v: &mut VoiceState, bank: u16) -> Option<(&mut u32, u8)> {
    Some(match bank {
        addr::WAVE_CONTROL_0000 => (&mut v.wave_control_0000, 20),
        addr::SAMPLE_CURRENT_0100 => (&mut v.sample_current_0100, 20),
        addr::SAMPLE_LOOP_0200 => (&mut v.sample_loop_0200, 20),
        addr::SAMPLE_END_0300 => (&mut v.sample_end_0300, 20),
        addr::WAVE_FETCH_STATE_0400 => (&mut v.wave_fetch_state_0400, 20),
        addr::DPCM_ACCUMULATOR_0C00 => (&mut v.dpcm_accumulator_0c00, 18),
        addr::PITCH_INCREMENT_0D00 => (&mut v.pitch_increment_0d00, 18),
        addr::ADDRESS_FRACTION_0E00 => (&mut v.address_fraction_0e00, 18),
        addr::PLAYBACK_STATE_CONFIG_1000 => (&mut v.playback_state_config_1000, 18),
        addr::TVF_Q_DESTINATION_1100 => (&mut v.tvf_q_destination_1100, 18),
        addr::PITCH_DESTINATION_1200 => (&mut v.pitch_destination_1200, 18),
        addr::TVF_F_DESTINATION_1300 => (&mut v.tvf_f_destination_1300, 18),
        addr::AMP_MOD_DESTINATION_1400 => (&mut v.amp_mod_destination_1400, 18),
        addr::AMP_DESTINATION_1500 => (&mut v.amp_destination_1500, 18),
        addr::TVF_Q_RAMP_1600 => (&mut v.tvf_q_ramp_1600, 18),
        addr::PITCH_RAMP_1700 => (&mut v.pitch_ramp_1700, 18),
        addr::TVF_F_RAMP_1800 => (&mut v.tvf_f_ramp_1800, 18),
        addr::AMP_MOD_RAMP_1900 => (&mut v.amp_mod_ramp_1900, 18),
        addr::AMP_RAMP_1A00 => (&mut v.amp_ramp_1a00, 18),
        addr::PITCH_CURRENT_1B00 => (&mut v.pitch_current_1b00, 18),
        addr::TVF_F_CURRENT_1C00 => (&mut v.tvf_f_current_1c00, 18),
        addr::AMP_MOD_CURRENT_1D00 => (&mut v.amp_mod_current_1d00, 18),
        addr::AMP_CURRENT_1E00 => (&mut v.amp_current_1e00, 18),
        addr::FILTER_CONFIG_2000 => (&mut v.filter_config_2000, 20),
        addr::TVF_Q_CURRENT_2100 => (&mut v.tvf_q_current_2100, 20),
        addr::TVF_F_COEFFICIENT_2200 => (&mut v.tvf_f_coefficient_2200, 20),
        addr::COMBINED_AMP_2300 => (&mut v.combined_amp_2300, 20),
        addr::PITCH_STEP_2400 => (&mut v.pitch_step_2400, 20),
        addr::TVF_F_STEP_2500 => (&mut v.tvf_f_step_2500, 20),
        addr::AMP_STEP_2600 => (&mut v.amp_step_2600, 20),
        addr::FILTER_BP_2800 => (&mut v.filter_bp_2800, 24),
        addr::FILTER_LP_2900 => (&mut v.filter_lp_2900, 24),
        addr::FILTER_OUTPUT_2A00 => (&mut v.filter_output_2a00, 24),
        _ => return None,
    })
}

impl Xp {
    /// 목소리 넓은 레지스터: (목소리 번호, 값 자리, 폭)
    fn find_voice_wide_register(&mut self, address: u16) -> Option<(usize, u8)> {
        let bank = address & 0xff00;
        let voice = ((address & 0x00ff) / VOICE_WIDE_STRIDE) as usize;
        if voice >= MAX_VOICES {
            return None;
        }
        voice_wide_field(&mut self.voices[voice], bank).map(|(_, width)| (voice, width))
    }

    /// DSP 쪽 넓은 레지스터(IRAM1/2/3, PRAM)의 폭. 읽기: 값 복사. 없으면 `None`.
    fn dsp_wide_read(&self, address: u16) -> Option<(u32, u8)> {
        if (addr::IRAM1_3000..IRAM_END).contains(&address) {
            let bank = ((address - addr::IRAM1_3000) >> 8) as usize;
            let slot = ((address & 0x00ff) / VOICE_WIDE_STRIDE) as usize;
            if slot >= IRAM_SLOTS {
                return None;
            }
            return match bank {
                0 => Some((self.dsp.state.iram[0][slot], 24)),
                1 => Some((self.dsp.state.iram[1][slot], 24)),
                2 => Some((self.dsp.state.iram[2][slot], 26)),
                _ => None,
            };
        }
        if (addr::PRAM_3400..PRAM_END).contains(&address) {
            let slot = ((address - addr::PRAM_3400) / VOICE_WIDE_STRIDE) as usize;
            if slot < PROGRAM_SLOTS {
                return Some((self.dsp.pram[slot], 28));
            }
        }
        None
    }

    /// IRAM1/2/3 쓰기 (PRAM 은 따로 처리). 처리했으면 true.
    fn dsp_wide_write(&mut self, address: u16, value: u32) -> bool {
        if (addr::IRAM1_3000..IRAM_END).contains(&address) {
            let bank = ((address - addr::IRAM1_3000) >> 8) as usize;
            let slot = ((address & 0x00ff) / VOICE_WIDE_STRIDE) as usize;
            if slot >= IRAM_SLOTS {
                return false;
            }
            match bank {
                0 => self.dsp.state.iram[0][slot] = value & width_mask(24),
                1 => self.dsp.state.iram[1][slot] = value & width_mask(24),
                2 => self.dsp.state.iram[2][slot] = value & width_mask(26),
                _ => return false,
            }
            return true;
        }
        false
    }

    fn translate_voice_window_address(&self, address: u16) -> u16 {
        let offset = address - addr::VOICE_WINDOW_3940;
        let bank = (offset >> 2) << 8;
        let half = offset & 2;
        bank | (self.regs.voice_window_select_3934 as u16 * VOICE_WIDE_STRIDE) | half
    }

    fn translate_voice_mixer_window_address(&self, address: u16) -> u16 {
        let send = (address - addr::VOICE_MIXER_WINDOW_39F8) >> 1;
        addr::MIXER_A_3A00 + send * 0x80 + self.regs.voice_window_select_3934 as u16 * VOICE_NARROW_STRIDE
    }

    /// 넓은 레지스터 읽기의 호스트 쪽: 아래 낱말(+0) 읽기는 래치만 잡고, 위 낱말(+2) 읽기가 값을 읽기 래치에 올린다. 반환은 늘 0.
    fn read_wide(&mut self, value: u32, width: u8, address: u16) -> u16 {
        if (address & 2) == 0 {
            return 0;
        }
        self.regs.readback_latch = value & width_mask(width);
        0
    }

    /// 넓은 레지스터 쓰기: 앞 낱말(+0)은 래치에 두고, 뒤 낱말(+2)이 두 낱말을 합쳐 폭만큼 남긴다.
    fn wide_write_value(&mut self, width: u8, address: u16, value: u16) -> Option<u32> {
        if (address & 2) == 0 {
            self.regs.wide_write_latch = value;
            return None;
        }
        Some((((self.regs.wide_write_latch as u32) << 16) | value as u32) & width_mask(width))
    }

    /// 파형 롬 들창 읽기: 읽은 바이트(8비트 롬) 또는 낱말(16비트 롬)을 읽기 래치에 올린다. 반환은 늘 0.
    fn read_wave_rom(&mut self, address: u16, roms: &WaveRoms) -> u16 {
        let chip_select = ((self.regs.wave_rom_bank >> 4) & 7) as usize;
        let cfg = self.regs.rom_cfg[chip_select];
        let high_address = (((self.regs.wave_rom_bank & 0x0f) as usize) >> cfg.aperture_bank_shift) << 20;
        let page_address = ((self.regs.wave_rom_page & 0x03ff) as usize) << 10;
        let window_address = (address - addr::WAVE_ROM_APERTURE_3C00) as usize;
        let rom_address = high_address | page_address | window_address;
        let data = roms.cs[chip_select];
        if data.is_empty() {
            // 꽂지 않은 칩 선택선은 0 을 읽는다.
            self.regs.readback_latch = 0;
            return 0;
        }
        let read_size = if cfg.wide { 2 } else { 1 };
        if rom_address + read_size > data.len() {
            self.regs.readback_latch = 0;
            return 0;
        }
        self.regs.readback_latch = data[rom_address] as u32;
        if read_size == 2 {
            self.regs.readback_latch |= (data[rom_address + 1] as u32) << 8;
        }
        0
    }

    fn write_release_mask(&mut self, word: usize, value: u16) {
        for bit in 0..16 {
            let v = &mut self.voices[word * 16 + bit];
            let released = (value & (1u16 << bit)) != 0;
            if v.reset_shadow && !released {
                v.reset_released = false;
                v.phase = VoicePhase::Parked;
            }
            v.reset_shadow = released;
        }
    }

    fn commit_released_voices(&mut self) {
        for v in self.voices.iter_mut() {
            if v.reset_shadow && !v.reset_released {
                v.reset_released = true;
                v.phase = VoicePhase::Preload;
            }
        }
    }

    /// 16비트 읽기 (주소는 짝수만 뜻이 있다). 읽은 뒤 인터럽트 선을 갱신한다.
    pub fn host_read(&mut self, address: u16, roms: &WaveRoms) -> u16 {
        let result = self.host_read_internal(address, roms);
        self.update_interrupt_line();
        result
    }

    /// 8비트 읽기 (SC-88 보드는 이것으로 읽는다). 16비트 롬은 한 번에 낱말 하나를 읽어 짝수·홀수 바이트로 나눠 주고,
    /// 8비트 롬은 바이트 주소마다 따로 들창 읽기를 일으킨다 (결과는 0x3910 으로 모은다).
    pub fn host_read8(&mut self, address: u16, roms: &WaveRoms) -> u8 {
        let address = address & 0x3fff;
        if (addr::WAVE_ROM_APERTURE_3C00..WAVE_ROM_APERTURE_END).contains(&address) {
            let chip_select = ((self.regs.wave_rom_bank >> 4) & 7) as usize;
            if !self.regs.rom_cfg[chip_select].wide {
                self.read_wave_rom(address, roms);
                self.host_read_address = 0xffff;
                return 0;
            }
        }
        let word_address = address & !1u16;
        if (address & 1) == 0 || self.host_read_address != word_address {
            self.host_read_word = self.host_read(word_address, roms);
            self.host_read_address = word_address;
        }
        if (address & 1) == 0 {
            return (self.host_read_word >> 8) as u8;
        }
        self.host_read_address = 0xffff;
        self.host_read_word as u8
    }

    fn host_read_internal(&mut self, address: u16, roms: &WaveRoms) -> u16 {
        if (address & 1) != 0 {
            return 0;
        }

        if (addr::VOICE_WINDOW_3940..addr::VOICE_WINDOW_END_39F0).contains(&address) {
            let translated = self.translate_voice_window_address(address);
            return self.host_read_internal(translated, roms);
        }
        if (addr::VOICE_MIXER_WINDOW_39F8..addr::VOICE_MIXER_WINDOW_END_3A00).contains(&address) {
            let translated = self.translate_voice_mixer_window_address(address);
            return self.host_read_internal(translated, roms);
        }

        if let Some((voice, width)) = self.find_voice_wide_register(address) {
            let bank = address & 0xff00;
            let value = match voice_wide_field(&mut self.voices[voice], bank) {
                Some((field, _)) => *field,
                None => 0,
            };
            return self.read_wide(value, width, address);
        }

        if (addr::WAVE_BUFFER_0800..WAVE_BUFFER_END).contains(&address) {
            let offset = (address - addr::WAVE_BUFFER_0800) as usize;
            let cell = offset >> 7;
            let voice = (offset & 0x7f) / VOICE_NARROW_STRIDE as usize;
            self.regs.readback_latch = (self.voices[voice].wave_circular_buffer_0800[cell] & 0x0fff) as u32;
            return 0;
        }

        if (addr::TVA_GAIN_2700..TVA_GAIN_END).contains(&address) {
            // RAM O 는 64x16 이지만 평범한 4바이트 목소리 칸을 쓴다. 읽을 수 있는 반쪽은 slot+2 의 아래 낱말뿐이고, 기준 읽기는 래치를 옮기지 않는다.
            if (address & 2) != 0 {
                let voice = ((address - addr::TVA_GAIN_2700) / VOICE_WIDE_STRIDE) as usize;
                self.regs.readback_latch = self.voices[voice].tva_gain_2700 as u32;
            }
            return 0;
        }

        if let Some((value, width)) = self.dsp_wide_read(address) {
            return self.read_wide(value, width, address);
        }

        if (addr::CRAM_2C00..CRAM_END).contains(&address) {
            let slot = ((address - addr::CRAM_2C00) / VOICE_NARROW_STRIDE) as usize;
            self.regs.readback_latch = self.dsp.cram[slot] as u32;
            return 0;
        }

        if (addr::IRAM3_TARGETS_3300..IRAM3_TARGETS_END).contains(&address) {
            self.regs.readback_latch = 0;
            return 0;
        }

        if (addr::MIXER_A_3A00..MIXER_END).contains(&address) {
            let offset = (address - addr::MIXER_A_3A00) as usize;
            let mixer_index = offset >> 7;
            let voice = (offset & 0x7f) / VOICE_NARROW_STRIDE as usize;
            self.regs.readback_latch = self.voices[voice].mixer_3a00[mixer_index] as u32;
            return 0;
        }

        if (addr::WAVE_ROM_APERTURE_3C00..WAVE_ROM_APERTURE_END).contains(&address) {
            return self.read_wave_rom(address, roms);
        }

        match address {
            addr::VOICE_RESET_3900 | 0x3902 | 0x3904 | 0x3906 => {
                self.commit_released_voices();
                0
            }
            0x3908 | 0x390a | 0x390c | 0x390e => {
                let cs = (address - addr::WAVE_ROM_CONFIG_3908) as usize;
                self.regs.wave_rom_config[cs] as u16 | ((self.regs.wave_rom_config[cs + 1] as u16) << 8)
            }
            addr::READBACK_LOW_3910 => self.regs.readback_latch as u16,
            addr::READBACK_HIGH_3912 => (self.regs.readback_latch >> 16) as u16,
            addr::HIGHEST_VOICE_3914 => self.regs.highest_voice,
            addr::DSP_CONTROL_3916 => 0,
            addr::IRQ_STATUS_CONFIG_3918 => self.regs.irq_status,
            addr::IRQ_ACKNOWLEDGE_391A => {
                self.regs.interrupt = false;
                self.regs.irq_acknowledge
            }
            addr::READBACK_STATUS_391C => {
                // 바쁨 비트 7 은 펌웨어에 보이지만 호스트 처리 시간은 아직 사이클 단위로 흉내 내지 않는다.
                if (self.regs.diagnostic_select_3930 & 0x07ff) >= 0x05a0 {
                    0x0040
                } else {
                    0
                }
            }
            addr::WAVE_ROM_PAGE_3920 => self.regs.wave_rom_page,
            addr::WAVE_ROM_BANK_3922 => self.regs.wave_rom_bank,
            addr::SERIAL_AUDIO0_3924 => self.regs.serial_audio_config[0],
            addr::SERIAL_AUDIO1_3926 => self.regs.serial_audio_config[1],
            addr::VOICE_WINDOW_SELECT_3934 => 0,
            0x3928 | 0x392a | 0x392c | 0x392e => {
                self.regs.iram3_ramp_rates[((address - addr::IRAM3_RAMP_RATES_3928) / VOICE_NARROW_STRIDE) as usize]
            }
            // 흉내 내지 않은 호스트 레지스터는 0 으로 읽힌다 (실제 동작 미확인).
            _ => 0,
        }
    }

    /// 16비트 쓰기. 쓴 뒤 인터럽트 선을 갱신한다 (쓰기는 롬을 만지지 않는다).
    pub fn host_write(&mut self, address: u16, value: u16) {
        self.host_write_internal(address, value);
        self.update_interrupt_line();
    }

    /// 8비트 쓰기 (SC-88 보드는 이것으로 쓴다). 짝수 바이트는 모아 두고, 홀수 바이트가 오면 낱말로 합쳐 쓴다.
    pub fn host_write8(&mut self, address: u16, value: u8) {
        let address = address & 0x3fff;
        self.host_write_bytes[address as usize] = value;
        self.host_read_address = 0xffff;
        if (address & 1) == 0 {
            return;
        }
        let word_address = address - 1;
        let word = ((self.host_write_bytes[word_address as usize] as u16) << 8) | value as u16;
        self.host_write(word_address, word);
    }

    fn host_write_internal(&mut self, address: u16, value: u16) {
        if (address & 1) != 0 {
            return;
        }

        if (addr::VOICE_WINDOW_3940..addr::VOICE_WINDOW_END_39F0).contains(&address) {
            let translated = self.translate_voice_window_address(address);
            self.host_write_internal(translated, value);
            return;
        }
        if (addr::VOICE_MIXER_WINDOW_39F8..addr::VOICE_MIXER_WINDOW_END_3A00).contains(&address) {
            let translated = self.translate_voice_mixer_window_address(address);
            self.host_write_internal(translated, value);
            return;
        }

        if let Some((voice, width)) = self.find_voice_wide_register(address) {
            // 도는 생산자는 파형 제어를 쓸 때 "살아 있음"(비트 7)과 첫 루프 표지 단계(비트 17)를 지킨다. 파형 엔진을 멈추는 쓰기만 예외.
            // 뮤트를 요청하는 쓰기도 그것들을 지닌다 (도는 목소리에 88001 을 쓴 뒤 0000 이 C8081 로 읽힌다 — SC-88 XP 에서 잰 것).
            let wave_control = (address & 0xff02) == (addr::WAVE_CONTROL_0000 | 2);
            let before = self.voices[voice].wave_control_0000;
            let bank = address & 0xff00;
            if let Some(joined) = self.wide_write_value(width, address, value)
                && let Some((field, _)) = voice_wide_field(&mut self.voices[voice], bank)
            {
                *field = joined;
            }
            let v = &mut self.voices[voice];
            if wave_control && v.phase == VoicePhase::Running && (v.wave_control_0000 & wc::WAVE_ENGINE_HALT) == 0 {
                v.wave_control_0000 |= before & (wc::FCE_DPCM_EXPONENT0_OR_PRODUCER_LIVE | wc::LOOP_MARKER_FIRST_STAGE);
            }
            if (address & 0xff02) == (addr::AMP_RAMP_1A00 | 2) {
                // 곡선 2 쓰기는 쓴 때부터 (잡혔든 아니든) 곡선 3 으로 읽힌다. 줄기 진입(절반값 목적지, 누산 0)은 다음 서비스가 한다.
                if (v.amp_ramp_1a00 & RAMP_CURVE_MASK) == 0x08000 {
                    v.amp_ramp_1a00 |= RAMP_TRUNK_COMPLETE;
                    v.amp_curve2_entry_pending = true;
                }
            }
            return;
        }

        if (addr::WAVE_BUFFER_0800..WAVE_BUFFER_END).contains(&address) {
            let offset = (address - addr::WAVE_BUFFER_0800) as usize;
            let cell = offset >> 7;
            let voice = (offset & 0x7f) / VOICE_NARROW_STRIDE as usize;
            self.voices[voice].wave_circular_buffer_0800[cell] = value & 0x0fff;
            return;
        }

        if (addr::TVA_GAIN_2700..TVA_GAIN_END).contains(&address) {
            if (address & 2) == 0 {
                self.regs.wide_write_latch = value;
            } else {
                let voice = ((address - addr::TVA_GAIN_2700) / VOICE_WIDE_STRIDE) as usize;
                self.voices[voice].tva_gain_2700 = value;
            }
            return;
        }

        if (addr::PRAM_3400..PRAM_END).contains(&address) {
            let slot = ((address - addr::PRAM_3400) / VOICE_WIDE_STRIDE) as usize;
            if slot >= PROGRAM_SLOTS {
                return;
            }
            if (address & 2) == 0 {
                self.regs.wide_write_latch = value;
            } else {
                let word = ((self.regs.wide_write_latch as u32) << 16) | value as u32;
                self.dsp.write_pram(slot, word);
            }
            return;
        }

        if (addr::IRAM1_3000..IRAM_END).contains(&address) {
            let slot = ((address & 0x00ff) / VOICE_WIDE_STRIDE) as usize;
            let bank = ((address - addr::IRAM1_3000) >> 8) as usize;
            if slot < IRAM_SLOTS && bank < 3 {
                let width = if bank == 2 { 26 } else { 24 };
                if let Some(joined) = self.wide_write_value(width, address, value) {
                    self.dsp_wide_write(address, joined);
                }
            }
            return;
        }

        if (addr::CRAM_2C00..CRAM_END).contains(&address) {
            let slot = ((address - addr::CRAM_2C00) / VOICE_NARROW_STRIDE) as usize;
            self.dsp.write_cram(slot, value);
            return;
        }

        if (addr::IRAM3_TARGETS_3300..IRAM3_TARGETS_END).contains(&address) {
            let slot = ((address - addr::IRAM3_TARGETS_3300) / VOICE_NARROW_STRIDE) as usize;
            let partitions = iram3_partition_count(self.regs.serial_audio_config[1]);
            self.dsp.set_iram3_target(slot, value, partitions);
            return;
        }

        if (addr::MIXER_A_3A00..MIXER_END).contains(&address) {
            let offset = (address - addr::MIXER_A_3A00) as usize;
            let mixer_index = offset >> 7;
            let voice = (offset & 0x7f) / VOICE_NARROW_STRIDE as usize;
            self.voices[voice].mixer_3a00[mixer_index] = value;
            return;
        }

        match address {
            addr::VOICE_RESET_3900 | 0x3902 | 0x3904 | 0x3906 => {
                self.write_release_mask(((address - addr::VOICE_RESET_3900) / VOICE_NARROW_STRIDE) as usize, value);
            }
            0x3908 | 0x390a | 0x390c | 0x390e => {
                let cs = (address - addr::WAVE_ROM_CONFIG_3908) as usize;
                self.regs.wave_rom_config[cs] = value as u8;
                self.regs.wave_rom_config[cs + 1] = (value >> 8) as u8;
            }
            addr::HIGHEST_VOICE_3914 => self.regs.highest_voice = value,
            addr::DSP_CONTROL_3916 => self.regs.dsp_control = value,
            addr::IRQ_STATUS_CONFIG_3918 => self.regs.irq_config_mask = value,
            addr::WAVE_ROM_PAGE_3920 => self.regs.wave_rom_page = value,
            addr::WAVE_ROM_BANK_3922 => self.regs.wave_rom_bank = value,
            addr::SERIAL_AUDIO0_3924 => self.regs.serial_audio_config[0] = value,
            addr::SERIAL_AUDIO1_3926 => self.regs.serial_audio_config[1] = value,
            0x3928 | 0x392a | 0x392c | 0x392e => {
                self.regs.iram3_ramp_rates[((address - addr::IRAM3_RAMP_RATES_3928) / VOICE_NARROW_STRIDE) as usize] = value;
            }
            addr::DIAGNOSTIC_SELECT_3930 => self.regs.diagnostic_select_3930 = value,
            addr::SERIAL_FORMAT_3932 => self.regs.serial_format_3932 = value,
            addr::VOICE_WINDOW_SELECT_3934 => self.regs.voice_window_select_3934 = (value & 0x3f) as u8,
            // 흉내 내지 않은 호스트 레지스터에 쓰면 무시한다.
            _ => {}
        }
    }
}

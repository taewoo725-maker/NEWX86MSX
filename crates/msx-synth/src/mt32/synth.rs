// made in Kim.T.W. 수정일 : 2026-12-07
//! 합성기 본체 로직 — `Synth.cpp`: 열기(ROM 해독·음색 초기화), MIDI 짧은 메시지·SysEx 처리, 메모리 영역, 시스템 설정, 리셋.
//!
//! `Core` 의 메서드. 사건 큐·바이트 해석기·렌더 임시 버퍼는 `Synth`(mod.rs) 쪽에 두어 빌림이 겹치지 않게 했다.

use super::analog::Analog;
use super::core::*;
use super::rom::{identify_control, identify_pcm, CONTROL_ROM_MAPS};

pub const SYSEX_MANUFACTURER_ROLAND: u8 = 0x41;
pub const SYSEX_MDL_MT32: u8 = 0x16;
pub const SYSEX_MDL_D50: u8 = 0x14;
pub const SYSEX_CMD_RQ1: u8 = 0x11;
pub const SYSEX_CMD_DT1: u8 = 0x12;
pub const SYSEX_CMD_WSD: u8 = 0x40;
pub const SYSEX_CMD_RQD: u8 = 0x41;
pub const SYSEX_CMD_DAT: u8 = 0x42;
pub const SYSEX_CMD_EOD: u8 = 0x45;
pub const DEFAULT_MASTER_VOLUME: u8 = 100;

pub const SYSTEM_MASTER_TUNE_OFF: u32 = 0;
pub const SYSTEM_REVERB_MODE_OFF: u32 = 1;
pub const SYSTEM_REVERB_LEVEL_OFF: u32 = 3;
pub const SYSTEM_RESERVE_SETTINGS_START_OFF: u32 = 4;
pub const SYSTEM_RESERVE_SETTINGS_END_OFF: u32 = 12;
pub const SYSTEM_CHAN_ASSIGN_START_OFF: u32 = 13;
pub const SYSTEM_CHAN_ASSIGN_END_OFF: u32 = 21;
pub const SYSTEM_MASTER_VOL_OFF: u32 = 22;

/// `MT32EMU_MEMADDR`
pub fn memaddr(x: u32) -> u32 {
    ((x & 0x7f0000) >> 2) | ((x & 0x7f00) >> 1) | (x & 0x7f)
}

/// `MT32EMU_SYSEXMEMADDR`
pub fn sysex_memaddr(x: u32) -> u32 {
    ((x & 0x1FC000) << 2) | ((x & 0x3F80) << 1) | (x & 0x7f)
}

/// 열기 실패 이유
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenError {
    /// 알 수 없는 제어 ROM (SHA-1·크기가 목록에 없음)
    UnknownControlRom,
    /// 알 수 없는 PCM ROM
    UnknownPcmRom,
    /// PCM ROM 크기가 제어 ROM 이 기대하는 것과 다름 (MT-32 제어 + CM-32L PCM 등)
    PcmRomSizeMismatch,
    /// 제어 ROM 안의 음색 표가 깨짐
    BadTimbreTable,
    /// 이미 열려 있음
    AlreadyOpen,
}

/// 영역 쓰기 (`MemoryRegion::write`). 영역이 가리키는 `ram` 의 범위만 건드린다.
fn region_write(ram: &mut [u8], ctrl: &[u8], padded: &[u8], r: &Region, entry: u32, off: u32, src: &[u8], init: bool) {
    let mem_off0 = entry * r.entry_size + off;
    if off > r.entry_size * r.entries - 1 {
        return;
    }
    let mut len = src.len() as u32;
    if off + len > r.entry_size * r.entries {
        len = r.entry_size * r.entries - off;
    }
    let base = match r.real {
        Some(b) => b,
        None => return,
    };
    let mut mem_off = mem_off0;
    for i in 0..len as usize {
        let mut desired = src[i];
        let max_value = match r.max_table {
            MaxTable::None => 0xFF,
            MaxTable::Ctrl(o) => ctrl[o + (mem_off % r.entry_size) as usize],
            MaxTable::PaddedTimbre => padded[(mem_off % r.entry_size) as usize],
        };
        if max_value != 0 || init {
            if desired > max_value {
                desired = max_value;
            }
            if let Some(d) = ram.get_mut(base + mem_off as usize) {
                *d = desired;
            }
        }
        mem_off += 1;
    }
}

impl Region {
    fn first_touched(&self, addr: u32) -> u32 {
        self.offset(addr) / self.entry_size
    }
    fn last_touched(&self, addr: u32, len: u32) -> u32 {
        (self.offset(addr) + len - 1) / self.entry_size
    }
    fn first_touched_offset(&self, addr: u32) -> u32 {
        self.offset(addr) % self.entry_size
    }
    fn region_end(&self) -> u32 {
        self.start_addr + self.entry_size * self.entries
    }
    fn contains(&self, addr: u32) -> bool {
        addr >= self.start_addr && addr < self.region_end()
    }
    fn offset(&self, addr: u32) -> u32 {
        addr.wrapping_sub(self.start_addr)
    }
    fn get_clamped_len(&self, addr: u32, len: u32) -> u32 {
        if addr + len > self.region_end() {
            return self.region_end() - addr;
        }
        len
    }
    fn next(&self, addr: u32, len: u32) -> u32 {
        if addr + len > self.region_end() {
            return self.region_end() - addr;
        }
        0
    }
}

const ORDER: [usize; 16] = [0, 9, 1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 8];

impl Core {
    // ================= 열기 =================
    fn load_pcm_rom(&mut self, pcm: &[u8]) -> Result<(), OpenError> {
        if identify_pcm(pcm).is_none() {
            return Err(OpenError::UnknownPcmRom);
        }
        if pcm.len() != 2 * self.pcm_size {
            return Err(OpenError::PcmRomSizeMismatch);
        }
        for i in 0..self.pcm_size {
            let s = pcm[2 * i];
            let c = pcm[2 * i + 1];
            let mut log: i16 = 0;
            for (u, &o) in ORDER.iter().enumerate() {
                let bit = if o < 8 { (s >> (7 - o)) & 0x1 } else { (c >> (7 - (o - 8))) & 0x1 };
                log |= i16::from(bit) << (15 - u);
            }
            self.pcm[i] = log;
        }
        Ok(())
    }

    fn init_pcm_list(&mut self, map_address: usize, count: usize) {
        for i in 0..count {
            let o = map_address + i * 4;
            let pos = u32::from(self.ctrl[o]);
            let len = u32::from(self.ctrl[o + 1]);
            let r_addr = pos * 0x800;
            let r_len_exp = (len & 0x70) >> 4;
            let r_len = 0x800u32 << r_len_exp;
            if (r_addr + r_len) as usize > self.pcm_size {
                // "Control ROM error: Wave map entry points to invalid PCM address" — C 도 여기서 그만둔다
                return;
            }
            self.pcm_waves[i] = PcmWave { addr: r_addr, len: r_len, looped: (len & 0x80) != 0, ctrl_off: o };
        }
    }

    fn timbres_temp_region(&self, start_timbre: usize) -> Region {
        Region {
            rtype: RegionType::Timbres,
            real: Some(TIMBRES_OFF + start_timbre * PADDED_TIMBRE_SIZE),
            max_table: MaxTable::PaddedTimbre,
            start_addr: memaddr(0x080000),
            entry_size: PADDED_TIMBRE_SIZE as u32,
            entries: 64,
        }
    }

    fn init_compressed_timbre(&mut self, temp: &Region, abs_timbre_num: usize, src_off: usize, src_len: usize) -> bool {
        if src_len < 14 {
            return false;
        }
        let timbre_num = (abs_timbre_num & 0x3F) as u32;
        {
            let (ram, ctrl, padded) = (&mut self.ram, &self.ctrl, &self.padded_timbre_max);
            region_write(ram, ctrl, padded, temp, timbre_num, 0, &ctrl[src_off..src_off + 14], true);
        }
        let partial_mute = self.ram[TIMBRES_OFF + abs_timbre_num * PADDED_TIMBRE_SIZE + 12];
        let mut src_pos = 14usize;
        let mut mem_pos = 14u32;
        for t in 0..4 {
            if t != 0 && ((partial_mute >> t) & 0x1) == 0x00 {
                src_pos -= 58;
            } else if src_pos + 58 >= src_len {
                return false;
            }
            let (ram, ctrl, padded) = (&mut self.ram, &self.ctrl, &self.padded_timbre_max);
            region_write(ram, ctrl, padded, temp, timbre_num, mem_pos, &ctrl[src_off + src_pos..src_off + src_pos + 58], false);
            src_pos += 58;
            mem_pos += 58;
        }
        true
    }

    fn init_timbres(&mut self, map_address: usize, offset: usize, count: usize, start_timbre: usize, compressed: bool) -> bool {
        let temp = self.timbres_temp_region(start_timbre);
        let mut timbre_num = 0usize;
        let mut i = 0usize;
        while i < count * 2 {
            let abs_timbre_num = start_timbre + timbre_num;
            let mut address = ((usize::from(self.ctrl[map_address + i + 1])) << 8) | usize::from(self.ctrl[map_address + i]);
            if !compressed && (address + offset + TIMBRE_SIZE > CONTROL_ROM_SIZE) {
                return false;
            }
            address += offset;
            if compressed {
                if address >= CONTROL_ROM_SIZE || !self.init_compressed_timbre(&temp, abs_timbre_num, address, CONTROL_ROM_SIZE - address) {
                    return false;
                }
            } else {
                let (ram, ctrl, padded) = (&mut self.ram, &self.ctrl, &self.padded_timbre_max);
                region_write(ram, ctrl, padded, &temp, timbre_num as u32, 0, &ctrl[address..address + TIMBRE_SIZE], true);
            }
            timbre_num += 1;
            i += 2;
        }
        true
    }

    fn init_memory_regions(&mut self) {
        let m = self.rom_map();
        let tmt = usize::from(m.timbre_max_table);
        self.padded_timbre_max = [0; PADDED_TIMBRE_SIZE];
        self.padded_timbre_max[..14 + 58].copy_from_slice(&self.ctrl[tmt..tmt + 14 + 58]);
        let mut pos = 14 + 58;
        for _ in 0..3 {
            let (a, b) = (tmt + 14, tmt + 14 + 58);
            let (dst, src) = (&mut self.padded_timbre_max, &self.ctrl);
            dst[pos..pos + 58].copy_from_slice(&src[a..b]);
            pos += 58;
        }
        for v in self.padded_timbre_max[pos..pos + 10].iter_mut() {
            *v = 0;
        }
        let patch_max = MaxTable::Ctrl(usize::from(m.patch_max_table));
        self.regions = [
            Region { rtype: RegionType::PatchTemp, real: Some(PATCH_TEMP_OFF), max_table: patch_max, start_addr: memaddr(0x030000), entry_size: PATCH_TEMP_SIZE as u32, entries: 9 },
            Region { rtype: RegionType::RhythmTemp, real: Some(RHYTHM_TEMP_OFF), max_table: MaxTable::Ctrl(usize::from(m.rhythm_max_table)), start_addr: memaddr(0x030110), entry_size: RHYTHM_TEMP_SIZE as u32, entries: 85 },
            Region { rtype: RegionType::TimbreTemp, real: Some(TIMBRE_TEMP_OFF), max_table: MaxTable::PaddedTimbre, start_addr: memaddr(0x040000), entry_size: TIMBRE_SIZE as u32, entries: 8 },
            Region { rtype: RegionType::Patches, real: Some(PATCHES_OFF), max_table: patch_max, start_addr: memaddr(0x050000), entry_size: PATCH_SIZE as u32, entries: 128 },
            Region { rtype: RegionType::Timbres, real: Some(TIMBRES_OFF + 128 * PADDED_TIMBRE_SIZE), max_table: MaxTable::PaddedTimbre, start_addr: memaddr(0x080000), entry_size: PADDED_TIMBRE_SIZE as u32, entries: 64 },
            Region { rtype: RegionType::System, real: Some(SYSTEM_OFF), max_table: MaxTable::Ctrl(usize::from(m.system_max_table)), start_addr: memaddr(0x100000), entry_size: SYSTEM_SIZE as u32, entries: 1 },
            Region { rtype: RegionType::Display, real: None, max_table: MaxTable::None, start_addr: memaddr(0x200000), entry_size: 0x4013, entries: 1 },
            Region { rtype: RegionType::Reset, real: None, max_table: MaxTable::None, start_addr: memaddr(0x7F0000), entry_size: 0x3FFF, entries: 1 },
        ];
    }

    fn init_sound_groups(&mut self) {
        let m = self.rom_map();
        let table = usize::from(m.sound_groups_table);
        self.sound_group_ix.copy_from_slice(&self.ctrl[table - 128..table]);
        for i in 0..usize::from(m.sound_groups_count) {
            // SoundGroup: 주소 2 + 표시 위치 1 + 이름 9 + 개수 1 + 패딩 1 = 14 바이트, 이름은 +3
            let o = table + i * 14 + 3;
            self.sound_group_names[i].copy_from_slice(&self.ctrl[o..o + 9]);
        }
    }

    /// `Synth::open` — 제어 ROM·PCM ROM 이미지(풀 이미지)에서 상태를 만든다.
    pub fn open_roms(&mut self, ctrl: &[u8], pcm: &[u8], analog: &mut Analog, analog_mode: u8, output_gain: f32, reverb_output_gain: f32) -> Result<(), OpenError> {
        if self.opened {
            return Err(OpenError::AlreadyOpen);
        }
        self.aborting_poly = None;
        self.aborting_part_ix = 0;
        self.parts_created = false;
        for v in self.ram.iter_mut() {
            *v = b'?';
        }
        // loadControlROM
        let map = match identify_control(ctrl) {
            Some(m) => m,
            None => return Err(OpenError::UnknownControlRom),
        };
        self.ctrl.copy_from_slice(&ctrl[..CONTROL_ROM_SIZE]);
        self.map = map;
        self.init_memory_regions();
        let m = self.rom_map();
        self.pcm_size = if m.pcm_count == 256 { 512 * 1024 } else { 256 * 1024 };
        for v in self.pcm.iter_mut() {
            *v = 0;
        }
        self.load_pcm_rom(pcm)?;
        // 리버브 모델 (열 때 방식을 고름)
        self.reverb_mt32_compatible = m.features.default_reverb_mt32_compatible;
        self.reverb_mode = None;
        self.reverb.close();
        if !self.init_timbres(usize::from(m.timbre_a_map), usize::from(m.timbre_a_offset), 0x40, 0, m.timbre_a_compressed) {
            return Err(OpenError::BadTimbreTable);
        }
        if !self.init_timbres(usize::from(m.timbre_b_map), usize::from(m.timbre_b_offset), 0x40, 64, m.timbre_b_compressed) {
            return Err(OpenError::BadTimbreTable);
        }
        if !self.init_timbres(usize::from(m.timbre_r_map), 0, usize::from(m.timbre_r_count), 192, true) {
            return Err(OpenError::BadTimbreTable);
        }
        if m.timbre_r_count == 30 {
            let src = TIMBRES_OFF + 192 * PADDED_TIMBRE_SIZE;
            self.ram.copy_within(src..src + 30 * PADDED_TIMBRE_SIZE, TIMBRES_OFF + 222 * PADDED_TIMBRE_SIZE);
            let z = TIMBRES_OFF + 252 * PADDED_TIMBRE_SIZE;
            for v in self.ram[z..z + 4 * PADDED_TIMBRE_SIZE].iter_mut() {
                *v = 0;
            }
        }
        let z = TIMBRES_OFF + 128 * PADDED_TIMBRE_SIZE;
        for v in self.ram[z..z + 64 * PADDED_TIMBRE_SIZE].iter_mut() {
            *v = 0;
        }
        self.partial_manager_init();
        for w in self.pcm_waves.iter_mut() {
            *w = PcmWave { addr: 0, len: 0, looped: false, ctrl_off: 0 };
        }
        self.init_pcm_list(usize::from(m.pcm_table), usize::from(m.pcm_count));
        // Rhythm Temp
        let n = usize::from(m.rhythm_settings_count) * 4;
        let rs = usize::from(m.rhythm_settings);
        self.ram[RHYTHM_TEMP_OFF..RHYTHM_TEMP_OFF + n].copy_from_slice(&self.ctrl[rs..rs + n]);
        // Patches
        for i in 0..128usize {
            let o = PATCHES_OFF + i * PATCH_SIZE;
            self.ram[o..o + 8].copy_from_slice(&[(i / 64) as u8, (i % 64) as u8, 24, 50, 12, 0, 1, 0]);
        }
        // System
        self.ram[SYSTEM_OFF] = 0x4A;
        self.ram[SYSTEM_OFF + 1] = 0;
        self.ram[SYSTEM_OFF + 2] = 5;
        self.ram[SYSTEM_OFF + 3] = 3;
        let rsv = usize::from(m.reserve_settings);
        self.ram[SYSTEM_OFF + 4..SYSTEM_OFF + 13].copy_from_slice(&self.ctrl[rsv..rsv + 9]);
        for i in 0..9 {
            self.ram[SYSTEM_OFF + 13 + i] = i as u8 + 1;
        }
        self.ram[SYSTEM_OFF + 22] = DEFAULT_MASTER_VOLUME;
        let old_reverb_overridden = self.reverb_overridden;
        self.reverb_overridden = false;
        self.refresh_system();
        self.reset_master_tune_pitch_delta();
        self.reverb_overridden = old_reverb_overridden;
        self.init_sound_groups();
        // 캐시를 비우고 파트를 만든다
        self.caches = [[PatchCache::zero(); 4]; CACHE_SETS];
        for i in 0..9usize {
            let o = Self::patch_temp_off(i);
            self.ram[o..o + 8].copy_from_slice(&[0, 0, 24, 50, 12, 0, 1, 0]);
            self.ram[o + 8] = 80;
            self.ram[o + 9] = self.ctrl[usize::from(m.pan_settings) + i];
            for v in self.ram[o + 10..o + 16].iter_mut() {
                *v = 0;
            }
            self.ram[o + 11] = 127;
            self.part_init(i);
            if i < 8 {
                let prog = usize::from(self.ctrl[usize::from(m.program_settings) + i]);
                self.part_set_program(i, prog);
            }
        }
        self.parts_created = true;
        self.default_ram = self.ram;
        // 아날로그 출력단
        analog.create(analog_mode, m.features.old_mt32_analog_lpf);
        analog.set_synth_output_gain(output_gain);
        // 원본 Synth::open 은 opened 가 서기 전에 setReverbOutputGain 을 불러 isMT32ReverbCompatibilityMode() 가 항상 거짓이다:
        // MT-32 호환 롬에서도 열 때는 CM-32L 계수(0.68배)가 먼저 걸린다 (이후 setReverbOutputGain 부터 제대로 됨). 그대로 따른다.
        analog.set_reverb_output_gain(reverb_output_gain, false);
        if self.master_volume_override < DEFAULT_MASTER_VOLUME {
            self.ram[SYSTEM_OFF + 22] = self.master_volume_override;
            self.refresh_system_master_vol();
        }
        self.display_init();
        self.old_mt32_display_features = m.features.old_mt32_display_features;
        self.opened = true;
        self.activated = false;
        Ok(())
    }

    pub fn close(&mut self) {
        self.opened = false;
        self.parts_created = false;
        self.reverb_mode = None;
        self.reverb.close();
    }

    // ================= 시스템 설정 =================
    fn refresh_system_master_tune(&mut self) {
        self.master_tune_pitch_delta = ((i32::from(self.ram[SYSTEM_OFF]) - 64) * 171) >> 6;
    }

    pub fn refresh_system_reverb_parameters(&mut self) {
        if self.reverb_overridden {
            return;
        }
        let (mode, time, level) = (self.ram[SYSTEM_OFF + 1], self.ram[SYSTEM_OFF + 2], self.ram[SYSTEM_OFF + 3]);
        let old = self.reverb_mode;
        let new = if time == 0 && level == 0 { None } else { Some(mode.min(3)) };
        self.reverb_mode = new;
        if new != old {
            if old.is_some() {
                self.reverb.close();
            }
            if let Some(m) = new {
                self.reverb.open(m, self.reverb_mt32_compatible);
            }
        }
        if self.reverb_mode.is_some() {
            self.reverb.set_parameters(time, level);
        }
    }

    fn refresh_system_reserve_settings(&mut self) {
        let mut r = [0u8; 9];
        r.copy_from_slice(&self.ram[SYSTEM_OFF + 4..SYSTEM_OFF + 13]);
        self.partial_manager_set_reserve(r);
    }

    fn refresh_system_chan_assign(&mut self, first_part: u8, last_part: u8) {
        self.chantable = [[0xFF; 9]; 16];
        for i in 0..9usize {
            if i >= usize::from(first_part) && i <= usize::from(last_part) && self.opened_parts() {
                self.part_all_sound_off(i);
                self.part_reset_all_controllers(i);
            }
            let chan = self.ram[SYSTEM_OFF + 13 + i];
            if chan > 15 {
                continue;
            }
            let chan_parts = &mut self.chantable[usize::from(chan)];
            for slot in chan_parts.iter_mut() {
                if *slot > 8 {
                    *slot = i as u8;
                    break;
                }
            }
        }
    }

    /// `parts[i] != NULL` — 열기 도중(파트를 만들기 전)에는 거짓
    fn opened_parts(&self) -> bool {
        self.parts_created
    }

    pub fn refresh_system_master_vol(&mut self) {
        if self.opened {
            self.display_master_volume_changed();
        }
    }

    fn refresh_system(&mut self) {
        self.refresh_system_master_tune();
        self.refresh_system_reverb_parameters();
        self.refresh_system_reserve_settings();
        self.refresh_system_chan_assign(0, 8);
        self.refresh_system_master_vol();
    }

    fn reset_master_tune_pitch_delta(&mut self) {
        self.master_tune_pitch_delta = 0;
    }

    pub fn reset(&mut self) {
        if !self.opened {
            return;
        }
        self.partial_manager_deactivate_all();
        self.ram = self.default_ram;
        for i in 0..9usize {
            self.part_reset(i);
            if i != 8 {
                let prog = usize::from(self.ctrl[usize::from(self.rom_map().program_settings) + i]);
                self.part_set_program(i, prog);
            } else {
                self.part_refresh(8);
            }
        }
        if self.master_volume_override < DEFAULT_MASTER_VOLUME {
            self.ram[SYSTEM_OFF + 22] = self.master_volume_override;
        }
        self.refresh_system();
        self.reset_master_tune_pitch_delta();
        self.is_active_now();
    }

    pub fn has_active_partials(&self) -> bool {
        if !self.opened {
            return false;
        }
        (0..PARTIAL_COUNT).any(|i| self.p_is_active(i))
    }

    /// `Synth::isActive()` — 큐가 비었는지는 `queue_nonempty`(바깥에서 맞춰 둠)로 안다
    pub fn is_active_now(&mut self) -> bool {
        if !self.opened {
            return false;
        }
        if self.queue_nonempty || self.has_active_partials() {
            return true;
        }
        if self.reverb_mode.is_some() && self.reverb.is_active() {
            return true;
        }
        self.activated = false;
        false
    }

    // ================= 소리 그룹 이름 =================
    /// `Synth::getSoundGroupName(timbreGroup, timbreNumber)`: 8 바이트 (이름 + 구분 문자)
    pub fn sound_group_name(&self, timbre_group: u8, timbre_number: u8) -> Option<[u8; 8]> {
        let m = self.rom_map();
        let idx = match timbre_group {
            0 => usize::from(self.sound_group_ix[(usize::from(timbre_number)).min(127)]),
            1 => usize::from(self.sound_group_ix[(usize::from(timbre_number) + 64).min(127)]),
            2 => usize::from(m.sound_groups_count) - 2,
            3 => usize::from(m.sound_groups_count) - 1,
            _ => return None,
        };
        let mut out = [0u8; 8];
        out.copy_from_slice(&self.sound_group_names[idx.min(18)][..8]);
        Some(out)
    }

    // ================= MIDI 짧은 메시지 =================
    pub fn play_msg_now(&mut self, msg: u32) {
        if !self.opened {
            return;
        }
        let command = ((msg & 0x0000F0) >> 4) as u8;
        if command == 0x0F {
            return;
        }
        if command < 8 {
            return;
        }
        let chan = (msg & 0x00000F) as usize;
        let data1 = ((msg & 0x00FF00) >> 8) as u8;
        let data2 = if (command & 0x0E) == 0x0C { 0 } else { ((msg & 0xFF0000) >> 16) as u8 };
        if data1 > 127 || data2 > 127 {
            return;
        }
        let chan_parts = self.chantable[chan];
        if chan_parts[0] > 8 {
            return;
        }
        let mut i = self.aborting_part_ix;
        while i <= 8 {
            let part_num = chan_parts[i as usize] as usize;
            if part_num > 8 {
                break;
            }
            self.play_unpacked_short_message(part_num, command, data1, data2);
            if self.aborting_poly.is_some() {
                self.aborting_part_ix = i;
                break;
            } else if self.aborting_part_ix != 0 {
                self.aborting_part_ix = 0;
            }
            i += 1;
        }
    }

    fn play_unpacked_short_message(&mut self, part_num: usize, command: u8, data1: u8, data2: u8) {
        if !self.activated {
            self.activated = true;
        }
        match command {
            0x8 => self.part_note_off(part_num, u32::from(data1)),
            0x9 => {
                if data2 == 0 {
                    self.part_note_off(part_num, u32::from(data1));
                } else if self.parts[part_num].volume_override > 0 {
                    self.part_note_on(part_num, u32::from(data1), u32::from(data2));
                }
            }
            0xB => {
                match data1 {
                    0x01 => self.part_set_modulation(part_num, data2),
                    0x06 => self.part_set_data_entry_msb(part_num, data2),
                    0x07 => self.part_set_volume(part_num, u32::from(data2)),
                    0x0A => self.part_set_pan(part_num, u32::from(data2)),
                    0x0B => self.part_set_expression(part_num, u32::from(data2)),
                    0x40 => self.part_set_hold_pedal(part_num, data2 >= 64),
                    0x62 | 0x63 => self.part_set_nrpn(part_num),
                    0x64 => self.part_set_rpn_lsb(part_num, data2),
                    0x65 => self.part_set_rpn_msb(part_num, data2),
                    0x79 => self.part_reset_all_controllers(part_num),
                    0x7B => self.part_all_notes_off(part_num),
                    0x7C..=0x7F => {
                        self.part_set_hold_pedal(part_num, false);
                        self.part_all_notes_off(part_num);
                    }
                    _ => return,
                }
                self.display_midi_message_played();
            }
            0xC => {
                self.part_set_program(part_num, usize::from(data1));
                if part_num < 8 {
                    self.display_midi_message_played();
                    self.display_program_changed(part_num);
                }
            }
            0xE => {
                self.part_set_bend(part_num, (u32::from(data2) << 7) | u32::from(data1));
                self.display_midi_message_played();
            }
            _ => {}
        }
    }

    // ================= SysEx =================
    pub fn play_sysex_now(&mut self, sysex: &[u8]) {
        let len = sysex.len();
        if sysex.is_empty() || sysex[0] != 0xF0 {
            return;
        }
        let mut end_pos = 1;
        while end_pos < len {
            if sysex[end_pos] == 0xF7 {
                break;
            }
            end_pos += 1;
        }
        if end_pos == len {
            return;
        }
        self.play_sysex_without_framing(&sysex[1..end_pos]);
    }

    pub fn play_sysex_without_framing(&mut self, sysex: &[u8]) {
        if sysex.len() < 4 {
            return;
        }
        if sysex[0] != SYSEX_MANUFACTURER_ROLAND {
            return;
        }
        if sysex[2] == SYSEX_MDL_D50 {
            return;
        } else if sysex[2] != SYSEX_MDL_MT32 {
            return;
        }
        self.play_sysex_without_header(sysex[1], sysex[3], &sysex[4..]);
    }

    pub fn play_sysex_without_header(&mut self, device: u8, command: u8, sysex: &[u8]) {
        if device > 0x10 {
            return;
        }
        let len = sysex.len();
        if len < 2 {
            return;
        }
        let checksum = calc_sysex_checksum(&sysex[..len - 1], 0);
        if checksum != sysex[len - 1] {
            if self.opened {
                self.display_checksum_error_occurred();
            }
            return;
        }
        let data = &sysex[..len - 1];
        if command == SYSEX_CMD_EOD {
            return;
        }
        match command {
            SYSEX_CMD_WSD => {}
            SYSEX_CMD_DAT | SYSEX_CMD_DT1 => self.write_sysex(device, data),
            SYSEX_CMD_RQD => {
                if self.has_active_partials() {
                    return;
                }
                // readSysex: 아무것도 안 함
            }
            SYSEX_CMD_RQ1 => {}
            _ => {}
        }
    }

    pub fn write_sysex(&mut self, device: u8, sysex: &[u8]) {
        let len = sysex.len() as u32;
        if !self.opened || len < 1 {
            return;
        }
        if sysex[0] == 0x7F {
            if !self.old_mt32_display_features {
                self.display_midi_message_played();
            }
            self.reset();
            return;
        }
        self.display_midi_message_played();
        if len < 3 {
            if sysex[0] == 0x20 {
                self.display_control_message_received(sysex);
            }
            return;
        }
        let mut addr = (u32::from(sysex[0]) << 16) | (u32::from(sysex[1]) << 8) | u32::from(sysex[2]);
        addr = memaddr(addr);
        let data = &sysex[3..];
        if device < 0x10 {
            if addr < memaddr(0x010000) {
                addr += memaddr(0x030000);
                let chan_parts = self.chantable[usize::from(device)];
                if chan_parts[0] <= 8 {
                    for part_ix in 0..=8usize {
                        if chan_parts[part_ix] > 8 {
                            break;
                        }
                        let offset = if chan_parts[part_ix] == 8 { 0 } else { u32::from(chan_parts[part_ix]) * PATCH_TEMP_SIZE as u32 };
                        self.write_sysex_global(addr + offset, data);
                    }
                    return;
                }
            } else if addr < memaddr(0x020000) {
                addr += memaddr(0x030110) - memaddr(0x010000);
            } else if addr < memaddr(0x030000) {
                addr += memaddr(0x040000) - memaddr(0x020000);
                let chan_parts = self.chantable[usize::from(device)];
                if chan_parts[0] <= 8 {
                    for part_ix in 0..=8usize {
                        if chan_parts[part_ix] > 8 {
                            break;
                        }
                        let offset = if chan_parts[part_ix] == 8 { 0 } else { u32::from(chan_parts[part_ix]) * TIMBRE_SIZE as u32 };
                        self.write_sysex_global(addr + offset, data);
                    }
                    return;
                }
            } else {
                return;
            }
        }
        self.write_sysex_global(addr, data);
    }

    fn write_sysex_global(&mut self, addr: u32, sysex: &[u8]) {
        let mut addr = addr;
        let mut sysex = sysex;
        loop {
            let ri = match (0..8).find(|&i| self.regions[i].contains(addr)) {
                Some(r) => r,
                None => break,
            };
            let region = self.regions[ri];
            let len = sysex.len() as u32;
            let clamped = region.get_clamped_len(addr, len);
            self.write_memory_region(&region, addr, &sysex[..clamped as usize]);
            let next = region.next(addr, len);
            if next == 0 {
                break;
            }
            addr += next;
            sysex = &sysex[next as usize..];
        }
    }

    fn write_memory_region(&mut self, region: &Region, addr: u32, data: &[u8]) {
        let len = data.len() as u32;
        let first = region.first_touched(addr);
        let last = if len == 0 { first.wrapping_sub(0) } else { region.last_touched(addr, len) };
        let off = region.first_touched_offset(addr);
        macro_rules! write {
            ($entry:expr, $off:expr, $init:expr) => {{
                let (ram, ctrl, padded) = (&mut self.ram, &self.ctrl, &self.padded_timbre_max);
                region_write(ram, ctrl, padded, region, $entry, $off, data, $init);
            }};
        }
        match region.rtype {
            RegionType::PatchTemp => {
                write!(first, off, false);
                let mut i = first;
                while i <= last {
                    let pi = i as usize;
                    if pi != 8 {
                        if i == first && off > 2 {
                        } else {
                            self.part_reset_timbre(pi);
                        }
                    }
                    self.part_refresh(pi);
                    i += 1;
                }
            }
            RegionType::RhythmTemp => {
                write!(first, off, false);
                self.part_refresh(8);
            }
            RegionType::TimbreTemp => {
                write!(first, off, false);
                let mut i = first;
                while i <= last {
                    self.part_refresh(i as usize);
                    i += 1;
                }
            }
            RegionType::Patches => {
                write!(first, off, false);
            }
            RegionType::Timbres => {
                write!(first, off, false);
                let mut i = first;
                while i <= last {
                    for part in 0..9usize {
                        self.part_refresh_timbre(part, i);
                    }
                    i += 1;
                }
            }
            RegionType::System => {
                write!(0, off, false);
                if off <= SYSTEM_MASTER_TUNE_OFF && off + len > SYSTEM_MASTER_TUNE_OFF {
                    self.refresh_system_master_tune();
                }
                if off <= SYSTEM_REVERB_LEVEL_OFF && off + len > SYSTEM_REVERB_MODE_OFF {
                    self.refresh_system_reverb_parameters();
                }
                if off <= SYSTEM_RESERVE_SETTINGS_END_OFF && off + len > SYSTEM_RESERVE_SETTINGS_START_OFF {
                    self.refresh_system_reserve_settings();
                }
                if off <= SYSTEM_CHAN_ASSIGN_END_OFF && off + len > SYSTEM_CHAN_ASSIGN_START_OFF {
                    let mut first_part = off as i32 - SYSTEM_CHAN_ASSIGN_START_OFF as i32;
                    if first_part < 0 {
                        first_part = 0;
                    }
                    let mut last_part = (off + len) as i32 - SYSTEM_CHAN_ASSIGN_START_OFF as i32;
                    if last_part > 8 {
                        last_part = 8;
                    }
                    self.refresh_system_chan_assign(first_part as u8, last_part as u8);
                }
                if off <= SYSTEM_MASTER_VOL_OFF && off + len > SYSTEM_MASTER_VOL_OFF {
                    if self.master_volume_override <= DEFAULT_MASTER_VOLUME {
                        self.ram[SYSTEM_OFF + 22] = self.master_volume_override;
                    } else {
                        self.refresh_system_master_vol();
                    }
                }
            }
            RegionType::Display => {
                let mut l = len;
                if l > super::display::LCD_TEXT_SIZE as u32 {
                    l = super::display::LCD_TEXT_SIZE as u32;
                }
                self.display_custom_message_received(data, off, l);
            }
            RegionType::Reset => {
                self.reset();
            }
        }
    }

    /// 파트 이름(현재 악기) 10 글자
    pub fn patch_name(&self, part: usize) -> &[u8; 11] {
        &self.parts[part].current_instr
    }

    pub fn control_rom_short_name(&self) -> &'static str {
        CONTROL_ROM_MAPS[self.map].short_name
    }
}

/// `Synth::calcSysexChecksum`
pub fn calc_sysex_checksum(data: &[u8], init_checksum: u8) -> u8 {
    let mut checksum = u32::from(init_checksum).wrapping_neg();
    for &b in data {
        checksum = checksum.wrapping_sub(u32::from(b));
    }
    (checksum & 0x7f) as u8
}

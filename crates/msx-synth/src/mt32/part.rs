// made in Kim.T.W. 수정일 : 2026-11-28
//! 파트(Part·RhythmPart), 폴리(Poly), 부분음 관리자(PartialManager) — `Part.cpp`, `Poly.cpp`, `PartialManager.cpp`.
//!
//! 파트 번호 8 이 리듬 파트(`RhythmPart`)다. 가상 함수는 `part == 8` 분기로 옮겼다.

use super::core::*;

const PARTIAL_STRUCT: [u8; 13] = [0, 0, 2, 2, 1, 3, 3, 0, 3, 0, 2, 1, 3];
const PARTIAL_MIX_STRUCT: [u8; 13] = [0, 1, 0, 1, 1, 0, 1, 3, 3, 2, 2, 2, 2];

impl Core {
    // ================= Poly =================
    #[inline]
    fn poly_is_active(&self, p: usize) -> bool {
        self.polys[p].state != PolyState::Inactive
    }

    pub fn poly_set_state(&mut self, p: usize, new_state: PolyState) {
        let old_state = self.polys[p].state;
        if old_state == new_state {
            return;
        }
        self.polys[p].state = new_state;
        if let Some(part) = self.polys[p].part {
            self.part_poly_state_changed(usize::from(part), old_state, new_state);
        }
    }

    pub fn poly_reset(&mut self, p: usize, key: u32, velocity: u32, sustain: bool, partials: [Option<u8>; 4]) {
        if self.poly_is_active(p) {
            for i in 0..4 {
                if let Some(pi) = self.polys[p].partials[i] {
                    if self.p_is_active(usize::from(pi)) {
                        self.partial_deactivate(usize::from(pi));
                        self.polys[p].active_partial_count = self.polys[p].active_partial_count.wrapping_sub(1);
                    }
                }
            }
            self.poly_set_state(p, PolyState::Inactive);
        }
        self.polys[p].key = key;
        self.polys[p].velocity = velocity;
        self.polys[p].sustain = sustain;
        self.polys[p].active_partial_count = 0;
        for i in 0..4 {
            self.polys[p].partials[i] = partials[i];
            if partials[i].is_some() {
                self.polys[p].active_partial_count += 1;
                self.poly_set_state(p, PolyState::Playing);
            }
        }
    }

    pub fn poly_note_off(&mut self, p: usize, pedal_held: bool) -> bool {
        let state = self.polys[p].state;
        if state == PolyState::Inactive || state == PolyState::Releasing {
            return false;
        }
        if pedal_held {
            if state == PolyState::Held {
                return false;
            }
            self.poly_set_state(p, PolyState::Held);
        } else {
            self.poly_start_decay(p);
        }
        true
    }

    pub fn poly_stop_pedal_hold(&mut self, p: usize) -> bool {
        if self.polys[p].state != PolyState::Held {
            return false;
        }
        self.poly_start_decay(p)
    }

    pub fn poly_start_decay(&mut self, p: usize) -> bool {
        let state = self.polys[p].state;
        if state == PolyState::Inactive || state == PolyState::Releasing {
            return false;
        }
        self.poly_set_state(p, PolyState::Releasing);
        for t in 0..4 {
            if let Some(pi) = self.polys[p].partials[t] {
                self.partial_start_decay_all(usize::from(pi));
            }
        }
        true
    }

    pub fn poly_start_abort(&mut self, p: usize) -> bool {
        if self.polys[p].state == PolyState::Inactive || self.aborting_poly.is_some() {
            return false;
        }
        for t in 0..4 {
            if let Some(pi) = self.polys[p].partials[t] {
                self.partial_start_abort(usize::from(pi));
                self.aborting_poly = Some(p as u8);
            }
        }
        true
    }

    fn poly_backup_cache_to_partials(&mut self, p: usize, cache_set: usize) {
        for partial_num in 0..4 {
            if let Some(pi) = self.polys[p].partials[partial_num] {
                self.partial_backup_cache(usize::from(pi), (cache_set * 4 + partial_num) as CacheRef);
            }
        }
    }

    pub fn poly_partial_deactivated(&mut self, p: usize, partial: u8) {
        for i in 0..4 {
            if self.polys[p].partials[i] == Some(partial) {
                self.polys[p].partials[i] = None;
                self.polys[p].active_partial_count = self.polys[p].active_partial_count.wrapping_sub(1);
            }
        }
        if self.polys[p].active_partial_count == 0 {
            self.poly_set_state(p, PolyState::Inactive);
            if self.aborting_poly == Some(p as u8) {
                self.aborting_poly = None;
            }
        }
        if let Some(part) = self.polys[p].part {
            self.part_partial_deactivated(usize::from(part), p);
        }
    }

    // ================= PolyList (파트의 활성 폴리 목록) =================
    fn list_prepend(&mut self, part: usize, p: usize) {
        self.polys[p].next = self.parts[part].first_poly;
        self.parts[part].first_poly = Some(p as u8);
        if self.parts[part].last_poly.is_none() {
            self.parts[part].last_poly = Some(p as u8);
        }
    }

    fn list_append(&mut self, part: usize, p: usize) {
        self.polys[p].next = None;
        if let Some(last) = self.parts[part].last_poly {
            self.polys[usize::from(last)].next = Some(p as u8);
        }
        self.parts[part].last_poly = Some(p as u8);
        if self.parts[part].first_poly.is_none() {
            self.parts[part].first_poly = Some(p as u8);
        }
    }

    fn list_take_first(&mut self, part: usize) -> Option<u8> {
        let old_first = self.parts[part].first_poly?;
        self.parts[part].first_poly = self.polys[usize::from(old_first)].next;
        if self.parts[part].first_poly.is_none() {
            self.parts[part].last_poly = None;
        }
        self.polys[usize::from(old_first)].next = None;
        Some(old_first)
    }

    fn list_remove(&mut self, part: usize, poly_to_remove: usize) {
        if self.parts[part].first_poly == Some(poly_to_remove as u8) {
            self.list_take_first(part);
            return;
        }
        let mut cur = self.parts[part].first_poly;
        while let Some(pi) = cur {
            if self.polys[usize::from(pi)].next == Some(poly_to_remove as u8) {
                if self.parts[part].last_poly == Some(poly_to_remove as u8) {
                    self.parts[part].last_poly = Some(pi);
                }
                self.polys[usize::from(pi)].next = self.polys[poly_to_remove].next;
                self.polys[poly_to_remove].next = None;
                break;
            }
            cur = self.polys[usize::from(pi)].next;
        }
    }

    // ================= Part =================
    /// `Part::Part` (+ `RhythmPart::RhythmPart` 의 `refresh()`). `open()` 에서 파트마다 한 번.
    pub fn part_init(&mut self, i: usize) {
        self.parts[i] = Part::new(i);
        self.caches[i] = [PatchCache::zero(); 4];
        if i == 8 {
            self.rhythm_part_refresh();
        }
    }

    fn timbre_temp_off(part: usize) -> usize {
        TIMBRE_TEMP_OFF + part * TIMBRE_SIZE
    }

    fn part_update_pitch_bender_range(&mut self, part: usize) {
        self.parts[part].pitch_bender_range = u16::from(self.patch_bender_range(part)) * 683;
    }

    pub fn part_set_data_entry_msb(&mut self, part: usize, v: u8) {
        if self.parts[part].nrpn {
            return;
        }
        if self.parts[part].rpn != 0 {
            return;
        }
        self.ram[Self::patch_temp_off(part) + 4] = if v > 24 { 24 } else { v };
        self.part_update_pitch_bender_range(part);
    }

    pub fn part_set_nrpn(&mut self, part: usize) {
        self.parts[part].nrpn = true;
    }

    pub fn part_set_rpn_lsb(&mut self, part: usize, v: u8) {
        self.parts[part].nrpn = false;
        self.parts[part].rpn = (self.parts[part].rpn & 0xFF00) | u16::from(v);
    }

    pub fn part_set_rpn_msb(&mut self, part: usize, v: u8) {
        self.parts[part].nrpn = false;
        self.parts[part].rpn = (self.parts[part].rpn & 0x00FF) | (u16::from(v) << 8);
    }

    pub fn part_set_hold_pedal(&mut self, part: usize, pressed: bool) {
        if self.parts[part].holdpedal && !pressed {
            self.parts[part].holdpedal = false;
            self.part_stop_pedal_hold(part);
        } else {
            self.parts[part].holdpedal = pressed;
        }
    }

    pub fn part_set_bend(&mut self, part: usize, midi_bend: u32) {
        self.parts[part].pitch_bend = ((midi_bend as i32 - 8192) * i32::from(self.parts[part].pitch_bender_range)) >> 14;
    }

    pub fn part_set_modulation(&mut self, part: usize, v: u8) {
        self.parts[part].modulation = v;
    }

    pub fn part_reset_all_controllers(&mut self, part: usize) {
        self.parts[part].modulation = 0;
        self.parts[part].expression = 100;
        self.parts[part].pitch_bend = 0;
        self.part_set_hold_pedal(part, false);
    }

    pub fn part_reset(&mut self, part: usize) {
        self.part_reset_all_controllers(part);
        self.part_all_sound_off(part);
        self.parts[part].rpn = 0xFFFF;
    }

    pub fn part_set_volume(&mut self, part: usize, midi_volume: u32) {
        self.ram[Self::patch_temp_off(part) + 8] = (midi_volume * 100 / 127) as u8;
    }

    pub fn part_set_expression(&mut self, part: usize, midi_expression: u32) {
        self.parts[part].expression = (midi_expression * 100 / 127) as u8;
    }

    pub fn part_set_pan(&mut self, part: usize, midi_pan: u32) {
        let v = if self.features().quirk_pan_mult { midi_pan / 9 } else { (midi_pan << 3) / 68 };
        self.ram[Self::patch_temp_off(part) + 9] = v as u8;
    }

    pub fn part_set_volume_override(&mut self, part: usize, volume: u8) {
        self.parts[part].volume_override = volume;
        if volume == 0 {
            self.part_all_sound_off(part);
        }
    }

    fn part_get_abs_timbre_num(&self, part: usize) -> u32 {
        // RhythmPart::getAbsTimbreNum 은 0 을 돌려준다
        if part == 8 {
            return 0;
        }
        u32::from(self.patch_timbre_group(part)) * 64 + u32::from(self.patch_timbre_num(part))
    }

    pub fn part_set_program(&mut self, part: usize, patch_num: usize) {
        if part == 8 {
            return;
        }
        // setPatch(&patches[patchNum])
        let src = PATCHES_OFF + patch_num * PATCH_SIZE;
        self.ram.copy_within(src..src + PATCH_SIZE, Self::patch_temp_off(part));
        self.part_reset_timbre(part);
        self.part_refresh(part);
    }

    pub fn part_reset_timbre(&mut self, part: usize) {
        if part == 8 {
            return;
        }
        self.parts[part].holdpedal = false;
        self.part_all_sound_off(part);
        let src = TIMBRES_OFF + self.part_get_abs_timbre_num(part) as usize * PADDED_TIMBRE_SIZE;
        self.ram.copy_within(src..src + TIMBRE_SIZE, Self::timbre_temp_off(part));
    }

    fn part_backup_cache_to_partials(&mut self, part: usize, cache_set: usize) {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            self.poly_backup_cache_to_partials(usize::from(p), cache_set);
            cur = self.polys[usize::from(p)].next;
        }
    }

    fn rhythm_part_refresh(&mut self) {
        let count = usize::from(self.rom_map().rhythm_settings_count);
        for drum_num in 0..count {
            let off = RHYTHM_TEMP_OFF + drum_num * RHYTHM_TEMP_SIZE;
            let drum_timbre_num = i32::from(self.ram[off]);
            if drum_timbre_num >= 127 {
                continue;
            }
            self.part_backup_cache_to_partials(8, 9 + drum_num);
            let reverb = self.ram[off + 3] > 0;
            for t in 0..4 {
                self.caches[9 + drum_num][t].dirty = true;
                self.caches[9 + drum_num][t].reverb = reverb;
            }
        }
        self.part_update_pitch_bender_range(8);
    }

    pub fn part_refresh(&mut self, part: usize) {
        if part == 8 {
            self.rhythm_part_refresh();
            return;
        }
        self.part_backup_cache_to_partials(part, part);
        let reverb = self.patch_reverb_switch(part) > 0;
        for t in 0..4 {
            self.caches[part][t].dirty = true;
            self.caches[part][t].reverb = reverb;
        }
        let tt = Self::timbre_temp_off(part);
        let mut name = [0u8; 10];
        name.copy_from_slice(&self.ram[tt..tt + 10]);
        self.parts[part].current_instr[..10].copy_from_slice(&name);
        self.part_update_pitch_bender_range(part);
    }

    pub fn part_refresh_timbre(&mut self, part: usize, abs_timbre_num: u32) {
        if part == 8 {
            for m in 0..85 {
                if u32::from(self.ram[RHYTHM_TEMP_OFF + m * RHYTHM_TEMP_SIZE]) == abs_timbre_num.wrapping_sub(128) {
                    self.caches[9 + m][0].dirty = true;
                }
            }
            return;
        }
        if self.part_get_abs_timbre_num(part) == abs_timbre_num {
            let tt = Self::timbre_temp_off(part);
            let mut name = [0u8; 10];
            name.copy_from_slice(&self.ram[tt..tt + 10]);
            self.parts[part].current_instr[..10].copy_from_slice(&name);
            self.caches[part][0].dirty = true;
        }
    }

    /// `Part::cacheTimbre(cache, timbre)`: `timbre_off` = 음색(246 바이트)의 `ram` 안 오프셋
    fn part_cache_timbre(&mut self, part: usize, cache_set: usize, timbre_off: usize) {
        self.part_backup_cache_to_partials(part, cache_set);
        let partial_mute = self.ram[timbre_off + 12];
        let ps12 = usize::from(self.ram[timbre_off + 10]);
        let ps34 = usize::from(self.ram[timbre_off + 11]);
        let no_sustain = self.ram[timbre_off + 13];
        let mut partial_count = 0u32;
        for t in 0..4usize {
            if ((partial_mute >> t) & 0x1) == 1 {
                self.caches[cache_set][t].play_partial = true;
                partial_count += 1;
            } else {
                self.caches[cache_set][t].play_partial = false;
                continue;
            }
            let ppoff = timbre_off + 14 + 58 * t;
            let pp = self.pp(ppoff);
            let c = &mut self.caches[cache_set][t];
            c.src_partial = pp;
            c.pcm = i32::from(pp.pcm_wave());
            match t {
                0 => {
                    c.pcm_partial = (PARTIAL_STRUCT[ps12.min(12)] & 0x2) != 0;
                    c.structure_mix = u32::from(PARTIAL_MIX_STRUCT[ps12.min(12)]);
                    c.structure_position = 0;
                    c.structure_pair = 1;
                }
                1 => {
                    c.pcm_partial = (PARTIAL_STRUCT[ps12.min(12)] & 0x1) != 0;
                    c.structure_mix = u32::from(PARTIAL_MIX_STRUCT[ps12.min(12)]);
                    c.structure_position = 1;
                    c.structure_pair = 0;
                }
                2 => {
                    c.pcm_partial = (PARTIAL_STRUCT[ps34.min(12)] & 0x2) != 0;
                    c.structure_mix = u32::from(PARTIAL_MIX_STRUCT[ps34.min(12)]);
                    c.structure_position = 0;
                    c.structure_pair = 3;
                }
                _ => {
                    c.pcm_partial = (PARTIAL_STRUCT[ps34.min(12)] & 0x1) != 0;
                    c.structure_mix = u32::from(PARTIAL_MIX_STRUCT[ps34.min(12)]);
                    c.structure_position = 1;
                    c.structure_pair = 2;
                }
            }
            c.partial_param = ppoff;
            c.waveform = pp.waveform();
        }
        for t in 0..4 {
            let c = &mut self.caches[cache_set][t];
            c.dirty = false;
            c.partial_count = partial_count;
            c.sustain = no_sustain == 0;
        }
    }

    fn part_midi_key_to_key(&self, part: usize, midi_key: u32) -> u32 {
        if self.features().quirk_key_shift {
            return midi_key;
        }
        let mut key = midi_key as i32 + i32::from(self.patch_key_shift(part));
        if key < 36 {
            while key < 36 {
                key += 12;
            }
        } else if key > 132 {
            while key > 132 {
                key -= 12;
            }
        }
        key -= 24;
        key as u32
    }

    pub fn part_note_on(&mut self, part: usize, midi_key: u32, velocity: u32) {
        if part == 8 {
            self.rhythm_note_on(midi_key, velocity);
            return;
        }
        let key = self.part_midi_key_to_key(part, midi_key);
        if self.caches[part][0].dirty {
            self.part_cache_timbre(part, part, Self::timbre_temp_off(part));
        }
        self.part_play_poly(part, part, None, midi_key, key, velocity);
    }

    fn rhythm_note_on(&mut self, midi_key: u32, velocity: u32) {
        if !(24..=108).contains(&midi_key) {
            return;
        }
        self.display_rhythm_note_played();
        let mut key = midi_key;
        let drum_num = (key - 24) as usize;
        let drum_timbre_num = i32::from(self.ram[RHYTHM_TEMP_OFF + drum_num * RHYTHM_TEMP_SIZE]);
        let drum_timbre_count = 64 + i32::from(self.rom_map().timbre_r_count);
        if drum_timbre_num == 127 || drum_timbre_num >= drum_timbre_count {
            return;
        }
        if drum_timbre_num == 64 + 6 {
            self.part_note_off(8, 0);
            key = 1;
        } else if drum_timbre_num == 64 + 7 {
            self.part_note_off(8, 0);
            key = 0;
        }
        let abs_timbre_num = (drum_timbre_num + 128) as usize;
        let timbre_off = TIMBRES_OFF + abs_timbre_num * PADDED_TIMBRE_SIZE;
        let mut name = [0u8; 10];
        name.copy_from_slice(&self.ram[timbre_off..timbre_off + 10]);
        self.parts[8].current_instr[..10].copy_from_slice(&name);
        if self.caches[9 + drum_num][0].dirty {
            self.part_cache_timbre(8, 9 + drum_num, timbre_off);
        }
        self.part_play_poly(8, 9 + drum_num, Some(RHYTHM_TEMP_OFF + drum_num * RHYTHM_TEMP_SIZE), midi_key, key, velocity);
    }

    pub fn part_note_off(&mut self, part: usize, midi_key: u32) {
        if part == 8 {
            self.part_stop_note(8, midi_key);
        } else {
            let key = self.part_midi_key_to_key(part, midi_key);
            self.part_stop_note(part, key);
        }
    }

    fn part_abort_first_poly_key(&mut self, part: usize, key: u32) -> bool {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            if self.polys[usize::from(p)].key == key {
                return self.poly_start_abort(usize::from(p));
            }
            cur = self.polys[usize::from(p)].next;
        }
        false
    }

    pub fn part_abort_first_poly_state(&mut self, part: usize, poly_state: PolyState) -> bool {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            if self.polys[usize::from(p)].state == poly_state {
                return self.poly_start_abort(usize::from(p));
            }
            cur = self.polys[usize::from(p)].next;
        }
        false
    }

    pub fn part_abort_first_poly_prefer_held(&mut self, part: usize) -> bool {
        if self.part_abort_first_poly_state(part, PolyState::Held) {
            return true;
        }
        self.part_abort_first_poly(part)
    }

    pub fn part_abort_first_poly(&mut self, part: usize) -> bool {
        match self.parts[part].first_poly {
            None => false,
            Some(p) => self.poly_start_abort(usize::from(p)),
        }
    }

    fn part_play_poly(&mut self, part: usize, cache_set: usize, rhythm_off: Option<usize>, _midi_key: u32, key: u32, velocity: u32) {
        let need_partials = self.caches[cache_set][0].partial_count;
        if need_partials == 0 {
            return;
        }
        if (self.patch_assign_mode(part) & 2) == 0 {
            self.part_abort_first_poly_key(part, key);
            if self.aborting_poly.is_some() {
                return;
            }
        }
        if !self.partial_manager_free_partials(need_partials, part) {
            return;
        }
        if self.aborting_poly.is_some() {
            return;
        }
        let poly = match self.partial_manager_assign_poly_to_part(part) {
            Some(p) => p,
            None => return,
        };
        if (self.patch_assign_mode(part) & 1) != 0 {
            self.list_prepend(part, usize::from(poly));
        } else {
            self.list_append(part, usize::from(poly));
        }
        let mut partials: [Option<u8>; 4] = [None; 4];
        for x in 0..4 {
            if self.caches[cache_set][x].play_partial {
                partials[x] = self.partial_manager_alloc_partial(part);
                self.parts[part].active_partial_count += 1;
            }
        }
        let sustain = self.caches[cache_set][0].sustain;
        self.poly_reset(usize::from(poly), key, velocity, sustain, partials);
        for x in 0..4 {
            if let Some(pi) = partials[x] {
                let pair = partials[self.caches[cache_set][x].structure_pair as usize];
                self.partial_start(usize::from(pi), part, poly, (cache_set * 4 + x) as CacheRef, rhythm_off, pair);
            }
        }
    }

    pub fn part_all_notes_off(&mut self, part: usize) {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            if self.polys[usize::from(p)].sustain {
                let held = self.parts[part].holdpedal;
                self.poly_note_off(usize::from(p), held);
            }
            cur = self.polys[usize::from(p)].next;
        }
    }

    pub fn part_all_sound_off(&mut self, part: usize) {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            self.poly_start_decay(usize::from(p));
            cur = self.polys[usize::from(p)].next;
        }
    }

    pub fn part_stop_pedal_hold(&mut self, part: usize) {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            self.poly_stop_pedal_hold(usize::from(p));
            cur = self.polys[usize::from(p)].next;
        }
    }

    fn part_stop_note(&mut self, part: usize, key: u32) {
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            let poly = self.polys[usize::from(p)];
            if poly.key == key && (poly.sustain || key == 0) {
                let held = self.parts[part].holdpedal && key != 0;
                if self.poly_note_off(usize::from(p), held) {
                    break;
                }
            }
            cur = self.polys[usize::from(p)].next;
        }
    }

    pub fn part_active_non_releasing_partial_count(&self, part: usize) -> u32 {
        let mut n = 0u32;
        let mut cur = self.parts[part].first_poly;
        while let Some(p) = cur {
            let poly = &self.polys[usize::from(p)];
            if poly.state != PolyState::Releasing {
                n += poly.active_partial_count;
            }
            cur = poly.next;
        }
        n
    }

    pub fn part_partial_deactivated(&mut self, part: usize, poly: usize) {
        self.parts[part].active_partial_count = self.parts[part].active_partial_count.wrapping_sub(1);
        if !self.poly_is_active(poly) {
            self.list_remove(part, poly);
            self.partial_manager_poly_freed(poly);
        }
    }

    fn part_poly_state_changed(&mut self, part: usize, old_state: PolyState, new_state: PolyState) {
        if part == 8 {
            return;
        }
        match new_state {
            PolyState::Playing => {
                let n = self.parts[part].active_non_releasing_poly_count;
                self.parts[part].active_non_releasing_poly_count += 1;
                if n == 0 {
                    self.display_voice_part_state_changed(part, true);
                }
            }
            PolyState::Releasing | PolyState::Inactive => {
                if old_state == PolyState::Playing || old_state == PolyState::Held {
                    self.parts[part].active_non_releasing_poly_count = self.parts[part].active_non_releasing_poly_count.wrapping_sub(1);
                    if self.parts[part].active_non_releasing_poly_count == 0 {
                        self.display_voice_part_state_changed(part, false);
                    }
                }
            }
            _ => {}
        }
    }

    // ================= PartialManager =================
    pub fn partial_manager_init(&mut self) {
        self.inactive_partial_count = PARTIAL_COUNT;
        self.first_free_poly_index = 0;
        for i in 0..PARTIAL_COUNT {
            self.partials[i] = Partial::new();
            self.inactive_partials[i] = (PARTIAL_COUNT - i - 1) as u8;
            self.polys[i] = Poly::new();
            self.free_polys[i] = Some(i as u8);
        }
        self.num_reserved_partials_for_part = [0; 9];
    }

    pub fn partial_manager_clear_already_outputed(&mut self) {
        for i in 0..PARTIAL_COUNT {
            self.partials[i].already_outputed = false;
        }
    }

    pub fn partial_manager_deactivate_all(&mut self) {
        for i in 0..PARTIAL_COUNT {
            self.partial_deactivate(i);
        }
    }

    pub fn partial_manager_set_reserve(&mut self, rset: [u8; 9]) {
        self.num_reserved_partials_for_part = rset;
    }

    pub fn partial_manager_alloc_partial(&mut self, part_num: usize) -> Option<u8> {
        if self.inactive_partial_count > 0 {
            self.inactive_partial_count -= 1;
            let idx = self.inactive_partials[self.inactive_partial_count];
            self.partial_activate(usize::from(idx), part_num as i32);
            return Some(idx);
        }
        None
    }

    pub fn free_partial_count(&self) -> u32 {
        self.inactive_partial_count as u32
    }

    fn abort_first_releasing_poly_where_reserve_exceeded(&mut self, min_part: i32) -> bool {
        let mut min_part = min_part;
        if min_part == 8 {
            min_part = -1;
        }
        let mut part_num = 7;
        while part_num >= min_part {
            let use_part_num = if part_num == -1 { 8 } else { part_num as usize };
            if self.parts[use_part_num].active_partial_count > u32::from(self.num_reserved_partials_for_part[use_part_num])
                && self.part_abort_first_poly_state(use_part_num, PolyState::Releasing)
            {
                return true;
            }
            part_num -= 1;
        }
        false
    }

    fn abort_first_poly_prefer_held_where_reserve_exceeded(&mut self, min_part: i32) -> bool {
        let mut min_part = min_part;
        if min_part == 8 {
            min_part = -1;
        }
        let mut part_num = 7;
        while part_num >= min_part {
            let use_part_num = if part_num == -1 { 8 } else { part_num as usize };
            if self.parts[use_part_num].active_partial_count > u32::from(self.num_reserved_partials_for_part[use_part_num])
                && self.part_abort_first_poly_prefer_held(use_part_num)
            {
                return true;
            }
            part_num -= 1;
        }
        false
    }

    fn abort_first_poly_prefer_releasing_then_held_where_reserve_exceeded(&mut self, min_part_num: i32) -> bool {
        let mut candidate = 7;
        while candidate >= min_part_num {
            let c = candidate as usize;
            if self.parts[c].active_partial_count > u32::from(self.num_reserved_partials_for_part[c]) {
                return self.abort_first_poly_on_part_prefer_releasing_then_held(c);
            }
            candidate -= 1;
        }
        false
    }

    fn abort_first_poly_on_part_prefer_releasing_then_held(&mut self, part_num: usize) -> bool {
        if self.part_abort_first_poly_state(part_num, PolyState::Releasing) {
            return true;
        }
        self.part_abort_first_poly_prefer_held(part_num)
    }

    pub fn partial_manager_free_partials(&mut self, needed: u32, part_num: usize) -> bool {
        if self.features().new_gen_note_cancellation {
            return self.free_partials_new_gen(needed, part_num);
        }
        while self.aborting_poly.is_none() && self.free_partial_count() < needed {
            if self.part_active_non_releasing_partial_count(part_num) + needed > u32::from(self.num_reserved_partials_for_part[part_num]) {
                if (self.patch_assign_mode(part_num) & 1) != 0 {
                    return false;
                }
                if needed <= u32::from(self.num_reserved_partials_for_part[part_num]) {
                    self.abort_first_poly_on_part_prefer_releasing_then_held(part_num);
                    continue;
                }
                if self.abort_first_poly_prefer_releasing_then_held_where_reserve_exceeded(if part_num < 8 { part_num as i32 } else { 0 }) {
                    continue;
                }
                if self.parts[8].active_partial_count > u32::from(self.num_reserved_partials_for_part[8])
                    && self.abort_first_poly_on_part_prefer_releasing_then_held(8)
                {
                    continue;
                }
                return false;
            }
            if self.abort_first_poly_prefer_releasing_then_held_where_reserve_exceeded(0) {
                continue;
            }
            if self.parts[8].active_partial_count > u32::from(self.num_reserved_partials_for_part[8])
                && self.abort_first_poly_on_part_prefer_releasing_then_held(8)
            {
                continue;
            }
            if self.abort_first_poly_on_part_prefer_releasing_then_held(part_num) {
                continue;
            }
            return false;
        }
        true
    }

    fn free_partials_new_gen(&mut self, needed: u32, part_num: usize) -> bool {
        if needed == 0 {
            return true;
        }
        if self.free_partial_count() >= needed {
            return true;
        }
        loop {
            if !self.abort_first_releasing_poly_where_reserve_exceeded(0) {
                break;
            }
            if self.aborting_poly.is_some() || self.free_partial_count() >= needed {
                return true;
            }
        }
        if self.part_active_non_releasing_partial_count(part_num) + needed > u32::from(self.num_reserved_partials_for_part[part_num]) {
            if (self.patch_assign_mode(part_num) & 1) != 0 {
                return false;
            }
            loop {
                if !self.abort_first_poly_prefer_held_where_reserve_exceeded(part_num as i32) {
                    break;
                }
                if self.aborting_poly.is_some() || self.free_partial_count() >= needed {
                    return true;
                }
            }
            if needed > u32::from(self.num_reserved_partials_for_part[part_num]) {
                return false;
            }
        } else {
            loop {
                if !self.abort_first_poly_prefer_held_where_reserve_exceeded(-1) {
                    break;
                }
                if self.aborting_poly.is_some() || self.free_partial_count() >= needed {
                    return true;
                }
            }
        }
        loop {
            if !self.part_abort_first_poly_prefer_held(part_num) {
                break;
            }
            if self.aborting_poly.is_some() || self.free_partial_count() >= needed {
                return true;
            }
        }
        false
    }

    pub fn partial_manager_assign_poly_to_part(&mut self, part: usize) -> Option<u8> {
        if self.first_free_poly_index < PARTIAL_COUNT {
            let poly = self.free_polys[self.first_free_poly_index];
            self.free_polys[self.first_free_poly_index] = None;
            self.first_free_poly_index += 1;
            if let Some(p) = poly {
                self.polys[usize::from(p)].part = Some(part as u8);
            }
            return poly;
        }
        None
    }

    pub fn partial_manager_poly_freed(&mut self, poly: usize) {
        if self.first_free_poly_index != 0 {
            self.first_free_poly_index -= 1;
            self.free_polys[self.first_free_poly_index] = Some(poly as u8);
        }
        self.polys[poly].part = None;
    }

    pub fn partial_manager_partial_deactivated(&mut self, partial_index: usize) {
        if self.inactive_partial_count < PARTIAL_COUNT {
            self.inactive_partials[self.inactive_partial_count] = partial_index as u8;
            self.inactive_partial_count += 1;
        }
    }
}

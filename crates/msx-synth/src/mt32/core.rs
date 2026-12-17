// made in Kim.T.W. 수정일 : 2026-12-12
//! 합성기 핵심 상태 (`Synth` 의 멤버 + `Part`·`Poly`·`Partial`·`PartialManager`·`MemParams` 의 자료).
//!
//! C 의 객체 그래프(포인터)는 인덱스(`u8`/`usize`)로 바꿨다. `mt32ram` 은 포장(packed) 구조체 `MemParams` 그대로의
//! 바이트 배열(69035 바이트)이다. `partialParam`·`patchTemp`·`rhythmTemp`·`system` 포인터는 이 배열 안의 오프셋이다
//! (연주 중인 소리가 SysEx 쓰기를 곧바로 보는 C 의 동작을 그대로 두려는 것).

use super::display::Display;
use super::la32::{PartialPair, Ramp};
use super::reverb::Reverb;
use super::rom::{ControlRomMap, CONTROL_ROM_MAPS};

pub const PARTIAL_COUNT: usize = 32;
pub const MAX_SAMPLES_PER_RUN: usize = 4096;
pub const PCM_MAX: usize = 512 * 1024;
pub const CONTROL_ROM_SIZE: usize = 64 * 1024;

// MemParams 배치 (포장 구조체)
pub const PATCH_TEMP_SIZE: usize = 16;
pub const RHYTHM_TEMP_SIZE: usize = 4;
pub const TIMBRE_SIZE: usize = 246;
pub const PATCH_SIZE: usize = 8;
pub const PADDED_TIMBRE_SIZE: usize = 256;
pub const PATCH_TEMP_OFF: usize = 0;
pub const RHYTHM_TEMP_OFF: usize = PATCH_TEMP_OFF + 9 * PATCH_TEMP_SIZE; // 144
pub const TIMBRE_TEMP_OFF: usize = RHYTHM_TEMP_OFF + 85 * RHYTHM_TEMP_SIZE; // 484
pub const PATCHES_OFF: usize = TIMBRE_TEMP_OFF + 8 * TIMBRE_SIZE; // 2452
pub const TIMBRES_OFF: usize = PATCHES_OFF + 128 * PATCH_SIZE; // 3476
pub const SYSTEM_OFF: usize = TIMBRES_OFF + 256 * PADDED_TIMBRE_SIZE; // 69012
pub const SYSTEM_SIZE: usize = 23;
pub const RAM_SIZE: usize = SYSTEM_OFF + SYSTEM_SIZE; // 69035

/// 음색 하나의 부분음(partial) 변수 58 바이트 (`TimbreParam::PartialParam`)
#[derive(Clone, Copy)]
pub struct PP(pub [u8; 58]);

impl PP {
    pub const fn zero() -> Self {
        PP([0; 58])
    }
    #[inline]
    pub fn pitch_coarse(&self) -> u8 {
        self.0[0]
    }
    #[inline]
    pub fn pitch_fine(&self) -> u8 {
        self.0[1]
    }
    #[inline]
    pub fn pitch_keyfollow(&self) -> u8 {
        self.0[2]
    }
    #[inline]
    pub fn pitch_bender_enabled(&self) -> u8 {
        self.0[3]
    }
    #[inline]
    pub fn waveform(&self) -> u8 {
        self.0[4]
    }
    #[inline]
    pub fn pcm_wave(&self) -> u8 {
        self.0[5]
    }
    #[inline]
    pub fn pulse_width(&self) -> u8 {
        self.0[6]
    }
    #[inline]
    pub fn pulse_width_velo_sensitivity(&self) -> u8 {
        self.0[7]
    }
    #[inline]
    pub fn pitch_env_depth(&self) -> u8 {
        self.0[8]
    }
    #[inline]
    pub fn pitch_env_velo_sensitivity(&self) -> u8 {
        self.0[9]
    }
    #[inline]
    pub fn pitch_env_time_keyfollow(&self) -> u8 {
        self.0[10]
    }
    #[inline]
    pub fn pitch_env_time(&self, i: usize) -> u8 {
        self.0[11 + i]
    }
    #[inline]
    pub fn pitch_env_level(&self, i: usize) -> u8 {
        self.0[15 + i]
    }
    #[inline]
    pub fn pitch_lfo_rate(&self) -> u8 {
        self.0[20]
    }
    #[inline]
    pub fn pitch_lfo_depth(&self) -> u8 {
        self.0[21]
    }
    #[inline]
    pub fn pitch_lfo_mod_sensitivity(&self) -> u8 {
        self.0[22]
    }
    #[inline]
    pub fn tvf_cutoff(&self) -> u8 {
        self.0[23]
    }
    #[inline]
    pub fn tvf_resonance(&self) -> u8 {
        self.0[24]
    }
    #[inline]
    pub fn tvf_keyfollow(&self) -> u8 {
        self.0[25]
    }
    #[inline]
    pub fn tvf_bias_point(&self) -> u8 {
        self.0[26]
    }
    #[inline]
    pub fn tvf_bias_level(&self) -> u8 {
        self.0[27]
    }
    #[inline]
    pub fn tvf_env_depth(&self) -> u8 {
        self.0[28]
    }
    #[inline]
    pub fn tvf_env_velo_sensitivity(&self) -> u8 {
        self.0[29]
    }
    #[inline]
    pub fn tvf_env_depth_keyfollow(&self) -> u8 {
        self.0[30]
    }
    #[inline]
    pub fn tvf_env_time_keyfollow(&self) -> u8 {
        self.0[31]
    }
    #[inline]
    pub fn tvf_env_time(&self, i: usize) -> u8 {
        self.0[32 + i]
    }
    #[inline]
    pub fn tvf_env_level(&self, i: usize) -> u8 {
        self.0[37 + i]
    }
    #[inline]
    pub fn tva_level(&self) -> u8 {
        self.0[41]
    }
    #[inline]
    pub fn tva_velo_sensitivity(&self) -> u8 {
        self.0[42]
    }
    #[inline]
    pub fn tva_bias_point1(&self) -> u8 {
        self.0[43]
    }
    #[inline]
    pub fn tva_bias_level1(&self) -> u8 {
        self.0[44]
    }
    #[inline]
    pub fn tva_bias_point2(&self) -> u8 {
        self.0[45]
    }
    #[inline]
    pub fn tva_bias_level2(&self) -> u8 {
        self.0[46]
    }
    #[inline]
    pub fn tva_env_time_keyfollow(&self) -> u8 {
        self.0[47]
    }
    #[inline]
    pub fn tva_env_time_velo_sensitivity(&self) -> u8 {
        self.0[48]
    }
    #[inline]
    pub fn tva_env_time(&self, i: usize) -> u8 {
        self.0[49 + i]
    }
    #[inline]
    pub fn tva_env_level(&self, i: usize) -> u8 {
        self.0[54 + i]
    }
}

/// `PatchCache`
#[derive(Clone, Copy)]
pub struct PatchCache {
    pub play_partial: bool,
    pub pcm_partial: bool,
    pub pcm: i32,
    pub waveform: u8,
    pub structure_mix: u32,
    pub structure_position: i32,
    pub structure_pair: i32,
    pub dirty: bool,
    pub partial_count: u32,
    pub sustain: bool,
    pub reverb: bool,
    pub src_partial: PP,
    /// `partialParam` 포인터 = `ram` 안의 오프셋
    pub partial_param: usize,
}

impl PatchCache {
    pub const fn zero() -> Self {
        PatchCache {
            play_partial: false,
            pcm_partial: false,
            pcm: 0,
            waveform: 0,
            structure_mix: 0,
            structure_position: 0,
            structure_pair: 0,
            dirty: false,
            partial_count: 0,
            sustain: false,
            reverb: false,
            src_partial: PP::zero(),
            partial_param: 0,
        }
    }
}

/// 캐시 위치 표지 (`const PatchCache *patchCache` 포인터): `집합*4 + 칸`. 집합 0..8 = 파트, 9.. = 리듬 악기(9+드럼 번호)
pub type CacheRef = u16;
pub const CACHE_NONE: CacheRef = 0xFFFF;
pub const CACHE_BACKUP: CacheRef = 0xFFFE;
pub const CACHE_SETS: usize = 9 + 85;

/// 연주 상태 (`PolyState`)
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PolyState {
    Playing,
    Held,
    Releasing,
    Inactive,
}

#[derive(Clone, Copy)]
pub struct Poly {
    pub part: Option<u8>,
    pub key: u32,
    pub velocity: u32,
    pub active_partial_count: u32,
    pub sustain: bool,
    pub state: PolyState,
    pub partials: [Option<u8>; 4],
    pub next: Option<u8>,
}

impl Poly {
    pub const fn new() -> Self {
        Poly { part: None, key: 255, velocity: 255, active_partial_count: 0, sustain: false, state: PolyState::Inactive, partials: [None; 4], next: None }
    }
}

#[derive(Clone, Copy)]
pub struct Part {
    pub part_num: usize,
    pub holdpedal: bool,
    pub active_partial_count: u32,
    pub active_non_releasing_poly_count: u32,
    pub first_poly: Option<u8>,
    pub last_poly: Option<u8>,
    pub current_instr: [u8; 11],
    pub volume_override: u8,
    pub modulation: u8,
    pub expression: u8,
    pub pitch_bend: i32,
    pub nrpn: bool,
    pub rpn: u16,
    pub pitch_bender_range: u16,
}

impl Part {
    pub const fn new(part_num: usize) -> Self {
        Part {
            part_num,
            holdpedal: false,
            active_partial_count: 0,
            active_non_releasing_poly_count: 0,
            first_poly: None,
            last_poly: None,
            current_instr: [0; 11],
            volume_override: 255,
            modulation: 0,
            expression: 100,
            pitch_bend: 0,
            nrpn: false,
            rpn: 0,
            pitch_bender_range: 0,
        }
    }
}

pub const TVA_PHASE_BASIC: i32 = 0;
pub const TVA_PHASE_ATTACK: i32 = 1;
pub const TVA_PHASE_2: i32 = 2;
pub const TVA_PHASE_3: i32 = 3;
pub const TVA_PHASE_4: i32 = 4;
pub const TVA_PHASE_SUSTAIN: i32 = 5;
pub const TVA_PHASE_RELEASE: i32 = 6;
pub const TVA_PHASE_DEAD: i32 = 7;

#[derive(Clone, Copy)]
pub struct Tva {
    pub part: u8,
    pub partial_param: usize,
    pub rhythm_temp: Option<usize>,
    pub playing: bool,
    pub bias_amp_subtraction: i32,
    pub velo_amp_subtraction: i32,
    pub key_time_subtraction: i32,
    pub target: u8,
    pub phase: i32,
}

#[derive(Clone, Copy)]
pub struct Tvp {
    pub part: u8,
    pub partial_param: usize,
    pub process_timer_increment: i32,
    pub counter: i32,
    pub time_elapsed: u32,
    pub phase: i32,
    pub base_pitch: u32,
    pub target_pitch_offset_without_lfo: i32,
    pub current_pitch_offset: i32,
    pub lfo_pitch_offset: i16,
    pub time_keyfollow_subtraction: i8,
    pub pitch_offset_change_per_big_tick: i16,
    pub target_pitch_offset_reached_big_tick: u16,
    pub shifts: u32,
    pub pitch: u16,
}

#[derive(Clone, Copy)]
pub struct Tvf {
    pub partial_param: usize,
    pub base_cutoff: u8,
    pub key_time_subtraction: i32,
    pub level_mult: u32,
    pub target: u8,
    pub phase: u32,
}

#[derive(Clone, Copy)]
pub struct Partial {
    pub sample_num: u32,
    pub left_pan_value: i32,
    pub right_pan_value: i32,
    pub owner_part: i32,
    pub mix_type: i32,
    pub structure_position: i32,
    pub pcm_num: i32,
    /// `pcmWave` 포인터 = `pcm_waves` 의 번호
    pub pcm_wave: Option<u16>,
    pub pulse_width_val: i32,
    pub poly: Option<u8>,
    pub pair: Option<u8>,
    pub tva: Tva,
    pub tvp: Tvp,
    pub tvf: Tvf,
    pub amp_ramp: Ramp,
    pub cutoff_modifier_ramp: Ramp,
    pub la32: PartialPair,
    pub patch_cache: CacheRef,
    pub cache_backup: PatchCache,
    pub already_outputed: bool,
}

impl Partial {
    pub const fn new() -> Self {
        Partial {
            sample_num: 0,
            left_pan_value: 0,
            right_pan_value: 0,
            owner_part: -1,
            mix_type: 0,
            structure_position: 0,
            pcm_num: 0,
            pcm_wave: None,
            pulse_width_val: 0,
            poly: None,
            pair: None,
            tva: Tva {
                part: 0,
                partial_param: 0,
                rhythm_temp: None,
                playing: false,
                bias_amp_subtraction: 0,
                velo_amp_subtraction: 0,
                key_time_subtraction: 0,
                target: 0,
                phase: TVA_PHASE_DEAD,
            },
            tvp: Tvp {
                part: 0,
                partial_param: 0,
                process_timer_increment: 0,
                counter: 0,
                time_elapsed: 0,
                phase: 0,
                base_pitch: 0,
                target_pitch_offset_without_lfo: 0,
                current_pitch_offset: 0,
                lfo_pitch_offset: 0,
                time_keyfollow_subtraction: 0,
                pitch_offset_change_per_big_tick: 0,
                target_pitch_offset_reached_big_tick: 0,
                shifts: 0,
                pitch: 0,
            },
            tvf: Tvf { partial_param: 0, base_cutoff: 0, key_time_subtraction: 0, level_mult: 0, target: 0, phase: 0 },
            amp_ramp: Ramp::new(),
            cutoff_modifier_ramp: Ramp::new(),
            la32: PartialPair::new(),
            patch_cache: CACHE_NONE,
            cache_backup: PatchCache::zero(),
            already_outputed: false,
        }
    }
}

/// PCM 파형 표 항목 (`PCMWaveEntry`): `ctrl_off` = 제어 ROM 안 `ControlROMPCMStruct` 위치 (pos, len, pitchLSB, pitchMSB)
#[derive(Clone, Copy)]
pub struct PcmWave {
    pub addr: u32,
    pub len: u32,
    pub looped: bool,
    pub ctrl_off: usize,
}

/// 메모리 영역 종류 (`MemoryRegionType`)
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RegionType {
    PatchTemp,
    RhythmTemp,
    TimbreTemp,
    Patches,
    Timbres,
    System,
    Display,
    Reset,
}

/// 영역의 최댓값 표가 있는 곳 (`maxTable`)
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MaxTable {
    None,
    /// 제어 ROM 안 오프셋
    Ctrl(usize),
    /// 채워 넣은 음색 최댓값 표 (`paddedTimbreMaxTable`)
    PaddedTimbre,
}

/// 메모리 영역 (`MemoryRegion`)
#[derive(Clone, Copy)]
pub struct Region {
    pub rtype: RegionType,
    /// `realMemory` = `ram` 안의 오프셋 (읽고 쓸 수 있는 영역만)
    pub real: Option<usize>,
    pub max_table: MaxTable,
    pub start_addr: u32,
    pub entry_size: u32,
    pub entries: u32,
}

/// 합성기 핵심. 크기: 약 1.5 MiB (`size_of::<Core>()`), 대부분 PCM 해독표(1 MiB)·RAM 그림 둘·MIDI 큐.
pub struct Core {
    pub ram: [u8; RAM_SIZE],
    pub default_ram: [u8; RAM_SIZE],
    pub ctrl: [u8; CONTROL_ROM_SIZE],
    pub pcm: [i16; PCM_MAX],
    pub pcm_size: usize,
    pub map: usize,
    pub pcm_waves: [PcmWave; 256],
    pub sound_group_ix: [u8; 128],
    pub sound_group_names: [[u8; 9]; 19],
    pub padded_timbre_max: [u8; PADDED_TIMBRE_SIZE],
    pub regions: [Region; 8],
    pub parts: [Part; 9],
    pub caches: [[PatchCache; 4]; CACHE_SETS],
    pub polys: [Poly; PARTIAL_COUNT],
    pub free_polys: [Option<u8>; PARTIAL_COUNT],
    pub first_free_poly_index: usize,
    pub partials: [Partial; PARTIAL_COUNT],
    pub inactive_partials: [u8; PARTIAL_COUNT],
    pub inactive_partial_count: usize,
    pub num_reserved_partials_for_part: [u8; 9],
    pub aborting_poly: Option<u8>,
    pub chantable: [[u8; 9]; 16],
    pub aborting_part_ix: u32,
    pub master_tune_pitch_delta: i32,
    pub master_volume_override: u8,
    /// 앞면 단추 흉내 상태 ([`super::panel`], 2026-12-12)
    pub panel: super::panel::Panel,
    pub nice_amp_ramp: bool,
    pub nice_panning: bool,
    pub nice_partial_mixing: bool,
    /// 사건 큐가 비어 있지 않은가 (`!midiQueue->isEmpty()`; 큐는 `Synth` 쪽에 있어 바깥에서 맞춰 준다)
    pub queue_nonempty: bool,
    /// 파트가 만들어졌는가 (C 의 `parts[i] != NULL`)
    pub parts_created: bool,
    pub last_received_midi_event_timestamp: u32,
    pub rendered_sample_count: u32,
    pub reverb: Reverb,
    /// 지금 쓰는 리버브 방식 (0..3), 꺼져 있으면 None (`reverbModel`)
    pub reverb_mode: Option<u8>,
    /// MT-32 호환 리버브 계수를 쓰는가 (`mt32CompatibleMode`)
    pub reverb_mt32_compatible: bool,
    pub reverb_overridden: bool,
    pub midi_delay_mode: u8,
    pub dac_input_mode: u8,
    pub reversed_stereo_enabled: bool,
    pub opened: bool,
    pub activated: bool,
    pub display: Display,
    pub old_mt32_display_features: bool,
    /// `rand()` 대용 선형 합동 발생기 (mt32w.cpp 의 FE_UEFI `rand`: seed 12345)
    pub rng: u32,
}

impl Core {
    pub const fn new() -> Self {
        Core {
            ram: [0; RAM_SIZE],
            default_ram: [0; RAM_SIZE],
            ctrl: [0; CONTROL_ROM_SIZE],
            pcm: [0; PCM_MAX],
            pcm_size: 0,
            map: 0,
            pcm_waves: [PcmWave { addr: 0, len: 0, looped: false, ctrl_off: 0 }; 256],
            sound_group_ix: [0; 128],
            sound_group_names: [[0; 9]; 19],
            padded_timbre_max: [0; PADDED_TIMBRE_SIZE],
            regions: [Region { rtype: RegionType::PatchTemp, real: None, max_table: MaxTable::None, start_addr: 0, entry_size: 0, entries: 0 }; 8],
            parts: [Part::new(0), Part::new(1), Part::new(2), Part::new(3), Part::new(4), Part::new(5), Part::new(6), Part::new(7), Part::new(8)],
            caches: [[PatchCache::zero(); 4]; CACHE_SETS],
            polys: [Poly::new(); PARTIAL_COUNT],
            free_polys: [None; PARTIAL_COUNT],
            first_free_poly_index: 0,
            partials: [Partial::new(); PARTIAL_COUNT],
            inactive_partials: [0; PARTIAL_COUNT],
            inactive_partial_count: 0,
            num_reserved_partials_for_part: [0; 9],
            aborting_poly: None,
            chantable: [[0xFF; 9]; 16],
            aborting_part_ix: 0,
            master_tune_pitch_delta: 0,
            master_volume_override: 255,
            panel: super::panel::Panel { prev: 0, part: 0 },
            nice_amp_ramp: true,
            nice_panning: false,
            nice_partial_mixing: false,
            queue_nonempty: false,
            parts_created: false,
            last_received_midi_event_timestamp: 0,
            rendered_sample_count: 0,
            reverb: Reverb::new(),
            reverb_mode: None,
            reverb_mt32_compatible: false,
            reverb_overridden: false,
            midi_delay_mode: 1,
            dac_input_mode: 0,
            reversed_stereo_enabled: false,
            opened: false,
            activated: false,
            display: Display::new(),
            old_mt32_display_features: false,
            rng: 12345,
        }
    }

    #[inline]
    pub fn rom_map(&self) -> &'static ControlRomMap {
        &CONTROL_ROM_MAPS[self.map]
    }

    /// `rand()` (mt32w.cpp FE_UEFI): `s = s*1103515245+12345; (s>>16)&0x7FFF`
    #[inline]
    pub fn rand(&mut self) -> i32 {
        self.rng = self.rng.wrapping_mul(1103515245).wrapping_add(12345);
        ((self.rng >> 16) & 0x7FFF) as i32
    }

    #[inline]
    pub fn pp(&self, off: usize) -> PP {
        let mut a = [0u8; 58];
        a.copy_from_slice(&self.ram[off..off + 58]);
        PP(a)
    }

    // ---- PatchTemp (파트 p 의 16 바이트) ----
    #[inline]
    pub fn patch_temp_off(part: usize) -> usize {
        PATCH_TEMP_OFF + part * PATCH_TEMP_SIZE
    }
    #[inline]
    pub fn patch_timbre_group(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part)]
    }
    #[inline]
    pub fn patch_timbre_num(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 1]
    }
    #[inline]
    pub fn patch_key_shift(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 2]
    }
    #[inline]
    pub fn patch_fine_tune(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 3]
    }
    #[inline]
    pub fn patch_bender_range(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 4]
    }
    #[inline]
    pub fn patch_assign_mode(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 5]
    }
    #[inline]
    pub fn patch_reverb_switch(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 6]
    }
    #[inline]
    pub fn patch_output_level(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 8]
    }
    #[inline]
    pub fn patch_panpot(&self, part: usize) -> u8 {
        self.ram[Self::patch_temp_off(part) + 9]
    }
    #[inline]
    pub fn system_master_vol(&self) -> u8 {
        self.ram[SYSTEM_OFF + 22]
    }
    #[inline]
    pub fn features(&self) -> &'static super::rom::Features {
        CONTROL_ROM_MAPS[self.map].features
    }
}

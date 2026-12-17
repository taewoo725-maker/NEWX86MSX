// made in Kim.T.W. 수정일 : 2026-11-28
//! ROM 식별(SHA-1)과 제어 ROM 별 메모리 지도·기능표 — `ROMInfo.cpp`, `Synth.cpp` 의 ControlROMMaps·ControlROMFeatureSet.
//!
//! 풀 이미지(제어 64 KiB 또는 128 KiB, PCM 512 KiB 또는 1 MiB)만 알아본다. 반쪽 ROM(Mux/FirstHalf) 합치기는 옮기지 않았다
//! (X86MSX 의 mt32w.cpp 도 `makeROMImage(file)` 로 풀 이미지만 쓴다).

/// 제어 ROM 기능표 (`ControlROMFeatureSet`)
pub struct Features {
    pub quirk_base_pitch_overflow: bool,
    pub quirk_pitch_envelope_overflow: bool,
    pub quirk_ring_modulation_no_mix: bool,
    pub quirk_tva_zero_env_levels: bool,
    pub quirk_pan_mult: bool,
    pub quirk_key_shift: bool,
    pub quirk_tvf_base_cutoff_limit: bool,
    pub quirk_fast_pitch_changes: bool,
    pub quirk_display_custom_message_priority: bool,
    pub old_mt32_display_features: bool,
    pub new_gen_note_cancellation: bool,
    pub default_reverb_mt32_compatible: bool,
    pub old_mt32_analog_lpf: bool,
}

const fn feat(v: [bool; 13]) -> Features {
    Features {
        quirk_base_pitch_overflow: v[0],
        quirk_pitch_envelope_overflow: v[1],
        quirk_ring_modulation_no_mix: v[2],
        quirk_tva_zero_env_levels: v[3],
        quirk_pan_mult: v[4],
        quirk_key_shift: v[5],
        quirk_tvf_base_cutoff_limit: v[6],
        quirk_fast_pitch_changes: v[7],
        quirk_display_custom_message_priority: v[8],
        old_mt32_display_features: v[9],
        new_gen_note_cancellation: v[10],
        default_reverb_mt32_compatible: v[11],
        old_mt32_analog_lpf: v[12],
    }
}

const T: bool = true;
const F: bool = false;
pub static OLD_MT32_ELDER: Features = feat([T, T, T, T, T, T, T, F, T, T, F, T, T]);
pub static OLD_MT32_LATER: Features = feat([T, T, T, T, T, T, T, F, F, T, F, T, T]);
pub static NEW_MT32_COMPATIBLE: Features = feat([F, F, F, F, F, F, F, F, F, F, T, F, F]);
pub static CM32LN_COMPATIBLE: Features = feat([F, F, F, F, F, F, F, T, F, F, T, F, F]);

/// 제어 ROM 별 메모리 지도 (`ControlROMMap`)
pub struct ControlRomMap {
    pub short_name: &'static str,
    pub features: &'static Features,
    pub pcm_table: u16,
    pub pcm_count: u16,
    pub timbre_a_map: u16,
    pub timbre_a_offset: u16,
    pub timbre_a_compressed: bool,
    pub timbre_b_map: u16,
    pub timbre_b_offset: u16,
    pub timbre_b_compressed: bool,
    pub timbre_r_map: u16,
    pub timbre_r_count: u16,
    pub rhythm_settings: u16,
    pub rhythm_settings_count: u16,
    pub reserve_settings: u16,
    pub pan_settings: u16,
    pub program_settings: u16,
    pub rhythm_max_table: u16,
    pub patch_max_table: u16,
    pub system_max_table: u16,
    pub timbre_max_table: u16,
    pub sound_groups_table: u16,
    pub sound_groups_count: u16,
    pub startup_message: u16,
    pub sysex_error_message: u16,
}

pub static CONTROL_ROM_MAPS: [ControlRomMap; 12] = [
    ControlRomMap {
        short_name: "ctrl_mt32_1_04",
        features: &OLD_MT32_ELDER,
        pcm_table: 0x3000, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x0000, timbre_a_compressed: false,
        timbre_b_map: 0xC000, timbre_b_offset: 0x4000, timbre_b_compressed: false,
        timbre_r_map: 0x3200, timbre_r_count: 30,
        rhythm_settings: 0x73A6, rhythm_settings_count: 85,
        reserve_settings: 0x57C7, pan_settings: 0x57E2, program_settings: 0x57D0,
        rhythm_max_table: 0x5252, patch_max_table: 0x525E, system_max_table: 0x526E, timbre_max_table: 0x520A,
        sound_groups_table: 0x7064, sound_groups_count: 19,
        startup_message: 0x217A, sysex_error_message: 0x4BB6,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_1_05",
        features: &OLD_MT32_ELDER,
        pcm_table: 0x3000, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x0000, timbre_a_compressed: false,
        timbre_b_map: 0xC000, timbre_b_offset: 0x4000, timbre_b_compressed: false,
        timbre_r_map: 0x3200, timbre_r_count: 30,
        rhythm_settings: 0x7414, rhythm_settings_count: 85,
        reserve_settings: 0x57C7, pan_settings: 0x57E2, program_settings: 0x57D0,
        rhythm_max_table: 0x5252, patch_max_table: 0x525E, system_max_table: 0x526E, timbre_max_table: 0x520A,
        sound_groups_table: 0x70CA, sound_groups_count: 19,
        startup_message: 0x217A, sysex_error_message: 0x4BB6,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_1_06",
        features: &OLD_MT32_LATER,
        pcm_table: 0x3000, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x0000, timbre_a_compressed: false,
        timbre_b_map: 0xC000, timbre_b_offset: 0x4000, timbre_b_compressed: false,
        timbre_r_map: 0x3200, timbre_r_count: 30,
        rhythm_settings: 0x7414, rhythm_settings_count: 85,
        reserve_settings: 0x57D9, pan_settings: 0x57F4, program_settings: 0x57E2,
        rhythm_max_table: 0x5264, patch_max_table: 0x5270, system_max_table: 0x5280, timbre_max_table: 0x521C,
        sound_groups_table: 0x70CA, sound_groups_count: 19,
        startup_message: 0x217A, sysex_error_message: 0x4BBA,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_1_07",
        features: &OLD_MT32_LATER,
        pcm_table: 0x3000, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x0000, timbre_a_compressed: false,
        timbre_b_map: 0xC000, timbre_b_offset: 0x4000, timbre_b_compressed: false,
        timbre_r_map: 0x3200, timbre_r_count: 30,
        rhythm_settings: 0x73fe, rhythm_settings_count: 85,
        reserve_settings: 0x57B1, pan_settings: 0x57CC, program_settings: 0x57BA,
        rhythm_max_table: 0x523C, patch_max_table: 0x5248, system_max_table: 0x5258, timbre_max_table: 0x51F4,
        sound_groups_table: 0x70B0, sound_groups_count: 19,
        startup_message: 0x217A, sysex_error_message: 0x4B92,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_bluer",
        features: &OLD_MT32_LATER,
        pcm_table: 0x3000, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x0000, timbre_a_compressed: false,
        timbre_b_map: 0xC000, timbre_b_offset: 0x4000, timbre_b_compressed: false,
        timbre_r_map: 0x3200, timbre_r_count: 30,
        rhythm_settings: 0x741C, rhythm_settings_count: 85,
        reserve_settings: 0x57E5, pan_settings: 0x5800, program_settings: 0x57EE,
        rhythm_max_table: 0x5270, patch_max_table: 0x527C, system_max_table: 0x528C, timbre_max_table: 0x5228,
        sound_groups_table: 0x70CE, sound_groups_count: 19,
        startup_message: 0x217A, sysex_error_message: 0x4BC6,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_2_03",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F49, pan_settings: 0x4F64, program_settings: 0x4F52,
        rhythm_max_table: 0x4885, patch_max_table: 0x4889, system_max_table: 0x48A2, timbre_max_table: 0x48B9,
        sound_groups_table: 0x5A44, sound_groups_count: 19,
        startup_message: 0x1EF0, sysex_error_message: 0x4066,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_2_04",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F5D, pan_settings: 0x4F78, program_settings: 0x4F66,
        rhythm_max_table: 0x4899, patch_max_table: 0x489D, system_max_table: 0x48B6, timbre_max_table: 0x48CD,
        sound_groups_table: 0x5A58, sound_groups_count: 19,
        startup_message: 0x1EF0, sysex_error_message: 0x406D,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_2_06",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F69, pan_settings: 0x4F84, program_settings: 0x4F72,
        rhythm_max_table: 0x48A5, patch_max_table: 0x48A9, system_max_table: 0x48C2, timbre_max_table: 0x48D9,
        sound_groups_table: 0x5A64, sound_groups_count: 19,
        startup_message: 0x1EF0, sysex_error_message: 0x4021,
    },
    ControlRomMap {
        short_name: "ctrl_mt32_2_07",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 128,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F81, pan_settings: 0x4F9C, program_settings: 0x4F8A,
        rhythm_max_table: 0x48B9, patch_max_table: 0x48BD, system_max_table: 0x48D6, timbre_max_table: 0x48ED,
        sound_groups_table: 0x5A78, sound_groups_count: 19,
        startup_message: 0x1EE7, sysex_error_message: 0x4035,
    },
    ControlRomMap {
        short_name: "ctrl_cm32l_1_00",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 256,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F65, pan_settings: 0x4F80, program_settings: 0x4F6E,
        rhythm_max_table: 0x48A1, patch_max_table: 0x48A5, system_max_table: 0x48BE, timbre_max_table: 0x48D5,
        sound_groups_table: 0x5A6C, sound_groups_count: 19,
        startup_message: 0x1EF0, sysex_error_message: 0x401D,
    },
    ControlRomMap {
        short_name: "ctrl_cm32l_1_02",
        features: &NEW_MT32_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 256,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4F93, pan_settings: 0x4FAE, program_settings: 0x4F9C,
        rhythm_max_table: 0x48CB, patch_max_table: 0x48CF, system_max_table: 0x48E8, timbre_max_table: 0x48FF,
        sound_groups_table: 0x5A96, sound_groups_count: 19,
        startup_message: 0x1EE7, sysex_error_message: 0x4047,
    },
    ControlRomMap {
        short_name: "ctrl_cm32ln_1_00",
        features: &CM32LN_COMPATIBLE,
        pcm_table: 0x8100, pcm_count: 256,
        timbre_a_map: 0x8000, timbre_a_offset: 0x8000, timbre_a_compressed: true,
        timbre_b_map: 0x8080, timbre_b_offset: 0x8000, timbre_b_compressed: true,
        timbre_r_map: 0x8500, timbre_r_count: 64,
        rhythm_settings: 0x8580, rhythm_settings_count: 85,
        reserve_settings: 0x4EC7, pan_settings: 0x4EE2, program_settings: 0x4ED0,
        rhythm_max_table: 0x47FF, patch_max_table: 0x4803, system_max_table: 0x481C, timbre_max_table: 0x4833,
        sound_groups_table: 0x55A2, sound_groups_count: 19,
        startup_message: 0x1F59, sysex_error_message: 0x3F7C,
    },
];

/// 알려진 제어 ROM 이미지: (SHA-1, 파일 크기, 지도 번호). `ROMInfo.cpp` 의 CTRL_* 풀 이미지.
const CONTROL_ROMS: [(&str, usize, usize); 12] = [
    ("5a5cb5a77d7d55ee69657c2f870416daed52dea7", 65536, 0),
    ("e17a3a6d265bf1fa150312061134293d2b58288c", 65536, 1),
    ("a553481f4e2794c10cfe597fef154eef0d8257de", 65536, 2),
    ("b083518fffb7f66b03c23b7eb4f868e62dc5a987", 65536, 3),
    ("7b8c2a5ddb42fd0732e2f22b3340dcf5360edf92", 65536, 4),
    ("5837064c9df4741a55f7c4d8787ac158dff2d3ce", 131072, 5),
    ("2c16432b6c73dd2a3947cba950a0f4c19d6180eb", 131072, 6),
    ("2869cf4c235d671668cfcb62415e2ce8323ad4ed", 131072, 7),
    ("47b52adefedaec475c925e54340e37673c11707c", 131072, 8),
    ("73683d585cd6948cc19547942ca0e14a0319456d", 65536, 9),
    ("a439fbb390da38cada95a7cbb1d6ca199cd66ef8", 65536, 10),
    ("dc1c5b1b90a4646d00f7daf3679733c7badc7077", 65536, 11),
];

/// 알려진 PCM ROM: (SHA-1, 파일 크기, 이름)
const PCM_ROMS: [(&str, usize, &str); 2] = [
    ("f6b1eebc4b2d200ec6d3d21d51325d5b48c60252", 524288, "pcm_mt32"),
    ("289cc298ad532b702461bfc738009d9ebe8025ea", 1048576, "pcm_cm32l"),
];

/// SHA-1 (RFC 3174) — ROM 식별 전용
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let total = data.len();
    let mut pos = 0usize;
    let mut block = [0u8; 64];
    // 완전한 블록들, 그 다음 꼬리(0x80 + 0 채움 + 비트 길이 64비트)
    loop {
        let rem = total - pos;
        if rem >= 64 {
            block.copy_from_slice(&data[pos..pos + 64]);
            sha1_block(&mut h, &block);
            pos += 64;
            continue;
        }
        block = [0u8; 64];
        block[..rem].copy_from_slice(&data[pos..]);
        block[rem] = 0x80;
        if rem >= 56 {
            sha1_block(&mut h, &block);
            block = [0u8; 64];
        }
        let bits = (total as u64).wrapping_mul(8);
        block[56..64].copy_from_slice(&bits.to_be_bytes());
        sha1_block(&mut h, &block);
        break;
    }
    let mut out = [0u8; 20];
    for i in 0..5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

fn sha1_block(h: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
    for (i, wi) in w.iter().enumerate() {
        let (f, k) = match i / 20 {
            0 => ((b & c) | (!b & d), 0x5A82_7999u32),
            1 => (b ^ c ^ d, 0x6ED9_EBA1),
            2 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = t;
    }
    h[0] = h[0].wrapping_add(a);
    h[1] = h[1].wrapping_add(b);
    h[2] = h[2].wrapping_add(c);
    h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e);
}

fn hex_eq(digest: &[u8; 20], hex: &str) -> bool {
    let hb = hex.as_bytes();
    if hb.len() != 40 {
        return false;
    }
    for (i, d) in digest.iter().enumerate() {
        let hi = (hb[i * 2] as char).to_digit(16);
        let lo = (hb[i * 2 + 1] as char).to_digit(16);
        match (hi, lo) {
            (Some(hi), Some(lo)) if (hi * 16 + lo) as u8 == *d => {}
            _ => return false,
        }
    }
    true
}

/// 제어 ROM 이미지를 알아본다 (풀 이미지만). 지도 번호(`CONTROL_ROM_MAPS` 위치)를 돌려준다.
pub fn identify_control(data: &[u8]) -> Option<usize> {
    let d = sha1(data);
    CONTROL_ROMS.iter().find(|(h, n, _)| *n == data.len() && hex_eq(&d, h)).map(|r| r.2)
}

/// PCM ROM 이미지를 알아본다 (풀 이미지만). 이름을 돌려준다.
pub fn identify_pcm(data: &[u8]) -> Option<&'static str> {
    let d = sha1(data);
    PCM_ROMS.iter().find(|(h, n, _)| *n == data.len() && hex_eq(&d, h)).map(|r| r.2)
}

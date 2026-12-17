// made in Kim.T.W. 수정일 : 2026-11-28
//! SBR 비트스트림 문법 (`sbr_syntax.c`, `sbr_huff.c`)

use super::tables::*;
use super::*;

fn sbr_reset(sbr: &mut Sbr) {
    if sbr.bs_start_freq != sbr.bs_start_freq_prev
        || sbr.bs_stop_freq != sbr.bs_stop_freq_prev
        || sbr.bs_freq_scale != sbr.bs_freq_scale_prev
        || sbr.bs_alter_scale != sbr.bs_alter_scale_prev
        || sbr.bs_xover_band != sbr.bs_xover_band_prev
        || sbr.bs_noise_bands != sbr.bs_noise_bands_prev
    {
        sbr.reset = 1;
    } else {
        sbr.reset = 0;
    }
    sbr.bs_start_freq_prev = sbr.bs_start_freq;
    sbr.bs_stop_freq_prev = sbr.bs_stop_freq;
    sbr.bs_freq_scale_prev = sbr.bs_freq_scale;
    sbr.bs_alter_scale_prev = sbr.bs_alter_scale;
    sbr.bs_xover_band_prev = sbr.bs_xover_band;
    sbr.bs_noise_bands_prev = sbr.bs_noise_bands;
}

fn calc_sbr_tables(sbr: &mut Sbr, start_freq: u8, stop_freq: u8, samplerate_mode: u8, freq_scale: u8, alter_scale: u8, xover_band: u8) -> u8 {
    let mut result: u8 = 0;
    sbr.k0 = freq::qmf_start_channel(start_freq, samplerate_mode, sbr.sample_rate);
    let k2 = freq::qmf_stop_channel(stop_freq, sbr.sample_rate, sbr.k0);
    let d = i32::from(k2) - i32::from(sbr.k0);
    if sbr.sample_rate >= 48000 {
        if d > 32 {
            result += 1;
        }
    } else if sbr.sample_rate <= 32000 {
        if d > 48 {
            result += 1;
        }
    } else if d > 45 {
        result += 1;
    }
    if freq_scale == 0 {
        result = result.wrapping_add(sbr.master_frequency_table_fs0(sbr.k0, k2, alter_scale));
    } else {
        result = result.wrapping_add(sbr.master_frequency_table(sbr.k0, k2, freq_scale));
    }
    result = result.wrapping_add(sbr.derived_frequency_table(xover_band, k2));
    u8::from(result > 0)
}

/// 원본 `sbr_extension_data` (표 2). 돌려주는 값 0 이 아니면 이 프레임은 SBR 을 쓰지 않는다
pub(in crate::aac) fn sbr_extension_data(ld: &mut BitFile<'_>, sbr: &mut Sbr, cnt: u16, ps_reset_flag: u8) -> u8 {
    let mut result: u8 = 0;
    if ps_reset_flag != 0 {
        sbr.ps_reset_flag = ps_reset_flag;
    }
    let num_sbr_bits1 = ld.pos as u16;
    let bs_extension_type = ld.getbits(4) as u8;
    if bs_extension_type == EXT_SBR_DATA_CRC {
        sbr.bs_sbr_crc_bits = ld.getbits(10) as u16;
    }
    let saved_start_freq = sbr.bs_start_freq;
    let saved_samplerate_mode = sbr.bs_samplerate_mode;
    let saved_stop_freq = sbr.bs_stop_freq;
    let saved_freq_scale = sbr.bs_freq_scale;
    let saved_alter_scale = sbr.bs_alter_scale;
    let saved_xover_band = sbr.bs_xover_band;
    sbr.bs_header_flag = ld.get1bit();
    if sbr.bs_header_flag != 0 {
        sbr_header(ld, sbr);
    }
    sbr_reset(sbr);
    if sbr.header_count != 0 {
        if sbr.reset != 0 || (sbr.bs_header_flag != 0 && sbr.just_seeked != 0) {
            let rt = calc_sbr_tables(sbr, sbr.bs_start_freq, sbr.bs_stop_freq, sbr.bs_samplerate_mode, sbr.bs_freq_scale, sbr.bs_alter_scale, sbr.bs_xover_band);
            if rt > 0 {
                result = result.wrapping_add(calc_sbr_tables(sbr, saved_start_freq, saved_stop_freq, saved_samplerate_mode, saved_freq_scale, saved_alter_scale, saved_xover_band));
            }
        }
        if result == 0 {
            result = sbr_data(ld, sbr);
            if result > 0 && (sbr.reset != 0 || (sbr.bs_header_flag != 0 && sbr.just_seeked != 0)) {
                result = result.wrapping_add(calc_sbr_tables(sbr, saved_start_freq, saved_stop_freq, saved_samplerate_mode, saved_freq_scale, saved_alter_scale, saved_xover_band));
            }
        }
    } else {
        result = 1;
    }
    let num_sbr_bits2 = (ld.pos as u16).wrapping_sub(num_sbr_bits1);
    if 8 * u32::from(cnt) < u32::from(num_sbr_bits2) {
        ld.pos = u32::from(num_sbr_bits1) + 8 * u32::from(cnt);
        sbr.ps_used = 0;
        return 1;
    }
    let mut num_align_bits = ((8 * u32::from(cnt)) as u16).wrapping_sub(num_sbr_bits2);
    while num_align_bits > 7 {
        ld.getbits(8);
        num_align_bits -= 8;
    }
    ld.getbits(u32::from(num_align_bits));
    result
}

/// 표 3
fn sbr_header(ld: &mut BitFile<'_>, sbr: &mut Sbr) {
    sbr.header_count += 1;
    sbr.bs_amp_res = ld.get1bit();
    sbr.bs_start_freq = ld.getbits(4) as u8;
    sbr.bs_stop_freq = ld.getbits(4) as u8;
    sbr.bs_xover_band = ld.getbits(3) as u8;
    ld.getbits(2);
    let extra1 = ld.get1bit();
    let extra2 = ld.get1bit();
    if extra1 != 0 {
        sbr.bs_freq_scale = ld.getbits(2) as u8;
        sbr.bs_alter_scale = ld.get1bit();
        sbr.bs_noise_bands = ld.getbits(2) as u8;
    } else {
        sbr.bs_freq_scale = 2;
        sbr.bs_alter_scale = 1;
        sbr.bs_noise_bands = 2;
    }
    if extra2 != 0 {
        sbr.bs_limiter_bands = ld.getbits(2) as u8;
        sbr.bs_limiter_gains = ld.getbits(2) as u8;
        sbr.bs_interpol_freq = ld.get1bit();
        sbr.bs_smoothing_mode = ld.get1bit();
    } else {
        sbr.bs_limiter_bands = 2;
        sbr.bs_limiter_gains = 2;
        sbr.bs_interpol_freq = 1;
        sbr.bs_smoothing_mode = 1;
    }
}

/// 표 4
fn sbr_data(ld: &mut BitFile<'_>, sbr: &mut Sbr) -> u8 {
    sbr.rate = if sbr.bs_samplerate_mode != 0 { 2 } else { 1 };
    match sbr.id_aac {
        super::super::ID_SCE => {
            let r = sbr_single_channel_element(ld, sbr);
            if r > 0 {
                return r;
            }
        }
        super::super::ID_CPE => {
            let r = sbr_channel_pair_element(ld, sbr);
            if r > 0 {
                return r;
            }
        }
        _ => {}
    }
    0
}

/// 확장 데이터 묶음 (SCE·CPE 공통 꼬리). PS 는 아직 없어 id 와 상관없이 6 비트만 읽는다 (원본이 PS 를 끈 빌드와 같음)
fn extension_tail(ld: &mut BitFile<'_>, sbr: &mut Sbr, single: bool) -> u8 {
    sbr.bs_extended_data = ld.get1bit();
    if sbr.bs_extended_data != 0 {
        let mut ps_ext_read = false;
        let mut cnt = ld.getbits(4) as u16;
        if cnt == 15 {
            cnt += ld.getbits(8) as u16;
        }
        let mut nr_bits_left: u16 = 8 * cnt;
        while nr_bits_left > 7 {
            let mut tmp_nr_bits: u16 = 0;
            sbr.bs_extension_id = ld.getbits(2) as u8;
            tmp_nr_bits += 2;
            if single && sbr.bs_extension_id == 2 {
                if !ps_ext_read {
                    ps_ext_read = true;
                } else {
                    sbr.bs_extension_id = 3; // PS 확장은 한 번만
                }
            }
            tmp_nr_bits += sbr_extension(ld, sbr, sbr.bs_extension_id, nr_bits_left);
            if tmp_nr_bits > nr_bits_left {
                return 1;
            }
            nr_bits_left -= tmp_nr_bits;
        }
        if nr_bits_left > 0 {
            ld.getbits(u32::from(nr_bits_left));
        }
    }
    0
}

/// 표 5
fn sbr_single_channel_element(ld: &mut BitFile<'_>, sbr: &mut Sbr) -> u8 {
    if ld.get1bit() != 0 {
        ld.getbits(4);
    }
    let r = sbr_grid(ld, sbr, 0);
    if r > 0 {
        return r;
    }
    sbr_dtdf(ld, sbr, 0);
    invf_mode(ld, sbr, 0);
    sbr_envelope(ld, sbr, 0);
    sbr_noise(ld, sbr, 0);
    sbr.envelope_noise_dequantisation(0);
    sbr.bs_add_harmonic[0] = [0; 64];
    sbr.bs_add_harmonic_flag[0] = ld.get1bit();
    if sbr.bs_add_harmonic_flag[0] != 0 {
        sinusoidal_coding(ld, sbr, 0);
    }
    extension_tail(ld, sbr, true)
}

/// 표 6
fn sbr_channel_pair_element(ld: &mut BitFile<'_>, sbr: &mut Sbr) -> u8 {
    if ld.get1bit() != 0 {
        ld.getbits(4);
        ld.getbits(4);
    }
    sbr.bs_coupling = ld.get1bit();
    if sbr.bs_coupling != 0 {
        let r = sbr_grid(ld, sbr, 0);
        if r > 0 {
            return r;
        }
        sbr.bs_frame_class[1] = sbr.bs_frame_class[0];
        sbr.l_e[1] = sbr.l_e[0];
        sbr.l_q[1] = sbr.l_q[0];
        sbr.bs_pointer[1] = sbr.bs_pointer[0];
        for n in 0..=usize::from(sbr.l_e[0]) {
            sbr.t_e[1][n] = sbr.t_e[0][n];
            sbr.f[1][n] = sbr.f[0][n];
        }
        for n in 0..=usize::from(sbr.l_q[0]) {
            sbr.t_q[1][n] = sbr.t_q[0][n];
        }
        sbr_dtdf(ld, sbr, 0);
        sbr_dtdf(ld, sbr, 1);
        invf_mode(ld, sbr, 0);
        for n in 0..usize::from(sbr.n_q) {
            sbr.bs_invf_mode[1][n] = sbr.bs_invf_mode[0][n];
        }
        sbr_envelope(ld, sbr, 0);
        sbr_noise(ld, sbr, 0);
        sbr_envelope(ld, sbr, 1);
        sbr_noise(ld, sbr, 1);
        sbr.bs_add_harmonic[0] = [0; 64];
        sbr.bs_add_harmonic[1] = [0; 64];
        sbr.bs_add_harmonic_flag[0] = ld.get1bit();
        if sbr.bs_add_harmonic_flag[0] != 0 {
            sinusoidal_coding(ld, sbr, 0);
        }
        sbr.bs_add_harmonic_flag[1] = ld.get1bit();
        if sbr.bs_add_harmonic_flag[1] != 0 {
            sinusoidal_coding(ld, sbr, 1);
        }
    } else {
        let mut saved_t_e = [0u8; 6];
        let mut saved_t_q = [0u8; 3];
        let saved_l_e = sbr.l_e[0];
        let saved_l_q = sbr.l_q[0];
        let saved_frame_class = sbr.bs_frame_class[0];
        for n in 0..usize::from(saved_l_e) {
            saved_t_e[n] = sbr.t_e[0][n];
        }
        for n in 0..usize::from(saved_l_q) {
            saved_t_q[n] = sbr.t_q[0][n];
        }
        let r = sbr_grid(ld, sbr, 0);
        if r > 0 {
            return r;
        }
        let r = sbr_grid(ld, sbr, 1);
        if r > 0 {
            sbr.bs_frame_class[0] = saved_frame_class;
            sbr.l_e[0] = saved_l_e;
            sbr.l_q[0] = saved_l_q;
            for n in 0..6 {
                sbr.t_e[0][n] = saved_t_e[n];
            }
            for n in 0..3 {
                sbr.t_q[0][n] = saved_t_q[n];
            }
            return r;
        }
        sbr_dtdf(ld, sbr, 0);
        sbr_dtdf(ld, sbr, 1);
        invf_mode(ld, sbr, 0);
        invf_mode(ld, sbr, 1);
        sbr_envelope(ld, sbr, 0);
        sbr_envelope(ld, sbr, 1);
        sbr_noise(ld, sbr, 0);
        sbr_noise(ld, sbr, 1);
        sbr.bs_add_harmonic[0] = [0; 64];
        sbr.bs_add_harmonic[1] = [0; 64];
        sbr.bs_add_harmonic_flag[0] = ld.get1bit();
        if sbr.bs_add_harmonic_flag[0] != 0 {
            sinusoidal_coding(ld, sbr, 0);
        }
        sbr.bs_add_harmonic_flag[1] = ld.get1bit();
        if sbr.bs_add_harmonic_flag[1] != 0 {
            sinusoidal_coding(ld, sbr, 1);
        }
    }
    sbr.envelope_noise_dequantisation(0);
    sbr.envelope_noise_dequantisation(1);
    if sbr.bs_coupling != 0 {
        sbr.unmap_envelope_noise();
    }
    extension_tail(ld, sbr, false)
}

fn sbr_log2(val: u8) -> u8 {
    const T: [u8; 10] = [0, 0, 1, 2, 2, 3, 3, 3, 3, 4];
    if val < 10 { T[usize::from(val)] } else { 0 }
}

/// 표 7
fn sbr_grid(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) -> u8 {
    let saved_l_e = sbr.l_e[ch];
    let saved_l_q = sbr.l_q[ch];
    let saved_frame_class = sbr.bs_frame_class[ch];
    let bs_num_env: u8;
    sbr.bs_frame_class[ch] = ld.getbits(2) as u8;
    match sbr.bs_frame_class[ch] {
        FIXFIX => {
            let i = ld.getbits(2) as u8;
            bs_num_env = (1u32 << i).min(5) as u8;
            let i = ld.get1bit();
            for env in 0..usize::from(bs_num_env) {
                sbr.f[ch][env] = i;
            }
            sbr.abs_bord_lead[ch] = 0;
            sbr.abs_bord_trail[ch] = sbr.num_time_slots;
            sbr.n_rel_lead[ch] = bs_num_env - 1;
            sbr.n_rel_trail[ch] = 0;
        }
        FIXVAR => {
            let bs_abs_bord = (ld.getbits(2) as u8).wrapping_add(sbr.num_time_slots);
            bs_num_env = (ld.getbits(2) as u8) + 1;
            for rel in 0..usize::from(bs_num_env) - 1 {
                sbr.bs_rel_bord[ch][rel] = 2 * (ld.getbits(2) as u8) + 2;
            }
            let j = bs_num_env;
            let i = sbr_log2(j + 1);
            sbr.bs_pointer[ch] = ld.getbits(u32::from(i)) as u8;
            sbr.bs_pointer[ch] = sbr.bs_pointer[ch].min(j);
            for env in 0..usize::from(bs_num_env) {
                sbr.f[ch][usize::from(bs_num_env) - env - 1] = ld.get1bit();
            }
            sbr.abs_bord_lead[ch] = 0;
            sbr.abs_bord_trail[ch] = bs_abs_bord;
            sbr.n_rel_lead[ch] = 0;
            sbr.n_rel_trail[ch] = bs_num_env - 1;
        }
        VARFIX => {
            let bs_abs_bord = ld.getbits(2) as u8;
            bs_num_env = (ld.getbits(2) as u8) + 1;
            for rel in 0..usize::from(bs_num_env) - 1 {
                sbr.bs_rel_bord[ch][rel] = 2 * (ld.getbits(2) as u8) + 2;
            }
            let j = bs_num_env;
            let i = sbr_log2(j + 1);
            sbr.bs_pointer[ch] = ld.getbits(u32::from(i)) as u8;
            sbr.bs_pointer[ch] = sbr.bs_pointer[ch].min(j);
            for env in 0..usize::from(bs_num_env) {
                sbr.f[ch][env] = ld.get1bit();
            }
            sbr.abs_bord_lead[ch] = bs_abs_bord;
            sbr.abs_bord_trail[ch] = sbr.num_time_slots;
            sbr.n_rel_lead[ch] = bs_num_env - 1;
            sbr.n_rel_trail[ch] = 0;
        }
        _ => {
            let bs_abs_bord = ld.getbits(2) as u8;
            let bs_abs_bord_1 = (ld.getbits(2) as u8).wrapping_add(sbr.num_time_slots);
            sbr.bs_num_rel_0[ch] = ld.getbits(2) as u8;
            sbr.bs_num_rel_1[ch] = ld.getbits(2) as u8;
            bs_num_env = (u32::from(sbr.bs_num_rel_0[ch]) + u32::from(sbr.bs_num_rel_1[ch]) + 1).min(5) as u8;
            for rel in 0..usize::from(sbr.bs_num_rel_0[ch]) {
                sbr.bs_rel_bord_0[ch][rel] = 2 * (ld.getbits(2) as u8) + 2;
            }
            for rel in 0..usize::from(sbr.bs_num_rel_1[ch]) {
                sbr.bs_rel_bord_1[ch][rel] = 2 * (ld.getbits(2) as u8) + 2;
            }
            let j = sbr.bs_num_rel_0[ch] + sbr.bs_num_rel_1[ch] + 1;
            let i = sbr_log2(j + 1);
            sbr.bs_pointer[ch] = ld.getbits(u32::from(i)) as u8;
            sbr.bs_pointer[ch] = sbr.bs_pointer[ch].min(j);
            for env in 0..usize::from(bs_num_env) {
                sbr.f[ch][env] = ld.get1bit();
            }
            sbr.abs_bord_lead[ch] = bs_abs_bord;
            sbr.abs_bord_trail[ch] = bs_abs_bord_1;
            sbr.n_rel_lead[ch] = sbr.bs_num_rel_0[ch];
            sbr.n_rel_trail[ch] = sbr.bs_num_rel_1[ch];
        }
    }
    if sbr.bs_frame_class[ch] == VARVAR {
        sbr.l_e[ch] = bs_num_env.min(5);
    } else {
        sbr.l_e[ch] = bs_num_env.min(4);
    }
    if sbr.l_e[ch] == 0 {
        return 1;
    }
    sbr.l_q[ch] = if sbr.l_e[ch] > 1 { 2 } else { 1 };
    let result = sbr.envelope_time_border_vector(ch);
    if result > 0 {
        sbr.bs_frame_class[ch] = saved_frame_class;
        sbr.l_e[ch] = saved_l_e;
        sbr.l_q[ch] = saved_l_q;
        return result;
    }
    sbr.noise_floor_time_border_vector(ch);
    0
}

/// 표 8
fn sbr_dtdf(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) {
    for i in 0..usize::from(sbr.l_e[ch]) {
        sbr.bs_df_env[ch][i] = ld.get1bit();
    }
    for i in 0..usize::from(sbr.l_q[ch]) {
        sbr.bs_df_noise[ch][i] = ld.get1bit();
    }
}

/// 표 9
fn invf_mode(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) {
    for n in 0..usize::from(sbr.n_q) {
        sbr.bs_invf_mode[ch][n] = ld.getbits(2) as u8;
    }
}

fn sbr_extension(ld: &mut BitFile<'_>, sbr: &mut Sbr, bs_extension_id: u8, _num_bits_left: u16) -> u16 {
    if bs_extension_id == 2 {
        if !sbr.ps_alloc {
            sbr.ps.init();
            sbr.ps_alloc = true;
        }
        if sbr.ps_reset_flag != 0 {
            sbr.ps.header_read = 0;
        }
        let mut header = 0u8;
        let ret = sbr.ps.data(ld, &mut header);
        if sbr.ps_used == 0 && header == 1 {
            sbr.ps_used = 1;
        }
        if header == 1 {
            sbr.ps_reset_flag = 0;
        }
        return ret;
    }
    sbr.bs_extension_data = ld.getbits(6) as u8;
    6
}

/// 표 12
fn sinusoidal_coding(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) {
    for n in 0..usize::from(sbr.n_high) {
        sbr.bs_add_harmonic[ch][n] = ld.get1bit();
    }
}

// ---- 허프만 (sbr_huff.c) ----

fn sbr_huff_dec(ld: &mut BitFile<'_>, t: &[[i8; 2]]) -> i16 {
    let mut index: i16 = 0;
    while index >= 0 {
        let bit = usize::from(ld.get1bit());
        index = i16::from(t[index as usize][bit]);
    }
    index + 64
}

/// 표 10
fn sbr_envelope(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) {
    if sbr.l_e[ch] == 1 && sbr.bs_frame_class[ch] == FIXFIX {
        sbr.amp_res[ch] = 0;
    } else {
        sbr.amp_res[ch] = sbr.bs_amp_res;
    }
    let (t_huff, f_huff, delta): (&[[i8; 2]], &[[i8; 2]], u32);
    if sbr.bs_coupling != 0 && ch == 1 {
        delta = 1;
        if sbr.amp_res[ch] != 0 {
            t_huff = &T_HUFFMAN_ENV_BAL_3_0DB;
            f_huff = &F_HUFFMAN_ENV_BAL_3_0DB;
        } else {
            t_huff = &T_HUFFMAN_ENV_BAL_1_5DB;
            f_huff = &F_HUFFMAN_ENV_BAL_1_5DB;
        }
    } else {
        delta = 0;
        if sbr.amp_res[ch] != 0 {
            t_huff = &T_HUFFMAN_ENV_3_0DB;
            f_huff = &F_HUFFMAN_ENV_3_0DB;
        } else {
            t_huff = &T_HUFFMAN_ENV_1_5DB;
            f_huff = &F_HUFFMAN_ENV_1_5DB;
        }
    }
    for env in 0..usize::from(sbr.l_e[ch]) {
        let fl = usize::from(sbr.f[ch][env] & 1);
        if sbr.bs_df_env[ch][env] == 0 {
            let v = if sbr.bs_coupling == 1 && ch == 1 {
                if sbr.amp_res[ch] != 0 { ld.getbits(5) << delta } else { ld.getbits(6) << delta }
            } else if sbr.amp_res[ch] != 0 {
                ld.getbits(6) << delta
            } else {
                ld.getbits(7) << delta
            };
            sbr.e[ch][0][env] = v as u16 as i16;
            for band in 1..usize::from(sbr.n[fl]) {
                sbr.e[ch][band][env] = sbr_huff_dec(ld, f_huff);
            }
        } else {
            for band in 0..usize::from(sbr.n[fl]) {
                sbr.e[ch][band][env] = sbr_huff_dec(ld, t_huff);
            }
        }
    }
    sbr.extract_envelope_data(ch);
}

/// 표 11
fn sbr_noise(ld: &mut BitFile<'_>, sbr: &mut Sbr, ch: usize) {
    let (t_huff, f_huff, delta): (&[[i8; 2]], &[[i8; 2]], u32);
    if sbr.bs_coupling == 1 && ch == 1 {
        delta = 1;
        t_huff = &T_HUFFMAN_NOISE_BAL_3_0DB;
        f_huff = &F_HUFFMAN_ENV_BAL_3_0DB;
    } else {
        delta = 0;
        t_huff = &T_HUFFMAN_NOISE_3_0DB;
        f_huff = &F_HUFFMAN_ENV_3_0DB;
    }
    for noise in 0..usize::from(sbr.l_q[ch]) {
        if sbr.bs_df_noise[ch][noise] == 0 {
            sbr.q[ch][0][noise] = (ld.getbits(5) << delta) as i32;
            for band in 1..usize::from(sbr.n_q) {
                sbr.q[ch][band][noise] = i32::from(sbr_huff_dec(ld, f_huff));
            }
        } else {
            for band in 0..usize::from(sbr.n_q) {
                sbr.q[ch][band][noise] = i32::from(sbr_huff_dec(ld, t_huff));
            }
        }
    }
    sbr.extract_noise_floor_data(ch);
}

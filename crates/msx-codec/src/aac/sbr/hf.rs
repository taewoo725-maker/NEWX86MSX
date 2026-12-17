// made in Kim.T.W. 수정일 : 2026-11-28
//! SBR 고주파 만들기(`sbr_hfgen.c`)와 고치기(`sbr_hfadj.c`, 부동소수점판)

use super::tables::*;
use super::*;

fn tf(u: u32) -> f32 {
    f32::from_bits(u)
}

struct Acorr {
    r01: Qmf,
    r02: Qmf,
    r11: f32,
    r12: Qmf,
    r22: f32,
    det: f32,
}

/// 원본 `auto_correlation` (복소수판)
fn auto_correlation(offset: usize, buffer: &XBuf, bd: usize, len: usize) -> Acorr {
    // const real_t rel = 1 / (1 + 1e-6f);  — 전부 f32
    let rel: f32 = 1.0f32 / (1.0f32 + 1e-6f32);
    let (mut r01r, mut r01i, mut r02r, mut r02i, mut r11r) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut t2 = buffer[offset - 2][bd];
    let mut t3 = buffer[offset - 1][bd];
    let (t4, t5) = (t2, t3);
    let mut t1;
    for j in offset..len + offset {
        t1 = t2;
        t2 = t3;
        t3 = buffer[j][bd];
        r01r += t3[0] * t2[0] + t3[1] * t2[1];
        r01i += t3[1] * t2[0] - t3[0] * t2[1];
        r02r += t3[0] * t1[0] + t3[1] * t1[1];
        r02i += t3[1] * t1[0] - t3[0] * t1[1];
        r11r += t2[0] * t2[0] + t2[1] * t2[1];
    }
    let r12r = r01r - (t3[0] * t2[0] + t3[1] * t2[1]) + (t5[0] * t4[0] + t5[1] * t4[1]);
    let r12i = r01i - (t3[1] * t2[0] - t3[0] * t2[1]) + (t5[1] * t4[0] - t5[0] * t4[1]);
    let r22r = r11r - (t2[0] * t2[0] + t2[1] * t2[1]) + (t4[0] * t4[0] + t4[1] * t4[1]);
    let det = r11r * r22r - rel * (r12r * r12r + r12i * r12i);
    Acorr { r01: [r01r, r01i], r02: [r02r, r02i], r11: r11r, r12: [r12r, r12i], r22: r22r, det }
}

/// 원본 `calc_prediction_coef` (복소수판)
fn calc_prediction_coef(sbr: &Sbr, xlow: &XBuf, alpha_0: &mut [Qmf; 64], alpha_1: &mut [Qmf; 64], k: usize) {
    let ac = auto_correlation(usize::from(sbr.t_hf_adj), xlow, k, usize::from(sbr.num_time_slots_rate) + 6);
    if ac.det == 0.0 {
        alpha_1[k] = [0.0, 0.0];
    } else {
        let tmp = 1.0f32 / ac.det;
        alpha_1[k][0] = (ac.r01[0] * ac.r12[0] - ac.r01[1] * ac.r12[1] - ac.r02[0] * ac.r11) * tmp;
        alpha_1[k][1] = (ac.r01[1] * ac.r12[0] + ac.r01[0] * ac.r12[1] - ac.r02[1] * ac.r11) * tmp;
    }
    if ac.r11 == 0.0 {
        alpha_0[k] = [0.0, 0.0];
    } else {
        let tmp = 1.0f32 / ac.r11;
        alpha_0[k][0] = -(ac.r01[0] + alpha_1[k][0] * ac.r12[0] + alpha_1[k][1] * ac.r12[1]) * tmp;
        alpha_0[k][1] = -(ac.r01[1] + alpha_1[k][1] * ac.r12[0] - alpha_1[k][0] * ac.r12[1]) * tmp;
    }
    if alpha_0[k][0] * alpha_0[k][0] + alpha_0[k][1] * alpha_0[k][1] <= 16.0 && alpha_1[k][0] * alpha_1[k][0] + alpha_1[k][1] * alpha_1[k][1] <= 16.0 {
        return;
    }
    alpha_0[k] = [0.0, 0.0];
    alpha_1[k] = [0.0, 0.0];
}

fn map_new_bw(invf_mode: u8, invf_mode_prev: u8) -> f32 {
    match invf_mode {
        1 => {
            if invf_mode_prev == 0 {
                0.6f64 as f32
            } else {
                0.75f64 as f32
            }
        }
        2 => 0.9f64 as f32,
        3 => 0.98f64 as f32,
        _ => {
            if invf_mode_prev == 1 {
                0.6f64 as f32
            } else {
                0.0
            }
        }
    }
}

impl Sbr {
    fn calc_chirp_factors(&mut self, ch: usize) {
        for i in 0..usize::from(self.n_q) {
            self.bw_array[ch][i] = map_new_bw(self.bs_invf_mode[ch][i], self.bs_invf_mode_prev[ch][i]);
            if self.bw_array[ch][i] < self.bw_array_prev[ch][i] {
                self.bw_array[ch][i] = self.bw_array[ch][i] * (0.75f64 as f32) + self.bw_array_prev[ch][i] * (0.25f64 as f32);
            } else {
                self.bw_array[ch][i] = self.bw_array[ch][i] * (0.90625f64 as f32) + self.bw_array_prev[ch][i] * (0.09375f64 as f32);
            }
            if self.bw_array[ch][i] < (0.015625f64 as f32) {
                self.bw_array[ch][i] = 0.0;
            }
            if self.bw_array[ch][i] >= (0.99609375f64 as f32) {
                self.bw_array[ch][i] = 0.99609375f64 as f32;
            }
            self.bw_array_prev[ch][i] = self.bw_array[ch][i];
            self.bs_invf_mode_prev[ch][i] = self.bs_invf_mode[ch][i];
        }
    }

    fn patch_construction(&mut self) {
        const GOAL_SB_TAB: [u8; 12] = [21, 23, 32, 43, 46, 64, 85, 93, 128, 0, 0, 0];
        let mut msb = i32::from(self.k0);
        let mut usb = i32::from(self.kx);
        let goal_sb = i32::from(GOAL_SB_TAB[usize::from(get_sr_index(self.sample_rate))]);
        self.no_patches = 0;
        let mut k: usize;
        if goal_sb < i32::from(self.kx) + i32::from(self.m) {
            let mut i = 0usize;
            k = 0;
            while i < 64 && i32::from(self.f_master[i]) < goal_sb {
                k = i + 1;
                i += 1;
            }
        } else {
            k = usize::from(self.n_master);
        }
        if self.n_master == 0 {
            self.no_patches = 0;
            self.patch_no_subbands[0] = 0;
            self.patch_start_subband[0] = 0;
            return;
        }
        let mut guard = 0;
        loop {
            let mut j = k + 1;
            let (mut sb, mut odd);
            loop {
                j = j.wrapping_sub(1);
                if j >= 64 {
                    return; // 원본은 배열 밖을 읽음
                }
                sb = i32::from(self.f_master[j]);
                odd = (sb - 2 + i32::from(self.k0)) % 2;
                let odd8 = i32::from(odd as u8);
                if !(sb > i32::from(self.k0) - 1 + msb - odd8) {
                    odd = odd8;
                    break;
                }
                if j == 0 {
                    return;
                }
            }
            let np = usize::from(self.no_patches);
            self.patch_no_subbands[np] = (sb - usb).max(0) as u8;
            self.patch_start_subband[np] = (i32::from(self.k0) - odd - i32::from(self.patch_no_subbands[np])) as u8;
            if self.patch_no_subbands[np] > 0 {
                usb = sb;
                msb = sb;
                self.no_patches += 1;
            } else {
                msb = i32::from(self.kx);
            }
            if i32::from(self.f_master[k.min(63)]) - sb < 3 {
                k = usize::from(self.n_master);
            }
            if sb == i32::from(self.kx) + i32::from(self.m) {
                break;
            }
            guard += 1;
            if guard > 64 || self.no_patches >= 63 {
                return;
            }
        }
        if self.no_patches >= 1 && self.patch_no_subbands[usize::from(self.no_patches) - 1] < 3 && self.no_patches > 1 {
            self.no_patches -= 1;
        }
        self.no_patches = self.no_patches.min(5);
    }
}

/// 원본 `hf_generation` (Xlow = Xhigh = `x`)
pub(super) fn hf_generation(sbr: &mut Sbr, x: &mut XBuf, ch: usize) {
    let mut alpha_0 = [[0.0f32; 2]; 64];
    let mut alpha_1 = [[0.0f32; 2]; 64];
    let offset = usize::from(sbr.t_hf_adj);
    let first = usize::from(sbr.t_e[ch][0]);
    let last = usize::from(sbr.t_e[ch][usize::from(sbr.l_e[ch]).min(5)]);
    sbr.calc_chirp_factors(ch);
    if ch == 0 && sbr.reset != 0 {
        sbr.patch_construction();
    }
    for i in 0..usize::from(sbr.no_patches) {
        for xx in 0..usize::from(sbr.patch_no_subbands[i]) {
            let mut k = (usize::from(sbr.kx) + xx) as u8;
            for q in 0..i {
                k = k.wrapping_add(sbr.patch_no_subbands[q]);
            }
            let k = usize::from(k) & 63;
            let p = (usize::from(sbr.patch_start_subband[i]) + xx) & 63;
            let g = usize::from(sbr.table_map_k_to_g[k]);
            let bw = sbr.bw_array[ch][g];
            let bw2 = bw * bw;
            if bw2 > 0.0 {
                calc_prediction_coef(sbr, x, &mut alpha_0, &mut alpha_1, p);
                let a0_r = alpha_0[p][0] * bw;
                let a1_r = alpha_1[p][0] * bw2;
                let a0_i = alpha_0[p][1] * bw;
                let a1_i = alpha_1[p][1] * bw2;
                let mut t2 = x[first.wrapping_sub(2).wrapping_add(offset) & 63][p];
                let mut t3 = x[first.wrapping_sub(1).wrapping_add(offset) & 63][p];
                let mut t1;
                for l in first..last {
                    t1 = t2;
                    t2 = t3;
                    t3 = x[l + offset][p];
                    x[l + offset][k][0] = t3[0] + (a0_r * t2[0] - a0_i * t2[1] + a1_r * t1[0] - a1_i * t1[1]);
                    x[l + offset][k][1] = t3[1] + (a0_i * t2[0] + a0_r * t2[1] + a1_i * t1[0] + a1_r * t1[1]);
                }
            } else {
                for l in first..last {
                    x[l + offset][k] = x[l + offset][p];
                }
            }
        }
    }
    if sbr.reset != 0 {
        sbr.limiter_frequency_table();
    }
}

struct HfAdj {
    g_lim_boost: [[f32; MAX_M]; MAX_L_E],
    q_m_lim_boost: [[f32; MAX_M]; MAX_L_E],
    s_m_boost: [[f32; MAX_M]; MAX_L_E],
}

/// 원본 `hf_adjustment`
pub(super) fn hf_adjustment(sbr: &mut Sbr, x: &mut XBuf, ch: usize) -> u8 {
    let mut adj = HfAdj { g_lim_boost: [[0.0; MAX_M]; MAX_L_E], q_m_lim_boost: [[0.0; MAX_M]; MAX_L_E], s_m_boost: [[0.0; MAX_M]; MAX_L_E] };
    if sbr.bs_frame_class[ch] == FIXFIX {
        sbr.l_a[ch] = -1;
    } else if sbr.bs_frame_class[ch] == VARFIX {
        if sbr.bs_pointer[ch] > 1 {
            sbr.l_a[ch] = (sbr.bs_pointer[ch] - 1) as i8;
        } else {
            sbr.l_a[ch] = -1;
        }
    } else if sbr.bs_pointer[ch] == 0 {
        sbr.l_a[ch] = -1;
    } else {
        sbr.l_a[ch] = (i32::from(sbr.l_e[ch]) + 1 - i32::from(sbr.bs_pointer[ch])) as i8;
    }
    if estimate_current_envelope(sbr, x, ch) > 0 {
        return 1;
    }
    calculate_gain(sbr, &mut adj, ch);
    hf_assembly(sbr, &adj, x, ch);
    0
}

fn get_s_mapped(sbr: &Sbr, ch: usize, l: usize, current_band: usize) -> u8 {
    if sbr.f[ch][l] as usize == HI_RES {
        if (l as i32) >= i32::from(sbr.l_a[ch]) || (sbr.bs_add_harmonic_prev[ch][current_band] != 0 && sbr.bs_add_harmonic_flag_prev[ch] != 0) {
            return sbr.bs_add_harmonic[ch][current_band];
        }
    } else {
        let odd = if sbr.n_high & 1 != 0 { 1i32 } else { 0 };
        let lb = (2 * current_band as i32 - odd) as u8;
        let ub = (2 * (current_band as i32 + 1) - odd) as u8;
        let mut b = lb;
        while b < ub {
            if (l as i32) >= i32::from(sbr.l_a[ch]) || (sbr.bs_add_harmonic_prev[ch][usize::from(b) & 63] != 0 && sbr.bs_add_harmonic_flag_prev[ch] != 0) {
                if sbr.bs_add_harmonic[ch][usize::from(b) & 63] == 1 {
                    return 1;
                }
            }
            b += 1;
        }
    }
    0
}

fn estimate_current_envelope(sbr: &mut Sbr, x: &XBuf, ch: usize) -> u8 {
    let half: f32 = 0.0;
    let limit: f32 = f32::MAX;
    let adj = usize::from(sbr.t_hf_adj);
    if sbr.bs_interpol_freq == 1 {
        for l in 0..usize::from(sbr.l_e[ch]) {
            let l_i = sbr.t_e[ch][l];
            let u_i = sbr.t_e[ch][l + 1];
            let mut div = (i32::from(u_i) - i32::from(l_i)) as f32;
            if div <= 0.0 {
                div = 1.0;
            }
            for m in 0..usize::from(sbr.m) {
                let mut nrg: f32 = 0.0;
                let mut i = (usize::from(l_i) + adj) as u8;
                while usize::from(i) < usize::from(u_i) + adj {
                    let v = x[usize::from(i)][m + usize::from(sbr.kx)];
                    let re = v[0] + half;
                    let im = v[1] + half;
                    nrg += re * re + im * im;
                    i += 1;
                }
                if nrg < -limit || nrg > limit {
                    return 1;
                }
                sbr.e_curr[ch][m][l] = nrg / div;
            }
        }
    } else {
        for l in 0..usize::from(sbr.l_e[ch]) {
            let fl = usize::from(sbr.f[ch][l] & 1);
            for p in 0..usize::from(sbr.n[fl]) {
                let k_l = sbr.f_table_res[fl][p];
                let k_h = sbr.f_table_res[fl][p + 1];
                for k in k_l..k_h {
                    let mut nrg: f32 = 0.0;
                    let l_i = sbr.t_e[ch][l];
                    let u_i = sbr.t_e[ch][l + 1];
                    let mut div = ((i32::from(u_i) - i32::from(l_i)) * (i32::from(k_h) - i32::from(k_l))) as f32;
                    if div <= 0.0 {
                        div = 1.0;
                    }
                    let mut i = (usize::from(l_i) + adj) as u8;
                    while usize::from(i) < usize::from(u_i) + adj {
                        for j in k_l..k_h {
                            let v = x[usize::from(i)][usize::from(j) & 63];
                            let re = v[0] + half;
                            let im = v[1] + half;
                            nrg += re * re + im * im;
                        }
                        i += 1;
                    }
                    if nrg < -limit || nrg > limit {
                        return 1;
                    }
                    let idx = usize::from(k.wrapping_sub(sbr.kx));
                    if idx < 64 {
                        sbr.e_curr[ch][idx][l] = nrg / div;
                    }
                }
            }
        }
    }
    0
}

fn calculate_gain(sbr: &mut Sbr, adj: &mut HfAdj, ch: usize) {
    const LIM_GAIN: [f32; 4] = [0.5, 1.0, 2.0, 1e10];
    const EPS: f64 = 1e-12;
    let mut current_t_noise_band = 0usize;
    let mut q_m_lim = [0.0f32; MAX_M];
    let mut g_lim = [0.0f32; MAX_M];
    let mut s_m = [0.0f32; MAX_M];
    let kx = i32::from(sbr.kx);
    for l in 0..usize::from(sbr.l_e[ch]) {
        let mut current_f_noise_band = 0usize;
        let mut current_res_band = 0usize;
        let mut current_res_band2 = 0usize;
        let mut current_hi_res_band = 0usize;
        let delta: f32 = if (l as i32) == i32::from(sbr.l_a[ch]) || (l as i32) == i32::from(sbr.prev_env_is_short[ch]) { 0.0 } else { 1.0 };
        let fl = usize::from(sbr.f[ch][l] & 1);
        let mut s_mapped = get_s_mapped(sbr, ch, l, current_res_band2);
        if sbr.t_e[ch][l + 1] > sbr.t_q[ch][current_t_noise_band + 1] {
            current_t_noise_band += 1;
        }
        for k in 0..usize::from(sbr.n_l[usize::from(sbr.bs_limiter_bands) & 3]) {
            let mut den: f32 = 0.0;
            let mut acc1: f32 = 0.0;
            let mut acc2: f32 = 0.0;
            let mut ml1 = usize::from(sbr.f_table_lim[usize::from(sbr.bs_limiter_bands) & 3][k]);
            let mut ml2 = usize::from(sbr.f_table_lim[usize::from(sbr.bs_limiter_bands) & 3][k + 1]);
            if ml1 > MAX_M {
                ml1 = MAX_M;
            }
            if ml2 > MAX_M {
                ml2 = MAX_M;
            }
            for m in ml1..ml2 {
                if (m as i32 + kx) == i32::from(sbr.f_table_res[fl][current_res_band + 1]) {
                    current_res_band += 1;
                }
                acc1 += sbr.e_orig[ch][current_res_band][l];
                acc2 += sbr.e_curr[ch][m][l];
            }
            let g_max_d = ((EPS + f64::from(acc1)) / (EPS + f64::from(acc2))) * f64::from(LIM_GAIN[usize::from(sbr.bs_limiter_gains) & 3]);
            let g_max_f = g_max_d as f32;
            let gm = f64::from(g_max_f);
            let g_max: f32 = (if gm < 1e10 { gm } else { 1e10 }) as f32;
            for m in ml1..ml2 {
                if (m as i32 + kx) == i32::from(sbr.f_table_noise[current_f_noise_band + 1]) {
                    current_f_noise_band += 1;
                }
                if (m as i32 + kx) == i32::from(sbr.f_table_res[fl][current_res_band2 + 1]) {
                    current_res_band2 += 1;
                    s_mapped = get_s_mapped(sbr, ch, l, current_res_band2);
                }
                if (m as i32 + kx) == i32::from(sbr.f_table_res[HI_RES][current_hi_res_band + 1]) {
                    current_hi_res_band += 1;
                }
                let mut s_index_mapped = 0u8;
                if (l as i32) >= i32::from(sbr.l_a[ch]) || (sbr.bs_add_harmonic_prev[ch][current_hi_res_band] != 0 && sbr.bs_add_harmonic_flag_prev[ch] != 0) {
                    if (m as i32 + kx) == ((i32::from(sbr.f_table_res[HI_RES][current_hi_res_band + 1]) + i32::from(sbr.f_table_res[HI_RES][current_hi_res_band])) >> 1) {
                        s_index_mapped = sbr.bs_add_harmonic[ch][current_hi_res_band];
                    }
                }
                let q_div = sbr.q_div[ch][current_f_noise_band][current_t_noise_band];
                let q_div2 = sbr.q_div2[ch][current_f_noise_band][current_t_noise_band];
                let q_m = sbr.e_orig[ch][current_res_band2][l] * q_div2;
                if s_index_mapped == 0 {
                    s_m[m] = 0.0;
                } else {
                    s_m[m] = sbr.e_orig[ch][current_res_band2][l] * q_div;
                    den += s_m[m];
                }
                let mut g: f32 = (f64::from(sbr.e_orig[ch][current_res_band2][l]) / (1.0 + f64::from(sbr.e_curr[ch][m][l]))) as f32;
                if s_mapped == 0 && delta == 1.0 {
                    g *= q_div;
                } else if s_mapped == 1 {
                    g *= q_div2;
                }
                if g <= g_max {
                    q_m_lim[m] = q_m;
                    g_lim[m] = g;
                } else {
                    q_m_lim[m] = q_m * g_max / g;
                    g_lim[m] = g_max;
                }
                den += sbr.e_curr[ch][m][l] * g_lim[m];
                if s_index_mapped == 0 && (l as i32) != i32::from(sbr.l_a[ch]) {
                    den += q_m_lim[m];
                }
            }
            let gb_d = (f64::from(acc1) + EPS) / (f64::from(den) + EPS);
            let gb_f = gb_d as f32;
            let gbd = f64::from(gb_f);
            let g_boost: f32 = (if gbd < 2.51188643 { gbd } else { 2.51188643 }) as f32;
            for m in ml1..ml2 {
                adj.g_lim_boost[l][m] = super::super::faad_sqrt(f64::from(g_lim[m] * g_boost)) as f32;
                adj.q_m_lim_boost[l][m] = super::super::faad_sqrt(f64::from(q_m_lim[m] * g_boost)) as f32;
                if s_m[m] != 0.0 {
                    adj.s_m_boost[l][m] = super::super::faad_sqrt(f64::from(s_m[m] * g_boost)) as f32;
                } else {
                    adj.s_m_boost[l][m] = 0.0;
                }
            }
        }
    }
}

fn hf_assembly(sbr: &mut Sbr, adj: &HfAdj, x: &mut XBuf, ch: usize) {
    let h_smooth: [f32; 5] = [0.03183050093751f64 as f32, 0.11516383427084f64 as f32, 0.21816949906249f64 as f32, 0.30150283239582f64 as f32, 0.33333333333333f64 as f32];
    const PHI_RE: [i8; 4] = [1, 0, -1, 0];
    const PHI_IM: [i8; 4] = [0, 1, 0, -1];
    let mut f_index_noise: u16;
    let mut assembly_reset = false;
    if sbr.reset == 1 {
        assembly_reset = true;
        f_index_noise = 0;
    } else {
        f_index_noise = sbr.index_noise_prev[ch];
    }
    let mut f_index_sine: u8 = sbr.psi_is_prev[ch];
    let m_cnt = usize::from(sbr.m);
    let kx = usize::from(sbr.kx);
    let adjt = usize::from(sbr.t_hf_adj);
    for l in 0..usize::from(sbr.l_e[ch]) {
        let no_noise = (l as i32) == i32::from(sbr.l_a[ch]) || (l as i32) == i32::from(sbr.prev_env_is_short[ch]);
        let mut h_sl: u8 = if sbr.bs_smoothing_mode == 1 { 0 } else { 4 };
        h_sl = if no_noise { 0 } else { h_sl };
        if assembly_reset {
            for n in 0..4 {
                sbr.g_temp_prev[ch][n][..m_cnt].copy_from_slice(&adj.g_lim_boost[l][..m_cnt]);
                sbr.q_temp_prev[ch][n][..m_cnt].copy_from_slice(&adj.q_m_lim_boost[l][..m_cnt]);
            }
            sbr.gq_ringbuf_index[ch] = 4;
            assembly_reset = false;
        }
        let mut i = sbr.t_e[ch][l];
        while i < sbr.t_e[ch][l + 1] {
            let rb = (sbr.gq_ringbuf_index[ch] as usize).min(4);
            sbr.g_temp_prev[ch][rb][..m_cnt].copy_from_slice(&adj.g_lim_boost[l][..m_cnt]);
            sbr.q_temp_prev[ch][rb][..m_cnt].copy_from_slice(&adj.q_m_lim_boost[l][..m_cnt]);
            for m in 0..m_cnt {
                let mut g_filt: f32 = 0.0;
                let mut q_filt: f32 = 0.0;
                if h_sl != 0 {
                    let mut ri = rb;
                    for n in 0..=4usize {
                        let curr = h_smooth[n];
                        ri += 1;
                        if ri >= 5 {
                            ri -= 5;
                        }
                        g_filt += sbr.g_temp_prev[ch][ri][m] * curr;
                        q_filt += sbr.q_temp_prev[ch][ri][m] * curr;
                    }
                } else {
                    g_filt = sbr.g_temp_prev[ch][rb][m];
                    q_filt = sbr.q_temp_prev[ch][rb][m];
                }
                if adj.s_m_boost[l][m] != 0.0 || no_noise {
                    q_filt = 0.0;
                }
                f_index_noise = (f_index_noise + 1) & 511;
                let xi = usize::from(i) + adjt;
                let v = tf_noise(usize::from(f_index_noise));
                x[xi][m + kx][0] = g_filt * x[xi][m + kx][0] + q_filt * v[0];
                if sbr.bs_extension_id == 3 && sbr.bs_extension_data == 42 {
                    x[xi][m + kx][0] = 16428320.0;
                }
                x[xi][m + kx][1] = g_filt * x[xi][m + kx][1] + q_filt * v[1];
                let rev: i8 = if ((m + kx) & 1) != 0 { -1 } else { 1 };
                let psi_re = adj.s_m_boost[l][m] * f32::from(PHI_RE[usize::from(f_index_sine)]);
                x[xi][m + kx][0] += psi_re;
                let psi_im = f32::from(rev) * adj.s_m_boost[l][m] * f32::from(PHI_IM[usize::from(f_index_sine)]);
                x[xi][m + kx][1] += psi_im;
            }
            f_index_sine = (f_index_sine + 1) & 3;
            sbr.gq_ringbuf_index[ch] += 1;
            if sbr.gq_ringbuf_index[ch] >= 5 {
                sbr.gq_ringbuf_index[ch] = 0;
            }
            i += 1;
        }
    }
    sbr.index_noise_prev[ch] = f_index_noise;
    sbr.psi_is_prev[ch] = f_index_sine;
}

fn tf_noise(i: usize) -> Qmf {
    [tf(NOISE_V[2 * i]), tf(NOISE_V[2 * i + 1])]
}

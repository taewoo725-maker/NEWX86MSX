// made in Kim.T.W. 수정일 : 2026-11-28
//! SBR 주파수 대역 표(`sbr_fbt.c`)·시간/주파수 격자(`sbr_tf_grid.c`)·엔벨로프/잡음 바닥 해석(`sbr_e_nf.c`)

use super::tables::*;
use super::*;

fn tf(u: u32) -> f32 {
    f32::from_bits(u)
}

/// 원본 `qmf_start_channel` (k0)
pub(super) fn qmf_start_channel(bs_start_freq: u8, bs_samplerate_mode: u8, sample_rate: u32) -> u8 {
    const START_MIN: [u8; 12] = [7, 7, 10, 11, 12, 16, 16, 17, 24, 32, 35, 48];
    const OFFSET_INDEX: [u8; 12] = [5, 5, 4, 4, 4, 3, 2, 1, 0, 6, 6, 6];
    const OFFSET: [[i8; 16]; 7] = [
        [-8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7],
        [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13],
        [-5, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
        [-6, -4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
        [-4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20],
        [-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24],
        [0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24, 28, 33],
    ];
    let sri = usize::from(get_sr_index(sample_rate));
    let start_min = i32::from(START_MIN[sri]);
    let oi = usize::from(OFFSET_INDEX[sri]);
    let f = usize::from(bs_start_freq & 15);
    if bs_samplerate_mode != 0 { (start_min + i32::from(OFFSET[oi][f])) as u8 } else { (start_min + i32::from(OFFSET[6][f])) as u8 }
}

/// 원본 `qmf_stop_channel` (k2)
pub(super) fn qmf_stop_channel(bs_stop_freq: u8, sample_rate: u32, k0: u8) -> u8 {
    if bs_stop_freq == 15 {
        return (i32::from(k0) * 3).min(64) as u8;
    } else if bs_stop_freq == 14 {
        return (i32::from(k0) * 2).min(64) as u8;
    }
    const STOP_MIN: [u8; 12] = [13, 15, 20, 21, 23, 32, 32, 35, 48, 64, 70, 96];
    const OFFSET: [[i8; 14]; 12] = [
        [0, 2, 4, 6, 8, 11, 14, 18, 22, 26, 31, 37, 44, 51],
        [0, 2, 4, 6, 8, 11, 14, 18, 22, 26, 31, 36, 42, 49],
        [0, 2, 4, 6, 8, 11, 14, 17, 21, 25, 29, 34, 39, 44],
        [0, 2, 4, 6, 8, 11, 14, 17, 20, 24, 28, 33, 38, 43],
        [0, 2, 4, 6, 8, 11, 14, 17, 20, 24, 28, 32, 36, 41],
        [0, 2, 4, 6, 8, 10, 12, 14, 17, 20, 23, 26, 29, 32],
        [0, 2, 4, 6, 8, 10, 12, 14, 17, 20, 23, 26, 29, 32],
        [0, 1, 3, 5, 7, 9, 11, 13, 15, 17, 20, 23, 26, 29],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [0, -1, -2, -3, -4, -5, -6, -6, -6, -6, -6, -6, -6, -6],
        [0, -3, -6, -9, -12, -15, -18, -20, -22, -24, -26, -28, -30, -32],
    ];
    let sri = usize::from(get_sr_index(sample_rate));
    (i32::from(STOP_MIN[sri]) + i32::from(OFFSET[sri][usize::from(bs_stop_freq.min(13))])).min(64) as u8
}

/// 원본 `find_bands` (부동소수점판)
fn find_bands(warp: bool, bands: u8, a0: u8, a1: u8) -> i32 {
    let mut div = faad_log(2.0) as f32;
    if warp {
        div *= 1.3f64 as f32;
    }
    (f64::from(bands) * faad_log(f64::from(f32::from(a1) / f32::from(a0))) / f64::from(div) + 0.5) as i32
}

fn find_initial_power(bands: u8, a0: u8, a1: u8) -> f32 {
    faad_pow(f64::from(f32::from(a1) / f32::from(a0)), 1.0 / f64::from(f32::from(bands))) as f32
}

impl Sbr {
    /// `bs_freq_scale == 0` 용 마스터 주파수 표 (원본 `master_frequency_table_fs0`)
    pub(super) fn master_frequency_table_fs0(&mut self, k0: u8, k2: u8, bs_alter_scale: u8) -> u8 {
        if k2 <= k0 {
            self.n_master = 0;
            return 1;
        }
        let dk: i32 = if bs_alter_scale != 0 { 2 } else { 1 };
        let mut nr_bands: i32 = if bs_alter_scale != 0 { ((i32::from(k2) - i32::from(k0) + 2) >> 2) << 1 } else { ((i32::from(k2) - i32::from(k0)) >> 1) << 1 };
        nr_bands = nr_bands.min(63);
        if nr_bands <= 0 {
            return 1;
        }
        let k2_achieved = i32::from(k0) + nr_bands * dk;
        let mut k2_diff = i32::from(k2) - k2_achieved;
        let mut v_dk = [0i32; 64];
        for k in 0..nr_bands as usize {
            v_dk[k] = dk;
        }
        if k2_diff != 0 {
            let incr: i32 = if k2_diff > 0 { -1 } else { 1 };
            let mut k: u8 = if k2_diff > 0 { (nr_bands - 1) as u8 } else { 0 };
            while k2_diff != 0 {
                if usize::from(k) >= 64 {
                    return 1; // 원본은 배열 밖을 씀
                }
                v_dk[usize::from(k)] -= incr;
                k = (i32::from(k) + incr) as u8;
                k2_diff += incr;
            }
        }
        self.f_master[0] = k0;
        for k in 1..=nr_bands as usize {
            self.f_master[k.min(63)] = (i32::from(self.f_master[k - 1]) + v_dk[k - 1]) as u8;
        }
        self.n_master = nr_bands as u8;
        self.n_master = self.n_master.min(64);
        0
    }

    /// `bs_freq_scale > 0` 용 마스터 주파수 표 (원본 `master_frequency_table`)
    pub(super) fn master_frequency_table(&mut self, k0: u8, k2: u8, bs_freq_scale: u8) -> u8 {
        const TEMP1: [u8; 3] = [6, 5, 4];
        if k2 <= k0 {
            self.n_master = 0;
            return 1;
        }
        let bands = TEMP1[usize::from(bs_freq_scale.wrapping_sub(1).min(2))];
        let two_regions;
        let k1: u8;
        if f64::from(f32::from(k2) / f32::from(k0)) > 2.2449 {
            two_regions = true;
            k1 = k0.wrapping_shl(1);
        } else {
            two_regions = false;
            k1 = k2;
        }
        let mut nr_band0 = (2 * find_bands(false, bands, k0, k1)) as u8;
        nr_band0 = nr_band0.min(63);
        if nr_band0 == 0 {
            return 1;
        }
        let mut q = find_initial_power(nr_band0, k0, k1);
        let mut qk = f32::from(k0);
        let mut a1 = (f64::from(qk) + 0.5) as i32;
        let mut v_dk0 = [0i32; 64];
        let mut vk0 = [0i32; 64];
        for k in 0..=usize::from(nr_band0) {
            let a0 = a1;
            qk *= q;
            a1 = (f64::from(qk) + 0.5) as i32;
            v_dk0[k] = a1 - a0;
        }
        v_dk0[..usize::from(nr_band0)].sort_unstable();
        vk0[0] = i32::from(k0);
        for k in 1..=usize::from(nr_band0) {
            vk0[k] = vk0[k - 1] + v_dk0[k - 1];
            if v_dk0[k - 1] == 0 {
                return 1;
            }
        }
        if !two_regions {
            for k in 0..=usize::from(nr_band0) {
                self.f_master[k.min(63)] = vk0[k] as u8;
            }
            self.n_master = nr_band0;
            self.n_master = self.n_master.min(64);
            return 0;
        }
        let mut nr_band1 = (2 * find_bands(true, bands, k1, k2)) as u8;
        nr_band1 = nr_band1.min(63);
        q = find_initial_power(nr_band1, k1, k2);
        qk = f32::from(k1);
        a1 = (f64::from(qk) + 0.5) as i32;
        let mut v_dk1 = [0i32; 64];
        let mut vk1 = [0i32; 64];
        for k in 0..usize::from(nr_band1) {
            let a0 = a1;
            qk *= q;
            a1 = (f64::from(qk) + 0.5) as i32;
            v_dk1[k] = a1 - a0;
        }
        if v_dk1[0] < v_dk0[usize::from(nr_band0) - 1] {
            v_dk1[..usize::from(nr_band1) + 1].sort_unstable();
            let change = v_dk0[usize::from(nr_band0) - 1] - v_dk1[0];
            v_dk1[0] = v_dk0[usize::from(nr_band0) - 1];
            if nr_band1 >= 1 {
                v_dk1[usize::from(nr_band1) - 1] -= change;
            }
        }
        v_dk1[..usize::from(nr_band1)].sort_unstable();
        vk1[0] = i32::from(k1);
        for k in 1..=usize::from(nr_band1) {
            vk1[k] = vk1[k - 1] + v_dk1[k - 1];
            if v_dk1[k - 1] == 0 {
                return 1;
            }
        }
        self.n_master = nr_band0.wrapping_add(nr_band1);
        self.n_master = self.n_master.min(64);
        for k in 0..=usize::from(nr_band0) {
            self.f_master[k.min(63)] = vk0[k] as u8;
        }
        for k in usize::from(nr_band0) + 1..=usize::from(self.n_master) {
            let v = vk1[k - usize::from(nr_band0)] as u8;
            if k < 64 {
                self.f_master[k] = v;
            }
        }
        0
    }

    /// 원본 `derived_frequency_table`
    pub(super) fn derived_frequency_table(&mut self, bs_xover_band: u8, k2: u8) -> u8 {
        if self.n_master <= bs_xover_band {
            return 1;
        }
        self.n_high = self.n_master - bs_xover_band;
        self.n_low = (self.n_high >> 1) + (self.n_high - ((self.n_high >> 1) << 1));
        self.n[0] = self.n_low;
        self.n[1] = self.n_high;
        for k in 0..=usize::from(self.n_high) {
            self.f_table_res[HI_RES][k] = self.f_master.get(k + usize::from(bs_xover_band)).copied().unwrap_or(0);
        }
        self.m = self.f_table_res[HI_RES][usize::from(self.n_high)].wrapping_sub(self.f_table_res[HI_RES][0]);
        if usize::from(self.m) > MAX_M {
            return 1;
        }
        self.kx = self.f_table_res[HI_RES][0];
        if self.kx > 32 {
            return 1;
        }
        if u32::from(self.kx) + u32::from(self.m) > 64 {
            return 1;
        }
        let minus: u32 = u32::from(self.n_high & 1);
        let mut i: u8 = 0;
        for k in 0..=usize::from(self.n_low) {
            if k != 0 {
                i = (2 * k as u32).wrapping_sub(minus) as u8;
            }
            self.f_table_res[LO_RES][k] = self.f_table_res[HI_RES][usize::from(i) & 63];
        }
        self.n_q = 0;
        if self.bs_noise_bands == 0 {
            self.n_q = 1;
        } else {
            self.n_q = find_bands(false, self.bs_noise_bands, self.kx, k2).max(1) as u8;
            self.n_q = self.n_q.min(5);
        }
        i = 0;
        for k in 0..=usize::from(self.n_q) {
            if k != 0 {
                let d = i32::from(self.n_low) - i32::from(i);
                i = (i32::from(i) + d / (i32::from(self.n_q) + 1 - k as i32)) as u8;
            }
            self.f_table_noise[k] = self.f_table_res[LO_RES][usize::from(i) & 63];
        }
        for k in 0..64usize {
            for g in 0..usize::from(self.n_q) {
                if usize::from(self.f_table_noise[g]) <= k && k < usize::from(self.f_table_noise[g + 1]) {
                    self.table_map_k_to_g[k] = g as u8;
                    break;
                }
            }
        }
        0
    }

    /// 원본 `limiter_frequency_table`: 한계 대역 4 종류를 모두 계산
    pub(super) fn limiter_frequency_table(&mut self) {
        let compare: [f32; 3] = [1.327152f64 as f32, 1.185093f64 as f32, 1.119872f64 as f32];
        let nl = usize::from(self.n_low);
        self.f_table_lim[0][0] = self.f_table_res[LO_RES][0].wrapping_sub(self.kx);
        self.f_table_lim[0][1] = self.f_table_res[LO_RES][nl].wrapping_sub(self.kx);
        self.n_l[0] = 1;
        for s in 1..4usize {
            let mut lim_table = [0u8; 100];
            let mut patch_borders = [0u8; 64];
            patch_borders[0] = self.kx;
            for k in 1..=usize::from(self.no_patches) {
                patch_borders[k] = patch_borders[k - 1].wrapping_add(self.patch_no_subbands[k - 1]);
            }
            for k in 0..=nl {
                lim_table[k] = self.f_table_res[LO_RES][k];
            }
            for k in 1..usize::from(self.no_patches) {
                lim_table[k + nl] = patch_borders[k];
            }
            let cnt = usize::from(self.no_patches) + nl;
            lim_table[..cnt].sort_unstable();
            let mut k: i32 = 1;
            let mut nr_lim: i32 = i32::from((i32::from(self.no_patches) + nl as i32 - 1) as i8);
            if nr_lim < 0 {
                return;
            }
            let last_lo = self.f_table_res[LO_RES][nl];
            loop {
                if k <= nr_lim {
                    let ku = k as usize;
                    let n_octaves: f32 = if lim_table[ku - 1] != 0 { f32::from(lim_table[ku]) / f32::from(lim_table[ku - 1]) } else { 0.0 };
                    if n_octaves < compare[s - 1] {
                        if lim_table[ku] != lim_table[ku - 1] {
                            let mut found = false;
                            for i in 0..=usize::from(self.no_patches) {
                                if lim_table[ku] == patch_borders[i] {
                                    found = true;
                                }
                            }
                            if found {
                                let mut found2 = false;
                                for i in 0..=usize::from(self.no_patches) {
                                    if lim_table[ku - 1] == patch_borders[i] {
                                        found2 = true;
                                    }
                                }
                                if found2 {
                                    k += 1;
                                    continue;
                                } else {
                                    lim_table[ku - 1] = last_lo;
                                    lim_table[..cnt].sort_unstable();
                                    nr_lim -= 1;
                                    continue;
                                }
                            }
                        }
                        lim_table[ku] = last_lo;
                        let c2 = (nr_lim.max(0) as usize).min(100);
                        lim_table[..c2].sort_unstable();
                        nr_lim -= 1;
                        continue;
                    } else {
                        k += 1;
                        continue;
                    }
                }
                break;
            }
            self.n_l[s] = nr_lim as u8;
            for k in 0..=nr_lim.max(0) as usize {
                self.f_table_lim[s][k] = lim_table[k].wrapping_sub(self.kx);
            }
        }
    }

    /// 원본 `envelope_time_border_vector`: 오류면 1
    pub(super) fn envelope_time_border_vector(&mut self, ch: usize) -> u8 {
        let rate = i32::from(self.rate);
        let trail = self.abs_bord_trail[ch];
        let mut t_e_temp = [0u8; 6];
        let le = usize::from(self.l_e[ch]);
        t_e_temp[0] = (rate * i32::from(self.abs_bord_lead[ch])) as u8;
        t_e_temp[le] = (rate * i32::from(trail)) as u8;
        match self.bs_frame_class[ch] {
            FIXFIX => match le {
                4 => {
                    let temp = i32::from(self.num_time_slots / 4);
                    t_e_temp[3] = (rate * 3 * temp) as u8;
                    t_e_temp[2] = (rate * 2 * temp) as u8;
                    t_e_temp[1] = (rate * temp) as u8;
                }
                2 => t_e_temp[1] = (rate * i32::from(self.num_time_slots / 2)) as u8,
                _ => {}
            },
            FIXVAR => {
                if le > 1 {
                    let mut i = le as i32;
                    let mut border = self.abs_bord_trail[ch];
                    for l in 0..le - 1 {
                        if border < self.bs_rel_bord[ch][l] {
                            return 1;
                        }
                        border -= self.bs_rel_bord[ch][l];
                        i -= 1;
                        t_e_temp[i as usize] = (rate * i32::from(border)) as u8;
                    }
                }
            }
            VARFIX => {
                if le > 1 {
                    let mut i = 1usize;
                    let mut border = self.abs_bord_lead[ch];
                    for l in 0..le - 1 {
                        border = border.wrapping_add(self.bs_rel_bord[ch][l]);
                        if border > trail {
                            return 1;
                        }
                        t_e_temp[i] = (rate * i32::from(border)) as u8;
                        i += 1;
                    }
                }
            }
            _ => {
                if self.bs_num_rel_0[ch] != 0 {
                    let mut i = 1usize;
                    let mut border = self.abs_bord_lead[ch];
                    for l in 0..usize::from(self.bs_num_rel_0[ch]) {
                        border = border.wrapping_add(self.bs_rel_bord_0[ch][l]);
                        if border > trail {
                            return 1;
                        }
                        if i >= 6 {
                            return 1;
                        }
                        t_e_temp[i] = (rate * i32::from(border)) as u8;
                        i += 1;
                    }
                }
                if self.bs_num_rel_1[ch] != 0 {
                    let mut i = le as i32;
                    let mut border = self.abs_bord_trail[ch];
                    for l in 0..usize::from(self.bs_num_rel_1[ch]) {
                        if border < self.bs_rel_bord_1[ch][l] {
                            return 1;
                        }
                        border -= self.bs_rel_bord_1[ch][l];
                        i -= 1;
                        if i < 0 {
                            return 1;
                        }
                        t_e_temp[i as usize] = (rate * i32::from(border)) as u8;
                    }
                }
            }
        }
        for l in 0..6 {
            self.t_e[ch][l] = t_e_temp[l];
        }
        0
    }

    fn middle_border(&self, ch: usize) -> u8 {
        let le = i32::from(self.l_e[ch]);
        let ptr = i32::from(self.bs_pointer[ch]);
        let retval: i32 = match self.bs_frame_class[ch] {
            FIXFIX => le / 2,
            VARFIX => {
                if ptr == 0 {
                    1
                } else if ptr == 1 {
                    le - 1
                } else {
                    ptr - 1
                }
            }
            _ => {
                if ptr > 1 {
                    le + 1 - ptr
                } else {
                    le - 1
                }
            }
        };
        let r = i32::from(retval as i8);
        if r > 0 { r as u8 } else { 0 }
    }

    /// 원본 `noise_floor_time_border_vector`
    pub(super) fn noise_floor_time_border_vector(&mut self, ch: usize) {
        self.t_q[ch][0] = self.t_e[ch][0];
        if self.l_e[ch] == 1 {
            self.t_q[ch][1] = self.t_e[ch][1];
            self.t_q[ch][2] = 0;
        } else {
            let index = usize::from(self.middle_border(ch));
            self.t_q[ch][1] = self.t_e[ch][index.min(5)];
            self.t_q[ch][2] = self.t_e[ch][usize::from(self.l_e[ch]).min(5)];
        }
    }

    /// 원본 `extract_envelope_data`
    pub(super) fn extract_envelope_data(&mut self, ch: usize) {
        for l in 0..usize::from(self.l_e[ch]) {
            let fl = usize::from(self.f[ch][l] & 1);
            if self.bs_df_env[ch][l] == 0 {
                for k in 1..usize::from(self.n[fl]) {
                    self.e[ch][k][l] = self.e[ch][k - 1][l].wrapping_add(self.e[ch][k][l]);
                    if self.e[ch][k][l] < 0 {
                        self.e[ch][k][l] = 0;
                    }
                }
            } else {
                let g = if l == 0 { self.f_prev[ch] } else { self.f[ch][l - 1] };
                if self.f[ch][l] == g {
                    for k in 0..usize::from(self.n[fl]) {
                        let e_prev = if l == 0 { self.e_prev[ch][k] } else { self.e[ch][k][l - 1] };
                        self.e[ch][k][l] = e_prev.wrapping_add(self.e[ch][k][l]);
                    }
                } else if g == 1 && self.f[ch][l] == 0 {
                    for k in 0..usize::from(self.n[fl]) {
                        for i in 0..usize::from(self.n_high) {
                            if self.f_table_res[HI_RES][i] == self.f_table_res[LO_RES][k] {
                                let e_prev = if l == 0 { self.e_prev[ch][i] } else { self.e[ch][i][l - 1] };
                                self.e[ch][k][l] = e_prev.wrapping_add(self.e[ch][k][l]);
                            }
                        }
                    }
                } else if g == 0 && self.f[ch][l] == 1 {
                    for k in 0..usize::from(self.n[fl]) {
                        for i in 0..usize::from(self.n_low) {
                            if self.f_table_res[LO_RES][i] <= self.f_table_res[HI_RES][k] && self.f_table_res[HI_RES][k] < self.f_table_res[LO_RES][i + 1] {
                                let e_prev = if l == 0 { self.e_prev[ch][i] } else { self.e[ch][i][l - 1] };
                                self.e[ch][k][l] = e_prev.wrapping_add(self.e[ch][k][l]);
                            }
                        }
                    }
                }
            }
        }
    }

    /// 원본 `extract_noise_floor_data`
    pub(super) fn extract_noise_floor_data(&mut self, ch: usize) {
        for l in 0..usize::from(self.l_q[ch]) {
            if self.bs_df_noise[ch][l] == 0 {
                for k in 1..usize::from(self.n_q) {
                    self.q[ch][k][l] = self.q[ch][k][l].wrapping_add(self.q[ch][k - 1][l]);
                }
            } else if l == 0 {
                for k in 0..usize::from(self.n_q) {
                    self.q[ch][k][l] = self.q_prev[ch][k].wrapping_add(self.q[ch][k][0]);
                }
            } else {
                for k in 0..usize::from(self.n_q) {
                    self.q[ch][k][l] = self.q[ch][k][l - 1].wrapping_add(self.q[ch][k][l]);
                }
            }
        }
    }

    fn calc_q_div(&self, ch: usize, m: usize, l: usize) -> f32 {
        if self.bs_coupling != 0 {
            let (q0, q1) = (self.q[0][m][l], self.q[1][m][l]);
            if !(0..=30).contains(&q0) || !(0..=24).contains(&q1) {
                0.0
            } else if ch == 0 {
                tf(Q_DIV_TAB_LEFT[q0 as usize * 13 + (q1 >> 1) as usize])
            } else {
                tf(Q_DIV_TAB_RIGHT[q0 as usize * 13 + (q1 >> 1) as usize])
            }
        } else {
            let q = self.q[ch][m][l];
            if !(0..=30).contains(&q) { 0.0 } else { tf(Q_DIV_TAB[q as usize]) }
        }
    }

    fn calc_q_div2(&self, ch: usize, m: usize, l: usize) -> f32 {
        if self.bs_coupling != 0 {
            let (q0, q1) = (self.q[0][m][l], self.q[1][m][l]);
            if !(0..=30).contains(&q0) || !(0..=24).contains(&q1) {
                0.0
            } else if ch == 0 {
                tf(Q_DIV2_TAB_LEFT[q0 as usize * 13 + (q1 >> 1) as usize])
            } else {
                tf(Q_DIV2_TAB_RIGHT[q0 as usize * 13 + (q1 >> 1) as usize])
            }
        } else {
            let q = self.q[ch][m][l];
            if !(0..=30).contains(&q) { 0.0 } else { tf(Q_DIV2_TAB[q as usize]) }
        }
    }

    /// 원본 `envelope_noise_dequantisation`
    pub(super) fn envelope_noise_dequantisation(&mut self, ch: usize) {
        if self.bs_coupling != 0 {
            return;
        }
        let amp: i32 = if self.amp_res[ch] != 0 { 0 } else { 1 };
        for l in 0..usize::from(self.l_e[ch]) {
            let fl = usize::from(self.f[ch][l] & 1);
            for k in 0..usize::from(self.n[fl]) {
                let exp = i32::from(self.e[ch][k][l]) >> amp;
                if !(0..64).contains(&exp) {
                    self.e_orig[ch][k][l] = 0.0;
                } else {
                    self.e_orig[ch][k][l] = tf(E_DEQ_TAB[exp as usize]);
                    if amp != 0 && (self.e[ch][k][l] & 1) != 0 {
                        self.e_orig[ch][k][l] *= 1.414213562f64 as f32;
                    }
                }
            }
        }
        for l in 0..usize::from(self.l_q[ch]) {
            for k in 0..usize::from(self.n_q) {
                self.q_div[ch][k][l] = self.calc_q_div(ch, k, l);
                self.q_div2[ch][k][l] = self.calc_q_div2(ch, k, l);
            }
        }
    }

    /// 원본 `unmap_envelope_noise` (결합 스테레오)
    pub(super) fn unmap_envelope_noise(&mut self) {
        let amp0: i32 = if self.amp_res[0] != 0 { 0 } else { 1 };
        let amp1: i32 = if self.amp_res[1] != 0 { 0 } else { 1 };
        for l in 0..usize::from(self.l_e[0]) {
            let fl = usize::from(self.f[0][l] & 1);
            for k in 0..usize::from(self.n[fl]) {
                let exp0 = i32::from(((i32::from(self.e[0][k][l]) >> amp0) + 1) as i16);
                let exp1 = i32::from(self.e[1][k][l]) >> amp1;
                if !(0..64).contains(&exp0) || !(0..=24).contains(&exp1) {
                    self.e_orig[1][k][l] = 0.0;
                    self.e_orig[0][k][l] = 0.0;
                } else {
                    let mut tmp = tf(E_DEQ_TAB[exp0 as usize]);
                    if amp0 != 0 && (self.e[0][k][l] & 1) != 0 {
                        tmp *= 1.414213562f64 as f32;
                    }
                    self.e_orig[0][k][l] = tmp * tf(E_PAN_TAB[exp1 as usize]);
                    self.e_orig[1][k][l] = tmp * tf(E_PAN_TAB[24 - exp1 as usize]);
                }
            }
        }
        for l in 0..usize::from(self.l_q[0]) {
            for k in 0..usize::from(self.n_q) {
                self.q_div[0][k][l] = self.calc_q_div(0, k, l);
                self.q_div[1][k][l] = self.calc_q_div(1, k, l);
                self.q_div2[0][k][l] = self.calc_q_div2(0, k, l);
                self.q_div2[1][k][l] = self.calc_q_div2(1, k, l);
            }
        }
    }
}

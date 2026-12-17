// made in Kim.T.W. 수정일 : 2026-12-07
//! SBR(HE-AAC) 해독 (9.0.23 `third_party/faad2` 의 `sbr_*.c` 부동소수점 빌드 이식, GPL-2.0-or-later). 원본 `sbr_info` 한 개가 채널 원소(SCE/CPE) 하나를 맡는다.
//! 규칙은 LC 이식과 같다: 원본과 같은 `f32`/`f64` 연산 순서·같은 정수 폭. PS(HE-AACv2)는 별도(아직 없음).

#![allow(clippy::all, dead_code)]

mod dct;
mod freq;
mod hf;
mod ps;
mod ps_tables;
mod qmf;
mod syntax;
mod tables;

use super::BitFile;
pub(super) use syntax::sbr_extension_data;

pub(super) const MAX_NTSRHFG: usize = 40;
pub(super) const MAX_M: usize = 49;
pub(super) const MAX_L_E: usize = 5;
pub(super) const T_HFGEN: usize = 8;
pub(super) const T_HFADJ: usize = 2;
pub(super) const EXT_SBR_DATA: u8 = 13;
pub(super) const EXT_SBR_DATA_CRC: u8 = 14;
pub(super) const FIXFIX: u8 = 0;
pub(super) const FIXVAR: u8 = 1;
pub(super) const VARFIX: u8 = 2;
pub(super) const VARVAR: u8 = 3;
pub(super) const LO_RES: usize = 0;
pub(super) const HI_RES: usize = 1;
pub(super) const NO_TIME_SLOTS: u8 = 16;
pub(super) const RATE: u8 = 2;
const INVALID: u8 = 255;

/// 복소수 한 점 (`qmf_t` = `complex_t`)
pub(super) type Qmf = [f32; 2];

pub(super) struct QmfA {
    pub x: [f32; 640],
    pub x_index: i16,
}

pub(super) struct QmfS {
    pub v: [f32; 2560],
    pub v_index: i16,
    pub channels: u8,
}

/// 원본 `sbr_info`
pub(super) struct Sbr {
    pub sample_rate: u32,
    pub max_aac_line: u32,
    pub rate: u8,
    pub just_seeked: u8,
    pub ret: u8,
    pub amp_res: [u8; 2],
    pub k0: u8,
    pub kx: u8,
    pub m: u8,
    pub n_master: u8,
    pub n_high: u8,
    pub n_low: u8,
    pub n_q: u8,
    pub n_l: [u8; 4],
    pub n: [u8; 2],
    pub f_master: [u8; 64],
    pub f_table_res: [[u8; 64]; 2],
    pub f_table_noise: [u8; 64],
    pub f_table_lim: [[u8; 64]; 4],
    pub table_map_k_to_g: [u8; 64],
    pub abs_bord_lead: [u8; 2],
    pub abs_bord_trail: [u8; 2],
    pub n_rel_lead: [u8; 2],
    pub n_rel_trail: [u8; 2],
    pub l_e: [u8; 2],
    pub l_e_prev: [u8; 2],
    pub l_q: [u8; 2],
    pub t_e: [[u8; MAX_L_E + 1]; 2],
    pub t_q: [[u8; 3]; 2],
    pub f: [[u8; MAX_L_E + 1]; 2],
    pub f_prev: [u8; 2],
    pub g_temp_prev: [[[f32; 64]; 5]; 2],
    pub q_temp_prev: [[[f32; 64]; 5]; 2],
    pub e: [[[i16; MAX_L_E]; 64]; 2],
    pub e_prev: [[i16; 64]; 2],
    pub e_orig: [[[f32; MAX_L_E]; 64]; 2],
    pub e_curr: [[[f32; MAX_L_E]; 64]; 2],
    pub q: [[[i32; 2]; 64]; 2],
    pub q_div: [[[f32; 2]; 64]; 2],
    pub q_div2: [[[f32; 2]; 64]; 2],
    pub q_prev: [[i32; 64]; 2],
    pub l_a: [i8; 2],
    pub l_a_prev: [i8; 2],
    pub bs_invf_mode: [[u8; MAX_L_E]; 2],
    pub bs_invf_mode_prev: [[u8; MAX_L_E]; 2],
    pub bw_array: [[f32; 64]; 2],
    pub bw_array_prev: [[f32; 64]; 2],
    pub no_patches: u8,
    pub patch_no_subbands: [u8; 64],
    pub patch_start_subband: [u8; 64],
    pub bs_add_harmonic: [[u8; 64]; 2],
    pub bs_add_harmonic_prev: [[u8; 64]; 2],
    pub gq_ringbuf_index: [i8; 2],
    pub index_noise_prev: [u16; 2],
    pub psi_is_prev: [u8; 2],
    pub bs_start_freq_prev: u8,
    pub bs_stop_freq_prev: u8,
    pub bs_xover_band_prev: u8,
    pub bs_freq_scale_prev: u8,
    pub bs_alter_scale_prev: u8,
    pub bs_noise_bands_prev: u8,
    pub prev_env_is_short: [i8; 2],
    pub kx_prev: i8,
    pub bsco: u8,
    pub bsco_prev: u8,
    pub m_prev: u8,
    pub frame_len: u16,
    pub frame: u32,
    pub header_count: u32,
    pub qmfa: [QmfA; 2],
    pub qmfs: [QmfS; 2],
    pub qmfs_used: [bool; 2],
    pub xsbr: [[[Qmf; 64]; MAX_NTSRHFG]; 2],
    pub num_time_slots_rate: u8,
    pub num_time_slots: u8,
    pub t_hf_gen: u8,
    pub t_hf_adj: u8,
    pub bs_header_flag: u8,
    pub bs_crc_flag: u8,
    pub bs_sbr_crc_bits: u16,
    pub bs_protocol_version: u8,
    pub bs_amp_res: u8,
    pub bs_start_freq: u8,
    pub bs_stop_freq: u8,
    pub bs_xover_band: u8,
    pub bs_freq_scale: u8,
    pub bs_alter_scale: u8,
    pub bs_noise_bands: u8,
    pub bs_limiter_bands: u8,
    pub bs_limiter_gains: u8,
    pub bs_interpol_freq: u8,
    pub bs_smoothing_mode: u8,
    pub bs_samplerate_mode: u8,
    pub bs_add_harmonic_flag: [u8; 2],
    pub bs_add_harmonic_flag_prev: [u8; 2],
    pub bs_extended_data: u8,
    pub bs_extension_id: u8,
    pub bs_extension_data: u8,
    pub bs_coupling: u8,
    pub bs_frame_class: [u8; 2],
    pub bs_rel_bord: [[u8; 9]; 2],
    pub bs_rel_bord_0: [[u8; 9]; 2],
    pub bs_rel_bord_1: [[u8; 9]; 2],
    pub bs_pointer: [u8; 2],
    pub bs_abs_bord_0: [u8; 2],
    pub bs_abs_bord_1: [u8; 2],
    pub bs_num_rel_0: [u8; 2],
    pub bs_num_rel_1: [u8; 2],
    pub bs_df_env: [[u8; 9]; 2],
    pub bs_df_noise: [[u8; 3]; 2],
    pub reset: u8,
    pub id_aac: u8,
    /// 파라메트릭 스테레오 (HE-AACv2)
    pub ps_used: u8,
    pub ps_reset_flag: u8,
    pub ps_alloc: bool,
    pub ps: ps::Ps,
}

/// 원본 `get_sr_index`
pub(super) fn get_sr_index(sr: u32) -> u8 {
    const T: [u32; 11] = [92017, 75132, 55426, 46009, 37566, 27713, 23004, 18783, 13856, 11502, 9391];
    for (i, &t) in T.iter().enumerate() {
        if t <= sr {
            return i as u8;
        }
    }
    11
}

/// 원본 `faad_log` (본체 전용 자연로그)
pub(super) fn faad_log(x: f64) -> f64 {
    if x <= 0.0 {
        return -1e30;
    }
    if !x.is_finite() {
        return 0.0; // 원본은 여기서 끝없이 돈다 (거리 밖 입력)
    }
    let (mut x, mut e) = (x, 0i32);
    while x >= 2.0 {
        x *= 0.5;
        e += 1;
    }
    while x < 1.0 {
        x *= 2.0;
        e -= 1;
    }
    let y = (x - 1.0) / (x + 1.0);
    let y2 = y * y;
    let (mut t, mut r) = (y, 0.0f64);
    let mut i = 1;
    while i < 40 {
        r += t / f64::from(i);
        t *= y2;
        i += 2;
    }
    2.0 * r + f64::from(e) * 0.693_147_180_559_945_3
}

pub(super) fn faad_pow(b: f64, e: f64) -> f64 {
    if b == 2.0 {
        return super::faad_exp2(e);
    }
    if b == 0.5 {
        return super::faad_exp2(-e);
    }
    if b <= 0.0 {
        return 0.0;
    }
    super::faad_exp2(e * faad_log(b) / 0.693_147_180_559_945_3)
}

pub(super) type XBuf = [[Qmf; 64]; MAX_NTSRHFG];

impl Sbr {
    /// 모든 필드 0 (큰 배열이라 값으로 만들면 약 80 KB 가 스택을 지남)
    pub fn blank() -> Self {
        Self {
            sample_rate: 0,
            max_aac_line: 0,
            rate: 0,
            just_seeked: 0,
            ret: 0,
            amp_res: [0; 2],
            k0: 0,
            kx: 0,
            m: 0,
            n_master: 0,
            n_high: 0,
            n_low: 0,
            n_q: 0,
            n_l: [0; 4],
            n: [0; 2],
            f_master: [0; 64],
            f_table_res: [[0; 64]; 2],
            f_table_noise: [0; 64],
            f_table_lim: [[0; 64]; 4],
            table_map_k_to_g: [0; 64],
            abs_bord_lead: [0; 2],
            abs_bord_trail: [0; 2],
            n_rel_lead: [0; 2],
            n_rel_trail: [0; 2],
            l_e: [0; 2],
            l_e_prev: [0; 2],
            l_q: [0; 2],
            t_e: [[0; MAX_L_E + 1]; 2],
            t_q: [[0; 3]; 2],
            f: [[0; MAX_L_E + 1]; 2],
            f_prev: [0; 2],
            g_temp_prev: [[[0.0; 64]; 5]; 2],
            q_temp_prev: [[[0.0; 64]; 5]; 2],
            e: [[[0; MAX_L_E]; 64]; 2],
            e_prev: [[0; 64]; 2],
            e_orig: [[[0.0; MAX_L_E]; 64]; 2],
            e_curr: [[[0.0; MAX_L_E]; 64]; 2],
            q: [[[0; 2]; 64]; 2],
            q_div: [[[0.0; 2]; 64]; 2],
            q_div2: [[[0.0; 2]; 64]; 2],
            q_prev: [[0; 64]; 2],
            l_a: [0; 2],
            l_a_prev: [0; 2],
            bs_invf_mode: [[0; MAX_L_E]; 2],
            bs_invf_mode_prev: [[0; MAX_L_E]; 2],
            bw_array: [[0.0; 64]; 2],
            bw_array_prev: [[0.0; 64]; 2],
            no_patches: 0,
            patch_no_subbands: [0; 64],
            patch_start_subband: [0; 64],
            bs_add_harmonic: [[0; 64]; 2],
            bs_add_harmonic_prev: [[0; 64]; 2],
            gq_ringbuf_index: [0; 2],
            index_noise_prev: [0; 2],
            psi_is_prev: [0; 2],
            bs_start_freq_prev: 0,
            bs_stop_freq_prev: 0,
            bs_xover_band_prev: 0,
            bs_freq_scale_prev: 0,
            bs_alter_scale_prev: 0,
            bs_noise_bands_prev: 0,
            prev_env_is_short: [0; 2],
            kx_prev: 0,
            bsco: 0,
            bsco_prev: 0,
            m_prev: 0,
            frame_len: 0,
            frame: 0,
            header_count: 0,
            qmfa: [QmfA { x: [0.0; 640], x_index: 0 }, QmfA { x: [0.0; 640], x_index: 0 }],
            qmfs: [QmfS { v: [0.0; 2560], v_index: 0, channels: 0 }, QmfS { v: [0.0; 2560], v_index: 0, channels: 0 }],
            qmfs_used: [false; 2],
            xsbr: [[[[0.0; 2]; 64]; MAX_NTSRHFG]; 2],
            num_time_slots_rate: 0,
            num_time_slots: 0,
            t_hf_gen: 0,
            t_hf_adj: 0,
            bs_header_flag: 0,
            bs_crc_flag: 0,
            bs_sbr_crc_bits: 0,
            bs_protocol_version: 0,
            bs_amp_res: 0,
            bs_start_freq: 0,
            bs_stop_freq: 0,
            bs_xover_band: 0,
            bs_freq_scale: 0,
            bs_alter_scale: 0,
            bs_noise_bands: 0,
            bs_limiter_bands: 0,
            bs_limiter_gains: 0,
            bs_interpol_freq: 0,
            bs_smoothing_mode: 0,
            bs_samplerate_mode: 0,
            bs_add_harmonic_flag: [0; 2],
            bs_add_harmonic_flag_prev: [0; 2],
            bs_extended_data: 0,
            bs_extension_id: 0,
            bs_extension_data: 0,
            bs_coupling: 0,
            bs_frame_class: [0; 2],
            bs_rel_bord: [[0; 9]; 2],
            bs_rel_bord_0: [[0; 9]; 2],
            bs_rel_bord_1: [[0; 9]; 2],
            bs_pointer: [0; 2],
            bs_abs_bord_0: [0; 2],
            bs_abs_bord_1: [0; 2],
            bs_num_rel_0: [0; 2],
            bs_num_rel_1: [0; 2],
            bs_df_env: [[0; 9]; 2],
            bs_df_noise: [[0; 3]; 2],
            reset: 0,
            id_aac: 0,
            ps_used: 0,
            ps_reset_flag: 0,
            ps_alloc: false,
            ps: ps::Ps::blank(),
        }
    }

    /// 원본 `sbrDecodeInit` (이미 `blank` 로 0 이 된 자리를 채움). 프레임 길이가 960·1024 가 아니면 `false`
    pub fn init(&mut self, frame_length: u16, id_aac: u8, sample_rate: u32, down_sampled: bool) -> bool {
        *self = Self::blank();
        self.id_aac = id_aac;
        self.sample_rate = sample_rate;
        self.bs_freq_scale = 2;
        self.bs_alter_scale = 1;
        self.bs_noise_bands = 2;
        self.bs_limiter_bands = 2;
        self.bs_limiter_gains = 2;
        self.bs_interpol_freq = 1;
        self.bs_smoothing_mode = 1;
        self.bs_start_freq = 5;
        self.bs_amp_res = 1;
        self.bs_samplerate_mode = 1;
        self.prev_env_is_short = [-1, -1];
        self.header_count = 0;
        self.reset = 1;
        self.t_hf_gen = T_HFGEN as u8;
        self.t_hf_adj = T_HFADJ as u8;
        self.bsco = 0;
        self.bsco_prev = 0;
        self.m_prev = 0;
        self.frame_len = frame_length;
        self.bs_start_freq_prev = INVALID;
        if frame_length == 960 {
            self.num_time_slots_rate = RATE * 15;
            self.num_time_slots = 15;
        } else if frame_length == 1024 {
            self.num_time_slots_rate = RATE * NO_TIME_SLOTS;
            self.num_time_slots = NO_TIME_SLOTS;
        } else {
            return false;
        }
        self.gq_ringbuf_index = [0; 2];
        let qch = if down_sampled { 32 } else { 64 };
        self.qmfs[0].channels = qch;
        self.qmfs_used[0] = true;
        if id_aac == super::ID_CPE {
            self.qmfs[1].channels = qch;
            self.qmfs_used[1] = true;
        }
        true
    }

    /// 원본 `sbrReset`
    pub fn reset_state(&mut self) {
        for i in 0..2 {
            if self.qmfs_used[i] {
                self.qmfa[i].x.fill(0.0);
                let n = 2 * usize::from(self.qmfs[i].channels) * 20;
                self.qmfs[i].v[..n].fill(0.0);
            }
        }
        self.g_temp_prev = [[[0.0; 64]; 5]; 2];
        self.q_temp_prev = [[[0.0; 64]; 5]; 2];
        let n = usize::from(self.num_time_slots_rate) + usize::from(self.t_hf_gen);
        for ch in 0..2 {
            for l in 0..n {
                self.xsbr[ch][l] = [[0.0; 2]; 64];
            }
        }
        self.gq_ringbuf_index = [0; 2];
        self.header_count = 0;
        self.reset = 1;
        self.l_e_prev = [0; 2];
        self.bs_freq_scale = 2;
        self.bs_alter_scale = 1;
        self.bs_noise_bands = 2;
        self.bs_limiter_bands = 2;
        self.bs_limiter_gains = 2;
        self.bs_interpol_freq = 1;
        self.bs_smoothing_mode = 1;
        self.bs_start_freq = 5;
        self.bs_amp_res = 1;
        self.bs_samplerate_mode = 1;
        self.prev_env_is_short = [-1, -1];
        self.bsco = 0;
        self.bsco_prev = 0;
        self.m_prev = 0;
        self.bs_start_freq_prev = INVALID;
        self.f_prev = [0; 2];
        for j in 0..MAX_M {
            for ch in 0..2 {
                self.e_prev[ch][j] = 0;
                self.q_prev[ch][j] = 0;
                self.bs_add_harmonic_prev[ch][j] = 0;
            }
        }
        self.bs_add_harmonic_flag_prev = [0; 2];
    }

    fn save_prev_data(&mut self, ch: usize) -> u8 {
        self.kx_prev = self.kx as i8;
        self.m_prev = self.m;
        self.bsco_prev = self.bsco;
        self.l_e_prev[ch] = self.l_e[ch];
        if self.l_e[ch] == 0 {
            return 19; // L_E 가 0 이 되는 비트 오류
        }
        let le = usize::from(self.l_e[ch]);
        self.f_prev[ch] = self.f[ch][le - 1];
        let lq = usize::from(self.l_q[ch]);
        for i in 0..MAX_M {
            self.e_prev[ch][i] = self.e[ch][i][le - 1];
            self.q_prev[ch][i] = self.q[ch][i][lq.saturating_sub(1).min(1)];
        }
        for i in 0..MAX_M {
            self.bs_add_harmonic_prev[ch][i] = self.bs_add_harmonic[ch][i];
        }
        self.bs_add_harmonic_flag_prev[ch] = self.bs_add_harmonic_flag[ch];
        self.prev_env_is_short[ch] = if self.l_a[ch] == self.l_e[ch] as i8 { 0 } else { -1 };
        0
    }

    fn save_matrix(&mut self, ch: usize) {
        let (th, nr) = (usize::from(self.t_hf_gen), usize::from(self.num_time_slots_rate));
        for i in 0..th {
            self.xsbr[ch][i] = self.xsbr[ch][i + nr];
        }
        for i in th..MAX_NTSRHFG {
            self.xsbr[ch][i] = [[0.0; 2]; 64];
        }
    }

    /// 원본 `sbr_process_channel`: 분석 → HF 만들기·고치기 → X (합성 입력)
    fn process_channel(&mut self, input: &[f32], x: &mut XBuf, ch: usize, mut dont_process: bool) -> u8 {
        let mut ret = 0u8;
        self.bsco = 0;
        let mut xs = core::mem::replace(&mut self.xsbr[ch], [[[0.0; 2]; 64]; MAX_NTSRHFG]);
        let kx_arg = if dont_process { 32 } else { self.kx };
        let th = self.t_hf_gen;
        qmf::analysis_32(self, ch, input, &mut xs, th, kx_arg);
        if !dont_process {
            hf::hf_generation(self, &mut xs, ch);
            ret = hf::hf_adjustment(self, &mut xs, ch);
            if ret > 0 {
                dont_process = true;
            }
        }
        let adj = usize::from(self.t_hf_adj);
        let nr = usize::from(self.num_time_slots_rate);
        if self.just_seeked != 0 || dont_process {
            for l in 0..nr {
                for k in 0..32 {
                    x[l][k] = xs[l + adj][k];
                }
                for k in 32..64 {
                    x[l][k] = [0.0, 0.0];
                }
            }
        } else {
            for l in 0..nr {
                let (kx_band, m_band, bsco_band);
                if l < usize::from(self.t_e[ch][0]) {
                    kx_band = self.kx_prev as u8;
                    m_band = self.m_prev;
                    bsco_band = self.bsco_prev;
                } else {
                    kx_band = self.kx;
                    m_band = self.m;
                    bsco_band = self.bsco;
                }
                let a = usize::from(kx_band) + usize::from(bsco_band);
                let b = usize::from(kx_band) + usize::from(m_band);
                for k in 0..a.min(64) {
                    x[l][k] = xs[l + adj][k];
                }
                for k in a..b.min(64) {
                    x[l][k] = xs[l + adj][k];
                }
                for k in a.max(b)..64 {
                    x[l][k] = [0.0, 0.0];
                }
            }
        }
        self.xsbr[ch] = xs;
        ret
    }

    /// 원본 `sbrDecodeSingleFrame` (PS 없음): `channel` = 2048 칸 (앞 1024 가 AAC 코어 출력, 합성 결과로 덮음)
    pub fn decode_single(&mut self, channel: &mut [f32], just_seeked: bool, down_sampled: bool) -> u8 {
        if self.id_aac != super::ID_SCE && self.id_aac != super::ID_LFE {
            return 21;
        }
        let mut dont_process = false;
        if self.ret != 0 || self.header_count == 0 {
            dont_process = true;
            if self.ret != 0 && self.reset != 0 {
                self.bs_start_freq_prev = INVALID;
            }
        }
        self.just_seeked = u8::from(just_seeked);
        let mut x: XBuf = [[[0.0; 2]; 64]; MAX_NTSRHFG];
        let r = self.process_channel(channel, &mut x, 0, dont_process);
        self.ret = self.ret.wrapping_add(r);
        if down_sampled {
            qmf::synthesis_32(self, 0, &x, channel);
        } else {
            qmf::synthesis_64(self, 0, &x, channel);
        }
        if self.bs_header_flag != 0 {
            self.just_seeked = 0;
        }
        if self.header_count != 0 && self.ret == 0 {
            let r = self.save_prev_data(0);
            if r != 0 {
                return r;
            }
        }
        self.save_matrix(0);
        self.frame = self.frame.wrapping_add(1);
        0
    }

    /// 원본 `sbrDecodeCoupleFrame`
    pub fn decode_couple(&mut self, left: &mut [f32], right: &mut [f32], just_seeked: bool, down_sampled: bool) -> u8 {
        if self.id_aac != super::ID_CPE {
            return 21;
        }
        let mut dont_process = false;
        if self.ret != 0 || self.header_count == 0 {
            dont_process = true;
            if self.ret != 0 && self.reset != 0 {
                self.bs_start_freq_prev = INVALID;
            }
        }
        self.just_seeked = u8::from(just_seeked);
        let mut x: XBuf = [[[0.0; 2]; 64]; MAX_NTSRHFG];
        let r = self.process_channel(left, &mut x, 0, dont_process);
        self.ret = self.ret.wrapping_add(r);
        if down_sampled {
            qmf::synthesis_32(self, 0, &x, left);
        } else {
            qmf::synthesis_64(self, 0, &x, left);
        }
        let r = self.process_channel(right, &mut x, 1, dont_process);
        self.ret = self.ret.wrapping_add(r);
        if down_sampled {
            qmf::synthesis_32(self, 1, &x, right);
        } else {
            qmf::synthesis_64(self, 1, &x, right);
        }
        if self.bs_header_flag != 0 {
            self.just_seeked = 0;
        }
        if self.header_count != 0 && self.ret == 0 {
            let r = self.save_prev_data(0);
            if r != 0 {
                return r;
            }
            let r = self.save_prev_data(1);
            if r != 0 {
                return r;
            }
        }
        self.save_matrix(0);
        self.save_matrix(1);
        self.frame = self.frame.wrapping_add(1);
        0
    }

    /// 원본 `sbrDecodeSingleFramePS`: 모노 SBR 결과를 파라메트릭 스테레오로 왼쪽·오른쪽 둘로 (`left` 는 코어 출력 겸 왼쪽 결과, `right` 는 오른쪽 결과)
    pub fn decode_single_ps(&mut self, left: &mut [f32], right: &mut [f32], just_seeked: bool, down_sampled: bool) -> u8 {
        if self.id_aac != super::ID_SCE && self.id_aac != super::ID_LFE {
            return 21;
        }
        let mut dont_process = false;
        if self.ret != 0 || self.header_count == 0 {
            dont_process = true;
            if self.ret != 0 && self.reset != 0 {
                self.bs_start_freq_prev = INVALID;
            }
        }
        self.just_seeked = u8::from(just_seeked);
        if !self.qmfs_used[1] {
            self.qmfs[1].channels = if down_sampled { 32 } else { 64 };
            self.qmfs[1].v.fill(0.0);
            self.qmfs[1].v_index = 0;
            self.qmfs_used[1] = true;
        }
        let mut xl: XBuf = [[[0.0; 2]; 64]; MAX_NTSRHFG];
        let mut xr: XBuf = [[[0.0; 2]; 64]; MAX_NTSRHFG];
        let r = self.process_channel(left, &mut xl, 0, dont_process);
        self.ret = self.ret.wrapping_add(r);
        let nr = usize::from(self.num_time_slots_rate);
        let adj = usize::from(self.t_hf_adj);
        for l in nr..nr + 6 {
            for k in 0..5 {
                xl[l][k] = self.xsbr[0][adj + l][k];
            }
        }
        self.ps.decode(&mut xl, &mut xr);
        if down_sampled {
            qmf::synthesis_32(self, 0, &xl, left);
            qmf::synthesis_32(self, 1, &xr, right);
        } else {
            qmf::synthesis_64(self, 0, &xl, left);
            qmf::synthesis_64(self, 1, &xr, right);
        }
        if self.bs_header_flag != 0 {
            self.just_seeked = 0;
        }
        if self.header_count != 0 && self.ret == 0 {
            let r = self.save_prev_data(0);
            if r != 0 {
                return r;
            }
        }
        self.save_matrix(0);
        self.frame = self.frame.wrapping_add(1);
        0
    }
}
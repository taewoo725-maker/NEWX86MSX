// made in Kim.T.W. 수정일 : 2026-11-28
//! 파라메트릭 스테레오(HE-AACv2) — 원본 `ps_syntax.c`(비트스트림)·`ps_dec.c`(하이브리드 필터 뱅크·역상관·혼합, 부동소수점판)

use super::ps_tables::*;
use super::*;

const NEGATE_IPD_MASK: u16 = 0x1000;
const NO_ALLPASS_LINKS: usize = 3;
const MAX_PS_ENVELOPES: usize = 5;
const FL: usize = 32; // numTimeSlotsRate (프레임 길이 1024 만)

fn tf(u: u32) -> f32 {
    f32::from_bits(u)
}

/// 원본 `ps_info` (+ 하이브리드 필터 뱅크 상태 `hyb_info`)
pub(in crate::aac) struct Ps {
    enable_iid: u8,
    enable_icc: u8,
    enable_ext: u8,
    iid_mode: u8,
    icc_mode: u8,
    nr_iid_par: u8,
    nr_ipdopd_par: u8,
    nr_icc_par: u8,
    frame_class: u8,
    num_env: u8,
    border_position: [u8; MAX_PS_ENVELOPES + 1],
    iid_dt: [u8; MAX_PS_ENVELOPES],
    icc_dt: [u8; MAX_PS_ENVELOPES],
    enable_ipdopd: u8,
    ipd_mode: u8,
    ipd_dt: [u8; MAX_PS_ENVELOPES],
    opd_dt: [u8; MAX_PS_ENVELOPES],
    iid_index_prev: [i8; 34],
    icc_index_prev: [i8; 34],
    ipd_index_prev: [i8; 17],
    opd_index_prev: [i8; 17],
    iid_index: [[i8; 34]; MAX_PS_ENVELOPES],
    icc_index: [[i8; 34]; MAX_PS_ENVELOPES],
    ipd_index: [[i8; 17]; MAX_PS_ENVELOPES],
    opd_index: [[i8; 17]; MAX_PS_ENVELOPES],
    ps_data_available: u8,
    pub header_read: u8,
    num_groups: u8,
    num_hybrid_groups: u8,
    nr_par_bands: u8,
    nr_allpass_bands: u8,
    decay_cutoff: u8,
    saved_delay: u8,
    delay_buf_index_ser: [u8; NO_ALLPASS_LINKS],
    num_sample_delay_ser: [u8; NO_ALLPASS_LINKS],
    delay_d: [u8; 64],
    delay_buf_index_delay: [u8; 64],
    phase_hist: u8,
    use34hybrid_bands: u8,
    delay_qmf: [[Qmf; 64]; 14],
    delay_subqmf: [[Qmf; 32]; 2],
    delay_qmf_ser: [[[Qmf; 64]; 5]; NO_ALLPASS_LINKS],
    delay_subqmf_ser: [[[Qmf; 32]; 5]; NO_ALLPASS_LINKS],
    alpha_decay: f32,
    alpha_smooth: f32,
    p_peak_decay_nrg: [f32; 34],
    p_prev: [f32; 34],
    p_smooth_peak_decay_diff_nrg_prev: [f32; 34],
    h11_prev: [Qmf; 50],
    h12_prev: [Qmf; 50],
    h21_prev: [Qmf; 50],
    h22_prev: [Qmf; 50],
    ipd_prev: [[Qmf; 2]; 20],
    opd_prev: [[Qmf; 2]; 20],
    // 하이브리드 필터 뱅크
    hyb_work: [Qmf; FL + 12],
    hyb_buffer: [[Qmf; FL]; 5],
    hyb_temp: [[Qmf; 12]; FL],
}

fn ps_huff_dec(ld: &mut BitFile<'_>, t: &[[i8; 2]]) -> i8 {
    let mut index: i8 = 0;
    while index >= 0 {
        let bit = usize::from(ld.get1bit());
        index = t[index as usize][bit];
    }
    index + 31
}

fn huff_data(ld: &mut BitFile<'_>, dt: u8, nr_par: u8, t_huff: &[[i8; 2]], f_huff: &[[i8; 2]], par: &mut [i8]) {
    if dt != 0 {
        for n in 0..usize::from(nr_par) {
            par[n] = ps_huff_dec(ld, t_huff);
        }
    } else {
        par[0] = ps_huff_dec(ld, f_huff);
        for n in 1..usize::from(nr_par) {
            par[n] = ps_huff_dec(ld, f_huff);
        }
    }
}

fn delta_clip(i: i8, min: i8, max: i8) -> i8 {
    if i < min {
        min
    } else if i > max {
        max
    } else {
        i
    }
}

fn delta_decode(enable: u8, index: &mut [i8], index_prev: &[i8], dt_flag: u8, nr_par: u8, stride: u8, min_index: i8, max_index: i8) {
    let nr = usize::from(nr_par);
    if enable == 1 {
        if dt_flag == 0 {
            index[0] = delta_clip(index[0], min_index, max_index);
            for i in 1..nr {
                index[i] = delta_clip(index[i - 1].wrapping_add(index[i]), min_index, max_index);
            }
        } else {
            for i in 0..nr {
                index[i] = delta_clip(index_prev[i * usize::from(stride)].wrapping_add(index[i]), min_index, max_index);
            }
        }
    } else {
        for i in 0..nr {
            index[i] = 0;
        }
    }
    if stride == 2 {
        let mut i = (nr << 1) as i32 - 1;
        while i > 0 {
            index[i as usize] = index[(i >> 1) as usize];
            i -= 1;
        }
    }
}

fn delta_modulo_decode(enable: u8, index: &mut [i8], index_prev: &[i8], dt_flag: u8, nr_par: u8, stride: u8, and_modulo: i8) {
    let nr = usize::from(nr_par);
    if enable == 1 {
        if dt_flag == 0 {
            index[0] &= and_modulo;
            for i in 1..nr {
                index[i] = index[i - 1].wrapping_add(index[i]) & and_modulo;
            }
        } else {
            for i in 0..nr {
                index[i] = index_prev[i * usize::from(stride)].wrapping_add(index[i]) & and_modulo;
            }
        }
    } else {
        for i in 0..nr {
            index[i] = 0;
        }
    }
    if stride == 2 {
        index[0] = 0;
        let mut i = (nr << 1) as i32 - 1;
        while i > 0 {
            index[i as usize] = index[(i >> 1) as usize];
            i -= 1;
        }
    }
}

fn map20index_to_34(index: &mut [i8], bins: u8) {
    let g = |v: i32| v as i8;
    let i = |k: usize, index: &[i8]| i32::from(index[k]);
    index[1] = g((i(0, index) + i(1, index)) / 2);
    index[2] = index[1];
    index[3] = index[2];
    index[4] = g((i(2, index) + i(3, index)) / 2);
    index[5] = index[3];
    index[6] = index[4];
    index[7] = index[4];
    index[8] = index[5];
    index[9] = index[5];
    index[10] = index[6];
    index[11] = index[7];
    index[12] = index[8];
    index[13] = index[8];
    index[14] = index[9];
    index[15] = index[9];
    index[16] = index[10];
    if bins == 34 {
        index[17] = index[11];
        index[18] = index[12];
        index[19] = index[13];
        index[20] = index[14];
        index[21] = index[14];
        index[22] = index[15];
        index[23] = index[15];
        index[24] = index[16];
        index[25] = index[16];
        index[26] = index[17];
        index[27] = index[17];
        index[28] = index[18];
        index[29] = index[18];
        index[30] = index[18];
        index[31] = index[18];
        index[32] = index[19];
        index[33] = index[19];
    }
}

fn dct3_4_unscaled(a: &mut [f32; 4]) {
    let x = *a;
    let f0 = x[2] * (0.7071067811865476f64 as f32);
    let f1 = x[0] - f0;
    let f2 = x[0] + f0;
    let f3 = x[1] + x[3];
    let f4 = x[1] * (1.3065629648763766f64 as f32);
    let f5 = f3 * (-0.9238795325112866f64 as f32);
    let f6 = x[3] * (-0.5411961001461967f64 as f32);
    let f7 = f4 + f5;
    let f8 = f6 - f5;
    a[3] = f2 - f8;
    a[0] = f2 + f8;
    a[2] = f1 - f7;
    a[1] = f1 + f7;
}

fn dct3_6_unscaled(y: &mut [f32; 6], x: &[f32; 6]) {
    let c = |v: f64| v as f32;
    let f0 = x[3] * c(0.70710678118655);
    let f1 = x[0] + f0;
    let f2 = x[0] - f0;
    let f3 = (x[1] - x[5]) * c(0.70710678118655);
    let f4 = x[2] * c(0.86602540378444) + x[4] * c(0.5);
    let f5 = f4 - x[4];
    let f6 = x[1] * c(0.96592582628907) + x[5] * c(0.25881904510252);
    let f7 = f6 - f3;
    y[0] = f1 + f6 + f4;
    y[1] = f2 + f3 - x[4];
    y[2] = f7 + f2 - f5;
    y[3] = f1 - f7 - f5;
    y[4] = f1 - f3 - x[4];
    y[5] = f2 - f6 + f4;
}

fn channel_filter2(filter: &[u32; 7], buf: &[Qmf], xh: &mut [[Qmf; 12]; FL]) {
    let f = |k: usize| tf(filter[k]);
    for i in 0..FL {
        let re = |k: usize| buf[k + i][0];
        let im = |k: usize| buf[k + i][1];
        let r0 = f(0) * (re(0) + re(12));
        let r1 = f(1) * (re(1) + re(11));
        let r2 = f(2) * (re(2) + re(10));
        let r3 = f(3) * (re(3) + re(9));
        let r4 = f(4) * (re(4) + re(8));
        let r5 = f(5) * (re(5) + re(7));
        let r6 = f(6) * re(6);
        let i0 = f(0) * (im(0) + im(12));
        let i1 = f(1) * (im(1) + im(11));
        let i2 = f(2) * (im(2) + im(10));
        let i3 = f(3) * (im(3) + im(9));
        let i4 = f(4) * (im(4) + im(8));
        let i5 = f(5) * (im(5) + im(7));
        let i6 = f(6) * im(6);
        xh[i][0] = [r0 + r1 + r2 + r3 + r4 + r5 + r6, i0 + i1 + i2 + i3 + i4 + i5 + i6];
        xh[i][1] = [r0 - r1 + r2 - r3 + r4 - r5 + r6, i0 - i1 + i2 - i3 + i4 - i5 + i6];
    }
}

fn channel_filter4(filter: &[u32; 7], buf: &[Qmf], xh: &mut [[Qmf; 12]; FL]) {
    let f = |k: usize| tf(filter[k]);
    let m = -0.70710678118655f64 as f32;
    let p = 0.70710678118655f64 as f32;
    for i in 0..FL {
        let re = |k: usize| buf[k + i][0];
        let im = |k: usize| buf[k + i][1];
        let re1_0 = -(f(2) * (re(2) + re(10))) + f(6) * re(6);
        let re1_1 = m * (f(1) * (re(1) + re(11)) + f(3) * (re(3) + re(9)) - f(5) * (re(5) + re(7)));
        let im1_0 = f(0) * (im(0) - im(12)) - f(4) * (im(4) - im(8));
        let im1_1 = p * (f(1) * (im(1) - im(11)) - f(3) * (im(3) - im(9)) - f(5) * (im(5) - im(7)));
        let re2_0 = f(0) * (re(0) - re(12)) - f(4) * (re(4) - re(8));
        let re2_1 = p * (f(1) * (re(1) - re(11)) - f(3) * (re(3) - re(9)) - f(5) * (re(5) - re(7)));
        let im2_0 = -(f(2) * (im(2) + im(10))) + f(6) * im(6);
        let im2_1 = m * (f(1) * (im(1) + im(11)) + f(3) * (im(3) + im(9)) - f(5) * (im(5) + im(7)));
        xh[i][0] = [re1_0 + re1_1 + im1_0 + im1_1, -re2_0 - re2_1 + im2_0 + im2_1];
        xh[i][1] = [re1_0 - re1_1 - im1_0 + im1_1, re2_0 - re2_1 + im2_0 - im2_1];
        xh[i][2] = [re1_0 - re1_1 + im1_0 - im1_1, -re2_0 + re2_1 + im2_0 - im2_1];
        xh[i][3] = [re1_0 + re1_1 - im1_0 - im1_1, re2_0 + re2_1 + im2_0 + im2_1];
    }
}

fn channel_filter8(filter: &[u32; 7], buf: &[Qmf], xh: &mut [[Qmf; 12]; FL]) {
    let f = |k: usize| tf(filter[k]);
    for i in 0..FL {
        let re = |k: usize| buf[k + i][0];
        let im = |k: usize| buf[k + i][1];
        let mut input_re1 = [0.0f32; 4];
        let mut input_im1 = [0.0f32; 4];
        let mut input_re2 = [0.0f32; 4];
        let mut input_im2 = [0.0f32; 4];
        let mut x = [0.0f32; 4];
        input_re1[0] = f(6) * re(6);
        input_re1[1] = f(5) * (re(5) + re(7));
        input_re1[2] = -(f(0) * (re(0) + re(12))) + f(4) * (re(4) + re(8));
        input_re1[3] = -(f(1) * (re(1) + re(11))) + f(3) * (re(3) + re(9));
        input_im1[0] = f(5) * (im(7) - im(5));
        input_im1[1] = f(0) * (im(12) - im(0)) + f(4) * (im(8) - im(4));
        input_im1[2] = f(1) * (im(11) - im(1)) + f(3) * (im(9) - im(3));
        input_im1[3] = f(2) * (im(10) - im(2));
        for n in 0..4 {
            x[n] = input_re1[n] - input_im1[3 - n];
        }
        dct3_4_unscaled(&mut x);
        xh[i][7][0] = x[0];
        xh[i][5][0] = x[2];
        xh[i][3][0] = x[3];
        xh[i][1][0] = x[1];
        for n in 0..4 {
            x[n] = input_re1[n] + input_im1[3 - n];
        }
        dct3_4_unscaled(&mut x);
        xh[i][6][0] = x[1];
        xh[i][4][0] = x[3];
        xh[i][2][0] = x[2];
        xh[i][0][0] = x[0];
        input_im2[0] = f(6) * im(6);
        input_im2[1] = f(5) * (im(5) + im(7));
        input_im2[2] = -(f(0) * (im(0) + im(12))) + f(4) * (im(4) + im(8));
        input_im2[3] = -(f(1) * (im(1) + im(11))) + f(3) * (im(3) + im(9));
        input_re2[0] = f(5) * (re(7) - re(5));
        input_re2[1] = f(0) * (re(12) - re(0)) + f(4) * (re(8) - re(4));
        input_re2[2] = f(1) * (re(11) - re(1)) + f(3) * (re(9) - re(3));
        input_re2[3] = f(2) * (re(10) - re(2));
        for n in 0..4 {
            x[n] = input_im2[n] + input_re2[3 - n];
        }
        dct3_4_unscaled(&mut x);
        xh[i][7][1] = x[0];
        xh[i][5][1] = x[2];
        xh[i][3][1] = x[3];
        xh[i][1][1] = x[1];
        for n in 0..4 {
            x[n] = input_im2[n] - input_re2[3 - n];
        }
        dct3_4_unscaled(&mut x);
        xh[i][6][1] = x[1];
        xh[i][4][1] = x[3];
        xh[i][2][1] = x[2];
        xh[i][0][1] = x[0];
    }
}

fn channel_filter12(filter: &[u32; 7], buf: &[Qmf], xh: &mut [[Qmf; 12]; FL]) {
    let f = |k: usize| tf(filter[k]);
    for i in 0..FL {
        let mut input_re1 = [0.0f32; 6];
        let mut input_re2 = [0.0f32; 6];
        let mut input_im1 = [0.0f32; 6];
        let mut input_im2 = [0.0f32; 6];
        let (mut out_re1, mut out_re2, mut out_im1, mut out_im2) = ([0.0f32; 6], [0.0f32; 6], [0.0f32; 6], [0.0f32; 6]);
        for n in 0..6usize {
            if n == 0 {
                input_re1[0] = buf[6 + i][0] * f(6);
                input_re2[0] = buf[6 + i][1] * f(6);
            } else {
                input_re1[6 - n] = (buf[n + i][0] + buf[12 - n + i][0]) * f(n);
                input_re2[6 - n] = (buf[n + i][1] + buf[12 - n + i][1]) * f(n);
            }
            input_im2[n] = (buf[n + i][0] - buf[12 - n + i][0]) * f(n);
            input_im1[n] = (buf[n + i][1] - buf[12 - n + i][1]) * f(n);
        }
        dct3_6_unscaled(&mut out_re1, &input_re1);
        dct3_6_unscaled(&mut out_re2, &input_re2);
        dct3_6_unscaled(&mut out_im1, &input_im1);
        dct3_6_unscaled(&mut out_im2, &input_im2);
        let mut n = 0;
        while n < 6 {
            xh[i][n] = [out_re1[n] - out_im1[n], out_re2[n] + out_im2[n]];
            xh[i][n + 1] = [out_re1[n + 1] + out_im1[n + 1], out_re2[n + 1] - out_im2[n + 1]];
            xh[i][10 - n] = [out_re1[n + 1] - out_im1[n + 1], out_re2[n + 1] + out_im2[n + 1]];
            xh[i][11 - n] = [out_re1[n] + out_im1[n], out_re2[n] - out_im2[n]];
            n += 2;
        }
    }
}

fn magnitude_c(c: Qmf) -> f32 {
    super::super::faad_sqrt(f64::from(c[0] * c[0] + c[1] * c[1])) as f32
}

impl Ps {
    /// 모든 필드 0
    pub fn blank() -> Self {
        Self {
            enable_iid: 0,
            enable_icc: 0,
            enable_ext: 0,
            iid_mode: 0,
            icc_mode: 0,
            nr_iid_par: 0,
            nr_ipdopd_par: 0,
            nr_icc_par: 0,
            frame_class: 0,
            num_env: 0,
            border_position: [0; MAX_PS_ENVELOPES + 1],
            iid_dt: [0; MAX_PS_ENVELOPES],
            icc_dt: [0; MAX_PS_ENVELOPES],
            enable_ipdopd: 0,
            ipd_mode: 0,
            ipd_dt: [0; MAX_PS_ENVELOPES],
            opd_dt: [0; MAX_PS_ENVELOPES],
            iid_index_prev: [0; 34],
            icc_index_prev: [0; 34],
            ipd_index_prev: [0; 17],
            opd_index_prev: [0; 17],
            iid_index: [[0; 34]; MAX_PS_ENVELOPES],
            icc_index: [[0; 34]; MAX_PS_ENVELOPES],
            ipd_index: [[0; 17]; MAX_PS_ENVELOPES],
            opd_index: [[0; 17]; MAX_PS_ENVELOPES],
            ps_data_available: 0,
            header_read: 0,
            num_groups: 0,
            num_hybrid_groups: 0,
            nr_par_bands: 0,
            nr_allpass_bands: 0,
            decay_cutoff: 0,
            saved_delay: 0,
            delay_buf_index_ser: [0; NO_ALLPASS_LINKS],
            num_sample_delay_ser: [0; NO_ALLPASS_LINKS],
            delay_d: [0; 64],
            delay_buf_index_delay: [0; 64],
            phase_hist: 0,
            use34hybrid_bands: 0,
            delay_qmf: [[[0.0; 2]; 64]; 14],
            delay_subqmf: [[[0.0; 2]; 32]; 2],
            delay_qmf_ser: [[[[0.0; 2]; 64]; 5]; NO_ALLPASS_LINKS],
            delay_subqmf_ser: [[[[0.0; 2]; 32]; 5]; NO_ALLPASS_LINKS],
            alpha_decay: 0.0,
            alpha_smooth: 0.0,
            p_peak_decay_nrg: [0.0; 34],
            p_prev: [0.0; 34],
            p_smooth_peak_decay_diff_nrg_prev: [0.0; 34],
            h11_prev: [[0.0; 2]; 50],
            h12_prev: [[0.0; 2]; 50],
            h21_prev: [[0.0; 2]; 50],
            h22_prev: [[0.0; 2]; 50],
            ipd_prev: [[[0.0; 2]; 2]; 20],
            opd_prev: [[[0.0; 2]; 2]; 20],
            hyb_work: [[0.0; 2]; FL + 12],
            hyb_buffer: [[[0.0; 2]; FL]; 5],
            hyb_temp: [[[0.0; 2]; 12]; FL],
        }
    }

    /// 원본 `ps_init` (프레임 길이 1024 의 `numTimeSlotsRate` = 32 만)
    pub fn init(&mut self) {
        *self = Self::blank();
        for i in 0..NO_ALLPASS_LINKS {
            self.num_sample_delay_ser[i] = [3u8, 4, 5][i];
        }
        let short_delay_band = 35usize;
        self.nr_allpass_bands = 22;
        self.alpha_decay = 0.76592833836465f64 as f32;
        self.alpha_smooth = 0.25f64 as f32;
        for i in 0..64 {
            self.delay_d[i] = if i < short_delay_band { 14 } else { 1 };
        }
        for i in 0..50 {
            self.h11_prev[i] = [1.0, 1.0];
            self.h12_prev[i] = [1.0, 1.0];
        }
    }

    /// 원본 `ps_data` (표 8.x): 읽은 비트 수. `header` = 새 PS 머리를 읽었는가
    pub fn data(&mut self, ld: &mut BitFile<'_>, header: &mut u8) -> u16 {
        const NR_IID_PAR: [u8; 8] = [10, 20, 34, 10, 20, 34, 0, 0];
        const NR_IPDOPD_PAR: [u8; 8] = [5, 11, 17, 5, 11, 17, 0, 0];
        const NR_ICC_PAR: [u8; 8] = [10, 20, 34, 10, 20, 34, 0, 0];
        const NUM_ENV_TAB: [[u8; 4]; 2] = [[0, 1, 2, 4], [1, 2, 3, 4]];
        let mut bits = ld.pos as u16;
        *header = 0;
        if ld.get1bit() != 0 {
            *header = 1;
            self.header_read = 1;
            self.use34hybrid_bands = 0;
            self.enable_iid = ld.get1bit();
            if self.enable_iid != 0 {
                self.iid_mode = ld.getbits(3) as u8;
                self.nr_iid_par = NR_IID_PAR[usize::from(self.iid_mode)];
                self.nr_ipdopd_par = NR_IPDOPD_PAR[usize::from(self.iid_mode)];
                if self.iid_mode == 2 || self.iid_mode == 5 {
                    self.use34hybrid_bands = 1;
                }
                self.ipd_mode = self.iid_mode;
            }
            self.enable_icc = ld.get1bit();
            if self.enable_icc != 0 {
                self.icc_mode = ld.getbits(3) as u8;
                self.nr_icc_par = NR_ICC_PAR[usize::from(self.icc_mode)];
                if self.icc_mode == 2 || self.icc_mode == 5 {
                    self.use34hybrid_bands = 1;
                }
            }
            self.enable_ext = ld.get1bit();
        }
        if self.header_read == 0 {
            self.ps_data_available = 0;
            return 1;
        }
        self.frame_class = ld.get1bit();
        let tmp = ld.getbits(2) as usize;
        self.num_env = NUM_ENV_TAB[usize::from(self.frame_class)][tmp];
        if self.frame_class != 0 {
            for n in 1..usize::from(self.num_env) + 1 {
                self.border_position[n] = (ld.getbits(5) as u8).wrapping_add(1);
            }
        }
        if self.enable_iid != 0 {
            for n in 0..usize::from(self.num_env) {
                self.iid_dt[n] = ld.get1bit();
                if self.iid_mode < 3 {
                    huff_data(ld, self.iid_dt[n], self.nr_iid_par, &T_HUFF_IID_DEF, &F_HUFF_IID_DEF, &mut self.iid_index[n]);
                } else {
                    huff_data(ld, self.iid_dt[n], self.nr_iid_par, &T_HUFF_IID_FINE, &F_HUFF_IID_FINE, &mut self.iid_index[n]);
                }
            }
        }
        if self.enable_icc != 0 {
            for n in 0..usize::from(self.num_env) {
                self.icc_dt[n] = ld.get1bit();
                huff_data(ld, self.icc_dt[n], self.nr_icc_par, &T_HUFF_ICC, &F_HUFF_ICC, &mut self.icc_index[n]);
            }
        }
        if self.enable_ext != 0 {
            let mut cnt = ld.getbits(4) as u16;
            if cnt == 15 {
                cnt += ld.getbits(8) as u16;
            }
            let mut num_bits_left: u16 = 8 * cnt;
            while num_bits_left > 7 {
                let ps_extension_id = ld.getbits(2) as u8;
                num_bits_left -= 2;
                let bits_read = self.extension(ld, ps_extension_id);
                if bits_read > num_bits_left {
                    num_bits_left = 0;
                } else {
                    num_bits_left -= bits_read;
                }
            }
            ld.getbits(u32::from(num_bits_left));
        }
        bits = (ld.pos as u16).wrapping_sub(bits);
        self.ps_data_available = 1;
        bits
    }

    fn extension(&mut self, ld: &mut BitFile<'_>, ps_extension_id: u8) -> u16 {
        let bits = ld.pos as u16;
        if ps_extension_id == 0 {
            self.enable_ipdopd = ld.get1bit();
            if self.enable_ipdopd != 0 {
                for n in 0..usize::from(self.num_env) {
                    self.ipd_dt[n] = ld.get1bit();
                    huff_data(ld, self.ipd_dt[n], self.nr_ipdopd_par, &T_HUFF_IPD, &F_HUFF_IPD, &mut self.ipd_index[n]);
                    self.opd_dt[n] = ld.get1bit();
                    huff_data(ld, self.opd_dt[n], self.nr_ipdopd_par, &T_HUFF_OPD, &F_HUFF_OPD, &mut self.opd_index[n]);
                }
            }
            ld.get1bit();
        }
        (ld.pos as u16).wrapping_sub(bits)
    }

    /// 원본 `ps_data_decode`
    fn data_decode(&mut self) {
        if self.ps_data_available == 0 {
            self.num_env = 0;
        }
        for env in 0..usize::from(self.num_env) {
            let num_iid_steps: i8 = if self.iid_mode < 3 { 7 } else { 15 };
            let (iid_prev, icc_prev, ipd_prev, opd_prev);
            if env == 0 {
                iid_prev = self.iid_index_prev;
                icc_prev = self.icc_index_prev;
                ipd_prev = self.ipd_index_prev;
                opd_prev = self.opd_index_prev;
            } else {
                iid_prev = self.iid_index[env - 1];
                icc_prev = self.icc_index[env - 1];
                ipd_prev = self.ipd_index[env - 1];
                opd_prev = self.opd_index[env - 1];
            }
            delta_decode(self.enable_iid, &mut self.iid_index[env], &iid_prev, self.iid_dt[env], self.nr_iid_par, if self.iid_mode == 0 || self.iid_mode == 3 { 2 } else { 1 }, -num_iid_steps, num_iid_steps);
            delta_decode(self.enable_icc, &mut self.icc_index[env], &icc_prev, self.icc_dt[env], self.nr_icc_par, if self.icc_mode == 0 || self.icc_mode == 3 { 2 } else { 1 }, 0, 7);
            delta_modulo_decode(self.enable_ipdopd, &mut self.ipd_index[env], &ipd_prev, self.ipd_dt[env], self.nr_ipdopd_par, 1, 7);
            delta_modulo_decode(self.enable_ipdopd, &mut self.opd_index[env], &opd_prev, self.opd_dt[env], self.nr_ipdopd_par, 1, 7);
        }
        if self.num_env == 0 {
            self.num_env = 1;
            if self.enable_iid != 0 {
                self.iid_index[0] = self.iid_index_prev;
            } else {
                self.iid_index[0] = [0; 34];
            }
            if self.enable_icc != 0 {
                self.icc_index[0] = self.icc_index_prev;
            } else {
                self.icc_index[0] = [0; 34];
            }
            if self.enable_ipdopd != 0 {
                self.ipd_index[0] = self.ipd_index_prev;
                self.opd_index[0] = self.opd_index_prev;
            } else {
                self.ipd_index[0] = [0; 17];
                self.opd_index[0] = [0; 17];
            }
        }
        let ne = usize::from(self.num_env);
        self.iid_index_prev = self.iid_index[ne - 1];
        self.icc_index_prev = self.icc_index[ne - 1];
        self.ipd_index_prev = self.ipd_index[ne - 1];
        self.opd_index_prev = self.opd_index[ne - 1];
        self.ps_data_available = 0;
        let ntsr = FL as u8;
        if self.frame_class == 0 {
            self.border_position[0] = 0;
            for env in 1..usize::from(self.num_env) {
                self.border_position[env] = ((env as u32 * u32::from(ntsr)) / u32::from(self.num_env)) as u8;
            }
            self.border_position[usize::from(self.num_env)] = ntsr;
        } else {
            self.border_position[0] = 0;
            if self.border_position[usize::from(self.num_env)] < ntsr {
                let ne = usize::from(self.num_env);
                if ne < MAX_PS_ENVELOPES {
                    self.iid_index[ne] = self.iid_index[ne - 1];
                    self.icc_index[ne] = self.icc_index[ne - 1];
                    self.ipd_index[ne] = self.ipd_index[ne - 1];
                    self.opd_index[ne] = self.opd_index[ne - 1];
                }
                self.num_env += 1;
                self.border_position[usize::from(self.num_env)] = ntsr;
            }
            for env in 1..usize::from(self.num_env) {
                let mut thr = i32::from(ntsr) - (i32::from(self.num_env) - env as i32);
                if i32::from(self.border_position[env]) > thr {
                    self.border_position[env] = thr as u8;
                } else {
                    thr = i32::from(self.border_position[env - 1]) + 1;
                    if i32::from(self.border_position[env]) < thr {
                        self.border_position[env] = thr as u8;
                    }
                }
            }
        }
        if self.use34hybrid_bands != 0 {
            for env in 0..usize::from(self.num_env).min(MAX_PS_ENVELOPES) {
                if self.iid_mode != 2 && self.iid_mode != 5 {
                    map20index_to_34(&mut self.iid_index[env], 34);
                }
                if self.icc_mode != 2 && self.icc_mode != 5 {
                    map20index_to_34(&mut self.icc_index[env], 34);
                }
                if self.ipd_mode != 2 && self.ipd_mode != 5 {
                    map20index_to_34(&mut self.ipd_index[env], 17);
                    map20index_to_34(&mut self.opd_index[env], 17);
                }
            }
        }
    }

    fn group_border(&self, i: usize) -> usize {
        if self.use34hybrid_bands != 0 { usize::from(GROUP_BORDER34[i]) } else { usize::from(GROUP_BORDER20[i]) }
    }

    fn map_group2bk(&self, gr: usize) -> u16 {
        if self.use34hybrid_bands != 0 { MAP_GROUP2BK34[gr] } else { MAP_GROUP2BK20[gr] }
    }

    fn hybrid_analysis(&mut self, x: &XBuf, xh: &mut [[Qmf; 32]; FL], use34: bool) {
        let res34: [u8; 5] = [12, 8, 4, 4, 4];
        let res20: [u8; 3] = [8, 2, 2];
        let qmf_bands = if use34 { 5 } else { 3 };
        let mut offset = 0usize;
        for band in 0..qmf_bands {
            let res = if use34 { res34[band] } else { res20[band] };
            self.hyb_work[..12].copy_from_slice(&self.hyb_buffer[band][..12]);
            for n in 0..FL {
                self.hyb_work[12 + n] = x[n + 6][band];
            }
            let mut tmp = [[0.0f32; 2]; 12];
            tmp.copy_from_slice(&self.hyb_work[FL..FL + 12]);
            self.hyb_buffer[band][..12].copy_from_slice(&tmp);
            match res {
                2 => channel_filter2(&P2_13_20, &self.hyb_work, &mut self.hyb_temp),
                4 => channel_filter4(&P4_13_34, &self.hyb_work, &mut self.hyb_temp),
                8 => channel_filter8(if use34 { &P8_13_34 } else { &P8_13_20 }, &self.hyb_work, &mut self.hyb_temp),
                12 => channel_filter12(&P12_13_34, &self.hyb_work, &mut self.hyb_temp),
                _ => {}
            }
            for n in 0..FL {
                for k in 0..usize::from(res) {
                    xh[n][offset + k] = self.hyb_temp[n][k];
                }
            }
            offset += usize::from(res);
        }
        if !use34 {
            for n in 0..FL {
                xh[n][3][0] += xh[n][4][0];
                xh[n][3][1] += xh[n][4][1];
                xh[n][4] = [0.0, 0.0];
                xh[n][2][0] += xh[n][5][0];
                xh[n][2][1] += xh[n][5][1];
                xh[n][5] = [0.0, 0.0];
            }
        }
    }

    fn hybrid_synthesis(&self, x: &mut XBuf, xh: &[[Qmf; 32]; FL], use34: bool) {
        let res34: [u8; 5] = [12, 8, 4, 4, 4];
        let res20: [u8; 3] = [8, 2, 2];
        let qmf_bands = if use34 { 5 } else { 3 };
        let mut offset = 0usize;
        for band in 0..qmf_bands {
            let res = if use34 { res34[band] } else { res20[band] };
            for n in 0..FL {
                x[n][band] = [0.0, 0.0];
                for k in 0..usize::from(res) {
                    x[n][band][0] += xh[n][offset + k][0];
                    x[n][band][1] += xh[n][offset + k][1];
                }
            }
            offset += usize::from(res);
        }
    }

    /// 원본 `ps_decorrelate`
    fn decorrelate(&mut self, xl: &XBuf, xr: &mut XBuf, xhl: &[[Qmf; 32]; FL], xhr: &mut [[Qmf; 32]; FL]) {
        let use34 = self.use34hybrid_bands != 0;
        let mut p = [[0.0f32; 34]; 32];
        let mut g_transient_ratio = [[0.0f32; 34]; 32];
        let bp0 = usize::from(self.border_position[0]);
        let bpn = usize::from(self.border_position[usize::from(self.num_env)]);
        let ngroups = usize::from(self.num_groups);
        let nhyb = usize::from(self.num_hybrid_groups);
        for gr in 0..ngroups {
            let bk = usize::from(!NEGATE_IPD_MASK & self.map_group2bk(gr));
            let maxsb = if gr < nhyb { self.group_border(gr) + 1 } else { self.group_border(gr + 1) };
            for sb in self.group_border(gr)..maxsb {
                for n in bp0..bpn {
                    let input_left = if gr < nhyb { xhl[n][sb] } else { xl[n][sb] };
                    p[n][bk] += input_left[0] * input_left[0] + input_left[1] * input_left[1];
                }
            }
        }
        for bk in 0..usize::from(self.nr_par_bands) {
            for n in bp0..bpn {
                let gamma: f32 = 1.5;
                self.p_peak_decay_nrg[bk] *= self.alpha_decay;
                if self.p_peak_decay_nrg[bk] < p[n][bk] {
                    self.p_peak_decay_nrg[bk] = p[n][bk];
                }
                let mut p_smooth = self.p_smooth_peak_decay_diff_nrg_prev[bk];
                p_smooth += (self.p_peak_decay_nrg[bk] - p[n][bk] - self.p_smooth_peak_decay_diff_nrg_prev[bk]) * self.alpha_smooth;
                self.p_smooth_peak_decay_diff_nrg_prev[bk] = p_smooth;
                let mut nrg = self.p_prev[bk];
                nrg += (p[n][bk] - self.p_prev[bk]) * self.alpha_smooth;
                self.p_prev[bk] = nrg;
                if p_smooth * gamma <= nrg {
                    g_transient_ratio[n][bk] = 1.0;
                } else {
                    g_transient_ratio[n][bk] = nrg / (p_smooth * gamma);
                }
            }
        }
        let mut temp_delay: u8 = 0;
        let mut temp_delay_ser = [0u8; NO_ALLPASS_LINKS];
        for gr in 0..ngroups {
            let maxsb = if gr < nhyb { self.group_border(gr) + 1 } else { self.group_border(gr + 1) };
            for sb in self.group_border(gr)..maxsb {
                let g_decay_slope: f32;
                if gr < nhyb || sb <= usize::from(self.decay_cutoff) {
                    g_decay_slope = 1.0;
                } else {
                    let decay = (i32::from(self.decay_cutoff) - sb as i32) as i8;
                    if decay <= -20 {
                        g_decay_slope = 0.0;
                    } else {
                        g_decay_slope = 1.0f32 + (0.05f64 as f32) * f32::from(decay);
                    }
                }
                let mut g_decay_slope_filt = [0.0f32; NO_ALLPASS_LINKS];
                for n in 0..NO_ALLPASS_LINKS {
                    g_decay_slope_filt[n] = g_decay_slope * tf(FILTER_A[n]);
                }
                temp_delay = self.saved_delay;
                temp_delay_ser = self.delay_buf_index_ser;
                for n in bp0..bpn {
                    let input_left = if gr < nhyb { xhl[n][sb] } else { xl[n][sb] };
                    let mut r0: Qmf;
                    if sb > usize::from(self.nr_allpass_bands) && gr >= nhyb {
                        let di = usize::from(self.delay_buf_index_delay[sb]);
                        let tmp = self.delay_qmf[di][sb];
                        r0 = tmp;
                        self.delay_qmf[di][sb] = input_left;
                    } else {
                        let tmp0: Qmf;
                        let phi: Qmf;
                        if gr < nhyb {
                            tmp0 = self.delay_subqmf[usize::from(temp_delay)][sb];
                            self.delay_subqmf[usize::from(temp_delay)][sb] = input_left;
                            phi = if use34 { [tf(PHI_FRACT_SUBQMF34[2 * sb]), tf(PHI_FRACT_SUBQMF34[2 * sb + 1])] } else { [tf(PHI_FRACT_SUBQMF20[2 * sb]), tf(PHI_FRACT_SUBQMF20[2 * sb + 1])] };
                        } else {
                            tmp0 = self.delay_qmf[usize::from(temp_delay)][sb];
                            self.delay_qmf[usize::from(temp_delay)][sb] = input_left;
                            phi = [tf(PHI_FRACT_QMF[2 * sb]), tf(PHI_FRACT_QMF[2 * sb + 1])];
                        }
                        let mut tmp: Qmf = [tmp0[0] * phi[0] + tmp0[1] * phi[1], tmp0[1] * phi[0] - tmp0[0] * phi[1]];
                        r0 = tmp;
                        for m in 0..NO_ALLPASS_LINKS {
                            let tdm = usize::from(temp_delay_ser[m]);
                            let tmp0b: Qmf;
                            let qa: Qmf;
                            if gr < nhyb {
                                tmp0b = self.delay_subqmf_ser[m][tdm][sb];
                                qa = if use34 {
                                    [tf(Q_FRACT_ALLPASS_SUBQMF34[(sb * 3 + m) * 2]), tf(Q_FRACT_ALLPASS_SUBQMF34[(sb * 3 + m) * 2 + 1])]
                                } else {
                                    [tf(Q_FRACT_ALLPASS_SUBQMF20[(sb * 3 + m) * 2]), tf(Q_FRACT_ALLPASS_SUBQMF20[(sb * 3 + m) * 2 + 1])]
                                };
                            } else {
                                tmp0b = self.delay_qmf_ser[m][tdm][sb];
                                qa = [tf(Q_FRACT_ALLPASS_QMF[(sb * 3 + m) * 2]), tf(Q_FRACT_ALLPASS_QMF[(sb * 3 + m) * 2 + 1])];
                            }
                            tmp = [tmp0b[0] * qa[0] + tmp0b[1] * qa[1], tmp0b[1] * qa[0] - tmp0b[0] * qa[1]];
                            tmp[0] += -(g_decay_slope_filt[m] * r0[0]);
                            tmp[1] += -(g_decay_slope_filt[m] * r0[1]);
                            let tmp2: Qmf = [r0[0] + g_decay_slope_filt[m] * tmp[0], r0[1] + g_decay_slope_filt[m] * tmp[1]];
                            if gr < nhyb {
                                self.delay_subqmf_ser[m][tdm][sb] = tmp2;
                            } else {
                                self.delay_qmf_ser[m][tdm][sb] = tmp2;
                            }
                            r0 = tmp;
                        }
                    }
                    let bk = usize::from(!NEGATE_IPD_MASK & self.map_group2bk(gr));
                    r0[0] = g_transient_ratio[n][bk] * r0[0];
                    r0[1] = g_transient_ratio[n][bk] * r0[1];
                    if gr < nhyb {
                        xhr[n][sb] = r0;
                    } else {
                        xr[n][sb] = r0;
                    }
                    temp_delay += 1;
                    if temp_delay >= 2 {
                        temp_delay = 0;
                    }
                    if sb > usize::from(self.nr_allpass_bands) && gr >= nhyb {
                        self.delay_buf_index_delay[sb] += 1;
                        if self.delay_buf_index_delay[sb] >= self.delay_d[sb] {
                            self.delay_buf_index_delay[sb] = 0;
                        }
                    }
                    for m in 0..NO_ALLPASS_LINKS {
                        temp_delay_ser[m] += 1;
                        if temp_delay_ser[m] >= self.num_sample_delay_ser[m] {
                            temp_delay_ser[m] = 0;
                        }
                    }
                }
            }
        }
        self.saved_delay = temp_delay;
        self.delay_buf_index_ser = temp_delay_ser;
    }

    /// 원본 `ps_mix_phase`
    fn mix_phase(&mut self, xl: &mut XBuf, xr: &mut XBuf, xhl: &mut [[Qmf; 32]; FL], xhr: &mut [[Qmf; 32]; FL]) {
        let c = |v: f64| v as f32;
        let (no_iid_steps, fine): (i32, bool) = if self.iid_mode >= 3 { (15, true) } else { (7, false) };
        let nr_ipdopd_par: u8 = if self.ipd_mode == 0 || self.ipd_mode == 3 { 11 } else { self.nr_ipdopd_par };
        let nhyb = usize::from(self.num_hybrid_groups);
        for gr in 0..usize::from(self.num_groups) {
            let bk = usize::from(!NEGATE_IPD_MASK & self.map_group2bk(gr));
            let maxsb = if gr < nhyb { self.group_border(gr) + 1 } else { self.group_border(gr + 1) };
            for env in 0..usize::from(self.num_env) {
                let mut abs_iid = i32::from(self.iid_index[env][bk]).unsigned_abs() as u8;
                if i32::from(self.iid_index[env][bk]) < -no_iid_steps {
                    self.iid_index[env][bk] = -no_iid_steps as i8;
                    abs_iid = no_iid_steps as u8;
                } else if i32::from(self.iid_index[env][bk]) > no_iid_steps {
                    self.iid_index[env][bk] = no_iid_steps as i8;
                    abs_iid = no_iid_steps as u8;
                }
                if self.icc_index[env][bk] < 0 {
                    self.icc_index[env][bk] = 0;
                } else if self.icc_index[env][bk] > 7 {
                    self.icc_index[env][bk] = 7;
                }
                let iid = i32::from(self.iid_index[env][bk]);
                let icc = self.icc_index[env][bk] as usize;
                let ai = usize::from(abs_iid);
                let (mut h11, mut h12, mut h21, mut h22): (Qmf, Qmf, Qmf, Qmf) = ([0.0; 2], [0.0; 2], [0.0; 2], [0.0; 2]);
                if self.icc_mode < 3 {
                    let sf = |i: i32| if fine { tf(SF_IID_FINE[i as usize]) } else { tf(SF_IID_NORMAL[i as usize]) };
                    let c_1 = sf(no_iid_steps + iid);
                    let c_2 = sf(no_iid_steps - iid);
                    let cosa = tf(COS_ALPHAS[icc]);
                    let sina = tf(SIN_ALPHAS[icc]);
                    let (cosb, sinb) = if fine { (tf(COS_BETAS_FINE[ai * 8 + icc]), tf(SIN_BETAS_FINE[ai * 8 + icc])) } else { (tf(COS_BETAS_NORMAL[ai * 8 + icc]), tf(SIN_BETAS_NORMAL[ai * 8 + icc])) };
                    let ab1 = cosb * cosa;
                    let ab2 = sinb * sina;
                    let ab3 = sinb * cosa;
                    let ab4 = cosb * sina;
                    h11[0] = c_2 * (ab1 - ab2);
                    h12[0] = c_1 * (ab1 + ab2);
                    h21[0] = c_2 * (ab3 + ab4);
                    h22[0] = c_1 * (ab3 - ab4);
                } else {
                    let sqrt2 = c(1.4142135623731);
                    let (cosa, sina, cosg, sing);
                    if fine {
                        cosa = tf(SINCOS_ALPHAS_B_FINE[((no_iid_steps + iid) as usize) * 8 + icc]);
                        sina = tf(SINCOS_ALPHAS_B_FINE[((30 - (no_iid_steps + iid)) as usize) * 8 + icc]);
                        cosg = tf(COS_GAMMAS_FINE[ai * 8 + icc]);
                        sing = tf(SIN_GAMMAS_FINE[ai * 8 + icc]);
                    } else {
                        cosa = tf(SINCOS_ALPHAS_B_NORMAL[((no_iid_steps + iid) as usize) * 8 + icc]);
                        sina = tf(SINCOS_ALPHAS_B_NORMAL[((14 - (no_iid_steps + iid)) as usize) * 8 + icc]);
                        cosg = tf(COS_GAMMAS_NORMAL[ai * 8 + icc]);
                        sing = tf(SIN_GAMMAS_NORMAL[ai * 8 + icc]);
                    }
                    h11[0] = sqrt2 * (cosa * cosg);
                    h12[0] = sqrt2 * (sina * cosg);
                    h21[0] = sqrt2 * (-cosa * sing);
                    h22[0] = sqrt2 * (sina * sing);
                }
                h11[1] = 0.0;
                h12[1] = 0.0;
                h21[1] = 0.0;
                h22[1] = 0.0;
                let ipdopd_on = self.enable_ipdopd != 0 && bk < usize::from(nr_ipdopd_par);
                if ipdopd_on {
                    let mut i = usize::from(self.phase_hist);
                    let mut temp_left: Qmf = [self.ipd_prev[bk][i][0] * c(0.25), self.ipd_prev[bk][i][1] * c(0.25)];
                    let mut temp_right: Qmf = [self.opd_prev[bk][i][0] * c(0.25), self.opd_prev[bk][i][1] * c(0.25)];
                    let ia = usize::from(i32::from(self.ipd_index[env][bk]).unsigned_abs() as u8);
                    let oa = usize::from(i32::from(self.opd_index[env][bk]).unsigned_abs() as u8);
                    self.ipd_prev[bk][i] = [tf(IPDOPD_COS_TAB[ia]), tf(IPDOPD_SIN_TAB[ia])];
                    self.opd_prev[bk][i] = [tf(IPDOPD_COS_TAB[oa]), tf(IPDOPD_SIN_TAB[oa])];
                    temp_left[0] += self.ipd_prev[bk][i][0];
                    temp_left[1] += self.ipd_prev[bk][i][1];
                    temp_right[0] += self.opd_prev[bk][i][0];
                    temp_right[1] += self.opd_prev[bk][i][1];
                    if i == 0 {
                        i = 2;
                    }
                    i -= 1;
                    temp_left[0] += self.ipd_prev[bk][i][0] * c(0.5);
                    temp_left[1] += self.ipd_prev[bk][i][1] * c(0.5);
                    temp_right[0] += self.opd_prev[bk][i][0] * c(0.5);
                    temp_right[1] += self.opd_prev[bk][i][1] * c(0.5);
                    let xy = magnitude_c(temp_right);
                    let pq = magnitude_c(temp_left);
                    let phase_left: Qmf = if xy != 0.0 { [temp_right[0] / xy, temp_right[1] / xy] } else { [0.0, 0.0] };
                    let xypq = xy * pq;
                    let phase_right: Qmf = if xypq != 0.0 {
                        let tmp1 = temp_right[0] * temp_left[0] + temp_right[1] * temp_left[1];
                        let tmp2 = temp_right[1] * temp_left[0] - temp_right[0] * temp_left[1];
                        [tmp1 / xypq, tmp2 / xypq]
                    } else {
                        [0.0, 0.0]
                    };
                    h11[1] = h11[0] * phase_left[1];
                    h12[1] = h12[0] * phase_right[1];
                    h21[1] = h21[0] * phase_left[1];
                    h22[1] = h22[0] * phase_right[1];
                    h11[0] *= phase_left[0];
                    h12[0] *= phase_right[0];
                    h21[0] *= phase_left[0];
                    h22[0] *= phase_right[0];
                }
                let l: f32 = (i32::from(self.border_position[env + 1]) - i32::from(self.border_position[env])) as f32;
                let mut dh11: Qmf = [(h11[0] - self.h11_prev[gr][0]) / l, 0.0];
                let mut dh12: Qmf = [(h12[0] - self.h12_prev[gr][0]) / l, 0.0];
                let mut dh21: Qmf = [(h21[0] - self.h21_prev[gr][0]) / l, 0.0];
                let mut dh22: Qmf = [(h22[0] - self.h22_prev[gr][0]) / l, 0.0];
                let mut hh11: Qmf = [self.h11_prev[gr][0], 0.0];
                let mut hh12: Qmf = [self.h12_prev[gr][0], 0.0];
                let mut hh21: Qmf = [self.h21_prev[gr][0], 0.0];
                let mut hh22: Qmf = [self.h22_prev[gr][0], 0.0];
                self.h11_prev[gr][0] = h11[0];
                self.h12_prev[gr][0] = h12[0];
                self.h21_prev[gr][0] = h21[0];
                self.h22_prev[gr][0] = h22[0];
                if ipdopd_on {
                    dh11[1] = (h11[1] - self.h11_prev[gr][1]) / l;
                    dh12[1] = (h12[1] - self.h12_prev[gr][1]) / l;
                    dh21[1] = (h21[1] - self.h21_prev[gr][1]) / l;
                    dh22[1] = (h22[1] - self.h22_prev[gr][1]) / l;
                    hh11[1] = self.h11_prev[gr][1];
                    hh12[1] = self.h12_prev[gr][1];
                    hh21[1] = self.h21_prev[gr][1];
                    hh22[1] = self.h22_prev[gr][1];
                    if NEGATE_IPD_MASK & self.map_group2bk(gr) != 0 {
                        dh11[1] = -dh11[1];
                        dh12[1] = -dh12[1];
                        dh21[1] = -dh21[1];
                        dh22[1] = -dh22[1];
                        hh11[1] = -hh11[1];
                        hh12[1] = -hh12[1];
                        hh21[1] = -hh21[1];
                        hh22[1] = -hh22[1];
                    }
                    self.h11_prev[gr][1] = h11[1];
                    self.h12_prev[gr][1] = h12[1];
                    self.h21_prev[gr][1] = h21[1];
                    self.h22_prev[gr][1] = h22[1];
                }
                for n in usize::from(self.border_position[env])..usize::from(self.border_position[env + 1]) {
                    hh11[0] += dh11[0];
                    hh12[0] += dh12[0];
                    hh21[0] += dh21[0];
                    hh22[0] += dh22[0];
                    if ipdopd_on {
                        hh11[1] += dh11[1];
                        hh12[1] += dh12[1];
                        hh21[1] += dh21[1];
                        hh22[1] += dh22[1];
                    }
                    for sb in self.group_border(gr)..maxsb {
                        let (in_left, in_right): (Qmf, Qmf) = if gr < nhyb { (xhl[n][sb], xhr[n][sb]) } else { (xl[n][sb], xr[n][sb]) };
                        let mut tl: Qmf = [hh11[0] * in_left[0] + hh21[0] * in_right[0], hh11[0] * in_left[1] + hh21[0] * in_right[1]];
                        let mut tr: Qmf = [hh12[0] * in_left[0] + hh22[0] * in_right[0], hh12[0] * in_left[1] + hh22[0] * in_right[1]];
                        if ipdopd_on {
                            tl[0] -= hh11[1] * in_left[1] + hh21[1] * in_right[1];
                            tl[1] += hh11[1] * in_left[0] + hh21[1] * in_right[0];
                            tr[0] -= hh12[1] * in_left[1] + hh22[1] * in_right[1];
                            tr[1] += hh12[1] * in_left[0] + hh22[1] * in_right[0];
                        }
                        if gr < nhyb {
                            xhl[n][sb] = tl;
                            xhr[n][sb] = tr;
                        } else {
                            xl[n][sb] = tl;
                            xr[n][sb] = tr;
                        }
                    }
                }
                self.phase_hist += 1;
                if self.phase_hist == 2 {
                    self.phase_hist = 0;
                }
            }
        }
    }

    /// 원본 `ps_decode`: `xl` = SBR 이 만든 왼쪽(모노) QMF 행렬 → 왼쪽·오른쪽
    pub fn decode(&mut self, xl: &mut XBuf, xr: &mut XBuf) {
        let mut xhl = [[[0.0f32; 2]; 32]; FL];
        let mut xhr = [[[0.0f32; 2]; 32]; FL];
        self.data_decode();
        if self.use34hybrid_bands != 0 {
            self.num_groups = 32 + 18;
            self.num_hybrid_groups = 32;
            self.nr_par_bands = 34;
            self.decay_cutoff = 5;
        } else {
            self.num_groups = 10 + 12;
            self.num_hybrid_groups = 10;
            self.nr_par_bands = 20;
            self.decay_cutoff = 3;
        }
        let use34 = self.use34hybrid_bands != 0;
        self.hybrid_analysis(xl, &mut xhl, use34);
        self.decorrelate(xl, xr, &xhl, &mut xhr);
        self.mix_phase(xl, xr, &mut xhl, &mut xhr);
        self.hybrid_synthesis(xl, &xhl, use34);
        self.hybrid_synthesis(xr, &xhr, use34);
    }
}


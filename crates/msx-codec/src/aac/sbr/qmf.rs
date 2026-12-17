// made in Kim.T.W. 수정일 : 2026-11-29
//! SBR QMF 분석·합성 필터 뱅크(`sbr_qmf.c`)와 DCT-IV 핵(`sbr_dct.c`, 비 저전력판)

use super::dct::{dct4_32, dst4_32};
use super::tables::*;
use super::*;

fn tf(u: u32) -> f32 {
    f32::from_bits(u)
}

// ---- FFT 와 DCT-IV 핵 (원본 `fft_dif`, `dct4_kernel`) ----

fn fft_dif(re: &mut [f32; 32], im: &mut [f32; 32]) {
    const N: usize = 32;
    let war = |i: usize| tf(W_ARRAY_REAL[i]);
    let wai = |i: usize| tf(W_ARRAY_IMAG[i]);
    // 1단
    for i in 0..16 {
        let mut p1r = re[i];
        let mut p1i = im[i];
        let i2 = i + 16;
        let p2r = re[i2];
        let p2i = im[i2];
        let (wr, wi) = (war(i), wai(i));
        p1r -= p2r;
        p1i -= p2i;
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r * wr - p1i * wi;
        im[i2] = p1r * wi + p1i * wr;
    }
    // 2단
    let mut w_index = 0;
    for j in 0..8 {
        let (wr, wi) = (war(w_index), wai(w_index));
        let i = j;
        let mut p1r = re[i];
        let mut p1i = im[i];
        let i2 = i + 8;
        let p2r = re[i2];
        let p2i = im[i2];
        p1r -= p2r;
        p1i -= p2i;
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r * wr - p1i * wi;
        im[i2] = p1r * wi + p1i * wr;
        let i = j + 16;
        let mut p1r = re[i];
        let mut p1i = im[i];
        let i2 = i + 8;
        let p2r = re[i2];
        let p2i = im[i2];
        p1r -= p2r;
        p1i -= p2i;
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r * wr - p1i * wi;
        im[i2] = p1r * wi + p1i * wr;
        w_index += 2;
    }
    // 3단
    let mut i = 0;
    while i < N {
        let i2 = i + 4;
        let p1r = re[i];
        let p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r - p2r;
        im[i2] = p1i - p2i;
        i += 8;
    }
    let wr = war(4);
    let mut i = 1;
    while i < N {
        let i2 = i + 4;
        let mut p1r = re[i];
        let mut p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        p1r -= p2r;
        p1i -= p2i;
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = (p1r + p1i) * wr;
        im[i2] = (p1i - p1r) * wr;
        i += 8;
    }
    let mut i = 2;
    while i < N {
        let i2 = i + 4;
        let p1r = re[i];
        let p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1i - p2i;
        im[i2] = p2r - p1r;
        i += 8;
    }
    let wr = war(12);
    let mut i = 3;
    while i < N {
        let i2 = i + 4;
        let mut p1r = re[i];
        let mut p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        p1r -= p2r;
        p1i -= p2i;
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = (p1r - p1i) * wr;
        im[i2] = (p1r + p1i) * wr;
        i += 8;
    }
    // 4단
    let mut i = 0;
    while i < N {
        let i2 = i + 2;
        let p1r = re[i];
        let p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r - p2r;
        im[i2] = p1i - p2i;
        i += 4;
    }
    let mut i = 1;
    while i < N {
        let i2 = i + 2;
        let p1r = re[i];
        let p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1i - p2i;
        im[i2] = p2r - p1r;
        i += 4;
    }
    // 5단
    let mut i = 0;
    while i < N {
        let i2 = i + 1;
        let p1r = re[i];
        let p1i = im[i];
        let p2r = re[i2];
        let p2i = im[i2];
        re[i] += p2r;
        im[i] += p2i;
        re[i2] = p1r - p2r;
        im[i2] = p1i - p2i;
        i += 2;
    }
}

// QMF 창 곱·합의 항 표 (msx_simd::aac::qmf_win — 항마다 v 의 시작 칸과 QMF_C 의 시작 칸)
const ANA_V: [usize; 5] = [0, 64, 128, 192, 256];
const ANA_C: [usize; 5] = [0, 128, 256, 384, 512];
const S32_V: [usize; 10] = [0, 96, 128, 224, 256, 352, 384, 480, 512, 608];
const S32_C: [usize; 10] = [0, 64, 128, 192, 256, 320, 384, 448, 512, 576];
const S64_V: [usize; 10] = [0, 192, 256, 448, 512, 704, 768, 960, 1024, 1216];
const S64_C: [usize; 10] = [0, 64, 128, 192, 256, 320, 384, 448, 512, 576];

const BIT_REV: [u8; 32] = [0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22, 14, 30, 1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31];

/// 원본 `dct4_kernel` (크기 64 전용)
fn dct4_kernel(in_real: &mut [f32; 32], in_imag: &mut [f32; 32], out_real: &mut [f32; 32], out_imag: &mut [f32; 32]) {
    let t = |i: usize| tf(DCT4_64_TAB[i]);
    for i in 0..32 {
        let x_re = in_real[i];
        let x_im = in_imag[i];
        let tmp = (x_re + x_im) * t(i);
        in_real[i] = x_im * t(i + 64) + tmp;
        in_imag[i] = x_re * t(i + 32) + tmp;
    }
    fft_dif(in_real, in_imag);
    for i in 0..16 {
        let i_rev = usize::from(BIT_REV[i]);
        let x_re = in_real[i_rev];
        let x_im = in_imag[i_rev];
        let tmp = (x_re + x_im) * t(i + 3 * 32);
        out_real[i] = x_im * t(i + 5 * 32) + tmp;
        out_imag[i] = x_re * t(i + 4 * 32) + tmp;
    }
    out_imag[16] = (in_imag[1] - in_real[1]) * t(16 + 3 * 32);
    out_real[16] = (in_real[1] + in_imag[1]) * t(16 + 3 * 32);
    for i in 17..32 {
        let i_rev = usize::from(BIT_REV[i]);
        let x_re = in_real[i_rev];
        let x_im = in_imag[i_rev];
        let tmp = (x_re + x_im) * t(i + 3 * 32);
        out_real[i] = x_im * t(i + 5 * 32) + tmp;
        out_imag[i] = x_re * t(i + 4 * 32) + tmp;
    }
}

/// 원본 `sbr_qmf_analysis_32`: `input` 1024 표본 → `x[l + offset]`
pub(super) fn analysis_32(sbr: &mut Sbr, ch: usize, input: &[f32], x: &mut XBuf, offset: u8, kx: u8) {
    let mut u = [0.0f32; 64];
    let mut in_real = [0.0f32; 32];
    let mut in_imag = [0.0f32; 32];
    let mut out_real = [0.0f32; 32];
    let mut out_imag = [0.0f32; 32];
    let mut inp = 0usize;
    let qa = &mut sbr.qmfa[ch];
    for l in 0..usize::from(sbr.num_time_slots_rate) {
        let xi = qa.x_index as usize;
        for n in (0..32usize).rev() {
            let v = input.get(inp).copied().unwrap_or(0.0);
            inp += 1;
            qa.x[xi + n] = v;
            qa.x[xi + n + 320] = v;
        }
        msx_simd::aac::qmf_win(&qa.x[xi..], &QMF_C, &ANA_V, &ANA_C, 2, &mut u);
        qa.x_index -= 32;
        if qa.x_index < 0 {
            qa.x_index = 320 - 32;
        }
        in_imag[31] = u[1];
        in_real[0] = u[0];
        for n in 1..31usize {
            in_imag[31 - n] = u[n + 1];
            in_real[n] = -u[64 - n];
        }
        in_imag[0] = u[32];
        in_real[31] = -u[33];
        dct4_kernel(&mut in_real, &mut in_imag, &mut out_real, &mut out_imag);
        let row = &mut x[l + usize::from(offset)];
        for n in 0..16usize {
            if 2 * n + 1 < usize::from(kx) {
                row[2 * n] = [2.0 * out_real[n], 2.0 * out_imag[n]];
                row[2 * n + 1] = [-2.0 * out_imag[31 - n], -2.0 * out_real[31 - n]];
            } else {
                if 2 * n < usize::from(kx) {
                    row[2 * n] = [2.0 * out_real[n], 2.0 * out_imag[n]];
                } else {
                    row[2 * n] = [0.0, 0.0];
                }
                row[2 * n + 1] = [0.0, 0.0];
            }
        }
    }
}

/// 원본 `sbr_qmf_synthesis_32` (코어 샘플율 > 24 kHz 일 때: 출력 길이 그대로)
pub(super) fn synthesis_32(sbr: &mut Sbr, ch: usize, x: &XBuf, output: &mut [f32]) {
    let mut x1 = [0.0f32; 32];
    let mut x2 = [0.0f32; 32];
    let scale: f32 = 1.0f32 / 64.0f32;
    let mut out = 0usize;
    let qs = &mut sbr.qmfs[ch];
    for l in 0..usize::from(sbr.num_time_slots_rate) {
        for k in 0..32usize {
            let (pr, pi) = (tf(QMF32_PRE_TWIDDLE[2 * k]), tf(QMF32_PRE_TWIDDLE[2 * k + 1]));
            x1[k] = x[l][k][0] * pr - x[l][k][1] * pi;
            x2[k] = x[l][k][1] * pr + x[l][k][0] * pi;
            x1[k] *= scale;
            x2[k] *= scale;
        }
        let t1 = x1;
        dct4_32(&mut x1, &t1);
        let t2 = x2;
        dst4_32(&mut x2, &t2);
        let vi = qs.v_index as usize;
        for n in 0..32usize {
            let a = -x1[n] + x2[n];
            qs.v[vi + n] = a;
            qs.v[vi + 640 + n] = a;
            let b = x1[n] + x2[n];
            qs.v[vi + 63 - n] = b;
            qs.v[vi + 640 + 63 - n] = b;
        }
        msx_simd::aac::qmf_win(&qs.v[vi..], &QMF_C, &S32_V, &S32_C, 2, &mut output[out..out + 32]);
        out += 32;
        qs.v_index -= 64;
        if qs.v_index < 0 {
            qs.v_index = 640 - 64;
        }
    }
}

/// 원본 `sbr_qmf_synthesis_64`
pub(super) fn synthesis_64(sbr: &mut Sbr, ch: usize, x: &XBuf, output: &mut [f32]) {
    let mut in_real1 = [0.0f32; 32];
    let mut in_imag1 = [0.0f32; 32];
    let mut out_real1 = [0.0f32; 32];
    let mut out_imag1 = [0.0f32; 32];
    let mut in_real2 = [0.0f32; 32];
    let mut in_imag2 = [0.0f32; 32];
    let mut out_real2 = [0.0f32; 32];
    let mut out_imag2 = [0.0f32; 32];
    let scale: f32 = 1.0f32 / 64.0f32;
    let mut out = 0usize;
    let qs = &mut sbr.qmfs[ch];
    for l in 0..usize::from(sbr.num_time_slots_rate) {
        let px = &x[l];
        in_imag1[31] = scale * px[1][0];
        in_real1[0] = scale * px[0][0];
        in_imag2[31] = scale * px[62][1];
        in_real2[0] = scale * px[63][1];
        for k in 1..31usize {
            in_imag1[31 - k] = scale * px[2 * k + 1][0];
            in_real1[k] = scale * px[2 * k][0];
            in_imag2[31 - k] = scale * px[63 - (2 * k + 1)][1];
            in_real2[k] = scale * px[63 - 2 * k][1];
        }
        in_imag1[0] = scale * px[63][0];
        in_real1[31] = scale * px[62][0];
        in_imag2[0] = scale * px[0][1];
        in_real2[31] = scale * px[1][1];
        dct4_kernel(&mut in_real1, &mut in_imag1, &mut out_real1, &mut out_imag1);
        dct4_kernel(&mut in_real2, &mut in_imag2, &mut out_real2, &mut out_imag2);
        let b = qs.v_index as usize;
        for n in 0..32usize {
            let a = out_real2[n] - out_real1[n];
            qs.v[b + 2 * n] = a;
            qs.v[b + 1280 + 2 * n] = a;
            let a = out_real2[n] + out_real1[n];
            qs.v[b + 127 - 2 * n] = a;
            qs.v[b + 1280 + 127 - 2 * n] = a;
            let a = out_imag2[31 - n] + out_imag1[31 - n];
            qs.v[b + 2 * n + 1] = a;
            qs.v[b + 1280 + 2 * n + 1] = a;
            let a = out_imag2[31 - n] - out_imag1[31 - n];
            qs.v[b + 127 - (2 * n + 1)] = a;
            qs.v[b + 1280 + 127 - (2 * n + 1)] = a;
        }
        msx_simd::aac::qmf_win(&qs.v[b..], &QMF_C, &S64_V, &S64_C, 1, &mut output[out..out + 64]);
        out += 64;
        qs.v_index -= 128;
        if qs.v_index < 0 {
            qs.v_index = 1280 - 128;
        }
    }
}

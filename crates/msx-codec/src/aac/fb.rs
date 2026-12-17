// made in Kim.T.W. 수정일 : 2026-12-07
//! 필터뱅크: 역 MDCT·복소 FFT·창 겹치기 (faad2 `filtbank.c`·`mdct.c`·`cfft.c`, 부동소수점 빌드). 원본과 같은 연산 순서(`f32`)를 따른다.
//! FFT 의 radix-2·4 한 단은 `msx_simd::aac`(SSE2 어셈 — UEFI 소프트 플로트 회피)가 한다. FFT 는 이 디코더가 쓰는 두 크기(512·64 — 인수가 2·4 뿐)만 있고, 비틀림 값은 원본이 `cos`/`sin` 으로 계산한 것을 표로 넣었다.

use super::tables::*;

fn f(u: u32) -> f32 {
    f32::from_bits(u)
}

type Complex = [f32; 2];

/// 복소 곱 (원본 `ComplexMult`, 부동소수점 빌드)
fn complex_mult(x1: f32, x2: f32, c1: f32, c2: f32) -> (f32, f32) {
    (x1 * c1 + x2 * c2, x2 * c1 - x1 * c2)
}

// passf2pos·passf4pos 는 msx-simd 의 `aac` 커널(스칼라 판 = 옛 이 자리의 식 글자 그대로, SSE2 판은 비트까지 같음)
use msx_simd::aac::{passf2pos, passf4pos};

/// 복소 FFT(역방향, 원본 `cfftb`) 한 크기 분의 상태
pub struct Cfft {
    n: usize,
    ifac: [u16; 15],
    tab: [Complex; 512],
    n_tab: usize,
}

impl Cfft {
    fn new(n: usize) -> Self {
        let (src, ifac): (&[u32], [u16; 15]) = if n == 512 { (&CFFT_TAB_512, CFFT_IFAC_512) } else { (&CFFT_TAB_64, CFFT_IFAC_64) };
        let mut tab = [[0.0f32; 2]; 512];
        for i in 0..n {
            tab[i] = [f(src[2 * i]), f(src[2 * i + 1])];
        }
        Self { n, ifac, tab, n_tab: n }
    }

    /// 제자리 역방향 FFT (`work` 는 같은 길이의 작업 칸)
    pub fn cfftb(&self, c: &mut [Complex], ch: &mut [Complex]) {
        let n = self.n;
        let _ = self.n_tab;
        let nf = usize::from(self.ifac[1]);
        let mut na = 0usize;
        let mut l1 = 1usize;
        let mut iw = 0usize;
        for k1 in 2..=nf + 1 {
            let ip = usize::from(self.ifac[k1]);
            let l2 = ip * l1;
            let ido = n / l2;
            match ip {
                4 => {
                    let ix2 = iw + ido;
                    let ix3 = ix2 + ido;
                    let (w1, w2, w3) = (&self.tab[iw..], &self.tab[ix2..], &self.tab[ix3..]);
                    if na == 0 {
                        passf4pos(ido, l1, c, ch, w1, w2, w3);
                    } else {
                        passf4pos(ido, l1, ch, c, w1, w2, w3);
                    }
                    na = 1 - na;
                }
                2 => {
                    let w = &self.tab[iw..];
                    if na == 0 {
                        passf2pos(ido, l1, c, ch, w);
                    } else {
                        passf2pos(ido, l1, ch, c, w);
                    }
                    na = 1 - na;
                }
                _ => {}
            }
            l1 = l2;
            iw += (ip - 1) * ido;
        }
        if na != 0 {
            c[..n].copy_from_slice(&ch[..n]);
        }
    }
}

/// 역 MDCT 한 크기 분 (원본 `mdct_info`): `n` = 2048 또는 256
pub struct Mdct {
    n: usize,
    cfft: Cfft,
}

impl Mdct {
    fn new(n: usize) -> Self {
        Self { n, cfft: Cfft::new(n / 4) }
    }

    fn sincos(&self, k: usize) -> (f32, f32) {
        if self.n == 2048 { (f(MDCT_TAB_2048[2 * k]), f(MDCT_TAB_2048[2 * k + 1])) } else { (f(MDCT_TAB_256[2 * k]), f(MDCT_TAB_256[2 * k + 1])) }
    }

    /// 원본 `faad_imdct`: `x_in` 의 N/2 개를 N 개 `x_out` 으로
    pub fn imdct(&self, x_in: &[f32], x_out: &mut [f32]) {
        let n = self.n;
        let n2 = n >> 1;
        let n4 = n >> 2;
        let n8 = n >> 3;
        let mut z1 = [[0.0f32; 2]; 512];
        let mut work = [[0.0f32; 2]; 512];
        for k in 0..n4 {
            let (sc_r, sc_i) = self.sincos(k);
            let (a, b) = complex_mult(x_in[2 * k], x_in[n2 - 1 - 2 * k], sc_r, sc_i);
            z1[k][1] = a;
            z1[k][0] = b;
        }
        self.cfft.cfftb(&mut z1[..n4], &mut work[..n4]);
        for k in 0..n4 {
            let (xr, xi) = (z1[k][0], z1[k][1]);
            let (sc_r, sc_i) = self.sincos(k);
            let (a, b) = complex_mult(xi, xr, sc_r, sc_i);
            z1[k][1] = a;
            z1[k][0] = b;
        }
        let re = |i: usize| z1[i][0];
        let im = |i: usize| z1[i][1];
        let mut k = 0;
        while k < n8 {
            x_out[2 * k] = im(n8 + k);
            x_out[2 + 2 * k] = im(n8 + 1 + k);
            x_out[1 + 2 * k] = -re(n8 - 1 - k);
            x_out[3 + 2 * k] = -re(n8 - 2 - k);
            x_out[n4 + 2 * k] = re(k);
            x_out[n4 + 2 + 2 * k] = re(1 + k);
            x_out[n4 + 1 + 2 * k] = -im(n4 - 1 - k);
            x_out[n4 + 3 + 2 * k] = -im(n4 - 2 - k);
            x_out[n2 + 2 * k] = re(n8 + k);
            x_out[n2 + 2 + 2 * k] = re(n8 + 1 + k);
            x_out[n2 + 1 + 2 * k] = -im(n8 - 1 - k);
            x_out[n2 + 3 + 2 * k] = -im(n8 - 2 - k);
            x_out[n2 + n4 + 2 * k] = -im(k);
            x_out[n2 + n4 + 2 + 2 * k] = -im(1 + k);
            x_out[n2 + n4 + 1 + 2 * k] = re(n4 - 1 - k);
            x_out[n2 + n4 + 3 + 2 * k] = re(n4 - 2 - k);
            k += 2;
        }
    }
}

pub const ONLY_LONG_SEQUENCE: u8 = 0;
pub const LONG_START_SEQUENCE: u8 = 1;
pub const EIGHT_SHORT_SEQUENCE: u8 = 2;

/// 필터뱅크 (원본 `fb_info`, 프레임 길이 1024 고정)
pub struct FilterBank {
    mdct256: Mdct,
    mdct2048: Mdct,
}

impl Default for FilterBank {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterBank {
    pub fn new() -> Self {
        Self { mdct256: Mdct::new(256), mdct2048: Mdct::new(2048) }
    }

    fn long_window(shape: u8, i: usize) -> f32 {
        f(if shape == 0 { SINE_LONG_1024[i] } else { KBD_LONG_1024[i] })
    }

    fn short_window(shape: u8, i: usize) -> f32 {
        f(if shape == 0 { SINE_SHORT_128[i] } else { KBD_SHORT_128[i] })
    }

    /// 주파수 → 시간 한 프레임 (원본 `ifilter_bank`): `time_out` 1024 개, `overlap` 은 다음 프레임에 이어질 1024 개
    pub fn ifilter_bank(&self, window_sequence: u8, window_shape: u8, window_shape_prev: u8, freq_in: &[f32], time_out: &mut [f32], overlap: &mut [f32]) {
        let nlong = 1024usize;
        let nshort = nlong / 8;
        let trans = nshort / 2;
        let nflat_ls = (nlong - nshort) / 2;
        let mut tb = [0.0f32; 2 * 1024];
        let wl = |i: usize| Self::long_window(window_shape, i);
        let wlp = |i: usize| Self::long_window(window_shape_prev, i);
        let ws = |i: usize| Self::short_window(window_shape, i);
        let wsp = |i: usize| Self::short_window(window_shape_prev, i);
        match window_sequence {
            ONLY_LONG_SEQUENCE => {
                self.mdct2048.imdct(freq_in, &mut tb);
                for i in 0..nlong {
                    time_out[i] = overlap[i] + tb[i] * wlp(i);
                }
                for i in 0..nlong {
                    overlap[i] = tb[nlong + i] * wl(nlong - 1 - i);
                }
            }
            LONG_START_SEQUENCE => {
                self.mdct2048.imdct(freq_in, &mut tb);
                for i in 0..nlong {
                    time_out[i] = overlap[i] + tb[i] * wlp(i);
                }
                for i in 0..nflat_ls {
                    overlap[i] = tb[nlong + i];
                }
                for i in 0..nshort {
                    overlap[nflat_ls + i] = tb[nlong + nflat_ls + i] * ws(nshort - i - 1);
                }
                for i in 0..nflat_ls {
                    overlap[nflat_ls + nshort + i] = 0.0;
                }
            }
            EIGHT_SHORT_SEQUENCE => {
                for w in 0..8 {
                    self.mdct256.imdct(&freq_in[w * nshort..], &mut tb[2 * nshort * w..]);
                }
                for i in 0..nflat_ls {
                    time_out[i] = overlap[i];
                }
                for i in 0..nshort {
                    time_out[nflat_ls + i] = overlap[nflat_ls + i] + tb[nshort * 0 + i] * wsp(i);
                    time_out[nflat_ls + nshort + i] = overlap[nflat_ls + nshort + i] + tb[nshort * 1 + i] * ws(nshort - 1 - i) + tb[nshort * 2 + i] * ws(i);
                    time_out[nflat_ls + 2 * nshort + i] = overlap[nflat_ls + nshort * 2 + i] + tb[nshort * 3 + i] * ws(nshort - 1 - i) + tb[nshort * 4 + i] * ws(i);
                    time_out[nflat_ls + 3 * nshort + i] = overlap[nflat_ls + nshort * 3 + i] + tb[nshort * 5 + i] * ws(nshort - 1 - i) + tb[nshort * 6 + i] * ws(i);
                    if i < trans {
                        time_out[nflat_ls + 4 * nshort + i] = overlap[nflat_ls + nshort * 4 + i] + tb[nshort * 7 + i] * ws(nshort - 1 - i) + tb[nshort * 8 + i] * ws(i);
                    }
                }
                for i in 0..nshort {
                    if i >= trans {
                        overlap[nflat_ls + 4 * nshort + i - nlong] = tb[nshort * 7 + i] * ws(nshort - 1 - i) + tb[nshort * 8 + i] * ws(i);
                    }
                    overlap[nflat_ls + 5 * nshort + i - nlong] = tb[nshort * 9 + i] * ws(nshort - 1 - i) + tb[nshort * 10 + i] * ws(i);
                    overlap[nflat_ls + 6 * nshort + i - nlong] = tb[nshort * 11 + i] * ws(nshort - 1 - i) + tb[nshort * 12 + i] * ws(i);
                    overlap[nflat_ls + 7 * nshort + i - nlong] = tb[nshort * 13 + i] * ws(nshort - 1 - i) + tb[nshort * 14 + i] * ws(i);
                    overlap[nflat_ls + 8 * nshort + i - nlong] = tb[nshort * 15 + i] * ws(nshort - 1 - i);
                }
                for i in 0..nflat_ls {
                    overlap[nflat_ls + nshort + i] = 0.0;
                }
            }
            _ => {
                // LONG_STOP_SEQUENCE
                self.mdct2048.imdct(freq_in, &mut tb);
                for i in 0..nflat_ls {
                    time_out[i] = overlap[i];
                }
                for i in 0..nshort {
                    time_out[nflat_ls + i] = overlap[nflat_ls + i] + tb[nflat_ls + i] * wsp(i);
                }
                for i in 0..nflat_ls {
                    time_out[nflat_ls + nshort + i] = overlap[nflat_ls + nshort + i] + tb[nflat_ls + nshort + i];
                }
                for i in 0..nlong {
                    overlap[i] = tb[nlong + i] * wl(nlong - 1 - i);
                }
            }
        }
    }
}

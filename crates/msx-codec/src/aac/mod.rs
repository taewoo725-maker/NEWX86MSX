// made in Kim.T.W. 수정일 : 2026-11-28
//! AAC-LC 해독기 (9.0.23 `third_party/faad2` 의 부동소수점·LC 전용 빌드 이식, GPL-2.0-or-later — 원본 저작권 표시는 `ref/v9.0.23/.../faad2/COPYING`).
//! MP4 의 `AudioSpecificConfig` 로 열고 프레임(원시 데이터 블록)을 PCM 16비트로 푼다. SBR(HE-AAC)은 sbr 모듈, PS(HE-AACv2)는 아직 없다 — 개체 29·PS 신호는 거절한다.
//! 규칙은 원본과 같은 `f32` 연산 순서·같은 정수 연산이다. 원본이 배열 밖을 읽고 쓰는 잘못된 입력은 오류로 돌려준다.
//! 채널은 최대 10 개(원본 64)까지 담는다.

#![allow(clippy::needless_range_loop, clippy::too_many_arguments, clippy::collapsible_if, clippy::manual_range_contains, clippy::precedence, clippy::identity_op, clippy::if_same_then_else, clippy::erasing_op, clippy::manual_div_ceil, clippy::approx_constant, clippy::excessive_precision, clippy::wrong_self_convention, clippy::manual_memcpy, clippy::type_complexity, clippy::needless_late_init, clippy::manual_is_multiple_of, dead_code)]

mod fb;
mod sbr;
#[allow(clippy::all)]
mod tables;

use fb::*;
use tables::*;

const MAX_CH: usize = 10;
const MAX_SYN: usize = 48;
const INVALID_ELEMENT_ID: u8 = 255;
const FRAME: usize = 1024;
/// SBR 을 쓸 수 있는 채널 원소 수 (원본은 `MAX_SYNTAX_ELEMENTS` = 48; 메모리 때문에 줄임 — 그보다 뒤 원소의 SBR 은 오류 19)
const MAX_SBR: usize = 4;
const INVALID_SBR_ELEMENT: u8 = 255;

const ID_SCE: u8 = 0;
const ID_CPE: u8 = 1;
const ID_CCE: u8 = 2;
const ID_LFE: u8 = 3;
const ID_DSE: u8 = 4;
const ID_PCE: u8 = 5;
const ID_FIL: u8 = 6;
const ID_END: u8 = 7;

const ZERO_HCB: u8 = 0;
const FIRST_PAIR_HCB: u8 = 5;
const NOISE_HCB: u8 = 13;
const INTENSITY_HCB2: u8 = 14;
const INTENSITY_HCB: u8 = 15;

const MAX_SFB: usize = 51;

// ---- 비트 읽기 (원본 `bitfile`: 끝 너머는 0) ----

struct BitFile<'a> {
    d: &'a [u8],
    pos: u32,
    error: bool,
}

impl<'a> BitFile<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0, error: d.is_empty() }
    }
    fn showbits(&self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let byte = (self.pos >> 3) as usize;
        let mut v = 0u64;
        for i in 0..5 {
            v = (v << 8) | u64::from(self.d.get(byte + i).copied().unwrap_or(0));
        }
        let sh = 40 - (self.pos & 7) - n;
        ((v >> sh) & ((1u64 << n) - 1)) as u32
    }
    fn flushbits(&mut self, n: u32) {
        if !self.error {
            self.pos = self.pos.wrapping_add(n);
        }
    }
    fn getbits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let r = self.showbits(n);
        self.flushbits(n);
        r
    }
    fn get1bit(&mut self) -> u8 {
        self.getbits(1) as u8
    }
    fn byte_align(&mut self) {
        let rem = self.pos & 7;
        if rem != 0 {
            self.flushbits(8 - rem);
        }
    }
}

// ---- 구조 ----

#[derive(Clone, Copy)]
struct PulseInfo {
    number_pulse: u8,
    pulse_start_sfb: u8,
    pulse_offset: [u8; 4],
    pulse_amp: [u8; 4],
}

#[derive(Clone, Copy)]
struct TnsInfo {
    n_filt: [u8; 8],
    coef_res: [u8; 8],
    length: [[u8; 4]; 8],
    order: [[u8; 4]; 8],
    direction: [[u8; 4]; 8],
    coef_compress: [[u8; 4]; 8],
    coef: [[[u8; 32]; 4]; 8],
}

#[derive(Clone)]
struct IcStream {
    max_sfb: u8,
    global_gain: u8,
    num_swb: u8,
    num_window_groups: u8,
    num_windows: u8,
    window_sequence: u8,
    window_group_length: [u8; 8],
    window_shape: u8,
    scale_factor_grouping: u8,
    sect_sfb_offset: [[u16; 120]; 8],
    swb_offset: [u16; 52],
    swb_offset_max: u16,
    sect_cb: [[u8; 120]; 8],
    sect_start: [[u16; 120]; 8],
    sect_end: [[u16; 120]; 8],
    sfb_cb: [[u8; 120]; 8],
    num_sec: [u8; 8],
    scale_factors: [[i16; 51]; 8],
    ms_mask_present: u8,
    ms_used: [[u8; MAX_SFB]; 8],
    noise_used: u8,
    is_used: u8,
    pulse_data_present: u8,
    tns_data_present: u8,
    gain_control_data_present: u8,
    predictor_data_present: u8,
    pul: PulseInfo,
    tns: TnsInfo,
}

impl IcStream {
    fn new() -> Self {
        Self {
            max_sfb: 0,
            global_gain: 0,
            num_swb: 0,
            num_window_groups: 0,
            num_windows: 0,
            window_sequence: 0,
            window_group_length: [0; 8],
            window_shape: 0,
            scale_factor_grouping: 0,
            sect_sfb_offset: [[0; 120]; 8],
            swb_offset: [0; 52],
            swb_offset_max: 0,
            sect_cb: [[0; 120]; 8],
            sect_start: [[0; 120]; 8],
            sect_end: [[0; 120]; 8],
            sfb_cb: [[0; 120]; 8],
            num_sec: [0; 8],
            scale_factors: [[0; 51]; 8],
            ms_mask_present: 0,
            ms_used: [[0; MAX_SFB]; 8],
            noise_used: 0,
            is_used: 0,
            pulse_data_present: 0,
            tns_data_present: 0,
            gain_control_data_present: 0,
            predictor_data_present: 0,
            pul: PulseInfo { number_pulse: 0, pulse_start_sfb: 0, pulse_offset: [0; 4], pulse_amp: [0; 4] },
            tns: TnsInfo { n_filt: [0; 8], coef_res: [0; 8], length: [[0; 4]; 8], order: [[0; 4]; 8], direction: [[0; 4]; 8], coef_compress: [[0; 4]; 8], coef: [[[0; 32]; 4]; 8] },
        }
    }
}

struct Element {
    channel: u8,
    paired_channel: i16,
    common_window: u8,
}

#[derive(Clone)]
struct DrcInfo {
    present: u8,
    num_bands: u8,
    pce_instance_tag: u8,
    excluded_chns_present: u8,
    band_top: [u8; 17],
    prog_ref_level: u8,
    dyn_rng_sgn: [u8; 17],
    dyn_rng_ctl: [u8; 17],
    exclude_mask: [u8; 64],
    additional_excluded_chns: [u8; 64],
}

#[derive(Clone)]
struct ProgramConfig {
    channels: u8,
    num_front_channels: u8,
    num_side_channels: u8,
    num_back_channels: u8,
    num_lfe_channels: u8,
    sce_channel: [u8; 16],
    cpe_channel: [u8; 16],
}

#[derive(Clone, Copy)]
struct Ctx {
    sf_index: u8,
    object_type: u8,
}

// ---- 표 ----

const NUM_SWB_1024: [u8; 12] = [41, 41, 47, 49, 49, 51, 47, 47, 43, 43, 43, 40];
const NUM_SWB_128: [u8; 12] = [12, 12, 12, 14, 14, 14, 15, 15, 15, 15, 15, 15];

const SWB_1024_96: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144, 156, 172, 188, 212, 240, 276, 320, 384, 448, 512, 576, 640, 704, 768, 832, 896, 960, 1024];
const SWB_128_96: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 32, 40, 48, 64, 92, 128];
const SWB_1024_64: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 100, 112, 124, 140, 156, 172, 192, 216, 240, 268, 304, 344, 384, 424, 464, 504, 544, 584, 624, 664, 704, 744, 784, 824, 864, 904, 944, 984, 1024];
const SWB_128_64: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 32, 40, 48, 64, 92, 128];
const SWB_1024_48: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144, 160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640, 672, 704, 736, 768, 800, 832, 864, 896, 928, 1024];
const SWB_128_48: &[u16] = &[0, 4, 8, 12, 16, 20, 28, 36, 44, 56, 68, 80, 96, 112, 128];
const SWB_1024_32: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144, 160, 176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640, 672, 704, 736, 768, 800, 832, 864, 896, 928, 960, 992, 1024];
const SWB_1024_24: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124, 136, 148, 160, 172, 188, 204, 220, 240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552, 600, 652, 704, 768, 832, 896, 960, 1024];
const SWB_128_24: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128];
const SWB_1024_16: &[u16] = &[0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 100, 112, 124, 136, 148, 160, 172, 184, 196, 212, 228, 244, 260, 280, 300, 320, 344, 368, 396, 424, 456, 492, 532, 572, 616, 664, 716, 772, 832, 896, 960, 1024];
const SWB_128_16: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 60, 72, 88, 108, 128];
const SWB_1024_8: &[u16] = &[0, 12, 24, 36, 48, 60, 72, 84, 96, 108, 120, 132, 144, 156, 172, 188, 204, 220, 236, 252, 268, 288, 308, 328, 348, 372, 396, 420, 448, 476, 508, 544, 580, 620, 664, 712, 764, 820, 880, 944, 1024];
const SWB_128_8: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 60, 72, 88, 108, 128];

fn swb_1024(sf: usize) -> &'static [u16] {
    [SWB_1024_96, SWB_1024_96, SWB_1024_64, SWB_1024_48, SWB_1024_48, SWB_1024_32, SWB_1024_24, SWB_1024_24, SWB_1024_16, SWB_1024_16, SWB_1024_16, SWB_1024_8][sf]
}
fn swb_128(sf: usize) -> &'static [u16] {
    [SWB_128_96, SWB_128_96, SWB_128_64, SWB_128_48, SWB_128_48, SWB_128_48, SWB_128_24, SWB_128_24, SWB_128_16, SWB_128_16, SWB_128_16, SWB_128_8][sf]
}

fn get_sample_rate(sr_index: u8) -> u32 {
    const R: [u32; 12] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000];
    if sr_index < 12 { R[usize::from(sr_index)] } else { 0 }
}

fn max_tns_sfb(sr_index: u8, is_short: bool) -> u8 {
    const T: [[u8; 4]; 16] = [[31, 9, 28, 7], [31, 9, 28, 7], [34, 10, 27, 7], [40, 14, 26, 6], [42, 14, 26, 6], [51, 14, 26, 6], [46, 14, 29, 7], [46, 14, 29, 7], [42, 14, 23, 8], [42, 14, 23, 8], [42, 14, 23, 8], [39, 14, 19, 7], [39, 14, 19, 7], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]];
    T[(sr_index & 15) as usize][usize::from(is_short)]
}

/// 원본 빌드는 라이브러리 lrintf 대신 ((long)(f)) (0 쪽으로 자름)를 쓴다 (common.h 의 HAS_LRINTF 가 정의되지 않을 때).
fn lrintf(x: f32) -> i32 {
    x as i32
}

// ---- 잡다한 수학 (원본 `common.c` 의 faad_*) ----

fn floor_f64(x: f64) -> f64 {
    let t = x as i64 as f64;
    if t > x { t - 1.0 } else { t }
}

fn faad_exp2(e: f64) -> f64 {
    let n = floor_f64(e) as i32;
    let fr = e - f64::from(n);
    let x = fr * 0.693_147_180_559_945_3;
    let (mut t, mut r) = (1.0f64, 1.0f64);
    for i in 1..20 {
        t *= x / f64::from(i);
        r += t;
    }
    let mut n = n;
    while n > 0 {
        r *= 2.0;
        n -= 1;
    }
    while n < 0 {
        r *= 0.5;
        n += 1;
    }
    r
}

fn faad_pow_2(e: f64) -> f64 {
    faad_exp2(e)
}

fn faad_pow_half(e: f64) -> f64 {
    faad_exp2(-e)
}

fn faad_sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = if x > 1.0 { x } else { 1.0 };
    for _ in 0..40 {
        let n = 0.5 * (r + x / r);
        if n == r {
            break;
        }
        r = n;
    }
    r
}

const PARITY: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = ((i as u32).count_ones() & 1) as u8;
        i += 1;
    }
    t
};

fn ne_rng(r1: &mut u32, r2: &mut u32) -> u32 {
    let (mut t1, mut t2, t3, t4);
    t3 = *r1;
    t1 = t3;
    t4 = *r2;
    t2 = t4;
    t1 &= 0xF5;
    t2 >>= 25;
    t1 = u32::from(PARITY[t1 as usize]);
    t2 &= 0x63;
    t1 <<= 31;
    t2 = u32::from(PARITY[t2 as usize]);
    *r1 = (t3 >> 1) | t1;
    *r2 = t4.wrapping_add(t4) | t2;
    *r1 ^ *r2
}

// ---- 허프만 ----

fn huffman_scale_factor(ld: &mut BitFile<'_>) -> i8 {
    let mut offset = 0usize;
    while HCB_SF[offset][1] != 0 {
        let b = ld.get1bit() as usize;
        offset += HCB_SF[offset][b] as usize;
    }
    HCB_SF[offset][0] as i8
}

fn sign_bits(ld: &mut BitFile<'_>, sp: &mut [i16], len: usize) {
    for v in sp.iter_mut().take(len) {
        if *v != 0 && ld.get1bit() & 1 != 0 {
            *v = -*v;
        }
    }
}

fn getescape(ld: &mut BitFile<'_>, sp: &mut i16) -> u8 {
    let x = *sp;
    let neg;
    if x < 0 {
        if x != -16 {
            return 0;
        }
        neg = true;
    } else {
        if x != 16 {
            return 0;
        }
        neg = false;
    }
    let mut i = 4u32;
    while i < 16 {
        if ld.get1bit() == 0 {
            break;
        }
        i += 1;
    }
    if i >= 16 {
        return 10;
    }
    let off = ld.getbits(i) as i16;
    let mut j = off | (1i16 << i);
    if neg {
        j = -j;
    }
    *sp = j;
    0
}

fn two_step_quad(cb: u8, ld: &mut BitFile<'_>, sp: &mut [i16]) {
    let (root, table, root_bits): (&[(u8, u8)], &[(u8, i8, i8, i8, i8)], u32) = match cb {
        1 => (&HCB1_1, &HCB1_2, 5),
        2 => (&HCB2_1, &HCB2_2, 5),
        _ => (&HCB4_1, &HCB4_2, 5),
    };
    let cw = ld.showbits(root_bits) as usize;
    let mut offset = root[cw].0 as usize;
    let extra = u32::from(root[cw].1);
    if extra != 0 {
        ld.flushbits(root_bits);
        offset += ld.showbits(extra) as usize;
        ld.flushbits(u32::from(table[offset].0).wrapping_sub(root_bits));
    } else {
        ld.flushbits(u32::from(table[offset].0));
    }
    sp[0] = i16::from(table[offset].1);
    sp[1] = i16::from(table[offset].2);
    sp[2] = i16::from(table[offset].3);
    sp[3] = i16::from(table[offset].4);
}

fn two_step_pair(cb: u8, ld: &mut BitFile<'_>, sp: &mut [i16]) {
    let (root, table, root_bits): (&[(u8, u8)], &[(u8, i8, i8)], u32) = match cb {
        6 => (&HCB6_1, &HCB6_2, 5),
        8 => (&HCB8_1, &HCB8_2, 5),
        10 => (&HCB10_1, &HCB10_2, 6),
        _ => (&HCB11_1, &HCB11_2, 5),
    };
    let cw = ld.showbits(root_bits) as usize;
    let mut offset = root[cw].0 as usize;
    let extra = u32::from(root[cw].1);
    if extra != 0 {
        ld.flushbits(root_bits);
        offset += ld.showbits(extra) as usize;
        ld.flushbits(u32::from(table[offset].0).wrapping_sub(root_bits));
    } else {
        ld.flushbits(u32::from(table[offset].0));
    }
    sp[0] = i16::from(table[offset].1);
    sp[1] = i16::from(table[offset].2);
}

fn binary_quad(ld: &mut BitFile<'_>, sp: &mut [i16]) {
    let mut offset = 0usize;
    while HCB3[offset].0 == 0 {
        let b = ld.get1bit() as usize;
        offset = (offset as i32 + i32::from(HCB3[offset].1[b])) as usize;
    }
    for k in 0..4 {
        sp[k] = i16::from(HCB3[offset].1[k]);
    }
}

fn binary_pair(cb: u8, ld: &mut BitFile<'_>, sp: &mut [i16]) {
    let table: &[(u8, [i8; 2])] = match cb {
        5 => &HCB5,
        7 => &HCB7,
        _ => &HCB9,
    };
    let mut offset = 0usize;
    while table[offset].0 == 0 {
        let b = ld.get1bit() as usize;
        offset = (offset as i32 + i32::from(table[offset].1[b])) as usize;
    }
    sp[0] = i16::from(table[offset].1[0]);
    sp[1] = i16::from(table[offset].1[1]);
}

/// 스펙트럼 부호어 하나(4 또는 2 개 값)를 `sp` 에 푼다 (원본 `huffman_spectral_data`)
fn huffman_spectral_data(cb: u8, ld: &mut BitFile<'_>, sp: &mut [i16]) -> u8 {
    match cb {
        1 | 2 => two_step_quad(cb, ld, sp),
        3 => {
            binary_quad(ld, sp);
            sign_bits(ld, sp, 4);
        }
        4 => {
            two_step_quad(cb, ld, sp);
            sign_bits(ld, sp, 4);
        }
        5 => binary_pair(cb, ld, sp),
        6 => two_step_pair(cb, ld, sp),
        7 | 9 => {
            binary_pair(cb, ld, sp);
            sign_bits(ld, sp, 2);
        }
        8 | 10 => {
            two_step_pair(cb, ld, sp);
            sign_bits(ld, sp, 2);
        }
        11 => {
            two_step_pair(11, ld, sp);
            sign_bits(ld, sp, 2);
            let mut err = getescape(ld, &mut sp[0]);
            if err == 0 {
                err = getescape(ld, &mut sp[1]);
            }
            return err;
        }
        _ => return 11,
    }
    0
}

// ---- 구문 ----

fn window_grouping_info(ctx: Ctx, ics: &mut IcStream) -> u8 {
    let sf = ctx.sf_index;
    if sf >= 12 {
        return 32;
    }
    match ics.window_sequence {
        0 | 1 | 3 => {
            ics.num_windows = 1;
            ics.num_window_groups = 1;
            ics.window_group_length[0] = 1;
            ics.num_swb = NUM_SWB_1024[usize::from(sf)];
            if ics.max_sfb > ics.num_swb {
                return 32;
            }
            let tab = swb_1024(usize::from(sf));
            for i in 0..ics.num_swb as usize {
                ics.sect_sfb_offset[0][i] = tab[i];
                ics.swb_offset[i] = tab[i];
            }
            ics.sect_sfb_offset[0][usize::from(ics.num_swb)] = FRAME as u16;
            ics.swb_offset[usize::from(ics.num_swb)] = FRAME as u16;
            ics.swb_offset_max = FRAME as u16;
            if ics.num_swb > 0 && ics.swb_offset[usize::from(ics.num_swb)] < ics.swb_offset[usize::from(ics.num_swb) - 1] {
                return 32;
            }
            0
        }
        2 => {
            ics.num_windows = 8;
            ics.num_window_groups = 1;
            ics.window_group_length[0] = 1;
            ics.num_swb = NUM_SWB_128[usize::from(sf)];
            if ics.max_sfb > ics.num_swb {
                return 32;
            }
            let tab = swb_128(usize::from(sf));
            for i in 0..ics.num_swb as usize {
                ics.swb_offset[i] = tab[i];
            }
            ics.swb_offset[usize::from(ics.num_swb)] = (FRAME / 8) as u16;
            ics.swb_offset_max = (FRAME / 8) as u16;
            for i in 0..7 {
                if ics.scale_factor_grouping & (1 << (6 - i)) == 0 {
                    ics.num_window_groups += 1;
                    ics.window_group_length[usize::from(ics.num_window_groups) - 1] = 1;
                } else {
                    ics.window_group_length[usize::from(ics.num_window_groups) - 1] += 1;
                }
            }
            for g in 0..ics.num_window_groups as usize {
                let mut sect_sfb = 0usize;
                let mut offset = 0u16;
                for i in 0..ics.num_swb as usize {
                    let mut width = if i + 1 == usize::from(ics.num_swb) { (FRAME / 8) as u16 - tab[i] } else { tab[i + 1] - tab[i] };
                    width = width.wrapping_mul(u16::from(ics.window_group_length[g]));
                    ics.sect_sfb_offset[g][sect_sfb] = offset;
                    sect_sfb += 1;
                    offset = offset.wrapping_add(width);
                }
                ics.sect_sfb_offset[g][sect_sfb] = offset;
            }
            0
        }
        _ => 32,
    }
}

fn ics_info(ctx: Ctx, ics: &mut IcStream, ld: &mut BitFile<'_>) -> u8 {
    if ld.get1bit() != 0 {
        return 32;
    }
    ics.window_sequence = ld.getbits(2) as u8;
    ics.window_shape = ld.get1bit();
    if ics.window_sequence == 2 {
        ics.max_sfb = ld.getbits(4) as u8;
        ics.scale_factor_grouping = ld.getbits(7) as u8;
    } else {
        ics.max_sfb = ld.getbits(6) as u8;
    }
    let r = window_grouping_info(ctx, ics);
    if r > 0 {
        return r;
    }
    if ics.max_sfb > ics.num_swb {
        return 16;
    }
    if ics.window_sequence != 2 {
        ics.predictor_data_present = ld.get1bit();
        // (LC 에서는 예측 데이터를 읽지 않는다)
    }
    0
}

fn pulse_data(ics: &IcStream, pul: &mut PulseInfo, ld: &mut BitFile<'_>) -> u8 {
    pul.number_pulse = ld.getbits(2) as u8;
    pul.pulse_start_sfb = ld.getbits(6) as u8;
    if pul.pulse_start_sfb > ics.num_swb {
        return 16;
    }
    for i in 0..=usize::from(pul.number_pulse) {
        pul.pulse_offset[i] = ld.getbits(5) as u8;
        pul.pulse_amp[i] = ld.getbits(4) as u8;
    }
    0
}

fn pulse_decode(ics: &IcStream, spec: &mut [i16]) -> u8 {
    let pul = &ics.pul;
    let mut k = u32::from(ics.swb_offset[usize::from(pul.pulse_start_sfb)].min(ics.swb_offset_max));
    for i in 0..=usize::from(pul.number_pulse) {
        k += u32::from(pul.pulse_offset[i]);
        if k >= FRAME as u32 {
            return 15;
        }
        let amp = i16::from(pul.pulse_amp[i]);
        if spec[k as usize] > 0 {
            spec[k as usize] += amp;
        } else {
            spec[k as usize] -= amp;
        }
    }
    0
}

fn tns_data(ics: &IcStream, tns: &mut TnsInfo, ld: &mut BitFile<'_>) {
    let (mut n_filt_bits, mut length_bits, mut order_bits) = (2, 6, 5);
    if ics.window_sequence == 2 {
        n_filt_bits = 1;
        length_bits = 4;
        order_bits = 3;
    }
    for w in 0..ics.num_windows as usize {
        let mut start_coef_bits = 3u32;
        tns.n_filt[w] = ld.getbits(n_filt_bits) as u8;
        if tns.n_filt[w] != 0 {
            tns.coef_res[w] = ld.get1bit();
            if tns.coef_res[w] & 1 != 0 {
                start_coef_bits = 4;
            }
        }
        for filt in 0..tns.n_filt[w] as usize {
            tns.length[w][filt] = ld.getbits(length_bits) as u8;
            tns.order[w][filt] = ld.getbits(order_bits) as u8;
            if tns.order[w][filt] != 0 {
                tns.direction[w][filt] = ld.get1bit();
                tns.coef_compress[w][filt] = ld.get1bit();
                let coef_bits = start_coef_bits - u32::from(tns.coef_compress[w][filt]);
                for i in 0..tns.order[w][filt] as usize {
                    tns.coef[w][filt][i] = ld.getbits(coef_bits) as u8;
                }
            }
        }
    }
}

fn section_data(ics: &mut IcStream, ld: &mut BitFile<'_>) -> u8 {
    let (sect_bits, sect_lim): (u32, u32) = if ics.window_sequence == 2 { (3, 8 * 15) } else { (5, MAX_SFB as u32) };
    let sect_esc_val = (1u32 << sect_bits) - 1;
    for g in 0..ics.num_window_groups as usize {
        let mut k = 0u32;
        let mut i = 0u32;
        while k < u32::from(ics.max_sfb) {
            let mut sect_len = 0u8;
            if i >= sect_lim {
                return 15;
            }
            let cb = ld.getbits(4) as u8;
            ics.sect_cb[g][i as usize] = cb;
            if cb == 12 {
                return 32;
            }
            if cb == NOISE_HCB {
                ics.noise_used = 1;
            }
            if cb == INTENSITY_HCB2 || cb == INTENSITY_HCB {
                ics.is_used = 1;
            }
            let mut incr = ld.getbits(sect_bits);
            while incr == sect_esc_val {
                sect_len = sect_len.wrapping_add(incr as u8);
                if u32::from(sect_len) > sect_lim {
                    return 15;
                }
                incr = ld.getbits(sect_bits);
            }
            sect_len = sect_len.wrapping_add(incr as u8);
            ics.sect_start[g][i as usize] = k as u16;
            ics.sect_end[g][i as usize] = (k + u32::from(sect_len)) as u16;
            if u32::from(sect_len) > sect_lim {
                return 15;
            }
            if k + u32::from(sect_len) > sect_lim {
                return 15;
            }
            for sfb in k..k + u32::from(sect_len) {
                ics.sfb_cb[g][sfb as usize] = ics.sect_cb[g][i as usize];
            }
            k += u32::from(sect_len);
            i += 1;
        }
        ics.num_sec[g] = i as u8;
        if k != u32::from(ics.max_sfb) {
            return 32;
        }
    }
    0
}

fn decode_scale_factors(ics: &mut IcStream, ld: &mut BitFile<'_>) -> u8 {
    let mut scale_factor = i16::from(ics.global_gain);
    let mut is_position = 0i16;
    let mut noise_pcm_flag = true;
    let mut noise_energy = i16::from(ics.global_gain) - 90;
    for g in 0..ics.num_window_groups as usize {
        for sfb in 0..ics.max_sfb as usize {
            match ics.sfb_cb[g][sfb] {
                ZERO_HCB => ics.scale_factors[g][sfb] = 0,
                INTENSITY_HCB | INTENSITY_HCB2 => {
                    let t = i16::from(huffman_scale_factor(ld));
                    is_position = is_position.wrapping_add(t - 60);
                    ics.scale_factors[g][sfb] = is_position;
                }
                NOISE_HCB => {
                    let t = if noise_pcm_flag {
                        noise_pcm_flag = false;
                        ld.getbits(9) as i16 - 256
                    } else {
                        i16::from(huffman_scale_factor(ld)) - 60
                    };
                    noise_energy = noise_energy.wrapping_add(t);
                    ics.scale_factors[g][sfb] = noise_energy;
                }
                _ => {
                    ics.scale_factors[g][sfb] = 0;
                    let t = i16::from(huffman_scale_factor(ld));
                    scale_factor = scale_factor.wrapping_add(t - 60);
                    if scale_factor < 0 || scale_factor > 255 {
                        return 4;
                    }
                    ics.scale_factors[g][sfb] = scale_factor.min(255);
                }
            }
        }
    }
    0
}

fn spectral_data(ics: &IcStream, ld: &mut BitFile<'_>, spec: &mut [i16]) -> u8 {
    let nshort = FRAME / 8;
    let mut groups = 0usize;
    for g in 0..ics.num_window_groups as usize {
        let mut p = groups * nshort;
        for i in 0..ics.num_sec[g] as usize {
            let cb = ics.sect_cb[g][i];
            let inc = if cb >= FIRST_PAIR_HCB { 2usize } else { 4 };
            let start = ics.sect_sfb_offset[g][ics.sect_start[g][i] as usize] as usize;
            let end = ics.sect_sfb_offset[g][ics.sect_end[g][i] as usize] as usize;
            match cb {
                ZERO_HCB | NOISE_HCB | INTENSITY_HCB | INTENSITY_HCB2 => {
                    p = p.wrapping_add(end.wrapping_sub(start));
                }
                _ => {
                    let mut k = start;
                    while k < end {
                        if p + inc > spec.len() {
                            return 15;
                        }
                        let r = huffman_spectral_data(cb, ld, &mut spec[p..p + inc]);
                        if r > 0 {
                            return r;
                        }
                        p += inc;
                        k += inc;
                    }
                }
            }
        }
        groups += usize::from(ics.window_group_length[g]);
    }
    0
}

fn individual_channel_stream(ctx: Ctx, common_window: u8, ld: &mut BitFile<'_>, ics: &mut IcStream, spec: &mut [i16]) -> u8 {
    // side_info (scal_flag = 0)
    ics.global_gain = ld.getbits(8) as u8;
    if common_window == 0 {
        let r = ics_info(ctx, ics, ld);
        if r > 0 {
            return r;
        }
    }
    let r = section_data(ics, ld);
    if r > 0 {
        return r;
    }
    let r = decode_scale_factors(ics, ld);
    if r > 0 {
        return r;
    }
    ics.pulse_data_present = ld.get1bit();
    if ics.pulse_data_present & 1 != 0 {
        let mut pul = ics.pul;
        let r = pulse_data(ics, &mut pul, ld);
        ics.pul = pul;
        if r > 0 {
            return r;
        }
    }
    ics.tns_data_present = ld.get1bit();
    if ics.tns_data_present & 1 != 0 {
        let mut tns = ics.tns;
        tns_data(ics, &mut tns, ld);
        ics.tns = tns;
    }
    ics.gain_control_data_present = ld.get1bit();
    if ics.gain_control_data_present & 1 != 0 {
        return 1;
    }
    let r = spectral_data(ics, ld, spec);
    if r > 0 {
        return r;
    }
    if ics.pulse_data_present != 0 {
        if ics.window_sequence != 2 {
            let r = pulse_decode(ics, spec);
            if r > 0 {
                return r;
            }
        } else {
            return 2;
        }
    }
    0
}

fn excluded_channels(ld: &mut BitFile<'_>, drc: &mut DrcInfo) -> u8 {
    let mut n = 0u8;
    let mut num_excl_chan = 7u8;
    let mut i = 0u8;
    while i < 7 {
        drc.exclude_mask[usize::from(i)] = ld.get1bit();
        i += 1;
    }
    n += 1;
    loop {
        drc.additional_excluded_chns[usize::from(n) - 1] = ld.get1bit();
        if drc.additional_excluded_chns[usize::from(n) - 1] != 1 {
            break;
        }
        if i >= (64u8).wrapping_sub(num_excl_chan).wrapping_sub(7) {
            return n;
        }
        i = num_excl_chan;
        while i < num_excl_chan + 7 {
            drc.exclude_mask[usize::from(i)] = ld.get1bit();
            i += 1;
        }
        n += 1;
        num_excl_chan += 7;
    }
    n
}

fn dynamic_range_info(ld: &mut BitFile<'_>, drc: &mut DrcInfo) -> u8 {
    let mut n = 1u8;
    drc.num_bands = 1;
    if ld.get1bit() & 1 != 0 {
        drc.pce_instance_tag = ld.getbits(4) as u8;
        ld.getbits(4);
        n += 1;
    }
    drc.excluded_chns_present = ld.get1bit();
    if drc.excluded_chns_present == 1 {
        n = n.wrapping_add(excluded_channels(ld, drc));
    }
    if ld.get1bit() & 1 != 0 {
        let band_incr = ld.getbits(4) as u8;
        ld.getbits(4);
        n += 1;
        drc.num_bands = drc.num_bands.wrapping_add(band_incr);
        for i in 0..drc.num_bands as usize {
            drc.band_top[i.min(16)] = ld.getbits(8) as u8;
            n = n.wrapping_add(1);
        }
    }
    if ld.get1bit() & 1 != 0 {
        drc.prog_ref_level = ld.getbits(7) as u8;
        ld.get1bit();
        n += 1;
    }
    for i in 0..drc.num_bands as usize {
        drc.dyn_rng_sgn[i.min(16)] = ld.get1bit();
        drc.dyn_rng_ctl[i.min(16)] = ld.getbits(7) as u8;
        n = n.wrapping_add(1);
    }
    n
}

fn extension_payload(ld: &mut BitFile<'_>, drc: &mut DrcInfo, count: u16) -> u16 {
    let ext = ld.getbits(4) as u8;
    let mut align = 4u32;
    match ext {
        11 => {
            drc.present = 1;
            return u16::from(dynamic_range_info(ld, drc));
        }
        1 => {
            ld.getbits(4);
            for _ in 0..count.wrapping_sub(1) {
                ld.getbits(8);
            }
            return count;
        }
        2 => {
            let ver = ld.getbits(4);
            if ver == 0 {
                let mut loop_counter = 0u8;
                let mut len = 0u16;
                loop {
                    let part = ld.getbits(8) as u8;
                    len = len.wrapping_add(u16::from(part));
                    loop_counter = loop_counter.wrapping_add(1);
                    if part != 255 {
                        break;
                    }
                }
                if len > 0 {
                    ld.getbits(8);
                    return len.wrapping_add(u16::from(loop_counter)).wrapping_add(1);
                }
            }
            align = 0; // (원본 `switch` 가 아래로 떨어져 `align = 0`)
        }
        _ => {}
    }
    ld.getbits(align);
    for _ in 0..count.wrapping_sub(1) {
        ld.getbits(8);
    }
    count
}

impl AacLc {
    /// 원본 `fill_element`: SBR 데이터는 바로 앞 채널 원소(`sbr_ele`)에 붙는다
    fn fill_element(&mut self, ld: &mut BitFile<'_>, sbr_ele: u8) -> u8 {
        let mut count = ld.getbits(4) as u16;
        if count == 15 {
            count = count.wrapping_add(ld.getbits(8) as u16).wrapping_sub(1);
        }
        if count > 0 {
            let bs_extension_type = ld.showbits(4) as u8;
            if bs_extension_type == sbr::EXT_SBR_DATA || bs_extension_type == sbr::EXT_SBR_DATA_CRC {
                if sbr_ele == INVALID_SBR_ELEMENT {
                    return 24;
                }
                let e = usize::from(sbr_ele);
                if e >= MAX_SBR {
                    return 19;
                }
                if !self.sbr_init[e] {
                    let (id, sr, ds) = (self.element_id[e], 2 * get_sample_rate(self.sf_index), self.down_sampled_sbr);
                    if !self.sbr[e].init(FRAME as u16, id, sr, ds) {
                        return 19;
                    }
                    self.sbr_init[e] = true;
                }
                self.sbr_present = true;
                self.sbr[e].ret = sbr::sbr_extension_data(ld, &mut self.sbr[e], count, 0);
                if self.sbr[e].ps_used != 0 {
                    if self.ps_present_flag != 0 {
                        self.ps_used[e] = true;
                        self.ps_used_global = true;
                    } else {
                        self.sbr[e].ps_used = 0;
                    }
                }
            } else {
                while count > 0 {
                    let payload = extension_payload(ld, &mut self.drc, count);
                    if payload <= count {
                        count -= payload;
                    } else {
                        count = 0;
                    }
                }
            }
        }
        0
    }
}

fn data_stream_element(ld: &mut BitFile<'_>) {
    ld.getbits(4);
    let byte_aligned = ld.get1bit();
    let mut count = ld.getbits(8) as u16;
    if count == 255 {
        count = count.wrapping_add(ld.getbits(8) as u16);
    }
    if byte_aligned != 0 {
        ld.byte_align();
    }
    for _ in 0..count {
        ld.getbits(8);
    }
}

fn program_config_element(pce: &mut ProgramConfig, ld: &mut BitFile<'_>) -> u8 {
    *pce = ProgramConfig { channels: 0, num_front_channels: 0, num_side_channels: 0, num_back_channels: 0, num_lfe_channels: 0, sce_channel: [0; 16], cpe_channel: [0; 16] };
    ld.getbits(4); // element_instance_tag
    ld.getbits(2); // object_type
    ld.getbits(4); // sf_index
    let nf = ld.getbits(4) as usize;
    let ns = ld.getbits(4) as usize;
    let nb = ld.getbits(4) as usize;
    let nl = ld.getbits(2) as usize;
    let na = ld.getbits(3) as usize;
    let nc = ld.getbits(4) as usize;
    if ld.get1bit() == 1 {
        ld.getbits(4);
    }
    if ld.get1bit() == 1 {
        ld.getbits(4);
    }
    if ld.get1bit() == 1 {
        ld.getbits(2);
        ld.get1bit();
    }
    for kind in 0..3 {
        let n = [nf, ns, nb][kind];
        for _ in 0..n {
            let is_cpe = ld.get1bit();
            let tag = ld.getbits(4) as usize;
            if is_cpe & 1 != 0 {
                pce.cpe_channel[tag] = pce.channels;
                match kind {
                    0 => pce.num_front_channels += 2,
                    1 => pce.num_side_channels += 2,
                    _ => pce.num_back_channels += 2,
                }
                pce.channels += 2;
            } else {
                pce.sce_channel[tag] = pce.channels;
                match kind {
                    0 => pce.num_front_channels += 1,
                    1 => pce.num_side_channels += 1,
                    _ => pce.num_back_channels += 1,
                }
                pce.channels += 1;
            }
        }
    }
    for _ in 0..nl {
        let tag = ld.getbits(4) as usize;
        pce.sce_channel[tag] = pce.channels;
        pce.num_lfe_channels += 1;
        pce.channels += 1;
    }
    for _ in 0..na {
        ld.getbits(4);
    }
    for _ in 0..nc {
        ld.get1bit();
        ld.getbits(4);
    }
    ld.byte_align();
    let comment = ld.getbits(8);
    for _ in 0..comment {
        ld.getbits(8);
    }
    if usize::from(pce.channels) > 64 {
        return 22;
    }
    0
}

// ---- 해독기 ----

/// 프레임 해독 결과 (원본 `NeAACDecFrameInfo` 중 쓰는 것)
#[derive(Clone, Copy, Debug)]
pub struct FrameInfo {
    pub samples: u32,
    pub channels: u8,
    pub samplerate: u32,
}

pub struct AacLc {
    sf_index: u8,
    object_type: u8,
    channel_configuration: u8,
    frame: u32,
    down_matrix: bool,
    first_syn_ele: u8,
    has_lfe: u8,
    fr_channels: u8,
    fr_ch_ele: u8,
    element_output_channels: [u8; MAX_SYN],
    element_alloced: [u8; MAX_SYN],
    window_shape_prev: [u8; MAX_CH],
    time_out: [[f32; 2 * FRAME]; MAX_CH],
    fb_intermed: [[f32; FRAME]; MAX_CH],
    /// SBR(HE-AAC): 원소마다 하나 (원본 `sbr[]`, 최대 `MAX_SBR` 개 원소)
    sbr: [sbr::Sbr; MAX_SBR],
    sbr_init: [bool; MAX_SBR],
    sbr_alloced: [u8; MAX_SYN],
    sbr_present: bool,
    down_sampled_sbr: bool,
    force_up_sampling: bool,
    /// 설정의 PS 알림 (-1 = 알림 없음) — 0 이 아니면 PS 데이터를 쓴다
    ps_present_flag: i32,
    ps_used: [bool; MAX_SBR],
    ps_used_global: bool,
    drc: DrcInfo,
    pce_set: bool,
    pce: ProgramConfig,
    r1: u32,
    r2: u32,
    element_id: [u8; MAX_SYN],
    internal_channel: [u8; 64],
    fb: FilterBank,
    open: bool,
    out: [i16; 2 * FRAME * MAX_CH],
}

impl Default for AacLc {
    fn default() -> Self {
        Self::new()
    }
}

impl AacLc {
    /// 큰 배열(시간 영역 칸들)을 품으므로 `Box` 등으로 따로 잡아 쓸 것
    pub fn new() -> Self {
        Self {
            sf_index: 0,
            object_type: 0,
            channel_configuration: 0,
            frame: 0,
            down_matrix: false,
            first_syn_ele: 0,
            has_lfe: 0,
            fr_channels: 0,
            fr_ch_ele: 0,
            element_output_channels: [0; MAX_SYN],
            element_alloced: [0; MAX_SYN],
            window_shape_prev: [0; MAX_CH],
            time_out: [[0.0; 2 * FRAME]; MAX_CH],
            fb_intermed: [[0.0; FRAME]; MAX_CH],
            sbr: [sbr::Sbr::blank(), sbr::Sbr::blank(), sbr::Sbr::blank(), sbr::Sbr::blank()],
            sbr_init: [false; MAX_SBR],
            sbr_alloced: [0; MAX_SYN],
            sbr_present: false,
            down_sampled_sbr: false,
            force_up_sampling: false,
            ps_present_flag: -1,
            ps_used: [false; MAX_SBR],
            ps_used_global: false,
            drc: DrcInfo { present: 0, num_bands: 1, pce_instance_tag: 0, excluded_chns_present: 0, band_top: [0; 17], prog_ref_level: 0, dyn_rng_sgn: [0; 17], dyn_rng_ctl: [0; 17], exclude_mask: [0; 64], additional_excluded_chns: [0; 64] },
            pce_set: false,
            pce: ProgramConfig { channels: 0, num_front_channels: 0, num_side_channels: 0, num_back_channels: 0, num_lfe_channels: 0, sce_channel: [0; 16], cpe_channel: [0; 16] },
            r1: 0x2bb4_31ea,
            r2: 0x2061_55b7,
            element_id: [INVALID_ELEMENT_ID; MAX_SYN],
            internal_channel: [0; 64],
            fb: FilterBank::new(),
            open: false,
            out: [0; 2 * FRAME * MAX_CH],
        }
    }

    /// 오디오 특정 설정으로 연다 (원본 `NeAACDecInit2`, 설정은 MP4 소리 재생기와 같음: 16비트 출력·5.1 → 스테레오 섞기). 돌려줌 = (샘플율, 채널 수)
    pub fn open(&mut self, asc: &[u8]) -> Option<(u32, u8)> {
        if asc.len() < 2 {
            return None;
        }
        self.reset();
        let mut ld = BitFile::new(asc);
        let mut object_type = ld.getbits(5) as u8;
        let mut sf_index = ld.getbits(4) as u8;
        if sf_index == 0x0F {
            ld.getbits(24);
        }
        let channels_config = ld.getbits(4) as u8;
        let mut rate = get_sample_rate(sf_index);
        let mut rc: i32 = 0;
        let mut frame_length_flag = 0u8;
        // SBR 알림 (-1 = 알림 없음)
        let mut sbr_flag: i32 = -1;
        let mut ps_flag: i32 = -1;
        let mut down = false;
        let mut force_up = false;
        if object_type != 2 && object_type != 5 && object_type != 29 {
            rc = -1;
        } else if rate == 0 {
            rc = -2;
        } else if channels_config > 7 {
            rc = -3;
        } else {
            if object_type == 5 || object_type == 29 {
                sbr_flag = 1;
                if object_type == 29 {
                    ps_flag = 1;
                }
                let tmp = ld.getbits(4) as u8;
                if tmp == sf_index {
                    down = true;
                }
                sf_index = tmp;
                if sf_index == 15 {
                    rate = ld.getbits(24);
                } else {
                    rate = get_sample_rate(sf_index);
                }
                object_type = ld.getbits(5) as u8;
            }
            if object_type != 2 {
                rc = -4;
            }
        }
        if rc == 0 {
            // GASpecificConfig
            frame_length_flag = ld.get1bit();
            if frame_length_flag == 1 {
                rc = -3;
            } else {
                if ld.get1bit() == 1 {
                    ld.getbits(14);
                }
                ld.get1bit();
                if channels_config == 0 {
                    let mut pce = self.pce.clone();
                    if program_config_element(&mut pce, &mut ld) != 0 {
                        rc = -3;
                    } else {
                        self.pce = pce;
                    }
                }
            }
        }
        // 뒤에 붙는 SBR 동기 확장 (0x2b7)
        if rc == 0 && object_type != 5 && object_type != 29 {
            let total = (asc.len() * 8) as i64;
            let mut bits_to_decode = total - i64::from(ld.pos);
            if bits_to_decode >= 16 {
                let mut sync = ld.getbits(11);
                if sync == 0x2b7 {
                    let tmp_oti = ld.getbits(5) as u8;
                    if tmp_oti == 5 || tmp_oti == 29 {
                        sbr_flag = i32::from(ld.get1bit());
                        if sbr_flag != 0 {
                            object_type = 5;
                            if tmp_oti == 29 {
                                ps_flag = 1;
                            }
                            let tmp = ld.getbits(4) as u8;
                            if tmp == sf_index {
                                down = true;
                            }
                            sf_index = tmp;
                            if sf_index == 15 {
                                rate = ld.getbits(24);
                            } else {
                                rate = get_sample_rate(sf_index);
                            }
                            bits_to_decode = total - i64::from(ld.pos);
                            if bits_to_decode >= 12 {
                                sync = ld.getbits(11);
                                if sync == 0x548 {
                                    ps_flag = i32::from(ld.get1bit());
                                }
                            }
                        }
                    }
                }
            }
        }
        // SBR 알림이 없으면 암시적 신호 (24 kHz 이하는 SBR 이 있다고 보고 두 배로)
        if sbr_flag == -1 {
            if rate <= 24000 {
                rate *= 2;
                force_up = true;
            } else {
                down = true;
            }
        }
        let channels = if channels_config != 0 {
            channels_config
        } else {
            self.pce_set = true;
            self.pce.channels
        };
        self.sf_index = sf_index;
        self.object_type = object_type;
        self.sbr_present = sbr_flag == 1;
        self.down_sampled_sbr = down;
        self.force_up_sampling = force_up;
        self.ps_present_flag = ps_flag;
        if (self.sbr_present && !down) || force_up {
            self.sf_index = sbr::get_sr_index(rate / 2);
        }
        if rc != 0 {
            return None;
        }
        self.channel_configuration = channels_config;
        if frame_length_flag != 0 {
            return None;
        }
        self.open = true;
        Some((rate, channels))
    }

    /// 상태를 처음으로 되돌린다 (큰 배열은 새로 만들지 않고 0 으로 채움)
    fn reset(&mut self) {
        self.sf_index = 0;
        self.object_type = 0;
        self.channel_configuration = 0;
        self.frame = 0;
        self.down_matrix = false;
        self.first_syn_ele = 0;
        self.has_lfe = 0;
        self.fr_channels = 0;
        self.fr_ch_ele = 0;
        self.element_output_channels = [0; MAX_SYN];
        self.element_alloced = [0; MAX_SYN];
        self.sbr_init = [false; MAX_SBR];
        self.sbr_alloced = [0; MAX_SYN];
        self.sbr_present = false;
        self.down_sampled_sbr = false;
        self.force_up_sampling = false;
        self.ps_present_flag = -1;
        self.ps_used = [false; MAX_SBR];
        self.ps_used_global = false;
        self.window_shape_prev = [0; MAX_CH];
        for c in self.time_out.iter_mut() {
            c.fill(0.0);
        }
        for c in self.fb_intermed.iter_mut() {
            c.fill(0.0);
        }
        self.drc = DrcInfo { present: 0, num_bands: 1, pce_instance_tag: 0, excluded_chns_present: 0, band_top: [0; 17], prog_ref_level: 0, dyn_rng_sgn: [0; 17], dyn_rng_ctl: [0; 17], exclude_mask: [0; 64], additional_excluded_chns: [0; 64] };
        self.pce_set = false;
        self.pce = ProgramConfig { channels: 0, num_front_channels: 0, num_side_channels: 0, num_back_channels: 0, num_lfe_channels: 0, sce_channel: [0; 16], cpe_channel: [0; 16] };
        self.r1 = 0x2bb4_31ea;
        self.r2 = 0x2061_55b7;
        self.element_id = [INVALID_ELEMENT_ID; MAX_SYN];
        self.internal_channel = [0; 64];
        self.open = false;
        self.out.fill(0);
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// 마지막으로 해독한 소리 (16비트 교차 배치)
    pub fn pcm(&self) -> &[i16] {
        &self.out
    }

    fn ctx(&self) -> Ctx {
        Ctx { sf_index: self.sf_index, object_type: self.object_type }
    }

    /// 프레임 하나를 해독 (원본 `NeAACDecDecode`). 오류면 `None`
    pub fn decode(&mut self, buffer: &[u8]) -> Option<FrameInfo> {
        if !self.open || buffer.is_empty() {
            return None;
        }
        self.internal_channel = [0; 64];
        if buffer.len() >= 128 && &buffer[..3] == b"TAG" {
            return None;
        }
        let mut ld = BitFile::new(buffer);
        if ld.error {
            return None;
        }
        let mut error = self.raw_data_block(&mut ld);
        let channels = self.fr_channels;
        if error == 0 {
            if channels == 0 || usize::from(channels) > MAX_CH {
                error = 12;
            }
        }
        if error > 0 {
            self.decode_error_reset();
            return None;
        }
        if self.channel_configuration == 0 {
            self.channel_configuration = channels;
        }
        if channels == 8 {
            self.channel_configuration = 7;
        }
        if channels == 7 {
            self.channel_configuration = 0;
        }
        let output_channels;
        if (channels == 5 || channels == 6) && true {
            self.down_matrix = true;
            output_channels = 2u8;
        } else {
            output_channels = channels;
        }
        if !self.down_matrix && self.pce_set && usize::from(self.pce.channels) > 64 {
            return None;
        }
        let mut frame_len = FRAME;
        let mut samples = (frame_len * usize::from(output_channels)) as u32;
        let mut samplerate = get_sample_rate(self.sf_index);
        if self.sbr_present || self.force_up_sampling {
            if !self.down_sampled_sbr {
                frame_len *= 2;
                samples *= 2;
                samplerate *= 2;
            }
            // 원소마다 SBR 이 있어야 한다
            for ele in 0..self.fr_ch_ele as usize {
                if ele >= MAX_SBR || !self.sbr_init[ele] {
                    self.decode_error_reset();
                    return None; // 오류 25
                }
            }
        }
        self.to_pcm16(output_channels, frame_len);
        self.frame += 1;
        if self.frame <= 1 {
            samples = 0;
        }
        Some(FrameInfo { samples, channels: output_channels, samplerate })
    }

    /// 원본 `NeAACDecDecode` 의 `error:` 꼬리: 필터 뱅크 겹침 칸과 SBR 상태를 처음으로
    fn decode_error_reset(&mut self) {
        for ch in self.fb_intermed.iter_mut() {
            ch.fill(0.0);
        }
        for i in 0..MAX_SBR {
            if self.sbr_init[i] {
                self.sbr[i].reset_state();
            }
        }
    }

    fn raw_data_block(&mut self, ld: &mut BitFile<'_>) -> u8 {
        self.fr_channels = 0;
        self.fr_ch_ele = 0;
        self.first_syn_ele = 25;
        self.has_lfe = 0;
        let mut ele_this_frame = 0u8;
        loop {
            let id = ld.getbits(3) as u8;
            if id == ID_END {
                break;
            }
            match id {
                ID_SCE | ID_LFE | ID_CPE => {
                    ele_this_frame += 1;
                    if id == ID_LFE {
                        self.has_lfe += 1;
                    }
                    if self.first_syn_ele == 25 && id != ID_LFE {
                        self.first_syn_ele = id;
                    }
                    let e = if id == ID_CPE { self.decode_cpe(ld, id) } else { self.decode_sce_lfe(ld, id) };
                    if e > 0 {
                        return e;
                    }
                }
                ID_CCE => {
                    return 6;
                }
                ID_DSE => {
                    data_stream_element(ld);
                }
                ID_PCE => {
                    if ele_this_frame != 0 {
                        return 31;
                    }
                    let mut pce = self.pce.clone();
                    program_config_element(&mut pce, ld);
                    self.pce = pce;
                }
                _ => {
                    // ID_FIL
                    let e = self.fill_element(ld, INVALID_SBR_ELEMENT);
                    if e > 0 {
                        return e;
                    }
                }
            }
        }
        ld.byte_align();
        0
    }

    fn decode_sce_lfe(&mut self, ld: &mut BitFile<'_>, id: u8) -> u8 {
        let channels = self.fr_channels;
        if usize::from(channels) + 2 > MAX_CH {
            return 12;
        }
        if usize::from(self.fr_ch_ele) + 1 > MAX_SYN {
            return 13;
        }
        let fe = usize::from(self.fr_ch_ele);
        if self.element_id[fe] != INVALID_ELEMENT_ID && self.element_id[fe] != id {
            return 21;
        }
        self.element_id[fe] = id;
        let mut tag = 0u8;
        let err = self.single_lfe_channel_element(ld, channels, &mut tag);
        if self.element_output_channels[fe] == 2 {
            self.internal_channel[usize::from(channels)] = channels;
            self.internal_channel[usize::from(channels) + 1] = channels + 1;
        } else if self.pce_set {
            if usize::from(self.pce.channels) > 64 {
                return 22;
            }
            self.internal_channel[usize::from(self.pce.sce_channel[tag as usize & 15]) & 63] = channels;
        } else {
            self.internal_channel[usize::from(channels)] = channels;
        }
        self.fr_channels += self.element_output_channels[fe];
        self.fr_ch_ele += 1;
        err
    }

    fn decode_cpe(&mut self, ld: &mut BitFile<'_>, id: u8) -> u8 {
        let channels = self.fr_channels;
        if usize::from(channels) + 2 > MAX_CH {
            return 12;
        }
        if usize::from(self.fr_ch_ele) + 1 > MAX_SYN {
            return 13;
        }
        if self.pce_set && usize::from(self.pce.channels) > 64 {
            return 22;
        }
        let fe = usize::from(self.fr_ch_ele);
        if self.element_output_channels[fe] == 0 {
            self.element_output_channels[fe] = 2;
        } else if self.element_output_channels[fe] != 2 {
            return 21;
        }
        if self.element_id[fe] != INVALID_ELEMENT_ID && self.element_id[fe] != id {
            return 21;
        }
        self.element_id[fe] = id;
        let mut tag = 0u8;
        let err = self.channel_pair_element(ld, channels, &mut tag);
        if self.pce_set {
            let base = usize::from(self.pce.cpe_channel[tag as usize & 15]) & 63;
            self.internal_channel[base] = channels;
            self.internal_channel[(base + 1) & 63] = channels + 1;
        } else {
            self.internal_channel[usize::from(channels)] = channels;
            self.internal_channel[usize::from(channels) + 1] = channels + 1;
        }
        self.fr_channels += 2;
        self.fr_ch_ele += 1;
        err
    }

    fn single_lfe_channel_element(&mut self, ld: &mut BitFile<'_>, channel: u8, tag: &mut u8) -> u8 {
        let mut ics = IcStream::new();
        let mut spec = [0i16; FRAME];
        *tag = ld.getbits(4) as u8;
        let sce = Element { channel, paired_channel: -1, common_window: 0 };
        let r = individual_channel_stream(self.ctx(), 0, ld, &mut ics, &mut spec);
        if r > 0 {
            return r;
        }
        if ics.is_used != 0 {
            return 32;
        }
        // 다음 요소가 채움 요소면 지금 읽는다 (SBR 데이터)
        if ld.showbits(3) as u8 == ID_FIL {
            ld.flushbits(3);
            let r = self.fill_element(ld, self.fr_ch_ele);
            if r > 0 {
                return r;
            }
        }
        self.reconstruct_single_channel(&mut ics, &sce, &spec)
    }

    fn channel_pair_element(&mut self, ld: &mut BitFile<'_>, channels: u8, tag: &mut u8) -> u8 {
        let mut spec1 = [0i16; FRAME];
        let mut spec2 = [0i16; FRAME];
        let mut ics1 = IcStream::new();
        let mut ics2 = IcStream::new();
        *tag = ld.getbits(4) as u8;
        let mut cpe = Element { channel: channels, paired_channel: i16::from(channels) + 1, common_window: 0 };
        cpe.common_window = ld.get1bit();
        if cpe.common_window & 1 != 0 {
            let r = ics_info(self.ctx(), &mut ics1, ld);
            if r > 0 {
                return r;
            }
            ics1.ms_mask_present = ld.getbits(2) as u8;
            if ics1.ms_mask_present == 3 {
                return 32;
            }
            if ics1.ms_mask_present == 1 {
                for g in 0..ics1.num_window_groups as usize {
                    for sfb in 0..ics1.max_sfb as usize {
                        ics1.ms_used[g][sfb] = ld.get1bit();
                    }
                }
            }
            ics2 = ics1.clone();
        } else {
            ics1.ms_mask_present = 0;
        }
        let r = individual_channel_stream(self.ctx(), cpe.common_window, ld, &mut ics1, &mut spec1);
        if r > 0 {
            return r;
        }
        let r = individual_channel_stream(self.ctx(), cpe.common_window, ld, &mut ics2, &mut spec2);
        if r > 0 {
            return r;
        }
        if ld.showbits(3) as u8 == ID_FIL {
            ld.flushbits(3);
            let r = self.fill_element(ld, self.fr_ch_ele);
            if r > 0 {
                return r;
            }
        }
        self.reconstruct_channel_pair(&mut ics1, &mut ics2, &cpe, &spec1, &spec2)
    }

    // ---- 복원 (원본 `specrec.c`) ----

    fn reconstruct_single_channel(&mut self, ics: &mut IcStream, sce: &Element, spec_data: &[i16]) -> u8 {
        let fe = usize::from(self.fr_ch_ele);
        // PS 가 쓰이면 한 원소가 두 채널을 낸다
        let oc: u8 = if fe < MAX_SBR && self.ps_used[fe] { 2 } else { 1 };
        if self.element_output_channels[fe] == 0 {
            self.element_output_channels[fe] = oc;
        } else if self.element_output_channels[fe] != oc {
            for k in fe..MAX_SYN {
                self.element_alloced[k] = 0;
            }
            self.element_output_channels[fe] = oc;
        }
        if self.element_alloced[fe] == 0 {
            let ch = usize::from(sce.channel);
            self.time_out[ch].fill(0.0);
            if oc == 2 {
                self.time_out[ch + 1].fill(0.0);
            }
            self.fb_intermed[ch].fill(0.0);
            self.element_alloced[fe] = 1;
            self.sbr_alloced[fe] = u8::from(self.sbr_present || self.force_up_sampling);
        }
        let ch = usize::from(sce.channel);
        let mut spec_coef = [0.0f32; FRAME];
        let r = quant_to_spec(ics, spec_data, &mut spec_coef);
        if r > 0 {
            return r;
        }
        pns_decode(ics, None, &mut spec_coef, None, false, &mut self.r1, &mut self.r2);
        tns_decode_frame(ics, self.sf_index, &mut spec_coef);
        let (to, fi) = (&mut self.time_out[ch], &mut self.fb_intermed[ch]);
        self.fb.ifilter_bank(ics.window_sequence, ics.window_shape, self.window_shape_prev[ch], &spec_coef, to, fi);
        self.window_shape_prev[ch] = ics.window_shape;
        if (self.sbr_present || self.force_up_sampling) && self.sbr_alloced[fe] != 0 {
            if fe >= MAX_SBR {
                return 19;
            }
            if !self.sbr_init[fe] {
                let (id, sr, ds) = (self.element_id[fe], 2 * get_sample_rate(self.sf_index), self.down_sampled_sbr);
                if !self.sbr[fe].init(FRAME as u16, id, sr, ds) {
                    return 19;
                }
                self.sbr_init[fe] = true;
            }
            let r = if !self.ps_used[fe] {
                self.sbr[fe].decode_single(&mut self.time_out[ch], false, self.down_sampled_sbr)
            } else {
                let (lo, hi) = self.time_out.split_at_mut(ch + 1);
                self.sbr[fe].decode_single_ps(&mut lo[ch], &mut hi[0], false, self.down_sampled_sbr)
            };
            if r > 0 {
                return r;
            }
        } else if self.sbr_present || self.force_up_sampling {
            return 23;
        }
        // PS 를 안 쓰는데 두 채널로 잡혀 있으면 왼쪽을 오른쪽에 복사
        if !(fe < MAX_SBR && self.ps_used[fe]) && self.element_output_channels[fe] == 2 {
            let n = if self.sbr_alloced[fe] != 0 { 2 * FRAME } else { FRAME };
            let (lo, hi) = self.time_out.split_at_mut(ch + 1);
            hi[0][..n].copy_from_slice(&lo[ch][..n]);
        }
        0
    }

    fn reconstruct_channel_pair(&mut self, ics1: &mut IcStream, ics2: &mut IcStream, cpe: &Element, spec1: &[i16], spec2: &[i16]) -> u8 {
        let fe = usize::from(self.fr_ch_ele);
        let (c1, c2) = (cpe.channel as usize, cpe.paired_channel as usize);
        if self.element_alloced[fe] != 2 {
            self.time_out[c1].fill(0.0);
            self.time_out[c2].fill(0.0);
            self.fb_intermed[c1].fill(0.0);
            self.fb_intermed[c2].fill(0.0);
            self.element_alloced[fe] = 2;
            self.sbr_alloced[fe] = u8::from(self.sbr_present || self.force_up_sampling);
        }
        let mut sc1 = [0.0f32; FRAME];
        let mut sc2 = [0.0f32; FRAME];
        let r = quant_to_spec(ics1, spec1, &mut sc1);
        if r > 0 {
            return r;
        }
        let r = quant_to_spec(ics2, spec2, &mut sc2);
        if r > 0 {
            return r;
        }
        let cp = ics1.ms_mask_present != 0;
        pns_decode(ics1, Some(ics2), &mut sc1, Some(&mut sc2), cp, &mut self.r1, &mut self.r2);
        ms_decode(ics1, ics2, &mut sc1, &mut sc2);
        is_decode(ics1, ics2, &mut sc1, &mut sc2);
        tns_decode_frame(ics1, self.sf_index, &mut sc1);
        tns_decode_frame(ics2, self.sf_index, &mut sc2);
        {
            let (to, fi) = (&mut self.time_out[c1], &mut self.fb_intermed[c1]);
            self.fb.ifilter_bank(ics1.window_sequence, ics1.window_shape, self.window_shape_prev[c1], &sc1, to, fi);
        }
        {
            let (to, fi) = (&mut self.time_out[c2], &mut self.fb_intermed[c2]);
            self.fb.ifilter_bank(ics2.window_sequence, ics2.window_shape, self.window_shape_prev[c2], &sc2, to, fi);
        }
        self.window_shape_prev[c1] = ics1.window_shape;
        self.window_shape_prev[c2] = ics2.window_shape;
        if (self.sbr_present || self.force_up_sampling) && self.sbr_alloced[fe] != 0 {
            if fe >= MAX_SBR {
                return 19;
            }
            if !self.sbr_init[fe] {
                let (id, sr, ds) = (self.element_id[fe], 2 * get_sample_rate(self.sf_index), self.down_sampled_sbr);
                if !self.sbr[fe].init(FRAME as u16, id, sr, ds) {
                    return 19;
                }
                self.sbr_init[fe] = true;
            }
            let (lo, hi) = self.time_out.split_at_mut(c2);
            let r = self.sbr[fe].decode_couple(&mut lo[c1], &mut hi[0], false, self.down_sampled_sbr);
            if r > 0 {
                return r;
            }
        } else if self.sbr_present || self.force_up_sampling {
            return 23;
        }
        0
    }

    // ---- 출력 (원본 `output.c` 16비트) ----

    fn get_sample(&self, channel: usize, sample: usize) -> f32 {
        const DM_MUL: f32 = 0.3203772410170407_f64 as f32;
        const RSQRT2: f32 = 0.7071067811865475244_f64 as f32;
        let ic = |i: usize| usize::from(self.internal_channel[i]);
        if !self.down_matrix {
            return self.time_out[ic(channel)][sample];
        }
        if channel == 0 {
            DM_MUL * (self.time_out[ic(1)][sample] + self.time_out[ic(0)][sample] * RSQRT2 + self.time_out[ic(3)][sample] * RSQRT2)
        } else {
            DM_MUL * (self.time_out[ic(2)][sample] + self.time_out[ic(0)][sample] * RSQRT2 + self.time_out[ic(4)][sample] * RSQRT2)
        }
    }

    fn to_pcm16(&mut self, channels: u8, fl: usize) {
        let clip = |mut s: f32| -> i16 {
            if s >= 0.0 {
                s += 0.5;
                if s >= 32767.0 {
                    s = 32767.0;
                }
            } else {
                s += -0.5;
                if s <= -32768.0 {
                    s = -32768.0;
                }
            }
            lrintf(s) as i16
        };
        let nch = usize::from(channels);
        let key = (nch << 1) | usize::from(self.down_matrix);
        match key {
            2 | 3 => {
                let c0 = usize::from(self.internal_channel[0]);
                for i in 0..fl {
                    self.out[i] = clip(self.time_out[c0][i]);
                }
            }
            4 => {
                let (c0, c1) = (usize::from(self.internal_channel[0]), usize::from(self.internal_channel[1]));
                for i in 0..fl {
                    self.out[i * 2] = clip(self.time_out[c0][i]);
                    self.out[i * 2 + 1] = clip(self.time_out[c1][i]);
                }
            }
            _ => {
                for ch in 0..nch {
                    for i in 0..fl {
                        let v = self.get_sample(ch, i);
                        self.out[i * nch + ch] = clip(v);
                    }
                }
            }
        }
    }
}

// ---- 스펙트럼 복원 (원본 `specrec.c`·`pns.c`·`ms.c`·`is.c`·`tns.c`) ----

fn is_intensity(ics: &IcStream, group: usize, sfb: usize) -> i8 {
    match ics.sfb_cb[group][sfb] {
        INTENSITY_HCB => 1,
        INTENSITY_HCB2 => -1,
        _ => 0,
    }
}

fn invert_intensity(ics: &IcStream, group: usize, sfb: usize) -> i8 {
    if ics.ms_mask_present == 1 {
        return 1 - 2 * ics.ms_used[group][sfb] as i8;
    }
    1
}

fn is_noise(ics: &IcStream, group: usize, sfb: usize) -> bool {
    ics.sfb_cb[group][sfb] == NOISE_HCB
}

/// 2^(exp - 25) (원본 `pow2sf_tab`: 2^-25 ~ 2^38 를 f32 로)
fn pow2sf(exp: usize) -> f32 {
    pow2i(exp as i32 - 25)
}

fn pow2i(e: i32) -> f32 {
    let mut r = 1.0f64;
    if e >= 0 {
        for _ in 0..e {
            r *= 2.0;
        }
    } else {
        for _ in 0..(-e) {
            r *= 0.5;
        }
    }
    r as f32
}

fn quant_to_spec(ics: &IcStream, quant: &[i16], spec: &mut [f32]) -> u8 {
    const POW2_TABLE: [f64; 4] = [1.0, 1.1892071150027210667174999705605, 1.4142135623730950488016887242097, 1.6817928305074290860622509524664];
    let mut error = 0u8;
    let mut k = 0usize;
    let mut gindex = 0usize;
    if ics.num_swb == 0 {
        spec[..FRAME].fill(0.0);
    }
    let iquant = |q: i16, error: &mut u8| -> f32 {
        let a = i32::from(q).unsigned_abs() as usize;
        if a < 8192 {
            let v = f32::from_bits(IQ_TABLE[a]);
            if q < 0 { -v } else { v }
        } else {
            *error = 17;
            0.0
        }
    };
    for g in 0..ics.num_window_groups as usize {
        let mut j = 0usize;
        let mut gincrease = 0usize;
        let win_inc = usize::from(ics.swb_offset[ics.num_swb as usize]);
        for sfb in 0..ics.num_swb as usize {
            let wa0 = gindex + j;
            let mut scale_factor = ics.scale_factors[g][sfb];
            let width = (ics.swb_offset[sfb + 1] - ics.swb_offset[sfb]) as usize;
            if width + 3 >= 1024 {
                error = 17;
                continue;
            }
            if is_intensity(ics, g, sfb) != 0 || is_noise(ics, g, sfb) {
                scale_factor = 0;
            }
            let exp = (i32::from(scale_factor) >> 2) as usize;
            let frac = (i32::from(scale_factor) & 3) as usize;
            let scf = pow2sf(exp) * (POW2_TABLE[frac] as f32);
            let mut wa = wa0;
            for _ in 0..ics.window_group_length[g] {
                let mut bin = 0;
                while bin < width {
                    let wb = wa + bin;
                    if wb + 4 > spec.len() || k + 4 > quant.len() {
                        return 17;
                    }
                    for t in 0..4 {
                        spec[wb + t] = iquant(quant[k + t], &mut error) * scf;
                    }
                    gincrease += 4;
                    k += 4;
                    bin += 4;
                }
                wa += win_inc;
            }
            j += width;
        }
        gindex += gincrease;
    }
    error
}

fn gen_rand_vector(spec: &mut [f32], scale_factor: i16, size: usize, r1: &mut u32, r2: &mut u32) {
    let sf = scale_factor.clamp(-120, 120);
    let mut energy = 0.0f32;
    for i in 0..size {
        let tmp = ne_rng(r1, r2) as i32 as f32;
        spec[i] = tmp;
        energy += tmp * tmp;
    }
    if energy > 0.0 {
        let mut scale = 1.0f32 / (faad_sqrt(f64::from(energy)) as f32);
        scale *= faad_pow_2(0.25 * f64::from(sf)) as f32;
        for i in 0..size {
            spec[i] *= scale;
        }
    }
}

fn pns_decode(ics_left: &IcStream, ics_right: Option<&IcStream>, spec_left: &mut [f32], mut spec_right: Option<&mut [f32]>, channel_pair: bool, r1: &mut u32, r2: &mut u32) {
    let frame_len = FRAME;
    let nshort = frame_len >> 3;
    let mut group = 0usize;
    for g in 0..ics_left.num_window_groups as usize {
        for _ in 0..ics_left.window_group_length[g] {
            let base = group * nshort;
            for sfb in 0..ics_left.max_sfb as usize {
                let (mut r1_dep, mut r2_dep) = (0u32, 0u32);
                if is_noise(ics_left, g, sfb) {
                    let begin = (base + usize::from(ics_left.swb_offset[sfb])).min(frame_len);
                    let end = (base + usize::from(ics_left.swb_offset[sfb + 1])).min(frame_len);
                    r1_dep = *r1;
                    r2_dep = *r2;
                    gen_rand_vector(&mut spec_left[begin..], ics_left.scale_factors[g][sfb], end.wrapping_sub(begin), r1, r2);
                }
                if let (Some(ir), Some(sr)) = (ics_right, spec_right.as_deref_mut()) {
                    if is_noise(ir, g, sfb) {
                        let begin = (base + usize::from(ir.swb_offset[sfb])).min(frame_len);
                        let end = (base + usize::from(ir.swb_offset[sfb + 1])).min(frame_len);
                        if channel_pair && is_noise(ics_left, g, sfb) && ((ics_left.ms_mask_present == 1 && ics_left.ms_used[g][sfb] != 0) || ics_left.ms_mask_present == 2) {
                            gen_rand_vector(&mut sr[begin..], ir.scale_factors[g][sfb], end.wrapping_sub(begin), &mut r1_dep, &mut r2_dep);
                        } else {
                            gen_rand_vector(&mut sr[begin..], ir.scale_factors[g][sfb], end.wrapping_sub(begin), r1, r2);
                        }
                    }
                }
            }
            group += 1;
        }
    }
}

fn ms_decode(ics: &IcStream, icsr: &IcStream, l_spec: &mut [f32], r_spec: &mut [f32]) {
    if ics.ms_mask_present < 1 {
        return;
    }
    let nshort = FRAME / 8;
    let mut group = 0usize;
    for g in 0..ics.num_window_groups as usize {
        for _ in 0..ics.window_group_length[g] {
            for sfb in 0..ics.max_sfb as usize {
                if (ics.ms_used[g][sfb] != 0 || ics.ms_mask_present == 2) && is_intensity(icsr, g, sfb) == 0 && !is_noise(ics, g, sfb) {
                    let end = ics.swb_offset[sfb + 1].min(ics.swb_offset_max) as usize;
                    for i in usize::from(ics.swb_offset[sfb])..end {
                        let k = group * nshort + i;
                        let tmp = l_spec[k] - r_spec[k];
                        l_spec[k] += r_spec[k];
                        r_spec[k] = tmp;
                    }
                }
            }
            group += 1;
        }
    }
}

fn is_decode(ics: &IcStream, icsr: &IcStream, l_spec: &mut [f32], r_spec: &mut [f32]) {
    let nshort = FRAME / 8;
    let mut group = 0usize;
    for g in 0..icsr.num_window_groups as usize {
        for _ in 0..icsr.window_group_length[g] {
            for sfb in 0..icsr.max_sfb as usize {
                let ii = is_intensity(icsr, g, sfb);
                if ii != 0 {
                    let sf = icsr.scale_factors[g][sfb].clamp(-120, 120);
                    let scale = faad_pow_half(0.25 * f64::from(sf)) as f32;
                    let end = icsr.swb_offset[sfb + 1].min(ics.swb_offset_max) as usize;
                    for i in usize::from(icsr.swb_offset[sfb])..end {
                        let idx = group * nshort + i;
                        r_spec[idx] = l_spec[idx] * scale;
                        if ii != invert_intensity(ics, g, sfb) {
                            r_spec[idx] = -r_spec[idx];
                        }
                    }
                }
            }
            group += 1;
        }
    }
}

const TNS_COEF_0_3: [f64; 16] = [0.0, 0.4338837391, 0.7818314825, 0.9749279122, -0.9848077530, -0.8660254038, -0.6427876097, -0.3420201433, -0.4338837391, -0.7818314825, -0.9749279122, -0.9749279122, -0.9848077530, -0.8660254038, -0.6427876097, -0.3420201433];
const TNS_COEF_0_4: [f64; 16] = [0.0, 0.2079116908, 0.4067366431, 0.5877852523, 0.7431448255, 0.8660254038, 0.9510565163, 0.9945218954, -0.9957341763, -0.9618256432, -0.8951632914, -0.7980172273, -0.6736956436, -0.5264321629, -0.3612416662, -0.1837495178];
const TNS_COEF_1_3: [f64; 16] = [0.0, 0.4338837391, -0.6427876097, -0.3420201433, 0.9749279122, 0.7818314825, -0.6427876097, -0.3420201433, -0.4338837391, -0.7818314825, -0.6427876097, -0.3420201433, -0.7818314825, -0.4338837391, -0.6427876097, -0.3420201433];
const TNS_COEF_1_4: [f64; 16] = [0.0, 0.2079116908, 0.4067366431, 0.5877852523, -0.6736956436, -0.5264321629, -0.3612416662, -0.1837495178, 0.9945218954, 0.9510565163, 0.8660254038, 0.7431448255, -0.6736956436, -0.5264321629, -0.3612416662, -0.1837495178];

const TNS_MAX_ORDER: usize = 20;

fn tns_decode_coef(order: usize, coef_res_bits: u8, coef_compress: u8, coef: &[u8; 32], a: &mut [f32; TNS_MAX_ORDER + 1]) {
    let table_index = 2 * usize::from(coef_compress != 0) + usize::from(coef_res_bits != 3);
    let tab = [&TNS_COEF_0_3, &TNS_COEF_0_4, &TNS_COEF_1_3, &TNS_COEF_1_4][table_index];
    let mut tmp2 = [0.0f32; TNS_MAX_ORDER + 1];
    let mut b = [0.0f32; TNS_MAX_ORDER + 1];
    for i in 0..order {
        tmp2[i] = tab[usize::from(coef[i]) & 15] as f32;
    }
    a[0] = 1.0;
    for m in 1..=order {
        a[m] = tmp2[m - 1];
        for i in 1..m {
            b[i] = a[i] + a[m] * a[m - i];
        }
        for i in 1..m {
            a[i] = b[i];
        }
    }
}

fn tns_ar_filter(spec: &mut [f32], start: i32, size: usize, inc: i32, lpc: &[f32; TNS_MAX_ORDER + 1], order: usize) {
    let mut state = [0.0f32; 2 * TNS_MAX_ORDER];
    let mut state_index = 0i32;
    let mut pos = start;
    for _ in 0..size {
        let mut y = 0.0f32;
        for j in 0..order {
            y += state[state_index as usize + j] * lpc[j + 1];
        }
        y = spec[pos as usize] - y;
        state_index -= 1;
        if state_index < 0 {
            state_index = order as i32 - 1;
        }
        state[state_index as usize] = y;
        state[state_index as usize + order] = y;
        spec[pos as usize] = y;
        pos += inc;
    }
}

fn tns_decode_frame(ics: &IcStream, sr_index: u8, spec: &mut [f32]) {
    if ics.tns_data_present == 0 {
        return;
    }
    let nshort = FRAME / 8;
    let is_short = ics.window_sequence == 2;
    for w in 0..ics.num_windows as usize {
        let mut bottom = i32::from(ics.num_swb);
        for f in 0..ics.tns.n_filt[w] as usize {
            let top = bottom;
            bottom = (top - i32::from(ics.tns.length[w][f])).max(0);
            let order = (ics.tns.order[w][f] as usize).min(TNS_MAX_ORDER);
            if order == 0 {
                continue;
            }
            let mut lpc = [0.0f32; TNS_MAX_ORDER + 1];
            tns_decode_coef(order, ics.tns.coef_res[w] + 3, ics.tns.coef_compress[w][f], &ics.tns.coef[w][f], &mut lpc);
            let lim = i32::from(max_tns_sfb(sr_index, is_short));
            let mut start = bottom.min(lim);
            start = start.min(i32::from(ics.max_sfb));
            let start_off = i32::from(ics.swb_offset[start as usize].min(ics.swb_offset_max));
            let mut end = top.min(lim);
            end = end.min(i32::from(ics.max_sfb));
            let end_off = i32::from(ics.swb_offset[end as usize].min(ics.swb_offset_max));
            let size = end_off - start_off;
            if size <= 0 {
                continue;
            }
            let (inc, st) = if ics.tns.direction[w][f] != 0 { (-1, end_off - 1) } else { (1, start_off) };
            tns_ar_filter(spec, (w * nshort) as i32 + st, size as usize, inc, &lpc, order);
        }
    }
}

impl crate::mp4audio::AacDec for AacLc {
    fn open(&mut self, asc: &[u8]) -> Option<(u32, u8)> {
        AacLc::open(self, asc)
    }
    fn decode(&mut self, data: &[u8]) -> Option<(u32, u8, u32)> {
        let fi = AacLc::decode(self, data)?;
        Some((fi.samples, fi.channels, fi.samplerate))
    }
    fn pcm(&self) -> &[i16] {
        AacLc::pcm(self)
    }
    fn close(&mut self) {
        AacLc::close(self);
    }
}

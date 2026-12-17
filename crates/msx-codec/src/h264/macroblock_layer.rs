// made in Kim.T.W. 수정일 : 2026-12-07
//! 매크로블록 층 해석 (원본 `h264bsd_macroblock_layer.c` 의 해석 부분: `h264bsdDecodeMacroblockLayer`·예측 정보·잔차 읽기).
//! 복원(`h264bsdDecodeMacroblock`)은 R3b — 인트라·인터 예측과 변환이 들어올 때 옮긴다.

use super::bits::{StrmData, exp_golomb_mapped, exp_golomb_signed, exp_golomb_truncated, exp_golomb_unsigned};
use super::cavlc::decode_residual_block_cavlc;
use super::neighbour::{MB_CURR, NO_MB, is_neighbour_available, neighbour_4x4_block_a, neighbour_4x4_block_b};
use super::slice_header::is_i_slice;
use super::{END_OF_STREAM, NOK, OK};

// 매크로블록 종류 (원본 `mbType_e`)
pub const P_SKIP: u32 = 0;
pub const P_L0_16X16: u32 = 1;
pub const P_L0_L0_16X8: u32 = 2;
pub const P_L0_L0_8X16: u32 = 3;
pub const P_8X8REF0: u32 = 5;
pub const I_4X4: u32 = 6;
pub const I_16X16_0_0_0: u32 = 7;
pub const I_16X16_0_0_1: u32 = 19;
pub const I_PCM: u32 = 31;

// 예측 방식 (원본 `mbPartPredMode_e`)
pub const PRED_MODE_INTRA4X4: u32 = 0;
pub const PRED_MODE_INTRA16X16: u32 = 1;
pub const PRED_MODE_INTER: u32 = 2;

/// 움직임 벡터 (원본 `mv_t`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mv {
    pub hor: i16,
    pub ver: i16,
}

#[derive(Clone, Debug)]
pub struct MbPred {
    pub prev_intra4x4_pred_mode_flag: [u32; 16],
    pub rem_intra4x4_pred_mode: [u32; 16],
    pub intra_chroma_pred_mode: u32,
    pub ref_idx_l0: [u32; 4],
    pub mvd_l0: [Mv; 4],
}

impl MbPred {
    pub const fn zero() -> Self {
        Self { prev_intra4x4_pred_mode_flag: [0; 16], rem_intra4x4_pred_mode: [0; 16], intra_chroma_pred_mode: 0, ref_idx_l0: [0; 4], mvd_l0: [Mv { hor: 0, ver: 0 }; 4] }
    }
}

#[derive(Clone, Debug)]
pub struct SubMbPred {
    pub sub_mb_type: [u32; 4],
    pub ref_idx_l0: [u32; 4],
    pub mvd_l0: [[Mv; 4]; 4],
}

/// 잔차 (원본 `residual_t`, OMXDL 아닌 쪽): 블록 24 = 루마 DC, 25 = 크로마 DC(Cb 4 + Cr 4), 0~15 루마, 16~23 크로마 AC
#[derive(Clone, Debug)]
pub struct Residual {
    pub total_coeff: [i16; 27],
    pub level: [[i32; 16]; 26],
    pub coeff_map: [u32; 24],
}

#[derive(Clone, Debug)]
pub struct MacroblockLayer {
    pub mb_type: u32,
    pub coded_block_pattern: u32,
    pub mb_qp_delta: i32,
    pub mb_pred: MbPred,
    pub sub_mb_pred: SubMbPred,
    pub residual: Residual,
}

impl MacroblockLayer {
    pub const fn zero() -> Self {
        Self {
            mb_type: 0,
            coded_block_pattern: 0,
            mb_qp_delta: 0,
            mb_pred: MbPred { prev_intra4x4_pred_mode_flag: [0; 16], rem_intra4x4_pred_mode: [0; 16], intra_chroma_pred_mode: 0, ref_idx_l0: [0; 4], mvd_l0: [Mv { hor: 0, ver: 0 }; 4] },
            sub_mb_pred: SubMbPred { sub_mb_type: [0; 4], ref_idx_l0: [0; 4], mvd_l0: [[Mv { hor: 0, ver: 0 }; 4]; 4] },
            residual: Residual { total_coeff: [0; 27], level: [[0; 16]; 26], coeff_map: [0; 24] },
        }
    }

    /// 앞에서 0 으로 지움 (큰 상자라 새 값을 만들어 대입하지 않고 칸마다)
    fn clear(&mut self) {
        self.mb_type = 0;
        self.coded_block_pattern = 0;
        self.mb_qp_delta = 0;
        self.mb_pred.prev_intra4x4_pred_mode_flag = [0; 16];
        self.mb_pred.rem_intra4x4_pred_mode = [0; 16];
        self.mb_pred.intra_chroma_pred_mode = 0;
        self.mb_pred.ref_idx_l0 = [0; 4];
        self.mb_pred.mvd_l0 = [Mv::default(); 4];
        self.sub_mb_pred.sub_mb_type = [0; 4];
        self.sub_mb_pred.ref_idx_l0 = [0; 4];
        self.sub_mb_pred.mvd_l0 = [[Mv::default(); 4]; 4];
        self.residual.total_coeff = [0; 27];
        for l in self.residual.level.iter_mut() {
            *l = [0; 16];
        }
        self.residual.coeff_map = [0; 24];
    }
}

/// 한 매크로블록의 저장 (원본 `mbStorage_t`). 이웃은 배열 번호([`NO_MB`] = 없음), 기준 그림 주소는 R3b 에서 DPB 칸 번호로 채운다
#[derive(Clone, Debug)]
pub struct MbStorage {
    pub mb_type: u32,
    pub slice_id: u32,
    pub disable_deblocking_filter_idc: u32,
    pub filter_offset_a: i32,
    pub filter_offset_b: i32,
    pub qp_y: u32,
    pub chroma_qp_index_offset: i32,
    pub total_coeff: [i16; 27],
    pub intra4x4_pred_mode: [u8; 16],
    pub ref_pic: [u32; 4],
    pub ref_addr: [u32; 4],
    pub mv: [Mv; 16],
    pub decoded: u32,
    pub mb_a: u32,
    pub mb_b: u32,
    pub mb_c: u32,
    pub mb_d: u32,
}

impl MbStorage {
    pub const fn zero() -> Self {
        Self {
            mb_type: 0,
            slice_id: 0,
            disable_deblocking_filter_idc: 0,
            filter_offset_a: 0,
            filter_offset_b: 0,
            qp_y: 0,
            chroma_qp_index_offset: 0,
            total_coeff: [0; 27],
            intra4x4_pred_mode: [0; 16],
            ref_pic: [0; 4],
            ref_addr: [0; 4],
            mv: [Mv { hor: 0, ver: 0 }; 16],
            decoded: 0,
            mb_a: NO_MB,
            mb_b: NO_MB,
            mb_c: NO_MB,
            mb_d: NO_MB,
        }
    }
}

const DC_COEFF_INDEX: [u32; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];

/// 루마 DC → 블록 번호 표 (복원에서 씀)
pub fn dc_coeff_index() -> &'static [u32; 16] {
    &DC_COEFF_INDEX
}

pub fn mb_part_pred_mode(mb_type: u32) -> u32 {
    if mb_type <= P_8X8REF0 {
        PRED_MODE_INTER
    } else if mb_type == I_4X4 {
        PRED_MODE_INTRA4X4
    } else {
        PRED_MODE_INTRA16X16
    }
}

pub fn num_mb_part(mb_type: u32) -> u32 {
    match mb_type {
        P_L0_16X16 | P_SKIP => 1,
        P_L0_L0_16X8 | P_L0_L0_8X16 => 2,
        _ => 4,
    }
}

pub fn num_sub_mb_part(sub_mb_type: u32) -> u32 {
    match sub_mb_type {
        0 => 1,
        1 | 2 => 2,
        _ => 4,
    }
}

pub fn sub_mb_part_mode(sub_mb_type: u32) -> u32 {
    sub_mb_type
}

/// I_16x16 의 예측 모드 (원본 `h264bsdPredModeIntra16x16`)
pub fn pred_mode_intra16x16(mb_type: u32) -> u32 {
    (mb_type - I_16X16_0_0_0) & 0x3
}

fn cbp_intra16x16(mb_type: u32) -> u32 {
    let mut cbp = if mb_type >= I_16X16_0_0_1 { 15 } else { 0 };
    let mut tmp = (mb_type - I_16X16_0_0_0) >> 2;
    if tmp > 2 {
        tmp -= 3;
    }
    cbp += tmp << 4;
    cbp
}

fn decode_mb_pred(s: &mut StrmData<'_>, p: &mut MbPred, mb_type: u32, num_ref_idx_active: u32) -> u32 {
    let mut value = 0u32;
    let mode = mb_part_pred_mode(mb_type);
    if mode == PRED_MODE_INTER {
        if num_ref_idx_active > 1 {
            for j in 0..num_mb_part(mb_type) as usize {
                let tmp = exp_golomb_truncated(s, &mut value, num_ref_idx_active > 2);
                if tmp != OK || value >= num_ref_idx_active {
                    return NOK;
                }
                p.ref_idx_l0[j] = value;
            }
        }
        for j in 0..num_mb_part(mb_type) as usize {
            let mut itmp = 0i32;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            p.mvd_l0[j].hor = itmp as i16;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            p.mvd_l0[j].ver = itmp as i16;
        }
        return OK;
    }
    if mode == PRED_MODE_INTRA4X4 {
        let mut i = 0usize;
        for _ in 0..2 {
            let mut value = s.show_bits32();
            let mut tmp = 0u32;
            for _ in 0..8 {
                p.prev_intra4x4_pred_mode_flag[i] = u32::from(value & 0x8000_0000 != 0);
                value <<= 1;
                if p.prev_intra4x4_pred_mode_flag[i] == 0 {
                    p.rem_intra4x4_pred_mode[i] = value >> 29;
                    value <<= 3;
                    tmp += 1;
                }
                i += 1;
            }
            if s.flush_bits(8 + 3 * tmp) == END_OF_STREAM {
                return NOK;
            }
        }
    }
    // (INTRA4x4 는 이어서 INTRA16x16 처럼 크로마 예측 모드도 읽는다)
    let tmp = exp_golomb_unsigned(s, &mut value);
    if tmp != OK || value > 3 {
        return NOK;
    }
    p.intra_chroma_pred_mode = value;
    OK
}

fn decode_sub_mb_pred(s: &mut StrmData<'_>, p: &mut SubMbPred, mb_type: u32, num_ref_idx_active: u32) -> u32 {
    let mut value = 0u32;
    for i in 0..4 {
        let tmp = exp_golomb_unsigned(s, &mut value);
        if tmp != OK || value > 3 {
            return NOK;
        }
        p.sub_mb_type[i] = value;
    }
    if num_ref_idx_active > 1 && mb_type != P_8X8REF0 {
        for i in 0..4 {
            let tmp = exp_golomb_truncated(s, &mut value, num_ref_idx_active > 2);
            if tmp != OK || value >= num_ref_idx_active {
                return NOK;
            }
            p.ref_idx_l0[i] = value;
        }
    }
    for i in 0..4 {
        for j in 0..num_sub_mb_part(p.sub_mb_type[i]) as usize {
            let mut itmp = 0i32;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            p.mvd_l0[i][j].hor = itmp as i16;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK {
                return tmp;
            }
            p.mvd_l0[i][j].ver = itmp as i16;
        }
    }
    OK
}

/// 블록의 nC(주변 계수 수 평균, 원본 `DetermineNc`)
fn determine_nc(mbs: &[MbStorage], cur: u32, block_index: usize, total_coeff: &[i16; 27]) -> u32 {
    let na = neighbour_4x4_block_a(block_index);
    let nb = neighbour_4x4_block_b(block_index);
    let (ai, bi) = (usize::from(na.index), usize::from(nb.index));
    let m = &mbs[cur as usize];
    let n: i32;
    if na.mb == MB_CURR && nb.mb == MB_CURR {
        n = (i32::from(total_coeff[ai]) + i32::from(total_coeff[bi]) + 1) >> 1;
    } else if na.mb == MB_CURR {
        let mut v = i32::from(total_coeff[ai]);
        if is_neighbour_available(mbs, cur, m.mb_b) {
            v = (v + i32::from(mbs[m.mb_b as usize].total_coeff[bi]) + 1) >> 1;
        }
        n = v;
    } else if nb.mb == MB_CURR {
        let mut v = i32::from(total_coeff[bi]);
        if is_neighbour_available(mbs, cur, m.mb_a) {
            v = (v + i32::from(mbs[m.mb_a as usize].total_coeff[ai]) + 1) >> 1;
        }
        n = v;
    } else {
        let (mut v, mut have) = (0i32, false);
        if is_neighbour_available(mbs, cur, m.mb_a) {
            v = i32::from(mbs[m.mb_a as usize].total_coeff[ai]);
            have = true;
        }
        if is_neighbour_available(mbs, cur, m.mb_b) {
            v = if have { (v + i32::from(mbs[m.mb_b as usize].total_coeff[bi]) + 1) >> 1 } else { i32::from(mbs[m.mb_b as usize].total_coeff[bi]) };
        }
        n = v;
    }
    n as u32
}

fn decode_residual(s: &mut StrmData<'_>, r: &mut Residual, mbs: &[MbStorage], cur: u32, mb_type: u32, mut coded_block_pattern: u32) -> u32 {
    let is16x16;
    if mb_part_pred_mode(mb_type) == PRED_MODE_INTRA16X16 {
        let nc = determine_nc(mbs, cur, 0, &r.total_coeff) as i32;
        let tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[24 * 16..], nc, 16);
        if tmp & 0xF != OK {
            return tmp;
        }
        r.total_coeff[24] = ((tmp >> 4) & 0xFF) as i16;
        is16x16 = true;
    } else {
        is16x16 = false;
    }
    let mut block_index = 0usize;
    for _ in 0..4 {
        let block_coded = coded_block_pattern & 1;
        coded_block_pattern >>= 1;
        if block_coded != 0 {
            for _ in 0..4 {
                let nc = determine_nc(mbs, cur, block_index, &r.total_coeff) as i32;
                let tmp;
                if is16x16 {
                    tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[block_index * 16 + 1..], nc, 15);
                    r.coeff_map[block_index] = tmp >> 15;
                } else {
                    tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[block_index * 16..], nc, 16);
                    r.coeff_map[block_index] = tmp >> 16;
                }
                if tmp & 0xF != OK {
                    return tmp;
                }
                r.total_coeff[block_index] = ((tmp >> 4) & 0xFF) as i16;
                block_index += 1;
            }
        } else {
            block_index += 4;
        }
    }
    let block_coded = coded_block_pattern & 0x3;
    if block_coded != 0 {
        let tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[25 * 16..], -1, 4);
        if tmp & 0xF != OK {
            return tmp;
        }
        r.total_coeff[25] = ((tmp >> 4) & 0xFF) as i16;
        let tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[25 * 16 + 4..], -1, 4);
        if tmp & 0xF != OK {
            return tmp;
        }
        r.total_coeff[26] = ((tmp >> 4) & 0xFF) as i16;
    }
    let block_coded = coded_block_pattern & 0x2;
    if block_coded != 0 {
        for _ in 0..8 {
            let nc = determine_nc(mbs, cur, block_index, &r.total_coeff) as i32;
            let tmp = decode_residual_block_cavlc(s, &mut r.level.as_flattened_mut()[block_index * 16 + 1..], nc, 15);
            if tmp & 0xF != OK {
                return tmp;
            }
            r.total_coeff[block_index] = ((tmp >> 4) & 0xFF) as i16;
            r.coeff_map[block_index] = tmp >> 15;
            block_index += 1;
        }
    }
    OK
}

/// 매크로블록 층 해석 (원본 `h264bsdDecodeMacroblockLayer`). `mbs[cur]` 는 이웃·조각 번호가 이미 정해진 칸
pub fn decode_macroblock_layer(s: &mut StrmData<'_>, layer: &mut MacroblockLayer, mbs: &[MbStorage], cur: u32, slice_type: u32, num_ref_idx_active: u32) -> u32 {
    layer.clear();
    let mut value = 0u32;
    let tmp = exp_golomb_unsigned(s, &mut value);
    if is_i_slice(slice_type) {
        if value.wrapping_add(6) > 31 || tmp != OK {
            return NOK;
        }
        layer.mb_type = value + 6;
    } else {
        if value.wrapping_add(1) > 31 || tmp != OK {
            return NOK;
        }
        layer.mb_type = value + 1;
    }
    if layer.mb_type == I_PCM {
        while !s.is_byte_aligned() {
            if s.get_bits(1) != 0 {
                return NOK;
            }
        }
        for i in 0..384usize {
            let v = s.get_bits(8);
            if v == END_OF_STREAM {
                return NOK;
            }
            layer.residual.level[i / 16][i % 16] = v as i32;
        }
    } else {
        let part_mode = mb_part_pred_mode(layer.mb_type);
        let tmp = if part_mode == PRED_MODE_INTER && num_mb_part(layer.mb_type) == 4 {
            decode_sub_mb_pred(s, &mut layer.sub_mb_pred, layer.mb_type, num_ref_idx_active)
        } else {
            decode_mb_pred(s, &mut layer.mb_pred, layer.mb_type, num_ref_idx_active)
        };
        if tmp != OK {
            return tmp;
        }
        if part_mode != PRED_MODE_INTRA16X16 {
            let tmp = exp_golomb_mapped(s, &mut value, part_mode == PRED_MODE_INTRA4X4);
            if tmp != OK {
                return tmp;
            }
            layer.coded_block_pattern = value;
        } else {
            layer.coded_block_pattern = cbp_intra16x16(layer.mb_type);
        }
        if layer.coded_block_pattern != 0 || part_mode == PRED_MODE_INTRA16X16 {
            let mut itmp = 0i32;
            let tmp = exp_golomb_signed(s, &mut itmp);
            if tmp != OK || !(-26..=25).contains(&itmp) {
                return NOK;
            }
            layer.mb_qp_delta = itmp;
            let cbp = layer.coded_block_pattern;
            let mb_type = layer.mb_type;
            let tmp = decode_residual(s, &mut layer.residual, mbs, cur, mb_type, cbp);
            if tmp != OK {
                return tmp;
            }
        }
    }
    OK
}

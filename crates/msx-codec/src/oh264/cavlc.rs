// made in Kim.T.W. 수정일 : 2026-11-28
//! CAVLC 잔차 블록·인터 MB 구문 — 담당: cavlc.
//!
//! 원본: `decoder/core/src/parse_mb_syn_cavlc.cpp` 중 `BsStartCavlc`/`BsEndCavlc` (669~682), `CavlcGetTrailingOnesAndTotalCoeff` (683), `CavlcGetLevelVal` (731),
//! `CavlcGetTotalZeros` (784), `CavlcGetRunBefore` (815), `WelsResidualBlockCavlc` (860), `WelsResidualBlockCavlc8x8` (979), `ParseInterInfo` (1066), `ParseInterBInfo` (1328).
//! (같은 파일 앞쪽 56~668 줄의 이웃 캐시 채우기·인트라 모드 검사는 `mb.rs` 담당.)
//!
//! ## 원본과 다른 점 (읽는 값은 같음)
//! - 원본은 `SReadBitsCache`(32비트 캐시 + 16비트씩 보충)로 읽는다. 여기서는 `BitReader` 의 바이트 조각 위에서 매번 32비트 창(`win`)을 직접 만든다.
//!   원본의 보충 규칙(`uiRemainBits`)은 "한 번에 읽는 필드는 항상 캐시 안에 유효 비트가 충분" 하도록 짜여 있으므로 창이 같은 값을 준다
//!   (접두 0 이 17개 이상인 손상 열은 어느 쪽이든 오류).
//! - `BsStartCavlc`/`BsEndCavlc` 는 `iIndex`(읽은 비트 위치) ↔ 포인터·캐시 변환이므로 `BitReader::pos()` 에서는 할 일이 없다.
//! - 잔차 읽기는 원본처럼 **오류일 때 읽은 위치를 바꾸지 않고**(`pBs->iIndex` 는 성공 경로에서만 증가) 돌아온다.
//! - 원본 `pCtx->bMbRefConcealed` 대입은 (오류 은폐 꺼짐에서는 MB 마다 `false` 로 되돌려지고 통계만 만듦) 출력에 영향이 없어 옮기지 않음.
//! - 움직임 벡터 예측 `iMotionPredFlag`(SVC 전용: AVC 에서는 늘 0)·`WELS_CHECK_SE_BOTH_WARNING`(로그만)는 생략.
//!
//! ## inter.rs 와의 규약 (inter.rs 가 이미 이렇게 구현됨)
//! - `pred_mv`·`pred_inter_16x8_mv`·`pred_inter_8x16_mv` 의 `index` = 원본 `iPartIdx`. `update_p16x8/8x16_motion_info` 는 `&mut MbCache` 로 캐시에도 씀.
//! - 직접 모드: B_Direct_16x16 은 `predict_direct_motion(cache, false)`(= `pred_direct`), B_8x8 의 직접 서브 블록은 원본 흐름 그대로
//!   `pred_direct` 한 번 + `fill_spatial_direct_8x8_mv`/`fill_temporal_direct_8x8_mv`(+`map_col_to_list0`, `update_8x8_ref_idx`) 를 이 파일이 호출한다.
//!
//! 이 모듈이 부르는 것: `bits`, `tables`, `basis`, `inter`. 이 모듈을 부르는 것: `mb`.
#![allow(clippy::too_many_arguments, clippy::needless_range_loop, clippy::collapsible_if, clippy::needless_late_init)]

use super::basis::*;
use super::bits::BitReader;
use super::errors::*;
use super::inter::{pred_inter_16x8_mv, pred_inter_8x16_mv, pred_mv, DirectOut};
use super::tables::*;
use super::types::*;

/// cavlc 전용 상태 (원본 `SVlcTable` 은 상수 표를 직접 쓰므로 비어 있음)
#[derive(Clone, Copy, Default)]
pub struct CavlcState {}

// ---------------------------------------------------------------------------------------------------------------------
// 비트 창과 VLC 표 (순수 함수 층)
// ---------------------------------------------------------------------------------------------------------------------

/// 비트 위치 `pos` 부터 32비트 (끝 너머는 0). 원본 `uiCache32Bit` 의 앞쪽 유효 비트와 같은 값.
#[inline]
fn win(buf: &[u8], pos: usize) -> u32 {
    let b = pos >> 3;
    let s = (pos & 7) as u32;
    let g = |i: usize| -> u64 { u64::from(buf.get(b + i).copied().unwrap_or(0)) };
    let v = (g(0) << 32) | (g(1) << 24) | (g(2) << 16) | (g(3) << 8) | g(4);
    ((v >> (8 - s)) & 0xFFFF_FFFF) as u32
}

/// 원본 `GetPrefixBits` (dec_golomb.h:110): 앞 0 의 수 + 1 (값 0 이면 32)
#[inline]
fn prefix_bits(v: u32) -> u32 {
    if v == 0 {
        32
    } else {
        v.leading_zeros() + 1
    }
}

#[inline]
fn entry(tab: &[[u8; 2]], i: u32) -> [u8; 2] {
    tab.get(i as usize).copied().unwrap_or([0, 0])
}

/// `kpCoeffTokenVlcTable[nm + 1][v]` (2단계 표)
fn token_sub(nm: usize, v: usize) -> &'static [[u8; 2]] {
    match (nm, v) {
        (0, 0) => &VLC_TABLE_0_0,
        (0, 1) => &VLC_TABLE_0_1,
        (0, 2) => &VLC_TABLE_0_2,
        (0, 3) => &VLC_TABLE_0_3,
        (1, 0) => &VLC_TABLE_1_0,
        (1, 1) => &VLC_TABLE_1_1,
        (1, 2) => &VLC_TABLE_1_2,
        (1, 3) => &VLC_TABLE_1_3,
        (2, 0) => &VLC_TABLE_2_0,
        (2, 1) => &VLC_TABLE_2_1,
        (2, 2) => &VLC_TABLE_2_2,
        (2, 3) => &VLC_TABLE_2_3,
        (2, 4) => &VLC_TABLE_2_4,
        (2, 5) => &VLC_TABLE_2_5,
        (2, 6) => &VLC_TABLE_2_6,
        (2, 7) => &VLC_TABLE_2_7,
        _ => &[],
    }
}

/// `kpTotalZerosTable[chroma][tc - 1]`
fn total_zeros_table(chroma_dc: bool, tc: usize) -> &'static [[u8; 2]] {
    if chroma_dc {
        return match tc {
            1 => &TOTAL_ZEROS_CHROMA_TABLE0,
            2 => &TOTAL_ZEROS_CHROMA_TABLE1,
            3 => &TOTAL_ZEROS_CHROMA_TABLE2,
            _ => &[],
        };
    }
    match tc {
        1 => &TOTAL_ZEROS_TABLE0,
        2 => &TOTAL_ZEROS_TABLE1,
        3 => &TOTAL_ZEROS_TABLE2,
        4 => &TOTAL_ZEROS_TABLE3,
        5 => &TOTAL_ZEROS_TABLE4,
        6 => &TOTAL_ZEROS_TABLE5,
        7 => &TOTAL_ZEROS_TABLE6,
        8 => &TOTAL_ZEROS_TABLE7,
        9 => &TOTAL_ZEROS_TABLE8,
        10 => &TOTAL_ZEROS_TABLE9,
        11 => &TOTAL_ZEROS_TABLE10,
        12 => &TOTAL_ZEROS_TABLE11,
        13 => &TOTAL_ZEROS_TABLE12,
        14 => &TOTAL_ZEROS_TABLE13,
        15 => &TOTAL_ZEROS_TABLE14,
        _ => &[],
    }
}

/// `kpZeroTable[zl - 1]`
fn zero_left_table(zl: usize) -> &'static [[u8; 2]] {
    match zl {
        1 => &ZERO_LEFT_TABLE0,
        2 => &ZERO_LEFT_TABLE1,
        3 => &ZERO_LEFT_TABLE2,
        4 => &ZERO_LEFT_TABLE3,
        5 => &ZERO_LEFT_TABLE4,
        6 => &ZERO_LEFT_TABLE5,
        _ => &ZERO_LEFT_TABLE6,
    }
}

/// 원본 `CavlcGetTrailingOnesAndTotalCoeff` (683). 돌려줌 = (읽은 비트 수, trailing_ones, total_coeff)
fn get_trailing_ones_and_total_coeff(buf: &[u8], p: usize, chroma_dc: bool, nc: i32) -> (i32, u8, u8) {
    let used: u32;
    let idx: u8;
    if chroma_dc {
        let e = entry(&VLC_CHROMA_TABLE, win(buf, p) >> 24);
        idx = e[0];
        used = u32::from(e[1]);
    } else {
        let nm = NC_MAP_TABLE.get(nc as usize).copied().unwrap_or(0) as usize;
        if nm <= 2 {
            let v = win(buf, p) >> 24;
            if v < u32::from(VLC_TABLE_NEED_MORE_BITS_THREAD[nm]) {
                let cnt = u32::from(match nm {
                    0 => VLC_TABLE_MORE_BITS_COUNT0.get(v as usize),
                    1 => VLC_TABLE_MORE_BITS_COUNT1.get(v as usize),
                    _ => VLC_TABLE_MORE_BITS_COUNT2.get(v as usize),
                }
                .copied()
                .unwrap_or(1));
                let iv = win(buf, p + 8) >> (32 - cnt);
                let e = entry(token_sub(nm, v as usize), iv);
                idx = e[0];
                used = 8 + u32::from(e[1]);
            } else {
                let tab: &[[u8; 2]] = match nm {
                    0 => &VLC_TABLE_0,
                    1 => &VLC_TABLE_1,
                    _ => &VLC_TABLE_2,
                };
                let e = entry(tab, v);
                idx = e[0];
                used = u32::from(e[1]);
            }
        } else {
            let v = win(buf, p) >> 26;
            idx = entry(&VLC_TABLE_3, v)[0];
            used = 6;
        }
    }
    let t = VLC_TRAILING_ONE_TOTAL_COEFF_TABLE.get(usize::from(idx)).copied().unwrap_or([0, 0]);
    (used as i32, t[0], t[1])
}

/// 원본 `CavlcGetLevelVal` (731). 실패 = -1, 성공 = 읽은 비트 수. `level[0..total]` 을 채움
fn get_level_val(buf: &[u8], p0: usize, level: &mut [i32; 16], total: u8, trailing: u8) -> i32 {
    let mut p = p0;
    let total = usize::from(total);
    let trailing = usize::from(trailing);
    let w = win(buf, p);
    let mut i = 0usize;
    while i < trailing {
        level[i] = 1 - (((w >> (30 - i as u32)) & 0x02) as i32);
        i += 1;
    }
    p += trailing;

    let mut suffix_length: i32 = i32::from(total > 10 && trailing < 3);
    while i < total {
        let pb = prefix_bits(win(buf, p)) as i32;
        if pb > 15 + 1 {
            return -1;
        }
        p += pb as usize;
        let level_prefix = pb - 1;
        let mut level_code: i32 = level_prefix.wrapping_shl(suffix_length as u32);
        let mut size = suffix_length;
        if level_prefix >= 14 {
            if 14 == level_prefix && 0 == suffix_length {
                size = 4;
            } else if 15 == level_prefix {
                size = 12;
                if suffix_length == 0 {
                    level_code += 15;
                }
            }
        }
        if size > 0 {
            level_code = level_code.wrapping_add((win(buf, p) >> (32 - size as u32)) as i32);
            p += size as usize;
        }
        level_code += i32::from((i == trailing) && (trailing < 3)) << 1;
        let mut lv = level_code.wrapping_add(2) >> 1;
        lv = lv.wrapping_sub((lv.wrapping_shl(1)) & (0i32.wrapping_sub(level_code & 1)));
        level[i] = lv;

        suffix_length += i32::from(suffix_length == 0);
        let threshold = 3i32 << (suffix_length - 1);
        suffix_length += i32::from(((lv > threshold) || (lv < -threshold)) && (suffix_length < 6));
        i += 1;
    }
    (p - p0) as i32
}

/// 원본 `CavlcGetTotalZeros` (784). 돌려줌 = (읽은 비트 수, zeros_left)
fn get_total_zeros(buf: &[u8], p: usize, total: u8, chroma_dc: bool) -> (i32, i32) {
    let tc = usize::from(total);
    let map: &[u8] = if chroma_dc { &TOTAL_ZEROS_BIT_NUM_CHROMA_MAP } else { &TOTAL_ZEROS_BIT_NUM_MAP };
    let count = u32::from(map.get(tc.wrapping_sub(1)).copied().unwrap_or(1));
    let v = win(buf, p) >> (32 - count);
    let e = entry(total_zeros_table(chroma_dc, tc), v);
    (i32::from(e[1]), i32::from(e[0]))
}

/// 원본 `CavlcGetRunBefore` (815). 실패 = -1, 성공 = 읽은 비트 수. `run[0..total]` 을 채움
fn get_run_before(buf: &[u8], p0: usize, run: &mut [i32; 16], total: u8, zeros_left0: i32) -> i32 {
    let mut p = p0;
    let mut zeros_left = zeros_left0;
    let total = usize::from(total);
    let mut i = 0usize;
    while i + 1 < total {
        if zeros_left > 0 {
            let count = u32::from(ZERO_LEFT_BIT_NUM_MAP.get(zeros_left as usize).copied().unwrap_or(3));
            let v = win(buf, p) >> (32 - count);
            if zeros_left < 7 {
                let e = entry(zero_left_table(zeros_left as usize), v);
                p += usize::from(e[1]);
                run[i] = i32::from(e[0]);
            } else {
                p += count as usize;
                let r = i32::from(entry(&ZERO_LEFT_TABLE6, v)[0]);
                if r < 7 {
                    run[i] = r;
                } else {
                    let pb = prefix_bits(win(buf, p));
                    run[i] = pb as i32 + 6;
                    if run[i] > zeros_left {
                        return -1;
                    }
                    p += pb as usize;
                }
            }
        } else {
            for r in run.iter_mut().take(total).skip(i) {
                *r = 0;
            }
            return (p - p0) as i32;
        }
        zeros_left -= run[i];
        i += 1;
    }
    if total > 0 {
        run[total - 1] = zeros_left;
    }
    (p - p0) as i32
}

/// `WELS_NON_ZERO_COUNT_AVERAGE` (macros.h:135): nC 계산 (int8 저장 의미)
#[inline]
fn nz_average(na: i8, nb: i8) -> i32 {
    let mut nc = (i32::from(na) + i32::from(nb) + 1) as i8;
    let both = na != -1 && nb != -1;
    nc = (i32::from(nc) >> u32::from(both)) as i8;
    nc = (i32::from(nc) + i32::from(na == -1 && nb == -1)) as i8;
    i32::from(nc)
}

/// 한 블록의 읽기 결과 (계수 배치 전)
struct Block {
    /// 읽은 비트 수 (성공 경로)
    used: i32,
    total: u8,
    level: [i32; 16],
    run: [i32; 16],
}

/// 잔차 블록 한 개의 구문 읽기 — `WelsResidualBlockCavlc` 와 `…8x8` 의 공통 앞부분 (nC → coeff_token → level → total_zeros → run_before).
/// `nzc_slot`: 비영 계수 수를 기록할 캐시 칸 (`None` = 기록 안 함: CHROMA_DC·I16_LUMA_DC). 원본처럼 오류 점검 앞에서 기록한다.
fn read_block(buf: &[u8], pos: usize, nzc: &mut [u8; 48], cur: usize, record_nzc: bool, chroma_dc: bool, max_num_coeff: i32) -> R<Block> {
    let na = nzc.get(cur.wrapping_sub(1)).copied().unwrap_or(0) as i8;
    let nb = nzc.get(cur.wrapping_sub(8)).copied().unwrap_or(0) as i8;
    let nc = nz_average(na, nb);

    let (used0, trailing, total) = get_trailing_ones_and_total_coeff(buf, pos, chroma_dc, nc);
    let mut blk = Block { used: used0, total, level: [0; 16], run: [0; 16] };
    if record_nzc {
        if let Some(c) = nzc.get_mut(cur) {
            *c = total;
        }
    }
    if total == 0 {
        return Ok(blk);
    }
    if trailing > 3 || total > 16 {
        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_CAVLC_INVALID_TOTAL_COEFF_OR_TRAILING_ONES));
    }
    let r = get_level_val(buf, pos + blk.used as usize, &mut blk.level, total, trailing);
    if r == -1 {
        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_CAVLC_INVALID_LEVEL));
    }
    blk.used += r;
    let zeros_left;
    if i32::from(total) < max_num_coeff {
        let (u, z) = get_total_zeros(buf, pos + blk.used as usize, total, chroma_dc);
        blk.used += u;
        zeros_left = z;
    } else {
        zeros_left = 0;
    }
    if zeros_left < 0 || zeros_left + i32::from(total) > max_num_coeff {
        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_CAVLC_INVALID_ZERO_LEFT));
    }
    let r = get_run_before(buf, pos + blk.used as usize, &mut blk.run, total, zeros_left);
    if r == -1 {
        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_CAVLC_INVALID_RUN_BEFORE));
    }
    blk.used += r;
    Ok(blk)
}

/// 4x4 스케일링 리스트 역양자화 표 (`pDequant_coeff4x4[m][qp]` = `dequant[(m*52 + qp)*16 ..]`) — 원본 `pDequant_coeff_buffer4x4[6][52][16]`
fn dq4(dequant: &[u16], m: i32, qp: usize) -> &[u16] {
    let base = (m.max(0) as usize * 52 + qp) * 16;
    dequant.get(base..base + 16).unwrap_or(&[0u16; 16])
}

/// 8x8 스케일링 리스트 역양자화 표 (`pDequant_coeff8x8[m][qp]` = `dequant[6*52*16 + (m*52 + qp)*64 ..]`) — 원본 `pDequant_coeff_buffer8x8[6][52][64]`
fn dq8(dequant: &[u16], m: i32, qp: usize) -> Option<&[u16]> {
    if m < 0 {
        return None;
    }
    let base = 6 * 52 * 16 + (m as usize * 52 + qp) * 64;
    dequant.get(base..base + 64)
}

// ---------------------------------------------------------------------------------------------------------------------
// Dec 층: 잔차
// ---------------------------------------------------------------------------------------------------------------------
impl Dec<'_> {
    /// 원본 `WelsResidualBlockCavlc` (parse_mb_syn_cavlc.cpp:860): 4x4 잔차 블록 하나를 읽어 `self.coef[coef_off + ...]` 에 (스캔표 `zigzag` 로 역스캔 + 역양자화) 쓰고,
    /// 비영 계수 수를 `cache.nzc[g_kuiCache48CountScan4Idx[index]]` 에 기록 (CHROMA_DC·I16_LUMA_DC 는 기록 안 함). `residual_property` = `basis::*`, `qp` = 해당 성분 QP.
    /// CHROMA_DC 는 2x2 변환·스케일, I16_LUMA_DC 는 4x4 DC 변환·스케일까지 여기서 한다 (원본과 같음).
    pub fn residual_block_cavlc(&mut self, br: &mut BitReader<'_>, cache: &mut MbCache, index: i32, max_num_coeff: i32, zigzag: &[u8], residual_property: i32, coef_off: usize, qp: u8) -> R<()> {
        let (mb_prop, rp) = get_mb_res_property(residual_property, true);
        let use_sl = self.params.use_scaling_list;
        let qpi = (usize::from(qp)).min(51);
        let cur = match CACHE48_COUNT_SCAN4_IDX.get(index as usize) {
            Some(&c) => usize::from(c),
            None => return Err(ERR_INFO_UNINIT),
        };
        let chroma_dc = rp == CHROMA_DC;
        let rec = rp != CHROMA_DC && rp != I16_LUMA_DC;
        let buf = br.buf();
        let pos = br.pos();
        let blk = read_block(buf, pos, &mut cache.nzc, cur, rec, chroma_dc, max_num_coeff)?;
        br.set_pos(pos + blk.used as usize);
        let total = usize::from(blk.total);
        if total == 0 {
            return Ok(());
        }
        let mut coeff_num: i32 = -1;
        let coef_len = self.coef.len();
        if rp == CHROMA_DC {
            for i in (0..total).rev() {
                coeff_num += blk.run[i] + 1;
                let j = zigzag.get(coeff_num as usize).copied().unwrap_or(0) as usize;
                if let Some(c) = self.coef.get_mut(coef_off + j) {
                    *c = blk.level[i] as i16;
                }
            }
            if let Some(b) = self.coef.get_mut(coef_off..coef_off + 49) {
                super::intra::chroma_dc_idct(b);
            }
            let dq0: i32 = if use_sl { i32::from(dq4(self.dequant, mb_prop, qpi)[0]) } else { i32::from(DEQUANT_COEFF[qpi][0]) };
            for j in 0..4 {
                let z = zigzag.get(j).copied().unwrap_or(0) as usize;
                if let Some(c) = self.coef.get_mut(coef_off + z) {
                    *c = if !use_sl { (i32::from(*c).wrapping_mul(dq0) >> 1) as i16 } else { ((i64::from(*c) * i64::from(dq0)) >> 5) as i16 };
                }
            }
        } else if rp == I16_LUMA_DC {
            for i in (0..total).rev() {
                coeff_num += blk.run[i] + 1;
                let j = zigzag.get(coeff_num as usize).copied().unwrap_or(0) as usize;
                if let Some(c) = self.coef.get_mut(coef_off + j) {
                    *c = blk.level[i] as i16;
                }
            }
            let qmul: i32 = if use_sl { i32::from(dq4(self.dequant, 0, qpi)[0]) } else { i32::from(DEQUANT_COEFF[qpi][0]) << 4 };
            if coef_off + 256 <= coef_len {
                super::intra::luma_dc_dequant_idct(&mut self.coef[coef_off..coef_off + 256], i32::from(qp), qmul as u16);
            }
        } else {
            let sl = dq4(self.dequant, mb_prop, qpi);
            for i in (0..total).rev() {
                coeff_num += blk.run[i] + 1;
                let j = zigzag.get(coeff_num as usize).copied().unwrap_or(0) as usize;
                let v = if !use_sl {
                    blk.level[i].wrapping_mul(i32::from(DEQUANT_COEFF[qpi][j & 7]))
                } else {
                    blk.level[i].wrapping_mul(i32::from(sl.get(j).copied().unwrap_or(0))).wrapping_add(8) >> 4
                };
                if let Some(c) = self.coef.get_mut(coef_off + j) {
                    *c = v as i16;
                }
            }
        }
        Ok(())
    }

    /// 원본 `WelsResidualBlockCavlc8x8` (979): 8x8 변환 MB 의 4x4 네 조각 중 `idx4x4` 번째 (계수 `(n << 2) + idx4x4` 번을 8x8 지그재그로 역스캔)
    pub fn residual_block_cavlc8x8(&mut self, br: &mut BitReader<'_>, cache: &mut MbCache, index: i32, max_num_coeff: i32, zigzag: &[u8], residual_property: i32, coef_off: usize, idx4x4: i32, qp: u8) -> R<()> {
        let (mb_prop, rp) = get_mb_res_property(residual_property, true);
        let use_sl = self.params.use_scaling_list;
        let qpi = (usize::from(qp)).min(51);
        let cur = match CACHE48_COUNT_SCAN4_IDX.get(index as usize) {
            Some(&c) => usize::from(c),
            None => return Err(ERR_INFO_UNINIT),
        };
        let chroma_dc = rp == CHROMA_DC;
        let rec = rp != CHROMA_DC && rp != I16_LUMA_DC;
        let buf = br.buf();
        let pos = br.pos();
        let blk = read_block(buf, pos, &mut cache.nzc, cur, rec, chroma_dc, max_num_coeff)?;
        br.set_pos(pos + blk.used as usize);
        let total = usize::from(blk.total);
        if total == 0 {
            return Ok(());
        }
        let sl8 = if use_sl { dq8(self.dequant, mb_prop - 6, qpi) } else { None };
        let mut coeff_num: i32 = -1;
        let q6 = (qpi / 6) as i32;
        for i in (0..total).rev() {
            coeff_num += blk.run[i] + 1;
            let jj = (coeff_num << 2) + idx4x4;
            let j = zigzag.get(jj as usize).copied().unwrap_or(0) as usize;
            let dq: i32 = if use_sl { i32::from(sl8.and_then(|t| t.get(j).copied()).unwrap_or(0)) } else { i32::from(DEQUANT_COEFF8X8[qpi][j]) };
            let prod = blk.level[i].wrapping_mul(dq);
            let v = if qpi >= 36 { prod.wrapping_mul(1i32 << (q6 - 6)) } else { prod.wrapping_add(1i32 << (5 - q6)) >> (6 - q6) };
            if let Some(c) = self.coef.get_mut(coef_off + j) {
                *c = v as i16;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Dec 층: 인터 MB 구문
// ---------------------------------------------------------------------------------------------------------------------

/// `(mv + mvd)` — 원본 `int16_t iMv[2]; iMv[i] += iCode;` (int 로 더해 int16 로 자름)
#[inline]
fn add_mvd(mv: i16, d: i32) -> i16 {
    i32::from(mv).wrapping_add(d) as i16
}

impl Dec<'_> {
    /// 현재 MB 의 `PicMb` 위치 (`pCurDqLayer->pDec->pMv[..][iMbXy]` 등)
    fn cur_pic_mb(&self) -> R<usize> {
        let pic = match self.dq.dec.or(self.dec_pic) {
            Some(p) => p,
            None => return Err(ERR_INFO_UNINIT),
        };
        let i = self.pic_mb_base(pic) + self.dq.mb_xy_index as usize;
        if i < self.pic_mb.len() {
            Ok(i)
        } else {
            Err(ERR_INFO_UNINIT)
        }
    }

    /// 참조 번호 구문 한 개: `te(v)` + 범위·참조 그림 점검 (원본 `BsGetTe0` + `if ((iRefIdx < 0) || (iRefIdx >= iRefCount) || (ppRefPic[iRefIdx] == NULL))`).
    /// 돌려줌 = 읽은 값 (`uiCode`, 점검은 int32 값으로)
    fn read_ref_idx(&self, br: &mut BitReader<'_>, list: usize, ref_count: i32) -> R<u32> {
        let code = br.get_te0(ref_count)?;
        let r = code as i32;
        if r < 0 || r >= ref_count || self.ref_pic.ref_list[list].get(r as usize).copied().flatten().is_none() {
            return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX));
        }
        Ok(code)
    }

    /// 원본 `ParseInterInfo` (1066): P MB 의 sub_mb_type·ref_idx·mvd 를 읽고 mv 를 예측해 `cache.mv`/`cache.ref_idx` 와 `self.mbs`·현재 그림 `PicMb` 에 기록
    /// (`mb_type` 은 호출 전에 `PicMb.mb_type` 에 들어 있음 — 원본 `pCurDqLayer->pDec->pMbType[iMbXy]`)
    pub fn parse_inter_info(&mut self, br: &mut BitReader<'_>, cache: &mut MbCache) -> R<()> {
        let mb_xy = self.dq.mb_xy_index as usize;
        let cur = self.cur_pic_mb()?;
        let mut ref_count = self.dq.sh.ref_count;
        let mb_type = self.pic_mb[cur].mb_type;

        match mb_type {
            MB_TYPE_16X16 => {
                let ref_idx = self.read_ref_idx(br, LIST_0, ref_count[0])? as i32;
                let mut mv = pred_mv(cache, LIST_0, 0, 4, ref_idx as i8);
                mv[0] = add_mvd(mv[0], br.get_se()?);
                mv[1] = add_mvd(mv[1], br.get_se()?);
                self.update_p16x16_motion_info(LIST_0, ref_idx as i8, mv);
            }
            MB_TYPE_16X8 => {
                let mut ref_idx = [0i32; 2];
                for r in ref_idx.iter_mut() {
                    *r = self.read_ref_idx(br, LIST_0, ref_count[0])? as i32;
                }
                for (i, &r) in ref_idx.iter().enumerate() {
                    let mut mv = pred_inter_16x8_mv(cache, LIST_0, i << 3, r as i8);
                    mv[0] = add_mvd(mv[0], br.get_se()?);
                    mv[1] = add_mvd(mv[1], br.get_se()?);
                    self.update_p16x8_motion_info(cache, LIST_0, (i << 3) as i32, r as i8, mv);
                }
            }
            MB_TYPE_8X16 => {
                let mut ref_idx = [0i32; 2];
                for r in ref_idx.iter_mut() {
                    *r = self.read_ref_idx(br, LIST_0, ref_count[0])? as i32;
                }
                for (i, &r) in ref_idx.iter().enumerate() {
                    let mut mv = pred_inter_8x16_mv(cache, LIST_0, i << 2, r as i8);
                    mv[0] = add_mvd(mv[0], br.get_se()?);
                    mv[1] = add_mvd(mv[1], br.get_se()?);
                    self.update_p8x16_motion_info(cache, LIST_0, (i << 2) as i32, r as i8, mv);
                }
            }
            MB_TYPE_8X8 | MB_TYPE_8X8_REF0 => {
                let mut ref_idx = [0i32; 4];
                let mut sub_part_count = [0i8; 4];
                let mut part_width = [0i8; 4];
                if MB_TYPE_8X8_REF0 == mb_type {
                    ref_count = [1, 1];
                }
                for i in 0..4 {
                    let sub = br.get_ue()?;
                    if sub >= 4 {
                        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_SUB_MB_TYPE));
                    }
                    let info = INTER_P_SUB_MB_TYPE_INFO[sub as usize];
                    if let Some(m) = self.mbs.get_mut(mb_xy) {
                        m.sub_mb_type[i] = info.typ;
                        m.no_sub_mb_part_size_less_than_8x8_flag &= sub == 0;
                    }
                    sub_part_count[i] = info.part_count;
                    part_width[i] = info.part_width;
                }
                if MB_TYPE_8X8_REF0 == mb_type {
                    self.pic_mb[cur].ref_idx[0] = [0; 16];
                } else {
                    for i in 0..4 {
                        let r = self.read_ref_idx(br, LIST_0, ref_count[0])? as i32;
                        ref_idx[i] = r;
                        let s4 = usize::from(SCAN4[i << 2]);
                        let pm = &mut self.pic_mb[cur];
                        for o in [0usize, 1, 4, 5] {
                            pm.ref_idx[0][s4 + o] = r as i8;
                        }
                    }
                }
                for i in 0..4 {
                    let part_count = i32::from(sub_part_count[i]);
                    let sub_type = self.mbs.get(mb_xy).map(|m| m.sub_mb_type[i]).unwrap_or(0);
                    let bw = i32::from(part_width[i]);
                    let idx = i << 2;
                    let c4 = usize::from(CACHE30_SCAN_IDX[idx]);
                    for o in [0usize, 1, 6, 7] {
                        cache.ref_idx[0][c4 + o] = ref_idx[i] as i8;
                    }
                    for j in 0..part_count {
                        let part_idx = idx as i32 + j * bw;
                        let s4 = usize::from(SCAN4[part_idx as usize]);
                        let ci = usize::from(CACHE30_SCAN_IDX[part_idx as usize]);
                        let mut mv = pred_mv(cache, LIST_0, part_idx as usize, bw, ref_idx[i] as i8);
                        mv[0] = add_mvd(mv[0], br.get_se()?);
                        mv[1] = add_mvd(mv[1], br.get_se()?);
                        let (pic_offs, cache_offs): (&[usize], &[usize]) = if SUB_MB_TYPE_8X8 == sub_type {
                            (&[0, 1, 4, 5], &[0, 1, 6, 7])
                        } else if SUB_MB_TYPE_8X4 == sub_type {
                            (&[0, 1], &[0, 1])
                        } else if SUB_MB_TYPE_4X8 == sub_type {
                            (&[0, 4], &[0, 6])
                        } else {
                            (&[0], &[0])
                        };
                        for &o in pic_offs {
                            self.pic_mb[cur].mv[0][s4 + o] = mv;
                        }
                        for &o in cache_offs {
                            cache.mv[0][ci + o] = mv;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 원본 `ParseInterBInfo` (1328). 직접 모드 호출 규약은 이 파일 머리말 참고.
    pub fn parse_inter_b_info(&mut self, br: &mut BitReader<'_>, cache: &mut MbCache) -> R<()> {
        let mb_xy = self.dq.mb_xy_index as usize;
        let cur = self.cur_pic_mb()?;
        let mut ref_idx_list = [[-1i8; 4]; LIST_A];
        let ref_count = self.dq.sh.ref_count;
        let mb_type = self.pic_mb[cur].mb_type;
        let spatial = self.dq.sh.direct_spatial_mv_pred_flag != 0;

        if is_direct(mb_type) {
            return self.predict_direct_motion(cache, false);
        } else if mb_type & MB_TYPE_16X16 != 0 {
            for list in LIST_0..LIST_A {
                if is_dir(mb_type, 0, list) {
                    let code = br.get_te0(ref_count[list])?;
                    let r = code as i8;
                    ref_idx_list[list][0] = r;
                    if r < 0 || i32::from(r) >= ref_count[list] || self.ref_pic.ref_list[list].get(r as usize).copied().flatten().is_none() {
                        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX));
                    }
                }
            }
            for list in LIST_0..LIST_A {
                let mut mv = [0i16; 2];
                if is_dir(mb_type, 0, list) {
                    mv = pred_mv(cache, list, 0, 4, ref_idx_list[list][0]);
                    mv[0] = add_mvd(mv[0], br.get_se()?);
                    mv[1] = add_mvd(mv[1], br.get_se()?);
                }
                self.update_p16x16_motion_info(list, ref_idx_list[list][0], mv);
            }
        } else if mb_type & (MB_TYPE_16X8 | MB_TYPE_8X16) != 0 {
            let is16x8 = mb_type & MB_TYPE_16X8 != 0;
            for list in LIST_0..LIST_A {
                for i in 0..2 {
                    if is_dir(mb_type, i, list) {
                        let code = br.get_te0(ref_count[list])?;
                        let r = code as i32;
                        if r < 0 || r >= ref_count[list] || self.ref_pic.ref_list[list].get(r as usize).copied().flatten().is_none() {
                            return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX));
                        }
                        ref_idx_list[list][i] = r as i8;
                    }
                }
            }
            for list in LIST_0..LIST_A {
                for i in 0..2usize {
                    let part_idx = if is16x8 { i << 3 } else { i << 2 };
                    let r = ref_idx_list[list][i];
                    let mut mv = [0i16; 2];
                    if is_dir(mb_type, i, list) {
                        mv = if is16x8 { pred_inter_16x8_mv(cache, list, part_idx, r) } else { pred_inter_8x16_mv(cache, list, part_idx, r) };
                        mv[0] = add_mvd(mv[0], br.get_se()?);
                        mv[1] = add_mvd(mv[1], br.get_se()?);
                    }
                    if is16x8 {
                        self.update_p16x8_motion_info(cache, list, part_idx as i32, r, mv);
                    } else {
                        self.update_p8x16_motion_info(cache, list, part_idx as i32, r, mv);
                    }
                }
            }
        } else if mb_type & MB_TYPE_8X8 != 0 {
            let mut sub_part_count = [0i8; 4];
            let mut part_w = [0i8; 4];
            if self.ref_pic.ref_list[LIST_1][0].is_none() {
                return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST));
            }
            let mut has_direct_called = false;
            let mut direct = DirectOut::default();
            let is_long_ref = match self.ref_pic.ref_list[LIST_1][0].and_then(|p| self.pics.get(usize::from(p))) {
                Some(p) => p.is_long_ref,
                None => false,
            };
            let ref0_count = self.dq.sh.ref_count[LIST_0].min(i32::from(self.ref_pic.ref_count[LIST_0]));
            for i in 0..4 {
                let sub = br.get_ue()?;
                if sub >= 13 {
                    return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_SUB_MB_TYPE));
                }
                let info = INTER_B_SUB_MB_TYPE_INFO[sub as usize];
                sub_part_count[i] = info.part_count;
                part_w[i] = info.part_width;
                if info.part_count > 1 {
                    if let Some(m) = self.mbs.get_mut(mb_xy) {
                        m.no_sub_mb_part_size_less_than_8x8_flag = false;
                    }
                }
                let mut st = info.typ;
                if is_direct(info.typ) {
                    if !has_direct_called {
                        direct = self.pred_direct()?;
                        has_direct_called = true;
                    }
                    st = direct.sub_mb_type;
                    if st & SUB_MB_TYPE_4X4 != 0 {
                        sub_part_count[i] = 4;
                        part_w[i] = 1;
                    }
                }
                if let Some(m) = self.mbs.get_mut(mb_xy) {
                    m.sub_mb_type[i] = st;
                }
            }
            // 직접 8x8 의 참조·mv
            let mut i_ref = direct.ref_idx;
            for i in 0..4usize {
                let idx8 = (i << 2) as i32;
                let sub_type = self.mbs.get(mb_xy).map(|m| m.sub_mb_type[i]).unwrap_or(0);
                if !is_direct(sub_type) {
                    continue;
                }
                if spatial {
                    self.fill_spatial_direct_8x8_mv(idx8, i32::from(sub_part_count[i]), i32::from(part_w[i]), direct.sub_mb_type, is_long_ref, direct.mv, i_ref, Some(&mut cache.mv), None);
                } else {
                    let scan = usize::from(SCAN4[idx8 as usize]);
                    let mut coloc_list = LIST_0;
                    i_ref[LIST_1] = 0;
                    i_ref[LIST_0] = 0;
                    if self.dq.coloc_intra[scan] == 0 {
                        i_ref[LIST_0] = 0;
                        let c = self.dq.coloc_ref_index[LIST_0][scan];
                        if c >= 0 {
                            i_ref[LIST_0] = self.map_col_to_list0(c, ref0_count);
                        } else {
                            coloc_list = LIST_1;
                        }
                    }
                    self.update_8x8_ref_idx(idx8, LIST_0, i_ref[LIST_0]);
                    self.update_8x8_ref_idx(idx8, LIST_1, i_ref[LIST_1]);
                    self.fill_temporal_direct_8x8_mv(idx8, i32::from(sub_part_count[i]), i32::from(part_w[i]), direct.sub_mb_type, i_ref, coloc_list, Some(&mut cache.mv), None);
                }
            }
            // 참조 번호 (직접 아닌 블록은 읽기, 공간 직접은 직접 예측이 정한 번호)
            for list in LIST_0..LIST_A {
                for i in 0..4usize {
                    let idx8 = (i << 2) as i32;
                    let sub_type = self.mbs.get(mb_xy).map(|m| m.sub_mb_type[i]).unwrap_or(0);
                    let s4 = usize::from(SCAN4[idx8 as usize]);
                    let mut iref: i8 = REF_NOT_IN_LIST;
                    if is_direct(sub_type) {
                        if spatial {
                            self.update_8x8_ref_idx(idx8, list, i_ref[list]);
                            ref_idx_list[list][i] = i_ref[list];
                        }
                    } else {
                        if is_dir(sub_type, 0, list) {
                            let code = br.get_te0(ref_count[list])?;
                            iref = code as i8;
                            if iref < 0 || i32::from(iref) >= ref_count[list] || self.ref_pic.ref_list[list].get(iref as usize).copied().flatten().is_none() {
                                return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX));
                            }
                        }
                        let pm = &mut self.pic_mb[cur];
                        for o in [0usize, 1, 4, 5] {
                            pm.ref_idx[list][s4 + o] = iref;
                        }
                        ref_idx_list[list][i] = iref;
                    }
                }
            }
            // mv
            for list in LIST_0..LIST_A {
                for i in 0..4usize {
                    let part_count = i32::from(sub_part_count[i]);
                    let bw = i32::from(part_w[i]);
                    let c4 = usize::from(CACHE30_SCAN_IDX[i << 2]);
                    let iref = ref_idx_list[list][i];
                    for o in [0usize, 1, 6, 7] {
                        cache.ref_idx[list][c4 + o] = iref;
                    }
                    let sub_type = self.mbs.get(mb_xy).map(|m| m.sub_mb_type[i]).unwrap_or(0);
                    if is_direct(sub_type) {
                        continue;
                    }
                    let dir = is_dir(sub_type, 0, list);
                    for j in 0..part_count {
                        let part_idx = ((i as i32) << 2) + j * bw;
                        let s4 = usize::from(SCAN4[part_idx as usize]);
                        let ci = usize::from(CACHE30_SCAN_IDX[part_idx as usize]);
                        let mut mv = [0i16; 2];
                        if dir {
                            mv = pred_mv(cache, list, part_idx as usize, bw, iref);
                            mv[0] = add_mvd(mv[0], br.get_se()?);
                            mv[1] = add_mvd(mv[1], br.get_se()?);
                        }
                        let (pic_offs, cache_offs): (&[usize], &[usize]) = if sub_type & SUB_MB_TYPE_8X8 != 0 {
                            (&[0, 1, 4, 5], &[0, 1, 6, 7])
                        } else if sub_type & SUB_MB_TYPE_8X4 != 0 {
                            (&[0, 1], &[0, 1])
                        } else if sub_type & SUB_MB_TYPE_4X8 != 0 {
                            (&[0, 4], &[0, 6])
                        } else {
                            (&[0], &[0])
                        };
                        for &o in pic_offs {
                            self.pic_mb[cur].mv[list][s4 + o] = mv;
                        }
                        for &o in cache_offs {
                            cache.mv[list][ci + o] = mv;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// 원본 `BsStartCavlc` / `BsEndCavlc` (669, 672): 원본은 `iIndex`(비트 위치)와 (포인터·32비트 캐시) 사이를 오가지만 `BitReader` 는 위치 하나뿐이라 할 일이 없다.
pub fn bs_start_cavlc(_br: &mut BitReader<'_>) {}
pub fn bs_end_cavlc(_br: &mut BitReader<'_>) {}


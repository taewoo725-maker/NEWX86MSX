// made in Kim.T.W. 수정일 : 2026-11-28
//! CABAC 엔진 + MB 구문 해독 — **담당: cabac 에이전트**.
//!
//! 원본: `decoder/core/src/cabac_decoder.cpp` (333줄: 문맥 초기화·엔진·bypass·terminate·UEG),
//! `parse_mb_syn_cabac.cpp` (1565줄: mb_type·sub_mb_type·참조·mvd·cbp·delta_qp·잔차 블록·IPCM),
//! 상수 표: `tables::CABAC_GLOBAL_CONTEXT_IDX` / `CABAC_RANGE_LPS` / `STATE_TRANS_TABLE` (기계 생성), `g_kRenormTable256`(헤더) 는 이 파일의 `RENORM256`.
//!
//! 이 모듈이 부르는 것: `bits::BitReader`, `tables`, `basis`, `intra::{luma_dc_dequant_idct, chroma_dc_idct}`. **`mb`·`cavlc`·`inter` 를 부르지 않는다** (캐시는 `types::MbCache` 로 넘겨받음).
//!
//! # 경계 (mb.rs 와의 약속)
//! - 슬라이스 시작: `cabac_slice_start` (문맥 460개 + `slice.last_delta_qp = 0` + 엔진 시작). 원본 decode_slice.cpp:1566~1573.
//! - MB 구동은 mb.rs: 이웃 정보(`NeighAvail`)·캐시(`MbCache`)·`self.mbs`/`PicMb` 초기화(예: `no_sub_mb_part_size_less_than_8x8_flag = true`, `cbf_dc = 0`, `direct` 0)는 mb.rs 몫.
//!   이 파일의 `parse_*` 는 원본 함수와 같은 입력을 받아 같은 값을 돌려주고 같은 곳(`cache`·`self.mbs[mb_xy]`·현재 그림 `PicMb`)을 갱신한다.
//! - 돌려주는 값은 원본의 출력 인자 그대로: mb_type 은 I 슬라이스 0=I_NxN, 1..24=I16x16, 25=I_PCM / P 슬라이스 0..3=인터, 5=I_NxN, 6..29=I16x16, 30=I_PCM
//!   (원본 `ParseMBTypePSliceCabac`) / B 슬라이스 0..22 (인터), 23 + (I 슬라이스 값) (인트라) — 호출 쪽(mb.rs)이 원본 decode_slice.cpp 의 해석을 따른다.
//! - 인트라 NxN 예측 모드 구문 `ParseIntra4x4Mode` 등은 mb.rs: 여기 `parse_intra_pred_mode_luma_cabac` / `parse_intra_pred_mode_chroma_cabac` 가 값만 읽음.
//! - 잔차 블록: `parse_residual_block_cabac(8x8)` 가 계수를 `self.coef[coef_off + 스캔[j]]` 에 **역양자화까지 해서** 넣는다 (원본 그대로; I16x16 휘도 DC·색차 DC 는 이 안에서 IDCT 도).
//!   스케일링 리스트 역양자화 표 배치 (params 가 `calc_deq_coeff_scaling_list` 로 만들 것): 4x4 = `dequant[(블록종류(0..5) * 52 + qp) * 16 + 위치]`,
//!   8x8 = `dequant[6*52*16 + ((블록종류 - 6) * 52 + qp) * 64 + 위치]` (원본 `pDequant_coeff_buffer4x4[6][52][16]`, `…8x8[6][52][64]` 의 연이은 배치). 사용 여부 = `self.params.use_scaling_list`.
//! - 직접 모드(B_Direct / B_8x8 의 직접 서브)와 mv 예측(`PredMv`·`PredInter16x8Mv`…)은 원본 mv_pred.cpp 의 함수를 **이 파일 안에 비공개로 옮겨 두었다**
//!   (`GetColocatedMb`·`PredMvBDirectSpatial`·`PredBDirectTemporal`·`FillSpatial/TemporalDirect8x8Mv`·`MapColToList0`·`PredMv`…): 원본이 CABAC 구문 해독 중에 이 함수들을 중간에 끼워 부르는 구조라
//!   (예: B_8x8 의 서브 블록 종류를 읽는 도중 첫 직접 블록에서 직접 모드 예측을 부르고 그 출력 `pMvDirect`·`iRef`·`subMbType` 을 뒤에서 씀) `inter::predict_direct_motion` 의 한 번 호출로는 부족해서다.
//!   inter 담당의 구현이 같은 의미를 모두 제공하면 통합 때 이쪽 복사본을 지우고 그쪽을 부르게 바꿔도 된다 (단독 시험 `tests` 가 원본 C 와 비교해 둠).
//! - 새 상태: `CabacState::mb_ref_concealed` (원본 `pCtx->bMbRefConcealed`: MB 마다 mb.rs 가 false 로 두고, MB 해독 뒤 `mbs[xy].mb_ref_concealed_flag` 에 옮김),
//!   `CabacState::rpl_error` (원본 `pCtx->bRPLRError`: dcore 가 슬라이스 머리/참조 목록 오류 때 true, 새 AU 에서 false).
#![allow(clippy::too_many_arguments, clippy::needless_range_loop, clippy::collapsible_if)]

use super::basis;
use super::bits::BitReader;
use super::errors::*;
use super::tables;
use super::types::*;

// 문맥 오프셋 (decoder_context.h `NEW_CTX_OFFSET_*`)
pub const NEW_CTX_OFFSET_MB_TYPE_I: usize = 3;
pub const NEW_CTX_OFFSET_SKIP: usize = 11;
pub const NEW_CTX_OFFSET_SUBMB_TYPE: usize = 21;
pub const NEW_CTX_OFFSET_B_SUBMB_TYPE: usize = 36;
pub const NEW_CTX_OFFSET_MVD: usize = 40;
pub const NEW_CTX_OFFSET_REF_NO: usize = 54;
pub const NEW_CTX_OFFSET_DELTA_QP: usize = 60;
pub const NEW_CTX_OFFSET_IPR: usize = 68;
pub const NEW_CTX_OFFSET_CIPR: usize = 64;
pub const NEW_CTX_OFFSET_CBP: usize = 73;
pub const NEW_CTX_OFFSET_CBF: usize = 85;
pub const NEW_CTX_OFFSET_MAP: usize = 105;
pub const NEW_CTX_OFFSET_LAST: usize = 166;
pub const NEW_CTX_OFFSET_ONE: usize = 227;
pub const NEW_CTX_OFFSET_ABS: usize = 232;
pub const NEW_CTX_OFFSET_TS_8X8_FLAG: usize = 399;
pub const NEW_CTX_OFFSET_MAP_8X8: usize = 402;
pub const NEW_CTX_OFFSET_LAST_8X8: usize = 417;
pub const NEW_CTX_OFFSET_ONE_8X8: usize = 426;
pub const NEW_CTX_OFFSET_ABS_8X8: usize = 431;
pub const CTX_NUM_MVD: usize = 7;
pub const CTX_NUM_CBP: usize = 4;

/// `WELS_CABAC_HALF` / `WELS_CABAC_QUARTER` (cabac_decoder.h)
const CABAC_HALF: u64 = 0x01FE;
const CABAC_QUARTER: u64 = 0x0100;
/// I_PCM_MB_SIZE_IN_BYTE (256 + 64 + 64)
const I_PCM_MB_SIZE_IN_BYTE: usize = 384;

/// `g_kRenormTable256` (cabac_decoder.h): 0..7 → 6, 8..15 → 5, 16..31 → 4, 32..63 → 3, 64..127 → 2, 128..255 → 1
const RENORM256: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = if i < 8 {
            6
        } else if i < 16 {
            5
        } else if i < 32 {
            4
        } else if i < 64 {
            3
        } else if i < 128 {
            2
        } else {
            1
        };
        i += 1;
    }
    t
};

/// `g_kMvdBinPos2Ctx` (cabac_decoder.cpp:38)
const MVD_BIN_POS2CTX: [u8; 8] = [0, 1, 2, 3, 3, 3, 3, 3];

// parse_mb_syn_cabac.cpp:42~48 (블록 종류별 표, 첨자 = 잔차 성질 0..10)
const MAX_POS: [i32; 11] = [-1, 15, 14, 15, 3, 14, 63, 3, 3, 14, 14];
const MAX_C2: [i32; 11] = [-1, 4, 4, 4, 3, 4, 4, 3, 3, 4, 4];
const BLOCK_CAT2_CTX_OFFSET_CBF: [usize; 11] = [0, 0, 4, 8, 12, 16, 0, 12, 12, 16, 16];
const BLOCK_CAT2_CTX_OFFSET_MAP: [usize; 11] = [0, 0, 15, 29, 44, 47, 0, 44, 44, 47, 47];
const BLOCK_CAT2_CTX_OFFSET_LAST: [usize; 11] = [0, 0, 15, 29, 44, 47, 0, 44, 44, 47, 47];
const BLOCK_CAT2_CTX_OFFSET_ONE: [usize; 11] = [0, 0, 10, 20, 30, 39, 0, 30, 30, 39, 39];
const BLOCK_CAT2_CTX_OFFSET_ABS: [usize; 11] = [0, 0, 10, 20, 30, 39, 0, 30, 30, 39, 39];

/// `g_kTopBlkInsideMb` (parse_mb_syn_cabac.cpp:50)
const TOP_BLK_INSIDE_MB: [u8; 24] = [0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1];
/// `g_kLeftBlkInsideMb` (61)
const LEFT_BLK_INSIDE_MB: [u8; 24] = [0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 1, 0, 1];

/// `SWelsCabacCtx`
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CabacCtx {
    pub state: u8,
    pub mps: u8,
}

/// `SWelsCabacDecEngine` (포인터 `pBuffStart/Curr/End` 는 인덱스: 시작은 0, `pos` = 현재, `end` = 끝)
#[derive(Clone, Copy, Default, Debug)]
pub struct CabacEngine {
    pub range: u64,
    pub offset: u64,
    pub bits_left: i32,
    pub pos: usize,
    pub end: usize,
}

/// cabac 전용 상태
#[derive(Clone, Copy)]
pub struct CabacState {
    pub engine: CabacEngine,
    /// `pCabacCtx[WELS_CONTEXT_COUNT]` — 슬라이스 시작마다 `cabac_context_init` 로 채움
    /// (원본은 `sWelsCabacContexts[4][52][460]` 를 미리 계산해 두고 복사하지만, 값은 같으므로 이식은 그 자리에서 계산)
    pub ctx: [CabacCtx; WELS_CONTEXT_COUNT],
    /// 원본 `pCtx->bMbRefConcealed` (위 머리말 참고)
    pub mb_ref_concealed: bool,
    /// 원본 `pCtx->bRPLRError`
    pub rpl_error: bool,
}
impl Default for CabacState {
    fn default() -> Self {
        Self { engine: CabacEngine::default(), ctx: [CabacCtx::default(); WELS_CONTEXT_COUNT], mb_ref_concealed: false, rpl_error: false }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 순수 함수 (Dec 없이 시험 가능 — 합성 비트열로 원본과 비교)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `WelsCabacGlobalInit` (cabac_decoder.cpp:37) + `WelsCabacContextInit` (61): 한 슬라이스용 문맥 460개를 초기화.
/// `slice_type` = `I_SLICE`/`P_SLICE`/`B_SLICE`, `cabac_init_idc`(I 슬라이스는 무시), `qp` = 슬라이스 QP(0..51 로 자름).
pub fn cabac_context_init(ctx: &mut [CabacCtx; WELS_CONTEXT_COUNT], slice_type: u8, cabac_init_idc: i32, qp: i32) {
    let model = if slice_type == I_SLICE { 0usize } else { (cabac_init_idc.wrapping_add(1)).clamp(0, 3) as usize };
    let qp = qp.clamp(0, WELS_QP_MAX);
    for (i, c) in ctx.iter_mut().enumerate() {
        let e = tables::CABAC_GLOBAL_CONTEXT_IDX[i][model];
        let m = i32::from(e[0]);
        let n = i32::from(e[1]);
        let pre = (((m * qp) >> 4) + n).clamp(1, 126);
        if pre <= 63 {
            c.state = (63 - pre) as u8;
            c.mps = 0;
        } else {
            c.state = (pre - 64) as u8;
            c.mps = 1;
        }
    }
}

#[inline]
fn shl64(x: u64, n: i32) -> u64 {
    x.wrapping_shl(n as u32)
}

impl CabacEngine {
    /// 원본 `InitCabacDecEngineFromBS` (cabac_decoder.cpp:71): 비트 읽개의 현재 위치(바이트 올림)에서 엔진 시작. `end` = `(bits + 7) / 8` (원본 `pEndBuf`).
    /// 원본의 `pCurr = pCurBuf - ((-iLeftBits >> 3) + 2)` 는 읽은 비트 수 `pos` 의 바이트 올림과 같다 (단독 시험이 임의 위치에서 확인).
    pub fn init_from_bs(&mut self, br: &BitReader<'_>) -> R<()> {
        let end = ((br.bits() + 7) >> 3).min(br.buf().len());
        let cur = (br.pos() + 7) >> 3;
        self.start_at(br.buf(), cur, end)
    }

    /// 엔진을 `cur` 바이트 위치에서 시작 (원본 `InitCabacDecEngineFromBS` 의 본문)
    fn start_at(&mut self, buf: &[u8], cur: usize, end: usize) -> R<()> {
        if cur + 1 >= end {
            return Err(ERR_INFO_INVALID_ACCESS);
        }
        let b = |i: usize| u64::from(buf.get(cur + i).copied().unwrap_or(0));
        self.offset = (((b(0) << 16) | (b(1) << 8) | b(2)) << 16) | (b(3) << 8) | b(4);
        self.bits_left = 31;
        self.pos = cur + 5;
        self.range = CABAC_HALF;
        self.end = end;
        Ok(())
    }

    /// 원본 `RestoreCabacDecEngineToBS` (93): 엔진이 읽은 위치를 비트 읽개에 되돌림 (IPCM·슬라이스 끝에서 이어 읽을 때).
    /// 원본처럼 엔진 상태도 바뀐다 (`pBuffCurr -= iBitsLeft >> 3; iBitsLeft = 0`).
    pub fn restore_to_bs(&mut self, br: &mut BitReader<'_>) {
        let back = (self.bits_left >> 3) as isize;
        self.pos = (self.pos as isize - back).max(0) as usize;
        self.bits_left = 0;
        br.set_pos(self.pos * 8);
    }

    /// 원본 `Read32BitsCabac` (cabac_decoder.cpp:104): (값, 읽은 비트 수, 오류 번호)
    #[inline(never)]
    fn read32(&mut self, buf: &[u8]) -> (u64, i32, i32) {
        let left = self.end as isize - self.pos as isize;
        if left <= 0 {
            return (0, 0, generate_error_no(ERR_LEVEL_MB_DATA, ERR_CABAC_NO_BS_TO_READ));
        }
        let b = |i: usize| u64::from(buf.get(self.pos + i).copied().unwrap_or(0));
        let (v, n) = match left {
            3 => ((b(0) << 16) | (b(1) << 8) | b(2), 24),
            2 => ((b(0) << 8) | b(1), 16),
            1 => (b(0), 8),
            _ => ((b(0) << 24) | (b(1) << 16) | (b(2) << 8) | b(3), 32),
        };
        self.pos += (n / 8) as usize;
        (v, n, ERR_NONE)
    }

    /// 원본 `DecodeBinCabac` (138)
    #[inline(always)]
    pub fn decode_bin(&mut self, buf: &[u8], ctx: &mut CabacCtx) -> R<u32> {
        let state = (ctx.state & 63) as usize;
        let mut bin = u32::from(ctx.mps);
        let mut offset = self.offset;
        let mut range = self.range;
        let mut renorm: i32 = 1;
        let lps = u64::from(tables::CABAC_RANGE_LPS[state][((range >> 6) & 3) as usize]);
        range = range.wrapping_sub(lps);
        if offset >= shl64(range, self.bits_left) {
            // LPS
            offset = offset.wrapping_sub(shl64(range, self.bits_left));
            bin ^= 1;
            if state == 0 {
                ctx.mps ^= 1;
            }
            ctx.state = tables::STATE_TRANS_TABLE[state][0];
            renorm = i32::from(RENORM256[(lps & 255) as usize]);
            range = lps << renorm;
        } else {
            // MPS
            ctx.state = tables::STATE_TRANS_TABLE[state][1];
            if range >= CABAC_QUARTER {
                self.range = range;
                return Ok(bin);
            }
            range <<= 1;
        }
        // Renorm
        self.range = range;
        self.bits_left -= renorm;
        if self.bits_left > 0 {
            self.offset = offset;
            return Ok(bin);
        }
        let (val, n, err) = self.read32(buf);
        self.offset = shl64(offset, n) | val;
        self.bits_left += n;
        if err != ERR_NONE && self.bits_left < 0 {
            return Err(err);
        }
        Ok(bin)
    }

    /// 원본 `DecodeBypassCabac` (183)
    #[inline(always)]
    pub fn decode_bypass(&mut self, buf: &[u8]) -> R<u32> {
        let mut bits_left = self.bits_left;
        let mut offset = self.offset;
        if bits_left <= 0 {
            let (val, n, err) = self.read32(buf);
            offset = shl64(offset, n) | val;
            bits_left = n;
            if err != ERR_NONE && bits_left == 0 {
                return Err(err);
            }
        }
        bits_left -= 1;
        let range_value = shl64(self.range, bits_left);
        if offset >= range_value {
            self.bits_left = bits_left;
            self.offset = offset.wrapping_sub(range_value);
            return Ok(1);
        }
        self.bits_left = bits_left;
        self.offset = offset;
        Ok(0)
    }

    /// 원본 `DecodeTerminateCabac` (214)
    pub fn decode_terminate(&mut self, buf: &[u8]) -> R<u32> {
        let mut err = ERR_NONE;
        let range = self.range.wrapping_sub(2);
        let offset = self.offset;
        if offset >= shl64(range, self.bits_left) {
            return Ok(1);
        }
        // Renorm
        if range < CABAC_QUARTER {
            let renorm = i32::from(RENORM256[(range & 255) as usize]);
            self.range = range << renorm;
            self.bits_left -= renorm;
            if self.bits_left < 0 {
                let (val, n, e) = self.read32(buf);
                err = e;
                self.offset = shl64(self.offset, n) | val;
                self.bits_left += n;
            }
            if err != ERR_NONE && self.bits_left < 0 {
                return Err(err);
            }
            Ok(0)
        } else {
            self.range = range;
            Ok(0)
        }
    }

    /// 원본 `DecodeUnaryBinCabac` (247): `ctx[ctx_base..]` 문맥열 위에서 단항 부호 (`ctx_offset` 는 두 번째 이후 빈이 쓰는 문맥 간격)
    pub fn decode_unary_bin(&mut self, buf: &[u8], ctx: &mut [CabacCtx], ctx_base: usize, ctx_offset: i32) -> R<u32> {
        let first = ctx_at(ctx, ctx_base)?;
        let sym = self.decode_bin(buf, first)?;
        if sym == 0 {
            return Ok(0);
        }
        let idx = (ctx_base as isize + ctx_offset as isize) as usize;
        let mut sym_val = 0u32;
        loop {
            let c = ctx_at(ctx, idx)?;
            let code = self.decode_bin(buf, c)?;
            sym_val = sym_val.wrapping_add(1);
            if code == 0 {
                break;
            }
        }
        Ok(sym_val)
    }

    /// 원본 `DecodeExpBypassCabac` (265)
    pub fn decode_exp_bypass(&mut self, buf: &[u8], count: i32) -> R<u32> {
        let mut count = count;
        let mut sym_tmp: i32 = 0;
        let mut sym_tmp2: i32 = 0;
        loop {
            let code = self.decode_bypass(buf)?;
            if code == 1 {
                sym_tmp = sym_tmp.wrapping_add(1i32.wrapping_shl(count as u32));
                count += 1;
            }
            if !(code != 0 && count != 16) {
                break;
            }
        }
        if count == 16 {
            return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_CABAC_UNEXPECTED_VALUE));
        }
        while count > 0 {
            count -= 1;
            let code = self.decode_bypass(buf)?;
            if code == 1 {
                sym_tmp2 |= 1i32 << count;
            }
        }
        Ok(sym_tmp.wrapping_add(sym_tmp2) as u32)
    }

    /// 원본 `DecodeUEGLevelCabac` (291)
    pub fn decode_ueg_level(&mut self, buf: &[u8], ctx: &mut [CabacCtx], ctx_base: usize) -> R<u32> {
        let c = ctx_at(ctx, ctx_base)?;
        let code = self.decode_bin(buf, c)?;
        if code == 0 {
            return Ok(0);
        }
        let mut code = 0u32;
        let mut count = 1u32;
        let mut tmp;
        loop {
            let c = ctx_at(ctx, ctx_base)?;
            tmp = self.decode_bin(buf, c)?;
            code = code.wrapping_add(1);
            count += 1;
            if !(tmp != 0 && count != 13) {
                break;
            }
        }
        if tmp != 0 {
            let t = self.decode_exp_bypass(buf, 0)?;
            code = code.wrapping_add(t).wrapping_add(1);
        }
        Ok(code)
    }

    /// 원본 `DecodeUEGMvCabac` (314). `max_bin` 은 원본에서도 쓰이지 않는다.
    pub fn decode_ueg_mv(&mut self, buf: &[u8], ctx: &mut [CabacCtx], ctx_base: usize, _max_bin: u32) -> R<u32> {
        let c = ctx_at(ctx, ctx_base + usize::from(MVD_BIN_POS2CTX[0]))?;
        let code = self.decode_bin(buf, c)?;
        if code == 0 {
            return Ok(0);
        }
        let mut count = 1usize;
        let mut code = 0u32;
        let mut tmp;
        loop {
            let c = ctx_at(ctx, ctx_base + usize::from(MVD_BIN_POS2CTX[count]))?;
            count += 1;
            tmp = self.decode_bin(buf, c)?;
            code = code.wrapping_add(1);
            if !(tmp != 0 && count != 8) {
                break;
            }
        }
        if tmp != 0 {
            let t = self.decode_exp_bypass(buf, 3)?;
            code = code.wrapping_add(t.wrapping_add(1));
        }
        Ok(code)
    }
}

/// 문맥 번호 → 문맥 (범위 밖이면 오류: 원본에서는 일어나지 않는 일)
#[inline]
fn ctx_at(ctx: &mut [CabacCtx], i: usize) -> R<&mut CabacCtx> {
    ctx.get_mut(i).ok_or(ERR_INFO_UNINIT)
}

/// `WelsMedian` (macros.h)
#[inline]
fn median(x: i32, y: i32, z: i32) -> i32 {
    let (mut mn, mut mx) = (x, x);
    if y < mn {
        mn = y;
    } else {
        mx = y;
    }
    if z < mn {
        mn = z;
    } else if z > mx {
        mx = z;
    }
    (x + y + z) - (mn + mx)
}

/// `WELS_MIN_POSITIVE` (macros.h:98)
#[inline]
fn min_positive(x: i8, y: i8) -> i8 {
    if x >= 0 && y >= 0 {
        x.min(y)
    } else {
        x.max(y)
    }
}

// ---- 캐시·배열 쓰기 보조 (원본의 ST16/ST32/ST64 패턴: 연속 n 칸에 같은 값) ----
#[inline]
fn fill_i8(a: &mut [i8], i: usize, n: usize, v: i8) {
    for k in 0..n {
        if let Some(x) = a.get_mut(i + k) {
            *x = v;
        }
    }
}
#[inline]
fn fill_mv(a: &mut [[i16; 2]], i: usize, n: usize, v: [i16; 2]) {
    for k in 0..n {
        if let Some(x) = a.get_mut(i + k) {
            *x = v;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// MB 구문 (Dec 메서드) — parse_mb_syn_cabac.cpp
// ---------------------------------------------------------------------------------------------------------------------

/// 슬라이스가 부르는 직접 모드 예측 출력 (원본 `pMvDirect`, `iRef`, `subMbType`)
#[derive(Clone, Copy, Default)]
struct DirectOut {
    mv: [[i16; 2]; LIST_A],
    refs: [i8; LIST_A],
    sub: u32,
}

impl Dec<'_> {
    /// 현재 해독 중인 그림의 `pic_mb` 구간 시작 (원본 `pCurDqLayer->pDec`)
    fn cur_base(&self) -> R<usize> {
        match self.dq.dec {
            Some(p) => Ok(usize::from(p) * self.pic_mb_count),
            None => Err(ERR_INFO_UNINIT),
        }
    }

    /// 현재 그림의 MB `xy` 의 mb_type (범위 밖이면 0)
    fn cur_pic_mb_type(&self, base: usize, xy: isize) -> u32 {
        if xy < 0 {
            return 0;
        }
        self.pic_mb.get(base + xy as usize).map(|p| p.mb_type).unwrap_or(0)
    }

    #[inline]
    fn cb_xy(&self) -> usize {
        self.dq.mb_xy_index.max(0) as usize
    }

    /// 문맥 `idx` 로 한 빈 해독
    #[inline(always)]
    fn bin(&mut self, buf: &[u8], idx: usize) -> R<u32> {
        let c = ctx_at(&mut self.cabac.ctx, idx)?;
        self.cabac.engine.decode_bin(buf, c)
    }

    /// 슬라이스 시작: 문맥 초기화 + `slice.last_delta_qp = 0` + 엔진 시작.
    /// (원본 decode_slice.cpp:1566~1573: `WelsCabacContextInit`, `pSlice->iLastDeltaQp = 0`, `InitCabacDecEngineFromBS`)
    pub fn cabac_slice_start(&mut self, br: &BitReader<'_>, slice_type: u8, cabac_init_idc: i32, slice_qp: i32) -> R<()> {
        cabac_context_init(&mut self.cabac.ctx, slice_type, cabac_init_idc, slice_qp);
        self.dq.slice.last_delta_qp = 0;
        self.cabac.engine.init_from_bs(br)
    }

    /// 원본 `ParseEndOfSliceCabac` (224)
    pub fn parse_end_of_slice_cabac(&mut self, br: &mut BitReader<'_>) -> R<u32> {
        let buf = br.buf();
        self.cabac.engine.decode_terminate(buf)
    }

    /// 원본 `ParseSkipFlagCabac` (230)
    pub fn parse_skip_flag_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let mut inc = NEW_CTX_OFFSET_SKIP;
        inc += usize::from(neigh.left_avail != 0 && !is_skip(neigh.left_type as u32)) + usize::from(neigh.top_avail != 0 && !is_skip(neigh.top_type as u32));
        if self.slice_type == B_SLICE {
            inc += 13;
        }
        self.bin(buf, inc)
    }

    /// 원본 `ParseMBTypeISliceCabac` (243) — 돌려주는 값 = `uiBinVal` 그대로 (I 슬라이스 mb_type: 0 = I_NxN, 1..24 = I16x16, 25 = I_PCM)
    pub fn parse_mb_type_i_slice_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let base = NEW_CTX_OFFSET_MB_TYPE_I;
        let a = neigh.left_avail != 0 && (neigh.left_type != MB_TYPE_INTRA4X4 as i32 && neigh.left_type != MB_TYPE_INTRA8X8 as i32);
        let b = neigh.top_avail != 0 && (neigh.top_type != MB_TYPE_INTRA4X4 as i32 && neigh.top_type != MB_TYPE_INTRA8X8 as i32);
        let inc = usize::from(a) + usize::from(b);
        let mut v = self.bin(buf, base + inc)?;
        if v != 0 {
            // I16x16
            let t = self.cabac.engine.decode_terminate(buf)?;
            if t == 1 {
                v = 25; // I_PCM
            } else {
                let c = self.bin(buf, base + 3)?;
                v = 1 + c * 12;
                // cbp 색차 0,1,2
                let c = self.bin(buf, base + 4)?;
                if c != 0 {
                    let c = self.bin(buf, base + 5)?;
                    v += 4;
                    if c != 0 {
                        v += 4;
                    }
                }
                // 예측 모드 0..3
                let c = self.bin(buf, base + 6)?;
                v += c << 1;
                let c = self.bin(buf, base + 7)?;
                v += c;
            }
        }
        Ok(v)
    }

    /// 원본 `ParseMBTypePSliceCabac` (283) — 0..3 = 인터(16x16,16x8,8x16,8x8), 5 = I_NxN, 6..29 = I16x16, 30 = I_PCM
    pub fn parse_mb_type_p_slice_cabac(&mut self, br: &mut BitReader<'_>, _neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let base = NEW_CTX_OFFSET_SKIP;
        let code = self.bin(buf, base + 3)?;
        if code != 0 {
            // 인트라 MB
            let code = self.bin(buf, base + 6)?;
            if code != 0 {
                // I16x16
                let t = self.cabac.engine.decode_terminate(buf)?;
                if t != 0 {
                    return Ok(30);
                }
                let c = self.bin(buf, base + 7)?;
                let mut v = 6 + c * 12;
                let c = self.bin(buf, base + 8)?;
                if c != 0 {
                    v += 4;
                    let c = self.bin(buf, base + 8)?;
                    if c != 0 {
                        v += 4;
                    }
                }
                let c = self.bin(buf, base + 9)?;
                v += c << 1;
                let c = self.bin(buf, base + 9)?;
                v += c;
                Ok(v)
            } else {
                Ok(5)
            }
        } else {
            // P MB
            let code = self.bin(buf, base + 4)?;
            if code != 0 {
                let code = self.bin(buf, base + 6)?;
                Ok(if code != 0 { 1 } else { 2 })
            } else {
                let code = self.bin(buf, base + 5)?;
                Ok(if code != 0 { 3 } else { 0 })
            }
        }
    }

    /// 원본 `DecodeCabacIntraMbType` (parse_mb_syn_cabac.cpp:72, B 슬라이스 안 인트라 접두): 0 = I_NxN, 1..24, 25 = I_PCM
    fn decode_cabac_intra_mb_type(&mut self, buf: &[u8], ctx_base: usize) -> R<u32> {
        let code = self.bin(buf, ctx_base)?;
        if code == 0 {
            return Ok(0);
        }
        let t = self.cabac.engine.decode_terminate(buf)?;
        if t != 0 {
            return Ok(25);
        }
        let mut v = 1;
        let c = self.bin(buf, ctx_base + 1)?;
        v += 12 * c;
        let c = self.bin(buf, ctx_base + 2)?;
        if c != 0 {
            let c = self.bin(buf, ctx_base + 2)?;
            v += 4 + 4 * c;
        }
        let c = self.bin(buf, ctx_base + 3)?;
        v += 2 * c;
        let c = self.bin(buf, ctx_base + 3)?;
        v += c;
        Ok(v)
    }

    /// 원본 `ParseMBTypeBSliceCabac` (339) — 0..22 = 인터, 23 + (인트라 값 0..25) = 인트라
    pub fn parse_mb_type_b_slice_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let base = 27usize;
        let a = neigh.left_avail != 0 && !is_direct(neigh.left_type as u32);
        let b = neigh.top_avail != 0 && !is_direct(neigh.top_type as u32);
        let inc = usize::from(a) + usize::from(b);
        let code = self.bin(buf, base + inc)?;
        if code == 0 {
            return Ok(0); // Bi_Direct
        }
        let code = self.bin(buf, base + 3)?;
        if code == 0 {
            let code = self.bin(buf, base + 5)?;
            return Ok(1 + code); // 16x16 L0/L1
        }
        let code = self.bin(buf, base + 4)?;
        let mut v = code << 3;
        let code = self.bin(buf, base + 5)?;
        v |= code << 2;
        let code = self.bin(buf, base + 5)?;
        v |= code << 1;
        let code = self.bin(buf, base + 5)?;
        v |= code;
        if v < 8 {
            return Ok(v + 3);
        } else if v == 13 {
            let t = self.decode_cabac_intra_mb_type(buf, 32)?;
            return Ok(t + 23);
        } else if v == 14 {
            return Ok(11); // Bi8x16
        } else if v == 15 {
            return Ok(22); // 8x8
        }
        v <<= 1;
        let code = self.bin(buf, base + 5)?;
        v |= code;
        Ok(v - 4)
    }

    /// 원본 `ParseTransformSize8x8FlagCabac` (391)
    pub fn parse_transform_size_8x8_flag_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<bool> {
        let buf = br.buf();
        let xy = self.dq.mb_xy_index as isize;
        let w = self.dq.mb_width as isize;
        let t8 = |s: &Self, i: isize| i >= 0 && s.mbs.get(i as usize).map(|m| m.transform_size_8x8_flag).unwrap_or(false);
        let a = neigh.left_avail != 0 && t8(self, xy - 1);
        let b = neigh.top_avail != 0 && t8(self, xy - w);
        let inc = usize::from(a) + usize::from(b);
        let code = self.bin(buf, NEW_CTX_OFFSET_TS_8X8_FLAG + inc)?;
        Ok(code != 0)
    }

    /// 원본 `ParseSubMBTypeCabac` (408)
    pub fn parse_sub_mb_type_cabac(&mut self, br: &mut BitReader<'_>, _neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let base = NEW_CTX_OFFSET_SUBMB_TYPE;
        let code = self.bin(buf, base)?;
        if code != 0 {
            return Ok(0);
        }
        let code = self.bin(buf, base + 1)?;
        if code != 0 {
            let code = self.bin(buf, base + 2)?;
            Ok(3 - code)
        } else {
            Ok(1)
        }
    }

    /// 원본 `ParseBSubMBTypeCabac` (427)
    pub fn parse_b_sub_mb_type_cabac(&mut self, br: &mut BitReader<'_>, _neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let base = NEW_CTX_OFFSET_B_SUBMB_TYPE;
        let code = self.bin(buf, base)?;
        if code == 0 {
            return Ok(0); // B_Direct_8x8
        }
        let code = self.bin(buf, base + 1)?;
        if code == 0 {
            let code = self.bin(buf, base + 3)?;
            return Ok(1 + code); // B_L0_8x8, B_L1_8x8
        }
        let mut v = 3;
        let code = self.bin(buf, base + 2)?;
        if code != 0 {
            let code = self.bin(buf, base + 3)?;
            if code != 0 {
                let code = self.bin(buf, base + 3)?;
                return Ok(11 + code); // B_L1_4x4, B_Bi_4x4
            }
            v += 4;
        }
        let code = self.bin(buf, base + 3)?;
        v += 2 * code;
        let code = self.bin(buf, base + 3)?;
        v += code;
        Ok(v)
    }

    /// 원본 `ParseIntraPredModeLumaCabac` (461): prev_intra4x4_pred_mode_flag / rem_intra4x4_pred_mode 를 원본이 합친 값(`iBinVal`) 그대로 (-1 = prev 플래그 1, 아니면 rem 0..7)
    pub fn parse_intra_pred_mode_luma_cabac(&mut self, br: &mut BitReader<'_>) -> R<i32> {
        let buf = br.buf();
        let code = self.bin(buf, NEW_CTX_OFFSET_IPR)?;
        if code == 1 {
            return Ok(-1);
        }
        let mut v = 0i32;
        let c = self.bin(buf, NEW_CTX_OFFSET_IPR + 1)?;
        v |= c as i32;
        let c = self.bin(buf, NEW_CTX_OFFSET_IPR + 1)?;
        v |= (c as i32) << 1;
        let c = self.bin(buf, NEW_CTX_OFFSET_IPR + 1)?;
        v |= (c as i32) << 2;
        Ok(v)
    }

    /// 원본 `ParseIntraPredModeChromaCabac` (478)
    pub fn parse_intra_pred_mode_chroma_cabac(&mut self, br: &mut BitReader<'_>, neigh_avail: u8) -> R<i32> {
        let buf = br.buf();
        let left_avail = neigh_avail & 0x04 != 0;
        let top_avail = neigh_avail & 0x01 != 0;
        let xy = self.dq.mb_xy_index as isize;
        let base = self.cur_base()?;
        let top = xy - self.dq.mb_width as isize;
        let left = xy - 1;
        let cpm = |s: &Self, i: isize| -> i8 {
            if i < 0 {
                0
            } else {
                s.mbs.get(i as usize).map(|m| m.chroma_pred_mode).unwrap_or(0)
            }
        };
        let b = top_avail && (cpm(self, top) > 0 && cpm(self, top) <= 3) && self.cur_pic_mb_type(base, top) != MB_TYPE_INTRA_PCM;
        let a = left_avail && (cpm(self, left) > 0 && cpm(self, left) <= 3) && self.cur_pic_mb_type(base, left) != MB_TYPE_INTRA_PCM;
        let inc = usize::from(a) + usize::from(b);
        let code = self.bin(buf, NEW_CTX_OFFSET_CIPR + inc)?;
        let mut bin_val = code as i32;
        if bin_val != 0 {
            let sym = self.bin(buf, NEW_CTX_OFFSET_CIPR + 3)?;
            if sym == 0 {
                return Ok(1);
            }
            let mut sym = 0i32;
            loop {
                let code = self.bin(buf, NEW_CTX_OFFSET_CIPR + 3)?;
                sym += 1;
                if !(code != 0 && sym < 1) {
                    if code != 0 && sym == 1 {
                        sym += 1;
                    }
                    break;
                }
            }
            bin_val = sym + 1;
        }
        Ok(bin_val)
    }

    /// 원본 `ParseCbpInfoCabac` (1187)
    pub fn parse_cbp_info_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail) -> R<u32> {
        let buf = br.buf();
        let mut cbp = 0u32;
        let top_pcm = neigh.top_type == MB_TYPE_INTRA_PCM as i32;
        let left_pcm = neigh.left_type == MB_TYPE_INTRA_PCM as i32;
        let top_cbp = i32::from(neigh.top_cbp);
        let left_cbp = i32::from(neigh.left_cbp);
        let b_top = [neigh.top_avail != 0 && !top_pcm && (top_cbp & (1 << 2)) == 0, neigh.top_avail != 0 && !top_pcm && (top_cbp & (1 << 3)) == 0];
        let a_left = [neigh.left_avail != 0 && !left_pcm && (left_cbp & (1 << 1)) == 0, neigh.left_avail != 0 && !left_pcm && (left_cbp & (1 << 3)) == 0];
        let base = NEW_CTX_OFFSET_CBP;
        // 휘도 8x8 네 블록 (z 순서)
        let inc = usize::from(a_left[0]) + (usize::from(b_top[0]) << 1);
        let bit0 = self.bin(buf, base + inc)?;
        if bit0 != 0 {
            cbp += 0x01;
        }
        let inc = usize::from(bit0 == 0) + (usize::from(b_top[1]) << 1);
        let bit1 = self.bin(buf, base + inc)?;
        if bit1 != 0 {
            cbp += 0x02;
        }
        let inc = usize::from(a_left[1]) + (usize::from(bit0 == 0) << 1);
        let bit2 = self.bin(buf, base + inc)?;
        if bit2 != 0 {
            cbp += 0x04;
        }
        let inc = usize::from(bit2 == 0) + (usize::from(bit1 == 0) << 1);
        let bit3 = self.bin(buf, base + inc)?;
        if bit3 != 0 {
            cbp += 0x08;
        }
        if self.sps.chroma_format_idc == 0 {
            return Ok(cbp);
        }
        // 색차
        let idx_b = neigh.top_avail != 0 && (top_pcm || (top_cbp >> 4) != 0);
        let idx_a = neigh.left_avail != 0 && (left_pcm || (left_cbp >> 4) != 0);
        let inc = usize::from(idx_a) + (usize::from(idx_b) << 1);
        let bit4 = self.bin(buf, base + CTX_NUM_CBP + inc)?;
        if bit4 != 0 {
            let idx_b = neigh.top_avail != 0 && (top_pcm || (top_cbp >> 4) == 2);
            let idx_a = neigh.left_avail != 0 && (left_pcm || (left_cbp >> 4) == 2);
            let inc = usize::from(idx_a) + (usize::from(idx_b) << 1);
            let bit5 = self.bin(buf, base + 2 * CTX_NUM_CBP + inc)?;
            cbp += 1 << (4 + bit5);
        }
        Ok(cbp)
    }

    /// 원본 `ParseDeltaQpCabac` (1259)
    pub fn parse_delta_qp_cabac(&mut self, br: &mut BitReader<'_>) -> R<i32> {
        let buf = br.buf();
        let mut qp_delta = 0i32;
        let inc = usize::from(self.dq.slice.last_delta_qp != 0);
        let code = self.bin(buf, NEW_CTX_OFFSET_DELTA_QP + inc)?;
        if code != 0 {
            let code = self.cabac.engine.decode_unary_bin(buf, &mut self.cabac.ctx, NEW_CTX_OFFSET_DELTA_QP + 2, 1)?;
            let code = code.wrapping_add(1);
            qp_delta = (code.wrapping_add(1) >> 1) as i32;
            if code & 1 == 0 {
                qp_delta = qp_delta.wrapping_neg();
            }
        }
        self.dq.slice.last_delta_qp = qp_delta;
        Ok(qp_delta)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 참조 번호·mvd
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `ParseRefIdxCabac` (1081). `pm`/`mi` = 현재 MB 의 `PicMb`·`MbInfo` (`pRefIdxInMB`·`pDirect`)
    fn parse_ref_idx_cabac(&mut self, buf: &[u8], neigh: &NeighAvail, cache: &MbCache, pm: &PicMb, mi: &MbInfo, list: usize, z: usize, active_ref_num: i32, b8mode: i32) -> R<i8> {
        let _ = b8mode;
        if active_ref_num == 1 {
            return Ok(0);
        }
        let ref_in_mb = |i: usize| -> i8 { pm.ref_idx[list].get(i).copied().unwrap_or(0) };
        let direct_in_mb = |i: usize| -> i8 { mi.direct.get(i).copied().unwrap_or(0) };
        let c30 = tables::CACHE30_SCAN_IDX[z] as usize;
        let s4 = tables::SCAN4[z] as usize;
        let rc = |i: usize| -> i8 { cache.ref_idx[list].get(i).copied().unwrap_or(0) };
        let dc = |i: usize| -> i8 { cache.direct.get(i).copied().unwrap_or(0) };
        let is_b = self.slice_type == B_SLICE;
        let (idx_a, idx_b);
        let mut inc: usize = 0;
        let not_pcm_top = neigh.top_avail != 0 && neigh.top_type != MB_TYPE_INTRA_PCM as i32;
        let not_pcm_left = neigh.left_avail != 0 && neigh.left_type != MB_TYPE_INTRA_PCM as i32;
        if z == 0 {
            idx_b = not_pcm_top && rc(c30 - 6) > 0;
            idx_a = not_pcm_left && rc(c30 - 1) > 0;
            if is_b {
                if idx_b && dc(c30 - 6) == 0 {
                    inc += 2;
                }
                if idx_a && dc(c30 - 1) == 0 {
                    inc += 1;
                }
            }
        } else if z == 4 {
            idx_b = not_pcm_top && rc(c30 - 6) > 0;
            idx_a = ref_in_mb(s4 - 1) > 0;
            if is_b {
                if idx_b && dc(c30 - 6) == 0 {
                    inc += 2;
                }
                if idx_a && direct_in_mb(s4 - 1) == 0 {
                    inc += 1;
                }
            }
        } else if z == 8 {
            idx_b = ref_in_mb(s4 - 4) > 0;
            idx_a = not_pcm_left && rc(c30 - 1) > 0;
            if is_b {
                if idx_b && direct_in_mb(s4 - 4) == 0 {
                    inc += 2;
                }
                if idx_a && dc(c30 - 1) == 0 {
                    inc += 1;
                }
            }
        } else {
            idx_b = ref_in_mb(s4.wrapping_sub(4)) > 0;
            idx_a = ref_in_mb(s4.wrapping_sub(1)) > 0;
            if is_b {
                if idx_b && direct_in_mb(s4.wrapping_sub(4)) == 0 {
                    inc += 2;
                }
                if idx_a && direct_in_mb(s4.wrapping_sub(1)) == 0 {
                    inc += 1;
                }
            }
        }
        if !is_b {
            inc = usize::from(idx_a) + (usize::from(idx_b) << 1);
        }
        let mut code = self.bin(buf, NEW_CTX_OFFSET_REF_NO + inc)?;
        if code != 0 {
            code = self.cabac.engine.decode_unary_bin(buf, &mut self.cabac.ctx, NEW_CTX_OFFSET_REF_NO + 4, 1)?;
            code = code.wrapping_add(1);
        }
        Ok(code as i8)
    }

    /// 원본 `ParseMvdInfoCabac` (1156): `index` = z 순서 블록 번호, `comp` = 0(x)/1(y)
    fn parse_mvd_info_cabac(&mut self, buf: &[u8], cache: &MbCache, index: usize, list: usize, comp: usize) -> R<i16> {
        let base = NEW_CTX_OFFSET_MVD + comp * CTX_NUM_MVD;
        let c30 = tables::CACHE30_SCAN_IDX[index] as usize;
        let mut idx_a: i32 = 0;
        if cache.ref_idx[list][c30 - 6] >= 0 {
            idx_a = i32::from(cache.mvd[list][c30 - 6][comp]).abs();
        }
        if cache.ref_idx[list][c30 - 1] >= 0 {
            idx_a += i32::from(cache.mvd[list][c30 - 1][comp]).abs();
        }
        let mut inc = 0usize;
        if idx_a >= 3 {
            inc = 1 + usize::from(idx_a > 32);
        }
        let code = self.bin(buf, base + inc)?;
        if code != 0 {
            let code = self.cabac.engine.decode_ueg_mv(buf, &mut self.cabac.ctx, base + 3, 3)?;
            let mut v = code.wrapping_add(1) as i16;
            let sign = self.cabac.engine.decode_bypass(buf)?;
            if sign != 0 {
                v = v.wrapping_neg();
            }
            Ok(v)
        } else {
            Ok(0)
        }
    }

    /// 참조 번호 검사 (원본 각 `iRef` 읽은 뒤의 `if ((iRef < 0) || (iRef >= pRefCount) || (pRefList[iRef] == NULL))` 와 `bMbRefConcealed` 갱신; `ERROR_CON_DISABLE`).
    fn check_ref(&mut self, list: usize, iref: i8, ref_count: i32) -> R<()> {
        let pic = if iref >= 0 { self.ref_pic.ref_list[list].get(iref as usize).copied().flatten() } else { None };
        if iref < 0 || i32::from(iref) >= ref_count || pic.is_none() {
            self.cabac.mb_ref_concealed = true;
            return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_REF_INDEX));
        }
        let complete = pic.map(|p| self.pics[usize::from(p)].is_complete).unwrap_or(false);
        self.cabac.mb_ref_concealed = self.cabac.rpl_error || self.cabac.mb_ref_concealed || !complete;
        Ok(())
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 인터 MB 움직임 정보
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `ParseInterPMotionInfoCabac` (520): P MB 의 참조 번호·mvd·mv 를 읽어 `cache` 와 `self.mbs[mb_xy]`·현재 그림 `PicMb` 에 기록
    pub fn parse_inter_p_motion_info_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, cache: &mut MbCache) -> R<()> {
        let buf = br.buf();
        let xy = self.cb_xy();
        let base = self.cur_base()?;
        let mut pm = self.pic_mb.get(base + xy).copied().ok_or(ERR_INFO_UNINIT)?;
        let mut mi = self.mbs.get(xy).copied().ok_or(ERR_INFO_UNINIT)?;
        let r = self.p_motion_inner(buf, neigh, cache, &mut pm, &mut mi);
        if let Some(p) = self.pic_mb.get_mut(base + xy) {
            *p = pm;
        }
        if let Some(m) = self.mbs.get_mut(xy) {
            *m = mi;
        }
        r
    }

    fn p_motion_inner(&mut self, buf: &[u8], neigh: &NeighAvail, cache: &mut MbCache, pm: &mut PicMb, mi: &mut MbInfo) -> R<()> {
        let ref_count = [self.dq.sh.ref_count[0], self.dq.sh.ref_count[1]];
        match pm.mb_type {
            MB_TYPE_16X16 => {
                let iref = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, LIST_0, 0, ref_count[0], 0)?;
                self.check_ref(LIST_0, iref, ref_count[0])?;
                let mvp = pred_mv(cache, LIST_0, 0, 4, iref);
                let mvd0 = self.parse_mvd_info_cabac(buf, cache, 0, LIST_0, 0)?;
                let mvd1 = self.parse_mvd_info_cabac(buf, cache, 0, LIST_0, 1)?;
                let mv = [mvp[0].wrapping_add(mvd0), mvp[1].wrapping_add(mvd1)];
                update_p16x16_motion_info(pm, LIST_0, iref, mv);
                update_p16x16_mvd(mi, [mvd0, mvd1], LIST_0);
            }
            MB_TYPE_16X8 => {
                let mut irefs = [0i8; 2];
                for i in 0..2 {
                    let part = i << 3;
                    irefs[i] = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, LIST_0, part, ref_count[0], 0)?;
                    self.check_ref(LIST_0, irefs[i], ref_count[0])?;
                    update_p16x8_ref_idx(pm, cache, part, irefs[i], LIST_0);
                }
                for i in 0..2 {
                    let part = i << 3;
                    let mvp = pred_inter_16x8_mv(cache, LIST_0, part, irefs[i]);
                    let mvd0 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 0)?;
                    let mvd1 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 1)?;
                    let mv = [mvp[0].wrapping_add(mvd0), mvp[1].wrapping_add(mvd1)];
                    update_p16x8_motion_info(pm, cache, LIST_0, part, irefs[i], mv);
                    update_p16x8_mvd(mi, cache, part, [mvd0, mvd1], LIST_0);
                }
            }
            MB_TYPE_8X16 => {
                let mut irefs = [0i8; 2];
                for i in 0..2 {
                    let part = i << 2;
                    irefs[i] = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, LIST_0, part, ref_count[0], 0)?;
                    self.check_ref(LIST_0, irefs[i], ref_count[0])?;
                    update_p8x16_ref_idx(pm, cache, part, irefs[i], LIST_0);
                }
                for i in 0..2 {
                    let part = i << 2;
                    let mvp = pred_inter_8x16_mv(cache, LIST_0, i << 2, irefs[i]);
                    let mvd0 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 0)?;
                    let mvd1 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 1)?;
                    let mv = [mvp[0].wrapping_add(mvd0), mvp[1].wrapping_add(mvd1)];
                    update_p8x16_motion_info(pm, cache, LIST_0, part, irefs[i], mv);
                    update_p8x16_mvd(mi, cache, part, [mvd0, mvd1], LIST_0);
                }
            }
            MB_TYPE_8X8 | MB_TYPE_8X8_REF0 => {
                let mut ref_idx = [0i8; 4];
                let mut sub_part_count = [0i8; 4];
                let mut part_w = [0i8; 4];
                // sub_mb_type, partition
                for i in 0..4 {
                    let sub = self.parse_sub_mb_type_cabac_buf(buf)?;
                    if sub >= 4 {
                        return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_SUB_MB_TYPE));
                    }
                    mi.sub_mb_type[i] = basis::INTER_P_SUB_MB_TYPE_INFO[sub as usize].typ;
                    sub_part_count[i] = basis::INTER_P_SUB_MB_TYPE_INFO[sub as usize].part_count;
                    part_w[i] = basis::INTER_P_SUB_MB_TYPE_INFO[sub as usize].part_width;
                    mi.no_sub_mb_part_size_less_than_8x8_flag &= sub == 0;
                }
                for i in 0..4 {
                    let idx8 = i << 2;
                    ref_idx[i] = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, LIST_0, idx8, ref_count[0], 1)?;
                    self.check_ref(LIST_0, ref_idx[i], ref_count[0])?;
                    update_8x8_ref_idx(pm, idx8, LIST_0, ref_idx[i]);
                }
                // mv
                for i in 0..4 {
                    let part_count = sub_part_count[i] as usize;
                    let sub = mi.sub_mb_type[i];
                    let block_w = part_w[i] as usize;
                    let c = tables::CACHE30_SCAN_IDX[i << 2] as usize;
                    for k in [0usize, 1, 6, 7] {
                        cache.ref_idx[LIST_0][c + k] = ref_idx[i];
                    }
                    for j in 0..part_count {
                        let part = (i << 2) + j * block_w;
                        let mvp = pred_mv(cache, LIST_0, part, block_w as i32, ref_idx[i]);
                        let mvd0 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 0)?;
                        let mvd1 = self.parse_mvd_info_cabac(buf, cache, part, LIST_0, 1)?;
                        let mv = [mvp[0].wrapping_add(mvd0), mvp[1].wrapping_add(mvd1)];
                        store_sub_mv(pm, mi, cache, LIST_0, part, sub, mv, [mvd0, mvd1]);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `parse_sub_mb_type_cabac` 의 `buf` 직접 판 (neigh 는 원본에서도 쓰지 않음)
    fn parse_sub_mb_type_cabac_buf(&mut self, buf: &[u8]) -> R<u32> {
        let base = NEW_CTX_OFFSET_SUBMB_TYPE;
        let code = self.bin(buf, base)?;
        if code != 0 {
            return Ok(0);
        }
        let code = self.bin(buf, base + 1)?;
        if code != 0 {
            let code = self.bin(buf, base + 2)?;
            Ok(3 - code)
        } else {
            Ok(1)
        }
    }

    fn parse_b_sub_mb_type_cabac_buf(&mut self, buf: &[u8]) -> R<u32> {
        let mut dummy = BitReader::from_bytes(buf);
        self.parse_b_sub_mb_type_cabac(&mut dummy, &NeighAvail::default())
    }

    /// 원본 `ParseInterBMotionInfoCabac` (725): B MB (직접 모드는 이 파일의 `dm_*` 비공개 함수: 위 머리말)
    pub fn parse_inter_b_motion_info_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, cache: &mut MbCache) -> R<()> {
        let buf = br.buf();
        let xy = self.cb_xy();
        let base = self.cur_base()?;
        let mut pm = self.pic_mb.get(base + xy).copied().ok_or(ERR_INFO_UNINIT)?;
        let mut mi = self.mbs.get(xy).copied().ok_or(ERR_INFO_UNINIT)?;
        let r = self.b_motion_inner(buf, neigh, cache, base, xy, &mut pm, &mut mi);
        if let Some(p) = self.pic_mb.get_mut(base + xy) {
            *p = pm;
        }
        if let Some(m) = self.mbs.get_mut(xy) {
            *m = mi;
        }
        r
    }

    fn b_motion_inner(&mut self, buf: &[u8], neigh: &NeighAvail, cache: &mut MbCache, base: usize, xy: usize, pm: &mut PicMb, mi: &mut MbInfo) -> R<()> {
        let ref_count = [self.dq.sh.ref_count[0], self.dq.sh.ref_count[1]];
        let mb_type = pm.mb_type;
        let spatial = self.dq.sh.direct_spatial_mv_pred_flag != 0;
        if is_direct(mb_type) {
            let mut out = DirectOut::default();
            if spatial {
                self.dm_pred_spatial(base, xy, pm, mi, &mut out)?;
            } else {
                self.dm_pred_temporal(base, xy, pm, mi, &mut out)?;
            }
        } else if mb_type & MB_TYPE_16X16 != 0 {
            let mut irefs = [0i8; 2];
            for list in 0..LIST_A {
                irefs[list] = REF_NOT_IN_LIST;
                if is_dir(mb_type, 0, list) {
                    irefs[list] = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, list, 0, ref_count[list], 0)?;
                    self.check_ref(list, irefs[list], ref_count[list])?;
                }
            }
            for list in 0..LIST_A {
                let (mv, mvd);
                if is_dir(mb_type, 0, list) {
                    let mvp = pred_mv(cache, list, 0, 4, irefs[list]);
                    let d0 = self.parse_mvd_info_cabac(buf, cache, 0, list, 0)?;
                    let d1 = self.parse_mvd_info_cabac(buf, cache, 0, list, 1)?;
                    mv = [mvp[0].wrapping_add(d0), mvp[1].wrapping_add(d1)];
                    mvd = [d0, d1];
                } else {
                    mv = [0, 0];
                    mvd = [0, 0];
                }
                update_p16x16_motion_info(pm, list, irefs[list], mv);
                update_p16x16_mvd(mi, mvd, list);
            }
        } else if mb_type & MB_TYPE_16X8 != 0 {
            let mut rl = [[REF_NOT_IN_LIST; 2]; 2];
            for list in 0..LIST_A {
                for i in 0..2 {
                    let part = i << 3;
                    let mut r = REF_NOT_IN_LIST;
                    if is_dir(mb_type, i, list) {
                        r = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, list, part, ref_count[list], 0)?;
                        self.check_ref(list, r, ref_count[list])?;
                    }
                    update_p16x8_ref_idx(pm, cache, part, r, list);
                    rl[list][i] = r;
                }
            }
            for list in 0..LIST_A {
                for i in 0..2 {
                    let part = i << 3;
                    let r = rl[list][i];
                    let (mv, mvd);
                    if is_dir(mb_type, i, list) {
                        let mvp = pred_inter_16x8_mv(cache, list, part, r);
                        let d0 = self.parse_mvd_info_cabac(buf, cache, part, list, 0)?;
                        let d1 = self.parse_mvd_info_cabac(buf, cache, part, list, 1)?;
                        mv = [mvp[0].wrapping_add(d0), mvp[1].wrapping_add(d1)];
                        mvd = [d0, d1];
                    } else {
                        mv = [0, 0];
                        mvd = [0, 0];
                    }
                    update_p16x8_motion_info(pm, cache, list, part, r, mv);
                    update_p16x8_mvd(mi, cache, part, mvd, list);
                }
            }
        } else if mb_type & MB_TYPE_8X16 != 0 {
            let mut rl = [[REF_NOT_IN_LIST; 2]; 2];
            for list in 0..LIST_A {
                for i in 0..2 {
                    let part = i << 2;
                    let mut r = REF_NOT_IN_LIST;
                    if is_dir(mb_type, i, list) {
                        r = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, list, part, ref_count[list], 0)?;
                        self.check_ref(list, r, ref_count[list])?;
                    }
                    update_p8x16_ref_idx(pm, cache, part, r, list);
                    rl[list][i] = r;
                }
            }
            for list in 0..LIST_A {
                for i in 0..2 {
                    let part = i << 2;
                    let r = rl[list][i];
                    let (mv, mvd);
                    if is_dir(mb_type, i, list) {
                        let mvp = pred_inter_8x16_mv(cache, list, part, r);
                        let d0 = self.parse_mvd_info_cabac(buf, cache, part, list, 0)?;
                        let d1 = self.parse_mvd_info_cabac(buf, cache, part, list, 1)?;
                        mv = [mvp[0].wrapping_add(d0), mvp[1].wrapping_add(d1)];
                        mvd = [d0, d1];
                    } else {
                        mv = [0, 0];
                        mvd = [0, 0];
                    }
                    update_p8x16_motion_info(pm, cache, list, part, r, mv);
                    update_p8x16_mvd(mi, cache, part, mvd, list);
                }
            }
        } else if mb_type & MB_TYPE_8X8 != 0 {
            let mut sub_part_count = [0i8; 4];
            let mut part_w = [0i8; 4];
            let mut out = DirectOut::default();
            let coloc1 = match self.ref_pic.ref_list[LIST_1][0] {
                Some(p) => p,
                None => return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST)),
            };
            let is_long_ref = self.pics[usize::from(coloc1)].is_long_ref;
            let ref0_count = ref_count[LIST_0].min(i32::from(self.ref_pic.ref_count[LIST_0]));
            let mut has_direct_called = false;
            let mut direct_sub: u32 = 0;
            for i in 0..4 {
                let sub = self.parse_b_sub_mb_type_cabac_buf(buf)?;
                if sub >= 13 {
                    return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_INFO_INVALID_SUB_MB_TYPE));
                }
                let info = basis::INTER_B_SUB_MB_TYPE_INFO[sub as usize];
                sub_part_count[i] = info.part_count;
                part_w[i] = info.part_width;
                if sub_part_count[i] > 1 {
                    mi.no_sub_mb_part_size_less_than_8x8_flag = false;
                }
                if is_direct(info.typ) {
                    if !has_direct_called {
                        if spatial {
                            self.dm_pred_spatial(base, xy, pm, mi, &mut out)?;
                        } else {
                            self.dm_pred_temporal(base, xy, pm, mi, &mut out)?;
                        }
                        direct_sub = out.sub;
                        has_direct_called = true;
                    }
                    mi.sub_mb_type[i] = direct_sub;
                    if direct_sub & SUB_MB_TYPE_4X4 != 0 {
                        sub_part_count[i] = 4;
                        part_w[i] = 1;
                    }
                } else {
                    mi.sub_mb_type[i] = info.typ;
                }
            }
            for i in 0..4 {
                // 직접 8x8 의 참조·mv
                let idx8 = i << 2;
                if is_direct(mi.sub_mb_type[i]) {
                    if spatial {
                        fill_spatial_direct_8x8_mv(&self.dq, pm, mi, Some(&mut *cache), idx8, sub_part_count[i] as usize, part_w[i] as usize, direct_sub, is_long_ref, &out.mv, &out.refs);
                    } else {
                        let mut use_l1 = false;
                        out.refs[LIST_1] = 0;
                        out.refs[LIST_0] = 0;
                        let coloc4 = tables::SCAN4[idx8] as usize;
                        if self.dq.coloc_intra[coloc4] == 0 {
                            out.refs[LIST_0] = 0;
                            let coloc_ref_l0 = self.dq.coloc_ref_index[LIST_0][coloc4];
                            if coloc_ref_l0 >= 0 {
                                out.refs[LIST_0] = self.dm_map_col_to_list0(coloc_ref_l0, ref0_count);
                            } else {
                                use_l1 = true;
                            }
                        }
                        update_8x8_ref_idx(pm, idx8, LIST_0, out.refs[LIST_0]);
                        update_8x8_ref_idx(pm, idx8, LIST_1, out.refs[LIST_1]);
                        update_p8x8_ref_cache_idx(cache, idx8, LIST_0, out.refs[LIST_0]);
                        update_p8x8_ref_cache_idx(cache, idx8, LIST_1, out.refs[LIST_1]);
                        let mv_coloc = if use_l1 { self.dq.coloc_mv[LIST_1] } else { self.dq.coloc_mv[LIST_0] };
                        fill_temporal_direct_8x8_mv(&self.dq, pm, mi, Some(&mut *cache), idx8, sub_part_count[i] as usize, part_w[i] as usize, direct_sub, &out.refs, &mv_coloc);
                    }
                }
            }
            // 직접이 아닌 참조 번호
            let mut ref_idx_list = [[REF_NOT_IN_LIST; 4]; 2];
            for list in 0..LIST_A {
                for i in 0..4 {
                    let idx8 = i << 2;
                    let sub = mi.sub_mb_type[i];
                    let mut iref = REF_NOT_IN_LIST;
                    if is_direct(sub) {
                        if spatial {
                            update_8x8_ref_idx(pm, idx8, list, out.refs[list]);
                            ref_idx_list[list][i] = out.refs[list];
                        }
                        update_p8x8_direct(mi, idx8);
                    } else {
                        if is_dir(sub, 0, list) {
                            iref = self.parse_ref_idx_cabac(buf, neigh, cache, pm, mi, list, idx8, ref_count[list], 1)?;
                            self.check_ref(list, iref, ref_count[list])?;
                        }
                        update_8x8_ref_idx(pm, idx8, list, iref);
                        ref_idx_list[list][i] = iref;
                    }
                }
            }
            // mv
            for list in 0..LIST_A {
                for i in 0..4 {
                    let idx8 = i << 2;
                    let sub = mi.sub_mb_type[i];
                    if is_direct(sub) && !spatial {
                        continue;
                    }
                    let iref = ref_idx_list[list][i];
                    update_p8x8_ref_cache_idx(cache, idx8, list, iref);
                    if is_direct(sub) {
                        continue;
                    }
                    let is_d = is_dir(sub, 0, list);
                    let part_count = sub_part_count[i] as usize;
                    let block_w = part_w[i] as usize;
                    for j in 0..part_count {
                        let part = (i << 2) + j * block_w;
                        let (mv, mvd);
                        if is_d {
                            let mvp = pred_mv(cache, list, part, block_w as i32, iref);
                            let d0 = self.parse_mvd_info_cabac(buf, cache, part, list, 0)?;
                            let d1 = self.parse_mvd_info_cabac(buf, cache, part, list, 1)?;
                            mv = [mvp[0].wrapping_add(d0), mvp[1].wrapping_add(d1)];
                            mvd = [d0, d1];
                        } else {
                            mv = [0, 0];
                            mvd = [0, 0];
                        }
                        store_sub_mv(pm, mi, cache, list, part, sub, mv, mvd);
                    }
                }
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------------------------------------
    // 잔차
    // -----------------------------------------------------------------------------------------------------------------

    /// 원본 `ParseCbfInfoCabac` (1277)
    fn parse_cbf_info_cabac(&mut self, buf: &[u8], neigh: &NeighAvail, cache: &MbCache, z: usize, res_property: i32) -> R<u32> {
        let cur = self.dq.mb_xy_index as isize;
        let mut top = cur - self.dq.mb_width as isize;
        let mut left = cur - 1;
        let base = self.cur_base()?;
        let cur_type = self.cur_pic_mb_type(base, cur);
        let cbf_bit;
        let (mut na, mut nb) = (i32::from(is_intra(cur_type)), i32::from(is_intra(cur_type)));
        let cbf_dc = |s: &Self, i: isize| -> u16 {
            if i < 0 {
                0
            } else {
                s.mbs.get(i as usize).map(|m| m.cbf_dc).unwrap_or(0)
            }
        };
        let off = NEW_CTX_OFFSET_CBF + BLOCK_CAT2_CTX_OFFSET_CBF[(res_property.max(0) as usize).min(10)];
        if res_property == basis::I16_LUMA_DC || res_property == basis::CHROMA_DC_U || res_property == basis::CHROMA_DC_V {
            if neigh.top_avail != 0 {
                nb = i32::from(self.cur_pic_mb_type(base, top) == MB_TYPE_INTRA_PCM || ((cbf_dc(self, top) >> res_property) & 1) != 0);
            }
            if neigh.left_avail != 0 {
                na = i32::from(self.cur_pic_mb_type(base, left) == MB_TYPE_INTRA_PCM || ((cbf_dc(self, left) >> res_property) & 1) != 0);
            }
            let inc = (na + (nb << 1)) as usize;
            cbf_bit = self.bin(buf, off + inc)?;
            if cbf_bit != 0 {
                if let Some(m) = self.mbs.get_mut(cur as usize) {
                    m.cbf_dc |= 1 << res_property;
                }
            }
        } else {
            let zi = tables::CACHE_NZC_SCAN_IDX[z] as usize;
            let nzt = cache.nzc[zi - 8];
            if nzt != 0xff {
                if TOP_BLK_INSIDE_MB[z] != 0 {
                    top = cur;
                }
                nb = i32::from(nzt != 0 || self.cur_pic_mb_type(base, top) == MB_TYPE_INTRA_PCM);
            }
            let nzl = cache.nzc[zi - 1];
            if nzl != 0xff {
                if LEFT_BLK_INSIDE_MB[z] != 0 {
                    left = cur;
                }
                na = i32::from(nzl != 0 || self.cur_pic_mb_type(base, left) == MB_TYPE_INTRA_PCM);
            }
            let inc = (na + (nb << 1)) as usize;
            cbf_bit = self.bin(buf, off + inc)?;
        }
        Ok(cbf_bit)
    }

    /// 원본 `ParseSignificantMapCabac` (1319): 반환 = 비영 계수 수 (`uiCoeffNum`), `map` 에 1/0
    fn parse_significant_map_cabac(&mut self, buf: &[u8], map: &mut [i32; 64], res_property: i32) -> R<u32> {
        let p = res_property as usize;
        let is8 = res_property == basis::LUMA_DC_AC_8;
        let map_base = (if is8 { NEW_CTX_OFFSET_MAP_8X8 } else { NEW_CTX_OFFSET_MAP }) + BLOCK_CAT2_CTX_OFFSET_MAP[p];
        let last_base = (if is8 { NEW_CTX_OFFSET_LAST_8X8 } else { NEW_CTX_OFFSET_LAST }) + BLOCK_CAT2_CTX_OFFSET_LAST[p];
        let mut num = 0u32;
        let i1 = MAX_POS[p] as usize;
        let mut w = 0usize; // 쓰는 위치 (원본 pSignificantMap++)
        for i in 0..i1 {
            let ctx = if is8 { basis::IDX2CTX_SIGNIFICANT_COEFF_FLAG8X8[i] as usize } else { i };
            let code = self.bin(buf, map_base + ctx)?;
            if code != 0 {
                map[w] = 1;
                w += 1;
                num += 1;
                let ctx = if is8 { basis::IDX2CTX_LAST_SIGNIFICANT_COEFF_FLAG8X8[i] as usize } else { i };
                let code = self.bin(buf, last_base + ctx)?;
                if code != 0 {
                    for k in 0..(i1 - i) {
                        if let Some(x) = map.get_mut(w + k) {
                            *x = 0;
                        }
                    }
                    return Ok(num);
                }
            } else {
                map[w] = 0;
                w += 1;
            }
        }
        // 마지막 위치는 신호 없이 1
        map[w] = 1;
        num += 1;
        Ok(num)
    }

    /// 원본 `ParseSignificantCoeffCabac` (1364)
    fn parse_significant_coeff_cabac(&mut self, buf: &[u8], sig: &mut [i32; 64], res_property: i32) -> R<()> {
        let p = res_property as usize;
        let is8 = res_property == basis::LUMA_DC_AC_8;
        let one_base = (if is8 { NEW_CTX_OFFSET_ONE_8X8 } else { NEW_CTX_OFFSET_ONE }) + BLOCK_CAT2_CTX_OFFSET_ONE[p];
        let abs_base = (if is8 { NEW_CTX_OFFSET_ABS_8X8 } else { NEW_CTX_OFFSET_ABS }) + BLOCK_CAT2_CTX_OFFSET_ABS[p];
        let max_type = MAX_C2[p];
        let mut i = MAX_POS[p];
        let mut c1: i32 = 1;
        let mut c2: i32 = 0;
        while i >= 0 {
            let cur = sig[i as usize];
            if cur != 0 {
                let code = self.bin(buf, one_base + c1 as usize)?;
                let mut v = cur.wrapping_add(code as i32);
                if v == 2 {
                    let code = self.cabac.engine.decode_ueg_level(buf, &mut self.cabac.ctx, abs_base + c2 as usize)?;
                    v = v.wrapping_add(code as i32);
                    c2 += 1;
                    c2 = c2.min(max_type);
                    c1 = 0;
                } else if c1 != 0 {
                    c1 += 1;
                    c1 = c1.min(4);
                }
                let code = self.cabac.engine.decode_bypass(buf)?;
                if code != 0 {
                    v = v.wrapping_neg();
                }
                sig[i as usize] = v;
            }
            i -= 1;
        }
        Ok(())
    }

    /// 계수 쓰기 (범위 밖은 무시: 원본에서는 일어나지 않는 일)
    #[inline]
    fn coef_set(&mut self, i: usize, v: i16) {
        if let Some(x) = self.coef.get_mut(i) {
            *x = v;
        }
    }
    #[inline]
    fn coef_get(&self, i: usize) -> i16 {
        self.coef.get(i).copied().unwrap_or(0)
    }

    /// 4x4 역양자화 표 값 (스케일링 리스트): `dequant[(kind*52 + qp)*16 + pos]`
    #[inline]
    fn deq4(&self, kind: i32, qp: u8, pos: usize) -> i32 {
        let i = ((kind as usize) * 52 + qp as usize) * 16 + pos;
        i32::from(self.dequant.get(i).copied().unwrap_or(0))
    }
    /// 8x8: `dequant[6*52*16 + ((kind-6)*52 + qp)*64 + pos]`
    #[inline]
    fn deq8(&self, kind: i32, qp: u8, pos: usize) -> i32 {
        let k = (kind - 6).max(0) as usize;
        let i = 6 * 52 * 16 + (k * 52 + usize::from(qp)) * 64 + pos;
        i32::from(self.dequant.get(i).copied().unwrap_or(0))
    }

    /// 원본 `ParseResidualBlockCabac` (1439): 잔차 블록 하나. `res_property` = `basis::LUMA_DC_AC_INTRA` 등.
    /// 계수는 `self.coef[coef_off + scan_table[j]]` 에 **역양자화해서** 넣는다 (원본과 같음).
    pub fn parse_residual_block_cabac(&mut self, br: &mut BitReader<'_>, neigh: &NeighAvail, cache: &mut MbCache, index: i32, max_num_coeff: i32, scan_table: &[u8], res_property: i32, coef_off: usize, qp: u8) -> R<()> {
        let buf = br.buf();
        let z = index.max(0) as usize;
        let mut sig = [0i32; 64];
        let (mb_res, res_prop) = basis::get_mb_res_property(res_property, false);
        let use_sl = self.params.use_scaling_list;
        let qp_i = (usize::from(qp)).min(51);
        let cbp_bit = self.parse_cbf_info_cabac(buf, neigh, cache, z, res_prop)?;
        let mut total = 0u32;
        if cbp_bit != 0 {
            total = self.parse_significant_map_cabac(buf, &mut sig, res_prop)?;
            self.parse_significant_coeff_cabac(buf, &mut sig, res_prop)?;
        }
        let cz = tables::CACHE_NZC_SCAN_IDX[z] as usize;
        cache.nzc[cz] = total as u8;
        if total == 0 {
            return Ok(());
        }
        let scan = |j: usize| -> usize { scan_table.get(j).copied().unwrap_or(0) as usize };
        if res_prop == basis::I16_LUMA_DC {
            for j in 0..16 {
                self.coef_set(coef_off + scan(j), sig[j] as i16);
            }
            let qmul = if use_sl { self.deq4(0, qp_i as u8, 0) as u16 } else { (u32::from(tables::DEQUANT_COEFF.get(qp_i).map(|r| r[0]).unwrap_or(0)) << 4) as u16 };
            if let Some(b) = self.coef.get_mut(coef_off..) {
                super::intra::luma_dc_dequant_idct(b, i32::from(qp), qmul);
            }
        } else if res_prop == basis::CHROMA_DC_U || res_prop == basis::CHROMA_DC_V {
            for j in 0..4 {
                self.coef_set(coef_off + scan(j), sig[j] as i16);
            }
            if let Some(b) = self.coef.get_mut(coef_off..) {
                super::intra::chroma_dc_idct(b);
            }
            let mul0 = if !use_sl { tables::DEQUANT_COEFF.get(qp_i).map(|r| i64::from(r[0])).unwrap_or(0) } else { i64::from(self.deq4(mb_res, qp_i as u8, 0)) };
            let sh = if !use_sl { 1 } else { 5 };
            for j in 0..4 {
                let p = coef_off + scan(j);
                let v = (i64::from(self.coef_get(p)) * mul0) >> sh;
                self.coef_set(p, v as i16);
            }
        } else {
            for j in 0..16 {
                if sig[j] != 0 {
                    let pos = scan(j);
                    let v = if !use_sl {
                        let m = tables::DEQUANT_COEFF.get(qp_i).map(|r| i32::from(r[pos & 7])).unwrap_or(0);
                        sig[j].wrapping_mul(m) as i16
                    } else {
                        ((i64::from(sig[j]) * i64::from(self.deq4(mb_res, qp_i as u8, pos)) + 8) >> 4) as i16
                    };
                    self.coef_set(coef_off + pos, v);
                }
            }
        }
        let _ = max_num_coeff;
        Ok(())
    }

    /// 원본 `ParseResidualBlockCabac8x8` (1399)
    pub fn parse_residual_block_cabac8x8(&mut self, br: &mut BitReader<'_>, _neigh: &NeighAvail, cache: &mut MbCache, index: i32, max_num_coeff: i32, scan_table: &[u8], res_property: i32, coef_off: usize, qp: u8) -> R<()> {
        let buf = br.buf();
        let z = index.max(0) as usize;
        let mut sig = [0i32; 64];
        let (mb_res, res_prop) = basis::get_mb_res_property(res_property, false);
        let use_sl = self.params.use_scaling_list;
        let qp_i = (usize::from(qp)).min(51);
        let total = self.parse_significant_map_cabac(buf, &mut sig, res_prop)?;
        self.parse_significant_coeff_cabac(buf, &mut sig, res_prop)?;
        for k in 0..4 {
            let ci = tables::CACHE_NZC_SCAN_IDX.get(z + k).copied().unwrap_or(0) as usize;
            if let Some(x) = cache.nzc.get_mut(ci) {
                *x = total as u8;
            }
        }
        if total == 0 {
            return Ok(());
        }
        if res_prop == basis::LUMA_DC_AC_8 {
            let q = i32::from(qp);
            for j in 0..64usize {
                if sig[j] != 0 {
                    let i = scan_table.get(j).copied().unwrap_or(0) as usize;
                    let m = if !use_sl { tables::DEQUANT_COEFF8X8.get(qp_i).map(|r| i32::from(r[i])).unwrap_or(0) } else { self.deq8(mb_res, qp_i as u8, i) };
                    let v = if q >= 36 { sig[j].wrapping_mul(m).wrapping_mul(1i32.wrapping_shl((q / 6 - 6) as u32)) } else { (sig[j].wrapping_mul(m).wrapping_add(1i32.wrapping_shl((5 - q / 6) as u32))) >> (6 - q / 6) };
                    self.coef_set(coef_off + i, v as i16);
                }
            }
        }
        let _ = max_num_coeff;
        Ok(())
    }

    /// 원본 `ParseIPCMInfoCabac` (1503): I_PCM 샘플을 비트열에서 읽어 현재 그림의 해당 MB 자리에 바로 쓰고 엔진을 다시 시작
    pub fn parse_ipcm_info_cabac(&mut self, br: &mut BitReader<'_>) -> R<()> {
        let buf = br.buf();
        let xy = self.cb_xy();
        let base = self.cur_base()?;
        let pic = self.dq.dec.or(self.dec_pic).ok_or(ERR_INFO_UNINIT)? as usize;
        if let Some(p) = self.pic_mb.get_mut(base + xy) {
            p.mb_type = MB_TYPE_INTRA_PCM;
        }
        self.cabac.engine.restore_to_bs(br);
        let end = self.cabac.engine.end;
        let cur = self.cabac.engine.pos;
        let bytes_left = end as isize - cur as isize;
        if bytes_left < I_PCM_MB_SIZE_IN_BYTE as isize {
            return Err(generate_error_no(ERR_LEVEL_MB_DATA, ERR_CABAC_NO_BS_TO_READ));
        }
        // 화소 복사
        let (stride_l, stride_c) = (self.pics[pic].linesize[0] as isize, self.pics[pic].linesize[1] as isize);
        let (mbx, mby) = (self.dq.mb_x as isize, self.dq.mb_y as isize);
        let off_l = (mbx + mby * stride_l) << 4;
        let off_c = (mbx + mby * stride_c) << 3;
        let d0 = self.pics[pic].data_off;
        let mut src = cur;
        let put = |pix: &mut [u8], dst: isize, n: usize, src: &mut usize| {
            if dst >= 0 {
                for k in 0..n {
                    if let Some(x) = pix.get_mut(dst as usize + k) {
                        *x = buf.get(*src + k).copied().unwrap_or(0);
                    }
                }
            }
            *src += n;
        };
        for i in 0..16isize {
            put(self.pix, d0[0] as isize + off_l + i * stride_l, 16, &mut src);
        }
        for i in 0..8isize {
            put(self.pix, d0[1] as isize + off_c + i * stride_c, 8, &mut src);
        }
        for i in 0..8isize {
            put(self.pix, d0[2] as isize + off_c + i * stride_c, 8, &mut src);
        }
        let newcur = cur + I_PCM_MB_SIZE_IN_BYTE;
        if let Some(m) = self.mbs.get_mut(xy) {
            m.luma_qp = 0;
            m.chroma_qp = [0, 0];
            m.nzc = [16; 24];
        }
        // 엔진 다시 시작 (원본: InitReadBits(pBs, 1) → InitCabacDecEngineFromBS)
        br.set_pos(newcur * 8);
        self.cabac.engine.start_at(buf, newcur, end)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// mv 예측 (mv_pred.cpp 의 사본)
// ---------------------------------------------------------------------------------------------------------------------

/// 원본 `PredMv` (mv_pred.cpp:706)
fn pred_mv(cache: &MbCache, list: usize, part_idx: usize, part_width: i32, iref: i8) -> [i16; 2] {
    let c = tables::CACHE30_SCAN_IDX[part_idx] as usize;
    let left = c - 1;
    let top = c - 6;
    let rt = top + part_width as usize;
    let lt = top - 1;
    let left_ref = cache.ref_idx[list][left];
    let top_ref = cache.ref_idx[list][top];
    let rt_ref = cache.ref_idx[list][rt];
    let lt_ref = cache.ref_idx[list][lt];
    let mut diag_ref = rt_ref;
    let amv = cache.mv[list][left];
    let bmv = cache.mv[list][top];
    let mut cmv = cache.mv[list][rt];
    if REF_NOT_AVAIL == diag_ref {
        diag_ref = lt_ref;
        cmv = cache.mv[list][lt];
    }
    let match_ref = i32::from(iref == left_ref) + i32::from(iref == top_ref) + i32::from(iref == diag_ref);
    if REF_NOT_AVAIL == top_ref && REF_NOT_AVAIL == diag_ref && left_ref >= REF_NOT_IN_LIST {
        return amv;
    }
    if 1 == match_ref {
        if iref == left_ref {
            amv
        } else if iref == top_ref {
            bmv
        } else {
            cmv
        }
    } else {
        [median(i32::from(amv[0]), i32::from(bmv[0]), i32::from(cmv[0])) as i16, median(i32::from(amv[1]), i32::from(bmv[1]), i32::from(cmv[1])) as i16]
    }
}

/// 원본 `PredInter8x16Mv` (753)
fn pred_inter_8x16_mv(cache: &MbCache, list: usize, part_idx: usize, iref: i8) -> [i16; 2] {
    if 0 == part_idx {
        if iref == cache.ref_idx[list][6] {
            return cache.mv[list][6];
        }
    } else {
        let mut diag = cache.ref_idx[list][5];
        let mut index = 5;
        if REF_NOT_AVAIL == diag {
            diag = cache.ref_idx[list][2];
            index = 2;
        }
        if iref == diag {
            return cache.mv[list][index];
        }
    }
    pred_mv(cache, list, part_idx, 2, iref)
}

/// 원본 `PredInter16x8Mv` (776)
fn pred_inter_16x8_mv(cache: &MbCache, list: usize, part_idx: usize, iref: i8) -> [i16; 2] {
    if 0 == part_idx {
        if iref == cache.ref_idx[list][1] {
            return cache.mv[list][1];
        }
    } else if iref == cache.ref_idx[list][18] {
        return cache.mv[list][18];
    }
    pred_mv(cache, list, part_idx, 4, iref)
}

// ---------------------------------------------------------------------------------------------------------------------
// 갱신 보조 (원본 `UpdateP*`: parse_mb_syn_cabac.cpp 104~222, mv_pred.cpp 797~950, 1175)
// ---------------------------------------------------------------------------------------------------------------------

/// `UpdateP16x16MotionInfo` (mv_pred.cpp:797): 그림 쪽만 (캐시는 건드리지 않음)
fn update_p16x16_motion_info(pm: &mut PicMb, list: usize, iref: i8, mv: [i16; 2]) {
    fill_i8(&mut pm.ref_idx[list], 0, 16, iref);
    fill_mv(&mut pm.mv[list], 0, 16, mv);
}
/// `UpdateP16x16RefIdx` (mv_pred.cpp:830)
fn update_p16x16_ref_idx(pm: &mut PicMb, list: usize, iref: i8) {
    fill_i8(&mut pm.ref_idx[list], 0, 16, iref);
}
/// `UpdateP16x16MotionOnly` (mv_pred.cpp:845)
fn update_p16x16_motion_only(pm: &mut PicMb, list: usize, mv: [i16; 2]) {
    fill_mv(&mut pm.mv[list], 0, 16, mv);
}
/// `UpdateP16x16MvdCabac` (parse_mb_syn_cabac.cpp:170)
fn update_p16x16_mvd(mi: &mut MbInfo, mvd: [i16; 2], list: usize) {
    fill_mv(&mut mi.mvd[list], 0, 16, mvd);
}
/// `UpdateP16x8RefIdxCabac` (104): 그림 + 캐시
fn update_p16x8_ref_idx(pm: &mut PicMb, cache: &mut MbCache, part: usize, iref: i8, list: usize) {
    let s4 = tables::SCAN4[part] as usize;
    let c = tables::CACHE30_SCAN_IDX[part] as usize;
    fill_i8(&mut pm.ref_idx[list], s4, 4, iref);
    fill_i8(&mut pm.ref_idx[list], 4 + s4, 4, iref);
    fill_i8(&mut cache.ref_idx[list], c, 4, iref);
    fill_i8(&mut cache.ref_idx[list], 6 + c, 4, iref);
}
/// `UpdateP8x16RefIdxCabac` (121)
fn update_p8x16_ref_idx(pm: &mut PicMb, cache: &mut MbCache, part: usize, iref: i8, list: usize) {
    let mut part = part;
    for _ in 0..2 {
        let s4 = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        fill_i8(&mut pm.ref_idx[list], s4, 2, iref);
        fill_i8(&mut pm.ref_idx[list], 4 + s4, 2, iref);
        fill_i8(&mut cache.ref_idx[list], c, 2, iref);
        fill_i8(&mut cache.ref_idx[list], 6 + c, 2, iref);
        part += 8;
    }
}
/// `UpdateP8x8RefIdxCabac` (141) = `Update8x8RefIdx` (mv_pred.cpp:1175): 그림 쪽 8x8 블록 네 칸
fn update_8x8_ref_idx(pm: &mut PicMb, part: usize, list: usize, iref: i8) {
    let s4 = tables::SCAN4[part] as usize;
    fill_i8(&mut pm.ref_idx[list], s4, 2, iref);
    fill_i8(&mut pm.ref_idx[list], s4 + 4, 2, iref);
}
/// `UpdateP8x8RefCacheIdxCabac` (1559): 캐시 쪽
fn update_p8x8_ref_cache_idx(cache: &mut MbCache, part: usize, list: usize, iref: i8) {
    let c = tables::CACHE30_SCAN_IDX[part] as usize;
    fill_i8(&mut cache.ref_idx[list], c, 2, iref);
    fill_i8(&mut cache.ref_idx[list], c + 6, 2, iref);
}
/// `UpdateP8x8DirectCabac` (151)
fn update_p8x8_direct(mi: &mut MbInfo, part: usize) {
    let s4 = tables::SCAN4[part] as usize;
    fill_i8(&mut mi.direct, s4, 2, 1);
    fill_i8(&mut mi.direct, s4 + 4, 2, 1);
}
/// `UpdateP16x16DirectCabac` (158)
fn update_p16x16_direct(mi: &mut MbInfo) {
    fill_i8(&mut mi.direct, 0, 16, 1);
}
/// `UpdateP16x8MotionInfo` (mv_pred.cpp:871): 그림 + 캐시
fn update_p16x8_motion_info(pm: &mut PicMb, cache: &mut MbCache, list: usize, part: usize, iref: i8, mv: [i16; 2]) {
    let mut part = part;
    for _ in 0..2 {
        let s4 = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        fill_i8(&mut pm.ref_idx[list], s4, 2, iref);
        fill_i8(&mut pm.ref_idx[list], s4 + 4, 2, iref);
        fill_mv(&mut pm.mv[list], s4, 2, mv);
        fill_mv(&mut pm.mv[list], s4 + 4, 2, mv);
        fill_i8(&mut cache.ref_idx[list], c, 2, iref);
        fill_i8(&mut cache.ref_idx[list], c + 6, 2, iref);
        fill_mv(&mut cache.mv[list], c, 2, mv);
        fill_mv(&mut cache.mv[list], c + 6, 2, mv);
        part += 4;
    }
}
/// `UpdateP8x16MotionInfo` (910)
fn update_p8x16_motion_info(pm: &mut PicMb, cache: &mut MbCache, list: usize, part: usize, iref: i8, mv: [i16; 2]) {
    let mut part = part;
    for _ in 0..2 {
        let s4 = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        fill_i8(&mut pm.ref_idx[list], s4, 2, iref);
        fill_i8(&mut pm.ref_idx[list], s4 + 4, 2, iref);
        fill_mv(&mut pm.mv[list], s4, 2, mv);
        fill_mv(&mut pm.mv[list], s4 + 4, 2, mv);
        fill_i8(&mut cache.ref_idx[list], c, 2, iref);
        fill_i8(&mut cache.ref_idx[list], c + 6, 2, iref);
        fill_mv(&mut cache.mv[list], c, 2, mv);
        fill_mv(&mut cache.mv[list], c + 6, 2, mv);
        part += 8;
    }
}
/// `UpdateP16x8MvdCabac` (181)
fn update_p16x8_mvd(mi: &mut MbInfo, cache: &mut MbCache, part: usize, mvd: [i16; 2], list: usize) {
    let mut part = part;
    for _ in 0..2 {
        let s4 = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        fill_mv(&mut mi.mvd[list], s4, 2, mvd);
        fill_mv(&mut mi.mvd[list], s4 + 4, 2, mvd);
        fill_mv(&mut cache.mvd[list], c, 2, mvd);
        fill_mv(&mut cache.mvd[list], c + 6, 2, mvd);
        part += 4;
    }
}
/// `UpdateP8x16MvdCabac` (202)
fn update_p8x16_mvd(mi: &mut MbInfo, cache: &mut MbCache, part: usize, mvd: [i16; 2], list: usize) {
    let mut part = part;
    for _ in 0..2 {
        let s4 = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        fill_mv(&mut mi.mvd[list], s4, 2, mvd);
        fill_mv(&mut mi.mvd[list], s4 + 4, 2, mvd);
        fill_mv(&mut cache.mvd[list], c, 2, mvd);
        fill_mv(&mut cache.mvd[list], c + 6, 2, mvd);
        part += 8;
    }
}

/// 서브 MB 분할 하나의 mv·mvd 를 그림/MB/캐시에 기록 (원본 `ParseInterPMotionInfoCabac` 689~714 와 `ParseInterBMotionInfoCabac` 1041~1073).
/// 종류 판정 순서는 B 쪽 (8x8 → 4x4 → 4x8 → 8x4) — P 의 서브 종류는 비트가 하나뿐이라 같은 결과.
fn store_sub_mv(pm: &mut PicMb, mi: &mut MbInfo, cache: &mut MbCache, list: usize, part: usize, sub: u32, mv: [i16; 2], mvd: [i16; 2]) {
    let s4 = tables::SCAN4[part] as usize;
    let c = tables::CACHE30_SCAN_IDX[part] as usize;
    if sub & SUB_MB_TYPE_8X8 != 0 {
        for (a, k) in [(s4, 2usize), (s4 + 4, 2)] {
            fill_mv(&mut pm.mv[list], a, k, mv);
            fill_mv(&mut mi.mvd[list], a, k, mvd);
        }
        for (a, k) in [(c, 2usize), (c + 6, 2)] {
            fill_mv(&mut cache.mv[list], a, k, mv);
            fill_mv(&mut cache.mvd[list], a, k, mvd);
        }
    } else if sub & SUB_MB_TYPE_4X4 != 0 {
        fill_mv(&mut pm.mv[list], s4, 1, mv);
        fill_mv(&mut mi.mvd[list], s4, 1, mvd);
        fill_mv(&mut cache.mv[list], c, 1, mv);
        fill_mv(&mut cache.mvd[list], c, 1, mvd);
    } else if sub & SUB_MB_TYPE_4X8 != 0 {
        for a in [s4, s4 + 4] {
            fill_mv(&mut pm.mv[list], a, 1, mv);
            fill_mv(&mut mi.mvd[list], a, 1, mvd);
        }
        for a in [c, c + 6] {
            fill_mv(&mut cache.mv[list], a, 1, mv);
            fill_mv(&mut cache.mvd[list], a, 1, mvd);
        }
    } else {
        // 8x4
        fill_mv(&mut pm.mv[list], s4, 2, mv);
        fill_mv(&mut mi.mvd[list], s4, 2, mvd);
        fill_mv(&mut cache.mv[list], c, 2, mv);
        fill_mv(&mut cache.mvd[list], c, 2, mvd);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// B 직접 모드 (mv_pred.cpp 의 사본)
// ---------------------------------------------------------------------------------------------------------------------

/// `FillSpatialDirect8x8Mv` (mv_pred.cpp:950). `cache` 가 `None` 이면 원본의 `pMotionVector`/`pMvdCache` 가 NULL.
fn fill_spatial_direct_8x8_mv(dq: &DqLayer, pm: &mut PicMb, mi: &mut MbInfo, mut cache: Option<&mut MbCache>, idx8: usize, part_count: usize, part_w: usize, sub: u32, is_long_ref: bool, mv_direct: &[[i16; 2]; 2], refs: &[i8; 2]) {
    for j in 0..part_count {
        let part = idx8 + j * part_w;
        let s4 = tables::SCAN4[part] as usize;
        let coloc = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        if sub & SUB_MB_TYPE_8X8 != 0 {
            for list in 0..2 {
                let mv = mv_direct[list];
                for a in [s4, s4 + 4] {
                    fill_mv(&mut pm.mv[list], a, 2, mv);
                    fill_mv(&mut mi.mvd[list], a, 2, [0, 0]);
                }
                if let Some(ch) = cache.as_deref_mut() {
                    for a in [c, c + 6] {
                        fill_mv(&mut ch.mv[list], a, 2, mv);
                        fill_mv(&mut ch.mvd[list], a, 2, [0, 0]);
                    }
                }
            }
        } else {
            for list in 0..2 {
                let mv = mv_direct[list];
                fill_mv(&mut pm.mv[list], s4, 1, mv);
                fill_mv(&mut mi.mvd[list], s4, 1, [0, 0]);
                if let Some(ch) = cache.as_deref_mut() {
                    fill_mv(&mut ch.mv[list], c, 1, mv);
                    fill_mv(&mut ch.mvd[list], c, 1, [0, 0]);
                }
            }
        }
        let nonzero = mv_direct[LIST_0] != [0, 0] || mv_direct[LIST_1] != [0, 0];
        if nonzero {
            let col_zero = dq.coloc_intra[coloc] == 0 && !is_long_ref && (dq.coloc_ref_index[LIST_0][coloc] == 0 || (dq.coloc_ref_index[LIST_0][coloc] < 0 && dq.coloc_ref_index[LIST_1][coloc] == 0));
            let mv_coloc = if dq.coloc_ref_index[LIST_0][coloc] == 0 { &dq.coloc_mv[LIST_0] } else { &dq.coloc_mv[LIST_1] };
            let mv = mv_coloc[coloc];
            let small = ((i32::from(mv[0]) + 1) as u32) <= 2 && ((i32::from(mv[1]) + 1) as u32) <= 2;
            if col_zero && small {
                for list in 0..2 {
                    if refs[list] == 0 {
                        if sub & SUB_MB_TYPE_8X8 != 0 {
                            for a in [s4, s4 + 4] {
                                fill_mv(&mut pm.mv[list], a, 2, [0, 0]);
                                fill_mv(&mut mi.mvd[list], a, 2, [0, 0]);
                            }
                            if let Some(ch) = cache.as_deref_mut() {
                                for a in [c, c + 6] {
                                    fill_mv(&mut ch.mv[list], a, 2, [0, 0]);
                                    fill_mv(&mut ch.mvd[list], a, 2, [0, 0]);
                                }
                            }
                        } else {
                            fill_mv(&mut pm.mv[list], s4, 1, [0, 0]);
                            fill_mv(&mut mi.mvd[list], s4, 1, [0, 0]);
                            if let Some(ch) = cache.as_deref_mut() {
                                fill_mv(&mut ch.mv[list], c, 1, [0, 0]);
                                fill_mv(&mut ch.mvd[list], c, 1, [0, 0]);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// `FillTemporalDirect8x8Mv` (mv_pred.cpp:1077). `mv_coloc` = `iColocMv[LIST_0]` 또는 `[LIST_1]` 의 사본 (원본은 포인터)
fn fill_temporal_direct_8x8_mv(dq: &DqLayer, pm: &mut PicMb, mi: &mut MbInfo, mut cache: Option<&mut MbCache>, idx8: usize, part_count: usize, part_w: usize, sub: u32, refs: &[i8; 2], mv_coloc: &[[i16; 2]; 16]) {
    let mut mv_direct = [[0i16; 2]; 2];
    let scale = |r: i8, comp: i16| -> i16 {
        let sc = i32::from(dq.slice.mv_scale[LIST_0].get(r.max(0) as usize).copied().unwrap_or(0));
        ((sc * i32::from(comp) + 128) >> 8) as i16
    };
    for j in 0..part_count {
        let part = idx8 + j * part_w;
        let s4 = tables::SCAN4[part] as usize;
        let coloc = tables::SCAN4[part] as usize;
        let c = tables::CACHE30_SCAN_IDX[part] as usize;
        let mv = mv_coloc[coloc];
        if sub & SUB_MB_TYPE_8X8 != 0 {
            if dq.coloc_intra[coloc] == 0 {
                mv_direct[LIST_0][0] = scale(refs[LIST_0], mv[0]);
                mv_direct[LIST_0][1] = scale(refs[LIST_0], mv[1]);
            }
            for a in [s4, s4 + 4] {
                fill_mv(&mut pm.mv[LIST_0], a, 2, mv_direct[LIST_0]);
                fill_mv(&mut mi.mvd[LIST_0], a, 2, [0, 0]);
            }
            if let Some(ch) = cache.as_deref_mut() {
                for a in [c, c + 6] {
                    fill_mv(&mut ch.mv[LIST_0], a, 2, mv_direct[LIST_0]);
                    fill_mv(&mut ch.mvd[LIST_0], a, 2, [0, 0]);
                }
            }
            if dq.coloc_intra[tables::SCAN4[idx8] as usize] == 0 {
                mv_direct[LIST_1][0] = mv_direct[LIST_0][0].wrapping_sub(mv[0]);
                mv_direct[LIST_1][1] = mv_direct[LIST_0][1].wrapping_sub(mv[1]);
            }
            for a in [s4, s4 + 4] {
                fill_mv(&mut pm.mv[LIST_1], a, 2, mv_direct[LIST_1]);
                fill_mv(&mut mi.mvd[LIST_1], a, 2, [0, 0]);
            }
            if let Some(ch) = cache.as_deref_mut() {
                for a in [c, c + 6] {
                    fill_mv(&mut ch.mv[LIST_1], a, 2, mv_direct[LIST_1]);
                    fill_mv(&mut ch.mvd[LIST_1], a, 2, [0, 0]);
                }
            }
        } else {
            if dq.coloc_intra[coloc] == 0 {
                mv_direct[LIST_0][0] = scale(refs[LIST_0], mv[0]);
                mv_direct[LIST_0][1] = scale(refs[LIST_0], mv[1]);
            }
            fill_mv(&mut pm.mv[LIST_0], s4, 1, mv_direct[LIST_0]);
            fill_mv(&mut mi.mvd[LIST_0], s4, 1, [0, 0]);
            if let Some(ch) = cache.as_deref_mut() {
                fill_mv(&mut ch.mv[LIST_0], c, 1, mv_direct[LIST_0]);
                fill_mv(&mut ch.mvd[LIST_0], c, 1, [0, 0]);
            }
            if dq.coloc_intra[coloc] == 0 {
                mv_direct[LIST_1][0] = mv_direct[LIST_0][0].wrapping_sub(mv[0]);
                mv_direct[LIST_1][1] = mv_direct[LIST_0][1].wrapping_sub(mv[1]);
            }
            fill_mv(&mut pm.mv[LIST_1], s4, 1, mv_direct[LIST_1]);
            fill_mv(&mut mi.mvd[LIST_1], s4, 1, [0, 0]);
            if let Some(ch) = cache.as_deref_mut() {
                fill_mv(&mut ch.mv[LIST_1], c, 1, mv_direct[LIST_1]);
                fill_mv(&mut ch.mvd[LIST_1], c, 1, [0, 0]);
            }
        }
    }
}

impl Dec<'_> {
    /// `MapColToList0` (mv_pred.cpp:1158)
    fn dm_map_col_to_list0(&self, coloc_ref_l0: i8, ref0_count: i32) -> i8 {
        if self.error_code & DS_REF_LOST == DS_REF_LOST {
            return 0;
        }
        if let Some(p1) = self.ref_pic.ref_list[LIST_1][0] {
            let col = self.pics[usize::from(p1)].ref_pic[LIST_0].get(coloc_ref_l0.max(0) as usize).copied().flatten();
            if coloc_ref_l0 >= 0 {
                if let Some(cp) = col {
                    let poc = self.pics[usize::from(cp)].frame_poc;
                    for i in 0..ref0_count.max(0) as usize {
                        if let Some(Some(rp)) = self.ref_pic.ref_list[LIST_0].get(i) {
                            if self.pics[*rp as usize].frame_poc == poc {
                                return i as i8;
                            }
                        }
                    }
                }
            }
        }
        0
    }

    /// `GetColocatedMb` (mv_pred.cpp:310): 같은 자리 정보를 `self.dq.coloc_*` 에 채우고 (MB 종류, 서브 종류) 를 돌려줌. `cur_type` = 현재 MB 의 mb_type.
    fn dm_get_colocated_mb(&mut self, xy: usize, cur_type: u32) -> R<(u32, u32)> {
        let is8x8 = cur_type & MB_TYPE_8X8 != 0;
        let mut mb_type = cur_type;
        let coloc_pic = match self.ref_pic.ref_list[LIST_1][0] {
            Some(p) => p,
            None => return Err(generate_error_no(ERR_LEVEL_SLICE_DATA, ERR_INFO_REFERENCE_PIC_LOST)),
        };
        let cbase = usize::from(coloc_pic) * self.pic_mb_count;
        let cpm = self.pic_mb.get(cbase + xy).copied().unwrap_or_default();
        let mut coloc_type = cpm.mb_type;
        if coloc_type == MB_TYPE_SKIP {
            coloc_type |= MB_TYPE_16X16 | MB_TYPE_P0L0 | MB_TYPE_P1L0;
        }
        let sub;
        if coloc_type & MB_TYPE_8X8 != 0 && !self.sps.direct_8x8_inference_flag {
            sub = SUB_MB_TYPE_4X4 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_8X8 | MB_TYPE_L0 | MB_TYPE_L1;
        } else if !is8x8 && ((coloc_type & MB_TYPE_16X16) != 0 || is_intra(coloc_type)) {
            sub = SUB_MB_TYPE_8X8 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_16X16 | MB_TYPE_L0 | MB_TYPE_L1;
        } else {
            sub = SUB_MB_TYPE_8X8 | MB_TYPE_P0L0 | MB_TYPE_P0L1 | MB_TYPE_DIRECT;
            mb_type |= MB_TYPE_8X8 | MB_TYPE_L0 | MB_TYPE_L1;
        }
        if is_intra(coloc_type) {
            self.dq.coloc_intra = [1; 16];
            return Ok((mb_type, sub));
        }
        self.dq.coloc_intra = [0; 16];
        let has_l1 = coloc_type & MB_TYPE_L1 != 0;
        if mb_type & MB_TYPE_16X16 != 0 {
            let mv1 = if has_l1 { cpm.mv[LIST_1][0] } else { [0, 0] };
            self.dq.coloc_mv[LIST_0][0] = cpm.mv[LIST_0][0];
            self.dq.coloc_mv[LIST_1][0] = mv1;
            self.dq.coloc_ref_index[LIST_0][0] = cpm.ref_idx[LIST_0][0];
            self.dq.coloc_ref_index[LIST_1][0] = if has_l1 { cpm.ref_idx[LIST_1][0] } else { REF_NOT_IN_LIST };
        } else if !self.sps.direct_8x8_inference_flag {
            self.dq.coloc_mv[LIST_0] = cpm.mv[LIST_0];
            self.dq.coloc_ref_index[LIST_0] = cpm.ref_idx[LIST_0];
            if has_l1 {
                self.dq.coloc_mv[LIST_1] = cpm.mv[LIST_1];
                self.dq.coloc_ref_index[LIST_1] = cpm.ref_idx[LIST_1];
            } else {
                self.dq.coloc_ref_index[LIST_1] = [REF_NOT_IN_LIST; 16];
            }
        } else {
            let nl = 1 + usize::from(has_l1);
            for list in 0..nl {
                for (dst, srcidx) in [(0usize, 0usize), (2, 3), (8, 12), (10, 15)] {
                    for k in [0usize, 1, 4, 5] {
                        self.dq.coloc_mv[list][dst + k] = cpm.mv[list][srcidx];
                        // 원본 SetRectBlock(w=2,h=2,size=1) 은 16비트로 `val * 0x0101` 을 써서 음수 값의 둘째 칸이 val - 1 이 된다 (그대로 재현)
                        let w16 = (i32::from(cpm.ref_idx[list][srcidx]) as u32).wrapping_mul(0x0101) as u16;
                        self.dq.coloc_ref_index[list][dst + k] = if k & 1 == 0 { w16 as u8 as i8 } else { (w16 >> 8) as u8 as i8 };
                    }
                }
            }
            if !has_l1 {
                self.dq.coloc_ref_index[LIST_1] = [REF_NOT_IN_LIST; 16];
            }
        }
        Ok((mb_type, sub))
    }

    /// `PredMvBDirectSpatial` (mv_pred.cpp:392)
    fn dm_pred_spatial(&mut self, base: usize, xy: usize, pm: &mut PicMb, mi: &mut MbInfo, out: &mut DirectOut) -> R<()> {
        let skip_or_direct = is_skip(pm.mb_type) || is_direct(pm.mb_type);
        let (mut mb_type, mut sub) = self.dm_get_colocated_mb(xy, pm.mb_type)?;
        let cur_x = self.dq.mb_x;
        let cur_y = self.dq.mb_y;
        let mbw = self.dq.mb_width;
        let cur_slice = mi.slice_idc;
        let slice_of = |s: &Self, i: usize| s.mbs.get(i).map(|m| m.slice_idc).unwrap_or(-1);
        let (mut left_avail, mut top_avail, mut lt_avail, mut rt_avail) = (false, false, false, false);
        let (mut left_xy, mut top_xy, mut lt_xy, mut rt_xy) = (0usize, 0usize, 0usize, 0usize);
        if cur_x != 0 {
            left_xy = xy.wrapping_sub(1);
            left_avail = slice_of(self, left_xy) == cur_slice;
        }
        if cur_y != 0 {
            top_xy = xy.wrapping_sub(mbw as usize);
            top_avail = slice_of(self, top_xy) == cur_slice;
            if cur_x != 0 {
                lt_xy = top_xy.wrapping_sub(1);
                lt_avail = slice_of(self, lt_xy) == cur_slice;
            }
            if cur_x != mbw - 1 {
                rt_xy = top_xy.wrapping_add(1);
                rt_avail = slice_of(self, rt_xy) == cur_slice;
            }
        }
        let ty = |s: &Self, i: usize| s.pic_mb.get(base + i).map(|p| p.mb_type).unwrap_or(0);
        let left_type = if cur_x != 0 && left_avail { ty(self, left_xy) } else { 0 };
        let top_type = if cur_y != 0 && top_avail { ty(self, top_xy) } else { 0 };
        let lt_type = if cur_x != 0 && cur_y != 0 && lt_avail { ty(self, lt_xy) } else { 0 };
        let rt_type = if cur_x != mbw - 1 && cur_y != 0 && rt_avail { ty(self, rt_xy) } else { 0 };
        let mut mvp = [[0i16; 2]; 2];
        let mut refs = [0i8; 2];
        for list in 0..LIST_A {
            let get = |s: &Self, avail: bool, t: u32, i: usize, blk: usize| -> ([i16; 2], i8) {
                if avail && is_inter(t) {
                    let p = s.pic_mb.get(base + i).copied().unwrap_or_default();
                    (p.mv[list][blk], p.ref_idx[list][blk])
                } else {
                    ([0, 0], if !avail { REF_NOT_AVAIL } else { REF_NOT_IN_LIST })
                }
            };
            let (mv_a, left_ref) = get(self, left_avail, left_type, left_xy, 3);
            let (mv_b, top_ref) = get(self, top_avail, top_type, top_xy, 12);
            let (mut mv_c, rt_ref) = get(self, rt_avail, rt_type, rt_xy, 12);
            let (mv_d, lt_ref) = get(self, lt_avail, lt_type, lt_xy, 15);
            let mut diag_ref = rt_ref;
            if REF_NOT_AVAIL == diag_ref {
                diag_ref = lt_ref;
                mv_c = mv_d;
            }
            let ref_temp = min_positive(top_ref, diag_ref);
            let r = min_positive(left_ref, ref_temp);
            if r >= 0 {
                let match_count = u32::from(left_ref == r) + u32::from(top_ref == r) + u32::from(diag_ref == r);
                if match_count == 1 {
                    mvp[list] = if left_ref == r {
                        mv_a
                    } else if top_ref == r {
                        mv_b
                    } else {
                        mv_c
                    };
                } else {
                    mvp[list] = [median(i32::from(mv_a[0]), i32::from(mv_b[0]), i32::from(mv_c[0])) as i16, median(i32::from(mv_a[1]), i32::from(mv_b[1]), i32::from(mv_c[1])) as i16];
                }
                refs[list] = r;
            } else {
                mvp[list] = [0, 0];
                refs[list] = REF_NOT_IN_LIST;
            }
        }
        if refs[LIST_0] <= REF_NOT_IN_LIST && refs[LIST_1] <= REF_NOT_IN_LIST {
            refs[LIST_0] = 0;
            refs[LIST_1] = 0;
        } else if refs[LIST_1] < 0 {
            mb_type &= !MB_TYPE_L1;
            sub &= !MB_TYPE_L1;
        } else if refs[LIST_0] < 0 {
            mb_type &= !MB_TYPE_L0;
            sub &= !MB_TYPE_L0;
        }
        pm.mb_type = mb_type;
        let is_long_ref = match self.ref_pic.ref_list[LIST_1][0] {
            Some(p) => self.pics[usize::from(p)].is_long_ref,
            None => false,
        };
        if mb_type & MB_TYPE_16X16 != 0 {
            if mvp[LIST_0] != [0, 0] || mvp[LIST_1] != [0, 0] {
                let d = &self.dq;
                let small = |mv: [i16; 2]| ((i32::from(mv[0]) + 1) as u32) <= 2 && ((i32::from(mv[1]) + 1) as u32) <= 2;
                if d.coloc_intra[0] == 0 && !is_long_ref && ((d.coloc_ref_index[LIST_0][0] == 0 && small(d.coloc_mv[LIST_0][0])) || (d.coloc_ref_index[LIST_0][0] < 0 && d.coloc_ref_index[LIST_1][0] == 0 && small(d.coloc_mv[LIST_1][0]))) {
                    if 0 >= refs[0] {
                        mvp[LIST_0] = [0, 0];
                    }
                    if 0 >= refs[1] {
                        mvp[LIST_1] = [0, 0];
                    }
                }
            }
            update_p16x16_direct(mi);
            for list in 0..LIST_A {
                update_p16x16_motion_info(pm, list, refs[list], mvp[list]);
                update_p16x16_mvd(mi, [0, 0], list);
            }
        } else if skip_or_direct {
            for i in 0..4 {
                let idx8 = i << 2;
                mi.sub_mb_type[i] = sub;
                update_8x8_ref_idx(pm, idx8, LIST_0, refs[LIST_0]);
                update_8x8_ref_idx(pm, idx8, LIST_1, refs[LIST_1]);
                update_p8x8_direct(mi, idx8);
                let mut count = basis::INTER_B_SUB_MB_TYPE_INFO[0].part_count as usize;
                let mut w = basis::INTER_B_SUB_MB_TYPE_INFO[0].part_width as usize;
                if sub & SUB_MB_TYPE_4X4 != 0 {
                    count = 4;
                    w = 1;
                }
                fill_spatial_direct_8x8_mv(&self.dq, pm, mi, None, idx8, count, w, sub, is_long_ref, &mvp, &refs);
            }
        }
        out.mv = mvp;
        out.refs = refs;
        out.sub = sub;
        Ok(())
    }

    /// `PredBDirectTemporal` (mv_pred.cpp:613)
    fn dm_pred_temporal(&mut self, _base: usize, xy: usize, pm: &mut PicMb, mi: &mut MbInfo, out: &mut DirectOut) -> R<()> {
        let skip_or_direct = is_skip(pm.mb_type) || is_direct(pm.mb_type);
        let (mb_type, sub) = self.dm_get_colocated_mb(xy, pm.mb_type)?;
        pm.mb_type = mb_type;
        let ref0_count = self.dq.sh.ref_count[LIST_0].min(i32::from(self.ref_pic.ref_count[LIST_0]));
        let mut mvp = [[0i16; 2]; 2];
        let mut refs = [0i8; 2];
        let scale = |s: &Self, r: i8, comp: i16| -> i16 {
            let sc = i32::from(s.dq.slice.mv_scale[LIST_0].get(r.max(0) as usize).copied().unwrap_or(0));
            ((sc * i32::from(comp) + 128) >> 8) as i16
        };
        if mb_type & MB_TYPE_16X16 != 0 {
            refs[LIST_0] = 0;
            refs[LIST_1] = 0;
            update_p16x16_direct(mi);
            update_p16x16_ref_idx(pm, LIST_1, refs[LIST_1]);
            mvp = [[0, 0], [0, 0]];
            if self.dq.coloc_intra[0] != 0 {
                update_p16x16_motion_only(pm, LIST_0, mvp[LIST_0]);
                update_p16x16_motion_only(pm, LIST_1, mvp[LIST_1]);
                update_p16x16_ref_idx(pm, LIST_0, refs[LIST_0]);
            } else {
                refs[LIST_0] = 0;
                let mut mv = self.dq.coloc_mv[LIST_0][0];
                let coloc_ref_l0 = self.dq.coloc_ref_index[LIST_0][0];
                if coloc_ref_l0 >= 0 {
                    refs[LIST_0] = self.dm_map_col_to_list0(coloc_ref_l0, ref0_count);
                } else {
                    mv = self.dq.coloc_mv[LIST_1][0];
                }
                update_p16x16_ref_idx(pm, LIST_0, refs[LIST_0]);
                mvp[LIST_0][0] = scale(self, refs[LIST_0], mv[0]);
                mvp[LIST_0][1] = scale(self, refs[LIST_0], mv[1]);
                update_p16x16_motion_only(pm, LIST_0, mvp[LIST_0]);
                mvp[LIST_1][0] = mvp[LIST_0][0].wrapping_sub(mv[0]);
                mvp[LIST_1][1] = mvp[LIST_0][1].wrapping_sub(mv[1]);
                update_p16x16_motion_only(pm, LIST_1, mvp[LIST_1]);
            }
            update_p16x16_mvd(mi, [0, 0], LIST_0);
            update_p16x16_mvd(mi, [0, 0], LIST_1);
        } else if skip_or_direct {
            for i in 0..4 {
                let idx8 = i << 2;
                let s4 = tables::SCAN4[idx8] as usize;
                mi.sub_mb_type[i] = sub;
                let mut mv_coloc = self.dq.coloc_mv[LIST_0];
                refs[LIST_1] = 0;
                update_8x8_ref_idx(pm, idx8, LIST_1, refs[LIST_1]);
                if self.dq.coloc_intra[s4] != 0 {
                    refs[LIST_0] = 0;
                    update_8x8_ref_idx(pm, idx8, LIST_0, refs[LIST_0]);
                    mvp = [[0, 0], [0, 0]];
                } else {
                    refs[LIST_0] = 0;
                    let coloc_ref_l0 = self.dq.coloc_ref_index[LIST_0][s4];
                    if coloc_ref_l0 >= 0 {
                        refs[LIST_0] = self.dm_map_col_to_list0(coloc_ref_l0, ref0_count);
                    } else {
                        mv_coloc = self.dq.coloc_mv[LIST_1];
                    }
                    update_8x8_ref_idx(pm, idx8, LIST_0, refs[LIST_0]);
                }
                update_p8x8_direct(mi, idx8);
                let mut count = basis::INTER_B_SUB_MB_TYPE_INFO[0].part_count as usize;
                let mut w = basis::INTER_B_SUB_MB_TYPE_INFO[0].part_width as usize;
                if sub & SUB_MB_TYPE_4X4 != 0 {
                    count = 4;
                    w = 1;
                }
                fill_temporal_direct_8x8_mv(&self.dq, pm, mi, None, idx8, count, w, sub, &refs, &mv_coloc);
            }
        }
        out.mv = mvp;
        out.refs = refs;
        out.sub = sub;
        Ok(())
    }
}


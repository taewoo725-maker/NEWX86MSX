// made in Kim.T.W. 수정일 : 2026-12-20
//! 송신 세기 제어 (2.4 GHz 1~13 채널·20 MHz 만, RF 경로 하나). 리눅스 `rtw8851b_set_txpwr` 의 순서를 따른다:
//! `rtw89_phy_set_txpwr_byrate` → `_offset` → `rtw8851b_set_tx_shape`(CCK 쪽 DFIR 8칸 + R_DCFO_OPT 칸) → `_limit` → `_limit_ru`, 그리고 `rtw8851b_set_txpwr_ctrl`(`set_txpwr_ref`, 기준값).
//! 8851B 는 RFE 종류가 2 이면 `_type2` 표(by-rate·limit·limit_ru)를 쓴다 (`rtw89_core_setup_rfe_parms`). 이 블록은 두 벌 다 가지고 efuse 의 `rfe_type` 로 고른다.
//! 원본: 리눅스 rtw89 `phy.c`·`rtw8851b.c`·`rtw8851b_table.c`, Copyright(c) 2022-2023 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).
//! 표와 칸 위치는 `tools/gen_txpwr.py` 가 원본에서 뽑은 `txpwr_data.rs` 에 있다. 순서·식만 새로 써서 옮겼다.
//!
//! **이 블록의 안전 원칙 (규제 위반보다 약한 신호가 낫다):**
//! 1. 원본 표 값(한국 도메인 KCC, 표에 없으면 세계 공통 WW)을 그대로 쓰되, **모든 by-rate·limit·limit_ru 값 위에 상한(`TxPlan::cap_mac`)을 씌운다.**
//!    상한은 보통 10 dBm, efuse 를 믿을 수 없으면 6 dBm. 어떤 경우에도 12 dBm(`CAP_HARD_MAC`)을 넘지 못한다.
//! 2. 이 블록은 TSSI(송신 세기 되먹임)를 켜지 않는다. 그래서 레지스터 값이 실제 전파 세기(dBm)와 얼마나 같은지는 **전력계로만** 알 수 있다.
//!    상한을 낮게 잡은 것은 그 오차(수 dB)를 감안한 것이다. 원본이 쓰는 최대(약 19~20 dBm)를 그대로 쓰지 않는다.
//! 3. 하는 것: 위 표 쓰기와 되읽어 확인(다르면 다음 걸음에 한 번 더 쓰고 `bad` 로 센다 — 접속은 막지 않는다).
//!    **안 하는 것**: TSSI·DPK, efuse 의 TSSI 보정값(`TxEfuse` 에 읽어 두기만 함, 쓰지 않음), 5 GHz·6 GHz·40 MHz 이상, 안테나 이득·SAR·6 GHz TPE(0 으로 가정),
//!    UL-TB 오프셋·`init_txpwr_unit`(상향 OFDMA 용), 펌웨어 요소로 오는 표(리눅스는 펌웨어에 표가 있으면 그것을 쓴다 — 이 블록은 컴파일된 기본 표만 쓴다).

use crate::efuse::EfuseInfo;
use crate::io::{Bus, RegIo};
use crate::phy::PhyIo;
use crate::regs::*;
use crate::txpwr_data::*;

/// 상한 (dBm). 보통 판은 10, 못 믿을 때는 6.
pub const CAP_NORMAL_DBM: i32 = 10;
pub const CAP_SAFE_DBM: i32 = 6;
/// 어떤 계획도 넘을 수 없는 하드 천장: 12 dBm (MAC 단위 = 1/2 dB)
pub const CAP_HARD_MAC: i8 = 24;
/// `rtw89_8851b_rfe_parms_conf` 의 `.rfe_type = 2` (이 값일 때만 `_type2` 표)
pub const RFE_TYPE_2: u8 = 2;
/// 시험 전용: 상한 없음 (원본 그대로의 값을 얻을 때)
pub const CAP_NONE: i8 = i8::MAX;

/// MAC 단위(1/2 dB)로 바꾼 dBm
const fn dbm_to_mac(dbm: i32) -> i8 {
    let v = dbm * MAC_UNITS_PER_DB;
    if v > CAP_HARD_MAC as i32 {
        CAP_HARD_MAC
    } else if v < 0 {
        0
    } else {
        v as i8
    }
}

/// 상한 수준
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// efuse 의 송신 세기 칸이 있고 전력 보정 표지가 맞다
    Normal,
    /// 못 믿는다 (칸이 비었거나 읽지 못함) — 더 낮게
    Safe,
}

/// efuse 에서 읽은 송신 세기 관련 칸 (원본 `struct rtw8851b_efuse` 칸. **읽어 두기만** 하고 이 블록은 TSSI 를 켜지 않아 쓰지 않는다. 믿을 수 있는지만 본다)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TxEfuse {
    /// 논리 지도를 만드는 데 성공했는가
    pub parsed: bool,
    pub therm: [u8; 1],
    pub bb_swing_2g: u8,
    /// 경로 A 의 CCK 6칸·BW40 1TX 5칸 전력 인덱스, 차이 3바이트
    pub cck_idx: [u8; 6],
    pub bw40_idx: [u8; 5],
    pub diff: [u8; 3],
    /// 경로 A 의 TSSI 보정 (CCK 6칸·MCS 2.4G 5칸)
    pub tssi_cck: [[u8; EF_TSSI_CCK_N]; 1],
    pub tssi_mcs2g: [[u8; EF_TSSI_MCS2G_N]; 1],
}

impl TxEfuse {
    /// 논리 지도에서 칸을 뽑는다 (지도가 짧아도 패닉 없이 0xFF = 빈칸으로)
    pub fn parse(log: &[u8]) -> Self {
        let at = |i: usize| log.get(i).copied().unwrap_or(0xFF);
        let mut t = TxEfuse { parsed: true, ..TxEfuse::default() };
        for p in 0..1 {
            t.therm[p] = at(EF_THERM[p]);
            for (i, v) in t.tssi_cck[p].iter_mut().enumerate() {
                *v = at(EF_TSSI_CCK[p] + i);
            }
            for (i, v) in t.tssi_mcs2g[p].iter_mut().enumerate() {
                *v = at(EF_TSSI_MCS2G[p] + i);
            }
        }
        t.bb_swing_2g = at(EF_TX_BB_SWING_2G);
        for (i, v) in t.cck_idx.iter_mut().enumerate() {
            *v = at(EF_A_CCK_PWR_IDX + i);
        }
        for (i, v) in t.bw40_idx.iter_mut().enumerate() {
            *v = at(EF_A_BW40_1TX_PWR_IDX + i);
        }
        for (i, v) in t.diff.iter_mut().enumerate() {
            *v = at(EF_A_PWR_DIFF + i);
        }
        t
    }

    /// **이 블록이 정한 기준 (원본에는 없음)**: 전력 인덱스 11칸에 빈칸(0xFF)이 하나도 없고, 전부 0 도 아니면 "공장에서 써 넣은 것 같다".
    /// 값의 범위가 맞는지는 알 수 없으므로(원본에 범위 정의가 없다) 올바르다는 증거는 아니다 — 못 믿는 쪽만 가려낸다.
    pub fn plausible(&self) -> bool {
        if !self.parsed {
            return false;
        }
        let idx = self.cck_idx.iter().chain(self.bw40_idx.iter());
        let mut any_nonzero = false;
        for &v in idx {
            if v == 0xFF {
                return false;
            }
            any_nonzero |= v != 0;
        }
        any_nonzero
    }
}

/// 송신 세기 계획: 상한 하나. 기본(`SAFE`)이 가장 낮다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TxPlan {
    pub level: Level,
    /// MAC 단위(1/2 dB) 상한. 항상 0..=`CAP_HARD_MAC`.
    pub cap_mac: i8,
    /// 원본 표 고르기: 0 = 기본, 1 = `_type2` (efuse `rfe_type == 2`)
    pub tbl: u8,
}

impl TxPlan {
    pub const SAFE: TxPlan = TxPlan { level: Level::Safe, cap_mac: dbm_to_mac(CAP_SAFE_DBM), tbl: 0 };
    pub const NORMAL: TxPlan = TxPlan { level: Level::Normal, cap_mac: dbm_to_mac(CAP_NORMAL_DBM), tbl: 0 };

    /// efuse 를 읽은 결과로 계획을 고른다. 확신이 없으면 `SAFE`.
    pub fn from_efuse(info: &EfuseInfo) -> Self {
        let tbl = u8::from(info.rfe_type == RFE_TYPE_2);
        if info.power_k_valid && info.tx.plausible() {
            TxPlan { tbl, ..Self::NORMAL }
        } else {
            TxPlan { tbl, ..Self::SAFE }
        }
    }

    /// 시험용: 상한을 직접 (하드 천장은 넘지 못함)
    pub fn with_cap(level: Level, cap_mac: i8) -> Self {
        TxPlan { level, cap_mac: cap_mac.clamp(0, CAP_HARD_MAC), tbl: 0 }
    }
}

// ---------------------------------------------------------------- 값 만들기 (순수 함수 — 레지스터를 만지지 않는다)
/// 원본 RF 단위(1/4 dB) → MAC 단위(1/2 dB), 상한 적용
fn fin(rf: i8, cap: i8) -> u8 {
    ((rf >> RF_TO_MAC_SHIFT).min(cap)) as u8
}

fn fin_lmt(rf: i8, cap: i8) -> u8 {
    ((rf >> RF_TO_MAC_SHIFT).min(SAR_MAC_MAX).min(cap)) as u8
}

fn le32(b: &[u8]) -> u32 {
    b.iter().enumerate().fold(0u32, |a, (i, &v)| a | u32::from(v) << (8 * i))
}

/// by-rate 7칸 (`R_AX_PWR_BY_RATE` 부터): 경로 A 하나 = CCK 4·OFDM 8·MCS 12·HEDCM 4 (원본 `rtw89_phy_set_txpwr_byrate_ax` 의 순서, `max_nss_num = rf_path_num = 1`). `tbl` 은 표 고르기.
pub fn byrate_words(tbl: u8, cap: i8) -> [u32; 7] {
    let t = usize::from(tbl & 1);
    let mut v = [0u8; 28];
    let mut n = 0;
    let mut put = |s: &[i8]| {
        for &x in s {
            v[n] = fin(x, cap);
            n += 1;
        }
    };
    put(&BYR_CCK[t]);
    put(&BYR_OFDM[t]);
    put(&BYR_MCS[t]);
    put(&BYR_HEDCM[t]);
    let mut out = [0u32; 7];
    for (i, w) in out.iter_mut().enumerate() {
        *w = le32(&v[i * 4..i * 4 + 4]);
    }
    out
}

/// `R_AX_PWR_RATE_OFST_CTRL` 의 아래 20비트 (다섯 개의 4비트). 원본 표의 오프셋은 모두 0 이다 (시험이 확인) — 값이 0 이 아니면 전력이 올라갈 수 있어 상한이 못 막으므로 0 으로 쓴다.
pub fn offset_word(tbl: u8) -> u32 {
    offset_word_of(&BYR_OFFSET[usize::from(tbl & 1)])
}

/// `offset_word` 의 계산 (시험이 경계 값을 직접 넣어 본다)
pub fn offset_word_of(v: &[i8; 5]) -> u32 {
    let mut w = 0u32;
    for (i, &x) in v.iter().enumerate() {
        // 4비트 부호 칸: 표현 범위 -8..=0 안으로 (−9 이하가 돌아서 양수가 되지 않게)
        let m = (x >> RF_TO_MAC_SHIFT).clamp(-8, 0);
        w |= ((m as u32) & 0xF) << (4 * i);
    }
    w
}

fn lmt_row(t: usize, bw: usize, rs: usize, bf: usize, kcc: usize) -> &'static [i8; 13] {
    &LMT_2G[((((t * 2 + bw) * 3 + rs) * 2 + bf) * 2) + kcc]
}

/// 도메인 값(KCC)이 0 이면 세계 공통(WW) 값 — 원본 `rtw89_phy_read_txpwr_limit`
fn lmt_pick(t: usize, bw: usize, rs: usize, bf: usize, c: usize) -> i8 {
    let k = lmt_row(t, bw, rs, bf, 1)[c];
    if k != 0 {
        k
    } else {
        lmt_row(t, bw, rs, bf, 0)[c]
    }
}

/// limit 10칸 (`R_AX_PWR_LMT` 부터, 경로 하나 = 40바이트). 채널은 1~13, 밖이면 `None`
pub fn limit_words(tbl: u8, ch: u8, cap: i8) -> Option<[u32; 10]> {
    let c = usize::from(ch.checked_sub(1)?);
    if c >= 13 {
        return None;
    }
    let t = usize::from(tbl & 1);
    let mut out = [0u32; 10];
    let mut page = [0u8; LMT_PAGE];
    for bf in 0..2 {
        page[OFF_CCK_20M + bf] = fin_lmt(lmt_pick(t, 0, 0, bf, c), cap);
        page[OFF_CCK_40M + bf] = fin_lmt(lmt_pick(t, 1, 0, bf, c), cap);
        page[OFF_OFDM + bf] = fin_lmt(lmt_pick(t, 0, 1, bf, c), cap);
        page[OFF_MCS_20M0 + bf] = fin_lmt(lmt_pick(t, 0, 2, bf, c), cap);
    }
    for (j, w) in out.iter_mut().enumerate() {
        *w = le32(&page[j * 4..j * 4 + 4]);
    }
    Some(out)
}

fn ru_pick(t: usize, ru: usize, c: usize) -> i8 {
    let k = LMT_RU_2G[(t * 3 + ru) * 2 + 1][c];
    if k != 0 {
        k
    } else {
        LMT_RU_2G[(t * 3 + ru) * 2][c]
    }
}

/// limit_ru 6칸 (`R_AX_PWR_RU_LMT` 부터, 경로 하나 = 24바이트)
pub fn limit_ru_words(tbl: u8, ch: u8, cap: i8) -> Option<[u32; 6]> {
    let c = usize::from(ch.checked_sub(1)?);
    if c >= 13 {
        return None;
    }
    let t = usize::from(tbl & 1);
    let mut out = [0u32; 6];
    let mut page = [0u8; LMT_RU_PAGE];
    page[OFF_RU26] = fin_lmt(ru_pick(t, 0, c), cap);
    page[OFF_RU52] = fin_lmt(ru_pick(t, 1, c), cap);
    page[OFF_RU106] = fin_lmt(ru_pick(t, 2, c), cap);
    for (j, w) in out.iter_mut().enumerate() {
        *w = le32(&page[j * 4..j * 4 + 4]);
    }
    Some(out)
}

/// `rtw8851b_bb_set_tx_shape_dfir` 의 8 칸 (한국 도메인은 CCK 모양 0 = flat). 2.4G 채널 1~13 만이라 `sharp_14` 는 쓰지 않는다.
pub fn dfir_words() -> [u32; 8] {
    if TXSHAPE_CCK_KCC == 0 {
        DFIR_FLAT
    } else {
        DFIR_SHARP
    }
}

// ---------------------------------------------------------------- 쓰기
/// 걸음 하나로 하는 송신 세기 쓰기 (레지스터 약 50번 + 되읽기). 채널이 1~13 밖이면 아무것도 쓰지 않고 `None`.
/// 돌려주는 값 = 되읽어 달랐던 칸 수 (0 이면 모두 맞음). 다시 쓰기는 부르는 쪽(`ChanCtl`)이 다음 걸음에 한 번 한다.
pub fn apply<B: Bus>(b: &mut B, ch: u8, plan: &TxPlan) -> Option<u16> {
    let cap = plan.cap_mac.clamp(0, CAP_HARD_MAC);
    let tbl = plan.tbl & 1;
    let byr = byrate_words(tbl, cap);
    let off = offset_word(tbl);
    let lmt = limit_words(tbl, ch, cap)?;
    let ru = limit_ru_words(tbl, ch, cap)?;
    let dfir = dfir_words();
    // 1~2. by-rate, 오프셋
    for (i, &w) in byr.iter().enumerate() {
        b.w32(R_AX_PWR_BY_RATE + 4 * i as u32, w);
    }
    b.mask32(R_AX_PWR_RATE_OFST_CTRL, 0xF_FFFF, off);
    // 3. tx shape: 2.4G 는 CCK 모양으로 DFIR 8칸 전체, 그리고 OFDM 모양을 R_DCFO_OPT 칸에
    for (i, &w) in dfir.iter().enumerate() {
        b.pw32(R_TXFIR0 + 4 * i as u32, w);
    }
    b.pw32_mask(R_DCFO_OPT, B_TXSHAPE_TRIANGULAR_CFG, TXSHAPE_OFDM_KCC);
    // 4~5. limit, limit_ru
    for (i, &w) in lmt.iter().enumerate() {
        b.w32(R_AX_PWR_LMT + 4 * i as u32, w);
    }
    for (i, &w) in ru.iter().enumerate() {
        b.w32(R_AX_PWR_RU_LMT + 4 * i as u32, w);
    }
    // 6. 기준값 (`rtw8851b_set_txpwr_ref`): MAC 의 PWR_REF 를 0, BB 의 OFDM(0x4)·CCK(0x8) 칸을 경로 A 에
    b.mask32(R_AX_PWR_RATE_CTRL, B_AX_PWR_REF, 0);
    let rmask = B_DPD_TSSI_CW | B_DPD_PWR_CW | B_DPD_REF;
    for ofs in [REF_OFST_OFDM, REF_OFST_CCK] {
        for a in REF_ADDR {
            b.pw32_mask(a + ofs, rmask, REF_VALUE);
        }
    }
    // 되읽기: 칩이 쓰기를 받았는지. 다시 쓰는 일은 이 걸음 안에서 하지 않는다(한 걸음 쓰기 70번 이하 약속) — 부르는 쪽이 다음 걸음에 한 번 더 부른다.
    let mut bad = 0u16;
    for (i, &w) in byr.iter().enumerate() {
        bad += u16::from(b.r32(R_AX_PWR_BY_RATE + 4 * i as u32) != w);
    }
    for (i, &w) in lmt.iter().enumerate() {
        bad += u16::from(b.r32(R_AX_PWR_LMT + 4 * i as u32) != w);
    }
    for (i, &w) in ru.iter().enumerate() {
        bad += u16::from(b.r32(R_AX_PWR_RU_LMT + 4 * i as u32) != w);
    }
    for (i, &w) in dfir.iter().enumerate() {
        bad += u16::from(b.pr32(R_TXFIR0 + 4 * i as u32) != w);
    }
    bad += u16::from(b.get32(R_AX_PWR_RATE_OFST_CTRL, 0xF_FFFF) != off);
    for ofs in [REF_OFST_OFDM, REF_OFST_CCK] {
        for a in REF_ADDR {
            bad += u16::from(b.pr32_mask(a + ofs, rmask) != REF_VALUE);
        }
    }
    Some(bad)
}

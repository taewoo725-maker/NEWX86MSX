// made in Kim.T.W. 수정일 : 2026-12-20
//! 송신 세기 제어 (2.4 GHz 1~13 채널·20 MHz 만). 리눅스 `__rtw8852bx_set_txpwr` 의 순서를 따른다:
//! `rtw89_phy_set_txpwr_byrate` → `_offset` → `rtw8852bx_set_tx_shape`(R_DCFO_OPT 칸) → `_limit` → `_limit_ru` → `rtw8852bx_set_txpwr_diff`(기준값, 안테나·SAR 차이 0).
//! 원본: 리눅스 rtw89 `phy.c`·`fw.c`·`rtw8852b_common.c`, Copyright(c) 2019-2024 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).
//! **값 표는 펌웨어 요소**(id 9 by-rate, 10 limit 2.4G, 13 limit_ru 2.4G, 16 tx_shape; 이 칩 RFE 는 efuse 에서)에서 읽는다 ([`TxTables::from_elm`]). 단위·칸 위치는 `tools/gen_txpwr.py` 가 뽑은 `txpwr_data.rs`. 순서·식만 새로 써서 옮겼다.
//!
//! **이 블록의 안전 원칙 (규제 위반보다 약한 신호가 낫다):**
//! 1. 원본 표 값(한국 도메인 KCC, 표에 없으면 세계 공통 WW)을 그대로 쓰되, **모든 by-rate·limit·limit_ru 값 위에 상한(`TxPlan::cap_mac`)을 씌운다.**
//!    상한은 보통 10 dBm, efuse 를 믿을 수 없으면 6 dBm. 어떤 경우에도 12 dBm(`CAP_HARD_MAC`)을 넘지 못한다.
//! 2. 이 블록은 TSSI(송신 세기 되먹임)를 켜지 않는다. 그래서 레지스터 값이 실제 전파 세기(dBm)와 얼마나 같은지는 **전력계로만** 알 수 있다.
//!    상한을 낮게 잡은 것은 그 오차(수 dB)를 감안한 것이다. 원본이 쓰는 최대(약 19~20 dBm)를 그대로 쓰지 않는다.
//! 3. 하는 것: 위 표 쓰기와 되읽어 확인(다르면 다음 걸음에 한 번 더 쓰고 `bad` 로 센다 — 접속은 막지 않는다).
//!    **안 하는 것**: TSSI·DPK, efuse 의 TSSI 보정값(`TxEfuse` 에 읽어 두기만 함, 쓰지 않음), 5 GHz·6 GHz·40 MHz 이상, 안테나 이득·SAR·6 GHz TPE(0 으로 가정),
//!    UL-TB 오프셋·`init_txpwr_unit`(상향 OFDMA 용), 안테나 이득용 표(요소 id 21~, `da_lmt`; 이 블록은 안 읽음 = 안테나 이득 0 으로 가정), 5 GHz·6 GHz 표.
//! 4. 표가 없거나 읽지 못하면(`TxTables::ok == false`) **아무것도 쓰지 않는다**(로그만). 이때 칩의 송신 세기는 펌웨어·칩 기본값이라 이 블록이 상한을 보장하지 못한다 — 로그로 드러낸다.

use crate::efuse::EfuseInfo;
use crate::io::{Bus, RegIo};
use crate::phy::PhyIo;
use crate::regs::*;
use crate::txpwr_data::*;
use crate::elm::{self, Elements};

/// 상한 (dBm). 보통 판은 10, 못 믿을 때는 6.
pub const CAP_NORMAL_DBM: i32 = 10;
pub const CAP_SAFE_DBM: i32 = 6;
/// 어떤 계획도 넘을 수 없는 하드 천장: 12 dBm (MAC 단위 = 1/2 dB)
pub const CAP_HARD_MAC: i8 = 24;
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

/// efuse 에서 읽은 송신 세기 관련 칸 (원본 `struct rtw8852bx_efuse` 칸. **읽어 두기만** 하고 이 블록은 TSSI 를 켜지 않아 쓰지 않는다. 믿을 수 있는지만 본다)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TxEfuse {
    /// 논리 지도를 만드는 데 성공했는가
    pub parsed: bool,
    pub therm: [u8; 2],
    pub bb_swing_2g: u8,
    /// 경로 A 의 CCK 6칸·BW40 1TX 5칸 전력 인덱스, 차이 3바이트
    pub cck_idx: [u8; 6],
    pub bw40_idx: [u8; 5],
    pub diff: [u8; 3],
    /// 경로 A·B 의 TSSI 보정 (CCK 6칸·MCS 2.4G 5칸)
    pub tssi_cck: [[u8; EF_TSSI_CCK_N]; 2],
    pub tssi_mcs2g: [[u8; EF_TSSI_MCS2G_N]; 2],
}

impl TxEfuse {
    /// 논리 지도에서 칸을 뽑는다 (지도가 짧아도 패닉 없이 0xFF = 빈칸으로)
    pub fn parse(log: &[u8]) -> Self {
        let at = |i: usize| log.get(i).copied().unwrap_or(0xFF);
        let mut t = TxEfuse { parsed: true, ..TxEfuse::default() };
        for p in 0..2 {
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
}

impl TxPlan {
    pub const SAFE: TxPlan = TxPlan { level: Level::Safe, cap_mac: dbm_to_mac(CAP_SAFE_DBM) };
    pub const NORMAL: TxPlan = TxPlan { level: Level::Normal, cap_mac: dbm_to_mac(CAP_NORMAL_DBM) };

    /// efuse 를 읽은 결과로 계획을 고른다. 확신이 없으면 `SAFE`.
    pub fn from_efuse(info: &EfuseInfo) -> Self {
        if info.power_k_valid && info.tx.plausible() {
            Self::NORMAL
        } else {
            Self::SAFE
        }
    }

    /// 시험용: 상한을 직접 (하드 천장은 넘지 못함)
    pub fn with_cap(level: Level, cap_mac: i8) -> Self {
        TxPlan { level, cap_mac: cap_mac.clamp(0, CAP_HARD_MAC) }
    }
}

// ---------------------------------------------------------------- 값 표 (펌웨어 요소에서)
const LMT_ROWS: usize = 48; // [bw 2][ntx 2][rs 3][bf 2][도메인 2 = WW·KCC]
const RU_ROWS: usize = 12; // [ru 3][ntx 2][도메인 2]
const CH_N: usize = 13;
/// 규제 도메인 번호 (`enum rtw89_regulation_type`): 세계 공통, 한국
const REGD_WW: u8 = 0;
const REGD_KCC: u8 = 6;

/// 한 장치에 쓸 값 표 (원본 RF 단위 = 1/4 dB). `ok == false` 면 쓰지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxTables {
    pub ok: bool,
    pub byr_cck: [i8; 4],
    pub byr_ofdm: [i8; 8],
    pub byr_mcs: [[i8; 12]; 2],
    pub byr_hedcm: [[i8; 4]; 2],
    pub byr_offset: [i8; 5],
    pub lmt: [[i8; CH_N]; LMT_ROWS],
    pub lmt_ru: [[i8; CH_N]; RU_ROWS],
    /// `rtw89_get_tx_shape_idx(2G, OFDM)` (한국 도메인). 요소가 없으면 0
    pub shape_ofdm: u32,
    /// 읽어 들인 칸 수 (by-rate, limit, limit_ru, tx_shape) — 로그·시험용
    pub n: [u32; 4],
}

impl TxTables {
    /// 표 없음 — `apply` 는 아무것도 쓰지 않는다
    pub const NONE: TxTables = TxTables {
        ok: false,
        byr_cck: [0; 4],
        byr_ofdm: [0; 8],
        byr_mcs: [[0; 12]; 2],
        byr_hedcm: [[0; 4]; 2],
        byr_offset: [0; 5],
        lmt: [[0; CH_N]; LMT_ROWS],
        lmt_ru: [[0; CH_N]; RU_ROWS],
        shape_ofdm: 0,
        n: [0; 4],
    };

    /// 요소에서 읽는다 (`rtw89_fw_load_txpwr_byrate`·`_lmt_2ghz`·`_lmt_ru_2ghz`·`rtw89_fw_load_tx_shape_lmt`, 요소 고르기는 [`Elements::txpwr`]).
    /// by-rate·limit·limit_ru 셋이 모두 있어야 `ok`. 범위 밖 칸은 리눅스처럼 건너뛴다(거짓 칸이 표를 망치지 않게).
    pub fn from_elm(e: &Elements<'_>, rfe: u8) -> TxTables {
        let mut t = TxTables::NONE;
        let byr = e.txpwr(elm::ID_TXPWR_BYRATE, rfe);
        let lmt = e.txpwr(elm::ID_TXPWR_LMT_2GHZ, rfe);
        let ru = e.txpwr(elm::ID_TXPWR_LMT_RU_2GHZ, rfe);
        if let Some(c) = byr {
            for raw in c.entries() {
                let Some(f) = elm::ent_fields::<11>(raw) else { continue };
                // band, nss, rs, shf, len, data[4], bw, ofdma
                let (band, nss, rs, shf, len) = (f[0], usize::from(f[1]), f[2], usize::from(f[3]), usize::from(f[4]));
                let (bw, ofdma) = (f[9], f[10]);
                let data = u32::from_le_bytes([f[5], f[6], f[7], f[8]]);
                if band >= 3 || bw >= 5 {
                    continue;
                }
                // 리눅스 검사 (`fw_txpwr_byrate_entry_valid`)
                let valid = match rs {
                    0 => shf + len <= 4,
                    1 => shf + len <= 8,
                    2 => shf + len <= 16 && nss < 4 && ofdma < 2,
                    3 => shf + len <= 4 && nss < 2 && ofdma < 2,
                    4 => shf + len <= 8,
                    _ => false,
                };
                // 이 블록이 쓰는 것: 2.4G(`band` 0)·20MHz(`bw` 0)·OFDMA 아님 (`rtw89_phy_set_txpwr_byrate_ax` 가 `band`=채널의 대역, `bw`=0, ofdma=0 으로 읽음)
                if !valid || band != 0 || bw != 0 || ofdma != 0 {
                    continue;
                }
                t.n[0] += 1;
                for i in 0..len {
                    let v = data.checked_shr(8 * i as u32).unwrap_or(0) as u8 as i8;
                    let ix = shf + i;
                    match rs {
                        0 => t.byr_cck[ix] = v,
                        1 => t.byr_ofdm[ix] = v,
                        2 if nss < 2 && ix < 12 => t.byr_mcs[nss][ix] = v,
                        3 if nss < 2 => t.byr_hedcm[nss][ix] = v,
                        4 if ix < 5 => t.byr_offset[ix] = v,
                        _ => {}
                    }
                }
            }
        }
        if let Some(c) = lmt {
            for raw in c.entries() {
                let Some(f) = elm::ent_fields::<7>(raw) else { continue };
                let (bw, nt, rs, bf, regd, ch) = (usize::from(f[0]), usize::from(f[1]), usize::from(f[2]), usize::from(f[3]), f[4], usize::from(f[5]));
                if bw >= 2 || nt >= 2 || rs >= 3 || bf >= 2 || regd >= 19 || ch >= 14 {
                    continue;
                }
                let kcc = match regd {
                    REGD_WW => 0,
                    REGD_KCC => 1,
                    _ => continue,
                };
                if ch < CH_N {
                    t.lmt[(((bw * 2 + nt) * 3 + rs) * 2 + bf) * 2 + kcc][ch] = f[6] as i8;
                    t.n[1] += 1;
                }
            }
        }
        if let Some(c) = ru {
            for raw in c.entries() {
                let Some(f) = elm::ent_fields::<5>(raw) else { continue };
                let (r, nt, regd, ch) = (usize::from(f[0]), usize::from(f[1]), f[2], usize::from(f[3]));
                if r >= 6 || nt >= 2 || regd >= 19 || ch >= 14 {
                    continue;
                }
                let kcc = match regd {
                    REGD_WW => 0,
                    REGD_KCC => 1,
                    _ => continue,
                };
                if r < 3 && ch < CH_N {
                    t.lmt_ru[(r * 2 + nt) * 2 + kcc][ch] = f[4] as i8;
                    t.n[2] += 1;
                }
            }
        }
        if let Some(c) = e.txpwr(elm::ID_TX_SHAPE_LMT, rfe) {
            for raw in c.entries() {
                let Some(f) = elm::ent_fields::<5>(raw) else { continue };
                // band, tx_shape_rs, regd, v, reg6_pwr — 2.4G(0)·OFDM(1)·한국. 6G 칸(reg6_pwr)은 2.4G 에서 0 이어야 맞다
                if f[0] == 0 && f[1] == 1 && f[2] == REGD_KCC && f[4] == 0 {
                    t.shape_ofdm = u32::from(f[3]);
                    t.n[3] += 1;
                }
            }
        }
        t.ok = byr.is_some() && lmt.is_some() && ru.is_some() && t.n[0] > 0 && t.n[1] > 0 && t.n[2] > 0;
        t
    }

    /// by-rate 11칸 (`R_AX_PWR_BY_RATE` 부터): 경로 0 = CCK 4·OFDM 8·MCS 12·HEDCM 4, 경로 1 = MCS 12·HEDCM 4 (원본 `rtw89_phy_set_txpwr_byrate_ax` 의 순서)
    pub fn byrate_words(&self, cap: i8) -> [u32; 11] {
        let mut v = [0u8; 44];
        let mut n = 0;
        let mut put = |s: &[i8]| {
            for &x in s {
                v[n] = fin(x, cap);
                n += 1;
            }
        };
        put(&self.byr_cck);
        put(&self.byr_ofdm);
        put(&self.byr_mcs[0]);
        put(&self.byr_hedcm[0]);
        put(&self.byr_mcs[1]);
        put(&self.byr_hedcm[1]);
        let mut out = [0u32; 11];
        for (i, w) in out.iter_mut().enumerate() {
            *w = le32(&v[i * 4..i * 4 + 4]);
        }
        out
    }

    /// `R_AX_PWR_RATE_OFST_CTRL` 의 아래 20비트 (다섯 개의 4비트). 오프셋이 0 이 아니면 전력이 올라갈 수 있어 상한이 못 막으므로 **양수 쪽은 쓰지 않는다**(−8..0 으로 자름).
    pub fn offset_word(&self) -> u32 {
        offset_word_of(&self.byr_offset)
    }

    fn lmt_row(&self, bw: usize, ntx: usize, rs: usize, bf: usize, kcc: usize) -> &[i8; CH_N] {
        &self.lmt[(((bw * 2 + ntx) * 3 + rs) * 2 + bf) * 2 + kcc]
    }

    /// 도메인 값(KCC)이 0 이면 세계 공통(WW) 값 — 원본 `rtw89_phy_read_txpwr_limit`
    fn lmt_pick(&self, bw: usize, ntx: usize, rs: usize, bf: usize, c: usize) -> i8 {
        let k = self.lmt_row(bw, ntx, rs, bf, 1)[c];
        if k != 0 {
            k
        } else {
            self.lmt_row(bw, ntx, rs, bf, 0)[c]
        }
    }

    /// limit 20칸 (`R_AX_PWR_LMT` 부터, 경로당 40바이트). 채널은 1~13, 밖이면 `None`
    pub fn limit_words(&self, ch: u8, cap: i8) -> Option<[u32; 20]> {
        let c = usize::from(ch.checked_sub(1)?);
        if c >= CH_N {
            return None;
        }
        let mut out = [0u32; 20];
        for ntx in 0..2 {
            let mut page = [0u8; LMT_PAGE];
            for bf in 0..2 {
                page[OFF_CCK_20M + bf] = fin_lmt(self.lmt_pick(0, ntx, 0, bf, c), cap);
                page[OFF_CCK_40M + bf] = fin_lmt(self.lmt_pick(1, ntx, 0, bf, c), cap);
                page[OFF_OFDM + bf] = fin_lmt(self.lmt_pick(0, ntx, 1, bf, c), cap);
                page[OFF_MCS_20M0 + bf] = fin_lmt(self.lmt_pick(0, ntx, 2, bf, c), cap);
            }
            for j in 0..LMT_PAGE / 4 {
                out[ntx * (LMT_PAGE / 4) + j] = le32(&page[j * 4..j * 4 + 4]);
            }
        }
        Some(out)
    }

    fn ru_pick(&self, ru: usize, ntx: usize, c: usize) -> i8 {
        let k = self.lmt_ru[(ru * 2 + ntx) * 2 + 1][c];
        if k != 0 {
            k
        } else {
            self.lmt_ru[(ru * 2 + ntx) * 2][c]
        }
    }

    /// limit_ru 12칸 (`R_AX_PWR_RU_LMT` 부터, 경로당 24바이트)
    pub fn limit_ru_words(&self, ch: u8, cap: i8) -> Option<[u32; 12]> {
        let c = usize::from(ch.checked_sub(1)?);
        if c >= CH_N {
            return None;
        }
        let mut out = [0u32; 12];
        for ntx in 0..2 {
            let mut page = [0u8; LMT_RU_PAGE];
            page[OFF_RU26] = fin_lmt(self.ru_pick(0, ntx, c), cap);
            page[OFF_RU52] = fin_lmt(self.ru_pick(1, ntx, c), cap);
            page[OFF_RU106] = fin_lmt(self.ru_pick(2, ntx, c), cap);
            for j in 0..LMT_RU_PAGE / 4 {
                out[ntx * (LMT_RU_PAGE / 4) + j] = le32(&page[j * 4..j * 4 + 4]);
            }
        }
        Some(out)
    }
}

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

// ---------------------------------------------------------------- 쓰기
/// 걸음 하나로 하는 송신 세기 쓰기 (레지스터 약 50번 + 되읽기). 채널이 1~13 밖이면 아무것도 쓰지 않고 `None`.
/// 돌려주는 값 = 되읽어 달랐던 칸 수 (0 이면 모두 맞음). 다시 쓰기는 부르는 쪽(`ChanCtl`)이 다음 걸음에 한 번 한다.
pub fn apply<B: Bus>(b: &mut B, ch: u8, plan: &TxPlan, tab: &TxTables) -> Option<u16> {
    if !tab.ok {
        return None;
    }
    let cap = plan.cap_mac.clamp(0, CAP_HARD_MAC);
    let byr = tab.byrate_words(cap);
    let off = tab.offset_word();
    let lmt = tab.limit_words(ch, cap)?;
    let ru = tab.limit_ru_words(ch, cap)?;
    // 1~2. by-rate, 오프셋
    for (i, &w) in byr.iter().enumerate() {
        b.w32(R_AX_PWR_BY_RATE + 4 * i as u32, w);
    }
    b.mask32(R_AX_PWR_RATE_OFST_CTRL, 0xF_FFFF, off);
    // 3. tx shape (OFDM 쪽 칸. CCK 의 DFIR 표는 chan.rs 가 같은 도메인 값으로 이미 씀)
    b.pw32_mask(R_DCFO_OPT, B_TXSHAPE_TRIANGULAR_CFG, tab.shape_ofdm & 3);
    // 4~5. limit, limit_ru
    for (i, &w) in lmt.iter().enumerate() {
        b.w32(R_AX_PWR_LMT + 4 * i as u32, w);
    }
    for (i, &w) in ru.iter().enumerate() {
        b.w32(R_AX_PWR_RU_LMT + 4 * i as u32, w);
    }
    // 6. 기준값 (`rtw8852bx_set_txpwr_ref(0)`): MAC 의 PWR_REF 를 0, BB 의 OFDM(0x4)·CCK(0x8) 칸을 두 경로에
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
    bad += u16::from(b.get32(R_AX_PWR_RATE_OFST_CTRL, 0xF_FFFF) != off);
    for ofs in [REF_OFST_OFDM, REF_OFST_CCK] {
        for a in REF_ADDR {
            bad += u16::from(b.pr32_mask(a + ofs, rmask) != REF_VALUE);
        }
    }
    Some(bad)
}

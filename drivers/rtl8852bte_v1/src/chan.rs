// made in Kim.T.W. 수정일 : 2026-12-20
//! 채널 맞추기 (2단계, **2.4 GHz 1~13 채널·20 MHz 만**). 리눅스 `rtw8852b_set_channel` = `rtw8852bx_set_channel_mac` + `rtw8852bx_set_channel_bb` + `rtw8852b_set_channel_rf`
//! (`rtw8852bx_ctrl_ch`·`ctrl_bw`·`ctrl_cck_en`·`5m_mask`·`bb_reset_all`, RF 쪽 `_ctrl_ch`·`_ctrl_bw`·`_rxbb_bw`·LCK 확인).
//! 원본: 리눅스 rtw89 `rtw8852b.c`·`rtw8852b_common.c`·`rtw8852b_rfk.c`·`phy.c`, Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.
//!
//! 5 GHz·6 GHz·40/80 MHz 는 **만들지 않았다** (마스터님이 "아주 나중으로" 미룸).
//! 하지 않은 것(보고서에 적음): efuse 이득 보정(`efuse_gain.comp_valid`/`offset_valid` 쪽 — 값을 아직 안 읽으므로 "없음" 길), 송신 세기는 `txpwr.rs` 가 채널을 맞춘 뒤(RF 다음, 마무리 앞) 쓴다 — 리눅스 `__rtw89_set_channel` 의 `set_channel` → `set_txpwr` → `set_channel_done` 순서,
//! 전송 멈춤/재개(`stop_sch_tx`: 펌웨어가 살아 있으면 H2C 로 하는데 우리는 보내는 일이 없을 때만 채널을 바꾼다), PPDU 상태 보고 끄고 켜기.

use crate::io::{Bus, RegIo};
use crate::phy::{BbGain, PhyIo, RFREG_MASK};
use crate::regs::*;
use crate::txpwr::TxPlan;

/// 지원하는 채널 번호 (2.4 GHz)
pub const CH_MIN: u8 = 1;
pub const CH_MAX: u8 = 13;

/// `rtw8852bx_sco_barker_threshold` / `rtw8852bx_sco_cck_threshold` (채널 1~14)
pub(crate) const SCO_BARKER: [u32; 14] = [0x1cfea, 0x1d0e1, 0x1d1d7, 0x1d2cd, 0x1d3c3, 0x1d4b9, 0x1d5b0, 0x1d6a6, 0x1d79c, 0x1d892, 0x1d988, 0x1da7f, 0x1db75, 0x1ddc4];
pub(crate) const SCO_CCK: [u32; 14] = [0x27de3, 0x27f35, 0x28088, 0x281da, 0x2832d, 0x2847f, 0x285d2, 0x28724, 0x28877, 0x289c9, 0x28b1c, 0x28c6e, 0x28dc1, 0x290ed];

/// `rtw8852bx_set_gain_error` 의 레지스터 표 (LNA 7칸 + TIA 2칸): (2.4G 경로별, 5G 경로별, 마스크)
pub(crate) const BB_GAIN_LNA: [([u32; 2], u32); 7] = [
    ([0x4678, 0x475C], 0x00ff_0000),
    ([0x4678, 0x475C], 0xff00_0000),
    ([0x467C, 0x4760], 0x0000_00ff),
    ([0x467C, 0x4760], 0x0000_ff00),
    ([0x467C, 0x4760], 0x00ff_0000),
    ([0x467C, 0x4760], 0xff00_0000),
    ([0x4680, 0x4764], 0x0000_00ff),
];
pub(crate) const BB_GAIN_TIA: [([u32; 2], u32); 2] = [([0x4680, 0x4764], 0x00ff_0000), ([0x4680, 0x4764], 0xff00_0000)];

/// `rtw8852bx_sco_mapping` (2.4 GHz 부분)
pub fn sco_mapping_2g(ch: u8) -> u32 {
    match ch {
        1 => 109,
        2..=6 => 108,
        7..=10 => 107,
        11..=14 => 106,
        _ => 0,
    }
}

/// `rtw8852bx_ctrl_sco_cck`
fn ctrl_sco_cck<B: Bus>(b: &mut B, primary: u8) {
    let e = usize::from(primary - 1).min(13);
    b.pw32_mask(R_RXSCOBC, B_RXSCOBC_TH, SCO_BARKER[e]);
    b.pw32_mask(R_RXSCOCCK, B_RXSCOCCK_TH, SCO_CCK[e]);
}

/// `rtw8852bx_set_gain_error` (대역 2.4G, 경로 `path`)
fn set_gain_error<B: Bus>(b: &mut B, g: &BbGain, path: usize) {
    for (i, (regs, mask)) in BB_GAIN_LNA.iter().enumerate() {
        b.pw32_mask(regs[path], *mask, g.lna_gain[0][path][i] as i32 as u32);
    }
    for (i, (regs, mask)) in BB_GAIN_TIA.iter().enumerate() {
        b.pw32_mask(regs[path], *mask, g.tia_gain[0][path][i] as i32 as u32);
    }
}

/// `rtw8852bx_set_rxsc_rpl_comp` (대역 2.4G)
fn set_rxsc_rpl_comp<B: Bus>(b: &mut B, g: &BbGain) {
    let avg = |x: i8, y: i8| ((i32::from(x) + i32::from(y)) >> 1) as u32;
    let f = |v: u32, m: u32| (v << m.trailing_zeros()) & m;
    let o20 = avg(g.rpl_ofst_20[0][0], g.rpl_ofst_20[0][1]);
    let o40a = avg(g.rpl_ofst_40[0][0][0], g.rpl_ofst_40[0][1][0]);
    let o40b = avg(g.rpl_ofst_40[0][0][1], g.rpl_ofst_40[0][1][1]);
    let val = (f(o20, B_P0_RPL1_20_MASK) | f(o40a, B_P0_RPL1_40_MASK) | f(o40b, B_P0_RPL1_41_MASK)) >> B_P0_RPL1_SHIFT;
    b.pw32_mask(R_P0_RPL1, B_P0_RPL1_MASK, val);
    b.pw32_mask(R_P1_RPL1, B_P0_RPL1_MASK, val);
    let a = |i: usize| avg(g.rpl_ofst_80[0][0][i], g.rpl_ofst_80[0][1][i]);
    let v2 = f(avg(g.rpl_ofst_40[0][0][2], g.rpl_ofst_40[0][1][2]), B_P0_RTL2_42_MASK) | f(a(0), B_P0_RTL2_80_MASK) | f(a(1), B_P0_RTL2_81_MASK) | f(a(10), B_P0_RTL2_8A_MASK);
    b.pw32(R_P0_RPL2, v2);
    b.pw32(R_P1_RPL2, v2);
    let v3 = f(a(2), B_P0_RTL3_82_MASK) | f(a(3), B_P0_RTL3_83_MASK) | f(a(4), B_P0_RTL3_84_MASK) | f(a(9), B_P0_RTL3_89_MASK);
    b.pw32(R_P0_RPL3, v3);
    b.pw32(R_P1_RPL3, v3);
}

/// `rtw8852bx_set_channel_mac` (20 MHz, 2.4 GHz)
pub fn set_channel_mac<B: Bus>(b: &mut B) {
    b.clr8(R_AX_WMAC_RFMOD, B_AX_WMAC_RFMOD_MASK as u8);
    b.w32(R_AX_TX_SUB_CARRIER_VALUE, 0);
    b.set8(R_AX_TXRATE_CHK, B_AX_BAND_MODE as u8);
    b.clr8(R_AX_TXRATE_CHK, (B_AX_CHECK_CCK_EN | B_AX_RTS_LIMIT_IN_OFDM6) as u8);
}

/// `rtw8852bx_bb_reset_all` (PHY 0)
pub fn bb_reset_all<B: Bus>(b: &mut B) {
    b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x7);
    b.pw32_mask(R_S1_HW_SI_DIS, B_S1_HW_SI_DIS_W_R_TRIG, 0x7);
    b.delay_us(1);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 0);
    b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x0);
    b.pw32_mask(R_S1_HW_SI_DIS, B_S1_HW_SI_DIS_W_R_TRIG, 0x0);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
}

/// `rtw8852b_bb_reset_en(2G, en)` (채널 바꾸기 앞뒤)
pub fn bb_reset_en<B: Bus>(b: &mut B, en: bool) {
    if en {
        b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x0);
        b.pw32_mask(R_S1_HW_SI_DIS, B_S1_HW_SI_DIS_W_R_TRIG, 0x0);
        b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
        b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0x0);
        b.pw32_mask(R_PD_CTRL, B_PD_HIT_DIS, 0x0);
    } else {
        b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0x1);
        b.pw32_mask(R_PD_CTRL, B_PD_HIT_DIS, 0x1);
        b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x7);
        b.pw32_mask(R_S1_HW_SI_DIS, B_S1_HW_SI_DIS_W_R_TRIG, 0x7);
        b.delay_us(1);
        b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 0);
    }
}

/// `rtw8852bt_tssi_cont_en` 두 경로 + `rtw8852bt_adc_en`. 8852B 와 달리 `TXPW_RSTB.MANON` 은 건드리지 않고 `TSSI_TRK.EN` 만 쓴다.
/// (원본 `rtw8852bt_tssi_cont_en_phyidx` 는 이어서 `rtw8852bt_tssi_scan` 도 부르는데, TSSI 를 아직 안 옮겨서 **하지 않는다**.)
pub fn tssi_adc<B: Bus>(b: &mut B, enable: bool) {
    for trk in [R_P0_TSSI_TRK, R_P1_TSSI_TRK] {
        b.pw32_mask(trk, B_P0_TSSI_TRK_EN, u32::from(!enable));
    }
    b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RST, if enable { 0 } else { 0xf });
}

/// `rtw8852bx_set_channel_bb` (2.4 GHz, 20 MHz): `rtw8852bx_ctrl_ch` + `ctrl_bw` + `ctrl_cck_en` + 채널 번호 + `5m_mask`(끔) + `bb_reset_all`
pub fn set_channel_bb<B: Bus>(b: &mut B, ch: u8, gain: &BbGain, rfe: u8) {
    ctrl_sco_cck(b, ch);
    // ---- ctrl_ch (2.4G)
    b.pw32_mask(R_PATH0_BAND_SEL_V1, B_PATH0_BAND_SEL_MSK_V1, 1);
    b.pw32_mask(R_PATH1_BAND_SEL_V1, B_PATH1_BAND_SEL_MSK_V1, 1);
    b.pw32_mask(R_FC0_BW_V1, B_FC0_BW_INV, sco_mapping_2g(ch));
    if ch == 14 {
        b.pw32_mask(R_TXFIR0, B_TXFIR_C01, 0x3b13ff);
        b.pw32_mask(R_TXFIR2, B_TXFIR_C23, 0x1c42de);
        b.pw32_mask(R_TXFIR4, B_TXFIR_C45, 0xfdb0ad);
        b.pw32_mask(R_TXFIR6, B_TXFIR_C67, 0xf60f6e);
        b.pw32_mask(R_TXFIR8, B_TXFIR_C89, 0xfd8f92);
        b.pw32_mask(R_TXFIRA, B_TXFIR_CAB, 0x2d011);
        b.pw32_mask(R_TXFIRC, B_TXFIR_CCD, 0x1c02c);
        b.pw32_mask(R_TXFIRE, B_TXFIR_CEF, 0xfff00a);
    } else {
        b.pw32_mask(R_TXFIR0, B_TXFIR_C01, 0x3d23ff);
        b.pw32_mask(R_TXFIR2, B_TXFIR_C23, 0x29b354);
        b.pw32_mask(R_TXFIR4, B_TXFIR_C45, 0xfc1c8);
        b.pw32_mask(R_TXFIR6, B_TXFIR_C67, 0xfdb053);
        b.pw32_mask(R_TXFIR8, B_TXFIR_C89, 0xf86f9a);
        b.pw32_mask(R_TXFIRA, B_TXFIR_CAB, 0xfaef92);
        b.pw32_mask(R_TXFIRC, B_TXFIR_CCD, 0xfe5fcc);
        b.pw32_mask(R_TXFIRE, B_TXFIR_CEF, 0xffdff5);
    }
    set_gain_error(b, gain, 0);
    set_gain_error(b, gain, 1);
    // set_gain_offset: efuse 이득 보정 없음(comp_valid = offset_valid = false) → 건너뜀
    set_rxsc_rpl_comp(b, gain);
    // ---- ctrl_bw (20 MHz)
    let rx_path_0 = b.pr32_mask(R_CHBW_MOD_V1, B_ANT_RX_SEG0);
    b.pw32_mask(R_FC0_BW_V1, B_FC0_BW_SET, 0);
    b.pw32_mask(R_CHBW_MOD_V1, B_CHBW_MOD_SBW, 0);
    b.pw32_mask(R_CHBW_MOD_V1, B_CHBW_MOD_PRICH, 0);
    b.pw32_mask(R_P0_RFMODE_ORI_RX, B_P0_RFMODE_ORI_RX_ALL, 0x333);
    b.pw32_mask(R_P1_RFMODE_ORI_RX, B_P1_RFMODE_ORI_RX_ALL, 0x333);
    // 8852BT(`chip_id == RTL8852BT`): 20 MHz 에서 NRBW 켬, 8852B 의 `bw_setting` 대신 `rtw8852bt_adc_cfg(bw, A·B)` (rtw8852b_common.c:919·998)
    b.pw32_mask(R_PATH0_BAND_SEL_V1, B_PATH0_BAND_NRBW_EN_V1, 1);
    b.pw32_mask(R_PATH1_BAND_SEL_V1, B_PATH1_BAND_NRBW_EN_V1, 1);
    crate::rfk::bt_adc_cfg(b, 0, 0, rfe);
    crate::rfk::bt_adc_cfg(b, 0, 1, rfe);
    if rx_path_0 == 0x1 {
        b.pw32_mask(R_P1_RFMODE_ORI_RX, B_P1_RFMODE_ORI_RX_ALL, 0x111);
    } else if rx_path_0 == 0x2 {
        b.pw32_mask(R_P0_RFMODE_ORI_RX, B_P0_RFMODE_ORI_RX_ALL, 0x111);
    }
    // ---- ctrl_cck_en (2.4G)
    b.pw32_mask(R_UPD_CLK_ADC, B_ENABLE_CCK, 1);
    b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0);
    // ---- `rtw8852bt_set_csi_tone_idx`: 2.4 GHz 는 spur 가 없어(`rtw8852bt_spur_freq` = 0) 끄기만 한다
    b.pw32_mask(R_SEG0CSI_EN_V1, B_SEG0CSI_EN, 0);
    // ---- 채널 번호 (`rtw89_encode_chan_idx` 2.4G = 기준 번호 | 채널)
    let idx = (RTW89_CH_BASE_IDX_2G << RTW89_CH_BASE_IDX_MASK.trailing_zeros()) & RTW89_CH_BASE_IDX_MASK | (u32::from(ch) << RTW89_CH_OFFSET_MASK.trailing_zeros()) & RTW89_CH_OFFSET_MASK;
    b.pw32_mask(R_MAC_PIN_SEL, B_CH_IDX_SEG0, idx);
    // ---- 5m_mask (20 MHz 는 끈다)
    b.pw32_mask(R_PATH0_5MDET_V1, B_PATH0_5MDET_EN, 0);
    b.pw32_mask(R_PATH1_5MDET_V1, B_PATH1_5MDET_EN, 0);
    b.pw32_mask(R_ASSIGN_SBD_OPT_V1, B_ASSIGN_SBD_OPT_EN_V1, 0);
    bb_reset_all(b);
}

/// 걸음 하나로 하는 RF 쪽 (`rtw8852b_ctrl_bw_ch`) 의 칸
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RfStep {
    /// `_ch_setting` 네 번 (A dav, B dav, A, B)
    Ch(u8),
    /// `_bw_setting` 네 번
    Bw(u8),
    /// `_rxbb_bw` 두 경로
    RxBb,
    Done,
}

/// `_set_s0_arfc18` (8852BT: 앞뒤로 `RR_LCK_TRG.TRGSEL` 을 1 → 0, LDO 되돌리기는 `set_ch` 로 옮겨 감 — 8852B 와 다른 점)
fn set_s0_arfc18<B: Bus>(b: &mut B, val: u32) -> bool {
    b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x1);
    b.rf_write(0, RR_CFGCH, RFREG_MASK, val);
    let mut timeout = true;
    for _ in 0..1000 {
        if b.rf_read(0, RR_LPF, RR_LPF_BUSY) == 0 {
            timeout = false;
            break;
        }
        b.delay_us(1);
    }
    b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x0);
    timeout
}

/// `_set_ch` (8852BT): LDO 값을 저장해 `LDO_SEL` 을 켜고, 채널 쓰기 뒤 되돌린 다음 시간 초과가 아니면 `_lck_check`
fn set_ch<B: Bus>(b: &mut B, val: u32) {
    let bak = b.rf_read(0, RR_LDO, RFREG_MASK);
    b.rf_write(0, RR_LDO, RR_LDO_SEL, 0x1);
    let timeout = set_s0_arfc18(b, val);
    b.rf_write(0, RR_LDO, RFREG_MASK, bak);
    if !timeout {
        lck_check(b);
    }
}

fn lck_check<B: Bus>(b: &mut B) {
    if b.rf_read(0, RR_SYNFB, RR_SYNFB_LK) == 0 {
        b.rf_write(0, RR_MMD, RR_MMD_RST_EN, 0x1);
        b.rf_write(0, RR_MMD, RR_MMD_RST_SYN, 0x0);
        b.rf_write(0, RR_MMD, RR_MMD_RST_SYN, 0x1);
        b.rf_write(0, RR_MMD, RR_MMD_RST_EN, 0x0);
    }
    b.delay_us(10);
    if b.rf_read(0, RR_SYNFB, RR_SYNFB_LK) == 0 {
        b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x1);
        let t = b.rf_read(0, RR_CFGCH, RFREG_MASK);
        set_s0_arfc18(b, t);
        b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x0);
    }
    if b.rf_read(0, RR_SYNFB, RR_SYNFB_LK) == 0 {
        let t = b.rf_read(0, RR_POW, RFREG_MASK);
        b.rf_write(0, RR_POW, RFREG_MASK, t);
        let t = b.rf_read(0, RR_SX, RFREG_MASK);
        b.rf_write(0, RR_SX, RFREG_MASK, t);
        b.rf_write(0, RR_SYNLUT, RR_SYNLUT_MOD, 0x1);
        b.rf_write(0, RR_POW, RR_POW_SYN, 0x0);
        b.rf_write(0, RR_POW, RR_POW_SYN, 0x3);
        b.rf_write(0, RR_SYNLUT, RR_SYNLUT_MOD, 0x0);
        b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x1);
        let t = b.rf_read(0, RR_CFGCH, RFREG_MASK);
        set_s0_arfc18(b, t);
        b.rf_write(0, RR_LCK_TRG, RR_LCK_TRGSEL, 0x0);
    }
}

/// `_ch_setting(path, ch, dav)` (2.4 GHz)
fn ch_setting<B: Bus>(b: &mut B, path: usize, ch: u8, dav: bool) {
    let reg = if dav { RR_CFGCH } else { RR_CFGCH_V1 };
    let mut v = b.rf_read(path, reg, RFREG_MASK);
    v &= !(RR_CFGCH_BAND1 | RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BAND0 | RR_CFGCH_CH);
    v |= (u32::from(ch) << RR_CFGCH_CH.trailing_zeros()) & RR_CFGCH_CH;
    v &= !(RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BW2) & RFREG_MASK;
    v |= RR_CFGCH_BW2;
    if path == 0 && dav {
        // `_set_ch`: 경로 A 의 직접 쓰기는 LCK 확인을 같이 한다
        set_ch(b, v);
    } else {
        b.rf_write(path, reg, RFREG_MASK, v);
    }
    b.rf_write(path, RR_LCKST, RR_LCKST_BIN, 0);
    b.rf_write(path, RR_LCKST, RR_LCKST_BIN, 1);
}

/// `_bw_setting(path, 20M, dav)`
fn bw_setting<B: Bus>(b: &mut B, path: usize, dav: bool) {
    let reg = if dav { RR_CFGCH } else { RR_CFGCH_V1 };
    let mut v = b.rf_read(path, reg, RFREG_MASK);
    if v == crate::phy::INV_RF_DATA {
        return;
    }
    v &= !RR_CFGCH_BW;
    v |= (CFGCH_BW_20M << RR_CFGCH_BW.trailing_zeros()) & RR_CFGCH_BW;
    v &= !(RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BW2) & RFREG_MASK;
    v |= RR_CFGCH_BW2;
    b.rf_write(path, reg, RFREG_MASK, v);
}

/// `_set_rxbb_bw(path, 20M)`
fn set_rxbb_bw<B: Bus>(b: &mut B, path: usize) {
    b.rf_write(path, RR_LUTWE2, RR_LUTWE2_RTXBW, 0x1);
    b.rf_write(path, RR_LUTWA, RR_LUTWA_M2, 0x12);
    b.rf_write(path, RR_LUTWD0, RR_LUTWD0_LB, 0x1b);
    b.rf_write(path, RR_LUTWE2, RR_LUTWE2_RTXBW, 0x0);
}

/// RF 쪽 한 걸음 (`rtw8852b_set_channel_rf` 를 8칸으로 쪼갬) — 다음 칸을 돌려준다
pub fn rf_step<B: Bus>(b: &mut B, s: RfStep, ch: u8) -> RfStep {
    match s {
        RfStep::Ch(i) => {
            ch_setting(b, usize::from(i & 1), ch, i < 2);
            if i < 3 { RfStep::Ch(i + 1) } else { RfStep::Bw(0) }
        }
        RfStep::Bw(i) => {
            bw_setting(b, usize::from(i & 1), i < 2);
            if i < 3 { RfStep::Bw(i + 1) } else { RfStep::RxBb }
        }
        RfStep::RxBb => {
            set_rxbb_bw(b, 0);
            set_rxbb_bw(b, 1);
            RfStep::Done
        }
        RfStep::Done => RfStep::Done,
    }
}

/// 채널 바꾸기를 걸음으로 쪼갠 기계 (한 걸음 = 레지스터 수십 번, 끝날 때까지 `step` 을 부른다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChanPhase {
    Idle,
    /// 들어가기: ADC·TSSI·BB 리셋 끄기, 기다림 40 µs
    Enter,
    /// MAC + BB
    Mac,
    Rf(RfStep),
    /// 송신 세기 표 쓰기 (`txpwr::apply`)
    Pwr,
    /// 나오기: ADC·TSSI·BB 리셋 켜기
    Leave,
}

pub struct ChanCtl {
    /// 지금 맞춰진 채널 (0 = 아직)
    pub cur: u8,
    want: u8,
    phase: ChanPhase,
    /// 이 채널로 바꾸는 데 쓴 걸음 수 (시험용)
    pub steps: u32,
    /// 송신 세기 상한 계획 — 기본은 가장 낮은 `TxPlan::SAFE`. 켤 때 efuse 를 읽은 뒤 `dev.rs` 가 바꾼다.
    pub plan: TxPlan,
    /// 송신 세기 값 표 (펌웨어 요소에서; 켤 때 `dev.rs` 가 채움). 비었으면(`ok == false`) 송신 세기를 쓰지 않는다.
    pub tab: crate::txpwr::TxTables,
    /// efuse 의 RFE 번호 (`rtw8852bt_adc_cfg` 의 `rfe_type >= 51` 가지) — 켤 때 `dev.rs` 가 채움
    pub rfe: u8,
    /// 송신 세기를 마지막으로 쓴 채널 (0 = 아직)
    pub pwr_ch: u8,
    /// 송신 세기를 되읽어 달랐던 칸의 누적 수 (0 이어야 정상)
    pub pwr_bad: u32,
    /// 송신 세기 쓰기를 한 번 이상 로그로 남겼는가
    pwr_logged: bool,
    /// 이 채널에서 송신 세기를 다시 쓰는 중
    pwr_retry: bool,
}

impl Default for ChanCtl {
    fn default() -> Self {
        Self::new()
    }
}

impl ChanCtl {
    pub const fn new() -> Self {
        Self { cur: 0, want: 0, phase: ChanPhase::Idle, steps: 0, plan: TxPlan::SAFE, tab: crate::txpwr::TxTables::NONE, rfe: 0, pwr_ch: 0, pwr_bad: 0, pwr_logged: false, pwr_retry: false }
    }

    pub fn busy(&self) -> bool {
        self.phase != ChanPhase::Idle
    }

    /// 채널을 바꾸자고 한다 (1~13 밖이면 `false`). 이미 그 채널이면 바로 끝.
    pub fn request(&mut self, ch: u8) -> bool {
        if !(CH_MIN..=CH_MAX).contains(&ch) {
            return false;
        }
        if self.phase == ChanPhase::Idle && self.cur == ch {
            return true;
        }
        self.want = ch;
        self.phase = ChanPhase::Enter;
        true
    }

    /// 한 걸음. 끝났으면(또는 할 일이 없으면) `true`.
    pub fn step<B: Bus>(&mut self, b: &mut B, gain: &BbGain) -> bool {
        self.steps += 1;
        match self.phase {
            ChanPhase::Idle => return true,
            ChanPhase::Enter => {
                tssi_adc(b, false);
                b.delay_us(40);
                bb_reset_en(b, false);
                self.phase = ChanPhase::Mac;
            }
            ChanPhase::Mac => {
                set_channel_mac(b);
                set_channel_bb(b, self.want, gain, self.rfe);
                self.phase = ChanPhase::Rf(RfStep::Ch(0));
            }
            ChanPhase::Rf(s) => {
                let n = rf_step(b, s, self.want);
                self.phase = if n == RfStep::Done { ChanPhase::Pwr } else { ChanPhase::Rf(n) };
            }
            ChanPhase::Pwr => {
                // 리눅스 `chip->ops->set_txpwr` — 실패(되읽기 불일치)해도 채널 바꾸기는 이어 간다
                let bad = crate::txpwr::apply(b, self.want, &self.plan, &self.tab);
                self.pwr_ch = self.want;
                let nb = u32::from(bad.unwrap_or(0));
                if nb > 0 && !self.pwr_retry {
                    // 되읽기가 달랐다: 다음 걸음에서 한 번만 다시 쓴다 (한 걸음 쓰기 수를 늘리지 않으려고 걸음을 나눔)
                    self.pwr_retry = true;
                    return false;
                }
                self.pwr_retry = false;
                self.pwr_bad += nb;
                if bad.is_none() || nb > 0 || !self.pwr_logged {
                    self.pwr_logged = true;
                    crate::dnote!(*b, "RTW89.txpwr ch={} level={:?} cap_half_db={} applied={} bad={}", self.want, self.plan.level, self.plan.cap_mac, bad.is_some() as u8, nb);
                }
                self.phase = ChanPhase::Leave;
            }
            ChanPhase::Leave => {
                tssi_adc(b, true);
                bb_reset_en(b, true);
                self.cur = self.want;
                self.phase = ChanPhase::Idle;
                return true;
            }
        }
        false
    }
}

/// `__rtw8852bx_mac_enable_bb_rf`: BB·RF 기능 켜기 (`RTL8852BT`)
pub fn enable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.set8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BBRSTB | B_AX_FEN_BB_GLB_RSTN) as u8);
    b.mask32(R_AX_SPS_DIG_ON_CTRL0, B_AX_REG_ZCDC_H_MASK, 0x1);
    b.set32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.set32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    // `chip_id == RTL8852BT`: AFE_OFF_CTRL1 의 S0·S1 LDO_VSEL_F = 1 (rtw8852b_common.c:2011)
    let mut v = b.r32(R_AX_AFE_OFF_CTRL1);
    v = (v & !B_AX_S0_LDO_VSEL_F_MASK) | (1 << B_AX_S0_LDO_VSEL_F_MASK.trailing_zeros());
    v = (v & !B_AX_S1_LDO_VSEL_F_MASK) | (1 << B_AX_S1_LDO_VSEL_F_MASK.trailing_zeros());
    b.w32(R_AX_AFE_OFF_CTRL1, v);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, 0xC7, FULL_BIT_MASK as u8)?;
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S1 as u8, 0xC7, FULL_BIT_MASK as u8)?;
    b.w8(R_AX_PHYREG_SET, PHYREG_SET_XYN_CYCLE as u8);
    Ok(())
}

/// `__rtw8852bx_mac_disable_bb_rf`
pub fn disable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BBRSTB | B_AX_FEN_BB_GLB_RSTN) as u8);
    let v = crate::pwr::xtal_read(b, XTAL_SI_WL_RFC_S0 as u8)? & !(XTAL_SI_RF00S_EN as u8);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, v, FULL_BIT_MASK as u8)?;
    let v = crate::pwr::xtal_read(b, XTAL_SI_WL_RFC_S1 as u8)? & !(XTAL_SI_RF10S_EN as u8);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S1 as u8, v, FULL_BIT_MASK as u8)
}

// made in Kim.T.W. 수정일 : 2026-12-20
//! 채널 맞추기 (2단계, **2.4 GHz 1~13 채널·20 MHz 만**, RF 경로 하나). 리눅스 `rtw8851b_set_channel` = `rtw8851b_set_channel_mac` + `rtw8851b_set_channel_bb` + `rtw8851b_set_channel_rf`
//! (BB 쪽 `ctrl_ch`·`ctrl_bw`·`bw_setting`·`ctrl_cck_en`·`set_nbi_tone_idx`·`set_csi_tone_idx`·`5m_mask`·`set_cfr`·`bb_reset_all`, RF 쪽 `_ctrl_ch`·`_ctrl_bw`·`_rxbb_bw`·LCK 확인).
//! 원본: 리눅스 rtw89 `rtw8851b.c`·`rtw8851b_rfk.c`·`phy.c`, Copyright(c) 2022-2023 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.
//!
//! 5 GHz·6 GHz·40/80 MHz 는 **만들지 않았다**. 8852B 와 다른 점: 경로 A 하나(B 경로 쓰기 없음), `set_cfr`·`set_nbi/csi_tone_idx`(2.4G 는 끄기) 가 더 있고, 20 MHz 대역폭 설정은 `bw_setting`(ADC·CFCH 값)이며 8852B 의 RX 경로 모드(0x333)는 없다.
//! 하지 않은 것(보고서에 적음): efuse 이득 보정(`set_gain_offset` — 값을 읽지 않으므로 "없음" 길), 송신 세기는 `txpwr.rs` 가 채널을 맞춘 뒤(RF 다음, 마무리 앞) 쓴다 — 리눅스 `__rtw89_set_channel` 의 순서,
//! 전송 멈춤/재개(`stop_sch_tx`: 우리는 보내는 일이 없을 때만 채널을 바꾼다), PPDU 상태 보고 끄고 켜기.

use crate::io::{Bus, RegIo};
use crate::phy::{BbGain, PhyIo, RFREG_MASK};
use crate::regs::*;
use crate::txpwr::TxPlan;

/// 지원하는 채널 번호 (2.4 GHz)
pub const CH_MIN: u8 = 1;
pub const CH_MAX: u8 = 13;

/// `rtw8851b_sco_barker_threshold` / `rtw8851b_sco_cck_threshold` (채널 1~14)
pub(crate) const SCO_BARKER: [u32; 14] = [0x1cfea, 0x1d0e1, 0x1d1d7, 0x1d2cd, 0x1d3c3, 0x1d4b9, 0x1d5b0, 0x1d6a6, 0x1d79c, 0x1d892, 0x1d988, 0x1da7f, 0x1db75, 0x1ddc4];
pub(crate) const SCO_CCK: [u32; 14] = [0x27de3, 0x27f35, 0x28088, 0x281da, 0x2832d, 0x2847f, 0x285d2, 0x28724, 0x28877, 0x289c9, 0x28b1c, 0x28c6e, 0x28dc1, 0x290ed];

/// `bb_gain_lna`·`bb_gain_tia` (rtw8851b.c): (2.4G 주소, 5G 주소, 마스크) — 경로 A 하나
pub(crate) const BB_GAIN_LNA: [(u32, u32, u32); 7] = [
    (0x4678, 0x45DC, 0x00ff_0000),
    (0x4678, 0x45DC, 0xff00_0000),
    (0x467C, 0x4660, 0x0000_00ff),
    (0x467C, 0x4660, 0x0000_ff00),
    (0x467C, 0x4660, 0x00ff_0000),
    (0x467C, 0x4660, 0xff00_0000),
    (0x4680, 0x4664, 0x0000_00ff),
];
pub(crate) const BB_GAIN_TIA: [(u32, u32, u32); 2] = [(0x4680, 0x4664, 0x00ff_0000), (0x4680, 0x4664, 0xff00_0000)];

/// `rtw8851b_sco_mapping` (2.4 GHz 부분)
pub fn sco_mapping_2g(ch: u8) -> u32 {
    match ch {
        1 => 109,
        2..=6 => 108,
        7..=10 => 107,
        11..=14 => 106,
        _ => 0,
    }
}

/// `rtw8851b_ctrl_sco_cck`
fn ctrl_sco_cck<B: Bus>(b: &mut B, primary: u8) {
    let e = usize::from(primary - 1).min(13);
    b.pw32_mask(R_RXSCOBC, B_RXSCOBC_TH, SCO_BARKER[e]);
    b.pw32_mask(R_RXSCOCCK, B_RXSCOCCK_TH, SCO_CCK[e]);
}

/// `rtw8851b_set_gain_error` (대역 2.4G, 경로 A)
fn set_gain_error<B: Bus>(b: &mut B, g: &BbGain) {
    for (i, (r2g, _r5g, mask)) in BB_GAIN_LNA.iter().enumerate() {
        b.pw32_mask(*r2g, *mask, g.lna_gain[0][0][i] as i32 as u32);
    }
    for (i, (r2g, _r5g, mask)) in BB_GAIN_TIA.iter().enumerate() {
        b.pw32_mask(*r2g, *mask, g.tia_gain[0][0][i] as i32 as u32);
    }
}

/// `rtw8851b_set_rxsc_rpl_comp` (대역 2.4G, 경로 A 값을 그대로 — 8852B 처럼 두 경로 평균을 내지 않는다)
fn set_rxsc_rpl_comp<B: Bus>(b: &mut B, g: &BbGain) {
    let c = |x: i8| x as i32 as u32;
    let f = |v: u32, m: u32| (v << m.trailing_zeros()) & m;
    let val = (f(c(g.rpl_ofst_20[0][0]), B_P0_RPL1_20_MASK) | f(c(g.rpl_ofst_40[0][0][0]), B_P0_RPL1_40_MASK) | f(c(g.rpl_ofst_40[0][0][1]), B_P0_RPL1_41_MASK)) >> B_P0_RPL1_SHIFT;
    b.pw32_mask(R_P0_RPL1, B_P0_RPL1_MASK, val);
    b.pw32_mask(R_P1_RPL1, B_P0_RPL1_MASK, val);
    let a = |i: usize| c(g.rpl_ofst_80[0][0][i]);
    let v2 = f(c(g.rpl_ofst_40[0][0][2]), B_P0_RTL2_42_MASK) | f(a(0), B_P0_RTL2_80_MASK) | f(a(1), B_P0_RTL2_81_MASK) | f(a(10), B_P0_RTL2_8A_MASK);
    b.pw32(R_P0_RPL2, v2);
    b.pw32(R_P1_RPL2, v2);
    let v3 = f(a(2), B_P0_RTL3_82_MASK) | f(a(3), B_P0_RTL3_83_MASK) | f(a(4), B_P0_RTL3_84_MASK) | f(a(9), B_P0_RTL3_89_MASK);
    b.pw32(R_P0_RPL3, v3);
    b.pw32(R_P1_RPL3, v3);
}

/// `rtw8851b_set_channel_mac` (20 MHz, 2.4 GHz)
pub fn set_channel_mac<B: Bus>(b: &mut B) {
    b.clr8(R_AX_WMAC_RFMOD, B_AX_WMAC_RFMOD_MASK as u8);
    b.w32(R_AX_TX_SUB_CARRIER_VALUE, 0);
    b.set8(R_AX_TXRATE_CHK, B_AX_BAND_MODE as u8);
    b.clr8(R_AX_TXRATE_CHK, (B_AX_CHECK_CCK_EN | B_AX_RTS_LIMIT_IN_OFDM6) as u8);
}

/// `rtw8851b_bb_reset_all` (PHY 0, S0 하나)
pub fn bb_reset_all<B: Bus>(b: &mut B) {
    b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x7);
    b.delay_us(1);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 0);
    b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x0);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
}

/// `rtw8851b_bb_reset_en(2G, en)` (채널 바꾸기 앞뒤)
pub fn bb_reset_en<B: Bus>(b: &mut B, en: bool) {
    if en {
        b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x0);
        b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
        b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0x0);
        b.pw32_mask(R_PD_CTRL, B_PD_HIT_DIS, 0x0);
    } else {
        b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0x1);
        b.pw32_mask(R_PD_CTRL, B_PD_HIT_DIS, 0x1);
        b.pw32_mask(R_S0_HW_SI_DIS, B_S0_HW_SI_DIS_W_R_TRIG, 0x7);
        b.delay_us(1);
        b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 0);
    }
}

/// `rtw8851b_tssi_cont_en(en)` (경로 A 하나). 채널 바꿀 때는 `en = false` 로 들어가 `MANON = TRK_EN = 1`, 나올 때 `en = true` 로 0.
pub fn tssi_cont_en<B: Bus>(b: &mut B, en: bool) {
    let v = u32::from(!en);
    b.pw32_mask(R_P0_TXPW_RSTB, B_P0_TXPW_RSTB_MANON, v);
    b.pw32_mask(R_P0_TSSI_TRK, B_P0_TSSI_TRK_EN, v);
}

/// `rtw8851b_adc_en`
pub fn adc_en<B: Bus>(b: &mut B, en: bool) {
    b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RST, if en { 0 } else { 0xf });
}

/// `rtw8851b_ctrl_ch`(2.4G) 의 CCK 필터 값 + `ctrl_bw` + `bw_setting` 을 20 MHz 로. `adc_td` 는 efuse phycap 0x5AF 의 값 (`efuse->adc_td`)
fn bw20<B: Bus>(b: &mut B, adc_td: u8) {
    b.pw32_mask(R_FC0_BW_V1, B_FC0_BW_SET, 0);
    b.pw32_mask(R_CHBW_MOD_V1, B_CHBW_MOD_SBW, 0);
    b.pw32_mask(R_CHBW_MOD_V1, B_CHBW_MOD_PRICH, 0);
    // bw_setting
    let adc_bw_sel = match adc_td {
        0x11 => 0x5,
        0x9 => 0x3,
        _ => 0x4, // 0x19 와 그 밖
    };
    b.pw32_mask(R_P0_CFCH_BW1, B_P0_CFCH_BW1, adc_bw_sel);
    b.pw32_mask(R_DRCK, B_DRCK_MUL, 0xf);
    b.pw32_mask(R_ADCMOD, B_ADCMOD_LP, 0xa);
    b.pw32_mask(R_DCIM, B_DCIM_RC, 0x3);
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_CTL, 0x8);
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_EN, 0x2);
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_BW0, 0x2);
    b.pw32_mask(R_DCIM, B_DCIM_FR, 0x2);
    b.pw32_mask(R_WDADC, B_WDADC_SEL, 0x2);
    b.pw32_mask(R_ADDCK0D, B_ADDCK_DS, 0x0);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_ADJ, 0x92);
}

/// `rtw8851b_set_cfr` (2.4 GHz 20 MHz)
fn set_cfr<B: Bus>(b: &mut B, ch: u8) {
    if ch == 1 || ch == 13 {
        b.pw32_mask(R_PATH0_TX_CFR, B_PATH0_TX_CFR_LGC0, 0xf8);
        b.pw32_mask(R_PATH0_TX_CFR, B_PATH0_TX_CFR_LGC1, 0x120);
        b.pw32_mask(R_PATH0_TX_POLAR_CLIPPING, B_PATH0_TX_POLAR_CLIPPING_LGC0, 0x0);
        b.pw32_mask(R_PATH0_TX_POLAR_CLIPPING, B_PATH0_TX_POLAR_CLIPPING_LGC1, 0x3);
    } else {
        b.pw32_mask(R_PATH0_TX_CFR, B_PATH0_TX_CFR_LGC0, 0x120);
        b.pw32_mask(R_PATH0_TX_CFR, B_PATH0_TX_CFR_LGC1, 0x3ff);
        b.pw32_mask(R_PATH0_TX_POLAR_CLIPPING, B_PATH0_TX_POLAR_CLIPPING_LGC0, 0x3);
        b.pw32_mask(R_PATH0_TX_POLAR_CLIPPING, B_PATH0_TX_POLAR_CLIPPING_LGC1, 0x7);
    }
}

/// `rtw8851b_set_channel_bb` (2.4 GHz, 20 MHz): `ctrl_sco_cck` + `ctrl_ch` + `ctrl_bw` + `ctrl_cck_en` + `set_nbi_tone_idx`(2.4G 는 끄기) + `set_csi_tone_idx`(끄기) + 채널 번호 + `5m_mask`(끔) + `set_cfr` + `bb_reset_all`
pub fn set_channel_bb<B: Bus>(b: &mut B, ch: u8, gain: &BbGain, adc_td: u8) {
    ctrl_sco_cck(b, ch);
    // ---- ctrl_ch (2.4G)
    b.pw32_mask(R_PATH0_BAND_SEL_V1, B_PATH0_BAND_SEL_MSK_V1, 1);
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
    set_gain_error(b, gain);
    // set_gain_offset: efuse 이득 보정 없음(comp_valid = offset_valid = false) → 건너뜀
    set_rxsc_rpl_comp(b, gain);
    // ---- ctrl_bw (20 MHz) + bw_setting
    bw20(b, adc_td);
    // ---- ctrl_cck_en (2.4G)
    b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0);
    b.pw32_mask(R_PD_ARBITER_OFF, B_PD_ARBITER_OFF, 0);
    b.pw32_mask(R_UPD_CLK_ADC, B_ENABLE_CCK, 1);
    // ---- set_nbi_tone_idx / set_csi_tone_idx: 스퍼 주파수는 5 GHz 일부 채널에만 있어 2.4G 는 노치·CSI 를 끈다
    b.pw32_mask(0x46E4, 0x1000, 0); // notch1_en
    b.pw32_mask(0x47A4, 0x1000, 0); // notch2_en
    b.pw32_mask(R_SEG0CSI_EN_V1, B_SEG0CSI_EN, 0);
    // ---- 채널 번호 (`rtw89_encode_chan_idx` 2.4G = 기준 번호 | 채널)
    let idx = (RTW89_CH_BASE_IDX_2G << RTW89_CH_BASE_IDX_MASK.trailing_zeros()) & RTW89_CH_BASE_IDX_MASK | (u32::from(ch) << RTW89_CH_OFFSET_MASK.trailing_zeros()) & RTW89_CH_OFFSET_MASK;
    b.pw32_mask(R_MAC_PIN_SEL, B_CH_IDX_SEG0, idx);
    // ---- 5m_mask (20 MHz 는 끈다)
    b.pw32_mask(R_PATH0_5MDET_V1, B_PATH0_5MDET_EN, 0);
    b.pw32_mask(R_ASSIGN_SBD_OPT_V1, B_ASSIGN_SBD_OPT_EN_V1, 0);
    set_cfr(b, ch);
    bb_reset_all(b);
}

/// 걸음 하나로 하는 RF 쪽 (`rtw8851b_set_channel_rf` = `_ctrl_ch` + `_ctrl_bw` + `_rxbb_bw`) 의 칸
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RfStep {
    /// `_ch_setting` 두 번 (dav, 아닌 것)
    Ch(u8),
    /// `_bw_setting` 두 번
    Bw(u8),
    /// `_rxbb_bw`
    RxBb,
    Done,
}

fn set_s0_arfc18<B: Bus>(b: &mut B, val: u32) -> bool {
    let bak = b.rf_read(0, RR_LDO, RFREG_MASK);
    b.rf_write(0, RR_LDO, RR_LDO_SEL, 0x1);
    b.rf_write(0, RR_CFGCH, RFREG_MASK, val);
    let mut timeout = true;
    for _ in 0..1000 {
        if b.rf_read(0, RR_LPF, RR_LPF_BUSY) == 0 {
            timeout = false;
            break;
        }
        b.delay_us(1);
    }
    b.rf_write(0, RR_LDO, RFREG_MASK, bak);
    timeout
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

/// `_ch_setting(RF_PATH_A, ch, dav)` (2.4 GHz). 8851B 는 경로가 A 하나라 `dav` 쪽만 `_set_ch`(LCK 확인 포함)를 쓴다.
fn ch_setting<B: Bus>(b: &mut B, ch: u8, dav: bool) {
    let reg = if dav { RR_CFGCH } else { RR_CFGCH_V1 };
    let mut v = b.rf_read(0, reg, RFREG_MASK);
    v &= !(RR_CFGCH_BAND1 | RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BAND0 | RR_CFGCH_CH);
    v |= (u32::from(ch) << RR_CFGCH_CH.trailing_zeros()) & RR_CFGCH_CH;
    v &= !(RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BW2) & RFREG_MASK;
    v |= RR_CFGCH_BW2;
    if dav {
        if !set_s0_arfc18(b, v) {
            lck_check(b);
        }
    } else {
        b.rf_write(0, reg, RFREG_MASK, v);
    }
    b.rf_write(0, RR_LCKST, RR_LCKST_BIN, 0);
    b.rf_write(0, RR_LCKST, RR_LCKST_BIN, 1);
}

/// `_bw_setting(RF_PATH_A, 20M, dav)`
fn bw_setting<B: Bus>(b: &mut B, dav: bool) {
    let reg = if dav { RR_CFGCH } else { RR_CFGCH_V1 };
    let mut v = b.rf_read(0, reg, RFREG_MASK);
    if v == crate::phy::INV_RF_DATA {
        return;
    }
    v &= !RR_CFGCH_BW;
    v |= (CFGCH_BW_20M << RR_CFGCH_BW.trailing_zeros()) & RR_CFGCH_BW;
    v &= !(RR_CFGCH_POW_LCK | RR_CFGCH_TRX_AH | RR_CFGCH_BCN | RR_CFGCH_BW2) & RFREG_MASK;
    v |= RR_CFGCH_BW2;
    b.rf_write(0, reg, RFREG_MASK, v);
}

/// `_set_rxbb_bw(path A, 20M)`
fn set_rxbb_bw<B: Bus>(b: &mut B) {
    b.rf_write(0, RR_LUTWE2, RR_LUTWE2_RTXBW, 0x1);
    b.rf_write(0, RR_LUTWA, RR_LUTWA_M2, 0x12);
    b.rf_write(0, RR_LUTWD0, RR_LUTWD0_LB, 0x1b);
    b.rf_write(0, RR_LUTWE2, RR_LUTWE2_RTXBW, 0x0);
}

/// RF 쪽 한 걸음 (`rtw8851b_set_channel_rf` 를 5칸으로 쪼갬) — 다음 칸을 돌려준다
pub fn rf_step<B: Bus>(b: &mut B, s: RfStep, ch: u8) -> RfStep {
    match s {
        RfStep::Ch(i) => {
            ch_setting(b, ch, i == 0);
            if i < 1 { RfStep::Ch(i + 1) } else { RfStep::Bw(0) }
        }
        RfStep::Bw(i) => {
            bw_setting(b, i == 0);
            if i < 1 { RfStep::Bw(i + 1) } else { RfStep::RxBb }
        }
        RfStep::RxBb => {
            set_rxbb_bw(b);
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
    /// 송신 세기를 마지막으로 쓴 채널 (0 = 아직)
    pub pwr_ch: u8,
    /// 송신 세기를 되읽어 달랐던 칸의 누적 수 (0 이어야 정상)
    pub pwr_bad: u32,
    /// efuse 의 ADC 대역 고르기 값 (`efuse->adc_td`) — `dev.rs` 가 efuse 를 읽은 뒤 넣는다
    pub adc_td: u8,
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
        Self { cur: 0, want: 0, phase: ChanPhase::Idle, steps: 0, plan: TxPlan::SAFE, pwr_ch: 0, pwr_bad: 0, adc_td: 0, pwr_logged: false, pwr_retry: false }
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
                // `rtw8851b_set_channel_help(enter)`: tssi_cont_en(false), adc_en(false), 40 µs, bb_reset_en(false)
                tssi_cont_en(b, false);
                adc_en(b, false);
                b.delay_us(40);
                bb_reset_en(b, false);
                self.phase = ChanPhase::Mac;
            }
            ChanPhase::Mac => {
                set_channel_mac(b);
                set_channel_bb(b, self.want, gain, self.adc_td);
                self.phase = ChanPhase::Rf(RfStep::Ch(0));
            }
            ChanPhase::Rf(s) => {
                let n = rf_step(b, s, self.want);
                self.phase = if n == RfStep::Done { ChanPhase::Pwr } else { ChanPhase::Rf(n) };
            }
            ChanPhase::Pwr => {
                // 리눅스 `chip->ops->set_txpwr` — 실패(되읽기 불일치)해도 채널 바꾸기는 이어 간다
                let bad = crate::txpwr::apply(b, self.want, &self.plan);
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
                // `rtw8851b_set_channel_help(leave)`: adc_en(true), tssi_cont_en(true), bb_reset_en(true)
                adc_en(b, true);
                tssi_cont_en(b, true);
                bb_reset_en(b, true);
                self.cur = self.want;
                self.phase = ChanPhase::Idle;
                return true;
            }
        }
        false
    }
}

/// `rtw8851b_mac_enable_bb_rf`: BB·RF 기능 켜기 (8852B 와 달리 `SPS_DIG_ON_CTRL0` 의 ZCDC 쓰기가 없다)
pub fn enable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.set8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BBRSTB | B_AX_FEN_BB_GLB_RSTN) as u8);
    b.set32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.set32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, 0xC7, FULL_BIT_MASK as u8)?;
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S1 as u8, 0xC7, FULL_BIT_MASK as u8)?;
    b.w8(R_AX_PHYREG_SET, PHYREG_SET_XYN_CYCLE as u8);
    Ok(())
}

/// `rtw8851b_mac_disable_bb_rf`
pub fn disable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BB_GLB_RSTN | B_AX_FEN_BBRSTB) as u8);
    let v = crate::pwr::xtal_read(b, XTAL_SI_WL_RFC_S0 as u8)? & !(XTAL_SI_RF00S_EN as u8);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, v, FULL_BIT_MASK as u8)?;
    let v = crate::pwr::xtal_read(b, XTAL_SI_WL_RFC_S1 as u8)? & !(XTAL_SI_RF10S_EN as u8);
    crate::pwr::xtal_write(b, XTAL_SI_WL_RFC_S1 as u8, v, FULL_BIT_MASK as u8)
}

/// `rtw8851b_rfe_gpio`: RFE 종류가 50 이하이고 3 으로 나눈 나머지가 2 면 BB GPIO 16·17 과 MAC GPIO 16·17 을 안테나 스위치로 쓴다
pub fn rfe_gpio<B: Bus>(b: &mut B, rfe_type: u8) {
    if rfe_type > 50 || rfe_type % 3 != 2 {
        return;
    }
    set_bb_gpio(b, 16, true, RFE_SEL0_SRC_ANTSEL_0);
    set_bb_gpio(b, 17, false, RFE_SEL0_SRC_ANTSEL_0);
    // rtw8851b_set_mac_gpio(16): 마스크 PINMUX_GPIO16 = BIT(3), (17): PINMUX_GPIO17 = BIT(7) >> 4
    mask8(b, R_AX_GPIO16_23_FUNC_SEL, B_AX_PINMUX_GPIO16_FUNC_SEL_MASK as u8, 1 << 3);
    mask8(b, R_AX_GPIO16_23_FUNC_SEL, B_AX_PINMUX_GPIO17_FUNC_SEL_MASK as u8, (1 << 7) >> 4);
}

/// `rtw89_write8_mask`: 값을 마스크 맨 아래 비트만큼 **밀어서** 넣는다 (`data << __ffs(mask)`, 그다음 `& mask`).
/// (예: GPIO17 마스크 0xF0 에 값 8 → 0x80. 밀지 않으면 0 이 써진다.)
fn mask8<B: Bus>(b: &mut B, a: u32, mask: u8, v: u8) {
    let old = b.r8(a);
    let set = (u32::from(v) << mask.trailing_zeros()) as u8 & mask;
    b.w8(a, (old & !mask) | set);
}

/// `rtw8851b_set_bb_gpio`
fn set_bb_gpio<B: Bus>(b: &mut B, gpio_idx: u8, inv: bool, src_sel: u32) {
    if gpio_idx >= 32 {
        return;
    }
    let i = u32::from(gpio_idx);
    let addr = R_RFE_SEL0_A2 + (i / 16) * 4;
    b.pw32_mask(addr, B_RFE_SEL0_MASK << ((i % 16) * 2), 0); // RF_PATH_A = 0
    b.pw32_mask(R_RFE_INV0, 1 << i, u32::from(inv));
    let addr = R_RFE_SEL0_BASE + (i / 8) * 4;
    b.pw32_mask(addr, B_RFE_SEL0_SRC_MASK << ((i % 8) * 4), src_sel);
}

/// `rtw8851b_bb_gpio_trsw` (경로 A)
fn bb_gpio_trsw<B: Bus>(b: &mut B, tx_path_en: u32, trsw_tx: u32, trsw_rx: u32, trsw_a: u32, trsw_b: u32) {
    let mask_ofst = 16 + (tx_path_en * 4 + trsw_tx * 2 + trsw_rx) * 2;
    let val = (trsw_a << B_P0_TRSW_A.trailing_zeros()) & B_P0_TRSW_A | (trsw_b << B_P0_TRSW_B.trailing_zeros()) & B_P0_TRSW_B;
    b.pw32_mask(R_P0_TRSW, (B_P0_TRSW_A | B_P0_TRSW_B) << mask_ofst, val);
}

/// `rtw89_phy_cfo_init` → `rtw89_phy_cfo_set_crystal_cap(efuse xtal_cap & 0x7F, force)`. 8851B 는 `xtal_info`(0x28C, XO 14:8, XI 6:0)에 직접 쓴다. 한 번만 (주파수 추적은 안 옮김).
pub const R_AX_XTAL_ON_CTRL3_V: u32 = 0x028C;
pub const XTAL_SC_XO_A_BLOCK: u32 = 0x7F00;
pub const XTAL_SC_XI_A_BLOCK: u32 = 0x007F;
pub fn xtal_cap_init<B: Bus>(b: &mut B, xtal_k: u8) {
    let cap = u32::from(xtal_k) & 0x7F;
    b.mask32(R_AX_XTAL_ON_CTRL3_V, XTAL_SC_XO_A_BLOCK, cap);
    b.mask32(R_AX_XTAL_ON_CTRL3_V, XTAL_SC_XI_A_BLOCK, cap);
}

/// `rtw8851b_bb_macid_ctrl_init` 의 한 토막: `R_AX_PWR_MACID_LMT_TABLE0`(0xD36C) 부터 `TABLE127`(0xD568) 까지 4바이트씩 128 칸을 0 으로 **직접** 쓴다
/// (`rtw89_mac_txpwr_write32` 는 주소 범위만 확인하고 `rtw89_write32` 로 쓴다 — 간접 접근 아님). 한 걸음 쓰기 수를 줄이려고 `pos`(칸 번호)부터 `MACID_LMT_CHUNK` 칸씩 쓰고 다음 칸 번호를 돌려준다. 128 이면 끝.
pub const MACID_LMT_N: u32 = 128;
pub const MACID_LMT_CHUNK: u32 = 32;
pub fn macid_lmt_step<B: Bus>(b: &mut B, pos: u32) -> u32 {
    let end = (pos + MACID_LMT_CHUNK).min(MACID_LMT_N);
    for i in pos..end {
        b.w32(R_AX_PWR_MACID_LMT_TABLE0 + 4 * i, 0);
    }
    end
}

/// `rtw8851b_bb_sethw` 의 레지스터 쓰기 (+ `bb_gpio_init`). `bb_macid_ctrl_init` 은 걸음 예산 때문에 `macid_lmt_step` 으로 따로(순서만 gpio_init 앞뒤가 다르고 서로 다른 레지스터라 결과는 같다). 하지 않은 것: `offset_base`·`rssi_base` 되읽기(efuse 이득 보정을 쓰지 않으므로 쓸 곳이 없음).
pub fn bb_sethw<B: Bus>(b: &mut B) {
    b.pw32_clr(R_P0_EN_SOUND_WO_NDP, B_P0_EN_SOUND_WO_NDP);
    // bb_gpio_init
    b.pw32_set(R_P0_TRSW, B_P0_TRSW_A);
    b.pw32_clr(R_P0_TRSW, B_P0_TRSW_X);
    b.pw32_clr(R_P0_TRSW, B_P0_TRSW_SO_A2);
    b.pw32(R_RFE_SEL0_BASE, 0x7777_7777);
    b.pw32(R_RFE_SEL32_BASE, 0x7777_7777);
    b.pw32(R_RFE_E_A2, 0xffff_ffff);
    b.pw32(R_RFE_O_SEL_A2, 0);
    b.pw32(R_RFE_SEL0_A2, 0);
    b.pw32(R_RFE_SEL32_A2, 0);
    for (tx_en, tx, rx, a, bb) in [(0, 0, 0, 0, 1), (0, 0, 1, 1, 0), (0, 1, 0, 1, 0), (0, 1, 1, 1, 0), (1, 0, 0, 0, 1), (1, 0, 1, 1, 0), (1, 1, 0, 1, 0), (1, 1, 1, 1, 0)] {
        bb_gpio_trsw(b, tx_en, tx, rx, a, bb);
    }
    b.clr32(R_AX_PWR_NORM_FORCE1, B_AX_FORCE_NTX_VALUE);
    b.set32(R_AX_PWR_NORM_FORCE1, B_AX_FORCE_NTX_EN);
}

/// `rtw8851b_bb_cfg_txrx_path` (1×1: 수신 경로 A, `rx_nss == 1`)
pub fn cfg_txrx_path<B: Bus>(b: &mut B) {
    b.pw32_mask(R_CHBW_MOD_V1, B_ANT_RX_SEG0, 1);
    b.pw32_mask(R_FC0_BW_V1, B_ANT_RX_1RCCA_SEG0, 1);
    b.pw32_mask(R_FC0_BW_V1, B_ANT_RX_1RCCA_SEG1, 1);
    b.pw32_mask(R_RXHT_MCS_LIMIT, B_RXHT_MCS_LIMIT, 0);
    b.pw32_mask(R_RXVHT_MCS_LIMIT, B_RXVHT_MCS_LIMIT, 0);
    b.pw32_mask(R_RXHE, B_RXHE_USER_MAX, 4);
    b.pw32_mask(R_RXHE, B_RXHE_MAX_NSS, 0);
    b.pw32_mask(R_RXHE, B_RXHETB_MAX_NSS, 0);
    // (set_gain_offset 는 건너뜀 — 위 설명)
    b.pw32_mask(R_P0_TXPW_RSTB, B_P0_TXPW_RSTB_MANON | B_P0_TXPW_RSTB_TSSI, 1);
    b.pw32_mask(R_P0_TXPW_RSTB, B_P0_TXPW_RSTB_MANON | B_P0_TXPW_RSTB_TSSI, 3);
    // rx_nss == 1
    b.pw32_mask(R_RXHT_MCS_LIMIT, B_RXHT_MCS_LIMIT, 0);
    b.pw32_mask(R_RXVHT_MCS_LIMIT, B_RXVHT_MCS_LIMIT, 0);
    b.pw32_mask(R_RXHE, B_RXHE_MAX_NSS, 0);
    b.pw32_mask(R_RXHE, B_RXHETB_MAX_NSS, 0);
    b.pw32_mask(R_MAC_SEL, B_MAC_SEL_MOD, 0);
}

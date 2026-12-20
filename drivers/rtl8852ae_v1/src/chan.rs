// made in Kim.T.W. 수정일 : 2026-12-20
//! 채널 맞추기 (2단계, **2.4 GHz 1~13 채널·20 MHz 만**). 리눅스 `rtw8852a_set_channel` = `rtw8852a_set_channel_mac` + `rtw8852a_set_channel_bb`
//! (`rtw8852a_ctrl_sco_cck`·`ctrl_ch`·`ctrl_bw`·`spur_elimination`·`bb_reset_all`). 8852A 는 8852B 와 달리 RF 쪽 채널 값(RR_CFGCH)을 `ctrl_ch`·`bw_setting` 안에서 직접 쓰고, 따로 `set_channel_rf` 가 없다.
//! 원본: 리눅스 rtw89 `rtw8852a.c`·`phy.c`, Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.
//!
//! 5 GHz·6 GHz·40/80 MHz 는 **만들지 않았다** (마스터님이 "아주 나중으로" 미룸).
//! 하지 않은 것(보고서에 적음): 송신 세기는 `txpwr.rs` 가 채널을 맞춘 뒤(마무리 앞) 쓴다 — 리눅스 `__rtw89_set_channel` 의 `set_channel` → `set_txpwr` → `set_channel_done` 순서,
//! 전송 멈춤/재개(`stop_sch_tx`: 펌웨어가 살아 있으면 H2C 로 하는데 우리는 보내는 일이 없을 때만 채널을 바꾼다), PPDU 상태 보고 끄고 켜기.

use crate::io::{Bus, RegIo};
use crate::phy::{PhyIo, RFREG_MASK};
use crate::regs::*;
use crate::txpwr::TxPlan;

/// 지원하는 채널 번호 (2.4 GHz)
pub const CH_MIN: u8 = 1;
pub const CH_MAX: u8 = 13;

/// `rtw8852a_sco_barker_threshold` / `rtw8852a_sco_cck_threshold` (채널 1~14)
pub(crate) const SCO_BARKER: [u32; 14] = [0x1cfea, 0x1d0e1, 0x1d1d7, 0x1d2cd, 0x1d3c3, 0x1d4b9, 0x1d5b0, 0x1d6a6, 0x1d79c, 0x1d892, 0x1d988, 0x1da7f, 0x1db75, 0x1ddc4];
pub(crate) const SCO_CCK: [u32; 14] = [0x27de3, 0x27f35, 0x28088, 0x281da, 0x2832d, 0x2847f, 0x285d2, 0x28724, 0x28877, 0x289c9, 0x28b1c, 0x28c6e, 0x28dc1, 0x290ed];

/// `rtw8852a_sco_mapping` (2.4 GHz 부분)
pub fn sco_mapping_2g(ch: u8) -> u32 {
    match ch {
        1 => 109,
        2..=6 => 108,
        7..=10 => 107,
        11..=14 => 106,
        _ => 0,
    }
}

/// `rtw8852a_ctrl_sco_cck` (20 MHz: 요소 = 중심 채널 − 1, 14 이상이면 쓰지 않는다)
fn ctrl_sco_cck<B: Bus>(b: &mut B, central: u8) {
    let e = usize::from(central.wrapping_sub(1));
    if e >= 14 {
        return;
    }
    b.pw32_mask(R_RXSCOBC, B_RXSCOBC_TH, SCO_BARKER[e]);
    b.pw32_mask(R_RXSCOCCK, B_RXSCOCCK_TH, SCO_CCK[e]);
}

/// `rtw8852a_set_channel_mac` (20 MHz, 2.4 GHz)
pub fn set_channel_mac<B: Bus>(b: &mut B) {
    b.clr8(R_AX_WMAC_RFMOD, B_AX_WMAC_RFMOD_MASK as u8);
    b.w32(R_AX_TX_SUB_CARRIER_VALUE, 0);
    b.clr8(R_AX_TXRATE_CHK, (B_AX_CHECK_CCK_EN | B_AX_RTS_LIMIT_IN_OFDM6) as u8);
}

/// `rtw8852a_bb_reset_all` (PHY 0)
pub fn bb_reset_all<B: Bus>(b: &mut B) {
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 0);
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, 1);
}

/// `rtw8852a_bb_reset_en` (채널 바꾸기 앞뒤)
pub fn bb_reset_en<B: Bus>(b: &mut B, en: bool) {
    b.pw32_mask(R_RSTB_ASYNC, B_RSTB_ASYNC_ALL, u32::from(en));
}

/// `rtw8852a_tssi_cont_en` 두 경로 (`ctrl_bbrst` 0x58dc/0x78dc, `tssi_trk` 0x5818/0x7818 의 BIT(30)), `rtw8852a_adc_en`, `rtw8852a_dfs_en`
pub fn tssi_adc<B: Bus>(b: &mut B, enable: bool) {
    if enable {
        // 나올 때: adc → dfs → tssi (리눅스 순서)
        b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RST, 0);
        b.pw32_mask(R_UPD_P0, B_UPD_P0_EN, 1);
    } else {
        // 들어갈 때: dfs → tssi → adc
        b.pw32_mask(R_UPD_P0, B_UPD_P0_EN, 0);
    }
    let v = u32::from(!enable);
    for (rst, trk) in [(0x58dcu32, 0x5818u32), (0x78dc, 0x7818)] {
        b.pw32_mask(rst, 1 << 30, v);
        b.pw32_mask(trk, 1 << 30, v);
    }
    if !enable {
        b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RST, 0xf);
    }
}

/// `rtw8852a_spur_elimination` (2.4 GHz: 채널 151·153·155 가 아니므로 끄는 쪽)
fn spur_elimination<B: Bus>(b: &mut B) {
    b.pw32_mask(R_P0_NBIIDX, B_P0_NBIIDX_NOTCH_EN, 0);
    b.pw32_mask(R_P1_NBIIDX, B_P1_NBIIDX_NOTCH_EN, 0);
    b.pw32_mask(R_SEG0CSI_EN, B_SEG0CSI_EN, 0);
}

/// `rtw8852a_ch_setting` (2.4 GHz): RR_CFGCH 읽어 `0x303ff` 를 지우고 채널을 넣어 쓴다. 읽기 실패(`INV_RF_DATA`)면 건너뜀.
fn ch_setting<B: Bus>(b: &mut B, path: usize, ch: u8) {
    let mut v = b.rf_read(path, RR_CFGCH, RFREG_MASK);
    if v == crate::phy::INV_RF_DATA {
        return;
    }
    v &= !0x303ff;
    v |= u32::from(ch);
    b.rf_write(path, RR_CFGCH, RFREG_MASK, v);
}

/// `rtw8852a_bw_setting` (20 MHz)
fn bw_setting<B: Bus>(b: &mut B, path: usize) {
    const ADC_SEL: [u32; 2] = [0x12d0, 0x32d0];
    const WBADC_SEL: [u32; 2] = [0x12ec, 0x32ec];
    let mut v = b.rf_read(path, RR_CFGCH, RFREG_MASK);
    if v == crate::phy::INV_RF_DATA {
        return;
    }
    v &= !((1 << 11) | (1 << 10));
    b.pw32_mask(ADC_SEL[path], 0x6000, 0x0);
    b.pw32_mask(WBADC_SEL[path], 0x30, 0x2);
    v |= (1 << 11) | (1 << 10);
    b.rf_write(path, RR_CFGCH, RFREG_MASK, v);
}

/// `rtw8852a_set_channel_bb` (2.4 GHz, 20 MHz): `ctrl_sco_cck` + `ctrl_ch` + `ctrl_bw` + CCK 켜기 + `spur_elimination` + 채널 번호 + `bb_reset_all`
pub fn set_channel_bb<B: Bus>(b: &mut B, ch: u8) {
    ctrl_sco_cck(b, ch);
    // ---- ctrl_ch (PHY 0, 2.4G): 경로 A, 경로 B (dbcc 끔)
    ch_setting(b, 0, ch);
    b.pw32_mask(R_PATH0_TIA_ERR_G1, B_PATH0_TIA_ERR_G1_SEL, 1);
    ch_setting(b, 1, ch);
    b.pw32_mask(R_P1_MODE, B_P1_MODE_SEL, 1);
    b.pw32_mask(R_FC0_BW, B_FC0_BW_INV, sco_mapping_2g(ch));
    b.pw32_mask(R_BANDEDGE, B_BANDEDGE_EN, 1);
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
    // ---- ctrl_bw (20 MHz)
    b.pw32_mask(R_FC0_BW, B_FC0_BW_SET, 0);
    b.pw32_mask(R_CHBW_MOD, B_CHBW_MOD_SBW, 0);
    b.pw32_mask(R_CHBW_MOD, B_CHBW_MOD_PRICH, 0);
    bw_setting(b, 0);
    bw_setting(b, 1);
    // ---- CCK 켜기 (2.4G)
    b.pw32_mask(R_RXCCA, B_RXCCA_DIS, 0);
    spur_elimination(b);
    // 채널 번호: 8852A 는 8852B 식으로 부호화하지 않고 으뜸 채널 번호를 그대로 쓴다
    b.pw32_mask(R_MAC_PIN_SEL, B_CH_IDX_SEG0, u32::from(ch));
    bb_reset_all(b);
}

/// 채널 바꾸기를 걸음으로 쪼갠 기계 (한 걸음 = 레지스터 수십 번, 끝날 때까지 `step` 을 부른다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChanPhase {
    Idle,
    /// 들어가기: ADC·TSSI·BB 리셋 끄기, 기다림 40 µs
    Enter,
    /// MAC + BB (RF 채널 값도 BB 쪽 `ctrl_ch` 안에서 쓴다)
    Mac,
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
        Self { cur: 0, want: 0, phase: ChanPhase::Idle, steps: 0, plan: TxPlan::SAFE, pwr_ch: 0, pwr_bad: 0, pwr_logged: false, pwr_retry: false }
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
    pub fn step<B: Bus>(&mut self, b: &mut B) -> bool {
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
                set_channel_bb(b, self.want);
                self.phase = ChanPhase::Pwr;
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

/// `rtw89_mac_enable_bb_rf`: BB·RF 기능 켜기 (8852A 는 xtal SI 를 쓰지 않는 일반 형)
pub fn enable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.set8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BBRSTB | B_AX_FEN_BB_GLB_RSTN) as u8);
    b.set32(R_AX_WLRF_CTRL, B_AX_WLRF1_CTRL_7 | B_AX_WLRF1_CTRL_1 | B_AX_WLRF_CTRL_7 | B_AX_WLRF_CTRL_1);
    b.set8(R_AX_PHYREG_SET, PHYREG_SET_ALL_CYCLE as u8);
    Ok(())
}

/// `rtw89_mac_disable_bb_rf`
pub fn disable_bb_rf<B: Bus>(b: &mut B) -> Result<(), crate::pwr::PwrErr> {
    b.clr8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BBRSTB | B_AX_FEN_BB_GLB_RSTN) as u8);
    b.clr32(R_AX_WLRF_CTRL, B_AX_WLRF1_CTRL_7 | B_AX_WLRF1_CTRL_1 | B_AX_WLRF_CTRL_7 | B_AX_WLRF_CTRL_1);
    b.clr8(R_AX_PHYREG_SET, PHYREG_SET_ALL_CYCLE as u8);
    Ok(())
}

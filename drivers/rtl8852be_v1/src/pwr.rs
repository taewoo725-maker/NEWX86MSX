// made in Kim.T.W. 수정일 : 2026-12-19
//! 전원 켜기·끄기 (리눅스 `rtw8852b.c` 의 `rtw8852b_pwr_on_func`·`rtw8852b_pwr_off_func`, `mac.c` 의 `rtw89_mac_power_switch`·xtal SI 읽기 쓰기, `core.c` 의 `rtw89_read_chip_ver`).
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 레지스터 쓰기 순서는 원본 줄 순서 그대로 — `tests` 가 대조한다.

use crate::io::{ffs, Bus, RegIo};
use crate::regs::*;

/// 칩 판 번호 (`enum rtw89_cv`: CAV = 0, CBV = 1, CCV = 2)
pub const CV_CBV: u8 = 1;

/// 실패 코드 (호스트 기록용 — `dev::Rtw89` 의 단계 번호와 따로, 각 함수의 이유)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PwrErr {
    /// 칩이 이미 켜져 있다 (`rtw89_mac_reset_pwr_state_ax` 의 `-EBUSY`)
    AlreadyOn,
    /// 레지스터 기다림 시간 초과 (몇 번째 기다림인지)
    Timeout(u8),
    /// xtal SI 명령이 끝나지 않음
    XtalSi,
}

/// 리눅스 `rtw89_mac_write_xtal_si_ax`: 명령 쓰고 `CMD_POLL` 이 꺼질 때까지 (50 µs 간격, 50 ms)
pub fn xtal_write<B: Bus>(b: &mut B, offset: u8, val: u8, mask: u8) -> Result<(), PwrErr> {
    let v = (u32::from(offset) << ffs(B_AX_WL_XTAL_SI_ADDR_MASK))
        | (u32::from(val) << ffs(B_AX_WL_XTAL_SI_DATA_MASK))
        | (u32::from(mask) << ffs(B_AX_WL_XTAL_SI_BITMASK_MASK))
        | (XTAL_SI_NORMAL_WRITE << ffs(B_AX_WL_XTAL_SI_MODE_MASK))
        | B_AX_WL_XTAL_SI_CMD_POLL;
    b.w32(R_AX_WLAN_XTAL_SI_CTRL, v);
    b.poll32(R_AX_WLAN_XTAL_SI_CTRL, 50, 50_000, |x| x & B_AX_WL_XTAL_SI_CMD_POLL == 0).map_err(|_| PwrErr::XtalSi)?;
    Ok(())
}

/// 리눅스 `rtw89_mac_read_xtal_si_ax`
pub fn xtal_read<B: Bus>(b: &mut B, offset: u8) -> Result<u8, PwrErr> {
    let v = (u32::from(offset) << ffs(B_AX_WL_XTAL_SI_ADDR_MASK))
        | (XTAL_SI_NORMAL_READ << ffs(B_AX_WL_XTAL_SI_MODE_MASK))
        | B_AX_WL_XTAL_SI_CMD_POLL;
    b.w32(R_AX_WLAN_XTAL_SI_CTRL, v);
    let r = b.poll32(R_AX_WLAN_XTAL_SI_CTRL, 50, 50_000, |x| x & B_AX_WL_XTAL_SI_CMD_POLL == 0).map_err(|_| PwrErr::XtalSi)?;
    Ok(((r & B_AX_WL_XTAL_SI_DATA_MASK) >> ffs(B_AX_WL_XTAL_SI_DATA_MASK)) as u8)
}

/// 칩 판 (`rtw89_read_chip_ver`): cv = `R_AX_SYS_CFG1[15:12]`, acv = xtal SI `XTAL_SI_CV` 의 `ACV` 칸 (읽기 실패면 0xFF)
pub fn read_chip_ver<B: Bus>(b: &mut B) -> (u8, u8) {
    let cv = b.get32(R_AX_SYS_CFG1, B_AX_CHIP_VER_MASK) as u8;
    let acv = xtal_read(b, XTAL_SI_CV as u8).map_or(0xFF, |v| ((u32::from(v) & XTAL_SI_ACV_MASK) >> ffs(XTAL_SI_ACV_MASK)) as u8);
    (cv, acv)
}

/// `rtw89_mac_reset_pwr_state_ax`: 이미 켜져 있으면 실패
fn reset_pwr_state<B: Bus>(b: &mut B) -> Result<(), PwrErr> {
    let v = b.get32(R_AX_IC_PWR_STATE, B_AX_WLMAC_PWR_STE_MASK);
    if v == MAC_AX_MAC_ON {
        return Err(PwrErr::AlreadyOn);
    }
    Ok(())
}

/// 효용: `rtw8852b_pwr_sps_dig_off` (RFE 5 면 값이 다르다)
fn sps_dig_off<B: Bus>(b: &mut B, rfe_type: u8) {
    if rfe_type == 0x5 {
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_C1_L1_MASK, 0x1);
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_C2_L1_MASK, 0x1);
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_C3_L1_MASK, 0x2);
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_R1_L1_MASK, 0x1);
    } else {
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_C1_L1_MASK, 0x1);
        b.mask32(R_AX_SPS_DIG_OFF_CTRL0, B_AX_C3_L1_MASK, 0x3);
    }
}

/// 전원 켜기에 필요한 값 (처음 켤 때는 efuse 를 아직 못 읽어 `efuse_valid` = false)
#[derive(Clone, Copy, Default)]
pub struct PwrCtx {
    pub rfe_type: u8,
    pub efuse_valid: bool,
    pub power_k_valid: bool,
    /// 칩 판 (0 = CAV, 1 = CBV, 2 = CCV)
    pub cv: u8,
}

/// `rtw89_mac_power_switch(on)` + `rtw8852b_pwr_on_func`. 성공하면 `POWERON` 상태.
pub fn pwr_on<B: Bus>(b: &mut B, c: &PwrCtx) -> Result<(), PwrErr> {
    reset_pwr_state(b)?;
    // --- rtw8852b_pwr_on_func
    b.w16(R_AX_SPS_ANA_ON_CTRL2, RTL8852B_DEFAULT_SPS_ANA as u16);
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_AFSM_WLSUS_EN | B_AX_AFSM_PCIE_SUS_EN);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_DIS_WLBT_PDNSUSEN_SOPC);
    b.set32(R_AX_WLLPS_CTRL, B_AX_DIS_WLBT_LPSEN_LOPC);
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_APDM_HPDN);
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_APFM_SWLPS);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_RDY_SYSPWR != 0).map_err(|_| PwrErr::Timeout(1))?;
    b.set32(R_AX_AFE_LDO_CTRL, B_AX_AON_OFF_PC_EN);
    b.poll32(R_AX_AFE_LDO_CTRL, 1000, 20_000, |v| v & B_AX_AON_OFF_PC_EN != 0).map_err(|_| PwrErr::Timeout(2))?;
    sps_dig_off(b, c.rfe_type);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_EN_WLON);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFN_ONMAC);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_APFN_ONMAC == 0).map_err(|_| PwrErr::Timeout(3))?;
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr32(R_AX_SYS_SDIO_CTRL, B_AX_PCIE_CALIB_EN_V1); // PCIe 만
    b.set32(R_AX_SYS_ADIE_PAD_PWR_CTRL, B_AX_SYM_PADPDN_WL_PTA_1P3);
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_GND_SHDN_WL as u8, XTAL_SI_GND_SHDN_WL as u8)?;
    b.set32(R_AX_SYS_ADIE_PAD_PWR_CTRL, B_AX_SYM_PADPDN_WL_RFC_1P3);
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_SHDN_WL as u8, XTAL_SI_SHDN_WL as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_OFF_WEI as u8, XTAL_SI_OFF_WEI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_OFF_EI as u8, XTAL_SI_OFF_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_RFC2RF as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_PON_WEI as u8, XTAL_SI_PON_WEI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_PON_EI as u8, XTAL_SI_PON_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_SRAM2RFC as u8)?;
    xtal_write(b, XTAL_SI_SRAM_CTRL as u8, 0, XTAL_SI_SRAM_DIS as u8)?;
    xtal_write(b, XTAL_SI_XTAL_XMD_2 as u8, 0, XTAL_SI_LDO_LPS as u8)?;
    xtal_write(b, XTAL_SI_XTAL_XMD_4 as u8, 0, XTAL_SI_LPS_CAP as u8)?;
    b.set32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
    b.set32(R_AX_SYS_ISO_CTRL, B_AX_ISO_EB2CORE);
    b.clr32(R_AX_SYS_ISO_CTRL, B_AX_PWC_EV2EF_B15);
    b.delay_us(1000);
    b.clr32(R_AX_SYS_ISO_CTRL, B_AX_PWC_EV2EF_B14);
    b.clr32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
    if c.efuse_valid && !c.power_k_valid {
        b.mask32(R_AX_SPS_DIG_ON_CTRL0, B_AX_VOL_L1_MASK, 0x9);
        b.mask32(R_AX_SPS_DIG_ON_CTRL0, B_AX_VREFPFM_L_MASK, 0xA);
        if c.cv == CV_CBV {
            b.set32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
            b.mask16(R_AX_HCI_LDO_CTRL, B_AX_R_AX_VADJ_MASK, 0xA);
            b.clr32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
        }
    }
    b.set32(
        R_AX_DMAC_FUNC_EN,
        B_AX_MAC_FUNC_EN
            | B_AX_DMAC_FUNC_EN
            | B_AX_MPDU_PROC_EN
            | B_AX_WD_RLS_EN
            | B_AX_DLE_WDE_EN
            | B_AX_TXPKT_CTRL_EN
            | B_AX_STA_SCH_EN
            | B_AX_DLE_PLE_EN
            | B_AX_PKT_BUF_EN
            | B_AX_DMAC_TBL_EN
            | B_AX_PKT_IN_EN
            | B_AX_DLE_CPUIO_EN
            | B_AX_DISPATCHER_EN
            | B_AX_BBRPT_EN
            | B_AX_MAC_SEC_EN
            | B_AX_DMACREG_GCKEN,
    );
    b.set32(
        R_AX_CMAC_FUNC_EN,
        B_AX_CMAC_EN
            | B_AX_CMAC_TXEN
            | B_AX_CMAC_RXEN
            | B_AX_FORCE_CMACREG_GCKEN
            | B_AX_PHYINTF_EN
            | B_AX_CMAC_DMA_EN
            | B_AX_PTCLTOP_EN
            | B_AX_SCHEDULER_EN
            | B_AX_TMAC_EN
            | B_AX_RMAC_EN,
    );
    b.mask32(R_AX_EECS_EESK_FUNC_SEL, B_AX_PINMUX_EESK_FUNC_SEL_MASK, PINMUX_EESK_FUNC_SEL_BT_LOG);
    // --- power_switch(on) 끝: scoreboard·AON 인터럽트는 1단계에서는 안 만진다 (리눅스는 BT 공존용 / 인터럽트 안 씀)
    Ok(())
}

/// `rtw8852b_pwr_off_func` (PCIe). 호스트가 끌 때 쓴다.
pub fn pwr_off<B: Bus>(b: &mut B) -> Result<(), PwrErr> {
    b.w16(R_AX_SPS_ANA_ON_CTRL2, RTL8852B_DEFAULT_SPS_ANA as u16);
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_RFC2RF as u8, XTAL_SI_RFC2RF as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_OFF_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_OFF_WEI as u8)?;
    xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, 0, XTAL_SI_RF00 as u8)?;
    xtal_write(b, XTAL_SI_WL_RFC_S1 as u8, 0, XTAL_SI_RF10 as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_SRAM2RFC as u8, XTAL_SI_SRAM2RFC as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_PON_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_PON_WEI as u8)?;
    b.set32(R_AX_SYS_PW_CTRL, B_AX_EN_WLON);
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BB_GLB_RSTN | B_AX_FEN_BBRSTB) as u8);
    b.clr32(R_AX_SYS_ADIE_PAD_PWR_CTRL, B_AX_SYM_PADPDN_WL_RFC_1P3);
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_SHDN_WL as u8)?;
    b.clr32(R_AX_SYS_ADIE_PAD_PWR_CTRL, B_AX_SYM_PADPDN_WL_PTA_1P3);
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_GND_SHDN_WL as u8)?;
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFM_OFFMAC);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_APFM_OFFMAC == 0).map_err(|_| PwrErr::Timeout(4))?;
    b.w32(R_AX_WLLPS_CTRL, SW_LPS_OPTION);
    b.set32(R_AX_SYS_SWR_CTRL1, B_AX_SYM_CTRL_SPS_PWMFREQ);
    b.mask32(R_AX_SPS_DIG_ON_CTRL0, B_AX_REG_ZCDC_H_MASK, 0x3);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFM_SWLPS);
    Ok(())
}

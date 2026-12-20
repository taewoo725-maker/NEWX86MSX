// made in Kim.T.W. 수정일 : 2026-12-20
//! 전원 켜기·끄기 (리눅스 `rtw8851b.c` 의 `rtw8851b_pwr_on_func`·`rtw8851b_pwr_off_func`, `mac.c` 의 `rtw89_mac_power_switch`·xtal SI 읽기 쓰기, `core.c` 의 `rtw89_read_chip_ver`, `efuse.c` 의 `rtw89_read_efuse_ver`).
//! 원본: Copyright(c) 2022-2023 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 레지스터 쓰기 순서는 원본 줄 순서 그대로 — `tests` 가 대조한다.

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

/// 전원 켜기에 필요한 값
#[derive(Clone, Copy, Default)]
pub struct PwrCtx {
    /// 칩 판 (0 = CAV, 1 = CBV, 2 = CCV). CAV 이면 켠 뒤 efuse 의 판 칸을 읽어 바꾼다 (`rtw89_read_efuse_ver`) — 켠 뒤 이 값이 바뀔 수 있다.
    pub cv: u8,
}

/// 칩 판 0 (`CHIP_CAV`)
pub const CV_CAV: u8 = 0;
/// efuse 의 판 칸 (`EF_FV_OFSET`), 판 비트 (`EF_CV_MASK` = [7:4]), 못 읽음 표지 (`EF_CV_INV`)
pub const EF_FV_OFSET: usize = 0x5EA;
pub const EF_CV_INV: u8 = 15;

/// `rtw89_read_efuse_ver`: 물리 efuse 한 칸에서 판을 읽는다. 읽기 실패나 `EF_CV_INV` 면 `None`.
pub fn read_efuse_ver<B: Bus>(b: &mut B) -> Option<u8> {
    crate::efuse::ddv_enable(b, 0);
    let r = crate::efuse::ddv_read(b, EF_FV_OFSET);
    crate::efuse::ddv_disable(b, 0);
    let v = r.ok()?;
    let ecv = v >> 4;
    if ecv == EF_CV_INV {
        None
    } else {
        Some(ecv)
    }
}

/// `rtw89_mac_power_switch(on)` + `rtw8851b_pwr_on_func` (PCIe). 성공하면 `POWERON` 상태. 판이 CAV 였다면 `c.cv` 를 efuse 의 판으로 바꾼다.
pub fn pwr_on<B: Bus>(b: &mut B, c: &mut PwrCtx) -> Result<(), PwrErr> {
    reset_pwr_state(b)?;
    // --- rtw8851b_pwr_on_func
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_AFSM_WLSUS_EN | B_AX_AFSM_PCIE_SUS_EN);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_DIS_WLBT_PDNSUSEN_SOPC);
    b.set32(R_AX_WLLPS_CTRL, B_AX_DIS_WLBT_LPSEN_LOPC);
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_APDM_HPDN);
    b.clr32(R_AX_SYS_PW_CTRL, B_AX_APFM_SWLPS);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_RDY_SYSPWR != 0).map_err(|_| PwrErr::Timeout(1))?;
    b.set32(R_AX_SYS_PW_CTRL, B_AX_EN_WLON);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFN_ONMAC);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_APFN_ONMAC == 0).map_err(|_| PwrErr::Timeout(2))?;
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.set8(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN as u8);
    b.clr32(R_AX_SYS_SDIO_CTRL, B_AX_PCIE_CALIB_EN_V1); // PCIe 만
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_OFF_WEI as u8, XTAL_SI_OFF_WEI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_OFF_EI as u8, XTAL_SI_OFF_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_RFC2RF as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_PON_WEI as u8, XTAL_SI_PON_WEI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_PON_EI as u8, XTAL_SI_PON_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_SRAM2RFC as u8)?;
    xtal_write(b, XTAL_SI_SRAM_CTRL as u8, 0, XTAL_SI_SRAM_DIS as u8)?;
    xtal_write(b, XTAL_SI_XTAL_XMD_2 as u8, 0, XTAL_SI_LDO_LPS as u8)?;
    xtal_write(b, XTAL_SI_XTAL_XMD_4 as u8, 0, XTAL_SI_LPS_CAP as u8)?;
    xtal_write(b, XTAL_SI_XTAL_DRV as u8, 0, XTAL_SI_DRV_LATCH as u8)?;
    b.set32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
    b.set32(R_AX_SYS_ISO_CTRL, B_AX_ISO_EB2CORE);
    b.clr32(R_AX_SYS_ISO_CTRL, B_AX_PWC_EV2EF_B15);
    b.delay_us(1000);
    b.clr32(R_AX_SYS_ISO_CTRL, B_AX_PWC_EV2EF_B14);
    b.clr32(R_AX_PMC_DBG_CTRL2, B_AX_SYSON_DIS_PMCR_AX_WRMSK);
    b.set32(R_AX_GPIO0_16_EECS_EESK_LED1_PULL_LOW_EN, B_AX_GPIO10_PULL_LOW_EN | B_AX_GPIO16_PULL_LOW_EN_V1); // PCIe 만
    if c.cv == CV_CAV {
        c.cv = read_efuse_ver(b).unwrap_or(c.cv);
    }
    b.clr32(R_AX_WLAN_XTAL_SI_CONFIG, B_AX_XTAL_SI_ADDR_NOT_CHK);
    if c.cv != CV_CAV {
        b.set32(R_AX_SPSLDO_ON_CTRL1, B_AX_FPWMDELAY);
        b.set32(R_AX_SPSANA_ON_CTRL1, B_AX_FPWMDELAY);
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

/// `rtw8851b_pwr_off_func` (PCIe). 호스트가 끌 때 쓴다.
pub fn pwr_off<B: Bus>(b: &mut B, cv: u8) -> Result<(), PwrErr> {
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_RFC2RF as u8, XTAL_SI_RFC2RF as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_OFF_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_OFF_WEI as u8)?;
    xtal_write(b, XTAL_SI_WL_RFC_S0 as u8, 0, XTAL_SI_RF00 as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, XTAL_SI_SRAM2RFC as u8, XTAL_SI_SRAM2RFC as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_PON_EI as u8)?;
    xtal_write(b, XTAL_SI_ANAPAR_WL as u8, 0, XTAL_SI_PON_WEI as u8)?;
    b.set32(R_AX_WLAN_XTAL_SI_CONFIG, B_AX_XTAL_SI_ADDR_NOT_CHK);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_EN_WLON);
    b.clr32(R_AX_WLRF_CTRL, B_AX_AFC_AFEDIG);
    b.clr8(R_AX_SYS_FUNC_EN, (B_AX_FEN_BB_GLB_RSTN | B_AX_FEN_BBRSTB) as u8);
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFM_OFFMAC);
    b.poll32(R_AX_SYS_PW_CTRL, 1000, 20_000, |v| v & B_AX_APFM_OFFMAC == 0).map_err(|_| PwrErr::Timeout(3))?;
    b.w32(R_AX_WLLPS_CTRL, SW_LPS_OPTION);
    if cv == CV_CAV {
        // `rtw8851b_patch_swr_pfm2pwm`
        b.set32(R_AX_SYS_PW_CTRL, B_AX_SOP_PWMM_DSWR);
        b.set32(R_AX_SYS_PW_CTRL, B_AX_SOP_ASWRM);
        b.set32(R_AX_WLLPS_CTRL, B_AX_LPSOP_DSWRM);
        b.set32(R_AX_WLLPS_CTRL, B_AX_LPSOP_ASWRM);
    } else {
        b.set32(R_AX_SPSLDO_ON_CTRL1, B_AX_FPWMDELAY);
        b.set32(R_AX_SPSANA_ON_CTRL1, B_AX_FPWMDELAY);
    }
    b.set32(R_AX_SYS_PW_CTRL, B_AX_APFM_SWLPS);
    Ok(())
}

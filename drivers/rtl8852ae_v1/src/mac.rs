// made in Kim.T.W. 수정일 : 2026-12-20
//! MAC 처음 설정 중 펌웨어 올리기 앞 단계 (리눅스 `mac.c`: `rtw89_mac_dmac_pre_init`, `rtw89_mac_dle_init`(DLFW), `rtw89_mac_hfc_init`(H2C 만),
//! `rtw89_mac_enable_cpu_ax`, `rtw89_mac_disable_cpu_ax`, `rtw89_fwdl_check_path_ready_ax`, `rtw89_fw_get_rdy_ax`).
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).

use crate::io::{Bus, RegIo};
use crate::regs::*;
use crate::tables::*;

/// `RTW89_FWDL_INITIAL_STATE`
const ST_INITIAL: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacErr {
    /// DMAC 가 꺼져 있다 (`check_mac_en` 의 `-EFAULT`)
    MacOff,
    /// DLE 크기 합이 맞지 않음
    DleSize,
    /// DLE 준비 기다림 시간 초과 (0 = WDE, 1 = PLE)
    DleRdy(u8),
    /// WCPU 가 이미 켜져 있다
    CpuOn,
}

/// 리눅스 `rtw89_mac_check_mac_en_ax(DMAC)`
fn check_dmac_en<B: Bus>(b: &mut B) -> Result<(), MacErr> {
    let r = b.r32(R_AX_DMAC_FUNC_EN);
    let want = B_AX_MAC_FUNC_EN | B_AX_DMAC_FUNC_EN;
    if r == RTW89_R32_EA || r == RTW89_R32_DEAD || r & want != want {
        return Err(MacErr::MacOff);
    }
    Ok(())
}

/// `rtw89_mac_ctrl_hci_dma_trx`
pub fn ctrl_hci_dma_trx<B: Bus>(b: &mut B, enable: bool) {
    if enable {
        b.set32(R_AX_HCI_FUNC_EN, B_AX_HCI_TXDMA_EN | B_AX_HCI_RXDMA_EN);
    } else {
        b.clr32(R_AX_HCI_FUNC_EN, B_AX_HCI_TXDMA_EN | B_AX_HCI_RXDMA_EN);
    }
}

fn dle_func_en<B: Bus>(b: &mut B, en: bool) {
    if en {
        b.set32(R_AX_DMAC_FUNC_EN, B_AX_DLE_WDE_EN | B_AX_DLE_PLE_EN);
    } else {
        b.clr32(R_AX_DMAC_FUNC_EN, B_AX_DLE_WDE_EN | B_AX_DLE_PLE_EN);
    }
}

fn set_quota<B: Bus>(b: &mut B, reg: u32, min: u16, max: u16, min_mask: u32, max_mask: u32) {
    let v = (u32::from(min) << ffs_(min_mask)) & min_mask | (u32::from(max) << ffs_(max_mask)) & max_mask;
    b.w32(reg, v);
}

const fn ffs_(m: u32) -> u32 {
    m.trailing_zeros()
}

/// `rtw89_mac_dle_init(RTW89_QTA_DLFW, SCC)`
pub fn dle_init_dlfw<B: Bus>(b: &mut B) -> Result<(), MacErr> {
    check_dmac_en(b)?;
    let (w, p) = (WDE_SIZE4, PLE_SIZE4);
    if w.pge * (w.lnk + w.unlnk) + p.pge * (p.lnk + p.unlnk) != FIFO_SIZE {
        return Err(MacErr::DleSize);
    }
    dle_func_en(b, false);
    // dle_clk_en_ax(true): 8852A 도 WDE·PLE 클럭만 (AXIDMA 클럭은 8851B 만)
    b.set32(R_AX_DMAC_CLK_EN, B_AX_DLE_WDE_CLK_EN | B_AX_DLE_PLE_CLK_EN);
    // dle_mix_cfg_ax
    let mut v = b.r32(R_AX_WDE_PKTBUF_CFG);
    v = (v & !B_AX_WDE_PAGE_SEL_MASK) | (S_AX_WDE_PAGE_SEL_64 << ffs_(B_AX_WDE_PAGE_SEL_MASK) & B_AX_WDE_PAGE_SEL_MASK);
    v = (v & !B_AX_WDE_START_BOUND_MASK) | (0 << ffs_(B_AX_WDE_START_BOUND_MASK) & B_AX_WDE_START_BOUND_MASK);
    v = (v & !B_AX_WDE_FREE_PAGE_NUM_MASK) | (w.lnk << ffs_(B_AX_WDE_FREE_PAGE_NUM_MASK) & B_AX_WDE_FREE_PAGE_NUM_MASK);
    b.w32(R_AX_WDE_PKTBUF_CFG, v);
    let bound = (w.lnk + w.unlnk) * w.pge / DLE_BOUND_UNIT;
    let mut v = b.r32(R_AX_PLE_PKTBUF_CFG);
    v = (v & !B_AX_PLE_PAGE_SEL_MASK) | (S_AX_PLE_PAGE_SEL_128 << ffs_(B_AX_PLE_PAGE_SEL_MASK) & B_AX_PLE_PAGE_SEL_MASK);
    v = (v & !B_AX_PLE_START_BOUND_MASK) | (bound << ffs_(B_AX_PLE_START_BOUND_MASK) & B_AX_PLE_START_BOUND_MASK);
    v = (v & !B_AX_PLE_FREE_PAGE_NUM_MASK) | (p.lnk << ffs_(B_AX_PLE_FREE_PAGE_NUM_MASK) & B_AX_PLE_FREE_PAGE_NUM_MASK);
    b.w32(R_AX_PLE_PKTBUF_CFG, v);
    // dle_quota_cfg: WDE (min = wde_qt4, 1번 min 은 SCC 모양 wde_qt0.wcpu), PLE (ple_qt13)
    let q = WDE_QT4;
    let (mn, mx) = (B_AX_WDE_MIN_SIZE_MASK, B_AX_WDE_MAX_SIZE_MASK);
    set_quota(b, R_AX_WDE_QTA0_CFG, q.hif, q.hif, mn, mx);
    set_quota(b, R_AX_WDE_QTA1_CFG, WDE_QT0_WCPU, q.wcpu, mn, mx);
    set_quota(b, R_AX_WDE_QTA3_CFG, q.pkt_in, q.pkt_in, mn, mx);
    set_quota(b, R_AX_WDE_QTA4_CFG, q.cpu_io, q.cpu_io, mn, mx);
    let (mn, mx) = (B_AX_PLE_MIN_SIZE_MASK, B_AX_PLE_MAX_SIZE_MASK);
    let regs = [
        R_AX_PLE_QTA0_CFG,
        R_AX_PLE_QTA1_CFG,
        R_AX_PLE_QTA2_CFG,
        R_AX_PLE_QTA3_CFG,
        R_AX_PLE_QTA4_CFG,
        R_AX_PLE_QTA5_CFG,
        R_AX_PLE_QTA6_CFG,
        R_AX_PLE_QTA7_CFG,
        R_AX_PLE_QTA8_CFG,
        R_AX_PLE_QTA9_CFG,
        R_AX_PLE_QTA10_CFG,
    ];
    for (i, r) in regs.iter().enumerate() {
        set_quota(b, *r, PLE_QT13[i], PLE_QT13[i], mn, mx);
    }
    dle_func_en(b, true);
    b.poll32(R_AX_WDE_INI_STATUS, 1, 2000, |v| v & WDE_MGN_INI_RDY == WDE_MGN_INI_RDY).map_err(|_| MacErr::DleRdy(0))?;
    b.poll32(R_AX_PLE_INI_STATUS, 1, 2000, |v| v & PLE_MGN_INI_RDY == PLE_MGN_INI_RDY).map_err(|_| MacErr::DleRdy(1))?;
    Ok(())
}

fn hfc_func_en<B: Bus>(b: &mut B, en: bool, h2c_en: bool) {
    let mut v = b.r32(R_AX_HCI_FC_CTRL);
    v = if en { v | B_AX_HCI_FC_EN } else { v & !B_AX_HCI_FC_EN };
    v = if h2c_en { v | B_AX_HCI_FC_CH12_EN } else { v & !B_AX_HCI_FC_CH12_EN };
    b.w32(R_AX_HCI_FC_CTRL, v);
}

/// `rtw89_mac_hfc_init(reset = true, en = false, h2c_en = true)`: H2C 길만 연다
pub fn hfc_init_h2c<B: Bus>(b: &mut B) -> Result<(), MacErr> {
    check_dmac_en(b)?;
    hfc_func_en(b, false, false);
    // hfc_h2c_cfg_ax
    b.w32(R_AX_CH_PAGE_CTRL, (HFC_H2C_PREC << ffs_(B_AX_PREC_PAGE_CH12_MASK)) & B_AX_PREC_PAGE_CH12_MASK);
    b.mask32(R_AX_HCI_FC_CTRL, B_AX_HCI_FC_CH12_FULL_COND_MASK, HFC_H2C_FULL_COND);
    hfc_func_en(b, false, true);
    Ok(())
}

/// `rtw89_mac_dmac_pre_init`: hci_func_en, dmac_func_pre_en, DLE(DLFW), HFC(H2C)
pub fn dmac_pre_init<B: Bus>(b: &mut B) -> Result<(), MacErr> {
    b.w32(R_AX_DMAC_FUNC_EN, B_AX_MAC_FUNC_EN | B_AX_DMAC_FUNC_EN | B_AX_DISPATCHER_EN | B_AX_PKT_BUF_EN);
    b.w32(R_AX_DMAC_CLK_EN, B_AX_DISPATCHER_CLK_EN);
    dle_init_dlfw(b)?;
    hfc_init_h2c(b)
}

/// `rtw89_mac_mem_write` (CPU 지역 메모리, `RTW89_MAC_MEM_CPU_LOCAL`): 간접 창에 주소를 넣고 값을 쓴다
fn mem_write_cpu_local<B: Bus>(b: &mut B, offset: u32, val: u32) {
    b.w32(R_AX_FILTER_MODEL_ADDR, CPU_LOCAL_BASE_ADDR + offset);
    b.w32(R_AX_INDIR_ACCESS_ENTRY, val);
}

fn mem_read_cpu_local<B: Bus>(b: &mut B, offset: u32) -> u32 {
    b.w32(R_AX_FILTER_MODEL_ADDR, CPU_LOCAL_BASE_ADDR + offset);
    b.r32(R_AX_INDIR_ACCESS_ENTRY)
}

/// `rtw89_disable_fw_watchdog` (8852A: 8852B 의 `APB_WRAP_EN` 이 아니라 CPU 지역 메모리의 WDT 레지스터로 끈다)
fn disable_fw_watchdog<B: Bus>(b: &mut B) {
    mem_write_cpu_local(b, R_AX_WDT_CTRL, WDT_CTRL_ALL_DIS);
    let mut v = mem_read_cpu_local(b, R_AX_WDT_STATUS);
    v |= B_AX_FS_WDT_INT;
    v &= !B_AX_FS_WDT_INT_MSK;
    mem_write_cpu_local(b, R_AX_WDT_STATUS, v);
}

/// `rtw89_mac_disable_cpu_ax`
pub fn disable_cpu<B: Bus>(b: &mut B) {
    b.clr32(R_AX_PLATFORM_ENABLE, B_AX_WCPU_EN);
    b.clr32(R_AX_WCPU_FW_CTRL, B_AX_WCPU_FWDL_EN | B_AX_H2C_PATH_RDY | B_AX_FWDL_PATH_RDY);
    b.clr32(R_AX_SYS_CLK_CTRL, B_AX_CPU_CLK_EN);
    disable_fw_watchdog(b);
    b.clr32(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN);
    b.set32(R_AX_PLATFORM_ENABLE, B_AX_PLATFORM_EN);
}

/// `rtw89_mac_enable_cpu_ax(boot_reason = 0, dlfw = true)`
pub fn enable_cpu_dlfw<B: Bus>(b: &mut B) -> Result<(), MacErr> {
    if b.r32(R_AX_PLATFORM_ENABLE) & B_AX_WCPU_EN != 0 {
        return Err(MacErr::CpuOn);
    }
    b.w32(R_AX_UDM1, 0);
    b.w32(R_AX_UDM2, 0);
    b.w32(R_AX_HALT_H2C_CTRL, 0);
    b.w32(R_AX_HALT_C2H_CTRL, 0);
    b.w32(R_AX_HALT_H2C, 0);
    b.w32(R_AX_HALT_C2H, 0);
    b.set32(R_AX_SYS_CLK_CTRL, B_AX_CPU_CLK_EN);
    let mut v = b.r32(R_AX_WCPU_FW_CTRL);
    v &= !(B_AX_WCPU_FWDL_EN | B_AX_H2C_PATH_RDY | B_AX_FWDL_PATH_RDY);
    v = (v & !B_AX_WCPU_FWDL_STS_MASK) | ((ST_INITIAL << ffs_(B_AX_WCPU_FWDL_STS_MASK)) & B_AX_WCPU_FWDL_STS_MASK);
    v |= B_AX_WCPU_FWDL_EN;
    b.w32(R_AX_WCPU_FW_CTRL, v);
    // (SEC_CTRL 의 IDMEM 크기 설정은 8852B 계열(`rtw89_is_rtl885xb`)만 — 8852A 는 없음)
    b.mask16(R_AX_BOOT_REASON, B_AX_BOOT_REASON_MASK, 0);
    b.set32(R_AX_PLATFORM_ENABLE, B_AX_WCPU_EN);
    Ok(())
}

/// `rtw89_fw_get_rdy_ax`: 펌웨어 올리기 상태 (0..7)
pub fn fwdl_status<B: Bus>(b: &mut B) -> u8 {
    ((u32::from(b.r8(R_AX_WCPU_FW_CTRL)) & B_AX_WCPU_FWDL_STS_MASK) >> ffs_(B_AX_WCPU_FWDL_STS_MASK)) as u8
}

/// `rtw89_fwdl_check_path_ready_ax` 의 한 번 읽기 (기다림은 호출하는 쪽이 마감 시각으로)
pub fn fwdl_path_ready<B: Bus>(b: &mut B, h2c_path: bool) -> bool {
    let check = if h2c_path { B_AX_H2C_PATH_RDY } else { B_AX_FWDL_PATH_RDY } as u8;
    b.r8(R_AX_WCPU_FW_CTRL) & check != 0
}

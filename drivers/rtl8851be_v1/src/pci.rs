// made in Kim.T.W. 수정일 : 2026-12-20
//! PCIe 쪽: 처음 설정(`rtw89_pci_ops_mac_pre_init_ax`), TX/RX BD 링(`rtw89_pci_reset_trx_rings`), H2C 보내기(`rtw89_pci_fwcmd_submit`), MDIO·DBI.
//! 원본: 리눅스 rtw89 `pci.c`·`pci.h`·`core.c`(`rtw89_core_fill_txdesc`), Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).
//!
//! 1단계는 **H2C 길(FWCMD 채널 12) 하나만** 쓴다. 나머지 TX 채널은 링 레지스터만 리눅스처럼 넣어 두고 `TX_STOP1_MASK_V1` 로 멈춰 둔다.
//! 받기 링은 리눅스는 256칸·큰 버퍼지만 여기서는 32칸·2 KiB 로 줄였다 (1단계는 펌웨어 쪽 C2H 몇 개만 받는다) — **실기에서 확인 전**.

use crate::io::{ffs as ffs_, Bus, RegIo};
use crate::regs::*;

/// TX BD 칸 수 (`RTW89_PCI_TXBD_NUM_MAX`)
pub const TXBD_NUM: usize = 256;
/// RX BD 칸 수 (리눅스 256 → 32) 와 버퍼 크기
pub const RXBD_NUM: usize = 32;
pub const RX_BUF: usize = 2048;
/// DMA 영역 배치 (바이트 오프셋). TX 링 7개 × 0x800, RX 링 2개, RX 버퍼, TX 꾸러미 칸 16개 × 0x1000
pub const OFF_TXBD: usize = 0;
pub const OFF_RXBD: usize = 0x4000;
pub const OFF_RXBUF: usize = 0x8000;
pub const OFF_TXPKT: usize = 0x30000;
pub const TXPKT_SLOTS: usize = 16;
pub const TXPKT_SLOT_SIZE: usize = 0x1000;
/// 데이터 길(3단계): 채널마다 WD 쪽 16칸 × 128 B (몸통 24 + 정보 24 + 쓰기 정보 8 + 주소 정보 8), 프레임 쪽 16칸 × 2 KiB
pub const OFF_WD: usize = OFF_TXPKT + TXPKT_SLOTS * TXPKT_SLOT_SIZE;
pub const WD_SLOTS: usize = 16;
pub const WD_SLOT_SIZE: usize = 128;
pub const OFF_TXFR: usize = OFF_WD + 2 * WD_SLOTS * WD_SLOT_SIZE;
pub const TXFR_SLOT_SIZE: usize = 2048;
/// 필요한 DMA 영역 크기
pub const DMA_NEED: usize = OFF_TXFR + 2 * WD_SLOTS * TXFR_SLOT_SIZE;
/// TX 서술자 몸통(`struct rtw89_txwd_body`) 크기
pub const TXWD_BODY: usize = 24;

/// TX 채널 하나의 레지스터 (`DEF_TXCHADDRS`)
pub(crate) struct TxCh {
    pub(crate) num: u32,
    pub(crate) idx: u32,
    pub(crate) bdram: u32,
    pub(crate) desa_l: u32,
    /// BD RAM (시작, 최대, 최소) — `rtw89_bd_ram_table_single`
    ram: (u32, u32, u32),
}

/// 8852B 가 쓰는 TX 채널 (`tx_dma_ch_mask` 로 ACH4~7·CH10·CH11 은 뺌), 리눅스 채널 번호 순서
pub(crate) const TXCHS: [TxCh; 7] = [
    TxCh { num: R_AX_ACH0_TXBD_NUM, idx: R_AX_ACH0_TXBD_IDX, bdram: R_AX_ACH0_BDRAM_CTRL, desa_l: R_AX_ACH0_TXBD_DESA_L, ram: (0, 5, 2) },
    TxCh { num: R_AX_ACH1_TXBD_NUM, idx: R_AX_ACH1_TXBD_IDX, bdram: R_AX_ACH1_BDRAM_CTRL, desa_l: R_AX_ACH1_TXBD_DESA_L, ram: (5, 5, 2) },
    TxCh { num: R_AX_ACH2_TXBD_NUM, idx: R_AX_ACH2_TXBD_IDX, bdram: R_AX_ACH2_BDRAM_CTRL, desa_l: R_AX_ACH2_TXBD_DESA_L, ram: (10, 5, 2) },
    TxCh { num: R_AX_ACH3_TXBD_NUM, idx: R_AX_ACH3_TXBD_IDX, bdram: R_AX_ACH3_BDRAM_CTRL, desa_l: R_AX_ACH3_TXBD_DESA_L, ram: (15, 5, 2) },
    TxCh { num: R_AX_CH8_TXBD_NUM, idx: R_AX_CH8_TXBD_IDX, bdram: R_AX_CH8_BDRAM_CTRL, desa_l: R_AX_CH8_TXBD_DESA_L, ram: (20, 4, 1) },
    TxCh { num: R_AX_CH9_TXBD_NUM, idx: R_AX_CH9_TXBD_IDX, bdram: R_AX_CH9_BDRAM_CTRL, desa_l: R_AX_CH9_TXBD_DESA_L, ram: (24, 4, 1) },
    TxCh { num: R_AX_CH12_TXBD_NUM, idx: R_AX_CH12_TXBD_IDX, bdram: R_AX_CH12_BDRAM_CTRL, desa_l: R_AX_CH12_TXBD_DESA_L, ram: (28, 4, 1) },
];
/// FWCMD 채널은 위 표의 마지막
pub(crate) const FWCMD_RING: usize = 6;
/// RX 링 (RXQ, RPQ): num, idx, desa_l
pub(crate) const RXCHS: [(u32, u32, u32); 2] = [(R_AX_RXQ_RXBD_NUM, R_AX_RXQ_RXBD_IDX, R_AX_RXQ_RXBD_DESA_L), (R_AX_RPQ_RXBD_NUM, R_AX_RPQ_RXBD_IDX, R_AX_RPQ_RXBD_DESA_L)];

/// PCIe 쪽 실패
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PciErr {
    Mdio,
    Dbi,
    PhyRate,
    DmaBusy,
    BdramReset,
    /// DMA 영역이 모자람
    NoDma,
    /// 보낼 칸이 없음 (곧 비니 다음에 다시)
    Full,
}

/// 리눅스 enum 값 (`pci.h`): 보내기 버스트 2048B = 7, 받기 버스트 128B = 3, WD 간격 256NS = 1, 태그 8개 = 7, LBC 타이머 2MS = 8
pub(crate) const MAC_AX_TX_BURST_2048B: u32 = 7;
pub(crate) const MAC_AX_RX_BURST_128B: u32 = 3;
pub(crate) const MAC_AX_WD_DMA_INTVL_256NS: u32 = 1;
pub(crate) const MAC_AX_TAG_NUM_8: u32 = 7;
pub(crate) const MAC_AX_LBC_TMR_2MS: u32 = 8;

const GEN1: u8 = 0;
const GEN2: u8 = 1;
/// `rtw89_pci_check_mdio` 의 `PCIE_PHY_GEN*` 번호 (주소 창 고르기)
fn mdio_phy_addr(addr: u8, speed: u8) -> Option<u32> {
    Some(match (speed, addr < 0x20) {
        (GEN1, true) => MDIO_PG0_G1,
        (GEN1, false) => MDIO_PG1_G1,
        (GEN2, true) => MDIO_PG0_G2,
        (GEN2, false) => MDIO_PG1_G2,
        _ => return None,
    })
}

fn mdio_check<B: Bus>(b: &mut B, addr: u8, speed: u8, rw_bit: u16) -> Result<(), PciErr> {
    b.w8(R_AX_MDIO_CFG, addr & 0x1F);
    let phy = mdio_phy_addr(addr, speed).ok_or(PciErr::Mdio)?;
    let mut val = b.r16(R_AX_MDIO_CFG);
    val = (val & !(B_AX_MDIO_PHY_ADDR_MASK as u16)) | ((phy << ffs_(B_AX_MDIO_PHY_ADDR_MASK)) as u16 & B_AX_MDIO_PHY_ADDR_MASK as u16);
    b.w16(R_AX_MDIO_CFG, val);
    b.set16(R_AX_MDIO_CFG, rw_bit);
    let mut waited = 0;
    loop {
        if b.r16(R_AX_MDIO_CFG) & rw_bit == 0 {
            return Ok(());
        }
        if waited >= 2000 {
            return Err(PciErr::Mdio);
        }
        b.delay_us(10);
        waited += 10;
    }
}

fn mdio_r16<B: Bus>(b: &mut B, addr: u8, speed: u8) -> Result<u16, PciErr> {
    mdio_check(b, addr, speed, B_AX_MDIO_RFLAG as u16)?;
    Ok(b.r16(R_AX_MDIO_RDATA))
}

fn mdio_w16<B: Bus>(b: &mut B, addr: u8, data: u16, speed: u8) -> Result<(), PciErr> {
    b.w16(R_AX_MDIO_WDATA, data);
    mdio_check(b, addr, speed, B_AX_MDIO_WFLAG as u16)
}

fn mdio_w16_mask<B: Bus>(b: &mut B, addr: u8, mask: u32, data: u32, speed: u8) -> Result<(), PciErr> {
    let mut v = u32::from(mdio_r16(b, addr, speed)?);
    v &= !mask;
    v |= (data << ffs_(mask)) & mask;
    mdio_w16(b, addr, v as u16, speed)
}

fn dbi_w8<B: Bus>(b: &mut B, addr: u16, data: u8) -> Result<(), PciErr> {
    let two = u32::from(addr) & B_AX_DBI_2LSB;
    let mut wa = u32::from(addr) & B_AX_DBI_ADDR_MSK;
    wa |= ((1u32 << two) << ffs_(B_AX_DBI_WREN_MSK)) & B_AX_DBI_WREN_MSK;
    b.w8(R_AX_DBI_WDATA + two, data);
    b.w16(R_AX_DBI_FLAG, wa as u16);
    b.w8(R_AX_DBI_FLAG + 2, (B_AX_DBI_WFLAG >> 16) as u8);
    b.poll8(R_AX_DBI_FLAG + 2, 10, 10 * RTW89_PCI_WR_RETRY_CNT, |f| f == 0).map(|_| ()).map_err(|_| PciErr::Dbi)
}

fn dbi_r8<B: Bus>(b: &mut B, addr: u16) -> Result<u8, PciErr> {
    b.w16(R_AX_DBI_FLAG, (u32::from(addr) & B_AX_DBI_ADDR_MSK) as u16);
    b.w8(R_AX_DBI_FLAG + 2, (B_AX_DBI_RFLAG >> 16) as u8);
    b.poll8(R_AX_DBI_FLAG + 2, 10, 10 * RTW89_PCI_WR_RETRY_CNT, |f| f == 0).map_err(|_| PciErr::Dbi)?;
    Ok(b.r8(R_AX_DBI_RDATA + (u32::from(addr) & 3)))
}

/// `rtw89_pci_auto_refclk_cal(autook_en = false)` (8852B): 링크 속도 읽고, L1 끄고, 보정 켬 비트가 서 있으면 끄고, L1 복구
fn auto_refclk_cal_off<B: Bus>(b: &mut B) -> Result<(), PciErr> {
    let val8 = dbi_r8(b, RTW89_PCIE_PHY_RATE as u16)?;
    let rate = u32::from(val8) & RTW89_PCIE_PHY_RATE_MASK;
    let speed = match rate {
        1 => GEN1,
        2 => GEN2,
        _ => return Err(PciErr::PhyRate),
    };
    let ori = dbi_r8(b, RTW89_PCIE_L1_CTRL as u16)?;
    let l1 = u32::from(ori) & RTW89_PCIE_BIT_L1 != 0;
    if l1 {
        dbi_w8(b, RTW89_PCIE_L1_CTRL as u16, ori & !(RTW89_PCIE_BIT_L1 as u8))?;
    }
    let r = (|| {
        let v = mdio_r16(b, RAC_CTRL_PPR_V1 as u8, speed)?;
        if u32::from(v) & B_AX_CALIB_EN != 0 {
            mdio_w16(b, RAC_CTRL_PPR_V1 as u8, v & !(B_AX_CALIB_EN as u16), speed)?;
        }
        Ok(())
    })();
    if l1 {
        dbi_w8(b, RTW89_PCIE_L1_CTRL as u16, ori)?;
    }
    r
}

/// PCIe 쪽 상태 (H2C 링 쓰기 위치)
pub struct Pci {
    /// FWCMD 링 호스트 쓰기 위치
    pub wp: u16,
}

impl Default for Pci {
    fn default() -> Self {
        Self::new()
    }
}

impl Pci {
    pub fn new() -> Self {
        Self { wp: 0 }
    }

    /// `rtw89_pci_ops_reset` → `rtw89_pci_reset_trx_rings`: 링 번호·BD RAM·주소를 레지스터에 넣는다 (그리고 RX BD 를 버퍼로 채운다)
    pub fn reset_rings<B: Bus>(&mut self, b: &mut B) {
        self.wp = 0;
        for (k, ch) in TXCHS.iter().enumerate() {
            let base = b.dma_addr(OFF_TXBD + k * TXBD_NUM * 8);
            b.w16(ch.num, TXBD_NUM as u16);
            let v = ((ch.ram.0 << ffs_(BDRAM_SIDX_MASK)) & BDRAM_SIDX_MASK) | ((ch.ram.1 << ffs_(BDRAM_MAX_MASK)) & BDRAM_MAX_MASK) | ((ch.ram.2 << ffs_(BDRAM_MIN_MASK)) & BDRAM_MIN_MASK);
            b.w32(ch.bdram, v);
            b.w32(ch.desa_l, base as u32);
            b.w32(ch.desa_l + 4, (base >> 32) as u32);
        }
        for (r, (num, _idx, desa)) in RXCHS.iter().enumerate() {
            let ring_off = OFF_RXBD + r * 0x100;
            let base = b.dma_addr(ring_off);
            // RX BD 채우기: 버퍼 크기, 위쪽 주소 비트, 아래 주소
            for i in 0..RXBD_NUM {
                let buf = b.dma_addr(OFF_RXBUF + r * RXBD_NUM * RX_BUF + i * RX_BUF);
                let mut bd = [0u8; 8];
                bd[0..2].copy_from_slice(&(RX_BUF as u16).to_le_bytes());
                bd[2..4].copy_from_slice(&((((buf >> 32) as u16) << ffs_(RTW89_PCI_RXBD_OPT_DMA_HI)) & RTW89_PCI_RXBD_OPT_DMA_HI as u16).to_le_bytes());
                bd[4..8].copy_from_slice(&(buf as u32).to_le_bytes());
                b.dma_write(ring_off + i * 8, &bd);
            }
            b.w16(*num, RXBD_NUM as u16);
            b.w32(*desa, base as u32);
            b.w32(*desa + 4, (base >> 32) as u32);
        }
        b.fence();
    }

    /// `rtw89_pci_ops_mac_pre_init_ax` (8852B 에 해당하는 줄만, 순서 그대로)
    pub fn mac_pre_init<B: Bus>(&mut self, b: &mut B) -> Result<(), PciErr> {
        if b.dma_size() < DMA_NEED {
            return Err(PciErr::NoDma);
        }
        // rtw89_pci_ber: 빠진 칩 모양 아님(quirk 없음), rxdma_prefth: 8852A 만
        b.clr32(R_AX_PCIE_PS_CTRL, B_AX_L1OFF_PWR_OFF_EN); // l1off_pwroff
        // deglitch_setting·l2_rxen_lat: 8852A/C 만
        b.clr32(R_AX_SYS_PW_CTRL, B_AX_PSUS_OFF_CAPC_EN); // aphy_pwrcut
        b.set32(R_AX_SYS_SDIO_CTRL, B_AX_PCIE_DIS_L2_CTRL_LDO_HCI); // hci_ldo
        b.clr32(R_AX_SYS_SDIO_CTRL, B_AX_PCIE_DIS_WLSUS_AFT_PDN);
        let _ = mdio_w16_mask(b, RAC_REG_REV2 as u8, BAC_CMU_EN_DLY_MASK, PCIE_DPHY_DLY_25US, GEN1); // dphy_delay (리눅스는 반환값을 안 본다)
        mdio_w16_mask(b, RAC_REG_FLD_0 as u8, BAC_AUTOK_N_MASK, PCIE_AUTOK_4, GEN1)?; // autok_x
        auto_refclk_cal_off(b)?;
        b.set32(R_AX_HCI_OPT_CTRL, BIT_WAKE_CTRL); // power_wake
        // autoload_hang·l12_vmain·gen2_force_ib·l1_ent_lat·wd_exit_l1: 8852C 만
        b.clr32(R_AX_PCIE_EXP_CTRL, B_AX_SIC_EN_FORCE_CLKREQ); // set_sic
        // set_lbc (lbc_en, tmr = 2 ms)
        let mut lbc = b.r32(R_AX_LBC_WATCHDOG);
        lbc = (lbc & !B_AX_LBC_TIMER) | ((MAC_AX_LBC_TMR_2MS << ffs_(B_AX_LBC_TIMER)) & B_AX_LBC_TIMER);
        lbc |= B_AX_LBC_FLAG | B_AX_LBC_EN;
        b.w32(R_AX_LBC_WATCHDOG, lbc);
        b.set32(R_AX_LBC_WATCHDOG, lbc);
        // set_io_rcy: 8852C 만
        b.set32(R_AX_PCIE_DBG_CTRL, B_AX_ASFF_FULL_NO_STK | B_AX_EN_STUCK_DBG); // set_dbg
        b.mask32(R_AX_PCIE_EXP_CTRL, B_AX_EN_STUCK_DBG | B_AX_ASFF_FULL_NO_STK, B_AX_EN_STUCK_DBG);
        b.set32(R_AX_PCIE_INIT_CFG1, B_AX_PCIE_TXRST_KEEP_REG | B_AX_PCIE_RXRST_KEEP_REG); // set_keep_reg
        b.set32(R_AX_PCIE_DMA_STOP1, B_AX_STOP_WPDMA);
        self.ctrl_dma_all(b, false);
        self.poll_dma_idle(b)?;
        self.clr_idx_all(b);
        self.mode_op(b);
        self.reset_rings(b);
        // rtw89_pci_rst_bdram_ax
        b.set32(R_AX_PCIE_INIT_CFG1, B_AX_RST_BDRAM);
        b.poll32(R_AX_PCIE_INIT_CFG1, 1, RTW89_PCI_POLL_BDRAM_RST_CNT, |v| v & B_AX_RST_BDRAM == 0).map_err(|_| PciErr::BdramReset)?;
        // FWCMD 채널(12)만 켜고 나머지 TX 채널은 멈춘다
        b.set32(R_AX_PCIE_DMA_STOP1, B_AX_TX_STOP1_MASK_V1);
        b.clr32(R_AX_PCIE_DMA_STOP1, B_AX_STOP_CH12);
        self.ctrl_dma_all(b, true);
        Ok(())
    }

    /// `rtw89_pci_ctrl_dma_all`: PCIe IO 와 TX/RX HCI 를 한꺼번에
    pub fn ctrl_dma_all<B: Bus>(&mut self, b: &mut B, enable: bool) {
        if enable {
            b.clr32(R_AX_PCIE_DMA_STOP1, B_AX_STOP_PCIEIO);
            b.set32(R_AX_PCIE_INIT_CFG1, B_AX_RXHCI_EN | B_AX_TXHCI_EN);
        } else {
            b.set32(R_AX_PCIE_DMA_STOP1, B_AX_STOP_PCIEIO);
            b.clr32(R_AX_PCIE_INIT_CFG1, B_AX_RXHCI_EN | B_AX_TXHCI_EN);
        }
    }

    fn poll_dma_idle<B: Bus>(&mut self, b: &mut B) -> Result<(), PciErr> {
        b.poll32(R_AX_PCIE_DMA_BUSY1, 10, 100, |v| v & DMA_BUSY1_CHECK_V1 == 0).map_err(|_| PciErr::DmaBusy)?;
        b.poll32(R_AX_PCIE_DMA_BUSY1, 10, 100, |v| v & (B_AX_RXQ_BUSY | B_AX_RPQ_BUSY) == 0).map_err(|_| PciErr::DmaBusy)?;
        Ok(())
    }

    fn clr_idx_all<B: Bus>(&mut self, b: &mut B) {
        let v = B_AX_CLR_ACH0_IDX | B_AX_CLR_ACH1_IDX | B_AX_CLR_ACH2_IDX | B_AX_CLR_ACH3_IDX | B_AX_CLR_CH8_IDX | B_AX_CLR_CH9_IDX | B_AX_CLR_CH12_IDX;
        b.set32(R_AX_TXBD_RWPTR_CLR1, v);
        b.set32(R_AX_RXBD_RWPTR_CLR, B_AX_CLR_RXQ_IDX | B_AX_CLR_RPQ_IDX);
    }

    /// `rtw89_pci_mode_op` (8852B: TRUNC 모드 = 칩 판 조건 줄은 건너뜀, 받기 BD = 한 덩어리, 버스트·태그·WD 간격)
    fn mode_op<B: Bus>(&mut self, b: &mut B) {
        b.clr32(R_AX_PCIE_INIT_CFG1, B_AX_RXBD_MODE);
        b.mask32(R_AX_PCIE_INIT_CFG1, B_AX_PCIE_MAX_TXDMA_MASK, MAC_AX_TX_BURST_2048B);
        b.mask32(R_AX_PCIE_INIT_CFG1, B_AX_PCIE_MAX_RXDMA_MASK, MAC_AX_RX_BURST_128B);
        let v = b.r32(R_AX_PCIE_INIT_CFG1) | B_AX_LATENCY_CONTROL;
        b.w32(R_AX_PCIE_INIT_CFG1, v);
        b.mask32(R_AX_PCIE_EXP_CTRL, B_AX_MAX_TAG_NUM, MAC_AX_TAG_NUM_8);
        b.mask32(R_AX_PCIE_INIT_CFG2, B_AX_WD_ITVL_IDLE, MAC_AX_WD_DMA_INTVL_256NS);
        b.mask32(R_AX_PCIE_INIT_CFG2, B_AX_WD_ITVL_ACT, MAC_AX_WD_DMA_INTVL_256NS);
        b.set32(R_AX_TX_ADDRESS_INFO_MODE_SETTING, B_AX_HOST_ADDR_INFO_8B_SEL);
        b.clr32(R_AX_PKTIN_SETTING, B_AX_WD_ADDR_INFO_LENGTH);
    }

    /// FWCMD 링에서 아직 하드웨어가 안 가져간 칸 수 (보낸 것 − `HW_IDX`)
    pub fn fwcmd_outstanding<B: Bus>(&mut self, b: &mut B) -> usize {
        let hw = b.get32(TXCHS[FWCMD_RING].idx, TXBD_HW_IDX_MASK) as usize;
        (usize::from(self.wp) + TXBD_NUM - hw % TXBD_NUM) % TXBD_NUM
    }

    /// H2C 꾸러미 하나 보내기 (`rtw89_h2c_tx` → `rtw89_pci_fwcmd_submit` → kick off).
    /// 꾸러미 = TX 서술자 몸통(24) + `hdr`(H2C 머리 8 바이트 또는 없음) + `payload`. `fw_dl` 은 서술자의 `FW_DL` 비트.
    pub fn fwcmd_submit<B: Bus>(&mut self, b: &mut B, hdr: Option<[u8; 8]>, payload: &[u8], fw_dl: bool) -> Result<(), PciErr> {
        let hlen = if hdr.is_some() { 8 } else { 0 };
        let pkt = hlen + payload.len();
        if TXWD_BODY + pkt > TXPKT_SLOT_SIZE {
            return Err(PciErr::NoDma);
        }
        // 꾸러미 칸은 16개 — 하드웨어가 못 가져간 칸이 15개 이상이면 다음에 (칸을 되쓰기 전에 가져갔는지 확인)
        if self.fwcmd_outstanding(b) >= TXPKT_SLOTS - 1 {
            return Err(PciErr::Full);
        }
        let slot = usize::from(self.wp) % TXPKT_SLOTS;
        let off = OFF_TXPKT + slot * TXPKT_SLOT_SIZE;
        // rtw89_core_fill_txdesc (FWCMD): dword0 = 채널 12 · FW_DL, dword2 = 꾸러미 크기 (나머지 0)
        let mut wd = [0u8; TXWD_BODY];
        let d0 = ((RTW89_TXCH_CH12 << ffs_(RTW89_TXWD_BODY0_CHANNEL_DMA)) & RTW89_TXWD_BODY0_CHANNEL_DMA) | if fw_dl { RTW89_TXWD_BODY0_FW_DL } else { 0 };
        let d2 = (pkt as u32) & RTW89_TXWD_BODY2_TXPKT_SIZE;
        wd[0..4].copy_from_slice(&d0.to_le_bytes());
        wd[8..12].copy_from_slice(&d2.to_le_bytes());
        b.dma_write(off, &wd);
        if let Some(h) = hdr {
            b.dma_write(off + TXWD_BODY, &h);
        }
        b.dma_write(off + TXWD_BODY + hlen, payload);
        // BD: 길이 = 서술자 + 꾸러미, 마지막 조각(LS), 주소
        let dma = b.dma_addr(off);
        let mut bd = [0u8; 8];
        bd[0..2].copy_from_slice(&((TXWD_BODY + pkt) as u16).to_le_bytes());
        let opt: u16 = (RTW89_PCI_TXBD_OPT_LS as u16) | ((((dma >> 32) as u16) << ffs_(RTW89_PCI_TXBD_OPT_DMA_HI)) & RTW89_PCI_TXBD_OPT_DMA_HI as u16);
        bd[2..4].copy_from_slice(&opt.to_le_bytes());
        bd[4..8].copy_from_slice(&(dma as u32).to_le_bytes());
        b.dma_write(OFF_TXBD + FWCMD_RING * TXBD_NUM * 8 + usize::from(self.wp) * 8, &bd);
        b.fence();
        self.wp = ((usize::from(self.wp) + 1) % TXBD_NUM) as u16;
        b.w16(TXCHS[FWCMD_RING].idx, self.wp); // __rtw89_pci_tx_kick_off
        Ok(())
    }
}

/// `rtw89_h2c_pkt_set_hdr_fwdl`: H2C 머리 8 바이트 (`len` = 뒤에 붙는 자료 길이, 머리 8 바이트는 더해서 총 길이로 적는다)
pub fn h2c_hdr_fwdl(ty: u32, cat: u32, class: u32, func: u32, seq: u32, len: u32) -> [u8; 8] {
    let h0 = ((ty << ffs_(H2C_HDR_DEL_TYPE)) & H2C_HDR_DEL_TYPE)
        | ((cat << ffs_(H2C_HDR_CAT)) & H2C_HDR_CAT)
        | ((class << ffs_(H2C_HDR_CLASS)) & H2C_HDR_CLASS)
        | ((func << ffs_(H2C_HDR_FUNC)) & H2C_HDR_FUNC)
        | ((seq << ffs_(H2C_HDR_H2C_SEQ)) & H2C_HDR_H2C_SEQ);
    let h1 = ((len + H2C_HEADER_LEN) << ffs_(H2C_HDR_TOTAL_LEN)) & H2C_HDR_TOTAL_LEN;
    let mut o = [0u8; 8];
    o[0..4].copy_from_slice(&h0.to_le_bytes());
    o[4..8].copy_from_slice(&h1.to_le_bytes());
    o
}

/// 펌웨어 올리기에 쓰는 H2C 값 (`FWCMD_TYPE_H2C`·`H2C_CAT_MAC`·`H2C_CL_MAC_FWDL`·`H2C_FUNC_MAC_FWHDR_DL`)
pub fn fwhdr_dl_hdr(len: u32) -> [u8; 8] {
    h2c_hdr_fwdl(FWCMD_TYPE_H2C, H2C_CAT_MAC, H2C_CL_MAC_FWDL, H2C_FUNC_MAC_FWHDR_DL, 0, len)
}

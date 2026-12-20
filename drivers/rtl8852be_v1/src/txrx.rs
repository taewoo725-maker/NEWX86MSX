// made in Kim.T.W. 수정일 : 2026-12-19
//! 데이터 길 (3단계): 802.11 프레임을 TX 링(관리 = 채널 8, 데이터 = ACH0)으로 보내고, 받기 링(RXQ)에서 프레임을 꺼내며, 보낸 뒤 알림(RPQ)은 비우기만 한다.
//! 원본: 리눅스 rtw89 `core.c`(`rtw89_core_fill_txdesc`·`rtw89_core_query_rxdesc`·`rtw89_core_tx_update_*_info`), `txrx.h`, `pci.c`(`rtw89_pci_txwd_submit`·`rtw89_pci_txbd_submit`·`rtw89_pci_rxbd_deliver_skbs`·`rtw89_pci_fill_txaddr_info`).
//! Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 칸 위치·값만 새로 써서 옮겼다.
//!
//! 단순하게 한 것(리눅스와 다름, **실기 확인 전**):
//! - WD 쪽(칸 16개)은 돌려 쓴다. 리눅스는 RPQ 의 보낸-뒤 알림으로 칸을 되돌려 받지만 여기서는 BD 를 하드웨어가 가져간 뒤에도 칸을 아직 15개 이하로만 쓴다(= 가져간 것이 15개 넘게 밀리면 보내기를 거절).
//! - 받기 버퍼는 2 KiB (리눅스 11 KiB). 한 버퍼에 다 안 들어가는 조각(FS/LS 가 갈라진 것)은 버린다.
//! - 받은 PHY 상태(`drv_info`)에서 신호 세기를 읽지 않는다 (RSSI 는 모름 = −70 dBm 으로 적음).
//! - 소프트웨어 CCMP 라서 보안 CAM·WD 보안 칸을 쓰지 않는다 (`sec_en = false`).

use crate::io::{ffs, Bus, RegIo};
use crate::pci::{self, OFF_TXBD, OFF_TXFR, OFF_WD, RXBD_NUM, RX_BUF, TXBD_NUM, TXCHS, WD_SLOTS, WD_SLOT_SIZE, TXFR_SLOT_SIZE};
use crate::regs::*;

/// 보내는 길: 관리 프레임(채널 8, qsel B0_MGMT)과 데이터(ACH0, qsel BE_0)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Q {
    Mgmt = 0,
    Data = 1,
}

/// `TXCHS` 안의 링 번호 (ACH0 = 0, CH8 = 4)
const RING_OF: [usize; 2] = [4, 0];
/// 리눅스 채널 번호 (`RTW89_TXCH_*`)
const CH_OF: [u32; 2] = [RTW89_TXCH_CH8, RTW89_TXCH_ACH0];
const QSEL_BE_0: u32 = 0;
const QSEL_B0_MGMT: u32 = 0x12;
/// `RTW89_HW_RATE_CCK1` / `RTW89_HW_RATE_OFDM6`
pub const RATE_CCK1: u32 = 0x0;
pub const RATE_OFDM6: u32 = 0x4;
/// WD 한 칸이 쓰는 크기: 몸통 24 + 정보 24 + 쓰기 정보 8 + 주소 정보 8
pub const WD_LEN: usize = 64;
/// WD 안 위치 (원본 `rtw89_txwd_body` 24 + `rtw89_txwd_info` 24, `rtw89_pci_tx_wp_info` 8, `rtw89_pci_tx_addr_info_32` 8): 시험이 헤더에서 센 값과 맞춘다
pub const WD_TXWP_OFF: usize = 48;
pub const WD_ADDR_OFF: usize = 56;

/// 받은 프레임 설명 (`rtw89_rx_desc_info` 의 쓰는 칸)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxInfo {
    /// `RTW89_CORE_RX_TYPE_*` (0 = 와이파이 프레임)
    pub pkt_type: u8,
    /// 프레임이 스크래치 안에서 시작하는 곳과 길이
    pub off: usize,
    pub len: usize,
    pub hw_dec: bool,
    pub icv_err: bool,
    pub crc_err: bool,
    pub a1_match: bool,
    /// 받은 속도 (하드웨어 값)
    pub rate: u16,
}

/// 받은 한 칸의 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RxStep {
    /// 더 없음
    None,
    /// 와이파이가 아니거나 쓸 수 없는 칸(버렸다)
    Skipped,
    Frame(RxInfo),
}

/// 데이터 길 상태
pub struct Dma {
    /// TX BD 쓰기 위치 (관리, 데이터)
    wp: [u16; 2],
    /// RX 호스트 위치 (RXQ, RPQ)
    rx_wp: [u16; 2],
    pub tx_ok: u32,
    pub tx_full: u32,
    pub rx_bad: u32,
    pub rx_other: u32,
}

impl Default for Dma {
    fn default() -> Self {
        Self::new()
    }
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn enc(v: u32, mask: u32) -> u32 {
    (v << ffs(mask)) & mask
}

impl Dma {
    pub const fn new() -> Self {
        Self { wp: [0; 2], rx_wp: [0; 2], tx_ok: 0, tx_full: 0, rx_bad: 0, rx_other: 0 }
    }

    /// 링을 처음 상태로 (`Pci::reset_rings` 가 하드웨어 쪽을 0 으로 해 둔다)
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 데이터·관리 TX 채널 풀기 (처음엔 FWCMD 만 풀려 있다)
    pub fn enable_tx<B: Bus>(&mut self, b: &mut B) {
        b.clr32(R_AX_PCIE_DMA_STOP1, B_AX_STOP_ACH0 | B_AX_STOP_CH8);
    }

    /// 하드웨어가 아직 안 가져간 BD 수
    fn outstanding<B: Bus>(&self, b: &mut B, q: Q) -> usize {
        let hw = b.get32(TXCHS[RING_OF[q as usize]].idx, TXBD_HW_IDX_MASK) as usize % TXBD_NUM;
        (usize::from(self.wp[q as usize]) + TXBD_NUM - hw) % TXBD_NUM
    }

    /// WD 한 개 만들기 (몸통 3 dword + 정보 5 dword + 쓰기 정보 + 주소 정보). 순서·값은 `rtw89_core_fill_txdesc` 와 `rtw89_pci_txwd_submit`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_wd(q: Q, pkt_len: usize, hdr_len: usize, seq12: u16, rate: u32, bmc: bool, slot: usize, frame_dma: u64) -> [u8; WD_LEN] {
        let mgmt = q == Q::Mgmt;
        let mut wd = [0u8; WD_LEN];
        // body0: 채널·WD 정보 켬·헤더 길이(2바이트 단위)·WD 쪽 사용·관리는 하드웨어가 순번을 매김(SSN_SEL = 1, MODE = 1)
        let mut d0 = enc(CH_OF[q as usize], RTW89_TXWD_BODY0_CHANNEL_DMA) | RTW89_TXWD_BODY0_WD_INFO_EN | RTW89_TXWD_BODY0_WD_PAGE;
        if mgmt {
            d0 |= enc(1, RTW89_TXWD_BODY0_HW_SSN_SEL) | enc(1, RTW89_TXWD_BODY0_HW_SSN_MODE);
        } else {
            d0 |= enc((hdr_len >> 1) as u32, RTW89_TXWD_BODY0_HDR_LLC_LEN);
        }
        let qsel = if mgmt { QSEL_B0_MGMT } else { QSEL_BE_0 };
        let d2 = enc(0, RTW89_TXWD_BODY2_MACID) | enc(qsel, RTW89_TXWD_BODY2_QSEL) | enc(pkt_len as u32, RTW89_TXWD_BODY2_TXPKT_SIZE);
        let d3 = enc(u32::from(seq12), RTW89_TXWD_BODY3_SW_SEQ);
        wd[0..4].copy_from_slice(&d0.to_le_bytes());
        wd[8..12].copy_from_slice(&d2.to_le_bytes());
        wd[12..16].copy_from_slice(&d3.to_le_bytes());
        // info0: 고정 속도 사용·20 MHz·속도·재전송 때 속도 내림 안 함
        let i0 = RTW89_TXWD_INFO0_USE_RATE | enc(0, RTW89_TXWD_INFO0_DATA_BW) | enc(rate, RTW89_TXWD_INFO0_DATA_RATE) | RTW89_TXWD_INFO0_DISDATAFB;
        // info4: RTS (방송이 아니면) + 하드웨어 RTS + 순번 아래 4비트
        let i4 = if bmc { 0 } else { RTW89_TXWD_INFO4_RTS_EN } | RTW89_TXWD_INFO4_HW_RTS_EN | enc(u32::from(seq12), RTW89_TXWD_INFO4_SW_DEFINE);
        wd[24..28].copy_from_slice(&i0.to_le_bytes());
        wd[40..44].copy_from_slice(&i4.to_le_bytes());
        // 쓰기 정보 (txwp_info): seq0 = 칸 번호 | VALID
        wd[WD_TXWP_OFF..WD_TXWP_OFF + 2].copy_from_slice(&((slot as u16) | RTW89_PCI_TXWP_VALID as u16).to_le_bytes());
        // 주소 정보 (txaddr_info): 길이, 옵션(MSDU_LS | 개수 1 | 위쪽 주소), 아래 주소
        wd[WD_ADDR_OFF..WD_ADDR_OFF + 2].copy_from_slice(&(pkt_len as u16).to_le_bytes());
        let opt = (RTW89_PCI_ADDR_MSDU_LS as u16) | 1 | ((((frame_dma >> 32) as u16) << ffs(RTW89_PCI_ADDR_HIGH_MASK)) & RTW89_PCI_ADDR_HIGH_MASK as u16);
        wd[WD_ADDR_OFF + 2..WD_ADDR_OFF + 4].copy_from_slice(&opt.to_le_bytes());
        wd[WD_ADDR_OFF + 4..WD_ADDR_OFF + 8].copy_from_slice(&(frame_dma as u32).to_le_bytes());
        wd
    }

    /// 프레임 한 개를 링에 올린다. 칸이 없거나 너무 크면 `false` (기다리지 않는다).
    /// `hdr_len` 은 802.11 머리 길이(데이터), `seq12` 는 머리의 순번(데이터), `rate` 는 하드웨어 속도 값.
    pub fn tx<B: Bus>(&mut self, b: &mut B, q: Q, frame: &[u8], hdr_len: usize, seq12: u16, rate: u32) -> bool {
        if frame.len() < 10 || frame.len() > TXFR_SLOT_SIZE {
            return false;
        }
        if self.outstanding(b, q) >= WD_SLOTS - 1 {
            self.tx_full += 1;
            return false;
        }
        let wp = usize::from(self.wp[q as usize]);
        let slot = wp % WD_SLOTS;
        let cell = q as usize * WD_SLOTS + slot;
        let fr_off = OFF_TXFR + cell * TXFR_SLOT_SIZE;
        let wd_off = OFF_WD + cell * WD_SLOT_SIZE;
        b.dma_write(fr_off, frame);
        let bmc = frame[4] & 1 != 0;
        let wd = Self::build_wd(q, frame.len(), hdr_len, seq12, rate, bmc, slot, b.dma_addr(fr_off));
        b.dma_write(wd_off, &wd);
        let wd_dma = b.dma_addr(wd_off);
        let mut bd = [0u8; 8];
        bd[0..2].copy_from_slice(&(WD_LEN as u16).to_le_bytes());
        let opt: u16 = (RTW89_PCI_TXBD_OPT_LS as u16) | ((((wd_dma >> 32) as u16) << ffs(RTW89_PCI_TXBD_OPT_DMA_HI)) & RTW89_PCI_TXBD_OPT_DMA_HI as u16);
        bd[2..4].copy_from_slice(&opt.to_le_bytes());
        bd[4..8].copy_from_slice(&(wd_dma as u32).to_le_bytes());
        let ring = RING_OF[q as usize];
        b.dma_write(OFF_TXBD + ring * TXBD_NUM * 8 + wp * 8, &bd);
        b.fence();
        let nwp = ((wp + 1) % TXBD_NUM) as u16;
        self.wp[q as usize] = nwp;
        b.w16(TXCHS[ring].idx, nwp);
        self.tx_ok += 1;
        true
    }

    /// RXQ 에서 한 칸 꺼낸다. 프레임은 `scr[..]` 에 복사해 준다 (`RxStep::Frame` 의 `off`·`len`).
    /// 한 번 부르면 한 칸만 처리한다 — 호출한 쪽이 횟수를 정해 한 걸음을 짧게 한다.
    pub fn rx_next<B: Bus>(&mut self, b: &mut B, scr: &mut [u8]) -> RxStep {
        let (num, idx, _) = pci::RXCHS[0];
        let _ = num;
        let hw = (b.r32(idx) >> 16) as usize & 0xFFF;
        let wp = usize::from(self.rx_wp[0]);
        if hw % RXBD_NUM == wp {
            return RxStep::None;
        }
        let base = pci::OFF_RXBUF + wp * RX_BUF;
        let mut hdr = [0u8; 4];
        b.dma_read(base, &mut hdr);
        let info = le32(&hdr);
        let (fs, ls) = (info & RTW89_PCI_RXBD_FS != 0, info & RTW89_PCI_RXBD_LS != 0);
        let tot = (info & RTW89_PCI_RXBD_WRITE_SIZE) as usize;
        if !(fs && ls) || !(4 + 16..=RX_BUF.min(scr.len())).contains(&tot) {
            self.rx_bad += 1;
            self.rx_advance(b, 0);
            return RxStep::Skipped;
        }
        // 복사를 끝낸 뒤에 칸을 하드웨어에 돌려준다
        b.dma_read(base, &mut scr[..tot]);
        self.rx_advance(b, 0);
        Self::parse(&scr[..tot], &mut self.rx_other, &mut self.rx_bad)
    }

    /// 한 칸 지나가고 호스트 위치를 하드웨어에 알린다
    fn rx_advance<B: Bus>(&mut self, b: &mut B, ring: usize) {
        let (_, idx, _) = pci::RXCHS[ring];
        self.rx_wp[ring] = ((usize::from(self.rx_wp[ring]) + 1) % RXBD_NUM) as u16;
        b.w16(idx, self.rx_wp[ring]);
    }

    /// 받은 칸 해석 (`rtw89_core_query_rxdesc`): [rxbd 정보 4][rxd 짧게 16 / 길게 32][drv_info][프레임]
    pub fn parse(buf: &[u8], other: &mut u32, bad: &mut u32) -> RxStep {
        let d0 = le32(&buf[4..]);
        let pkt_size = (d0 & AX_RXD_RPKT_LEN_MASK) as usize;
        let drv = (((d0 & AX_RXD_DRV_INFO_SIZE_MASK) >> ffs(AX_RXD_DRV_INFO_SIZE_MASK)) as usize) << 3;
        let long = d0 & AX_RXD_LONG_RXD != 0;
        let pkt_type = ((d0 & AX_RXD_RPKT_TYPE_MASK) >> ffs(AX_RXD_RPKT_TYPE_MASK)) as u8;
        let rxd_len = if long { 32 } else { 16 };
        let d1 = le32(&buf[8..]);
        let d3 = le32(&buf[16..]);
        let start = 4 + rxd_len + drv;
        if pkt_type != 0 {
            *other += 1;
            return RxStep::Skipped;
        }
        if start + pkt_size > buf.len() || pkt_size < 10 {
            *bad += 1;
            return RxStep::Skipped;
        }
        RxStep::Frame(RxInfo {
            pkt_type,
            off: start,
            len: pkt_size,
            hw_dec: d3 & AX_RXD_HW_DEC != 0,
            icv_err: d3 & AX_RXD_ICV_ERR != 0,
            crc_err: d3 & AX_RXD_CRC32_ERR != 0,
            a1_match: d3 & AX_RXD_A1_MATCH != 0,
            rate: ((d1 & AX_RXD_RX_DATARATE_MASK) >> ffs(AX_RXD_RX_DATARATE_MASK)) as u16,
        })
    }

    /// RPQ (보낸 뒤 알림) 비우기: 칸 몇 개를 버린다 (최대 `max`)
    pub fn rpq_drain<B: Bus>(&mut self, b: &mut B, max: usize) -> usize {
        let (_, idx, _) = pci::RXCHS[1];
        let mut n = 0;
        while n < max {
            let hw = (b.r32(idx) >> 16) as usize & 0xFFF;
            if hw % RXBD_NUM == usize::from(self.rx_wp[1]) {
                break;
            }
            self.rx_advance(b, 1);
            n += 1;
        }
        n
    }
}

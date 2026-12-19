// made in Kim.T.W. 수정일 : 2026-12-19
//! MediaTek MT7921 집안(MT7922·MT7921·MT7902) 드라이버의 **계산만 하는 부품** — 하드웨어를 만지지 않는 순수 함수들이라 호스트에서 바이트 단위로 시험한다.
//!
//! - 레지스터 주소 바꾸기([`reg_map`]): 칩 안 주소(0x7c06_0010 따위)를 BAR0 안 자리로. 고정 표 + L1 창(리눅스 `__mt7921_reg_addr`).
//! - MCU 명령 머리말([`build_cmd`]): 옛 머리말(64 바이트)·UNI 머리말(48 바이트) (리눅스 `mt76_connac2_mcu_fill_message`).
//! - 펌웨어 파일 읽기([`patch_info`]·[`ram_info`]): 패치 파일의 구역, RAM 파일 끝 꼬리말과 영역 (리눅스 `mt76_connac2_load_patch`·`load_ram`).
//! - 명령 내용 만들기: STA_REC·BSS_INFO·DEV_INFO·스캔·ROC·채널 정보 (리눅스 `mt76_connac_mcu.c`·`mt7921/mcu.c` 의 구조체와 같은 바이트).
//! - 수신 서술자 읽기([`parse_rxd`]): 일반 프레임의 앞머리 크기·채널·세기 (리눅스 `mt7921_mac_fill_rx`).
//!
//! 출처: 리눅스 `drivers/net/wireless/mediatek/mt76` (mt76_connac·mt792x·mt7921, BSD-3-Clause-Clear / ISC, Copyright MediaTek Inc. · Lorenzo Bianconi · Felix Fietkau).
//! 값과 순서를 옮겼고 코드는 새로 썼다. 자세한 고지는 THIRD-PARTY-NOTICES.

// ---------------------------------------------------------------- 레지스터 (BAR0 안 자리 또는 칩 안 주소)

/// WFDMA0 (호스트 DMA) — BAR0 안 자리
pub const WFDMA0_RST: u32 = 0xd4100;
pub const WFDMA0_RST_LOGIC: u32 = 1 << 4;
pub const WFDMA0_RST_DMASHDL_ALL: u32 = 1 << 5;
pub const MCU2HOST_SW_INT_ENA: u32 = 0xd41f4;
pub const MCU_CMD_WAKE_RX_PCIE: u32 = 1 << 0;
pub const HOST_INT_ENA: u32 = 0xd4204;
pub const GLO_CFG: u32 = 0xd4208;
pub const GLO_TX_DMA_EN: u32 = 1 << 0;
pub const GLO_TX_DMA_BUSY: u32 = 1 << 1;
pub const GLO_RX_DMA_EN: u32 = 1 << 2;
pub const GLO_RX_DMA_BUSY: u32 = 1 << 3;
pub const GLO_TX_WB_DDONE: u32 = 1 << 6;
pub const GLO_FIFO_DIS_CHECK: u32 = 1 << 11;
pub const GLO_FIFO_LITTLE_ENDIAN: u32 = 1 << 12;
pub const GLO_RX_WB_DDONE: u32 = 1 << 13;
pub const GLO_CHAIN_EN: u32 = 1 << 15;
pub const GLO_OMIT_RX_INFO_PFET2: u32 = 1 << 21;
pub const GLO_OMIT_RX_INFO: u32 = 1 << 27;
pub const GLO_OMIT_TX_INFO: u32 = 1 << 28;
pub const GLO_CLK_GAT_DIS: u32 = 1 << 30;
pub const RST_DTX_PTR: u32 = 0xd420c;
pub const GLO_CFG_EXT0: u32 = 0xd42b0;
pub const GLO_EXT0_TX_DMASHDL_EN: u32 = 1 << 6;
pub const PRI_DLY_INT_CFG0: u32 = 0xd42f0;
/// 송신 링 n 의 레지스터 묶음(16 바이트: 서술자 주소·칸 수·CPU 자리·DMA 자리)
pub const fn tx_ring_reg(n: u32) -> u32 {
    0xd4300 + n * 0x10
}
/// 수신 링 n 의 레지스터 묶음
pub const fn rx_ring_reg(n: u32) -> u32 {
    0xd4500 + n * 0x10
}
pub const fn tx_ext_ctrl(n: u32) -> u32 {
    0xd4600 + n * 4
}
pub const fn rx_ext_ctrl(n: u32) -> u32 {
    0xd4680 + n * 4
}
/// 미리 가져오기 설정 값 (리눅스 `PREFETCH(base, depth)`)
pub const fn prefetch(base: u32, depth: u32) -> u32 {
    (base << 16) | depth
}
pub const PCIE_MAC_INT_ENABLE: u32 = 0x10188;
pub const PCIE_MAC_PM: u32 = 0x10194;
pub const PCIE_MAC_PM_L0S_DIS: u32 = 1 << 8;
pub const HIF_REMAP_L1: u32 = 0xfe24c;
pub const HIF_REMAP_BASE_L1: u32 = 0x40000;
pub const SWDEF_MODE: u32 = 0x41f23c;

// 칩 안 주소 (reg_map 으로 바꿔 쓴다)
pub const CONN_ON_LPCTL: u32 = 0x7c06_0010;
pub const LPCR_SET_OWN: u32 = 1 << 0;
pub const LPCR_CLR_OWN: u32 = 1 << 1;
pub const LPCR_OWN_SYNC: u32 = 1 << 2;
pub const CONN_ON_MISC: u32 = 0x7c06_00f0;
pub const MISC_FW_STATE: u32 = 0x7;
pub const MISC_FW_PWR_ON: u32 = 1;
pub const MISC_N9_RDY: u32 = 0x3;
pub const DMASHDL_SW_CONTROL: u32 = 0x7c02_6004;
pub const DMASHDL_BYPASS: u32 = 1 << 28;
pub const WFDMA_DUMMY_CR: u32 = 0x5400_0120;
pub const WFDMA_NEED_REINIT: u32 = 1 << 1;
pub const HW_CHIPID: u32 = 0x7001_0200;
pub const HW_REV: u32 = 0x7001_0204;
/// 칩 묶음 정보 — 7961 칩에서 7 번 비트가 서면 MT7920 (리눅스 `mt7921_pci_probe`)
pub const HW_BOUND: u32 = 0x7001_0020;
pub const HW_BOUND_MT7920: u32 = 1 << 7;
pub const WFSYS_SW_RST: u32 = 0x1800_0140;
pub const WFSYS_SW_RST_B: u32 = 1 << 0;
pub const WFSYS_SW_INIT_DONE: u32 = 1 << 4;
pub const TOP_LPCR_HOST_BAND0: u32 = 0x1806_0010;
pub const TOP_LPCR_FW_OWN: u32 = 1 << 0;
pub const TOP_LPCR_DRV_OWN: u32 = 1 << 1;
pub const WTBL_UPDATE: u32 = 0x820d_4230;
pub const WTBL_UPDATE_IDX: u32 = 0x3ff;
pub const WTBL_UPDATE_ADM_COUNT_CLEAR: u32 = 1 << 12;
pub const WTBL_UPDATE_BUSY: u32 = 1 << 31;
pub const MDP_DCR0: u32 = 0x820c_d000;
pub const MDP_DCR0_DAMSDU_EN: u32 = 1 << 15;
pub const MDP_DCR1: u32 = 0x820c_d004;
pub const MDP_DCR1_MAX_RX_LEN: u32 = 0x1fff << 3;
/// 밴드별 MAC 레지스터 (리눅스 `mt792x_mac_init_band`)
pub const fn tmac_ctcr0(band: u32) -> u32 {
    (if band != 0 { 0x820f_4000 } else { 0x820e_4000 }) + 0x0f4
}
pub const TMAC_CTCR0_REFTIME: u32 = 0x3f;
pub const TMAC_CTCR0_DDLMT_EN: u32 = 1 << 17;
pub const TMAC_CTCR0_VHT_SMPDU_EN: u32 = 1 << 18;
pub const fn rmac_mib_time0(band: u32) -> u32 {
    (if band != 0 { 0x820f_5000 } else { 0x820e_5000 }) + 0x3c4
}
pub const fn rmac_mib_airtime0(band: u32) -> u32 {
    (if band != 0 { 0x820f_5000 } else { 0x820e_5000 }) + 0x380
}
pub const RMAC_MIB_RXTIME_EN: u32 = 1 << 30;
pub const fn mib_scr1(band: u32) -> u32 {
    (if band != 0 { 0x820f_d000 } else { 0x820e_d000 }) + 0x004
}
pub const MIB_TXDUR_EN: u32 = 1 << 8;
pub const MIB_RXDUR_EN: u32 = 1 << 9;
pub const fn dma_dcr0(band: u32) -> u32 {
    if band != 0 { 0x820f_7000 } else { 0x820e_7000 }
}
pub const DMA_DCR0_MAX_RX_LEN: u32 = 0x1fff << 3;
pub const DMA_DCR0_RXD_G5_EN: u32 = 1 << 23;
pub const fn wtbloff_rscr(band: u32) -> u32 {
    (if band != 0 { 0x820f_9000 } else { 0x820e_9000 }) + 0x008
}
pub const RSCR_RCPI_MODE: u32 = 0x3 << 30;
pub const RSCR_RCPI_PARAM: u32 = 0x3 << 24;

/// 리눅스 `__mt7921_reg_addr` 의 고정 표 (칩 주소, BAR0 자리, 크기) — **순서 그대로** (앞에서부터 처음 맞는 줄)
const FIXED_MAP: [(u32, u32, u32); 44] = [
    (0x820d0000, 0x30000, 0x10000),
    (0x820ed000, 0x24800, 0x00800),
    (0x820e4000, 0x21000, 0x00400),
    (0x820e7000, 0x21e00, 0x00200),
    (0x820eb000, 0x24200, 0x00400),
    (0x820e2000, 0x20800, 0x00400),
    (0x820e3000, 0x20c00, 0x00400),
    (0x820e5000, 0x21400, 0x00800),
    (0x00400000, 0x80000, 0x10000),
    (0x00410000, 0x90000, 0x10000),
    (0x40000000, 0x70000, 0x10000),
    (0x54000000, 0x02000, 0x01000),
    (0x55000000, 0x03000, 0x01000),
    (0x58000000, 0x06000, 0x01000),
    (0x59000000, 0x07000, 0x01000),
    (0x7c000000, 0xf0000, 0x10000),
    (0x7c020000, 0xd0000, 0x10000),
    (0x7c060000, 0xe0000, 0x10000),
    (0x80020000, 0xb0000, 0x10000),
    (0x81020000, 0xc0000, 0x10000),
    (0x820c0000, 0x08000, 0x04000),
    (0x820c8000, 0x0c000, 0x02000),
    (0x820cc000, 0x0e000, 0x01000),
    (0x820cd000, 0x0f000, 0x01000),
    (0x74030000, 0x10000, 0x10000),
    (0x820ce000, 0x21c00, 0x00200),
    (0x820cf000, 0x22000, 0x01000),
    (0x820e0000, 0x20000, 0x00400),
    (0x820e1000, 0x20400, 0x00200),
    (0x820e9000, 0x23400, 0x00200),
    (0x820ea000, 0x24000, 0x00200),
    (0x820ec000, 0x24600, 0x00200),
    (0x820f0000, 0xa0000, 0x00400),
    (0x820f1000, 0xa0600, 0x00200),
    (0x820f2000, 0xa0800, 0x00400),
    (0x820f3000, 0xa0c00, 0x00400),
    (0x820f4000, 0xa1000, 0x00400),
    (0x820f5000, 0xa1400, 0x00800),
    (0x820f7000, 0xa1e00, 0x00200),
    (0x820f9000, 0xa3400, 0x00200),
    (0x820fa000, 0xa4000, 0x00200),
    (0x820fb000, 0xa4200, 0x00400),
    (0x820fc000, 0xa4600, 0x00200),
    (0x820fd000, 0xa4800, 0x00800),
];

/// 칩 주소를 BAR0 로 바꾼 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Map {
    /// BAR0 안 자리 그대로
    Direct(u32),
    /// L1 창: `HIF_REMAP_L1` 에 (주소 >> 16) 을 쓰고 BAR0 의 `0x40000 + (주소 & 0xffff)` 를 쓴다
    L1 { base: u32, off: u32 },
    /// 리눅스도 못 다루는 주소 ("Access currently unsupported address")
    None,
}

/// 리눅스 `__mt7921_reg_addr`: 0x100000 아래는 그대로, 고정 표, 그다음 L1 창 (세 구간)
pub fn reg_map(addr: u32) -> Map {
    if addr < 0x10_0000 {
        return Map::Direct(addr);
    }
    for &(phys, maps, size) in FIXED_MAP.iter() {
        if addr < phys {
            continue;
        }
        let ofs = addr - phys;
        if ofs > size {
            continue; // 리눅스와 같이 `ofs > size` (끝 바로 다음 한 칸도 맞는 것으로 본다)
        }
        return Map::Direct(maps + ofs);
    }
    if (0x1800_0000..0x18c0_0000).contains(&addr) || (0x7000_0000..0x7800_0000).contains(&addr) || (0x7c00_0000..0x7c40_0000).contains(&addr) {
        return Map::L1 { base: addr >> 16, off: HIF_REMAP_BASE_L1 + (addr & 0xffff) };
    }
    Map::None
}

// ---------------------------------------------------------------- DMA 서술자
/// 서술자 `ctrl` 낱말 (리눅스 `MT_DMA_CTL_*`)
pub const DMA_SD_LEN1: u32 = 0x3fff;
pub const DMA_LAST_SEC1: u32 = 1 << 14;
pub const DMA_SD_LEN0_SHIFT: u32 = 16;
pub const DMA_SD_LEN0: u32 = 0x3fff << 16;
pub const DMA_LAST_SEC0: u32 = 1 << 30;
pub const DMA_DONE: u32 = 1 << 31;

/// 서술자 16 바이트 {buf0, ctrl, buf1, info}
pub fn desc(buf0: u32, ctrl: u32) -> [u8; 16] {
    let mut d = [0u8; 16];
    d[0..4].copy_from_slice(&buf0.to_le_bytes());
    d[4..8].copy_from_slice(&ctrl.to_le_bytes());
    d
}

// ---------------------------------------------------------------- MCU 명령

/// MCU 명령 종류 (리눅스 `MCU_CMD`·`MCU_CE_CMD`·`MCU_EXT_CMD`·`MCU_UNI_CMD`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// 옛 명령 (cid, set_query = NA)
    Legacy(u8),
    /// CE 명령 (cid, set_query = SET)
    Ce(u8),
    /// EXT 명령 (cid 0xed + ext_cid)
    Ext(u8),
    /// UNI 명령 (16 비트 cid, 48 바이트 머리말)
    Uni(u16),
    /// 펌웨어 조각 (머리말 없음, FWDL 링)
    Scatter,
}

// 옛 명령 번호
pub const CMD_TARGET_ADDRESS_LEN_REQ: u8 = 0x01;
pub const CMD_FW_START_REQ: u8 = 0x02;
pub const CMD_NIC_POWER_CTRL: u8 = 0x04;
pub const CMD_PATCH_START_REQ: u8 = 0x05;
pub const CMD_PATCH_FINISH_REQ: u8 = 0x07;
pub const CMD_PATCH_SEM_CONTROL: u8 = 0x10;
// CE 명령 번호
pub const CE_START_HW_SCAN: u8 = 0x03;
pub const CE_SET_RX_FILTER: u8 = 0x0a;
pub const CE_SET_CHAN_DOMAIN: u8 = 0x0f;
pub const CE_CANCEL_HW_SCAN: u8 = 0x1b;
pub const CE_GET_NIC_CAPAB: u8 = 0x8a;
pub const CE_FWLOG_2_HOST: u8 = 0xc5;
pub const CE_CHIP_CONFIG: u8 = 0xca;
// EXT 명령 번호
pub const EXT_RADIO_ON_OFF_CTRL: u8 = 0x05;
pub const EXT_EFUSE_BUFFER_MODE: u8 = 0x21;
pub const EXT_PROTECT_CTRL: u8 = 0x3e;
pub const EXT_MAC_INIT_CTRL: u8 = 0x46;
pub const EXT_SET_RX_PATH: u8 = 0x4e;
// UNI 명령 번호
pub const UNI_DEV_INFO_UPDATE: u16 = 0x01;
pub const UNI_BSS_INFO_UPDATE: u16 = 0x02;
pub const UNI_STA_REC_UPDATE: u16 = 0x03;
pub const UNI_ROC: u16 = 0x27;

/// 옛 머리말 길이 (TXD 32 + 12 + 예비 20)
pub const LEGACY_TXD_LEN: usize = 64;
/// UNI 머리말 길이 (TXD 32 + 16)
pub const UNI_TXD_LEN: usize = 48;
/// MCU 묶음 아이디(리눅스 `MCU_PKT_ID`)
pub const MCU_PKT_ID: u8 = 0xa0;

/// 머리말 길이 (조각은 0)
pub fn txd_len(cmd: Cmd) -> usize {
    match cmd {
        Cmd::Scatter => 0,
        Cmd::Uni(_) => UNI_TXD_LEN,
        _ => LEGACY_TXD_LEN,
    }
}

/// 다음 순번 (리눅스: `++msg_seq & 0xf`, 0 이면 한 번 더) — 펌웨어 조각도 순번을 쓴다
pub fn next_seq(msg_seq: &mut u8) -> u8 {
    *msg_seq = msg_seq.wrapping_add(1);
    let mut s = *msg_seq & 0xf;
    if s == 0 {
        *msg_seq = msg_seq.wrapping_add(1);
        s = *msg_seq & 0xf;
    }
    s
}

/// MCU 명령 머리말을 `out[..txd_len]` 에 쓴다. `total` = 머리말 + 내용 길이.
/// (리눅스 `mt76_connac2_mcu_fill_message`: TXD0 = 길이 | 형식 CMD(2) | 큐 0x20, TXD1 = LONG_FORMAT | 머리 형식 CMD(1))
pub fn build_cmd_hdr(out: &mut [u8], cmd: Cmd, seq: u8, total: usize) {
    let n = txd_len(cmd);
    if n == 0 || out.len() < n {
        return;
    }
    out[..n].fill(0);
    let dw0 = (total as u32 & 0xffff) | (2 << 23) | (0x20 << 25);
    let dw1 = (1u32 << 31) | (1 << 16);
    out[0..4].copy_from_slice(&dw0.to_le_bytes());
    out[4..8].copy_from_slice(&dw1.to_le_bytes());
    let len = ((total - 32) as u16).to_le_bytes();
    match cmd {
        Cmd::Uni(cid) => {
            out[32..34].copy_from_slice(&len);
            out[34..36].copy_from_slice(&cid.to_le_bytes());
            out[37] = MCU_PKT_ID;
            out[39] = seq;
            out[42] = 0; // s2d_index = H2N
            out[43] = 0x07; // option = ACK | UNI | SET
        }
        _ => {
            let (cid, ext, setq) = match cmd {
                Cmd::Legacy(c) => (c, 0u8, 3u8), // MCU_Q_NA
                Cmd::Ce(c) => (c, 0, 1),         // MCU_Q_SET
                Cmd::Ext(e) => (0xed, e, 1),
                _ => (0, 0, 0),
            };
            out[32..34].copy_from_slice(&len);
            out[34..36].copy_from_slice(&0x8000u16.to_le_bytes()); // MCU_PQ_ID(1, 0x20)
            out[36] = cid;
            out[37] = MCU_PKT_ID;
            out[38] = setq;
            out[39] = seq;
            out[41] = ext;
            out[42] = 0; // s2d_index = H2N
            out[43] = u8::from(ext != 0);
        }
    }
}

// ---------------------------------------------------------------- MCU 이벤트 (수신)

/// 이벤트 머리 길이 (rxd 24 + len·pkt_type_id 4 + eid·seq·option·rsv 4 + ext_eid·rsv·s2d 4)
pub const EVT_HDR: usize = 36;
pub const EVT_BSS_BEACON_LOSS: u8 = 0x13;
pub const EVT_SCAN_DONE: u8 = 0x0d;
pub const EVT_SCHED_SCAN_DONE: u8 = 0x23;
pub const EVT_TX_DONE: u8 = 0x0f;
pub const EVT_DBG_MSG: u8 = 0x27;
pub const EVT_LP_INFO: u8 = 0x07;
pub const EVT_COREDUMP: u8 = 0xf0;
pub const EVT_RSSI_NOTIFY: u8 = 0x96;
pub const EXT_EVT_RATE_REPORT: u8 = 0x87;
pub const UNI_EVT_ROC: u8 = 0x27;
/// 이벤트 `option` 의 "UNI 저절로 온 것" 비트
pub const UNI_UNSOLICITED: u8 = 1 << 2;

/// 이벤트 머리
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evt {
    pub eid: u8,
    pub seq: u8,
    pub option: u8,
    pub ext_eid: u8,
}

pub fn evt_hdr(p: &[u8]) -> Option<Evt> {
    if p.len() < EVT_HDR {
        return None;
    }
    Some(Evt { eid: p[28], seq: p[29], option: p[30], ext_eid: p[32] })
}

/// 응답을 기다리는 쪽이 아니라 "저절로 온 이벤트" 처리로 갈 것인가 (리눅스 `mt7921_mcu_rx_event`)
pub fn evt_unsolicited(e: &Evt) -> bool {
    if e.option & UNI_UNSOLICITED != 0 {
        return true;
    }
    if e.eid == 0x6 {
        return false;
    }
    e.ext_eid == EXT_EVT_RATE_REPORT
        || matches!(e.eid, EVT_BSS_BEACON_LOSS | EVT_SCHED_SCAN_DONE | EVT_RSSI_NOTIFY | EVT_SCAN_DONE | EVT_TX_DONE | EVT_DBG_MSG | EVT_COREDUMP | EVT_LP_INFO)
        || e.seq == 0
}

/// 응답의 결과 값 (리눅스 `mt7921_mcu_parse_response`): 패치 세마포어·끝 = 32 번째 바이트, UNI 명령 = 상태 낱말(cid 가 다르면 `None` = 이 응답 아님), 나머지 0
pub fn evt_result(cmd: Cmd, p: &[u8]) -> Option<i32> {
    match cmd {
        Cmd::Legacy(CMD_PATCH_SEM_CONTROL) | Cmd::Legacy(CMD_PATCH_FINISH_REQ) => p.get(32).map(|&b| i32::from(b)),
        Cmd::Uni(cid) if matches!(cid, UNI_DEV_INFO_UPDATE | UNI_BSS_INFO_UPDATE | UNI_STA_REC_UPDATE) => {
            if p.len() < EVT_HDR + 8 {
                return None;
            }
            if u16::from(p[EVT_HDR]) != cid {
                return None;
            }
            Some(le32(&p[EVT_HDR + 4..]) as i32)
        }
        _ => Some(0),
    }
}

/// NIC 능력 응답에서 MAC 주소·안테나 수 (리눅스 `mt7921_mcu_get_nic_capability`): TLV {le32 종류, le32 길이, 자료}, 7 = MAC, 8 = PHY(nss 는 4 번째 바이트)
pub fn parse_nic_cap(p: &[u8]) -> (Option<[u8; 6]>, Option<u8>) {
    let mut mac = None;
    let mut nss = None;
    if p.len() < EVT_HDR + 4 {
        return (mac, nss);
    }
    let n = u16::from_le_bytes([p[EVT_HDR], p[EVT_HDR + 1]]);
    let mut o = EVT_HDR + 4;
    for _ in 0..n {
        if o + 8 > p.len() {
            break;
        }
        let ty = le32(&p[o..]);
        let len = le32(&p[o + 4..]) as usize;
        o += 8;
        if o + len > p.len() {
            break;
        }
        let d = &p[o..o + len];
        match ty {
            7 if len >= 6 => {
                let mut m = [0u8; 6];
                m.copy_from_slice(&d[..6]);
                mac = Some(m);
            }
            8 if len >= 5 => nss = Some(d[4]),
            _ => {}
        }
        o += len;
    }
    (mac, nss)
}

// ---------------------------------------------------------------- 펌웨어 파일

/// 패치 머리 96 바이트 + 구역 64 바이트씩 (빅 엔디언)
pub const PATCH_HDR: usize = 96;
pub const PATCH_SEC: usize = 64;
/// RAM 꼬리말 36 바이트, 영역 40 바이트씩 (리틀 엔디언)
pub const RAM_TRAILER: usize = 36;
pub const RAM_REGION: usize = 40;

pub const DL_MODE_ENCRYPT: u32 = 1 << 0;
pub const DL_MODE_KEY_IDX: u32 = 0x3 << 1;
pub const DL_MODE_RESET_SEC_IV: u32 = 1 << 3;
pub const DL_CONFIG_ENCRY_MODE_SEL: u32 = 1 << 6;
pub const DL_MODE_NEED_RSP: u32 = 1 << 31;
pub const FW_FEATURE_SET_ENCRYPT: u8 = 1 << 0;
pub const FW_FEATURE_SET_KEY_IDX: u8 = 0x3 << 1;
pub const FW_FEATURE_ENCRY_MODE: u8 = 1 << 4;
pub const FW_FEATURE_OVERRIDE_ADDR: u8 = 1 << 5;
pub const FW_FEATURE_NON_DL: u8 = 1 << 6;
pub const FW_START_OVERRIDE: u32 = 1 << 0;

/// 내려 보낼 덩어리 하나 (파일 안 자리·길이, 칩 주소, 내려받기 방식)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seg {
    pub off: usize,
    pub len: usize,
    pub addr: u32,
    pub mode: u32,
}

/// 덩어리 최대 수 (MT7922 RAM 은 6 영역 중 5 개를 보낸다)
pub const MAX_SEGS: usize = 8;

/// 읽은 펌웨어 파일
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwInfo {
    pub segs: [Seg; MAX_SEGS],
    pub n: usize,
    /// RAM: FW_START 의 덮어쓰기 주소(0 = 없음)
    pub override_addr: u32,
    /// 판 이름(RAM fw_ver 10 글자 / 패치 build_date 앞 14 글자) — 기록용
    pub ver: [u8; 16],
    pub ver_len: usize,
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

pub fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn take_ver(info: &mut FwInfo, s: &[u8]) {
    let mut n = 0;
    for &c in s.iter().take(16) {
        if !(0x20..0x7f).contains(&c) {
            break;
        }
        info.ver[n] = c;
        n += 1;
    }
    info.ver_len = n;
}

/// 패치 구역의 내려받기 방식 (리눅스 `mt76_connac2_get_data_mode`)
pub fn patch_data_mode(info: u32) -> u32 {
    let mut mode = DL_MODE_NEED_RSP;
    if info == u32::MAX {
        return mode;
    }
    match info >> 24 {
        0 => {}
        1 => mode |= DL_MODE_ENCRYPT | (((info & 0xff) << 1) & DL_MODE_KEY_IDX) | DL_MODE_RESET_SEC_IV,
        2 => mode |= DL_MODE_ENCRYPT | DL_CONFIG_ENCRY_MODE_SEL | DL_MODE_RESET_SEC_IV,
        _ => {} // 리눅스: "Encryption type not support!" 기록만 하고 그대로 보낸다
    }
    mode
}

/// RAM 영역의 내려받기 방식 (리눅스 `mt76_connac_mcu_gen_dl_mode`, WA 아님)
pub fn ram_data_mode(feature: u8) -> u32 {
    let mut m = 0;
    if feature & FW_FEATURE_SET_ENCRYPT != 0 {
        m |= DL_MODE_ENCRYPT | DL_MODE_RESET_SEC_IV;
    }
    if feature & FW_FEATURE_ENCRY_MODE != 0 {
        m |= DL_CONFIG_ENCRY_MODE_SEL;
    }
    m |= (u32::from((feature & FW_FEATURE_SET_KEY_IDX) >> 1) << 1) & DL_MODE_KEY_IDX;
    m | DL_MODE_NEED_RSP
}

/// 패치 파일 읽기: 구역 종류(아래 16 비트)는 2 여야 하고, 자료가 파일 안에 있어야 한다
pub fn patch_info(fw: &[u8]) -> Option<FwInfo> {
    if fw.len() < PATCH_HDR {
        return None;
    }
    let mut info = FwInfo::default();
    take_ver(&mut info, &fw[0..16]);
    let n = be32(&fw[44..48]) as usize; // desc.n_region (desc 는 40 바이트째부터: patch_ver·subsys·feature·n_region)
    if n == 0 || n > MAX_SEGS {
        return None;
    }
    for (i, seg) in info.segs.iter_mut().enumerate().take(n) {
        let s = PATCH_HDR + i * PATCH_SEC;
        let sec = fw.get(s..s + PATCH_SEC)?;
        if be32(&sec[0..4]) & 0xffff != 2 {
            return None;
        }
        let off = be32(&sec[4..8]) as usize;
        let addr = be32(&sec[12..16]);
        let len = be32(&sec[16..20]) as usize;
        let key = be32(&sec[20..24]);
        if off.checked_add(len).is_none_or(|e| e > fw.len()) {
            return None;
        }
        *seg = Seg { off, len, addr, mode: patch_data_mode(key) };
    }
    info.n = n;
    Some(info)
}

/// RAM 파일 읽기: 끝 36 바이트 꼬리말, 그 앞에 영역 표(40 바이트씩), 자료는 파일 앞에서부터 영역 순서대로 이어진다 (보내지 않는 영역도 자리는 차지)
pub fn ram_info(fw: &[u8]) -> Option<FwInfo> {
    if fw.len() < RAM_TRAILER {
        return None;
    }
    let t = fw.len() - RAM_TRAILER;
    let tr = &fw[t..];
    let nreg = usize::from(tr[2]);
    if nreg == 0 || nreg > MAX_SEGS || nreg * RAM_REGION > t {
        return None;
    }
    let mut info = FwInfo::default();
    take_ver(&mut info, &tr[7..17]);
    let mut off = 0usize;
    for i in 0..nreg {
        let r = &fw[t - (nreg - i) * RAM_REGION..t - (nreg - i - 1) * RAM_REGION];
        let addr = le32(&r[16..20]);
        let len = le32(&r[20..24]) as usize;
        let feat = r[24];
        let here = off;
        off = off.checked_add(len)?;
        if feat & FW_FEATURE_NON_DL != 0 {
            continue;
        }
        if off > t {
            return None;
        }
        if feat & FW_FEATURE_OVERRIDE_ADDR != 0 {
            info.override_addr = addr;
        }
        info.segs[info.n] = Seg { off: here, len, addr, mode: ram_data_mode(feat) };
        info.n += 1;
    }
    Some(info)
}

/// 내려받기 시작 명령 고르기 (리눅스 `mt76_connac_mcu_init_download`: connac2 는 0x200000·0x900000 이면 PATCH_START)
pub fn init_download_cmd(addr: u32) -> u8 {
    if addr == 0x20_0000 || addr == 0x90_0000 { CMD_PATCH_START_REQ } else { CMD_TARGET_ADDRESS_LEN_REQ }
}

/// 내려받기 시작 명령 내용 {le32 주소, 길이, 방식}
pub fn init_download_req(s: &Seg) -> [u8; 12] {
    let mut r = [0u8; 12];
    r[0..4].copy_from_slice(&s.addr.to_le_bytes());
    r[4..8].copy_from_slice(&(s.len as u32).to_le_bytes());
    r[8..12].copy_from_slice(&s.mode.to_le_bytes());
    r
}

// ---------------------------------------------------------------- 명령 내용 (리눅스 구조체와 같은 바이트)

/// 이 드라이버가 쓰는 인터페이스 자리 (리눅스: 첫 vif → idx 0, omac 0, wmm 0, band 0)
pub const BSS_IDX: u8 = 0;
pub const OMAC_IDX: u8 = 0;
/// 우리 쪽 wcid (MT792x_WTBL_RESERVED - vif idx = 19)
pub const OWN_WCID: u16 = 19;
/// 공유기 wcid (전역 0 다음 첫 빈 칸)
pub const AP_WCID: u16 = 1;
/// MT792x_WTBL_SIZE
pub const WTBL_SIZE: u32 = 20;

/// 조그만 바이트 쓰개 (할당 없음)
pub struct W<'a> {
    pub b: &'a mut [u8],
    pub n: usize,
}

impl<'a> W<'a> {
    pub fn new(b: &'a mut [u8]) -> Self {
        Self { b, n: 0 }
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        if self.n < self.b.len() {
            self.b[self.n] = v;
        }
        self.n += 1;
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        for x in v.to_le_bytes() {
            self.u8(x);
        }
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        for x in v.to_le_bytes() {
            self.u8(x);
        }
        self
    }
    pub fn bytes(&mut self, s: &[u8]) -> &mut Self {
        for &x in s {
            self.u8(x);
        }
        self
    }
    pub fn zeros(&mut self, k: usize) -> &mut Self {
        for _ in 0..k {
            self.u8(0);
        }
        self
    }
    /// 다 썼는가(넘치지 않았나)
    pub fn ok(&self) -> bool {
        self.n <= self.b.len()
    }
}

/// UNI DEV_INFO_UPDATE (리눅스 `mt76_connac_mcu_uni_add_dev` 의 dev_req) = 16 바이트
pub fn dev_info_req(out: &mut [u8], mac: &[u8; 6], enable: bool) -> usize {
    let mut w = W::new(out);
    w.u8(OMAC_IDX).u8(0).u16(0); // omac_idx, band_idx, pad
    w.u16(0).u16(12).u8(u8::from(enable)).u8(0).bytes(mac); // DEV_INFO_ACTIVE, len 12, active, link_idx, omac_addr
    w.n
}

pub const CONN_INFRA_STA: u32 = (1 << 0) | (1 << 16);
pub const CONN_INFRA_AP: u32 = (1 << 1) | (1 << 16);
pub const CONN_INFRA_BC: u32 = (1 << 5) | (1 << 16);
/// 2.4 GHz 장치 능력 (리눅스 `mt76_connac_get_phy_mode`: B | G | GN | AX_24G — MT7922 의 sband 능력에서)
pub const PHY_MODE_24G: u8 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6);
/// 2.4 GHz 기본 PHY 종류 (리눅스 `mt76_connac_get_phy_mode_v2`, 공유기 없이 sband 능력: HR_DSSS | ERP | HT | HE)
pub const PHY_TYPE_24G_DEV: u16 = (1 << 0) | (1 << 1) | (1 << 3) | (1 << 4);
/// 공유기(STA_REC PHY) 종류: 우리 결합은 HT 를 쓰지 않으므로 HR_DSSS | ERP
pub const PHY_TYPE_LEGACY: u8 = (1 << 0) | (1 << 1);

/// BSS 기본 TLV (UNI_BSS_INFO_BASIC, 32 바이트) — `mt76_connac_bss_basic_tlv`
#[allow(clippy::too_many_arguments)]
fn bss_basic_tlv(w: &mut W<'_>, active: bool, conn_state: u8, bssid: &[u8; 6], wcid: u16, bcn: u16, dtim: u8, phymode: u8, nonht: u16) {
    w.u16(0).u16(32);
    w.u8(u8::from(active)).u8(OMAC_IDX).u8(OMAC_IDX).u8(0); // active, omac_idx, hw_bss_idx, band_idx
    w.u32(CONN_INFRA_STA);
    w.u8(conn_state).u8(0).bytes(bssid); // conn_state, wmm_idx, bssid
    w.u16(wcid).u16(bcn).u8(dtim).u8(phymode); // bmc_tx_wlan_idx, bcn_interval, dtim, phymode
    w.u16(wcid).u16(nonht).u8(0).u8(0); // sta_idx, nonht_basic_phy, phymode_ext, link_idx
}

/// UNI BSS_INFO_UPDATE — 인터페이스를 더할 때 (리눅스 `uni_add_dev` 의 basic_req: active, conn_state 1, BSSID 0) = 36 바이트
pub fn bss_dev_req(out: &mut [u8], enable: bool) -> usize {
    let mut w = W::new(out);
    w.u8(BSS_IDX).zeros(3);
    bss_basic_tlv(&mut w, enable, 1, &[0; 6], OWN_WCID, 0, 0, 0, 0);
    w.n
}

/// UNI BSS_INFO_UPDATE — 결합했을 때 (리눅스 `mt76_connac_mcu_uni_add_bss`: basic + qos) = 44 바이트
pub fn bss_assoc_req(out: &mut [u8], bssid: &[u8; 6], enable: bool, bcn: u16, dtim: u8, qos: bool) -> usize {
    let mut w = W::new(out);
    w.u8(BSS_IDX).zeros(3);
    bss_basic_tlv(&mut w, true, u8::from(!enable), bssid, OWN_WCID, bcn, dtim, PHY_MODE_24G, PHY_TYPE_24G_DEV);
    w.u16(15).u16(8).u8(u8::from(qos)).zeros(3); // UNI_BSS_INFO_QBSS
    w.n
}

/// UNI BSS_INFO_UPDATE — 채널 (리눅스 `mt76_connac_mcu_uni_set_chctx` RLM TLV, 20 MHz) = 20 바이트
pub fn bss_rlm_req(out: &mut [u8], ch: u8, nss: u8) -> usize {
    let mut w = W::new(out);
    w.u8(BSS_IDX).zeros(3);
    let mask = if (1..=4).contains(&nss) { (1u8 << nss) - 1 } else { 3 };
    w.u16(2).u16(16); // UNI_BSS_INFO_RLM
    w.u8(ch).u8(ch).u8(0).u8(0); // control, center, center2, bw = CMD_CBW_20MHZ
    w.u8(mask.count_ones() as u8).u8(mask).u8(1).u8(0); // tx_streams, rx_streams(chainmask), short_st, ht_op_info (20 MHz = 0)
    w.u8(0).u8(0).zeros(2); // sco, band = NL80211_BAND_2GHZ, pad
    w.n
}

/// STA_REC 명령에 넣을 것
#[derive(Clone, Copy, Debug)]
pub struct StaRec {
    pub wcid: u16,
    /// 공유기(참) · 우리 자신(거짓, 리눅스 `sta == NULL`)
    pub is_ap: bool,
    pub enable: bool,
    /// 0 NONE · 2 ASSOC
    pub state: u8,
    pub newly: bool,
    pub peer: [u8; 6],
    pub aid: u16,
    pub rcpi: u8,
    /// 공유기 기본 속도(비트 표, 2.4G: 0..3 CCK, 4.. OFDM)
    pub basic_rates: u16,
}

/// UNI STA_REC_UPDATE (리눅스 `mt76_connac_mcu_sta_cmd`): 머리 + BASIC (+ PHY·RA·STATE) + WTBL(GENERIC·RX·HDR_TRANS)
pub fn sta_rec_req(out: &mut [u8], s: &StaRec) -> usize {
    let mut w = W::new(out);
    let lo = (s.wcid & 0xff) as u8;
    let hi = ((s.wcid >> 8) & 0x7) as u8;
    let muar = if s.is_ap { OMAC_IDX } else { 0xe };
    // sta_req_hdr: tlv_num 은 끝에 채운다
    w.u8(BSS_IDX).u8(lo).u16(0).u8(1).u8(muar).u8(hi).u8(0);
    let mut ntlv: u16 = 0;
    // STA_REC_BASIC (20)
    let mut extra = 1u16; // EXTRA_INFO_VER
    let conn_state = if s.enable { 2 } else { 0 }; // PORT_SECURE / DISCONNECT
    if s.newly && conn_state != 0 {
        extra |= 2; // EXTRA_INFO_NEW
    }
    w.u16(0).u16(20).u32(if s.is_ap { CONN_INFRA_AP } else { CONN_INFRA_BC });
    w.u8(conn_state).u8(0).u16(s.aid).bytes(&s.peer).u16(extra);
    ntlv += 1;
    if s.is_ap && s.enable {
        // STA_REC_PHY (12): basic_rate, phy_type, ampdu, rts_policy, rcpi, max_ampdu_len, rsv
        w.u16(0x15).u16(12).u16(s.basic_rates).u8(PHY_TYPE_LEGACY).u8(0).u8(0).u8(s.rcpi).u8(0).u8(0);
        // STA_REC_RA (16): legacy = OFDM(13:6) | CCK(3:0), rx_mcs_bitmask[10]
        w.u16(1).u16(16).u16((0xff << 6) | 0xf).zeros(10);
        // STA_REC_STATE (12): flags, state, vht_opmode, action, rsv
        w.u16(7).u16(12).u32(0).u8(s.state).u8(0).u8(0).u8(0);
        ntlv += 3;
    }
    // STA_REC_WTBL (tlv 머리 4 + wtbl_req_hdr 8 + 겹 TLV)
    let wtbl_len: u16 = 4 + 8 + if s.enable { 20 + 12 + 8 } else { 0 };
    w.u16(0x0d).u16(wtbl_len);
    w.u8(lo).u8(1).u16(if s.enable { 3 } else { 0 }).u8(hi).zeros(3); // WTBL_RESET_AND_SET
    ntlv += 1;
    if s.enable {
        // WTBL_GENERIC (20): peer_addr, muar_idx, skip_tx, cf_ack, qos, mesh, adm, partial_aid, baf_en, aad_om
        w.u16(0).u16(20).bytes(&s.peer).u8(muar).u8(0).u8(0).u8(0).u8(0).u8(0).u16(s.aid).u8(0).u8(0);
        // WTBL_RX (12): rcid, rca1, rca2, rv, rsv[4]
        w.u16(1).u16(12).u8(0).u8(1).u8(1).u8(1).zeros(4);
        // WTBL_HDR_TRANS (8): to_ds = 1 (스테이션), from_ds 0, no_rx_trans 1 (머리 바꾸기 안 씀)
        w.u16(6).u16(8).u8(1).u8(0).u8(1).u8(0);
    }
    if !w.ok() {
        return 0;
    }
    let n = w.n;
    out[2..4].copy_from_slice(&ntlv.to_le_bytes());
    n
}

/// UNI ROC 얻기 (리눅스 `mt7921_mcu_set_roc`, JOIN, 2.4 GHz 20 MHz) = 28 바이트
pub fn roc_acquire_req(out: &mut [u8], ch: u8, token: u8, ms: u32) -> usize {
    let mut w = W::new(out);
    w.zeros(4);
    w.u16(0).u16(24); // UNI_ROC_ACQUIRE
    w.u8(BSS_IDX).u8(token).u8(ch).u8(0); // bss_idx, tokenid, control_channel, sco
    w.u8(1).u8(0).u8(ch).u8(0); // band 1 (2.4G), bw 20, center_chan, center_chan2
    w.u8(0).u8(ch).u8(0).u8(0); // bw_from_ap, center_chan_from_ap, center_chan2_from_ap, reqtype JOIN
    w.u32(ms).u8(0xff).zeros(3); // maxinterval, dbdcband auto
    w.n
}

/// UNI ROC 놓기 (리눅스 `mt7921_mcu_abort_roc`) = 16 바이트
pub fn roc_abort_req(out: &mut [u8], token: u8) -> usize {
    let mut w = W::new(out);
    w.zeros(4);
    w.u16(1).u16(12).u8(BSS_IDX).u8(token).u8(0xff).zeros(5);
    w.n
}

/// 하드웨어 스캔 요청 크기 (`struct mt76_connac_hw_scan_req`)
pub const SCAN_REQ_LEN: usize = 1186;

/// CE START_HW_SCAN (리눅스 `mt76_connac_mcu_hw_scan`: 와일드카드 SSID 하나 → 능동 스캔, 1~13 번 채널, connac2 = SPLIT_SCAN, 시간은 펌웨어 기본)
pub fn scan_req(out: &mut [u8], seq: u8, ies: &[u8]) -> usize {
    if out.len() < SCAN_REQ_LEN || ies.len() > 600 {
        return 0;
    }
    out[..SCAN_REQ_LEN].fill(0);
    out[0] = seq & 0x7f; // seq_num | band_idx(0) << 7
    out[1] = BSS_IDX;
    out[2] = 1; // 능동
    out[3] = 1 << 0; // ssid_type = 와일드카드
    out[4] = 0; // ssids_num (길이 0 인 SSID 는 넣지 않는다)
    out[5] = 2; // probe_req_num
    out[6] = 1 << 5; // SCAN_FUNC_SPLIT_SCAN
    out[7] = 1; // version
    // 152 probe_delay, 154 dwell, 156 timeout = 0 (connac2)
    out[158] = 4; // channel_type = 지정 채널
    out[159] = 13;
    for i in 0..13 {
        out[160 + 2 * i] = 1; // band 2.4G
        out[161 + 2 * i] = (i + 1) as u8;
    }
    out[224..226].copy_from_slice(&(ies.len() as u16).to_le_bytes());
    out[226..226 + ies.len()].copy_from_slice(ies);
    // 826 ext_channels_num 0, 827 ext_ssids_num 0, 828 min dwell 0
    out[1110..1116].copy_from_slice(&[0xff; 6]); // bssid = 방송
    SCAN_REQ_LEN
}

/// probe request 에 붙일 IE: 지원 속도 8 개 + 확장 속도 4 개 (mac80211 이 만드는 것 중 레거시 부분)
pub const SCAN_IES: [u8; 16] = [1, 8, 0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24, 50, 4, 0x30, 0x48, 0x60, 0x6c];

/// CE SET_CHAN_DOMAIN (리눅스 `mt76_connac_mcu_set_channel_domain`): 머리 12 + 채널마다 8 (2.4 GHz 1~13 만)
pub fn chan_domain_req(out: &mut [u8]) -> usize {
    let mut w = W::new(out);
    w.bytes(b"00").zeros(2); // alpha2 "00" (세계)
    w.u8(0).u8(3).u8(3).u8(0); // bw_2g 20/40, bw_5g, bw_6g, pad
    w.u8(13).u8(0).u8(0).u8(0); // n_2ch, n_5ch, n_6ch, pad2
    for ch in 1..=13u16 {
        w.u16(ch).u16(0).u32(0);
    }
    w.n
}

/// EXT SET_RX_PATH 채널 정보 (리눅스 `mt7921_mcu_set_chan_info`) = 76 바이트
pub fn chan_info_req(out: &mut [u8], ch: u8, nss: u8) -> usize {
    let mut w = W::new(out);
    let mask = if (1..=4).contains(&nss) { (1u8 << nss) - 1 } else { 3 };
    w.u8(ch).u8(ch).u8(0).u8(mask.count_ones() as u8).u8(mask).u8(0).u8(0).u8(0); // control, center, bw 20, tx_streams, rx_streams(mask), switch_reason NORMAL, band_idx, center2
    w.u16(0).u8(0).u8(0).u32(0); // cac_case, channel_band (2.4G = 0), rsv0, outband_freq
    w.u8(0).u8(0).u8(0).zeros(57); // txpower_drop, ap_bw, ap_center_ch, rsv1
    w.n
}

/// CE CHIP_CONFIG 문자열 명령 (리눅스 `mt76_connac_mcu_chip_config`: id 0, type 0, resp_type 0, data_size 0, data[320])
pub fn chip_config_req(out: &mut [u8], s: &str) -> usize {
    let mut w = W::new(out);
    w.u16(0).u8(0).u8(0).u16(0).u16(0);
    let b = s.as_bytes();
    let n = b.len().min(319);
    w.bytes(&b[..n]).zeros(320 - n);
    w.n
}

/// CE SET_RX_FILTER (리눅스 `mt7921_mcu_set_rxfilter`) = 68 바이트
pub fn rx_filter_req(out: &mut [u8], fif: u32, bit_op: u8, bit_map: u32) -> usize {
    let mut w = W::new(out);
    w.zeros(4).u8(if fif != 0 { 1 } else { 2 }).zeros(3).u32(fif).u32(bit_map).u8(bit_op).zeros(51);
    w.n
}

// ---------------------------------------------------------------- 송신 TXD (리눅스 `mt76_connac2_mac_write_txwi` + `mt76_connac_write_hw_txp`)

pub const TXD_SIZE: usize = 32;
/// TXD + hw_txp (msdu_id 4 개 + 포인터 2 쌍)
pub const TXWI_SIZE: usize = 64;
/// 큐: 관리·EAPOL = VO(AC03), 데이터 = BE(AC01) (`mt76_connac_lmac_mapping`)
pub const LMAC_AC01: u32 = 1;
pub const LMAC_AC03: u32 = 3;
/// OFDM 6M 고정 속도 값 (MODE 1, 인덱스 0xb) / CCK 1M (0)
pub const RATE_OFDM6: u32 = (1 << 6) | 0xb;
pub const RATE_CCK1: u32 = 0;

/// 802.11 프레임 하나의 TXWI (64 바이트). `frame_pa` = 프레임 장치 주소, `token` = 송신 표 번호. 고정 속도 `rate`.
pub fn build_txwi(out: &mut [u8; TXWI_SIZE], fr: &[u8], q_idx: u32, wcid: u16, token: u16, frame_pa: u32, rate: u32) {
    out.fill(0);
    let fc0 = fr[0];
    let ftype = u32::from((fc0 >> 2) & 3);
    let stype = u32::from((fc0 >> 4) & 0xf);
    let hdrlen = if ftype == 2 && fc0 & 0x80 != 0 { 26u32 } else { 24 };
    let multicast = fr[4] & 1 != 0;
    let dw0 = ((fr.len() + TXD_SIZE) as u32 & 0xffff) | (q_idx << 25); // PKT_FMT 0 = CT
    let dw1 = (1u32 << 31) | (u32::from(wcid) & 0x3ff) | (u32::from(OMAC_IDX) << 24) | (2 << 16) | ((hdrlen / 2) << 11);
    // 고정 속도: 리눅스는 데이터가 아니거나 방송일 때만. 이 드라이버는 데이터도 고정 (아래 `Mt7921::tx_data` 설명)
    let dw2 = (ftype << 4) | stype | (u32::from(multicast) << 10) | (1 << 31) | (1 << 13); // FRAME_TYPE, SUB_TYPE, MULTICAST, FIX_RATE, HTC_VLD
    let dw3 = (15u32 << 11) | (1 << 28); // REM_TX_COUNT 15, BA_DISABLE (고정 속도)
    let dw5 = 0u32; // PID 0 (상태 보고 안 받음)
    let dw6 = (1u32 << 2) | ((rate & 0x3fff) << 16); // FIXED_BW, TX_RATE
    let dw7 = (ftype << 20) | (stype << 16) | (24 << 11); // TYPE, SUB_TYPE, SPE_IDX 24 (2 경로)
    for (i, v) in [dw0, dw1, dw2, dw3, 0, dw5, dw6, dw7].iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    // hw_txp: msdu_id[0] = token | VALID, ptr[0].buf0 = 프레임, len0 = 길이 | LAST
    out[32..34].copy_from_slice(&(token | 0x8000).to_le_bytes());
    out[40..44].copy_from_slice(&frame_pa.to_le_bytes());
    out[44..46].copy_from_slice(&((fr.len() as u16 & 0xfff) | 0x8000).to_le_bytes());
}

/// 안테나 수(nss)에 맞는 SPE_IDX (리눅스 `mt76_connac_spe_idx(antenna_mask)`: 표 값이 0 이고 경로가 둘 이상이면 24).
/// 2x2 칩(MT7921·MT7922)은 24, 한 경로 칩은 0 (WF0).
pub fn spe_idx(nss: u8) -> u32 {
    const ANT_TO_SPE: [u8; 16] = [0, 0, 1, 0, 3, 2, 4, 0, 9, 8, 6, 10, 16, 12, 18, 0];
    let mask = if (1..=4).contains(&nss) { (1u8 << nss) - 1 } else { 3 };
    let s = ANT_TO_SPE[usize::from(mask)];
    if s == 0 && mask.count_ones() > 1 { 24 } else { u32::from(s) }
}

/// TXWI 의 SPE_IDX (TXD7 15:11) 바꾸기
pub fn txwi_set_spe(out: &mut [u8; TXWI_SIZE], spe: u32) {
    let dw7 = (le32(&out[28..]) & !(0x1f << 11)) | ((spe & 0x1f) << 11);
    out[28..32].copy_from_slice(&dw7.to_le_bytes());
}

// ---------------------------------------------------------------- 수신 서술자

pub const PKT_TYPE_TXS: u32 = 0;
pub const PKT_TYPE_NORMAL: u32 = 2;
pub const PKT_TYPE_TXRX_NOTIFY: u32 = 6;
pub const PKT_TYPE_RX_EVENT: u32 = 7;

/// 수신 묶음 종류 (리눅스 `mt7921_queue_rx_skb`: RX_EVENT + flag 1 = NORMAL_MCU)
pub fn pkt_type(rxd0: u32) -> u32 {
    let t = rxd0 >> 27;
    if t == PKT_TYPE_RX_EVENT && (rxd0 >> 16) & 0xf == 1 { PKT_TYPE_NORMAL } else { t }
}

/// 일반 프레임 읽은 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RxInfo {
    /// 802.11 프레임 시작 자리
    pub off: usize,
    /// 채널 번호 (RXD3 CH_FREQ)
    pub chan: u8,
    /// dBm (P-RXV RCPI0, 없으면 -70)
    pub rssi: i32,
    /// 칩이 풀었다(IV·MIC 떼어 냄)
    pub decrypted: bool,
    /// 칩이 이더넷 머리로 바꿨다
    pub hdr_trans: bool,
    /// A-MSDU 조각
    pub amsdu: bool,
}

/// 일반 프레임 수신 서술자 읽기 (리눅스 `mt7921_mac_fill_rx` 의 앞머리 계산). 버릴 것이면 `None`.
pub fn parse_rxd(p: &[u8]) -> Option<RxInfo> {
    if p.len() < 24 {
        return None;
    }
    let rxd1 = le32(&p[4..]);
    let rxd2 = le32(&p[8..]);
    let rxd3 = le32(&p[12..]);
    let rxd4 = le32(&p[16..]);
    if rxd1 & (1 << 28) != 0 || rxd2 & (1 << 23) != 0 || rxd2 & (1 << 24) != 0 || rxd1 & (1 << 27) != 0 {
        return None; // 밴드 1, A-MSDU 오류, 최대 길이 오류, FCS 오류
    }
    let hdr_trans = rxd2 & (1 << 13) != 0;
    if hdr_trans && rxd1 & (1 << 23) != 0 {
        return None;
    }
    let sec = (rxd1 >> 16) & 0x1f;
    let decrypted = sec != 0 && rxd1 & ((1 << 23) | (1 << 24)) == 0;
    let mut o = 24usize;
    if rxd1 & (1 << 14) != 0 {
        o += 16; // G4
    }
    if rxd1 & (1 << 11) != 0 {
        o += 16; // G1
    }
    if rxd1 & (1 << 12) != 0 {
        o += 8; // G2
    }
    let mut rssi = -70;
    if rxd1 & (1 << 13) != 0 {
        // G3 P-RXV (2 낱말), RCPI 는 두 번째 낱말 (G5 가 있으면 G5 첫 낱말)
        let mut v1 = if o + 8 <= p.len() { le32(&p[o + 4..]) } else { 0 };
        o += 8;
        if rxd1 & (1 << 15) != 0 {
            o += 24;
            if o + 4 <= p.len() {
                v1 = le32(&p[o..]);
            }
            o += 48;
        }
        let rcpi = (v1 & 0xff) as i32;
        if rcpi != 0 {
            rssi = (rcpi - 220) / 2;
        }
    }
    if o >= p.len() {
        return None;
    }
    let pad = ((rxd2 >> 14) & 3) as usize;
    let off = o + 2 * pad;
    if off > p.len() {
        return None;
    }
    Some(RxInfo { off, chan: ((rxd3 >> 8) & 0xff) as u8, rssi, decrypted, hdr_trans, amsdu: rxd4 & 3 != 0 })
}

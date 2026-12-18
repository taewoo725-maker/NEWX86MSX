// made in Kim.T.W. 수정일 : 2026-12-18
//! 인텔 7000 집안(AC 3165·7265D, 펌웨어 `iwlwifi-7265D-29`) 명령·레지스터·바이트 모양 — 리눅스 iwlwifi `pcie/trans.c`·`pcie/tx.c`·`pcie/rx.c`·
//! `mvm/fw.c`·`mvm/nvm.c`·`mvm/scan.c`·`mvm/mac-ctxt.c`·`mvm/phy-ctxt.c`·`mvm/binding.c`·`mvm/sta.c`·`mvm/time-event.c`·`mvm/quota.c`·`mvm/sf.c`·
//! `mvm/tx.c`·`mvm/rx.c`·`iwl-phy-db.c`·`iwl-nvm-parse.c` 와 `fw/api/*.h` 의 구조체를 옮겼다
//! (SPDX GPL-2.0 OR BSD-3-Clause, Copyright Intel Corporation · Intel Mobile Communications GmbH · Intel Deutschland GmbH, THIRD-PARTY-NOTICES 참조).
//!
//! 22000 집안([`crate::iwl_cmd`])과 다른 점: 묶음 0 명령은 **4 바이트 머리**(번호·묶음·순번), TFD 는 128 바이트(TB 20 개, 6 바이트씩),
//! 바이트 수 표는 31 큐 한 덩이(4 바이트 단위 + STA 번호), 수신은 4 바이트 빈 칸 링 하나, 명령은 옛 mvm 판(MAC_CONTEXT·BINDING·ADD_STA v7·LMAC 스캔).

use crate::iwl_cmd::{get16, get32};

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

// ---------------------------------------------------------------- CSR (7000 만 쓰는 것)
pub const CSR_DRAM_INT_TBL: u32 = 0x0a0;
pub const GIO_CHICKEN_DIS_L0S_EXIT_TIMER: u32 = 0x2000_0000;
/// 펌웨어 조각 DMA 끝 (`CSR_INT_BIT_FH_TX`)
pub const INT_FH_TX: u32 = 1 << 27;
pub const FH_INT_TX_MASK: u32 = 0x3;
pub const HBUS_TARG_MEM_WADDR: u32 = 0x410;
pub const HBUS_TARG_MEM_WDAT: u32 = 0x418;

// ---------------------------------------------------------------- FH (DMA 엔진)
/// 송신 채널 설정 (`FH_TCSR_CHNL_TX_CONFIG_REG(ch)`)
pub const fn fh_tx_config(ch: u32) -> u32 {
    0x1D00 + 0x20 * ch
}
/// 서비스 채널 9 (펌웨어 싣기)
pub const FH_SRVC_CHNL: u32 = 9;
pub const FH_SRVC_SRAM_ADDR: u32 = 0x19C8;
pub const FH_TFDIB_CTRL0: u32 = 0x1900 + 8 * FH_SRVC_CHNL;
pub const FH_TFDIB_CTRL1: u32 = FH_TFDIB_CTRL0 + 4;
pub const FH_TX_BUF_STS: u32 = 0x1D00 + 0x20 * FH_SRVC_CHNL + 8;
/// `(1 << 20) | (1 << 12) | VALID(3)` — TB 하나, 버퍼 하나
pub const FH_TX_BUF_STS_VAL: u32 = 0x0010_1003;
/// 채널 켬 | 크레딧 끔 | 끝나면 끼어들기 (`iwl_pcie_load_firmware_chunk_fh`)
pub const FH_TX_CONFIG_LOAD: u32 = 0x8010_0000;
/// 채널 켬 | 크레딧 켬 (`iwl_pcie_tx_start`)
pub const FH_TX_CONFIG_RUN: u32 = 0x8000_0008;
pub const FH_KW_MEM_ADDR: u32 = 0x197C;
pub const FH_TSSR_TX_STATUS: u32 = 0x1EB0;
pub const FH_TX_CHICKEN_BITS: u32 = 0x1E98;
pub const FH_TX_CHICKEN_SCD_AUTO_RETRY_EN: u32 = 0x2;
/// 송신 링 바닥 주소 (`FH_MEM_CBBC_QUEUE`)
pub const fn fh_cbbc(q: u32) -> u32 {
    if q < 16 {
        0x19D0 + 4 * q
    } else if q < 20 {
        0x1BF0 + 4 * (q - 16)
    } else {
        0x1B20 + 4 * (q - 20)
    }
}
// 수신 (한 줄 링)
pub const FH_RX_STTS_WPTR: u32 = 0x1BC0;
pub const FH_RX_RBDCB_BASE: u32 = 0x1BC4;
pub const FH_RX_WPTR: u32 = 0x1BC8;
pub const FH_RX_RDPTR: u32 = 0x1BCC;
pub const FH_RX_CONFIG: u32 = 0x1C00;
pub const FH_RX_RBDCB_WPTR: u32 = 0x1C08;
pub const FH_RX_FLUSH: u32 = 0x1C10;
pub const FH_RX_STATUS: u32 = 0x1C44;
pub const FH_RX_STATUS_IDLE: u32 = 0x0100_0000;
/// 켬 | 빈 RXF 무시 | 호스트 끼어들기 | 4K 버퍼 | 시간 0x11 | 링 2^8 (`iwl_pcie_rx_hw_init`)
pub const FH_RX_CONFIG_VAL: u32 = 0x8080_1114;

// ---------------------------------------------------------------- PRPH
pub const APMG_CLK_EN: u32 = 0x3004;
pub const APMG_CLK_DIS: u32 = 0x3008;
pub const APMG_PS_CTRL: u32 = 0x300C;
pub const APMG_PCIDEV_STT: u32 = 0x3010;
pub const APMG_RTC_INT_STT: u32 = 0x301C;
pub const APMG_CLK_DMA_RQT: u32 = 0x200;
pub const APMG_PS_VAL_MSK: u32 = 0x0300_0000;
pub const APMG_PS_EARLY_PWR_OFF_RESET_DIS: u32 = 0x0040_0000;
pub const APMG_STT_L1_ACT_DIS: u32 = 0x800;
pub const APMG_STT_WAKE_ME: u32 = 0x4000;
pub const APMG_RTC_INT_RFKILL: u32 = 0x1000_0000;
/// 0x40000~0x57FFF 로 싣는 동안 켜는 비트 (`LMPM_CHICK` · `EXTENDED_ADDR_SPACE`)
pub const LMPM_CHICK: u32 = 0xA01FF8;
pub const FW_MEM_EXT_START: u32 = 0x40000;
pub const FW_MEM_EXT_END: u32 = 0x57FFF;
// 스케줄러
pub const SCD_SRAM_BASE: u32 = 0xA02C00;
pub const SCD_DRAM_BASE: u32 = 0xA02C08;
pub const SCD_TXFACT: u32 = 0xA02C10;
pub const fn scd_rdptr(q: u32) -> u32 {
    0xA02C68 + 4 * q
}
pub const fn scd_status(q: u32) -> u32 {
    0xA02D0C + 4 * q
}
pub const SCD_GP_CTRL: u32 = 0xA02DA8;
pub const SCD_GP_AUTO_ACTIVE: u32 = 1 << 18;
pub const SCD_GP_31_QUEUES: u32 = 1 << 0;
pub const SCD_AGGR_SEL: u32 = 0xA02E48;
pub const SCD_EN_CTRL: u32 = 0xA02E54;
/// SCD SRAM: 큐 문맥 0x600~, 0x81C 까지 지운다 (31 큐)
pub const SCD_CTX_OFF: u32 = 0x600;
pub const SCD_CLEAR_DWORDS: usize = 135;
/// 명령 큐 상태: ACTIVE | FIFO 7 | WSL | 0x017F0000
pub const SCD_CMDQ_STATUS: u32 = (1 << 3) | 7 | (1 << 4) | 0x017F_0000;
pub const SCD_INACTIVE: u32 = 1 << 19;
/// 창 64 · 프레임 64
pub const SCD_CTX2_64: u32 = 0x0040_0040;

// ---------------------------------------------------------------- DQA 큐·FIFO
pub const Q_CMD: u16 = 0;
pub const Q_AUX: u16 = 1;
pub const Q_BSS: u16 = 4;
pub const Q_MGMT: u16 = 5;
pub const N_QUEUES: u32 = 31;
pub const FIFO_BE: u8 = 1;
pub const FIFO_VO: u8 = 3;
pub const FIFO_MCAST: u8 = 5;
/// STA: 공유기 0, 보조(스캔) 1
pub const STA_AP: u8 = 0;
pub const STA_AUX: u8 = 1;
/// MAC 문맥 번호 (보조 STA 는 `MAC_INDEX_AUX` 4)
pub const MAC_INDEX_AUX: u32 = 4;
pub const TID_NON_QOS: u8 = 8;

// ---------------------------------------------------------------- 명령 번호 (위 8 비트 = 묶음, 0 이면 4 바이트 머리)
pub const fn wide(grp: u8, cmd: u8) -> u16 {
    (grp as u16) << 8 | cmd as u16
}
pub const C_PHY_CONTEXT: u16 = 0x08;
pub const C_ADD_STA: u16 = 0x18;
pub const C_REMOVE_STA: u16 = 0x19;
pub const C_SCD_QUEUE_CFG: u16 = 0x1d;
pub const C_TXPATH_FLUSH: u16 = 0x1e;
pub const C_MAC_CONTEXT: u16 = 0x28;
pub const C_TIME_EVENT: u16 = 0x29;
pub const C_BINDING: u16 = 0x2b;
pub const C_TIME_QUOTA: u16 = 0x2c;
pub const C_SCAN_REQ: u16 = 0x51;
pub const C_SCAN_ABORT: u16 = 0x52;
pub const C_PHY_CFG: u16 = 0x6a;
pub const C_PHY_DB: u16 = 0x6c;
pub const C_POWER_TABLE: u16 = 0x77;
pub const C_NVM_ACCESS: u16 = 0x88;
pub const C_TX_ANT: u16 = 0x98;
pub const C_BT_CONFIG: u16 = 0x9b;
pub const C_MCC_UPDATE: u16 = 0xc8;
pub const C_MAC_PM_POWER: u16 = 0xa9;
pub const C_BEACON_FILTER: u16 = 0xd2;
pub const C_SF_CFG: u16 = 0xd1;
pub const C_TEMP_THS: u16 = wide(4, 0x04);
pub const C_DQA_ENABLE: u16 = wide(5, 0x00);
// 알림 (묶음 0)
pub const N_ALIVE: u8 = 0x01;
pub const N_REPLY_ERROR: u8 = 0x02;
pub const N_INIT_COMPLETE: u8 = 0x04;
pub const N_TX: u8 = 0x1c;
pub const N_TIME_EVENT: u8 = 0x2a;
pub const N_CALIB_RES: u8 = 0x6b;
pub const N_SCAN_COMPLETE: u8 = 0x6d;
pub const N_RX_PHY: u8 = 0xc0;
pub const N_RX_MPDU: u8 = 0xc1;

pub const ACT_ADD: u32 = 1;
pub const ACT_MODIFY: u32 = 2;
pub const ACT_REMOVE: u32 = 3;

// ---------------------------------------------------------------- 머리·TFD·바이트 수
/// 명령 머리: 묶음 0 → 4 바이트 `{cmd, 0, seq}`, 아니면 8 바이트 넓은 머리 (`iwl_pcie_enqueue_hcmd`). 머리 길이를 돌려준다.
pub fn cmd_hdr(b: &mut [u8], id: u16, seq: u16, len: u16, ver: u8) -> usize {
    b[0] = id as u8;
    b[1] = (id >> 8) as u8;
    put16(b, 2, seq);
    if id >> 8 == 0 {
        return 4;
    }
    put16(b, 4, len);
    b[6] = 0;
    b[7] = ver;
    8
}

pub const TFD_SIZE: usize = 128;
pub const TFD_MAX_TBS: usize = 20;
/// TB0 = 앞 20 바이트 (`IWL_FIRST_TB_SIZE`)
pub const FIRST_TB: usize = 20;

/// 1세대 TFD (`struct iwl_tfd`): +3 TB 수, TB i 는 +4+6i 에 주소 아래 32 비트 · +8+6i 에 `길이 << 4 | 주소 위 4 비트`
pub fn tfd(b: &mut [u8; TFD_SIZE], tbs: &[(u32, u16)]) {
    b.fill(0);
    let n = tbs.len().min(TFD_MAX_TBS);
    b[3] = n as u8;
    for (i, &(a, l)) in tbs[..n].iter().enumerate() {
        put32(b, 4 + 6 * i, a);
        put16(b, 8 + 6 * i, (l & 0xFFF) << 4);
    }
}

/// 큐당 바이트 수 칸 (256 + 앞 64 칸 겹침, `TFD_QUEUE_BC_SIZE`)
pub const BC_PER_Q: usize = 320;
pub const BC_TBL_BYTES: usize = N_QUEUES as usize * BC_PER_Q * 2;

/// 바이트 수 칸 (`iwl_pcie_txq_update_byte_cnt_tbl`, 7000: 4 바이트 단위): (프레임 + FCS 4 + 구분 4) / 4 올림 | STA << 12
pub fn bc_entry(frame_len: usize, sta: u8) -> u16 {
    ((frame_len + 8).div_ceil(4) as u16 & 0xFFF) | u16::from(sta) << 12
}

// ---------------------------------------------------------------- 켜기 명령
/// NVM_ACCESS 읽기 (`iwl_nvm_access_cmd`, 8 바이트): op 0 · target 0 · 구역 · 자리 · 길이
pub fn nvm_read(b: &mut [u8], section: u16, offset: u16, len: u16) -> usize {
    b[..8].fill(0);
    put16(b, 2, section);
    put16(b, 4, offset);
    put16(b, 6, len);
    8
}

/// NVM_ACCESS 응답 (`iwl_nvm_access_resp`): (자리, 길이, 상태). 데이터는 +8.
pub fn parse_nvm_rsp(r: &[u8]) -> Option<(u16, u16, u16)> {
    if r.len() < 8 {
        return None;
    }
    let (off, len, st) = (get16(r, 0), get16(r, 2), get16(r, 6));
    if r.len() < 8 + usize::from(len) {
        return None;
    }
    Some((off, len, st))
}

/// HW 구역(0)의 MAC (낱말 0x15, 16 비트 짝이 뒤집혀 있다 — `iwl_set_hw_address` "214365")
pub fn nvm_mac(hw: &[u8]) -> Option<[u8; 6]> {
    let h = hw.get(0x2A..0x30)?;
    Some([h[1], h[0], h[3], h[2], h[5], h[4]])
}

/// SW 구역(1): (판, SKU 비트, 채널 39 칸의 깃발 시작 자리 0x40)
pub fn nvm_sw(sw: &[u8]) -> Option<(u16, u16)> {
    Some((get16(sw.get(..2)?, 0), get16(sw.get(4..6)?, 0)))
}
pub const NVM_SKU_5GHZ: u16 = 1 << 1;

/// PHY_CONFIGURATION v1 (12 바이트): phy_cfg · 보정 흐름 · 보정 사건
pub fn phy_cfg(b: &mut [u8], phy: u32, flow: u32, event: u32) -> usize {
    put32(b, 0, phy);
    put32(b, 4, flow);
    put32(b, 8, event);
    12
}

/// PHY_DB 한 칸 (`iwl_phy_db_cmd`): 종류 · 길이 · 받은 그대로
pub fn phy_db(b: &mut [u8], ty: u16, data: &[u8]) -> usize {
    put16(b, 0, ty);
    put16(b, 2, data.len() as u16);
    b[4..4 + data.len()].copy_from_slice(data);
    4 + data.len()
}

/// SF_CFG v2 (92 바이트), MAC 없음 → `SF_INIT_OFF` (`iwl_mvm_fill_sf_command`)
pub fn sf_cfg_init_off(b: &mut [u8]) -> usize {
    b[..92].fill(0);
    put32(b, 0, 3);
    put32(b, 4, 4096);
    put32(b, 8, 8192);
    for i in 0..10 {
        put32(b, 12 + 4 * i, 1_000_000);
    }
    for s in 0..5 {
        put32(b, 52 + 8 * s, 400);
        put32(b, 56 + 8 * s, 160);
    }
    92
}

/// DQA 켜기 (명령 큐 0) · 온도 문턱 (20 바이트 0 — CT-kill 을 펌웨어에 맡김) · 장치 전원 (0 = 늘 깨어 있음)
pub fn zeros(b: &mut [u8], n: usize) -> usize {
    b[..n].fill(0);
    n
}

/// MAC_PM_POWER_TABLE (`iwl_mac_power_cmd_v2`, 40 바이트): MAC 0, 늘 깨어 있음(깃발 0), keep-alive 25 초 (`POWER_KEEP_ALIVE_PERIOD_SEC`)
pub fn mac_power(b: &mut [u8]) -> usize {
    b[..40].fill(0);
    put16(b, 6, 25);
    40
}

/// 비콘 거르기 끔 (`iwl_beacon_filter_cmd` 모두 0): API 47(BEACON_FILTER_V4) 이면 60 바이트, 아니면 44
pub fn beacon_filter_off(b: &mut [u8], v4: bool) -> usize {
    let n = if v4 { 60 } else { 44 };
    b[..n].fill(0);
    n
}

/// SCD_QUEUE_CFG v1 (12 바이트, `iwl_scd_txq_cfg_cmd`)
pub fn scd_txq_cfg(b: &mut [u8], sta: u8, tid: u8, q: u16, enable: bool, fifo: u8) -> usize {
    b[..12].fill(0);
    b[1] = sta;
    b[2] = tid;
    b[3] = q as u8;
    b[4] = u8::from(enable);
    if enable {
        b[6] = fifo;
        b[7] = 64;
    }
    12
}

/// ADD_STA v7 (44 바이트) 값
#[derive(Clone, Copy, Debug, Default)]
pub struct Sta {
    pub modify: bool,
    pub sta_id: u8,
    pub mac_id: u32,
    pub addr: [u8; 6],
    pub modify_mask: u8,
    pub flags: u32,
    pub flags_msk: u32,
    pub aid: u16,
    pub queues: u32,
}
/// `STA_MODIFY_QUEUES`
pub const STA_MODIFY_QUEUES: u8 = 1 << 7;
/// 20 MHz · SISO 를 알리는 가림 (`FAT_EN_MSK | MIMO_EN_MSK | RTS_MIMO_PROT`)
pub const STA_FLG_LEGACY_MSK: u32 = (3 << 26) | (3 << 28) | (1 << 17);
pub const STA_FLG_DRAIN_FLOW: u32 = 1 << 12;
pub const ADD_STA_SUCCESS: u32 = 1;

pub fn add_sta(b: &mut [u8], s: &Sta) -> usize {
    b[..44].fill(0);
    b[0] = u8::from(s.modify);
    put16(b, 2, 0xFFFF);
    put32(b, 4, s.mac_id);
    b[8..14].copy_from_slice(&s.addr);
    b[16] = s.sta_id;
    b[17] = s.modify_mask;
    put32(b, 20, s.flags);
    put32(b, 24, s.flags_msk);
    put16(b, 36, s.aid);
    put32(b, 40, s.queues);
    44
}

/// REMOVE_STA v2 (4 바이트)
pub fn remove_sta(b: &mut [u8], sta: u8) -> usize {
    b[..4].fill(0);
    b[0] = sta;
    4
}

/// TXPATH_FLUSH v1 (8 바이트): 큐 가림 · `DUMP_TX_FIFO_FLUSH`
pub fn txpath_flush(b: &mut [u8], queues: u32) -> usize {
    put32(b, 0, queues);
    put16(b, 4, 1 << 1);
    put16(b, 6, 0);
    8
}

// ---------------------------------------------------------------- 문맥
/// MAC_CONTEXT (148 바이트, `iwl_mac_ctx_cmd`) 값
#[derive(Clone, Copy, Debug, Default)]
pub struct Mac {
    pub action: u32,
    pub mac: [u8; 6],
    pub bssid: [u8; 6],
    pub five: bool,
    /// 공유기 능력 (짧은 머리말 비트 5, 짧은 슬롯 비트 10)
    pub cap: u16,
    pub assoc: bool,
    pub aid: u16,
    pub bi: u32,
    pub dtim_period: u32,
    pub dtim_tsf: u64,
    pub dtim_time: u32,
}

pub const MAC_CTX_SIZE: usize = 148;
/// `FW_MAC_TYPE_BSS_STA`
pub const MAC_TYPE_BSS_STA: u32 = 5;
/// `MAC_FILTER_ACCEPT_GRP | MAC_FILTER_IN_BEACON` — 비콘을 늘 받아 끊김을 본다
pub const MAC_FILTER: u32 = 0x44;

/// AC 0 BK · 1 BE · 2 VI · 3 VO (cw_min, cw_max, aifsn, txop µs) — mac80211 의 WMM 없는 기본값
const EDCA: [(u16, u16, u8, u16); 4] = [(15, 1023, 7, 0), (15, 1023, 3, 0), (7, 15, 2, 3008), (3, 7, 2, 1504)];

pub fn mac_ctx(b: &mut [u8], m: &Mac) -> usize {
    b[..MAC_CTX_SIZE].fill(0);
    put32(b, 4, m.action);
    put32(b, 8, MAC_TYPE_BSS_STA);
    b[16..22].copy_from_slice(&m.mac);
    b[24..30].copy_from_slice(&m.bssid);
    // 기본 속도: 2.4 GHz CCK 1·2·5.5·11 + OFDM 6·12·24, 5 GHz OFDM 만 (`iwl_mvm_ack_rates`)
    put32(b, 32, if m.five { 0 } else { 0x0F });
    put32(b, 36, 0x15);
    put32(b, 44, if m.cap & (1 << 5) != 0 { 0x20 } else { 0 });
    put32(b, 48, if m.five || m.cap & (1 << 10) != 0 { 0x10 } else { 0 });
    put32(b, 52, MAC_FILTER);
    for (i, &(cmin, cmax, aifsn, txop)) in EDCA.iter().enumerate() {
        let o = 60 + 8 * i;
        put16(b, o, cmin);
        put16(b, o + 2, cmax);
        b[o + 4] = aifsn;
        b[o + 5] = 1 << i;
        put16(b, o + 6, txop);
    }
    put32(b, 100, u32::from(m.assoc));
    if m.assoc {
        put32(b, 104, m.dtim_time);
        b[108..116].copy_from_slice(&m.dtim_tsf.to_le_bytes());
    }
    put32(b, 116, m.bi);
    put32(b, 124, m.bi * m.dtim_period.max(1));
    put32(b, 132, 10);
    put32(b, 136, u32::from(m.aid));
    MAC_CTX_SIZE
}

/// PHY_CONTEXT v1 (36 바이트): 띠(1 = 2.4, 0 = 5) · 채널 · 20 MHz · 송신 사슬 · 수신 사슬(정지 1·활동 1)
pub fn phy_ctx(b: &mut [u8], action: u32, chan: u8, tx_ant: u8, rx_ant: u8) -> usize {
    b[..36].fill(0);
    put32(b, 4, action);
    b[16] = u8::from(chan <= 14);
    b[17] = chan;
    put32(b, 20, u32::from(tx_ant));
    put32(b, 24, u32::from(rx_ant) << 1 | 1 << 10 | 1 << 12);
    36
}

/// BINDING v1 (24 바이트): 묶음 0 = PHY 0 + MAC 0
pub fn binding(b: &mut [u8], action: u32) -> usize {
    put32(b, 0, 0);
    put32(b, 4, action);
    put32(b, 8, if action == ACT_REMOVE { 0xFFFF_FFFF } else { 0 });
    put32(b, 12, 0xFFFF_FFFF);
    put32(b, 16, 0xFFFF_FFFF);
    put32(b, 20, 0);
    24
}

/// TIME_QUOTA v1 (48 바이트): 켜면 묶음 0 에 128 (`IWL_MVM_MAX_QUOTA`), 끄면 모두 비움
pub fn time_quota(b: &mut [u8], on: bool) -> usize {
    b[..48].fill(0);
    for i in 0..4 {
        put32(b, 12 * i, 0xFFFF_FFFF);
    }
    if on {
        put32(b, 0, 0);
        put32(b, 4, 128);
    }
    48
}

/// TIME_EVENT v2 (**36 바이트** — `iwl_time_event_cmd`, 1218c 까지 40 으로 보냈음): 추가 = 결합 보호 (`TE_BSS_STA_AGGRESSIVE_ASSOC`, 최대 지연 500 TU, 길이 600 TU, 시작·끝 알림, 바로 시작) · 지우기 = uid
pub fn time_event(b: &mut [u8], add: bool, uid: u32) -> usize {
    b[..36].fill(0);
    put32(b, 4, if add { ACT_ADD } else { ACT_REMOVE });
    if add {
        put32(b, 16, 500);
        put32(b, 24, 1);
        put32(b, 28, 600);
        b[32] = 1;
        put16(b, 34, (1 << 0) | (1 << 1) | (1 << 11));
    } else {
        put32(b, 8, uid);
    }
    36
}

/// TIME_EVENT 응답 (16 바이트): 상태 · id · uid
pub fn parse_te_rsp(r: &[u8]) -> Option<(u32, u32)> {
    (r.len() >= 16).then(|| (get32(r, 0), get32(r, 8)))
}

/// TIME_EVENT 알림 (24 바이트): uid · 동작(1 시작, 2 끝) · 상태
pub fn parse_te_notif(r: &[u8]) -> Option<(u32, u32, u32)> {
    (r.len() >= 24).then(|| (get32(r, 8), get32(r, 16), get32(r, 20)))
}

// ---------------------------------------------------------------- 스캔 (LMAC, SCAN_OFFLOAD_REQUEST v1)
/// 고정 764 + 채널 칸 12 × `n_scan_channels`(40) + 탐색 틀 528
pub const SCAN_FIXED: usize = 764;
pub const SCAN_PROBE: usize = 528;
pub fn scan_size(n_scan_ch: usize) -> usize {
    SCAN_FIXED + 12 * n_scan_ch + SCAN_PROBE
}

/// 수동 스캔 (`iwl_mvm_scan_lmac`): PASS_ALL | PASSIVE | EXTENDED_DWELL, 보조 STA 로 보냄, 채널마다 PARTIAL
pub fn scan_req(b: &mut [u8], chans: &[u8], n_scan_ch: usize, mac: &[u8; 6], rx_ant: u8) -> usize {
    let n = scan_size(n_scan_ch);
    b[..n].fill(0);
    let nc = chans.len().min(n_scan_ch);
    b[4] = nc as u8;
    b[5] = 10;
    b[6] = 110;
    b[7] = 44;
    b[8] = 90;
    let ra = u16::from(rx_ant);
    put16(b, 10, 1 | ra << 1 | ra << 4 | ra << 7);
    put32(b, 12, 0x83);
    put32(b, 24, u32::from(chans.first().is_some_and(|&c| c <= 14)));
    put32(b, 28, MAC_FILTER);
    // tx_cmd[0] 2.4 GHz (CCK 1M), [1] 5 GHz (OFDM 6M): SEQ_CTL | BT_DIS
    put32(b, 32, 0x3000);
    put32(b, 36, RATE_CCK1);
    b[40] = STA_AUX;
    put32(b, 44, 0x3000);
    put32(b, 48, RATE_OFDM6);
    b[52] = STA_AUX;
    put32(b, 736, 6);
    put32(b, 740, 1);
    b[750] = 1;
    b[751] = 1;
    for (i, &ch) in chans[..nc].iter().enumerate() {
        let o = SCAN_FIXED + 12 * i;
        put32(b, o, 1 << 28);
        put16(b, o + 4, u16::from(ch));
        put16(b, o + 6, 1);
    }
    // 탐색 요청 틀: 머리 24 + 빈 SSID
    let p = SCAN_FIXED + 12 * n_scan_ch;
    put16(b, p, 0);
    put16(b, p + 2, 26);
    put16(b, p + 4, 26);
    put16(b, p + 8, 26);
    put16(b, p + 12, 26);
    let t = p + 16;
    b[t] = 0x40;
    b[t + 4..t + 10].fill(0xFF);
    b[t + 10..t + 16].copy_from_slice(mac);
    b[t + 16..t + 22].fill(0xFF);
    n
}

// ---------------------------------------------------------------- 송신
/// 속도 (`rate_n_flags` v1, 안테나 A)
pub const RATE_CCK1: u32 = 10 | 1 << 9 | 1 << 14;
pub const RATE_OFDM6: u32 = 13 | 1 << 14;
pub fn mgmt_rate(ch: u32) -> u32 {
    if ch > 14 { RATE_OFDM6 } else { RATE_CCK1 }
}
pub const TX_FLG_ACK: u32 = 1 << 3;
pub const TX_FLG_SEQ_CTL: u32 = 1 << 13;
/// 명령 머리 4 + `iwl_tx_cmd_v6_params` 56
pub const TX_HDR: usize = 60;

#[allow(clippy::too_many_arguments)] // 리눅스 `iwl_mvm_set_tx_cmd` 의 칸을 그대로 받는다
/// TX_CMD (4 바이트 머리 + 56): 길이 · 머리 크기(낱말) · 깃발 · 속도 · STA · TID · 다시 보내기 · scratch 주소 (`iwl_mvm_set_tx_cmd`)
pub fn tx_cmd(b: &mut [u8], seq: u16, len: u16, flags: u32, rate: u32, tid: u8, mgmt: bool, pm_timeout: u16, scratch: u32) {
    b[..TX_HDR].fill(0);
    b[0] = N_TX;
    put16(b, 2, seq);
    let p = 4;
    put16(b, p, len);
    put16(b, p + 2, 12 << 8);
    put32(b, p + 4, flags);
    put32(b, p + 12, rate);
    b[p + 16] = STA_AP;
    put32(b, p + 40, 0xFFFF_FFFF);
    put32(b, p + 44, scratch);
    // 관리 프레임 3 번 (`IWL_MGMT_DFAULT_RETRY_LIMIT`), 데이터 15 번 · RTS 60 번
    b[p + 49] = if mgmt { 3 } else { 60 };
    b[p + 50] = if mgmt { 3 } else { 15 };
    b[p + 51] = tid;
    put16(b, p + 52, pm_timeout);
}

/// 송신 응답 (`iwl_tx_resp_v3`): (첫 상태, SSN)
pub fn parse_tx_resp(r: &[u8]) -> Option<(u16, u16)> {
    let n = usize::from(*r.first()?).max(1);
    let so = 36 + 4 * n;
    (r.len() >= so + 4).then(|| (get16(r, 36), (get32(r, so) & 0xFFF) as u16))
}
pub const TX_STATUS_SUCCESS: u16 = 1;
pub const TX_STATUS_DIRECT_DONE: u16 = 2;

// ---------------------------------------------------------------- 수신
/// RX_PHY (68 바이트) 에서: (채널, 세기 dBm, GP2 µs, 띠 2.4)
pub fn parse_rx_phy(r: &[u8]) -> Option<(u8, i32, u32)> {
    if r.len() < 68 {
        return None;
    }
    let e = get32(r, 28);
    let f = |x: u32| if x == 0 { -128 } else { -(x as i32) };
    let rssi = f(e & 0xFF).max(f((e >> 8) & 0xFF));
    Some((get16(r, 22) as u8, rssi, get32(r, 4)))
}

/// RX_MPDU: (프레임 길이, 상태). 프레임은 +4, 상태는 프레임 뒤 4 바이트.
pub fn parse_rx_mpdu(r: &[u8]) -> Option<(usize, u32)> {
    if r.len() < 4 {
        return None;
    }
    let n = usize::from(get16(r, 0));
    (r.len() >= 4 + n + 4).then(|| (n, get32(r, 4 + n)))
}
pub const RX_CRC_OK: u32 = 1 << 0;
pub const RX_OVERRUN_OK: u32 = 1 << 1;
/// 복호 종류 (비트 8-10): 0 = 칩이 안 풂
pub const RX_SEC_MSK: u32 = 7 << 8;

// ---------------------------------------------------------------- ALIVE·MCC
/// ALIVE v3 (68 바이트, `iwl_alive_ntf_v3`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Alive {
    pub status: u16,
    pub major: u32,
    pub minor: u32,
    pub lmac_err: u32,
    pub scd_base: u32,
    pub len: u16,
}

pub fn parse_alive(r: &[u8]) -> Option<Alive> {
    if r.len() < 68 {
        return None;
    }
    Some(Alive { status: get16(r, 0), major: get32(r, 4), minor: get32(r, 8), lmac_err: get32(r, 20), scd_base: get32(r, 40), len: r.len() as u16 })
}

/// 7000 집안 5 GHz 채널 (`iwl_nvm_channels` 의 14 번째부터 25 개)
pub const CH5: [u8; 25] = [36, 40, 44, 48, 52, 56, 60, 64, 100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, 149, 153, 157, 161, 165];

/// MCC 응답 v3 (`iwl_mcc_update_resp_v3`: 채널 수 @12, 채널 u32 @16, 1~14 다음 [`CH5`]): (나라, 2.4 GHz 칸 비트, 5 GHz 칸 비트)
pub fn parse_mcc(r: &[u8]) -> Option<([u8; 2], u16, u32)> {
    if r.len() < 16 {
        return None;
    }
    let n = (get32(r, 12) as usize).min(14 + CH5.len());
    if r.len() < 16 + 4 * n {
        return None;
    }
    let (mut m2, mut m5) = (0u16, 0u32);
    for i in 0..n {
        if get32(r, 16 + 4 * i) & 1 != 0 {
            if i < 14 {
                m2 |= 1 << i;
            } else {
                m5 |= 1 << (i - 14);
            }
        }
    }
    Some(([r[5], r[4]], m2, m5))
}

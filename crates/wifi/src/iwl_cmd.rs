// made in Kim.T.W. 수정일 : 2026-12-18
//! 인텔 iwlwifi(22000 집안: AX200·AX201, AX210 집안: AX210·AX211) 레지스터 번호·명령 바이트·알림 읽기 — 리눅스 iwlwifi `iwl-csr.h`·`iwl-prph.h`·`fw/api/*.h`·
//! `pcie/ctxt-info.c`·`pcie/ctxt-info-v2.c`·`fw/api/ctxt-info-v2.h`·`fw/pnvm.c`·`pcie/tx-gen2.c`·`mvm/*.c` 의 값과 구조를 옮겼다
//! (SPDX GPL-2.0 OR BSD-3-Clause, Copyright Intel Corporation · Intel Mobile Communications GmbH · Intel Deutschland GmbH, THIRD-PARTY-NOTICES 참조).
//!
//! 여기에는 계산만 있다(레지스터를 만지지 않는다). 명령은 모두 `&mut [u8]` 에 리틀엔디언으로 채우고 길이를 돌려준다.
//! 구조체 크기는 리눅스 `__packed` 구조와 같아야 하므로 시험(`iwl_tests.rs`)이 크기와 자리를 대조한다.

// ---------------------------------------------------------------- CSR (BAR0)
pub const CSR_HW_IF_CONFIG: u32 = 0x000;
pub const CSR_INT_COALESCING: u32 = 0x004;
pub const CSR_INT: u32 = 0x008;
pub const CSR_INT_MASK: u32 = 0x00c;
pub const CSR_FH_INT_STATUS: u32 = 0x010;
pub const CSR_RESET: u32 = 0x020;
pub const CSR_GP_CNTRL: u32 = 0x024;
pub const CSR_HW_REV: u32 = 0x028;
pub const CSR_GIO: u32 = 0x03c;
pub const CSR_CTXT_INFO_BA: u32 = 0x040;
pub const CSR_GP1_CLR: u32 = 0x05c;
pub const CSR_MBOX_SET: u32 = 0x088;
pub const CSR_HW_RF_ID: u32 = 0x09c;
pub const CSR_MAC_SHADOW_REG_CTRL: u32 = 0x0a8;
pub const CSR_LTR_LONG_VAL_AD: u32 = 0x0d4;
pub const CSR_GIO_CHICKEN_BITS: u32 = 0x100;
pub const CSR_DBG_HPET_MEM: u32 = 0x240;
pub const CSR_DBG_LINK_PWR_MGMT: u32 = 0x250;
/// MAC 주소 (`mac_addr_from_csr` = 0x380): OTP 0x380/0x384, STRAP 0x388/0x38c
pub const CSR_MAC_ADDR_BASE: u32 = 0x380;

pub const HW_IF_PCI_OWN_SET: u32 = 0x0040_0000;
pub const HW_IF_WAKE_ME: u32 = 0x0800_0000;
pub const HW_IF_HAP_WAKE: u32 = 0x0008_0000;
pub const HW_IF_MSK_MAC_STEP_DASH: u32 = 0xF;
pub const HW_IF_MSK_PHY_TYPE: u32 = 0xC00;
pub const HW_IF_MSK_PHY_DASH: u32 = 0x3000;
pub const HW_IF_MSK_PHY_STEP: u32 = 0xC000;
pub const HW_IF_BIT_MAC_SI: u32 = 0x100;
pub const HW_IF_BIT_RADIO_SI: u32 = 0x200;

pub const INT_ALIVE: u32 = 1 << 0;
pub const INT_CT_KILL: u32 = 1 << 6;
pub const INT_RF_KILL: u32 = 1 << 7;
pub const INT_SW_ERR: u32 = 1 << 25;
pub const INT_HW_ERR: u32 = 1 << 29;
pub const INT_FH_RX: u32 = 1 << 31;

pub const RESET_SW_RESET: u32 = 0x80;
pub const RESET_MASTER_DISABLED: u32 = 0x100;
pub const RESET_STOP_MASTER: u32 = 0x200;
pub const RESET_LINK_PWR_MGMT_DISABLED: u32 = 0x8000_0000;

pub const GP_MAC_CLOCK_READY: u32 = 0x1;
pub const GP_INIT_DONE: u32 = 0x4;
pub const GP_MAC_ACCESS_REQ: u32 = 0x8;
pub const GP_GOING_TO_SLEEP: u32 = 0x10;
pub const GP_HW_RF_KILL_SW: u32 = 0x0800_0000;

pub const GIO_L0S_DISABLED: u32 = 0x2;
pub const GIO_CHICKEN_L1A_NO_L0S_RX: u32 = 0x0080_0000;
pub const HPET_MEM_VAL: u32 = 0xFFFF_0000;
pub const GP1_SW_BIT_RFKILL: u32 = 0x2;
pub const GP1_CMD_BLOCKED: u32 = 0x4;
pub const MBOX_OS_ALIVE: u32 = 1 << 5;
/// 인터럽트 묶음 시간 (`IWL_HOST_INT_TIMEOUT_DEF`)
pub const INT_TIMEOUT_DEF: u8 = 0x40;

/// LTR 값 (리눅스 `iwl_pcie_set_ltr`: 스눕·논스눕 둘 다 250 µs)
pub const LTR_VAL_250US: u32 = 0x8000_0000 | (2 << 26) | (250 << 16) | 0x8000 | (2 << 10) | 250;

// HBUS (주변 장치·SRAM 창)
pub const HBUS_TARG_MEM_RADDR: u32 = 0x40c;
pub const HBUS_TARG_MEM_RDAT: u32 = 0x41c;
pub const HBUS_TARG_PRPH_WADDR: u32 = 0x444;
pub const HBUS_TARG_PRPH_RADDR: u32 = 0x448;
pub const HBUS_TARG_PRPH_WDAT: u32 = 0x44c;
pub const HBUS_TARG_PRPH_RDAT: u32 = 0x450;
pub const HBUS_TARG_WRPTR: u32 = 0x460;
/// 수신 큐 0 의 빈 버퍼 쓰기 자리 (`RFH_Q0_FRBDCB_WIDX_TRG`)
pub const RFH_Q0_FRBDCB_WIDX_TRG: u32 = 0x1C80;

/// 주변 장치(PRPH) 주소를 HBUS 창 주소로 (`(reg & 0xFFFFF) | (3 << 24)`)
pub const fn prph_addr(reg: u32) -> u32 {
    (reg & 0x000F_FFFF) | (3 << 24)
}

/// AX210 집안 PRPH 주소 (`iwl_trans_pcie_prph_msk`: 24 비트)
pub const fn prph_addr_gen3(reg: u32) -> u32 {
    (reg & 0x00FF_FFFF) | (3 << 24)
}

/// AX210 집안 UMAC PRPH 자리 더하기 (`umac_prph_offset`)
pub const UMAC_PRPH_AX210: u32 = 0x30_0000;

// ---------------------------------------------------------------- AX210 집안 (문맥 정보 v2 · IML · PNVM)
pub const CSR_CTXT_INFO_BOOT_CTRL: u32 = 0x000;
pub const CSR_AUTO_FUNC_BOOT_ENA: u32 = 1 << 1;
pub const CSR_CTXT_INFO_ADDR: u32 = 0x118;
pub const CSR_IML_DATA_ADDR: u32 = 0x120;
pub const CSR_IML_SIZE_ADDR: u32 = 0x128;
pub const CSR_LTR_LAST_MSG: u32 = 0x0dc;
pub const CSR_MSIX_HW_INT_CAUSES_AD: u32 = 0x2808;
pub const MSIX_HW_INT_CAUSES_REG_IML: u32 = 1 << 1;
pub const UREG_DOORBELL_TO_ISR6: u32 = 0xA05C04;
pub const DOORBELL_PNVM: u32 = 1 << 20;
/// RF 번호가 0(빈 OTP)일 때 PRPH 에서 CRF 를 읽는다 (`get_crf_id`·`map_crf_id`)
pub const SD_REG_VER: u32 = 0xa29600;
pub const SD_REG_VER_GEN2: u32 = 0xa2b800;
pub const WFPM_CTRL_REG: u32 = 0xA03030;
pub const WFPM_AUX_CTL_AUX_IF_MAC_OWNER: u32 = 0x8000_0000;
pub const WFPM_OTP_CFG1_ADDR: u32 = 0xa03098;

/// CRF 값 → RF 번호 (`map_crf_id`): 모르는 CRF 면 0
pub const fn map_crf(crf: u32, wfpm: u32) -> u32 {
    let t = match crf & 0xFFF {
        0x501 => RF_TYPE_HR1,
        0x504 | 0x503 => RF_TYPE_HR2,
        0x410 => RF_TYPE_GF,
        _ => return 0,
    };
    let mut id = (t << 12) | (((crf >> 24) & 0xF) << 8);
    if (wfpm & 0x10) != 0 || (crf & 0x0008_0000) != 0 {
        id += 1 << 28;
    }
    id
}

// ---------------------------------------------------------------- PRPH
pub const UREG_CPU_INIT_RUN: u32 = 0xa05c44;
pub const UREG_UMAC_CURRENT_PC: u32 = 0xa05c18;
pub const UREG_LMAC1_CURRENT_PC: u32 = 0xa05c1c;
pub const UMAG_SB_CPU_1_STATUS: u32 = 0xa038c0;
pub const UMAG_SB_CPU_2_STATUS: u32 = 0xa038c4;
pub const HPM_DEBUG: u32 = 0xa03440;
pub const HPM_PERSISTENCE_BIT: u32 = 1 << 12;
pub const PREG_PRPH_WPROT_22000: u32 = 0xa04d00;
pub const PREG_WFPM_ACCESS: u32 = 1 << 12;
/// AX201(CNVi) 전용: LTR·전원 묶기
pub const HPM_MAC_LTR_CSR: u32 = 0xa0348c;
pub const HPM_MAC_LRT_ENABLE_ALL: u32 = 0xf;
pub const HPM_UMAC_LTR: u32 = 0xa03480;
pub const HPM_HIPM_GEN_CFG: u32 = 0xa03458;
pub const HIPM_PG_EN: u32 = 1 << 0;
pub const HIPM_SLP_EN: u32 = 1 << 1;
pub const HIPM_FORCE_ACTIVE: u32 = 1 << 10;

// ---------------------------------------------------------------- 칩 번호 (CSR_HW_REV · CSR_HW_RF_ID)
pub const MAC_TYPE_QU: u32 = 0x33;
pub const MAC_TYPE_CC: u32 = 0x34;
pub const MAC_TYPE_QUZ: u32 = 0x35;
pub const RF_TYPE_HR2: u32 = 0x10A;
pub const RF_TYPE_HR1: u32 = 0x10C;
pub const RF_TYPE_GF: u32 = 0x10D;
pub const MAC_TYPE_SO: u32 = 0x37;
pub const MAC_TYPE_TY: u32 = 0x42;
pub const MAC_TYPE_MA: u32 = 0x44;

/// `CSR_HW_REV_TYPE`
pub const fn hw_rev_type(v: u32) -> u32 {
    (v & 0xFFF0) >> 4
}

/// 22000 집안의 단계 (`hw_rev & 0xF`, 1 = B, 2 = C)
pub const fn hw_rev_step(v: u32) -> u32 {
    v & 0xF
}

/// `CSR_HW_RFID_TYPE`
pub const fn rf_type(v: u32) -> u32 {
    (v & 0x0FF_F000) >> 12
}

/// RF 가 CDB(두 겹, "gf4")인가
pub const fn rf_cdb(v: u32) -> bool {
    v & 0x1000_0000 != 0
}

/// MAC 종류가 AX210 집안(so·ty·ma)인가
pub const fn is_gen3(hw_rev: u32) -> bool {
    matches!(hw_rev_type(hw_rev), MAC_TYPE_SO | MAC_TYPE_TY | MAC_TYPE_MA)
}

// ---------------------------------------------------------------- 명령 번호 (묶음 << 8 | 명령)
pub const fn wide(grp: u8, cmd: u8) -> u16 {
    (grp as u16) << 8 | cmd as u16
}
pub const LEGACY: u8 = 0;
pub const LONG: u8 = 1;
pub const SYSTEM: u8 = 2;
pub const MAC_CONF: u8 = 3;
pub const DATA_PATH: u8 = 5;
pub const NVM: u8 = 0xc;

pub const ALIVE: u8 = 0x1;
pub const REPLY_ERROR: u8 = 0x2;
pub const INIT_COMPLETE: u8 = 0x4;
pub const SCAN_COMPLETE_UMAC: u8 = 0xf;
pub const TX_CMD: u8 = 0x1c;
pub const RX_MPDU: u8 = 0xc1;

pub const C_PHY_CONTEXT: u16 = wide(LONG, 0x08);
pub const C_SCAN_CFG: u16 = wide(LONG, 0x0c);
pub const C_SCAN_REQ_UMAC: u16 = wide(LONG, 0x0d);
pub const C_SCAN_ABORT_UMAC: u16 = wide(LONG, 0x0e);
pub const C_POWER_TABLE: u16 = wide(LONG, 0x77);
pub const C_TX_ANT: u16 = wide(LONG, 0x98);
pub const C_BT_CONFIG: u16 = wide(LONG, 0x9b);
pub const C_MCC_UPDATE: u16 = wide(LONG, 0xc8);
pub const C_SOC_CONFIG: u16 = wide(SYSTEM, 0x01);
pub const C_INIT_EXTENDED_CFG: u16 = wide(SYSTEM, 0x03);
pub const C_SESSION_PROTECTION: u16 = wide(MAC_CONF, 0x05);
pub const C_MAC_CONFIG: u16 = wide(MAC_CONF, 0x08);
pub const C_LINK_CONFIG: u16 = wide(MAC_CONF, 0x09);
pub const C_STA_CONFIG: u16 = wide(MAC_CONF, 0x0a);
pub const C_STA_REMOVE: u16 = wide(MAC_CONF, 0x0c);
pub const N_SESSION_PROTECTION: u16 = wide(MAC_CONF, 0xfb);
/// PNVM 다 받음 알림 (`PNVM_INIT_COMPLETE_NTFY`, 묶음 0xc, 상태 u32)
pub const N_PNVM_INIT_COMPLETE: u16 = wide(NVM, 0xFE);
pub const C_RLC_CONFIG: u16 = wide(DATA_PATH, 0x08);
/// `TLC_MNG_CONFIG_CMD` (데이터 경로 0x0f, 판 4)
pub const C_TLC_CONFIG: u16 = wide(DATA_PATH, 0x0f);
pub const C_SCD_QUEUE_CONFIG: u16 = wide(DATA_PATH, 0x17);
pub const C_NVM_ACCESS_COMPLETE: u16 = wide(NVM, 0x00);
pub const C_NVM_GET_INFO: u16 = wide(NVM, 0x02);
/// `DQA_ENABLE_CMD` (데이터 경로 묶음 0x00)
pub const C_DQA_ENABLE: u16 = wide(DATA_PATH, 0x00);

/// 우리 명령 모양이 맞는 펌웨어 명령 판 (이름, 묶음, 번호, 받아들이는 판들). 판 0 = 펌웨어 표에 없음(리눅스는 1 판으로 봄).
/// 2026-12-18 펌웨어 판 표에서 읽고 리눅스와 대조함:
/// - 89 (AX210·AX211 `ty`·`so`·`ma`): MAC 2 · LINK 2 · 세션 2 · TX 10
/// - 77 (AX200 `cc`, AX201 `QuZ`): MAC 1 · LINK 없음 · 세션 1 · TX 9 — 리눅스도 같은 크기로 보낸다
///   (MAC 1·2 는 HE 칸 모양만 다르고 우리는 0, LINK 1 의 `listen_lmac` 은 0, 세션 1 은 MAC 번호·2 는 링크 번호인데 둘 다 0, TX 9 는 머리 24 길)
pub const CMD_VER_EXPECT: &[(&str, u8, u8, &[u8])] = &[
    ("PHY_CONTEXT", LONG, 0x08, &[4]),
    ("MAC_CONFIG", MAC_CONF, 0x08, &[1, 2]),
    ("LINK_CONFIG", MAC_CONF, 0x09, &[0, 1, 2]),
    ("STA_CONFIG", MAC_CONF, 0x0a, &[0]),
    ("SESSION_PROT", MAC_CONF, 0x05, &[1, 2]),
    ("RLC_CONFIG", DATA_PATH, 0x08, &[2]),
    ("SCD_QUEUE", DATA_PATH, 0x17, &[3]),
    ("TLC_CONFIG", DATA_PATH, 0x0f, &[4]),
    ("TX_CMD", LONG, 0x1c, &[9, 10]),
];

/// 문맥 동작 (`FW_CTXT_ACTION_*`)
pub const ACT_ADD: u32 = 1;
pub const ACT_MODIFY: u32 = 2;
pub const ACT_REMOVE: u32 = 3;
pub const CTXT_INVALID: u32 = 0xFFFF_FFFF;

/// 응답 순번: 펌웨어가 스스로 보낸 것 (`SEQ_RX_FRAME`)
pub const SEQ_RX_FRAME: u16 = 0x8000;
/// 수신 묶음 안 패킷 맞춤·끝 표시
pub const FRAME_ALIGN: usize = 0x40;
pub const FRAME_INVALID: u32 = 0x5555_0000;
/// 살아남 상태 (`IWL_ALIVE_STATUS_OK`)
pub const ALIVE_OK: u16 = 0xCAFE;

// ---------------------------------------------------------------- DMA 구조 크기
pub const CTXT_INFO_SIZE: usize = 1792;
pub const TFD_SIZE: usize = 256;
pub const FIRST_TB: usize = 20;
pub const MAX_TBS: usize = 25;
/// 바이트 수 표 (`TFD_QUEUE_BC_SIZE` = 256 + 64 칸 × 2 바이트)
pub const BC_TBL_BYTES: usize = 640;
/// 문맥 정보 플래그 (`IWL_CTXT_INFO_*`)
pub const CTXT_TFD_FORMAT_LONG: u32 = 0x100;
pub const CTXT_RB_SIZE_4K: u32 = 0x4;

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
pub fn get16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
pub fn get32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn ilog2(x: u32) -> u32 {
    31 - x.max(1).leading_zeros()
}

/// 문맥 정보 (`struct iwl_context_info`, 1792 바이트) — 리눅스 `iwl_pcie_ctxt_info_init`·`iwl_pcie_init_fw_sec`
pub struct CtxtInfo<'s> {
    pub hw_rev: u32,
    pub n_rbds: u32,
    pub free_bd: u64,
    pub used_bd: u64,
    pub rb_stts: u64,
    pub cmdq: u64,
    pub cmdq_size: u32,
    pub lmac: &'s [u64],
    pub umac: &'s [u64],
    pub paging: &'s [u64],
}

pub fn ctxt_info(b: &mut [u8; CTXT_INFO_SIZE], c: &CtxtInfo<'_>) {
    b.fill(0);
    put16(b, 0, c.hw_rev as u16);
    put16(b, 2, 0);
    put16(b, 4, (CTXT_INFO_SIZE / 4) as u16);
    let cb = ilog2(c.n_rbds).min(12);
    let flags = CTXT_TFD_FORMAT_LONG | (cb << 4) & 0xf0 | (CTXT_RB_SIZE_4K << 9) & 0x1e00;
    put32(b, 8, flags);
    put64(b, 24, c.free_bd);
    put64(b, 32, c.used_bd);
    put64(b, 40, c.rb_stts);
    put64(b, 48, c.cmdq);
    b[56] = (ilog2(c.cmdq_size) - 3) as u8;
    // dram: umac_img[64] @192, lmac_img[64] @704, virtual_img[64] @1216
    for (i, a) in c.umac.iter().take(64).enumerate() {
        put64(b, 192 + 8 * i, *a);
    }
    for (i, a) in c.lmac.iter().take(64).enumerate() {
        put64(b, 704 + 8 * i, *a);
    }
    for (i, a) in c.paging.iter().take(64).enumerate() {
        put64(b, 1216 + 8 * i, *a);
    }
}

/// TFD (`struct iwl_tfh_tfd`, 256 바이트): 조각(주소, 길이) 목록
pub fn tfd(b: &mut [u8; TFD_SIZE], tbs: &[(u64, u16)]) {
    b.fill(0);
    let n = tbs.len().min(MAX_TBS);
    put16(b, 0, n as u16);
    for (i, (a, l)) in tbs.iter().take(n).enumerate() {
        put16(b, 2 + 10 * i, *l);
        put64(b, 4 + 10 * i, *a);
    }
}

/// 22000 바이트 수 표 칸 (`iwl_pcie_gen2_update_byte_tbl`): 4 바이트 단위 길이 | 가져올 64 바이트 덩이 수 - 1 << 12
pub fn bc_entry(len: usize, num_tbs: usize) -> u16 {
    let filled = 2 + num_tbs * 10;
    let chunks = filled.div_ceil(64) - 1;
    (len.div_ceil(4) as u16 & 0xFFF) | ((chunks as u16) << 12)
}

/// 넓은 명령 머리 (`struct iwl_cmd_header_wide`, 8 바이트)
pub fn cmd_hdr(b: &mut [u8], id: u16, seq: u16, len: u16, ver: u8) {
    b[0] = id as u8;
    b[1] = (id >> 8) as u8;
    put16(b, 2, seq);
    put16(b, 4, len);
    b[6] = 0;
    b[7] = ver;
}

// ---------------------------------------------------------------- 명령 내용 (길이를 돌려준다)
/// `INIT_EXTENDED_CFG_CMD`: `BIT(IWL_INIT_NVM)`
pub fn init_ext_cfg(b: &mut [u8]) -> usize {
    put32(b, 0, 1 << 1);
    4
}

/// 4 바이트 0 (`NVM_ACCESS_COMPLETE`, `NVM_GET_INFO`)
pub fn zero4(b: &mut [u8]) -> usize {
    put32(b, 0, 0);
    4
}

/// `DQA_ENABLE_CMD` (`struct iwl_dqa_enable_cmd`): 명령 큐 번호 `IWL_MVM_DQA_CMD_QUEUE` = 0
pub fn dqa_enable(b: &mut [u8]) -> usize {
    put32(b, 0, 0);
    4
}

/// `TX_ANT_CONFIGURATION_CMD`
pub fn tx_ant(b: &mut [u8], ant: u8) -> usize {
    put32(b, 0, u32::from(ant));
    4
}

/// `BT_CONFIG` (`iwl_mvm_send_bt_init_conf`): NW 방식, SYNC2SCO | (MPLUT) | HIGH_BAND_RET
pub fn bt_config(b: &mut [u8], mplut: bool) -> usize {
    put32(b, 0, 1);
    put32(b, 4, (1 << 2) | if mplut { 1 } else { 0 } | (1 << 4));
    8
}

/// 결정(크리스탈) 지연 갈래 — 리눅스 `iwl_qu_*_mac_cfg` / `iwl_ax200_mac_cfg`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Latency {
    /// AX200 (떨어진 카드): 플래그 DISCRETE, 지연 0
    Discrete,
    /// AX201 500 µs, LTR 지연 200 µs
    Low,
    /// AX201 1820 µs, LTR 지연 1820 µs
    Medium,
    /// AX201 12000 µs, LTR 지연 2500 µs, 저지연 크리스탈
    Long,
    /// AX210 (떨어진 카드 ty): 플래그 DISCRETE, 지연 500 µs
    Discrete500,
    /// AX211 7E40 (ma): 칩셋 안, 지연·LTR 값 없음 (`iwl_ma_mac_cfg`)
    Integrated,
}

/// `SOC_CONFIGURATION_CMD` (`iwl_set_soc_latency`): (플래그, 지연)
pub fn soc_config_vals(lat: Latency, scan_ver: u8) -> (u32, u32) {
    let low_xtal = if scan_ver >= 2 { 1 << 1 } else { 0 };
    match lat {
        Latency::Discrete => (1, 0),
        Latency::Low => (1 << 2, 500),
        Latency::Medium => (3 << 2, 1820),
        Latency::Long => ((2 << 2) | low_xtal, 12000),
        Latency::Discrete500 => (1, 500),
        Latency::Integrated => (0, 0),
    }
}

pub fn soc_config(b: &mut [u8], lat: Latency, scan_ver: u8) -> usize {
    let (f, l) = soc_config_vals(lat, scan_ver);
    put32(b, 0, f);
    put32(b, 4, l);
    8
}

/// `POWER_TABLE_CMD` (장치): 플래그 0 = 늘 깨어 있음(CAM)
pub fn power_device(b: &mut [u8]) -> usize {
    put32(b, 0, 0);
    4
}

/// `MCC_UPDATE_CMD` (`struct iwl_mcc_update_cmd` = `LAR_UPDATE_MCC_CMD_API_S_VER_2`, **28 바이트**: mcc 2 + source 1 + 예비 1 + key 4 + 예비 20).
/// 2026-12-18 그램(AX211 펌웨어 89) 실측: 32 바이트로 보내면 UMAC 오류 0x1002FD (data2 = 0x1C 기대 길이, data3 = 0x20 받은 길이)
pub fn mcc_update(b: &mut [u8], alpha2: [u8; 2], source: u8) -> usize {
    b[..28].fill(0);
    put16(b, 0, u16::from(alpha2[0]) << 8 | u16::from(alpha2[1]));
    b[2] = source;
    28
}
pub const MCC_SOURCE_OLD_FW: u8 = 0;
pub const MCC_SOURCE_GET_CURRENT: u8 = 0x10;

/// `SCAN_CFG_CMD` 줄인 판 (`struct iwl_scan_config`, 12 바이트)
pub fn scan_cfg(b: &mut [u8], tx: u8, rx: u8) -> usize {
    b[..12].fill(0);
    put32(b, 4, u32::from(tx));
    put32(b, 8, u32::from(rx));
    12
}

/// `MAC_CONFIG_CMD` (`struct iwl_mac_config_cmd_v3`, 52 바이트) — 스테이션
pub fn mac_config(b: &mut [u8], action: u32, mac: &[u8; 6], assoc: bool, aid: u16) -> usize {
    b[..52].fill(0);
    put32(b, 0, 0); // id 0, 색 0
    put32(b, 4, action);
    put32(b, 8, 5); // FW_MAC_TYPE_BSS_STA
    b[12..18].copy_from_slice(mac);
    // 거르기: 묶음 받기 + (결합 전) 비콘 받기
    put32(b, 20, if assoc { 1 << 2 } else { (1 << 2) | (1 << 3) });
    // wifi_gen 8 바이트 = 0 (HE 안 씀)
    put32(b, 32, 1); // nic_not_ack_enabled
    b[36] = u8::from(assoc);
    put16(b, 40, aid);
    52
}

pub const LINK_MODIFY_ACTIVE: u32 = 1 << 0;
pub const LINK_MODIFY_RATES: u32 = 1 << 1;
pub const LINK_MODIFY_PROTECT: u32 = 1 << 2;
pub const LINK_MODIFY_QOS: u32 = 1 << 3;
pub const LINK_MODIFY_BEACON: u32 = 1 << 4;
pub const LINK_CONFIG_SIZE: usize = 208;

/// `LINK_CONFIG_CMD` (`struct iwl_link_config_cmd`, 208 바이트)
pub struct Link<'m> {
    pub action: u32,
    pub phy_id: u32,
    pub mac: &'m [u8; 6],
    pub modify: u32,
    pub active: bool,
    pub bi: u32,
    pub dtim: u32,
}

pub fn link_config(b: &mut [u8], l: &Link<'_>) -> usize {
    b[..LINK_CONFIG_SIZE].fill(0);
    put32(b, 0, l.action);
    put32(b, 4, 0); // link_id
    put32(b, 8, 0); // mac_id
    put32(b, 12, l.phy_id);
    b[16..22].copy_from_slice(l.mac);
    put32(b, 24, l.modify);
    put32(b, 28, u32::from(l.active));
    // listen_lmac(v1) = 0
    if l.action != ACT_ADD {
        // 2.4 GHz 기본 응답 속도: CCK 1·2·5.5·11, OFDM 6·12·24 (리눅스 `iwl_mvm_ack_rates` 근사)
        put32(b, 36, 0x0F);
        put32(b, 40, 0x15);
        put32(b, 48, 1); // short_slot
        // EDCA (QoS 아님: 모든 AC = cw 15/1023, aifs 2) — ucode AC 순서 BK BE VI VO, gen2 FIFO 1..4
        for ac in 0..4usize {
            let o = 60 + ac * 8;
            put16(b, o, 15);
            put16(b, o + 2, 1023);
            b[o + 4] = 2;
            b[o + 5] = 1 << (ac + 1);
        }
        put32(b, 136, l.bi);
        put32(b, 140, l.dtim);
    }
    LINK_CONFIG_SIZE
}

/// `STA_CONFIG_CMD` v1 (`struct iwl_sta_cfg_cmd_v1`, 96 바이트) — 공유기 (PEER)
pub fn sta_config(b: &mut [u8], sta_id: u32, peer: &[u8; 6], aid: u16) -> usize {
    b[..96].fill(0);
    put32(b, 0, sta_id);
    put32(b, 4, 0); // link 0
    b[8..14].copy_from_slice(peer);
    b[16..22].copy_from_slice(peer);
    put32(b, 24, 0); // STATION_TYPE_PEER
    put32(b, 28, u32::from(aid));
    96
}

/// `TLC_MNG_CONFIG_CMD` 판 4 (`struct iwl_tlc_config_cmd_v4`, **28 바이트**): sta_id 1 + 예비 3, 폭 0(20 MHz), 방식 0(NON_HT),
/// 안테나(A=1·B=2), SGI 0, flags u16 @8, non_ht_rates u16 @10 (CCK 1·2·5.5·11 = 비트 0~3, OFDM 6~54 = 비트 4~11), ht_rates [2][3] u16 @12, max_mpdu @24, max_tx_op @26
pub fn tlc_config(b: &mut [u8], sta_id: u8, ant: u8, five: bool) -> usize {
    b[..28].fill(0);
    b[0] = sta_id;
    b[6] = ant & 3;
    // non_ht_rates: 속도 번호 비트 (1M=0 … 11M=3, 6M=4 … 54M=11). 5 GHz 는 CCK 가 없다 (리눅스 `rs_fw_set_supp_rates` 의 hw_value)
    put16(b, 10, if five { 0x0FF0 } else { 0x0FFF });
    28
}

/// `STA_REMOVE_CMD`
pub fn sta_remove(b: &mut [u8], sta_id: u32) -> usize {
    put32(b, 0, sta_id);
    4
}

/// `SCD_QUEUE_CONFIG_CMD` v3 추가 (`struct iwl_scd_queue_cfg_cmd`, 36 바이트)
pub fn scd_queue_add(b: &mut [u8], sta_mask: u32, tid: u8, size: u32, bc: u64, tfdq: u64) -> usize {
    b[..36].fill(0);
    put32(b, 0, 0); // IWL_SCD_QUEUE_ADD
    put32(b, 4, sta_mask);
    b[8] = tid;
    put32(b, 12, 0);
    put32(b, 16, ilog2(size) - 3);
    put64(b, 20, bc);
    put64(b, 28, tfdq);
    36
}

/// 같은 명령의 지우기 (`IWL_SCD_QUEUE_REMOVE`)
pub fn scd_queue_remove(b: &mut [u8], sta_mask: u32, tid: u8) -> usize {
    b[..36].fill(0);
    put32(b, 0, 1);
    put32(b, 4, sta_mask);
    put32(b, 8, u32::from(tid));
    36
}

/// `PHY_CONTEXT_CMD` v4 (`struct iwl_phy_context_cmd`, 32 바이트) — 2.4 GHz 20 MHz
pub fn phy_context(b: &mut [u8], action: u32, chan: u8) -> usize {
    b[..32].fill(0);
    put32(b, 0, 0); // phy 0
    put32(b, 4, action);
    put32(b, 8, u32::from(chan)); // channel_info v2: 채널 u32
    b[12] = phy_band(chan);
    b[13] = 0; // IWL_PHY_CHANNEL_MODE20
    b[14] = 0; // ctrl_pos
    put32(b, 16, 0); // lmac 0 — CDB(능력 40) 없는 펌웨어는 5 GHz 도 0 (리눅스 `iwl_mvm_get_lmac_id`, 77·89 모두 CDB 없음)
    // rxchain_info 는 RLC_CONFIG v2 가 있으면 비움
    32
}

/// RX 체인 값 (`iwl_mvm_phy_ctxt_set_rxchain`: 다이버시티로 2/2)
pub fn rx_chain_info(valid_rx: u8) -> u32 {
    (u32::from(valid_rx) << 1) | (2 << 10) | (2 << 12)
}

/// `RLC_CONFIG_CMD` v2 (`struct iwl_rlc_config_cmd`, 32 바이트)
pub fn rlc_config(b: &mut [u8], phy: u32, valid_rx: u8) -> usize {
    b[..32].fill(0);
    put32(b, 0, phy);
    put32(b, 4, rx_chain_info(valid_rx));
    32
}

/// `SESSION_PROTECTION_CMD` (`struct iwl_session_prot_cmd`, 24 바이트): 결합용, 길이 TU
pub fn session_prot(b: &mut [u8], action: u32, ms: u32) -> usize {
    b[..24].fill(0);
    put32(b, 0, 0);
    put32(b, 4, action);
    put32(b, 8, 0); // SESSION_PROTECT_CONF_ASSOC
    put32(b, 12, ms * 1000 / 1024);
    24
}

/// NVM·MCC 채널 표의 5 GHz 부분 (리눅스 `iwl_unii9_nvm_channels`/`iwl_uhb_nvm_channels` 의 14~50 번째 — 22000·AX210 모두 같은 앞부분)
pub const CH5: [u8; 37] = [
    36, 40, 44, 48, 52, 56, 60, 64, 68, 72, 76, 80, 84, 88, 92, 96, 100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, 149, 153, 157,
    161, 165, 169, 173, 177, 181,
];

/// MCC_UPDATE 응답 → (나라 코드, 쓸 수 있는 5 GHz 채널 비트 — [`CH5`] 의 칸 번호).
/// 응답 판(리눅스 `iwl_mvm_update_mcc`): 알림 판(1:0xC8) ≥ 8 → v8 (채널 수 @20·채널 @24), 능력 89(`MCC_UPDATE_11AX_SUPPORT`) → v4 (@16·@20),
/// 아니면 v3 (@12·@16). 펌웨어 77·89 는 능력 89 가 있어 v4. 채널 칸 비트 0 = `NVM_CHANNEL_VALID`.
pub fn parse_mcc_5g(r: &[u8], ver: u8) -> Option<([u8; 2], u64)> {
    let (no, co) = match ver {
        8.. => (20, 24),
        4 => (16, 20),
        _ => (12, 16),
    };
    if r.len() < co {
        return None;
    }
    let cc = [r[5], r[4]];
    let n = get32(r, no) as usize;
    let mut m = 0u64;
    for k in 0..CH5.len() {
        let i = 14 + k;
        let o = co + i * 4;
        if i >= n || o + 4 > r.len() {
            break;
        }
        if get32(r, o) & 1 != 0 {
            m |= 1 << k;
        }
    }
    Some((cc, m))
}

/// 채널 번호의 밴드 (`PHY_BAND_24` = 1, `PHY_BAND_5` = 0)
pub fn phy_band(ch: u8) -> u8 {
    u8::from(ch <= 14)
}

/// `SCAN_REQ_UMAC` v14~17 (`struct iwl_scan_req_umac_v17`, 1940 바이트) — 수동 스캔 (2.4 GHz 1~13 + 쓸 수 있는 5 GHz)
pub const SCAN_REQ_SIZE: usize = 1940;
pub fn scan_req(b: &mut [u8], uid: u32, chans: &[u8], ver: u8) -> usize {
    b[..SCAN_REQ_SIZE].fill(0);
    put32(b, 0, uid);
    put32(b, 4, 6); // IWL_SCAN_PRIORITY_EXT_6
    // 일반 (@8)
    put16(b, 8, (1 << 11) | (1 << 1)); // FORCE_PASSIVE | PASS_ALL
    b[11] = 0; // mac 0
    b[12] = 10; // active dwell
    b[13] = 10;
    b[14] = 2; // adwell 2g
    b[15] = 8;
    b[16] = 10;
    put16(b, 18, 300);
    put32(b, 36, 6);
    b[40] = 110; // passive dwell
    b[41] = 110;
    // 채널 (@44)
    let n = chans.len().min(67);
    b[45] = n as u8;
    b[46] = 10;
    b[47] = 2;
    for (i, c) in chans.iter().take(n).enumerate() {
        let o = 48 + i * 8;
        b[o + 4] = *c;
        if ver < 17 {
            b[o + 5] = phy_band(*c);
        } else {
            put32(b, o, u32::from(phy_band(*c)) << 30); // IWL_CHAN_CFG_FLAGS_BAND_POS
        }
        b[o + 6] = 1; // iter_count
    }
    // 반복 (@584): schedule[0] = {0, 1}
    b[586] = 1;
    SCAN_REQ_SIZE
}

/// `SCAN_ABORT_UMAC` (`struct iwl_umac_scan_abort`, 8 바이트)
pub fn scan_abort(b: &mut [u8], uid: u32) -> usize {
    put32(b, 0, uid);
    put32(b, 4, 0);
    8
}

// ---------------------------------------------------------------- 송신 명령 (TX_CMD v9)
pub const TX_FLAGS_CMD_RATE: u32 = 1 << 0;
pub const TX_FLAGS_ENCRYPT_DIS: u32 = 1 << 1;
pub const TX_FLAGS_HIGH_PRI: u32 = 1 << 2;
/// 속도 (rate_n_flags 판 2): 안테나 A, CCK 1M · OFDM 6M
pub const RATE_ANT_A: u32 = 1 << 14;
pub const RATE_CCK1: u32 = RATE_ANT_A;
pub const RATE_OFDM6: u32 = RATE_ANT_A | (1 << 8);
/// 관리·EAPOL 프레임 속도: 2.4 GHz 는 CCK 1M, 5 GHz 는 CCK 가 없어 OFDM 6M
pub fn mgmt_rate(ch: u32) -> u32 {
    if ch > 14 { RATE_OFDM6 } else { RATE_CCK1 }
}
/// 송신 장치 명령 머리(4) + TX_CMD v9(20)
pub const TX_DEV_HDR: usize = 24;

/// 장치 명령 머리 + `iwl_tx_cmd_v9` (24 바이트)
pub fn tx_cmd(b: &mut [u8], seq: u16, mpdu_len: u16, hdr_len: usize, flags: u32, rate: u32) {
    b[..TX_DEV_HDR].fill(0);
    b[0] = TX_CMD;
    b[1] = 0;
    put16(b, 2, seq);
    put16(b, 4, mpdu_len);
    // offload_assist: MAC 머리 크기(워드) << 8, 4 바이트 맞춤이 아니면 PAD
    let mut oa = ((hdr_len / 2) as u16) << 8;
    if !hdr_len.is_multiple_of(4) {
        oa |= 1 << 13;
    }
    put16(b, 6, oa);
    put32(b, 8, flags);
    put32(b, 20, rate);
}

/// AX210 집안 송신 머리: 장치 명령 머리(4) + `iwl_tx_cmd` v10(28)
pub const TX_DEV_HDR_GEN3: usize = 32;

/// 장치 명령 머리 + `iwl_tx_cmd` (TX_CMD v10, 28 바이트): len · flags(u16) · offload_assist(u32) · dram 8 · rate · 시각 · 예비 4
pub fn tx_cmd_gen3(b: &mut [u8], seq: u16, mpdu_len: u16, hdr_len: usize, flags: u32, rate: u32) {
    b[..TX_DEV_HDR_GEN3].fill(0);
    b[0] = TX_CMD;
    b[1] = 0;
    put16(b, 2, seq);
    put16(b, 4, mpdu_len);
    put16(b, 6, flags as u16);
    let mut oa = ((hdr_len / 2) as u32) << 8;
    if !hdr_len.is_multiple_of(4) {
        oa |= 1 << 13;
    }
    put32(b, 8, oa);
    put32(b, 20, rate);
}

/// AX210 바이트 수 표 칸 (`iwl_pcie_gen2_update_byte_tbl`): 바이트 길이 | 덩이 수 - 1 << 14
pub fn bc_entry_gen3(len: usize, num_tbs: usize) -> u16 {
    let filled = 2 + num_tbs * 10;
    let chunks = filled.div_ceil(64) - 1;
    (len as u16 & 0x3FFF) | ((chunks as u16) << 14)
}

/// 문맥 정보 v2 (`struct iwl_context_info_v2`, 104 바이트)
pub const CTXT_V2_SIZE: usize = 104;
/// PRPH scratch (`struct iwl_prph_scratch`, 1724 바이트) 와 칩에 알리는 크기(`dram.common` 끝까지 1660)
pub const PRPH_SCRATCH_SIZE: usize = 1724;
pub const PRPH_SCRATCH_USED: usize = 1660;
/// PRPH scratch 안 펌웨어 조각 주소 표 자리 (`dram.common`)
pub const PRPH_SCRATCH_DRAM: usize = 124;
/// PRPH scratch 안 PNVM 자리 (`ctrl_cfg.pnvm_cfg`)
pub const PRPH_SCRATCH_PNVM: usize = 16;
pub const PRPH_SCRATCH_RB_SIZE_4K: u32 = 1 << 16;
pub const PRPH_SCRATCH_MTR_MODE: u32 = 1 << 17;
pub const PRPH_MTR_FORMAT_256B: u32 = 0xC0000;
pub const PRPH_SCRATCH_IMR_DEBUG_EN: u32 = 1 << 1;

/// 문맥 정보 v2 에 넣을 주소들 (`iwl_pcie_ctxt_info_v2_alloc`)
pub struct CtxtV2 {
    pub prph_info: u64,
    pub prph_scratch: u64,
    pub rb_stts: u64,
    pub mtr: u64,
    pub mcr: u64,
    pub cmdq_size: u32,
    pub n_rbds: u32,
}

pub fn ctxt_info_v2(b: &mut [u8; CTXT_V2_SIZE], c: &CtxtV2) {
    b.fill(0);
    put64(b, 8, c.prph_info);
    put64(b, 16, c.rb_stts); // cr_head_idx_arr
    put64(b, 24, c.prph_info + 2048); // tr_tail_idx_arr (쪽 반 뒤)
    put64(b, 32, c.prph_info + 3072); // cr_tail_idx_arr (쪽 3/4 뒤)
    put64(b, 52, c.mtr);
    put64(b, 60, c.mcr);
    put16(b, 68, (ilog2(c.cmdq_size) - 3) as u16);
    put16(b, 70, ilog2(c.n_rbds) as u16);
    put64(b, 88, c.prph_scratch);
    put32(b, 96, PRPH_SCRATCH_USED as u32);
}

/// PRPH scratch 의 고정 부분 (판·제어 플래그·빈 버퍼 링) + 펌웨어 조각 주소 (LMAC·UMAC·페이징)
pub struct Scratch<'s> {
    pub hw_rev: u32,
    pub imr: bool,
    pub free_bd: u64,
    pub lmac: &'s [u64],
    pub umac: &'s [u64],
    pub paging: &'s [u64],
}

pub fn prph_scratch(b: &mut [u8; PRPH_SCRATCH_SIZE], c: &Scratch<'_>) {
    b.fill(0);
    put16(b, 0, c.hw_rev as u16);
    put16(b, 2, 0);
    put16(b, 4, (PRPH_SCRATCH_SIZE / 4) as u16);
    let mut f = PRPH_SCRATCH_RB_SIZE_4K | PRPH_SCRATCH_MTR_MODE | PRPH_MTR_FORMAT_256B;
    if c.imr {
        f |= PRPH_SCRATCH_IMR_DEBUG_EN;
    }
    put32(b, 8, f);
    put64(b, 48, c.free_bd); // rbd_cfg.free_rbd_addr
    let d = PRPH_SCRATCH_DRAM;
    for (i, a) in c.umac.iter().take(64).enumerate() {
        put64(b, d + 8 * i, *a);
    }
    for (i, a) in c.lmac.iter().take(64).enumerate() {
        put64(b, d + 512 + 8 * i, *a);
    }
    for (i, a) in c.paging.iter().take(64).enumerate() {
        put64(b, d + 1024 + 8 * i, *a);
    }
}

/// PNVM 자리를 PRPH scratch 에 적는다 (`iwl_pcie_set_pnvm_segments`/`_contig`)
pub fn scratch_set_pnvm(b: &mut [u8; PRPH_SCRATCH_SIZE], base: u64, size: u32) {
    put64(b, PRPH_SCRATCH_PNVM, base);
    put32(b, PRPH_SCRATCH_PNVM + 8, size);
}

/// AX210 수신 빈 칸 (`struct iwl_rx_transfer_desc`, 16 바이트)
pub fn rx_transfer_desc(b: &mut [u8; 16], vid: u16, addr: u64) {
    b.fill(0);
    put16(b, 0, vid);
    put64(b, 8, addr);
}
/// AX210 수신 완료 칸 크기 (`struct iwl_rx_completion_desc`) — rbid 는 +4
pub const RX_CD_SIZE: usize = 32;

// ---------------------------------------------------------------- 알림 읽기
/// 살아남 알림 v6 (`struct iwl_alive_ntf_v7`, 144 바이트)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Alive {
    pub status: u16,
    pub lmac_err: u32,
    pub umac_err: u32,
    pub sku_id: [u32; 3],
    pub umac_major: u32,
    pub umac_minor: u32,
}

pub fn parse_alive(p: &[u8]) -> Option<Alive> {
    if p.len() < 144 {
        return None;
    }
    Some(Alive {
        status: get16(p, 0),
        lmac_err: get32(p, 20),
        umac_major: get32(p, 100),
        umac_minor: get32(p, 104),
        umac_err: get32(p, 108) & !0xC000_0000,
        sku_id: [get32(p, 116), get32(p, 120), get32(p, 124)],
    })
}

/// NVM 정보 (`iwl_nvm_get_info_rsp` 앞부분: 공통·MAC SKU·PHY SKU·LAR)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvmInfo {
    pub flags: u32,
    pub version: u16,
    pub n_hw_addrs: u8,
    pub mac_sku: u32,
    pub tx_chains: u32,
    pub rx_chains: u32,
    pub lar: bool,
}

pub fn parse_nvm(p: &[u8]) -> Option<NvmInfo> {
    if p.len() < 24 {
        return None;
    }
    Some(NvmInfo {
        flags: get32(p, 0),
        version: get16(p, 4),
        n_hw_addrs: p[7],
        mac_sku: get32(p, 8),
        tx_chains: get32(p, 12),
        rx_chains: get32(p, 16),
        lar: get32(p, 20) != 0,
    })
}

/// MAC 주소 (`iwl_flip_hw_address`): 두 레지스터 값 → 6 바이트
pub fn flip_mac(a0: u32, a1: u32) -> [u8; 6] {
    let x = a0.to_le_bytes();
    let y = a1.to_le_bytes();
    [x[3], x[2], x[1], x[0], y[1], y[0]]
}

/// 쓸 만한 MAC (방송·0 아님)
pub fn mac_valid(m: &[u8; 6]) -> bool {
    m[0] & 1 == 0 && m.iter().any(|b| *b != 0)
}

/// 받은 MPDU 설명 (`struct iwl_rx_mpdu_desc` + v1, 48 바이트)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxMpdu {
    pub len: usize,
    pub hdr_off: usize,
    pub pad: bool,
    pub hdr_len: usize,
    pub status: u32,
    pub chan: u8,
    pub rssi: i32,
}
pub const RX_DESC_V1: usize = 48;
pub const RX_STATUS_CRC_OK: u32 = 1 << 0;
pub const RX_STATUS_OVERRUN_OK: u32 = 1 << 1;
pub const RX_STATUS_DECRYPTED: u32 = 1 << 11;

pub const RX_DESC_V3: usize = 64;

/// `v3` = 알림 판 5 이상 (AX210 집안, `iwl_rx_mpdu_desc_v3`: 에너지 @40·41, 채널 @42, 머리 64 바이트)
pub fn parse_rx_mpdu(p: &[u8], v3: bool) -> Option<RxMpdu> {
    let (size, eo) = if v3 { (RX_DESC_V3, 40) } else { (RX_DESC_V1, 32) };
    if p.len() < size {
        return None;
    }
    let len = usize::from(get16(p, 0));
    let f2 = p[3];
    let ea = p[eo];
    let eb = p[eo + 1];
    let e = match (ea, eb) {
        (0, 0) => 0,
        (0, b) | (b, 0) => b,
        (a, b) => a.min(b),
    };
    Some(RxMpdu {
        len,
        hdr_off: size,
        pad: f2 & 0x20 != 0,
        hdr_len: usize::from(f2 & 0x1f) * 2,
        status: get32(p, 12),
        chan: p[eo + 2],
        rssi: if e == 0 { -100 } else { -i32::from(e) },
    })
}

/// 송신 응답 (`struct iwl_tx_resp` v6+): (상태, SSN)
pub fn parse_tx_resp(p: &[u8]) -> Option<(u32, u16, u32)> {
    if p.len() < 48 {
        return None;
    }
    let fc = usize::from(p[0].max(1));
    let st = u32::from(get16(p, 40));
    let q = get16(p, 36);
    let ssn = get32(p, 40 + 4 * fc) & 0xFFF;
    Some((st, q, ssn))
}
pub const TX_STATUS_SUCCESS: u32 = 1;
pub const TX_STATUS_DIRECT_DONE: u32 = 2;

/// 큐 만들기 응답 (`struct iwl_tx_queue_cfg_rsp`): (큐 번호, 쓰기 자리)
pub fn parse_queue_rsp(p: &[u8]) -> Option<(u16, u16)> {
    if p.len() < 8 {
        return None;
    }
    Some((get16(p, 0), get16(p, 4)))
}

/// 펌웨어 이름 고르기 (리눅스 `iwl_drv_get_fwname_pre`) — 칩 표 `fw_files` 의 몇 번째인가:
/// cc → 0 · QuZ → 0 · Qu b0/c0 → 1/2 (Hr 만) · so: gf → 0, hr → 1, gf4(CDB) → 2 · ty: gf → 0 · ma: b0-gf → 0, b0-hr → 1, a0-gf → 2
pub fn fw_index(hw_rev: u32, rf_id: u32) -> Result<usize, &'static str> {
    let rf = rf_type(rf_id);
    let hr = rf == RF_TYPE_HR1 || rf == RF_TYPE_HR2;
    match hw_rev_type(hw_rev) {
        MAC_TYPE_CC => Ok(0),
        t @ (MAC_TYPE_QUZ | MAC_TYPE_QU) => {
            // 빈 OTP 면 RF 번호가 0 — AX201 는 Hr 뿐이므로 Hr 로 본다
            if rf != 0 && !hr {
                return Err("rf_not_hr");
            }
            if t == MAC_TYPE_QUZ {
                return Ok(0);
            }
            match hw_rev_step(hw_rev) {
                1 => Ok(1),
                2 => Ok(2),
                _ => Err("qu_step"),
            }
        }
        MAC_TYPE_SO => match rf {
            RF_TYPE_GF if rf_cdb(rf_id) => Ok(2),
            RF_TYPE_GF => Ok(0),
            _ if hr => Ok(1),
            _ => Err("rf_type"),
        },
        MAC_TYPE_TY => match rf {
            RF_TYPE_GF if !rf_cdb(rf_id) => Ok(0),
            _ => Err("rf_type"),
        },
        MAC_TYPE_MA => match (hw_rev_step(hw_rev), rf) {
            (_, RF_TYPE_GF) if rf_cdb(rf_id) => Err("rf_gf4"),
            (1, RF_TYPE_GF) => Ok(0),
            (1, _) if hr => Ok(1),
            (0, RF_TYPE_GF) => Ok(2),
            (0 | 1, _) => Err("rf_type"),
            _ => Err("ma_step"),
        },
        _ => Err("mac_type"),
    }
}

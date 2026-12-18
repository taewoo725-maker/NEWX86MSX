// made in Kim.T.W. 수정일 : 2026-12-17
//! RTL8723DE 전용 동작 (리눅스 rtw88 `rtw8723d.c`·`rtw8723x.c`·`mac.c` 의 8051 갈래를 옮김, 2.4 GHz 20 MHz 만).
//! 원본 리눅스 rtw88: Copyright(c) 2018-2019 Realtek Corporation, Copyright 2024 Fiona Klute — BSD-3-Clause 로 사용(THIRD-PARTY-NOTICES 참조).
//!
//! 8822C·8821C 와 크게 다른 점:
//! - 칩 안 CPU 가 8051 이라 펌웨어를 레지스터 창(0x1000~0x1FFF, 4 KiB 쪽 번호는 0x80 의 [18:16])에 4 바이트씩 직접 쓴다 (DDMA·예약 페이지 없음).
//! - 큐 설정이 옛 방식(0x200·0x214 한 번에, 경계는 8비트 레지스터), H2C 큐 없음.
//! - RF 쓰기는 SIPI 0x840(경로 A)·0x844(B), 읽기는 0x824/0x82C 에 주소를 쓰고 0x8A0/0x8B8 에서 읽는다.
//! - 블루투스와 안테나를 같이 쓰는 칩: 0x948(BB_SEL_BTG)·0x67[7](BTG 를 무선이 쥠)·LTE 공존 GNT 를 무선 쪽으로 고정해야 받는다.

use crate::dnote;
use crate::rtw_io::{RFREG_MASK, RegIo, ffs};

/// 전원 켜기 표 (리눅스 `card_enable_flow_8723d` 의 PCI·공통 줄, 시험 칩 전용 0x68 줄은 뺌). cmd 1 = 읽고-바꾸고-쓰기, 2 = 기다리기
pub const PWR_ON: [(u16, u8, u8, u8); 24] = [
    (0x0005, 1, 0x88, 0x00),
    (0x0005, 1, 0x18, 0x00),
    (0x0301, 1, 0xFF, 0x00),
    (0x0005, 1, 0x1C, 0x00),
    (0x0075, 1, 0x01, 0x01),
    (0x0006, 2, 0x02, 0x02),
    (0x0075, 1, 0x01, 0x00),
    (0x0006, 1, 0x01, 0x01),
    (0x0005, 2, 0x03, 0x00),
    (0x0005, 1, 0x80, 0x00),
    (0x0005, 1, 0x18, 0x00),
    (0x0005, 1, 0x01, 0x01),
    (0x0005, 2, 0x01, 0x00),
    (0x0010, 1, 0x40, 0x40),
    (0x0049, 1, 0x02, 0x02),
    (0x0063, 1, 0x02, 0x02),
    (0x0062, 1, 0x02, 0x00),
    (0x0058, 1, 0x01, 0x01),
    (0x005A, 1, 0x02, 0x02),
    (0x0069, 1, 0x40, 0x40),
    (0x001F, 1, 0xFF, 0x00),
    (0x0077, 1, 0xFF, 0x00),
    (0x001F, 1, 0xFF, 0x07),
    (0x0077, 1, 0xFF, 0x07),
];

// ---------------------------------------------------------------- 큐 (리눅스 rtw_set_trx_fifo_info · __priority_queue_cfg_legacy)
/// 전송 FIFO 32768 바이트 / 쪽 128 바이트
pub const TXFF_PG: u32 = 32768 / 128;
/// 수신 FIFO 바이트
pub const RXFF: u32 = 16384;
/// 드라이버 예약 쪽 (8051 칩은 이것만 예약 — H2C·CPU 명령 쪽 없음)
pub const RSVD_PG: u32 = 8;
/// PCIe 쪽 표 (`page_table_8723d[1]`): 높음 · 보통 · 낮음 · 추가 · 틈
pub const PG_HQ: u32 = 12;
pub const PG_NQ: u32 = 2;
pub const PG_LQ: u32 = 2;
pub const PG_EXQ: u32 = 0;
pub const PG_GAPQ: u32 = 1;

/// 큐 계산 값: (예약 경계, 공용 쪽 수)
pub const fn trx_calc() -> (u32, u32) {
    let bndy = TXFF_PG - RSVD_PG;
    (bndy, bndy - PG_HQ - PG_LQ - PG_NQ - PG_EXQ - PG_GAPQ)
}

/// `txdma_queue_mapping` + `__priority_queue_cfg_legacy`. 돌려줌: LLT 자동 초기화가 끝났는지
pub fn trxcfg<B: RegIo>(b: &mut B) -> bool {
    let (bndy, pubq) = trx_calc();
    b.w16(0x10C, 0xC5A0); // TXDMA_PQ_MAP (rqpn_table_8723d[1]: VO·VI 보통, BE·BK 낮음, MG 추가, HI 높음)
    b.w8(0x100, 0);
    b.w8(0x100, 0xFF); // CR: 송수신 엔진 켜기 (8051 칩은 H2CQ_CSR 없음)
    b.w32(0x214, PG_NQ | (PG_EXQ << 16)); // RQPN_NPQ
    b.w32(0x200, (1 << 31) | PG_HQ | (PG_LQ << 8) | (pubq << 16)); // RQPN + LD_RQPN
    b.w8(0x114, bndy as u8); // TRXFF_BNDY: 송신 예약 경계
    b.w16(0x116, (RXFF - 128 - 1) as u16); // 수신 FIFO 경계 (REPORT_BUF 128)
    b.w8(0x209, bndy as u8); // DWBCN0_CTRL+1
    b.w8(0x424, bndy as u8); // BCNQ_BDNY
    b.w8(0x425, bndy as u8); // MGQ_BDNY
    b.w8(0x45D, bndy as u8); // WMAC_LBK_BF_HD
    b.set32(0x224, 1 << 16); // AUTO_LLT: 자동 초기화
    let llt = b.poll32(0x224, 1 << 16, 0, 10_000);
    dnote!(*b, "RTW.trx res={} chip=8723D llt={} bndy={:02x} pub={:02x} r200={:08x} r214={:08x}", if llt { "ok" } else { "fail" }, llt as u8, bndy, pubq, b.r32(0x200), b.r32(0x214));
    llt
}

/// `rtw_mac_pre_system_cfg` (8051 갈래): RSV_CTRL = 0, LDO/SPS 선택
pub fn pre_system_cfg<B: RegIo>(b: &mut B) {
    b.w8(0x1C, 0);
    let ldo = b.r32(0xF0) & (1 << 24) != 0; // SYS_CFG1 BIT_LDO
    b.w8(0x7C, if ldo { 0xC3 } else { 0x83 });
}

/// `__rtw_mac_init_system_cfg_legacy` (가운데 2 ms 기다림 두 번 — 한 번의 poll 안에서 4 ms)
pub fn init_system_cfg<B: RegIo>(b: &mut B) {
    b.w8(0x100, 0xFF);
    b.delay_us(2000);
    b.w8(0x423, 0x7F); // HWSEQ_CTRL
    b.delay_us(2000);
    b.set8(0x08, 1 << 3); // SYS_CLKR: WAKEPAD_EN
    b.clr16(0x40, 1 << 12); // GPIO_MUXCFG: EN_SIC 끔
    b.w16(0x100, 0x2FF);
}

/// efuse 읽기 전 허용 (`rtw8723x_efuse_grant(on)` + 뱅크 0 + `cfg_ldo25(false)`)
pub fn efuse_grant<B: RegIo>(b: &mut B) {
    b.w8(0xCF, 0x69); // EFUSE_ACCESS_ON
    b.set16(0x02, 1 << 12); // SYS_FUNC_EN: FEN_ELDR
    b.set16(0x08, (1 << 5) | (1 << 1)); // SYS_CLKR: LOADER_CLK_EN | ANA8M
    b.clr32(0x34, 3 << 8); // 뱅크 0 (WiFi)
    b.clr8(0x37, 0x80); // 2.5V LDO 끄기
}

// ---------------------------------------------------------------- 8051 펌웨어 (리눅스 __rtw_download_firmware_legacy)
/// 펌웨어 파일 머리 크기 (`struct rtw_fw_hdr_legacy`)
pub const FW_HDR: usize = 32;
/// 한 쪽 크기 (`DLFW_PAGE_SIZE_LEGACY`) — 쪽 번호 칸이 3비트라 최대 8 쪽
pub const FW_PAGE: usize = 4096;

/// 머리말 검사: 서명 0x23Dx (리눅스는 크기만 보고, 업체 드라이버는 `(sig & 0xFFF0) == 0x23D0`), 본문이 1 쪽 이상 8 쪽 이하.
/// 돌려줌: (맞음, 머리의 크기 칸이 파일 크기 - 32 와 같은지)
pub fn fw_header_ok(fw: &[u8]) -> (bool, bool) {
    if fw.len() <= FW_HDR {
        return (false, false);
    }
    let sig = u16::from_le_bytes([fw[0], fw[1]]);
    let body = fw.len() - FW_HDR;
    let size_field = usize::from(u16::from_le_bytes([fw[0x0C], fw[0x0D]]));
    (sig & 0xFFF0 == 0x23D0 && body <= 8 * FW_PAGE, size_field == body)
}

/// `wlan_cpu_enable`
pub fn cpu_enable<B: RegIo>(b: &mut B, en: bool) {
    if en {
        b.set8(0x1D, 1); // RSV_CTRL+1: WLMCU_IOIF
        b.set8(0x03, 1 << 2); // SYS_FUNC_EN+1: FEN_CPUEN
    } else {
        b.clr8(0x03, 1 << 2);
        b.clr8(0x1D, 1);
    }
}

/// `en_download_firmware_legacy(true)` 앞부분: CPU 껐다 켜고 MCUFWDL_EN. 돌려줌: MCUFWDL_EN 이 읽히는지
pub fn dl_enable<B: RegIo>(b: &mut B) -> bool {
    cpu_enable(b, false);
    cpu_enable(b, true);
    b.set8(0x80, 1);
    b.r8(0x80) & 1 != 0
}

/// `en_download_firmware_legacy(true)` 뒷부분 + `download_firmware_legacy` 앞: ROM_DLEN 끔, 받은 확인 보고(FWDL_CHK_RPT) 비우기
pub fn dl_begin<B: RegIo>(b: &mut B) {
    b.clr32(0x80, 1 << 19);
    b.set8(0x80, 1 << 2);
}

/// `rtw_write_firmware_page`: 쪽 번호를 0x80[18:16] 에 넣고 0x1000 부터 4 바이트씩 (끝 남는 것은 0 으로 채워 한 번)
pub fn write_page<B: RegIo>(b: &mut B, page: u32, data: &[u8]) {
    let v = (b.r32(0x80) & !(7 << 16)) | ((page << 16) & (7 << 16));
    b.w32(0x80, v);
    let mut a = 0x1000;
    for c in data.chunks(4) {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        b.w32(a, u32::from_le_bytes(w));
        a += 4;
    }
}

/// 다 쓴 뒤 칩이 검사합 확인을 보고했는지 (FWDL_CHK_RPT)
pub fn chk_rpt<B: RegIo>(b: &mut B) -> bool {
    b.r32(0x80) & (1 << 2) != 0
}

/// `en_download_firmware_legacy(false)` + `download_firmware_validate_legacy` 앞부분: MCUFWDL_EN 끔, MCUFWDL_RDY 켜고 WINTINI_RDY 지우고 CPU 다시 시작
pub fn dl_finish<B: RegIo>(b: &mut B) {
    b.clr8(0x80, 1);
    let v = (b.r32(0x80) | (1 << 1)) & !(1 << 6);
    b.w32(0x80, v);
    cpu_enable(b, false);
    cpu_enable(b, true);
}

/// 펌웨어 준비 (`FW_READY_LEGACY` = MCUFWDL_RDY | FWDL_CHK_RPT | WINTINI_RDY | RAM_DL_SEL)
pub fn fw_ready<B: RegIo>(b: &mut B) -> bool {
    b.r32(0x80) & 0xC6 == 0xC6
}

// ---------------------------------------------------------------- MAC (rtw8723x_mac_init · rtw_drv_info_cfg · rtw_core_start 의 RCR)
/// 리눅스 `hal.rcr` 기본값 (APP_FCS·MIC·ICV · PKTCTL_DLEN · HTC_LOC_CTRL · APP_PHYSTS · AB·AM·APM · VHT_DACK). 다른 BSSID 비콘도 받도록 CBSSID 없음
pub const RCR: u32 = 0xF410_400E;

/// `__rtw8723x_mac_init` + `rtw_drv_info_cfg`(8051 갈래) + `rtw_core_start` 가 쓰는 RCR
pub fn mac_init<B: RegIo>(b: &mut B) {
    b.w32(0x604, (1 << 9) | (1 << 12) | (1 << 13)); // TCR
    b.w16(0x6A0, 0xFFFF); // RXFLTMAP0 (관리)
    b.w16(0x6A2, 0x0400); // RXFLTMAP1 (제어)
    b.w16(0x6A4, 0xFFFF); // RXFLTMAP2 (데이터)
    b.w32(0x608, 0x7000_60CE); // RCR (리눅스 mac_init 값, 아래에서 core_start 값으로 바뀜)
    b.w32(0x304, 0); // INT_MIG
    b.w32(0x1C0, 0); // MCUTST_1
    b.w8(0x577, 0x03); // MISC_CTRL: DIS_SECOND_CCA
    b.w8(0x976, 0); // 2ND_CCA_CTRL
    // rtw_drv_info_cfg
    b.w8(0x60F, 4); // RX_DRVINFO_SZ = PHY 상태 4×8 바이트
    b.set32(0x608, 1 << 28); // APP_PHYSTS
    b.clr32(0x7D4, (1 << 8) | (1 << 9));
    // rtw_core_start: rcr 다시 쓰기
    b.w32(0x608, RCR);
    dnote!(*b, "RTW.mac2 res=ok chip=8723D r604={:08x} r608={:08x} r6a2={:04x} r577={:02x}", b.r32(0x604), b.r32(0x608), b.r16(0x6A2), b.r8(0x577));
}

// ---------------------------------------------------------------- RF (SIPI)
/// RF 읽기 (`rtw_phy_read_rf_sipi`): 경로의 HSSI_2 에 주소, 경로 A 의 읽기 가장자리 토글, 120 µs 뒤 PI 켜짐이면 0x8B8/0x8BC, 아니면 0x8A0/0x8A4
pub fn rf_read<B: RegIo>(b: &mut B, path: u32, addr: u32, mask: u32) -> u32 {
    let (hssi1, hssi2, rd, rd_pi) = if path == 0 { (0x820, 0x824, 0x8A0, 0x8B8) } else { (0x828, 0x82C, 0x8A4, 0x8BC) };
    let v = (b.r32(hssi2) & !0x7F80_0000) | ((addr & 0xFF) << 23);
    b.w32(hssi2, v);
    let a = b.r32(0x824);
    b.w32(0x824, a & !0x8000_0000);
    b.w32(0x824, a | 0x8000_0000);
    b.delay_us(120);
    let pi = b.r32(hssi1) & (1 << 8) != 0;
    let v = b.r32(if pi { rd_pi } else { rd }) & 0xFFFFF;
    let mask = mask & RFREG_MASK;
    (v & mask) >> ffs(mask)
}

/// RF 쓰기 (`rtw_phy_write_rf_reg_sipi`, `rf_sipi_addr` = 0x840 · 0x844)
pub fn rf_write<B: RegIo>(b: &mut B, path: u32, addr: u32, mask: u32, data: u32) {
    let addr = addr & 0xFF;
    let mask = mask & RFREG_MASK;
    let mut data = data;
    if mask != RFREG_MASK {
        let o = rf_read(b, path, addr, RFREG_MASK);
        data = (o & !mask) | (data << ffs(mask));
    }
    b.w32(if path == 0 { 0x840 } else { 0x844 }, ((addr << 20) | (data & 0xFFFFF)) & 0x0FFF_FFFF);
    b.delay_us(13);
}

// ---------------------------------------------------------------- PHY (rtw8723d_phy_set_param)
/// 표 앞: BB·RF 켜기
pub fn phy_pre<B: RegIo>(b: &mut B) {
    b.set16(0x02, (1 << 13) | (1 << 1) | 1); // SYS_FUNC_EN: FEN_EN_25_1 | BB_GLB_RST | BB_RSTB
    b.set8(0x1F, 7); // RF_CTRL: RF_EN | RF_RSTB | RF_SDM_RSTB
    b.w8(0x25, 0x80); // AFE_CTRL1+1
}

/// 표 뒤 (LCK 앞까지): 수정 발진기 용량·MAC 시간값·LTR 등. `xtal_k` = efuse 0xB9, `afe` = efuse 0x04
pub fn phy_post<B: RegIo>(b: &mut B, xtal_k: u8, afe: u8) {
    b.clr32(0x608, 1 << 11); // RCR: ADF 끔
    b.set8(0x5A7, 1); // HIQ_NO_LMT_EN_ROOT
    b.set16(0x78, (1 << 4) | (1 << 15)); // AFE_CTRL_4: CK320M_AFE_EN | EN_SYN
    let cap = u32::from(if xtal_k == 0xFF { 0x20 } else { xtal_k } & 0x3F); // 비었으면 업체 기본 0x20
    b.mask32(0x2C, 0x00FF_F000, cap | (cap << 6)); // AFE_CTRL3: 수정 발진기 용량
    b.set32(0x800, (1 << 24) | (1 << 25)); // FPGA0_RFMOD: CCK·OFDM 켜기
    if afe >> 4 == 14 {
        b.set32(0x2C, 1 << 28);
        b.clr32(0x24, 0xF0);
        b.set32(0x7C, 1 << 29);
        b.clr32(0x7C, 1 << 28);
    }
    b.w8(0x51B, 0x09); // SLOT
    b.w8(0x421, 0x1F); // FWHW_TXQ_CTRL+1: TXQ_RPT_EN
    b.w16(0x42A, 0x3030); // RETRY_LIMIT
    b.w32(0x4CC, 0x0201_FFFF); // BAR_MODE_CTRL
    b.w8(0x55A, 0x2); // ATIMWND
    b.w8(0x550, (1 << 4) | (1 << 3) | (1 << 2)); // BCN_CTRL: DIS_TSF_UDT | EN_BCN_FUNCTION | EN_TXBCN_RPT
    let v = (b.r32(0x540) & !0xF_FFFF) | 0x6404; // TBTT_PROHIBIT: 준비 4 · 유지 0x64 (리눅스는 아래 바이트만 쓴다)
    b.w8(0x540, v as u8);
    b.w8(0x512, 0); // PIFS
    b.w8(0x51A, 0x16); // AGGR_BREAK_TIME
    b.w16(0x546, 0x0040); // NAV_PROT_LEN
    b.w16(0x63A, 0x100A); // MAC_SPEC_SIFS
    b.w16(0x514, 0x100A); // SIFS
    b.w16(0x516, 0x100A);
    b.w8(0x4C7, 0x80); // SINGLE_AMPDU_CTRL
    b.w8(0x60C, 0x17); // RX_PKT_LIMIT
    b.w8(0x4CA, 0x0A); // MAX_AGGR_NUM
    b.w8(0x456, 0x1C); // AMPDU_MAX_TIME
    b.w8(0x4E, 0x82); // LEDCFG2: 안테나 선택
    b.w32(0x798, 0x9003_9003); // LTR 쉼 지연
    b.w32(0x79C, 0x883C_883C); // LTR 동작 지연
    b.w32(0x7A4, 0xCB00_4010); // LTR 기본
    b.w32(0x7A8, 0x0123_3425);
    b.set16(0x20C, 1 << 9); // TXDMA_OFFSET_CHK: DROP_DATA_EN
}

/// LCK(LC 보정) 시작 (`__rtw8723x_lck` 앞): 송신 멈추고 RF 0x18 에 BIT15. 돌려줌: (원래 0x18 값, 원래 0xD03)
pub fn lck_start<B: RegIo>(b: &mut B) -> (u32, u8) {
    let ctx = b.r8(0xD03);
    if ctx & 0x70 != 0 {
        b.w8(0xD03, ctx & !0x70);
    } else {
        b.w8(0x522, 0xFF); // TXPAUSE
    }
    let lc = rf_read(b, 0, 0x18, RFREG_MASK);
    rf_write(b, 0, 0x18, RFREG_MASK, lc | (1 << 15));
    (lc, ctx)
}

/// LCK 끝났는지 (RF 0x18 BIT15 가 내려감)
pub fn lck_done<B: RegIo>(b: &mut B) -> bool {
    rf_read(b, 0, 0x18, 1 << 15) != 1
}

/// LCK 마무리 + `phy_set_param` 끝 (IGI 0x50 → 0x20) + `rtw8723x_mac_postinit`
pub fn lck_end<B: RegIo>(b: &mut B, lc: u32, ctx: u8) {
    rf_write(b, 0, 0x18, RFREG_MASK, lc);
    if ctx & 0x70 != 0 {
        b.w8(0xD03, ctx);
    } else {
        b.w8(0x522, 0);
    }
    b.mask32(0xC50, 0xFF, 0x50);
    b.mask32(0xC50, 0xFF, 0x20);
    b.w8(0x421, 0x1F); // mac_postinit: TXQ_RPT_EN
}

// ---------------------------------------------------------------- 채널 (rtw8723d_set_channel, 20 MHz)
/// `rtw8723d_cfg_notch(false)` — 13·14 번 채널의 스퍼 검사(PSD 30 ms 재기)는 하지 않고 늘 끔
fn notch_off<B: RegIo>(b: &mut B) {
    b.mask32(0xC40, 0x1F00_0000, 0x1F);
    b.mask32(0xC40, 1 << 9, 0);
    b.w32(0xD40, 0);
    b.w32(0xD44, 0);
    b.w32(0xD48, 0);
    b.w32(0xD4C, 0);
    b.mask32(0xD2C, 1 << 28, 0);
}

/// `rtw8723d_set_channel`: RF(경로 A·B 의 0x18) → MAC → BB(CCK 필터·20 MHz)
pub fn set_channel<B: RegIo>(b: &mut B, ch: u8) {
    // set_channel_rf
    let mut a = rf_read(b, 0, 0x18, RFREG_MASK);
    let mut bb = rf_read(b, 1, 0x18, RFREG_MASK);
    a = (a & !0xFF) | u32::from(ch);
    bb = (bb & !0xFF) | u32::from(ch);
    a = (a & !(3 << 10)) | (3 << 10); // 20 MHz
    rf_write(b, 0, 0x18, RFREG_MASK, a);
    rf_write(b, 1, 0x18, RFREG_MASK, bb);
    notch_off(b);
    // rtw_set_channel_mac (8051 칩은 TRXPTCL 까지)
    b.w8(0x483, 0); // DATA_SC
    b.clr32(0x668, (1 << 7) | (1 << 8)); // WMAC_TRXPTCL_CTL: RFMOD 20 MHz
    // set_channel_bb
    let dfir: [u32; 3] = if ch <= 13 { [0x64B8_0C1C, 0x0000_8810, 0x0123_5667] } else { [0x0000_B81C, 0, 0x0000_3667] };
    b.w32(0xA24, dfir[0]);
    b.w32(0xA28, dfir[1]);
    b.w32(0xAAC, dfir[2]);
    b.mask32(0x800, 1, 0); // FPGA0_RFMOD
    b.mask32(0x900, 1, 0); // FPGA1_RFMOD
    b.mask32(0x954, 1 << 19, 1); // BBRX_DFIR 켜기
    b.mask32(0x954, 0x0F00_0000, 0xA);
}

/// 송신 전력: efuse 그룹 기준값(CCK = 0x10+그룹, OFDM = BW40 기준 0x16+그룹)에서 4(=1dB) 낮춘 한 값을 모든 속도에 쓴다
/// (8821C 와 같은 단순한 방식, 속도별·규정 한도 표 없음). 비었으면 리눅스 기본표 0x2D. 돌려줌: (cck, ofdm)
pub fn txpwr<B: RegIo>(b: &mut B, ef: &[u8], ch: u8) -> (u32, u32) {
    let g = crate::rtw_chan::txpwr_group(ch);
    let mut c = u32::from(ef[0x10 + g]);
    let mut o = u32::from(ef[0x10 + 6 + g.min(4)]);
    if c > 0x3F {
        c = 0x2D; // 8723D 최대 전력 지수 0x3F
    }
    if o > 0x3F {
        o = 0x2D;
    }
    let (c, o) = (c.saturating_sub(4), o.saturating_sub(4));
    // rtw8723x_txagc 표: 1M = 0xE08[15:8], 2M·5.5M·11M = 0x86C[31:8], OFDM 6~54M = 0xE00·0xE04, MCS0~7 = 0xE10·0xE14
    b.mask32(0xE08, 0x0000_FF00, c);
    b.mask32(0x86C, 0xFFFF_FF00, c * 0x01_0101);
    for r in [0xE00, 0xE04, 0xE10, 0xE14] {
        b.w32(r, o * 0x0101_0101);
    }
    (c, o)
}

// ---------------------------------------------------------------- 공존 (블루투스와 안테나 같이 씀)
/// LTE 공존 간접 읽기 (8723x 는 0x7C0 제어 · 0x7C4 쓸 값 · 0x7C8 읽은 값, 준비 비트 29 를 잠깐 기다림)
pub fn coex_rd<B: RegIo>(b: &mut B, a: u32) -> u32 {
    let _ = b.poll32(0x7C0, 1 << 29, 1 << 29, 200);
    b.w32(0x7C0, 0x800F_0000 | a);
    b.r32(0x7C8)
}

/// LTE 공존 간접 쓰기 (마스크 위치 그대로)
pub fn coex_wr_mask<B: RegIo>(b: &mut B, a: u32, mask: u32, v: u32) {
    let o = coex_rd(b, a);
    let n = (o & !mask) | ((v << ffs(mask)) & mask);
    let _ = b.poll32(0x7C0, 1 << 29, 1 << 29, 200);
    b.w32(0x7C4, n);
    b.w32(0x7C0, 0xC00F_0000 | a);
}

/// 0x948(BB_SEL_BTG) 값: efuse 0xC3(bt_setting) 의 BIT0 = 안테나 같이 씀, BIT6 = 보조(aux) 안테나. 0xFF 면 리눅스처럼 "같이 씀 · 주 안테나"
pub fn bb_sel_btg(bt_setting: u8) -> u16 {
    let bt = if bt_setting == 0xFF { 0x01 } else { bt_setting };
    match (bt & 1 != 0, bt & 0x40 != 0) {
        (true, true) => 0x80,
        (true, false) => 0x200,
        (false, true) => 0x280,
        (false, false) => 0,
    }
}

/// 리눅스 `rtw_coex_power_on_setting` + `rtw_coex_init_hw_config(wifi_only)` 중 펌웨어 명령(H2C) 없는 부분:
/// BB 켜기 → `rtw8723d_coex_cfg_rfe_type`(0x948 안테나 고르기·LTE 공존 끔) → `coex_cfg_gnt_debug` → `rtw8723x_coex_cfg_init` →
/// 무선 우선 비트 → `COEX_SET_ANT_WONLY`(GNT_BT 낮춤·GNT_WL 높임 고정, 경로 제어권 = 무선, 0x67[7] BTG 를 무선이 쥠) → 점수판 → 공존 표 1 → 송신 일시정지 해제
pub fn coex<B: RegIo>(b: &mut B, bt_setting: u8) {
    b.set8(0x02, 3); // BB 켜기(0x948 을 쓰려고)
    // rtw8723d_coex_cfg_rfe_type
    let sel = bb_sel_btg(bt_setting);
    b.w16(0x948, sel);
    coex_wr_mask(b, 0x38, 1 << 7, 0); // LTE 공존 끔
    coex_wr_mask(b, 0xA0, 0xFFFF, 0xFFFF);
    coex_wr_mask(b, 0xA4, 0xFFFF, 0xFFFF);
    // rtw8723d_coex_cfg_gnt_debug: 시험용 신호 핀 끄기
    b.mask8(0x4E, 1 << 6, 0);
    b.mask8(0x67, 1, 0);
    b.mask8(0x4A, 1 << 4, 0);
    b.mask8(0x42, 1 << 1, 0);
    b.mask8(0x67, 1 << 1, 0);
    b.mask8(0x66, 1 << 7, 0);
    b.mask8(0x09, 1 << 1, 0);
    b.mask8(0x73, 1 << 3, 0);
    // rtw8723x_coex_cfg_init
    b.set8(0x550, 1 << 3); // BCN_CTRL: TBTT 인터럽트
    b.mask8(0x790, 0x3F, 0x5); // BT 보고 주기
    b.w8(0x778, 1); // BT 통계
    b.set32(0x40, 1 << 5); // PTA (BT 쪽 3선)
    b.set32(0x40, 1 << 9);
    b.set8(0x4C6, 1 << 4); // PTA_WL_TX_EN
    // 무선 우선: 응답(3)·비콘(6)·비콘 큐(27) — 0x6CC 부터 비트 번호
    b.mask8(0x6CC, 1 << 3, 1);
    b.mask8(0x6CC, 1 << 6, 1);
    b.mask8(0x6CF, 1 << 3, 1);
    // COEX_SET_ANT_WONLY
    coex_wr_mask(b, 0x38, 0xC000, 1); // GNT_BT = 소프트웨어 낮춤
    coex_wr_mask(b, 0x38, 0x0C00, 1);
    coex_wr_mask(b, 0x38, 0x3000, 3); // GNT_WL = 소프트웨어 높임
    coex_wr_mask(b, 0x38, 0x0300, 3);
    b.set8(0x73, 1 << 2); // SYS_SDIO_CTRL+3: LTE_MUX_CTRL_PATH (경로 제어권 = 무선)
    b.set8(0x67, 1 << 7); // BTG_SEL: BIT_MASK_BTG_WL
    b.w16(0xAA, 0x8003); // 점수판: 무선 켜짐·동작 (BT_INT_EN)
    // 공존 표 1 (같이 씀·따로 씀 둘 다 0x55555555)
    b.w32(0x6C0, 0x5555_5555);
    b.w32(0x6C4, 0x5555_5555);
    b.w32(0x6C8, 0xF0FF_FFFF);
    b.w8(0x522, 0); // 송신 일시정지 해제
    let g = coex_rd(b, 0x38);
    dnote!(*b, "RTW.coex res=ok chip=8723D bt={:02x} sel948={:04x} g38={:08x} r67={:02x} r70={:08x} txpause={:02x}", bt_setting, b.r16(0x948), g, b.r8(0x67), b.r32(0x70), b.r8(0x522));
}

/// PHY 상태(수신 서술자 뒤 drv_info 첫 낱말)에서 dBm: 쪽 0(CCK) = PWDB - 97, 쪽 1(OFDM) = PWDB_A - 110 (`query_phy_status_page0/1`)
pub fn rssi(ps0: u8, ps1: u8) -> Option<i32> {
    let pwd = i32::from(ps1);
    if pwd == 0 || pwd >= 100 {
        return None;
    }
    match ps0 & 0xF {
        0 => Some(pwd - 97),
        1 => Some(pwd - 110),
        _ => None,
    }
}

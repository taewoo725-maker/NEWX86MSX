// made in Kim.T.W. 수정일 : 2026-12-20
//! 8851B 의 작은 값 표 (펌웨어 올리기 모양, `QTA_DLFW`). 리눅스 `rtw8851b.c`·`mac.c` 의 `rtw89_mac_size`·`rtw8851b_dle_mem_pcie`·`rtw8851b_hfc_param_ini_pcie`.
//! 큰 표(BB/RF/NCTL, 8851B 는 약 3,200 항목)는 `phy_tables.rs`.
//! Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).

/// DLE 크기 한 칸: 쪽 크기(바이트), 이어진 쪽 수, 안 이어진 쪽 수
#[derive(Clone, Copy)]
pub struct DleSize {
    pub pge: u32,
    pub lnk: u32,
    pub unlnk: u32,
}

/// WDE 의 `wde_size9` (64 바이트 쪽, 이어짐 0, 안 이어짐 1024)
pub const WDE_SIZE9: DleSize = DleSize { pge: 64, lnk: 0, unlnk: 1024 };
/// PLE 의 `ple_size8` (128 바이트 쪽, 이어짐 64, 안 이어짐 960)
pub const PLE_SIZE8: DleSize = DleSize { pge: 128, lnk: 64, unlnk: 960 };
/// 8851B 의 `fifo_size` (8852B 와 같은 값) (DLE 가 쓰는 전체 크기, 합이 이와 같아야 한다)
pub const FIFO_SIZE: u32 = 196_608;

/// WDE 몫 (hif, wcpu, pkt_in, cpu_io)
#[derive(Clone, Copy)]
pub struct WdeQuota {
    pub hif: u16,
    pub wcpu: u16,
    pub pkt_in: u16,
    pub cpu_io: u16,
}
/// `wde_qt4` (펌웨어 올리기 모양: 모두 0)
pub const WDE_QT4: WdeQuota = WdeQuota { hif: 0, wcpu: 0, pkt_in: 0, cpu_io: 0 };
/// `wde_qt6` (8851B SCC 모양 = {448, 48, 0, 16}) 의 wcpu — 펌웨어 올리기 때 WDE 1번 몫의 min 으로 빌려 쓴다 (`ext_wde_min_qt_wcpu`)
pub const WDE_QT6_WCPU: u16 = 48;

/// PLE 몫: cma0_tx, cma1_tx, c2h, h2c, wcpu, mpdu_proc, cma0_dma, cma1_dma, bb_rpt, wd_rel, cpu_io
pub type PleQuota = [u16; 11];
/// `ple_qt13` (펌웨어 올리기 모양)
pub const PLE_QT13: PleQuota = [0, 0, 16, 48, 0, 0, 0, 0, 0, 0, 0];

/// HFC: H2C 채널 앞비용(`hfc_preccfg_pcie.h2c_prec`)과 가득 조건(`h2c_full_cond`)
pub const HFC_H2C_PREC: u32 = 40;
pub const HFC_H2C_FULL_COND: u32 = 0;

// made in Kim.T.W. 수정일 : 2026-12-19
//! Realtek rtw88 집안 무선랜 드라이버 (RTL8822CE 10EC:C822 · RTL8821CE 10EC:C821 · RTL8822BE 10EC:B822 · RTL8723DE 10EC:D723, 8822BE·8723DE 는 실제 칩 시험 전) — 9.0.23 `uefi/rtwdet.c` 이식 (리눅스 rtw88 의 순서·값을 참고한 BSD-3-Clause 계열 코드, THIRD-PARTY-NOTICES 참조).
//! RTL8723DE 는 칩 안 CPU 가 8051 이라 펌웨어 올리기·큐 설정이 다르다 — 그 갈래는 `rtw_chan23d.rs`.
//!
//! 하드웨어는 [`Bus`] 뒤에 있어(BAR2 레지스터·DMA 영역·시계) 호스트에서 가짜 칩으로 시험하고, UEFI 에서는 `io-boot` 가 실제 MMIO·DMA 로 구현한다.
//! 칩 켜기부터 접속까지 전부 `poll` 이 조금씩 진행한다(기다릴 일은 시계로 재고 돌아온다 — 한 번의 `poll` 이 몇 ms 이상 막는 곳은 RF 보정 한 곳뿐).
//!
//! 켜는 순서(C `rtwdet_work` → `rtw_dlfw`): 전원 표 → MAC 시스템 설정 → efuse → 신호등 링 → 펌웨어 올리기(4 KiB 씩) → 준비 확인 →
//! `trxcfg` → `macinit` → PHY 표(조각조각) → 안테나 → RF 보정 → 채널 6·36·6 → 수신·송신 링 → 공존 → `Ready`.
//! 그 뒤: 스캔(1~13번 채널을 돌며 probe request + 비콘 듣기), 인증·결합([`crate::dot11`]), 4-way 는 공통 계층([`crate::dev::WifiLink`])이 하고 데이터 프레임의 CCMP 는 이 드라이버가 소프트웨어로 한다.
//!
//! **칩 표** [`CHIPS`]: 칩마다 다른 값(PCI 번호·이름·파일·전원 표·큐·퓨즈 위치)은 표 한 줄에 있고, 동작이 다른 몇 곳
//! (MAC 초기화·PHY 앞뒤·RF 쓰기·RF 보정·채널·송신 전력·공존)만 [`Kind`] 로 가른다. 새 rtw88 칩은 표에 한 줄 + 다른 곳 몇 줄.
//!
//! 이 판에 없는 것: 5 GHz 접속, 40/80 MHz, 절전.

use crate::dev::{AssocState, DevState, KeyInfo, WifiDev};
use crate::dnote;
use crate::dot11::{self, Ap, ApList};
use crate::rtw_chan;
use crate::rtw_chan21;
use crate::rtw_chan2b;
use crate::rtw_rfk::{self, RfkState};
pub use crate::rtw_io::Bus;
use crate::rtw_io::RegIo;
use crate::wpa::{self, Aes128};

// RTL8723DE 전용 (lib.rs 를 건드리지 않으려고 여기서 선언)
#[path = "rtw_chan23d.rs"]
mod rtw_chan23d;

/// 펌웨어·PHY 표 파일 (USB 의 `DRV\` 아래, 이름은 칩 표의 `fw_file`·`phy_file`)
#[derive(Clone, Copy, Default)]
pub struct Files<'a> {
    pub fw: &'a [u8],
    pub phy: &'a [u8],
}

// ---------------------------------------------------------------- DMA 배치 (C `rtw_scan`/`rtw_dlfw` 와 같은 순서, 송신 칸만 2048 로 키움)
/// 수신 링 칸 수 · 칸 크기
const RXN: u32 = 128;
const RXBUF: usize = 4096;
/// 송신 링 칸 수 · 칸 크기(서술자 48 + 프레임). C 는 768 이었으나 IP 1500 이 들어가야 해서 2048
const TXN: u32 = 8;
const TXSLOT: usize = 2048;
const DMA_FW_RING: usize = 0;
const DMA_FW_PKT: usize = 4096;
const DMA_RXBD: usize = 8192;
const DMA_RXBUF: usize = 12288;
const DMA_TXBD0: usize = DMA_RXBUF + RXN as usize * RXBUF;
const DMA_TXBD1: usize = DMA_TXBD0 + 256;
const DMA_TXPK0: usize = DMA_TXBD0 + 4096;
const DMA_TXPK1: usize = DMA_TXPK0 + TXN as usize * TXSLOT;
/// 필요한 DMA 영역 크기
pub const DMA_NEED: usize = DMA_TXPK1 + TXN as usize * TXSLOT;
const TXBD_IDX: [u32; 2] = [0x3B0, 0x3A8];

/// 켜기 실패 단계 번호(`DevState::Failed`)
pub const FAIL_REGS: i32 = 1;
pub const FAIL_POWER: i32 = 2;
pub const FAIL_FWFILE: i32 = 3;
pub const FAIL_EFUSE: i32 = 4;
pub const FAIL_DMA: i32 = 5;
pub const FAIL_RING: i32 = 6;
pub const FAIL_FWDL: i32 = 7;
pub const FAIL_FWRDY: i32 = 8;
pub const FAIL_TRX: i32 = 9;
pub const FAIL_PHY: i32 = 10;
pub const FAIL_RFK: i32 = 11;

/// 전원 켜기 표 (C `pwr_on[]`: PCI 에 해당하는 줄만). cmd 1 = 읽고-바꾸고-쓰기, 2 = 기다리기
const PWR_ON: [(u16, u8, u8, u8); 23] = [
    (0x002E, 1, 0x04, 0x04),
    (0x002D, 1, 0x01, 0x00),
    (0x007F, 1, 0x80, 0x00),
    (0x0005, 1, 0x98, 0x00),
    (0x0005, 1, 0x1C, 0x00),
    (0x0075, 1, 0x01, 0x01),
    (0x0006, 2, 0x02, 0x02),
    (0x0075, 1, 0x01, 0x00),
    (0x002E, 1, 0x08, 0x00),
    (0x0006, 1, 0x01, 0x01),
    (0x0005, 1, 0x18, 0x00),
    (0x1018, 1, 0x04, 0x04),
    (0x0005, 1, 0x01, 0x01),
    (0x0005, 2, 0x01, 0x00),
    (0x0074, 1, 0x20, 0x20),
    (0x0071, 1, 0x10, 0x00),
    (0x0062, 1, 0xE0, 0xE0),
    (0x0061, 1, 0xE0, 0x00),
    (0x001F, 1, 0xC0, 0x80),
    (0x00EF, 1, 0xC0, 0x80),
    (0x1045, 1, 0x10, 0x10),
    (0x0010, 1, 0x04, 0x04),
    (0x1064, 1, 0x02, 0x02),
];

/// 송수신 큐 계획 (C `TrxPlan`: 전송 FIFO 쪽 수 · 수신 FIFO 바이트 …)
#[derive(Clone, Copy, Debug)]
pub struct TrxPlan {
    txff_pg: u32,
    rxff_bytes: u32,
    drv_pg: u32,
    csi_pg: u32,
    hq: u32,
    lq: u32,
    nq: u32,
    exq: u32,
    gapq: u32,
}
const TRX_8822C: TrxPlan = TrxPlan { txff_pg: 2048, rxff_bytes: 24576, drv_pg: 16, csi_pg: 50, hq: 64, lq: 64, nq: 64, exq: 64, gapq: 1 };
const TRX_8821C: TrxPlan = TrxPlan { txff_pg: 512, rxff_bytes: 16384, drv_pg: 8, csi_pg: 0, hq: 16, lq: 16, nq: 16, exq: 14, gapq: 1 };
const TRX_8822B: TrxPlan = TrxPlan { txff_pg: 2048, rxff_bytes: 24576, drv_pg: 8, csi_pg: 0, hq: 64, lq: 64, nq: 64, exq: 64, gapq: 1 };
/// 8723D (8051 칩): 값은 표에 적어 두지만 계산·쓰기는 `rtw_chan23d::trx_calc`·`trxcfg` 가 한다 (예약 = 드라이버 쪽만)
const TRX_8723D: TrxPlan = TrxPlan {
    txff_pg: rtw_chan23d::TXFF_PG,
    rxff_bytes: rtw_chan23d::RXFF,
    drv_pg: rtw_chan23d::RSVD_PG,
    csi_pg: 0,
    hq: rtw_chan23d::PG_HQ,
    lq: rtw_chan23d::PG_LQ,
    nq: rtw_chan23d::PG_NQ,
    exq: rtw_chan23d::PG_EXQ,
    gapq: rtw_chan23d::PG_GAPQ,
};

/// 전원 켜기 표 RTL8821CE (C `pwr_on_8821[]`, 리눅스 rtw8821c 의 PCI 순서: 카드 끔 → 준비 → 동작)
const PWR_ON_8821: [(u16, u8, u8, u8); 18] = [
    (0x0005, 1, 0x98, 0x00),
    (0x0300, 1, 0xFF, 0x00),
    (0x0301, 1, 0xFF, 0x00),
    (0x0005, 1, 0x1C, 0x00),
    (0x0075, 1, 0x01, 0x01),
    (0x0006, 2, 0x02, 0x02),
    (0x0075, 1, 0x01, 0x00),
    (0x0006, 1, 0x01, 0x01),
    (0x0005, 1, 0x80, 0x00),
    (0x0005, 1, 0x18, 0x00),
    (0x0005, 1, 0x01, 0x01),
    (0x0005, 2, 0x01, 0x00),
    (0x0020, 1, 0x08, 0x08),
    (0x0074, 1, 0x20, 0x20),
    (0x0022, 1, 0x02, 0x00),
    (0x0062, 1, 0xE0, 0xE0),
    (0x0061, 1, 0xE0, 0x00),
    (0x007C, 1, 0x02, 0x00),
];

/// 전원 켜기 표 RTL8822BE (리눅스 rtw8822b `card_enable_flow_8822b` 의 PCI·공통 줄: 카드 끔 → 준비 → 동작)
const PWR_ON_8822B: [(u16, u8, u8, u8); 22] = [
    (0x0005, 1, 0x98, 0x00),
    (0x0300, 1, 0xFF, 0x00),
    (0x0301, 1, 0xFF, 0x00),
    (0x0012, 1, 0x02, 0x00),
    (0x0012, 1, 0x01, 0x01),
    (0x0005, 1, 0x1C, 0x00),
    (0x0075, 1, 0x01, 0x01),
    (0x0006, 2, 0x02, 0x02),
    (0x0075, 1, 0x01, 0x00),
    (0x0006, 1, 0x01, 0x01),
    (0x0005, 1, 0x80, 0x00),
    (0x0005, 1, 0x18, 0x00),
    (0x0005, 1, 0x01, 0x01),
    (0x0005, 2, 0x01, 0x00),
    (0x0020, 1, 0x08, 0x08),
    (0x10A8, 1, 0xFF, 0x00),
    (0x10A9, 1, 0xFF, 0xEF),
    (0x10AA, 1, 0xFF, 0x0C),
    (0x0029, 1, 0xFF, 0xF9),
    (0x0024, 1, 0x04, 0x00),
    (0x0074, 1, 0x20, 0x20),
    (0x00AF, 1, 0x20, 0x20),
];

/// 칩 갈래 — 동작이 다른 곳만 이것으로 가른다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// RTL8822C (2x2, RF 직접 접근 0x3C00/0x4C00, RF 보정 있음)
    C8822,
    /// RTL8821C (1x1, RF 읽기 0x2800 · 쓰기 SIPI 0xC90, RF 보정 없음)
    C8821,
    /// RTL8822B (2x2, RF 읽기 0x2800·0x2C00 · 쓰기 SIPI 0xC90·0xE90, PHY 표 조건을 켜기 때 고름, RF 보정 없음)
    C8822B,
    /// RTL8723D (1x1 2.4 GHz + 블루투스, 8051 CPU: 펌웨어를 레지스터 창으로 쪽마다 · 옛 큐 레지스터 · RF SIPI 0x840 · 송신 서술자 40 바이트)
    C8723D,
}

/// 칩 표 한 줄: 칩마다 다른 값
#[derive(Debug)]
pub struct Chip {
    /// PCI 장치 번호 (제조사는 [`VENDOR`])
    pub device: u16,
    pub name: &'static str,
    /// 장치 목록에 보이는 이름
    pub label: &'static str,
    pub kind: Kind,
    /// USB `DRV\` 아래 파일 이름
    pub fw_file: &'static str,
    pub phy_file: &'static str,
    /// 펌웨어 머리말 첫 바이트 (0x22 = 8822, 0x21 = 8821, 0xD1 = 8723D 의 8051 머리 서명 0x23D1 아래 바이트)
    pub fw_sig: u8,
    /// PHY 표 파일의 구역 수 (8822C: MAC BB AGC 보정 RF-B RF-A = 6, 8821C·8723D: MAC BB AGC RF-A = 4, 8822B: MAC BB AGC RF-A RF-B = 5)
    pub phy_secs: u32,
    pub trx: TrxPlan,
    pub pwr: &'static [(u16, u8, u8, u8)],
    /// efuse 물리 크기 · 보호 영역 바이트 · 논리 지도 크기 · 논리 MAC 주소 위치
    pub ef_phy_size: usize,
    pub ef_protect: usize,
    pub ef_log_size: usize,
    pub ef_mac: usize,
}

/// Realtek PCI 제조사 번호
pub const VENDOR: u16 = 0x10EC;

/// **칩 표** — 새 rtw88 칩은 여기에 한 줄을 더하고, 동작이 다른 곳에 `Kind` 갈래를 더한다
pub const CHIPS: [Chip; 4] = [
    Chip {
        device: 0xC822,
        name: "Realtek RTL8822CE",
        label: "Realtek RTL8822CE (Wi-Fi)",
        kind: Kind::C8822,
        fw_file: "DRV\\rtw8822c_fw.bin",
        phy_file: "DRV\\rtw8822c_phy.bin",
        fw_sig: 0x22,
        phy_secs: 6,
        trx: TRX_8822C,
        pwr: &PWR_ON,
        ef_phy_size: 512,
        ef_protect: 124,
        ef_log_size: 768,
        ef_mac: 0x120,
    },
    Chip {
        device: 0xC821,
        name: "Realtek RTL8821CE",
        label: "Realtek RTL8821CE (Wi-Fi)",
        kind: Kind::C8821,
        fw_file: "DRV\\rtw8821c_fw.bin",
        phy_file: "DRV\\rtw8821c_phy.bin",
        fw_sig: 0x21,
        phy_secs: 4,
        trx: TRX_8821C,
        pwr: &PWR_ON_8821,
        ef_phy_size: 512,
        ef_protect: 96,
        ef_log_size: 512,
        ef_mac: 0xD0,
    },
    Chip {
        device: 0xB822,
        name: "Realtek RTL8822BE",
        label: "Realtek RTL8822BE (Wi-Fi)",
        kind: Kind::C8822B,
        fw_file: "DRV\\rtw8822b_fw.bin",
        phy_file: "DRV\\rtw8822b_phy.bin",
        fw_sig: 0x22,
        phy_secs: 5,
        trx: TRX_8822B,
        pwr: &PWR_ON_8822B,
        ef_phy_size: 1024,
        ef_protect: 96,
        ef_log_size: 768,
        ef_mac: 0xD0,
    },
    Chip {
        device: 0xD723,
        name: "Realtek RTL8723DE",
        label: "Realtek RTL8723DE (Wi-Fi)",
        kind: Kind::C8723D,
        fw_file: "DRV\\rtw8723d_fw.bin",
        phy_file: "DRV\\rtw8723d_phy.bin",
        fw_sig: 0xD1,
        phy_secs: 4,
        trx: TRX_8723D,
        pwr: &rtw_chan23d::PWR_ON,
        ef_phy_size: 512,
        ef_protect: 97, // 리눅스 ptct_efuse_size = 96 + 1
        ef_log_size: 512,
        ef_mac: 0xD0, // rtw8723xe_efuse.mac_addr
    },
];

/// PCI 장치 번호로 칩 표 줄 찾기
pub fn find_chip(vendor: u16, device: u16) -> Option<&'static Chip> {
    if vendor != VENDOR {
        return None;
    }
    CHIPS.iter().find(|c| c.device == device)
}

/// `trxcfg` 가 계산하는 값 (시험이 C 기준값 — 예약 110 · 경계 1938 · 공용 1681 · H2C 1986쪽 — 과 대조)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrxCalc {
    pub rsvd: u32,
    pub bndy: u32,
    pub pubq: u32,
    pub h2c_addr: u32,
    pub h2c_size: u32,
}

fn trx_calc(pl: &TrxPlan) -> TrxCalc {
    let rsvd = pl.drv_pg + 24 + 8 + 8 + 4 + pl.csi_pg;
    let bndy = pl.txff_pg - rsvd;
    let pubq = pl.txff_pg - (pl.hq + pl.nq + pl.lq + pl.exq + pl.gapq) - rsvd;
    TrxCalc { rsvd, bndy, pubq, h2c_addr: (bndy + pl.drv_pg + 24 + 8) << 7, h2c_size: 8 << 7 }
}

/// 켜기 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Power,
    MacSys,
    Efuse,
    Ring,
    FwStart,
    FwChunk,
    FwReady,
    Mac,
    Phy,
    Rfk,
    Chan,
    Rings,
    Done,
}

/// 인증·결합 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cx {
    Idle,
    /// (시도, 보낸 시각; 0 = 아직 안 보냄)
    Auth(u8, u32),
    Assoc(u8, u32),
    Done,
    Failed(i32),
}

const RXQ: usize = 16;
const RXQ_BYTES: usize = 1536;
const SCR: usize = 2560;
const TXB: usize = 48 + 4096;
/// 스캔 반복 수(C `SCAN_PASSES`)와 채널당 듣는 시간
const SCAN_PASSES: u32 = 7;
const SCAN_DWELL_MS: u32 = 110;
/// 연결된 공유기 비콘이 이만큼 안 오면 끊긴 것(C 10 초)
const BEACON_LOSS_MS: u32 = 10_000;

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// rtw88 칩 드라이버 (어느 칩인지는 `chip`)
pub struct Rtw<'a, B: Bus> {
    bus: B,
    files: Files<'a>,
    chip: &'static Chip,
    /// 8821C 채널 설정에 쓰는 CCK 송신 필터 기본값 (PHY 표 뒤 0xA24·0xA28·0xAAC)
    ch_param: [u32; 3],
    state: DevState,
    stage: Stage,
    /// 이 시각(ms)이 되기 전에는 켜기 단계를 진행하지 않는다
    wake: u32,
    deadline: u32,
    // 켜기 중간값
    fw_segs: [(u32, u32); 3],
    fseg: usize,
    foff: u32,
    fbase: usize,
    ffirst: bool,
    fw_bak: [u32; 5],
    fw_why: &'static str,
    phy_sct: u32,
    phy_i: u32,
    phy_off: usize,
    phy_phase: u8,
    phy_wr: u32,
    phy_rf: u32,
    /// PHY 표 조건 (종류 4·5 줄): 지금 줄을 쓸지 · 이미 맞은 갈래가 있었는지 · 마지막 조건 머리
    cond_on: bool,
    cond_hit: bool,
    cond_pos: u32,
    chan_i: u8,
    efa: u32,
    cut: u8,
    mm_n: u32,
    mm_first: u32,
    ef_phy: [u8; 1024],
    ef_log: [u8; 768],
    xtal: u8,
    rfk: RfkState,
    /// RF 보정 오류를 켜기 실패로 본다(C 와 같음). 호스트 시험의 가짜 칩은 보정 준비 비트를 못 내므로 끈다
    rfk_strict: bool,
    /// 8723D: 다음에 올릴 펌웨어 쪽 · MCUFWDL_EN 재시도 수 · LCK 앞 RF 0x18 값 · LCK 앞 0xD03
    w51_page: u32,
    w51_try: u8,
    w51_lc: u32,
    w51_ctx: u8,
    mac: [u8; 6],
    // 수신
    rp: u32,
    scr: [u8; SCR],
    aps: ApList,
    cur_ch: u8,
    /// 수신 통계
    pub rx_frames: u32,
    pub rx_bad: u32,
    pub rx_c2h: u32,
    // 송신
    txwp: [u32; 2],
    // 스캔
    scan_active: bool,
    scan_pass: u32,
    scan_ch: u8,
    scan_phase: u8,
    scan_wake: u32,
    // 접속
    cx: Cx,
    tgt: Ap,
    tgt_ssid: [u8; 32],
    tgt_ssid_len: usize,
    listen: bool,
    bcq: bool,
    auth_status: Option<u16>,
    assoc_status: Option<(u16, u16)>,
    deauthed: bool,
    port_open: bool,
    linked: bool,
    lost: bool,
    last_bcn: u32,
    seq: u16,
    tk: Option<Aes128>,
    gtk: Option<Aes128>,
    /// CCMP 수신 PN 되풀이 검사표 (복호가 성공한 프레임만 검사)
    rx_pn: wpa::RxPnWindow,
    gtk_raw: [u8; 16],
    grp_tkip: bool,
    txpn: [u8; 6],
    // 받은 이더넷 프레임 줄
    rxq: [[u8; RXQ_BYTES]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    tx_buf: [u8; TXB],
    plain: [u8; 1800],
}

impl<'a, B: Bus> Rtw<'a, B> {
    pub fn new(bus: B, files: Files<'a>, chip: &'static Chip) -> Self {
        Self {
            bus,
            files,
            chip,
            ch_param: [0; 3],
            state: DevState::Off,
            stage: Stage::Power,
            wake: 0,
            deadline: 0,
            fw_segs: [(0, 0); 3],
            fseg: 0,
            foff: 0,
            fbase: 64,
            ffirst: true,
            fw_bak: [0; 5],
            fw_why: "",
            phy_sct: 0,
            phy_i: 0,
            phy_off: 0,
            phy_phase: 0,
            phy_wr: 0,
            phy_rf: 0,
            cond_on: true,
            cond_hit: false,
            cond_pos: 0,
            chan_i: 0,
            efa: 0,
            cut: 0,
            mm_n: 0,
            mm_first: 0,
            ef_phy: [0xFF; 1024],
            ef_log: [0xFF; 768],
            xtal: 0,
            rfk: RfkState::default(),
            rfk_strict: true,
            w51_page: 0,
            w51_try: 0,
            w51_lc: 0,
            w51_ctx: 0,
            mac: [0; 6],
            rp: 0,
            scr: [0; SCR],
            aps: ApList::new(),
            cur_ch: 6,
            rx_frames: 0,
            rx_bad: 0,
            rx_c2h: 0,
            txwp: [0; 2],
            scan_active: false,
            scan_pass: 0,
            scan_ch: 1,
            scan_phase: 0,
            scan_wake: 0,
            cx: Cx::Idle,
            tgt: Ap::EMPTY,
            tgt_ssid: [0; 32],
            tgt_ssid_len: 0,
            listen: false,
            bcq: false,
            auth_status: None,
            assoc_status: None,
            deauthed: false,
            port_open: false,
            linked: false,
            lost: false,
            last_bcn: 0,
            seq: 0,
            tk: None,
            gtk: None,
            rx_pn: wpa::RxPnWindow::new(),
            gtk_raw: [0; 16],
            grp_tkip: false,
            txpn: [0; 6],
            rxq: [[0; RXQ_BYTES]; RXQ],
            rxq_len: [0; RXQ],
            rxq_head: 0,
            rxq_tail: 0,
            tx_buf: [0; TXB],
            plain: [0; 1800],
        }
    }

    /// 버스를 돌려 받는다(칩은 이미 `power_off` 됨)
    pub fn into_bus(self) -> B {
        self.bus
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }

    /// 칩 표 줄
    pub fn chip(&self) -> &'static Chip {
        self.chip
    }

    fn is21(&self) -> bool {
        self.chip.kind == Kind::C8821
    }

    /// 8821C·8822B 세대 (efuse LDO 0x37 · RF 쓰기 SIPI · RF 보정 없음 · PHY 상태 쪽 1 도 PWDB 같은 자리)
    fn sipi_gen(&self) -> bool {
        matches!(self.chip.kind, Kind::C8821 | Kind::C8822B)
    }

    /// 8723D (8051 CPU 칩)
    fn is23d(&self) -> bool {
        self.chip.kind == Kind::C8723D
    }

    /// 송신 서술자 크기 (리눅스 `tx_pkt_desc_sz`: 8723D 40, 나머지 48)
    fn txd(&self) -> usize {
        if self.is23d() { 40 } else { 48 }
    }

    /// RF 보정 오류를 켜기 실패로 볼지(기본 참 — C 와 같다)
    pub fn set_rfk_strict(&mut self, strict: bool) {
        self.rfk_strict = strict;
    }

    /// 켜기를 시작한다(상태 `Starting`). 진행은 `poll` 이 한다.
    pub fn begin(&mut self) {
        if self.state == DevState::Off {
            self.state = DevState::Starting;
            self.stage = Stage::Power;
            self.wake = self.bus.ms();
        }
    }

    /// 막고 끝까지 켠다(시험·부팅 때 한 번에 켜고 싶을 때). 최대 30 초.
    pub fn start(&mut self) -> DevState {
        self.begin();
        let t0 = self.bus.ms();
        while self.state == DevState::Starting {
            if self.bus.ms().wrapping_sub(t0) > 30_000 {
                self.state = DevState::Failed(FAIL_FWRDY);
                break;
            }
            let now = self.bus.ms();
            if (now.wrapping_sub(self.wake) as i32) < 0 {
                self.bus.delay_us(200);
                continue;
            }
            self.init_step();
        }
        self.state
    }

    /// 칩을 멈춘다(DMA 를 끊는다): 송수신 DMA 끄기. 돌려주기 전에 부른다.
    pub fn power_off(&mut self) {
        self.listen = false;
        if self.state == DevState::Off {
            return;
        }
        self.bus.clr8(0x303, 0xF7);
        self.bus.w8(0x100, 0);
        self.state = DevState::Off;
    }

    fn fail(&mut self, code: i32, why: &str) {
        dnote!(self.bus, "RTW.fail stage={:?} code={} why={}", self.stage, code, why);
        let _ = why;
        self.state = DevState::Failed(code);
    }

    fn after_ms(&mut self, ms: u32) {
        self.wake = self.bus.ms().wrapping_add(ms);
    }

    // ------------------------------------------------------------ 켜기 한 걸음
    /// 켜기를 한 조각 진행한다. 기다릴 때는 `wake` 를 정해 두고 돌아온다.
    fn init_step(&mut self) {
        match self.stage {
            Stage::Power => self.st_power(),
            Stage::MacSys => self.st_macsys(),
            Stage::Efuse => self.st_efuse(),
            Stage::Ring => self.st_ring(),
            Stage::FwStart => self.st_fw_start(),
            Stage::FwChunk => self.st_fw_chunk(),
            Stage::FwReady => self.st_fw_ready(),
            Stage::Mac => self.st_mac(),
            Stage::Phy => self.st_phy(),
            Stage::Rfk => self.st_rfk(),
            Stage::Chan => self.st_chan(),
            Stage::Rings => self.st_rings(),
            Stage::Done => {}
        }
    }

    /// 1: 칩 응답 확인, 사전 설정, 전원 켜기 표
    fn st_power(&mut self) {
        let f0 = self.bus.r32(0xF0);
        let (fc, cr0) = (self.bus.r32(0xFC), self.bus.r32(0x100));
        dnote!(self.bus, "RTW.regs1 res={} F0={:08x} FC={:08x} CR={:08x}", if f0 == 0xFFFF_FFFF { "fail" } else { "ok" }, f0, fc, cr0);
        if f0 == 0xFFFF_FFFF {
            self.fail(FAIL_REGS, "mmio_all_FF");
            return;
        }
        if self.is23d() {
            rtw_chan23d::pre_system_cfg(&mut self.bus); // 8051 갈래: RSV_CTRL·LDO/SPS
        } else if !self.is21() {
            self.pre_system_cfg(); // 8822C·8822B: 리눅스처럼 전원 표 앞 (8821C 는 C 처럼 전원 표 뒤)
        }
        let mut fail = None;
        for (i, &(off, cmd, mask, val)) in self.chip.pwr.iter().enumerate() {
            let off = u32::from(off);
            if cmd == 1 {
                let v = (self.bus.r8(off) & !mask) | (val & mask);
                self.bus.w8(off, v);
            } else {
                let mut ok = false;
                for _ in 0..2000 {
                    if self.bus.r8(off) & mask == val & mask {
                        ok = true;
                        break;
                    }
                    self.bus.delay_us(50);
                }
                if !ok {
                    fail = Some(i);
                    break;
                }
            }
        }
        dnote!(self.bus, "RTW.pwr res={} step={:?}", if fail.is_none() { "ok" } else { "fail" }, fail);
        if fail.is_some() {
            self.fail(FAIL_POWER, "pwr_on_table");
            return;
        }
        self.after_ms(10);
        self.stage = Stage::MacSys;
    }

    /// rtw_mac_pre_system_cfg (PCIe): RSV_CTRL=0, HCI_OPT_CTRL |= BIT8
    fn pre_system_cfg(&mut self) {
        self.bus.w8(0x1C, 0);
        self.bus.set32(0x74, 0x100);
    }

    /// 2: MAC 시스템 설정(rtw_mac_init_system_cfg 순서)
    fn st_macsys(&mut self) {
        let (f0, fc, cr0) = (self.bus.r32(0xF0), self.bus.r32(0xFC), self.bus.r32(0x100));
        dnote!(self.bus, "RTW.regs2 F0={:08x} FC={:08x} CR={:08x}", f0, fc, cr0);
        self.cut = ((f0 >> 12) & 0xF) as u8;
        // 펌웨어 머리말 검사
        let fw = self.files.fw;
        if self.is23d() {
            self.macsys_8051();
            return;
        }
        if fw.len() < 64 {
            self.fail(FAIL_FWFILE, self.chip.fw_file);
            return;
        }
        let (dm, im, mut em) = (le32(&fw[0x24..]), le32(&fw[0x30..]), le32(&fw[0x34..]));
        let mu = fw[0x18];
        if mu & 0x10 == 0 {
            em = 0;
        }
        let real = 64 + dm as usize + 8 + im as usize + 8 + if em != 0 { em as usize + 8 } else { 0 };
        let ok = fw[0] == self.chip.fw_sig && fw[1] == 0x88 && real == fw.len();
        dnote!(self.bus, "RTW.fw res={} size={:08x} calc={:08x} ver={:04x} sub={:02x} idx={:02x}", if ok { "ok" } else { "fail" }, fw.len(), real, u16::from(fw[4]) | u16::from(fw[5]) << 8, fw[6], fw[7]);
        if !ok {
            self.fail(FAIL_FWFILE, "bad_header_or_size");
            return;
        }
        if self.is21() {
            self.pre_system_cfg();
        }
        self.bus.set32(0x1080, 0x10000 | 0x100); // WL_PLATFORM_RST | DDMA_EN
        self.bus.set8(0x03, 0xD8); // SYS_FUNC_EN+1 |= sys_func_en (8822C·8821C 같음)
        let v = (self.bus.r8(0x1103) & 0xF0) | 0x0C; // CR_EXT+3
        self.bus.w8(0x1103, v);
        let v = self.bus.r32(0x80);
        if v & 0x10_0000 != 0 {
            // flash 부팅 끄기
            self.bus.w32(0x80, v & !0x10_0000);
            self.bus.clr32(0x40, 0x8_0000);
        }
        self.after_ms(5);
        self.efa = 0;
        self.stage = Stage::Efuse;
    }

    /// 2 (8723D): 8051 펌웨어 머리말 검사 + `__rtw_mac_init_system_cfg_legacy`
    fn macsys_8051(&mut self) {
        let fw = self.files.fw;
        if fw.is_empty() {
            self.fail(FAIL_FWFILE, self.chip.fw_file);
            return;
        }
        let (ok, size_ok) = rtw_chan23d::fw_header_ok(fw);
        let ok = ok && fw[0] == self.chip.fw_sig;
        let h = |i: usize| fw.get(i).copied().unwrap_or(0);
        dnote!(self.bus, "RTW.fw res={} chip=8723D size={:08x} body={:08x} sizefield={} ver={:04x} sub={:02x}.{:02x}", if ok { "ok" } else { "fail" }, fw.len(), fw.len().saturating_sub(rtw_chan23d::FW_HDR), if size_ok { "ok" } else { "differs" }, u16::from(h(4)) | u16::from(h(5)) << 8, h(6), h(7));
        if !ok {
            self.fail(FAIL_FWFILE, "bad_header_or_size");
            return;
        }
        rtw_chan23d::init_system_cfg(&mut self.bus);
        self.after_ms(5);
        self.efa = 0;
        self.stage = Stage::Efuse;
    }

    /// 3: 물리 efuse(512 바이트, 8822B 는 1024)를 읽고(한 걸음 64 바이트) 논리 지도로 푼다
    fn st_efuse(&mut self) {
        if self.efa == 0 {
            self.ef_log = [0xFF; 768];
            if self.is23d() {
                rtw_chan23d::efuse_grant(&mut self.bus); // 8723x: 접근 허용 + ELDR·로더 시계
            } else if self.sipi_gen() {
                self.bus.w8(0xCF, 0x69); // 8821C·8822B: efuse 접근 허용
                self.bus.clr32(0x34, 3 << 8); // 뱅크 0 (WiFi)
                self.bus.clr8(0x37, 0x80); // 2.5V LDO 끄기
            } else {
                self.bus.clr32(0x34, 3 << 8); // 뱅크 0 (WiFi)
                self.bus.clr8(0x29, 1); // 2.5V LDO 끄기
            }
        }
        let mut ctl = self.bus.r32(0x30);
        let psize = self.chip.ef_phy_size as u32;
        let end = (self.efa + 64).min(psize);
        while self.efa < end {
            let a = self.efa;
            ctl &= !(0xFF | (0x3FF << 8));
            ctl |= (a & 0x3FF) << 8;
            self.bus.w32(0x30, ctl & !(1 << 31));
            let mut ok = false;
            for _ in 0..20_000 {
                self.bus.delay_us(1);
                ctl = self.bus.r32(0x30);
                if ctl & (1 << 31) != 0 {
                    ok = true;
                    break;
                }
            }
            if !ok {
                if self.sipi_gen() || self.is23d() {
                    self.bus.w8(0xCF, 0);
                }
                dnote!(self.bus, "RTW.efuse res=fail why=timeout addr={:04x}", a);
                self.fail(FAIL_EFUSE, "timeout");
                return;
            }
            self.ef_phy[a as usize] = ctl as u8;
            self.efa += 1;
        }
        if self.efa < psize {
            return;
        }
        if self.sipi_gen() || self.is23d() {
            self.bus.w8(0xCF, 0); // 접근 허용 끄기
        }
        let ps = self.chip.ef_phy_size;
        let (used, err) = efuse_decode(&self.ef_phy[..ps], &mut self.ef_log, ps - self.chip.ef_protect, self.chip.ef_log_size);
        let ef = &self.ef_log;
        self.xtal = ef[0xB9];
        let ma = self.chip.ef_mac;
        self.mac.copy_from_slice(&ef[ma..ma + 6]);
        let mac = self.mac;
        dnote!(self.bus, "RTW.efuse res={} phyused={:03x} rtlid={:04x} mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} rfe={:02x} board={:02x} xtal={:02x} plan={:02x}", if err { "fail" } else { "ok" }, used, u16::from(self.ef_log[0]) | u16::from(self.ef_log[1]) << 8, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], self.ef_log[0xCA], self.ef_log[0xC1], self.xtal, self.ef_log[0xB8]);
        if err {
            self.fail(FAIL_EFUSE, "decode");
            return;
        }
        if self.is23d() {
            // 8723D 는 블루투스 안테나 설정(0xC3)·보드(0xC1)·AFE(0x04)를 쓴다 (리눅스는 RFE 를 늘 0 으로 본다)
            dnote!(self.bus, "RTW.efuse23d bt={:02x} board={:02x} afe={:02x}", self.ef_log[0xC3], self.ef_log[0xC1], self.ef_log[0x04]);
        }
        self.stage = Stage::Ring;
    }

    /// 4: 신호등(BCN) 큐 링 주소를 칩에 쓰고 읽어 확인 (rtw_pci_reset_buf_desc 의 BCN 줄)
    fn st_ring(&mut self) {
        if self.bus.dma_size() < DMA_NEED {
            self.fail(FAIL_DMA, "dma_small");
            return;
        }
        self.bus.dma_write(DMA_FW_RING, &[0u8; 4096]);
        let pa = self.bus.dma_addr(DMA_FW_RING);
        self.bus.set8(0x303, 0xF7); // RTK_PCI_CTRL+3
        self.bus.w32(0x308, pa); // TXBD_DESA_BCNQ
        self.bus.w32(0x39C, 0xFFFF_FFFF); // TXBD_RWPTR_CLR
        self.bus.set32(0x300, (1 << 20) | (1 << 15)); // rtw_pci_dma_reset - RST_TRXDMA_INTF | RX_TAG_EN
        self.bus.delay_us(1000);
        let rb = self.bus.r32(0x308);
        dnote!(self.bus, "RTW.ring res={} pa={:08x} desa={:08x}", if rb == pa { "ok" } else { "fail" }, pa, rb);
        if rb != pa {
            self.fail(FAIL_RING, "desa_readback");
            return;
        }
        self.stage = Stage::FwStart;
    }

    fn dl_cpu(&mut self, en: bool) {
        if en {
            self.bus.set8(0x1D, 1);
            self.bus.set8(0x03, 4);
        } else {
            self.bus.clr8(0x03, 4);
            self.bus.clr8(0x1D, 1);
        }
    }

    /// 5: 펌웨어 올리기 준비(칩 CPU 멈춤·큐 임시 설정·플랫폼 리셋·MCUFWDL_EN)
    fn st_fw_start(&mut self) {
        if self.is23d() {
            self.fw51_start();
            return;
        }
        let fw = self.files.fw;
        let (dm, im, mut em) = (le32(&fw[0x24..]) + 8, le32(&fw[0x30..]) + 8, le32(&fw[0x34..]));
        em = if fw[0x18] & 0x10 == 0 { 0 } else { em + 8 };
        self.fw_segs = [
            (le32(&fw[0x20..]) & 0x7FFF_FFFF, dm),
            (le32(&fw[0x3C..]) & 0x7FFF_FFFF, im),
            (le32(&fw[0x38..]) & 0x7FFF_FFFF, em),
        ];
        self.dl_cpu(false);
        self.fw_bak = [u32::from(self.bus.r8(0x10D)), u32::from(self.bus.r8(0x100)), u32::from(self.bus.r16(0x230)), self.bus.r32(0x22C) | (1 << 31), u32::from(self.bus.r8(0x550))];
        self.bus.w8(0x10D, 3 << 6);
        self.bus.w8(0x100, 0x05);
        self.bus.w32(0x1330, 1 << 31);
        self.bus.w16(0x230, 0x200);
        self.bus.w32(0x22C, self.fw_bak[3]);
        let bc = self.fw_bak[4] as u8;
        self.bus.w8(0x550, (bc & !0x08) | 0x10);
        self.bus.clr8(0x1082, 1);
        self.bus.clr8(0x09, 0x40);
        self.bus.set8(0x1082, 1);
        self.bus.set8(0x09, 0x40); // 플랫폼 리셋
        let (r80, r1208) = (self.bus.r32(0x80), self.bus.r32(0x1208));
        dnote!(self.bus, "RTW.dl0 res=ok r80={:08x} r1208={:08x}", r80, r1208);
        let v = (self.bus.r16(0x80) & 0x3800) | 1; // MCUFWDL_EN
        self.bus.w16(0x80, v);
        self.fseg = 0;
        self.foff = 0;
        self.fbase = 64;
        self.ffirst = true;
        self.stage = Stage::FwChunk;
    }

    /// 예약 페이지 0 에 chunk 쓰기 (C `dl_rsvd`). 서술자 48 바이트 + 데이터를 패킷 메모리에, BD 둘을 링에 만들어 신호등 큐를 돌린다.
    fn dl_rsvd(&mut self, d: &[u8]) -> bool {
        let n = d.len() as u32;
        let (bc, b101, b422) = (self.bus.r8(0x550), self.bus.r8(0x101), self.bus.r8(0x422));
        self.bus.w16(0x204, 0x8000); // pg_addr(0) | BCN_VALID
        self.bus.w8(0x101, b101 | 1); // ENSWBCN
        self.bus.w8(0x550, (bc & !0x08) | 0x10); // BCN 기능 끄기, TSF 갱신 막기
        self.bus.w8(0x422, b422 & !0x40); // EN_BCNQ_DL 끄기
        let mut w = [0u32; 12];
        let bmc = u32::from(d.get(4).copied().unwrap_or(0) & 1);
        w[0] = n | (48 << 16) | (bmc << 24) | (1 << 26) | (1 << 31);
        w[1] = (16 << 8) | (7 << 16); // QSEL=BEACON, RATE_ID=G
        w[3] = (1 << 8) | (1 << 10); // USE_RATE, DISDATAFB
        w[4] = 4; // 6M
        w[8] = 1 << 15; // EN_HWSEQ
        let buf = &mut self.tx_buf;
        for (i, x) in w.iter().enumerate() {
            buf[4 * i..4 * i + 4].copy_from_slice(&x.to_le_bytes());
        }
        buf[48..48 + d.len()].copy_from_slice(d);
        self.bus.dma_write(DMA_FW_PKT, &self.tx_buf[..48 + d.len()]);
        let pa = self.bus.dma_addr(DMA_FW_PKT);
        let tot = n + 48;
        let mut bd = [0u8; 16];
        bd[0..2].copy_from_slice(&48u16.to_le_bytes());
        bd[2..4].copy_from_slice(&((((tot - 1) / 128 + 1) as u16) | 0x8000).to_le_bytes());
        bd[4..8].copy_from_slice(&pa.to_le_bytes());
        bd[8..10].copy_from_slice(&(n as u16).to_le_bytes());
        bd[10..12].copy_from_slice(&0u16.to_le_bytes());
        bd[12..16].copy_from_slice(&(pa + 48).to_le_bytes());
        self.bus.dma_write(DMA_FW_RING, &bd);
        self.bus.fence();
        self.bus.set8(0x383, 0x10); // BCNQ_FLAG: 신호등 큐 시작
        let mut ok = self.bus.poll32(0x204, 0x8000, 0x8000, 100_000);
        if !ok {
            let (r204, r300, r380, r39c, r420) = (self.bus.r32(0x204), self.bus.r32(0x300), self.bus.r32(0x380), self.bus.r32(0x39C), self.bus.r32(0x420));
            dnote!(self.bus, "RTW.diag r204={:08x} r300={:08x} r380={:08x} r39c={:08x} r420={:08x}", r204, r300, r380, r39c, r420);
            // 재시도 — DMA 인터페이스 리셋 비트를 풀고 포인터를 다시 비운 뒤 한 번 더
            self.bus.clr32(0x300, 1 << 20);
            self.bus.delay_us(100);
            self.bus.w32(0x39C, 0xFFFF_FFFF);
            self.bus.delay_us(100);
            self.bus.w16(0x204, 0x8000);
            self.bus.set8(0x383, 0x10);
            ok = self.bus.poll32(0x204, 0x8000, 0x8000, 100_000);
            dnote!(self.bus, "RTW.retry1 res={}", if ok { "ok" } else { "fail" });
        }
        self.bus.w16(0x204, 0x8000); // 리눅스: rsvd_boundary(아직 0) | BCN_VALID
        self.bus.w8(0x550, bc);
        self.bus.w8(0x422, b422);
        self.bus.w8(0x101, b101);
        ok
    }

    /// 6: 펌웨어 한 덩어리(최대 4096 바이트)를 칩 메모리로 (C `dl_seg` 의 반복 한 번)
    fn st_fw_chunk(&mut self) {
        if self.is23d() {
            self.fw51_chunk();
            return;
        }
        let fw = self.files.fw;
        while self.fseg < 3 && self.fw_segs[self.fseg].1 == 0 {
            self.fseg += 1;
        }
        if self.fseg >= 3 {
            self.fw_finish();
            return;
        }
        let (dst, size) = self.fw_segs[self.fseg];
        if self.foff == 0 && self.ffirst {
            self.bus.set32(0x1208, 1 << 25); // RESET_CHKSUM_STS
        }
        let n = (size - self.foff).min(0x1000);
        let a = self.fbase + self.foff as usize;
        let chunk = &fw[a..a + n as usize];
        if !self.dl_rsvd(chunk) {
            self.fw_fail("rsvd_bcn_valid");
            return;
        }
        if !self.bus.poll32(0x1208, 1 << 31, 0, 100_000) {
            self.fw_fail("ddma_busy1");
            return;
        }
        let mut ctl = (1 << 29) | (1 << 31) | (n & 0x3FFFF);
        if self.foff != 0 || !self.ffirst {
            // 첫 덩어리가 아니면 CHKSUM_CONT
            ctl |= 1 << 24;
        }
        self.bus.w32(0x1200, 0x1878_0000 + 48);
        self.bus.w32(0x1204, dst + self.foff);
        self.bus.w32(0x1208, ctl);
        if !self.bus.poll32(0x1208, 1 << 31, 0, 100_000) {
            self.fw_fail("ddma_done");
            return;
        }
        self.ffirst = false;
        self.foff += n;
        if self.foff < size {
            return;
        }
        // 구역 끝: 검사합 확인과 완료 비트
        let mut fc = self.bus.r8(0x80);
        let bad = self.bus.r32(0x1208) & (1 << 27) != 0;
        if dst < 0x20_0000 {
            fc |= if bad { 0x08 } else { 0x18 };
            if bad {
                fc &= !0x10;
            }
        } else {
            fc |= if bad { 0x20 } else { 0x60 };
            if bad {
                fc &= !0x40;
            }
        }
        self.bus.w8(0x80, fc);
        let (r1208, r80) = (self.bus.r32(0x1208), self.bus.r32(0x80));
        dnote!(self.bus, "RTW.dl res={} seg={} dst={:08x} len={:08x} r1208={:08x} r80={:08x}", if bad { "fail" } else { "ok" }, ["D", "I", "E"][self.fseg], dst, size, r1208, r80);
        if bad {
            self.fw_fail("checksum");
            return;
        }
        self.fbase += size as usize;
        self.fseg += 1;
        self.foff = 0;
        self.ffirst = true;
    }

    fn fw_restore(&mut self) {
        let b = self.fw_bak;
        self.bus.w8(0x10D, b[0] as u8);
        self.bus.w8(0x100, b[1] as u8);
        self.bus.w32(0x1330, 1 << 31);
        self.bus.w16(0x230, b[2] as u16);
        self.bus.w32(0x22C, b[3]);
        self.bus.w8(0x550, b[4] as u8);
    }

    fn fw_fail(&mut self, why: &'static str) {
        self.fw_restore();
        self.bus.clr8(0x80, 1);
        self.bus.set8(0x03, 4);
        self.fw_why = why;
        self.fail(FAIL_FWDL, why);
    }

    /// 모든 구역을 올린 뒤: 레지스터 복원, IMEM/DMEM 완료 표시, 칩 CPU 시작
    fn fw_finish(&mut self) {
        self.fw_restore(); // 레지스터 복원
        self.bus.w32(0x210, 1 << 2);
        let mut fc = self.bus.r16(0x80);
        if fc & 0x50 == 0x50 {
            fc = (fc | 0x4000) & !1;
            self.bus.w16(0x80, fc);
        }
        self.dl_cpu(true);
        self.deadline = self.bus.ms().wrapping_add(1000);
        self.stage = Stage::FwReady;
    }

    /// 7: 펌웨어 준비 확인(최대 1 초)
    fn st_fw_ready(&mut self) {
        if self.is23d() {
            self.fw51_ready();
            return;
        }
        let v = self.bus.r32(0x80);
        let want = 0x8000 | 0x4000 | 0x08 | 0x20 | 0x50;
        if v & 0xCFFF == want {
            let (r80, rfd) = (self.bus.r32(0x80), self.bus.r8(0xFD));
            dnote!(self.bus, "RTW.fwrdy res=ok r80={:08x} rFD={:02x}", r80, rfd);
            self.stage = Stage::Mac;
            return;
        }
        if (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0 {
            dnote!(self.bus, "RTW.fwrdy res=fail r80={:08x}", v);
            self.bus.clr8(0x80, 1);
            self.bus.set8(0x03, 4);
            self.fail(FAIL_FWRDY, "not_ready");
            return;
        }
        self.after_ms(1);
    }

    /// 5 (8723D): `en_download_firmware_legacy(true)` — CPU 껐다 켜고 MCUFWDL_EN 이 읽힐 때까지 (20 ms 씩 최대 10 번, 리눅스처럼 안 돼도 계속)
    fn fw51_start(&mut self) {
        let ok = if self.w51_try == 0 {
            rtw_chan23d::dl_enable(&mut self.bus)
        } else {
            self.bus.set8(0x80, 1);
            self.bus.r8(0x80) & 1 != 0
        };
        if !ok && self.w51_try < 10 {
            self.w51_try += 1;
            self.after_ms(20);
            return;
        }
        let r80 = self.bus.r32(0x80);
        dnote!(self.bus, "RTW.dl0 res={} chip=8723D try={} r80={:08x}", if ok { "ok" } else { "warn" }, self.w51_try, r80);
        rtw_chan23d::dl_begin(&mut self.bus);
        self.w51_page = 0;
        self.w51_try = 0;
        self.stage = Stage::FwChunk;
    }

    /// 6 (8723D): 한 걸음에 한 쪽(4 KiB = 레지스터 쓰기 1024 번)씩, 다 쓰면 FWDL_CHK_RPT 를 50 ms 까지 기다린다
    fn fw51_chunk(&mut self) {
        let body = &self.files.fw[rtw_chan23d::FW_HDR..];
        let pages = body.len().div_ceil(rtw_chan23d::FW_PAGE) as u32;
        if self.w51_page < pages {
            let s = self.w51_page as usize * rtw_chan23d::FW_PAGE;
            let e = (s + rtw_chan23d::FW_PAGE).min(body.len());
            rtw_chan23d::write_page(&mut self.bus, self.w51_page, &body[s..e]);
            self.w51_page += 1;
            if self.w51_page == pages {
                self.deadline = self.bus.ms().wrapping_add(50);
            }
            return;
        }
        if rtw_chan23d::chk_rpt(&mut self.bus) {
            let r80 = self.bus.r32(0x80);
            dnote!(self.bus, "RTW.dl res=ok chip=8723D pages={} len={:08x} r80={:08x}", pages, body.len(), r80);
            rtw_chan23d::dl_finish(&mut self.bus);
            self.deadline = self.bus.ms().wrapping_add(200);
            self.stage = Stage::FwReady;
            return;
        }
        if (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0 {
            let r80 = self.bus.r32(0x80);
            dnote!(self.bus, "RTW.dl res=fail chip=8723D why=chk_rpt r80={:08x}", r80);
            self.bus.clr8(0x80, 1);
            self.fw_why = "chk_rpt";
            self.fail(FAIL_FWDL, "chk_rpt");
            return;
        }
        self.after_ms(1);
    }

    /// 7 (8723D): `download_firmware_validate_legacy` — FW_READY_LEGACY(0xC6) 를 200 ms 까지
    fn fw51_ready(&mut self) {
        if rtw_chan23d::fw_ready(&mut self.bus) {
            let (r80, rfd) = (self.bus.r32(0x80), self.bus.r8(0xFD));
            dnote!(self.bus, "RTW.fwrdy res=ok chip=8723D r80={:08x} rFD={:02x}", r80, rfd);
            self.stage = Stage::Mac;
            return;
        }
        if (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0 {
            let v = self.bus.r32(0x80);
            dnote!(self.bus, "RTW.fwrdy res=fail chip=8723D r80={:08x}", v);
            self.fail(FAIL_FWRDY, "not_ready");
            return;
        }
        self.after_ms(1);
    }

    /// 8: 송수신 큐 설정(trxcfg) + MAC 초기화(macinit)
    fn st_mac(&mut self) {
        let ok = if self.is23d() { rtw_chan23d::trxcfg(&mut self.bus) } else { self.trxcfg() };
        if !ok {
            self.fail(FAIL_TRX, "trxcfg");
            return;
        }
        match self.chip.kind {
            Kind::C8822 => self.macinit(),
            Kind::C8821 | Kind::C8822B => self.macinit_8821c(),
            Kind::C8723D => rtw_chan23d::mac_init(&mut self.bus),
        }
        self.phy_sct = 0;
        self.phy_i = 0;
        self.phy_phase = 0;
        self.phy_wr = 0;
        self.phy_rf = 0;
        self.stage = Stage::Phy;
    }

    /// `rtw_trxcfg`: 값은 칩 표의 큐 계획으로 [`trx_calc`] 가 계산
    pub fn trxcfg(&mut self) -> bool {
        let pl = self.chip.trx;
        let c = trx_calc(&pl);
        self.bus.w16(0x10C, 0xC5A0); // TXDMA_PQ_MAP
        self.bus.w8(0x100, 0);
        self.bus.w8(0x100, 0xFF); // CR: 송수신 엔진 켜기
        self.bus.w32(0x1330, 1 << 31); // H2CQ_CSR
        self.bus.w16(0x230, pl.hq as u16);
        self.bus.w16(0x234, pl.lq as u16);
        self.bus.w16(0x238, pl.nq as u16);
        self.bus.w16(0x23C, pl.exq as u16);
        self.bus.w16(0x240, c.pubq as u16);
        self.bus.set32(0x22C, 1 << 31); // LD_RQPN
        self.bus.w16(0x204, c.bndy as u16);
        self.bus.set8(0x422, 0x10); // rsvd boundary, EN_WR_FREE_TAIL
        self.bus.w16(0x424, c.bndy as u16);
        self.bus.w16(0x206, c.bndy as u16);
        self.bus.w16(0x456, c.bndy as u16);
        self.bus.w32(0x11C, pl.rxff_bytes - 256 - 1); // RXFF_BNDY
        self.bus.set8(0x208, 1); // AUTO_INIT_LLT
        let llt = self.bus.poll32(0x208, 1, 0, 100_000);
        self.bus.w8(0x103, 0);
        let v = (self.bus.r32(0x244) & 0xFFFC_0000) | c.h2c_addr;
        self.bus.w32(0x244, v);
        let v = (self.bus.r32(0x24C) & 0xFFFC_0000) | c.h2c_addr;
        self.bus.w32(0x24C, v);
        let v = (self.bus.r32(0x248) & 0xFFFC_0000) | (c.h2c_addr + c.h2c_size);
        self.bus.w32(0x248, v);
        let v = (self.bus.r8(0x254) & 0xFC) | 1;
        self.bus.w8(0x254, v);
        let v = (self.bus.r8(0x254) & 0xFB) | 4;
        self.bus.w8(0x254, v);
        let v = (self.bus.r8(0x20D) & 0x7F) | 0x80;
        self.bus.w8(0x20D, v);
        let wp = self.bus.r32(0x10D4) & 0x3FFFF;
        let rp = self.bus.r32(0x10D0) & 0x3FFFF;
        let fr = if wp >= rp { c.h2c_size - (wp - rp) } else { rp - wp };
        let ok = llt && fr == c.h2c_size;
        dnote!(self.bus, "RTW.trx res={} llt={} h2c_free={:04x} size={:04x} rsvd={:03x} bndy={:04x} pub={:04x}", if ok { "ok" } else { "fail" }, llt as u8, fr, c.h2c_size, c.rsvd, c.bndy, c.pubq);
        ok
    }

    fn w8c(&mut self, a: u32, v: u8) {
        self.bus.w8(a, v);
        let g = u32::from(self.bus.r8(a));
        self.mm_note(a, u32::from(v), g);
    }
    fn w16c(&mut self, a: u32, v: u16) {
        self.bus.w16(a, v);
        let g = u32::from(self.bus.r16(a));
        self.mm_note(a, u32::from(v), g);
    }
    fn w32c(&mut self, a: u32, v: u32) {
        self.bus.w32(a, v);
        let g = self.bus.r32(a);
        self.mm_note(a, v, g);
    }
    fn mm_note(&mut self, a: u32, e: u32, g: u32) {
        if e != g {
            if self.mm_n == 0 {
                self.mm_first = a;
            }
            self.mm_n += 1;
        }
    }

    /// `rtw_macinit` (rtw8822c_mac_init + rtw_drv_info_cfg + PCIe interface_cfg). 쓴 값이 다르게 읽힌 개수는 `mismatch` 로만 기록
    pub fn macinit(&mut self) {
        self.mm_n = 0;
        self.bus.set8(0x0420, 0x80); // FWHW_TXQ_CTRL
        self.w8c(0x0421, 0x1f);
        self.w16c(0x0428, 0x100a);
        self.w32c(0x0514, 0x100a0e0a);
        self.w16c(0x063c, 0xa0a);
        self.w16c(0x063e, 0xe0e);
        self.w32c(0x0430, 0x1000000);
        self.w32c(0x0434, 0x8070504);
        self.w32c(0x043c, 0x8070504);
        self.w32c(0x0444, 0xfe01f010);
        self.w32c(0x0448, 0x40000000);
        self.w32c(0x044c, 0x3ff010);
        self.w32c(0x0450, 0x40000000);
        self.w32c(0x049c, 0x600f010);
        self.w32c(0x04a0, 0x400003e0);
        self.w32c(0x04a4, 0x600f015);
        self.w32c(0x04a8, 0xe0);
        self.w8c(0x0455, 0x70);
        self.bus.set8(0x045e, 0x4);
        self.w8c(0x04e5, 0xe0);
        self.w8c(0x04e6, 0x9);
        self.w32c(0x04c8, 0x3f3f08ff);
        self.w16c(0x04ce, 0x801);
        self.w8c(0x1448, 0x6);
        self.w8c(0x144a, 0x6);
        self.w8c(0x144c, 0x6);
        self.w8c(0x144e, 0x6);
        self.bus.clr8(0x0426, 0x20);
        self.bus.clr32(0x0440, 0x600000);
        self.w32c(0x0500, 0x2fa226);
        self.w32c(0x0504, 0x5ea328);
        self.w32c(0x0508, 0x5ea42b);
        self.w32c(0x050c, 0xa44f);
        self.w8c(0x0512, 0x1c);
        self.bus.clr8(0x0521, 0x10);
        self.bus.set8(0x0525, 0x7);
        self.bus.clr32(0x0024, 0x300000);
        self.w8c(0x055c, 0x50);
        self.w8c(0x0638, 0x50);
        self.bus.set8(0x0577, 0xb);
        self.bus.clr8(0x05b4, 0x70);
        self.w16c(0x0522, 0x0);
        self.w8c(0x051b, 0x9);
        self.w32c(0x0544, 0x1b0005);
        self.w16c(0x055e, 0x3030);
        self.bus.set8(0x0550, 0x8);
        self.w32c(0x0540, 0x6404);
        self.w8c(0x0558, 0x4);
        self.w8c(0x0551, 0x10);
        self.w8c(0x0559, 0x2);
        self.w8c(0x055d, 0xff);
        self.w32c(0x0620, 0xffffffff);
        self.w32c(0x0624, 0xffffffff);
        self.w8c(0x06de, 0x84);
        self.w8c(0x0640, 0x21);
        self.w8c(0x0639, 0x6a);
        self.w16c(0x0642, 0x40);
        self.w8c(0x0652, 0xc8);
        self.w8c(0x066e, 0x5);
        self.w16c(0x06a0, 0xffff);
        self.w16c(0x06a2, 0xffff);
        self.w16c(0x06a4, 0xffff);
        self.w32c(0x0608, 0xe400220e);
        self.w8c(0x060c, 0x18);
        self.w8c(0x0606, 0x30);
        self.w8c(0x0605, 0x30);
        self.bus.set32(0x1664, 0x200);
        self.w32c(0x07d8, 0xb0810041);
        self.w8c(0x07d4, 0x98);
        let v = (self.bus.r16(0x1612) & 0xF00F) | 0x0550;
        self.bus.w16(0x1612, v);
        self.w16c(0x1610, 0x3f80);
        self.w32c(0x1614, 0xffffffff);
        let v = ((self.bus.r16(0x1610) & !0x70) & !7) | 7;
        self.bus.w16(0x1610, v);
        self.bus.set8(0x0718, 0x40);
        self.w32c(0x0304, 0x33330000);
        // rtw_drv_info_cfg
        self.bus.w8(0x60F, 4);
        let v = (self.bus.r8(0x115) & 0xF0) | 0xF;
        self.bus.w8(0x115, v);
        self.bus.set32(0x608, 0x1000_0000);
        self.bus.clr32(0x7D4, (1 << 8) | (1 << 9));
        // PCIe interface_cfg (8822C 컷 D 이상)
        if self.cut >= 3 {
            self.bus.set32(0x3FC, 1 << 26);
        }
        let (r608, r1610, r1612, r420, r550, r100) = (self.bus.r32(0x608), self.bus.r16(0x1610), self.bus.r16(0x1612), self.bus.r8(0x420), self.bus.r8(0x550), self.bus.r32(0x100));
        dnote!(self.bus, "RTW.mac2 res=ok cut={} mismatch={:02x} first={:04x} r608={:08x} r1610={:04x} r1612={:04x} r420={:02x} r550={:02x} r100={:08x}", self.cut, self.mm_n, self.mm_first, r608, r1610, r1612, r420, r550, r100);
    }

    /// `rtw_macinit_8821c` (rtw8821c_mac_init + rtw_drv_info_cfg). 8822C 와 다른 값: 프로토콜 0x4C8, SIFS 0x514, 수신 필터1 0x6A2, ACK 시간 0x639 등
    /// 8822B 도 이것 (`rtw8822b_mac_init` 와 다른 곳: PRE_TX_CMD 끔이 있고, PRECNT·INIRTS·ACKTO_CCK·TRXPTCL_CTL_H 가 없음)
    pub fn macinit_8821c(&mut self) {
        let b2 = self.chip.kind == Kind::C8822B;
        self.mm_n = 0;
        // 프로토콜
        if b2 {
            self.bus.clr8(0x04BC, 0x40); // SW_AMPDU_BURST_MODE_CTRL: PRE_TX_CMD 끔
        }
        self.w8c(0x0455, 0x70); // AMPDU_MAX_TIME_V1
        self.bus.set8(0x045E, 0x04); // TX_HANG_CTRL: EN_EOF_V1
        if !b2 {
            self.w8c(0x04E5, 0xE4); // PRECNT_CTRL
            self.w8c(0x04E6, 0x09);
        }
        self.w32c(0x04C8, 0x2008_08FF); // PROT_MODE_CTRL
        self.w16c(0x04CE, 0x0801); // BAR_MODE_CTRL+2
        self.w8c(0x1448, 0x06); // FAST_EDCA VO/VI/BE/BK
        self.w8c(0x144A, 0x06);
        self.w8c(0x144C, 0x06);
        self.w8c(0x144E, 0x06);
        if !b2 {
            self.bus.set8(0x0480, 0x20); // INIRTS_RATE_SEL
        }
        // EDCA
        self.bus.clr8(0x05B4, 0x70); // TIMER0_SRC_SEL
        self.w16c(0x0522, 0x0000); // TXPAUSE
        self.w8c(0x051B, 0x09); // SLOT
        self.w8c(0x0512, 0x19); // PIFS
        self.w32c(0x0514, 0x1010_0E0A); // SIFS
        self.w16c(0x0502, 0x0186); // EDCA VO/VI TXOP 한도
        self.w16c(0x0506, 0x03BC);
        self.w32c(0x0544, 0x001B_0005); // RD_NAV_NXT
        self.w16c(0x055E, 0x3030); // RXTSF_OFFSET_CCK
        self.bus.set8(0x0550, 0x08); // BCN_CTRL: EN_BCN_FUNCTION
        self.w32c(0x0540, 0x0000_6404); // TBTT_PROHIBIT
        self.w8c(0x0558, 0x04); // DRVERLYINT
        self.w8c(0x0559, 0x02); // BCNDMATIM
        self.bus.clr8(0x0521, 0x10); // SIFS_BK_EN 해제
        // WMAC
        self.w16c(0x06A0, 0xFFFF); // RXFLTMAP0/1/2
        self.w16c(0x06A2, 0x0FFF);
        self.w16c(0x06A4, 0xFFFF);
        self.w32c(0x0608, 0xE400_220E); // RCR
        self.w8c(0x060C, 0x18); // RX_PKT_LIMIT
        self.w8c(0x0606, 0x30); // TCR+2, TCR+1
        self.w8c(0x0605, 0x30);
        if !b2 {
            self.w8c(0x0639, 0x40); // ACKTO_CCK
            self.bus.set8(0x066C, 0x02); // WMAC_TRXPTCL_CTL_H
        }
        self.bus.set8(0x0718, 0x40); // DIS_CHK_VHTSIGB_CRC
        self.w32c(0x07D8, 0xB081_0041); // WMAC_OPTION_FUNCTION+8
        self.w8c(0x07D4, 0x98); // WMAC_OPTION_FUNCTION+4
        // rtw_drv_info_cfg (칩 공통)
        self.bus.w8(0x60F, 4);
        let v = (self.bus.r8(0x115) & 0xF0) | 0xF;
        self.bus.w8(0x115, v);
        self.bus.set32(0x608, 0x1000_0000);
        self.bus.clr32(0x7D4, (1 << 8) | (1 << 9));
        let (r608, r4c8, r514, r6a2, r550, r100) = (self.bus.r32(0x608), self.bus.r32(0x4C8), self.bus.r32(0x514), self.bus.r16(0x6A2), self.bus.r8(0x550), self.bus.r32(0x100));
        dnote!(self.bus, "RTW.mac2 res=ok chip={} mismatch={:02x} first={:04x} r608={:08x} r4C8={:08x} r514={:08x} r6A2={:04x} r550={:02x} r100={:08x}", if b2 { "8822B" } else { "8821C" }, self.mm_n, self.mm_first, r608, r4c8, r514, r6a2, r550, r100);
    }

    /// 9: PHY 표 올리기(조각조각). 파일 형식: "RTWP" · u32 · 구역 수 `ns`(칩 표 `phy_secs`) · 구역별 개수 · 레코드(주소+종류<<28, 값).
    /// 종류 0 = 32비트 · 1 = 8비트 · 2 = RF · 3 = 기다림 · 4 = 조건 머리 · 5 = 조건 검사 (4·5 는 8822B 표처럼 RFE 마다 다른 줄을 켜기 때 고를 때. 만드는 도구: `rust/tools/wifi_ref/genphy_rtw88.py`)
    fn st_phy(&mut self) {
        let t = self.files.phy;
        if self.phy_phase == 0 {
            if t.len() < 12 || &t[0..4] != b"RTWP" {
                self.fail(FAIL_PHY, self.chip.phy_file);
                return;
            }
            let ns = le32(&t[8..]);
            if ns != self.chip.phy_secs || t.len() < 12 + 4 * ns as usize {
                self.fail(FAIL_PHY, "bad_header");
                return;
            }
            let tot: u32 = (0..ns as usize).map(|i| le32(&t[12 + 4 * i..])).sum();
            if t.len() != 12 + 4 * ns as usize + 8 * tot as usize {
                self.fail(FAIL_PHY, "bad_size");
                return;
            }
            self.phy_off = 12 + 4 * ns as usize;
            match self.chip.kind {
                Kind::C8822 => {
                    // rtw8822c_phy_set_param 앞부분: BB/RF 전원, 낮은 속도 DPD 끄기, 고주파 준비
                    self.bus.set8(0x02, 3);
                    self.bus.set8(0x1F, 7);
                    self.bus.set32(0xEC, 0x0700_0000);
                    let v = (self.bus.r32(0xA70) & !0x3FF) | 0x3FF;
                    self.bus.w32(0xA70, v);
                    self.hf_init(true);
                }
                Kind::C8821 => {
                    // rtw8821c_phy_set_param 앞부분: FEN_PCIEA, BB 리셋 토글, RF 켜기, RX_PSEL_RST 해제
                    let mut v = self.bus.r8(0x02) | 0x40;
                    self.bus.w8(0x02, v);
                    v |= 3;
                    self.bus.w8(0x02, v);
                    v &= !3;
                    self.bus.w8(0x02, v);
                    v |= 3;
                    self.bus.w8(0x02, v);
                    self.bus.w8(0x1F, 7);
                    self.bus.delay_us(10);
                    self.bus.w8(0xEF, 7);
                    self.bus.delay_us(10);
                    self.bus.clr32(0x808, (1 << 28) | (1 << 29));
                }
                Kind::C8822B => rtw_chan2b::phy_pre(&mut self.bus),
                Kind::C8723D => rtw_chan23d::phy_pre(&mut self.bus),
            }
            self.phy_phase = 1;
            return;
        }
        if self.phy_phase == 2 && self.is23d() {
            // rtw8723d_phy_set_param 뒷부분 + LCK 시작 (끝은 시계로 10 ms 마다, 최대 1 초 — 리눅스처럼 못 끝나도 계속)
            rtw_chan23d::phy_post(&mut self.bus, self.xtal, self.ef_log[0x04]);
            let (lc, ctx) = rtw_chan23d::lck_start(&mut self.bus);
            self.w51_lc = lc;
            self.w51_ctx = ctx;
            self.deadline = self.bus.ms().wrapping_add(1000);
            self.phy_phase = 4;
            return;
        }
        if self.phy_phase == 4 {
            let done = rtw_chan23d::lck_done(&mut self.bus);
            let late = (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0;
            if !done && !late {
                self.after_ms(10);
                return;
            }
            rtw_chan23d::lck_end(&mut self.bus, self.w51_lc, self.w51_ctx);
            let (r2c, r800, rc50, r948) = (self.bus.r32(0x2C), self.bus.r32(0x800), self.bus.r32(0xC50), self.bus.r32(0x948));
            dnote!(self.bus, "RTW.phy res=ok chip=8723D wr={:05x} rf={:05x} xtal={:02x} lck={} lc={:05x} r2c={:08x} r800={:08x} rc50={:08x} r948={:08x}", self.phy_wr, self.phy_rf, self.xtal, if done { "ok" } else { "timeout" }, self.w51_lc, r2c, r800, rc50, r948);
            self.phy_phase = 3;
            self.stage = Stage::Rfk;
            return;
        }
        if self.phy_phase == 2 && self.is21() {
            // rtw8821c_phy_set_param 뒷부분: 수정 발진기 용량, CCK 설정, RX_PSEL 복구
            let cap = u32::from(self.xtal & 0x3F);
            let v = (self.bus.r32(0x24) & !0x7E00_0000) | (cap << 25);
            self.bus.w32(0x24, v);
            let v = (self.bus.r32(0x28) & !0x7E) | (cap << 1);
            self.bus.w32(0x28, v);
            self.bus.clr32(0xA2C, (1 << 18) | (1 << 22));
            self.bus.set32(0x808, (1 << 28) | (1 << 29));
            // 채널 설정이 쓰는 CCK 송신 필터 기본값 (리눅스 phy_set_param 끝에서 읽는 값)
            self.ch_param = [self.bus.r32(0xA24), self.bus.r32(0xA28), self.bus.r32(0xAAC)];
            let (r808, r24, r28, ra2c) = (self.bus.r32(0x808), self.bus.r32(0x24), self.bus.r32(0x28), self.bus.r32(0xA2C));
            dnote!(self.bus, "RTW.phy res=ok chip=8821C wr={:05x} rf={:05x} xtal={:02x} r808={:08x} r24={:08x} r28={:08x} ra2c={:08x}", self.phy_wr, self.phy_rf, self.xtal, r808, r24, r28, ra2c);
            self.phy_phase = 3;
            self.stage = Stage::Rfk;
            return;
        }
        if self.phy_phase == 2 && self.chip.kind == Kind::C8822B {
            let p = self.chan2b();
            rtw_chan2b::phy_post(&mut self.bus, self.xtal, &p);
            let (r808, r80c, r24, rcb0) = (self.bus.r32(0x808), self.bus.r32(0x80C), self.bus.r32(0x24), self.bus.r32(0xCB0));
            dnote!(self.bus, "RTW.phy res=ok chip=8822B wr={:05x} rf={:05x} xtal={:02x} cut={:x} rfe={:02x} r808={:08x} r80c={:08x} r24={:08x} rcb0={:08x}", self.phy_wr, self.phy_rf, self.xtal, self.cut, self.ef_log[0xCA], r808, r80c, r24, rcb0);
            self.phy_phase = 3;
            self.stage = Stage::Rfk;
            return;
        }
        if self.phy_phase == 2 {
            let cap = u32::from(self.xtal & 0x7F);
            let v = cap | (cap << 7);
            let x = (self.bus.r32(0x1040) & !0xFF_FC00) | ((v << 10) & 0xFF_FC00);
            self.bus.w32(0x1040, x);
            self.hf_init(false);
            let (r1040, r1c3c, r180c, r1d90) = (self.bus.r32(0x1040), self.bus.r32(0x1C3C), self.bus.r32(0x180C), self.bus.r32(0x1D90));
            dnote!(self.bus, "RTW.phy res=ok wr={:05x} rf={:05x} xtal={:02x} r1040={:08x} r1c3c={:08x} r180c={:08x} r1d90={:08x}", self.phy_wr, self.phy_rf, self.xtal, r1040, r1c3c, r180c, r1d90);
            self.phy_phase = 3;
            self.stage = Stage::Rfk;
            return;
        }
        // 재생: 한 걸음에 최대 400 레코드
        let mut budget = 400;
        let kind = self.chip.kind;
        while self.phy_sct < self.chip.phy_secs {
            let cnt = le32(&t[12 + 4 * self.phy_sct as usize..]);
            if self.phy_i == 0 {
                // 구역마다 조건 상태 처음부터 (리눅스는 표마다 따로 푼다)
                self.cond_on = true;
                self.cond_hit = false;
            }
            if self.phy_i == 0 && self.phy_sct == 3 && kind == Kind::C8822 {
                // rtw_load_rfk_table 앞 준비
                self.bus.set32(0x1E24, 1 << 17);
                self.bus.set32(0x1CD0, (1 << 28) | (1 << 29) | (1 << 30));
                self.bus.clr32(0x1CD0, 1 << 31);
            }
            while self.phy_i < cnt {
                if budget == 0 {
                    return;
                }
                budget -= 1;
                let a = le32(&t[self.phy_off..]);
                let d = le32(&t[self.phy_off + 4..]);
                self.phy_off += 8;
                self.phy_i += 1;
                let k = a >> 28;
                if k == 4 {
                    // 조건 머리 (리눅스 rtw_parse_tbl_phy_cond: 3 = ENDIF, 2 = ELSE, 그 밖 = IF·ELIF 조건)
                    match (d >> 28) & 3 {
                        3 => {
                            self.cond_on = true;
                            self.cond_hit = false;
                        }
                        2 => self.cond_on = !self.cond_hit,
                        _ => self.cond_pos = d,
                    }
                    continue;
                }
                if k == 5 {
                    // 조건 검사: 앞에서 맞은 갈래가 없을 때만 이 칩 값과 대조
                    if self.cond_hit {
                        self.cond_on = false;
                    } else {
                        self.cond_on = self.cond_ok(self.cond_pos);
                        self.cond_hit = self.cond_on;
                    }
                    continue;
                }
                if !self.cond_on {
                    continue;
                }
                match k {
                    0 => {
                        self.bus.w32(a & 0xFFFF, d);
                        self.phy_wr += 1;
                    }
                    1 => {
                        self.bus.w8(a & 0xFFFF, d as u8);
                        self.phy_wr += 1;
                    }
                    2 if kind != Kind::C8822 => {
                        // 8821C·8822B: 모든 주소를 SIPI 로 (8821C 는 경로 A 만, 8822B 는 구역 3 = A · 4 = B)
                        let ad = a & 0xFF;
                        let sipi = if kind == Kind::C8723D {
                            0x840 // 8723D: rf_sipi_addr 경로 A
                        } else if self.phy_sct == 4 {
                            0xE90
                        } else {
                            0xC90
                        };
                        self.bus.w32(sipi, ((ad << 20) | (d & 0xF_FFFF)) & 0x0FFF_FFFF);
                        self.bus.delay_us(13);
                        self.phy_rf += 1;
                    }
                    2 => {
                        let ad = a & 0xFF;
                        let path1 = self.phy_sct == 4; // 8822C: 구역 4 = RF-B, 5 = RF-A
                        if ad != 0 {
                            let p = (if path1 { 0x4C00 } else { 0x3C00 }) + (ad << 2);
                            let v = (self.bus.r32(p) & !0xF_FFFF) | (d & 0xF_FFFF);
                            self.bus.w32(p, v);
                            self.bus.delay_us(1);
                        } else {
                            self.bus.w32(if path1 { 0x4108 } else { 0x1808 }, d & 0x0FFF_FFFF);
                            self.bus.delay_us(13);
                        }
                        self.phy_rf += 1;
                    }
                    _ => {
                        // 기다림(마이크로초). 1 ms 이상이면 시계로 재고 돌아간다
                        if d >= 1000 {
                            self.after_ms(d / 1000);
                            return;
                        }
                        self.bus.delay_us(d);
                    }
                }
            }
            self.phy_sct += 1;
            self.phy_i = 0;
        }
        self.phy_phase = 2;
    }

    /// 조건 줄이 이 칩에 맞는지 (리눅스 check_positive: 컷·패키지·접속 방식은 적혀 있을 때만, RFE 는 늘 같아야)
    fn cond_ok(&self, c: u32) -> bool {
        let cut = if self.cut != 0 { u32::from(self.cut) } else { 15 };
        // 패키지 0 → 15, PCIe = 1. 8723D 는 리눅스 __rtw8723x_read_efuse 가 rfe_option 을 늘 0 으로 둔다
        let rfe = if self.is23d() { 0 } else { u32::from(self.ef_log[0xCA]) };
        let (pkg, intf) = (15, 1);
        let (cc, cp, ci) = ((c >> 24) & 15, (c >> 12) & 15, (c >> 8) & 15);
        !(cc != 0 && cc != cut || cp != 0 && cp != pkg || ci != 0 && ci != intf) && c & 0xFF == rfe
    }

    /// 8822C 전용: PHY 표 앞뒤의 고주파 준비
    fn hf_init(&mut self, pre: bool) {
        self.bus.set32(0x180C, 3);
        self.bus.set32(0x180C, 0x1000_0000);
        self.bus.set32(0x410C, 3);
        self.bus.set32(0x410C, 0x1000_0000);
        if pre {
            self.bus.clr32(0x1C3C, 3);
        } else {
            self.bus.set32(0x1C3C, 3);
        }
    }

    /// 10: 안테나 경로 설정 + RF 초기화(DAC 보정 등, 수십~백여 ms 막는다)
    fn st_rfk(&mut self) {
        if self.sipi_gen() || self.is23d() {
            // 8723D: IQK(rtw8723d_phy_calibration)는 리눅스도 접속할 때 하는 선택 보정이라 아직 안 함
            // 8821C: C 와 같이 안테나 설정·RF 보정 없이 채널로 (1x1). 8822B: 안테나는 PHY 뒤에 했고, IQK(펌웨어 명령)는 아직 안 함
            self.chan_i = 0;
            self.stage = Stage::Chan;
            return;
        }
        let _ = rtw_chan::trx_mode(&mut self.bus);
        let path_num = if (self.bus.r32(0xF0) >> 27) & 1 != 0 { 2 } else { 1 };
        let ef: &[u8; 512] = self.ef_phy.first_chunk().unwrap_or(&[0xFF; 512]);
        let ok = rtw_rfk::rf_init(&mut self.bus, ef, path_num, &mut self.rfk);
        if !ok && self.rfk_strict {
            self.fail(FAIL_RFK, "rf_init");
            return;
        }
        self.chan_i = 0;
        self.stage = Stage::Chan;
    }

    /// 11: 채널 6 → 36 → 6 설정(RF 0x18 읽기로 확인)
    fn st_chan(&mut self) {
        const CHS: [u8; 3] = [6, 36, 6];
        // 8723D 는 2.4 GHz 만이라 6 번 한 번
        let chs: &[u8] = if self.is23d() { &CHS[..1] } else { &CHS };
        let ch = chs[usize::from(self.chan_i)];
        if self.is23d() {
            rtw_chan23d::set_channel(&mut self.bus, ch);
            let (a, b, r954, ra24) = (rtw_chan23d::rf_read(&mut self.bus, 0, 0x18, 0xfffff), rtw_chan23d::rf_read(&mut self.bus, 1, 0x18, 0xfffff), self.bus.r32(0x954), self.bus.r32(0xA24));
            dnote!(self.bus, "RTW.chan res=ok chip=8723D ch={:02x} rf18A={:05x} rf18B={:05x} r954={:08x} ra24={:08x}", ch, a, b, r954, ra24);
        } else if self.is21() {
            let p = self.chan21();
            rtw_chan21::set_channel(&mut self.bus, ch, &p);
            let (a, r808, rcb8, rc1c) = (rtw_chan21::rf_read(&mut self.bus, 0x18, 0xfffff), self.bus.r32(0x808), self.bus.r32(0xCB8), self.bus.r32(0xC1C));
            dnote!(self.bus, "RTW.chan res=ok chip=8821C ch={:02x} rf18A={:05x} r808={:08x} rcb8={:08x} rc1c={:08x}", ch, a, r808, rcb8, rc1c);
        } else if self.chip.kind == Kind::C8822B {
            let p = self.chan2b();
            rtw_chan2b::set_channel(&mut self.bus, ch, &p);
            let (a, b, r82c, rcb0) = (rtw_chan2b::rf_read(&mut self.bus, 0, 0x18, 0xfffff), rtw_chan2b::rf_read(&mut self.bus, 1, 0x18, 0xfffff), self.bus.r32(0x82C), self.bus.r32(0xCB0));
            dnote!(self.bus, "RTW.chan res=ok chip=8822B ch={:02x} rf18A={:05x} rf18B={:05x} r82c={:08x} rcb0={:08x}", ch, a, b, r82c, rcb0);
        } else {
            rtw_chan::set_channel(&mut self.bus, ch);
            let (a, b) = (self.bus.rf_read(0, 0x18, 0xfffff), self.bus.rf_read(1, 0x18, 0xfffff));
            dnote!(self.bus, "RTW.chan res=ok ch={:02x} rf18A={:05x} rf18B={:05x}", ch, a, b);
        }
        self.chan_i += 1;
        if usize::from(self.chan_i) >= chs.len() {
            self.cur_ch = 6;
            self.stage = Stage::Rings;
        }
    }

    /// 12: 수신·송신 링 설정, MAC 주소, 공존 → 켜짐
    fn st_rings(&mut self) {
        // 수신 BD 링(칸마다 {크기 u16, 0 u16, 주소 u32}) + 버퍼 머리 지우기
        for i in 0..RXN as usize {
            let pa = self.bus.dma_addr(DMA_RXBUF + i * RXBUF);
            let mut e = [0u8; 8];
            e[0..2].copy_from_slice(&(RXBUF as u16).to_le_bytes());
            e[4..8].copy_from_slice(&pa.to_le_bytes());
            self.bus.dma_write(DMA_RXBD + i * 8, &e);
            self.bus.dma_write(DMA_RXBUF + i * RXBUF, &[0u8; 16]);
        }
        self.bus.dma_write(DMA_TXBD0, &[0u8; 512]);
        let (bd, tx0, tx1) = (self.bus.dma_addr(DMA_RXBD), self.bus.dma_addr(DMA_TXBD0), self.bus.dma_addr(DMA_TXBD1));
        self.bus.set8(0x303, 0xF7);
        self.bus.w32(0x338, bd);
        self.bus.w16(0x382, (RXN & 0xFFF) as u16);
        self.bus.w32(0x310, tx0);
        self.bus.w16(0x380, (TXN & 0xFFF) as u16); // MGMT 큐 링
        self.bus.w32(0x328, tx1);
        self.bus.w16(0x388, (TXN & 0xFFF) as u16); // BE 큐 링 (데이터)
        self.bus.w32(0x39C, 0xFFFF_FFFF);
        self.bus.set32(0x300, (1 << 20) | (1 << 15));
        self.bus.w16(0x3B4, 0);
        self.rp = 0;
        self.txwp = [0; 2];
        let m = self.mac;
        self.bus.w32(0x610, u32::from(m[0]) | u32::from(m[1]) << 8 | u32::from(m[2]) << 16 | u32::from(m[3]) << 24); // 내 MAC (REG_MACID)
        self.bus.w16(0x614, u16::from(m[4]) | u16::from(m[5]) << 8);
        let (r338, r382, r3b4, r608) = (self.bus.r32(0x338), self.bus.r16(0x382), self.bus.r32(0x3B4), self.bus.r32(0x608));
        dnote!(self.bus, "RTW.rxring res=ok bd={:08x} r338={:08x} r382={:04x} r3b4={:08x} r608={:08x}", bd, r338, r382, r3b4, r608);
        match self.chip.kind {
            Kind::C8822 => rtw_chan::coex_fix(&mut self.bus),
            Kind::C8821 => rtw_chan21::coex(&mut self.bus, self.ef_log[0xCA] & 0x1F),
            Kind::C8822B => rtw_chan2b::coex(&mut self.bus, self.ef_log[0xCA]),
            Kind::C8723D => {
                rtw_chan23d::coex(&mut self.bus, self.ef_log[0xC3]);
                let _ = rtw_chan23d::txpwr(&mut self.bus, &self.ef_log, self.cur_ch);
            }
        }
        self.stage = Stage::Done;
        self.state = DevState::Ready;
        dnote!(self.bus, "RTW.chip res=ok mode=live note=chip_stays_on");
    }

    // ------------------------------------------------------------ 수신
    /// 링에 쌓인 수신 프레임을 모두 읽고 비운다 (C `rx_drain`)
    fn rx_drain(&mut self, now: u32) {
        let v = self.bus.r32(0x3B4);
        let hw = (v >> 16) & 0xFFF;
        let cnt = (hw + RXN - self.rp) % RXN;
        for _ in 0..cnt {
            let base = DMA_RXBUF + self.rp as usize * RXBUF;
            let mut hdr = [0u8; 16];
            self.bus.dma_read(base, &mut hdr);
            let (w0, w2, w3) = (le32(&hdr[0..]), le32(&hdr[8..]), le32(&hdr[12..]));
            let plen = (w0 & 0x3FFF) as usize;
            let drv = (((w0 >> 16) & 15) * 8) as usize;
            let sh = ((w0 >> 24) & 3) as usize;
            let off = 24 + drv + sh;
            self.rx_frames += 1;
            if (w2 >> 28) & 1 != 0 {
                self.rx_c2h += 1; // 펌웨어 보고(C2H): 쓰지 않는다
            } else if (w0 & 0xC000) != 0 || plen < 28 || off + plen > RXBUF || off + plen > SCR {
                self.rx_bad += 1;
            } else {
                self.bus.dma_read(base, &mut self.scr[..off + plen]);
                self.rx_frame(now, w3, off, plen, drv);
            }
            // 칸을 다시 장치에 준다
            let pa = self.bus.dma_addr(base);
            let mut e = [0u8; 8];
            e[0..2].copy_from_slice(&(RXBUF as u16).to_le_bytes());
            e[4..8].copy_from_slice(&pa.to_le_bytes());
            self.bus.dma_write(DMA_RXBD + self.rp as usize * 8, &e);
            self.bus.dma_write(base, &[0u8; 4]);
            self.bus.dma_write(base + 8, &[0u8; 4]);
            self.rp += 1;
            if self.rp >= RXN {
                self.rp = 0;
            }
        }
        self.bus.w16(0x3B4, self.rp as u16);
    }

    /// 한 프레임 처리: `self.scr[off..off+plen]` 이 802.11 프레임(끝 4 바이트는 FCS)
    fn rx_frame(&mut self, now: u32, w3: u32, off: usize, plen: usize, drv: usize) {
        let flen = plen - 4;
        let f0 = self.scr[off];
        let ty = (f0 >> 2) & 3;
        let st = (f0 >> 4) & 15;
        let rate = w3 & 0x7F;
        let mac = self.mac;
        if ty == 0 && (st == 8 || st == 5) && plen >= 40 {
            // 비콘·프로브 응답: 공유기 목록
            let f = &self.scr[off..off + flen];
            if st == 8 && self.linked && f[16..22] == self.tgt.bssid {
                self.last_bcn = now;
            }
            // CCK 프레임은 PHY 상태의 PWDB(바이트 1)에서 dBm = PWDB - 110
            let mut rssi = -70;
            if self.is23d() {
                // 8723D: 쪽 0(CCK) 은 PWDB - 97, 쪽 1(OFDM) 은 PWDB_A - 110
                if drv >= 8
                    && let Some(r) = rtw_chan23d::rssi(self.scr[24], self.scr[25])
                {
                    rssi = r;
                }
            // 8821C·8822B 는 OFDM(PHY 상태 쪽 1)도 같은 자리 (query_phy_status_page0/1 의 PWDB_A)
            } else if drv >= 8 && (rate <= 3 || (self.sipi_gen() && self.scr[24] & 0xF == 1)) {
                let pwd = i32::from(self.scr[25]);
                if pwd > 0 && pwd < 100 {
                    rssi = pwd - 110;
                }
            }
            let freq = dot11::chan_freq(u32::from(self.cur_ch));
            if let Some(mut ap) = dot11::parse_beacon(f, freq, rssi) {
                if ap.chan == 0 {
                    ap.chan = u32::from(self.cur_ch);
                }
                if ap.chan < 14 {
                    self.aps.add(&ap);
                }
            }
            return;
        }
        if !self.listen || (ty == 0 && st == 4) {
            return;
        }
        let a1 = &self.scr[off + 4..off + 10];
        let ok_dest = if a1[0] & 1 != 0 { self.bcq } else { a1 == mac };
        if !ok_dest {
            return;
        }
        if ty == 0 {
            // 인증·결합 응답·해제 (이 공유기가 보낸 것만)
            if flen < 26 || self.scr[off + 10..off + 16] != self.tgt.bssid {
                return;
            }
            let d = &self.scr[off..off + flen];
            match f0 {
                0xB0 if flen >= 30 => self.auth_status = Some(u16::from(d[28]) | u16::from(d[29]) << 8),
                0x10 if flen >= 30 => self.assoc_status = Some((u16::from(d[26]) | u16::from(d[27]) << 8, (u16::from(d[28]) | u16::from(d[29]) << 8) & 0x3FFF)),
                0xC0 | 0xA0 => {
                    self.deauthed = true;
                    if self.linked {
                        self.lost = true;
                    }
                }
                _ => {}
            }
        } else if ty == 2 {
            self.rx_data(off, flen);
        }
    }

    /// 받은 데이터 프레임 → (복호) → 이더넷 프레임으로 줄에 넣는다 (C `rxdata` + `nic_rx`)
    fn rx_data(&mut self, off: usize, flen: usize) {
        let f = &self.scr[off..off + flen];
        let hl = 24 + if f[0] & 0x80 != 0 { 2 } else { 0 };
        if flen < hl + 8 || f[1] & 3 != 2 || (f[0] >> 4) & 4 != 0 || f[10..16] != self.tgt.bssid {
            return; // 짧음·FromDS 아님·데이터 없음(널)·다른 BSSID
        }
        let body = &f[hl..];
        let protected = f[1] & 0x40 != 0;
        let mc = f[4] & 1 != 0;
        let plen = if protected {
            if mc {
                if self.grp_tkip {
                    match wpa::tkip_decrypt(&self.gtk_raw, &f[..hl], body, &mut self.plain) {
                        Ok(n) => n,
                        Err(_) => return,
                    }
                } else {
                    let Some(k) = self.gtk.as_ref() else { return };
                    match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                        Some((n, pn)) => {
                            // 복호(MIC)가 맞은 뒤에만 PN 되풀이를 검사한다
                            if !self.rx_pn.accept_gtk(body[3] >> 6, wpa::rx_tid(f), pn) {
                                return;
                            }
                            n
                        }
                        None => return,
                    }
                }
            } else {
                let Some(k) = self.tk.as_ref() else { return };
                match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                    Some((n, pn)) => {
                        if !self.rx_pn.accept_ptk(wpa::rx_tid(f), pn) {
                            return;
                        }
                        n
                    }
                    None => return,
                }
            }
        } else {
            // 암호화 안 된 데이터는 키 설치 전(EAPOL)에만 받는다
            if body.len() > self.plain.len() {
                return;
            }
            self.plain[..body.len()].copy_from_slice(body);
            body.len()
        };
        let pl = &self.plain[..plen];
        if plen < 8 || pl[0] != 0xAA || pl[1] != 0xAA || pl[2] != 3 {
            return;
        }
        let et = [pl[6], pl[7]];
        let eapol = et == [0x88, 0x8E];
        if !(et == [0x08, 0x00] || et == [0x08, 0x06] || eapol) {
            return; // IPv4·ARP·EAPOL 만
        }
        if !protected && self.tk.is_some() && !eapol {
            return;
        }
        if f[16..22] == self.mac {
            return; // 내가 보낸 방송이 공유기에서 되돌아온 것
        }
        let n = plen - 8 + 14;
        let next = (self.rxq_head + 1) % RXQ;
        if next == self.rxq_tail || n > RXQ_BYTES {
            return; // 줄이 가득
        }
        let slot = &mut self.rxq[self.rxq_head];
        slot[0..6].copy_from_slice(&f[4..10]); // DA = A1
        slot[6..12].copy_from_slice(&f[16..22]); // SA = A3
        slot[12..14].copy_from_slice(&et);
        slot[14..n].copy_from_slice(&pl[8..]);
        self.rxq_len[self.rxq_head] = n as u16;
        self.rxq_head = next;
    }

    // ------------------------------------------------------------ 송신
    /// 큐 `q`(0 = MGMT, 1 = BE 데이터)에 프레임 한 개를 올린다. 줄이 가득이면 `false`. (C `tx_q` — 칩이 가져가길 기다리지 않는다)
    fn tx_q(&mut self, q: usize, fr: &[u8], rate: u32) -> bool {
        let len = fr.len();
        let dsz = self.txd(); // 송신 서술자 크기 (8723D 40, 나머지 48 — 낱말 0~9 만 쓰므로 내용은 같다)
        if !(24..=TXSLOT - 48).contains(&len) {
            return false;
        }
        let wp = self.txwp[q];
        let hw = (self.bus.r32(TXBD_IDX[q]) >> 16) & 0xFFF;
        if (wp + TXN - hw % TXN) % TXN >= TXN - 1 {
            return false; // 줄이 가득
        }
        let bmc = u32::from(fr[4] & 1);
        let mut d = [0u32; 12];
        d[0] = len as u32 | ((dsz as u32) << 16) | (bmc << 24) | (1 << 26) | if q == 0 { 1 << 31 } else { 0 }; // 크기, 오프셋, bmc, ls, (MGMT) dis_qselseq
        d[1] = (if q == 0 { 18u32 } else { 0 }) << 8 | (8 << 16); // macid 0, qsel(MGMT=18 / TID0), rate_id
        d[3] = (1 << 8) | (1 << 10); // use_rate, dis_rate_fallback
        d[4] = rate & 0x7F;
        d[8] = if q == 0 { 1 << 15 } else { 0 }; // MGMT: en_hwseq
        if q == 1 {
            // 데이터는 SW_SEQ(W9 23:12) = 헤더 순번 (0 으로 두면 칩이 모두 순번 0 으로 보내 AP 가 재전송을 중복으로 버린다)
            d[9] = ((u32::from(fr[22]) | u32::from(fr[23]) << 8) >> 4 & 0xFFF) << 12;
        }
        let buf = &mut self.tx_buf;
        for (i, x) in d.iter().take(dsz / 4).enumerate() {
            buf[4 * i..4 * i + 4].copy_from_slice(&x.to_le_bytes());
        }
        buf[dsz..dsz + len].copy_from_slice(fr);
        let (pk, bdo) = if q == 0 { (DMA_TXPK0, DMA_TXBD0) } else { (DMA_TXPK1, DMA_TXBD1) };
        let slot = pk + wp as usize * TXSLOT;
        self.bus.dma_write(slot, &self.tx_buf[..dsz + len]);
        let pa = self.bus.dma_addr(slot);
        let tot = (dsz + len) as u32;
        let mut e = [0u8; 16];
        e[0..2].copy_from_slice(&(dsz as u16).to_le_bytes());
        e[2..4].copy_from_slice(&(((tot - 1) / 128 + 1) as u16).to_le_bytes());
        e[4..8].copy_from_slice(&pa.to_le_bytes());
        e[8..10].copy_from_slice(&(len as u16).to_le_bytes());
        e[12..16].copy_from_slice(&(pa + dsz as u32).to_le_bytes());
        self.bus.dma_write(bdo + wp as usize * 16, &e);
        self.bus.fence();
        let nwp = (wp + 1) % TXN;
        self.txwp[q] = nwp;
        self.bus.w16(TXBD_IDX[q], nwp as u16);
        true
    }

    /// 데이터 프레임(이더넷 → 802.11, 짝 키가 있으면 CCMP) 보내기
    fn tx_data(&mut self, eth: &[u8]) -> bool {
        let mut fr = [0u8; 1800];
        let n = dot11::eth_to_data(eth, &self.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let sq = ((self.seq & 0xFFF) << 4).to_le_bytes();
        self.seq = self.seq.wrapping_add(1);
        fr[22] = sq[0];
        fr[23] = sq[1];
        let mut out = [0u8; 1800];
        let total;
        if let Some(k) = self.tk.as_ref() {
            fr[1] |= 0x40;
            let mut pn = self.txpn;
            for b in pn.iter_mut() {
                *b = b.wrapping_add(1);
                if *b != 0 {
                    break;
                }
            }
            if 24 + 16 + (n - 24) > out.len() {
                return false;
            }
            out[..24].copy_from_slice(&fr[..24]);
            let m = wpa::ccmp_encrypt(k, &fr[..24], &pn, 0, &fr[24..n], &mut out[24..]);
            self.txpn = pn;
            total = 24 + m;
        } else {
            out[..n].copy_from_slice(&fr[..n]);
            total = n;
        }
        self.tx_q(1, &out[..total], 4) // OFDM 6M (모든 공유기가 지원하는 기본 속도)
    }

    // ------------------------------------------------------------ 스캔
    /// 스캔 한 걸음(시계로 기다린다): 채널을 맞추고 probe request 를 두 번 보내며 110 ms 씩 듣는다
    fn scan_poll(&mut self, now: u32) {
        if !self.scan_active || (now.wrapping_sub(self.scan_wake) as i32) < 0 {
            return;
        }
        match self.scan_phase {
            0 => {
                let c = self.scan_ch;
                self.set_chan(c);
                self.probe();
                self.scan_phase = 1;
                self.scan_wake = now.wrapping_add(SCAN_DWELL_MS);
            }
            1 => {
                self.probe();
                self.scan_phase = 2;
                self.scan_wake = now.wrapping_add(SCAN_DWELL_MS);
            }
            _ => {
                self.scan_phase = 0;
                self.scan_ch += 1;
                if self.scan_ch > 13 {
                    self.scan_ch = 1;
                    self.scan_pass += 1;
                    if self.scan_pass >= SCAN_PASSES {
                        self.scan_active = false;
                        self.set_chan(6);
                        dnote!(self.bus, "RTW.scan res=ok aps={}", self.aps.len());
                        // 시험판: 무엇이 보였는지 (공유기가 "없다"고 나올 때 기록으로 가림 — ATH.ap 와 같은 줄)
                    }
                }
            }
        }
    }

    fn set_chan(&mut self, ch: u8) {
        match self.chip.kind {
            Kind::C8822 => {
                rtw_chan::set_channel(&mut self.bus, ch);
                let _ = rtw_chan::txpwr_2g(&mut self.bus, &self.ef_log, ch);
            }
            Kind::C8821 => {
                let p = self.chan21();
                rtw_chan21::set_channel(&mut self.bus, ch, &p);
                let _ = rtw_chan21::txpwr(&mut self.bus, &self.ef_log, ch);
            }
            Kind::C8822B => {
                let p = self.chan2b();
                rtw_chan2b::set_channel(&mut self.bus, ch, &p);
                let _ = rtw_chan2b::txpwr(&mut self.bus, &self.ef_log, ch, &p);
            }
            Kind::C8723D => {
                rtw_chan23d::set_channel(&mut self.bus, ch);
                let _ = rtw_chan23d::txpwr(&mut self.bus, &self.ef_log, ch);
            }
        }
        self.cur_ch = ch;
    }

    /// 8821C 채널 설정에 필요한 칩 값 (efuse·PHY 표 뒤 읽은 값)
    fn chan21(&self) -> rtw_chan21::Params {
        let rfe = self.ef_log[0xCA] & 0x1F;
        rtw_chan21::Params { rfe_btg: matches!(rfe, 2 | 4 | 7 | 0xA | 0xC | 0xF), swing_2g: self.ef_log[0xC6], swing_5g: self.ef_log[0xC7], ch_param: self.ch_param }
    }

    /// 8822B 채널 설정에 필요한 칩 값 (efuse RFE · 0xF0 의 2T2R·컷)
    fn chan2b(&mut self) -> rtw_chan2b::Params {
        let f0 = self.bus.r32(0xF0);
        rtw_chan2b::Params { rfe: self.ef_log[0xCA], two_path: (f0 >> 27) & 1 != 0, cut: self.cut }
    }

    fn probe(&mut self) {
        let mut fr = [0u8; 40];
        fr[0] = 0x40;
        fr[4..10].copy_from_slice(&[0xFF; 6]);
        fr[10..16].copy_from_slice(&self.mac);
        fr[16..22].copy_from_slice(&[0xFF; 6]);
        fr[24..32].copy_from_slice(&[0, 0, 1, 4, 0x82, 0x84, 0x8B, 0x96]); // 와일드카드 SSID + 지원 속도 CCK
        let _ = self.tx_q(0, &fr[..32], 0);
    }

    // ------------------------------------------------------------ 접속(인증·결합)
    fn cx_poll(&mut self, now: u32) {
        match self.cx {
            Cx::Auth(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 40];
                    let n = dot11::build_auth(&mut fr, &self.tgt.bssid, &self.mac);
                    self.auth_status = None;
                    self.deauthed = false;
                    let _ = self.tx_q(0, &fr[..n], 0);
                    self.cx = Cx::Auth(tr, now.max(1));
                    return;
                }
                if let Some(s) = self.auth_status {
                    dnote!(self.bus, "RTW.auth try={} status={:04x}", tr, s);
                    if s == 0 {
                        self.cx = Cx::Assoc(0, 0);
                        return;
                    }
                    self.auth_status = None;
                    self.cx = Cx::Auth(tr + 1, 0);
                } else if self.deauthed || now.wrapping_sub(t0) > 600 {
                    self.cx = Cx::Auth(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Auth(t, _) = self.cx
                    && t >= 4
                {
                    dnote!(self.bus, "RTW.conn res=fail stage=auth");
                    self.cx = Cx::Failed(1);
                }
            }
            Cx::Assoc(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 160];
                    let ssid = self.tgt_ssid;
                    let rsn = self.tgt.rsn;
                    let n = dot11::build_assoc(&mut fr, &self.tgt.bssid, &self.mac, &ssid[..self.tgt_ssid_len], self.tgt.cap, false, &rsn[..usize::from(self.tgt.rsn_len)]);
                    self.assoc_status = None;
                    self.deauthed = false;
                    let _ = self.tx_q(0, &fr[..n], 0);
                    self.cx = Cx::Assoc(tr, now.max(1));
                    return;
                }
                if let Some((s, aid)) = self.assoc_status {
                    dnote!(self.bus, "RTW.assoc try={} status={:04x} aid={:04x}", tr, s, aid);
                    if s == 0 {
                        // 연결 상태를 칩에 알림: BSSID, 네트워크 종류(infra)
                        let b = self.tgt.bssid;
                        self.bus.w32(0x618, u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16 | u32::from(b[3]) << 24);
                        self.bus.w16(0x61C, u16::from(b[4]) | u16::from(b[5]) << 8);
                        let v = (self.bus.r32(0x100) & !0x3_0000) | 0x2_0000;
                        self.bus.w32(0x100, v);
                        self.linked = true;
                        self.lost = false;
                        self.last_bcn = now;
                        self.cx = Cx::Done;
                        return;
                    }
                    self.assoc_status = None;
                    self.cx = Cx::Assoc(tr + 1, 0);
                } else if self.deauthed || now.wrapping_sub(t0) > 800 {
                    self.cx = Cx::Assoc(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Assoc(t, _) = self.cx
                    && t >= 4
                {
                    dnote!(self.bus, "RTW.conn res=fail stage=assoc");
                    self.cx = Cx::Failed(2);
                }
            }
            _ => {}
        }
    }
}

/// 물리 efuse → 논리 efuse (C `efuse_decode`). 돌려줌: (쓴 물리 바이트 수, 오류)
fn efuse_decode(phy: &[u8], log: &mut [u8; 768], psz: usize, logsz: usize) -> (usize, bool) {
    let mut pi = 0usize;
    let mut err = false;
    while pi < psz {
        let (h1, h2) = (phy[pi], phy.get(pi + 1).copied().unwrap_or(0xFF));
        if h1 == 0xFF || ((h1 & 0x1F) == 0xF && h2 == 0xFF) {
            break;
        }
        let (blk, we);
        if (h1 & 0x1F) == 0xF {
            blk = (usize::from(h2 & 0xF0) >> 1) | usize::from((h1 >> 5) & 7);
            we = h2 & 0xF;
            pi += 2;
        } else {
            blk = usize::from((h1 & 0xF0) >> 4);
            we = h1 & 0xF;
            pi += 1;
        }
        for i in 0..4 {
            if we & (1 << i) != 0 {
                continue;
            }
            let li = (blk << 3) + (i << 1);
            if pi + 1 > psz || pi + 1 >= phy.len() || li + 1 >= logsz.min(768) {
                err = true;
                break;
            }
            log[li] = phy[pi];
            log[li + 1] = phy[pi + 1];
            pi += 2;
        }
        if err {
            break;
        }
    }
    (pi, err)
}

impl<B: Bus> WifiDev for Rtw<'_, B> {
    fn name(&self) -> &'static str {
        self.chip.name
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn poll(&mut self, _now: u32) {
        let now = self.bus.ms(); // 칩 드라이버 안의 시간은 항상 `Bus::ms`
        match self.state {
            DevState::Off => {} // 켜기는 `begin`/`start` 가 시작한다 (`power_off` 뒤에 저절로 다시 켜지지 않게)
            DevState::Starting => {
                if (now.wrapping_sub(self.wake) as i32) >= 0 {
                    self.init_step();
                }
            }
            DevState::Ready => {
                self.rx_drain(now);
                self.scan_poll(now);
                self.cx_poll(now);
                if self.linked && !self.lost && now.wrapping_sub(self.last_bcn) > BEACON_LOSS_MS {
                    dnote!(self.bus, "RTW.link res=down why=no_beacon");
                    self.lost = true;
                }
            }
            DevState::Failed(_) => {}
        }
    }

    fn state(&self) -> DevState {
        self.state
    }

    fn scan_start(&mut self) -> bool {
        if self.state != DevState::Ready || self.scan_active || self.linked {
            return false;
        }
        self.aps.clear();
        self.scan_active = true;
        self.scan_pass = 0;
        self.scan_ch = 1;
        self.scan_phase = 0;
        self.scan_wake = self.bus.ms();
        true
    }

    fn scanning(&self) -> bool {
        self.scan_active
    }

    fn aps(&self) -> &ApList {
        &self.aps
    }

    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        if self.state != DevState::Ready || ssid.len() > 32 || ap.chan == 0 || ap.chan > 13 {
            return false;
        }
        self.scan_active = false;
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        self.tk = None;
        self.gtk = None;
        self.rx_pn.reset();
        self.bcq = false;
        self.grp_tkip = false;
        self.txpn = [0; 6];
        self.port_open = false;
        self.linked = false;
        self.lost = false;
        self.rxq_head = 0;
        self.rxq_tail = 0;
        let ch = ap.chan as u8;
        self.set_chan(ch);
        self.listen = true;
        self.cx = Cx::Auth(0, 0);
        true
    }

    fn assoc_state(&self) -> AssocState {
        match self.cx {
            Cx::Idle => AssocState::Idle,
            Cx::Done => AssocState::Done,
            Cx::Failed(c) => AssocState::Failed(c),
            _ => AssocState::Working,
        }
    }

    fn install_key(&mut self, k: &KeyInfo) -> bool {
        if k.len < 16 || self.cx != Cx::Done {
            return false;
        }
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&k.key[..16]);
        if k.pairwise {
            if !k.cipher_ccmp {
                return false; // 쌍 키는 CCMP 만
            }
            self.tk = Some(Aes128::new(&raw));
            self.rx_pn.reset_ptk();
            self.txpn = [0; 6];
        } else if k.cipher_ccmp {
            self.gtk = Some(Aes128::new(&raw));
            self.rx_pn.reset_gtk(k.idx);
            self.grp_tkip = false;
            self.bcq = true;
        } else {
            self.gtk_raw = raw;
            self.gtk = None;
            self.grp_tkip = true;
            self.bcq = true;
        }
        true
    }

    fn port_open(&mut self, open: bool) {
        self.port_open = open;
    }

    fn disassoc(&mut self) {
        if self.state == DevState::Ready && self.cx == Cx::Done {
            let mut fr = [0u8; 26];
            fr[0] = 0xC0;
            fr[4..10].copy_from_slice(&self.tgt.bssid);
            fr[10..16].copy_from_slice(&self.mac);
            fr[16..22].copy_from_slice(&self.tgt.bssid);
            fr[24] = 3; // 이유: 떠남
            let _ = self.tx_q(0, &fr, 0);
        }
        self.cx = Cx::Idle;
        self.listen = false;
        self.linked = false;
        self.lost = false;
        self.port_open = false;
        self.tk = None;
        self.gtk = None;
        self.rx_pn.reset();
        self.bcq = false;
        self.rxq_head = 0;
        self.rxq_tail = 0;
    }

    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        if self.state != DevState::Ready || self.cx != Cx::Done || eth.len() < 14 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
        if !eapol && !(self.port_open && self.tk.is_some()) {
            return false;
        }
        self.tx_data(eth)
    }

    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        if self.rxq_head == self.rxq_tail {
            return 0;
        }
        let n = usize::from(self.rxq_len[self.rxq_tail]).min(buf.len());
        buf[..n].copy_from_slice(&self.rxq[self.rxq_tail][..n]);
        self.rxq_tail = (self.rxq_tail + 1) % RXQ;
        n
    }

    fn link_lost(&self) -> bool {
        self.lost
    }
}


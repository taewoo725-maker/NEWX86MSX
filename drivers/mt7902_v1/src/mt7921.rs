// made in Kim.T.W. 수정일 : 2026-12-19
//! MediaTek MT7921 집안 무선랜 드라이버 — **MT7922** (PCI 14C3:0616 · 14C3:7922), **MT7921** (14C3:7961 · 14C3:0608 RZ608), **MT7902** (14C3:7902).
//! 리눅스 mt76 (`mt7921`·`mt792x`·`mt76_connac`) 의 순서와 값을 옮겼다
//! (BSD-3-Clause-Clear / ISC, Copyright MediaTek Inc. · Lorenzo Bianconi · Felix Fietkau, THIRD-PARTY-NOTICES 참조). 실제 칩으로는 **아직 시험 전**이다.
//!
//! 하드웨어는 [`Bus`] 뒤에 있어(BAR0 레지스터·DMA 영역·시계) 호스트에서 가짜 칩으로 시험하고, UEFI 에서는 `io-boot` 가 실제 MMIO·DMA 로 구현한다.
//! 켜기부터 접속까지 전부 `poll` 이 조금씩 진행한다 — 리눅스의 "기다리기"는 모두 시계로 재는 마감이고, 한 번의 `poll` 은 길어야 몇 ms 만 막는다
//! (펌웨어 1.2 MB 도 `poll` 한 번에 4 KiB 조각 [`FW_CHUNKS_PER_POLL`] 개까지만 보낸다). 끼어들기(인터럽트)는 켜지 않고 링을 들여다본다.
//!
//! 켜는 순서 (리눅스 `mt7921_pci_probe` → `mt7921_init_hardware` → `__mt7921_start` → `add_interface`):
//! 펌웨어 소유 → 드라이버 소유 → 칩 번호 → WFSYS 리셋 → DMA 멈춤·링 6 개·DMA 켜기 → SWDEF·L1 드라이버 소유 → NIC_POWER_CTRL →
//! 패치(세마포어·구역마다 시작 요청 + 4 KiB 조각·끝·세마포어 놓기) → RAM(영역마다 시작 요청 + 조각·FW_START) → N9 준비 →
//! NIC 능력(MAC 주소) → 온도 보호·펌웨어 기록·깊은 잠 끄기 → EFUSE 방식 → MAC 초기화(WTBL 20 칸·밴드 2 개·RTS) → MAC 켜기 → 채널 범위·채널 →
//! LED·수신 거르기 → DEV_INFO·BSS_INFO → `Ready`.
//!
//! 그 뒤: 스캔은 펌웨어 하드웨어 스캔(CE START_HW_SCAN, 1~13 번, 비콘·프로브 응답이 데이터 링으로 옴, SCAN_DONE 이벤트로 끝), 접속은 리눅스처럼
//! STA_REC(공유기, NONE) → ROC(JOIN) 허락 → 인증·결합(관리 프레임 송신) → BSS_INFO(결합)·RLM·STA_REC(ASSOC) 두 번. 4-way 는 공통 계층
//! ([`crate::dev::WifiLink`])이 하고, 데이터 프레임의 CCMP 는 이 드라이버가 소프트웨어로 한다(칩에 키를 넣지 않는다).
//!
//! **칩 표** [`CHIPS`]: 칩마다 다른 값(PCI 번호·이름·파일)은 표 한 줄에 있고, 동작이 다른 곳은 [`Kind`] 로 가른다.
//! 리눅스에서 칩마다 갈리는 곳 중 2.4 GHz 스테이션 길에 닿는 것은 셋뿐이다 (`mt7921_dma_init`·`mt792x_dma_prefetch`·probe 의 끼어들기 표):
//! - MT7921·MT7922: MCU 명령 링 17, 수신 링 0(이벤트)·2(데이터)·4(WA 이벤트·송신 끝), 미리 가져오기 표 하나를 같이 쓴다.
//! - MT7902: MCU 명령 링 **15**, **WA 링 없음** (수신 링 0 하나에 이벤트와 송신 끝이 같이 온다 — 리눅스는 512 칸, 여기서는 32 칸),
//!   미리 가져오기 표가 따로, WM2 끼어들기 비트 없음(이 드라이버는 끼어들기를 안 켜므로 할 일 없음), 절전 기본 꺼짐(여기도 늘 끔).
//! - 그 밖의 `is_mt7922` 갈래는 5 GHz 160 MHz 능력뿐이라 이 판과 상관없다. 안테나 수(nss)는 칩이 NIC 능력으로 알려 주는 값을 쓴다.
//! - MT7920 (14C3:7920, 또는 7961 인데 `MT_HW_BOUND` 7 번 비트) 은 다른 펌웨어(`..._1a`)가 필요해 아직 안 받는다 — 알아보면 기록하고 멈춘다.
//!
//! 이 판에 없는 것: 5 GHz·6 GHz, 40 MHz 이상·HT/HE 결합(레거시 b/g 로 결합), 절전(깊은 잠 끔), 칩 암호화(키 설치), 비콘 거르기, EDCA·SAR 전력, CLC.

use crate::dev::{AssocState, DevState, KeyInfo, WifiDev};
use crate::dnote;
use crate::dot11::{self, Ap, ApList};
use crate::mt7921_mcu::{self as m, Cmd, FwInfo, Map};
pub use crate::rtw_io::Bus;
use crate::wpa::{self, Aes128};

/// 펌웨어 파일 (USB 의 `DRV\MT7922\`·`DRV\MT7921\`·`DRV\MT7902\` 아래, 이름은 칩 표)
#[derive(Clone, Copy, Default)]
pub struct Files<'a> {
    pub patch: &'a [u8],
    pub ram: &'a [u8],
}

/// 칩 갈래 — 동작이 다른 곳만 이것으로 가른다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// MT7922 (2x2, connac2, MCU 링 17, WA 이벤트 링 있음)
    Mt7922,
    /// MT7921 = 칩 번호 7961 (RZ608 도 같음). 켜는 길은 MT7922 와 같고 펌웨어만 다르다 (RAM 영역 암호화 없음)
    Mt7921,
    /// MT7902 (MCU 링 15, WA 링 없음, 미리 가져오기 표가 따로)
    Mt7902,
}

impl Kind {
    /// `MT_HW_CHIPID` 에서 읽혀야 할 칩 번호 (리눅스 `mt76_chip`)
    pub const fn chip_id(self) -> u16 {
        match self {
            Kind::Mt7922 => 0x7922,
            Kind::Mt7921 => 0x7961,
            Kind::Mt7902 => 0x7902,
        }
    }

    /// MCU(WM) 명령을 보내는 송신 링 번호 (리눅스 `MT7921_TXQ_MCU_WM` 17 / `MT7902_TXQ_MCU_WM` 15)
    pub const fn mcu_txq(self) -> u32 {
        match self {
            Kind::Mt7902 => 15,
            _ => 17,
        }
    }

    /// WA 이벤트 수신 링(4 번)이 있는가 (리눅스 `mt7921_dma_layout.has_mcu_wa`)
    pub const fn has_mcu_wa(self) -> bool {
        !matches!(self, Kind::Mt7902)
    }

    /// 칩 번호로 갈래 찾기 (표에 없는 번호면 `None`)
    pub fn from_chip_id(id: u16) -> Option<Kind> {
        [Kind::Mt7922, Kind::Mt7921, Kind::Mt7902].into_iter().find(|k| k.chip_id() == id)
    }
}

/// 칩 표 한 줄
#[derive(Debug)]
pub struct Chip {
    /// PCI 장치 번호들 (제조사는 [`VENDOR`])
    pub devices: &'static [u16],
    pub name: &'static str,
    /// 장치 목록에 보이는 이름
    pub label: &'static str,
    pub kind: Kind,
    /// USB 의 파일 이름
    pub patch_file: &'static str,
    pub ram_file: &'static str,
}

/// MediaTek PCI 제조사 번호
pub const VENDOR: u16 = 0x14C3;

/// **칩 표** — 새 칩은 여기에 한 줄을 더하고 동작이 다른 곳에 `Kind` 갈래를 더한다 (파일 이름은 리눅스 `mt792x_patch_name`·`mt792x_ram_name`)
pub const CHIPS: [Chip; 3] = [
    Chip {
        devices: &[0x0616, 0x7922],
        name: "MediaTek MT7922",
        label: "MediaTek MT7922 (Wi-Fi)",
        kind: Kind::Mt7922,
        patch_file: "DRV\\MT7922\\WIFI_MT7922_patch_mcu_1_1_hdr.bin",
        ram_file: "DRV\\MT7922\\WIFI_RAM_CODE_MT7922_1.bin",
    },
    Chip {
        devices: &[0x7961, 0x0608],
        name: "MediaTek MT7921",
        label: "MediaTek MT7921 (Wi-Fi)",
        kind: Kind::Mt7921,
        patch_file: "DRV\\MT7921\\WIFI_MT7961_patch_mcu_1_2_hdr.bin",
        ram_file: "DRV\\MT7921\\WIFI_RAM_CODE_MT7961_1.bin",
    },
    Chip {
        devices: &[0x7902],
        name: "MediaTek MT7902",
        label: "MediaTek MT7902 (Wi-Fi)",
        kind: Kind::Mt7902,
        patch_file: "DRV\\MT7902\\WIFI_MT7902_patch_mcu_1_1_hdr.bin",
        ram_file: "DRV\\MT7902\\WIFI_RAM_CODE_MT7902_1.bin",
    },
];

/// PCI 번호로 칩 표 줄 찾기
pub fn find_chip(vendor: u16, device: u16) -> Option<&'static Chip> {
    if vendor != VENDOR {
        return None;
    }
    CHIPS.iter().find(|c| c.devices.contains(&device))
}

// ---------------------------------------------------------------- DMA 배치 (리눅스보다 링을 작게 — 2 MiB 영역 안)
/// 링 칸 수·버퍼 크기
const TX_N: u32 = 32;
const TX_SLOT: usize = 2048;
const FW_N: u32 = 16;
const FW_SLOT: usize = 4096;
const MCU_N: u32 = 16;
const MCU_SLOT: usize = 2048;
const RXE_N: u32 = 16;
const RXD_N: u32 = 128;
const RX_BUF: usize = 2048;
const D_TX0: usize = 0x0000;
const D_FW: usize = 0x1000;
const D_MCU: usize = 0x2000;
const D_RX0: usize = 0x3000;
const D_RX2: usize = 0x4000;
const D_RX4: usize = 0x5000;
const B_TX0: usize = 0x8000;
const B_FW: usize = B_TX0 + TX_N as usize * TX_SLOT;
const B_MCU: usize = B_FW + FW_N as usize * FW_SLOT;
const B_RX0: usize = B_MCU + MCU_N as usize * MCU_SLOT;
const B_RX4: usize = B_RX0 + RXE_N as usize * RX_BUF;
const B_RX2: usize = B_RX4 + RXE_N as usize * RX_BUF;
/// 필요한 DMA 영역 크기 (512 KiB)
pub const DMA_NEED: usize = B_RX2 + RXD_N as usize * RX_BUF;

/// 링 (레지스터 묶음 자리, 서술자 자리, 버퍼 자리, 칸 수, 버퍼 크기)
#[derive(Clone, Copy, Debug)]
struct Ring {
    reg: u32,
    desc: usize,
    buf: usize,
    n: u32,
    bsz: usize,
}
const R_TX0: Ring = Ring { reg: m::tx_ring_reg(0), desc: D_TX0, buf: B_TX0, n: TX_N, bsz: TX_SLOT };
const R_FW: Ring = Ring { reg: m::tx_ring_reg(16), desc: D_FW, buf: B_FW, n: FW_N, bsz: FW_SLOT };
const R_MCU: Ring = Ring { reg: m::tx_ring_reg(17), desc: D_MCU, buf: B_MCU, n: MCU_N, bsz: MCU_SLOT };
/// MT7902 의 MCU 명령 링 (15 번 — 서술자·버퍼 자리는 17 번과 같은 곳을 쓴다)
const R_MCU15: Ring = Ring { reg: m::tx_ring_reg(15), ..R_MCU };
/// 수신 링: 0 = 펌웨어 이벤트(MCU WM), 2 = 데이터(밴드 0), 4 = 펌웨어 이벤트(WA) — 어느 링에 무엇이 와도 종류로 가른다
const RX_RINGS: [Ring; 3] = [
    Ring { reg: m::rx_ring_reg(0), desc: D_RX0, buf: B_RX0, n: RXE_N, bsz: RX_BUF },
    Ring { reg: m::rx_ring_reg(2), desc: D_RX2, buf: B_RX2, n: RXD_N, bsz: RX_BUF },
    Ring { reg: m::rx_ring_reg(4), desc: D_RX4, buf: B_RX4, n: RXE_N, bsz: RX_BUF },
];
/// MT7902 수신 링 0 칸 수: 이벤트와 송신 끝 알림이 함께 오므로 두 배 (버퍼는 쓰지 않는 4 번 링 자리까지 이어 쓴다)
const RX0_N_7902: u32 = 2 * RXE_N;
/// MT7902 수신 링: 0 = 이벤트 + 송신 끝, 2 = 데이터 (WA 링 없음)
const RX_RINGS_7902: [Ring; 2] = [
    Ring { reg: m::rx_ring_reg(0), desc: D_RX0, buf: B_RX0, n: RX0_N_7902, bsz: RX_BUF },
    Ring { reg: m::rx_ring_reg(2), desc: D_RX2, buf: B_RX2, n: RXD_N, bsz: RX_BUF },
];
// MT7902 링 0 의 버퍼가 데이터 링 버퍼를 덮지 않는지, 서술자가 4 KiB 칸 안에 드는지
const _: () = assert!(B_RX0 + RX0_N_7902 as usize * RX_BUF <= B_RX2 && RX0_N_7902 as usize * 16 <= D_RX2 - D_RX0);

/// 미리 가져오기 표 (링 번호, 자리) — 깊이는 모두 4 (리눅스 `mt792x_dma_prefetch`)
/// MT7921·MT7922 (리눅스의 `else` 갈래)
const PF_RX: [(u32, u32); 5] = [(0, 0x0), (2, 0x40), (3, 0x80), (4, 0xc0), (5, 0x100)];
const PF_TX: [(u32, u32); 9] = [(0, 0x140), (1, 0x180), (2, 0x1c0), (3, 0x200), (4, 0x240), (5, 0x280), (6, 0x2c0), (16, 0x340), (17, 0x380)];
/// MT7902 (리눅스 `is_mt7902` 갈래: 수신 0~3, 송신 0~6·15·16)
const PF_RX_7902: [(u32, u32); 4] = [(0, 0x0), (1, 0x40), (2, 0x80), (3, 0xc0)];
const PF_TX_7902: [(u32, u32); 9] = [(0, 0x100), (1, 0x140), (2, 0x180), (3, 0x1c0), (4, 0x200), (5, 0x240), (6, 0x280), (15, 0x2c0), (16, 0x300)];

/// 칩 갈래에 따른 링 배치
struct Layout {
    /// MCU 명령 링
    mcu: Ring,
    /// 수신 링들
    rx: &'static [Ring],
    /// 미리 가져오기 (수신·송신)
    pf_rx: &'static [(u32, u32)],
    pf_tx: &'static [(u32, u32)],
}

fn layout(k: Kind) -> Layout {
    match k {
        Kind::Mt7902 => Layout { mcu: R_MCU15, rx: &RX_RINGS_7902, pf_rx: &PF_RX_7902, pf_tx: &PF_TX_7902 },
        Kind::Mt7921 | Kind::Mt7922 => Layout { mcu: R_MCU, rx: &RX_RINGS, pf_rx: &PF_RX, pf_tx: &PF_TX },
    }
}

/// `poll` 한 번에 보내는 펌웨어 조각 수 (4 KiB 씩)
pub const FW_CHUNKS_PER_POLL: usize = 4;
/// `poll` 한 번에 읽는 수신 묶음 수
const RX_BUDGET: usize = 64;
/// MCU 응답 기다림 (리눅스 `mt7921_mcu_send_message`: 3 초)
const MCU_TIMEOUT_MS: u32 = 3000;
/// 송신 표(토큰) 수와 돌아오지 않은 토큰을 거두는 시간
const TOKENS: usize = TX_N as usize;
const TOKEN_STALE_MS: u32 = 3000;
/// 스캔: 하드웨어 스캔 두 번 (한 번 최대 8 초 — 공통 계층은 20 초까지 기다린다)
const SCAN_PASSES: u32 = 2;
const SCAN_PASS_MS: u32 = 8000;
/// ROC 허락 기다림 (리눅스 `mt7921_set_roc`: HZ) · ROC 길이 (리눅스 `mgd_prepare_tx`: 기본 1 초)
const ROC_WAIT_MS: u32 = 1000;
const ROC_MS: u32 = 1000;
/// 비콘이 이만큼 안 오면 끊긴 것 (한 번이라도 받은 뒤)
const BEACON_LOSS_MS: u32 = 10_000;

/// 켜기 실패 단계 번호(`DevState::Failed`)
pub const FAIL_FWFILE: i32 = 1;
pub const FAIL_FW_OWN: i32 = 2;
pub const FAIL_DRV_OWN: i32 = 3;
pub const FAIL_WFSYS: i32 = 4;
pub const FAIL_DMA: i32 = 5;
pub const FAIL_PATCH: i32 = 6;
pub const FAIL_RAM: i32 = 7;
pub const FAIL_FWRDY: i32 = 8;
pub const FAIL_MCU: i32 = 9;
pub const FAIL_CAP: i32 = 10;
pub const FAIL_TIMEOUT: i32 = 11;
/// 칩 번호가 PCI 번호로 고른 표 줄과 다름 (다른 펌웨어가 필요한 칩 — MT7920 따위)
pub const FAIL_CHIP: i32 = 12;

/// 켜기 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    FwOwn,
    DrvOwn,
    ChipId,
    WfsysOn,
    WfsysWait,
    DmaStop,
    DmaRings,
    DrvOwnL1,
    FwPowerWait,
    PatchSem,
    PatchSemDone,
    PatchInit,
    PatchData,
    PatchFinish,
    PatchRel,
    PatchRelDone,
    RamInit,
    RamData,
    RamStart,
    N9Wait,
    NicCap,
    PostFw,
    Eeprom,
    MacInit,
    RtsThresh,
    MacEnable,
    ChanInfo,
    Led,
    AddDev,
    AddBss,
    Done,
}

/// 접속 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cx {
    Idle,
    /// STA_REC(공유기, NONE) 보냄
    StaAdd,
    /// ROC 를 청함 (청한 시각)
    Roc(u32),
    /// (시도, 보낸 시각; 0 = 아직 안 보냄)
    Auth(u8, u32),
    Assoc(u8, u32),
    /// 결합 뒤 칩에 알리기 (단계 0..4)
    Bss(u8),
    Done,
    Failed(i32),
}

/// 기다리는 MCU 응답
#[derive(Clone, Copy, Debug)]
struct Pend {
    seq: u8,
    cmd: Cmd,
    t0: u32,
    res: Option<i32>,
}

enum Gate {
    Go,
    Wait,
    Timeout(Cmd),
}

const RXQ: usize = 16;
const RXQ_BYTES: usize = 1536;

/// MT7921 집안 칩 드라이버
pub struct Mt7921<'a, B: Bus> {
    bus: B,
    files: Files<'a>,
    chip: &'static Chip,
    state: DevState,
    stage: Stage,
    /// 이 시각(ms)이 되기 전에는 켜기 단계를 진행하지 않는다
    wake: u32,
    /// 지금 단계의 마감(ms)
    deadline: u32,
    tries: u32,
    /// 단계 안의 작은 걸음 번호
    sub: u32,
    msg_seq: u8,
    pend: Option<Pend>,
    /// 마지막 응답 결과 (패치 세마포어 값 · UNI 상태)
    last_r: i32,
    finish_r: i32,
    pinfo: FwInfo,
    rinfo: FwInfo,
    fseg: usize,
    foff: usize,
    /// 시험용: 마지막 켜기 걸음에서 보낸 펌웨어 조각 수
    pub chunks_last_step: usize,
    pub fw_chunks: u32,
    chip_id: u32,
    mac: [u8; 6],
    nss: u8,
    // 링 (MCU 명령 링·수신 링은 칩 갈래마다 다르다 — [`layout`])
    r_mcu: Ring,
    rx_rings: &'static [Ring],
    tx_head: u32,
    fw_head: u32,
    mcu_head: u32,
    rx_tail: [u32; 3],
    tok_used: [bool; TOKENS],
    tok_t: [u32; TOKENS],
    scr: [u8; RX_BUF],
    /// 수신 통계
    pub rx_frames: u32,
    pub rx_bad: u32,
    pub rx_events: u32,
    pub tx_freed: u32,
    // 스캔
    aps: ApList,
    scan_active: bool,
    scan_pass: u32,
    scan_deadline: u32,
    scan_seq: u8,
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
    saw_bcn: bool,
    aid: u16,
    roc_token: u8,
    roc_granted: bool,
    roc_held: bool,
    roc_until: u32,
    seq: u16,
    tk: Option<Aes128>,
    gtk: Option<Aes128>,
    gtk_raw: [u8; 16],
    grp_tkip: bool,
    txpn: [u8; 6],
    rxq: [[u8; RXQ_BYTES]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    plain: [u8; 1800],
}

impl<'a, B: Bus> Mt7921<'a, B> {
    pub fn new(bus: B, files: Files<'a>, chip: &'static Chip) -> Self {
        let l = layout(chip.kind);
        Self {
            r_mcu: l.mcu,
            rx_rings: l.rx,
            bus,
            files,
            chip,
            state: DevState::Off,
            stage: Stage::FwOwn,
            wake: 0,
            deadline: 0,
            tries: 0,
            sub: 0,
            msg_seq: 0,
            pend: None,
            last_r: 0,
            finish_r: 0,
            pinfo: FwInfo::default(),
            rinfo: FwInfo::default(),
            fseg: 0,
            foff: 0,
            chunks_last_step: 0,
            fw_chunks: 0,
            chip_id: 0,
            mac: [0; 6],
            nss: 2,
            tx_head: 0,
            fw_head: 0,
            mcu_head: 0,
            rx_tail: [0; 3],
            tok_used: [false; TOKENS],
            tok_t: [0; TOKENS],
            scr: [0; RX_BUF],
            rx_frames: 0,
            rx_bad: 0,
            rx_events: 0,
            tx_freed: 0,
            aps: ApList::new(),
            scan_active: false,
            scan_pass: 0,
            scan_deadline: 0,
            scan_seq: 0,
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
            saw_bcn: false,
            aid: 0,
            roc_token: 0,
            roc_granted: false,
            roc_held: false,
            roc_until: 0,
            seq: 0,
            tk: None,
            gtk: None,
            gtk_raw: [0; 16],
            grp_tkip: false,
            txpn: [0; 6],
            rxq: [[0; RXQ_BYTES]; RXQ],
            rxq_len: [0; RXQ],
            rxq_head: 0,
            rxq_tail: 0,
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

    /// 켜기를 시작한다(상태 `Starting`). 진행은 `poll` 이 한다.
    pub fn begin(&mut self) {
        if self.state == DevState::Off {
            self.state = DevState::Starting;
            self.stage = Stage::FwOwn;
            self.tries = 0;
            self.sub = 0;
            self.pend = None;
            self.wake = self.bus.ms();
        }
    }

    /// 막고 끝까지 켠다(부팅 때 메인 코어가 한 번). 최대 30 초.
    pub fn start(&mut self) -> DevState {
        self.begin();
        let t0 = self.bus.ms();
        while self.state == DevState::Starting {
            if self.bus.ms().wrapping_sub(t0) > 30_000 {
                dnote!(self.bus, "MT.fail stage={:?} code={} why=start_timeout", self.stage, FAIL_TIMEOUT);
                self.state = DevState::Failed(FAIL_TIMEOUT);
                break;
            }
            let now = self.bus.ms();
            if (now.wrapping_sub(self.wake) as i32) < 0 {
                self.bus.delay_us(200);
                continue;
            }
            self.init_step();
            self.bus.delay_us(20);
        }
        self.state
    }

    /// 칩을 멈춘다(DMA 를 끊는다) — 리눅스 `mt792x_dma_cleanup`. 돌려주기 전에 부른다 (바쁨 비트를 최대 100 ms 기다린다).
    pub fn power_off(&mut self) {
        self.listen = false;
        if self.state == DevState::Off {
            return;
        }
        self.wr(m::HOST_INT_ENA, 0);
        self.clr(m::GLO_CFG, m::GLO_TX_DMA_EN | m::GLO_RX_DMA_EN | m::GLO_CHAIN_EN | m::GLO_OMIT_TX_INFO | m::GLO_OMIT_RX_INFO | m::GLO_OMIT_RX_INFO_PFET2);
        for _ in 0..1000 {
            if self.rr(m::GLO_CFG) & (m::GLO_TX_DMA_BUSY | m::GLO_RX_DMA_BUSY) == 0 {
                break;
            }
            self.bus.delay_us(100);
        }
        self.clr(m::WFDMA0_RST, m::WFDMA0_RST_DMASHDL_ALL | m::WFDMA0_RST_LOGIC);
        self.set(m::WFDMA0_RST, m::WFDMA0_RST_DMASHDL_ALL | m::WFDMA0_RST_LOGIC);
        self.state = DevState::Off;
    }

    fn fail(&mut self, code: i32, why: &str) {
        dnote!(self.bus, "MT.fail stage={:?} code={} why={}", self.stage, code, why);
        let _ = why;
        self.state = DevState::Failed(code);
    }

    fn after_ms(&mut self, ms: u32) {
        self.wake = self.bus.ms().wrapping_add(ms);
    }

    fn set_deadline(&mut self, ms: u32) {
        self.deadline = self.bus.ms().wrapping_add(ms);
    }

    fn past_deadline(&mut self) -> bool {
        (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0
    }

    // ------------------------------------------------------------ 레지스터 (리눅스 `mt7921_rr`·`mt7921_wr`·`mt7921_rmw`)
    fn map(&mut self, addr: u32) -> Option<u32> {
        match m::reg_map(addr) {
            Map::Direct(o) => Some(o),
            Map::L1 { base, off } => {
                // 리눅스 `mt7921_reg_map_l1`: 창 레지스터의 아래 16 비트에 주소 위쪽을 넣고, 한 번 읽어 쓰기를 밀어낸다
                let v = self.bus.r32(m::HIF_REMAP_L1);
                self.bus.w32(m::HIF_REMAP_L1, (v & !0xffff) | (base & 0xffff));
                let _ = self.bus.r32(m::HIF_REMAP_L1);
                Some(off)
            }
            Map::None => None,
        }
    }

    fn rr(&mut self, addr: u32) -> u32 {
        match self.map(addr) {
            Some(o) => self.bus.r32(o),
            None => 0,
        }
    }

    fn wr(&mut self, addr: u32, v: u32) {
        if let Some(o) = self.map(addr) {
            self.bus.w32(o, v);
        }
    }

    fn rmw(&mut self, addr: u32, mask: u32, val: u32) {
        if let Some(o) = self.map(addr) {
            let cur = self.bus.r32(o);
            self.bus.w32(o, (cur & !mask) | val);
        }
    }

    fn set(&mut self, addr: u32, bits: u32) {
        self.rmw(addr, 0, bits);
    }

    fn clr(&mut self, addr: u32, bits: u32) {
        self.rmw(addr, bits, 0);
    }

    /// 리눅스 `mt7921_mac_wtbl_update`: 칸 번호 + 지울 것 쓰고 바쁨이 풀리길 최대 5 ms
    fn wtbl_update(&mut self, idx: u32, mask: u32) -> bool {
        self.rmw(m::WTBL_UPDATE, m::WTBL_UPDATE_IDX, (idx & m::WTBL_UPDATE_IDX) | mask);
        for _ in 0..500 {
            if self.rr(m::WTBL_UPDATE) & m::WTBL_UPDATE_BUSY == 0 {
                return true;
            }
            self.bus.delay_us(10);
        }
        false
    }

    // ------------------------------------------------------------ 링
    fn ring_reset(&mut self, r: &Ring, rx: bool) {
        for i in 0..r.n as usize {
            let d = if rx { m::desc(self.bus.dma_addr(r.buf + i * r.bsz), (r.bsz as u32) << m::DMA_SD_LEN0_SHIFT) } else { m::desc(0, m::DMA_DONE) };
            self.bus.dma_write(r.desc + i * 16, &d);
        }
        self.bus.fence();
        let base = self.bus.dma_addr(r.desc);
        self.bus.w32(r.reg + 8, 0);
        self.bus.w32(r.reg + 12, 0);
        self.bus.w32(r.reg + 4, r.n);
        self.bus.w32(r.reg, base);
        if rx {
            self.bus.w32(r.reg + 8, r.n - 1);
        }
    }

    /// 송신 링에 빈 칸이 있나 (칩이 가져간 자리 = DMA 자리)
    fn tx_room(&mut self, r: &Ring, head: u32) -> bool {
        let dma = self.bus.r32(r.reg + 12) % r.n;
        (head + 1) % r.n != dma
    }

    /// 송신 링에 버퍼 하나 (서술자: buf0, 길이0, 마지막) 를 올리고 CPU 자리를 민다
    fn tx_kick(&mut self, r: &Ring, head: &mut u32, pa: u32, len: usize) {
        let ctrl = ((len as u32) << m::DMA_SD_LEN0_SHIFT) & m::DMA_SD_LEN0 | m::DMA_LAST_SEC0;
        self.bus.dma_write(r.desc + *head as usize * 16, &m::desc(pa, ctrl));
        self.bus.fence();
        *head = (*head + 1) % r.n;
        self.bus.w32(r.reg + 8, *head);
    }

    /// MCU 명령 보내기 (리눅스 `mt7921_mcu_send_message`). `wait` 면 응답을 기다린다(`pend`). 링이 가득이면 `false`.
    fn mcu(&mut self, cmd: Cmd, data: &[u8], wait: bool) -> bool {
        let n = m::txd_len(cmd);
        let total = n + data.len();
        if total > MCU_SLOT {
            return false;
        }
        let r = self.r_mcu;
        let mut head = self.mcu_head;
        if !self.tx_room(&r, head) {
            return false;
        }
        let seq = m::next_seq(&mut self.msg_seq);
        let mut buf = [0u8; MCU_SLOT];
        m::build_cmd_hdr(&mut buf, cmd, seq, total);
        buf[n..total].copy_from_slice(data);
        let slot = r.buf + head as usize * MCU_SLOT;
        self.bus.dma_write(slot, &buf[..total]);
        let pa = self.bus.dma_addr(slot);
        self.tx_kick(&r, &mut head, pa, total);
        self.mcu_head = head;
        if wait {
            let t0 = self.bus.ms();
            self.pend = Some(Pend { seq, cmd, t0, res: None });
        }
        true
    }

    /// MCU 링의 빈 칸 수
    fn mcu_room(&mut self) -> u32 {
        let r = self.r_mcu;
        let dma = self.bus.r32(r.reg + 12) % r.n;
        (dma + r.n - self.mcu_head - 1) % r.n
    }

    /// 펌웨어 조각 하나 (리눅스 `__mt76_mcu_send_firmware`: 머리말 없이 FWDL 링, 순번은 쓴다)
    fn scatter(&mut self, d: &[u8]) -> bool {
        let mut head = self.fw_head;
        if d.len() > FW_SLOT || !self.tx_room(&R_FW, head) {
            return false;
        }
        let _ = m::next_seq(&mut self.msg_seq);
        let slot = R_FW.buf + head as usize * FW_SLOT;
        self.bus.dma_write(slot, d);
        let pa = self.bus.dma_addr(slot);
        self.tx_kick(&R_FW, &mut head, pa, d.len());
        self.fw_head = head;
        self.fw_chunks += 1;
        true
    }

    /// 기다리는 응답 확인
    fn gate(&mut self, now: u32) -> Gate {
        let Some(p) = self.pend else { return Gate::Go };
        if let Some(r) = p.res {
            self.last_r = r;
            self.pend = None;
            return Gate::Go;
        }
        if now.wrapping_sub(p.t0) > MCU_TIMEOUT_MS {
            self.pend = None;
            return Gate::Timeout(p.cmd);
        }
        Gate::Wait
    }

    // ------------------------------------------------------------ 켜기
    fn init_step(&mut self) {
        self.chunks_last_step = 0;
        let now = self.bus.ms();
        self.rx_poll(now);
        match self.gate(now) {
            Gate::Go => {}
            Gate::Wait => return,
            Gate::Timeout(c) => {
                dnote!(self.bus, "MT.cmd res=fail cmd={:?} why=timeout", c);
                let code = match self.stage {
                    Stage::PatchSemDone | Stage::PatchData | Stage::PatchInit | Stage::PatchRel | Stage::PatchRelDone => FAIL_PATCH,
                    Stage::RamData | Stage::RamInit | Stage::RamStart | Stage::N9Wait => FAIL_RAM,
                    _ => FAIL_MCU,
                };
                self.fail(code, "mcu_timeout");
                return;
            }
        }
        match self.stage {
            Stage::FwOwn => self.st_fw_own(),
            Stage::DrvOwn => self.st_drv_own(),
            Stage::ChipId => {
                self.chip_id = self.rr(m::HW_CHIPID);
                let id = (self.chip_id & 0xffff) as u16;
                // 리눅스 probe: 7961 인데 HW_BOUND 7 번 비트면 MT7920 (펌웨어 `..._1a` 가 따로 필요 — 이 판은 안 받음)
                let mt7920 = self.chip.kind == Kind::Mt7921 && id == 0x7961 && self.rr(m::HW_BOUND) & m::HW_BOUND_MT7920 != 0;
                let rev = self.rr(m::HW_REV) & 0xff;
                dnote!(self.bus, "MT.chip res=ok id={:04x} rev={:02x} kind={:?}", self.chip_id, rev, self.chip.kind);
                if mt7920 {
                    dnote!(self.bus, "MT.chip res=fail why=mt7920_needs_1a_firmware pci={:?}", self.chip.kind);
                    self.fail(FAIL_CHIP, "mt7920");
                    return;
                }
                if id != self.chip.kind.chip_id() {
                    // PCI 번호로 고른 표 줄(과 그 펌웨어)이 칩과 다르다. 표에 있는 다른 칩이면 펌웨어가 틀리므로 멈추고, 모르는 번호면 기록만 하고 간다
                    match Kind::from_chip_id(id) {
                        Some(k) => {
                            dnote!(self.bus, "MT.chip res=fail why=pci_chip_mismatch pci={:?} chip={:?} id={:04x}", self.chip.kind, k, id);
                            self.fail(FAIL_CHIP, "chip_mismatch");
                            return;
                        }
                        None => dnote!(self.bus, "MT.chip res=warn why=unknown_chip_id pci={:?} want={:04x} id={:04x}", self.chip.kind, self.chip.kind.chip_id(), id),
                    }
                }
                // 리눅스 `mt792x_wfsys_reset`: RST_B 끄고 50 ms
                self.clr(m::WFSYS_SW_RST, m::WFSYS_SW_RST_B);
                self.stage = Stage::WfsysOn;
                self.after_ms(50);
            }
            Stage::WfsysOn => {
                self.set(m::WFSYS_SW_RST, m::WFSYS_SW_RST_B);
                self.set_deadline(500);
                self.stage = Stage::WfsysWait;
            }
            Stage::WfsysWait => {
                if self.rr(m::WFSYS_SW_RST) & m::WFSYS_SW_INIT_DONE != 0 {
                    dnote!(self.bus, "MT.wfsys res=ok");
                    // 리눅스 probe: 끼어들기 끄기, PCIe MAC 끼어들기 가림 0xff → dma_init: DMA 멈춤(강제)
                    self.wr(m::HOST_INT_ENA, 0);
                    self.wr(m::PCIE_MAC_INT_ENABLE, 0xff);
                    self.clr(m::GLO_CFG, m::GLO_TX_DMA_EN | m::GLO_RX_DMA_EN | m::GLO_CHAIN_EN | m::GLO_OMIT_TX_INFO | m::GLO_OMIT_RX_INFO | m::GLO_OMIT_RX_INFO_PFET2);
                    self.set_deadline(100);
                    self.stage = Stage::DmaStop;
                } else if self.past_deadline() {
                    self.fail(FAIL_WFSYS, "init_done");
                }
            }
            Stage::DmaStop => {
                if self.rr(m::GLO_CFG) & (m::GLO_TX_DMA_BUSY | m::GLO_RX_DMA_BUSY) != 0 {
                    if self.past_deadline() {
                        self.fail(FAIL_DMA, "dma_busy");
                    }
                    return;
                }
                self.clr(m::GLO_CFG_EXT0, m::GLO_EXT0_TX_DMASHDL_EN);
                self.set(m::DMASHDL_SW_CONTROL, m::DMASHDL_BYPASS);
                self.clr(m::WFDMA0_RST, m::WFDMA0_RST_DMASHDL_ALL | m::WFDMA0_RST_LOGIC);
                self.set(m::WFDMA0_RST, m::WFDMA0_RST_DMASHDL_ALL | m::WFDMA0_RST_LOGIC);
                self.stage = Stage::DmaRings;
            }
            Stage::DmaRings => self.st_dma_rings(),
            Stage::DrvOwnL1 => {
                if self.rr(m::TOP_LPCR_HOST_BAND0) & m::TOP_LPCR_FW_OWN == 0 {
                    dnote!(self.bus, "MT.mcu res=ok drv_own=1");
                    self.rmw(m::PCIE_MAC_PM, m::PCIE_MAC_PM_L0S_DIS, m::PCIE_MAC_PM_L0S_DIS);
                    // 리눅스 `mt76_connac_mcu_restart`: NIC_POWER_CTRL power_mode 1 (응답 안 기다림)
                    if !self.mcu(Cmd::Legacy(m::CMD_NIC_POWER_CTRL), &[1, 0, 0, 0], false) {
                        return;
                    }
                    self.set_deadline(1000);
                    self.stage = Stage::FwPowerWait;
                } else if self.past_deadline() {
                    self.fail(FAIL_DRV_OWN, "lpcr_fw_own");
                }
            }
            Stage::FwPowerWait => {
                let ok = self.rr(m::CONN_ON_MISC) & m::MISC_FW_STATE == m::MISC_FW_PWR_ON;
                if ok || self.past_deadline() {
                    if !ok {
                        dnote!(self.bus, "MT.fw res=warn why=not_ready_for_download");
                    }
                    self.stage = Stage::PatchSem;
                }
            }
            Stage::PatchSem => {
                if self.mcu(Cmd::Legacy(m::CMD_PATCH_SEM_CONTROL), &1u32.to_le_bytes(), true) {
                    self.stage = Stage::PatchSemDone;
                }
            }
            Stage::PatchSemDone => match self.last_r {
                1 => {
                    dnote!(self.bus, "MT.patch res=skip why=already_loaded");
                    self.fseg = 0;
                    self.stage = Stage::RamInit;
                }
                2 => {
                    self.fseg = 0;
                    self.stage = Stage::PatchInit;
                }
                r => {
                    dnote!(self.bus, "MT.patch res=fail sem={}", r);
                    self.fail(FAIL_PATCH, "sem");
                }
            },
            Stage::PatchInit => {
                if self.fseg >= self.pinfo.n {
                    self.stage = Stage::PatchFinish;
                    return;
                }
                let s = self.pinfo.segs[self.fseg];
                if self.mcu(Cmd::Legacy(m::init_download_cmd(s.addr)), &m::init_download_req(&s), true) {
                    self.foff = 0;
                    self.stage = Stage::PatchData;
                }
            }
            Stage::PatchData => {
                let data: &'a [u8] = self.files.patch;
                if self.fw_data(data, true) {
                    self.fseg += 1;
                    self.stage = Stage::PatchInit;
                }
            }
            Stage::PatchFinish => {
                if self.mcu(Cmd::Legacy(m::CMD_PATCH_FINISH_REQ), &[0, 0, 0, 0], true) {
                    self.stage = Stage::PatchRel;
                }
            }
            Stage::PatchRel => {
                self.finish_r = self.last_r;
                if self.mcu(Cmd::Legacy(m::CMD_PATCH_SEM_CONTROL), &0u32.to_le_bytes(), true) {
                    self.stage = Stage::PatchRelDone;
                }
            }
            Stage::PatchRelDone => {
                if self.last_r != 3 || self.finish_r != 0 {
                    dnote!(self.bus, "MT.patch res=fail finish={} rel={}", self.finish_r, self.last_r);
                    self.fail(FAIL_PATCH, "finish");
                    return;
                }
                dnote!(self.bus, "MT.patch res=ok secs={} chunks={}", self.pinfo.n, self.fw_chunks);
                self.fseg = 0;
                self.stage = Stage::RamInit;
            }
            Stage::RamInit => {
                if self.fseg >= self.rinfo.n {
                    self.stage = Stage::RamStart;
                    return;
                }
                let s = self.rinfo.segs[self.fseg];
                if self.mcu(Cmd::Legacy(m::init_download_cmd(s.addr)), &m::init_download_req(&s), true) {
                    self.foff = 0;
                    self.stage = Stage::RamData;
                }
            }
            Stage::RamData => {
                let data: &'a [u8] = self.files.ram;
                if self.fw_data(data, false) {
                    self.fseg += 1;
                    self.stage = Stage::RamInit;
                }
            }
            Stage::RamStart => {
                let ov = self.rinfo.override_addr;
                let mut r = [0u8; 8];
                r[0..4].copy_from_slice(&(if ov != 0 { m::FW_START_OVERRIDE } else { 0 }).to_le_bytes());
                r[4..8].copy_from_slice(&ov.to_le_bytes());
                if self.mcu(Cmd::Legacy(m::CMD_FW_START_REQ), &r, true) {
                    self.set_deadline(1500 + MCU_TIMEOUT_MS);
                    self.stage = Stage::N9Wait;
                }
            }
            Stage::N9Wait => {
                if self.rr(m::CONN_ON_MISC) & m::MISC_N9_RDY == m::MISC_N9_RDY {
                    #[cfg(any(feature = "diag", test))]
                    {
                        let v = self.rinfo.ver;
                        let vl = self.rinfo.ver_len;
                        dnote!(self.bus, "MT.ram res=ok regions={} chunks={} ver={}", self.rinfo.n, self.fw_chunks, core::str::from_utf8(&v[..vl]).unwrap_or("?"));
                    }
                    self.stage = Stage::NicCap;
                } else if self.past_deadline() {
                    self.fail(FAIL_FWRDY, "n9_rdy");
                }
            }
            Stage::NicCap => {
                if self.mcu(Cmd::Ce(m::CE_GET_NIC_CAPAB), &[], true) {
                    self.stage = Stage::PostFw;
                }
            }
            Stage::PostFw => {
                if self.mac == [0; 6] || self.mac[0] & 1 != 0 {
                    self.fail(FAIL_CAP, "no_mac");
                    return;
                }
                dnote!(self.bus, "MT.cap res=ok oui={:02x}{:02x}{:02x} nss={}", self.mac[0], self.mac[1], self.mac[2], self.nss);
                if self.mcu_room() < 4 {
                    return;
                }
                // 리눅스 `mt7921_run_firmware` 끝: 온도 보호 · 펌웨어 기록을 호스트로 / `init_work` 끝: 깊은 잠 (절전을 안 하므로 끈다)
                let mut b = [0u8; 328];
                let n = m::chip_config_req(&mut b, "DowngradeTxStreamTemp 105 115");
                self.mcu(Cmd::Ce(m::CE_CHIP_CONFIG), &b[..n], false);
                self.mcu(Cmd::Ce(m::CE_FWLOG_2_HOST), &[1, 0, 0, 0], false);
                let n = m::chip_config_req(&mut b, "KeepFullPwr 1");
                self.mcu(Cmd::Ce(m::CE_CHIP_CONFIG), &b[..n], false);
                self.stage = Stage::Eeprom;
            }
            Stage::Eeprom => {
                // 리눅스 `mt7921_mcu_set_eeprom`: EFUSE 방식, 통째
                if self.mcu(Cmd::Ext(m::EXT_EFUSE_BUFFER_MODE), &[0, 1, 0, 0], true) {
                    self.sub = 0;
                    self.stage = Stage::MacInit;
                }
            }
            Stage::MacInit => self.st_mac_init(),
            Stage::RtsThresh => {
                let mut r = [0u8; 12];
                r[0] = 1; // prot_idx
                r[4..8].copy_from_slice(&0x92bu32.to_le_bytes());
                r[8..12].copy_from_slice(&2u32.to_le_bytes());
                if self.mcu(Cmd::Ext(m::EXT_PROTECT_CTRL), &r, true) {
                    self.stage = Stage::MacEnable;
                }
            }
            Stage::MacEnable => {
                if self.mcu(Cmd::Ext(m::EXT_MAC_INIT_CTRL), &[1, 0, 0, 0], true) {
                    self.stage = Stage::ChanInfo;
                }
            }
            Stage::ChanInfo => {
                if self.mcu_room() < 3 {
                    return;
                }
                let mut b = [0u8; 128];
                let n = m::chan_domain_req(&mut b);
                self.mcu(Cmd::Ce(m::CE_SET_CHAN_DOMAIN), &b[..n], false);
                let n = m::chan_info_req(&mut b, 1, self.nss);
                if self.mcu(Cmd::Ext(m::EXT_SET_RX_PATH), &b[..n], true) {
                    self.stage = Stage::Led;
                }
            }
            Stage::Led => {
                if self.mcu_room() < 4 {
                    return;
                }
                self.mcu(Cmd::Ext(m::EXT_RADIO_ON_OFF_CTRL), &[1, 0, 0, 0], false);
                self.mcu(Cmd::Ext(m::EXT_RADIO_ON_OFF_CTRL), &[2, 0, 0, 0], false);
                // mac80211 `configure_filter`: MT7921_FILTER_ENABLE 만
                let mut b = [0u8; 68];
                let n = m::rx_filter_req(&mut b, 1 << 31, 0, 0);
                self.mcu(Cmd::Ce(m::CE_SET_RX_FILTER), &b[..n], false);
                self.stage = Stage::AddDev;
            }
            Stage::AddDev => {
                let mut b = [0u8; 16];
                let mac = self.mac;
                let n = m::dev_info_req(&mut b, &mac, true);
                if self.mcu(Cmd::Uni(m::UNI_DEV_INFO_UPDATE), &b[..n], true) {
                    self.sub = 0;
                    self.stage = Stage::AddBss;
                }
            }
            Stage::AddBss => {
                if self.sub == 0 {
                    if self.last_r != 0 {
                        dnote!(self.bus, "MT.vif res=fail step=dev status={}", self.last_r);
                        self.fail(FAIL_MCU, "dev_info");
                        return;
                    }
                    let mut b = [0u8; 40];
                    let n = m::bss_dev_req(&mut b, true);
                    if self.mcu(Cmd::Uni(m::UNI_BSS_INFO_UPDATE), &b[..n], true) {
                        self.sub = 1;
                    }
                    return;
                }
                if self.last_r != 0 {
                    dnote!(self.bus, "MT.vif res=fail step=bss status={}", self.last_r);
                    self.fail(FAIL_MCU, "bss_info");
                    return;
                }
                self.wtbl_update(u32::from(m::OWN_WCID), m::WTBL_UPDATE_ADM_COUNT_CLEAR);
                self.stage = Stage::Done;
                self.state = DevState::Ready;
                dnote!(self.bus, "MT.chip res=ok mode=live chunks={}", self.fw_chunks);
            }
            Stage::Done => {}
        }
    }

    /// 리눅스 `mt792xe_mcu_fw_pmctrl`: SET_OWN 쓰고 OWN_SYNC 가 4 가 되길 50 ms, 10 번까지
    fn st_fw_own(&mut self) {
        if self.sub == 0 {
            // 파일을 먼저 본다 (리눅스는 세마포어 뒤에 읽지만 여기서는 미리 걸러 칩을 덜 건드린다)
            let (Some(p), Some(r)) = (m::patch_info(self.files.patch), m::ram_info(self.files.ram)) else {
                dnote!(self.bus, "MT.fw res=fail why=bad_file patch={} ram={}", self.files.patch.len(), self.files.ram.len());
                self.fail(FAIL_FWFILE, "file");
                return;
            };
            self.pinfo = p;
            self.rinfo = r;
            self.wr(m::CONN_ON_LPCTL, m::LPCR_SET_OWN);
            self.set_deadline(50);
            self.sub = 1;
            return;
        }
        if self.rr(m::CONN_ON_LPCTL) & m::LPCR_OWN_SYNC == m::LPCR_OWN_SYNC {
            dnote!(self.bus, "MT.own res=ok side=fw tries={}", self.tries + 1);
            self.tries = 0;
            self.sub = 0;
            self.wr(m::CONN_ON_LPCTL, m::LPCR_CLR_OWN);
            self.set_deadline(50);
            self.stage = Stage::DrvOwn;
        } else if self.past_deadline() {
            self.tries += 1;
            if self.tries >= 10 {
                self.fail(FAIL_FW_OWN, "own_sync");
                return;
            }
            self.wr(m::CONN_ON_LPCTL, m::LPCR_SET_OWN);
            self.set_deadline(50);
        }
    }

    /// 리눅스 `__mt792xe_mcu_drv_pmctrl`: CLR_OWN 쓰고 OWN_SYNC 가 0 이 되길 50 ms, 10 번까지
    fn st_drv_own(&mut self) {
        if self.rr(m::CONN_ON_LPCTL) & m::LPCR_OWN_SYNC == 0 {
            dnote!(self.bus, "MT.own res=ok side=drv tries={}", self.tries + 1);
            self.tries = 0;
            self.stage = Stage::ChipId;
        } else if self.past_deadline() {
            self.tries += 1;
            if self.tries >= 10 {
                self.fail(FAIL_DRV_OWN, "own_sync");
                return;
            }
            self.wr(m::CONN_ON_LPCTL, m::LPCR_CLR_OWN);
            self.set_deadline(50);
        }
    }

    /// 리눅스 `mt7921_dma_init` 의 링 만들기 + `mt792x_dma_enable` + `__mt7921_init_hardware` 앞부분
    fn st_dma_rings(&mut self) {
        if self.bus.dma_size() < DMA_NEED {
            self.fail(FAIL_DMA, "dma_small");
            return;
        }
        // 리눅스 `mt7921_dma_init`: 데이터 링 0 → MCU 명령 링(17, MT7902 는 15) → 펌웨어 링 16 → 수신 0 → (WA 4, MT7902 는 없음) → 데이터 2
        // (이 드라이버는 수신 링을 0·2·4 차례로 만든다 — 링마다 레지스터가 따로라 차례는 상관없다)
        let Layout { mcu: r_mcu, rx: rx_rings, pf_rx, pf_tx } = layout(self.chip.kind);
        self.ring_reset(&R_TX0, false);
        self.wr(m::tx_ext_ctrl(0), 0x4);
        self.ring_reset(&r_mcu, false);
        self.ring_reset(&R_FW, false);
        for r in rx_rings {
            self.ring_reset(r, true);
        }
        (self.tx_head, self.fw_head, self.mcu_head, self.rx_tail) = (0, 0, 0, [0; 3]);
        self.tok_used = [false; TOKENS];
        // 미리 가져오기 (리눅스 `mt792x_dma_prefetch` — MT7921·MT7922 는 같은 표, MT7902 는 따로)
        for &(n, b) in pf_rx {
            self.wr(m::rx_ext_ctrl(n), m::prefetch(b, 4));
        }
        for &(n, b) in pf_tx {
            self.wr(m::tx_ext_ctrl(n), m::prefetch(b, 4));
        }
        self.wr(m::RST_DTX_PTR, !0);
        self.wr(m::PRI_DLY_INT_CFG0, 0);
        self.set(
            m::GLO_CFG,
            m::GLO_TX_WB_DDONE | m::GLO_FIFO_LITTLE_ENDIAN | m::GLO_CLK_GAT_DIS | m::GLO_OMIT_TX_INFO | (3 << 4) | m::GLO_FIFO_DIS_CHECK | m::GLO_RX_WB_DDONE | m::GLO_CHAIN_EN | m::GLO_OMIT_RX_INFO_PFET2,
        );
        self.set(m::GLO_CFG, m::GLO_TX_DMA_EN | m::GLO_RX_DMA_EN);
        self.set(m::WFDMA_DUMMY_CR, m::WFDMA_NEED_REINIT);
        // 리눅스는 여기서 링 끼어들기를 켠다 — UEFI 에는 끼어들기 처리기가 없어 HOST_INT_ENA 는 0 으로 두고 링을 들여다본다
        self.set(m::MCU2HOST_SW_INT_ENA, m::MCU_CMD_WAKE_RX_PCIE);
        dnote!(self.bus, "MT.dma res=ok tx={} rx={}/{} need={}", TX_N, rx_rings[0].n, RXD_N, DMA_NEED);
        // `__mt7921_init_hardware`: SWDEF 보통 모드 → `mt7921e_mcu_init`: L1 창으로 드라이버 소유
        self.wr(m::SWDEF_MODE, 0);
        self.wr(m::TOP_LPCR_HOST_BAND0, m::TOP_LPCR_DRV_OWN);
        self.set_deadline(500);
        self.stage = Stage::DrvOwnL1;
    }

    /// 펌웨어 덩어리 조각 보내기 (`poll` 한 번에 [`FW_CHUNKS_PER_POLL`] 개까지). 덩어리를 다 보냈으면 참.
    fn fw_data(&mut self, data: &'a [u8], patch: bool) -> bool {
        let s = if patch { self.pinfo.segs[self.fseg] } else { self.rinfo.segs[self.fseg] };
        while self.chunks_last_step < FW_CHUNKS_PER_POLL && self.foff < s.len {
            let n = (s.len - self.foff).min(FW_SLOT);
            let a = s.off + self.foff;
            let Some(d) = data.get(a..a + n) else {
                self.fail(if patch { FAIL_PATCH } else { FAIL_RAM }, "short_file");
                return false;
            };
            if !self.scatter(d) {
                return false; // 링이 가득 — 다음 걸음에
            }
            self.foff += n;
            self.chunks_last_step += 1;
        }
        self.foff >= s.len
    }

    /// 리눅스 `mt7921_mac_init` (한 걸음에 WTBL 한 칸): 최대 수신 길이·A-MSDU 풀기 → WTBL 20 칸 지우기 → 밴드 0·1
    fn st_mac_init(&mut self) {
        let k = self.sub;
        if k == 0 {
            self.rmw(m::MDP_DCR1, m::MDP_DCR1_MAX_RX_LEN, 1536 << 3);
            self.set(m::MDP_DCR0, m::MDP_DCR0_DAMSDU_EN);
            // 리눅스는 여기서 RX_HDR_TRANS_EN 도 켠다 — 이 드라이버는 802.11 머리 그대로 받아 소프트웨어로 풀므로 켜지 않는다
        } else if k <= m::WTBL_SIZE {
            if !self.wtbl_update(k - 1, m::WTBL_UPDATE_ADM_COUNT_CLEAR) {
                dnote!(self.bus, "MT.mac res=warn why=wtbl_busy idx={}", k - 1);
            }
        } else if k <= m::WTBL_SIZE + 2 {
            let b = k - m::WTBL_SIZE - 1;
            self.rmw(m::tmac_ctcr0(b), m::TMAC_CTCR0_REFTIME, 0x3f);
            self.set(m::tmac_ctcr0(b), m::TMAC_CTCR0_VHT_SMPDU_EN | m::TMAC_CTCR0_DDLMT_EN);
            self.set(m::rmac_mib_time0(b), m::RMAC_MIB_RXTIME_EN);
            self.set(m::rmac_mib_airtime0(b), m::RMAC_MIB_RXTIME_EN);
            self.set(m::mib_scr1(b), m::MIB_TXDUR_EN);
            self.set(m::mib_scr1(b), m::MIB_RXDUR_EN);
            self.rmw(m::dma_dcr0(b), m::DMA_DCR0_MAX_RX_LEN, 1536 << 3);
            self.clr(m::dma_dcr0(b), m::DMA_DCR0_RXD_G5_EN);
            self.rmw(m::wtbloff_rscr(b), m::RSCR_RCPI_MODE | m::RSCR_RCPI_PARAM, 3 << 24);
        } else {
            dnote!(self.bus, "MT.mac res=ok wtbl={}", m::WTBL_SIZE);
            self.stage = Stage::RtsThresh;
            return;
        }
        self.sub += 1;
    }

    // ------------------------------------------------------------ 수신
    /// 수신 링들(MT7921·MT7922 셋, MT7902 둘)을 들여다보고 쌓인 묶음을 처리한다 (한 번에 [`RX_BUDGET`] 개까지)
    fn rx_poll(&mut self, now: u32) {
        let mut budget = RX_BUDGET;
        let rings: &'static [Ring] = self.rx_rings;
        for (ri, r) in rings.iter().enumerate() {
            while budget > 0 {
                let t = self.rx_tail[ri];
                let da = r.desc + t as usize * 16;
                let mut d = [0u8; 16];
                self.bus.dma_read(da, &mut d);
                let ctrl = m::le32(&d[4..]);
                if ctrl & m::DMA_DONE == 0 {
                    break;
                }
                budget -= 1;
                let len = ((ctrl & m::DMA_SD_LEN0) >> m::DMA_SD_LEN0_SHIFT) as usize;
                if ctrl & m::DMA_LAST_SEC0 == 0 || !(8..=RX_BUF).contains(&len) {
                    self.rx_bad += 1; // 여러 칸에 걸친 것·이상한 길이는 버린다
                } else {
                    self.bus.dma_read(r.buf + t as usize * r.bsz, &mut self.scr[..len]);
                    self.rx_packet(now, len);
                }
                // 칸을 칩에 돌려준다 (리눅스: 새 버퍼 + ctrl = 길이, CPU 자리 = 방금 비운 칸)
                let pa = self.bus.dma_addr(r.buf + t as usize * r.bsz);
                self.bus.dma_write(da, &m::desc(pa, (r.bsz as u32) << m::DMA_SD_LEN0_SHIFT));
                self.bus.fence();
                self.bus.w32(r.reg + 8, t);
                self.rx_tail[ri] = (t + 1) % r.n;
            }
        }
    }

    /// 수신 묶음 하나 (`self.scr[..len]`) — 종류로 가른다 (리눅스 `mt7921_queue_rx_skb`)
    fn rx_packet(&mut self, now: u32, len: usize) {
        let rxd0 = m::le32(&self.scr[0..]);
        // 머리에 적힌 길이가 더 짧으면 그것을 쓴다
        let blen = (rxd0 & 0xffff) as usize;
        let len = if blen >= 8 && blen < len { blen } else { len };
        match m::pkt_type(rxd0) {
            m::PKT_TYPE_TXRX_NOTIFY => self.tx_free(now, len),
            m::PKT_TYPE_RX_EVENT => self.rx_event(now, len),
            m::PKT_TYPE_NORMAL => {
                self.rx_frames += 1;
                match m::parse_rxd(&self.scr[..len]) {
                    Some(i) if !i.hdr_trans && !i.amsdu && i.off + 10 <= len => self.rx_frame(now, &i, len),
                    _ => self.rx_bad += 1,
                }
            }
            _ => {} // TXS 등
        }
    }

    /// 송신 끝 알림 (리눅스 `mt7921_mac_tx_free`): 토큰을 돌려받는다
    fn tx_free(&mut self, _now: u32, len: usize) {
        let ctrl = u16::from_le_bytes([self.scr[2], self.scr[3]]);
        let mut count = usize::from(ctrl & 0x3ff);
        let mut i = 0;
        while i < count {
            let o = 8 + 4 * i;
            if o + 4 > len {
                break;
            }
            let info = m::le32(&self.scr[o..]);
            i += 1;
            if info & (1 << 31) != 0 {
                count += 1; // 새 wcid 짝: 리눅스처럼 셈을 하나 늘린다
                continue;
            }
            let id = ((info >> 16) & 0x7fff) as usize;
            if id < TOKENS && self.tok_used[id] {
                self.tok_used[id] = false;
                self.tx_freed += 1;
            }
        }
    }

    /// 펌웨어 이벤트 (리눅스 `mt7921_mcu_rx_event`)
    fn rx_event(&mut self, now: u32, len: usize) {
        self.rx_events += 1;
        let Some(e) = m::evt_hdr(&self.scr[..len]) else { return };
        if m::evt_unsolicited(&e) {
            if e.option & m::UNI_UNSOLICITED != 0 {
                if e.eid == m::UNI_EVT_ROC && len >= m::EVT_HDR + 4 + 20 {
                    // ROC 허락 (리눅스 `mt7921_mcu_uni_roc_event`: tlv + 4 자리)
                    let g = m::EVT_HDR + 4;
                    let tag = u16::from_le_bytes([self.scr[g], self.scr[g + 1]]);
                    let ms = m::le32(&self.scr[g + 16..]);
                    if tag == 0 {
                        self.roc_granted = true;
                        self.roc_until = now.wrapping_add(ms.max(1));
                    }
                }
                return;
            }
            match e.eid {
                m::EVT_SCAN_DONE if self.scan_active => self.scan_pass_done(now),
                m::EVT_BSS_BEACON_LOSS if self.linked => {
                    dnote!(self.bus, "MT.link res=down why=fw_beacon_loss");
                    self.lost = true;
                }
                _ => {}
            }
            return;
        }
        let Some(mut p) = self.pend else { return };
        if p.seq != e.seq || p.res.is_some() {
            return; // 기다리는 것이 아님 (리눅스 -EAGAIN)
        }
        let Some(r) = m::evt_result(p.cmd, &self.scr[..len]) else { return };
        if p.cmd == Cmd::Ce(m::CE_GET_NIC_CAPAB) {
            let (mac, nss) = m::parse_nic_cap(&self.scr[..len]);
            if let Some(a) = mac {
                self.mac = a;
            }
            if let Some(n) = nss
                && (1..=4).contains(&n)
            {
                self.nss = n;
            }
        }
        p.res = Some(r);
        self.pend = Some(p);
    }

    /// 일반 802.11 프레임 (`self.scr[i.off..len]`)
    fn rx_frame(&mut self, now: u32, i: &m::RxInfo, len: usize) {
        let off = i.off;
        let flen = len - off;
        let f0 = self.scr[off];
        let ty = (f0 >> 2) & 3;
        let st = (f0 >> 4) & 15;
        if ty == 0 && (st == 8 || st == 5) && flen >= 36 {
            // 비콘·프로브 응답: 공유기 목록
            let f = &self.scr[off..len];
            if st == 8 && self.linked && f[16..22] == self.tgt.bssid {
                self.last_bcn = now;
                self.saw_bcn = true;
            }
            let freq = dot11::chan_freq(u32::from(i.chan));
            if let Some(mut ap) = dot11::parse_beacon(f, freq, i.rssi) {
                if ap.chan == 0 {
                    ap.chan = u32::from(i.chan);
                }
                if ap.chan >= 1 && ap.chan < 14 {
                    self.aps.add(&ap);
                }
            }
            return;
        }
        if !self.listen || (ty == 0 && st == 4) || flen < 24 {
            return;
        }
        let a1 = &self.scr[off + 4..off + 10];
        let ok_dest = if a1[0] & 1 != 0 { self.bcq } else { a1 == self.mac };
        if !ok_dest {
            return;
        }
        if ty == 0 {
            // 인증·결합 응답·해제 (이 공유기가 보낸 것만)
            if flen < 26 || self.scr[off + 10..off + 16] != self.tgt.bssid {
                return;
            }
            let d = &self.scr[off..len];
            match f0 {
                0xB0 if flen >= 30 => self.auth_status = Some(u16::from(d[28]) | u16::from(d[29]) << 8),
                0x10 if flen >= 30 => self.assoc_status = Some((u16::from(d[26]) | u16::from(d[27]) << 8, (u16::from(d[28]) | u16::from(d[29]) << 8) & 0x3FFF)),
                0xC0 | 0xA0 => {
                    self.deauthed = true;
                    if self.linked {
                        dnote!(self.bus, "MT.link res=down why=deauth");
                        self.lost = true;
                    }
                }
                _ => {}
            }
        } else if ty == 2 {
            self.rx_data(off, flen, i.decrypted);
        }
    }

    /// 받은 데이터 프레임 → (복호) → 이더넷 프레임으로 줄에 넣는다 (rtw 와 같은 규칙)
    fn rx_data(&mut self, off: usize, flen: usize, hw_dec: bool) {
        let f = &self.scr[off..off + flen];
        let hl = 24 + if f[0] & 0x80 != 0 { 2 } else { 0 };
        if flen < hl + 8 || f[1] & 3 != 2 || (f[0] >> 4) & 4 != 0 || f[10..16] != self.tgt.bssid {
            return; // 짧음·FromDS 아님·데이터 없음(널)·다른 BSSID
        }
        let body = &f[hl..];
        let protected = f[1] & 0x40 != 0;
        let mc = f[4] & 1 != 0;
        let plen = if protected && !hw_dec {
            if mc {
                if self.grp_tkip {
                    match wpa::tkip_decrypt(&self.gtk_raw, &f[..hl], body, &mut self.plain) {
                        Ok(n) => n,
                        Err(_) => return,
                    }
                } else {
                    let Some(k) = self.gtk.as_ref() else { return };
                    match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                        Some((n, _)) => n,
                        None => return,
                    }
                }
            } else {
                let Some(k) = self.tk.as_ref() else { return };
                match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                    Some((n, _)) => n,
                    None => return,
                }
            }
        } else {
            // 평문 (또는 칩이 이미 푼 것 — 키를 칩에 넣지 않으므로 보통은 없다)
            if body.len() > self.plain.len() || (hw_dec && self.tk.is_none()) {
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
        if !protected && !hw_dec && self.tk.is_some() && !eapol {
            return;
        }
        if f[16..22] == self.mac {
            return; // 내가 보낸 방송이 되돌아온 것
        }
        let n = plen - 8 + 14;
        let next = (self.rxq_head + 1) % RXQ;
        if next == self.rxq_tail || n > RXQ_BYTES {
            return;
        }
        let slot = &mut self.rxq[self.rxq_head];
        slot[0..6].copy_from_slice(&f[4..10]);
        slot[6..12].copy_from_slice(&f[16..22]);
        slot[12..14].copy_from_slice(&et);
        slot[14..n].copy_from_slice(&pl[8..]);
        self.rxq_len[self.rxq_head] = n as u16;
        self.rxq_head = next;
    }

    // ------------------------------------------------------------ 송신
    /// 오래 안 돌아온 토큰 거두기 (송신 끝 알림을 놓쳤을 때 링이 영영 막히지 않게)
    fn tok_reclaim(&mut self, now: u32) {
        for i in 0..TOKENS {
            if self.tok_used[i] && now.wrapping_sub(self.tok_t[i]) > TOKEN_STALE_MS {
                self.tok_used[i] = false;
            }
        }
    }

    /// 802.11 프레임 하나를 데이터 링(0)에 올린다 (리눅스 `mt7921e_tx_prepare_skb`: TXWI 64 바이트만 서술자에, 프레임은 TXP 가 가리킨다)
    fn tx_frame(&mut self, q_idx: u32, fr: &[u8], rate: u32) -> bool {
        if fr.len() < 24 || fr.len() > TX_SLOT - m::TXWI_SIZE {
            return false;
        }
        let Some(tok) = self.tok_used.iter().position(|u| !*u) else { return false };
        let mut head = self.tx_head;
        if !self.tx_room(&R_TX0, head) {
            return false;
        }
        let slot = R_TX0.buf + tok * TX_SLOT;
        let fpa = self.bus.dma_addr(slot + m::TXWI_SIZE);
        let mut w = [0u8; m::TXWI_SIZE];
        m::build_txwi(&mut w, fr, q_idx, m::AP_WCID, tok as u16, fpa, rate);
        if self.nss != 2 {
            // 한 경로 칩(MT7902 등)은 SPE_IDX 가 24 가 아니다 — 2x2 는 build_txwi 의 값 그대로
            m::txwi_set_spe(&mut w, m::spe_idx(self.nss));
        }
        self.bus.dma_write(slot, &w);
        self.bus.dma_write(slot + m::TXWI_SIZE, fr);
        self.tok_used[tok] = true;
        self.tok_t[tok] = self.bus.ms();
        let pa = self.bus.dma_addr(slot);
        self.tx_kick(&R_TX0, &mut head, pa, m::TXWI_SIZE);
        self.tx_head = head;
        true
    }

    /// 관리 프레임 (VO 큐, CCK 1M — 리눅스: 가장 낮은 기본 속도)
    fn tx_mgmt(&mut self, fr: &[u8]) -> bool {
        self.tx_frame(m::LMAC_AC03, fr, m::RATE_CCK1)
    }

    /// 데이터 프레임 (이더넷 → 802.11, 짝 키가 있으면 CCMP).
    /// EAPOL 은 리눅스처럼 VO 큐·가장 낮은 속도. 나머지 데이터는 BE 큐에 **OFDM 6M 고정** — 리눅스는 펌웨어 속도 조절(STA_REC RA)을 쓰지만,
    /// 첫 실기 전이라 속도 조절이 어긋나도 통하도록 rtw 와 같은 고정 속도로 둔다.
    fn tx_data(&mut self, eth: &[u8]) -> bool {
        let mut fr = [0u8; 1800];
        let n = dot11::eth_to_data(eth, &self.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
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
            let k2 = wpa::ccmp_encrypt(k, &fr[..24], &pn, 0, &fr[24..n], &mut out[24..]);
            self.txpn = pn;
            total = 24 + k2;
        } else {
            out[..n].copy_from_slice(&fr[..n]);
            total = n;
        }
        if eapol { self.tx_frame(m::LMAC_AC03, &out[..total], m::RATE_CCK1) } else { self.tx_frame(m::LMAC_AC01, &out[..total], m::RATE_OFDM6) }
    }

    // ------------------------------------------------------------ 스캔 (펌웨어 하드웨어 스캔)
    fn scan_send(&mut self, now: u32) -> bool {
        self.scan_seq = (self.scan_seq + 1) & 0x7f;
        let mut b = [0u8; m::SCAN_REQ_LEN];
        let n = m::scan_req(&mut b, self.scan_seq, &m::SCAN_IES);
        if n == 0 || !self.mcu(Cmd::Ce(m::CE_START_HW_SCAN), &b[..n], false) {
            return false;
        }
        self.scan_deadline = now.wrapping_add(SCAN_PASS_MS);
        true
    }

    fn scan_pass_done(&mut self, now: u32) {
        self.scan_pass += 1;
        if self.scan_pass < SCAN_PASSES && self.scan_send(now) {
            return;
        }
        self.scan_active = false;
        dnote!(self.bus, "MT.scan res=ok aps={} passes={}", self.aps.len(), self.scan_pass);
        #[cfg(any(feature = "diag", test))]
        for i in 0..self.aps.len() {
            if let Some(a) = self.aps.get(i).copied() {
                // SSID 는 남기지 않는다(개인 정보) — 채널·보안·세기만
                dnote!(self.bus, "MT.ap ch={} sec={} rssi={}", a.chan, a.sec, a.rssi);
            }
        }
    }

    fn scan_poll(&mut self, now: u32) {
        if self.scan_active && (now.wrapping_sub(self.scan_deadline) as i32) >= 0 {
            // SCAN_DONE 이 안 옴: 취소하고 다음으로 (리눅스 `mt76_connac_mcu_cancel_hw_scan`)
            dnote!(self.bus, "MT.scan res=warn why=no_scan_done pass={}", self.scan_pass);
            let s = self.scan_seq;
            self.mcu(Cmd::Ce(m::CE_CANCEL_HW_SCAN), &[s, 0, 0, 0], false);
            self.scan_pass_done(now);
        }
    }

    // ------------------------------------------------------------ 접속
    fn sta_rec_ap(&mut self, state: u8, newly: bool) -> bool {
        let rcpi = (2 * self.tgt.rssi + 220).clamp(0, 220) as u8;
        let s = m::StaRec { wcid: m::AP_WCID, is_ap: true, enable: true, state, newly, peer: self.tgt.bssid, aid: self.aid, rcpi, basic_rates: 0xf };
        let mut b = [0u8; 160];
        let n = m::sta_rec_req(&mut b, &s);
        n != 0 && self.mcu(Cmd::Uni(m::UNI_STA_REC_UPDATE), &b[..n], true)
    }

    fn roc_abort(&mut self) {
        if self.roc_held {
            let mut b = [0u8; 16];
            let n = m::roc_abort_req(&mut b, self.roc_token);
            self.mcu(Cmd::Uni(m::UNI_ROC), &b[..n], false);
            self.roc_held = false;
        }
    }

    fn cx_fail(&mut self, code: i32, stage: &str) {
        dnote!(self.bus, "MT.conn res=fail stage={} code={}", stage, code);
        let _ = stage;
        self.roc_abort();
        self.cx = Cx::Failed(code);
    }

    fn cx_poll(&mut self, now: u32) {
        if matches!(self.cx, Cx::Idle | Cx::Done | Cx::Failed(_)) {
            return;
        }
        match self.gate(now) {
            Gate::Go => {}
            Gate::Wait => return,
            Gate::Timeout(c) => {
                dnote!(self.bus, "MT.cmd res=fail cmd={:?} why=timeout", c);
                self.cx_fail(3, "mcu");
                return;
            }
        }
        match self.cx {
            Cx::StaAdd => {
                if self.last_r != 0 {
                    self.cx_fail(4, "sta_rec");
                    return;
                }
                // 리눅스 `mgd_prepare_tx` → `mt7921_set_roc` (JOIN)
                self.roc_token = self.roc_token.wrapping_add(1);
                self.roc_granted = false;
                let mut b = [0u8; 28];
                let n = m::roc_acquire_req(&mut b, self.tgt.chan as u8, self.roc_token, ROC_MS);
                if self.mcu(Cmd::Uni(m::UNI_ROC), &b[..n], false) {
                    self.roc_held = true;
                    self.cx = Cx::Roc(now);
                }
            }
            Cx::Roc(t0) => {
                if self.roc_granted {
                    dnote!(self.bus, "MT.roc res=ok ch={}", self.tgt.chan);
                    self.cx = Cx::Auth(0, 0);
                } else if now.wrapping_sub(t0) > ROC_WAIT_MS {
                    // 리눅스: 허락이 없으면 놓고 그래도 인증을 보낸다 (`mgd_prepare_tx` 는 실패를 돌려주지 않는다)
                    dnote!(self.bus, "MT.roc res=timeout ch={}", self.tgt.chan);
                    self.roc_abort();
                    self.cx = Cx::Auth(0, 0);
                }
            }
            Cx::Auth(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 40];
                    let n = dot11::build_auth(&mut fr, &self.tgt.bssid, &self.mac);
                    self.auth_status = None;
                    self.deauthed = false;
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.cx = Cx::Auth(tr, now.max(1));
                    return;
                }
                if let Some(s) = self.auth_status {
                    dnote!(self.bus, "MT.auth try={} status={:04x}", tr, s);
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
                    self.cx_fail(1, "auth");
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
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.cx = Cx::Assoc(tr, now.max(1));
                    return;
                }
                if let Some((s, aid)) = self.assoc_status {
                    dnote!(self.bus, "MT.assoc try={} status={:04x} aid={:04x}", tr, s, aid);
                    if s == 0 {
                        self.aid = aid;
                        self.cx = Cx::Bss(0);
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
                    self.cx_fail(2, "assoc");
                }
            }
            Cx::Bss(k) => self.cx_bss(k, now),
            Cx::Idle | Cx::Done | Cx::Failed(_) => {}
        }
    }

    /// 결합 뒤 (리눅스 `mt7921_mac_sta_event(ASSOC)` → `bss_info_changed(ASSOC)`):
    /// 0 BSS 기본+QoS → 1 RLM(채널) → 2 WTBL 지우기 + STA_REC(공유기, ASSOC) → 3 STA_REC(우리, ASSOC) → 끝
    fn cx_bss(&mut self, k: u8, now: u32) {
        if k > 0 && k != 1 && self.last_r != 0 {
            dnote!(self.bus, "MT.bss res=fail step={} status={}", k, self.last_r);
            self.cx_fail(4, "bss");
            return;
        }
        let mut b = [0u8; 160];
        let ok = match k {
            0 => {
                let bssid = self.tgt.bssid;
                let n = m::bss_assoc_req(&mut b, &bssid, true, 100, 1, false);
                self.mcu(Cmd::Uni(m::UNI_BSS_INFO_UPDATE), &b[..n], true)
            }
            1 => {
                if self.last_r != 0 {
                    dnote!(self.bus, "MT.bss res=fail step=0 status={}", self.last_r);
                    self.cx_fail(4, "bss");
                    return;
                }
                let n = m::bss_rlm_req(&mut b, self.tgt.chan as u8, self.nss);
                self.mcu(Cmd::Uni(m::UNI_BSS_INFO_UPDATE), &b[..n], true)
            }
            2 => {
                self.wtbl_update(u32::from(m::AP_WCID), m::WTBL_UPDATE_ADM_COUNT_CLEAR);
                self.sta_rec_ap(2, false)
            }
            3 => {
                let s = m::StaRec { wcid: m::OWN_WCID, is_ap: false, enable: true, state: 2, newly: true, peer: self.tgt.bssid, aid: self.aid, rcpi: 0, basic_rates: 0 };
                let n = m::sta_rec_req(&mut b, &s);
                n != 0 && self.mcu(Cmd::Uni(m::UNI_STA_REC_UPDATE), &b[..n], true)
            }
            _ => {
                dnote!(self.bus, "MT.conn res=ok ch={} aid={}", self.tgt.chan, self.aid);
                self.linked = true;
                self.lost = false;
                self.saw_bcn = false;
                self.last_bcn = now;
                self.cx = Cx::Done;
                return;
            }
        };
        if ok {
            self.cx = Cx::Bss(k + 1);
        }
    }
}

impl<B: Bus> WifiDev for Mt7921<'_, B> {
    fn name(&self) -> &'static str {
        self.chip.name
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn poll(&mut self, _now: u32) {
        let now = self.bus.ms(); // 칩 드라이버 안의 시간은 항상 `Bus::ms`
        match self.state {
            DevState::Off => {}
            DevState::Starting => {
                if (now.wrapping_sub(self.wake) as i32) >= 0 {
                    self.init_step();
                }
            }
            DevState::Ready => {
                self.rx_poll(now);
                self.tok_reclaim(now);
                self.scan_poll(now);
                self.cx_poll(now);
                if self.roc_held && self.roc_granted && (now.wrapping_sub(self.roc_until) as i32) >= 0 && matches!(self.cx, Cx::Done) {
                    // 리눅스 `roc_timer`: 시간이 다 되면 놓는다
                    self.roc_abort();
                }
                if self.linked && !self.lost && self.saw_bcn && now.wrapping_sub(self.last_bcn) > BEACON_LOSS_MS {
                    dnote!(self.bus, "MT.link res=down why=no_beacon");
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
        if self.state != DevState::Ready || self.scan_active || self.linked || !matches!(self.cx, Cx::Idle | Cx::Failed(_)) {
            return false;
        }
        self.aps.clear();
        self.scan_pass = 0;
        let now = self.bus.ms();
        if !self.scan_send(now) {
            return false;
        }
        self.scan_active = true;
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
        if self.scan_active {
            let s = self.scan_seq;
            self.mcu(Cmd::Ce(m::CE_CANCEL_HW_SCAN), &[s, 0, 0, 0], false);
            self.scan_active = false;
        }
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        self.tk = None;
        self.gtk = None;
        self.bcq = false;
        self.grp_tkip = false;
        self.txpn = [0; 6];
        self.port_open = false;
        self.linked = false;
        self.lost = false;
        self.aid = 0;
        self.rxq_head = 0;
        self.rxq_tail = 0;
        self.pend = None;
        // 리눅스 `mt7921_mac_sta_add`: WTBL 지우기 + STA_REC(공유기, NONE)
        self.wtbl_update(u32::from(m::AP_WCID), m::WTBL_UPDATE_ADM_COUNT_CLEAR);
        if !self.sta_rec_ap(0, true) {
            return false;
        }
        self.listen = true;
        self.cx = Cx::StaAdd;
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
            self.txpn = [0; 6];
        } else if k.cipher_ccmp {
            self.gtk = Some(Aes128::new(&raw));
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
        if open {
            // 리눅스 `mt7921_mac_sta_event(AUTHORIZE)`: JOIN ROC 를 놓는다
            self.roc_abort();
        }
    }

    fn disassoc(&mut self) {
        if self.state == DevState::Ready && (self.cx == Cx::Done || self.linked) {
            let mut fr = [0u8; 26];
            fr[0] = 0xC0;
            fr[4..10].copy_from_slice(&self.tgt.bssid);
            fr[10..16].copy_from_slice(&self.mac);
            fr[16..22].copy_from_slice(&self.tgt.bssid);
            fr[24] = 3; // 이유: 떠남
            let _ = self.tx_mgmt(&fr);
            // 리눅스 `sta_remove` (STA_REC 끔) + BSS 끊음 — 응답은 기다리지 않는다
            let s = m::StaRec { wcid: m::AP_WCID, is_ap: true, enable: false, state: 0, newly: false, peer: self.tgt.bssid, aid: 0, rcpi: 0, basic_rates: 0 };
            let mut b = [0u8; 160];
            let n = m::sta_rec_req(&mut b, &s);
            self.mcu(Cmd::Uni(m::UNI_STA_REC_UPDATE), &b[..n], false);
            let bssid = self.tgt.bssid;
            let n = m::bss_assoc_req(&mut b, &bssid, false, 100, 1, false);
            self.mcu(Cmd::Uni(m::UNI_BSS_INFO_UPDATE), &b[..n], false);
        }
        self.roc_abort();
        self.pend = None;
        self.cx = Cx::Idle;
        self.listen = false;
        self.linked = false;
        self.lost = false;
        self.port_open = false;
        self.tk = None;
        self.gtk = None;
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

#[cfg(test)]
#[path = "mt7921_tests.rs"]
mod tests;

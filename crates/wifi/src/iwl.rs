// made in Kim.T.W. 수정일 : 2026-12-19
//! 인텔 무선랜 드라이버 — 22000 집안 **AX200** (PCI 8086:2723, 떨어진 카드 "cc-a0" + Hr 라디오) · **AX201** (CNVi Qu/QuZ: 칩셋 안 MAC + Hr 라디오),
//! AX210 집안 **AX210** (8086:2725, 떨어진 카드 "ty" + Gf) · **AX211** (CNVi "so" 51F0·54F0·7A70·51F1·7AF0·7F70, 메테오 레이크 "ma" 7E40 + Gf).
//! 리눅스 iwlwifi (`pcie/trans*.c`·`pcie/ctxt-info.c`·`pcie/ctxt-info-v2.c`·`fw/pnvm.c`·`pcie/rx.c`·`pcie/tx-gen2.c`·`mvm/*.c`) 의 순서와 값을 옮겼다
//! (SPDX GPL-2.0 OR BSD-3-Clause, Copyright Intel Corporation · Intel Mobile Communications GmbH · Intel Deutschland GmbH, THIRD-PARTY-NOTICES 참조).
//! 실제 칩으로는 **아직 시험 전**이다.
//! 7000 집안 **AC 3165·7265D** 는 칩 표([`CHIPS`])에만 있고 드라이버는 [`crate::iwl7`] 이다 (1세대 전송이라 이 파일로는 켜지 않는다).
//!
//! 하드웨어는 [`Bus`] 뒤에 있다(BAR0 레지스터·DMA 영역·시계). 켜기부터 접속까지 전부 `poll` 이 조금씩 진행하고, 리눅스의 "기다리기"는 모두
//! 시계로 재는 마감이다. 한 번의 `poll` 은 길어야 몇 ms 만 막는다 (펌웨어 1.4 MB 는 `poll` 한 번에 조각 [`FW_SECS_PER_POLL`] 개씩 DMA 로 옮긴다).
//! 끼어들기(인터럽트)는 켜지 않고 `CSR_INT` 와 수신 상태 자리(rb_stts)를 들여다본다.
//!
//! 켜는 순서 (리눅스 `iwl_pci_probe` → `iwl_trans_pcie_start_hw` → `iwl_trans_pcie_gen2_start_fw` → `iwl_run_unified_mvm_ucode` → `iwl_mvm_up`):
//! HW_REV → 카드 준비(PCI_OWN) → NIC 켜기 → RF 번호 → **펌웨어 고르기**(HW_REV 종류·단계 + RF 번호) → 지속 비트 지우기 → SW 리셋 →
//! (AX201: 전원 묶기 강제) → APM 켜기 → 카드 준비 · 인터럽트 지우기 · APM · NIC 설정 · 그림자 레지스터 → 수신 링(빈 버퍼 120 개) · 명령 큐 →
//! 펌웨어 조각을 DMA 로 (LMAC·UMAC·페이징) → 문맥 정보 → `CSR_CTXT_INFO_BA` → LTR (AX200: CSR, AX201: PRPH) → `UREG_CPU_INIT_RUN` →
//! ALIVE 끼어들기 비트 → 수신 쓰기 자리 → ALIVE 알림(0xCAFE) → INIT_EXTENDED_CFG → NVM_ACCESS_COMPLETE → INIT_COMPLETE → NVM_GET_INFO(MAC 은 CSR) →
//! TX_ANT → BT_CONFIG → SOC_CONFIG → POWER_TABLE → MCC("ZZ") → SCAN_CFG → MAC_CONFIG(추가) → LINK_CONFIG(추가) → `Ready`.
//!
//! 펌웨어 77 은 MLD API(능력 110)를 쓰므로 리눅스 mvm 의 MLD 길(`mld-mac.c`·`link.c`·`mld-sta.c`)을 따른다.
//! 스캔은 펌웨어 UMAC 스캔(수동, 1~13 번, 비콘이 수신 링으로, SCAN_COMPLETE 로 끝). 접속은 PHY 문맥 → RLC → LINK(켬) → STA(공유기) →
//! 송신 큐 둘(관리 TID 15, 데이터 TID 0) → 세션 보호 → 인증·결합(관리 프레임) → STA·MAC·LINK 고침. 4-way 는 공통 계층([`crate::dev::WifiLink`])이 하고
//! 데이터 CCMP 는 소프트웨어로 한다(리눅스 `swcrypto=1` 과 같다: 송신은 ENCRYPT_DIS, 수신은 풀리지 않은 채 올라온다).
//!
//! **칩 표** [`CHIPS`]: PCI 번호·이름·결정 지연·펌웨어 파일. AX201 은 PCI 번호가 아니라 HW_REV(QuZ / Qu-b0 / Qu-c0)로 파일을 고른다.
//!
//! **AX210 집안** (`Kind::gen3`)은 위 순서에서 이것만 다르다: 지속 비트·NIC 설정 안 함 → 문맥 정보 v2(104 바이트) · PRPH scratch(펌웨어 조각 주소) ·
//! PRPH info 쪽 · IML(펌웨어 TLV 52)을 DMA 에 두고 `CSR 0x118/0x120/0x128` · `AUTO_FUNC_BOOT_ENA` → LTR (AX210: CSR, AX211: IML 원인 비트 지우고 바쁘게 기다림)
//! → `UREG_CPU_INIT_RUN`(UMAC PRPH +0x300000) → ALIVE → **PNVM** (SKU·MAC·RF 가 맞는 묶음을 조각 주소 표로 DMA 에 → PRPH scratch → 문 두드림
//! `UREG_DOORBELL_TO_ISR6` → `PNVM_INIT_COMPLETE` ≤ 250 ms) → 같은 초기 명령. 수신은 16 바이트 전달 칸 · 32 바이트 완료 칸 · 버퍼당 패킷 하나,
//! 송신은 TX_CMD v10(머리 28) · 바이트 단위 바이트 수 표 · 큐 128 칸 · 쓰기 자리 65536 감김, 수신 설명은 v3(64 바이트).
//! **IML 바쁜 기다림(최대 100 ms, 보통 20~30 ms)은 부팅 때 메인 코어의 [`Iwl::start`] 안에서만** 한다. `poll` 길에서는 한 번에 한 번만 본다.
//! 리눅스는 인텔 SKU 가 아니면 PNVM 을 UEFI 변수에서 먼저 찾는다 — 여기는 USB 파일만 쓴다. UEFI 의 절전 표(reduce power)도 싣지 않는다.
//!
//! 이 판에 없는 것: 5·6 GHz, HT/HE 결합(레거시 b/g), 칩 암호화, 속도 조절(TLC — 고정 속도 `TX_FLAGS_CMD_RATE`), 절전(CAM), SF·RSS·온도·SAR·PPAG·TAS,
//! 비콘 거르기·MISSED_BEACONS 알림(대신 10 초 비콘 시계). 22000 집안은 PNVM 을 쓰지 않는다(SKU 만 기록).

use crate::dev::{AssocState, DevState, KeyInfo, WifiDev};
use crate::dnote;
use crate::dot11::{self, Ap, ApList};
use crate::iwl_cmd::{self as c, Latency};
use crate::iwl_fw::{self as fw, Image};
pub use crate::rtw_io::Bus;
use crate::wpa::{self, Aes128};

/// 펌웨어 파일들 (칩 표 [`Chip::fw_files`] 와 같은 순서, 없는 것은 빈 조각)
#[derive(Clone, Copy, Default)]
pub struct Files<'a> {
    pub fw: [&'a [u8]; 3],
    /// PNVM 파일 (칩 표 [`Chip::pnvm_files`] 와 같은 순서 — AX210 집안 + Gf 라디오만)
    pub pnvm: [&'a [u8]; 3],
}

/// 칩 갈래
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// AX200: 떨어진 PCIe 카드, BISR 우회(켜기 전 2 ms), LTR 은 CSR
    Ax200,
    /// AX201: CNVi(칩셋 안 MAC), 전원 묶기 강제, LTR 은 PRPH, SOC 설정은 결정 지연 갈래대로
    Ax201,
    /// AX210: 떨어진 PCIe 카드 "ty" + Gf — 문맥 정보 v2 · IML · PNVM, LTR 은 CSR
    Ax210,
    /// AX211: CNVi "so"(11·12세대)·"ma"(메테오 레이크) + Gf — 문맥 정보 v2 · IML · PNVM, IML 끝날 때까지 바쁘게 기다림(LTR 우회)
    Ax211,
    /// AC 3165·7265D (7000 집안): 옛 1세대 전송·켜기용/본 펌웨어 둘 — 이 파일이 아니라 [`crate::iwl7`] 드라이버가 맡는다
    Ac3165,
}

impl Kind {
    /// AX210 집안 (문맥 정보 v2 · 새 수신 칸 · TX_CMD v10)
    pub const fn gen3(self) -> bool {
        matches!(self, Kind::Ax210 | Kind::Ax211)
    }

    /// 7000 집안 ([`crate::iwl7::Iwl7`] 이 맡는다)
    pub const fn gen1(self) -> bool {
        matches!(self, Kind::Ac3165)
    }
}

/// 칩 표 한 줄
#[derive(Debug)]
pub struct Chip {
    pub devices: &'static [u16],
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub lat: Latency,
    /// USB 의 파일 이름 — 어느 칸인지는 [`c::fw_index`] (HW_REV·RF 번호) 가 고른다. 빈 이름 = 없음
    pub fw_files: [&'static str; 3],
    /// 같은 칸의 PNVM 파일 (Gf 라디오만; Hr 은 리눅스도 PNVM 이 없다)
    pub pnvm_files: [&'static str; 3],
    /// IMR 디버그 비트 (`imr_enabled` — 7A70·51F1)
    pub imr: bool,
}

/// 인텔 PCI 제조사 번호
pub const VENDOR: u16 = 0x8086;

const QU_FILES: [&str; 3] = [
    "DRV\\IWLWIFI\\iwlwifi-QuZ-a0-hr-b0-77.ucode",
    "DRV\\IWLWIFI\\iwlwifi-Qu-b0-hr-b0-77.ucode",
    "DRV\\IWLWIFI\\iwlwifi-Qu-c0-hr-b0-77.ucode",
];

const NO3: [&str; 3] = ["", "", ""];
const SO_FILES: [&str; 3] = [
    "DRV\\IWLWIFI\\iwlwifi-so-a0-gf-a0-89.ucode",
    "DRV\\IWLWIFI\\iwlwifi-so-a0-hr-b0-89.ucode",
    "DRV\\IWLWIFI\\iwlwifi-so-a0-gf4-a0-89.ucode",
];
const SO_PNVM: [&str; 3] = ["DRV\\IWLWIFI\\iwlwifi-so-a0-gf-a0.pnvm", "", "DRV\\IWLWIFI\\iwlwifi-so-a0-gf4-a0.pnvm"];
const MA_FILES: [&str; 3] = [
    "DRV\\IWLWIFI\\iwlwifi-ma-b0-gf-a0-89.ucode",
    "DRV\\IWLWIFI\\iwlwifi-ma-b0-hr-b0-89.ucode",
    "DRV\\IWLWIFI\\iwlwifi-ma-a0-gf-a0-89.ucode",
];
const MA_PNVM: [&str; 3] = ["DRV\\IWLWIFI\\iwlwifi-ma-b0-gf-a0.pnvm", "", "DRV\\IWLWIFI\\iwlwifi-ma-a0-gf-a0.pnvm"];

/// **칩 표** (리눅스 `pcie/drv.c` 의 `iwl_hw_card_ids`: 2723 = `iwl_ax200_mac_cfg`, xxF0 = `iwl_qu_*_mac_cfg`,
/// 2725 = `iwl_ty_mac_cfg`, 7AF0·7F70 = `iwl_so_mac_cfg`, 51F0·54F0 = `iwl_so_long_latency_mac_cfg`, 7A70·51F1 = `..._imr_mac_cfg`, 7E40 = `iwl_ma_mac_cfg`)
/// 맨 뒤 두 줄은 7000 집안(`iwl7000_mac_cfg` · `iwl3165_2ac_cfg` · `iwl7265d_2ac_cfg`, 펌웨어 `iwlwifi-7265D-29`) — [`crate::iwl7`] 가 맡는다
pub const CHIPS: [Chip; 11] = [
    Chip {
        devices: &[0x2723],
        name: "Intel Wi-Fi 6 AX200",
        label: "Intel Wi-Fi 6 AX200 (Wi-Fi)",
        kind: Kind::Ax200,
        lat: Latency::Discrete,
        fw_files: ["DRV\\IWLWIFI\\iwlwifi-cc-a0-77.ucode", "", ""],
        pnvm_files: NO3,
        imr: false,
    },
    Chip { devices: &[0x02F0, 0x06F0], name: "Intel Wi-Fi 6 AX201", label: "Intel Wi-Fi 6 AX201 (Wi-Fi)", kind: Kind::Ax201, lat: Latency::Low, fw_files: QU_FILES, pnvm_files: NO3, imr: false },
    Chip { devices: &[0x34F0, 0x3DF0, 0x4DF0], name: "Intel Wi-Fi 6 AX201", label: "Intel Wi-Fi 6 AX201 (Wi-Fi)", kind: Kind::Ax201, lat: Latency::Medium, fw_files: QU_FILES, pnvm_files: NO3, imr: false },
    Chip { devices: &[0x43F0, 0xA0F0], name: "Intel Wi-Fi 6 AX201", label: "Intel Wi-Fi 6 AX201 (Wi-Fi)", kind: Kind::Ax201, lat: Latency::Long, fw_files: QU_FILES, pnvm_files: NO3, imr: false },
    Chip {
        devices: &[0x2725],
        name: "Intel Wi-Fi 6E AX210",
        label: "Intel Wi-Fi 6E AX210 (Wi-Fi)",
        kind: Kind::Ax210,
        lat: Latency::Discrete500,
        fw_files: ["DRV\\IWLWIFI\\iwlwifi-ty-a0-gf-a0-89.ucode", "", ""],
        pnvm_files: ["DRV\\IWLWIFI\\iwlwifi-ty-a0-gf-a0.pnvm", "", ""],
        imr: false,
    },
    Chip { devices: &[0x7AF0, 0x7F70], name: "Intel Wi-Fi 6E AX211", label: "Intel Wi-Fi 6E AX211 (Wi-Fi)", kind: Kind::Ax211, lat: Latency::Low, fw_files: SO_FILES, pnvm_files: SO_PNVM, imr: false },
    Chip { devices: &[0x51F0, 0x54F0], name: "Intel Wi-Fi 6E AX211", label: "Intel Wi-Fi 6E AX211 (Wi-Fi)", kind: Kind::Ax211, lat: Latency::Long, fw_files: SO_FILES, pnvm_files: SO_PNVM, imr: false },
    Chip { devices: &[0x7A70, 0x51F1], name: "Intel Wi-Fi 6E AX211", label: "Intel Wi-Fi 6E AX211 (Wi-Fi)", kind: Kind::Ax211, lat: Latency::Long, fw_files: SO_FILES, pnvm_files: SO_PNVM, imr: true },
    Chip { devices: &[0x7E40], name: "Intel Wi-Fi 6E AX211", label: "Intel Wi-Fi 6E AX211 (Wi-Fi)", kind: Kind::Ax211, lat: Latency::Integrated, fw_files: MA_FILES, pnvm_files: MA_PNVM, imr: false },
    Chip { devices: &[0x3165, 0x3166], name: "Intel Dual Band Wireless-AC 3165", label: "Intel Dual Band Wireless-AC 3165 (Wi-Fi)", kind: Kind::Ac3165, lat: Latency::Discrete, fw_files: GEN1_FILES, pnvm_files: NO3, imr: false },
    Chip { devices: &[0x095A, 0x095B], name: "Intel Dual Band Wireless-AC 7265", label: "Intel Dual Band Wireless-AC 7265 (Wi-Fi)", kind: Kind::Ac3165, lat: Latency::Discrete, fw_files: GEN1_FILES, pnvm_files: NO3, imr: false },
];
const GEN1_FILES: [&str; 3] = ["DRV\\IWLWIFI\\iwlwifi-7265D-29.ucode", "", ""];

/// PCI 번호로 칩 표 줄 찾기
pub fn find_chip(vendor: u16, device: u16) -> Option<&'static Chip> {
    if vendor != VENDOR {
        return None;
    }
    CHIPS.iter().find(|c| c.devices.contains(&device))
}

// ---------------------------------------------------------------- DMA 배치 (인텔 전용 4 MiB, 4 GiB 아래)
/// 수신 버퍼 수·크기
pub const RXN: u32 = 128;
const RB_SIZE: usize = 4096;
/// 처음에 칩에 주는 빈 버퍼 수 (8 의 배수, 링이 꽉 차 보이지 않게 한 칸 묶음 남김)
const RX_FILL: u32 = RXN - 8;
/// 명령 큐 TFD 수 (22000: 32, AX210: `min_txq_size` 128) · 명령 버퍼는 늘 32 칸 (한 번에 명령 하나만 나간다)
const CMDQ_N: u32 = 32;
const CMDQ_N_G3: u32 = 128;
const CMD_BUFS: u32 = 32;
const CMD_SLOT: usize = 2048;
/// 송신 큐 TFD 수 (22000: 관리 16·데이터 32, AX210: 둘 다 128) · 버퍼 칸 수 (관리 16, 데이터 32)
const MGQ_N: u32 = 16;
const DQ_N: u32 = 32;
const TXQ_N_G3: u32 = 128;
const TX_SLOT: usize = 2048;
pub const D_CTXT: usize = 0x0000;
/// AX210: PRPH scratch(1724) · PRPH info 한 쪽(뒤 반은 TR/CR 꼬리 자리)
pub const D_PRPH_SCRATCH: usize = 0x1000;
pub const D_PRPH_INFO: usize = 0x2000;
pub const D_RB_STTS: usize = 0x3000;
/// 빈 칸 (22000: 8 바이트, AX210: 16 바이트) · 쓰인 칸 (22000: 4 바이트, AX210: 32 바이트)
pub const D_FREE_BD: usize = 0x4000;
pub const D_USED_BD: usize = 0x5000;
pub const D_CMDQ: usize = 0x6000;
const D_MGQ: usize = 0xE000;
const D_DQ: usize = 0x16000;
const D_MGQ_BC: usize = 0x1E000;
const D_DQ_BC: usize = 0x1F000;
const D_CMD_BUF: usize = 0x20000;
const D_MGQ_BUF: usize = 0x30000;
const D_DQ_BUF: usize = 0x40000;
/// IML (펌웨어 TLV 52, 14 KB 쯤) · PNVM (조각 주소 표 + 조각들)
pub const D_IML: usize = 0x50000;
const IML_MAX: usize = 0x10000;
pub const D_PNVM: usize = 0x60000;
const PNVM_MAX: usize = 0x20000;
pub const D_RXB: usize = 0x80000;
/// 펌웨어 조각 자리 (조각마다 4 KiB 맞춤)
pub const D_FW: usize = D_RXB + RXN as usize * RB_SIZE;
/// 인텔 칩에 필요한 DMA 영역 크기 (4 MiB — 펌웨어 77 은 조각 합이 1.45 MB, 89 는 1.70 MB 쯤 + 앞 1.5 MB)
pub const DMA_NEED: usize = 0x40_0000;

/// `poll` 한 번에 DMA 로 옮기는 펌웨어 조각 수 (조각 하나 최대 32 KiB)
pub const FW_SECS_PER_POLL: usize = 4;
/// `poll` 한 번에 읽는 수신 버퍼 수
const RX_BUDGET: usize = 16;
/// 명령 응답 기다림 (리눅스 `HOST_COMPLETE_TIMEOUT`: 2 초)
const CMD_TIMEOUT_MS: u32 = 2000;
/// ALIVE 기다림 (리눅스 `MVM_UCODE_ALIVE_TIMEOUT`: 2 초) · ALIVE 끼어들기 비트를 못 보면 이만큼 뒤 수신 쓰기 자리를 그냥 쓴다
const ALIVE_TIMEOUT_MS: u32 = 2000;
const ALIVE_INT_FALLBACK_MS: u32 = 1000;
/// INIT_COMPLETE 기다림 (2 초)
const INIT_TIMEOUT_MS: u32 = 2000;
/// IML 끝 기다림 (리눅스 `IML_WAIT_TIMEOUT`: 100 ms, 보통 20~30 ms) · PNVM 끝 알림 (`MVM_UCODE_PNVM_TIMEOUT`: 250 ms)
const IML_WAIT_MS: u32 = 100;
const PNVM_TIMEOUT_MS: u32 = 250;
/// 스캔 한 번 최대 · 두 번
const SCAN_PASS_MS: u32 = 8000;
const SCAN_PASSES: u32 = 2;
/// 세션 보호 시작 알림 기다림 · 길이 (리눅스 `iwl_mvm_protect_assoc`: 900 ms)
const PROT_WAIT_MS: u32 = 1000;
const PROT_MS: u32 = 900;
/// 송신 응답이 안 오면 이만큼 뒤 칸을 거둔다
const TX_STALE_MS: u32 = 3000;
const BEACON_LOSS_MS: u32 = 10_000;

/// 켜기 실패 번호 (`DevState::Failed`)
pub const FAIL_FWFILE: i32 = 1;
pub const FAIL_NODEV: i32 = 2;
pub const FAIL_PREPARE: i32 = 3;
pub const FAIL_CLOCK: i32 = 4;
pub const FAIL_DMA: i32 = 5;
pub const FAIL_ALIVE: i32 = 6;
pub const FAIL_CMD: i32 = 7;
pub const FAIL_FWERR: i32 = 8;
pub const FAIL_MAC: i32 = 9;
pub const FAIL_TIMEOUT: i32 = 11;
pub const FAIL_PERSIST: i32 = 12;
pub const FAIL_PNVM: i32 = 13;

/// 켜기 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Probe,
    /// 카드 준비 (`iwl_pcie_prepare_card_hw`) — 끝나면 `next`
    Prep,
    /// 레지스터 비트 기다림 (`wait_*`) — 끝나면 `next`
    WaitReg,
    ProbeRf,
    StartHw,
    AfterReset,
    PowerGate,
    ApmInit,
    FwPrep,
    FwNic,
    FwCopy,
    FwKick,
    /// AX211: IML 이 끝날 때까지 장치를 바쁘게 둔다 (`iwl_pcie_spin_for_iml`)
    ImlWait,
    AliveInt,
    AliveNtf,
    /// AX210 집안: PNVM 을 DMA 에 두고 문 두드림 → PNVM_INIT_COMPLETE 기다림
    Pnvm,
    PnvmWait,
    Init,
    Done,
}

/// 접속 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cx {
    Idle,
    /// 앞 접속 정리 (걸음)
    Tear(u8),
    /// PHY·RLC·LINK·STA·큐 둘·세션 보호 (걸음)
    Setup(u8),
    /// 세션 보호 시작 알림 기다림 (보낸 시각)
    Prot(u32),
    Auth(u8, u32),
    Assoc(u8, u32),
    /// 결합 뒤 STA·MAC·LINK 고치기
    Bss(u8),
    Done,
    Failed(i32),
}

/// 명령을 보낸 쪽 (응답은 보낸 쪽만 가져간다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Own {
    Init,
    Scan,
    Cx,
}

#[derive(Clone, Copy, Debug)]
struct Pend {
    seq: u16,
    id: u16,
    who: Own,
    t0: u32,
    done: bool,
}

enum Gate {
    Go,
    Wait,
    Timeout(u16),
}

/// 송신 큐
#[derive(Clone, Copy, Debug)]
struct Txq {
    tfd: usize,
    bc: usize,
    buf: usize,
    /// TFD 수 (2 의 거듭제곱)
    n: u32,
    /// 버퍼 칸 수 (한 번에 나가 있는 것은 이보다 적게)
    bufs: u32,
    slot: usize,
    /// 자리 감김 (22000: 256, AX210: 65536 — 리눅스 `max_tfd_queue_size`)
    wrap: u16,
    /// 하드웨어 큐 번호
    id: u16,
    /// 쓰기·읽기 자리 (`wrap` 으로 감김, 리눅스 `iwl_txq_inc_wrap`)
    wp: u16,
    rp: u16,
    live: bool,
    t_last: u32,
}

impl Txq {
    const fn new(tfd: usize, bc: usize, buf: usize, n: u32, bufs: u32, slot: usize, wrap: u16) -> Self {
        Self { tfd, bc, buf, n, bufs, slot, wrap, id: 0, wp: 0, rp: 0, live: false, t_last: 0 }
    }
    fn used(&self) -> u32 {
        u32::from(self.wp.wrapping_sub(self.rp) & self.wrap)
    }
    /// 새 칸을 받을 수 있나 (TFD·버퍼 둘 다 한 칸은 비워 둔다)
    fn room(&self) -> bool {
        self.used() + 1 < self.n.min(self.bufs)
    }
    fn idx(&self) -> usize {
        (u32::from(self.wp) & (self.n - 1)) as usize
    }
    fn buf_at(&self) -> usize {
        self.buf + (u32::from(self.wp) % self.bufs) as usize * self.slot
    }
    fn inc(&self, x: u16) -> u16 {
        x.wrapping_add(1) & self.wrap
    }
}

/// 접속 때 칩에 올린 것 (정리 때 이것만 내린다)
const HAVE_PHY: u8 = 1;
const HAVE_LINK: u8 = 2;
const HAVE_STA: u8 = 4;
const HAVE_QM: u8 = 8;
const HAVE_QD: u8 = 16;
const HAVE_ASSOC: u8 = 32;

const RXQ: usize = 16;
const RXQ_BYTES: usize = 1536;

/// 인텔 22000·AX210 집안 칩 드라이버
pub struct Iwl<'a, B: Bus> {
    bus: B,
    /// AX210 집안 (문맥 정보 v2 · 새 수신·송신 칸)
    g3: bool,
    /// `start()` 안에서 도는 중 (메인 코어, 부팅) — 이때만 IML 을 바쁘게 기다린다
    in_start: bool,
    iml_t0: u32,
    pnvm_done: bool,
    pnvm_status: u32,
    files: Files<'a>,
    chip: &'static Chip,
    file: &'a [u8],
    img: Image,
    state: DevState,
    stage: Stage,
    next: Stage,
    wake: u32,
    deadline: u32,
    sub: u32,
    wait_reg: u32,
    wait_mask: u32,
    wait_want: u32,
    wait_why: &'static str,
    /// 칩 번호
    pub hw_rev: u32,
    pub rf_id: u32,
    pub fw_idx: usize,
    mac: [u8; 6],
    tx_ant: u8,
    /// 쓸 수 있는 5 GHz 채널 ([`c::CH5`] 칸 비트, MCC 응답에서). 0 이면 2.4 GHz 만
    ch5: u64,
    /// MCC 를 보냈다 (다음 단계에서 응답을 읽는다)
    mcc_sent: bool,
    rx_ant: u8,
    /// 펌웨어 조각의 DMA 주소
    sec_pa: [u64; 3 * fw::MAX_SECS],
    sec_next: usize,
    fw_off: usize,
    /// 시험용: 마지막 켜기 걸음에서 옮긴 조각 수
    pub secs_last_step: usize,
    alive: c::Alive,
    got_alive: bool,
    init_done: bool,
    pub nvm: c::NvmInfo,
    // 수신
    rx_read: u32,
    rx_write: u32,
    rx_widx: u32,
    rb: [u8; RB_SIZE],
    fr: [u8; 2400],
    fr_len: usize,
    pub rx_frames: u32,
    pub rx_bad: u32,
    pub rx_notifs: u32,
    pub tx_done: u32,
    // 명령
    cmdq: Txq,
    pend: Option<Pend>,
    rsp: [u8; 256],
    rsp_len: usize,
    err_logged: bool,
    // 송신
    mgq: Txq,
    dq: Txq,
    seq: u16,
    // 스캔
    aps: ApList,
    scan_active: bool,
    scan_sent: bool,
    scan_done: bool,
    scan_pass: u32,
    scan_deadline: u32,
    scan_uid: u32,
    // 접속
    cx: Cx,
    want_cx: bool,
    have: u8,
    tgt: Ap,
    tgt_ssid: [u8; 32],
    tgt_ssid_len: usize,
    listen: bool,
    bcq: bool,
    auth_status: Option<u16>,
    assoc_status: Option<(u16, u16)>,
    deauthed: bool,
    prot_started: bool,
    port_open: bool,
    linked: bool,
    lost: bool,
    last_bcn: u32,
    saw_bcn: bool,
    aid: u16,
    tk: Option<Aes128>,
    gtk: Option<Aes128>,
    /// CCMP 수신 PN 되풀이 검사표 (복호가 성공한 프레임만 검사)
    rx_pn: wpa::RxPnWindow,
    gtk_raw: [u8; 16],
    grp_tkip: bool,
    txpn: [u8; 6],
    rxq: [[u8; RXQ_BYTES]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    plain: [u8; 2400],
}

impl<'a, B: Bus> Iwl<'a, B> {
    pub fn new(bus: B, files: Files<'a>, chip: &'static Chip) -> Self {
        let g3 = chip.kind.gen3();
        let wrap = if g3 { 0xFFFF } else { 0xFF };
        let (cn, mn, dn) = if g3 { (CMDQ_N_G3, TXQ_N_G3, TXQ_N_G3) } else { (CMDQ_N, MGQ_N, DQ_N) };
        Self {
            g3,
            in_start: false,
            iml_t0: 0,
            pnvm_done: false,
            pnvm_status: 0,
            bus,
            files,
            chip,
            file: &[],
            img: Image::default(),
            state: DevState::Off,
            stage: Stage::Probe,
            next: Stage::Probe,
            wake: 0,
            deadline: 0,
            sub: 0,
            wait_reg: 0,
            wait_mask: 0,
            wait_want: 0,
            wait_why: "",
            hw_rev: 0,
            rf_id: 0,
            fw_idx: 0,
            mac: [0; 6],
            tx_ant: 1,
            ch5: 0,
            mcc_sent: false,
            rx_ant: 1,
            sec_pa: [0; 3 * fw::MAX_SECS],
            sec_next: 0,
            fw_off: D_FW,
            secs_last_step: 0,
            alive: c::Alive::default(),
            got_alive: false,
            init_done: false,
            nvm: c::NvmInfo::default(),
            rx_read: 0,
            rx_write: 0,
            rx_widx: 0,
            rb: [0; RB_SIZE],
            fr: [0; 2400],
            fr_len: 0,
            rx_frames: 0,
            rx_bad: 0,
            rx_notifs: 0,
            tx_done: 0,
            cmdq: Txq::new(D_CMDQ, 0, D_CMD_BUF, cn, CMD_BUFS, CMD_SLOT, wrap),
            pend: None,
            rsp: [0; 256],
            rsp_len: 0,
            err_logged: false,
            mgq: Txq::new(D_MGQ, D_MGQ_BC, D_MGQ_BUF, mn, MGQ_N, TX_SLOT, wrap),
            dq: Txq::new(D_DQ, D_DQ_BC, D_DQ_BUF, dn, DQ_N, TX_SLOT, wrap),
            seq: 0,
            aps: ApList::new(),
            scan_active: false,
            scan_sent: false,
            scan_done: false,
            scan_pass: 0,
            scan_deadline: 0,
            scan_uid: 0,
            cx: Cx::Idle,
            want_cx: false,
            have: 0,
            tgt: Ap::EMPTY,
            tgt_ssid: [0; 32],
            tgt_ssid_len: 0,
            listen: false,
            bcq: false,
            auth_status: None,
            assoc_status: None,
            deauthed: false,
            prot_started: false,
            port_open: false,
            linked: false,
            lost: false,
            last_bcn: 0,
            saw_bcn: false,
            aid: 0,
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
            plain: [0; 2400],
        }
    }

    pub fn into_bus(self) -> B {
        self.bus
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }

    pub fn chip(&self) -> &'static Chip {
        self.chip
    }

    /// 지금 켜기 단계 (시험용)
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// 켜기를 시작한다(상태 `Starting`). 진행은 `poll` 이 한다.
    pub fn begin(&mut self) {
        if self.state == DevState::Off {
            self.state = DevState::Starting;
            self.stage = Stage::Probe;
            self.sub = 0;
            self.pend = None;
            self.wake = self.bus.ms();
        }
    }

    /// 막고 끝까지 켠다(부팅 때 메인 코어가 한 번). 최대 30 초.
    pub fn start(&mut self) -> DevState {
        self.begin();
        self.in_start = true;
        let t0 = self.bus.ms();
        while self.state == DevState::Starting {
            if self.bus.ms().wrapping_sub(t0) > 30_000 {
                dnote!(self.bus, "IWL.fail stage={:?} code={} why=start_timeout", self.stage, FAIL_TIMEOUT);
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
        self.in_start = false;
        self.state
    }

    /// 칩을 멈춘다 (리눅스 `iwl_pcie_apm_stop_master` + SW 리셋 + INIT_DONE 끔). DMA 를 끊으므로 돌려주기 전에 부른다.
    pub fn power_off(&mut self) {
        self.listen = false;
        if self.state == DevState::Off {
            return;
        }
        self.bus.w32(c::CSR_INT_MASK, 0);
        self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
        self.set_bit(c::CSR_RESET, c::RESET_STOP_MASTER);
        for _ in 0..10 {
            if self.bus.r32(c::CSR_RESET) & c::RESET_MASTER_DISABLED != 0 {
                break;
            }
            self.bus.delay_us(10);
        }
        self.set_bit(c::CSR_RESET, c::RESET_SW_RESET);
        self.bus.delay_us(10);
        self.clr_bit(c::CSR_GP_CNTRL, c::GP_INIT_DONE);
        self.state = DevState::Off;
    }

    fn fail(&mut self, code: i32, why: &str) {
        dnote!(self.bus, "IWL.fail stage={:?} code={} why={}", self.stage, code, why);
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

    // ------------------------------------------------------------ 레지스터
    fn set_bit(&mut self, r: u32, b: u32) {
        let v = self.bus.r32(r);
        self.bus.w32(r, v | b);
    }

    fn clr_bit(&mut self, r: u32, b: u32) {
        let v = self.bus.r32(r);
        self.bus.w32(r, v & !b);
    }

    /// 짧게 기다리기 (최대 `us` — 몇 ms 넘지 않게만 쓴다)
    fn poll_bits(&mut self, r: u32, mask: u32, want: u32, us: u32) -> bool {
        let mut t = 0;
        loop {
            if self.bus.r32(r) & mask == want {
                return true;
            }
            if t >= us {
                return false;
            }
            self.bus.delay_us(10);
            t += 10;
        }
    }

    /// NIC 접근 잡기 (리눅스 `iwl_trans_pcie_grab_nic_access`, 최대 2 ms)
    fn grab(&mut self) -> bool {
        self.set_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
        let ok = self.poll_bits(c::CSR_GP_CNTRL, c::GP_MAC_CLOCK_READY | c::GP_GOING_TO_SLEEP, c::GP_MAC_CLOCK_READY, 2000);
        if !ok {
            self.clr_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
            dnote!(self.bus, "IWL.nic res=fail why=grab gp={:#x}", self.bus.r32(c::CSR_GP_CNTRL));
        }
        ok
    }

    fn release(&mut self) {
        self.clr_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
    }

    fn prph_r(&mut self, reg: u32) -> u32 {
        if !self.grab() {
            return 0xFFFF_FFFF;
        }
        let a = if self.g3 { c::prph_addr_gen3(reg) } else { c::prph_addr(reg) };
        self.bus.w32(c::HBUS_TARG_PRPH_RADDR, a);
        let v = self.bus.r32(c::HBUS_TARG_PRPH_RDAT);
        self.release();
        v
    }

    fn prph_w(&mut self, reg: u32, v: u32) {
        if !self.grab() {
            return;
        }
        let a = if self.g3 { c::prph_addr_gen3(reg) } else { c::prph_addr(reg) };
        self.bus.w32(c::HBUS_TARG_PRPH_WADDR, a);
        self.bus.w32(c::HBUS_TARG_PRPH_WDAT, v);
        self.release();
    }

    /// UMAC PRPH (`iwl_trans_*_umac_prph`: AX210 집안은 주소에 0x300000 을 더한다)
    fn umac(&self, reg: u32) -> u32 {
        if self.g3 { reg + c::UMAC_PRPH_AX210 } else { reg }
    }

    fn umac_r(&mut self, reg: u32) -> u32 {
        let r = self.umac(reg);
        self.prph_r(r)
    }

    fn umac_w(&mut self, reg: u32, v: u32) {
        let r = self.umac(reg);
        self.prph_w(r, v);
    }

    /// SRAM 읽기 (`HBUS_TARG_MEM_RADDR`/`RDAT`, 자동 증가)
    fn sram_r(&mut self, addr: u32, out: &mut [u32]) {
        if !self.grab() {
            return;
        }
        self.bus.w32(c::HBUS_TARG_MEM_RADDR, addr);
        for w in out.iter_mut() {
            *w = self.bus.r32(c::HBUS_TARG_MEM_RDAT);
        }
        self.release();
    }

    /// 카드 준비 한 번 (`iwl_pcie_set_hw_ready`: PCI_OWN_SET → 최대 50 µs)
    fn set_hw_ready(&mut self) -> bool {
        self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_PCI_OWN_SET);
        let ok = self.poll_bits(c::CSR_HW_IF_CONFIG, c::HW_IF_PCI_OWN_SET, c::HW_IF_PCI_OWN_SET, 50);
        if ok {
            self.set_bit(c::CSR_MBOX_SET, c::MBOX_OS_ALIVE);
        }
        ok
    }

    /// 카드 준비 단계로 (끝나면 `next`)
    fn go_prep(&mut self, next: Stage) {
        self.next = next;
        self.stage = Stage::Prep;
        self.sub = 0;
    }

    /// 비트 기다림 단계로
    fn go_wait(&mut self, reg: u32, mask: u32, want: u32, ms: u32, why: &'static str, next: Stage) {
        self.wait_reg = reg;
        self.wait_mask = mask;
        self.wait_want = want;
        self.wait_why = why;
        self.next = next;
        self.set_deadline(ms);
        self.stage = Stage::WaitReg;
    }

    /// NIC 켜기 (`iwl_finish_nic_init`): INIT_DONE → MAC 시계 (최대 25 ms) → `next`
    fn go_activate(&mut self, next: Stage) {
        if self.chip.kind == Kind::Ax200 {
            // BISR 우회 (`bisr_workaround`): 켜기 전 2 ms
            self.bus.delay_us(2000);
        }
        self.set_bit(c::CSR_GP_CNTRL, c::GP_INIT_DONE);
        self.go_wait(c::CSR_GP_CNTRL, c::GP_MAC_CLOCK_READY, c::GP_MAC_CLOCK_READY, 25, "clock", next);
    }

    /// SW 리셋 (`iwl_trans_pcie_sw_reset`: 리셋 → 5 ms → 카드 준비)
    fn sw_reset(&mut self, next: Stage) {
        self.set_bit(c::CSR_RESET, c::RESET_SW_RESET);
        self.after_ms(5);
        self.go_prep(next);
    }

    /// APM 켜기 공통 부분 (`iwl_pcie_apm_init`·`iwl_pcie_gen2_apm_init`)
    fn apm_bits(&mut self) {
        self.set_bit(c::CSR_GIO_CHICKEN_BITS, c::GIO_CHICKEN_L1A_NO_L0S_RX);
        self.set_bit(c::CSR_DBG_HPET_MEM, c::HPET_MEM_VAL);
        self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_HAP_WAKE);
        // `iwl_pcie_apm_config`: L1 이 켜진 링크라고 보고 L0S 를 끈다 (PCI 설정 공간을 읽지 않음)
        self.set_bit(c::CSR_GIO, c::GIO_L0S_DISABLED);
    }

    // ------------------------------------------------------------ 켜기 걸음
    fn init_step(&mut self) {
        if self.state != DevState::Starting {
            return;
        }
        let now = self.bus.ms();
        if self.stage as u8 >= Stage::AliveInt as u8 {
            if self.check_fw_error() {
                return;
            }
            self.rx_poll(now);
        }
        match self.stage {
            Stage::Probe => {
                self.hw_rev = self.bus.r32(c::CSR_HW_REV);
                if self.hw_rev == 0xFFFF_FFFF || self.hw_rev == 0 {
                    self.fail(FAIL_NODEV, "hw_rev");
                    return;
                }
                if self.chip.kind.gen1() {
                    // 7000 집안은 `iwl7::Iwl7` 몫 — 잘못 불렸으면 칩을 건드리지 않고 멈춘다
                    self.fail(FAIL_NODEV, "gen1_chip");
                    return;
                }
                dnote!(self.bus, "IWL.probe res=ok hw_rev={:#x} chip={}", self.hw_rev, self.chip.name);
                self.go_prep(Stage::ProbeRf);
                self.sub = 100; // 준비 뒤 NIC 켜기
            }
            Stage::Prep => self.st_prep(),
            Stage::WaitReg => {
                if self.bus.r32(self.wait_reg) & self.wait_mask == self.wait_want {
                    if self.chip.kind == Kind::Ax200 && self.wait_why == "clock" {
                        // BISR 우회: 시계가 선 뒤 200 µs (`iwl_pcie_activate_nic`)
                        self.bus.delay_us(200);
                    }
                    self.stage = self.next;
                } else if self.past_deadline() {
                    let w = self.wait_why;
                    self.fail(FAIL_CLOCK, w);
                } else {
                    self.after_ms(1);
                }
            }
            Stage::ProbeRf => self.st_probe_rf(),
            Stage::StartHw => {
                // `iwl_pcie_clear_persistence_bit` (22000 만 — AX210 집안은 하지 않는다)
                let hpm = if self.g3 { 0 } else { self.prph_r(c::HPM_DEBUG) };
                if hpm != 0xFFFF_FFFF && hpm & c::HPM_PERSISTENCE_BIT != 0 {
                    let wprot = self.prph_r(c::PREG_PRPH_WPROT_22000);
                    if wprot & c::PREG_WFPM_ACCESS != 0 {
                        self.fail(FAIL_PERSIST, "persistence_locked");
                        return;
                    }
                    self.prph_w(c::HPM_DEBUG, hpm & !c::HPM_PERSISTENCE_BIT);
                }
                self.sw_reset(Stage::AfterReset);
            }
            Stage::AfterReset => {
                if self.chip.kind == Kind::Ax201 {
                    // `iwl_pcie_gen2_force_power_gating` (22000 + integrated): NIC 켜기 → HIPM 비트 → SW 리셋
                    self.go_activate(Stage::PowerGate);
                } else {
                    self.stage = Stage::ApmInit;
                    self.sub = 0;
                }
            }
            Stage::PowerGate => {
                let v = self.prph_r(c::HPM_HIPM_GEN_CFG);
                self.prph_w(c::HPM_HIPM_GEN_CFG, v | c::HIPM_FORCE_ACTIVE);
                self.bus.delay_us(20);
                self.prph_w(c::HPM_HIPM_GEN_CFG, v | c::HIPM_FORCE_ACTIVE | c::HIPM_PG_EN | c::HIPM_SLP_EN);
                self.bus.delay_us(20);
                self.prph_w(c::HPM_HIPM_GEN_CFG, (v | c::HIPM_PG_EN | c::HIPM_SLP_EN) & !c::HIPM_FORCE_ACTIVE);
                dnote!(self.bus, "IWL.pgate res=ok");
                self.sw_reset(Stage::ApmInit);
            }
            Stage::ApmInit => {
                if self.sub == 0 {
                    self.apm_bits();
                    self.sub = 1;
                    self.go_activate(Stage::ApmInit);
                    return;
                }
                let rf_on = self.bus.r32(c::CSR_GP_CNTRL) & c::GP_HW_RF_KILL_SW != 0;
                dnote!(self.bus, "IWL.start_hw res=ok rfkill={}", u8::from(!rf_on));
                self.sub = 0;
                self.go_prep(Stage::FwPrep);
            }
            Stage::FwPrep => self.st_fw_prep(),
            Stage::FwNic => self.st_fw_nic(),
            Stage::FwCopy => self.st_fw_copy(),
            Stage::FwKick => self.st_fw_kick(),
            Stage::ImlWait => self.st_iml_wait(now),
            Stage::Pnvm => self.st_pnvm(),
            Stage::PnvmWait => {
                if self.pnvm_done {
                    dnote!(self.bus, "IWL.pnvm res=ok status={:#x}", self.pnvm_status);
                    self.stage = Stage::Init;
                    self.sub = 0;
                } else if self.past_deadline() {
                    // 리눅스도 여기서 켜기를 그만둔다 ("Timeout waiting for PNVM load!")
                    self.fail(FAIL_PNVM, "pnvm_timeout");
                } else {
                    self.after_ms(1);
                }
            }
            Stage::AliveInt => {
                let int = self.bus.r32(c::CSR_INT);
                let waited = now.wrapping_sub(self.deadline.wrapping_sub(ALIVE_TIMEOUT_MS));
                if int & c::INT_ALIVE != 0 || waited >= ALIVE_INT_FALLBACK_MS {
                    if int & c::INT_ALIVE != 0 {
                        self.bus.w32(c::CSR_INT, c::INT_ALIVE);
                    } else {
                        dnote!(self.bus, "IWL.alive_int res=miss waited={}", waited);
                    }
                    // gen2: ALIVE 뒤에야 빈 버퍼 쓰기 자리를 받는다 (`iwl_pcie_rxmq_restock`)
                    self.write_widx(true);
                    self.stage = Stage::AliveNtf;
                } else {
                    self.after_ms(1);
                }
            }
            Stage::AliveNtf => {
                if self.got_alive {
                    let a = self.alive;
                    dnote!(
                        self.bus,
                        "IWL.alive res={} status={:#06x} lmac_err={:#x} umac_err={:#x} umac={}.{} sku={:#x}",
                        if a.status == c::ALIVE_OK { "ok" } else { "fail" },
                        a.status,
                        a.lmac_err,
                        a.umac_err,
                        a.umac_major,
                        a.umac_minor,
                        a.sku_id[0]
                    );
                    if a.status != c::ALIVE_OK {
                        self.dump_alive_fail();
                        self.fail(FAIL_ALIVE, "status");
                        return;
                    }
                    self.stage = Stage::Init;
                    self.sub = 0;
                    if a.sku_id != [0; 3] {
                        if self.g3 {
                            // 리눅스 `iwl_pnvm_load`: SKU 가 있으면 PNVM 을 싣고 문을 두드린다
                            self.stage = Stage::Pnvm;
                        } else {
                            // 22000 은 PNVM 이 없다 (`iwl_select_pnvm_source` = NONE)
                            dnote!(self.bus, "IWL.pnvm res=skip sku={:#x}:{:#x}:{:#x}", a.sku_id[0], a.sku_id[1], a.sku_id[2]);
                        }
                    }
                } else if self.past_deadline() {
                    self.dump_alive_fail();
                    self.fail(FAIL_ALIVE, "timeout");
                } else {
                    self.after_ms(1);
                }
            }
            Stage::Init => self.st_init(now),
            Stage::Done => {}
        }
    }

    fn st_prep(&mut self) {
        // sub: 0 = 처음, 1 = WAKE_ME 뒤 되풀이, 100+ = ProbeRf 준비(같은 순서)
        let first = self.sub == 0 || self.sub == 100;
        if self.set_hw_ready() {
            if self.sub >= 100 {
                // 프로브: 준비 → NIC 켜기 → RF 번호
                self.sub = 0;
                self.go_activate(Stage::ProbeRf);
            } else {
                self.sub = 0;
                self.stage = self.next;
            }
            return;
        }
        if first {
            self.set_bit(c::CSR_DBG_LINK_PWR_MGMT, c::RESET_LINK_PWR_MGMT_DISABLED);
            self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_WAKE_ME);
            // 리눅스: 150 ms 씩 10 번 + 25 ms 쉼 → 넉넉히 1.8 초
            self.set_deadline(1800);
            self.sub += 1;
            self.after_ms(1);
            return;
        }
        if self.past_deadline() {
            self.fail(FAIL_PREPARE, "prepare_card");
        } else {
            if self.sub.is_multiple_of(150) {
                self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_WAKE_ME);
            }
            self.sub += 1;
            self.after_ms(1);
        }
    }

    fn st_probe_rf(&mut self) {
        self.rf_id = self.bus.r32(c::CSR_HW_RF_ID);
        if c::is_gen3(self.hw_rev) != self.g3 {
            dnote!(self.bus, "IWL.fw res=fail why=mac_type hw_rev={:#x} chip={}", self.hw_rev, self.chip.name);
            self.fail(FAIL_FWFILE, "mac_type");
            return;
        }
        if c::rf_type(self.rf_id) == 0 {
            // 빈 OTP: PRPH 의 CRF 번호로 RF 를 찾는다 (`get_crf_id` → `map_crf_id`)
            let w = self.umac_r(c::WFPM_CTRL_REG);
            self.umac_w(c::WFPM_CTRL_REG, w | c::WFPM_AUX_CTL_AUX_IF_MAC_OWNER);
            let crf = self.prph_r(if self.g3 { c::SD_REG_VER_GEN2 } else { c::SD_REG_VER });
            let wfpm = self.umac_r(c::WFPM_OTP_CFG1_ADDR);
            let id = c::map_crf(crf, wfpm);
            dnote!(self.bus, "IWL.crf crf={:#x} wfpm={:#x} rf_id={:#x}", crf, wfpm, id);
            if id != 0 {
                self.rf_id = id;
            }
        }
        let idx = match c::fw_index(self.hw_rev, self.rf_id) {
            Ok(i) => i,
            Err(w) => {
                dnote!(self.bus, "IWL.fw res=fail why={} hw_rev={:#x} rf_id={:#x}", w, self.hw_rev, self.rf_id);
                self.fail(FAIL_FWFILE, w);
                return;
            }
        };
        self.fw_idx = idx;
        let name = self.chip.fw_files[idx];
        let data = self.files.fw[idx];
        if name.is_empty() || data.is_empty() {
            dnote!(self.bus, "IWL.fw res=fail why=missing name={} hw_rev={:#x} rf_id={:#x}", name, self.hw_rev, self.rf_id);
            self.fail(FAIL_FWFILE, "missing");
            return;
        }
        match fw::parse(data) {
            Ok(im) => {
                dnote!(
                    self.bus,
                    "IWL.fw res=ok name={} ver={} lmac={} umac={} paging={} paging_size={} capa110={} rf_id={:#x}",
                    name,
                    im.ver,
                    im.n_lmac,
                    im.n_umac,
                    im.n_paging,
                    im.paging_size,
                    u8::from(im.has_capa(fw::CAPA_MLD_API)),
                    self.rf_id
                );
                if D_FW + im.dma_bytes() > self.bus.dma_size() {
                    self.fail(FAIL_DMA, "dma_small");
                    return;
                }
                if self.g3 && (im.iml_len == 0 || im.iml_len as usize > IML_MAX) {
                    // AX210 집안은 IML 이 있어야 ROM 이 펌웨어를 끌어올린다
                    dnote!(self.bus, "IWL.fw res=fail why=iml len={}", im.iml_len);
                    self.fail(FAIL_FWFILE, "iml");
                    return;
                }
                if !im.has_capa(fw::CAPA_MLD_API) {
                    // 이 드라이버는 MLD 명령(MAC/LINK/STA_CONFIG)만 쓴다
                    self.fail(FAIL_FWFILE, "no_mld_api");
                    return;
                }
                self.file = data;
                self.img = im;
                let (t, r) = (im.tx_ant(), im.rx_ant());
                self.tx_ant = if t == 0 { 1 } else { t };
                self.rx_ant = if r == 0 { 1 } else { r };
                self.release();
                self.stage = Stage::StartHw;
            }
            Err(e) => {
                dnote!(self.bus, "IWL.fw res=fail why=parse err={:?} name={}", e, name);
                let _ = e;
                self.fail(FAIL_FWFILE, "parse");
            }
        }
    }

    /// `iwl_trans_pcie_gen2_start_fw` 앞부분: 준비는 끝남 → 인터럽트 지우기·RF 비트 → gen2 APM
    fn st_fw_prep(&mut self) {
        self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
        self.bus.w32(c::CSR_INT_MASK, 0);
        self.bus.w32(c::CSR_GP1_CLR, c::GP1_SW_BIT_RFKILL);
        self.bus.w32(c::CSR_GP1_CLR, c::GP1_CMD_BLOCKED);
        self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
        self.apm_bits();
        self.go_activate(Stage::FwNic);
    }

    /// NIC 설정·수신 링·명령 큐 (`iwl_pcie_gen2_nic_init`)
    fn st_fw_nic(&mut self) {
        // `iwl_mvm_nic_config` (AX210 집안은 하지 않는다)
        if !self.g3 {
            let phy = self.img.phy_sku;
            let mut v = self.hw_rev & c::HW_IF_MSK_MAC_STEP_DASH;
            v |= (phy & 3) << 10 | ((phy >> 2) & 3) << 14 | ((phy >> 4) & 3) << 12;
            let mask = c::HW_IF_MSK_MAC_STEP_DASH | c::HW_IF_MSK_PHY_TYPE | c::HW_IF_MSK_PHY_STEP | c::HW_IF_MSK_PHY_DASH | c::HW_IF_BIT_RADIO_SI | c::HW_IF_BIT_MAC_SI;
            let cur = self.bus.r32(c::CSR_HW_IF_CONFIG);
            self.bus.w32(c::CSR_HW_IF_CONFIG, (cur & !mask) | v);
        }
        self.bus.w8(c::CSR_INT_COALESCING, c::INT_TIMEOUT_DEF);
        // 그림자 레지스터 (`shadow_reg_enable`)
        self.set_bit(c::CSR_MAC_SHADOW_REG_CTRL, 0x800F_FFFF);
        // 수신: 상태·쓰인 칸 비우기, 빈 버퍼 채우기
        self.bus.dma_write(D_RB_STTS, &[0u8; 16]);
        self.bus.dma_write(D_USED_BD, &[0u8; RXN as usize * c::RX_CD_SIZE]);
        for i in 0..RXN {
            self.put_free_bd(i, i + 1);
        }
        self.rx_read = 0;
        self.rx_write = RX_FILL;
        self.rx_widx = 0;
        // 명령 큐
        self.bus.dma_write(D_CMDQ, &[0u8; CMDQ_N_G3 as usize * c::TFD_SIZE]);
        self.cmdq.wp = 0;
        self.cmdq.rp = 0;
        self.cmdq.live = true;
        self.sec_next = 0;
        self.fw_off = D_FW;
        self.stage = Stage::FwCopy;
    }

    /// 빈 칸 하나 (`iwl_pcie_restock_bd`: 22000 = 주소|vid 8 바이트, AX210 = 전달 칸 16 바이트)
    fn put_free_bd(&mut self, i: u32, vid: u32) {
        let pa = u64::from(self.bus.dma_addr(D_RXB + (vid as usize - 1) * RB_SIZE));
        if self.g3 {
            let mut d = [0u8; 16];
            c::rx_transfer_desc(&mut d, vid as u16, pa);
            self.bus.dma_write(D_FREE_BD + i as usize * 16, &d);
        } else {
            self.bus.dma_write(D_FREE_BD + i as usize * 8, &(pa | u64::from(vid)).to_le_bytes());
        }
    }

    /// 펌웨어 조각을 DMA 로 (한 번에 [`FW_SECS_PER_POLL`] 개)
    fn st_fw_copy(&mut self) {
        let total = self.img.total_secs();
        let mut n = 0;
        while n < FW_SECS_PER_POLL && self.sec_next < total {
            let Some(s) = self.img.sec(self.sec_next) else { break };
            let a = s.off as usize;
            let Some(d) = self.file.get(a..a + s.len as usize) else {
                self.fail(FAIL_FWFILE, "section_range");
                return;
            };
            self.bus.dma_write(self.fw_off, d);
            self.sec_pa[self.sec_next] = u64::from(self.bus.dma_addr(self.fw_off));
            self.fw_off += (s.len as usize + 0xFFF) & !0xFFF;
            self.sec_next += 1;
            n += 1;
        }
        self.secs_last_step = n;
        if self.sec_next >= total {
            dnote!(self.bus, "IWL.fwcopy res=ok secs={} bytes={}", total, self.fw_off - D_FW);
            self.stage = Stage::FwKick;
        }
    }

    /// 문맥 정보 → (22000: BA 레지스터 / AX210: 문맥 정보 v2·PRPH scratch·IML 주소 + 자동 부팅) → LTR → CPU 시작
    fn st_fw_kick(&mut self) {
        let (nl, nu) = (self.img.n_lmac, self.img.n_umac);
        let total = self.img.total_secs();
        let pa = |s: &Self, off: usize| u64::from(s.bus.dma_addr(off));
        let mut keep_busy = false;
        let ba;
        if self.g3 {
            // `iwl_pcie_ctxt_info_v2_alloc`: PRPH scratch (판·제어·빈 칸 링·펌웨어 조각 주소) · PRPH info 쪽 · 문맥 정보 v2 · IML
            let mut sc = [0u8; c::PRPH_SCRATCH_SIZE];
            let scd = c::Scratch {
                hw_rev: self.hw_rev,
                imr: self.chip.imr,
                free_bd: pa(self, D_FREE_BD),
                lmac: &self.sec_pa[..nl],
                umac: &self.sec_pa[nl..nl + nu],
                paging: &self.sec_pa[nl + nu..total],
            };
            c::prph_scratch(&mut sc, &scd);
            self.bus.dma_write(D_PRPH_SCRATCH, &sc);
            self.bus.dma_write(D_PRPH_INFO, &[0u8; 4096]);
            let mut b = [0u8; c::CTXT_V2_SIZE];
            let cv = c::CtxtV2 {
                prph_info: pa(self, D_PRPH_INFO),
                prph_scratch: pa(self, D_PRPH_SCRATCH),
                rb_stts: pa(self, D_RB_STTS),
                mtr: pa(self, D_CMDQ),
                mcr: pa(self, D_USED_BD),
                cmdq_size: self.cmdq.n,
                n_rbds: RXN,
            };
            c::ctxt_info_v2(&mut b, &cv);
            self.bus.dma_write(D_CTXT, &b);
            let (io, il) = (self.img.iml_off as usize, self.img.iml_len as usize);
            let Some(iml) = self.file.get(io..io + il) else {
                self.fail(FAIL_FWFILE, "iml_range");
                return;
            };
            self.bus.dma_write(D_IML, iml);
            self.bus.fence();
            // `iwl_pcie_ctxt_info_v2_kick`
            ba = pa(self, D_CTXT);
            let iml_pa = pa(self, D_IML);
            self.bus.w32(c::CSR_CTXT_INFO_ADDR, ba as u32);
            self.bus.w32(c::CSR_CTXT_INFO_ADDR + 4, (ba >> 32) as u32);
            self.bus.w32(c::CSR_IML_DATA_ADDR, iml_pa as u32);
            self.bus.w32(c::CSR_IML_DATA_ADDR + 4, (iml_pa >> 32) as u32);
            self.bus.w32(c::CSR_IML_SIZE_ADDR, il as u32);
            self.set_bit(c::CSR_CTXT_INFO_BOOT_CTRL, c::CSR_AUTO_FUNC_BOOT_ENA);
        } else {
            let mut b = [0u8; c::CTXT_INFO_SIZE];
            let ci = c::CtxtInfo {
                hw_rev: self.hw_rev,
                n_rbds: RXN,
                free_bd: pa(self, D_FREE_BD),
                used_bd: pa(self, D_USED_BD),
                rb_stts: pa(self, D_RB_STTS),
                cmdq: pa(self, D_CMDQ),
                cmdq_size: self.cmdq.n,
                lmac: &self.sec_pa[..nl],
                umac: &self.sec_pa[nl..nl + nu],
                paging: &self.sec_pa[nl + nu..total],
            };
            c::ctxt_info(&mut b, &ci);
            self.bus.dma_write(D_CTXT, &b);
            self.bus.fence();
            ba = pa(self, D_CTXT);
            self.bus.w32(c::CSR_CTXT_INFO_BA, ba as u32);
            self.bus.w32(c::CSR_CTXT_INFO_BA + 4, (ba >> 32) as u32);
        }
        // `iwl_pcie_set_ltr`
        match self.chip.kind {
            Kind::Ax200 | Kind::Ax210 => self.bus.w32(c::CSR_LTR_LONG_VAL_AD, c::LTR_VAL_250US),
            Kind::Ax201 => {
                self.prph_w(c::HPM_MAC_LTR_CSR, c::HPM_MAC_LRT_ENABLE_ALL);
                self.prph_w(c::HPM_UMAC_LTR, c::LTR_VAL_250US);
            }
            Kind::Ac3165 => {}
            Kind::Ax211 => {
                // ROM 이 LTR 을 잘못 두는 버그 — 호스트가 못 고치므로 IML 이 끝날 때까지 장치를 바쁘게 둔다
                self.bus.w32(c::CSR_MSIX_HW_INT_CAUSES_AD, c::MSIX_HW_INT_CAUSES_REG_IML);
                keep_busy = true;
            }
        }
        self.umac_w(c::UREG_CPU_INIT_RUN, 1);
        dnote!(self.bus, "IWL.kick res=ok ctxt={:#x} rbds={} v2={} iml={}", ba, RXN, u8::from(self.g3), self.img.iml_len);
        self.got_alive = false;
        if keep_busy {
            self.iml_t0 = self.bus.ms();
            self.stage = Stage::ImlWait;
        } else {
            self.set_deadline(ALIVE_TIMEOUT_MS);
            self.stage = Stage::AliveInt;
        }
    }

    /// AX211 IML 기다림 (리눅스 `iwl_pcie_spin_for_iml`, 최대 100 ms, 보통 20~30 ms).
    ///
    /// **바쁘게 도는 것은 [`Self::start`] (부팅 때 메인 코어) 안에서만이다.** 리눅스처럼 레지스터를 계속 읽어 장치·CPU 를 깨워 둔다.
    /// `poll` 길(다른 코어가 조금씩 부르는 길)에서는 한 번에 한 번만 보고 돌아간다 — 에뮬을 멈추지 않게.
    /// 시간이 넘어도 실패로 보지 않는다 (리눅스도 ALIVE 를 기다려 본다).
    fn st_iml_wait(&mut self, now: u32) {
        let mut done = false;
        let mut loops = 0u32;
        loop {
            if self.bus.r32(c::CSR_MSIX_HW_INT_CAUSES_AD) & c::MSIX_HW_INT_CAUSES_REG_IML != 0 {
                done = true;
                break;
            }
            let _ = self.bus.r32(c::CSR_LTR_LAST_MSG);
            loops += 1;
            if !self.in_start || self.bus.ms().wrapping_sub(self.iml_t0) >= IML_WAIT_MS {
                break;
            }
            self.bus.delay_us(5);
        }
        let waited = self.bus.ms().wrapping_sub(self.iml_t0);
        if done || waited >= IML_WAIT_MS {
            dnote!(self.bus, "IWL.iml res={} waited={} loops={} busy={}", if done { "ok" } else { "timeout" }, waited, loops, u8::from(self.in_start));
            let _ = (waited, loops);
            self.set_deadline(ALIVE_TIMEOUT_MS);
            self.stage = Stage::AliveInt;
        } else {
            let _ = now;
            self.after_ms(1);
        }
    }

    /// PNVM (리눅스 `iwl_pnvm_load`): 파일에서 SKU·MAC·RF 가 맞는 묶음을 찾아 DMA 에 두고 PRPH scratch 에 적은 뒤 문을 두드린다.
    /// 리눅스는 인텔 SKU 가 아니면(sku_id[2] ≠ 0) UEFI 변수에서 먼저 찾는다 — 여기는 USB 파일만 본다. Hr 라디오는 PNVM 이 없다(문은 두드림).
    fn st_pnvm(&mut self) {
        let sku = self.alive.sku_id;
        let mac_type = c::hw_rev_type(self.hw_rev) as u16;
        let rf_type = c::rf_type(self.rf_id) as u16;
        let file = self.files.pnvm[self.fw_idx];
        let name = self.chip.pnvm_files[self.fw_idx];
        if rf_type as u32 == c::RF_TYPE_GF {
            match fw::pnvm_find(file, sku, mac_type, rf_type) {
                Some(p) => {
                    let frag = self.img.has_capa(fw::CAPA_FRAGMENTED_PNVM);
                    let total: usize = p.chunks[..p.n].iter().map(|x| x.1 as usize).sum();
                    let mut off = D_PNVM + 0x1000; // 앞 4 KiB 는 조각 주소 표 (`iwl_prph_scratch_mem_desc_addr_array`)
                    let mut desc = [0u8; 8 * fw::PNVM_MAX_CHUNKS];
                    let mut ok = true;
                    for (i, &(o, l)) in p.chunks[..p.n].iter().enumerate() {
                        let (o, l) = (o as usize, l as usize);
                        let Some(d) = file.get(o..o + l) else {
                            ok = false;
                            break;
                        };
                        if off + l > D_PNVM + PNVM_MAX {
                            ok = false;
                            break;
                        }
                        self.bus.dma_write(off, d);
                        let a = u64::from(self.bus.dma_addr(off));
                        desc[i * 8..i * 8 + 8].copy_from_slice(&a.to_le_bytes());
                        // 조각마다 4 KiB 맞춤 (`frag`), 한 덩이면 바로 이어 붙인다 (`iwl_pcie_load_payloads_contig`)
                        off += if frag { (l + 0xFFF) & !0xFFF } else { l };
                    }
                    if ok {
                        let base = if frag {
                            self.bus.dma_write(D_PNVM, &desc);
                            u64::from(self.bus.dma_addr(D_PNVM))
                        } else {
                            u64::from(self.bus.dma_addr(D_PNVM + 0x1000))
                        };
                        let mut cfg = [0u8; 12];
                        cfg[..8].copy_from_slice(&base.to_le_bytes());
                        cfg[8..12].copy_from_slice(&(total as u32).to_le_bytes());
                        self.bus.dma_write(D_PRPH_SCRATCH + c::PRPH_SCRATCH_PNVM, &cfg);
                        self.bus.fence();
                        dnote!(self.bus, "IWL.pnvm res=load name={} chunks={} bytes={} frag={} ver={:#x}", name, p.n, total, u8::from(frag), p.version);
                    } else {
                        dnote!(self.bus, "IWL.pnvm res=fail why=range name={}", name);
                    }
                }
                None => {
                    let why = if file.is_empty() { "missing" } else { "no_match" };
                    dnote!(self.bus, "IWL.pnvm res=fail why={} name={} sku={:#x}:{:#x}:{:#x}", why, name, sku[0], sku[1], sku[2]);
                    let _ = why;
                }
            }
        } else {
            dnote!(self.bus, "IWL.pnvm res=skip rf={:#x}", rf_type);
        }
        self.pnvm_done = false;
        self.umac_w(c::UREG_DOORBELL_TO_ISR6, c::DOORBELL_PNVM);
        self.set_deadline(PNVM_TIMEOUT_MS);
        self.stage = Stage::PnvmWait;
    }

    fn write_widx(&mut self, force: bool) {
        let w = self.rx_write & !7;
        if force || w != self.rx_widx {
            self.bus.fence();
            self.bus.w32(c::RFH_Q0_FRBDCB_WIDX_TRG, w);
            self.rx_widx = w;
        }
    }

    /// ALIVE 실패 때 리눅스처럼 CPU 상태·PC 를 남긴다
    fn dump_alive_fail(&mut self) {
        let s1 = self.prph_r(c::UMAG_SB_CPU_1_STATUS);
        let s2 = self.prph_r(c::UMAG_SB_CPU_2_STATUS);
        let up = self.prph_r(c::UREG_UMAC_CURRENT_PC);
        let lp = self.prph_r(c::UREG_LMAC1_CURRENT_PC);
        dnote!(self.bus, "IWL.alive_dump sb1={:#x} sb2={:#x} umac_pc={:#x} lmac_pc={:#x} int={:#x}", s1, s2, up, lp, self.bus.r32(c::CSR_INT));
        let _ = (s1, s2, up, lp);
    }

    /// 펌웨어 오류 (`CSR_INT` SW_ERR·HW_ERR) → 오류 표를 남기고 실패
    fn check_fw_error(&mut self) -> bool {
        let int = self.bus.r32(c::CSR_INT);
        if int == 0xFFFF_FFFF || int & (c::INT_SW_ERR | c::INT_HW_ERR) == 0 {
            return false;
        }
        if !self.err_logged {
            self.err_logged = true;
            let a = self.alive;
            let mut l = [0u32; 32];
            let mut u = [0u32; 16];
            if a.lmac_err != 0 {
                self.sram_r(a.lmac_err, &mut l);
            }
            if a.umac_err != 0 {
                self.sram_r(a.umac_err, &mut u);
            }
            dnote!(self.bus, "IWL.fwerr int={:#x} lmac_ptr={:#x} umac_ptr={:#x}", int, a.lmac_err, a.umac_err);
            dnote!(self.bus, "IWL.fwerr lmac valid={:#x} id={:#x} w2={:#x} w3={:#x} w4={:#x} pc={:#x} w6={:#x} w7={:#x}", l[0], l[1], l[2], l[3], l[4], l[5], l[6], l[7]);
            dnote!(self.bus, "IWL.fwerr umac valid={:#x} id={:#x} w2={:#x} w3={:#x} w4={:#x} w5={:#x} w6={:#x} w7={:#x}", u[0], u[1], u[2], u[3], u[4], u[5], u[6], u[7]);
            // 마지막으로 보낸 명령 (리눅스 `iwl_fwrt_dump_*_error_log` 의 hcmd·last_cmd_id·cmd_header) 과 어느 단계였는지
            dnote!(self.bus, "IWL.fwerr step={} hcmd={:#x} last_cmd={:#x} log_pc={:#x}", self.sub, l[23], l[29], l[20]);
            dnote!(self.bus, "IWL.fwerr umac cmd_header={:#x} data3={:#x} isr={:#x}", u[13], u[8], u[14]);
            let _ = (l, u, int);
        }
        self.fail(FAIL_FWERR, "fw_error");
        true
    }

    // ------------------------------------------------------------ 명령
    /// 명령 하나를 명령 큐(0)에 올린다 (리눅스 `iwl_pcie_gen2_enqueue_hcmd`)
    fn send(&mut self, who: Own, id: u16, ver: u8, data: &[u8]) -> bool {
        let total = 8 + data.len();
        if self.pend.is_some() || total > CMD_SLOT || !self.cmdq.room() {
            return false;
        }
        let q = self.cmdq;
        let idx = q.idx();
        let slot = q.buf_at();
        let seq = q.wp & 0xFF; // QUEUE_TO_SEQ(0) | INDEX_TO_SEQ(write_ptr)
        let mut h = [0u8; 8];
        c::cmd_hdr(&mut h, id, seq, data.len() as u16, ver);
        self.bus.dma_write(slot, &h);
        self.bus.dma_write(slot + 8, data);
        let a = u64::from(self.bus.dma_addr(slot));
        let mut t = [0u8; c::TFD_SIZE];
        if total > c::FIRST_TB {
            c::tfd(&mut t, &[(a, c::FIRST_TB as u16), (a + c::FIRST_TB as u64, (total - c::FIRST_TB) as u16)]);
        } else {
            c::tfd(&mut t, &[(a, total as u16)]);
        }
        self.bus.dma_write(q.tfd + idx * c::TFD_SIZE, &t);
        self.bus.fence();
        self.cmdq.wp = q.inc(q.wp);
        self.bus.w32(c::HBUS_TARG_WRPTR, u32::from(self.cmdq.wp));
        let now = self.bus.ms();
        // 보낸 명령을 모두 남긴다 (펌웨어가 멈추면 바로 앞 줄이 범인)
        dnote!(self.bus, "IWL.cmd id={:#06x} len={} ver={} seq={}", id, data.len(), ver, seq);
        self.pend = Some(Pend { seq, id, who, t0: now, done: false });
        true
    }

    fn gate(&mut self, who: Own, now: u32) -> Gate {
        match self.pend {
            None => Gate::Go,
            Some(p) if p.who != who => Gate::Wait,
            Some(p) if p.done => {
                self.pend = None;
                Gate::Go
            }
            Some(p) if now.wrapping_sub(p.t0) > CMD_TIMEOUT_MS => {
                self.pend = None;
                Gate::Timeout(p.id)
            }
            Some(_) => Gate::Wait,
        }
    }

    /// 켜기 뒤 명령들 (`iwl_run_unified_mvm_ucode` → `iwl_mvm_up` → `add_interface`)
    fn st_init(&mut self, now: u32) {
        match self.gate(Own::Init, now) {
            Gate::Go => {}
            Gate::Wait => {
                self.after_ms(1);
                return;
            }
            Gate::Timeout(id) => {
                dnote!(self.bus, "IWL.cmd res=fail id={:#06x} why=timeout", id);
                let _ = id;
                self.fail(FAIL_CMD, "init_cmd");
                return;
            }
        }
        let mut b = [0u8; 256];
        let file = self.file;
        let ok = match self.sub {
            0 => {
                let n = c::init_ext_cfg(&mut b);
                self.send(Own::Init, c::C_INIT_EXTENDED_CFG, 0, &b[..n])
            }
            1 => {
                let n = c::zero4(&mut b);
                self.send(Own::Init, c::C_NVM_ACCESS_COMPLETE, 0, &b[..n])
            }
            2 => {
                // INIT_COMPLETE 알림 기다림
                if !self.init_done {
                    if self.sub == 2 && self.deadline == 0 {
                        self.set_deadline(INIT_TIMEOUT_MS);
                    }
                    if self.past_deadline() {
                        self.fail(FAIL_CMD, "init_complete");
                    } else {
                        self.after_ms(1);
                    }
                    return;
                }
                dnote!(self.bus, "IWL.init_complete res=ok");
                let n = c::zero4(&mut b);
                self.send(Own::Init, c::C_NVM_GET_INFO, 0, &b[..n])
            }
            3 => {
                let Some(nv) = c::parse_nvm(&self.rsp[..self.rsp_len]) else {
                    self.fail(FAIL_CMD, "nvm_short");
                    return;
                };
                self.nvm = nv;
                let s0 = self.bus.r32(c::CSR_MAC_ADDR_BASE + 8);
                let s1 = self.bus.r32(c::CSR_MAC_ADDR_BASE + 12);
                let mut m = c::flip_mac(s0, s1);
                if !c::mac_valid(&m) {
                    let o0 = self.bus.r32(c::CSR_MAC_ADDR_BASE);
                    let o1 = self.bus.r32(c::CSR_MAC_ADDR_BASE + 4);
                    m = c::flip_mac(o0, o1);
                }
                if !c::mac_valid(&m) {
                    self.fail(FAIL_MAC, "no_mac");
                    return;
                }
                self.mac = m;
                let ta = (nv.tx_chains as u8) & self.tx_ant;
                let ra = (nv.rx_chains as u8) & self.rx_ant;
                if ta != 0 {
                    self.tx_ant = ta;
                }
                if ra != 0 {
                    self.rx_ant = ra;
                }
                dnote!(self.bus, "IWL.nvm res=ok ver={} sku={:#x} tx={} rx={} lar={} mac={:02x}:{:02x}:{:02x}:..", nv.version, nv.mac_sku, self.tx_ant, self.rx_ant, u8::from(nv.lar), m[0], m[1], m[2]);
                let n = c::tx_ant(&mut b, self.tx_ant);
                self.send(Own::Init, c::C_TX_ANT, 0, &b[..n])
            }
            4 => {
                let n = c::bt_config(&mut b, self.img.has_capa(fw::CAPA_BT_MPLUT));
                self.send(Own::Init, c::C_BT_CONFIG, 0, &b[..n])
            }
            5 => {
                if !self.img.has_capa(fw::CAPA_SOC_LATENCY) {
                    self.sub += 1;
                    return;
                }
                let sv = self.img.cmd_ver(file, c::LONG, 0x0d, 0);
                let n = c::soc_config(&mut b, self.chip.lat, sv);
                self.send(Own::Init, c::C_SOC_CONFIG, 0, &b[..n])
            }
            6 => {
                // DQA 켜기 (`iwl_mvm_send_dqa_cmd`): 명령 큐 번호 0. 리눅스는 SOC 설정 뒤·전원 표 앞에서 보냄
                if !self.img.has_capa(fw::CAPA_DQA_SUPPORT) {
                    self.sub += 1;
                    return;
                }
                let n = c::dqa_enable(&mut b);
                self.send(Own::Init, c::C_DQA_ENABLE, 0, &b[..n])
            }
            7 => {
                let n = c::power_device(&mut b);
                self.send(Own::Init, c::C_POWER_TABLE, 0, &b[..n])
            }
            8 => {
                if !(self.img.has_capa(fw::CAPA_LAR_SUPPORT) && self.nvm.lar) {
                    self.sub += 1;
                    return;
                }
                let src = if self.img.has_capa(fw::CAPA_LAR_SUPPORT_V3) { c::MCC_SOURCE_GET_CURRENT } else { c::MCC_SOURCE_OLD_FW };
                let n = c::mcc_update(&mut b, *b"ZZ", src);
                self.mcc_sent = self.send(Own::Init, c::C_MCC_UPDATE, 0, &b[..n]);
                self.mcc_sent
            }
            9 => {
                // MCC 응답의 채널 표에서 쓸 수 있는 5 GHz 채널 (리눅스 `iwl_parse_nvm_mcc_info`). 응답이 없으면 2.4 GHz 만.
                if core::mem::take(&mut self.mcc_sent)
                    && let Some((cc, m)) = c::parse_mcc_5g(&self.rsp[..self.rsp_len], self.mcc_rsp_ver())
                {
                    self.ch5 = m;
                    dnote!(self.bus, "IWL.mcc cc={}{} ch5={} mask={:#x}", char::from(cc[0]), char::from(cc[1]), m.count_ones(), m);
                }
                let n = c::scan_cfg(&mut b, self.tx_ant, self.rx_ant);
                self.send(Own::Init, c::C_SCAN_CFG, 0, &b[..n])
            }
            10 => {
                let mac = self.mac;
                let n = c::mac_config(&mut b, c::ACT_ADD, &mac, false, 0);
                self.send(Own::Init, c::C_MAC_CONFIG, 0, &b[..n])
            }
            11 => {
                let mac = self.mac;
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_ADD, phy_id: c::CTXT_INVALID, mac: &mac, modify: 0, active: false, bi: 0, dtim: 0 });
                self.send(Own::Init, c::C_LINK_CONFIG, 0, &b[..n])
            }
            _ => {
                dnote!(self.bus, "IWL.ready res=ok chip={} fw={}", self.chip.name, self.img.ver);
                // 펌웨어가 알려 주는 명령 판과 우리 명령 모양(크기)이 맞는지 한 번에 본다. 다르면 그 명령에서 펌웨어가 멈출 수 있음 (12/18 MCC 길이 일)
                for &(name, grp, cmd, ok) in c::CMD_VER_EXPECT {
                    let got = self.img.cmd_ver(file, grp, cmd, 0);
                    if !ok.contains(&got) {
                        dnote!(self.bus, "IWL.ver differs cmd={} grp={} id={:#x} fw={} ours={:?}", name, grp, cmd, got, ok);
                    }
                }
                self.stage = Stage::Done;
                self.state = DevState::Ready;
                return;
            }
        };
        if ok {
            self.sub += 1;
            if self.sub == 2 {
                self.deadline = 0;
            }
        } else {
            self.after_ms(1);
        }
    }

    // ------------------------------------------------------------ 수신
    fn rx_poll(&mut self, now: u32) {
        let mut st = [0u8; 2];
        self.bus.dma_read(D_RB_STTS, &mut st);
        let closed = u32::from(u16::from_le_bytes(st) & 0xFFF) % RXN;
        let mut n = 0;
        while self.rx_read != closed && n < RX_BUDGET {
            // 쓰인 칸: 22000 = vid u32, AX210 = 완료 칸 32 바이트의 rbid u16 (+4)
            let mut u = [0u8; 4];
            if self.g3 {
                self.bus.dma_read(D_USED_BD + self.rx_read as usize * c::RX_CD_SIZE + 4, &mut u[..2]);
            } else {
                self.bus.dma_read(D_USED_BD + self.rx_read as usize * 4, &mut u);
            }
            let vid = u32::from_le_bytes(u) & 0xFFF;
            if (1..=RXN).contains(&vid) {
                let mut rb = [0u8; RB_SIZE];
                self.bus.dma_read(D_RXB + (vid as usize - 1) * RB_SIZE, &mut rb);
                self.rb = rb;
                self.rx_rb(now);
                // 같은 버퍼를 다시 빈 칸으로
                let w = self.rx_write % RXN;
                self.put_free_bd(w, vid);
                self.rx_write = (self.rx_write + 1) % RXN;
            } else {
                self.rx_bad += 1;
            }
            self.rx_read = (self.rx_read + 1) % RXN;
            n += 1;
        }
        if n > 0 && self.stage as u8 > Stage::AliveInt as u8 {
            self.write_widx(false);
        }
    }

    /// 수신 버퍼 하나 안의 패킷들 (`iwl_pcie_rx_handle_rb`)
    fn rx_rb(&mut self, now: u32) {
        let mut off = 0usize;
        while off + 12 < RB_SIZE {
            let lnf = c::get32(&self.rb, off);
            if lnf == c::FRAME_INVALID {
                break;
            }
            let len = (lnf & 0x3FFF) as usize;
            if len < 4 || off + 4 + len > RB_SIZE {
                break;
            }
            self.rx_packet(now, off + 4, len);
            if self.g3 {
                // AX210 집안은 버퍼 하나에 패킷 하나뿐
                break;
            }
            off += (len + 4).div_ceil(c::FRAME_ALIGN) * c::FRAME_ALIGN;
        }
    }

    /// 패킷 하나: `p` = 명령 머리 자리, `len` = 머리 포함 길이
    fn rx_packet(&mut self, now: u32, p: usize, len: usize) {
        let cmd = self.rb[p];
        let grp = self.rb[p + 1];
        let seq = c::get16(&self.rb, p + 2);
        let pl = p + 4;
        let plen = len - 4;
        let legacy = grp == 0 || grp == 1;
        if legacy && cmd == c::TX_CMD {
            self.tx_resp(pl, plen);
            return;
        }
        if seq & c::SEQ_RX_FRAME == 0 {
            // 명령 응답 (큐 0)
            if (seq >> 8) & 0x1F == 0
                && let Some(pd) = self.pend.as_mut()
                && pd.seq == seq & 0xFF
                && !pd.done
            {
                pd.done = true;
                let n = plen.min(self.rsp.len());
                self.rsp[..n].copy_from_slice(&self.rb[pl..pl + n]);
                self.rsp_len = n;
                // 명령은 한 번에 하나뿐이라 응답이 오면 큐가 빈다
                self.cmdq.rp = self.cmdq.wp;
            }
            return;
        }
        self.rx_notifs += 1;
        if legacy {
            match cmd {
                c::ALIVE => {
                    if let Some(a) = c::parse_alive(&self.rb[pl..pl + plen]) {
                        self.alive = a;
                        self.got_alive = true;
                    } else {
                        dnote!(self.bus, "IWL.alive res=fail why=short len={}", plen);
                    }
                }
                c::INIT_COMPLETE => self.init_done = true,
                c::RX_MPDU => self.rx_mpdu(now, pl, plen),
                c::SCAN_COMPLETE_UMAC => {
                    let st = self.rb.get(pl + 6).copied().unwrap_or(0);
                    dnote!(self.bus, "IWL.scan_done status={} aps={}", st, self.aps.len());
                    let _ = st;
                    self.scan_done = true;
                }
                c::REPLY_ERROR => {
                    dnote!(self.bus, "IWL.reply_error w0={:#x} w1={:#x}", c::get32(&self.rb, pl), c::get32(&self.rb, pl + 4));
                }
                _ => {}
            }
        } else if c::wide(grp, cmd) == c::N_PNVM_INIT_COMPLETE {
            self.pnvm_status = c::get32(&self.rb, pl);
            self.pnvm_done = true;
        } else if c::wide(grp, cmd) == c::N_SESSION_PROTECTION {
            let start = c::get32(&self.rb, pl + 8);
            dnote!(self.bus, "IWL.prot status={} start={}", c::get32(&self.rb, pl + 4), start);
            self.prot_started = start != 0;
        }
    }

    fn tx_resp(&mut self, pl: usize, plen: usize) {
        let Some((st, q, ssn)) = c::parse_tx_resp(&self.rb[pl..pl + plen]) else { return };
        self.tx_done += 1;
        if st & 0xFF != c::TX_STATUS_SUCCESS && st & 0xFF != c::TX_STATUS_DIRECT_DONE {
            dnote!(self.bus, "IWL.tx res=fail status={:#x} q={}", st, q);
        }
        for t in [&mut self.mgq, &mut self.dq] {
            if t.live && t.id == q {
                let target = ssn & (t.n - 1);
                let mut k = 0;
                while (u32::from(t.rp) & (t.n - 1)) != target && t.rp != t.wp && k < t.n {
                    t.rp = t.inc(t.rp);
                    k += 1;
                }
            }
        }
    }

    fn rx_mpdu(&mut self, now: u32, pl: usize, plen: usize) {
        let Some(d) = c::parse_rx_mpdu(&self.rb[pl..pl + plen], self.g3) else { return };
        if d.status & (c::RX_STATUS_CRC_OK | c::RX_STATUS_OVERRUN_OK) != (c::RX_STATUS_CRC_OK | c::RX_STATUS_OVERRUN_OK) {
            self.rx_bad += 1;
            return;
        }
        let start = pl + d.hdr_off;
        if d.len < 10 || start + d.len + if d.pad { 2 } else { 0 } > pl + plen || d.len > self.fr.len() {
            self.rx_bad += 1;
            return;
        }
        // 머리 뒤 2 바이트 채움을 걷어낸다 (`IWL_RX_MPDU_MFLG2_PAD`)
        if d.pad && d.hdr_len > 0 && d.hdr_len < d.len {
            let h = d.hdr_len;
            self.fr[..h].copy_from_slice(&self.rb[start..start + h]);
            self.fr[h..d.len].copy_from_slice(&self.rb[start + h + 2..start + d.len + 2]);
        } else {
            self.fr[..d.len].copy_from_slice(&self.rb[start..start + d.len]);
        }
        self.fr_len = d.len;
        self.rx_frames += 1;
        self.rx_frame(now, d.chan, d.rssi, d.status & c::RX_STATUS_DECRYPTED != 0);
    }

    fn rx_frame(&mut self, now: u32, chan: u8, rssi: i32, hw_dec: bool) {
        let flen = self.fr_len;
        let f0 = self.fr[0];
        let ty = (f0 >> 2) & 3;
        let st = (f0 >> 4) & 15;
        if ty == 0 && (st == 8 || st == 5) && flen >= 36 {
            let f = &self.fr[..flen];
            if st == 8 && self.linked && f[16..22] == self.tgt.bssid {
                self.last_bcn = now;
                self.saw_bcn = true;
            }
            let freq = dot11::chan_freq(u32::from(chan));
            if let Some(mut ap) = dot11::parse_beacon(f, freq, rssi) {
                if ap.chan == 0 {
                    ap.chan = u32::from(chan);
                }
                if self.chan_ok(ap.chan) {
                    self.aps.add(&ap);
                }
            }
            return;
        }
        if !self.listen || (ty == 0 && st == 4) || flen < 24 {
            return;
        }
        let a1 = &self.fr[4..10];
        let ok_dest = if a1[0] & 1 != 0 { self.bcq } else { a1 == self.mac };
        if !ok_dest {
            return;
        }
        if ty == 0 {
            if flen < 26 || self.fr[10..16] != self.tgt.bssid {
                return;
            }
            let d = &self.fr[..flen];
            match f0 {
                0xB0 if flen >= 30 => self.auth_status = Some(u16::from(d[28]) | u16::from(d[29]) << 8),
                0x10 if flen >= 30 => self.assoc_status = Some((u16::from(d[26]) | u16::from(d[27]) << 8, (u16::from(d[28]) | u16::from(d[29]) << 8) & 0x3FFF)),
                0xC0 | 0xA0 => {
                    self.deauthed = true;
                    if self.linked {
                        dnote!(self.bus, "IWL.link res=down why=deauth");
                        self.lost = true;
                    }
                }
                _ => {}
            }
        } else if ty == 2 {
            self.rx_data(flen, hw_dec);
        }
    }

    /// 받은 데이터 프레임 → (복호) → 이더넷 프레임으로 줄에 넣는다 (mt7921 과 같은 규칙)
    fn rx_data(&mut self, flen: usize, hw_dec: bool) {
        let f = &self.fr[..flen];
        let hl = 24 + if f[0] & 0x80 != 0 { 2 } else { 0 };
        if flen < hl + 8 || f[1] & 3 != 2 || (f[0] >> 4) & 4 != 0 || f[10..16] != self.tgt.bssid {
            return;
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
            return;
        }
        if !protected && !hw_dec && self.tk.is_some() && !eapol {
            return;
        }
        if f[16..22] == self.mac {
            return;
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
    fn tx_stale(&mut self, now: u32) {
        for t in [&mut self.mgq, &mut self.dq] {
            if t.live && t.rp != t.wp && now.wrapping_sub(t.t_last) > TX_STALE_MS {
                t.rp = t.wp;
            }
        }
    }

    /// 802.11 프레임 하나 (리눅스 `iwl_txq_gen2_tx`: TB0 = 앞 20 바이트, TB1 = 나머지 명령 + 802.11 머리, TB2 = 몸)
    fn tx_frame(&mut self, data: bool, fr: &[u8], flags: u32, rate: u32) -> bool {
        let hl = 24usize;
        let q = if data { self.dq } else { self.mgq };
        // AX210 집안은 TX_CMD v10 (머리 32), 22000 은 v9 (머리 24)
        let dh = if self.g3 { c::TX_DEV_HDR_GEN3 } else { c::TX_DEV_HDR };
        if !q.live || fr.len() < hl || dh + fr.len() > q.slot || !q.room() {
            return false;
        }
        let idx = q.idx();
        let slot = q.buf_at();
        let mut h = [0u8; c::TX_DEV_HDR_GEN3];
        let seq = ((q.id & 0x1F) << 8) | (q.wp & 0xFF);
        if self.g3 {
            c::tx_cmd_gen3(&mut h, seq, fr.len() as u16, hl, flags, rate);
        } else {
            c::tx_cmd(&mut h, seq, fr.len() as u16, hl, flags, rate);
        }
        self.bus.dma_write(slot, &h[..dh]);
        self.bus.dma_write(slot + dh, fr);
        let a = u64::from(self.bus.dma_addr(slot));
        let tb1 = (dh + hl - c::FIRST_TB) as u16;
        let body = fr.len() - hl;
        let mut tbs = [(a, c::FIRST_TB as u16), (a + c::FIRST_TB as u64, tb1), (a + (dh + hl) as u64, body as u16)];
        let nt = if body > 0 { 3 } else { 2 };
        if body == 0 {
            tbs[2] = (0, 0);
        }
        let mut t = [0u8; c::TFD_SIZE];
        c::tfd(&mut t, &tbs[..nt]);
        self.bus.dma_write(q.tfd + idx * c::TFD_SIZE, &t);
        let bce = if self.g3 { c::bc_entry_gen3(fr.len(), nt) } else { c::bc_entry(fr.len(), nt) };
        self.bus.dma_write(q.bc + idx * 2, &bce.to_le_bytes());
        self.bus.fence();
        let now = self.bus.ms();
        let t = if data { &mut self.dq } else { &mut self.mgq };
        t.wp = t.inc(t.wp);
        t.t_last = now;
        let v = u32::from(t.wp) | u32::from(t.id) << 16;
        self.bus.w32(c::HBUS_TARG_WRPTR, v);
        true
    }

    fn next_seq(&mut self, fr: &mut [u8]) {
        let sq = ((self.seq & 0xFFF) << 4).to_le_bytes();
        self.seq = self.seq.wrapping_add(1);
        fr[22] = sq[0];
        fr[23] = sq[1];
    }

    /// 관리 프레임: 관리 큐, CCK 1M, 높은 우선
    fn tx_mgmt(&mut self, fr: &mut [u8]) -> bool {
        self.next_seq(fr);
        let r = c::mgmt_rate(self.tgt.chan);
        self.tx_frame(false, fr, c::TX_FLAGS_CMD_RATE | c::TX_FLAGS_ENCRYPT_DIS, r)
    }

    /// MCC 응답 판 (리눅스 `iwl_mvm_update_mcc` 의 고르기)
    fn mcc_rsp_ver(&self) -> u8 {
        let n = self.img.notif_ver(self.file, c::LONG, 0xC8, 0);
        if n >= 8 {
            n
        } else if self.img.has_capa(fw::CAPA_MCC_11AX) {
            4
        } else {
            3
        }
    }

    /// 쓸 수 있는 채널인가: 2.4 GHz 1~13, 5 GHz 는 MCC 가 허락한 것
    fn chan_ok(&self, ch: u32) -> bool {
        (1..=13).contains(&ch) || c::CH5.iter().position(|&x| u32::from(x) == ch).is_some_and(|k| self.ch5 >> k & 1 != 0)
    }

    /// 데이터 프레임 (이더넷 → 802.11, 짝 키가 있으면 CCMP). EAPOL 은 CCK 1M·높은 우선, 나머지는 OFDM 6M 고정.
    fn tx_data(&mut self, eth: &[u8]) -> bool {
        let mut fr = [0u8; 1800];
        let n = dot11::eth_to_data(eth, &self.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
        self.next_seq(&mut fr);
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
        let base = c::TX_FLAGS_CMD_RATE | c::TX_FLAGS_ENCRYPT_DIS;
        if eapol { self.tx_frame(true, &out[..total], base, c::mgmt_rate(self.tgt.chan)) } else { self.tx_frame(true, &out[..total], base, c::RATE_OFDM6) }
    }

    // ------------------------------------------------------------ 스캔
    fn scan_poll(&mut self, now: u32) {
        if !self.scan_active {
            return;
        }
        match self.gate(Own::Scan, now) {
            Gate::Go => {}
            Gate::Wait => return,
            Gate::Timeout(id) => {
                dnote!(self.bus, "IWL.cmd res=fail id={:#06x} why=timeout", id);
                let _ = id;
                self.scan_active = false;
                return;
            }
        }
        if !self.scan_sent {
            let mut b = [0u8; c::SCAN_REQ_SIZE];
            let ver = self.img.cmd_ver(self.file, c::LONG, 0x0d, 15);
            let mut chans = [0u8; 13 + c::CH5.len()];
            let mut nc = 0;
            for ch in 1..=13u8 {
                chans[nc] = ch;
                nc += 1;
            }
            for (k, &ch) in c::CH5.iter().enumerate() {
                if self.ch5 >> k & 1 != 0 {
                    chans[nc] = ch;
                    nc += 1;
                }
            }
            let n = c::scan_req(&mut b, self.scan_uid, &chans[..nc], ver);
            self.scan_done = false;
            if self.send(Own::Scan, c::C_SCAN_REQ_UMAC, 0, &b[..n]) {
                self.scan_sent = true;
                self.scan_deadline = now.wrapping_add(SCAN_PASS_MS);
                dnote!(self.bus, "IWL.scan res=start pass={} ver={}", self.scan_pass, ver);
            }
            return;
        }
        let timeout = (now.wrapping_sub(self.scan_deadline) as i32) >= 0;
        if self.scan_done || timeout {
            if timeout && !self.scan_done {
                let mut b = [0u8; 8];
                let n = c::scan_abort(&mut b, self.scan_uid);
                let _ = self.send(Own::Scan, c::C_SCAN_ABORT_UMAC, 0, &b[..n]);
                dnote!(self.bus, "IWL.scan res=timeout pass={}", self.scan_pass);
            }
            self.scan_pass += 1;
            self.scan_sent = false;
            if self.scan_pass >= SCAN_PASSES {
                self.scan_active = false;
            }
        }
    }

    // ------------------------------------------------------------ 접속
    fn cx_fail(&mut self, code: i32, stage: &str) {
        dnote!(self.bus, "IWL.conn res=fail stage={} code={}", stage, code);
        let _ = stage;
        self.want_cx = false;
        self.cx = Cx::Failed(code);
    }

    fn cx_poll(&mut self, now: u32) {
        if matches!(self.cx, Cx::Idle | Cx::Done | Cx::Failed(_)) {
            return;
        }
        let waiting_frame = matches!(self.cx, Cx::Prot(_) | Cx::Auth(..) | Cx::Assoc(..));
        if !waiting_frame {
            match self.gate(Own::Cx, now) {
                Gate::Go => {}
                Gate::Wait => return,
                Gate::Timeout(id) => {
                    dnote!(self.bus, "IWL.cmd res=fail id={:#06x} why=timeout", id);
                    let _ = id;
                    self.cx_fail(3, "cmd");
                    return;
                }
            }
        } else if self.pend.is_some_and(|p| p.who == Own::Cx) {
            // 프레임 단계에 명령은 없다
            let _ = self.gate(Own::Cx, now);
        }
        match self.cx {
            Cx::Tear(k) => self.cx_tear(k),
            Cx::Setup(k) => self.cx_setup(k, now),
            Cx::Prot(t0) => {
                if self.prot_started {
                    dnote!(self.bus, "IWL.prot res=ok ch={}", self.tgt.chan);
                    self.cx = Cx::Auth(0, 0);
                } else if now.wrapping_sub(t0) > PROT_WAIT_MS {
                    // 리눅스도 알림이 없으면 그대로 인증을 보낸다
                    dnote!(self.bus, "IWL.prot res=timeout ch={}", self.tgt.chan);
                    self.cx = Cx::Auth(0, 0);
                }
            }
            Cx::Auth(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 40];
                    let n = dot11::build_auth(&mut fr, &self.tgt.bssid, &self.mac);
                    self.auth_status = None;
                    self.deauthed = false;
                    let _ = self.tx_mgmt(&mut fr[..n]);
                    self.cx = Cx::Auth(tr, now.max(1));
                    return;
                }
                if let Some(s) = self.auth_status {
                    dnote!(self.bus, "IWL.auth try={} status={:04x}", tr, s);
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
                    let _ = self.tx_mgmt(&mut fr[..n]);
                    self.cx = Cx::Assoc(tr, now.max(1));
                    return;
                }
                if let Some((s, aid)) = self.assoc_status {
                    dnote!(self.bus, "IWL.assoc try={} status={:04x} aid={:04x}", tr, s, aid);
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

    /// 접속 준비 (리눅스 `assign_vif_chanctx` → `sta_state(NONE)` → 큐 → `mgd_prepare_tx`)
    fn cx_setup(&mut self, k: u8, now: u32) {
        let mut b = [0u8; 256];
        let mac = self.mac;
        let bssid = self.tgt.bssid;
        let ok = match k {
            0 => {
                let n = c::phy_context(&mut b, c::ACT_ADD, self.tgt.chan as u8);
                self.have |= HAVE_PHY;
                self.send(Own::Cx, c::C_PHY_CONTEXT, 0, &b[..n])
            }
            1 => {
                let n = c::rlc_config(&mut b, 0, self.rx_ant);
                // RLC 는 명령 판 2 를 머리에 적는다 (`iwl_cmd_id(RLC_CONFIG_CMD, DATA_PATH_GROUP, 2)`)
                self.send(Own::Cx, c::C_RLC_CONFIG, 2, &b[..n])
            }
            2 => {
                // 리눅스 `iwl_mvm_mld_assign_vif_chanctx` "send it first with phy context ID": 꺼진 채로 phy 만 정함.
                // phy_id 는 링크가 꺼져 있을 때만 바뀌고, 켜는 명령에 같이 넣으면 무시됨 (mac-cfg.h) — 그램 AX211 UMAC 오류 0x330F
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_MODIFY, phy_id: 0, mac: &mac, modify: 0, active: false, bi: 0, dtim: 0 });
                self.have |= HAVE_LINK;
                self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n])
            }
            3 => {
                // 리눅스 `iwl_mvm_mld_assign_vif_chanctx`: 켜기 + 속도만. 비콘 시간(BEACON_TIMING)은 결합 뒤 한 번만 바꿀 수 있어
                // 결합 전에 넣으면 펌웨어가 멈춤 (2026-12-18 그램 AX211 펌웨어 89 실측: UMAC 오류 0x330F, LINK_CONFIG)
                let m = c::LINK_MODIFY_ACTIVE | c::LINK_MODIFY_RATES;
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_MODIFY, phy_id: 0, mac: &mac, modify: m, active: true, bi: 100, dtim: 100 });
                self.have |= HAVE_LINK;
                self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n])
            }
            4 => {
                let n = c::sta_config(&mut b, 0, &bssid, 0);
                self.have |= HAVE_STA;
                self.send(Own::Cx, c::C_STA_CONFIG, 0, &b[..n])
            }
            5 => {
                // 리눅스는 STA 를 넣은 바로 뒤 TLC(속도 고르기) 설정을 보낸다 (`iwl_mvm_rs_fw_rate_init`, mac80211.c). 우리는 고정 속도로 보내지만 리눅스 순서를 따름
                let n = c::tlc_config(&mut b, 0, self.tx_ant, self.tgt.chan > 14);
                self.send(Own::Cx, c::C_TLC_CONFIG, 0, &b[..n])
            }
            6 => {
                let bc = u64::from(self.bus.dma_addr(D_MGQ_BC));
                let tq = u64::from(self.bus.dma_addr(D_MGQ));
                self.bus.dma_write(D_MGQ, &[0u8; TXQ_N_G3 as usize * c::TFD_SIZE]);
                let n = c::scd_queue_add(&mut b, 1, 15, self.mgq.n, bc, tq);
                self.send(Own::Cx, c::C_SCD_QUEUE_CONFIG, 0, &b[..n])
            }
            7 => {
                let Some((qn, wp)) = c::parse_queue_rsp(&self.rsp[..self.rsp_len]) else {
                    self.cx_fail(5, "queue_mgmt");
                    return;
                };
                self.mgq.id = qn;
                self.mgq.wp = wp & self.mgq.wrap;
                self.mgq.rp = self.mgq.wp;
                self.mgq.live = true;
                self.have |= HAVE_QM;
                let bc = u64::from(self.bus.dma_addr(D_DQ_BC));
                let tq = u64::from(self.bus.dma_addr(D_DQ));
                self.bus.dma_write(D_DQ, &[0u8; TXQ_N_G3 as usize * c::TFD_SIZE]);
                let n = c::scd_queue_add(&mut b, 1, 0, self.dq.n, bc, tq);
                self.send(Own::Cx, c::C_SCD_QUEUE_CONFIG, 0, &b[..n])
            }
            8 => {
                let Some((qn, wp)) = c::parse_queue_rsp(&self.rsp[..self.rsp_len]) else {
                    self.cx_fail(5, "queue_data");
                    return;
                };
                self.dq.id = qn;
                self.dq.wp = wp & self.dq.wrap;
                self.dq.rp = self.dq.wp;
                self.dq.live = true;
                self.have |= HAVE_QD;
                dnote!(self.bus, "IWL.queues res=ok mgmt={} data={}", self.mgq.id, self.dq.id);
                self.prot_started = false;
                let n = c::session_prot(&mut b, c::ACT_ADD, PROT_MS);
                self.send(Own::Cx, c::C_SESSION_PROTECTION, 0, &b[..n])
            }
            _ => {
                self.cx = Cx::Prot(now);
                return;
            }
        };
        if ok {
            self.cx = Cx::Setup(k + 1);
        }
    }

    /// 결합 뒤 (리눅스 `sta_state(ASSOC)` → `bss_info_changed(ASSOC)`): STA(aid) → MAC(결합) → LINK(비콘 시간)
    fn cx_bss(&mut self, k: u8, now: u32) {
        let mut b = [0u8; 256];
        let mac = self.mac;
        let bssid = self.tgt.bssid;
        let ok = match k {
            0 => {
                let n = c::sta_config(&mut b, 0, &bssid, self.aid);
                self.send(Own::Cx, c::C_STA_CONFIG, 0, &b[..n])
            }
            1 => {
                let n = c::mac_config(&mut b, c::ACT_MODIFY, &mac, true, self.aid);
                self.have |= HAVE_ASSOC;
                self.send(Own::Cx, c::C_MAC_CONFIG, 0, &b[..n])
            }
            2 => {
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_MODIFY, phy_id: 0, mac: &mac, modify: c::LINK_MODIFY_QOS, active: true, bi: 100, dtim: 100 });
                self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n])
            }
            _ => {
                dnote!(self.bus, "IWL.conn res=ok ch={} aid={}", self.tgt.chan, self.aid);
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

    /// 앞 접속 정리 (올린 것만 거꾸로): 큐 둘 → STA → LINK 끔 → PHY → MAC(결합 아님)
    fn cx_tear(&mut self, k: u8) {
        let mut b = [0u8; 256];
        let mac = self.mac;
        let (bit, ok) = match k {
            0 if self.have & HAVE_QD != 0 => {
                let n = c::scd_queue_remove(&mut b, 1, 0);
                (HAVE_QD, self.send(Own::Cx, c::C_SCD_QUEUE_CONFIG, 0, &b[..n]))
            }
            1 if self.have & HAVE_QM != 0 => {
                let n = c::scd_queue_remove(&mut b, 1, 15);
                (HAVE_QM, self.send(Own::Cx, c::C_SCD_QUEUE_CONFIG, 0, &b[..n]))
            }
            2 if self.have & HAVE_STA != 0 => {
                let n = c::sta_remove(&mut b, 0);
                (HAVE_STA, self.send(Own::Cx, c::C_STA_REMOVE, 0, &b[..n]))
            }
            3 if self.have & HAVE_LINK != 0 => {
                // 리눅스 link.c: 끌 때도 phy_id 는 진짜 번호 그대로
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_MODIFY, phy_id: 0, mac: &mac, modify: c::LINK_MODIFY_ACTIVE, active: false, bi: 0, dtim: 0 });
                (HAVE_LINK, self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n]))
            }
            // 리눅스 `iwl_mvm_mld_unassign_vif_chanctx`: 링크를 지웠다 다시 넣어 펌웨어 상태를 비운 뒤에 phy 를 지운다
            4 if self.have & HAVE_PHY != 0 => {
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_REMOVE, phy_id: c::CTXT_INVALID, mac: &mac, modify: 0, active: false, bi: 0, dtim: 0 });
                (0, self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n]))
            }
            5 if self.have & HAVE_PHY != 0 => {
                let n = c::link_config(&mut b, &c::Link { action: c::ACT_ADD, phy_id: c::CTXT_INVALID, mac: &mac, modify: 0, active: false, bi: 0, dtim: 0 });
                (0, self.send(Own::Cx, c::C_LINK_CONFIG, 0, &b[..n]))
            }
            6 if self.have & HAVE_PHY != 0 => {
                let n = c::phy_context(&mut b, c::ACT_REMOVE, self.tgt.chan as u8);
                (HAVE_PHY, self.send(Own::Cx, c::C_PHY_CONTEXT, 0, &b[..n]))
            }
            7 if self.have & HAVE_ASSOC != 0 => {
                let n = c::mac_config(&mut b, c::ACT_MODIFY, &mac, false, 0);
                (HAVE_ASSOC, self.send(Own::Cx, c::C_MAC_CONFIG, 0, &b[..n]))
            }
            0..=7 => (0, true),
            _ => {
                self.have = 0;
                self.mgq.live = false;
                self.dq.live = false;
                self.cx = if self.want_cx { Cx::Setup(0) } else { Cx::Idle };
                return;
            }
        };
        if ok {
            self.have &= !bit;
            self.cx = Cx::Tear(k + 1);
        }
    }

    fn reset_link(&mut self) {
        self.tk = None;
        self.gtk = None;
        self.rx_pn.reset();
        self.bcq = false;
        self.grp_tkip = false;
        self.txpn = [0; 6];
        self.port_open = false;
        self.linked = false;
        self.lost = false;
        self.aid = 0;
        self.rxq_head = 0;
        self.rxq_tail = 0;
    }
}

impl<B: Bus> WifiDev for Iwl<'_, B> {
    fn name(&self) -> &'static str {
        self.chip.name
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn poll(&mut self, _now: u32) {
        let now = self.bus.ms();
        match self.state {
            DevState::Off | DevState::Failed(_) => {}
            DevState::Starting => {
                if (now.wrapping_sub(self.wake) as i32) >= 0 {
                    self.init_step();
                }
            }
            DevState::Ready => {
                if self.check_fw_error() {
                    self.lost = self.linked;
                    return;
                }
                self.rx_poll(now);
                self.tx_stale(now);
                self.scan_poll(now);
                self.cx_poll(now);
                if self.linked && !self.lost && self.saw_bcn && now.wrapping_sub(self.last_bcn) > BEACON_LOSS_MS {
                    dnote!(self.bus, "IWL.link res=down why=no_beacon");
                    self.lost = true;
                }
            }
        }
    }

    fn state(&self) -> DevState {
        self.state
    }

    fn scan_start(&mut self) -> bool {
        if self.state != DevState::Ready || self.scan_active || self.linked || !matches!(self.cx, Cx::Idle | Cx::Failed(_) | Cx::Tear(_)) {
            return false;
        }
        self.aps.clear();
        self.scan_pass = 0;
        self.scan_sent = false;
        self.scan_done = false;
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
        if self.state != DevState::Ready || ssid.len() > 32 || !self.chan_ok(ap.chan) {
            return false;
        }
        if self.scan_active {
            // 스캔은 그만둔다 (진행 중이면 펌웨어가 끝낸다 — 응답만 버린다)
            self.scan_active = false;
            if self.pend.is_some_and(|p| p.who == Own::Scan) {
                self.pend = None;
            }
        }
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        self.reset_link();
        self.listen = true;
        self.want_cx = true;
        self.cx = if self.have != 0 { Cx::Tear(0) } else { Cx::Setup(0) };
        true
    }

    fn assoc_state(&self) -> AssocState {
        match self.cx {
            Cx::Idle => AssocState::Idle,
            Cx::Tear(_) if !self.want_cx => AssocState::Idle,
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
                return false;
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
        if self.state == DevState::Ready && (self.cx == Cx::Done || self.linked) && self.mgq.live {
            let mut fr = [0u8; 26];
            fr[0] = 0xC0;
            fr[4..10].copy_from_slice(&self.tgt.bssid);
            fr[10..16].copy_from_slice(&self.mac);
            fr[16..22].copy_from_slice(&self.tgt.bssid);
            fr[24] = 3;
            let _ = self.tx_mgmt(&mut fr);
        }
        if self.pend.is_some_and(|p| p.who == Own::Cx) {
            self.pend = None;
        }
        self.want_cx = false;
        self.listen = false;
        self.reset_link();
        self.cx = if self.have != 0 && self.state == DevState::Ready { Cx::Tear(0) } else { Cx::Idle };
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


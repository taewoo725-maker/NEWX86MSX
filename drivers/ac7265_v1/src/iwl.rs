// made in Kim.T.W. 수정일 : 2026-12-19
//! 칩 표 한 줄 — 붙박이 `rust/crates/wifi/src/iwl.rs` 에서 이 블록이 쓰는 것만 옮겼다 (`Kind`·`Chip`·`VENDOR`·`find_chip` 은 글자 그대로,
//! [`CHIPS`] 는 이 블록이 맡는 줄 하나만). 22000·AX210 드라이버(`Iwl`)는 이 블록에 없다 — 7000 집안은 [`crate::iwl7`] 이 맡는다.

use crate::iwl_cmd::Latency;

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
    /// AC 3165·7265D (7000 집안): 옛 1세대 전송·켜기용/본 펌웨어 둘 — [`crate::iwl7`] 드라이버가 맡는다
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
    /// USB 의 파일 이름 (기록에만 쓴다 — 블록은 파일 내용을 호스트에게서 받는다). 빈 이름 = 없음
    pub fw_files: [&'static str; 3],
    /// 같은 칸의 PNVM 파일 (Gf 라디오만; Hr 은 리눅스도 PNVM 이 없다)
    pub pnvm_files: [&'static str; 3],
    /// IMR 디버그 비트 (`imr_enabled` — 7A70·51F1)
    pub imr: bool,
}

/// 인텔 PCI 제조사 번호
pub const VENDOR: u16 = 0x8086;

const NO3: [&str; 3] = ["", "", ""];

/// **칩 표** — 붙박이 칩 표의 이 블록 줄 (`iwl7265d_2ac_cfg`, 펌웨어 `iwlwifi-7265D-29`)
pub const CHIPS: [Chip; 1] = [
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

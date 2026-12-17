// made in Kim.T.W. 수정일 : 2026-11-28
//! 칩 표 — PCI 장치 번호 → 계열, 칩 판(XID) → 이름·변종 깃발, 링크 상태 해석. 순수 표·계산(호스트에서 시험).
//!
//! 근거(레지스터 값·판 표는 사실만 참고): Redox `net/rtl8168d`(MIT) 레지스터 배치, OpenBSD `re(4)`(BSD) 판 표·변종 깃발,
//! OpenBSD `rge(4)`(ISC) RTL8125 판 표. Linux `r8169`(GPL-2.0)는 코드를 옮기지 않고 같은 사실만 교차 확인.
//! 정리: `docs\PCI유선랜_RTL8168_20261128.md`.

/// Realtek 제조사 번호
pub const VENDOR_REALTEK: u16 = 0x10EC;
/// Intel 제조사 번호 (e1000·e1000e)
pub const VENDOR_INTEL: u16 = 0x8086;
/// virtio 제조사 번호(Red Hat/Qumranet — QEMU·KVM 의 가상 랜카드)
pub const VENDOR_VIRTIO: u16 = 0x1AF4;

/// 드라이버 계열
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// RTL8111/8168/8411 (기가비트, PCIe) 와 같은 레지스터 배치의 RTL8101/8102/8103/8105/8106(백메가)
    Rtl8168,
    /// RTL8125 (2.5GbE)
    Rtl8125,
    /// virtio-net (QEMU·KVM 의 가상 랜카드, virtio 1.x PCI 모던 전송)
    Virtio,
    /// Intel 8254x 계열(82540EM·82545EM — QEMU `-device e1000`)
    E1000,
    /// Intel 82574L·82583V 계열(QEMU `-device e1000e`) — 같은 서술자, EEPROM·송수신 설정 레지스터가 조금 다름
    E1000e,
    /// 알아보지만 아직 구동 근거가 없음(RTL8126 5GbE·RTL8127 10GbE·Intel I217/I218/I219)
    Unsupported,
}

/// PCI 장치 번호 표의 한 줄
#[derive(Clone, Copy, Debug)]
pub struct DevId {
    pub vendor: u16,
    pub device: u16,
    pub family: Family,
    pub name: &'static str,
}

const fn rt(device: u16, family: Family, name: &'static str) -> DevId {
    DevId { vendor: VENDOR_REALTEK, device, family, name }
}
const fn intel(device: u16, family: Family, name: &'static str) -> DevId {
    DevId { vendor: VENDOR_INTEL, device, family, name }
}

/// 알아보는 PCI 랜카드(Realtek 0x10EC·Intel 0x8086·virtio 0x1AF4). 클래스는 네트워크(0x02)여야 한다.
pub const DEVICES: &[DevId] = &[
    rt(0x8168, Family::Rtl8168, "Realtek RTL8111/8168/8411"),
    rt(0x8136, Family::Rtl8168, "Realtek RTL8101/8102/8103/8105/8106"),
    // 8125: OpenBSD rge(ISC)의 초기화에서 MCU·PHY 펌웨어 표를 뺀 드라이버(`up_8125`). 실기 미확인.
    rt(0x8125, Family::Rtl8125, "Realtek RTL8125 2.5GbE"),
    rt(0x3000, Family::Rtl8125, "Killer E3000 (RTL8125)"),
    rt(0x8126, Family::Unsupported, "Realtek RTL8126 5GbE"),
    rt(0x5000, Family::Unsupported, "Killer E5000 (RTL8126)"),
    rt(0x8127, Family::Unsupported, "Realtek RTL8127 10GbE"),
    // virtio-net: 1000 = 과도기(레거시+모던 기능을 함께 가짐, QEMU 기본), 1041 = 모던 전용(`disable-legacy=on`). 모던 기능 목록이 있어야 구동한다.
    DevId { vendor: VENDOR_VIRTIO, device: 0x1000, family: Family::Virtio, name: "virtio-net (QEMU/KVM)" },
    DevId { vendor: VENDOR_VIRTIO, device: 0x1041, family: Family::Virtio, name: "virtio-net (QEMU/KVM)" },
    // Intel 8254x: QEMU `-device e1000`(82540EM) 과 82545EM 구리선
    intel(0x100E, Family::E1000, "Intel 82540EM (e1000)"),
    intel(0x100F, Family::E1000, "Intel 82545EM (e1000)"),
    // Intel 82574·82583: QEMU `-device e1000e` 와 실제 PCIe 랜카드
    intel(0x10D3, Family::E1000e, "Intel 82574L (e1000e)"),
    intel(0x10F6, Family::E1000e, "Intel 82574L (e1000e)"),
    intel(0x150C, Family::E1000e, "Intel 82583V (e1000e)"),
    // Intel 메인보드 내장(I217·I218·I219): PHY 를 ME 와 나눠 쓰는 잠금(SWFLAG)·초절전 나오기가 필요해 아직 구동하지 않는다(식별만, 펌웨어가 계속 쓴다)
    intel(0x153A, Family::Unsupported, "Intel I217-LM"),
    intel(0x153B, Family::Unsupported, "Intel I217-V"),
    intel(0x1559, Family::Unsupported, "Intel I218-V"),
    intel(0x155A, Family::Unsupported, "Intel I218-LM"),
    intel(0x15B7, Family::Unsupported, "Intel I219-LM"),
    intel(0x15B8, Family::Unsupported, "Intel I219-V"),
    intel(0x15BB, Family::Unsupported, "Intel I219-LM"),
    intel(0x15BC, Family::Unsupported, "Intel I219-V"),
    intel(0x15BD, Family::Unsupported, "Intel I219-LM"),
    intel(0x15BE, Family::Unsupported, "Intel I219-V"),
    intel(0x15D6, Family::Unsupported, "Intel I219-V"),
    intel(0x15D7, Family::Unsupported, "Intel I219-LM"),
    intel(0x15D8, Family::Unsupported, "Intel I219-V"),
    intel(0x15E3, Family::Unsupported, "Intel I219-LM"),
    intel(0x0D4C, Family::Unsupported, "Intel I219-LM"),
    intel(0x0D4D, Family::Unsupported, "Intel I219-V"),
    intel(0x0D4E, Family::Unsupported, "Intel I219-LM"),
    intel(0x0D4F, Family::Unsupported, "Intel I219-V"),
];

/// 제조사·장치 번호로 표를 찾는다.
pub fn lookup(vendor: u16, device: u16) -> Option<&'static DevId> {
    DEVICES.iter().find(|d| d.vendor == vendor && d.device == device)
}

/// 변종 깃발(RTL8168 계열) — OpenBSD `re(4)` 의 `RL_FLAG_*` 중 우리 초기화에 쓰이는 것만.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flags(pub u8);

impl Flags {
    pub const NONE: Flags = Flags(0);
    /// C+ 명령에서 수신 켜기(비트 1) 대신 "MAC 통계 끄기"(비트 7)를 쓰는 판(8168B 3차 이후)
    pub const MACSTAT: Flags = Flags(1);
    /// 멈출 때 STOPREQ(명령 비트 7) 방식을 쓰는 판
    pub const CMDSTOP: Flags = Flags(2);
    /// STOPREQ 뒤 송신 큐가 빌 때까지(TxConfig 비트 11) 기다리는 판
    pub const WAITTXQ: Flags = Flags(4);
    /// 수신 설정의 "early off" 비트(0x3800)
    pub const EARLYOFF: Flags = Flags(8);
    /// 수신 설정의 "early off v2" 비트(0x0800)
    pub const EARLYOFFV2: Flags = Flags(16);
    /// 수신 DV 문(MISC 0xF0 의 비트 19)을 켜 두고 시작하는 판 — 초기화 끝에 열어 줘야 한다
    pub const RXDVGATE: Flags = Flags(32);
    /// PHY 깨우기: MDIO 쪽 0x1F=0·0x0E=0 쓰기
    pub const PHYWAKE: Flags = Flags(64);
    /// PHY 깨우기(전원): PMCH(0x6F) 비트 7
    pub const PHYWAKE_PM: Flags = Flags(128);

    pub const fn or(self, o: Flags) -> Flags {
        Flags(self.0 | o.0)
    }
    pub const fn has(self, f: Flags) -> bool {
        self.0 & f.0 != 0
    }
}

/// 8168 계열 판 표의 한 줄
#[derive(Clone, Copy, Debug)]
pub struct Chip8168 {
    /// TxConfig & [`XID_MASK_8168`]
    pub xid: u32,
    pub name: &'static str,
    pub flags: Flags,
}

/// TxConfig 에서 칩 판을 읽는 마스크(8168 계열, `re(4)` 의 `RL_TXCFG_HWREV`)
pub const XID_MASK_8168: u32 = 0x7C80_0000;

const F_PHY: Flags = Flags::PHYWAKE;
const F_PHYPM: Flags = Flags::PHYWAKE.or(Flags::PHYWAKE_PM);
const F_MAC: Flags = Flags::PHYWAKE.or(Flags::MACSTAT);
const F_STOP: Flags = Flags::PHYWAKE.or(Flags::MACSTAT).or(Flags::CMDSTOP);
const F_STOPQ: Flags = F_STOP.or(Flags::WAITTXQ);
const F_NEW: Flags = F_STOPQ.or(Flags::EARLYOFFV2).or(Flags::RXDVGATE);

/// 8168 계열 판 표 (OpenBSD `re(4)` `RL_HWREV_*` + 깃발). 모르는 판은 [`chip_8168`] 이 `None` → 일반 처리.
pub const CHIPS_8168: &[Chip8168] = &[
    Chip8168 { xid: 0x2400_0000, name: "RTL8401E", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x2480_0000, name: "RTL8102EL", flags: F_MAC },
    Chip8168 { xid: 0x24C0_0000, name: "RTL8102EL rev1", flags: F_MAC },
    Chip8168 { xid: 0x2800_0000, name: "RTL8168D/8111D", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x2880_0000, name: "RTL8168DP/8111DP", flags: F_MAC },
    Chip8168 { xid: 0x2C00_0000, name: "RTL8168E/8111E", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x2C80_0000, name: "RTL8168E-VL/8111E-VL", flags: F_STOPQ.or(Flags::EARLYOFF) },
    Chip8168 { xid: 0x3000_0000, name: "RTL8168B rev1", flags: Flags::NONE },
    Chip8168 { xid: 0x3080_0000, name: "RTL8100E", flags: F_PHY },
    Chip8168 { xid: 0x3400_0000, name: "RTL8101E", flags: F_PHY },
    Chip8168 { xid: 0x3480_0000, name: "RTL8102E", flags: F_MAC },
    Chip8168 { xid: 0x34C0_0000, name: "RTL8103E", flags: Flags::NONE },
    Chip8168 { xid: 0x3800_0000, name: "RTL8168B rev2", flags: Flags::NONE },
    Chip8168 { xid: 0x3840_0000, name: "RTL8168B rev3", flags: F_MAC },
    Chip8168 { xid: 0x3880_0000, name: "RTL8100E rev2", flags: F_PHY },
    Chip8168 { xid: 0x3C00_0000, name: "RTL8168C/8111C", flags: F_STOP },
    Chip8168 { xid: 0x3C40_0000, name: "RTL8168C/8111C rev2", flags: F_STOP },
    Chip8168 { xid: 0x3C80_0000, name: "RTL8168CP/8111CP", flags: F_STOP },
    Chip8168 { xid: 0x4080_0000, name: "RTL8105E", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x40C0_0000, name: "RTL8105E rev1", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x4400_0000, name: "RTL8402", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP).or(Flags::WAITTXQ) },
    Chip8168 { xid: 0x4480_0000, name: "RTL8106E", flags: F_PHYPM.or(Flags::MACSTAT).or(Flags::CMDSTOP) },
    Chip8168 { xid: 0x4800_0000, name: "RTL8168F/8111F", flags: F_STOPQ.or(Flags::EARLYOFF) },
    Chip8168 { xid: 0x4880_0000, name: "RTL8411", flags: F_STOPQ },
    Chip8168 { xid: 0x4C00_0000, name: "RTL8168G/8111G", flags: F_NEW },
    Chip8168 { xid: 0x5000_0000, name: "RTL8168EP/8111EP", flags: F_NEW },
    Chip8168 { xid: 0x5080_0000, name: "RTL8168GU/8111GU", flags: F_NEW },
    Chip8168 { xid: 0x5400_0000, name: "RTL8168H/8111H", flags: F_NEW },
    Chip8168 { xid: 0x5480_0000, name: "RTL8168FP/8111FP", flags: F_NEW },
    Chip8168 { xid: 0x5C80_0000, name: "RTL8411B", flags: F_NEW },
];

/// 표 항목 중 "개정(스핀)" 구분 비트 22 가 선 것까지 가려내는 더 촘촘한 마스크
pub const XID_MASK_8168_SPIN: u32 = 0x7CC0_0000;

/// TxConfig 값으로 8168 계열 판을 찾는다: 먼저 촘촘한 마스크(스핀 비트 포함)로, 없으면 BSD 와 같은 마스크로. 표에 없으면 `None`.
pub fn chip_8168(txcfg: u32) -> Option<&'static Chip8168> {
    let fine = txcfg & XID_MASK_8168_SPIN;
    if let Some(c) = CHIPS_8168.iter().find(|c| c.xid == fine) {
        return Some(c);
    }
    let x = txcfg & XID_MASK_8168;
    CHIPS_8168.iter().find(|c| c.xid == x)
}

/// RTL8125 계열 판 종류 (OpenBSD `rge(4)` `MAC_R25*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gen8125 {
    /// RTL8125A (XID 0x609)
    A,
    /// RTL8125B (XID 0x641)
    B,
    /// RTL8125D (XID 0x688·0x689)
    D,
}

/// 8125 계열 판 표의 한 줄
#[derive(Clone, Copy, Debug)]
pub struct Chip8125 {
    /// TxConfig & [`XID_MASK_8125`]
    pub xid: u32,
    pub name: &'static str,
    pub gen_: Gen8125,
}

/// TxConfig 에서 8125 계열 판을 읽는 마스크(`rge(4)` 의 `RGE_TXCFG_HWREV`)
pub const XID_MASK_8125: u32 = 0x7CF0_0000;

pub const CHIPS_8125: &[Chip8125] = &[
    Chip8125 { xid: 0x6090_0000, name: "RTL8125A", gen_: Gen8125::A },
    Chip8125 { xid: 0x6410_0000, name: "RTL8125B", gen_: Gen8125::B },
    Chip8125 { xid: 0x6880_0000, name: "RTL8125D", gen_: Gen8125::D },
    Chip8125 { xid: 0x6890_0000, name: "RTL8125D rev2", gen_: Gen8125::D },
];

/// TxConfig 값으로 8125 계열 판을 찾는다. RTL8126·8127 의 판(0x649·0x64A·0x6C9)은 일부러 표에 없다 → `None`("미지원").
pub fn chip_8125(txcfg: u32) -> Option<&'static Chip8125> {
    let x = txcfg & XID_MASK_8125;
    CHIPS_8125.iter().find(|c| c.xid == x)
}

/// PHY 상태 레지스터(0x6C)를 해석한 링크 상태
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkInfo {
    pub up: bool,
    pub full_duplex: bool,
    /// 10·100·1000·2500 (연결이 없거나 모르면 0)
    pub mbps: u16,
}

/// PHYstatus 레지스터 값 해석: 비트 0 전이중, 1 링크, 2/3/4 = 10/100/1000 Mbps, 8125 는 0x400 = 2500 Mbps.
pub fn decode_phystatus(v: u16) -> LinkInfo {
    let up = v & 0x02 != 0;
    let mbps = if !up {
        0
    } else if v & 0x0400 != 0 {
        2500
    } else if v & 0x10 != 0 {
        1000
    } else if v & 0x08 != 0 {
        100
    } else if v & 0x04 != 0 {
        10
    } else {
        0
    };
    LinkInfo { up, full_duplex: v & 0x01 != 0, mbps }
}

/// 이더넷 주소로 쓸 수 있는가(전부 0·전부 0xFF·멀티캐스트 비트가 선 주소는 거절)
pub fn mac_valid(m: &[u8; 6]) -> bool {
    m.iter().any(|&b| b != 0) && m.iter().any(|&b| b != 0xFF) && m[0] & 1 == 0
}

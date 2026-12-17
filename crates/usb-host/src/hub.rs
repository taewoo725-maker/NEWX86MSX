// made in Kim.T.W. 수정일 : 2026-11-28
//! USB 허브 (USB 2.0 §11, USB 3.x §10) — 요청·서술자·포트 상태 해석. 하드웨어를 만지지 않는다.

/// 허브 클래스 코드.
pub const CLASS_HUB: u8 = 9;

fn setup(req_type: u8, req: u8, value: u16, index: u16, len: u16) -> [u8; 8] {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// 허브 서술자 가져오기. USB3 허브는 종류 0x2A(12바이트), USB2 이하는 0x29.
pub fn get_hub_descriptor(superspeed: bool, len: u16) -> [u8; 8] {
    setup(0xA0, 6, if superspeed { 0x2A00 } else { 0x2900 }, 0, len)
}

/// 포트 기능 켜기(SET_FEATURE). 포트 번호는 1부터.
pub fn set_port_feature(port: u8, feature: u8) -> [u8; 8] {
    setup(0x23, 3, u16::from(feature), u16::from(port), 0)
}

/// 포트 기능 끄기·변화 표시 지우기(CLEAR_FEATURE).
pub fn clear_port_feature(port: u8, feature: u8) -> [u8; 8] {
    setup(0x23, 1, u16::from(feature), u16::from(port), 0)
}

/// 포트 상태 읽기(4바이트: 상태 2 + 변화 2).
pub fn get_port_status(port: u8) -> [u8; 8] {
    setup(0xA3, 0, 0, u16::from(port), 4)
}

/// USB3 허브: 허브 깊이 알려 주기(SET_HUB_DEPTH). 루트 허브 바로 밑 = 0.
pub fn set_hub_depth(depth: u8) -> [u8; 8] {
    setup(0x20, 12, u16::from(depth), 0, 0)
}

/// 포트 기능 번호.
pub mod feature {
    pub const PORT_RESET: u8 = 4;
    pub const PORT_POWER: u8 = 8;
    pub const C_PORT_CONNECTION: u8 = 16;
    pub const C_PORT_ENABLE: u8 = 17;
    pub const C_PORT_RESET: u8 = 20;
    /// USB3: 따뜻한 리셋
    pub const BH_PORT_RESET: u8 = 28;
    pub const C_BH_PORT_RESET: u8 = 29;
}

/// 허브 서술자에서 필요한 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubDesc {
    pub ports: u8,
    /// 전원 켠 뒤 안정될 때까지(ms) — 서술자 값은 2 ms 단위
    pub power_good_ms: u16,
    /// 여러 번역기(MTT) — USB2 허브만 의미 있음(HS 허브 뒤 LS/FS 장치)
    pub multi_tt: bool,
    /// 번역기 생각 시간(wHubCharacteristics 비트 6:5, 0~3 = 8·16·24·32 FS 비트 시간) — 고속 허브의 슬롯 문맥 TTT(비트 17:16)에 넣는다
    pub think_time: u8,
}

/// 허브 서술자 해석. `hs_mtt`는 장치 서술자의 프로토콜 값(2 = 포트마다 번역기)에서 온 것(서술자만으로는 모름).
pub fn parse_hub_desc(b: &[u8], hs_mtt: bool) -> Option<HubDesc> {
    if b.len() < 7 || (b[1] != 0x29 && b[1] != 0x2A) {
        return None;
    }
    Some(HubDesc { ports: b[2], power_good_ms: u16::from(b[5]) * 2, multi_tt: hs_mtt, think_time: (b[3] >> 5) & 3 })
}

/// 포트 상태 해석(USB2 형식; USB3 는 속도 비트가 달라 [`PortStatus::speed3`] 참고).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortStatus {
    pub connected: bool,
    pub enabled: bool,
    pub reset: bool,
    pub power: bool,
    /// USB2: 저속(비트 9)
    pub low_speed: bool,
    /// USB2: 고속(비트 10)
    pub high_speed: bool,
    /// 변화 비트: 연결 바뀜, 리셋 끝남
    pub c_connection: bool,
    pub c_reset: bool,
}

pub fn parse_port_status(b: &[u8; 4]) -> PortStatus {
    let s = u16::from_le_bytes([b[0], b[1]]);
    let c = u16::from_le_bytes([b[2], b[3]]);
    PortStatus {
        connected: s & 1 != 0,
        enabled: s & 2 != 0,
        reset: s & (1 << 4) != 0,
        power: s & (1 << 8) != 0,
        low_speed: s & (1 << 9) != 0,
        high_speed: s & (1 << 10) != 0,
        c_connection: c & 1 != 0,
        c_reset: c & (1 << 4) != 0,
    }
}

impl PortStatus {
    /// USB2 허브 뒤 장치의 속도 값(xHCI 슬롯 문맥 속도: 1 전속, 2 저속, 3 고속).
    pub fn speed2(&self) -> u8 {
        if self.low_speed {
            2
        } else if self.high_speed {
            3
        } else {
            1
        }
    }
}

/// 경로 문자열(Route String): 허브 포트 번호를 4비트씩 위(루트 쪽)부터 쌓는다. 최대 5단.
/// `parent` = 부모 허브의 경로, `tier` = 부모 허브의 깊이(루트 바로 밑 허브 = 0), `port` = 부모 허브 포트(1..=15).
pub fn route_string(parent: u32, tier: u8, port: u8) -> u32 {
    parent | (u32::from(port.min(15)) << (4 * u32::from(tier)))
}


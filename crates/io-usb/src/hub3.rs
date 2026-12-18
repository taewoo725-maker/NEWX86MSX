// made in Kim.T.W. 수정일 : 2026-12-19
//! USB3(SuperSpeed) 허브 다루기 — USB 3.x 사양 10장, Linux `drivers/usb/core/hub.c` 의 순서를 따른다.
//!
//! 하드웨어를 직접 만지지 않는다: 허브의 제어 요청(설정 꾸러미 8바이트)과 기다리기만 [`HubIo`] 로 부탁한다.
//! 그래서 PC 에서 가짜 허브로 시험할 수 있다(아래 `tests`). xHCI 쪽(`xhci.rs`)은 이 순서를 그대로 부른다.
//!
//! 순서 (Linux `hub_configure` → `hub_power_on` → `hub_port_connect` → `hub_port_reset`):
//! 1. 허브 서술자(종류 0x2A, 12바이트)로 포트 수·전원 안정 시간
//! 2. 슬롯 문맥에 허브 표시(Hub=1, 포트 수) — SuperSpeed 는 번역기(TT) 칸을 쓰지 않는다 ([`hub_slot_ctx`])
//! 3. SET_HUB_DEPTH(깊이: 루트 포트 바로 밑 허브 = 0)
//! 4. 포트마다 PORT_POWER → bPwrOn2PwrGood×2 ms(적어도 100 ms) → 연결 모양이 잠잠해질 때까지 ([`power_and_settle`])
//! 5. 연결된 포트(또는 SS.Inactive·Compliance 에 갇힌 포트)를 리셋 — 갇혔으면 따뜻한 리셋(BH_PORT_RESET) ([`reset_port`])
//! 6. 켜진 포트의 장치는 SuperSpeed, 경로 문자열 = 허브 경로 + 이 포트 번호, 번역기 없음
//!
//! 기다림은 모두 끝이 정해져 있다(전원 ≤ 1 s 남짓, 포트 리셋 ≤ 0.8 s × 2).

use usb_host::hub as hub_mod;

/// 허브에 제어 요청을 보내고 기다리는 일. `xhci.rs` 가 실제 장치로, 시험은 가짜 허브로 채운다.
pub trait HubIo {
    type Err;
    /// 데이터를 받는 제어 요청
    fn ctrl_in(&mut self, setup: [u8; 8], buf: &mut [u8]) -> Result<(), Self::Err>;
    /// 데이터 없는 제어 요청
    fn ctrl_out(&mut self, setup: [u8; 8]) -> Result<(), Self::Err>;
    /// `us` 마이크로초 쉼
    fn wait_us(&mut self, us: u64);
}

/// SuperSpeed 허브 서술자 종류
pub const DT_SS_HUB: u8 = 0x2A;
/// SuperSpeed 허브 서술자 길이
pub const SS_HUB_DESC_LEN: u16 = 12;

/// USB3 포트 기능 번호(USB 3.x 표 10-9). USB2 와 같은 번호는 `usb_host::hub::feature` 것을 쓴다.
pub mod feature {
    pub const PORT_RESET: u8 = 4;
    pub const PORT_POWER: u8 = 8;
    pub const C_PORT_CONNECTION: u8 = 16;
    pub const C_PORT_OVER_CURRENT: u8 = 19;
    pub const C_PORT_RESET: u8 = 20;
    pub const C_PORT_LINK_STATE: u8 = 25;
    pub const C_PORT_CONFIG_ERROR: u8 = 26;
    pub const BH_PORT_RESET: u8 = 28;
    pub const C_BH_PORT_RESET: u8 = 29;
}

/// 포트 링크 상태(wPortStatus 비트 8:5)
pub mod link {
    pub const U0: u8 = 0;
    pub const U3: u8 = 3;
    pub const SS_DISABLED: u8 = 4;
    pub const RX_DETECT: u8 = 5;
    pub const SS_INACTIVE: u8 = 6;
    pub const POLLING: u8 = 7;
    pub const RECOVERY: u8 = 8;
    pub const HOT_RESET: u8 = 9;
    pub const COMPLIANCE: u8 = 0xA;
    pub const LOOPBACK: u8 = 0xB;
}

/// SuperSpeed 허브 포트 상태(GET_STATUS 4바이트, USB 3.x 표 10-10·10-11). USB2 와 비트 자리가 다르다(전원 비트 9, 속도 12:10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SsPortStatus {
    pub raw_status: u16,
    pub raw_change: u16,
    pub connected: bool,
    pub enabled: bool,
    pub over_current: bool,
    pub reset: bool,
    pub link: u8,
    pub power: bool,
    /// 비트 12:10 — 0 = SuperSpeed (USB 3.0/3.1 Gen1 허브)
    pub speed: u8,
    pub c_connection: bool,
    pub c_over_current: bool,
    pub c_reset: bool,
    pub c_bh_reset: bool,
    pub c_link_state: bool,
    pub c_config_error: bool,
}

pub fn parse_ss_port_status(b: &[u8; 4]) -> SsPortStatus {
    let s = u16::from_le_bytes([b[0], b[1]]);
    let c = u16::from_le_bytes([b[2], b[3]]);
    SsPortStatus {
        raw_status: s,
        raw_change: c,
        connected: s & 1 != 0,
        enabled: s & 2 != 0,
        over_current: s & (1 << 3) != 0,
        reset: s & (1 << 4) != 0,
        link: ((s >> 5) & 0xF) as u8,
        power: s & (1 << 9) != 0,
        speed: ((s >> 10) & 7) as u8,
        c_connection: c & 1 != 0,
        c_over_current: c & (1 << 3) != 0,
        c_reset: c & (1 << 4) != 0,
        c_bh_reset: c & (1 << 5) != 0,
        c_link_state: c & (1 << 6) != 0,
        c_config_error: c & (1 << 7) != 0,
    }
}

impl SsPortStatus {
    /// 따뜻한 리셋이 필요한 링크 상태인가(Linux `hub_port_warm_reset_required`): SS.Inactive 나 Compliance 에 갇힘.
    pub fn needs_warm_reset(&self) -> bool {
        self.link == link::SS_INACTIVE || self.link == link::COMPLIANCE
    }
    /// 장치를 쓸 수 있는 모양: 연결·켜짐·리셋 끝·링크 U0
    pub fn ready(&self) -> bool {
        self.connected && self.enabled && !self.reset && self.link == link::U0
    }
}

/// 허브 서술자 읽기 요청(종류 0x2A, 12바이트)
pub fn get_ss_hub_descriptor() -> [u8; 8] {
    hub_mod::get_hub_descriptor(true, SS_HUB_DESC_LEN)
}

/// SuperSpeed 허브의 슬롯 문맥: 지금 문맥 `sc` 에 Hub=1(dword0 비트 26)·포트 수(dword1 비트 31:24). MTT(비트 25)는 0, TTT 는 건드리지 않음.
/// (Linux `xhci_update_hub_device`: SS 허브는 TT 칸을 쓰지 않는다)
pub fn hub_slot_ctx(mut sc: [u32; 8], ports: u8) -> [u32; 8] {
    sc[0] = (sc[0] | (1 << 26)) & !(1 << 25);
    sc[1] = (sc[1] & 0x00ff_ffff) | (u32::from(ports) << 24);
    sc
}

/// 포트 상태 한 번 읽기
pub fn port_status<I: HubIo>(io: &mut I, port: u8) -> Result<SsPortStatus, I::Err> {
    let mut st = [0u8; 4];
    io.ctrl_in(hub_mod::get_port_status(port), &mut st)?;
    Ok(parse_ss_port_status(&st))
}

/// 포트를 볼 만한가: 연결됐거나, 연결 없이도 SS.Inactive·Compliance 에 갇혀 있음(따뜻한 리셋으로 살릴 수 있음)
pub fn worth_reset(ps: &SsPortStatus) -> bool {
    ps.connected || ps.needs_warm_reset()
}

/// 허브 설정 뒤의 공통 순서: SET_HUB_DEPTH → 모든 포트 전원 → 안정 시간 → 연결 모양이 잠잠할 때까지(전원 뒤 0.5~1 s, 100 ms 그대로).
/// 돌려주는 값: 볼 만한 포트 묶음(비트 `1 << port`)과 걸린 시간(µs).
pub fn power_and_settle<I: HubIo>(io: &mut I, depth: u8, ports: u8, power_good_ms: u16) -> Result<(u32, u64), I::Err> {
    io.ctrl_out(hub_mod::set_hub_depth(depth))?;
    let ports = ports.min(15);
    for port in 1..=ports {
        // 전원 켜기 실패는 넘어간다(USB2 쪽과 같음: 전원 스위치 없는 허브는 거절할 수 있다)
        let _ = io.ctrl_out(hub_mod::set_port_feature(port, feature::PORT_POWER));
    }
    let mut us = u64::from(power_good_ms.max(100)) * 1000;
    io.wait_us(us);
    let (mut seen, mut quiet) = (u32::MAX, 0u64);
    let mut mask = 0u32;
    while us < 1_000_000 {
        mask = 0;
        for port in 1..=ports {
            if let Ok(ps) = port_status(io, port)
                && worth_reset(&ps)
            {
                mask |= 1 << port;
            }
        }
        quiet = if mask == seen { quiet + 50_000 } else { 0 };
        seen = mask;
        if us >= 500_000 && quiet >= 100_000 {
            break;
        }
        io.wait_us(50_000);
        us += 50_000;
    }
    Ok((mask, us))
}

/// 포트 리셋 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResetResult {
    /// 리셋 전 상태
    pub before: SsPortStatus,
    /// 마지막 상태
    pub after: SsPortStatus,
    /// 따뜻한 리셋을 했나
    pub warm: bool,
    /// 쓸 수 있는가(연결·켜짐·U0)
    pub ok: bool,
}

/// 리셋 한 번을 기다리는 최대 횟수(10 ms 씩 = 0.8 s, Linux `HUB_RESET_TIMEOUT`)
pub const RESET_POLLS: u32 = 80;

/// 포트 하나 리셋(Linux `hub_port_reset`): 갇힌 링크면 따뜻한 리셋, 아니면 PORT_RESET. 따뜻하지 않은 리셋이 실패하고
/// 링크가 갇혔으면 한 번 더 따뜻한 리셋. 끝나면 변화 표시(리셋·따뜻한 리셋·링크·설정 오류·연결)를 지운다.
pub fn reset_port<I: HubIo>(io: &mut I, port: u8) -> Result<ResetResult, I::Err> {
    let before = port_status(io, port)?;
    let mut warm = before.needs_warm_reset();
    let mut after = before;
    for attempt in 0..2 {
        io.ctrl_out(hub_mod::set_port_feature(port, if warm { feature::BH_PORT_RESET } else { feature::PORT_RESET }))?;
        for _ in 0..RESET_POLLS {
            io.wait_us(10_000);
            after = port_status(io, port)?;
            let done = if warm { after.c_bh_reset || after.c_reset } else { after.c_reset };
            if !after.reset && (done || !after.connected) {
                break;
            }
        }
        // 변화 표시 지우기(Linux `hub_port_finish_reset`)
        let _ = io.ctrl_out(hub_mod::clear_port_feature(port, feature::C_PORT_RESET));
        if warm {
            let _ = io.ctrl_out(hub_mod::clear_port_feature(port, feature::C_BH_PORT_RESET));
        }
        if warm || after.c_link_state {
            let _ = io.ctrl_out(hub_mod::clear_port_feature(port, feature::C_PORT_LINK_STATE));
        }
        if warm || after.c_config_error {
            let _ = io.ctrl_out(hub_mod::clear_port_feature(port, feature::C_PORT_CONFIG_ERROR));
        }
        let _ = io.ctrl_out(hub_mod::clear_port_feature(port, feature::C_PORT_CONNECTION));
        if after.ready() || warm || attempt == 1 || !after.needs_warm_reset() {
            break;
        }
        warm = true;
    }
    Ok(ResetResult { before, after, warm, ok: after.ready() })
}


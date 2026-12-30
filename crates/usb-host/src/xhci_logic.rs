// made in Kim.T.W. 수정일 : 2026-12-30
//! xHCI 오류 복구·포트 열거 규칙 — 레지스터·메모리를 만지지 않는 **판단 부분**(실기 넘겨받기 개선, `docs\베어메탈_xHCI_USB_심층_20261127.md` §9-5).
//!
//! `io-usb` 의 컨트롤러 코드는 UEFI 에서만 빌드되므로, 거기서 쓰는 순서·판단을 여기에 두고 가짜 컨트롤러로 호스트에서 시험한다.
//! - [`recover_ep`]: 끝점 복구(F1·F6) — 출력 문맥의 끝점 상태(Halted/Running/Stopped)로 Reset / Stop 을 고르고 Set TR Dequeue.
//! - [`abort_command`]: 명령이 걸렸을 때 Command Abort(F2) — CA 쓰기 → CRR 이 내려가길 기다림 → 이벤트 비우기 → 링 다시 시작.
//! - [`judge`]: 루트 포트 하나의 열거 판단(F4) — 디바운스 · USB3 훈련 대기 · Warm Reset · Disabled 복구 · 리셋 재시도.
//! - [`parse_protocol`]·[`PortMap`]: Supported Protocol 확장 능력으로 USB2/USB3 포트 구분.
//! - 시간 상수와 컨트롤러 예외(Soft Retry 금지 목록, Intel 포트 전환 조건).

use crate::trb::code;

/// 보관함이 가득 찼을 때 버릴 자리: 같은 끝점의 것이 여럿이면 그 가장 오래된 것(계속 흐르는 소리 같은 것), 없으면 맨 앞.
pub fn stash_victim<T, K: PartialEq>(q: &[T], key: impl Fn(&T) -> K) -> usize {
    (0..q.len()).find(|&i| q[i + 1..].iter().any(|e| key(e) == key(&q[i]))).unwrap_or(0)
}

/// 평소 명령 하나를 기다리는 한도(Linux 5 s, EDK2 10 s — 사양엔 수치가 없다). 넘으면 Command Abort.
pub const CMD_TIMEOUT_US: u64 = 5_000_000;
/// 전송(제어·벌크) 하나를 기다리는 한도. 넘으면 Stop Endpoint 로 걷어낸다.
pub const TRANSFER_TIMEOUT_US: u64 = 5_000_000;
/// Command Abort 뒤 CRR 이 내려가길 기다리는 한도(사양 §4.6.1.2 의 5 s). 넘으면 컨트롤러 전체 리셋.
pub const ABORT_CRR_US: u64 = 5_000_000;
/// 연결(CCS=1)이 이만큼 계속 보이면 안정으로 본다(USB2 §7.1.7.3 T(ATTDB) ≥ 100 ms).
pub const PORT_DEBOUNCE_US: u64 = 100_000;
/// 포트 리셋 뒤 장치 회복 시간(TinyUSB 50 ms, 최소 10 ms).
pub const PORT_RESET_RECOVERY_US: u64 = 50_000;
/// SET_ADDRESS(Address Device) 뒤 장치 회복 시간(USB2 §9.2.6.3 2 ms, Linux·TinyUSB 10 ms).
pub const SET_ADDRESS_RECOVERY_US: u64 = 10_000;
/// HCRST 를 쓴 직후 쉬는 시간(Intel 컨트롤러가 1 ms 안에 레지스터를 읽으면 드물게 먹통).
pub const HCRST_SETTLE_US: u64 = 1_000;

/// 끝점 상태(출력 끝점 문맥 dword0 비트 2:0, xHCI §6.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpState {
    Disabled,
    Running,
    Halted,
    Stopped,
    Error,
    /// 읽을 수 없음(출력 문맥을 모르는 경로)이거나 예약 값
    Unknown,
}

impl EpState {
    /// 출력 끝점 문맥의 첫 dword 에서.
    pub fn from_ctx_dword0(v: u32) -> Self {
        match v & 7 {
            0 => Self::Disabled,
            1 => Self::Running,
            2 => Self::Halted,
            3 => Self::Stopped,
            4 => Self::Error,
            _ => Self::Unknown,
        }
    }
}

/// 명령 하나의 결과(복구용으로 줄인 것).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdResult {
    Ok,
    /// 완료 코드 19 — 상태가 안 맞음(경합으로 끝점 상태가 바뀌었을 수 있음)
    ContextState,
    /// 그 밖의 실패 완료 코드
    Fail(u8),
    /// 명령이 끝나지 않음(중단 시도 뒤에도)
    Timeout,
}

impl CmdResult {
    /// 완료 코드(성공이면 `Ok`)로.
    pub fn from_code(c: u8) -> Self {
        if c == code::SUCCESS {
            Self::Ok
        } else if c == code::CONTEXT_STATE {
            Self::ContextState
        } else {
            Self::Fail(c)
        }
    }
}

/// 끝점 하나를 복구하는 데 쓰는 컨트롤러 동작(슬롯·끝점·링은 구현이 안다).
pub trait EpCtl {
    /// 출력 문맥에서 읽은 끝점 상태. 읽을 수 없으면 [`EpState::Unknown`].
    fn ep_state(&mut self) -> EpState;
    /// Reset Endpoint(TSP=0): Halted → Stopped, 토글 0.
    fn reset_ep(&mut self) -> CmdResult;
    /// Stop Endpoint: Running → Stopped. 걸린 TD 에 대한 Stopped 전송 이벤트도 따라온다.
    fn stop_ep(&mut self) -> CmdResult;
    /// Set TR Dequeue Pointer(링의 다음 쓸 자리, 사이클)로 — Stopped/Error 에서만 유효.
    fn set_tr_dequeue(&mut self) -> CmdResult;
}

/// 끝점 복구(EDK2 `XhcRecoverHaltedEndpoint`·`XhcDequeueTrbFromEndpoint` 와 Haiku 의 상태 기반 선택).
/// 끝점 상태를 읽어 Halted 면 Reset, Running 이면 Stop(경합으로 Context State Error 가 나면 상태를 다시 읽어 한 번 더), 그 뒤 Set TR Dequeue.
/// 상태를 못 읽으면(`Unknown`) 예전처럼 Reset·Stop 을 둘 다 시도(안 맞는 쪽의 오류는 무시)한다. 성공하면 `true`.
pub fn recover_ep<C: EpCtl>(c: &mut C) -> bool {
    let mut st = c.ep_state();
    if st == EpState::Unknown {
        let _ = c.reset_ep();
        let _ = c.stop_ep();
        return c.set_tr_dequeue() == CmdResult::Ok;
    }
    for _ in 0..3 {
        match st {
            EpState::Halted => match c.reset_ep() {
                CmdResult::Ok => st = EpState::Stopped,
                CmdResult::ContextState => st = c.ep_state(),
                _ => return false,
            },
            EpState::Running => match c.stop_ep() {
                CmdResult::Ok => st = EpState::Stopped,
                CmdResult::ContextState => st = c.ep_state(),
                _ => return false,
            },
            EpState::Stopped | EpState::Error => break,
            EpState::Disabled | EpState::Unknown => return false,
        }
    }
    matches!(st, EpState::Stopped | EpState::Error) && c.set_tr_dequeue() == CmdResult::Ok
}

/// 명령 링 중단에 쓰는 컨트롤러 동작.
pub trait AbortCtl {
    /// CRCR 에 CA(비트 2)만 쓴다(RW1S — 읽기·수정·쓰기 금지).
    fn request_abort(&mut self);
    /// CRCR.CRR(비트 3) — 명령 링이 돌고 있나.
    fn crr_active(&mut self) -> bool;
    fn pause_us(&mut self, us: u64);
    /// 이벤트 링을 비운다(Command Aborted 25 → Command Ring Stopped 24 등. 전송 알림은 보관).
    fn drain_events(&mut self);
    /// 명령 링을 처음 상태로 되돌리고 CRCR 에 새로 쓴다(걸린 명령은 이미 버려졌다).
    fn restart_ring(&mut self);
}

/// 걸린 명령을 중단한다(사양 §4.6.1.2). 성공(링을 다시 쓸 수 있음)이면 `true`, CRR 이 `limit_us` 안에 안 내려가면 `false`(컨트롤러 리셋이 필요).
pub fn abort_command<A: AbortCtl>(a: &mut A, limit_us: u64) -> bool {
    a.request_abort();
    let mut waited = 0;
    while a.crr_active() {
        if waited >= limit_us {
            return false;
        }
        a.pause_us(50);
        waited += 50;
    }
    a.drain_events();
    a.restart_ring();
    true
}

/// PORTSC.PLS 값(xHCI §5.4.8).
pub mod pls {
    pub const U0: u8 = 0;
    pub const DISABLED: u8 = 4;
    pub const RX_DETECT: u8 = 5;
    pub const INACTIVE: u8 = 6;
    pub const POLLING: u8 = 7;
    pub const RECOVERY: u8 = 8;
    pub const HOT_RESET: u8 = 9;
    pub const COMPLIANCE: u8 = 10;
}

/// PORTSC 에서 PLS(비트 8:5).
pub fn portsc_pls(sc: u32) -> u8 {
    ((sc >> 5) & 0xf) as u8
}

/// 루트 포트 하나를 열거하는 동안 이어서 기억하는 것.
#[derive(Debug, Clone, Copy, Default)]
pub struct PortTrack {
    /// 연결이 처음 보인 때(µs). 끊기면 다시 처음부터
    first_ccs_us: Option<u64>,
    resets: u8,
    warm: u8,
    rxdet: u8,
}

/// 포트에 대해 지금 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortVerdict {
    /// 연결 안 됨(나중에 다시 볼 수는 있음)
    Absent,
    /// 아직 안 정해졌다 — 리셋 중, 디바운스 중, USB3 링크 훈련 중 (잠시 뒤 다시)
    Wait,
    /// 포트 리셋(PR=1)을 쓰고 끝나길 기다린다
    Reset,
    /// USB3 Warm Reset(WPR) — Inactive/Compliance 에 갇힌 포트
    WarmReset,
    /// USB3 Disabled 포트: PLS=RxDetect 를 쓴다(LWS 필요)
    SetRxDetect,
    /// 켜졌다 — 속도를 읽어 장치를 붙인다
    Ready,
    /// 리셋을 되풀이해도 안 켜진다 — 포기
    GaveUp,
}

/// 루트 포트 열거 판단. `sc` = 지금 PORTSC, `usb3` = 이 포트가 USB3 용인가, `now_us` = 열거 시작부터의 시간.
/// 리셋 중(PR=1)에는 PLS 값을 믿지 않는다(사양 §4.19.1.2.3: USB3 포트는 스스로 리셋을 낼 수 있음). 켜짐 판정은 PRC 가 아니라 **PED=1**.
pub fn judge(tr: &mut PortTrack, sc: u32, usb3: bool, now_us: u64) -> PortVerdict {
    if sc & (1 << 4) != 0 {
        return PortVerdict::Wait;
    }
    let (ccs, ped, p) = (sc & 1 != 0, sc & 2 != 0, portsc_pls(sc));
    if !ccs {
        tr.first_ccs_us = None;
        if usb3 {
            match p {
                pls::POLLING | pls::RECOVERY | pls::HOT_RESET => return PortVerdict::Wait,
                pls::INACTIVE | pls::COMPLIANCE if tr.warm < 2 => {
                    tr.warm += 1;
                    return PortVerdict::WarmReset;
                }
                pls::DISABLED if tr.rxdet < 2 => {
                    tr.rxdet += 1;
                    return PortVerdict::SetRxDetect;
                }
                _ => {}
            }
        }
        return PortVerdict::Absent;
    }
    let t0 = *tr.first_ccs_us.get_or_insert(now_us);
    let seen = now_us.saturating_sub(t0);
    if seen < PORT_DEBOUNCE_US {
        return PortVerdict::Wait;
    }
    if ped {
        return PortVerdict::Ready;
    }
    // CCS=1, PED=0: USB3 는 훈련이 끝나면 스스로 켜진다(잠시 기다림). 그래도 안 켜지면, USB2 는 처음부터 리셋이 필요하다.
    if usb3 && (matches!(p, pls::POLLING | pls::RECOVERY | pls::HOT_RESET) || seen < 500_000) {
        return PortVerdict::Wait;
    }
    if tr.resets < 2 {
        tr.resets += 1;
        PortVerdict::Reset
    } else {
        PortVerdict::GaveUp
    }
}

/// Supported Protocol 확장 능력(ID 2)의 dword0·dword2 에서 (주 버전, 처음 포트 번호(1부터), 포트 수).
pub fn parse_protocol(d0: u32, d2: u32) -> Option<(u8, u8, u8)> {
    if d0 & 0xff != 2 {
        return None;
    }
    Some(((d0 >> 24) as u8, (d2 & 0xff) as u8, ((d2 >> 8) & 0xff) as u8))
}

/// 포트 번호(1~255)별 USB3 여부.
#[derive(Debug, Clone, Copy, Default)]
pub struct PortMap {
    usb3: [u64; 4],
    /// Supported Protocol 을 하나라도 읽었나(없는 컨트롤러면 속도 값만 믿음)
    pub known: bool,
}

impl PortMap {
    /// Supported Protocol 하나를 반영한다. 주 버전 3 이상이면 USB3 포트들.
    pub fn add(&mut self, major: u8, first: u8, count: u8) {
        self.known = true;
        if major < 3 {
            return;
        }
        for p in first..first.saturating_add(count) {
            self.usb3[usize::from(p) / 64] |= 1 << (p % 64);
        }
    }

    pub fn is_usb3(&self, port: u8) -> bool {
        self.usb3[usize::from(port) / 64] & (1 << (port % 64)) != 0
    }
}

/// Soft Retry(Reset Endpoint TSP=1)를 써도 되는 컨트롤러인가 — Linux `NO_SOFT_RETRY`: AMD Promontory 43b9·43bb, ETRON EJ168·EJ188.
pub fn soft_retry_allowed(vendor: u16, device: u16) -> bool {
    !(vendor == 0x1022 && matches!(device, 0x43b9 | 0x43bb) || vendor == 0x1b6f && matches!(device, 0x7023 | 0x7052))
}

/// 인터럽트 IN 이 오류로 끝난 뒤 다시 걸기까지 쉬는 시간(µs): 연속 오류 `n`번째(1부터)에 10 ms · 2^(n-1), 최대 1 s.
pub fn error_backoff_us(n: u8) -> u64 {
    (10_000u64 << u32::from(n.saturating_sub(1)).min(7)).min(1_000_000)
}

/// Intel xHCI 의 USB2/USB3 포트를 EHCI 에서 xHCI 로 넘기는 레지스터를 써야 하나(Linux `usb_enable_intel_xhci_ports`): Intel 이고
/// Intel EHCI 가 같이 있고 Sony VAIO(서브시스템 104d:90a8)가 아닐 때. `subsys` = PCI 0x2C(하위 16비트 제조사, 상위 16비트 장치).
pub fn intel_port_switch_needed(vendor: u16, subsys: u32, has_intel_ehci: bool) -> bool {
    vendor == 0x8086 && has_intel_ehci && subsys != 0x90a8_104d
}

/// Intel 포트 전환 레지스터 위치(PCI 설정 공간): 읽는 쪽(능력) → 쓰는 쪽(켜기). 순서대로 (USB3PRM→USB3_PSSEN, USB2PRM→XUSB2PR).
pub const INTEL_PORT_SWITCH: [(u32, u32); 2] = [(0xDC, 0xD8), (0xD4, 0xD0)];

/// 전송을 기다리는 동안 루트 포트를 들여다보는 간격(µs)
pub const GONE_POLL_US: u64 = 10_000;
/// 연결이 이만큼 이어서 안 보이면 장치가 빠진 것으로 본다(µs). USB3 링크 복구 같은 잠깐의 끊김은 넘기려는 여유
pub const GONE_CONFIRM_US: u64 = 50_000;

/// PORTSC `sc` 가 "장치를 뽑아서 연결이 없는 포트" 의 모습인가 — 빠짐 판정의 **유일한** 기준(`GoneWatch::feed`·`still_gone` 이 같이 쓴다).
///
/// 진짜 뽑으면 CCS=0, PR=0, PLS=RxDetect(5) 가 된다 (xHCI §4.19.1 Disconnected 상태 — USB2·USB3 포트 모두 같다).
/// PLS 별 판정(xHCI §5.4.8 표):
/// - RxDetect(5): 빠짐 후보 (CCS=0 일 때만).
/// - Inactive(6)·Compliance(10)·TestMode(11)·Disabled(4)·U3(3)·Polling(7)·Recovery(8)·HotReset(9)·U0(0) 등 나머지: 빠짐으로 보지 않는다.
///   링크 오류(Inactive)·시험·Disabled 는 장치가 붙어 있는데 링크만 죽은 경우가 있어, 빠짐으로 확정하면 5 초 뒤 하던 포트 웜리셋
///   복구(`reset_recovery`)를 건너뛰게 된다. 놓치면 5 초 경로로 돌아갈 뿐이라 데이터에는 더 안전하다.
/// - 리셋 중(PR=1)이나 MMIO 읽기 실패(전부 1)도 빠짐이 아니다.
pub fn port_absent(sc: u32) -> bool {
    sc != u32::MAX && sc & 1 == 0 && sc & (1 << 4) == 0 && portsc_pls(sc) == pls::RX_DETECT
}

/// 전송을 기다리는 동안 그 장치가 달린 루트 포트에서 연결이 사라졌는지 지켜본다 (장치를 뽑으면 컨트롤러가 걸린 전송을
/// 끝내 주지 않는 일이 있어, 그냥 두면 전송 시간 한도(5 s)를 다 기다린다 — 2026-12-21 실기).
/// 판정은 [`port_absent`] 가 `GONE_CONFIRM_US` 이어서 참일 때만 확정이다.
/// 지켜보는 포트는 **루트 포트**다(허브 뒤 장치도 `d.port` 는 그 허브가 달린 루트 포트). 허브 뒤 장치만 뽑으면 루트 포트의
/// CCS 는 1 로 남아 이 감지는 일어나지 않고 기존 5 초 경로로 간다 (허브째 뽑으면 빠르게 잡힌다).
#[derive(Debug, Clone, Copy)]
pub struct GoneWatch {
    absent_since: Option<u64>,
    next_poll: u64,
}

impl GoneWatch {
    pub fn new(now_us: u64) -> Self {
        Self { absent_since: None, next_poll: now_us + GONE_POLL_US }
    }

    /// 지금 PORTSC 를 읽어 [`Self::feed`] 에 줄 때가 됐는가
    pub fn due(&self, now_us: u64) -> bool {
        now_us >= self.next_poll
    }

    /// PORTSC `sc` 를 보고 "빠졌다"가 **확정**이면 `true`. 읽기 실패(전부 1)는 판단하지 않는다.
    pub fn feed(&mut self, now_us: u64, sc: u32) -> bool {
        self.next_poll = now_us + GONE_POLL_US;
        if !port_absent(sc) {
            self.absent_since = None;
            return false;
        }
        let t0 = *self.absent_since.get_or_insert(now_us);
        now_us.saturating_sub(t0) >= GONE_CONFIRM_US
    }
}

/// 이미 빠진 것으로 알려진 포트에 새 전송을 걸지 않는다: `sc` 가 아직도 [`port_absent`] 이면 `true`(바로 실패시킨다).
/// 아니면 `false` — 호출 쪽이 "빠짐" 표시를 지우고 평소처럼 보낸다(다시 꽂았을 때 스스로 풀리게).
pub fn still_gone(sc: u32) -> bool {
    port_absent(sc)
}


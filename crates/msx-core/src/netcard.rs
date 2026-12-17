// made in Kim.T.W. 수정일 : 2026-12-08
//! X86MSX 네트워크 카트리지 (포트 28h~2Bh) — 9.0.23 `src/netcard.c`·`netcard.h` 이식.
//!
//! 명령·상태 레지스터 틀: 포트 +0 = 명령(쓰기)·상태(읽기), +1 = 자료 창, +2 = 인자(쓰기)·결과(읽기), +3 = 인터럽트(쓰기)·오류 코드(읽기).
//! 실제 통신은 **호스트 쪽**이 한다 — 9.0.23 의 `NetHost` 콜백 묶음이 여기서는 [`NetHost`] 특성(trait)이고, 호출마다 `&mut dyn NetHost` 로 넘긴다
//! (`ScsiMedia` 와 같은 방식, 할당 없음). 9.0.23 에서 NULL 인 칸 = [`NetHost::has`] 가 `false` 인 기능, 호스트 자체가 없음 = [`NoHost`].
//! 9.0.23 은 전역 콜백 셋(`netcard_bootwait_cb`·`boottext_cb`·`bootsetup_cb`)과 전역 명령 수(`netcard_act`)가 따로 있었는데,
//! 여기서는 부팅 콜백이 [`NetHost`] 의 메서드(기본: 아무것도 안 함), 명령 수가 [`NetCard::act`] 필드다 (호스트가 없으면 부팅 콜백도 없는 것).
//! 모든 버퍼는 크기가 정해져 있고(`ARG_MAX`·`RES_MAX`·`DATA_MAX`), 어떤 레지스터 순서에도 패닉하지 않는다.
//!
//! 정답지 검증: `rust/tools/netcard_ref/` (원본 netcard.c 를 가짜 호스트로 돌린 해시) ↔ 이 파일의 `same_as_c_reference` 시험.

use crate::state::{Field, Visit};
use msx_types::{Cycles, Port};

/// 포트 +0 ~ +3 사용, +4 ~ +7 예약 (8포트 단위로 정렬)
pub const DEFAULT_BASE: u8 = 0x28;
/// DNS_START: 길이 1바이트 + 이름 255바이트까지
pub const ARG_MAX: usize = 260;
pub const RES_MAX: usize = 64;
pub const DATA_MAX: usize = 2048;
/// TCP 핸들 0~3
pub const MAX_CONN: usize = 4;
/// UDP 핸들 0~3 (TCP 와 따로 센다)
pub const MAX_UDP: usize = 4;
/// UDP 자료 최대 길이 (이더넷 MTU 1500 - IP 20 - UDP 8)
pub const UDP_MAX: usize = 1472;
/// 명령 하나가 BUSY 로 보이는 시간 (Z80 T-state)
const BUSY_CYCLES: Cycles = Cycles::new(64);

// 상태 포트(+0) 비트
pub const ST_BUSY: u8 = 0x80;
pub const ST_DONE: u8 = 0x40;
pub const ST_IRQ: u8 = 0x20;
pub const ST_NETUP: u8 = 0x10;
pub const ST_ERR: u8 = 0x08;

// 인터럽트 포트(+3) 쓰기 비트
pub const INT_ENABLE: u8 = 0x01;
/// 1 을 쓰면 IRQ 깃발을 지운다
pub const INT_ACK: u8 = 0x02;

// 명령 코드
pub const CMD_RESET: u8 = 0x01;
pub const CMD_NET_STATE: u8 = 0x02;
pub const CMD_GET_IPINFO: u8 = 0x03;
pub const CMD_DNS_START: u8 = 0x10;
pub const CMD_DNS_RESULT: u8 = 0x11;
pub const CMD_DNS_CANCEL: u8 = 0x12;
pub const CMD_DNS_SETIP: u8 = 0x13;
pub const CMD_TCP_OPEN: u8 = 0x20;
pub const CMD_TCP_CLOSE: u8 = 0x21;
pub const CMD_TCP_ABORT: u8 = 0x22;
pub const CMD_TCP_STATE: u8 = 0x23;
pub const CMD_TCP_SEND: u8 = 0x24;
pub const CMD_TCP_RECV: u8 = 0x25;
pub const CMD_TCP_FLUSH: u8 = 0x26;
pub const CMD_TCP_INFO: u8 = 0x27;
pub const CMD_UDP_OPEN: u8 = 0x30;
pub const CMD_UDP_CLOSE: u8 = 0x31;
pub const CMD_UDP_STATE: u8 = 0x32;
pub const CMD_UDP_SEND: u8 = 0x33;
pub const CMD_UDP_RECV: u8 = 0x34;
pub const CMD_ECHO_SEND: u8 = 0x40;
pub const CMD_ECHO_RECV: u8 = 0x41;
pub const CMD_BOOT_WAIT: u8 = 0x42;
pub const CMD_BOOT_SETUP: u8 = 0x43;
pub const CMD_BOOT_TEXT: u8 = 0x44;
/// 부팅 안내에서 F2 → 롬이 글자 화면 설정을 돌림 (인자 = 키, [`SetupTerm`]) — 9.0.23 에 없는 명령
pub const CMD_SETUP_TERM: u8 = 0x45;
/// 설정 화면 글자열의 최대 길이
pub const TERM_MAX: usize = 1536;
/// [`CMD_SETUP_TERM`] 의 인자: 화면을 새로 연다
pub const TERM_OPEN: u8 = 0xFF;
/// [`CMD_SETUP_TERM`] 의 인자: 부팅 안내 화면을 연다 (키는 안 옴) / 롬이 안내 화면을 떠남
pub const TERM_BOOT: u8 = 0xFE;
pub const TERM_CLOSE: u8 = 0xFD;
/// [`TERM_BOOT`] 와 같되 롬이 80 칸 화면을 열었음 (MSX2 부터)
pub const TERM_BOOT_WIDE: u8 = 0xFC;

/// 롬(글자 화면)과 호스트 사이의 우편함. 롬은 키를 놓고 화면 글자열을 가져가고, 호스트(셸)는 프레임마다 키를 읽어 글자열을 채운다.
/// 상태 저장에는 안 들어간다 (리셋하면 비움)
#[derive(Clone, Debug)]
pub struct SetupTerm {
    open: bool,
    fresh: bool,
    closing: bool,
    boot: bool,
    wide: bool,
    keys: [u8; 16],
    nk: usize,
    out: [u8; TERM_MAX],
    nout: usize,
}

impl Default for SetupTerm {
    fn default() -> Self {
        Self::new()
    }
}

impl SetupTerm {
    pub const fn new() -> Self {
        Self { open: false, fresh: false, closing: false, boot: false, wide: false, keys: [0; 16], nk: 0, out: [0; TERM_MAX], nout: 0 }
    }
    /// 롬이 설정 화면을 돌리는 중인가
    pub fn is_open(&self) -> bool {
        self.open && !self.closing
    }
    /// 설정 화면이 아니라 부팅 안내 화면인가
    pub fn is_boot(&self) -> bool {
        self.boot
    }
    /// 부팅 안내 화면이 80 칸인가
    pub fn is_wide(&self) -> bool {
        self.wide
    }
    /// 새로 열렸나 (한 번만 참)
    pub fn take_fresh(&mut self) -> bool {
        core::mem::take(&mut self.fresh)
    }
    pub fn pop_key(&mut self) -> Option<u8> {
        if self.nk == 0 {
            return None;
        }
        let k = self.keys[0];
        self.keys.copy_within(1..self.nk, 0);
        self.nk -= 1;
        Some(k)
    }
    /// 앞에 보낸 글자열을 롬이 가져갔나 (그때만 새로 채운다)
    pub fn can_send(&self) -> bool {
        self.open && self.nout == 0
    }
    /// 화면 글자열을 채울 자리. 채운 길이는 [`SetupTerm::send`] 로
    pub fn buf(&mut self) -> &mut [u8; TERM_MAX] {
        &mut self.out
    }
    pub fn send(&mut self, n: usize) {
        self.nout = n.min(TERM_MAX);
    }
    /// 설정 화면을 끝낸다 (롬이 다음 물음에서 나감)
    pub fn close(&mut self) {
        self.closing = true;
    }
    /// 롬의 물음 하나: (계속 돌릴까, 가져간 글자 수)
    fn exchange(&mut self, key: u8, to: &mut [u8]) -> (bool, usize) {
        if matches!(key, TERM_OPEN | TERM_BOOT | TERM_BOOT_WIDE) {
            *self = Self::new();
            (self.open, self.fresh, self.boot, self.wide) = (true, true, key != TERM_OPEN, key == TERM_BOOT_WIDE);
        } else if key == TERM_CLOSE {
            *self = Self::new();
        } else if key != 0 && self.open && self.nk < self.keys.len() {
            self.keys[self.nk] = key;
            self.nk += 1;
        }
        let n = self.nout.min(to.len());
        to[..n].copy_from_slice(&self.out[..n]);
        self.nout = 0;
        if self.closing {
            (self.open, self.closing) = (false, false);
        }
        (self.open, n)
    }
}

// 오류 코드 (+3 읽기)
pub const E_OK: u8 = 0;
pub const E_BADCMD: u8 = 1;
pub const E_BADARG: u8 = 2;
pub const E_NOHANDLE: u8 = 3;
pub const E_NETDOWN: u8 = 4;
pub const E_TIMEOUT: u8 = 5;
pub const E_HOST: u8 = 6;
pub const E_NOSLOT: u8 = 7;
pub const E_INUSE: u8 = 8;
pub const E_NODATA: u8 = 9;

// NET_STATE 결과
pub const NET_DOWN: i32 = 0;
pub const NET_SETUP: i32 = 1;
pub const NET_UP: i32 = 2;

// DNS_RESULT 상태
pub const DNS_PENDING: u8 = 0;
pub const DNS_OK: u8 = 1;
pub const DNS_FAIL: u8 = 2;
pub const DNS_IDLE: u8 = 3;

// DNS_RESULT 여섯째 바이트 (TCP/IP UNAPI 의 DNS 오류 번호)
pub const DNSERR_UNKNOWN: u8 = 0;
pub const DNSERR_SERVFAIL: u8 = 2;
pub const DNSERR_NXDOMAIN: u8 = 3;
pub const DNSERR_NOREPLY: u8 = 16;
pub const DNSERR_TIMEOUT: u8 = 17;
pub const DNSERR_CANCELLED: u8 = 18;
pub const DNSERR_NETLOST: u8 = 19;

// TCP_STATE 연결 상태 (UEFI Tcp4 상태 번호와 같다)
pub const TCP_CLOSED: u8 = 0;
pub const TCP_SYN_SENT: u8 = 2;
pub const TCP_ESTABLISHED: u8 = 4;
pub const TCP_FIN_WAIT1: u8 = 5;
pub const TCP_CLOSE_WAIT: u8 = 9;

// TCP_STATE 닫힘 이유
pub const REASON_NONE: u8 = 0;
pub const REASON_REFUSED: u8 = 1;
pub const REASON_TIMEOUT: u8 = 2;
pub const REASON_UNREACH: u8 = 3;
pub const REASON_OTHER: u8 = 4;
pub const REASON_NETLOST: u8 = 5;

/// TCP_OPEN 플래그: 3단계에서는 지원하지 않음 (BADARG)
pub const OPEN_PASSIVE: u8 = 0x01;

/// 호스트가 가지거나 안 가질 수 있는 기능 (9.0.23 `NetHost` 의 함수 칸 — NULL 이면 "네트워크 없음")
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFn {
    NetState,
    GetIpinfo,
    DnsStart,
    DnsResult,
    DnsCancel,
    TcpOpen,
    TcpClose,
    TcpState,
    TcpSend,
    TcpRecv,
    TcpFlush,
    TcpInfo,
    UdpOpen,
    UdpClose,
    UdpState,
    UdpSend,
    UdpRecv,
    EchoSend,
    EchoRecv,
}

/// 호스트(UEFI 쪽 TCP/IP) 연결부 (9.0.23 `NetHost`). 돌려주는 값 0 = 성공, 그 밖 = `E_*` 오류 코드(1~255, 그 밖의 수는 `E_HOST`).
/// [`NetHost::has`] 가 `false` 인 기능은 부르지 않고 "네트워크 없음"(`E_NETDOWN`)으로 본다. 기본 구현은 모두 `E_NETDOWN` 이다.
pub trait NetHost {
    /// 이 기능이 있나 (기본: 있음)
    fn has(&self, _f: HostFn) -> bool {
        true
    }
    /// `NET_*` 중 하나
    fn net_state(&mut self) -> i32 {
        NET_DOWN
    }
    /// 로컬 IP, 서브넷, 게이트웨이, DNS1, DNS2 (각 4바이트)
    fn get_ipinfo(&mut self, _out: &mut [u8; 20]) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn dns_start(&mut self, _name: &[u8]) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// `status` = `DNS_*`, `ip`, `err` = DNS 오류 번호(실패 때만 뜻이 있음)
    fn dns_result(&mut self, _status: &mut u8, _ip: &mut [u8; 4], _err: &mut u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn dns_cancel(&mut self) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn tcp_open(&mut self, _lport: u16, _rip: &[u8; 4], _rport: u16, _flags: u8, _handle: &mut u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn tcp_close(&mut self, _handle: u8, _abort: bool) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn tcp_state(&mut self, _handle: u8, _state: &mut u8, _rx_avail: &mut u16, _tx_free: &mut u16, _reason: &mut u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// `accepted` 는 받아들인 바이트 수 (`data.len()` 을 넘으면 카드가 `E_HOST` 로 본다)
    fn tcp_send(&mut self, _handle: u8, _data: &[u8], _push: bool, _accepted: &mut i32) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// `dst.len()` = 최대 길이. `got` 가 그것을 넘으면 카드가 `E_HOST` 로 본다
    fn tcp_recv(&mut self, _handle: u8, _dst: &mut [u8], _got: &mut i32) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn tcp_flush(&mut self, _handle: u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// 상대 IP(4), 상대 포트(2, LE), 내 포트(2, LE)
    fn tcp_info(&mut self, _handle: u8, _out: &mut [u8; 8]) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn udp_open(&mut self, _lport: u16, _handle: &mut u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn udp_close(&mut self, _handle: u8) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn udp_state(&mut self, _handle: u8, _count: &mut u8, _oldest: &mut u16, _lport: &mut u16) -> i32 {
        i32::from(E_NETDOWN)
    }
    fn udp_send(&mut self, _handle: u8, _rip: &[u8; 4], _rport: u16, _data: &[u8]) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// 받은 자료가 없으면 `E_NODATA`. 자료가 `dst.len()` 보다 길면 앞부분만 주고 나머지는 버린다
    fn udp_recv(&mut self, _handle: u8, _dst: &mut [u8], _srcip: &mut [u8; 4], _srcport: &mut u16, _got: &mut i32) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// ICMP 에코
    fn echo_send(&mut self, _rip: &[u8; 4], _ttl: u8, _id: u16, _seq: u16, _len: u16) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// 응답이 없으면 `E_NODATA`
    fn echo_recv(&mut self, _out: &mut [u8; 11]) -> i32 {
        i32::from(E_NETDOWN)
    }
    /// 8.0.46 롬(INIT)이 부팅 중에 부르는 "계속 기다릴까?" (9.0.23 `netcard_bootwait_cb`). `start` = 이번 부팅의 첫 물음.
    /// 반환: 비트 0 = 더 기다림, 비트 1 = 무선 카트리지, 비트 2 = 덤. 기본: 0
    fn boot_wait(&mut self, _start: bool) -> i32 {
        0
    }
    /// 8.0.49 안내 화면에 찍을 글자를 `buf` 에 넣고 글자 수를 돌려줌 (9.0.23 `netcard_boottext_cb`, `buf.len()` = 41). 기본: 0
    fn boot_text(&mut self, _buf: &mut [u8]) -> i32 {
        0
    }
    /// 8.0.47 부팅 중 F2 — 호스트가 네트워크 설정 창을 연다 (9.0.23 `netcard_bootsetup_cb`). 기본: 아무것도 안 함
    fn boot_setup(&mut self) {}
}

impl core::fmt::Debug for dyn NetHost + '_ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("dyn NetHost")
    }
}

/// 호스트가 없음 (9.0.23 `host` 가 모두 NULL): 모든 기능 없음, 링크 DOWN
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHost;

impl NetHost for NoHost {
    fn has(&self, _f: HostFn) -> bool {
        false
    }
}

/// 네트워크 카트리지 장치 (9.0.23 `NetCard`, 호스트 칸은 뺌 — 호출마다 넘긴다)
#[derive(Clone, Debug)]
pub struct NetCard {
    /// 글자 화면 설정 우편함
    pub term: SetupTerm,
    /// 8 의 배수
    pub base: u8,
    pub enabled: bool,
    // 상태
    busy: bool,
    done: bool,
    err: bool,
    irq: bool,
    irq_enable: bool,
    /// DNS_SETIP 로 저장한 IP
    dns_ip_valid: bool,
    dns_ip: [u8; 4],
    errcode: u8,
    /// 이 사이클이 되면 BUSY 가 풀린다 (상태 파일 기록은 u64 와 같은 바이트)
    busy_until: Cycles,
    // 명령 틀
    cmd: u8,
    args: [u8; ARG_MAX],
    nargs: usize,
    res: [u8; RES_MAX],
    nres: usize,
    res_pos: usize,
    // 데이터 창 (+1)
    tx: [u8; DATA_MAX],
    tx_len: usize,
    rx: [u8; DATA_MAX],
    rx_len: usize,
    rx_pos: usize,
    /// 실행한 명령 수 (9.0.23 전역 `netcard_act` — 네트워크 아이콘이 '쓰는 중'을 알아봄). 저장 안 함
    pub act: u32,
}

impl Default for NetCard {
    fn default() -> Self {
        Self::new(DEFAULT_BASE)
    }
}

fn put16(p: &mut [u8], v: u32) {
    if let [a, b, ..] = p {
        *a = v as u8;
        *b = (v >> 8) as u8;
    }
}

impl NetCard {
    /// 전원 투입. 사용 안 함(`enabled = false`) 상태 (9.0.23 `netcard_init`)
    pub const fn new(base: u8) -> Self {
        Self {
            term: SetupTerm::new(),
            base: base & 0xF8,
            enabled: false,
            busy: false,
            done: false,
            err: false,
            irq: false,
            irq_enable: false,
            dns_ip_valid: false,
            dns_ip: [0; 4],
            errcode: E_OK,
            busy_until: Cycles::ZERO,
            cmd: 0,
            args: [0; ARG_MAX],
            nargs: 0,
            res: [0; RES_MAX],
            nres: 0,
            res_pos: 0,
            tx: [0; DATA_MAX],
            tx_len: 0,
            rx: [0; DATA_MAX],
            rx_len: 0,
            rx_pos: 0,
            act: 0,
        }
    }

    fn clear_cmd(&mut self) {
        self.cmd = 0;
        self.nargs = 0;
        self.nres = 0;
        self.res_pos = 0;
        self.tx_len = 0;
        self.rx_len = 0;
        self.rx_pos = 0;
    }

    /// MSX 리셋 (9.0.23 `netcard_reset`). `enabled`·`base` 는 그대로
    pub fn reset(&mut self) {
        self.term = SetupTerm::new();
        self.busy = false;
        self.done = false;
        self.err = false;
        self.irq = false;
        self.irq_enable = false;
        self.errcode = E_OK;
        self.busy_until = Cycles::ZERO;
        self.dns_ip_valid = false;
        self.clear_cmd();
    }

    /// 이 포트가 이 장치 것인가 (정렬 8포트 중 +0~+3)
    pub fn owns(&self, port: u16) -> bool {
        self.enabled && (port & 0xF8) as u8 == self.base && (port & 7) < 4
    }

    /// 1 이면 MSX 인터럽트 선을 올린다
    pub fn irq_line(&self) -> bool {
        self.enabled && self.irq && self.irq_enable
    }

    /// 호스트 쪽 비동기 이벤트용 (받은 자료·망 상태 변화)
    pub fn raise_irq(&mut self) {
        self.irq = true;
    }

    /// 프레임마다 한 번 이상 호출 (BUSY 해제용). `cycles` = CPU 사이클 카운터
    pub fn tick(&mut self, cycles: Cycles) {
        if self.busy && cycles >= self.busy_until {
            self.busy = false;
            if self.errcode != E_OK {
                self.err = true;
            } else {
                self.done = true;
            }
        }
    }

    fn fail(&mut self, code: u8) {
        self.errcode = code;
        self.nres = 0;
        self.res_pos = 0;
    }

    /// 호스트 호출의 반환값(0 = 성공)을 오류 코드로 옮긴다. 1 이상 255 이하가 아니면 호스트 오류로 본다.
    fn host_rc(&mut self, rc: i32) {
        if rc != 0 {
            self.fail(if rc > 0 && rc < 256 { rc as u8 } else { E_HOST });
        }
    }

    fn handle_ok(&mut self, h: u8) -> bool {
        if usize::from(h) >= MAX_CONN {
            self.fail(E_NOHANDLE);
            return false;
        }
        true
    }

    fn udp_handle_ok(&mut self, h: u8) -> bool {
        if usize::from(h) >= MAX_UDP {
            self.fail(E_NOHANDLE);
            return false;
        }
        true
    }

    /// 명령 실행: 결과를 바로 계산해 두고, BUSY 만 시간을 두고 푼다.
    fn run_cmd(&mut self, h: &mut dyn NetHost, cmd: u8) {
        self.act = self.act.wrapping_add(1);
        self.cmd = cmd;
        self.errcode = E_OK;
        self.nres = 0;
        self.res_pos = 0;
        let nargs = self.nargs;
        match cmd {
            CMD_RESET => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else {
                    // 하드웨어 리셋과 달리 인터럽트 마스크 설정은 둔다
                    let en = self.irq_enable;
                    self.reset();
                    self.irq_enable = en;
                    self.cmd = cmd;
                }
            }
            CMD_NET_STATE => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else {
                    self.res[0] = host_state(h) as u8;
                    self.nres = 1;
                }
            }
            CMD_GET_IPINFO => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else if host_state(h) != NET_UP || !h.has(HostFn::GetIpinfo) {
                    self.fail(E_NETDOWN);
                } else if let Some(out) = self.res.first_chunk_mut::<20>() {
                    if h.get_ipinfo(out) != 0 {
                        self.fail(E_HOST);
                    } else {
                        self.nres = 20;
                    }
                } else {
                    self.fail(E_HOST);
                }
            }
            CMD_DNS_START => {
                let len = if nargs >= 1 { usize::from(self.args[0]) } else { 0 };
                if len < 1 || nargs != 1 + len {
                    self.fail(E_BADARG);
                } else {
                    self.dns_ip_valid = false;
                    if host_state(h) != NET_UP || !h.has(HostFn::DnsStart) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.dns_start(&self.args[1..1 + len]);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_DNS_RESULT => {
                let (mut st, mut ip, mut err) = (DNS_FAIL, [0u8; 4], 0u8);
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else if self.dns_ip_valid {
                    // IP 직접 질의의 저장된 결과
                    self.res[0] = DNS_OK;
                    self.res[1..5].copy_from_slice(&self.dns_ip);
                    self.res[5] = 0;
                    self.nres = 6;
                } else if !h.has(HostFn::DnsResult) {
                    self.fail(E_NETDOWN);
                } else if h.dns_result(&mut st, &mut ip, &mut err) != 0 {
                    self.fail(E_HOST);
                } else {
                    self.res[0] = st;
                    self.res[1..5].copy_from_slice(&ip);
                    self.res[5] = if st == DNS_FAIL { err } else { 0 };
                    self.nres = 6;
                }
            }
            CMD_DNS_SETIP => {
                if nargs != 4 {
                    self.fail(E_BADARG);
                } else {
                    self.dns_ip.copy_from_slice(&self.args[..4]);
                    self.dns_ip_valid = true;
                }
            }
            CMD_DNS_CANCEL => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else {
                    self.dns_ip_valid = false;
                    if !h.has(HostFn::DnsCancel) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.dns_cancel();
                        self.host_rc(rc);
                    }
                }
            }
            CMD_TCP_OPEN => {
                let mut handle = 0u8;
                if nargs != 9 {
                    self.fail(E_BADARG);
                    return;
                }
                let lport = u16::from(self.args[0]) | (u16::from(self.args[1]) << 8);
                let rport = u16::from(self.args[6]) | (u16::from(self.args[7]) << 8);
                let flags = self.args[8];
                if rport == 0 || flags & OPEN_PASSIVE != 0 {
                    self.fail(E_BADARG);
                } else if host_state(h) != NET_UP || !h.has(HostFn::TcpOpen) {
                    self.fail(E_NETDOWN);
                } else {
                    let rip = [self.args[2], self.args[3], self.args[4], self.args[5]];
                    let rc = h.tcp_open(lport, &rip, rport, flags, &mut handle);
                    if rc != 0 {
                        self.host_rc(rc);
                    } else {
                        self.res[0] = handle;
                        self.nres = 1;
                    }
                }
            }
            CMD_TCP_CLOSE | CMD_TCP_ABORT => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    if !h.has(HostFn::TcpClose) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.tcp_close(self.args[0], cmd == CMD_TCP_ABORT);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_TCP_STATE => {
                let (mut state, mut reason, mut rxa, mut txf) = (0u8, 0u8, 0u16, 0u16);
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    if !h.has(HostFn::TcpState) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.tcp_state(self.args[0], &mut state, &mut rxa, &mut txf, &mut reason);
                        if rc != 0 {
                            self.host_rc(rc);
                        } else {
                            self.res[0] = state;
                            put16(&mut self.res[1..], u32::from(rxa));
                            put16(&mut self.res[3..], u32::from(txf));
                            self.res[5] = reason;
                            self.nres = 6;
                        }
                    }
                }
            }
            CMD_TCP_SEND => {
                let mut accepted = 0i32;
                if nargs != 4 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    let len = usize::from(self.args[1]) | (usize::from(self.args[2]) << 8);
                    // 보낼 자료는 미리 데이터 포트(+1)로 써 둔 것의 앞쪽 len 바이트이다
                    if len < 1 || len > self.tx_len {
                        self.fail(E_BADARG);
                    } else if !h.has(HostFn::TcpSend) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.tcp_send(self.args[0], &self.tx[..len], self.args[3] & 1 != 0, &mut accepted);
                        if rc != 0 {
                            self.host_rc(rc);
                        } else if accepted < 0 || accepted as usize > len {
                            self.fail(E_HOST);
                        } else {
                            put16(&mut self.res, accepted as u32);
                            self.nres = 2;
                        }
                    }
                }
            }
            CMD_TCP_RECV => {
                let mut got = 0i32;
                if nargs != 3 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    let maxlen = usize::from(self.args[1]) | (usize::from(self.args[2]) << 8);
                    if !(1..=DATA_MAX).contains(&maxlen) {
                        self.fail(E_BADARG);
                    } else if !h.has(HostFn::TcpRecv) {
                        self.fail(E_NETDOWN);
                    } else {
                        self.rx_len = 0;
                        self.rx_pos = 0;
                        let rc = h.tcp_recv(self.args[0], &mut self.rx[..maxlen], &mut got);
                        if rc != 0 {
                            self.host_rc(rc);
                        } else if got < 0 || got as usize > maxlen {
                            self.fail(E_HOST);
                        } else {
                            self.rx_len = got as usize;
                            put16(&mut self.res, got as u32);
                            self.nres = 2;
                        }
                    }
                }
            }
            CMD_TCP_FLUSH => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    if !h.has(HostFn::TcpFlush) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.tcp_flush(self.args[0]);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_TCP_INFO => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.handle_ok(self.args[0]) {
                    if !h.has(HostFn::TcpInfo) {
                        self.fail(E_NETDOWN);
                    } else if let Some(out) = self.res.first_chunk_mut::<8>() {
                        if h.tcp_info(self.args[0], out) != 0 {
                            self.fail(E_NOHANDLE);
                        } else {
                            self.nres = 8;
                        }
                    } else {
                        self.fail(E_HOST);
                    }
                }
            }
            CMD_UDP_OPEN => {
                let mut handle = 0u8;
                if nargs != 2 {
                    self.fail(E_BADARG);
                } else if host_state(h) != NET_UP || !h.has(HostFn::UdpOpen) {
                    self.fail(E_NETDOWN);
                } else {
                    let rc = h.udp_open(u16::from(self.args[0]) | (u16::from(self.args[1]) << 8), &mut handle);
                    if rc != 0 {
                        self.host_rc(rc);
                    } else {
                        self.res[0] = handle;
                        self.nres = 1;
                    }
                }
            }
            CMD_UDP_CLOSE => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.udp_handle_ok(self.args[0]) {
                    if !h.has(HostFn::UdpClose) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.udp_close(self.args[0]);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_UDP_STATE => {
                let (mut count, mut oldest, mut lport) = (0u8, 0u16, 0u16);
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else if self.udp_handle_ok(self.args[0]) {
                    if !h.has(HostFn::UdpState) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rc = h.udp_state(self.args[0], &mut count, &mut oldest, &mut lport);
                        if rc != 0 {
                            self.host_rc(rc);
                        } else {
                            self.res[0] = count;
                            put16(&mut self.res[1..], u32::from(oldest));
                            put16(&mut self.res[3..], u32::from(lport));
                            self.nres = 5;
                        }
                    }
                }
            }
            CMD_UDP_SEND => {
                if nargs != 9 {
                    self.fail(E_BADARG);
                } else if self.udp_handle_ok(self.args[0]) {
                    let rport = u16::from(self.args[5]) | (u16::from(self.args[6]) << 8);
                    let len = usize::from(self.args[7]) | (usize::from(self.args[8]) << 8);
                    // 자료는 미리 데이터 포트(+1)로 써 둔 것의 앞쪽 len 바이트. 길이 0인 데이터그램도 허용
                    if rport == 0 || len > UDP_MAX || len > self.tx_len {
                        self.fail(E_BADARG);
                    } else if host_state(h) != NET_UP || !h.has(HostFn::UdpSend) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rip = [self.args[1], self.args[2], self.args[3], self.args[4]];
                        let rc = h.udp_send(self.args[0], &rip, rport, &self.tx[..len]);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_UDP_RECV => {
                let (mut got, mut sip, mut sport) = (0i32, [0u8; 4], 0u16);
                if nargs != 3 {
                    self.fail(E_BADARG);
                } else if self.udp_handle_ok(self.args[0]) {
                    let maxlen = usize::from(self.args[1]) | (usize::from(self.args[2]) << 8);
                    if maxlen > DATA_MAX {
                        self.fail(E_BADARG);
                    } else if !h.has(HostFn::UdpRecv) {
                        self.fail(E_NETDOWN);
                    } else {
                        self.rx_len = 0;
                        self.rx_pos = 0;
                        let rc = h.udp_recv(self.args[0], &mut self.rx[..maxlen], &mut sip, &mut sport, &mut got);
                        if rc != 0 {
                            self.host_rc(rc);
                        } else if got < 0 || got as usize > maxlen {
                            self.fail(E_HOST);
                        } else {
                            self.rx_len = got as usize;
                            self.res[..4].copy_from_slice(&sip);
                            put16(&mut self.res[4..], u32::from(sport));
                            put16(&mut self.res[6..], got as u32);
                            self.nres = 8;
                        }
                    }
                }
            }
            CMD_ECHO_SEND => {
                if nargs != 11 {
                    self.fail(E_BADARG);
                } else {
                    let id = u16::from(self.args[5]) | (u16::from(self.args[6]) << 8);
                    let seq = u16::from(self.args[7]) | (u16::from(self.args[8]) << 8);
                    let len = u16::from(self.args[9]) | (u16::from(self.args[10]) << 8);
                    if len > 1400 {
                        self.fail(E_BADARG);
                    } else if host_state(h) != NET_UP || !h.has(HostFn::EchoSend) {
                        self.fail(E_NETDOWN);
                    } else {
                        let rip = [self.args[0], self.args[1], self.args[2], self.args[3]];
                        let rc = h.echo_send(&rip, self.args[4], id, seq, len);
                        self.host_rc(rc);
                    }
                }
            }
            CMD_BOOT_WAIT => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else {
                    let r = h.boot_wait(self.args[0] != 0);
                    self.res[0] = (r & 1) as u8;
                    self.res[1] = ((r >> 1) & 1) as u8;
                    self.res[2] = ((r >> 2) & 1) as u8;
                    self.nres = 3;
                }
            }
            CMD_BOOT_TEXT => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else {
                    let mut tb = [0u8; 44];
                    let mut n = h.boot_text(&mut tb[..41]);
                    n = n.clamp(0, 40);
                    let n = n as usize;
                    self.res[0] = n as u8;
                    self.res[1..1 + n].copy_from_slice(&tb[..n]);
                    self.nres = 1 + n;
                }
            }
            CMD_SETUP_TERM => {
                if nargs != 1 {
                    self.fail(E_BADARG);
                } else {
                    let (go, n) = self.term.exchange(self.args[0], &mut self.rx);
                    self.rx_len = n;
                    self.rx_pos = 0;
                    self.res[0] = u8::from(go);
                    put16(&mut self.res[1..], n as u32);
                    self.nres = 3;
                }
            }
            CMD_BOOT_SETUP => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else {
                    h.boot_setup();
                }
            }
            CMD_ECHO_RECV => {
                if nargs != 0 {
                    self.fail(E_BADARG);
                } else if !h.has(HostFn::EchoRecv) {
                    self.fail(E_NETDOWN);
                } else if let Some(out) = self.res.first_chunk_mut::<11>() {
                    let rc = h.echo_recv(out);
                    if rc != 0 {
                        self.host_rc(rc);
                    } else {
                        self.nres = 11;
                    }
                } else {
                    self.fail(E_HOST);
                }
            }
            _ => self.fail(E_BADCMD),
        }
        // 데이터 창으로 쓴 자료는 SEND 한 번에만 쓰인다. 성공이든 실패든, 남은 자료는 MSX 가 다시 쓴다
        if cmd != CMD_RESET {
            self.tx_len = 0;
        }
    }

    /// 포트 읽기 (9.0.23 `netcard_io_read`). `cycles` = CPU 사이클 카운터
    pub fn io_read(&mut self, h: &mut dyn NetHost, port: Port, cycles: Cycles) -> u8 {
        self.tick(cycles);
        match port.low() & 3 {
            0 => {
                let mut s = 0u8;
                if self.busy {
                    s |= ST_BUSY;
                }
                if self.done {
                    s |= ST_DONE;
                }
                if self.irq {
                    s |= ST_IRQ;
                }
                if host_state(h) == NET_UP {
                    s |= ST_NETUP;
                }
                if self.err {
                    s |= ST_ERR;
                }
                s
            }
            1 => {
                if self.rx_pos < self.rx_len {
                    let v = self.rx[self.rx_pos];
                    self.rx_pos += 1;
                    v
                } else {
                    0xFF
                }
            }
            2 => {
                if self.res_pos < self.nres {
                    let v = self.res[self.res_pos];
                    self.res_pos += 1;
                    v
                } else {
                    0xFF
                }
            }
            _ => self.errcode,
        }
    }

    /// 포트 쓰기 (9.0.23 `netcard_io_write`). 쓴 뒤 호출 쪽이 IRQ 선을 맞춘다 (`irq_line`)
    pub fn io_write(&mut self, h: &mut dyn NetHost, port: Port, v: u8, cycles: Cycles) {
        self.tick(cycles);
        match port.low() & 3 {
            0 => {
                if self.busy {
                    return; // BUSY 동안 명령 쓰기는 무시
                }
                self.done = false;
                self.err = false;
                self.run_cmd(h, v);
                self.busy = true;
                self.busy_until = cycles.wrapping_add(BUSY_CYCLES);
                self.nargs = 0; // 다음 명령의 인자를 새로 받는다 (결과는 남긴다)
            }
            1 => {
                if !self.busy && self.tx_len < DATA_MAX {
                    self.tx[self.tx_len] = v;
                    self.tx_len += 1;
                }
            }
            2 => {
                if !self.busy && self.nargs < ARG_MAX {
                    self.args[self.nargs] = v;
                    self.nargs += 1;
                }
            }
            _ => {
                self.irq_enable = v & INT_ENABLE != 0;
                if v & INT_ACK != 0 {
                    self.irq = false;
                }
            }
        }
    }
}

fn host_state(h: &mut dyn NetHost) -> i32 {
    if h.has(HostFn::NetState) { h.net_state() } else { NET_DOWN }
}

/// 상태 저장 (9.0.23 `NET ` 덩이 = 구조체 통째. 호스트 칸은 뺌). 불러온 뒤 기계가 [`NetCard::reset`] 한다 (9.0.23 `msx_state_load` 끝)
impl Field for NetCard {
    fn st(&mut self, v: &mut dyn Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; base, enabled, busy, done, err, irq, irq_enable, dns_ip_valid, dns_ip, errcode, busy_until, cmd, args, nargs, res, nres, res_pos, tx, tx_len, rx, rx_len, rx_pos);
        v.leave();
    }
}


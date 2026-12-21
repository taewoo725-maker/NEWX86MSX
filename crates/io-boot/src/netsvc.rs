// made in Kim.T.W. 수정일 : 2026-12-21
//! 네트워크 서비스 (N3): 랜카드·IP 스택(`net::Net`)은 **IO 코어**가 돌리고(USB 컨트롤러를 IO 코어가 넘겨받았으므로), MSX 쪽(메인 코어)의 `NetHost` 는
//! 요청을 IO 코어에 보내고 답을 기다리는 대리자([`NetProxy`])다 — 파일 서비스와 같은 생각이지만 호출이 작고 짧아 **칸이 하나인 동기 요청·답**으로 한다.
//!
//! 요청 칸 [`RPC`] 의 상태: `FREE`(메인만 만짐) → 메인이 내용을 쓰고 `REQ` 로 → IO 코어가 처리해 결과를 쓰고 `DONE` 으로 → 메인이 읽고 `FREE`.
//! 메인이 답을 [`CALL_TIMEOUT_MS`] 안에 못 받으면 `E_HOST` 를 돌려주고 칸은 `REQ` 로 남겨 둔다(IO 코어가 아직 처리 중이거나 멎음 — 그 사이 호출은 바로 `E_HOST`, 코어가 늦게라도 `DONE` 을 내면 다음 호출이 버리고 `FREE` 로 돌린다).
//! 자주 읽는 망 상태(`NET_*`)와 "알릴 일" 깃발은 칸을 거치지 않고 원자 변수로 공개한다(상태 포트를 읽을 때마다 요청하지 않게).

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};

use io_usb::xhci::{Nic as UsbNic, Xhci};
use msx_core::netcard::{E_HOST, NET_DOWN, NET_UP, NetHost};
use io_svc::stall::RpcEntry;
use net::{Net, NetAux, NetBufs};
use nic_pci::uefi::PciNic;

use crate::wifisvc::{WifiAp, WifiRt, WifiStatus};

/// 답을 기다리는 최대 시간(ms)
pub const CALL_TIMEOUT_MS: u64 = 500;
/// 한 번에 오가는 자료 최대(= 네트워크 카드 자료 창 `DATA_MAX`)
pub const DATA: usize = 2048;
/// [`Op::WifiAps`] 의 공유기 하나 크기 (SSID 33 · 길이 · 세기 · 보안 · 채널)
const AP_REC: usize = 37;
/// 한 번에 넘기는 공유기 수 (자료 창 2 KiB 안)
pub const AP_BATCH: usize = DATA / AP_REC;

const FREE: u8 = 0;
const REQ: u8 = 1;
const DONE: u8 = 2;
const _: () = assert!(FREE == RpcEntry::FREE && REQ == RpcEntry::REQ && DONE == RpcEntry::DONE);

/// IO 코어가 공개하는 인터넷 길의 망 상태(`NET_DOWN`/`NET_SETUP`/`NET_UP`).
pub(crate) static NET_STATE: AtomicU8 = AtomicU8::new(NET_DOWN as u8);
/// 유선·무선 각각의 망 상태
pub(crate) static SIDE_STATE: [AtomicU8; 2] = [AtomicU8::new(NET_DOWN as u8), AtomicU8::new(NET_DOWN as u8)];
/// 유선·무선이 DHCP 로 받아 쓰는 것: 주소·마스크·게이트웨이·DNS·임대 초 (주소 0 = 없음) — 셸이 설정에 적어 둔다 ([`NetProxy::lease`])
static LEASE: [[AtomicU32; 5]; 2] = [const { [const { AtomicU32::new(0) }; 5] }; 2];

/// IO 코어: 지금 쓰는 임대를 올린다 (`side` 0 = 유선, 1 = 무선)
pub(crate) fn publish_lease(side: usize, l: Option<(net::Manual, u32)>) {
    let v = l.map_or([0; 5], |(a, secs)| {
        [u32::from_be_bytes(a.ip), u32::from_be_bytes(a.mask), u32::from_be_bytes(a.gw), u32::from_be_bytes(a.dns), secs]
    });
    for i in (0..5).rev() {
        LEASE[side][i].store(v[i], Ordering::Release);
    }
}
/// 셸이 알린 유선(비트 0)·무선(비트 1) 스위치 — IO 코어가 인터넷 길을 고를 때 본다 ([`NetProxy::set_switches`])
static SWITCHES: AtomicU8 = AtomicU8::new(0);
/// 무선 스위치를 끈 횟수 (자동 접속이 껐다 켠 것을 알아챔)
static WIFI_OFFS: AtomicU32 = AtomicU32::new(0);
/// 지금 인터넷 길이 무선인가 (IO 코어가 씀)
pub(crate) static ROUTE_WIFI: AtomicBool = AtomicBool::new(false);

/// (유선 스위치, 무선 스위치)
pub(crate) fn switches() -> (bool, bool) {
    let v = SWITCHES.load(Ordering::Relaxed);
    (v & 1 != 0, v & 2 != 0)
}

/// 요청이 가는 쪽: 인터넷 길(MSX·시계) · 유선 · 무선
const SIDE_ROUTE: u8 = 0;
const SIDE_WIRED: u8 = 1;
const SIDE_WIFI: u8 = 2;
/// 무선 접속 상태 사본 (IO 코어가 쓰고 메인이 읽음): 알려짐·켜짐·찾는 중 비트, 단계(16~23), 실패 코드(0~15)
static WIFI_NOW: AtomicU32 = AtomicU32::new(0);
const WIFI_KNOWN: u32 = 1 << 31;
const WIFI_READY: u32 = 1 << 30;
const WIFI_SCAN: u32 = 1 << 29;

pub(crate) fn publish_wifi(s: &WifiStatus) {
    let v = WIFI_KNOWN
        | if s.ready { WIFI_READY } else { 0 }
        | if s.scanning { WIFI_SCAN } else { 0 }
        | u32::from(s.step) << 16
        | u32::from(s.fail_code as u16);
    WIFI_NOW.store(v, Ordering::Relaxed);
}
/// 무선 상태 한 벌 (상태 · 무선 쪽 주소 정보 · 찾은 공유기) — IO 코어가 적고 메인은 **읽기만**(기다리지 않음).
/// 2026-12-18 2번 PC: 창·자동 접속이 2 초마다 요청을 보내 IO 코어 답을 기다리느라 MSX 가 20~30 ms 멈췄음 (CLAUDE.md 1번)
#[derive(Clone, Copy)]
struct WifiSnap {
    st: WifiStatus,
    net: Option<NetStatus>,
    n: u8,
    aps: [WifiAp; SNAP_APS],
}
/// 사본에 담는 공유기 수 (창 목록 `MAX_ROWS` 48 과 같음)
pub const SNAP_APS: usize = 48;
/// 두 칸을 번갈아 적는다: IO 코어는 메인이 보지 않는 칸에 다 적은 뒤 [`SNAP_IDX`] 를 바꾼다.
/// 메인이 한 칸을 베끼는 데 수 µs, 같은 칸을 다시 적는 것은 적어도 두 번 바꾼 뒤(수십 ms)라 겹치지 않는다.
struct SnapBufs(UnsafeCell<MaybeUninit<[WifiSnap; 2]>>);
// SAFETY: 쓰는 쪽은 IO 코어 하나, 읽는 쪽은 메인 하나 — 위의 두 칸 약속으로 같은 칸을 동시에 쓰고 읽지 않는다.
unsafe impl Sync for SnapBufs {}
static SNAP: SnapBufs = SnapBufs(UnsafeCell::new(MaybeUninit::uninit()));
/// 다 적힌 칸 번호 (0·1), 아직 없으면 `SNAP_NONE`
static SNAP_IDX: AtomicU8 = AtomicU8::new(SNAP_NONE);
const SNAP_NONE: u8 = 0xFF;
/// 마지막으로 적은 때(ms)와 그때의 상태 — IO 코어만 씀
static SNAP_AT: AtomicU32 = AtomicU32::new(0);
static SNAP_KEY: AtomicU32 = AtomicU32::new(u32::MAX);
/// 바뀐 것이 없으면 이 간격(ms)마다 한 번 (공유기 세기·주고받은 수 갱신)
const SNAP_MS: u32 = 50;

/// 무선 상태 한 벌을 적는다 (IO 코어, 고리마다 부름). 단계·찾는 중·공유기 수·주소가 바뀌었거나 [`SNAP_MS`] 가 지났을 때만.
pub(crate) fn publish_snap(w: &WifiRt, wnet: Option<&mut Net<'static>>, now_ms: u32) {
    let st = w.status();
    let net = wnet.map(net_status);
    let key = u32::from(st.ready)
        | u32::from(st.scanning) << 1
        | u32::from(net.is_some_and(|n| n.has_ip)) << 2
        | u32::from(net.is_some_and(|n| n.link)) << 3
        | u32::from(st.step) << 8
        | u32::from(st.ap_count) << 16
        | u32::from(st.state) << 24;
    if key == SNAP_KEY.load(Ordering::Relaxed) && now_ms.wrapping_sub(SNAP_AT.load(Ordering::Relaxed)) < SNAP_MS {
        return;
    }
    SNAP_KEY.store(key, Ordering::Relaxed);
    SNAP_AT.store(now_ms, Ordering::Relaxed);
    let mut s = WifiSnap { st, net, n: 0, aps: [WifiAp::default(); SNAP_APS] };
    for (i, a) in s.aps.iter_mut().enumerate() {
        let Some(x) = w.ap(i) else { break };
        *a = x;
        s.n += 1;
    }
    let cur = SNAP_IDX.load(Ordering::Relaxed);
    let next = if cur == 0 { 1 } else { 0 };
    // SAFETY: 메인은 `cur` 칸만 읽는다(위 약속). `next` 칸은 지금 IO 코어(여기)만 만진다.
    unsafe {
        let p = (*SNAP.0.get()).as_mut_ptr() as *mut WifiSnap;
        core::ptr::write_volatile(p.add(usize::from(next)), s);
    }
    SNAP_IDX.store(next, Ordering::Release);
}

/// 다 적힌 무선 상태 한 벌을 베낀다 (메인 — 기다리지 않음). 아직 없으면 `None`
fn snap() -> Option<WifiSnap> {
    let i = SNAP_IDX.load(Ordering::Acquire);
    if i == SNAP_NONE {
        return None;
    }
    // SAFETY: `i` 칸은 IO 코어가 다 적은 뒤 알린 칸이고, 다시 적으려면 두 번 바꿔야 한다(수십 ms).
    Some(unsafe { core::ptr::read_volatile(((*SNAP.0.get()).as_ptr() as *const WifiSnap).add(usize::from(i))) })
}

/// 망 상태 한 벌 (`Op::Status` 와 사본이 같이 씀)
fn net_status(n: &mut Net<'static>) -> NetStatus {
    let (link, has_ip, rx, tx) = n.diag();
    NetStatus { state: n.net_state(), link, has_ip, rx_frames: rx, tx_frames: tx, info: if has_ip { n.ipinfo() } else { [0; 20] }, manual: n.config().is_some() }
}

/// IO 코어가 올리는 "알릴 일이 있음" 깃발 — 메인이 [`crate::Storage::net_event`] 로 가져가며 지운다.
pub(crate) static NET_EVENT: AtomicBool = AtomicBool::new(false);
/// 부팅 중 롬에서 F2 — 셸이 무선 네트워크 설정 창을 열어야 함(연 창을 닫으면 셸이 지움, 9.0.23 `net_bootsetup` → `open_net(1)`)
static BOOT_SETUP: AtomicBool = AtomicBool::new(false);
/// 붙을 공유기가 정해져 있음 (9.0.23 `net_ssid[0] || net_sv_n`) — 셸이 설정을 읽은 뒤·무선 창에서 접속한 뒤 알림 ([`NetProxy::set_ssid_known`])
static SSID_SET: AtomicBool = AtomicBool::new(false);
/// 부팅 때 주소를 기다리는 최대 시간 (ms) — 켤 때 설정 값, F2 설정 화면에서 바꾸면 [`NetProxy::set_boot_wait`]
static BOOT_WAIT_MS: AtomicU32 = AtomicU32::new(0);

/// 네트워크 창이 보는 상태 한 벌 ([`NetProxy::status`])
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetStatus {
    /// `NET_DOWN`·`NET_SETUP`·`NET_UP`
    pub state: i32,
    /// 케이블 연결
    pub link: bool,
    /// 주소를 가짐
    pub has_ip: bool,
    /// 받은·보낸 프레임 수
    pub rx_frames: u32,
    pub tx_frames: u32,
    /// IP·마스크·게이트웨이·DNS1·DNS2 (주소가 없으면 0)
    pub info: [u8; 20],
    /// 수동 주소로 돌고 있음
    pub manual: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Op {
    None,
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
    /// 주소 설정 바꾸기 (`flag` = 수동, `manual` = 주소)
    SetConfig,
    /// 다시 연결 (DHCP 처음부터)
    Renew,
    /// 상태 한 벌 (`status`)
    Status,
    /// 무선: 상태·공유기 목록 한 줄·찾기·접속·끊기
    WifiStatus,
    WifiAp,
    /// 찾은 공유기 여럿을 한 번에 (`h` 번째부터, 자료 창에 [`AP_REC`] 바이트씩, `len` = 개수)
    WifiAps,
    WifiScan,
    WifiConnect,
    WifiDisconnect,
}

/// 요청 하나(입력 + 결과). 자료 창 `data` 는 입력(보낼 자료·이름)과 출력(받은 자료)에 같이 쓴다.
struct Call {
    op: Op,
    side: u8,
    h: u8,
    flag: bool, // push / abort
    flags: u8,
    ttl: u8,
    lport: u16,
    rport: u16,
    id: u16,
    seq: u16,
    len: u16, // 입력 자료 길이 / 받을 최대 길이 / PING 자료 길이
    ip: [u8; 4],
    data: [u8; DATA],
    // 결과
    rc: i32,
    handle: u8,
    state: u8,
    reason: u8,
    rx_avail: u16,
    tx_free: u16,
    got: i32,
    ipinfo: [u8; 20],
    dns_status: u8,
    dns_err: u8,
    out_ip: [u8; 4],
    out_port: u16,
    info8: [u8; 8],
    echo: [u8; 11],
    count: u8,
    oldest: u16,
    manual: net::Manual,
    status: NetStatus,
    wstat: WifiStatus,
    wap: WifiAp,
}

impl Call {
    const fn new() -> Self {
        Call {
            op: Op::None,
            side: SIDE_ROUTE,
            h: 0,
            flag: false,
            flags: 0,
            ttl: 0,
            lport: 0,
            rport: 0,
            id: 0,
            seq: 0,
            len: 0,
            ip: [0; 4],
            data: [0; DATA],
            rc: 0,
            handle: 0,
            state: 0,
            reason: 0,
            rx_avail: 0,
            tx_free: 0,
            got: 0,
            ipinfo: [0; 20],
            dns_status: 0,
            dns_err: 0,
            out_ip: [0; 4],
            out_port: 0,
            info8: [0; 8],
            echo: [0; 11],
            count: 0,
            oldest: 0,
            manual: net::Manual { ip: [0; 4], mask: [0; 4], gw: [0; 4], dns: [0; 4] },
            status: NetStatus { state: 0, link: false, has_ip: false, rx_frames: 0, tx_frames: 0, info: [0; 20], manual: false },
            wstat: WifiStatus { ready: false, fail: 0, state: 0, step: 0, fail_code: 0, scanning: false, ap_count: 0, tx: 0, rx: 0, ssid: [0; 33], ssid_len: 0, rssi: 0 },
            wap: WifiAp { ssid: [0; 33], ssid_len: 0, rssi: 0, sec: 0, chan: 0 },
        }
    }
}

struct Rpc {
    state: AtomicU8,
    call: UnsafeCell<Call>,
}

// SAFETY: `call` 은 `state` 가 정한 한쪽만 만진다(FREE·DONE = 메인, REQ = IO 코어). 넘기는 지점은 `state` 의 Release 저장 → Acquire 읽기로 이어진다.
unsafe impl Sync for Rpc {}

/// 시간 초과로 포기한 `TcpSend`/`TcpRecv` 의 소켓 (`STALE_ON` | 손잡이). 늦은 답을 버릴 때 그 소켓을 끊는다 (메인 코어만 만짐)
static STALE_SOCK: AtomicU16 = AtomicU16::new(0);
const STALE_ON: u16 = 0x100;
/// `STALE_SOCK` 의 9~10번째 비트에 요청을 낸 손잡이(`SIDE_*`, 0~2)를 함께 담는다
const STALE_SIDE_SHIFT: u16 = 9;
static RPC: Rpc = Rpc { state: AtomicU8::new(FREE), call: UnsafeCell::new(Call::new()) };

/// 메인이 보낸 요청이 와서 답을 기다리는 중인가 (읽기만 한다).
pub(crate) fn pending() -> bool {
    RPC.state.load(Ordering::Acquire) == REQ
}

/// 먼저 답해도 되는 요청이 와 있나 (`pending()` 이고 **보내기가 필요 없는** 요청). 보내기가 필요한 요청(DNS 시작·TCP 열기·닫기·보내기·받기·비우기·UDP 보내기·핑 보내기)은
/// `net` 의 `pump` → 랜카드 `tx` 를 부르는데, 걸음 앞쪽에서는 랜카드 손잡이(`IoNic`)가 아직 널이라 첫 프레임이 버려져 재전송 때까지 늦어지므로
/// 뒤쪽 `serve`(손잡이를 맞춘 뒤)에 맡긴다 (점검 2026-12-20: `exec` → `net/src/lib.rs` `pump` → `iface.poll` 길을 따라가 확인함).
/// 상태·조회·무선 제어·설정·`Renew` 만 먼저 답한다. IO 코어에서만 부른다
pub(crate) fn pending_early() -> bool {
    if !pending() {
        return false;
    }
    // SAFETY: 상태가 REQ 인 동안 칸은 IO 코어(여기) 것이다.
    let op = unsafe { (*RPC.call.get()).op };
    !op_sends(op)
}

/// 이 요청이 안에서 프레임을 내보내는가 (`net::Net` 의 `pump` 를 부르는 것들)
const fn op_sends(op: Op) -> bool {
    matches!(
        op,
        Op::DnsStart | Op::TcpOpen | Op::TcpClose | Op::TcpSend | Op::TcpRecv | Op::TcpFlush | Op::UdpSend | Op::EchoSend
    )
}

/// IO 코어가 반복마다 부른다: 요청이 와 있으면 처리해서 답한다.
pub(crate) fn serve(wired: Option<&mut Net<'static>>, wnet: Option<&mut Net<'static>>, route_wifi: bool, wifi: Option<&mut WifiRt>) {
    if RPC.state.load(Ordering::Acquire) != REQ {
        return;
    }
    // SAFETY: 상태가 REQ 인 동안 칸은 IO 코어(여기) 것이다.
    let c = unsafe { &mut *RPC.call.get() };
    let to_wifi = match c.side {
        SIDE_WIRED => false,
        SIDE_WIFI => true,
        _ => route_wifi,
    };
    let net = if to_wifi { wnet } else { wired };
    match c.op {
        Op::WifiStatus | Op::WifiAp | Op::WifiAps | Op::WifiScan | Op::WifiConnect | Op::WifiDisconnect => exec_wifi(wifi, c),
        _ => match net {
            Some(n) => exec(n, c),
            None => c.rc = i32::from(E_HOST),
        },
    }
    RPC.state.store(DONE, Ordering::Release);
}

fn exec(n: &mut Net<'static>, c: &mut Call) {
    let l = usize::from(c.len).min(DATA);
    c.rc = match c.op {
        Op::None | Op::WifiStatus | Op::WifiAp | Op::WifiAps | Op::WifiScan | Op::WifiConnect | Op::WifiDisconnect => 0,
        Op::GetIpinfo => n.get_ipinfo(&mut c.ipinfo),
        Op::DnsStart => n.dns_start(&c.data[..l]),
        Op::DnsResult => n.dns_result(&mut c.dns_status, &mut c.out_ip, &mut c.dns_err),
        Op::DnsCancel => n.dns_cancel(),
        Op::TcpOpen => n.tcp_open(c.lport, &c.ip, c.rport, c.flags, &mut c.handle),
        Op::TcpClose => n.tcp_close(c.h, c.flag),
        Op::TcpState => n.tcp_state(c.h, &mut c.state, &mut c.rx_avail, &mut c.tx_free, &mut c.reason),
        Op::TcpSend => {
            let mut acc = 0;
            let r = n.tcp_send(c.h, &c.data[..l], c.flag, &mut acc);
            c.got = acc;
            r
        }
        Op::TcpRecv => {
            let mut got = 0;
            let r = n.tcp_recv(c.h, &mut c.data[..l], &mut got);
            c.got = got;
            r
        }
        Op::TcpFlush => n.tcp_flush(c.h),
        Op::TcpInfo => n.tcp_info(c.h, &mut c.info8),
        Op::UdpOpen => n.udp_open(c.lport, &mut c.handle),
        Op::UdpClose => n.udp_close(c.h),
        Op::UdpState => n.udp_state(c.h, &mut c.count, &mut c.oldest, &mut c.rx_avail),
        Op::UdpSend => n.udp_send(c.h, &c.ip, c.rport, &c.data[..l]),
        Op::UdpRecv => {
            let mut got = 0;
            let r = n.udp_recv(c.h, &mut c.data[..l], &mut c.out_ip, &mut c.out_port, &mut got);
            c.got = got;
            r
        }
        Op::EchoSend => n.echo_send(&c.ip, c.ttl, c.id, c.seq, c.len),
        Op::EchoRecv => n.echo_recv(&mut c.echo),
        Op::SetConfig => {
            n.set_config(c.flag.then_some(c.manual));
            0
        }
        Op::Renew => {
            n.renew();
            0
        }
        Op::Status => {
            c.status = net_status(n);
            0
        }
    };
}

/// 무선 제어: 무선이 안 켜져 있으면 -1
fn exec_wifi(w: Option<&mut WifiRt>, c: &mut Call) {
    let l = usize::from(c.len).min(DATA);
    c.rc = match c.op {
        Op::WifiStatus => w.map_or(-1, |w| {
            c.wstat = w.status();
            0
        }),
        Op::WifiAp => w.map_or(-1, |w| match w.ap(usize::from(c.h)) {
            Some(a) => {
                c.wap = a;
                0
            }
            None => -2,
        }),
        Op::WifiAps => w.map_or(-1, |w| {
            let from = usize::from(c.h);
            let mut n = 0;
            while n < AP_BATCH {
                let Some(a) = w.ap(from + n) else { break };
                let r = &mut c.data[n * AP_REC..(n + 1) * AP_REC];
                r[..33].copy_from_slice(&a.ssid);
                r[33] = a.ssid_len;
                r[34] = a.rssi as u8;
                r[35] = a.sec;
                r[36] = a.chan;
                n += 1;
            }
            c.len = n as u16;
            0
        }),
        Op::WifiScan => w.map_or(-1, |w| if w.scan() { 0 } else { -2 }),
        Op::WifiConnect => w.map_or(-1, |w| {
            // 자료 창: [SSID 길이][SSID][암호]
            let sl = usize::from(c.data[0]).min(32);
            let (ssid, pass) = (&c.data[1..1 + sl], &c.data[1 + sl..l.max(1 + sl)]);
            if w.connect(ssid, pass) { 0 } else { -2 }
        }),
        Op::WifiDisconnect => w.map_or(-1, |w| {
            w.disconnect();
            0
        }),
        _ => -1,
    };
}

/// IO 코어 쪽 랜카드 손잡이: `Net` 이 부르는 `net::Nic` 를 IO 코어가 가진 컨트롤러·USB 랜으로 이어 준다.
/// 포인터는 IO 코어가 **한 걸음 동안만** 맞춰 두고(`set`) 끝나면 비운다(`clear`) — 같은 코어의 그 걸음 안에서만 쓰이므로 다른 `&mut` 와 겹치지 않는다(`VolLend` 와 같은 방식).
pub(crate) struct IoNic {
    x: *mut Xhci,
    nic: *mut UsbNic,
    /// PCI 랜카드(USB 랜 대신) — 컨트롤러 없이 레지스터·메모리만 만진다
    pci: *mut PciNic,
    /// 무선랜(QCA9377) — 켜졌으면 USB·PCI 랜 대신
    wifi: *mut WifiRt,
    mac: [u8; 6],
    /// 유선랜 블록 지킴이 (블록으로 켠 PCI 랜카드의 `tx`·`rx`·`link` 한 번 시간을 TSC 로 재어 알린다 — 느리면 블록만 멈추고 IO 코어는 안 막힌다)
    watch: drvmgr::lan::Watch,
    slack_set: bool,
    /// 지킴이가 블록을 멈췄다 (이 부팅 동안 링크 없음으로 보인다)
    stopped: bool,
    /// 사용자가 끈 쪽: 보내지 않고, 받은 것은 버리고, 링크 없음으로 보인다 (마스터님 2026-12-08 "off 면 아무 동작도 하면 안 됨")
    off: bool,
}

impl IoNic {
    pub(crate) const fn new(mac: [u8; 6]) -> Self {
        Self { x: core::ptr::null_mut(), nic: core::ptr::null_mut(), pci: core::ptr::null_mut(), wifi: core::ptr::null_mut(), mac, watch: drvmgr::lan::Watch::new(), slack_set: false, stopped: false, off: true }
    }
    /// 끄고 켠다. 바뀌었으면 `true`
    pub(crate) fn set_off(&mut self, off: bool) -> bool {
        core::mem::replace(&mut self.off, off) != off
    }
    pub(crate) fn set(&mut self, x: &mut Xhci, nic: &mut UsbNic) {
        self.x = x;
        self.nic = nic;
    }
    pub(crate) fn set_pci(&mut self, nic: &mut PciNic) {
        self.pci = nic;
    }
    pub(crate) fn set_wifi(&mut self, w: &mut WifiRt) {
        self.wifi = w;
    }
    pub(crate) fn clear(&mut self) {
        self.x = core::ptr::null_mut();
        self.nic = core::ptr::null_mut();
        self.pci = core::ptr::null_mut();
        self.wifi = core::ptr::null_mut();
    }
}

impl net::Nic for IoNic {
    fn mac(&self) -> [u8; 6] {
        self.mac
    }
    fn link(&mut self) -> bool {
        if self.off {
            return false;
        }
        if !self.wifi.is_null() {
            // SAFETY: `set_wifi` 가 이번 걸음에 방금 만든 `&mut` 에서 얻은 포인터이고 걸음이 끝나면 `clear` 된다(널이 아니면 살아 있음).
            return unsafe { net::Nic::link(&mut *self.wifi) };
        }
        if !self.pci.is_null() {
            return self.pci_call(drvmgr::lan::Call::Link, false, |p| p.link());
        }
        if self.x.is_null() || self.nic.is_null() {
            return false;
        }
        // SAFETY: `set` 이 이번 걸음에 방금 만든 `&mut` 에서 얻은 포인터이고 걸음이 끝나면 `clear` 된다(널이 아니면 살아 있음).
        unsafe { (*self.nic).link(&mut *self.x) }
    }
    fn tx(&mut self, frame: &[u8]) -> bool {
        if self.off {
            return false;
        }
        if !self.wifi.is_null() {
            // SAFETY: 위와 같다.
            return unsafe { net::Nic::tx(&mut *self.wifi, frame) };
        }
        if !self.pci.is_null() {
            return self.pci_call(drvmgr::lan::Call::Tx, false, |p| p.send(frame));
        }
        if self.x.is_null() || self.nic.is_null() {
            return false;
        }
        // SAFETY: 위와 같다.
        unsafe { (*self.nic).send(&mut *self.x, frame) }
    }
    fn rx(&mut self, buf: &mut [u8]) -> usize {
        let n = self.recv(buf);
        if self.off { 0 } else { n } // 꺼진 쪽도 랜카드의 받기 칸은 비운다
    }
}

impl IoNic {
    /// PCI 랜카드를 한 번 부른다. 블록으로 켠 카드면 걸린 시간을 재어 지킴이에 알리고, 너무 느리면 블록을 멈춘다 (그 뒤는 링크 없음).
    fn pci_call<R>(&mut self, call: drvmgr::lan::Call, stopped: R, f: impl FnOnce(&mut PciNic) -> R) -> R {
        // SAFETY: `set_pci` 가 이번 걸음에 방금 만든 `&mut` 에서 얻은 포인터이고 걸음이 끝나면 `clear` 된다(널이 아닐 때만 부른다).
        let p = unsafe { &mut *self.pci };
        if !p.is_block() {
            return f(p);
        }
        if self.stopped {
            return stopped;
        }
        if !self.slack_set {
            self.slack_set = true;
            self.watch.slack_us = nic_pci::uefi::blk_read_us().saturating_mul(20);
        }
        let t0 = hal::time::tsc();
        let r = f(p);
        let t1 = hal::time::tsc();
        let tpu = crate::lanblk::tpu();
        let us = (t1.wrapping_sub(t0) / tpu).min(u64::from(u32::MAX)) as u32;
        if self.watch.note((t1 / (tpu * 1000)) as u32, call, us) {
            crate::lanblk::log(format_args!("DRVM.lan slow call={call:?} took={us}us worst={}us slack={}us", self.watch.worst_us, self.watch.slack_us));
            self.stopped = true;
            p.stop();
            crate::lanblk::note_tripped();
        }
        r
    }
}

impl IoNic {
    fn recv(&mut self, buf: &mut [u8]) -> usize {
        if !self.wifi.is_null() {
            // SAFETY: 위와 같다.
            return unsafe { net::Nic::rx(&mut *self.wifi, buf) };
        }
        if !self.pci.is_null() {
            return self.pci_call(drvmgr::lan::Call::Rx, 0, |p| p.recv(buf));
        }
        if self.x.is_null() || self.nic.is_null() {
            return 0;
        }
        // SAFETY: 위와 같다.
        unsafe { (*self.nic).recv(&mut *self.x, buf) }
    }
}

/// `Net` 이 쓰는 큰 메모리(UEFI 에서 0 으로 채운 페이지에 놓는다 — `NetBufs` 는 0 이 유효).
pub(crate) struct NetMem {
    pub(crate) bufs: NetBufs,
    pub(crate) aux: NetAux<'static>,
    pub(crate) ionic: IoNic,
}

/// 메인 코어(MSX)가 쓰는 `NetHost` — 요청을 IO 코어에 넘기고 답을 기다린다.
pub struct NetProxy {
    ticks_per_ms: u64,
    /// 부팅 중 롬 기다리기 (9.0.23 `net_bootwait` — 무선 카트리지면 안내 화면·F2·롬 화면 줄)
    bw: msx_core::netboot::BootWait,
    /// 이 손잡이의 요청이 가는 쪽 (`SIDE_*`)
    side: u8,
    wired: Option<WiredCard>,
    wifi: Option<(&'static str, [u8; 6])>,
}

/// 켜진 유선 랜카드
#[derive(Clone, Copy)]
pub(crate) struct WiredCard {
    pub(crate) chip: &'static str,
    pub(crate) mac: [u8; 6],
    /// PCI 카드(아니면 USB 랜)
    pub(crate) pci: bool,
}

impl NetProxy {
    pub(crate) fn new(ticks_per_us: u64, boot_wait_ms: u32, wired: Option<WiredCard>, wifi: Option<(&'static str, [u8; 6])>) -> Self {
        BOOT_WAIT_MS.store(boot_wait_ms, Ordering::Relaxed);
        Self { ticks_per_ms: ticks_per_us.max(1) * 1000, bw: msx_core::netboot::BootWait::new(), side: SIDE_ROUTE, wired, wifi }
    }

    /// 지금 합친 카트리지가 무선 안내 화면을 그려야 하나 — 칩 있음(시작 때 정해짐)과 스위치(원자 변수)만 읽어 **물음마다** 계산한다.
    /// 기다림·잠금 없음 (`msx_core::netboot::net_boot_mode`, 설계 3-2)
    fn wifi_guide(&self) -> bool {
        let (wired_on, wifi_on) = switches();
        msx_core::netboot::mode_guides(msx_core::netboot::net_boot_mode(self.wired.is_some(), self.wifi.is_some(), wired_on, wifi_on))
    }

    /// 사용자 스위치를 IO 코어에 알린다 (기다리지 않음) — 인터넷은 켜진 쪽 가운데 유선 먼저
    pub fn set_switches(wired_on: bool, wifi_on: bool) {
        let old = SWITCHES.swap(u8::from(wired_on) | u8::from(wifi_on) << 1, Ordering::Relaxed);
        if old & 2 != 0 && !wifi_on {
            WIFI_OFFS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 지금까지 무선 스위치를 끈 횟수
    pub fn wifi_offs() -> u32 {
        WIFI_OFFS.load(Ordering::Relaxed)
    }

    /// 붙을 공유기가 정해져 있는지 (설정의 `NetSSID`, 무선 창에서 접속하면 `true`) — 부팅 중 롬 기다리기가 본다
    pub fn set_ssid_known(on: bool) {
        SSID_SET.store(on, Ordering::Relaxed);
    }

    /// 롬이 부팅 중 F2 로 무선 네트워크 설정 창을 부탁했나 (셸이 창을 연 뒤 닫으면 [`NetProxy::boot_setup_closed`])
    pub fn boot_setup_pending() -> bool {
        BOOT_SETUP.load(Ordering::Relaxed)
    }

    /// F2 로 연 설정 창을 닫았다 — 롬 기다리기가 이제부터 주소를 기다린다
    pub fn boot_setup_closed() {
        BOOT_SETUP.store(false, Ordering::Relaxed);
    }

    /// 부팅 때 주소를 기다리는 시간을 바꾼다 (F2 설정 화면 — 기계가 첫 손잡이를 빌려 가 있어도 바로 반영)
    pub fn set_boot_wait(ms: u32) {
        BOOT_WAIT_MS.store(ms, Ordering::Relaxed);
    }

    /// 같은 요청 칸을 쓰는 두 번째 손잡이 — 기계가 첫 손잡이를 빌려 가 있는 동안 셸(네트워크 창·NTP)이 쓴다.
    /// 둘 다 메인 코어에서만, 한 번에 한 요청씩 부르므로(동기 요청·답) 칸이 겹치지 않는다. 부팅 기다리기(`boot_wait`)는 하지 않는다.
    pub fn sibling(&self) -> NetProxy {
        self.to_side(self.side)
    }

    fn to_side(&self, side: u8) -> NetProxy {
        Self { ticks_per_ms: self.ticks_per_ms, bw: msx_core::netboot::BootWait::new(), side, wired: self.wired, wifi: self.wifi }
    }

    /// 유선만 보는 손잡이 (유선 네트워크 창). 유선 랜카드가 없으면 `None`
    pub fn wired_side(&self) -> Option<NetProxy> {
        self.wired.map(|_| self.to_side(SIDE_WIRED))
    }

    /// 무선만 보는 손잡이 (무선 네트워크 창·자동 접속). 무선랜이 없으면 `None`
    pub fn wifi_side(&self) -> Option<NetProxy> {
        self.wifi.map(|_| self.to_side(SIDE_WIFI))
    }

    /// DHCP 로 받아 쓰는 것과 임대 초 (`wifi` = 무선 쪽). 요청 칸을 쓰지 않고 바로 읽는다
    pub fn lease(wifi: bool) -> Option<(net::Manual, u32)> {
        let v: [u32; 5] = core::array::from_fn(|i| LEASE[usize::from(wifi)][i].load(Ordering::Acquire));
        let a = |i: usize| v[i].to_be_bytes();
        (v[0] != 0).then(|| (net::Manual { ip: a(0), mask: a(1), gw: a(2), dns: a(3) }, v[4]))
    }

    /// 유선 랜카드가 켜졌나
    pub fn has_wired(&self) -> bool {
        self.wired.is_some()
    }

    /// 이 손잡이가 가리키는 쪽이 무선인가
    fn on_wifi(&self) -> bool {
        match self.side {
            SIDE_WIRED => false,
            SIDE_WIFI => true,
            _ => ROUTE_WIFI.load(Ordering::Relaxed),
        }
    }

    /// 랜카드 칩 이름 ("Realtek RTL8152/8153"·"ASIX AX88179"·"USB CDC-ECM"·PCI 카드는 "Realtek RTL8111/8168/8411" 등)
    pub fn chip(&self) -> &'static str {
        if self.on_wifi() { self.wifi.map_or("", |w| w.0) } else { self.wired.map_or("", |w| w.chip) }
    }

    /// 유선 랜카드가 PCI 카드인가(아니면 USB 랜)
    pub fn is_pci(&self) -> bool {
        self.wired.is_some_and(|w| w.pci)
    }

    pub fn mac(&self) -> [u8; 6] {
        if self.on_wifi() { self.wifi.map_or([0; 6], |w| w.1) } else { self.wired.map_or([0; 6], |w| w.mac) }
    }

    /// 상태 한 벌 (IO 코어가 답하지 않거나 그쪽 랜카드가 없으면 `None`)
    pub fn status(&mut self) -> Option<NetStatus> {
        self.call(Op::Status, |_| {}, |c| (c.rc, c.status)).ok().filter(|r| r.0 == 0).map(|r| r.1)
    }

    /// 주소 설정을 바꾼다 (`Some` = 수동, `None` = DHCP — 9.0.23 `uefi_net_config`). 바로 쓰인다. 보냈으면 `true`
    pub fn set_config(&mut self, m: Option<net::Manual>) -> bool {
        self.call(
            Op::SetConfig,
            |c| {
                c.flag = m.is_some();
                if let Some(m) = m {
                    c.manual = m;
                }
            },
            |_| (),
        )
        .is_ok()
    }

    /// 다시 연결 (주소를 버리고 DHCP 처음부터, 수동이면 같은 주소를 다시). 보냈으면 `true`
    pub fn renew(&mut self) -> bool {
        self.call(Op::Renew, |_| {}, |_| ()).is_ok()
    }

    // ---------------------------------------------------------------- 무선 제어 (무선이 안 켜져 있으면 모두 실패/`None`)

    /// IO 코어가 적어 둔 무선 상태 (**기다리지 않음**, 최대 [`SNAP_MS`] 늦음). 무선이 없거나 아직 안 적혔으면 `None`
    pub fn wifi_status_now(&self) -> Option<WifiStatus> {
        self.wifi.and(snap()).map(|s| s.st)
    }

    /// IO 코어가 적어 둔 무선 쪽 망 상태 (**기다리지 않음**). 무선 손잡이가 아니거나 아직 없으면 `None`
    pub fn wifi_net_now(&self) -> Option<NetStatus> {
        if self.side != SIDE_WIFI {
            return None;
        }
        self.wifi.and(snap()).and_then(|s| s.net)
    }

    /// IO 코어가 적어 둔 공유기 목록 앞에서부터 `out` 칸까지 (**기다리지 않음**). 받은 수
    pub fn wifi_aps_now(&self, out: &mut [WifiAp]) -> usize {
        let Some(s) = self.wifi.and(snap()) else { return 0 };
        let n = usize::from(s.n).min(out.len());
        out[..n].copy_from_slice(&s.aps[..n]);
        n
    }

    /// 무선 상태 한 벌
    pub fn wifi_status(&mut self) -> Option<WifiStatus> {
        self.call(Op::WifiStatus, |_| {}, |c| (c.rc, c.wstat)).ok().filter(|r| r.0 == 0).map(|r| r.1)
    }

    /// 마지막으로 알려진 접속 상태 `(켜짐, 단계, 실패 코드, 찾는 중)` — IO 코어에 묻지 않고 **기다리지 않는다**.
    /// 아직 한 번도 알려지지 않았으면 `None`
    pub fn wifi_peek(&self) -> Option<(bool, u8, i16, bool)> {
        let v = WIFI_NOW.load(Ordering::Relaxed);
        (v & WIFI_KNOWN != 0).then_some((v & WIFI_READY != 0, (v >> 16) as u8, v as u16 as i16, v & WIFI_SCAN != 0))
    }

    /// 찾은 공유기 `i` 번째
    pub fn wifi_ap(&mut self, i: u8) -> Option<WifiAp> {
        self.call(Op::WifiAp, |c| c.h = i, |c| (c.rc, c.wap)).ok().filter(|r| r.0 == 0).map(|r| r.1)
    }

    /// 찾은 공유기를 `from` 번째부터 `out` 칸만큼 한 번에 (요청 한 번 — 하나씩 물으면 공유기 수만큼 IO 코어를 기다려 MSX 가 멈춤, 2026-12-18 2번 PC 2 초마다 20~30 ms). 받은 수
    pub fn wifi_aps(&mut self, from: u8, out: &mut [WifiAp]) -> usize {
        let want = out.len().min(AP_BATCH);
        self.call(
            Op::WifiAps,
            |c| c.h = from,
            |c| {
                if c.rc != 0 {
                    return 0;
                }
                let n = usize::from(c.len).min(want);
                for (i, a) in out[..n].iter_mut().enumerate() {
                    let r = &c.data[i * AP_REC..(i + 1) * AP_REC];
                    a.ssid.copy_from_slice(&r[..33]);
                    a.ssid_len = r[33];
                    a.rssi = r[34] as i8;
                    a.sec = r[35];
                    a.chan = r[36];
                }
                n
            },
        )
        .unwrap_or(0)
    }

    /// 주변 공유기 찾기를 시작한다
    pub fn wifi_scan(&mut self) -> bool {
        self.call(Op::WifiScan, |_| {}, |c| c.rc).is_ok_and(|r| r == 0)
    }

    /// 공유기에 접속한다(WPA2-PSK, 암호 8~63 자). 요청을 받았으면 `true` — 진행은 `wifi_status` 로 본다
    pub fn wifi_connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        if ssid.is_empty() || ssid.len() > 32 || 1 + ssid.len() + pass.len() > DATA {
            return false;
        }
        self.call(
            Op::WifiConnect,
            |c| {
                c.data[0] = ssid.len() as u8;
                c.data[1..1 + ssid.len()].copy_from_slice(ssid);
                c.data[1 + ssid.len()..1 + ssid.len() + pass.len()].copy_from_slice(pass);
                c.len = (1 + ssid.len() + pass.len()) as u16;
            },
            |c| c.rc,
        )
        .is_ok_and(|r| r == 0)
    }

    /// 무선 접속을 끊는다(칩은 켜 둠)
    pub fn wifi_disconnect(&mut self) -> bool {
        self.call(Op::WifiDisconnect, |_| {}, |c| c.rc).is_ok_and(|r| r == 0)
    }

    /// 무선랜이 켜졌나 (유선과 함께 돌 수 있음)
    pub fn is_wifi(&self) -> bool {
        self.wifi.is_some()
    }

    /// 시간 초과로 버린 늦은 `TcpSend`/`TcpRecv` 답이 있었으면 그 소켓을 끊는다 (한 번만)
    fn close_stale_socket(&mut self) {
        let v = STALE_SOCK.swap(0, Ordering::Relaxed);
        if v & STALE_ON != 0 {
            let h = v as u8;
            // 포기한 요청을 낸 손잡이(면)로 끊는다 — 다음에 부른 손잡이가 유선·무선 짝이면 다른 `Net` 의 같은 번호 소켓을 끊게 된다
            let side = ((v >> STALE_SIDE_SHIFT) & 3) as u8;
            let saved = self.side;
            self.side = side;
            let _ = self.call(
                Op::TcpClose,
                |c| {
                    c.h = h;
                    c.flag = true;
                },
                |c| c.rc,
            );
            self.side = saved;
        }
    }

    /// 요청 하나: `fill` 로 입력을 채우고 보내 답을 기다린 뒤 `take` 로 결과를 읽는다. 답이 없으면 `Err(E_HOST)`.
    fn call<R>(&mut self, op: Op, fill: impl FnOnce(&mut Call), take: impl FnOnce(&Call) -> R) -> Result<R, i32> {
        // 앞 요청이 시간 초과로 끝났는데 IO 코어가 그 뒤 답(`DONE`)을 냈으면 늦은 답이다 — 코어는 `DONE` 을 낸 뒤 칸을 더 만지지 않으므로(`serve` 의 마지막 저장)
        // 칸은 다시 메인 것이다: 버리고 `FREE` 로 돌려 영구 `E_HOST` 에서 빠져나온다. 아직 `REQ`(코어가 처리 중이거나 멎음)면 그대로 실패
        match RpcEntry::of(RPC.state.load(Ordering::Acquire)) {
            RpcEntry::Go => {}
            RpcEntry::DropLate => {
                RPC.state.store(FREE, Ordering::Release);
                // 늦은 답이 TcpSend/TcpRecv 의 것이면 IO 코어는 이미 바이트를 보냈거나 받아서 버렸다 — 모르는 채 이어가면 TCP 바이트가
                // 빠지거나 두 번 나간다. 그 소켓은 되돌릴 수 없으니 끊어(abort) 이어 쓰지 못하게 한다 (조용한 데이터 어긋남보다 낫다)
                self.close_stale_socket();
                // 끊는 요청도 시간 초과면 칸은 아직 코어 것(`REQ`)이다 — 덮어쓰지 말고 실패로 돌려준다
                if RPC.state.load(Ordering::Acquire) != FREE {
                    return Err(i32::from(E_HOST));
                }
            }
            RpcEntry::Busy => return Err(i32::from(E_HOST)),
        }
        // SAFETY: FREE 인 동안 칸은 메인(여기) 것이다.
        let c = unsafe { &mut *RPC.call.get() };
        *c = Call::new();
        c.op = op;
        c.side = self.side;
        fill(c);
        let sock = c.h; // 코어에 넘기기 전에 적어 둔다 (넘긴 뒤엔 칸이 코어 것)
        RPC.state.store(REQ, Ordering::Release);
        let end = hal::time::tsc() + CALL_TIMEOUT_MS * self.ticks_per_ms;
        while RPC.state.load(Ordering::Acquire) != DONE {
            if hal::time::tsc() > end {
                if matches!(op, Op::TcpSend | Op::TcpRecv) {
                    STALE_SOCK.store(STALE_ON | (u16::from(self.side) << STALE_SIDE_SHIFT) | u16::from(sock), Ordering::Relaxed);
                }
                return Err(i32::from(E_HOST));
            }
            core::hint::spin_loop();
        }
        // SAFETY: DONE 이 되었으니 칸은 다시 메인 것이다.
        let c = unsafe { &*RPC.call.get() };
        let r = take(c);
        RPC.state.store(FREE, Ordering::Release);
        Ok(r)
    }
}

fn put(c: &mut Call, data: &[u8]) {
    let n = data.len().min(DATA);
    c.data[..n].copy_from_slice(&data[..n]);
    c.len = n as u16;
}

impl NetHost for NetProxy {
    fn net_state(&mut self) -> i32 {
        i32::from(match self.side {
            SIDE_WIRED => SIDE_STATE[0].load(Ordering::Relaxed),
            SIDE_WIFI => SIDE_STATE[1].load(Ordering::Relaxed),
            _ => NET_STATE.load(Ordering::Relaxed),
        })
    }

    fn get_ipinfo(&mut self, out: &mut [u8; 20]) -> i32 {
        self.call(Op::GetIpinfo, |_| {}, |c| (c.rc, c.ipinfo)).map_or_else(
            |e| e,
            |(rc, v)| {
                if rc == 0 {
                    *out = v;
                }
                rc
            },
        )
    }

    fn dns_start(&mut self, name: &[u8]) -> i32 {
        self.call(Op::DnsStart, |c| put(c, name), |c| c.rc).unwrap_or_else(|e| e)
    }

    fn dns_result(&mut self, status: &mut u8, ip: &mut [u8; 4], err: &mut u8) -> i32 {
        match self.call(Op::DnsResult, |_| {}, |c| (c.rc, c.dns_status, c.out_ip, c.dns_err)) {
            Ok((rc, s, i, e)) => {
                if rc == 0 {
                    (*status, *ip, *err) = (s, i, e);
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn dns_cancel(&mut self) -> i32 {
        self.call(Op::DnsCancel, |_| {}, |c| c.rc).unwrap_or_else(|e| e)
    }

    fn tcp_open(&mut self, lport: u16, rip: &[u8; 4], rport: u16, flags: u8, handle: &mut u8) -> i32 {
        let r = self.call(
            Op::TcpOpen,
            |c| {
                c.lport = lport;
                c.ip = *rip;
                c.rport = rport;
                c.flags = flags;
            },
            |c| (c.rc, c.handle),
        );
        match r {
            Ok((rc, h)) => {
                if rc == 0 {
                    *handle = h;
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn tcp_close(&mut self, handle: u8, abort: bool) -> i32 {
        self.call(
            Op::TcpClose,
            |c| {
                c.h = handle;
                c.flag = abort;
            },
            |c| c.rc,
        )
        .unwrap_or_else(|e| e)
    }

    fn tcp_state(&mut self, handle: u8, state: &mut u8, rx_avail: &mut u16, tx_free: &mut u16, reason: &mut u8) -> i32 {
        match self.call(Op::TcpState, |c| c.h = handle, |c| (c.rc, c.state, c.rx_avail, c.tx_free, c.reason)) {
            Ok((rc, s, a, f, r)) => {
                if rc == 0 {
                    (*state, *rx_avail, *tx_free, *reason) = (s, a, f, r);
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn tcp_send(&mut self, handle: u8, data: &[u8], push: bool, accepted: &mut i32) -> i32 {
        *accepted = 0;
        let r = self.call(
            Op::TcpSend,
            |c| {
                c.h = handle;
                c.flag = push;
                put(c, data);
            },
            |c| (c.rc, c.got),
        );
        match r {
            Ok((rc, g)) => {
                *accepted = g;
                rc
            }
            Err(e) => e,
        }
    }

    fn tcp_recv(&mut self, handle: u8, dst: &mut [u8], got: &mut i32) -> i32 {
        *got = 0;
        let max = dst.len().min(DATA);
        let r = self.call(
            Op::TcpRecv,
            |c| {
                c.h = handle;
                c.len = max as u16;
            },
            |c| {
                let n = (c.got.max(0) as usize).min(max);
                dst[..n].copy_from_slice(&c.data[..n]);
                (c.rc, c.got)
            },
        );
        match r {
            Ok((rc, g)) => {
                *got = g;
                rc
            }
            Err(e) => e,
        }
    }

    fn tcp_flush(&mut self, handle: u8) -> i32 {
        self.call(Op::TcpFlush, |c| c.h = handle, |c| c.rc).unwrap_or_else(|e| e)
    }

    fn tcp_info(&mut self, handle: u8, out: &mut [u8; 8]) -> i32 {
        match self.call(Op::TcpInfo, |c| c.h = handle, |c| (c.rc, c.info8)) {
            Ok((rc, v)) => {
                if rc == 0 {
                    *out = v;
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn udp_open(&mut self, lport: u16, handle: &mut u8) -> i32 {
        match self.call(Op::UdpOpen, |c| c.lport = lport, |c| (c.rc, c.handle)) {
            Ok((rc, h)) => {
                if rc == 0 {
                    *handle = h;
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn udp_close(&mut self, handle: u8) -> i32 {
        self.call(Op::UdpClose, |c| c.h = handle, |c| c.rc).unwrap_or_else(|e| e)
    }

    fn udp_state(&mut self, handle: u8, count: &mut u8, oldest: &mut u16, lport: &mut u16) -> i32 {
        match self.call(Op::UdpState, |c| c.h = handle, |c| (c.rc, c.count, c.oldest, c.rx_avail)) {
            Ok((rc, n, o, l)) => {
                if rc == 0 {
                    (*count, *oldest, *lport) = (n, o, l);
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn udp_send(&mut self, handle: u8, rip: &[u8; 4], rport: u16, data: &[u8]) -> i32 {
        self.call(
            Op::UdpSend,
            |c| {
                c.h = handle;
                c.ip = *rip;
                c.rport = rport;
                put(c, data);
            },
            |c| c.rc,
        )
        .unwrap_or_else(|e| e)
    }

    fn udp_recv(&mut self, handle: u8, dst: &mut [u8], srcip: &mut [u8; 4], srcport: &mut u16, got: &mut i32) -> i32 {
        let max = dst.len().min(DATA);
        let r = self.call(
            Op::UdpRecv,
            |c| {
                c.h = handle;
                c.len = max as u16;
            },
            |c| {
                let n = (c.got.max(0) as usize).min(max);
                dst[..n].copy_from_slice(&c.data[..n]);
                (c.rc, c.got, c.out_ip, c.out_port)
            },
        );
        match r {
            Ok((rc, g, ip, port)) => {
                if rc == 0 {
                    (*got, *srcip, *srcport) = (g, ip, port);
                }
                rc
            }
            Err(e) => e,
        }
    }

    fn echo_send(&mut self, rip: &[u8; 4], ttl: u8, id: u16, seq: u16, len: u16) -> i32 {
        self.call(
            Op::EchoSend,
            |c| {
                c.ip = *rip;
                c.ttl = ttl;
                c.id = id;
                c.seq = seq;
                c.len = len;
            },
            |c| c.rc,
        )
        .unwrap_or_else(|e| e)
    }

    fn echo_recv(&mut self, out: &mut [u8; 11]) -> i32 {
        match self.call(Op::EchoRecv, |_| {}, |c| (c.rc, c.echo)) {
            Ok((rc, v)) => {
                if rc == 0 {
                    *out = v;
                }
                rc
            }
            Err(e) => e,
        }
    }

    /// 부팅 중 롬(INIT)의 "계속 기다릴까?" (9.0.23 `net_bootwait`: 무선 카트리지만, 주소를 받거나 시간(`NetBootWait`)이 다 될 때까지, 안내 화면·F2 3 초·롬 화면 줄).
    /// 이 대리자가 있다는 것은 그 카트리지 쪽(유선 또는 무선) 네트워크가 켜져 있다는 뜻이다 (꺼져 있으면 셸이 호스트를 달지 않음)
    fn boot_wait(&mut self, start: bool) -> i32 {
        let online = NET_STATE.load(Ordering::Relaxed) == NET_UP as u8;
        let wifi_cart = self.wifi_guide();
        let has_wifi = crate::wifisvc::is_active();
        let i = msx_core::netboot::BwIn {
            now: hal::time::tsc() / self.ticks_per_ms,
            wifi_cart,
            wired_on: !wifi_cart,
            wifi_on: wifi_cart,
            wait_ms: u64::from(BOOT_WAIT_MS.load(Ordering::Relaxed)),
            online,
            has_wifi,
            // 칩이 아직 준비 중이면 "모름"(−1) — 롬 기다리기가 최대 8 초(`BW_DECIDE_MS`) 기다린 뒤에 "안 됨"으로 끝냄 (설계 결정 6, 기다리는 쪽은 롬이라 MSX 는 멈추지 않음)
            wifi_unusable: msx_core::netboot::wifi_unusable_of(wifi_cart, has_wifi),
            ssid_set: SSID_SET.load(Ordering::Relaxed),
            setup_open: BOOT_SETUP.load(Ordering::Relaxed),
        };
        self.bw.ask(start, &i)
    }

    /// 롬 화면에 찍을 줄 (9.0.23 `net_boottext`)
    fn boot_text(&mut self, buf: &mut [u8]) -> i32 {
        self.bw.text(buf)
    }

    /// 부팅 중 F2 (9.0.23 `net_bootsetup`): 무선 카트리지면 셸에 무선 네트워크 설정 창을 부탁한다
    fn boot_setup(&mut self) {
        if self.bw.setup(self.wifi_guide()) {
            BOOT_SETUP.store(true, Ordering::Relaxed);
        }
    }
}

// made in Kim.T.W. 수정일 : 2026-12-30
//! 네트워크 접착 — smoltcp(IP 스택) 위에서 MSX 네트워크 카트리지의 호스트 쪽(`msx_core::netcard::NetHost`)을 구현한다.
//!
//! 9.0.23 의 `kernel/net/nethost_lwip.c`(lwIP → `NetHost`)에 해당한다: 같은 `NC_*` 코드, TCP 핸들 4 + UDP 핸들 4, 닫힌 연결의 남은 자료는 MSX 가 읽을 때까지 보관,
//! UDP 소켓마다 받은 데이터그램 4칸(가득 차면 새로 온 것을 버림), ICMP 에코(PING) 응답 4칸. 랜카드는 [`Nic`] 특성(9.0.23 `nic.h` 의 mac·link·tx·rx)으로 받는다.
//! `no_std`·할당 없음·`unsafe` 없음 — 큰 버퍼는 호출하는 쪽이 [`NetBufs`]·[`NetAux`] 로 준다(UEFI 에서는 따로 잡은 메모리).
//!
//! 사용: `Net::new(..)` 로 만들고, 매 프레임 `poll(ms)` 를 부르고, MSX 쪽에는 `&mut Net` 을 `&mut dyn NetHost` 로 넘긴다.
//! 알릴 일(자료 도착·연결 상태 바뀜)이 생기면 [`Net::take_event`] 가 `true` 를 한 번 돌려준다(9.0.23 `nethost_poll`) → `msx::net_event`.
//!
//! 9.0.23(lwIP)과 다른 점(스택이 달라서): ① 연결이 깨진 이유는 smoltcp 가 알려 주지 않아 "30 초 동안 아무 일도 없었으면 시간 초과, 아니면 거부" 로 정한다
//! (ICMP 도달 불가는 `UNREACH` 로 못 나눔) ② PING 응답의 TTL 은 알 수 없어 64 로 돌려준다 ③ PING 의 식별자는 스택 안에서 하나로 합치고(응답 때 되돌림) 순번을 열쇠로 쓴다.
#![no_std]
#![forbid(unsafe_code)]

use core::array::from_fn;

use msx_core::netcard::{
    DNS_FAIL, DNS_IDLE, DNS_OK, DNS_PENDING, DNSERR_NOREPLY, DNSERR_NETLOST, DNSERR_NXDOMAIN, DNSERR_UNKNOWN, E_BADARG, E_HOST, E_INUSE, E_NODATA, E_NOHANDLE, E_NETDOWN,
    E_NOSLOT, NET_DOWN, NET_SETUP, NET_UP, NetHost, OPEN_PASSIVE, REASON_NETLOST, REASON_NONE, REASON_REFUSED, REASON_TIMEOUT, TCP_CLOSE_WAIT, TCP_CLOSED, TCP_ESTABLISHED,
    TCP_SYN_SENT,
};
use smoltcp::iface::{Config, Interface, PollResult, SocketHandle, SocketSet, SocketStorage};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, icmp, tcp, udp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{DnsQueryType, EthernetAddress, HardwareAddress, Icmpv4Packet, IpAddress, IpCidr, Ipv4Address, Ipv4Cidr};

/// TCP 핸들 수 (9.0.23 `NETCARD_MAX_CONN`)
pub const NCONN: usize = 4;
/// UDP 핸들 수 (`NETCARD_MAX_UDP`)
pub const NUDP: usize = 4;
/// TCP 소켓 수: 핸들 4 + 닫는 중인 것(FIN 주고받기·TIME-WAIT)을 위한 여유 4
const NTCP: usize = 8;
const TCP_RX: usize = 8192;
const TCP_TX: usize = 4096;
/// UDP 소켓마다 쌓는 데이터그램 칸 수 (`UQ`)
const UQ: usize = 4;
/// UDP 자료 최대 길이 (`NETCARD_UDP_MAX`)
pub const UDP_MAX: usize = 1472;
const EQ: usize = 4;
const FRAME: usize = 1536;
const ICMP_IDENT: u16 = 0x5845;
const NSLOT: usize = NTCP + NUDP + 4;
/// 연결이 이 시간 동안 아무 일이 없으면 깨진 것을 "시간 초과" 로 본다 (ms)
const TCP_TIMEOUT_MS: u64 = 30_000;
/// 연결된 뒤: 조용하면 이만큼마다 살아 있는지 묻고, 이만큼 대답이 없으면 끊음
const TCP_KEEP_MS: u64 = 15_000;
const TCP_DEAD_MS: u64 = 120_000;
/// 닫는 중인 소켓을 놔두는 최대 시간 (ms)
const LINGER_MS: u64 = 4_000;

const CS_FREE: u8 = 0;
const CS_CONN: u8 = 1;
const CS_OPEN: u8 = 2;
const CS_DEAD: u8 = 3;

/// 랜카드 (9.0.23 `nic.h`): 프레임(이더넷 머리 포함, FCS 제외) 단위로 주고받는다. 막지 않는다.
pub trait Nic {
    fn mac(&self) -> [u8; 6];
    /// 케이블이 연결됨
    fn link(&mut self) -> bool;
    /// `true` = 보냄(또는 보내는 줄에 올림)
    fn tx(&mut self, frame: &[u8]) -> bool;
    /// 받은 프레임을 `buf` 에 넣고 길이를 돌려줌, 0 = 없음
    fn rx(&mut self, buf: &mut [u8]) -> usize;
}

/// 받은 UDP 데이터그램 한 칸 (9.0.23 `Dg`)
#[derive(Clone, Copy)]
pub struct Dg {
    len: u16,
    port: u16,
    ip: [u8; 4],
    data: [u8; UDP_MAX],
}

/// 큰 자료 버퍼 — **모두 0 으로 채우면 유효**(UEFI 에서 0 으로 채운 페이지를 그대로 쓸 수 있다). 스택 하나가 쓴다.
pub struct NetBufs {
    tcp_rx: [[u8; TCP_RX]; NTCP],
    tcp_tx: [[u8; TCP_TX]; NTCP],
    udp_rx: [[u8; UQ * 1500]; NUDP],
    udp_tx: [[u8; 1500]; NUDP],
    udp_q: [[Dg; UQ]; NUDP],
    icmp_rx: [u8; EQ * 1500],
    icmp_tx: [u8; 1500],
}

impl NetBufs {
    pub const fn zeroed() -> Self {
        NetBufs {
            tcp_rx: [[0; TCP_RX]; NTCP],
            tcp_tx: [[0; TCP_TX]; NTCP],
            udp_rx: [[0; UQ * 1500]; NUDP],
            udp_tx: [[0; 1500]; NUDP],
            udp_q: [[Dg { len: 0, port: 0, ip: [0; 4], data: [0; UDP_MAX] }; UQ]; NUDP],
            icmp_rx: [0; EQ * 1500],
            icmp_tx: [0; 1500],
        }
    }
}

/// 작은 보조 저장소(소켓 칸·패킷 표). `'a` 는 [`Net`] 의 것과 같다.
pub struct NetAux<'a> {
    udp_rx_meta: [[udp::PacketMetadata; UQ]; NUDP],
    udp_tx_meta: [[udp::PacketMetadata; 1]; NUDP],
    icmp_rx_meta: [icmp::PacketMetadata; EQ],
    icmp_tx_meta: [icmp::PacketMetadata; 1],
    dns_q: [Option<dns::DnsQuery>; 1],
    slots: [SocketStorage<'a>; NSLOT],
}

impl NetAux<'_> {
    pub fn new() -> Self {
        NetAux {
            udp_rx_meta: [[udp::PacketMetadata::EMPTY; UQ]; NUDP],
            udp_tx_meta: [[udp::PacketMetadata::EMPTY; 1]; NUDP],
            icmp_rx_meta: [icmp::PacketMetadata::EMPTY; EQ],
            icmp_tx_meta: [icmp::PacketMetadata::EMPTY; 1],
            dns_q: [None],
            slots: [SocketStorage::EMPTY; NSLOT],
        }
    }
}

impl Default for NetAux<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// 수동 주소 (9.0.23 `net_config` 의 manual = 1)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manual {
    pub ip: [u8; 4],
    pub mask: [u8; 4],
    pub gw: [u8; 4],
    pub dns: [u8; 4],
}

// ---------------------------------------------------------------- 유선·무선 가운데 어느 길로

/// 한쪽(유선 또는 무선)의 지금 모습
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideNow {
    /// 랜카드(드라이버)가 있음
    pub have: bool,
    /// 사용자 스위치가 켜짐
    pub on: bool,
    /// 연결돼 주소를 가짐
    pub up: bool,
}

/// 인터넷을 무선으로 보낼까 (마스터님 2026-12-08): 둘 다 되면 **유선**, 유선이 꺼졌거나 안 되면 무선, 무선이 꺼졌으면 유선.
pub fn use_wifi(wired: SideNow, wifi: SideNow) -> bool {
    let rank = |s: SideNow| match (s.have, s.on, s.up) {
        (false, _, _) => 0,
        (true, false, _) => 1,
        (true, true, false) => 2,
        (true, true, true) => 3,
    };
    rank(wifi) > rank(wired)
}

// ---------------------------------------------------------------- 장치 접착

// ---------------------------------------------------------------- 지난번 주소 되찾기

/// 연결될 때 지난번 주소를 바로 요청하는 횟수 — 대답이 없으면 그 뒤로는 처음부터(DISCOVER)
const RECLAIM_TRIES: u8 = 2;
/// DHCP 가 대답을 기다렸다가 다시 보내는 간격 (초)
const DHCP_RETRY_S: u64 = 3;
/// 대신 쓰는 주소로 버티는 동안 DHCP 를 다시 묻는 간격 (초)
const DHCP_RETRY_FALLBACK_S: u64 = 30;
/// 연결됐는데 이 시간 동안 DHCP 대답이 없으면 대신 쓸 주소로 (ms)
const FALLBACK_MS: u64 = 12_000;
/// 지난 주소를 쓰기 전에 게이트웨이의 ARP 대답을 기다리는 시간 (ms)
const GATEWAY_MS: u64 = 2_000;

/// 지난번에 DHCP 로 받은 것. `valid` = 임대 기한이 남음
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastLease {
    pub addr: Manual,
    pub valid: bool,
}

/// DHCP 대답이 없을 때 대신 쓰는 단계 (윈도우와 같은 순서)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fallback {
    /// 대답을 기다리는 중 (연결된 때)
    Wait(u64),
    /// 지난 주소의 게이트웨이가 있는지 확인 중 (물어본 때)
    Gateway(u64),
    /// 대신 쓰는 중, 또는 DHCP 로 받음
    Done,
}

/// 윈도우와 같은 순서(RFC 2131 INIT-REBOOT): 지난번 주소를 REQUEST 로 바로 요청 → ACK 면 그 주소, NAK 면 처음부터.
/// smoltcp 에는 이 걸음이 없어서 나가는 DISCOVER 를 REQUEST 로 바꾸고, 돌아온 ACK 는 OFFER 로 바꿔 넣는다(그러면 smoltcp 가 같은 주소를 확정해 갱신까지 맡는다).
#[derive(Default)]
struct Reclaim {
    ip: Option<[u8; 4]>,
    tries: u8,
    /// 바꿔 보낸 REQUEST 의 트랜잭션 번호
    xid: Option<[u8; 4]>,
    /// 거절당함 — 스택이 처음부터 다시 시작해야 함
    nak: bool,
    /// 마지막 ACK 의 임대 시간 (초)
    secs: u32,
    /// ARP 대답을 기다리는 게이트웨이, 대답이 왔는지
    gateway: [u8; 4],
    gateway_seen: bool,
}

/// 이더넷·IPv4·UDP 의 DHCP 프레임이면 (UDP 머리 자리, 종류 옵션 값 자리, END 옵션 자리)
fn dhcp_at(f: &[u8], from_port: u8) -> Option<(usize, usize, usize)> {
    if f.len() < 14 + 20 + 8 + 240 || f[12..14] != [0x08, 0x00] || f[23] != 17 {
        return None;
    }
    let u = 14 + usize::from(f[14] & 0x0F) * 4;
    if f.get(u..u + 2)? != [0, from_port] {
        return None;
    }
    let (mut i, mut kind) = (u + 8 + 240, None);
    loop {
        match *f.get(i)? {
            255 => return Some((u, kind?, i)),
            0 => i += 1,
            o => {
                if o == 53 {
                    kind = Some(i + 2);
                }
                i += 2 + usize::from(*f.get(i + 1)?);
            }
        }
    }
}

/// 옵션 51 (임대 시간, 초). `i` = 옵션이 시작하는 자리
fn lease_secs(f: &[u8], mut i: usize) -> Option<u32> {
    loop {
        match *f.get(i)? {
            255 => return None,
            0 => i += 1,
            51 => return f.get(i + 2..i + 6).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])),
            _ => i += 2 + usize::from(*f.get(i + 1)?),
        }
    }
}

impl Reclaim {
    /// 새로 연결됨: 지난번 주소가 있으면 그것부터
    fn arm(&mut self) {
        self.tries = RECLAIM_TRIES;
        (self.xid, self.nak) = (None, false);
    }

    /// 나가는 프레임. DISCOVER 를 지난번 주소의 REQUEST 로 바꾸고 새 길이를 돌려준다
    fn tx(&mut self, buf: &mut [u8; FRAME], len: usize) -> usize {
        let (Some(ip), true) = (self.ip, self.tries > 0) else { return len };
        let Some((u, kind, end)) = dhcp_at(&buf[..len], 68) else { return len };
        if buf.get(kind) != Some(&1) || end + 7 > FRAME {
            return len;
        }
        self.tries -= 1;
        buf[kind] = 3;
        buf[end..end + 2].copy_from_slice(&[50, 4]);
        buf[end + 2..end + 6].copy_from_slice(&ip);
        buf[end + 6] = 255;
        let n = (end + 7).max(len);
        buf[end + 7..n].fill(0);
        buf[16..18].copy_from_slice(&((n - 14) as u16).to_be_bytes());
        buf[24..26].fill(0);
        let sum = buf[14..u].chunks(2).map(|c| u32::from(u16::from_be_bytes([c[0], c[1]]))).sum::<u32>();
        let sum = (sum & 0xFFFF) + (sum >> 16);
        buf[24..26].copy_from_slice(&(!((sum + (sum >> 16)) as u16)).to_be_bytes());
        buf[u + 4..u + 6].copy_from_slice(&((n - u) as u16).to_be_bytes());
        buf[u + 6..u + 8].fill(0); // IPv4 의 UDP 검사합은 없어도 된다
        let x = u + 8 + 4;
        self.xid = Some([buf[x], buf[x + 1], buf[x + 2], buf[x + 3]]);
        n
    }

    /// 들어온 프레임. 우리 REQUEST 의 대답이면 ACK → OFFER 로 바꾸고, NAK 면 적어 둔다
    fn rx(&mut self, f: &mut [u8], mac: [u8; 6]) {
        // 게이트웨이의 ARP 대답
        if f.len() >= 42 && f[12..14] == [0x08, 0x06] && f[20..22] == [0, 2] && f[28..32] == self.gateway {
            self.gateway_seen = true;
        }
        let Some((u, kind, _)) = dhcp_at(f, 67) else { return };
        if f[u + 8 + 28..u + 8 + 34] != mac {
            return;
        }
        if f[kind] == 5
            && let Some(s) = lease_secs(f, u + 8 + 240)
        {
            self.secs = s;
        }
        let Some(xid) = self.xid else { return };
        if f[u + 8 + 4..u + 8 + 8] != xid {
            return;
        }
        match f[kind] {
            5 => {
                f[kind] = 2;
                f[u + 6..u + 8].fill(0);
            }
            6 => self.nak = true,
            _ => return,
        }
        (self.xid, self.tries) = (None, 0);
    }
}

struct NicDev<'a> {
    nic: &'a mut dyn Nic,
    rx: [u8; FRAME],
    tx: [u8; FRAME],
    rx_frames: u32,
    tx_frames: u32,
    reclaim: Reclaim,
}

struct RxTok<'b>(&'b [u8]);
struct TxTok<'b> {
    nic: &'b mut dyn Nic,
    buf: &'b mut [u8; FRAME],
    frames: &'b mut u32,
    reclaim: &'b mut Reclaim,
}

impl RxToken for RxTok<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(self.0)
    }
}

impl TxToken for TxTok<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let n = len.min(FRAME);
        let r = f(&mut self.buf[..n]);
        let n = self.reclaim.tx(self.buf, n);
        if self.nic.tx(&self.buf[..n]) {
            *self.frames += 1;
        }
        r
    }
}

impl Device for NicDev<'_> {
    type RxToken<'b>
        = RxTok<'b>
    where
        Self: 'b;
    type TxToken<'b>
        = TxTok<'b>
    where
        Self: 'b;

    fn receive(&mut self, _t: Instant) -> Option<(RxTok<'_>, TxTok<'_>)> {
        let n = self.nic.rx(&mut self.rx);
        if n == 0 || n > FRAME {
            return None;
        }
        self.rx_frames += 1;
        let mac = self.nic.mac();
        self.reclaim.rx(&mut self.rx[..n], mac);
        Some((RxTok(&self.rx[..n]), TxTok { nic: &mut *self.nic, buf: &mut self.tx, frames: &mut self.tx_frames, reclaim: &mut self.reclaim }))
    }

    fn transmit(&mut self, _t: Instant) -> Option<TxTok<'_>> {
        Some(TxTok { nic: &mut *self.nic, buf: &mut self.tx, frames: &mut self.tx_frames, reclaim: &mut self.reclaim })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = 1514;
        c.max_burst_size = Some(1);
        c
    }
}

// ---------------------------------------------------------------- 상태

#[derive(Clone, Copy)]
struct Conn {
    cs: u8,
    sock: u8,
    peer_fin: bool,
    reason: u8,
    rip: [u8; 4],
    lport: u16,
    rport: u16,
    /// 마지막으로 일이 있던 때 (열기·자료 도착·보내기)
    act: u64,
    rq: usize,
}

const CONN0: Conn = Conn { cs: CS_FREE, sock: 0, peer_fin: false, reason: 0, rip: [0; 4], lport: 0, rport: 0, act: 0, rq: 0 };

#[derive(Clone, Copy)]
struct Usock {
    used: bool,
    lport: u16,
    head: usize,
    count: usize,
}

#[derive(Clone, Copy)]
struct Echo {
    ip: [u8; 4],
    ttl: u8,
    id: u16,
    seq: u16,
    len: u16,
}

/// 우리가 보낸 PING 의 (우리 순번 → MSX 가 준 식별자·순번)
#[derive(Clone, Copy)]
struct EchoMap {
    ours: u16,
    id: u16,
    seq: u16,
    used: bool,
}

/// 네트워크 호스트(스택 + 랜카드)
pub struct Net<'a> {
    dev: NicDev<'a>,
    iface: Interface,
    sockets: SocketSet<'a>,
    h_tcp: [SocketHandle; NTCP],
    h_udp: [SocketHandle; NUDP],
    h_icmp: SocketHandle,
    h_dns: SocketHandle,
    h_dhcp: Option<SocketHandle>,
    /// 지난번에 DHCP 로 받은 것
    last: Option<LastLease>,
    fallback: Fallback,
    /// 지금 주소를 DHCP 서버에게서 받았다 (대신 쓰는 주소가 아님)
    leased: bool,
    udp_q: &'a mut [[Dg; UQ]; NUDP],
    now: u64,
    rng: u64,
    link: bool,
    has_ip: bool,
    manual: Option<Manual>,
    info: [u8; 20],
    pending_ev: bool,
    conn: [Conn; NCONN],
    linger: [u64; NTCP],
    usk: [Usock; NUDP],
    eph_t: u16,
    eph_u: u16,
    // DNS
    dns_h: Option<dns::QueryHandle>,
    dns_state: u8,
    dns_ip: [u8; 4],
    dns_err: u8,
    dns_since: u64,
    // ICMP
    eq: [Echo; EQ],
    eq_head: usize,
    eq_count: usize,
    emap: [EchoMap; 16],
    emap_next: usize,
    ours_seq: u16,
}

/// 한 대를 가리키는 주소인가 (0.0.0.0·방송·모둠 주소가 아님)
pub fn one_host(ip: [u8; 4]) -> bool {
    ip != [0; 4] && ip != [255; 4] && !(224..240).contains(&ip[0])
}

fn dhcp_socket<'a>() -> dhcpv4::Socket<'a> {
    let mut s = dhcpv4::Socket::new();
    retry_every(&mut s, DHCP_RETRY_S);
    s
}

fn retry_every(s: &mut dhcpv4::Socket<'_>, secs: u64) {
    let mut r = s.get_retry_config();
    r.discover_timeout = Duration::from_secs(secs);
    s.set_retry_config(r);
}

fn ip4(a: IpAddress) -> Option<[u8; 4]> {
    match a {
        IpAddress::Ipv4(v) => Some(v.octets()),
    }
}

impl<'a> Net<'a> {
    /// `seed` = 부팅마다 다른 수(포트·순서 번호 시작점), `now_ms` = 지금 시각(ms, 어느 때부터 세든 늘어나기만 하면 됨).
    /// 기본은 DHCP.
    pub fn new(bufs: &'a mut NetBufs, aux: &'a mut NetAux<'a>, nic: &'a mut dyn Nic, seed: u64, now_ms: u64) -> Self {
        let NetBufs { tcp_rx, tcp_tx, udp_rx, udp_tx, udp_q, icmp_rx, icmp_tx } = bufs;
        let NetAux { udp_rx_meta, udp_tx_meta, icmp_rx_meta, icmp_tx_meta, dns_q, slots } = aux;
        let mut dev = NicDev { nic, rx: [0; FRAME], tx: [0; FRAME], rx_frames: 0, tx_frames: 0, reclaim: Reclaim::default() };
        let mut cfg = Config::new(HardwareAddress::Ethernet(EthernetAddress(dev.nic.mac())));
        cfg.random_seed = seed;
        let iface = Interface::new(cfg, &mut dev, Instant::from_millis(now_ms as i64));
        let mut sockets = SocketSet::new(&mut slots[..]);

        let mut rxi = tcp_rx.iter_mut();
        let mut txi = tcp_tx.iter_mut();
        let h_tcp: [SocketHandle; NTCP] = from_fn(|_| {
            let (rx, tx) = (rxi.next().expect("tcp rx pool"), txi.next().expect("tcp tx pool"));
            sockets.add(tcp::Socket::new(tcp::SocketBuffer::new(&mut rx[..]), tcp::SocketBuffer::new(&mut tx[..])))
        });
        let (mut a, mut b, mut c, mut d) = (udp_rx_meta.iter_mut(), udp_rx.iter_mut(), udp_tx_meta.iter_mut(), udp_tx.iter_mut());
        let h_udp: [SocketHandle; NUDP] = from_fn(|_| {
            let (rm, rp, tm, tp) = (a.next().expect("udp"), b.next().expect("udp"), c.next().expect("udp"), d.next().expect("udp"));
            sockets.add(udp::Socket::new(udp::PacketBuffer::new(&mut rm[..], &mut rp[..]), udp::PacketBuffer::new(&mut tm[..], &mut tp[..])))
        });
        let mut ic = icmp::Socket::new(icmp::PacketBuffer::new(&mut icmp_rx_meta[..], &mut icmp_rx[..]), icmp::PacketBuffer::new(&mut icmp_tx_meta[..], &mut icmp_tx[..]));
        let _ = ic.bind(icmp::Endpoint::Ident(ICMP_IDENT));
        let h_icmp = sockets.add(ic);
        let h_dns = sockets.add(dns::Socket::new(&[], &mut dns_q[..]));
        let h_dhcp = Some(sockets.add(dhcp_socket()));

        Net {
            dev,
            iface,
            sockets,
            h_tcp,
            h_udp,
            h_icmp,
            h_dns,
            h_dhcp,
            last: None,
            fallback: Fallback::Done,
            leased: false,
            udp_q,
            now: now_ms,
            rng: seed | 1,
            link: false,
            has_ip: false,
            manual: None,
            info: [0; 20],
            pending_ev: false,
            conn: [CONN0; NCONN],
            linger: [0; NTCP],
            usk: [Usock { used: false, lport: 0, head: 0, count: 0 }; NUDP],
            eph_t: 0,
            eph_u: 0,
            dns_h: None,
            dns_state: DNS_IDLE,
            dns_ip: [0; 4],
            dns_err: 0,
            dns_since: 0,
            eq: [Echo { ip: [0; 4], ttl: 0, id: 0, seq: 0, len: 0 }; EQ],
            eq_head: 0,
            eq_count: 0,
            emap: [EchoMap { ours: 0, id: 0, seq: 0, used: false }; 16],
            emap_next: 0,
            ours_seq: (seed >> 20) as u16,
        }
    }

    // ------------------------------------------------------------ 바깥 쪽

    /// 알릴 일이 생겼으면 `true` (한 번만) — 9.0.23 `nethost_poll`
    pub fn take_event(&mut self) -> bool {
        core::mem::take(&mut self.pending_ev)
    }

    /// 주소 설정: `Some` = 수동, `None` = DHCP (9.0.23 `net_config`). 지금과 같으면 아무것도 안 함 — 받은 주소·연결을 그대로 둔다
    /// (설정 창을 닫을 때마다 넣으므로, 같은 값에 주소를 버리면 다시 들어갈 때마다 처음부터가 됨)
    pub fn set_config(&mut self, manual: Option<Manual>) {
        if manual != self.manual {
            self.use_config(manual);
        }
    }

    /// 주소를 버리고 `manual` 로 처음부터
    fn use_config(&mut self, manual: Option<Manual>) {
        self.manual = manual;
        self.note(true);
        self.clear_addr();
        match manual {
            Some(m) => {
                if let Some(h) = self.h_dhcp.take() {
                    let _ = self.sockets.remove(h);
                }
                let gw = if m.gw == [0; 4] { None } else { Some(Ipv4Address::from(m.gw)) };
                let prefix = u32::from_be_bytes(m.mask).count_ones() as u8;
                self.apply(Ipv4Cidr::new(Ipv4Address::from(m.ip), prefix), gw, &[Ipv4Address::from(m.dns)]);
            }
            None => {
                if self.h_dhcp.is_none() {
                    self.h_dhcp = Some(self.sockets.add(dhcp_socket()));
                }
                self.start_dhcp();
            }
        }
    }

    /// DHCP 를 처음 단계부터 (연결됨·설정을 DHCP 로): 지난번 주소를 먼저 묻고, 대답이 없으면 정해진 때에 대신 쓸 주소로
    fn start_dhcp(&mut self) {
        let Some(h) = self.h_dhcp else { return };
        let s = self.sockets.get_mut::<dhcpv4::Socket>(h);
        s.reset();
        retry_every(s, DHCP_RETRY_S);
        self.dev.reclaim.arm();
        self.fallback = if self.link { Fallback::Wait(self.now) } else { Fallback::Done };
    }

    /// 지난번에 DHCP 로 받은 것 — 연결될 때 그 주소부터 요청하고, 대답이 없는데 기한이 남았으면 그대로 쓴다
    pub fn set_last(&mut self, last: LastLease) {
        if last.addr.ip != [0; 4] {
            self.last = Some(last);
            self.dev.reclaim.ip = Some(last.addr.ip);
            self.dev.reclaim.arm();
        }
    }

    /// DHCP 서버에게서 받아 지금 쓰는 것과 임대 시간(초). 수동·대신 쓰는 주소·못 받음 = `None` — 설정에 적어 두는 값
    pub fn lease(&self) -> Option<(Manual, u32)> {
        let a = |i: usize| [self.info[i], self.info[i + 1], self.info[i + 2], self.info[i + 3]];
        (self.manual.is_none() && self.has_ip && self.leased)
            .then(|| (Manual { ip: a(0), mask: a(4), gw: a(8), dns: a(12) }, self.dev.reclaim.secs))
    }

    /// DHCP 대답이 없을 때 (윈도우와 같은 순서): 기한이 남은 지난 주소를 게이트웨이가 있으면 그대로, 아니면 169.254.x.x
    fn fall_back(&mut self) {
        if !self.link || self.has_ip || self.h_dhcp.is_none() {
            return;
        }
        let kept = self.last.filter(|l| l.valid).map(|l| l.addr);
        match (self.fallback, kept) {
            (Fallback::Wait(since), Some(a)) if self.now >= since + FALLBACK_MS && a.gw != [0; 4] => {
                self.ask_gateway(a);
                self.fallback = Fallback::Gateway(self.now);
            }
            (Fallback::Wait(since), a) if self.now >= since + FALLBACK_MS => self.use_fallback(a),
            (Fallback::Gateway(since), a) => {
                if self.dev.reclaim.gateway_seen {
                    self.use_fallback(a);
                } else if self.now >= since + GATEWAY_MS {
                    self.use_fallback(None);
                }
            }
            _ => {}
        }
    }

    /// 게이트웨이에게 ARP 로 있는지 묻는다
    fn ask_gateway(&mut self, a: Manual) {
        let mac = self.dev.nic.mac();
        let mut f = [0u8; 42];
        f[0..6].fill(0xFF);
        f[6..12].copy_from_slice(&mac);
        f[12..22].copy_from_slice(&[0x08, 0x06, 0, 1, 0x08, 0, 6, 4, 0, 1]);
        f[22..28].copy_from_slice(&mac);
        f[28..32].copy_from_slice(&a.ip);
        f[38..42].copy_from_slice(&a.gw);
        (self.dev.reclaim.gateway, self.dev.reclaim.gateway_seen) = (a.gw, false);
        if self.dev.nic.tx(&f) {
            self.dev.tx_frames += 1;
        }
    }

    /// `kept` = 지난 주소, `None` = 169.254.x.x (랜카드 주소로 정함). DHCP 는 계속 묻는다
    fn use_fallback(&mut self, kept: Option<Manual>) {
        let mac = self.dev.nic.mac();
        let a = kept.unwrap_or(Manual { ip: [169, 254, 1 + mac[4] % 254, mac[5]], mask: [255, 255, 0, 0], gw: [0; 4], dns: [0; 4] });
        let gw = (a.gw != [0; 4]).then(|| Ipv4Address::from(a.gw));
        let dns = [Ipv4Address::from(a.dns)];
        let prefix = u32::from_be_bytes(a.mask).count_ones() as u8;
        self.apply(Ipv4Cidr::new(Ipv4Address::from(a.ip), prefix), gw, &dns[..usize::from(a.dns != [0; 4])]);
        (self.fallback, self.leased) = (Fallback::Done, false);
        if let Some(h) = self.h_dhcp {
            retry_every(self.sockets.get_mut::<dhcpv4::Socket>(h), DHCP_RETRY_FALLBACK_S);
        }
    }

    /// 다시 연결 (네트워크 창의 "다시 연결"): 주소를 버리고 DHCP 를 처음부터(DISCOVER) 다시 한다. 수동 주소면 그 주소를 다시 넣는다.
    /// 열린 연결은 "망 잃음"으로 끊긴다(주소가 바뀔 수 있으므로 — 9.0.23 `net_renew` 의 뜻).
    pub fn renew(&mut self) {
        if self.manual.is_none()
            && let Some(h) = self.h_dhcp.take()
        {
            let _ = self.sockets.remove(h);
        }
        self.use_config(self.manual);
    }

    /// 열린 연결을 모두 끊는다 (주소는 그대로) — 인터넷 길이 다른 랜카드로 바뀔 때 옛 길의 연결이 남지 않게
    pub fn drop_conns(&mut self) {
        for h in 0..=NTCP as u8 {
            let _ = NetHost::tcp_close(self, h, true);
        }
        for h in 0..=NUDP as u8 {
            let _ = NetHost::udp_close(self, h);
        }
        let _ = NetHost::dns_cancel(self);
    }

    /// 사용자가 이 랜카드를 껐다: 연결을 끊고 주소(받은 것·수동 모두)를 지우고 DHCP 도 멈춘다. 설정은 남아 있어 [`Net::renew`] 로 다시 켠다
    pub fn shut(&mut self) {
        self.drop_conns();
        if let Some(h) = self.h_dhcp.take() {
            let _ = self.sockets.remove(h);
        }
        self.note(true);
        self.clear_addr();
    }

    /// 지금 주소 설정 (`None` = DHCP)
    pub fn config(&self) -> Option<Manual> {
        self.manual
    }

    /// 로컬 IP·마스크·게이트웨이·DNS 둘 (`get_ipinfo` 와 같은 모양)
    pub fn ipinfo(&self) -> [u8; 20] {
        self.info
    }

    /// 진단: (링크, 주소 받음, 받은 프레임, 보낸 프레임). 연결이 안 됐으면 수동 주소도 "받음"이 아니다 (윈도우처럼)
    pub fn diag(&self) -> (bool, bool, u32, u32) {
        (self.link, self.link && self.has_ip, self.dev.rx_frames, self.dev.tx_frames)
    }

    /// 매 프레임: 받기·타이머·상태 갱신. `now_ms` 는 늘어나기만 하면 된다.
    pub fn poll(&mut self, now_ms: u64) {
        self.now = now_ms.max(self.now);
        let l = self.dev.nic.link();
        if self.link && !l {
            self.link_lost();
        }
        // 이제 연결됨: 다시 보낼 때를 기다리지 않고 바로, 지난번 주소부터
        let came_up = !self.link && l;
        self.link = l;
        if came_up && !self.has_ip {
            self.start_dhcp();
        }
        self.pump();
        self.fall_back();
    }

    fn pump(&mut self) {
        let ts = Instant::from_millis(self.now as i64);
        for _ in 0..8 {
            let r = self.iface.poll(ts, &mut self.dev, &mut self.sockets);
            self.post();
            // 지난번 주소를 거절당함: 곧바로 처음부터
            if core::mem::take(&mut self.dev.reclaim.nak)
                && let Some(h) = self.h_dhcp
            {
                self.sockets.get_mut::<dhcpv4::Socket>(h).reset();
                continue;
            }
            if r == PollResult::None {
                break;
            }
        }
    }

    fn level(&self) -> i32 {
        if !self.link {
            NET_DOWN
        } else if self.has_ip {
            NET_UP
        } else {
            NET_SETUP
        }
    }

    fn rand(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 16) as u32
    }

    // ------------------------------------------------------------ 주소·연결 상태

    fn clear_addr(&mut self) {
        self.iface.update_ip_addrs(|a| a.clear());
        self.iface.routes_mut().remove_default_ipv4_route();
        (self.has_ip, self.leased) = (false, false);
        self.info = [0; 20];
    }

    fn apply(&mut self, cidr: Ipv4Cidr, gw: Option<Ipv4Address>, dns: &[Ipv4Address]) {
        // 한 대의 주소가 아닌 것(방송 255.255.255.255·모둠 224.x)을 넣으면 smoltcp 가 프로그램을 멈춘다: 그런 IP 는 안 받고, 그런 게이트웨이는 없는 것으로
        if !one_host(cidr.address().octets()) && cidr.address().octets() != [0; 4] {
            return;
        }
        let gw = gw.filter(|g| one_host(g.octets()));
        self.iface.update_ip_addrs(|a| {
            a.clear();
            let _ = a.push(IpCidr::Ipv4(cidr));
        });
        match gw {
            Some(g) => {
                let _ = self.iface.routes_mut().add_default_ipv4_route(g);
            }
            None => {
                self.iface.routes_mut().remove_default_ipv4_route();
            }
        }
        let servers: [IpAddress; 2] = from_fn(|i| IpAddress::Ipv4(dns.get(i).copied().unwrap_or(Ipv4Address::new(0, 0, 0, 0))));
        let n = dns.len().min(2);
        self.sockets.get_mut::<dns::Socket>(self.h_dns).update_servers(&servers[..n]);
        self.info[0..4].copy_from_slice(&cidr.address().octets());
        self.info[4..8].copy_from_slice(&cidr.netmask().octets());
        self.info[8..12].copy_from_slice(&gw.map_or([0; 4], |g| g.octets()));
        for i in 0..2 {
            let d = dns.get(i).map_or([0; 4], |d| d.octets());
            self.info[12 + i * 4..16 + i * 4].copy_from_slice(&d);
        }
        self.has_ip = true;
        self.pending_ev = true;
    }

    /// 9.0.23 `nethost_note`: 알림, `lost` 이면 열린 연결을 "망 잃음" 으로 끊고 DNS 질의를 실패시킨다
    fn note(&mut self, lost: bool) {
        self.pending_ev = true;
        if !lost {
            return;
        }
        for i in 0..NCONN {
            let c = self.conn[i];
            if c.cs == CS_CONN || c.cs == CS_OPEN {
                self.sockets.get_mut::<tcp::Socket>(self.h_tcp[c.sock as usize]).abort();
                self.conn[i].reason = REASON_NETLOST;
                self.conn[i].cs = CS_DEAD;
            }
        }
        if let Some(h) = self.dns_h.take() {
            self.sockets.get_mut::<dns::Socket>(self.h_dns).cancel_query(h);
            self.dns_state = DNS_FAIL;
            self.dns_err = DNSERR_NETLOST;
        }
    }

    /// 링크가 끊김. DHCP 면 주소를 버리고 다시 이어질 때 처음부터 받는다(다른 공유기일 수 있음). 수동 주소는 그대로 둔다
    fn link_lost(&mut self) {
        if let Some(h) = self.h_dhcp {
            self.sockets.get_mut::<dhcpv4::Socket>(h).reset();
            self.clear_addr();
        }
        self.note(true);
    }

    fn owned(&self, k: usize) -> bool {
        self.conn.iter().any(|c| c.cs != CS_FREE && c.sock as usize == k)
    }

    // ------------------------------------------------------------ 폴 뒤 처리

    fn post(&mut self) {
        // ---- DHCP
        if let Some(h) = self.h_dhcp {
            enum Ev {
                None,
                Lost,
                Got(Ipv4Cidr, Option<Ipv4Address>, [Ipv4Address; 2], usize),
            }
            let ev = match self.sockets.get_mut::<dhcpv4::Socket>(h).poll() {
                None => Ev::None,
                Some(dhcpv4::Event::Deconfigured) => Ev::Lost,
                Some(dhcpv4::Event::Configured(c)) => {
                    let z = Ipv4Address::new(0, 0, 0, 0);
                    let d = [c.dns_servers.first().copied().unwrap_or(z), c.dns_servers.get(1).copied().unwrap_or(z)];
                    Ev::Got(c.address, c.router, d, c.dns_servers.len().min(2))
                }
            };
            match ev {
                Ev::None => {}
                Ev::Lost => {
                    self.clear_addr();
                    self.note(true);
                }
                Ev::Got(cidr, gw, d, n) => {
                    if self.has_ip && self.info[0..4] != cidr.address().octets() {
                        self.note(true); // 주소가 바뀜
                    }
                    self.apply(cidr, gw, &d[..n]);
                    (self.leased, self.fallback) = (true, Fallback::Done);
                    (self.dev.reclaim.ip, self.dev.reclaim.tries) = (Some(cidr.address().octets()), 0);
                    // 다음 연결(선을 다시 꽂음·다시 켬)에서도 쓸 수 있게
                    let a = |i: usize| [self.info[i], self.info[i + 1], self.info[i + 2], self.info[i + 3]];
                    self.last = Some(LastLease { addr: Manual { ip: a(0), mask: a(4), gw: a(8), dns: a(12) }, valid: true });
                }
            }
        }
        // ---- DNS
        if let Some(q) = self.dns_h {
            match self.sockets.get_mut::<dns::Socket>(self.h_dns).get_query_result(q) {
                Err(dns::GetQueryResultError::Pending) => {}
                Ok(v) => {
                    self.dns_h = None;
                    self.pending_ev = true;
                    match v.iter().find_map(|a| ip4(*a)) {
                        Some(ip) => {
                            self.dns_ip = ip;
                            self.dns_state = DNS_OK;
                        }
                        None => {
                            self.dns_state = DNS_FAIL;
                            self.dns_err = DNSERR_UNKNOWN;
                        }
                    }
                }
                Err(dns::GetQueryResultError::Failed) => {
                    self.dns_h = None;
                    self.pending_ev = true;
                    self.dns_state = DNS_FAIL;
                    // lwIP 와 같은 규칙: 오래 걸렸으면 "답 없음", 빨리 끝났으면 "없는 이름"
                    self.dns_err = if self.now.saturating_sub(self.dns_since) > 3000 { DNSERR_NOREPLY } else { DNSERR_NXDOMAIN };
                }
            }
        }
        // ---- TCP 연결
        for i in 0..NCONN {
            let c = self.conn[i];
            if c.cs != CS_CONN && c.cs != CS_OPEN {
                continue;
            }
            let (st, rq) = {
                let s = self.sockets.get::<tcp::Socket>(self.h_tcp[c.sock as usize]);
                (s.state(), s.recv_queue())
            };
            let cn = &mut self.conn[i];
            if rq != c.rq {
                if rq > c.rq {
                    cn.act = self.now;
                    self.pending_ev = true;
                }
                cn.rq = rq;
            }
            let dead_reason = if self.now.saturating_sub(c.act) >= TCP_TIMEOUT_MS - 1000 { REASON_TIMEOUT } else { REASON_REFUSED };
            if c.cs == CS_CONN {
                match st {
                    tcp::State::Established => {
                        cn.cs = CS_OPEN;
                        cn.act = self.now;
                        // 접속할 때의 30 초 제한을 그대로 두면 서로 조용한 연결(텔넷·채팅)이 30 초 만에 끊긴다: 살아 있는지 물으며, 2 분 동안 대답이 없을 때만 끊음
                        let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[c.sock as usize]);
                        s.set_keep_alive(Some(Duration::from_millis(TCP_KEEP_MS)));
                        s.set_timeout(Some(Duration::from_millis(TCP_DEAD_MS)));
                        self.pending_ev = true;
                    }
                    tcp::State::Closed => {
                        cn.cs = CS_DEAD;
                        cn.reason = dead_reason;
                        self.pending_ev = true;
                    }
                    _ => {}
                }
            } else {
                match st {
                    tcp::State::CloseWait if !c.peer_fin => {
                        cn.peer_fin = true;
                        self.pending_ev = true;
                    }
                    tcp::State::Closed => {
                        cn.cs = CS_DEAD;
                        cn.reason = dead_reason;
                        self.pending_ev = true;
                    }
                    _ => {}
                }
            }
        }
        // ---- 닫는 중인 소켓 정리
        for k in 0..NTCP {
            if self.owned(k) {
                self.linger[k] = 0;
                continue;
            }
            let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[k]);
            let st = s.state();
            if st == tcp::State::Closed {
                self.linger[k] = 0;
            } else if st == tcp::State::TimeWait || (self.linger[k] != 0 && self.now.saturating_sub(self.linger[k]) > LINGER_MS) {
                s.abort();
                self.linger[k] = 0;
            } else if self.linger[k] == 0 {
                self.linger[k] = self.now.max(1);
            }
        }
        // ---- UDP: 받은 것을 우리 칸으로 옮김 (칸이 가득이면 소켓에 둠 → 소켓도 가득이면 새 것이 버려짐)
        for i in 0..NUDP {
            if !self.usk[i].used {
                continue;
            }
            while self.usk[i].count < UQ {
                let s = self.sockets.get_mut::<udp::Socket>(self.h_udp[i]);
                if !s.can_recv() {
                    break;
                }
                let slot = (self.usk[i].head + self.usk[i].count) % UQ;
                let d = &mut self.udp_q[i][slot];
                match s.recv_slice(&mut d.data) {
                    Ok((n, meta)) => {
                        d.len = n as u16;
                        d.port = meta.endpoint.port;
                        d.ip = ip4(meta.endpoint.addr).unwrap_or([0; 4]);
                        self.usk[i].count += 1;
                        self.pending_ev = true;
                    }
                    Err(_) => break,
                }
            }
        }
        // ---- ICMP 에코 응답
        let mut buf = [0u8; 1500];
        loop {
            let s = self.sockets.get_mut::<icmp::Socket>(self.h_icmp);
            let Ok((n, from)) = s.recv_slice(&mut buf) else { break };
            if n < 8 || buf[0] != 0 {
                continue; // 에코 응답만
            }
            let ours = u16::from_be_bytes([buf[6], buf[7]]);
            let Some(m) = self.emap.iter().copied().find(|m| m.used && m.ours == ours) else { continue };
            if self.eq_count == EQ {
                continue;
            }
            let slot = (self.eq_head + self.eq_count) % EQ;
            self.eq[slot] = Echo { ip: ip4(from).unwrap_or([0; 4]), ttl: 64, id: m.id, seq: m.seq, len: (n - 8) as u16 };
            self.eq_count += 1;
            self.pending_ev = true;
        }
    }

    fn pick_tcp_port(&mut self) -> u16 {
        for _ in 0..64 {
            if !(16384..=32767).contains(&self.eph_t) {
                self.eph_t = 16384 + (self.rand() % 16384) as u16;
            }
            let p = self.eph_t;
            self.eph_t += 1;
            if !self.conn.iter().any(|c| c.cs != CS_FREE && c.lport == p) {
                return p;
            }
        }
        self.eph_t
    }

    fn pick_udp_port(&mut self) -> u16 {
        for _ in 0..64 {
            if !(16384..=32767).contains(&self.eph_u) {
                self.eph_u = 16384 + (self.rand() % 16384) as u16;
            }
            let p = self.eph_u;
            self.eph_u += 1;
            if !self.usk.iter().any(|u| u.used && u.lport == p) {
                return p;
            }
        }
        self.eph_u
    }

    fn tcp_of(&mut self, h: u8) -> Option<usize> {
        let c = self.conn.get(h as usize)?;
        (c.cs != CS_FREE).then_some(c.sock as usize)
    }
}

// ---------------------------------------------------------------- NetHost

impl NetHost for Net<'_> {
    fn net_state(&mut self) -> i32 {
        self.level()
    }

    fn get_ipinfo(&mut self, out: &mut [u8; 20]) -> i32 {
        if !self.link || !self.has_ip {
            return i32::from(E_NETDOWN);
        }
        *out = self.info;
        0
    }

    fn dns_start(&mut self, name: &[u8]) -> i32 {
        if self.level() != NET_UP {
            return i32::from(E_NETDOWN);
        }
        if self.dns_h.is_some() {
            return i32::from(E_NOSLOT);
        }
        if name.is_empty() || name.len() > 255 || name.iter().any(|&c| !(0x21..=0x7E).contains(&c)) {
            return i32::from(E_BADARG);
        }
        let Ok(s) = core::str::from_utf8(name) else { return i32::from(E_BADARG) };
        self.dns_err = 0;
        self.dns_since = self.now;
        // 숫자 주소는 질의 없이 바로 (lwIP `dns_gethostbyname` 과 같음)
        if let Ok(a) = s.parse::<Ipv4Address>() {
            self.dns_ip = a.octets();
            self.dns_state = DNS_OK;
            self.pending_ev = true;
            return 0;
        }
        let cx = self.iface.context();
        match self.sockets.get_mut::<dns::Socket>(self.h_dns).start_query(cx, s, DnsQueryType::A) {
            Ok(q) => {
                self.dns_h = Some(q);
                self.dns_state = DNS_PENDING;
                self.pump();
                0
            }
            Err(dns::StartQueryError::NoFreeSlot) => i32::from(E_NOSLOT),
            Err(_) => i32::from(E_HOST),
        }
    }

    fn dns_result(&mut self, status: &mut u8, ip: &mut [u8; 4], err: &mut u8) -> i32 {
        *status = if self.dns_h.is_some() { DNS_PENDING } else { self.dns_state };
        *ip = if *status == DNS_OK { self.dns_ip } else { [0; 4] };
        *err = if *status == DNS_FAIL { self.dns_err } else { 0 };
        0
    }

    fn dns_cancel(&mut self) -> i32 {
        if let Some(q) = self.dns_h.take() {
            self.sockets.get_mut::<dns::Socket>(self.h_dns).cancel_query(q);
        }
        self.dns_state = DNS_IDLE;
        0
    }

    fn tcp_open(&mut self, lport: u16, rip: &[u8; 4], rport: u16, flags: u8, handle: &mut u8) -> i32 {
        if self.level() != NET_UP {
            return i32::from(E_NETDOWN);
        }
        if flags & OPEN_PASSIVE != 0 {
            return i32::from(E_BADARG);
        }
        let Some(hi) = (0..NCONN).find(|&i| self.conn[i].cs == CS_FREE) else { return i32::from(E_NOSLOT) };
        let Some(si) = (0..NTCP).find(|&k| !self.owned(k) && self.sockets.get::<tcp::Socket>(self.h_tcp[k]).state() == tcp::State::Closed) else {
            return i32::from(E_NOSLOT);
        };
        let lp = if lport != 0 {
            if self.conn.iter().any(|c| c.cs != CS_FREE && c.lport == lport) {
                return i32::from(E_INUSE);
            }
            lport
        } else {
            self.pick_tcp_port()
        };
        let cx = self.iface.context();
        let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[si]);
        s.set_timeout(Some(Duration::from_millis(TCP_TIMEOUT_MS)));
        s.set_keep_alive(None);
        if s.connect(cx, (Ipv4Address::from(*rip), rport), lp).is_err() {
            return i32::from(E_HOST);
        }
        self.conn[hi] = Conn { cs: CS_CONN, sock: si as u8, peer_fin: false, reason: REASON_NONE, rip: *rip, lport: lp, rport, act: self.now, rq: 0 };
        *handle = hi as u8;
        self.pump();
        0
    }

    fn tcp_close(&mut self, handle: u8, abort: bool) -> i32 {
        let Some(k) = self.tcp_of(handle) else { return 0 };
        let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[k]);
        if abort || matches!(s.state(), tcp::State::SynSent | tcp::State::SynReceived) {
            s.abort();
        } else {
            s.close();
        }
        self.linger[k] = self.now.max(1);
        self.conn[handle as usize] = CONN0;
        self.pump();
        0
    }

    fn tcp_state(&mut self, handle: u8, state: &mut u8, rx_avail: &mut u16, tx_free: &mut u16, reason: &mut u8) -> i32 {
        let Some(k) = self.tcp_of(handle) else { return i32::from(E_NOHANDLE) };
        let c = self.conn[handle as usize];
        let s = self.sockets.get::<tcp::Socket>(self.h_tcp[k]);
        *state = match c.cs {
            CS_CONN => TCP_SYN_SENT,
            CS_OPEN if c.peer_fin => TCP_CLOSE_WAIT,
            CS_OPEN => TCP_ESTABLISHED,
            _ => TCP_CLOSED,
        };
        *rx_avail = s.recv_queue().min(65535) as u16;
        *tx_free = if c.cs == CS_OPEN { (s.send_capacity() - s.send_queue()).min(65535) as u16 } else { 0 };
        *reason = c.reason;
        0
    }

    fn tcp_send(&mut self, handle: u8, data: &[u8], push: bool, accepted: &mut i32) -> i32 {
        *accepted = 0;
        let Some(k) = self.tcp_of(handle) else { return i32::from(E_NOHANDLE) };
        if self.conn[handle as usize].cs != CS_OPEN {
            return i32::from(E_NOHANDLE);
        }
        let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[k]);
        let free = s.send_capacity() - s.send_queue();
        let n = data.len().min(free);
        if n == 0 {
            return 0;
        }
        match s.send_slice(&data[..n]) {
            Ok(m) => {
                *accepted = m as i32;
                self.conn[handle as usize].act = self.now;
            }
            Err(_) => return 0, // 보낼 수 없는 때 → 0 바이트 받음, 나중에 다시
        }
        if push {
            self.pump();
        }
        0
    }

    fn tcp_recv(&mut self, handle: u8, dst: &mut [u8], got: &mut i32) -> i32 {
        *got = 0;
        let Some(k) = self.tcp_of(handle) else { return i32::from(E_NOHANDLE) };
        let s = self.sockets.get_mut::<tcp::Socket>(self.h_tcp[k]);
        if let Ok(n) = s.recv_slice(dst) {
            *got = n as i32;
            if n > 0 {
                self.pump(); // 창이 열렸음을 바로 알림
            }
        }
        0
    }

    fn tcp_flush(&mut self, handle: u8) -> i32 {
        if self.tcp_of(handle).is_none() {
            return i32::from(E_NOHANDLE);
        }
        self.pump();
        0
    }

    fn tcp_info(&mut self, handle: u8, out: &mut [u8; 8]) -> i32 {
        if self.tcp_of(handle).is_none() {
            return i32::from(E_NOHANDLE);
        }
        let c = self.conn[handle as usize];
        out[0..4].copy_from_slice(&c.rip);
        out[4..6].copy_from_slice(&c.rport.to_le_bytes());
        out[6..8].copy_from_slice(&c.lport.to_le_bytes());
        0
    }

    fn udp_open(&mut self, lport: u16, handle: &mut u8) -> i32 {
        if self.level() != NET_UP {
            return i32::from(E_NETDOWN);
        }
        let Some(i) = (0..NUDP).find(|&i| !self.usk[i].used) else { return i32::from(E_NOSLOT) };
        if lport != 0 && self.usk.iter().any(|u| u.used && u.lport == lport) {
            return i32::from(E_INUSE);
        }
        let lp = if lport != 0 { lport } else { self.pick_udp_port() };
        if self.sockets.get_mut::<udp::Socket>(self.h_udp[i]).bind(lp).is_err() {
            return i32::from(E_INUSE);
        }
        self.usk[i] = Usock { used: true, lport: lp, head: 0, count: 0 };
        *handle = i as u8;
        0
    }

    fn udp_close(&mut self, handle: u8) -> i32 {
        let i = handle as usize;
        if i >= NUDP || !self.usk[i].used {
            return i32::from(E_NOHANDLE);
        }
        self.sockets.get_mut::<udp::Socket>(self.h_udp[i]).close();
        self.usk[i] = Usock { used: false, lport: 0, head: 0, count: 0 };
        0
    }

    fn udp_state(&mut self, handle: u8, count: &mut u8, oldest: &mut u16, lport: &mut u16) -> i32 {
        let i = handle as usize;
        if i >= NUDP || !self.usk[i].used {
            return i32::from(E_NOHANDLE);
        }
        let u = self.usk[i];
        *count = u.count as u8;
        *oldest = if u.count > 0 { self.udp_q[i][u.head].len } else { 0 };
        *lport = u.lport;
        0
    }

    fn udp_send(&mut self, handle: u8, rip: &[u8; 4], rport: u16, data: &[u8]) -> i32 {
        let i = handle as usize;
        if i >= NUDP || !self.usk[i].used {
            return i32::from(E_NOHANDLE);
        }
        if self.level() != NET_UP {
            return i32::from(E_NETDOWN);
        }
        if data.len() > UDP_MAX {
            return i32::from(E_BADARG);
        }
        let ep = (Ipv4Address::from(*rip), rport);
        let rc = match self.sockets.get_mut::<udp::Socket>(self.h_udp[i]).send_slice(data, ep) {
            Ok(()) => 0,
            Err(udp::SendError::BufferFull) => i32::from(E_NOSLOT),
            Err(udp::SendError::Unaddressable) => i32::from(E_NETDOWN),
        };
        self.pump();
        rc
    }

    fn udp_recv(&mut self, handle: u8, dst: &mut [u8], srcip: &mut [u8; 4], srcport: &mut u16, got: &mut i32) -> i32 {
        let i = handle as usize;
        if i >= NUDP || !self.usk[i].used {
            return i32::from(E_NOHANDLE);
        }
        let u = &mut self.usk[i];
        if u.count == 0 {
            return i32::from(E_NODATA);
        }
        let d = &self.udp_q[i][u.head];
        let n = (d.len as usize).min(dst.len());
        dst[..n].copy_from_slice(&d.data[..n]);
        *srcip = d.ip;
        *srcport = d.port;
        *got = n as i32;
        u.head = (u.head + 1) % UQ;
        u.count -= 1;
        0
    }

    fn echo_send(&mut self, rip: &[u8; 4], ttl: u8, id: u16, seq: u16, len: u16) -> i32 {
        if self.level() != NET_UP {
            return i32::from(E_NETDOWN);
        }
        let len = len as usize;
        if len > UDP_MAX - 8 {
            return i32::from(E_BADARG);
        }
        self.ours_seq = self.ours_seq.wrapping_add(1);
        let ours = self.ours_seq;
        let mut b = [0u8; 8 + UDP_MAX];
        b[0] = 8; // 에코 요청
        b[4..6].copy_from_slice(&ICMP_IDENT.to_be_bytes());
        b[6..8].copy_from_slice(&ours.to_be_bytes());
        for (i, v) in b[8..8 + len].iter_mut().enumerate() {
            *v = i as u8;
        }
        Icmpv4Packet::new_unchecked(&mut b[..8 + len]).fill_checksum();
        let s = self.sockets.get_mut::<icmp::Socket>(self.h_icmp);
        s.set_hop_limit(Some(if ttl == 0 { 255 } else { ttl }));
        if s.send_slice(&b[..8 + len], IpAddress::Ipv4(Ipv4Address::from(*rip))).is_err() {
            return i32::from(E_NOSLOT);
        }
        self.emap[self.emap_next] = EchoMap { ours, id, seq, used: true };
        self.emap_next = (self.emap_next + 1) % self.emap.len();
        self.pump();
        0
    }

    fn echo_recv(&mut self, out: &mut [u8; 11]) -> i32 {
        if self.eq_count == 0 {
            return i32::from(E_NODATA);
        }
        let e = self.eq[self.eq_head];
        out[0..4].copy_from_slice(&e.ip);
        out[4] = e.ttl;
        out[5..7].copy_from_slice(&e.id.to_le_bytes());
        out[7..9].copy_from_slice(&e.seq.to_le_bytes());
        out[9..11].copy_from_slice(&e.len.to_le_bytes());
        self.eq_head = (self.eq_head + 1) % EQ;
        self.eq_count -= 1;
        0
    }
}

pub mod ntp;


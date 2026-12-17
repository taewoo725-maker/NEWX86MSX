// made in Kim.T.W. 수정일 : 2026-12-08
//! 네트워크 창 (3차 C) — 9.0.23 `kernel/fe_net.inc`(대화 창 18) 의 **유선** 부분과 인터넷 시간 맞춤(`ntp_step`·`ntp_apply`, `src/ntpc.inc`).
//!
//! 줄(9.0.23 `net_rows` 의 유선 창 차례): 유선 켜기 · 부팅시 기다리는 시간 · 시간 자동 맞춤 · 시간 서버 · 시간대 · 주소 설정(자동 DHCP/수동) · IP · 마스크 · 게이트웨이 · DNS,
//! 그리고 R 이 보탠 두 줄 **다시 연결**(주소를 버리고 DHCP 처음부터)·**핑**(게이트웨이에 ICMP 에코). 아래에 상태·진단·시계 줄.
//! 무선(접속·WPA)은 무선 드라이버가 없어 하지 않는다 — 창에 "무선은 아직" 을 적는다.
//!
//! 9.0.23 과 다른 점: ① 유선 켜기 줄은 바꾼 값을 셸에 남기고(`sw_req`, 닫을 때 카트리지를 꽂거나 네트워크를 켜고 끔), 호스트(드라이버)는 시작 때만 서므로 이 시작에 유선 드라이버가 없으면 설정에만 적어 다음 시작부터 ② 부팅시 기다리는 시간은 다음 부팅부터.
//! 주소 설정·시간 설정은 바로 쓰인다(9.0.23 `net_apply`·`ntp_tried = 0` 과 같음). 창을 닫을 때 바뀐 것이 있으면 셸이 설정 파일에 저장한다.

use crate::browse_ui::TEXT as INK;
use crate::browse_ui::{
    Frame,
    ACC, BADTXT, CHIP, CHIPLINE, DARK, FAINT, LINE, MUTED, OK, Scale, WARNTXT, boxed,
    frame as card, pick, wrapped,
};
use crate::font::Font;
use crate::lang::{self, S, tr};
use crate::overlay::{Canvas, HELP, NOTE, TEXT, fit};
use crate::settings::Settings;
use crate::toolwin::*;
use crate::ui_net::{keybar, row_bg, section, segment, switch};
use crate::uifont::{self, Face};
use msx_core::netcard::{NET_SETUP, NET_UP, NetHost};
use net::ntp;

/// 부팅시 기다리는 시간 기본값 (9.0.23 `net_bw_s = 15`)
pub const BOOT_WAIT_DEFAULT: u8 = 15;
/// 고를 수 있는 값 (9.0.23 `bwv[]`: 0 안 기다림 5 10 15 30 60 초)
const BOOT_WAITS: [u8; 6] = [0, 5, 10, 15, 30, 60];

/// 기다리는 시간의 앞·뒤 값 (끝에서는 돌아감)
pub fn step_boot_wait(v: u8, left: bool) -> u8 {
    let n = BOOT_WAITS.len();
    let ix = BOOT_WAITS.iter().rposition(|&w| v >= w).unwrap_or(0);
    BOOT_WAITS[(ix + if left { n - 1 } else { 1 }) % n]
}
/// 시간대 기본값 (분, 9.0.23 `ntp_tz = 540` = 한국 +9)
pub const TZ_DEFAULT: i16 = 540;
/// 핑을 기다리는 시간 (ms)
const PING_MS: u32 = 2000;
/// 상태를 다시 묻는 간격 (ms)
const POLL_MS: u32 = 500;
/// 핑 식별자 ("XR")
const PING_ID: u16 = 0x5852;

/// 창이 보는 망 상태 (IO 코어가 알려 줌)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetSt {
    /// `NET_DOWN`·`NET_SETUP`·`NET_UP`
    pub state: i32,
    pub link: bool,
    pub has_ip: bool,
    pub rx: u32,
    pub tx: u32,
    /// IP·마스크·게이트웨이·DNS1·DNS2
    pub info: [u8; 20],
    pub manual: bool,
}

/// 창이 쓰는 네트워크 손잡이 (UEFI 에서는 IO 코어의 IP 스택에 요청을 넘기는 `io_boot::NetProxy`)
pub trait NetCtl {
    fn status(&mut self) -> Option<NetSt>;
    /// 주소 설정 (`Some` = 수동, `None` = DHCP)
    fn set_config(&mut self, m: Option<net::Manual>) -> bool;
    /// 다시 연결
    fn renew(&mut self) -> bool;
    /// 핑(에코)·NTP 가 쓰는 호스트
    fn host(&mut self) -> &mut dyn NetHost;
    /// USB 랜 칩 이름
    fn chip(&self) -> &str;
    fn mac(&self) -> [u8; 6];
}

#[cfg(target_os = "uefi")]
impl NetCtl for io_boot::NetProxy {
    fn status(&mut self) -> Option<NetSt> {
        io_boot::NetProxy::status(self).map(|s| NetSt {
            state: s.state,
            link: s.link,
            has_ip: s.has_ip,
            rx: s.rx_frames,
            tx: s.tx_frames,
            info: s.info,
            manual: s.manual,
        })
    }
    fn set_config(&mut self, m: Option<net::Manual>) -> bool {
        io_boot::NetProxy::set_config(self, m)
    }
    fn renew(&mut self) -> bool {
        io_boot::NetProxy::renew(self)
    }
    fn host(&mut self) -> &mut dyn NetHost {
        self
    }
    fn chip(&self) -> &str {
        io_boot::NetProxy::chip(self)
    }
    fn mac(&self) -> [u8; 6] {
        io_boot::NetProxy::mac(self)
    }
}

/// "a.b.c.d" → 주소 (9.0.23 `net_parse_ip`: 칸마다 숫자 1~3 자리·255 이하, 정확히 4 칸, 다른 글자 없음)
pub fn parse_ip(s: &str) -> Option<[u8; 4]> {
    let mut o = [0u8; 4];
    let (mut part, mut val, mut digs) = (0usize, 0u32, 0u32);
    let b = s.as_bytes();
    let mut i = 0;
    loop {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_digit() {
            val = val * 10 + u32::from(c - b'0');
            digs += 1;
            if digs > 3 || val > 255 {
                return None;
            }
        } else if c == b'.' || c == 0 {
            if digs == 0 || part > 3 {
                return None;
            }
            o[part] = val as u8;
            part += 1;
            val = 0;
            digs = 0;
            if c == 0 {
                break;
            }
        } else {
            return None;
        }
        i += 1;
    }
    (part == 4).then_some(o)
}

/// 주소 → "a.b.c.d"
pub fn ip_text(a: [u8; 4]) -> Txt<16> {
    let mut t = Txt::new();
    for (i, v) in a.iter().enumerate() {
        if i > 0 {
            t.push(".");
        }
        t.num(u64::from(*v));
    }
    t
}

/// 창에서 고치는 설정 (설정 파일 키 `NetManual`·`NetIP`·`NetMask`·`NetGW`·`NetDNS`·`NetBootWait`) — 9.0.23 처럼 주소는 글로 들고 쓸 때 읽는다
#[derive(Clone, Copy)]
pub struct NetCfg {
    pub manual: bool,
    pub ip: Txt<16>,
    pub mask: Txt<16>,
    pub gw: Txt<16>,
    pub dns: Txt<16>,
    pub boot_wait: u8,
    /// 무선의 주소인가 (저장하는 곳이 유선과 다름)
    pub wifi: bool,
}

impl NetCfg {
    pub fn from_settings(s: &Settings) -> Self {
        let t = |a: Option<[u8; 4]>| a.map_or(Txt::new(), ip_text);
        Self {
            manual: s.net_manual == Some(true),
            ip: t(s.net_ip),
            mask: s.net_mask.map_or(Txt::from("255.255.255.0"), ip_text),
            gw: t(s.net_gw),
            dns: t(s.net_dns),
            boot_wait: s.net_boot_wait.unwrap_or(BOOT_WAIT_DEFAULT),
            wifi: false,
        }
    }

    /// 무선의 주소 설정
    pub fn wifi_from_settings(s: &Settings) -> Self {
        let t = |a: Option<[u8; 4]>| a.map_or(Txt::new(), ip_text);
        Self {
            manual: s.net_w_manual == Some(true),
            ip: t(s.net_w_ip),
            mask: s.net_w_mask.map_or(Txt::from("255.255.255.0"), ip_text),
            gw: t(s.net_w_gw),
            dns: t(s.net_w_dns),
            boot_wait: s.net_boot_wait.unwrap_or(BOOT_WAIT_DEFAULT),
            wifi: true,
        }
    }

    pub fn store(&self, s: &mut Settings) {
        s.net_boot_wait = Some(self.boot_wait);
        if self.wifi {
            s.net_w_manual = Some(self.manual);
            s.net_w_ip = parse_ip(self.ip.as_str());
            s.net_w_mask = parse_ip(self.mask.as_str());
            s.net_w_gw = parse_ip(self.gw.as_str());
            s.net_w_dns = parse_ip(self.dns.as_str());
            return;
        }
        // 유선만 고쳐도 다음 시작에 무선이 유선 값을 옮겨 받지 않게
        s.net_w_manual.get_or_insert(false);
        s.net_manual = Some(self.manual);
        s.net_ip = parse_ip(self.ip.as_str());
        s.net_mask = parse_ip(self.mask.as_str());
        s.net_gw = parse_ip(self.gw.as_str());
        s.net_dns = parse_ip(self.dns.as_str());
    }

    /// IO 코어에 넘길 주소 설정 (9.0.23 `net_apply`: 수동이고 IP·마스크가 맞을 때만 수동, 게이트웨이·DNS 는 틀리면 0)
    pub fn manual_cfg(&self) -> Option<net::Manual> {
        if !self.manual {
            return None;
        }
        let (ip, mask) = (parse_ip(self.ip.as_str())?, parse_ip(self.mask.as_str())?);
        Some(net::Manual {
            ip,
            mask,
            gw: parse_ip(self.gw.as_str()).unwrap_or([0; 4]),
            dns: parse_ip(self.dns.as_str()).unwrap_or([0; 4]),
        })
    }
}

/// 인터넷 시간 맞추기 (9.0.23 `fe_net.inc` 의 `ntp_on`·`ntp_tz`·`ntp_srv`·`ntp_busy`·`ntp_tried`·`ntp_txt`)
pub struct NtpRun {
    /// `NtpOn` (기본 켬)
    pub on: bool,
    /// `NtpTz` (분)
    pub tz: i16,
    /// `NtpServer` (0~6)
    pub srv: u8,
    c: ntp::NtpC,
    busy: bool,
    tried: bool,
    txt: [u8; 48],
    txt_n: usize,
    /// 0 아직 · 1 맞춤 · 2 실패 (9.0.23 `fe_test_ntp_state` 와 같은 값 — 진단 글용)
    pub state: u8,
}

impl NtpRun {
    pub fn new(s: &Settings) -> Self {
        Self {
            on: s.ntp_on.unwrap_or(true),
            tz: s.ntp_tz.unwrap_or(TZ_DEFAULT),
            srv: s.ntp_server.unwrap_or(0),
            c: ntp::NtpC::new(),
            busy: false,
            tried: false,
            txt: [0; 48],
            txt_n: 0,
            state: 0,
        }
    }

    pub fn store(&self, s: &mut Settings) {
        s.ntp_on = Some(self.on);
        s.ntp_tz = Some(self.tz);
        s.ntp_server = Some(self.srv);
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// 설정을 바꿨다 — 곧바로 한 번 더 맞춘다 (9.0.23 `ntp_tried = 0`)
    pub fn retry(&mut self) {
        self.tried = false;
    }

    /// 시간 자동 맞춤 켜기·끄기
    pub fn toggle(&mut self) {
        self.on = !self.on;
        if self.on {
            self.retry(); // 켜면 곧바로 한 번 맞춤
        }
    }

    /// 다음(`left` 면 앞) 시간 서버
    pub fn step_server(&mut self, left: bool) {
        let n = ntp::SERVER_NAMES.len() as u8;
        self.srv = if left {
            (self.srv % n + n - 1) % n
        } else {
            (self.srv + 1) % n
        };
        self.retry();
    }

    /// 시간대 30 분씩 (-12:00 ~ +14:00)
    pub fn step_tz(&mut self, left: bool) {
        let mut z = self.tz + if left { -30 } else { 30 };
        if z > 840 {
            z = -720;
        }
        if z < -720 {
            z = 840;
        }
        self.tz = z;
        self.retry();
    }

    /// 창에 적는 서버 이름
    pub(crate) fn server_value(&self, v: &mut Txt<64>) {
        v.push(ntp::server_pick(i32::from(self.srv)));
        if self.srv == 0 {
            v.push(tr(S::NwKriss));
        }
    }

    /// 창에 적는 시간대
    pub(crate) fn tz_value(&self, v: &mut Txt<64>) {
        let z = self.tz;
        let a = z.unsigned_abs();
        v.push("UTC")
            .push(if z < 0 { "-" } else { "+" })
            .num(u64::from(a / 60))
            .push(":");
        if a % 60 < 10 {
            v.push("0");
        }
        v.num(u64::from(a % 60));
        if z == TZ_DEFAULT {
            v.push(tr(S::NwKorea));
        } else if z == 0 {
            v.push(" (UTC)");
        }
    }

    /// 창의 "시계" 값
    pub(crate) fn clock_value(&self) -> Txt<64> {
        let mut k = Txt::<64>::new();
        if !self.on {
            k.push(tr(S::NwClkOff));
        } else if self.busy() {
            let mut t = Txt::<64>::new();
            let _ = lang::fill(
                &mut TxtW(&mut t),
                tr(S::NwClkBusy),
                format_args!("{}", self.server_now()),
            );
            k.push(t.as_str());
        } else if self.text().is_empty() {
            k.push(tr(S::NwClkNone));
        } else {
            k.push(self.text());
        }
        k
    }

    /// 결과 글 ("Clock: 2026-11-01 09:00:00" · "Clock: no network" …, 아직이면 빈 글)
    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.txt[..self.txt_n]).unwrap_or("")
    }

    /// 지금 해 보는 서버
    pub fn server_now(&self) -> &str {
        self.c.current()
    }

    fn set_txt(&mut self, s: &str) {
        let n = s.len().min(self.txt.len());
        self.txt[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.txt_n = n;
    }

    /// 틱마다 (9.0.23 `ntp_step`): `host` = 네트워크 호스트(없으면 `None`), `online` = 주소를 받음. 맞출 시각이 오면 `Some(UTC 유닉스 초)` —
    /// 부르는 쪽이 [`NtpRun::local_time`] 으로 PC 시계·MSX RTC 를 맞추고 [`NtpRun::applied`] 를 부른다.
    pub fn step(&mut self, host: Option<&mut dyn NetHost>, online: bool, now: u32) -> Option<u32> {
        let Some(h) = host.filter(|_| self.on) else {
            self.busy = false;
            return None;
        };
        if !online {
            self.busy = false;
            self.tried = false;
            return None;
        }
        if !self.busy && !self.tried {
            self.c.start(ntp::server_pick(i32::from(self.srv)), now);
            self.busy = true;
            self.tried = true;
            self.txt_n = 0;
        }
        if !self.busy {
            return None;
        }
        let r = self.c.poll(h, now);
        if r == ntp::RUN {
            return None;
        }
        self.busy = false;
        if r == ntp::OK {
            return Some(self.c.unix_utc);
        }
        self.set_txt(match self.c.reason {
            ntp::WHY_NONET => "Clock: no network",
            ntp::WHY_DNS => "Clock: time server not found",
            _ => "Clock: no reply from time server",
        });
        self.state = 2;
        None
    }

    /// UTC → (지역 유닉스 초, [연, 월, 일, 시, 분, 초]) (9.0.23 `ntp_apply` 앞부분)
    pub fn local_time(&self, utc: u32) -> (u32, [i32; 6]) {
        let loc = ntp::local(utc, i32::from(self.tz));
        (loc, ntp::civil(loc))
    }

    /// 맞춘 결과: `pc_ok` = PC 시계를 바꿨나 (못 바꿨으면 MSX 시계도 안 바꾼다 — 곧 PC 시계로 되돌아가므로, 9.0.23 과 같음)
    pub fn applied(&mut self, tm: [i32; 6], pc_ok: bool) {
        if !pc_ok {
            self.set_txt("Clock: cannot set PC clock");
            self.state = 2;
            return;
        }
        let mut b = [0u8; 48];
        let n = ntp::clock_text(&tm, &mut b);
        self.txt[..n].copy_from_slice(&b[..n]);
        self.txt_n = n;
        self.state = 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Wired,
    Network,
    Pass,
    BootWait,
    Ntp,
    Server,
    Tz,
    Addr,
    Ip,
    Mask,
    Gw,
    Dns,
    Reconnect,
    Ping,
}

/// 9.0.23 유선 창 줄 차례 (0 · 11 · 13 · 12 · 5 · 6 · 7 · 8 · 9) + 다시 연결 · 핑 — 부팅 기다림(10)은 무선에만
const ROWS: [Row; 11] = [
    Row::Wired,
    Row::Ntp,
    Row::Server,
    Row::Tz,
    Row::Addr,
    Row::Ip,
    Row::Mask,
    Row::Gw,
    Row::Dns,
    Row::Reconnect,
    Row::Ping,
];

/// 9.0.23 무선 창 줄 차례 (1 · 3 · 4 · 10 · 11 · 13 · 12 · 5 · 6 · 7 · 8 · 9) + 다시 연결 · 핑
const WIFI_ROWS: [Row; 14] = [
    Row::Wired,
    Row::Network,
    Row::Pass,
    Row::BootWait,
    Row::Ntp,
    Row::Server,
    Row::Tz,
    Row::Addr,
    Row::Ip,
    Row::Mask,
    Row::Gw,
    Row::Dns,
    Row::Reconnect,
    Row::Ping,
];

/// 꺼져 있을 때 남기는 줄 수: 무선(켜기 · 공유기 · 암호 · 부팅 기다림), 유선(켜기)
const WIFI_OFF_ROWS: usize = 4;
const WIRED_OFF_ROWS: usize = 1;

/// 무선 창에서 이어서 열 화면
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiSub {
    /// 공유기 찾기 (저장 목록도 여기서)
    Scan,
    /// 지금 공유기의 암호 고치기
    Pass,
}

/// 네트워크 창 (유선 · 무선 — 9.0.23 대화 창 18 의 `net_dmode`)
pub struct NetWin<'a> {
    /// 무선 창이면 (접속할 공유기 이름, 저장한 암호 글자 수)
    wifi: Option<(Txt<33>, usize)>,
    /// 줄에서 Enter 로 부탁한 화면 (창을 닫고 셸이 연 뒤 다시 이 창으로)
    pub want: Option<WifiSub>,
    /// 드라이버가 없을 때 진단 줄에 적는 이유 (없으면 유선의 글)
    pub no_host: Option<&'static str>,
    ctl: Option<&'a mut dyn NetCtl>,
    ntp: &'a mut NtpRun,
    pub cfg: NetCfg,
    /// 유선이 켜져 있나 (9.0.23 `net_wired_on` + 카트리지 — 줄 "유선 켜기"로 바꿈)
    cart: bool,
    /// 유선 드라이버가 이 시작에 서 있는가 — 서 있으면 켜기·끄기가 바로 적용되고, 아니면 설정에만 적어 다음 시작부터 (`NetWin::live` 로 정함)
    pub live: bool,
    /// "유선 켜기" 줄로 바꾼 값 (켬 = `true`) — 닫은 뒤 셸이 카트리지를 꽂거나 네트워크를 켜고 끔
    pub sw_req: Option<bool>,
    sel: usize,
    edit: Option<Row>,
    ebuf: Txt<16>,
    st: Option<NetSt>,
    next_poll: u32,
    now: u32,
    /// 걸린 핑: (보낸 때, 순번, 대상)
    ping: Option<(u32, u16, [u8; 4])>,
    seq: u16,
    msg: Txt<160>,
    err: bool,
    /// 설정 파일에 저장할 것이 바뀜
    pub changed: bool,
}

impl<'a> NetWin<'a> {
    pub fn new(
        ctl: Option<&'a mut dyn NetCtl>,
        ntp: &'a mut NtpRun,
        cfg: NetCfg,
        cart: bool,
    ) -> Self {
        let mut w = Self {
            wifi: None,
            want: None,
            no_host: None,
            ctl,
            ntp,
            cfg,
            cart,
            live: false,
            sw_req: None,
            sel: 0,
            edit: None,
            ebuf: Txt::new(),
            st: None,
            next_poll: 0,
            now: 0,
            ping: None,
            seq: 0,
            msg: Txt::new(),
            err: false,
            changed: false,
        };
        w.refresh();
        w
    }

    /// 유선 창: 이 시작에 유선 랜카드가 있는가. 없으면 저장한 스위치가 켜짐이어도 꺼짐으로 보이고 켤 수 없다 (마스터님 2026-12-08).
    /// 설정 값(`NetWiredOn`)은 건드리지 않으므로 랜카드가 있는 PC 로 옮기면 그대로 켜진다
    pub fn wired_card(&mut self, present: bool) {
        self.live = present;
        if !present {
            self.cart = false;
            self.sel = 0;
            self.say(tr(S::NwStNolan), true);
        }
    }

    /// 무선 창으로: `cart` 는 무선 스위치가 된다
    pub fn wifi(mut self, ssid: Option<&str>, pass_len: usize) -> Self {
        self.wifi = Some((Txt::from(ssid.unwrap_or("")), pass_len));
        self
    }

    /// 창이 열려 있는 동안 접속하는 곳이 정해지면 이름을 바꾼다. 바뀌었으면 `true`
    pub fn set_wifi_name(&mut self, ssid: &str, pass_len: usize) -> bool {
        let new = Some((Txt::from(ssid), pass_len));
        let changed = self
            .wifi
            .is_some_and(|(s, n)| s.as_str() != ssid || n != pass_len);
        if changed {
            self.wifi = new;
        }
        changed
    }

    /// 고른 줄 (닫았다가 다시 열 때 같은 줄로)
    pub fn selected(&self) -> usize {
        self.sel
    }

    pub fn select(&mut self, i: usize) {
        self.sel = i.min(self.rows().len() - 1);
    }

    /// 무선 창에서 무선이 꺼져 있음: 인터넷이 안 되므로 시간·주소·상태를 숨긴다 (창도 그만큼 작게)
    fn folded(&self) -> bool {
        !self.cart
    }

    fn rows(&self) -> &'static [Row] {
        match (self.wifi.is_some(), self.folded()) {
            (true, true) => &WIFI_ROWS[..WIFI_OFF_ROWS],
            (true, false) => &WIFI_ROWS,
            (false, true) => &ROWS[..WIRED_OFF_ROWS],
            (false, false) => &ROWS,
        }
    }

    fn refresh(&mut self) {
        self.st = self.ctl.as_mut().and_then(|c| c.status());
    }

    fn online(&self) -> bool {
        self.st.is_some_and(|s| s.state == NET_UP && s.has_ip)
    }

    fn say(&mut self, s: &str, err: bool) {
        self.msg = Txt::from(s);
        self.err = err;
    }

    fn say_f(&mut self, tpl: S, arg: core::fmt::Arguments<'_>, err: bool) {
        let mut t = Txt::<160>::new();
        let _ = lang::fill(&mut TxtW(&mut t), tr(tpl), arg);
        self.msg = t;
        self.err = err;
    }

    /// 주소 설정을 IO 코어에 (9.0.23 `net_apply`)
    fn apply(&mut self) {
        let m = self.cfg.manual_cfg();
        if let Some(c) = self.ctl.as_mut() {
            c.set_config(m);
        }
        self.next_poll = 0;
    }

    fn enabled(&self, r: Row) -> bool {
        match r {
            Row::Wired | Row::Ntp | Row::Server | Row::Tz => true,
            _ if !self.cart => false,
            Row::Pass => self.wifi.is_some_and(|(s, _)| !s.is_empty()),
            Row::Ip | Row::Mask | Row::Gw | Row::Dns => self.cfg.manual,
            Row::Reconnect | Row::Ping => self.ctl.is_some(),
            _ => true,
        }
    }

    fn field(&mut self, r: Row) -> Option<&mut Txt<16>> {
        match r {
            Row::Ip => Some(&mut self.cfg.ip),
            Row::Mask => Some(&mut self.cfg.mask),
            Row::Gw => Some(&mut self.cfg.gw),
            Row::Dns => Some(&mut self.cfg.dns),
            _ => None,
        }
    }

    /// 상태 글 (9.0.23 `net_status_text` 의 유선 부분 + 케이블·DHCP 단계)
    pub fn status_text(&self) -> &'static str {
        if !self.cart {
            return tr(S::NwStOff);
        }
        let Some(s) = self.st else {
            let known = self.ctl.is_some() || self.wifi.is_some() || self.no_host.is_some();
            return tr(if known {
                S::NwStNot
            } else {
                S::NwStNolan
            });
        };
        if self.online() {
            tr(S::NwStConn)
        } else if !s.link {
            tr(if self.wifi.is_some() {
                S::NwStNot
            } else {
                S::NwStCable
            })
        } else if s.state == NET_SETUP && !s.manual {
            tr(S::NwStDhcp)
        } else {
            tr(S::NwStNot)
        }
    }

    fn start_ping(&mut self) {
        let mut ip = [0u8; 4];
        if let Some(s) = self.st.filter(|_| self.online()) {
            ip.copy_from_slice(&s.info[8..12]); // 게이트웨이, 없으면 DNS
            if ip == [0; 4] {
                ip.copy_from_slice(&s.info[12..16]);
            }
        }
        let Some(c) = self.ctl.as_mut() else { return };
        if ip == [0; 4] {
            self.say(tr(S::NwPingNoip), true);
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let h = c.host();
        // 앞서 온 응답은 버린다
        let mut junk = [0u8; 11];
        for _ in 0..4 {
            if h.echo_recv(&mut junk) != 0 {
                break;
            }
        }
        if h.echo_send(&ip, 64, PING_ID, self.seq, 32) != 0 {
            self.say(tr(S::NwPingNoip), true);
            return;
        }
        self.ping = Some((self.now, self.seq, ip));
        self.say_f(
            S::NwPingWait,
            format_args!("{}", ip_text(ip).as_str()),
            false,
        );
    }

    fn poll_ping(&mut self) -> bool {
        let Some((t0, seq, ip)) = self.ping else {
            return false;
        };
        let Some(c) = self.ctl.as_mut() else {
            return false;
        };
        let h = c.host();
        let mut e = [0u8; 11];
        while h.echo_recv(&mut e) == 0 {
            let (id, s) = (
                u16::from_le_bytes([e[5], e[6]]),
                u16::from_le_bytes([e[7], e[8]]),
            );
            if id == PING_ID && s == seq && e[..4] == ip {
                self.ping = None;
                let el = self.now.wrapping_sub(t0);
                let mut t = Txt::<160>::new();
                t.push(ip_text(ip).as_str()).push(": ");
                let _ = lang::fill(&mut TxtW(&mut t), tr(S::NwPingOk), format_args!("{el}"));
                self.msg = t;
                self.err = false;
                return true;
            }
        }
        if self.now.wrapping_sub(t0) >= PING_MS {
            self.ping = None;
            let mut t = Txt::<160>::new();
            t.push(ip_text(ip).as_str())
                .push(": ")
                .push(tr(S::NwPingNone));
            self.msg = t;
            self.err = true;
            return true;
        }
        false
    }

    /// 틱: 상태를 0.5 초마다 다시 묻고 핑 응답을 본다. 다시 그려야 하면 `true`
    pub fn tick_at(&mut self, now: u32) -> bool {
        self.now = now;
        let mut redraw = self.poll_ping();
        if self.next_poll == 0 || (now.wrapping_sub(self.next_poll) as i32) >= 0 {
            self.next_poll = now.wrapping_add(POLL_MS).max(1);
            let before = self.st;
            self.refresh();
            redraw |= before != self.st;
        }
        redraw
    }

    fn change(&mut self, r: Row, left: bool) {
        match r {
            Row::Wired => {
                // 9.0.23 `netdlg_key` r == 0: 유선 켜기·끄기 (무선과 따로 — 둘 다 켜면 인터넷은 유선). 드라이버는 시작 때만 서므로 이 시작에 없으면 무선은 다음 시작부터
                // 유선은 랜카드가 없으면 카트리지가 꽂혀 있어도 켜지지 않는다 (마스터님 2026-12-08)
                if self.wifi.is_none() && !self.live && !self.cart {
                    self.say(tr(S::NwStNolan), true);
                    return;
                }
                self.cart = !self.cart;
                self.sw_req = Some(self.cart);
                self.say(
                    tr(if self.live {
                        S::NwSwNow
                    } else if self.wifi.is_some() {
                        S::NwWifiHint
                    } else {
                        S::NwWiredHint
                    }),
                    false,
                );
            }
            Row::BootWait => {
                self.cfg.boot_wait = step_boot_wait(self.cfg.boot_wait, left);
                self.changed = true;
                let mut v = Txt::<64>::new();
                self.value(Row::BootWait, &mut v);
                self.say_f(S::NwNextBoot, format_args!("{}", v.as_str()), false);
            }
            Row::Ntp => {
                self.ntp.toggle();
                self.changed = true;
            }
            Row::Server => {
                self.ntp.step_server(left);
                self.changed = true;
            }
            Row::Tz => {
                self.ntp.step_tz(left);
                self.changed = true;
            }
            Row::Addr => {
                if !self.cfg.manual
                    && let Some(s) = self.st.filter(|_| self.online())
                {
                    // 자동 → 수동: 지금 받아 온 값을 그대로 채워 둔다 (9.0.23 5.0.109)
                    let f = |k: usize| {
                        let a = [
                            s.info[k * 4],
                            s.info[k * 4 + 1],
                            s.info[k * 4 + 2],
                            s.info[k * 4 + 3],
                        ];
                        if a == [0; 4] { Txt::new() } else { ip_text(a) }
                    };
                    (self.cfg.ip, self.cfg.mask, self.cfg.gw, self.cfg.dns) =
                        (f(0), f(1), f(2), f(3));
                }
                self.cfg.manual = !self.cfg.manual;
                self.changed = true;
                self.apply();
                self.say(tr(S::NwApplied), false);
            }
            _ => {}
        }
    }

    fn enter(&mut self, r: Row) {
        match r {
            Row::Ip | Row::Mask | Row::Gw | Row::Dns => {
                let cur = self.field(r).map(|t| *t).unwrap_or_default();
                self.ebuf = cur;
                self.edit = Some(r);
            }
            Row::Reconnect => {
                if let Some(c) = self.ctl.as_mut() {
                    c.renew();
                    self.next_poll = 0;
                    self.say(tr(S::NwRenewed), false);
                }
            }
            Row::Ping => self.start_ping(),
            Row::Network => self.want = Some(WifiSub::Scan),
            Row::Pass => self.want = Some(WifiSub::Pass),
            _ => self.change(r, false),
        }
    }

    fn edit_key(&mut self, r: Row, code: u8) {
        match code {
            K_ESC => self.edit = None,
            K_ENTER | 0x9C => {
                let s = self.ebuf;
                if !s.is_empty() && parse_ip(s.as_str()).is_none() {
                    self.say(tr(S::NwBadAddr), true);
                    return;
                }
                if let Some(f) = self.field(r) {
                    *f = s;
                }
                self.edit = None;
                self.changed = true;
                self.apply();
                self.say(tr(S::NwApplied), false);
            }
            K_BACK => {
                let n = self.ebuf.len();
                let t = Txt::<16>::from(&self.ebuf.as_str()[..n.saturating_sub(1)]);
                self.ebuf = t;
            }
            _ => {
                if let Some(c) = scan_char(code, false).filter(|c| c.is_ascii_digit() || *c == b'.')
                    && self.ebuf.len() < 15
                {
                    let mut b = [0u8; 1];
                    b[0] = c;
                    self.ebuf.push(core::str::from_utf8(&b).unwrap_or(""));
                }
            }
        }
    }

    /// 키 하나 (9.0.23 `netdlg_key` 의 유선 부분)
    pub fn handle(&mut self, code: u8) -> Flow {
        let code = nav(code);
        if let Some(r) = self.edit {
            self.edit_key(r, code);
            return Flow::Stay;
        }
        let rows = self.rows();
        if !self.cart && !self.enabled(rows[self.sel]) {
            self.sel = 0; // 꺼져 있으면 카트리지와 상관없는 줄(켜기·시간)만
        }
        let r = rows[self.sel];
        match code {
            K_ESC => {
                self.apply();
                return Flow::Close;
            }
            K_UP => {
                self.sel = (0..self.sel)
                    .rev()
                    .find(|&i| self.enabled(rows[i]))
                    .unwrap_or(self.sel);
            }
            K_DOWN => {
                self.sel = (self.sel + 1..rows.len())
                    .find(|&i| self.enabled(rows[i]))
                    .unwrap_or(self.sel);
            }
            K_LEFT | K_RIGHT | K_SPACE
                if self.enabled(r)
                    && !matches!(
                        r,
                        Row::Network
                            | Row::Pass
                            | Row::Ip
                            | Row::Mask
                            | Row::Gw
                            | Row::Dns
                            | Row::Reconnect
                            | Row::Ping
                    ) =>
            {
                self.change(r, code == K_LEFT)
            }
            K_ENTER | 0x9C if self.enabled(r) => {
                self.enter(r);
                if self.want.is_some() {
                    self.apply();
                    return Flow::Close;
                }
            }
            K_F5 if r == Row::Network && self.enabled(r) => {
                self.want = Some(WifiSub::Scan);
                return Flow::Close;
            }
            _ => {}
        }
        Flow::Stay
    }

    fn value(&self, r: Row, v: &mut Txt<64>) {
        match r {
            Row::Network => {
                let name = self.wifi.as_ref().map_or("", |(s, _)| s.as_str());
                v.push(if name.is_empty() {
                    tr(S::NwWifiEnter)
                } else {
                    name
                });
            }
            Row::Pass => {
                let n = self.wifi.map_or(0, |(_, n)| n);
                if n == 0 {
                    v.push("-");
                }
                for _ in 0..n.min(24) {
                    v.push("*");
                }
            }
            Row::Wired => {
                v.push(tr(if self.cart {
                    S::NwWiredOn
                } else {
                    S::NwWiredOff
                }));
            }
            Row::BootWait => {
                if self.cfg.boot_wait == 0 {
                    v.push(tr(S::NwNoWait));
                } else {
                    let mut t = Txt::<32>::new();
                    let _ = lang::fill(
                        &mut TxtW(&mut t),
                        tr(S::NwSec),
                        format_args!("{}", self.cfg.boot_wait),
                    );
                    v.push(t.as_str());
                }
            }
            Row::Ntp => {
                v.push(tr(if self.ntp.on { S::NwOn } else { S::NwClkOff }));
            }
            Row::Server => self.ntp.server_value(v),
            Row::Tz => self.ntp.tz_value(v),
            Row::Addr => {
                v.push(tr(if self.cfg.manual {
                    S::NwManual
                } else {
                    S::NwAuto
                }));
            }
            Row::Ip | Row::Mask | Row::Gw | Row::Dns => {
                if self.edit == Some(r) {
                    v.push(self.ebuf.as_str()).push("_");
                    return;
                }
                let k = match r {
                    Row::Ip => 0,
                    Row::Mask => 1,
                    Row::Gw => 2,
                    _ => 3,
                };
                // 자동(DHCP)이면 받아 온 주소를 칸에 보여 준다 (9.0.23 `have`). 못 받았으면 "-" — 예전에 적어 둔 주소를 받은 것처럼 보이지 않게
                if !self.cfg.manual {
                    let Some(s) = self.st.filter(|_| self.online()) else {
                        v.push("-");
                        return;
                    };
                    let a = [
                        s.info[k * 4],
                        s.info[k * 4 + 1],
                        s.info[k * 4 + 2],
                        s.info[k * 4 + 3],
                    ];
                    if a == [0; 4] {
                        v.push("-");
                    } else {
                        v.push(ip_text(a).as_str());
                    }
                    return;
                }
                v.push([self.cfg.ip, self.cfg.mask, self.cfg.gw, self.cfg.dns][k].as_str());
            }
            Row::Reconnect | Row::Ping => {
                v.push(tr(S::NwRun));
            }
        }
    }

    fn title(&self) -> &'static str {
        tr(if self.wifi.is_some() {
            S::NwWifiTitle
        } else {
            S::NwTitle
        })
    }

    fn label_of(&self, r: Row) -> &'static str {
        match r {
            Row::Wired if self.wifi.is_some() => tr(S::NwWifiSw),
            _ => Self::label(r),
        }
    }

    fn label(r: Row) -> &'static str {
        match r {
            Row::Wired => tr(S::NwWired),
            Row::Network => tr(S::NwWifiTitle),
            Row::Pass => tr(S::NwWifiPassRow),
            Row::BootWait => tr(S::NwBootWait),
            Row::Ntp => tr(S::NwNtp),
            Row::Server => tr(S::NwServer),
            Row::Tz => tr(S::NwTz),
            Row::Addr => tr(S::NwAddr),
            Row::Ip => "IP",
            Row::Mask => tr(S::NwMask),
            Row::Gw => tr(S::NwGw),
            Row::Dns => "DNS",
            Row::Reconnect => tr(S::NwReconnect),
            Row::Ping => tr(S::NwPing),
        }
    }

    /// 진단 값: 칩 · MAC (`d`), 받은/보낸 프레임 (`n`)
    fn diag_text(&self, d: &mut Txt<96>, n: &mut Txt<48>) {
        match self.ctl.as_ref() {
            Some(cl) => {
                let m = cl.mac();
                d.push(cl.chip()).push("  ");
                for (i, b) in m.iter().enumerate() {
                    if i > 0 {
                        d.push(":");
                    }
                    let hx = [
                        b"0123456789ABCDEF"[usize::from(b >> 4)],
                        b"0123456789ABCDEF"[usize::from(b & 15)],
                    ];
                    d.push(core::str::from_utf8(&hx).unwrap_or("??"));
                }
                if let Some(s) = self.st {
                    n.push("rx ")
                        .num(u64::from(s.rx))
                        .push(" tx ")
                        .num(u64::from(s.tx));
                }
            }
            None => {
                d.push(self.no_host.unwrap_or_else(|| tr(S::NwNoHost)));
            }
        }
    }

    /// 새 모양 (시안 `Net.dc.html` 의 왼쪽 카드)
    fn draw_new(&self, c: &mut Canvas<'_>) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let wifi = self.wifi.is_some();
        let height = if self.folded() {
            // 무선은 네 줄, 유선은 한 줄. 알림 글이 있으면 그만큼 더
            (if wifi { 232 } else { 148 }) + if self.msg.is_empty() { 0 } else { 44 }
        } else if wifi {
            700
        } else {
            748
        };
        let fr = card(c, k, 480, height, self.title(), "", "", &[]);
        // 머리 오른쪽: 상태 칩
        let st = self.status_text();
        let on = self.online() && self.cart;
        let cw = uifont::width(Face::Regular, st, p(12)).min(p(220)) + p(26);
        let (chx, chy, chh) = (
            fr.x + fr.w - p(21) - cw,
            fr.body_y - t - p(65) + p(20),
            p(24),
        );
        boxed(
            c,
            chx,
            chy,
            cw,
            chh,
            chh / 2,
            t,
            if on { OK } else { LINE },
            DARK,
        );
        uifont::draw(
            c,
            Face::Regular,
            chx + p(13),
            chy,
            chh,
            st,
            p(12),
            if on { OK } else { MUTED },
            cw - p(24),
        );

        let (x, w) = (fr.x + p(13), fr.w - p(26));
        let right = x + w - p(12);
        // 무선은 두 줄이 더 있어 줄을 조금 낮춘다
        let rh = p(if wifi { 29 } else { 32 });
        let mut y = fr.body_y + t + p(6);
        for (i, &r) in self.rows().iter().enumerate() {
            if r == Row::Addr {
                y += section(c, k, x, y, w, pick("주소", "Address", "アドレス"));
            }
            let sel = i == self.sel;
            if sel {
                row_bg(c, k, x, y, w, rh);
            }
            let live = self.enabled(r);
            let face = if sel { Face::Semi } else { Face::Regular };
            let col = if !live {
                FAINT
            } else if sel {
                ACC
            } else {
                INK
            };
            let mut v = Txt::<64>::new();
            self.value(r, &mut v);
            let vx_min = x + w * 42 / 100;
            uifont::draw(
                c,
                face,
                x + p(16),
                y,
                rh,
                self.label_of(r),
                p(14),
                col,
                vx_min.saturating_sub(x + p(20)),
            );
            match r {
                Row::Wired => switch(c, k, right, y, rh, self.cart),
                Row::Ntp => switch(c, k, right, y, rh, self.ntp.on),
                Row::Addr if live => segment(
                    c,
                    k,
                    right,
                    y,
                    rh,
                    [tr(S::NwAuto), tr(S::NwManual)],
                    usize::from(self.cfg.manual),
                ),
                Row::Reconnect | Row::Ping => {
                    let bw = uifont::width(Face::Regular, v.as_str(), p(11)) + p(20);
                    let (bx, bh) = (right.saturating_sub(bw), p(22));
                    boxed(c, bx, y + (rh - bh) / 2, bw, bh, p(6), t, CHIPLINE, CHIP);
                    uifont::draw(
                        c,
                        Face::Regular,
                        bx + p(10),
                        y + (rh - bh) / 2,
                        bh,
                        v.as_str(),
                        p(11),
                        if live { INK } else { FAINT },
                        bw,
                    );
                }
                _ => {
                    let max = right.saturating_sub(vx_min);
                    // 공유기 이름은 한글일 수 있어 본문 글꼴로
                    let face = if r == Row::Network {
                        Face::Regular
                    } else {
                        Face::Mono
                    };
                    let vw = uifont::width(face, v.as_str(), p(13)).min(max);
                    let dhcp =
                        matches!(r, Row::Ip | Row::Mask | Row::Gw | Row::Dns) && !self.cfg.manual;
                    uifont::draw(
                        c,
                        face,
                        right.saturating_sub(vw),
                        y,
                        rh,
                        v.as_str(),
                        p(13),
                        if !live || dhcp { FAINT } else { WARNTXT },
                        max,
                    );
                }
            }
            y += rh;
        }
        let (lx, vx) = (x + p(16), x + p(110));
        let mw = w.saturating_sub(p(24));
        if self.folded() {
            self.draw_foot(c, k, &fr, lx, y + p(6), mw);
            return;
        }
        y += section(c, k, x, y, w, tr(S::NwStatus));
        let vmax = right.saturating_sub(vx);
        let sh = p(24);
        let kv = |c: &mut Canvas<'_>, y: u32, label: &str, v: &str, col: [u8; 3]| {
            uifont::draw(
                c,
                Face::Regular,
                lx,
                y,
                sh,
                label,
                p(13),
                INK,
                vx.saturating_sub(lx + p(6)),
            );
            uifont::draw(c, Face::Mono, vx, y, sh, v, p(12), col, vmax);
        };
        kv(c, y, tr(S::NwStatus), st, if on { OK } else { WARNTXT });
        y += sh;
        let (mut d, mut n) = (Txt::<96>::new(), Txt::<48>::new());
        self.diag_text(&mut d, &mut n);
        if self.ctl.is_some() {
            kv(c, y, tr(S::NwDiag), d.as_str(), MUTED);
            y += sh;
            kv(c, y, "", n.as_str(), MUTED);
            y += sh;
        } else {
            kv(c, y, tr(S::NwDiag), "", MUTED);
            let lines = wrapped(Some(c), vx, y + p(3), p(18), d.as_str(), p(12), vmax, MUTED);
            y += sh.max(lines * p(18) + p(6));
        }
        kv(
            c,
            y,
            tr(S::NwClock),
            self.ntp.clock_value().as_str(),
            if self.ntp.state == 1 { OK } else { MUTED },
        );
        y += sh + p(4);
        if !wifi {
            y += wrapped(Some(c), lx, y, p(17), tr(S::NwWifiNote), p(12), mw, FAINT) * p(17) + p(3);
        }
        self.draw_foot(c, k, &fr, lx, y, mw);
    }

    /// 알림 줄과 맨 아래 키 안내
    fn draw_foot(&self, c: &mut Canvas<'_>, k: Scale, fr: &Frame, lx: u32, y: u32, mw: u32) {
        let p = |v: u32| k.p(v);
        if !self.msg.is_empty() {
            wrapped(
                Some(c),
                lx,
                y,
                p(17),
                self.msg.as_str(),
                p(12),
                mw,
                if self.err { BADTXT } else { OK },
            );
        }
        keybar(
            c,
            k,
            fr.x,
            fr.w,
            fr.cmd_y,
            if self.edit.is_some() {
                tr(S::NwEditKeys)
            } else {
                tr(S::NwKeys)
            },
        );
    }

    fn paint(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let lh = f.height + 2;
        let want_h = (f.height + 10) + lh * (self.rows().len() as u32) + 8 + lh * 5 + f.height + 16;
        let (x, y, w, hh) = frame(c, f, sc, 760, want_h, self.title());
        let inner = w / sc - 24;
        let mut ly = y + (f.height + 10) * sc;
        let vx = x + w * 38 / 100;
        for (i, &r) in self.rows().iter().enumerate() {
            let on = i == self.sel;
            let fg = if self.enabled(r) { TEXT } else { HELP };
            if on {
                c.fill_rect(
                    x + 8 * sc,
                    ly,
                    w - 16 * sc,
                    f.height * sc,
                    crate::overlay::SEL_BG,
                );
            }
            let col = if on { crate::overlay::SEL_TEXT } else { fg };
            c.text_s(
                f,
                x + 14 * sc,
                ly,
                fit(f, self.label_of(r), (vx - x) / sc - 20),
                col,
                None,
                sc,
            );
            let mut v = Txt::<64>::new();
            self.value(r, &mut v);
            c.text_s(
                f,
                vx,
                ly,
                fit(f, v.as_str(), (x + w - vx) / sc - 14),
                col,
                None,
                sc,
            );
            ly += lh * sc;
        }
        ly += 4 * sc;
        c.fill_rect(x + 8 * sc, ly, w - 16 * sc, sc, HELP);
        ly += 4 * sc;
        let kv = |c: &mut Canvas<'_>, ly: u32, k: &str, v: &str, col: u32| {
            c.text_s(
                f,
                x + 14 * sc,
                ly,
                fit(f, k, (vx - x) / sc - 20),
                HELP,
                None,
                sc,
            );
            c.text_s(f, vx, ly, fit(f, v, (x + w - vx) / sc - 14), col, None, sc);
        };
        let st = self.status_text();
        kv(
            c,
            ly,
            tr(S::NwStatus),
            st,
            if self.online() { NOTE } else { TEXT },
        );
        ly += lh * sc;
        // 진단 줄: 칩 · MAC · 받은/보낸 프레임 (실기에서 왜 안 잡히는지 볼 수 있게 — 9.0.23 `uefi_net_diag`)
        let (mut d, mut n) = (Txt::<96>::new(), Txt::<48>::new());
        self.diag_text(&mut d, &mut n);
        if !n.is_empty() {
            d.push("  ").push(n.as_str());
        }
        kv(c, ly, tr(S::NwDiag), d.as_str(), HELP);
        ly += lh * sc;
        let k = self.ntp.clock_value();
        kv(
            c,
            ly,
            tr(S::NwClock),
            k.as_str(),
            if self.ntp.state == 1 { NOTE } else { TEXT },
        );
        ly += lh * sc;
        c.text_s(
            f,
            x + 14 * sc,
            ly,
            fit(f, tr(S::NwWifiNote), inner),
            HELP,
            None,
            sc,
        );
        ly += lh * sc;
        if !self.msg.is_empty() {
            c.text_s(
                f,
                x + 14 * sc,
                ly,
                fit(f, self.msg.as_str(), inner),
                if self.err { ERR_COL } else { NOTE },
                None,
                sc,
            );
        }
        let keys = if self.edit.is_some() {
            tr(S::NwEditKeys)
        } else {
            tr(S::NwKeys)
        };
        c.text_s(
            f,
            x + 12 * sc,
            y + hh - (f.height + 6) * sc,
            fit(f, keys, inner),
            HELP,
            None,
            sc,
        );
        (x, y, w, hh)
    }
}

impl ToolWin for NetWin<'_> {
    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        _h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        self.paint(c, f, sc)
    }
    fn key(&mut self, code: u8, _h: &mut dyn ToolHost) -> Flow {
        self.handle(code)
    }
    fn tick(&mut self, now_ms: u32) -> bool {
        self.tick_at(now_ms)
    }
}

/// `Txt` 에 `core::fmt::Write` 로 쓰기
struct TxtW<'t, const N: usize>(&'t mut Txt<N>);

impl<const N: usize> core::fmt::Write for TxtW<'_, N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.push(s);
        Ok(())
    }
}


// made in Kim.T.W. 수정일 : 2026-12-08
//! 부팅 안내 화면에서 F2 로 들어가는 **MSX 글자 화면 설정** (마스터님 2026-12-08: F10 의 무선 창과 따로).
//! 화면은 SCREEN 0 (설정은 40 칸, 부팅 안내는 MSX2 부터 80 칸) 이고 글자는 MSX 글꼴에 있는 영어만. 롬은 받은 글자를 찍고 키만 보내며(`netcard::SetupTerm`),
//! 내용·동작은 모두 여기서 한다. 화면은 바뀐 줄만 다시 보낸다(VT52 `ESC Y`·`ESC K`).

use crate::netsaved::SavedNets;
use crate::netwin::{BOOT_WAIT_DEFAULT, NetCfg, NetSt, NtpRun, ip_text, parse_ip, step_boot_wait};
use crate::toolwin::Txt;
use crate::wifiwin::{MAX_ROWS, WifiCtl, WifiRow, WifiSt};

const ROWS: usize = 23;
/// 격자의 너비 (80 칸 부팅 안내까지)
const COLS: usize = 79;
/// 40 칸 화면에서 쓰는 너비
const NARROW: usize = 39;
const LIST: usize = 14;
/// 값이 시작하는 칸
const VAL: usize = 19;
/// 상태를 다시 묻는 간격 (ms)
const POLL_MS: u32 = 400;

// 롬이 보내는 키 (MSX CHGET 글자 + 오른쪽 Alt = CODE 키)
const KEY_CASE: u8 = 0x01;
const KEY_BS: u8 = 0x08;
const KEY_TAB: u8 = 0x09;
const KEY_ENTER: u8 = 0x0D;
const KEY_ESC: u8 = 0x1B;
const KEY_RIGHT: u8 = 0x1C;
const KEY_LEFT: u8 = 0x1D;
const KEY_UP: u8 = 0x1E;
const KEY_DOWN: u8 = 0x1F;
const KEY_DEL: u8 = 0x7F;

const M_WIFI: usize = 0;
const M_AP: usize = 1;
const M_PASS: usize = 2;
const M_SAVED: usize = 3;
const M_ADDR: usize = 4;
const M_WAIT: usize = 5;
const M_NTP: usize = 6;
const M_SRV: usize = 7;
const M_TZ: usize = 8;
const M_NOW: usize = 9;
const M_DONE: usize = 10;
const ITEMS: usize = 11;
/// 첫 화면에서 항목마다의 줄 (묶음 제목 줄을 사이에 둠)
const MENU_Y: [usize; ITEMS] = [5, 6, 7, 8, 10, 11, 13, 14, 15, 16, 18];
/// 첫 화면 항목의 번호 키 (마지막 "저장하고 부팅"은 ESC)
const MENU_NO: [&str; ITEMS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", " "];
/// 주소 화면의 줄 (방식 · IP · 마스크 · 게이트웨이 · DNS)
const ADDR_ITEMS: usize = 5;
const ADDR_NAMES: [&str; ADDR_ITEMS] = ["Mode", "IP address", "Subnet mask", "Gateway", "DNS"];

/// 접속한 공유기·암호 (이름, 길이, 암호, 길이)
pub type Login = ([u8; 32], usize, [u8; 64], usize);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Menu,
    List,
    Pass,
    Busy,
    /// 저장한 네트워크 (DEL = 지우기)
    Saved,
    /// 주소 설정
    Addr,
    /// 부팅 안내 화면 (키는 롬이 봄: F2 · ESC)
    Boot,
}

/// 설정 화면 하나
pub struct NetSetup {
    page: Page,
    sel: usize,
    /// 유선·무선 스위치 가운데 무선 (`NetWifiOn`)
    on: bool,
    /// 부팅 때 주소를 기다리는 최대 초 (`NetBootWait`, 0 = 안 기다림)
    pub boot_wait: u8,
    st: Option<WifiSt>,
    ip: Option<NetSt>,
    rows: [WifiRow; MAX_ROWS],
    n: usize,
    ap: usize,
    top: usize,
    scanned: bool,
    ssid: [u8; 32],
    ssid_len: usize,
    pw: [u8; 64],
    pw_len: usize,
    upper: bool,
    show: bool,
    msg: &'static str,
    /// 마지막 접속 실패 번호 (알림 뒤에 붙임)
    code: i16,
    next_poll: u32,
    /// 화면에 보낸 내용
    sent: [[u8; COLS]; ROWS],
    clear: bool,
    /// 스위치를 바꿔 달라 (셸이 가져감)
    pub sw_req: Option<bool>,
    /// 접속해서 저장할 공유기·암호 (셸이 가져감)
    pub login: Option<Login>,
    /// 설정 파일에 저장할 것이 있음
    pub changed: bool,
    /// 설정 화면을 나감
    pub done: bool,
    /// 저장한 네트워크 (지우면 `saved_changed` — 셸이 가져감)
    pub saved: SavedNets,
    pub saved_changed: bool,
    saved_sel: usize,
    /// 지금 쓰는 공유기 이름 — 새 접속이 안 되면 여기로
    current: Txt<33>,
    /// 주소 설정 (고치면 `cfg_changed` — 셸이 저장하고 적용)
    pub cfg: Option<NetCfg>,
    pub cfg_changed: bool,
    addr_sel: usize,
    /// 주소를 치는 중인 글
    edit: Option<Txt<16>>,
    /// 부팅 안내 화면이 80 칸인가 (롬이 알림)
    pub wide: bool,
    /// 부팅 안내를 연 때와 지금 (ms) — 남은 시간 표시
    t0: Option<u32>,
    now: u32,
}

/// 한 줄 쓰기 (넘치면 자름, ASCII 가 아닌 글자는 `?`)
fn put(g: &mut [[u8; COLS]; ROWS], row: usize, col: usize, s: &str) -> usize {
    let mut x = col;
    if let Some(l) = g.get_mut(row) {
        for c in s.chars() {
            let Some(d) = l.get_mut(x) else { break };
            *d = if (' '..='~').contains(&c) {
                c as u8
            } else {
                b'?'
            };
            x += 1;
        }
    }
    x
}

/// 가는 줄 (화면 너비)
const RULE: &str = "---------------------------------------";

/// 화면 머리: 제목과 두 줄 선
fn head(g: &mut [[u8; COLS]; ROWS], title: &str) {
    put(g, 0, 1, title);
    put(g, 1, 0, "=======================================");
}

/// 묶음 제목 줄: `-- 이름 ------`
fn section(g: &mut [[u8; COLS]; ROWS], y: usize, name: &str) {
    put(g, y, 0, RULE);
    let x = put(g, y, 2, " ");
    let x = put(g, y, x, name);
    put(g, y, x, " ");
}

/// 화면 발치: 선과 키 안내 두 줄 (모든 화면이 같은 자리)
fn foot(g: &mut [[u8; COLS]; ROWS], a: &str, b: &str) {
    put(g, 20, 0, RULE);
    put(g, 21, 1, a);
    put(g, 22, 1, b);
}

fn tz_text(min: i16) -> Txt<12> {
    let mut t = Txt::new();
    let a = u64::from(min.unsigned_abs());
    t.push("GMT").push(if min < 0 { "-" } else { "+" });
    t.num(a / 600).num(a / 60 % 10).push(":");
    t.num(a % 60 / 10).num(a % 10);
    t
}

impl NetSetup {
    pub fn new(on: bool) -> Self {
        Self {
            page: Page::Menu,
            sel: 0,
            on,
            boot_wait: BOOT_WAIT_DEFAULT,
            st: None,
            ip: None,
            rows: [WifiRow::EMPTY; MAX_ROWS],
            n: 0,
            ap: 0,
            top: 0,
            scanned: false,
            ssid: [0; 32],
            ssid_len: 0,
            pw: [0; 64],
            pw_len: 0,
            upper: false,
            show: false,
            msg: "",
            code: 0,
            next_poll: 0,
            sent: [[b' '; COLS]; ROWS],
            clear: true,
            sw_req: None,
            login: None,
            changed: false,
            done: false,
            saved: SavedNets::new(),
            saved_changed: false,
            saved_sel: 0,
            current: Txt::new(),
            cfg: None,
            cfg_changed: false,
            addr_sel: 0,
            edit: None,
            wide: false,
            t0: None,
            now: 0,
        }
    }

    /// 부팅 안내 화면
    pub fn boot_screen(on: bool) -> Self {
        Self {
            page: Page::Boot,
            ..Self::new(on)
        }
    }

    pub fn is_boot(&self) -> bool {
        self.page == Page::Boot
    }

    /// 저장해 둔 공유기 이름 (첫 화면에 보임)
    pub fn set_saved(&mut self, ssid: Option<&str>) {
        if let Some(s) = ssid {
            let n = s.len().min(32);
            self.ssid[..n].copy_from_slice(&s.as_bytes()[..n]);
            self.ssid_len = n;
            self.current = Txt::from(s);
        }
    }

    /// 고른 이름의 저장한 암호로 접속을 요청. 저장한 암호가 없으면 `false`
    fn connect_saved(&mut self, ctl: Option<&mut (dyn WifiCtl + '_)>) -> bool {
        let saved = self.saved;
        let Some(p) = saved.pass_of(self.ssid_text()) else {
            return false;
        };
        self.pw[..p.len()].copy_from_slice(p.as_bytes());
        self.pw_len = p.len();
        self.connect_now(ctl);
        true
    }

    /// `ssid` 와 `pw` 로 접속을 요청
    fn connect_now(&mut self, ctl: Option<&mut (dyn WifiCtl + '_)>) {
        let (s, sl, p, pl) = (self.ssid, self.ssid_len, self.pw, self.pw_len);
        if ctl.is_some_and(|c| c.connect(&s[..sl], &p[..pl])) {
            self.page = Page::Busy;
            self.next_poll = 0;
            self.msg = "";
        } else {
            self.msg = "Connection failed.";
        }
    }

    /// 쓰던 공유기로 되돌아간다 (방금 시도한 곳이 그곳이면 아무 일 없음)
    fn go_back(&mut self, c: &mut dyn WifiCtl) {
        let (cur, saved) = (self.current, self.saved);
        if cur.as_str() != self.ssid_text()
            && let Some(p) = saved.pass_of(cur.as_str())
        {
            c.connect(cur.as_str().as_bytes(), p.as_bytes());
        }
    }

    fn ssid_text(&self) -> &str {
        core::str::from_utf8(&self.ssid[..self.ssid_len]).unwrap_or("?")
    }

    /// 틱마다: 일정 간격으로 무선 상태를 읽고 접속 진행을 따라간다
    pub fn tick(&mut self, ctl: Option<&mut (dyn WifiCtl + '_)>, now: u32) {
        self.now = now;
        self.t0.get_or_insert(now);
        let Some(c) = ctl else {
            (self.st, self.ip, self.n) = (None, None, 0);
            return;
        };
        if self.next_poll != 0 && now.wrapping_sub(self.next_poll) < POLL_MS {
            return;
        }
        self.next_poll = now.max(1);
        self.st = c.status();
        self.ip = c.net();
        let Some(st) = self.st else { return };
        if !st.ready {
            return;
        }
        if self.page == Page::Boot {
            // 신호 세기를 보이려고 지금 있는 목록만 읽음 (찾기는 안 시킴)
            let mut k = 0;
            for i in 0..usize::from(st.ap_count).min(MAX_ROWS) {
                if let Some(r) = c.ap(i as u8) {
                    self.rows[k] = r;
                    k += 1;
                }
            }
            self.n = k;
        }
        if self.page == Page::List {
            if !self.scanned && !st.scanning && st.ap_count == 0 {
                self.scanned = true;
                c.scan();
            }
            let want = usize::from(st.ap_count).min(MAX_ROWS);
            let mut k = 0;
            for i in 0..want {
                if let Some(r) = c.ap(i as u8) {
                    self.rows[k] = r;
                    k += 1;
                }
            }
            self.n = k;
            self.ap = self.ap.min(k.saturating_sub(1));
        }
        if self.page == Page::Busy {
            match st.step {
                4 => {
                    self.login = Some((self.ssid, self.ssid_len, self.pw, self.pw_len));
                    self.changed = true;
                    self.page = Page::Menu;
                    self.msg = "Connected. Saved for next boot.";
                    let (s, sl, p, pl) = (self.ssid, self.ssid_len, self.pw, self.pw_len);
                    if let (Ok(s), Ok(p)) = (
                        core::str::from_utf8(&s[..sl]),
                        core::str::from_utf8(&p[..pl]),
                    ) {
                        self.saved.add(s, p);
                        self.current = Txt::from(s);
                    }
                }
                5 => {
                    self.page = Page::Menu;
                    self.msg = "Access point not found.";
                    self.go_back(c);
                }
                6 => {
                    self.page = Page::Pass;
                    self.msg = match st.fail_code {
                        200 => "Wrong password.",
                        100..=199 => "Access point refused (WPA2?)",
                        _ => "Connection failed.",
                    };
                    self.code = st.fail_code;
                    self.go_back(c);
                }
                _ => {}
            }
        }
    }

    /// 키 하나
    pub fn key(&mut self, k: u8, ctl: Option<&mut (dyn WifiCtl + '_)>, ntp: &mut NtpRun) {
        self.code = 0;
        match self.page {
            Page::Menu => self.menu_key(k, ntp),
            Page::Saved => self.saved_key(k, ctl),
            Page::Addr => self.addr_key(k),
            Page::Boot => {}
            Page::List => self.list_key(k, ctl),
            Page::Pass => self.pass_key(k, ctl),
            Page::Busy => {
                if k == KEY_ESC {
                    if let Some(c) = ctl {
                        c.disconnect();
                        self.go_back(c);
                    }
                    self.page = Page::Menu;
                    self.msg = "";
                }
            }
        }
    }

    fn menu_key(&mut self, k: u8, ntp: &mut NtpRun) {
        // 번호 키: 그 줄로 가서 바로 실행
        let k = match k {
            b'0'..=b'9' => {
                self.sel = usize::from(k - b'0' + 9) % 10;
                KEY_ENTER
            }
            _ => k,
        };
        let step: i32 = match k {
            KEY_RIGHT | KEY_ENTER => 1,
            KEY_LEFT => -1,
            _ => 0,
        };
        match k {
            KEY_UP => self.sel = (self.sel + ITEMS - 1) % ITEMS,
            KEY_DOWN => self.sel = (self.sel + 1) % ITEMS,
            KEY_ESC => self.done = true,
            _ if step != 0 => {
                self.msg = "";
                match self.sel {
                    M_WIFI => {
                        self.on = !self.on;
                        self.sw_req = Some(self.on);
                        self.changed = true;
                    }
                    M_AP if k != KEY_LEFT => {
                        self.page = Page::List;
                        self.scanned = false;
                        self.next_poll = 0;
                    }
                    M_PASS if k == KEY_ENTER => {
                        if self.ssid_len == 0 {
                            self.msg = "Choose an access point first.";
                        } else {
                            self.pw_len = 0;
                            (self.show, self.upper) = (false, false);
                            self.page = Page::Pass;
                        }
                    }
                    M_SAVED if k == KEY_ENTER => {
                        self.page = Page::Saved;
                        self.saved_sel = 0;
                    }
                    M_ADDR if k == KEY_ENTER && self.cfg.is_some() => {
                        self.page = Page::Addr;
                        self.addr_sel = 0;
                    }
                    M_WAIT => {
                        self.boot_wait = step_boot_wait(self.boot_wait, k == KEY_LEFT);
                        self.changed = true;
                    }
                    M_NTP => {
                        ntp.on = !ntp.on;
                        ntp.retry();
                        self.changed = true;
                    }
                    M_SRV => {
                        let n = net::ntp::SERVER_NAMES.len() as i32;
                        ntp.srv = (i32::from(ntp.srv) + step).rem_euclid(n) as u8;
                        ntp.retry();
                        self.changed = true;
                    }
                    M_TZ => {
                        // 30 분씩, -12:00 ~ +14:00 을 돌아감
                        let v = i32::from(ntp.tz) + step * 30;
                        ntp.tz = if v > 840 {
                            -720
                        } else if v < -720 {
                            840
                        } else {
                            v as i16
                        };
                        ntp.retry();
                        self.changed = true;
                    }
                    M_NOW if k == KEY_ENTER => {
                        if ntp.on {
                            ntp.retry();
                            self.msg = "Asking the time server...";
                        } else {
                            self.msg = "Turn Auto clock on first.";
                        }
                    }
                    M_DONE if k == KEY_ENTER => self.done = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn saved_key(&mut self, k: u8, ctl: Option<&mut (dyn WifiCtl + '_)>) {
        match k {
            KEY_ESC => {
                self.page = Page::Menu;
                self.msg = "";
            }
            KEY_UP => self.saved_sel = self.saved_sel.saturating_sub(1),
            KEY_DOWN if self.saved_sel + 1 < self.saved.len() => self.saved_sel += 1,
            KEY_DEL | KEY_BS => {
                let Some(e) = self.saved.get(self.saved_sel).copied() else {
                    return;
                };
                self.saved.remove(self.saved_sel);
                self.saved_sel = self.saved_sel.min(self.saved.len().saturating_sub(1));
                (self.saved_changed, self.changed) = (true, true);
                self.msg = "Removed.";
                if e.ssid() == self.current.as_str() {
                    // 쓰던 곳을 지움: 끊고 다음 저장한 곳으로
                    let saved = self.saved;
                    let next = saved.get(0);
                    self.current = Txt::from(next.map_or("", |n| n.ssid()));
                    self.ssid_len = 0;
                    if let Some(n) = next {
                        self.ssid_len = n.ssid().len();
                        self.ssid[..self.ssid_len].copy_from_slice(n.ssid().as_bytes());
                    }
                    if let Some(c) = ctl {
                        c.disconnect();
                        if let Some(n) = next {
                            c.connect(n.ssid().as_bytes(), n.pass().as_bytes());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// 주소 줄의 글 (1 = IP … 4 = DNS)
    fn addr_field(cfg: &mut NetCfg, i: usize) -> &mut Txt<16> {
        match i {
            1 => &mut cfg.ip,
            2 => &mut cfg.mask,
            3 => &mut cfg.gw,
            _ => &mut cfg.dns,
        }
    }

    fn addr_key(&mut self, k: u8) {
        let info = self.ip.filter(|i| i.has_ip).map(|i| i.info);
        let sel = self.addr_sel;
        let Some(cfg) = self.cfg.as_mut() else {
            self.page = Page::Menu;
            return;
        };
        if let Some(mut e) = self.edit {
            match k {
                KEY_ESC => self.edit = None,
                KEY_ENTER => {
                    if e.is_empty() || parse_ip(e.as_str()).is_some() {
                        *Self::addr_field(cfg, sel) = e;
                        (self.cfg_changed, self.changed) = (true, true);
                        self.edit = None;
                        self.msg = "";
                        self.addr_sel = (sel + 1).min(ADDR_ITEMS - 1);
                    } else {
                        self.msg = "Not a valid address.";
                    }
                }
                KEY_BS | KEY_DEL => {
                    let n = e.len().saturating_sub(1);
                    self.edit = Some(Txt::from(&e.as_str()[..n]));
                }
                b'0'..=b'9' | b'.' if e.len() < 15 => {
                    let b = [k];
                    e.push(core::str::from_utf8(&b).unwrap_or(""));
                    self.edit = Some(e);
                }
                _ => {}
            }
            return;
        }
        match k {
            KEY_ESC => {
                self.page = Page::Menu;
                self.msg = "";
            }
            KEY_UP => self.addr_sel = (sel + ADDR_ITEMS - 1) % ADDR_ITEMS,
            KEY_DOWN => self.addr_sel = (sel + 1) % ADDR_ITEMS,
            KEY_ENTER | KEY_LEFT | KEY_RIGHT if sel == 0 => {
                cfg.manual = !cfg.manual;
                // 수동으로 바꾸면 빈 칸을 지금 받은 값으로 채움 (9.0.23)
                if cfg.manual
                    && let Some(info) = info
                {
                    for i in 1..ADDR_ITEMS {
                        let at = (i - 1) * 4;
                        let f = Self::addr_field(cfg, i);
                        if f.is_empty() {
                            *f = Txt::from(
                                ip_text([info[at], info[at + 1], info[at + 2], info[at + 3]])
                                    .as_str(),
                            );
                        }
                    }
                }
                (self.cfg_changed, self.changed) = (true, true);
                self.msg = "";
            }
            KEY_ENTER if cfg.manual => {
                self.edit = Some(*Self::addr_field(cfg, sel));
                self.msg = "";
            }
            b'0'..=b'9' if cfg.manual && sel > 0 => {
                let b = [k];
                self.edit = Some(Txt::from(core::str::from_utf8(&b).unwrap_or("")));
                self.msg = "";
            }
            KEY_ENTER => self.msg = "Change Mode to Manual first.",
            _ => {}
        }
    }

    fn list_key(&mut self, k: u8, ctl: Option<&mut (dyn WifiCtl + '_)>) {
        match k {
            KEY_ESC => {
                self.page = Page::Menu;
                self.msg = "";
            }
            KEY_UP => self.ap = self.ap.saturating_sub(1),
            KEY_DOWN => self.ap = (self.ap + 1).min(self.n.saturating_sub(1)),
            b'r' | b'R' => {
                if let Some(c) = ctl {
                    c.scan();
                }
                self.msg = "";
            }
            b'1'..=b'9' if self.top + usize::from(k - b'1') < self.n => {
                // 번호 키: 그 공유기를 바로 고름
                self.ap = self.top + usize::from(k - b'1');
                self.list_key(KEY_ENTER, ctl);
            }
            KEY_ENTER if self.n > 0 => {
                let r = self.rows[self.ap.min(self.n - 1)];
                if self.st.is_some_and(|s| s.step == 4)
                    && r.ssid() == self.current.as_str().as_bytes()
                {
                    self.msg = "Already connected.";
                } else if r.sec != 3 || r.ssid_len == 0 {
                    self.msg = "Only WPA2 networks can be used.";
                } else {
                    self.ssid[..usize::from(r.ssid_len)].copy_from_slice(r.ssid());
                    self.ssid_len = usize::from(r.ssid_len);
                    self.pw_len = 0;
                    (self.show, self.upper) = (false, false);
                    self.page = Page::Pass;
                    self.msg = "";
                    // 저장한 곳은 저장한 암호로 바로 (틀리면 암호 화면으로)
                    self.connect_saved(ctl);
                }
            }
            _ => {}
        }
    }

    fn pass_key(&mut self, k: u8, ctl: Option<&mut (dyn WifiCtl + '_)>) {
        match k {
            KEY_ESC => {
                self.page = if self.n == 0 { Page::Menu } else { Page::List };
                self.pw_len = 0;
                self.msg = "";
            }
            KEY_CASE => self.upper = !self.upper,
            KEY_TAB => self.show = !self.show,
            KEY_ENTER => {
                if self.pw_len < 8 {
                    self.msg = "Password must be 8-63 characters.";
                    return;
                }
                self.connect_now(ctl);
            }
            KEY_BS | KEY_DEL => self.pw_len = self.pw_len.saturating_sub(1),
            0x20..=0x7E if self.pw_len < 63 => {
                // 오른쪽 Alt 를 켰으면 영문 글자의 대·소문자를 뒤집는다 (Shift·CAPS 는 MSX 가 처리)
                let c = if self.upper && k.is_ascii_lowercase() {
                    k.to_ascii_uppercase()
                } else if self.upper && k.is_ascii_uppercase() {
                    k.to_ascii_lowercase()
                } else {
                    k
                };
                self.pw[self.pw_len] = c;
                self.pw_len += 1;
            }
            _ => {}
        }
    }

    fn status_text(&self) -> &'static str {
        match self.st {
            None => "not available on this PC",
            Some(s) if !s.ready => "starting...",
            Some(s) => {
                if s.step == 4 && self.ip.is_some_and(|i| i.has_ip) {
                    "connected"
                } else if matches!(s.step, 1..=4) {
                    "connecting..."
                } else if s.scanning {
                    "searching..."
                } else {
                    "not connected"
                }
            }
        }
    }

    /// 부팅 안내 화면: 접속 상태와 남은 시간
    fn compose_boot(&self, g: &mut [[u8; COLS]; ROWS], ntp: &NtpRun) {
        let width = if self.wide { COLS } else { NARROW };
        // 알림 줄의 막대: 좁은 화면은 한 줄에 들어가게 짧게
        let bar_w: u32 = if self.wide { 24 } else { 16 };
        put(g, 0, 1, "x86wifi  Wi-Fi CARTRIDGE");
        g[1][..width].fill(b'=');
        for (y, name) in ["Wi-Fi", "Network", "Status", "IP", "Clock"]
            .iter()
            .enumerate()
        {
            put(g, 3 + y, 1, name);
        }
        put(g, 3, 11, if self.on { "ON" } else { "OFF" });
        let name = self.ssid_text();
        if self.ssid_len == 0 {
            put(g, 4, 11, "-");
        } else {
            let cut = name.char_indices().nth(22).map_or(name.len(), |(i, _)| i);
            put(g, 4, 11, &name[..cut]);
        }
        if let Some(r) = self.rows[..self.n]
            .iter()
            .find(|r| r.ssid() == name.as_bytes())
        {
            let bars = match r.rssi {
                -55.. => "****",
                -67..=-56 => "***",
                -78..=-68 => "**",
                _ => "*",
            };
            put(g, 4, 35, bars);
        }
        let addr = self.ip.filter(|i| i.has_ip).map(|i| i.info);
        let up = self.on && self.st.is_some_and(|s| s.step == 4) && addr.is_some();
        // 상태 글과, 기다려 볼 일이 남았는지
        let (status, wait) = match self.st {
            _ if !self.on => ("off - press F2 to turn on", false),
            None => ("not working on this PC", false),
            _ if self.ssid_len == 0 && self.saved.is_empty() => {
                ("no network set - press F2", false)
            }
            Some(s) if !s.ready => ("starting...", true),
            // 저장한 곳은 있는데 아직 고르기 전
            _ if self.ssid_len == 0 => ("searching...", true),
            Some(s) => match s.step {
                4 if up => ("connected", false),
                4 => ("getting address...", true),
                5 => ("network not found - press F2", true),
                6 if s.fail_code == 200 => ("wrong password - press F2", true),
                6 => ("connect failed - press F2", true),
                1..=3 => ("connecting...", true),
                _ if s.scanning => ("searching...", true),
                _ => ("waiting...", true),
            },
        };
        put(g, 5, 11, status);
        match addr.filter(|_| up) {
            Some(a) => put(g, 6, 11, ip_text([a[0], a[1], a[2], a[3]]).as_str()),
            None => put(g, 6, 11, "-"),
        };
        let t = ntp.text();
        put(g, 7, 11, t.strip_prefix("Clock: ").unwrap_or("-"));
        // 알림 줄이 있을 때만 한 줄을 쓰고, 발치는 그 바로 아래
        let mut end = 8;
        if up {
            put(g, end, 1, "Starting MSX...");
            end += 1;
        } else if wait && self.boot_wait > 0 {
            let total = u32::from(self.boot_wait) * 1000;
            let gone = self.now.wrapping_sub(self.t0.unwrap_or(self.now)).min(total);
            if gone >= total {
                put(g, end, 1, "No connection. Starting MSX...");
            } else {
                let label = if self.wide { "Waiting for network" } else { "Waiting" };
                let x = put(g, end, 1, label);
                let mut x = put(g, end, x, " [");
                for i in 0..bar_w {
                    let full = i < gone * bar_w / total;
                    x = put(g, end, x, if full { "#" } else { "." });
                }
                let x = put(g, end, x, "] ");
                let mut left = Txt::<8>::new();
                left.num(u64::from((total - gone).div_ceil(1000))).push(" sec");
                put(g, end, x, left.as_str());
            }
            end += 1;
        }
        g[end][..width].fill(b'-');
        put(g, end + 1, 1, "F2:setup          ESC:boot now");
    }

    /// 첫 화면
    fn compose_menu(&mut self, g: &mut [[u8; COLS]; ROWS], ntp: &NtpRun) {
        head(g, "x86wifi NETWORK SETUP");
        put(g, 2, 1, "Status");
        put(g, 2, 9, self.status_text());
        put(g, 3, 1, "IP");
        match self.ip.filter(|i| i.has_ip) {
            Some(i) => {
                let a = [i.info[0], i.info[1], i.info[2], i.info[3]];
                put(g, 3, 9, ip_text(a).as_str());
            }
            None => {
                put(g, 3, 9, "-");
            }
        }
        section(g, 4, "WI-FI");
        section(g, 9, "ADDRESS / BOOT");
        section(g, 12, "CLOCK");
        put(g, 17, 0, RULE);
        let names = [
            "Wi-Fi",
            "Access point",
            "Password",
            "Saved list",
            "Address",
            "Boot wait",
            "Auto clock",
            "Time server",
            "Time zone",
            "Set clock now",
            "SAVE AND BOOT",
        ];
        for (i, n) in names.iter().enumerate() {
            let y = MENU_Y[i];
            put(g, y, 1, if i == self.sel { ">" } else { " " });
            put(g, y, 3, MENU_NO[i]);
            put(g, y, 5, n);
        }
        let on = |b: bool| if b { "ON" } else { "OFF" };
        put(g, MENU_Y[M_WIFI], VAL, on(self.on));
        let ap = if self.ssid_len == 0 {
            "(choose)"
        } else {
            self.ssid_text()
        };
        put(g, MENU_Y[M_AP], VAL, ap);
        let dots = self.saved.pass_of(self.ssid_text()).map_or(0, str::len);
        for i in 0..dots.min(16) {
            put(g, MENU_Y[M_PASS], VAL + i, "*");
        }
        let mut count = Txt::<16>::new();
        count.num(self.saved.len() as u64).push(" saved");
        put(g, MENU_Y[M_SAVED], VAL, count.as_str());
        let manual = self.cfg.is_some_and(|c| c.manual);
        let mode = if manual { "Manual" } else { "Auto (DHCP)" };
        put(g, MENU_Y[M_ADDR], VAL, mode);
        let mut w = Txt::<8>::new();
        if self.boot_wait == 0 {
            w.push("OFF");
        } else {
            w.num(u64::from(self.boot_wait)).push(" sec");
        }
        put(g, MENU_Y[M_WAIT], VAL, w.as_str());
        put(g, MENU_Y[M_NTP], VAL, on(ntp.on));
        let srv = usize::from(ntp.srv) % net::ntp::SERVER_NAMES.len();
        put(g, MENU_Y[M_SRV], VAL, net::ntp::SERVER_NAMES[srv]);
        put(g, MENU_Y[M_TZ], VAL, tz_text(ntp.tz).as_str());
        // 알림이 있으면 알림, 없으면 시계 상태
        let t = ntp.text();
        let clock = if t.is_empty() { "Clock: -" } else { t };
        put(g, 19, 1, if self.msg.is_empty() { clock } else { self.msg });
        foot(
            g,
            "UP/DOWN:select  LEFT/RIGHT:value",
            "0-9:jump  RETURN:open  ESC:boot",
        );
    }

    /// 공유기 목록
    fn compose_list(&mut self, g: &mut [[u8; COLS]; ROWS]) {
        head(g, "SELECT ACCESS POINT");
        put(g, 2, 5, "NAME");
        put(g, 2, 26, "CH");
        put(g, 2, 31, "SIG");
        if self.st.is_none() {
            put(g, 4, 3, "Wi-Fi is not available on this PC.");
        } else if self.n == 0 {
            let busy = self.st.is_some_and(|s| s.scanning || !s.ready);
            put(g, 4, 3, if busy { "Searching..." } else { "None found." });
        }
        if self.ap < self.top {
            self.top = self.ap;
        } else if self.ap >= self.top + LIST {
            self.top = self.ap + 1 - LIST;
        }
        for (row, i) in (self.top..self.n).take(LIST).enumerate() {
            let r = &self.rows[i];
            let y = 3 + row;
            put(g, y, 1, if i == self.ap { ">" } else { " " });
            if row < 9 {
                let mut no = Txt::<4>::new();
                no.num(row as u64 + 1);
                put(g, y, 3, no.as_str());
            }
            // 이름은 20 칸까지
            let name = r.name();
            let cut = name.char_indices().nth(20).map_or(name.len(), |(i, _)| i);
            put(g, y, 5, &name[..cut]);
            let mut ch = Txt::<8>::new();
            ch.num(u64::from(r.chan));
            put(g, y, 26, ch.as_str());
            let bars = match r.rssi {
                -55.. => "****",
                -67..=-56 => "***",
                -78..=-68 => "**",
                _ => "*",
            };
            put(g, y, 31, bars);
            let mark = if r.sec != 3 {
                "no"
            } else if self.saved.pass_of(name).is_some() {
                "SV"
            } else {
                ""
            };
            put(g, y, 36, mark);
        }
        put(g, 18, 1, "SV:saved   no:cannot use (not WPA2)");
        put(g, 19, 1, self.msg);
        foot(g, "UP/DOWN:select  1-9,RETURN:choose", "R:search again  ESC:back");
    }

    /// 암호 입력·접속 중
    fn compose_pass(&mut self, g: &mut [[u8; COLS]; ROWS]) {
        const EDGE: &str = "+-----------------------------------+";
        head(g, "PASSWORD");
        put(g, 3, 1, "Network :");
        put(g, 3, 11, self.ssid_text());
        put(g, 5, 1, EDGE);
        put(g, 6, 1, "|");
        put(g, 6, 37, "|");
        put(g, 7, 1, EDGE);
        // 길면 끝(방금 친 글자)이 보이게
        let from = self.pw_len.saturating_sub(32);
        let mut x = 3;
        for &c in &self.pw[from..self.pw_len] {
            g[6][x] = if self.show { c } else { b'*' };
            x += 1;
        }
        g[6][x] = b'_';
        let mut len = Txt::<32>::new();
        len.num(self.pw_len as u64).push(" characters  (8-63)");
        put(g, 8, 3, len.as_str());
        put(g, 11, 1, "Letters :");
        put(g, 11, 11, if self.upper { "ABC" } else { "abc" });
        put(g, 11, 19, "right ALT: change");
        put(g, 13, 1, "Display :");
        put(g, 13, 11, if self.show { "shown" } else { "hidden" });
        put(g, 13, 19, "TAB: change");
        let busy = self.page == Page::Busy;
        let x = put(g, 16, 1, if busy { "Connecting..." } else { self.msg });
        if !busy && self.code != 0 && !self.msg.is_empty() {
            let mut c = Txt::<12>::new();
            c.push(" [")
                .num(u64::from(self.code.unsigned_abs()))
                .push("]");
            put(g, 16, x, c.as_str());
        }
        if busy {
            foot(g, "ESC:cancel", "");
        } else {
            foot(g, "RETURN:connect  BS:erase", "ESC:back");
        }
    }

    /// 저장한 네트워크
    fn compose_saved(&self, g: &mut [[u8; COLS]; ROWS]) {
        head(g, "SAVED NETWORKS");
        if self.saved.is_empty() {
            put(g, 3, 3, "No saved networks.");
        }
        for (i, e) in self.saved.iter().enumerate() {
            put(g, 3 + i, 1, if i == self.saved_sel { ">" } else { " " });
            put(g, 3 + i, 3, e.ssid());
        }
        put(g, 19, 1, self.msg);
        foot(g, "UP/DOWN:select  DEL:remove", "ESC:back");
    }

    /// 주소 설정
    fn compose_addr(&self, g: &mut [[u8; COLS]; ROWS]) {
        head(g, "ADDRESS");
        if let Some(mut cfg) = self.cfg {
            let info = self.ip.filter(|i| i.has_ip).map(|i| i.info);
            for (i, n) in ADDR_NAMES.iter().enumerate() {
                // 방식 아래는 한 줄 띄움
                let y = if i == 0 { 3 } else { 4 + i };
                put(g, y, 1, if i == self.addr_sel { ">" } else { " " });
                put(g, y, 3, n);
                if i == 0 {
                    let m = if cfg.manual { "Manual" } else { "Auto (DHCP)" };
                    put(g, y, VAL, m);
                } else if let Some(e) = self.edit.filter(|_| i == self.addr_sel) {
                    let x = put(g, y, VAL, e.as_str());
                    put(g, y, x, "_");
                } else if cfg.manual {
                    put(g, y, VAL, Self::addr_field(&mut cfg, i).as_str());
                } else if let Some(a) = info {
                    // 자동이면 받은 값을 보임
                    let at = (i - 1) * 4;
                    let t = ip_text([a[at], a[at + 1], a[at + 2], a[at + 3]]);
                    put(g, y, VAL, t.as_str());
                } else {
                    put(g, y, VAL, "-");
                }
            }
        }
        put(g, 19, 1, self.msg);
        if self.edit.is_some() {
            foot(g, "type 0-9 and .  BS:erase", "RETURN:ok, next line  ESC:cancel");
        } else {
            foot(g, "UP/DOWN:select  RETURN:change", "type a number to enter  ESC:back");
        }
    }

    fn compose(&mut self, ntp: &NtpRun) -> [[u8; COLS]; ROWS] {
        let mut g = [[b' '; COLS]; ROWS];
        match self.page {
            Page::Menu => self.compose_menu(&mut g, ntp),
            Page::List => self.compose_list(&mut g),
            Page::Pass | Page::Busy => self.compose_pass(&mut g),
            Page::Saved => self.compose_saved(&mut g),
            Page::Addr => self.compose_addr(&mut g),
            Page::Boot => self.compose_boot(&mut g, ntp),
        }
        g
    }

    /// 바뀐 줄만 `out` 에 (MSX CHPUT 글자열). 바이트 수
    pub fn draw(&mut self, ntp: &NtpRun, out: &mut [u8]) -> usize {
        let g = self.compose(ntp);
        let mut n = 0;
        let mut emit = |b: &[u8]| {
            if let Some(d) = out.get_mut(n..n + b.len()) {
                d.copy_from_slice(b);
                n += b.len();
            }
        };
        if core::mem::take(&mut self.clear) {
            emit(b"\x1bE\x1bx5");
            self.sent = [[b' '; COLS]; ROWS];
        }
        // 40 칸 화면에서는 넘는 글자를 보내지 않음 (줄이 넘어가지 않게)
        let width = if self.wide && self.page == Page::Boot { COLS } else { NARROW };
        for (y, line) in g.iter().enumerate() {
            if *line == self.sent[y] {
                continue;
            }
            let len = line[..width].iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
            emit(&[0x1B, b'Y', 32 + y as u8, 32]);
            emit(&line[..len]);
            emit(b"\x1bK");
            self.sent[y] = *line;
        }
        n
    }
}


// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선 네트워크 창 (3차 W1) — 9.0.23 `kernel/fe_net.inc`(대화 창 18)의 무선 부분: 찾은 공유기 목록(세기) → 고르기(WPA2 만) → 암호 입력(`****`) → 연결하는 중 → 연결됨.
//! 접속하면 그 공유기와 암호를 설정 파일(`NetSSID`·`NetPass`)에 저장해 다음 부팅부터 자동으로 접속한다(9.0.23 `net_sv_ssid` 의 한 칸짜리).
//! 칩과 IP 스택은 IO 코어에 있고 창은 [`WifiCtl`] 로 요청을 보내 상태를 본다(UEFI 에서는 `io_boot::NetProxy`). 칩이 없거나 꺼져 있으면 그 이유를 창에 적는다.
//!
//! 시간 설정(자동 맞춤·시간 서버·시간대)은 공유기 목록 아래 세 줄 — 목록 끝에서 ↓ 또는 Tab 으로 가서 좌우·Enter 로 바꾼다.
//!
//! 암호 칸: 글자는 영문·숫자·기호만. 오른쪽 Alt 로 대·소문자(윗 기호)를 바꾸고 지금 상태를 칸에 적는다. 옆의 눈은 Tab·좌우 키로 고르고 Enter 로 암호를 글자로 보이거나 가린다.
//!
//! 9.0.23 과 다른 점: ① 저장한 네트워크가 한 칸(9.0.23 은 8 칸 목록과 `Del`) ② 열린·WEP·WPA(TKIP) 공유기는 접속하지 않는다(9.0.23 도 "WPA2 만 연결 가능")
//! ③ 켜기/끄기는 줄이 아니라 F2 키(`sw_req`, 닫을 때 카트리지를 꽂거나 네트워크를 켜고 끔)이고, 무선 드라이버는 시작 때만 서므로 이 시작에 없으면 설정(`NetWifiOn`)에만 적어 다음 시작부터 반영된다.

use crate::browse_ui::TEXT as INK;
use crate::browse_ui::{
    ACC, BADTXT, CHIP, DARK, FAINT, LINE, MUTED, OK, Scale, WARNTXT, boxed, frame as card, rect,
    wrapped,
};
use crate::font::Font;
use crate::lang::{S, tr};
use crate::netsaved::SavedNets;
use crate::netwin::{NetSt, ip_text};
use crate::overlay::{Canvas, HELP, NOTE, SEL_BG, SEL_TEXT, TEXT, fit};
use crate::toolwin::*;
use crate::ui_net::{keybar, row_bg};
use crate::uifont::{self, Face};

/// 목록 최대 줄 수 (드라이버 `MAX_AP`)
pub const MAX_ROWS: usize = 48;

/// 무선 상태 (`io_boot::WifiStatus` 와 같은 뜻)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WifiSt {
    pub ready: bool,
    pub fail: u16,
    /// 0 대기 · 1 찾는 중 · 2 결합 중 · 3 악수 중 · 4 연결됨 · 5 못 찾음 · 6 실패
    pub step: u8,
    pub fail_code: i16,
    pub scanning: bool,
    pub ap_count: u8,
    pub tx: u32,
    pub rx: u32,
}

/// 찾은 공유기 한 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WifiRow {
    pub ssid: [u8; 33],
    pub ssid_len: u8,
    pub rssi: i8,
    /// 0 열림 · 1 WEP/암호 · 2 WPA · 3 WPA2
    pub sec: u8,
    pub chan: u8,
}

impl WifiRow {
    pub const EMPTY: WifiRow = WifiRow {
        ssid: [0; 33],
        ssid_len: 0,
        rssi: 0,
        sec: 0,
        chan: 0,
    };
    pub fn name(&self) -> &str {
        if self.ssid_len == 0 {
            "(hidden)"
        } else {
            core::str::from_utf8(&self.ssid[..usize::from(self.ssid_len)]).unwrap_or("(?)")
        }
    }
    pub fn ssid(&self) -> &[u8] {
        &self.ssid[..usize::from(self.ssid_len)]
    }
}

/// 창이 쓰는 무선 손잡이 (UEFI 에서는 IO 코어에 요청을 넘기는 `io_boot::NetProxy`)
pub trait WifiCtl {
    /// 무선 상태 (무선이 안 켜져 있으면 `None`)
    fn status(&mut self) -> Option<WifiSt>;
    /// 화면을 돌리는 코어가 수시로 보는 상태: **기다리지 않는다**. `ready`·`step`·`fail_code`·`scanning` 만 맞다
    fn peek(&mut self) -> Option<WifiSt> {
        self.status()
    }
    fn ap(&mut self, i: u8) -> Option<WifiRow>;
    /// 찾은 공유기 앞에서부터 `n` 개(`out` 칸까지)를 한꺼번에 — UEFI 에서는 요청 한 번. 받은 수
    fn aps(&mut self, n: usize, out: &mut [WifiRow]) -> usize {
        let mut k = 0;
        for i in 0..n.min(out.len()) {
            if let Some(r) = self.ap(i as u8) {
                out[k] = r;
                k += 1;
            }
        }
        k
    }
    fn scan(&mut self) -> bool;
    fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool;
    fn disconnect(&mut self) -> bool;
    /// IP 스택 상태 (주소 얻었나·주소들)
    fn net(&mut self) -> Option<NetSt>;
    fn chip(&self) -> &str;
    fn mac(&self) -> [u8; 6];
}

#[cfg(target_os = "uefi")]
impl WifiCtl for io_boot::NetProxy {
    fn peek(&mut self) -> Option<WifiSt> {
        if !self.is_wifi() {
            return None;
        }
        let (ready, step, fail_code, scanning) = self.wifi_peek()?;
        Some(WifiSt {
            ready,
            fail: 0,
            step,
            fail_code,
            scanning,
            ap_count: 0,
            tx: 0,
            rx: 0,
        })
    }

    fn status(&mut self) -> Option<WifiSt> {
        if !self.is_wifi() {
            return None;
        }
        // IO 코어가 적어 둔 사본 (기다리지 않음). 켜진 직후 아직 없을 때만 요청
        let s = match self.wifi_status_now() {
            Some(s) => s,
            None => self.wifi_status()?,
        };
        Some(WifiSt {
            ready: s.ready,
            fail: s.fail,
            step: s.step,
            fail_code: s.fail_code,
            scanning: s.scanning,
            ap_count: s.ap_count,
            tx: s.tx,
            rx: s.rx,
        })
    }
    fn ap(&mut self, i: u8) -> Option<WifiRow> {
        let mut buf = [io_boot::WifiAp::default(); MAX_ROWS];
        let got = self.wifi_aps_now(&mut buf);
        let a = if usize::from(i) < got {
            buf[usize::from(i)]
        } else if self.wifi_status_now().is_some() {
            return None; // 사본에 없는 번호 — 요청하지 않음
        } else {
            self.wifi_ap(i)?
        };
        Some(WifiRow {
            ssid: a.ssid,
            ssid_len: a.ssid_len,
            rssi: a.rssi,
            sec: a.sec,
            chan: a.chan,
        })
    }
    fn aps(&mut self, n: usize, out: &mut [WifiRow]) -> usize {
        let n = n.min(out.len()).min(MAX_ROWS);
        let mut buf = [io_boot::WifiAp::default(); MAX_ROWS];
        // IO 코어가 적어 둔 목록 (기다리지 않음). 사본이 아직 없을 때만 요청 한 번
        let got = match self.wifi_aps_now(&mut buf[..n]) {
            0 if self.wifi_status_now().is_none() => self.wifi_aps(0, &mut buf[..n]),
            k => k,
        };
        for (o, a) in out.iter_mut().zip(&buf[..got]) {
            *o = WifiRow {
                ssid: a.ssid,
                ssid_len: a.ssid_len,
                rssi: a.rssi,
                sec: a.sec,
                chan: a.chan,
            };
        }
        got
    }
    fn scan(&mut self) -> bool {
        self.wifi_scan()
    }
    fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        self.wifi_connect(ssid, pass)
    }
    fn disconnect(&mut self) -> bool {
        self.wifi_disconnect()
    }
    fn net(&mut self) -> Option<NetSt> {
        // 무선 손잡이면 IO 코어가 적어 둔 사본 (기다리지 않음)
        let s = match self.wifi_net_now() {
            Some(s) => Some(s),
            None => io_boot::NetProxy::status(self),
        };
        s.map(|s| NetSt {
            state: s.state,
            link: s.link,
            has_ip: s.has_ip,
            rx: s.rx_frames,
            tx: s.tx_frames,
            info: s.info,
            manual: s.manual,
        })
    }
    fn chip(&self) -> &str {
        io_boot::NetProxy::chip(self)
    }
    fn mac(&self) -> [u8; 6] {
        io_boot::NetProxy::mac(self)
    }
}

/// 무선이 꺼져 있을 때 창에 적는 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiOff {
    /// 켜 달라고 안 했다(`NetWifi` 없음)
    NotEnabled,
    /// 펌웨어 파일(`DRV\ATH10K\firmware-6.bin`)이 없다
    NoFiles,
    /// 켜 달라고 했고 파일도 있지만 켜지 못했다(칩이 없거나 시작 실패 — 시험판 기록에 이유)
    NoDevice,
}

/// 무선이 꺼져 있는 이유 글
pub fn off_note(off: WifiOff) -> &'static str {
    tr(match off {
        WifiOff::NotEnabled => S::NwWifiOffNotEnabled,
        WifiOff::NoFiles => S::NwWifiOffNoFiles,
        WifiOff::NoDevice => S::NwWifiOffNoDevice,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Pass,
    Busy,
    /// 저장한 네트워크 목록 (Del = 지우기)
    Saved,
}

/// 새 모양의 공유기 목록 줄 수 (가장 많을 때 — 저장 목록 여덟 칸이 다 들어감)
const LIST_ROWS: usize = 8;

/// 저장한 암호가 있는 이름·암호 (접속 요청·되돌리기에 씀)
type Login = ([u8; 32], usize, [u8; 64], usize);

fn login_of(ssid: &str, pass: &str) -> Option<Login> {
    let (mut s, mut p) = ([0u8; 32], [0u8; 64]);
    s.get_mut(..ssid.len())?.copy_from_slice(ssid.as_bytes());
    p.get_mut(..pass.len())?.copy_from_slice(pass.as_bytes());
    (!ssid.is_empty() && !pass.is_empty()).then_some((s, ssid.len(), p, pass.len()))
}

/// 상태를 다시 묻는 간격 (ms)
const POLL_MS: u32 = 400;

/// 무선 네트워크 창
pub struct WifiWin<'a> {
    ctl: Option<&'a mut dyn WifiCtl>,
    off: WifiOff,
    mode: Mode,
    st: Option<WifiSt>,
    ip: Option<NetSt>,
    rows: [WifiRow; MAX_ROWS],
    n: usize,
    sel: usize,
    scroll: usize,
    next_poll: u32,
    now: u32,
    /// 고른 공유기 이름
    ssid: [u8; 32],
    ssid_len: usize,
    pw: [u8; 64],
    pw_len: usize,
    /// Shift 를 한 번 치면 글자가 대문자·윗 기호로(다시 치면 원래대로)
    upper: bool,
    /// 암호 칸 옆의 눈을 고른 상태 (Enter = 보이기·가리기)
    eye: bool,
    /// 암호를 글자 그대로 보이는 중
    show: bool,
    /// Shift 를 누르고 있음
    shift: bool,
    msg: Txt<160>,
    err: bool,
    /// 접속에 성공해 저장할 (이름, 암호) — 창을 닫을 때 설정 파일에 쓴다
    pub login: Option<Login>,
    pub changed: bool,
    scanned: bool,
    /// 무선이 켜져 있나 (9.0.23 `net_wifi_on` — F2 로 바꿈)
    pub on: bool,
    /// 무선 드라이버가 이 시작에 서 있는가 — 서 있으면 켜기·끄기가 바로 적용되고, 아니면 설정에만 적어 다음 시작부터
    pub live: bool,
    /// F2 로 바꾼 값 (켬 = `true`) — 닫은 뒤 셸이 카트리지를 꽂거나 네트워크를 켜고 끔
    pub sw_req: Option<bool>,
    /// 저장한 네트워크 (열 때 설정에서, 지우면 `saved_changed`)
    pub saved: SavedNets,
    pub saved_changed: bool,
    /// 지금 쓰는 공유기 — 새 접속이 안 되거나 그만두면 여기로 되돌아감
    current: Option<Login>,
    /// 저장 목록에서 고른 줄
    saved_sel: usize,
    /// 암호 고치기로 바로 열었음: Esc·연결 뒤에 창을 닫고 앞 창으로
    direct: bool,
    /// 새 모양의 목록 높이(줄): 찾은 만큼 늘기만 한다 (줄면 창이 작아져 자국이 남음)
    rows_shown: usize,
}

/// 눈 그림: 위아래 눈꺼풀(포물선)과 눈동자
fn eye_icon(c: &mut Canvas<'_>, cx: u32, cy: u32, w: u32, h: u32, th: u32, col: [u8; 3]) {
    let half = (w / 2).max(1);
    for i in 0..=half * 2 {
        let d = i.abs_diff(half);
        let up = (h / 2) * (half * half - d * d) / (half * half);
        let px = (cx + i).saturating_sub(half);
        rect(c, px, cy.saturating_sub(up + th / 2), 1, th, col);
        rect(c, px, (cy + up).saturating_sub(th / 2), 1, th, col);
    }
    let r = (h / 4 + 1) as i32;
    for dy in -r..=r {
        let dx = (r * r - dy * dy).isqrt() as u32;
        rect(c, cx.saturating_sub(dx), (cy as i32 + dy) as u32, dx * 2 + 1, 1, col);
    }
}

impl<'a> WifiWin<'a> {
    pub fn new(ctl: Option<&'a mut dyn WifiCtl>, off: WifiOff) -> Self {
        let mut w = Self {
            ctl,
            off,
            mode: Mode::List,
            st: None,
            ip: None,
            rows: [WifiRow::EMPTY; MAX_ROWS],
            n: 0,
            sel: 0,
            scroll: 0,
            next_poll: 0,
            now: 0,
            ssid: [0; 32],
            ssid_len: 0,
            pw: [0; 64],
            pw_len: 0,
            upper: false,
            eye: false,
            show: false,
            shift: false,
            msg: Txt::new(),
            err: false,
            login: None,
            changed: false,
            scanned: false,
            on: false,
            live: false,
            sw_req: None,
            saved: SavedNets::new(),
            saved_changed: false,
            current: None,
            saved_sel: 0,
            direct: false,
            rows_shown: 2,
        };
        w.refresh(true);
        w
    }

    /// 저장 목록과 지금 쓰는 공유기를 알려 준다
    pub fn with_saved(mut self, saved: SavedNets, current: Option<&str>) -> Self {
        self.saved = saved;
        self.current = current.and_then(|c| login_of(c, saved.pass_of(c)?));
        self
    }

    /// `ssid` 의 암호를 고치는 화면으로 바로
    pub fn edit_pass(mut self, ssid: &str) -> Self {
        if !ssid.is_empty() && ssid.len() <= 32 {
            self.ssid[..ssid.len()].copy_from_slice(ssid.as_bytes());
            self.ssid_len = ssid.len();
            self.mode = Mode::Pass;
            self.direct = true;
        }
        self
    }

    /// 고른 이름(`ssid`)과 친 암호(`pw`)로 접속을 요청
    fn connect_now(&mut self) {
        let (s, sl, p, pl) = (self.ssid, self.ssid_len, self.pw, self.pw_len);
        let ok = self
            .ctl
            .as_mut()
            .is_some_and(|c| c.connect(&s[..sl], &p[..pl]));
        if ok {
            self.mode = Mode::Busy;
            self.msg = Txt::new();
        } else {
            self.say(tr(S::NwWifiFailed), true);
        }
    }

    /// 쓰던 공유기로 되돌아간다 (방금 시도한 곳이 그곳이면 아무 일 없음)
    fn go_back(&mut self) {
        if let Some((s, sl, p, pl)) = self.current
            && s[..sl] != self.ssid[..self.ssid_len]
            && let Some(c) = self.ctl.as_mut()
        {
            c.connect(&s[..sl], &p[..pl]);
        }
    }

    /// 저장 목록에서 고른 것을 지운다. 쓰던 곳이면 끊고 다음 저장한 곳으로
    fn remove_saved(&mut self) {
        let Some(e) = self.saved.get(self.saved_sel).copied() else {
            return;
        };
        self.saved.remove(self.saved_sel);
        self.saved_sel = self.saved_sel.min(self.saved.len().saturating_sub(1));
        (self.saved_changed, self.changed) = (true, true);
        if self
            .current
            .is_some_and(|(s, sl, ..)| &s[..sl] == e.ssid().as_bytes())
        {
            self.current = self
                .saved
                .get(0)
                .and_then(|n| login_of(n.ssid(), n.pass()));
            if let Some(c) = self.ctl.as_mut() {
                c.disconnect();
                if let Some((s, sl, p, pl)) = self.current {
                    c.connect(&s[..sl], &p[..pl]);
                }
            }
        }
        self.say(tr(S::NwWifiRemoved), false);
    }

    fn say(&mut self, s: &str, err: bool) {
        self.msg = Txt::from(s);
        self.err = err;
    }

    /// 상태·IP·목록을 다시 읽는다. `list` = 목록도(찾는 중이거나 개수가 바뀌었을 때)
    fn refresh(&mut self, force: bool) {
        let Some(c) = self.ctl.as_mut() else { return };
        self.st = c.status();
        self.ip = c.net();
        let Some(st) = self.st else { return };
        if !st.ready {
            return;
        }
        if !self.scanned && !st.scanning && st.ap_count == 0 {
            self.scanned = true;
            c.scan(); // 창을 열면 바로 찾기 시작
        }
        if force || st.scanning || usize::from(st.ap_count) != self.n {
            let k = c.aps(usize::from(st.ap_count), &mut self.rows);
            self.n = k;
            if self.sel >= k {
                self.sel = k.saturating_sub(1);
            }
        }
    }

    /// 틱마다: 일정 간격으로 상태를 읽고 접속 진행을 따라간다. 다시 그릴 일이 있으면 `true`
    pub fn tick_at(&mut self, now: u32) -> bool {
        self.now = now;
        if now.wrapping_sub(self.next_poll) < POLL_MS && self.next_poll != 0 {
            return false;
        }
        self.next_poll = now.max(1);
        self.refresh(false);
        if self.mode == Mode::Busy {
            self.follow();
        }
        true
    }

    /// 접속하는 중의 상태 변화를 따라간다 (9.0.23 `net_tick` 의 ws 처리)
    fn follow(&mut self) {
        let Some(st) = self.st else { return };
        match st.step {
            4 => {
                // 연결됨: 이 공유기·암호를 저장하게 한다
                self.login = Some((self.ssid, self.ssid_len, self.pw, self.pw_len));
                self.current = self.login;
                let (s, sl, p, pl) = (self.ssid, self.ssid_len, self.pw, self.pw_len);
                if let (Ok(s), Ok(p)) = (
                    core::str::from_utf8(&s[..sl]),
                    core::str::from_utf8(&p[..pl]),
                ) {
                    self.saved.add(s, p);
                }
                self.changed = true;
                self.mode = Mode::List;
                self.say(tr(S::NwWifiSaved), false);
            }
            5 => {
                self.mode = Mode::List;
                self.say(tr(S::NwWifiNotFound), true);
                self.go_back();
            }
            6 => {
                // 이유를 가린다: 200 = 악수 시간 초과(암호가 틀리면 이것), 1xx = 공유기가 결합을 거절, 그 밖 = 칩·키
                self.mode = Mode::Pass;
                let why = match st.fail_code {
                    200 => S::NwWifiWrongPass,
                    100..=199 => S::NwWifiRefused,
                    _ => S::NwWifiFailed,
                };
                let mut t = Txt::<120>::new();
                t.push(tr(why))
                    .push(" [")
                    .num(u64::from(st.fail_code.unsigned_abs()))
                    .push("]");
                self.say(t.as_str(), true);
                self.go_back();
            }
            _ => {}
        }
    }

    /// 암호의 끝 `room` 글자를 (가렸으면 `*` 로) 덧붙이고 커서를 붙인다
    fn push_pw<const N: usize>(&self, s: &mut Txt<N>, room: usize) {
        let from = self.pw_len.saturating_sub(room);
        let shown = core::str::from_utf8(&self.pw[from..self.pw_len]).unwrap_or("?");
        if self.show {
            s.push(shown);
        } else {
            for _ in 0..shown.len() {
                s.push("*");
            }
        }
        s.push("_");
    }

    fn pass_char(&mut self, code: u8) {
        if let Some(c) = scan_char(code, self.upper != self.shift)
            && (0x20..0x7F).contains(&c)
            && self.pw_len < 63
        {
            self.pw[self.pw_len] = c;
            self.pw_len += 1;
            self.eye = false; // 글자를 치면 눈에서 암호 칸으로
        }
    }

    pub fn handle(&mut self, code: u8) -> Flow {
        let code = nav(code);
        match self.mode {
            Mode::Pass => match code {
                K_ESC => {
                    if self.direct {
                        return Flow::Close;
                    }
                    self.mode = Mode::List;
                    self.pw_len = 0;
                    self.msg = Txt::new();
                }
                K_TAB | K_LEFT | K_RIGHT => self.eye = !self.eye,
                K_ENTER | 0x9C if self.eye => self.show = !self.show,
                K_ENTER | 0x9C => {
                    if self.pw_len < 8 {
                        self.say(tr(S::NwWifiPassLen), true);
                    } else {
                        self.connect_now();
                    }
                }
                K_BACK => {
                    self.eye = false;
                    self.pw_len = self.pw_len.saturating_sub(1);
                }
                K_RALT => self.upper = !self.upper,
                c => self.pass_char(c),
            },
            Mode::Busy => {
                if code == K_ESC {
                    if let Some(c) = self.ctl.as_mut() {
                        c.disconnect();
                    }
                    self.mode = Mode::List;
                    self.msg = Txt::new();
                    self.go_back();
                }
            }
            Mode::Saved => match code {
                K_ESC => {
                    self.mode = Mode::List;
                    self.msg = Txt::new();
                }
                K_UP => self.saved_sel = self.saved_sel.saturating_sub(1),
                K_DOWN if self.saved_sel + 1 < self.saved.len() => self.saved_sel += 1,
                K_DEL => self.remove_saved(),
                _ => {}
            },
            Mode::List => match code {
                K_ESC => return Flow::Close,
                K_F2 => {
                    // 9.0.23 `netdlg_key` r == 1: 무선 켜기·끄기 (한 번에 하나 — 켜면 유선은 꺼짐). 드라이버는 시작 때만 서므로 이 시작에 없으면 다음 시작부터
                    self.on = !self.on;
                    self.sw_req = Some(self.on);
                    self.say(
                        tr(if self.live { S::NwSwNow } else { S::NwWifiHint }),
                        false,
                    );
                }
                K_UP => self.sel = self.sel.saturating_sub(1),
                K_DOWN if self.sel + 1 < self.n => self.sel += 1,
                K_PGUP => self.sel = self.sel.saturating_sub(8),
                K_PGDN => self.sel = (self.sel + 8).min(self.n.saturating_sub(1)),
                K_F5 => {
                    self.scanned = true;
                    if self.ctl.as_mut().is_some_and(|c| c.scan()) {
                        self.n = 0;
                        self.msg = Txt::new();
                    }
                }
                K_DEL => {
                    self.mode = Mode::Saved;
                    self.saved_sel = 0;
                    self.msg = Txt::new();
                }
                K_F4 => {
                    if let Some(c) = self.ctl.as_mut() {
                        c.disconnect();
                    }
                    self.msg = Txt::new();
                }
                K_ENTER | 0x9C => {
                    if self.n == 0 || !self.st.is_some_and(|s| s.ready) {
                        return Flow::Stay;
                    }
                    let r = self.rows[self.sel.min(self.n - 1)];
                    let here = self.st.is_some_and(|s| s.step == 4)
                        && self.current.is_some_and(|(s, sl, ..)| &s[..sl] == r.ssid());
                    if here {
                        self.say(tr(S::NwWifiAlready), false); // 다시 접속하면 주소를 처음부터 받으므로 그대로 둠
                    } else if r.sec != 3 {
                        self.say(tr(S::NwWifiUnsupported), true); // 9.0.23: WPA2 만 연결 가능
                    } else if r.ssid_len == 0 {
                        self.say(tr(S::NwWifiUnsupported), true);
                    } else {
                        self.ssid[..usize::from(r.ssid_len)].copy_from_slice(r.ssid());
                        self.ssid_len = usize::from(r.ssid_len);
                        self.pw_len = 0;
                        (self.eye, self.show) = (false, false);
                        self.mode = Mode::Pass;
                        self.msg = Txt::new();
                        // 저장한 곳은 저장한 암호로 바로 (틀리면 암호 입력으로 돌아옴)
                        let saved = self.saved;
                        if let Some(p) = saved.pass_of(r.name()) {
                            self.pw[..p.len()].copy_from_slice(p.as_bytes());
                            self.pw_len = p.len();
                            self.connect_now();
                        }
                    }
                }
                _ => {}
            },
        }
        Flow::Stay
    }

    fn off_text(&self) -> &'static str {
        off_note(self.off)
    }

    /// 상태 글 (9.0.23 `net_status_text` 의 무선 부분)
    fn status_text(&self) -> &'static str {
        let Some(st) = self.st.filter(|_| self.ctl.is_some()) else {
            return tr(S::NwStOff);
        };
        if !st.ready {
            return tr(S::NwStOff);
        }
        let has_ip = self.ip.is_some_and(|s| s.has_ip);
        match st.step {
            4 if has_ip => tr(S::NwStConn),
            4 => tr(S::NwWifiGettingIp),
            1..=3 => tr(S::NwWifiConnecting),
            5 => tr(S::NwWifiNotFound),
            6 => tr(S::NwWifiFailed),
            _ => tr(S::NwWifiChoose),
        }
    }

    /// 진단 값: 칩 · MAC (`d`), 단계 · 실패 코드 · 프레임 수 (`n`)
    fn diag_text(&self, d: &mut Txt<120>, n: &mut Txt<120>) {
        let Some(cl) = self.ctl.as_ref() else { return };
        d.push(cl.chip()).push("  ");
        for (i, b) in cl.mac().iter().enumerate() {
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
            n.push("step ").num(u64::from(s.step));
            if s.fail != 0 {
                n.push(" chip-fail ").num(u64::from(s.fail));
            }
            if s.fail_code != 0 {
                n.push(" code ").num(u64::from(s.fail_code.unsigned_abs()));
            }
            n.push("  rx ")
                .num(u64::from(s.rx))
                .push(" tx ")
                .num(u64::from(s.tx));
        }
    }

    /// 받은 주소 줄 (없으면 빈 글)
    fn ip_line(&self) -> Txt<96> {
        let mut ipl = Txt::<96>::new();
        if let Some(s) = self.ip.filter(|s| s.has_ip) {
            ipl.push("IP ")
                .push(ip_text([s.info[0], s.info[1], s.info[2], s.info[3]]).as_str());
            ipl.push("  GW ")
                .push(ip_text([s.info[8], s.info[9], s.info[10], s.info[11]]).as_str());
            ipl.push("  DNS ")
                .push(ip_text([s.info[12], s.info[13], s.info[14], s.info[15]]).as_str());
        }
        ipl
    }

    /// 새 모양 (시안 `Net.dc.html` 의 오른쪽 카드 "무선 네트워크 고르기")
    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let ready = self.ctl.is_some() && self.st.is_some_and(|s| s.ready);
        let scanning = ready && self.st.is_some_and(|s| s.scanning);
        let saved_view = self.mode == Mode::Saved;
        let sub = if !ready || saved_view {
            ""
        } else if scanning {
            tr(S::NwWifiSearching)
        } else {
            tr(S::NwWifiList)
        };
        // 창 높이는 담는 것만큼: 무선이 없으면 목록 자리는 안내 두 줄, 시간 설정이 없으면 그 구역도 없음
        let count = if saved_view { self.saved.len() } else { self.n };
        self.rows_shown = self.rows_shown.max(count.min(LIST_ROWS));
        let rows = self.rows_shown;
        let list_u = if ready || saved_view {
            rows as u32 * 34
        } else {
            48
        };
        let diag_u = if self.ctl.is_some() { 52 } else { 0 };
        let high = 200 + list_u + diag_u;
        let title = tr(if saved_view {
            S::NwWifiSavedTitle
        } else {
            S::NwWifiTitle
        });
        let fr = card(c, k, 560, high, title, sub, "", &[]);
        // 찾는 중이면 머리 아래 4 점 막대에 호박색 조각이 옮겨 다닌다 (남은 시간은 알 수 없음)
        let by = fr.body_y;
        if scanning {
            rect(c, fr.x + t, by, fr.w - 2 * t, p(4), CHIP);
            let seg = (fr.w - 2 * t) / 4;
            rect(
                c,
                fr.x + t + (self.now / POLL_MS % 4) * seg,
                by,
                seg,
                p(4),
                ACC,
            );
        }
        let (x, w) = (fr.x + p(13), fr.w - p(26));
        let right = x + w - p(12);
        let rh = p(34);
        let top = by + p(4) + p(12);
        let mw = w.saturating_sub(p(32));
        if saved_view {
            if self.saved.is_empty() {
                let s = tr(S::NwWifiSavedNone);
                uifont::draw(c, Face::Regular, x + p(16), top, rh, s, p(14), MUTED, mw);
            }
            for (i, e) in self.saved.iter().enumerate().take(rows) {
                let y = top + i as u32 * rh;
                let sel = i == self.saved_sel;
                if sel {
                    row_bg(c, k, x, y, w, rh);
                }
                let (face, col) = if sel {
                    (Face::Semi, ACC)
                } else {
                    (Face::Regular, INK)
                };
                uifont::draw(c, face, x + p(16), y, rh, e.ssid(), p(14), col, mw);
            }
        } else if !ready {
            wrapped(
                Some(c),
                x + p(16),
                top,
                p(20),
                self.off_text(),
                p(13),
                mw,
                WARNTXT,
            );
        } else if self.n == 0 {
            let s = if scanning {
                tr(S::NwWifiSearchingShort)
            } else {
                tr(S::NwWifiNone)
            };
            uifont::draw(c, Face::Regular, x + p(16), top, rh, s, p(14), MUTED, mw);
        }
        if ready && !saved_view {
            if self.sel < self.scroll {
                self.scroll = self.sel;
            } else if self.sel >= self.scroll + rows {
                self.scroll = self.sel + 1 - rows;
            }
            for (line, i) in (self.scroll..self.n).take(rows).enumerate() {
                let r = self.rows[i];
                let y = top + line as u32 * rh;
                let sel = i == self.sel && self.mode == Mode::List;
                if sel {
                    row_bg(c, k, x, y, w, rh);
                }
                let face = if sel { Face::Semi } else { Face::Regular };
                let col = if sel {
                    ACC
                } else if r.sec == 3 {
                    INK
                } else {
                    FAINT
                };
                // 오른쪽부터: 방식 · 세기 막대 넷 · 채널과 dBm
                let sec = match r.sec {
                    3 => "WPA2",
                    2 => "WPA",
                    1 => "WEP",
                    _ => "open",
                };
                let sw = uifont::width(Face::Regular, sec, p(11));
                uifont::draw(
                    c,
                    Face::Regular,
                    right.saturating_sub(sw),
                    y,
                    rh,
                    sec,
                    p(11),
                    MUTED,
                    p(40),
                );
                let bars = match r.rssi {
                    -55.. => 4,
                    -67..=-56 => 3,
                    -78..=-68 => 2,
                    _ => 1,
                };
                let bx = right.saturating_sub(p(40 + 12 + 22));
                for b in 0..4u32 {
                    let h = p(6 + 3 * b);
                    rect(
                        c,
                        bx + p(6 * b),
                        y + (rh + p(16)) / 2 - h,
                        p(4),
                        h,
                        if b < bars { OK } else { LINE },
                    );
                }
                let mut info = Txt::<32>::new();
                info.push("ch")
                    .num(u64::from(r.chan))
                    .push("  -")
                    .num(u64::from(r.rssi.unsigned_abs()))
                    .push(" dBm");
                let iw = uifont::width(Face::Mono, info.as_str(), p(11));
                let ix = bx.saturating_sub(p(12) + iw);
                uifont::draw(c, Face::Mono, ix, y, rh, info.as_str(), p(11), MUTED, iw);
                let tag = self.saved.pass_of(r.name()).map(|_| tr(S::NwWifiTag));
                let tw = tag.map_or(0, |t| uifont::width(Face::Regular, t, p(11)) + p(10));
                let max = ix.saturating_sub(x + p(28) + tw);
                uifont::draw(c, face, x + p(16), y, rh, r.name(), p(14), col, max);
                if let Some(t) = tag {
                    let nw = uifont::width(face, r.name(), p(14)).min(max);
                    let tx = x + p(26) + nw;
                    uifont::draw(c, Face::Regular, tx, y, rh, t, p(11), OK, tw);
                }
            }
        }
        let mut y = top + p(list_u) + p(6);
        rect(c, x, y, w, t, LINE);
        y += p(8);
        let (lx, vx) = (x + p(16), x + p(110));
        let vmax = right.saturating_sub(vx);
        let sh = p(26);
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
        if self.mode == Mode::Pass {
            let bh = sh + p(4);
            boxed(c, x, y, w, bh, p(8), t, ACC, DARK);
            // 오른쪽 끝: 눈, 그 왼쪽: 대·소문자 표시
            let (ew, eh) = (p(40), bh.saturating_sub(p(6)));
            let ex = (x + w).saturating_sub(ew + p(4));
            let ey = y + (bh - eh) / 2;
            let (fill, edge) = if self.eye {
                (ACC, ACC)
            } else {
                (CHIP, LINE)
            };
            boxed(c, ex, ey, ew, eh, p(6), t, edge, fill);
            let ink = if self.eye { DARK } else { INK };
            eye_icon(c, ex + ew / 2, ey + eh / 2, p(22), p(12), p(2).max(1), ink);
            if self.show {
                // 보이는 중 = 눈에 빗금
                let (n, th) = (p(16), p(2).max(1));
                let (sx, sy) = (ex + (ew - n) / 2, ey + eh.saturating_sub(n) / 2);
                for i in 0..n {
                    rect(c, sx + i, (sy + n).saturating_sub(i + 1), th, th, WARNTXT);
                }
            }
            let case = tr(if self.upper {
                S::NwWifiCaseUpper
            } else {
                S::NwWifiCaseLower
            });
            let tw = uifont::width(Face::Regular, case, p(12));
            let cw = tw + p(16);
            let cx = ex.saturating_sub(cw + p(8));
            let edge = if self.upper { WARNTXT } else { LINE };
            boxed(c, cx, ey, cw, eh, p(6), t, edge, CHIP);
            uifont::draw(c, Face::Regular, cx + p(8), ey, eh, case, p(12), INK, tw);
            let mut s = Txt::<160>::new();
            s.push(core::str::from_utf8(&self.ssid[..self.ssid_len]).unwrap_or("?"))
                .push("   ")
                .push(tr(S::NwWifiPassword));
            let avail = cx.saturating_sub(lx + p(8));
            let head = uifont::width(Face::Mono, s.as_str(), p(13));
            let one = uifont::width(Face::Mono, "*", p(13)).max(1);
            // 길면 끝(방금 친 글자)이 보이게 앞을 자른다
            let room = (avail.saturating_sub(head) / one).saturating_sub(1) as usize;
            self.push_pw(&mut s, room);
            uifont::draw(c, Face::Mono, lx, y, bh, s.as_str(), p(13), WARNTXT, avail);
            y += bh;
        } else {
            let mut s = Txt::<96>::new();
            s.push(tr(if self.on { S::NwWiredOn } else { S::NwWiredOff }))
                .push(" / ")
                .push(if ready || self.ctl.is_some() {
                    self.status_text()
                } else {
                    tr(S::NwStOff)
                });
            kv(
                c,
                y,
                tr(S::NwStatus),
                s.as_str(),
                if self.st.is_some_and(|s| s.step == 4) && self.on {
                    OK
                } else {
                    WARNTXT
                },
            );
            y += sh;
        }
        // 주소 셋이 한 줄에 들어가게 값을 왼쪽으로 당기고 한 점 작게
        uifont::draw(c, Face::Regular, lx, y, sh, "IP", p(13), INK, p(24));
        uifont::draw(
            c,
            Face::Mono,
            vx.saturating_sub(p(60)),
            y,
            sh,
            self.ip_line().as_str(),
            p(11),
            MUTED,
            vmax + p(60),
        );
        y += sh;
        // 무선 칩이 없으면 진단 두 줄은 비므로 내지 않는다
        if self.ctl.is_some() {
            let (mut d, mut n) = (Txt::<120>::new(), Txt::<120>::new());
            self.diag_text(&mut d, &mut n);
            kv(c, y, tr(S::NwDiag), d.as_str(), MUTED);
            y += sh;
            kv(c, y, "", n.as_str(), MUTED);
            y += sh;
        }
        if !self.msg.is_empty() {
            wrapped(
                Some(c),
                lx,
                y + p(2),
                p(17),
                self.msg.as_str(),
                p(12),
                mw,
                if self.err { BADTXT } else { OK },
            );
        }
        let line = match self.mode {
            Mode::List => tr(S::NwWifiKeysList),
            Mode::Pass => tr(S::NwWifiKeysPass),
            Mode::Busy => tr(S::NwWifiKeysBusy),
            Mode::Saved => tr(S::NwWifiKeysSaved),
        };
        keybar(c, k, fr.x, fr.w, fr.cmd_y, line);
    }

    fn paint(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let lh = f.height + 2;
        let list_rows = LIST_ROWS;
        let saved_view = self.mode == Mode::Saved;
        let want_h = (f.height + 10) + lh * (list_rows as u32 + 1) + 10 + lh * 5 + f.height + 18;
        let title = tr(if saved_view {
            S::NwWifiSavedTitle
        } else {
            S::NwWifiTitle
        });
        let (x, y, w, hh) = frame(c, f, sc, 760, want_h, title);
        let inner = w / sc - 24;
        let mut ly = y + (f.height + 10) * sc;
        let ready = self.ctl.is_some() && self.st.is_some_and(|s| s.ready);
        let head = if saved_view {
            if self.saved.is_empty() {
                tr(S::NwWifiSavedNone)
            } else {
                ""
            }
        } else if !ready {
            self.off_text()
        } else if self.st.is_some_and(|s| s.scanning) {
            tr(S::NwWifiSearching)
        } else {
            tr(S::NwWifiList)
        };
        c.text_s(f, x + 14 * sc, ly, fit(f, head, inner), HELP, None, sc);
        ly += lh * sc;
        if saved_view {
            for (i, e) in self.saved.iter().enumerate().take(list_rows) {
                let yy = ly + (i as u32) * lh * sc;
                let on = i == self.saved_sel;
                if on {
                    c.fill_rect(x + 8 * sc, yy, w - 16 * sc, f.height * sc, SEL_BG);
                }
                let col = if on { SEL_TEXT } else { TEXT };
                c.text_s(f, x + 14 * sc, yy, fit(f, e.ssid(), inner), col, None, sc);
            }
        } else if ready {
            if self.n == 0 {
                let t = if self.st.is_some_and(|s| s.scanning) {
                    tr(S::NwWifiSearchingShort)
                } else {
                    tr(S::NwWifiNone)
                };
                c.text_s(
                    f,
                    x + 18 * sc,
                    ly + 6 * sc,
                    fit(f, t, inner),
                    HELP,
                    None,
                    sc,
                );
            }
            if self.sel < self.scroll {
                self.scroll = self.sel;
            } else if self.sel >= self.scroll + list_rows {
                self.scroll = self.sel + 1 - list_rows;
            }
            for k in 0..list_rows {
                let i = self.scroll + k;
                let yy = ly + (k as u32) * lh * sc;
                if i >= self.n {
                    break;
                }
                let r = self.rows[i];
                let on = i == self.sel && self.mode == Mode::List;
                if on {
                    c.fill_rect(x + 8 * sc, yy, w - 16 * sc, f.height * sc, SEL_BG);
                }
                let col = if on {
                    SEL_TEXT
                } else if r.sec == 3 {
                    TEXT
                } else {
                    HELP
                };
                let mut t = Txt::<96>::new();
                t.push(r.name())
                    .push("  ch")
                    .num(u64::from(r.chan))
                    .push("  ");
                let dbm = u64::from(r.rssi.unsigned_abs());
                t.push("-").num(dbm).push(" dBm  ").push(match r.sec {
                    3 => "WPA2",
                    2 => "WPA",
                    1 => "WEP",
                    _ => "open",
                });
                if self.saved.pass_of(r.name()).is_some() {
                    t.push("  (").push(tr(S::NwWifiTag)).push(")");
                }
                c.text_s(f, x + 14 * sc, yy, fit(f, t.as_str(), inner), col, None, sc);
            }
        }
        ly += (list_rows as u32) * lh * sc + 6 * sc;
        c.fill_rect(x + 8 * sc, ly, w - 16 * sc, sc, HELP);
        ly += 4 * sc;
        let vx = x + w * 22 / 100;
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
        if self.mode == Mode::Pass {
            let mut t = Txt::<96>::new();
            t.push(core::str::from_utf8(&self.ssid[..self.ssid_len]).unwrap_or("?"))
                .push("   ")
                .push(tr(S::NwWifiPassword));
            self.push_pw(&mut t, 32);
            t.push("   [")
                .push(tr(if self.upper {
                    S::NwWifiCaseUpper
                } else {
                    S::NwWifiCaseLower
                }))
                .push(if self.eye { "]  >(o)<" } else { "]   (o) " });
            c.text_s(
                f,
                x + 14 * sc,
                ly,
                fit(f, t.as_str(), inner),
                NOTE,
                None,
                sc,
            );
        } else {
            let mut stt = Txt::<96>::new();
            stt.push(tr(if self.on { S::NwWiredOn } else { S::NwWiredOff }))
                .push(" / ")
                .push(if ready || self.ctl.is_some() {
                    self.status_text()
                } else {
                    tr(S::NwStOff)
                });
            kv(
                c,
                ly,
                tr(S::NwStatus),
                stt.as_str(),
                if self.st.is_some_and(|s| s.step == 4) && self.on {
                    NOTE
                } else {
                    TEXT
                },
            );
        }
        ly += lh * sc;
        // IP 줄
        let ipl = self.ip_line();
        kv(c, ly, "IP", ipl.as_str(), TEXT);
        ly += lh * sc;
        // 진단 줄: 칩 · MAC · 단계 · 실패 코드 · 프레임 수
        let (mut d, mut n) = (Txt::<120>::new(), Txt::<120>::new());
        self.diag_text(&mut d, &mut n);
        if !n.is_empty() {
            d.push("  ").push(n.as_str());
        }
        kv(c, ly, tr(S::NwDiag), d.as_str(), HELP);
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
        let keys = match self.mode {
            Mode::List => tr(S::NwWifiKeysList),
            Mode::Pass => tr(S::NwWifiKeysPass),
            Mode::Busy => tr(S::NwWifiKeysBusy),
            Mode::Saved => tr(S::NwWifiKeysSaved),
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

impl ToolWin for WifiWin<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::NET
    }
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

    fn mods(&mut self, m: u8) {
        self.shift = m & 0x03 != 0;
    }
}

// ---------------------------------------------------------------- 시작할 때 자동 접속

/// 주변 찾기가 안 끝날 때 포기하는 시간 (ms). RTL8822CE 는 한 번 찾는 데 20~25 초라 넉넉히 둔다
const SCAN_STUCK_MS: u32 = 60_000;
/// 이만큼 찾았으면(모든 채널을 두 바퀴) 끝나기를 기다리지 않고 보이는 곳으로 간다
const SCAN_SETTLE_MS: u32 = 7_000;

/// 저장한 공유기에 자동으로 접속한다 — 접속에 실패하면 30 초 뒤에 다시(최대 3 번). 틱마다 `step` 을 부른다.
/// 고르는 법 (마스터님 결정 2026-12-08, 윈도우처럼): **여기서 보이는 저장한 곳 중 가장 나중에 저장한 곳**. 신호 세기는 보지 않는다.
/// 하나도 안 보이면 아무 데도 접속하지 않고 30 초 뒤에 다시 찾는다 (횟수에 안 셈).
pub struct WifiAuto {
    tried: u8,
    next: u32,
    last: u32,
    /// 주변 찾기를 부탁한 때 (0 = 아직)
    scan_at: u32,
    /// 마지막으로 접속을 요청한 이름 (부팅 안내 화면에 보임)
    picked: Txt<33>,
    /// 본 스위치 끄기 횟수
    offs: u32,
    /// 껐다 켬: 찾지 않고 쓰던 곳으로 바로
    again: bool,
}

impl WifiAuto {
    pub const fn new() -> Self {
        Self {
            tried: 0,
            next: 0,
            last: 0,
            scan_at: 0,
            picked: Txt::new(),
            offs: 0,
            again: false,
        }
    }

    /// 스위치를 끈 횟수를 알려 준다. 늘었으면 처음으로 돌리되, 켜면 쓰던 곳으로 바로 (윈도우처럼)
    pub fn note_offs(&mut self, offs: u32) {
        if offs != self.offs {
            let picked = self.picked;
            *self = Self::new();
            (self.picked, self.offs) = (picked, offs);
            self.again = !picked.as_str().is_empty();
        }
    }

    /// `ssid`·`pass` 가 있고 칩이 쓸 수 있으며 아무 접속도 진행 중이 아니면 접속을 요청한다. 요청했으면 `true`
    pub fn step(
        &mut self,
        ctl: &mut dyn WifiCtl,
        ssid: Option<&str>,
        pass: Option<&str>,
        saved: &SavedNets,
        now: u32,
    ) -> bool {
        let (Some(ssid), Some(pass)) = (ssid, pass) else {
            return false;
        };
        if self.last != 0 && now.wrapping_sub(self.last) < 1000 {
            return false; // 상태 보기는 1 초에 한 번
        }
        self.last = now.max(1);
        if self.tried >= 3 || now.wrapping_sub(self.next) > u32::MAX / 2 {
            return false;
        }
        let Some(st) = ctl.peek() else { return false };
        if !st.ready || !matches!(st.step, 0 | 5 | 6) {
            return false;
        }
        if core::mem::take(&mut self.again) {
            let name = self.picked;
            let known = if name.as_str() == ssid {
                Some(pass)
            } else {
                saved.pass_of(name.as_str())
            };
            if let Some(known) = known {
                self.tried = 1;
                self.next = now.wrapping_add(30_000);
                return ctl.connect(name.as_str().as_bytes(), known.as_bytes());
            }
        }
        // 먼저 주변을 찾는다. 가장 나중 것이 보이면 바로, 다른 저장한 곳은 잠깐 더 본 뒤에
        if self.scan_at == 0 {
            self.scan_at = now.max(1);
            if ctl.scan() {
                return false;
            }
        }
        let done = !st.scanning || now.wrapping_sub(self.scan_at) >= SCAN_STUCK_MS;
        let Some(full) = ctl.status() else { return false }; // 찾은 수는 여기서만 묻는다
        // 보이는 저장한 곳 중 순서가 가장 앞인 것 (0 = 가장 나중에 저장한 `ssid`)
        let mut best: Option<(usize, usize)> = None;
        let mut rows = [WifiRow::EMPTY; MAX_ROWS];
        let got = ctl.aps(usize::from(full.ap_count), &mut rows);
        for r in rows[..got].iter().copied() {
            if r.sec != 3 {
                continue;
            }
            let rank = if r.ssid() == ssid.as_bytes() {
                Some((0, 0))
            } else {
                saved
                    .iter()
                    .position(|e| e.ssid().as_bytes() == r.ssid())
                    .map(|k| (k + 1, k))
            };
            if let Some(c) = rank
                && best.is_none_or(|b| c.0 < b.0)
            {
                best = Some(c);
            }
        }
        let settled = now.wrapping_sub(self.scan_at) >= SCAN_SETTLE_MS;
        if !done && best.is_none_or(|b| b.0 != 0 && !settled) {
            return false;
        }
        let (ssid, pass) = match best {
            Some((0, _)) => (ssid, pass),
            Some((_, k)) if let Some(e) = saved.get(k) => (e.ssid(), e.pass()),
            _ => {
                // 여기에는 저장한 곳이 없음
                self.scan_at = 0;
                self.next = now.wrapping_add(30_000);
                return false;
            }
        };
        self.tried += 1;
        self.next = now.wrapping_add(30_000);
        self.scan_at = 0;
        self.picked = Txt::from(ssid);
        ctl.connect(ssid.as_bytes(), pass.as_bytes())
    }

    /// 마지막으로 접속을 요청한 이름 (아직이면 `None`)
    pub fn picked(&self) -> Option<&str> {
        Some(self.picked.as_str()).filter(|s| !s.is_empty())
    }

    /// 다른 곳(부팅 때 IO 코어의 자동 접속)이 `ssid` 에 접속했다: 이름만 적어 둔다 (다시 하기 횟수는 그대로)
    pub fn adopt(&mut self, ssid: &str) {
        if !ssid.is_empty() {
            self.picked = Txt::from(ssid);
        }
    }

    /// 손으로 `ssid` 에 접속했다 (그 뒤로는 안 건드림)
    pub fn done(&mut self, ssid: &str) {
        self.tried = 3;
        self.picked = Txt::from(ssid);
    }
}

impl Default for WifiAuto {
    fn default() -> Self {
        Self::new()
    }
}

/// 접속 상태가 바뀌면 한 번 알린다 (9.0.23 `net_tick` 의 알림): 연결됨 · 암호 · 못 찾음
#[derive(Default)]
pub struct WifiNotice {
    step: u8,
    last: u32,
}

impl WifiNotice {
    /// 상태 보기는 1 초에 한 번 (기다리지 않음). 알릴 일이 생기면 그 글
    pub fn step(&mut self, ctl: &mut dyn WifiCtl, now: u32) -> Option<S> {
        if self.last != 0 && now.wrapping_sub(self.last) < 1000 {
            return None;
        }
        self.last = now.max(1);
        let st = ctl.peek()?;
        let before = core::mem::replace(&mut self.step, st.step);
        if st.step == before {
            return None;
        }
        match st.step {
            4 => Some(S::NwWifiToastUp),
            5 => Some(S::NwWifiNotFound),
            6 => (st.fail_code == 200).then_some(S::NwWifiWrongPass),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- DRV\ATH10K.INI (9.0.23 `ath10k_main_run`·main 루프)

/// USB 의 `DRV\ATH10K.INI` 내용 (9.0.23: `POWER=1` 이 어디든 있으면 켬, `SSID=`·`PASS=` 는 줄 처음부터 줄 끝까지)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ath10kIni {
    pub power: bool,
    pub ssid: [u8; 40],
    pub ssid_len: usize,
    pub pass: [u8; 72],
    pub pass_len: usize,
}

impl Ath10kIni {
    pub fn ssid(&self) -> Option<&str> {
        (self.ssid_len > 0).then(|| core::str::from_utf8(&self.ssid[..self.ssid_len]).unwrap_or(""))
    }
    pub fn pass(&self) -> Option<&str> {
        (self.pass_len > 0).then(|| core::str::from_utf8(&self.pass[..self.pass_len]).unwrap_or(""))
    }
}

/// `DRV\ATH10K.INI` 를 읽는다 (최대 512 바이트까지 — 9.0.23 과 같음)
pub fn parse_ath10k_ini(b: &[u8]) -> Ath10kIni {
    let b = &b[..b.len().min(511)];
    let mut o = Ath10kIni {
        power: false,
        ssid: [0; 40],
        ssid_len: 0,
        pass: [0; 72],
        pass_len: 0,
    };
    o.power = b.windows(7).any(|w| w == b"POWER=1");
    for line in b.split(|&c| c == b'\r' || c == b'\n') {
        if line.len() > 5 && line.starts_with(b"SSID=") && line.len() - 5 < o.ssid.len() {
            o.ssid_len = line.len() - 5;
            o.ssid[..o.ssid_len].copy_from_slice(&line[5..]);
        }
        if line.len() > 5 && line.starts_with(b"PASS=") && line.len() - 5 < o.pass.len() {
            o.pass_len = line.len() - 5;
            o.pass[..o.pass_len].copy_from_slice(&line[5..]);
        }
    }
    o
}


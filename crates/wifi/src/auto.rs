// made in Kim.T.W. 수정일 : 2026-12-19
//! 부팅 자동 접속 (IO 코어) + 빠른 다시 접속 기억.
//!
//! - [`BootJoin`]: 칩이 켜지자마자(메인 고리를 기다리지 않고) 저장한 공유기에 접속한다. 메인 코어는 상태 사본만 읽는다.
//!   1. 이 PC 에서 지난번 IP 를 준 공유기 기억([`FastAp`])이 있으면 **찾지 않고 바로** 그 BSSID·채널로 인증·결합 ([`WifiLink::connect_direct`]).
//!      `WifiDev` 에는 채널 하나만 찾기·이름 지정 탐색 요청이 없으므로, 인증 요청 자체가 "공유기 있나" 확인이 된다.
//!   2. 답이 없으면(공유기가 옮겨짐·꺼짐) 보통 찾기: 보이는 저장한 곳 중 순서가 가장 앞인 곳 (셸 `WifiAuto` 와 같은 규칙).
//!   3. 그래도 안 되면 손을 뗀다 — 그 뒤 다시 하기(30 초마다)는 셸 `WifiAuto` 가 지금처럼 한다.
//! - 기억 글([`rec_find`]·[`rec_update`]): PC 지문마다 한 줄. **SSID·암호는 적지 않는다** — 어느 저장한 곳인지는
//!   PC 지문을 섞은 SHA-1 앞 4 바이트([`net_tag`])로만 맞춘다.

use crate::dev::{DevState, LinkState, WifiDev, WifiLink};
use crate::dot11::{Ap, SEC_WPA2};

/// 후보 수 (지금 이름 하나 + 저장한 곳 8)
pub const MAX_CANDS: usize = 9;
/// 찾기가 안 끝날 때 포기하는 시간 (ms) — 셸 `WifiAuto::SCAN_STUCK_MS` 와 같음
const SCAN_STUCK_MS: u32 = 60_000;
/// 이만큼 찾았으면 가장 앞이 아닌 저장한 곳으로도 간다 (셸 `SCAN_SETTLE_MS` 와 같음)
const SCAN_SETTLE_MS: u32 = 7_000;
/// 가장 앞 곳을 찾았을 때 찾기가 끝나기를 기다리는 한도 (ms) — `WifiLink` 의 6 초와 같음
const FIRST_WAIT_MS: u32 = 6_000;
/// 바로 가기 전체 한도 (ms) — 결합·악수가 이보다 길면 찾기로
const FAST_MAX_MS: u32 = 15_000;
/// 칩이 켜지기를 기다리는 한도 (ms)
const READY_MAX_MS: u32 = 120_000;

/// 저장한 곳 하나 (이름·암호 — IO 코어 메모리에만, 끝나면 지움)
#[derive(Clone, Copy)]
pub struct Cand {
    ssid: [u8; 32],
    sl: u8,
    pass: [u8; 63],
    pl: u8,
}

impl Cand {
    const EMPTY: Cand = Cand { ssid: [0; 32], sl: 0, pass: [0; 63], pl: 0 };
    fn ssid(&self) -> &[u8] {
        &self.ssid[..usize::from(self.sl)]
    }
    fn pass(&self) -> &[u8] {
        &self.pass[..usize::from(self.pl)]
    }
}

/// 부팅 때 셸이 정해 건네는 것
#[derive(Clone, Copy)]
pub struct Plan {
    /// 자동 접속을 하나 (`NetWifiOn=1` 이고 이름·암호가 있을 때)
    pub auto: bool,
    cands: [Cand; MAX_CANDS],
    n: usize,
    /// 이 PC 에서 지난번 IP 를 준 공유기
    pub fast: Option<FastAp>,
    /// 지난번 바로 가기가 이 공유기에서 안 됐다 (칩이 찾기 없이 결합을 못 함) — 그러면 바로 가기를 건너뜀
    pub fast_bad: bool,
    /// PC 지문 ([`net_tag`] 에 섞음)
    pub salt: [u8; 8],
}

impl Plan {
    pub const fn new(salt: [u8; 8]) -> Self {
        Self { auto: false, cands: [Cand::EMPTY; MAX_CANDS], n: 0, fast: None, fast_bad: false, salt }
    }

    /// 후보를 순서대로 더한다 (앞일수록 먼저). 이름·암호가 WPA2 규칙에 안 맞거나 이미 있으면 건너뜀. 더했으면 `true`
    pub fn push(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        if self.n >= MAX_CANDS || ssid.is_empty() || ssid.len() > 32 || pass.len() < 8 || pass.len() > 63 || self.cands[..self.n].iter().any(|c| c.ssid() == ssid) {
            return false;
        }
        let c = &mut self.cands[self.n];
        c.ssid[..ssid.len()].copy_from_slice(ssid);
        c.sl = ssid.len() as u8;
        c.pass[..pass.len()].copy_from_slice(pass);
        c.pl = pass.len() as u8;
        self.n += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// 이름·암호를 지운다 (지문·기억은 남김)
    pub fn wipe(&mut self) {
        self.cands = [Cand::EMPTY; MAX_CANDS];
        self.n = 0;
    }

    fn rank_of(&self, ssid: &[u8]) -> Option<usize> {
        self.cands[..self.n].iter().position(|c| c.ssid() == ssid)
    }

    fn rank_of_tag(&self, tag: [u8; 4]) -> Option<usize> {
        self.cands[..self.n].iter().position(|c| net_tag(&self.salt, c.ssid()) == tag)
    }
}

/// 저장한 곳 이름의 꼬리표: SHA-1("X86MSX.WIFI.NET" · PC 지문 · 이름) 앞 4 바이트. 이름 자체는 기억 글에 남지 않는다
pub fn net_tag(salt: &[u8; 8], ssid: &[u8]) -> [u8; 4] {
    let mut b = [0u8; 15 + 8 + 32];
    b[..15].copy_from_slice(b"X86MSX.WIFI.NET");
    b[15..23].copy_from_slice(salt);
    let n = ssid.len().min(32);
    b[23..23 + n].copy_from_slice(&ssid[..n]);
    let h = crate::wpa::sha1(&b[..23 + n]);
    [h[0], h[1], h[2], h[3]]
}

/// 지난번 IP 를 준 공유기 (이름 없이 — 꼬리표만)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FastAp {
    pub tag: [u8; 4],
    pub bssid: [u8; 6],
    pub chan: u32,
    pub freq: u32,
    pub cap: u16,
    pub rsn: [u8; 48],
    pub rsn_len: u8,
}

impl FastAp {
    pub fn from_ap(tag: [u8; 4], a: &Ap) -> Self {
        Self { tag, bssid: a.bssid, chan: a.chan, freq: a.freq, cap: a.cap, rsn: a.rsn, rsn_len: a.rsn_len.min(48) }
    }

    /// 접속에 쓸 공유기 칸 (이름은 [`WifiLink::connect_direct`] 가 채움)
    pub fn to_ap(&self) -> Ap {
        let mut a = Ap::EMPTY;
        (a.bssid, a.chan, a.freq, a.cap, a.rsn, a.rsn_len, a.sec) = (self.bssid, self.chan, self.freq, self.cap, self.rsn, self.rsn_len, SEC_WPA2);
        if a.freq == 0 {
            a.freq = crate::dot11::chan_freq(a.chan);
        }
        a
    }

    /// 같은 공유기·같은 채널인가 (기억을 다시 쓸 필요가 있나 볼 때)
    pub fn same_place(&self, o: &FastAp) -> bool {
        self.tag == o.tag && self.bssid == o.bssid && self.chan == o.chan && self.freq == o.freq
    }
}

/// 바로 가기 결과 (기억 글의 `fast=`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastRes {
    /// 해 보지 않음
    None,
    /// 됨
    Ok,
    /// 이 공유기·채널에서 안 됨 (공유기는 그 자리에 있었음 — 칩이 찾기 없이 결합을 못 하는 것으로 봄)
    Fail,
}

/// 부팅 자동 접속 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// 칩이 켜지기를 기다림
    Wait,
    /// 기억한 공유기로 바로
    Fast,
    /// 주변 찾기
    Scan,
    /// 고른 곳에 접속 중 (WifiLink 가 진행)
    Join,
    Done,
}

/// 칩이 켜지자마자 IO 코어에서 하는 자동 접속 (한 번). [`BootJoin::step`] 을 IO 반복마다 부른다 — 기다리지 않는다.
pub struct BootJoin {
    plan: Plan,
    phase: Phase,
    t0: u32,
    /// 칩이 쓸 수 있게 된 때 (ms, 0 = 아직)
    pub ready_at: u32,
    /// 바로 가기를 해 본 공유기와 결과
    tried: Option<(FastAp, bool)>,
    first: Option<u32>,
}

/// 기록 한 줄을 받는 곳
pub type Log<'a> = &'a mut dyn FnMut(core::fmt::Arguments<'_>);

impl BootJoin {
    pub fn new(plan: Plan) -> Self {
        let phase = if plan.auto && !plan.is_empty() { Phase::Wait } else { Phase::Done };
        let mut j = Self { plan, phase, t0: 0, ready_at: 0, tried: None, first: None };
        if phase == Phase::Done {
            j.plan.wipe();
        }
        j
    }

    /// 아직 접속을 맡고 있나 (그동안 창·셸 자동 접속에는 "찾는 중" 으로 보임)
    pub fn busy(&self) -> bool {
        self.phase != Phase::Done
    }

    /// 손으로 접속·끊기를 했다: 손을 뗀다
    pub fn cancel(&mut self) {
        self.phase = Phase::Done;
        self.plan.wipe();
    }

    /// PC 지문 (기억 꼬리표용)
    pub fn salt(&self) -> [u8; 8] {
        self.plan.salt
    }

    /// 이 공유기(지금 IP 를 준 곳)에 대해 바로 가기가 어땠나
    pub fn fast_result(&self, got: &FastAp) -> FastRes {
        match self.tried {
            Some((t, true)) if t.same_place(got) => FastRes::Ok,
            Some((t, false)) if t.same_place(got) => FastRes::Fail,
            _ => FastRes::None,
        }
    }

    fn finish(&mut self) {
        self.phase = Phase::Done;
        self.plan.wipe();
    }

    fn start_scan<D: WifiDev>(&mut self, l: &mut WifiLink<D>, now: u32, log: Log<'_>) {
        if l.dev.scan_start() || l.dev.scanning() {
            (self.phase, self.t0) = (Phase::Scan, now);
        } else {
            log(format_args!("wifi.scan res=fail why=scan_start"));
            self.finish();
        }
    }

    /// 한 걸음 (IO 코어). `on` = 무선 스위치, `now` = ms 시계
    pub fn step<D: WifiDev>(&mut self, l: &mut WifiLink<D>, on: bool, now: u32, log: Log<'_>) {
        if self.phase == Phase::Done || !on {
            return;
        }
        let first = *self.first.get_or_insert(now);
        match self.phase {
            Phase::Wait => match l.dev.state() {
                DevState::Ready => {
                    self.ready_at = now.max(1);
                    let fast = self.plan.fast.filter(|_| !self.plan.fast_bad).and_then(|f| Some((f, self.plan.rank_of_tag(f.tag)?)));
                    log(format_args!("wifi.auto start at={}ms cands={} fast={}{}", now, self.plan.len(), u8::from(fast.is_some()), if self.plan.fast_bad { " (fast skipped: failed here last time)" } else { "" }));
                    if let Some((f, k)) = fast {
                        let c = self.plan.cands[k];
                        if l.connect_direct(c.ssid(), c.pass(), &f.to_ap()) {
                            log(format_args!("wifi.fast try ch={} freq={} rank={}", f.chan, f.freq, k));
                            (self.phase, self.t0) = (Phase::Fast, now);
                            return;
                        }
                        log(format_args!("wifi.fast try ch={} res=skip why=connect", f.chan));
                    }
                    self.start_scan(l, now, log);
                }
                DevState::Failed(_) | DevState::Off => self.finish(),
                DevState::Starting => {
                    if now.wrapping_sub(first) > READY_MAX_MS {
                        self.finish();
                    }
                }
            },
            Phase::Fast => {
                let f = self.plan.fast.unwrap_or(FastAp::from_ap([0; 4], &Ap::EMPTY));
                match l.state() {
                    LinkState::Connected => {
                        log(format_args!("wifi.fast try ch={} res=ok in {} ms", f.chan, now.wrapping_sub(self.t0)));
                        self.tried = Some((f, true));
                        self.finish();
                    }
                    LinkState::Associating | LinkState::Handshake | LinkState::Scanning if now.wrapping_sub(self.t0) <= FAST_MAX_MS => {}
                    st => {
                        log(format_args!("wifi.fast try ch={} res=fail state={:?} in {} ms -> full scan", f.chan, st, now.wrapping_sub(self.t0)));
                        self.tried = Some((f, false));
                        l.disconnect();
                        self.start_scan(l, now, log);
                    }
                }
            }
            Phase::Scan => {
                let waited = now.wrapping_sub(self.t0);
                let done = !l.dev.scanning() || waited >= SCAN_STUCK_MS;
                let mut best: Option<usize> = None;
                for a in l.dev.aps().iter() {
                    if a.sec != SEC_WPA2 {
                        continue;
                    }
                    if let Some(r) = self.plan.rank_of(a.ssid())
                        && best.is_none_or(|b| r < b)
                    {
                        best = Some(r);
                    }
                }
                // 가장 앞 곳이 보이면 찾기가 끝나거나 6 초 지났을 때 (찾는 동안 채널이 돌아 결합이 늦어짐 — WifiLink 와 같은 규칙),
                // 다른 저장한 곳은 7 초 지나서 — 보인 공유기로 바로 결합한다 (다시 찾지 않음)
                let go = done || best.is_some_and(|b| if b == 0 { waited > FIRST_WAIT_MS } else { waited >= SCAN_SETTLE_MS });
                if !go {
                    return;
                }
                let n = l.dev.aps().len();
                let Some(k) = best else {
                    log(format_args!("wifi.scan done in {} ms aps={} res=none (no saved network here - shell retries later)", waited, n));
                    self.finish();
                    return;
                };
                log(format_args!("wifi.scan done in {} ms aps={} pick=rank{}{}", waited, n, k, if done { "" } else { " (scan still running)" }));
                let c = self.plan.cands[k];
                let seen = l.dev.aps().best_for(c.ssid()).copied();
                if seen.is_some_and(|a| l.connect_seen(c.ssid(), c.pass(), &a)) || l.connect(c.ssid(), c.pass()) {
                    (self.phase, self.t0) = (Phase::Join, now);
                } else {
                    self.finish();
                }
            }
            Phase::Join => match l.state() {
                LinkState::Connected => {
                    log(format_args!("wifi.auto joined in {} ms (after scan)", now.wrapping_sub(self.t0)));
                    self.finish();
                }
                LinkState::NotFound | LinkState::Failed(_) | LinkState::Idle => {
                    log(format_args!("wifi.auto join res=fail state={:?} (shell retries later)", l.state()));
                    self.finish();
                }
                _ => {}
            },
            Phase::Done => {}
        }
    }
}

// ---------------------------------------------------------------- 기억 글 (`DRV\WIFIMEM.INI`)
//
// 한 줄 = 한 PC:  `pc=<16 hex> net=<8 hex> bssid=<12 hex> ch=<n> freq=<n> cap=<4 hex> rsn=<hex> fast=<ok|fail|-> ipms=<n> date=<YYYY-MM-DD>`
// `;` 로 시작하는 줄은 설명. 모르는 칸은 무시. 손으로 지워도 된다 (그러면 다음 부팅은 보통 찾기).

/// 기억 글 이름 (`DRV\` 아래)
pub const REC_FILE: &str = "WIFIMEM.INI";
/// 줄 수 한도 (오래된 줄부터 버림)
pub const REC_MAX_LINES: usize = 32;
/// 글 크기 한도
pub const REC_MAX_BYTES: usize = 8 * 1024;

/// 한 줄을 읽은 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecLine {
    pub pc: [u8; 8],
    pub ap: FastAp,
    pub fast: FastRes,
    pub ipms: u32,
}

fn hexval(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn unhex(s: &str, out: &mut [u8]) -> Option<usize> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(2) || b.len() / 2 > out.len() {
        return None;
    }
    for (i, o) in out.iter_mut().enumerate().take(b.len() / 2) {
        *o = hexval(b[2 * i])? << 4 | hexval(b[2 * i + 1])?;
    }
    Some(b.len() / 2)
}

/// 한 줄 읽기 (꼭 있어야 하는 칸: pc·net·bssid·ch)
pub fn rec_parse(line: &str) -> Option<RecLine> {
    let line = line.trim();
    if line.is_empty() || line.starts_with(';') {
        return None;
    }
    let (mut pc, mut tag, mut bssid) = (None, None, None);
    let mut ap = FastAp::from_ap([0; 4], &Ap::EMPTY);
    let (mut fast, mut ipms) = (FastRes::None, 0u32);
    for kv in line.split_ascii_whitespace() {
        let Some((k, v)) = kv.split_once('=') else { continue };
        match k {
            "pc" => {
                let mut b = [0u8; 8];
                pc = (unhex(v, &mut b) == Some(8)).then_some(b);
            }
            "net" => {
                let mut b = [0u8; 4];
                tag = (unhex(v, &mut b) == Some(4)).then_some(b);
            }
            "bssid" => {
                let mut b = [0u8; 6];
                bssid = (unhex(v, &mut b) == Some(6)).then_some(b);
            }
            "ch" => ap.chan = v.parse().ok()?,
            "freq" => ap.freq = v.parse().unwrap_or(0),
            "cap" => ap.cap = u16::from_str_radix(v, 16).unwrap_or(0),
            "rsn" => ap.rsn_len = unhex(v, &mut ap.rsn).unwrap_or(0) as u8,
            "fast" => {
                fast = match v {
                    "ok" => FastRes::Ok,
                    "fail" => FastRes::Fail,
                    _ => FastRes::None,
                }
            }
            "ipms" => ipms = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    (ap.tag, ap.bssid) = (tag?, bssid?);
    if ap.chan == 0 {
        return None;
    }
    Some(RecLine { pc: pc?, ap, fast, ipms })
}

/// 이 PC 의 줄 (여럿이면 마지막)
pub fn rec_find(text: &[u8], pc: [u8; 8]) -> Option<RecLine> {
    let t = core::str::from_utf8(text).ok()?;
    t.lines().filter_map(rec_parse).rfind(|r| r.pc == pc)
}

/// 바이트 칸에 쓰는 글쓰개
struct W<'a> {
    o: &'a mut [u8],
    n: usize,
    full: bool,
}

impl core::fmt::Write for W<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let b = s.as_bytes();
        if self.n + b.len() > self.o.len() {
            self.full = true;
            return Err(core::fmt::Error);
        }
        self.o[self.n..self.n + b.len()].copy_from_slice(b);
        self.n += b.len();
        Ok(())
    }
}

fn put_hex(w: &mut W<'_>, b: &[u8]) -> core::fmt::Result {
    use core::fmt::Write;
    for x in b {
        write!(w, "{x:02x}")?;
    }
    Ok(())
}

/// 이 PC 의 줄을 새 값으로 바꾼다 (다른 PC 줄은 그대로, 이 PC 의 옛 줄은 지움, 넘치면 맨 위 옛 줄부터 버림). `date` = `[연, 월, 일]` (모르면 0).
/// 새 글 길이 (`out` 이 모자라면 `None`)
pub fn rec_update(text: &[u8], r: &RecLine, date: [i32; 3], out: &mut [u8]) -> Option<usize> {
    use core::fmt::Write;
    let t = core::str::from_utf8(text).unwrap_or("");
    let keep = |l: &&str| rec_parse(l).is_some_and(|x| x.pc != r.pc);
    let total = t.lines().filter(keep).count();
    let skip = (total + 1).saturating_sub(REC_MAX_LINES);
    let mut w = W { o: out, n: 0, full: false };
    let _ = w.write_str("; X86MSX Wi-Fi fast reconnect memory (one line per PC; no network names or passwords). Delete freely.\r\n");
    for l in t.lines().filter(keep).skip(skip) {
        let _ = write!(w, "{}\r\n", l.trim());
    }
    let _ = w.write_str("pc=");
    let _ = put_hex(&mut w, &r.pc);
    let _ = w.write_str(" net=");
    let _ = put_hex(&mut w, &r.ap.tag);
    let _ = w.write_str(" bssid=");
    let _ = put_hex(&mut w, &r.ap.bssid);
    let _ = write!(w, " ch={} freq={} cap={:04x} rsn=", r.ap.chan, r.ap.freq, r.ap.cap);
    let _ = put_hex(&mut w, &r.ap.rsn[..usize::from(r.ap.rsn_len.min(48))]);
    let f = match r.fast {
        FastRes::Ok => "ok",
        FastRes::Fail => "fail",
        FastRes::None => "-",
    };
    let _ = write!(w, " fast={} ipms={} date={:04}-{:02}-{:02}\r\n", f, r.ipms, date[0], date[1], date[2]);
    (!w.full && w.n <= REC_MAX_BYTES).then_some(w.n)
}


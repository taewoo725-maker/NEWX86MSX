// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선랜(WIFI 종류) 전용 부분: 드라이버 함수 표 → `wifi::dev::WifiDev` 바꾸개 [`BlockDev`] 와 지킴이 [`Watch`].
//! (나머지 — 폴더 찾기·BLOCK.INI·지문 잠금·PE 올리기·PC 기억·시도 표시·대신 고르기 — 는 종류와 상관없는 공통 부분이다)
//!
//! `BlockDev` 를 `WifiLink` 가 그대로 쓴다 — 스캔·결합·WPA2·IP·창은 지금과 같고, 칩을 만지는 일만 블록 안에서 한다.

use drvabi::{AS_DONE, AS_FAILED, AS_WORKING, ApC, DEV_FAILED, DEV_OFF, DEV_READY, DEV_STARTING, DrvApi, DrvFiles, HostApi, KeyC, unpack};
use wifi::dev::{AssocState, DevState, KeyInfo, LinkState, WifiDev};
use wifi::dot11::{Ap, ApList};

pub fn dev_state(v: u64) -> DevState {
    match unpack(v) {
        (DEV_OFF, _) => DevState::Off,
        (DEV_STARTING, _) => DevState::Starting,
        (DEV_READY, _) => DevState::Ready,
        (DEV_FAILED, c) => DevState::Failed(c),
        (_, c) => DevState::Failed(c.max(1)),
    }
}

pub fn ap_to_c(a: &Ap) -> ApC {
    ApC { ssid: a.ssid, ssid_len: a.ssid_len, bssid: a.bssid, chan: a.chan, freq: a.freq, rssi: a.rssi, cap: a.cap, sec: a.sec, rsn_len: a.rsn_len, rsn: a.rsn }
}

pub fn ap_from_c(c: &ApC) -> Ap {
    Ap { ssid: c.ssid, ssid_len: c.ssid_len.min(32), bssid: c.bssid, chan: c.chan, freq: c.freq, rssi: c.rssi, sec: c.sec, cap: c.cap, rsn: c.rsn, rsn_len: c.rsn_len.min(48) }
}

pub fn link_pack(s: LinkState) -> u64 {
    use drvabi::*;
    match s {
        LinkState::Idle => pack(LS_IDLE, 0),
        LinkState::Scanning => pack(LS_SCANNING, 0),
        LinkState::Associating => pack(LS_ASSOCIATING, 0),
        LinkState::Handshake => pack(LS_HANDSHAKE, 0),
        LinkState::Connected => pack(LS_CONNECTED, 0),
        LinkState::NotFound => pack(LS_NOTFOUND, 0),
        LinkState::Failed(c) => pack(LS_FAILED, c),
    }
}

/// 블록 드라이버를 `WifiDev` 로
pub struct BlockDev {
    api: &'static DrvApi,
    name: &'static str,
    /// 드라이버의 공유기 목록을 옮겨 둔 것 (`aps()` 가 빌려줄 곳)
    aps: ApList,
    ap_n: u32,
    ap_at: u32,
}

impl BlockDev {
    pub fn new(api: &'static DrvApi, name: &'static str) -> Self {
        Self { api, name, aps: ApList::new(), ap_n: 0, ap_at: 0 }
    }

    pub fn api(&self) -> &'static DrvApi {
        self.api
    }

    /// 호스트 표·자료 파일을 건넨다 (둘 다 프로그램 끝까지 살아 있어야 함). 0 = 됨
    pub fn open(&mut self, host: *const HostApi, files: *const DrvFiles) -> i32 {
        (self.api.open)(host, files)
    }

    pub fn set_opt(&mut self, id: u32, val: u32) -> u32 {
        (self.api.set_opt)(id, val)
    }

    /// 막고 끝까지 켠다 (부팅 때 메인 코어)
    pub fn start(&mut self) -> DevState {
        dev_state((self.api.start)())
    }

    pub fn power_off(&mut self) {
        (self.api.power_off)()
    }

    fn refresh(&mut self, now: u32) {
        let n = (self.api.ap_count)();
        // 수가 바뀌었거나 찾는 중 0.1 초·평소 0.5 초마다만 옮긴다 (IO 코어 걸음마다 48 칸을 옮기지 않게)
        let gap = if self.scanning() { 100 } else { 500 };
        if n == self.ap_n && now.wrapping_sub(self.ap_at) < gap {
            return;
        }
        (self.ap_n, self.ap_at) = (n, now);
        self.aps.clear();
        let mut c = ApC::EMPTY;
        for i in 0..n {
            if (self.api.ap_get)(i, &mut c) != 0 {
                self.aps.add(&ap_from_c(&c));
            }
        }
    }
}

impl WifiDev for BlockDev {
    fn name(&self) -> &'static str {
        self.name
    }
    fn mac(&self) -> [u8; 6] {
        let mut m = [0u8; 6];
        (self.api.mac)(m.as_mut_ptr());
        m
    }
    fn poll(&mut self, now: u32) {
        (self.api.poll)(now);
        self.refresh(now);
    }
    fn state(&self) -> DevState {
        dev_state((self.api.state)())
    }
    fn scan_start(&mut self) -> bool {
        let ok = (self.api.scan_start)() != 0;
        if ok {
            self.aps.clear();
            self.ap_n = 0;
        }
        ok
    }
    fn scanning(&self) -> bool {
        (self.api.scanning)() != 0
    }
    fn aps(&self) -> &ApList {
        &self.aps
    }
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        let c = ap_to_c(ap);
        (self.api.assoc_start)(&c, ssid.as_ptr(), ssid.len()) != 0
    }
    fn assoc_state(&self) -> AssocState {
        match unpack((self.api.assoc_state)()) {
            (AS_WORKING, _) => AssocState::Working,
            (AS_DONE, _) => AssocState::Done,
            (AS_FAILED, c) => AssocState::Failed(c),
            _ => AssocState::Idle,
        }
    }
    fn install_key(&mut self, k: &KeyInfo) -> bool {
        let c = KeyC { pairwise: u8::from(k.pairwise), idx: k.idx, len: k.len, cipher_ccmp: u8::from(k.cipher_ccmp), peer: k.peer, _pad: [0; 2], key: k.key };
        (self.api.install_key)(&c) != 0
    }
    fn port_open(&mut self, open: bool) {
        (self.api.port_open)(u32::from(open))
    }
    fn disassoc(&mut self) {
        (self.api.disassoc)()
    }
    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        (self.api.tx_eth)(eth.as_ptr(), eth.len()) != 0
    }
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        (self.api.rx_eth)(buf.as_mut_ptr(), buf.len()).min(buf.len())
    }
    fn link_lost(&self) -> bool {
        (self.api.link_lost)() != 0
    }
    fn link_note(&mut self, st: LinkState, ap: &Ap) {
        let c = ap_to_c(ap);
        (self.api.link_note)(link_pack(st), &c)
    }
}

// ---------------------------------------------------------------- 지킴이 (IO 코어, 걸음마다)
/// 지킴이가 내린 결론 (한 번만)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// IP 를 받았다 → 이 PC 에 "됨" 으로 기억
    Good,
    /// 칩이 실패 상태가 됐다
    DevFailed,
    /// 켠 뒤 오래(찾기를 끝낸 뒤에도) 공유기를 하나도 못 봤다 — 받기 길이 고장
    NoAps,
    /// 연결은 됐는데 IP 를 시간 안에 못 받았다 — 데이터 길이 고장
    NoIp,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Good => "good",
            Verdict::DevFailed => "dev_failed",
            Verdict::NoAps => "no_aps",
            Verdict::NoIp => "no_ip",
        }
    }
}

/// 연결 뒤 IP 를 기다리는 한도 (ms)
pub const NO_IP_MS: u32 = 90_000;
/// 켠 뒤 공유기를 하나도 못 보는 한도 (ms, 찾기를 한 번 이상 끝냈을 때만)
pub const NO_APS_MS: u32 = 120_000;

/// 블록 드라이버를 지켜본다. 암호가 틀렸거나 공유기가 없는 것은 드라이버 잘못이 아니므로 실패로 치지 않는다.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watch {
    t0: Option<u32>,
    conn_at: Option<u32>,
    scans_done: u32,
    was_scanning: bool,
    seen_ap: bool,
    done: bool,
}

impl Watch {
    /// 한 걸음. 결론이 나면(한 번만) 돌려준다.
    pub fn step(&mut self, now: u32, dev: DevState, link: LinkState, scanning: bool, ap_count: usize, has_ip: bool) -> Option<Verdict> {
        if self.done {
            return None;
        }
        let t0 = *self.t0.get_or_insert(now);
        if ap_count > 0 {
            self.seen_ap = true;
        }
        if self.was_scanning && !scanning {
            self.scans_done += 1;
        }
        self.was_scanning = scanning;
        let v = if matches!(dev, DevState::Failed(_)) {
            Some(Verdict::DevFailed)
        } else if link == LinkState::Connected && has_ip {
            Some(Verdict::Good)
        } else if link == LinkState::Connected {
            let c = *self.conn_at.get_or_insert(now);
            (now.wrapping_sub(c) > NO_IP_MS).then_some(Verdict::NoIp)
        } else {
            self.conn_at = None;
            (dev == DevState::Ready && !self.seen_ap && self.scans_done > 0 && now.wrapping_sub(t0) > NO_APS_MS).then_some(Verdict::NoAps)
        };
        if v.is_some() {
            self.done = true;
        }
        v
    }
}


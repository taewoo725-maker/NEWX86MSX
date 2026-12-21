// made in Kim.T.W. 수정일 : 2026-12-21
//! 무선 칩 드라이버가 구현하는 [`WifiDev`] 특성과, 그 위에서 접속(스캔 → 인증·결합 → WPA2 4-way → 키 설치)을 이끌고
//! `net::Nic`(smoltcp 가 쓰는 랜카드)로 보이는 [`WifiLink`].
//!
//! **다음 칩(RTL8822CE/8821CE `rtwdet`)을 얹는 방법**: [`WifiDev`] 를 구현한다 — 칩 켜기·펌웨어는 `poll` 이 조금씩(기다리지 않고) 진행하고 `state` 로 알리고,
//! 스캔 결과는 [`crate::dot11::parse_beacon`] 으로 [`ApList`] 에 쌓고, 접속은 `assoc_start`(인증·결합 요청은 [`crate::dot11::build_auth`]·[`crate::dot11::build_assoc`] 로 만든다),
//! 키는 `install_key`, 데이터는 이더넷 프레임 단위(`tx_eth`·`rx_eth`; 칩이 802.11 으로 바꾸는 일은 [`crate::dot11::eth_to_data`]·[`crate::dot11::data_to_eth`])로 주고받는다.
//! 접속 절차·WPA2·IP 연결·창은 모두 공통이라 칩마다 다시 쓸 필요가 없다.

use crate::dot11::{Ap, ApList};
use crate::supp::Supplicant;
use crate::wpa;
use net::Nic;

/// 단계 로그를 받는 곳 (시험판 전용 — 제품판은 [`crate::dnote!`] 가 아무것도 만들지 않는다)
pub trait LogSink {
    fn line(&mut self, a: core::fmt::Arguments<'_>);
}

/// 칩 상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevState {
    /// 꺼짐(켜지 않았다)
    Off,
    /// 켜는 중(리셋·펌웨어·초기화)
    Starting,
    /// 쓸 수 있음
    Ready,
    /// 실패: 실패한 단계 번호(9.0.23 `ath10k_state` 의 음수 부호 뗀 값)
    Failed(i32),
}

/// 칩이 하는 인증·결합 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssocState {
    Idle,
    Working,
    Done,
    /// 실패한 단계 번호
    Failed(i32),
}

/// 칩에 설치할 키
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInfo {
    /// 쌍 키(PTK 의 TK)면 `true`, 그룹 키(GTK)면 `false`
    pub pairwise: bool,
    pub idx: u8,
    pub key: [u8; 32],
    /// 16(CCMP)·32(TKIP)
    pub len: u8,
    /// 쌍 키는 공유기 MAC, 그룹 키는 방송 주소
    pub peer: [u8; 6],
    pub cipher_ccmp: bool,
}

/// 무선 칩 드라이버 특성 — 기다리지 않는다(모든 호출은 곧 돌아온다. 오래 걸리는 일은 `poll` 이 조금씩)
pub trait WifiDev {
    /// 칩 이름 ("Qualcomm QCA9377" …)
    fn name(&self) -> &'static str;
    /// 칩이 알려 준 MAC (켜지기 전에는 0)
    fn mac(&self) -> [u8; 6];
    /// 이벤트 처리·진행. 자주(프레임마다) 부른다. `now` 는 ms 시계.
    fn poll(&mut self, now: u32);
    fn state(&self) -> DevState;
    /// 주변 공유기 찾기를 시작한다 (끝나면 `scanning` 이 `false`)
    fn scan_start(&mut self) -> bool;
    fn scanning(&self) -> bool;
    fn aps(&self) -> &ApList;
    /// 이 공유기에 인증·결합 요청을 보낸다(응답은 `assoc_state` 로)
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool;
    fn assoc_state(&self) -> AssocState;
    fn install_key(&mut self, k: &KeyInfo) -> bool;
    /// 4-way 가 끝나 데이터를 통과시킨다(`true`)/막는다(`false`)
    fn port_open(&mut self, open: bool);
    /// 연결을 끊는다(칩은 켜 둔 채)
    fn disassoc(&mut self);
    /// 이더넷 프레임(머리 14 바이트 + 자료) 보내기. 보냈거나 줄에 올렸으면 `true`
    fn tx_eth(&mut self, eth: &[u8]) -> bool;
    /// 받은 이더넷 프레임(복호됨)을 `buf` 에 넣고 길이를 돌려줌, 0 = 없음
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize;
    /// 연결된 공유기가 끊겼다(해제 프레임을 받았거나 비콘이 오랫동안 안 옴). 접속 계층이 이를 보고 `Failed(FAIL_LINK)` 로 바꾼다. 안 알려 주는 칩은 항상 `false`.
    fn link_lost(&self) -> bool {
        false
    }
    /// 접속 단계가 바뀌었다(시험판 기록용). `ap` = 고른 공유기(고르기 전에는 빈 값)
    fn link_note(&mut self, _st: LinkState, _ap: &Ap) {}
}

/// 접속 진행 단계 (창이 보이는 글에 쓴다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// 아무것도 안 함
    Idle,
    /// 공유기를 찾는 중
    Scanning,
    /// 인증·결합 중
    Associating,
    /// WPA2 4-way 악수 중
    Handshake,
    /// 연결됨(데이터 통과)
    Connected,
    /// 공유기를 못 찾음 (9.0.23 `uefi_wifi_state` 3)
    NotFound,
    /// 접속 실패 (9.0.23 `uefi_wifi_state` 4): 암호가 틀렸거나 결합이 거부됨
    Failed(i32),
}

impl LinkState {
    /// 9.0.23 `uefi_wifi_state()` 와 같은 수: 0 미지정 1 연결 중 2 연결됨 3 공유기 못 찾음 4 접속 실패
    pub fn code(self) -> i32 {
        match self {
            LinkState::Idle => 0,
            LinkState::Scanning | LinkState::Associating | LinkState::Handshake => 1,
            LinkState::Connected => 2,
            LinkState::NotFound => 3,
            LinkState::Failed(_) => 4,
        }
    }
}

/// 스캔 한 번을 기다리는 최대 시간(ms)
const SCAN_MAX_MS: u32 = 20_000;
/// 결합 응답을 기다리는 최대 시간(ms)
const ASSOC_MAX_MS: u32 = 12_000;
/// 찾지 않고 바로 가는 결합을 기다리는 최대 시간(ms) — RTL 칩은 인증 4 번 × 0.6 초·결합 4 번 × 0.8 초 안에 스스로 실패를 알림
const QUICK_ASSOC_MAX_MS: u32 = 6_000;
/// 4-way 악수를 기다리는 최대 시간(ms)
const HANDSHAKE_MAX_MS: u32 = 10_000;
const ETH_EAPOL: [u8; 2] = [0x88, 0x8E];
/// 실패 코드: 결합 실패(칩이 알린 단계 번호 앞에 붙임)
pub const FAIL_ASSOC: i32 = 100;
/// 실패 코드: 4-way 시간 초과(암호 틀림이 가장 흔함)
pub const FAIL_HANDSHAKE: i32 = 200;
/// 실패 코드: 키 설치 실패
pub const FAIL_KEY: i32 = 300;
/// 실패 코드: 칩이 쓸 수 없음
pub const FAIL_DEV: i32 = 400;
/// 실패 코드: 연결이 끊김(해제 프레임·비콘 끊김)
pub const FAIL_LINK: i32 = 500;

/// 접속을 이끄는 공통 계층. 칩 `D` 를 소유하고 `net::Nic` 로 보인다.
/// 한 걸음에 PBKDF2 몇 번 (한 번 ≈ SHA-1 블록 2 개, 실기 약 1 ms/512 번 — 8192 번이 16 걸음에 나뉨)
const PMK_STEP: u32 = 512;
/// PMK 조각 사이 (ms). 16 조각 × 8 ms ≈ 0.13 초 — 공유기 찾기(수 초) 안에 끝난다
const PMK_GAP_MS: u32 = 8;

pub struct WifiLink<D: WifiDev> {
    pub dev: D,
    st: LinkState,
    ssid: [u8; 32],
    ssid_len: usize,
    target: Ap,
    /// 마지막으로 접속에 성공한 공유기: 다시 접속할 때 주변을 찾지 않고 바로 간다
    known: Option<Ap>,
    /// 지금이 그 바로 가기 (실패하면 보통대로 찾는다)
    quick: bool,
    /// 바로 가기가 안 되면 찾지 않고 실패로 끝낸다 (부팅 자동 접속 [`crate::auto`] 이 직접 찾기로 넘어감)
    direct_only: bool,
    supp: Option<Supplicant>,
    /// 암호 → PMK 계산을 찾는 동안 조금씩 해 둔다 (한 번에 하면 MSX 가 ~40 ms 멈춤)
    pmk_job: Option<wpa::PmkJob>,
    pmk: Option<[u8; 32]>,
    /// PMK 조각을 마지막으로 한 때 (ms) — 걸음은 IO 반복마다 여러 번 불리므로 시간으로 띄운다
    pmk_at: u32,
    t0: u32,
    now: u32,
    seed: u64,
    ctr: u32,
    /// 스캔을 시작해 둠(목표 SSID 를 찾으려고)
    scan_requested: bool,
    /// 시험·창 표시용: 마지막으로 받은 EAPOL 수
    pub eapol_rx: u32,
    pub eapol_tx: u32,
    pub rx_frames: u32,
    pub tx_frames: u32,
}

impl<D: WifiDev> WifiLink<D> {
    /// `seed` = 난수의 씨(시계 값 따위)
    pub fn new(dev: D, seed: u64) -> Self {
        Self {
            dev,
            st: LinkState::Idle,
            ssid: [0; 32],
            ssid_len: 0,
            target: Ap::EMPTY,
            known: None,
            quick: false,
            direct_only: false,
            supp: None,
            pmk_job: None,
            pmk: None,
            pmk_at: 0,
            t0: 0,
            now: 0,
            seed,
            ctr: 0,
            scan_requested: false,
            eapol_rx: 0,
            eapol_tx: 0,
            rx_frames: 0,
            tx_frames: 0,
        }
    }

    pub fn state(&self) -> LinkState {
        self.st
    }

    /// 칩을 되돌려 받는다
    pub fn into_dev(self) -> D {
        self.dev
    }

    /// 접속 중인(또는 접속한) 공유기
    pub fn target(&self) -> &Ap {
        &self.target
    }

    pub fn ssid(&self) -> &[u8] {
        &self.ssid[..self.ssid_len]
    }

    /// 접속을 시작한다: 암호로 PMK 를 만들기 시작하고(PBKDF2 4096 회 × 2, 걸음마다 조금씩 — 암호 자체는 남기지 않음) 공유기를 찾아 결합한다. 암호가 비었으면 `false`(열린 공유기는 이 판에서 지원하지 않음 — WPA2 만).
    pub fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        if ssid.is_empty() || ssid.len() > 32 || pass.len() < 8 || pass.len() > 63 {
            return false;
        }
        self.disconnect();
        self.ssid[..ssid.len()].copy_from_slice(ssid);
        self.ssid_len = ssid.len();
        (self.pmk_job, self.pmk) = (Some(wpa::PmkJob::new(pass, ssid)), None);
        self.t0 = self.now;
        self.scan_requested = false;
        self.quick = false;
        self.direct_only = false;
        self.st = LinkState::Scanning;
        true
    }

    /// 기억해 둔 공유기 `ap`(BSSID·채널·RSN)로 **찾지 않고 바로** 인증·결합한다 (다시 켠 뒤 빠른 접속).
    /// 공유기가 답하지 않으면(옮겨짐·꺼짐) 찾기로 넘어가지 않고 `Failed` 로 끝난다 — 부르는 쪽이 보통 찾기를 한다.
    pub fn connect_direct(&mut self, ssid: &[u8], pass: &[u8], ap: &Ap) -> bool {
        self.connect_known(ssid, pass, ap, true)
    }

    /// 방금 찾기에서 본 공유기 `ap` 로 바로 결합한다 (다시 찾지 않음). 안 되면 보통처럼 처음부터 찾는다.
    pub fn connect_seen(&mut self, ssid: &[u8], pass: &[u8], ap: &Ap) -> bool {
        self.connect_known(ssid, pass, ap, false)
    }

    fn connect_known(&mut self, ssid: &[u8], pass: &[u8], ap: &Ap, direct_only: bool) -> bool {
        if ap.sec != crate::dot11::SEC_WPA2 || !self.connect(ssid, pass) {
            return false;
        }
        let mut a = *ap;
        a.ssid = [0; 33];
        a.ssid[..ssid.len()].copy_from_slice(ssid);
        a.ssid_len = ssid.len() as u8;
        (self.known, self.direct_only) = (Some(a), direct_only);
        true
    }

    /// 끊는다(칩은 켜 둠)
    pub fn disconnect(&mut self) {
        if self.st != LinkState::Idle {
            self.dev.port_open(false);
            self.dev.disassoc();
        }
        self.supp = None;
        self.st = LinkState::Idle;
        self.scan_requested = false;
        self.direct_only = false;
    }

    fn nonce(&mut self) -> [u8; 32] {
        let mut seed = [0u8; 32];
        seed[..8].copy_from_slice(&self.seed.to_le_bytes());
        seed[8..12].copy_from_slice(&self.ctr.to_le_bytes());
        seed[12..16].copy_from_slice(&self.now.to_le_bytes());
        seed[16..22].copy_from_slice(&self.dev.mac());
        seed[22..28].copy_from_slice(&self.target.bssid);
        self.ctr = self.ctr.wrapping_add(1);
        let a = wpa::sha1(&seed);
        seed[0] ^= 0x5C;
        let b = wpa::sha1(&seed);
        let mut n = [0u8; 32];
        n[..20].copy_from_slice(&a);
        n[20..].copy_from_slice(&b[..12]);
        n
    }

    /// 한 걸음: 칩 진행 + 접속 상태 기계. 자주 부른다(프레임마다).
    pub fn step(&mut self, now: u32) {
        self.step_inner(now);
        // 결합·4-way·키 설치 중(붙은 뒤 1 초까지)인가 — 진단판이 이 동안 펌웨어 변수 쓰기를 미룬다 ([`CONNECTING`])
        if self.st == LinkState::Connected && CONNECTED_AT.load(core::sync::atomic::Ordering::Relaxed) == 0 {
            CONNECTED_AT.store(now.max(1), core::sync::atomic::Ordering::Relaxed);
        } else if self.st != LinkState::Connected {
            CONNECTED_AT.store(0, core::sync::atomic::Ordering::Relaxed);
        }
        let at = CONNECTED_AT.load(core::sync::atomic::Ordering::Relaxed);
        let busy = matches!(self.st, LinkState::Associating | LinkState::Handshake) || (at != 0 && now.wrapping_sub(at) < 1000);
        CONNECTING.store(busy, core::sync::atomic::Ordering::Relaxed);
    }

    fn step_inner(&mut self, now: u32) {
        self.now = now;
        self.dev.poll(now);
        // 한 조각(~1 ms)은 PMK_GAP_MS 마다 한 번만 (2026-12-18 1217w 그램: 걸음마다 했더니 한 프레임에 다 몰려 `net 16.8 ms`)
        if let Some(j) = self.pmk_job.as_mut()
            && now.wrapping_sub(self.pmk_at) >= PMK_GAP_MS
        {
            self.pmk_at = now;
            if let Some(k) = j.run(PMK_STEP) {
                (self.pmk, self.pmk_job) = (Some(k), None);
            }
        }
        let before = self.st;
        match self.st {
            LinkState::Idle | LinkState::NotFound | LinkState::Failed(_) | LinkState::Connected => {}
            LinkState::Scanning => self.step_scan(),
            LinkState::Associating => self.step_assoc(),
            LinkState::Handshake => self.step_handshake(),
        }
        if self.st == LinkState::Connected && matches!(self.dev.state(), DevState::Failed(_) | DevState::Off) {
            self.st = LinkState::Failed(FAIL_DEV);
        } else if self.st == LinkState::Connected && self.dev.link_lost() {
            self.dev.port_open(false);
            self.st = LinkState::Failed(FAIL_LINK);
        }
        if self.st == LinkState::Connected {
            (self.quick, self.known, self.direct_only) = (false, Some(self.target), false);
        } else if self.quick && self.direct_only && matches!(self.st, LinkState::Failed(_)) {
            // 기억한 공유기로 바로 가기가 안 됨: 찾지 않고 실패로 둔다 (부팅 자동 접속이 찾기로 넘어감)
            (self.quick, self.known, self.supp, self.direct_only) = (false, None, None, false);
            self.dev.port_open(false);
            self.dev.disassoc();
        } else if self.quick && matches!(self.st, LinkState::Failed(_)) {
            // 바로 가기가 안 됨(채널·공유기가 바뀜): 처음부터 찾는다
            (self.quick, self.known, self.supp) = (false, None, None);
            self.dev.disassoc();
            (self.scan_requested, self.t0) = (false, self.now);
            self.st = LinkState::Scanning;
        }
        if self.st != before {
            self.dev.link_note(self.st, &self.target);
        }
    }

    fn step_scan(&mut self) {
        let s = self.dev.state();
        if let DevState::Failed(c) = s {
            self.st = LinkState::Failed(FAIL_DEV + c);
            return;
        }
        if s != DevState::Ready {
            if self.now.wrapping_sub(self.t0) > 60_000 {
                self.st = LinkState::Failed(FAIL_DEV);
            }
            return; // 칩이 아직 켜지는 중
        }
        if !self.scan_requested
            && let Some(a) = self.known.filter(|a| a.ssid() == &self.ssid[..self.ssid_len])
        {
            (self.quick, self.target) = (true, a);
            self.begin_assoc();
            return;
        }
        if !self.scan_requested {
            // 이미 찾는 중이면(자동 접속의 주변 찾기) 그 찾기를 그대로 쓴다
            self.scan_requested = self.dev.scan_start() || self.dev.scanning();
            self.t0 = self.now;
            if !self.scan_requested {
                self.st = LinkState::Failed(FAIL_DEV);
            }
            return;
        }
        let mut found = None;
        if let Some(a) = self.dev.aps().best_for(&self.ssid[..self.ssid_len]) {
            found = Some(*a);
        }
        // 찾았으면 스캔이 끝나기를 기다리지 않고 바로 간다(찾는 동안 채널이 돌아 결합이 늦어지므로 끝난 뒤가 낫다 — 끝났거나 6 초 지났을 때)
        let waited = self.now.wrapping_sub(self.t0);
        if let Some(a) = found
            && (!self.dev.scanning() || waited > 6_000)
        {
            self.target = a;
            self.begin_assoc();
            return;
        }
        if !self.dev.scanning() || waited > SCAN_MAX_MS {
            self.st = LinkState::NotFound;
        }
    }

    fn begin_assoc(&mut self) {
        if self.target.sec != crate::dot11::SEC_WPA2 {
            self.st = LinkState::Failed(FAIL_ASSOC + 90); // 이 판은 WPA2-PSK 만
            return;
        }
        let ap = self.target;
        let ssid = self.ssid;
        let sl = self.ssid_len;
        if !self.dev.assoc_start(&ap, &ssid[..sl]) {
            self.st = LinkState::Failed(FAIL_ASSOC);
            return;
        }
        self.t0 = self.now;
        self.st = LinkState::Associating;
    }

    fn step_assoc(&mut self) {
        match self.dev.assoc_state() {
            AssocState::Done => {
                // PMK 가 아직이면(바로 가기로 찾기 없이 왔을 때) 다음 걸음까지 기다린다 — 몇 걸음이면 끝남
                let Some(pmk) = self.pmk else {
                    return;
                };
                let own = crate::dot11::own_rsn_ie(crate::dot11::group_cipher(&self.target.rsn[..usize::from(self.target.rsn_len)]));
                let sn = self.nonce();
                self.supp = Some(Supplicant::new(pmk, self.target.bssid, self.dev.mac(), own, sn));
                self.t0 = self.now;
                self.st = LinkState::Handshake;
            }
            AssocState::Failed(c) => self.st = LinkState::Failed(FAIL_ASSOC + c),
            AssocState::Idle | AssocState::Working => {
                // 부팅 자동 접속의 바로 가기(`direct_only`)만 짧게 — 칩이 답을 못 받으면 오래 기다리지 않고 찾기로.
                // 예전부터 있던 "껐다 켜면 쓰던 곳으로 바로" 는 그대로 12 초 (잘되던 인텔·Qualcomm 칩의 동작을 바꾸지 않음)
                let max = if self.quick && self.direct_only { QUICK_ASSOC_MAX_MS } else { ASSOC_MAX_MS };
                if self.now.wrapping_sub(self.t0) > max {
                    self.st = LinkState::Failed(FAIL_ASSOC);
                }
            }
        }
    }

    fn step_handshake(&mut self) {
        // 받은 프레임은 `rx` 가 처리한다. 여기서는 칩이 받은 프레임을 직접 비워 EAPOL 을 먹는다.
        let mut buf = [0u8; 400];
        for _ in 0..8 {
            let n = self.dev.rx_eth(&mut buf);
            if n == 0 {
                break;
            }
            self.handle_rx(&buf[..n]);
            if self.st != LinkState::Handshake {
                return;
            }
        }
        if self.now.wrapping_sub(self.t0) > HANDSHAKE_MAX_MS {
            self.st = LinkState::Failed(FAIL_HANDSHAKE);
        }
    }

    /// 받은 이더넷 프레임이 EAPOL 이면 처리한다(참 = 먹음)
    fn handle_rx(&mut self, f: &[u8]) -> bool {
        if f.len() < 14 + 4 || f[12..14] != ETH_EAPOL {
            return false;
        }
        self.eapol_rx += 1;
        if self.supp.is_none() {
            return true;
        }
        let mut out = [0u8; 256];
        let st = self.supp.as_mut().map(|s| s.on_eapol(&f[14..], &mut out)).unwrap_or_default();
        if st.reply > 0 {
            let mut fr = [0u8; 14 + 256];
            fr[..6].copy_from_slice(&self.target.bssid);
            fr[6..12].copy_from_slice(&self.dev.mac());
            fr[12..14].copy_from_slice(&ETH_EAPOL);
            fr[14..14 + st.reply].copy_from_slice(&out[..st.reply]);
            if self.dev.tx_eth(&fr[..14 + st.reply]) {
                self.eapol_tx += 1;
            }
        }
        if st.ptk_ready {
            let tk = self.supp.as_ref().map(|s| s.tk()).unwrap_or([0; 16]);
            let mut key = [0u8; 32];
            key[..16].copy_from_slice(&tk);
            let ok = self.dev.install_key(&KeyInfo { pairwise: true, idx: 0, key, len: 16, peer: self.target.bssid, cipher_ccmp: true });
            if !ok {
                self.st = LinkState::Failed(FAIL_KEY);
                return true;
            }
        }
        if let Some(g) = st.gtk {
            let ok = self.dev.install_key(&KeyInfo { pairwise: false, idx: g.idx, key: g.key, len: g.len, peer: [0xFF; 6], cipher_ccmp: g.len == 16 });
            if !ok {
                self.st = LinkState::Failed(FAIL_KEY);
                return true;
            }
        }
        if self.st == LinkState::Handshake && self.supp.as_ref().is_some_and(|s| s.done) {
            self.dev.port_open(true);
            self.st = LinkState::Connected;
        }
        true
    }
}

impl<D: WifiDev> Nic for WifiLink<D> {
    fn mac(&self) -> [u8; 6] {
        self.dev.mac()
    }

    fn link(&mut self) -> bool {
        self.st == LinkState::Connected
    }

    fn tx(&mut self, frame: &[u8]) -> bool {
        if self.st != LinkState::Connected {
            return false;
        }
        let ok = self.dev.tx_eth(frame);
        if ok {
            self.tx_frames += 1;
        }
        ok
    }

    fn rx(&mut self, buf: &mut [u8]) -> usize {
        for _ in 0..8 {
            let n = self.dev.rx_eth(buf);
            if n == 0 {
                return 0;
            }
            let eapol = n >= 14 + 4 && buf[12..14] == ETH_EAPOL;
            if eapol {
                let mut tmp = [0u8; 400];
                let m = n.min(tmp.len());
                tmp[..m].copy_from_slice(&buf[..m]);
                self.handle_rx(&tmp[..m]);
                continue;
            }
            if self.st == LinkState::Connected {
                self.rx_frames += 1;
                return n;
            }
        }
        0
    }
}

/// 무선이 공유기와 붙는 중(결합·4-way·키 설치, 붙은 뒤 1 초까지) — 2026-12-21 IdeaPad: 이때 메인 코어가 펌웨어 변수(UEFI NV)를 쓰면
/// PC 가 저절로 다시 켜지는 것으로 보여(실패 3 번 모두 키 설치 시점의 `kbd.start` 단계 기록), 진단판 단계 기록이 이 동안 변수 쓰기를 미룬다
pub static CONNECTING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static CONNECTED_AT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

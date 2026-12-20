// made in Kim.T.W. 수정일 : 2026-12-20
//! 802.11 프레임 해석과 만들기 — 비콘/프로브 응답에서 공유기 정보를 뽑고(9.0.23 `ath10k.c` `parse_beacon`), 인증·결합 요청을 만들고(`conn_build_auth`·`conn_build_assoc`),
//! 이더넷 프레임과 "네이티브 와이파이"(802.11 데이터 머리 + LLC/SNAP) 사이를 바꾼다. 칩과 무관하므로 호스트에서 시험한다.

/// 공유기 목록의 최대 칸 수 (`ATH_MAX_AP`)
pub const MAX_AP: usize = 48;
/// 보안 종류: 열림
pub const SEC_OPEN: u8 = 0;
/// WEP/암호화(개인정보 보호 비트만 켜짐)
pub const SEC_WEP: u8 = 1;
/// WPA(옛 IE)
pub const SEC_WPA: u8 = 2;
/// WPA2(RSN)
pub const SEC_WPA2: u8 = 3;

/// 찾은 공유기 하나 (`AthAp` + 접속에 쓰는 RSN IE)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ap {
    /// SSID 바이트(UTF-8, 길이는 `ssid_len`)
    pub ssid: [u8; 33],
    pub ssid_len: u8,
    pub bssid: [u8; 6],
    /// DS 채널 번호(없으면 0)
    pub chan: u32,
    /// 받은 주파수 (MHz, 칩이 알려 준 값)
    pub freq: u32,
    /// 대략적인 dBm
    pub rssi: i32,
    /// [`SEC_OPEN`]·[`SEC_WEP`]·[`SEC_WPA`]·[`SEC_WPA2`]
    pub sec: u8,
    /// 비콘의 능력 칸
    pub cap: u16,
    /// 비콘의 RSN IE 전체(머리 포함, 없으면 `rsn_len` 0)
    pub rsn: [u8; 48],
    pub rsn_len: u8,
}

impl Ap {
    pub const EMPTY: Ap = Ap { ssid: [0; 33], ssid_len: 0, bssid: [0; 6], chan: 0, freq: 0, rssi: 0, sec: 0, cap: 0, rsn: [0; 48], rsn_len: 0 };

    pub fn ssid(&self) -> &[u8] {
        &self.ssid[..usize::from(self.ssid_len)]
    }

    /// 화면에 보일 이름 (숨김이면 `(hidden)`)
    pub fn name(&self) -> &str {
        if self.ssid_len == 0 { "(hidden)" } else { core::str::from_utf8(self.ssid()).unwrap_or("(?)") }
    }
}

/// 채널 번호 → 주파수(MHz) (`chan_freq`)
pub fn chan_freq(ch: u32) -> u32 {
    if ch == 14 {
        2484
    } else if ch <= 14 {
        2407 + 5 * ch
    } else {
        5000 + 5 * ch
    }
}

/// 비콘(0x80)·프로브 응답(0x50)에서 공유기 정보를 뽑는다 (`parse_beacon`). `freq`·`rssi` 는 칩이 알려 준 값.
pub fn parse_beacon(f: &[u8], freq: u32, rssi: i32) -> Option<Ap> {
    let n = f.len();
    if n < 36 {
        return None;
    }
    let fc0 = f[0];
    if (fc0 & 0xFC) != 0x80 && (fc0 & 0xFC) != 0x50 {
        return None;
    }
    let mut ap = Ap::EMPTY;
    ap.bssid.copy_from_slice(&f[16..22]);
    ap.cap = u16::from(f[34]) | u16::from(f[35]) << 8;
    let mut sec = if ap.cap & 0x10 != 0 { SEC_WEP } else { SEC_OPEN };
    let (mut wpa2, mut wpa) = (false, false);
    let mut o = 36;
    while o + 2 <= n {
        let (id, l) = (f[o], usize::from(f[o + 1]));
        if o + 2 + l > n {
            break;
        }
        let d = &f[o + 2..o + 2 + l];
        if id == 0 && l <= 32 {
            ap.ssid[..l].copy_from_slice(d);
            ap.ssid_len = l as u8;
        } else if id == 3 && l >= 1 {
            ap.chan = u32::from(d[0]);
        } else if id == 48 {
            wpa2 = true;
            if 2 + l <= ap.rsn.len() {
                ap.rsn[..2 + l].copy_from_slice(&f[o..o + 2 + l]);
                ap.rsn_len = (2 + l) as u8;
            }
        } else if id == 221 && l >= 4 && d[0] == 0x00 && d[1] == 0x50 && d[2] == 0xF2 && d[3] == 1 {
            wpa = true;
        }
        o += 2 + l;
    }
    if wpa2 {
        sec = SEC_WPA2;
    } else if wpa {
        sec = SEC_WPA;
    }
    ap.sec = sec;
    ap.freq = freq;
    ap.rssi = rssi;
    Some(ap)
}

/// 공유기 목록 (`g_ap[]`·`g_scan_n`): 같은 BSSID 는 합친다(더 센 세기, 비어 있지 않은 SSID, 더 높은 보안 종류)
#[derive(Clone)]
pub struct ApList {
    aps: [Ap; MAX_AP],
    n: usize,
}

impl ApList {
    pub const fn new() -> Self {
        Self { aps: [Ap::EMPTY; MAX_AP], n: 0 }
    }
    pub fn clear(&mut self) {
        self.n = 0;
    }
    pub fn len(&self) -> usize {
        self.n
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
    pub fn get(&self, i: usize) -> Option<&Ap> {
        self.aps[..self.n].get(i)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Ap> {
        self.aps[..self.n].iter()
    }
    /// 목록에 넣는다(합치거나 새 칸). 목록이 가득이면 새 것은 버린다.
    pub fn add(&mut self, ap: &Ap) {
        for a in &mut self.aps[..self.n] {
            if a.bssid == ap.bssid {
                if ap.rssi > a.rssi {
                    a.rssi = ap.rssi;
                }
                if ap.ssid_len != 0 {
                    a.ssid = ap.ssid;
                    a.ssid_len = ap.ssid_len;
                }
                // 먼저 받은 프레임에 보안 정보(RSN)가 빠졌어도 나중 것으로 바로잡는다
                if ap.sec > a.sec {
                    (a.sec, a.cap, a.rsn, a.rsn_len) = (ap.sec, ap.cap, ap.rsn, ap.rsn_len);
                }
                return;
            }
        }
        if self.n < MAX_AP {
            self.aps[self.n] = *ap;
            self.n += 1;
        }
    }
    /// SSID 가 같은 칸 중 접속할 수 있는(WPA2) 것을 먼저, 그중 가장 센 것
    pub fn best_for(&self, ssid: &[u8]) -> Option<&Ap> {
        self.iter().filter(|a| a.ssid() == ssid).max_by_key(|a| (a.sec == SEC_WPA2, a.rssi))
    }
}

impl Default for ApList {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- 접속 프레임

fn conn_hdr(o: &mut [u8], fc0: u8, bssid: &[u8; 6], mac: &[u8; 6]) {
    o[..24].fill(0);
    o[0] = fc0;
    o[4..10].copy_from_slice(bssid);
    o[10..16].copy_from_slice(mac);
    o[16..22].copy_from_slice(bssid);
}

/// 열린 시스템 인증 요청(알고리즘 0, 순번 1, 상태 0) = 30 바이트 (`conn_build_auth`)
pub fn build_auth(o: &mut [u8], bssid: &[u8; 6], mac: &[u8; 6]) -> usize {
    conn_hdr(o, 0xB0, bssid, mac);
    o[24..30].copy_from_slice(&[0, 0, 1, 0, 0, 0]);
    30
}

/// 우리가 결합 요청에 넣는 RSN IE (CCMP 개별·PSK, 그룹은 공유기 것) = 22 바이트
pub fn own_rsn_ie(grp: [u8; 4]) -> [u8; 22] {
    let mut r = [0u8; 22];
    r[0] = 48;
    r[1] = 20;
    r[2] = 1;
    r[3] = 0;
    r[4..8].copy_from_slice(&grp);
    r[8] = 1;
    r[9] = 0;
    r[10..14].copy_from_slice(&[0x00, 0x0F, 0xAC, 0x04]);
    r[14] = 1;
    r[15] = 0;
    r[16..20].copy_from_slice(&[0x00, 0x0F, 0xAC, 0x02]);
    r[20] = 0;
    r[21] = 0;
    r
}

/// 공유기 RSN IE 에서 그룹 암호(기본 CCMP) 뽑기 (`conn_build_assoc` 앞부분)
pub fn group_cipher(rsn: &[u8]) -> [u8; 4] {
    let mut grp = [0x00, 0x0F, 0xAC, 0x04];
    if rsn.len() >= 8 && rsn[0] == 48 && rsn[1] >= 6 {
        grp.copy_from_slice(&rsn[4..8]);
    }
    grp
}

/// 결합 요청 (`conn_build_assoc`): 능력·듣기 간격·SSID·지원 속도·(2.4GHz 확장 속도)·RSN. 길이를 돌려준다.
pub fn build_assoc(o: &mut [u8], bssid: &[u8; 6], mac: &[u8; 6], ssid: &[u8], apcap: u16, is5g: bool, ap_rsn: &[u8]) -> usize {
    const R5: [u8; 8] = [0x8C, 0x12, 0x98, 0x24, 0xB0, 0x48, 0x60, 0x6C];
    const R24: [u8; 8] = [0x82, 0x84, 0x8B, 0x96, 0x0C, 0x12, 0x18, 0x24];
    const X24: [u8; 4] = [0x30, 0x48, 0x60, 0x6C];
    conn_hdr(o, 0x00, bssid, mac);
    let mut c = 24;
    let cap = 0x0001u16 | 0x0010 | (apcap & 0x0420); // ESS, 개인정보 보호, 짧은 프리앰블·슬롯은 공유기 따라
    o[c..c + 2].copy_from_slice(&cap.to_le_bytes());
    o[c + 2] = 10; // 듣기 간격 10
    o[c + 3] = 0;
    c += 4;
    o[c] = 0;
    o[c + 1] = ssid.len() as u8;
    o[c + 2..c + 2 + ssid.len()].copy_from_slice(ssid);
    c += 2 + ssid.len();
    o[c] = 1;
    o[c + 1] = 8;
    o[c + 2..c + 10].copy_from_slice(if is5g { &R5 } else { &R24 });
    c += 10;
    if !is5g {
        o[c] = 50;
        o[c + 1] = 4;
        o[c + 2..c + 6].copy_from_slice(&X24);
        c += 6;
    }
    let rsn = own_rsn_ie(group_cipher(ap_rsn));
    o[c..c + 22].copy_from_slice(&rsn);
    c + 22
}

// ---------------------------------------------------------------- 데이터 프레임 ↔ 이더넷

/// 802.11 데이터 프레임 머리 길이(QoS 이면 26, 4 주소면 +6)
pub fn data_hdr_len(f: &[u8]) -> usize {
    let mut n = 24;
    if f[1] & 3 == 3 {
        n += 6;
    }
    if f[0] & 0x80 != 0 {
        n += 2;
    }
    n
}

const LLC_SNAP: [u8; 6] = [0xAA, 0xAA, 0x03, 0x00, 0x00, 0x00];

/// 이더넷 프레임 → 네이티브 와이파이 데이터 프레임(스테이션 → 공유기: ToDS, QoS 없음). 길이를 돌려준다(작으면 0).
/// 머리: FC 0x08 0x01, A1 = BSSID, A2 = 우리 MAC, A3 = 목적지, 그 뒤 LLC/SNAP + 이더 타입 + 자료.
pub fn eth_to_data(eth: &[u8], bssid: &[u8; 6], out: &mut [u8]) -> usize {
    if eth.len() < 14 || out.len() < 24 + 8 + eth.len() - 14 {
        return 0;
    }
    out[..24].fill(0);
    out[0] = 0x08;
    out[1] = 0x01;
    out[4..10].copy_from_slice(bssid);
    out[10..16].copy_from_slice(&eth[6..12]); // 보낸이(우리)
    out[16..22].copy_from_slice(&eth[..6]); // 목적지
    out[24..30].copy_from_slice(&LLC_SNAP);
    out[30..32].copy_from_slice(&eth[12..14]);
    let n = eth.len() - 14;
    out[32..32 + n].copy_from_slice(&eth[14..]);
    32 + n
}

/// 네이티브 와이파이 데이터 프레임(복호된 것) → 이더넷 프레임 (공유기 → 스테이션: FromDS). 길이를 돌려준다(데이터가 아니거나 형식이 틀리면 0).
pub fn data_to_eth(f: &[u8], out: &mut [u8]) -> usize {
    if f.len() < 24 || f[0] & 0x0C != 0x08 {
        return 0;
    }
    let ty_sub = f[0] & 0xF0;
    if ty_sub == 0x40 || ty_sub == 0xC0 {
        return 0; // 널 자료 등 (자료 없음)
    }
    let h = data_hdr_len(f);
    if f.len() < h + 8 {
        return 0;
    }
    let l = &f[h..];
    if l[..6] != LLC_SNAP && !(l[0] == 0xAA && l[1] == 0xAA && l[2] == 3 && l[3] == 0 && l[4] == 0 && l[5] == 0xF8) {
        return 0;
    }
    let (da, sa): (&[u8], &[u8]) = match f[1] & 3 {
        2 => (&f[4..10], &f[16..22]),   // FromDS: A1 = DA, A3 = SA
        1 => (&f[16..22], &f[10..16]),  // ToDS (AP 쪽 — 쓰이지 않음)
        3 => (&f[16..22], &f[24..30]),  // WDS
        _ => (&f[4..10], &f[10..16]),   // IBSS
    };
    let n = f.len() - h - 8;
    if out.len() < 14 + n {
        return 0;
    }
    out[..6].copy_from_slice(da);
    out[6..12].copy_from_slice(sa);
    out[12..14].copy_from_slice(&l[6..8]);
    out[14..14 + n].copy_from_slice(&l[8..8 + n]);
    14 + n
}

// made in Kim.T.W. 수정일 : 2026-12-07
//! WPA2-PSK 신청자(supplicant): 4-way 악수(EAPOL-Key)와 그룹 키 갱신. 칩과 무관한 순수 논리 — 호스트에서 가짜 공유기와 주고받아 시험한다.
//!
//! 흐름(IEEE 802.11i): 메시지 1(공유기: ANonce) → PTK 만들기 → 메시지 2(SNonce·MIC·우리 RSN IE) → 메시지 3(MIC 검사, 암호화된 GTK 풀기) → 메시지 4.
//! 메시지 4 를 보낸 뒤에 PTK 의 TK 를 칩에 설치한다(호출하는 쪽이 `ptk_ready` 를 보고 한다).

use crate::wpa;

/// EAPOL-Key 앞부분 길이(머리 4 + 키 서술자 95)
const KEY_FIXED: usize = 99;
const OFF_INFO: usize = 5;
const OFF_REPLAY: usize = 9;
const OFF_NONCE: usize = 17;
const OFF_MIC: usize = 81;
const OFF_DLEN: usize = 97;

const KI_PAIRWISE: u16 = 1 << 3;
const KI_INSTALL: u16 = 1 << 6;
const KI_ACK: u16 = 1 << 7;
const KI_MIC: u16 = 1 << 8;
const KI_ENCDATA: u16 = 1 << 12;

/// 그룹 키 하나 (키 번호 0~3, 길이 16(CCMP)·32(TKIP))
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gtk {
    pub idx: u8,
    pub key: [u8; 32],
    pub len: u8,
}

/// 한 번 처리한 결과
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// 보낼 EAPOL 프레임 길이(0 = 보낼 것 없음). 프레임은 `on_eapol` 의 `out` 에 있다.
    pub reply: usize,
    /// 이 답을 보낸 뒤 PTK 의 TK 를 설치해야 함(메시지 3 을 받아 메시지 4 를 보냄)
    pub ptk_ready: bool,
    pub gtk: Option<Gtk>,
    /// 잘못된 프레임이라 무시함(이유 코드: 1 형식, 2 MIC, 3 순번, 4 키 풀기, 5 ANonce 바뀜)
    pub error: u8,
}

/// 신청자 상태
pub struct Supplicant {
    pmk: [u8; 32],
    aa: [u8; 6],
    spa: [u8; 6],
    own_rsn: [u8; 22],
    snonce: [u8; 32],
    anonce: [u8; 32],
    ptk: [u8; 48],
    have_ptk: bool,
    replay: u64,
    have_replay: bool,
    /// 4-way 가 끝남(메시지 3 처리함)
    pub done: bool,
}

fn be16(p: &[u8]) -> u16 {
    u16::from(p[0]) << 8 | u16::from(p[1])
}

fn be64(p: &[u8]) -> u64 {
    u64::from_be_bytes([p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])
}

impl Supplicant {
    /// `aa` = 공유기 MAC(BSSID), `spa` = 우리 MAC, `own_rsn` = 결합 요청에 넣은 RSN IE(22 바이트), `snonce` = 우리 난수 32 바이트
    pub fn new(pmk: [u8; 32], aa: [u8; 6], spa: [u8; 6], own_rsn: [u8; 22], snonce: [u8; 32]) -> Self {
        Self { pmk, aa, spa, own_rsn, snonce, anonce: [0; 32], ptk: [0; 48], have_ptk: false, replay: 0, have_replay: false, done: false }
    }

    /// PTK 의 임시 키(TK, 16 바이트) — 칩에 설치할 쌍 키
    pub fn tk(&self) -> [u8; 16] {
        let mut t = [0u8; 16];
        t.copy_from_slice(&self.ptk[32..48]);
        t
    }

    /// EAPOL-Key 응답 틀을 만들고 MIC 를 넣는다. `info` 와 `data`(키 데이터, 보통 비어 있음)로 `out` 에 쓰고 길이를 돌려준다.
    fn build_reply(&self, out: &mut [u8], ver: u8, info: u16, replay: &[u8], nonce: &[u8; 32], data: &[u8]) -> usize {
        let n = KEY_FIXED + data.len();
        out[..n].fill(0);
        out[0] = ver;
        out[1] = 3;
        let body = (n - 4) as u16;
        out[2..4].copy_from_slice(&body.to_be_bytes());
        out[4] = 2; // 키 서술자: RSN
        out[OFF_INFO..OFF_INFO + 2].copy_from_slice(&info.to_be_bytes());
        // 키 길이 0 (wpa_supplicant 도 CCMP 의 응답에서 0)
        out[OFF_REPLAY..OFF_REPLAY + 8].copy_from_slice(&replay[..8]);
        out[OFF_NONCE..OFF_NONCE + 32].copy_from_slice(nonce);
        out[OFF_DLEN..OFF_DLEN + 2].copy_from_slice(&(data.len() as u16).to_be_bytes());
        out[KEY_FIXED..n].copy_from_slice(data);
        let m = wpa::mic(&self.ptk[..16], &out[..n]);
        out[OFF_MIC..OFF_MIC + 16].copy_from_slice(&m);
        n
    }

    fn check_mic(&self, f: &[u8]) -> bool {
        let mut tmp = [0u8; 400];
        if f.len() > tmp.len() {
            return false;
        }
        tmp[..f.len()].copy_from_slice(f);
        tmp[OFF_MIC..OFF_MIC + 16].fill(0);
        let m = wpa::mic(&self.ptk[..16], &tmp[..f.len()]);
        let mut bad = 0u8;
        for i in 0..16 {
            bad |= m[i] ^ f[OFF_MIC + i];
        }
        bad == 0
    }

    /// 공유기가 보낸 EAPOL 프레임(EAPOL 머리부터) 하나를 처리한다. 보낼 답이 있으면 `out` 에 쓴다.
    pub fn on_eapol(&mut self, f: &[u8], out: &mut [u8; 256]) -> Step {
        let mut st = Step::default();
        if f.len() < KEY_FIXED || f[1] != 3 || (f[4] != 2 && f[4] != 254) {
            st.error = 1;
            return st;
        }
        let dlen = usize::from(be16(&f[OFF_DLEN..]));
        if KEY_FIXED + dlen > f.len() || usize::from(be16(&f[2..])) + 4 > f.len() {
            st.error = 1;
            return st;
        }
        let info = be16(&f[OFF_INFO..]);
        let replay = be64(&f[OFF_REPLAY..]);
        let ver = f[0];
        if info & KI_ACK == 0 {
            st.error = 1;
            return st;
        }
        if info & KI_PAIRWISE != 0 {
            if info & KI_MIC == 0 {
                // 메시지 1: ANonce 를 받고 PTK 를 만들어 메시지 2 를 보낸다
                self.anonce.copy_from_slice(&f[OFF_NONCE..OFF_NONCE + 32]);
                self.ptk = wpa::ptk(&self.pmk, &self.aa, &self.spa, &self.anonce, &self.snonce);
                self.have_ptk = true;
                self.replay = replay;
                self.have_replay = true;
                self.done = false;
                let rsn = self.own_rsn;
                let sn = self.snonce;
                st.reply = self.build_reply(out, ver, 0x0100 | 0x0002 | KI_PAIRWISE, &f[OFF_REPLAY..], &sn, &rsn);
                return st;
            }
            // 메시지 3
            if !self.have_ptk || info & KI_INSTALL == 0 {
                st.error = 1;
                return st;
            }
            if self.have_replay && replay < self.replay {
                st.error = 3;
                return st;
            }
            if f[OFF_NONCE..OFF_NONCE + 32] != self.anonce {
                st.error = 5;
                return st;
            }
            if !self.check_mic(&f[..KEY_FIXED + dlen]) {
                st.error = 2;
                return st;
            }
            self.replay = replay;
            let mut kd = [0u8; 160];
            let data = &f[KEY_FIXED..KEY_FIXED + dlen];
            let kdn = if info & KI_ENCDATA != 0 {
                if dlen > kd.len() + 8 {
                    st.error = 4;
                    return st;
                }
                let mut kek = [0u8; 16];
                kek.copy_from_slice(&self.ptk[16..32]);
                match wpa::unwrap(&kek, data, &mut kd) {
                    Some(n) => n,
                    None => {
                        st.error = 4;
                        return st;
                    }
                }
            } else {
                let n = dlen.min(kd.len());
                kd[..n].copy_from_slice(&data[..n]);
                n
            };
            st.gtk = find_gtk(&kd[..kdn]);
            let sn = [0u8; 32];
            st.reply = self.build_reply(out, ver, 0x0100 | 0x0200 | 0x0002 | KI_PAIRWISE, &f[OFF_REPLAY..], &sn, &[]);
            st.ptk_ready = true;
            self.done = true;
            return st;
        }
        // 그룹 키 악수 메시지 1: MIC 검사 → GTK 풀기 → 그룹 메시지 2
        if !self.have_ptk || info & KI_MIC == 0 {
            st.error = 1;
            return st;
        }
        if self.have_replay && replay <= self.replay {
            st.error = 3;
            return st;
        }
        if !self.check_mic(&f[..KEY_FIXED + dlen]) {
            st.error = 2;
            return st;
        }
        self.replay = replay;
        let mut kd = [0u8; 160];
        let data = &f[KEY_FIXED..KEY_FIXED + dlen];
        let kdn = if info & KI_ENCDATA != 0 {
            if dlen > kd.len() + 8 {
                st.error = 4;
                return st;
            }
            let mut kek = [0u8; 16];
            kek.copy_from_slice(&self.ptk[16..32]);
            match wpa::unwrap(&kek, data, &mut kd) {
                Some(n) => n,
                None => {
                    st.error = 4;
                    return st;
                }
            }
        } else {
            let n = dlen.min(kd.len());
            kd[..n].copy_from_slice(&data[..n]);
            n
        };
        st.gtk = find_gtk(&kd[..kdn]);
        let sn = [0u8; 32];
        st.reply = self.build_reply(out, ver, 0x0100 | 0x0200 | 0x0002, &f[OFF_REPLAY..], &sn, &[]);
        st
    }
}

/// 키 데이터(풀린 것)에서 GTK KDE(`DD len 00-0F-AC 01 keyid rsvd key…`)를 찾는다
pub fn find_gtk(kd: &[u8]) -> Option<Gtk> {
    let mut o = 0;
    while o + 2 <= kd.len() {
        let (id, l) = (kd[o], usize::from(kd[o + 1]));
        if id == 0xDD && l == 0 && o + 2 >= kd.len() {
            break; // 끝의 채우기(DD 00)
        }
        if o + 2 + l > kd.len() {
            break;
        }
        let d = &kd[o + 2..o + 2 + l];
        if id == 0xDD && l >= 6 + 16 && d[..4] == [0x00, 0x0F, 0xAC, 0x01] {
            let klen = (l - 6).min(32);
            let mut g = Gtk { idx: d[4] & 3, key: [0; 32], len: klen as u8 };
            g.key[..klen].copy_from_slice(&d[6..6 + klen]);
            return Some(g);
        }
        o += 2 + l;
    }
    None
}

// made in Kim.T.W. 수정일 : 2026-12-20
//! 와이파이 쪽 (2·3단계): 스캔(채널마다 짧게 머물며 probe request + 비콘·probe 응답 모으기), 인증·결합 프레임, 결합 알림(H2C), 데이터 길(소프트웨어 CCMP).
//! 접속 절차(WPA2 4-way)는 호스트의 `WifiLink` 가 한다 — 이 블록은 `drvabi` 의 scan/assoc/install_key/tx_eth/rx_eth 로만 이어진다.
//! 흐름은 이미 실기에서 되는 RTL8822CE v2 블록(`rtw.rs`)과 같은 모양이고, 칩 쪽(링·WD·H2C·채널)만 RTL8852BTE 로 바꿨다.
//!
//! **오래 막지 않는다**: `poll` 한 번은 받은 프레임 몇 개와 채널 걸음 하나 정도만 한다.
//! **실기 증명 없음**: 이 파일의 모든 동작은 가짜 칩에서만 시험했다.

use crate::chan::{ChanCtl, CH_MAX, CH_MIN};
use crate::dot11::{self, Ap, ApList};
use crate::h2c;
use crate::io::{Bus, RegIo};
use crate::phy::BbGain;
use crate::txrx::{Dma, Q, RATE_CCK1, RATE_OFDM6, RxInfo, RxStep};
use crate::wpa::{self, Aes128, RxPnWindow};

/// 받은 이더넷 프레임 줄 (칸 수·칸 크기)
pub const RXQ: usize = 16;
pub const RXQ_BYTES: usize = 1536;
/// 받기 복사 칸 (한 버퍼 = 2 KiB 를 넘지 않는다)
pub const SCR: usize = 2048;
/// 스캔: 한 채널에 머무는 시간(ms)·돌아다니는 횟수
pub const SCAN_DWELL_MS: u32 = 110;
pub const SCAN_TAIL_MS: u32 = 60;
pub const SCAN_PASSES: u32 = 3;
/// 연결된 공유기 비콘이 이만큼 안 오면 끊긴 것
pub const BEACON_LOSS_MS: u32 = 10_000;
/// 인증·결합 한 번 기다림(ms)과 되풀이 횟수
const AUTH_WAIT_MS: u32 = 600;
const ASSOC_WAIT_MS: u32 = 800;
const TRIES: u8 = 4;

/// 인증·결합 진행
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cx {
    Idle,
    /// 채널을 맞추는 중
    Chan,
    Auth(u8, u32),
    Assoc(u8, u32),
    /// 결합 알림(H2C)을 펌웨어에 보내는 중 (몇 번째까지 보냈나)
    Join(u8),
    Done,
    Failed(i32),
}

/// 실패 번호 (`AS_FAILED` 로 나감)
pub const CXF_AUTH: i32 = 1;
pub const CXF_ASSOC: i32 = 2;
pub const CXF_H2C: i32 = 3;

pub struct Link {
    pub aps: ApList,
    // 스캔
    pub scan_active: bool,
    scan_pass: u32,
    scan_ch: u8,
    scan_phase: u8,
    scan_wake: u32,
    // 접속
    pub cx: Cx,
    pub tgt: Ap,
    tgt_ssid: [u8; 32],
    tgt_ssid_len: usize,
    listen: bool,
    bcq: bool,
    auth_status: Option<u16>,
    assoc_status: Option<(u16, u16)>,
    deauthed: bool,
    pub port_open: bool,
    pub linked: bool,
    pub lost: bool,
    last_bcn: u32,
    seq: u16,
    tk: Option<Aes128>,
    gtk: Option<Aes128>,
    rx_pn: RxPnWindow,
    gtk_raw: [u8; 16],
    grp_tkip: bool,
    txpn: [u8; 6],
    aid: u32,
    /// 시작할 때 H2C 로 역할을 만들었나 (VifInit 이 부른다)
    pub vif_ready: bool,
    /// 이번 접속에서 전파 교정을 이미 해 본 채널 (실패해도 다시 하지 않음)
    pub rfk_tried: u8,
    // 받은 이더넷 프레임 줄
    rxq: [[u8; RXQ_BYTES]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    scr: [u8; SCR],
    plain: [u8; 1800],
    /// 시험·창 표시용 통계
    pub rx_frames: u32,
    pub rx_beacons: u32,
}

impl Default for Link {
    fn default() -> Self {
        Self::new()
    }
}

impl Link {
    pub const fn new() -> Self {
        Self {
            aps: ApList::new(),
            scan_active: false,
            scan_pass: 0,
            scan_ch: CH_MIN,
            scan_phase: 0,
            scan_wake: 0,
            cx: Cx::Idle,
            tgt: Ap::EMPTY,
            tgt_ssid: [0; 32],
            tgt_ssid_len: 0,
            listen: false,
            bcq: false,
            auth_status: None,
            assoc_status: None,
            deauthed: false,
            port_open: false,
            linked: false,
            lost: false,
            last_bcn: 0,
            seq: 0,
            tk: None,
            gtk: None,
            rx_pn: RxPnWindow::new(),
            gtk_raw: [0; 16],
            grp_tkip: false,
            txpn: [0; 6],
            aid: 0,
            vif_ready: false,
            rfk_tried: 0,
            rxq: [[0; RXQ_BYTES]; RXQ],
            rxq_len: [0; RXQ],
            rxq_head: 0,
            rxq_tail: 0,
            scr: [0; SCR],
            plain: [0; 1800],
            rx_frames: 0,
            rx_beacons: 0,
        }
    }

    pub fn reset_conn(&mut self) {
        self.cx = Cx::Idle;
        self.listen = false;
        self.linked = false;
        self.lost = false;
        self.port_open = false;
        self.tk = None;
        self.gtk = None;
        self.rx_pn.reset();
        self.bcq = false;
        self.grp_tkip = false;
        self.txpn = [0; 6];
        self.rxq_head = 0;
        self.rxq_tail = 0;
        self.auth_status = None;
        self.assoc_status = None;
        self.deauthed = false;
    }

    /// 접속 목표를 정한다
    pub fn assoc_begin(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        if ssid.len() > 32 || ap.chan == 0 || ap.chan > u32::from(CH_MAX) {
            return false;
        }
        self.scan_active = false;
        self.reset_conn();
        self.rfk_tried = 0;
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        self.listen = true;
        self.cx = Cx::Chan;
        true
    }

    pub fn rx_pop(&mut self, buf: &mut [u8]) -> usize {
        if self.rxq_head == self.rxq_tail {
            return 0;
        }
        let n = usize::from(self.rxq_len[self.rxq_tail]).min(buf.len());
        buf[..n].copy_from_slice(&self.rxq[self.rxq_tail][..n]);
        self.rxq_tail = (self.rxq_tail + 1) % RXQ;
        n
    }

    /// 키 설치 (소프트웨어 CCMP 키 풀기)
    pub fn install_key(&mut self, pairwise: bool, ccmp: bool, idx: u8, key: &[u8]) -> bool {
        if key.len() < 16 || self.cx != Cx::Done {
            return false;
        }
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&key[..16]);
        if pairwise {
            if !ccmp {
                return false;
            }
            self.tk = Some(Aes128::new(&raw));
            self.rx_pn.reset_ptk();
            self.txpn = [0; 6];
        } else if ccmp {
            self.gtk = Some(Aes128::new(&raw));
            self.rx_pn.reset_gtk(idx);
            self.grp_tkip = false;
            self.bcq = true;
        } else {
            self.gtk_raw = raw;
            self.gtk = None;
            self.grp_tkip = true;
            self.bcq = true;
        }
        true
    }

    pub fn can_tx_data(&self, eth: &[u8]) -> bool {
        if self.cx != Cx::Done || eth.len() < 14 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
        eapol || (self.port_open && self.tk.is_some())
    }
}

/// 스캔 목록에서 채널이 맞는 칸만 (2.4 GHz 1~13)
fn ch_ok(c: u32) -> bool {
    (u32::from(CH_MIN)..=u32::from(CH_MAX)).contains(&c)
}

/// 이 파일이 하는 일을 한 번에: 받기·스캔·접속을 한 걸음
pub struct Ctx<'x, B: Bus> {
    pub bus: &'x mut B,
    pub dma: &'x mut Dma,
    pub chan: &'x mut ChanCtl,
    pub rfk: &'x mut crate::rfk::Rfk,
    pub gain: &'x BbGain,
    pub link: &'x mut Link,
    pub pci: &'x mut crate::pci::Pci,
    pub h2c_seq: &'x mut u8,
    pub mac: [u8; 6],
}

impl<B: Bus> Ctx<'_, B> {
    /// 한 걸음 (호스트의 `poll` 이 부른다)
    pub fn poll(&mut self, now: u32) {
        self.dma.rpq_drain(self.bus, 4);
        for _ in 0..8 {
            match self.dma.rx_next(self.bus, &mut self.link.scr) {
                RxStep::None => break,
                RxStep::Skipped => {}
                RxStep::Frame(i) => self.rx_frame(now, i),
            }
        }
        if self.chan.busy() {
            self.chan.step(self.bus, self.gain);
            return;
        }
        if self.rfk.busy() {
            // 전파 교정 중에는 프레임을 보내지 않는다 (받기는 위에서 계속). 끝나면 접속 걸음이 이어진다.
            self.rfk.step(self.bus);
            return;
        }
        self.scan_poll(now);
        self.cx_poll(now);
        if self.link.linked && !self.link.lost && now.wrapping_sub(self.link.last_bcn) > BEACON_LOSS_MS {
            crate::dnote!(*self.bus, "RTW89.link res=down why=no_beacon");
            self.link.lost = true;
        }
    }

    /// 받기 거르개: 스캔 중에는 비콘·방송·A1 비교를 풀어 주변 모든 공유기 프레임을 받는다(리눅스 `FIF_BCN_PRBRESP_PROMISC`), 끝나면 기본값
    pub fn set_rx_filter(&mut self, promisc: bool) {
        let mut v = crate::mac_init::RX_FLTR_DEFAULT;
        if promisc {
            v &= !(crate::regs::B_AX_A_BCN_CHK_EN | crate::regs::B_AX_A_BC | crate::regs::B_AX_A_A1_MATCH);
        }
        self.bus.mask32(crate::regs::R_AX_RX_FLTR_OPT, crate::regs::B_AX_RX_FLTR_CFG_MASK, v);
    }

    // ------------------------------------------------------------ H2C
    /// H2C 하나를 FWCMD 링에 올린다. 링이 차면 `false` (다음 걸음에 다시)
    pub fn send_h2c(&mut self, body: &h2c::Body) -> bool {
        let hdr = h2c::pkt_hdr(*self.h2c_seq, body.class, body.func, body.len as u32);
        match self.pci.fwcmd_submit(self.bus, Some(hdr), body.bytes(), false) {
            Ok(()) => {
                *self.h2c_seq = self.h2c_seq.wrapping_add(1);
                true
            }
            Err(_) => false,
        }
    }

    // ------------------------------------------------------------ 받기
    fn rx_frame(&mut self, now: u32, i: RxInfo) {
        self.link.rx_frames += 1;
        if i.crc_err || i.icv_err || i.off + i.len > SCR {
            return;
        }
        let (off, flen) = (i.off, i.len);
        let f0 = self.link.scr[off];
        let ty = (f0 >> 2) & 3;
        let st = (f0 >> 4) & 15;
        let mac = self.mac;
        if ty == 0 && (st == 8 || st == 5) && flen >= 36 {
            // 비콘·프로브 응답: 공유기 목록 (신호 세기는 모름 = −70 dBm)
            let f = &self.link.scr[off..off + flen];
            if st == 8 && self.link.linked && f[16..22] == self.link.tgt.bssid {
                self.link.last_bcn = now;
            }
            self.link.rx_beacons += 1;
            let cur = self.chan.cur;
            let freq = dot11::chan_freq(u32::from(cur));
            if let Some(mut ap) = dot11::parse_beacon(f, freq, -70) {
                if ap.chan == 0 {
                    ap.chan = u32::from(cur);
                }
                if ch_ok(ap.chan) {
                    self.link.aps.add(&ap);
                }
            }
            return;
        }
        if !self.link.listen || (ty == 0 && st == 4) || flen < 24 {
            return;
        }
        let a1 = &self.link.scr[off + 4..off + 10];
        let ok_dest = if a1[0] & 1 != 0 { self.link.bcq } else { a1 == mac };
        if !ok_dest {
            return;
        }
        if ty == 0 {
            // 인증·결합 응답·해제 (이 공유기가 보낸 것만)
            if flen < 26 || self.link.scr[off + 10..off + 16] != self.link.tgt.bssid {
                return;
            }
            let d = &self.link.scr[off..off + flen];
            match f0 {
                0xB0 if flen >= 30 => self.link.auth_status = Some(u16::from(d[28]) | u16::from(d[29]) << 8),
                0x10 if flen >= 30 => {
                    self.link.assoc_status = Some((u16::from(d[26]) | u16::from(d[27]) << 8, (u16::from(d[28]) | u16::from(d[29]) << 8) & 0x3FFF));
                }
                0xC0 | 0xA0 => {
                    self.link.deauthed = true;
                    if self.link.linked {
                        self.link.lost = true;
                    }
                }
                _ => {}
            }
        } else if ty == 2 {
            self.rx_data(off, flen);
        }
    }

    /// 받은 데이터 프레임 → (복호) → 이더넷 프레임으로 줄에 넣는다
    fn rx_data(&mut self, off: usize, flen: usize) {
        let l = &mut *self.link;
        let f = &l.scr[off..off + flen];
        let hl = 24 + if f[0] & 0x80 != 0 { 2 } else { 0 };
        if flen < hl + 8 || f[1] & 3 != 2 || (f[0] >> 4) & 4 != 0 || f[10..16] != l.tgt.bssid {
            return; // 짧음·FromDS 아님·데이터 없음(널)·다른 BSSID
        }
        // 조각 프레임(more-fragments 비트 또는 조각 번호 ≠ 0)은 합치지 못하니 복호 전에 버린다 (잘린 채 위로 올라가지 않게)
        if f[1] & 0x04 != 0 || f[22] & 0x0f != 0 {
            return;
        }
        let body = &f[hl..];
        let protected = f[1] & 0x40 != 0;
        let mc = f[4] & 1 != 0;
        let plen = if protected {
            // 복호 출력 칸(plain)보다 큰 프레임은 복호 전에 버린다 (CCMP 는 머리·MIC 16 바이트, TKIP 은 IV·MIC·ICV 20 바이트가 빠진다)
            if body.len() < 16 || body.len() > l.plain.len() + 16 || (mc && l.grp_tkip && body.len() > l.plain.len() + 8) {
                return;
            }
            if mc {
                if l.grp_tkip {
                    match wpa::tkip_decrypt(&l.gtk_raw, &f[..hl], body, &mut l.plain) {
                        Ok(n) => n,
                        Err(_) => return,
                    }
                } else {
                    let Some(k) = l.gtk.as_ref() else { return };
                    match wpa::ccmp_decrypt(k, &f[..hl], body, &mut l.plain) {
                        Some((n, pn)) => {
                            // 복호(MIC)가 맞은 뒤에만 PN 되풀이를 검사한다
                            if !l.rx_pn.accept_gtk(body[3] >> 6, wpa::rx_tid(f), pn) {
                                return;
                            }
                            n
                        }
                        None => return,
                    }
                }
            } else {
                let Some(k) = l.tk.as_ref() else { return };
                match wpa::ccmp_decrypt(k, &f[..hl], body, &mut l.plain) {
                    Some((n, pn)) => {
                        if !l.rx_pn.accept_ptk(wpa::rx_tid(f), pn) {
                            return;
                        }
                        n
                    }
                    None => return,
                }
            }
        } else {
            // 암호화 안 된 데이터는 키 설치 전(EAPOL)에만 받는다
            if body.len() > l.plain.len() {
                return;
            }
            l.plain[..body.len()].copy_from_slice(body);
            body.len()
        };
        let pl = &l.plain[..plen];
        if plen < 8 || pl[0] != 0xAA || pl[1] != 0xAA || pl[2] != 3 {
            return;
        }
        let et = [pl[6], pl[7]];
        let eapol = et == [0x88, 0x8E];
        if !(et == [0x08, 0x00] || et == [0x08, 0x06] || eapol) {
            return; // IPv4·ARP·EAPOL 만
        }
        if !protected && l.tk.is_some() && !eapol {
            return;
        }
        if f[16..22] == self.mac {
            return; // 내가 보낸 방송이 공유기에서 되돌아온 것
        }
        let n = plen - 8 + 14;
        let next = (l.rxq_head + 1) % RXQ;
        if next == l.rxq_tail || n > RXQ_BYTES {
            return; // 줄이 가득
        }
        let slot = &mut l.rxq[l.rxq_head];
        slot[0..6].copy_from_slice(&f[4..10]); // DA = A1
        slot[6..12].copy_from_slice(&f[16..22]); // SA = A3
        slot[12..14].copy_from_slice(&et);
        slot[14..n].copy_from_slice(&pl[8..]);
        l.rxq_len[l.rxq_head] = n as u16;
        l.rxq_head = next;
    }

    // ------------------------------------------------------------ 보내기
    fn tx_mgmt(&mut self, fr: &[u8]) -> bool {
        self.dma.tx(self.bus, Q::Mgmt, fr, 0, 0, RATE_CCK1)
    }

    /// 데이터 프레임(이더넷 → 802.11, 짝 키가 있으면 CCMP) 보내기
    pub fn tx_data(&mut self, eth: &[u8]) -> bool {
        let mut fr = [0u8; 1800];
        let n = dot11::eth_to_data(eth, &self.link.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let sq = ((self.link.seq & 0xFFF) << 4).to_le_bytes();
        fr[22] = sq[0];
        fr[23] = sq[1];
        let seq12 = self.link.seq & 0xFFF;
        self.link.seq = self.link.seq.wrapping_add(1);
        let mut out = [0u8; 1800];
        let total;
        if let Some(k) = self.link.tk.as_ref() {
            fr[1] |= 0x40;
            let mut pn = self.link.txpn;
            for b in pn.iter_mut() {
                *b = b.wrapping_add(1);
                if *b != 0 {
                    break;
                }
            }
            if 24 + 16 + (n - 24) > out.len() {
                return false;
            }
            out[..24].copy_from_slice(&fr[..24]);
            let m = wpa::ccmp_encrypt(k, &fr[..24], &pn, 0, &fr[24..n], &mut out[24..]);
            total = 24 + m;
            if !self.dma.tx(self.bus, Q::Data, &out[..total], 24, seq12, RATE_OFDM6) {
                return false;
            }
            self.link.txpn = pn; // 보낸 뒤에만 PN 을 올린다 (거절됐으면 같은 PN 을 다시)
            return true;
        }
        out[..n].copy_from_slice(&fr[..n]);
        total = n;
        self.dma.tx(self.bus, Q::Data, &out[..total], 24, seq12, RATE_OFDM6)
    }

    // ------------------------------------------------------------ 스캔
    pub fn scan_begin(&mut self) -> bool {
        if self.link.scan_active || self.link.linked {
            return false;
        }
        self.link.aps.clear();
        self.link.scan_active = true;
        self.link.scan_pass = 0;
        self.link.scan_ch = CH_MIN;
        self.link.scan_phase = 0;
        self.link.scan_wake = self.bus.ms();
        self.set_rx_filter(true);
        true
    }

    fn probe(&mut self) {
        let mut fr = [0u8; 40];
        fr[0] = 0x40;
        fr[4..10].copy_from_slice(&[0xFF; 6]);
        fr[10..16].copy_from_slice(&self.mac);
        fr[16..22].copy_from_slice(&[0xFF; 6]);
        fr[24..32].copy_from_slice(&[0, 0, 1, 4, 0x82, 0x84, 0x8B, 0x96]); // 와일드카드 SSID + 지원 속도 CCK
        let _ = self.tx_mgmt(&fr[..32]);
    }

    /// 스캔 한 걸음 (시계로 기다린다): 채널을 맞추고 probe request 를 두 번 보내며 듣는다
    fn scan_poll(&mut self, now: u32) {
        if !self.link.scan_active || (now.wrapping_sub(self.link.scan_wake) as i32) < 0 {
            return;
        }
        match self.link.scan_phase {
            0 => {
                // 채널을 맞춘다 (끝나면 다음 걸음에서 probe)
                let c = self.link.scan_ch;
                self.chan.request(c);
                self.link.scan_phase = 1;
            }
            1 => {
                self.probe();
                self.link.scan_phase = 2;
                self.link.scan_wake = now.wrapping_add(SCAN_DWELL_MS);
            }
            2 => {
                self.probe();
                self.link.scan_phase = 3;
                self.link.scan_wake = now.wrapping_add(SCAN_TAIL_MS);
            }
            _ => {
                self.link.scan_phase = 0;
                self.link.scan_ch += 1;
                if self.link.scan_ch > CH_MAX {
                    self.link.scan_ch = CH_MIN;
                    self.link.scan_pass += 1;
                    if self.link.scan_pass >= SCAN_PASSES {
                        self.link.scan_active = false;
                        self.set_rx_filter(false);
                        self.chan.request(6);
                        crate::dnote!(*self.bus, "RTW89.scan res=ok aps={}", self.link.aps.len());
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ 접속(인증·결합·결합 알림)
    fn cx_poll(&mut self, now: u32) {
        match self.link.cx {
            Cx::Chan => {
                if !self.link.listen {
                    return;
                }
                let ch = self.link.tgt.chan as u8;
                if self.chan.cur == ch {
                    if self.rfk.cal_ch != ch && self.link.rfk_tried != ch {
                        // 이 채널에서 아직 교정(RX DCK·IQK)을 안 했다: 한 번만 해 보고(실패해도) 인증으로 간다
                        self.link.rfk_tried = ch;
                        self.rfk.start_chan(self.bus, ch);
                        return;
                    }
                    self.link.cx = Cx::Auth(0, 0);
                } else if !self.chan.request(ch) {
                    self.link.cx = Cx::Failed(CXF_AUTH);
                }
            }
            Cx::Auth(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 40];
                    let n = dot11::build_auth(&mut fr, &self.link.tgt.bssid, &self.mac);
                    self.link.auth_status = None;
                    self.link.deauthed = false;
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.link.cx = Cx::Auth(tr, now.max(1));
                    return;
                }
                if let Some(s) = self.link.auth_status {
                    crate::dnote!(*self.bus, "RTW89.auth try={} status={:04x}", tr, s);
                    if s == 0 {
                        self.link.cx = Cx::Assoc(0, 0);
                        return;
                    }
                    self.link.auth_status = None;
                    self.link.cx = Cx::Auth(tr + 1, 0);
                } else if self.link.deauthed || now.wrapping_sub(t0) > AUTH_WAIT_MS {
                    self.link.cx = Cx::Auth(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Auth(t, _) = self.link.cx
                    && t >= TRIES
                {
                    crate::dnote!(*self.bus, "RTW89.conn res=fail stage=auth");
                    self.link.cx = Cx::Failed(CXF_AUTH);
                }
            }
            Cx::Assoc(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 160];
                    let ssid = self.link.tgt_ssid;
                    let rsn = self.link.tgt.rsn;
                    let n = dot11::build_assoc(&mut fr, &self.link.tgt.bssid, &self.mac, &ssid[..self.link.tgt_ssid_len], self.link.tgt.cap, false, &rsn[..usize::from(self.link.tgt.rsn_len)]);
                    self.link.assoc_status = None;
                    self.link.deauthed = false;
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.link.cx = Cx::Assoc(tr, now.max(1));
                    return;
                }
                if let Some((s, aid)) = self.link.assoc_status {
                    crate::dnote!(*self.bus, "RTW89.assoc try={} status={:04x} aid={:04x}", tr, s, aid);
                    if s == 0 {
                        self.link.aid = u32::from(aid);
                        self.link.last_bcn = now;
                        self.link.cx = Cx::Join(0);
                        return;
                    }
                    self.link.assoc_status = None;
                    self.link.cx = Cx::Assoc(tr + 1, 0);
                } else if self.link.deauthed || now.wrapping_sub(t0) > ASSOC_WAIT_MS {
                    self.link.cx = Cx::Assoc(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Assoc(t, _) = self.link.cx
                    && t >= TRIES
                {
                    crate::dnote!(*self.bus, "RTW89.conn res=fail stage=assoc");
                    self.link.cx = Cx::Failed(CXF_ASSOC);
                }
            }
            Cx::Join(n) => {
                // 결합을 펌웨어에 알린다: 역할 바꿈 → join 정보 → 주소 CAM(BSSID 포함)
                let body = match n {
                    0 => h2c::role_maintain(crate::regs::RTW89_ROLE_INFO_CHANGE),
                    1 => h2c::join_info(false, crate::regs::RTW89_NET_TYPE_INFRA),
                    _ => h2c::addr_cam(&self.mac, &self.link.tgt.bssid, self.link.aid, crate::regs::RTW89_NET_TYPE_INFRA),
                };
                if self.send_h2c(&body) {
                    if n >= 2 {
                        self.link.linked = true;
                        self.link.lost = false;
                        self.link.cx = Cx::Done;
                        crate::dnote!(*self.bus, "RTW89.conn res=ok");
                    } else {
                        self.link.cx = Cx::Join(n + 1);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn disassoc(&mut self) {
        if self.link.cx == Cx::Done {
            let mut fr = [0u8; 26];
            fr[0] = 0xC0;
            fr[4..10].copy_from_slice(&self.link.tgt.bssid);
            fr[10..16].copy_from_slice(&self.mac);
            fr[16..22].copy_from_slice(&self.link.tgt.bssid);
            fr[24] = 3; // 이유: 떠남
            let _ = self.tx_mgmt(&fr);
            let b = h2c::join_info(true, crate::regs::RTW89_NET_TYPE_NO_LINK);
            let _ = self.send_h2c(&b);
        }
        self.link.reset_conn();
    }
}

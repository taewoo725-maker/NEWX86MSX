// made in Kim.T.W. 수정일 : 2026-12-30
//! SNTP 시계 맞춤 — 9.0.23 `src/ntpc.inc`(8.0.49) 의 Rust 이식. 네트워크 호스트(`NetHost`: DNS·UDP)로 인터넷 시간을 받아 온다.
//!
//! 상태 기계라서 [`NtpC::poll`] 을 틱마다 부르면 된다:
//! `c.start(server, now)` → `poll(h, now)` 가 [`RUN`] 인 동안 계속 → [`OK`] 면 `c.unix_utc` 가 UTC 유닉스 초.
//! 서버 순서·기다리는 시간·응답 검사·실패 이유까지 C 와 같다(시험은 9.0.23 `tests/ntpctest.c` 의 경우들을 C 로 돌려 뽑은 값 `rust\tools\ntp_ref` 와 맞춤).

use msx_core::netcard::{DNS_FAIL, DNS_OK, HostFn, NET_UP, NetHost};

pub const IDLE: i32 = 0;
pub const RUN: i32 = 1;
pub const OK: i32 = 2;
pub const FAIL: i32 = 3;
/// 차례로 해 보는 서버 수
pub const SERVERS: usize = 4;
/// 요청 하나를 기다리는 시간 (ms)
pub const TRY_MS: u32 = 1500;
/// 서버 하나에 요청을 보내는 횟수
pub const TRIES: i32 = 2;
/// 이름 찾기를 기다리는 시간 (ms)
pub const DNS_MS: u32 = 4000;

/// 고를 수 있는 시간 서버 (9.0.23 `fe_net.inc` `ntp_srv_name`, 설정 키 `NtpServer` = 번호). 고른 것을 먼저, 나머지는 [`NtpC::start`] 가 예비로 붙인다
pub const SERVER_NAMES: [&str; 7] = ["ntp.kriss.re.kr", "time.google.com", "kr.pool.ntp.org", "pool.ntp.org", "time.windows.com", "time.apple.com", "time.cloudflare.com"];

/// 설정 번호 → 서버 이름 (범위 밖은 0번 = 한국표준과학연구원) — 9.0.23 `ntp_srv_pick`
pub fn server_pick(i: i32) -> &'static str {
    SERVER_NAMES[if (0..SERVER_NAMES.len() as i32).contains(&i) { i as usize } else { 0 }]
}

/// 실패 이유 (`reason`)
pub const WHY_NONET: i32 = 1;
pub const WHY_DNS: i32 = 2;
pub const WHY_NOREPLY: i32 = 3;

/// SNTP 클라이언트 (9.0.23 `NtpC`)
#[derive(Clone, Copy)]
pub struct NtpC {
    /// `IDLE`·`RUN`·`OK`·`FAIL`
    pub st: i32,
    /// 0 이름 찾기, 1 요청 보냄
    stage: i32,
    srv: usize,
    tries: i32,
    name: [[u8; 40]; SERVERS],
    nlen: [u8; SERVERS],
    nname: usize,
    /// 열린 UDP 핸들 (-1 = 없음)
    udp: i32,
    /// 이 단계를 시작한 시각 (ms)
    t0: u32,
    /// 결과: UTC 유닉스 초 (요청 중에는 서버 IP 를 잠깐 담음 — C 와 같음)
    pub unix_utc: u32,
    /// 실패 이유: 1 네트워크 없음 2 이름 못 찾음 3 응답 없음
    pub reason: i32,
}

impl Default for NtpC {
    fn default() -> Self {
        Self::new()
    }
}

impl NtpC {
    pub const fn new() -> Self {
        Self { st: IDLE, stage: 0, srv: 0, tries: 0, name: [[0; 40]; SERVERS], nlen: [0; SERVERS], nname: 0, udp: -1, t0: 0, unix_utc: 0, reason: 0 }
    }

    /// `i` 번째 서버 이름
    pub fn server(&self, i: usize) -> &str {
        if i >= self.nname {
            return "";
        }
        core::str::from_utf8(&self.name[i][..usize::from(self.nlen[i])]).unwrap_or("")
    }

    /// 지금 해 보는 서버 이름
    pub fn current(&self) -> &str {
        self.server(self.srv)
    }

    /// 넣은 서버 수
    pub fn count(&self) -> usize {
        self.nname
    }

    fn close(&mut self, h: &mut dyn NetHost) {
        if self.udp >= 0 && h.has(HostFn::UdpClose) {
            h.udp_close(self.udp as u8);
        }
        self.udp = -1;
    }

    fn add(&mut self, s: &str) {
        if s.is_empty() || self.nname >= SERVERS {
            return;
        }
        if (0..self.nname).any(|i| self.server(i) == s) {
            return;
        }
        // C: 39 바이트에서 자름 (글자 경계는 보지 않음 — 서버 이름은 ASCII)
        let n = s.len().min(39);
        self.name[self.nname][..n].copy_from_slice(&s.as_bytes()[..n]);
        self.nlen[self.nname] = n as u8;
        self.nname += 1;
    }

    /// 사용자가 정한 서버(비면 ntp.kriss.re.kr)를 먼저, 안 되면 time.google.com · kr.pool.ntp.org · pool.ntp.org 를 차례로 (9.0.23 `ntpc_start`)
    pub fn start(&mut self, server: &str, now: u32) {
        *self = Self::new();
        self.add(if server.is_empty() { "ntp.kriss.re.kr" } else { server }); // 한국표준과학연구원
        self.add("time.google.com");
        self.add("kr.pool.ntp.org");
        self.add("pool.ntp.org");
        self.st = RUN;
        self.t0 = now;
    }

    fn fail(&mut self, h: &mut dyn NetHost, why: i32) {
        self.close(h);
        self.st = FAIL;
        self.reason = why;
    }

    fn next_server(&mut self, h: &mut dyn NetHost, now: u32) {
        if self.stage == 0 && self.tries != 0 {
            h.dns_cancel(); // 대답을 못 받은 이름 찾기를 거두지 않으면 다음 서버의 이름 찾기가 모두 바로 실패한다
        }
        self.close(h);
        self.srv += 1;
        if self.srv >= self.nname {
            let r = if self.reason != 0 { self.reason } else { WHY_NOREPLY };
            self.fail(h, r);
            return;
        }
        self.stage = 0;
        self.tries = 0;
        self.t0 = now;
    }

    /// 한 걸음 (9.0.23 `ntpc_poll`). 돌려주는 값 = `st`.
    pub fn poll(&mut self, h: &mut dyn NetHost, now: u32) -> i32 {
        if self.st != RUN {
            return self.st;
        }
        let has_all = [HostFn::NetState, HostFn::DnsStart, HostFn::DnsResult, HostFn::UdpOpen, HostFn::UdpSend, HostFn::UdpRecv].into_iter().all(|f| h.has(f));
        if !has_all || h.net_state() != NET_UP {
            self.fail(h, WHY_NONET);
            return self.st;
        }
        if self.stage == 0 {
            // 이름 → IP
            if self.tries == 0 {
                let mut nm = [0u8; 40];
                let l = usize::from(self.nlen[self.srv]);
                nm[..l].copy_from_slice(&self.name[self.srv][..l]);
                if h.dns_start(&nm[..l]) != 0 {
                    self.reason = WHY_DNS;
                    self.next_server(h, now);
                    return self.st;
                }
                self.tries = 1;
                self.t0 = now;
            }
            let (mut stt, mut ip, mut err) = (0u8, [0u8; 4], 0u8);
            if h.dns_result(&mut stt, &mut ip, &mut err) != 0 || stt == DNS_FAIL {
                self.reason = WHY_DNS;
                self.next_server(h, now);
                return self.st;
            }
            if stt == DNS_OK {
                let mut hd = 0u8;
                if h.udp_open(40123 + self.srv as u16, &mut hd) != 0 {
                    self.reason = WHY_NOREPLY;
                    self.next_server(h, now);
                    return self.st;
                }
                self.udp = i32::from(hd);
                self.unix_utc = u32::from_ne_bytes(ip); // 잠깐 IP 보관 (끝나면 덮어씀)
                self.stage = 1;
                self.tries = 0;
                self.t0 = now.wrapping_sub(TRY_MS); // 곧바로 첫 요청
            } else if now.wrapping_sub(self.t0) >= DNS_MS {
                self.reason = WHY_DNS;
                self.next_server(h, now);
            }
            return self.st;
        }
        // 1: 요청 보내고 기다리기
        let ip = self.unix_utc.to_ne_bytes();
        let mut rb = [0u8; 64];
        let (mut sip, mut sp, mut got) = ([0u8; 4], 0u16, 0i32);
        let rc = h.udp_recv(self.udp as u8, &mut rb, &mut sip, &mut sp, &mut got);
        if rc == 0 && got >= 48 {
            let (mode, li) = (rb[0] & 7, rb[0] >> 6);
            let tx = u32::from_be_bytes([rb[40], rb[41], rb[42], rb[43]]);
            // 서버 응답, 시계 동기 상태, 층 1~15, 2020년 이후
            if (mode == 4 || mode == 5) && li != 3 && rb[1] != 0 && tx > 2_208_988_800u32.wrapping_add(1_577_836_800) {
                self.unix_utc = tx.wrapping_sub(2_208_988_800);
                self.close(h);
                self.st = OK;
                return self.st;
            }
        }
        if now.wrapping_sub(self.t0) >= TRY_MS {
            if self.tries >= TRIES {
                self.reason = WHY_NOREPLY;
                self.next_server(h, now);
                return self.st;
            }
            let mut rq = [0u8; 48];
            rq[0] = 0x23; // LI 0, 판 4, 손님(3)
            if h.udp_send(self.udp as u8, &ip, 123, &rq) != 0 {
                self.reason = WHY_NOREPLY;
                self.next_server(h, now);
                return self.st;
            }
            self.tries += 1;
            self.t0 = now;
        }
        self.st
    }
}

fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// 지역 유닉스 초 → [연, 월, 일, 시, 분, 초] (9.0.23 `ntpc_civil`)
pub fn civil(t: u32) -> [i32; 6] {
    const MD: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let (mut days, r) = (t / 86400, t % 86400);
    let mut y = 1970;
    loop {
        let yl = if leap(y) { 366 } else { 365 };
        if days < yl {
            break;
        }
        days -= yl;
        y += 1;
    }
    let mut mo = 0usize;
    loop {
        let ml = MD[mo] + u32::from(mo == 1 && leap(y));
        if days < ml {
            break;
        }
        days -= ml;
        mo += 1;
    }
    [y, mo as i32 + 1, days as i32 + 1, (r / 3600) as i32, (r / 60 % 60) as i32, (r % 60) as i32]
}

/// 지역 유닉스 초 → MSX RTC 초 (1980-01-01 기준, 9.0.23 `ntpc_rtc_secs`)
pub fn rtc_secs(local_unix: u32) -> u32 {
    local_unix.wrapping_sub(315_532_800)
}

/// UTC 유닉스 초 + 시간대(분) → 지역 유닉스 초 (9.0.23 `ntp_apply` 의 `utc + ntp_tz * 60`)
pub fn local(utc: u32, tz_min: i32) -> u32 {
    (utc as i32).wrapping_add(tz_min.wrapping_mul(60)) as u32
}

/// 결과 글 "Clock: 2026-11-01 09:00:00" (9.0.23 `ntp_apply` 의 `ntp_txt` — 연은 그대로, 나머지는 두 자리)
pub fn clock_text(tm: &[i32; 6], out: &mut [u8; 48]) -> usize {
    let mut n = 0;
    let mut put = |s: &[u8], n: &mut usize| {
        for &c in s {
            if *n < out.len() {
                out[*n] = c;
                *n += 1;
            }
        }
    };
    put(b"Clock: ", &mut n);
    for (i, &v) in tm.iter().enumerate() {
        let mut d = [0u8; 12];
        let mut k = 0;
        let neg = v < 0;
        let mut x = v.unsigned_abs();
        loop {
            d[k] = b'0' + (x % 10) as u8;
            k += 1;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        if neg {
            put(b"-", &mut n);
        }
        if v < 10 && i > 0 {
            put(b"0", &mut n);
        }
        while k > 0 {
            k -= 1;
            put(&d[k..k + 1], &mut n);
        }
        let sep: &[u8] = match i {
            0 | 1 => b"-",
            2 => b" ",
            3 | 4 => b":",
            _ => b"",
        };
        put(sep, &mut n);
    }
    n
}


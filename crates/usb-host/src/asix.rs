// made in Kim.T.W. 수정일 : 2026-12-07
//! ASIX AX88772/772A/772B (USB2 100M) · AX88179/178A (USB3 기가) USB 유선 랜 드라이버 — 9.0.23 `uefi/usbnic_asix.c` 의 Rust 이식.
//!
//! **9.0.23 에서도 "미시험"(장치 없음)이었던 드라이버다.** 칩에 가는 제어 전송·벌크 전송·기록의 순서와 값이 C 와 한 건도 다르지 않다는 것을
//! C 원본을 가짜 장치에 붙여 뽑은 기준값(`testdata/asix_ref_expected.txt`, 3칩 × USB 2.0/3.0 × 4가지 상태 = 24건의 해시,
//! 만드는 도구 `rust\tools\asix_ref`)과 같은 가짜 장치로 맞춰 확인한다(아래 시험). 실기에서 맞는지는 아직 모른다.
//!
//! 레지스터 번호·비트 값은 ASIX 칩의 사실이다(9.0.23 이 U-Boot `asix.c`·`asix88179.c` 를 참고해 정한 값 — 코드는 C 판에서 옮김).
//! 제조사 전용 인터페이스(클래스 FF)만 맡는다. 하드웨어를 만지지 않는다: 전송·시간·기록은 [`Env`] 로 받는다. `unsafe` 없음.
//!
//! 받기: C 는 빈 끝점 읽기의 시간 제한 처리가 느려 25 ms 마다 한 번만 읽는다 — 그 간격도 그대로 옮겼다(속도는 느릴 수 있음).

/// 기록 글 한 줄 (`Env::log`). 시험판(`diag`)과 시험에서만 낸다 — 제품판 EFI 에 기록 글자가 남지 않게
macro_rules! ll {
    ($e:expr, $s:expr $(,)?) => {
        if false {
            $e.log($s);
        }
    };
}

/// 기록 줄 (`Env::log_hex`). 시험판(`diag`)과 시험에서만 낸다 — 제품판 EFI 에 기록 글자가 남지 않게 (마스터님 2026-12-28).
/// 값은 늘 계산한다 (값을 읽는 일이 칩 동작의 일부일 수 있어 순서를 바꾸지 않는다)
macro_rules! lh {
    ($e:expr, $k:expr, $v:expr $(,)?) => {{
        let v = $v;
        if false {
            $e.log_hex($k, v);
        }
    }};
}

use crate::r8152::{Attach, BulkErr};

/// 받기 버퍼 크기 (C `RX_BUF`) — AX88179 는 묶음 하나가 최대 24 KiB
pub const RX_BUF: usize = 24576;

/// 이 드라이버가 맡는 USB 장치 ID (9.0.23 `nicdb.c` 의 `DRV_ASIX` 줄)
pub fn is_asix(vid: u16, pid: u16) -> bool {
    matches!(
        (vid, pid),
        (0x0B95, 0x772A | 0x772B | 0x7720 | 0x7E2B | 0x1790 | 0x178A)
            | (0x2001, 0x4A00 | 0x1A02 | 0x3C05)
            | (0x0DF6, 0x0072)
            | (0x04E8, 0xA100)
            | (0x17EF, 0x304B)
            | (0x04B4, 0x3610)
            | (0x05AC, 0x1402)
            | (0x07D1, 0x3C05)
            | (0x0DB0, 0xA877)
            | (0x1557, 0x7720)
    )
}

/// AX88179/178A 계열인가 (C `do_match` 의 `is179`: 장치 번호만 본다)
pub fn is_ax88179(pid: u16) -> bool {
    matches!(pid, 0x1790 | 0x178A | 0x4A00 | 0x0072 | 0xA100 | 0x304B | 0x3610)
}

/// 칩 이름 (9.0.23 `nicdb.c` 의 칩 이름 칸)
pub fn chip_name(vid: u16, pid: u16) -> &'static str {
    match (vid, pid) {
        (0x0B95, 0x772A) => "ASIX AX88772A",
        (0x0B95, 0x772B | 0x7E2B) => "ASIX AX88772B",
        (0x0B95, 0x7720) => "ASIX AX88772",
        (0x0B95, 0x1790) => "ASIX AX88179",
        (0x0B95, 0x178A) => "ASIX AX88178A",
        (0x2001, 0x4A00) => "D-Link DUB-1312 (AX88179)",
        (0x0DF6, 0x0072) => "Sitecom (AX88179)",
        (0x04E8, 0xA100) => "Samsung (AX88179)",
        (0x17EF, 0x304B) => "Lenovo (AX88179)",
        (0x04B4, 0x3610) => "Cypress GX3 (AX88179)",
        (0x05AC, 0x1402) => "Apple USB Ethernet (AX88772)",
        (0x2001, 0x1A02) => "D-Link DUB-E100 C1 (AX88772)",
        (0x2001 | 0x07D1, 0x3C05) => "D-Link DUB-E100 (AX88772)",
        (0x0DB0, 0xA877) => "MSI (AX88772A)",
        (0x1557, 0x7720) => "0Q0 (AX88772)",
        _ => "ASIX AX88xxx",
    }
}

/// 드라이버가 바깥에 요구하는 것: Realtek 드라이버의 [`crate::r8152::Env`](벌크·시간·기록·끝점 멈춤 풀기) + 제조사 요청 번호를 고를 수 있는 제어 전송.
pub trait Env: crate::r8152::Env {
    /// 제조사 전용 제어 전송 (요청 형식 0x40 쓰기 / 0xC0 읽기, 요청 번호 `cmd`). `buf` 가 비면 자료 없음. 실패하면 `Err(상태 하위 16비트)`.
    fn vreq(&mut self, write: bool, cmd: u8, value: u16, index: u16, buf: &mut [u8]) -> Result<(), u32>;
}

// ---- AX88772 제조사 요청
const A7_SET_SW_MII: u8 = 0x06;
const A7_READ_MII: u8 = 0x07;
const A7_WRITE_MII: u8 = 0x08;
const A7_SET_HW_MII: u8 = 0x0a;
const A7_READ_EEPROM: u8 = 0x0b;
const A7_WRITE_RX_CTL: u8 = 0x10;
const A7_WRITE_IPG0: u8 = 0x12;
const A7_READ_NODE_ID: u8 = 0x13;
const A7_WRITE_NODE_ID: u8 = 0x14;
const A7_READ_PHY_ID: u8 = 0x19;
const A7_WRITE_MEDIUM: u8 = 0x1b;
const A7_WRITE_GPIOS: u8 = 0x1f;
const A7_SW_RESET: u8 = 0x20;
const A7_SW_PHY_SELECT: u8 = 0x22;
/// FD | RFC | TFC | PS | AC | RE
const A7_MEDIUM_DEFAULT: u16 = 0x0336;

// ---- AX88179 제조사 요청
const G_MAC: u8 = 0x01;
const G_PHY: u8 = 0x02;
const G_PHYID: u16 = 0x03;
/// 벌크 IN 묶음 설정 4종 (RX_BULKIN_QCTRL 에 쓰는 5바이트): USB3 · USB2 고속 · 100M · 그 밖
const G_BULKIN: [[u8; 5]; 4] = [[7, 0x4f, 0, 0x12, 0xff], [7, 0x20, 3, 0x16, 0xff], [7, 0xae, 7, 0x18, 0xff], [7, 0xcc, 0x4c, 0x18, 8]];

/// 드라이버 상태 (C 의 정적 변수들)
pub struct Asix {
    ep_in: u8,
    ep_out: u8,
    mps_out: u16,
    pid: u16,
    is179: bool,
    super_speed: bool,
    phase: u8,
    nerr: u32,
    link_up: bool,
    tx_n: u32,
    tx_bad: u32,
    rx_n: u32,
    rx_bad: u32,
    phy_id: u8,
    embd_phy: bool,
    was_started: bool,
    /// C 의 `io != 0` (켜져 있음)
    active: bool,
    link_next: u32,
    rx_next: u32,
    macaddr: [u8; 6],
    txb: [u8; 2048],
    rxb: [u8; RX_BUF],
    rx_len: usize,
    rx_pos: usize,
    /// AX88179: 남은 패킷 수 / 패킷 머리 위치
    rx_cnt: usize,
    rx_hdr: usize,
}

impl Default for Asix {
    fn default() -> Self {
        Self::new()
    }
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl Asix {
    pub const fn new() -> Self {
        Self {
            ep_in: 0,
            ep_out: 0,
            mps_out: 512,
            pid: 0,
            is179: false,
            super_speed: false,
            phase: 0,
            nerr: 0,
            link_up: false,
            tx_n: 0,
            tx_bad: 0,
            rx_n: 0,
            rx_bad: 0,
            phy_id: 0,
            embd_phy: false,
            was_started: false,
            active: false,
            link_next: 0,
            rx_next: 0,
            macaddr: [0; 6],
            txb: [0; 2048],
            rxb: [0; RX_BUF],
            rx_len: 0,
            rx_pos: 0,
            rx_cnt: 0,
            rx_hdr: 0,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.macaddr
    }

    fn vreq(&mut self, env: &mut dyn Env, wr: bool, cmd: u8, value: u16, index: u16, buf: &mut [u8]) -> bool {
        match env.vreq(wr, cmd, value, index, buf) {
            Ok(()) => true,
            Err(s) => {
                if self.nerr < 6 {
                    lh!(env, "NET.usb asix ctl_err cmd", u32::from(cmd));
                    lh!(env, "NET.usb asix ctl_err val", u32::from(value));
                    lh!(env, "NET.usb asix ctl_err st", s & 0xFFFF);
                }
                self.nerr += 1;
                false
            }
        }
    }

    /// 자료 없는 쓰기 요청
    fn cmd(&mut self, env: &mut dyn Env, cmd: u8, value: u16, index: u16) -> bool {
        self.vreq(env, true, cmd, value, index, &mut [])
    }

    fn mdelay(env: &mut dyn Env, ms: u32) {
        env.stall_us(ms * 1000);
    }

    fn log_mac(&self, env: &mut dyn Env) {
        let a = self.macaddr;
        lh!(env, "NET.usb asix mac_hi", u32::from(a[0]) << 16 | u32::from(a[1]) << 8 | u32::from(a[2]));
        lh!(env, "NET.usb asix mac_lo", u32::from(a[3]) << 16 | u32::from(a[4]) << 8 | u32::from(a[5]));
    }

    // ---------------------------------------------------------------- AX88772

    fn a7_mii_r(&mut self, env: &mut dyn Env, phy: u8, reg: u16) -> u16 {
        let mut b = [0u8; 2];
        self.cmd(env, A7_SET_SW_MII, 0, 0);
        self.vreq(env, false, A7_READ_MII, u16::from(phy), reg, &mut b);
        self.cmd(env, A7_SET_HW_MII, 0, 0);
        u16::from_le_bytes(b)
    }

    fn a7_mii_w(&mut self, env: &mut dyn Env, phy: u8, reg: u16, v: u16) {
        let mut b = v.to_le_bytes();
        self.cmd(env, A7_SET_SW_MII, 0, 0);
        self.vreq(env, true, A7_WRITE_MII, u16::from(phy), reg, &mut b);
        self.cmd(env, A7_SET_HW_MII, 0, 0);
    }

    fn a7_step(&mut self, env: &mut dyn Env) -> i32 {
        match self.phase {
            0 => {
                let mut b = [0u8; 2];
                if !self.cmd(env, A7_WRITE_GPIOS, 0xB0, 0) {
                    return -1; // RSE | GPO_2 | GPO2EN
                }
                Self::mdelay(env, 5);
                self.vreq(env, false, A7_READ_PHY_ID, 0, 0, &mut b);
                self.embd_phy = b[1] & 0x1f == 0x10;
                lh!(env, "NET.usb asix phyid", u32::from(b[1]));
                self.cmd(env, A7_SW_PHY_SELECT, u16::from(self.embd_phy), 0);
                self.phase = 1;
                0
            }
            1 => {
                self.cmd(env, A7_SW_RESET, 0x48, 0); // IPPD | PRL
                Self::mdelay(env, 150);
                self.phase = 2;
                0
            }
            2 => {
                self.cmd(env, A7_SW_RESET, 0x00, 0);
                Self::mdelay(env, 150);
                self.phase = 3;
                0
            }
            3 => {
                self.cmd(env, A7_SW_RESET, if self.embd_phy { 0x20 } else { 0x04 }, 0); // IPRL / PRTE
                Self::mdelay(env, 150);
                self.phase = 4;
                0
            }
            4 => {
                let mut b = [0u8; 2];
                self.cmd(env, A7_WRITE_RX_CTL, 0, 0);
                self.vreq(env, false, A7_READ_PHY_ID, 0, 0, &mut b);
                self.phy_id = b[1];
                let p = self.phy_id;
                self.a7_mii_w(env, p, 0, 0x8000); // BMCR_RESET
                Self::mdelay(env, 50);
                self.a7_mii_w(env, p, 4, 0x01E1); // ADVERTISE_ALL | CSMA
                let bm = self.a7_mii_r(env, p, 0);
                if bm & 0x1000 != 0 {
                    self.a7_mii_w(env, p, 0, bm | 0x0200); // 자동 협상 다시 시작
                }
                self.cmd(env, A7_WRITE_MEDIUM, A7_MEDIUM_DEFAULT, 0);
                self.cmd(env, A7_WRITE_IPG0, 0x15 | 0x0c, 0x12);
                self.phase = 5;
                0
            }
            5 => {
                let mut m = [0u8; 6];
                if self.pid == 0x772B {
                    // 772B: MAC 이 EEPROM 04h 부터
                    for i in 0..3u16 {
                        let mut t = [0u8; 2];
                        self.vreq(env, false, A7_READ_EEPROM, 4 + i, 0, &mut t);
                        m[usize::from(i) * 2] = t[0];
                        m[usize::from(i) * 2 + 1] = t[1];
                    }
                } else {
                    self.vreq(env, false, A7_READ_NODE_ID, 0, 0, &mut m);
                }
                self.macaddr = m;
                self.log_mac(env);
                let mut w = self.macaddr;
                self.vreq(env, true, A7_WRITE_NODE_ID, 0, 0, &mut w);
                self.cmd(env, A7_WRITE_RX_CTL, 0x0088, 0); // SO | AB
                let (i, o) = (self.ep_in, self.ep_out);
                env.clear_halt(i);
                env.clear_halt(o);
                self.phase = 6;
                1
            }
            _ => 1,
        }
    }

    // ---------------------------------------------------------------- AX88179

    fn g_w(&mut self, env: &mut dyn Env, reg: u8, d: &[u8]) -> bool {
        let mut b = [0u8; 8];
        let n = d.len().min(8);
        b[..n].copy_from_slice(&d[..n]);
        self.vreq(env, true, G_MAC, u16::from(reg), n as u16, &mut b[..n])
    }

    fn g_r(&mut self, env: &mut dyn Env, reg: u8, d: &mut [u8]) -> bool {
        let n = d.len() as u16;
        self.vreq(env, false, G_MAC, u16::from(reg), n, d)
    }

    fn g_pr(&mut self, env: &mut dyn Env, reg: u16) -> u16 {
        let mut b = [0u8; 2];
        self.vreq(env, false, G_PHY, G_PHYID, reg, &mut b);
        u16::from_le_bytes(b)
    }

    fn g_pw(&mut self, env: &mut dyn Env, reg: u16, v: u16) {
        let mut b = v.to_le_bytes();
        self.vreq(env, true, G_PHY, G_PHYID, reg, &mut b);
    }

    fn w16(&mut self, env: &mut dyn Env, reg: u8, v: u16) {
        self.g_w(env, reg, &v.to_le_bytes());
    }

    fn w8(&mut self, env: &mut dyn Env, reg: u8, v: u8) {
        self.g_w(env, reg, &[v]);
    }

    fn g_step(&mut self, env: &mut dyn Env) -> i32 {
        match self.phase {
            0 => {
                let mut m = [0u8; 6];
                self.g_r(env, 0x10, &mut m); // AX_NODE_ID
                self.macaddr = m;
                self.log_mac(env);
                self.w16(env, 0x26, 0x0000); // PHYPWR_RSTCTL: 0, IPRL
                self.w16(env, 0x26, 0x0020);
                Self::mdelay(env, 200);
                self.phase = 1;
                0
            }
            1 => {
                self.w8(env, 0x33, 0x03); // CLK_SELECT: ACS | BCS
                Self::mdelay(env, 200);
                self.phase = 2;
                0
            }
            2 => {
                self.g_w(env, 0x2e, &G_BULKIN[0]); // RX_BULKIN_QCTRL
                self.w8(env, 0x54, 0x52); // 물 높이 HIGH
                self.w8(env, 0x55, 0x34); // LOW
                self.w8(env, 0x34, 0x67); // RXCOE_CTL: IP|TCP|UDP|TCPV6|UDPV6
                self.w8(env, 0x35, 0x67); // TXCOE_CTL
                self.w16(env, 0x0b, 0x03AA); // RX_CTL: DROPCRCERR|IPE|START|AP|AMALL|AB
                self.w8(env, 0x24, 0x64); // MONITOR_MOD: PMETYPE|PMEPOL|RWMP
                self.w16(env, 0x22, 0x8173); // MEDIUM: RE|TXFC|RXFC|FD|GIGA|JUMBO
                self.phase = 3;
                0
            }
            3 => {
                self.g_pw(env, 0, 0x8000); // PHY 리셋
                for _ in 0..10 {
                    Self::mdelay(env, 50);
                    if self.g_pr(env, 0) & 0x8000 == 0 {
                        break;
                    }
                }
                self.g_pw(env, 4, 0x01E1 | 0x0C00); // ADVERTISE_ALL | CSMA | PAUSE
                self.g_pw(env, 9, 0x0200); // 1000 FULL
                let bm = self.g_pr(env, 0);
                self.g_pw(env, 0, bm | 0x1200); // 자동 협상 시작
                let (i, o) = (self.ep_in, self.ep_out);
                env.clear_halt(i);
                env.clear_halt(o);
                self.phase = 4;
                1
            }
            _ => 1,
        }
    }

    /// 링크가 올라오면: 속도에 맞춰 medium·벌크 IN 묶음 크기
    fn g_link_config(&mut self, env: &mut dyn Env) {
        let mut sts = [0u8; 1];
        let physr = self.g_pr(env, 0x11);
        let mut mode: u16 = 0x0130;
        self.g_r(env, 0x02, &mut sts);
        let s = sts[0];
        let q = if physr & 0xc000 == 0x8000 {
            mode |= 0x0001 | 0x0008 | 0x8040;
            if s & 4 != 0 {
                G_BULKIN[0]
            } else if s & 2 != 0 {
                G_BULKIN[1]
            } else {
                G_BULKIN[3]
            }
        } else if physr & 0xc000 == 0x4000 {
            mode |= 0x0200;
            if s & 6 != 0 { G_BULKIN[2] } else { G_BULKIN[3] }
        } else {
            G_BULKIN[3]
        };
        self.g_w(env, 0x2e, &q);
        if physr & 0x2000 != 0 {
            mode |= 0x0002; // 전이중
        }
        self.w16(env, 0x22, mode);
        lh!(env, "NET.usb asix physr", u32::from(physr));
        lh!(env, "NET.usb asix usbsts", u32::from(s));
    }

    // ---------------------------------------------------------------- Nic

    /// 장치를 찾았다고 알리고 시작 준비를 한다(끝점은 부르는 쪽이 서술자에서 찾아 넘긴다 — C `do_match`). 성공하면 `true` → [`Asix::step`] 을 0 이 아닐 때까지.
    pub fn probe(&mut self, env: &mut dyn Env, a: Attach) -> bool {
        let Attach { vid, pid, bcd_usb, ep_in, ep_out, mps_out } = a;
        lh!(env, "NET.usb asix vid", u32::from(vid));
        lh!(env, "NET.usb asix pid", u32::from(pid));
        lh!(env, "NET.usb asix ep_in", u32::from(ep_in));
        lh!(env, "NET.usb asix ep_out", u32::from(ep_out));
        lh!(env, "NET.usb asix bcdUSB", u32::from(bcd_usb));
        if ep_in == 0 || ep_out == 0 {
            ll!(env, "NET.usb asix skip why=no_bulk_endpoints");
            ll!(env, "NET.usb asix res=none");
            return false;
        }
        self.ep_in = ep_in;
        self.ep_out = ep_out;
        self.mps_out = if mps_out != 0 { mps_out } else { 512 };
        self.pid = pid;
        self.super_speed = bcd_usb >= 0x0300;
        self.is179 = is_ax88179(pid);
        self.active = true;
        self.phase = 0;
        self.nerr = 0;
        self.link_up = false;
        self.link_next = 0;
        self.rx_next = 0;
        self.rx_len = 0;
        self.rx_pos = 0;
        self.rx_cnt = 0;
        self.tx_n = 0;
        self.tx_bad = 0;
        self.rx_n = 0;
        self.rx_bad = 0;
        if self.was_started
            && let Some(r) = env.port_reset()
        {
            lh!(env, "NET.usb asix port_reset res", r & 0xFFFF);
            Self::mdelay(env, 300);
        }
        self.was_started = true;
        ll!(env, if self.is179 { "NET.usb asix chip=AX88179" } else { "NET.usb asix chip=AX88772" });
        ll!(env, "NET.usb asix res=found");
        true
    }

    /// 초기화를 나눠 한다. 0 = 아직(다시 부름), 1 = 끝, -1 = 실패.
    pub fn step(&mut self, env: &mut dyn Env) -> i32 {
        let r = if self.is179 { self.g_step(env) } else { self.a7_step(env) };
        if r > 0 {
            ll!(env, "NET.usb asix step=enabled");
            lh!(env, "NET.usb asix ctl_errors", self.nerr);
        }
        if self.nerr > 20 {
            return -1;
        }
        r
    }

    /// 케이블 연결 여부 (0.5초마다 PHY 의 BMSR 을 두 번 읽음 — 링크 비트는 한 번 떨어지면 걸려 있음)
    pub fn link(&mut self, env: &mut dyn Env) -> bool {
        let now = env.now_ms();
        if self.phase >= if self.is179 { 4 } else { 6 } && (now.wrapping_sub(self.link_next) as i32) >= 0 {
            self.link_next = now.wrapping_add(500);
            let bm = if self.is179 {
                self.g_pr(env, 1);
                self.g_pr(env, 1)
            } else {
                let p = self.phy_id;
                self.a7_mii_r(env, p, 1);
                self.a7_mii_r(env, p, 1)
            };
            let l = bm & 0x0004 != 0;
            if l != self.link_up {
                self.link_up = l;
                lh!(env, "NET.usb asix bmsr", u32::from(bm));
                if l && self.is179 {
                    self.g_link_config(env);
                }
            }
        }
        self.link_up
    }

    /// 프레임 하나 보내기. 0 = 보냄, -1 = 실패.
    pub fn tx(&mut self, env: &mut dyn Env, f: &[u8]) -> i32 {
        let n = f.len();
        if n == 0 || n > 1700 {
            return -1;
        }
        let mps = usize::from(self.mps_out);
        let hl = if self.is179 {
            let h2: u32 = if (n + 8).is_multiple_of(mps) { 0x8000_8000 } else { 0 };
            self.txb[0] = n as u8;
            self.txb[1] = (n >> 8) as u8;
            self.txb[2] = 0;
            self.txb[3] = 0;
            self.txb[4..8].copy_from_slice(&h2.to_le_bytes());
            8
        } else {
            let h = ((n as u32 ^ 0xffff) << 16).wrapping_add(n as u32);
            self.txb[..4].copy_from_slice(&h.to_le_bytes());
            4
        };
        self.txb[hl..hl + n].copy_from_slice(f);
        let mut l = n + hl;
        if !self.is179 && l.is_multiple_of(mps) {
            // 772: 짧은 패킷으로 끝내려고 4바이트 덧붙임
            self.txb[l..l + 4].copy_from_slice(&[0, 0, 0xff, 0xff]);
            l += 4;
        }
        let ep = self.ep_out;
        if let Err(e) = env.bulk_out(ep, &self.txb[..l], 200) {
            if self.tx_bad < 4 {
                let (s, st) = match e {
                    BulkErr::Timeout => (18, 0),
                    BulkErr::Other(s, st) => (s, st),
                };
                lh!(env, "NET.usb asix tx_err", s & 0xFFFF);
                lh!(env, "NET.usb asix tx_err st", st);
            }
            self.tx_bad += 1;
            return -1;
        }
        self.tx_n += 1;
        0
    }

    /// 다음 묶음을 `rxb` 에 채운다(25 ms 마다 한 번만 읽음). `true` = 채움.
    fn rx_fill(&mut self, env: &mut dyn Env) -> bool {
        let now = env.now_ms();
        if (now.wrapping_sub(self.rx_next) as i32) < 0 {
            return false;
        }
        self.rx_next = now.wrapping_add(25);
        let ep = self.ep_in;
        let l = match env.bulk_in(ep, &mut self.rxb, 1) {
            Ok(l) if l >= 4 => l.min(RX_BUF),
            Ok(_) | Err(BulkErr::Timeout) => return false,
            Err(BulkErr::Other(s, st)) => {
                if self.rx_bad < 4 {
                    lh!(env, "NET.usb asix rx_err", s & 0xFFFF);
                    lh!(env, "NET.usb asix rx_err st", st);
                    self.rx_bad += 1;
                }
                return false;
            }
        };
        self.rx_len = l;
        self.rx_pos = 0;
        self.rx_cnt = 0;
        if self.is179 {
            let h = le32(&self.rxb, l - 4);
            self.rx_cnt = (h & 0xffff) as usize;
            self.rx_hdr = (h >> 16) as usize;
            if self.rx_cnt == 0 || self.rx_hdr > l - 4 {
                self.rx_len = 0;
                self.rx_cnt = 0;
                return false;
            }
        }
        true
    }

    /// 받은 프레임 하나를 `out` 에 담고 길이를 돌려준다. 0 = 없음.
    pub fn rx(&mut self, env: &mut dyn Env, out: &mut [u8]) -> usize {
        if self.is179 {
            if self.rx_cnt == 0 {
                self.rx_len = 0;
                self.rx_pos = 0;
                if !self.rx_fill(env) {
                    return 0;
                }
            }
            if self.rx_hdr + 4 > self.rx_len {
                self.rx_cnt = 0;
                return 0;
            }
            let ph = le32(&self.rxb, self.rx_hdr);
            let pl = ((ph >> 16) & 0x1fff) as usize;
            let step = (pl + 7) & !7;
            if self.rx_pos + 2 + pl > self.rx_len || pl < 14 || ph & 0xA000_0000 != 0 {
                // CRC 오류·버림 표시
                self.rx_hdr += 4;
                self.rx_pos += step;
                self.rx_cnt -= 1;
                self.rx_bad += 1;
                return 0;
            }
            let r = pl.min(out.len());
            out[..r].copy_from_slice(&self.rxb[self.rx_pos + 2..self.rx_pos + 2 + r]);
            self.rx_hdr += 4;
            self.rx_pos += step;
            self.rx_cnt -= 1;
            self.rx_n += 1;
            return r;
        }
        if self.rx_pos >= self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            if !self.rx_fill(env) {
                return 0;
            }
        }
        if self.rx_pos + 4 > self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            return 0;
        }
        let h = le32(&self.rxb, self.rx_pos);
        if ((!h) >> 16) & 0x7ff != h & 0x7ff {
            self.rx_pos = 0;
            self.rx_len = 0;
            self.rx_bad += 1;
            return 0;
        }
        let pl = (h & 0x7ff) as usize;
        if pl < 14 || self.rx_pos + 4 + pl > self.rx_len {
            self.rx_pos = 0;
            self.rx_len = 0;
            self.rx_bad += 1;
            return 0;
        }
        let r = pl.min(out.len());
        out[..r].copy_from_slice(&self.rxb[self.rx_pos + 4..self.rx_pos + 4 + r]);
        self.rx_pos += 4 + ((pl + 1) & !1);
        self.rx_n += 1;
        r
    }

    /// 상태를 기록으로 남긴다.
    pub fn diag(&mut self, env: &mut dyn Env) {
        lh!(env, "NET.usb asix tx_ok", self.tx_n);
        lh!(env, "NET.usb asix tx_bad", self.tx_bad);
        lh!(env, "NET.usb asix rx_ok", self.rx_n);
        lh!(env, "NET.usb asix rx_bad", self.rx_bad);
        lh!(env, "NET.usb asix ctl_errors", self.nerr);
        if self.is179 {
            let v = self.g_pr(env, 1);
            lh!(env, "NET.usb asix bmsr", u32::from(v));
            let v = self.g_pr(env, 0x11);
            lh!(env, "NET.usb asix physr", u32::from(v));
        } else {
            let p = self.phy_id;
            let v = self.a7_mii_r(env, p, 1);
            lh!(env, "NET.usb asix bmsr", u32::from(v));
        }
    }

    /// 끄기 전에 받기를 멈춘다.
    pub fn stop(&mut self, env: &mut dyn Env) {
        if !self.active || self.phase < 4 {
            return;
        }
        if self.is179 {
            self.w16(env, 0x0b, 0);
            self.w16(env, 0x22, 0);
        } else {
            self.cmd(env, A7_WRITE_RX_CTL, 0, 0);
        }
        self.active = false;
        self.phase = 0;
    }
}


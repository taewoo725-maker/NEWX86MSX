// made in Kim.T.W. 수정일 : 2026-12-30
//! Intel e1000(8254x: 82540EM·82545EM)·e1000e(82574L·82583V) 드라이버 — 레거시 16바이트 서술자 링, 폴링. 3차 W3b.
//!
//! 근거(사실만): Intel 82574 GbE 데이터시트(공개, 레지스터·서술자·초기화 순서 §4·§10), Intel PCIe GbE 공개 소프트웨어 개발자 매뉴얼(8254x 계열),
//! Linux e1000e(GPL-2.0)·Redox `e1000d`(MIT)는 레지스터 값·절차만 교차 확인(코드 복사 없음).
//! 초기화: 인터럽트 끄기 → 송수신 끄기 → PCIe 마스터 끄기 → CTRL.RST → 주소 레지스터(RAL/RAH)에서 MAC → 링크 올리기(SLU·ASDE) → 다중캐스트 표 0 →
//! 송신 링(TDBA·TDLEN·TDH·TDT·TCTL·TIPG) → 수신 링(RDBA·RDLEN·RDH·RCTL, 켠 뒤 RDT = 끝) → 폴링. 송신은 서술자에 EOP|IFCS|RS 를 달고 TDT 를 올린다.
//! 수신은 DD 비트를 살피고 RDT 를 방금 비운 서술자로 올린다. 칩 레지스터(`Hw`)·DMA 메모리(`Mem`)는 트레이트(가짜 칩으로 호스트 시험, `tests_e1000.rs`).
//! 서술자 링 배치는 Realtek 과 같은 [`crate::desc`] (송신 32·수신 128, 버퍼 2 KiB, DMA 81쪽).
//!
//! 구동하는 것: 8254x(QEMU `-device e1000`)·82574L/82583V(QEMU `-device e1000e` 와 PCIe 랜카드). 메인보드 내장 I217/I218/I219 는 PHY 를 ME 와 나눠 쓰는
//! 잠금·초절전 나오기가 필요해 구동하지 않는다(식별만 — [`crate::chips`]).

use crate::chips::{Family, LinkInfo, mac_valid};
use crate::desc::{self, RxVerdict};
use crate::rtl::{Failed, InitError};
use crate::{Hw, Mem, Snapshot};

// 레지스터
const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const EERD: usize = 0x0014;
const MDIC: usize = 0x0020;
const ICR: usize = 0x00C0;
const IMC: usize = 0x00D8;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const TIPG: usize = 0x0410;
const RDBAL: usize = 0x2800;
const RDBAH: usize = 0x2804;
const RDLEN: usize = 0x2808;
const RDH: usize = 0x2810;
const RDT: usize = 0x2818;
const RXDCTL: usize = 0x2828;
const TDBAL: usize = 0x3800;
const TDBAH: usize = 0x3804;
const TDLEN: usize = 0x3808;
const TDH: usize = 0x3810;
const TDT: usize = 0x3818;
const TXDCTL: usize = 0x3828;
const MTA: usize = 0x5200;
const RAL0: usize = 0x5400;
const RAH0: usize = 0x5404;

// CTRL 비트
const CTRL_GIO_MASTER_DISABLE: u32 = 1 << 2;
const CTRL_LRST: u32 = 1 << 3;
const CTRL_ASDE: u32 = 1 << 5;
const CTRL_SLU: u32 = 1 << 6;
const CTRL_ILOS: u32 = 1 << 7;
const CTRL_FRCSPD: u32 = 1 << 11;
const CTRL_FRCDPLX: u32 = 1 << 12;
const CTRL_RST: u32 = 1 << 26;
const CTRL_VME: u32 = 1 << 30;
const CTRL_PHY_RST: u32 = 1 << 31;
// STATUS 비트
const STATUS_FD: u32 = 1;
const STATUS_LU: u32 = 1 << 1;
const STATUS_GIO_MASTER_ENABLE: u32 = 1 << 19;
// RCTL·TCTL
const RCTL_EN: u32 = 1 << 1;
const RCTL_MPE: u32 = 1 << 4;
const RCTL_BAM: u32 = 1 << 15;
const RCTL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;
const TCTL_VAL: u32 = TCTL_EN | TCTL_PSP | (0x0F << 4) | (0x40 << 12);
/// 8254x 구리선: IPGT 8·IPGR1 8·IPGR2 6. 82574: 데이터시트의 최소 합법 값 IPGT 8·IPGR1 2·IPGR2 10.
const TIPG_8254X: u32 = 8 | (8 << 10) | (6 << 20);
const TIPG_82574: u32 = 8 | (2 << 10) | (10 << 20);
/// 82574 의 TXDCTL/RXDCTL: 단위 = 서술자(GRAN), 쓴 서술자를 바로 되쓰기(WTHRESH 1). TXDCTL 비트 22 는 "반드시 1".
const TXDCTL_82574: u32 = (1 << 24) | (1 << 22) | (1 << 16);
const RXDCTL_82574: u32 = (1 << 24) | (1 << 16);
// 송신 서술자 명령 / 상태
const TXD_EOP: u32 = 1;
const TXD_IFCS: u32 = 2;
const TXD_RS: u32 = 8;
const STA_DD: u32 = 1;
const STA_EOP: u32 = 2;
// MDIC
const MDIC_READY: u32 = 1 << 28;
const MDIC_ERROR: u32 = 1 << 30;
const MDIC_OP_WRITE: u32 = 1 << 26;
const MDIC_OP_READ: u32 = 2 << 26;
const PHY_ADDR: u32 = 1;
const PHY_BMCR: u32 = 0;
const PHY_BMCR_ANE_RESTART: u16 = 0x1200;

/// 송신 서술자 둘째 워드(바이트 8..12): 길이 | 명령 << 24
pub const fn tx_word2(len: usize) -> u32 {
    (len as u32 & 0xFFFF) | ((TXD_EOP | TXD_IFCS | TXD_RS) << 24)
}

/// 수신 서술자 판정(워드 2 = 길이·체크섬, 워드 3 = 상태·오류·특수). `SECRC` 로 FCS 는 이미 빠져 있다.
pub fn classify_rx(w2: u32, w3: u32) -> RxVerdict {
    if w3 & STA_DD == 0 {
        return RxVerdict::Pending;
    }
    let errors = (w3 >> 8) & 0xFF;
    let len = (w2 & 0xFFFF) as usize;
    if w3 & STA_EOP == 0 || errors != 0 || !(14..=desc::BUF).contains(&len) {
        return RxVerdict::Bad;
    }
    RxVerdict::Frame(len)
}

/// STATUS 레지스터 해석: 비트 0 전이중, 1 링크, 6~7 속도(0 = 10, 1 = 100, 2·3 = 1000)
pub fn decode_status(v: u32) -> LinkInfo {
    let up = v & STATUS_LU != 0;
    let mbps = if !up {
        0
    } else {
        match (v >> 6) & 3 {
            0 => 10,
            1 => 100,
            _ => 1000,
        }
    };
    LinkInfo { up, full_duplex: v & STATUS_FD != 0, mbps }
}

/// Intel 랜 드라이버 하나(8254x 또는 82574 계열).
pub struct E1000<H: Hw, M: Mem> {
    hw: H,
    mem: M,
    family: Family,
    name: &'static str,
    mac: [u8; 6],
    rx_i: usize,
    tx_prod: usize,
    tx_cons: usize,
    tx_stall_since: u64,
    link: LinkInfo,
    link_poll_us: u64,
    link_down_since: u64,
    kicks: u8,
    last_kick_us: u64,
    service_us: u64,
    last_recover_us: u64,
    dead: bool,
    stats: Snapshot,
}

impl<H: Hw, M: Mem> E1000<H, M> {
    /// 칩을 처음부터 켠다. `family` 는 [`Family::E1000`] 또는 [`Family::E1000e`]. 실패하면 `hw`·`mem` 을 돌려준다.
    pub fn init(hw: H, mem: M, family: Family) -> Result<Self, Failed<H, M>> {
        let fail = |err, hw, mem| Err(Failed { err, hw, mem });
        if !matches!(family, Family::E1000 | Family::E1000e) {
            return fail(InitError::Unsupported, hw, mem);
        }
        if mem.size() < desc::MEM_BYTES {
            return fail(InitError::MemTooSmall, hw, mem);
        }
        if !mem.dev_base().is_multiple_of(256) {
            return fail(InitError::BadMem, hw, mem);
        }
        crate::publish_reset();
        let mut s = Self {
            hw,
            mem,
            family,
            name: if family == Family::E1000 { "Intel 8254x (e1000)" } else { "Intel 82574 (e1000e)" },
            mac: [0; 6],
            rx_i: 0,
            tx_prod: 0,
            tx_cons: 0,
            tx_stall_since: 0,
            link: LinkInfo::default(),
            link_poll_us: 0,
            link_down_since: 0,
            kicks: 0,
            last_kick_us: 0,
            service_us: 0,
            last_recover_us: 0,
            dead: false,
            stats: Snapshot::default(),
        };
        match s.bring_up(true) {
            Ok(()) => {
                s.link_down_since = if s.link.up { 0 } else { s.hw.now_us().max(1) };
                Ok(s)
            }
            Err(err) => Err(Failed { err, hw: s.hw, mem: s.mem }),
        }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    pub fn stats(&self) -> Snapshot {
        self.stats
    }

    fn is_82574(&self) -> bool {
        self.family == Family::E1000e
    }

    // ------------------------------------------------------------ 초기화
    /// 영구 MAC: 주소 레지스터(칩이 리셋 때 EEPROM 에서 불러 옴, "주소 유효" 비트 31) → 안 되면 EEPROM 워드 0~2
    fn read_mac(&self) -> [u8; 6] {
        let (lo, hi) = (self.hw.r32(RAL0), self.hw.r32(RAH0));
        let m = [lo as u8, (lo >> 8) as u8, (lo >> 16) as u8, (lo >> 24) as u8, hi as u8, (hi >> 8) as u8];
        if hi & (1 << 31) != 0 && mac_valid(&m) {
            return m;
        }
        let mut m = [0u8; 6];
        for w in 0..3u32 {
            let v = self.eeprom_word(w).unwrap_or(0xFFFF);
            m[2 * w as usize] = v as u8;
            m[2 * w as usize + 1] = (v >> 8) as u8;
        }
        m
    }

    /// EERD 로 EEPROM 한 워드 읽기(8254x: 주소 << 8·끝 비트 4, 82574: 주소 << 2·끝 비트 1)
    fn eeprom_word(&self, addr: u32) -> Option<u16> {
        let (shift, done) = if self.is_82574() { (2, 1 << 1) } else { (8, 1 << 4) };
        self.hw.w32(EERD, 1 | (addr << shift));
        for _ in 0..1000 {
            let v = self.hw.r32(EERD);
            if v & done != 0 {
                return Some((v >> 16) as u16);
            }
            self.hw.delay_us(10);
        }
        None
    }

    fn bring_up(&mut self, first: bool) -> Result<(), InitError> {
        dstage!("nic.id");
        let st0 = self.hw.r32(STATUS);
        dnote!("nic status={st0:08X} ctrl={:08X} family={:?}", self.hw.r32(CTRL), self.family);
        if st0 == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        // 인터럽트·송수신 끄기, PCIe 마스터 끄기(진행 중인 DMA 가 끝나길 잠깐 기다림), 리셋
        dstage!("nic.reset");
        self.hw.w32(IMC, 0xFFFF_FFFF);
        self.hw.w32(RCTL, 0);
        self.hw.w32(TCTL, TCTL_PSP);
        let _ = self.hw.r32(STATUS);
        self.hw.delay_us(10_000);
        let c = self.hw.r32(CTRL);
        self.hw.w32(CTRL, c | CTRL_GIO_MASTER_DISABLE);
        for _ in 0..200 {
            if self.hw.r32(STATUS) & STATUS_GIO_MASTER_ENABLE == 0 {
                break;
            }
            self.hw.delay_us(10);
        }
        let c = self.hw.r32(CTRL);
        self.hw.w32(CTRL, c | CTRL_RST);
        let t0 = self.hw.now_us();
        while self.hw.r32(CTRL) & CTRL_RST != 0 {
            if self.hw.now_us().saturating_sub(t0) > 200_000 {
                return Err(InitError::ResetTimeout);
            }
            self.hw.delay_us(100);
        }
        self.hw.delay_us(20_000);
        self.hw.w32(IMC, 0xFFFF_FFFF);
        let _ = self.hw.r32(ICR);
        if self.hw.r32(STATUS) == 0xFFFF_FFFF {
            return Err(InitError::NoResponse);
        }
        // 링크 올리기: SLU + 자동 속도 감지, 강제 속도·이중·역전 신호 해제
        let c = self.hw.r32(CTRL);
        self.hw.w32(CTRL, (c | CTRL_SLU | CTRL_ASDE) & !(CTRL_FRCSPD | CTRL_FRCDPLX | CTRL_ILOS | CTRL_LRST | CTRL_VME | CTRL_PHY_RST));
        // MAC
        if first {
            self.mac = self.read_mac();
            dnote!("nic mac={:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", self.mac[0], self.mac[1], self.mac[2], self.mac[3], self.mac[4], self.mac[5]);
            if !mac_valid(&self.mac) {
                return Err(InitError::BadMac);
            }
        }
        let m = self.mac;
        self.hw.w32(RAL0, u32::from(m[0]) | u32::from(m[1]) << 8 | u32::from(m[2]) << 16 | u32::from(m[3]) << 24);
        self.hw.w32(RAH0, u32::from(m[4]) | u32::from(m[5]) << 8 | (1 << 31));
        for i in 0..128 {
            self.hw.w32(MTA + 4 * i, 0);
        }
        // 링
        dstage!("nic.rings");
        self.setup_rings();
        self.poll_link_now();
        self.service_us = self.hw.now_us();
        dnote!("nic e1000 rings ready status={:08X} rctl={:08X} tctl={:08X}", self.hw.r32(STATUS), self.hw.r32(RCTL), self.hw.r32(TCTL));
        Ok(())
    }

    fn setup_rings(&mut self) {
        let base = self.mem.dev_base();
        for i in 0..desc::TX_N {
            let o = desc::tx_desc(i);
            let a = base + desc::tx_buf(i) as u64;
            self.mem.w32(o, a as u32);
            self.mem.w32(o + 4, (a >> 32) as u32);
            self.mem.w32(o + 8, 0);
            self.mem.w32(o + 12, 0);
        }
        for i in 0..desc::RX_N {
            let o = desc::rx_desc(i);
            let a = base + desc::rx_buf(i) as u64;
            self.mem.w32(o, a as u32);
            self.mem.w32(o + 4, (a >> 32) as u32);
            self.mem.w32(o + 8, 0);
            self.mem.w32(o + 12, 0);
        }
        self.tx_prod = 0;
        self.tx_cons = 0;
        self.rx_i = 0;
        self.tx_stall_since = 0;
        let tx = base + desc::TX_RING_OFF as u64;
        self.hw.w32(TDBAL, tx as u32);
        self.hw.w32(TDBAH, (tx >> 32) as u32);
        self.hw.w32(TDLEN, (desc::TX_N * desc::DESC_SIZE) as u32);
        self.hw.w32(TDH, 0);
        self.hw.w32(TDT, 0);
        if self.is_82574() {
            self.hw.w32(TXDCTL, TXDCTL_82574);
            self.hw.w32(RXDCTL, RXDCTL_82574);
        }
        self.hw.w32(TIPG, if self.is_82574() { TIPG_82574 } else { TIPG_8254X });
        self.hw.w32(TCTL, TCTL_VAL);
        let rx = base + desc::RX_RING_OFF as u64;
        self.hw.w32(RDBAL, rx as u32);
        self.hw.w32(RDBAH, (rx >> 32) as u32);
        self.hw.w32(RDLEN, (desc::RX_N * desc::DESC_SIZE) as u32);
        self.hw.w32(RDH, 0);
        self.hw.w32(RDT, 0);
        // 받기 켜기: 방송 받기·모든 다중캐스트·FCS 떼기, 버퍼 2048(BSIZE 0). 켠 뒤 꼬리를 끝으로 올려 서술자를 칩에 준다.
        self.hw.w32(RCTL, RCTL_EN | RCTL_BAM | RCTL_MPE | RCTL_SECRC);
        self.hw.w32(RDT, (desc::RX_N - 1) as u32);
    }

    // ------------------------------------------------------------ PHY (링크 복구용)
    fn mdic(&self, op: u32, reg: u32, data: u16) -> Option<u16> {
        self.hw.w32(MDIC, u32::from(data) | (reg << 16) | (PHY_ADDR << 21) | op);
        for _ in 0..2000 {
            let v = self.hw.r32(MDIC);
            if v & MDIC_READY != 0 {
                return if v & MDIC_ERROR != 0 { None } else { Some(v as u16) };
            }
            self.hw.delay_us(2);
        }
        None
    }

    /// 자동협상을 다시 시작한다(링크가 오래 안 올라올 때)
    fn phy_restart(&self) {
        if let Some(b) = self.mdic(MDIC_OP_READ, PHY_BMCR, 0) {
            let _ = self.mdic(MDIC_OP_WRITE, PHY_BMCR, b | PHY_BMCR_ANE_RESTART);
        }
    }

    // ------------------------------------------------------------ 링크
    fn poll_link_now(&mut self) {
        let now = self.hw.now_us();
        self.link_poll_us = now;
        let l = decode_status(self.hw.r32(STATUS));
        if l.up != self.link.up {
            self.stats.link_changes += 1;
            if l.up {
                self.stats.first |= 1;
                self.link_down_since = 0;
                self.kicks = 0;
            } else {
                self.link_down_since = now.max(1);
            }
        }
        self.link = l;
        self.stats.link_mbps = if l.up { u32::from(l.mbps) } else { 0 };
        self.stats.link_full = l.full_duplex;
        crate::publish(&self.stats);
    }

    /// 케이블이 연결됐나. 칩에는 50 ms 마다만 묻는다. 5 초 넘게 안 올라오면 자동협상을 다시 시작한다(최대 3번, 5 초 간격).
    pub fn link(&mut self) -> bool {
        if self.dead {
            return false;
        }
        let now = self.hw.now_us();
        if now.saturating_sub(self.link_poll_us) >= 50_000 {
            self.poll_link_now();
            if !self.link.up && self.link_down_since != 0 && self.kicks < 3 && now.saturating_sub(self.link_down_since) >= 5_000_000 && now.saturating_sub(self.last_kick_us) >= 5_000_000 {
                self.kicks += 1;
                self.last_kick_us = now;
                self.phy_restart();
            }
        }
        self.link.up
    }

    pub fn link_info(&self) -> LinkInfo {
        self.link
    }

    // ------------------------------------------------------------ 송신
    fn reclaim_tx(&mut self) {
        let mut n = 0;
        while self.tx_cons != self.tx_prod {
            let o = desc::tx_desc(self.tx_cons);
            if self.mem.r32(o + 12) & STA_DD == 0 {
                break;
            }
            self.tx_cons = desc::next(self.tx_cons, desc::TX_N);
            self.stats.tx_ok += 1;
            self.stats.first |= 2;
            n += 1;
        }
        if n > 0 {
            self.tx_stall_since = if self.tx_cons == self.tx_prod { 0 } else { self.hw.now_us().max(1) };
        }
    }

    /// 프레임 하나 보내기(이더넷 머리부터, FCS 제외). 링이 차면(또는 너무 크면, 죽었으면) `false`.
    pub fn tx(&mut self, frame: &[u8]) -> bool {
        if self.dead {
            return false;
        }
        let Some(len) = desc::tx_len(frame.len()) else { return false };
        self.reclaim_tx();
        let next = desc::next(self.tx_prod, desc::TX_N);
        if next == self.tx_cons {
            self.stats.tx_full += 1;
            return false;
        }
        let i = self.tx_prod;
        let b = desc::tx_buf(i);
        self.mem.write(b, frame);
        if len > frame.len() {
            let pad = [0u8; desc::MIN_FRAME];
            self.mem.write(b + frame.len(), &pad[..len - frame.len()]);
        }
        let o = desc::tx_desc(i);
        self.mem.w32(o + 12, 0);
        self.mem.w32(o + 8, tx_word2(len));
        if self.tx_cons == self.tx_prod {
            self.tx_stall_since = self.hw.now_us().max(1);
        }
        self.tx_prod = next;
        self.hw.w32(TDT, next as u32);
        true
    }

    // ------------------------------------------------------------ 수신
    /// 받은 프레임이 있으면 `buf` 에 담고 길이를 돌려준다(FCS 제외). 0 = 없음. 기다리지 않는다. 오류 프레임은 조용히 버린다.
    /// 호출될 때마다(최대 250 µs 에 한 번) 칩 상태를 살피고 필요하면 복구한다.
    pub fn rx(&mut self, buf: &mut [u8]) -> usize {
        if self.dead {
            return 0;
        }
        self.service();
        if self.dead {
            return 0;
        }
        for _ in 0..desc::RX_N {
            let o = desc::rx_desc(self.rx_i);
            // 완료 표시(w3)를 먼저: 길이를 먼저 읽으면 그 사이 끝난 프레임이 길이 0 으로 보여 버려진다
            let w3 = self.mem.r32(o + 12);
            let w2 = self.mem.r32(o + 8);
            match classify_rx(w2, w3) {
                RxVerdict::Pending => return 0,
                RxVerdict::Bad => {
                    self.stats.rx_bad += 1;
                    self.recycle_rx();
                }
                RxVerdict::Frame(n) => {
                    if n > buf.len() {
                        self.stats.rx_bad += 1;
                        self.recycle_rx();
                        continue;
                    }
                    self.mem.read(desc::rx_buf(self.rx_i), &mut buf[..n]);
                    self.recycle_rx();
                    self.stats.rx_ok += 1;
                    self.stats.first |= 4;
                    return n;
                }
            }
        }
        0
    }

    /// 지금 서술자를 칩에 돌려주고(상태 지우기, 꼬리를 이 서술자로) 다음으로
    fn recycle_rx(&mut self) {
        let o = desc::rx_desc(self.rx_i);
        self.mem.w32(o + 8, 0);
        self.mem.w32(o + 12, 0);
        self.hw.w32(RDT, self.rx_i as u32);
        self.rx_i = desc::next(self.rx_i, desc::RX_N);
    }

    // ------------------------------------------------------------ 감시·복구
    fn service(&mut self) {
        let now = self.hw.now_us();
        if now.saturating_sub(self.service_us) < 250 {
            return;
        }
        self.service_us = now;
        if self.hw.r32(STATUS) == 0xFFFF_FFFF {
            self.recover(3, now);
            return;
        }
        // 인터럽트 원인 레지스터는 읽으면 지워진다 — 기록용으로만 본다(수신 넘침은 꼬리를 올려 주면 칩이 이어서 받음)
        self.stats.last_isr = self.hw.r32(ICR);
        self.reclaim_tx();
        if self.tx_stall_since != 0 && now.saturating_sub(self.tx_stall_since) > 1_000_000 {
            self.recover(2, now);
            return;
        }
        crate::publish(&self.stats);
    }

    /// 칩을 처음부터 다시 켠다(링 새로, MAC 유지). 1 초 안에 또 부르면 무시. 실패하면 죽은 것으로 표시한다.
    fn recover(&mut self, why: u32, now: u64) {
        if self.last_recover_us != 0 && now.saturating_sub(self.last_recover_us) < 1_000_000 {
            return;
        }
        self.last_recover_us = now.max(1);
        self.stats.resets += 1;
        self.stats.last_reset_why = why;
        if self.bring_up(false).is_err() {
            self.dead = true;
        }
        self.service_us = self.hw.now_us();
        crate::publish(&self.stats);
    }

    /// 송수신 DMA 를 멈춘다(펌웨어에 돌려주기 전에): 수신·송신 끄고 칩 리셋
    pub fn stop(&mut self) {
        self.hw.w32(RCTL, 0);
        self.hw.w32(TCTL, TCTL_PSP);
        self.hw.w32(IMC, 0xFFFF_FFFF);
        let c = self.hw.r32(CTRL);
        self.hw.w32(CTRL, c | CTRL_GIO_MASTER_DISABLE);
        for _ in 0..200 {
            if self.hw.r32(STATUS) & STATUS_GIO_MASTER_ENABLE == 0 {
                break;
            }
            self.hw.delay_us(10);
        }
        let c = self.hw.r32(CTRL);
        self.hw.w32(CTRL, c | CTRL_RST);
        self.hw.delay_us(20_000);
        self.dead = true;
    }

    /// 메모리를 돌려주려고 칩과 메모리를 꺼낸다(칩은 [`E1000::stop`] 으로 멈춘 뒤에만)
    pub fn into_parts(self) -> (H, M) {
        (self.hw, self.mem)
    }
}

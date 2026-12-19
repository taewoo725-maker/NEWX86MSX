// made in Kim.T.W. 수정일 : 2026-12-19
//! RTL8822CE 드라이버 시험: 가짜 칩(레지스터·DMA·efuse·펌웨어 준비 흉내)으로 켜기 순서·값을 C(`rtwdet.c`)와 대조하고, 스캔·결합·4-way·CCMP 데이터까지 흉내 공유기와 주고받는다.
//! 가짜 칩은 이 드라이버가 이해한 대로만 답하므로 **실제 칩과의 일치는 보장하지 못한다** (RF 보정 준비 비트도 흉내 내지 않아 `rfk_strict` 를 끄고 돌린다).

use super::*;
// 블록 판: 같은 시험을 연결부(호스트 함수 표 → `abi::HostBus`)를 거쳐 돌린다
use crate::abi::testhost::Thru;
use crate::dev::{LinkState, LogSink, WifiLink};
use crate::dot11::SEC_WPA2;
use crate::supp::Supplicant;
use crate::tests::{FakeAp, setup};
use net::Nic;
use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

const DMA_BASE: u32 = 0x1000_0000;

/// 가짜 칩 + 버스
struct FakeBus {
    mem: HashMap<u32, u8>,
    dma: Vec<u8>,
    us: u64,
    log: Vec<String>,
    /// 레지스터 쓰기 기록 (폭, 주소, 값)
    writes: Vec<(u8, u32, u32)>,
    efuse: [u8; 512],
    fw_done: bool,
    rx_hw: u32,
    tx_hw: [u32; 2],
    tx_frames: Vec<(usize, Vec<u8>)>,
    ddma: Vec<(u32, u32, u32)>,
    /// 8723D(8051) 흉내: 펌웨어 창 쓰기를 쪽별로 모음 · 준비 비트 · RF SIPI 0x840/0x844 · LTE 공존 간접 레지스터
    c51: bool,
    fw51_img: Vec<u8>,
    fw51_ready: bool,
    lte: HashMap<u32, u32>,
    /// 송신 서술자 크기(가짜 칩이 프레임을 꺼낼 때)
    txd: usize,
    /// 시험 기록: 버스 호출 하나하나 (블록 대조용 TRACE)
    tr: Vec<String>,
    /// 마지막으로 RF 0x18(경로 A, SIPI 0xC90·0x840)에 쓴 채널 (블록 대조의 공유기 흉내용)
    ch: u8,
}

impl FakeBus {
    fn new(efuse: [u8; 512]) -> Self {
        Self { mem: HashMap::new(), dma: std::vec![0; DMA_NEED + 4096], us: 0, log: Vec::new(), writes: Vec::new(), efuse, fw_done: false, rx_hw: 0, tx_hw: [0; 2], tx_frames: Vec::new(), ddma: Vec::new(), c51: false, fw51_img: Vec::new(), fw51_ready: false, lte: HashMap::new(), txd: 48, tr: Vec::new(), ch: 0 }
    }

    /// 8723D 가짜 칩
    fn new51(efuse: [u8; 512]) -> Self {
        let mut b = Self::new(efuse);
        b.c51 = true;
        b.txd = 40;
        b
    }

    fn adv(&mut self, ms: u32) {
        self.us += u64::from(ms) * 1000;
    }

    fn rb(&self, a: u32) -> u8 {
        let nat = self.mem.get(&a).copied().unwrap_or(0);
        match a {
            0xF0..=0xF3 => (0x0800_3000u32 >> (8 * (a - 0xF0))) as u8, // 컷 3, 2T2R
            0x06 => nat | 0x02,
            0x80 | 0x81 if self.fw_done => [0x78, 0xC0][(a - 0x80) as usize],
            // 8051: 쪽을 하나라도 받으면 검사합 보고(BIT2), 확인 뒤 CPU 를 다시 켜면 FW_READY_LEGACY(0xC6)
            0x80 if self.c51 => nat | if self.fw51_ready { 0xC6 } else if self.fw51_img.is_empty() { 0 } else { 0x04 },
            // LTE 공존 간접 접근 준비 비트(0x7C0 BIT29)
            0x7C3 if self.c51 => nat | 0x20,
            // RF SIPI 읽기: 0x824/0x82C 의 [30:23] 주소를 0x2800/0x2C00 흉내 자리에서
            0x8A0..=0x8A3 | 0x8B8..=0x8BB | 0x8A4..=0x8A7 | 0x8BC..=0x8BF if self.c51 => {
                let path_b = matches!(a, 0x8A4..=0x8A7 | 0x8BC..=0x8BF);
                let ad = (self.rd(if path_b { 0x82C } else { 0x824 }, 4) >> 23) & 0xFF;
                let v = self.rd((if path_b { 0x2C00 } else { 0x2800 }) + ad * 4, 4);
                (v >> (8 * (a & 3))) as u8
            }
            0x3B6 => self.rx_hw as u8,
            0x3B7 => (self.rx_hw >> 8) as u8 & 0xF,
            0x3B2 => self.tx_hw[0] as u8,
            0x3B3 => 0,
            0x3AA => self.tx_hw[1] as u8,
            0x3AB => 0,
            _ => nat,
        }
    }

    fn wb(&mut self, a: u32, v: u8) {
        self.mem.insert(a, v);
    }

    fn rd(&self, a: u32, n: u32) -> u32 {
        (0..n).fold(0, |acc, i| acc | u32::from(self.rb(a + i)) << (8 * i))
    }

    fn wr(&mut self, a: u32, v: u32, n: u32) {
        for i in 0..n {
            self.wb(a + i, (v >> (8 * i)) as u8);
        }
    }

    /// 송신 링 쓰기 끝 표시를 보고 칩이 프레임을 가져간 것으로 친다
    fn tx_kick(&mut self, q: usize, nwp: u32) {
        let idx = (nwp + TXN - 1) % TXN;
        let bdo = if q == 0 { DMA_TXBD0 } else { DMA_TXBD1 } + idx as usize * 16;
        let bd = &self.dma[bdo..bdo + 16];
        let pa = le32(&bd[4..]);
        let len = usize::from(u16::from_le_bytes([bd[8], bd[9]]));
        let off = (pa - DMA_BASE) as usize;
        let fr = self.dma[off + self.txd..off + self.txd + len].to_vec();
        self.tx_frames.push((q, fr));
        self.tx_hw[q] = nwp;
    }

    /// 수신 링 다음 칸에 프레임을 넣는다 (CCK 속도 + PHY 상태 PWDB 를 줄 수 있다)
    fn inject_rx(&mut self, frame: &[u8], rate: u32, pwdb: Option<u8>) {
        let idx = self.rx_hw as usize % RXN as usize;
        let base = DMA_RXBUF + idx * RXBUF;
        let drv = if pwdb.is_some() { 8usize } else { 0 };
        let plen = frame.len() + 4;
        let mut buf = std::vec![0u8; 24 + drv + plen];
        buf[0..4].copy_from_slice(&((plen as u32) | (((drv / 8) as u32) << 16)).to_le_bytes());
        buf[12..16].copy_from_slice(&rate.to_le_bytes());
        if let Some(p) = pwdb {
            buf[25] = p;
        }
        buf[24 + drv..24 + drv + frame.len()].copy_from_slice(frame);
        self.dma[base..base + buf.len()].copy_from_slice(&buf);
        self.rx_hw = (self.rx_hw + 1) % RXN;
    }
}

impl LogSink for FakeBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.tr.push(std::format!("log {a}")); // TRACE
        self.log.push(std::format!("{a}"));
    }
}

impl Bus for FakeBus {
    fn r8(&mut self, off: u32) -> u8 {
        let v = self.rd(off, 1) as u8;
        self.tr.push(std::format!("r8 {off:x} {v:x}")); // TRACE
        v
    }
    fn r16(&mut self, off: u32) -> u16 {
        let v = self.rd(off, 2) as u16;
        self.tr.push(std::format!("r16 {off:x} {v:x}")); // TRACE
        v
    }
    fn r32(&mut self, off: u32) -> u32 {
        let v = self.rd(off, 4);
        self.tr.push(std::format!("r32 {off:x} {v:x}")); // TRACE
        v
    }
    fn w8(&mut self, off: u32, v: u8) {
        self.tr.push(std::format!("w8 {off:x} {v:x}")); // TRACE
        self.writes.push((8, off, u32::from(v)));
        let v = if off == 0x05 || off == 0x208 { v & !1 } else { v }; // 칩이 스스로 끝내는 비트(전원 준비·LLT 초기화)
        if self.c51 && off == 0x80 {
            self.wb(off, v & !0x04); // 검사합 보고 비트는 칩 몫
            return;
        }
        if self.c51 && off == 0x03 && v & 4 != 0 && self.rb(0x80) & 0x02 != 0 && !self.fw51_img.is_empty() {
            self.fw51_ready = true; // MCUFWDL_RDY 뒤 CPU 다시 켬 → 8051 펌웨어 시작
        }
        self.wb(off, v);
    }
    fn w16(&mut self, off: u32, v: u16) {
        self.tr.push(std::format!("w16 {off:x} {v:x}")); // TRACE
        self.writes.push((16, off, u32::from(v)));
        self.wr(off, u32::from(v), 2);
        if off == 0x3B0 {
            self.tx_kick(0, u32::from(v));
        } else if off == 0x3A8 {
            self.tx_kick(1, u32::from(v));
        }
    }
    fn w32(&mut self, off: u32, v: u32) {
        self.tr.push(std::format!("w32 {off:x} {v:x}")); // TRACE
        if (off == 0xC90 || off == 0x840) && (v >> 20) & 0xFF == 0x18 {
            self.ch = v as u8; // TRACE
        }
        self.writes.push((32, off, v));
        if self.c51 {
            match off {
                0x80 => {
                    self.wr(off, v & !0x04, 4);
                    return;
                }
                0x1000..=0x1FFF => {
                    // 펌웨어 창: 쪽 번호 = 0x80[18:16]
                    let page = ((self.rd(0x80, 4) >> 16) & 7) as usize;
                    let at = page * 4096 + (off - 0x1000) as usize;
                    if self.fw51_img.len() < at + 4 {
                        self.fw51_img.resize(at + 4, 0);
                    }
                    self.fw51_img[at..at + 4].copy_from_slice(&v.to_le_bytes());
                    return;
                }
                0x224 => {
                    self.wr(off, v & !(1 << 16), 4); // LLT 자동 초기화는 곧바로 끝남
                    return;
                }
                0x840 | 0x844 => {
                    // SIPI 로 쓴 RF 값을 흉내 자리(0x2800·0x2C00 + 주소*4)에. 경로 A 0x18 의 LCK 비트(15)는 곧바로 끝난 것으로
                    self.wr(off, v, 4);
                    let ad = (v >> 20) & 0xFF;
                    let mut d = v & 0xF_FFFF;
                    if off == 0x840 && ad == 0x18 {
                        d &= !(1 << 15);
                    }
                    self.wr(if off == 0x840 { 0x2800 } else { 0x2C00 } + ad * 4, d, 4);
                    return;
                }
                0x7C0 => {
                    let a = v & 0xFFFF;
                    if v >> 30 == 3 {
                        let d = self.rd(0x7C4, 4);
                        self.lte.insert(a, d);
                    } else {
                        let d = self.lte.get(&a).copied().unwrap_or(0);
                        self.wr(0x7C8, d, 4);
                    }
                    self.wr(off, v, 4);
                    return;
                }
                _ => {}
            }
        }
        match off {
            0x30 if v & (1 << 31) == 0 => {
                // efuse 읽기: 완료 비트 + 데이터
                let a = ((v >> 8) & 0x3FF) as usize;
                let d = self.efuse.get(a).copied().unwrap_or(0xFF);
                self.wr(off, (v & !0xFF) | 1 << 31 | u32::from(d), 4);
            }
            0x1208 => {
                if v & (1 << 31) != 0 {
                    let (src, dst) = (self.rd(0x1200, 4), self.rd(0x1204, 4));
                    self.ddma.push((src, dst, v));
                }
                self.wr(off, v & !(1 << 31) & !(1 << 27), 4); // 곧바로 완료, 검사합 정상
            }
            0xC90 | 0xE90 => {
                // SIPI 로 쓴 RF 값은 직접 읽기 자리(0x2800·0x2C00 + 주소*4)에서 보인다
                self.wr(off, v, 4);
                let base = if off == 0xC90 { 0x2800 } else { 0x2C00 };
                self.wr(base + ((v >> 20) & 0xFF) * 4, v & 0xF_FFFF, 4);
            }
            0x210 if v & 4 != 0 => {
                self.fw_done = true;
                self.wr(off, v, 4);
            }
            _ => self.wr(off, v, 4),
        }
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        self.tr.push(std::format!("dr {off:x} {}", out.len())); // TRACE
        out.copy_from_slice(&self.dma[off..off + out.len()]);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        let h = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)); // TRACE
        self.tr.push(std::format!("dw {off:x} {} {h:016x}", data.len())); // TRACE
        self.dma[off..off + data.len()].copy_from_slice(data);
    }
    fn dma_addr(&self, off: usize) -> u32 {
        DMA_BASE + off as u32
    }
    fn dma_size(&self) -> usize {
        self.dma.len()
    }
    fn ms(&mut self) -> u32 {
        let v = (self.us / 1000) as u32;
        self.tr.push(std::format!("ms {v}")); // TRACE
        v
    }
    fn delay_us(&mut self, us: u32) {
        self.tr.push(std::format!("us {us}")); // TRACE
        self.us += u64::from(us);
    }
}

// ---------------------------------------------------------------- 시험 자료 만들기

/// 논리 efuse 로부터 물리 efuse(512)를 만든다 (블록 8 바이트, 모든 단어 쓰임)
fn make_efuse(logical: &[(usize, u8)]) -> [u8; 512] {
    let mut lg = [0u8; 768];
    let mut used = [false; 96];
    for &(a, v) in logical {
        lg[a] = v;
        used[a / 8] = true;
    }
    let mut ph = [0xFFu8; 512];
    let mut p = 0;
    for blk in 0..96 {
        if !used[blk] {
            continue;
        }
        if blk < 15 {
            ph[p] = (blk as u8) << 4; // 단어 4 개 모두 쓰임
            p += 1;
        } else {
            ph[p] = ((blk & 7) as u8) << 5 | 0x0F;
            ph[p + 1] = ((blk >> 3) as u8) << 4;
            p += 2;
        }
        ph[p..p + 8].copy_from_slice(&lg[blk * 8..blk * 8 + 8]);
        p += 8;
    }
    ph
}

const MAC: [u8; 6] = [0x02, 0x55, 0x66, 0x77, 0x88, 0x99];

fn std_efuse() -> [u8; 512] {
    let mut l: Vec<(usize, u8)> = Vec::new();
    for (i, b) in MAC.iter().enumerate() {
        l.push((0x120 + i, *b));
    }
    l.push((0xB9, 0x2D)); // 수정 발진기 용량
    l.push((0xCA, 0x01)); // RFE
    for i in 0..12 {
        l.push((0x10 + i, 0x40 + i as u8)); // 2.4G 송신 전력(경로 A)
        l.push((0x10 + 42 + i, 0x50 + i as u8)); // 경로 B
    }
    make_efuse(&l)
}

/// 쓸 수 있는 가장 작은 펌웨어 파일: 머리 64 + DMEM 16(+8) + IMEM 8(+8), EMEM 없음
fn synth_fw() -> Vec<u8> {
    let mut f = std::vec![0u8; 64 + 16 + 8 + 8 + 8];
    f[0] = 0x22;
    f[1] = 0x88;
    f[4] = 24;
    f[0x18] = 0;
    f[0x20..0x24].copy_from_slice(&0x8020_0000u32.to_le_bytes());
    f[0x24..0x28].copy_from_slice(&16u32.to_le_bytes());
    f[0x30..0x34].copy_from_slice(&8u32.to_le_bytes());
    f[0x3C..0x40].copy_from_slice(&0x8003_0000u32.to_le_bytes());
    for (i, b) in f.iter_mut().enumerate().skip(64) {
        *b = i as u8;
    }
    f
}

/// 구역 6 개의 PHY 표 (구역 3 은 RFK, 4 = RF-B, 5 = RF-A). 각 구역의 레코드를 직접 준다.
fn synth_phy(secs: [&[(u32, u32)]; 6]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"RTWP");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&6u32.to_le_bytes());
    for s in &secs {
        b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    }
    for s in &secs {
        for &(a, d) in *s {
            b.extend_from_slice(&a.to_le_bytes());
            b.extend_from_slice(&d.to_le_bytes());
        }
    }
    b
}

fn std_phy() -> Vec<u8> {
    synth_phy([
        &[],
        &[(0x0000_0808, 0x1111_2222), (0x1000_0123, 0x55)],
        &[(0x0000_0C50, 0xAABB_CCDD)],
        &[(0x0000_0D00, 0x1)],
        &[(0x2000_0018, 0x000A_BCDE), (0x2000_0000, 0x0012_3456), (0x3000_0064, 100), (0x3000_0000, 50_000)],
        &[(0x2000_0020, 0x0000_0777), (0x2000_0000, 0x0000_0321)],
    ])
}

fn new_rtw<'a>(fw: &'a [u8], phy: &'a [u8], efuse: [u8; 512]) -> Rtw<'a, Thru<FakeBus>> {
    let mut r = Rtw::new(Thru::new(FakeBus::new(efuse)), Files { fw, phy }, &CHIPS[0]);
    r.set_rfk_strict(false);
    r
}

fn pos(w: &[(u8, u32, u32)], x: (u8, u32, u32)) -> Option<usize> {
    w.iter().position(|e| *e == x)
}

// ---------------------------------------------------------------- 시험

#[test]
fn trx_plan_matches_c_reference() {
    // C 기준값(handoff208 의 8822C): 예약 110 · 경계 1938 · 공용 1681 · H2C 큐 1986 쪽 · 크기 0x400
    let c = trx_calc(&TRX_8822C);
    assert_eq!(c, TrxCalc { rsvd: 110, bndy: 1938, pubq: 1681, h2c_addr: 1986 << 7, h2c_size: 0x400 });
    assert_eq!(PWR_ON.len(), 23);
}

#[test]
fn efuse_decode_roundtrip() {
    let ph = std_efuse();
    let mut lg = [0xFFu8; 768];
    let (used, err) = efuse_decode(&ph, &mut lg, 512 - 124, 768);
    assert!(!err && used > 0);
    assert_eq!(&lg[0x120..0x126], &MAC);
    assert_eq!(lg[0xB9], 0x2D);
    assert_eq!(lg[0xCA], 1);
    assert_eq!(lg[0x10 + 42 + 5], 0x55);
    // 블록 번호가 15 이상이면 헤더 2 바이트(0x120 = 블록 36)
    assert!(ph.iter().any(|&b| b & 0x1F == 0x0F));
}

#[test]
fn power_on_then_full_init_with_synthetic_files() {
    let (fw, phy) = (synth_fw(), std_phy());
    let mut r = new_rtw(&fw, &phy, std_efuse());
    assert_eq!(r.start(), DevState::Ready, "log: {:?}", r.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(WifiDev::mac(&r), MAC);
    let b = r.bus();
    // 전원 켜기 표: 첫 쓰기 = 0x2E |= 4 (읽고-바꾸고-쓰기), 그 뒤 0x2D·0x7F·0x05 순서 (C `pwr_on[]` 앞 4 줄)
    let w = &b.writes;
    let p = |off| w.iter().position(|e| e.1 == off && e.0 == 8).unwrap();
    assert!(p(0x1C) < p(0x2E) && p(0x2E) < p(0x2D) && p(0x2D) < p(0x7F));
    // 펌웨어: DMEM → IMEM 두 구역의 DDMA 명령 (소스 = 예약 페이지 + 48, 대상 = 구역 주소, 첫 덩어리는 이어붙임 비트 없음)
    assert_eq!(b.ddma.len(), 2);
    assert_eq!(b.ddma[0], (0x1878_0030, 0x0020_0000, (1 << 29) | (1 << 31) | 24));
    assert_eq!(b.ddma[1], (0x1878_0030, 0x0003_0000, (1 << 29) | (1 << 31) | 16));
    // trxcfg·macinit 값 (C 와 같음)
    let (r608, r4c8, r514, r6a2) = (b.r32(0x608), b.r32(0x4C8), b.r32(0x514), b.r16(0x6A2));
    assert_eq!((r608, r4c8, r514, r6a2), (0xF400_220E, 0x3F3F_08FF, 0x100A_0E0A, 0xFFFF));
    assert_eq!(b.r16(0x204), 1938);
    assert_eq!(b.r32(0x11C), 24576 - 257);
    assert_eq!(b.r32(0x3FC) & (1 << 26), 1 << 26, "컷 D 이상: PCIe interface_cfg");
    // 수신 링: BD 주소·개수, MAC 주소
    assert_eq!((b.r32(0x338), b.r16(0x382)), (DMA_BASE + DMA_RXBD as u32, 128));
    assert_eq!((b.r32(0x610), b.r16(0x614)), (0x7766_5502, 0x9988));
    // 수정 발진기 용량(efuse 0xB9 = 0x2D): 0x1040 의 [23:10]
    let cap = 0x2Du32;
    assert_eq!((b.r32(0x1040) >> 10) & 0x3FFF, cap | (cap << 7));
    // PHY 표: 레코드가 쓴 값, 마지막 채널은 6 (RF 0x18 = 0x...06)
    assert_eq!(b.r32(0xC50), 0xAABB_CCDD);
    assert_eq!(b.rf_read(0, 0x18, 0xfffff) & 0xFF, 6);
    // 로그
    assert!(b.log.iter().any(|l| l.starts_with("RTW.fwrdy res=ok")));
    assert!(b.log.iter().any(|l| l.starts_with("RTW.trx res=ok") && l.contains("rsvd=06e") && l.contains("bndy=0792") && l.contains("pub=0691")));
}

#[test]
fn phy_table_plays_in_order_and_waits() {
    let (fw, phy) = (synth_fw(), std_phy());
    let mut r = new_rtw(&fw, &phy, std_efuse());
    let t0;
    {
        r.begin();
        t0 = r.bus().ms();
    }
    assert_eq!(r.start(), DevState::Ready);
    let b = r.bus();
    let w = &b.writes;
    // BB(구역 1)·AGC(2)·RFK(3) 순서로 32/8 비트 쓰기
    let a = pos(w, (32, 0x808, 0x1111_2222)).unwrap();
    let c = pos(w, (8, 0x123, 0x55)).unwrap();
    let d = pos(w, (32, 0xC50, 0xAABB_CCDD)).unwrap();
    let e = pos(w, (32, 0xD00, 1)).unwrap();
    assert!(a < c && c < d && d < e);
    // RF-B 구역: 주소 0x18 은 경로 B 직접(0x4C00 + 0x18*4), 주소 0 은 SIPI 0x4108. RF-A 구역은 0x3C00 / 0x1808
    let rfb = pos(w, (32, 0x4C00 + 0x18 * 4, 0x000A_BCDE)).unwrap();
    let sipi_b = pos(w, (32, 0x4108, 0x0012_3456)).unwrap();
    let rfa = pos(w, (32, 0x3C00 + 0x20 * 4, 0x777)).unwrap();
    let sipi_a = pos(w, (32, 0x1808, 0x321)).unwrap();
    assert!(e < rfb && rfb < sipi_b && sipi_b < rfa && rfa < sipi_a);
    // RFK 구역 앞 준비 (0x1E24 |= BIT17 …)
    assert!(pos(w, (32, 0x1E24, 1 << 17)).is_some());
    // 대기 50 ms 가 시계에서 실제로 지나감
    assert!(b.ms() - t0 >= 50);
    let l = b.log.iter().find(|l| l.starts_with("RTW.phy res=ok")).unwrap();
    assert!(l.contains("wr=00004") && l.contains("rf=00004"), "{l}");
}

#[test]
fn bad_files_fail_with_codes() {
    let fw = synth_fw();
    // 펌웨어 없음
    let phy0 = std_phy();
    let mut r = new_rtw(&[], &phy0, std_efuse());
    assert_eq!(r.start(), DevState::Failed(FAIL_FWFILE));
    // PHY 표 없음
    let mut r = new_rtw(&fw, &[], std_efuse());
    assert_eq!(r.start(), DevState::Failed(FAIL_PHY));
    // 칩이 응답 없음(모든 FF)은 따로: F0 읽기가 FFFFFFFF
    struct Dead(FakeBus);
    impl LogSink for Dead {
        fn line(&mut self, a: core::fmt::Arguments<'_>) {
            self.0.line(a);
        }
    }
    impl Bus for Dead {
        fn r8(&mut self, _: u32) -> u8 {
            0xFF
        }
        fn r16(&mut self, _: u32) -> u16 {
            0xFFFF
        }
        fn r32(&mut self, _: u32) -> u32 {
            0xFFFF_FFFF
        }
        fn w8(&mut self, _: u32, _: u8) {}
        fn w16(&mut self, _: u32, _: u16) {}
        fn w32(&mut self, _: u32, _: u32) {}
        fn dma_read(&mut self, o: usize, out: &mut [u8]) {
            self.0.dma_read(o, out);
        }
        fn dma_write(&mut self, o: usize, d: &[u8]) {
            self.0.dma_write(o, d);
        }
        fn dma_addr(&self, o: usize) -> u32 {
            self.0.dma_addr(o)
        }
        fn dma_size(&self) -> usize {
            self.0.dma_size()
        }
        fn ms(&mut self) -> u32 {
            self.0.ms()
        }
        fn delay_us(&mut self, us: u32) {
            self.0.delay_us(us);
        }
    }
    let phy = std_phy();
    let mut r = Rtw::new(Thru::new(Dead(FakeBus::new(std_efuse()))), Files { fw: &fw, phy: &phy }, &CHIPS[0]);
    assert_eq!(r.start(), DevState::Failed(FAIL_REGS));
}

#[test]
fn real_firmware_and_phy_files_load_like_c() {
    // 9.0.23 의 실제 파일이 있으면: 펌웨어 3 구역·PHY 표 레코드 수가 C 와 같은지 (없으면 건너뜀)
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../ref/v9.0.23/msxemu/assets/DRV/");
    let (Ok(fw), Ok(phy)) = (std::fs::read(std::format!("{dir}rtw8822c_fw.bin")), std::fs::read(std::format!("{dir}rtw8822c_phy.bin"))) else {
        std::eprintln!("실제 펌웨어/PHY 파일이 없어 건너뜀");
        return;
    };
    let mut r = new_rtw(&fw, &phy, std_efuse());
    assert_eq!(r.start(), DevState::Ready, "{:?}", r.bus().log.last());
    let b = r.bus();
    // DMEM 0x00200000 길이 0x4B80+8, IMEM 0x00030000 0xD330+8, EMEM 0x00100000 0x1F860+8 — 각각 4096 바이트씩 끊어 올림
    let mut per_seg: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut cur = 0u32;
    for &(_, dst, ctl) in &b.ddma {
        let n = ctl & 0x3FFFF;
        if ctl & (1 << 24) == 0 {
            cur = dst;
        }
        let e = per_seg.entry(cur).or_default();
        e.0 += n;
        e.1 += 1;
    }
    assert_eq!(per_seg[&0x0020_0000], (0x4B80 + 8, (0x4B80u32 + 8).div_ceil(0x1000)));
    assert_eq!(per_seg[&0x0003_0000], (0xD330 + 8, (0xD330u32 + 8).div_ceil(0x1000)));
    assert_eq!(per_seg[&0x0010_0000], (0x1F860 + 8, (0x1F860u32 + 8).div_ceil(0x1000)));
    // PHY: 32비트 쓰기 BB 1289 + AGC 450 + RFK 2460 = 4199, RF 쓰기 692 + 773 = 1465 (파일을 직접 센 값)
    let l = b.log.iter().find(|l| l.starts_with("RTW.phy res=ok")).unwrap();
    assert!(l.contains("wr=01067") && l.contains("rf=005b9"), "{l}"); // 0x1067 = 4199, 0x5B9 = 1465
}

// ---------------------------------------------------------------- 스캔·결합·데이터

const BSSID: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];

fn beacon(ssid: &[u8], chan: u8, probe_resp: bool) -> Vec<u8> {
    let mut f = std::vec![0u8; 36];
    f[0] = if probe_resp { 0x50 } else { 0x80 };
    f[4..10].fill(0xFF);
    f[10..16].copy_from_slice(&BSSID);
    f[16..22].copy_from_slice(&BSSID);
    f[34] = 0x11;
    f[35] = 0x04; // ESS + privacy
    f.extend_from_slice(&[0, ssid.len() as u8]);
    f.extend_from_slice(ssid);
    f.extend_from_slice(&[3, 1, chan]);
    f.extend_from_slice(&crate::dot11::own_rsn_ie([0x00, 0x0F, 0xAC, 0x04]));
    f
}

fn run_ms<'a>(r: &mut Rtw<'a, Thru<FakeBus>>, ms: u32) {
    for _ in 0..ms / 10 {
        r.bus().adv(10);
        r.poll(0);
    }
}

fn ready<'a>(fw: &'a [u8], phy: &'a [u8]) -> Rtw<'a, Thru<FakeBus>> {
    let mut r = new_rtw(fw, phy, std_efuse());
    assert_eq!(r.start(), DevState::Ready);
    r
}

#[test]
fn scan_collects_beacons_and_rssi() {
    let (fw, phy) = (synth_fw(), std_phy());
    let mut r = ready(&fw, &phy);
    assert!(r.scan_start());
    assert!(!r.scan_start(), "스캔 중에는 다시 시작 안 함");
    // 1번 채널을 듣는 동안 비콘이 온다(CCK 1M, PWDB 80 → -30 dBm)
    run_ms(&mut r, 20);
    assert_eq!(r.cur_ch, 1);
    r.bus().inject_rx(&beacon(b"HomeAP", 1, false), 0, Some(80));
    r.bus().inject_rx(&beacon(b"HomeAP", 1, true), 0, None);
    run_ms(&mut r, 20);
    assert_eq!(r.aps().len(), 1);
    let a = r.aps().get(0).unwrap();
    assert_eq!((a.ssid(), a.chan, a.sec, a.rssi), (&b"HomeAP"[..], 1, SEC_WPA2, -30));
    // 스캔은 7 바퀴 × 13 채널 × 220 ms ≈ 20 초
    let t0 = r.bus().ms();
    while r.scanning() {
        run_ms(&mut r, 10);
        assert!(r.bus().ms() - t0 < 25_000);
    }
    assert!(r.bus().ms() - t0 > 18_000);
    assert_eq!(r.cur_ch, 6);
    // 스캔 중 probe request 가 MGMT 큐로 나감: 프레임 종류 0x40, 속도 CCK 1M, 와일드카드 SSID
    let probes: Vec<_> = r.bus().tx_frames.iter().filter(|(q, f)| *q == 0 && f[0] == 0x40).collect();
    assert!(probes.len() > 7 * 13 * 2 - 4);
    assert_eq!(&probes[0].1[10..16], &MAC);
    assert_eq!(&probes[0].1[24..26], &[0, 0]);
    // 칩에 쓴 송신 서술자: 첫 낱말 = 길이 | 48<<16 | bmc<<24 | LS<<26 | dis_qselseq<<31, QSEL = 18
    let off = DMA_TXPK0;
    let d0 = le32(&r.bus().dma[off..]);
    assert_eq!(d0, 32 | (48 << 16) | (1 << 24) | (1 << 26) | (1 << 31));
    assert_eq!(le32(&r.bus().dma[off + 4..]), (18 << 8) | (8 << 16));
}

/// 가짜 공유기: 칩이 보낸 관리·데이터 프레임에 답한다. 돌려주는 것: 새로 처리한 프레임 수
fn air(r: &mut Rtw<'_, Thru<FakeBus>>, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    while *seen < r.bus().tx_frames.len() {
        let (q, f) = r.bus().tx_frames[*seen].clone();
        *seen += 1;
        let mut reply: Option<Vec<u8>> = None;
        if q == 0 {
            let mut h = std::vec![0u8; 24];
            h[4..10].copy_from_slice(&MAC);
            h[10..16].copy_from_slice(&BSSID);
            h[16..22].copy_from_slice(&BSSID);
            match f[0] {
                0xB0 => {
                    h[0] = 0xB0;
                    h.extend_from_slice(&[0, 0, 2, 0, 0, 0]); // 개방 인증 응답, 상태 0
                    reply = Some(h);
                }
                0x00 => {
                    h[0] = 0x10;
                    h.extend_from_slice(&[0x11, 0x04, 0, 0, 0x01, 0xC0]); // 능력, 상태 0, AID 1
                    r.bus().inject_rx(&h, 0, None);
                    // 결합 직후 공유기가 메시지 1 을 보낸다
                    let m1 = ap.m1();
                    let mut d = std::vec![0u8; 24];
                    d[0] = 0x08;
                    d[1] = 0x02; // FromDS
                    d[4..10].copy_from_slice(&MAC);
                    d[10..16].copy_from_slice(&BSSID);
                    d[16..22].copy_from_slice(&BSSID);
                    d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                    d.extend_from_slice(&m1);
                    reply = Some(d);
                }
                _ => {}
            }
        } else {
            // 데이터: 암호화 전이면 EAPOL
            let prot = f[1] & 0x40 != 0;
            if !prot && f[24..32] == [0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E] {
                let body = &f[32..];
                let mut d = std::vec![0u8; 24];
                d[0] = 0x08;
                d[1] = 0x02;
                d[4..10].copy_from_slice(&MAC);
                d[10..16].copy_from_slice(&BSSID);
                d[16..22].copy_from_slice(&BSSID);
                d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                if ap.ptk.is_none() {
                    assert!(ap.on_m2(body), "메시지 2 검사");
                    d.extend_from_slice(&ap.m3());
                    reply = Some(d);
                } else {
                    assert!(ap.on_m4(body), "메시지 4 검사");
                    *got_m4 = true;
                }
            } else if prot {
                // 짝 키로 CCMP 복호 → LLC + 이더넷 자료를 위로 올림
                let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
                let a = Aes128::new(&tk);
                let mut out = std::vec![0u8; f.len()];
                let (n, _) = wpa::ccmp_decrypt(&a, &f[..24], &f[24..], &mut out).expect("CCMP 복호");
                uplink.push(out[..n].to_vec());
            }
        }
        if let Some(fr) = reply {
            r.bus().inject_rx(&fr, 4, None);
        }
    }
}

#[test]
fn link_connects_end_to_end_through_rtw_driver() {
    let (fw, phy) = (synth_fw(), std_phy());
    let rtw = new_rtw(&fw, &phy, std_efuse());
    let mut l = WifiLink::new(rtw, 0xABCD);
    l.dev.begin();
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    // setup() 의 공유기는 SSID "HomeAP" 용 PMK
    assert!(l.connect(b"HomeAP", b"correct horse"));
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.state() != LinkState::Connected {
        t += 10;
        l.dev.bus().adv(10);
        l.step(t);
        // 공유기가 1번이 아닌 6번 채널에서 비콘을 낸다
        if l.dev.scanning() && l.dev.cur_ch == 6 && t % 100 < 10 {
            l.dev.bus().inject_rx(&beacon(b"HomeAP", 6, false), 0, Some(70));
        }
        air(&mut l.dev, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), l.dev.bus().log.last());
    }
    assert_eq!(l.state(), LinkState::Connected, "t={t} {:?}", l.dev.bus().log.iter().rev().take(4).collect::<Vec<_>>());
    assert!(m4, "4-way 메시지 4 를 공유기가 받음");
    assert_eq!(l.dev.assoc_state(), AssocState::Done);
    // 결합 뒤 칩에 BSSID·네트워크 종류 설정
    assert_eq!((l.dev.bus().r32(0x618), l.dev.bus().r16(0x61C)), (0x4030_2010, 0x6050));
    assert_eq!(l.dev.bus().r32(0x100) & 0x3_0000, 0x2_0000);
    // 위로 보내기: 이더넷 → CCMP 데이터 프레임 → 공유기가 짝 키로 풀면 LLC + 자료
    let mut eth = std::vec![0u8; 14];
    eth[..6].copy_from_slice(&[0xFF; 6]);
    eth[6..12].copy_from_slice(&MAC);
    eth[12..14].copy_from_slice(&[0x08, 0x06]);
    eth.extend_from_slice(&[7u8; 28]);
    assert!(l.tx(&eth));
    air(&mut l.dev, &mut ap, &mut seen, &mut m4, &mut uplink);
    assert_eq!(uplink.len(), 1);
    assert_eq!(&uplink[0][..8], &[0xAA, 0xAA, 3, 0, 0, 0, 8, 6]);
    assert_eq!(&uplink[0][8..], &[7u8; 28][..]);
    // 아래로 받기: 공유기가 CCMP 로 보낸 유니캐스트 → 이더넷 프레임
    let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
    let a = Aes128::new(&tk);
    let mut h = std::vec![0u8; 24];
    h[0] = 0x08;
    h[1] = 0x42; // FromDS + 보호
    h[4..10].copy_from_slice(&MAC);
    h[10..16].copy_from_slice(&BSSID);
    h[16..22].copy_from_slice(&[0x66; 6]);
    let mut pt = std::vec![0xAA, 0xAA, 3, 0, 0, 0, 8, 0];
    pt.extend_from_slice(&[0x45, 0, 0, 20, 1, 2, 3, 4]);
    let mut enc = std::vec![0u8; pt.len() + 16];
    let n = wpa::ccmp_encrypt(&a, &h, &[1, 0, 0, 0, 0, 0], 0, &pt, &mut enc);
    h.extend_from_slice(&enc[..n]);
    l.dev.bus().inject_rx(&h, 4, None);
    run_ms(&mut l.dev, 10);
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    assert_eq!(n, 14 + 8);
    assert_eq!(&buf[..6], &MAC);
    assert_eq!(&buf[6..12], &[0x66; 6]);
    assert_eq!(&buf[12..14], &[8, 0]);
    assert_eq!(&buf[14..22], &[0x45, 0, 0, 20, 1, 2, 3, 4]);
    // 평문 IP 는 키가 깔린 뒤에는 버린다(EAPOL 만 평문 허용)
    let mut h2 = std::vec![0u8; 24];
    h2[0] = 0x08;
    h2[1] = 0x02;
    h2[4..10].copy_from_slice(&MAC);
    h2[10..16].copy_from_slice(&BSSID);
    h2[16..22].copy_from_slice(&[0x66; 6]);
    h2.extend_from_slice(&pt);
    l.dev.bus().inject_rx(&h2, 4, None);
    run_ms(&mut l.dev, 10);
    assert_eq!(l.rx(&mut buf), 0);
    // 연결 끊김: 공유기의 deauth → 접속 계층이 Failed(FAIL_LINK)
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    l.dev.bus().inject_rx(&dh, 4, None);
    t += 10;
    l.dev.bus().adv(10);
    l.step(t);
    assert_eq!(l.state(), LinkState::Failed(crate::dev::FAIL_LINK));
}

#[test]
fn beacon_loss_marks_link_lost() {
    let (fw, phy) = (synth_fw(), std_phy());
    let mut r = ready(&fw, &phy);
    r.linked = true;
    r.last_bcn = r.bus().ms();
    run_ms(&mut r, 5_000);
    assert!(!r.link_lost());
    run_ms(&mut r, 6_000);
    assert!(r.link_lost());
}

#[test]
fn tx_ring_full_returns_false_and_data_needs_port() {
    let (fw, phy) = (synth_fw(), std_phy());
    let mut r = ready(&fw, &phy);
    // 결합 전에는 보내지 않음
    assert!(!r.tx_eth(&[0u8; 60]));
    // MGMT 큐: 칩이 안 가져가면(hw 인덱스 고정) TXN-1 개에서 가득
    r.bus().tx_hw = [0; 2];
    let fr = beacon(b"x", 1, false);
    let mut n = 0;
    for _ in 0..20 {
        // hw 인덱스를 되감아 칩이 소비하지 않은 것처럼
        let q = r.tx_q(0, &fr, 0);
        r.bus().tx_hw[0] = 0;
        if !q {
            break;
        }
        n += 1;
    }
    assert_eq!(n, (TXN - 1) as usize);
}

#[test]
fn supplicant_unused_import_guard() {
    // 같은 슈퍼 안에서 쓰는 형식이 바뀌면 컴파일 단계에서 알리려는 자리
    let _ = core::mem::size_of::<Supplicant>();
    let _ = core::mem::size_of::<Rtw<'_, Thru<FakeBus>>>();
}

// ---------------------------------------------------------------- RTL8821CE (칩 표 두 번째 줄)

#[test]
fn chip_table_finds_realtek_chips() {
    assert_eq!(find_chip(0x10EC, 0xC822).map(|c| c.kind), Some(Kind::C8822));
    assert_eq!(find_chip(0x10EC, 0xC821).map(|c| c.kind), Some(Kind::C8821));
    assert_eq!(find_chip(0x10EC, 0xB822).map(|c| c.kind), Some(Kind::C8822B));
    assert_eq!(find_chip(0x10EC, 0xD723).map(|c| c.kind), Some(Kind::C8723D));
    assert!(find_chip(0x168C, 0xC821).is_none());
    // C 기준값(handoff208 의 8821C): 예약 52 · 경계 460 · 공용 397 · H2C 큐 500 쪽
    let c = trx_calc(&TRX_8821C);
    assert_eq!(c, TrxCalc { rsvd: 52, bndy: 460, pubq: 397, h2c_addr: 500 << 7, h2c_size: 0x400 });
    // 8822B: 전송 FIFO 2048 쪽, 예약 = 드라이버 8 + 24 + 8 + 8 + 4
    let c = trx_calc(&TRX_8822B);
    assert_eq!(c, TrxCalc { rsvd: 52, bndy: 1996, pubq: 1739, h2c_addr: 2036 << 7, h2c_size: 0x400 });
}

fn efuse_8821() -> [u8; 512] {
    let mut l: Vec<(usize, u8)> = Vec::new();
    for (i, b) in MAC.iter().enumerate() {
        l.push((0xD0 + i, *b)); // 8821C PCIe: MAC 은 논리 0xD0
    }
    l.push((0xB9, 0x2D));
    l.push((0xCA, 0x02)); // RFE 2 = 블루투스 공용 안테나
    l.push((0xC6, 0x03)); // 2.4G BB 스윙 → 0x16a
    for i in 0..12 {
        l.push((0x10 + i, 0x30 + i as u8));
    }
    make_efuse(&l)
}

#[test]
fn rtl8821c_full_init_uses_its_own_values() {
    let mut fw = synth_fw();
    fw[0] = 0x21;
    // 구역 4 개: MAC · BB · AGC · RF-A
    let mut phy = Vec::new();
    phy.extend_from_slice(b"RTWP");
    phy.extend_from_slice(&1u32.to_le_bytes());
    phy.extend_from_slice(&4u32.to_le_bytes());
    let secs: [&[(u32, u32)]; 4] = [&[], &[(0x0000_0A24, 0x1234_5678)], &[(0x0000_0C50, 0xAABB_CCDD)], &[(0x2000_0018, 0x000A_BCDE), (0x2000_0000, 0x0001_2345)]];
    for s in &secs {
        phy.extend_from_slice(&(s.len() as u32).to_le_bytes());
    }
    for s in &secs {
        for &(a, d) in *s {
            phy.extend_from_slice(&a.to_le_bytes());
            phy.extend_from_slice(&d.to_le_bytes());
        }
    }
    let mut r = Rtw::new(Thru::new(FakeBus::new(efuse_8821())), Files { fw: &fw, phy: &phy }, &CHIPS[1]);
    assert_eq!(r.start(), DevState::Ready, "log: {:?}", r.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(WifiDev::mac(&r), MAC);
    assert_eq!(WifiDev::name(&r), "Realtek RTL8821CE");
    let b = r.bus();
    let w = b.writes.clone();
    // 전원 표: 8821C 첫 줄 0x05, 그 뒤 0x300·0x301 (8822C 의 0x2E 는 안 씀), 사전 설정 0x1C 는 전원 표 뒤
    let p = |off| w.iter().position(|e| e.1 == off && e.0 == 8);
    assert!(p(0x2E).is_none());
    assert!(p(0x05).unwrap() < p(0x300).unwrap() && p(0x300).unwrap() < p(0x1C).unwrap());
    // efuse 접근 허용 0xCF = 0x69 → 0
    assert!(pos(&w, (8, 0xCF, 0x69)).unwrap() < pos(&w, (8, 0xCF, 0)).unwrap());
    // 큐 계획·MAC 초기화 (C 8821C 값)
    assert_eq!(b.r16(0x204), 460);
    assert_eq!(b.r32(0x11C), 16384 - 257);
    assert_eq!((b.r32(0x4C8), b.r32(0x514), b.r16(0x6A2), b.r8(0x639)), (0x2008_08FF, 0x1010_0E0A, 0x0FFF, 0x40));
    assert_eq!(b.r32(0x3FC) & (1 << 26), 0, "8821C 는 8822C 의 PCIe interface_cfg 를 안 함");
    // PHY 표 RF-A: 모든 주소를 SIPI 0xC90 으로 (직접 쓰기 0x3C00 없음)
    assert!(pos(&w, (32, 0xC90, (0x18 << 20) | 0xA_BCDE)).is_some());
    assert!(pos(&w, (32, 0xC90, 0x1_2345)).is_some());
    assert!(!w.iter().any(|e| (0x3C00..0x3D00).contains(&e.1) || e.1 == 0x1808));
    // 수정 발진기 용량 0x2D & 0x3F → 0x24[30:25]·0x28[6:1]
    assert_eq!((b.r32(0x24) >> 25) & 0x3F, 0x2D);
    assert_eq!((b.r32(0x28) >> 1) & 0x3F, 0x2D);
    // RF 보정(8822C 전용 0x1E24 등) 없음
    assert!(pos(&w, (32, 0x1E24, 1 << 17)).is_none());
    // 마지막 채널 6: RF 0x18 쓰기가 SIPI 로 (2.4G, 채널 6, 20 MHz 비트 11·10)
    let last18 = w.iter().rev().find(|e| e.1 == 0xC90 && e.2 >> 20 == 0x18).unwrap().2;
    assert_eq!(last18 & 0xFF, 6);
    assert_eq!(last18 & ((1 << 11) | (1 << 10)), (1 << 11) | (1 << 10));
    // 채널 6 CCK 필터 = PHY 표 뒤 읽은 0xA24 값 그대로, BB 스윙(efuse 0xC6 = 3) → 0x16a
    assert_eq!(b.r32(0xA24), 0x1234_5678);
    assert_eq!(b.r32(0xC1C) >> 21, 0x16a);
    // RFE 2 → 블루투스 공용 안테나(BTG) 스위치
    assert_eq!(b.r32(0xCB8) & (1 << 16), 1 << 16);
    // 공존: 무선 전용 표, 송신 일시정지 해제
    assert_eq!((b.r32(0x6C0), b.r32(0x6C8), b.r16(0x522)), (0x5555_5555, 0xf0ff_ffff, 0));
    assert!(b.log.iter().any(|l| l.starts_with("RTW.coex res=ok chip=8821C")));
    // 송신 전력(채널 6 = 그룹 2): CCK efuse 0x12 = 0x32 → 0x2E, OFDM efuse 0x18 = 0x38 → 0x34 (4 낮춤)
    r.set_chan(6);
    let b = r.bus();
    assert_eq!((b.r32(0x1D00), b.r32(0x1D04), b.r32(0x1D34)), (0x2E2E_2E2E, 0x3434_3434, 0x3434_3434));
}

// ---------------------------------------------------------------- RTL8822BE (칩 표 세 번째 줄)

fn efuse_8822b() -> [u8; 512] {
    let mut l: Vec<(usize, u8)> = Vec::new();
    for (i, b) in MAC.iter().enumerate() {
        l.push((0xD0 + i, *b)); // 8822B PCIe: MAC 은 논리 0xD0
    }
    l.push((0xB9, 0x2D));
    l.push((0xCA, 0x05)); // RFE 5 = 내장 FEM 확장
    for i in 0..12 {
        l.push((0x10 + i, 0x30 + i as u8)); // 경로 A
        l.push((0x10 + 42 + i, 0x20 + i as u8)); // 경로 B
    }
    make_efuse(&l)
}

/// 구역 5 개(MAC · BB · AGC · RF-A · RF-B)의 PHY 표
fn phy5(secs: [&[(u32, u32)]; 5]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"RTWP");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&5u32.to_le_bytes());
    for s in &secs {
        b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    }
    for s in &secs {
        for &(a, d) in *s {
            b.extend_from_slice(&a.to_le_bytes());
            b.extend_from_slice(&d.to_le_bytes());
        }
    }
    b
}

#[test]
fn rtl8822b_full_init_picks_table_lines_by_rfe() {
    let fw = synth_fw(); // 8822B 펌웨어 머리도 0x22 0x88
    const IF: u32 = 4 << 28;
    const CHK: (u32, u32) = (5 << 28, 0);
    // BB: IF rfe 2 → ELIF 컷 3·rfe 5 → ELSE → ENDIF (리눅스 표와 같은 꼴). 가짜 칩은 컷 3, efuse RFE 5
    let bb: &[(u32, u32)] = &[
        (IF, 0x8000_0002),
        CHK,
        (0x0000_0C30, 0x2222_2222),
        (IF, 0x9300_0005),
        CHK,
        (0x0000_0C30, 0x5555_5555),
        (0x3000_0000, 2000), // 맞은 갈래 안의 기다림(2 ms)
        (IF, 0xA000_0000),
        (0x0000_0C30, 0xEEEE_EEEE),
        (IF, 0xB000_0000),
        (0x0000_0C34, 0x1234_0000),
        // 두 번째 묶음: 컷 4 는 안 맞고 ELSE 로
        (IF, 0x8400_0005),
        CHK,
        (0x0000_0C38, 0x4444_4444),
        (IF, 0xA000_0000),
        (0x0000_0C38, 0x0E15_E000),
        (IF, 0xB000_0000),
    ];
    let phy = phy5([&[(0x1000_04BD, 0x07)], bb, &[(0x0000_0C50, 0x0000_0020)], &[(0x2000_0018, 0x000A_BCDE)], &[(0x2000_0018, 0x000B_CDEF), (0x2000_0000, 0x0001_2345)]]);
    let mut r = Rtw::new(Thru::new(FakeBus::new(efuse_8822b())), Files { fw: &fw, phy: &phy }, &CHIPS[2]);
    assert_eq!(r.start(), DevState::Ready, "log: {:?}", r.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(WifiDev::mac(&r), MAC);
    assert_eq!(WifiDev::name(&r), "Realtek RTL8822BE");
    let b = r.bus();
    let w = b.writes.clone();
    // 전원 표: 8822B 만의 0x12·0x10A9, 사전 설정 0x1C 는 리눅스처럼 전원 표 앞
    let p = |off| w.iter().position(|e| e.1 == off && e.0 == 8);
    assert!(p(0x1C).unwrap() < p(0x05).unwrap());
    assert!(p(0x12).is_some() && p(0x10A9).is_some());
    // efuse 는 물리 1024 바이트 주소까지 읽는다
    assert!(w.iter().any(|e| e.0 == 32 && e.1 == 0x30 && (e.2 >> 8) & 0x3FF == 1023));
    // 큐 계획
    assert_eq!(b.r16(0x204), 1996);
    assert_eq!(b.r32(0x11C), 24576 - 257);
    // MAC 초기화: 8822B 는 PRECNT(0x4E5)·ACKTO_CCK(0x639) 를 안 쓴다
    assert!(p(0x4E5).is_none() && p(0x639).is_none());
    // PHY 표 조건: RFE 5 갈래만, ELSE 갈래는 두 번째 묶음에서만
    assert!(pos(&w, (32, 0xC30, 0x5555_5555)).is_some());
    assert!(pos(&w, (32, 0xC30, 0x2222_2222)).is_none());
    assert!(pos(&w, (32, 0xC30, 0xEEEE_EEEE)).is_none());
    assert!(pos(&w, (32, 0xC34, 0x1234_0000)).is_some());
    assert!(pos(&w, (32, 0xC38, 0x4444_4444)).is_none());
    assert!(pos(&w, (32, 0xC38, 0x0E15_E000)).is_some());
    // RF 표: 구역 3 = 경로 A → 0xC90, 구역 4 = 경로 B → 0xE90
    assert!(pos(&w, (32, 0xC90, (0x18 << 20) | 0xA_BCDE)).is_some());
    assert!(pos(&w, (32, 0xE90, (0x18 << 20) | 0xB_CDEF)).is_some());
    assert!(pos(&w, (32, 0xE90, 0x1_2345)).is_some());
    assert!(!w.iter().any(|e| (0x3C00..0x3D00).contains(&e.1) || e.1 == 0x1808 || e.1 == 0x1E24));
    // 수정 발진기 용량 0x2D → 0x24[30:25]·0x28[6:1]
    assert_eq!((b.r32(0x24) >> 25) & 0x3F, 0x2D);
    assert_eq!((b.r32(0x28) >> 1) & 0x3F, 0x2D);
    // 2T2R: 송수신 경로 A+B (0x808·0x80C 아래 바이트 0x33), RF 모드 표 한 줄
    assert_eq!(b.r32(0x808) & 0xFF, 0x33);
    assert_eq!(b.r32(0x80C) & 0xFF, 0x33);
    assert!(pos(&w, (32, 0xC90, (0x3f << 20) | 0x4080c)).is_some());
    // 채널 6: RF 0x18 은 두 경로 모두, 2.4G CCK 필터·RFE 5 의 CCA(2R 2G)·송수신 스위치
    let last_a = w.iter().rev().find(|e| e.1 == 0xC90 && e.2 >> 20 == 0x18).unwrap().2;
    let last_b = w.iter().rev().find(|e| e.1 == 0xE90 && e.2 >> 20 == 0x18).unwrap().2;
    assert_eq!((last_a & 0xFF, last_b & 0xFF), (6, 6));
    assert_eq!(last_a & ((1 << 11) | (1 << 10)), (1 << 11) | (1 << 10));
    assert_eq!((b.r32(0xA24), b.r32(0x82C), b.r32(0x830)), (0x384f_6577, 0x75da_8010, 0x97A0_EAAC));
    assert_eq!((b.r32(0xCB0) & 0xFF_FFFF, b.r32(0xEB0) & 0xFF_FFFF, b.r32(0xCA0) & 0xFFFF), (0x745774, 0x745774, 0xa501));
    // 공존: 무선 전용 표, 안테나 스위치 2.4G 무선 쪽, 송신 일시정지 해제
    assert_eq!((b.r32(0x6C0), b.r32(0x6C8), b.r16(0x522)), (0x5555_5555, 0xf0ff_ffff, 0));
    assert_eq!(b.r8(0xCBD) & 3, 2);
    assert!(b.log.iter().any(|l| l.starts_with("RTW.coex res=ok chip=8822B rfe=05")));
    // 송신 전력(채널 6 = 그룹 2): 경로 A CCK 0x32 → 0x2E, OFDM 0x38 → 0x34 · 경로 B CCK 0x22 → 0x1E
    r.set_chan(6);
    let b = r.bus();
    assert_eq!((b.r32(0x1D00), b.r32(0x1D04), b.r32(0x1D3C)), (0x2E2E_2E2E, 0x3434_3434, 0x3434_3434));
    assert_eq!(b.r32(0x1D80), 0x1E1E_1E1E);
}

// ---------------------------------------------------------------- RTL8723DE (칩 표 네 번째 줄, 8051 CPU)

fn efuse_8723d() -> [u8; 512] {
    let mut l: Vec<(usize, u8)> = Vec::new();
    for (i, b) in MAC.iter().enumerate() {
        l.push((0xD0 + i, *b)); // rtw8723xe_efuse: MAC 은 논리 0xD0
    }
    l.push((0x04, 0xE0)); // AFE: 위 4비트 14 → 수정 발진기 GMP·XTA 갈래
    l.push((0xB9, 0x2D)); // 수정 발진기 용량
    l.push((0xC3, 0x01)); // bt_setting: 안테나 같이 씀, 주 안테나
    l.push((0xCA, 0x05)); // RFE (8723D 는 리눅스처럼 무시하고 0 으로 본다)
    for i in 0..12 {
        l.push((0x10 + i, 0x30 + i as u8));
    }
    make_efuse(&l)
}

/// 8051 펌웨어 파일: 머리 32 (서명 0x23D1, 크기 칸) + 본문 `n` 바이트
fn synth_fw51(n: usize) -> Vec<u8> {
    let mut f = std::vec![0u8; 32 + n];
    f[0] = 0xD1;
    f[1] = 0x23;
    f[4] = 0x30; // 판 0x30
    f[0x0C..0x0E].copy_from_slice(&(n as u16).to_le_bytes());
    for (i, b) in f.iter_mut().enumerate().skip(32) {
        *b = (i * 7 + 3) as u8;
    }
    f
}

/// 구역 4 개(MAC · BB · AGC · RF-A)의 PHY 표 — RF 는 리눅스 rtw8723d_rf_a 와 같은 꼴의 조건(컷 3 · PCIe · RFE 0)
fn phy_8723d() -> Vec<u8> {
    const IF: u32 = 4 << 28;
    const CHK: (u32, u32) = (5 << 28, 0);
    let rf: &[(u32, u32)] = &[
        (0x2000_0030, 0x0000_C000),
        (IF, 0x8300_0100),
        CHK,
        (0x2000_0030, 0x0000_E024),
        (IF, 0xA000_0000),
        (0x2000_0030, 0x0000_E000),
        (IF, 0xB000_0000),
        (0x2000_0018, 0x0001_0C01),
        (0x3000_0000, 100),
    ];
    let secs: [&[(u32, u32)]; 4] = [&[(0x1000_0020, 0x13)], &[(0x0000_0C04, 0x0000_3311), (0x3000_0000, 1)], &[(0x0000_0C78, 0xFB00_0001)], rf];
    let mut b = Vec::new();
    b.extend_from_slice(b"RTWP");
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&4u32.to_le_bytes());
    for s in &secs {
        b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    }
    for s in &secs {
        for &(a, d) in *s {
            b.extend_from_slice(&a.to_le_bytes());
            b.extend_from_slice(&d.to_le_bytes());
        }
    }
    b
}

fn new_23d<'a>(fw: &'a [u8], phy: &'a [u8]) -> Rtw<'a, Thru<FakeBus>> {
    Rtw::new(Thru::new(FakeBus::new51(efuse_8723d())), Files { fw, phy }, &CHIPS[3])
}

#[test]
fn rtl8723d_chip_row_and_queue_plan() {
    let c = find_chip(0x10EC, 0xD723).unwrap();
    assert_eq!((c.name, c.label, c.fw_file, c.phy_file), ("Realtek RTL8723DE", "Realtek RTL8723DE (Wi-Fi)", "DRV\\rtw8723d_fw.bin", "DRV\\rtw8723d_phy.bin"));
    assert_eq!((c.kind, c.phy_secs, c.ef_phy_size, c.ef_protect, c.ef_log_size, c.ef_mac), (Kind::C8723D, 4, 512, 97, 512, 0xD0));
    // 리눅스 공식: txff_pg = 32768/128, 예약 = rsvd_drv_pg_num(8051 은 이것만), 공용 = (txff - 예약) - hq - lq - nq - exq - gapq (page_table_8723d[1])
    let txff = 32768 / 128;
    let rsvd = 8;
    let acq = txff - rsvd;
    let (hq, lq, nq, exq, gapq) = (12, 2, 2, 0, 1);
    let pubq = acq - hq - lq - nq - exq - gapq;
    assert_eq!(rtw_chan23d::trx_calc(), (acq, pubq));
    assert_eq!((acq, pubq), (248, 231));
    // 전원 표: 24 줄 (시험 칩 전용 0x68 줄 없음), 첫 줄 0x05 &= ~0x88, 기다림 3 곳
    assert_eq!(rtw_chan23d::PWR_ON.len(), 24);
    assert_eq!(rtw_chan23d::PWR_ON[0], (0x0005, 1, 0x88, 0x00));
    assert!(!rtw_chan23d::PWR_ON.iter().any(|e| e.0 == 0x68));
    assert_eq!(rtw_chan23d::PWR_ON.iter().filter(|e| e.1 == 2).count(), 3);
}

#[test]
fn rtl8723d_fw_header_check() {
    let f = synth_fw51(5000);
    assert_eq!(rtw_chan23d::fw_header_ok(&f), (true, true));
    let mut bad = f.clone();
    bad[1] = 0x88; // 3081 칩 머리
    assert!(!rtw_chan23d::fw_header_ok(&bad).0);
    let mut sz = f.clone();
    sz[0x0C] = 0; // 크기 칸만 다름 → 받되 기록
    assert_eq!(rtw_chan23d::fw_header_ok(&sz), (true, false));
    assert!(!rtw_chan23d::fw_header_ok(&f[..32]).0);
    assert!(!rtw_chan23d::fw_header_ok(&synth_fw51(8 * 4096 + 4)).0, "8 쪽 넘음");
    // 머리 틀리면 켜기 실패
    let phy = phy_8723d();
    let mut r = new_23d(&bad, &phy);
    assert_eq!(r.start(), DevState::Failed(FAIL_FWFILE));
}

#[test]
fn rtl8723d_firmware_pages_are_staged_and_bounded() {
    let fw = synth_fw51(3 * 4096 + 180); // 3 쪽 + 남는 180 바이트
    let phy = phy_8723d();
    let mut r = new_23d(&fw, &phy);
    r.begin();
    let mut most = 0usize;
    let mut t = 0;
    while r.state() == DevState::Starting && t < 20_000 {
        let n0 = r.bus().writes.len();
        r.bus().adv(1);
        r.poll(0);
        let win = r.bus().writes[n0..].iter().filter(|e| (0x1000..0x2000).contains(&e.1)).count();
        most = most.max(win);
        t += 1;
    }
    assert_eq!(r.state(), DevState::Ready, "log: {:?}", r.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(most, 1024, "한 poll 에 한 쪽(4 바이트 쓰기 1024 번)까지만");
    let b = r.bus();
    // 쓴 내용 = 파일 본문 (끝 4 바이트 단위로 0 채움)
    let body = &fw[32..];
    assert_eq!(&b.fw51_img[..body.len()], body);
    assert_eq!(b.fw51_img.len(), 3 * 4096 + 180);
    // 쪽 번호가 0x80[18:16] 에 0 → 1 → 2 → 3 차례로
    let pages: Vec<u32> = b.writes.iter().filter(|e| e.0 == 32 && e.1 == 0x80).map(|e| (e.2 >> 16) & 7).collect();
    let first: Vec<u32> = pages.iter().copied().fold(Vec::new(), |mut v, p| {
        if v.last() != Some(&p) {
            v.push(p);
        }
        v
    });
    assert!(first.starts_with(&[0, 1, 2, 3]), "{first:?}");
    // 순서: CPU 끔 → 켬 → MCUFWDL_EN → ROM_DLEN 끔 → 첫 창 쓰기 … → MCUFWDL_EN 끔 → MCUFWDL_RDY → CPU 다시 켬
    let w = &b.writes;
    let en = pos(w, (8, 0x80, 1)).unwrap();
    let win0 = w.iter().position(|e| e.1 == 0x1000).unwrap();
    let rdy = w.iter().position(|e| e.0 == 32 && e.1 == 0x80 && e.2 & 2 != 0).unwrap();
    assert!(en < win0 && win0 < rdy);
    assert!(w[rdy..].iter().any(|e| e.0 == 8 && e.1 == 0x03 && e.2 & 4 != 0));
    // 0x1000~0x1FFF 에는 펌웨어 낱말만 (3081 칩의 DDMA 0x1200·H2C 0x1330·플랫폼 리셋 0x1080 쓰기 없음): 3 쪽 × 1024 + 180/4
    assert_eq!(w.iter().filter(|e| (0x1000..0x2000).contains(&e.1)).count(), 3 * 1024 + 45);
    assert!(b.log.iter().any(|l| l.starts_with("RTW.dl res=ok chip=8723D pages=4")));
    assert!(b.log.iter().any(|l| l.starts_with("RTW.fwrdy res=ok chip=8723D")));
}

#[test]
fn rtl8723d_full_init_to_ready() {
    let fw = synth_fw51(1000);
    let phy = phy_8723d();
    let mut r = new_23d(&fw, &phy);
    assert_eq!(r.start(), DevState::Ready, "log: {:?}", r.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(WifiDev::mac(&r), MAC);
    assert_eq!(WifiDev::name(&r), "Realtek RTL8723DE");
    let b = r.bus();
    let w = b.writes.clone();
    let p = |off| w.iter().position(|e| e.1 == off && e.0 == 8);
    // 사전 설정(LDO 아님 → SPS 0x83) → 전원 표(0x05 → 0x301 …) → 시스템 설정(0x423 = 0x7F, CR = 0x2FF)
    let sps = pos(&w, (8, 0x7C, 0x83)).unwrap();
    assert!(sps < p(0x05).unwrap() && p(0x05).unwrap() < p(0x301).unwrap());
    assert!(pos(&w, (8, 0x423, 0x7F)).unwrap() < pos(&w, (16, 0x100, 0x2FF)).unwrap());
    // efuse 허용(0xCF = 0x69, ELDR) → 읽기 → 0xCF = 0, 물리 512 바이트까지
    assert!(pos(&w, (8, 0xCF, 0x69)).unwrap() < pos(&w, (8, 0xCF, 0)).unwrap());
    assert!(w.iter().any(|e| e.0 == 16 && e.1 == 0x02 && e.2 & (1 << 12) != 0));
    assert!(w.iter().any(|e| e.0 == 32 && e.1 == 0x30 && (e.2 >> 8) & 0x3FF == 511));
    // 큐 (옛 레지스터): RQPN = LD | hq 12 | lq 2 <<8 | pub 231 <<16, NPQ = nq 2, 경계 248, 수신 FIFO 경계 16384-128-1
    assert_eq!(b.r32(0x200), (1 << 31) | 12 | (2 << 8) | (231 << 16));
    assert_eq!(b.r32(0x214), 2);
    assert_eq!((b.r8(0x114), b.r16(0x116), b.r8(0x209), b.r8(0x424), b.r8(0x425), b.r8(0x45D)), (248, 16255, 248, 248, 248, 248));
    assert_eq!(b.r16(0x10C), 0xC5A0);
    // MAC: TCR, 수신 필터, RCR (리눅스 core_start 값, ADF 끔)
    assert_eq!((b.r32(0x604), b.r16(0x6A2), b.r32(0x608)), (0x3200, 0x0400, 0xF410_400E));
    // PHY 표: MAC 8비트, BB·AGC 32비트, RF 는 SIPI 0x840. 조건: 컷 3·PCIe·RFE 0 갈래만 (efuse RFE 5 는 안 봄)
    assert!(pos(&w, (8, 0x20, 0x13)).is_some());
    assert!(pos(&w, (32, 0xC78, 0xFB00_0001)).is_some());
    assert!(pos(&w, (32, 0x840, (0x30 << 20) | 0xC000)).is_some());
    assert!(pos(&w, (32, 0x840, (0x30 << 20) | 0xE024)).is_some());
    assert!(pos(&w, (32, 0x840, (0x30 << 20) | 0xE000)).is_none());
    assert!(!w.iter().any(|e| matches!(e.1, 0xC90 | 0xE90 | 0x1808 | 0x4108 | 0x1E24)));
    // 표 뒤: 수정 발진기 용량 0x2D → 0x2C[23:12] = cap | cap<<6, AFE 14 갈래, LTR, IGI 0x20
    let cap = 0x2Du32;
    assert_eq!((b.r32(0x2C) >> 12) & 0xFFF, cap | (cap << 6));
    assert_eq!(b.r32(0x2C) & (1 << 28), 1 << 28);
    assert_eq!(b.r32(0x7C) & (3 << 28), 1 << 29);
    assert_eq!((b.r32(0x798), b.r32(0x7A8)), (0x9003_9003, 0x0123_3425));
    assert_eq!(b.r32(0xC50) & 0xFF, 0x20);
    assert_eq!(b.r32(0x800) & (3 << 24), 3 << 24);
    // LCK: 송신 멈춤 → RF 0x18 에 BIT15 → 원래 값 → 송신 재개
    let pause = pos(&w, (8, 0x522, 0xFF)).unwrap();
    let lck = w.iter().position(|e| e.1 == 0x840 && e.2 >> 20 == 0x18 && e.2 & (1 << 15) != 0).unwrap();
    assert!(pause < lck && lck < w.len());
    assert!(b.log.iter().any(|l| l.starts_with("RTW.phy res=ok chip=8723D") && l.contains("lck=ok")));
    // 채널 6: RF 0x18 경로 A(0x840)·B(0x844), A 는 20 MHz 비트 11·10, CCK 필터, BB 20 MHz
    let last_a = w.iter().rev().find(|e| e.1 == 0x840 && e.2 >> 20 == 0x18).unwrap().2;
    let last_b = w.iter().rev().find(|e| e.1 == 0x844 && e.2 >> 20 == 0x18).unwrap().2;
    assert_eq!((last_a & 0xFF, last_b & 0xFF), (6, 6));
    assert_eq!(last_a & (3 << 10), 3 << 10);
    assert_eq!((b.r32(0xA24), b.r32(0xA28), b.r32(0xAAC)), (0x64B8_0C1C, 0x0000_8810, 0x0123_5667));
    assert_eq!(b.r32(0x954) & ((1 << 19) | 0x0F00_0000), (1 << 19) | 0x0A00_0000);
    assert_eq!((b.r32(0x800) & 1, b.r32(0x900) & 1, b.r32(0x668) & 0x180, b.r8(0x483)), (0, 0, 0, 0));
    // 채널은 6 한 번만 (5 GHz 36 번 없음)
    assert_eq!(b.log.iter().filter(|l| l.starts_with("RTW.chan res=ok chip=8723D")).count(), 1);
    // 공존: 0x948 = 0x200(같이 씀·주 안테나), BTG 를 무선이 쥠, 경로 제어권 무선, GNT_BT 낮춤·GNT_WL 높임, LTE 공존 끔, 점수판, 표 1
    assert_eq!(b.r16(0x948), 0x200);
    assert_eq!(b.r8(0x67) & 0x80, 0x80);
    assert_eq!(b.r32(0x70) & (1 << 26), 1 << 26);
    let g38 = b.lte[&0x38];
    assert_eq!(((g38 >> 8) & 0xFF, g38 & 0x80), (0x77, 0));
    assert_eq!((b.lte[&0xA0] & 0xFFFF, b.lte[&0xA4] & 0xFFFF), (0xFFFF, 0xFFFF));
    assert_eq!(b.r16(0xAA), 0x8003);
    assert_eq!((b.r32(0x6C0), b.r32(0x6C4), b.r32(0x6C8), b.r8(0x522)), (0x5555_5555, 0x5555_5555, 0xF0FF_FFFF, 0));
    assert_eq!(b.r8(0x6CF) & 0x08, 0x08);
    assert!(b.log.iter().any(|l| l.starts_with("RTW.coex res=ok chip=8723D bt=01 sel948=0200")));
    // 송신 전력(채널 6 = 그룹 2): CCK efuse 0x12 = 0x32 → 0x2E, OFDM(BW40 기준) 0x18 = 0x38 → 0x34
    assert_eq!(b.r32(0xE08) & 0xFF00, 0x2E00);
    assert_eq!(b.r32(0x86C) & 0xFFFF_FF00, 0x2E2E_2E00);
    assert_eq!((b.r32(0xE00), b.r32(0xE04), b.r32(0xE10), b.r32(0xE14)), (0x3434_3434, 0x3434_3434, 0x3434_3434, 0x3434_3434));
    // 수신 링·MAC 주소는 다른 칩과 같다
    assert_eq!((b.r32(0x338), b.r16(0x382)), (DMA_BASE + DMA_RXBD as u32, 128));
    assert_eq!((b.r32(0x610), b.r16(0x614)), (0x7766_5502, 0x9988));
}

#[test]
fn rtl8723d_channel_and_txpower_on_scan_channel() {
    let fw = synth_fw51(1000);
    let phy = phy_8723d();
    let mut r = new_23d(&fw, &phy);
    assert_eq!(r.start(), DevState::Ready);
    r.set_chan(11);
    let b = r.bus();
    let last_a = b.writes.iter().rev().find(|e| e.1 == 0x840 && e.2 >> 20 == 0x18).unwrap().2;
    assert_eq!(last_a & 0xFF, 11);
    // 채널 11 = 그룹 3: CCK 0x13 = 0x33 → 0x2F, OFDM 0x19 = 0x39 → 0x35
    assert_eq!(b.r32(0xE08) & 0xFF00, 0x2F00);
    assert_eq!(b.r32(0xE00), 0x3535_3535);
    // 14 번: 일본 CCK 필터
    r.set_chan(14);
    assert_eq!((r.bus().r32(0xA24), r.bus().r32(0xAAC)), (0x0000_B81C, 0x0000_3667));
    // efuse 가 비면(0xFF) 리눅스 기본표 0x2D 에서 4 낮춤
    let ef = [0xFFu8; 64];
    let (c, o) = rtw_chan23d::txpwr(r.bus(), &ef, 1);
    assert_eq!((c, o), (0x29, 0x29));
    // 안테나 고르기 (efuse 0xC3)
    assert_eq!([0x01, 0x41, 0x40, 0x00, 0xFF].map(rtw_chan23d::bb_sel_btg), [0x200, 0x80, 0x280, 0, 0x200]);
}

impl FakeBus {
    /// 8723D 수신: PHY 상태 쪽 번호(바이트 24 의 아래 4비트)와 PWDB(바이트 25)를 준다
    fn inject_rx_page(&mut self, frame: &[u8], rate: u32, page: u8, pwdb: u8) {
        let idx = self.rx_hw as usize % RXN as usize;
        self.inject_rx(frame, rate, Some(pwdb));
        self.dma[DMA_RXBUF + idx * RXBUF + 24] = page;
    }
}

#[test]
fn rtl8723d_scan_uses_40_byte_descriptors_and_its_rssi() {
    let fw = synth_fw51(1000);
    let phy = phy_8723d();
    let mut r = new_23d(&fw, &phy);
    assert_eq!(r.start(), DevState::Ready);
    assert!(r.scan_start());
    run_ms(&mut r, 20);
    assert_eq!(r.cur_ch, 1);
    // 쪽 0(CCK): PWDB 80 → 80 - 97 = -17 dBm
    r.bus().inject_rx_page(&beacon(b"HomeAP", 1, false), 0, 0, 80);
    run_ms(&mut r, 20);
    assert_eq!(r.aps().get(0).unwrap().rssi, -17);
    // 쪽 1(OFDM): PWDB 80 → 80 - 110 = -30 dBm (다른 공유기)
    let mut f = beacon(b"Other", 1, false);
    f[10..16].copy_from_slice(&[0x02, 9, 9, 9, 9, 9]);
    f[16..22].copy_from_slice(&[0x02, 9, 9, 9, 9, 9]);
    r.bus().inject_rx_page(&f, 4, 1, 80);
    run_ms(&mut r, 20);
    let o = r.aps().iter().find(|a| a.ssid() == b"Other").copied().unwrap();
    assert_eq!(o.rssi, -30);
    // probe request: 서술자 40 바이트 (첫 낱말 오프셋 40, BD 첫 조각 길이 40, 프레임은 +40)
    let probes: Vec<_> = r.bus().tx_frames.iter().filter(|(q, f)| *q == 0 && f[0] == 0x40).collect();
    assert!(!probes.is_empty());
    assert_eq!(&probes[0].1[10..16], &MAC);
    let d0 = le32(&r.bus().dma[DMA_TXPK0..]);
    assert_eq!(d0, 32 | (40 << 16) | (1 << 24) | (1 << 26) | (1 << 31));
    let bd = &r.bus().dma[DMA_TXBD0..DMA_TXBD0 + 16];
    assert_eq!(u16::from_le_bytes([bd[0], bd[1]]), 40);
    assert_eq!(u16::from_le_bytes([bd[2], bd[3]]), 1, "40 + 32 바이트 = 128 바이트 한 쪽");
    assert_eq!(le32(&bd[12..]), le32(&bd[4..]) + 40);
    // PHY 상태 쪽 번호가 엉뚱하면 기본값
    assert_eq!(rtw_chan23d::rssi(2, 80), None);
    assert_eq!(rtw_chan23d::rssi(0, 0), None);
}

#[test]
fn rtl8723d_real_files_parse_and_load() {
    // 생성한 rtw8723d_phy.bin 과 linux-firmware 의 rtw8723d_fw.bin 이 있으면 가짜 칩으로 끝까지 켠다 (없으면 건너뜀)
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../무선랜에 관한 모든것/펌웨어/");
    let (Ok(fw), Ok(phy)) = (std::fs::read(std::format!("{dir}rtw8723d_fw.bin")), std::fs::read(std::format!("{dir}rtw8723d_phy.bin"))) else {
        std::eprintln!("rtw8723d 파일이 없어 건너뜀");
        return;
    };
    assert_eq!(rtw_chan23d::fw_header_ok(&fw), (true, true));
    // PHY 파일: 구역 4 개, RF 쓰기 수 (조건 갈래 하나는 빠짐)
    assert_eq!(&phy[0..4], b"RTWP");
    assert_eq!(le32(&phy[8..]), 4);
    let n: Vec<u32> = (0..4).map(|i| le32(&phy[12 + 4 * i..])).collect();
    let recs: Vec<(u32, u32)> = phy[28..].chunks(8).map(|c| (le32(c), le32(&c[4..]))).collect();
    assert_eq!(recs.len() as u32, n.iter().sum::<u32>());
    let wr = recs.iter().filter(|r| r.0 >> 28 <= 1).count() as u32;
    let rf = recs.iter().filter(|r| r.0 >> 28 == 2).count() as u32;
    assert!(recs.iter().any(|r| r.0 >> 28 == 4), "조건 줄이 파일에 남아 있음");
    let mut r = new_23d(&fw, &phy);
    assert_eq!(r.start(), DevState::Ready, "{:?}", r.bus().log.iter().rev().take(4).collect::<Vec<_>>());
    let b = r.bus();
    assert_eq!(&b.fw51_img[..fw.len() - 32], &fw[32..]);
    let l = b.log.iter().find(|l| l.starts_with("RTW.phy res=ok chip=8723D")).unwrap();
    assert!(l.contains(&std::format!("wr={wr:05x}")) && l.contains(&std::format!("rf={:05x}", rf - 1)), "{l}");
    // 가짜 칩은 컷 3 → RF 0x30 = 0xE024 갈래
    assert!(pos(&b.writes, (32, 0x840, (0x30 << 20) | 0xE024)).is_some());
    assert!(pos(&b.writes, (32, 0x840, (0x30 << 20) | 0xE000)).is_none());
}

// ================================================================ 블록 대조 (이 블록에서 더함)
// 같은 가짜 칩·같은 입력으로 이 블록(연결부 `abi::HostBus` 를 거침)과 붙박이 드라이버(`wifi` 크레이트, 버스를 바로 씀)를 돌려
// 버스 호출 하나하나(레지스터 읽기·쓰기 값, DMA 읽기·쓰기와 그 내용 지문, 시계·기다림)를 비교한다. 단계 기록 글(`log`)은 붙박이 쪽이
// 제품판(diag 없음)이라 비교에서 뺀다 — 글의 인자로 쓰는 레지스터 읽기는 두 쪽 모두 그대로 일어나므로 버스 기록에 남는다.
// - `block_trace_matches_builtin_record`: 블록 기록이 2026-12-18 붙박이 드라이버 기록(`testdata/trace_expected.txt`)과 같은가 (늘 돎)
// - `block_trace_matches_builtin_live`: 지금의 붙박이 드라이버와 줄마다 비교 (`--ignored` 로 돌림 — 붙박이가 나중에 고쳐지면 달라지는 것이 정상)
//   `RTW_TRACE_WRITE=1` 이면 기록 파일을 새로 쓴다 (블록을 처음 만들 때 한 번).

/// 이 블록이 맡는 장치 (PCI 10EC:____)
const MY_DEV: u16 = 0xD723;

/// 같은 가짜 칩을 붙박이 드라이버에도 꽂는다 (이 블록 쪽 `Bus` 를 그대로 부른다)
impl wifi::dev::LogSink for FakeBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        <Self as LogSink>::line(self, a)
    }
}
impl wifi::rtw_io::Bus for FakeBus {
    fn r8(&mut self, off: u32) -> u8 {
        <Self as Bus>::r8(self, off)
    }
    fn r16(&mut self, off: u32) -> u16 {
        <Self as Bus>::r16(self, off)
    }
    fn r32(&mut self, off: u32) -> u32 {
        <Self as Bus>::r32(self, off)
    }
    fn w8(&mut self, off: u32, v: u8) {
        <Self as Bus>::w8(self, off, v)
    }
    fn w16(&mut self, off: u32, v: u16) {
        <Self as Bus>::w16(self, off, v)
    }
    fn w32(&mut self, off: u32, v: u32) {
        <Self as Bus>::w32(self, off, v)
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        <Self as Bus>::dma_read(self, off, out)
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        <Self as Bus>::dma_write(self, off, data)
    }
    fn dma_addr(&self, off: usize) -> u32 {
        <Self as Bus>::dma_addr(self, off)
    }
    fn dma_size(&self) -> usize {
        <Self as Bus>::dma_size(self)
    }
    fn ms(&mut self) -> u32 {
        <Self as Bus>::ms(self)
    }
    fn delay_us(&mut self, us: u32) {
        <Self as Bus>::delay_us(self, us)
    }
}

/// 두 드라이버를 같은 말로 부르기
trait Drv {
    fn fb(&mut self) -> &mut FakeBus;
    fn go(&mut self) -> String;
    fn poll_(&mut self);
    fn scan_start_(&mut self) -> bool;
    fn scanning_(&self) -> bool;
    fn aps_(&self) -> String;
    fn mac_(&self) -> [u8; 6];
}

fn ap_line(ssid: &[u8], chan: u32, rssi: i32, sec: u8, bssid: &[u8; 6]) -> String {
    std::format!("{}/{chan}/{rssi}/{sec}/{bssid:02x?};", String::from_utf8_lossy(ssid))
}

impl Drv for Rtw<'_, Thru<FakeBus>> {
    fn fb(&mut self) -> &mut FakeBus {
        self.bus()
    }
    fn go(&mut self) -> String {
        std::format!("{:?}", self.start())
    }
    fn poll_(&mut self) {
        WifiDev::poll(self, 0)
    }
    fn scan_start_(&mut self) -> bool {
        WifiDev::scan_start(self)
    }
    fn scanning_(&self) -> bool {
        WifiDev::scanning(self)
    }
    fn aps_(&self) -> String {
        self.aps().iter().map(|a| ap_line(a.ssid(), a.chan, a.rssi, a.sec, &a.bssid)).collect()
    }
    fn mac_(&self) -> [u8; 6] {
        WifiDev::mac(self)
    }
}

impl Drv for wifi::rtw::Rtw<'_, FakeBus> {
    fn fb(&mut self) -> &mut FakeBus {
        self.bus()
    }
    fn go(&mut self) -> String {
        std::format!("{:?}", self.start())
    }
    fn poll_(&mut self) {
        wifi::dev::WifiDev::poll(self, 0)
    }
    fn scan_start_(&mut self) -> bool {
        wifi::dev::WifiDev::scan_start(self)
    }
    fn scanning_(&self) -> bool {
        wifi::dev::WifiDev::scanning(self)
    }
    fn aps_(&self) -> String {
        wifi::dev::WifiDev::aps(self).iter().map(|a| ap_line(a.ssid(), a.chan, a.rssi, a.sec, &a.bssid)).collect()
    }
    fn mac_(&self) -> [u8; 6] {
        wifi::dev::WifiDev::mac(self)
    }
}

/// 두 접속 계층을 같은 말로 부르기
trait Lnk {
    type D: Drv;
    fn d(&mut self) -> &mut Self::D;
    fn begin_(&mut self);
    fn connect_(&mut self, ssid: &[u8], pass: &[u8]) -> bool;
    fn step_(&mut self, now: u32);
    fn st(&self) -> String;
    fn tx_(&mut self, f: &[u8]) -> bool;
    fn rx_(&mut self, b: &mut [u8]) -> usize;
}

impl<'a> Lnk for WifiLink<Rtw<'a, Thru<FakeBus>>> {
    type D = Rtw<'a, Thru<FakeBus>>;
    fn d(&mut self) -> &mut Self::D {
        &mut self.dev
    }
    fn begin_(&mut self) {
        self.dev.begin()
    }
    fn connect_(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        self.connect(ssid, pass)
    }
    fn step_(&mut self, now: u32) {
        self.step(now)
    }
    fn st(&self) -> String {
        std::format!("{:?}", self.state())
    }
    fn tx_(&mut self, f: &[u8]) -> bool {
        Nic::tx(self, f)
    }
    fn rx_(&mut self, b: &mut [u8]) -> usize {
        Nic::rx(self, b)
    }
}

impl<'a> Lnk for wifi::dev::WifiLink<wifi::rtw::Rtw<'a, FakeBus>> {
    type D = wifi::rtw::Rtw<'a, FakeBus>;
    fn d(&mut self) -> &mut Self::D {
        &mut self.dev
    }
    fn begin_(&mut self) {
        self.dev.begin()
    }
    fn connect_(&mut self, ssid: &[u8], pass: &[u8]) -> bool {
        self.connect(ssid, pass)
    }
    fn step_(&mut self, now: u32) {
        self.step(now)
    }
    fn st(&self) -> String {
        std::format!("{:?}", self.state())
    }
    fn tx_(&mut self, f: &[u8]) -> bool {
        Nic::tx(self, f)
    }
    fn rx_(&mut self, b: &mut [u8]) -> usize {
        Nic::rx(self, b)
    }
}

fn tick<D: Drv>(r: &mut D, ms: u32) {
    for _ in 0..ms / 10 {
        r.fb().adv(10);
        r.poll_();
    }
}

/// 가짜 공유기 (`air` 와 같은 일, 두 드라이버 공용)
fn air2<D: Drv>(r: &mut D, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    while *seen < r.fb().tx_frames.len() {
        let (q, f) = r.fb().tx_frames[*seen].clone();
        *seen += 1;
        let mut reply: Option<Vec<u8>> = None;
        let hdr = |t: u8| {
            let mut h = std::vec![0u8; 24];
            h[0] = t;
            h[4..10].copy_from_slice(&MAC);
            h[10..16].copy_from_slice(&BSSID);
            h[16..22].copy_from_slice(&BSSID);
            h
        };
        if q == 0 {
            match f[0] {
                0xB0 => {
                    let mut h = hdr(0xB0);
                    h.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
                    reply = Some(h);
                }
                0x00 => {
                    let mut h = hdr(0x10);
                    h.extend_from_slice(&[0x11, 0x04, 0, 0, 0x01, 0xC0]);
                    r.fb().inject_rx(&h, 0, None);
                    let mut d = hdr(0x08);
                    d[1] = 0x02;
                    d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                    d.extend_from_slice(&ap.m1());
                    reply = Some(d);
                }
                _ => {}
            }
        } else {
            let prot = f[1] & 0x40 != 0;
            if !prot && f.len() >= 32 && f[24..32] == [0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E] {
                let body = &f[32..];
                let mut d = hdr(0x08);
                d[1] = 0x02;
                d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                if ap.ptk.is_none() {
                    if ap.on_m2(body) {
                        d.extend_from_slice(&ap.m3());
                        reply = Some(d);
                    }
                } else if ap.on_m4(body) {
                    *got_m4 = true;
                }
            } else if prot && let Some(p) = ap.ptk {
                let tk: [u8; 16] = p[32..48].try_into().unwrap();
                let a = Aes128::new(&tk);
                let mut out = std::vec![0u8; f.len()];
                if let Some((n, _)) = wpa::ccmp_decrypt(&a, &f[..24], &f[24..], &mut out) {
                    uplink.push(out[..n].to_vec());
                }
            }
        }
        if let Some(fr) = reply {
            r.fb().inject_rx(&fr, 4, None);
        }
    }
}

/// 켜기 + 찾기: 1번 채널 비콘(PWDB 80)·probe 응답, 찾기가 끝날 때까지
fn sc_scan<D: Drv>(r: &mut D) -> String {
    let st = r.go();
    let s0 = r.scan_start_();
    tick(r, 20);
    r.fb().inject_rx(&beacon(b"HomeAP", 1, false), 0, Some(80));
    r.fb().inject_rx(&beacon(b"HomeAP", 1, true), 0, None);
    let mut n = 0u32;
    while r.scanning_() && n < 3000 {
        tick(r, 10);
        n += 1;
    }
    let probes = r.fb().tx_frames.iter().filter(|(q, f)| *q == 0 && f[0] == 0x40).count();
    std::format!("{st} scan={s0} steps={n} probes={probes} aps={}", r.aps_())
}

/// 켜기 → 찾기 → 인증·결합 → 4-way → CCMP 보내기·받기 → 공유기의 deauth
fn sc_connect<L: Lnk>(l: &mut L) -> String {
    l.begin_();
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    let c = l.connect_(b"HomeAP", b"correct horse");
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.st() != "Connected" {
        t += 10;
        l.d().fb().adv(10);
        l.step_(t);
        if l.d().scanning_() && l.d().fb().ch == 6 && t % 100 < 10 {
            l.d().fb().inject_rx(&beacon(b"HomeAP", 6, false), 0, Some(70));
        }
        air2(l.d(), &mut ap, &mut seen, &mut m4, &mut uplink);
        if l.st().starts_with("Failed") || l.st() == "NotFound" {
            break;
        }
    }
    let joined = std::format!("connect={c} t={t} st={} m4={m4}", l.st());
    // 위로: 이더넷 → CCMP
    let mut eth = std::vec![0u8; 14];
    eth[..6].copy_from_slice(&[0xFF; 6]);
    eth[6..12].copy_from_slice(&MAC);
    eth[12..14].copy_from_slice(&[0x08, 0x06]);
    eth.extend_from_slice(&[7u8; 28]);
    let txok = l.tx_(&eth);
    air2(l.d(), &mut ap, &mut seen, &mut m4, &mut uplink);
    // 아래로: CCMP 유니캐스트 → 이더넷
    let mut got = 0;
    if let Some(p) = ap.ptk {
        let tk: [u8; 16] = p[32..48].try_into().unwrap();
        let a = Aes128::new(&tk);
        let mut h = std::vec![0u8; 24];
        h[0] = 0x08;
        h[1] = 0x42;
        h[4..10].copy_from_slice(&MAC);
        h[10..16].copy_from_slice(&BSSID);
        h[16..22].copy_from_slice(&[0x66; 6]);
        let mut pt = std::vec![0xAA, 0xAA, 3, 0, 0, 0, 8, 0];
        pt.extend_from_slice(&[0x45, 0, 0, 20, 1, 2, 3, 4]);
        let mut enc = std::vec![0u8; pt.len() + 16];
        let n = wpa::ccmp_encrypt(&a, &h, &[1, 0, 0, 0, 0, 0], 0, &pt, &mut enc);
        h.extend_from_slice(&enc[..n]);
        l.d().fb().inject_rx(&h, 4, None);
        tick(l.d(), 10);
        let mut buf = [0u8; 1600];
        got = l.rx_(&mut buf);
    }
    // 끊김: deauth
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    l.d().fb().inject_rx(&dh, 4, None);
    l.d().fb().adv(10);
    l.step_(t + 10);
    std::format!("{joined} tx={txok} up={} rx={got} after_deauth={}", uplink.len(), l.st())
}

/// 이 칩의 시험 입력 (가짜 칩 + 펌웨어 + PHY 표) — 붙박이 시험의 칩별 입력과 같은 값
fn my_bus() -> FakeBus {
    match MY_DEV {
        0xC821 => FakeBus::new(efuse_8821()),
        0xB822 => FakeBus::new(efuse_8822b()),
        0xD723 => FakeBus::new51(efuse_8723d()),
        _ => FakeBus::new(std_efuse()),
    }
}

fn my_synth_files() -> (Vec<u8>, Vec<u8>) {
    match MY_DEV {
        0xC821 => {
            let mut fw = synth_fw();
            fw[0] = 0x21;
            let mut phy = Vec::new();
            phy.extend_from_slice(b"RTWP");
            phy.extend_from_slice(&1u32.to_le_bytes());
            phy.extend_from_slice(&4u32.to_le_bytes());
            let secs: [&[(u32, u32)]; 4] = [&[], &[(0x0000_0A24, 0x1234_5678)], &[(0x0000_0C50, 0xAABB_CCDD)], &[(0x2000_0018, 0x000A_BCDE), (0x2000_0000, 0x0001_2345)]];
            for s in &secs {
                phy.extend_from_slice(&(s.len() as u32).to_le_bytes());
            }
            for s in &secs {
                for &(a, d) in *s {
                    phy.extend_from_slice(&a.to_le_bytes());
                    phy.extend_from_slice(&d.to_le_bytes());
                }
            }
            (fw, phy)
        }
        0xB822 => {
            const IF: u32 = 4 << 28;
            const CHK: (u32, u32) = (5 << 28, 0);
            let bb: &[(u32, u32)] = &[(IF, 0x8000_0002), CHK, (0x0000_0C30, 0x2222_2222), (IF, 0x9300_0005), CHK, (0x0000_0C30, 0x5555_5555), (0x3000_0000, 2000), (IF, 0xA000_0000), (0x0000_0C30, 0xEEEE_EEEE), (IF, 0xB000_0000), (0x0000_0C34, 0x1234_0000)];
            (synth_fw(), phy5([&[(0x1000_04BD, 0x07)], bb, &[(0x0000_0C50, 0x0000_0020)], &[(0x2000_0018, 0x000A_BCDE)], &[(0x2000_0018, 0x000B_CDEF), (0x2000_0000, 0x0001_2345)]]))
        }
        _ => (synth_fw51(1000), phy_8723d()),
    }
}

/// 실제 펌웨어·PHY 파일 (무선랜 자료 폴더에 있으면)
fn my_real_files() -> Option<(Vec<u8>, Vec<u8>)> {
    let base = match MY_DEV {
        0xC821 => "rtw8821c",
        0xB822 => "rtw8822b",
        _ => "rtw8723d",
    };
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../무선랜에 관한 모든것/펌웨어/");
    Some((std::fs::read(std::format!("{dir}{base}_fw.bin")).ok()?, std::fs::read(std::format!("{dir}{base}_phy.bin")).ok()?))
}

/// 버스 기록에서 단계 기록 글을 뺀 것
fn bus_lines(fb: &FakeBus) -> Vec<String> {
    fb.tr.iter().filter(|l| !l.starts_with("log ")).cloned().collect()
}

fn fnv(lines: &[String]) -> u64 {
    lines.iter().flat_map(|l| l.bytes().chain(core::iter::once(b'\n'))).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// 시나리오 이름들 (`start_real` 은 실제 파일이 있을 때만)
const SCENARIOS: [&str; 4] = ["start", "start_real", "scan", "connect"];

fn files_for(sc: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    if sc == "start_real" { my_real_files() } else { Some(my_synth_files()) }
}

/// 이 블록(연결부를 거침)으로 시나리오 하나 → (요약, 버스 기록)
fn block_run(sc: &str, fw: &[u8], phy: &[u8]) -> (String, Vec<String>) {
    let chip = find_chip(0x10EC, MY_DEV).unwrap();
    let mut r = Rtw::new(Thru::new(my_bus()), Files { fw, phy }, chip);
    match sc {
        "scan" => (sc_scan(&mut r), bus_lines(r.fb())),
        "connect" => {
            let mut l = WifiLink::new(r, 0xABCD);
            let s = sc_connect(&mut l);
            (s, bus_lines(l.d().fb()))
        }
        _ => {
            let s = std::format!("{} mac={:02x?}", r.go(), r.mac_());
            (s, bus_lines(r.fb()))
        }
    }
}

/// 붙박이 드라이버(wifi 크레이트, 버스를 바로 씀)로 같은 시나리오
fn builtin_run(sc: &str, fw: &[u8], phy: &[u8]) -> (String, Vec<String>) {
    let chip = wifi::rtw::find_chip(0x10EC, MY_DEV).unwrap();
    let mut r = wifi::rtw::Rtw::new(my_bus(), wifi::rtw::Files { fw, phy }, chip);
    match sc {
        "scan" => (sc_scan(&mut r), bus_lines(r.fb())),
        "connect" => {
            let mut l = wifi::dev::WifiLink::new(r, 0xABCD);
            let s = sc_connect(&mut l);
            (s, bus_lines(l.d().fb()))
        }
        _ => {
            let s = std::format!("{} mac={:02x?}", r.go(), r.mac_());
            (s, bus_lines(r.fb()))
        }
    }
}

const TRACE_RECORD: &str = include_str!("../testdata/trace_expected.txt");

fn record_line(sc: &str, sum: &str, tr: &[String]) -> String {
    std::format!("{sc} lines={} fnv={:016x} sum={sum}", tr.len(), fnv(tr))
}

#[test]
fn block_trace_matches_builtin_record() {
    let mut checked = 0;
    for sc in SCENARIOS {
        let Some((fw, phy)) = files_for(sc) else {
            std::eprintln!("{sc}: 실제 파일이 없어 건너뜀");
            continue;
        };
        let want = TRACE_RECORD.lines().find(|l| l.split(' ').next() == Some(sc)).unwrap_or_else(|| panic!("기록에 {sc} 없음"));
        let (sum, tr) = block_run(sc, &fw, &phy);
        assert!(tr.len() > 100, "{sc}: 버스 기록이 너무 짧음 {}", tr.len());
        assert_eq!(record_line(sc, &sum, &tr), want, "{sc}: 붙박이 드라이버 기록과 다름");
        checked += 1;
    }
    assert!(checked >= 3);
    // 켜기·찾기·접속이 가짜 칩에서 끝까지 갔는가 (기록이 실패 상태를 담고 있지 않게)
    assert!(TRACE_RECORD.lines().any(|l| l.starts_with("start ") && l.contains("sum=Ready")));
    assert!(TRACE_RECORD.lines().any(|l| l.starts_with("scan ") && l.contains("aps=HomeAP/1/")));
    assert!(TRACE_RECORD.lines().any(|l| l.starts_with("connect ") && l.contains("st=Connected m4=true tx=true up=1 rx=22")));
}

#[test]
#[ignore = "지금의 붙박이 드라이버와 줄마다 비교 (붙박이가 나중에 고쳐지면 달라지는 것이 정상) — RTW_TRACE_WRITE=1 이면 기록 파일을 새로 씀"]
fn block_trace_matches_builtin_live() {
    let mut out = String::new();
    for sc in SCENARIOS {
        let Some((fw, phy)) = files_for(sc) else {
            std::eprintln!("{sc}: 실제 파일이 없어 건너뜀");
            continue;
        };
        let (bs, bt) = block_run(sc, &fw, &phy);
        let (ws, wt) = builtin_run(sc, &fw, &phy);
        if let Some(i) = (0..bt.len().min(wt.len())).find(|&i| bt[i] != wt[i]) {
            panic!("{sc}: {i} 번째 버스 호출이 다름: 블록 `{}` / 붙박이 `{}`", bt[i], wt[i]);
        }
        assert_eq!(bt.len(), wt.len(), "{sc}: 버스 호출 수가 다름");
        assert_eq!(bs, ws, "{sc}: 결과 요약이 다름");
        std::eprintln!("{sc}: 같음 ({} 호출) {bs}", bt.len());
        out.push_str(&record_line(sc, &bs, &bt));
        out.push('\n');
    }
    if std::env::var("RTW_TRACE_WRITE").is_ok() {
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/trace_expected.txt"), out).unwrap();
    }
}

// ---------------------------------------------------------------- 연결부 표 (drvabi v1)

#[test]
fn abi_table_v1_for_this_chip() {
    use crate::abi::{IDS, NAME, TABLE, entry};
    use drvabi::{ABI_V1, CLASS_WIFI, DEV_READY, DRV_MAGIC, DrvApi, DrvFiles, ENTRY_MAGIC, FileRef, MAX_FILES, PciId, unpack};
    // 진입점: 표지·판이 맞을 때만 표 주소
    assert_eq!(entry(ENTRY_MAGIC, 1), &TABLE.0 as *const DrvApi as usize);
    assert_eq!(entry(0, 1), 0);
    assert_eq!(entry(ENTRY_MAGIC, 0), 0);
    let t = &TABLE.0;
    assert_eq!((t.magic, t.abi_version, t.size as usize, t.class, t.drv_version), (DRV_MAGIC, ABI_V1, core::mem::size_of::<DrvApi>(), CLASS_WIFI, 1));
    // 이름 = 붙박이 칩 표의 label, 장치 = 이 칩 하나
    let row = find_chip(0x10EC, MY_DEV).unwrap();
    assert_eq!(NAME, row.label);
    assert_eq!(NAME, wifi::rtw::find_chip(0x10EC, MY_DEV).unwrap().label);
    assert_eq!((t.name, t.name_len), (NAME.as_ptr(), NAME.len()));
    assert_eq!(IDS, [PciId { vendor: 0x10EC, device: MY_DEV }]);
    assert_eq!((t.ids, t.ids_len), (IDS.as_ptr(), 1));
    // 자원: 붙박이 rtw 갈래와 같음 (BAR2, 앞 64 KiB UC, DMA 2 MiB 4 GiB 아래)
    assert_eq!((t.bar, t.dma_below_4g, t.bar_uc_bytes, t.dma_bytes), (2, 1, 0x1_0000, 512 * 4096));
    assert!(t.dma_bytes as usize >= DMA_NEED);
    assert!(t.reserved.iter().all(|&r| r == 0));
    // 표의 함수로 끝까지: open → start(Ready) → MAC → 찾기 시작 → 끄기
    let (fw, phy) = my_synth_files();
    let (fw, phy): (&'static [u8], &'static [u8]) = (std::vec::Vec::leak(fw), std::vec::Vec::leak(phy));
    let bus: &'static mut FakeBus = std::boxed::Box::leak(std::boxed::Box::new(my_bus()));
    let api: &'static drvabi::HostApi = std::boxed::Box::leak(std::boxed::Box::new(crate::abi::testhost::host_api(bus as *mut FakeBus)));
    let mut files = DrvFiles { count: 2, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    files.files[0] = FileRef { ptr: fw.as_ptr(), len: fw.len() };
    files.files[1] = FileRef { ptr: phy.as_ptr(), len: phy.len() };
    assert_eq!((t.open)(core::ptr::null(), &files), -1, "호스트 표 없음");
    assert_eq!((t.open)(api, &files), 0);
    assert_eq!((t.set_opt)(99, 1), 0, "모르는 설정");
    assert_eq!(unpack((t.start)()).0, DEV_READY);
    assert_eq!(unpack((t.state)()).0, DEV_READY);
    let mut m = [0u8; 6];
    (t.mac)(m.as_mut_ptr());
    assert_eq!(m, MAC);
    assert_eq!((t.scan_start)(), 1);
    assert_eq!((t.scanning)(), 1);
    assert_eq!((t.ap_count)(), 0);
    (t.power_off)();
}

// ---------------------------------------------------------------- 빌드한 .DRV 파일 그대로 (호스트 Windows)

#[cfg(windows)]
#[allow(unsafe_code)]
mod real_drv {
    use super::*;
    use drvabi::{CLASS_LAN, CLASS_WIFI, DEV_READY, DrvFiles, FileRef, MAX_FILES, PciId, unpack};
    use std::boxed::Box;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, ty: u32, prot: u32) -> *mut core::ffi::c_void;
    }

    /// 실행할 수 있는 메모리 (시험 끝까지 풀지 않음)
    fn exec_mem(n: usize) -> &'static mut [u8] {
        // SAFETY: MEM_COMMIT|MEM_RESERVE, PAGE_EXECUTE_READWRITE
        let p = unsafe { VirtualAlloc(core::ptr::null_mut(), n, 0x3000, 0x40) } as *mut u8;
        assert!(!p.is_null());
        // SAFETY: 방금 받은 n 바이트
        unsafe { core::slice::from_raw_parts_mut(p, n) }
    }

    /// `tools\build_drv.ps1` 이 만든 이 블록의 .DRV 를 관리자(`drvmgr`)의 PE 적재기로 올리고, 함수 표로 가짜 칩을 켠다.
    /// 버스 기록이 붙박이 드라이버 기록(`start` 줄)과 같아야 한다. 파일: `DRV_FILE` 또는 무선랜 자료 폴더의 블록 폴더 (없으면 건너뜀).
    #[test]
    fn built_drv_file_matches_builtin_record() {
        let name = crate::abi::NAME.trim_start_matches("Realtek ").trim_end_matches(" (Wi-Fi)");
        let path = std::env::var("DRV_FILE").unwrap_or_else(|_| std::format!("{}/../../../무선랜에 관한 모든것/블록/WIFI/{name}/{name}_v1.DRV", env!("CARGO_MANIFEST_DIR")));
        let Ok(img) = std::fs::read(&path) else {
            std::eprintln!("{path} 가 없어 건너뜀");
            return;
        };
        let img: &'static [u8] = Box::leak(img.into_boxed_slice());
        let info = drvmgr::pe::parse(img).unwrap();
        // 다른 종류로 올리려 하면 거절
        // SAFETY: 실행 메모리, 시험 끝까지 둔다
        let e = unsafe { drvmgr::load::load(img, exec_mem(info.image_size), CLASS_LAN) };
        assert!(e.is_err(), "종류 검사");
        // SAFETY: 위와 같음
        let l = unsafe { drvmgr::load::load(img, exec_mem(info.image_size), CLASS_WIFI) }.unwrap();
        assert_eq!((l.abi, l.class, l.name), (1, CLASS_WIFI, crate::abi::NAME));
        assert_eq!(l.ids, [PciId { vendor: 0x10EC, device: MY_DEV }]);
        assert_eq!((l.api.bar, l.api.dma_below_4g, l.api.bar_uc_bytes, l.api.dma_bytes, l.api.drv_version), (2, 1, 0x1_0000, 512 * 4096, 1));
        std::eprintln!("loaded {path}: image {} bytes, {} relocations", l.image_size, l.relocs);
        // 켜기 (합성 펌웨어 — 기록의 `start` 와 같은 입력)
        let (fw, phy) = my_synth_files();
        let (fw, phy): (&'static [u8], &'static [u8]) = (Vec::leak(fw), Vec::leak(phy));
        let bus: *mut FakeBus = Box::into_raw(Box::new(my_bus()));
        let api: &'static drvabi::HostApi = Box::leak(Box::new(crate::abi::testhost::host_api(bus)));
        let mut files = DrvFiles { count: 2, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
        files.files[0] = FileRef { ptr: fw.as_ptr(), len: fw.len() };
        files.files[1] = FileRef { ptr: phy.as_ptr(), len: phy.len() };
        let files: &'static DrvFiles = Box::leak(Box::new(files));
        assert_eq!((l.api.open)(api, files), 0);
        let st = (l.api.start)();
        assert_eq!(unpack(st).0, DEV_READY);
        let mut mac = [0u8; 6];
        (l.api.mac)(mac.as_mut_ptr());
        // SAFETY: 시험이 만든 상자 — 드라이버는 더 부르지 않는다 (DRV 안 정적 칸이 주소를 갖고 있으나 쓰지 않음)
        let fb = unsafe { Box::from_raw(bus) };
        let tr = bus_lines(&fb);
        let sum = std::format!("Ready mac={mac:02x?}");
        let want = TRACE_RECORD.lines().find(|l| l.starts_with("start ")).unwrap();
        assert_eq!(record_line("start", &sum, &tr), want, ".DRV 의 버스 기록이 붙박이 드라이버 기록과 다름");
        // 단계 기록 글도 호스트로 나온다 (diag 빌드)
        assert!(fb.log.iter().any(|l| l.starts_with("RTW.")), "단계 기록 없음");
    }
}

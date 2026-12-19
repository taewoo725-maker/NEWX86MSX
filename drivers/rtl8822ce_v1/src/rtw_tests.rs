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
    /// 시험 기록: 버스 호출 하나하나 (TRACE)
    tr: Vec<String>,
}

impl FakeBus {
    fn new(efuse: [u8; 512]) -> Self {
        Self { mem: HashMap::new(), dma: std::vec![0; DMA_NEED + 4096], us: 0, log: Vec::new(), writes: Vec::new(), efuse, fw_done: false, rx_hw: 0, tx_hw: [0; 2], tx_frames: Vec::new(), ddma: Vec::new(), tr: Vec::new() }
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
        let fr = self.dma[off + 48..off + 48 + len].to_vec();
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
        self.writes.push((32, off, v));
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

// TRACE: 시험이 끝나 가짜 칩이 사라질 때 기록을 `RTW_TRACE_DIR\<시험 이름>.txt` 에 덧붙인다 (환경 변수가 없으면 안 씀)
impl Drop for FakeBus {
    fn drop(&mut self) {
        let Ok(dir) = std::env::var("RTW_TRACE_DIR") else { return };
        let name = std::thread::current().name().unwrap_or("main").replace(':', "_");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(std::format!("{dir}/{name}.txt")).unwrap();
        use std::io::Write;
        writeln!(f, "--- bus {}", self.tr.len()).unwrap();
        for l in &self.tr {
            writeln!(f, "{l}").unwrap();
        }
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
    let mut r = Rtw::new(Thru::new(FakeBus::new(efuse)), Files { fw, phy });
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
    let (used, err) = efuse_decode(&ph, &mut lg, 512 - 124);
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
    let mut r = Rtw::new(Thru::new(Dead(FakeBus::new(std_efuse()))), Files { fw: &fw, phy: &phy });
    assert_eq!(r.start(), DevState::Failed(FAIL_REGS));
}

#[test]
fn real_firmware_and_phy_files_load_like_c() {
    // 9.0.23 의 실제 파일이 있으면: 펌웨어 3 구역·PHY 표 레코드 수가 C 와 같은지 (없으면 건너뜀)
    let dir = std::env::var("RTW_FW_DIR").map(|d| d + "/").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../../ref/v9.0.23/msxemu/assets/DRV/").into()); // TRACE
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

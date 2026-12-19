// made in Kim.T.W. 수정일 : 2026-12-19
//! MT7922 드라이버 시험: 가짜 칩(레지스터·L1 창·DMA 링·MCU 응답 흉내)으로 켜기 순서·명령 바이트를 리눅스 mt76 과 대조하고,
//! 하드웨어 스캔·ROC·인증·결합·4-way·CCMP 데이터까지 흉내 공유기와 주고받는다.
//! 가짜 칩은 이 드라이버가 이해한 대로만 답하므로 **실제 칩과의 일치는 보장하지 못한다**.

use super::*;
use crate::dev::{LinkState, LogSink, WifiLink};
use crate::dot11::SEC_WPA2;
use crate::tests::{FakeAp, setup};
use net::Nic;
use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

const DMA_BASE: u32 = 0x2000_0000;
const MAC: [u8; 6] = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
const BSSID: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];

/// MCU 명령 기록 (종류, 번호, 내용)
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sent {
    Legacy(u8, Vec<u8>),
    Ce(u8, Vec<u8>),
    Ext(u8, Vec<u8>),
    Uni(u16, Vec<u8>),
}

impl Sent {
    fn key(&self) -> (char, u16) {
        match self {
            Sent::Legacy(c, _) => ('L', u16::from(*c)),
            Sent::Ce(c, _) => ('C', u16::from(*c)),
            Sent::Ext(c, _) => ('E', u16::from(*c)),
            Sent::Uni(c, _) => ('U', *c),
        }
    }
    fn data(&self) -> &[u8] {
        match self {
            Sent::Legacy(_, d) | Sent::Ce(_, d) | Sent::Ext(_, d) | Sent::Uni(_, d) => d,
        }
    }
}

/// 가짜 칩 + 버스
struct FakeBus {
    /// BAR0 레지스터 (32 비트)
    regs: HashMap<u32, u32>,
    /// L1 창 뒤 칩 주소 레지스터
    chip: HashMap<u32, u32>,
    dma: Vec<u8>,
    us: u64,
    log: Vec<String>,
    /// LPCTL 쓰기 기록, L1 창 쓰기 기록(칩 주소, 값)
    lpctl: Vec<u32>,
    l1_writes: Vec<(u32, u32)>,
    fw_state: u32,
    tx_dma: [u32; 18],
    rx_hw: [u32; 6],
    cmds: Vec<Sent>,
    /// 펌웨어 조각 (칩 주소, 바이트)
    fwdl: Vec<u8>,
    fw_segs: Vec<(u32, u32, u32)>,
    sem_ret: u8,
    patch_loaded: bool,
    /// 보낸 802.11 프레임 (큐 번호, 프레임)
    tx_frames: Vec<(u32, Vec<u8>)>,
    txwi: Vec<[u8; 64]>,
    /// 스캔 명령을 받으면 이 비콘을 데이터 링에 넣고 SCAN_DONE
    scan_beacon: Option<(Vec<u8>, u8, u8)>,
    send_done: bool,
    roc_grant: bool,
    tx_free: bool,
    mcu_silent: bool,
    /// `MT_HW_CHIPID` 이 돌려줄 칩 번호, 수신 링 0 칸 수(칩 갈래마다), NIC 능력의 안테나 수
    chip_id: u32,
    rx0_n: u32,
    nss: u8,
    /// MCU 명령이 들어온 송신 링 번호들
    mcu_rings: Vec<u32>,
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

impl FakeBus {
    fn new() -> Self {
        Self {
            regs: HashMap::new(),
            chip: HashMap::new(),
            dma: std::vec![0; DMA_NEED + 4096],
            us: 0,
            log: Vec::new(),
            lpctl: Vec::new(),
            l1_writes: Vec::new(),
            fw_state: 0,
            tx_dma: [0; 18],
            rx_hw: [0; 6],
            cmds: Vec::new(),
            fwdl: Vec::new(),
            fw_segs: Vec::new(),
            sem_ret: 2,
            patch_loaded: false,
            tx_frames: Vec::new(),
            txwi: Vec::new(),
            scan_beacon: None,
            send_done: true,
            roc_grant: true,
            tx_free: true,
            mcu_silent: false,
            chip_id: 0x7922,
            rx0_n: RXE_N,
            nss: 2,
            mcu_rings: Vec::new(),
        }
    }

    fn adv(&mut self, ms: u32) {
        self.us += u64::from(ms) * 1000;
    }

    fn l1_addr(&self, off: u32) -> u32 {
        (self.regs.get(&m::HIF_REMAP_L1).copied().unwrap_or(0) & 0xffff) << 16 | (off - m::HIF_REMAP_BASE_L1)
    }

    fn chip_read(&self, a: u32) -> u32 {
        match a {
            m::HW_CHIPID => self.chip_id,
            m::HW_REV => 0x8a10_0010,
            m::WFSYS_SW_RST => {
                let v = self.chip.get(&a).copied().unwrap_or(0);
                if v & m::WFSYS_SW_RST_B != 0 { v | m::WFSYS_SW_INIT_DONE } else { v & !m::WFSYS_SW_INIT_DONE }
            }
            m::TOP_LPCR_HOST_BAND0 => {
                let v = self.chip.get(&a).copied().unwrap_or(m::TOP_LPCR_FW_OWN);
                if v & m::TOP_LPCR_DRV_OWN != 0 { 0 } else { m::TOP_LPCR_FW_OWN }
            }
            _ => self.chip.get(&a).copied().unwrap_or(0),
        }
    }

    fn reg_read(&self, off: u32) -> u32 {
        if (m::HIF_REMAP_BASE_L1..m::HIF_REMAP_BASE_L1 + 0x10000).contains(&off) {
            return self.chip_read(self.l1_addr(off));
        }
        match off {
            0xe0010 => {
                // CONN_ON_LPCTL: 마지막 쓰기가 SET_OWN 이면 OWN_SYNC
                if self.lpctl.last() == Some(&m::LPCR_SET_OWN) { m::LPCR_OWN_SYNC } else { 0 }
            }
            0xe00f0 => self.fw_state,
            _ => self.regs.get(&off).copied().unwrap_or(0),
        }
    }

    fn addr_of(&self, pa: u32) -> usize {
        (pa - DMA_BASE) as usize
    }

    /// 수신 링 n 에 묶음 하나
    fn inject(&mut self, ring: u32, pkt: &[u8]) {
        let (desc, n) = match ring {
            0 => (D_RX0, self.rx0_n),
            2 => (D_RX2, RXD_N),
            _ => (D_RX4, RXE_N),
        };
        let i = self.rx_hw[ring as usize];
        let d = desc + i as usize * 16;
        let ctrl = le32(&self.dma[d + 4..]);
        assert_eq!(ctrl & m::DMA_DONE, 0, "수신 링 {ring} 이 넘침");
        let pa = le32(&self.dma[d..]);
        let a = self.addr_of(pa);
        self.dma[a..a + pkt.len()].copy_from_slice(pkt);
        let c = m::DMA_DONE | m::DMA_LAST_SEC0 | ((pkt.len() as u32) << 16);
        self.dma[d + 4..d + 8].copy_from_slice(&c.to_le_bytes());
        self.rx_hw[ring as usize] = (i + 1) % n;
    }

    /// 이벤트 하나 (rxd 24 + 머리 12 + 내용)
    fn event(&mut self, eid: u8, seq: u8, option: u8, payload: &[u8]) {
        let mut p = std::vec![0u8; m::EVT_HDR];
        p.extend_from_slice(payload);
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&(len | (7 << 27)).to_le_bytes());
        p[24..26].copy_from_slice(&((len - 24) as u16).to_le_bytes());
        p[28] = eid;
        p[29] = seq;
        p[30] = option;
        self.inject(0, &p);
    }

    /// 패치 세마포어·끝 응답: 결과는 32 번째 바이트 (리눅스 `skb_pull(sizeof(rxd) - 4)`)
    fn event_b32(&mut self, seq: u8, r: u8) {
        let mut p = std::vec![0u8; m::EVT_HDR + 4];
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&(len | (7 << 27)).to_le_bytes());
        p[28] = 1;
        p[29] = seq;
        p[32] = r;
        self.inject(0, &p);
    }

    /// 데이터 링에 802.11 프레임 (G3 = RCPI, 채널)
    fn inject_frame(&mut self, f: &[u8], chan: u8, rcpi: u8) {
        let mut p = std::vec![0u8; 32];
        p.extend_from_slice(f);
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&(len | (2 << 27)).to_le_bytes());
        p[4..8].copy_from_slice(&(1u32 << 13).to_le_bytes()); // G3
        p[12..16].copy_from_slice(&(u32::from(chan) << 8).to_le_bytes());
        p[28] = rcpi; // P-RXV 두 번째 낱말 = RCPI0
        self.inject(2, &p);
    }

    fn on_mcu(&mut self, b: &[u8]) {
        let seq = b[39];
        let (sent, uni) = if b[43] == 0x07 {
            (Sent::Uni(u16::from_le_bytes([b[34], b[35]]), b[48..].to_vec()), true)
        } else {
            let d = b[64..].to_vec();
            let s = match (b[36], b[38]) {
                (0xed, _) => Sent::Ext(b[41], d),
                (c, 1) => Sent::Ce(c, d),
                (c, _) => Sent::Legacy(c, d),
            };
            (s, false)
        };
        // TXD 길이 검사
        assert_eq!(le32(&b[0..]) & 0xffff, b.len() as u32);
        assert_eq!(usize::from(u16::from_le_bytes([b[32], b[33]])), b.len() - 32);
        self.cmds.push(sent.clone());
        if self.mcu_silent {
            return;
        }
        let mut res = [0u8; 8];
        match sent {
            Sent::Legacy(m::CMD_PATCH_SEM_CONTROL, ref d) => {
                let r = if d[0] == 1 { if self.patch_loaded { 1 } else { self.sem_ret } } else { 3 };
                self.event_b32(seq, r);
            }
            Sent::Legacy(m::CMD_NIC_POWER_CTRL, _) => self.fw_state = 1,
            Sent::Legacy(c @ (m::CMD_PATCH_START_REQ | m::CMD_TARGET_ADDRESS_LEN_REQ), ref d) => {
                let _ = c;
                self.fw_segs.push((le32(d), le32(&d[4..]), le32(&d[8..])));
                self.event(1, seq, 0, &res);
            }
            Sent::Legacy(m::CMD_FW_START_REQ, _) => {
                self.fw_state = 3;
                self.event(1, seq, 0, &res);
            }
            Sent::Legacy(m::CMD_PATCH_FINISH_REQ, _) => self.event_b32(seq, 0),
            Sent::Legacy(_, _) => self.event(1, seq, 0, &res),
            Sent::Ce(m::CE_GET_NIC_CAPAB, _) => {
                let mut p = std::vec![2u8, 0, 0, 0];
                p.extend_from_slice(&7u32.to_le_bytes());
                p.extend_from_slice(&8u32.to_le_bytes());
                p.extend_from_slice(&MAC);
                p.extend_from_slice(&[0, 0]);
                p.extend_from_slice(&8u32.to_le_bytes());
                p.extend_from_slice(&8u32.to_le_bytes());
                p.extend_from_slice(&[1, 1, 1, 0, self.nss, 0, 0, 0]); // ht, vht, 5g, max_bw, nss
                self.event(0x8a, seq, 0, &p);
            }
            Sent::Ce(m::CE_START_HW_SCAN, _) => {
                if let Some((f, ch, rcpi)) = self.scan_beacon.clone() {
                    self.inject_frame(&f, ch, rcpi);
                }
                if self.send_done {
                    self.event(m::EVT_SCAN_DONE, 0, 0, &[0; 8]);
                }
            }
            Sent::Ce(_, _) | Sent::Ext(_, _) => self.event(1, seq, 0, &res),
            Sent::Uni(m::UNI_ROC, ref d) => {
                if d[4] == 0 && self.roc_grant {
                    // 허락: rsv 4 + tlv {tag 0, len, bss_idx, tokenid, status, ch, …, max_interval@16}
                    let mut g = std::vec![0u8; 4 + 20];
                    g[6..8].copy_from_slice(&20u16.to_le_bytes());
                    g[8] = d[8];
                    g[9] = d[9];
                    g[11] = d[10];
                    g[20..24].copy_from_slice(&1000u32.to_le_bytes());
                    self.event(m::UNI_EVT_ROC, 0, m::UNI_UNSOLICITED, &g);
                }
            }
            Sent::Uni(cid, _) => {
                if uni {
                    res[0] = cid as u8;
                    self.event(1, seq, 0, &res);
                }
            }
        }
    }

    /// 송신 링 CPU 자리가 바뀌면 칩이 가져간다
    fn tx_kick(&mut self, ring: u32, cpu: u32) {
        let (desc, n) = match ring {
            0 => (D_TX0, TX_N),
            16 => (D_FW, FW_N),
            _ => (D_MCU, MCU_N), // 17 (MT7921·MT7922) 또는 15 (MT7902) — 자리는 같다
        };
        while self.tx_dma[ring as usize] != cpu {
            let i = self.tx_dma[ring as usize];
            let d = desc + i as usize * 16;
            let pa = le32(&self.dma[d..]);
            let ctrl = le32(&self.dma[d + 4..]);
            assert!(ctrl & m::DMA_LAST_SEC0 != 0);
            let len = ((ctrl >> 16) & 0x3fff) as usize;
            let a = self.addr_of(pa);
            let b = self.dma[a..a + len].to_vec();
            self.dma[d + 4..d + 8].copy_from_slice(&(ctrl | m::DMA_DONE).to_le_bytes());
            self.tx_dma[ring as usize] = (i + 1) % n;
            self.regs.insert(m::tx_ring_reg(ring) + 12, self.tx_dma[ring as usize]);
            match ring {
                16 => self.fwdl.extend_from_slice(&b),
                15 | 17 => {
                    if !self.mcu_rings.contains(&ring) {
                        self.mcu_rings.push(ring);
                    }
                    self.on_mcu(&b)
                }
                _ => {
                    assert_eq!(len, 64);
                    let mut w = [0u8; 64];
                    w.copy_from_slice(&b);
                    let fa = self.addr_of(le32(&w[40..]));
                    let fl = usize::from(u16::from_le_bytes([w[44], w[45]]) & 0xfff);
                    let fr = self.dma[fa..fa + fl].to_vec();
                    self.tx_frames.push((le32(&w[0..]) >> 25, fr));
                    self.txwi.push(w);
                    if self.tx_free {
                        let tok = u32::from(u16::from_le_bytes([w[32], w[33]]) & 0x7fff);
                        let mut p = std::vec![0u8; 12];
                        p[0..4].copy_from_slice(&(12u32 | (1 << 16) | (6 << 27)).to_le_bytes());
                        p[8..12].copy_from_slice(&(tok << 16).to_le_bytes());
                        self.inject(0, &p);
                    }
                }
            }
        }
    }
}

impl LogSink for FakeBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.log.push(std::format!("{a}"));
    }
}

impl Bus for FakeBus {
    fn r8(&mut self, off: u32) -> u8 {
        self.reg_read(off & !3).wrapping_shr(8 * (off & 3)) as u8
    }
    fn r16(&mut self, off: u32) -> u16 {
        self.reg_read(off & !3).wrapping_shr(8 * (off & 3)) as u16
    }
    fn r32(&mut self, off: u32) -> u32 {
        self.reg_read(off)
    }
    fn w8(&mut self, _off: u32, _v: u8) {
        panic!("8 비트 쓰기는 쓰지 않는다");
    }
    fn w16(&mut self, _off: u32, _v: u16) {
        panic!("16 비트 쓰기는 쓰지 않는다");
    }
    fn w32(&mut self, off: u32, v: u32) {
        if (m::HIF_REMAP_BASE_L1..m::HIF_REMAP_BASE_L1 + 0x10000).contains(&off) {
            let a = self.l1_addr(off);
            self.l1_writes.push((a, v));
            self.chip.insert(a, v);
            return;
        }
        if off == 0xe0010 {
            self.lpctl.push(v);
            return;
        }
        self.regs.insert(off, v);
        for ring in [0u32, 15, 16, 17] {
            if off == m::tx_ring_reg(ring) + 8 {
                self.tx_kick(ring, v);
            }
        }
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        out.copy_from_slice(&self.dma[off..off + out.len()]);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        self.dma[off..off + data.len()].copy_from_slice(data);
    }
    fn dma_addr(&self, off: usize) -> u32 {
        DMA_BASE + off as u32
    }
    fn dma_size(&self) -> usize {
        self.dma.len()
    }
    fn ms(&mut self) -> u32 {
        (self.us / 1000) as u32
    }
    fn delay_us(&mut self, us: u32) {
        self.us += u64::from(us);
    }
}

// ---------------------------------------------------------------- 합성 펌웨어

fn synth_patch(len: usize) -> Vec<u8> {
    let mut f = std::vec![0u8; 160];
    f[0..14].copy_from_slice(b"20261217000000");
    f[44..48].copy_from_slice(&1u32.to_be_bytes());
    f[96..100].copy_from_slice(&0x0004_0002u32.to_be_bytes());
    f[100..104].copy_from_slice(&160u32.to_be_bytes());
    f[104..108].copy_from_slice(&(len as u32).to_be_bytes());
    f[108..112].copy_from_slice(&0x90_0000u32.to_be_bytes());
    f[112..116].copy_from_slice(&(len as u32).to_be_bytes());
    f[116..120].copy_from_slice(&0x0100_0000u32.to_be_bytes());
    f.extend((0..len).map(|i| (i * 7 + 3) as u8));
    f
}

/// (주소, 길이, feature) 영역들 → 자료 + 영역 표 + 꼬리말
fn synth_ram(regions: &[(u32, usize, u8)]) -> Vec<u8> {
    let mut f = Vec::new();
    for (k, &(_, len, _)) in regions.iter().enumerate() {
        f.extend((0..len).map(|i| (i as u8).wrapping_mul(13).wrapping_add(k as u8)));
    }
    for &(addr, len, feat) in regions {
        let mut r = [0u8; 40];
        r[16..20].copy_from_slice(&addr.to_le_bytes());
        r[20..24].copy_from_slice(&(len as u32).to_le_bytes());
        r[24] = feat;
        f.extend_from_slice(&r);
    }
    let mut t = [0u8; 36];
    t[2] = regions.len() as u8;
    t[7..17].copy_from_slice(b"TESTFW0001");
    f.extend_from_slice(&t);
    f
}

fn std_ram() -> Vec<u8> {
    synth_ram(&[(0x91_b000, 9000, 0x21), (0x201_5c00, 5000, 0x01), (0, 3000, 0x40)])
}

fn new_mt<'a>(patch: &'a [u8], ram: &'a [u8]) -> Mt7921<'a, FakeBus> {
    Mt7921::new(FakeBus::new(), Files { patch, ram }, &CHIPS[0])
}

fn run_ms(r: &mut Mt7921<'_, FakeBus>, ms: u32) {
    for _ in 0..ms / 10 {
        r.bus().adv(10);
        r.poll(0);
    }
}

fn keys(b: &FakeBus) -> Vec<(char, u16)> {
    b.cmds.iter().map(Sent::key).collect()
}

fn beacon(ssid: &[u8], chan: u8, probe_resp: bool) -> Vec<u8> {
    let mut f = std::vec![0u8; 36];
    f[0] = if probe_resp { 0x50 } else { 0x80 };
    f[4..10].fill(0xFF);
    f[10..16].copy_from_slice(&BSSID);
    f[16..22].copy_from_slice(&BSSID);
    f[34] = 0x11;
    f[35] = 0x04;
    f.extend_from_slice(&[0, ssid.len() as u8]);
    f.extend_from_slice(ssid);
    f.extend_from_slice(&[3, 1, chan]);
    f.extend_from_slice(&crate::dot11::own_rsn_ie([0x00, 0x0F, 0xAC, 0x04]));
    f
}

// ---------------------------------------------------------------- 순수 부품

#[test]
fn reg_map_follows_linux_table_and_l1_window() {
    assert_eq!(m::reg_map(0xd4208), Map::Direct(0xd4208));
    assert_eq!(m::reg_map(m::CONN_ON_LPCTL), Map::Direct(0xe0010));
    assert_eq!(m::reg_map(m::CONN_ON_MISC), Map::Direct(0xe00f0));
    assert_eq!(m::reg_map(m::WTBL_UPDATE), Map::Direct(0x34230));
    assert_eq!(m::reg_map(m::MDP_DCR1), Map::Direct(0xf004));
    assert_eq!(m::reg_map(m::WFDMA_DUMMY_CR), Map::Direct(0x2120));
    assert_eq!(m::reg_map(m::DMASHDL_SW_CONTROL), Map::Direct(0xd6004));
    assert_eq!(m::reg_map(m::SWDEF_MODE), Map::Direct(0x9f23c)); // 0x00400000 줄은 크기를 넘어 0x00410000 줄
    assert_eq!(m::reg_map(m::tmac_ctcr0(0)), Map::Direct(0x210f4));
    assert_eq!(m::reg_map(m::tmac_ctcr0(1)), Map::Direct(0xa10f4));
    // 표의 앞 줄이 먼저: 0x820ed004 (MIB band0) → 0x24804
    assert_eq!(m::reg_map(m::mib_scr1(0)), Map::Direct(0x24804));
    // L1 창: 0x18060010 → 창 0x1806, BAR0 0x40010
    assert_eq!(m::reg_map(m::TOP_LPCR_HOST_BAND0), Map::L1 { base: 0x1806, off: 0x40010 });
    assert_eq!(m::reg_map(m::HW_CHIPID), Map::L1 { base: 0x7001, off: 0x40200 });
    assert_eq!(m::reg_map(m::WFSYS_SW_RST), Map::L1 { base: 0x1800, off: 0x40140 });
    assert_eq!(m::reg_map(0x9000_0000), Map::None);
}

#[test]
fn mcu_seq_skips_zero_and_headers_match_linux() {
    let mut s = 0u8;
    let v: Vec<u8> = (0..17).map(|_| m::next_seq(&mut s)).collect();
    assert_eq!(&v[..16], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 1]);
    assert!(!v.contains(&0));
    // 옛 명령 (PATCH_SEM_CONTROL, 내용 4)
    let mut b = [0u8; 80];
    m::build_cmd_hdr(&mut b, Cmd::Legacy(0x10), 5, 68);
    assert_eq!(le32(&b[0..]), 68 | (2 << 23) | (0x20 << 25));
    assert_eq!(le32(&b[4..]), (1 << 31) | (1 << 16));
    assert_eq!(&b[32..44], &[36, 0, 0x00, 0x80, 0x10, 0xa0, 3, 5, 0, 0, 0, 0]);
    // EXT 명령
    m::build_cmd_hdr(&mut b, Cmd::Ext(0x46), 2, 68);
    assert_eq!(&b[36..44], &[0xed, 0xa0, 1, 2, 0, 0x46, 0, 1]);
    // CE 명령
    m::build_cmd_hdr(&mut b, Cmd::Ce(0x8a), 3, 64);
    assert_eq!(&b[36..44], &[0x8a, 0xa0, 1, 3, 0, 0, 0, 0]);
    // UNI 명령: 48 바이트 머리, cid 16 비트, option 7
    m::build_cmd_hdr(&mut b, Cmd::Uni(0x03), 9, 48 + 20);
    assert_eq!(&b[32..44], &[36, 0, 3, 0, 0, 0xa0, 0, 9, 0, 0, 0, 7]);
    assert_eq!(m::txd_len(Cmd::Scatter), 0);
}

#[test]
fn firmware_files_parse_and_modes() {
    let p = synth_patch(10_000);
    let pi = m::patch_info(&p).unwrap();
    assert_eq!(pi.n, 1);
    assert_eq!(pi.segs[0], m::Seg { off: 160, len: 10_000, addr: 0x90_0000, mode: m::DL_MODE_NEED_RSP | 1 | (1 << 3) });
    // 영역 종류가 2 가 아니면 거절, 자료가 파일 밖이면 거절
    let mut bad = p.clone();
    bad[99] = 3;
    assert!(m::patch_info(&bad).is_none());
    assert!(m::patch_info(&p[..5000]).is_none());
    // RAM: NON_DL 영역도 자료 자리를 차지 → 뒤 영역의 자리가 밀린다
    let r = synth_ram(&[(0, 3000, 0x40), (0x91_b000, 9000, 0x21), (0x201_5c00, 5000, 0x01)]);
    let ri = m::ram_info(&r).unwrap();
    assert_eq!(ri.n, 2);
    assert_eq!((ri.segs[0].off, ri.segs[0].len, ri.segs[0].addr), (3000, 9000, 0x91_b000));
    assert_eq!((ri.segs[1].off, ri.segs[1].len), (12_000, 5000));
    assert_eq!(ri.override_addr, 0x91_b000);
    assert_eq!(ri.segs[0].mode, m::DL_MODE_NEED_RSP | m::DL_MODE_ENCRYPT | m::DL_MODE_RESET_SEC_IV);
    assert_eq!(&ri.ver[..ri.ver_len], b"TESTFW0001");
    assert_eq!(m::ram_data_mode(0x10 | 0x4), m::DL_MODE_NEED_RSP | m::DL_CONFIG_ENCRY_MODE_SEL | 4);
    assert_eq!(m::patch_data_mode(0x0200_0000), m::DL_MODE_NEED_RSP | 1 | (1 << 6) | (1 << 3));
    assert_eq!(m::patch_data_mode(u32::MAX), m::DL_MODE_NEED_RSP);
    assert_eq!(m::init_download_cmd(0x90_0000), m::CMD_PATCH_START_REQ);
    assert_eq!(m::init_download_cmd(0x91_b000), m::CMD_TARGET_ADDRESS_LEN_REQ);
}

/// 실제 파일이 `무선랜에 관한 모든것\펌웨어\MT7922\` 에 있으면 읽어 본다 (레포에는 넣지 않는다 — 없으면 건너뜀)
#[test]
fn real_mt7922_firmware_files_parse_if_present() {
    let dir = std::format!("{}/../../../무선랜에 관한 모든것/펌웨어/MT7922/", env!("CARGO_MANIFEST_DIR"));
    let (Ok(p), Ok(r)) = (std::fs::read(std::format!("{dir}WIFI_MT7922_patch_mcu_1_1_hdr.bin")), std::fs::read(std::format!("{dir}WIFI_RAM_CODE_MT7922_1.bin"))) else {
        return;
    };
    let pi = m::patch_info(&p).unwrap();
    assert_eq!(pi.n, 1);
    assert_eq!((pi.segs[0].addr, pi.segs[0].off), (0x90_0000, 160));
    let ri = m::ram_info(&r).unwrap();
    assert_eq!(ri.n, 5, "6 영역 중 NON_DL 하나 빼고");
    assert_eq!(ri.override_addr, 0x91_b000);
    let end = ri.segs[..ri.n].iter().map(|s| s.off + s.len).max().unwrap();
    assert!(end <= r.len() - 36);
}

#[test]
fn sta_rec_and_bss_payloads_match_linux_layout() {
    let s = m::StaRec { wcid: 1, is_ap: true, enable: true, state: 0, newly: true, peer: BSSID, aid: 0, rcpi: 160, basic_rates: 0xf };
    let mut b = [0u8; 200];
    let n = m::sta_rec_req(&mut b, &s);
    // 머리 8 + BASIC 20 + PHY 12 + RA 16 + STATE 12 + WTBL (4 + 8 + 20 + 12 + 8)
    assert_eq!(n, 8 + 20 + 12 + 16 + 12 + 52);
    assert_eq!(&b[0..8], &[0, 1, 5, 0, 1, 0, 0, 0]);
    assert_eq!(&b[8..12], &[0, 0, 20, 0]);
    assert_eq!(le32(&b[12..]), m::CONN_INFRA_AP);
    assert_eq!(b[16], 2); // PORT_SECURE
    assert_eq!(&b[20..26], &BSSID);
    assert_eq!(&b[26..28], &[3, 0]); // VER | NEW
    assert_eq!(&b[28..32], &[0x15, 0, 12, 0]);
    assert_eq!(b[37], 160); // rcpi
    assert_eq!(&b[40..44], &[1, 0, 16, 0]);
    assert_eq!(u16::from_le_bytes([b[44], b[45]]), 0x3fcf);
    assert_eq!(&b[56..60], &[7, 0, 12, 0]);
    assert_eq!(&b[68..72], &[0x0d, 0, 52, 0]);
    assert_eq!(&b[72..80], &[1, 1, 3, 0, 0, 0, 0, 0]);
    assert_eq!(&b[80..84], &[0, 0, 20, 0]);
    assert_eq!(&b[84..90], &BSSID);
    assert_eq!(&b[100..104], &[1, 0, 12, 0]);
    assert_eq!(&b[112..120], &[6, 0, 8, 0, 1, 0, 1, 0]);
    // 우리 자신 (sta NULL): muar 0xe, BC 종류, PHY 등 없음
    let o = m::StaRec { wcid: 19, is_ap: false, enable: true, state: 2, newly: true, peer: BSSID, aid: 1, rcpi: 0, basic_rates: 0 };
    let n = m::sta_rec_req(&mut b, &o);
    assert_eq!(n, 8 + 20 + 52);
    assert_eq!(&b[0..8], &[0, 19, 2, 0, 1, 0xe, 0, 0]);
    assert_eq!(le32(&b[12..]), m::CONN_INFRA_BC);
    // 끄기: WTBL 머리만
    let d = m::StaRec { enable: false, ..s };
    assert_eq!(m::sta_rec_req(&mut b, &d), 8 + 20 + 12);
    assert_eq!(b[16], 0);
    // BSS
    let n = m::bss_dev_req(&mut b, true);
    assert_eq!(n, 36);
    assert_eq!(&b[4..8], &[0, 0, 32, 0]);
    assert_eq!(le32(&b[12..]), m::CONN_INFRA_STA);
    assert_eq!(b[16], 1);
    assert_eq!(u16::from_le_bytes([b[24], b[25]]), 19);
    let n = m::bss_assoc_req(&mut b, &BSSID, true, 100, 1, false);
    assert_eq!(n, 44);
    assert_eq!(b[16], 0);
    assert_eq!(&b[18..24], &BSSID);
    assert_eq!(&b[36..40], &[15, 0, 8, 0]);
    assert_eq!(m::bss_rlm_req(&mut b, 6, 2), 20);
    assert_eq!(&b[4..16], &[2, 0, 16, 0, 6, 6, 0, 0, 2, 3, 1, 0]);
    let mut d = [0u8; 20];
    assert_eq!(m::dev_info_req(&mut d, &MAC, true), 16);
    assert_eq!(&d[..10], &[0, 0, 0, 0, 0, 0, 12, 0, 1, 0]);
    assert_eq!(&d[10..16], &MAC);
    let n = m::roc_acquire_req(&mut b, 6, 3, 1000);
    assert_eq!(n, 28);
    assert_eq!(&b[4..20], &[0, 0, 24, 0, 0, 3, 6, 0, 1, 0, 6, 0, 0, 6, 0, 0]);
    assert_eq!(le32(&b[20..]), 1000);
    assert_eq!(b[24], 0xff);
    assert_eq!(m::roc_abort_req(&mut b, 3), 16);
    let mut c = [0u8; 80];
    assert_eq!(m::chan_info_req(&mut c, 6, 2), 76);
    assert_eq!(&c[..8], &[6, 6, 0, 2, 3, 0, 0, 0]);
    let mut big = [0u8; 1200];
    assert_eq!(m::scan_req(&mut big, 5, &m::SCAN_IES), 1186);
    assert_eq!(&big[..8], &[5, 0, 1, 1, 0, 2, 0x20, 1]);
    assert_eq!((big[158], big[159], big[160], big[161], big[184], big[185]), (4, 13, 1, 1, 1, 13));
    assert_eq!(&big[224..226], &[16, 0]);
    assert_eq!(&big[1110..1116], &[0xff; 6]);
    assert_eq!(m::chan_domain_req(&mut big), 12 + 13 * 8);
    assert_eq!(&big[..12], &[b'0', b'0', 0, 0, 0, 3, 3, 0, 13, 0, 0, 0]);
}

#[test]
fn rxd_offsets_rssi_and_drops() {
    let mut p = std::vec![0u8; 24 + 48 + 30];
    p[4..8].copy_from_slice(&(1u32 << 13).to_le_bytes());
    p[12..16].copy_from_slice(&(6u32 << 8).to_le_bytes());
    p[28] = 160;
    let i = m::parse_rxd(&p).unwrap();
    assert_eq!((i.off, i.chan, i.rssi, i.decrypted), (32, 6, -30, false));
    // G1·G2·G4 + 채움 2
    p[4..8].copy_from_slice(&((1u32 << 11) | (1 << 12) | (1 << 14)).to_le_bytes());
    p[8..12].copy_from_slice(&(1u32 << 14).to_le_bytes());
    assert_eq!(m::parse_rxd(&p).unwrap().off, 24 + 16 + 16 + 8 + 2);
    // FCS 오류는 버림
    p[4..8].copy_from_slice(&(1u32 << 27).to_le_bytes());
    assert!(m::parse_rxd(&p).is_none());
    assert_eq!(m::pkt_type((7 << 27) | (1 << 16)), m::PKT_TYPE_NORMAL);
    assert_eq!(m::pkt_type(7 << 27), m::PKT_TYPE_RX_EVENT);
}

// ---------------------------------------------------------------- 켜기

#[test]
fn bring_up_follows_linux_order() {
    let (p, r) = (synth_patch(10_000), std_ram());
    let mut mt = new_mt(&p, &r);
    assert_eq!(mt.start(), DevState::Ready, "{:?}", mt.bus().log);
    assert_eq!(mt.mac(), MAC);
    let b = mt.bus();
    // 소유권: SET_OWN → CLR_OWN
    assert_eq!(&b.lpctl[..2], &[m::LPCR_SET_OWN, m::LPCR_CLR_OWN]);
    // L1 창: WFSYS 리셋 끔 → 켬, 드라이버 소유
    let wf: Vec<u32> = b.l1_writes.iter().filter(|(a, _)| *a == m::WFSYS_SW_RST).map(|(_, v)| *v & 1).collect();
    assert_eq!(wf, std::vec![0, 1]);
    assert!(b.l1_writes.contains(&(m::TOP_LPCR_HOST_BAND0, m::TOP_LPCR_DRV_OWN)));
    // DMA: 켜짐 + 끼어들기 끔 + 링 주소
    let g = b.regs[&m::GLO_CFG];
    assert_eq!(g & (m::GLO_TX_DMA_EN | m::GLO_RX_DMA_EN | m::GLO_CHAIN_EN), m::GLO_TX_DMA_EN | m::GLO_RX_DMA_EN | m::GLO_CHAIN_EN);
    assert_eq!(b.regs[&m::HOST_INT_ENA], 0);
    assert_eq!(b.regs[&m::tx_ring_reg(17)], DMA_BASE + D_MCU as u32);
    assert_eq!(b.regs[&m::tx_ring_reg(16)], DMA_BASE + D_FW as u32);
    assert_eq!(b.regs[&(m::rx_ring_reg(2) + 4)], RXD_N);
    assert_eq!(b.regs[&m::tx_ext_ctrl(17)], m::prefetch(0x380, 4));
    assert_eq!(b.regs[&0xf004] & m::MDP_DCR1_MAX_RX_LEN, 1536 << 3);
    // 펌웨어: 패치 1 구역 + RAM 2 영역, 조각을 이어 붙이면 파일 내용 그대로
    let pi = m::patch_info(&p).unwrap();
    let ri = m::ram_info(&r).unwrap();
    let mut want = p[160..160 + 10_000].to_vec();
    for s in &ri.segs[..ri.n] {
        want.extend_from_slice(&r[s.off..s.off + s.len]);
    }
    assert_eq!(b.fwdl, want);
    assert_eq!(b.fw_segs, std::vec![(0x90_0000, 10_000, pi.segs[0].mode), (0x91_b000, 9000, ri.segs[0].mode), (0x201_5c00, 5000, ri.segs[1].mode)]);
    // 명령 순서 (리눅스 probe → init_hardware → start → add_interface)
    let k = keys(b);
    let want = [
        ('L', 0x04),
        ('L', 0x10),
        ('L', 0x05),
        ('L', 0x07),
        ('L', 0x10),
        ('L', 0x01),
        ('L', 0x01),
        ('L', 0x02),
        ('C', 0x8a),
        ('C', 0xca),
        ('C', 0xc5),
        ('C', 0xca),
        ('E', 0x21),
        ('E', 0x3e),
        ('E', 0x46),
        ('C', 0x0f),
        ('E', 0x4e),
        ('E', 0x05),
        ('E', 0x05),
        ('C', 0x0a),
        ('U', 0x01),
        ('U', 0x02),
    ];
    assert_eq!(k, want);
    // FW_START: 덮어쓰기 주소
    let fs = b.cmds.iter().find(|c| c.key() == ('L', 0x02)).unwrap();
    assert_eq!(fs.data(), &[1, 0, 0, 0, 0x00, 0xb0, 0x91, 0][..]);
    assert!(b.cmds.iter().any(|c| c.key() == ('C', 0xca) && c.data()[8..21] == *b"KeepFullPwr 1"));
    for st in ["MT.own res=ok side=fw", "MT.chip res=ok id=7922", "MT.wfsys res=ok", "MT.dma res=ok", "MT.mcu res=ok", "MT.patch res=ok", "MT.ram res=ok", "MT.cap res=ok", "MT.mac res=ok", "MT.chip res=ok mode=live"] {
        assert!(b.log.iter().any(|l| l.starts_with(st)), "{st} 없음: {:?}", b.log);
    }
    assert!(b.log.iter().any(|l| l.contains("ver=TESTFW0001")));
}

#[test]
fn firmware_download_is_bounded_per_poll() {
    let (p, r) = (synth_patch(40_000), synth_ram(&[(0x91_b000, 100_000, 0x21), (0x201_5c00, 30_000, 0x01)]));
    let mut mt = new_mt(&p, &r);
    mt.begin();
    let mut steps = 0;
    let mut max = 0;
    while mt.state() == DevState::Starting {
        mt.bus().adv(1);
        mt.poll(0);
        max = max.max(mt.chunks_last_step);
        assert!(mt.chunks_last_step <= FW_CHUNKS_PER_POLL);
        steps += 1;
        assert!(steps < 100_000);
    }
    assert_eq!(mt.state(), DevState::Ready);
    assert_eq!(max, FW_CHUNKS_PER_POLL);
    // 4 KiB 조각 수
    assert_eq!(mt.fw_chunks as usize, 40_000usize.div_ceil(4096) + 100_000usize.div_ceil(4096) + 30_000usize.div_ceil(4096));
}

#[test]
fn patch_already_loaded_skips_to_ram() {
    let (p, r) = (synth_patch(10_000), std_ram());
    let mut mt = new_mt(&p, &r);
    mt.bus().patch_loaded = true;
    assert_eq!(mt.start(), DevState::Ready);
    let k = keys(mt.bus());
    assert_eq!(&k[..4], &[('L', 0x04), ('L', 0x10), ('L', 0x01), ('L', 0x01)]);
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.patch res=skip")));
}

#[test]
fn bad_files_and_silent_mcu_fail_cleanly() {
    let r = std_ram();
    let mut mt = new_mt(&[1, 2, 3], &r);
    assert_eq!(mt.start(), DevState::Failed(FAIL_FWFILE));
    let p = synth_patch(10_000);
    let mut mt = new_mt(&p, &r);
    mt.bus().mcu_silent = true;
    assert_eq!(mt.start(), DevState::Failed(FAIL_PATCH));
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.fail")));
    let mut mt = new_mt(&p, &r);
    mt.bus().sem_ret = 0;
    assert_eq!(mt.start(), DevState::Failed(FAIL_PATCH));
}

// ---------------------------------------------------------------- 스캔·접속·데이터

fn ready<'a>(p: &'a [u8], r: &'a [u8]) -> Mt7921<'a, FakeBus> {
    let mut mt = new_mt(p, r);
    assert_eq!(mt.start(), DevState::Ready);
    mt
}

#[test]
fn hw_scan_collects_beacons() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = ready(&p, &r);
    mt.bus().scan_beacon = Some((beacon(b"HomeAP", 6, false), 6, 160));
    assert!(mt.scan_start());
    assert!(!mt.scan_start());
    run_ms(&mut mt, 50);
    assert!(!mt.scanning());
    assert_eq!(mt.aps().len(), 1);
    let a = *mt.aps().get(0).unwrap();
    assert_eq!((a.ssid(), a.chan, a.sec, a.rssi, a.bssid), (&b"HomeAP"[..], 6, SEC_WPA2, -30, BSSID));
    // 두 번 (SPLIT 스캔 두 바퀴)
    let scans = mt.bus().cmds.iter().filter(|c| c.key() == ('C', m::CE_START_HW_SCAN as u16)).count();
    assert_eq!(scans, 2);
    // SSID 는 기록에 남지 않는다
    assert!(!mt.bus().log.iter().any(|l| l.contains("HomeAP")));
    // SCAN_DONE 이 안 와도 마감에 끝난다
    mt.bus().send_done = false;
    assert!(mt.scan_start());
    run_ms(&mut mt, 2 * SCAN_PASS_MS + 100);
    assert!(!mt.scanning());
    assert!(mt.bus().cmds.iter().any(|c| c.key() == ('C', m::CE_CANCEL_HW_SCAN as u16)));
}

/// 가짜 공유기: 칩이 보낸 프레임에 답한다
fn air(mt: &mut Mt7921<'_, FakeBus>, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    while *seen < mt.bus().tx_frames.len() {
        let (_, f) = mt.bus().tx_frames[*seen].clone();
        *seen += 1;
        let mut reply: Option<Vec<u8>> = None;
        let mut h = std::vec![0u8; 24];
        h[4..10].copy_from_slice(&MAC);
        h[10..16].copy_from_slice(&BSSID);
        h[16..22].copy_from_slice(&BSSID);
        match f[0] {
            0xB0 => {
                h[0] = 0xB0;
                h.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
                reply = Some(h);
            }
            0x00 => {
                h[0] = 0x10;
                h.extend_from_slice(&[0x11, 0x04, 0, 0, 0x01, 0xC0]);
                mt.bus().inject_frame(&h, 6, 160);
                let mut d = std::vec![0u8; 24];
                d[0] = 0x08;
                d[1] = 0x02;
                d[4..10].copy_from_slice(&MAC);
                d[10..16].copy_from_slice(&BSSID);
                d[16..22].copy_from_slice(&BSSID);
                d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                d.extend_from_slice(&ap.m1());
                reply = Some(d);
            }
            0x08 => {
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
                    let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
                    let a = Aes128::new(&tk);
                    let mut out = std::vec![0u8; f.len()];
                    let (n, _) = wpa::ccmp_decrypt(&a, &f[..24], &f[24..], &mut out).expect("CCMP 복호");
                    uplink.push(out[..n].to_vec());
                }
            }
            _ => {}
        }
        if let Some(fr) = reply {
            mt.bus().inject_frame(&fr, 6, 160);
        }
    }
}

#[test]
fn link_connects_end_to_end_through_mt7922_driver() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = new_mt(&p, &r);
    mt.bus().scan_beacon = Some((beacon(b"HomeAP", 6, false), 6, 150));
    let mut l = WifiLink::new(mt, 0xABCD);
    l.dev.begin();
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    assert!(l.connect(b"HomeAP", b"correct horse"));
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.state() != LinkState::Connected {
        t += 10;
        l.dev.bus().adv(10);
        l.step(t);
        air(&mut l.dev, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), l.dev.bus().log);
    }
    assert_eq!(l.state(), LinkState::Connected, "t={t} {:?}", l.dev.bus().log.iter().rev().take(6).collect::<Vec<_>>());
    assert!(m4);
    assert_eq!(l.dev.assoc_state(), AssocState::Done);
    // 리눅스 순서: STA_REC(NONE) → ROC → [인증·결합] → BSS(기본+QoS) → BSS(RLM) → STA_REC(공유기 ASSOC) → STA_REC(우리) → (4-way 끝) ROC 놓기
    let b = l.dev.bus();
    let after: Vec<(char, u16)> = b.cmds.iter().map(Sent::key).filter(|k| k.0 == 'U').skip(2).collect();
    assert_eq!(after, std::vec![('U', 3), ('U', 0x27), ('U', 2), ('U', 2), ('U', 3), ('U', 3), ('U', 0x27)]);
    let sr: Vec<&Sent> = b.cmds.iter().filter(|c| c.key() == ('U', 3)).collect();
    assert_eq!(sr[0].data()[1], 1); // wcid 1 = 공유기
    assert_eq!(sr[0].data()[64], 0); // STATE NONE
    assert_eq!(sr[1].data()[64], 2); // STATE ASSOC
    assert_eq!(sr[2].data()[1], 19); // 우리
    let roc: Vec<&Sent> = b.cmds.iter().filter(|c| c.key() == ('U', 0x27)).collect();
    assert_eq!(roc[0].data()[4], 0); // 얻기
    assert_eq!(roc[0].data()[10], 6); // 6 번 채널
    assert_eq!(roc[1].data()[4], 1); // 놓기
    assert!(b.log.iter().any(|l| l.starts_with("MT.roc res=ok")));
    // 관리 프레임: VO 큐, 고정 속도 CCK 1M, WLAN 1
    let w = b.txwi[0];
    assert_eq!(le32(&w[0..]) >> 25, m::LMAC_AC03);
    assert_eq!(le32(&w[4..]) & 0x3ff, 1);
    assert_eq!(le32(&w[8..]) & (1 << 31), 1 << 31);
    // 위로 보내기 (BE 큐, OFDM 6M, CCMP)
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
    let w = *l.dev.bus().txwi.last().unwrap();
    assert_eq!(le32(&w[0..]) >> 25, m::LMAC_AC01);
    assert_eq!((le32(&w[24..]) >> 16) & 0x3fff, m::RATE_OFDM6);
    // 아래로 받기 (CCMP 유니캐스트)
    let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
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
    l.dev.bus().inject_frame(&h, 6, 160);
    run_ms(&mut l.dev, 10);
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    assert_eq!(n, 14 + 8);
    assert_eq!(&buf[6..12], &[0x66; 6]);
    assert_eq!(&buf[14..22], &[0x45, 0, 0, 20, 1, 2, 3, 4]);
    // 평문 IP 는 키 뒤에 버림
    let mut h2 = std::vec![0u8; 24];
    h2[0] = 0x08;
    h2[1] = 0x02;
    h2[4..10].copy_from_slice(&MAC);
    h2[10..16].copy_from_slice(&BSSID);
    h2[16..22].copy_from_slice(&[0x66; 6]);
    h2.extend_from_slice(&pt);
    l.dev.bus().inject_frame(&h2, 6, 160);
    run_ms(&mut l.dev, 10);
    assert_eq!(l.rx(&mut buf), 0);
    // 송신 토큰은 TX-free 로 돌아온다
    assert!(l.dev.tx_freed > 0);
    // 끊김: deauth → Failed(FAIL_LINK)
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    l.dev.bus().inject_frame(&dh, 6, 160);
    t += 10;
    l.dev.bus().adv(10);
    l.step(t);
    assert_eq!(l.state(), LinkState::Failed(crate::dev::FAIL_LINK));
}

#[test]
fn roc_timeout_still_tries_auth() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = ready(&p, &r);
    mt.bus().roc_grant = false;
    let mut ap = Ap::EMPTY;
    ap.bssid = BSSID;
    ap.chan = 6;
    ap.sec = SEC_WPA2;
    assert!(mt.assoc_start(&ap, b"HomeAP"));
    run_ms(&mut mt, ROC_WAIT_MS + 100);
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.roc res=timeout")));
    assert!(mt.bus().tx_frames.iter().any(|(_, f)| f[0] == 0xB0), "인증 요청이 나감");
    // 공유기가 답하지 않으면 4 번 뒤 실패
    run_ms(&mut mt, 4000);
    assert_eq!(mt.assoc_state(), AssocState::Failed(1));
}

#[test]
fn tx_tokens_run_out_without_tx_free_then_reclaim() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = ready(&p, &r);
    mt.bus().tx_free = false;
    let fr = beacon(b"x", 1, false);
    let mut n = 0;
    while mt.tx_mgmt(&fr) {
        n += 1;
        assert!(n <= TOKENS);
    }
    assert_eq!(n, TOKENS);
    run_ms(&mut mt, TOKEN_STALE_MS + 100);
    assert!(mt.tx_mgmt(&fr), "오래된 토큰은 거둬진다");
}

#[test]
fn beacon_loss_marks_link_lost() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = ready(&p, &r);
    mt.tgt.bssid = BSSID;
    mt.linked = true;
    mt.saw_bcn = true;
    mt.last_bcn = mt.bus().ms();
    run_ms(&mut mt, 5_000);
    assert!(!mt.link_lost());
    let f = beacon(b"HomeAP", 6, false);
    mt.bus().inject_frame(&f, 6, 160);
    run_ms(&mut mt, 6_000);
    assert!(!mt.link_lost(), "비콘이 오면 시계가 다시 감");
    run_ms(&mut mt, 5_000);
    assert!(mt.link_lost());
    // 펌웨어 비콘 잃음 이벤트
    let mut mt = ready(&p, &r);
    mt.linked = true;
    mt.bus().event(m::EVT_BSS_BEACON_LOSS, 0, 0, &[0, 1, 0, 0]);
    run_ms(&mut mt, 10);
    assert!(mt.link_lost());
}

#[test]
fn chip_table_lookup() {
    assert_eq!(find_chip(0x14C3, 0x0616).map(|c| c.kind), Some(Kind::Mt7922));
    assert_eq!(find_chip(0x14C3, 0x7922).map(|c| c.name), Some("MediaTek MT7922"));
    assert!(find_chip(0x10EC, 0x7922).is_none());
    // MT7921 (7961·RZ608 0608), MT7902
    assert_eq!(find_chip(0x14C3, 0x7961).map(|c| c.kind), Some(Kind::Mt7921));
    assert_eq!(find_chip(0x14C3, 0x0608).map(|c| c.kind), Some(Kind::Mt7921));
    assert_eq!(find_chip(0x14C3, 0x7902).map(|c| c.kind), Some(Kind::Mt7902));
    assert_eq!(find_chip(0x14C3, 0x7961).map(|c| c.patch_file), Some("DRV\\MT7921\\WIFI_MT7961_patch_mcu_1_2_hdr.bin"));
    assert_eq!(find_chip(0x14C3, 0x0608).map(|c| c.ram_file), Some("DRV\\MT7921\\WIFI_RAM_CODE_MT7961_1.bin"));
    assert_eq!(find_chip(0x14C3, 0x7902).map(|c| c.patch_file), Some("DRV\\MT7902\\WIFI_MT7902_patch_mcu_1_1_hdr.bin"));
    assert_eq!(find_chip(0x14C3, 0x7902).map(|c| c.ram_file), Some("DRV\\MT7902\\WIFI_RAM_CODE_MT7902_1.bin"));
    // MT7920 은 펌웨어가 달라 아직 표에 없다
    assert!(find_chip(0x14C3, 0x7920).is_none());
    assert!(find_chip(0x8086, 0x7961).is_none());
    // 표 줄마다 PCI 번호가 겹치지 않고, 칩 번호 ↔ 갈래가 짝이 맞다
    for (i, c) in CHIPS.iter().enumerate() {
        for d in c.devices {
            // 블록 판: `CHIPS` 는 `const` 라 크레이트마다 주소가 달라질 수 있어 주소 대신 줄 내용(이름)으로 본다
            assert_eq!(find_chip(VENDOR, *d).unwrap().name, CHIPS[i].name);
        }
        assert_eq!(Kind::from_chip_id(c.kind.chip_id()), Some(c.kind));
    }
    assert_eq!(Kind::from_chip_id(0x7920), None);
    assert_eq!((Kind::Mt7922.mcu_txq(), Kind::Mt7921.mcu_txq(), Kind::Mt7902.mcu_txq()), (17, 17, 15));
    assert_eq!((Kind::Mt7922.has_mcu_wa(), Kind::Mt7921.has_mcu_wa(), Kind::Mt7902.has_mcu_wa()), (true, true, false));
}

// ---------------------------------------------------------------- MT7921 · MT7902

fn chip_of(k: Kind) -> &'static Chip {
    CHIPS.iter().find(|c| c.kind == k).unwrap()
}

/// 칩 갈래에 맞춘 가짜 칩 (칩 번호·수신 링 0 칸 수)
fn new_kind<'a>(patch: &'a [u8], ram: &'a [u8], k: Kind) -> Mt7921<'a, FakeBus> {
    let mut b = FakeBus::new();
    b.chip_id = u32::from(k.chip_id());
    b.rx0_n = if k == Kind::Mt7902 { RX0_N_7902 } else { RXE_N };
    Mt7921::new(b, Files { patch, ram }, chip_of(k))
}

/// MT7922 와 같은 명령 순서 (`bring_up_follows_linux_order` 의 표)
const BRINGUP_CMDS: [(char, u16); 22] = [
    ('L', 0x04),
    ('L', 0x10),
    ('L', 0x05),
    ('L', 0x07),
    ('L', 0x10),
    ('L', 0x01),
    ('L', 0x01),
    ('L', 0x02),
    ('C', 0x8a),
    ('C', 0xca),
    ('C', 0xc5),
    ('C', 0xca),
    ('E', 0x21),
    ('E', 0x3e),
    ('E', 0x46),
    ('C', 0x0f),
    ('E', 0x4e),
    ('E', 0x05),
    ('E', 0x05),
    ('C', 0x0a),
    ('U', 0x01),
    ('U', 0x02),
];

#[test]
fn mt7921_kind_brings_up_like_mt7922() {
    let (p, r) = (synth_patch(10_000), std_ram());
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    assert_eq!(mt.start(), DevState::Ready, "{:?}", mt.bus().log);
    assert_eq!(mt.mac(), MAC);
    assert_eq!(mt.name(), "MediaTek MT7921");
    let b = mt.bus();
    assert_eq!(keys(b), BRINGUP_CMDS);
    assert_eq!(b.mcu_rings, std::vec![17]);
    // 링: MCU 17, 수신 0·2·4
    assert_eq!(b.regs[&m::tx_ring_reg(17)], DMA_BASE + D_MCU as u32);
    assert!(!b.regs.contains_key(&m::tx_ring_reg(15)));
    assert_eq!(b.regs[&(m::rx_ring_reg(0) + 4)], RXE_N);
    assert_eq!(b.regs[&m::rx_ring_reg(4)], DMA_BASE + D_RX4 as u32);
    // 미리 가져오기: MT7922 와 같은 표
    for (n, a) in PF_RX {
        assert_eq!(b.regs[&m::rx_ext_ctrl(n)], m::prefetch(a, 4));
    }
    for (n, a) in PF_TX {
        assert_eq!(b.regs[&m::tx_ext_ctrl(n)], m::prefetch(a, 4));
    }
    assert!(b.log.iter().any(|l| l.starts_with("MT.chip res=ok id=7961")));
    assert!(!b.log.iter().any(|l| l.contains("res=warn why=unknown_chip_id")));
}

#[test]
fn mt7902_kind_uses_ring15_no_wa_ring_and_own_prefetch() {
    let (p, r) = (synth_patch(10_000), std_ram());
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    assert_eq!(mt.start(), DevState::Ready, "{:?}", mt.bus().log);
    assert_eq!(mt.mac(), MAC);
    let b = mt.bus();
    assert_eq!(keys(b), BRINGUP_CMDS);
    // MCU 명령은 링 15 로만, 17 은 손대지 않음
    assert_eq!(b.mcu_rings, std::vec![15]);
    assert_eq!(b.regs[&m::tx_ring_reg(15)], DMA_BASE + D_MCU as u32);
    assert_eq!(b.regs[&(m::tx_ring_reg(15) + 4)], MCU_N);
    assert!(!b.regs.contains_key(&m::tx_ring_reg(17)));
    assert!(!b.regs.contains_key(&(m::tx_ring_reg(17) + 8)));
    // 수신: 링 0 은 두 배 칸, 링 4(WA) 는 만들지 않음, 데이터 링 2 그대로
    assert_eq!(b.regs[&m::rx_ring_reg(0)], DMA_BASE + D_RX0 as u32);
    assert_eq!(b.regs[&(m::rx_ring_reg(0) + 4)], RX0_N_7902);
    assert!(!b.regs.contains_key(&m::rx_ring_reg(4)));
    assert_eq!(b.regs[&(m::rx_ring_reg(2) + 4)], RXD_N);
    // 링 0 버퍼가 32 칸 모두 서로 다른 2 KiB 자리 (데이터 링 버퍼와 겹치지 않음)
    for i in 0..RX0_N_7902 as usize {
        let pa = le32(&b.dma[D_RX0 + i * 16..]);
        assert_eq!(pa, DMA_BASE + (B_RX0 + i * RX_BUF) as u32);
        assert!(((pa - DMA_BASE) as usize) < B_RX2);
    }
    // 미리 가져오기: MT7902 표 (리눅스 `is_mt7902` 갈래)
    let want_rx = [(0u32, 0x0u32), (1, 0x40), (2, 0x80), (3, 0xc0)];
    let want_tx = [(0u32, 0x100u32), (1, 0x140), (2, 0x180), (3, 0x1c0), (4, 0x200), (5, 0x240), (6, 0x280), (15, 0x2c0), (16, 0x300)];
    for (n, a) in want_rx {
        assert_eq!(b.regs[&m::rx_ext_ctrl(n)], m::prefetch(a, 4), "rx {n}");
    }
    for (n, a) in want_tx {
        assert_eq!(b.regs[&m::tx_ext_ctrl(n)], m::prefetch(a, 4), "tx {n}");
    }
    assert!(!b.regs.contains_key(&m::tx_ext_ctrl(17)));
    assert!(!b.regs.contains_key(&m::rx_ext_ctrl(4)));
    assert!(!b.regs.contains_key(&m::rx_ext_ctrl(5)));
    assert!(b.log.iter().any(|l| l.starts_with("MT.dma res=ok tx=32 rx=32/128")));
    assert!(b.log.iter().any(|l| l.starts_with("MT.chip res=ok id=7902")));
}

#[test]
fn mt7902_shares_ring0_for_events_and_tx_done() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    assert_eq!(mt.start(), DevState::Ready);
    // 스캔: 이벤트(SCAN_DONE)는 링 0, 비콘은 링 2
    mt.bus().scan_beacon = Some((beacon(b"HomeAP", 6, false), 6, 160));
    assert!(mt.scan_start());
    run_ms(&mut mt, 50);
    assert!(!mt.scanning());
    assert_eq!(mt.aps().len(), 1);
    // 송신 끝 알림도 링 0 으로 온다 → 토큰이 돌아온다 (링 0 칸 수보다 많이 보내도 막히지 않게 나눠서)
    let fr = beacon(b"x", 1, false);
    for _ in 0..3 {
        for _ in 0..20 {
            assert!(mt.tx_mgmt(&fr));
        }
        run_ms(&mut mt, 10);
    }
    assert_eq!(mt.tx_freed, 60);
}

#[test]
fn mt7902_end_to_end_link() {
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    mt.bus().scan_beacon = Some((beacon(b"HomeAP", 6, false), 6, 150));
    let mut l = WifiLink::new(mt, 0x1234);
    l.dev.begin();
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    assert!(l.connect(b"HomeAP", b"correct horse"));
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.state() != LinkState::Connected {
        t += 10;
        l.dev.bus().adv(10);
        l.step(t);
        air(&mut l.dev, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), l.dev.bus().log);
    }
    assert_eq!(l.state(), LinkState::Connected);
    assert!(m4);
    assert_eq!(l.dev.bus().mcu_rings, std::vec![15]);
}

#[test]
fn chip_id_must_match_table_row() {
    let (p, r) = (synth_patch(5000), std_ram());
    // PCI 는 MT7921 인데 칩은 7922 → 펌웨어가 틀리므로 멈춤 (펌웨어를 보내기 전)
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    mt.bus().chip_id = 0x7922;
    assert_eq!(mt.start(), DevState::Failed(FAIL_CHIP));
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.chip res=fail why=pci_chip_mismatch pci=Mt7921 chip=Mt7922 id=7922")), "{:?}", mt.bus().log);
    assert!(mt.bus().cmds.is_empty() && mt.bus().fwdl.is_empty());
    // PCI 는 MT7902 인데 칩은 7961
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    mt.bus().chip_id = 0x7961;
    assert_eq!(mt.start(), DevState::Failed(FAIL_CHIP));
    // 표에 없는 번호는 기록만 하고 계속
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    mt.bus().chip_id = 0x1234;
    assert_eq!(mt.start(), DevState::Ready);
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.chip res=warn why=unknown_chip_id pci=Mt7921 want=7961 id=1234")));
    // 7961 + HW_BOUND 7 번 비트 = MT7920 → 다른 펌웨어가 필요해 멈춤
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    mt.bus().chip.insert(m::HW_BOUND, m::HW_BOUND_MT7920);
    assert_eq!(mt.start(), DevState::Failed(FAIL_CHIP));
    assert!(mt.bus().log.iter().any(|l| l.starts_with("MT.chip res=fail why=mt7920_needs_1a_firmware")));
    // 다른 비트만 서 있으면 MT7921 그대로
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    mt.bus().chip.insert(m::HW_BOUND, 0x7f);
    assert_eq!(mt.start(), DevState::Ready);
}

#[test]
fn spe_idx_follows_antenna_count() {
    assert_eq!(m::spe_idx(2), 24);
    assert_eq!(m::spe_idx(1), 0);
    assert_eq!(m::spe_idx(3), 24);
    let mut w = [0u8; 64];
    m::build_txwi(&mut w, &beacon(b"x", 1, false), 3, 1, 0, 0, 0);
    assert_eq!((le32(&w[28..]) >> 11) & 0x1f, 24);
    m::txwi_set_spe(&mut w, 0);
    assert_eq!((le32(&w[28..]) >> 11) & 0x1f, 0);
    assert_eq!(le32(&w[28..]) & !(0x1f << 11), 8 << 16); // TYPE 0, SUB_TYPE 8 은 그대로
    // 한 경로 MT7902 (NIC 능력 nss 1): 관리 프레임 SPE_IDX 0, 채널 정보 경로 1
    let (p, r) = (synth_patch(5000), std_ram());
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    mt.bus().nss = 1;
    assert_eq!(mt.start(), DevState::Ready);
    assert!(mt.tx_mgmt(&beacon(b"x", 1, false)));
    let w = *mt.bus().txwi.last().unwrap();
    assert_eq!((le32(&w[28..]) >> 11) & 0x1f, 0);
    let ci = mt.bus().cmds.iter().find(|c| c.key() == ('E', u16::from(m::EXT_SET_RX_PATH))).unwrap().clone();
    assert_eq!(&ci.data()[3..5], &[1, 1]);
    // 2x2 MT7921 은 24 그대로
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    assert_eq!(mt.start(), DevState::Ready);
    assert!(mt.tx_mgmt(&beacon(b"x", 1, false)));
    assert_eq!((le32(&mt.bus().txwi.last().unwrap()[28..]) >> 11) & 0x1f, 24);
}

/// 실제 MT7921 파일 (`무선랜에 관한 모든것\펌웨어\MT7921\`, 없으면 건너뜀): 패치 1 구역(암호 없음), RAM 5 영역 중 NON_DL 하나 빼고 4 개, 모두 암호 없음
#[test]
fn real_mt7961_firmware_files_parse_if_present() {
    let dir = std::format!("{}/../../../무선랜에 관한 모든것/펌웨어/MT7921/", env!("CARGO_MANIFEST_DIR"));
    let (Ok(p), Ok(r)) = (std::fs::read(std::format!("{dir}WIFI_MT7961_patch_mcu_1_2_hdr.bin")), std::fs::read(std::format!("{dir}WIFI_RAM_CODE_MT7961_1.bin"))) else {
        return;
    };
    let pi = m::patch_info(&p).unwrap();
    assert_eq!(pi.n, 1);
    assert_eq!((pi.segs[0].addr, pi.segs[0].off), (0x90_0000, 160));
    assert_eq!(pi.segs[0].mode, m::DL_MODE_NEED_RSP, "패치 암호 없음");
    assert_eq!(m::init_download_cmd(pi.segs[0].addr), m::CMD_PATCH_START_REQ);
    let ri = m::ram_info(&r).unwrap();
    assert_eq!(ri.n, 4, "5 영역 중 NON_DL 하나 빼고");
    assert_eq!(ri.override_addr, 0x91_5000);
    for s in &ri.segs[..ri.n] {
        assert_eq!(s.mode & (m::DL_MODE_ENCRYPT | m::DL_CONFIG_ENCRY_MODE_SEL | m::DL_MODE_RESET_SEC_IV), 0, "RAM 암호 없음");
        assert_eq!(s.mode & m::DL_MODE_NEED_RSP, m::DL_MODE_NEED_RSP);
        assert_eq!(m::init_download_cmd(s.addr), m::CMD_TARGET_ADDRESS_LEN_REQ);
    }
    let end = ri.segs[..ri.n].iter().map(|s| s.off + s.len).max().unwrap();
    assert!(end <= r.len() - 36);
    // 가짜 칩으로 끝까지 켜 본다 (조각을 이어 붙이면 파일 그대로)
    let mut mt = new_kind(&p, &r, Kind::Mt7921);
    assert_eq!(mt.start(), DevState::Ready);
    let mut want = p[160..160 + pi.segs[0].len].to_vec();
    for s in &ri.segs[..ri.n] {
        want.extend_from_slice(&r[s.off..s.off + s.len]);
    }
    assert!(mt.bus().fwdl == want);
}

/// 실제 MT7902 파일 (`무선랜에 관한 모든것\펌웨어\MT7902\`, 없으면 건너뜀): 패치 1 구역(암호 1), RAM 4 영역 중 3 개, 암호
#[test]
fn real_mt7902_firmware_files_parse_if_present() {
    let dir = std::format!("{}/../../../무선랜에 관한 모든것/펌웨어/MT7902/", env!("CARGO_MANIFEST_DIR"));
    let (Ok(p), Ok(r)) = (std::fs::read(std::format!("{dir}WIFI_MT7902_patch_mcu_1_1_hdr.bin")), std::fs::read(std::format!("{dir}WIFI_RAM_CODE_MT7902_1.bin"))) else {
        return;
    };
    let pi = m::patch_info(&p).unwrap();
    assert_eq!(pi.n, 1);
    assert_eq!((pi.segs[0].addr, pi.segs[0].off), (0x90_0000, 160));
    assert_eq!(pi.segs[0].mode, m::DL_MODE_NEED_RSP | m::DL_MODE_ENCRYPT | m::DL_MODE_RESET_SEC_IV);
    let ri = m::ram_info(&r).unwrap();
    assert_eq!(ri.n, 3, "4 영역 중 NON_DL 하나 빼고");
    assert_eq!(ri.override_addr, 0x91_8400);
    for s in &ri.segs[..ri.n] {
        assert_eq!(s.mode, m::DL_MODE_NEED_RSP | m::DL_MODE_ENCRYPT | m::DL_MODE_RESET_SEC_IV);
    }
    let end = ri.segs[..ri.n].iter().map(|s| s.off + s.len).max().unwrap();
    assert!(end <= r.len() - 36);
    let mut mt = new_kind(&p, &r, Kind::Mt7902);
    assert_eq!(mt.start(), DevState::Ready);
    let fs = mt.bus().cmds.iter().find(|c| c.key() == ('L', 0x02)).unwrap().clone();
    assert_eq!(fs.data(), &[1, 0, 0, 0, 0x00, 0x84, 0x91, 0][..]);
}

// made in Kim.T.W. 수정일 : 2026-12-19
//! 인텔 7000 집안(AC 3165) 드라이버 시험: 가짜 칩(서비스 채널 펌웨어 싣기·켜기용/본 펌웨어·NVM·PHY DB·한 줄 수신 링·128 바이트 TFD)으로
//! 켜기 순서와 명령 바이트를 리눅스 iwlwifi 와 대조하고, LMAC 스캔·인증·결합·4-way·CCMP 까지 흉내 공유기와 주고받는다.
//! 가짜 칩은 이 드라이버가 이해한 대로만 답하므로 **실제 칩과의 일치는 보장하지 못한다**.
//!
//! 블록 판: 붙박이 `iwl7_tests.rs` 를 그대로 옮기고, 드라이버가 연결부(호스트 함수 표 → `abi::HostBus`)를 거쳐 가짜 칩을 부르게 했다(`Thru`).
//! 칩 표가 한 줄이라 칩 줄 시험만 이 블록에 맞췄다. 맨 아래 `block_matches_built_in_*` 는 같은 가짜 칩으로 붙박이 드라이버(`wifi::iwl7`)도 돌려
//! 버스 호출(레지스터·DMA·시계·기록)을 한 줄씩 대조한다 — 켜기·스캔·접속(4-way·CCMP 위아래·끊김·정리).

use super::*;
use crate::abi::testhost::Thru;
use crate::dev::{LinkState, LogSink, WifiLink};
use crate::iwl::CHIPS;
use crate::tests::{FakeAp, setup};
use net::Nic;
use std::collections::{HashMap, VecDeque};
use std::string::String;
use std::vec::Vec;

const DMA_BASE: u32 = 0x1000_0000;
const MAC: [u8; 6] = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
const BSSID: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
const HW_REV_7265D: u32 = 0x210;

/// 보낸 명령 (번호, 내용)
type Sent = (u16, Vec<u8>);

struct FakeBus {
    regs: HashMap<u32, u32>,
    prph: HashMap<u32, u32>,
    prph_raddr: u32,
    dma: Vec<u8>,
    us: u64,
    log: Vec<String>,
    hw_rev: u32,
    int: u32,
    /// 서비스 채널로 실은 조각 (SRAM 주소, 길이, 첫 바이트, LMPM_CHICK 켜짐)
    loads: Vec<(u32, u32, u8, bool)>,
    /// 몇 번째 펌웨어가 떴나 (1 = INIT, 2 = RT)
    boots: u32,
    rx_on: bool,
    hw_w: u32,
    closed: u32,
    drv_w: u32,
    pending: VecDeque<Vec<u8>>,
    cmds: Vec<Sent>,
    cmd_rp: u16,
    txq_rp: HashMap<u16, u16>,
    /// 보낸 프레임 (큐, 명령 머리 60, 프레임, 바이트 수 칸)
    tx_frames: Vec<(u16, Vec<u8>, Vec<u8>, u16)>,
    scan_beacon: Option<(Vec<u8>, u8, u8)>,
    send_init_complete: bool,
    send_papd: bool,
    fw_err_on_scan: bool,
    mcc_valid: u64,
}

fn le16(p: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([p[o], p[o + 1]])
}
fn le32(p: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}

impl FakeBus {
    fn new(hw_rev: u32) -> Self {
        Self {
            regs: HashMap::new(),
            prph: HashMap::new(),
            prph_raddr: 0,
            dma: std::vec![0; DMA_NEED],
            us: 0,
            log: Vec::new(),
            hw_rev,
            int: 0,
            loads: Vec::new(),
            boots: 0,
            rx_on: false,
            hw_w: 0,
            closed: 0,
            drv_w: 0,
            pending: VecDeque::new(),
            cmds: Vec::new(),
            cmd_rp: 0,
            txq_rp: HashMap::new(),
            tx_frames: Vec::new(),
            scan_beacon: None,
            send_init_complete: true,
            send_papd: true,
            fw_err_on_scan: false,
            mcc_valid: u64::MAX,
        }
    }

    fn adv(&mut self, ms: u32) {
        self.us += u64::from(ms) * 1000;
    }

    fn off(a: u32) -> usize {
        (a - DMA_BASE) as usize
    }

    fn push_pkt(&mut self, cmd: u8, grp: u8, seq: u16, pl: &[u8]) {
        let mut p = Vec::new();
        p.extend_from_slice(&((4 + pl.len()) as u32).to_le_bytes());
        p.extend_from_slice(&[cmd, grp]);
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(pl);
        self.pending.push_back(p);
        self.deliver();
    }

    /// 한 줄 수신 링: 빈 칸 i 의 버퍼(`RBD[i] << 8`)에 패킷 하나, 닫은 수는 rb_stts 에
    fn deliver(&mut self) {
        if !self.rx_on {
            return;
        }
        while self.hw_w != self.drv_w {
            let Some(p) = self.pending.pop_front() else { break };
            let a = le32(&self.dma, D_RBD + self.hw_w as usize * 4) << 8;
            let o = Self::off(a);
            self.dma[o..o + p.len()].copy_from_slice(&p);
            let e = o + p.len().div_ceil(64) * 64;
            self.dma[e..e + 4].copy_from_slice(&c::FRAME_INVALID.to_le_bytes());
            self.hw_w = (self.hw_w + 1) % 256;
            self.closed = (self.closed + 1) & 0xFFF;
            let st = (self.closed as u16).to_le_bytes();
            self.dma[D_STTS..D_STTS + 2].copy_from_slice(&st);
        }
    }

    /// RX_PHY + RX_MPDU (프레임 뒤 상태: CRC·OVERRUN 좋음, 칩 복호 없음)
    fn inject_frame(&mut self, f: &[u8], chan: u8, energy: u8) {
        let mut phy = std::vec![0u8; 68];
        phy[22..24].copy_from_slice(&u16::from(chan).to_le_bytes());
        phy[28] = energy;
        phy[29] = energy + 3;
        self.push_pkt(k::N_RX_PHY, 0, 0x8000, &phy);
        let mut m = std::vec![0u8; 4];
        m[0..2].copy_from_slice(&(f.len() as u16).to_le_bytes());
        m.extend_from_slice(f);
        m.extend_from_slice(&3u32.to_le_bytes());
        self.push_pkt(k::N_RX_MPDU, 0, 0x8000, &m);
    }

    /// 1세대 TFD 를 모은다 (TB 수 +3, TB i: 주소 +4+6i, 길이 +8+6i >> 4)
    fn gather(&self, tfd: usize) -> (usize, Vec<u8>) {
        let n = usize::from(self.dma[tfd + 3]);
        let mut v = Vec::new();
        for i in 0..n {
            let a = Self::off(le32(&self.dma, tfd + 4 + 6 * i));
            let hl = le16(&self.dma, tfd + 8 + 6 * i);
            assert_eq!(hl & 0xF, 0, "주소 위 4 비트");
            let l = usize::from(hl >> 4);
            v.extend_from_slice(&self.dma[a..a + l]);
        }
        (n, v)
    }

    fn alive(&mut self) {
        let mut a = std::vec![0u8; 68];
        a[0..2].copy_from_slice(&c::ALIVE_OK.to_le_bytes());
        a[4..8].copy_from_slice(&29u32.to_le_bytes());
        a[20..24].copy_from_slice(&0x0080_0000u32.to_le_bytes());
        a[40..44].copy_from_slice(&0x0080_A000u32.to_le_bytes());
        self.push_pkt(k::N_ALIVE, 0, 0x8000, &a);
    }

    fn calib(&mut self, ty: u16, data: &[u8]) {
        let mut p = ty.to_le_bytes().to_vec();
        p.extend_from_slice(&(data.len() as u16).to_le_bytes());
        p.extend_from_slice(data);
        self.push_pkt(k::N_CALIB_RES, 0, 0x8000, &p);
    }

    fn cmd_kick(&mut self, wp: u16) {
        while self.cmd_rp != wp {
            let (_, b) = self.gather(D_CMDQ + usize::from(self.cmd_rp) * k::TFD_SIZE);
            let grp = b[1];
            let id = u16::from(grp) << 8 | u16::from(b[0]);
            let seq = le16(&b, 2);
            assert_eq!(seq, self.cmd_rp, "순번 = 쓰기 자리");
            let pl = if grp == 0 {
                b[4..].to_vec()
            } else {
                let n = usize::from(le16(&b, 4));
                b[8..8 + n].to_vec()
            };
            self.cmds.push((id, pl.clone()));
            self.cmd_rp = (self.cmd_rp + 1) % 256;
            let mut rsp = std::vec![0u8; 4];
            match id {
                k::C_NVM_ACCESS => {
                    let s = le16(&pl, 2);
                    let mut d = std::vec![0u8; 0x800];
                    if s == 0 {
                        d[0x2A..0x30].copy_from_slice(&[MAC[1], MAC[0], MAC[3], MAC[2], MAC[5], MAC[4]]);
                    } else {
                        d[0..2].copy_from_slice(&0x0C1Fu16.to_le_bytes());
                        d[4..6].copy_from_slice(&0x3u16.to_le_bytes());
                    }
                    rsp = std::vec![0u8; 8];
                    rsp[2..4].copy_from_slice(&(d.len() as u16).to_le_bytes());
                    rsp[4..6].copy_from_slice(&s.to_le_bytes());
                    rsp.extend_from_slice(&d);
                }
                k::C_ADD_STA => rsp[0] = 1,
                k::C_MCC_UPDATE => {
                    rsp = std::vec![0u8; 16 + 4 * 39];
                    rsp[4..6].copy_from_slice(&u16::from_be_bytes(*b"ZZ").to_le_bytes());
                    rsp[12..16].copy_from_slice(&39u32.to_le_bytes());
                    for i in 0..39 {
                        let v = u32::from(self.mcc_valid >> i & 1 != 0);
                        rsp[16 + 4 * i..20 + 4 * i].copy_from_slice(&v.to_le_bytes());
                    }
                }
                k::C_TIME_EVENT if le32(&pl, 4) == k::ACT_ADD => {
                    rsp = std::vec![0u8; 16];
                    rsp[8..12].copy_from_slice(&7u32.to_le_bytes());
                }
                _ => {}
            }
            self.push_pkt(b[0], grp, seq, &rsp);
            match id {
                k::C_PHY_CFG if self.boots == 1 => {
                    self.calib(1, &[0xC1; 10]);
                    self.calib(2, &[0xC2; 6]);
                    if self.send_papd {
                        self.calib(4, &[1, 0, 0xD1, 0xD1]);
                        self.calib(4, &[0, 0, 0xD0, 0xD0]);
                    }
                    self.calib(5, &[0, 0, 0xE0, 0xE0, 0xE0, 0xE0]);
                    if self.send_init_complete {
                        self.push_pkt(k::N_INIT_COMPLETE, 0, 0x8000, &[0; 4]);
                    }
                }
                k::C_SCAN_REQ => {
                    if self.fw_err_on_scan {
                        self.int |= c::INT_SW_ERR;
                    }
                    if let Some((f, ch, e)) = self.scan_beacon.clone() {
                        self.inject_frame(&f, ch, e);
                    }
                    self.push_pkt(k::N_SCAN_COMPLETE, 0, 0x8000, &[1, 0, 1, 0]);
                }
                k::C_TIME_EVENT if le32(&pl, 4) == k::ACT_ADD => {
                    let mut d = std::vec![0u8; 24];
                    d[8] = 7;
                    d[16] = 1;
                    d[20] = 1;
                    self.push_pkt(k::N_TIME_EVENT, 0, 0x8000, &d);
                }
                _ => {}
            }
        }
    }

    fn data_kick(&mut self, q: u16, wp: u16) {
        let mut rp = self.txq_rp.get(&q).copied().unwrap_or(0);
        if q != k::Q_MGMT {
            // 링을 안 받은 큐 (보조 큐 1) — 쓰기 자리만 맞춘다
            self.txq_rp.insert(q, wp);
            return;
        }
        while rp != wp {
            let idx = usize::from(rp);
            let (n, b) = self.gather(D_TXQ + idx * k::TFD_SIZE);
            assert!(n == 2 || n == 3);
            let bce = le16(&self.dma, D_BC + (usize::from(q) * k::BC_PER_Q + idx) * 2);
            self.tx_frames.push((q, b[..k::TX_HDR].to_vec(), b[k::TX_HDR..].to_vec(), bce));
            rp = (rp + 1) % 256;
            let mut r = std::vec![0u8; 44];
            r[0] = 1;
            r[36..38].copy_from_slice(&1u16.to_le_bytes());
            r[40..44].copy_from_slice(&u32::from(rp).to_le_bytes());
            self.push_pkt(k::N_TX, 0, q << 8 | idx as u16, &r);
        }
        self.txq_rp.insert(q, rp);
    }

    fn cmd_ids(&self) -> Vec<u16> {
        self.cmds.iter().map(|c| c.0).collect()
    }
}

impl LogSink for FakeBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.log.push(std::format!("{a}"));
    }
}

impl Bus for FakeBus {
    fn r8(&mut self, off: u32) -> u8 {
        self.r32(off & !3).wrapping_shr(8 * (off & 3)) as u8
    }
    fn r16(&mut self, off: u32) -> u16 {
        self.r32(off & !3).wrapping_shr(8 * (off & 3)) as u16
    }
    fn r32(&mut self, off: u32) -> u32 {
        let v = self.regs.get(&off).copied().unwrap_or(0);
        match off {
            c::CSR_HW_REV => self.hw_rev,
            c::CSR_INT => self.int,
            c::CSR_GP_CNTRL => {
                let mut g = v | c::GP_HW_RF_KILL_SW;
                if v & c::GP_INIT_DONE != 0 {
                    g |= c::GP_MAC_CLOCK_READY;
                }
                g
            }
            c::CSR_RESET => v | c::RESET_MASTER_DISABLED,
            c::HBUS_TARG_PRPH_RDAT => self.prph.get(&self.prph_raddr).copied().unwrap_or(0),
            c::HBUS_TARG_MEM_RDAT => 0xDEAD_0000,
            k::FH_TSSR_TX_STATUS => 0x00FF_0000,
            k::FH_RX_STATUS => k::FH_RX_STATUS_IDLE,
            _ => v,
        }
    }
    fn w8(&mut self, off: u32, v: u8) {
        self.regs.insert(off, u32::from(v));
    }
    fn w16(&mut self, _off: u32, _v: u16) {
        panic!("16 비트 쓰기는 쓰지 않는다");
    }
    fn w32(&mut self, off: u32, v: u32) {
        match off {
            c::CSR_INT => {
                self.int &= !v;
                return;
            }
            c::HBUS_TARG_PRPH_RADDR => {
                assert_eq!(v >> 24, 3);
                self.prph_raddr = v & 0xF_FFFF;
            }
            c::HBUS_TARG_PRPH_WDAT => {
                let a = self.regs.get(&c::HBUS_TARG_PRPH_WADDR).copied().unwrap_or(0);
                assert_eq!(a >> 24, 3);
                self.prph.insert(a & 0xF_FFFF, v);
            }
            x if x == k::fh_tx_config(k::FH_SRVC_CHNL) && v == k::FH_TX_CONFIG_LOAD => {
                // 서비스 채널 DMA: 바로 끝내고 FH_TX 끼어들기
                assert!(self.regs.get(&c::CSR_GP_CNTRL).copied().unwrap_or(0) & c::GP_MAC_ACCESS_REQ != 0, "NIC 를 잡고 싣는다");
                let dst = self.regs[&k::FH_SRVC_SRAM_ADDR];
                let pa = self.regs[&k::FH_TFDIB_CTRL0];
                let len = self.regs[&k::FH_TFDIB_CTRL1] & 0x0FFF_FFFF;
                assert_eq!(self.regs[&k::FH_TX_BUF_STS], k::FH_TX_BUF_STS_VAL);
                let chick = self.prph.get(&(k::LMPM_CHICK & 0xF_FFFF)).copied().unwrap_or(0) & 1 != 0;
                let first = self.dma[Self::off(pa)];
                self.loads.push((dst, len, first, chick));
                self.int |= k::INT_FH_TX;
            }
            c::CSR_RESET if v == 0 => {
                // CPU 시작 → ALIVE
                self.boots += 1;
                self.cmd_rp = 0;
                self.txq_rp.clear();
                self.alive();
            }
            k::FH_RX_CONFIG => {
                self.rx_on = v == k::FH_RX_CONFIG_VAL;
                if self.rx_on {
                    self.hw_w = 0;
                    self.closed = 0;
                    self.pending.clear();
                }
            }
            k::FH_RX_WPTR => {
                assert_eq!(v & 7, 0);
                self.drv_w = v % 256;
                self.deliver();
            }
            c::HBUS_TARG_WRPTR => {
                let q = ((v >> 8) & 0x1F) as u16;
                let wp = (v & 0xFF) as u16;
                if q == 0 {
                    if self.boots > 0 {
                        self.cmd_kick(wp);
                    }
                } else {
                    self.data_kick(q, wp);
                }
            }
            _ => {}
        }
        self.regs.insert(off, v);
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

// ---------------------------------------------------------------- 가짜 펌웨어
fn tlv(out: &mut Vec<u8>, t: u32, d: &[u8]) {
    out.extend_from_slice(&t.to_le_bytes());
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(d);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn sec(out: &mut Vec<u8>, t: u32, addr: u32, len: usize, fill: u8) {
    let mut d = addr.to_le_bytes().to_vec();
    d.extend(std::iter::repeat_n(fill, len));
    tlv(out, t, &d);
}

fn bits(idx: u32, list: &[u32]) -> [u8; 8] {
    let mut w = 0u32;
    for b in list {
        if b / 32 == idx {
            w |= 1 << (b % 32);
        }
    }
    let mut o = [0u8; 8];
    o[..4].copy_from_slice(&idx.to_le_bytes());
    o[4..].copy_from_slice(&w.to_le_bytes());
    o
}

fn calib_tlv(ty: u32, flow: u32, ev: u32) -> [u8; 12] {
    let mut o = [0u8; 12];
    o[..4].copy_from_slice(&ty.to_le_bytes());
    o[4..8].copy_from_slice(&flow.to_le_bytes());
    o[8..].copy_from_slice(&ev.to_le_bytes());
    o
}

/// 7265D-29 모양 합성: RT 3 조각(하나는 128 KiB 넘음, 하나는 0x40000 대) + 구분 · INIT 2 조각 · 보정 · SKU · 능력(LAR 1, DQA 12)
fn synth(dqa: bool) -> Vec<u8> {
    let mut f = std::vec![0u8; 88];
    f[4..8].copy_from_slice(&fw::MAGIC.to_le_bytes());
    f[8..12].copy_from_slice(b"7265");
    f[72..76].copy_from_slice(&29u32.to_le_bytes());
    tlv(&mut f, fw::TLV_PHY_SKU, &0x0033_0018u32.to_le_bytes());
    tlv(&mut f, fw::TLV_NUM_OF_CPU, &1u32.to_le_bytes());
    tlv(&mut f, fw::TLV_N_SCAN_CHANNELS, &40u32.to_le_bytes());
    tlv(&mut f, fw::TLV_DEF_CALIB, &calib_tlv(0, 0x008C_15FB, 0x9133));
    tlv(&mut f, fw::TLV_DEF_CALIB, &calib_tlv(1, 0x008C_15FB, 0));
    let caps: &[u32] = if dqa { &[1, 12, 29, 74, 75] } else { &[1] };
    for i in 0..4 {
        tlv(&mut f, fw::TLV_ENABLED_CAPABILITIES, &bits(i, caps));
    }
    sec(&mut f, fw::TLV_SEC_RT, 0x0080_0000, 3000, 0x11);
    sec(&mut f, fw::TLV_SEC_RT, 0, 0x20000 + 100, 0x12);
    sec(&mut f, fw::TLV_SEC_RT, 0x0004_0000, 700, 0x13);
    sec(&mut f, fw::TLV_SEC_RT, fw::SEP_CPU, 28, 0);
    sec(&mut f, fw::TLV_SEC_INIT, 0x0080_0000, 2000, 0x21);
    sec(&mut f, fw::TLV_SEC_INIT, 0, 5000, 0x22);
    sec(&mut f, fw::TLV_SEC_INIT, fw::SEP_CPU, 28, 0);
    f
}

fn chip() -> &'static Chip {
    CHIPS.iter().find(|c| c.devices.contains(&0x3165)).unwrap()
}

fn new_drv(f: &[u8]) -> Iwl7<'_, Thru<FakeBus>> {
    Iwl7::new(Thru::new(FakeBus::new(HW_REV_7265D)), f, chip())
}

fn run_ms(d: &mut Iwl7<'_, Thru<FakeBus>>, ms: u32) {
    for _ in 0..ms {
        d.bus().adv(1);
        d.poll(0);
    }
}

fn has_log(d: &mut Iwl7<'_, Thru<FakeBus>>, s: &str) -> bool {
    d.bus().log.iter().any(|l| l.contains(s))
}

fn beacon(ssid: &[u8], chan: u8) -> Vec<u8> {
    let mut f = std::vec![0u8; 36];
    f[0] = 0x80;
    f[4..10].fill(0xFF);
    f[10..16].copy_from_slice(&BSSID);
    f[16..22].copy_from_slice(&BSSID);
    f[24..32].copy_from_slice(&0x1234_5678u64.to_le_bytes());
    f[32] = 100;
    f[34] = 0x11;
    f[35] = 0x04;
    f.extend_from_slice(&[0, ssid.len() as u8]);
    f.extend_from_slice(ssid);
    f.extend_from_slice(&[3, 1, chan]);
    f.extend_from_slice(&[5, 4, 1, 3, 0, 0]);
    f.extend_from_slice(&crate::dot11::own_rsn_ie([0x00, 0x0F, 0xAC, 0x04]));
    f
}

fn real_file(name: &str) -> Option<Vec<u8>> {
    let p = std::format!("{}/../../../무선랜에 관한 모든것/펌웨어/IWLWIFI/{}", env!("CARGO_MANIFEST_DIR"), name);
    std::fs::read(p).ok()
}

// ---------------------------------------------------------------- 순수 부품
#[test]
fn gen1_tfd_header_and_byte_count() {
    let mut h = [0u8; 8];
    assert_eq!(k::cmd_hdr(&mut h, k::C_PHY_CFG, 5, 12, 0), 4);
    assert_eq!(&h[..4], &[0x6a, 0, 5, 0]);
    assert_eq!(k::cmd_hdr(&mut h, k::C_DQA_ENABLE, 9, 4, 0), 8);
    assert_eq!(h, [0x00, 5, 9, 0, 4, 0, 0, 0]);
    let mut t = [0u8; k::TFD_SIZE];
    k::tfd(&mut t, &[(0x1234_5000, 20), (0x1234_5014, 300)]);
    assert_eq!(t[3], 2);
    assert_eq!(le32(&t, 4), 0x1234_5000);
    assert_eq!(le16(&t, 8), 20 << 4);
    assert_eq!(le32(&t, 10), 0x1234_5014);
    assert_eq!(le16(&t, 14), 300 << 4);
    // 7000: (프레임 + 8) / 4 올림 | STA << 12
    assert_eq!(k::bc_entry(100, 0), 27);
    assert_eq!(k::bc_entry(101, 1), 28 | 1 << 12);
    assert_eq!(k::BC_TBL_BYTES, 19840);
    assert_eq!((k::fh_cbbc(0), k::fh_cbbc(15), k::fh_cbbc(16), k::fh_cbbc(20), k::fh_cbbc(30)), (0x19D0, 0x1A0C, 0x1BF0, 0x1B20, 0x1B48));
}

#[test]
fn gen1_command_payloads_match_linux_structs() {
    let mut b = [0u8; 2048];
    assert_eq!(k::sf_cfg_init_off(&mut b), 92);
    assert_eq!((le32(&b, 0), le32(&b, 4), le32(&b, 8), le32(&b, 12), le32(&b, 48), le32(&b, 52), le32(&b, 56), le32(&b, 84), le32(&b, 88)), (3, 4096, 8192, 1_000_000, 1_000_000, 400, 160, 400, 160));
    assert_eq!(k::scd_txq_cfg(&mut b, 0, 8, 5, true, 3), 12);
    assert_eq!(&b[..12], &[0, 0, 8, 5, 1, 0, 3, 64, 0, 0, 0, 0]);
    let s = k::Sta { sta_id: 1, mac_id: 4, queues: 2, ..k::Sta::default() };
    assert_eq!(k::add_sta(&mut b, &s), 44);
    assert_eq!((b[0], le16(&b, 2), le32(&b, 4), b[16], le32(&b, 40)), (0, 0xFFFF, 4, 1, 2));
    assert_eq!(k::phy_ctx(&mut b, k::ACT_ADD, 6, 1, 1), 36);
    assert_eq!((le32(&b, 4), b[16], b[17], b[18], le32(&b, 20), le32(&b, 24)), (1, 1, 6, 0, 1, 0x1402));
    assert_eq!(k::phy_ctx(&mut b, k::ACT_ADD, 36, 1, 1), 36);
    assert_eq!(b[16], 0);
    assert_eq!(k::binding(&mut b, k::ACT_ADD), 24);
    assert_eq!((le32(&b, 4), le32(&b, 8), le32(&b, 12), le32(&b, 16), le32(&b, 20)), (1, 0, 0xFFFF_FFFF, 0xFFFF_FFFF, 0));
    assert_eq!(k::binding(&mut b, k::ACT_REMOVE), 24);
    assert_eq!(le32(&b, 8), 0xFFFF_FFFF);
    assert_eq!(k::time_quota(&mut b, true), 48);
    assert_eq!((le32(&b, 0), le32(&b, 4), le32(&b, 12), le32(&b, 36)), (0, 128, 0xFFFF_FFFF, 0xFFFF_FFFF));
    assert_eq!(k::time_event(&mut b, true, 0), 36);
    assert_eq!((le32(&b, 4), le32(&b, 16), le32(&b, 24), le32(&b, 28), b[32], le16(&b, 34)), (1, 500, 1, 600, 1, 0x0803));
    let m = k::Mac { action: k::ACT_MODIFY, mac: MAC, bssid: BSSID, assoc: true, aid: 3, bi: 100, dtim_period: 2, dtim_tsf: 0x1_0000_0000, dtim_time: 77, cap: 0x0431, five: false };
    assert_eq!(k::mac_ctx(&mut b, &m), 148);
    assert_eq!((le32(&b, 4), le32(&b, 8), &b[16..22], &b[24..30]), (2, 5, &MAC[..], &BSSID[..]));
    assert_eq!((le32(&b, 32), le32(&b, 36), le32(&b, 44), le32(&b, 48), le32(&b, 52)), (0x0F, 0x15, 0x20, 0x10, 0x44));
    assert_eq!((le16(&b, 68), le16(&b, 70), b[72], b[73], le16(&b, 74)), (15, 1023, 3, 2, 0));
    assert_eq!((le16(&b, 76), b[81], le16(&b, 82), b[89], le16(&b, 90)), (7, 4, 3008, 8, 1504));
    assert_eq!((le32(&b, 100), le32(&b, 104), le32(&b, 112), le32(&b, 116), le32(&b, 124), le32(&b, 132), le32(&b, 136)), (1, 77, 1, 100, 200, 10, 3));
    // LMAC 스캔: 고정 764 + 40 칸 + 탐색 틀
    let n = k::scan_req(&mut b, &[1, 6, 36], 40, &MAC, 3);
    assert_eq!(n, 1772);
    assert_eq!((b[4], b[5], b[6], b[7], b[8], le16(&b, 10), le32(&b, 12), le32(&b, 24), le32(&b, 28)), (3, 10, 110, 44, 90, 0x01B7, 0x83, 1, 0x44));
    assert_eq!((le32(&b, 32), le32(&b, 36), b[40], le32(&b, 48)), (0x3000, 0x420A, 1, 0x400D));
    assert_eq!((le32(&b, 736), le32(&b, 740), b[750], b[751]), (6, 1, 1, 1));
    assert_eq!((le32(&b, 764), le16(&b, 768), le16(&b, 770)), (0x1000_0000, 1, 1));
    assert_eq!(le16(&b, 764 + 24 + 4), 36);
    let p = 764 + 480;
    assert_eq!((le16(&b, p + 2), b[p + 16]), (26, 0x40));
    assert_eq!(&b[p + 26..p + 32], &MAC);
    // 송신 명령
    let mut h = [0u8; k::TX_HDR];
    k::tx_cmd(&mut h, 5 << 8 | 3, 30, k::TX_FLG_ACK | k::TX_FLG_SEQ_CTL, k::RATE_CCK1, 8, true, 3, 0xABCD);
    assert_eq!((h[0], le16(&h, 2), le16(&h, 4), le16(&h, 6), le32(&h, 8), le32(&h, 16)), (0x1c, 0x503, 30, 0x0C00, 0x2008, 0x420A));
    assert_eq!((le32(&h, 44), le32(&h, 48), h[53], h[54], h[55], le16(&h, 56)), (0xFFFF_FFFF, 0xABCD, 3, 3, 8, 3));
}

#[test]
fn nvm_mac_and_mcc_and_alive_parse() {
    let mut hw = [0u8; 0x40];
    hw[0x2A..0x30].copy_from_slice(&[0x11, 0x02, 0x33, 0x22, 0x55, 0x44]);
    assert_eq!(k::nvm_mac(&hw), Some(MAC));
    let mut r = std::vec![0u8; 16 + 4 * 39];
    r[4] = b'R';
    r[5] = b'K';
    r[12] = 39;
    for i in [0usize, 5, 10, 14, 15, 38] {
        r[16 + 4 * i] = 1;
    }
    assert_eq!(k::parse_mcc(&r), Some((*b"KR", 1 | 1 << 5 | 1 << 10, 1 | 2 | 1 << 24)));
    let mut a = std::vec![0u8; 68];
    a[0] = 0xFE;
    a[1] = 0xCA;
    a[40] = 0x34;
    assert_eq!(k::parse_alive(&a).map(|x| (x.status, x.scd_base)), Some((0xCAFE, 0x34)));
    assert!(k::parse_alive(&a[..60]).is_none());
}

#[test]
fn synthetic_and_real_7265d_parse() {
    let f = synth(true);
    let im = fw::parse_gen1(&f).unwrap();
    assert_eq!((im.n_lmac, im.n_init, im.n_cpu, im.n_scan_channels, im.phy_sku), (3, 2, 1, 40, 0x0033_0018));
    assert_eq!(im.calib, [(0x008C_15FB, 0x9133), (0x008C_15FB, 0), (0, 0)]);
    assert!(fw::parse(&f).is_err(), "UMAC 없음 → 22000 용으로는 안 됨");
    if let Some(r) = real_file("iwlwifi-7265D-29.ucode") {
        let im = fw::parse_gen1(&r).unwrap();
        let rt: Vec<(u32, u32)> = im.lmac[..im.n_lmac].iter().map(|s| (s.addr, s.len)).collect();
        assert_eq!(rt, std::vec![(0x80_0000, 98304), (0, 196608), (0x40000, 69268)]);
        let ini: Vec<u32> = im.init[..im.n_init].iter().map(|s| s.len).collect();
        assert_eq!(ini, std::vec![98304, 196608, 27856]);
        assert_eq!((im.n_cpu, im.phy_sku, im.n_scan_channels), (1, 0x0033_0018, 40));
        assert_eq!(im.calib[0], (0x008C_15FB, 0x9133));
        assert_eq!(im.calib[1], (0x008C_15FB, 0));
        assert!(im.has_capa(fw::CAPA_DQA_SUPPORT) && im.has_capa(fw::CAPA_LAR_SUPPORT));
        assert!(!im.has_capa(fw::CAPA_UMAC_SCAN) && !im.has_capa(fw::CAPA_DYNAMIC_QUOTA));
    }
}

#[test]
fn chip_rows_route_to_gen1() {
    // 블록 판: 칩 표는 이 블록의 줄 하나 (AC 3165)
    assert_eq!(CHIPS.len(), 1);
    for id in [0x3165u16, 0x3166] {
        let c = CHIPS.iter().find(|c| c.devices.contains(&id)).unwrap();
        assert!(c.kind.gen1(), "{id:04x}");
        assert_eq!(c.fw_files[0], "DRV\\IWLWIFI\\iwlwifi-7265D-29.ucode");
    }
    assert!(crate::iwl::find_chip(0x8086, 0x095A).is_none() && crate::iwl::find_chip(0x10EC, 0x3165).is_none());
}

// ---------------------------------------------------------------- 켜기
fn ready(f: &[u8]) -> Iwl7<'_, Thru<FakeBus>> {
    let mut d = new_drv(f);
    assert_eq!(d.start(), DevState::Ready, "{:#?}", d.bus().log);
    d
}

#[test]
fn ac3165_bring_up_follows_linux_order() {
    let f = synth(true);
    let mut d = ready(&f);
    assert_eq!(d.mac(), MAC);
    let b = d.bus();
    assert_eq!(b.boots, 2, "INIT 다음 RT");
    // INIT 2 조각 → RT: 3000 · 128K + 100 (두 덩이) · 0x40000 대 (LMPM_CHICK 켜고)
    let l: Vec<(u32, u32, u8, bool)> = b.loads.clone();
    assert_eq!(l[..2], [(0x80_0000, 2000, 0x21, false), (0, 5000, 0x22, false)]);
    assert_eq!(l[2..], [(0x80_0000, 3000, 0x11, false), (0, 0x20000, 0x12, false), (0x20000, 100, 0x12, false), (0x40000, 700, 0x13, true)]);
    assert_eq!(b.prph.get(&(k::LMPM_CHICK & 0xF_FFFF)).copied(), Some(0), "다 실은 뒤 끔");
    // 리눅스 순서: INIT (BT → NVM 0 → NVM 1 → TX_ANT → PHY_CFG) → RT (SF → TX_ANT → PHY_DB ×5 → PHY_CFG → BT → DQA → 보조 큐 → 보조 STA → 온도 → 전원 → MCC → MAC)
    let ids = b.cmd_ids();
    assert_eq!(
        ids,
        std::vec![
            k::C_BT_CONFIG,
            k::C_NVM_ACCESS,
            k::C_NVM_ACCESS,
            k::C_TX_ANT,
            k::C_PHY_CFG,
            k::C_SF_CFG,
            k::C_TX_ANT,
            k::C_PHY_DB,
            k::C_PHY_DB,
            k::C_PHY_DB,
            k::C_PHY_DB,
            k::C_PHY_DB,
            k::C_PHY_CFG,
            k::C_BT_CONFIG,
            k::C_DQA_ENABLE,
            k::C_SCD_QUEUE_CFG,
            k::C_ADD_STA,
            k::C_TEMP_THS,
            k::C_POWER_TABLE,
            k::C_MCC_UPDATE,
            k::C_MAC_CONTEXT,
            k::C_MAC_PM_POWER,
            k::C_BEACON_FILTER
        ]
    );
    // MAC 전원: 40 바이트, 깃발 0(늘 깨어 있음), keep-alive 25 · 비콘 거르기 끔: API 47 없음 → 44 바이트 0
    assert_eq!((b.cmds[21].1.len(), le16(&b.cmds[21].1, 4), le16(&b.cmds[21].1, 6)), (40, 0, 25));
    assert_eq!(b.cmds[22].1, std::vec![0u8; 44]);
    let cmds = b.cmds.clone();
    // NVM 읽기: 구역 0 · 1, 길이 2048
    assert_eq!((le16(&cmds[1].1, 2), le16(&cmds[1].1, 6)), (0, 2048));
    assert_eq!(le16(&cmds[2].1, 2), 1);
    assert_eq!(cmds[3].1, std::vec![3, 0, 0, 0]);
    // 보정: INIT 는 사건 0, RT 는 0x9133
    assert_eq!((le32(&cmds[4].1, 0), le32(&cmds[4].1, 4), le32(&cmds[4].1, 8)), (0x0033_0018, 0x008C_15FB, 0));
    assert_eq!(le32(&cmds[12].1, 8), 0x9133);
    // PHY DB 는 받은 그대로, CFG → NCH → PAPD 0 → PAPD 1 → TXP 0
    let pdb: Vec<(u16, Vec<u8>)> = cmds[7..12].iter().map(|c| (le16(&c.1, 0), c.1[4..4 + usize::from(le16(&c.1, 2))].to_vec())).collect();
    assert_eq!(
        pdb,
        std::vec![(1, std::vec![0xC1; 10]), (2, std::vec![0xC2; 6]), (4, std::vec![0, 0, 0xD0, 0xD0]), (4, std::vec![1, 0, 0xD1, 0xD1]), (5, std::vec![0, 0, 0xE0, 0xE0, 0xE0, 0xE0])]
    );
    // 보조 큐 1 (STA 1, TID 8, FIFO 5) · 보조 STA (MAC_INDEX_AUX, 큐 비트 1)
    assert_eq!(&cmds[15].1[..8], &[0, 1, 8, 1, 1, 0, 5, 64]);
    assert_eq!((cmds[16].1[16], le32(&cmds[16].1, 4), le32(&cmds[16].1, 40)), (1, 4, 2));
    assert_eq!(cmds[17].1.len(), 20);
    assert_eq!(&cmds[19].1[..2], b"ZZ");
    // 스케줄러: 바이트 수 표 · 명령 큐 상태 · FIFO 켬 · DMA 채널
    assert_eq!(b.prph[&(k::SCD_DRAM_BASE & 0xF_FFFF)], (DMA_BASE + D_BC as u32) >> 10);
    assert_eq!(b.prph[&(k::scd_status(0) & 0xF_FFFF)], k::SCD_CMDQ_STATUS);
    assert_eq!(b.prph[&(k::SCD_TXFACT & 0xF_FFFF)], 0xFF);
    assert_eq!(b.regs[&k::fh_tx_config(7)], k::FH_TX_CONFIG_RUN);
    assert_eq!(b.regs[&k::fh_cbbc(0)], (DMA_BASE + D_CMDQ as u32) >> 8);
    assert_eq!(b.regs[&k::fh_cbbc(5)], (DMA_BASE + D_TXQ as u32) >> 8);
    assert_eq!(b.regs[&k::fh_cbbc(30)], (DMA_BASE + D_DUMMY as u32) >> 8);
    // NIC 설정: PHY 종류·단계·대시 + RADIO_SI, MAC 단계 = hw_rev 아래 4 비트
    let hw = b.regs[&c::CSR_HW_IF_CONFIG];
    assert_eq!(hw & (0xF | 0xFC00 | 0x300), (0x18 & 3) << 10 | ((0x18 >> 2) & 3) << 14 | ((0x18 >> 4) & 3) << 12 | 0x200);
    assert!(has_log(&mut d, "IWL7.init_complete res=ok phydb cfg=1 nch=1 papd=2 txp=1"));
    assert!(has_log(&mut d, "IWL7.phydb res=ok sent=5"));
    assert!(has_log(&mut d, "IWL7.ready res=ok"));
    // 명령을 다 받았으면 MAC 깨움을 놓는다 (apmg_wake_up_wa)
    assert_eq!(d.bus().regs[&c::CSR_GP_CNTRL] & c::GP_MAC_ACCESS_REQ, 0);
}

#[test]
fn missing_init_complete_and_no_dqa_fail_cleanly() {
    let f = synth(true);
    let mut d = new_drv(&f);
    d.bus().send_init_complete = false;
    assert_eq!(d.start(), DevState::Failed(FAIL_CMD));
    assert!(has_log(&mut d, "IWL7.init_complete res=fail why=timeout"));
    let f2 = synth(false);
    let mut d = new_drv(&f2);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    assert!(has_log(&mut d, "IWL7.dqa res=missing"));
    let mut d = Iwl7::new(Thru::new(FakeBus::new(HW_REV_7265D)), &[], chip());
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    assert!(has_log(&mut d, "IWL7.fw res=fail why=missing name=DRV\\IWLWIFI\\iwlwifi-7265D-29.ucode"));
}

/// 블록 판: 이 블록에는 7265 줄이 없다 — 7265D 확인(`not_7265d`)은 7265 줄에만 걸린다 (붙박이와 같음)
#[test]
fn old_7265_without_d_is_refused() {
    let f = synth(true);
    let mut d = Iwl7::new(Thru::new(FakeBus::new(0x200)), &f, chip());
    let _ = d.start();
    assert!(has_log(&mut d, "type_7265d=0") && !has_log(&mut d, "why=not_7265d"));
}

#[test]
fn missing_papd_is_logged_as_partial() {
    let f = synth(true);
    let mut d = new_drv(&f);
    d.bus().send_papd = false;
    assert_eq!(d.start(), DevState::Ready);
    assert!(has_log(&mut d, "IWL7.phydb res=partial sent=3 papd=0 txp=1"));
}

#[test]
fn poll_path_bring_up_is_not_blocking() {
    // 쉬는 중 켜기(begin + poll): 한 번의 poll 이 오래 막지 않는다
    let f = synth(true);
    let mut d = new_drv(&f);
    d.begin();
    let mut worst = 0u64;
    for _ in 0..5000 {
        let t0 = d.bus().us;
        d.bus().adv(1);
        d.poll(0);
        worst = worst.max(d.bus().us - t0 - 1000);
        if d.state() == DevState::Ready {
            break;
        }
    }
    assert_eq!(d.state(), DevState::Ready, "{:?}", d.bus().log.iter().rev().take(5).collect::<Vec<_>>());
    // 가장 긴 한 번은 INIT 뒤 멈춤 (리눅스의 5 ms SW 리셋 기다림 포함) 정도
    assert!(worst < 20_000, "poll 한 번 {worst} µs");
}

#[test]
fn mcc_mask_limits_scan_and_connect() {
    let f = synth(true);
    let mut d = new_drv(&f);
    // 2.4 GHz 1~11 만, 5 GHz 는 36·40 만
    d.bus().mcc_valid = 0x7FF | 1 << 14 | 1 << 15;
    assert_eq!(d.start(), DevState::Ready);
    assert!(d.scan_start());
    run_ms(&mut d, 5);
    let sc = d.bus().cmds.iter().rev().find(|c| c.0 == k::C_SCAN_REQ).unwrap().1.clone();
    assert_eq!(sc[4], 13);
    let chans: Vec<u16> = (0..13).map(|i| le16(&sc, 764 + 12 * i + 4)).collect();
    assert_eq!(chans, std::vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 36, 40]);
    let mut ap = Ap::EMPTY;
    ap.chan = 13;
    assert!(!d.assoc_start(&ap, b"x"));
}

#[test]
fn lmac_scan_collects_beacons() {
    let f = synth(true);
    let mut d = ready(&f);
    d.bus().scan_beacon = Some((beacon(b"HomeAP", 6), 6, 40));
    assert!(d.scan_start());
    run_ms(&mut d, 30);
    assert!(!d.scanning());
    assert_eq!(d.aps().len(), 1);
    let a = d.aps().iter().next().unwrap();
    assert_eq!((a.chan, a.rssi, a.bssid), (6, -40, BSSID));
    let n = d.bus().cmds.iter().filter(|c| c.0 == k::C_SCAN_REQ).count();
    assert_eq!(n, 2, "두 번 훑는다");
}

#[test]
fn firmware_error_dumps_and_fails() {
    let f = synth(true);
    let mut d = ready(&f);
    d.bus().fw_err_on_scan = true;
    assert!(d.scan_start());
    run_ms(&mut d, 5);
    assert_eq!(d.state(), DevState::Failed(FAIL_FWERR));
    assert!(has_log(&mut d, "IWL7.fwerr int=") && has_log(&mut d, "ptr=0x800000") && has_log(&mut d, "last_cmd=0x0051"));
    assert!(has_log(&mut d, "IWL7.fwerr valid=0xdead0000"));
    assert!(has_log(&mut d, "IWL7.fwerr data1=0xdead0000"));
}

#[test]
fn power_off_stops_dma_and_sets_wake_me() {
    let f = synth(true);
    let mut d = ready(&f);
    d.power_off();
    assert_eq!(d.state(), DevState::Off);
    let b = d.bus();
    assert_eq!(b.regs[&k::FH_RX_CONFIG], 0);
    assert_eq!(b.regs[&k::fh_tx_config(0)], 0);
    assert_ne!(b.prph[&(k::APMG_PCIDEV_STT & 0xF_FFFF)] & k::APMG_STT_WAKE_ME, 0);
    assert_eq!(b.regs[&c::CSR_GP_CNTRL] & c::GP_INIT_DONE, 0);
}

// ---------------------------------------------------------------- 접속
fn air(b: &mut FakeBus, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    while *seen < b.tx_frames.len() {
        let f = b.tx_frames[*seen].2.clone();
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
                b.inject_frame(&h, 6, 40);
                // 결합 뒤 비콘 하나 (MAC 문맥의 DTIM 시각)
                b.inject_frame(&beacon(b"HomeAP", 6), 6, 40);
                let mut x = std::vec![0u8; 24];
                x[0] = 0x08;
                x[1] = 0x02;
                x[4..10].copy_from_slice(&MAC);
                x[10..16].copy_from_slice(&BSSID);
                x[16..22].copy_from_slice(&BSSID);
                x.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                x.extend_from_slice(&ap.m1());
                reply = Some(x);
            }
            0x08 => {
                let prot = f[1] & 0x40 != 0;
                if !prot && f[24..32] == [0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E] {
                    let body = &f[32..];
                    let mut x = std::vec![0u8; 24];
                    x[0] = 0x08;
                    x[1] = 0x02;
                    x[4..10].copy_from_slice(&MAC);
                    x[10..16].copy_from_slice(&BSSID);
                    x[16..22].copy_from_slice(&BSSID);
                    x.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
                    if ap.ptk.is_none() {
                        assert!(ap.on_m2(body), "메시지 2 검사");
                        x.extend_from_slice(&ap.m3());
                        reply = Some(x);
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
            b.inject_frame(&fr, 6, 40);
        }
    }
}

/// 스캔 → 인증·결합 → 4-way → CCMP 위·아래 → deauth → 정리
#[test]
fn ac3165_link_connects_end_to_end() {
    let f = synth(true);
    let mut d = new_drv(&f);
    d.bus().scan_beacon = Some((beacon(b"HomeAP", 6), 6, 40));
    let mut l = WifiLink::new(d, 0xABCD);
    l.dev.begin();
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    assert!(l.connect(b"HomeAP", b"correct horse"));
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.state() != LinkState::Connected {
        t += 1;
        l.dev.bus().adv(1);
        l.step(t);
        air(l.dev.bus(), &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), l.dev.bus().log);
    }
    assert_eq!(l.state(), LinkState::Connected, "t={t} {:?}", l.dev.bus().log.iter().rev().take(8).collect::<Vec<_>>());
    assert!(m4);
    // 리눅스 옛 mvm 순서: PHY → BINDING → MAC 전원 → MAC(BSSID) → STA → 큐 5 → STA(큐) → 시간 사건 → [인증·결합] → STA(aid) → MAC(결합) → MAC 전원 → 시간 몫 → 시간 사건 지움
    let b = l.dev.bus();
    let after: Vec<u16> = b.cmds.iter().map(|x| x.0).skip_while(|x| *x != k::C_PHY_CONTEXT).collect();
    assert_eq!(
        after,
        std::vec![
            k::C_PHY_CONTEXT,
            k::C_BINDING,
            k::C_MAC_PM_POWER,
            k::C_MAC_CONTEXT,
            k::C_ADD_STA,
            k::C_SCD_QUEUE_CFG,
            k::C_ADD_STA,
            k::C_TIME_EVENT,
            k::C_ADD_STA,
            k::C_MAC_CONTEXT,
            k::C_MAC_PM_POWER,
            k::C_TIME_QUOTA,
            k::C_TIME_EVENT
        ]
    );
    let sta: Vec<&Sent> = b.cmds.iter().filter(|x| x.0 == k::C_ADD_STA).collect();
    assert_eq!((sta[1].1[0], sta[1].1[17], le32(&sta[1].1, 40)), (0, 0, 0));
    assert_eq!((sta[2].1[0], sta[2].1[17], le32(&sta[2].1, 40)), (1, k::STA_MODIFY_QUEUES, 1 << 5));
    assert_eq!(le16(&sta[3].1, 36), 1, "aid");
    let q = b.cmds.iter().rev().find(|x| x.0 == k::C_SCD_QUEUE_CFG).unwrap();
    assert_eq!(&q.1[..8], &[0, 0, 8, 5, 1, 0, 3, 64]);
    let macs: Vec<&Sent> = b.cmds.iter().filter(|x| x.0 == k::C_MAC_CONTEXT).collect();
    let m = &macs.last().unwrap().1;
    assert_eq!((le32(&m.clone(), 100), le32(m, 116), le32(m, 124), le32(m, 136)), (1, 100, 300, 1));
    // DTIM: 비콘 TSF + 셈(1) × 주기 → 시각
    assert_eq!(u64::from(le32(m, 108)) | u64::from(le32(m, 112)) << 32, 0x1234_5678 + 100 * 1024);
    let te: Vec<&Sent> = b.cmds.iter().filter(|x| x.0 == k::C_TIME_EVENT).collect();
    assert_eq!((le32(&te[1].1, 4), le32(&te[1].1, 8)), (k::ACT_REMOVE, 7));
    // 관리 프레임: 큐 5, CCK 1M, TID 8, 재시도 3, 바이트 수 칸
    let (q0, hdr, fr, bce) = b.tx_frames[0].clone();
    assert_eq!((q0, fr[0]), (5, 0xB0));
    assert_eq!((le16(&hdr, 4) as usize, le32(&hdr, 8), le32(&hdr, 16), hdr[20], hdr[54], hdr[55]), (fr.len(), 0x2008, k::RATE_CCK1, 0, 3, 8));
    assert_eq!(bce, k::bc_entry(fr.len(), 0));
    assert_eq!(le32(&hdr, 48), DMA_BASE + D_TX_BUF as u32 + 12, "scratch");
    // 위로 (CCMP, OFDM 6M)
    let mut eth = std::vec![0u8; 14];
    eth[..6].copy_from_slice(&[0xFF; 6]);
    eth[6..12].copy_from_slice(&MAC);
    eth[12..14].copy_from_slice(&[0x08, 0x06]);
    eth.extend_from_slice(&[7u8; 28]);
    assert!(l.tx(&eth));
    air(l.dev.bus(), &mut ap, &mut seen, &mut m4, &mut uplink);
    assert_eq!(uplink.len(), 1);
    assert_eq!(&uplink[0][..8], &[0xAA, 0xAA, 3, 0, 0, 0, 8, 6]);
    assert_eq!(&uplink[0][8..], &[7u8; 28][..]);
    let (_, hl, _, _) = l.dev.bus().tx_frames.last().unwrap().clone();
    assert_eq!((le32(&hl, 16), hl[53], hl[54]), (k::RATE_OFDM6, 60, 15));
    // 아래로 (CCMP)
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
    l.dev.bus().inject_frame(&h, 6, 40);
    run_ms(&mut l.dev, 2);
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    assert_eq!(n, 14 + 8);
    assert_eq!(&buf[6..12], &[0x66; 6]);
    assert!(l.dev.tx_done > 0);
    // 끊김
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    l.dev.bus().inject_frame(&dh, 6, 40);
    t += 1;
    l.dev.bus().adv(1);
    l.step(t);
    assert_eq!(l.state(), LinkState::Failed(crate::dev::FAIL_LINK));
    // 정리: MAC(결합 끔) → 시간 몫 끔 → 비우기 → 큐 끔 → STA 지움 → BINDING → PHY → MAC(BSSID 비움)
    l.dev.disassoc();
    let before = l.dev.bus().cmds.len();
    run_ms(&mut l.dev, 30);
    let tear: Vec<u16> = l.dev.bus().cmds[before..].iter().map(|x| x.0).collect();
    assert_eq!(tear, std::vec![k::C_MAC_CONTEXT, k::C_TIME_QUOTA, k::C_TXPATH_FLUSH, k::C_SCD_QUEUE_CFG, k::C_REMOVE_STA, k::C_BINDING, k::C_PHY_CONTEXT, k::C_MAC_CONTEXT]);
    let last = l.dev.bus().cmds.last().unwrap().1.clone();
    assert_eq!(&last[24..30], &[0; 6]);
    assert_eq!(l.dev.assoc_state(), AssocState::Idle);
    // 다시 접속할 수 있다
    assert!(l.dev.scan_start());
}

#[test]
fn rx_ring_wraps_and_restocks() {
    let f = synth(true);
    let mut d = ready(&f);
    let start = d.bus().closed;
    for i in 0..600u32 {
        let mut b = beacon(b"Wrap", 1);
        b[10] = i as u8;
        d.bus().inject_frame(&b, 1, 50);
        if i % 20 == 0 {
            run_ms(&mut d, 1);
        }
    }
    run_ms(&mut d, 200);
    assert!(d.bus().pending.is_empty(), "다 받았다");
    assert_eq!(d.bus().closed.wrapping_sub(start) & 0xFFF, 1200);
    assert!(d.rx_frames >= 600);
}

#[test]
fn real_7265d_brings_up_on_fake_chip_if_present() {
    let Some(r) = real_file("iwlwifi-7265D-29.ucode") else { return };
    let mut d = new_drv(&r);
    assert_eq!(d.start(), DevState::Ready, "{:?}", d.bus().log);
    let l = d.bus().loads.clone();
    // INIT: 96K · 192K(두 덩이) · 27856 (0x40000 대) / RT 같은 모양
    let rt: Vec<(u32, u32, bool)> = l[4..].iter().map(|x| (x.0, x.1, x.3)).collect();
    assert_eq!(rt, std::vec![(0x80_0000, 98304, false), (0, 0x20000, false), (0x20000, 0x10000, false), (0x40000, 69268, true)]);
    assert!(has_log(&mut d, "IWL7.fw res=ok name=DRV\\IWLWIFI\\iwlwifi-7265D-29.ucode ver=29"));
    // 진짜 파일의 명령 판 표가 우리 모양과 다르면 로그가 남는다 — 없어야 한다
    let diffs: Vec<String> = d.bus().log.iter().filter(|l| l.starts_with("IWL7.ver differs")).cloned().collect();
    assert!(diffs.is_empty(), "{diffs:?}");
}

// ---------------------------------------------------------------- 블록 = 붙박이 (버스 기록 대조, 드라이버 함수 표 시험)
#[path = "iwl7_cmp_tests.rs"]
mod cmp;

// made in Kim.T.W. 수정일 : 2026-12-19
//! 인텔 iwl 드라이버 시험: 가짜 칩(CSR·PRPH 창·문맥 정보·수신 링·명령 큐·송신 큐 흉내)으로 켜기 순서·명령 바이트를 리눅스 iwlwifi 와 대조하고,
//! 펌웨어 스캔·인증·결합·4-way·CCMP 데이터까지 흉내 공유기와 주고받는다.
//! 가짜 칩은 이 드라이버가 이해한 대로만 답하므로 **실제 칩과의 일치는 보장하지 못한다**.
//! (블록 판: 4cb55aba 시험 그대로 + 공유기 흉내를 `air_bus` 로 떼어 냄 + 맨 뒤 블록 시험)

use super::*;
use crate::dev::{LinkState, LogSink, WifiLink};
use crate::tests::{FakeAp, setup};
use net::Nic;
use std::collections::{HashMap, VecDeque};
use std::string::String;
use std::vec::Vec;

const DMA_BASE: u32 = 0x1000_0000;
const MAC: [u8; 6] = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
const BSSID: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
const HW_REV_CC: u32 = 0x340;
const HW_REV_QUZ: u32 = 0x354;
const HW_REV_QU_B0: u32 = 0x331;
const RF_HR: u32 = 0x10A << 12;
/// AX210 집안: so = 0x37 << 4, ma b0 = 0x44 << 4 | 1, ty = 0x42 << 4 · Gf 라디오
const HW_REV_SO: u32 = 0x370;
const HW_REV_MA_B0: u32 = 0x441;
const HW_REV_MA_A0: u32 = 0x440;
const HW_REV_TY: u32 = 0x420;
const RF_GF: u32 = 0x10D << 12;
/// 가짜 칩의 SKU (실제 so·ma PNVM 첫 묶음과 같은 값)
const SKU: [u32; 3] = [0x610d1, 0, 0];

/// 보낸 명령 (번호, 머리 판, 내용)
type Sent = (u16, u8, Vec<u8>);

struct FakeBus {
    regs: HashMap<u32, u32>,
    prph: HashMap<u32, u32>,
    prph_writes: Vec<(u32, u32)>,
    prph_raddr: u32,
    dma: Vec<u8>,
    us: u64,
    log: Vec<String>,
    hw_rev: u32,
    rf_id: u32,
    strap: (u32, u32),
    int: u32,
    booted: bool,
    alive_sent: bool,
    alive_status: u16,
    widx: u32,
    fr_r: u32,
    ur: u32,
    pending: VecDeque<Vec<u8>>,
    cmds: Vec<Sent>,
    cmd_rp: u16,
    /// 하드웨어 큐 → (TFD 자리, 바이트 수 표 자리, 크기, 읽기 자리)
    txqs: HashMap<u16, (usize, usize, u32, u16)>,
    next_q: u16,
    /// 보낸 프레임 (큐, 장치 머리 24, 프레임, 바이트 수 칸)
    tx_frames: Vec<(u16, Vec<u8>, Vec<u8>, u16)>,
    scan_beacon: Option<(Vec<u8>, u8, u8)>,
    send_init_complete: bool,
    fw_err_on_scan: bool,
    /// AX210 집안 흉내 (문맥 정보 v2·16/32 바이트 수신 칸·TX_CMD v10·RX 설명 v3)
    g3: bool,
    /// IML 이 끝나는 시각 (µs), PNVM 문 두드림 · 그때 PRPH scratch 의 PNVM (주소, 크기)
    iml_done_us: u64,
    pnvm_rang: Option<(u64, u32)>,
    pnvm_answer: bool,
    sku: [u32; 3],
    /// 빈 OTP 흉내: CRF 레지스터 값
    crf: u32,
}

fn le16(p: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([p[o], p[o + 1]])
}
fn le32(p: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}
fn le64(p: &[u8], o: usize) -> u64 {
    u64::from(le32(p, o)) | u64::from(le32(p, o + 4)) << 32
}

impl FakeBus {
    fn new(hw_rev: u32, rf_id: u32) -> Self {
        // MAC 02:11:22:33:44:55 를 STRAP 레지스터 모양으로 (`iwl_flip_hw_address` 의 거꾸로)
        let s0 = u32::from_le_bytes([MAC[3], MAC[2], MAC[1], MAC[0]]);
        let s1 = u32::from_le_bytes([MAC[5], MAC[4], 0, 0]);
        Self {
            regs: HashMap::new(),
            prph: HashMap::new(),
            prph_writes: Vec::new(),
            prph_raddr: 0,
            dma: std::vec![0; DMA_NEED],
            us: 0,
            log: Vec::new(),
            hw_rev,
            rf_id,
            strap: (s0, s1),
            int: 0,
            booted: false,
            alive_sent: false,
            alive_status: c::ALIVE_OK,
            widx: 0,
            fr_r: 0,
            ur: 0,
            pending: VecDeque::new(),
            cmds: Vec::new(),
            cmd_rp: 0,
            txqs: HashMap::new(),
            next_q: 5,
            tx_frames: Vec::new(),
            scan_beacon: None,
            send_init_complete: true,
            fw_err_on_scan: false,
            g3: c::is_gen3(hw_rev),
            iml_done_us: u64::MAX,
            pnvm_rang: None,
            pnvm_answer: true,
            sku: SKU,
            crf: 0,
        }
    }

    /// PRPH 주소 열쇠 (22000: 20 비트, AX210: 24 비트)
    fn pk(&self, a: u32) -> u32 {
        if self.g3 { a & 0xFF_FFFF } else { a & 0xF_FFFF }
    }

    /// 드라이버가 쓰는 PRPH 열쇠 (UMAC 레지스터는 AX210 에서 +0x300000)
    fn umac_key(&self, r: u32) -> u32 {
        self.pk(if self.g3 { r + c::UMAC_PRPH_AX210 } else { r })
    }

    fn dev_hdr(&self) -> usize {
        if self.g3 { c::TX_DEV_HDR_GEN3 } else { c::TX_DEV_HDR }
    }

    fn adv(&mut self, ms: u32) {
        self.us += u64::from(ms) * 1000;
    }

    fn off(a: u64) -> usize {
        (a - u64::from(DMA_BASE)) as usize
    }

    /// 수신 패킷 하나를 줄에 넣는다 (명령 번호, 묶음, 순번, 내용)
    fn push_pkt(&mut self, cmd: u8, grp: u8, seq: u16, pl: &[u8]) {
        let mut p = Vec::new();
        p.extend_from_slice(&((4 + pl.len()) as u32).to_le_bytes());
        p.extend_from_slice(&[cmd, grp]);
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(pl);
        self.pending.push_back(p);
        self.deliver();
    }

    fn inject_frame(&mut self, f: &[u8], chan: u8, energy: u8) {
        let (n, eo) = if self.g3 { (c::RX_DESC_V3, 40) } else { (c::RX_DESC_V1, 32) };
        let mut d = std::vec![0u8; n];
        d[0..2].copy_from_slice(&(f.len() as u16).to_le_bytes());
        d[3] = 12; // 머리 24 바이트 (워드 12)
        d[12..16].copy_from_slice(&(c::RX_STATUS_CRC_OK | c::RX_STATUS_OVERRUN_OK).to_le_bytes());
        d[eo] = energy;
        d[eo + 1] = energy + 3;
        d[eo + 2] = chan;
        d.extend_from_slice(f);
        self.push_pkt(c::RX_MPDU, 0, 0x8000, &d);
    }

    /// 빈 버퍼가 있으면 패킷을 수신 버퍼에 넣는다 (gen2 MQ: 빈 칸 = 64 비트 주소|vid, 쓰인 칸 = vid, rb_stts = 닫은 수)
    fn deliver(&mut self) {
        if !self.alive_sent {
            return;
        }
        while !(self.widx + RXN - self.fr_r).is_multiple_of(RXN) {
            let Some(p) = self.pending.pop_front() else { break };
            let (vid, o) = if self.g3 {
                // 전달 칸: rbid u16 @0, 주소 u64 @8
                let b = D_FREE_BD + self.fr_r as usize * 16;
                (u32::from(le16(&self.dma, b)), Self::off(le64(&self.dma, b + 8)))
            } else {
                let bd = le64(&self.dma, D_FREE_BD + self.fr_r as usize * 8);
                ((bd & 0xFFF) as u32, Self::off(bd & !0xFFF))
            };
            self.dma[o..o + p.len()].copy_from_slice(&p);
            let e = o + p.len().div_ceil(64) * 64;
            if !self.g3 {
                self.dma[e..e + 4].copy_from_slice(&c::FRAME_INVALID.to_le_bytes());
            } else {
                // AX210 은 버퍼당 하나 — 뒤에 쓰레기를 두어 드라이버가 더 읽지 않는지 본다
                self.dma[e..e + 8].copy_from_slice(&[0x10, 0, 0, 0, 0xAB, 0, 0, 0]);
            }
            if self.g3 {
                let u = D_USED_BD + (self.ur % RXN) as usize * c::RX_CD_SIZE;
                self.dma[u..u + 32].fill(0);
                self.dma[u + 4..u + 6].copy_from_slice(&(vid as u16).to_le_bytes());
            } else {
                let u = D_USED_BD + (self.ur % RXN) as usize * 4;
                self.dma[u..u + 4].copy_from_slice(&vid.to_le_bytes());
            }
            self.ur += 1;
            self.fr_r = (self.fr_r + 1) % RXN;
            let cl = ((self.ur % RXN) as u16).to_le_bytes();
            self.dma[D_RB_STTS..D_RB_STTS + 2].copy_from_slice(&cl);
        }
    }

    fn ctxt(&self) -> usize {
        let r = if self.g3 { c::CSR_CTXT_INFO_ADDR } else { c::CSR_CTXT_INFO_BA };
        let lo = self.regs.get(&r).copied().unwrap_or(0);
        let hi = self.regs.get(&(r + 4)).copied().unwrap_or(0);
        Self::off(u64::from(lo) | u64::from(hi) << 32)
    }

    fn gather(&self, tfd: usize) -> Vec<u8> {
        let n = le16(&self.dma, tfd) as usize & 0x1f;
        let mut v = Vec::new();
        for i in 0..n {
            let l = le16(&self.dma, tfd + 2 + 10 * i) as usize;
            let a = Self::off(le64(&self.dma, tfd + 4 + 10 * i));
            v.extend_from_slice(&self.dma[a..a + l]);
        }
        v
    }

    fn alive_pkt(&mut self) {
        let mut a = std::vec![0u8; 144];
        a[0..2].copy_from_slice(&self.alive_status.to_le_bytes());
        a[20..24].copy_from_slice(&0x0080_0000u32.to_le_bytes());
        a[100..104].copy_from_slice(&77u32.to_le_bytes());
        a[108..112].copy_from_slice(&0xC040_0000u32.to_le_bytes());
        if self.g3 {
            for (i, v) in self.sku.iter().enumerate() {
                a[116 + 4 * i..120 + 4 * i].copy_from_slice(&v.to_le_bytes());
            }
        }
        self.alive_sent = true;
        self.push_pkt(c::ALIVE, 0, 0x8000, &a);
    }

    fn cmd_kick(&mut self, wp: u16) {
        let (base, n, wrap) = if self.g3 { (Self::off(le64(&self.dma, self.ctxt() + 52)), 128u16, 0xFFFFu16) } else { (Self::off(le64(&self.dma, self.ctxt() + 48)), 32, 0xFF) };
        while self.cmd_rp != wp {
            let idx = (self.cmd_rp & (n - 1)) as usize;
            let b = self.gather(base + idx * c::TFD_SIZE);
            let id = u16::from(b[1]) << 8 | u16::from(b[0]);
            let seq = le16(&b, 2);
            let len = le16(&b, 4) as usize;
            let ver = b[7];
            let pl = b[8..8 + len].to_vec();
            self.cmds.push((id, ver, pl.clone()));
            self.cmd_rp = self.cmd_rp.wrapping_add(1) & wrap;
            let mut rsp = std::vec![0u8; 4];
            match id {
                c::C_NVM_GET_INFO => {
                    rsp = std::vec![0u8; 240];
                    rsp[4..6].copy_from_slice(&0x0A1Fu16.to_le_bytes());
                    rsp[7] = 1;
                    rsp[8] = 0x0F;
                    rsp[12] = 3;
                    rsp[16] = 3;
                    rsp[20] = 1;
                }
                c::C_SCD_QUEUE_CONFIG if le32(&pl, 0) == 0 => {
                    let q = self.next_q;
                    self.next_q += 5;
                    self.txqs.insert(q, (Self::off(le64(&pl, 28)), Self::off(le64(&pl, 20)), 1 << (le32(&pl, 16) + 3), 0));
                    rsp = std::vec![0u8; 8];
                    rsp[0..2].copy_from_slice(&q.to_le_bytes());
                }
                _ => {}
            }
            self.push_pkt(b[0], b[1], seq, &rsp);
            match id {
                c::C_NVM_ACCESS_COMPLETE if self.send_init_complete => self.push_pkt(c::INIT_COMPLETE, 0, 0x8000, &[0; 4]),
                c::C_SCAN_REQ_UMAC => {
                    if self.fw_err_on_scan {
                        self.int |= c::INT_SW_ERR;
                    }
                    if let Some((f, ch, e)) = self.scan_beacon.clone() {
                        self.inject_frame(&f, ch, e);
                    }
                    let mut d = std::vec![0u8; 16];
                    d[6] = 1;
                    self.push_pkt(c::SCAN_COMPLETE_UMAC, 0, 0x8000, &d);
                }
                c::C_SESSION_PROTECTION => {
                    let mut d = std::vec![0u8; 16];
                    d[4] = 1;
                    d[8] = 1;
                    self.push_pkt(0xfb, c::MAC_CONF, 0x8000, &d);
                }
                _ => {}
            }
        }
    }

    fn data_kick(&mut self, qid: u16, wp: u16) {
        let Some(&(tfd, bc, n, mut rp)) = self.txqs.get(&qid) else { panic!("모르는 큐 {qid}") };
        let dh = self.dev_hdr();
        let wrap = if self.g3 { 0xFFFF } else { 0xFF };
        while rp != wp {
            let idx = (u32::from(rp) & (n - 1)) as usize;
            let b = self.gather(tfd + idx * c::TFD_SIZE);
            let bce = le16(&self.dma, bc + idx * 2);
            self.tx_frames.push((qid, b[..dh].to_vec(), b[dh..].to_vec(), bce));
            rp = rp.wrapping_add(1) & wrap;
            let mut r = std::vec![0u8; 52];
            r[0] = 1;
            r[36..38].copy_from_slice(&qid.to_le_bytes());
            r[40..42].copy_from_slice(&1u16.to_le_bytes());
            r[44..48].copy_from_slice(&u32::from(rp).to_le_bytes());
            self.push_pkt(c::TX_CMD, 0, (qid & 0x1f) << 8 | idx as u16, &r);
        }
        self.txqs.insert(qid, (tfd, bc, n, rp));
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
            c::CSR_HW_RF_ID => self.rf_id,
            c::CSR_INT => self.int,
            c::CSR_GP_CNTRL => {
                let mut g = v | c::GP_HW_RF_KILL_SW;
                if v & c::GP_INIT_DONE != 0 {
                    g |= c::GP_MAC_CLOCK_READY;
                }
                g
            }
            c::CSR_RESET => v | c::RESET_MASTER_DISABLED,
            0x388 => self.strap.0,
            0x38c => self.strap.1,
            c::HBUS_TARG_PRPH_RDAT => self.prph.get(&self.prph_raddr).copied().unwrap_or(0),
            c::HBUS_TARG_MEM_RDAT => 0xDEAD_0000,
            c::CSR_MSIX_HW_INT_CAUSES_AD if self.us >= self.iml_done_us => v | c::MSIX_HW_INT_CAUSES_REG_IML,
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
            c::CSR_MSIX_HW_INT_CAUSES_AD => {
                // 1 을 써서 지우는 레지스터
                let o = self.regs.get(&off).copied().unwrap_or(0);
                self.regs.insert(off, o & !v);
                return;
            }
            c::HBUS_TARG_PRPH_RADDR => {
                assert_eq!(v >> 24, 3);
                self.prph_raddr = self.pk(v);
                if self.g3 && self.prph_raddr == c::SD_REG_VER_GEN2 {
                    self.prph.insert(c::SD_REG_VER_GEN2, self.crf);
                }
            }
            c::HBUS_TARG_PRPH_WDAT => {
                let a = self.regs.get(&c::HBUS_TARG_PRPH_WADDR).copied().unwrap_or(0);
                assert_eq!(a >> 24, 3);
                let r = self.pk(a);
                self.prph.insert(r, v);
                self.prph_writes.push((r, v));
                if r == self.umac_key(c::UREG_CPU_INIT_RUN) && v == 1 {
                    self.booted = true;
                    self.int |= c::INT_ALIVE;
                    if self.g3 {
                        // ROM 이 IML 을 돌리는 데 25 ms 쯤 걸린다고 본다
                        self.iml_done_us = self.us + 25_000;
                    }
                }
                if self.g3 && r == self.umac_key(c::UREG_DOORBELL_TO_ISR6) && v == c::DOORBELL_PNVM {
                    let sc = Self::off(le64(&self.dma, self.ctxt() + 88));
                    let pb = le64(&self.dma, sc + c::PRPH_SCRATCH_PNVM);
                    let ps = le32(&self.dma, sc + c::PRPH_SCRATCH_PNVM + 8);
                    self.pnvm_rang = Some((pb, ps));
                    if self.pnvm_answer {
                        self.push_pkt(0xFE, c::NVM, 0x8000, &0u32.to_le_bytes());
                    }
                }
            }
            c::RFH_Q0_FRBDCB_WIDX_TRG => {
                assert_eq!(v & 7, 0);
                self.widx = v % RXN;
                if self.booted && !self.alive_sent {
                    self.alive_pkt();
                }
                self.deliver();
            }
            c::HBUS_TARG_WRPTR => {
                let q = (v >> 16) as u16;
                let wp = (v & 0xFFFF) as u16;
                if q == 0 {
                    self.cmd_kick(wp);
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

fn sec(out: &mut Vec<u8>, addr: u32, len: usize, fill: u8) {
    let mut d = addr.to_le_bytes().to_vec();
    d.extend(std::iter::repeat_n(fill, len));
    tlv(out, fw::TLV_SEC_RT, &d);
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

/// 합성 펌웨어: LMAC 3 조각 · UMAC 2 조각 · 페이징 2 조각 (크기 다양)
fn synth_fw() -> Vec<u8> {
    synth(false)
}

/// AX210 집안 합성 펌웨어: 판 89, IML(TLV 52) 1000 바이트, 조각 PNVM 능력(32), 명령 판 (SCAN 17 · TX_CMD 10 · RX_MPDU 알림 5)
fn synth_fw_g3() -> Vec<u8> {
    synth(true)
}

const IML_FILL: u8 = 0x77;

fn synth(g3: bool) -> Vec<u8> {
    let mut f = std::vec![0u8; 88];
    f[4..8].copy_from_slice(&fw::MAGIC.to_le_bytes());
    f[8..12].copy_from_slice(b"test");
    f[72..76].copy_from_slice(&(if g3 { 89u32 } else { 77 }).to_le_bytes());
    tlv(&mut f, fw::TLV_PHY_SKU, &0x0033_0018u32.to_le_bytes());
    let caps: &[u32] = if g3 { &[1, 2, 32, 37, 48, 67, 73, 110] } else { &[1, 2, 37, 48, 67, 73, 110] };
    for i in 0..4 {
        tlv(&mut f, fw::TLV_ENABLED_CAPABILITIES, &bits(i, caps));
    }
    tlv(&mut f, fw::TLV_API_CHANGES_SET, &bits(1, &[56]));
    let mut cv = Vec::new();
    let vers: &[[u8; 4]] = if g3 {
        &[[0x0d, 1, 17, 0], [0x01, 0, 99, 6], [0x08, 1, 4, 0], [0x08, 5, 2, 0], [0x1c, 1, 10, 7], [0xc1, 0, 99, 5]]
    } else {
        &[[0x0d, 1, 15, 0], [0x01, 0, 99, 6], [0x08, 1, 4, 0], [0x08, 5, 2, 0], [0x1c, 1, 9, 7]]
    };
    for e in vers {
        cv.extend_from_slice(e);
    }
    tlv(&mut f, fw::TLV_CMD_VERSIONS, &cv);
    if g3 {
        tlv(&mut f, fw::TLV_IML, &[IML_FILL; 1000]);
    }
    sec(&mut f, 0x0043_3000, 100, 0x11);
    sec(&mut f, 0x0080_0000, 5000, 0x12);
    sec(&mut f, 0x0080_8000, 4097, 0x13);
    sec(&mut f, fw::SEP_CPU, 0, 0);
    sec(&mut f, 0x8043_3000, 100, 0x21);
    sec(&mut f, 0x8040_2000, 30, 0x22);
    tlv(&mut f, fw::TLV_PAGING, &0x2000u32.to_le_bytes());
    sec(&mut f, fw::SEP_PAGING, 0, 0);
    sec(&mut f, 0, 100, 0x31);
    sec(&mut f, 0x0100_0000, 4096, 0x32);
    tlv(&mut f, 99, &[1, 2, 3]);
    f
}

fn new_drv<'a>(fwb: Files<'a>, chip: &'static Chip, hw_rev: u32, rf: u32) -> Iwl<'a, FakeBus> {
    Iwl::new(FakeBus::new(hw_rev, rf), fwb, chip)
}

fn run_ms(d: &mut Iwl<'_, FakeBus>, ms: u32) {
    for _ in 0..ms {
        d.bus().adv(1);
        d.poll(0);
    }
}

fn beacon(ssid: &[u8], chan: u8) -> Vec<u8> {
    let mut f = std::vec![0u8; 36];
    f[0] = 0x80;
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

fn real_file(name: &str) -> Option<Vec<u8>> {
    let p = std::format!("{}/../../../무선랜에 관한 모든것/펌웨어/IWLWIFI/{}", env!("CARGO_MANIFEST_DIR"), name);
    std::fs::read(p).ok()
}

// ---------------------------------------------------------------- 순수 부품
#[test]
fn tlv_parse_synthetic_groups_sections_and_bits() {
    let f = synth_fw();
    let im = fw::parse(&f).unwrap();
    assert_eq!((im.n_lmac, im.n_umac, im.n_paging), (3, 2, 2));
    assert_eq!(im.lmac[1].addr, 0x0080_0000);
    assert_eq!(im.lmac[1].len, 5000);
    assert_eq!(f[im.lmac[1].off as usize], 0x12);
    assert_eq!(im.umac[1].addr, 0x8040_2000);
    assert_eq!(im.paging[1].len, 4096);
    assert_eq!(im.paging_size, 0x2000);
    assert_eq!((im.tx_ant(), im.rx_ant()), (3, 3));
    assert!(im.has_capa(fw::CAPA_MLD_API) && im.has_capa(fw::CAPA_SOC_LATENCY) && !im.has_capa(12));
    assert!(im.has_api(fw::API_REDUCED_SCAN_CONFIG));
    assert_eq!(im.cmd_ver(&f, c::LONG, 0x0d, 0), 15);
    assert_eq!(im.cmd_ver(&f, c::LEGACY, 0x08, 0), 4); // 묶음 0 은 LONG 으로 찾는다
    assert_eq!(im.cmd_ver(&f, c::DATA_PATH, 0x08, 0), 2);
    assert_eq!(im.notif_ver(&f, c::LEGACY, c::ALIVE, 0), 6);
    assert_eq!(im.cmd_ver(&f, c::MAC_CONF, 0x09, 1), 1); // 없으면 기본값
    assert_eq!(im.dma_bytes(), 0x1000 + 0x2000 + 0x2000 + 0x1000 + 0x1000 + 0x1000 + 0x1000);
    // 망가진 파일
    assert_eq!(fw::parse(&f[..40]).err(), Some(fw::FwErr::Short));
    let mut bad = f.clone();
    bad[4] = 0;
    assert_eq!(fw::parse(&bad).err(), Some(fw::FwErr::Magic));
    let mut cut = f.clone();
    cut[88 + 4] = 0xFF; // 첫 TLV 길이를 터무니없이
    assert_eq!(fw::parse(&cut).err(), Some(fw::FwErr::Tlv));
}

#[test]
fn real_ucode_files_parse_if_present() {
    for (name, paging) in [("iwlwifi-cc-a0-77.ucode", 19), ("iwlwifi-QuZ-a0-hr-b0-77.ucode", 20)] {
        let Some(f) = real_file(name) else { continue };
        let im = fw::parse(&f).unwrap();
        assert_eq!(im.ver, 77, "{name}");
        assert_eq!((im.n_lmac, im.n_umac, im.n_paging), (14, 15, paging), "{name}");
        assert_eq!(im.phy_sku, 0x0033_0018);
        assert!(im.has_capa(fw::CAPA_MLD_API) && im.has_capa(fw::CAPA_ULTRA_HB_CHANNELS) && im.has_capa(fw::CAPA_LAR_SUPPORT));
        assert!(!im.has_capa(12), "DQA 없음");
        assert!(im.has_api(fw::API_REDUCED_SCAN_CONFIG));
        assert_eq!(im.cmd_ver(&f, c::LONG, 0x08, 0), 4, "PHY_CONTEXT");
        assert_eq!(im.cmd_ver(&f, c::LONG, 0x0d, 0), 15, "SCAN_REQ_UMAC");
        assert_eq!(im.cmd_ver(&f, c::LONG, 0x1c, 0), 9, "TX_CMD");
        assert_eq!(im.cmd_ver(&f, c::DATA_PATH, 0x08, 0), 2, "RLC_CONFIG");
        assert_eq!(im.cmd_ver(&f, c::DATA_PATH, 0x17, 0), 3, "SCD_QUEUE_CONFIG");
        assert_eq!(im.cmd_ver(&f, c::MAC_CONF, 0x08, 0), 1, "MAC_CONFIG");
        assert_eq!(im.cmd_ver(&f, c::MAC_CONF, 0x05, 0), 1, "SESSION_PROTECTION");
        assert_eq!(im.notif_ver(&f, c::LEGACY, c::ALIVE, 0), 6);
        assert_eq!(im.notif_ver(&f, c::LEGACY, c::RX_MPDU, 0), 4);
        assert!(D_FW + im.dma_bytes() < DMA_NEED, "{name}: 4 MiB 안");
        // 실제 파일로 켜기까지 (가짜 칩)
        let chip = if name.starts_with("iwlwifi-cc") { &CHIPS[0] } else { &CHIPS[3] };
        let hw = if name.starts_with("iwlwifi-cc") { HW_REV_CC } else { HW_REV_QUZ };
        let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, chip, hw, RF_HR);
        assert_eq!(d.start(), DevState::Ready, "{name}");
        let total = 14 + 15 + paging;
        assert!(d.bus().log.iter().any(|l| l.starts_with(&std::format!("IWL.fwcopy res=ok secs={total} "))));
    }
}

#[test]
fn context_info_bytes_match_linux_layout() {
    let mut b = [0u8; c::CTXT_INFO_SIZE];
    let l = [0x1000u64, 0x2000];
    let u = [0x3000u64];
    let p = [0x4000u64, 0x5000, 0x6000];
    c::ctxt_info(&mut b, &c::CtxtInfo { hw_rev: 0x0000_0340, n_rbds: 128, free_bd: 0xA0, used_bd: 0xB0, rb_stts: 0xC0, cmdq: 0xD0, cmdq_size: 32, lmac: &l, umac: &u, paging: &p });
    assert_eq!(le16(&b, 0), 0x340);
    assert_eq!(le16(&b, 4), 448); // 크기 / 4
    // TFD_FORMAT_LONG | cb_size 7 << 4 | 4K << 9
    assert_eq!(le32(&b, 8), 0x100 | (7 << 4) | (4 << 9));
    assert_eq!((le64(&b, 24), le64(&b, 32), le64(&b, 40), le64(&b, 48)), (0xA0, 0xB0, 0xC0, 0xD0));
    assert_eq!(b[56], 2); // TFD_QUEUE_CB_SIZE(32)
    assert_eq!(le64(&b, 192), 0x3000); // umac_img[0]
    assert_eq!(le64(&b, 704 + 8), 0x2000); // lmac_img[1]
    assert_eq!(le64(&b, 1216 + 16), 0x6000); // virtual_img[2]
    assert!(b[1216 + 24..].iter().all(|x| *x == 0));
}

#[test]
fn tfd_header_and_byte_count() {
    let mut t = [0u8; c::TFD_SIZE];
    c::tfd(&mut t, &[(0x1122_3344_5566, 20), (0x7788, 300)]);
    assert_eq!(le16(&t, 0), 2);
    assert_eq!((le16(&t, 2), le64(&t, 4)), (20, 0x1122_3344_5566));
    assert_eq!((le16(&t, 12), le64(&t, 14)), (300, 0x7788));
    let mut h = [0u8; 8];
    c::cmd_hdr(&mut h, c::C_RLC_CONFIG, 0x0007, 32, 2);
    assert_eq!(h, [0x08, 0x05, 7, 0, 32, 0, 0, 2]);
    // 3 TB = 32 바이트 → 덩이 1 개(0), 길이 101 → 26 워드
    assert_eq!(c::bc_entry(101, 3), 26);
    assert_eq!(c::bc_entry(8, 7), 2 | (1 << 12));
    let mut x = [0u8; 24];
    c::tx_cmd(&mut x, 0x0503, 100, 24, c::TX_FLAGS_CMD_RATE | c::TX_FLAGS_ENCRYPT_DIS, c::RATE_OFDM6);
    assert_eq!((x[0], x[1], le16(&x, 2)), (0x1c, 0, 0x0503));
    assert_eq!(le16(&x, 4), 100);
    assert_eq!(le16(&x, 6), 12 << 8); // MH 12 워드, 채움 없음
    assert_eq!(le32(&x, 8), 3);
    assert_eq!(le32(&x, 20), (1 << 14) | (1 << 8));
    c::tx_cmd(&mut x, 0, 100, 26, 0, 0);
    assert_eq!(le16(&x, 6), (13 << 8) | (1 << 13));
}

#[test]
fn command_payloads_match_linux_structs() {
    let mut b = [0u8; 2048];
    assert_eq!(c::mac_config(&mut b, c::ACT_ADD, &MAC, false, 0), 52);
    assert_eq!((le32(&b, 4), le32(&b, 8)), (1, 5));
    assert_eq!(&b[12..18], &MAC);
    assert_eq!(le32(&b, 20), 0xC);
    assert_eq!(le32(&b, 32), 1);
    c::mac_config(&mut b, c::ACT_MODIFY, &MAC, true, 0x1234);
    assert_eq!((le32(&b, 20), b[36], le16(&b, 40)), (4, 1, 0x1234));
    let n = c::link_config(&mut b, &c::Link { action: c::ACT_MODIFY, phy_id: 0, mac: &MAC, modify: 0x1f, active: true, bi: 100, dtim: 300 });
    assert_eq!(n, 208);
    assert_eq!((le32(&b, 0), le32(&b, 12), le32(&b, 24), le32(&b, 28)), (2, 0, 0x1f, 1));
    assert_eq!((le32(&b, 136), le32(&b, 140)), (100, 300));
    assert_eq!((le16(&b, 60), le16(&b, 62), b[64], b[65]), (15, 1023, 2, 1 << 1)); // AC_BK → gen2 FIFO 1
    assert_eq!(b[60 + 24 + 5], 1 << 4); // AC_VO → FIFO 4
    c::link_config(&mut b, &c::Link { action: c::ACT_ADD, phy_id: c::CTXT_INVALID, mac: &MAC, modify: 0, active: false, bi: 0, dtim: 0 });
    assert_eq!(le32(&b, 12), 0xFFFF_FFFF);
    assert_eq!(le32(&b, 36), 0);
    assert_eq!(c::sta_config(&mut b, 0, &BSSID, 7), 96);
    assert_eq!((&b[8..14], &b[16..22], le32(&b, 28)), (&BSSID[..], &BSSID[..], 7));
    assert_eq!(c::scd_queue_add(&mut b, 1, 15, 16, 0xAAAA, 0xBBBB), 36);
    assert_eq!((le32(&b, 0), le32(&b, 4), b[8], le32(&b, 16), le64(&b, 20), le64(&b, 28)), (0, 1, 15, 1, 0xAAAA, 0xBBBB));
    assert_eq!(c::phy_context(&mut b, c::ACT_ADD, 6), 32);
    assert_eq!((le32(&b, 4), le32(&b, 8), b[12], b[13], le32(&b, 16)), (1, 6, 1, 0, 0));
    assert_eq!(c::rlc_config(&mut b, 0, 3), 32);
    assert_eq!(le32(&b, 4), (3 << 1) | (2 << 10) | (2 << 12));
    assert_eq!(c::session_prot(&mut b, c::ACT_ADD, 900), 24);
    assert_eq!(le32(&b, 12), 878);
    assert_eq!(c::mcc_update(&mut b, *b"ZZ", c::MCC_SOURCE_GET_CURRENT), 28, "리눅스 struct iwl_mcc_update_cmd 크기");
    assert_eq!((le16(&b, 0), b[2]), (0x5A5A, 0x10));
    assert_eq!(c::bt_config(&mut b, true), 8);
    assert_eq!((le32(&b, 0), le32(&b, 4)), (1, 0x15));
    let chans: Vec<u8> = (1..=13).collect();
    assert_eq!(c::scan_req(&mut b, 0, &chans, 15), 1940);
    assert_eq!(le32(&b, 4), 6);
    assert_eq!(le16(&b, 8), 0x802);
    assert_eq!((b[40], b[45]), (110, 13));
    assert_eq!((b[48 + 4], b[48 + 5], b[48 + 6]), (1, 1, 1));
    assert_eq!((b[48 + 12 * 8 + 4], b[48 + 13 * 8 + 4]), (13, 0));
    assert_eq!(b[586], 1);
}

#[test]
fn soc_config_per_latency_class() {
    let mut b = [0u8; 8];
    for (lat, flags, lat_us) in [(Latency::Discrete, 1, 0), (Latency::Low, 0x4, 500), (Latency::Medium, 0xC, 1820), (Latency::Long, 0xA, 12000)] {
        assert_eq!(c::soc_config(&mut b, lat, 15), 8);
        assert_eq!((le32(&b, 0), le32(&b, 4)), (flags, lat_us), "{lat:?}");
    }
    // 스캔 명령 판 1 이면 저지연 크리스탈 비트가 없다
    assert_eq!(c::soc_config_vals(Latency::Long, 1).0, 0x8);
}

#[test]
fn firmware_name_chosen_by_hw_rev_and_rf_id() {
    assert_eq!(c::fw_index(HW_REV_CC, RF_HR), Ok(0));
    assert_eq!(c::fw_index(HW_REV_QUZ, RF_HR), Ok(0));
    assert_eq!(c::fw_index(0x350, 0x10C << 12), Ok(0)); // QuZ 는 모두 a0
    assert_eq!(c::fw_index(HW_REV_QU_B0, RF_HR), Ok(1));
    assert_eq!(c::fw_index(0x332, RF_HR), Ok(2));
    assert_eq!(c::fw_index(0x330, RF_HR), Err("qu_step"));
    assert_eq!(c::fw_index(HW_REV_QUZ, 0x105 << 12), Err("rf_not_hr")); // JF
    assert_eq!(c::fw_index(HW_REV_QUZ, 0), Ok(0)); // 빈 OTP
    assert!(CHIPS[1].fw_files[0].ends_with("iwlwifi-QuZ-a0-hr-b0-77.ucode"));
    assert!(CHIPS[1].fw_files[1].ends_with("iwlwifi-Qu-b0-hr-b0-77.ucode"));
    assert!(CHIPS[1].fw_files[2].ends_with("iwlwifi-Qu-c0-hr-b0-77.ucode"));
}

#[test]
fn chip_table_lookup() {
    assert_eq!(find_chip(0x8086, 0x2723).unwrap().kind, Kind::Ax200);
    for (d, lat) in [(0x02F0, Latency::Low), (0x06F0, Latency::Low), (0x34F0, Latency::Medium), (0x3DF0, Latency::Medium), (0x4DF0, Latency::Medium), (0x43F0, Latency::Long), (0xA0F0, Latency::Long)] {
        let c = find_chip(0x8086, d).unwrap();
        assert_eq!((c.kind, c.lat), (Kind::Ax201, lat), "{d:#x}");
    }
    assert!(find_chip(0x14C3, 0x2723).is_none());
}

#[test]
fn mac_from_csr_and_rx_desc() {
    let m = c::flip_mac(0x0211_2233, 0x0000_4455);
    assert_eq!(m, MAC);
    assert!(c::mac_valid(&m) && !c::mac_valid(&[0; 6]) && !c::mac_valid(&[1, 0, 0, 0, 0, 0]));
    let mut d = [0u8; 48];
    d[0] = 100;
    d[3] = 0x20 | 13;
    d[12] = 3;
    d[32] = 50;
    d[33] = 40;
    d[34] = 11;
    let r = c::parse_rx_mpdu(&d, false).unwrap();
    assert_eq!((r.len, r.pad, r.hdr_len, r.chan, r.rssi), (100, true, 26, 11, -40));
}

// ---------------------------------------------------------------- 켜기
fn bring_up<'a>(files: Files<'a>, chip: &'static Chip, hw_rev: u32) -> Iwl<'a, FakeBus> {
    let mut d = new_drv(files, chip, hw_rev, RF_HR);
    let st = d.start();
    assert_eq!(st, DevState::Ready, "log {:?}", d.bus().log);
    d
}

#[test]
fn ax200_bring_up_follows_linux_order() {
    let f = synth_fw();
    let mut d = bring_up(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], HW_REV_CC);
    assert_eq!(d.mac(), MAC);
    let b = d.bus();
    assert_eq!(
        b.cmd_ids(),
        std::vec![
            c::C_INIT_EXTENDED_CFG,
            c::C_NVM_ACCESS_COMPLETE,
            c::C_NVM_GET_INFO,
            c::C_TX_ANT,
            c::C_BT_CONFIG,
            c::C_SOC_CONFIG,
            c::C_POWER_TABLE,
            c::C_MCC_UPDATE,
            c::C_SCAN_CFG,
            c::C_MAC_CONFIG,
            c::C_LINK_CONFIG
        ]
    );
    assert_eq!(le32(&b.cmds[0].2, 0), 2);
    assert_eq!(le32(&b.cmds[3].2, 0), 3);
    assert_eq!((le32(&b.cmds[5].2, 0), le32(&b.cmds[5].2, 4)), (1, 0)); // 떨어진 카드
    assert_eq!(le32(&b.cmds[8].2, 4), 3);
    // AX200: LTR 은 CSR, PRPH 에는 HPM LTR·전원 묶기 없음
    assert_eq!(b.regs.get(&c::CSR_LTR_LONG_VAL_AD).copied(), Some(c::LTR_VAL_250US));
    assert!(b.prph_writes.contains(&(c::UREG_CPU_INIT_RUN & 0xFFFFF, 1)));
    assert!(!b.prph_writes.iter().any(|w| w.0 == c::HPM_UMAC_LTR & 0xFFFFF || w.0 == c::HPM_HIPM_GEN_CFG & 0xFFFFF));
    // 문맥 정보: 펌웨어 조각이 바이트 그대로 DMA 에, LMAC/UMAC/페이징 자리
    let ci = b.ctxt();
    assert_eq!(ci, D_CTXT);
    let l1 = FakeBus::off(le64(&b.dma, ci + 704 + 8));
    assert_eq!(&b.dma[l1..l1 + 5000], &[0x12u8; 5000][..]);
    assert_eq!(l1 % 4096, 0);
    let u1 = FakeBus::off(le64(&b.dma, ci + 192 + 8));
    assert_eq!(&b.dma[u1..u1 + 30], &[0x22u8; 30][..]);
    let p1 = FakeBus::off(le64(&b.dma, ci + 1216 + 8));
    assert_eq!(&b.dma[p1..p1 + 4096], &[0x32u8; 4096][..]);
    assert_eq!(le64(&b.dma, ci + 704 + 24), 0, "LMAC 은 3 조각");
    // 단계 로그
    for k in ["IWL.probe res=ok", "IWL.fw res=ok", "IWL.start_hw res=ok", "IWL.fwcopy res=ok secs=7", "IWL.kick res=ok", "IWL.alive res=ok status=0xcafe", "IWL.init_complete res=ok", "IWL.nvm res=ok", "IWL.ready res=ok"] {
        assert!(b.log.iter().any(|l| l.starts_with(k)), "{k} 없음: {:?}", b.log);
    }
    assert!(!b.log.iter().any(|l| l.contains("pgate")));
}

#[test]
fn firmware_copy_is_bounded_per_poll() {
    let f = synth_fw();
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], HW_REV_CC, RF_HR);
    d.begin();
    let mut steps = 0;
    for _ in 0..20_000 {
        d.bus().adv(1);
        d.poll(0);
        if d.secs_last_step > 0 {
            assert!(d.secs_last_step <= FW_SECS_PER_POLL);
            steps += 1;
            d.secs_last_step = 0;
        }
        if d.state() != DevState::Starting {
            break;
        }
    }
    assert_eq!(d.state(), DevState::Ready);
    assert_eq!(steps, 2, "7 조각 = 4 + 3");
}

#[test]
fn ax201_quz_uses_prph_ltr_power_gating_and_soc_latency() {
    let f = synth_fw();
    let chip = find_chip(0x8086, 0xA0F0).unwrap();
    let mut d = bring_up(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, chip, HW_REV_QUZ);
    assert_eq!(d.fw_idx, 0);
    let b = d.bus();
    let w = &b.prph_writes;
    let pos = |r: u32, v: u32| w.iter().position(|x| *x == (r & 0xFFFFF, v));
    let ltr_csr = pos(c::HPM_MAC_LTR_CSR, c::HPM_MAC_LRT_ENABLE_ALL).expect("HPM_MAC_LTR_CSR");
    let ltr_umac = pos(c::HPM_UMAC_LTR, c::LTR_VAL_250US).expect("HPM_UMAC_LTR");
    let run = pos(c::UREG_CPU_INIT_RUN, 1).expect("CPU_INIT_RUN");
    assert!(ltr_csr < ltr_umac && ltr_umac < run);
    assert!(!b.regs.contains_key(&c::CSR_LTR_LONG_VAL_AD));
    // 전원 묶기 강제: FORCE_ACTIVE → +PG/SLP → FORCE_ACTIVE 끔
    let g: Vec<u32> = w.iter().filter(|x| x.0 == c::HPM_HIPM_GEN_CFG & 0xFFFFF).map(|x| x.1).collect();
    assert_eq!(g, std::vec![c::HIPM_FORCE_ACTIVE, c::HIPM_FORCE_ACTIVE | 3, 3]);
    // 긴 지연 갈래: 플래그 LTR 2500 µs(2<<2) | 저지연 크리스탈, 12000 µs
    let soc = b.cmds.iter().find(|x| x.0 == c::C_SOC_CONFIG).unwrap();
    assert_eq!((le32(&soc.2, 0), le32(&soc.2, 4)), (0xA, 12000));
    assert!(b.log.iter().any(|l| l.starts_with("IWL.pgate res=ok")));
}

#[test]
fn ax201_qu_b0_missing_firmware_leaves_wifi_off() {
    let f = synth_fw();
    let chip = find_chip(0x8086, 0x02F0).unwrap();
    // QuZ 파일만 있음 — Qu-b0 칩이면 이름을 남기고 끈다
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, chip, HW_REV_QU_B0, RF_HR);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    assert_eq!(d.fw_idx, 1);
    assert!(d.bus().log.iter().any(|l| l.starts_with("IWL.fw res=fail why=missing name=DRV\\IWLWIFI\\iwlwifi-Qu-b0-hr-b0-77.ucode")), "{:?}", d.bus().log);
    assert!(d.bus().cmds.is_empty());
    // Qu-b0 파일이 있으면 그것을 쓴다
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&[], &f, &[]] }, chip, HW_REV_QU_B0, RF_HR);
    assert_eq!(d.start(), DevState::Ready);
    assert_eq!(d.fw_idx, 1);
    let soc = d.bus().cmds.iter().find(|x| x.0 == c::C_SOC_CONFIG).unwrap().2.clone();
    assert_eq!((le32(&soc, 0), le32(&soc, 4)), (0x4, 500));
}

#[test]
fn bad_alive_and_missing_init_complete_fail_cleanly() {
    let f = synth_fw();
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], HW_REV_CC, RF_HR);
    d.bus().alive_status = 0xDEAD;
    assert_eq!(d.start(), DevState::Failed(FAIL_ALIVE));
    assert!(d.bus().log.iter().any(|l| l.starts_with("IWL.alive_dump")));
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], HW_REV_CC, RF_HR);
    d.bus().send_init_complete = false;
    assert_eq!(d.start(), DevState::Failed(FAIL_CMD));
    let junk: &[u8] = b"junk";
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [junk, &[], &[]] }, &CHIPS[0], HW_REV_CC, RF_HR);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    let mut d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], 0xFFFF_FFFF, RF_HR);
    assert_eq!(d.start(), DevState::Failed(FAIL_NODEV));
}

// ---------------------------------------------------------------- 스캔·접속
fn ready_ax200(f: &[u8]) -> Iwl<'_, FakeBus> {
    bring_up(Files { pnvm: [&[], &[], &[]], fw: [f, &[], &[]] }, &CHIPS[0], HW_REV_CC)
}

#[test]
fn umac_scan_collects_beacons() {
    let f = synth_fw();
    let mut d = ready_ax200(&f);
    d.bus().scan_beacon = Some((beacon(b"HomeAP", 6), 6, 40));
    assert!(d.scan_start());
    run_ms(&mut d, 50);
    assert!(!d.scanning());
    assert_eq!(d.aps().len(), 1);
    let ap = d.aps().iter().next().cloned().unwrap();
    assert_eq!((ap.chan, ap.bssid), (6, BSSID));
    let scans: Vec<&Sent> = d.bus().cmds.iter().filter(|x| x.0 == c::C_SCAN_REQ_UMAC).collect();
    assert_eq!(scans.len(), 2);
    assert_eq!(scans[0].2.len(), 1940);
}

#[test]
fn firmware_error_dumps_tables_and_fails() {
    let f = synth_fw();
    let mut d = ready_ax200(&f);
    d.bus().fw_err_on_scan = true;
    assert!(d.scan_start());
    run_ms(&mut d, 5);
    assert_eq!(d.state(), DevState::Failed(FAIL_FWERR));
    let log = &d.bus().log;
    assert!(log.iter().any(|l| l.starts_with("IWL.fwerr int=") && l.contains("lmac_ptr=0x800000") && l.contains("umac_ptr=0x400000")), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("IWL.fwerr lmac valid=0xdead0000")));
}

fn air(d: &mut Iwl<'_, FakeBus>, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    air_bus(d.bus(), ap, seen, got_m4, uplink)
}

/// 공유기 흉내 몸통 (가짜 칩만 본다 — 블록 시험도 같이 씀)
fn air_bus(b: &mut FakeBus, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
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

#[test]
fn link_connects_end_to_end_through_iwl_driver() {
    let f = synth_fw();
    let d = new_drv(Files { pnvm: [&[], &[], &[]], fw: [&f, &[], &[]] }, &CHIPS[0], HW_REV_CC, RF_HR);
    link_end_to_end(d, false);
}

/// 스캔 → 인증·결합 → 4-way → CCMP 위·아래 → deauth → 정리 (`g3` = AX210 집안 칸·머리)
fn link_end_to_end(mut d: Iwl<'_, FakeBus>, g3: bool) {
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
        air(&mut l.dev, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), l.dev.bus().log);
    }
    assert_eq!(l.state(), LinkState::Connected, "t={t} {:?}", l.dev.bus().log.iter().rev().take(8).collect::<Vec<_>>());
    assert!(m4);
    // 리눅스 MLD 순서: PHY(추가) → RLC(머리 판 2) → LINK(phy 만, 꺼진 채) → LINK(켬: ACTIVE|RATES) → STA → TLC → 큐(관리 15) → 큐(데이터 0) → 세션 보호 → [인증·결합] → STA(aid) → MAC(결합) → LINK
    let b = l.dev.bus();
    let after: Vec<u16> = b.cmds.iter().map(|x| x.0).skip_while(|x| *x != c::C_PHY_CONTEXT).collect();
    assert_eq!(
        after,
        std::vec![
            c::C_PHY_CONTEXT,
            c::C_RLC_CONFIG,
            c::C_LINK_CONFIG,
            c::C_LINK_CONFIG,
            c::C_STA_CONFIG,
            c::C_TLC_CONFIG,
            c::C_SCD_QUEUE_CONFIG,
            c::C_SCD_QUEUE_CONFIG,
            c::C_SESSION_PROTECTION,
            c::C_STA_CONFIG,
            c::C_MAC_CONFIG,
            c::C_LINK_CONFIG
        ]
    );
    let rlc = b.cmds.iter().find(|x| x.0 == c::C_RLC_CONFIG).unwrap();
    assert_eq!(rlc.1, 2);
    let q: Vec<&Sent> = b.cmds.iter().filter(|x| x.0 == c::C_SCD_QUEUE_CONFIG).collect();
    let (qm, qd) = if g3 { (4, 4) } else { (1, 2) }; // 22000: 16·32 칸, AX210: 128 칸 (`min_txq_size`)
    assert_eq!((q[0].2[8], le32(&q[0].2, 16)), (15, qm)); // 관리: TID 15
    assert_eq!((q[1].2[8], le32(&q[1].2, 16)), (0, qd)); // 데이터: TID 0
    let sc: Vec<&Sent> = b.cmds.iter().filter(|x| x.0 == c::C_STA_CONFIG).collect();
    assert_eq!(le32(&sc[1].2, 28), 1); // aid
    // 관리 프레임은 큐 5, CCK 1M · ENCRYPT_DIS, 바이트 수 칸
    let (q0, hdr, fr, bce) = b.tx_frames[0].clone();
    assert_eq!((q0, fr[0]), (5, 0xB0));
    if g3 {
        assert_eq!(hdr.len(), 32);
        assert_eq!(u32::from(le16(&hdr, 6)), 3); // v10: flags u16 (CMD_RATE | ENCRYPT_DIS, 리눅스는 CMD_RATE 와 HIGH_PRI 를 같이 안 씀)
        assert_eq!(bce, c::bc_entry_gen3(fr.len(), 3));
    } else {
        assert_eq!(le32(&hdr, 8), 3);
        assert_eq!(bce, c::bc_entry(fr.len(), 3));
    }
    assert_eq!(le32(&hdr, 20), c::RATE_CCK1);
    assert_eq!(le16(&hdr, 4) as usize, fr.len());
    // 위로 보내기 (데이터 큐 10, OFDM 6M, CCMP)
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
    let (ql, hl, _, _) = l.dev.bus().tx_frames.last().unwrap().clone();
    assert_eq!(ql, 10);
    assert_eq!(le32(&hl, 20), c::RATE_OFDM6);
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
    l.dev.bus().inject_frame(&h, 6, 40);
    run_ms(&mut l.dev, 2);
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    assert_eq!(n, 14 + 8);
    assert_eq!(&buf[6..12], &[0x66; 6]);
    assert_eq!(&buf[14..22], &[0x45, 0, 0, 20, 1, 2, 3, 4]);
    // 송신 응답이 돌아온다
    assert!(l.dev.tx_done > 0);
    // 끊김: deauth → Failed(FAIL_LINK)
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
    // 해제 → 정리 명령 (큐 둘 → STA 지우기 → LINK 끔 → PHY 지우기 → MAC)
    l.dev.disassoc();
    let before = l.dev.bus().cmds.len();
    run_ms(&mut l.dev, 20);
    let tear: Vec<u16> = l.dev.bus().cmds[before..].iter().map(|x| x.0).collect();
    // 리눅스 unassign: 링크 끔(phy 그대로) → 링크 지움 → 링크 다시 넣음 → 그 뒤 phy 지움
    assert_eq!(tear, std::vec![c::C_SCD_QUEUE_CONFIG, c::C_SCD_QUEUE_CONFIG, c::C_STA_REMOVE, c::C_LINK_CONFIG, c::C_LINK_CONFIG, c::C_LINK_CONFIG, c::C_PHY_CONTEXT, c::C_MAC_CONFIG]);
    assert_eq!(l.dev.assoc_state(), AssocState::Idle);
}

#[test]
fn rx_ring_wraps_and_restocks() {
    let f = synth_fw();
    let mut d = ready_ax200(&f);
    let base = d.rx_frames;
    // 버퍼 수보다 많은 비콘 — 쓰기 자리가 8 칸씩 돌며 계속 받아야 한다
    for i in 0..(RXN * 3) {
        let ch = 1 + (i % 13) as u8;
        let mut bcn = beacon(b"HomeAP", ch);
        bcn[10] = i as u8;
        d.bus().inject_frame(&bcn, ch, 40);
        run_ms(&mut d, 1);
    }
    run_ms(&mut d, 50);
    assert_eq!(d.rx_frames - base, RXN * 3);
    assert_eq!(d.rx_bad, 0);
    assert!(d.bus().pending.is_empty());
}

// ---------------------------------------------------------------- AX210 집안 (AX210 · AX211 · 7E40)
const PNVM_A: u8 = 0x5A;
const PNVM_B: u8 = 0x6B;

fn pnvm_sec(out: &mut Vec<u8>, off: u32, len: usize, fill: u8) {
    let mut d = off.to_le_bytes().to_vec();
    d.extend(std::iter::repeat_n(fill, len));
    tlv(out, fw::TLV_SEC_RT, &d);
}

/// 합성 PNVM: 다른 SKU 묶음 → 맞는 SKU 묶음 (판 · HW 둘 · 조각 1660 · 옛 구분자 · 조각 5000) → 또 다른 SKU
fn synth_pnvm() -> Vec<u8> {
    let mut f = Vec::new();
    let sku = |f: &mut Vec<u8>, s: [u32; 3]| {
        let mut d = Vec::new();
        for v in s {
            d.extend_from_slice(&v.to_le_bytes());
        }
        tlv(f, fw::TLV_PNVM_SKU, &d);
    };
    sku(&mut f, [0x510d1, 0, 0]);
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x37u32 | 0x10D << 16).to_le_bytes());
    pnvm_sec(&mut f, 0xCAFE_DEAD, 64, 0x01);
    sku(&mut f, SKU);
    tlv(&mut f, fw::TLV_PNVM_VERSION, &0x1234u32.to_le_bytes());
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x43u32 | 0x10D << 16).to_le_bytes());
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x37u32 | 0x10D << 16).to_le_bytes());
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x44u32 | 0x10D << 16).to_le_bytes());
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x42u32 | 0x10D << 16).to_le_bytes());
    pnvm_sec(&mut f, 0xCAFE_DEAD, 1660, PNVM_A);
    pnvm_sec(&mut f, 0xDDDD_EEEE, 0, 0);
    pnvm_sec(&mut f, 0xDEAD_CAFE, 5000, PNVM_B);
    sku(&mut f, [0x4510d0, 0, 0]);
    tlv(&mut f, fw::TLV_HW_TYPE, &(0x42u32 | 0x10D << 16).to_le_bytes());
    pnvm_sec(&mut f, 0xCAFE_DEAD, 64, 0x02);
    f
}

#[test]
fn iml_and_pnvm_parse_synthetic() {
    let f = synth_fw_g3();
    let im = fw::parse(&f).unwrap();
    assert_eq!(im.iml_len, 1000);
    assert!(f[im.iml_off as usize..][..1000].iter().all(|x| *x == IML_FILL));
    assert!(im.has_capa(fw::CAPA_FRAGMENTED_PNVM));
    assert_eq!(im.cmd_ver(&f, c::LONG, 0x1c, 0), 10);
    assert_eq!(im.notif_ver(&f, c::LEGACY, c::RX_MPDU, 0), 5);
    assert_eq!(fw::parse(&synth_fw()).unwrap().iml_len, 0);
    let p = synth_pnvm();
    let r = fw::pnvm_find(&p, SKU, 0x44, 0x10D).expect("ma 묶음");
    assert_eq!((r.n, r.version), (2, 0x1234));
    assert_eq!(r.chunks[0].1, 1660);
    assert_eq!(r.chunks[1].1, 5000);
    assert!(p[r.chunks[0].0 as usize..][..1660].iter().all(|x| *x == PNVM_A));
    assert!(p[r.chunks[1].0 as usize..][..5000].iter().all(|x| *x == PNVM_B));
    // SKU 가 맞아도 MAC·RF 가 다르면 없음, SKU 가 다르면 없음
    assert!(fw::pnvm_find(&p, SKU, 0x44, 0x10C).is_none());
    assert!(fw::pnvm_find(&p, SKU, 0x50, 0x10D).is_none());
    assert!(fw::pnvm_find(&p, [0x610d1, 3, 0], 0x37, 0x10D).is_none());
    let o = fw::pnvm_find(&p, [0x510d1, 0, 0], 0x37, 0x10D).unwrap();
    assert_eq!((o.n, o.chunks[0].1), (1, 64));
    // 잘린 파일은 None (패닉 없음)
    for cut in [3, 20, 100, p.len() - 7] {
        let _ = fw::pnvm_find(&p[..cut], SKU, 0x44, 0x10D);
    }
    assert!(fw::pnvm_find(&p[..p.len() / 2], SKU, 0x44, 0x10D).is_none());
}

#[test]
fn context_info_v2_and_prph_scratch_match_linux_layout() {
    let mut b = [0u8; c::CTXT_V2_SIZE];
    c::ctxt_info_v2(&mut b, &c::CtxtV2 { prph_info: 0x2000, prph_scratch: 0x1000, rb_stts: 0x3000, mtr: 0x6000, mcr: 0x5000, cmdq_size: 128, n_rbds: 128 });
    assert_eq!(le64(&b, 8), 0x2000);
    assert_eq!((le64(&b, 16), le64(&b, 24), le64(&b, 32)), (0x3000, 0x2000 + 2048, 0x2000 + 3072));
    assert_eq!((le64(&b, 52), le64(&b, 60)), (0x6000, 0x5000));
    assert_eq!((le16(&b, 68), le16(&b, 70)), (4, 7)); // TFD_QUEUE_CB_SIZE(128) · RX_QUEUE_CB_SIZE(128)
    assert_eq!((le64(&b, 88), le32(&b, 96)), (0x1000, 1660));
    assert_eq!(le16(&b, 0), 0);
    let mut sc = [0u8; c::PRPH_SCRATCH_SIZE];
    let (l, u, p) = ([0xA000u64, 0xB000], [0xC000u64], [0xD000u64, 0xE000, 0xF000]);
    c::prph_scratch(&mut sc, &c::Scratch { hw_rev: 0x441, imr: true, free_bd: 0x4000, lmac: &l, umac: &u, paging: &p });
    assert_eq!((le16(&sc, 0), le16(&sc, 2), le16(&sc, 4)), (0x441, 0, 431));
    assert_eq!(le32(&sc, 8), (1 << 16) | (1 << 17) | 0xC0000 | 2);
    assert_eq!(le64(&sc, 48), 0x4000);
    assert_eq!(le64(&sc, 124), 0xC000); // umac_img[0]
    assert_eq!(le64(&sc, 636 + 8), 0xB000); // lmac_img[1]
    assert_eq!(le64(&sc, 1148 + 16), 0xF000); // virtual_img[2]
    assert!(sc[1148 + 24..].iter().all(|x| *x == 0));
    c::scratch_set_pnvm(&mut sc, 0x6_0000, 6660);
    assert_eq!((le64(&sc, 16), le32(&sc, 24)), (0x6_0000, 6660));
    // 송신 머리 v10 · 바이트 수 (바이트 단위, 덩이 << 14) · 수신 설명 v3
    let mut x = [0u8; 32];
    c::tx_cmd_gen3(&mut x, 0x0a07, 100, 26, c::TX_FLAGS_ENCRYPT_DIS, c::RATE_OFDM6);
    assert_eq!((x[0], x[1], le16(&x, 2), le16(&x, 4)), (0x1c, 0, 0x0a07, 100));
    assert_eq!(le16(&x, 6), c::TX_FLAGS_ENCRYPT_DIS as u16);
    assert_eq!(le32(&x, 8), (13 << 8) | (1 << 13));
    assert_eq!(le32(&x, 20), c::RATE_OFDM6);
    assert_eq!(c::bc_entry_gen3(101, 3), 101);
    assert_eq!(c::bc_entry_gen3(8, 7), 8 | (1 << 14));
    let mut d = [0u8; 64];
    d[0] = 100;
    d[3] = 12;
    d[40] = 50;
    d[41] = 45;
    d[42] = 36;
    let r = c::parse_rx_mpdu(&d, true).unwrap();
    assert_eq!((r.len, r.hdr_off, r.chan, r.rssi), (100, 64, 36, -45));
    assert!(c::parse_rx_mpdu(&d[..48], true).is_none());
}

#[test]
fn gen3_firmware_chosen_by_hw_rev_and_rf_id() {
    let gf4 = RF_GF | 1 << 28;
    assert_eq!(c::fw_index(HW_REV_SO, RF_GF), Ok(0));
    assert_eq!(c::fw_index(HW_REV_SO, RF_HR), Ok(1));
    assert_eq!(c::fw_index(HW_REV_SO, gf4), Ok(2));
    assert_eq!(c::fw_index(HW_REV_TY, RF_GF), Ok(0));
    assert_eq!(c::fw_index(HW_REV_TY, RF_HR), Err("rf_type"));
    assert_eq!(c::fw_index(HW_REV_MA_B0, RF_GF), Ok(0));
    assert_eq!(c::fw_index(HW_REV_MA_B0, RF_HR), Ok(1));
    assert_eq!(c::fw_index(HW_REV_MA_A0, RF_GF), Ok(2));
    assert_eq!(c::fw_index(HW_REV_MA_B0, gf4), Err("rf_gf4"));
    assert_eq!(c::fw_index(0x442, RF_GF), Err("ma_step"));
    // 빈 OTP: CRF → RF 번호
    assert_eq!(c::map_crf(0x0100_0410, 0), (0x10D << 12) | (1 << 8));
    assert_eq!(c::map_crf(0x0000_0410, 0x10), (0x10D << 12) | (1 << 28));
    assert_eq!(c::map_crf(0x0000_0501, 0), c::RF_TYPE_HR1 << 12);
    assert_eq!(c::map_crf(0x123, 0), 0);
    let ma = find_chip(0x8086, 0x7E40).unwrap();
    assert!(ma.fw_files[0].ends_with("iwlwifi-ma-b0-gf-a0-89.ucode") && ma.pnvm_files[0].ends_with("iwlwifi-ma-b0-gf-a0.pnvm"));
    assert!(ma.fw_files[1].ends_with("iwlwifi-ma-b0-hr-b0-89.ucode") && ma.pnvm_files[1].is_empty());
    assert!(ma.fw_files[2].ends_with("iwlwifi-ma-a0-gf-a0-89.ucode"));
    let so = find_chip(0x8086, 0x51F0).unwrap();
    assert!(so.fw_files[0].ends_with("iwlwifi-so-a0-gf-a0-89.ucode") && so.fw_files[1].ends_with("iwlwifi-so-a0-hr-b0-89.ucode"));
    let ty = find_chip(0x8086, 0x2725).unwrap();
    assert!(ty.fw_files[0].ends_with("iwlwifi-ty-a0-gf-a0-89.ucode") && ty.pnvm_files[0].ends_with("iwlwifi-ty-a0-gf-a0.pnvm"));
}

#[test]
fn gen3_chip_table_lookup() {
    assert_eq!(find_chip(0x8086, 0x2725).map(|c| (c.kind, c.lat)), Some((Kind::Ax210, Latency::Discrete500)));
    for (d, lat, imr) in [(0x7AF0, Latency::Low, false), (0x7F70, Latency::Low, false), (0x51F0, Latency::Long, false), (0x54F0, Latency::Long, false), (0x7A70, Latency::Long, true), (0x51F1, Latency::Long, true), (0x7E40, Latency::Integrated, false)] {
        let c = find_chip(0x8086, d).unwrap();
        assert_eq!((c.kind, c.lat, c.imr), (Kind::Ax211, lat, imr), "{d:#x}");
    }
    let mut b = [0u8; 8];
    c::soc_config(&mut b, Latency::Discrete500, 17);
    assert_eq!((le32(&b, 0), le32(&b, 4)), (1, 500));
    c::soc_config(&mut b, Latency::Integrated, 17);
    assert_eq!((le32(&b, 0), le32(&b, 4)), (0, 0));
}

fn ma_chip() -> &'static Chip {
    find_chip(0x8086, 0x7E40).unwrap()
}

fn has_log(d: &mut Iwl<'_, FakeBus>, k: &str) -> bool {
    d.bus().log.iter().any(|l| l.starts_with(k))
}

#[test]
fn ax211_7e40_bring_up_follows_linux_v2_order_with_iml_and_pnvm() {
    let f = synth_fw_g3();
    let p = synth_pnvm();
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    assert_eq!(d.start(), DevState::Ready, "{:?}", d.bus().log);
    assert_eq!(d.mac(), MAC);
    let b = d.bus();
    assert_eq!(b.cmd_ids()[..3], [c::C_INIT_EXTENDED_CFG, c::C_NVM_ACCESS_COMPLETE, c::C_NVM_GET_INFO]);
    assert_eq!(*b.cmd_ids().last().unwrap(), c::C_LINK_CONFIG);
    // 문맥 정보 v2 · IML 주소·크기 · 자동 부팅 비트
    assert_eq!(b.ctxt(), D_CTXT);
    assert!(!b.regs.contains_key(&c::CSR_CTXT_INFO_BA));
    let iml = FakeBus::off(u64::from(b.regs[&c::CSR_IML_DATA_ADDR]) | u64::from(b.regs[&(c::CSR_IML_DATA_ADDR + 4)]) << 32);
    assert_eq!(b.regs[&c::CSR_IML_SIZE_ADDR], 1000);
    assert!(b.dma[iml..iml + 1000].iter().all(|x| *x == IML_FILL));
    assert_ne!(b.regs[&c::CSR_CTXT_INFO_BOOT_CTRL] & c::CSR_AUTO_FUNC_BOOT_ENA, 0);
    // 펌웨어 조각 주소는 PRPH scratch 의 dram.common 에
    let sc = FakeBus::off(le64(&b.dma, b.ctxt() + 88));
    assert_eq!(sc, D_PRPH_SCRATCH);
    assert_eq!(le16(&b.dma, sc), HW_REV_MA_B0 as u16);
    let l1 = FakeBus::off(le64(&b.dma, sc + 636 + 8));
    assert_eq!(&b.dma[l1..l1 + 5000], &[0x12u8; 5000][..]);
    let u1 = FakeBus::off(le64(&b.dma, sc + 124 + 8));
    assert_eq!(&b.dma[u1..u1 + 30], &[0x22u8; 30][..]);
    // 7E40 (칩셋 안): LTR CSR 안 씀, IML 원인 비트 지우기, CPU 시작은 UMAC PRPH (+0x300000)
    assert!(!b.regs.contains_key(&c::CSR_LTR_LONG_VAL_AD));
    assert!(b.prph_writes.contains(&(0xD0_5C44, 1)));
    assert!(!b.prph_writes.iter().any(|w| w.0 == c::HPM_HIPM_GEN_CFG || w.0 == c::HPM_UMAC_LTR));
    // PNVM: 조각 주소 표 (조각 PNVM 능력) → 크기 = 1660 + 5000
    let (pb, ps) = b.pnvm_rang.expect("문 두드림");
    assert_eq!(ps, 6660);
    let desc = FakeBus::off(pb);
    let c0 = FakeBus::off(le64(&b.dma, desc));
    let c1 = FakeBus::off(le64(&b.dma, desc + 8));
    assert!(b.dma[c0..c0 + 1660].iter().all(|x| *x == PNVM_A));
    assert!(b.dma[c1..c1 + 5000].iter().all(|x| *x == PNVM_B));
    assert_eq!(le64(&b.dma, desc + 16), 0);
    // SOC: 칩셋 안, 지연 없음
    let soc = b.cmds.iter().find(|x| x.0 == c::C_SOC_CONFIG).unwrap();
    assert_eq!((le32(&soc.2, 0), le32(&soc.2, 4)), (0, 0));
    for k in ["IWL.fw res=ok name=DRV\\IWLWIFI\\iwlwifi-ma-b0-gf-a0-89.ucode", "IWL.kick res=ok", "IWL.iml res=ok", "IWL.alive res=ok", "IWL.pnvm res=load name=DRV\\IWLWIFI\\iwlwifi-ma-b0-gf-a0.pnvm chunks=2 bytes=6660 frag=1", "IWL.pnvm res=ok", "IWL.ready res=ok"] {
        assert!(b.log.iter().any(|l| l.starts_with(k)), "{k} 없음: {:?}", b.log);
    }
    // 부팅 길(start)에서는 IML 을 바쁘게 기다린다 (가짜 칩은 25 ms 걸림)
    let l = b.log.iter().find(|l| l.starts_with("IWL.iml")).unwrap();
    assert!(l.contains("busy=1") && l.contains("waited=25"), "{l}");
    assert!(!b.log.iter().any(|l| l.contains("pgate") || l.starts_with("IWL.crf")));
}

#[test]
fn ax211_iml_wait_is_not_busy_in_poll_path() {
    let f = synth_fw_g3();
    let p = synth_pnvm();
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    d.begin();
    let mut worst = 0u64;
    for _ in 0..20_000 {
        let t0 = d.bus().us;
        d.poll(0);
        worst = worst.max(d.bus().us - t0);
        d.bus().adv(1);
        if d.state() != DevState::Starting {
            break;
        }
    }
    assert_eq!(d.state(), DevState::Ready);
    assert!(worst < 5_000, "poll 한 번이 {worst} µs");
    let l = d.bus().log.iter().find(|l| l.starts_with("IWL.iml")).unwrap().clone();
    assert!(l.contains("res=ok") && l.contains("busy=0"), "{l}");
}

#[test]
fn gen3_pnvm_timeout_and_missing_files() {
    let f = synth_fw_g3();
    let p = synth_pnvm();
    // PNVM 끝 알림이 안 오면 리눅스처럼 실패
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    d.bus().pnvm_answer = false;
    assert_eq!(d.start(), DevState::Failed(FAIL_PNVM));
    // PNVM 파일이 없으면 이름을 남기고 문은 두드린다 (칩이 거절하면 알림 상태로 보임)
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&[], &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    assert_eq!(d.start(), DevState::Ready);
    assert!(has_log(&mut d, "IWL.pnvm res=fail why=missing name=DRV\\IWLWIFI\\iwlwifi-ma-b0-gf-a0.pnvm"));
    // SKU 0 이면 PNVM 을 건너뛴다
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    d.bus().sku = [0; 3];
    assert_eq!(d.start(), DevState::Ready);
    assert!(d.bus().pnvm_rang.is_none());
    // ma-b0 + Hr: 펌웨어 없음 → 이름 남기고 무선 끔
    let mut d = new_drv(Files { fw: [&f, &[], &f], pnvm: [&p, &[], &p] }, ma_chip(), HW_REV_MA_B0, RF_HR);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    assert!(has_log(&mut d, "IWL.fw res=fail why=missing name=DRV\\IWLWIFI\\iwlwifi-ma-b0-hr-b0-89.ucode"), "{:?}", d.bus().log);
    // so + Hr (51F0): 마찬가지
    let so = find_chip(0x8086, 0x51F0).unwrap();
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, so, HW_REV_SO, RF_HR);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    assert!(has_log(&mut d, "IWL.fw res=fail why=missing name=DRV\\IWLWIFI\\iwlwifi-so-a0-hr-b0-89.ucode"));
    // IML 없는 펌웨어(77)는 AX210 집안에서 거절
    let old = synth_fw();
    let mut d = new_drv(Files { fw: [&old, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
    // 표 갈래와 칩 MAC 종류가 다르면 (AX200 표에 so 칩) 거절
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, &CHIPS[0], HW_REV_SO, RF_GF);
    assert_eq!(d.start(), DevState::Failed(FAIL_FWFILE));
}

#[test]
fn gen3_blank_otp_reads_crf_and_ax210_uses_csr_ltr() {
    let f = synth_fw_g3();
    let p = synth_pnvm();
    // 빈 OTP: RF 번호 0 → CRF 0x0100_0410 (Gf, 단계 b) → ma-b0-gf
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, 0);
    d.bus().crf = 0x0100_0410;
    assert_eq!(d.start(), DevState::Ready, "{:?}", d.bus().log);
    assert_eq!(d.fw_idx, 0);
    assert!(has_log(&mut d, "IWL.crf crf=0x1000410"));
    assert!(d.bus().prph_writes.iter().any(|w| w.0 == 0xD0_3030 && w.1 & 0x8000_0000 != 0));
    // AX210 (떨어진 카드): LTR 은 CSR, IML 은 기다리지 않음, SOC (1, 500)
    let ty = find_chip(0x8086, 0x2725).unwrap();
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ty, HW_REV_TY, RF_GF);
    d.bus().sku = [0x4510d0, 0, 0];
    assert_eq!(d.start(), DevState::Ready, "{:?}", d.bus().log);
    let b = d.bus();
    assert_eq!(b.regs.get(&c::CSR_LTR_LONG_VAL_AD).copied(), Some(c::LTR_VAL_250US));
    assert!(!b.log.iter().any(|l| l.starts_with("IWL.iml")));
    assert!(b.log.iter().any(|l| l.starts_with("IWL.pnvm res=load") && l.contains("chunks=1 bytes=64")), "{:?}", b.log);
    let soc = b.cmds.iter().find(|x| x.0 == c::C_SOC_CONFIG).unwrap();
    assert_eq!((le32(&soc.2, 0), le32(&soc.2, 4)), (1, 500));
    // 51F1 (IMR): PRPH scratch 제어 플래그에 IMR 비트
    let imr = find_chip(0x8086, 0x51F1).unwrap();
    let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, imr, HW_REV_SO, RF_GF);
    assert_eq!(d.start(), DevState::Ready);
    let b = d.bus();
    assert_ne!(le32(&b.dma, D_PRPH_SCRATCH + 8) & c::PRPH_SCRATCH_IMR_DEBUG_EN, 0);
}

/// (펌웨어, PNVM, PCI 장치, HW_REV, SKU, LMAC·UMAC·페이징 조각 수)
type RealRow = (&'static str, &'static str, u16, u32, [u32; 3], (usize, usize, usize));

#[test]
fn real_gen3_files_parse_and_bring_up_if_present() {
    // (펌웨어, PNVM, 칩, HW_REV, SKU, LMAC·UMAC·페이징 조각 수)
    let rows: [RealRow; 3] = [
        ("iwlwifi-so-a0-gf-a0-89.ucode", "iwlwifi-so-a0-gf-a0.pnvm", 0x51F0, HW_REV_SO, [0x610d1, 0, 0], (15, 17, 26)),
        ("iwlwifi-ma-b0-gf-a0-89.ucode", "iwlwifi-ma-b0-gf-a0.pnvm", 0x7E40, HW_REV_MA_B0, [0x610d1, 0, 0], (15, 17, 26)),
        ("iwlwifi-ty-a0-gf-a0-89.ucode", "iwlwifi-ty-a0-gf-a0.pnvm", 0x2725, HW_REV_TY, [0x610d0, 0, 0], (15, 16, 25)),
    ];
    for (name, pn, dev, hw, sku, secs) in rows {
        let (Some(f), Some(p)) = (real_file(name), real_file(pn)) else { continue };
        let im = fw::parse(&f).unwrap();
        assert_eq!(im.ver, 89, "{name}");
        assert_eq!((im.n_lmac, im.n_umac, im.n_paging), secs, "{name}");
        assert_eq!(im.iml_len, 13944, "{name}");
        assert!(im.has_capa(fw::CAPA_MLD_API) && im.has_capa(fw::CAPA_FRAGMENTED_PNVM), "{name}");
        assert_eq!(im.cmd_ver(&f, c::LONG, 0x0d, 0), 17, "SCAN_REQ_UMAC");
        assert_eq!(im.cmd_ver(&f, c::LONG, 0x1c, 0), 10, "TX_CMD");
        assert_eq!(im.notif_ver(&f, c::LEGACY, c::RX_MPDU, 0), 5, "RX_MPDU");
        assert!(D_FW + im.dma_bytes() < DMA_NEED, "{name}: 4 MiB 안");
        let r = fw::pnvm_find(&p, sku, c::hw_rev_type(hw) as u16, 0x10D).expect(pn);
        assert!(r.n >= 2 && r.chunks[..r.n].iter().map(|x| x.1 as usize).sum::<usize>() + 0x1000 < PNVM_MAX_TEST, "{pn}");
        // 실제 파일로 켜기까지 (가짜 칩)
        let chip = find_chip(0x8086, dev).unwrap();
        let mut d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, chip, hw, RF_GF);
        d.bus().sku = sku;
        assert_eq!(d.start(), DevState::Ready, "{name} {:?}", d.bus().log);
        let total = secs.0 + secs.1 + secs.2;
        assert!(has_log(&mut d, &std::format!("IWL.fwcopy res=ok secs={total} ")), "{name}");
        assert!(has_log(&mut d, "IWL.pnvm res=ok"), "{name}");
    }
    // ma-b0 + Hr 실제 이름은 표에 있으나 파일은 없다 → 켜기 실패 로그 (위 합성 시험과 같은 길)
}

const PNVM_MAX_TEST: usize = 0x20000;

#[test]
fn ax211_link_connects_end_to_end_with_gen3_rx_tx() {
    let f = synth_fw_g3();
    let p = synth_pnvm();
    let d = new_drv(Files { fw: [&f, &[], &[]], pnvm: [&p, &[], &[]] }, ma_chip(), HW_REV_MA_B0, RF_GF);
    link_end_to_end(d, true);
}

#[test]
fn mcc_reply_gives_allowed_5ghz_channels() {
    // v4 응답: 상태 4 · mcc 2 · cap 2 · time 2 · geo 2 · source 1 · 예비 3 · 채널 수 @16 · 채널 @20
    let mut r = std::vec![0u8; 20 + 51 * 4];
    r[4..6].copy_from_slice(&u16::from_le_bytes(*b"RK").to_le_bytes());
    r[16..20].copy_from_slice(&51u32.to_le_bytes());
    for i in [0usize, 5, 14, 17, 28] {
        r[20 + i * 4] = 1; // 1·6번, 36·48·92 번
    }
    let (cc, m) = c::parse_mcc_5g(&r, 4).unwrap();
    assert_eq!(&cc, b"KR");
    assert_eq!(m, 1 | 1 << 3 | 1 << 14);
    assert_eq!((c::CH5[0], c::CH5[3], c::CH5[14]), (36, 48, 92));
    assert_eq!((c::phy_band(1), c::phy_band(13), c::phy_band(36)), (1, 1, 0));
    assert_eq!((c::mgmt_rate(6), c::mgmt_rate(36)), (c::RATE_CCK1, c::RATE_OFDM6));
}

// ================================================================ 블록 시험 (붙박이 시험 뒤에 더함)
// 1) 약속 표(`abi::TABLE`)·block.psd1 의 `Ids=`·`Data=` 확인
// 2) 같은 가짜 칩 두 개를 놓고, 하나는 **붙박이 드라이버**(`wifi::iwl`, 4cb55aba 그대로 쓰는 지금 판)로, 하나는 **이 블록**을
//    호스트 함수 표 → `drvmgr::wifi::BlockDev`(X86MSX 가 쓰는 바꾸개) → 함수 표 v1 로 켜기·스캔·접속(4-way)·데이터까지 같은 걸음으로 돌린다.
//    버스에 닿는 일(레지스터 읽기·쓰기, DMA 읽기·쓰기, 시계, 기다림, 기록 줄)을 차례대로 적어 한 줄씩 견준다.
#[allow(unsafe_code)] // 호스트 함수 표·진입점을 C 모양으로 부르는 곳 (가짜 칩 상자 주소)
mod blk {
    use super::*;
    use crate::abi::{self, DATA, IDS};
    use drvabi::{ABI_V1, CLASS_WIFI, Ctx, DRV_MAGIC, DrvFiles, ENTRY_MAGIC, FileRef, HOST_MAGIC, HostApi, MAX_FILES, PciId};
    use std::boxed::Box;

    /// `TABLE`·정적 드라이버 칸은 하나뿐 — 블록을 여는 시험은 차례로
    static BLK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn blk_lock() -> std::sync::MutexGuard<'static, ()> {
        BLK_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 버스 기록 한 칸 (종류, 자리, 값)
    type Ev = (u8, u64, u64);

    fn fnv(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3))
    }

    /// 가짜 칩 + 버스 기록 + 이 칩의 PCI 장치 번호
    struct Rec {
        fb: FakeBus,
        tr: Vec<Ev>,
        dev: u16,
    }

    impl Rec {
        fn new(dev: u16, hw_rev: u32, rf: u32) -> Box<Self> {
            let mut fb = FakeBus::new(hw_rev, rf);
            fb.scan_beacon = Some((beacon(b"HomeAP", 6), 6, 40));
            Box::new(Self { fb, tr: Vec::new(), dev })
        }
    }

    impl LogSink for Rec {
        fn line(&mut self, a: core::fmt::Arguments<'_>) {
            // 블록의 기록 칸은 200 바이트 — 두 쪽 다 같은 길이로 잘라 견준다
            let s = std::format!("{a}");
            let b = &s.as_bytes()[..s.len().min(200)];
            self.tr.push((9, b.len() as u64, fnv(b)));
            self.fb.line(format_args!("{}", String::from_utf8_lossy(b)));
        }
    }

    impl Bus for Rec {
        fn r8(&mut self, off: u32) -> u8 {
            let v = self.fb.r8(off);
            self.tr.push((0, off.into(), v.into()));
            v
        }
        fn r16(&mut self, off: u32) -> u16 {
            let v = self.fb.r16(off);
            self.tr.push((1, off.into(), v.into()));
            v
        }
        fn r32(&mut self, off: u32) -> u32 {
            let v = self.fb.r32(off);
            self.tr.push((2, off.into(), v.into()));
            v
        }
        fn w8(&mut self, off: u32, v: u8) {
            self.tr.push((3, off.into(), v.into()));
            self.fb.w8(off, v)
        }
        fn w16(&mut self, off: u32, v: u16) {
            self.tr.push((4, off.into(), v.into()));
            self.fb.w16(off, v)
        }
        fn w32(&mut self, off: u32, v: u32) {
            self.tr.push((5, off.into(), v.into()));
            self.fb.w32(off, v)
        }
        fn dma_read(&mut self, off: usize, out: &mut [u8]) {
            self.fb.dma_read(off, out);
            self.tr.push((6, off as u64, fnv(out) ^ out.len() as u64));
        }
        fn dma_write(&mut self, off: usize, data: &[u8]) {
            self.tr.push((7, off as u64, fnv(data) ^ data.len() as u64));
            self.fb.dma_write(off, data)
        }
        fn dma_addr(&self, off: usize) -> u32 {
            self.fb.dma_addr(off)
        }
        fn dma_size(&self) -> usize {
            self.fb.dma_size()
        }
        fn ms(&mut self) -> u32 {
            let v = self.fb.ms();
            self.tr.push((10, 0, v.into()));
            v
        }
        fn delay_us(&mut self, us: u32) {
            self.tr.push((11, 0, us.into()));
            self.fb.delay_us(us)
        }
        fn fence(&mut self) {
            self.tr.push((12, 0, 0));
            self.fb.fence()
        }
    }

    /// 붙박이 드라이버 쪽 버스 (같은 `Rec` 을 `wifi` 크레이트의 특성으로)
    struct Builtin(*mut Rec);

    impl Builtin {
        #[allow(clippy::mut_from_ref)] // 가짜 칩 상자를 한 줄기에서만 빌린다 (붙박이 `Bus` 의 &self 함수도 같은 상자)
        fn r(&self) -> &mut Rec {
            // SAFETY: 시험이 끝날 때까지 사는 상자 (한 줄기에서만 씀)
            unsafe { &mut *self.0 }
        }
    }

    impl wifi::dev::LogSink for Builtin {
        fn line(&mut self, a: core::fmt::Arguments<'_>) {
            LogSink::line(self.r(), a)
        }
    }

    impl wifi::rtw_io::Bus for Builtin {
        fn r8(&mut self, off: u32) -> u8 {
            Bus::r8(self.r(), off)
        }
        fn r16(&mut self, off: u32) -> u16 {
            Bus::r16(self.r(), off)
        }
        fn r32(&mut self, off: u32) -> u32 {
            Bus::r32(self.r(), off)
        }
        fn w8(&mut self, off: u32, v: u8) {
            Bus::w8(self.r(), off, v)
        }
        fn w16(&mut self, off: u32, v: u16) {
            Bus::w16(self.r(), off, v)
        }
        fn w32(&mut self, off: u32, v: u32) {
            Bus::w32(self.r(), off, v)
        }
        fn dma_read(&mut self, off: usize, out: &mut [u8]) {
            Bus::dma_read(self.r(), off, out)
        }
        fn dma_write(&mut self, off: usize, data: &[u8]) {
            Bus::dma_write(self.r(), off, data)
        }
        fn dma_addr(&self, off: usize) -> u32 {
            Bus::dma_addr(self.r(), off)
        }
        fn dma_size(&self) -> usize {
            Bus::dma_size(self.r())
        }
        fn ms(&mut self) -> u32 {
            Bus::ms(self.r())
        }
        fn delay_us(&mut self, us: u32) {
            Bus::delay_us(self.r(), us)
        }
        fn fence(&mut self) {
            Bus::fence(self.r())
        }
    }

    // ---------------------------------------------------------------- 호스트 함수 표 (ctx = Rec)
    fn hr<'a>(c: Ctx) -> &'a mut Rec {
        // SAFETY: 시험이 만든 상자 주소 (시험 동안 산다)
        unsafe { &mut *(c as *mut Rec) }
    }
    extern "efiapi" fn h_r8(c: Ctx, o: u32) -> u8 {
        hr(c).r8(o)
    }
    extern "efiapi" fn h_r16(c: Ctx, o: u32) -> u16 {
        hr(c).r16(o)
    }
    extern "efiapi" fn h_r32(c: Ctx, o: u32) -> u32 {
        hr(c).r32(o)
    }
    extern "efiapi" fn h_w8(c: Ctx, o: u32, v: u8) {
        hr(c).w8(o, v)
    }
    extern "efiapi" fn h_w16(c: Ctx, o: u32, v: u16) {
        hr(c).w16(o, v)
    }
    extern "efiapi" fn h_w32(c: Ctx, o: u32, v: u32) {
        hr(c).w32(o, v)
    }
    extern "efiapi" fn h_dr(c: Ctx, o: usize, p: *mut u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트 칸
        hr(c).dma_read(o, unsafe { core::slice::from_raw_parts_mut(p, n) })
    }
    extern "efiapi" fn h_dw(c: Ctx, o: usize, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트
        hr(c).dma_write(o, unsafe { core::slice::from_raw_parts(p, n) })
    }
    extern "efiapi" fn h_da(c: Ctx, o: usize) -> u64 {
        u64::from(hr(c).dma_addr(o))
    }
    extern "efiapi" fn h_ds(c: Ctx) -> usize {
        hr(c).dma_size()
    }
    extern "efiapi" fn h_ms(c: Ctx) -> u32 {
        hr(c).ms()
    }
    extern "efiapi" fn h_us(c: Ctx, n: u32) {
        hr(c).delay_us(n)
    }
    extern "efiapi" fn h_fence(c: Ctx) {
        hr(c).fence()
    }
    extern "efiapi" fn h_log(c: Ctx, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트 글
        let s = String::from_utf8_lossy(unsafe { core::slice::from_raw_parts(p, n) }).into_owned();
        hr(c).line(format_args!("{s}"))
    }
    /// PCI 설정 공간: 0 번 = 제조사·장치 번호 (나머지 0)
    extern "efiapi" fn h_cfg_r(c: Ctx, off: u32) -> u32 {
        if off == 0 { u32::from(hr(c).dev) << 16 | 0x8086 } else { 0 }
    }
    extern "efiapi" fn h_cfg_w(_: Ctx, _: u32, _: u32) {}
    extern "efiapi" fn h_fatal(_: Ctx, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 글
        panic!("{}", String::from_utf8_lossy(unsafe { core::slice::from_raw_parts(p, n) }));
    }

    fn host_api(r: *mut Rec) -> HostApi {
        HostApi {
            magic: HOST_MAGIC,
            abi_version: ABI_V1,
            size: core::mem::size_of::<HostApi>() as u32,
            _pad: 0,
            ctx: r.cast(),
            r8: h_r8,
            r16: h_r16,
            r32: h_r32,
            w8: h_w8,
            w16: h_w16,
            w32: h_w32,
            dma_read: h_dr,
            dma_write: h_dw,
            dma_addr: h_da,
            dma_size: h_ds,
            ms: h_ms,
            delay_us: h_us,
            fence: h_fence,
            log: h_log,
            cfg_read: h_cfg_r,
            cfg_write: h_cfg_w,
            fatal: h_fatal,
            reserved: [0; 16],
        }
    }

    // ---------------------------------------------------------------- 자료 파일 (가짜 펌웨어를 `Data=` 이름 자리에)
    /// `Data=` 순서의 자료 (ucode = 합성 펌웨어, pnvm = 합성 PNVM, 그 밖 = 허가 글)
    fn data_files(g3: bool) -> Vec<Vec<u8>> {
        DATA.iter()
            .map(|n| {
                if n.ends_with(".ucode") {
                    synth(g3)
                } else if n.ends_with(".pnvm") {
                    synth_pnvm()
                } else {
                    b"licence".to_vec()
                }
            })
            .collect()
    }

    fn drv_files(d: &[Vec<u8>]) -> DrvFiles {
        let mut f = DrvFiles { count: d.len() as u32, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
        for (r, x) in f.files.iter_mut().zip(d) {
            *r = FileRef { ptr: x.as_ptr(), len: x.len() };
        }
        f
    }

    /// 붙박이 쪽 칸: 셸이 USB 에서 칩 표 이름대로 읽어 주던 것 (있는 이름만) — 이 시험에서는 `Data=` 에 있는 이름이 USB 에 있는 것
    fn builtin_files<'a>(chip: &wifi::iwl::Chip, d: &'a [Vec<u8>]) -> wifi::iwl::Files<'a> {
        let get = |p: &str| -> &'a [u8] {
            let base = p.rsplit('\\').next().unwrap_or(p);
            match DATA.iter().position(|n| !p.is_empty() && n.eq_ignore_ascii_case(base)) {
                Some(i) => &d[i],
                None => &[],
            }
        };
        wifi::iwl::Files { fw: [get(chip.fw_files[0]), get(chip.fw_files[1]), get(chip.fw_files[2])], pnvm: [get(chip.pnvm_files[0]), get(chip.pnvm_files[1]), get(chip.pnvm_files[2])] }
    }

    /// 장치 번호마다 가짜 칩의 HW_REV·RF (칩 표 줄의 첫 펌웨어 칸이 골라지는 값)
    fn fake_regs(dev: u16) -> (u32, u32) {
        let chip = find_chip(VENDOR, dev).unwrap();
        match chip.kind {
            Kind::Ax200 => (HW_REV_CC, RF_HR),
            Kind::Ax201 => (HW_REV_QUZ, RF_HR),
            Kind::Ax210 => (HW_REV_TY, RF_GF),
            Kind::Ax211 if chip.fw_files[0].contains("-ma-") => (HW_REV_MA_B0, RF_GF),
            Kind::Ax211 => (HW_REV_SO, RF_GF),
            Kind::Ac3165 => panic!("7000 집안은 이 블록이 아님"),
        }
    }

    /// 두 기록을 견준다 (다르면 처음 다른 자리와 앞뒤를 보여 준다)
    fn same_trace(what: &str, a: &[Ev], b: &[Ev], log_a: &[String]) {
        if a == b {
            return;
        }
        let i = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
        let lo = i.saturating_sub(4);
        panic!(
            "{what}: 버스 기록이 {i} 번째에서 다름 (붙박이 {} / 블록 {})\n붙박이 {:?}\n블록   {:?}\n붙박이 기록 끝 {:?}",
            a.len(),
            b.len(),
            &a[lo..(i + 4).min(a.len())],
            &b[lo..(i + 4).min(b.len())],
            log_a.iter().rev().take(6).collect::<Vec<_>>()
        );
    }

    /// 공유기 흉내: 블록·붙박이 어느 쪽이든 가짜 칩만 보고 답한다
    fn air_rec(r: &mut Rec, ap: &mut FakeAp, seen: &mut usize, m4: &mut bool, up: &mut Vec<Vec<u8>>) {
        air_bus(&mut r.fb, ap, seen, m4, up)
    }

    /// 한 장치 번호로 켜기 → 스캔 → 접속(4-way) → 데이터 위·아래 → 끊기를 두 쪽에서 같은 걸음으로 돌리고 단계마다 기록을 견준다
    fn compare_one(dev: u16, api: &'static drvabi::DrvApi) {
        let (hw, rf) = fake_regs(dev);
        let g3 = c::is_gen3(hw);
        let data = data_files(g3);
        let files = drv_files(&data);
        // 붙박이
        let ra = Box::into_raw(Rec::new(dev, hw, rf));
        let wchip = wifi::iwl::find_chip(VENDOR, dev).expect("붙박이 칩 표");
        let mut la = wifi::dev::WifiLink::new(wifi::iwl::Iwl::new(Builtin(ra), builtin_files(wchip, &data), wchip), 0x5EED);
        // 블록 (호스트 함수 표 → 함수 표 v1 → BlockDev)
        let rb = Box::into_raw(Rec::new(dev, hw, rf));
        let host = Box::new(host_api(rb));
        let mut bd = drvmgr::wifi::BlockDev::new(api, "blk");
        assert_eq!(bd.open(&*host, &files), 0, "open");
        // SAFETY: 두 상자는 이 함수 끝에서 푼다
        let (a, b) = unsafe { (&mut *ra, &mut *rb) };
        assert!(b.fb.log.iter().any(|l| l.starts_with(&std::format!("IWLBLK.open res=ok dev=8086:{dev:04x}"))), "{:?}", b.fb.log);
        b.tr.clear();
        b.fb.log.clear();
        let mut lb = wifi::dev::WifiLink::new(bd, 0x5EED);
        // 1) 켜기 (부팅 때 메인 코어의 `start`)
        assert_eq!(la.dev.start(), wifi::dev::DevState::Ready, "붙박이 켜기 {:?}", a.fb.log);
        assert_eq!(lb.dev.start(), wifi::dev::DevState::Ready, "블록 켜기 {:?}", b.fb.log);
        same_trace("켜기", &a.tr, &b.tr, &a.fb.log);
        assert_eq!(a.fb.log, b.fb.log);
        assert_eq!(wifi::dev::WifiDev::mac(&lb.dev), MAC);
        assert!(a.tr.len() > 300, "켜기 기록이 너무 짧음 {}", a.tr.len());
        let n_start = a.tr.len();
        // 2) 스캔 (칩만)
        assert!(wifi::dev::WifiDev::scan_start(&mut la.dev) && wifi::dev::WifiDev::scan_start(&mut lb.dev));
        for t in 1..200u32 {
            a.fb.adv(1);
            b.fb.adv(1);
            wifi::dev::WifiDev::poll(&mut la.dev, t);
            wifi::dev::WifiDev::poll(&mut lb.dev, t);
            if !wifi::dev::WifiDev::scanning(&la.dev) && !wifi::dev::WifiDev::scanning(&lb.dev) {
                break;
            }
        }
        same_trace("스캔", &a.tr, &b.tr, &a.fb.log);
        let aps = |d: &dyn wifi::dev::WifiDev| d.aps().iter().map(|x| (x.ssid, x.bssid, x.chan, x.rssi, x.sec)).collect::<Vec<_>>();
        assert_eq!(aps(&la.dev), aps(&lb.dev));
        assert_eq!(aps(&lb.dev).len(), 1);
        let n_scan = a.tr.len();
        assert!(n_scan > n_start);
        // 3) 접속 (WifiLink: 스캔 → 인증·결합 → 4-way)
        let (_, mut apa) = setup(b"correct horse", b"correct horse");
        let (_, mut apb) = setup(b"correct horse", b"correct horse");
        for ap in [&mut apa, &mut apb] {
            ap.aa = BSSID;
            ap.spa = MAC;
        }
        assert!(la.connect(b"HomeAP", b"correct horse") && lb.connect(b"HomeAP", b"correct horse"));
        let (mut sa, mut sb, mut ma, mut mb) = (0, 0, false, false);
        let (mut ua, mut ub) = (Vec::new(), Vec::new());
        let mut t = 1000u32;
        while t < 61_000 && (la.state() != wifi::dev::LinkState::Connected || lb.state() != wifi::dev::LinkState::Connected) {
            t += 1;
            a.fb.adv(1);
            b.fb.adv(1);
            la.step(t);
            lb.step(t);
            air_rec(a, &mut apa, &mut sa, &mut ma, &mut ua);
            air_rec(b, &mut apb, &mut sb, &mut mb, &mut ub);
        }
        assert_eq!((la.state(), lb.state()), (wifi::dev::LinkState::Connected, wifi::dev::LinkState::Connected), "t={t} {:?}", b.fb.log.iter().rev().take(6).collect::<Vec<_>>());
        assert!(ma && mb);
        same_trace("접속", &a.tr, &b.tr, &a.fb.log);
        // 4) 데이터: 위로 하나, 아래로 하나 (CCMP)
        let mut eth = std::vec![0u8; 14];
        eth[..6].copy_from_slice(&[0xFF; 6]);
        eth[6..12].copy_from_slice(&MAC);
        eth[12..14].copy_from_slice(&[0x08, 0x06]);
        eth.extend_from_slice(&[7u8; 28]);
        assert!(la.tx(&eth) && lb.tx(&eth));
        air_rec(a, &mut apa, &mut sa, &mut ma, &mut ua);
        air_rec(b, &mut apb, &mut sb, &mut mb, &mut ub);
        assert_eq!((ua.len(), ub.len()), (1, 1));
        assert_eq!(ua, ub);
        let mut down = Vec::new();
        for (r, ap) in [(&mut *a, &apa), (&mut *b, &apb)] {
            let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
            let k = Aes128::new(&tk);
            let mut h = std::vec![0u8; 24];
            h[0] = 0x08;
            h[1] = 0x42;
            h[4..10].copy_from_slice(&MAC);
            h[10..16].copy_from_slice(&BSSID);
            h[16..22].copy_from_slice(&[0x66; 6]);
            let mut pt = std::vec![0xAA, 0xAA, 3, 0, 0, 0, 8, 0];
            pt.extend_from_slice(&[0x45, 0, 0, 20, 1, 2, 3, 4]);
            let mut enc = std::vec![0u8; pt.len() + 16];
            let n = wpa::ccmp_encrypt(&k, &h, &[1, 0, 0, 0, 0, 0], 0, &pt, &mut enc);
            h.extend_from_slice(&enc[..n]);
            r.fb.inject_frame(&h, 6, 40);
            down.push(h);
        }
        for _ in 0..3 {
            t += 1;
            a.fb.adv(1);
            b.fb.adv(1);
            la.step(t);
            lb.step(t);
        }
        let (mut ba, mut bb) = ([0u8; 1600], [0u8; 1600]);
        let (na, nb) = (la.rx(&mut ba), lb.rx(&mut bb));
        assert_eq!(na, 14 + 8);
        assert_eq!(ba[..na], bb[..nb]);
        same_trace("데이터", &a.tr, &b.tr, &a.fb.log);
        // 5) 끊기 → 정리 명령
        la.disconnect();
        lb.disconnect();
        for _ in 0..30 {
            t += 1;
            a.fb.adv(1);
            b.fb.adv(1);
            la.step(t);
            lb.step(t);
        }
        same_trace("끊기", &a.tr, &b.tr, &a.fb.log);
        assert_eq!(a.fb.cmd_ids(), b.fb.cmd_ids());
        assert_eq!(a.fb.log, b.fb.log);
        // 6) 끄기
        la.dev.power_off();
        lb.dev.power_off();
        same_trace("끄기", &a.tr, &b.tr, &a.fb.log);
        drop((la, lb, host));
        // SAFETY: 위에서 만든 두 상자를 한 번 푼다 (이제 아무도 안 씀)
        unsafe {
            drop(Box::from_raw(ra));
            drop(Box::from_raw(rb));
        }
    }

    #[test]
    fn block_matches_builtin_bus_trace_for_every_id() {
        let _g = blk_lock();
        // SAFETY: 진입점이 준 표 주소 (정적 값)
        let api: &'static drvabi::DrvApi = unsafe { &*(abi::entry(ENTRY_MAGIC, u64::from(ABI_V1)) as *const drvabi::DrvApi) };
        for id in IDS {
            compare_one(id.device, api);
        }
    }

    #[cfg(windows)]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, kind: u32, prot: u32) -> *mut core::ffi::c_void;
    }

    /// 빌드한 진짜 .DRV (tools\build_drv.ps1 의 산출물)를 관리자의 PE 적재기(`drvmgr::load`)로 올려, 같은 비교를 한다 (파일이 없으면 건너뜀)
    #[cfg(windows)]
    #[test]
    fn built_drv_file_matches_builtin_if_present() {
        let blk = env!("CARGO_PKG_NAME").trim_start_matches("drv-").trim_end_matches("-v1").to_ascii_uppercase();
        let p = std::format!("{}/../../../무선랜에 관한 모든것/블록/WIFI/{blk}/{blk}_v1.DRV", env!("CARGO_MANIFEST_DIR"));
        let Ok(img) = std::fs::read(&p) else {
            std::eprintln!("{p} 없음 - 건너뜀");
            return;
        };
        let img: &'static [u8] = Box::leak(img.into_boxed_slice());
        let info = drvmgr::pe::parse(img).expect("PE");
        // SAFETY: MEM_COMMIT|MEM_RESERVE, PAGE_EXECUTE_READWRITE — 시험 끝까지 풀지 않음
        let mem = unsafe {
            let m = VirtualAlloc(core::ptr::null_mut(), info.image_size, 0x3000, 0x40).cast::<u8>();
            assert!(!m.is_null());
            core::slice::from_raw_parts_mut(m, info.image_size)
        };
        // SAFETY: 방금 받은 실행 메모리, 우리가 빌드한 파일
        let l = unsafe { drvmgr::load::load(img, mem, CLASS_WIFI) }.expect("load");
        assert_eq!((l.abi, l.class, l.name), (ABI_V1, CLASS_WIFI, abi::NAME));
        assert_eq!(l.ids, &IDS[..]);
        assert_eq!((l.api.bar, l.api.dma_below_4g, l.api.bar_uc_bytes, l.api.dma_bytes, l.api.drv_version), (0, 1, 0x4000, DMA_NEED as u64, 1));
        std::eprintln!("{blk}_v1.DRV: image {} bytes, {} relocations", l.image_size, l.relocs);
        for id in IDS {
            compare_one(id.device, l.api);
        }
    }

    #[test]
    fn block_table_matches_v1_promise() {
        assert_eq!(abi::entry(0, u64::from(ABI_V1)), 0, "펌웨어가 실수로 실행");
        assert_eq!(abi::entry(ENTRY_MAGIC, 0), 0, "판 0 호스트");
        let p = abi::entry(ENTRY_MAGIC, u64::from(ABI_V1));
        assert_eq!(p, &abi::TABLE.0 as *const drvabi::DrvApi as usize);
        let t = &abi::TABLE.0;
        assert_eq!((t.magic, t.abi_version, t.size as usize, t.class, t.drv_version), (DRV_MAGIC, ABI_V1, core::mem::size_of::<drvabi::DrvApi>(), CLASS_WIFI, 1));
        // SAFETY: 이미지 안 상수
        let (name, ids) = unsafe { (core::str::from_utf8(core::slice::from_raw_parts(t.name, t.name_len)).unwrap(), core::slice::from_raw_parts(t.ids, t.ids_len)) };
        assert_eq!(name, abi::NAME);
        assert_eq!(ids, &IDS[..]);
        // 붙박이 `wifisvc` 와 같은 자원: BAR0, UC 0x4000, DMA 4 MiB 4 GiB 아래
        assert_eq!((t.bar, t.dma_below_4g, t.bar_uc_bytes, t.dma_bytes), (0, 1, 0x4000, DMA_NEED as u64));
        assert_eq!(DMA_NEED, wifi::iwl::DMA_NEED);
        assert!(t.reserved.iter().all(|x| *x == 0));
        assert!(DATA.len() <= MAX_FILES);
        for id in IDS {
            let c = find_chip(id.vendor, id.device).expect("칩 표");
            assert_eq!(c.label, abi::NAME, "{:04x}", id.device);
            assert!(!c.kind.gen1());
            // 첫 펌웨어 칸(보통 칩)은 Data= 에 있어야 한다, PNVM 도 (있는 칩만)
            assert!(abi::data_index(c.fw_files[0]).is_some(), "{} 이 Data= 에 없음", c.fw_files[0]);
            assert_eq!(c.pnvm_files[0].is_empty(), abi::data_index(c.pnvm_files[0]).is_none(), "{}", c.pnvm_files[0]);
        }
        assert!(DATA.iter().any(|d| d.starts_with("LICENCE")), "허가 글");
    }

    /// block.psd1 의 한 칸 (`Key = '...'` 또는 `@('a', 'b')`)
    fn psd1(key: &str) -> Vec<std::string::String> {
        let t = include_str!("../block.psd1");
        let l = t.lines().map(str::trim).find(|l| l.starts_with(key) && l[key.len()..].trim_start().starts_with('=')).unwrap_or_else(|| panic!("{key} 없음"));
        let v = l.split_once('=').unwrap().1;
        v.split(['\'', ',']).map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('@') && *s != ")" && *s != "@(").map(std::string::String::from).collect()
    }

    #[test]
    fn block_psd1_matches_table() {
        let ids: Vec<PciId> = psd1("Ids")
            .iter()
            .map(|s| {
                let (v, d) = s.split_once(':').unwrap();
                PciId { vendor: u16::from_str_radix(v, 16).unwrap(), device: u16::from_str_radix(d, 16).unwrap() }
            })
            .collect();
        assert_eq!(ids, IDS.to_vec(), "Ids=");
        assert_eq!(psd1("Data"), DATA.iter().map(|s| std::string::String::from(*s)).collect::<Vec<_>>(), "Data=");
        assert_eq!(psd1("Class"), ["WIFI"]);
        assert_eq!(psd1("Protected"), ["0"]);
        assert!(drvmgr::ini::parse(std::format!("[Block]\nName=X\nClass=WIFI\nIds={}\nData={}\n", psd1("Ids").join(","), DATA.join(",")).as_bytes()).is_some_and(|b| IDS.iter().all(|i| b.serves(i.vendor, i.device)) && b.ids_ignored == 0 && b.data().len() == DATA.len()));
    }

    #[test]
    fn block_open_refuses_other_devices_and_maps_files() {
        let _g = blk_lock();
        let data = data_files(true);
        let files = drv_files(&data);
        // 이 블록이 맡지 않는 인텔 장치 (AC 3165·다른 블록 번호) → -2, 호스트가 붙박이로
        for other in [0x3165u16, 0x2723, 0x02F0, 0x2725, 0x7E40, 0x51F0] {
            if IDS.iter().any(|i| i.device == other) {
                continue;
            }
            let r = Box::into_raw(Rec::new(other, HW_REV_CC, RF_HR));
            let host = host_api(r);
            assert_eq!((abi::TABLE.0.open)(&host, &files), -2, "{other:04x}");
            // SAFETY: 위 상자
            unsafe { drop(Box::from_raw(r)) };
        }
        // 널 → -1, DMA 모자람은 가짜 칩이 4 MiB 라 없음
        let r = Box::into_raw(Rec::new(IDS[0].device, HW_REV_CC, RF_HR));
        let host = host_api(r);
        assert_eq!((abi::TABLE.0.open)(&host, core::ptr::null()), -1);
        assert_eq!((abi::TABLE.0.open)(core::ptr::null(), &files), -1);
        // 칸 나누기: 칩 표 이름의 끝 이름이 Data= 에서 같은 칸으로
        for id in IDS {
            let c = find_chip(id.vendor, id.device).unwrap();
            let f = abi::files_for(c, &files);
            for (i, p) in c.fw_files.iter().enumerate() {
                assert_eq!(f.fw[i].is_empty(), abi::data_index(p).is_none(), "{p}");
            }
            for (i, p) in c.pnvm_files.iter().enumerate() {
                assert_eq!(f.pnvm[i].is_empty(), abi::data_index(p).is_none(), "{p}");
            }
        }
        // SAFETY: 위 상자
        unsafe { drop(Box::from_raw(r)) };
    }

    /// 실제 펌웨어 파일(있으면): Data= 의 ucode·pnvm 이 파싱되고 4 MiB DMA 에 들어간다
    #[test]
    fn real_data_files_parse_if_present() {
        for n in DATA {
            let Some(f) = real_file(n) else { continue };
            if n.ends_with(".ucode") {
                let im = fw::parse(&f).unwrap_or_else(|e| panic!("{n}: {e:?}"));
                assert!(D_FW + im.dma_bytes() < DMA_NEED, "{n}");
                assert!(f.len() <= 2 << 20, "{n}: 관리자의 자료 파일 한도 2 MiB");
            }
        }
    }
}

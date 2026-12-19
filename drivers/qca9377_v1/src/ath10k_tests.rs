// made in Kim.T.W. 수정일 : 2026-12-19
//! ath10k 드라이버 시험: ① C 기준 도구(`tools/wifi_ref/ath10k_ref.c`)가 찍은 WMI-TLV 명령·접속 프레임·HTT 설정 바이트와 한 줄씩 비교 ② 가짜 칩(펌웨어 흉내)으로
//! 리셋 → init_config → BMI → HTC → WMI → HTT → 스캔 → 인증·결합 까지의 링·프레임 흐름. 가짜 칩은 이 드라이버가 이해한 대로만 답하므로 실제 칩과의 일치는 보장하지 못한다.

use super::*;
use crate::dev::KeyInfo;
use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

const REF: &str = include_str!("../testdata/ath10k_ref_expected.txt");

fn hexs(b: &[u8]) -> String {
    use core::fmt::Write;
    let mut s = String::new();
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn refline(name: &str) -> (usize, String) {
    for l in REF.lines() {
        let mut it = l.split(' ');
        if it.next() == Some(name) {
            let n: usize = it.next().unwrap().parse().unwrap();
            return (n, it.next().unwrap_or("").into());
        }
    }
    panic!("기준값에 {name} 없음");
}

const DMA_BASE: u32 = 0x1000_0000;
const DMA_SIZE: usize = 2 * 1024 * 1024;

/// 가짜 칩 + 버스. 레지스터·DMA·타깃 메모리·간단한 펌웨어(BMI → HTC → WMI/HTT)를 흉내 낸다.
pub struct FakeBus {
    regs: HashMap<u32, u32>,
    pub dma: Vec<u8>,
    tmem: HashMap<u32, u8>,
    soc: HashMap<u32, u32>,
    us: u64,
    pub log: Vec<String>,
    cfg: HashMap<u32, u32>,
    woke: bool,
    // 펌웨어 흉내
    /// false 면 칩이 아무 응답도 하지 않음(켜기 실패 시험)
    pub alive: bool,
    htc_mode: bool,
    ce1_rd: u32,
    ce2_rd: u32,
    pub ep_htt: u8,
    pub ep_wmi: u8,
    pub wmi_cmds: Vec<u32>,
    pub lz_bytes: usize,
    pub tx_htt: Vec<Vec<u8>>,
    /// 펌웨어가 관리 프레임 WMI 보내기를 알리는가 (QCA9377 실기 = 아니오)
    pub wmi_mgmt: bool,
    pub htt_mgmt_sent: u32,
    pub ap: [u8; 6],
    pub ap_ssid: &'static [u8],
    pub mac: [u8; 6],
    fw_started: bool,
}

impl FakeBus {
    pub fn new(alive: bool) -> Self {
        let mut cfg = HashMap::new();
        cfg.insert(0, 0x0042_168C);
        cfg.insert(0x2C, 0x0901_17AA);
        cfg.insert(8, 0x0000_0020);
        cfg.insert(4, 0x0010_0002);
        Self {
            regs: HashMap::new(),
            dma: std::vec![0; DMA_SIZE],
            tmem: HashMap::new(),
            soc: HashMap::new(),
            us: 1_000_000,
            log: Vec::new(),
            cfg,
            woke: false,
            alive,
            htc_mode: false,
            ce1_rd: 0,
            ce2_rd: 0,
            ep_htt: 1,
            ep_wmi: 2,
            wmi_cmds: Vec::new(),
            lz_bytes: 0,
            tx_htt: Vec::new(),
            wmi_mgmt: false,
            htt_mgmt_sent: 0,
            ap: [0x10, 0x20, 0x30, 0x40, 0x50, 0x60],
            ap_ssid: b"HomeAP",
            mac: [0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
            fw_started: false,
        }
    }

    fn rg(&self, o: u32) -> u32 {
        *self.regs.get(&o).unwrap_or(&0)
    }
    fn doff(&self, addr: u32) -> usize {
        (addr - DMA_BASE) as usize
    }
    fn dget(&self, off: usize, n: usize) -> Vec<u8> {
        self.dma[off..off + n].to_vec()
    }
    fn tget(&self, a: u32) -> u8 {
        *self.tmem.get(&a).unwrap_or(&0)
    }
    fn tset32(&mut self, a: u32, v: u32) {
        for i in 0..4 {
            self.tmem.insert(a + i, (v >> (8 * i)) as u8);
        }
    }

    /// CE n 의 레지스터 베이스
    fn cebase(n: u32) -> u32 {
        0x34400 + 0x400 * n
    }

    /// CE n 의 목적지 링에서 다음 버퍼 하나를 받아 `data` 를 써 준다(펌웨어 → 호스트)
    fn send_host(&mut self, ce: u32, data: &[u8]) -> bool {
        let b = Self::cebase(ce);
        let (dba, dn) = (self.rg(b + CE_DR_BA), self.rg(b + CE_DR_SIZE));
        if dn == 0 {
            return false;
        }
        let cur = if ce == 1 { self.ce1_rd } else { self.ce2_rd };
        let idx = cur & (dn - 1);
        let wr = self.rg(b + CE_DST_WR) & (dn - 1);
        if idx == wr {
            return false; // 호스트가 올린 버퍼가 없음
        }
        let next = (cur + 1) & (dn - 1);
        if ce == 1 {
            self.ce1_rd = next;
        } else {
            self.ce2_rd = next;
        }
        let d = self.doff(dba) + idx as usize * 8;
        let addr = u32::from_le_bytes(self.dma[d..d + 4].try_into().unwrap());
        let off = self.doff(addr);
        self.dma[off..off + data.len()].copy_from_slice(data);
        self.dma[d + 4..d + 6].copy_from_slice(&(data.len() as u16).to_le_bytes());
        self.regs.insert(b + CE_DRRI, next);
        true
    }

    fn htc_frame(eid: u8, payload: &[u8], trailer: &[u8]) -> Vec<u8> {
        let mut f = std::vec![eid, if trailer.is_empty() { 0 } else { HTC_FLAG_TRAILER }];
        f.extend_from_slice(&((payload.len() + trailer.len()) as u16).to_le_bytes());
        f.push(trailer.len() as u8);
        f.extend_from_slice(&[0, 0, 0]);
        f.extend_from_slice(payload);
        f.extend_from_slice(trailer);
        f
    }

    fn wmi_event(&mut self, id: u32, tlvs: &[u8]) {
        let mut p = id.to_le_bytes().to_vec();
        p.extend_from_slice(tlvs);
        let f = Self::htc_frame(self.ep_wmi, &p, &[1, 4, 0, 1, self.ep_wmi, 1]); // 크레딧 1 돌려줌
        assert!(self.send_host(2, &f), "WMI 수신 버퍼 없음");
    }

    fn tlv(tag: u32, body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u16).to_le_bytes().to_vec();
        v.extend_from_slice(&(tag as u16).to_le_bytes());
        v.extend_from_slice(body);
        v
    }

    fn mgmt_rx(&mut self, frame: &[u8]) {
        let mut hdr = std::vec![0u8; 40];
        hdr[..4].copy_from_slice(&2437u32.to_le_bytes());
        hdr[4..8].copy_from_slice(&55u32.to_le_bytes());
        hdr[16..20].copy_from_slice(&(frame.len() as u32).to_le_bytes());
        let mut t = Self::tlv(TAG_STRUCT_MGMT_RX_HDR, &hdr);
        let mut fb = frame.to_vec();
        while !fb.len().is_multiple_of(4) {
            fb.push(0);
        }
        // ARRAY_BYTE 길이는 프레임 길이(4 배수로 올린 칸 안)
        let mut ab = (frame.len() as u16).to_le_bytes().to_vec();
        ab.extend_from_slice(&(TAG_ARRAY_BYTE as u16).to_le_bytes());
        ab.extend_from_slice(&fb);
        t.extend_from_slice(&ab);
        self.wmi_event(WMI_MGMT_RX_EV, &t);
    }

    fn beacon(&self) -> Vec<u8> {
        let mut fr = std::vec![0u8; 36];
        fr[0] = 0x80;
        fr[10..16].copy_from_slice(&self.ap);
        fr[16..22].copy_from_slice(&self.ap);
        fr[34] = 0x11;
        fr[35] = 0x04;
        fr.extend_from_slice(&[0, self.ap_ssid.len() as u8]);
        fr.extend_from_slice(self.ap_ssid);
        fr.extend_from_slice(&[3, 1, 6]);
        fr.extend_from_slice(&[48, 20, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 2, 0, 0]);
        fr
    }

    fn on_wmi_cmd(&mut self, p: &[u8]) {
        let id = u32::from_le_bytes(p[..4].try_into().unwrap());
        self.wmi_cmds.push(id);
        match id {
            WMI_INIT_CMDID => {
                let mut ready = std::vec![0u8; 36];
                ready[24..30].copy_from_slice(&self.mac);
                let t = Self::tlv(TAG_STRUCT_READY, &ready);
                self.wmi_event(WMI_READY_EV, &t);
            }
            WMI_START_SCAN_CMDID => {
                let mut se = std::vec![0u8; 24];
                se[..4].copy_from_slice(&1u32.to_le_bytes());
                let t = Self::tlv(TAG_STRUCT_SCAN_EVENT, &se);
                self.wmi_event(WMI_SCAN_EV, &t);
                let b = self.beacon();
                self.mgmt_rx(&b);
                se[..4].copy_from_slice(&2u32.to_le_bytes());
                let t = Self::tlv(TAG_STRUCT_SCAN_EVENT, &se);
                self.wmi_event(WMI_SCAN_EV, &t);
            }
            WMI_VDEV_START_CMDID => self.wmi_event(0x5001, &Self::tlv(0x5A, &[0; 8])),
            WMI_MGMT_TX_SEND_CMDID => {
                // TLV(28): vdev, desc_id, freq, paddr, paddr_hi, frame_len, buf_len — 전체 프레임은 paddr 에서
                let paddr = u32::from_le_bytes(p[4 + 4 + 12..4 + 4 + 16].try_into().unwrap());
                let len = u32::from_le_bytes(p[4 + 4 + 20..4 + 4 + 24].try_into().unwrap()) as usize;
                let off = self.doff(paddr);
                let f = self.dget(off, len);
                self.ap_reply(&f);
            }
            _ => {}
        }
    }

    /// 가짜 공유기: 인증·결합 요청에 성공 응답
    fn ap_reply(&mut self, f: &[u8]) {
        let mut resp = std::vec![0u8; 24];
        resp[4..10].copy_from_slice(&f[10..16]); // 우리에게
        resp[10..16].copy_from_slice(&self.ap);
        resp[16..22].copy_from_slice(&self.ap);
        if f[0] == 0xB0 {
            resp[0] = 0xB0;
            resp.extend_from_slice(&[0, 0, 2, 0, 0, 0]); // 알고리즘 0, 순번 2, 상태 0
        } else if f[0] == 0x00 {
            resp[0] = 0x10;
            resp.extend_from_slice(&[0x31, 0x04, 0, 0, 5, 0xC0]); // 능력, 상태 0, AID 5
        } else {
            return;
        }
        self.mgmt_rx(&resp);
    }

    /// CE0 소스 링에 새 디스크립터가 올라왔다(SR_WR 쓰기)
    fn on_ce0(&mut self, new_wr: u32) {
        if !self.alive {
            return;
        }
        let b = Self::cebase(0);
        let (sba, sn) = (self.rg(b + CE_SR_BA), self.rg(b + CE_SR_SIZE));
        let mut rd = self.rg(b + CE_SRRI);
        while rd != new_wr {
            let d = self.doff(sba) + rd as usize * 8;
            let addr = u32::from_le_bytes(self.dma[d..d + 4].try_into().unwrap());
            let n = u16::from_le_bytes(self.dma[d + 4..d + 6].try_into().unwrap()) as usize;
            let msg = self.dget(self.doff(addr), n);
            if self.htc_mode {
                self.on_htc(&msg);
            } else {
                self.on_bmi(&msg);
            }
            rd = (rd + 1) & (sn - 1);
        }
        self.regs.insert(b + CE_SRRI, new_wr);
    }

    fn on_bmi(&mut self, m: &[u8]) {
        let id = u32::from_le_bytes(m[..4].try_into().unwrap());
        let w = |i: usize| u32::from_le_bytes(m[i..i + 4].try_into().unwrap());
        match id {
            BMI_GET_TARGET_INFO => {
                let mut r = 12u32.to_le_bytes().to_vec();
                r.extend_from_slice(&0x0500_0000u32.to_le_bytes());
                r.extend_from_slice(&5u32.to_le_bytes());
                assert!(self.send_host(1, &r));
            }
            BMI_READ_MEMORY => {
                let (a, n) = (w(4), w(8) as usize);
                let r: Vec<u8> = (0..n as u32).map(|i| self.tget(a + i)).collect();
                assert!(self.send_host(1, &r));
            }
            BMI_WRITE_MEMORY => {
                let (a, n) = (w(4), w(8) as usize);
                for i in 0..n {
                    self.tmem.insert(a + i as u32, m[12 + i]);
                }
            }
            BMI_READ_SOC_REGISTER => {
                let v = *self.soc.get(&w(4)).unwrap_or(&0);
                assert!(self.send_host(1, &v.to_le_bytes()));
            }
            BMI_WRITE_SOC_REGISTER => {
                self.soc.insert(w(4), w(8));
            }
            BMI_EXECUTE => assert!(self.send_host(1, &0u32.to_le_bytes())),
            BMI_LZ_STREAM_START => {}
            BMI_LZ_DATA => self.lz_bytes += w(4) as usize,
            BMI_DONE => {
                self.htc_mode = true;
                self.fw_started = true;
                // HTC READY: msg(2)=1, credits(2), credit_size(2), max_endpoints(1)
                let mut r = std::vec![1u8, 0, 8, 0, 0, 2, 4];
                r.extend_from_slice(&[0; 1]);
                let f = Self::htc_frame(0, &r, &[]);
                assert!(self.send_host(1, &f));
            }
            _ => panic!("모르는 BMI 명령 {id}"),
        }
    }

    fn on_htc(&mut self, f: &[u8]) {
        let (eid, len) = (f[0], u16::from_le_bytes([f[2], f[3]]) as usize);
        let p = &f[8..8 + len];
        if eid == 0 {
            match p[0] {
                2 => {
                    // CONNECT_SERVICE: svc(2) flags(2)
                    let svc = u16::from_le_bytes([p[2], p[3]]);
                    let e = if svc == SVC_HTT_DATA { self.ep_htt } else { self.ep_wmi };
                    let r = std::vec![3u8, 0, p[2], p[3], 0, e, 0, 8];
                    assert!(self.send_host(1, &Self::htc_frame(0, &r, &[])));
                }
                5 => {
                    // SETUP_COMPLETE_EX → 서비스 준비 이벤트
                    let mut t = Self::tlv(TAG_STRUCT_SERVICE_READY, &[0x78, 0x56, 0x34, 0x12, 0, 0, 0, 1]);
                    // 실제 펌웨어처럼 낱말 16 개: 64 이상은 낱말 0 의 위 비트 (76 → 비트 16, 65 → 비트 5)
                    let mut bm = std::vec![0u8; 64];
                    let mgmt = if self.wmi_mgmt { 1u32 << 16 } else { 0 };
                    bm[..4].copy_from_slice(&(mgmt | 1 << 5).to_le_bytes());
                    t.extend_from_slice(&Self::tlv(TAG_ARRAY_UINT32, &bm));
                    self.wmi_event(WMI_SERVICE_READY_EV, &t);
                }
                _ => {}
            }
        }
    }

    /// CE3(WMI)·CE4(HTT) 송신
    fn on_tx_ce(&mut self, ce: u32, new_wr: u32) {
        if !self.alive || !self.htc_mode {
            return;
        }
        let b = Self::cebase(ce);
        let (sba, sn) = (self.rg(b + CE_SR_BA), self.rg(b + CE_SR_SIZE));
        let mut rd = self.rg(b + CE_SRRI);
        let mut whole: Vec<u8> = Vec::new();
        while rd != new_wr {
            let d = self.doff(sba) + rd as usize * 8;
            let addr = u32::from_le_bytes(self.dma[d..d + 4].try_into().unwrap());
            let n = u16::from_le_bytes(self.dma[d + 4..d + 6].try_into().unwrap()) as usize;
            let flags = u16::from_le_bytes(self.dma[d + 6..d + 8].try_into().unwrap());
            whole.extend_from_slice(&self.dget(self.doff(addr), n));
            rd = (rd + 1) & (sn - 1);
            if flags & 1 == 0 {
                let f = std::mem::take(&mut whole);
                if ce == 3 {
                    let len = u16::from_le_bytes([f[2], f[3]]) as usize;
                    let p = f[8..8 + len].to_vec();
                    self.on_wmi_cmd(&p);
                    // 펌웨어가 명령을 처리하면 크레딧 하나를 돌려준다(빈 HTC 프레임의 트레일러)
                    let ep = self.ep_wmi;
                    let _ = self.send_host(1, &Self::htc_frame(0, &[], &[1, 4, 0, 1, ep, 1]));
                } else {
                    let len = u16::from_le_bytes([f[2], f[3]]) as usize;
                    let p = f[8..8 + len].to_vec();
                    self.on_htt(&p);
                }
            }
        }
        self.regs.insert(b + CE_SRRI, new_wr);
    }

    fn on_htt(&mut self, p: &[u8]) {
        match p[0] {
            HTT_H2T_VERSION_REQ => {
                let f = Self::htc_frame(self.ep_htt, &[HTT_T2H_VERSION_CONF, 3, 2, 0], &[]);
                assert!(self.send_host(1, &f));
            }
            HTT_H2T_RX_RING_CFG => {}
            HTT_H2T_AGGR_CFG => {}
            HTT_H2T_TX_FRM => {
                self.tx_htt.push(p.to_vec());
                if p[1] >> 5 == HTT_TXMODE_MGMT {
                    let len = usize::from(u16::from_le_bytes([p[4], p[5]]));
                    let pa = u32::from_le_bytes(p[8..12].try_into().unwrap());
                    let f = self.dget(self.doff(pa), len);
                    self.htt_mgmt_sent += 1;
                    self.ap_reply(&f);
                }
            }
            t => panic!("모르는 HTT 명령 {t}"),
        }
    }

    /// 호스트 링의 `slot` 번 버퍼에 수신 서술자 + 프레임을 써 넣고 HTT 수신 표시(RX_IN_ORD_PADDR_IND)를 CE1 로 보낸다(데이터 수신 시험)
    pub fn inject_rx(&mut self, bufs_off: usize, slot: usize, frame: &[u8], ep_htt: u8) {
        let off = bufs_off + slot * HTT_RX_BUF_SZ as usize + HTT_RX_DESC_BYTES;
        self.dma[off..off + frame.len()].copy_from_slice(frame);
        let pa = DMA_BASE + (bufs_off + slot * HTT_RX_BUF_SZ as usize) as u32;
        let mut m = std::vec![HTT_T2H_RX_IN_ORD_PADDR_IND, 0, 1, 0, 0, 0, 1, 0];
        m.extend_from_slice(&pa.to_le_bytes());
        m.extend_from_slice(&(frame.len() as u16).to_le_bytes());
        m.extend_from_slice(&[0, 0]);
        assert!(self.send_host(1, &Self::htc_frame(ep_htt, &m, &[])));
    }
}

impl LogSink for FakeBus {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.log.push(std::format!("{a}"));
    }
}

impl Bus for FakeBus {
    fn r32(&mut self, off: u32) -> u32 {
        match off {
            A_RTC_STATE => {
                if self.woke {
                    0x15B
                } else {
                    0x159
                }
            }
            A_FW_IND => {
                if !self.alive {
                    0
                } else {
                    self.rg(A_FW_IND)
                }
            }
            _ => self.rg(off),
        }
    }

    fn w32(&mut self, off: u32, v: u32) {
        self.regs.insert(off, v);
        if off == A_SOC_WAKE {
            self.woke = v == 1;
        }
        // 웜 리셋: FW_IND 를 0 으로 쓰고 CPU 리셋 비트를 켜면 부트 ROM 이 2 를 올림
        if off == A_RTC_SOC && v & 0x40 != 0 {
            self.regs.insert(A_FW_IND, FW_IND_INITIALIZED);
        }
        for n in 0..8u32 {
            let b = Self::cebase(n);
            if off == b + CE_SR_WR {
                match n {
                    0 => self.on_ce0(v),
                    3 | 4 => self.on_tx_ce(n, v),
                    7 if self.alive => self.diag7(v),
                    _ => {}
                }
            }
        }
    }

    fn cfg_read(&mut self, off: u32) -> u32 {
        *self.cfg.get(&off).unwrap_or(&0)
    }
    fn cfg_write(&mut self, off: u32, v: u32) {
        self.cfg.insert(off, v);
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
        DMA_SIZE
    }
    fn ms(&mut self) -> u32 {
        self.us += 10;
        (self.us / 1000) as u32
    }
    fn delay_us(&mut self, us: u32) {
        self.us += u64::from(us);
    }
    fn inb(&mut self, port: u16) -> u8 {
        if port == 0x66 { 0x01 } else { 0 }
    }
    fn outb(&mut self, _port: u16, _v: u8) {}
}

impl FakeBus {
    /// 진단 CE(CE7): 소스 = 타깃 주소(읽기) 또는 호스트 버퍼(쓰기)
    fn diag7(&mut self, new_wr: u32) {
        let b = Self::cebase(7);
        let (sba, sn) = (self.rg(b + CE_SR_BA), self.rg(b + CE_SR_SIZE));
        let (dba, dn) = (self.rg(b + CE_DR_BA), self.rg(b + CE_DR_SIZE));
        let rd = self.rg(b + CE_SRRI);
        let s = self.doff(sba) + rd as usize * 8;
        let saddr = u32::from_le_bytes(self.dma[s..s + 4].try_into().unwrap());
        let n = u16::from_le_bytes(self.dma[s + 4..s + 6].try_into().unwrap()) as usize;
        let didx = (self.rg(b + CE_DST_WR).wrapping_sub(1)) & (dn - 1);
        let d = self.doff(dba) + didx as usize * 8;
        let daddr = u32::from_le_bytes(self.dma[d..d + 4].try_into().unwrap());
        if saddr >= DMA_BASE {
            // 호스트 → 타깃: 목적지 = CE 주소(하위 20 비트가 타깃 주소 오프셋: 0x400800 대는 0x40_0800 & 0xFFFFF)
            let data = self.dget(self.doff(saddr), n);
            let ta = 0x0040_0000 | (daddr & 0xF_FFFF);
            for (i, x) in data.iter().enumerate() {
                self.tmem.insert(ta + i as u32, *x);
            }
        } else {
            let ta = 0x0040_0000 | (saddr & 0xF_FFFF);
            let data: Vec<u8> = (0..n as u32).map(|i| self.tget(ta + i)).collect();
            // 호스트 인터페이스(0x400800) 의 interconnect 칸에 가짜 pcie_state 가 들어 있도록 미리 채워 둠
            let off = self.doff(daddr);
            self.dma[off..off + n].copy_from_slice(&data);
        }
        self.dma[d + 4..d + 6].copy_from_slice(&(n as u16).to_le_bytes());
        self.regs.insert(b + CE_SRRI, new_wr & (sn - 1));
    }
}

fn new_driver<'a>(bus: FakeBus, files: Files<'a>) -> Ath10k<'a, FakeBus> {
    let mut a = Ath10k::new(bus, files);
    // 가짜 칩 메모리: hi_interconnect_state → pcie_state(0x401000) → pipe_cfg(0x402000)·svc_map(0x403000)
    a.bus.tset32(hi(HI_INTERCONNECT), 0x0040_1000);
    a.bus.tset32(0x0040_1000, 0x0040_2000);
    a.bus.tset32(0x0040_1004, 0x0040_3000);
    a.bus.tset32(hi(HI_BOARD_DATA), 0x0040_5000);
    a
}

/// 합성 펌웨어 파일(본체 4 바이트 + OTP 5 바이트)과 보드 파일
fn blobs() -> (Vec<u8>, Vec<u8>) {
    let mut fw = std::vec![0u8; 12];
    fw[..10].copy_from_slice(b"QCA-ATH10K");
    fw.extend_from_slice(&3u32.to_le_bytes());
    fw.extend_from_slice(&(1000u32).to_le_bytes());
    fw.extend_from_slice(&std::vec![0xA5; 1000]);
    fw.extend_from_slice(&4u32.to_le_bytes());
    fw.extend_from_slice(&5u32.to_le_bytes());
    fw.extend_from_slice(b"OTP12\0\0\0");
    let mut b2 = std::vec![0u8; 20];
    b2[..16].copy_from_slice(b"QCA-ATH10K-BOARD");
    let name = b"bus=pci,vendor=168c,device=0042,subsystem-vendor=17aa,subsystem-device=0901";
    let mut inner = Vec::new();
    inner.extend_from_slice(&0u32.to_le_bytes());
    inner.extend_from_slice(&(name.len() as u32).to_le_bytes());
    inner.extend_from_slice(name);
    while inner.len() % 4 != 0 {
        inner.push(0);
    }
    inner.extend_from_slice(&1u32.to_le_bytes());
    inner.extend_from_slice(&8u32.to_le_bytes());
    inner.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    b2.extend_from_slice(&0u32.to_le_bytes());
    b2.extend_from_slice(&(inner.len() as u32).to_le_bytes());
    b2.extend_from_slice(&inner);
    (fw, b2)
}

#[test]
fn wmi_commands_match_c_reference() {
    let mut a = new_driver(FakeBus::new(true), Files { fw: &[], board2: &[] });
    a.wmi_credits = 0;
    a.bus.alive = false; // 보내기가 크레딧 없음(-9)으로 끝나고 명령 바이트만 남는다
    let chk = |a: &Ath10k<'_, FakeBus>, name: &str| {
        let (n, h) = refline(name);
        assert_eq!(a.wmi_len(), n, "{name} 길이");
        assert_eq!(hexs(a.wmi_bytes()), h, "{name} 바이트");
    };
    a.mac = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55];
    a.nmr = 0;
    a.svc_n = 0;
    assert_eq!(a.wmi_init(), -9);
    chk(&a, "init0");
    a.nmr = 2;
    a.mr[0] = MemReq { id: 1, unit: 100, info: 2, units: 0 };
    a.mr[1] = MemReq { id: 2, unit: 64, info: 0, units: 10 };
    a.dmaoff = 0;
    a.svc_n = 64;
    a.svc_bmap = [0; 64];
    a.svc_bmap[0] = 1 << 5; // 기능 65 (RX_FULL_REORDER)
    assert_eq!(a.wmi_init(), -9);
    // 호스트 메모리 주소는 실행마다 달라 기준 도구가 0 으로 찍었다 → 같은 칸을 0 으로
    for i in 0..2 {
        put32(&mut a.wmibuf[220 + i * 20 + 8..], 0);
    }
    chk(&a, "init2");
    let (used, _) = refline("init2_dma");
    assert_eq!(a.dmaoff, used,"요청 두 개(34*100 → 3400, 64*10 → 640)가 차지한 호스트 메모리");
    a.nmr = 0;
    a.svc_n = 0;
    const FR: [u16; 5] = [2412, 2437, 2462, 5180, 5825];
    assert_eq!(a.wmi_start_scan(0, 0x30, &FR, 1, 50, 150, 0), -9);
    chk(&a, "scan_a");
    assert_eq!(a.wmi_start_scan(0, 0x1F, &FR[..3], 1, 100, 200, 2), -9);
    chk(&a, "scan_e");
    a.wmi_set_regdomain(0x6C, 0x6C, 0x6C, 0xFF, 0xFF);
    chk(&a, "regdomain");
    a.wmi_scan_chan_list();
    chk(&a, "chanlist");
    a.wmi_vdev_create(0);
    chk(&a, "vdev_create");
    a.wmi_vdev_delete(0);
    chk(&a, "vdev_delete");
    a.wmi_echo(0xABCD_1234);
    chk(&a, "echo");
    a.wmi_pdev_set_param(0x22, 1);
    chk(&a, "pdev_param");
    a.wmi_vdev_start(0, 5785);
    chk(&a, "vdev_start5");
    a.wmi_vdev_start(0, 2437);
    chk(&a, "vdev_start2");
    let bssid = [1, 2, 3, 4, 5, 6];
    a.wmi_peer_create(0, &bssid);
    chk(&a, "peer_create");
    let mut fr = [0u8; 256];
    let n = dot11::build_auth(&mut fr, &bssid, &a.mac);
    let (rn, rh) = refline("auth");
    assert_eq!((n, hexs(&fr[..n])), (rn, rh));
    let ies = [48u8, 14, 1, 0, 0x00, 0x0F, 0xAC, 0x02, 1, 0, 0x00, 0x0F, 0xAC, 0x04, 1, 0];
    let n = dot11::build_assoc(&mut fr, &bssid, &a.mac, b"AB", 0x0431, true, &ies);
    let (rn, rh) = refline("assoc5_tkipgrp");
    assert_eq!((n, hexs(&fr[..n])), (rn, rh));
    let n = dot11::build_assoc(&mut fr, &bssid, &a.mac, b"HomeAP", 0x0421, false, &[]);
    let (rn, rh) = refline("assoc24_default");
    assert_eq!((n, hexs(&fr[..n])), (rn, rh));
    // C 의 mgmt_tx 시험은 직전에 만든 `fr`(결합 요청 프레임)의 앞 30 바이트를 넣었다 → 같은 입력
    a.wmi_mgmt_tx_build(0, &fr[..30], 7, 0x1234);
    let (rn, rh) = refline("mgmt_tx");
    assert_eq!((a.wmi_len(), hexs(a.wmi_bytes())), (rn, rh));
}

#[test]
fn htt_rx_ring_cfg_matches_c_reference() {
    let mut m = [0u8; 48];
    let n = Ath10k::<FakeBus>::htt_build_rx_ring_cfg(&mut m, 0x1000, 0x2000, 63);
    let (rn, rh) = refline("htt_rxring");
    assert_eq!((n, hexs(&m[..n])), (rn, rh));
}

#[test]
fn beacon_and_files_match_c_reference() {
    let mut fr = [0u8; 64];
    fr[0] = 0x80;
    fr[16..22].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
    fr[34] = 0x11;
    fr[35] = 0x04;
    let mut o = 36;
    for b in [0u8, 4, b'T', b'E', b'S', b'T', 3, 1, 6, 48, 2, 1, 0] {
        fr[o] = b;
        o += 1;
    }
    let ap = dot11::parse_beacon(&fr[..o], 2437, -40).unwrap();
    assert_eq!((ap.name(), ap.chan, ap.sec, ap.rssi), ("TEST", 6, dot11::SEC_WPA2, -40)); // C: ssid=TEST chan=6 sec=3 rssi=-40
    let mut a = new_driver(FakeBus::new(true), Files { fw: &[], board2: &[] });
    a.ep_wmi = 2;
    a.wmi_credits = 0;
    a.htc_trailer(&[0x01, 0x04, 0x00, 0x01, 0x02, 0x01, 0xF8, 0x06]);
    assert_eq!(a.wmi_credits, 1);
    a.htc_trailer(&[0x01, 0x06, 0x00, 0x03, 0x02, 0x02, 0x01, 0x05]);
    assert_eq!(a.wmi_credits, 3); // C: "trailer 1 3"
    let (fw, _) = blobs();
    let im = fw_parse(&fw).unwrap();
    assert_eq!((im.fw.len(), im.otp.len()), (1000, 5));
    assert!(fw_parse(&fw[..8]).is_err());
}

#[test]
fn board_name_and_find() {
    let mut nm = [0u8; 96];
    let n = board_name(0x0042_168C, 0x0901_17AA, &mut nm);
    assert_eq!(&nm[..n], b"bus=pci,vendor=168c,device=0042,subsystem-vendor=17aa,subsystem-device=0901");
    let (_, b2) = blobs();
    assert_eq!(board_find(&b2, &nm[..n]).unwrap(), &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(board_find(&b2, b"bus=pci,vendor=168c,device=0042,subsystem-vendor=dead,subsystem-device=beef"), Err(-3));
}

#[test]
fn peer_phy_mode_by_band() {
    assert_eq!((peer_phy(true), peer_phy(false)), (1, 0)); // 11G · 11A
}

#[test]
fn start_fails_cleanly_without_chip() {
    let (fw, b2) = blobs();
    let mut a = new_driver(FakeBus::new(false), Files { fw: &fw, board2: &b2 });
    let st = a.start();
    assert!(matches!(st, DevState::Failed(c) if c >= 3), "{st:?}");
    assert_eq!(a.bus.rg(A_SOC_WAKE), 0, "실패하면 칩 깨우기를 풀어 줌");
    assert!(a.bus.log.iter().any(|l| l.starts_with("ATH.stop")));
    // 이어서 호출해도 멈추지 않는다
    a.poll(0);
    assert!(!a.scan_start());
}

#[test]
fn full_bring_up_scan_assoc_with_fake_firmware() {
    for wmi_mgmt in [false, true] {
        bring_up_scan_assoc(wmi_mgmt);
    }
}

/// 명령의 모양은 리눅스 구조체 그대로여야 한다 — 자리가 틀리면 칩이 키를 못 받아 주소를 못 받는다 (2026-12-08 실기)
fn check_key_and_assoc_layout(a: &mut Ath10k<'_, FakeBus>) {
    let ap = a.tgt.bssid;
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    // 명령 번호(4) + TLV 머리(4) 뒤가 구조체
    assert_eq!(a.wmi_peer_assoc(0, &ap, 5, 0x1011, false), 0);
    let b = a.wmi_bytes().to_vec();
    assert_eq!(word(&b, 4), (0x65 << 16) | 76);
    assert_eq!(b[8..14], ap);
    assert_eq!([word(&b, 16), word(&b, 20), word(&b, 24), word(&b, 28)], [0, 1, 5, 5], "vdev, 새 결합, AID, flags");
    assert_eq!(word(&b, b.len() - 20), (0x66 << 16) | 16, "VHT 속도 집합");
    for (pairwise, idx) in [(true, 0u8), (false, 1)] {
        let k = KeyInfo { pairwise, idx, key: [7; 32], len: 16, peer: if pairwise { ap } else { [0xFF; 6] }, cipher_ccmp: true };
        assert_eq!(a.wmi_install_key(0, &k), 0);
        let b = a.wmi_bytes().to_vec();
        assert_eq!(word(&b, 4), (0x60 << 16) | 92);
        assert_eq!(b[12..18], ap, "그룹 키도 공유기 주소");
        assert_eq!([word(&b, 20), word(&b, 24), word(&b, 28)], [u32::from(idx), u32::from(!pairwise), 4]);
        assert_eq!([word(&b, 88), word(&b, 92), word(&b, 96)], [16, 0, 0], "키 길이, MIC 길이");
        assert_eq!(word(&b, 100), (0x11 << 16) | 16);
        assert_eq!(b[104..], [7; 16]);
    }
}

fn bring_up_scan_assoc(wmi_mgmt: bool) {
    let (fw, b2) = blobs();
    let mut bus = FakeBus::new(true);
    bus.wmi_mgmt = wmi_mgmt;
    let mut a = new_driver(bus, Files { fw: &fw, board2: &b2 });
    let st = a.start();
    for l in &a.bus.log {
        std::println!("{l}");
    }
    assert_eq!(st, DevState::Ready);
    assert_eq!(a.mac(), [0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
    assert_eq!(a.bus.lz_bytes, 1000 + 8, "펌웨어 본체 1000 + OTP 8(올림)");
    assert!(a.bus.wmi_cmds.contains(&WMI_INIT_CMDID) && a.bus.wmi_cmds.contains(&WMI_SCAN_CHAN_LIST_CMDID));
    // 스캔
    assert!(a.scan_start());
    for _ in 0..50 {
        a.poll(0);
        if !a.scanning() {
            break;
        }
    }
    assert!(!a.scanning());
    assert_eq!(a.aps().len(), 1);
    let ap = *a.aps().get(0).unwrap();
    assert_eq!((ap.name(), ap.sec, ap.chan), ("HomeAP", dot11::SEC_WPA2, 6));
    // 접속: 인증·결합까지
    assert!(a.assoc_start(&ap, b"HomeAP"));
    for _ in 0..2000 {
        a.poll(0);
        a.bus.delay_us(1000);
        if a.assoc_state() != AssocState::Working {
            break;
        }
    }
    assert_eq!(a.assoc_state(), AssocState::Done, "{:?}", a.bus.log.iter().rev().take(6).collect::<Vec<_>>());
    assert_eq!(a.aid, 5);
    // 인증·결합 요청 둘이 알린 길로 나갔다
    assert_eq!(a.bus.htt_mgmt_sent, if wmi_mgmt { 0 } else { 2 });
    assert_eq!(a.bus.wmi_cmds.contains(&WMI_MGMT_TX_SEND_CMDID), wmi_mgmt);
    assert!(a.bus.wmi_cmds.contains(&WMI_PEER_ASSOC_CMDID) && a.bus.wmi_cmds.contains(&WMI_VDEV_UP_CMDID));
    check_key_and_assoc_layout(&mut a);
    // 데이터 보내기: CE4 로 두 조각, 장치 쪽이 받은 HTT 명령 머리 확인
    let mut eth = std::vec![0xFFu8; 6];
    eth.extend_from_slice(&a.mac);
    eth.extend_from_slice(&[0x88, 0x8E, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    assert!(a.tx_eth(&eth));
    let cmd = a.bus.tx_htt.last().expect("HTT 명령").clone();
    // 메시지 종류 1, 네이티브 와이파이, 복호 없이(EAPOL), peer 는 "없음"
    assert_eq!((cmd[0], cmd[1]), (1, 0x25));
    assert_eq!(cmd[12..16], [0xFF, 0xFF, 0, 0]);
    // 복사 엔진에는 명령 머리 + 앞쪽(4 의 배수, 최대 52)만
    let flen = usize::from(u16::from_le_bytes([cmd[4], cmd[5]]));
    assert_eq!(cmd.len(), 16 + ((flen.min(50) + 3) & !3));
    // 보내기 완료 알림이 남은 수를 줄인다
    assert_eq!(a.tx_pending, if wmi_mgmt { 1 } else { 3 });
    a.htt_event(&[7, 0, 3, 0, 0, 0, 1, 0, 2, 0]);
    assert_eq!(a.tx_pending, 0);
    // 크레딧이 없으면 잠깐 기다렸다가 포기한다 (오래 붙잡지 않음)
    a.wmi_poll(); // 앞 명령들의 답을 먼저 비움
    let credits = core::mem::replace(&mut a.wmi_credits, 0);
    let t0 = a.bus.ms();
    a.wmi_begin(WMI_PEER_SET_PARAM_CMDID);
    assert_eq!(a.wmi_send(), -9);
    let took = a.bus.ms().wrapping_sub(t0);
    assert!((200..1000).contains(&took), "{took}");
    a.wmi_credits = credits.max(4);
    // 4-way 가 끝나면 peer 인증 표시를 한 번만 보낸다
    let authorized = |a: &Ath10k<'_, FakeBus>| a.bus.wmi_cmds.iter().filter(|&&c| c == WMI_PEER_SET_PARAM_CMDID).count();
    assert_eq!(authorized(&a), 0);
    a.port_open(true);
    a.port_open(true);
    a.poll(0);
    assert_eq!(authorized(&a), 1);
    // 데이터 받기: FromDS 네이티브 와이파이 프레임 → 이더넷 프레임
    let mut native = std::vec![0x08u8, 0x02, 0, 0];
    native.extend_from_slice(&a.mac);
    native.extend_from_slice(&a.bus.ap);
    native.extend_from_slice(&[0xAA; 6]);
    native.extend_from_slice(&[0, 0, 0xAA, 0xAA, 3, 0, 0, 0, 0x08, 0x00]);
    native.extend_from_slice(b"hello");
    let (bufs, ep) = (a.htt_rxbufs, a.bus.ep_htt);
    a.bus.inject_rx(bufs, 0, &native, ep);
    a.poll(0);
    let mut out = [0u8; 1600];
    let n = a.rx_eth(&mut out);
    let mut want = a.mac.to_vec();
    want.extend_from_slice(&[0xAA; 6]);
    want.extend_from_slice(&[0x08, 0x00]);
    want.extend_from_slice(b"hello");
    assert_eq!(&out[..n], &want[..]);
    assert_eq!(a.rx_count, 1);
}

/// 블록 시험 (연결부·붙박이 드라이버와 버스 기록 비교)
#[allow(unsafe_code)] // 시험이 만든 호스트 표·상자를 다룬다
#[path = "block_tests.rs"]
mod block;

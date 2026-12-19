// made in Kim.T.W. 수정일 : 2026-12-19
//! 버스 대조 시험: 같은 가짜 칩 두 개를 놓고
//! - 붙박이 길 = `wifi::mt7921::Mt7921` 을 바로 (X86MSX 의 `Chip::Mt` 와 같음),
//! - 블록 길 = 이 블록의 함수 표([`crate::abi::TABLE`]) → 호스트 함수 표 → 가짜 칩 (X86MSX 의 `Chip::Blk` = `drvmgr::wifi::BlockDev` 와 같음)
//!
//! 으로 켜기·찾기·접속을 똑같이 돌린 뒤 버스 기록(레지스터 읽기·쓰기 값, DMA 읽기·쓰기 자리·길이·내용 지문, 시계, 기다림)이 한 줄도 다르지 않은지 본다.
//! 접속 계층(`wifi::dev::WifiLink`)은 두 길 모두 X86MSX 의 것을 쓴다. 블록 길의 기록 지문은 `testdata/bus_trace_expected.txt` 에도 못 박아 둔다
//! (붙박이 드라이버가 나중에 바뀌어도 이 블록은 그대로여야 한다 — 그때는 붙박이 대조만 빼고 지문 대조는 남긴다).
//! 가짜 칩은 `wifi` 의 `mt7921_tests.rs` 것을 옮겨 기록 칸만 더했다 — 실제 칩과의 일치는 보장하지 못한다.

use std::boxed::Box;
use std::cell::RefCell;
use std::collections::HashMap;
use std::format;
use std::rc::Rc;
use std::string::{String, ToString};
use std::sync::Mutex;
use std::vec::Vec;

use drvabi::{ABI_V1, DRV_MAGIC, DrvApi, DrvFiles, ENTRY_MAGIC, FileRef, HOST_MAGIC, HostApi, MAX_FILES};
use net::Nic;
use wifi::dev::{AssocState, DevState, LinkState, WifiDev, WifiLink};

use crate::abi;
use crate::mt7921::{CHIPS, DMA_NEED, Kind};
use crate::mt7921_mcu as m;
use crate::tests::{FakeAp, setup};
use crate::wpa::{self, Aes128};

/// 블록 함수 표의 드라이버 상태는 하나뿐 — 표를 쓰는 시험은 차례로
static LOCK: Mutex<()> = Mutex::new(());

const DMA_BASE: u32 = 0x2000_0000;
const MAC: [u8; 6] = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];
const BSSID: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
// 드라이버의 링 배치 (`mt7921.rs` 와 같은 값)
const TX_N: u32 = 32;
const FW_N: u32 = 16;
const MCU_N: u32 = 16;
const RXE_N: u32 = 16;
const RXD_N: u32 = 128;
const D_TX0: usize = 0x0000;
const D_FW: usize = 0x1000;
const D_MCU: usize = 0x2000;
const D_RX0: usize = 0x3000;
const D_RX2: usize = 0x4000;
const D_RX4: usize = 0x5000;

/// MCU 명령 기록 (종류, 번호, 내용)
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sent {
    Legacy(u8, Vec<u8>),
    Ce(u8, Vec<u8>),
    Ext(u8, Vec<u8>),
    Uni(u16, Vec<u8>),
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn fnv(h: u64, b: &[u8]) -> u64 {
    b.iter().fold(h, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3))
}

/// 가짜 칩 (레지스터·L1 창·DMA 링·MCU 응답 흉내) + 버스 기록
struct Fake {
    regs: HashMap<u32, u32>,
    chip: HashMap<u32, u32>,
    dma: Vec<u8>,
    us: u64,
    log: Vec<String>,
    lpctl: Vec<u32>,
    fw_state: u32,
    tx_dma: [u32; 18],
    rx_hw: [u32; 6],
    cmds: Vec<Sent>,
    sem_ret: u8,
    tx_frames: Vec<(u32, Vec<u8>)>,
    scan_beacon: Option<(Vec<u8>, u8, u8)>,
    send_done: bool,
    roc_grant: bool,
    tx_free: bool,
    chip_id: u32,
    rx0_n: u32,
    nss: u8,
    mcu_rings: Vec<u32>,
    /// 버스 호출 하나하나
    tr: Vec<String>,
}

impl Fake {
    fn new(kind: Kind) -> Self {
        Self {
            regs: HashMap::new(),
            chip: HashMap::new(),
            dma: std::vec![0; DMA_NEED + 4096],
            us: 0,
            log: Vec::new(),
            lpctl: Vec::new(),
            fw_state: 0,
            tx_dma: [0; 18],
            rx_hw: [0; 6],
            cmds: Vec::new(),
            sem_ret: 2,
            tx_frames: Vec::new(),
            scan_beacon: None,
            send_done: true,
            roc_grant: true,
            tx_free: true,
            chip_id: u32::from(kind.chip_id()),
            rx0_n: if kind == Kind::Mt7902 { 2 * RXE_N } else { RXE_N },
            nss: 2,
            mcu_rings: Vec::new(),
            tr: Vec::new(),
        }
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
                if self.lpctl.last() == Some(&m::LPCR_SET_OWN) { m::LPCR_OWN_SYNC } else { 0 }
            }
            0xe00f0 => self.fw_state,
            _ => self.regs.get(&off).copied().unwrap_or(0),
        }
    }

    fn w32(&mut self, off: u32, v: u32) {
        if (m::HIF_REMAP_BASE_L1..m::HIF_REMAP_BASE_L1 + 0x10000).contains(&off) {
            let a = self.l1_addr(off);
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

    fn addr_of(&self, pa: u32) -> usize {
        (pa - DMA_BASE) as usize
    }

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

    fn event_b32(&mut self, seq: u8, r: u8) {
        let mut p = std::vec![0u8; m::EVT_HDR + 4];
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&(len | (7 << 27)).to_le_bytes());
        p[28] = 1;
        p[29] = seq;
        p[32] = r;
        self.inject(0, &p);
    }

    fn inject_frame(&mut self, f: &[u8], chan: u8, rcpi: u8) {
        let mut p = std::vec![0u8; 32];
        p.extend_from_slice(f);
        let len = p.len() as u32;
        p[0..4].copy_from_slice(&(len | (2 << 27)).to_le_bytes());
        p[4..8].copy_from_slice(&(1u32 << 13).to_le_bytes());
        p[12..16].copy_from_slice(&(u32::from(chan) << 8).to_le_bytes());
        p[28] = rcpi;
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
        assert_eq!(le32(&b[0..]) & 0xffff, b.len() as u32);
        assert_eq!(usize::from(u16::from_le_bytes([b[32], b[33]])), b.len() - 32);
        self.cmds.push(sent.clone());
        let res = [0u8; 8];
        match sent {
            Sent::Legacy(m::CMD_PATCH_SEM_CONTROL, ref d) => {
                let r = if d[0] == 1 { self.sem_ret } else { 3 };
                self.event_b32(seq, r);
            }
            Sent::Legacy(m::CMD_NIC_POWER_CTRL, _) => self.fw_state = 1,
            Sent::Legacy(m::CMD_PATCH_START_REQ | m::CMD_TARGET_ADDRESS_LEN_REQ, _) => self.event(1, seq, 0, &res),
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
                p.extend_from_slice(&[1, 1, 1, 0, self.nss, 0, 0, 0]);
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
                    let mut r = res;
                    r[0] = cid as u8;
                    self.event(1, seq, 0, &r);
                }
            }
        }
    }

    fn tx_kick(&mut self, ring: u32, cpu: u32) {
        let (desc, n) = match ring {
            0 => (D_TX0, TX_N),
            16 => (D_FW, FW_N),
            _ => (D_MCU, MCU_N),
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
                16 => {}
                15 | 17 => {
                    if !self.mcu_rings.contains(&ring) {
                        self.mcu_rings.push(ring);
                    }
                    self.on_mcu(&b)
                }
                _ => {
                    assert_eq!(len, 64);
                    let fa = self.addr_of(le32(&b[40..]));
                    let fl = usize::from(u16::from_le_bytes([b[44], b[45]]) & 0xfff);
                    let fr = self.dma[fa..fa + fl].to_vec();
                    self.tx_frames.push((le32(&b[0..]) >> 25, fr));
                    if self.tx_free {
                        let tok = u32::from(u16::from_le_bytes([b[32], b[33]]) & 0x7fff);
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

/// 가짜 칩 손잡이 (시험·드라이버가 같이 쥔다)
#[derive(Clone)]
struct Fb(Rc<RefCell<Fake>>);

impl Fb {
    fn new(kind: Kind) -> Self {
        Fb(Rc::new(RefCell::new(Fake::new(kind))))
    }
    fn f(&self) -> std::cell::RefMut<'_, Fake> {
        self.0.borrow_mut()
    }
    fn adv(&self, ms: u32) {
        self.f().us += u64::from(ms) * 1000;
    }
    fn rec(&self, s: String) {
        self.f().tr.push(s);
    }
}

impl wifi::dev::LogSink for Fb {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.f().log.push(format!("{a}"));
    }
}

impl wifi::rtw_io::Bus for Fb {
    fn r8(&mut self, off: u32) -> u8 {
        let v = self.f().reg_read(off & !3).wrapping_shr(8 * (off & 3)) as u8;
        self.rec(format!("r8 {off:x} {v:x}"));
        v
    }
    fn r16(&mut self, off: u32) -> u16 {
        let v = self.f().reg_read(off & !3).wrapping_shr(8 * (off & 3)) as u16;
        self.rec(format!("r16 {off:x} {v:x}"));
        v
    }
    fn r32(&mut self, off: u32) -> u32 {
        let v = self.f().reg_read(off);
        self.rec(format!("r32 {off:x} {v:x}"));
        v
    }
    fn w8(&mut self, off: u32, v: u8) {
        panic!("8 비트 쓰기는 쓰지 않는다 ({off:x} {v:x})");
    }
    fn w16(&mut self, off: u32, v: u16) {
        panic!("16 비트 쓰기는 쓰지 않는다 ({off:x} {v:x})");
    }
    fn w32(&mut self, off: u32, v: u32) {
        self.rec(format!("w32 {off:x} {v:x}"));
        self.f().w32(off, v);
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        self.rec(format!("dr {off:x} {}", out.len()));
        let f = self.f();
        out.copy_from_slice(&f.dma[off..off + out.len()]);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        self.rec(format!("dw {off:x} {} {:016x}", data.len(), fnv(0xcbf2_9ce4_8422_2325, data)));
        self.f().dma[off..off + data.len()].copy_from_slice(data);
    }
    fn dma_addr(&self, off: usize) -> u32 {
        self.rec(format!("da {off:x}"));
        DMA_BASE + off as u32
    }
    fn dma_size(&self) -> usize {
        self.rec("ds".to_string());
        self.0.borrow().dma.len()
    }
    fn ms(&mut self) -> u32 {
        let v = (self.f().us / 1000) as u32;
        self.rec(format!("ms {v}"));
        v
    }
    fn delay_us(&mut self, us: u32) {
        self.rec(format!("us {us}"));
        self.f().us += u64::from(us);
    }
    fn fence(&mut self) {
        self.rec("fence".to_string());
    }
}

// ---------------------------------------------------------------- 호스트 함수 표 (ctx = 상자 속 `Fb`) — io-boot `wifiblk.rs` 와 같은 모양
mod host {
    use super::Fb;
    use drvabi::{ABI_V1, Ctx, HOST_MAGIC, HostApi};
    use wifi::dev::LogSink;
    use wifi::rtw_io::Bus;

    fn b<'a>(c: Ctx) -> &'a mut Fb {
        // SAFETY: `Side::block` 이 만든 상자 주소 (시험이 끝날 때까지 산다)
        unsafe { &mut *c.cast::<Fb>() }
    }
    extern "efiapi" fn r8(c: Ctx, o: u32) -> u8 {
        b(c).r8(o)
    }
    extern "efiapi" fn r16(c: Ctx, o: u32) -> u16 {
        b(c).r16(o)
    }
    extern "efiapi" fn r32(c: Ctx, o: u32) -> u32 {
        b(c).r32(o)
    }
    extern "efiapi" fn w8(c: Ctx, o: u32, v: u8) {
        b(c).w8(o, v)
    }
    extern "efiapi" fn w16(c: Ctx, o: u32, v: u16) {
        b(c).w16(o, v)
    }
    extern "efiapi" fn w32(c: Ctx, o: u32, v: u32) {
        b(c).w32(o, v)
    }
    extern "efiapi" fn dr(c: Ctx, o: usize, p: *mut u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트 칸
        b(c).dma_read(o, unsafe { core::slice::from_raw_parts_mut(p, n) })
    }
    extern "efiapi" fn dw(c: Ctx, o: usize, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트
        b(c).dma_write(o, unsafe { core::slice::from_raw_parts(p, n) })
    }
    extern "efiapi" fn da(c: Ctx, o: usize) -> u64 {
        u64::from(b(c).dma_addr(o))
    }
    extern "efiapi" fn ds(c: Ctx) -> usize {
        b(c).dma_size()
    }
    extern "efiapi" fn ms(c: Ctx) -> u32 {
        b(c).ms()
    }
    extern "efiapi" fn us(c: Ctx, n: u32) {
        b(c).delay_us(n)
    }
    extern "efiapi" fn fence(c: Ctx) {
        b(c).fence()
    }
    extern "efiapi" fn log(c: Ctx, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 `n` 바이트 글
        let s = core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?");
        b(c).line(format_args!("{s}"))
    }
    extern "efiapi" fn cfg_r(_: Ctx, _: u32) -> u32 {
        panic!("이 드라이버는 PCI 설정 공간을 쓰지 않는다");
    }
    extern "efiapi" fn cfg_w(_: Ctx, _: u32, _: u32) {
        panic!("이 드라이버는 PCI 설정 공간을 쓰지 않는다");
    }
    extern "efiapi" fn fatal(_: Ctx, p: *const u8, n: usize) {
        // SAFETY: 드라이버가 준 글
        panic!("{}", core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?"));
    }

    pub fn api(ctx: *mut Fb) -> HostApi {
        HostApi {
            magic: HOST_MAGIC,
            abi_version: ABI_V1,
            size: core::mem::size_of::<HostApi>() as u32,
            _pad: 0,
            ctx: ctx.cast(),
            r8,
            r16,
            r32,
            w8,
            w16,
            w32,
            dma_read: dr,
            dma_write: dw,
            dma_addr: da,
            dma_size: ds,
            ms,
            delay_us: us,
            fence,
            log,
            cfg_read: cfg_r,
            cfg_write: cfg_w,
            fatal,
            reserved: [0; 16],
        }
    }
}

// ---------------------------------------------------------------- 두 길
/// 켜기·끄기를 부르는 법만 다르다 (`WifiDev` 에 없음)
trait Dev: WifiDev {
    fn begin(&mut self);
    fn start(&mut self) -> DevState;
    fn power_off_dev(&mut self);
}

impl Dev for wifi::mt7921::Mt7921<'static, Fb> {
    fn begin(&mut self) {
        wifi::mt7921::Mt7921::begin(self)
    }
    fn start(&mut self) -> DevState {
        wifi::mt7921::Mt7921::start(self)
    }
    fn power_off_dev(&mut self) {
        self.power_off()
    }
}

impl Dev for drvmgr::wifi::BlockDev {
    fn begin(&mut self) {
        (self.api().begin)()
    }
    fn start(&mut self) -> DevState {
        drvmgr::wifi::BlockDev::start(self)
    }
    fn power_off_dev(&mut self) {
        self.power_off()
    }
}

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

/// 시험 펌웨어 (프로그램 끝까지 — 블록 약속처럼 풀지 않는다)
fn fw() -> (&'static [u8], &'static [u8]) {
    let p = Box::leak(synth_patch(5000).into_boxed_slice());
    let r = Box::leak(synth_ram(&[(0x91_b000, 9000, 0x21), (0x201_5c00, 5000, 0x01), (0, 3000, 0x40)]).into_boxed_slice());
    (p, r)
}

/// 붙박이 길: 이 블록의 첫 PCI 번호로 붙박이 칩 표 줄을 고른다 (X86MSX `wifisvc::start` 와 같음)
fn builtin(fb: &Fb, patch: &'static [u8], ram: &'static [u8]) -> wifi::mt7921::Mt7921<'static, Fb> {
    let id = abi::IDS[0];
    let c = wifi::mt7921::find_chip(id.vendor, id.device).expect("붙박이 칩 표에 있음");
    wifi::mt7921::Mt7921::new(fb.clone(), wifi::mt7921::Files { patch, ram }, c)
}

/// 블록 길: 함수 표를 X86MSX 처럼 연다 (`io-boot` `wifiblk::Blk::open`)
fn block(fb: &Fb, patch: &'static [u8], ram: &'static [u8]) -> drvmgr::wifi::BlockDev {
    block_with(&abi::TABLE.0, fb, patch, ram)
}

fn block_with(api: &'static DrvApi, fb: &Fb, patch: &'static [u8], ram: &'static [u8]) -> drvmgr::wifi::BlockDev {
    let bus: &'static mut Fb = Box::leak(Box::new(fb.clone()));
    let h: &'static HostApi = Box::leak(Box::new(host::api(bus)));
    let lic = b"licence";
    let mut files = DrvFiles { count: 3, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    for (i, d) in [patch, ram, &lic[..]].into_iter().enumerate() {
        files.files[i] = FileRef { ptr: d.as_ptr(), len: d.len() };
    }
    let files: &'static DrvFiles = Box::leak(Box::new(files));
    let mut d = drvmgr::wifi::BlockDev::new(api, abi::NAME);
    assert_eq!(d.open(h, files), 0);
    // `open` 은 DMA 크기만 묻는다 (칩은 안 만짐 — 붙박이 길에는 없는 호출이라 대조에서 뺀다)
    assert!(fb.0.borrow().tr.iter().all(|l| l == "ds"), "{:?}", fb.0.borrow().tr);
    fb.f().tr.clear();
    d
}

fn run_ms<D: Dev>(d: &mut D, fb: &Fb, now: &mut u32, ms: u32) {
    for _ in 0..ms / 10 {
        fb.adv(10);
        *now += 10;
        d.poll(*now);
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

/// 결과 요약 + 버스 기록
#[derive(Debug, PartialEq, Eq)]
struct Out {
    sum: Vec<String>,
    tr: Vec<String>,
    frames: Vec<(u32, Vec<u8>)>,
    cmds: Vec<Sent>,
}

fn out(fb: &Fb, sum: Vec<String>) -> Out {
    let f = fb.0.borrow();
    Out { sum, tr: f.tr.clone(), frames: f.tx_frames.clone(), cmds: f.cmds.clone() }
}

/// 켜기: 막고 끝까지 (부팅 때 메인 코어) → 끄기
fn sc_start<D: Dev>(d: &mut D, fb: &Fb) -> Out {
    let st = d.start();
    let mac = d.mac();
    // (이름은 길마다 다르다: 붙박이 = 칩 표 `name`, 블록 = 표의 `label` — 표 검사에서 따로 본다)
    d.power_off_dev();
    out(fb, std::vec![format!("{st:?}"), format!("{mac:02x?}"), format!("rings {:?}", fb.0.borrow().mcu_rings)])
}

/// 찾기: 켠 뒤 하드웨어 스캔 두 바퀴, SCAN_DONE 이 안 올 때 마감까지
fn sc_scan<D: Dev>(d: &mut D, fb: &Fb) -> Out {
    assert_eq!(d.start(), DevState::Ready);
    let mut now = 0;
    fb.f().scan_beacon = Some((beacon(b"HomeAP", 6), 6, 160));
    let a = d.scan_start();
    let b = d.scan_start();
    run_ms(d, fb, &mut now, 50);
    let mut sum = std::vec![format!("{a} {b} {}", d.scanning())];
    for ap in d.aps().iter() {
        sum.push(format!("{:?} ch{} sec{} rssi{} {:02x?}", core::str::from_utf8(ap.ssid()), ap.chan, ap.sec, ap.rssi, ap.bssid));
    }
    fb.f().send_done = false;
    sum.push(format!("{}", d.scan_start()));
    run_ms(d, fb, &mut now, 16_100);
    sum.push(format!("{} {}", d.scanning(), d.aps().len()));
    out(fb, sum)
}

/// 가짜 공유기: 칩이 보낸 프레임에 답한다
fn air(fb: &Fb, ap: &mut FakeAp, seen: &mut usize, got_m4: &mut bool, uplink: &mut Vec<Vec<u8>>) {
    loop {
        let fr = {
            let f = fb.0.borrow();
            if *seen >= f.tx_frames.len() {
                break;
            }
            f.tx_frames[*seen].1.clone()
        };
        *seen += 1;
        let mut reply: Option<Vec<u8>> = None;
        let mut h = std::vec![0u8; 24];
        h[4..10].copy_from_slice(&MAC);
        h[10..16].copy_from_slice(&BSSID);
        h[16..22].copy_from_slice(&BSSID);
        let eapol_hdr = |ap: &mut FakeAp| {
            let mut d = std::vec![0u8; 24];
            d[0] = 0x08;
            d[1] = 0x02;
            d[4..10].copy_from_slice(&MAC);
            d[10..16].copy_from_slice(&BSSID);
            d[16..22].copy_from_slice(&BSSID);
            d.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E]);
            let _ = ap;
            d
        };
        match fr[0] {
            0xB0 => {
                h[0] = 0xB0;
                h.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
                reply = Some(h);
            }
            0x00 => {
                h[0] = 0x10;
                h.extend_from_slice(&[0x11, 0x04, 0, 0, 0x01, 0xC0]);
                fb.f().inject_frame(&h, 6, 160);
                let mut d = eapol_hdr(ap);
                d.extend_from_slice(&ap.m1());
                reply = Some(d);
            }
            0x08 => {
                let prot = fr[1] & 0x40 != 0;
                if !prot && fr[24..32] == [0xAA, 0xAA, 3, 0, 0, 0, 0x88, 0x8E] {
                    let body = &fr[32..];
                    if ap.ptk.is_none() {
                        assert!(ap.on_m2(body), "메시지 2 검사");
                        let mut d = eapol_hdr(ap);
                        d.extend_from_slice(&ap.m3());
                        reply = Some(d);
                    } else {
                        assert!(ap.on_m4(body), "메시지 4 검사");
                        *got_m4 = true;
                    }
                } else if prot {
                    let tk: [u8; 16] = ap.ptk.unwrap()[32..48].try_into().unwrap();
                    let a = Aes128::new(&tk);
                    let mut o = std::vec![0u8; fr.len()];
                    let (n, _) = wpa::ccmp_decrypt(&a, &fr[..24], &fr[24..], &mut o).expect("CCMP 복호");
                    uplink.push(o[..n].to_vec());
                }
            }
            _ => {}
        }
        if let Some(r) = reply {
            fb.f().inject_frame(&r, 6, 160);
        }
    }
}

/// 접속: X86MSX 의 접속 계층으로 찾기 → 인증·결합 → 4-way → 데이터 오가기 → 해제 프레임으로 끊김
fn sc_connect<D: Dev>(dev: D, fb: &Fb) -> Out {
    fb.f().scan_beacon = Some((beacon(b"HomeAP", 6), 6, 150));
    let mut l = WifiLink::new(dev, 0xABCD);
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
        fb.adv(10);
        l.step(t);
        air(fb, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), LinkState::Failed(_) | LinkState::NotFound), "state {:?} log {:?}", l.state(), fb.0.borrow().log);
    }
    let mut sum = std::vec![format!("{:?} t={t} m4={m4} assoc={:?}", l.state(), l.dev.assoc_state())];
    // 위로 (BE, CCMP)
    let mut eth = std::vec![0u8; 14];
    eth[..6].copy_from_slice(&[0xFF; 6]);
    eth[6..12].copy_from_slice(&MAC);
    eth[12..14].copy_from_slice(&[0x08, 0x06]);
    eth.extend_from_slice(&[7u8; 28]);
    sum.push(format!("tx {}", l.tx(&eth)));
    air(fb, &mut ap, &mut seen, &mut m4, &mut uplink);
    sum.push(format!("uplink {uplink:02x?}"));
    // 아래로 (CCMP 유니캐스트)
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
    fb.f().inject_frame(&h, 6, 160);
    for _ in 0..3 {
        t += 10;
        fb.adv(10);
        l.step(t);
    }
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    sum.push(format!("rx {:02x?}", &buf[..n]));
    // 해제 프레임 → 끊김
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    fb.f().inject_frame(&dh, 6, 160);
    t += 10;
    fb.adv(10);
    l.step(t);
    sum.push(format!("{:?} lost={}", l.state(), l.dev.link_lost()));
    l.dev.power_off_dev();
    out(fb, sum)
}

/// 두 기록이 같은지 — 다르면 처음 갈라진 줄을 보여 준다
fn same(name: &str, a: &Out, b: &Out) {
    assert_eq!(a.sum, b.sum, "{name}: 결과가 다름");
    if a.tr != b.tr {
        let i = a.tr.iter().zip(&b.tr).position(|(x, y)| x != y).unwrap_or(a.tr.len().min(b.tr.len()));
        panic!("{name}: 버스 기록이 {i} 번째 줄에서 갈라짐 (붙박이 {} 줄, 블록 {} 줄)\n붙박이: {:?}\n블록:   {:?}", a.tr.len(), b.tr.len(), a.tr.get(i), b.tr.get(i));
    }
    assert_eq!(a.frames, b.frames, "{name}: 보낸 802.11 프레임이 다름");
    assert_eq!(a.cmds, b.cmds, "{name}: MCU 명령이 다름");
}

/// 기록 지문 (줄 수, FNV-1a 64)
fn digest(o: &Out) -> (usize, u64) {
    let h = o.tr.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, l| fnv(fnv(h, l.as_bytes()), b"\n"));
    (o.tr.len(), h)
}

const EXPECTED: &str = include_str!("../testdata/bus_trace_expected.txt");

/// 못 박아 둔 지문과 대조 (`<시나리오> <줄 수> <지문>`)
fn pinned(name: &str, o: &Out) {
    let (n, h) = digest(o);
    let got = format!("{name} {n} {h:016x}");
    let want = EXPECTED.lines().find(|l| l.split_whitespace().next() == Some(name)).unwrap_or_else(|| panic!("testdata 에 {name} 없음 — 지금 값: {got}"));
    assert_eq!(want.trim(), got, "블록 버스 기록 지문이 바뀜");
}

fn both<F, G>(name: &str, f_builtin: F, f_block: G)
where
    F: FnOnce(&Fb, &'static [u8], &'static [u8]) -> Out,
    G: FnOnce(&Fb, &'static [u8], &'static [u8]) -> Out,
{
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (p, r) = fw();
    let (fa, fb) = (Fb::new(abi::KIND), Fb::new(abi::KIND));
    let a = f_builtin(&fa, p, r);
    let b = f_block(&fb, p, r);
    same(name, &a, &b);
    pinned(name, &b);
}

#[test]
fn bus_trace_start_matches_builtin() {
    both("start", |f, p, r| sc_start(&mut builtin(f, p, r), f), |f, p, r| sc_start(&mut block(f, p, r), f));
}

#[test]
fn bus_trace_scan_matches_builtin() {
    both("scan", |f, p, r| sc_scan(&mut builtin(f, p, r), f), |f, p, r| sc_scan(&mut block(f, p, r), f));
}

#[test]
fn bus_trace_connect_matches_builtin() {
    both("connect", |f, p, r| sc_connect(builtin(f, p, r), f), |f, p, r| sc_connect(block(f, p, r), f));
}

/// 실제 펌웨어 파일이 이 PC 에 있으면 그것으로 켜기를 대조한다 (없으면 건너뜀 — 펌웨어는 저장소에 없다)
#[test]
fn bus_trace_start_with_real_firmware_if_present() {
    let dir = format!("{}/../../../무선랜에 관한 모든것/펌웨어/", env!("CARGO_MANIFEST_DIR"));
    let c = &CHIPS[abi::CHIP_ROW];
    let name = |s: &str| s.rsplit('\\').next().unwrap().to_string();
    let sub = c.patch_file.split('\\').nth(1).unwrap();
    let (Ok(p), Ok(r)) = (std::fs::read(format!("{dir}{sub}/{}", name(c.patch_file))), std::fs::read(format!("{dir}{sub}/{}", name(c.ram_file)))) else {
        return;
    };
    let (p, r): (&'static [u8], &'static [u8]) = (Box::leak(p.into_boxed_slice()), Box::leak(r.into_boxed_slice()));
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (fa, fb) = (Fb::new(abi::KIND), Fb::new(abi::KIND));
    let a = sc_start(&mut builtin(&fa, p, r), &fa);
    let b = sc_start(&mut block(&fb, p, r), &fb);
    same("start_real_fw", &a, &b);
    assert_eq!(b.sum[0], "Ready");
}


// ---------------------------------------------------------------- 빌드한 .DRV 파일 그대로
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, ty: u32, prot: u32) -> *mut core::ffi::c_void;
}

/// 빌드해 둔 `<블록>_v1.DRV` (무선랜 자료 폴더의 블록 폴더 — 없으면 `None`)를 X86MSX 의 PE 적재기(`drvmgr::load`)로 새 실행 메모리에 올린다
#[cfg(windows)]
fn load_drv() -> Option<&'static DrvApi> {
    let n = abi::NAME.split(' ').nth(1).unwrap();
    let path = format!("{}/../../../무선랜에 관한 모든것/블록/WIFI/{n}/{n}_v1.DRV", env!("CARGO_MANIFEST_DIR"));
    let img: &'static [u8] = Box::leak(std::fs::read(path).ok()?.into_boxed_slice());
    let info = drvmgr::pe::parse(img).unwrap();
    // SAFETY: MEM_COMMIT|MEM_RESERVE, PAGE_EXECUTE_READWRITE — 시험 끝까지 풀지 않는다
    let p = unsafe { VirtualAlloc(core::ptr::null_mut(), info.image_size, 0x3000, 0x40) } as *mut u8;
    assert!(!p.is_null());
    // SAFETY: 방금 받은 실행 메모리, 이 이미지 하나만 쓴다
    let l = unsafe { drvmgr::load::load(img, core::slice::from_raw_parts_mut(p, info.image_size), drvabi::CLASS_WIFI) }.expect("적재");
    assert_eq!((l.abi, l.class, l.name), (ABI_V1, drvabi::CLASS_WIFI, abi::NAME));
    Some(l.api)
}

/// 진짜 .DRV 파일(UEFI 기계어)이 붙박이 드라이버와 같은 버스 기록을 내는지 — 켜기·찾기·접속 모두 (파일이 없으면 건너뜀)
#[cfg(windows)]
#[test]
fn built_drv_file_matches_builtin_if_present() {
    if load_drv().is_none() {
        std::eprintln!("빌드한 .DRV 가 없어 건너뜀");
        return;
    }
    let (p, r) = fw();
    let run = |name: &str, f: &dyn Fn(&Fb, drvmgr::wifi::BlockDev) -> Out, g: &dyn Fn(&Fb) -> Out| {
        let api = load_drv().unwrap();
        let (fa, fb) = (Fb::new(abi::KIND), Fb::new(abi::KIND));
        let a = g(&fa);
        let b = f(&fb, block_with(api, &fb, p, r));
        same(name, &a, &b);
        pinned(name, &b);
    };
    run("start", &|f, mut d| sc_start(&mut d, f), &|f| sc_start(&mut builtin(f, p, r), f));
    run("scan", &|f, mut d| sc_scan(&mut d, f), &|f| sc_scan(&mut builtin(f, p, r), f));
    run("connect", &|f, d| sc_connect(d, f), &|f| sc_connect(builtin(f, p, r), f));
}

// ---------------------------------------------------------------- 함수 표·약속 검사
#[test]
fn table_matches_abi_v1_and_chip_row() {
    let t = &abi::TABLE.0;
    assert_eq!((t.magic, t.abi_version, t.size as usize), (DRV_MAGIC, ABI_V1, core::mem::size_of::<DrvApi>()));
    assert_eq!((t.class, t.drv_version), (drvabi::CLASS_WIFI, 1));
    // SAFETY: 표가 가리키는 이미지 안 상수
    let (name, ids) = unsafe { (core::str::from_utf8(core::slice::from_raw_parts(t.name, t.name_len)).unwrap(), core::slice::from_raw_parts(t.ids, t.ids_len)) };
    assert_eq!(name, abi::NAME);
    assert!(t.reserved.iter().all(|&x| x == 0));
    // 붙박이 길(`io-boot` wifisvc MediaTek 갈래)과 같은 자원: BAR0, UC 1 MiB, DMA 2 MiB 4 GiB 아래
    assert_eq!((t.bar, t.dma_below_4g, t.bar_uc_bytes, t.dma_bytes), (0, 1, 0x10_0000, 512 * 4096));
    assert!(t.dma_bytes as usize >= DMA_NEED);
    // 칩 표 줄과 맞음 (이름·장치·갈래), 붙박이 칩 표도 같은 줄을 고른다
    let c = &CHIPS[abi::CHIP_ROW];
    assert_eq!((c.kind, c.label), (abi::KIND, abi::NAME));
    assert_eq!(c.devices.len(), ids.len());
    for (id, &d) in ids.iter().zip(c.devices) {
        assert_eq!((id.vendor, id.device), (0x14C3, d));
        let b = wifi::mt7921::find_chip(id.vendor, id.device).unwrap();
        assert_eq!((b.label, b.devices), (c.label, c.devices));
    }
    // 진입점: 표지·판
    assert_eq!(abi::entry(ENTRY_MAGIC, 1), t as *const DrvApi as usize);
    assert_eq!(abi::entry(ENTRY_MAGIC, 0), 0);
    assert_eq!(abi::entry(0x1234, 1), 0);
}

#[test]
fn block_psd1_matches_table() {
    let psd = include_str!("../block.psd1");
    let val = |k: &str| psd.lines().find_map(|l| l.trim().strip_prefix(k).and_then(|r| r.trim_start().strip_prefix('='))).unwrap_or_else(|| panic!("block.psd1 에 {k} 없음")).trim().to_string();
    let ids: Vec<String> = abi::IDS.iter().map(|i| format!("{:04X}:{:04X}", i.vendor, i.device)).collect();
    assert_eq!(val("Ids"), format!("'{}'", ids.join(",")));
    let c = &CHIPS[abi::CHIP_ROW];
    let base = |s: &str| s.rsplit('\\').next().unwrap().to_string();
    assert_eq!(val("Data"), format!("@('{}', '{}', 'LICENCE.mediatek.txt')", base(c.patch_file), base(c.ram_file)));
    let bin = val("Bin");
    assert_eq!(bin, format!("'{}_v1'", val("Name").trim_matches('\'')));
    assert_eq!(val("Class"), "'WIFI'");
    assert_eq!(val("Protected"), "0");
}

#[test]
fn open_refuses_bad_host_files_and_small_dma() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let t = &abi::TABLE.0;
    let fb = Fb::new(abi::KIND);
    let bus: &'static mut Fb = Box::leak(Box::new(fb.clone()));
    let mut h = host::api(bus);
    let (p, r) = fw();
    let mut files = DrvFiles { count: 2, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    files.files[0] = FileRef { ptr: p.as_ptr(), len: p.len() };
    files.files[1] = FileRef { ptr: r.as_ptr(), len: r.len() };
    assert_eq!((t.open)(core::ptr::null(), &files), -1);
    assert_eq!((t.open)(&h, core::ptr::null()), -1);
    h.magic = 0;
    assert_eq!((t.open)(&h, &files), -1);
    h.magic = HOST_MAGIC;
    let mut one = files;
    one.count = 1;
    assert_eq!((t.open)(&h, &one), -2, "RAM 펌웨어 없음");
    fb.f().dma.truncate(DMA_NEED - 1);
    assert_eq!((t.open)(&h, &files), -3, "DMA 모자람");
    fb.f().dma.resize(DMA_NEED + 4096, 0);
    assert_eq!((t.open)(&h, &files), 0);
    // 아무 선택 사항도 받지 않는다
    assert_eq!((t.set_opt)(drvabi::OPT_RFK_STRICT, 0), 0);
    // 켜기 전: 꺼짐, MAC 0, 공유기 없음 — 버스는 아직 안 만진다
    assert_eq!(drvmgr::wifi::dev_state((t.state)()), DevState::Off);
    let mut mac = [9u8; 6];
    (t.mac)(mac.as_mut_ptr());
    assert_eq!(mac, [0; 6]);
    assert_eq!(((t.ap_count)(), (t.scanning)(), (t.link_lost)()), (0, 0, 0));
    assert!(fb.0.borrow().tr.iter().all(|l| l == "ds"), "open 은 칩을 만지지 않는다 (DMA 크기만 묻는다): {:?}", fb.0.borrow().tr);
    // 널 인자는 거절
    assert_eq!((t.ap_get)(0, core::ptr::null_mut()), 0);
    assert_eq!((t.assoc_start)(core::ptr::null(), core::ptr::null(), 0), 0);
    assert_eq!((t.install_key)(core::ptr::null()), 0);
    assert_eq!((t.tx_eth)(core::ptr::null(), 10), 0);
    assert_eq!((t.rx_eth)(core::ptr::null_mut(), 10), 0);
    (t.mac)(core::ptr::null_mut());
    let _ = AssocState::Idle;
}

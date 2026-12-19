// made in Kim.T.W. 수정일 : 2026-12-19
//! 블록 시험: ① 드라이버 함수 표(drvabi v1)의 모양 ② **같은 가짜 칩**을 붙박이 드라이버(`wifi::ath10k`, 지금 X86MSX 에 든 것)와
//! 이 블록(함수 표 → 호스트 함수 표 → [`crate::abi::HostBus`])으로 각각 켜고 · 스캔하고 · 접속(인증·결합·키·데이터)한 버스 기록을 줄마다 비교한다.
//! 버스 기록 = 레지스터 읽기·쓰기, PCI 설정 읽기·쓰기, DMA 읽기·쓰기(쓴 바이트의 해시), 시계, 기다림, 울타리, EC 포트, 기록 줄.
//! 실제 펌웨어로도 돌리려면 `ATH_FW_DIR` 에 `firmware-6.bin`·`board-2.bin` 이 있는 폴더를 준다 (없으면 합성 파일).

use super::*;
use crate::abi::{ap_from_c, ap_to_c, entry, testhost};
use core::ffi::c_void;
use drvabi::{ABI_V1, AS_DONE, AS_WORKING, ApC, CLASS_WIFI, Ctx, DEV_FAILED, DEV_READY, DRV_MAGIC, DrvApi, DrvFiles, ENTRY_MAGIC, FileRef, HOST_MAGIC, HostApi, KeyC, MAX_FILES, unpack};
use std::boxed::Box;
use std::sync::Mutex;
use wifi::ath10k::Bus as BBus;
use wifi::dev::WifiDev as BDev;

/// 블록의 드라이버 칸은 하나(정적)라 표를 부르는 시험은 차례로
static ONE: Mutex<()> = Mutex::new(());

/// 가짜 칩 + 버스 기록
struct Rec {
    f: FakeBus,
    tr: Vec<String>,
}

impl Rec {
    fn new(alive: bool) -> Self {
        let mut f = FakeBus::new(alive);
        // `new_driver` 와 같은 가짜 칩 메모리
        f.tset32(hi(HI_INTERCONNECT), 0x0040_1000);
        f.tset32(0x0040_1000, 0x0040_2000);
        f.tset32(0x0040_1004, 0x0040_3000);
        f.tset32(hi(HI_BOARD_DATA), 0x0040_5000);
        // 이 블록의 칩: QCA6174 (168C:003E)
        f.cfg.insert(0, 0x003E_168C);
        Self { f, tr: Vec::new() }
    }
    fn r32(&mut self, o: u32) -> u32 {
        let v = Bus::r32(&mut self.f, o);
        self.tr.push(std::format!("r32 {o:x} {v:x}"));
        v
    }
    fn w32(&mut self, o: u32, v: u32) {
        self.tr.push(std::format!("w32 {o:x} {v:x}"));
        Bus::w32(&mut self.f, o, v)
    }
    fn cfg_r(&mut self, o: u32) -> u32 {
        let v = Bus::cfg_read(&mut self.f, o);
        self.tr.push(std::format!("cfgr {o:x} {v:x}"));
        v
    }
    fn cfg_w(&mut self, o: u32, v: u32) {
        self.tr.push(std::format!("cfgw {o:x} {v:x}"));
        Bus::cfg_write(&mut self.f, o, v)
    }
    fn dr(&mut self, o: usize, out: &mut [u8]) {
        Bus::dma_read(&mut self.f, o, out);
        let h = out.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        self.tr.push(std::format!("dr {o:x} {} {h:016x}", out.len()));
    }
    fn dw(&mut self, o: usize, d: &[u8]) {
        let h = d.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        self.tr.push(std::format!("dw {o:x} {} {h:016x}", d.len()));
        Bus::dma_write(&mut self.f, o, d)
    }
    fn ms(&mut self) -> u32 {
        let v = Bus::ms(&mut self.f);
        self.tr.push(std::format!("ms {v}"));
        v
    }
    fn us(&mut self, n: u32) {
        self.tr.push(std::format!("us {n}"));
        Bus::delay_us(&mut self.f, n)
    }
    fn port(&mut self, p: u16, out: Option<u8>) -> u8 {
        match out {
            Some(v) => {
                self.tr.push(std::format!("outb {p:x} {v:x}"));
                Bus::outb(&mut self.f, p, v);
                0
            }
            None => {
                let v = Bus::inb(&mut self.f, p);
                self.tr.push(std::format!("inb {p:x} {v:x}"));
                v
            }
        }
    }
}

// ---- 붙박이 드라이버가 보는 버스
impl wifi::dev::LogSink for Rec {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        self.tr.push(std::format!("log {a}"));
    }
}

impl BBus for Rec {
    fn r32(&mut self, off: u32) -> u32 {
        Rec::r32(self, off)
    }
    fn w32(&mut self, off: u32, v: u32) {
        Rec::w32(self, off, v)
    }
    fn cfg_read(&mut self, off: u32) -> u32 {
        self.cfg_r(off)
    }
    fn cfg_write(&mut self, off: u32, v: u32) {
        self.cfg_w(off, v)
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        self.dr(off, out)
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        self.dw(off, data)
    }
    fn dma_addr(&self, off: usize) -> u32 {
        Bus::dma_addr(&self.f, off)
    }
    fn dma_size(&self) -> usize {
        Bus::dma_size(&self.f)
    }
    fn ms(&mut self) -> u32 {
        Rec::ms(self)
    }
    fn delay_us(&mut self, us: u32) {
        self.us(us)
    }
    fn inb(&mut self, port: u16) -> u8 {
        self.port(port, None)
    }
    fn outb(&mut self, port: u16, v: u8) {
        self.port(port, Some(v));
    }
    fn fence(&mut self) {
        self.tr.push("fence".into());
    }
}

// ---- 블록이 보는 호스트 함수 표 (ctx = Rec)
fn rc<'a>(c: Ctx) -> &'a mut Rec {
    // SAFETY: 시험이 만든 상자 주소 (시험이 끝날 때까지 산다)
    unsafe { &mut *(c as *mut Rec) }
}
extern "efiapi" fn h_r8(_: Ctx, o: u32) -> u8 {
    panic!("ath10k 는 8비트 레지스터를 쓰지 않는다 ({o:x})")
}
extern "efiapi" fn h_r16(_: Ctx, o: u32) -> u16 {
    panic!("ath10k 는 16비트 레지스터를 쓰지 않는다 ({o:x})")
}
extern "efiapi" fn h_w8(_: Ctx, o: u32, _: u8) {
    panic!("ath10k 는 8비트 레지스터를 쓰지 않는다 ({o:x})")
}
extern "efiapi" fn h_w16(_: Ctx, o: u32, _: u16) {
    panic!("ath10k 는 16비트 레지스터를 쓰지 않는다 ({o:x})")
}
extern "efiapi" fn h_r32(c: Ctx, o: u32) -> u32 {
    rc(c).r32(o)
}
extern "efiapi" fn h_w32(c: Ctx, o: u32, v: u32) {
    rc(c).w32(o, v)
}
extern "efiapi" fn h_dr(c: Ctx, o: usize, p: *mut u8, n: usize) {
    // SAFETY: 드라이버가 준 `n` 바이트 칸
    rc(c).dr(o, unsafe { core::slice::from_raw_parts_mut(p, n) })
}
extern "efiapi" fn h_dw(c: Ctx, o: usize, p: *const u8, n: usize) {
    // SAFETY: 드라이버가 준 `n` 바이트
    rc(c).dw(o, unsafe { core::slice::from_raw_parts(p, n) })
}
extern "efiapi" fn h_da(c: Ctx, o: usize) -> u64 {
    u64::from(Bus::dma_addr(&rc(c).f, o))
}
extern "efiapi" fn h_ds(c: Ctx) -> usize {
    Bus::dma_size(&rc(c).f)
}
extern "efiapi" fn h_ms(c: Ctx) -> u32 {
    rc(c).ms()
}
extern "efiapi" fn h_us(c: Ctx, n: u32) {
    rc(c).us(n)
}
extern "efiapi" fn h_fence(c: Ctx) {
    rc(c).tr.push("fence".into());
}
extern "efiapi" fn h_log(c: Ctx, p: *const u8, n: usize) {
    // SAFETY: 드라이버가 준 `n` 바이트 글
    let s = core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?");
    rc(c).tr.push(std::format!("log {s}"));
}
extern "efiapi" fn h_cfg_r(c: Ctx, o: u32) -> u32 {
    rc(c).cfg_r(o)
}
extern "efiapi" fn h_cfg_w(c: Ctx, o: u32, v: u32) {
    rc(c).cfg_w(o, v)
}
extern "efiapi" fn h_fatal(_: Ctx, p: *const u8, n: usize) {
    // SAFETY: 드라이버가 준 글
    panic!("{}", core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?"));
}
fn h_port(c: *mut c_void, p: u16, out: Option<u8>) -> u8 {
    rc(c).port(p, out)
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

fn files_of(list: &[&[u8]]) -> DrvFiles {
    let mut f = DrvFiles { count: list.len() as u32, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    for (d, s) in f.files.iter_mut().zip(list) {
        *d = FileRef { ptr: s.as_ptr(), len: s.len() };
    }
    f
}

/// 펌웨어·보드 파일: `ATH_FW_DIR` 가 있으면 진짜, 없으면 합성
fn fw_files() -> (Vec<u8>, Vec<u8>, bool) {
    if let Ok(d) = std::env::var("ATH_FW_DIR")
        && let (Ok(fw), Ok(b2)) = (std::fs::read(std::format!("{d}/firmware-6.bin")), std::fs::read(std::format!("{d}/board-2.bin")))
    {
        return (fw, b2, true);
    }
    let (fw, mut b2) = blobs();
    // 합성 보드 파일의 항목 이름을 이 칩(device=003e)으로 (길이 같음)
    let at = b2.windows(11).position(|w| w == b"device=0042").expect("보드 항목 이름");
    b2[at..at + 11].copy_from_slice(b"device=003e");
    (fw, b2, false)
}

/// 붙박이·블록에 똑같이 하는 일 (결과는 비교용 글줄)
trait Drive {
    fn rec(&mut self) -> &mut Rec;
    fn start(&mut self) -> (u32, i32);
    fn scan_start(&mut self) -> bool;
    fn scanning(&mut self) -> bool;
    fn poll(&mut self);
    fn ap0(&mut self) -> Option<ApC>;
    fn assoc_start(&mut self, ap: &ApC, ssid: &[u8]) -> bool;
    fn assoc_working(&mut self) -> bool;
    fn assoc_done(&mut self) -> bool;
    fn install_key(&mut self, k: &KeyC) -> bool;
    fn port_open(&mut self, o: bool);
    fn tx_eth(&mut self, e: &[u8]) -> bool;
    fn rx_eth(&mut self, b: &mut [u8]) -> usize;
    fn mac(&mut self) -> [u8; 6];
    fn disassoc(&mut self);
    fn power_off(&mut self);
}

/// 켜기 → 스캔 → 접속 → 키 → 데이터 보내기·받기 → 끊기 → 끄기. `rxbufs` = 받기 버퍼 자리(가짜 칩에 프레임을 넣을 곳)
fn scenario(d: &mut dyn Drive, rxbufs: &mut dyn FnMut(&mut dyn Drive) -> usize) -> Vec<String> {
    let mut out = Vec::new();
    let st = d.start();
    out.push(std::format!("start {st:?}"));
    if st.0 != DEV_READY {
        d.power_off();
        return out;
    }
    out.push(std::format!("mac {:02x?}", d.mac()));
    out.push(std::format!("scan_start {}", d.scan_start()));
    for _ in 0..50 {
        d.poll();
        if !d.scanning() {
            break;
        }
    }
    let Some(ap) = d.ap0() else {
        out.push("no ap".into());
        return out;
    };
    out.push(std::format!("ap {} sec={} ch={}", String::from_utf8_lossy(&ap.ssid[..usize::from(ap.ssid_len)]), ap.sec, ap.chan));
    let ssid = ap.ssid[..usize::from(ap.ssid_len)].to_vec();
    out.push(std::format!("assoc_start {}", d.assoc_start(&ap, &ssid)));
    for _ in 0..2000 {
        d.poll();
        Bus::delay_us(&mut d.rec().f, 1000); // 시험 쪽 시간 흐름 (기록 밖)
        if !d.assoc_working() {
            break;
        }
    }
    out.push(std::format!("assoc_done {}", d.assoc_done()));
    let bssid = ap.bssid;
    for (pairwise, idx) in [(1u8, 0u8), (0, 1)] {
        let k = KeyC { pairwise, idx, len: 16, cipher_ccmp: 1, peer: if pairwise != 0 { bssid } else { [0xFF; 6] }, _pad: [0; 2], key: [7; 32] };
        out.push(std::format!("install_key {pairwise} {}", d.install_key(&k)));
    }
    d.port_open(true);
    d.poll();
    let mac = d.mac();
    let mut eth = std::vec![0xFFu8; 6];
    eth.extend_from_slice(&mac);
    eth.extend_from_slice(&[0x08, 0x00, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    out.push(std::format!("tx_eth {}", d.tx_eth(&eth)));
    // 받기: FromDS 네이티브 와이파이 프레임 하나
    let mut native = std::vec![0x08u8, 0x02, 0, 0];
    native.extend_from_slice(&mac);
    native.extend_from_slice(&bssid);
    native.extend_from_slice(&[0xAA; 6]);
    native.extend_from_slice(&[0, 0, 0xAA, 0xAA, 3, 0, 0, 0, 0x08, 0x00]);
    native.extend_from_slice(b"hello");
    let bufs = rxbufs(d);
    let ep = d.rec().f.ep_htt;
    d.rec().f.inject_rx(bufs, 0, &native, ep);
    d.poll();
    let mut b = [0u8; 1600];
    let n = d.rx_eth(&mut b);
    out.push(std::format!("rx_eth {n} {:02x?}", &b[..n]));
    d.disassoc();
    d.power_off();
    out
}

// ---- 붙박이
struct Builtin<'a>(wifi::ath10k::Ath10k<'a, Rec>);

fn ap_b(a: &ApC) -> wifi::dot11::Ap {
    wifi::dot11::Ap { ssid: a.ssid, ssid_len: a.ssid_len, bssid: a.bssid, chan: a.chan, freq: a.freq, rssi: a.rssi, sec: a.sec, cap: a.cap, rsn: a.rsn, rsn_len: a.rsn_len }
}

impl Drive for Builtin<'_> {
    fn rec(&mut self) -> &mut Rec {
        &mut self.0.bus
    }
    fn start(&mut self) -> (u32, i32) {
        match self.0.start() {
            wifi::dev::DevState::Ready => (DEV_READY, 0),
            wifi::dev::DevState::Failed(c) => (DEV_FAILED, c),
            s => panic!("{s:?}"),
        }
    }
    fn scan_start(&mut self) -> bool {
        BDev::scan_start(&mut self.0)
    }
    fn scanning(&mut self) -> bool {
        BDev::scanning(&self.0)
    }
    fn poll(&mut self) {
        BDev::poll(&mut self.0, 0)
    }
    fn ap0(&mut self) -> Option<ApC> {
        let a = *BDev::aps(&self.0).get(0)?;
        Some(ApC { ssid: a.ssid, ssid_len: a.ssid_len, bssid: a.bssid, chan: a.chan, freq: a.freq, rssi: a.rssi, cap: a.cap, sec: a.sec, rsn_len: a.rsn_len, rsn: a.rsn })
    }
    fn assoc_start(&mut self, ap: &ApC, ssid: &[u8]) -> bool {
        BDev::assoc_start(&mut self.0, &ap_b(ap), ssid)
    }
    fn assoc_working(&mut self) -> bool {
        BDev::assoc_state(&self.0) == wifi::dev::AssocState::Working
    }
    fn assoc_done(&mut self) -> bool {
        BDev::assoc_state(&self.0) == wifi::dev::AssocState::Done
    }
    fn install_key(&mut self, k: &KeyC) -> bool {
        BDev::install_key(&mut self.0, &wifi::dev::KeyInfo { pairwise: k.pairwise != 0, idx: k.idx, key: k.key, len: k.len, peer: k.peer, cipher_ccmp: k.cipher_ccmp != 0 })
    }
    fn port_open(&mut self, o: bool) {
        BDev::port_open(&mut self.0, o)
    }
    fn tx_eth(&mut self, e: &[u8]) -> bool {
        BDev::tx_eth(&mut self.0, e)
    }
    fn rx_eth(&mut self, b: &mut [u8]) -> usize {
        BDev::rx_eth(&mut self.0, b)
    }
    fn mac(&mut self) -> [u8; 6] {
        BDev::mac(&self.0)
    }
    fn disassoc(&mut self) {
        BDev::disassoc(&mut self.0)
    }
    fn power_off(&mut self) {
        self.0.power_off()
    }
}

// ---- 블록 (함수 표로만)
struct Block {
    t: &'static DrvApi,
    rec: *mut Rec,
}

impl Drive for Block {
    fn rec(&mut self) -> &mut Rec {
        // SAFETY: 시험이 가진 상자
        unsafe { &mut *self.rec }
    }
    fn start(&mut self) -> (u32, i32) {
        unpack((self.t.start)())
    }
    fn scan_start(&mut self) -> bool {
        (self.t.scan_start)() != 0
    }
    fn scanning(&mut self) -> bool {
        (self.t.scanning)() != 0
    }
    fn poll(&mut self) {
        (self.t.poll)(0)
    }
    fn ap0(&mut self) -> Option<ApC> {
        let mut a = ApC::EMPTY;
        ((self.t.ap_count)() > 0 && (self.t.ap_get)(0, &mut a) == 1).then_some(a)
    }
    fn assoc_start(&mut self, ap: &ApC, ssid: &[u8]) -> bool {
        (self.t.assoc_start)(ap, ssid.as_ptr(), ssid.len()) != 0
    }
    fn assoc_working(&mut self) -> bool {
        unpack((self.t.assoc_state)()).0 == AS_WORKING
    }
    fn assoc_done(&mut self) -> bool {
        unpack((self.t.assoc_state)()).0 == AS_DONE
    }
    fn install_key(&mut self, k: &KeyC) -> bool {
        (self.t.install_key)(k) != 0
    }
    fn port_open(&mut self, o: bool) {
        (self.t.port_open)(o as u32)
    }
    fn tx_eth(&mut self, e: &[u8]) -> bool {
        (self.t.tx_eth)(e.as_ptr(), e.len()) != 0
    }
    fn rx_eth(&mut self, b: &mut [u8]) -> usize {
        (self.t.rx_eth)(b.as_mut_ptr(), b.len())
    }
    fn mac(&mut self) -> [u8; 6] {
        let mut m = [0u8; 6];
        (self.t.mac)(m.as_mut_ptr());
        m
    }
    fn disassoc(&mut self) {
        (self.t.disassoc)()
    }
    fn power_off(&mut self) {
        (self.t.power_off)()
    }
}

fn table() -> &'static DrvApi {
    let p = entry(ENTRY_MAGIC, u64::from(ABI_V1));
    assert_ne!(p, 0);
    // SAFETY: 이 블록의 정적 표 주소
    unsafe { &*(p as *const DrvApi) }
}

/// 한 번 돌린 것: (결과 글줄, 버스 기록)
type Run = (Vec<String>, Vec<String>);

/// 같은 가짜 칩으로 블록 → 붙박이 차례로 돌려 (블록, 붙박이, 진짜 펌웨어였나) 를 돌려준다
fn run_both(alive: bool, wmi_mgmt: bool) -> (Run, Run, bool) {
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (fw, b2, real) = fw_files();
    // 블록: 진짜 연결부(HostBus)를 거쳐 함수 표로만
    let rec = Box::into_raw(Box::new(Rec::new(alive)));
    // SAFETY: 방금 만든 상자
    unsafe { (*rec).f.wmi_mgmt = wmi_mgmt };
    let api = Box::new(host_api(rec));
    let lic: &[u8] = b"licence text";
    let files = files_of(&[&fw, &b2, lic, lic, lic]); // BLOCK.INI 의 Data= 순서 그대로 (뒤 셋은 허가 글)
    testhost::set_port(Some((h_port, rec.cast())));
    let t = table();
    assert_eq!((t.open)(&*api, &files), 0);
    let mut blk = Block { t, rec };
    let mut bufs = 0usize;
    let rb = scenario(&mut blk, &mut |_| {
        bufs = testhost::with_drv(|a| a.htt_rxbufs).expect("열린 드라이버");
        bufs
    });
    testhost::set_port(None);
    // SAFETY: 위에서 만든 상자를 한 번 푼다 (드라이버는 끝났다 — 다음 open 이 칸을 다시 쓴다)
    let blk_rec = unsafe { Box::from_raw(rec) };
    // 붙박이: 같은 가짜 칩을 처음부터
    let mut r = Rec::new(alive);
    r.f.wmi_mgmt = wmi_mgmt;
    let mut b = Builtin(wifi::ath10k::Ath10k::new(r, wifi::ath10k::Files { fw: &fw, board2: &b2 }));
    let rr = scenario(&mut b, &mut |_| bufs);
    drop(api);
    ((rb, blk_rec.tr), (rr, b.0.into_bus().tr), real)
}

fn same_lines(what: &str, a: &[String], b: &[String]) {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x, y, "{what}: {i} 번째 줄이 다르다 (블록 / 붙박이)");
    }
    assert_eq!(a.len(), b.len(), "{what}: 줄 수가 다르다 (블록 / 붙박이)");
}

#[test]
fn block_bus_trace_matches_builtin_start_scan_connect() {
    for wmi_mgmt in [false, true] {
        let ((rb, tb), (rr, tr), real) = run_both(true, wmi_mgmt);
        std::println!("wmi_mgmt={wmi_mgmt} real_fw={real} bus lines={} result={rb:?}", tb.len());
        same_lines("결과", &rb, &rr);
        same_lines("버스 기록", &tb, &tr);
        if real {
            // 진짜 펌웨어의 보드 항목(17aa:0901)이 없을 수 있어 결과는 기록만 비교한다
            continue;
        }
        assert_eq!(rb[0], std::format!("start {:?}", (DEV_READY, 0)));
        assert!(rb.iter().any(|l| l == "assoc_done true"), "{rb:?}");
        assert!(rb.iter().any(|l| l.starts_with("rx_eth 19 ")), "{rb:?}");
        // EC 무선 스위치(Lenovo 17aa:0901) 포트 접근도 같은 차례로 나갔다
        assert!(tb.iter().any(|l| l == "outb 66 80"), "EC 읽기 명령");
        assert!(tb.iter().any(|l| l.starts_with("log ATH.find id=0x003e168c")));
    }
}

#[test]
fn block_start_failure_matches_builtin() {
    let ((rb, tb), (rr, tr), _) = run_both(false, false);
    same_lines("결과", &rb, &rr);
    same_lines("버스 기록", &tb, &tr);
    assert!(rb[0].starts_with(&std::format!("start ({DEV_FAILED}, ")), "{rb:?}");
    assert!(tb.iter().any(|l| l.starts_with("log ATH.stop")));
}

#[test]
fn block_table_shape() {
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // 진입점: 표지·판이 맞을 때만
    assert_eq!(entry(0, 1), 0);
    assert_eq!(entry(ENTRY_MAGIC, 0), 0);
    let t = table();
    assert_eq!((t.magic, t.abi_version, t.size as usize, t.class, t.drv_version), (DRV_MAGIC, ABI_V1, core::mem::size_of::<DrvApi>(), CLASS_WIFI, 1));
    // SAFETY: 표의 이름·장치 표 (이미지 안 상수)
    let (name, ids) = unsafe { (core::slice::from_raw_parts(t.name, t.name_len), core::slice::from_raw_parts(t.ids, t.ids_len)) };
    assert_eq!(name, crate::abi::NAME.as_bytes());
    assert_eq!(ids.iter().map(|i| (i.vendor, i.device)).collect::<Vec<_>>(), crate::abi::IDS.iter().map(|i| (i.vendor, i.device)).collect::<Vec<_>>());
    assert!(ids.iter().all(|i| i.vendor == 0x168C));
    // 붙박이와 같은 자원: BAR0, 4 GiB 아래 DMA 2 MiB, BAR 앞 2 MiB UC
    assert_eq!((t.bar, t.dma_below_4g, t.bar_uc_bytes, t.dma_bytes), (0, 1, 0x20_0000, 512 * 4096));
    assert!(t.reserved.iter().all(|&r| r == 0));
    // 나쁜 호스트 표·빈 자료는 거절
    let rec = Box::into_raw(Box::new(Rec::new(true)));
    let mut api = host_api(rec);
    let (fw, b2) = blobs();
    let files = files_of(&[&fw, &b2]);
    assert_eq!((t.open)(core::ptr::null(), &files), -1);
    assert_eq!((t.open)(&api, core::ptr::null()), -1);
    api.magic = 0;
    assert_eq!((t.open)(&api, &files), -1);
    api.magic = HOST_MAGIC;
    assert_eq!((t.open)(&api, &files_of(&[])), -2, "펌웨어 없음");
    // 칩과 상관없는 선택은 모른다고 답함, begin 은 아무것도 안 함
    assert_eq!((t.set_opt)(drvabi::OPT_RFK_STRICT, 1), 0);
    (t.begin)();
    // ApC 왕복
    let mut a = crate::dot11::Ap::EMPTY;
    a.ssid[..2].copy_from_slice(b"ab");
    (a.ssid_len, a.chan, a.freq, a.rssi, a.sec, a.cap, a.rsn_len) = (2, 6, 2437, -40, 3, 0x411, 4);
    let b = ap_from_c(&ap_to_c(&a));
    assert_eq!((b.ssid, b.ssid_len, b.chan, b.freq, b.rssi, b.sec, b.cap, b.rsn_len), (a.ssid, a.ssid_len, a.chan, a.freq, a.rssi, a.sec, a.cap, a.rsn_len));
    // SAFETY: 위에서 만든 상자
    drop(unsafe { Box::from_raw(rec) });
}

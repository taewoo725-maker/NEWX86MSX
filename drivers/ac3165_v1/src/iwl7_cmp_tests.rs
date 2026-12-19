// made in Kim.T.W. 수정일 : 2026-12-19
//! 블록 = 붙박이 대조: 같은 가짜 칩(위 `FakeBus`)을 두 개 만들어
//! - 붙박이: X86MSX 의 `wifi::iwl7::Iwl7` 를 바로 부르고,
//! - 블록: 이 블록의 드라이버 함수 표(`abi::entry` → `TABLE`)를 호스트 쪽 바꾸개(`drvmgr::wifi::BlockDev`)로 부르고, 칩은 호스트 함수 표(`testhost::host_api`)로 만진다
//!   (= X86MSX 가 USB 의 .DRV 를 켤 때와 같은 길),
//!
//! 둘 다 붙박이 접속 계층(`wifi::dev::WifiLink`)으로 켜기 → 스캔 → 인증·결합 → 4-way → CCMP 위·아래 → 끊김 → 정리 → 끄기를 돌린 뒤
//! 버스 호출(레지스터 읽기·쓰기 값, DMA 읽기·쓰기 내용 지문, 시계, 기다림, 기록 한 줄)을 한 줄씩 비교한다.

use super::*;
use crate::abi::testhost::host_api;
use drvabi::{DrvApi, DrvFiles, ENTRY_MAGIC, FileRef, MAX_FILES};
use std::boxed::Box;
use std::sync::Mutex;
use wifi::dev::WifiDev as _;

/// 블록의 정적 드라이버 칸은 하나 — 표를 쓰는 시험은 한 번에 하나만
static TABLE_LOCK: Mutex<()> = Mutex::new(());

/// 버스 호출 한 번 (종류, 주소·길이, 값·지문)
type Ev = (u8, u64, u64);

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3))
}

/// 가짜 칩 + 버스 호출 기록
struct Rec {
    b: FakeBus,
    tr: Vec<Ev>,
}

impl Rec {
    fn boxed() -> *mut Rec {
        Box::into_raw(Box::new(Rec { b: FakeBus::new(HW_REV_7265D), tr: Vec::new() }))
    }
}

/// `Box::into_raw` 로 만든 기록 (시험 끝까지 풀지 않는다)
#[allow(unsafe_code)]
fn rec<'a>(p: *mut Rec) -> &'a mut Rec {
    // SAFETY: `Rec::boxed` 가 만든 주소, 시험 하나 안에서 한 번에 하나만 빌린다
    unsafe { &mut *p }
}

impl LogSink for Rec {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        let s = std::format!("{a}");
        self.tr.push((12, s.len() as u64, fnv(s.as_bytes())));
        self.b.line(format_args!("{s}"));
    }
}

impl Bus for Rec {
    fn r8(&mut self, off: u32) -> u8 {
        let v = self.b.r8(off);
        self.tr.push((1, off.into(), v.into()));
        v
    }
    fn r16(&mut self, off: u32) -> u16 {
        let v = self.b.r16(off);
        self.tr.push((2, off.into(), v.into()));
        v
    }
    fn r32(&mut self, off: u32) -> u32 {
        let v = self.b.r32(off);
        self.tr.push((3, off.into(), v.into()));
        v
    }
    fn w8(&mut self, off: u32, v: u8) {
        self.tr.push((4, off.into(), v.into()));
        self.b.w8(off, v)
    }
    fn w16(&mut self, off: u32, v: u16) {
        self.tr.push((5, off.into(), v.into()));
        self.b.w16(off, v)
    }
    fn w32(&mut self, off: u32, v: u32) {
        self.tr.push((6, off.into(), v.into()));
        self.b.w32(off, v)
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        self.b.dma_read(off, out);
        self.tr.push((7, off as u64 | (out.len() as u64) << 32, fnv(out)));
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        self.tr.push((8, off as u64 | (data.len() as u64) << 32, fnv(data)));
        self.b.dma_write(off, data)
    }
    fn dma_addr(&self, off: usize) -> u32 {
        self.b.dma_addr(off)
    }
    fn dma_size(&self) -> usize {
        self.b.dma_size()
    }
    fn ms(&mut self) -> u32 {
        let v = self.b.ms();
        self.tr.push((9, 0, v.into()));
        v
    }
    fn delay_us(&mut self, us: u32) {
        self.tr.push((10, 0, us.into()));
        self.b.delay_us(us)
    }
    fn fence(&mut self) {
        self.tr.push((11, 0, 0));
        self.b.fence()
    }
}

/// 붙박이 드라이버용 버스 (같은 기록을 가리킨다)
struct RecPtr(*mut Rec);

impl wifi::dev::LogSink for RecPtr {
    fn line(&mut self, a: core::fmt::Arguments<'_>) {
        rec(self.0).line(a)
    }
}

impl wifi::rtw_io::Bus for RecPtr {
    fn r8(&mut self, off: u32) -> u8 {
        rec(self.0).r8(off)
    }
    fn r16(&mut self, off: u32) -> u16 {
        rec(self.0).r16(off)
    }
    fn r32(&mut self, off: u32) -> u32 {
        rec(self.0).r32(off)
    }
    fn w8(&mut self, off: u32, v: u8) {
        rec(self.0).w8(off, v)
    }
    fn w16(&mut self, off: u32, v: u16) {
        rec(self.0).w16(off, v)
    }
    fn w32(&mut self, off: u32, v: u32) {
        rec(self.0).w32(off, v)
    }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        rec(self.0).dma_read(off, out)
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        rec(self.0).dma_write(off, data)
    }
    fn dma_addr(&self, off: usize) -> u32 {
        rec(self.0).dma_addr(off)
    }
    fn dma_size(&self) -> usize {
        rec(self.0).dma_size()
    }
    fn ms(&mut self) -> u32 {
        rec(self.0).ms()
    }
    fn delay_us(&mut self, us: u32) {
        rec(self.0).delay_us(us)
    }
    fn fence(&mut self) {
        rec(self.0).fence()
    }
}

/// 붙박이 칩 표의 같은 줄
fn built_in_chip() -> &'static wifi::iwl::Chip {
    let c = wifi::iwl::find_chip(0x8086, chip().devices[0]).unwrap();
    assert_eq!((c.devices, c.name, c.label, c.fw_files), (chip().devices, chip().name, chip().label, chip().fw_files), "칩 표 줄이 붙박이와 같다");
    c
}

/// 이 블록의 드라이버 함수 표 (진입점을 거쳐)
fn table() -> &'static DrvApi {
    let p = crate::abi::entry(ENTRY_MAGIC, u64::from(drvabi::ABI_V1));
    assert_ne!(p, 0);
    assert_eq!(p, &crate::abi::TABLE.0 as *const DrvApi as usize);
    &crate::abi::TABLE.0
}

/// 블록을 호스트처럼 연다 (호스트 표·자료 파일은 시험 끝까지 둔다)
fn open_block(r: *mut Rec, fw: &'static [u8]) -> drvmgr::wifi::BlockDev {
    open_api(table(), r, fw)
}

/// 함수 표 `api` (이 크레이트의 표 또는 .DRV 파일에서 올린 표)를 호스트처럼 연다
fn open_api(api: &'static DrvApi, r: *mut Rec, fw: &'static [u8]) -> drvmgr::wifi::BlockDev {
    let host: &'static drvabi::HostApi = Box::leak(Box::new(host_api(r)));
    let lic: &'static [u8] = b"LICENCE (not read by the driver)";
    let mut files = DrvFiles { count: 2, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    files.files[0] = FileRef { ptr: fw.as_ptr(), len: fw.len() };
    files.files[1] = FileRef { ptr: lic.as_ptr(), len: lic.len() };
    let files: &'static DrvFiles = Box::leak(Box::new(files));
    let mut d = drvmgr::wifi::BlockDev::new(api, crate::abi::NAME);
    assert_eq!(d.open(host, files), 0);
    d
}

/// 접속 한 바퀴의 겉 결과
#[derive(Debug, PartialEq)]
struct Out {
    connected_at: u32,
    after_deauth: std::string::String,
    uplink: Vec<Vec<u8>>,
    down: Vec<u8>,
    aps: usize,
}

/// 붙박이 접속 계층으로 한 바퀴 (칩은 이미 켜짐). `r` = 이 칩의 가짜 칩 기록
fn drive<D: wifi::dev::WifiDev>(l: &mut wifi::dev::WifiLink<D>, r: *mut Rec) -> Out {
    use wifi::dev::LinkState as Ls;
    rec(r).b.scan_beacon = Some((beacon(b"HomeAP", 6), 6, 40));
    let (_, mut ap) = setup(b"correct horse", b"correct horse");
    ap.aa = BSSID;
    ap.spa = MAC;
    assert!(l.connect(b"HomeAP", b"correct horse"));
    let (mut seen, mut m4) = (0usize, false);
    let mut uplink = Vec::new();
    let mut t = 0u32;
    while t < 60_000 && l.state() != Ls::Connected {
        t += 1;
        rec(r).b.adv(1);
        l.step(t);
        air(&mut rec(r).b, &mut ap, &mut seen, &mut m4, &mut uplink);
        assert!(!matches!(l.state(), Ls::Failed(_) | Ls::NotFound), "state {:?}", l.state());
    }
    assert_eq!(l.state(), Ls::Connected);
    assert!(m4);
    let connected_at = t;
    let aps = l.dev.aps().len();
    // 위로 (CCMP)
    let mut eth = std::vec![0u8; 14];
    eth[..6].copy_from_slice(&[0xFF; 6]);
    eth[6..12].copy_from_slice(&MAC);
    eth[12..14].copy_from_slice(&[0x08, 0x06]);
    eth.extend_from_slice(&[7u8; 28]);
    assert!(l.tx(&eth));
    air(&mut rec(r).b, &mut ap, &mut seen, &mut m4, &mut uplink);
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
    rec(r).b.inject_frame(&h, 6, 40);
    for _ in 0..2 {
        rec(r).b.adv(1);
        l.dev.poll(0);
    }
    let mut buf = [0u8; 1600];
    let n = l.rx(&mut buf);
    let down = buf[..n].to_vec();
    // 끊김 (deauth) → 정리
    let mut dh = std::vec![0u8; 24];
    dh[0] = 0xC0;
    dh[4..10].copy_from_slice(&MAC);
    dh[10..16].copy_from_slice(&BSSID);
    dh[16..22].copy_from_slice(&BSSID);
    dh.extend_from_slice(&[7, 0]);
    rec(r).b.inject_frame(&dh, 6, 40);
    t += 1;
    rec(r).b.adv(1);
    l.step(t);
    let after_deauth = std::format!("{:?}", l.state());
    l.dev.disassoc();
    for _ in 0..30 {
        rec(r).b.adv(1);
        l.dev.poll(0);
    }
    assert!(l.dev.scan_start(), "다시 찾을 수 있다");
    for _ in 0..30 {
        rec(r).b.adv(1);
        l.dev.poll(0);
    }
    Out { connected_at, after_deauth, uplink, down, aps }
}

/// 두 기록이 한 줄씩 같은가
fn same_trace(what: &str, blk: *mut Rec, bin: *mut Rec) {
    let (a, b) = (&rec(blk).tr, &rec(bin).tr);
    assert!(a.len() > 1000, "{what}: 기록이 너무 적다 ({})", a.len());
    if let Some(i) = (0..a.len().min(b.len())).find(|&i| a[i] != b[i]) {
        let la = rec(blk).b.log.iter().rev().take(3).collect::<Vec<_>>();
        panic!("{what}: 버스 호출 {i} 번째가 다르다: 블록 {:?} / 붙박이 {:?} (블록 마지막 기록 {la:?})", a[i], b[i]);
    }
    assert_eq!(a.len(), b.len(), "{what}: 버스 호출 수");
    assert_eq!(rec(blk).b.log, rec(bin).b.log, "{what}: 기록 글");
    assert_eq!(rec(blk).b.cmds, rec(bin).b.cmds, "{what}: 칩에 보낸 명령");
    assert_eq!(rec(blk).b.tx_frames, rec(bin).b.tx_frames, "{what}: 보낸 프레임");
}

/// 켜기 → 스캔 → 접속 → CCMP → 끊김 → 정리 → 다시 찾기 → 끄기: 블록(.DRV 길) = 붙박이
#[test]
fn block_matches_built_in_through_abi_table() {
    let _g = TABLE_LOCK.lock().unwrap();
    let fw: &'static [u8] = Box::leak(synth(true).into_boxed_slice());
    // 붙박이
    let rb = Rec::boxed();
    let mut d = wifi::iwl7::Iwl7::new(RecPtr(rb), fw, built_in_chip());
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    let mut lb = wifi::dev::WifiLink::new(d, 0xABCD);
    let ob = drive(&mut lb, rb);
    let mac_b = lb.dev.mac();
    lb.dev.power_off();
    // 블록 (드라이버 함수 표 + 호스트 함수 표)
    let rk = Rec::boxed();
    let mut d = open_block(rk, fw);
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    let mut lk = wifi::dev::WifiLink::new(d, 0xABCD);
    let ok = drive(&mut lk, rk);
    let mac_k = lk.dev.mac();
    lk.dev.power_off();
    assert_eq!(lk.dev.state(), wifi::dev::DevState::Off);
    // 겉 결과
    assert_eq!((mac_k, mac_b), (MAC, MAC));
    assert_eq!(ok, ob);
    assert_eq!(ok.after_deauth, std::format!("{:?}", wifi::dev::LinkState::Failed(wifi::dev::FAIL_LINK)));
    assert_eq!(ok.uplink.len(), 1);
    assert_eq!(ok.down.len(), 14 + 8);
    assert_eq!(ok.aps, 1);
    // 버스 기록
    same_trace("synthetic", rk, rb);
}

/// 진짜 `iwlwifi-7265D-29.ucode` 가 있으면 (펌웨어 폴더) 켜기를 같은 길로 대조
#[test]
fn block_matches_built_in_with_real_firmware_if_present() {
    let Some(r) = real_file("iwlwifi-7265D-29.ucode") else { return };
    let _g = TABLE_LOCK.lock().unwrap();
    let fw: &'static [u8] = Box::leak(r.into_boxed_slice());
    let rb = Rec::boxed();
    let mut d = wifi::iwl7::Iwl7::new(RecPtr(rb), fw, built_in_chip());
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    d.power_off();
    let rk = Rec::boxed();
    let mut d = open_block(rk, fw);
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    d.power_off();
    same_trace("real 7265D-29", rk, rb);
    assert_eq!(rec(rk).b.loads, rec(rb).b.loads);
}

/// 드라이버 함수 표의 칸 (호스트 `drvmgr::load::check_table` 이 보는 것 + 이 칩의 값)
#[test]
fn abi_table_is_v1_wifi_for_this_chip() {
    use drvabi::{ABI_V1, CLASS_WIFI, DRV_MAGIC};
    assert_eq!(crate::abi::entry(0, 1), 0, "표지가 아니면 0");
    assert_eq!(crate::abi::entry(ENTRY_MAGIC, 0), 0, "판 0 이면 0");
    assert_ne!(crate::abi::entry(ENTRY_MAGIC, 7), 0, "더 새 호스트도 v1 표를 받는다");
    let t = table();
    assert_eq!((t.magic, t.abi_version, t.size as usize, t.class, t.drv_version), (DRV_MAGIC, ABI_V1, core::mem::size_of::<DrvApi>(), CLASS_WIFI, 1));
    #[allow(unsafe_code)]
    // SAFETY: 표가 가리키는 이미지 안 상수 (이름 글·장치 표)
    let (name, ids) = unsafe { (core::str::from_utf8(core::slice::from_raw_parts(t.name, t.name_len)).unwrap(), core::slice::from_raw_parts(t.ids, t.ids_len)) };
    assert_eq!(name, chip().label);
    let want: Vec<(u16, u16)> = chip().devices.iter().map(|&d| (0x8086, d)).collect();
    assert_eq!(ids.iter().map(|i| (i.vendor, i.device)).collect::<Vec<_>>(), want);
    // 붙박이 `wifisvc` 와 같은 자원: BAR0 · UC 8 KiB · DMA 1.5 MiB (4 GiB 아래)
    assert_eq!((t.bar, t.bar_uc_bytes, t.dma_bytes, t.dma_below_4g), (0, 0x2000, wifi::iwl7::DMA_NEED as u64, 1));
    assert_eq!(DMA_NEED, wifi::iwl7::DMA_NEED);
    assert!(t.reserved.iter().all(|&x| x == 0));
    // 모르는 고르기는 0
    assert_eq!((t.set_opt)(drvabi::OPT_RFK_STRICT, 1), 0);
}

/// 호스트가 잘못 불러도 멈추지 않는다 (DMA 모자람·자료 없음·열기 전 부르기)
#[test]
fn abi_open_rejects_bad_host_and_small_dma() {
    let _g = TABLE_LOCK.lock().unwrap();
    let t = table();
    let files = DrvFiles { count: 0, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    assert_eq!((t.open)(core::ptr::null(), &files), -1);
    // DMA 가 모자란 호스트
    let r = Rec::boxed();
    rec(r).b.dma.truncate(DMA_NEED - 4096);
    let host: &'static drvabi::HostApi = Box::leak(Box::new(host_api(r)));
    assert_eq!((t.open)(host, &files), -3);
    // 펌웨어 없이 열면 켜기가 "파일 없음"으로 실패한다 (멈추지 않음)
    let r = Rec::boxed();
    let host: &'static drvabi::HostApi = Box::leak(Box::new(host_api(r)));
    let files: &'static DrvFiles = Box::leak(Box::new(files));
    assert_eq!((t.open)(host, files), 0);
    assert_eq!(drvmgr::wifi::dev_state((t.start)()), wifi::dev::DevState::Failed(FAIL_FWFILE));
    assert!(rec(r).b.log.iter().any(|l| l.contains("IWL7.fw res=fail why=missing")));
    (t.power_off)();
}

// ---------------------------------------------------------------- 빌드한 .DRV 파일 그대로 (호스트 = Windows x64, efiapi = win64)
#[cfg(all(windows, target_arch = "x86_64"))]
#[allow(unsafe_code)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, ty: u32, prot: u32) -> *mut core::ffi::c_void;
}

/// 실행할 수 있는 메모리 (시험 끝까지 풀지 않음)
#[cfg(all(windows, target_arch = "x86_64"))]
#[allow(unsafe_code)]
fn exec_mem(n: usize) -> &'static mut [u8] {
    // SAFETY: MEM_COMMIT|MEM_RESERVE, PAGE_EXECUTE_READWRITE
    let p = unsafe { VirtualAlloc(core::ptr::null_mut(), n, 0x3000, 0x40) }.cast::<u8>();
    assert!(!p.is_null());
    // SAFETY: 방금 받은 n 바이트
    unsafe { core::slice::from_raw_parts_mut(p, n) }
}

/// `tools\build_drv.ps1` 이 만든 `<블록>_v1.DRV` (환경 변수 `DRV_FILE` 이 있으면 그 파일) 를 X86MSX 의 PE 적재기(`drvmgr::load`)로 올려
/// 붙박이 드라이버와 같은 한 바퀴를 돌리고 버스 기록을 대조한다. 파일이 없으면 건너뜀.
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
#[allow(unsafe_code)]
fn built_drv_file_matches_built_in() {
    // 크레이트 이름 `drv-ac3165-v1` → 블록 `AC3165`, 파일 `AC3165_v1.DRV`
    let block = env!("CARGO_PKG_NAME").trim_start_matches("drv-").trim_end_matches("-v1").to_uppercase();
    let stem = std::format!("{block}_v1");
    let path = std::env::var("DRV_FILE").unwrap_or_else(|_| std::format!("{}/../../../무선랜에 관한 모든것/블록/WIFI/{block}/{stem}.DRV", env!("CARGO_MANIFEST_DIR")));
    let Ok(img) = std::fs::read(&path) else {
        std::eprintln!("{path} 이 없어 건너뜀");
        return;
    };
    let img: &'static [u8] = Box::leak(img.into_boxed_slice());
    let info = drvmgr::pe::parse(img).unwrap();
    // 다른 종류로 올리려 하면 거절
    // SAFETY: 실행 메모리, 시험 끝까지 둔다. 이 파일은 방금 이 크레이트에서 빌드한 것
    let e = unsafe { drvmgr::load::load(img, exec_mem(info.image_size), drvabi::CLASS_LAN) };
    assert!(matches!(e, Err(drvmgr::load::LoadErr::Class { want: 4, got: 1 })), "종류 검사");
    // SAFETY: 위와 같음
    let l = unsafe { drvmgr::load::load(img, exec_mem(info.image_size), drvabi::CLASS_WIFI) }.unwrap();
    assert_eq!((l.abi, l.class, l.name), (1, drvabi::CLASS_WIFI, chip().label));
    assert_eq!(l.ids.iter().map(|i| (i.vendor, i.device)).collect::<Vec<_>>(), chip().devices.iter().map(|&d| (0x8086u16, d)).collect::<Vec<_>>());
    assert_eq!((l.api.bar, l.api.dma_below_4g, l.api.bar_uc_bytes, l.api.dma_bytes), (0, 1, 0x2000, DMA_NEED as u64));
    std::eprintln!("{stem}.DRV loaded: image {} bytes, {} relocations", l.image_size, l.relocs);
    let fw: &'static [u8] = Box::leak(synth(true).into_boxed_slice());
    // 붙박이
    let rb = Rec::boxed();
    let mut d = wifi::iwl7::Iwl7::new(RecPtr(rb), fw, built_in_chip());
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    let mut lb = wifi::dev::WifiLink::new(d, 0xABCD);
    let ob = drive(&mut lb, rb);
    lb.dev.power_off();
    // .DRV
    let rk = Rec::boxed();
    let mut d = open_api(l.api, rk, fw);
    assert_eq!(d.start(), wifi::dev::DevState::Ready);
    let mut lk = wifi::dev::WifiLink::new(d, 0xABCD);
    let ok = drive(&mut lk, rk);
    lk.dev.power_off();
    assert_eq!(ok, ob);
    same_trace(".DRV synthetic", rk, rb);
    // 진짜 펌웨어 켜기
    if let Some(r) = real_file("iwlwifi-7265D-29.ucode") {
        let fw: &'static [u8] = Box::leak(r.into_boxed_slice());
        let rb = Rec::boxed();
        let mut d = wifi::iwl7::Iwl7::new(RecPtr(rb), fw, built_in_chip());
        assert_eq!(d.start(), wifi::dev::DevState::Ready);
        d.power_off();
        let rk = Rec::boxed();
        let mut d = open_api(l.api, rk, fw);
        assert_eq!(d.start(), wifi::dev::DevState::Ready);
        d.power_off();
        same_trace(".DRV real 7265D-29", rk, rb);
        std::eprintln!("{stem}.DRV == built-in iwl7 (synthetic run + real firmware start)");
    }
}

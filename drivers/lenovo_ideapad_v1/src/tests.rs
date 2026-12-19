// made in Kim.T.W. 수정일 : 2026-12-19
//! 시험: 표 확인 · 블록 순서 = 내장 순서(포트 기록 비교) · 이상한 입력에서 패닉하지 않음 · 실제 연결 길(`drvmgr::board::BoardBlock` + `hal::board_hook`)

use std::boxed::Box;
use std::cell::{Cell, RefCell};
use std::format;
use std::string::String;
use std::vec::Vec;

use drvabi::board::*;
use drvmgr::board::{BoardBlock, BoardIo, HostSlot, PowerOff, Probe, smbios_facts};
use hal::board_hook::{self, BoardHooks, HookOff, OffInfo as HOff, PortIo};

use crate::abi;
use crate::hw::{Hw, delay_ms, off_sequence};

/// 기록 줄 하나 더하기 (이어지는 기다림은 합친다 — 내장은 2 초 한 번, 블록은 0.5 초씩 나눠 기다리므로)
pub fn push(v: &mut Vec<String>, s: String) {
    if let Some(rest) = s.strip_prefix("wait ")
        && let Some(last) = v.last_mut()
        && let Some(p) = last.strip_prefix("wait ")
    {
        *last = format!("wait {}", p.parse::<u64>().unwrap_or(0) + rest.parse::<u64>().unwrap_or(0));
        return;
    }
    v.push(s);
}

/// 내장 쪽 가짜 (`hal::board_hook::PortIo`)
pub struct HalRec {
    pub log: Vec<String>,
    pub sci: bool,
    pub cnt0: u16,
}
impl PortIo for HalRec {
    fn inw(&mut self, port: u16) -> u16 {
        push(&mut self.log, format!("inw {port:#x}"));
        if port == self.cnt0 { u16::from(self.sci) } else { 0 }
    }
    fn outw(&mut self, port: u16, v: u16) {
        push(&mut self.log, format!("outw {port:#x} {v:#x}"));
    }
    fn outb(&mut self, port: u16, v: u8) {
        push(&mut self.log, format!("outb {port:#x} {v:#x}"));
        if port == 0xB2 && v == 0xA0 {
            self.sci = true;
        }
    }
    fn stall_us(&mut self, us: u32) {
        push(&mut self.log, format!("wait {us}"));
    }
}

/// 블록 쪽 가짜 (`drvmgr::board::BoardIo`) — 호스트 표의 포트 칸을 거쳐 온다
pub struct IoRec {
    pub log: RefCell<Vec<String>>,
    pub sci: Cell<bool>,
    pub cnt0: u16,
    pub clock_us: Cell<u64>,
}
// SAFETY 아님: 시험은 한 스레드에서만 쓴다 (`&'static dyn BoardIo` 를 만들려고 Sync 를 약속)
unsafe impl Sync for IoRec {}
impl IoRec {
    pub fn new(cnt0: u16, sci: bool) -> &'static IoRec {
        Box::leak(Box::new(IoRec { log: RefCell::new(Vec::new()), sci: Cell::new(sci), cnt0, clock_us: Cell::new(0) }))
    }
    fn p(&self, s: String) {
        push(&mut self.log.borrow_mut(), s);
    }
    pub fn lines(&self) -> Vec<String> {
        self.log.borrow().iter().filter(|l| !l.starts_with("log ")).cloned().collect()
    }
}
impl BoardIo for IoRec {
    fn inb(&self, port: u16) -> u8 {
        self.p(format!("inb {port:#x}"));
        0
    }
    fn inw(&self, port: u16) -> u16 {
        self.p(format!("inw {port:#x}"));
        if port == self.cnt0 { u16::from(self.sci.get()) } else { 0 }
    }
    fn inl(&self, _: u16) -> u32 {
        0
    }
    fn outb(&self, port: u16, v: u8) {
        self.p(format!("outb {port:#x} {v:#x}"));
        if port == 0xB2 && v == 0xA0 {
            self.sci.set(true);
        }
    }
    fn outw(&self, port: u16, v: u16) {
        self.p(format!("outw {port:#x} {v:#x}"));
    }
    fn outl(&self, _: u16, _: u32) {}
    fn mmio_r32(&self, _: u64) -> u32 {
        0
    }
    fn mmio_w32(&self, _: u64, _: u32) {}
    fn ms(&self) -> u32 {
        (self.clock_us.get() / 1000) as u32
    }
    fn delay_us(&self, us: u32) {
        self.clock_us.set(self.clock_us.get() + u64::from(us));
        self.p(format!("wait {us}"));
    }
    fn log(&self, line: &[u8]) {
        self.log.borrow_mut().push(format!("log {}", String::from_utf8_lossy(line)));
    }
}

/// 이 블록을 본체처럼 올린다 (PE 적재만 빼고: 표 → `BoardBlock::open`)
pub fn open_block(io: &'static IoRec) -> BoardBlock {
    let t: &'static abi::Table = Box::leak(Box::new(abi::table()));
    let p = abi::test_entry(t);
    assert_ne!(p, 0);
    // SAFETY: `entry` 가 돌려준 정적 표 (BoardApi 는 DrvApi 와 같은 크기 — drvabi const 검사)
    let api: &'static drvabi::DrvApi = unsafe { &*(p as *const drvabi::DrvApi) };
    let slot: &'static HostSlot = Box::leak(Box::new(HostSlot::new(io))).init();
    let files: &'static drvabi::DrvFiles = Box::leak(Box::new(drvabi::DrvFiles { count: 0, _pad: 0, files: [drvabi::FileRef { ptr: core::ptr::null(), len: 0 }; drvabi::MAX_FILES] }));
    // SAFETY: 위 표는 이 블록의 정적 표 (규칙대로 만든 것)
    unsafe { BoardBlock::open(api, slot, files) }.expect("open")
}

/// SMBIOS 구조 표 (형식 1 + 형식 2 + 끝)
pub fn smbios(vendor: &str, product: &str, version: &str, board: &str) -> Vec<u8> {
    let mut t = Vec::new();
    let mut h = std::vec![0u8; 0x1B];
    (h[0], h[1], h[2], h[3]) = (1, 0x1B, 1, 0);
    (h[4], h[5], h[6], h[7]) = (1, 2, 3, 4);
    t.extend_from_slice(&h);
    for s in [vendor, product, version, "SN"] {
        t.extend_from_slice(s.as_bytes());
        t.push(0);
    }
    t.push(0);
    t.extend_from_slice(&[2, 8, 2, 0, 1, 2, 3, 4]);
    for s in ["BV", board, "v", "s"] {
        t.extend_from_slice(s.as_bytes());
        t.push(0);
    }
    t.push(0);
    t.extend_from_slice(&[127, 4, 0xFF, 0xFF, 0, 0]);
    t
}

pub fn facts(vendor: &str, product: &str, version: &str, sub_host: u32, sub_audio: u32) -> BoardFacts {
    let mut f = BoardFacts::EMPTY;
    smbios_facts(&smbios(vendor, product, version, "B"), &mut f);
    (f.sub_host, f.sub_audio) = (sub_host, sub_audio);
    f
}

pub fn to_hal(i: &OffInfo) -> HOff {
    HOff { smi: i.smi, enable: i.enable, evt: i.evt, evt_len: i.evt_len, cnt: i.cnt, gpe: i.gpe, gpe_len: i.gpe_len, slp: (i.slp[0], i.slp[1]) }
}

/// FADT 모양 여러 벌 (2번 PC 실측 값 포함)
pub fn variants() -> Vec<OffInfo> {
    let base = OffInfo { smi: 0xB2, enable: 0xA0, evt_len: 4, evt: [0x1800, 0], cnt: [0x1804, 0], gpe: [0x1880, 0], gpe_len: [32, 0], slp: [7, 0], wait_ms: 2000 };
    let mut v = std::vec![base];
    v.push(OffInfo { smi: 0, enable: 0, ..base }); // SMI 없음
    v.push(OffInfo { evt_len: 0, ..base }); // 깨우기 신호 없음
    v.push(OffInfo { evt: [0x400, 0x410], cnt: [0x404, 0x414], gpe: [0x420, 0x440], gpe_len: [8, 4], slp: [5, 5], ..base }); // 둘씩
    v.push(OffInfo { gpe_len: [3, 1], ..base }); // 홀수·너무 짧은 GPE
    v.push(OffInfo { wait_ms: 500, ..base });
    v
}

/// 블록 순서 = 내장 순서 (포트 기록이 줄 하나까지 같다) — 블록 표(실제 연결 길)를 거쳐서
pub fn off_sequence_matches_builtin(expect_done: bool) {
    for (n, info) in variants().into_iter().enumerate() {
        for sci in [false, true] {
            let mut hal = HalRec { log: Vec::new(), sci, cnt0: info.cnt[0] };
            board_hook::off_sequence(&mut hal, &to_hal(&info), info.wait_ms * 1000);
            let io = IoRec::new(info.cnt[0], sci);
            let b = open_block(io);
            let r = b.power_off(&info);
            assert_eq!(r == PowerOff::Done, expect_done, "variant {n}");
            if expect_done {
                assert_eq!(io.lines(), hal.log, "variant {n} sci={sci}");
            } else {
                assert!(io.lines().is_empty(), "variant {n}: 이 블록은 직접 끄기를 하지 않는다");
            }
        }
    }
    // 전원 레지스터를 모르면 아무것도 안 하고 내장 순서로 돌려보낸다
    let io = IoRec::new(0, false);
    let b = open_block(io);
    let mut i = variants()[0];
    i.cnt = [0, 0];
    assert_eq!(b.power_off(&i), PowerOff::NotMine);
    assert!(io.lines().is_empty());
}

/// 끝내기에서 지나친 값(wait_ms 가 아주 큼·모든 포트 0 …)에도 한도 안에서 끝난다 (패닉·무한 반복 없음)
pub fn off_sequence_is_bounded() {
    let mut i = variants()[0];
    i.wait_ms = u32::MAX;
    i.evt_len = 255;
    i.gpe_len = [255, 255];
    i.slp = [255, 255];
    i.cnt = [0xFFFF, 0xFFFF];
    i.evt = [0xFFFF, 0xFFFF];
    i.gpe = [0xFFFF, 0xFFFF];
    // SCI_EN 이 영영 안 켜지는 PC (읽으면 늘 0, SMI 로도 안 켜짐)
    i.smi = 0x77;
    let io = IoRec::new(0xFFFF, false);
    let b = open_block(io);
    let r = b.power_off(&i);
    assert_eq!(r, PowerOff::Done);
    let waited: u64 = io.lines().iter().filter_map(|l| l.strip_prefix("wait ")).map(|n| n.parse::<u64>().unwrap_or(0)).sum();
    assert!(waited <= 10_000_000 + 3_000_000 + 1000, "기다림 합 {waited} us 는 13 초 안: SCI_EN 기다림 최대 3 초 + 끝 기다림 최대 10 초");
    let _ = (off_sequence as fn(&mut dyn Hw, &OffInfo), delay_ms as fn(&mut dyn Hw, u32));
}

// ---------------------------------------------------------------- 실제 연결 길: hal 에 블록 알리기 (shell 연결부와 같은 코드)
static BLK: core::sync::atomic::AtomicPtr<BoardBlock> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

fn blk() -> Option<&'static BoardBlock> {
    // SAFETY: 시험이 한 번 넣어 둔 상자 (끝까지 산다) 또는 널
    unsafe { BLK.load(core::sync::atomic::Ordering::Acquire).as_ref() }
}

fn hook_power_off(a: &HOff, wait_ms: u32) -> HookOff {
    let Some(b) = blk() else { return HookOff::NotMine };
    let i = OffInfo { smi: a.smi, enable: a.enable, evt_len: a.evt_len, evt: a.evt, cnt: a.cnt, gpe: a.gpe, gpe_len: a.gpe_len, slp: [a.slp.0, a.slp.1], wait_ms };
    if b.power_off(&i) == PowerOff::Done { HookOff::Done } else { HookOff::NotMine }
}

fn hook_thermal(temp: i32, now: u32, top: u32, floor: u32) -> Option<u32> {
    blk()?.thermal(&ThermIn { temp_c: temp, now, top, floor }, 1000)
}

fn hook_wifi(op: u32) -> i32 {
    blk().and_then(|b| b.wifi_switch(op)).unwrap_or(-1)
}

/// shell 이 부팅 때 하는 일: 블록을 고르고(`probe`) 계획으로 `BoardHooks` 를 만들어 hal 에 알린다.
pub fn install(b: BoardBlock, f: &BoardFacts) -> Option<&'static BoardHooks> {
    let Probe::Mine(plan) = b.probe(f) else { return None };
    BLK.store(Box::leak(Box::new(b)), core::sync::atomic::Ordering::Release);
    let h: &'static BoardHooks = Box::leak(Box::new(BoardHooks {
        off_mode: plan.off_mode,
        off_wait_ms: plan.off_wait_ms,
        power_off: Some(hook_power_off),
        thermal: (plan.flags & PLAN_THERMAL != 0).then_some(hook_thermal as board_hook::ThermalFn),
        wifi_switch: (plan.flags & PLAN_WIFI_SWITCH != 0).then_some(hook_wifi as fn(u32) -> i32),
    }));
    board_hook::set_hooks(h);
    Some(h)
}

/// 이 블록은 프로그램에 하나 있는 상태(호스트 표 주소·전역 hal 표)를 쓰므로 시험을 한 번에 하나씩 돌린다
pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- IdeaPad 310 고유 시험
/// 가짜 EC (ACPI EC 포트 0x62·0x66, 리눅스 ideapad VPC 규약): EC RAM 0x00=VCMD, 0x01=VDAT, 0xA3=OSTY. VCMD 를 쓰면 EC 가 처리하고 0 으로 지운다.
pub struct EcIo {
    pub ram: RefCell<[u8; 256]>,
    pub rf: Cell<u8>,
    pub wifi: Cell<u8>,
    phase: Cell<u8>, // 0 대기 1 읽기주소 2 쓰기주소 3 쓰기자료
    addr: Cell<u8>,
    obf: Cell<Option<u8>>,
    pub dead: bool,
    pub clock_us: Cell<u64>,
    pub log: RefCell<Vec<String>>,
}
// SAFETY 아님: 시험은 한 스레드에서만 쓴다
unsafe impl Sync for EcIo {}
impl EcIo {
    pub fn new(rf: u8, wifi: u8, osty: u8, dead: bool) -> &'static EcIo {
        let mut ram = [0u8; 256];
        ram[0xA3] = osty;
        Box::leak(Box::new(EcIo { ram: RefCell::new(ram), rf: Cell::new(rf), wifi: Cell::new(wifi), phase: Cell::new(0), addr: Cell::new(0), obf: Cell::new(None), dead, clock_us: Cell::new(0), log: RefCell::new(Vec::new()) }))
    }
}
impl BoardIo for EcIo {
    fn inb(&self, port: u16) -> u8 {
        let v = match port {
            0x66 => u8::from(self.obf.get().is_some() && !self.dead) | if self.dead { 2 } else { 0 },
            0x62 => self.obf.take().unwrap_or(0),
            _ => 0,
        };
        self.log.borrow_mut().push(format!("inb {port:#x}"));
        v
    }
    fn outb(&self, port: u16, v: u8) {
        self.log.borrow_mut().push(format!("outb {port:#x} {v:#x}"));
        if self.dead {
            return;
        }
        match (port, self.phase.get()) {
            (0x66, _) => self.phase.set(match v {
                0x80 => 1,
                0x81 => 2,
                _ => 0,
            }),
            (0x62, 1) => {
                self.obf.set(Some(self.ram.borrow()[usize::from(v)]));
                self.phase.set(0);
            }
            (0x62, 2) => {
                self.addr.set(v);
                self.phase.set(3);
            }
            (0x62, 3) => {
                let a = self.addr.get();
                self.ram.borrow_mut()[usize::from(a)] = v;
                if a == 0 && v != 0 {
                    let d = self.ram.borrow()[1];
                    match v {
                        0x23 => self.ram.borrow_mut()[1] = self.rf.get(),
                        0x14 => self.ram.borrow_mut()[1] = self.wifi.get(),
                        0x24 => self.rf.set(d),
                        0x15 => self.wifi.set(d),
                        _ => {}
                    }
                    self.ram.borrow_mut()[0] = 0;
                }
                self.phase.set(0);
            }
            _ => {}
        }
    }
    fn inw(&self, _: u16) -> u16 {
        0
    }
    fn inl(&self, _: u16) -> u32 {
        0
    }
    fn outw(&self, _: u16, _: u16) {}
    fn outl(&self, _: u16, _: u32) {}
    fn mmio_r32(&self, _: u64) -> u32 {
        0
    }
    fn mmio_w32(&self, _: u64, _: u32) {}
    fn ms(&self) -> u32 {
        (self.clock_us.get() / 1000) as u32
    }
    fn delay_us(&self, us: u32) {
        self.clock_us.set(self.clock_us.get() + u64::from(us));
    }
    fn log(&self, _: &[u8]) {}
}

fn open_ec(ec: &'static EcIo) -> BoardBlock {
    let t: &'static abi::Table = Box::leak(Box::new(abi::table()));
    let p = abi::test_entry(t);
    // SAFETY: 정적 표 (BoardApi 는 DrvApi 와 같은 크기)
    let api: &'static drvabi::DrvApi = unsafe { &*(p as *const drvabi::DrvApi) };
    let slot: &'static HostSlot = Box::leak(Box::new(HostSlot::new(ec))).init();
    let files: &'static drvabi::DrvFiles = Box::leak(Box::new(drvabi::DrvFiles { count: 0, _pad: 0, files: [drvabi::FileRef { ptr: core::ptr::null(), len: 0 }; drvabi::MAX_FILES] }));
    // SAFETY: 이 블록의 정적 표
    unsafe { BoardBlock::open(api, slot, files) }.expect("open")
}

#[test]
fn probe_picks_only_80tv() {
    let _g = lock();
    let io = IoRec::new(0, false);
    let b = open_block(io);
    let idea = facts("LENOVO", "80TV", "Lenovo ideapad 310-15IKB", 0x3811_17AA, 0);
    let Probe::Mine(p) = b.probe(&idea) else { panic!("idea") };
    assert_eq!((p.off_mode, p.off_wait_ms, p.flags), (OFF_DIRECT_CLEAR, 2000, PLAN_WIFI_SWITCH));
    for f in [
        facts("LENOVO", "82DQ", "Lenovo V14-ARE", 0x3811_17AA, 0),
        facts("LG Electronics", "16Z90S-GA5VK", "", 0x051E_1854, 0),
        facts("", "80TV", "", 0, 0),
        BoardFacts::EMPTY,
    ] {
        assert_eq!(b.probe(&f), Probe::NotMine);
    }
}

#[test]
fn off_matches_builtin() {
    let _g = lock();
    off_sequence_matches_builtin(true);
    off_sequence_is_bounded();
}

fn arm(ec: &'static EcIo) -> BoardBlock {
    let b = open_ec(ec);
    assert!(matches!(b.probe(&facts("LENOVO", "80TV", "", 0, 0)), Probe::Mine(_)));
    b
}

#[test]
fn ec_wifi_on_turns_rf_and_wifi_on() {
    let _g = lock();
    // BIOS 기본: 무선 꺼짐(rf 0, wifi 0), OSTY 0
    let ec = EcIo::new(0, 0, 0, false);
    let b = arm(ec);
    assert_eq!(b.wifi_switch(WIFI_SW_READ), Some(0));
    assert_eq!(b.wifi_switch(WIFI_SW_ON), Some(1));
    assert_eq!((ec.rf.get(), ec.wifi.get()), (1, 1));
    assert_eq!(ec.ram.borrow()[0xA3] & 7, 6, "OSTY = Windows 2015");
    assert_eq!(b.wifi_switch(WIFI_SW_READ), Some(1));
    // 이미 켜져 있고 OSTY 가 6 이면 아무것도 쓰지 않는다 (쓰기 명령 0x81 없음)
    let ec = EcIo::new(1, 1, 6, false);
    let b = arm(ec);
    ec.log.borrow_mut().clear();
    assert_eq!(b.wifi_switch(WIFI_SW_ON), Some(1));
    // 읽기 명령(0x80)과 VCMD 쓰기(0x81)는 읽기 명령 0x23·0x14 를 EC 에 보내는 것뿐 — 켜기 명령 0x24·0x15 는 없어야 한다
    let log = ec.log.borrow().clone();
    let writes: Vec<_> = log.iter().filter(|l| l.starts_with("outb 0x62")).collect();
    assert!(!writes.iter().any(|l| l.ends_with(" 0x24") || l.ends_with(" 0x15")), "이미 켜진 PC 에 켜기 명령을 쓰지 않는다: {writes:?}");
}

#[test]
fn ec_first_port_ops_follow_the_linux_protocol() {
    let _g = lock();
    // 리눅스·내장 `ec_wifi_on` 의 첫 걸음: OSTY(EC RAM 0xA3) 읽기 = 대기 → 0x80 → 대기 → 주소 0xA3 → 대기(OBF) → 자료 읽기
    let ec = EcIo::new(1, 1, 6, false);
    let b = arm(ec);
    ec.log.borrow_mut().clear();
    let _ = b.wifi_switch(WIFI_SW_ON);
    let log = ec.log.borrow().clone();
    assert_eq!(&log[..6], ["inb 0x66", "outb 0x66 0x80", "inb 0x66", "outb 0x62 0xa3", "inb 0x66", "inb 0x62"].map(String::from));
}

#[test]
fn dead_ec_gives_up_within_the_limit() {
    let _g = lock();
    // EC 가 영영 바쁨 → 0.2 초 × 몇 번 안에 포기하고 "못 켬/모름" 을 돌려준다 (무한 반복 없음)
    let ec = EcIo::new(0, 0, 0, true);
    let b = arm(ec);
    assert_eq!(b.wifi_switch(WIFI_SW_READ), Some(-3));
    assert_eq!(b.wifi_switch(WIFI_SW_ON), Some(0));
    assert!(ec.clock_us.get() < 3_000_000, "총 기다림 {} us", ec.clock_us.get());
    // 모르는 명령
    let ec = EcIo::new(0, 0, 0, false);
    let b = arm(ec);
    assert_eq!(b.wifi_switch(7), Some(-1));
}
#[test]
fn through_hal_hooks() {
    let _g = lock();
    board_hook::clear_hooks();
    let ec = EcIo::new(0, 0, 0, false);
    let f = facts("LENOVO", "80TV", "Lenovo ideapad 310-15IKB", 0x3811_17AA, 0);
    let h = install(open_ec(ec), &f).expect("hooks");
    assert!(h.wifi_switch.is_some() && h.thermal.is_none());
    assert_eq!(board_hook::wifi_switch_on(), Some(true));
    assert_eq!((ec.rf.get(), ec.wifi.get()), (1, 1));
    // EC 가 죽은 PC: 블록이 "못 켬" 을 알리면 hal 은 Some(false) → 내장 EC 길을 또 돌리지 않는다
    let ec2 = EcIo::new(0, 0, 0, true);
    install(open_ec(ec2), &f).expect("hooks");
    assert_eq!(board_hook::wifi_switch_on(), Some(false));
    board_hook::clear_hooks();
}

#[test]
fn table_header_is_board() {
    let _g = lock();
    let t = abi::table();
    assert_eq!((t.0.magic, t.0.class, t.0.abi_version, t.0.ids_len), (drvabi::DRV_MAGIC, drvabi::CLASS_BOARD, 1, 0));
    assert_eq!(t.0.size as usize, core::mem::size_of::<drvabi::DrvApi>());
}

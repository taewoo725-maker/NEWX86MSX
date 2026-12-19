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

// ---------------------------------------------------------------- LG 고유 시험
#[test]
fn probe_picks_only_lg() {
    let _g = lock();
    let io = IoRec::new(0, false);
    let b = open_block(io);
    let gram = facts("LG Electronics", "16Z90S-GA5VK", "0.1", 0x051E_1854, 0x051E_1854);
    let Probe::Mine(p) = b.probe(&gram) else { panic!("gram") };
    assert_eq!((p.off_mode, p.off_wait_ms, p.flags), (OFF_DIRECT_CLEAR, 2000, PLAN_THERMAL));
    // 이름이 다른 LG(10번 15ZB95N)나 SMBIOS 글이 없는 PC 도 하위 회사가 LG 면 내 일
    assert!(matches!(b.probe(&facts("LG Electronics", "15ZB95N-GP5KL", "", 0, 0)), Probe::Mine(_)));
    assert!(matches!(b.probe(&facts("", "", "", 0x0A0B_1854, 0)), Probe::Mine(_)));
    assert!(matches!(b.probe(&facts("", "", "", 0, 0x0A0B_1854)), Probe::Mine(_)));
    // 다른 PC 는 내 일이 아니다 (내장 표가 그대로 정한다)
    for f in [
        facts("LENOVO", "82DQ", "Lenovo V14-ARE", 0x3811_17AA, 0),
        facts("Dell Inc.", "Inspiron 15 3511", "", 0x0A61_1028, 0x0A61_1028),
        facts("QEMU", "Standard PC", "pc-q35", 0x1100_1AF4, 0),
        facts("ASUS", "B860M", "", 0x8694_1043, 0),
        BoardFacts::EMPTY,
        facts("", "", "", 0xFFFF_FFFF, 0xFFFF_FFFF),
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

#[test]
fn thermal_equals_builtin_everywhere() {
    let _g = lock();
    let io = IoRec::new(0, false);
    let b = open_block(io);
    for temp in -20..=130 {
        for top in [20u32, 33, 45, 80] {
            for now in 20..=top {
                let want = board_hook::heat_next(temp, now, top);
                assert_eq!(b.thermal(&ThermIn { temp_c: temp, now, top, floor: board_hook::CAP_FLOOR }, 1000), Some(want), "temp {temp} now {now} top {top}");
            }
        }
    }
    // 말이 안 되는 입력은 코어 기본 (패닉 없음)
    for t in [
        ThermIn { temp_c: 70, now: 40, top: 10, floor: 20 },
        ThermIn { temp_c: 70, now: 40, top: 45, floor: 0 },
        ThermIn { temp_c: 70, now: u32::MAX, top: 45, floor: 20 },
        ThermIn { temp_c: i32::MIN, now: 30, top: u32::MAX, floor: 20 },
    ] {
        assert_eq!(b.thermal(&t, 1000), None);
    }
    assert_eq!(b.wifi_switch(1), Some(-1), "무선 스위치 일은 없다");
}

#[test]
fn through_hal_hooks_block_first_builtin_second() {
    let _g = lock();
    board_hook::clear_hooks();
    let io = IoRec::new(0x1804, false);
    let f = facts("LG Electronics", "16Z90S-GA5VK", "", 0x051E_1854, 0);
    install(open_block(io), &f).expect("hooks");
    let info = variants()[0];
    // 블록이 끝내기를 한다 → hal 은 내장 순서를 건너뛴다
    assert!(board_hook::run_block_off(&to_hal(&info)));
    let mut hal = HalRec { log: Vec::new(), sci: false, cnt0: 0x1804 };
    board_hook::off_sequence(&mut hal, &to_hal(&info), 2_000_000);
    assert_eq!(io.lines(), hal.log);
    // 직접 끄기 판정: 내장 표가 아니라고 해도 블록이 더한다
    assert!(board_hook::direct_off_wanted(false));
    // 열: 블록 값이 확인을 거쳐 쓰인다 (LG 문턱 = 내장 문턱)
    for temp in [30, 50, 56, 66, 90] {
        assert_eq!(board_hook::next_cap(temp, 30, 45), board_hook::heat_next(temp, 30, 45));
    }
    // 무선 스위치는 플래그가 없어 hal 이 부르지 않는다
    assert!(board_hook::wifi_switch_on().is_none());
    board_hook::clear_hooks();
}

#[test]
fn table_header_is_board() {
    let _g = lock();
    let t = abi::table();
    assert_eq!((t.0.magic, t.0.class, t.0.abi_version, t.0.ids_len, t.0.bar), (drvabi::DRV_MAGIC, drvabi::CLASS_BOARD, 1, 0, 0xFFFF_FFFF));
    assert_eq!(t.0.size as usize, core::mem::size_of::<drvabi::DrvApi>());
    assert_eq!(abi::test_entry(Box::leak(Box::new(abi::table()))) % 8, 0);
    // 표지가 다르면 표를 주지 않는다 (펌웨어가 실수로 실행해도 아무것도 안 함)
    let tt: &'static abi::Table = Box::leak(Box::new(abi::table()));
    assert_eq!(abi::entry(tt, 0, 1), 0);
    assert_eq!(abi::entry(tt, drvabi::ENTRY_MAGIC, 0), 0);
    assert_ne!(abi::entry(tt, drvabi::ENTRY_MAGIC, 9), 0, "더 높은 호스트 판도 받는다");
}

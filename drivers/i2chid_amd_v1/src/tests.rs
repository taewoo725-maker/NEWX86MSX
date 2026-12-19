// made in Kim.T.W. 수정일 : 2026-12-19
//! 호스트 시험: 가짜 DesignWare I2C + 가짜 HID 터치패드(ELAN 04F3 모양)로 블록 엔진과 연결부(`abi`)를 돌린다.
//!
//! 가짜 장치는 레지스터 읽기·쓰기를 줄로 남기고(`trace`), 가짜 시계(`tsc`)는 접근마다 조금씩 간다.
//! 기다림(`delay_us`)은 시계만 앞으로 보내고 **횟수를 센다** — 걸음(`step`)이 한 번이라도 기다리면 시험이 실패한다.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::string::String;
use std::vec::Vec;

use drvabi::touch::*;

use crate::engine::{Rec, Tp};

/// 틱 / 마이크로초
const TPU: u64 = 1000;
/// 레지스터 한 번 접근에 드는 틱 (0.05 마이크로초)
const COST: u64 = 50;

/// 흔한 상대 마우스 보고서 설명자: 보고 번호 1, 단추 3 + 채움 5, X·Y·휠 8 비트 상대 (tpcore 시험과 같은 값)
const RDESC: [u8; 52] = [
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01,
    0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06,
];
/// 마우스가 아닌 설명자 (터치스크린 모양: 디지타이저 사용 페이지)
const RDESC_SCREEN: [u8; 8] = [0x05, 0x0D, 0x09, 0x04, 0xA1, 0x01, 0xC0, 0x00];

const CMDREG: u16 = 0x0005;
const RDREG: u16 = 0x0002;

fn hid_desc(vid: u16, rdlen: usize) -> [u8; 30] {
    let mut h = [0u8; 30];
    h[0] = 30;
    h[2] = 0x00;
    h[3] = 0x01; // 0x0100
    h[4..6].copy_from_slice(&(rdlen as u16).to_le_bytes());
    h[6..8].copy_from_slice(&RDREG.to_le_bytes());
    h[8..10].copy_from_slice(&0x0003u16.to_le_bytes()); // 입력 레지스터
    h[10..12].copy_from_slice(&0x0010u16.to_le_bytes()); // 입력 최대 길이 16
    h[16..18].copy_from_slice(&CMDREG.to_le_bytes());
    h[20..22].copy_from_slice(&vid.to_le_bytes());
    h[22..24].copy_from_slice(&0x0400u16.to_le_bytes());
    h
}

/// 가짜 컨트롤러 + 장치
pub struct Model {
    // 컨트롤러
    enable: bool,
    /// 끄기가 레지스터에 보이기까지 읽어야 하는 횟수(느린 컨트롤러 흉내), 남은 횟수
    pub dis_lag: u32,
    lag_left: u32,
    abort: bool,
    /// 켜 두면 중단 상태가 계속 남는다(죽은 장치) / 한 번만 중단(`abort_once`)
    pub abort_always: bool,
    pub abort_once: bool,
    pub bad_id: bool,
    /// 읽기 명령에 답을 안 주는 컨트롤러 (멈춘 장치)
    pub mute: bool,
    pub gpio: Option<u32>,
    regs: [u32; 0x100],
    rx: VecDeque<u8>,
    wbuf: Vec<u8>,
    reading: bool,
    src: Vec<u8>,
    src_i: usize,
    // 장치
    pub vid: u16,
    pub rdesc: Vec<u8>,
    pub hid_len_bad: bool,
    pub reports: VecDeque<Vec<u8>>,
    pub power_cmds: Vec<[u8; 4]>,
    reset_pending: bool,
    pub elan_broken: bool,
    pub trace: Vec<String>,
}

impl Model {
    pub fn new(vid: u16) -> Self {
        Model {
            enable: true,
            dis_lag: 0,
            lag_left: 0,
            abort: false,
            abort_always: false,
            abort_once: false,
            bad_id: false,
            mute: false,
            gpio: None,
            regs: [0; 0x100],
            rx: VecDeque::new(),
            wbuf: Vec::new(),
            reading: false,
            src: Vec::new(),
            src_i: 0,
            vid,
            rdesc: RDESC.to_vec(),
            hid_len_bad: false,
            reports: VecDeque::new(),
            power_cmds: Vec::new(),
            reset_pending: false,
            elan_broken: false,
            trace: Vec::new(),
        }
    }

    fn start_read(&mut self) {
        let w = core::mem::take(&mut self.wbuf);
        self.src_i = 0;
        self.src = if w.is_empty() {
            if self.reset_pending {
                self.reset_pending = false;
                std::vec![0, 0]
            } else if self.elan_broken {
                std::vec![0, 0]
            } else {
                self.reports.pop_front().unwrap_or_else(|| std::vec![0, 0])
            }
        } else if w == [0x01, 0x00] || w == [0x20, 0x00] {
            let mut h = hid_desc(self.vid, self.rdesc.len());
            if self.hid_len_bad {
                h[0] = 31;
            }
            h.to_vec()
        } else if w == RDREG.to_le_bytes() {
            self.rdesc.clone()
        } else {
            std::vec![0; 32]
        };
    }

    fn dev_write(&mut self) {
        let w = core::mem::take(&mut self.wbuf);
        if w.len() == 4 && w[..2] == CMDREG.to_le_bytes() {
            self.power_cmds.push([w[0], w[1], w[2], w[3]]);
            match w[3] {
                0x01 => self.reset_pending = true,
                0x08 => {
                    // 리눅스 NO_WAKEUP_AFTER_RESET: 리셋 뒤 다시 켜기를 받으면 ELAN 이 멈춘다
                    if self.vid == 0x04F3 && self.power_cmds.iter().any(|c| c[3] == 0x01) {
                        self.elan_broken = true;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn r32(&mut self, off: u32) -> u32 {
        let v = if off >= GPIO_REGION {
            self.gpio.unwrap_or(0xFFFF_FFFF)
        } else {
            match off {
                0xFC => {
                    if self.bad_id {
                        0x1234_5678
                    } else {
                        0x4457_0140
                    }
                }
                0x9C => {
                    if !self.enable && self.lag_left > 0 {
                        self.lag_left -= 1;
                        1
                    } else {
                        u32::from(self.enable)
                    }
                }
                0x34 => {
                    if self.abort || self.abort_always {
                        0x40
                    } else {
                        0
                    }
                }
                0x54 => {
                    if !self.abort_always {
                        self.abort = false;
                    }
                    0
                }
                0x74 => 0,
                0x78 => self.rx.len() as u32,
                0x70 => 0,
                0x10 => u32::from(self.rx.pop_front().unwrap_or(0)),
                0xF4 => (7 << 16) | (7 << 8),
                _ => self.regs[(off as usize >> 2) & 0xFF],
            }
        };
        self.trace.push(std::format!("R {off:#x}={v:#x}"));
        v
    }

    pub fn w32(&mut self, off: u32, v: u32) {
        self.trace.push(std::format!("W {off:#x}={v:#x}"));
        if off >= GPIO_REGION {
            return;
        }
        match off {
            0x6C => {
                let on = v & 1 != 0;
                if !on && self.enable {
                    self.lag_left = self.dis_lag;
                }
                self.enable = on;
                // 끄면 FIFO 와 하던 전송이 비워진다 (진짜 컨트롤러도 그렇다)
                self.reading = false;
                self.wbuf.clear();
                self.rx.clear();
            }
            0x10 => {
                if v & 0x100 == 0 {
                    self.wbuf.push(v as u8);
                    if v & 0x200 != 0 {
                        self.dev_write();
                    }
                } else {
                    if !self.reading {
                        self.reading = true;
                        self.start_read();
                        if self.abort_once {
                            self.abort_once = false;
                            self.abort = true;
                        }
                    }
                    if !self.mute {
                        let b = self.src.get(self.src_i).copied().unwrap_or(0);
                        self.src_i += 1;
                        self.rx.push_back(b);
                    }
                    if v & 0x200 != 0 {
                        self.reading = false;
                    }
                }
            }
            _ => self.regs[(off as usize >> 2) & 0xFF] = v,
        }
    }
}

/// 시계·기다림 횟수를 달고 있는 가짜 하드웨어
pub struct MockHw {
    pub m: RefCell<Model>,
    pub now: Cell<u64>,
    pub delays: Cell<u32>,
    pub cfg_ops: Cell<u32>,
    pub cfg: RefCell<[u32; 64]>,
}

impl MockHw {
    pub fn new(m: Model) -> Self {
        Self { m: RefCell::new(m), now: Cell::new(1_000_000), delays: Cell::new(0), cfg_ops: Cell::new(0), cfg: RefCell::new([0; 64]) }
    }
    pub fn advance_us(&self, us: u64) {
        self.now.set(self.now.get() + us * TPU);
    }
}

// SAFETY 아님 — 시험은 한 스레드에서만 쓴다 (Sync 는 trait 가 요구해서 직접 약속)
unsafe impl Sync for MockHw {}

impl TouchHw for &MockHw {
    fn r32(&self, off: u32) -> u32 {
        self.now.set(self.now.get() + COST);
        self.m.borrow_mut().r32(off)
    }
    fn w32(&self, off: u32, v: u32) {
        self.now.set(self.now.get() + COST);
        self.m.borrow_mut().w32(off, v)
    }
    fn cfg_r(&self, off: u32) -> u32 {
        self.cfg_ops.set(self.cfg_ops.get() + 1);
        self.cfg.borrow()[(off as usize >> 2) & 63]
    }
    fn cfg_w(&self, off: u32, v: u32) {
        self.cfg_ops.set(self.cfg_ops.get() + 1);
        self.cfg.borrow_mut()[(off as usize >> 2) & 63] = v;
    }
    fn tsc(&self) -> u64 {
        self.now.set(self.now.get() + 1);
        self.now.get()
    }
    fn delay_us(&self, us: u32) {
        self.delays.set(self.delays.get() + 1);
        self.advance_us(u64::from(us));
    }
    fn log(&self, _s: &str) {}
}

fn desc(kind: u32, flags: u32, speed: u32) -> TouchDesc {
    TouchDesc { kind, flags, i2c_addr: 0x15, speed_hz: speed, gpio_pin: 89, gpio_pol: 1, tpu: TPU, pci_bdf: 0xFFFF_FFFF, ..TouchDesc::default() }
}

fn report(btn: u8, x: i8, y: i8, w: i8) -> Vec<u8> {
    std::vec![7, 0, 1, btn, x as u8, y as u8, w as u8]
}

/// 엔진 하나 켜기 (AMD, GPIO 있음)
fn up(hw: &MockHw, flags: u32) -> Tp<&MockHw> {
    let mut info = TouchInfo::EMPTY;
    Tp::probe(hw, &desc(KIND_AMD, flags, 400_000), &mut info).unwrap_or_else(|e| panic!("probe {e}"))
}

#[test]
fn probe_elan_sequence_has_no_wake_after_reset() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut info = TouchInfo::EMPTY;
    let tp = Tp::probe(&hw, &desc(KIND_AMD, FLAG_HAS_GPIO, 400_000), &mut info);
    assert!(tp.is_ok());
    assert_eq!((info.vid, info.pid, info.mouse_ok, info.rid, info.maxin), (0x04F3, 0x0400, 1, 1, 16));
    assert_eq!(info.fast, 0, "AMD 는 표준 속도");
    assert_eq!(info.rdesc_len, 52);
    let m = hw.m.borrow();
    // ELAN: 켜기, 리셋 — 리셋 뒤 다시 켜기 없음
    assert_eq!(m.power_cmds, std::vec![[5, 0, 0, 8], [5, 0, 0, 1]]);
    assert!(!m.elan_broken);
    // 순서: 컨트롤러 꺼짐 → 맞춤(0x00=0x63) → 켬 → 설명자 읽기(0x01 0x00)
    let t = &m.trace;
    let pos = |s: &str| t.iter().position(|l| l == s).unwrap_or_else(|| panic!("no {s}"));
    assert!(pos("W 0x6c=0x0") < pos("W 0x0=0x63") && pos("W 0x0=0x63") < pos("W 0x6c=0x1"));
    assert!(pos("W 0x6c=0x1") < pos("W 0x10=0x1"), "설명자 레지스터 0x0001 쓰기가 켠 뒤");
}

#[test]
fn probe_other_vendor_wakes_again_after_reset() {
    let hw = MockHw::new(Model::new(0x06CB));
    let mut info = TouchInfo::EMPTY;
    assert!(Tp::probe(&hw, &desc(KIND_AMD, 0, 400_000), &mut info).is_ok());
    assert_eq!(hw.m.borrow().power_cmds, std::vec![[5, 0, 0, 8], [5, 0, 0, 1], [5, 0, 0, 8]]);
}

#[test]
fn probe_intel_is_fast_and_waits_longer() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut info = TouchInfo::EMPTY;
    // 코어가 이미 깨웠다 → 블록은 설정 공간을 만지지 않는다
    assert!(Tp::probe(&hw, &desc(KIND_INTEL_PCI, FLAG_WAKE_DONE, 400_000), &mut info).is_ok());
    assert_eq!(info.fast, 1);
    assert_eq!(hw.cfg_ops.get(), 0);
    let t = hw.m.borrow().trace.clone();
    assert!(t.contains(&"W 0x0=0x65".into()) && t.contains(&"W 0x1c=0x69".into()) && t.contains(&"W 0x20=0xbf".into()));
    // 안 깨웠다 → 블록이 깨운다 (설정 공간 + 개인 레지스터 0x204 0→7, 0x240)
    let hw2 = MockHw::new(Model::new(0x04F3));
    // 가짜 설정 공간은 모두 0 → BAR 가 없어 깨우기 거절
    assert_eq!(Tp::probe(&hw2, &desc(KIND_INTEL_PCI, 0, 400_000), &mut info).err(), Some(PROBE_NOT_DW));
    // 속도 100 kHz 로 알리면 빠르게 안 읽는다
    let hw3 = MockHw::new(Model::new(0x04F3));
    assert!(Tp::probe(&hw3, &desc(KIND_INTEL_ACPI, 0, 100_000), &mut info).is_ok());
    assert_eq!(info.fast, 0);
}

#[test]
fn intel_lpss_wake_follows_linux_order() {
    let hw = MockHw::new(Model::new(0x04F3));
    {
        let mut c = hw.cfg.borrow_mut();
        c[0x10 / 4] = 0xFE20_0004; // BAR0: 메모리, 64 비트
        c[0x14 / 4] = 0;
        c[1] = 1 << 20; // 상태: 능력 목록 있음, 명령: 메모리 꺼짐
        c[0x34 / 4] = 0x80;
        c[0x80 / 4] = 0x0000_0001; // 전원 관리 능력, 다음 없음
        c[0x84 / 4] = 3; // D3
    }
    let mut info = TouchInfo::EMPTY;
    let tp = Tp::probe(&hw, &desc(KIND_INTEL_PCI, FLAG_TOUCH_ID, 400_000), &mut info);
    assert!(tp.is_ok());
    let c = hw.cfg.borrow();
    assert_eq!(c[0x84 / 4] & 3, 0, "D0 로");
    assert_eq!(c[1] & 2, 2, "메모리 켜짐");
    let t = &hw.m.borrow().trace;
    let p = |s: &str| t.iter().position(|l| l == s).unwrap_or_else(|| panic!("no {s}"));
    assert!(p("W 0x204=0x0") < p("W 0x204=0x7") && p("W 0x204=0x7") < p("W 0x240=0xfe200000"));
    assert!(p("W 0x240=0xfe200000") < p("R 0xfc=0x44570140"), "깨운 뒤에 DesignWare ID 를 본다");
    assert!(hw.delays.get() >= 3, "D3→D0 10 ms, 깨운 뒤 1 ms 기다림은 찾기 안에서만");
}

#[test]
fn probe_failures_fall_back_cleanly() {
    let mut info = TouchInfo::EMPTY;
    let mut m = Model::new(0x04F3);
    m.bad_id = true;
    assert_eq!(Tp::probe(&MockHw::new(m), &desc(KIND_AMD, 0, 0), &mut info).err(), Some(PROBE_NOT_DW));
    let mut m = Model::new(0x04F3);
    m.hid_len_bad = true;
    assert_eq!(Tp::probe(&MockHw::new(m), &desc(KIND_AMD, 0, 0), &mut info).err(), Some(PROBE_HID_BAD));
    let mut m = Model::new(0x04F3);
    m.rdesc = RDESC_SCREEN.to_vec();
    assert_eq!(Tp::probe(&MockHw::new(m), &desc(KIND_AMD, 0, 0), &mut info).err(), Some(PROBE_NOT_MOUSE));
    assert_eq!(info.mouse_ok, 0);
    let mut m = Model::new(0x04F3);
    m.abort_always = true;
    assert_eq!(Tp::probe(&MockHw::new(m), &desc(KIND_AMD, 0, 0), &mut info).err(), Some(PROBE_HID_READ));
}

#[test]
fn probe_dead_device_ends_within_two_seconds() {
    let mut m = Model::new(0x04F3);
    m.mute = true; // 읽기 명령에 답이 없다
    let hw = MockHw::new(m);
    let t0 = hw.now.get();
    let mut info = TouchInfo::EMPTY;
    assert_eq!(Tp::probe(&hw, &desc(KIND_AMD, 0, 0), &mut info).err(), Some(PROBE_HID_READ));
    let us = (hw.now.get() - t0) / TPU;
    assert!(us <= 2_000_000, "찾기가 {us} us 걸림");
}

/// 걸음을 끝까지 돌려 모은 것
struct Run {
    sum: (i32, i32, i32),
    moves: Vec<TouchMove>,
    max_step_us: u64,
}

/// `until` 이 참이 될 때까지 걸음을 돌린다. 걸음마다 시계를 조금 보낸다(`gap_us`). 걸음 안에서 기다림이 있으면 즉시 실패
fn run(hw: &MockHw, tp: &mut Tp<&MockHw>, budget: u32, gap_us: u64, max_steps: usize, mut until: impl FnMut(&MockHw) -> bool) -> Run {
    let mut r = Run { sum: (0, 0, 0), moves: Vec::new(), max_step_us: 0 };
    let d0 = hw.delays.get();
    for _ in 0..max_steps {
        if until(hw) {
            break;
        }
        let t0 = hw.now.get();
        let mut mv = TouchMove::default();
        let fl = tp.step(budget, &mut mv);
        let el = (hw.now.get() - t0) / TPU;
        r.max_step_us = r.max_step_us.max(el);
        assert_eq!(hw.delays.get(), d0, "걸음이 기다렸다 (delay_us)");
        assert!(el <= u64::from(budget), "걸음이 {el} us 걸림 (한도 {budget})");
        if fl & STEP_MOVE != 0 {
            r.sum = (r.sum.0 + mv.dx, r.sum.1 + mv.dy, r.sum.2 + mv.dz);
            r.moves.push(mv);
        }
        hw.advance_us(gap_us);
    }
    r
}

#[test]
fn hundred_reports_sum_matches_with_int_line() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut tp = up(&hw, FLAG_HAS_GPIO);
    let (mut ex, mut ey, mut ez) = (0i32, 0i32, 0i32);
    for i in 0..100i32 {
        let (x, y, w) = (((i * 7) % 11 - 5) as i8, ((i * 3) % 9 - 4) as i8, if i % 10 == 0 { 1 } else { 0 });
        let b = (i % 4) as u8 & 3;
        hw.m.borrow_mut().reports.push_back(report(b, x, y, w));
        (ex, ey, ez) = (ex + i32::from(x), ey + i32::from(y), ez + i32::from(w));
    }
    // INT 선: 보낼 것이 있으면 낮음(극성 1 = 활성 낮음 → 비트 16 이 0)
    let r = {
        let mut out = Run { sum: (0, 0, 0), moves: Vec::new(), max_step_us: 0 };
        for _ in 0..5000 {
            let lvl = if hw.m.borrow().reports.is_empty() { 1 << 16 } else { 0 };
            hw.m.borrow_mut().gpio = Some(lvl);
            let part = run(&hw, &mut tp, 200, 300, 1, |_| false);
            out.sum = (out.sum.0 + part.sum.0, out.sum.1 + part.sum.1, out.sum.2 + part.sum.2);
            out.max_step_us = out.max_step_us.max(part.max_step_us);
            out.moves.extend(part.moves);
            if hw.m.borrow().reports.is_empty() && out.moves.len() >= 100 {
                break;
            }
        }
        out
    };
    assert_eq!(r.moves.len(), 100);
    assert_eq!(r.sum, (ex, ey, ez));
    assert!(r.moves.iter().all(|m| m.has_btn == 1));
    let s = tp.stat_now();
    assert_eq!((s.reports, s.errors, s.over_budget), (100, 0, 0));
    assert_eq!(s.reg_valid, 1);
    assert!(r.max_step_us <= 200);
}

#[test]
fn repeated_report_dropped_when_no_int_line() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut tp = up(&hw, 0); // GPIO 없음 → 같은 보고가 연달아 오면 버림
    for _ in 0..3 {
        hw.m.borrow_mut().reports.push_back(report(0, 3, -2, 0));
    }
    hw.m.borrow_mut().reports.push_back(report(0, 1, 1, 0));
    let r = run(&hw, &mut tp, 200, 4500, 200, |_| false);
    assert_eq!(r.moves.len(), 2);
    assert_eq!(r.sum, (4, -1, 0));
    assert_eq!(tp.stat_now().same, 2);
}

#[test]
fn error_recovery_never_waits() {
    let mut m = Model::new(0x04F3);
    m.dis_lag = 5; // 끄기가 5 번 읽은 뒤에야 보인다
    let hw = MockHw::new(m);
    let mut tp = up(&hw, 0);
    hw.m.borrow_mut().reports.push_back(report(0, 5, 5, 0));
    hw.m.borrow_mut().abort_once = true;
    let r = run(&hw, &mut tp, 200, 300, 400, |_| false);
    let s = tp.stat_now();
    assert_eq!((s.errors, s.recover), (1, 1));
    assert_eq!(r.moves.len(), 0, "중단난 읽기의 보고는 사라진다");
    assert_eq!(tp.rec_state(), Rec::Idle);
    // 오류 뒤 1 초 쉬었다가 다시 읽는다
    hw.advance_us(1_100_000);
    hw.m.borrow_mut().reports.push_back(report(1, 2, 2, 0));
    let r = run(&hw, &mut tp, 200, 4500, 100, |_| false);
    assert_eq!(r.sum, (2, 2, 0));
    assert_eq!(hw.m.borrow().trace.iter().filter(|l| *l == "W 0x6c=0x0").count(), 2, "처음 켜기 + 오류 뒤 다시 맞추기");
}

#[test]
fn recovery_gives_up_on_stuck_controller() {
    let m = Model::new(0x04F3);
    let hw = MockHw::new(m);
    let mut tp = up(&hw, 0);
    hw.m.borrow_mut().dis_lag = u32::MAX; // 켠 뒤로는 영영 안 꺼진다
    hw.m.borrow_mut().abort_once = true;
    hw.m.borrow_mut().reports.push_back(report(0, 1, 1, 0));
    let _ = run(&hw, &mut tp, 200, 1000, 100, |_| false);
    assert_eq!(tp.rec_state(), Rec::Idle, "20 ms 안에 포기");
}

#[test]
fn handover_drops_inflight_read_and_resyncs() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut tp = up(&hw, 0);
    hw.m.borrow_mut().reports.push_back(report(0, 4, 4, 0));
    let mut mv = TouchMove::default();
    hw.advance_us(5000);
    let _ = tp.step(1, &mut mv); // 읽기를 건다 (한도 1 us 라 작은 일 하나만)
    tp.handover(true);
    assert_eq!(tp.stat_now().io, 1);
    let r = run(&hw, &mut tp, 200, 4500, 50, |_| false);
    assert!(tp.stat_now().recover >= 1);
    assert!(r.moves.len() <= 1);
    tp.handover(false);
    assert_eq!(tp.stat_now().io, 0);
}

#[test]
fn step_stays_within_small_budget_and_counts_overruns() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut tp = up(&hw, 0);
    hw.m.borrow_mut().reports.push_back(report(0, 1, 0, 0));
    // 한도 1 마이크로초: 한 작은 일은 그보다 오래 걸린다 → 센다 (그래도 되돌아온다)
    let mut mv = TouchMove::default();
    for _ in 0..40 {
        hw.advance_us(5000);
        let _ = tp.step(1, &mut mv);
    }
    assert!(tp.stat_now().over_budget > 0);
}

#[test]
fn power_off_abort_keeps_controller_enabled() {
    let hw = MockHw::new(Model::new(0x04F3));
    let mut tp = up(&hw, 0);
    tp.power_off(true);
    assert!(hw.m.borrow().enable);
    tp.power_off(false);
    assert!(!hw.m.borrow().enable);
}

/// 붙박이(`hal/src/uefi_i2ctp.rs`)와 같은 글인지 대조 — 블록은 붙박이의 바이트 길을 그대로 옮긴 것이어야 한다.
/// (붙박이의 이 세 함수를 고치면 이 시험이 실패한다 → 블록은 얼려 두고 새 `_v2` 블록을 만들지 정한다)
#[test]
fn guard_same_as_builtin() {
    fn body(src: &str, name: &str) -> Option<String> {
        let key = std::format!("fn {name}(");
        let at = src.find(&key)?;
        let rest = &src[at..];
        let open = rest.find('{')?;
        let mut depth = 0i32;
        let mut end = open;
        for (i, c) in rest[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        Some(rest[open..end].split_whitespace().collect::<Vec<_>>().join(" "))
    }
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/hal/src/uefi_i2ctp.rs");
    let Ok(builtin) = std::fs::read_to_string(&p) else { return }; // 저장소 밖에서 시험하면 건너뜀
    let mine = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine.rs")).unwrap();
    for f in ["xfer", "depth", "rd_step"] {
        let (a, b) = (body(&builtin, f).unwrap_or_else(|| panic!("붙박이에 {f} 없음")), body(&mine, f).unwrap());
        assert_eq!(a, b, "{f}: 붙박이와 블록의 글이 다르다");
    }
}

// ---------------------------------------------------------------- 연결부(abi)를 거친 시험

mod via_table {
    use super::*;

    /// 진짜 TSC 틱 / 마이크로초 (연결부는 `_rdtsc` 를 읽는다 — 20 ms 로 잰다)
    fn real_tpu() -> u64 {
        let t0 = std::time::Instant::now();
        // SAFETY: RDTSC 는 x86_64 에서 늘 쓸 수 있다.
        let c0 = unsafe { core::arch::x86_64::_rdtsc() };
        std::thread::sleep(std::time::Duration::from_millis(20));
        // SAFETY: 위와 같음
        let c1 = unsafe { core::arch::x86_64::_rdtsc() };
        (c1 - c0) / (t0.elapsed().as_micros() as u64).max(1)
    }
    use crate::abi;
    use drvabi::{DrvFiles, FileRef, HOST_MAGIC, HostApi, MAX_FILES};
    use std::sync::Mutex;

    /// 정적 칸(`SLOT`)을 쓰므로 한 번에 하나만
    static ONE: Mutex<()> = Mutex::new(());

    fn hw_of<'a>(c: drvabi::Ctx) -> &'a MockHw {
        // SAFETY: 시험이 건넨 `MockHw` 의 주소 (시험 끝까지 산다)
        unsafe { &*(c as *const MockHw) }
    }
    extern "efiapi" fn r8(_: drvabi::Ctx, _: u32) -> u8 {
        0
    }
    extern "efiapi" fn r16(_: drvabi::Ctx, _: u32) -> u16 {
        0
    }
    extern "efiapi" fn r32(c: drvabi::Ctx, o: u32) -> u32 {
        (&hw_of(c)).r32(o)
    }
    extern "efiapi" fn w8(_: drvabi::Ctx, _: u32, _: u8) {}
    extern "efiapi" fn w16(_: drvabi::Ctx, _: u32, _: u16) {}
    extern "efiapi" fn w32(c: drvabi::Ctx, o: u32, v: u32) {
        (&hw_of(c)).w32(o, v)
    }
    extern "efiapi" fn dma_read(_: drvabi::Ctx, _: usize, _: *mut u8, _: usize) {}
    extern "efiapi" fn dma_write(_: drvabi::Ctx, _: usize, _: *const u8, _: usize) {}
    extern "efiapi" fn dma_addr(_: drvabi::Ctx, _: usize) -> u64 {
        0
    }
    extern "efiapi" fn dma_size(_: drvabi::Ctx) -> usize {
        0
    }
    extern "efiapi" fn ms(_: drvabi::Ctx) -> u32 {
        0
    }
    extern "efiapi" fn delay_us(c: drvabi::Ctx, us: u32) {
        (&hw_of(c)).delay_us(us)
    }
    extern "efiapi" fn fence(_: drvabi::Ctx) {}
    extern "efiapi" fn log(_: drvabi::Ctx, _: *const u8, _: usize) {}
    extern "efiapi" fn cfg_read(c: drvabi::Ctx, o: u32) -> u32 {
        (&hw_of(c)).cfg_r(o)
    }
    extern "efiapi" fn cfg_write(c: drvabi::Ctx, o: u32, v: u32) {
        (&hw_of(c)).cfg_w(o, v)
    }
    extern "efiapi" fn fatal(_: drvabi::Ctx, _: *const u8, _: usize) {}

    fn host(hw: &MockHw) -> HostApi {
        HostApi {
            magic: HOST_MAGIC,
            abi_version: 1,
            size: core::mem::size_of::<HostApi>() as u32,
            _pad: 0,
            ctx: hw as *const MockHw as drvabi::Ctx,
            r8,
            r16,
            r32,
            w8,
            w16,
            w32,
            dma_read,
            dma_write,
            dma_addr,
            dma_size,
            ms,
            delay_us,
            fence,
            log,
            cfg_read,
            cfg_write,
            fatal,
            reserved: [0; 16],
        }
    }

    fn files() -> DrvFiles {
        DrvFiles { count: 0, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] }
    }

    #[test]
    fn table_shape_and_entry() {
        assert_eq!(abi::entry(0, 1), 0, "표지가 틀리면 아무것도 안 함");
        assert_eq!(abi::entry(drvabi::ENTRY_MAGIC, 0), 0);
        let t = abi::entry(drvabi::ENTRY_MAGIC, 1);
        assert_ne!(t, 0);
        let api = &abi::TABLE.0;
        assert_eq!((api.magic, api.abi_version, api.class), (drvabi::DRV_MAGIC, 1, drvabi::CLASS_TOUCH));
        assert_eq!(api.size as usize, core::mem::size_of::<TouchApi>());
        assert_eq!((api.ids_len, api.dma_bytes, api.dma_below_4g), (0, 0, 0));
        assert_eq!(unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(api.name, api.name_len)) }, crate::kind::NAME);
    }

    #[test]
    fn open_probe_step_stat_off() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let api = &abi::TABLE.0;
        let hw = MockHw::new(Model::new(0x04F3));
        let mut h = host(&hw);
        let f = files();
        // 안 연 채로 부르면 못 함
        let d = TouchDesc { tpu: real_tpu(), ..desc(KIND_AMD, FLAG_HAS_GPIO, 400_000) };
        let mut info = TouchInfo::EMPTY;
        h.magic = 0;
        assert_eq!((api.open)(&h, &f), -1);
        h.magic = HOST_MAGIC;
        assert_eq!((api.open)(&h, &f), 0);
        assert_eq!((api.probe)(&d, &mut info), PROBE_OK);
        assert_eq!((info.vid, info.mouse_ok), (0x04F3, 1));
        hw.m.borrow_mut().reports.push_back(report(1, 9, -9, 2));
        hw.m.borrow_mut().gpio = Some(0); // INT 선 낮음
        let mut mv = TouchMove::default();
        let mut got = false;
        for _ in 0..200 {
            hw.advance_us(1500);
            let fl = (api.step)(200, &mut mv);
            assert_eq!(fl & STEP_DEAD, 0);
            if fl & STEP_MOVE != 0 {
                got = true;
                break;
            }
        }
        assert!(got);
        assert_eq!((mv.dx, mv.dy, mv.dz, mv.btn, mv.has_btn), (9, -9, 2, 1, 1));
        let mut st = TouchStat::default();
        (api.stat)(&mut st);
        assert_eq!((st.reports, st.errors, st.pin, st.reg_valid), (1, 0, 89, 1));
        (api.handover)(1);
        (api.stat)(&mut st);
        assert_eq!(st.io, 1);
        (api.power_off)(0);
        assert!(!hw.m.borrow().enable);
        // 다시 켜기(처음부터)
        assert_eq!((api.probe)(&d, &mut info), PROBE_OK);
        (api.power_off)(1);
    }

    #[test]
    fn step_before_probe_is_dead() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let api = &abi::TABLE.0;
        let hw = MockHw::new(Model::new(0x04F3));
        let h = host(&hw);
        assert_eq!((api.open)(&h, &files()), 0); // open 은 앞 켜짐을 치운다
        let mut mv = TouchMove::default();
        assert_eq!((api.step)(100, &mut mv), STEP_DEAD);
        let mut m2 = Model::new(0x04F3);
        m2.bad_id = true;
        let hw2 = MockHw::new(m2);
        let h2 = host(&hw2);
        assert_eq!((api.open)(&h2, &files()), 0);
        let mut info = TouchInfo::EMPTY;
        assert_eq!((api.probe)(&desc(KIND_AMD, 0, 0), &mut info), PROBE_NOT_DW);
        assert_eq!((api.step)(100, &mut mv), STEP_DEAD);
    }

    /// 진짜 관리자 다리(`drvmgr::touch::TouchSlot`)를 거쳐: 표 확인 → open → probe → 걸음 → 통계, 걸음 안에서 기다림이 한 번도 없다
    #[test]
    fn through_drvmgr_slot() {
        use drvmgr::touch::{TouchSlot, check_touch_table};
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        static SLOT: TouchSlot = TouchSlot::new();
        let hw: &'static MockHw = std::boxed::Box::leak(std::boxed::Box::new(MockHw::new(Model::new(0x04F3))));
        let hwr: &'static &'static MockHw = std::boxed::Box::leak(std::boxed::Box::new(hw));
        // 연결부는 진짜 `_rdtsc` 를 읽으므로 진짜 틱/마이크로초를 알려 준다
        let att = TouchAttach { desc: TouchDesc { tpu: real_tpu(), ..desc(KIND_AMD, FLAG_HAS_GPIO, 400_000) }, hid: *b"AMDI0010\0" };
        // 표를 이미지처럼 확인해 본다 (이름·장치 표 포인터가 이미지 안이라고 우긴다)
        let api = &abi::TABLE.0;
        let _ = check_touch_table; // (실제 .DRV 를 올려 확인하는 것은 빌드 뒤 `tools/qemu_drv` 쪽 — 여기서는 함수 모양만 쓴다)
        let (e, info) = SLOT.attach_api(api, hwr, &att, &files()).unwrap_or_else(|c| panic!("attach {c}"));
        assert_eq!((info.vid, info.mouse_ok), (0x04F3, 1));
        for i in 0..20 {
            hw.m.borrow_mut().reports.push_back(report(0, 1 + i as i8 % 3, 0, 0));
        }
        hw.m.borrow_mut().gpio = Some(0);
        let (mut n, mut sum) = (0, 0);
        let d0 = hw.delays.get();
        // (진짜 `_rdtsc` 시계라 쉬는 시간이 실제로 지나야 한다 — 넉넉히 돌리고 20 개가 차면 멈춘다)
        for _ in 0..20_000_000 {
            hw.advance_us(1500);
            let mut mv = TouchMove::default();
            let fl = e.step(200, &mut mv);
            if fl & STEP_MOVE != 0 {
                n += 1;
                sum += mv.dx;
            }
            if n == 20 {
                break;
            }
        }
        assert_eq!(n, 20);
        assert_eq!(sum, (0..20).map(|i| 1 + i % 3).sum::<i32>());
        assert_eq!(hw.delays.get(), d0, "걸음에서 기다림 없음");
        assert_eq!(SLOT.violations(), 0);
        assert_eq!(e.stat().reports, 20);
        e.handover(true);
        e.power_off(true);
    }

    /// 진짜 `.DRV` 파일(환경 변수 `DRV_FILE`, 없으면 건너뜀)을 관리자의 PE 적재기로 올려 같은 가짜 장치를 켜고,
    /// 호스트 빌드 연결부와 **찾기(probe) 버스 기록이 줄마다 같은지** + 100 개 보고 합이 같은지 본다 (Windows 호스트에서 UEFI 이미지를 그대로 실행).
    #[cfg(windows)]
    #[test]
    fn real_drv_file_same_trace_as_host_build() {
        use drvmgr::touch::{TouchSlot, load_touch};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, ty: u32, prot: u32) -> *mut core::ffi::c_void;
        }
        let Ok(path) = std::env::var("DRV_FILE") else {
            std::eprintln!("DRV_FILE 이 없어 건너뜀");
            return;
        };
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let img: &'static [u8] = std::boxed::Box::leak(std::fs::read(&path).unwrap().into_boxed_slice());
        let info = drvmgr::pe::parse(img).unwrap();
        // SAFETY: MEM_COMMIT|MEM_RESERVE, PAGE_EXECUTE_READWRITE — 시험 끝까지 둔다
        let mem = unsafe {
            let p = VirtualAlloc(core::ptr::null_mut(), info.image_size, 0x3000, 0x40) as *mut u8;
            assert!(!p.is_null());
            core::slice::from_raw_parts_mut(p, info.image_size)
        };
        // SAFETY: 위 실행 메모리, 지문을 확인한 파일은 아니지만 이 시험이 방금 빌드한 것
        let l = unsafe { load_touch(img, mem) }.unwrap_or_else(|e| panic!("load {e:?}"));
        assert_eq!((l.abi, l.name), (1, crate::kind::NAME));
        static SLOT: TouchSlot = TouchSlot::new();
        let run_one = |attach: &dyn Fn(&'static MockHw) -> (&'static mut dyn TouchEngine, TouchInfo)| {
            let hw: &'static MockHw = std::boxed::Box::leak(std::boxed::Box::new(MockHw::new(Model::new(0x04F3))));
            let (e, inf) = attach(hw);
            let probe_trace = hw.m.borrow().trace.clone();
            let cmds = hw.m.borrow().power_cmds.clone();
            for i in 0..100i32 {
                hw.m.borrow_mut().reports.push_back(report((i % 4) as u8 & 3, ((i * 7) % 11 - 5) as i8, ((i * 3) % 9 - 4) as i8, 0));
            }
            let (mut n, mut sx, mut sy) = (0, 0, 0);
            for _ in 0..20_000_000 {
                let lvl = if hw.m.borrow().reports.is_empty() { 1 << 16 } else { 0 };
                hw.m.borrow_mut().gpio = Some(lvl);
                hw.advance_us(1500);
                let mut mv = TouchMove::default();
                if e.step(200, &mut mv) & STEP_MOVE != 0 {
                    n += 1;
                    sx += mv.dx;
                    sy += mv.dy;
                }
                if n == 100 {
                    break;
                }
            }
            e.power_off(true);
            (probe_trace, cmds, inf, (n, sx, sy))
        };
        let att = TouchAttach { desc: TouchDesc { tpu: real_tpu(), ..desc(KIND_AMD, FLAG_HAS_GPIO, 400_000) }, hid: *b"AMDI0010\0" };
        let real = run_one(&|hw| {
            let hwr: &'static &'static MockHw = std::boxed::Box::leak(std::boxed::Box::new(hw));
            SLOT.attach_api(l.api, hwr, &att, &files()).unwrap_or_else(|c| panic!("real attach {c}"))
        });
        static SLOT2: TouchSlot = TouchSlot::new();
        let host_built = run_one(&|hw| {
            let hwr: &'static &'static MockHw = std::boxed::Box::leak(std::boxed::Box::new(hw));
            SLOT2.attach_api(&abi::TABLE.0, hwr, &att, &files()).unwrap_or_else(|c| panic!("host attach {c}"))
        });
        assert!(real.0.len() > 100, "찾기 기록이 있어야 한다");
        assert_eq!(real.0, host_built.0, "찾기 버스 기록(레지스터·순서·값)이 호스트 빌드와 같다");
        assert_eq!(real.1, host_built.1);
        assert_eq!(real.2, host_built.2);
        assert_eq!(real.3, host_built.3);
        assert_eq!(real.3.0, 100);
        assert_eq!(SLOT.violations(), 0);
    }
}

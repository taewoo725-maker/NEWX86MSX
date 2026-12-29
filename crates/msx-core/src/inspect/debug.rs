// made in Kim.T.W. 수정일 : 2026-12-29
//! 들여다보기 디버거: 멈춤 조건, 한 줄 실행, 감시, 장면 기록.
//!
//! **평소 실행에는 영향이 없다.** `Machine::run_frame` 은 그대로이고, 이 길([`crate::machine::Machine::run_frame_dbg`])은
//! 껍데기가 멈춤 조건이 있거나 디버거·시간표를 쓸 때만 골라 부른다. 명령마다 하는 검사는 모두 이 길 안에 있다.

use crate::z80::{Bus, CpuSwitch, Z80};
use msx_types::Cycles;

/// 멈춤 조건 수
pub const BREAK_MAX: usize = 16;
/// 부름 쌓임 (어떻게 여기 왔나)
pub const CALL_MAX: usize = 32;
/// 한 장면 기록 수
pub const EVENT_MAX: usize = 4096;
/// 명령 길 기록 (방금 지나온 명령 주소)
pub const TRAIL_MAX: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BreakKind {
    /// 이 주소의 명령을 실행하기 앞
    #[default]
    Exec,
    /// 메모리에 씀
    Write,
    /// 메모리를 읽음 (명령 읽기도 같음)
    Read,
    /// I/O 포트에 씀
    Out,
    /// I/O 포트를 읽음
    In,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Break {
    pub kind: BreakKind,
    pub at: u16,
    /// 이 값일 때만 (없으면 아무 값)
    pub value: Option<u8>,
    pub on: bool,
}

/// 멈춘 까닭
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// 조건 번호, 값(읽거나 쓴 값)과 그 앞 값, 그 명령의 주소
    Break { n: usize, value: u8, old: u8, pc: u16 },
    /// 한 줄·부름 건너·끝까지·여기까지 가 끝남
    Step,
    /// 지켜보던 스프라이트를 옮긴 명령을 찾음 ([`Debugger::moved`])
    Moved,
}

/// "누가 움직이나" 의 답
#[derive(Clone, Copy, Default, Debug)]
pub struct Moved {
    /// 화면(VRAM)에 옮긴 명령
    pub pc: u16,
    /// 가져온 RAM 자리 (모르면 없음)
    pub src: Option<u16>,
    /// 그 RAM 자리에 쓴 명령
    pub ram_pc: Option<u16>,
}

/// RAM 을 쓰는 곳을 기다리는 장면 수
const RAM_WAIT: u16 = 120;
/// 방금 읽은 것을 기억하는 수
const READS: usize = 8;

/// 얼마나 갈 것인가
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Run {
    /// 멈춤 조건에 걸릴 때까지
    #[default]
    Free,
    /// 명령 `n` 개
    Count(u32),
    /// 이 주소에 오고 SP 가 이 값 이상 (부름 건너·여기까지)
    Until { pc: u16, sp: u16 },
    /// SP 가 이 값보다 커질 때까지 (지금 일에서 나감)
    Out { sp: u16 },
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum EventKind {
    #[default]
    VramWrite,
    /// VDP 레지스터·명령
    VdpReg,
    /// 음원 (PSG·FM)
    Sound,
    /// 인터럽트 받음
    Irq,
    /// 지켜보는 메모리 쓰기
    MemWrite,
}

/// 장면 기록 하나: 화면 줄과 그 줄 안의 때(0~227)
#[derive(Clone, Copy, Default, Debug)]
pub struct Event {
    pub line: u16,
    pub at: u16,
    pub pc: u16,
    pub kind: EventKind,
    pub addr: u16,
    pub value: u8,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Frame {
    /// 부른 곳과 간 곳
    pub from: u16,
    pub to: u16,
    pub sp: u16,
}

/// 마지막으로 지켜보는 자리를 바꾼 것 ("누가 바꿨나")
#[derive(Clone, Copy, Default, Debug)]
pub struct Writer {
    pub pc: u16,
    pub old: u8,
    pub new: u8,
    pub frame: u64,
}

/// 실행 길의 자리 (장면 중간에 멈췄다 이어 가기)
#[derive(Clone, Copy, Default, Debug)]
pub struct Pos {
    /// 장면 중간이다
    pub mid: bool,
    pub line: u32,
    pub early_f: bool,
    /// 이 장면에서 실행한 명령 수
    pub done: u32,
}

pub struct Debugger {
    pub breaks: [Break; BREAK_MAX],
    pub run: Run,
    pub stop: Option<Stop>,
    pub pos: Pos,
    /// 멈췄다 이어 갈 때 지금 PC 의 실행 조건을 한 번 건너뜀
    pub skip: bool,
    pub calls: [Frame; CALL_MAX],
    pub ncalls: usize,
    pub trail: [u16; TRAIL_MAX],
    pub trail_n: usize,
    /// 마지막 쓴 것을 기억할 주소 (없으면 안 함)
    pub watch: Option<u16>,
    pub writer: Option<Writer>,
    /// 이 VRAM 자리(스프라이트의 세로·가로 2 바이트)에 쓰는 명령을 찾는 중
    pub vwatch: Option<u32>,
    /// 옮기기 앞의 RAM 자리를 쓰는 명령을 기다리는 중
    pub ram_wait: Option<u16>,
    pub ram_left: u16,
    pub moved: Moved,
    /// (자리, 값, 그 명령 번호)
    reads: [(u16, u8, u32); READS],
    nreads: usize,
    /// 장면 기록을 할 것인가
    pub record: bool,
    pub events: [Event; EVENT_MAX],
    pub nevents: usize,
    /// 기록이 넘쳐 버린 수
    pub lost: u32,
}

impl Default for Debugger {
    fn default() -> Self {
        Self::new()
    }
}

impl Debugger {
    pub const fn new() -> Self {
        Self {
            breaks: [Break { kind: BreakKind::Exec, at: 0, value: None, on: false }; BREAK_MAX],
            run: Run::Free,
            stop: None,
            pos: Pos { mid: false, line: 0, early_f: false, done: 0 },
            skip: false,
            calls: [Frame { from: 0, to: 0, sp: 0 }; CALL_MAX],
            ncalls: 0,
            trail: [0; TRAIL_MAX],
            trail_n: 0,
            watch: None,
            writer: None,
            vwatch: None,
            ram_wait: None,
            ram_left: 0,
            moved: Moved { pc: 0, src: None, ram_pc: None },
            reads: [(0, 0, 0); READS],
            nreads: 0,
            record: false,
            events: [Event { line: 0, at: 0, pc: 0, kind: EventKind::VramWrite, addr: 0, value: 0 }; EVENT_MAX],
            nevents: 0,
            lost: 0,
        }
    }

    pub fn clear(&mut self) {
        self.breaks = [Break::default(); BREAK_MAX];
        self.run = Run::Free;
        self.stop = None;
        self.pos = Pos::default();
        self.skip = false;
        self.ncalls = 0;
        self.trail_n = 0;
        self.watch = None;
        self.writer = None;
        self.stop_hunt();
        self.record = false;
        self.nevents = 0;
        self.lost = 0;
    }

    /// 켜진 멈춤 조건이 있나 (껍데기: 있으면 평소에도 이 길로)
    pub fn armed(&self) -> bool {
        self.breaks.iter().any(|b| b.on)
    }

    /// 이 VRAM 자리를 옮기는 명령 찾기를 시작
    pub fn hunt(&mut self, vram: u32) {
        self.stop_hunt();
        self.moved = Moved::default();
        self.vwatch = Some(vram);
    }

    pub fn hunting(&self) -> bool {
        self.vwatch.is_some() || self.ram_wait.is_some()
    }

    pub fn stop_hunt(&mut self) {
        (self.vwatch, self.ram_wait, self.nreads) = (None, None, 0);
    }

    pub fn add(&mut self, b: Break) -> bool {
        match self.breaks.iter().position(|x| !x.on && x.at == b.at && x.kind == b.kind).or_else(|| self.breaks.iter().position(|x| !x.on)) {
            Some(i) => {
                self.breaks[i] = b;
                true
            }
            None => false,
        }
    }

    fn matches(&self, kind: BreakKind, at: u16, v: u8) -> Option<usize> {
        self.breaks.iter().position(|b| {
            let same = match b.kind {
                BreakKind::Out | BreakKind::In => b.at & 0xFF == at & 0xFF,
                _ => b.at == at,
            };
            b.on && b.kind == kind && same && b.value.is_none_or(|w| w == v)
        })
    }

    /// 기록 한 줄 (`record` 일 때만)
    pub fn event(&mut self, e: Event) {
        if !self.record {
            return;
        }
        match self.events.get_mut(self.nevents) {
            Some(s) => {
                *s = e;
                self.nevents += 1;
            }
            None => self.lost += 1,
        }
    }

    /// 방금 지나온 명령 주소 (가장 최근이 0)
    pub fn trail_at(&self, back: usize) -> Option<u16> {
        (back < self.trail_n.min(TRAIL_MAX)).then(|| self.trail[(self.trail_n - 1 - back) % TRAIL_MAX])
    }
}

/// 버스를 감싸 읽기·쓰기를 살핀다
pub struct Spy<'d, B: Bus> {
    pub bus: B,
    pub dbg: &'d mut Debugger,
    pub line: u16,
    pub at: u16,
    pub pc: u16,
    /// 쓰기 앞 값을 알려 주는 함수 값 (감시 주소만): 실행 앞에 읽어 둠
    pub old: u8,
    /// VRAM 주소를 알려 줌 (기록용)
    pub vram_at: u32,
    pub hit: Option<Stop>,
    /// 명령 앞의 SP (스택에서 읽은 것은 "가져온 곳" 이 아님)
    pub sp: u16,
}

impl<B: Bus> Spy<'_, B> {
    fn check(&mut self, kind: BreakKind, at: u16, v: u8) {
        if self.hit.is_none()
            && let Some(n) = self.dbg.matches(kind, at, v)
        {
            self.hit = Some(Stop::Break { n, value: v, old: self.old, pc: self.pc });
        }
    }
    fn note(&mut self, kind: EventKind, addr: u16, value: u8) {
        self.dbg.event(Event { line: self.line, at: self.at, pc: self.pc, kind, addr, value });
    }
    /// 스프라이트 자리에 VRAM 쓰기: 방금 읽은 RAM 자리를 찾아 둔다
    fn moved(&mut self, value: u8) {
        let d = &mut *self.dbg;
        if d.vwatch.is_none_or(|at| self.vram_at.wrapping_sub(at) >= 2) {
            return;
        }
        // 조금 전(32 명령 안)에 같은 값을 읽은 자리
        let now = d.pos.done;
        let src = (0..d.nreads.min(READS)).map(|i| d.reads[(d.nreads - 1 - i) % READS]).find(|r| r.1 == value && now.wrapping_sub(r.2) < 32).map(|r| r.0);
        d.moved = Moved { pc: self.pc, src, ram_pc: None };
        d.vwatch = None;
        match src {
            Some(a) => (d.ram_wait, d.ram_left) = (Some(a), RAM_WAIT),
            None => self.hit = self.hit.or(Some(Stop::Moved)),
        }
    }
    fn wrote(&mut self, a: u16, v: u8) {
        if self.dbg.ram_wait == Some(a) {
            self.dbg.moved.ram_pc = Some(self.pc);
            self.dbg.ram_wait = None;
            self.hit = self.hit.or(Some(Stop::Moved));
        }
        if self.dbg.watch == Some(a) {
            self.note(EventKind::MemWrite, a, v);
        }
        self.check(BreakKind::Write, a, v);
    }
}

impl<B: Bus> Bus for Spy<'_, B> {
    fn read(&mut self, addr: u16) -> u8 {
        let v = self.bus.read(addr);
        // 명령 자신과 스택을 읽는 것은 빼고, RAM 자리(C000h 부터)만
        if self.dbg.vwatch.is_some() && addr >= 0xC000 && addr.wrapping_sub(self.pc) >= 4 && addr.wrapping_sub(self.sp.wrapping_sub(2)) >= 6 {
            self.dbg.reads[self.dbg.nreads % READS] = (addr, v, self.dbg.pos.done);
            self.dbg.nreads += 1;
        }
        self.check(BreakKind::Read, addr, v);
        v
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.bus.write(addr, value);
        self.wrote(addr, value);
    }
    fn write_sp(&mut self, addr: u16, value: u8, sp: u16) {
        self.bus.write_sp(addr, value, sp);
        self.wrote(addr, value);
    }
    fn input(&mut self, port: u16) -> u8 {
        let v = self.bus.input(port);
        self.check(BreakKind::In, port, v);
        v
    }
    fn output(&mut self, port: u16, value: u8) {
        self.bus.output(port, value);
        match port & 0xFF {
            0x98 => {
                self.note(EventKind::VramWrite, self.vram_at as u16, value);
                self.moved(value);
            }
            0x99..=0x9B => self.note(EventKind::VdpReg, port & 0xFF, value),
            0x7C | 0x7D | 0xA0 | 0xA1 | 0xC0..=0xC5 => self.note(EventKind::Sound, port & 0xFF, value),
            _ => {}
        }
        self.check(BreakKind::Out, port, value);
    }
    fn begin(&mut self, cycles: Cycles, sp: u16) -> Option<(bool, u8)> {
        self.bus.begin(cycles, sp)
    }
    fn cpu_switch(&mut self) -> Option<CpuSwitch> {
        self.bus.cpu_switch()
    }
    fn deadline(&self) -> Cycles {
        self.bus.deadline()
    }
}

/// 명령 하나를 실행한 뒤: 길·부름 쌓임을 고친다. `op` = 그 명령의 첫 바이트
pub(crate) fn after(dbg: &mut Debugger, pc: u16, len: u8, op: u8, sp_before: u16, cpu: &Z80) {
    dbg.trail[dbg.trail_n % TRAIL_MAX] = pc;
    dbg.trail_n += 1;
    while dbg.ncalls > 0 && cpu.sp > dbg.calls[dbg.ncalls - 1].sp {
        dbg.ncalls -= 1;
    }
    let call = op == 0xCD || op & 0xC7 == 0xC4 || op & 0xC7 == 0xC7;
    let next = pc.wrapping_add(u16::from(len));
    // 인터럽트 받음: 부름 명령이 아닌데 SP 가 2 줄고 38h 로
    let irq = !call && cpu.sp == sp_before.wrapping_sub(2) && cpu.pc == 0x38;
    if (call && cpu.sp == sp_before.wrapping_sub(2) && cpu.pc != next) || irq {
        if dbg.ncalls == CALL_MAX {
            dbg.calls.copy_within(1.., 0);
            dbg.ncalls -= 1;
        }
        dbg.calls[dbg.ncalls] = Frame { from: pc, to: cpu.pc, sp: cpu.sp };
        dbg.ncalls += 1;
    }
}

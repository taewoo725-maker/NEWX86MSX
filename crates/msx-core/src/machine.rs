// made in Kim.T.W. 수정일 : 2026-12-25
//! 기계 뼈대: 버스와 줄 고리 (단계 2a). 정답지: 9.0.23 `msx.c` 의 `msx_run_frame_inner`·`mem_read`·`mem_write`·
//! `io_read`·`io_write`·`sync_int`·`sched_run`, R800 시간 환산.
//!
//! - 기계 = CPU + 메모리 지도 + I/O 사슬 + 인터럽트 선 + 시간표 + 장치 묶음([`Devices`]).
//! - 장치는 [`Ctx`]로 기계에 닿는다(지금 시각·메모리 지도·인터럽트 선·시간표·인터럽트 벡터).
//!   슬롯 레지스터를 바꾸면 `ctx.remap = true` → 처리 직후(같은 접근 안에서) 칸을 다시 가리킨다(9.0.23 은 즉시 — 결과 같음).
//! - 줄 고리는 9.0.23 과 **같은 순서·같은 예산 계산**: 줄당 228 T, Z80 은 `run(예산 끝, 시간표 next)`로 이어 실행,
//!   R800 은 명령마다 R800 클럭 → Z80 시간 환산, VDP 대기(`io_stall`), 시간표 사건.
//! - 장치별 특수 처리(수직 귀선 직전 조기 F 등)는 [`Devices`] 의 걸이로.

use crate::io::IoChains;
use crate::irq::IrqLines;
use crate::mem::{Claims, MemoryMap};
use crate::sched::{Event, Sched};
use crate::z80::{Bus, CpuSwitch, Z80};
use msx_types::{Cycles, Port};
use crate::inspect::debug::{BreakKind, Debugger, Event as DbgEvent, EventKind, Pos, Run, Spy, Stop, Writer};

/// 줄당 T-state (9.0.23 `MSX_TPL`)
pub const TPL: i32 = 228;
/// `pre_step` 이 명령을 한 번 미룰 때 쓰는 시간 (T, 테이프 가로채기·바깥 장치 기다림)
const HOLD_T: u64 = 100;
/// 프레임당 줄 수
pub const LINES_NTSC: u32 = 262;
pub const LINES_PAL: u32 = 313;

/// 장치가 기계에 닿는 손잡이 (장치 처리 함수 안에서만 산다).
pub struct Ctx<'c, 'a> {
    /// 지금 시각 (이 명령 시작 시각 + 이 명령 안에서 늦춘 만큼)
    pub now: Cycles,
    /// 지금 CPU 의 SP (슬롯을 바꿀 때 스택 그림자 판단)
    pub sp: u16,
    /// CPU 가 R800 인가
    pub r800: bool,
    pub mem: &'c mut MemoryMap<'a>,
    pub irq: &'c mut IrqLines,
    pub sched: &'c mut Sched,
    /// 인터럽트 응답 때 데이터 버스 값
    pub int_vec: &'c mut u8,
    /// 슬롯 레지스터를 바꿨음 → 처리 뒤 칸을 다시 가리킴
    pub remap: bool,
    /// 장치가 생기거나 빠짐 → I/O 사슬 다시
    pub rebuild_io: bool,
    /// 이 명령 안에서 CPU 를 늦춘 T (R800 의 VDP 대기 — 9.0.23 `r800_vdp_wait`)
    pub stall: Cycles,
    /// CPU 를 바꿔 달라는 요청 (명령이 끝난 뒤 적용)
    pub cpu_switch: Option<CpuSwitch>,
}

impl Ctx<'_, '_> {
    /// `t` 시각까지 CPU 를 기다리게 한다 (9.0.23 `r800_vdp_wait`: io_stall += …, cycles = need)
    pub fn wait_until(&mut self, t: Cycles) {
        if self.now < t {
            self.stall += t - self.now;
            self.now = t;
        }
    }
}

/// 기계의 장치 묶음 (기종마다 하나 — 2b 에서 C-BIOS MSX1). 장치 번호(1..=n)의 뜻은 묶음이 정한다.
pub trait Devices {
    /// I/O 장치 번호의 끝 (1..=n, 9.0.23 `io_dev[]` 표 순서 = 사슬 순서)
    fn io_dev_max(&self) -> u8;
    /// 이 기계에서 장치 `dev` 가 포트 `port` 를 가지는가 (9.0.23 `ports(p) && present(m)`)
    fn io_owns(&self, dev: u8, port: u8) -> bool;
    /// I/O 읽기: 내 것이면 `Some` (`port` = 버스의 16 비트 포트, 장치는 보통 [`Port::low`] 만 봄)
    fn io_read(&mut self, c: &mut Ctx<'_, '_>, dev: u8, port: Port) -> Option<u8>;
    /// I/O 쓰기: 처리했으면 true
    fn io_write(&mut self, c: &mut Ctx<'_, '_>, dev: u8, port: Port, v: u8) -> bool;

    /// 슬롯 구성에 따른 R800 접근 대기(turbo R 만). 기본: 없음
    fn r800_delays(&self, _mem: &MemoryMap<'_>) -> Option<[u8; 4]> {
        None
    }

    /// 메모리 칸 특수 장치 상태 (슬롯이 바뀔 때, 9.0.23 `md_build`). 기본: 없음
    fn mem_claims(&self, _block: usize, _ps: usize, _ss: usize) -> Claims {
        Claims::default()
    }
    /// I/O 하나를 본다 (프레임 비교 도구 — 9.0.23 기록 도구의 `msx_io_hook`). 읽기는 사슬이 답한 뒤(없으면 FFh),
    /// 쓰기는 사슬에 넘기기 전. `now` = 그 명령 시작 시각. 기본: 아무것도 안 함(코드 없음)
    #[inline(always)]
    fn io_observe(&mut self, _write: bool, _port: Port, _v: u8, _now: Cycles) {}

    /// 사슬 앞에서 버스를 엿보는 장치(Y8960 — 본체 장치와 같은 포트를 같이 씀)가 있는가. 없으면 아래 둘은 안 부른다
    #[inline(always)]
    fn io_snooping(&self) -> bool {
        false
    }
    /// 쓰기 엿보기: 그 뒤 사슬에도 그대로 넘어간다
    fn io_snoop_write(&mut self, _c: &mut Ctx<'_, '_>, _port: Port, _v: u8) {}
    /// 읽기 가로채기: `Some` 이면 사슬에 묻지 않고 이 값
    fn io_snoop_read(&mut self, _c: &mut Ctx<'_, '_>, _port: Port) -> Option<u8> {
        None
    }

    /// 칸 사슬 읽기 (내 것이면 `Some`)
    fn mem_read(&mut self, _c: &mut Ctx<'_, '_>, _a: u16) -> Option<u8> {
        None
    }
    /// 디스크 롬 숨기기(가상 디스크, `MemoryMap::hide_fdc`) 중 4000h·4001h 읽기: 숨길 값이 있으면 `Some` (9.0.23 `mem_read` 의 `vhd_hide_fdc` 줄). 기본: 없음
    fn mem_hide(&mut self, _c: &mut Ctx<'_, '_>, _a: u16) -> Option<u8> {
        None
    }
    /// 칸 사슬 쓰기 (처리했으면 true)
    fn mem_write(&mut self, _c: &mut Ctx<'_, '_>, _a: u16, _v: u8) -> bool {
        false
    }

    /// 프레임 줄 수 (262 / 313)
    fn frame_lines(&self) -> u32;
    /// 표시 줄 수 (VDP: 192 / 212) — 이 줄에서 수직 귀선
    fn display_lines(&self) -> u32;
    /// 프레임 시작 (9.0.23 `vdp_frame_start` 등)
    fn frame_start(&mut self, _c: &mut Ctx<'_, '_>) {}
    /// 수직 귀선 시작. `early_f` = 직전 줄에서 이미 F 를 세웠음 (9.0.23: 그러면 stat[2] |= 0x40 만)
    fn vblank(&mut self, _c: &mut Ctx<'_, '_>, _early_f: bool) {}
    /// 줄 시작 (VDP 줄 시작·타이머 등)
    fn line_start(&mut self, _c: &mut Ctx<'_, '_>, _line: u32) {}
    /// 줄 끝 (VDP 줄 끝·줄 그리기 등)
    fn line_end(&mut self, _c: &mut Ctx<'_, '_>, _line: u32) {}
    /// 프레임 끝 (PSG 시간 맞추기 등)
    fn frame_end(&mut self, _c: &mut Ctx<'_, '_>) {}
    /// 9.0.23 `sync_int`: 아직 선을 직접 움직이지 않는 장치의 상태를 선에 옮기고 인터럽트 벡터를 정한다
    fn sync_irq(&mut self, _irq: &mut IrqLines, _int_vec: &mut u8) {}
    /// 조기 F 조건: VDP 상태 F 가 아직 0 인가
    fn vdp_f_clear(&self) -> bool {
        false
    }
    /// 조기 F 세우기 (9.0.23 `vdp.stat[0] |= 0x80`)
    fn set_vdp_f(&mut self) {}
    /// 들여다보기 기록용: 다음에 쓸 VRAM 주소 (없으면 0)
    fn dbg_vram_at(&self) -> u32 {
        0
    }
    /// 한 명령씩만 실행해야 하는가 (테이프 가로채기·IDE 호환 감시가 있을 때 — 9.0.23 `m->tape || m->ide_compat`)
    fn single_step(&self) -> bool {
        false
    }
    /// 한 명령씩 실행할 때(`single_step`) 명령을 실행하기 **전에** 부른다 — CPU 레지스터를 보고 고칠 수 있다(9.0.23 `ide_chput_guard`).
    /// `true` 를 돌려주면 이 명령을 미룬 것(테이프 가로채기: 실행하지 않고 줄 예산 100 을 씀, 시계는 그대로 — 9.0.23 과 같음). 기본: 없음
    fn pre_step(&mut self, _cpu: &mut Z80, _mem: &mut MemoryMap<'_>) -> bool {
        false
    }
    /// `pre_step` 이 `true` 로 명령을 미룬 동안 MSX 시간을 흘릴까. `true` = 바깥 장치(가상 하드 USB 읽기)를 기다림 —
    /// Z80 /WAIT 처럼 CPU 만 서고 소리 칩·화면·시간표는 제 시간에 돈다(인터럽트는 명령 사이가 아니라서 안 받음).
    /// 시계까지 세우면 그동안 소리 칩이 표본을 못 만들어 소리가 끊긴다 (2026-12-21 실기 로그). 기본: 안 흘림(테이프 가로채기)
    fn hold_keeps_time(&self) -> bool {
        false
    }
    /// 시간표 사건
    fn event(&mut self, _c: &mut Ctx<'_, '_>, _ev: Event) {}
}

/// CPU 가 보는 버스 (기계의 CPU 를 뺀 나머지를 빌림).
pub struct BusView<'b, 'a, D: Devices> {
    mem: &'b mut MemoryMap<'a>,
    io: &'b mut IoChains,
    irq: &'b mut IrqLines,
    sched: &'b mut Sched,
    int_vec: &'b mut u8,
    dev: &'b mut D,
    now: Cycles,
    sp: u16,
    r800: bool,
    /// 이번 호출 동안 늦춘 T 의 합 (R800 한 명령 경로에서만 생김)
    pub stall: Cycles,
    cpu_switch: Option<CpuSwitch>,
}

impl<'a, D: Devices> BusView<'_, 'a, D> {
    /// 장치 처리 함수를 Ctx 와 함께 부르고, 슬롯·I/O 사슬 변경을 반영한다.
    fn with_ctx<R>(&mut self, f: impl FnOnce(&mut D, &IoChains, &mut Ctx<'_, 'a>) -> R) -> R {
        let mut c = Ctx {
            now: self.now,
            sp: self.sp,
            r800: self.r800,
            mem: &mut *self.mem,
            irq: &mut *self.irq,
            sched: &mut *self.sched,
            int_vec: &mut *self.int_vec,
            remap: false,
            rebuild_io: false,
            stall: Cycles::ZERO,
            cpu_switch: None,
        };
        let r = f(&mut *self.dev, &*self.io, &mut c);
        let (now, stall, remap, rebuild) = (c.now, c.stall, c.remap, c.rebuild_io);
        if c.cpu_switch.is_some() {
            self.cpu_switch = c.cpu_switch;
        }
        self.now = now;
        self.stall += stall;
        if rebuild {
            self.io.invalidate();
        }
        if remap {
            self.remap();
        }
        r
    }

    fn remap(&mut self) {
        let dev = &*self.dev;
        self.mem
            .update_all_pages(self.sp, &mut |b, ps, ss| dev.mem_claims(b, ps, ss));
        // 슬롯이 바뀌면 R800 접근 대기도 다시 (9.0.23 update_page → r800_delay)
        if let Some(delay) = dev.r800_delays(&*self.mem) {
            let r800 = self.cpu_switch.and_then(|s| s.r800);
            self.cpu_switch = Some(CpuSwitch { r800, delay });
        }
    }

    fn ensure_io(&mut self) {
        if !self.io.is_built() {
            let dev = &*self.dev;
            self.io
                .build(1..=dev.io_dev_max(), |d, p| dev.io_owns(d, p));
        }
    }
}

impl<D: Devices> Bus for BusView<'_, '_, D> {
    #[inline(always)]
    fn read(&mut self, a: u16) -> u8 {
        if let Some(v) = self.mem.read_fast(a) {
            return v;
        }
        // 9.0.23 mem_read 느린 길: ① 칸의 특수 장치 사슬 ② FFFFh 확장 슬롯 레지스터 ③ 칸 표
        if self.mem.hide_fdc
            && (a == 0x4000 || a == 0x4001)
            && let Some(v) = self.with_ctx(|d, _, c| d.mem_hide(c, a))
        {
            return v; // 가상 디스크가 플로피를 맡음 — 기종 디스크 롬을 없는 것처럼 (드라이브 문자 A·B 를 가상 디스크가)
        }
        if self.mem.rd_special(a)
            && let Some(v) = self.with_ctx(|d, _, c| d.mem_read(c, a))
        {
            return v;
        }
        if a == 0xFFFF
            && let Some(v) = self.mem.read_ffff_subslot()
        {
            return v;
        }
        self.mem.read_table(a)
    }

    #[inline(always)]
    fn write(&mut self, a: u16, v: u8) {
        let sp = self.sp;
        self.write_sp(a, v, sp);
    }

    #[inline(always)]
    fn write_sp(&mut self, a: u16, v: u8, sp: u16) {
        // 9.0.23 mem_write: ① FFFFh 확장 슬롯 레지스터 ② 칸의 특수 장치 사슬 ③ 칸 표
        if a == 0xFFFF {
            self.sp = sp;
            if self.mem.write_ffff_subslot(v) {
                self.remap();
                return;
            }
        }
        if self.mem.wr_special(a) {
            self.sp = sp;
            if self.with_ctx(|d, _, c| d.mem_write(c, a, v)) {
                return;
            }
        }
        self.mem.write_table(a, v);
    }

    fn input(&mut self, port: u16) -> u8 {
        self.ensure_io();
        let now = self.now;
        let p = Port::new(port);
        let snoop = if self.dev.io_snooping() { self.with_ctx(|d, _, c| d.io_snoop_read(c, p)) } else { None };
        let v = match snoop {
            Some(v) => v,
            None => self.with_ctx(|d, io, c| io.read(port, |dev| d.io_read(c, dev, p))),
        };
        self.dev.io_observe(false, p, v, now);
        v
    }

    fn output(&mut self, port: u16, v: u8) {
        self.ensure_io();
        let p = Port::new(port);
        self.dev.io_observe(true, p, v, self.now);
        if self.dev.io_snooping() {
            self.with_ctx(|d, _, c| d.io_snoop_write(c, p, v));
        }
        self.with_ctx(|d, io, c| io.write(port, |dev| d.io_write(c, dev, p, v)));
    }

    #[inline(always)]
    fn begin(&mut self, cycles: Cycles, sp: u16) -> Option<(bool, u8)> {
        self.now = cycles;
        self.sp = sp;
        Some((self.irq.any(), *self.int_vec))
    }

    #[inline(always)]
    fn deadline(&self) -> Cycles {
        self.sched.next
    }

    #[inline(always)]
    fn cpu_switch(&mut self) -> Option<CpuSwitch> {
        self.cpu_switch.take()
    }
}

/// 기계.
#[derive(Debug)]
pub struct Machine<'a, D: Devices> {
    pub cpu: Z80,
    pub mem: MemoryMap<'a>,
    pub io: IoChains,
    pub irq: IrqLines,
    pub sched: Sched,
    pub dev: D,
    /// 인터럽트 응답 때 데이터 버스 값 (sync_irq 가 정함)
    pub int_vec: u8,
    /// 끝낸 프레임 수
    pub frame: u64,
    /// 이번 프레임 시작 시각
    pub frame_start: Cycles,
    /// 줄 예산 (줄마다 +228, CPU 가 쓴 만큼 −; 넘친 만큼 다음 줄로 이어짐)
    pub line_budget: i32,
    pub cur_line: u32,
    /// 이번 줄 시작 시각
    pub line_start: Cycles,
    /// VDP 대기 (R800)
    pub io_stall: i32,
    /// 바깥 장치(가상 하드의 USB 읽기 등)가 아직이라 명령을 미룬 횟수 — 미룬 동안 MSX 시계(CPU 사이클·소리·MIDI)는 서 있다. 시험판 로그용으로 셸이 읽고 0 으로
    pub wait_spins: u32,
    /// R800 시간 환산 상태
    pub r800_ref: u32,
    pub r800_acc: u32,
    /// R800 속도 % (0 = 100)
    pub r800_pct: u32,
    /// 진단(앱 기록): 인터럽트가 꺼진 채 이어진 줄 수
    pub di: DiCount,
}

/// 진단(앱 기록): 줄 시작에서 인터럽트가 꺼져 있던 줄이 이어진 수 (`run` = 지금 이어지는 중), 켜지며 **끝난** 것 가운데 가장 긴 값
/// (`done`, 가져가는 쪽이 0 으로 되돌림 — 한 번 꺼진 구간이 여러 번 찍히지 않게 끝났을 때만 셈).
/// 기계 상태가 아니라서 저장·비교(`Debug`)에 안 들어간다
#[derive(Clone, Copy, Default)]
pub struct DiCount {
    pub run: u32,
    pub done: u32,
    // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
    /// 지금 이어지는 꺼짐이 시작된 줄 시작의 PC, 그때까지 센 기다림 횟수
    #[cfg(feature = "usb-route")]
    pub start_pc: u16,
    #[cfg(feature = "usb-route")]
    pub start_spins: u32,
    /// 지금까지 장치 기다림으로 명령을 미룬 횟수 (셸이 `wait_spins` 를 0 으로 되돌려도 안 줄어드는 누적)
    #[cfg(feature = "usb-route")]
    pub spins_total: u32,
}

// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
/// 진단: 끝난 인터럽트 꺼짐 가운데 가장 긴 것의 자세한 사실 (줄 수, 시작 줄의 PC, 끝난 줄의 PC, 그동안 장치 기다림 횟수).
/// 꺼짐이 끝날 때만 쓰고(줄마다 아님), 앱 기록이 1 초에 한 번 [`di_diag_take`] 로 가져가며 비운다
#[cfg(feature = "usb-route")]
mod di_diag {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    pub static LINES: AtomicU32 = AtomicU32::new(0);
    pub static START_PC: AtomicU32 = AtomicU32::new(0);
    pub static END_PC: AtomicU32 = AtomicU32::new(0);
    pub static SPINS: AtomicU32 = AtomicU32::new(0);

    /// 꺼짐 하나가 끝남: 지금까지 가장 긴 것이면 자세한 사실을 바꿔 둠
    pub fn note(lines: u32, start_pc: u16, end_pc: u16, spins: u32) {
        if lines >= LINES.load(Relaxed) {
            START_PC.store(u32::from(start_pc), Relaxed);
            END_PC.store(u32::from(end_pc), Relaxed);
            SPINS.store(spins, Relaxed);
            LINES.store(lines, Relaxed);
        }
    }
}

// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
/// 진단: 마지막으로 가져간 뒤 끝난 가장 긴 인터럽트 꺼짐 = (줄 수, 시작 줄의 PC, 끝난 줄의 PC, 그동안 장치 기다림 횟수). 없으면 `None`. 가져가면 비움
#[cfg(feature = "usb-route")]
pub fn di_diag_take() -> Option<(u32, u16, u16, u32)> {
    use core::sync::atomic::Ordering::Relaxed;
    let lines = di_diag::LINES.swap(0, Relaxed);
    if lines == 0 {
        return None;
    }
    Some((
        lines,
        di_diag::START_PC.load(Relaxed) as u16,
        di_diag::END_PC.load(Relaxed) as u16,
        di_diag::SPINS.load(Relaxed),
    ))
}

impl core::fmt::Debug for DiCount {
    fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        Ok(())
    }
}

impl<'a, D: Devices> Machine<'a, D> {
    pub fn new(cpu: Z80, mem: MemoryMap<'a>, dev: D) -> Self {
        Self {
            cpu,
            mem,
            io: IoChains::new(),
            irq: IrqLines::new(),
            sched: Sched::new(),
            dev,
            int_vec: 0xFF,
            frame: 0,
            frame_start: Cycles::ZERO,
            line_budget: 0,
            cur_line: 0,
            line_start: Cycles::ZERO,
            io_stall: 0,
            wait_spins: 0,
            di: DiCount::default(),
            r800_ref: 0,
            r800_acc: 0,
            r800_pct: 100,
        }
    }

    /// CPU 와 버스로 나눠 빌린다.
    pub fn split(&mut self) -> (&mut Z80, BusView<'_, 'a, D>) {
        let Machine {
            cpu,
            mem,
            io,
            irq,
            sched,
            dev,
            int_vec,
            ..
        } = self;
        let (now, sp, r800) = (cpu.cycles, cpu.sp, cpu.r800);
        (
            cpu,
            BusView {
                mem,
                io,
                irq,
                sched,
                int_vec,
                dev,
                now,
                sp,
                r800,
                stall: Cycles::ZERO,
                cpu_switch: None,
            },
        )
    }

    /// 장치 걸이를 Ctx 와 함께 부른다(줄 고리에서).
    pub fn call<R>(&mut self, f: impl FnOnce(&mut D, &mut Ctx<'_, 'a>) -> R) -> R {
        let (_, mut bus) = self.split();
        bus.with_ctx(|d, _, c| f(d, c))
    }

    /// 9.0.23 `sync_int`
    pub fn sync_int(&mut self) {
        self.dev.sync_irq(&mut self.irq, &mut self.int_vec);
        self.cpu.int_line = self.irq.any();
        self.cpu.int_vec = self.int_vec;
    }

    /// 슬롯 표가 바뀐 뒤 모든 칸을 다시 가리킴 (9.0.23 `update_all_pages`)
    pub fn remap(&mut self) {
        let (_, mut bus) = self.split();
        bus.remap();
    }

    /// CPU 가 보는 메모리 읽기 (장치 사슬 포함 — 9.0.23 `msx_mem_read`)
    pub fn mem_read(&mut self, a: u16) -> u8 {
        let (_, mut bus) = self.split();
        bus.read(a)
    }

    fn sched_run(&mut self) {
        while let Some(ev) = self.sched.pop(self.cpu.cycles) {
            self.call(|d, c| d.event(c, ev));
        }
    }

    /// R800 한 명령의 시간 환산 (9.0.23 줄 고리 안의 R800 분기와 같음). `t` = 그 명령의 Z80 클럭 수(step 반환값).
    fn r800_account(&mut self, t: u32) {
        let mut n = if self.cpu.r8c != 0 { self.cpu.r8c } else { 1 };
        self.cpu.r8c = 0;
        // DRAM 갱신 (openMSX `R800RefreshSlow`): 210 클럭마다 짝수 클럭에 맞춰 25 클럭, 그 다음 접근은 페이지 넘김.
        // 주기는 시간으로 재므로 갱신에 쓴 클럭도 다음 주기에 든다
        self.r800_ref += n;
        if self.r800_ref >= 210 {
            let cost = 25 + (self.cpu.r8_total.wrapping_add(n) & 1);
            self.r800_ref = self.r800_ref % 210 + cost;
            n += cost;
            self.cpu.r8_page = -1;
        }
        self.cpu.r8_total = self.cpu.r8_total.wrapping_add(n);
        self.r800_acc = self.r800_acc.wrapping_add(n * 100);
        let div = 2 * if self.r800_pct > 0 {
            self.r800_pct
        } else {
            100
        };
        let mut c = 0u32;
        while self.r800_acc >= div {
            self.r800_acc -= div;
            c += 1;
        }
        self.cpu.cycles = self.cpu.cycles - Cycles::new(u64::from(t)) + Cycles::new(u64::from(c));
        self.line_budget -= c as i32;
    }

    /// 한 프레임 (9.0.23 `msx_run_frame_inner`).
    pub fn run_frame(&mut self) {
        self.frame_start = self.cpu.cycles;
        self.mem.fast_refresh();
        self.call(|d, c| d.frame_start(c));
        self.sync_int();
        let lines = self.dev.display_lines();
        let total = self.dev.frame_lines();
        let mut early_f = false;
        for line in 0..total {
            if line == lines {
                let ef = early_f;
                self.call(|d, c| d.vblank(c, ef));
                early_f = false;
                self.sync_int();
            }
            self.call(|d, c| d.line_start(c, line));
            self.sync_int();
            self.line_start = self.cpu.cycles;
            self.cur_line = line;
            if self.cpu.iff1 {
                // [시험용 소스] diag 전용 — 꺼짐이 끝났을 때만 (줄마다 아님)
                #[cfg(feature = "usb-route")]
                if self.di.run > 0 {
                    di_diag::note(self.di.run, self.di.start_pc, self.cpu.pc, self.di.spins_total.wrapping_sub(self.di.start_spins));
                }
                self.di.done = self.di.done.max(self.di.run);
                self.di.run = 0;
            } else {
                // [시험용 소스] diag 전용 — 꺼짐이 시작한 줄에서만
                #[cfg(feature = "usb-route")]
                if self.di.run == 0 {
                    self.di.start_pc = self.cpu.pc;
                    self.di.start_spins = self.di.spins_total;
                }
                self.di.run += 1;
            }
            self.line_budget += TPL;
            while self.line_budget > 0 {
                // 수직 귀선 직전 줄의 마지막 명령이 IN A,(99h) 이면 그 읽기는 F 가 선 뒤 (9.0.23 4.0.129)
                if line + 1 == lines && !early_f && self.line_budget < 8 && self.dev.vdp_f_clear() {
                    let pc = self.cpu.pc;
                    if self.mem_read(pc) == 0xDB && self.mem_read(pc.wrapping_add(1)) == 0x99 {
                        self.dev.set_vdp_f();
                        early_f = true;
                    }
                }
                if self.dev.single_step() && self.dev.pre_step(&mut self.cpu, &mut self.mem) {
                    self.wait_spins = self.wait_spins.wrapping_add(1);
                    // [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
                    #[cfg(feature = "usb-route")]
                    {
                        self.di.spins_total = self.di.spins_total.wrapping_add(1);
                    }
                    if self.dev.hold_keeps_time() {
                        // 기다리는 동안도 MSX 시계는 흐른다 (CPU 만 섬) — 소리 칩 표본·시간표 사건이 그대로.
                        // 한 번에 흘리는 시간은 다음 예약 사건까지로 끊어, 사건이 늦거나 몰려 오지 않게 한다
                        let to_ev = self.sched.next.get().saturating_sub(self.cpu.cycles.get()).max(1);
                        let adv = HOLD_T.min(to_ev);
                        self.cpu.cycles += Cycles::new(adv);
                        self.line_budget -= adv as i32;
                        if self.cpu.cycles >= self.sched.next {
                            self.sched_run();
                        }
                    } else {
                        // 테이프 가로채기: 9.0.23 과 같게 예산만 쓰고 시계는 그대로
                        self.line_budget -= HOLD_T as i32;
                    }
                    continue;
                }
                let t = if !self.cpu.r800
                    && !self.dev.single_step()
                    && !(line + 1 == lines && !early_f)
                {
                    // Z80 일반 경로: 줄 예산 끝·다음 사건까지 이어 실행 (한 명령씩과 같은 결과)
                    let c0 = self.cpu.cycles;
                    let end = c0 + Cycles::new(self.line_budget as u64);
                    let t1 = {
                        let (cpu, mut bus) = self.split();
                        cpu.run(&mut bus, end)
                    };
                    if !self.cpu.r800 {
                        self.line_budget -= (self.cpu.cycles - c0).get() as i32;
                        self.io_stall = 0;
                        if self.cpu.cycles >= self.sched.next {
                            self.sched_run();
                        }
                        continue;
                    }
                    // 도중에 R800 으로 바뀜: 마지막 명령만 아래에서 R800 시간으로
                    self.line_budget -= (self.cpu.cycles - c0).get() as i32 - t1 as i32;
                    t1
                } else {
                    let (t1, stall) = {
                        let (cpu, mut bus) = self.split();
                        let t1 = cpu.step(&mut bus);
                        (t1, bus.stall)
                    };
                    if stall > Cycles::ZERO {
                        self.cpu.cycles += stall;
                        self.io_stall += stall.get() as i32;
                    }
                    t1
                };
                if self.cpu.r800 {
                    self.r800_account(t);
                } else {
                    self.line_budget -= t as i32;
                }
                if self.io_stall != 0 {
                    self.line_budget -= self.io_stall;
                    self.io_stall = 0;
                }
                if self.cpu.cycles >= self.sched.next {
                    self.sched_run();
                }
            }
            self.call(|d, c| d.line_end(c, line));
            self.sync_int();
        }
        self.call(|d, c| d.frame_end(c));
        self.frame += 1;
    }

    /// 디버거용 한 장면 — [`Machine::run_frame`] 과 같은 차례를 **한 명령씩** 돌고, 멈춤 조건에 걸리면 장면 중간에서 돌아온다
    /// (다음 부름이 그 자리에서 이어 감). `true` = 장면을 끝까지 돎, `false` = 멈춤 (`dbg.stop`).
    ///
    /// 평소 길(`run_frame`)은 이 함수와 따로라서, 디버거를 안 쓰면 CPU 실행에 더해지는 것이 없다.
    pub fn run_frame_dbg(&mut self, dbg: &mut Debugger) -> bool {
        dbg.stop = None;
        // "누가 움직이나": RAM 을 쓰는 곳이 끝내 안 나오면 화면에 옮긴 명령만 알리고 멈춤
        if !dbg.pos.mid && dbg.ram_wait.is_some() {
            dbg.ram_left = dbg.ram_left.saturating_sub(1);
            if dbg.ram_left == 0 {
                dbg.ram_wait = None;
                dbg.stop = Some(Stop::Moved);
                return false;
            }
        }
        let lines = self.dev.display_lines();
        let total = self.dev.frame_lines();
        if !dbg.pos.mid {
            self.frame_start = self.cpu.cycles;
            self.mem.fast_refresh();
            self.call(|d, c| d.frame_start(c));
            self.sync_int();
            dbg.pos = Pos { mid: false, line: 0, early_f: false, done: 0 };
            dbg.nevents = 0;
            dbg.lost = 0;
        }
        for line in dbg.pos.line..total {
            if !dbg.pos.mid {
                if line == lines {
                    let ef = dbg.pos.early_f;
                    self.call(|d, c| d.vblank(c, ef));
                    dbg.pos.early_f = false;
                    self.sync_int();
                }
                self.call(|d, c| d.line_start(c, line));
                self.sync_int();
                self.line_start = self.cpu.cycles;
                self.cur_line = line;
                self.line_budget += TPL;
                dbg.pos.line = line;
                dbg.pos.mid = true;
            }
            while self.line_budget > 0 {
                if line + 1 == lines && !dbg.pos.early_f && self.line_budget < 8 && self.dev.vdp_f_clear() {
                    let pc = self.cpu.pc;
                    if self.mem_read(pc) == 0xDB && self.mem_read(pc.wrapping_add(1)) == 0x99 {
                        self.dev.set_vdp_f();
                        dbg.pos.early_f = true;
                    }
                }
                let pc = self.cpu.pc;
                // 실행 조건: 명령을 하기 앞
                if !core::mem::take(&mut dbg.skip)
                    && !self.cpu.halted
                    && let Some(n) = dbg.breaks.iter().position(|b| b.on && b.kind == BreakKind::Exec && b.at == pc)
                {
                    dbg.stop = Some(Stop::Break { n, value: 0, old: 0, pc });
                    dbg.skip = true;
                    return false;
                }
                if self.dev.single_step() && self.dev.pre_step(&mut self.cpu, &mut self.mem) {
                    self.wait_spins = self.wait_spins.wrapping_add(1);
                    if self.dev.hold_keeps_time() {
                        let to_ev = self.sched.next.get().saturating_sub(self.cpu.cycles.get()).max(1);
                        let adv = HOLD_T.min(to_ev);
                        self.cpu.cycles += Cycles::new(adv);
                        self.line_budget -= adv as i32;
                        if self.cpu.cycles >= self.sched.next {
                            self.sched_run();
                        }
                    } else {
                        self.line_budget -= HOLD_T as i32;
                    }
                    continue;
                }
                let op = self.peek(pc);
                let sp = self.cpu.sp;
                let len = crate::inspect::disasm::disasm(pc, self.cpu.r800, &|a| self.peek(a)).len;
                let old = dbg.watch.map_or(0, |a| self.peek(a));
                // 쓰기 조건의 앞 값: 첫 번째 쓰기 조건 주소
                let cond_old = dbg.breaks.iter().find(|b| b.on && b.kind == BreakKind::Write).map_or(old, |b| self.peek(b.at));
                let at = (228 - self.line_budget).clamp(0, 227) as u16;
                let vram_at = self.dev.dbg_vram_at();
                let irq = self.cpu.int_line && self.cpu.iff1 && !self.cpu.ei_delay;
                if irq {
                    dbg.event(DbgEvent { line: line as u16, at, pc, kind: EventKind::Irq, addr: 0, value: 0 });
                }
                let (t, stall, hit) = {
                    let (cpu, bus) = self.split();
                    let mut spy = Spy { bus, dbg: &mut *dbg, line: line as u16, at, pc, old: cond_old, vram_at, hit: None, sp };
                    let t = cpu.step(&mut spy);
                    (t, spy.bus.stall, spy.hit)
                };
                if stall > Cycles::ZERO {
                    self.cpu.cycles += stall;
                    self.io_stall += stall.get() as i32;
                }
                if self.cpu.r800 {
                    self.r800_account(t);
                } else {
                    self.line_budget -= t as i32;
                }
                if self.io_stall != 0 {
                    self.line_budget -= self.io_stall;
                    self.io_stall = 0;
                }
                if self.cpu.cycles >= self.sched.next {
                    self.sched_run();
                }
                dbg.pos.done = dbg.pos.done.wrapping_add(1);
                crate::inspect::debug::after(dbg, pc, len, op, sp, &self.cpu);
                if let Some(a) = dbg.watch {
                    let new = self.peek(a);
                    if new != old {
                        dbg.writer = Some(Writer { pc, old, new, frame: self.frame });
                    }
                }
                if let Some(s) = hit {
                    dbg.stop = Some(s);
                    return false;
                }
                let done = match &mut dbg.run {
                    Run::Free => false,
                    Run::Count(n) => {
                        *n = n.saturating_sub(1);
                        *n == 0
                    }
                    Run::Until { pc, sp } => self.cpu.pc == *pc && self.cpu.sp >= *sp,
                    Run::Out { sp } => self.cpu.sp > *sp,
                };
                if done {
                    dbg.run = Run::Free;
                    dbg.stop = Some(Stop::Step);
                    return false;
                }
            }
            self.call(|d, c| d.line_end(c, line));
            self.sync_int();
            dbg.pos.mid = false;
            dbg.pos.line = line + 1;
        }
        self.call(|d, c| d.frame_end(c));
        self.frame += 1;
        dbg.pos = Pos::default();
        true
    }

    /// 부작용 없는 읽기: 지금 슬롯 배치의 메모리 (장치 창 — FDC·SCC 레지스터 — 자리는 그 밑 메모리가 보임)
    pub fn peek(&self, a: u16) -> u8 {
        if a == 0xFFFF {
            let ps = usize::from(self.mem.primary >> 6);
            if self.mem.subslotted[ps] {
                return !self.mem.subslot[ps];
            }
        }
        self.mem.read_table(a)
    }
}


// made in Kim.T.W. 수정일 : 2026-12-30
//! L2 멀티태스킹 런타임 (RT1).
//!
//! 설계 원칙(기획안 §2-1 ①, §2-2 결정 B·C·D, §8-4, §8-5 0-D-2):
//! - 에뮬 코어는 스레드를 모른다. 이 크레이트가 같은 [`Pool`] API로 두 구현을 가진다:
//!   호스트([`host`], `std` 스레드 — 시험용)와 UEFI([`uefi`], MP Services로 깨운 코어).
//! - 프레임 안 나눠 하기 [`Pool::par_for`]: 메인 코어도 같이 일하고, 일꾼이 없으면 메인이 혼자 한다.
//!   메인 코어 열쇠([`hal::BspToken`])가 있어야만 부를 수 있다.
//! - 마감 프레임이 있는 일 [`Task`]: 마감 프레임에 결과는 **늘** 준비된다(일꾼이 못 했으면 메인이 하거나 기다림).
//!   누가 하든 결과는 같고, 달라지는 것은 시간뿐이다(결정성).
//! - 코어 사이 데이터: 한쪽만 쓰는 링([`ring::SpscRing`])·작업 값 전달만. 락 없음.
//! - 통계는 코어마다 자기 칸에만 쓴다(한 변수를 여러 코어가 같이 쓰면 느려짐 — 0-D-2 실측).
//! - 일꾼 수를 실행 중에 줄일 수 있다([`Pool::set_active_workers`]) — 온도 관리(RT3)가 쓴다.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod bufpool;
pub mod ring;
pub mod stats;

#[cfg(target_os = "uefi")]
pub mod uefi;

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use hal::BspToken;

/// 일꾼 칸 최대 수 (9.0.23 `MP_MAXW`와 같음).
pub const MAX_WORKERS: usize = 64;

/// 일꾼 등급 수. 숫자가 클수록 메인과 자원을 더 나눠 쓰거나 느린 코어다.
pub const TIERS: usize = 4;

/// 일꾼 등급 (코어가 많은 요즘 CPU를 위한 코어 고르기, 2026-11-24).
///
/// - 일꾼 번호는 등급 순서대로 매긴다(구현이 등급별로 차례로 띄움) → 일꾼 수를 줄이면 낮은 등급부터 빠진다.
/// - `par_for`는 모든 등급이 돕는다(메인도 같이 일하며 기다리는 중이라 순이득).
/// - `Task`는 **더 좋은 등급의 일꾼이 하나라도 한가하면 양보**하고, 모두 바쁠 때만 잡는다.
pub mod tier {
    /// 다른 물리 코어의 첫 스레드 (하이브리드 CPU면 P 코어)
    pub const CORE: usize = 0;
    /// 하이브리드 CPU의 E 코어
    pub const EFFICIENT: usize = 1;
    /// 다른 물리 코어의 둘째 스레드(하이퍼스레딩) — 그 코어의 첫 스레드와 자원을 나눔
    pub const SMT: usize = 2;
    /// 메인(BSP)과 같은 물리 코어의 다른 스레드 — 일하면 메인이 느려짐
    pub const MAIN_SIBLING: usize = 3;
}
/// 동시에 맡겨 둘 수 있는 [`Task`] 수.
pub const MAX_TASKS: usize = 32;

/// 작업 분류. 마감이 위험하면 배경부터 미룬다(결정 B). 값이 작을수록 먼저.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Class {
    /// 소리·화면 — 늘 먼저.
    RealTime = 0,
    Normal = 1,
    Background = 2,
}

/// 결과를 반영할 가상 프레임 번호 (호스트 시간이 아니라 가상 시계 기준).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DueFrame(pub u64);

/// 일꾼이 쉬는 방법. UEFI는 MWAIT 계열, 호스트는 잠깐 돌다 양보.
pub trait Waiter: Sync {
    /// `word`가 `old`와 같은 동안 잠깐 쉰다(그냥 돌아와도 됨 — 호출자가 다시 확인).
    fn wait(&self, word: &AtomicU64, old: u64);
}

/// 일꾼 하나의 통계 — 그 일꾼만 쓴다(한 캐시 줄씩).
#[repr(align(64))]
pub struct WorkerStats {
    /// 맡은 Task 수
    pub tasks: AtomicU64,
    /// par_for 에서 한 항목 수
    pub items: AtomicU64,
    /// 일한 시간(TSC)
    pub busy_ticks: AtomicU64,
    /// 할 일이 없어 쉰 횟수
    pub idle_waits: AtomicU64,
    /// 이 일꾼이 마지막으로 확인한 "일꾼 수 한도" 번호 (set_active_workers 적용 확인용)
    seen: AtomicU64,
    /// 이 일꾼이 도는 코어의 초기 APIC ID (CPUID). 예약 코어에서 일꾼이 돌지 않는지 확인용.
    pub apic: AtomicU32,
    /// 일하는 상태 (이 일꾼만 씀): [`W_FREE`] 한가함 / [`W_CLAIMING`] Task 를 잡는 중 / [`W_BUSY`] 일하는 중.
    /// 낮은 등급이 양보할지 판단하는 데 쓴다.
    work: AtomicU8,
    /// 이 일꾼의 등급 ([`tier`])
    pub tier: AtomicU8,
    /// 지금 어디 (진단, 끝내기에서 안 나간 일꾼 찾기): 1 고리 위 · 2 잠듦(한도 밖) · 3 잠듦 · 4 par_for 돕기 · 5 Task 고르기 · 6 Task 하는 중 · 9 나감
    pub place: AtomicU8,
}

impl WorkerStats {
    const fn new() -> Self {
        Self {
            tasks: AtomicU64::new(0),
            items: AtomicU64::new(0),
            busy_ticks: AtomicU64::new(0),
            idle_waits: AtomicU64::new(0),
            seen: AtomicU64::new(0),
            apic: AtomicU32::new(u32::MAX),
            work: AtomicU8::new(W_FREE),
            tier: AtomicU8::new(0),
            place: AtomicU8::new(0),
        }
    }
}

/// 일꾼 상태: 한가함.
const W_FREE: u8 = 0;
/// 일꾼 상태: Task 를 잡는 중(잡기 결과가 아직 안 남). 아주 짧다(CAS 한 번).
const W_CLAIMING: u8 = 1;
/// 일꾼 상태: Task 를 하거나 par_for 를 돕는 중.
const W_BUSY: u8 = 2;

/// 메인 코어 통계 — 메인만 쓴다.
#[repr(align(64))]
pub struct MainStats {
    /// par_for 에서 메인이 한 항목 수
    pub items: AtomicU64,
    /// 마감에 아무도 안 잡아서 메인이 직접 한 Task 수(물러서기)
    pub task_fallback: AtomicU64,
    /// 마감에 일꾼이 아직 하고 있어 기다린 횟수
    pub task_late_waits: AtomicU64,
}

/// 합산한 통계 (시스템 보기·시험용).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub workers_started: usize,
    pub workers_active: usize,
    pub worker_tasks: u64,
    pub worker_items: u64,
    pub worker_busy_ticks: u64,
    pub worker_idle_waits: u64,
    pub main_items: u64,
    pub task_fallback: u64,
    pub task_late_waits: u64,
}

// ---------------------------------------------------------------- 캐시 줄 배치
/// 값 하나를 캐시 줄(64바이트) 하나에 혼자 둔다.
///
/// 이유: 코어들이 자주 쓰는 변수가 한 줄을 같이 쓰면 줄이 코어 사이를 오가며 느려지고(거짓 공유, 0-D-2 실측 약 2.6배),
/// MWAIT 로 지켜보는 줄(`doorbell`)에 다른 쓰기가 섞이면 쉬는 코어가 헛깨어난다(전력·발열).
#[repr(C, align(64))]
struct Line<T>(T);

impl<T> core::ops::Deref for Line<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

// ---------------------------------------------------------------- par_for 자리
/// par_for 자리. 줄 배치: [generation·count·grain·func: 메인만 쓰고 일꾼은 읽기만] [helpers] [next] [done].
/// `next`·`done`은 일꾼과 메인이 덩어리마다 올리는 가장 뜨거운 변수라 각자 한 줄을 갖는다.
#[repr(C, align(64))]
struct Scope {
    /// 홀수 = 진행 중. 메인만 바꾼다.
    generation: AtomicU64,
    count: UnsafeCell<usize>,
    grain: UnsafeCell<usize>,
    func: UnsafeCell<Option<*const (dyn Fn(usize) + Sync)>>,
    /// 지금 이 자리에 들어와 있는 일꾼 수 (메인은 0이 될 때까지 기다린 뒤 돌아간다)
    helpers: Line<AtomicUsize>,
    next: Line<AtomicUsize>,
    done: Line<AtomicUsize>,
}

// ---------------------------------------------------------------- Task
const T_IDLE: u8 = 0;
const T_WRITING: u8 = 1;
const T_POSTED: u8 = 2;
const T_RUNNING: u8 = 3;
const T_DONE: u8 = 4;
const T_READING: u8 = 5;

/// 모든 Task 앞머리 (타입을 지운 칸).
#[repr(C)]
pub struct TaskHeader {
    state: AtomicU8,
    class: AtomicU8,
    due: AtomicU64,
    /// 이 Task 가 실제로 실행된 횟수(시험용: 정확히 한 번인지)
    runs: AtomicU64,
    run: unsafe fn(*const TaskHeader),
}

/// 마감 프레임이 있는 일 하나: 입력 `I` → 출력 `O`, 함수 `f`.
///
/// 정적(`static`) 자리로 만든다(프레임 경로 할당 금지, 결정 F). 메인 코어만 입력을 쓰고 결과를 읽는다.
#[repr(C)]
pub struct Task<I, O> {
    hdr: TaskHeader,
    f: fn(&I, &mut O),
    input: UnsafeCell<I>,
    output: UnsafeCell<O>,
}

// SAFETY: 입력·출력은 상태(state)로 한 번에 한 코어만 만지도록 지킨다(아래 상태 전이).
unsafe impl<I: Send, O: Send> Sync for Task<I, O> {}

/// [`Task`]를 맡길 때의 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostError {
    /// 이미 맡겨져 있거나 결과를 아직 안 가져감
    Busy,
    /// 맡길 칸이 다 참 (MAX_TASKS)
    Full,
}

/// [`Pool::collect`] 결과.
pub enum Collect<'a, I, O> {
    /// 아직 마감 프레임 전
    NotYet,
    /// 맡긴 적 없음
    NotPosted,
    /// 결과 (다 읽으면 자동으로 Task 가 다시 비어 맡길 수 있게 됨)
    Ready(TaskOutput<'a, I, O>),
}

/// 결과 읽기 손잡이.
pub struct TaskOutput<'a, I, O> {
    task: &'a Task<I, O>,
}

impl<I, O> core::ops::Deref for TaskOutput<'_, I, O> {
    type Target = O;
    fn deref(&self) -> &O {
        // SAFETY: READING 상태 동안 출력은 메인만 본다.
        unsafe { &*self.task.output.get() }
    }
}

impl<I, O> Drop for TaskOutput<'_, I, O> {
    fn drop(&mut self) {
        self.task.hdr.state.store(T_IDLE, Ordering::Release);
    }
}

impl<I: Send, O: Send> Task<I, O> {
    pub const fn new(f: fn(&I, &mut O), input: I, output: O) -> Self {
        Self {
            hdr: TaskHeader {
                state: AtomicU8::new(T_IDLE),
                class: AtomicU8::new(Class::Normal as u8),
                due: AtomicU64::new(0),
                runs: AtomicU64::new(0),
                run: Self::run_erased,
            },
            f,
            input: UnsafeCell::new(input),
            output: UnsafeCell::new(output),
        }
    }

    /// 쉬고 있을 때만 입력을 고친다.
    pub fn with_input<R>(&self, g: impl FnOnce(&mut I) -> R) -> Result<R, PostError> {
        if self.hdr.state.compare_exchange(T_IDLE, T_WRITING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return Err(PostError::Busy);
        }
        // SAFETY: WRITING 상태는 이 호출만 가진다.
        let r = g(unsafe { &mut *self.input.get() });
        self.hdr.state.store(T_IDLE, Ordering::Release);
        Ok(r)
    }

    /// 쉬고 있을 때만 입력과 출력 자리를 함께 고친다 (출력 자리에 일꾼이 쓸 버퍼를 두는 Task 용).
    pub fn with_io<R>(&self, g: impl FnOnce(&mut I, &mut O) -> R) -> Result<R, PostError> {
        if self.hdr.state.compare_exchange(T_IDLE, T_WRITING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return Err(PostError::Busy);
        }
        // SAFETY: WRITING 상태는 이 호출만 가진다.
        let r = g(unsafe { &mut *self.input.get() }, unsafe { &mut *self.output.get() });
        self.hdr.state.store(T_IDLE, Ordering::Release);
        Ok(r)
    }

    /// 타입을 지운 앞머리 포인터. **반드시 Task 전체에서** 만든다.
    ///
    /// `&self.hdr`에서 만든 포인터는 앞머리 바이트에 대한 권한만 가지므로, `run_erased`가 그것을
    /// Task 전체로 되돌려 입력·출력을 읽으면 정의되지 않은 동작(UB)이다 — Miri 가 찾은 것(2026-11-24).
    fn erased(&self) -> *mut TaskHeader {
        self as *const Self as *const TaskHeader as *mut TaskHeader
    }

    /// 실행된 횟수 (시험용).
    pub fn runs(&self) -> u64 {
        self.hdr.runs.load(Ordering::Acquire)
    }

    /// # Safety
    /// `h`는 이 타입의 Task 앞머리여야 하고, 부르는 쪽이 RUNNING 상태를 가지고 있어야 한다.
    unsafe fn run_erased(h: *const TaskHeader) {
        // SAFETY: repr(C) 이고 hdr 가 첫 칸이므로 같은 주소.
        let t = unsafe { &*(h as *const Self) };
        // SAFETY: RUNNING 상태는 이 코어만 가진다.
        unsafe { (t.f)(&*t.input.get(), &mut *t.output.get()) };
        t.hdr.runs.fetch_add(1, Ordering::AcqRel);
    }
}

// ---------------------------------------------------------------- 함께 하기 (Pool::join 의 일꾼 쪽 일)
/// [`Pool::join`] 이 일꾼에게 맡기는 일 하나(타입을 지운 `&mut dyn FnMut`).
struct JoinIn {
    job: Option<JoinTarget>,
    slot: usize,
}

/// 일꾼이 돌릴 것: `join` 의 한 번짜리 일, 또는 기다리지 않고 맡겨 두는 일([`AsyncJob`], [`Pool::spawn_job`])
#[derive(Clone, Copy)]
enum JoinTarget {
    Once(*mut (dyn FnMut() + Send)),
    Async(*mut (dyn AsyncJob + 'static)),
    /// 무리 도우미 ([`Pool::spawn_helper`]): 닫힐 때까지 자리 하나에서 [`Gang::serve_seat`]
    Helper(&'static Gang, u8),
}

impl JoinTarget {
    /// # Safety
    /// 포인터가 가리키는 일이 살아 있고, 이 호출이 끝날 때까지 다른 코어가 만지지 않아야 한다.
    unsafe fn call(self) {
        match self {
            // SAFETY: 부르는 쪽이 보장(위).
            Self::Once(p) => unsafe { (*p)() },
            // SAFETY: 부르는 쪽이 보장(위).
            Self::Async(p) => unsafe { (*p).run() },
            Self::Helper(g, seat) => g.serve_seat(usize::from(seat)),
        }
    }
}

/// 기다리지 않고 일꾼에 맡겨 두는 일 ([`Pool::spawn_job`]). 맡긴 쪽은 일이 끝난 것을 [`Pool::poll_job`] 으로 확인하기 전까지 이 값을 옮기거나 만지지 않는다.
pub trait AsyncJob: Send {
    fn run(&mut self);
}

// SAFETY: 포인터는 `join`·`spawn_job` 이 만들고, 그 일은 `Send` 다. Task 상태(한 번에 한 코어)로 한 코어만 부르고, `join` 은 그 일이 끝났음을 확인한 뒤에야 돌아가며
// `spawn_job` 은 끝났음을 확인하기(`poll_job`·`cancel_job`) 전에는 맡긴 쪽이 그 일을 만지지 않는다.
unsafe impl Send for JoinIn {}

/// 일 하나를 돌린다. UEFI 는 일꾼 코어의 펌웨어 스택이 작을 수 있어(MIDI 합성·영상 해독은 큰 지역 변수를 씀) 칸마다 따로 준 큰 스택
/// ([`set_join_stack`])으로 건너가 돌린다. 칸마다 한 번에 하나만 돌므로(Task 상태) 그 스택은 늘 혼자 쓴다. 스택이 없으면(호스트 등) 그대로 부른다.
fn join_run(i: &JoinIn, _out: &mut ()) {
    let Some(p) = i.job else { return };
    #[cfg(not(all(target_arch = "x86_64", target_os = "uefi")))]
    let _ = i.slot; // 큰 스택은 UEFI 만
    #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
    {
        let (base, len) = (JOIN_STACK_PTR[i.slot].load(Ordering::Acquire), JOIN_STACK_LEN[i.slot].load(Ordering::Acquire));
        if !base.is_null() && len > 0 {
            extern "efiapi" fn tramp(arg: *mut core::ffi::c_void) {
                // SAFETY: `arg` 는 아래에서 넘긴 `&JoinTarget` 의 주소 — 부르는 동안 살아 있다.
                let p = unsafe { *(arg as *const JoinTarget) };
                // SAFETY: `join` 은 `job` 을 살려 둔 채 이 Task 가 끝나기를 기다리고, `spawn_job` 은 맡긴 쪽이 끝남을 확인하기 전에 만지지 않는다.
                unsafe { p.call() };
            }
            let mut pp = p;
            // SAFETY: (base, len) 는 `set_join_stack` 이 건넨 `'static` 메모리이고, 이 칸의 일은 한 번에 하나라 다른 곳에서 쓰지 않는다. `tramp` 는 돌아온다.
            unsafe {
                let stack = core::slice::from_raw_parts_mut(base, len);
                hal::cpu::call_on_stack(stack, tramp, (&raw mut pp).cast());
            }
            return;
        }
    }
    // SAFETY: 위 — 일이 끝날 때까지 맡긴 쪽이 만지지 않는다.
    unsafe { p.call() };
}

/// 칸 `slot` 의 일을 돌릴 큰 스택을 정한다 (UEFI 부팅 때 한 번, 호스트에서는 아무 일 없음). 스택은 이 칸의 일만 쓴다.
pub fn set_join_stack(slot: usize, stack: &'static mut [u8]) {
    #[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
    if slot < JOIN_SLOTS {
        JOIN_STACK_LEN[slot].store(stack.len(), Ordering::Release);
        JOIN_STACK_PTR[slot].store(stack.as_mut_ptr(), Ordering::Release);
    }
    #[cfg(not(all(target_arch = "x86_64", target_os = "uefi")))]
    let _ = (slot, stack);
}

#[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
static JOIN_STACK_PTR: [AtomicPtr<u8>; JOIN_SLOTS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; JOIN_SLOTS];
#[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
static JOIN_STACK_LEN: [AtomicUsize; JOIN_SLOTS] = [const { AtomicUsize::new(0) }; JOIN_SLOTS];

/// [`Pool::join`] 의 칸 수 (0 = MIDI 합성, 1 = 영상 화면 변환, 2 = MIDI 합성 둘째 — 롬 음원 두 대를 서로 다른 일꾼에 나눌 때,
/// 3 = 무리 도우미 자리 0 ([`Pool::spawn_helper`] — 음원 한 대 안을 표본마다 나눌 때), 4 = 롬 음원 켜기,
/// 5.. = 무리 도우미 자리 1..[`GANG_MAX`] (칸 [`helper_slot`]))
pub const JOIN_SLOTS: usize = 5 + GANG_MAX;

/// 되감기 누르기 칸 (맨 끝 — 큰 스택 없음)
pub const REWIND_SLOT: usize = JOIN_SLOTS - 1;

/// 무리 도우미 자리 `seat` 가 쓰는 함께 하기 칸 (자리 0 = 칸 3, 자리 1.. = 칸 5..)
pub const fn helper_slot(seat: usize) -> usize {
    if seat == 0 { 3 } else { 4 + seat }
}
static JOIN_TASKS: [Task<JoinIn, ()>; JOIN_SLOTS] = [const { Task::new(join_run, JoinIn { job: None, slot: 0 }, ()) }; JOIN_SLOTS];

// ---------------------------------------------------------------- Gang (예전 Pair)
/// 무리 일: 일꾼 하나(리더)가 하는 긴 일 안의 아주 잦은 작은 나누기(음원 한 대 안의 표본마다 칩·DSP 몫)를 남는 일꾼 여럿(도우미)과 함께 한다.
///
/// 표본마다(1/32000 초) 나누므로 일꾼을 깨우는 길([`Pool::join`])은 너무 느리다 — 도우미는 리더의 묶음(한 프레임 렌더)이 끝날 때까지 붙어 기다리며 돈다.
/// 그래서 코어가 남을 때만, 음원이 쓸 수 있는 수만큼만 붙인다 (껍데기가 [`Pool::spawn_helper`] 로 자리 0..n 에).
///
/// 흐름: 메인이 [`Self::arm`] → 도우미들([`Pool::spawn_helper`])과 리더 일을 맡김 → 리더는 [`Self::begin`], 표본마다 [`Self::par2`]·[`Self::try_par`], 끝에 [`Self::end`]
/// → 도우미는 닫히면 나간다. 도우미가 없거나(안 잡힘·이미 나감) 모자라면 `par2` 는 리더 혼자 차례로 하고 `try_par` 는 `false` — **누가 하든 결과는 같다**.
/// 도우미가 일꾼을 쥐어 리더가 못 잡히는 일을 막으려고 메인은 리더가 아직 시작 전이면 [`Self::rescue`] 로 도우미를 모두 놓아 준다.
/// 리더가 `begin` 한 뒤로 `end` 까지는 메인이 닫지 않으므로(규약) 기다리는 도우미 수는 그 사이 줄지 않는다 — `try_par` 가 이것에 기댄다.
pub struct Gang {
    /// [`G_STARTED`]·[`G_CLOSED`] 비트. 한 값이라야 "아직 시작 안 했으면 닫는다"([`Self::rescue`])가 리더의 시작과 엇갈리지 않는다
    /// (따로 두면 리더가 시작한 바로 뒤에 도우미가 나가, 두 칩이 서로 기다리는 일(XV-3080)이 끝나지 않을 수 있었음)
    gate: AtomicU8,
    /// 도우미가 한 일 수 (진단, 누적)
    served: AtomicU32,
    seat: [Seat; GANG_MAX],
}

/// [`Gang`] 이 붙일 수 있는 도우미 수의 끝. 음원 안을 나눌 수 있는 조각 수(칩·DSP 몫)가 이보다 훨씬 작아 늘릴 일은 없다
pub const GANG_MAX: usize = 8;

/// 도우미 자리 하나 (자리끼리 캐시 줄을 나누지 않게 떨어뜨림)
#[repr(align(64))]
struct Seat {
    /// P_GONE(도우미 없음) · P_IDLE(도우미가 기다림) · P_POSTED(리더가 일을 건넴) · P_DONE(도우미가 끝냄)
    state: AtomicU8,
    /// 건넨 일 (P_POSTED 동안만 도우미가 읽음, 그 밖에는 리더만 씀)
    job: UnsafeCell<Option<*mut (dyn FnMut() + Send + 'static)>>,
}

impl Seat {
    const fn new() -> Self {
        Self { state: AtomicU8::new(P_GONE), job: UnsafeCell::new(None) }
    }
}

/// 예전 이름 (도우미 하나 — 자리 0)
pub type Pair = Gang;

/// 리더가 이번 묶음을 시작했다
const G_STARTED: u8 = 1;
/// 닫힘: 도우미는 기다리던 중이면 나간다 (리더 끝·메인 구조·거두기)
const G_CLOSED: u8 = 2;

const P_GONE: u8 = 0;
const P_IDLE: u8 = 1;
const P_POSTED: u8 = 2;
const P_DONE: u8 = 3;

// SAFETY: `job` 칸은 자리 상태로 나눠 쓴다 — 리더는 P_POSTED 가 아닐 때만 쓰고(건넬 때는 쓴 뒤 Release 로 P_POSTED), 도우미는 P_POSTED 를 Acquire 로 본 뒤에만 읽는다.
// 건넨 일은 `Send` 이고 리더가 P_DONE 을 볼 때까지 살려 둔다.
unsafe impl Sync for Gang {}

impl Gang {
    pub const fn new() -> Self {
        Self { gate: AtomicU8::new(G_CLOSED), served: AtomicU32::new(0), seat: [const { Seat::new() }; GANG_MAX] }
    }

    /// 메인: 도우미를 맡기기 직전에. 앞 묶음의 리더와 도우미가 모두 끝났을 때만 부른다 (칸이 비었음을 확인한 뒤).
    pub fn arm(&self) {
        for s in &self.seat {
            s.state.store(P_GONE, Ordering::Relaxed);
        }
        self.gate.store(0, Ordering::Release);
    }

    /// 리더: 묶음을 시작한다 (이 뒤로는 메인이 도우미를 구조하지 않는다)
    pub fn begin(&self) {
        self.gate.fetch_or(G_STARTED, Ordering::AcqRel);
    }

    /// 리더: 묶음이 끝났다 — 도우미를 놓아 준다
    pub fn end(&self) {
        self.gate.fetch_or(G_CLOSED, Ordering::AcqRel);
    }

    /// 메인: 리더가 아직 시작도 못 했으면(도우미가 일꾼을 쥐고 있어 리더가 못 잡혔을 수 있음) 도우미를 놓아 준다. 놓아 줬으면 `true`.
    pub fn rescue(&self) -> bool {
        self.gate.compare_exchange(0, G_CLOSED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    /// 메인: 닫는다 (거둘 때). 리더가 일을 건넨 중이면 도우미는 그 일을 마친 뒤 나간다.
    pub fn close(&self) {
        self.gate.fetch_or(G_CLOSED, Ordering::AcqRel);
    }

    /// 도우미가 지금까지 한 일 수 (진단)
    pub fn served(&self) -> u32 {
        self.served.load(Ordering::Relaxed)
    }

    /// 지금 붙어 기다리는 도우미 수 (리더가 부른다 — `begin` 뒤 `end` 앞에서는 줄지 않는다)
    pub fn helpers(&self) -> usize {
        self.seat.iter().filter(|s| s.state.load(Ordering::Acquire) == P_IDLE).count()
    }

    /// 도우미 코어 (자리 0): [`Self::serve_seat`]
    pub fn serve(&self) {
        self.serve_seat(0);
    }

    /// 도우미 코어: 자리 `seat` 에 앉아 닫힐 때까지 리더가 건네는 일을 한다. 이미 닫혔거나 자리가 차 있으면 바로 나간다.
    pub fn serve_seat(&self, seat: usize) {
        let Some(st) = self.seat.get(seat) else { return };
        if self.gate.load(Ordering::Acquire) & G_CLOSED != 0 || st.state.compare_exchange(P_GONE, P_IDLE, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return;
        }
        let mut n = 0u32;
        loop {
            match st.state.load(Ordering::Acquire) {
                P_POSTED => {
                    // SAFETY: P_POSTED 를 Acquire 로 봤으니 리더가 쓴 일이 보이고, 리더는 P_DONE 을 볼 때까지 그 일을 살려 두고 칸을 안 쓴다.
                    if let Some(p) = unsafe { *st.job.get() } {
                        // SAFETY: 위 — 살아 있고, 이 동안 리더는 그 일을 만지지 않는다(리더는 다른 일 `main` 만 함).
                        unsafe { (*p)() };
                    }
                    n = n.wrapping_add(1);
                    st.state.store(P_DONE, Ordering::Release);
                }
                P_IDLE => {
                    if self.gate.load(Ordering::Acquire) & G_CLOSED != 0 && st.state.compare_exchange(P_IDLE, P_GONE, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.served.fetch_add(n, Ordering::Relaxed);
                        return;
                    }
                    core::hint::spin_loop();
                }
                _ => core::hint::spin_loop(),
            }
        }
    }

    /// 리더: `job` 은 기다리는 도우미 하나에서, `main` 은 이 코어에서 동시에 하고 둘 다 끝나면 돌아온다.
    /// 도우미가 없으면 `job` 다음 `main` 을 차례로 한다. 두 일은 서로 다른 값만 만져야 한다 (그래야 어느 쪽이 하든 결과가 같다).
    pub fn par2(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut()) {
        if !self.try_par(&mut [job], main) {
            job();
            main();
        }
    }

    /// 리더: `jobs[i]` 를 기다리는 도우미 하나씩에, `main` 을 이 코어에 맡겨 **모두 동시에** 돌리고 다 끝나면 `true`.
    /// 기다리는 도우미가 `jobs.len()` 보다 적으면 아무것도 하지 않고 `false`. 일들은 서로 다른 값만 만지거나, 서로를 기다려도 된다(모두 동시에 도므로).
    pub fn try_par(&self, jobs: &mut [&mut (dyn FnMut() + Send)], main: &mut dyn FnMut()) -> bool {
        let n = jobs.len();
        if n > GANG_MAX {
            return false;
        }
        let mut pick = [usize::MAX; GANG_MAX];
        let mut k = 0;
        for (i, s) in self.seat.iter().enumerate() {
            if k < n && s.state.load(Ordering::Acquire) == P_IDLE {
                pick[k] = i;
                k += 1;
            }
        }
        if k < n {
            return false;
        }
        for (j, &i) in jobs.iter_mut().zip(pick.iter()) {
            let st = &self.seat[i];
            let p: *mut (dyn FnMut() + Send + '_) = &mut **j;
            // SAFETY: 수명 지우기 — 아래에서 P_DONE 을 볼 때까지(도우미가 다 함) 이 함수가 돌아가지 않으므로 일은 살아 있다.
            let p: *mut (dyn FnMut() + Send + 'static) = unsafe { core::mem::transmute(p) };
            // SAFETY: 자리가 P_IDLE 이라 도우미는 칸을 읽지 않는다 (리더만 씀).
            unsafe { *st.job.get() = Some(p) };
            // `begin` 뒤에는 닫히지 않으므로 P_IDLE 인 도우미는 나가지 않는다 — 이 바꿈은 늘 된다
            let posted = st.state.compare_exchange(P_IDLE, P_POSTED, Ordering::AcqRel, Ordering::Relaxed).is_ok();
            if !posted {
                // 규약을 어긴 드문 때(리더가 `begin` 없이 부름 등): 이 일만 여기서 한다 — 앞 일들과 서로 기다리는 일이면 결과는 맞지만 동시가 아니다
                // SAFETY: 위와 같음 (P_GONE).
                unsafe { *st.job.get() = None };
                (**j)();
            }
        }
        main();
        for &i in pick.iter().take(n) {
            let st = &self.seat[i];
            // SAFETY: 읽기만 — 건넨 일이 있었는지 (위에서 이 리더만 씀)
            if unsafe { (*st.job.get()).is_none() } {
                continue;
            }
            while st.state.load(Ordering::Acquire) != P_DONE {
                core::hint::spin_loop();
            }
            // SAFETY: P_DONE — 도우미는 다 했고 다음 P_POSTED 전에는 칸을 안 읽는다.
            unsafe { *st.job.get() = None };
            st.state.store(P_IDLE, Ordering::Release);
        }
        true
    }
}

impl Default for Gang {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- Pool
/// 일꾼 묶음. `static`으로 만들거나(UEFI) 부팅 때 한 번 잡는다(호스트).
///
/// 줄 배치(`repr(C)`로 선언 순서 고정): [doorbell 혼자] [드물게 바뀌는 제어 값들] [Scope …] [tasks] [코어별 통계].
#[repr(C)]
pub struct Pool {
    /// 일꾼이 MWAIT 로 지켜보는 줄 — 다른 값과 섞지 않는다.
    doorbell: Line<AtomicU64>,
    stop: AtomicBool,
    next_id: AtomicUsize,
    started: AtomicUsize,
    exited: AtomicUsize,
    /// 구현(호스트·UEFI)이 띄운 일꾼 수. `stop`은 이 수만큼 끝나야 "모두 끝남"으로 본다.
    launched: AtomicUsize,
    /// 등급 k 의 첫 일꾼 번호 (`[0]`은 늘 0, 없는 등급은 MAX). [`tier`] 참고.
    tier_start: [AtomicUsize; TIERS],
    active_limit: AtomicUsize,
    limit_epoch: AtomicU64,
    scope: Scope,
    tasks: [AtomicPtr<TaskHeader>; MAX_TASKS],
    stats: [WorkerStats; MAX_WORKERS],
    main: MainStats,
}

// SAFETY: 공유 칸은 원자 값이고, UnsafeCell 칸(scope)은 generation·helpers 규약으로 지킨다(par_for 주석).
unsafe impl Sync for Pool {}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

impl Pool {
    pub const fn new() -> Self {
        Self {
            doorbell: Line(AtomicU64::new(0)),
            stop: AtomicBool::new(false),
            next_id: AtomicUsize::new(0),
            started: AtomicUsize::new(0),
            exited: AtomicUsize::new(0),
            launched: AtomicUsize::new(0),
            tier_start: [AtomicUsize::new(0), AtomicUsize::new(usize::MAX), AtomicUsize::new(usize::MAX), AtomicUsize::new(usize::MAX)],
            active_limit: AtomicUsize::new(MAX_WORKERS),
            limit_epoch: AtomicU64::new(0),
            scope: Scope {
                generation: AtomicU64::new(0),
                count: UnsafeCell::new(0),
                grain: UnsafeCell::new(1),
                func: UnsafeCell::new(None),
                helpers: Line(AtomicUsize::new(0)),
                next: Line(AtomicUsize::new(0)),
                done: Line(AtomicUsize::new(0)),
            },
            tasks: [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_TASKS],
            stats: [const { WorkerStats::new() }; MAX_WORKERS],
            main: MainStats { items: AtomicU64::new(0), task_fallback: AtomicU64::new(0), task_late_waits: AtomicU64::new(0) },
        }
    }

    fn ring(&self) {
        self.doorbell.fetch_add(1, Ordering::AcqRel);
    }

    /// 시작한 일꾼 수.
    pub fn workers_started(&self) -> usize {
        self.started.load(Ordering::Acquire)
    }

    /// 지금 일을 받는 일꾼 수.
    pub fn workers_active(&self) -> usize {
        self.workers_started().min(self.active_limit.load(Ordering::Acquire))
    }

    /// 일을 받는 일꾼 수를 줄이거나 늘린다(온도 관리 RT3). 0이면 메인 혼자.
    /// 모든 일꾼이 새 한도를 확인할 때까지 `spins`번 기다리고, 확인되면 true.
    pub fn set_active_workers(&self, _t: &BspToken, n: usize, spins: u64) -> bool {
        self.active_limit.store(n.min(MAX_WORKERS), Ordering::Release);
        let e = self.limit_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.ring();
        let started = self.workers_started().min(MAX_WORKERS);
        for _ in 0..spins.max(1) {
            if self.stats[..started].iter().all(|s| s.seen.load(Ordering::Acquire) >= e) {
                return true;
            }
            self.ring();
            core::hint::spin_loop();
        }
        false
    }

    /// 일꾼 코어(스레드)에서 도는 본체. `stop` 될 때까지 돈다.
    pub fn worker_main(&'static self, waiter: &dyn Waiter) {
        let id = self.next_id.fetch_add(1, Ordering::AcqRel);
        if id >= MAX_WORKERS {
            self.exited.fetch_add(1, Ordering::AcqRel);
            return;
        }
        let st = &self.stats[id];
        st.apic.store(hal::cpu::apic_id(), Ordering::Relaxed);
        st.tier.store(self.tier_of(id) as u8, Ordering::Relaxed);
        self.started.fetch_add(1, Ordering::AcqRel);
        let mut last_gen = 0u64;
        loop {
            let epoch = self.limit_epoch.load(Ordering::Acquire);
            let bell = self.doorbell.load(Ordering::Acquire);
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            let over_limit = id >= self.active_limit.load(Ordering::Acquire);
            st.seen.store(epoch, Ordering::Release);
            if over_limit {
                st.idle_waits.fetch_add(1, Ordering::Relaxed);
                waiter.wait(&self.doorbell, bell);
                continue;
            }
            // par_for 는 짝도 돕는다: 메인도 같이 일하며 끝나기를 기다리는 중이라 도우면 순이득.
            let mut worked = self.help_scope(st, &mut last_gen);
            // Task 는 메인이 에뮬을 도는 동안 따로 하는 일이라, 더 좋은 등급의 일꾼이 쉬고 있으면 양보한다.
            let my_tier = self.tier_of(id);
            if let Some((h, more)) = self.pick_task(my_tier, st) {
                if more && self.has_lower_tiers() {
                    // 남은 Task 가 있다: 양보하고 잠든 낮은 등급 일꾼이 "이제 다들 바쁜지" 다시 보게 깨운다.
                    self.ring();
                }
                let t0 = hal::time::tsc();
                // SAFETY: pick_task 가 RUNNING 을 잡았다.
                unsafe { ((*h).run)(h) };
                // 바쁨 표시를 DONE 보다 먼저 내린다: 메인이 DONE 을 보고 다음 Task 를 맡기면,
                // 낮은 등급 일꾼은 (그 맡김을 본 뒤에) 이 일꾼이 이미 한가함을 반드시 본다.
                // 집계도 DONE 보다 먼저: DONE 을 본 쪽은 집계가 이미 올라가 있음을 본다(시험이 늦은 집계에 속지 않게).
                st.tasks.fetch_add(1, Ordering::Relaxed);
                st.busy_ticks.fetch_add(hal::time::tsc().wrapping_sub(t0), Ordering::Relaxed);
                st.work.store(W_FREE, Ordering::Release);
                // SAFETY: Task 는 'static.
                unsafe { (*h).state.store(T_DONE, Ordering::Release) };
                worked = true;
            }
            if !worked {
                st.idle_waits.fetch_add(1, Ordering::Relaxed);
                waiter.wait(&self.doorbell, bell);
            }
        }
        self.exited.fetch_add(1, Ordering::AcqRel);
    }

    /// 진행 중인 par_for 를 돕는다. 도왔으면 true.
    fn help_scope(&self, st: &WorkerStats, last_gen: &mut u64) -> bool {
        let s = &self.scope;
        let g = s.generation.load(Ordering::Acquire);
        if g & 1 == 0 || g == *last_gen {
            return false;
        }
        *last_gen = g;
        s.helpers.fetch_add(1, Ordering::SeqCst);
        let mut did = 0u64;
        if s.generation.load(Ordering::SeqCst) == g {
            st.work.store(W_BUSY, Ordering::Relaxed);
            let t0 = hal::time::tsc();
            // SAFETY: generation 이 g(진행 중)이고 helpers 에 들어와 있는 동안 메인은 이 칸을 바꾸지 않는다.
            let (count, grain, f) = unsafe { (*s.count.get(), *s.grain.get(), (*s.func.get()).unwrap_unchecked()) };
            loop {
                let i = s.next.fetch_add(grain, Ordering::AcqRel);
                if i >= count {
                    break;
                }
                let end = (i + grain).min(count);
                for k in i..end {
                    // SAFETY: 위와 같음 — 메인은 done==count 와 helpers==0 을 본 뒤에야 돌아간다.
                    unsafe { (*f)(k) };
                }
                s.done.fetch_add(end - i, Ordering::AcqRel);
                did += (end - i) as u64;
            }
            st.busy_ticks.fetch_add(hal::time::tsc().wrapping_sub(t0), Ordering::Relaxed);
            st.work.store(W_FREE, Ordering::Release);
        }
        // 집계를 빠져나가기(helpers 감소) 전에: 메인은 helpers==0 을 본 뒤 돌아가므로, 돌아온 직후의 통계에 이미 들어 있다.
        st.items.fetch_add(did, Ordering::Relaxed);
        s.helpers.fetch_sub(1, Ordering::SeqCst);
        did > 0
    }

    /// 맡겨진 Task 중 가장 급한 것(분류가 앞서고 마감이 이른 것)을 골라 RUNNING 으로 잡는다.
    /// 함께 돌려주는 bool: 이것 말고도 맡겨진(아무도 안 잡은) Task 가 더 있었는지.
    ///
    /// `my_tier`가 가장 좋은 등급이 아니면, 맡겨진 Task 를 **찾은 뒤** 잡기 직전에 더 좋은 등급의 한가한 일꾼이
    /// 있는지 보고 있으면 양보한다. (2026-11-24 Miri 시드 5: 찾기 전에 보면, 방금 한가해진 일꾼의 "바쁨"을
    /// 옛 값으로 읽어 양보를 놓칠 수 있었다. 찾은 뒤에 보면 "일꾼 한가해짐 → DONE → 메인이 다음 Task 맡김 →
    /// 여기서 그 Task 를 봄"의 순서가 보장되어 한가함을 반드시 본다.)
    ///
    /// 상태 표시: 잡기 **전에** "잡는 중"(W_CLAIMING)을 세우고, 잡으면 "일하는 중"(W_BUSY), 못 잡으면 "한가함".
    /// - 잡기(CAS)가 Release 라서 RUNNING 을 본 쪽(메인 → 다음 Task 맡김 → 낮은 등급)은 적어도 "잡는 중"을 본다
    ///   (잡은 뒤에야 세우면 낮은 등급이 "한가함"을 읽고 양보해 아무도 안 잡을 수 있었다 — Miri).
    /// - 낮은 등급은 "잡는 중"을 보면 결과가 날 때까지 잠깐 기다렸다 판단한다(그냥 "바쁨"으로 보면, 좋은 등급이
    ///   잡으려던 바로 그 Task 를 낮은 등급이 먼저 가져갈 수 있었다 — Miri 시드 6).
    fn pick_task(&self, my_tier: usize, st: &WorkerStats) -> Option<(*const TaskHeader, bool)> {
        let mut best: Option<(*const TaskHeader, u8, u64)> = None;
        let mut posted = 0usize;
        for slot in &self.tasks {
            let p = slot.load(Ordering::Acquire);
            if p.is_null() {
                continue;
            }
            // SAFETY: 칸에는 'static Task 앞머리만 들어간다.
            let h = unsafe { &*p };
            if h.state.load(Ordering::Acquire) != T_POSTED {
                continue;
            }
            posted += 1;
            let (c, d) = (h.class.load(Ordering::Relaxed), h.due.load(Ordering::Relaxed));
            if best.is_none_or(|(_, bc, bd)| (c, d) < (bc, bd)) {
                best = Some((p, c, d));
            }
        }
        let (p, _, _) = best?;
        if my_tier != tier::CORE && self.free_better_worker_exists(my_tier) {
            return None;
        }
        // SAFETY: 위와 같음.
        let h = unsafe { &*p };
        st.work.store(W_CLAIMING, Ordering::Relaxed);
        if h.state.compare_exchange(T_POSTED, T_RUNNING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            // 잡은 뒤 한 번 더: 같은 Task 객체가 "끝남 → 다시 맡김"으로 재사용되면(ABA), 위의 확인과 잡기 사이에
            // 좋은 등급이 한가해졌을 수 있다(Miri 시드 20). 이 잡기는 그 새 맡김을 본 것이라 이제는 한가함이 보인다.
            // 그러면 되돌려 놓고(POSTED) 초인종을 울려 좋은 등급이 잡게 한다. 잡은 동안은 이 일꾼만 만지므로 안전.
            if my_tier != tier::CORE && self.free_better_worker_exists(my_tier) {
                h.state.store(T_POSTED, Ordering::Release);
                st.work.store(W_FREE, Ordering::Release);
                self.ring();
                return None;
            }
            st.work.store(W_BUSY, Ordering::Release);
            Some((p as *const _, posted > 1))
        } else {
            st.work.store(W_FREE, Ordering::Release);
            None
        }
    }

    /// 일꾼 번호 → 등급.
    fn tier_of(&self, id: usize) -> usize {
        (1..TIERS).rev().find(|&k| id >= self.tier_start[k].load(Ordering::Acquire)).unwrap_or(tier::CORE)
    }

    /// 등급 `k`보다 좋은 등급의 일꾼 중 일을 받을 수 있는데(한도 안) 한가한 일꾼이 있는지.
    fn free_better_worker_exists(&self, k: usize) -> bool {
        let n = self
            .workers_started()
            .min(self.tier_start[k].load(Ordering::Acquire))
            .min(self.active_limit.load(Ordering::Acquire))
            .min(MAX_WORKERS);
        self.stats[..n].iter().any(|s| loop {
            match s.work.load(Ordering::Acquire) {
                W_FREE => break true,
                W_BUSY => break false,
                // 잡는 중: 결과(바쁨/한가함)가 곧 난다. 기다렸다 다시 본다.
                _ => core::hint::spin_loop(),
            }
        })
    }

    fn has_lower_tiers(&self) -> bool {
        self.yield_boundary().is_some_and(|b| b < self.workers_started())
    }

    /// 등급 `k`의 첫 일꾼 번호를 정한다. 구현(호스트·UEFI)이 **앞 등급 일꾼이 모두 들어온 뒤**,
    /// 그 등급을 띄우기 직전에 부른다(그래야 번호가 등급 순서가 된다).
    pub fn set_tier_start(&self, k: usize, first_id: usize) {
        if (1..TIERS).contains(&k) {
            self.tier_start[k].store(first_id, Ordering::Release);
        }
    }

    /// 등급 `k`의 첫 일꾼 번호 (그 등급이 없으면 `None`).
    pub fn tier_start(&self, k: usize) -> Option<usize> {
        let n = self.tier_start.get(k)?.load(Ordering::Acquire);
        (n < MAX_WORKERS).then_some(n)
    }

    /// 가장 좋은 등급(0)이 아닌 첫 일꾼 번호 — 이보다 앞 번호는 "좋은 등급", 이후는 "양보하는 등급".
    pub fn yield_boundary(&self) -> Option<usize> {
        (1..TIERS).filter_map(|k| self.tier_start(k)).min()
    }

    /// 프레임 안 나눠 하기: `f(0)`..`f(count-1)`을 일꾼과 메인이 `grain`개씩 나눠 한다. 다 끝나야 돌아온다.
    ///
    /// 일꾼이 없거나(코어 1개·모두 꺼짐) 일이 적으면 메인이 혼자 한다(최악이어도 지금 속도).
    /// 메인 코어 열쇠가 있어야 부를 수 있다(일꾼은 못 부름).
    pub fn par_for(&self, _t: &BspToken, count: usize, grain: usize, f: &(dyn Fn(usize) + Sync)) {
        let grain = grain.max(1);
        if count == 0 {
            return;
        }
        if self.workers_active() == 0 || count <= grain {
            for i in 0..count {
                f(i);
            }
            self.main.items.fetch_add(count as u64, Ordering::Relaxed);
            return;
        }
        let s = &self.scope;
        // 지난 par_for 가 완전히 끝났음(helpers==0)은 아래 끝부분에서 보장했다.
        let fp: *const (dyn Fn(usize) + Sync + '_) = f;
        // SAFETY: 수명 지우기 — 메인이 이 함수 안에서 모든 일꾼이 빠져나갈 때까지(helpers==0) 기다리므로
        // f 는 일꾼이 쓰는 동안 늘 살아 있다. 같은 모양의 넓은 포인터끼리 바꾼다.
        let fp: *const (dyn Fn(usize) + Sync + 'static) = unsafe { core::mem::transmute(fp) };
        // SAFETY: generation 이 짝수(쉬는 중)인 동안 이 칸들은 메인만 쓴다.
        unsafe {
            *s.count.get() = count;
            *s.grain.get() = grain;
            *s.func.get() = Some(fp);
        }
        s.next.store(0, Ordering::Relaxed);
        s.done.store(0, Ordering::Relaxed);
        let g = s.generation.load(Ordering::Relaxed) + 1; // 홀수 = 진행 중
        s.generation.store(g, Ordering::SeqCst);
        self.ring();
        // 메인도 일한다
        let mut mine = 0u64;
        loop {
            let i = s.next.fetch_add(grain, Ordering::AcqRel);
            if i >= count {
                break;
            }
            let end = (i + grain).min(count);
            for k in i..end {
                f(k);
            }
            s.done.fetch_add(end - i, Ordering::AcqRel);
            mine += (end - i) as u64;
        }
        while s.done.load(Ordering::Acquire) < count {
            core::hint::spin_loop();
        }
        s.generation.store(g + 1, Ordering::SeqCst); // 쉬는 중
        while s.helpers.load(Ordering::SeqCst) != 0 {
            core::hint::spin_loop();
        }
        self.main.items.fetch_add(mine, Ordering::Relaxed);
    }

    /// 조각 나눠 하기(안전한 겉모습): `items[i]` 마다 `f(i, &mut items[i])` 를 일꾼과 메인이 나눠 한다. 다 끝나야 돌아온다.
    ///
    /// [`Pool::par_for`] 는 각 번호를 정확히 한 번, 한 코어에서만 부르므로 조각마다 `&mut` 를 건네도 겹치지 않는다
    /// (화면 확대 줄 나눠 그리기 — 조각이 서로 다른 줄 범위만 가짐). 일꾼이 없으면 메인이 차례로 한다.
    pub fn par_each_mut<T: Send>(&self, t: &BspToken, items: &mut [T], f: &(dyn Fn(usize, &mut T) + Sync)) {
        struct Base<T>(*mut T);
        impl<T> Base<T> {
            /// # Safety
            /// `i` 는 원래 조각 안이어야 하고, 같은 `i` 를 두 코어가 동시에 얻으면 안 된다.
            #[allow(clippy::mut_from_ref)] // 번호마다 한 코어만 얻는 규칙으로 겹치지 않음 (위)
            unsafe fn at(&self, i: usize) -> &mut T {
                // SAFETY: 호출하는 쪽이 보장(위).
                unsafe { &mut *self.0.add(i) }
            }
        }
        // SAFETY: 번호마다 한 코어만 그 칸을 만진다(아래).
        unsafe impl<T: Send> Sync for Base<T> {}
        let n = items.len();
        let base = Base(items.as_mut_ptr());
        self.par_for(t, n, 1, &|i| {
            // SAFETY: i < n 이고 par_for 는 각 i 를 한 번만 부르므로 이 `&mut` 는 다른 코어의 것과 겹치지 않는다.
            // `items` 는 이 함수가 돌아올 때까지 빌려 있다.
            let item = unsafe { base.at(i) };
            f(i, item);
        });
    }

    /// 함께 하기: `job` 은 일꾼 코어 하나에, `main` 은 이 코어(메인)에 맡겨 **동시에** 하고 둘 다 끝나면 `main` 의 값을 돌려준다.
    ///
    /// 일꾼이 없거나(코어 1~2개·모두 꺼짐), 칸 `slot`(0..[`JOIN_SLOTS`])이 이미 쓰이는 중이거나, Task 칸이 가득 차면 메인이 `job` 다음 `main` 순서로 혼자 한다.
    /// 일꾼이 아직 `job` 을 안 잡았으면 메인이 `main` 을 끝낸 뒤 직접 한다([`Pool::collect`] 의 규칙) — 누가 하든 `job` 은 정확히 한 번 돌고,
    /// `job` 과 `main` 이 서로 다른 값만 만지면 결과는 혼자 할 때와 같다(결정성). 시간만 달라진다.
    /// `slot` 마다 쓰는 쪽이 정해져 있다(0 = MIDI 합성, 1 = 영상 화면 변환, 2 = MIDI 합성 둘째) — 같은 칸을 두 곳이 동시에 쓰지 않도록.
    /// `main` 안에서 다른 칸의 `join` 을 부르는 것(겹쳐 부르기)은 된다 — 칸마다 Task 와 큰 스택이 따로다.
    pub fn join<R>(&self, t: &BspToken, slot: usize, job: &mut (dyn FnMut() + Send), main: impl FnOnce() -> R) -> R {
        let task = JOIN_TASKS.get(slot);
        if self.workers_active() == 0 || task.is_none() {
            job();
            return main();
        }
        let task = task.unwrap_or(&JOIN_TASKS[0]);
        let p: *mut (dyn FnMut() + Send + '_) = job;
        // SAFETY: 수명 지우기 — 이 함수가 돌아오기 전에 `collect` 로 일꾼이 `job` 을 끝냈음을 확인하므로(아래) 일꾼이 쓰는 동안 `job` 은 살아 있다.
        let p: *mut (dyn FnMut() + Send + 'static) = unsafe { core::mem::transmute(p) };
        if task.with_input(|i| *i = JoinIn { job: Some(JoinTarget::Once(p)), slot }).is_err() || self.post(t, task, Class::RealTime, DueFrame(0)).is_err() {
            job();
            return main();
        }
        let r = main();
        // 마감은 지금(`u64::MAX`): 아직 아무도 안 잡았으면 여기서 직접 하고, 일꾼이 하는 중이면 끝나기를 기다린다.
        match self.collect(t, task, u64::MAX) {
            Collect::Ready(out) => drop(out),
            Collect::NotYet | Collect::NotPosted => {}
        }
        r
    }

    /// 기다리지 않고 맡기기: `job` 을 일꾼 코어 하나에 맡겨 두고 바로 돌아온다 (MIDI 음원 계산 — 메인은 다음 프레임을 계속 돌고, 끝난 것은 [`Pool::poll_job`] 으로 본다).
    /// 일꾼이 하나도 없거나(코어 1~2개·모두 꺼짐) 칸 `slot` 이 쓰이는 중이거나 Task 칸이 가득 차면 맡기지 않고 `false` (그때는 부른 쪽이 직접 해야 한다).
    /// **맡긴 뒤 [`Pool::poll_job`] 이 `true` 를 주거나 [`Pool::cancel_job`] 이 돌아오기 전에는 `job` 을 옮기거나 만지거나 버리면 안 된다.**
    /// 일꾼이 아직 안 잡은 일을 메인이 대신 하지는 않는다(`join` 과 다름) — 안 잡히면 계속 `poll_job` 이 거짓이고, 부른 쪽이 늦음으로 다룬다.
    ///
    /// # Safety
    /// `job` 은 위 규칙대로 끝났음을 확인할 때까지 살아 있고 옮겨지지 않아야 한다 (일꾼이 이 포인터로 부른다).
    pub unsafe fn spawn_job(&self, t: &BspToken, slot: usize, job: *mut (dyn AsyncJob + 'static)) -> bool {
        let Some(task) = JOIN_TASKS.get(slot) else { return false };
        if self.workers_active() == 0 {
            return false;
        }
        if task.with_input(|i| *i = JoinIn { job: Some(JoinTarget::Async(job)), slot }).is_err() {
            return false;
        }
        self.post(t, task, Class::RealTime, DueFrame(0)).is_ok()
    }

    /// 짝 도우미(자리 0, [`Gang::serve`])를 칸 `slot` 의 일꾼에 맡긴다 ([`Pool::spawn_helper`] 의 자리 0).
    pub fn spawn_pair(&self, t: &BspToken, slot: usize, pair: &'static Pair) -> bool {
        self.spawn_helper(t, slot, pair, 0)
    }

    /// 무리 도우미 하나(자리 `seat`, [`Gang::serve_seat`])를 칸 `slot` 의 일꾼에 맡긴다 (기다리지 않음 — [`Pool::spawn_job`] 과 같은 규칙, 끝은 [`Pool::poll_job`]).
    /// 부르기 전에 [`Gang::arm`]. 일꾼이 없거나 칸이 바쁘면 `false` (그때 리더는 그만큼 덜 나눈다).
    pub fn spawn_helper(&self, t: &BspToken, slot: usize, gang: &'static Gang, seat: usize) -> bool {
        let Some(task) = JOIN_TASKS.get(slot) else { return false };
        if self.workers_active() == 0 || seat >= GANG_MAX {
            return false;
        }
        if task.with_input(|i| *i = JoinIn { job: Some(JoinTarget::Helper(gang, seat as u8)), slot }).is_err() {
            return false;
        }
        self.post(t, task, Class::RealTime, DueFrame(0)).is_ok()
    }

    /// 맡겨 둔 일(`spawn_job`)이 끝났나: 끝났으면 `true` 이고 칸이 비어 다시 맡길 수 있다. 맡긴 일이 없어도 `true`. 기다리지도 대신 하지도 않는다.
    pub fn poll_job(&self, t: &BspToken, slot: usize) -> bool {
        let Some(task) = JOIN_TASKS.get(slot) else { return true };
        match self.try_collect(t, task) {
            Collect::Ready(out) => {
                drop(out);
                true
            }
            Collect::NotPosted => true,
            Collect::NotYet => false,
        }
    }

    /// 맡겨 둔 일(`spawn_job`)을 거둔다: 아직 안 잡혔으면 실행 없이 비우고(그 일은 돌지 않음 — 부른 쪽이 `poll_job`/이 함수 앞의 상태로 안다), 하는 중이면 끝날 때까지 **기다린 뒤** 비운다.
    /// 돌아오면 칸은 비어 있고 `job` 을 다시 만져도 된다. 끝내기·롬 바꾸기처럼 기다려도 되는 때만 부른다.
    /// 돌려주는 값: 그 일이 실제로 돌았나(끝났나) — 안 잡혀 비웠으면 `false`.
    pub fn cancel_job(&self, _t: &BspToken, slot: usize) -> bool {
        let Some(task) = JOIN_TASKS.get(slot) else { return true };
        let h = &task.hdr;
        loop {
            match h.state.load(Ordering::Acquire) {
                T_POSTED => {
                    if h.state.compare_exchange(T_POSTED, T_WRITING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.unslot(task.erased());
                        h.state.store(T_IDLE, Ordering::Release);
                        return false;
                    }
                }
                T_RUNNING => core::hint::spin_loop(),
                T_DONE => {
                    if h.state.compare_exchange(T_DONE, T_WRITING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.unslot(task.erased());
                        h.state.store(T_IDLE, Ordering::Release);
                        return true;
                    }
                }
                _ => return true,
            }
        }
    }

    /// Task 를 맡긴다. 결과는 `due` 프레임에 [`Pool::collect`]로 받는다.
    pub fn post<I: Send, O: Send>(&self, _t: &BspToken, task: &'static Task<I, O>, class: Class, due: DueFrame) -> Result<(), PostError> {
        let h = &task.hdr;
        if h.state.compare_exchange(T_IDLE, T_WRITING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return Err(PostError::Busy);
        }
        h.class.store(class as u8, Ordering::Relaxed);
        h.due.store(due.0, Ordering::Relaxed);
        let p = task.erased();
        // 칸은 메인만 쓴다(한쪽만 쓰기).
        let Some(slot) = self.tasks.iter().find(|s| s.load(Ordering::Relaxed).is_null()) else {
            h.state.store(T_IDLE, Ordering::Release);
            return Err(PostError::Full);
        };
        slot.store(p, Ordering::Release);
        h.state.store(T_POSTED, Ordering::Release);
        self.ring();
        Ok(())
    }

    fn unslot(&self, p: *mut TaskHeader) {
        if let Some(slot) = self.tasks.iter().find(|s| s.load(Ordering::Relaxed) == p) {
            slot.store(core::ptr::null_mut(), Ordering::Release);
        }
    }

    /// 마감 프레임이 되면 결과를 준다. 그때까지 일꾼이 안 잡았으면 메인이 직접 하고, 하고 있으면 기다린다.
    /// 그래서 `now >= due`이면 늘 `Ready`(맡긴 경우) — 결과는 누가 했든 같다.
    pub fn collect<'a, I: Send, O: Send>(&self, _t: &BspToken, task: &'a Task<I, O>, now: u64) -> Collect<'a, I, O> {
        let h = &task.hdr;
        let s0 = h.state.load(Ordering::Acquire);
        if s0 == T_IDLE || s0 == T_WRITING {
            return Collect::NotPosted;
        }
        if now < h.due.load(Ordering::Relaxed) {
            return Collect::NotYet;
        }
        let mut waited = false;
        loop {
            match h.state.load(Ordering::Acquire) {
                T_POSTED => {
                    if h.state.compare_exchange(T_POSTED, T_RUNNING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        // SAFETY: RUNNING 을 메인이 잡았다.
                        unsafe { (h.run)(task.erased()) };
                        h.state.store(T_DONE, Ordering::Release);
                        self.main.task_fallback.fetch_add(1, Ordering::Relaxed);
                    }
                }
                T_RUNNING => {
                    if !waited {
                        waited = true;
                        self.main.task_late_waits.fetch_add(1, Ordering::Relaxed);
                    }
                    core::hint::spin_loop();
                }
                T_DONE => {
                    if h.state.compare_exchange(T_DONE, T_READING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.unslot(task.erased());
                        return Collect::Ready(TaskOutput { task });
                    }
                }
                _ => return Collect::NotPosted,
            }
        }
    }

    /// 기다리지 않고 본다: 일꾼이 다 끝냈으면 결과, 아직이면 `NotYet`. 메인이 대신 하지도 기다리지도 않는다
    /// (마감이 없는 뒷일 — 일꾼이 하나도 없으면 영영 `NotYet` 이니 그때는 [`Pool::collect`] 를 쓴다).
    pub fn try_collect<'a, I: Send, O: Send>(&self, _t: &BspToken, task: &'a Task<I, O>) -> Collect<'a, I, O> {
        let h = &task.hdr;
        match h.state.load(Ordering::Acquire) {
            T_IDLE | T_WRITING => Collect::NotPosted,
            T_DONE if h.state.compare_exchange(T_DONE, T_READING, Ordering::AcqRel, Ordering::Relaxed).is_ok() => {
                self.unslot(task.erased());
                Collect::Ready(TaskOutput { task })
            }
            _ => Collect::NotYet,
        }
    }

    /// 맡긴 Task 를 거둔다(리셋·기종 변경·상태 불러오기 전). 아직 안 잡혔으면 실행 없이 비우고,
    /// 하고 있으면 끝날 때까지 기다린 뒤 비운다. 돌아오면 Task 는 다시 비어 있다.
    pub fn cancel<I: Send, O: Send>(&self, _t: &BspToken, task: &Task<I, O>) {
        let h = &task.hdr;
        loop {
            match h.state.load(Ordering::Acquire) {
                T_POSTED => {
                    if h.state.compare_exchange(T_POSTED, T_WRITING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.unslot(task.erased());
                        h.state.store(T_IDLE, Ordering::Release);
                        return;
                    }
                }
                T_RUNNING => core::hint::spin_loop(),
                T_DONE => {
                    if h.state.compare_exchange(T_DONE, T_WRITING, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                        self.unslot(task.erased());
                        h.state.store(T_IDLE, Ordering::Release);
                        return;
                    }
                }
                _ => return,
            }
        }
    }

    /// 구현(호스트·UEFI)이 일꾼을 `n`개 띄웠음을 알린다. 일꾼이 아직 `worker_main`에 들어오지 않았어도
    /// `stop`이 그 일꾼까지 기다리게 하기 위함.
    pub fn set_launched(&self, n: usize) {
        self.launched.store(n, Ordering::Release);
    }

    /// 모든 일꾼이 끝났는지. 띄운 수(`launched`)와 들어온 수(`next_id`) 중 큰 쪽만큼 나가야 한다.
    fn all_exited(&self) -> bool {
        let want = self.launched.load(Ordering::Acquire).max(self.next_id.load(Ordering::Acquire));
        self.exited.load(Ordering::Acquire) >= want
    }

    /// 모든 일꾼에게 끝내라고 하고 `spins`번 안에 모두 끝나면 true.
    ///
    /// (2026-11-24 고침) 전에는 "들어온 수 = 나간 수"만 봐서, 띄웠지만 아직 들어오지 않은 일꾼이 있으면
    /// 끝나지 않았는데도 true 를 줄 수 있었다.
    pub fn stop(&self, _t: &BspToken, spins: u64) -> bool {
        self.stop.store(true, Ordering::Release);
        self.ring();
        for _ in 0..spins {
            if self.all_exited() {
                return true;
            }
            core::hint::spin_loop();
        }
        self.all_exited()
    }

    /// 통계 합산.
    pub fn totals(&self) -> Totals {
        let mut t = Totals { workers_started: self.workers_started(), workers_active: self.workers_active(), ..Totals::default() };
        for s in &self.stats[..self.workers_started().min(MAX_WORKERS)] {
            t.worker_tasks += s.tasks.load(Ordering::Relaxed);
            t.worker_items += s.items.load(Ordering::Relaxed);
            t.worker_busy_ticks += s.busy_ticks.load(Ordering::Relaxed);
            t.worker_idle_waits += s.idle_waits.load(Ordering::Relaxed);
        }
        t.main_items = self.main.items.load(Ordering::Relaxed);
        t.task_fallback = self.main.task_fallback.load(Ordering::Relaxed);
        t.task_late_waits = self.main.task_late_waits.load(Ordering::Relaxed);
        t
    }

    /// 끝내기에서 일꾼이 안 나갔을 때 무엇이 쥐고 있나 (진단): 일꾼마다 (번호, 일 상태 0 한가·1 잡는 중·2 일하는 중, 맡은 Task 수),
    /// 그리고 함께 하기 칸마다 상태 (0 빔·2 맡김·3 하는 중·4 끝남). 들어온 수·나간 수·띄운 수도 함께.
    /// `out` 의 넷째 값 = [`WorkerStats::place`], 다섯째 = 그 일꾼의 APIC ID.
    pub fn stuck_report(&self, out: &mut dyn FnMut(usize, u8, u64, u8, u32)) -> ([u8; JOIN_SLOTS], usize, usize, usize) {
        for (id, s) in self.stats.iter().enumerate().take(self.next_id.load(Ordering::Acquire).min(MAX_WORKERS)) {
            out(
                id,
                s.work.load(Ordering::Acquire),
                s.tasks.load(Ordering::Relaxed),
                s.place.load(Ordering::Relaxed),
                s.apic.load(Ordering::Relaxed),
            );
        }
        let mut j = [0u8; JOIN_SLOTS];
        for (d, t) in j.iter_mut().zip(JOIN_TASKS.iter()) {
            *d = t.hdr.state.load(Ordering::Acquire);
        }
        (j, self.next_id.load(Ordering::Acquire), self.exited.load(Ordering::Acquire), self.launched.load(Ordering::Acquire))
    }

    /// 일꾼 하나의 통계 (시험·진단용).
    pub fn worker_stats(&self, id: usize) -> Option<&WorkerStats> {
        self.stats.get(id)
    }
}


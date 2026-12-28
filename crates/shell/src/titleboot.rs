// made in Kim.T.W. 수정일 : 2026-12-27
//! 부팅 타이틀을 화면에 올리는 쪽 — 그림 계산은 [`shell::title`], 여기는 화면 장치·시계·메모리·타이머.
//!
//! 켜자마자 타이틀을 올리고, 그 뒤의 준비(USB·드라이버·롬 읽기)는 타이틀이 떠 있는 동안 뒤에서 한다 (마스터님 2026-12-27).
//! 준비 글은 화면에 내지 않는다(기록 파일에만) — 문제 줄만 [`problem`] 으로 타이틀 아래에 적는다.
//!
//! 누가 그리나:
//! - 준비하는 동안: 펌웨어 타이머(33 ms). 메인이 펌웨어 안에서 오래 막혀 있어도 타이틀이 움직인다.
//! - 준비가 끝난 뒤([`finish`]): 타이머를 끄고 메인이 직접 — 방이 환해지고 모니터 속으로 들어간다.
//!
//! 타이머 알림은 메인 코어에서 메인 코드를 잠깐 끊고 돈다(같은 코어). 메인이 상태를 만지는 동안은 [`BUSY`] 로 막는다.
//! 화면 장치가 바뀌는 구간(`connect_all`·모드 바꾸기)은 [`hold`] ~ [`screen_changed`] 사이로, 그동안은 그리지 않는다.
#![allow(unsafe_code)] // 메인 코어 전용 상태 칸 · 펌웨어 타이머 알림 함수 · 돌려줄 메모리 되찾기

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use hal::BspToken;
use hal::uefi::gop::{Gop, ModeNow};
use shell::pngdec::Png;
use shell::title::{self, Title};

/// 타이머 간격 (ms)
const TICK_MS: u64 = 33;
/// 이보다 큰 화면에서는 타이틀을 올리지 않는다 (자리가 너무 큼)
const MAX_PIXELS: usize = 4096 * 2400;
/// 문제 줄이 있을 때 다 환해진 뒤 더 머무는 시간 (읽을 틈)
const PROBLEM_MS: u32 = 2500;

struct St {
    gop: Option<Gop>,
    title: Option<Title<'static>>,
    out: Option<&'static mut [u32]>,
    png: Option<Png<'static>>,
    timer: Option<hal::uefi::TimerHandle>,
    w: u32,
    /// 그림 자리(풀린 방 그림)·화면 자리(화면 크기에 딸린 것)의 시작과 길이 — 끝낼 때 돌려준다
    png_mem: (usize, usize),
    scr_mem: (usize, usize),
    name: [u8; 64],
    name_len: usize,
    /// 문제 줄 (없으면 길이 0)
    msg: [u8; 96],
    msg_len: usize,
}

struct Cell(UnsafeCell<St>);
// SAFETY: 메인 코어(BSP)만 만진다. 타이머 알림도 메인 코어에서 돌며, 메인이 안에 있을 때(`BUSY`)는 건드리지 않는다.
unsafe impl Sync for Cell {}
static ST: Cell = Cell(UnsafeCell::new(St {
    gop: None,
    title: None,
    out: None,
    png: None,
    timer: None,
    w: 0,
    png_mem: (0, 0),
    scr_mem: (0, 0),
    name: [0; 64],
    name_len: 0,
    msg: [0; 96],
    msg_len: 0,
}));

/// 타이틀이 화면을 맡고 있다 (켜려는 참부터 끝날 때까지)
static ON: AtomicBool = AtomicBool::new(false);
/// 타이틀이 화면을 맡았었다 — 그 뒤로 부팅 글은 화면에 나오지 않고 기록 파일에만 간다 (기종을 바꿔 다시 켤 때도).
/// 못 켰거나 부팅이 실패하면 풀린다
static QUIET: AtomicBool = AtomicBool::new(false);
/// 메인이 이 모듈 안에서 상태를 만지는 중 (타이머 알림은 그냥 돌아감)
static BUSY: AtomicBool = AtomicBool::new(false);
/// 화면 장치가 바뀌는 중 — 그리지 않는다
static HOLD: AtomicBool = AtomicBool::new(false);
/// 다른 것(멈춤 알림)이 화면을 덮었다 — 다음 단계로 넘어갈 때까지 그리지 않는다
static COVER: AtomicBool = AtomicBool::new(false);
/// 다음에 통째로 다시 그릴 것
static DIRTY: AtomicBool = AtomicBool::new(false);
/// 지나간 준비 단계 수 (방 밝기)
static STAGES: AtomicU32 = AtomicU32::new(0);
/// 타이머가 다음에 그려도 되는 때 (TSC) — 한 번 그리는 데 오래 걸리는 PC 에서 메인이 굶지 않게 그린 시간의 두 배를 쉰다
static NEXT: AtomicU64 = AtomicU64::new(0);
/// 타이머가 마지막으로 불린 때 (ms) · 끊긴 구간(150 ms 넘게 안 불림) 기록: 위 32비트 = 시작 ms, 아래 = 길이 ms
static LAST: AtomicU32 = AtomicU32::new(0);
static GAPS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static GAP_N: AtomicU32 = AtomicU32::new(0);
static T0: AtomicU64 = AtomicU64::new(0);
static HZ: AtomicU64 = AtomicU64::new(0);

fn st() -> &'static mut St {
    // SAFETY: 위 `Cell` 의 약속 (메인 코어 전용, 타이머 알림은 `BUSY` 를 보고 물러남).
    unsafe { &mut *ST.0.get() }
}

/// 켠 뒤 지난 시간 (ms). 시계 보정 전에는 0.
fn ms_now() -> u32 {
    let hz = HZ.load(Ordering::Relaxed);
    if hz == 0 {
        return 0;
    }
    let d = hal::time::tsc().wrapping_sub(T0.load(Ordering::Relaxed));
    (u128::from(d) * 1000 / u128::from(hz)).min(u128::from(u32::MAX)) as u32
}

/// 맨 처음(화면에 무엇이 나오기 전): 타이틀이 화면을 맡는다고 알린다 — 부팅 글이 화면에 나오지 않는다.
pub fn arm() {
    T0.store(hal::time::tsc(), Ordering::Relaxed);
    QUIET.store(true, Ordering::Relaxed);
    ON.store(true, Ordering::Relaxed);
}

/// 부팅 글이 화면에 나오면 안 되는가 (타이틀이 화면을 맡고 있거나 방금 MSX 로 넘어가는 참)
pub fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

/// 시계 보정이 끝난 뒤: 이때부터 타이틀이 움직인다.
pub fn set_tsc_hz(hz: u64) {
    T0.store(hal::time::tsc(), Ordering::Relaxed);
    HZ.store(hz, Ordering::Relaxed);
}

/// 타이틀을 올린다 (방 그림 풀기 → 화면 장치 → 첫 그림 → 타이머). 못 올리면 예전처럼 간다.
pub fn start(t: &BspToken) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    BUSY.store(true, Ordering::Relaxed);
    let s = st();
    let ok = start_in(s, t);
    if !ok {
        shut(s, t);
        QUIET.store(false, Ordering::Relaxed);
    }
    BUSY.store(false, Ordering::Relaxed);
}

fn start_in(s: &mut St, t: &BspToken) -> bool {
    let file = title::ROOM_PNG;
    let Some(mem) = hal::uefi::alloc_pages(t, file.len() + title::RAW_BYTES, false) else {
        return false;
    };
    s.png_mem = (mem.as_mut_ptr() as usize, mem.len());
    let (idat, raw) = mem.split_at_mut(file.len());
    let Some(png) = shell::pngdec::decode(file, idat, raw, title::PIC_W, title::PIC_H) else {
        return false;
    };
    s.png = Some(png);
    // 화면 장치가 아직 안 보이는 펌웨어도 있다 — 그러면 `screen_changed` 때부터 올린다
    if let Some(g) = Gop::locate(t) {
        if !attach(s, t, g, g.now()) {
            return false;
        }
        draw_now(s);
    }
    s.timer = hal::uefi::timer_start_stoppable(t, TICK_MS, on_timer);
    s.timer.is_some() // 타이머를 못 걸면 멈춘 그림 한 장뿐이니 예전 글 방식으로
}

/// 화면 `mn` 에 맞춰 자리를 잡고 타이틀을 준비한다. 앞의 화면 자리는 돌려준다.
fn attach(s: &mut St, t: &BspToken, g: Gop, mn: ModeNow) -> bool {
    s.title = None;
    s.out = None;
    s.gop = None;
    free(t, &mut s.scr_mem);
    let (w, h) = (mn.w, mn.h);
    let n = (w as usize).saturating_mul(h as usize);
    let Some(png) = s.png.as_ref() else {
        return false;
    };
    if n == 0 || n > MAX_PIXELS {
        return false;
    }
    // 한 덩어리: 방 그림(n) · 화면에 올릴 그림(n) · 모니터 화면 둘(n/4 씩) · 빛 표(w+h 바이트)
    let words = 2 * n + 2 * (n / 4);
    let Some(mem) = hal::uefi::alloc_pages(t, words * 4 + (w + h) as usize, false) else {
        return false;
    };
    s.scr_mem = (mem.as_mut_ptr() as usize, mem.len());
    let (a, gxy) = mem.split_at_mut(words * 4);
    // SAFETY: AllocatePages 는 4 KiB 정렬(u32 정렬 충족), 길이 words×4 바이트, 0 으로 채워짐. `a` 는 이 한 번만 u32 로 본다.
    let a = unsafe { core::slice::from_raw_parts_mut(a.as_mut_ptr().cast::<u32>(), words) };
    let (base, rest) = a.split_at_mut(n);
    let (out, rest) = rest.split_at_mut(n);
    let (crt, cur) = rest.split_at_mut(n / 4);
    // 화소 순서는 늘 파랑·초록·빨강: Blt 버퍼는 화면 형식과 상관없이 그렇다 (UEFI 규격)
    let Some(mut tt) = Title::new(png, title::Mem { base, crt, cur, gxy }, w, h, true) else {
        return false;
    };
    if s.name_len != 0 {
        tt.set_name(core::str::from_utf8(&s.name[..s.name_len]).unwrap_or(""));
    }
    if s.msg_len != 0 {
        tt.set_problem(core::str::from_utf8(&s.msg[..s.msg_len]).unwrap_or(""));
    }
    s.title = Some(tt);
    s.out = Some(out);
    s.gop = Some(g);
    s.w = w;
    true
}

/// 받은 메모리 한 덩어리를 펌웨어에 돌려준다. 부르기 전에 그 안을 빌린 것(`title`·`out`·`png`)을 모두 놓아야 한다.
fn free(t: &BspToken, m: &mut (usize, usize)) {
    let (p, n) = core::mem::take(m);
    if p != 0 && n != 0 {
        // SAFETY: `alloc_pages` 가 준 덩어리의 처음과 길이 그대로이고, 부르는 쪽이 그 안을 빌린 것을 먼저 다 놓았다 (`attach`·`shut`).
        hal::uefi::free_pages(t, unsafe { core::slice::from_raw_parts_mut(p as *mut u8, n) });
    }
}

/// 타이틀을 내린다: 타이머를 끄고 자리를 돌려준다. 화면은 건드리지 않는다.
fn shut(s: &mut St, t: &BspToken) {
    ON.store(false, Ordering::Relaxed);
    if let Some(h) = s.timer.take() {
        hal::uefi::timer_stop(t, h);
    }
    s.title = None;
    s.out = None;
    s.gop = None;
    s.png = None;
    free(t, &mut s.scr_mem);
    free(t, &mut s.png_mem);
}

/// 지금 모습을 그려 화면에 올린다 (바뀐 곳만).
fn draw(s: &mut St, look: title::Look) {
    let (Some(tt), Some(out), Some(g)) = (s.title.as_mut(), s.out.as_deref_mut(), s.gop) else {
        return;
    };
    if DIRTY.swap(false, Ordering::Relaxed) {
        tt.invalidate();
    }
    if let Some(r) = tt.draw(out, look) {
        g.blt_to(out, s.w, (r.x, r.y), (r.x, r.y), (r.w, r.h));
    }
}

fn draw_now(s: &mut St) {
    draw(s, title::look_at(ms_now(), STAGES.load(Ordering::Relaxed), None));
}

/// 펌웨어 타이머가 부른다 (메인 코어, 메인 코드를 잠깐 끊고).
extern "efiapi" fn on_timer(_ev: *mut core::ffi::c_void, _ctx: *mut core::ffi::c_void) {
    // 끊긴 구간 재기: 펌웨어가 알림을 오래 못 준 곳 (메인이 높은 우선순위로 막혀 있던 때) — 타이틀이 멈춰 보이는 곳
    let ms = ms_now();
    let last = LAST.swap(ms, Ordering::Relaxed);
    if last != 0 && ms.saturating_sub(last) > 150 {
        let n = GAP_N.fetch_add(1, Ordering::Relaxed) as usize;
        if let Some(g) = GAPS.get(n) {
            g.store(u64::from(last) << 32 | u64::from(ms - last), Ordering::Relaxed);
        }
    }
    if !ON.load(Ordering::Relaxed)
        || BUSY.load(Ordering::Relaxed)
        || HOLD.load(Ordering::Relaxed)
        || COVER.load(Ordering::Relaxed)
    {
        return;
    }
    let at = hal::time::tsc();
    if at < NEXT.load(Ordering::Relaxed) {
        return;
    }
    draw_now(st());
    let end = hal::time::tsc();
    NEXT.store(end.saturating_add(end.wrapping_sub(at).saturating_mul(2)), Ordering::Relaxed);
}

/// 준비 단계 하나가 지나갔다 (방이 조금 밝아진다). 어느 코어에서 불러도 된다.
#[inline]
pub fn stage() {
    if ON.load(Ordering::Relaxed) {
        STAGES.fetch_add(1, Ordering::Relaxed);
        if COVER.swap(false, Ordering::Relaxed) {
            DIRTY.store(true, Ordering::Relaxed);
        }
    }
}

/// 다른 것이 화면을 덮었다 (시험판의 멈춤 알림) — 다음 단계로 넘어가면 타이틀을 통째로 다시 그린다.
#[allow(dead_code)]
pub fn cover() {
    if ON.load(Ordering::Relaxed) {
        COVER.store(true, Ordering::Relaxed);
    }
}

/// 기종 이름이 정해졌다 — 무지개 글자 아래에 적는다.
pub fn set_name(name: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    BUSY.store(true, Ordering::Relaxed);
    let s = st();
    let n = (0..=name.len().min(s.name.len())).rev().find(|&i| name.is_char_boundary(i)).unwrap_or(0);
    s.name[..n].copy_from_slice(&name.as_bytes()[..n]);
    s.name_len = n;
    if let Some(tt) = s.title.as_mut() {
        tt.set_name(&name[..n]);
    }
    BUSY.store(false, Ordering::Relaxed);
}

/// 문제 줄 (롬 없음 같은 것)을 타이틀 아래에 적는다. 다 환해진 뒤 읽을 틈만큼 더 머문다.
pub fn problem(text: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    BUSY.store(true, Ordering::Relaxed);
    let s = st();
    let n = (0..=text.len().min(s.msg.len())).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
    s.msg[..n].copy_from_slice(&text.as_bytes()[..n]);
    s.msg_len = n;
    if let Some(tt) = s.title.as_mut() {
        tt.set_problem(&text[..n]);
    }
    BUSY.store(false, Ordering::Relaxed);
}

/// 화면 장치가 바뀌려 한다 (`connect_all`·모드 바꾸기 앞) — [`screen_changed`] 까지 그리지 않는다.
pub fn hold() {
    HOLD.store(true, Ordering::Relaxed);
}

/// 화면 장치·모드가 정해졌다: 그 화면에 맞춰 다시 준비하고 통째로 그린다.
pub fn screen_changed(t: &BspToken, g: Gop, mn: ModeNow) {
    if !ON.load(Ordering::Relaxed) {
        HOLD.store(false, Ordering::Relaxed);
        return;
    }
    BUSY.store(true, Ordering::Relaxed);
    let s = st();
    if attach(s, t, g, mn) {
        HOLD.store(false, Ordering::Relaxed);
        draw_now(s);
    } else {
        // 이 화면에는 못 올린다 — 예전처럼 부팅 글이 나오게
        shut(s, t);
        HOLD.store(false, Ordering::Relaxed);
        QUIET.store(false, Ordering::Relaxed);
    }
    BUSY.store(false, Ordering::Relaxed);
}

/// 준비가 끝났다: 방이 환해지고(적어도 1.5초는 보인 뒤) 모니터 속으로 들어간다. 돌아오면 화면은 검고 자리는 돌려준 뒤다.
/// 돌려줌 = (준비가 끝난 때, MSX 로 넘어간 때) — 켠 뒤 ms. 타이틀이 떠 있지 않았으면 `None`.
pub fn finish(t: &BspToken) -> Option<(u32, u32)> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    let mut times = None;
    BUSY.store(true, Ordering::Relaxed);
    let s = st();
    if let Some(h) = s.timer.take() {
        hal::uefi::timer_stop(t, h);
    }
    HOLD.store(false, Ordering::Relaxed);
    COVER.store(false, Ordering::Relaxed);
    let hz = HZ.load(Ordering::Relaxed);
    if s.title.is_some() && hz != 0 {
        let stages = STAGES.load(Ordering::Relaxed);
        let ready = ms_now();
        let (lit, extra) = (title::lit_ms(ready), if s.msg_len != 0 { PROBLEM_MS } else { 0 });
        let end = title::end_ms(ready).saturating_add(extra);
        let frame = hz / 60;
        loop {
            let (at, ms) = (hal::time::tsc(), ms_now().min(end));
            // 문제 줄이 있으면 다 환해진 모습에서 `extra` 만큼 멈춰 있다가 이어 간다
            let eff = if ms <= lit { ms } else { ms.saturating_sub(extra).max(lit) };
            draw(s, title::look_at(eff, stages, Some(ready)));
            if ms >= end {
                times = Some((ready, ms_now()));
                break;
            }
            while hal::time::tsc().wrapping_sub(at) < frame {
                core::hint::spin_loop();
            }
        }
    }
    shut(s, t);
    BUSY.store(false, Ordering::Relaxed);
    times
}

/// 타이머가 끊긴 구간들 (시작 ms, 길이 ms) — 처음 8개까지. 돌려줌 = 끊긴 횟수.
pub fn gaps(out: &mut [(u32, u32); 8]) -> u32 {
    let n = GAP_N.load(Ordering::Relaxed);
    for (o, g) in out.iter_mut().zip(&GAPS) {
        let v = g.load(Ordering::Relaxed);
        *o = ((v >> 32) as u32, v as u32);
    }
    n
}

/// 부팅이 실패해 끝난다: 타이틀을 내리고 부팅 글이 다시 화면에 나오게 한다.
pub fn stop(t: &BspToken) {
    if ON.load(Ordering::Relaxed) {
        BUSY.store(true, Ordering::Relaxed);
        shut(st(), t);
        BUSY.store(false, Ordering::Relaxed);
    }
    HOLD.store(false, Ordering::Relaxed);
    QUIET.store(false, Ordering::Relaxed);
}

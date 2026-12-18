// made in Kim.T.W. 수정일 : 2026-12-19
//! Intel High Definition Audio 출력 (베어메탈, 폴링) — 9.0.23 `kernel/hda.c` 의 하드웨어 부분 (S1c).
//!
//! - 찾기: PCI(포트 CF8h/CFCh) 전부에서 분류 04:03(HD Audio)·04:01. 1차 = 아날로그 출력이 있는 장치, 2차 = 아무 출력(HDMI 등). 장치마다 4번까지 다시 시도.
//! - 열기: 컨트롤러 리셋 → 코덱 확인(인텔에서 코덱이 안 보이면 전원·링크 켜기 한 번) → CORB/RIRB(응답 없으면 직접 명령)
//!   → 코덱마다 핀 → DAC 경로 찾고 켜기(EAPD·HDMI 인포프레임 포함) → 출력 스트림(48 kHz 16비트 2채널, 링 8192 프레임, BDL 4)
//!   → 위치가 움직이는지 확인(안 움직여도 RUN·FIFORDY 면 "추정 위치").
//! - 링에 쓰는 일(지연·속도 맞춤·직류 제거·부드러운 자르기)은 순수 계산이라 껍데기(`shell::audio`)가 하고, 여기서는 위치·링·캐시 비우기만.
//! - DMA 영역 = 부르는 쪽이 준 4 GiB 아래 64 KiB (CORB 0x0000, RIRB 0x0400, 위치 버퍼 0x1800, BDL 0x1000, 링 0x2000~).
//! - VT-d 로 주소가 다르게 보이는 PC: `uefi::vtd::hda_map` 이 허락받은 장치 주소 차이를 [`Hda::init_ex`] 가 받아 CORB·RIRB·BDL·위치 버퍼 주소에 더해 쓴다
//!   (9.0.23 `hda_set_dma_dev`·`DEV_LO/HI`).
//! - DMA 영역은 [`alloc_dma`] 가 4 GiB 아래 2 MiB 정렬로 잡고 UC(캐시 안 됨)로 지정한다(9.0.23 `main.c` 사운드 DMA·`set_mem_type(…, 0x18)`),
//!   컨트롤러 BAR 도 UC (`paging_set_uc`).
//! - 출력 선택(9.0.23 `hda_init` 의 `out_pref`·`hda_select`): 0 자동 · 1 스피커·라인(아날로그) · 2 HDMI(디지털) · 3 이어폰(=아날로그).
//! - 멈출 때 소리 되풀이 방지: [`hda_stop`] 은 정적 값만 쓰는 공개 함수(펌웨어·소유권 필요 없음) — 패닉 처리기·끝내기 경로에서 부른다.
//!   멈춤 감시: 메인 고리가 프레임마다 [`hda_heartbeat`] 를 부르고, 펌웨어 타이머(약 100 ms)가 [`hda_watch`] 로 하트비트가 ≈167 ms 넘게 안 오면
//!   링을 0 으로 채워(스트림은 그대로 둠) 되풀이 소리를 막는다. 정상 끝내기는 [`Hda::shutdown`](스트림 정지 확인 → SRST → CORB/RIRB 정지 → DPLBASE=0 → 코덱 뮤트 → PCI 복원 → CRST=0).
//! - 초기화 규격화(문서 §8-2): 리셋 전 스트림·CORB/RIRB RUN 정지 확인, STATESTS 지우기, CORB/RIRB 포인터 리셋 순서(쓰기→읽어 확인→지우기→확인),
//!   RIRB 응답의 코덱 주소·비요청 검사와 시간초과 뒤 읽기 포인터 재동기, 죽은 코덱(연속 3번 무응답) 건너뛰기, 직접 명령 ICB 고착 시 오류로 끝냄,
//!   D0 전환 뒤 PS-Error 확인과 85 ms 대기, 연결 목록 range 풀기, 입력 앰프 켜기, SSID(F20h)·GPIO 읽기와 퀴크 표 조회.
//! - 코덱 0개 진단(문서 §8-6, 한 PC 에서 한 번): STATESTS 1 초 폴링 → WAKEEN → 링크 전원(PM D0·멀티링크 SPA·SCF 24 MHz) → CRST 한 번 더(100 ms·500 ms 뒤). 단계는 [`diag_dump`] 줄로 남는다.
//! - 아직 없는 것(9.0.23 에 있음): 진단 화면 글, HDMI 선택 때 그래픽 쪽 오디오 켜기(`intelhdmi_wake`·`ivbhdmi_audio` — GPU 드라이버는 R 에 없음).

use crate::BspToken;
use crate::dmar::DmaMaps;
use crate::hda_amp;
use drvabi::sound::{BlockResult, CodecInfo, SoundHook};

/// 소리 블록 연결 (코덱 준비를 블록에게 먼저 묻기 — `hda_block.rs`)
#[path = "hda_block.rs"]
mod block_hook;
pub use block_hook::set_sound_hook;
use crate::hda_core::{self, ConnBuilder, DeadCodecs, QStep, QUIRKS, Watchdog, power_state, rirb_accept};
use crate::uefi::stall;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// [`hda_stop`] 이 쓰는 값: 컨트롤러 레지스터 주소(0 = 아직 안 열림)·스트림 레지스터 시작 위치·링 주소.
static STOP_BAR: AtomicUsize = AtomicUsize::new(0);
static STOP_SD: AtomicU32 = AtomicU32::new(0);
static STOP_RING: AtomicUsize = AtomicUsize::new(0);
/// 멈춤 감시 (하트비트 — 판정은 `hda_core::Watchdog`, 호스트에서 시험됨)
static WATCH: Watchdog = Watchdog::new();

/// 링 전체를 0 으로 (캐시도 내보냄). 열리지 않았으면 아무것도 안 한다.
fn zero_ring_now() -> bool {
    let ring = STOP_RING.load(Ordering::Acquire);
    if STOP_BAR.load(Ordering::Acquire) == 0 || ring == 0 {
        return false;
    }
    for i in 0..RING_FRAMES {
        // SAFETY: 우리 DMA 영역의 링 자리(`alloc_dma`/`init_ex` 가 크기를 확인, 프로그램 끝까지 돌려주지 않음). 0 으로 덮기만.
        unsafe { core::ptr::write_volatile((ring as *mut u32).add(i), 0) };
    }
    cflush(ring, RING_FRAMES * 4);
    true
}

/// 소리를 즉시 멈춘다: 링을 0 으로 채우고 스트림 RUN 을 끈다 (9.0.23 `hda_silence`).
///
/// 펌웨어를 부르지 않고 소유권도 필요 없어, **패닉 처리기·멈춤 감시기(펌웨어 타이머 콜백)·어느 코어에서나** 부를 수 있다.
/// 안 열렸으면 아무것도 안 한다. 여러 번 불러도 된다. (프로그램이 멈춘 채 HDA 가 링 170 ms 를 되풀이하는 소리를 막는다.)
pub fn hda_stop() {
    WATCH.disarm();
    if !zero_ring_now() {
        return;
    }
    let bar = STOP_BAR.load(Ordering::Acquire);
    let sd = STOP_SD.load(Ordering::Acquire) as usize;
    // SAFETY: 컨트롤러 BAR 안 스트림 제어 레지스터(MMIO). RUN 비트(1)만 끈다 (바이트 0 만 써서 상태 비트를 건드리지 않음).
    unsafe {
        let p = (bar + sd) as *mut u8;
        core::ptr::write_volatile(p, core::ptr::read_volatile(p) & !2);
    }
}

/// 메인 고리가 프레임마다 부른다 (값싼 원자 쓰기 몇 개). 첫 호출부터 [`hda_watch`] 가 감시를 시작한다.
pub fn hda_heartbeat() {
    WATCH.beat(crate::time::tsc());
}

/// 멈춤 감시 한 번 — 펌웨어 타이머 콜백(어느 코어든)이 100 ms 안팎마다 부른다. 하트비트가 `tsc_hz/6`(≈167 ms) 넘게 없으면
/// 링을 0 으로 채워 되풀이 소리를 막는다(스트림 RUN 은 그대로 — 메인이 돌아오면 바로 이어서 쓴다). 이번 호출이 막았으면 true.
pub fn hda_watch(tsc_hz: u64) -> bool {
    WATCH.check(crate::time::tsc(), tsc_hz) && zero_ring_now()
}

// ---- 진단 줄 모음 (부팅 기록용, 시험판 전용 — feature `diag`) — 초기화 중 BSP 하나만 쓰고, 끝난 뒤 [`diag_dump`] 로 읽는다.
// 제품판에서는 `dlog`·`dclear` 가 빈 함수이고, 진단 줄만을 위한 레지스터 읽기는 `#[cfg(feature = "diag")]` 블록 안에 있다.
// SAFETY: 쓰는 쪽은 초기화·다시 열기를 하는 메인 코어 하나뿐이고, 읽는 쪽([`diag_dump`])도 그 뒤 같은 코어에서 부른다.

struct DLine;
impl DLine {
    #[inline(always)]
    const fn new() -> Self {
        DLine
    }
    #[inline(always)]
    fn add(&mut self, _: &str) -> &mut Self {
        self
    }
    #[inline(always)]
    fn hex(&mut self, _: u64, _: u32) -> &mut Self {
        self
    }
    #[inline(always)]
    fn dec(&mut self, _: u32) -> &mut Self {
        self
    }
}

#[inline(always)]
fn dlog(_: &DLine) {}
#[inline(always)]
fn dclear() {}

/// 코덱 0개 심층 진단을 이미 한 컨트롤러 (한 PC 에서 같은 컨트롤러에 두 번 하지 않음 — 시작이 수 초 멈추므로). 키 = 0x1_0000 | bdf
static DEEP_DONE: [AtomicU32; 4] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

/// 이미 심층 진단을 한 컨트롤러인가 (표시는 안 남김)
fn deep_seen(bdf: u32) -> bool {
    DEEP_DONE.iter().any(|s| s.load(Ordering::Relaxed) == (0x1_0000 | bdf))
}

/// 처음이면 true (표시를 남긴다)
fn deep_first(bdf: u32) -> bool {
    let key = 0x1_0000 | bdf;
    for s in &DEEP_DONE {
        let v = s.load(Ordering::Relaxed);
        if v == key {
            return false;
        }
        if v == 0 && s.compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            return true;
        }
    }
    false
}

/// 소리 DMA 영역을 잡는다: 4 GiB 아래 4 MiB 를 잡아 2 MiB 로 정렬하고, 그 2 MiB 를 UC(캐시 안 됨)로 지정한다
/// (9.0.23 `main.c`: `AllocatePages(MaxAddress, 1024쪽)` → 2 MiB 올림 → `set_mem_type(dma, 2 MiB, 0x18)`).
/// 4 MiB 를 못 잡으면 [`DMA_BYTES`] 만 잡고 UC 는 생략(예전 방식, `clflush` 로 버팀). 돌려주는 조각의 길이는 [`DMA_BYTES`].
/// UC 지정은 QEMU 에서 효과를 볼 수 없다(캐시 속성 무의미) — 실기 전용.
pub fn alloc_dma(t: &BspToken) -> Option<&'static mut [u8]> {
    const TWO_MIB: usize = 0x20_0000;
    if let Some(s) = crate::uefi::alloc_pages(t, 2 * TWO_MIB, true) {
        let base = s.as_mut_ptr() as usize;
        let al = base.next_multiple_of(TWO_MIB);
        let off = al - base;
        crate::uefi::set_mem_type(t, al as u64, TWO_MIB as u64, 0x18);
        return Some(&mut s[off..off + DMA_BYTES]);
    }
    crate::uefi::alloc_pages(t, DMA_BYTES, true)
}

/// 링 크기 (프레임 = 스테레오 16비트 한 쌍)
pub const RING_FRAMES: usize = 8192;
const BDL_ENTRIES: usize = 4;
const CORB: usize = 0x0000;
const RIRB: usize = 0x0400;
const BDL: usize = 0x1000;
const POSBUF: usize = 0x1800;
const RING: usize = 0x2000;
/// DMA 영역 최소 크기
pub const DMA_BYTES: usize = 0x2000 + RING_FRAMES * 4;

#[inline]
fn outl(p: u16, v: u32) {
    // SAFETY: x86 포트 출력 — PCI 설정 공간 포트(CF8h·CFCh)만.
    unsafe { core::arch::asm!("out dx, eax", in("dx") p, in("eax") v, options(nomem, nostack, preserves_flags)) };
}
#[inline]
fn inl(p: u16) -> u32 {
    let v: u32;
    // SAFETY: x86 포트 입력 — CFCh.
    unsafe { core::arch::asm!("in eax, dx", out("eax") v, in("dx") p, options(nomem, nostack, preserves_flags)) };
    v
}
fn pci_read(b: u32, d: u32, f: u32, off: u32) -> u32 {
    outl(0xCF8, 0x8000_0000 | (b << 16) | (d << 11) | (f << 8) | (off & 0xFC));
    inl(0xCFC)
}
fn pci_write(b: u32, d: u32, f: u32, off: u32, v: u32) {
    outl(0xCF8, 0x8000_0000 | (b << 16) | (d << 11) | (f << 8) | (off & 0xFC));
    outl(0xCFC, v);
}

fn delay_ms(t: &BspToken, ms: u32) {
    if ms > 0 {
        stall(t, ms as usize * 1000);
    }
}

/// `f` 가 참이 될 때까지 `step_us` 마다 확인, 최대 `max_us`. 참이 되면 true. (한 프레임 ≈21 µs 간격이면 충분 — 문서 §8-4)
fn wait_until(t: &BspToken, max_us: u32, step_us: u32, mut f: impl FnMut() -> bool) -> bool {
    let mut waited = 0;
    loop {
        if f() {
            return true;
        }
        if waited >= max_us {
            return false;
        }
        stall(t, step_us as usize);
        waited += step_us;
    }
}

/// 쓴 메모리를 RAM 으로 내보냄 (9.0.23 `cflush`: clflush + mfence)
fn cflush(addr: usize, bytes: usize) {
    let mut a = addr & !63;
    let e = addr + bytes;
    while a < e {
        // SAFETY: 우리 DMA 영역 안의 주소에 캐시 비우기만.
        unsafe { core::arch::asm!("clflush [{0}]", in(reg) a, options(nostack, preserves_flags)) };
        a += 64;
    }
    // SAFETY: 메모리 울타리.
    unsafe { core::arch::asm!("mfence", options(nostack, preserves_flags)) };
}

const MAX_NID: usize = 128;
const MAX_CONN: usize = 16;

#[derive(Clone, Copy, Default)]
struct Widget {
    caps: u32,
    pincaps: u32,
    config: u32,
    outamp: u32,
    inamp: u32,
    ty: u8,
    nconn: u8,
    conn: [u8; MAX_CONN],
}

/// 쓰는 출력 경로 (헤드폰 감지·HDMI 핀 되살리기용)
#[derive(Clone, Copy, Default)]
struct UsedPath {
    pin: u8,
    /// 0 라인 1 스피커 2 헤드폰 (4·5 = HDMI·DP)
    dev: u8,
    /// 꽂힘 감지: 0 없음 1 됨 2 트리거 필요
    pd: u8,
    ctl: u8,
    muted: u8,
    cad: u8,
    /// 경로 끝의 DAC (출력 선택을 바꿀 때 스트림 끊기용 — 9.0.23 `u->nid[u->len-1]`)
    dac: u8,
}

/// 진단 글 (고정 크기)
#[derive(Clone)]
pub struct Info {
    buf: [u8; 192],
    n: usize,
}
impl Default for Info {
    fn default() -> Self {
        Self::new()
    }
}
impl Info {
    const fn new() -> Self {
        Self { buf: [0; 192], n: 0 }
    }
    fn add(&mut self, s: &str) {
        for &b in s.as_bytes() {
            if self.n < self.buf.len() {
                self.buf[self.n] = b;
                self.n += 1;
            }
        }
    }
    fn hex(&mut self, v: u32, digits: u32) {
        for i in (0..digits).rev() {
            let d = ((v >> (4 * i)) & 15) as usize;
            self.add(core::str::from_utf8(&[b"0123456789ABCDEF"[d]]).unwrap_or("?"));
        }
    }
    /// 다른 소리 백엔드(USB 오디오·virtio-snd)가 같은 자리에 한 줄 설명을 담을 때
    pub fn from_text(s: &str) -> Self {
        let mut i = Self::new();
        i.add(s);
        i
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.n]).unwrap_or("?")
    }
}

/// 열린 HD Audio 출력.
pub struct Hda {
    bar: usize,
    dma: usize,
    /// 공용 DMA 영역(`init_ex` 가 받은 것). 컨트롤러 전용 영역(`AllocateBuffer`)을 쓰면 `dma` 가 그쪽을 가리킨다.
    dma_shared: usize,
    /// 지금 쓰는 DMA 영역이 캐시되는(UC 가 아닌) 메모리 — 장치가 쓴 칸을 읽기 전에 캐시를 비운다
    wb: bool,
    pci: (u32, u32, u32),
    corb_n: usize,
    rirb_n: usize,
    rirb_rp: usize,
    use_imm: bool,
    corb_seen_ok: bool,
    ctrl_intel: bool,
    cmd_failed: bool,
    /// 코덱별 연속 무응답 (3번이면 그 코덱은 건너뜀)
    dead: DeadCodecs,
    /// 시간초과 뒤 RIRB 읽기 포인터를 맞춘 횟수·건너뛴(비요청·다른 코덱) 응답 수·RIRB 넘침(RIRBOIS)·CORB 메모리 오류(CMEI) 본 적
    resyncs: u16,
    skipped: u16,
    rirb_ovr: bool,
    cmei: bool,
    /// 열기 전 PCI 0x44(TCSEL)·0x78(DEVC) 원래 값 (인텔만) — 끝낼 때 되돌린다
    orig_pci: Option<(u32, u32)>,
    /// 지금 쓰는 코덱 퀴크 (주소, 표 항목) — 끝낼 때 `on_close` 실행
    quirk: Option<(u8, u8, &'static hda_core::Quirk)>,
    /// 블록 갈고리 (`set_sound_hook` 으로 건 것을 열 때 가져옴) · 이번에 블록이 준비를 끝낸 코덱 (끝낼 때 블록 `close`)
    block: Option<&'static dyn SoundHook>,
    blk: Option<CodecInfo>,
    sd: u32,
    sd_index: usize,
    use_posbuf: bool,
    /// 장치가 위치를 안 알려 줘 "만든 만큼 재생됐다"고 추정
    pub pos_estimated: bool,
    upath: [UsedPath; 4],
    nused: usize,
    used_cad: i32,
    analog_only: u8,
    hp_tick: u32,
    hp_dead: bool,
    /// 출력 선택 (0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰) — 9.0.23 `out_pref`
    pref: u8,
    /// 열린 컨트롤러의 코덱 마스크 (STATESTS) — 출력 선택을 바꿀 때 다시 훑으려고
    codecs: u16,
    /// 훑어본 코덱에 있던 출력 핀 (비트 0 아날로그 스피커·라인·이어폰, 비트 1 HDMI·DP) — 셸 출력 장치 목록이 없는 것을 감추려고
    outs: u8,
    /// PCI 에서 찾은 HD Audio 컨트롤러 수 (둘 이상이면 열지 않은 쪽에 다른 출력이 있을 수 있음 — 그래픽 쪽 HDMI 등)
    ctrls: u8,
    /// 장치 주소 − 물리 주소 (VT-d 로 다르게 보이는 PC, 0 = 같음) — 지금 열린 컨트롤러 것
    dma_off: i64,
    /// 컨트롤러별 허락 결과 (`uefi::vtd::hda_map`)
    maps: DmaMaps,
    /// 진단 글 (어느 장치·코덱·핀·명령 방식)
    pub info: Info,
}

/// 찾기·열기 결과 (실패 이유 — 9.0.23 상태 글과 같은 말)
pub type Status = &'static str;

impl Hda {
    #[inline]
    fn r8(&self, o: u32) -> u8 {
        // SAFETY: 컨트롤러 BAR 안 레지스터 (MMIO, volatile).
        unsafe { core::ptr::read_volatile((self.bar + o as usize) as *const u8) }
    }
    #[inline]
    fn r16(&self, o: u32) -> u16 {
        // SAFETY: 위와 같음.
        unsafe { core::ptr::read_volatile((self.bar + o as usize) as *const u16) }
    }
    #[inline]
    fn r32(&self, o: u32) -> u32 {
        // SAFETY: 위와 같음.
        unsafe { core::ptr::read_volatile((self.bar + o as usize) as *const u32) }
    }
    #[inline]
    fn w8(&self, o: u32, v: u8) {
        // SAFETY: 위와 같음.
        unsafe { core::ptr::write_volatile((self.bar + o as usize) as *mut u8, v) }
    }
    #[inline]
    fn w16(&self, o: u32, v: u16) {
        // SAFETY: 위와 같음.
        unsafe { core::ptr::write_volatile((self.bar + o as usize) as *mut u16, v) }
    }
    #[inline]
    fn w32(&self, o: u32, v: u32) {
        // SAFETY: 위와 같음.
        unsafe { core::ptr::write_volatile((self.bar + o as usize) as *mut u32, v) }
    }
    /// DMA 영역 안 `off` 의 **장치가 보는 주소** (9.0.23 `DEV_LO/HI`: 물리 주소 + VT-d 주소 차이)
    fn dev_addr(&self, off: usize) -> u64 {
        ((self.dma + off) as u64).wrapping_add(self.dma_off as u64)
    }
    fn dma32(&self, off: usize) -> *mut u32 {
        (self.dma + off) as *mut u32
    }
    /// 장치가 쓴 DMA 칸 읽기 (캐시되는 영역이면 먼저 캐시 줄을 비워 장치가 쓴 값을 본다)
    fn dma_rd32(&self, off: usize) -> u32 {
        if self.wb {
            cflush(self.dma + off, 4);
        }
        // SAFETY: 우리 DMA 영역 안(호출하는 쪽이 범위 보장), 장치가 쓰므로 volatile.
        unsafe { core::ptr::read_volatile(self.dma32(off)) }
    }
    fn dma_fill(&self, off: usize, bytes: usize) {
        // SAFETY: 우리 DMA 영역 안 (off + bytes ≤ DMA_BYTES).
        unsafe { core::ptr::write_bytes((self.dma + off) as *mut u8, 0, bytes) }
    }
    fn bdf(&self) -> u32 {
        (self.pci.0 << 8) | (self.pci.1 << 3) | self.pci.2
    }

    // ------------------------------------------------------------ 코덱 명령
    /// 직접 명령(ICOI/ICII/ICIS). 사양 3.4.3: ICB 가 서 있으면 ICOI 를 쓰면 안 된다("정의되지 않은 동작") —
    /// 안 꺼지면 ICB 에 0 을 써서 끄고(CORB 가 안 돌 때만) 그래도 안 꺼지면 **쓰지 않고 오류로 끝낸다**.
    fn cmd_immediate(&self, t: &BspToken, verb: u32) -> Option<u32> {
        if !wait_until(t, 100_000, 25, || self.r16(0x68) & 1 == 0) {
            if self.r8(0x4C) & 2 == 0 {
                self.w16(0x68, 0); // ICB 끄기 (IRV 는 RW1C 라 0 쓰기는 영향 없음)
            }
            if !wait_until(t, 10_000, 25, || self.r16(0x68) & 1 == 0) {
                return None;
            }
        }
        self.w16(0x68, 2); // IRV 지우기 (1 쓰기)
        self.w32(0x60, verb);
        self.w16(0x68, 1); // ICB
        if wait_until(t, 100_000, 25, || self.r16(0x68) & 3 == 2) {
            return Some(self.r32(0x64));
        }
        if self.r8(0x4C) & 2 == 0 {
            self.w16(0x68, 0); // 응답이 안 옴: 걸린 ICB 를 끄고 간다
        }
        None
    }

    fn cmd_corb(&mut self, t: &BspToken, verb: u32) -> Option<u32> {
        let cad = verb >> 28;
        // 앞서 늦게 도착한 응답이 이 명령의 답으로 읽히지 않게 먼저 비운다
        let hw = usize::from(self.r16(0x58) & 0xFF) % self.rirb_n;
        if hw != self.rirb_rp {
            self.rirb_rp = hw;
            self.w8(0x5D, 0x05);
        }
        let wp = (usize::from(self.r16(0x48) & 0xFF) + 1) % self.corb_n;
        // SAFETY: CORB 칸 (DMA 영역 안).
        unsafe { core::ptr::write_volatile(self.dma32(CORB + wp * 4), verb) };
        if self.wb {
            cflush(self.dma + CORB + wp * 4, 4);
        }
        self.w16(0x48, wp as u16);
        let mut waited = 0u32;
        loop {
            let hw = usize::from(self.r16(0x58) & 0xFF) % self.rirb_n;
            while hw != self.rirb_rp {
                self.rirb_rp = (self.rirb_rp + 1) % self.rirb_n;
                let slot = RIRB + self.rirb_rp * 8;
                let (r, ex) = (self.dma_rd32(slot), self.dma_rd32(slot + 4));
                let st = self.r8(0x5D);
                if st & 4 != 0 {
                    self.rirb_ovr = true;
                }
                self.w8(0x5D, 0x05); // RIRBSTS 지우기
                if rirb_accept(ex, cad) {
                    self.corb_seen_ok = true;
                    return Some(r);
                }
                self.skipped = self.skipped.saturating_add(1); // 비요청·다른 코덱 응답은 건너뜀
            }
            if waited >= 200_000 {
                break;
            }
            stall(t, 25);
            waited += 25;
        }
        // 시간초과: 늦게 온 응답이 다음 명령의 답으로 읽히지 않게 읽기 포인터를 장치 쓰기 포인터에 맞춘다
        self.rirb_rp = usize::from(self.r16(0x58) & 0xFF) % self.rirb_n;
        self.resyncs = self.resyncs.saturating_add(1);
        if self.r8(0x4D) & 1 != 0 {
            self.cmei = true; // CORB 메모리 오류 (사양 3.3.23 — CRST 가 필요)
            self.w8(0x4D, 1);
        }
        None
    }

    fn cmd(&mut self, t: &BspToken, cad: u32, nid: u32, verb_payload: u32) -> u32 {
        if self.dead.is_dead(cad) {
            self.cmd_failed = true; // 응답 없는 코덱: 시간을 쓰지 않고 바로 실패
            return 0;
        }
        let r = self.cmd_send(t, cad, nid, verb_payload);
        if self.cmd_failed {
            if self.dead.on_fail(cad) {
                let mut l = DLine::new();
                l.add("codec ").dec(cad).add(" no response x").dec(u32::from(DeadCodecs::LIMIT)).add(" -> skipped");
                dlog(&l);
            }
        } else {
            self.dead.on_ok(cad);
        }
        r
    }

    fn cmd_send(&mut self, t: &BspToken, cad: u32, nid: u32, verb_payload: u32) -> u32 {
        let v = hda_core::verb(cad, nid, verb_payload);
        let mut bad = true;
        let mut r = 0;
        if self.use_imm {
            for _ in 0..3 {
                if let Some(x) = self.cmd_immediate(t, v) {
                    r = x;
                    bad = false;
                    break;
                }
            }
        } else if let Some(x) = self.cmd_corb(t, v) {
            r = x;
            bad = false;
        } else {
            if self.corb_seen_ok {
                self.cmd_failed = true; // 그 코덱(없는 주소 등)만 응답 없음
                return 0;
            }
            self.use_imm = true;
            if self.ctrl_intel {
                // 인텔은 직접 명령으로 바꿀 때 CORB/RIRB 엔진을 끔
                self.w8(0x4C, 0);
                self.w8(0x5C, 0);
                wait_until(t, 10_000, 25, || (self.r8(0x4C) | self.r8(0x5C)) & 2 == 0);
                self.w16(0x68, 2);
            }
            for _ in 0..3 {
                if let Some(x) = self.cmd_immediate(t, v) {
                    r = x;
                    bad = false;
                    break;
                }
            }
        }
        self.cmd_failed = bad;
        r
    }
    fn param(&mut self, t: &BspToken, cad: u32, nid: u32, p: u32) -> u32 {
        self.cmd(t, cad, nid, 0xF_0000 | p)
    }

    /// 노드 `nid` 를 D0 로. 이미 D0(PS-Set=0, 에러 없음)이면 그대로 두고 false. 바꿨으면 PS-Act 가 0 이 되길(또는 PS-Error 가 서길) 최대 ≈15 ms 기다리고 true.
    /// 사양 7.3.3.10: PS-Act==PS-Set 비교는 전환 성공 판정에 안전하지 않고 실패는 PS-Error(bit8)로 본다 — 에러면 한 번 더 쓴다.
    /// 호출하는 쪽은 true 일 때 Out Enable(707h) 전에 85 ms 를 기다려야 한다 (사양 7.3.3.13).
    fn set_d0(&mut self, t: &BspToken, cad: u32, nid: u32) -> bool {
        let r = self.cmd(t, cad, nid, 0xF_0500);
        let ps = power_state(r);
        if !self.cmd_failed && ps.set == 0 && !ps.error {
            return false;
        }
        for attempt in 0..2 {
            self.cmd(t, cad, nid, 0x7_0500);
            let mut err = false;
            for _ in 0..150 {
                stall(t, 100);
                let ps = power_state(self.cmd(t, cad, nid, 0xF_0500));
                if self.cmd_failed {
                    break;
                }
                if ps.error {
                    err = true;
                    break;
                }
                if ps.act == 0 {
                    break;
                }
            }
            if !err {
                break;
            }
            if attempt == 1 {
                self.info.add(" ps-err");
            }
        }
        true
    }

    /// 구현 ID(서브시스템 ID, F20h). 외부 EEPROM 로드 코덱은 리셋 뒤 최대 7 ms 동안 0xFFFFFFFF 를 준다(사양 7.3.3.30) — 다시 읽는다.
    fn read_ssid(&mut self, t: &BspToken, cad: u32, nid: u32) -> u32 {
        let mut v = 0xFFFF_FFFF;
        for _ in 0..10 {
            v = self.cmd(t, cad, nid, 0xF_2000);
            if v != 0xFFFF_FFFF || self.cmd_failed {
                break;
            }
            delay_ms(t, 1);
        }
        v
    }

    /// Realtek COEF 쓰기 (노드 0x20: 5h 번호, 4h 값)
    fn coef(&mut self, t: &BspToken, cad: u32, index: u16, value: u16) {
        self.cmd(t, cad, 0x20, 0x5_0000 | u32::from(index));
        self.cmd(t, cad, 0x20, 0x4_0000 | u32::from(value));
    }

    fn run_steps(&mut self, t: &BspToken, cad: u32, afg: u32, steps: &[QStep]) {
        for s in steps {
            match *s {
                QStep::Gpio { mask, dir, data } => {
                    for p in hda_core::gpio_payloads(mask, dir, data) {
                        self.cmd(t, cad, afg, p);
                    }
                }
                QStep::DelayMs(ms) => delay_ms(t, u32::from(ms)),
                QStep::Verb { nid, payload } => {
                    self.cmd(t, cad, u32::from(nid), payload);
                }
                QStep::AmpsOn(n) => hda_amp::on(usize::from(n), &mut |i, v| self.coef(t, cad, i, v)),
                QStep::AmpsOff(n) => hda_amp::off(usize::from(n), &mut |i, v| self.coef(t, cad, i, v)),
            }
        }
    }

    // ------------------------------------------------------------ 코덱 위젯
    fn read_connections(&mut self, t: &BspToken, w: &mut [Widget; MAX_NID], cad: u32, nid: usize) {
        let len = self.param(t, cad, nid as u32, 0x0E);
        let n = (len & 0x7F) as usize;
        let longform = (len >> 7) & 1 != 0;
        let per = if longform { 2 } else { 4 };
        // range 비트(짧은 형 bit7·긴 형 bit15)는 "앞 항목 다음 번호부터 이 번호까지 전부" — `ConnBuilder` 가 풀어 준다
        let mut b = ConnBuilder::new(&mut w[nid].conn);
        let mut i = 0usize;
        while i < n {
            let r = self.cmd(t, cad, nid as u32, 0xF_0200 | i as u32);
            let mut j = 0;
            while j < per && i < n {
                let e = if longform { (r >> (16 * j)) & 0xFFFF } else { (r >> (8 * j)) & 0xFF };
                b.push(e as u16, longform);
                j += 1;
                i += 1;
            }
        }
        w[nid].nconn = b.len() as u8;
    }

    fn set_amp(&mut self, t: &BspToken, cad: u32, nid: u32, output: bool, index: u32, ampcaps: u32) {
        let gain = ampcaps & 0x7F; // 0 dB 위치
        let payload = (if output { 0x8000 } else { 0x4000 }) | 0x3000 | (index << 8) | gain;
        self.cmd(t, cad, nid, 0x3_0000 | payload);
    }

    /// 9.0.23 `setup_codec`. 쓴 출력 핀 수.
    fn setup_codec(&mut self, t: &BspToken, cad: u32, analog_only: u8) -> u32 {
        let sub = self.param(t, cad, 0, 0x04);
        let (start, count) = ((sub >> 16) & 0xFF, sub & 0xFF);
        let mut afg = None;
        for n in start..start + count {
            if self.param(t, cad, n, 0x05) & 0xFF == 1 {
                afg = Some(n);
                break;
            }
        }
        let Some(afg) = afg else { return 0 };
        let vid = self.param(t, cad, 0, 0x00);
        if matches!(vid >> 16, 0x8086 | 0x1002 | 0x10DE) {
            self.outs |= 2; // 그래픽(인텔·AMD·엔비디아) 코덱 = HDMI·DP 출력
        }
        if vid >> 16 == 0x8086 && analog_only == 1 {
            return 0; // 스피커 선택 때는 그래픽(HDMI) 코덱을 건드리지 않음
        }
        self.info.add(" codec ");
        self.info.hex(vid >> 16, 4);
        self.info.add(":");
        self.info.hex(vid & 0xFFFF, 4);
        // 구현 ID(SSID): 퀴크 열쇠. 진단에 남긴다.
        let ssid = self.read_ssid(t, cad, afg);
        self.info.add(" ss ");
        self.info.hex(ssid, 8);
        // D0 (사양 7.3.3.10·7.3.3.13): 실제로 D3 → D0 로 바꿨다면 Out Enable 전에 85 ms 기다린다. 이미 D0 면 기다리지 않는다.
        if self.set_d0(t, cad, afg) {
            delay_ms(t, 85);
        }
        if vid >> 16 == 0x1002 {
            // AMD GPU HDMI 코덱: D0 → D3 → D0
            delay_ms(t, 10);
            self.cmd(t, cad, afg, 0x7_0503);
            delay_ms(t, 100);
            self.cmd(t, cad, afg, 0x7_0500);
            delay_ms(t, 100);
            self.cmd(t, cad, afg, 0x7_0500);
            delay_ms(t, 50);
        }
        if vid >> 16 == 0x8086 {
            // 인텔 디스플레이 코덱: 벤더 verb(노드 8)로 모든 핀·변환기 켜기
            delay_ms(t, 20);
            let vp = self.cmd(t, cad, 8, 0xF_8100);
            if !self.cmd_failed && vp != 0xFFFF_FFFF && vp & 1 == 0 {
                self.cmd(t, cad, 8, 0x7_8100 | ((vp | 1) & 0xFF));
                delay_ms(t, 10);
            }
        }
        // GPIO 현재 값 읽기(진단 — 시험판만) + 퀴크 표 조회. SSID 가 표에 있을 때만 시퀀스를 쓴다.
        let quirk = hda_core::lookup_quirk(QUIRKS, vid, ssid);
        // 블록에게 먼저 묻는다: 끝냈으면(Done) 내장 표의 `on_open` 은 건너뛴다. 못 했거나(Failed) 내 것이 아니면(NotMine) 내장 표로 (같은 부팅 안에서).
        // 내장 표 항목은 블록이 끝냈어도 기억해 둔다 — 끝낼 때 블록 `close` 가 안 되면 내장 `on_close` 로 앰프를 끄기 위해.
        let mut by_block = false;
        if let Some(hook) = self.block {
            let ci = CodecInfo { cad: cad as u8, afg: afg as u8, vid, ssid, ..CodecInfo::default() };
            let r = hook.init(&ci, &mut block_hook::HalIo { h: self, t, cad, waited_us: 0 });
            match r {
                BlockResult::Done => {
                    by_block = true;
                    self.blk = Some(ci);
                    self.info.add(" blk");
                }
                BlockResult::Failed => {
                    self.info.add(" blkfail");
                }
                BlockResult::NotMine => {}
            }
        }
        if let Some(q) = quirk {
            self.quirk = Some((cad as u8, afg as u8, q));
            if !by_block {
                self.run_steps(t, cad, afg, q.on_open);
            }
        }
        let afg_out = self.param(t, cad, afg, 0x12);
        let afg_in = self.param(t, cad, afg, 0x0D);
        let sub = self.param(t, cad, afg, 0x04);
        let w_first = ((sub >> 16) & 0xFF) as usize;
        let w_last = (w_first + (sub & 0xFF) as usize).saturating_sub(1).min(MAX_NID - 1);
        let mut w = [Widget::default(); MAX_NID];
        for n in w_first..=w_last {
            let caps = self.param(t, cad, n as u32, 0x09);
            w[n].caps = caps;
            w[n].ty = ((caps >> 20) & 0xF) as u8;
            w[n].outamp = if caps & (1 << 3) != 0 { self.param(t, cad, n as u32, 0x12) } else { afg_out };
            w[n].inamp = if caps & (1 << 3) != 0 { self.param(t, cad, n as u32, 0x0D) } else { afg_in };
            if w[n].ty == 4 {
                w[n].pincaps = self.param(t, cad, n as u32, 0x0C);
                w[n].config = self.cmd(t, cad, n as u32, 0xF_1C00);
                // 출력 장치 목록용: 연결이 있는 출력 핀의 종류 (0 라인·1 스피커·2 이어폰 = 아날로그, HDMI 핀·4·5 = 디지털)
                let (pc, cf) = (w[n].pincaps, w[n].config);
                if pc & (1 << 4) != 0 && (cf >> 30) & 3 != 1 {
                    let dev = (cf >> 20) & 0xF;
                    if pc & (1 << 7) != 0 || dev == 4 || dev == 5 {
                        self.outs |= 2;
                    } else if dev <= 2 {
                        self.outs |= 1;
                    }
                }
            }
            if caps & (1 << 8) != 0 {
                self.read_connections(t, &mut w, cad, n);
            }
        }
        let mut used = 0u32;
        let pass0 = if analog_only == 2 { 1 } else { 0 };
        let pass_end = if analog_only == 1 { 1 } else { 2 };
        let mut pass = pass0;
        while pass < pass_end && used == 0 {
            for n in w_first..=w_last {
                let x = w[n];
                if x.ty != 4 || x.pincaps & (1 << 4) == 0 {
                    continue; // 출력 가능한 핀만
                }
                let conn = (x.config >> 30) & 3;
                let dev = (x.config >> 20) & 0xF;
                if analog_only == 2 && dev <= 2 {
                    continue; // 디지털만
                }
                if pass == 0 && (conn == 1 || dev > 2) {
                    continue; // 연결 없음, 출력 장치 아님
                }
                if x.pincaps & (1 << 7) != 0 && self.cmd(t, cad, n as u32, 0xF_0900) >> 31 == 0 {
                    continue; // HDMI 핀은 모니터가 연결된 것만
                }
                let mut path = [(0u8, 0u8); 8];
                let len = find_dac(&w, w_first, w_last, n, 0, &mut path);
                if len == 0 {
                    continue;
                }
                for (hop, &(nid, idx)) in path[..len].iter().enumerate() {
                    let (nid, idx) = (u32::from(nid), u32::from(idx));
                    let y = w[nid as usize];
                    if hop == 0 {
                        // 핀: D3 에서 D0 로 바뀐 경우만 Out Enable 전에 85 ms (이미 D0 면 곧바로)
                        if self.set_d0(t, cad, nid) {
                            delay_ms(t, 85);
                        }
                    } else {
                        self.cmd(t, cad, nid, 0x7_0500); // D0
                    }
                    if hop < len - 1 {
                        if y.caps & (1 << 1) != 0 {
                            // 입력 앰프가 있는 마디(믹서·셀렉터·핀)는 고른 연결 번호의 입력 앰프를 0 dB 로 풀어 줌
                            self.set_amp(t, cad, nid, false, idx, y.inamp);
                        }
                        if y.ty != 2 && y.nconn > 1 {
                            self.cmd(t, cad, nid, 0x7_0100 | idx); // 연결 선택
                        }
                    }
                    if y.caps & (1 << 2) != 0 {
                        self.set_amp(t, cad, nid, true, 0, y.outamp); // 출력 앰프
                    }
                }
                let hp = dev == 2 && x.pincaps & (1 << 3) != 0;
                if x.pincaps & (1 << 7) != 0 {
                    for &(nid, _) in &path[..len] {
                        self.cmd(t, cad, u32::from(nid), 0x7_0500);
                    }
                    delay_ms(t, 40);
                    self.cmd(t, cad, n as u32, 0x7_0100 | u32::from(path[0].1));
                }
                let ctl = 0x40 | if hp { 0x80 } else { 0 };
                self.cmd(t, cad, n as u32, 0x7_0700 | ctl); // 핀 출력 켜기
                if x.pincaps & (1 << 7) != 0 && self.cmd(t, cad, n as u32, 0xF_0700) & 0x40 == 0 {
                    self.info.add(" hdmi pin locked"); // ELD 를 못 받은 HDMI 핀
                    self.cmd(t, cad, n as u32, 0x7_0700);
                    continue;
                }
                if x.pincaps & (1 << 16) != 0 {
                    self.cmd(t, cad, n as u32, 0x7_0C02); // EAPD
                }
                let dac = u32::from(path[len - 1].0);
                for &(nid, _) in &path[..len] {
                    self.cmd(t, cad, u32::from(nid), 0x7_0500); // 경로 위 위젯 모두 D0
                }
                self.info.add(if used > 0 { "," } else { " pins " });
                self.info.hex(n as u32, 2);
                if self.nused < 4 {
                    let pd = if x.pincaps & (1 << 2) != 0 && conn != 2 {
                        if x.pincaps & (1 << 1) != 0 { 2 } else { 1 }
                    } else {
                        0
                    };
                    self.upath[self.nused] = UsedPath { pin: n as u8, dev: dev as u8, pd, ctl: ctl as u8, muted: 2, cad: cad as u8, dac: path[len - 1].0 };
                    self.nused += 1;
                    self.used_cad = cad as i32;
                }
                self.cmd(t, cad, dac, 0x2_0000 | 0x0011); // 48 kHz, 16비트, 2채널
                self.cmd(t, cad, dac, 0x7_0600 | 0x10); // 스트림 1, 채널 0
                self.cmd(t, cad, dac, 0x7_2D01); // 변환기 채널 수 2
                self.cmd(t, cad, dac, 0x7_0D01); // 디지털 변환기 켜기
                if vid >> 16 == 0x1002 && x.pincaps & (1 << 7) != 0 {
                    // AMD(ATI) HDMI — 9.0.23 v53 순서
                    const AV: [(u32, u32); 11] = [
                        (0x777, 0x01), (0x785, 0x11), (0x778, 0x00), (0x786, 0x00), (0x779, 0x00), (0x787, 0x00), (0x77A, 0x00),
                        (0x788, 0x00), (0x771, 0x00), (0x772, 0x00), (0x789, 0x01),
                    ];
                    let nn = n as u32;
                    self.cmd(t, cad, nn, 0xF_7000);
                    self.cmd(t, cad, nn, 0xF_7300);
                    self.cmd(t, cad, nn, 0x7_8000);
                    for _ in 0..8 {
                        self.cmd(t, cad, nn, 0xF_8100);
                    }
                    for k in 8..23u32 {
                        self.cmd(t, cad, nn, 0x7_8000 | k);
                        self.cmd(t, cad, nn, 0xF_8100);
                    }
                    for k in 0..15u32 {
                        self.cmd(t, cad, nn, 0x7_7600 | (k << 3));
                        self.cmd(t, cad, nn, 0xF_7600);
                    }
                    self.cmd(t, cad, nn, 0xF_7B00);
                    self.cmd(t, cad, dac, 0x7_2400);
                    for (v, p) in AV {
                        self.cmd(t, cad, nn, (v << 8) | p);
                    }
                    self.cmd(t, cad, dac, 0x7_0E00);
                    self.cmd(t, cad, nn, 0x7_0800);
                    self.cmd(t, cad, dac, 0x7_70B4);
                    self.cmd(t, cad, dac, 0x7_0610);
                } else if vid >> 16 == 0x8086 && x.pincaps & (1 << 7) != 0 {
                    // 인텔 HDMI: 오디오 인포프레임 + 채널 슬롯 배치
                    const AF: [u32; 17] = [0x84, 0x01, 0x0A, 0x70, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    let nn = n as u32;
                    for k in 0..8u32 {
                        self.cmd(t, cad, nn, 0x7_3400 | ((k << 4) | k));
                    }
                    self.cmd(t, cad, nn, 0x7_3000);
                    self.cmd(t, cad, nn, 0x7_3200);
                    self.cmd(t, cad, nn, 0x7_3000);
                    for _ in 0..32 {
                        self.cmd(t, cad, nn, 0x7_3100);
                    }
                    self.cmd(t, cad, nn, 0x7_3000);
                    for b in AF {
                        self.cmd(t, cad, nn, 0x7_3100 | b);
                    }
                    self.cmd(t, cad, nn, 0x7_3000);
                    self.cmd(t, cad, nn, 0x7_32C0);
                }
                used += 1;
            }
            pass += 1;
        }
        if used == 0 {
            self.info.add(if analog_only != 0 { " no analog out" } else { " no output" });
        }
        used
    }

    // ------------------------------------------------------------ 컨트롤러 리셋·정지
    /// 컨트롤러에서 도는 DMA 엔진을 전부 멈춘다 (사양 3.3.7 GCTL.CRST 주석, 4.5.4): 모든 스트림 RUN=0 → 읽어서 0 확인 →
    /// CORB·RIRB RUN=0 확인 → DPLBASE=0(어떤 DMA 엔진이든 도는 중 쓰기 금지라 엔진을 먼저 세운다). 이미 리셋 상태(CRST=0)면 돌 것이 없으니 아무것도 안 한다.
    /// 멈추지 않는 것이 있으면 false (그래도 부르는 쪽은 리셋을 한다).
    fn quiesce(&self, t: &BspToken) -> bool {
        if self.r32(0x08) & 1 == 0 {
            return true;
        }
        let gcap = self.r16(0x00);
        let n = (u32::from((gcap >> 8) & 0xF) + u32::from((gcap >> 12) & 0xF) + u32::from((gcap >> 3) & 0x1F)).min(30);
        let mut ok = true;
        for i in 0..n {
            let sd = 0x80 + i * 0x20;
            let b = self.r8(sd);
            if b & 2 != 0 {
                self.w8(sd, b & !2); // 바이트 0 만: 상태 비트(RW1C)를 안 건드림
            }
        }
        for i in 0..n {
            let sd = 0x80 + i * 0x20;
            if !wait_until(t, 2_000, 20, || self.r8(sd) & 2 == 0) {
                ok = false;
            }
        }
        if self.r8(0x4C) & 2 != 0 {
            self.w8(0x4C, 0);
        }
        if self.r8(0x5C) & 2 != 0 {
            self.w8(0x5C, 0);
        }
        if !wait_until(t, 10_000, 20, || (self.r8(0x4C) | self.r8(0x5C)) & 2 == 0) {
            ok = false;
        }
        self.w32(0x70, 0); // DPLBASE = 0 (위치 버퍼 끔)
        self.w32(0x74, 0);
        ok
    }

    /// 링크 리셋: CRST=0 → 0 읽힐 때까지(≤100 ms) → ≥100 µs(여기선 1 ms) → CRST=1 → 1 읽힐 때까지(≤100 ms). 1 이 안 읽히면 false.
    fn link_reset(&self, t: &BspToken) -> bool {
        self.w32(0x08, self.r32(0x08) & !1);
        wait_until(t, 100_000, 25, || self.r32(0x08) & 1 == 0);
        delay_ms(t, 1);
        self.w32(0x08, self.r32(0x08) | 1);
        wait_until(t, 100_000, 25, || self.r32(0x08) & 1 != 0)
    }

    /// 링크가 올라온 뒤 STATESTS 에 코덱 비트가 서길 최대 `max_ms` 기다린다. 사양상 25 프레임(≈521 µs)이면 충분하지만 느린 PC 를 위해 길게.
    /// 나타나면 안정 시간 25 ms 뒤 다시 읽어 늦게 나오는 코덱도 담는다. 돌려주는 값 = 코덱 주소 마스크(bit14:0).
    fn wait_codecs(&self, t: &BspToken, max_ms: u32) -> u16 {
        if !wait_until(t, max_ms * 1000, 500, || self.r16(0x0E) & 0x7FFF != 0) {
            return 0;
        }
        delay_ms(t, 25);
        self.r16(0x0E) & 0x7FFF
    }

    /// 상태 한 줄 (진단): `<tag> gctl .. st .. wk .. cc .. rc .. dpl .. sd0 ..` — 제품판에서는 레지스터를 읽지 않는 빈 함수
    #[inline(always)]
    fn state_line(&self, _tag: &str) {}

    /// 인텔 컨트롤러인데 코덱이 안 보일 때: PCI 전원 D0, 멀티링크 링크 전원 켜기, 동기 클럭(SCF) 24 MHz (9.0.23 `nocodec_rescue` + Linux `intel_init_lctl` 의 사실).
    fn nocodec_rescue(&self, t: &BspToken) -> bool {
        let (fb, fd, ff) = self.pci;
        let mut did = false;
        let mut cp = pci_read(fb, fd, ff, 0x34) & 0xFF;
        for _ in 0..16 {
            if cp < 0x40 {
                break;
            }
            let h = pci_read(fb, fd, ff, cp);
            if h & 0xFF == 0x01 {
                let pm = pci_read(fb, fd, ff, cp + 4);
                if pm & 3 != 0 {
                    pci_write(fb, fd, ff, cp + 4, pm & !3);
                    delay_ms(t, 20);
                    did = true;
                }
                break;
            }
            cp = (h >> 8) & 0xFF;
        }
        let mut off = self.r32(0x14) & 0xFFFF_FFFC;
        for _ in 0..16 {
            if !(0x20..0x3F00).contains(&off) {
                break;
            }
            let hdr = self.r32(off);
            if hdr == 0xFFFF_FFFF || hdr == 0 {
                break;
            }
            if (hdr >> 16) & 0xFFF == 2 {
                for idx in 0..4u32 {
                    let ml = off + 0x40 + 0x40 * idx;
                    if ml + 8 > 0x4000 {
                        break;
                    }
                    let lcap = self.r32(ml);
                    if lcap == 0 || lcap == 0xFFFF_FFFF {
                        continue;
                    }
                    let mut lctl = self.r32(ml + 4);
                    let mut l = DLine::new();
                    l.add("mlink ").dec(idx).add(" lcap ").hex(u64::from(lcap), 8).add(" lctl ").hex(u64::from(lctl), 8);
                    dlog(&l);
                    // SCF 가 6 MHz(0)이고 SPA=CPA 일 때만: SPA 끄고(CPA 0 대기) → 100 µs → SCF 선호 클럭 → (아래서 SPA 켬)
                    if lctl & 0xF == 0
                        && ((lctl >> 16) & 1) == ((lctl >> 23) & 1)
                        && let Some(scf) = hda_core::pick_scf(lcap)
                    {
                        if lctl & 0x1_0000 != 0 {
                            self.w32(ml + 4, lctl & !0x1_0000);
                            wait_until(t, 500, 25, || self.r32(ml + 4) & 0x80_0000 == 0);
                            stall(t, 100);
                        }
                        lctl = (self.r32(ml + 4) & !0xF) | u32::from(scf);
                        self.w32(ml + 4, lctl);
                        did = true;
                    }
                    if lctl & 0x1_0000 == 0 {
                        self.w32(ml + 4, lctl | 0x1_0000);
                        wait_until(t, 20_000, 100, || self.r32(ml + 4) & 0x80_0000 != 0);
                        stall(t, 100);
                        did = true;
                    }
                }
            }
            let nx = hdr & 0xFFFF;
            if nx == 0 || nx == off {
                break;
            }
            off = nx;
        }
        did
    }

    /// 코덱 0개 심층 진단 (문서 §8-6, 한 PC 에서 컨트롤러마다 한 번): WAKEEN → 링크 전원(`nocodec_rescue`) → CRST 한 번 더(100 ms·500 ms 뒤).
    /// 인텔은 리셋 동안 PCI 0x48 bit6(클럭 게이팅)을 잠깐 끈다(Linux 가 SKL 계열에서 하는 순서). 단계마다 진단 줄. 찾은 코덱 마스크(0 = 없음).
    fn find_codecs_deep(&mut self, t: &BspToken, wake_orig: u16) -> u16 {
        if !deep_first(self.bdf()) {
            return 0;
        }
        let (fb, fd, ff) = self.pci;
        let cg = if self.ctrl_intel { pci_read(fb, fd, ff, 0x48) } else { 0 };
        if cg & 0x40 != 0 {
            pci_write(fb, fd, ff, 0x48, cg & !0x40);
        }
        let mut found = 0u16;
        // 1) WAKEEN: 깨우기 요청으로만 나타나는 코덱
        self.w16(0x0C, 0x7FFF);
        let c = self.wait_codecs(t, 600);
        self.w16(0x0C, wake_orig);
        if c != 0 {
            let mut l = DLine::new();
            l.add("nocodec: found via WAKEEN st ").hex(u64::from(c), 4);
            dlog(&l);
            found = c;
        }
        // 2) 링크 전원 경로(PM D0·멀티링크 SPA·SCF), 3) CRST 한 번 더
        if found == 0 && self.ctrl_intel && self.nocodec_rescue(t) {
            self.w16(0x0E, 0x7FFF);
            self.quiesce(t);
            if self.link_reset(t) {
                let c = self.wait_codecs(t, 700);
                if c != 0 {
                    dlog(DLine::new().add("nocodec: found after link power (rescue)"));
                    found = c;
                }
            }
        }
        if found == 0 {
            for gap in [100u32, 500] {
                delay_ms(t, gap);
                self.w16(0x0E, 0x7FFF);
                if !self.link_reset(t) {
                    break;
                }
                let c = self.wait_codecs(t, 500);
                if c != 0 {
                    let mut l = DLine::new();
                    l.add("nocodec: found after 2nd CRST gap ").dec(gap).add("ms");
                    dlog(&l);
                    found = c;
                    break;
                }
            }
        }
        if cg & 0x40 != 0 {
            pci_write(fb, fd, ff, 0x48, cg);
        }
        if found == 0 {
            dlog(DLine::new().add("nocodec: none (display-audio power? try Linux dump)"));
            self.state_line("nocodec end");
        }
        found
    }

    /// CORB·RIRB 설정과 시작 (사양 4.4.1.3·4.4.2): RUN=0 확인 → 크기 → 주소 → CORBRP 리셋(1 쓰기→1 읽힘→0 쓰기→0 읽힘) → CORBWP=0 →
    /// RIRBWP 리셋 → RINTCNT → 상태 비트 지우기 → RUN (읽어서 켜졌는지 확인).
    fn corb_rirb_start(&mut self, t: &BspToken) {
        self.w8(0x4C, 0);
        self.w8(0x5C, 0);
        wait_until(t, 10_000, 25, || (self.r8(0x4C) | self.r8(0x5C)) & 2 == 0);
        let cs = self.r8(0x4E);
        let rsz = self.r8(0x5E);
        let csel = if cs & 0x40 != 0 { 2 } else if cs & 0x20 != 0 { 1 } else { 0 };
        let rsel = if rsz & 0x40 != 0 { 2 } else if rsz & 0x20 != 0 { 1 } else { 0 };
        self.corb_n = [2, 16, 256][csel as usize];
        self.rirb_n = [2, 16, 256][rsel as usize];
        self.dma_fill(CORB, 0x1000);
        let a = self.dev_addr(CORB);
        self.w32(0x40, a as u32);
        self.w32(0x44, (a >> 32) as u32);
        self.w8(0x4E, (cs & 0xFC) | csel);
        // CORBRP 리셋: 1 쓰기 → 1 읽힘 → 0 쓰기 → 0 읽힘 (NVIDIA 는 스스로 0 이 되므로 1 이 안 읽혀도 진행)
        self.w16(0x4A, 0x8000);
        wait_until(t, 10_000, 25, || self.r16(0x4A) & 0x8000 != 0);
        self.w16(0x4A, 0);
        wait_until(t, 10_000, 25, || self.r16(0x4A) & 0x8000 == 0);
        self.w16(0x48, 0);
        let a = self.dev_addr(RIRB);
        self.w32(0x50, a as u32);
        self.w32(0x54, (a >> 32) as u32);
        self.w8(0x5E, (rsz & 0xFC) | rsel);
        self.w16(0x58, 0x8000); // RIRBWPRST (쓰기 전용, 스스로 0)
        wait_until(t, 10_000, 25, || self.r16(0x58) & 0xFF == 0);
        self.w16(0x5A, 0xFF); // RINTCNT
        self.rirb_rp = 0;
        self.w8(0x4D, 1); // CORBSTS.CMEI 지우기
        self.w8(0x5D, 5); // RIRBSTS: RINTFL·RIRBOIS 지우기
        self.w8(0x4C, 0x02);
        self.w8(0x5C, 0x02);
        wait_until(t, 10_000, 25, || (self.r8(0x4C) & self.r8(0x5C)) & 2 != 0);
    }

    /// 컨트롤러 하나 열기 (9.0.23 `open_ctrl`)
    fn open_ctrl(&mut self, t: &BspToken) -> Result<(), Status> {
        let (fb, fd, ff) = self.pci;
        let bar_lo = pci_read(fb, fd, ff, 0x10);
        let mut bar = u64::from(bar_lo & 0xFFFF_FFF0);
        if bar_lo & 0x6 == 0x4 {
            bar |= u64::from(pci_read(fb, fd, ff, 0x14)) << 32;
        }
        if bar_lo & 1 != 0 || bar == 0 || bar == 0xFFFF_FFF0 {
            self.info.add(" bad bar"); // I/O 형이거나 펌웨어가 배정하지 않은 BAR — 0 번지를 만지지 않는다
            return Err("snd: bad bar");
        }
        self.bar = bar as usize;
        // 레지스터 영역 UC (9.0.23 `paging_set_uc(bar)`: 1 MiB 이상 주소만) — 보통 MTRR 이 이미 UC 라 안전장치
        if bar >= 0x10_0000 {
            crate::uefi::set_mem_type(t, bar, 1, 0x18);
        }
        self.dma_off = self.maps.offset_for(fb as u8, fd as u8, ff as u8);
        let cmdreg = pci_read(fb, fd, ff, 0x04);
        // 명령 레지스터(하위 16비트)만 쓴다 — 상위(상태, 1 쓰면 지워지는 비트)는 0 으로. 메모리, 버스 마스터, 인터럽트 끔
        pci_write(fb, fd, ff, 0x04, (cmdreg & 0xFFFF) | 0x0006 | 0x0400);
        self.ctrl_intel = pci_read(fb, fd, ff, 0) & 0xFFFF == 0x8086;
        if self.ctrl_intel {
            let tc = pci_read(fb, fd, ff, 0x44);
            let dv = pci_read(fb, fd, ff, 0x78);
            if self.orig_pci.is_none() {
                self.orig_pci = Some((tc, dv)); // 처음 본 값 (끝낼 때 되돌림)
            }
            pci_write(fb, fd, ff, 0x44, tc & !0x07); // TCSEL = TC0
            if dv & 0x0800 != 0 {
                pci_write(fb, fd, ff, 0x78, dv & !0x0800); // DEVC no-snoop 끔
            }
        }
        self.use_imm = false;
        self.corb_seen_ok = false;
        self.cmd_failed = false;
        self.dead = DeadCodecs::new();
        self.quirk = None;
        self.blk = None;
        // 리셋 전: 상태 기록 → 도는 엔진 멈춤 확인 (사양 3.3.7) → STATESTS 지우기 (낡은 비트가 없는 코덱을 가리키지 않게)
        if self.r32(0x08) & 1 != 0 {
            self.state_line("pre");
        }
        if !self.quiesce(t) {
            dlog(DLine::new().add("quiesce: an engine did not stop (resetting anyway)"));
        }
        let wake0 = self.r16(0x0C);
        self.w16(0x0E, 0x7FFF);
        if !self.link_reset(t) {
            self.info.add(" reset fail");
            return Err("snd: reset fail");
        }
        let mut codecs = self.wait_codecs(t, if deep_seen(self.bdf()) { 100 } else { 1000 });
        if codecs == 0 {
            codecs = self.find_codecs_deep(t, wake0);
        }
        if codecs == 0 {
            self.info.add(" no codec");
            self.state_line("nocodec");
            return Err("snd: no codec");
        }
        self.w16(0x0E, codecs); // 읽은 STATESTS 지우기
        self.codecs = codecs;
        self.w32(0x20, 0); // 인터럽트 끔
        self.corb_rirb_start(t);
        delay_ms(t, 1);
        // 코덱
        let mut dacs = 0;
        self.nused = 0;
        self.used_cad = -1;
        for cad in 0..15u32 {
            if codecs & (1 << cad) != 0 {
                dacs += self.setup_codec(t, cad, self.analog_only);
            }
        }
        let mut sl = DLine::new();
        sl.add("setup: codecs ").hex(u64::from(codecs), 4).add(" dacs ").dec(dacs).add(" dead ").hex(u64::from(self.dead.mask()), 4).add(" resync ").dec(u32::from(self.resyncs)).add(" skip ").dec(u32::from(self.skipped));
        sl.add(" ovr ").dec(u32::from(self.rirb_ovr)).add(" cmei ").dec(u32::from(self.cmei)).add(if self.use_imm { " imm" } else { " corb" });
        dlog(&sl);
        if dacs == 0 {
            return Err("snd: no output");
        }
        // 출력 스트림
        let gcap = self.r16(0x00);
        let iss = u32::from((gcap >> 8) & 0xF);
        let oss = (gcap >> 12) & 0xF;
        if oss == 0 {
            self.info.add(" no stream");
            return Err("snd: no stream");
        }
        // GCAP.64OK 가 0 인데 장치가 보는 주소가 4 GiB 위면 못 씀
        if gcap & 1 == 0 && (self.dev_addr(0) >> 32 != 0 || self.dev_addr(DMA_BYTES) >> 32 != 0) {
            self.info.add(" dma64?");
            return Err("snd: dma64");
        }
        let sd = 0x80 + iss * 0x20;
        self.sd = sd;
        // 스트림 리셋 (사양 3.3.35): RUN 끔 → SRST=1 → 1 읽힘 → 0 쓰기 → 0 읽힘
        self.w8(sd, self.r8(sd) & !2);
        wait_until(t, 2_000, 20, || self.r8(sd) & 2 == 0);
        self.w8(sd, (self.r8(sd) & !2) | 1);
        wait_until(t, 100_000, 25, || self.r8(sd) & 1 != 0);
        self.w8(sd, self.r8(sd) & !1);
        wait_until(t, 100_000, 25, || self.r8(sd) & 1 == 0);
        self.dma_fill(RING, RING_FRAMES * 4);
        let chunk = (RING_FRAMES * 4 / BDL_ENTRIES) as u32;
        for i in 0..BDL_ENTRIES {
            let a = self.dev_addr(RING + i * chunk as usize);
            // SAFETY: BDL 칸 (DMA 영역 안).
            unsafe {
                core::ptr::write_volatile(self.dma32(BDL + i * 16), a as u32);
                core::ptr::write_volatile(self.dma32(BDL + i * 16 + 4), (a >> 32) as u32);
                core::ptr::write_volatile(self.dma32(BDL + i * 16 + 8), chunk);
                core::ptr::write_volatile(self.dma32(BDL + i * 16 + 12), 0);
            }
        }
        // DMA 위치 버퍼
        self.dma_fill(POSBUF, 256);
        let a = self.dev_addr(POSBUF);
        self.w32(0x74, (a >> 32) as u32);
        self.w32(0x70, a as u32 | 1);
        // SAFETY: ring 0 에서 캐시 전체를 메모리로 (BDL·CORB·RIRB).
        unsafe { core::arch::asm!("wbinvd", options(nostack, preserves_flags)) };
        self.w32(sd + 0x08, (RING_FRAMES * 4) as u32); // CBL
        self.w16(sd + 0x0C, (BDL_ENTRIES - 1) as u16); // LVI = 항목 수 − 1 (사양: 마지막 유효 인덱스, ≥1)
        self.w16(sd + 0x12, 0x0011); // 48 kHz, 16비트, 2채널
        let a = self.dev_addr(BDL); // BDL 은 128 바이트 정렬 (오프셋 0x1000, 영역은 4 KiB 정렬)
        self.w32(sd + 0x18, a as u32);
        self.w32(sd + 0x1C, (a >> 32) as u32);
        // 멈춤 처리기(`hda_stop`)가 쓸 위치를 RUN 보다 먼저 알려 둠
        STOP_SD.store(sd, Ordering::Release);
        STOP_RING.store(self.dma + RING, Ordering::Release);
        STOP_BAR.store(self.bar, Ordering::Release);
        self.w32(sd, (1 << 20) | 2); // 스트림 태그 1, RUN
        // 스트림이 실제로 도는지 (최대 0.2 초)
        let pb = |s: &Self| -> u32 { s.dma_rd32(POSBUF + iss as usize * 8) };
        let (l0, p0) = (self.r32(sd + 0x04), pb(self));
        let (mut l1, mut p1) = (l0, p0);
        for _ in 0..2000 {
            if l1 != l0 || p1 != p0 {
                break;
            }
            stall(t, 100);
            l1 = self.r32(sd + 0x04);
            p1 = pb(self);
        }
        self.pos_estimated = false;
        if l1 == l0 && p1 == p0 {
            if self.r32(sd) & 2 != 0 && self.r8(sd + 3) & 0x20 != 0 {
                self.pos_estimated = true; // DMA 는 돌고 위치 보고만 안 되는 장치
                self.info.add(" est");
            } else {
                self.w32(sd, self.r32(sd) & 0x00FF_FFFD);
                self.info.add(if self.use_imm { " stuck/imm" } else { " stuck/corb" });
                return Err("snd: stream stuck");
            }
        }
        self.use_posbuf = l1 == l0 && p1 != p0;
        self.sd_index = iss as usize;
        self.info.add(if self.use_imm { " imm" } else { " corb" });
        if self.use_posbuf {
            self.info.add(" posbuf");
        }
        Ok(())
    }

    /// 컨트롤러를 멈추고 리셋 상태로 (열기 실패 뒤 다시 시도하기 전, 끝내기 안에서도 씀)
    fn stop_ctrl(&self, t: &BspToken) {
        if self.bar == 0 {
            return;
        }
        self.quiesce(t);
        self.w32(0x08, self.r32(0x08) & !1); // 컨트롤러를 리셋 상태로
    }

    /// 정상 끝내기 (끝내기 메뉴 → 프로그램 종료 직전): 소리를 멈추고 컨트롤러를 규격 순서로 되돌려 둔다.
    /// 링 0 → 쓰는 핀 출력 끄기·변환기 스트림 0 → 스트림 RUN=0 확인 → SRST → CORB/RIRB RUN=0 → DPLBASE=0 → 코덱 퀴크 `on_close` →
    /// PCI TCSEL·DEVC 원래 값 복원 → CRST=0. 마지막에 `hda_stop` 이 만지는 주소를 지워(이후 호출은 아무 일도 안 함) 리셋된 컨트롤러를 건드리지 않게 한다.
    /// (`Unmap` 은 하지 않는다: 컨트롤러를 리셋한 뒤 프로그램이 곧 끝나므로 허락이 남아도 DMA 를 하는 장치가 없다.)
    pub fn shutdown(&mut self, t: &BspToken) {
        if self.bar == 0 {
            return;
        }
        self.silence();
        WATCH.disarm();
        // 코덱: 쓰던 핀 출력 끄고 변환기를 스트림 0 으로 (CORB 로 — 응답 없는 코덱은 건너뜀)
        for i in 0..self.nused {
            let u = self.upath[i];
            self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0x7_0700);
            self.cmd(t, u32::from(u.cad), u32::from(u.dac), 0x7_0600);
        }
        // 블록이 켰으면 블록 `close` (앰프 끄기). 못 하면 내장 표의 `on_close` 로 — 블록이 반쯤 하고 멈춰도 앰프는 꺼진다
        let mut closed = false;
        if let (Some(ci), Some(hook)) = (self.blk.take(), self.block) {
            closed = hook.close(&ci, &mut block_hook::HalIo { h: self, t, cad: u32::from(ci.cad), waited_us: 0 }) == BlockResult::Done;
        }
        if !closed && let Some((cad, afg, q)) = self.quirk {
            self.run_steps(t, u32::from(cad), u32::from(afg), q.on_close);
        }
        // 스트림 SRST (RUN 이 꺼진 것 확인 뒤): 1 쓰기 → 1 읽힘 → 0 쓰기 → 0 읽힘
        let sd = self.sd;
        if sd != 0 {
            wait_until(t, 2_000, 20, || self.r8(sd) & 2 == 0);
            self.w8(sd, self.r8(sd) | 1);
            wait_until(t, 10_000, 25, || self.r8(sd) & 1 != 0);
            self.w8(sd, self.r8(sd) & !1);
            wait_until(t, 10_000, 25, || self.r8(sd) & 1 == 0);
        }
        self.quiesce(t); // CORB/RIRB RUN=0 확인, 남은 스트림 확인, DPLBASE=0
        if let Some((tc, dv)) = self.orig_pci {
            let (fb, fd, ff) = self.pci;
            pci_write(fb, fd, ff, 0x44, tc);
            pci_write(fb, fd, ff, 0x78, dv);
        }
        self.w32(0x08, self.r32(0x08) & !1); // CRST = 0
        wait_until(t, 100_000, 25, || self.r32(0x08) & 1 == 0);
        STOP_BAR.store(0, Ordering::Release);
    }

    /// HD Audio 찾기·열기 (9.0.23 `hda_init`, 출력 자동). `dma` = 4 GiB 아래 [`DMA_BYTES`] 이상.
    /// 실패하면 (이유, 진단 글) — 부팅 때 한 번 부르므로 큰 오류 값이어도 괜찮다.
    #[allow(clippy::result_large_err)]
    pub fn init(t: &BspToken, dma: &'static mut [u8]) -> Result<Self, (Status, Info)> {
        Self::init_ex(t, dma, 0, DmaMaps::default())
    }

    /// [`Hda::init`] + 출력 선택 `pref`(0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰)와 VT-d 허락 결과 `maps`.
    ///
    /// - `pref` 로 못 열면 자동(0)으로 한 번 더 (9.0.23 `fe.c`: 저장된 출력 장치가 없으면 "이번만 자동").
    /// - 일시적일 수 있는 실패(스트림 멈춤 — 9.0.23 주석: AMD 등에서 가끔 첫 시작에 DMA 가 안 돎)는 0.3 초 뒤 전체를 한 번 더 시도한다.
    ///   (리셋 실패·코덱 없음은 되풀이해도 같아 시작이 십수 초 멈추므로 안 함.) 그래도 안 되면 오류를 돌려주고 부르는 쪽은 소리 없이 계속 돈다.
    /// - 초기화 진단 줄은 [`diag_dump`] 로 읽는다 (성공·실패 모두).
    #[allow(clippy::result_large_err)]
    pub fn init_ex(t: &BspToken, dma: &'static mut [u8], pref: u8, maps: DmaMaps) -> Result<Self, (Status, Info)> {
        dclear();
        let (addr, len) = (dma.as_mut_ptr() as usize, dma.len());
        let mut r = Self::init_inner(t, addr, len, pref, maps);
        if r.is_err() && pref != 0 {
            r = Self::init_inner(t, addr, len, 0, maps);
        }
        if let Err((e, _)) = &r
            && *e == "snd: stream stuck"
        {
            delay_ms(t, 300);
            let r2 = Self::init_inner(t, addr, len, 0, maps);
            if r2.is_ok() {
                return r2;
            }
        }
        r
    }

    #[allow(clippy::result_large_err)]
    fn init_inner(t: &BspToken, dma: usize, dma_len: usize, pref: u8, maps: DmaMaps) -> Result<Self, (Status, Info)> {
        let mut h = Self {
            bar: 0,
            dma,
            dma_shared: dma,
            wb: false,
            pci: (0, 0, 0),
            corb_n: 2,
            rirb_n: 2,
            rirb_rp: 0,
            use_imm: false,
            corb_seen_ok: false,
            ctrl_intel: false,
            cmd_failed: false,
            dead: DeadCodecs::new(),
            resyncs: 0,
            skipped: 0,
            rirb_ovr: false,
            cmei: false,
            orig_pci: None,
            quirk: None,
            block: block_hook::get(),
            blk: None,
            sd: 0,
            sd_index: 0,
            use_posbuf: false,
            pos_estimated: false,
            upath: [UsedPath::default(); 4],
            nused: 0,
            used_cad: -1,
            analog_only: 0,
            hp_tick: 0,
            hp_dead: false,
            pref,
            codecs: 0,
            outs: 0,
            ctrls: 0,
            dma_off: 0,
            maps,
            info: Info::new(),
        };
        if dma_len < DMA_BYTES || (h.dma as u64 + DMA_BYTES as u64) > 0x1_0000_0000 {
            return Err(("snd: dma", h.info));
        }
        let mut list = [(0u32, 0u32, 0u32); crate::dmar::MAX_HDA];
        let mut n = 0;
        'scan: for b in 0..256u32 {
            for d in 0..32u32 {
                for f in 0..8u32 {
                    if n >= list.len() {
                        break 'scan;
                    }
                    let id = pci_read(b, d, f, 0);
                    if id & 0xFFFF == 0xFFFF {
                        if f == 0 {
                            break;
                        }
                        continue;
                    }
                    let cls = pci_read(b, d, f, 0x08) >> 16;
                    // 0403(HD Audio) 과 0401(멀티미디어 오디오) 둘 다 — 인텔 노트북은 DSP 모드면 0401 로 보이면서 HDA 레지스터를 그대로 씀
                    // (LG 그램 Core Ultra 8086:7E28, 9.0.23 `hda.c` 와 같음). virtio-snd(1AF4, 0401)만 뺀다.
                    if cls == 0x0403 || (cls == 0x0401 && id & 0xFFFF != 0x1AF4) {
                        list[n] = (b, d, f);
                        n += 1;
                    }
                    if f == 0 && pci_read(b, d, f, 0x0C) & 0x0080_0000 == 0 {
                        break; // 단일 기능
                    }
                }
            }
        }
        if n == 0 {
            return Err(("snd: no HDA", h.info));
        }
        h.ctrls = n as u8;
        let mut last = "snd: no output";
        let mut skip = [false; crate::dmar::MAX_HDA]; // 코덱이 없다고 끝난 컨트롤러는 다음 바퀴에서 건너뜀
        for pass in 0..2 {
            for (di, &dev) in list[..n].iter().enumerate() {
                // 9.0.23 hda_init: 이어폰·스피커 선택(1·3)은 아날로그만, HDMI(2)는 디지털만
                if (matches!(pref, 1 | 3) && pass == 1) || (pref == 2 && pass == 0) || skip[di] {
                    continue;
                }
                h.info = Info::new();
                h.info.add("HDA ");
                h.info.hex(dev.0, 2);
                h.info.add(":");
                h.info.hex(dev.1, 2);
                h.info.add(".");
                h.info.hex(dev.2, 1);
                if pass == 1 {
                    h.info.add(" any:");
                }
                for tries in 0..4 {
                    if tries > 0 {
                        h.info.add(" R");
                    }
                    h.pci = dev;
                    // 컨트롤러 전용 DMA 영역(AllocateBuffer)이 있으면 그쪽, 아니면 공용 영역
                    let alt = h.maps.host_for(dev.0 as u8, dev.1 as u8, dev.2 as u8);
                    h.dma = if alt != 0 { alt } else { h.dma_shared };
                    h.wb = alt != 0;
                    h.analog_only = if pref == 2 { 2 } else { u8::from(pass == 0) };
                    match h.open_ctrl(t) {
                        Ok(()) => return Ok(h),
                        Err(e) => last = e,
                    }
                    h.stop_ctrl(t);
                    let s = h.info.as_str();
                    if s.contains("no codec") {
                        skip[di] = true;
                    }
                    if s.contains("no analog") || s.contains("no output") || s.contains("no codec") || s.contains("bad bar") {
                        break;
                    }
                    delay_ms(t, 50 * (tries + 1));
                }
            }
        }
        Err((last, h.info))
    }

    /// 다시 열기 (위치가 2 초 넘게 멈췄을 때 — 9.0.23 `hda_select` 로 다시 초기화). 성공하면 true.
    pub fn reopen(&mut self, t: &BspToken) -> bool {
        self.stop_ctrl(t);
        self.info = Info::new();
        self.info.add("HDA reopen");
        self.open_ctrl(t).is_ok()
    }

    /// 출력 장치를 다시 고른다 (9.0.23 `hda_select`, `pref` 0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰).
    /// 컨트롤러·스트림은 그대로 두고 출력 핀만 옮긴다(다시 초기화하면 소리가 안 나고 오래 걸렸음 — 4.0.69).
    /// 성공하면 `Ok`. 못 고르면 이전처럼 자동 출력으로 되돌려 두고 `Err`(HDMI 는 "snd: HDMI unavailable").
    pub fn select(&mut self, t: &BspToken, pref: u8) -> Result<(), Status> {
        for i in 0..self.nused {
            let u = self.upath[i]; // 지금 쓰는 핀·변환기 끄기
            self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0x7_0700);
            self.cmd(t, u32::from(u.cad), u32::from(u.dac), 0x7_0600);
        }
        let mode = if pref == 2 { 2 } else { 1 }; // 3(이어폰)도 아날로그
        let mut dacs = self.resetup(t, mode);
        if dacs == 0 && pref == 0 {
            dacs = self.resetup(t, 0);
        }
        if dacs > 0 {
            self.pref = pref;
            self.hp_tick = 0;
            self.hp_dead = false;
            return Ok(());
        }
        // 못 찾음: 자동(내장 소리 우선)으로 되돌림
        let back = self.resetup(t, 1);
        if back == 0 {
            self.resetup(t, 0);
        }
        self.pref = 0;
        Err(if pref == 2 { "snd: HDMI unavailable" } else { "snd: no output" })
    }

    /// 코덱 전부에서 출력 경로를 다시 세운다. 쓴 출력 핀 수.
    fn resetup(&mut self, t: &BspToken, mode: u8) -> u32 {
        self.nused = 0;
        self.used_cad = -1;
        let mut dacs = 0;
        for cad in 0..15u32 {
            if self.codecs & (1 << cad) != 0 {
                dacs += self.setup_codec(t, cad, mode);
            }
        }
        self.analog_only = mode;
        dacs
    }

    /// 지금 고른 출력 (0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰)
    pub fn pref(&self) -> u8 {
        self.pref
    }

    /// 이 PC 의 HD Audio 에 있는 출력 (스피커·라인·이어폰 아날로그, HDMI·DP) — 셸 "소리 출력 장치" 목록이 없는 줄을 감춘다.
    /// 지금 쓰는 경로는 늘 있다고 보고, 컨트롤러가 둘 이상이면(열지 않은 쪽은 훑지 않음) 둘 다 있을 수 있다고 본다.
    pub fn outputs(&self) -> (bool, bool) {
        let multi = self.ctrls > 1;
        let dig = self.digital();
        let analog = self.outs & 1 != 0 || (self.nused > 0 && !dig) || multi;
        (analog, self.outs & 2 != 0 || dig || multi)
    }

    /// 재생 위치 날값 (위치 버퍼 또는 LPIB, 바이트)
    pub fn raw_pos(&self) -> u32 {
        if self.use_posbuf { self.dma_rd32(POSBUF + self.sd_index * 8) } else { self.r32(self.sd + 0x04) }
    }

    /// 스트림이 돌고(RUN) FIFO 준비(FIFORDY) — 위치만 멈춘 장치 판별
    pub fn running(&self) -> bool {
        self.r32(self.sd) & 2 != 0 && self.r8(self.sd + 3) & 0x20 != 0
    }

    /// 디지털(HDMI·DP) 출력인가 (앰프가 없어 2 배)
    pub fn digital(&self) -> bool {
        self.upath[..self.nused].iter().any(|u| u.dev == 4 || u.dev == 5)
    }

    /// 링 (스테레오 16비트 × [`RING_FRAMES`])
    pub fn ring(&mut self) -> &mut [i16] {
        // SAFETY: DMA 영역의 링 자리 (init 이 길이를 확인), 이 손잡이만 씀.
        unsafe { core::slice::from_raw_parts_mut((self.dma + RING) as *mut i16, RING_FRAMES * 2) }
    }

    /// 링의 프레임 [first, first+count) 를 RAM 으로 (장치가 읽을 수 있게)
    pub fn flush(&self, first: usize, count: usize) {
        cflush(self.dma + RING + first * 4, count * 4);
    }

    /// 헤드폰 꽂힘이면 스피커·라인을 끄고, 디지털 핀 출력 제어값이 0 으로 돌아가 있으면 다시 씀 (약 0.5 초마다 — 9.0.23 `hp_poll`).
    /// 같은 주기에 STATESTS 에 새로 선 코덱 비트가 있으면(나중에 나타난 코덱) 코덱 목록에 넣어 둔다 — 출력 선택을 바꿀 때 훑는다.
    pub fn hp_poll(&mut self, t: &BspToken) {
        self.hp_tick += 1;
        if self.hp_dead || self.hp_tick < 30 || self.used_cad < 0 {
            return;
        }
        self.hp_tick = 0;
        let late = self.r16(0x0E) & 0x7FFF & !self.codecs;
        if late != 0 {
            self.codecs |= late;
            self.w16(0x0E, late);
            let mut l = DLine::new();
            l.add("late codec st ").hex(u64::from(late), 4);
            dlog(&l);
        }
        let mut hp_in = false;
        for i in 0..self.nused {
            let u = self.upath[i];
            if u.dev != 2 || u.pd == 0 {
                continue;
            }
            if u.pd == 2 {
                self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0x7_0900);
            }
            if self.cmd_failed {
                self.hp_dead = true;
                return;
            }
            if self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0xF_0900) >> 31 != 0 {
                hp_in = true;
            }
            if self.cmd_failed {
                self.hp_dead = true;
                return;
            }
        }
        for i in 0..self.nused {
            let u = self.upath[i];
            if u.dev <= 2 {
                continue;
            }
            let cur = self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0xF_0700) & 0xFF;
            if self.cmd_failed {
                self.hp_dead = true;
                return;
            }
            if cur != u32::from(u.ctl) {
                self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0x7_0700 | u32::from(u.ctl));
            }
        }
        for i in 0..self.nused {
            let u = self.upath[i];
            if u.dev > 1 || u.muted == u8::from(hp_in) {
                continue;
            }
            self.upath[i].muted = u8::from(hp_in);
            self.cmd(t, u32::from(u.cad), u32::from(u.pin), 0x7_0700 | if hp_in { 0 } else { u32::from(u.ctl) });
            if self.cmd_failed {
                self.hp_dead = true;
                return;
            }
        }
    }

    /// 끄기 전: 링을 비우고 스트림 멈춤 (9.0.23 `hda_silence`). 완전한 정리는 [`Hda::shutdown`].
    pub fn silence(&mut self) {
        self.ring().fill(0);
        self.flush(0, RING_FRAMES);
        self.w8(self.sd, self.r8(self.sd) & !2); // RUN 끔 (바이트 0 만 — 상태 비트를 안 건드림)
    }
}

/// 핀에서 DAC 까지 경로 (노드, 고른 연결 번호) — 9.0.23 `find_dac`. 경로 길이(0 = 없음).
fn find_dac(w: &[Widget; MAX_NID], first: usize, last: usize, nid: usize, depth: usize, path: &mut [(u8, u8); 8]) -> usize {
    if nid < first || nid > last {
        return 0;
    }
    if w[nid].ty == 0 {
        path[depth] = (nid as u8, 0);
        return depth + 1;
    }
    if depth >= 6 {
        return 0;
    }
    for i in 0..usize::from(w[nid].nconn) {
        let c = usize::from(w[nid].conn[i]);
        if c < first || c > last {
            continue;
        }
        let ty = w[c].ty;
        if ty != 0 && ty != 2 && ty != 3 {
            continue; // DAC, 믹서, 선택기만
        }
        path[depth] = (nid as u8, i as u8);
        let r = find_dac(w, first, last, c, depth + 1, path);
        if r > 0 {
            return r;
        }
    }
    0
}


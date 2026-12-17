// made in Kim.T.W. 수정일 : 2026-12-07
//! USB 오디오 서비스 (UEFI) — 소리 백엔드 둘째(HDA 다음). 부팅 USB 컨트롤러를 IO 코어가 돌리므로 USB 오디오 장치(`io_usb::xhci::UsbAudio`)도
//! IO 코어가 만진다. 메인 코어(셸)는 [`AudioPort`] 로 요청만 넣는다(기다리지 않음 — 시작만 잠깐 기다림).
//!
//! 흐름: 셸 `Writer` 가 자기 링(48 kHz·16비트·스테레오 8192 프레임)에 쓰고 [`AudioPort::write`] 로 이 모듈의 공유 링에 옮긴다
//! (프레임마다 32비트 낱말, 원자 변수 — 두 코어가 같은 메모리를 데이터 경쟁 없이 본다). IO 코어는 공유 링이 바뀌었을 때만 자기 사본에 옮긴 뒤
//! 1 ms 마다 `UsbAudio::service` 로 TD 를 채운다. 재생 위치(`raw_pos`)는 원자 변수로 셸에 돌려준다.
//! 설계: `docs\사운드_USB오디오_20261128.md` §4, 셸 연결: `docs\사운드_백엔드_셸연결_20261129.md`.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use io_usb::xhci::{UsbAudio, Xhci};

/// 링 프레임 수(셸 `audio::RING_FRAMES` 와 같다)
pub const RING_FRAMES: usize = 8192;
/// IO 코어가 `service` 를 부르는 간격(µs) — 링 깊이(20 ms)보다 훨씬 짧게
const SERVICE_US: u64 = 1_000;
/// 링에 미리 올려 둘 소리(µs)와 완료 알림 간격(µs). 디스크를 읽는 동안(IO 코어가 `service` 를 못 부름) 비지 않게 기본 8 ms 보다 늘렸다.
/// 셸 `Writer` 목표 지연(≈33 ms)보다 작다.
const DEPTH_US: u32 = 20_000;
const IOC_US: u32 = 2_000;

/// 상태: 장치 없음 / 붙어 있고 멈춤 / 시작 중 / 재생 중 / 시작·다시 열기 실패
const ST_NONE: u8 = 0;
const ST_IDLE: u8 = 1;
const ST_STARTING: u8 = 2;
const ST_RUNNING: u8 = 3;
const ST_FAILED: u8 = 4;

static STATE: AtomicU8 = AtomicU8::new(ST_NONE);
/// 셸 → IO 코어: 요청(한 번 처리하고 지움)
static START_REQ: AtomicBool = AtomicBool::new(false);
static STOP_REQ: AtomicBool = AtomicBool::new(false);
static REOPEN_REQ: AtomicBool = AtomicBool::new(false);
/// IO 코어 → 셸: 재생 위치(바이트, 링 안)
static POS: AtomicU32 = AtomicU32::new(0);
/// 장치 정보: 상위 16비트 vendor·하위 16비트 product, 장치 쪽 표본율(0 = 모름), 48 kHz·16비트·2채널 그대로인가
static IDS: AtomicU32 = AtomicU32::new(0);
static RATE: AtomicU32 = AtomicU32::new(0);
static EXACT: AtomicBool = AtomicBool::new(false);
/// 되살린 횟수(끝점 복구)
static RECOVERIES: AtomicU32 = AtomicU32::new(0);
/// 공유 링 — 프레임 하나 = 왼쪽(하위 16비트)·오른쪽(상위 16비트). 셸이 쓰고(`write`) IO 코어가 읽는다.
static RING: [AtomicU32; RING_FRAMES] = [const { AtomicU32::new(0) }; RING_FRAMES];
/// 공유 링이 바뀔 때마다 하나씩 늘어난다(셸이 쓴 뒤 Release, IO 코어가 Acquire 로 봄)
static GEN: AtomicU32 = AtomicU32::new(0);
/// 셸이 마지막으로 살아 있다고 알린 때(TSC). 오래 없으면 IO 코어가 사본 링을 0 으로 비운다 — 셸이 멈춰도 마지막 170 ms 가 되풀이되지 않게
/// (HDA 의 `hda_watch` 와 같은 안전 동작, 기준 ≈167 ms)
static BEAT: AtomicU64 = AtomicU64::new(0);
/// 살아 있다고 보는 최대 간격(µs)
const STALE_US: u64 = 167_000;

/// 셸(메인 코어)이 쓰는 손잡이. [`crate::Storage::audio_port`] 가 USB 오디오가 붙었을 때 하나 준다.
#[derive(Clone, Copy)]
pub struct AudioPort(());

impl AudioPort {
    pub(crate) fn new() -> Self {
        Self(())
    }

    /// 재생을 시작한다(표본율·대체 설정 협상 + 끝점 켜기, IO 코어가 함). 최대 `wait_us` 기다려 돌고 있으면 `true`.
    /// 못 기다리면 정지 요청을 걸고 `false`(IO 코어가 뒤늦게 시작해도 곧 멈춘다).
    pub fn start(&self, clk: &crate::Clock, wait_us: u64) -> bool {
        self.beat();
        STATE.store(ST_STARTING, Ordering::Release);
        START_REQ.store(true, Ordering::Release);
        let ok = crate::wait_until(clk, wait_us, || STATE.load(Ordering::Acquire) != ST_STARTING) && self.running();
        if !ok {
            START_REQ.store(false, Ordering::Release);
            STOP_REQ.store(true, Ordering::Release);
        }
        ok
    }

    /// "셸이 살아 있다" 표시 — 프레임마다(쓰기 전) 부른다. 0.17 초 넘게 없으면 IO 코어가 소리를 0 으로 바꾼다.
    pub fn beat(&self) {
        BEAT.store(hal::time::tsc(), Ordering::Relaxed);
    }

    /// 재생을 멈춘다(요청만 — IO 코어가 처리).
    pub fn stop(&self) {
        STOP_REQ.store(true, Ordering::Release);
    }

    /// 다시 열기 요청(위치가 멈췄을 때 — 셸 `Writer` 가 부름). 처리는 IO 코어가 비동기로 하므로 늘 `true`.
    pub fn reopen(&self) -> bool {
        REOPEN_REQ.store(true, Ordering::Release);
        true
    }

    /// 돌고 있는가(시작에 성공했고 아직 고장·정지가 아님)
    pub fn running(&self) -> bool {
        STATE.load(Ordering::Acquire) == ST_RUNNING
    }

    /// 재생 위치(바이트) — HDA LPIB 와 같은 뜻
    pub fn raw_pos(&self) -> u32 {
        POS.load(Ordering::Acquire)
    }

    /// 셸 링 `ring`(프레임 × 2 개의 i16)의 프레임 `[first, first + count)` 를 공유 링에 옮긴다.
    pub fn write(&self, ring: &[i16], first: usize, count: usize) {
        let frames = (ring.len() / 2).min(RING_FRAMES);
        if frames == 0 {
            return;
        }
        for k in 0..count.min(frames) {
            let f = (first + k) % frames;
            let w = u32::from(ring[f * 2] as u16) | (u32::from(ring[f * 2 + 1] as u16) << 16);
            RING[f].store(w, Ordering::Relaxed);
        }
        GEN.fetch_add(1, Ordering::Release);
        self.beat();
    }

    /// 장치 (vendor, product, 장치 표본율 Hz, 48 kHz·16비트·2채널 그대로인가)
    pub fn info(&self) -> (u16, u16, u32, bool) {
        let ids = IDS.load(Ordering::Relaxed);
        ((ids >> 16) as u16, ids as u16, RATE.load(Ordering::Relaxed), EXACT.load(Ordering::Relaxed))
    }
}

/// IO 코어 쪽: 장치와 자기 링 사본(셸 링과 같은 모양, IO 코어만 만진다).
pub(crate) struct AudioCore {
    dev: UsbAudio,
    mirror: &'static mut [i16],
    seen: u32,
    next: u64,
    tick: u64,
    stale: u64,
    /// 셸이 멈춘 것으로 보고 사본을 비워 둔 상태
    quiet: bool,
}

impl AudioCore {
    /// `mirror` 는 `RING_FRAMES × 2` 개의 i16. `ticks_per_us` 는 TSC 눈금.
    pub(crate) fn new(dev: UsbAudio, mirror: &'static mut [i16], ticks_per_us: u64) -> Self {
        let (v, p) = dev.vendor_product();
        IDS.store((u32::from(v) << 16) | u32::from(p), Ordering::Relaxed);
        RATE.store(dev.pcm().rate, Ordering::Relaxed);
        EXACT.store(dev.exact(), Ordering::Relaxed);
        POS.store(0, Ordering::Relaxed);
        STATE.store(ST_IDLE, Ordering::Release);
        let tpu = ticks_per_us.max(1);
        Self { dev, mirror, seen: 0, next: 0, tick: tpu * SERVICE_US, stale: tpu * STALE_US, quiet: false }
    }

    fn sync(&mut self) {
        let g = GEN.load(Ordering::Acquire);
        if g == self.seen {
            return;
        }
        self.seen = g;
        for (f, w) in RING.iter().enumerate() {
            let v = w.load(Ordering::Relaxed);
            self.mirror[f * 2] = v as u16 as i16;
            self.mirror[f * 2 + 1] = (v >> 16) as u16 as i16;
        }
    }

    /// IO 루프가 반복마다 부른다. 요청 처리 + 1 ms 마다 `service`. 기다리지 않는다(요청이 없으면 몇 번의 원자 읽기뿐).
    pub(crate) fn step(&mut self, x: &mut Xhci, now: u64) {
        if STOP_REQ.swap(false, Ordering::AcqRel) {
            self.dev.stop(x);
            STATE.store(ST_IDLE, Ordering::Release);
        }
        if START_REQ.swap(false, Ordering::AcqRel) && STATE.load(Ordering::Acquire) != ST_RUNNING {
            self.dev.set_queue_us(DEPTH_US, IOC_US);
            self.seen = GEN.load(Ordering::Acquire).wrapping_sub(1); // 다음 sync 가 반드시 옮기게
            self.quiet = false;
            self.sync();
            let ok = self.dev.start(x).is_ok();
            RATE.store(self.dev.pcm().rate, Ordering::Relaxed);
            POS.store(0, Ordering::Relaxed);
            self.next = now;
            STATE.store(if ok { ST_RUNNING } else { ST_FAILED }, Ordering::Release);
        }
        if REOPEN_REQ.swap(false, Ordering::AcqRel) && STATE.load(Ordering::Acquire) != ST_IDLE {
            let ok = self.dev.reopen(x);
            POS.store(0, Ordering::Relaxed);
            self.next = now;
            STATE.store(if ok { ST_RUNNING } else { ST_FAILED }, Ordering::Release);
        }
        if STATE.load(Ordering::Relaxed) == ST_RUNNING && now >= self.next {
            self.next = now + self.tick;
            if now.wrapping_sub(BEAT.load(Ordering::Relaxed)) > self.stale {
                // 셸이 멈췄다: 지난 소리가 되풀이되지 않게 사본을 0 으로(한 번)
                if !self.quiet {
                    self.mirror.fill(0);
                    self.quiet = true;
                }
            } else {
                if self.quiet {
                    self.quiet = false;
                    self.seen = GEN.load(Ordering::Acquire).wrapping_sub(1); // 돌아오면 공유 링을 다시 옮김
                }
                self.sync();
            }
            self.dev.service(x, self.mirror);
            POS.store(self.dev.raw_pos(), Ordering::Release);
            RECOVERIES.store(self.dev.recoveries, Ordering::Relaxed);
        }
    }

    /// 끝낼 때(컨트롤러를 돌려주기 전): 스트림을 멈추고 상태를 비운다.
    pub(crate) fn shutdown(&mut self, x: &mut Xhci) {
        self.dev.stop(x);
        STATE.store(ST_NONE, Ordering::Release);
    }

    /// 장치 버퍼를 돌려준다(컨트롤러를 멈춘 뒤가 아니라 그 전에 — 다른 장치와 같이).
    pub(crate) fn free(self, t: &hal::BspToken) {
        STATE.store(ST_NONE, Ordering::Release);
        self.dev.free(t);
    }
}

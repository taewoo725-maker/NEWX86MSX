// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 오디오 서비스 (UEFI) — 소리 백엔드 둘째(HDA 다음). 부팅 USB 컨트롤러를 IO 코어가 돌리므로 USB 오디오 장치(`io_usb::xhci::UsbAudio`)도
//! IO 코어가 만진다. 메인 코어(셸)는 [`AudioPort`] 로 요청만 넣는다(기다리지 않음 — 시작만 잠깐 기다림).
//!
//! 흐름: 셸 `Writer` 가 자기 링(48 kHz·16비트·스테레오 8192 프레임)에 쓰고 [`AudioPort::write`] 로 이 모듈의 공유 링에 옮긴다
//! (프레임마다 32비트 낱말, 원자 변수 — 두 코어가 같은 메모리를 데이터 경쟁 없이 본다). IO 코어는 공유 링이 바뀌었을 때만 자기 사본에 옮긴 뒤
//! 1 ms 마다 `UsbAudio::service` 로 TD 를 채운다. 재생 위치(`raw_pos`)는 원자 변수로 셸에 돌려준다.
//! 설계: `docs\사운드_USB오디오_20261128.md` §4, 셸 연결: `docs\사운드_백엔드_셸연결_20261129.md`.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use io_usb::xhci::{AudioSlot, Xhci};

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
/// 블록(`DRV\SOUND\USBAUDIO`) 계획으로 켠 장치인가 · 블록 시작 순서가 실패해 내장으로 돌아간 횟수 · 보낸 TD 수 · 언더런 수 (PC 기억 "됨/안 됨" 근거)
static VIA_BLOCK: AtomicBool = AtomicBool::new(false);
static BLK_START_FAIL: AtomicU32 = AtomicU32::new(0);
static TDS: AtomicU32 = AtomicU32::new(0);
static UNDERRUNS: AtomicU32 = AtomicU32::new(0);
/// 시험판 10 초 줄: 넣은 TD 수 · 놓친 간격 · 전송 오류 수 · 마지막 오류 코드 · IO 코어가 본 소리의 가장 큰 크기(읽으면 0 으로)
static SENT: AtomicU32 = AtomicU32::new(0);
static MISSED: AtomicU32 = AtomicU32::new(0);
static ERRORS: AtomicU32 = AtomicU32::new(0);
static LAST_ERR: AtomicU8 = AtomicU8::new(0);
static PEAK: AtomicU32 = AtomicU32::new(0);
/// TD 버퍼에 실제로 넣은 소리의 가장 큰 크기 (읽으면 0 으로) — 공유 링(`PEAK`)과 견주어 "IO 코어 안에서 사라짐"을 가른다
static TD_PEAK: AtomicU32 = AtomicU32::new(0);
/// 공유 링 — 프레임 하나 = 왼쪽(하위 16비트)·오른쪽(상위 16비트). 셸이 쓰고(`write`) IO 코어가 읽는다.
static RING: [AtomicU32; RING_FRAMES] = [const { AtomicU32::new(0) }; RING_FRAMES];
/// 공유 링이 바뀔 때마다 하나씩 늘어난다(셸이 쓴 뒤 Release, IO 코어가 Acquire 로 봄)
static GEN: AtomicU32 = AtomicU32::new(0);
/// 셸이 마지막으로 살아 있다고 알린 때(TSC). 오래 없으면 IO 코어가 사본 링을 0 으로 비운다 — 셸이 멈춰도 마지막 170 ms 가 되풀이되지 않게
/// (HDA 의 `hda_watch` 와 같은 안전 동작, 기준 ≈167 ms)
static BEAT: AtomicU64 = AtomicU64::new(0);
/// 살아 있다고 보는 최대 간격(µs)
const STALE_US: u64 = 167_000;
/// 장치가 붙어 있나 (IO 코어가 붙임·빠짐 때 적음 — `STATE` 는 시작 실패 때도 0 이 아니라 따로 둠)
static ATTACHED: AtomicBool = AtomicBool::new(false);
/// 장치가 붙을 때마다 하나씩 늘어난다 (셸이 "다른 장치가 새로 꽂힘"을 알아채 다시 시작을 걸 수 있게)
static ATTACH_GEN: AtomicU32 = AtomicU32::new(0);
/// 장치가 알려 준 제품 이름 (ASCII, `ATTACH_GEN` 을 올리기 전에 적음)
static NAME: [AtomicU8; io_usb::xhci::AUDIO_NAME_MAX] = [const { AtomicU8::new(0) }; io_usb::xhci::AUDIO_NAME_MAX];
static NAME_LEN: AtomicU8 = AtomicU8::new(0);

/// 셸(메인 코어)이 쓰는 손잡이. [`crate::Storage::audio_port`] 가 USB 오디오가 붙었을 때 하나 준다.
#[derive(Clone, Copy)]
pub struct AudioPort(());

impl AudioPort {
    pub(crate) fn new() -> Self {
        Self(())
    }

    /// USB 오디오 장치가 지금 붙어 있나 (IO 코어가 알린 상태)
    pub(crate) fn attached() -> bool {
        ATTACHED.load(Ordering::Acquire)
    }

    /// 장치가 지금 붙어 있나 (셸이 출력 장치 목록·자동 전환에 씀, 원자 읽기 하나)
    pub fn present(&self) -> bool {
        Self::attached()
    }

    /// 장치가 붙은 차례 번호 — 바뀌면 새로 꽂힌 것(같은 장치를 다시 꽂아도 바뀜)
    pub fn attach_gen(&self) -> u32 {
        ATTACH_GEN.load(Ordering::Acquire)
    }

    /// 장치가 알려 준 제품 이름을 `out` 에 (ASCII). 쓴 바이트 수 — 0 이면 이름 없음(부르는 쪽이 `USB VVVV:PPPP` 로)
    pub fn name(&self, out: &mut [u8]) -> usize {
        let n = usize::from(NAME_LEN.load(Ordering::Acquire)).min(NAME.len()).min(out.len());
        for (o, c) in out[..n].iter_mut().zip(NAME.iter()) {
            *o = c.load(Ordering::Relaxed);
        }
        n
    }

    /// 재생 시작을 **요청만** 한다 (기다리지 않음 — 협상은 IO 코어가 하고, 끝나면 [`Self::running`] 이 참, 못 하면 [`Self::failed`]).
    /// 실행 중 전환(HDA ↔ USB)이 쓴다: 메인 코어가 USB 제어 전송을 기다리지 않게.
    pub fn request_start(&self) {
        self.beat();
        STATE.store(ST_STARTING, Ordering::Release);
        START_REQ.store(true, Ordering::Release);
    }

    /// 시작 요청을 IO 코어가 아직 처리하는 중
    pub fn starting(&self) -> bool {
        STATE.load(Ordering::Acquire) == ST_STARTING
    }

    /// 시작·다시 열기가 실패한 상태
    pub fn failed(&self) -> bool {
        STATE.load(Ordering::Acquire) == ST_FAILED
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
        // 시각이 아니라 센 값 — 코어마다 TSC 가 다를 수 있어 IO 코어가 자기 시계로만 잰다 (`usb_host::isoch::Liveness`)
        BEAT.fetch_add(1, Ordering::Relaxed);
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

    /// (블록 계획으로 켰나, 블록 시작 실패 횟수, 보낸 TD 수, 언더런 수, 끝점 되살림 수)
    pub fn block_stats(&self) -> (bool, u32, u32, u32, u32) {
        (VIA_BLOCK.load(Ordering::Relaxed), BLK_START_FAIL.load(Ordering::Relaxed), TDS.load(Ordering::Relaxed), UNDERRUNS.load(Ordering::Relaxed), RECOVERIES.load(Ordering::Relaxed))
    }

    /// 시험판 10 초 줄: 상태 낱말과 TD 계수. `peak` 는 지난번 부른 뒤 IO 코어 사본에 들어온 소리의 가장 큰 크기(0 이면 0 만 보냄).
    pub fn out_diag(&self) -> OutDiag {
        let state = match STATE.load(Ordering::Acquire) {
            ST_NONE => "none",
            ST_IDLE => "idle",
            ST_STARTING => "starting",
            ST_RUNNING => "running",
            _ => "failed",
        };
        OutDiag {
            state,
            sent: SENT.load(Ordering::Relaxed),
            done: TDS.load(Ordering::Relaxed),
            missed: MISSED.load(Ordering::Relaxed),
            errors: ERRORS.load(Ordering::Relaxed),
            last_err: LAST_ERR.load(Ordering::Relaxed),
            underruns: UNDERRUNS.load(Ordering::Relaxed),
            recoveries: RECOVERIES.load(Ordering::Relaxed),
            peak: PEAK.swap(0, Ordering::Relaxed) as u16,
            td_peak: TD_PEAK.swap(0, Ordering::Relaxed) as u16,
        }
    }

    /// 장치 (vendor, product, 장치 표본율 Hz, 48 kHz·16비트·2채널 그대로인가)
    pub fn info(&self) -> (u16, u16, u32, bool) {
        let ids = IDS.load(Ordering::Relaxed);
        ((ids >> 16) as u16, ids as u16, RATE.load(Ordering::Relaxed), EXACT.load(Ordering::Relaxed))
    }
}

/// [`AudioPort::out_diag`] 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutDiag {
    pub state: &'static str,
    pub sent: u32,
    pub done: u32,
    pub missed: u32,
    pub errors: u32,
    pub last_err: u8,
    pub underruns: u32,
    pub recoveries: u32,
    /// 공유 링(셸이 쓴 것)의 가장 큰 크기 · TD 버퍼에 넣은 것의 가장 큰 크기
    pub peak: u16,
    pub td_peak: u16,
}

/// IO 코어 쪽: 장치와 자기 링 사본(셸 링과 같은 모양, IO 코어만 만진다).
pub(crate) struct AudioCore {
    /// 붙어 있는 장치(`slot.dev`) 또는 뒤에 꽂힐 장치를 위한 빈 버퍼(`slot.spare`)
    slot: AudioSlot,
    /// 장치가 붙어 있다고 알려 둔 상태 (붙임·빠짐 전환을 `step` 이 알아챈다)
    known: bool,
    /// 빠질 때 돌고 있었다 → 다시 꽂히면 저절로 이어서 켠다
    resume: bool,
    mirror: &'static mut [i16],
    seen: u32,
    next: u64,
    tick: u64,
    stale: u64,
    /// 셸 "살아 있다" 셈을 이 코어 시계로 잼
    live: usb_host::isoch::Liveness,
    /// 셸이 멈춘 것으로 보고 사본을 비워 둔 상태
    quiet: bool,
}

impl AudioCore {
    /// `mirror` 는 `RING_FRAMES × 2` 개의 i16. `ticks_per_us` 는 TSC 눈금. `slot` 에 장치가 없어도(빈 버퍼만) 만든다 — 뒤에 꽂힐 때를 위해.
    pub(crate) fn new(slot: AudioSlot, mirror: &'static mut [i16], ticks_per_us: u64) -> Self {
        let tpu = ticks_per_us.max(1);
        POS.store(0, Ordering::Relaxed);
        let mut s = Self { slot, known: false, resume: false, mirror, seen: 0, next: 0, tick: tpu * SERVICE_US, stale: tpu * STALE_US, quiet: false, live: usb_host::isoch::Liveness::default() };
        s.publish();
        s
    }

    /// 이 코어가 도는 장치가 있나
    pub(crate) fn attached(&self) -> bool {
        self.slot.dev.is_some()
    }

    /// 훅: 오디오 자리 (새로 꽂힌 장치를 붙이는 쪽 [`io_usb::xhci::Takers`] 에 넘긴다)
    pub(crate) fn slot_mut(&mut self) -> &mut AudioSlot {
        &mut self.slot
    }

    /// 장치 정보를 공유 변수에 적는다 (붙었을 때·처음)
    fn publish(&mut self) {
        match self.slot.dev.as_ref() {
            Some(dev) => {
                let (v, p) = dev.vendor_product();
                let name = dev.name();
                for (c, &x) in NAME.iter().zip(name) {
                    c.store(x, Ordering::Relaxed);
                }
                NAME_LEN.store(name.len().min(NAME.len()) as u8, Ordering::Relaxed);
                IDS.store((u32::from(v) << 16) | u32::from(p), Ordering::Relaxed);
                RATE.store(dev.pcm().rate, Ordering::Relaxed);
                EXACT.store(dev.exact(), Ordering::Relaxed);
                VIA_BLOCK.store(dev.via_block(), Ordering::Relaxed);
                STATE.store(ST_IDLE, Ordering::Release);
                ATTACH_GEN.fetch_add(1, Ordering::Release);
                ATTACHED.store(true, Ordering::Release);
                self.known = true;
            }
            None => {
                ATTACHED.store(false, Ordering::Release);
                STATE.store(ST_NONE, Ordering::Release);
                self.known = false;
            }
        }
    }

    /// 장치가 빠졌다 ([`io_usb::xhci::Xhci::watch_audio`] 가 슬롯·버퍼를 이미 정리함): 상태를 비우고 사본 링을 0 으로 — 남는 소리·늘어난 표본이 없게.
    pub(crate) fn on_detached(&mut self, was_running: bool) {
        self.resume = was_running || self.resume;
        self.mirror.fill(0);
        self.quiet = true;
        POS.store(0, Ordering::Relaxed);
        START_REQ.store(false, Ordering::Release);
        STOP_REQ.store(false, Ordering::Release);
        REOPEN_REQ.store(false, Ordering::Release);
        self.publish();
    }

    fn sync(&mut self) {
        let g = GEN.load(Ordering::Acquire);
        if g == self.seen {
            return;
        }
        self.seen = g;
        let mut peak = 0u16;
        for (f, w) in RING.iter().enumerate() {
            let v = w.load(Ordering::Relaxed);
            let (l, r) = (v as u16 as i16, (v >> 16) as u16 as i16);
            self.mirror[f * 2] = l;
            self.mirror[f * 2 + 1] = r;
            peak = peak.max(l.unsigned_abs()).max(r.unsigned_abs());
        }
        PEAK.fetch_max(u32::from(peak), Ordering::Relaxed);
    }

    /// IO 루프가 반복마다 부른다. 요청 처리 + 1 ms 마다 `service`. 기다리지 않는다(요청이 없으면 몇 번의 원자 읽기뿐).
    /// 장치가 없으면 시작 요청은 곧바로 실패로 답한다(셸이 3 초 기다리지 않게). 뒤에 꽂힌 장치는 여기서 알아채 상태를 알리고,
    /// 빠질 때 돌고 있었으면 저절로 이어서 켠다.
    pub(crate) fn step(&mut self, x: &mut Xhci, now: u64) {
        if self.slot.dev.is_none() {
            if START_REQ.swap(false, Ordering::AcqRel) {
                STATE.store(ST_FAILED, Ordering::Release);
            }
            STOP_REQ.store(false, Ordering::Relaxed);
            REOPEN_REQ.store(false, Ordering::Relaxed);
            return;
        }
        if !self.known {
            // 뒤에 꽂힌 장치: 정보를 알리고, 빠질 때 돌고 있었으면(또는 셸이 시작을 걸어 뒀으면) 이어서 켠다
            self.publish();
            if self.resume {
                self.resume = false;
                START_REQ.store(true, Ordering::Release);
            }
        }
        if STOP_REQ.swap(false, Ordering::AcqRel) {
            if let Some(d) = self.slot.dev.as_mut() {
                d.stop(x);
            }
            STATE.store(ST_IDLE, Ordering::Release);
        }
        if START_REQ.swap(false, Ordering::AcqRel) && STATE.load(Ordering::Acquire) != ST_RUNNING {
            if let Some(d) = self.slot.dev.as_mut() {
                d.set_queue_us(DEPTH_US, IOC_US);
            }
            self.seen = GEN.load(Ordering::Acquire).wrapping_sub(1); // 다음 sync 가 반드시 옮기게
            self.quiet = false;
            self.sync();
            let (ok, rate) = self.slot.dev.as_mut().map_or((false, 0), |d| (d.start(x).is_ok(), d.pcm().rate));
            RATE.store(rate, Ordering::Relaxed);
            POS.store(0, Ordering::Relaxed);
            self.next = now;
            self.live.reset(BEAT.load(Ordering::Relaxed), now);
            STATE.store(if ok { ST_RUNNING } else { ST_FAILED }, Ordering::Release);
        }
        if REOPEN_REQ.swap(false, Ordering::AcqRel) && STATE.load(Ordering::Acquire) != ST_IDLE {
            let ok = self.slot.dev.as_mut().is_some_and(|d| d.reopen(x));
            POS.store(0, Ordering::Relaxed);
            self.next = now;
            self.live.reset(BEAT.load(Ordering::Relaxed), now);
            STATE.store(if ok { ST_RUNNING } else { ST_FAILED }, Ordering::Release);
        }
        if STATE.load(Ordering::Relaxed) == ST_RUNNING && now >= self.next {
            self.next = now + self.tick;
            if !self.live.alive(BEAT.load(Ordering::Relaxed), now, self.stale) {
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
            let Some(dev) = self.slot.dev.as_mut() else { return };
            dev.service(x, self.mirror);
            POS.store(dev.raw_pos(), Ordering::Release);
            RECOVERIES.store(dev.recoveries, Ordering::Relaxed);
            BLK_START_FAIL.store(dev.blk_start_fail, Ordering::Relaxed);
            let st = dev.stats();
            TDS.store(st.tds as u32, Ordering::Relaxed);
            UNDERRUNS.store(st.underruns, Ordering::Relaxed);
            SENT.store(st.sent as u32, Ordering::Relaxed);
            MISSED.store(st.missed, Ordering::Relaxed);
            ERRORS.store(st.errors, Ordering::Relaxed);
            LAST_ERR.store(st.last_error, Ordering::Relaxed);
            TD_PEAK.fetch_max(u32::from(dev.take_td_peak()), Ordering::Relaxed);
        }
    }

    /// 끝낼 때(컨트롤러를 돌려주기 전): 스트림을 멈추고 상태를 비운다.
    pub(crate) fn shutdown(&mut self, x: &mut Xhci) {
        if let Some(d) = self.slot.dev.as_mut() {
            d.stop(x);
        }
        ATTACHED.store(false, Ordering::Release);
        STATE.store(ST_NONE, Ordering::Release);
    }

    /// 장치 버퍼를 돌려준다(컨트롤러를 멈춘 뒤가 아니라 그 전에 — 다른 장치와 같이).
    pub(crate) fn free(self, t: &hal::BspToken) {
        ATTACHED.store(false, Ordering::Release);
        STATE.store(ST_NONE, Ordering::Release);
        self.slot.free(t);
    }
}

/// USB 오디오 블록 묶음을 건다 (`DRV\SOUND\USBAUDIO` — 셸이 부팅 때 USB 를 넘겨받기 전에 한 번). 안 걸면 내장 해석만 쓴다.
///
/// # Safety
/// 메인 코어에서, `Storage::start*`(USB 열거)가 시작되기 전에, IO 코어가 돌기 전에만 불러야 한다.
#[allow(unsafe_code)]
pub unsafe fn set_usb_sound_hook(h: Option<&'static dyn drvabi::usbsound::UsbSoundHook>) {
    // SAFETY: 부르는 쪽의 약속
    unsafe { io_usb::audioblk::set_hook(h) };
}

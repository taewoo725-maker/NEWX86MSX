// made in Kim.T.W. 수정일 : 2026-12-08
//! USB 카메라 — 받기와 RGB 로 바꾸기는 IO 코어, 메인은 다 만든 한 장만 읽는다([`camera`]).
//! 메인이 [`camera::want`](카메라 창)나 [`camera::want_msx`](MSX 의 영상 기능)로 켜 달라고 할 때만 카메라가 돈다.
//!
//! 장 넘기기: 칸 셋. IO 코어는 "가장 새 것"도 "메인이 읽는 것"도 아닌 칸에 쓰므로 서로 기다리지 않는다.

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use io_usb::xhci::{UsbCamera, Xhci};
use usb_host::uvc::{self, Look};

/// 한 장의 점 수
pub const PIXELS: usize = uvc::WIDTH * uvc::HEIGHT;
const BUFS: usize = 3;
/// 메모리 크기(바이트): 모으는 자리 + 만든 장 셋
pub(crate) const WORK_BYTES: usize = uvc::FRAME_BYTES;
pub(crate) const OUT_BYTES: usize = PIXELS * 4 * BUFS;

static PRESENT: AtomicBool = AtomicBool::new(false);
static WANT: AtomicBool = AtomicBool::new(false);
static WANT_MSX: AtomicBool = AtomicBool::new(false);
static STATE: AtomicU8 = AtomicU8::new(0);
static LOOK: AtomicU32 = AtomicU32::new(0);
static SEQ: AtomicU32 = AtomicU32::new(0);
static FPS: AtomicU32 = AtomicU32::new(0);
static FRONT: AtomicUsize = AtomicUsize::new(0);
static HELD: AtomicUsize = AtomicUsize::new(BUFS);
static OUT: AtomicPtr<u32> = AtomicPtr::new(core::ptr::null_mut());

/// 메인(껍데기) 쪽 손잡이
pub mod camera {
    use super::*;

    /// 카메라 상태
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum State {
        Off,
        On,
        /// 켜지 못했다 (껐다 켜면 다시 해 본다)
        Failed,
    }

    /// 쓸 수 있는 카메라가 있는가
    pub fn present() -> bool {
        PRESENT.load(Ordering::Acquire)
    }

    /// 켜기·끄기 (실제로는 IO 코어가 곧 한다)
    pub fn want(on: bool) {
        WANT.store(on, Ordering::Release);
    }

    /// MSX 가 영상을 부르는 동안 (`SET VIDEO`·디지타이즈)
    pub fn want_msx(on: bool) {
        WANT_MSX.store(on, Ordering::Release);
    }

    pub fn state() -> State {
        match STATE.load(Ordering::Acquire) {
            1 => State::On,
            2 => State::Failed,
            _ => State::Off,
        }
    }

    pub fn set_look(l: Look) {
        let v = u32::from(l.mirror) | (u32::from(l.bright as u8) << 8) | (u32::from(l.contrast as u8) << 16);
        LOOK.store(v, Ordering::Release);
    }

    /// 새 장이 올 때마다 는다
    pub fn seq() -> u32 {
        SEQ.load(Ordering::Acquire)
    }

    /// 지난 1 초에 온 장 수
    pub fn fps() -> u32 {
        FPS.load(Ordering::Acquire)
    }

    /// 가장 새 장(`0x00RRGGBB`, 320 x 240)을 `f` 에 넘긴다. 아직 없으면 `false`.
    pub fn read(f: impl FnOnce(&[u32])) -> bool {
        let base = OUT.load(Ordering::Acquire);
        if base.is_null() || SEQ.load(Ordering::Acquire) == 0 {
            return false;
        }
        let mut i = FRONT.load(Ordering::SeqCst);
        loop {
            HELD.store(i, Ordering::SeqCst);
            let now = FRONT.load(Ordering::SeqCst);
            if now == i {
                break;
            }
            i = now;
        }
        // SAFETY: `OUT` 은 PIXELS × BUFS 칸이고 돌려주지 않는다. IO 코어는 `HELD` 로 표시한 칸에 쓰지 않는다.
        f(unsafe { core::slice::from_raw_parts(base.add(i * PIXELS), PIXELS) });
        HELD.store(BUFS, Ordering::SeqCst);
        true
    }
}

fn look() -> Look {
    let v = LOOK.load(Ordering::Acquire);
    Look { mirror: v & 1 != 0, bright: (v >> 8) as u8 as i8, contrast: (v >> 16) as u8 as i8 }
}

/// IO 코어 쪽
pub(crate) struct CameraCore {
    dev: UsbCamera,
    /// 패킷을 모으는 자리 (IO 코어만)
    work: &'static mut [u8],
    ticks_per_us: u64,
    /// 다음에 장 수를 셀 때(TSC)와 그때까지의 장 수
    next_sec: u64,
    counted: u32,
}

impl CameraCore {
    /// `work` = [`WORK_BYTES`], `out` = [`OUT_BYTES`] / 4 칸 (둘 다 돌려주지 않는 메모리)
    pub(crate) fn new(dev: UsbCamera, work: &'static mut [u8], out: &'static mut [u32], ticks_per_us: u64) -> Self {
        OUT.store(out.as_mut_ptr(), Ordering::Release);
        PRESENT.store(true, Ordering::Release);
        Self {
            dev,
            work,
            ticks_per_us,
            next_sec: 0,
            counted: 0,
        }
    }

    /// IO 코어의 보통 차례: 켜고 끄기 + 받기
    pub(crate) fn step(&mut self, x: &mut Xhci, now: u64) {
        let want = WANT.load(Ordering::Acquire) || WANT_MSX.load(Ordering::Acquire);
        if want && !self.dev.running() && STATE.load(Ordering::Relaxed) != 2 {
            SEQ.store(0, Ordering::Release);
            FPS.store(0, Ordering::Release);
            let r = self.dev.start(x);
            STATE.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release);
            (self.counted, self.next_sec) = (0, now + self.ticks_per_us.saturating_mul(1_000_000));
        } else if !want && STATE.load(Ordering::Relaxed) != 0 {
            self.dev.stop(x);
            STATE.store(0, Ordering::Release);
        }
        if !self.dev.running() {
            return;
        }
        self.service(x);
        if now >= self.next_sec {
            self.next_sec = now + self.ticks_per_us.saturating_mul(1_000_000);
            let s = self.dev.stats();
            FPS.store(s.frames.wrapping_sub(self.counted), Ordering::Release);
            self.counted = s.frames;
        }
    }

    /// 도착한 것만 처리한다 (다른 긴 전송을 기다리는 틈에서도 부른다 — 켜고 끄지 않음)
    pub(crate) fn service(&mut self, x: &mut Xhci) {
        let look = look();
        self.dev.service(x, self.work, &mut |yuy2| {
            let base = OUT.load(Ordering::Acquire);
            let (front, held) = (FRONT.load(Ordering::SeqCst), HELD.load(Ordering::SeqCst));
            let Some(i) = (0..BUFS).find(|&i| i != front && i != held) else { return };
            if base.is_null() {
                return;
            }
            // SAFETY: `i` < BUFS 이고 메인이 읽는 칸(`held`)도 가장 새 칸(`front`)도 아니다. 쓰는 쪽은 IO 코어 하나.
            let out = unsafe { core::slice::from_raw_parts_mut(base.add(i * PIXELS), PIXELS) };
            uvc::to_rgb(yuy2, look, &mut |at, v| out[at] = v);
            FRONT.store(i, Ordering::SeqCst);
            SEQ.fetch_add(1, Ordering::AcqRel);
        });
    }

    /// 컨트롤러를 돌려주기 전에
    pub(crate) fn shutdown(&mut self, x: &mut Xhci) {
        self.dev.stop(x);
        STATE.store(0, Ordering::Release);
        PRESENT.store(false, Ordering::Release);
    }

    pub(crate) fn into_dev(self) -> UsbCamera {
        PRESENT.store(false, Ordering::Release);
        self.dev
    }
}

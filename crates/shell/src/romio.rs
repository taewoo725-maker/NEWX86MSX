// made in Kim.T.W. 수정일 : 2026-12-04
//! 소리 탭의 롬을 뒤에서 읽는 껍데기 쪽 (`shell::romload` 의 차례대로, 메인 고리·창 대기 고리에서 프레임마다 [`Job::step`]).
//!
//! - 넘겨받은 USB: IO 코어에 요청 하나만 걸고 기다리지 않는다. 완료 큐를 나눠 쓰므로 누가 꺼내든 [`deliver`] 로 여기 적는다.
//! - 펌웨어 길(맡길 코어 없음): 프레임마다 한 조각([`fwvol::READ_CHUNK`])만 읽고, 오래 걸리면 쉰다.
#![allow(unsafe_code)] // 메인 코어 전용 도착 칸 하나(`MAIL`) — 완료를 꺼내는 쪽이 여럿이라 정적이어야 함

use crate::extdev;
use crate::fwvol;
use crate::usbmenu::{self, Vol};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use hal::BspToken;
use io_boot::CH;
use shell::doneroute::{ROM_TAG, bg_busy};
use shell::romload::{self, Fetch, Reply, Rest, Rom, Want, Wants};

/// 완료가 이만큼 안 오면 포기 (초)
const WAIT_SECS: u64 = 10;
/// 아직 답이 없음
const NONE: u64 = u64::MAX;
/// 답: 다시 요청 / 실패 (그 밖의 값은 크기·읽은 수)
const AGAIN: u64 = u64::MAX - 1;
const FAIL: u64 = u64::MAX - 2;

/// 걸어 둔 요청의 꼬리표 (0 = 없음)
static TAG: AtomicU32 = AtomicU32::new(0);
/// 그 요청이 읽기인가 (읽기면 읽을 길이 + 1)
static ASKED: AtomicUsize = AtomicUsize::new(0);
static ANSWER: AtomicU64 = AtomicU64::new(NONE);

struct Mail(UnsafeCell<[u8; CH]>);
// SAFETY: 메인 코어 한 줄기에서만 만진다 (`deliver` 와 `Job::step`, 서로 겹쳐 불리지 않음)
unsafe impl Sync for Mail {}
/// 읽은 조각이 도착하는 칸
static MAIL: Mail = Mail(UnsafeCell::new([0; CH]));

/// 꼬리표가 [`ROM_TAG`] 갈래인 완료. `data` = 꺼낸 쪽이 자료를 받은 자리 (`MAIL` 과 겹치면 안 됨). 버린 요청의 늦은 완료는 무시
pub fn deliver(d: &io_svc::Done, data: &[u8]) {
    if d.tag != TAG.load(Ordering::Relaxed) {
        return;
    }
    let read = ASKED.load(Ordering::Relaxed) > 0;
    let a = match romload::reply(d.status, d.value, read, data.len()) {
        Reply::Ok(v) => {
            if read {
                let n = (v as usize).min(CH).min(data.len());
                // SAFETY: 위 `Mail` 의 약속
                let mail = unsafe { &mut *MAIL.0.get() };
                mail[..n].copy_from_slice(&data[..n]);
            }
            v
        }
        Reply::Again => AGAIN,
        Reply::Fail => FAIL,
    };
    ANSWER.store(a, Ordering::Relaxed);
}

/// IO 코어에 걸어 둔 롬 읽기가 있다 (시험판의 부팅 기록 쓰기만 봄)
#[allow(dead_code)]
pub fn busy() -> bool {
    TAG.load(Ordering::Relaxed) != 0 && ANSWER.load(Ordering::Relaxed) == NONE
}

fn forget() {
    TAG.store(0, Ordering::Relaxed);
    ANSWER.store(NONE, Ordering::Relaxed);
}

/// 뒤에서 읽는 일
#[derive(Default)]
pub struct Job {
    /// 켜 달라고 한 장치
    pub wants: Wants,
    /// 지금 읽는 롬
    cur: Option<Rom>,
    fetch: Fetch,
    /// 롬 자리 (한 번 잡고, 장치에 넘기기 전까지 다시 씀)
    buf: [Option<&'static mut [u8]>; 2],
    len: usize,
    /// 펌웨어 길: 읽을 볼륨 (스위치를 누를 때 고른 것)
    vol: usize,
    rest: Rest,
    seq: u8,
    sent: u64,
}

impl Job {
    /// 스위치를 누른 뒤: 읽을 볼륨을 적어 둔다
    pub fn asked(&mut self, vol: Option<&mut dyn Vol>) {
        if self.cur.is_none() {
            self.vol = vol.map_or(0, |v| v.vol_cur());
        }
    }

    /// 쉬지 않고 읽게 (끝내기·기종 바꾸기 앞)
    pub fn hurry(&mut self) {
        self.rest = Rest::default();
    }

    /// 다 읽은 롬을 장치에 넘긴다 (실패했으면 `None`)
    pub fn take(&mut self, r: Rom) -> Option<&'static [u8]> {
        let n = core::mem::take(&mut self.len);
        if n == 0 {
            return None;
        }
        self.buf[r as usize].take().map(|b| &b[..n])
    }

    fn drop_cur(&mut self) {
        self.cur = None;
        self.fetch = Fetch::default();
        forget();
    }

    /// 한 걸음. 롬 하나가 끝나면(성공·실패) 그 롬 — 부르는 쪽이 [`Job::take`] 해 장치를 켠다
    pub fn step(&mut self, t: &BspToken, tsc_hz: u64, vol: Option<&mut dyn Vol>) -> Option<Rom> {
        if self.cur.is_some_and(|r| !self.wants.has(r)) {
            self.drop_cur(); // 그 사이 취소됨
        }
        let r = match self.cur {
            Some(r) => r,
            None => {
                let r = self.wants.first()?;
                (self.cur, self.fetch, self.len) = (Some(r), Fetch::default(), 0);
                r
            }
        };
        match self.advance(t, tsc_hz, r, vol) {
            Some(ok) => {
                self.drop_cur();
                self.wants.clear(r);
                if !ok {
                    self.len = 0;
                }
                Some(r)
            }
            None => None,
        }
    }

    /// `Some(성공)` = 이 롬이 끝남
    fn advance(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        r: Rom,
        vol: Option<&mut dyn Vol>,
    ) -> Option<bool> {
        let spec = extdev::rom_spec(r);
        let Some(v) = vol else { return Some(false) };
        if self.buf[r as usize].is_none() {
            self.buf[r as usize] = hal::uefi::alloc_pages(t, spec.cap, false);
        }
        let Some(buf) = self.buf[r as usize].as_deref_mut() else {
            return Some(false);
        };
        let mut pb = [0u8; io_svc::PATH_MAX];
        if let Some(st) = v.storage() {
            if !st.stick_present() {
                return Some(false); // USB 가 빠짐
            }
            if TAG.load(Ordering::Relaxed) != 0 {
                let a = ANSWER.load(Ordering::Relaxed);
                if a == NONE {
                    if bg_busy() {
                        self.sent = hal::time::tsc(); // 상태 저장 뒤에 줄 서 있다
                    }
                    return (hal::time::tsc() - self.sent > WAIT_SECS * tsc_hz).then_some(false);
                }
                let want = self.fetch.next(&spec, CH)?;
                forget();
                match want {
                    _ if a == AGAIN => {}
                    Want::Size(_) => self.fetch.sized(&spec, (a != FAIL).then_some(a)),
                    Want::Read { off, len, .. } => {
                        let n = (a != FAIL && a <= len as u64).then_some(a as usize);
                        if let Some(n) = n
                            && let Some(dst) = buf.get_mut(off..off + n)
                        {
                            // SAFETY: 위 `Mail` 의 약속
                            let mail = unsafe { &*MAIL.0.get() };
                            dst.copy_from_slice(&mail[..n]);
                        }
                        if let Some(total) = self.fetch.got(n) {
                            self.len = total;
                            return Some(true);
                        }
                    }
                }
            }
            let Some(want) = self.fetch.next(&spec, CH) else {
                return Some(false);
            };
            if bg_busy() {
                return None; // 상태를 쓰는 중에는 걸지 않음
            }
            self.seq = self.seq.wrapping_add(1);
            let tag = ROM_TAG | u32::from(self.seq);
            let posted = match want {
                Want::Size(p) => {
                    usbmenu::svc_path(p, &mut pb).map(|p| (0, st.client().ask_size(tag, p)))
                }
                Want::Read { path, off, len } => usbmenu::svc_path(path, &mut pb)
                    .map(|p| (len + 1, st.client().read(tag, p, off as u64, len))),
            };
            match posted {
                Some((asked, Ok(()))) => {
                    ASKED.store(asked, Ordering::Relaxed);
                    ANSWER.store(NONE, Ordering::Relaxed);
                    TAG.store(tag, Ordering::Relaxed);
                    self.sent = hal::time::tsc();
                }
                Some((_, Err(io_svc::PostError::Busy))) => {} // 다음 프레임에
                _ => return Some(false),
            }
            return None;
        }
        // 펌웨어 길: 한 조각
        let t0 = hal::time::tsc();
        if !self.rest.ready(t0) {
            return None;
        }
        let Some(want) = self.fetch.next(&spec, fwvol::READ_CHUNK) else {
            return Some(false);
        };
        let back = v.vol_cur();
        v.vol_select(self.vol);
        let mut done = None;
        match want {
            Want::Size(p) => {
                let size = usbmenu::svc_path(p, &mut pb).and_then(|p| v.size(tsc_hz, p, &mut []));
                self.fetch.sized(&spec, size);
            }
            Want::Read { path, off, len } => {
                let n = match (
                    usbmenu::svc_path(path, &mut pb),
                    buf.get_mut(off..off + len),
                ) {
                    (Some(p), Some(dst)) => v.read(tsc_hz, 0, p, off as u64, len, dst),
                    _ => None,
                };
                if let Some(total) = self.fetch.got(n) {
                    self.len = total;
                    done = Some(true);
                }
            }
        }
        v.vol_select(back);
        self.rest.took(tsc_hz, t0, hal::time::tsc());
        done
    }
}

// made in Kim.T.W. 수정일 : 2026-12-04
//! 파일 하나를 **MSX 를 돌리면서** 복사하기 (머신 설정 편집기 "다른 이름으로"). 창 대기 고리에서 프레임마다 [`Copy::step`].
//!
//! - 넘겨받은 USB: 크기 → 조각 읽기(IO 코어의 옆 자리로) → 저장. 요청 하나만 걸고 기다리지 않으며 자료가 주 코어를 거치지 않는다.
//! - 펌웨어 길(맡길 코어 없음): 프레임마다 한 조각 읽고, 다 읽으면 조각씩 쓴다. 오래 걸린 조각 뒤에는 쉰다.

use crate::fwvol;
use crate::usbmenu::{self, SaveRes, Vol};
use hal::BspToken;
use io_boot::CH;
use shell::doneroute::{copy_begin, copy_take};
use shell::romload::Rest;

/// 옮길 수 있는 가장 큰 파일
const MAX: usize = shell::medit::COPY;
const _: () = assert!(MAX <= io_svc::SIDE && 2 * io_svc::SIDE <= io_boot::STAGE);
/// 완료가 이만큼 안 오면 포기 (초)
const WAIT_SECS: u64 = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Size,
    Read,
    Write,
}

/// 하는 중인 복사 하나
pub struct Copy {
    src: shell::toolwin::Txt<200>,
    dst: shell::toolwin::Txt<200>,
    phase: Phase,
    size: usize,
    off: usize,
    /// 걸어 둔 요청: (보낸 때, 읽기면 그 길이)
    asked: Option<(u64, usize)>,
    rest: Rest,
}

impl Copy {
    pub fn new(src: shell::toolwin::Txt<200>, dst: shell::toolwin::Txt<200>) -> Self {
        Self {
            src,
            dst,
            phase: Phase::Size,
            size: 0,
            off: 0,
            asked: None,
            rest: Rest::default(),
        }
    }

    /// 한 걸음. `Some(성공)` = 끝남. `area` 는 펌웨어 길에서만 쓰는 자리(처음에 잡음)
    pub fn step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        vol: Option<&mut dyn Vol>,
        area: &mut Option<&'static mut [u8]>,
    ) -> Option<bool> {
        let Some(v) = vol else { return Some(false) };
        match v.storage() {
            Some(st) => self.service(tsc_hz, st),
            None => {
                if area.is_none() {
                    *area = hal::uefi::alloc_pages(t, MAX, false);
                }
                let Some(area) = area.as_deref_mut() else {
                    return Some(false);
                };
                self.firmware(tsc_hz, v, area)
            }
        }
    }

    /// 읽기가 `n` 바이트 늘었다
    fn advance(&mut self, n: usize) {
        self.off += n;
        if self.off >= self.size {
            (self.phase, self.off) = (Phase::Write, 0);
        }
    }

    fn sized(&mut self, size: u64) -> bool {
        if size > MAX as u64 {
            return false;
        }
        (self.size, self.off) = (size as usize, 0);
        self.phase = if size == 0 { Phase::Write } else { Phase::Read };
        true
    }

    fn service(&mut self, tsc_hz: u64, st: &mut io_boot::Storage) -> Option<bool> {
        if !st.stick_present() {
            return Some(false); // USB 가 빠짐
        }
        if let Some((sent, len)) = self.asked {
            let Some((status, value)) = copy_take() else {
                return (hal::time::tsc() - sent > WAIT_SECS * tsc_hz).then_some(false);
            };
            self.asked = None;
            if status != io_svc::status::OK {
                return Some(false);
            }
            match self.phase {
                Phase::Size => {
                    if !self.sized(value) {
                        return Some(false);
                    }
                }
                Phase::Read => {
                    if value != len as u64 {
                        return Some(false);
                    }
                    self.advance(len);
                }
                Phase::Write => return Some(true),
            }
        }
        let (mut a, mut b) = ([0u8; io_svc::PATH_MAX], [0u8; io_svc::PATH_MAX]);
        let (Some(src), Some(dst)) = (
            usbmenu::svc_path(self.src.as_str(), &mut a),
            usbmenu::svc_path(self.dst.as_str(), &mut b),
        ) else {
            return Some(false);
        };
        let len = CH.min(self.size.saturating_sub(self.off));
        copy_begin();
        let tag = shell::doneroute::COPY_TAG;
        let posted = match self.phase {
            Phase::Size => st.client().ask_size(tag, src),
            Phase::Read => st.client().load(tag, src, self.off as u64, len),
            Phase::Write => {
                io_boot::allow_writes();
                st.client().commit_side(tag, dst, self.size as u64)
            }
        };
        match posted {
            Ok(()) => self.asked = Some((hal::time::tsc(), len)),
            Err(io_svc::PostError::Busy) => {} // 다음 프레임에
            Err(_) => return Some(false),
        }
        None
    }

    fn firmware(&mut self, tsc_hz: u64, v: &mut dyn Vol, area: &mut [u8]) -> Option<bool> {
        let t0 = hal::time::tsc();
        if !self.rest.ready(t0) {
            return None;
        }
        let mut done = None;
        match self.phase {
            Phase::Size => {
                if !v
                    .size(tsc_hz, self.src.as_str(), &mut [])
                    .is_some_and(|s| self.sized(s))
                {
                    done = Some(false);
                }
            }
            Phase::Read => {
                let len = fwvol::READ_CHUNK.min(self.size - self.off);
                let got = area
                    .get_mut(self.off..self.off + len)
                    .and_then(|d| v.read(tsc_hz, 0, self.src.as_str(), self.off as u64, len, d));
                if got == Some(len) {
                    self.advance(len);
                } else {
                    done = Some(false);
                }
            }
            Phase::Write => {
                let Some(data) = area.get(..self.size) else {
                    return Some(false);
                };
                // 조각씩 쓰는 길은 부팅 볼륨 것뿐 — 다른 볼륨은 한 번에
                done = if v.vol_cur() == 0 {
                    v.save_step(self.dst.as_str(), data, &mut self.off)
                        .map(|r| r == SaveRes::Saved)
                } else {
                    Some(v.save_cur(tsc_hz, self.dst.as_str(), data, &mut []) == SaveRes::Saved)
                };
            }
        }
        self.rest.took(tsc_hz, t0, hal::time::tsc());
        done
    }
}

// made in Kim.T.W. 수정일 : 2026-12-05
//! 파일 고르기 창·메뉴가 **기다리지 않고** 거는 목록·크기·읽기 한 칸 (넘겨받은 USB).
//!
//! 요청 하나만 걸어 두고, 완료는 누가 꺼내든(`usbmenu::pump`·답을 기다리던 쪽) [`deliver`] 로 여기 적는다 (`crate::romio` 와 같은 모양).
//! 새 것을 걸면 앞 것은 잊는다([`Ans::Gone`]) — 건 쪽은 필요하면 다시 건다.
#![allow(unsafe_code)] // 메인 코어 전용 도착 칸 하나(`MAIL`) — 완료를 꺼내는 쪽이 여럿이라 정적이어야 함

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use io_boot::{CH, Storage};
use io_svc::{PostError, status};
use shell::doneroute::{PICK_TAG, bg_busy};

/// 완료가 이만큼 안 오면 포기 (초). 상태 저장 뒤에 줄 서 있는 시간은 세지 않는다
const WAIT_SECS: u64 = 10;

/// 거는 것
pub enum Ask<'a> {
    List { path: &'a str, skip: u32 },
    Size(&'a str),
    Read { path: &'a str, off: u64, len: usize },
}

/// 답
pub enum Ans {
    /// 아직
    Wait,
    /// 왔음: `io_svc::status` 와 값. 자료는 [`data`]
    Done { status: u8, value: u64 },
    /// 그 사이 다른 것을 걸어 잊힘
    Gone,
}

static TAG: AtomicU32 = AtomicU32::new(0);
static SEQ: AtomicU8 = AtomicU8::new(0);
static DONE: AtomicBool = AtomicBool::new(false);
static STATUS: AtomicU8 = AtomicU8::new(0);
static VALUE: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU64 = AtomicU64::new(0);
/// 0 = 크기, 1 = 읽기, 2 = 목록
static KIND: AtomicU8 = AtomicU8::new(0);

struct Mail(UnsafeCell<[u8; CH]>);
// SAFETY: 메인 코어 한 줄기에서만 만진다 (`deliver` 와 `data` 를 읽는 쪽, 서로 겹쳐 불리지 않음)
unsafe impl Sync for Mail {}
static MAIL: Mail = Mail(UnsafeCell::new([0; CH]));

/// 걸고 번호표를 받는다
pub fn post(st: &mut Storage, ask: Ask<'_>) -> Result<u32, PostError> {
    let seq = SEQ.load(Ordering::Relaxed).wrapping_add(1);
    let tag = PICK_TAG | u32::from(seq);
    let c = st.client();
    let kind = match ask {
        Ask::Size(path) => c.ask_size(tag, path).map(|()| 0),
        Ask::Read { path, off, len } => c.read(tag, path, off, len).map(|()| 1),
        Ask::List { path, skip } => c.list(tag, path, skip).map(|()| 2),
    }?;
    SEQ.store(seq, Ordering::Relaxed);
    KIND.store(kind, Ordering::Relaxed);
    DONE.store(false, Ordering::Relaxed);
    SENT.store(hal::time::tsc(), Ordering::Relaxed);
    TAG.store(tag, Ordering::Relaxed);
    Ok(tag)
}

/// 꼬리표가 [`PICK_TAG`] 갈래인 완료. `data` = 꺼낸 쪽이 자료를 받은 자리 (`MAIL` 과 겹치면 안 됨). 잊은 요청의 늦은 완료는 버림
pub fn deliver(d: &io_svc::Done, data: &[u8]) {
    if d.tag != TAG.load(Ordering::Relaxed) {
        return;
    }
    let mut st = d.status;
    let kind = KIND.load(Ordering::Relaxed);
    if st == status::OK && kind != 0 {
        let n = if kind == 2 {
            d.list_info().2
        } else {
            d.value as usize
        };
        if n > data.len() || n > CH {
            st = status::BUSY; // 꺼낸 쪽의 자리가 모자랐음: 다시 걸기
        } else {
            // SAFETY: 위 `Mail` 의 약속
            let mail = unsafe { &mut *MAIL.0.get() };
            mail[..n].copy_from_slice(&data[..n]);
        }
    }
    STATUS.store(st, Ordering::Relaxed);
    VALUE.store(d.value, Ordering::Relaxed);
    DONE.store(true, Ordering::Relaxed);
}

/// 번호표의 답. 너무 오래 답이 없으면 `status::IO` 로 끝낸다
pub fn poll(ticket: u32, tsc_hz: u64) -> Ans {
    if TAG.load(Ordering::Relaxed) != ticket {
        return Ans::Gone;
    }
    if DONE.load(Ordering::Relaxed) {
        return Ans::Done {
            status: STATUS.load(Ordering::Relaxed),
            value: VALUE.load(Ordering::Relaxed),
        };
    }
    let now = hal::time::tsc();
    if bg_busy() {
        SENT.store(now, Ordering::Relaxed);
    }
    if now.wrapping_sub(SENT.load(Ordering::Relaxed)) > WAIT_SECS * tsc_hz {
        TAG.store(0, Ordering::Relaxed);
        return Ans::Done {
            status: status::IO,
            value: 0,
        };
    }
    Ans::Wait
}

/// 마지막으로 온 목록·읽기 자료. 다음 [`deliver`] 전까지만 쓴다
pub fn data() -> &'static [u8] {
    // SAFETY: 위 `Mail` 의 약속 — 받은 자료를 곧바로 옮겨 담는 데만 쓴다
    unsafe { &*MAIL.0.get() }
}

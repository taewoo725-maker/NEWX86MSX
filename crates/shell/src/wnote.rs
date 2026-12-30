// made in Kim.T.W. 수정일 : 2026-12-30
//! 쓰기 실패 알림 — USB 쓰기(SRAM·스크린샷·소리·영상·상태·설정·가상 하드 되쓰기 …)가 실패하면 조용히 넘기지 않고 화면 아래 띠로 알린다.
//!
//! 규칙(기억속에규칙 6-1): 쓰기 실패는 그 자체가 오류다. 실패해도 emu 는 멈추지 않지만 사용자에게 "무엇을 왜 못 썼는지"를 보이고, 시험판 진단 로그에도 남긴다.
//! 여기는 순수한 부분(종류·문구·알림 상태)만 둔다. 어디서든 `post` 로 올리고, 메인 루프가 프레임마다 `active` 로 지금 보일 알림을 받아 띠로 그린다.
//! 상태는 원자 값 몇 개라 `unsafe` 없이 메인 코어 어디서든 올릴 수 있다 (여러 번 올리면 마지막 것이 보이고 보이는 시간이 새로 시작).

use crate::lang::{S, tr};
use core::fmt;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// 무엇을 쓰다가 실패했나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum What {
    Sram = 1,
    Shot,
    Audio,
    Video,
    State,
    Settings,
    Vhd,
    Print,
    Disk,
    GameDb,
}

impl What {
    fn from_u8(n: u8) -> Option<What> {
        Some(match n {
            1 => What::Sram,
            2 => What::Shot,
            3 => What::Audio,
            4 => What::Video,
            5 => What::State,
            6 => What::Settings,
            7 => What::Vhd,
            8 => What::Print,
            9 => What::Disk,
            10 => What::GameDb,
            _ => return None,
        })
    }

    /// 화면 문구 (지금 언어)
    pub fn label(self) -> &'static str {
        tr(match self {
            What::Sram => S::WSram,
            What::Shot => S::WShot,
            What::Audio => S::WAudio,
            What::Video => S::WVideo,
            What::State => S::WState,
            What::Settings => S::WSettings,
            What::Vhd => S::WVhd,
            What::Print => S::WPrint,
            What::Disk => S::WDisk,
            What::GameDb => S::WGamedb,
        })
    }

    /// 진단 로그용 영어 이름
    pub fn name(self) -> &'static str {
        match self {
            What::Sram => "SRAM",
            What::Shot => "screenshot",
            What::Audio => "audio",
            What::Video => "video",
            What::State => "state",
            What::Settings => "settings",
            What::Vhd => "vhd",
            What::Print => "printer",
            What::Disk => "disk",
            What::GameDb => "game database",
        }
    }
}

/// 왜 실패했나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Fail {
    /// 그 밖의 오류
    Other = 1,
    /// 서비스 요청 상자가 가득
    Busy,
    /// 폴더가 없음
    NoFolder,
    /// 자리 부족
    NoSpace,
    /// 너무 큼
    TooBig,
    /// USB 장치·펌웨어 오류
    Usb,
    /// 시간 초과
    Timeout,
    /// 메모리 부족
    Memory,
    /// 쓰기 보호
    ReadOnly,
    /// 이 파일 시스템에는 쓸 수 없음(FAT12·펌웨어가 못 쓰는 exFAT)
    Fs,
    /// 쓴 뒤 다시 읽어 보니 다름
    Verify,
    /// 경로가 너무 길거나 쓸 수 없는 이름
    Path,
}

impl Fail {
    fn from_u8(n: u8) -> Option<Fail> {
        Some(match n {
            1 => Fail::Other,
            2 => Fail::Busy,
            3 => Fail::NoFolder,
            4 => Fail::NoSpace,
            5 => Fail::TooBig,
            6 => Fail::Usb,
            7 => Fail::Timeout,
            8 => Fail::Memory,
            9 => Fail::ReadOnly,
            10 => Fail::Fs,
            11 => Fail::Verify,
            12 => Fail::Path,
            _ => return None,
        })
    }

    /// 화면 문구 (지금 언어)
    pub fn text(self) -> &'static str {
        tr(match self {
            Fail::Other => S::SaveFail,
            Fail::Busy => S::SaveFailBusy,
            Fail::NoFolder => S::SaveFailNoFolder,
            Fail::NoSpace => S::SaveFailNoSpace,
            Fail::TooBig => S::SaveFailTooBig,
            Fail::Usb => S::SaveFailUsb,
            Fail::Timeout => S::SaveFailTimeout,
            Fail::Memory => S::SaveFailMemory,
            Fail::ReadOnly => S::SaveFailReadOnly,
            Fail::Fs => S::SaveFailFs,
            Fail::Verify => S::SaveFailVerify,
            Fail::Path => S::SaveFailPath,
        })
    }

    /// 진단 로그용 영어 이름
    pub fn name(self) -> &'static str {
        match self {
            Fail::Other => "failed",
            Fail::Busy => "busy",
            Fail::NoFolder => "no folder",
            Fail::NoSpace => "no space",
            Fail::TooBig => "too big",
            Fail::Usb => "USB/firmware error",
            Fail::Timeout => "timeout",
            Fail::Memory => "no memory",
            Fail::ReadOnly => "write-protected",
            Fail::Fs => "file system cannot be written",
            Fail::Verify => "verify mismatch",
            Fail::Path => "path too long or invalid name",
        }
    }

    /// `msx_core::mmusb::WERR_*` 번호 → 종류 (0 = 오류 없음 → `None`)
    pub fn from_werr(code: u8) -> Option<Fail> {
        use msx_core::mmusb::{
            WERR_FULL, WERR_IO, WERR_NONE, WERR_PATH, WERR_RO, WERR_UNSUPPORTED, WERR_VERIFY,
        };
        Some(match code {
            WERR_NONE => return None,
            WERR_FULL => Fail::NoSpace,
            WERR_RO => Fail::ReadOnly,
            WERR_UNSUPPORTED => Fail::Fs,
            WERR_PATH => Fail::Path,
            WERR_VERIFY => Fail::Verify,
            WERR_IO => Fail::Usb,
            _ => Fail::Other,
        })
    }
}

/// 알림 띠가 보이는 프레임 수 (60 Hz 기준 약 7 초)
pub const HOLD_FRAMES: u64 = 420;

/// 올라온 알림 (무엇 << 8 | 왜, 0 = 없음)
static PEND: AtomicU32 = AtomicU32::new(0);
/// 알림이 사라질 프레임 (0 = 아직 보이기 시작 전)
static UNTIL: AtomicU64 = AtomicU64::new(0);
/// 지금까지 올라온 실패 수 (진단·시험)
static COUNT: AtomicU32 = AtomicU32::new(0);

/// 실패를 알린다 (보이는 시간이 새로 시작)
pub fn post(what: What, fail: Fail) {
    PEND.store(
        (u32::from(what as u8) << 8) | u32::from(fail as u8),
        Ordering::Relaxed,
    );
    UNTIL.store(0, Ordering::Relaxed);
    COUNT.fetch_add(1, Ordering::Relaxed);
}

/// 설정 쓰기가 실패한 뒤 다시 쓸 때까지의 간격 (TSC 틱): 처음 2 초, 실패가 이어질 때마다 두 배, 최대 10 초.
/// `prev` 는 앞의 간격 (0 = 처음 실패). USB 가 막힌 동안 같은 쓰기를 쉬지 않고 걸어 IO 코어를 조르지 않게 한다
pub fn retry_gap(prev: u64, tsc_hz: u64) -> u64 {
    let first = tsc_hz.saturating_mul(2);
    if prev == 0 {
        first
    } else {
        prev.saturating_mul(2).clamp(first, tsc_hz.saturating_mul(10))
    }
}

/// 영구 실패(고쳐질 때까지 되풀이해도 소용없음)인가 — 읽기 전용·공간 없음·경로·파일 시스템 오류. 이런 때는 재시도 간격을 바로 최대로 한다
pub fn is_permanent(f: Fail) -> bool {
    matches!(f, Fail::ReadOnly | Fail::NoSpace | Fail::Path | Fail::Fs)
}

/// 같은 영구 실패를 위한 간격 (TSC 틱): 30 초
pub fn permanent_gap(tsc_hz: u64) -> u64 {
    tsc_hz.saturating_mul(30)
}

/// 설정 쓰기 실패 뒤의 계획: (다음 간격, 알림 띠를 올릴까). 영구 실패는 간격을 바로 30 초로, 띠는 처음 한 번만 (`band_shown` = 이미 올렸음).
/// 그 밖의 실패는 2→4→8→10 초 간격에 띠는 늘 올린다
pub fn retry_plan(f: Fail, prev_gap: u64, tsc_hz: u64, band_shown: bool) -> (u64, bool) {
    if is_permanent(f) {
        (permanent_gap(tsc_hz), !band_shown)
    } else {
        (retry_gap(prev_gap, tsc_hz), true)
    }
}

/// 설정 창에서 저장을 눌렀을 때 "저장했습니다" 알림을 **실제로 써진 뒤** 띄우기 위한 작은 상태 (USB 쓰기는 IO 코어가 뒤에서 함).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveToast {
    asked: bool,
}

impl SaveToast {
    /// 저장 요청이 들어왔다
    pub fn request(&mut self) {
        self.asked = true;
    }
    /// 요청이 있어 기다리는 중
    pub fn asked(&self) -> bool {
        self.asked
    }
    /// 걸어 둔 쓰기가 성공했다 — `more_pending` = 더 쓸 것이 남았는가. 알림을 띄울 때 `true`
    pub fn on_saved(&mut self, more_pending: bool) -> bool {
        let show = self.asked && !more_pending;
        if show {
            self.asked = false;
        }
        show
    }
    /// 쓰기가 실패했다 (알림 띠가 따로 알리므로 "저장했습니다" 는 띄우지 않음)
    pub fn on_failed(&mut self) {
        self.asked = false;
    }
    /// 바꿀 것도 걸린 쓰기도 없을 때 — 이미 파일과 같으면 알림. `busy` = 쓰기가 아직 가는 중
    pub fn on_idle(&mut self, busy: bool) -> bool {
        if self.asked && !busy {
            self.asked = false;
            return true;
        }
        false
    }
}

/// 지금까지 올라온 실패 수
pub fn count() -> u32 {
    COUNT.load(Ordering::Relaxed)
}

/// 프레임 `frame` 에 보일 알림이 있으면 돌려준다 (처음 보이는 프레임부터 [`HOLD_FRAMES`] 동안). 사라지면 `None`
pub fn active(frame: u64) -> Option<(What, Fail)> {
    let p = PEND.load(Ordering::Relaxed);
    if p == 0 {
        return None;
    }
    let u = UNTIL.load(Ordering::Relaxed);
    if u == 0 || u > frame + HOLD_FRAMES {
        // (상태를 불러오면 프레임 수가 뒤로 갈 수 있다 — 알림이 몇 시간씩 남지 않게 다시 셈)
        UNTIL.store(frame + HOLD_FRAMES, Ordering::Relaxed);
    } else if frame >= u {
        PEND.store(0, Ordering::Relaxed);
        UNTIL.store(0, Ordering::Relaxed);
        return None;
    }
    Some((What::from_u8((p >> 8) as u8)?, Fail::from_u8(p as u8)?))
}

/// 띠에 쓸 글 `무엇: 왜`
pub fn compose(w: &mut dyn fmt::Write, what: What, fail: Fail) -> fmt::Result {
    w.write_str(what.label())?;
    w.write_str(": ")?;
    w.write_str(fail.text())
}


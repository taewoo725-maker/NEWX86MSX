// made in Kim.T.W. 수정일 : 2026-12-19
//! HDA 쪽 소리 블록 연결 — "코덱 준비를 블록에게 먼저 묻고, 안 되면 내장 표로" (SOUND 블록, `docs/드라이버 설계방안/소리 드라이버 블록_설계방안.md`).
//!
//! - [`set_sound_hook`]: 셸이 부팅 때(메인 코어, `Hda::init` 앞) 한 번 건다. 안 걸면(시험·블록 없음) 지금까지와 똑같이 내장 표만 쓴다.
//! - 블록이 건드릴 수 있는 것은 verb 와 기다림뿐이다 ([`drvabi::sound::BlockIo`]) — 링·DMA·스트림은 이 파일 밖(공통 HDA 코드)에만 있다.
//! - 블록 함수는 코덱 열기(부팅·reopen)와 끝내기에서만 불린다. 소리가 나는 동안(`hp_poll`·링 쓰기)에는 안 불린다.

use super::{BspToken, Hda};
use core::cell::UnsafeCell;
use drvabi::sound::{BlockIo, SoundHook};

struct HookCell(UnsafeCell<Option<&'static dyn SoundHook>>);
// SAFETY: 부팅 진입점(BSP, 일꾼 코어가 돌기 전)에서만 쓰고, 그 뒤로는 읽기뿐이다 (`set_sound_hook` 의 약속).
unsafe impl Sync for HookCell {}

static HOOK: HookCell = HookCell(UnsafeCell::new(None));

/// 소리 블록 갈고리를 건다 (`None` = 뺌).
///
/// # Safety
/// 메인 코어(BSP)에서, `Hda::init` 이 불리기 전에, 일꾼 코어가 소리를 만지기 전에만 불러야 한다.
pub unsafe fn set_sound_hook(h: Option<&'static dyn SoundHook>) {
    // SAFETY: 부르는 쪽의 약속 (아직 아무도 읽지 않는다)
    unsafe { *HOOK.0.get() = h };
}

pub(super) fn get() -> Option<&'static dyn SoundHook> {
    // SAFETY: 쓰기는 부팅 때 한 번뿐 — 그 뒤로는 읽기뿐
    unsafe { *HOOK.0.get() }
}

/// 블록에게 주는 verb 길: 코덱 주소를 고정하고, 지연 시간을 센다 (ms 는 쓴 기다림의 합 — 코덱 verb 수는 호스트 예산이 막는다)
pub(super) struct HalIo<'a> {
    pub h: &'a mut Hda,
    pub t: &'a BspToken,
    pub cad: u32,
    pub waited_us: u64,
}

impl BlockIo for HalIo<'_> {
    fn verb(&mut self, nid: u8, payload: u32) -> Option<u32> {
        let r = self.h.cmd(self.t, self.cad, u32::from(nid), payload);
        if self.h.cmd_failed { None } else { Some(r) }
    }
    fn delay_us(&mut self, us: u32) {
        self.waited_us += u64::from(us);
        crate::uefi::stall(self.t, us as usize);
    }
    fn ms(&mut self) -> u32 {
        (self.waited_us / 1000) as u32
    }
    /// 블록이 남긴 기록 한 줄 (시험판 진단 기록에만 — 제품판은 아무것도 안 담는다)
    fn log(&mut self, line: &str) {
        super::dlog(super::DLine::new().add("blk: ").add(line));
    }
}

// made in Kim.T.W. 수정일 : 2026-12-22
// [시험용 소스] 재는 코드는 diag 전용 — 제품판·개인판에는 같은 이름의 빈 구조체 부분만 들어감
//! 프레임 프로파일러 (P0 측정 기반 — 구조조정 개선안 §4-1). **시험판(`diag`) 전용**: 제품판에서는 같은 이름의 빈 함수(크기 0 구조체)라
//! 부르는 곳이 그대로여도 TSC 를 읽지 않고 아무것도 모으지 않는다.
//!
//! 한 프레임 안의 구간(에뮬 진행·소리·화면 그리기·영상 해독·USB·네트워크·창/메뉴)별 TSC 합을 모아 1 초마다 요약한다.
//! 구간 하나 재는 비용 = TSC 읽기 두 번 + 더하기 (원자 연산·잠금 없음, 메인 코어 전용).
//!
//! - 창/메뉴 구간은 안에서 기계를 돌리므로(`live_wait`) 겹친다: [`Prof::ui_begin`]~[`Prof::ui_end`] 사이에 다른 구간으로 들어간 시간을 빼고 남은 것만 창/메뉴로 센다.
//! - 영상 해독은 기계 진행(`run_frame`) 안에서 일어난다: 해독기 감싸개 [`TimedMp4`] 가 [`DEC_TSC`] 에 모으고, 프레임 끝에 에뮬 구간에서 빼서 해독 구간으로 옮긴다.
//! - 1 초 창의 "그 밖"(other) = 창 길이 − 잰 구간 합 − 쉼(다음 프레임까지 기다림).

/// 구간
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Zone {
    /// MSX 기계 한 프레임(Z80·VDP·소리 합성·섞기·MIDI 내보내기) — 영상 해독 시간은 뺌
    Emu = 0,
    /// 소리 링 쓰기 (HDA)
    Snd = 1,
    /// 화면 그리기 + 올리기(Blt·직접 복사) + 상태 아이콘·알림 띠
    Draw = 2,
    /// 영상 해독 (MP4·AVI: H.264·MJPEG·AAC — X86 Multimedia 카트리지)
    Dec = 3,
    /// 넘겨받은 USB: 서비스 완료 큐·하드디스크·플로피·SRAM 쓰기
    Usb = 4,
    /// 네트워크: 무선 자동 접속·인터넷 시간
    Net = 5,
    /// 메뉴·창·단축키 처리 (그 안에서 돈 기계·소리·화면 시간은 뺌)
    Ui = 6,
    /// 다음 프레임까지 기다림
    Idle = 7,
}

/// 구간 수 (쉼 포함)
pub const N_ZONE: usize = 8;

pub use min::*;

/// 제품판: 같은 이름의 빈 함수 (크기 0 — 부르는 곳이 그대로여도 아무 일 없음)
mod min {
    use super::Zone;

    pub struct Prof;

    impl Prof {
        #[inline(always)]
        pub fn new(_tsc_hz: u64, _now: u64) -> Self {
            Self
        }
        #[inline(always)]
        pub fn now(&self) -> u64 {
            0
        }
        #[inline(always)]
        pub fn add(&mut self, _z: Zone, _dt: u64) {}
        #[inline(always)]
        pub fn since(&mut self, _z: Zone, _t0: u64) {}
        #[inline(always)]
        pub fn ui_begin(&mut self) {}
        #[inline(always)]
        pub fn ui_end(&mut self) {}
        #[inline(always)]
        pub fn frame_done(&mut self, _now: u64) -> bool {
            false
        }
    }

    /// 영상 해독 시간 (제품판은 재지 않음)
    #[inline(always)]
    pub fn take_dec() -> u64 {
        0
    }
}


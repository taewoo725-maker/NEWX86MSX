// made in Kim.T.W. 수정일 : 2026-11-30
//! MIDI 기계 줄 오른쪽의 짧은 상태 글 (9.0.23 `kernel/fe_miditab.inc` 의 `mt_short_status`): "정상"·"롬 확인됨"·"읽는 중"·"롬 없음"·"USB 못 읽음"·
//! "엔진 1대까지"·"FM으로"·"연결됨"·"찾는 중"·"대기"·"꺼짐". 기계 상태를 [`In`] 으로 받아 글과 단계([`Level`])를 돌려주는 순수 함수라 호스트에서 시험한다.
//!
//! 9.0.23 과 다른 곳: 9.0.23 은 MT-32 엔진이 둘이라 "엔진 2대까지"(셋째 MT-32)이지만 이 판은 엔진이 하나라 "엔진 1대까지"(둘째 MT-32 부터),
//! SC-55 도 "엔진 1대만". 롬 파일이 깨진 경우의 "롬 오류"·메모리 부족은 읽기 진행자가 따로 알려 주므로(알림 띠) 여기서는 "롬 없음" 으로 보인다.

use crate::lang::{S, tr};
use crate::propwin::Txt;
use msx_core::mididev::{MDK_FILE, MDK_GM, MDK_GS, MDK_MT32, MDK_USB};
use msx_core::msx::MidiEngine;

/// 상태 단계 (9.0.23 글 색: 정상 `C_OK` · 흐림 `C_FAINT`/`C_MUTED` · 주의 `C_WARN` · 확인 필요 `C_BAD`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// 꺼짐·읽는 중·찾는 중·대기
    Faint,
    Warn,
    Bad,
}

/// 기계 하나의 상태 입력
#[derive(Clone, Copy, Debug)]
pub struct In {
    /// 기계 종류 (`MDK_*`)와 종류별 설정 (`MidiDev::opt`)
    pub kind: u8,
    pub opt: u8,
    /// 믹서에서 끔
    pub mute: bool,
    /// 이 기계가 지금 실제로 쓰는 음원 (`Msx::midi_dev_eng`)
    pub eng: MidiEngine,
    /// MT-32·SC-55 엔진이 열려 있나 (다른 기계가 쓰고 있어도 참)
    pub mt_open: bool,
    pub sc_ready: bool,
    /// 롬·SoundFont 를 읽는 중
    pub loading: bool,
    /// 읽어 둔 SoundFont 가 있나
    pub sf_ok: bool,
    /// USB MIDI 장치가 꽂혀 있나 (출력)
    pub usb_ok: bool,
    /// 롬 폴더를 볼 USB·볼륨이 아예 없음 (9.0.23 `rs_usb_bad` — 롬 파일 문제가 아님)
    pub usb_bad: bool,
}

/// 줄 오른쪽의 짧은 상태 글을 `out` 에 쓰고 단계를 돌려준다
pub fn short(i: &In, out: &mut Txt<40>) -> Level {
    use core::fmt::Write;
    let (s, lv) = status(i);
    out.set("");
    let _ = out.write_str(tr(s));
    lv
}

fn status(i: &In) -> (S, Level) {
    if i.mute {
        return (S::MtStMuted, Level::Faint);
    }
    let no_rom = if i.usb_bad {
        S::MtStUsbBad
    } else {
        S::MtStNoRom
    };
    match i.kind {
        MDK_MT32 => {
            if i.eng == MidiEngine::Mt32 {
                (S::MtStRomOk, Level::Ok)
            } else if i.loading && !i.mt_open {
                (S::MtStLoading, Level::Faint)
            } else if i.mt_open {
                (S::MtStEngMt, Level::Bad)
            } else {
                (no_rom, Level::Bad)
            }
        }
        MDK_GM => {
            if i.opt == 0 && !i.sf_ok {
                (S::MtStFm, Level::Warn)
            } else {
                (S::MtStOk, Level::Ok)
            }
        }
        MDK_GS => {
            if i.opt == 0 {
                if i.eng == MidiEngine::Sc55 {
                    (S::MtStRomOk, Level::Ok)
                } else if i.loading && !i.sc_ready {
                    (S::MtStLoading, Level::Faint)
                } else if i.sc_ready {
                    (S::MtStEngSc, Level::Bad)
                } else {
                    (no_rom, Level::Bad)
                }
            } else if !i.sf_ok {
                (S::MtStFm, Level::Warn)
            } else {
                (S::MtStOk, Level::Ok)
            }
        }
        MDK_USB => {
            if i.usb_ok {
                (S::MtStConnected, Level::Ok)
            } else {
                (S::MtStSearching, Level::Faint)
            }
        }
        MDK_FILE => (S::MtStStandby, Level::Faint),
        _ => (S::MtStOk, Level::Ok),
    }
}


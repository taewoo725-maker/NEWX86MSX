// made in Kim.T.W. 수정일 : 2026-12-19
//! LG 노트북(그램) 고유 부분: 이 PC 인지 가리기, 직접 끄기, 열 막기.
//!
//! 바탕: 0.5.8 = `5f13b9ba` 의 `uefi::direct_off_machine`(LG 하위 회사 1854)·`uefi::heat_guard`(그램 16Z90S 실측 2026-12-17: 쉴 때도 4.5 GHz 로 94℃ → 65/55/48℃ 문턱).
//! 실기: 0번 LG 그램 16Z90S-GA5VK (끝내기 "잘 꺼짐", 열 85→68℃).

use drvabi::board::*;

use crate::hw::{Hw, off_sequence, starts_ci};

pub const NAME: &str = "LG gram (LG Electronics notebooks)";
pub const VERSION: u32 = 1;

/// 열 막기 문턱 (내장 `heat_guard` 와 같다): 65℃ 이상 -4, 55℃ 이상 -2, 48℃ 아래 +1
const HI_C: i32 = 65;
const MID_C: i32 = 55;
const LO_C: i32 = 48;

fn lg_sub(s: u32) -> bool {
    s != 0xFFFF_FFFF && s & 0xFFFF == 0x1854
}

/// 이 PC 가 LG 인가: SMBIOS 제조사 "LG Electronics" 이거나 호스트 브리지·소리 장치의 하위 회사가 LG(1854)
pub fn probe(f: &BoardFacts) -> Option<BoardPlan> {
    let smbios = starts_ci(cstr(&f.smbios_vendor), b"LG Electronics");
    if !(smbios || lg_sub(f.sub_host) || lg_sub(f.sub_audio)) {
        return None;
    }
    Some(BoardPlan { flags: PLAN_THERMAL, off_mode: OFF_DIRECT_CLEAR, off_wait_ms: 2000, ..BoardPlan::EMPTY })
}

/// 끝내기: 직접 끄기 순서 (전원 레지스터를 모르면 아무것도 안 하고 내장 순서로 돌려보낸다)
pub fn power_off(h: &mut dyn Hw, i: &OffInfo) -> i32 {
    if i.cnt[0] == 0 {
        return OFF_NOT_MINE;
    }
    h.log(format_args!("BOARD LG: direct off"));
    off_sequence(h, i);
    OFF_DONE
}

/// 열 막기 한 걸음 (순수 계산): 새 클럭 상한. 입력이 말이 안 되면 `None` (코어 기본)
pub fn thermal(t: &ThermIn, _budget_us: u32) -> Option<u32> {
    if t.floor == 0 || t.floor > t.top || t.top > 255 || t.now > 255 {
        return None;
    }
    let now = t.now;
    let next = if t.temp_c >= HI_C {
        now.saturating_sub(4)
    } else if t.temp_c >= MID_C {
        now.saturating_sub(2)
    } else if t.temp_c < LO_C {
        now + 1
    } else {
        now
    };
    Some(next.clamp(t.floor, t.top))
}

/// 이 PC 에는 무선 스위치 일이 없다 (할 수 없음)
pub fn wifi_switch(_h: &mut dyn Hw, _op: u32) -> i32 {
    -1
}

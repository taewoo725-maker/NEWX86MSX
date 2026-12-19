// made in Kim.T.W. 수정일 : 2026-12-19
//! Lenovo V14-ARE (82DQ, AMD Renoir) 고유 부분: 이 PC 인지 가리기, 직접 끄기.
//!
//! 바탕: 0.5.8 = `5f13b9ba` 의 `uefi::direct_off_machine` (Lenovo 하위 회사 17AA — 2번 회사 노트북 12/18 "잘 꺼짐"으로 더함).
//! 집 1번 V14 는 같은 규칙에 걸리지만 **실기 끝내기 확인 전** — 이 블록이 `_v1` 이라 그 결과를 보고 `_v2` 에서 V14 만 빼거나 순서를 바꾼다.
//! 열 막기는 AMD 라 온도를 못 읽어 하지 않는다 (코어 기본).

use drvabi::board::*;

use crate::hw::{Hw, contains_ci, off_sequence, starts_ci};

pub const NAME: &str = "Lenovo V14-ARE (82DQ)";
pub const VERSION: u32 = 1;

/// SMBIOS 제조사 LENOVO 이고, 제품 "82DQ…" 이거나 버전 글에 "V14" 가 있는 PC
pub fn probe(f: &BoardFacts) -> Option<BoardPlan> {
    if !starts_ci(cstr(&f.smbios_vendor), b"LENOVO") {
        return None;
    }
    if !(starts_ci(cstr(&f.smbios_product), b"82DQ") || contains_ci(cstr(&f.smbios_version), b"V14")) {
        return None;
    }
    Some(BoardPlan { off_mode: OFF_DIRECT_CLEAR, off_wait_ms: 2000, ..BoardPlan::EMPTY })
}

/// 끝내기: 직접 끄기 순서 (전원 레지스터를 모르면 아무것도 안 하고 내장 순서로 돌려보낸다)
pub fn power_off(h: &mut dyn Hw, i: &OffInfo) -> i32 {
    if i.cnt[0] == 0 {
        return OFF_NOT_MINE;
    }
    h.log(format_args!("BOARD LENOVO_V14: direct off"));
    off_sequence(h, i);
    OFF_DONE
}

/// 열 막기는 코어 기본 (AMD)
pub fn thermal(_t: &ThermIn, _budget_us: u32) -> Option<u32> {
    None
}

/// 이 PC 에는 무선 스위치 일이 없다 (RTL8822CE 는 EC 를 만지지 않고 되고 있다)
pub fn wifi_switch(_h: &mut dyn Hw, _op: u32) -> i32 {
    -1
}

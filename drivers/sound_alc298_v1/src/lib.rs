// made in Kim.T.W. 수정일 : 2026-12-19
//! 소리 드라이버 블록 ALC298_v1 — Realtek ALC298 (코덱 10EC:0298) 뒤의 스피커 앰프(2개·4개)를 켜고 끄는 준비를 **얼린** 판.
//!
//! 표(`QUIRKS`)·앰프 값(`amp`)은 0.5.8 (= 커밋 1cdbff1e, 시험판 usbfix-1217i) 의 `hal/src/hda_core.rs`·`hda_amp.rs` 를 그대로 옮긴 것이다.
//! 앰프 값 출처는 리눅스 `alc269.c` (GPL-2.0-or-later, `THIRD-PARTY-NOTICES.txt`). 실기에서 귀로 확인한 것은 LG gram 16Z90S (1854:051E) 하나뿐,
//! 나머지 12 SSID 는 리눅스 값을 옮긴 것이다 (실기 전).
//!
//! 이 블록이 하는 일: `init` = 내장 표의 `on_open`(앰프 켜기), `close` = `on_close`(앰프 끄기). 보내는 verb 는 내장 표와 한 바이트도 다르지 않다
//! (호스트의 `verb_trace` 시험이 71 개 기록으로 확인). 소리가 나는 길(링·DMA·섞기)은 만지지 못한다 — 호스트가 verb 만 주기 때문.
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `ALC298_v2` 를 새로 만들어 `_v1` 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod amp;
#[allow(unsafe_code)]
pub mod abi;

/// 코덱 ID (벤더 10EC + 장치 0298)
pub const VID: u32 = 0x10EC_0298;

/// 앰프 표 한 줄: (서브시스템 ID, 앰프 수, 기종 이름) — 1cdbff1e `hda_core::QUIRKS` 와 같은 줄·같은 순서
pub const QUIRKS: [(u32, u8, &str); 13] = [
    (0x1854_0488, 4, "LG gram 16Z90R"),
    (0x1854_0489, 4, "LG gram 16Z90R-A"),
    (0x1854_048A, 4, "LG gram 17ZD90R"),
    (0x1854_0554, 2, "LG gram 16Z90TR"),
    (0x1854_0490, 4, "LG gram Style 14"),
    (0x1854_051E, 4, "LG gram 16Z90S"),
    (0x144D_C1AC, 2, "Galaxy Book2 Pro 360"),
    (0x144D_C870, 2, "Galaxy Book2 Pro"),
    (0x144D_C872, 2, "Galaxy Book2 Pro"),
    (0x144D_C886, 4, "Galaxy Book3 Pro"),
    (0x144D_C1CA, 4, "Galaxy Book3 Pro 360"),
    (0x144D_C1CB, 4, "Galaxy Book3 Pro 360"),
    (0x144D_C1CC, 4, "Galaxy Book3 Ultra"),
];

/// (코덱 ID, SSID) 로 앰프 수 찾기
pub fn amps_for(vid: u32, ssid: u32) -> Option<u8> {
    if vid != VID {
        return None;
    }
    QUIRKS.iter().find(|q| q.0 == ssid).map(|q| q.1)
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;

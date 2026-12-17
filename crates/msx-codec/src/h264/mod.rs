// made in Kim.T.W. 수정일 : 2026-11-28
//! h264bsd(Android 에서 뽑은 Apache-2.0 H.264 Baseline 해독기, 9.0.23 `third_party/h264bsd`)의 Rust 이식 — 기획안 §8-26 R3.
//! 이 판에는 파싱 쪽(R3a): 비트 읽기·NAL 꺼내기·지수 골룸·SPS·VUI·PPS 가 들어 있다. 규칙은 C 와 같은 정수 연산·같은 검사·같은 오류 판정을 따른다.
//! (원본은 Apache License 2.0 — 이 이식도 같은 조건으로 두며 원본 저작권 표시는 `rust/vendor` 가 아니라 `ref/v9.0.23/.../h264bsd/LICENSE.md` 에 있다.)
//!
//! 메모리: 원본은 고정 영역 할당기를 썼다. 여기서는 모자라는 곳만 호출 쪽이 주는 작업 영역(`&mut [u8]`)에서 자르고, 작은 것은 구조체 안 배열로 둔다(해제 없음).

#![allow(clippy::needless_range_loop, clippy::manual_is_multiple_of, clippy::precedence, clippy::needless_late_init, clippy::manual_div_ceil, clippy::manual_range_contains, clippy::implicit_saturating_sub, clippy::manual_checked_ops, clippy::let_and_return, clippy::too_many_arguments, clippy::manual_clamp, clippy::collapsible_if, clippy::if_same_then_else)] // 원본 C 의 모양을 그대로 따름

pub mod adapter;
pub mod bits;
pub mod cavlc;
pub mod cavlc_tables;
pub mod deblock;
pub mod decoder;
pub mod dpb;
pub mod image;
pub mod inter;
pub mod intra;
pub mod macroblock_layer;
pub mod mb_decode;
pub mod neighbour;
pub mod poc;
pub mod pps;
pub mod reconstruct;
pub mod slice_group_map;
pub mod slice_header;
pub mod sps;
pub mod transform;
pub mod vui;

/// 원본 `HANTRO_OK`/`HANTRO_NOK` 와 같은 값 (0 = 성공)
pub const OK: u32 = 0;
pub const NOK: u32 = 1;
/// 휘도 양자화 값 → 색차 양자화 값 (원본 `h264bsdQpC`)
pub const QP_C: [u32; 52] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
];
/// 잔차 블록이 비었음을 나타내는 첫 계수 값 (원본 `EMPTY_RESIDUAL_INDICATOR`)
pub const EMPTY_RESIDUAL: i32 = 0xFF_FFFF;
pub const MEMORY_ALLOCATION_ERROR: u32 = 0xFFFF;
pub const PARAM_SET_ERROR: u32 = 0xFFF0;
pub const END_OF_STREAM: u32 = 0xFFFF_FFFF;

pub const MAX_NUM_REF_PICS: u32 = 16;
pub const MAX_NUM_SLICE_GROUPS: u32 = 8;
pub const MAX_NUM_SEQ_PARAM_SETS: u32 = 32;
pub const MAX_NUM_PIC_PARAM_SETS: u32 = 256;

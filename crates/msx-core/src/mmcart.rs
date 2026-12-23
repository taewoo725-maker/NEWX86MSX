// made in Kim.T.W. 수정일 : 2026-12-23
//! X86 Multimedia 카트리지의 **자체 화면**: 영상(MP4·MOV·MKV·AVI)을 카트리지가 자기 RGB 그림 버퍼에 직접 그린다 — OPEN 의 P4 = 15 ([`P4_CART`]).
//! 영상 중 MSX 의 VDP·VRAM·팔레트·R#20·포트 9Ch 는 **읽지도 쓰지도 않는다**(그래서 MSX1·V9938·V9958·V9968 이 모두 같다). 셸은 이 버퍼를 읽기만 해 그림 칸에 올리고(`seq` 가 바뀔 때만),
//! 영상이 끝나거나 STOP·리셋이 오면 `active` 가 꺼져 MSX 화면으로 돌아간다. 글자 줄·표시줄·일시정지 표시는 [`crate::mmosd`] 가 이 버퍼에 그린다(논리 상자 256×240 기준).
//!
//! 크기는 코어(일꾼) 수에 따라 갈린다([`pick`]): 일꾼이 있으면 큰 화면 640×480, 혼자면 작은 화면 384×240 (코어 적은 PC 에서 큰 화면을 매 프레임 만들고 올리는 값을 아끼려고).
//! 두 크기 모두 4:3 로 보이는 화면이라 해독 그림을 비율대로 넣고 남는 곳은 검정 띠가 된다. 버퍼는 호출 쪽(껍데기)이 부팅 때 잡아 빌려 준다 ([`crate::msx::enable_mmcart`]).

use crate::mmbar::BarState;
use crate::mmosd;
use crate::mmplay::Mp4Engine;
use crate::mp4conv::Duo;
use msx_types::Rgb32;

/// OPEN 의 P4 에 쓰는 "카트리지 자체 화면" 번호 (0Fh)
pub const P4_CART: i32 = 15;

/// 작은 화면 (일꾼이 없을 때): V9990 B2 길과 같은 384×240 (점이 가로로 넓은 4:3)
pub const SMALL_W: usize = 384;
pub const SMALL_H: usize = 240;
pub const SMALL_N: usize = SMALL_W * SMALL_H;
/// 큰 화면 (일꾼이 있을 때): 640×480 (정사각 점 4:3)
pub const LARGE_W: usize = 640;
pub const LARGE_H: usize = 480;
pub const LARGE_N: usize = LARGE_W * LARGE_H;

/// EXTCAP 끝 바이트(caps2): bit0 자체 화면 있음 · bit1 큰 화면 가능(버퍼가 크고 일꾼이 있음) · bit2 UI 층(이번 판은 늘 꺼짐) · bit3 SUPERIMPOSE 가능 (OPEN P4 = 16, [`crate::mmvid::P4_SUPER`])
pub const CAP2_SCREEN: u8 = 1;
pub const CAP2_LARGE: u8 = 2;
pub const CAP2_UI: u8 = 4;
pub const CAP2_SUPER: u8 = 8;
/// caps2 bit4 (10h): 재생 중 PC 의 Q 키로 보기를 바꿀 수 있음 (보통 → 슈퍼임포즈 → 노트북 화면 전체 → 보통 …). 키는 에뮬레이터가 받고 MSX 로는 안 감 — 프로그램은 안내만 보이면 됨
pub const CAP2_VIEWKEY: u8 = 0x10;
/// 자체 화면으로 연 영상의 화면 번호 (OPEN 의 P4, [`crate::mmplay::Mp4Engine::video_scr`])
pub const CART_SCR: i32 = 15;

/// 자체 화면 상태 (영상 카트리지 [`crate::mmvid::MmVid`] 안에 있고, 그림 점은 호출 쪽이 빌려 주는 버퍼에 있음)
#[derive(Clone, Copy, Debug, Default)]
pub struct CartScreen {
    /// 영상을 이 화면으로 내보내는 중 (OPEN 성공 ~ 끝·STOP·리셋)
    pub active: bool,
    /// 지금 쓰는 크기 (점)
    pub w: u32,
    pub h: u32,
    /// 새 그림마다 (그리고 켜짐·꺼짐마다) 늘어남 — 셸이 "바뀌었나"를 이것으로 안다
    pub seq: u32,
    /// 셸이 알려 준 그림 칸 크기 (0 = 모름) — 칸이 작으면 큰 화면을 만들 까닭이 없음
    pub target_w: u32,
    pub target_h: u32,
}

impl CartScreen {
    pub const fn new() -> Self {
        Self { active: false, w: 0, h: 0, seq: 0, target_w: 0, target_h: 0 }
    }

    /// 켬: 크기를 정함 (`seq` 가 늘어 셸이 새로 그림)
    pub fn begin(&mut self, w: usize, h: usize) {
        self.active = true;
        self.w = w as u32;
        self.h = h as u32;
        self.seq = self.seq.wrapping_add(1);
    }

    /// 끔 (켜져 있었으면 `seq` 를 늘려 셸이 MSX 화면으로 돌아가게 함). 크기 힌트는 그대로
    pub fn end(&mut self) {
        if self.active {
            self.active = false;
            self.seq = self.seq.wrapping_add(1);
        }
    }
}

/// 버퍼(점 수 `buf_len`)·일꾼 유무·그림 칸 힌트(`target`, 0 = 모름)로 화면 크기를 고른다. 버퍼가 작은 화면에도 모자라면 `None` (자체 화면 없음)
pub fn pick(buf_len: usize, workers: bool, target: (u32, u32)) -> Option<(usize, usize)> {
    if buf_len < SMALL_N {
        return None;
    }
    let small_target = target.0 != 0 && target.0 as usize <= SMALL_W + SMALL_W / 4; // 칸이 작으면 큰 화면은 헛수고
    if workers && buf_len >= LARGE_N && !small_target { Some((LARGE_W, LARGE_H)) } else { Some((SMALL_W, SMALL_H)) }
}

/// 큰 화면이 가능한가 (EXTCAP caps2 bit1)
pub fn large_ok(buf_len: usize, workers: bool) -> bool {
    workers && buf_len >= LARGE_N
}

/// 마지막 해독 그림 + 글자 줄·표시줄을 `buf`(`w`×`h` 점)에 그린다 (`mmv9::frame_bar` 의 VDP·V9990 없는 짝). 그림이 아직 없으면 `false` (버퍼는 그대로).
/// 바깥 띠·글자 줄 바탕은 검정. 작은 화면(혼자)은 빠른 변환(`quick`)을 씀. 이름표(SCRn)는 VDP 화면 이름이라 자체 화면에는 없음
pub fn frame_cart(buf: &mut [u32], w: usize, h: usize, ov: Option<&[u8]>, bar: Option<&BarState>, eng: &dyn Mp4Engine, par: Option<&dyn Duo>) -> bool {
    let n = w * h;
    if w < 2 || h < 2 || buf.len() < n {
        return false;
    }
    if !eng.rgb32_par(msx_simd::as_rgb32_mut(&mut buf[..n]), w as i32, h as i32, w, w < LARGE_W, Rgb32::new(0), par) {
        return false;
    }
    mmosd::paint(&mut buf[..n], w, h, ov, bar, None, 0);
    true
}


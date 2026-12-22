// made in Kim.T.W. 수정일 : 2026-12-22
//! 영상 위에 얹는 화면 표시(OSD): X86MV 가 보낸 글자 줄(4096바이트)·파란 표시줄·이름표·일시정지 큰 표시를 RGB 그림(`0x00RRGGBB`)에 그린다.
//! 처음에는 V9990 길([`crate::mmv9`])에만 있던 그리기를 그림 크기(`w`×`h`)에 매이지 않게 옮긴 것 — V9990 길(384×240·768×240)과 카트리지 자체 화면([`crate::mmcart`])이 같이 쓴다.
//! 좌표는 늘 **256×240 논리 상자**(위 24줄·아래 40줄이 글자 줄, 아래 20줄이 표시줄) 기준이고, 그림이 그보다 크거나 작으면 가로·세로를 같은 비율로 늘이거나 줄여 그린다.
//! `h` = 240 이면 옛 V9990 길과 바이트까지 같은 그림이 나온다(시험이 옛 그리기 복사본과 맞춰 봄).

use crate::mmbar::{self, BADGE_H, BADGE_W, BADGE_X, BarState, MMBAR_H, MMBAR_W, NONE, SIGN_H, SIGN_W, SIGN_X};

/// 논리 상자의 높이 (줄). 가로는 [`MMBAR_W`] = 256
pub const LOGICAL_H: usize = 240;

/// 글자 줄 바탕 초록 (0x00RRGGBB)
const OVL_GREEN: u32 = 0x10_D040;

/// 파란 표시줄: mmbar 의 칸 역할(어둠·밝음·막대·글자)을 RGB 로
const BAR_RGB: [u32; 4] = [0x00_0000, 0xFF_FFFF, 0x28_50D8, 0xFF_FFFF];

/// 그림 줄 `y`(0..h) 가 논리 상자의 몇째 줄인가
fn lrow(y: usize, h: usize) -> usize {
    y * LOGICAL_H / h
}

/// 글자 줄(X86MV 가 보낸 4096바이트)을 RGB 위에: 위 24줄·아래 40줄, 가로 256칸을 `w` 폭으로 늘림, 색 0=검정 1=흰색
fn ovl(rgb: &mut [u32], w: usize, h: usize, ov: &[u8], bg: u32) {
    for y in 0..h {
        let ly = lrow(y, h);
        let blk: i32 = if ly < 24 {
            (ly >> 3) as i32
        } else if ly >= LOGICAL_H - 40 {
            3 + ((ly - (LOGICAL_H - 40)) >> 3) as i32
        } else {
            -1
        };
        if blk < 0 {
            continue;
        }
        let row = &mut rgb[y * w..y * w + w];
        for (x, p) in row.iter_mut().enumerate() {
            let sx = x * 256 / w;
            let ix = blk as usize * 256 + (sx >> 3) * 8 + (ly & 7);
            let cb = ov[2048 + ix];
            let on = (ov[ix] >> (7 - (sx & 7))) & 1;
            let lit = if on != 0 { cb >> 4 } else { cb & 15 };
            *p = if lit != 0 { OVL_GREEN } else { bg };
        }
    }
}

fn paint_bar(rgb: &mut [u32], w: usize, h: usize, st: &BarState) {
    let mut roles: mmbar::Roles = [[0; MMBAR_W]; MMBAR_H];
    mmbar::render(st, &mut roles);
    for y in 0..h {
        let ly = lrow(y, h);
        if ly < LOGICAL_H - MMBAR_H {
            continue;
        }
        let j = ly - (LOGICAL_H - MMBAR_H);
        let row = &mut rgb[y * w..y * w + w];
        for (x, p) in row.iter_mut().enumerate() {
            *p = BAR_RGB[usize::from(roles[j][x * MMBAR_W / w] & 3)];
        }
    }
}

/// 이름표(글자 줄 아래 28줄째, `badge` 가 `Some(화면 번호)` 일 때만)와 일시정지 큰 표시(가운데)
fn paint_overlay(rgb: &mut [u32], w: usize, h: usize, badge: Option<i32>, st: &BarState) {
    if let Some(scr) = badge {
        let mut b: mmbar::Badge = [[0; BADGE_W]; BADGE_H];
        mmbar::badge(scr, &mut b);
        for y in 0..h {
            let ly = lrow(y, h);
            if !(28..28 + BADGE_H).contains(&ly) {
                continue;
            }
            let j = ly - 28;
            for x in BADGE_X * w / 256..(BADGE_X + BADGE_W) * w / 256 {
                let i = (x * 256 / w) as i32 - BADGE_X as i32;
                if i < 0 || i >= BADGE_W as i32 || b[j][i as usize] == NONE {
                    continue;
                }
                rgb[y * w + x] = BAR_RGB[usize::from(b[j][i as usize] & 3)];
            }
        }
    }
    if st.paused {
        let mut sign: mmbar::Sign = [[0; SIGN_W]; SIGN_H];
        mmbar::sign(&mut sign);
        let top = LOGICAL_H / 2 - 20;
        for y in 0..h {
            let ly = lrow(y, h);
            if !(top..top + SIGN_H).contains(&ly) {
                continue;
            }
            let j = ly - top;
            for x in SIGN_X * w / 256..(SIGN_X + SIGN_W) * w / 256 {
                let i = (x * 256 / w) as i32 - SIGN_X as i32;
                if i < 0 || i >= SIGN_W as i32 || sign[j][i as usize] == NONE {
                    continue;
                }
                rgb[y * w + x] = BAR_RGB[usize::from(sign[j][i as usize] & 3)];
            }
        }
    }
}

/// 영상 그림 `rgb`(`w`×`h` 점, 줄 간격 `w`) 위에 글자 줄·표시줄·이름표·일시정지 표시를 그린다 (옛 `mmv9::frame_bar` 의 그리기 부분).
/// `ov` = 글자 줄(켜졌을 때), `bar` = 표시줄 상태(없으면 표시줄 없음), `badge` = 이름표에 쓸 화면 번호(`None` 이면 이름표 없음), `bg` = 글자 줄 바탕 색 0x00RRGGBB.
/// 파란 표시줄이 있으면 옛 초록 글자 줄은 얹지 않고, 이름표는 글자 줄이 켜졌을 때만 낸다 (꺼지면 영상을 가리지 않음)
pub fn paint(rgb: &mut [u32], w: usize, h: usize, ov: Option<&[u8]>, bar: Option<&BarState>, badge: Option<i32>, bg: u32) {
    if w == 0 || h == 0 || rgb.len() < w * h {
        return;
    }
    if let (Some(o), None) = (ov, bar) {
        ovl(rgb, w, h, o, bg);
    }
    if let (Some(_), Some(b)) = (ov, bar) {
        paint_bar(rgb, w, h, b);
    }
    if let Some(b) = bar {
        paint_overlay(rgb, w, h, if ov.is_some() { badge } else { None }, b);
    }
}


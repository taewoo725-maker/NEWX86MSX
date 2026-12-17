// made in Kim.T.W. 수정일 : 2026-12-06
//! 하드디스크 모양 그림 — 가상 하드 탐색기의 케이스 줄과 오른쪽 정보판 (시안 2026-12-06).
//! 원판의 돌아가는 모양은 `step` (0~15, 한 바퀴 16 칸) 으로 그린다 — 그 자리만 다시 그려 움직이게 한다.

use crate::overlay::Canvas;
use crate::status;

/// 한 바퀴를 16 칸으로 나눈 (cos, sin) × 256, 0 = 위쪽에서 시계 방향
const ANG: [(i32, i32); 16] = [
    (0, -256),
    (98, -237),
    (181, -181),
    (237, -98),
    (256, 0),
    (237, 98),
    (181, 181),
    (98, 237),
    (0, 256),
    (-98, 237),
    (-181, 181),
    (-237, 98),
    (-256, 0),
    (-237, -98),
    (-181, -181),
    (-98, -237),
];

pub const PLATTER_STEPS: u32 = 16;

/// 색 한 벌: 케이스 선, 케이스 바탕, 원판 바탕, 원판 선, 표식·팔
#[derive(Clone, Copy)]
pub(crate) struct Tone {
    pub line: [u8; 3],
    pub fill: [u8; 3],
    pub plat: [u8; 3],
    pub ring: [u8; 3],
    pub mark: [u8; 3],
    pub hub: [u8; 3],
}

pub(crate) fn disc(c: &mut Canvas<'_>, cx: u32, cy: u32, r: u32, color: [u8; 3]) {
    if r == 0 {
        return;
    }
    status::rrect(
        c,
        cx.saturating_sub(r),
        cy.saturating_sub(r),
        2 * r,
        2 * r,
        r,
        color,
    );
}

/// 굵은 선분 (끝이 둥근 막대). 좌표·굵기는 화면 점
pub(crate) fn thick_line(
    c: &mut Canvas<'_>,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    width: u32,
    color: [u8; 3],
) {
    let rgb = crate::ui::rgb(color);
    let half = (width as i64 * 16) / 2;
    let (minx, maxx) = (x0.min(x1) - width as i32 - 1, x0.max(x1) + width as i32 + 1);
    let (miny, maxy) = (y0.min(y1) - width as i32 - 1, y0.max(y1) + width as i32 + 1);
    let (ax, ay, bx, by) = (
        i64::from(x0) * 16,
        i64::from(y0) * 16,
        i64::from(x1) * 16,
        i64::from(y1) * 16,
    );
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    for py in miny.max(0)..=maxy {
        for px in minx.max(0)..=maxx {
            let (cx, cy) = (i64::from(px) * 16 + 8, i64::from(py) * 16 + 8);
            let t = if len2 == 0 {
                0
            } else {
                (((cx - ax) * dx + (cy - ay) * dy) * 256 / len2).clamp(0, 256)
            };
            let (ex, ey) = (cx - ax - dx * t / 256, cy - ay - dy * t / 256);
            let dist = ((ex * ex + ey * ey) as u64).isqrt() as i64;
            let a = (half + 8 - dist).clamp(0, 16);
            if a > 0 && px >= 0 && py >= 0 {
                c.blend(px as u32, py as u32, (a * 255 / 16) as u32, rgb);
            }
        }
    }
}

/// 원판 (가운데 `cx, cy`, 반지름 `r`): 바깥 선, 안쪽 동심원 둘, 돌아가는 표식과 살 둘, 가운데 축
#[allow(clippy::too_many_arguments)]
pub(crate) fn platter(
    c: &mut Canvas<'_>,
    cx: u32,
    cy: u32,
    r: u32,
    step: u32,
    tone: Tone,
    line_w: u32,
    detail: bool,
) {
    disc(c, cx, cy, r, tone.ring);
    disc(c, cx, cy, r.saturating_sub(line_w), tone.plat);
    if detail {
        let faint = tone.ring;
        for k in [2u32, 1] {
            let rr = r * k / 3;
            disc(c, cx, cy, rr, faint);
            disc(c, cx, cy, rr.saturating_sub(1), tone.plat);
        }
    }
    // 돌고 있다는 표시: 가장자리 가까이를 도는 작은 점 하나 (살·막대는 그리지 않음 — 단순한 동심원 모양)
    let a = ANG[(step & 15) as usize];
    let (mx, my) = (
        (cx as i32 + a.0 * (r * 78 / 100) as i32 / 256) as u32,
        (cy as i32 + a.1 * (r * 78 / 100) as i32 / 256) as u32,
    );
    disc(c, mx, my, (r / 11).max(2), tone.mark);
    disc(c, cx, cy, (r / 7).max(2), tone.hub);
}

/// 정보판의 큰 하드디스크 그림 (폭 `w`, 높이 = 폭 × 120 / 260): 돌려줌 = 높이.
/// `hard` 가 아니면 점선 느낌의 빈 하드(선만, 원판 멈춤). 글자 칸은 `label` (용량 또는 "하드 아님") 을 `draw_label` 로 그린다
#[allow(clippy::too_many_arguments)]
pub(crate) fn art(
    c: &mut Canvas<'_>,
    x: u32,
    y: u32,
    w: u32,
    hard: bool,
    step: u32,
    tone: Tone,
    bg: [u8; 3],
    draw_label: &mut dyn FnMut(&mut Canvas<'_>, u32, u32, u32, u32),
) -> u32 {
    let s = |v: u32| (v * w + 130) / 260;
    let h = s(120);
    // 바탕을 먼저 지워서 (움직일 때 그 자리만 다시 그림) 지난 모양이 남지 않게
    status::rrect(c, x, y, w, h, s(12), bg);
    let t = s(2).max(1);
    status::rrect(c, x + s(8), y + s(8), s(244), s(104), s(12), tone.line);
    status::rrect(
        c,
        x + s(8) + t,
        y + s(8) + t,
        s(244).saturating_sub(2 * t),
        s(104).saturating_sub(2 * t),
        s(12).saturating_sub(t),
        tone.fill,
    );
    platter(
        c,
        x + s(78),
        y + s(60),
        s(42),
        if hard { step } else { 0 },
        tone,
        t,
        true,
    );
    // 읽기 팔: 돌 때 살짝 흔들림
    let sway = if hard {
        ANG[((step * 2) & 15) as usize].1 * 5 / 256
    } else {
        0
    };
    let (px, py) = ((x + s(180)) as i32, (y + s(24)) as i32);
    let (tx, ty) = ((x + s(128)) as i32, (y + s(52)) as i32 + s(1) as i32 * sway);
    thick_line(c, px, py, tx, ty, s(5).max(2), tone.mark);
    disc(c, px as u32, py as u32, s(7), tone.hub);
    draw_label(c, x + s(150), y + s(82), s(90), s(22));
    if hard {
        disc(c, x + s(232), y + s(26), s(5), crate::browse_ui::OK);
    }
    h
}

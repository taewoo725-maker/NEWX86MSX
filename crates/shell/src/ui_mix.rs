// made in Kim.T.W. 수정일 : 2026-12-03
//! 새 인터페이스(시안 `Mixer`·`MidiMix`·`Input`·`Video`)의 공통 조각: 띠 바탕, 페이더, 계기, 켜기 단추, 탭 줄, 값 줄, 구역 머리, 스위치, 가로 막대.
//! 치수는 시안의 1280×800 기준 점 (`Scale::p`).

use crate::browse_ui::{
    ACC, BADTXT, CARD, CHIP, CHIPLINE, DARK, LINE, OK, ON_ACC, SEL, Scale, TEXT, THUMB, boxed, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::uifont::{self, Face};

/// 막대 채움 (시안 `#4b8bff`)
pub(crate) const FILL: [u8; 3] = [0x4b, 0x8b, 0xff];
/// 고른 띠 바탕
pub(crate) const STRIPSEL: [u8; 3] = [0x2f, 0x3a, 0x78];
/// 구역 머리 글
pub(crate) const SECTION: [u8; 3] = [0x6e, 0xa0, 0xff];
/// 고른 값 글 (노랑)
pub(crate) const VALUE: [u8; 3] = [0xff, 0xd0, 0x7a];
pub(crate) const BAD: [u8; 3] = [0xff, 0x5a, 0x5f];
pub(crate) const YELLOW: [u8; 3] = [0xff, 0xd2, 0x3f];

/// 칸 `(x, w)` 가운데에 글
#[allow(clippy::too_many_arguments)]
pub(crate) fn center(
    c: &mut Canvas<'_>,
    face: Face,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    s: &str,
    px: u32,
    color: [u8; 3],
) {
    let tw = uifont::width(face, s, px).min(w);
    uifont::draw(c, face, x + (w - tw) / 2, y, h, s, px, color, w);
}

/// 띠 바탕 (고르면 호박색 테두리)
pub(crate) fn strip(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32, sel: bool) {
    boxed(
        c,
        x,
        y,
        w,
        h,
        k.p(12),
        k.line(),
        if sel { ACC } else { LINE },
        if sel { STRIPSEL } else { DARK },
    );
}

/// 세로 페이더: 홈 6 · 채움 · 손잡이 34×14. `cx` = 가운데, `vol` 0~100
#[allow(clippy::too_many_arguments)]
pub(crate) fn fader(
    c: &mut Canvas<'_>,
    k: Scale,
    cx: u32,
    y: u32,
    h: u32,
    vol: u8,
    mute: bool,
    fill: [u8; 3],
    knob: [u8; 3],
) {
    let p = |v: u32| k.p(v);
    let tx = cx.saturating_sub(p(3));
    rrect(c, tx, y, p(6), h, p(3), CHIP);
    let fh = h * u32::from(vol.min(100)) / 100;
    if fh > 0 {
        rrect(
            c,
            tx,
            y + h - fh,
            p(6),
            fh,
            p(3),
            if mute { CHIPLINE } else { fill },
        );
    }
    let (kw, kh) = (p(34), p(14));
    let ky = (y + h - fh).saturating_sub(p(7)).min(y + h - kh);
    rrect(
        c,
        cx.saturating_sub(kw / 2),
        ky + p(2),
        kw,
        kh,
        p(5),
        [0x14, 0x17, 0x34],
    );
    rrect(
        c,
        cx.saturating_sub(kw / 2),
        ky,
        kw,
        kh,
        p(5),
        if mute { THUMB } else { knob },
    );
}

/// 세로 LED 계기: `level` 0~1000
pub(crate) fn meter(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, h: u32, level: u32) {
    let segs = 20u32;
    let lit = level.min(1000) * segs / 1000;
    for g in 0..segs {
        let (a, b) = (h * g / segs, h * (g + 1) / segs);
        let color = if g >= lit {
            LINE
        } else if g >= 17 {
            BAD
        } else if g >= 13 {
            YELLOW
        } else {
            OK
        };
        rect(
            c,
            x,
            y + h - b,
            k.p(5),
            (b - a).saturating_sub(k.p(2).max(1)).max(1),
            color,
        );
    }
}

/// 켜기 단추 `● ON` / `● OFF`. `ring` = 고른 칸 표시
#[allow(clippy::too_many_arguments)]
pub(crate) fn onoff(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    w: u32,
    mute: bool,
    ring: bool,
    bg: [u8; 3],
) {
    let p = |v: u32| k.p(v);
    let h = p(30);
    let line = if mute { BAD } else { OK };
    if ring {
        rrect(
            c,
            x.saturating_sub(p(3)),
            y.saturating_sub(p(3)),
            w + p(6),
            h + p(6),
            p(12),
            TEXT,
        );
        rrect(
            c,
            x.saturating_sub(p(1)),
            y.saturating_sub(p(1)),
            w + p(2),
            h + p(2),
            p(10),
            bg,
        );
    }
    boxed(c, x, y, w, h, p(9), k.line(), line, bg);
    let text = if mute { "OFF" } else { "ON" };
    let color = if mute { BADTXT } else { OK };
    let tw = uifont::width(Face::Bold, text, p(12));
    let sx = x + w.saturating_sub(p(14) + tw) / 2;
    rrect(c, sx, y + (h - p(7)) / 2, p(7), p(7), p(4), line);
    uifont::draw(
        c,
        Face::Bold,
        sx + p(14),
        y,
        h,
        text,
        p(12),
        color,
        tw + p(2),
    );
}

/// 값 줄 바탕 (고르면 바탕 + 왼쪽 호박색 막대)
pub(crate) fn row_bg(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32, sel: bool) {
    if sel {
        rrect(c, x, y, w, h, k.p(8), SEL);
        rrect(
            c,
            x,
            y + k.p(6),
            k.p(4),
            h.saturating_sub(k.p(12)),
            k.p(2),
            ACC,
        );
    }
}

/// 구역 머리: 파란 작은 글 + 아래 선. 차지하는 높이 = 40 (위 8 · 머리 28 · 아래 4)
#[allow(clippy::too_many_arguments)]
pub(crate) fn section(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    w: u32,
    label: &str,
    color: [u8; 3],
) {
    let p = |v: u32| k.p(v);
    uifont::draw(
        c,
        Face::Semi,
        x + p(4),
        y + p(8),
        p(28),
        label,
        p(11),
        color,
        w,
    );
    rect(c, x, y + p(36), w, k.line(), LINE);
}

/// 스위치 44×24
pub(crate) fn switch(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, on: bool) {
    let p = |v: u32| k.p(v);
    rrect(c, x, y, p(44), p(24), p(12), if on { ACC } else { CHIP });
    rrect(
        c,
        if on { x + p(44 - 3 - 18) } else { x + p(3) },
        y + p(3),
        p(18),
        p(18),
        p(9),
        if on { ON_ACC } else { TEXT },
    );
}

/// 키 칩(고정폭 글). `hot` = 호박색. `right` 에 오른쪽 끝을 맞춘다. 돌려줌 = 폭
#[allow(clippy::too_many_arguments)]
pub(crate) fn chip_right(
    c: &mut Canvas<'_>,
    k: Scale,
    right: u32,
    y: u32,
    h: u32,
    s: &str,
    hot: bool,
) -> u32 {
    let p = |v: u32| k.p(v);
    let w = uifont::width(Face::Mono, s, p(12)) + p(22);
    let (x, cy) = (right.saturating_sub(w), y + h.saturating_sub(p(22)) / 2);
    boxed(
        c,
        x,
        cy,
        w,
        p(22),
        p(6),
        k.line(),
        if hot { ACC } else { CHIPLINE },
        if hot { ACC } else { CHIP },
    );
    center(
        c,
        Face::Mono,
        x,
        cy,
        w,
        p(22),
        s,
        p(12),
        if hot { ON_ACC } else { TEXT },
    );
    w
}

/// 띠가 놓일 몸 폭에 맞춰 띠 하나의 폭
pub(crate) fn strip_w(k: Scale, body: u32, n: u32, gap: u32) -> u32 {
    body.saturating_sub(k.p(gap) * n.saturating_sub(1)) / n.max(1)
}

/// 설명 글 상자 바탕
pub(crate) fn note_box(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
    boxed(c, x, y, w, h, k.p(10), k.line(), CARD, DARK);
}

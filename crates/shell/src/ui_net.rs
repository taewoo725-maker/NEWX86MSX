// made in Kim.T.W. 수정일 : 2026-12-19
//! 네트워크·무선 창의 새 모양이 함께 쓰는 조각 — 시안 `docs/ui_시안_20261203/Net.dc.html` 의 줄·스위치·두 칸 고르기·구역 머리·키 줄.

use crate::browse_ui::{
    ACC, CHIP, CHIPLINE, DARK, LINE, MUTED, ON_ACC, SEL, Scale, TEXT, boxed, keys, rect,
};
use crate::overlay::Canvas;
use crate::status;
use crate::uifont::{self, Face};

/// 고른 줄 바탕 + 왼쪽 호박색 막대
pub(crate) fn row_bg(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
    status::rrect(c, x, y, w, h, k.p(8), SEL);
    status::rrect(
        c,
        x,
        y + k.p(7),
        k.p(4),
        h.saturating_sub(k.p(14)),
        k.p(2),
        ACC,
    );
}

/// 켜고 끄는 스위치. `right` = 오른쪽 끝
pub(crate) fn switch(c: &mut Canvas<'_>, k: Scale, right: u32, y: u32, h: u32, on: bool) {
    let p = |v: u32| k.p(v);
    let (w, sh) = (p(44), p(24));
    let (x, sy) = (right.saturating_sub(w), y + h.saturating_sub(sh) / 2);
    status::rrect(c, x, sy, w, sh, sh / 2, if on { ACC } else { CHIP });
    let d = p(18);
    status::rrect(
        c,
        if on { x + w - d - p(3) } else { x + p(3) },
        sy + sh.saturating_sub(d) / 2,
        d,
        d,
        d / 2,
        if on { ON_ACC } else { TEXT },
    );
}

/// 두 칸 고르기. `right` = 오른쪽 끝, `at` = 지금 칸
pub(crate) fn segment(
    c: &mut Canvas<'_>,
    k: Scale,
    right: u32,
    y: u32,
    h: u32,
    labels: [&str; 2],
    at: usize,
) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let px = p(12);
    let w: [u32; 2] = core::array::from_fn(|i| uifont::width(Face::Bold, labels[i], px) + p(24));
    let (total, sh) = (w[0] + w[1] + p(6), p(28));
    let (mut x, sy) = (right.saturating_sub(total), y + h.saturating_sub(sh) / 2);
    boxed(c, x, sy, total, sh, p(9), t, LINE, DARK);
    x += p(3);
    for i in 0..2 {
        let on = i == at;
        if on {
            status::rrect(c, x, sy + p(3), w[i], sh.saturating_sub(p(6)), p(6), ACC);
        }
        let face = if on { Face::Bold } else { Face::Regular };
        let tw = uifont::width(face, labels[i], px);
        uifont::draw(
            c,
            face,
            x + w[i].saturating_sub(tw) / 2,
            sy,
            sh,
            labels[i],
            px,
            if on { ON_ACC } else { TEXT },
            tw,
        );
        x += w[i];
    }
}

/// 구역 머리 (글 + 아래 선). 차지한 높이
pub(crate) fn section(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, label: &str) -> u32 {
    let p = |v: u32| k.p(v);
    uifont::draw(
        c,
        Face::Semi,
        x + p(4),
        y + p(6),
        p(22),
        label,
        p(11),
        MUTED,
        w,
    );
    rect(c, x, y + p(29), w, k.line(), LINE);
    p(34)
}

/// 카드 아래 키 줄: 앱의 명령 줄 글을 칩으로, 넘치면 다음 줄로 (틀은 `frame` 에 키 없이 그린 뒤). `x`·`w`·`cmd_y` = [`crate::browse_ui::Frame`] 값
pub(crate) fn keybar(c: &mut Canvas<'_>, k: Scale, x: u32, w: u32, cmd_y: u32, line: &str) {
    keybar_keep(c, k, x, w, cmd_y, false, line);
}

/// [`keybar`] 와 같고, `enter` 면 Enter 조각도 칩으로 낸다 (그 줄에서 Enter 가 하는 일이 뻔하지 않을 때)
pub(crate) fn keybar_keep(c: &mut Canvas<'_>, k: Scale, x: u32, w: u32, cmd_y: u32, enter: bool, line: &str) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let mut hs = [("", ""); 12];
    let n = keys(line, &mut hs);
    let one = |key: &str, desc: &str| {
        uifont::width(Face::Mono, key, p(11))
            + p(16)
            + p(6)
            + uifont::width(Face::Regular, desc, p(12))
    };
    let (left, right, gap) = (x + p(16), x + w - p(12), p(14));
    // 설명 없는 조각("연결하는 중...")은 키가 아니라 칩을 내지 않는다
    let list = || {
        hs[..n]
            .iter()
            .filter(|h| !h.1.is_empty() && ((enter && h.0 == "Enter") || !crate::ui::obvious_key(h.0)))
    };
    let mut rows = 1u32;
    let mut kx = left;
    for (key, desc) in list() {
        let kw = one(key, desc);
        if kx + kw > right && kx > left {
            rows += 1;
            kx = left;
        }
        kx += kw + gap;
    }
    let (rh, bh) = (p(26), p(20));
    let h = (rows * rh + p(16)).max(p(42));
    let top = (cmd_y + p(42)).saturating_sub(h);
    let (ix, iw) = (x + t, w - 2 * t);
    rect(c, ix, top, iw, t, LINE);
    status::rrect(c, ix, top + t, iw, h - t, p(13), DARK);
    rect(c, ix, top + t, iw, p(14), DARK);
    let mut ky = top + h.saturating_sub(rows * rh) / 2;
    let mut kx = left;
    for (key, desc) in list() {
        if kx + one(key, desc) > right && kx > left {
            ky += rh;
            kx = left;
        }
        let kw = uifont::width(Face::Mono, key, p(11)) + p(16);
        boxed(c, kx, ky + (rh - bh) / 2, kw, bh, p(6), t, CHIPLINE, CHIP);
        uifont::draw(
            c,
            Face::Mono,
            kx + p(8),
            ky + (rh - bh) / 2,
            bh,
            key,
            p(11),
            TEXT,
            kw,
        );
        kx += kw + p(6);
        kx += uifont::draw(
            c,
            Face::Regular,
            kx,
            ky,
            rh,
            desc,
            p(12),
            MUTED,
            right.saturating_sub(kx),
        ) + gap;
    }
}

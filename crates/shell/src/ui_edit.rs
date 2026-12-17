// made in Kim.T.W. 수정일 : 2026-12-06
//! 편집 창들(키 편집기·기종 편집기·파일 관리자·이미지 만들기·가상 하드)의 새 모양이 같이 쓰는 조각 — 시안 `docs/ui_시안_20261203`.

use crate::browse_ui::{
    ACC, CARD, CHIP, CHIPLINE, DARK, Frame, HEADBG, LINE, MUTED, ON_ACC, SEL, SHADOW, Scale, TEXT,
    boxed, dim, frame, keys, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::uifont::{self, Face};

/// 값 글 색 (시안의 연노랑)
pub(crate) const VALUE: [u8; 3] = [0xff, 0xd0, 0x7a];
/// 위험 테두리
pub(crate) const RED: [u8; 3] = [0xff, 0x5a, 0x5f];

/// 키 칩 하나의 폭 (설명 포함)
fn hint_w(k: Scale, key: &str, desc: &str) -> u32 {
    uifont::width(Face::Mono, key, k.p(11))
        + k.p(14)
        + if desc.is_empty() {
            0
        } else {
            k.p(6) + uifont::width(Face::Regular, desc, k.p(12))
        }
}

/// 키 칩들을 `max` 폭 안에서 줄 바꿔 놓는다. `c` 가 없으면 줄 수만 센다
fn hint_rows(
    c: Option<&mut Canvas<'_>>,
    k: Scale,
    x: u32,
    y: u32,
    max: u32,
    hs: &[(&str, &str)],
) -> u32 {
    let p = |v: u32| k.p(v);
    let mut c = c;
    let (mut kx, mut row) = (0u32, 0u32);
    let (rh, bh) = (p(26), p(20));
    for (key, desc) in hs {
        let w = hint_w(k, key, desc);
        if kx > 0 && kx + w > max {
            row += 1;
            kx = 0;
        }
        if let Some(cv) = c.as_deref_mut() {
            let (cx, cy) = (x + kx, y + row * rh);
            let kw = uifont::width(Face::Mono, key, p(11)) + p(14);
            boxed(
                cv,
                cx,
                cy + (rh - bh) / 2,
                kw,
                bh,
                p(6),
                k.line(),
                CHIPLINE,
                CHIP,
            );
            uifont::draw(
                cv,
                Face::Mono,
                cx + p(7),
                cy + (rh - bh) / 2,
                bh,
                key,
                p(11),
                TEXT,
                kw,
            );
            uifont::draw(
                cv,
                Face::Regular,
                cx + kw + p(6),
                cy,
                rh,
                desc,
                p(12),
                MUTED,
                max.saturating_sub(kx + kw + p(6)),
            );
        }
        kx += w + p(13);
    }
    if hs.is_empty() { 0 } else { row + 1 }
}

/// 창 틀 + 앱의 키 안내 글. 칩이 한 줄에 다 안 들어가면 아래 줄을 늘린다 (`hu` = 키 줄이 한 줄일 때의 높이)
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_keys(
    c: &mut Canvas<'_>,
    k: Scale,
    wu: u32,
    hu: u32,
    title: &str,
    sub: &str,
    chip: &str,
    keybar: &str,
) -> Frame {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let mut hs = [("", ""); 12];
    let n = keys(keybar, &mut hs);
    let n = crate::browse_ui::drop_obvious(&mut hs, n);
    let max = p(wu).min(c.w).saturating_sub(p(34));
    let rows = hint_rows(None, k, 0, 0, max, &hs[..n]).max(1);
    let mut f = frame(c, k, wu, hu + (rows - 1) * 26, title, sub, chip, &[]);
    let bottom = f.cmd_y + p(42) + t;
    let bar = p(16) + rows * p(26);
    f.cmd_y = bottom.saturating_sub(t + bar);
    let (ix, iw) = (f.x + t, f.w - 2 * t);
    rect(c, ix, f.cmd_y, iw, t, LINE);
    rrect(c, ix, f.cmd_y + t, iw, bar - t, p(13), DARK);
    rect(c, ix, f.cmd_y + t, iw, p(14), DARK);
    hint_rows(Some(c), k, f.x + p(17), f.cmd_y + p(8), max, &hs[..n]);
    f
}

/// 머리 오른쪽의 호박색 칩
pub(crate) fn amber_chip(c: &mut Canvas<'_>, k: Scale, f: &Frame, s: &str) {
    let p = |v: u32| k.p(v);
    let (pw, ch) = (uifont::width(Face::Regular, s, p(12)) + p(26), p(24));
    let (x, y) = (
        (f.x + f.w).saturating_sub(p(21) + pw),
        f.y + (f.head - ch) / 2,
    );
    boxed(c, x, y, pw, ch, ch / 2, k.line(), ACC, DARK);
    uifont::draw(c, Face::Regular, x + p(13), y, ch, s, p(12), ACC, pw);
}

/// 고른 줄 바탕 (왼쪽 호박색 막대)
pub(crate) fn sel_row(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
    let p = |v: u32| k.p(v);
    rrect(c, x, y, w, h, p(8), SEL);
    rrect(c, x, y + p(6), p(4), h.saturating_sub(p(12)), p(2), ACC);
}

/// 나눠 고르는 단추 묶음, `right` = 오른쪽 끝
pub(crate) fn segments(
    c: &mut Canvas<'_>,
    k: Scale,
    right: u32,
    y: u32,
    h: u32,
    items: &[&str],
    sel: usize,
) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let w_of = |s: &str| uifont::width(Face::Bold, s, p(12)) + p(24);
    let total: u32 = items.iter().map(|s| w_of(s)).sum::<u32>() + p(6) + 2 * t;
    let bh = p(30);
    let (mut x, by) = (right.saturating_sub(total), y + h.saturating_sub(bh) / 2);
    boxed(c, x, by, total, bh, p(9), t, LINE, DARK);
    x += p(3) + t;
    for (i, s) in items.iter().enumerate() {
        let w = w_of(s);
        if i == sel {
            rrect(c, x, by + p(3), w, bh - p(6), p(6), ACC);
        }
        let face = if i == sel { Face::Bold } else { Face::Regular };
        let tw = uifont::width(face, s, p(12));
        uifont::draw(
            c,
            face,
            x + w.saturating_sub(tw) / 2,
            by,
            bh,
            s,
            p(12),
            if i == sel { ON_ACC } else { TEXT },
            w,
        );
        x += w;
    }
}

/// 글을 폭 `max` 에 맞춰 나눠 그린다 (빈칸이 없으면 글자에서 자름 — 일본어). `c` 가 없으면 줄 수만
#[allow(clippy::too_many_arguments)]
pub(crate) fn para(
    c: Option<&mut Canvas<'_>>,
    x: u32,
    y: u32,
    lh: u32,
    s: &str,
    px: u32,
    max: u32,
    color: [u8; 3],
) -> u32 {
    let mut c = c;
    let (mut start, mut n) = (0, 0);
    while start < s.len() {
        let rest = &s[start..];
        let mut end = rest.len();
        if uifont::width(Face::Regular, rest, px) > max {
            let (mut fit, mut space) = (0, 0);
            for (i, ch) in rest.char_indices() {
                if uifont::width(Face::Regular, &rest[..i + ch.len_utf8()], px) > max {
                    break;
                }
                fit = i + ch.len_utf8();
                if ch == ' ' {
                    space = i;
                }
            }
            end = if space > 0 {
                space
            } else if fit > 0 {
                fit
            } else {
                rest.len()
            };
        }
        if let Some(cv) = c.as_deref_mut() {
            uifont::draw(
                cv,
                Face::Regular,
                x,
                y + n * lh,
                lh,
                &rest[..end],
                px,
                color,
                max,
            );
        }
        n += 1;
        start += end;
        while s[start..].starts_with(' ') {
            start += 1;
        }
    }
    n
}

/// 창 위에 뜨는 물음·입력 상자 (시안 `Sced`·`Manager` 의 작은 창). `input` 이 있으면 글 칸을 낸다
pub(crate) fn popup(c: &mut Canvas<'_>, k: Scale, line: [u8; 3], title: &str, input: Option<&str>) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    dim(c);
    let w = p(520).min(c.w);
    let (lw, lh) = (w.saturating_sub(p(40)), p(24).max(1));
    let lines = para(None, 0, 0, lh, title, p(15), lw, TEXT);
    let h = p(36) + lines * lh + if input.is_some() { p(48) } else { 0 };
    let (x, y) = ((c.w - w) / 2, c.h.saturating_sub(h) / 2);
    rrect(c, x + p(3), y + p(10), w, h, p(12), SHADOW);
    boxed(c, x, y, w, h, p(12), t, line, HEADBG);
    para(Some(c), x + p(20), y + p(18), lh, title, p(15), lw, TEXT);
    if let Some(s) = input {
        let (fy, fh) = (y + p(26) + lines * lh, p(36));
        boxed(c, x + p(20), fy, lw, fh, p(9), t, ACC, DARK);
        let tw = uifont::draw(
            c,
            Face::Regular,
            x + p(34),
            fy,
            fh,
            s,
            p(14),
            TEXT,
            lw.saturating_sub(p(30)),
        );
        rect(c, x + p(35) + tw, fy + p(9), p(2).max(1), fh - p(18), ACC);
    }
}

/// 알림 한 줄 (어두운 띠)
#[allow(clippy::too_many_arguments)]
pub(crate) fn status_line(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    w: u32,
    s: &str,
    color: [u8; 3],
) {
    let p = |v: u32| k.p(v);
    rrect(c, x, y, w, p(32), p(8), DARK);
    uifont::draw(
        c,
        Face::Regular,
        x + p(14),
        y,
        p(32),
        s,
        p(12),
        color,
        w.saturating_sub(p(28)),
    );
}

/// 동그란 아이콘 바탕 + 선 그림
pub(crate) fn badge(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    d: u32,
    color: [u8; 3],
    segs: &[[i32; 4]],
) {
    rrect(c, x, y, d, d, d / 2, color);
    let is = k.p(24);
    crate::browse_ui::icon(
        c,
        x + d.saturating_sub(is) / 2,
        y + d.saturating_sub(is) / 2,
        is,
        segs,
        ON_ACC,
    );
}

/// 가운데 뜨는 카드 (바탕까지)
pub(crate) fn card(c: &mut Canvas<'_>, k: Scale, w: u32, h: u32, line: [u8; 3]) -> (u32, u32) {
    let p = |v: u32| k.p(v);
    let (cw, ch) = (c.w, c.h);
    let (x, y) = (cw.saturating_sub(w) / 2, ch.saturating_sub(h) / 2);
    crate::damage::note_win(x, y, (w + p(4)).min(cw - x), (h + p(12)).min(ch - y));
    rrect(c, x + p(4), y + p(12), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), k.line(), line, CARD);
    (x, y)
}

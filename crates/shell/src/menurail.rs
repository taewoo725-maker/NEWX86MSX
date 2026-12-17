// made in Kim.T.W. 수정일 : 2026-12-06
//! F10 메뉴의 새 모양 — 시안 `docs/ui_시안_20261203/B1~B3.dc.html`: 왼쪽 세로 레일과 레일 오른쪽에 열리는 메뉴 칸.
//! 2026-12-06 시안(`메뉴머리_기종배지_시안_20261206.png`): 레일 폭 140 — 머리(네 색 줄·X86MSX·세대 판),
//! 그림 옆에 글자를 둔 메뉴 단추 다섯, 아래 상태판(슬롯·디스크·테이프·하드의 꽂힌 이름과 불, 소리 막대), 화면 오른쪽 위 기종 이름판.
//! 상태·키·마우스는 [`MenuBar`] 그대로이고 여기서는 자리와 그림만 만든다. 글꼴(`uifont`)이 없으면 옛 위쪽 막대를 쓴다.

use super::{
    BAR, Env, Info, Item, Layout, MAX_DEPTH, MAX_ITEMS, MenuBar, RailIcon, Rect, Win, act_label,
    bar_label, selectable, sub_label,
};
use crate::browse_ui::{ACC, MUTED, ON_ACC, Scale, TEXT, boxed, icon};
use crate::overlay::Canvas;
use crate::status::{self, rrect};
use crate::uifont::{self, Face};

const RAIL: [u8; 3] = [0x1a, 0x1f, 0x46];
const PANEL: [u8; 3] = [0x1f, 0x26, 0x50];
const CHIP: [u8; 3] = [0x2a, 0x32, 0x62];
const LINE: [u8; 3] = [0x3d, 0x47, 0x80];
const FAINT: [u8; 3] = [0x87, 0x91, 0xc4];
const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
const BANDS: [[u8; 3]; 4] = [
    [0xff, 0x5a, 0x5f],
    [0xff, 0xd2, 0x3f],
    [0x46, 0xe3, 0x9a],
    [0x4b, 0x8b, 0xff],
];

/// 메뉴 단추 그림 (시안의 길을 24 칸 선분으로)
const ICONS: [&[[i32; 4]]; 5] = [
    &[
        [6, 3, 14, 3],
        [14, 3, 18, 7],
        [18, 7, 18, 21],
        [18, 21, 6, 21],
        [6, 21, 6, 3],
        [14, 3, 14, 7],
        [14, 7, 18, 7],
    ],
    &[[7, 4, 20, 12], [20, 12, 7, 20], [7, 20, 7, 4]],
    &[
        [4, 7, 14, 7],
        [18, 7, 20, 7],
        [4, 17, 6, 17],
        [10, 17, 20, 17],
        [14, 4, 14, 10],
        [6, 14, 6, 20],
    ],
    &[
        [14, 6, 3, 17],
        [3, 17, 6, 20],
        [6, 20, 17, 9],
        [17, 9, 21, 8],
        [21, 8, 20, 4],
        [20, 4, 18, 7],
        [18, 7, 16, 6],
        [16, 6, 18, 3],
        [18, 3, 14, 6],
    ],
    &[
        [8, 3, 16, 3],
        [16, 3, 21, 8],
        [21, 8, 21, 16],
        [21, 16, 16, 21],
        [16, 21, 8, 21],
        [8, 21, 3, 16],
        [3, 16, 3, 8],
        [3, 8, 8, 3],
        [10, 9, 12, 8],
        [12, 8, 14, 10],
        [14, 10, 12, 13],
        [12, 13, 12, 14],
        [12, 17, 12, 17],
    ],
];

pub(super) fn on() -> bool {
    uifont::ready()
}

/// 메뉴 칸 안쪽 여백
pub(super) fn pad(cw: u32, ch: u32) -> u32 {
    Scale::of(cw, ch).p(6)
}

/// 레일 없이 띄운 목록(슬롯 창의 특수 카트리지) 첫 칸의 제목 줄 높이
pub(super) fn head(mb: &MenuBar, l: usize, cw: u32, ch: u32) -> u32 {
    if l == 0 && mb.at.is_some() {
        Scale::of(cw, ch).p(36)
    } else {
        0
    }
}

fn title() -> &'static str {
    crate::browse_ui::pick("특수 카트리지", "Special cartridges", "特殊カートリッジ")
}

pub(super) fn row_h(it: &Item, cw: u32, ch: u32, env: &dyn Env) -> u32 {
    let k = Scale::of(cw, ch);
    if env.hidden(*it) {
        0
    } else if matches!(it, Item::Sep) {
        k.p(9)
    } else {
        k.p(31)
    }
}

/// 줄 앞 색 네모 (시안의 미디어 메뉴: 카트리지 호박·디스크 파랑·하드 초록·카세트 빨강)
fn square(it: &Item) -> Option<[u8; 3]> {
    use super::Menu;
    match it {
        Item::Sub(_, Menu::Cart(_)) | Item::Act(_, crate::act::Act::Slots) => Some(ACC),
        Item::Sub(_, Menu::Disk(_)) | Item::Act(_, crate::act::Act::Disks) => Some(BANDS[3]),
        Item::Sub(_, Menu::Hard) | Item::Act(_, crate::act::Act::HardWin) => Some(BANDS[2]),
        Item::Sub(_, Menu::Tape) | Item::Act(_, crate::act::Act::TapeWin) => Some(BANDS[0]),
        _ => None,
    }
}

fn key_text(env: &dyn Env, it: &Item, out: &mut [u8; 40]) -> usize {
    match it {
        Item::Act(_, a) => env
            .key(*a)
            .map_or(0, |(v, m)| crate::shortcuts::combo_name(v, m, out)),
        _ => 0,
    }
}

/// 줄 하나에 드는 폭
fn row_w(it: &Item, k: Scale, env: &dyn Env) -> u32 {
    let mut tb = [0u8; 40];
    let (label, extra) = match *it {
        Item::Act(lb, a) => {
            let mut kb = [0u8; 40];
            let n = key_text(env, it, &mut kb);
            let kw = if n > 0 {
                uifont::width(
                    Face::Regular,
                    core::str::from_utf8(&kb[..n]).unwrap_or(""),
                    k.p(12),
                ) + k.p(30)
            } else {
                0
            };
            (act_label(lb, a, env, &mut tb), kw)
        }
        Item::Sub(lb, m) => (sub_label(lb, m, env, &mut tb), k.p(20)),
        Item::Info(lb, Info::Blank) => (lb.text(), 0),
        Item::Info(lb, i) => {
            let mut buf = [0u8; 40];
            let n = env.info(i, &mut buf);
            let v = core::str::from_utf8(&buf[..n]).unwrap_or("");
            (
                lb.text(),
                uifont::width(Face::Regular, v, k.p(12)) + k.p(16),
            )
        }
        Item::Sep => return 0,
    };
    // 안쪽 여백 12+12, 표시 자리 24
    uifont::width(Face::Semi, label, k.p(14)) + extra + k.p(24 + 24 + 12)
}

pub(super) fn layout(mb: &MenuBar, cw: u32, ch: u32, env: &dyn Env) -> Layout {
    let k = Scale::of(cw, ch);
    let p = |v: u32| k.p(v);
    // 2026-12-06 시안: 폭 140 (1200 높이 화면에서 210 점 — 마스터님 "가로를 좀 크게", "글씨가 안 보여"), 단추는 그림 옆에 글자를 나란히
    let rail = Rect {
        x: p(7),
        y: p(10),
        w: p(140),
        h: ch.saturating_sub(p(20)),
    };
    let mut slots = [Rect::default(); 5];
    for (i, s) in slots.iter_mut().enumerate() {
        *s = Rect {
            x: rail.x + p(6),
            y: rail.y + p(66) + i as u32 * p(40),
            w: rail.w - p(12),
            h: p(37),
        };
    }
    // 레일 없이 정한 자리에 목록만
    if mb.at.is_some() {
        slots = [Rect::default(); 5];
    }
    let ah = p(22);
    let avail = ch.saturating_sub(p(20));
    let mut lv = [Rect::default(); MAX_DEPTH];
    let mut win = [Win::default(); MAX_DEPTH];
    let mut buf = [Item::Sep; MAX_ITEMS];
    for l in 0..=mb.depth {
        if !mb.dropped {
            break;
        }
        let n = mb.items_of(mb.path[l], &mut buf);
        let it = &buf[..n];
        let th = head(mb, l, cw, ch);
        let w = it
            .iter()
            .filter(|x| !env.hidden(**x))
            .map(|x| row_w(x, k, env))
            .max()
            .unwrap_or(0)
            .max(p(236));
        let w = if th > 0 {
            w.max(uifont::width(Face::Bold, title(), p(14)) + p(48))
        } else {
            w
        }
        .min(cw / 2);
        let hs = |i: usize| row_h(&it[i], cw, ch, env);
        let edge = 2 * pad(cw, ch) + th;
        let total = edge + (0..n).map(hs).sum::<u32>();
        let sel = mb.sel[l].min(n.saturating_sub(1));
        let (mut first, mut last, mut h) = (0usize, n, total);
        if total > avail {
            while first < sel
                && edge + if first > 0 { ah } else { 0 } + ah + (first..=sel).map(hs).sum::<u32>()
                    > avail
            {
                first += 1;
            }
            let mut t = edge + if first > 0 { ah } else { 0 };
            last = first;
            while last < n && t + hs(last) + if last < n - 1 { ah } else { 0 } <= avail {
                t += hs(last);
                last += 1;
            }
            h = t + if last < n { ah } else { 0 };
        }
        // 첫 칸은 레일에서 10, 고른 단추 높이에서. 하위 칸은 8 띄우고 부모의 고른 줄 높이에서
        let (mut px, mut py) = if l == 0 {
            mb.at.unwrap_or((rail.x + rail.w + p(10), slots[mb.bar].y))
        } else {
            (
                lv[l - 1].x + lv[l - 1].w + p(8),
                lv[l - 1].y + win[l - 1].off,
            )
        };
        if py + h > ch.saturating_sub(p(10)) {
            py = ch.saturating_sub(p(10) + h);
        }
        if px + w > cw {
            px = cw.saturating_sub(w);
        }
        let off = th + if first > 0 { ah } else { 0 } + (first..sel).map(hs).sum::<u32>();
        lv[l] = Rect { x: px, y: py, w, h };
        win[l] = Win { first, last, off };
    }
    let rail = if mb.at.is_some() {
        Rect::default()
    } else {
        rail
    };
    Layout {
        bar: rail,
        slots,
        lv,
        win,
        ah,
        bar_end: rail.x + rail.w,
        badge: None,
    }
}

/// 가운데 맞춘 글
#[allow(clippy::too_many_arguments)]
fn center(
    c: &mut Canvas<'_>,
    face: Face,
    x: u32,
    w: u32,
    y: u32,
    h: u32,
    s: &str,
    px: u32,
    color: [u8; 3],
) {
    let tw = uifont::width(face, s, px).min(w);
    uifont::draw(c, face, x + (w - tw) / 2, y, h, s, px, color, w);
}

fn draw_rail(mb: &MenuBar, c: &mut Canvas<'_>, k: Scale, lay: &Layout, env: &dyn Env) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let r = lay.bar;
    rrect(c, r.x + p(3), r.y + p(8), r.w, r.h, p(22), SHADOW);
    boxed(c, r.x, r.y, r.w, r.h, p(22), t, LINE, RAIL);
    // 머리 (2026-12-06 시안): 둥근 판 안에 네 색 줄 + "X86MSX" + 세대 판(세대마다 로고 색)
    let (hx, hy, hw, hh) = (r.x + p(7), r.y + p(8), r.w - p(14), p(50));
    boxed(c, hx, hy, hw, hh, p(12), t, LINE, CHIP);
    let mut name = [0u8; 40];
    let era = env.bar_machine(&mut name).map(|(e, _)| e.min(3));
    let (bw, bh) = (4 * p(4) + 3 * p(2), p(30));
    let (aw, bw2) = (
        uifont::width(Face::Bold, "X86", p(14)),
        uifont::width(Face::Bold, "MSX", p(14)),
    );
    let generation = era.map(|e| (["MSX", "MSX2", "MSX2+", "turboR"][e], GEN_COL[e]));
    let gw = generation.map_or(0, |(g, _)| uifont::width(Face::Bold, g, p(9)) + p(10));
    let tw = (aw + bw2).max(gw);
    let gx = hx + hw.saturating_sub(bw + p(8) + tw) / 2;
    for (i, &col) in BANDS.iter().enumerate() {
        rrect(
            c,
            gx + i as u32 * p(6),
            hy + (hh - bh) / 2,
            p(4),
            bh,
            p(2),
            col,
        );
    }
    let tx = gx + bw + p(8);
    let ty = hy + (hh - if generation.is_some() { p(33) } else { p(16) }) / 2;
    uifont::draw(c, Face::Bold, tx, ty, p(16), "X86", p(14), TEXT, aw + p(2));
    uifont::draw(
        c,
        Face::Bold,
        tx + aw,
        ty,
        p(16),
        "MSX",
        p(14),
        ACC,
        bw2 + p(2),
    );
    if let Some((g, col)) = generation {
        rrect(c, tx, ty + p(19), gw, p(14), p(4), col);
        uifont::draw(
            c,
            Face::Bold,
            tx + p(5),
            ty + p(19),
            p(14),
            g,
            p(9),
            ON_ACC,
            gw,
        );
    }
    // 메뉴 단추: 그림 옆에 글자
    for (i, s) in lay.slots.iter().enumerate() {
        let sel = i == mb.bar;
        let fg = if sel { ON_ACC } else { TEXT };
        if sel {
            rrect(c, s.x, s.y, s.w, s.h, p(9), ACC);
        }
        icon(c, s.x + p(10), s.y + (s.h - p(18)) / 2, p(18), ICONS[i], fg);
        uifont::draw(
            c,
            if sel { Face::Bold } else { Face::Regular },
            s.x + p(37),
            s.y,
            s.h,
            bar_label(i),
            p(13),
            fg,
            s.w.saturating_sub(p(41)),
        );
    }
    // 아래: 상태판 — 꽂힌 것·읽고 쓰는 중·소리 막대
    let (ix, iw) = (r.x + p(8), r.w - p(16));
    let mut y = lay.slots[4].y + lay.slots[4].h + p(12);
    let bottom = r.y + r.h - p(10);
    c.fill_rect(ix, y, iw, t, crate::ui::rgb(LINE));
    y += p(6);
    // 줄 높이: 머리 "소리", 두 줄짜리, 한 줄짜리
    let (hd_h, two_h, one_h) = (p(19), p(36), p(25));
    let (mut title, mut sub) = ([0u8; 40], [0u8; 40]);
    // 두 줄짜리로 다 안 들어가면(슬롯을 많이 꽂았거나 낮은 화면) 모든 줄을 한 줄짜리로: "제목  작은 글"
    let full_h = {
        let (mut h, mut snd_seen) = (0u32, false);
        for i in 0..32 {
            let Some(row) = env.rail_row(i, &mut title, &mut sub) else {
                break;
            };
            if row.icon == RailIcon::Sound && !snd_seen {
                snd_seen = true;
                h += hd_h;
            }
            h += if row.sn > 0 { two_h } else { one_h };
        }
        h
    };
    let compact = y + full_h > bottom;
    let mut sound_head = false;
    for i in 0..32 {
        let Some(row) = env.rail_row(i, &mut title, &mut sub) else {
            break;
        };
        let snd = row.icon == RailIcon::Sound;
        if snd && !sound_head {
            sound_head = true;
            if y + hd_h + one_h > bottom {
                break;
            }
            uifont::draw(
                c,
                Face::Regular,
                ix + p(2),
                y + p(5),
                p(13),
                crate::lang::tr(crate::lang::S::RlSound),
                p(9),
                FAINT,
                iw,
            );
            y += hd_h;
        }
        let h = if row.sn > 0 && !compact { two_h } else { one_h };
        if y + h > bottom {
            break; // 낮은 화면: 들어가는 줄까지만
        }
        if row.state == 2 {
            rrect(c, ix - p(2), y, iw + p(4), h, p(5), HOT);
        }
        let (fg, sfg) = if row.state == 0 {
            (DIM, DIM2)
        } else {
            (TEXT, MUTED)
        };
        icon(
            c,
            ix + p(1),
            y + (h - p(14)) / 2,
            p(14),
            RAIL_ICONS[row.icon as usize],
            fg,
        );
        let x0 = ix + p(21);
        let right = if snd { 6 * p(5) + p(4) } else { p(14) };
        let maxw = iw.saturating_sub(p(21) + right);
        let name = core::str::from_utf8(&title[..row.tn.min(40)]).unwrap_or("");
        if row.sn > 0 && compact {
            let tw = uifont::draw(c, Face::Regular, x0, y, h, name, p(11), fg, maxw);
            let sx = x0 + tw + p(5);
            uifont::draw(
                c,
                Face::Regular,
                sx,
                y,
                h,
                core::str::from_utf8(&sub[..row.sn.min(40)]).unwrap_or(""),
                p(10),
                sfg,
                maxw.saturating_sub(tw + p(5)),
            );
        } else if row.sn > 0 {
            uifont::draw(c, Face::Regular, x0, y + p(3), p(15), name, p(11), fg, maxw);
            uifont::draw(
                c,
                Face::Regular,
                x0,
                y + p(19),
                p(14),
                core::str::from_utf8(&sub[..row.sn.min(40)]).unwrap_or(""),
                p(10),
                sfg,
                maxw,
            );
        } else {
            uifont::draw(c, Face::Regular, x0, y, h, name, p(11), fg, maxw);
        }
        if snd {
            // 소리 막대 6 칸 (초록, 끝 칸은 호박)
            let mx = ix + iw - 6 * p(5);
            for s in 0..6u8 {
                let col = if s >= row.lvl {
                    OFF
                } else if s >= 5 {
                    ACC
                } else {
                    GREEN
                };
                c.fill_rect(
                    mx + u32::from(s) * p(5),
                    y + (h - p(9)) / 2,
                    p(4),
                    p(9),
                    crate::ui::rgb(col),
                );
            }
        } else {
            let d = p(6);
            let (dx, dy) = (ix + iw - d - p(1), y + (h - d) / 2);
            let col = match row.state {
                0 => OFF,
                1 => GREEN,
                _ => ACC,
            };
            if row.state > 0 {
                rrect(
                    c,
                    dx - p(2),
                    dy - p(2),
                    d + p(4),
                    d + p(4),
                    (d + p(4)) / 2,
                    mix(col, RAIL),
                );
            }
            rrect(c, dx, dy, d, d, d / 2, col);
        }
        y += h;
    }
}

/// 기종 이름판이 차지하는 자리 (그림자 포함, 이름을 모르면 없음) — 창을 메뉴 옆에 띄울 때 메뉴 그림을 적어 두는 데 씀
pub(super) fn machine_rect(cw: u32, ch: u32, env: &dyn Env) -> Option<Rect> {
    let p = |v: u32| Scale::of(cw, ch).p(v);
    let mut name = [0u8; 40];
    let (_, n) = env.bar_machine(&mut name)?;
    let tw = uifont::width(
        Face::Bold,
        core::str::from_utf8(&name[..n.min(40)]).unwrap_or(""),
        p(14),
    );
    let w = p(12) + 4 * p(3) + 3 * p(2) + p(9) + tw + p(14);
    Some(Rect {
        x: cw.checked_sub(w + p(10))?,
        y: p(6),
        w: w + p(3),
        h: p(36) + p(4),
    })
}

/// 레일(왼쪽 판)이 차지하는 자리 (그림자 포함, 레일 없이 띄운 목록이면 없음)
pub(super) fn rail_rect(mb: &MenuBar, cw: u32, ch: u32, env: &dyn Env) -> Option<Rect> {
    let r = layout(mb, cw, ch, env).bar;
    let p = |v: u32| Scale::of(cw, ch).p(v);
    (r.w > 0).then_some(Rect {
        x: r.x,
        y: r.y,
        w: r.w + p(3),
        h: r.h + p(8),
    })
}

/// 열린 칸 하나의 자리 (그림자 포함)
pub(super) fn box_rect(r: Rect, cw: u32, ch: u32) -> Rect {
    let p = |v: u32| Scale::of(cw, ch).p(v);
    Rect {
        x: r.x,
        y: r.y,
        w: r.w + p(3),
        h: r.h + p(10),
    }
}

/// 오른쪽 위 기종 이름판 (2026-12-06 시안): 메뉴 머리와 같은 둥근 판에 네 색 줄 + 기종 이름 전체. 그린 사각형
fn draw_machine(c: &mut Canvas<'_>, k: Scale, env: &dyn Env) -> Option<Rect> {
    let p = |v: u32| k.p(v);
    let mut name = [0u8; 40];
    let (_, n) = env.bar_machine(&mut name)?;
    let s = core::str::from_utf8(&name[..n.min(40)]).unwrap_or("");
    let tw = uifont::width(Face::Bold, s, p(14));
    let bw = 4 * p(3) + 3 * p(2);
    let (w, h) = (p(12) + bw + p(9) + tw + p(14), p(36));
    let x = c.w.checked_sub(w + p(10))?;
    let y = p(6);
    rrect(c, x + p(3), y + p(4), w, h, p(12), SHADOW);
    boxed(c, x, y, w, h, p(12), k.line(), LINE, CHIP);
    for (i, &col) in BANDS.iter().enumerate() {
        rrect(
            c,
            x + p(12) + i as u32 * p(5),
            y + (h - p(20)) / 2,
            p(3),
            p(20),
            p(1),
            col,
        );
    }
    uifont::draw(
        c,
        Face::Bold,
        x + p(12) + bw + p(9),
        y,
        h,
        s,
        p(14),
        TEXT,
        tw + p(2),
    );
    Some(Rect {
        x,
        y,
        w: w + p(3),
        h: h + p(4),
    })
}

/// 세대 판 색 (MSX·MSX2·MSX2+·turboR = 로고 네 색 차례, 첫째는 호박색)
const GEN_COL: [[u8; 3]; 4] = [
    ACC,
    [0xff, 0xd2, 0x3f],
    [0x46, 0xe3, 0x9a],
    [0x6e, 0xa0, 0xff],
];
/// 상태판 색: 빈 칸 글·작은 글, 꺼진 불, 초록 불, 읽고 쓰는 줄 바탕
const DIM: [u8; 3] = [0x5c, 0x64, 0x99];
const DIM2: [u8; 3] = [0x4c, 0x54, 0x88];
const OFF: [u8; 3] = [0x3a, 0x40, 0x70];
const GREEN: [u8; 3] = [0x3f, 0xd3, 0x9a];
const HOT: [u8; 3] = [0x2c, 0x32, 0x66];

/// 불 둘레 번짐 색 (불 30 % + 바탕)
fn mix(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    core::array::from_fn(|i| ((u32::from(a[i]) * 30 + u32::from(b[i]) * 70) / 100) as u8)
}

/// 상태판 줄 그림 (`RailIcon` 차례: 카트리지·디스크·테이프·하드·소리 — 게임 중 작은 단추와 같은 그림)
const RAIL_ICONS: [&[[i32; 4]]; 5] = [
    status::MEDIA_ICONS[0],
    status::MEDIA_ICONS[1],
    status::MEDIA_ICONS[2],
    status::MEDIA_ICONS[3],
    status::MEDIA_ICONS[4],
];

pub(super) fn draw(mb: &MenuBar, c: &mut Canvas<'_>, env: &dyn Env) -> Rect {
    let (cw, ch) = (c.w, c.h);
    let k = Scale::of(cw, ch);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let lay = layout(mb, cw, ch, env);
    let mut cover = Rect::default();
    if mb.at.is_none() {
        draw_rail(mb, c, k, &lay, env);
        cover = Rect {
            x: lay.bar.x,
            y: lay.bar.y,
            w: lay.bar.w + p(3),
            h: lay.bar.h + p(8),
        };
        if let Some(m) = draw_machine(c, k, env) {
            cover = cover.union(m);
        }
    }
    let mut items = [Item::Sep; MAX_ITEMS];
    for l in 0..=mb.depth {
        if !mb.dropped {
            break;
        }
        let (r, wn) = (lay.lv[l], lay.win[l]);
        let n = mb.items_of(mb.path[l], &mut items);
        rrect(c, r.x + p(3), r.y + p(10), r.w, r.h, p(14), SHADOW);
        boxed(c, r.x, r.y, r.w, r.h, p(14), t, LINE, PANEL);
        let mut y = r.y + pad(cw, ch);
        let th = head(mb, l, cw, ch);
        if th > 0 {
            let tx = r.x + pad(cw, ch) + p(12);
            uifont::draw(
                c,
                Face::Bold,
                tx,
                y,
                th - p(6),
                title(),
                p(14),
                ACC,
                r.w.saturating_sub(p(36)),
            );
            c.fill_rect(
                r.x + p(12),
                y + th - p(4),
                r.w.saturating_sub(p(24)),
                t,
                crate::ui::rgb(LINE),
            );
            y += th;
        }
        if wn.first > 0 {
            center(c, Face::Regular, r.x, r.w, y, lay.ah, "▲", p(12), MUTED);
            y += lay.ah;
        }
        for (i, item) in items[..n].iter().enumerate().take(wn.last).skip(wn.first) {
            let h = row_h(item, cw, ch, env);
            if h == 0 {
                continue;
            }
            if matches!(item, Item::Sep) {
                c.fill_rect(
                    r.x + p(12),
                    y + h / 2,
                    r.w.saturating_sub(p(24)),
                    t,
                    crate::ui::rgb(LINE),
                );
                y += h;
                continue;
            }
            let sel = i == mb.sel[l] && selectable(item, env);
            let enabled = match item {
                Item::Act(_, a) => env.enabled(*a),
                Item::Sub(_, m) => env.menu_enabled(*m),
                _ => true,
            };
            let fg = if sel {
                ON_ACC
            } else if !enabled {
                FAINT
            } else if matches!(item, Item::Info(..)) {
                MUTED
            } else {
                TEXT
            };
            let (rx, rw) = (r.x + pad(cw, ch), r.w.saturating_sub(2 * pad(cw, ch)));
            if sel {
                rrect(c, rx, y, rw, h, p(9), ACC);
            }
            let mut tx = rx + p(12);
            if matches!(item, Item::Act(_, a) if env.checked(*a)) {
                rrect(
                    c,
                    tx,
                    y + (h - p(8)) / 2,
                    p(8),
                    p(8),
                    p(4),
                    if sel { ON_ACC } else { status::col::OK },
                );
                tx += p(18);
            } else if let Some(col) = square(item) {
                rrect(
                    c,
                    tx,
                    y + (h - p(14)) / 2,
                    p(14),
                    p(14),
                    p(4),
                    if sel { ON_ACC } else { col },
                );
                tx += p(24);
            }
            let face = if sel { Face::Semi } else { Face::Regular };
            let right = rx + rw - p(12);
            let max = right.saturating_sub(tx);
            let mut tb = [0u8; 40];
            match *item {
                Item::Act(lb, a) => {
                    let mut kb = [0u8; 40];
                    let kn = key_text(env, item, &mut kb);
                    let keys = core::str::from_utf8(&kb[..kn]).unwrap_or("");
                    let kw = uifont::width(Face::Regular, keys, p(12));
                    uifont::draw(
                        c,
                        face,
                        tx,
                        y,
                        h,
                        act_label(lb, a, env, &mut tb),
                        p(14),
                        fg,
                        max.saturating_sub(if kn > 0 { kw + p(20) } else { 0 }),
                    );
                    if kn > 0 {
                        let cx = right.saturating_sub(kw + p(8));
                        if !sel {
                            rrect(c, cx, y + p(5), kw + p(12), h - p(10), p(6), CHIP);
                        }
                        uifont::draw(
                            c,
                            Face::Regular,
                            cx + p(6),
                            y,
                            h,
                            keys,
                            p(12),
                            if sel { ON_ACC } else { MUTED },
                            kw + p(4),
                        );
                    }
                }
                Item::Sub(lb, m) => {
                    uifont::draw(
                        c,
                        face,
                        tx,
                        y,
                        h,
                        sub_label(lb, m, env, &mut tb),
                        p(14),
                        fg,
                        max.saturating_sub(p(16)),
                    );
                    icon(
                        c,
                        right.saturating_sub(p(10)),
                        y + (h - p(12)) / 2,
                        p(12),
                        &[[8, 4, 17, 12], [17, 12, 8, 20]],
                        fg,
                    );
                }
                Item::Info(lb, Info::Blank) => {
                    uifont::draw(c, Face::Regular, tx, y, h, lb.text(), p(12), MUTED, max);
                }
                Item::Info(lb, inf) => {
                    let mut buf = [0u8; 40];
                    let len = env.info(inf, &mut buf);
                    let v = if len == 0 {
                        "-"
                    } else {
                        core::str::from_utf8(&buf[..len]).unwrap_or("?")
                    };
                    let lw = uifont::draw(c, Face::Regular, tx, y, h, lb.text(), p(12), MUTED, max);
                    let room = max.saturating_sub(lw + p(12));
                    let vw = uifont::width(Face::Regular, v, p(12)).min(room);
                    uifont::draw(
                        c,
                        Face::Regular,
                        right.saturating_sub(vw),
                        y,
                        h,
                        v,
                        p(12),
                        TEXT,
                        room,
                    );
                }
                Item::Sep => {}
            }
            y += h;
        }
        if wn.last < n {
            center(c, Face::Regular, r.x, r.w, y, lay.ah, "▼", p(12), MUTED);
        }
        cover = cover.union(Rect {
            x: r.x,
            y: r.y,
            w: r.w + p(3),
            h: r.h + p(10),
        });
    }
    debug_assert!(mb.bar < BAR.len());
    cover
}

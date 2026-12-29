// made in Kim.T.W. 수정일 : 2026-12-25
//! 파일 고르기 창의 새 모양 — 시안 `docs/ui_시안_20261203/Browse.dc.html` 의 치수·색을 그대로 옮긴 것(1280×800 기준 점).
//! 시안에 없는 지금 항목(`ROMtype` 칸, F2·F3·F4·F5·Ins·Del 키)은 같은 모양으로 남긴다.

use crate::browse::{Cell, Geo, Kind, View, scroll};
use crate::helpview::{self, Kind as Kind2, WLine};
use crate::lang::{self, S, tr};
use crate::overlay::Canvas;
use crate::status;
use crate::toolwin::Txt;
use crate::uifont::{self, Face};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

pub(crate) const CARD: [u8; 3] = [0x1f, 0x26, 0x50];
pub(crate) const HEADBG: [u8; 3] = [0x2a, 0x32, 0x62];
pub(crate) const LINE: [u8; 3] = [0x3d, 0x47, 0x80];
pub(crate) const DARK: [u8; 3] = [0x17, 0x1c, 0x3f];
pub(crate) const TEXT: [u8; 3] = [0xf4, 0xf6, 0xff];
pub(crate) const MUTED: [u8; 3] = [0xaa, 0xb3, 0xe0];
pub(crate) const FAINT: [u8; 3] = [0x87, 0x91, 0xc4];
pub(crate) const ACC: [u8; 3] = [0xff, 0xb0, 0x2e];
pub(crate) const ON_ACC: [u8; 3] = [0x1a, 0x12, 0x00];
pub(crate) const SEL: [u8; 3] = [0x36, 0x40, 0x7a];
pub(crate) const CHIP: [u8; 3] = [0x31, 0x3a, 0x72];
pub(crate) const CHIPLINE: [u8; 3] = [0x4a, 0x55, 0x96];
pub(crate) const THUMB: [u8; 3] = [0x68, 0x72, 0xb0];
pub(crate) const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
pub(crate) const FOLDER: [u8; 3] = [0xff, 0xd2, 0x3f];
pub(crate) const FILE: [u8; 3] = [0x6e, 0xa0, 0xff];
/// 가상 하드 폴더(X86MSX.VHD 가 든 폴더) 표시 색 — 가상 하드 탐색기에서 그냥 폴더(노랑)와 구분
pub(crate) const VHD_FOLDER: [u8; 3] = [0xb0, 0x7c, 0xff];
/// 가상 하드 탐색기 목록에서 가상 하드 폴더 줄의 `Cell::kind` 표식
pub const VHD_MARK: &str = "VHD";
/// MIDI 파일 고르기에서 Space 로 표시한 줄의 `Cell::kind` 표식 (초록 네모·초록 이름)
pub const MID_MARK: &str = "MARK";
pub(crate) const ZEBRA: [u8; 3] = [0x23, 0x2a, 0x58];
pub(crate) const OK: [u8; 3] = [0x46, 0xe3, 0x9a];
pub(crate) const BLUE: [u8; 3] = [0x6e, 0xa0, 0xff];
pub(crate) const BADTXT: [u8; 3] = [0xff, 0x8a, 0x8f];
pub(crate) const WARNTXT: [u8; 3] = [0xff, 0xd0, 0x7a];
pub(crate) const STRIPES: [[u8; 3]; 4] = [
    [0xff, 0x5a, 0x5f],
    [0xff, 0xd2, 0x3f],
    [0x46, 0xe3, 0x9a],
    [0x4b, 0x8b, 0xff],
];

/// 세 언어 중 지금 것
pub fn pick(ko: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match lang::get() {
        0 => ko,
        2 => ja,
        _ => en,
    }
}

/// 1280×800 기준 점을 화면 점으로
#[derive(Clone, Copy)]
pub(crate) struct Scale {
    num: u32,
    den: u32,
}

impl Scale {
    /// 높이 800 이 화면 높이가 되게. 폭이 좁으면(창 1040 + 여백) 폭에 맞춘다
    pub(crate) fn of(w: u32, h: u32) -> Self {
        if u64::from(w) * 800 < u64::from(h) * 1080 {
            Self { num: w, den: 1080 }
        } else {
            Self { num: h, den: 800 }
        }
    }

    /// `uw`×`uh` 점 설계가 화면에 들어가는 배율 (세부 믹서: 1280×800)
    pub(crate) fn fit(w: u32, h: u32, uw: u32, uh: u32) -> Self {
        if u64::from(w) * u64::from(uh) < u64::from(h) * u64::from(uw) {
            Self { num: w, den: uw }
        } else {
            Self { num: h, den: uh }
        }
    }

    pub(crate) fn p(self, v: u32) -> u32 {
        (v * self.num + self.den / 2) / self.den
    }

    /// 선 두께 (1 점 이상)
    pub(crate) fn line(self) -> u32 {
        self.p(1).max(1)
    }
}

pub(crate) fn rect(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
    c.fill_rect(x, y, w, h, crate::ui::rgb(color));
}

// ---- 팝업 방식: 메뉴를 뒤에 둔 채 창을 메뉴 옆에 띄운다 (바탕을 칠하지 않고 카드만 자리에 그림)
static POP_ON: AtomicBool = AtomicBool::new(false);
static POP_X: AtomicU32 = AtomicU32::new(0);
static POP_Y: AtomicU32 = AtomicU32::new(0);
static POP_BOX: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// 팝업 방식 켬(`Some((x, y))` = 카드 왼쪽 위를 두고 싶은 자리) / 끔. 켜져 있으면 [`frame`]·[`draw_machines`] 가 바탕을 안 칠하고 그 자리(화면 안으로 보정)에 그린다
pub fn popup_anchor(a: Option<(u32, u32)>) {
    POP_ON.store(a.is_some(), Relaxed);
    if let Some((x, y)) = a {
        POP_X.store(x, Relaxed);
        POP_Y.store(y, Relaxed);
    }
}

/// [`popup_anchor`] 의 x 로 주면 바탕은 칠하지 않고 화면 가운데에 (뒤 창이 조금 가려져도 됨)
pub const POP_CENTER: u32 = u32::MAX;

/// 지금 팝업 방식의 자리 (켜져 있지 않으면 `None`) — 잠깐 바꿨다가 되돌릴 때 쓴다
pub fn popup_current() -> Option<(u32, u32)> {
    POP_ON
        .load(Relaxed)
        .then(|| (POP_X.load(Relaxed), POP_Y.load(Relaxed)))
}

/// 카드 `w`×`h` 의 왼쪽 위 — 창 틀을 그리는 곳([`frame`]·[`draw_machines`])이 모두 여기서 정한다. 보통은 화면 가운데, 팝업 방식이면 정한 자리
/// (오른쪽·아래가 넘으면 화면 안쪽으로 보정). 그림자(오른쪽 4·아래 12 점)까지 화면 안에 들어오게 하고, 그 사각형을 [`card_rect`] 용으로 적어 둔다
fn card_at(c: &Canvas<'_>, k: Scale, w: u32, h: u32) -> (u32, u32) {
    let (x, y) = if POP_ON.load(Relaxed) && POP_X.load(Relaxed) == POP_CENTER {
        // 바탕은 칠하지 않고 화면 가운데 (MIDI 전면창 위 믹서 — 마스터님 2026-12-13)
        (c.w.saturating_sub(w) / 2, c.h.saturating_sub(h) / 2)
    } else if POP_ON.load(Relaxed) {
        (
            POP_X.load(Relaxed).min(c.w.saturating_sub(w + k.p(4))),
            POP_Y.load(Relaxed).min(c.h.saturating_sub(h + k.p(12))),
        )
    } else {
        (c.w.saturating_sub(w) / 2, c.h.saturating_sub(h) / 2)
    };
    let (x1, y1) = ((x + w + k.p(4)).min(c.w), (y + h + k.p(12)).min(c.h));
    for (a, v) in POP_BOX.iter().zip([x, y, x1 - x, y1 - y]) {
        a.store(v, Relaxed);
    }
    (x, y)
}

/// 창 그리기가 돌려줄 사각형 `(x, y, 폭, 높이)`: 방금 그린 카드 자리(그림자 포함) — 화면 전체가 아니라 카드 자리만 올리게
pub fn card_rect(c: &Canvas<'_>) -> (u32, u32, u32, u32) {
    let b = [
        POP_BOX[0].load(Relaxed),
        POP_BOX[1].load(Relaxed),
        POP_BOX[2].load(Relaxed),
        POP_BOX[3].load(Relaxed),
    ];
    if b[2] == 0 || b[3] == 0 || b[0] + b[2] > c.w || b[1] + b[3] > c.h {
        (0, 0, c.w, c.h)
    } else {
        (b[0], b[1], b[2], b[3])
    }
}

/// 테두리 있는 둥근 상자
#[allow(clippy::too_many_arguments)]
pub(crate) fn boxed(
    c: &mut Canvas<'_>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    r: u32,
    t: u32,
    line: [u8; 3],
    fill: [u8; 3],
) {
    status::rrect(c, x, y, w, h, r, line);
    status::rrect(
        c,
        x + t,
        y + t,
        w.saturating_sub(2 * t),
        h.saturating_sub(2 * t),
        r.saturating_sub(t),
        fill,
    );
}

/// 선 그림 아이콘 (시안의 24×24 길, 선 두께 1.8): 점에서 선분까지 거리로 부드럽게
pub(crate) fn icon(
    c: &mut Canvas<'_>,
    x: u32,
    y: u32,
    size: u32,
    segs: &[[i32; 4]],
    color: [u8; 3],
) {
    let rgb = crate::ui::rgb(color);
    let key = || {
        segs.iter()
            .fold(crate::damage::key(&[6, x, y, size, rgb]), |h, s| {
                crate::damage::key(&[h, s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32])
            })
    };
    if !crate::damage::op(
        c,
        i64::from(x),
        i64::from(y),
        i64::from(size),
        i64::from(size),
        key,
    ) {
        return;
    }
    let size_i = i64::from(size.max(1));
    // 24 칸 → size 점. 계산은 1/256 점
    let to = |v: i32| i64::from(v) * size_i * 256 / 24;
    let half = 18 * size_i * 256 / (24 * 20); // 1.8 / 2 칸
    for py in 0..size {
        for px in 0..size {
            let (cx, cy) = (i64::from(px) * 256 + 128, i64::from(py) * 256 + 128);
            let mut best = i64::MAX;
            for s in segs {
                let (ax, ay, bx, by) = (to(s[0]), to(s[1]), to(s[2]), to(s[3]));
                let (dx, dy) = (bx - ax, by - ay);
                let len2 = dx * dx + dy * dy;
                let t = if len2 == 0 {
                    0
                } else {
                    (((cx - ax) * dx + (cy - ay) * dy) * 256 / len2).clamp(0, 256)
                };
                let (ex, ey) = (cx - ax - dx * t / 256, cy - ay - dy * t / 256);
                best = best.min(ex * ex + ey * ey);
            }
            let dist = (best as u64).isqrt() as i64;
            let a = (half + 128 - dist).clamp(0, 256);
            if a > 0 {
                c.blend(x + px, y + py, (a * 255 / 256) as u32, rgb);
            }
        }
    }
}

pub(crate) const ICON_FOLDER: [[i32; 4]; 6] = [
    [3, 7, 9, 7],
    [9, 7, 11, 9],
    [11, 9, 21, 9],
    [21, 9, 21, 19],
    [21, 19, 3, 19],
    [3, 19, 3, 7],
];
pub(crate) const ICON_FILE: [[i32; 4]; 7] = [
    [6, 3, 14, 3],
    [14, 3, 18, 7],
    [18, 7, 18, 21],
    [18, 21, 6, 21],
    [6, 21, 6, 3],
    [14, 3, 14, 7],
    [14, 7, 18, 7],
];

fn size_text(out: &mut Txt<24>, size: u64) {
    let _ = if size < 1024 {
        core::fmt::Write::write_fmt(out, format_args!("{size} B"))
    } else {
        core::fmt::Write::write_fmt(out, format_args!("{} KB", size.div_ceil(1024)))
    };
}

/// 아래 키 줄: 지금 창의 명령 줄 글을 (키, 설명)으로
pub(crate) fn keys<'a>(s: &'a str, out: &mut [(&'a str, &'a str); 12]) -> usize {
    let mut n = 0;
    for part in s
        .split("  ")
        .flat_map(|p| p.split(", "))
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        if n == out.len() {
            break;
        }
        // "[ ] 값" 처럼 키 자체에 빈칸이 있는 것 (조정 키 [ ])
        out[n] = match part.strip_prefix("[ ] ") {
            Some(d) => (&part[..3], d.trim()),
            None => part.split_once(' ').map_or((part, ""), |(k, d)| (k, d.trim())),
        };
        n += 1;
    }
    n
}

/// 누구나 아는 키를 빼고 앞으로 당긴 뒤 남은 수
pub(crate) fn drop_obvious(hs: &mut [(&str, &str); 12], n: usize) -> usize {
    let mut m = 0;
    for i in 0..n {
        if !crate::ui::obvious_key(hs[i].0) {
            hs[m] = hs[i];
            m += 1;
        }
    }
    m
}

/// 비껴서 겹칠 때 선택창이 밀리는 만큼 (가로, 세로)
pub(crate) const CASCADE: (u32, u32) = (20, 30);

/// 선택창 자리 `(x, y, 폭, 높이)`
/// 고르기 창의 목록 부분 자리와 오른쪽 정보 칸의 폭 (칸이 꺼졌거나 화면이 좁으면 0)
fn pick_place(c: &Canvas<'_>, k: Scale, v: &View<'_>) -> ((u32, u32, u32, u32), u32) {
    let want = v.side == Some(true) && matches!(v.kind, Kind::Rom(_) | Kind::Disk(_) | Kind::Tape);
    let sw = if want && c.w >= k.p(800) + k.p(SIDE_W) + k.p(16) {
        k.p(SIDE_W)
    } else {
        0
    };
    (win_place_wh(c.w, c.h, k, v.cascade, v.kind, sw), sw)
}

/// 정보 칸의 폭 (1280×800 기준 점)
const SIDE_W: u32 = 450;

/// `side` = 오른쪽에 붙는 칸의 폭 — 둘을 합쳐 가운데. 돌려주는 폭은 목록 부분
fn win_place_wh(cw: u32, ch: u32, k: Scale, cascade: bool, kind: Kind, side: u32) -> (u32, u32, u32, u32) {
    let p = |v: u32| k.p(v);
    let (w, h) = (p(800).min(cw), p(520).min(ch));
    let (mut x, mut y) = ((cw - w - side) / 2, (ch - h) / 2);
    // MIDI 파일 고르기: 왼쪽에 연주 목록 칸을 두고 오른쪽으로 (뒤의 전면창과 상관없이 가운데)
    if kind == Kind::Mid {
        return (crate::midilist::place_x(cw, k, w).1, y, w, h);
    }
    // 뒤에 창(슬롯 창)을 두고 뜰 때는 오른쪽 아래로 비껴서
    if cascade {
        x = (x + p(CASCADE.0)).min(cw - w - side);
        y = (y + p(CASCADE.1)).min(ch - h);
    }
    (x, y, w, h)
}

/// MIDI 파일 고르기 창의 자리 `(x, y, w, h)` (왼쪽 연주 목록 칸이 높이를 맞춤)
pub fn mid_win(cw: u32, ch: u32) -> (u32, u32, u32, u32) {
    win_place_wh(cw, ch, Scale::of(cw, ch), false, Kind::Mid, 0)
}

/// 목록 줄의 칸 경계 — 모든 줄이 같다: [이름 … 남는 폭 모두] [ROMtype: 오른쪽 맞춤, 크기 칸에 붙임] [크기: 오른쪽 맞춤].
/// ROMtype 칸보다 긴 글(드문 특수 종류)은 칸 안에서 잘린다
struct ListCols {
    bx: u32,
    bw: u32,
    colr: u32,
    size_w: u32,
    map_w: u32,
    map_right: u32,
    map_x: u32,
    show_map: bool,
    vhd: bool,
    /// MIDI 파일 고르기: 크기 앞에 곡 종류 이름표 칸 ([`crate::miditype`], `Cell::sys` 에 글)
    mid: bool,
    /// 가상 하드 창: 용량 이름표의 오른쪽 끝
    cap_right: u32,
    /// msxsort 이름표를 떼고 제목만 보임 (정보 칸이 켜져 있을 때)
    clean: bool,
}

/// 가상 하드 창: 왼쪽 목록이 차지하는 폭 (%), 줄 높이, 정보판 최소 높이 (1280×800 기준 점)
const VHD_LIST_PCT: u32 = 52;
const VHD_ROW_H: u32 = 46;
const VHD_PANEL_H: u32 = 292;
const VHD_TEXT: [u8; 3] = [0xc9, 0xa2, 0xff];
/// 하드 케이스 색: 고른 줄(호박색), 보통 줄(보라 테두리), 정보판 큰 그림
pub(crate) const TONE_SEL: crate::hddraw::Tone = crate::hddraw::Tone {
    line: [0x7a, 0x3a, 0x00],
    fill: ACC,
    plat: [0x4a, 0x30, 0x00],
    ring: [0x2a, 0x1a, 0x00],
    mark: [0x2a, 0x1a, 0x00],
    hub: [0x2a, 0x1a, 0x00],
};
pub(crate) const TONE_HARD: crate::hddraw::Tone = crate::hddraw::Tone {
    line: [0x7a, 0x3f, 0xd0],
    fill: [0x26, 0x2b, 0x5c],
    plat: [0x2b, 0x2f, 0x66],
    ring: VHD_FOLDER,
    mark: VHD_FOLDER,
    hub: ACC,
};
pub(crate) const TONE_ART: crate::hddraw::Tone = crate::hddraw::Tone {
    line: [0x7a, 0x3f, 0xd0],
    fill: [0x1a, 0x1f, 0x45],
    plat: [0x2b, 0x2f, 0x66],
    ring: VHD_FOLDER,
    mark: [0xc3, 0xc9, 0xee],
    hub: ACC,
};
pub(crate) const TONE_EMPTY: crate::hddraw::Tone = crate::hddraw::Tone {
    line: [0x5a, 0x62, 0x96],
    fill: [0x1a, 0x1f, 0x45],
    plat: [0x1a, 0x1f, 0x45],
    ring: [0x5a, 0x62, 0x96],
    mark: [0x5a, 0x62, 0x96],
    hub: [0x5a, 0x62, 0x96],
};
/// 정보판 바탕
const PANEL: [u8; 3] = [0x26, 0x2b, 0x5c];

impl ListCols {
    fn of(k: Scale, x: u32, w: u32, kind: Kind) -> Self {
        let p = |v: u32| k.p(v);
        let show_map = !matches!(kind, Kind::Vhd(_) | Kind::Hard(_) | Kind::Mid);
        let vhd = matches!(kind, Kind::Vhd(_));
        // 가상 하드 창: 왼쪽은 케이스 줄 목록 (창 폭의 절반 남짓, 오른쪽 끝에 스크롤 막대 자리), 오른쪽은 정보판
        let (bx, bw) = if vhd {
            (
                x + p(24),
                (w.saturating_sub(p(48)) * VHD_LIST_PCT / 100).saturating_sub(p(14)),
            )
        } else {
            (x + p(12), w.saturating_sub(p(24)))
        };
        let colr = if vhd {
            bx + bw
        } else {
            (x + w).saturating_sub(p(36))
        };
        let size_w = uifont::width(Face::Mono, "00000 KB", p(12));
        let map_w = uifont::width(Face::Semi, "ASCII16 SRAM", p(12)) + p(4);
        let map_right = colr.saturating_sub(if vhd { 0 } else { size_w + p(10) });
        // 용량 이름표의 오른쪽 끝 (케이스 줄 안, LED 앞)
        let cap_right = colr.saturating_sub(p(26));
        Self {
            bx,
            bw,
            colr,
            size_w,
            map_w,
            map_right,
            map_x: map_right.saturating_sub(map_w),
            show_map,
            vhd,
            mid: kind == Kind::Mid,
            cap_right,
            clean: false,
        }
    }

    /// 가상 하드 창 줄 하나: 하드 폴더는 하드디스크 케이스 (안에 폴더 이름), 보통 폴더는 선 상자
    fn vhd_row(&self, c: &mut Canvas<'_>, k: Scale, ry: u32, rh: u32, r: &Cell<'_>, sel: bool) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (bx, bw) = (self.bx, self.bw);
        let (y, h) = (ry + p(2), rh.saturating_sub(p(5)));
        let hard = r.dir && r.kind == VHD_MARK;
        let face = if sel { Face::Semi } else { Face::Regular };
        let nx = bx + p(60);
        if hard {
            let tone = if sel { TONE_SEL } else { TONE_HARD };
            boxed(c, bx, y, bw, h, p(10), t + 1, tone.line, tone.fill);
            let (fg, tag_bg, tag_fg) = if sel {
                (ON_ACC, ON_ACC, [0xff, 0xd4, 0x8a])
            } else {
                (VHD_TEXT, [0x3b, 0x2a, 0x6b], VHD_TEXT)
            };
            crate::hddraw::platter(c, bx + p(28), y + h / 2, h * 36 / 100, 0, tone, t, false);
            let tag = if r.cap.is_empty() {
                pick("가상 하드", "Virtual HD", "仮想HD")
            } else {
                r.cap
            };
            let tw = uifont::width(Face::Semi, tag, p(12));
            let (gw, th) = (tw + p(16), p(22));
            let (gx, gy) = (
                self.cap_right.saturating_sub(gw),
                y + h.saturating_sub(th) / 2,
            );
            status::rrect(c, gx, gy, gw, th, p(6), tag_bg);
            uifont::draw(
                c,
                Face::Semi,
                gx + p(8),
                gy,
                th,
                tag,
                p(12),
                tag_fg,
                tw + p(2),
            );
            uifont::draw(
                c,
                face,
                nx,
                y,
                h,
                r.name,
                p(16),
                fg,
                gx.saturating_sub(nx + p(8)),
            );
            crate::hddraw::disc(c, bx + bw - p(13), y + p(11), p(3), OK);
        } else {
            let (line, fill) = if sel { (ACC, ACC) } else { (CHIPLINE, CARD) };
            boxed(c, bx, y, bw, h, p(10), t, line, fill);
            let sz = p(22);
            icon(
                c,
                bx + p(17),
                y + h.saturating_sub(sz) / 2,
                sz,
                &ICON_FOLDER,
                if sel { ON_ACC } else { FOLDER },
            );
            let sys = if sel { ON_ACC } else { FAINT };
            let sw = if r.sys.is_empty() || r.sys == "-" {
                0
            } else {
                uifont::width(Face::Regular, r.sys, p(12))
            };
            uifont::draw(
                c,
                face,
                nx,
                y,
                h,
                r.name,
                p(15),
                if sel { ON_ACC } else { TEXT },
                self.colr
                    .saturating_sub(p(16))
                    .saturating_sub(nx + sw + p(12)),
            );
            if sw > 0 {
                uifont::draw(
                    c,
                    Face::Regular,
                    self.colr.saturating_sub(sw + p(14)),
                    y,
                    h,
                    r.sys,
                    p(12),
                    sys,
                    sw + p(2),
                );
            }
        }
    }

    /// MIDI 곡 종류 이름표의 오른쪽 끝 (크기 칸 앞)
    fn mid_right(&self, k: Scale) -> u32 {
        self.colr.saturating_sub(self.size_w + k.p(14))
    }

    /// 줄 하나 (위 `ry`, 높이 `rh`)
    fn row(&self, c: &mut Canvas<'_>, k: Scale, ry: u32, rh: u32, r: &Cell<'_>, sel: bool) {
        let p = |v: u32| k.p(v);
        if self.vhd {
            return self.vhd_row(c, k, ry, rh, r, sel);
        }
        let (bx, bw, colr) = (self.bx, self.bw, self.colr);
        if sel {
            status::rrect(c, bx, ry, bw, rh, p(9), ACC);
        }
        let (fg, sub) = if sel { (ON_ACC, ON_ACC) } else { (TEXT, MUTED) };
        let sq = p(14);
        let hard = r.dir && r.kind == VHD_MARK;
        let marked = !r.dir && r.kind == MID_MARK;
        status::rrect(
            c,
            bx + p(12),
            ry + (rh - sq) / 2,
            sq,
            sq,
            p(4),
            if marked {
                OK
            } else if sel {
                ON_ACC
            } else if hard {
                VHD_FOLDER
            } else if r.dir {
                FOLDER
            } else {
                FILE
            },
        );
        let nx = bx + p(12) + sq + p(10);
        let face = if sel { Face::Semi } else { Face::Regular };
        // 파일 줄의 이름 끝은 종류를 아직 몰라도 늘 같은 자리
        let name_end = if r.dir {
            colr.saturating_sub(p(20))
        } else if self.show_map {
            self.map_x.saturating_sub(p(10))
        } else if self.mid {
            self.mid_right(k).saturating_sub(crate::miditype::tag_w(k) + p(10))
        } else {
            colr.saturating_sub(self.size_w + p(10))
        };
        let shown = if self.clean && !r.dir {
            crate::gameinfo::clean_name(r.name)
        } else {
            Txt::from(r.name)
        };
        uifont::draw(
            c,
            face,
            nx,
            ry,
            rh,
            shown.as_str(),
            p(14),
            if hard && !sel {
                VHD_FOLDER
            } else if marked && !sel {
                OK
            } else {
                fg
            },
            name_end.saturating_sub(nx),
        );
        if r.dir {
            uifont::draw(
                c,
                face,
                colr.saturating_sub(p(8)),
                ry,
                rh,
                "›",
                p(14),
                sub,
                p(12),
            );
            return;
        }
        // MIDI 곡 종류 (모르는 동안은 빈 칸 — IO 코어가 앞부분을 읽어 오면 그 줄만 다시 그림)
        if let Some(t) = crate::miditype::MidiType::parse(r.sys).filter(|_| self.mid) {
            let _ = crate::miditype::draw_tag(c, k, self.mid_right(k), ry, rh, t);
        }
        if self.show_map {
            let tw = uifont::width(face, r.kind, p(12)).min(self.map_w);
            uifont::draw(
                c,
                face,
                self.map_right.saturating_sub(tw),
                ry,
                rh,
                r.kind,
                p(12),
                sub,
                tw,
            );
        }
        if !self.vhd {
            let mut s: Txt<24> = Txt::new();
            size_text(&mut s, r.size);
            let sw = uifont::width(Face::Mono, s.as_str(), p(12));
            uifont::draw(
                c,
                Face::Mono,
                colr.saturating_sub(sw),
                ry,
                rh,
                s.as_str(),
                p(12),
                sub,
                p(90),
            );
        }
    }
}

/// 정보 칸에 그릴 그림: `px` 는 0x00RRGGBB, `w`×`h`. `id` 는 그림이 바뀔 때마다 다른 수
pub struct Shot<'a> {
    pub px: &'a [u32],
    pub w: u32,
    pub h: u32,
    pub id: u32,
}

/// 정보 칸의 내용
pub struct Side<'a> {
    /// 새 DB(또는 파일 이름의 이름표)에서 알아낸 것
    pub info: Option<&'a crate::gameinfo::Info>,
    /// 알아낸 것이 없을 때 보일 이름
    pub name: &'a str,
    /// 아직 알아내는 중
    pub busy: bool,
    pub shot: Option<Shot<'a>>,
}

/// 정보 칸을 그린다 (`geo.side` 자리). 이 칸만 다시 그려도 된다. `scaled` 는 그림을 늘리고 줄이는 자리
pub fn draw_side(c: &mut Canvas<'_>, at: (u32, u32, u32, u32), v: &Side<'_>, scaled: &mut [u32]) {
    let (x, y, w, h) = at;
    if w == 0 {
        return;
    }
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    // 바탕: 창의 테두리와 둥근 모서리는 남긴다
    let r = p(14);
    rect(c, x, y + t, w.saturating_sub(r), h.saturating_sub(2 * t), CARD);
    rect(c, x + w.saturating_sub(r), y + r, r.saturating_sub(t), h.saturating_sub(2 * r), CARD);
    rect(c, x, y + p(20), t, h.saturating_sub(p(40)), LINE);
    let (bx, bw) = (x + p(35), w.saturating_sub(p(70)));
    let mut yy = y + p(19);
    let ih = (bw * 3 / 4).min(h * 56 / 100);
    rect(c, bx, yy, bw, ih, [0x0b, 0x0d, 0x1c]);
    match &v.shot {
        Some(s) if s.w > 0 && s.h > 0 => {
            // 비율을 지켜 칸 안에 가득
            let (dw, dh) = if u64::from(bw) * u64::from(s.h) <= u64::from(ih) * u64::from(s.w) {
                (bw, (bw * s.h / s.w).max(1))
            } else {
                ((ih * s.w / s.h).max(1), ih)
            };
            let n = (dw * dh) as usize;
            if let (Some(out), true) = (scaled.get_mut(..n), s.px.len() >= (s.w * s.h) as usize) {
                for dy in 0..dh {
                    let sy = (dy * s.h / dh) * s.w;
                    for dx in 0..dw {
                        out[(dy * dw + dx) as usize] = c.px(s.px[(sy + dx * s.w / dw) as usize]);
                    }
                }
                c.blit(bx + (bw - dw) / 2, yy + (ih - dh) / 2, dw, dh, out, s.id);
            }
        }
        _ => {
            let msg = if v.busy {
                "…"
            } else {
                pick("스크린샷 없음", "No screenshot", "画像なし")
            };
            let mw = uifont::width(Face::Regular, msg, p(13)).min(bw);
            uifont::draw(c, Face::Regular, bx + (bw - mw) / 2, yy, ih, msg, p(13), FAINT, mw + p(2));
        }
    }
    yy += ih + p(10);
    let title = v.info.map_or(v.name, |i| i.title.as_str());
    uifont::draw(c, Face::Bold, bx, yy, p(30), title, p(20), TEXT, bw);
    yy += p(32);
    let Some(i) = v.info else {
        let msg = if v.busy {
            pick("알아보는 중…", "Looking up…", "確認中…")
        } else {
            pick("정보 없음", "No information", "情報なし")
        };
        if !v.name.is_empty() {
            uifont::draw(c, Face::Regular, bx, yy, p(24), msg, p(13), MUTED, bw);
        }
        return;
    };
    if !i.orig.is_empty() {
        let head = pick("원래: ", "Original: ", "原題: ");
        let hw = uifont::draw(c, Face::Regular, bx, yy, p(18), head, p(12), FAINT, bw);
        uifont::draw(c, Face::Regular, bx + hw, yy, p(18), i.orig.as_str(), p(12), MUTED, bw.saturating_sub(hw));
        yy += p(20);
    }
    // 세대 · 음원 · 매퍼
    let mut cx = bx;
    for s in [i.generation.as_str(), i.sound.as_str(), i.mapper.as_str()] {
        if s.is_empty() {
            continue;
        }
        let tw = uifont::width(Face::Semi, s, p(12));
        let cw = tw + p(16);
        if cx + cw > bx + bw {
            break;
        }
        boxed(c, cx, yy + p(2), cw, p(24), p(7), t, CHIPLINE, CHIP);
        uifont::draw(c, Face::Semi, cx + p(8), yy + p(2), p(24), s, p(12), TEXT, tw + p(2));
        cx += cw + p(6);
    }
    yy += p(34);
    let half = bw / 2 + p(10);
    let pairs = [
        [(pick("회사", "Maker", "会社"), i.company.as_str()), (pick("연도", "Year", "年"), i.year.as_str())],
        [(pick("국가", "Country", "国"), i.country.as_str()), (pick("꼬리표", "Tag", "区分"), i.tag.as_str())],
    ];
    let lw = p(58);
    for row in pairs {
        for (n, (label, value)) in row.iter().enumerate() {
            let (cx, cw) = if n == 0 { (bx, half) } else { (bx + half, bw - half) };
            uifont::draw(c, Face::Regular, cx, yy, p(24), label, p(12), MUTED, lw);
            let value = if value.is_empty() { "-" } else { value };
            uifont::draw(c, Face::Semi, cx + lw, yy, p(24), value, p(13), TEXT, cw.saturating_sub(lw + p(6)));
        }
        yy += p(25);
    }
    // 되는 기종 (하나도 모르면 줄을 내지 않는다)
    if i.compat == *b"????" {
        return;
    }
    yy += p(6);
    let gap = p(6);
    let cw = bw.saturating_sub(3 * gap) / 4;
    for (n, name) in crate::gamedb::TIERS.iter().enumerate() {
        let cx = bx + n as u32 * (cw + gap);
        let (line, fg, q) = match i.compat[n] {
            b'O' => (ACC, ACC, false),
            b'X' => (CHIPLINE, FAINT, false),
            _ => (LINE, FAINT, true),
        };
        boxed(c, cx, yy, cw, p(28), p(7), t, line, CARD);
        let mut label: Txt<16> = Txt::new();
        label.push(name);
        if q {
            label.push(" ?");
        }
        let tw = uifont::width(Face::Semi, label.as_str(), p(12)).min(cw);
        uifont::draw(c, Face::Semi, cx + (cw - tw) / 2, yy, p(28), label.as_str(), p(12), fg, tw + p(2));
    }
}

/// 이미 `geo` 대로 그려 둔 창에서 목록의 `i` 번째 줄만 다시 그린다 (ROMtype 칸이 채워졌을 때 — 창 전체를 다시 그리지 않게).
/// 그린 사각형 `(x0, y0, x1, y1)`. 그 줄이 보이지 않으면 `None`
pub fn draw_row<'r>(
    c: &mut Canvas<'_>,
    v: &View<'_>,
    geo: &Geo,
    i: usize,
    row: &dyn Fn(usize) -> Cell<'r>,
) -> Option<(u32, u32, u32, u32)> {
    if geo.row_h == 0 || i < geo.top || i >= geo.top + geo.vis || i >= geo.rows {
        return None;
    }
    let k = Scale::of(c.w, c.h);
    let (x, _, w, _) = pick_place(c, k, v).0;
    let mut cols = ListCols::of(k, x, w, v.kind);
    cols.clean = v.side == Some(true);
    let (rh, ry) = (geo.row_h, geo.list_y + (i - geo.top) as u32 * geo.row_h);
    status::rrect(c, cols.bx, ry, cols.bw, rh, 0, CARD); // 그 줄 바탕 (창 안쪽 색)
    cols.row(c, k, ry, rh, &row(i), i == v.sel && !v.dim);
    Some((cols.bx, ry, cols.bx + cols.bw, ry + rh))
}

/// 창을 그린다. 돌려줌 = 목록·드라이브 칸 자리(마우스)
pub fn draw<'r>(c: &mut Canvas<'_>, v: &View<'_>, row: &dyn Fn(usize) -> Cell<'r>) -> Geo {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let ((x, y, w, h), sw) = pick_place(c, k, v);
    let (lx, lw) = (x + p(24), w.saturating_sub(p(48)));

    // 키 칩 자리: 한 줄에 안 들면 두 줄 (창 높이를 정하려고 먼저 계산)
    let mut hs = [("", ""); 12];
    let mut n = keys(v.kind.keys(v.in_arc), &mut hs);
    // 선택창에는 지우기·새 폴더가 없고, ←/→ 페이지는 칩 없이 둔다 — 글에 있어도 칩을 내지 않는다.
    // 가상 하드 창은 Enter 하나(하드 폴더면 마운트, 아니면 가상 하드 추가)라 A-Z 는 칩을 내지 않고, Ins·Del·F4 는 아래에서 직접 넣는다
    let vhd = matches!(v.kind, Kind::Vhd(_));
    let mut m = 0;
    for i in 0..n {
        let drop = matches!(hs[i].0, "Del" | "Ins")
            || (vhd && !matches!(hs[i].0, "Enter" | "Backspace" | "Esc"));
        if !drop {
            hs[m] = hs[i];
            m += 1;
        }
    }
    n = m;
    if v.side.is_some() && matches!(v.kind, Kind::Rom(_) | Kind::Disk(_) | Kind::Tape) && n < hs.len() {
        hs[n] = ("F1", pick("정보 칸", "Info", "情報"));
        n += 1;
    }
    if vhd {
        // 가상 하드 창: Ins 폴더 추가 · Del 폴더 삭제(빈 폴더만) · F4 마운트 해제
        for chip in [
            ("Ins", pick("폴더 추가", "Add folder", "フォルダ追加")),
            ("Del", pick("폴더 삭제", "Delete folder", "フォルダ削除")),
            ("F4", pick("마운트 해제", "Unmount", "マウント解除")),
        ] {
            if n < hs.len() {
                hs[n] = chip;
                n += 1;
            }
        }
    }
    // MIDI 파일 고르기의 Enter 는 '목록에 넣기' 라 당연하지 않다 — 남긴다
    if v.kind != Kind::Mid {
        n = drop_obvious(&mut hs, n);
    }
    let one = |key: &str, desc: &str| {
        uifont::width(Face::Mono, key, p(11))
            + p(16)
            + if desc.is_empty() {
                0
            } else {
                p(6) + uifont::width(Face::Regular, desc, p(12))
            }
    };
    let gap = p(16);
    let mut at = [(0u32, 0u32); 12];
    let (mut kx, mut line) = (0u32, 0u32);
    for (i, (key, desc)) in hs[..n].iter().enumerate() {
        let ow = one(key, desc);
        if kx > 0 && kx + ow > lw {
            kx = 0;
            line += 1;
        }
        at[i] = (kx, line);
        kx += ow + gap;
    }
    let kh = p(28);
    let cmd_h = (line + 1) * kh + p(18);

    status::rrect(c, x + p(6), y + p(12), w + sw, h, p(14), SHADOW);
    boxed(
        c,
        x,
        y,
        w + sw,
        h,
        p(14),
        t,
        if v.cascade { ACC } else { LINE },
        CARD,
    );

    // 머리: 네 색 줄 · 제목 · 항목 수
    let hh = p(52);
    for (i, col) in STRIPES.iter().enumerate() {
        status::rrect(
            c,
            x + p(24) + p(6 * i as u32),
            y + (hh - p(28)) / 2,
            p(4),
            p(28),
            p(2),
            *col,
        );
    }
    let tx = x + p(24 + 22 + 12);
    let mut title: Txt<128> = Txt::new();
    short_title(v.kind, &mut title);
    let mut count: Txt<40> = Txt::new();
    let _ = core::fmt::Write::write_fmt(
        &mut count,
        format_args!("{}{}", v.count, pick("개 항목", " items", " 項目")),
    );
    let cw = uifont::width(Face::Regular, count.as_str(), p(12));
    let cx = (x + w).saturating_sub(p(24) + cw);
    uifont::draw(
        c,
        Face::Bold,
        tx,
        y,
        hh,
        title.as_str(),
        p(17),
        TEXT,
        cx.saturating_sub(tx + p(12)),
    );
    uifont::draw(
        c,
        Face::Regular,
        cx,
        y,
        hh,
        count.as_str(),
        p(12),
        MUTED,
        cw + p(2),
    );
    rect(c, lx, y + hh, lw, t, LINE);

    // 경로 줄
    let (py, ph) = (y + hh + t, p(34));
    let end = lx + lw;
    let mut rx = lx + p(4);
    rx += uifont::draw(
        c,
        Face::Regular,
        rx,
        py,
        ph,
        pick("드라이브", "Drive", "ドライブ"),
        p(13),
        MUTED,
        end.saturating_sub(rx),
    );
    let mut chip = (lx, py, rx.saturating_sub(lx), ph);
    // 마지막 조각만 호박색 굵게. 드라이브 목록을 보는 중이면 경로가 비어 있다
    let parts = || core::iter::once(v.drive).chain(v.path.split(" > ").filter(|s| !s.is_empty()));
    let total = parts().count();
    if !v.path.is_empty() || v.drive != tr(S::Drives) {
        for (i, part) in parts().enumerate() {
            if rx + p(40) >= end {
                break;
            }
            rx += p(8);
            rx += uifont::draw(c, Face::Regular, rx, py, ph, "›", p(13), FAINT, p(20));
            rx += p(8);
            let last = i + 1 == total;
            rx += uifont::draw(
                c,
                if last { Face::Semi } else { Face::Regular },
                rx,
                py,
                ph,
                part,
                p(13),
                if last { ACC } else { TEXT },
                end.saturating_sub(rx),
            );
            if i == 0 {
                chip.2 = rx.saturating_sub(lx);
            }
        }
    }
    rect(c, lx, py + ph, lw, t, LINE);

    // 키 칩 그리기 (자리는 위에서 계산)
    let mut chips = [(0, 0, 0, 0, 0u8); 14];
    let mut chip_n = 0;
    let cmd_y = (y + h).saturating_sub(cmd_h);
    rect(c, lx, cmd_y, lw, t, LINE);
    for (i, (key, desc)) in hs[..n].iter().enumerate() {
        let (ax, al) = at[i];
        let (mut kx, ky) = (lx + ax, cmd_y + p(9) + al * kh);
        // 마우스로 누를 수 있게 칩(키 + 설명) 자리를 적어 둔다
        let code = match *key {
            "Esc" => 0x29,
            "Ins" => 0x49,
            "Del" => 0x4C,
            "F3" => 0x3C,
            "F4" => 0x3D,
            "F5" => 0x3E,
            "F1" => 0x3A,
            _ => 0,
        };
        if code != 0 && chip_n < chips.len() {
            chips[chip_n] = (kx, ky, one(key, desc), kh, code);
            chip_n += 1;
        }
        let kw = uifont::width(Face::Mono, key, p(11)) + p(16);
        let bh = p(20);
        status::rrect(c, kx, ky + (kh - bh) / 2, kw, bh, p(6), HEADBG);
        uifont::draw(
            c,
            Face::Mono,
            kx + p(8),
            ky + (kh - bh) / 2,
            bh,
            key,
            p(11),
            MUTED,
            kw,
        );
        kx += kw;
        if !desc.is_empty() {
            kx += p(6);
            uifont::draw(
                c,
                Face::Regular,
                kx,
                ky,
                kh,
                desc,
                p(12),
                MUTED,
                (lx + lw).saturating_sub(kx),
            );
        }
    }

    // 목록: 메뉴처럼 줄 31, 고른 줄 호박색, 앞에 색 네모 (가상 하드 창은 케이스 줄)
    let area_y = py + ph + t + p(6);
    let rh = p(if vhd { VHD_ROW_H } else { 31 }).max(1);

    let vis = (cmd_y.saturating_sub(area_y + p(6)) / rh).max(1) as usize;
    let top = scroll(v.sel, v.top, vis, v.rows);
    let mut cols = ListCols::of(k, x, w, v.kind);
    cols.clean = v.side == Some(true);
    let (bx, bw, map_x) = (cols.bx, cols.bw, cols.map_x);
    let mut sel_y = area_y;
    for n in 0..vis.min(v.rows.saturating_sub(top)) {
        let i = top + n;
        let ry = area_y + n as u32 * rh;
        if i == v.sel {
            sel_y = ry;
        }
        cols.row(c, k, ry, rh, &row(i), i == v.sel && !v.dim);
    }
    if v.error {
        uifont::draw(
            c,
            Face::Regular,
            lx,
            area_y + rh,
            rh,
            tr(S::CannotRead),
            p(14),
            FOLDER,
            lw,
        );
    } else if v.count == 0 && !v.loading {
        uifont::draw(
            c,
            Face::Regular,
            lx,
            area_y + if v.rows > 0 { rh } else { 0 },
            rh,
            v.kind.empty(v.in_arc),
            p(14),
            MUTED,
            lw,
        );
    }
    // 가상 하드 창: 오른쪽 정보판 (고른 폴더의 하드디스크 그림과 설명)
    let mut art = (0, 0, 0, 0);
    if vhd {
        let (ax, aw) = (bx + bw + p(24), (lx + lw).saturating_sub(bx + bw + p(24)));
        let ph_ = (vis as u32 * rh)
            .max(p(VHD_PANEL_H))
            .min(cmd_y.saturating_sub(area_y + p(6)));
        art = vhd_panel(c, k, (ax, area_y, aw, ph_), &row(v.sel), 0);
    }
    // 스크롤 막대 (가상 하드 창은 목록 오른쪽 끝)
    if v.rows > vis {
        let (sx, sy, sh) = (
            if vhd {
                bx + bw + p(6)
            } else {
                (x + w).saturating_sub(p(10))
            },
            area_y,
            vis as u32 * rh,
        );
        status::rrect(c, sx, sy, p(5), sh, p(3), CHIP);
        let th = (u64::from(sh) * vis as u64 / v.rows as u64) as u32;
        let th = th.max(p(24)).min(sh);
        let ty = (u64::from(sh) * top as u64 / v.rows as u64) as u32;
        status::rrect(c, sx, sy + ty.min(sh - th), p(5), th, p(3), THUMB);
    }
    Geo {
        list_x: bx,
        list_y: area_y,
        list_w: bw,
        row_h: rh,
        vis,
        top,
        rows: v.rows,
        chip,
        win: (x, y, w + sw, h),
        anchor: (map_x, sel_y, sel_y + rh),
        chips,
        art,
        side: if sw > 0 { (x + w, y, sw, h) } else { (0, 0, 0, 0) },
    }
}

/// 가상 하드 창의 정보판: 바탕 상자 + 고른 폴더의 하드디스크 그림 + 이름·SYSTEM·용량·종류.
/// `step` = 원판이 돈 칸. 돌려줌 = 그림 자리 `(x, y, 폭, 높이)` (움직일 때 이 자리만 [`draw_art`] 로 다시 그린다)
fn vhd_panel(
    c: &mut Canvas<'_>,
    k: Scale,
    rect: (u32, u32, u32, u32),
    cell: &Cell<'_>,
    step: u32,
) -> (u32, u32, u32, u32) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let (x, y, w, h) = rect;
    boxed(c, x, y, w, h, p(12), t, LINE, PANEL);
    let pad = p(14);
    let aw = w.saturating_sub(2 * pad);
    let ah = draw_art(c, k, (x + pad, y + p(12), aw, 0), cell, step);
    let art = (x + pad, y + p(12), aw, ah);
    let hard = cell.dir && cell.kind == VHD_MARK;
    let (tx, mut ty) = (x + pad, y + p(12) + ah + p(8));
    let lh = p(26);
    if cell.name == ".." {
        uifont::draw(
            c,
            Face::Regular,
            tx,
            ty,
            lh,
            pick("위 폴더로", "Parent folder", "上のフォルダ"),
            p(14),
            MUTED,
            aw,
        );
        return art;
    }
    // 이름 + 상태 이름표
    let (tag, tag_bg, tag_fg) = if hard {
        (
            pick("가상 하드", "Virtual HD", "仮想HD"),
            [0x1f, 0x5a, 0x3a],
            [0x6e, 0xe7, 0xa8],
        )
    } else {
        (pick("하드 아님", "Not a hard", "HDではない"), CHIP, MUTED)
    };
    let gw = uifont::width(Face::Semi, tag, p(12)) + p(20);
    uifont::draw(
        c,
        Face::Bold,
        tx,
        ty,
        lh,
        cell.name,
        p(17),
        TEXT,
        aw.saturating_sub(gw + p(8)),
    );
    status::rrect(c, tx + aw - gw, ty + p(2), gw, lh - p(4), p(10), tag_bg);
    uifont::draw(
        c,
        Face::Semi,
        tx + aw - gw + p(10),
        ty + p(2),
        lh - p(4),
        tag,
        p(12),
        tag_fg,
        gw,
    );
    ty += lh + p(2);
    let line = |c: &mut Canvas<'_>, ty: u32, label: &str, val: &str, col: [u8; 3]| {
        uifont::draw(c, Face::Regular, tx, ty, lh, label, p(13), FAINT, aw / 3);
        let vw = uifont::width(Face::Regular, val, p(13)).min(aw * 2 / 3);
        uifont::draw(
            c,
            Face::Regular,
            tx + aw - vw,
            ty,
            lh,
            val,
            p(13),
            col,
            vw + p(2),
        );
    };
    let sys = if cell.sys.is_empty() { "…" } else { cell.sys };
    line(
        c,
        ty,
        "SYSTEM",
        sys,
        if cell.sys == "-" { FAINT } else { TEXT },
    );
    ty += lh;
    if hard {
        line(
            c,
            ty,
            pick("용량", "Size", "容量"),
            if cell.cap.is_empty() { "…" } else { cell.cap },
            TEXT,
        );
        ty += lh;
        line(c, ty, pick("종류", "Type", "種類"), "X86MSX.VHD", VHD_TEXT);
    } else {
        wrapped(
            Some(c),
            tx,
            ty + p(2),
            p(20),
            pick(
                "Enter 를 누르면 이 폴더를 하드 폴더로 만듭니다",
                "Press Enter to make this a hard folder",
                "Enter でこのフォルダをハードフォルダにします",
            ),
            p(13),
            aw,
            WARNTXT,
        );
    }
    art
}

/// 하드디스크 그림만 다시 그린다 (원판 움직임). 자리 `(x, y, 폭, _)`, 돌려줌 = 높이
pub fn draw_art_at(
    c: &mut Canvas<'_>,
    art: (u32, u32, u32, u32),
    cell: &Cell<'_>,
    step: u32,
) -> u32 {
    let k = Scale::of(c.w, c.h);
    draw_art(c, k, art, cell, step)
}

fn draw_art(
    c: &mut Canvas<'_>,
    k: Scale,
    at: (u32, u32, u32, u32),
    cell: &Cell<'_>,
    step: u32,
) -> u32 {
    let p = |v: u32| k.p(v);
    let hard = cell.dir && cell.kind == VHD_MARK;
    let tone = if hard { TONE_ART } else { TONE_EMPTY };
    let label = if hard {
        if cell.cap.is_empty() {
            pick("가상 하드", "Virtual HD", "仮想HD")
        } else {
            cell.cap
        }
    } else {
        pick("하드 아님", "Not a hard", "HDではない")
    };
    let mut put = |c: &mut Canvas<'_>, lx: u32, ly: u32, lw: u32, lh: u32| {
        status::rrect(
            c,
            lx,
            ly,
            lw,
            lh,
            p(5),
            if hard { [0x2b, 0x2f, 0x66] } else { PANEL },
        );
        let tw = uifont::width(Face::Regular, label, p(13)).min(lw);
        uifont::draw(
            c,
            Face::Regular,
            lx + (lw - tw) / 2,
            ly,
            lh,
            label,
            p(13),
            if hard { TEXT } else { FAINT },
            tw + p(2),
        );
    };
    crate::hddraw::art(c, at.0, at.1, at.2, hard, step, tone, PANEL, &mut put)
}

/// 팝업의 짧은 제목: 어디에 꽂을 것인지만
fn short_title(kind: Kind, out: &mut Txt<128>) {
    use core::fmt::Write;
    match kind {
        Kind::Rom(n) => {
            let _ = write!(
                out,
                "{} {} {}",
                pick("슬롯", "Slot", "スロット"),
                n + 1,
                pick("카트리지", "cartridge", "カートリッジ")
            );
        }
        Kind::Disk(d) => {
            let _ = write!(
                out,
                "{} {} {}",
                pick("드라이브", "Drive", "ドライブ"),
                if d == 0 { 'A' } else { 'B' },
                pick("디스크", "disk", "ディスク")
            );
        }
        Kind::Tape => {
            let _ = out.write_str(pick("카세트 테이프", "Cassette tape", "カセットテープ"));
        }
        Kind::Hard(_) => {
            let _ = out.write_str(pick("하드 디스크", "Hard disk", "ハードディスク"));
        }
        Kind::Any => {
            let _ = out.write_str(pick("롬 파일", "ROM file", "ROMファイル"));
        }
        Kind::Vhd(_) | Kind::Mid => kind.title(out),
    }
}

/// 드라이브 풀다운 — 시안 `SubMenus` 의 목록 모양(안 여백 6, 줄 31, 고른 줄 호박색). 돌려줌 = 줄 자리 `(x, 첫 줄 y, 폭, 줄 높이, 첫 번호, 줄 수)`
#[allow(clippy::too_many_arguments)]
pub fn draw_drives<'n>(
    c: &mut Canvas<'_>,
    chip: (u32, u32, u32, u32),
    n: usize,
    name: &dyn Fn(usize) -> &'n str,
    sel: usize,
    cur: usize,
    max_rows: usize,
) -> (u32, u32, u32, u32, usize, usize) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let (t, pad, rh) = (k.line(), p(6), p(31).max(1));
    let vis = n.min(max_rows);
    let top = (sel + 1).saturating_sub(vis).min(n.saturating_sub(vis));
    let w = p(260).min(c.w);
    let h = vis as u32 * rh + 2 * pad + 2 * t;
    let (x, y) = (chip.0.min(c.w - w), chip.1 + chip.3 + p(6));
    status::rrect(c, x + p(3), y + p(8), w, h, p(12), SHADOW);
    boxed(c, x, y, w, h, p(12), t, LINE, CARD);
    let (rx, ry0, rw) = (x + t + pad, y + t + pad, w.saturating_sub(2 * (t + pad)));
    for i in 0..vis {
        let v = top + i;
        let ry = ry0 + i as u32 * rh;
        let on = v == sel;
        if on {
            status::rrect(c, rx, ry, rw, rh, p(9), ACC);
        }
        let color = if on { ON_ACC } else { TEXT };
        let face = if on { Face::Semi } else { Face::Regular };
        uifont::draw(
            c,
            face,
            rx + p(12),
            ry,
            rh,
            name(v),
            p(14),
            color,
            rw.saturating_sub(p(44)),
        );
        // 지금 드라이브 표시
        if v == cur {
            status::rrect(
                c,
                (rx + rw).saturating_sub(p(18)),
                ry + (rh - p(6)) / 2,
                p(6),
                p(6),
                p(3),
                if on { ON_ACC } else { ACC },
            );
        }
    }
    (rx, ry0, rw, rh, top, vis)
}

/// 롬 종류 풀다운 — 드라이브 풀다운과 같은 모양(줄 31, 고른 줄 호박색, 묶음 제목은 알림 줄).
/// `anchor` = `(x, 고른 줄 위, 고른 줄 아래)`: 아래에 자리가 있으면 아래, 없으면 위로, 둘 다 모자라면 화면 안으로 당긴다.
/// `row(k)` = 보이는 k 번째 줄 `(글, 묶음 제목인가, 고른 줄인가)`. 돌려줌 = 그린 사각형 (그림자 포함)
pub fn draw_types(
    c: &mut Canvas<'_>,
    vis: usize,
    row: &dyn Fn(usize) -> Option<(&'static str, bool, bool)>,
    ask: bool,
    anchor: Option<(u32, u32, u32)>,
) -> (u32, u32, u32, u32) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let (t, pad) = (k.line(), p(6));
    let w = p(if ask { 380 } else { 280 }).min(c.w);
    let ask_h = if ask { p(30) } else { 0 };
    // 낮은 화면에서는 줄을 낮춰 다 보이게
    let rh = p(31)
        .min(c.h.saturating_sub(ask_h + 2 * (pad + t) + p(12)) / vis.max(1) as u32)
        .max(1);
    let h = (ask_h + vis as u32 * rh + 2 * (pad + t)).min(c.h);
    let (x, y) = match anchor {
        Some((ax, top, bottom)) => {
            let y = if bottom + p(4) + h + p(6) <= c.h {
                bottom + p(4)
            } else if top >= h + p(10) {
                top - h - p(4)
            } else {
                c.h.saturating_sub(h + p(6))
            };
            (ax.min(c.w - w), y)
        }
        None => ((c.w - w) / 2, (c.h - h) / 2),
    };
    status::rrect(c, x + p(3), y + p(8), w, h, p(12), SHADOW);
    boxed(c, x, y, w, h, p(12), t, LINE, CARD);
    let (rx, rw) = (x + t + pad, w.saturating_sub(2 * (t + pad)));
    let mut ly = y + t + pad;
    if ask {
        uifont::draw(
            c,
            Face::Regular,
            rx + p(12),
            ly,
            p(26),
            tr(S::TpAsk),
            p(12),
            ACC,
            rw.saturating_sub(p(24)),
        );
        ly += ask_h;
    }
    for i in 0..vis {
        let Some((text, head, on)) = row(i) else {
            break;
        };
        let ry = ly + i as u32 * rh;
        if head {
            uifont::draw(
                c,
                Face::Semi,
                rx + p(12),
                ry,
                rh,
                text,
                p(12),
                MUTED,
                rw.saturating_sub(p(24)),
            );
            continue;
        }
        if on {
            status::rrect(c, rx, ry, rw, rh, p(9), ACC);
        }
        let face = if on { Face::Semi } else { Face::Regular };
        uifont::draw(
            c,
            face,
            rx + p(26),
            ry,
            rh,
            text,
            p(14),
            if on { ON_ACC } else { TEXT },
            rw.saturating_sub(p(38)),
        );
    }
    (
        x,
        y,
        (w + p(3)).min(c.w - x),
        (h + p(8)).min(c.h.saturating_sub(y)),
    )
}

/// 기종 고르기 창의 한 줄
pub struct MachRow<'a> {
    pub name: &'a str,
    /// 지금 기종 (초록 점)
    pub current: bool,
    pub selected: bool,
    /// 켤 수 없는 이유 (비면 켤 수 있음)
    pub why: &'a str,
    /// 이유 칩을 붉게 (없으면 노랗게)
    pub bad: bool,
}

/// 글을 낱말 단위로 `max` 폭에 나눠 그린다 (넘치는 낱말이 하나면 그대로 잘림). 돌려줌 = 줄 수
#[allow(clippy::too_many_arguments)]
pub(crate) fn wrapped(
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
        let mut end = s.len();
        while uifont::width(Face::Regular, &s[start..end], px) > max {
            match s[start..end].rfind(' ') {
                Some(i) if i > 0 => end = start + i,
                _ => break,
            }
        }
        if let Some(cv) = c.as_deref_mut() {
            uifont::draw(
                cv,
                Face::Regular,
                x,
                y + n * lh,
                lh,
                &s[start..end],
                px,
                color,
                max,
            );
        }
        n += 1;
        start = end;
        while s[start..].starts_with(' ') {
            start += 1;
        }
    }
    n
}

/// 확인·고르기 창 — 시안 `Confirm` (동그란 아이콘 + 물음, 덧붙임, 아래 단추 줄). `icon_kind` 0 = 끝내기(전원), 1 = 재시작, 2 = 주의(삼각형).
/// `buttons` = (키 칩, 글) 둘, `sel` = 고른 단추(호박색), `hint` = 카드 아래 키 안내. 바탕까지 화면 가득 그린다
#[allow(clippy::too_many_arguments)]
pub fn draw_ask(
    c: &mut Canvas<'_>,
    icon_kind: u8,
    ask: &str,
    note: &str,
    buttons: [(&str, &str); 2],
    sel: usize,
    hint: &str,
) -> [(u32, u32, u32, u32); 2] {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let (cw, chh) = (c.w, c.h);
    let bw = |key: &str, label: &str| {
        p(32)
            + uifont::width(Face::Mono, key, p(11))
            + p(12)
            + p(8)
            + uifont::width(Face::Bold, label, p(14))
    };
    let two = p(19 * 2 + 10) + bw(buttons[0].0, buttons[0].1) + bw(buttons[1].0, buttons[1].1);
    let w = p(440)
        .max(two)
        .max(uifont::width(Face::Bold, ask, p(17)) + p(23 * 2 + 60))
        .min(cw);
    let lw = w.saturating_sub(p(46));
    let lh = p(21).max(1);
    let lines = wrapped(None, 0, 0, lh, note, p(13), lw, MUTED).max(2);
    let body = p(22 + 46 + 14) + lines * lh + p(18);
    let bar = p(14 + 38 + 14);
    let h = body + bar + 3 * t;
    let (x, y) = ((cw - w) / 2, chh.saturating_sub(h) / 2);
    crate::damage::note_win(x, y, (w + p(4)).min(cw - x), (h + p(12)).min(chh - y));
    status::rrect(c, x + p(4), y + p(12), w, h, p(14), SHADOW);
    boxed(
        c,
        x,
        y,
        w,
        h,
        p(14),
        t,
        if icon_kind == 2 { ACC } else { LINE },
        CARD,
    );
    let (cx, cy, d) = (x + p(23), y + p(23), p(46));
    let ic = match icon_kind {
        0 => [0xff, 0x6b, 0x6b],
        1 => ACC,
        _ => [0x4b, 0x8b, 0xff],
    };
    status::rrect(c, cx, cy, d, d, d / 2, ic);
    // 시안의 선 그림 (24 칸)
    let segs: &[[i32; 4]] = match icon_kind {
        0 => &[
            [12, 3, 12, 12],
            [7, 7, 5, 10],
            [5, 10, 4, 14],
            [4, 14, 6, 18],
            [6, 18, 9, 20],
            [9, 20, 12, 21],
            [12, 21, 15, 20],
            [15, 20, 18, 18],
            [18, 18, 20, 14],
            [20, 14, 19, 10],
            [19, 10, 17, 7],
        ],
        1 => &[
            [3, 12, 4, 16],
            [4, 16, 8, 20],
            [8, 20, 12, 21],
            [12, 21, 17, 20],
            [17, 20, 20, 16],
            [20, 16, 21, 12],
            [21, 12, 20, 8],
            [20, 8, 16, 4],
            [16, 4, 12, 3],
            [12, 3, 8, 4],
            [8, 4, 4, 8],
            [3, 4, 3, 9],
            [3, 9, 8, 9],
        ],
        _ => &[
            [12, 3, 22, 21],
            [22, 21, 2, 21],
            [2, 21, 12, 3],
            [12, 9, 12, 14],
            [12, 17, 12, 17],
        ],
    };
    icon(
        c,
        cx + (d - p(24)) / 2,
        cy + (d - p(24)) / 2,
        p(24),
        segs,
        ON_ACC,
    );
    uifont::draw(
        c,
        Face::Bold,
        cx + d + p(14),
        cy,
        d,
        ask,
        p(17),
        TEXT,
        w.saturating_sub(d + p(60)),
    );
    wrapped(
        Some(c),
        x + p(23),
        cy + d + p(14),
        lh,
        note,
        p(13),
        lw,
        MUTED,
    );
    let by = y + t + body;
    rect(c, x + t, by, w - 2 * t, t, LINE);
    status::rrect(c, x + t, by + t, w - 2 * t, bar, p(13), DARK);
    rect(c, x + t, by + t, w - 2 * t, p(14), DARK);
    let mut bx = x + p(19);
    let mut hit = [(0, 0, 0, 0); 2];
    for (i, (key, label)) in buttons.iter().enumerate() {
        let bw = button(c, k, bx, by + t + p(14), key, label, i == sel);
        hit[i] = (bx, by + t + p(14), bw, p(38));
        bx += bw + p(10);
    }
    let mut hs = [("", ""); 12];
    let nk = keys(hint, &mut hs);
    let mut line: Txt<200> = Txt::new();
    let nk = drop_obvious(&mut hs, nk);
    for (key, desc) in &hs[..nk] {
        if !line.is_empty() {
            line.push("   ");
        }
        line.push(key).push(" ").push(desc);
    }
    let hint = line.as_str();
    let hw = uifont::width(Face::Regular, hint, p(12));
    if hw > 0 {
        // MSX 화면 위라서 글 뒤에 어두운 띠
        let (hx, hy, bw2, bh) = (
            cw.saturating_sub(hw + p(24)) / 2,
            y + h + p(16),
            (hw + p(24)).min(cw),
            p(24),
        );
        crate::damage::note_win(hx, hy, bw2, bh);
        status::rrect(c, hx, hy, bw2, bh, bh / 2, DARK);
    }
    uifont::draw(
        c,
        Face::Regular,
        cw.saturating_sub(hw) / 2,
        y + h + p(18),
        p(20),
        hint,
        p(12),
        MUTED,
        cw,
    );
    hit
}

/// 창 틀의 자리 (화면 점)
pub(crate) struct Frame {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    /// 머리 아래 선 다음 줄
    pub(crate) body_y: u32,
    /// 키 줄 위 선
    pub(crate) cmd_y: u32,
    /// 머리 높이 (위 가장자리부터 아래 선 위까지)
    pub(crate) head: u32,
    /// 제목 글의 오른쪽 끝 (그 뒤에 알약 같은 것을 붙일 때)
    pub(crate) title_end: u32,
    /// 키 칩이 눌리는 자리 `(x, y, w, h)` — `hints` 와 같은 차례, 안 그린 칩(Enter 등)은 0
    pub(crate) chips: [(u32, u32, u32, u32); 12],
}

/// 켜 두면 키 줄에서 "Enter" 도 그린다 (USB 늘리기 창만: 시작·다시 시작을 알려야 해서 시안에 있음)
static KEEP_ENTER: AtomicBool = AtomicBool::new(false);

/// 다음에 그리는 창 틀의 키 안내에 Enter 칩을 남길지 (Enter 가 뻔한 뜻이 아닌 창에서 틀을 그리기 앞뒤로 켜고 끔)
pub(crate) fn keep_enter(on: bool) {
    KEEP_ENTER.store(on, Relaxed);
}

/// 키 칩을 한 줄씩 깔아 본다. `put(색인, x 어긋남, 줄, 키 칸 너비, 칩 전체 너비)` 를 칩마다 부르고 줄 수를 돌려줌.
/// `wrap` 이 거짓이면 한 줄에 안 들어가는 칩부터는 버림.
fn chip_flow(
    k: Scale,
    lw: u32,
    hints: &[(&str, &str)],
    wrap: bool,
    mut put: impl FnMut(usize, u32, u32, u32, u32),
) -> u32 {
    let p = |v: u32| k.p(v);
    let (mut kx, mut row) = (0u32, 0u32);
    let keep_enter = KEEP_ENTER.load(Relaxed);
    for (i, (key, desc)) in hints.iter().enumerate() {
        if crate::ui::obvious_key(key) && !(keep_enter && *key == "Enter") {
            continue;
        }
        let kw = uifont::width(Face::Mono, key, p(11)) + p(16);
        let all = kw
            + if desc.is_empty() {
                0
            } else {
                p(6) + uifont::width(Face::Regular, desc, p(12))
            };
        if kx > 0 && kx + all > lw {
            if !wrap {
                break;
            }
            kx = 0;
            row += 1;
        }
        put(i, kx, row, kw, all);
        kx += all + p(18);
    }
    row + 1
}

/// 창 폭 `w`(점)에서 키 칩이 차지하는 줄 수 (미디어 창처럼 줄을 바꿀 때)
pub(crate) fn foot_rows(k: Scale, w: u32, hints: &[(&str, &str)]) -> u32 {
    chip_flow(
        k,
        w.saturating_sub(k.p(48)),
        hints,
        true,
        |_, _, _, _, _| {},
    )
}

/// 본문 높이 `body` · 키 줄 수 `rows` 일 때 창 높이 (점)
pub(crate) fn frame_h(k: Scale, body: u32, rows: u32) -> u32 {
    k.p(52) + k.line() + body + k.p(14) + rows * k.p(28) + k.line()
}

/// 시안의 창 틀: 카드, 머리(네 색 줄 + 제목 + 부제 + 오른쪽 칩), 아래 키 줄. `wu`×`hu` = 1280×800 기준 크기.
/// MSX 화면 위에 뜨는 팝업 (바탕을 칠하지 않고 창 자리를 [`crate::damage::note_win`] 에 적음)
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame(
    c: &mut Canvas<'_>,
    k: Scale,
    wu: u32,
    hu: u32,
    title: &str,
    sub: &str,
    chip: &str,
    hints: &[(&str, &str)],
) -> Frame {
    let (w, h) = (k.p(wu).min(c.w), k.p(hu).min(c.h));
    frame_px(c, k, (w, h), None, title, sub, chip, hints, false)
}

/// [`frame`] 의 점 단위 판. `at` 이 `Some` 이면 그 자리에 놓고(미디어 창: 자기가 그림 자리를 돌려줌) 팝업 자리 계산·damage 기록은 안 함.
/// `wrap` 이면 키 칩이 한 줄에 안 들어갈 때 다음 줄로 (높이는 [`frame_h`] 로 미리 계산).
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_px(
    c: &mut Canvas<'_>,
    k: Scale,
    (w, h): (u32, u32),
    at: Option<(u32, u32)>,
    title: &str,
    sub: &str,
    chip: &str,
    hints: &[(&str, &str)],
    wrap: bool,
) -> Frame {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let (cw, chh) = (c.w, c.h);
    let (x, y, shadow) = match at {
        Some((x, y)) => (x, y, p(6)),
        None => {
            let (x, y) = card_at(c, k, w, h);
            crate::damage::note_win(x, y, (w + p(4)).min(cw - x), (h + p(12)).min(chh - y));
            (x, y, p(4))
        }
    };
    status::rrect(c, x + shadow, y + p(12), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), t, LINE, CARD);
    // 머리 (디스크 창 모양): 띠 없이 네 색 줄 + 제목, 아래에 줄. 부제는 제목 옆, 칩은 오른쪽 끝
    let hh = p(52);
    let lx = x + p(24);
    let lw = w.saturating_sub(p(48));
    for (i, col) in STRIPES.iter().enumerate() {
        status::rrect(
            c,
            lx + p(6 * i as u32),
            y + (hh - p(28)) / 2,
            p(4),
            p(28),
            p(2),
            *col,
        );
    }
    let pw = if chip.is_empty() {
        0
    } else {
        uifont::width(Face::Regular, chip, p(12)) + p(26)
    };
    let tx = lx + p(34);
    let tmax = lw.saturating_sub(p(34) + pw + p(12));
    let tw = uifont::draw(c, Face::Bold, tx, y, hh, title, p(17), TEXT, tmax);
    if !sub.is_empty() {
        uifont::draw(
            c,
            Face::Regular,
            tx + tw + p(14),
            y,
            hh,
            sub,
            p(12),
            MUTED,
            tmax.saturating_sub(tw + p(14)),
        );
    }
    rect(c, lx, y + hh, lw, t, LINE);
    if pw > 0 {
        let (chx, chy, chip_h) = (lx + lw - pw, y + (hh - p(24)) / 2, p(24));
        boxed(c, chx, chy, pw, chip_h, chip_h / 2, t, LINE, DARK);
        uifont::draw(
            c,
            Face::Regular,
            chx + p(13),
            chy,
            chip_h,
            chip,
            p(12),
            MUTED,
            pw,
        );
    }
    // 아래 키 줄: 카드 위에 줄 하나와 칩 (미디어 창과 같은 모양)
    let rows = if wrap { foot_rows(k, w, hints) } else { 1 };
    let cmd_h = p(14) + rows * p(28);
    let cmd_y = y + h - t - cmd_h;
    rect(c, lx, cmd_y, lw, t, LINE);
    let (kh, bh) = (p(28), p(20));
    let mut chips = [(0, 0, 0, 0); 12];
    chip_flow(k, lw, hints, wrap, |i, off, row, kw, all| {
        let (kx, ky) = (lx + off, cmd_y + p(7) + row * kh);
        status::rrect(c, kx, ky + (kh - bh) / 2, kw, bh, p(6), HEADBG);
        uifont::draw(
            c,
            Face::Mono,
            kx + p(8),
            ky + (kh - bh) / 2,
            bh,
            hints[i].0,
            p(11),
            MUTED,
            kw,
        );
        let dx = kx + kw + p(6);
        uifont::draw(
            c,
            Face::Regular,
            dx,
            ky,
            kh,
            hints[i].1,
            p(12),
            MUTED,
            (lx + lw).saturating_sub(dx),
        );
        if i < chips.len() {
            chips[i] = (kx, ky, all, kh);
        }
    });
    Frame {
        x,
        y,
        w,
        body_y: y + hh + t,
        cmd_y,
        head: hh,
        title_end: tx + tw,
        chips,
    }
}
pub(crate) const ICON_SAVE: [[i32; 4]; 11] = [
    [5, 3, 16, 3],
    [16, 3, 19, 6],
    [19, 6, 19, 21],
    [19, 21, 5, 21],
    [5, 21, 5, 3],
    [8, 3, 8, 8],
    [8, 8, 15, 8],
    [15, 8, 15, 3],
    [8, 21, 8, 14],
    [8, 14, 16, 14],
    [16, 14, 16, 21],
];
pub(crate) const ICON_CHECK: [[i32; 4]; 2] = [[4, 13, 9, 18], [9, 18, 20, 6]];
pub(crate) const ICON_DOWN: [[i32; 4]; 2] = [[6, 9, 12, 15], [12, 15, 18, 9]];

pub(crate) const ICON_USB: [[i32; 4]; 10] = [
    [7, 3, 17, 3],
    [17, 3, 17, 9],
    [17, 9, 7, 9],
    [7, 9, 7, 3],
    [9, 9, 9, 14],
    [15, 9, 15, 14],
    [5, 14, 19, 14],
    [19, 14, 19, 21],
    [19, 21, 5, 21],
    [5, 21, 5, 14],
];
pub(crate) const ICON_WARN: [[i32; 4]; 5] = [
    [12, 3, 22, 21],
    [22, 21, 2, 21],
    [2, 21, 12, 3],
    [12, 9, 12, 14],
    [12, 17, 12, 17],
];

/// USB 목록의 한 줄
pub struct UsbRow<'a> {
    pub name: &'a str,
    pub tag: &'a str,
    /// 부팅 USB (흐리게)
    pub boot: bool,
    /// 쓰는 중 (꼬리표를 호박색)
    pub busy: bool,
}

/// USB 안전 제거 — 시안 `UsbEject` (안내, 줄 44, 아래 결과 알림). `row(i, put)` 가 i 번째 줄을 건넨다. `msg` = (글, 오류인가)
#[allow(clippy::too_many_arguments)]
pub fn draw_usb(
    c: &mut Canvas<'_>,
    title: &str,
    note: &str,
    none: &str,
    n: usize,
    sel: usize,
    row: &UsbRows<'_>,
    msg: Option<(&str, bool)>,
    keybar: &str,
) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let wu = 640;
    let (lw, lh) = (p(wu - 36).max(1), p(20).max(1));
    // 높이(기준 점): 안내와 알림의 줄 수에 따라
    let units = |px: u32| (u64::from(px) * 800 / u64::from(p(800).max(1))) as u32;
    let note_h = units(wrapped(None, 0, 0, lh, note, p(13), lw, MUTED) * lh);
    let msg_h = msg.map_or(0, |(m, _)| {
        units(wrapped(None, 0, 0, lh, m, p(13), lw.saturating_sub(p(52)), MUTED) * lh) + 28
    });
    let rows = n.max(1) as u32;
    let mut hs = [("", ""); 12];
    let nk = keys(keybar, &mut hs);
    let f = frame(
        c,
        k,
        wu,
        2 + 52 + 14 + note_h + 10 + rows * 46 + 12 + msg_h + 14 + 42,
        title,
        "",
        "X86MSX",
        &hs[..nk],
    );
    let x = f.x + p(13);
    let w = f.w.saturating_sub(p(26));
    let mut y = f.body_y + p(14);
    y += wrapped(Some(c), x + p(5), y, lh, note, p(13), lw, MUTED) * lh + p(10);
    if n == 0 {
        uifont::draw(
            c,
            Face::Regular,
            x + p(16),
            y,
            p(44),
            none,
            p(14),
            BADTXT,
            w,
        );
    }
    for i in 0..n {
        let on = i == sel;
        let (ry, h) = (y + i as u32 * p(46), p(44));
        if on {
            status::rrect(c, x, ry, w, h, p(9), SEL);
            status::rrect(c, x, ry + p(7), p(4), h - p(14), p(2), ACC);
        }
        row(i, &mut |r| {
            icon(
                c,
                x + p(16),
                ry + (h - p(20)) / 2,
                p(20),
                &ICON_USB,
                if r.boot { FAINT } else { BLUE },
            );
            let tw = uifont::width(Face::Regular, r.tag, p(12));
            let nx = x + p(48);
            let color = if r.boot {
                FAINT
            } else if on {
                ACC
            } else {
                TEXT
            };
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                nx,
                ry,
                h,
                r.name,
                p(14),
                color,
                (x + w).saturating_sub(nx + tw + p(28)),
            );
            uifont::draw(
                c,
                Face::Regular,
                (x + w).saturating_sub(tw + p(14)),
                ry,
                h,
                r.tag,
                p(12),
                if r.boot {
                    FAINT
                } else if r.busy {
                    ACC
                } else {
                    MUTED
                },
                tw + p(2),
            );
        });
    }
    y += rows * p(46) + p(12);
    if let Some((m, err)) = msg {
        let (line, back, text) = if err {
            (ACC, [0x39, 0x35, 0x4a], WARNTXT)
        } else {
            (OK, [0x24, 0x3d, 0x58], OK)
        };
        let tw = w.saturating_sub(p(62));
        let h = wrapped(None, 0, 0, lh, m, p(13), tw, text) * lh + p(28);
        boxed(c, x, y, w, h, p(10), t, line, back);
        icon(
            c,
            x + p(16),
            y + p(14),
            p(20),
            if err { &ICON_WARN } else { &ICON_CHECK },
            line,
        );
        wrapped(Some(c), x + p(48), y + p(14), lh, m, p(13), tw, text);
    }
}

/// i 번째 USB 줄을 건넨다
pub type UsbRows<'f> = dyn Fn(usize, &mut dyn FnMut(&UsbRow<'_>)) + 'f;

/// USB 늘리기 창이 그릴 것 (9.0.23 `grow_panel` 의 짜임)
pub struct GrowView<'a> {
    /// 0 묻는 중 · 1 하는 중 · 2 끝남 · 3 이미 전체 · 4 실패 · 5 못 하는 USB · 6 다시 시작해야 함 · 7 표 상태 모름
    pub mode: u8,
    /// 원래 파티션·디스크 전체 크기 (바이트, 모르면 0)
    pub part: u64,
    pub disk: u64,
    pub pct: u8,
    /// 지금 단계 0..=7 (끝나면 8)
    pub stage: u8,
    /// 지금 처리하는 파일
    pub detail: &'a str,
    /// 실패 이유
    pub msg: &'a str,
    /// 지금 시각(ms) — 접시 빛과 팔이 움직임
    pub ms: u32,
}

const OK_LED: [u8; 3] = [0x3e, 0xcf, 0x6e];

/// 원 (9.0.23 `g_disc`: 지름 2r+1)
fn disc(c: &mut Canvas<'_>, cx: u32, cy: u32, r: u32, col: [u8; 3]) {
    status::rrect(c, cx.saturating_sub(r), cy.saturating_sub(r), 2 * r + 1, 2 * r + 1, r, col);
}

/// 하드 디스크 그림 — 9.0.23 `g_hdd`(시안 SVG 280×92) 그대로. `w` = 그림 폭, `led` = 불빛·작은 막대 색, `busy` = 접시 빛과 팔이 움직임, `done` = 팔이 0°
#[allow(clippy::too_many_arguments)]
fn grow_hdd(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, led: [u8; 3], pct: u32, ms: u32, busy: bool, done: bool) {
    // 15° 간격 cos ×1000 (sin 은 6 칸 앞)
    const CS: [i32; 24] = [1000, 966, 866, 707, 500, 259, 0, -259, -500, -707, -866, -966, -1000, -966, -866, -707, -500, -259, 0, 259, 500, 707, 866, 966];
    // sin·cos 0°..60° ×1000
    const ASN: [i32; 61] = [0, 17, 35, 52, 70, 87, 105, 122, 139, 156, 174, 191, 208, 225, 242, 259, 276, 292, 309, 326, 342, 358, 375, 391, 407, 423, 438, 454, 469, 485, 500, 515, 530, 545, 559, 574, 588, 602, 616, 629, 643, 656, 669, 682, 695, 707, 719, 731, 743, 755, 766, 777, 788, 799, 809, 819, 829, 839, 848, 857, 866];
    const ACS: [i32; 61] = [1000, 1000, 999, 999, 998, 996, 995, 993, 990, 988, 985, 982, 978, 974, 970, 966, 961, 956, 951, 946, 940, 934, 927, 921, 914, 906, 899, 891, 883, 875, 866, 857, 848, 839, 829, 819, 809, 799, 788, 777, 766, 755, 743, 731, 719, 707, 695, 682, 669, 656, 643, 629, 616, 602, 588, 574, 559, 545, 530, 515, 500];
    let hx = |v: u32| x + v * w / 280;
    let hy = |v: u32| y + v * w / 280;
    let hl = |v: u32| v * w / 280;
    status::rrect(c, x, y, w, hl(92), hl(12), [0x0d, 0x0f, 0x12]);
    status::rrect(c, x + hl(2), y + hl(2), w - hl(4), hl(88), hl(10), [0x26, 0x2c, 0x33]);
    let (cx, cy, r) = (hx(58), hy(46), hl(36));
    disc(c, cx, cy, r, [0x3a, 0x42, 0x4b]);
    disc(c, cx, cy, r - hl(1).max(1), [0x14, 0x17, 0x1b]);
    if busy {
        // 빛 부채꼴 (90° 폭), 1.2 초에 한 바퀴: #14171b 위에 흰색 10%
        let a0 = ((ms / 50) % 24) as usize;
        let (c0x, c0y) = (CS[a0], CS[(a0 + 18) % 24]);
        let (c1x, c1y) = (CS[(a0 + 6) % 24], CS[(a0 + 24 - 6 + 18) % 24]);
        let (ri, rgb) = (r as i32, crate::ui::rgb([0x2b, 0x30, 0x36]));
        for dy in -(ri - 1)..ri {
            for dx in -(ri - 1)..ri {
                if dx * dx + dy * dy >= (ri - 1) * (ri - 1) {
                    continue;
                }
                if dx * c0y - dy * c0x <= 0 && dx * c1y - dy * c1x >= 0 {
                    c.fill_rect((cx as i32 + dx) as u32, (cy as i32 + dy) as u32, 1, 1, rgb);
                }
            }
        }
    }
    disc(c, cx, cy, hl(7), [0x7b, 0x83, 0x8d]);
    // 팔: 축 (128,18) 에서 아래로 52, 28° (바쁠 때 40°↔52° 왕복, 끝나면 0°)
    let ph = if busy { ((ms / 60) % 24) as usize } else { 0 };
    let mut ai = if busy { 40 + if ph < 13 { ph } else { 24 - ph } } else { 28 };
    if done {
        ai = 0;
    }
    let (px, py, sn, csn) = (hx(128) as i32, hy(18) as i32, ASN[ai], ACS[ai]);
    for i in 0..=24i32 {
        let len = hl(52) as i32 * i / 24;
        disc(c, (px - len * sn / 1000) as u32, (py + len * csn / 1000) as u32, hl(4), [0xaa, 0xb2, 0xbb]);
    }
    disc(c, px as u32, py as u32, hl(6), [0x7b, 0x83, 0x8d]);
    status::rrect(c, hx(150), hy(26), hl(108), hl(8), hl(4), [0x14, 0x17, 0x1b]);
    if pct > 0 {
        let fw = (hl(108) * pct / 100).max(hl(8));
        status::rrect(c, hx(150), hy(26), fw, hl(8), hl(4), led);
    }
    disc(c, hx(258), hy(70), hl(6), led);
    uifont::draw(c, Face::Regular, hx(150), hy(62) - hl(10), hl(20), "NEW FAT32 · USB", (hl(12)).max(9), MUTED, hl(128));
}

/// 바이트를 "14.9 GB" 꼴로
fn big_size(out: &mut Txt<24>, b: u64) {
    let _ = if b >= 1 << 30 {
        let t = (b * 10) >> 30;
        core::fmt::Write::write_fmt(out, format_args!("{}.{} GB", t / 10, t % 10))
    } else {
        core::fmt::Write::write_fmt(out, format_args!("{} MB", b >> 20))
    };
}

/// 단계 이름 (9.0.23 `grow_panel` 의 stk/ste/stj)
fn grow_stage(i: usize) -> &'static str {
    const KO: [&str; 8] = ["USB 검사", "폴더 목록 읽기", "새 파티션 만들기", "FAT 표 쓰기", "폴더 만들기", "파일 복사", "전부 다시 읽어 확인", "파티션 표 바꾸기"];
    const EN: [&str; 8] = ["Check USB", "Read folder list", "Make new partition", "Write FAT", "Make folders", "Copy files", "Read back and verify", "Switch partition table"];
    const JA: [&str; 8] = ["USB検査", "フォルダ一覧読込", "新しい領域を作成", "FAT表を書込", "フォルダ作成", "ファイルコピー", "全部読み直して確認", "パーティション表を切替"];
    match lang::get() {
        0 => KO[i],
        2 => JA[i],
        _ => EN[i],
    }
}

/// USB 늘리기 — 하드 그림 · 큰 숫자 · 진행 막대 · 8단계 · 지금 파일 · 파티션 막대 · 맨 아래 경고
pub fn draw_grow(c: &mut Canvas<'_>, v: &GrowView<'_>) {
    let k = Scale::of(c.w, c.h);
    let p = |n: u32| k.p(n);
    let t = k.line();
    let full = v.mode <= 2;
    let title = match v.mode {
        1 => pick("USB 확장 중…", "Expanding USB…", "USB拡張中…"),
        2 => pick("확장이 끝났습니다", "Expansion finished", "拡張が終わりました"),
        _ => tr(S::UsbGrow),
    };
    let keybar = match v.mode {
        0 => pick("Enter 시작  Esc 닫기", "Enter Start  Esc Close", "Enter 開始  Esc 閉じる"),
        1 => "",
        2 | 7 => pick("Enter 다시 시작", "Enter Restart", "Enter 再起動"),
        6 => pick("Enter 다시 시작  Esc 닫기", "Enter Restart  Esc Close", "Enter 再起動  Esc 閉じる"),
        _ => pick("Esc 닫기", "Esc Close", "Esc 閉じる"),
    };
    let mut hs = [("", ""); 12];
    let nk = keys(keybar, &mut hs);
    // 묻는 중에는 단계·막대 자리가 없어 낮다 (설명은 두 줄까지)
    let body = match v.mode {
        0 => 330,
        1 | 2 => 470,
        3 => 180,
        4 | 7 => 110,
        6 => 190,
        _ => 210,
    };
    KEEP_ENTER.store(true, Relaxed);
    let f = frame(c, k, 760, 52 + 1 + body + 14 + 28 + 1, title, "", "X86MSX", &hs[..nk]);
    KEEP_ENTER.store(false, Relaxed);
    let (x, lw) = (f.x + p(32), f.w.saturating_sub(p(64)));
    let mut y = f.body_y + p(16);
    let (mut vp, mut vd) = (Txt::<24>::new(), Txt::<24>::new());
    big_size(&mut vp, v.part);
    big_size(&mut vd, v.disk);
    let say = |c: &mut Canvas<'_>, y: u32, s: &str, color: [u8; 3]| {
        wrapped(Some(c), x, y, p(20), s, p(13), lw, color)
    };
    if !full {
        let mut full_msg = Txt::<160>::new();
        if v.mode == 3 {
            let _ = core::fmt::Write::write_fmt(
                &mut full_msg,
                format_args!(
                    "{}{}{}",
                    pick("이미 USB 전체 크기(", "The whole USB (", "すでにUSB全体("),
                    vd.as_str(),
                    pick(")를 쓰고 있습니다. 더 늘릴 것이 없습니다.", ") is already in use. There is nothing to expand.", ")を使っています。広げるところはありません。"),
                ),
            );
        }
        let (s, col) = match v.mode {
            3 => (full_msg.as_str(), OK),
            4 => (v.msg, BADTXT),
            6 => (
                pick(
                    "지금은 에뮬레이터가 USB 를 직접 다루는 중입니다. 다시 시작하면 이번 한 번만 늘릴 수 있는 상태로 켜지고 이 창이 열립니다.",
                    "The emulator is driving the USB itself right now. After a restart it boots once in a state that can expand, and this window opens.",
                    "今はエミュレータがUSBを直接扱っています。再起動すると一度だけ拡張できる状態で起動し、この画面が開きます。",
                ),
                TEXT,
            ),
            7 => (v.msg, BADTXT),
            _ => (
                pick(
                    "이 USB 는 늘릴 수 없습니다. 펌웨어로 부팅 USB 를 읽고 쓸 수 있어야 하고, 첫 파티션이 FAT32 이며 그 뒤에 128 MiB 이상 빈 공간이 있어야 합니다.",
                    "This USB cannot be expanded. The firmware must be able to read and write the boot USB, the first partition must be FAT32 and at least 128 MiB of free space must follow it.",
                    "このUSBは広げられません。ファームウェアで起動USBを読み書きでき、最初の領域がFAT32で、その後ろに128 MiB以上の空きが必要です。",
                ),
                WARNTXT,
            ),
        };
        let mut yy = y;
        // 이미 전체 · 못 늘리는 USB · 다시 시작: 안내만 띄우지 않고 같은 하드 그림을 함께 (2026-12-22 마스터님 "확장된 usb라도 화면은 나오고 메세지를 줘야지")
        if matches!(v.mode, 3 | 5 | 6) {
            let hw = p(300);
            grow_hdd(c, x, yy, hw, if v.mode == 3 { OK_LED } else { [0x4a, 0x51, 0x5b] }, if v.mode == 3 { 100 } else { 0 }, v.ms, false, v.mode == 3);
            if v.mode == 3 {
                let (px, pw) = (x + hw + p(32), lw.saturating_sub(hw + p(32)));
                uifont::draw(c, Face::Regular, px, yy + p(6), p(22), pick("USB 크기", "USB size", "USBの大きさ"), p(12), MUTED, pw);
                uifont::draw(c, Face::Regular, px, yy + p(30), p(56), vd.as_str(), p(44), OK, pw);
            }
            yy += hw * 92 / 280 + p(16);
        }
        if v.mode == 4 {
            yy += say(c, yy, pick("확장하지 못했습니다. 원래 USB 는 그대로입니다:", "Could not expand. The original USB is untouched:", "拡張できませんでした。元のUSBはそのままです:"), BADTXT) * p(20);
        }
        if v.mode == 7 {
            yy += say(c, yy, pick("파티션 표를 바꾸다 문제가 생겼습니다. USB 에는 더 쓰지 않습니다. 다시 시작해 확인하세요:", "Something failed while switching the partition table. Nothing more is written; restart and check:", "パーティション表の切替中に問題が起きました。これ以上書き込みません。再起動して確認してください:"), BADTXT) * p(20);
        }
        say(c, yy, s, col);
        return;
    }
    // 설명 줄
    let mut sub = Txt::<160>::new();
    let _ = match v.mode {
        0 => core::fmt::Write::write_fmt(&mut sub, format_args!("{}{}{}", pick("지금은 ", "Only ", "今は "), vp.as_str(), pick("만 쓰고 있습니다", " of the USB is in use", "だけ使っています"))),
        1 => core::fmt::Write::write_fmt(&mut sub, format_args!("{}/8 · {}", u32::from(v.stage.min(7)) + 1, grow_stage(usize::from(v.stage.min(7))))),
        _ => core::fmt::Write::write_fmt(
            &mut sub,
            format_args!("{}", pick("모든 파일을 다시 읽어 확인했고, 파티션 표를 바꿨습니다", "Every file was read back and verified, and the partition table was switched", "すべてのファイルを読み直して確認し、パーティション表を切り替えました")),
        ),
    };
    uifont::draw(c, Face::Regular, x, y, p(22), sub.as_str(), p(13), MUTED, lw);
    y += p(34);
    // 하드 그림 + 큰 숫자
    let hw = p(300);
    let hh = hw * 92 / 280;
    let led = match v.mode {
        2 => OK_LED,
        1 => [0xff, 0x7a, 0x1a],
        _ => [0x4a, 0x51, 0x5b],
    };
    let pct = if v.mode == 2 { 100 } else { u32::from(v.pct.min(100)) };
    grow_hdd(c, x, y, hw, led, if v.mode == 0 { 0 } else { pct }, v.ms, v.mode == 1, v.mode == 2);
    let px = x + hw + p(32);
    let mut num = Txt::<24>::new();
    if v.mode == 0 {
        uifont::draw(c, Face::Regular, px, y + p(6), p(22), pick("쓸 수 있는 크기", "Usable size", "使える大きさ"), p(12), MUTED, lw.saturating_sub(hw + p(32)));
        uifont::draw(c, Face::Regular, px, y + p(30), p(56), vd.as_str(), p(44), TEXT, lw.saturating_sub(hw + p(32)));
    } else {
        let _ = core::fmt::Write::write_fmt(&mut num, format_args!("{pct}"));
        let w = uifont::draw(c, Face::Regular, px, y + p(14), p(64), num.as_str(), p(52), if v.mode == 2 { OK } else { TEXT }, p(140));
        uifont::draw(c, Face::Regular, px + w + p(8), y + p(34), p(40), "%", p(22), MUTED, p(40));
    }
    y += hh + p(16);
    let fill = if v.mode == 2 { OK } else { ACC };
    if v.mode == 0 {
        // 설명: 한 줄에 안 들어가면 낱말 단위로 줄 바꿈. 파티션 막대는 하는 중과 같은 자리
        let n = say(c, y, tr(S::GrowExplain), MUTED);
        y += n.max(2) * p(20) + p(16);
    } else {
        status::rrect(c, x, y, lw, p(12), p(6), HEADBG);
        if pct > 0 {
            status::rrect(c, x, y, (lw * pct / 100).max(p(12)), p(12), p(6), fill);
        }
        y += p(28);
        let cur = if v.mode == 2 { 8 } else { usize::from(v.stage.min(7)) };
        let cw = lw / 2;
        let d = p(22);
        for i in 0..8usize {
            let (cx, cy) = (x + (i as u32 % 2) * cw, y + (i as u32 / 2) * p(30));
            let (back, name_col) = if i < cur {
                (OK, MUTED)
            } else if i == cur {
                (ACC, TEXT)
            } else {
                (HEADBG, FAINT)
            };
            status::rrect(c, cx, cy, d, d, d / 2, back);
            if i < cur {
                icon(c, cx + p(4), cy + p(4), p(14), &ICON_CHECK, DARK);
            } else {
                let mut dg = Txt::<4>::new();
                let _ = core::fmt::Write::write_fmt(&mut dg, format_args!("{}", i + 1));
                let tw = uifont::width(Face::Mono, dg.as_str(), p(11));
                uifont::draw(c, Face::Mono, cx + (d.saturating_sub(tw)) / 2, cy, d, dg.as_str(), p(11), if i == cur { ON_ACC } else { MUTED }, d);
            }
            uifont::draw(c, Face::Regular, cx + d + p(10), cy, d, grow_stage(i), p(13), name_col, cw.saturating_sub(d + p(14)));
        }
        y += 4 * p(30) + p(12);
        if v.mode == 1 {
            boxed(c, x, y, lw, p(32), p(8), t, LINE, DARK);
            uifont::draw(c, Face::Mono, x + p(12), y, p(32), v.detail, p(12), TEXT, lw.saturating_sub(p(24)));
        }
        y += p(32) + p(16);
    }
    // 원래 파티션 14% · 틈 2% · 새 파티션 84%
    let (ow, nx, nw) = (lw * 14 / 100, x + lw * 16 / 100, lw - lw * 16 / 100);
    let ph = p(34);
    status::rrect(c, x, y, ow, ph, p(6), SEL);
    status::rrect(c, nx, y, nw, ph, p(6), PANEL);
    let fw = nw * pct / 100;
    if fw > 0 {
        status::rrect(c, nx, y, fw.max(p(12)), ph, p(6), fill);
    }
    let mut t1 = Txt::<48>::new();
    let mut t2 = Txt::<64>::new();
    let _ = core::fmt::Write::write_fmt(&mut t1, format_args!("{}{}", pick("원래 ", "old ", "元 "), vp.as_str()));
    let _ = core::fmt::Write::write_fmt(&mut t2, format_args!("{}{}", pick("새 파티션 · ", "new partition · ", "新しい領域 · "), vd.as_str()));
    let w1 = uifont::width(Face::Regular, t1.as_str(), p(12));
    let w2 = uifont::width(Face::Regular, t2.as_str(), p(12));
    uifont::draw(c, Face::Regular, x + ow.saturating_sub(w1) / 2, y, ph, t1.as_str(), p(12), TEXT, ow);
    uifont::draw(c, Face::Regular, nx + nw.saturating_sub(w2) / 2, y, ph, t2.as_str(), p(12), if fw > nw / 2 { ON_ACC } else { MUTED }, nw);
    y += ph + p(14);
    // 맨 아래 경고
    rect(c, x, y, lw, t, LINE);
    y += p(12);
    let mut wt = Txt::<240>::new();
    let col = match v.mode {
        0 => {
            // 다시 켜서 시작하는 길은 창이 안내 글(msg)을 줌
            let _ = wt.push(if v.msg.is_empty() { pick("시작하면 끝날 때까지 USB를 뽑지 마세요 (보통 1~3분)", "Once started, keep the USB plugged in until it finishes (usually 1-3 minutes)", "始めたら終わるまでUSBを抜かないでください (通常1~3分)") } else { v.msg });
            WARNTXT
        }
        1 => {
            let _ = wt.push(pick("전원을 끄거나 USB를 뽑지 마세요 — 지금 끊어도 원래 USB는 그대로입니다", "Do not power off or unplug the USB — even now the original USB is untouched", "電源を切ったりUSBを抜かないでください — 今中断しても元のUSBはそのままです"));
            WARNTXT
        }
        _ => {
            let _ = core::fmt::Write::write_fmt(
                &mut wt,
                format_args!("{}{}{}{}{}", pick("이제 ", "Now all ", "これで "), vd.as_str(), pick(" 전부 쓸 수 있습니다 · 원래 ", " is usable · the old ", " 全部使えます · 元の "), vp.as_str(), pick(" 자리는 쓰지 않는 영역으로 남습니다", " area is left unused", " の場所は未使用領域として残ります")),
            );
            OK
        }
    };
    wrapped(Some(c), x, y, p(20), wt.as_str(), p(13), lw, col);
}

/// 도움말 본문 글자 크기 (1280×800 기준)
pub(crate) const BODY_PX: u32 = 14;

/// 본문 글을 새 글꼴 폭으로 줄 바꿈. 돌려줌 = 줄 수
fn wrap_body(k: Scale, text: &str, width: u32, out: &mut [WLine]) -> usize {
    let px = k.p(BODY_PX);
    helpview::wrap_with(
        &|t| uifont::width(Face::Regular, t, px),
        k.p(20),
        k.p(16),
        text,
        width,
        out,
    )
}

/// 본문 줄들을 `(x, y)` 부터 `vis` 줄 그린다 (글머리 점, 소제목, 키 칩)
#[allow(clippy::too_many_arguments)]
fn body_lines(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    w: u32,
    text: &str,
    lines: &[WLine],
    vis: usize,
) {
    let p = |v: u32| k.p(v);
    let (t, px, lh) = (k.line(), p(BODY_PX), p(25));
    for (n, l) in lines.iter().take(vis).enumerate() {
        let ly = y + n as u32 * lh;
        let seg = text.get(l.a as usize..l.b as usize).unwrap_or("");
        match l.kind {
            Kind2::Blank => {}
            Kind2::Head => {
                let hw = uifont::draw(c, Face::Bold, x, ly, lh, seg, px, BLUE, w);
                rect(
                    c,
                    x + hw + p(12),
                    ly + lh / 2,
                    w.saturating_sub(hw + p(12)),
                    t,
                    LINE,
                );
            }
            kind => {
                let mut lx = x;
                if kind != Kind2::Text {
                    if kind == Kind2::Bullet {
                        status::rrect(c, x + p(5), ly + (lh - p(5)) / 2, p(5), p(5), p(2), ACC);
                    }
                    lx += p(20);
                }
                let (mut i, mut first) = (0, true);
                while let Some((ta, tb, chip, next)) = helpview::next_token(seg, i) {
                    if !first {
                        lx += uifont::width(Face::Regular, " ", px);
                    }
                    first = false;
                    let word = &seg[ta..tb];
                    if chip {
                        let cw = uifont::width(Face::Mono, word, p(12)) + p(14);
                        boxed(
                            c,
                            lx,
                            ly + (lh - p(21)) / 2,
                            cw,
                            p(21),
                            p(6),
                            t,
                            CHIPLINE,
                            CHIP,
                        );
                        uifont::draw(c, Face::Mono, lx + p(7), ly, lh, word, p(12), TEXT, cw);
                        lx += cw;
                    } else {
                        lx += uifont::draw(
                            c,
                            Face::Regular,
                            lx,
                            ly,
                            lh,
                            word,
                            px,
                            TEXT,
                            (x + w).saturating_sub(lx),
                        );
                    }
                    i = next;
                }
            }
        }
    }
}

/// 세로 스크롤 막대
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    h: u32,
    top: usize,
    vis: usize,
    total: usize,
) {
    if total <= vis {
        return;
    }
    let p = |v: u32| k.p(v);
    status::rrect(c, x, y, p(6), h, p(3), CHIP);
    let th = ((u64::from(h) * vis as u64 / total as u64) as u32)
        .max(p(24))
        .min(h);
    let ty = (u64::from(h - th) * top as u64 / (total - vis) as u64) as u32;
    status::rrect(c, x, y + ty, p(6), th, p(3), THUMB);
}

/// 도움말 — 시안 `Help` (1080×772, 왼쪽 주제 260, 오른쪽 본문). `lines` = 줄 바꿈 자리. 돌려줌 = `(본문 줄 수, 보이는 줄 수)`
#[allow(clippy::too_many_arguments)]
pub fn draw_help(
    c: &mut Canvas<'_>,
    title: &str,
    sub: &str,
    hints: &[(&str, &str)],
    name: &dyn Fn(usize) -> &'static str,
    n: usize,
    sel: usize,
    text: &str,
    lines: &mut [WLine],
    scroll: &mut usize,
) -> (usize, usize) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let f = frame(c, k, 1080, 772, title, sub, "", hints);
    let (top, bottom) = (f.body_y + p(14), f.cmd_y.saturating_sub(p(14)));
    let (lx, lw) = (f.x + p(15), p(260));
    let rh = (bottom.saturating_sub(top) / n.max(1) as u32).min(p(38));
    for i in 0..n {
        let ry = top + i as u32 * rh;
        let h = rh.saturating_sub(p(2));
        let on = i == sel;
        if on {
            status::rrect(c, lx, ry, lw - p(12), h, p(8), SEL);
            status::rrect(c, lx, ry + p(7), p(4), h.saturating_sub(p(14)), p(2), ACC);
        }
        uifont::draw(
            c,
            if on { Face::Semi } else { Face::Regular },
            lx + p(16),
            ry,
            h,
            name(i),
            p(14),
            if on { ACC } else { TEXT },
            lw.saturating_sub(p(36)),
        );
    }
    rect(c, lx + lw, top, t, bottom.saturating_sub(top), LINE);
    let tx = lx + lw + p(24);
    let tw = (f.x + f.w).saturating_sub(tx + p(34));
    uifont::draw(c, Face::Bold, tx, top, p(28), name(sel), p(18), ACC, tw);
    let by = top + p(42);
    let total = wrap_body(k, text, tw, lines);
    let vis = (bottom.saturating_sub(by) / p(25).max(1)).max(1) as usize;
    *scroll = (*scroll).min(total.saturating_sub(vis));
    body_lines(c, k, tx, by, tw, text, &lines[*scroll..total], vis);
    bar(
        c,
        k,
        f.x + f.w - p(14),
        by,
        bottom.saturating_sub(by),
        *scroll,
        vis,
        total,
    );
    (total, vis)
}

/// 윈도우+H 팝업: 보던 창 위 가운데에 그 화면의 설명만 (제목 + 본문, 길면 넘김). 돌려줌 = `(본문 줄 수, 보이는 줄 수, 그린 사각형 x0 y0 x1 y1)`
pub fn draw_help_popup(
    c: &mut Canvas<'_>,
    name: &str,
    text: &str,
    lines: &mut [WLine],
    scroll: &mut usize,
) -> (usize, usize, (u32, u32, u32, u32)) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let w = p(640).min(c.w);
    let tw = w.saturating_sub(p(72));
    let total = wrap_body(k, text, tw, lines);
    let lh = p(25).max(1);
    let (head, foot) = (p(60), p(20));
    let room = p(620).min(c.h.saturating_sub(p(60))).saturating_sub(head + foot);
    let vis = total.min((room / lh) as usize).max(1);
    let h = (head + vis as u32 * lh + foot).min(c.h);
    let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
    status::rrect(c, x + p(6), y + p(10), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), t.max(p(2)), ACC, CARD);
    uifont::draw(c, Face::Bold, x + p(28), y + p(12), p(30), name, p(18), ACC, tw);
    rect(c, x + p(24), y + p(48), w.saturating_sub(p(48)), t, LINE);
    *scroll = (*scroll).min(total.saturating_sub(vis));
    let by = y + head;
    body_lines(c, k, x + p(28), by, tw, text, &lines[*scroll..total], vis);
    bar(c, k, x + w - p(18), by, vis as u32 * lh, *scroll, vis, total);
    let q = (x, y, (x + w + p(6)).min(c.w), (y + h + p(10)).min(c.h));
    (total, vis, q)
}

/// 대하여 창 머리 글
pub struct AboutHead<'a> {
    pub title: &'a str,
    pub product: &'a str,
    pub version: &'a str,
    pub about: &'a str,
}

/// X86MSX 에 대하여 — 시안 `About` (920×772, 소개 띠 + 소제목별 본문). 줄 바꿈은 폭이 달라질 때만. 돌려줌 = 보이는 줄 수
#[allow(clippy::too_many_arguments)]
pub fn draw_about(
    c: &mut Canvas<'_>,
    v: &AboutHead<'_>,
    hints: &[(&str, &str)],
    text: &str,
    lines: &mut [WLine],
    total: &mut usize,
    wrapped_w: &mut u32,
    scroll: &mut usize,
) -> usize {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let f = frame(c, k, 920, 772, v.title, v.product, "", hints);
    let (x, w) = (f.x + p(25), f.w.saturating_sub(p(50)));
    let (y, h) = (f.body_y + p(18), p(100));
    boxed(c, x, y, w, h, p(14), t, LINE, HEADBG);
    for (i, col) in STRIPES.iter().enumerate() {
        status::rrect(
            c,
            x + p(23) + p(13 * i as u32),
            y + (h - p(62)) / 2,
            p(9),
            p(62),
            p(4),
            *col,
        );
    }
    let tx = x + p(23 + 48 + 20);
    let tmax = (x + w).saturating_sub(tx + p(16));
    let mut nx = tx
        + uifont::draw(
            c,
            Face::Bold,
            tx,
            y + p(16),
            p(44),
            "X86",
            p(36),
            TEXT,
            tmax,
        );
    nx += uifont::draw(c, Face::Bold, nx, y + p(16), p(44), "MSX", p(36), ACC, tmax);
    nx += uifont::draw(c, Face::Bold, nx, y + p(16), p(44), " R", p(36), TEXT, tmax);
    uifont::draw(
        c,
        Face::Regular,
        nx + p(12),
        y + p(27),
        p(28),
        v.version,
        p(12),
        MUTED,
        (x + w).saturating_sub(nx + p(24)),
    );
    uifont::draw(
        c,
        Face::Regular,
        tx,
        y + p(62),
        p(24),
        v.about,
        p(14),
        TEXT,
        tmax,
    );
    let (by, bottom) = (y + h + p(16), f.cmd_y.saturating_sub(p(10)));
    let tw = w.saturating_sub(p(4));
    if *wrapped_w != tw {
        *total = wrap_body(k, text, tw, lines);
        *wrapped_w = tw;
    }
    let vis = (bottom.saturating_sub(by) / p(25).max(1)).max(1) as usize;
    *scroll = (*scroll).min(total.saturating_sub(vis));
    body_lines(c, k, x, by, tw, text, &lines[*scroll..*total], vis);
    bar(
        c,
        k,
        f.x + f.w - p(14),
        by,
        bottom.saturating_sub(by),
        *scroll,
        vis,
        *total,
    );
    vis
}

/// i 번째 줄의 (파일 이름, 기종, 날짜) 를 건넨다
pub type StateRows<'f> = dyn Fn(usize, &mut dyn FnMut(&str, &str, &str)) + 'f;

/// 상태 불러오기 — 시안 `StateList` (880×720, 줄 62, 아이콘 칸·이름·기종·날짜). `row(i)` = `(파일 이름, 기종, 날짜)`.
/// 돌려줌 = 목록 `(x, 폭, 첫 줄 y, 줄 높이, 보이는 줄 수)` 와 맞춘 맨 윗줄
#[allow(clippy::too_many_arguments)]
pub fn draw_states(
    c: &mut Canvas<'_>,
    title: &str,
    none: &str,
    keybar: &str,
    chip: &str,
    n: usize,
    sel: usize,
    top: usize,
    row: &StateRows<'_>,
) -> ((u32, u32, u32, u32, usize), usize) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let mut hs = [("", ""); 12];
    let nk = keys(keybar, &mut hs);
    let f = frame(c, k, 880, 720, title, "States\\", chip, &hs[..nk]);
    let (lx, lw) = (f.x + p(17), f.w.saturating_sub(p(34 + 8)));
    let y0 = f.body_y + p(12);
    let rh = p(68).max(1);
    let vis = (f.cmd_y.saturating_sub(y0 + p(6)) / rh).max(1) as usize;
    let top = scroll(sel, top, vis, n);
    if n == 0 {
        uifont::draw(
            c,
            Face::Regular,
            lx + p(16),
            y0,
            p(40),
            none,
            p(14),
            MUTED,
            lw,
        );
    }
    for i in 0..vis.min(n.saturating_sub(top)) {
        let r = top + i;
        let on = r == sel;
        let (ry, h) = (y0 + i as u32 * rh, p(62));
        status::rrect(c, lx, ry, lw, h, p(10), if on { SEL } else { HEADBG });
        if on {
            status::rrect(c, lx, ry + p(10), p(4), h - p(20), p(2), ACC);
        }
        let (bx, by, bs) = (lx + p(16), ry + (h - p(38)) / 2, p(38));
        status::rrect(c, bx, by, bs, bs, p(9), if on { ACC } else { CHIP });
        icon(
            c,
            bx + (bs - p(20)) / 2,
            by + (bs - p(20)) / 2,
            p(20),
            &ICON_SAVE,
            if on { ON_ACC } else { OK },
        );
        let tx = bx + bs + p(14);
        row(r, &mut |name, machine, date| {
            let dw = uifont::width(Face::Mono, date, p(12));
            let dx = (lx + lw).saturating_sub(p(18) + dw);
            let max = dx.saturating_sub(tx + p(14));
            uifont::draw(
                c,
                Face::Semi,
                tx,
                ry + p(12),
                p(20),
                name,
                p(14),
                if on { ACC } else { TEXT },
                max,
            );
            uifont::draw(
                c,
                Face::Regular,
                tx,
                ry + p(33),
                p(17),
                machine,
                p(12),
                MUTED,
                max,
            );
            uifont::draw(
                c,
                Face::Mono,
                dx,
                ry,
                h,
                date,
                p(12),
                if on { TEXT } else { MUTED },
                dw + p(2),
            );
        });
    }
    if n > vis {
        let (bx, by, bh) = (
            f.x + f.w - p(12),
            y0 + p(4),
            (vis as u32 * rh).saturating_sub(p(14)),
        );
        status::rrect(c, bx, by, p(6), bh, p(3), CHIP);
        let th = ((u64::from(bh) * vis as u64 / n as u64) as u32)
            .max(p(24))
            .min(bh);
        let ty = (u64::from(bh) * top as u64 / n as u64) as u32;
        status::rrect(c, bx, by + ty.min(bh - th), p(6), th, p(3), THUMB);
    }
    ((lx, lw, y0, rh, vis), top)
}

/// 언어 창에 보일 것
pub struct LangView<'a> {
    pub title: &'a str,
    pub sub: &'a str,
    /// (코드, 이름) 칸들
    pub cells: &'a [(&'a str, &'a str)],
    /// 고른 칸 (풀다운이 열려 있으면 없음)
    pub sel: Option<usize>,
    /// 지금 언어
    pub cur: usize,
    pub font_title: &'a str,
    pub font_note: &'a str,
    pub font: &'a str,
    /// 글꼴 칸 테두리를 호박색으로
    pub font_on: bool,
    /// 풀다운: (줄 수, 고른 줄, 지금 글꼴, 지금 표시 글)
    pub list: Option<(usize, usize, usize, &'a str)>,
}

/// 그린 자리 `(x, y, 폭, 높이)`: 언어 칸들, 글꼴 칸, 풀다운 목록과 줄 높이
#[derive(Default)]
pub struct LangGeo {
    pub cells: [(u32, u32, u32, u32); 12],
    pub font_box: (u32, u32, u32, u32),
    pub list: (u32, u32, u32, u32),
    pub row_h: u32,
}

/// 언어 · 글꼴 — 시안 `Lang` (900 폭 카드, 3칸 격자, 아래 한국어 글꼴 판과 풀다운). `name(k)` = 풀다운 k 번째 글
pub fn draw_lang<'n>(
    c: &mut Canvas<'_>,
    v: &LangView<'_>,
    hints: &[(&str, &str)],
    name: &dyn Fn(usize) -> &'n str,
) -> LangGeo {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let rows = v.cells.len().div_ceil(3) as u32;
    let grid = 20 + rows * 54 + (rows - 1) * 12 + 20;
    let f = frame(
        c,
        k,
        900,
        2 + 52 + grid + 74 + 20 + 42,
        v.title,
        v.sub,
        "",
        hints,
    );
    let mut geo = LangGeo::default();
    let (gx, gw) = (f.x + p(21), f.w.saturating_sub(p(42)));
    let cw = gw.saturating_sub(p(24)) / 3;
    for (i, (code, label)) in v.cells.iter().enumerate().take(geo.cells.len()) {
        let (x, y) = (
            gx + (i % 3) as u32 * (cw + p(12)),
            f.body_y + p(20) + (i / 3) as u32 * p(66),
        );
        let h = p(54);
        let on = v.sel == Some(i);
        boxed(
            c,
            x,
            y,
            cw,
            h,
            p(12),
            if on { p(2).max(2) } else { t },
            if on { ACC } else { LINE },
            if on { SEL } else { DARK },
        );
        let (chx, chy) = (x + p(16), y + (h - p(24)) / 2);
        status::rrect(c, chx, chy, p(30), p(24), p(7), if on { ACC } else { CHIP });
        let codew = uifont::width(Face::MonoBold, code, p(11));
        uifont::draw(
            c,
            Face::MonoBold,
            chx + p(30).saturating_sub(codew) / 2,
            chy,
            p(24),
            code,
            p(11),
            if on { ON_ACC } else { MUTED },
            p(30),
        );
        let nx = chx + p(30 + 12);
        uifont::draw(
            c,
            if on { Face::Semi } else { Face::Regular },
            nx,
            y,
            h,
            label,
            p(15),
            if on { ACC } else { TEXT },
            (x + cw).saturating_sub(nx + p(36)),
        );
        if v.cur == i {
            icon(
                c,
                x + cw - p(32),
                y + (h - p(16)) / 2,
                p(16),
                &ICON_CHECK,
                OK,
            );
        }
        geo.cells[i] = (x, y, cw, h);
    }
    let (py, ph) = (f.body_y + p(grid), p(74));
    boxed(c, gx, py, gw, ph, p(12), t, LINE, DARK);
    let (bw, bh) = (p(260), p(40));
    let (bx, by) = ((gx + gw).saturating_sub(p(18) + bw), py + (ph - bh) / 2);
    let lmax = bx.saturating_sub(gx + p(34));
    uifont::draw(
        c,
        Face::Semi,
        gx + p(18),
        py + p(16),
        p(20),
        v.font_title,
        p(14),
        TEXT,
        lmax,
    );
    uifont::draw(
        c,
        Face::Regular,
        gx + p(18),
        py + p(39),
        p(18),
        v.font_note,
        p(12),
        MUTED,
        lmax,
    );
    boxed(
        c,
        bx,
        by,
        bw,
        bh,
        p(9),
        t,
        if v.font_on { ACC } else { LINE },
        HEADBG,
    );
    uifont::draw(
        c,
        Face::Regular,
        bx + p(14),
        by,
        bh,
        v.font,
        p(14),
        TEXT,
        bw.saturating_sub(p(48)),
    );
    icon(
        c,
        bx + bw - p(30),
        by + (bh - p(16)) / 2,
        p(16),
        &ICON_DOWN,
        MUTED,
    );
    geo.font_box = (bx, by, bw, bh);
    if let Some((n, sel, cur, tag)) = v.list {
        let rh = p(34).max(1);
        let lh = n as u32 * rh + p(12);
        // 화면 아래로 넘치면 위로 당긴다
        let ly = (by + bh + p(6)).min(c.h.saturating_sub(lh + p(8)));
        status::rrect(c, bx + p(3), ly + p(8), bw, lh, p(12), SHADOW);
        boxed(c, bx, ly, bw, lh, p(12), t, LINE, HEADBG);
        for i in 0..n {
            let ry = ly + p(6) + i as u32 * rh;
            let on = i == sel;
            if on {
                status::rrect(c, bx + p(6), ry, bw - p(12), rh, p(8), ACC);
            }
            let tw = if i == cur {
                uifont::width(Face::Regular, tag, p(11))
            } else {
                0
            };
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                bx + p(18),
                ry,
                rh,
                name(i),
                p(13),
                if on { ON_ACC } else { TEXT },
                bw.saturating_sub(tw + p(44)),
            );
            if tw > 0 {
                uifont::draw(
                    c,
                    Face::Regular,
                    bx + bw - p(18) - tw,
                    ry,
                    rh,
                    tag,
                    p(11),
                    if on { ON_ACC } else { MUTED },
                    tw + p(2),
                );
            }
        }
        geo.list = (bx, ly + p(6), bw, n as u32 * rh);
        geo.row_h = rh;
    }
    geo
}

/// `i` 번째 줄을 만들어 그리는 함수에 건넨다
pub type RowSource<'f> = dyn FnMut(usize, &mut dyn FnMut(&MachRow<'_>)) + 'f;

/// 기종 고르기 창에 보일 것
pub struct MachView<'a> {
    /// 팝업 제목 (비면 "기종 고르기")
    pub title: &'a str,
    pub current: &'a str,
    pub tabs: [&'a str; 4],
    pub tab: usize,
    /// 목록 줄 수, 고른 줄, 맨 윗줄
    pub rows: usize,
    pub sel: usize,
    pub top: usize,
    pub msg: &'a str,
}

/// 그린 자리 (마우스 맞춤): 탭 넷 `(x, 폭)`, 탭 줄 `(y, 높이)`, 목록 `(x, y, 폭, 줄 높이)`, 보이는 줄 수, 맞춘 맨 윗줄
pub struct MachGeo {
    pub tabs: [(u32, u32); 4],
    pub tab_y: (u32, u32),
    pub list: (u32, u32, u32, u32),
    pub vis: usize,
    pub top: usize,
}

/// 기종 고르기 — 시안 `X86MSX 속성 창 디자인` ②: 노란 테두리 팝업, 제목 "기종 고르기", 세대 탭 넷(고른 것은 노란 바탕), 줄 42·고른 줄 파란 바탕·일곱 줄, 아래 키 안내
pub fn draw_machines(
    c: &mut Canvas<'_>,
    v: &MachView<'_>,
    keybar: &str,
    row: &mut RowSource<'_>,
) -> MachGeo {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = p(2).max(1);
    let (cw, chh) = (c.w, c.h);
    let rh = p(38).max(1);
    let (title_h, tab_h, msg_h, cmd_h) = (p(52), p(36), p(22), p(40));
    let w = p(560).min(cw);
    // 세로를 넉넉히: 열한 줄
    let h = (title_h + tab_h + p(14) + 11 * rh + msg_h + cmd_h + p(8)).min(chh);
    let (x, y) = card_at(c, k, w, h);
    crate::damage::note_win(x, y, (w + p(6)).min(cw - x), (h + p(12)).min(chh - y));
    status::rrect(c, x + p(6), y + p(12), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), t, LINE, CARD);

    // 머리: 네 색 줄 · 제목 · 오른쪽에 세대와 개수
    for (i, col) in STRIPES.iter().enumerate() {
        status::rrect(
            c,
            x + p(24) + p(6 * i as u32),
            y + (title_h - p(28)) / 2,
            p(4),
            p(28),
            p(2),
            *col,
        );
    }
    fn tab_name(l: &str) -> &str {
        match l {
            "MSX1" => "MSX",
            "MSXturboR" => "turbo R",
            l => l,
        }
    }
    let mut count: Txt<48> = Txt::new();
    let _ = core::fmt::Write::write_fmt(
        &mut count,
        format_args!(
            "{} · {}{}",
            tab_name(v.tabs[v.tab.min(3)]),
            v.rows,
            pick("개", "", "件")
        ),
    );
    let cwid = uifont::width(Face::Regular, count.as_str(), p(12));
    let cx = (x + w).saturating_sub(p(24) + cwid);
    let tx = x + p(24 + 22 + 12);
    uifont::draw(
        c,
        Face::Bold,
        tx,
        y,
        title_h,
        if v.title.is_empty() {
            pick("기종 고르기", "Select machine", "機種を選ぶ")
        } else {
            v.title
        },
        p(17),
        TEXT,
        cx.saturating_sub(tx + p(12)),
    );
    uifont::draw(
        c,
        Face::Regular,
        cx,
        y,
        title_h,
        count.as_str(),
        p(12),
        MUTED,
        cwid + p(2),
    );

    // 세대 탭: 한 줄 묶음, 같은 폭, 고른 것만 노란 바탕
    let tab_y = y + title_h;
    let mut tabs = [(0, 0); 4];
    let (gx, gw) = (x + p(18), w.saturating_sub(p(36)));
    status::rrect(c, gx, tab_y, gw, tab_h, p(10), DARK);
    let tw = gw.saturating_sub(p(8)) / 4;
    for (i, label) in v.tabs.iter().enumerate() {
        let label = tab_name(label);
        let on = i == v.tab;
        let face = if on { Face::Bold } else { Face::Regular };
        let tbx = gx + p(4) + i as u32 * tw;
        tabs[i] = (tbx, tw);
        if on {
            status::rrect(c, tbx, tab_y + p(4), tw, tab_h - p(8), p(8), ACC);
        }
        let lw = uifont::width(face, label, p(13));
        uifont::draw(
            c,
            face,
            tbx + tw.saturating_sub(lw) / 2,
            tab_y,
            tab_h,
            label,
            p(13),
            if on { ON_ACC } else { MUTED },
            tw,
        );
    }

    // 아래에서부터: 키 줄, 안내(오류) 줄
    let cmd_y = y + h - p(4) - cmd_h;
    let msg_y = cmd_y.saturating_sub(msg_h);

    // 목록: 줄 사이 가는 선, 고른 줄은 메뉴와 같은 노란 바탕에 어두운 글
    let (lx, ly) = (x + t, tab_y + tab_h + p(10));
    let lw = w.saturating_sub(2 * t);
    let vis = (msg_y.saturating_sub(ly) / rh).max(1) as usize;
    let top = scroll(v.sel, v.top, vis, v.rows);
    const SELTAG: [u8; 3] = [0x1a, 0x12, 0x00];
    for n in 0..vis.min(v.rows.saturating_sub(top)) {
        let i = top + n;
        let ry = ly + n as u32 * rh;
        row(i, &mut |r| {
            if r.selected {
                status::rrect(
                    c,
                    lx + p(14),
                    ry + p(2),
                    lw.saturating_sub(p(28)),
                    rh - p(4),
                    p(8),
                    ACC,
                );
            } else {
                rect(
                    c,
                    lx + p(22),
                    ry + rh - t,
                    lw.saturating_sub(p(44)),
                    t,
                    LINE,
                );
            }
            let nx = lx + p(26);
            let face = if r.selected {
                Face::Bold
            } else {
                Face::Regular
            };
            let color = if r.selected {
                ON_ACC
            } else if r.why.is_empty() {
                TEXT
            } else {
                FAINT
            };
            let nw = uifont::draw(c, face, nx, ry, rh, r.name, p(14), color, lw * 6 / 10);
            // 이름 옆: 켤 수 없는 이유는 글, "지금 기종"은 작은 알약
            let wx = nx + nw + p(10);
            let room = (lx + lw).saturating_sub(wx + p(30));
            if !r.why.is_empty() {
                let col = if r.selected {
                    SELTAG
                } else if r.bad {
                    BADTXT
                } else {
                    WARNTXT
                };
                uifont::draw(c, Face::Semi, wx, ry, rh, r.why, p(11), col, room);
            } else if r.current {
                let tag = pick("지금 기종", "current", "現在");
                let tgw = (uifont::width(Face::Semi, tag, p(11)) + p(16)).min(room);
                let (ph, py) = (p(20), ry + (rh - p(20)) / 2);
                status::rrect(
                    c,
                    wx,
                    py,
                    tgw,
                    ph,
                    p(6),
                    if r.selected { ON_ACC } else { CHIP },
                );
                uifont::draw(
                    c,
                    Face::Semi,
                    wx + p(8),
                    py,
                    ph,
                    tag,
                    p(11),
                    if r.selected { ACC } else { MUTED },
                    tgw,
                );
            }
        });
    }
    if v.rows == 0 {
        uifont::draw(
            c,
            Face::Regular,
            lx + p(26),
            ly,
            rh,
            tr(S::EmptyFolder),
            p(14),
            MUTED,
            lw,
        );
    }
    if v.rows > vis {
        let (bx, by, bh) = (
            x + w - p(12),
            ly + p(4),
            (vis as u32 * rh).saturating_sub(p(8)),
        );
        status::rrect(c, bx, by, p(4), bh, p(2), DARK);
        let th = ((u64::from(bh) * vis as u64 / v.rows as u64) as u32)
            .max(p(24))
            .min(bh);
        let ty = (u64::from(bh) * top as u64 / v.rows as u64) as u32;
        status::rrect(c, bx, by + ty.min(bh - th), p(4), th, p(2), THUMB);
    }
    if !v.msg.is_empty() {
        uifont::draw(
            c,
            Face::Regular,
            x + p(24),
            msg_y,
            msg_h,
            v.msg,
            p(12),
            ACC,
            w.saturating_sub(p(48)),
        );
    }

    // 키 안내
    let mut hs = [("", ""); 12];
    let n = keys(keybar, &mut hs);
    let mut kx = x + p(18);
    let (ky, kh, bh) = (cmd_y, cmd_h, p(20));
    for (key, desc) in hs[..n].iter().filter(|h| !crate::ui::obvious_key(h.0)) {
        let kw = uifont::width(Face::Mono, key, p(11)) + p(16);
        if kx + kw > x + w - p(8) {
            break;
        }
        boxed(
            c,
            kx,
            ky + (kh - bh) / 2,
            kw,
            bh,
            p(6),
            k.line(),
            CHIPLINE,
            CHIP,
        );
        uifont::draw(
            c,
            Face::Mono,
            kx + p(8),
            ky + (kh - bh) / 2,
            bh,
            key,
            p(11),
            TEXT,
            kw,
        );
        kx += kw;
        if !desc.is_empty() {
            kx += p(6);
            kx += uifont::draw(
                c,
                Face::Regular,
                kx,
                ky,
                kh,
                desc,
                p(12),
                MUTED,
                (x + w).saturating_sub(kx + p(8)),
            );
        }
        kx += p(15);
    }
    MachGeo {
        tabs,
        tab_y: (tab_y, tab_h),
        list: (lx, ly, lw, rh),
        vis,
        top,
    }
}

/// 화면을 어둡게 (시안 `rgba(14,16,54,.62)`)
pub(crate) fn dim(c: &mut Canvas<'_>) {
    c.shade(158, 0x000E_1036);
}

/// 아래 단추 하나: 키 칩 + 글. `main` = 호박색. 폭
pub(crate) fn button(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    key: &str,
    label: &str,
    main: bool,
) -> u32 {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let kw = uifont::width(Face::Mono, key, p(11)) + p(12);
    let lw = uifont::width(Face::Bold, label, p(14));
    let (w, h) = (p(16) * 2 + kw + p(8) + lw, p(38));
    if main {
        status::rrect(c, x, y, w, h, p(10), ACC);
    } else {
        boxed(c, x, y, w, h, p(10), t, CHIPLINE, CHIP);
    }
    let (kx, ky, kh) = (x + p(16), y + (h - p(18)) / 2, p(18));
    if main {
        status::rrect(c, kx, ky, kw, kh, p(5), [0xda, 0x97, 0x27]);
    } else {
        boxed(c, kx, ky, kw, kh, p(5), t, CHIPLINE, CHIP);
    }
    uifont::draw(
        c,
        Face::Mono,
        kx + p(6),
        ky,
        kh,
        key,
        p(11),
        if main { ON_ACC } else { MUTED },
        kw,
    );
    uifont::draw(
        c,
        if main { Face::Bold } else { Face::Regular },
        kx + kw + p(8),
        y,
        h,
        label,
        p(14),
        if main { ON_ACC } else { TEXT },
        lw + p(4),
    );
    w
}

/// 알림 말풍선의 종류 (시안 `Toast`: 초록 = 됨, 파랑 = 알림, 호박 = 주의, 빨강 = 실패)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToastKind {
    Ok,
    Info,
    Warn,
    Fail,
    /// 음량·무음: 시안 말풍선이 아니라 전의 알림 카드를 다듬은 모양 (마스터님 지시)
    Volume,
    Muted,
}

/// 문구마다의 알림 종류
pub fn toast_kind(s: S) -> ToastKind {
    use S::*;
    match s {
        MbVolPct => ToastKind::Volume,
        MbMuted => ToastKind::Muted,
        MbDbFail | St9LoadFail | ExpandFail | MbHdFail | DirMkfail | MbLoadError | MbNoUsb
        | NoMemory => ToastKind::Fail,
        MbX86midiNoslot | NwNeedCart | NwNetDup | MbHdNoFreeSlot | MbHdNoide | ExpandLocked
        | MidiFull | MidiTestNoch | MidiTestNone | UsbPulled | MbSpMissingRom | MbNoTape
        | MbDiskNoNext | MbVhdExclHd | MbVhdNorom | MbMakotoNoRhythm | St9Partial | UeNoRescan
        | MbNotYet | MbDbOnly | MbDbSound => ToastKind::Warn,
        MbDbSaved | St9Loaded | MbSavedAs | UsbBack | MbHdIn | MidiPlugged | MbSlotInserted => {
            ToastKind::Ok
        }
        _ => ToastKind::Info,
    }
}

/// 알림 말풍선 — 시안 `Toast`: 화면 아래 가운데, 둥근 틀·종류 색 동그라미 아이콘·제목(굵게)과 덧말 한 줄. 돌려줌 = 그린 사각형(그림자 포함). `up` = 화면 아래에서 비워 둘 높이(영상 표시줄 위로 올릴 때, 0 = 보통 자리)
pub fn draw_toast(
    c: &mut Canvas<'_>,
    kind: ToastKind,
    title: &str,
    sub: &str,
    _left: u32,
    up: u32,
) -> (u32, u32, u32, u32) {
    if matches!(kind, ToastKind::Volume | ToastKind::Muted) {
        return draw_volume(c, kind == ToastKind::Muted, title);
    }
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let text_w =
        uifont::width(Face::Semi, title, p(14)).max(uifont::width(Face::Regular, sub, p(12)));
    let w = (p(14 + 34 + 14 + 22) + text_w + 2 * t)
        .max(p(380))
        .min(c.w.saturating_sub(p(16)));
    let h = p(12 + 39 + 12) + 2 * t;
    let (x, y) = ((c.w - w) / 2, c.h.saturating_sub(h + p(36).max(if up > 0 { up + p(16) } else { 0 })));
    status::rrect(c, x + p(3), y + p(8), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), t, LINE, [0x1a, 0x1f, 0x46]);
    let (color, segs): ([u8; 3], &[[i32; 4]]) = match kind {
        ToastKind::Ok => ([0x46, 0xe3, 0x9a], &[[5, 12, 10, 17], [10, 17, 19, 7]]),
        ToastKind::Info | ToastKind::Volume | ToastKind::Muted => (
            [0x4b, 0x8b, 0xff],
            &[[12, 7, 12, 8], [11, 12, 12, 12], [12, 12, 12, 17]],
        ),
        ToastKind::Warn => (
            [0xff, 0xb0, 0x2e],
            &[
                [12, 3, 22, 21],
                [22, 21, 2, 21],
                [2, 21, 12, 3],
                [12, 9, 12, 14],
                [12, 17, 12, 18],
            ],
        ),
        ToastKind::Fail => ([0xff, 0x6b, 0x6b], &[[6, 6, 18, 18], [18, 6, 6, 18]]),
    };
    let d = p(34);
    let (cx, cy) = (x + t + p(14), y + (h - d) / 2);
    status::rrect(c, cx, cy, d, d, d / 2, color);
    icon(
        c,
        cx + (d - p(18)) / 2,
        cy + (d - p(18)) / 2,
        p(18),
        segs,
        [0x1a, 0x12, 0x00],
    );
    let tx = cx + d + p(14);
    let tw = (x + w).saturating_sub(tx + p(12));
    if sub.is_empty() {
        uifont::draw(c, Face::Semi, tx, y, h, title, p(14), TEXT, tw);
    } else {
        let ty = y + (h - p(37)) / 2;
        uifont::draw(c, Face::Semi, tx, ty, p(20), title, p(14), TEXT, tw);
        uifont::draw(
            c,
            Face::Regular,
            tx,
            ty + p(20),
            p(17),
            sub,
            p(12),
            MUTED,
            tw,
        );
    }
    (x, y, w + p(3), h + p(8))
}

/// 음량 알림: TV 처럼 화면 아래에 긴 눈금 막대 (눈금 하나 = 2%, 음량 키 한 번). 숫자는 `text` 안의 것, 음소거면 눈금이 모두 꺼짐
fn draw_volume(c: &mut Canvas<'_>, muted: bool, text: &str) -> (u32, u32, u32, u32) {
    use status::col;
    const TICKS: u32 = 50;
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let level = if muted {
        0
    } else {
        text.bytes()
            .filter(u8::is_ascii_digit)
            .fold(0u32, |n, d| (n * 10 + u32::from(d - b'0')).min(100))
    };
    let (w, h) = (p(640).min(c.w.saturating_sub(p(16))), p(64));
    let (x, y) = ((c.w - w) / 2, c.h.saturating_sub(h + p(36)));
    status::rrect(c, x + p(4), y + p(6), w, h, p(12), col::SHADOW);
    boxed(c, x, y, w, h, p(12), t, col::LINE, col::CARD);
    let color = if muted { col::WARN } else { col::ACC };
    let d = p(36);
    let (cx, cy) = (x + p(16), y + (h - d) / 2);
    status::rrect(c, cx, cy, d, d, d / 2, color);
    let speaker: [[i32; 4]; 8] = [
        [4, 9, 8, 9],
        [8, 9, 13, 5],
        [13, 5, 13, 19],
        [13, 19, 8, 15],
        [8, 15, 4, 15],
        [4, 15, 4, 9],
        if muted {
            [16, 9, 21, 15]
        } else {
            [16, 9, 18, 12]
        },
        if muted {
            [21, 9, 16, 15]
        } else {
            [18, 12, 16, 15]
        },
    ];
    icon(
        c,
        cx + (d - p(22)) / 2,
        cy + (d - p(22)) / 2,
        p(22),
        &speaker,
        col::CARD,
    );
    // 오른쪽 끝: 숫자 (음소거면 글)
    let mut num: Txt<8> = Txt::new();
    let _ = core::fmt::Write::write_fmt(&mut num, format_args!("{level}"));
    let label = if muted { text } else { num.as_str() };
    let nw = if muted {
        uifont::width(Face::Semi, label, p(16))
    } else {
        uifont::width(Face::Semi, "100", p(22))
    };
    let end = (x + w).saturating_sub(p(18));
    let tx = end.saturating_sub(uifont::width(
        Face::Semi,
        label,
        if muted { p(16) } else { p(22) },
    ));
    uifont::draw(
        c,
        Face::Semi,
        tx,
        y,
        h,
        label,
        if muted { p(16) } else { p(22) },
        TEXT,
        end.saturating_sub(tx) + p(2),
    );
    // 눈금
    let bx = cx + d + p(16);
    let bw = end.saturating_sub(nw + p(16) + bx);
    let step = (bw / TICKS).max(2);
    let tw = (step * 3 / 5).max(1);
    let on = (level * TICKS).div_ceil(100);
    let th = p(26);
    for i in 0..TICKS {
        let lit = i < on;
        let hh = if lit { th } else { p(12) };
        status::rrect(
            c,
            bx + i * step,
            y + (h - hh) / 2,
            tw,
            hh,
            tw / 2,
            if lit { color } else { col::LINE },
        );
    }
    (x, y, w + p(4), h + p(6))
}

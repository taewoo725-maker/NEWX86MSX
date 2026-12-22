// made in Kim.T.W. 수정일 : 2026-12-22
//! 속성 창의 새 모양 — 시안 `PropsEmu`(에뮬레이션)·`PropsOut`(출력 장치 묶음)·`Sound`(소리 딥스위치)·`MidiTab`(MIDI)·`SubMenus`(풀다운).
//! 글·줄 차례·키·마우스 동작은 옛 그리기([`PropWin::draw`])와 같고 곁모습만 바꾼다. 1280×800 기준 점([`Scale`]).
//! 시안에만 있는 것(속도 배수·플래시 카드·다시 찾기·USB 오디오·앱에 없는 음원 스위치·Note On 불)은 넣지 않는다.

use super::l3 as l3q;
use super::{
    Buf, HitAct, Hits, MIDI_DEV_MAX, MIDI_PLUG_MAX, Pick, PickAct, PickAt, PropWin, Props, Row, SlotMap, Tab,
};
use crate::browse_ui::{
    ACC, BADTXT, BLUE, CARD, CHIP, CHIPLINE, DARK, FAINT, HEADBG, LINE, MUTED, OK, ON_ACC, SEL,
    SHADOW, Scale, TEXT, WARNTXT, boxed, frame, icon, keys, rect, wrapped,
};
use crate::lang::{self, S, tr};
use crate::midistat::Level;
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::uifont::{self, Face};
use msx_core::mididev::{MDK_FILE, MDK_GM, MDK_GS, MDK_MT32, MDK_NONE, MDK_USB, MDP_ANY};

const I_LEFT: [[i32; 4]; 2] = [[15, 5, 8, 12], [8, 12, 15, 19]];
const I_RIGHT: [[i32; 4]; 2] = [[9, 5, 16, 12], [16, 12, 9, 19]];
const I_DOWN: [[i32; 4]; 2] = [[6, 9, 12, 15], [12, 15, 18, 9]];
const I_SPEAKER: [[i32; 4]; 9] = [
    [4, 9, 4, 15],
    [4, 15, 8, 15],
    [8, 15, 13, 19],
    [13, 19, 13, 5],
    [13, 5, 8, 9],
    [8, 9, 4, 9],
    [16, 9, 18, 12],
    [18, 12, 16, 15],
    [4, 9, 8, 9],
];
/// MIDI 창의 색 (시안 "X86MSX MIDI 창 디자인")
const LCDTX: [u8; 3] = [0x7d, 0xff, 0xa0];
const LCDSUB: [u8; 3] = [0x3f, 0xbf, 0x68];
const GREENBG: [u8; 3] = [0x0b, 0x2a, 0x14];
const RACK: [u8; 3] = [0x2b, 0x33, 0x5f];
const RACKLINE: [u8; 3] = [0x11, 0x15, 0x2e];
const EAR: [u8; 3] = [0x3d, 0x47, 0x78];
const SCREW: [u8; 3] = [0xaa, 0xb0, 0xc8];
const BADGE: [u8; 3] = [0x1b, 0x21, 0x47];
const BTNBLUE: [u8; 3] = [0x4c, 0x8d, 0xff];
const BTNTX: [u8; 3] = [0x0b, 0x13, 0x30];
const FIELDBG: [u8; 3] = [0x16, 0x1b, 0x3d];
const FIELDLINE: [u8; 3] = [0x4a, 0x56, 0x90];
const KNOB: [u8; 3] = [0x7b, 0x83, 0xa8];
const KNOBIN: [u8; 3] = [0x2a, 0x31, 0x60];
const LBL: [u8; 3] = [0x9a, 0xa3, 0xcf];
/// RESET 누름 단추: 받침·받침 테두리·머리(튀어나옴·눌림)·머리 옆면·빛·글자
const RST_BASE: [u8; 3] = [0x1c, 0x1c, 0x20];
const RST_BASE_RIM: [u8; 3] = [0x04, 0x04, 0x06];
const RST_UP: [u8; 3] = [0xe2, 0x24, 0x24];
const RST_DOWN: [u8; 3] = [0x9c, 0x12, 0x12];
const RST_SIDE: [u8; 3] = [0x7a, 0x0c, 0x0c];
const RST_HI: [u8; 3] = [0xff, 0x7a, 0x7a];
const RST_TXT: [u8; 3] = [0xff, 0xff, 0xff];
const RST_DIMTXT: [u8; 3] = [0xd8, 0x9a, 0x9a];
const EMPTYTX: [u8; 3] = [0x7b, 0x86, 0xb8];
const ARROW: [u8; 3] = [0x6f, 0x7a, 0xaa];
/// 꽂힌 카트리지 칸 (시안 `PropsEmu`)
pub(super) const CARTBG: [u8; 3] = [0x2f, 0x5e, 0xc4];

/// 슬롯 배치 그림 (시안 `PropsEmu`) — 속성 창과 머신 편집기가 같이 쓴다. 줄 4개 × 44 점
pub(crate) fn slot_map_new(
    c: &mut Canvas<'_>,
    k: Scale,
    slots: &SlotMap,
    (x, y, w): (u32, u32, u32),
) {
    let g = G { k };
    let p = |v| g.p(v);
    let t = g.t();
    for (ps, cells) in slots.cell.iter().enumerate() {
        let ry = y + ps as u32 * p(44);
        let sub = slots.sub[ps];
        boxed(c, x, ry, w, p(39), p(8), t, LINE, CARD);
        // 왼쪽 칸 이름 "SLOT0"~"SLOT3" — 확장된 슬롯은 이름 밑에 "x4"
        let mut name = Buf::new();
        {
            use core::fmt::Write;
            let _ = write!(name, "SLOT{ps}");
        }
        let col = if sub { BLUE } else { TEXT };
        if sub {
            g.text(
                c,
                Face::Bold,
                x + p(12),
                ry,
                p(27),
                name.as_str(),
                14,
                col,
                p(72),
            );
            g.text(
                c,
                Face::Regular,
                x + p(12),
                ry + p(17),
                p(18),
                "x4",
                10,
                BLUE,
                p(24),
            );
        } else {
            g.text(
                c,
                Face::Bold,
                x + p(12),
                ry,
                p(39),
                name.as_str(),
                14,
                col,
                p(72),
            );
        }
        rect(c, x + p(88), ry + t, t, p(39).saturating_sub(2 * t), LINE);
        let chips: u32 = if sub { 4 } else { 1 };
        let (ax, aw) = (x + p(92), w.saturating_sub(p(95)));
        let cw = aw.saturating_sub((chips - 1) * p(4)) / chips;
        for (ss, cell) in cells.iter().take(chips as usize).enumerate() {
            let (cx, cy, ch) = (ax + ss as u32 * (cw + p(4)), ry + p(3), p(33));
            let (hc, fc) = match cell.kind {
                3 => {
                    rrect(c, cx, cy, cw, ch, p(5), CARTBG);
                    ([0xdf, 0xe3, 0xff], [0xff, 0xff, 0xff])
                }
                2 => {
                    boxed(c, cx, cy, cw, ch, p(5), p(2).max(1), ACC, CARD);
                    (MUTED, WARNTXT)
                }
                1 => {
                    rrect(c, cx, cy, cw, ch, p(5), SEL);
                    (MUTED, TEXT)
                }
                4 => {
                    boxed(c, cx, cy, cw, ch, p(5), t, BADTXT, DARK);
                    (MUTED, BADTXT)
                }
                _ => {
                    rrect(c, cx, cy, cw, ch, p(5), DARK);
                    (FAINT, FAINT)
                }
            };
            // 칸 이름: 카트리지 자리는 "SLOTn", 아니면 "n" 또는 "n-m"
            let mut head = Buf::new();
            {
                use core::fmt::Write;
                let _ = write!(head, "{}{ps}", if cell.cart >= 0 { "SLOT" } else { "" });
                if sub {
                    let _ = write!(head, "-{ss}");
                }
            }
            let hw = g.text(
                c,
                Face::Regular,
                cx + p(8),
                cy,
                ch,
                head.as_str(),
                10,
                hc,
                cw.saturating_sub(p(12)),
            );
            let lx = cx + p(16) + hw;
            g.text(
                c,
                Face::Regular,
                lx,
                cy,
                ch,
                cell.text(),
                12,
                fc,
                (cx + cw).saturating_sub(lx + p(6)),
            );
        }
    }
}

/// 그리기 도구 묶음
#[derive(Clone, Copy)]
struct G {
    k: Scale,
}

impl G {
    fn p(self, v: u32) -> u32 {
        self.k.p(v)
    }

    fn t(self) -> u32 {
        self.k.line()
    }

    /// 칸 `(x, y, h)` 에 세로 가운데 글, 폭 `max`
    #[allow(clippy::too_many_arguments)]
    fn text(
        self,
        c: &mut Canvas<'_>,
        face: Face,
        x: u32,
        y: u32,
        h: u32,
        s: &str,
        px: u32,
        color: [u8; 3],
        max: u32,
    ) -> u32 {
        uifont::draw(c, face, x, y, h, s, self.p(px), color, max)
    }

    fn width(self, face: Face, s: &str, px: u32) -> u32 {
        uifont::width(face, s, self.p(px))
    }

    /// 가운데 맞춘 글
    #[allow(clippy::too_many_arguments)]
    fn center(
        self,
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
        let tw = self.width(face, s, px).min(w);
        self.text(c, face, x + (w - tw) / 2, y, h, s, px, color, w);
    }

    /// 구역 머리: 파란 작은 글 + 가는 선. 높이 20
    fn section(self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, s: &str) -> u32 {
        let tw = self.text(c, Face::Semi, x, y, self.p(20), s, 11, BLUE, w);
        rect(
            c,
            x + tw + self.p(12),
            y + self.p(10),
            w.saturating_sub(tw + self.p(12)),
            self.t(),
            LINE,
        );
        self.p(20)
    }

    /// 켬·끔 스위치 `(x, y)` 왼쪽 위, 44×24
    fn toggle(self, c: &mut Canvas<'_>, x: u32, y: u32, on: bool) {
        let p = |v| self.p(v);
        rrect(c, x, y, p(44), p(24), p(12), if on { ACC } else { CHIP });
        rrect(
            c,
            if on { x + p(23) } else { x + p(3) },
            y + p(3),
            p(18),
            p(18),
            p(9),
            if on { ON_ACC } else { TEXT },
        );
    }

    /// 막대 (`pm` = 0~1000) — 줄 높이 가운데
    fn slider(self, c: &mut Canvas<'_>, x: u32, cy: u32, w: u32, pm: u32) {
        let p = |v| self.p(v);
        let on = (u64::from(w) * u64::from(pm.min(1000)) / 1000) as u32;
        rrect(c, x, cy.saturating_sub(p(2)), w, p(5), p(2), CHIP);
        rrect(c, x, cy.saturating_sub(p(2)), on, p(5), p(2), ACC);
        rrect(
            c,
            (x + on).saturating_sub(p(8)),
            cy.saturating_sub(p(8)),
            p(16),
            p(16),
            p(8),
            TEXT,
        );
    }

    /// 고른 줄 바탕 + 왼쪽 호박색 띠
    fn selected(self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32) {
        let p = |v| self.p(v);
        rrect(c, x, y, w, h, p(8), SEL);
        rrect(c, x, y + p(7), p(4), h.saturating_sub(p(14)), p(2), ACC);
    }

    /// 위쪽 탭 둘·셋 (고른 것은 호박색). `focus` = 이 줄이 고른 줄. 돌려줌 = 칸들의 `(x, 폭)`
    #[allow(clippy::too_many_arguments)]
    fn segments(
        self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        max: u32,
        labs: &[&str],
        on: usize,
        focus: bool,
    ) -> [(u32, u32); 3] {
        let p = |v| self.p(v);
        let mut spans = [(0, 0); 3];
        let mut ws = [0u32; 3];
        for (i, l) in labs.iter().take(3).enumerate() {
            ws[i] = (self.width(Face::Bold, l, 13) + p(36)).min(max / labs.len().max(1) as u32);
        }
        let total: u32 = ws.iter().sum::<u32>() + p(6);
        boxed(
            c,
            x,
            y,
            total,
            p(34),
            p(9),
            if focus { p(2).max(1) } else { self.t() },
            if focus { ACC } else { LINE },
            DARK,
        );
        let mut sx = x + p(3);
        for (i, l) in labs.iter().take(3).enumerate() {
            spans[i] = (sx, ws[i]);
            if i == on {
                rrect(c, sx, y + p(3), ws[i], p(28), p(6), ACC);
            }
            self.center(
                c,
                if i == on { Face::Bold } else { Face::Regular },
                sx,
                y + p(3),
                ws[i],
                p(28),
                l,
                13,
                if i == on { ON_ACC } else { TEXT },
            );
            sx += ws[i];
        }
        spans
    }
}

/// 품질 카드 덩어리 높이: 구역 머리 + 카드 + 안내 글
fn quality_h(g: G) -> u32 {
    g.p(20) + g.p(8) + g.p(92) + g.p(8) + g.p(22)
}

/// 소리 품질 고르기: 저품질·고품질 카드 두 장 (고른 카드는 호박색 테두리). 카드를 누르면 `HitAct::Quality`
fn quality_cards(g: G, c: &mut Canvas<'_>, hits: &mut Hits, (x, y, w): (u32, u32, u32), i: usize, sel: bool, p: &Props) {
    let pp = |v| g.p(v);
    let mut y = y + g.section(c, x + pp(6), y, w.saturating_sub(pp(12)), l3q("소리 품질", "Sound quality", "音質")) + pp(8);
    let (gap, ch) = (pp(12), pp(92));
    let cw = w.saturating_sub(gap) / 2;
    let cur = super::quality_of(p);
    let cards = [
        (1u8, l3q("저품질", "Low", "低品質"), l3q("가볍고 빠름 · 코어 적은 PC용", "Light and fast", "軽量・高速"), l3q("FM emu2413 · 효과 끔", "emu2413 · effects off", "emu2413 · エフェクト無")),
        (2u8, l3q("고품질", "High", "高品質"), l3q("깊고 풍부한 소리", "Deep and rich sound", "深く豊かな音"), l3q("Nuked OPLL · 공간 음향 · MT-32 실기", "Nuked OPLL · space FX · MT-32", "Nuked OPLL · 空間音響 · MT-32")),
    ];
    for (k, (q, title, l1, l2)) in cards.into_iter().enumerate() {
        let cx = x + k as u32 * (cw + gap);
        let on = cur == q;
        hits.add(cx, y, cw, ch, HitAct::Quality { i: i as u8, k: u8::from(q == 2) });
        let (bw, line, fill) = if on { (if sel { pp(3) } else { pp(2) }, ACC, SEL) } else { (g.t(), if sel { CHIPLINE } else { LINE }, CARD) };
        boxed(c, cx, y, cw, ch, pp(12), bw, line, fill);
        // 오른쪽 위 라디오 점
        let d = pp(18);
        let (dx, dy) = (cx + cw - d - pp(16), y + pp(14));
        boxed(c, dx, dy, d, d, d / 2, pp(2), if on { ACC } else { CHIPLINE }, DARK);
        if on {
            rrect(c, dx + pp(5), dy + pp(5), d - pp(10), d - pp(10), (d - pp(10)) / 2, ACC);
        }
        let (tx, mw) = (cx + pp(18), cw.saturating_sub(pp(36)));
        g.text(c, Face::Semi, tx, y + pp(12), pp(24), title, 16, if on { ACC } else { TEXT }, mw.saturating_sub(d + pp(8)));
        g.text(c, Face::Regular, tx, y + pp(42), pp(20), l1, 12, if on { TEXT } else { MUTED }, mw);
        g.text(c, Face::Regular, tx, y + pp(64), pp(20), l2, 12, if on { TEXT } else { MUTED }, mw);
    }
    y += ch + pp(8);
    let (note, nc) = if cur == 0 {
        (l3q("따로 바꾼 값이 있어 '사용자 설정'입니다 — 카드를 누르면 한 번에 맞춰집니다", "Custom: some values were changed separately — pick a card to set them all", "個別に変更あり（ユーザー設定）— カードで一括設定"), ACC)
    } else {
        (l3q("아래 항목을 따로 바꾸면 '사용자 설정'이 됩니다", "Changing items below makes it Custom", "下の項目を変えると「ユーザー設定」になります"), MUTED)
    };
    g.text(c, Face::Regular, x + pp(8), y, pp(20), note, 12, nc, w);
}

/// 줄의 모양
#[derive(Clone, Copy)]
enum Look<'a> {
    Toggle(bool),
    /// 0~1000, 값 글
    Slider(u32, &'a str),
    /// ‹ 값 ›
    Choice(&'a str),
    /// 값 글 + ›
    Open(&'a str),
}

/// 한 줄을 그리고 누를 자리를 넣는다. `vx` = 값 칸 시작 (값 줄은 그 왼쪽 절반 = ←)
#[allow(clippy::too_many_arguments)]
fn line(
    g: G,
    c: &mut Canvas<'_>,
    hits: &mut Hits,
    (x, y, w, h): (u32, u32, u32, u32),
    vx: u32,
    i: usize,
    name: &str,
    look: Look<'_>,
    sel: bool,
) {
    let p = |v| g.p(v);
    let i = i as u8;
    if sel {
        g.selected(c, x, y, w, h);
    }
    let face = if sel { Face::Semi } else { Face::Regular };
    let label_max = vx.saturating_sub(x + p(24));
    let color = if sel { ACC } else { TEXT };
    match look {
        Look::Toggle(on) => {
            let tx = (x + w).saturating_sub(p(56));
            g.text(
                c,
                face,
                x + p(14),
                y,
                h,
                name,
                14,
                color,
                tx.saturating_sub(x + p(22)),
            );
            g.toggle(c, tx, y + h.saturating_sub(p(24)) / 2, on);
            hits.add(x, y, w, h, HitAct::Enter(i));
        }
        Look::Slider(pm, val) => {
            g.text(c, face, x + p(14), y, h, name, 14, color, label_max);
            let vw = p(60);
            let bw = (x + w).saturating_sub(vx + vw + p(22));
            g.slider(c, vx, y + h / 2, bw, pm);
            let tw = g.width(Face::Mono, val, 13);
            g.text(
                c,
                Face::Mono,
                (x + w).saturating_sub(tw + p(10)),
                y,
                h,
                val,
                13,
                TEXT,
                vw,
            );
            hits.add(x, y, w, h, HitAct::Value { i, vx, end: x + w });
            if bw > p(20) {
                hits.add(
                    vx.saturating_sub(p(8)),
                    y,
                    bw + p(16),
                    h,
                    HitAct::Slider { i, x: vx, w: bw },
                );
            }
        }
        Look::Choice(val) => {
            g.text(c, face, x + p(14), y, h, name, 14, color, label_max);
            let bw = (x + w).saturating_sub(vx + p(8));
            let bh = h.saturating_sub(p(8)).min(p(28));
            let by = y + (h - bh) / 2;
            boxed(
                c,
                vx,
                by,
                bw,
                bh,
                p(8),
                g.t(),
                if sel { CHIPLINE } else { LINE },
                DARK,
            );
            let ic = p(14);
            icon(
                c,
                vx + p(6),
                by + bh.saturating_sub(ic) / 2,
                ic,
                &I_LEFT,
                MUTED,
            );
            icon(
                c,
                (vx + bw).saturating_sub(p(6) + ic),
                by + bh.saturating_sub(ic) / 2,
                ic,
                &I_RIGHT,
                MUTED,
            );
            g.center(
                c,
                Face::Regular,
                vx + p(24),
                by,
                bw.saturating_sub(p(48)),
                bh,
                val,
                13,
                TEXT,
            );
            hits.add(x, y, w, h, HitAct::Value { i, vx, end: x + w });
        }
        Look::Open(val) => {
            g.text(c, face, x + p(14), y, h, name, 14, color, label_max);
            let ic = p(14);
            icon(
                c,
                (x + w).saturating_sub(p(14) + ic),
                y + h.saturating_sub(ic) / 2,
                ic,
                &I_RIGHT,
                MUTED,
            );
            let max = (x + w).saturating_sub(vx + p(40));
            let tw = g.width(Face::Regular, val, 13).min(max);
            g.text(
                c,
                Face::Regular,
                (x + w).saturating_sub(tw + p(36)),
                y,
                h,
                val,
                13,
                MUTED,
                max,
            );
            hits.add(x, y, w, h, HitAct::Enter(i));
        }
    }
}

/// 고르기 칩 줄 (고른 칸은 호박색, 최대 5칸). 돌려줌 = 칸들의 `(x, 폭)`
fn chip_row(
    g: G,
    c: &mut Canvas<'_>,
    x: u32,
    y: u32,
    labs: &[&str],
    on: usize,
    focus: bool,
) -> [(u32, u32); 5] {
    let p = |v| g.p(v);
    let mut spans = [(0, 0); 5];
    let mut ws = [0u32; 5];
    for (i, l) in labs.iter().take(5).enumerate() {
        ws[i] = g.width(Face::Regular, l, 13) + p(26);
    }
    let total: u32 = ws.iter().sum::<u32>() + p(6);
    boxed(
        c,
        x,
        y,
        total,
        p(34),
        p(9),
        if focus { p(2).max(1) } else { g.t() },
        if focus { ACC } else { LINE },
        DARK,
    );
    let mut sx = x + p(3);
    for (i, l) in labs.iter().take(5).enumerate() {
        spans[i] = (sx, ws[i]);
        if i == on {
            rrect(c, sx, y + p(3), ws[i], p(28), p(7), ACC);
        }
        g.center(
            c,
            if i == on { Face::Bold } else { Face::Regular },
            sx,
            y,
            ws[i],
            p(34),
            l,
            13,
            if i == on { ON_ACC } else { TEXT },
        );
        sx += ws[i];
    }
    spans
}
/// 켜고 끄는 줄의 지금 값
fn toggle_of(r: Row, p: &Props) -> Option<bool> {
    Some(match r {
        Row::SpeedMax => p.speed_max,
        Row::VdpTiming => p.vdp_timing,
        Row::SprShow => !p.spr_hide,
        Row::SprNoLimit => p.spr_nolimit,
        Row::Stereo => p.stereo,
        Row::AutoCtrl => p.auto_ctrl,
        Row::BootCtrl => p.boot_ctrl,
        Row::DiskAccel => p.disk_accel,
        Row::VFast => p.v9968_fast,
        Row::VSharp => p.vid_sharp,
        Row::FwSwitch => p.fw_switch,
        Row::Resume1 => p.resume1,
        Row::Resume2 => p.resume2,
        Row::FxOn => p.fx.on,
        Row::FxMtReal => p.fx.real,
        _ => return None,
    })
}

/// 보통 줄 모양 (옛 `kind_of`·`row_hits` 와 같은 나눔)
fn look_of<'v>(r: Row, p: &Props, val: &'v str) -> Look<'v> {
    if let Some(on) = toggle_of(r, p) {
        return Look::Toggle(on);
    }
    match r {
        Row::Speed => Look::Slider(
            if p.speed_max {
                1000
            } else {
                (p.speed.saturating_sub(10) * 1000 / 990) as u32
            },
            val,
        ),
        Row::R800 => Look::Slider(
            if p.speed_max {
                1000
            } else {
                (p.r800_pct.saturating_sub(10) * 1000 / 490) as u32
            },
            val,
        ),
        Row::Volume => Look::Slider(u32::from(p.volume.min(100)) * 10, val),
        Row::Tab
        | Row::SlotExpand
        | Row::SlotExpand2
        | Row::Icons
        | Row::VideoOut
        | Row::AudioOut
        | Row::FxRev
        | Row::FxLen
        | Row::FxCho
        | Row::FxMtRev => Look::Choice(val),
        Row::VGamma => Look::Slider(u32::from(p.vid.gamma.saturating_sub(50)) * 1000 / 150, val),
        Row::VBright => Look::Slider(((i32::from(p.vid.bright) + 50) * 10) as u32, val),
        Row::VContrast => Look::Slider(u32::from(p.vid.contrast.saturating_sub(50)) * 10, val),
        Row::VSatur => Look::Slider(u32::from(p.vid.satur) * 5, val),
        Row::VScan => Look::Slider(u32::from(p.vid.scanlines) * 10, val),
        Row::VBlur => Look::Slider(u32::from(p.vid.blur) * 10, val),
        Row::VGlow => Look::Slider(u32::from(p.vid.glow) * 10, val),
        Row::VNoise => Look::Slider(u32::from(p.vid.noise) * 10, val),
        Row::VAspect | Row::VVdp | Row::VMonitor | Row::VMonEmu => Look::Choice(val),
        Row::VReset
        | Row::Mixer
        | Row::MidiMixer
        | Row::InputDev
        | Row::NetWifi
        | Row::NetWired
        | Row::FxDefault
        | Row::FxTest
        | Row::Close => Look::Open(""),
        _ => Look::Open(val),
    }
}

/// 소리 탭의 한 줄: 상태 점 · 이름 · 스위치(ON/AUTO/OFF, 따름이 없는 칸은 ON/OFF). 흐린 칸은 누를 수 없음
#[allow(clippy::too_many_arguments)]
fn snd_row(
    g: G,
    c: &mut Canvas<'_>,
    hits: &mut Hits,
    (x, y, w, h): (u32, u32, u32, u32),
    i: usize,
    cell: usize,
    props: &Props,
    sel: bool,
) {
    let p = |v| g.p(v);
    let v = props.snd[cell];
    let i = i as u8;
    if sel {
        g.selected(c, x, y, w, h);
    }
    rrect(
        c,
        x + p(10),
        y + h / 2 - p(4),
        p(8),
        p(8),
        p(4),
        if v.present && v.on { OK } else { LINE },
    );
    let follow = crate::sndsw::can_follow(cell);
    let (aw, bw) = (p(50), p(58));
    // 스위치는 세 단 자리에 맞춰 오른쪽 정렬 (ON·OFF 가 위아래로 같은 자리)
    let sx = (x + w).saturating_sub(2 * aw + bw + p(14));
    let name_color = if !v.present {
        FAINT
    } else if sel {
        ACC
    } else {
        TEXT
    };
    let nx = x + p(26);
    let nw = g.text(
        c,
        if sel { Face::Semi } else { Face::Regular },
        nx,
        y,
        h,
        super::cell_name(cell),
        13,
        name_color,
        sx.saturating_sub(nx + p(6)),
    );
    // 스위치로 못 나타내는 상태(섞임·없음·모노)는 글로
    if !v.present || cell == crate::sndsw::PACK && v.st == 0 {
        let s = super::cell_state(cell, v);
        let tw = g.width(Face::Regular, s, 11);
        if nx + nw + p(10) + tw < sx {
            g.text(
                c,
                Face::Regular,
                sx.saturating_sub(tw + p(8)),
                y,
                h,
                s,
                11,
                if v.present { WARNTXT } else { FAINT },
                tw + p(2),
            );
        }
    }
    hits.add(
        x,
        y,
        w,
        h,
        if v.present {
            HitAct::Enter(i)
        } else {
            HitAct::Hover(i)
        },
    );
    let (by, bh) = (y + p(3), h.saturating_sub(p(6)));
    let segs: &[(&str, u8, u32, u32)] = if follow {
        &[
            ("ON", 2, 0, aw),
            ("AUTO", 0, aw, bw),
            ("OFF", 1, aw + bw, aw),
        ]
    } else {
        // 따름 자리를 비워 ON·OFF 를 위아래 같은 자리에
        &[("ON", 2, 0, aw), ("OFF", 1, aw + bw, aw)]
    };
    boxed(
        c,
        sx,
        by,
        2 * aw + bw + p(6),
        bh,
        p(8),
        g.t(),
        if sel { CHIPLINE } else { LINE },
        DARK,
    );
    for &(lab, val, off, wd) in segs {
        let bx = sx + p(3) + off;
        // 섞인 사운드팩은 고른 단 없음
        let chosen = v.present && v.st == val && !(cell == crate::sndsw::PACK && val == 0);
        if chosen {
            rrect(
                c,
                bx,
                by + p(3),
                wd,
                bh.saturating_sub(p(6)),
                p(5),
                if val == 1 { CHIP } else { ACC },
            );
        }
        let color = if !v.present {
            FAINT
        } else if chosen && val != 1 {
            ON_ACC
        } else if chosen {
            TEXT
        } else {
            MUTED
        };
        g.center(
            c,
            if chosen { Face::Bold } else { Face::Regular },
            bx,
            by,
            wd,
            bh,
            lab,
            12,
            color,
        );
        if v.present {
            hits.add(
                bx,
                by,
                wd,
                bh,
                HitAct::Seg {
                    i,
                    cell: cell as u8,
                    v: val,
                },
            );
        }
    }
}

/// 그리기에 필요한 것
pub(super) struct Ctx<'a> {
    pub rs: &'a [Row],
    pub p: &'a Props,
    pub vals: &'a [&'a str],
    pub machine: &'a str,
    pub status: &'a str,
    pub title: &'a str,
    pub sub: &'a str,
}

impl Ctx<'_> {
    fn pos(&self, r: Row) -> Option<usize> {
        self.rs.iter().position(|&q| q == r)
    }

    fn val(&self, r: Row) -> &str {
        self.pos(r).map_or("", |i| self.vals[i])
    }
}

impl PropWin {
    /// 새 모양 한 장 (바탕까지 화면 가득). 누를 자리·풀다운 자리·스크롤 값도 채운다
    pub(super) fn draw_new(&mut self, c: &mut Canvas<'_>, x: &Ctx<'_>) {
        let g = G {
            k: Scale::of(c.w, c.h),
        };
        let mut hits = Hits::new();
        let midi = self.tab == Tab::Midi;
        let group = matches!(self.tab, Tab::Video | Tab::Effects);
        let (wu, hu) = match self.tab {
            Tab::Midi => (1000, 740), // 시안 창 1000 폭, 도식 + 랙 둘이 한눈에 (넷이면 랙 영역이 스크롤)
            Tab::Emu => (900, 600), // 왼쪽 열(기종·슬롯 확장·슬롯 구성·상태 아이콘)이 더 길다 — R800 줄이 늘어도 오른쪽 열이 안 넘음
            Tab::Output => (686, 392),
            Tab::Video => (653, 620), // 화면 비율 · VDP 종류 · 동영상 · 타이밍 · 저장 범위
            Tab::Effects => (880, 450),
            Tab::Sound => (653, 521), // 가로 3분의 2 (사용자 2026-12-07), MIDI 두 줄을 MIDI 창으로 옮겨 한 줄(27) 줄임
            // 머리·키 줄 108 + 탭 줄(묶음) + 줄 40 씩 (돌아가기 줄은 그리지 않음)
            _ => {
                let shown =
                    x.rs.iter()
                        .filter(|&&r| !super::hidden(self.tab, r))
                        .count() as u32;
                (980, 108 + 24 + if group { 44 } else { 0 } + 40 * shown)
            }
        };
        // 키 줄: 롬 고르기 중이면 그 안내, 아니면 지금 안내 두 줄 (둘째는 알림 글)
        let picking = self.pick.is_some();
        let mut hs = [("", ""); 12];
        let sound = self.tab == Tab::Sound;
        let l3 = super::l3;
        let n = if midi && !picking {
            // 시안 아래 줄: Ins 음원 꽂기 · Tab 음원/공간 음향 · Esc 닫기
            let mut n = 0;
            if x.p.midi_sub == 0 {
                // 소리·좌우 칸에서만: ←/→ 가 값을 바꿈 (이동·Enter 안내는 다 아는 키라 없음)
                if matches!(x.rs.get(self.sel), Some(Row::MidiVol(_) | Row::MidiPan(_))) {
                    hs[n] = ("< >", l3("소리·좌우 조정", "Adjust", "調整"));
                    n += 1;
                }
                hs[n] = ("Ins", l3("음원 꽂기", "Plug device", "機器を接続"));
                n += 1;
            }
            hs[n] = (
                "Tab",
                l3(
                    "음원/공간 음향",
                    "Devices/Space effects",
                    "機器/空間エフェクト",
                ),
            );
            hs[n + 1] = ("Esc", l3("닫기", "Close", "閉じる"));
            n + 2
        } else if self.tab == Tab::Output && !picking {
            // 출력 장치 탭: 화살표는 화면 배치대로 이동만, 고르기는 Enter·[ ] (마스터님 2026-12-19)
            hs[0] = ("Up/Down", l3("이동", "Move", "移動"));
            hs[1] = ("Left/Right", l3("화면·소리 열", "Video/sound column", "映像・音声の列"));
            hs[2] = ("Enter", l3("고르기", "Select", "選択"));
            hs[3] = ("[ ]", l3("앞·뒤 장치", "Prev/next device", "前・次の機器"));
            hs[4] = ("Esc", l3("닫기", "Close", "閉じる"));
            5
        } else {
            let n = keys(
                if picking {
                    tr(S::PrRomHelp)
                } else if sound {
                    super::snd_help()
                } else if group {
                    super::grp_help()
                } else {
                    tr(S::PrHelp1)
                },
                &mut hs,
            );
            crate::browse_ui::drop_obvious(&mut hs, n)
        };
        let _ = x.sub; // 사운드 창처럼 머리는 제목 하나만 (사용자 2026-12-07)
        let title = if midi {
            l3("MIDI 설정", "MIDI settings", "MIDI設定")
        } else {
            x.title
        };
        let f = frame(c, g.k, wu, hu, title, "", "", &hs[..n]);
        let p = |v| g.p(v);
        let (bx, bw) = if midi {
            (f.x + p(24), f.w.saturating_sub(p(48)))
        } else {
            (f.x + p(19), f.w.saturating_sub(p(38)))
        };
        let mut top = f.body_y + if midi { p(16) } else { p(10) };
        // (예전의 "바뀐 설정은 … 자동 저장됩니다" 안내 글은 깨끗한 화면을 위해 모든 창에서 뺌 — 사용자 2026-12-07)
        let bottom = f.cmd_y.saturating_sub(p(8));
        let on_row = |r: Row| x.rs.get(self.sel) == Some(&r);
        if group {
            let labs = [Tab::Video.name(), Tab::Effects.name()];
            let tabs = [Tab::Video, Tab::Effects];
            let on = tabs.iter().position(|&t| t == self.tab).unwrap_or(0);
            let spans = g.segments(c, bx, top, bw, &labs, on, self.sel == 0);
            for (t, (sx, sw)) in tabs.into_iter().zip(spans) {
                hits.add(sx, top, sw, p(34), HitAct::Group(t));
            }
            top += p(44);
        }
        if midi {
            let mut t1 = Buf::new();
            let nd = x.p.midi_devs.iter().take_while(|&&k| k != MDK_NONE).count();
            let _ = lang::fill(
                &mut t1,
                tr(if x.p.midi_bad > 0 {
                    S::MtTabDevBad
                } else {
                    S::MtTabDev
                }),
                format_args!("{nd}"),
            );
            let labs = [
                t1.as_str(),
                l3(
                    "공간 음향 · 모든 MIDI에 적용",
                    "Space effects · all MIDI",
                    "空間エフェクト · 全MIDIに適用",
                ),
            ];
            let spans = g.segments(
                c,
                bx,
                top,
                bw,
                &labs,
                usize::from(x.p.midi_sub.min(1)),
                on_row(Row::MidiSub),
            );
            for (k, (sx, sw)) in spans.into_iter().take(2).enumerate() {
                hits.add(sx, top, sw, p(34), HitAct::Sub(k as u8));
            }
            // 오른쪽 끝: MIDI IN 상태 (눌러서 고르기)
            if x.p.midi_jacks != 0 {
                let mut s = Buf::new();
                {
                    use core::fmt::Write;
                    let _ = write!(s, "MIDI IN: ");
                    if x.p.midi_in {
                        let _ = s.write_str(Self::in_jack_name(Self::in_port(x.p)));
                    } else {
                        let _ = s.write_str(l3("없음", "none", "なし"));
                    }
                }
                let tw = g.width(Face::Regular, s.as_str(), 12);
                let tx = (bx + bw).saturating_sub(tw);
                if on_row(Row::MidiIn) {
                    boxed(
                        c,
                        tx.saturating_sub(p(12)),
                        top,
                        tw + p(24),
                        p(34),
                        p(9),
                        p(2).max(1),
                        ACC,
                        CARD,
                    );
                }
                g.text(
                    c,
                    Face::Regular,
                    tx,
                    top,
                    p(34),
                    s.as_str(),
                    12,
                    if on_row(Row::MidiIn) { ACC } else { LBL },
                    tw + p(2),
                );
                if let Some(i) = x.pos(Row::MidiIn) {
                    hits.add(
                        tx.saturating_sub(p(12)),
                        top,
                        tw + p(24),
                        p(34),
                        HitAct::Enter(i as u8),
                    );
                }
                if self.pick.as_ref().is_some_and(|pk| pk.at == PickAt::In) {
                    self.dd_at = Some((
                        (tx + tw + p(12)).saturating_sub(p(420)),
                        top + p(34),
                        p(420),
                        bottom,
                    ));
                }
            }
            top += p(34) + p(14);
        }
        match self.tab {
            Tab::Emu => self.new_emu(g, c, &mut hits, x, (bx, top, bw)),
            Tab::Output => self.new_output(g, c, &mut hits, x, (bx, top, bw)),
            Tab::Sound => self.new_sound(g, c, &mut hits, x, (bx, top, bw)),
            Tab::Video => self.new_video(g, c, &mut hits, x, (bx, top, bw)),
            Tab::Effects => self.new_effects(g, c, &mut hits, x, (bx, top, bw)),
            Tab::Midi if x.p.midi_sub == 0 => {
                self.new_midi(g, c, &mut hits, x, (bx, top, bw, bottom))
            }
            _ => {
                let mut list = [0usize; super::MAX_ROWS];
                let mut ln = 0;
                for (i, r) in x.rs.iter().enumerate() {
                    if !((group && *r == Row::Tab)
                        || (midi && *r == Row::MidiSub)
                        || super::hidden(self.tab, *r))
                    {
                        list[ln] = i;
                        ln += 1;
                    }
                }
                let rh = p(40).max(1);
                // 품질 카드는 줄 `qn` 개 높이
                let qn = if midi && x.p.midi_sub == 1 { quality_h(g).div_ceil(rh) } else { 1 };
                let vis = ((bottom.saturating_sub(top) / rh).max(1) as usize)
                    .saturating_sub(qn as usize - 1)
                    .max(1);
                let selpos = list[..ln].iter().position(|&i| i == self.sel).unwrap_or(0);
                self.top = self.top.min(selpos);
                if selpos >= self.top + vis {
                    self.top = selpos + 1 - vis;
                }
                self.top = self.top.min(ln.saturating_sub(vis));
                let mut extra = 0u32;
                for (k, &i) in list[..ln].iter().enumerate().skip(self.top).take(vis) {
                    let ry = top + (k - self.top) as u32 * rh + extra;
                    let r = x.rs[i];
                    if r == Row::Quality {
                        quality_cards(g, c, &mut hits, (bx, ry, bw), i, i == self.sel, x.p);
                        extra += (qn - 1) * rh;
                        continue;
                    }
                    let rect4 = (bx, ry, bw, p(38));
                    line(
                        g,
                        c,
                        &mut hits,
                        rect4,
                        bx + bw * 46 / 100,
                        i,
                        Self::name(r).trim(),
                        look_of(r, x.p, x.vals[i]),
                        i == self.sel,
                    );
                    if r == Row::Close {
                        g.text(
                            c,
                            Face::Regular,
                            bx + bw * 46 / 100,
                            ry,
                            p(38),
                            x.status,
                            12,
                            MUTED,
                            bw * 46 / 100,
                        );
                    }
                }
                crate::browse_ui::bar(
                    c,
                    g.k,
                    bx + bw + p(6),
                    top,
                    vis as u32 * rh,
                    self.top,
                    vis,
                    ln,
                );
            }
        }
        if let (Some(pk), Some(at)) = (self.pick.as_mut(), self.dd_at) {
            new_dropdown(g, c, pk, at);
        }
        self.hits = hits;
    }

    /// 시안 `PropsEmu` (2026-12-07 확정): 탭 없는 한 화면, 왼쪽 = 무엇을 꽂았나(기종 · 슬롯 확장 · 슬롯 구성 · 상태 아이콘),
    /// 오른쪽 = 어떻게 도나(속도 · 상태 저장 · 기능)
    fn new_emu(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, y0, bw): (u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let sel = |r: Row| x.rs.get(self.sel) == Some(&r);
        let at = |r: Row| x.pos(r).unwrap_or(0);
        let gap = p(14);
        let lw = bw.saturating_sub(gap) / 2;
        let (rx, rw) = (bx + lw + gap, bw.saturating_sub(lw + gap));
        let card = |c: &mut Canvas<'_>, cx: u32, cy: u32, cw: u32, ch: u32, title: &str| {
            boxed(c, cx, cy, cw, ch, p(12), t, LINE, HEADBG);
            if !title.is_empty() {
                g.text(
                    c,
                    Face::Semi,
                    cx + p(14),
                    cy + p(8),
                    p(18),
                    title,
                    11,
                    BLUE,
                    cw.saturating_sub(p(28)),
                );
            }
        };

        // ---- 왼쪽
        let mut ly = y0;
        // 기종
        card(c, bx, ly, lw, p(98), Self::name(Row::Machine));
        let (mx, my, mw, mh) = (bx + p(10), ly + p(30), lw.saturating_sub(p(20)), p(58));
        // 지금 기종은 보여주기만 한다 (고르는 곳은 메뉴 > 실행 > 기종)
        rrect(c, mx, my, mw, mh, p(9), CARD);
        g.text(
            c,
            Face::Semi,
            mx + p(16),
            my + p(4),
            mh.saturating_sub(p(8)),
            x.machine,
            17,
            BLUE,
            mw.saturating_sub(p(32)),
        );
        ly += p(98) + p(8);

        // 슬롯 확장: 슬롯마다 따로 켜고 끄는 스위치 (잠긴 슬롯은 흐리게)
        card(c, bx, ly, lw, p(104), Self::name(Row::SlotExpand));
        for k in 0..2u32 {
            let bit = 1u8 << k;
            let row = if k == 0 {
                Row::SlotExpand
            } else {
                Row::SlotExpand2
            };
            let ss = sel(row);
            if ss {
                rrect(
                    c,
                    bx + p(6),
                    ly + p(30) + k * p(34),
                    lw.saturating_sub(p(12)),
                    p(34),
                    p(8),
                    SEL,
                );
            }
            let now = super::slot_pos(x.p, bit);
            let lock = x.p.slot_lock & bit != 0;
            let ry = ly + p(30) + k * p(34);
            // 확장 카트리지 그림 (마스터님 2026-12-16): 아래 줄 = MSX 슬롯 입구, 그 위 판 = 확장 카트리지, 판 위 네 칸 = 안에 꽂은 카트리지.
            // ON = 판이 슬롯에 들어가 있음, OFF = 꽂은 카트리지는 그대로 판이 위로 빠져 있음
            // RESET 을 눌러 둔 슬롯은 안이 빈 그림
            let cells = if super::slot_reset(x.p, bit) {
                0
            } else {
                x.p.slot_cells.get(k as usize).copied().unwrap_or(0)
            };
            let (mx, mw) = (bx + p(14), p(30));
            let mouth = if now == 0 && !lock { ACC } else { FIELDLINE };
            rrect(c, mx, ry + p(27), mw, p(3), p(1), mouth); // 슬롯 입구
            if !lock {
                let up = if now == 0 { 0 } else { p(7) }; // 뺀 것은 위로 떠 있음
                let (ex, ew) = (mx + p(2), mw - p(4));
                let ey = ry + p(16) - up;
                let (edge, face) = if now == 0 { (ACC, KNOBIN) } else { (BTNBLUE, FIELDBG) };
                rrect(c, ex, ey, ew, p(12), p(2), edge); // 확장 카트리지 판
                rrect(c, ex + p(1), ey + p(1), ew - p(2), p(10), p(1), face);
                for q in 0..4u32 {
                    let qx = ex + p(2) + q * p(6) + q / 2;
                    let has = cells >> q & 1 != 0;
                    if has {
                        // 꽂힌 카트리지: 판 위로 솟음
                        rrect(c, qx, ey - p(7), p(5), p(11), p(1), if now == 0 { TEXT } else { LBL });
                    } else {
                        rrect(c, qx + p(1), ey + p(2), p(3), p(2), 0, edge); // 빈 자리 홈
                    }
                }
            }
            let mut s = Buf::new();
            let _ = core::fmt::Write::write_fmt(&mut s, format_args!("SLOT {}", k + 1));
            g.text(
                c,
                if ss { Face::Semi } else { Face::Regular },
                bx + p(56),
                ry,
                p(34),
                s.as_str(),
                13,
                if lock {
                    FAINT
                } else if ss {
                    TEXT
                } else {
                    MUTED
                },
                p(52),
            );
            // ON·OFF 는 기종 상태 저장 줄과 같은 켬·끔 스위치 (마스터님 2026-12-16), 그 옆 RESET 단추
            let on = now == 0 && !lock;
            let rw = p(78);
            // 스위치는 SLOT 이름 바로 옆, 조금 띄워서 (마스터님 2026-12-16 정렬)
            let sx = bx + p(120);
            g.toggle(c, sx, ry + p(5), on);
            let st = if lock {
                super::l3("잠김", "Locked", "ロック")
            } else {
                super::slot_label(u8::from(!on))
            };
            g.text(
                c,
                if on { Face::Bold } else { Face::Regular },
                sx + p(56),
                ry,
                p(34),
                st,
                12,
                if lock {
                    FAINT
                } else if on {
                    ACC
                } else {
                    LBL
                },
                p(60),
            );
            // 스위치(와 글자)를 누르면 ON ↔ OFF
            hits.add(
                sx,
                ry,
                p(100),
                p(34),
                HitAct::Slot {
                    i: at(row) as u8,
                    bit,
                    pos: u8::from(on),
                },
            );
            let rx0 = (bx + lw).saturating_sub(p(12) + rw);
            // RESET 단추: 누르면 눌린 채로 있음 — 확장 카트리지와 안의 카트리지가 모두 빠진 상태. ON(확장 카트리지를 다시 꽂음)이면 튀어나옴
            let rx = rx0;
            // 눌림 = RESET 을 눌러 둠, 또는 확장 카트리지 안이 비어 있음 / 튀어나옴 = 안에 카트리지가 있음
            let armed = !lock && (super::slot_reset(x.p, bit) || x.p.slot_cells.get(k as usize).copied().unwrap_or(0) == 0);
            // 키로 RESET 단추에 와 있으면 단추 둘레에 호박색 테
            if ss && self.slot_rst && !lock {
                rrect(c, rx.saturating_sub(p(3)), ry, rw + p(6), p(36), p(18), ACC);
                rrect(c, rx.saturating_sub(p(1)), ry + p(2), rw + p(2), p(32), p(16), SEL);
            }
            // 빨간 둥근 누름 단추 (마스터님 2026-12-16 그림): 검은 받침 위에 빨간 머리.
            // 튀어나옴 = 머리가 받침보다 높고 윗면에 빛, 눌림 = 머리가 받침 속으로 들어가 어둡게
            let (bh, hh) = (p(30), p(22));
            rrect(c, rx, ry + p(3), rw, bh, bh / 2, RST_BASE_RIM); // 받침 테두리
            rrect(c, rx + p(1), ry + p(4), rw.saturating_sub(p(2)), bh.saturating_sub(p(2)), bh / 2, RST_BASE);
            let dy = if armed { p(7) } else { p(2) };
            let (hx, hw) = (rx + p(4), rw.saturating_sub(p(8)));
            if !armed {
                rrect(c, hx, ry + dy + p(4), hw, hh, hh / 2, RST_SIDE); // 머리 옆면 (튀어나온 높이)
            }
            rrect(c, hx, ry + dy, hw, hh, hh / 2, if armed { RST_DOWN } else { RST_UP });
            if !armed {
                rrect(c, hx + p(6), ry + dy + p(2), hw.saturating_sub(p(12)), p(5), p(3), RST_HI); // 윗면 빛
            }
            let st = super::slot_label(2);
            let tw = g.width(Face::Bold, st, 11).min(hw);
            g.text(
                c,
                Face::Bold,
                hx + (hw - tw) / 2,
                ry + dy,
                hh,
                st,
                11,
                if lock { RST_DIMTXT } else { RST_TXT },
                tw + p(2),
            );
            hits.add(
                rx,
                ry,
                rw,
                p(34),
                HitAct::Slot {
                    i: at(row) as u8,
                    bit,
                    pos: 2,
                },
            );
        }
        // 고른 줄의 뜻을 제목 오른쪽에
        if let Some(bit) = [(Row::SlotExpand, 1u8), (Row::SlotExpand2, 2)]
            .into_iter()
            .find_map(|(r, bit)| sel(r).then_some(bit))
        {
            let st = if super::slot_reset(x.p, bit) {
                super::l3(
                    "닫으면 확장 카트리지 안의 카트리지를 모두 뺌",
                    "On close: all cartridges in the expander out",
                    "閉じると拡張カートリッジの中を全部外す",
                )
            } else if self.slot_rst {
                super::l3(
                    "Enter = 확장 카트리지 안의 카트리지를 모두 뺌",
                    "Enter = all cartridges in the expander out",
                    "Enter = 拡張カートリッジの中を全部外す",
                )
            } else if super::slot_pos(x.p, bit) == 0 {
                super::l3("확장 카트리지 꽂음", "Expander in", "拡張カートリッジ装着")
            } else {
                super::l3(
                    "확장 카트리지를 뺌 (안의 것은 그대로)",
                    "Expander out (contents kept)",
                    "拡張カートリッジを外す（中はそのまま）",
                )
            };
            let tw = g.width(Face::Regular, st, 11);
            g.text(
                c,
                Face::Regular,
                (bx + lw).saturating_sub(p(14) + tw),
                ly + p(6),
                p(20),
                st,
                11,
                LBL,
                tw + p(2),
            );
        }
        ly += p(104) + p(8);

        // 슬롯 구성: 고르는 즉시 바뀐 모양으로 (SLOT0~3)
        card(c, bx, ly, lw, p(214), tr(S::SlotMap));
        slot_map_new(
            c,
            g.k,
            &self.slots,
            (bx + p(10), ly + p(28), lw.saturating_sub(p(20))),
        );
        ly += p(214) + p(8);

        // 상태 아이콘: 일이 있을 때만 · 계속 · 숨김
        let r = Row::Icons;
        card(c, bx, ly, lw, p(46), "");
        if sel(r) {
            rrect(
                c,
                bx + p(6),
                ly + p(5),
                lw.saturating_sub(p(12)),
                p(36),
                p(8),
                SEL,
            );
        }
        g.text(
            c,
            if sel(r) { Face::Semi } else { Face::Regular },
            bx + p(18),
            ly + p(6),
            p(34),
            super::l3("상태 아이콘", "Status icons", "状態アイコン"),
            14,
            if sel(r) { ACC } else { TEXT },
            p(110),
        );
        let labs = [
            super::l3("동작 때만", "On activity", "動作時のみ"),
            super::l3("계속", "Always", "常に"),
            super::l3("숨김", "Hidden", "非表示"),
        ];
        let on = match x.p.icons {
            crate::status::IconsMode::On => 0usize,
            crate::status::IconsMode::Always => 1,
            crate::status::IconsMode::Off => 2,
        };
        // 켜기·끄기 스위치와 같은 모양의 세 동작 스위치: 알약 길 위에서 손잡이가 세 자리를 옮김
        let (sw, sh) = (p(84), p(24));
        let sx = bx + p(134);
        let sy = ly + p(6) + (p(34) - sh) / 2;
        rrect(c, sx, sy, sw, sh, sh / 2, if on == 2 { CHIP } else { ACC });
        let stop = |k: usize| sx + p(3) + (sw - p(6) - p(18)) * k as u32 / 2;
        for k in 0..3 {
            if k != on {
                rrect(
                    c,
                    stop(k) + p(7),
                    sy + p(10),
                    p(4),
                    p(4),
                    p(2),
                    if on == 2 { FAINT } else { ON_ACC },
                );
            }
        }
        rrect(
            c,
            stop(on),
            sy + p(3),
            p(18),
            p(18),
            p(9),
            if on == 2 { TEXT } else { ON_ACC },
        );
        g.text(
            c,
            Face::Semi,
            sx + sw + p(12),
            ly + p(6),
            p(34),
            labs[on],
            13,
            if sel(r) { ACC } else { MUTED },
            (bx + lw).saturating_sub(sx + sw + p(20)),
        );
        hits.add(
            bx + p(6),
            ly + p(6),
            lw.saturating_sub(p(12)),
            p(34),
            HitAct::Enter(at(r) as u8),
        );
        for k in 0..3u32 {
            hits.add(
                sx + sw * k / 3,
                sy,
                sw / 3,
                sh,
                HitAct::Video {
                    i: at(r) as u8,
                    k: k as u8,
                },
            );
        }

        // ---- 오른쪽
        let mut ry = y0;
        // 속도
        let n_speed = if x.p.r800 { 3 } else { 2 };
        let sh_card = p(30) + n_speed * p(34) + p(8);
        card(c, rx, ry, rw, sh_card, tr(S::GrpSpeed));
        let mut yy = ry + p(28);
        for r in [Row::Speed, Row::R800, Row::SpeedMax] {
            if r == Row::R800 && !x.p.r800 {
                continue;
            }
            if r == Row::SpeedMax {
                if sel(r) {
                    rrect(c, rx + p(6), yy, rw.saturating_sub(p(12)), p(34), p(8), SEL);
                }
                g.text(
                    c,
                    if sel(r) { Face::Semi } else { Face::Regular },
                    rx + p(18),
                    yy,
                    p(34),
                    Self::name(r),
                    14,
                    if sel(r) { ACC } else { TEXT },
                    rw * 40 / 100 - p(20),
                );
                g.toggle(
                    c,
                    rx + rw * 40 / 100,
                    yy + (p(34) - p(24)) / 2,
                    x.p.speed_max,
                );
                hits.add(
                    rx + p(6),
                    yy,
                    rw.saturating_sub(p(12)),
                    p(34),
                    HitAct::Enter(at(r) as u8),
                );
            } else {
                line(
                    g,
                    c,
                    hits,
                    (rx + p(6), yy, rw.saturating_sub(p(12)), p(34)),
                    rx + rw * 40 / 100,
                    at(r),
                    Self::name(r),
                    look_of(r, x.p, x.val(r)),
                    sel(r),
                );
            }
            yy += p(34);
        }
        ry += sh_card + p(8);

        // 상태 저장 · 기능: 작은 스위치 줄
        let small =
            |c: &mut Canvas<'_>, hits: &mut Hits, cx: u32, cy: u32, cw: u32, r: Row, on: bool| {
                let s = sel(r);
                if s {
                    rrect(c, cx, cy, cw, p(30), p(8), SEL);
                }
                g.text(
                    c,
                    if s { Face::Semi } else { Face::Regular },
                    cx + p(8),
                    cy,
                    p(30),
                    Self::name(r),
                    13,
                    if s { ACC } else { TEXT },
                    cw.saturating_sub(p(62)),
                );
                g.toggle(c, (cx + cw).saturating_sub(p(50)), cy + p(3), on);
                hits.add(cx, cy, cw, p(30), HitAct::Enter(at(r) as u8));
            };
        let st_h = p(30) + 2 * p(62);
        card(c, rx, ry, rw, st_h, tr(S::GrpState));
        let mut sy2 = ry + p(28);
        for (r, on, info) in [
            (Row::Resume1, x.p.resume1, S::Resume1Info),
            (Row::Resume2, x.p.resume2, S::Resume2Info),
        ] {
            small(c, hits, rx + p(6), sy2, rw.saturating_sub(p(12)), r, on);
            wrapped(
                Some(c),
                rx + p(14),
                sy2 + p(31),
                p(16),
                tr(info),
                p(11),
                rw.saturating_sub(p(30)),
                MUTED,
            );
            sy2 += p(62);
        }
        ry += st_h + p(8);

        let fn_h = p(30) + 4 * p(31) + p(6);
        card(c, rx, ry, rw, fn_h, tr(S::GrpFunc));
        let func = [
            (Row::AutoCtrl, x.p.auto_ctrl),
            (Row::BootCtrl, x.p.boot_ctrl),
            (Row::DiskAccel, x.p.disk_accel),
            (Row::FwSwitch, x.p.fw_switch),
        ];
        for (k, (r, on)) in func.into_iter().enumerate() {
            small(
                c,
                hits,
                rx + p(6),
                ry + p(28) + k as u32 * p(31),
                rw.saturating_sub(p(12)),
                r,
                on,
            );
        }
    }

    /// 화면 탭: 화면 비율(그림 칸 셋) → 화면 소스(칩) → 타이밍
    fn new_video(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, top, bw): (u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let sel = |r: Row| x.rs.get(self.sel) == Some(&r);
        let at = |r: Row| x.pos(r).unwrap_or(0);
        let card = |c: &mut Canvas<'_>, y: u32, h: u32, r: Row| {
            boxed(
                c,
                bx,
                y,
                bw,
                h,
                p(12),
                if sel(r) { p(2).max(1) } else { t },
                if sel(r) { ACC } else { LINE },
                HEADBG,
            );
            g.text(
                c,
                Face::Semi,
                bx + p(14),
                y + p(8),
                p(18),
                Self::name(r),
                11,
                BLUE,
                bw.saturating_sub(p(28)),
            );
        };
        let mut y = top;
        // 화면 비율
        card(c, y, p(112), Row::VAspect);
        let labs = [tr(S::FxAspectSq), tr(S::FxAspectTv), tr(S::FxAspectFull)];
        let gap = p(10);
        let tw = bw.saturating_sub(p(28) + 2 * gap) / 3;
        let widths = [34u32, 46, 60];
        for (k, lab) in labs.into_iter().enumerate() {
            let (tx, ty, th) = (bx + p(14) + k as u32 * (tw + gap), y + p(32), p(68));
            let on = usize::from(x.p.vid.aspect.min(2)) == k;
            boxed(
                c,
                tx,
                ty,
                tw,
                th,
                p(9),
                if on { p(2).max(1) } else { t },
                if on { ACC } else { CHIPLINE },
                if on { SEL } else { DARK },
            );
            let sw = p(widths[k]);
            boxed(
                c,
                tx + tw.saturating_sub(sw) / 2,
                ty + p(10),
                sw,
                p(34),
                p(4),
                p(2).max(1),
                DARK,
                [0x59, 0x55, 0xe0],
            );
            g.center(
                c,
                if on { Face::Semi } else { Face::Regular },
                tx,
                ty + p(46),
                tw,
                p(18),
                lab,
                12,
                if on { ACC } else { MUTED },
            );
            hits.add(
                tx,
                ty,
                tw,
                th,
                HitAct::Video {
                    i: at(Row::VAspect) as u8,
                    k: k as u8,
                },
            );
        }
        y += p(122);
        // VDP 종류 (바꾸면 기종을 다시 시작)
        card(c, y, p(74), Row::VVdp);
        let (labs, _, n) = super::vdp_chips(x.p.vdp_own);
        let labs = &labs[..n];
        let spans = chip_row(
            g,
            c,
            bx + p(14),
            y + p(32),
            labs,
            usize::from(super::vdp_shown(x.p)),
            sel(Row::VVdp),
        );
        for (k, (sx, sw)) in spans.into_iter().take(labs.len()).enumerate() {
            hits.add(
                sx,
                y + p(32),
                sw,
                p(34),
                HitAct::Video {
                    i: at(Row::VVdp) as u8,
                    k: k as u8,
                },
            );
        }
        // V9968 이면 고르는 칩과 같은 줄 오른쪽에 고속 스위치
        if x.pos(Row::VFast).is_some() {
            let r = Row::VFast;
            let fw = p(150);
            line(
                g,
                c,
                hits,
                ((bx + bw).saturating_sub(fw + p(8)), y + p(32), fw, p(34)),
                (bx + bw).saturating_sub(p(70)),
                at(r),
                Self::name(r),
                look_of(r, x.p, x.vals[at(r)]),
                sel(r),
            );
        }
        y += p(84);
        // 동영상 (화질 보정)
        boxed(c, bx, y, bw, p(74), p(12), t, LINE, HEADBG);
        g.text(
            c,
            Face::Semi,
            bx + p(14),
            y + p(8),
            p(18),
            super::l3("동영상", "Video playback", "動画"),
            11,
            BLUE,
            bw.saturating_sub(p(28)),
        );
        let r = Row::VSharp;
        line(
            g,
            c,
            hits,
            (bx + p(8), y + p(30), bw.saturating_sub(p(16)), p(34)),
            bx + bw * 60 / 100,
            at(r),
            Self::name(r),
            look_of(r, x.p, x.vals[at(r)]),
            sel(r),
        );
        y += p(84);
        // 타이밍
        boxed(c, bx, y, bw, p(76), p(12), t, LINE, HEADBG);
        g.text(
            c,
            Face::Semi,
            bx + p(14),
            y + p(8),
            p(18),
            super::l3("타이밍", "Timing", "タイミング"),
            11,
            BLUE,
            bw.saturating_sub(p(28)),
        );
        let r = Row::VdpTiming;
        line(
            g,
            c,
            hits,
            (bx + p(8), y + p(30), bw.saturating_sub(p(16)), p(34)),
            bx + bw * 60 / 100,
            at(r),
            Self::name(r),
            look_of(r, x.p, x.vals[at(r)]),
            sel(r),
        );
        y += p(86);
        // 화면 저장 · 녹화에 담을 것
        card(c, y, p(74), Row::ShotArea);
        let labs = [super::shot_area_label(true), super::shot_area_label(false)];
        let spans = chip_row(
            g,
            c,
            bx + p(14),
            y + p(32),
            &labs,
            usize::from(!x.p.shot_full),
            sel(Row::ShotArea),
        );
        for (k, (sx, sw)) in spans.into_iter().take(labs.len()).enumerate() {
            hits.add(
                sx,
                y + p(32),
                sw,
                p(34),
                HitAct::Video {
                    i: at(Row::ShotArea) as u8,
                    k: k as u8,
                },
            );
        }
        y += p(84);
        g.text(
            c,
            Face::Regular,
            bx,
            y + p(2),
            p(20),
            x.status,
            12,
            MUTED,
            bw,
        );
    }

    /// 효과 탭: 왼쪽 "모니터"(유형 · 에뮬레이션 · 감마·밝기·대비·채도 · 초기화) · 오른쪽 "효과"(스캔라인·번짐·글로우·노이즈) + 스프라이트
    fn new_effects(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, top, bw): (u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let sel = |r: Row| x.rs.get(self.sel) == Some(&r);
        let at = |r: Row| x.pos(r).unwrap_or(0);
        let gap = p(14);
        let cw = bw.saturating_sub(gap) / 2;
        let (lx, rx) = (bx, bx + cw + gap);
        let ch = p(274);
        for cx in [lx, rx] {
            boxed(c, cx, top, cw, ch, p(12), t, LINE, HEADBG);
        }
        let row = |c: &mut Canvas<'_>, hits: &mut Hits, cx: u32, ry: u32, r: Row| {
            line(
                g,
                c,
                hits,
                (cx + p(6), ry, cw.saturating_sub(p(12)), p(34)),
                cx + cw * 34 / 100,
                at(r),
                Self::name(r),
                look_of(r, x.p, x.vals[at(r)]),
                sel(r),
            );
        };
        // 왼쪽: 모니터
        g.text(
            c,
            Face::Semi,
            lx + p(14),
            top + p(8),
            p(18),
            super::l3("모니터", "Monitor", "モニター"),
            11,
            BLUE,
            cw.saturating_sub(p(28)),
        );
        let mut ry = top + p(30);
        let mon = Row::VMonitor;
        if sel(mon) {
            g.selected(c, lx + p(6), ry, cw.saturating_sub(p(12)), p(34));
        }
        g.text(
            c,
            if sel(mon) { Face::Semi } else { Face::Regular },
            lx + p(20),
            ry,
            p(34),
            Self::name(mon),
            14,
            if sel(mon) { ACC } else { TEXT },
            cw * 30 / 100,
        );
        let labs = [
            tr(S::FxMonColor),
            tr(S::FxMonBw),
            tr(S::FxMonGreen),
            tr(S::FxMonAmber),
        ];
        let spans = chip_row(
            g,
            c,
            lx + cw * 34 / 100,
            ry + p(1),
            &labs,
            usize::from(x.p.vid.monitor & 3),
            false,
        );
        for (k, (sx, sw)) in spans.into_iter().take(4).enumerate() {
            hits.add(
                sx,
                ry,
                sw,
                p(34),
                HitAct::Video {
                    i: at(mon) as u8,
                    k: k as u8,
                },
            );
        }
        ry += p(34);
        for r in [
            Row::VMonEmu,
            Row::VGamma,
            Row::VBright,
            Row::VContrast,
            Row::VSatur,
            Row::VReset,
        ] {
            row(c, hits, lx, ry, r);
            ry += p(34);
        }
        // 오른쪽: 효과 + 스프라이트
        g.text(
            c,
            Face::Semi,
            rx + p(14),
            top + p(8),
            p(18),
            tr(S::MbEffects),
            11,
            BLUE,
            cw.saturating_sub(p(28)),
        );
        let mut ry = top + p(30);
        for r in [Row::VScan, Row::VBlur, Row::VGlow, Row::VNoise] {
            row(c, hits, rx, ry, r);
            ry += p(34);
        }
        ry += p(6);
        g.text(
            c,
            Face::Semi,
            rx + p(14),
            ry,
            p(18),
            super::l3("스프라이트", "Sprites", "スプライト"),
            11,
            BLUE,
            cw.saturating_sub(p(28)),
        );
        ry += p(24);
        for r in [Row::SprShow, Row::SprNoLimit] {
            row(c, hits, rx, ry, r);
            ry += p(34);
        }
        g.text(
            c,
            Face::Regular,
            bx,
            top + ch + p(8),
            p(20),
            x.status,
            12,
            MUTED,
            bw,
        );
    }
    /// 시안 `PropsOut`: 왼쪽 화면 카드(+ 화면 조정·효과 바로가기), 오른쪽 소리 카드 + 음량·스테레오
    fn new_output(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, top, bw): (u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let cw = bw.saturating_sub(p(37)) / 2;
        let rx = bx + cw + p(37);
        // 초점 카드 (화살표는 화면 배치대로 — `out_key`)
        let (fcol, fi) = self.out_focus(x.p);
        rect(c, bx + cw + p(18), top, t, p(250), LINE);
        let mut ly = top;
        ly += g.section(c, bx, ly, cw, tr(S::PrVidOut)) + p(10);
        let vo = x.pos(Row::VideoOut).unwrap_or(0) as u8;
        for k in 0..usize::from(x.p.video_outs.max(1)).min(6) {
            let mut s = Buf::new();
            let _ = core::fmt::Write::write_fmt(
                &mut s,
                format_args!(
                    "{}{}",
                    if lang::get() == 0 {
                        "화면 출력 "
                    } else {
                        "Video output "
                    },
                    k + 1
                ),
            );
            let on = k == usize::from(x.p.video_out);
            Self::out_card(
                g,
                c,
                (bx, ly, cw),
                s.as_str(),
                if on { 1 } else { 2 },
                (fcol, fi) == (0, k as u8),
                true,
            );
            hits.add(bx, ly, cw, p(58), HitAct::Video { i: vo, k: k as u8 });
            ly += p(66);
        }
        // (화면 조정·효과 바로가기와 아래 알림 글은 이 탭에서 뺌 — 마스터님 2026-12-19: 화면 출력 카드와 소리 출력 카드만)
        let _ = (ly, t);
        let mut ry = top;
        ry += g.section(c, rx, ry, cw, tr(S::PrAudioOut)) + p(10);
        let au = x.pos(Row::AudioOut).unwrap_or(0) as u8;
        let (cards, na) = Self::audio_cards(x.p);
        for (k, &(e, badge)) in cards[..na].iter().enumerate() {
            let name = Self::audio_name(e, x.p);
            Self::out_card(
                g,
                c,
                (rx, ry, cw),
                name,
                badge,
                (fcol, fi) == (1, k as u8),
                false,
            );
            hits.add(rx, ry, cw, p(58), HitAct::Audio { i: au, k: k as u8 });
            ry += p(66);
        }
    }

    /// 카드 한 장 (화면 출력·소리 출력 장치 공통): 그림 · 이름 · 오른쪽 상태 알약
    fn out_card(
        g: G,
        c: &mut Canvas<'_>,
        (cx, cy, cw): (u32, u32, u32),
        title: &str,
        badge: u8,
        focus: bool,
        video: bool,
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let on = badge == 1;
        let h = p(58);
        boxed(
            c,
            cx,
            cy,
            cw,
            h,
            p(10),
            if focus { p(2).max(1) } else { t },
            if on || focus { ACC } else { LINE },
            if on { SEL } else { HEADBG },
        );
        if on {
            rrect(c, cx, cy + p(10), p(4), h.saturating_sub(p(20)), p(2), ACC);
        }
        let tx = if video {
            boxed(
                c,
                cx + p(18),
                cy + p(12),
                p(46),
                p(34),
                p(6),
                p(2).max(1),
                DARK,
                [0x59, 0x55, 0xe0],
            );
            cx + p(76)
        } else {
            rrect(
                c,
                cx + p(18),
                cy + p(12),
                p(34),
                p(34),
                p(8),
                if on { ACC } else { CHIP },
            );
            icon(
                c,
                cx + p(26),
                cy + p(20),
                p(18),
                &I_SPEAKER,
                if on { ON_ACC } else { MUTED },
            );
            cx + p(64)
        };
        let bt = match badge {
            1 => {
                if lang::get() == 0 {
                    "사용 중"
                } else {
                    "In use"
                }
            }
            2 => {
                if lang::get() == 0 {
                    "연결됨"
                } else {
                    "Ready"
                }
            }
            4 => {
                if lang::get() == 0 {
                    "소리 남"
                } else {
                    "Playing"
                }
            }
            _ => {
                if lang::get() == 0 {
                    "없음"
                } else {
                    "None"
                }
            }
        };
        let kw = g.width(Face::Regular, bt, 11) + p(20);
        let kx = (cx + cw).saturating_sub(kw + p(14));
        rrect(c, kx, cy + p(18), kw, p(22), p(11), DARK);
        g.center(
            c,
            Face::Regular,
            kx,
            cy + p(18),
            kw,
            p(22),
            bt,
            11,
            if on {
                OK
            } else if badge == 4 {
                ACC
            } else if badge == 2 {
                MUTED
            } else {
                FAINT
            },
        );
        let name_color = if on && !video {
            ACC
        } else if badge == 3 {
            FAINT
        } else {
            TEXT
        };
        g.text(
            c,
            if on { Face::Semi } else { Face::Regular },
            tx,
            cy,
            h,
            title,
            14,
            name_color,
            kx.saturating_sub(tx + p(8)),
        );
    }

    /// 소리 탭: "FM 음원" 카드(스위치 + 엔진) → 두 열 줄 목록 → 범례 → 믹서·돌아가기
    fn new_sound(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, mut y, bw): (u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let sel = |r: Row| x.rs.get(self.sel) == Some(&r);
        let at = |r: Row| x.pos(r).unwrap_or(0);
        // FM 음원 카드
        let ch = p(96);
        boxed(c, bx, y, bw, ch, p(10), t, LINE, DARK);
        g.section(
            c,
            bx + p(14),
            y + p(6),
            bw.saturating_sub(p(28)),
            super::l3("FM 음원", "FM sound", "FM音源"),
        );
        let mut ry = y + p(30);
        for [dip, engine] in super::SOUND_CARD {
            let Row::Dip(cell) = dip else { continue };
            let sw = bw * 56 / 100;
            snd_row(
                g,
                c,
                hits,
                (bx + p(8), ry, sw, p(32)),
                at(dip),
                usize::from(cell),
                x.p,
                sel(dip),
            );
            // 엔진이 하나뿐인 줄(MSX-AUDIO)은 풀다운이 없다
            if engine == Row::Tab {
                ry += p(32);
                continue;
            }
            // 엔진 풀다운 칸
            let (ex, ew) = (bx + p(16) + sw, bw.saturating_sub(sw + p(24)));
            let on = sel(engine);
            if on {
                g.selected(c, ex, ry, ew, p(32));
            }
            let lw = g.text(
                c,
                if on { Face::Semi } else { Face::Regular },
                ex + p(14),
                ry,
                p(32),
                Self::name(engine),
                13,
                if on { ACC } else { MUTED },
                ew / 3,
            );
            let vx = ex + p(26) + lw;
            let vw = (ex + ew).saturating_sub(vx + p(8));
            boxed(
                c,
                vx,
                ry + p(2),
                vw,
                p(28),
                p(8),
                t,
                if on { ACC } else { CHIPLINE },
                CARD,
            );
            g.text(
                c,
                Face::Regular,
                vx + p(12),
                ry + p(2),
                p(28),
                x.val(engine),
                13,
                TEXT,
                vw.saturating_sub(p(40)),
            );
            icon(
                c,
                (vx + vw).saturating_sub(p(22)),
                ry + p(9),
                p(14),
                &I_DOWN,
                MUTED,
            );
            hits.add(ex, ry, ew, p(32), HitAct::Enter(at(engine) as u8));
            if let Row::Engine(d) = engine
                && self
                    .pick
                    .as_ref()
                    .is_some_and(|pk| pk.at == PickAt::Engine && pk.dev == usize::from(d))
            {
                self.dd_at = Some((vx, ry + p(30), vw, y + p(300)));
            }
            ry += p(32);
        }
        y += ch + p(8);
        // 두 열
        let (rh, gap) = (p(27), p(16));
        let cw = bw.saturating_sub(gap) / 2;
        let pack = super::l3(
            "확장 음원 (X86 사운드팩)",
            "Expansion (X86 sound pack)",
            "拡張音源 (X86サウンドパック)",
        );
        let other = super::l3("기타", "Others", "その他");
        let carts = super::l3(
            "카트리지·내장 음원",
            "Cartridge and built-in",
            "カートリッジ・内蔵音源",
        );
        let mut ly = y;
        for (k, &cell) in super::SOUND_LEFT.iter().enumerate() {
            if k == 0 || k == 5 {
                g.section(
                    c,
                    bx + p(6),
                    ly,
                    cw.saturating_sub(p(6)),
                    if k == 0 { pack } else { other },
                );
                ly += p(22);
            }
            let r = Row::Dip(cell as u8);
            snd_row(g, c, hits, (bx, ly, cw, rh), at(r), cell, x.p, sel(r));
            ly += rh;
        }
        let rx = bx + cw + gap;
        let mut ry = y;
        g.section(c, rx + p(6), ry, cw.saturating_sub(p(6)), carts);
        ry += p(22);
        for &cell in &super::SOUND_RIGHT {
            let r = Row::Dip(cell as u8);
            snd_row(g, c, hits, (rx, ry, cw, rh), at(r), cell, x.p, sel(r));
            ry += rh;
        }
        y = ly + p(6);
        // 범례 한 줄
        rect(c, bx, y, bw, t, LINE);
        rrect(c, bx + p(8), y + p(12), p(8), p(8), p(4), OK);
        let legend = super::l3(
            "지금 켜짐  ·  ON = 항상 켬  ·  AUTO = 기종·카트리지에 맞춤  ·  OFF = 끔  ·  흐린 칸 = 없는 음원",
            "on now  ·  ON = always  ·  AUTO = follow machine and cartridge  ·  OFF = off  ·  dim = not here",
            "動作中  ·  ON = 常にオン  ·  AUTO = 機種・カートリッジに従う  ·  OFF = オフ  ·  薄い欄 = 音源なし",
        );
        g.text(
            c,
            Face::Regular,
            bx + p(22),
            y + p(4),
            p(24),
            legend,
            12,
            MUTED,
            bw.saturating_sub(p(22)),
        );
        y += p(26);
        line(
            g,
            c,
            hits,
            (bx, y, bw, p(32)),
            bx + bw * 46 / 100,
            at(Row::Mixer),
            Self::name(Row::Mixer),
            Look::Open(""),
            sel(Row::Mixer),
        );
        g.text(
            c,
            Face::Regular,
            bx + bw * 46 / 100,
            y,
            p(32),
            x.status,
            12,
            MUTED,
            bw * 46 / 100,
        );
    }

    /// MIDI 창 (시안 "X86MSX MIDI 창 디자인", 사용자 승인): 신호 도식(단자 ON/OFF 스위치) → "MIDI 음원" 머리 → 랙 장비 줄 넷.
    /// 줄이 영역보다 많으면 랙 영역만 스크롤 (고른 줄이 보이게 밀림, 위쪽·아래 키 줄은 고정). `top` = 탭 줄 아래
    fn new_midi(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (bx, mut top, bw, bottom): (u32, u32, u32, u32),
    ) {
        let p = |v| g.p(v);
        let sel_row = x.rs.get(self.sel).copied();
        // 신호 도식
        top += self.midi_flow(g, c, hits, x, (bx, top, bw)) + p(14);
        // "MIDI 음원" 머리 + "+ 음원 꽂기 Ins"
        let l3 = super::l3;
        let hw = g.text(
            c,
            Face::Bold,
            bx,
            top,
            p(34),
            l3("MIDI 음원", "MIDI devices", "MIDI機器"),
            15,
            TEXT,
            bw / 3,
        );
        let btn = l3("+ 음원 꽂기", "+ Plug device", "+ 機器を接続");
        let (bw1, bw2) = (g.width(Face::Bold, btn, 13), g.width(Face::Bold, "Ins", 13));
        let bwid = bw1 + bw2 + p(36 + 12);
        let btx = (bx + bw).saturating_sub(bwid);
        g.text(
            c,
            Face::Regular,
            bx + hw + p(14),
            top,
            p(34),
            l3(
                "롬·파일은 음원 줄에서 바로 고릅니다.",
                "Pick ROMs and files right on each device row.",
                "ROM・ファイルは機器の行で直接選びます。",
            ),
            12,
            LBL,
            btx.saturating_sub(bx + hw + p(28)),
        );
        rrect(c, btx, top, bwid, p(34), p(10), BTNBLUE);
        let tw = g.text(c, Face::Bold, btx + p(18), top, p(34), btn, 13, BTNTX, bwid);
        g.text(
            c,
            Face::Bold,
            btx + p(18) + tw + p(12),
            top,
            p(34),
            "Ins",
            13,
            BTNTX,
            bwid,
        );
        hits.add(btx, top, bwid, p(34), HitAct::Ins);
        top += p(34) + p(12);
        // 랙 영역
        let bottom = bottom.saturating_sub(p(8));
        #[derive(Clone, Copy)]
        struct Ent {
            /// 줄 번호 (기계 줄, 비어 있는 선택 줄) — 못 고르는 빈 자리는 0
            a: usize,
            kind: u8,
            dev: u8,
        }
        let mut ents = [Ent {
            a: 0,
            kind: 3,
            dev: 0,
        }; MIDI_DEV_MAX];
        let (mut ne, mut sel_ent) = (0usize, None);
        for (i, r) in x.rs.iter().enumerate() {
            let (kind, dev) = match *r {
                Row::MidiDev(d) if x.p.midi_devs[usize::from(d)] != MDK_NONE => (1, d),
                Row::MidiDev(d) => (2, d),
                Row::MidiRom(_) | Row::MidiCh(_) | Row::MidiJack(_) | Row::MidiTest(_) => {
                    if i == self.sel {
                        sel_ent = Some(ne.saturating_sub(1));
                    }
                    continue;
                }
                _ => continue,
            };
            if i == self.sel {
                sel_ent = Some(ne);
            }
            if ne < MIDI_PLUG_MAX {
                ents[ne] = Ent { a: i, kind, dev };
                ne += 1;
            }
        }
        while ne < MIDI_PLUG_MAX {
            ents[ne] = Ent {
                a: 0,
                kind: 3,
                dev: ne as u8,
            };
            ne += 1;
        }
        let (unith, emptyh, gap) = (p(96), p(52), p(8));
        let height = |e: &Ent| if e.kind == 1 { unith } else { emptyh };
        let avail = bottom.saturating_sub(top);
        if let Some(s) = sel_ent {
            self.top = self.top.min(s);
            while self.top < s {
                let sum: u32 = ents[self.top..=s]
                    .iter()
                    .map(|e| height(e) + gap)
                    .sum::<u32>()
                    .saturating_sub(gap);
                if sum <= avail {
                    break;
                }
                self.top += 1;
            }
        }
        self.top = self.top.min(ne - 1);
        let mut y = top;
        let mut shown = 0;
        for e in &ents[self.top..ne] {
            let h = height(e);
            if y + h > bottom + p(2) && shown > 0 {
                break;
            }
            shown += 1;
            match e.kind {
                1 => self.midi_unit(
                    g,
                    c,
                    hits,
                    x,
                    (bx, y, bw, h),
                    e.a,
                    usize::from(e.dev),
                    bottom,
                ),
                _ => {
                    let sel = e.kind == 2 && sel_row == Some(Row::MidiDev(e.dev));
                    if sel {
                        rrect(c, bx, y, bw, h, p(12), SEL);
                    }
                    dashed(g, c, (bx, y, bw, h), if sel { ACC } else { CHIPLINE });
                    boxed(
                        c,
                        bx + p(14),
                        y + (h - p(26)) / 2,
                        p(26),
                        p(26),
                        p(13),
                        g.t(),
                        if sel { ACC } else { CHIPLINE },
                        if sel { SEL } else { CARD },
                    );
                    let num = [b'1' + e.dev];
                    g.center(
                        c,
                        Face::Regular,
                        bx + p(14),
                        y + (h - p(26)) / 2,
                        p(26),
                        p(26),
                        core::str::from_utf8(&num).unwrap_or(""),
                        13,
                        if sel { ACC } else { EMPTYTX },
                    );
                    let txt = if e.kind == 2 {
                        l3(
                            "비어 있음 — Ins 또는 Enter 로 음원 꽂기 (MT-32/CM-32L · GM 음원 · SC-55 · USB MIDI · .mid 녹음기)",
                            "Empty — Ins or Enter to plug a device (MT-32/CM-32L · GM module · SC-55 · USB MIDI · .mid recorder)",
                            "空き — Ins または Enter で機器を接続 (MT-32/CM-32L · GM音源 · SC-55 · USB MIDI · .mid録音)",
                        )
                    } else {
                        l3(
                            "비어 있음 — 최대 4대까지 꽂을 수 있습니다",
                            "Empty — up to 4 devices can be plugged",
                            "空き — 最大4台まで接続できます",
                        )
                    };
                    let tx = bx + p(14 + 26 + 12);
                    g.text(
                        c,
                        Face::Regular,
                        tx,
                        y,
                        h,
                        txt,
                        13,
                        if sel { ACC } else { EMPTYTX },
                        (bx + bw).saturating_sub(tx + p(14)),
                    );
                    if e.kind == 2 {
                        hits.add(bx, y, bw, h, HitAct::Enter(e.a as u8));
                        if sel && self.pick.as_ref().is_some_and(|pk| pk.at == PickAt::Plug) {
                            self.dd_at = Some((tx, y + h, p(420), bottom));
                        }
                    }
                }
            }
            y += h + gap;
        }
        if shown < ne {
            crate::browse_ui::bar(c, g.k, bx + bw + p(6), top, avail, self.top, shown, ne);
        }
    }

    /// 신호 도식 (시안 상단 상자): MIDI OUT 단자(켜짐·꺼짐 스위치) ━▶ 꽂는 MIDI 기계 ━▶ MIDI 믹서 ━▶ 공간 음향 ━▶ 전체 믹서 ━▶ 스피커,
    /// 아래 줄에 MIDI IN (USB MIDI 키보드 ◀━ MIDI IN 단자). 단자·채널은 기종·카트리지에 있는 것만. 돌려줌 = 높이
    fn midi_flow(
        &self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (fx, fy, fw): (u32, u32, u32),
    ) -> u32 {
        let p = |v| g.p(v);
        let t = g.t();
        let l3 = super::l3;
        let sel_row = x.rs.get(self.sel).copied();
        let at = |r: Row| x.pos(r).map(|i| i as u8);
        // MIDI OUT 단자 줄: (이름, 켜짐, 줄, 고른 줄인가)
        let cart = [
            if x.p.midi_hw && !x.p.midi_pack {
                l3(
                    "MSX-MIDI 표준 인터페이스",
                    "MSX-MIDI standard interface",
                    "MSX-MIDI 標準インターフェース",
                )
            } else {
                l3(
                    "MSX-MIDI 인터페이스팩",
                    "MSX-MIDI interface pack",
                    "MSX-MIDI インターフェースパック",
                )
            },
            "SFG OUT",
            "Music Module",
        ];
        let jack_on = |j: usize| x.p.midi_jack_on >> j & 1 != 0;
        let mut jk = [("", false, Row::Close, false); 4];
        let mut nj = 0;
        let mut ringed = false;
        let mut put = |name: &'static str, on: bool, r: Row| {
            let ring = !ringed && sel_row == Some(r);
            ringed |= ring;
            jk[nj] = (name, on, r, ring);
            nj += 1;
        };
        if x.p.midi_jacks & 1 != 0 {
            put(cart[0], jack_on(0), Row::OutJack(0));
        }
        for (j, &name) in cart.iter().enumerate().skip(1) {
            if x.p.midi_jacks >> j & 1 != 0 {
                put(name, jack_on(j), Row::OutJack(j as u8));
            }
        }
        let pad = p(10);
        // 상자 크기
        let a_title = l3("MIDI OUT 단자", "MIDI OUT jacks", "MIDI OUT端子");
        let mut wa = g.width(Face::Bold, a_title, 12);
        for (name, ..) in &jk[..nj] {
            wa = wa.max(g.width(Face::Regular, name, 11) + p(10 + 30));
        }
        let wa = wa + 2 * pad;
        let ha = p(6 + 16 + 4) + nj as u32 * p(16) + nj.saturating_sub(1) as u32 * p(5) + p(6);
        let b_title = l3(
            "단자 뒤에 꽂는 MIDI 기계",
            "MIDI devices behind the jacks",
            "端子の先につなぐMIDI機器",
        );
        let b_lines = [
            l3(
                "Roland MT-32 / CM-32L",
                "Roland MT-32 / CM-32L",
                "Roland MT-32 / CM-32L",
            ),
            l3("GM 사운드 모듈", "GM sound module", "GMサウンドモジュール"),
            "Roland SC-55",
            l3("USB MIDI 장치", "USB MIDI device", "USB MIDI機器"),
            l3("MIDI 파일 녹음기", "MIDI file recorder", "MIDIファイル録音"),
        ];
        let mut wb = g.width(Face::Bold, b_title, 12).min(p(150));
        for s in b_lines {
            wb = wb.max(g.width(Face::Regular, s, 11));
        }
        let wb = (wb + 2 * pad).max(p(139));
        let hb = p(6 + 16 + 2) + 5 * p(17) + p(6);
        // 글 두 줄짜리 작은 상자들 (제목, 작은 글들)
        let mixer_subs: [&str; 3] = [
            l3(
                "소리가 나오는 채널",
                "channels that sound",
                "音が出るチャンネル",
            ),
            "",
            if x.p.snd[crate::sndsw::MIDI].present {
                "MIDI"
            } else {
                ""
            },
        ];
        let fx_subs: [&str; 3] = [
            l3("리버브 · 코러스", "reverb · chorus", "リバーブ · コーラス"),
            "",
            "",
        ];
        let master_subs: [&str; 3] = [
            l3("전체 소리", "all sound", "全体の音"),
            "FM · PSG · SCC · MIDI",
            "",
        ];
        let spk_subs: [&str; 3] = [l3("출력장치", "output device", "出力装置"), "", ""];
        let small = |title: &str, subs: &[&str; 3]| {
            let mut w = g.width(Face::Regular, title, 12);
            let mut n = 0;
            for s in subs.iter().filter(|s| !s.is_empty()) {
                w = w.max(g.width(Face::Regular, s, 11));
                n += 1;
            }
            (w + p(24), p(16) + p(17) + n * p(15))
        };
        let c_title = l3(
            "MIDI 믹서 (채널)",
            "MIDI mixer (channels)",
            "MIDIミキサー (ch)",
        );
        let d_title = l3("공간 음향", "Space effects", "空間エフェクト");
        let e_title = l3("전체 믹서", "Master mixer", "全体ミキサー");
        let f_title = l3("스피커", "Speaker", "スピーカー");
        let (wc, hc) = small(c_title, &mixer_subs);
        let (wd, hd) = small(d_title, &fx_subs);
        let (we, he) = small(e_title, &master_subs);
        let (wf, hf) = small(f_title, &spk_subs);
        let ws = [wa, wb, wc, wd, we, wf];
        let hs = [ha, hb, hc, hd, he, hf];
        let row1 = hs.iter().copied().max().unwrap_or(0);
        let inner_w = fw.saturating_sub(p(32) + 2 * t);
        let boxes: u32 = ws.iter().sum();
        let ar = (inner_w.saturating_sub(boxes) / 5).clamp(p(14), p(34));
        let has_in = x.p.midi_jacks != 0;
        let row2 = if has_in { p(10) + p(28) } else { 0 };
        let total = p(12) * 2 + row1 + row2 + 2 * t;
        boxed(c, fx, fy, fw, total, p(12), t, HEADBG, DARK);
        let (mut cx, ry) = (fx + t + p(16), fy + t + p(12));
        let arrow = |c: &mut Canvas<'_>, ax: u32, cy: u32, aw: u32, left: bool| {
            let (lx, lw) = if left {
                (ax + p(12), aw.saturating_sub(p(16)))
            } else {
                (ax + p(4), aw.saturating_sub(p(16)))
            };
            rect(c, lx, cy.saturating_sub(t), lw, 2 * t, ARROW);
            if left {
                icon(c, ax, cy.saturating_sub(p(7)), p(14), &I_LEFT, ARROW);
            } else {
                icon(
                    c,
                    ax + aw.saturating_sub(p(16)),
                    cy.saturating_sub(p(7)),
                    p(14),
                    &I_RIGHT,
                    ARROW,
                );
            }
        };
        for (k, (&bw1, &bh1)) in ws.iter().zip(hs.iter()).enumerate() {
            let by = ry + (row1 - bh1) / 2;
            match k {
                0 => {
                    rrect(c, cx, by, bw1, bh1, p(8), CHIP);
                    g.center(c, Face::Bold, cx, by + p(6), bw1, p(16), a_title, 12, TEXT);
                    let mut jy = by + p(6 + 16 + 4);
                    for &(name, on, r, ring) in &jk[..nj] {
                        g.text(
                            c,
                            Face::Regular,
                            cx + pad,
                            jy,
                            p(16),
                            name,
                            11,
                            MUTED,
                            bw1.saturating_sub(pad + p(30) + 2 * pad),
                        );
                        let sx = cx + bw1 - pad - p(30);
                        if ring {
                            rrect(
                                c,
                                sx.saturating_sub(p(4)),
                                jy.saturating_sub(p(4)),
                                p(38),
                                p(24),
                                p(12),
                                ACC,
                            );
                            rrect(
                                c,
                                sx.saturating_sub(p(2)),
                                jy.saturating_sub(p(2)),
                                p(34),
                                p(20),
                                p(10),
                                CHIP,
                            );
                        }
                        if on {
                            rrect(c, sx, jy, p(30), p(16), p(8), ACC);
                            rrect(c, sx + p(16), jy + p(2), p(12), p(12), p(6), ON_ACC);
                        } else {
                            boxed(c, sx, jy, p(30), p(16), p(8), t, CHIPLINE, DARK);
                            rrect(c, sx + p(3), jy + p(3), p(10), p(10), p(5), LBL);
                        }
                        if let Some(i) = at(r) {
                            hits.add(
                                cx + p(4),
                                jy.saturating_sub(p(2)),
                                bw1.saturating_sub(p(8)),
                                p(20),
                                HitAct::Enter(i),
                            );
                        }
                        jy += p(21);
                    }
                }
                1 => {
                    rrect(c, cx, by, bw1, bh1, p(8), GREENBG);
                    g.center(c, Face::Bold, cx, by + p(6), bw1, p(16), b_title, 12, LCDTX);
                    for (q, s) in b_lines.into_iter().enumerate() {
                        g.text(
                            c,
                            Face::Regular,
                            cx + pad,
                            by + p(6 + 16 + 2) + q as u32 * p(17),
                            p(17),
                            s,
                            11,
                            LCDTX,
                            bw1.saturating_sub(2 * pad),
                        );
                    }
                }
                _ => {
                    let (title, subs) = match k {
                        2 => (c_title, &mixer_subs),
                        3 => (d_title, &fx_subs),
                        4 => (e_title, &master_subs),
                        _ => (f_title, &spk_subs),
                    };
                    let focus = k == 2 && sel_row == Some(Row::MidiMixer);
                    if k == 5 {
                        boxed(c, cx, by, bw1, bh1, p(8), t, OK, DARK);
                    } else {
                        if focus {
                            rrect(
                                c,
                                cx.saturating_sub(p(3)),
                                by.saturating_sub(p(3)),
                                bw1 + p(6),
                                bh1 + p(6),
                                p(10),
                                ACC,
                            );
                        }
                        rrect(c, cx, by, bw1, bh1, p(8), CHIP);
                    }
                    let col = if k == 5 { OK } else { TEXT };
                    g.center(c, Face::Regular, cx, by + p(8), bw1, p(17), title, 12, col);
                    let mut sy = by + p(8 + 17);
                    for s in subs.iter().filter(|s| !s.is_empty()) {
                        g.center(
                            c,
                            Face::Regular,
                            cx,
                            sy,
                            bw1,
                            p(15),
                            s,
                            11,
                            if k == 5 { OK } else { LBL },
                        );
                        sy += p(15);
                    }
                    if k == 2
                        && let Some(i) = at(Row::MidiMixer)
                    {
                        hits.add(cx, by, bw1, bh1, HitAct::Enter(i));
                    }
                    if k == 3 {
                        hits.add(cx, by, bw1, bh1, HitAct::Sub(1));
                    }
                }
            }
            cx += bw1;
            if k < 5 {
                arrow(c, cx, ry + row1 / 2, ar, false);
                cx += ar;
            }
        }
        // 아래 줄: USB MIDI 키보드 ◀━ MIDI IN 단자 ◀━ 설명
        if has_in {
            let r2y = ry + row1 + p(10);
            let in_sel = sel_row == Some(Row::MidiIn);
            let mut ix = fx + t + p(16);
            for (n, s) in [
                l3("USB MIDI 키보드", "USB MIDI keyboard", "USB MIDIキーボード"),
                l3("MIDI IN 단자", "MIDI IN jack", "MIDI IN端子"),
            ]
            .into_iter()
            .enumerate()
            {
                let w = g.width(Face::Regular, s, 12) + p(24);
                if n == 1 && in_sel {
                    rrect(
                        c,
                        ix.saturating_sub(p(3)),
                        r2y.saturating_sub(p(3)),
                        w + p(6),
                        p(34),
                        p(10),
                        ACC,
                    );
                }
                rrect(c, ix, r2y, w, p(28), p(8), CHIP);
                g.center(c, Face::Regular, ix, r2y, w, p(28), s, 12, MUTED);
                ix += w;
                arrow(c, ix, r2y + p(14), ar.min(p(28)), true);
                ix += ar.min(p(28));
            }
            g.text(
                c,
                Face::Regular,
                ix,
                r2y,
                p(28),
                l3(
                    "건반을 치면 MSX 프로그램이 받습니다",
                    "Play keys and the MSX program receives them",
                    "鍵盤を弾くとMSXプログラムが受け取ります",
                ),
                12,
                MUTED,
                (fx + fw).saturating_sub(ix + p(16)),
            );
        }
        total
    }

    /// 랙 장비 한 줄 (시안): 번호 · LCD · 롬·파일 칸 · 받는 채널 칸 · 소리·좌우 손잡이 · 레벨 · 상태 · 시험음/빼기
    #[allow(clippy::too_many_arguments)]
    fn midi_unit(
        &mut self,
        g: G,
        c: &mut Canvas<'_>,
        hits: &mut Hits,
        x: &Ctx<'_>,
        (ux, uy, uw, uh): (u32, u32, u32, u32),
        a: usize,
        di: usize,
        bottom: u32,
    ) {
        let p = |v| g.p(v);
        let t = g.t();
        let l3 = super::l3;
        let kind = x.p.midi_devs[di];
        let opt = x.p.midi_opt[di];
        let mute = x.p.midi_mute >> di & 1 != 0;
        let sel_row = x.rs.get(self.sel).copied();
        let d = di as u8;
        let focus = matches!(sel_row, Some(Row::MidiDev(i) | Row::MidiRom(i) | Row::MidiCh(i) | Row::MidiJack(i) | Row::MidiTest(i)) if i == d);
        let row_of = |r: Row| x.pos(r).map(|i| i as u8);
        let dev_row = a as u8;
        // 틀: 고른 장비는 파란 2점 테두리
        boxed(
            c,
            ux,
            uy,
            uw,
            uh,
            p(8),
            if focus { p(2).max(1) } else { t },
            if focus { BTNBLUE } else { RACKLINE },
            RACK,
        );
        hits.add(ux, uy, uw, uh, HitAct::Hover(dev_row));
        for ex in [ux, ux + uw - p(22)] {
            rrect(c, ex + t, uy + t, p(22) - t, uh - 2 * t, p(6), EAR);
            let half = if ex == ux { ex + p(11) } else { ex };
            rect(c, half, uy + t, p(11), uh - 2 * t, EAR);
        }
        for (sx, sy) in [
            (ux + p(6), uy + p(10)),
            (ux + p(6), uy + uh - p(20)),
            (ux + uw - p(16), uy + p(10)),
            (ux + uw - p(16), uy + uh - p(20)),
        ] {
            boxed(c, sx, sy, p(10), p(10), p(5), t, RACKLINE, SCREW);
        }
        let mid = uy + uh / 2;
        let mut cx = ux + p(34);
        // 번호
        boxed(c, cx, mid - p(13), p(26), p(26), p(13), t, BTNBLUE, BADGE);
        let num = [b'1' + d];
        g.center(
            c,
            Face::Regular,
            cx,
            mid - p(13),
            p(26),
            p(26),
            core::str::from_utf8(&num).unwrap_or(""),
            13,
            BTNBLUE,
        );
        cx += p(26 + 10);
        // LCD
        let name = match kind {
            MDK_MT32 => "Roland MT-32",
            MDK_GS => "Roland SC-55",
            MDK_USB => tr(S::MtNameUsb),
            MDK_FILE => tr(S::MtNameFile),
            _ => tr(S::MtNameGm),
        };
        let sub = match kind {
            MDK_MT32 => tr(if opt != 0 { S::MtSubCm32 } else { S::MtSubReal }),
            MDK_GM => tr(if opt != 0 { S::MtSubFm } else { S::MtSubSf }),
            MDK_GS => tr(if opt != 0 { S::MtSubGssf } else { S::MtSubReal }),
            MDK_USB => tr(S::MtSubExt),
            _ => tr(S::MtSubRec),
        };
        rrect(c, cx, mid - p(34), p(140), p(68), p(6), GREENBG);
        g.text(
            c,
            Face::Bold,
            cx + p(9),
            mid - p(34) + p(10),
            p(20),
            name,
            14,
            if mute { FAINT } else { LCDTX },
            p(122),
        );
        g.text(
            c,
            Face::Regular,
            cx + p(9),
            mid - p(34) + p(33),
            p(16),
            sub,
            11,
            if mute { FAINT } else { LCDSUB },
            p(122),
        );
        cx += p(140 + 10);
        // 롬·파일 칸 (캡션 위, 칸 아래)
        let cap = match kind {
            MDK_MT32 => S::MtCapMt32,
            MDK_GM if opt != 0 => S::MtCapEngine,
            MDK_GM => S::MtCapSf,
            MDK_GS if opt != 0 => S::MtCapGssf,
            MDK_GS => S::MtCapSc55,
            MDK_USB => S::MtCapDevice,
            _ => S::MtCapSave,
        };
        let rom = x.p.midi_rom[di].as_str();
        let (text, dim) = match kind {
            MDK_USB => (tr(S::MtUsbName), x.p.midi_lv[di] != Level::Ok),
            MDK_FILE => ("MIDI_nnn.mid", false),
            _ => (
                rom,
                rom == tr(S::PrRomSfNoneShort) || rom == tr(S::PrRomGsSame),
            ),
        };
        let fy = mid - p(51) / 2;
        let field =
            |c: &mut Canvas<'_>, fx: u32, fw: u32, cap: &str, text: &str, dim: bool, ring: bool| {
                g.text(c, Face::Regular, fx, fy, p(14), cap, 11, LBL, fw);
                let by = fy + p(17);
                boxed(
                    c,
                    fx,
                    by,
                    fw,
                    p(34),
                    p(6),
                    if ring { p(2).max(1) } else { t },
                    if ring { ACC } else { FIELDLINE },
                    FIELDBG,
                );
                g.text(
                    c,
                    Face::Regular,
                    fx + p(10),
                    by,
                    p(34),
                    text,
                    12,
                    if dim { MUTED } else { TEXT },
                    fw.saturating_sub(p(40)),
                );
                icon(
                    c,
                    (fx + fw).saturating_sub(p(22)),
                    by + p(10),
                    p(14),
                    &I_DOWN,
                    LBL,
                );
            };
        // 그 밖(남는 폭)은 롬 칸이 받음: 오른쪽 줄 폭 = 채널 112 + 손잡이 70+10+70 + 레벨 44 + 상태 78 + 버튼 + 간격 5×10
        let t_test = tr(S::MtBtnTest);
        let t_del = tr(S::MtBtnDel);
        let btw = g
            .width(Face::Regular, t_test, 12)
            .max(g.width(Face::Regular, t_del, 12))
            + p(24 + 2);
        let right_end = ux + uw - p(34);
        let tail = p(112 + 10 + 70 + 10 + 70 + 10 + 44 + 10 + 78 + 10) + btw;
        let rom_w = (right_end.saturating_sub(tail + cx))
            .min(p(190 + 40))
            .max(p(80));
        let rom_ring = matches!(sel_row, Some(Row::MidiRom(i)) if i == d);
        field(c, cx, rom_w, tr(cap), text, dim, rom_ring);
        if let Some(i) = row_of(Row::MidiRom(d)) {
            hits.add(cx, fy + p(17), rom_w, p(34), HitAct::Enter(i));
        }
        if self
            .pick
            .as_ref()
            .is_some_and(|pk| pk.at == PickAt::Rom && pk.dev == di)
        {
            self.dd_at = Some((cx, fy + p(17 + 34), rom_w.max(p(300)).min(p(460)), bottom));
        }
        cx += rom_w + p(10);
        // 받는 채널 칸 (단자가 둘 이상이면 캡션 뒤에 단자도)
        let mut chv = Buf::new();
        if x.p.midi_rx[di] == 0xFFFF {
            let _ = core::fmt::Write::write_str(&mut chv, tr(S::MtChAll));
        } else {
            let _ = Self::chan_text(x.p.midi_rx[di], &mut chv);
        }
        let mut capb = Buf::new();
        let _ = core::fmt::Write::write_str(&mut capb, tr(S::MtChCap));
        if x.p.midi_jacks.count_ones() >= 2 && x.p.midi_port[di] != MDP_ANY {
            // 한 단자에만 꽂았을 때만 캡션 뒤에 단자 (모든 단자는 시안 그대로 "받는 채널")
            let _ = core::fmt::Write::write_fmt(
                &mut capb,
                format_args!(" · {}", Self::jack_name(x.p.midi_port[di])),
            );
        }
        let ch_ring = matches!(sel_row, Some(Row::MidiCh(i) | Row::MidiJack(i)) if i == d);
        field(c, cx, p(112), capb.as_str(), chv.as_str(), false, ch_ring);
        if let Some(i) = row_of(Row::MidiJack(d)) {
            hits.add(cx, fy + p(17), p(112), p(34), HitAct::Hover(i)); // 단자 고르기도 이 칸의 풀다운 안에 있음
        }
        if let Some(i) = row_of(Row::MidiCh(d)) {
            hits.add(cx, fy + p(17), p(112), p(34), HitAct::Chan { i, dev: d });
        }
        if self
            .pick
            .as_ref()
            .is_some_and(|pk| pk.at == PickAt::Chan && pk.dev == di)
        {
            let pw = p(380);
            self.dd_at = Some((cx, fy + p(17 + 34), pw, bottom));
        }
        cx += p(112 + 10);
        // 소리·좌우 손잡이
        let vol = x.p.midi_vol[di];
        let pan = x.p.midi_pan[di];
        let mut vv = Buf::new();
        let _ = lang::fill(&mut vv, tr(S::MtVolVal), format_args!("{vol}"));
        let mut pv = Buf::new();
        if pan == 0 {
            let _ = core::fmt::Write::write_str(&mut pv, tr(S::MtPanCenter));
        } else {
            let _ = core::fmt::Write::write_fmt(
                &mut pv,
                format_args!("{} {}", if pan < 0 { 'L' } else { 'R' }, pan.unsigned_abs()),
            );
        }
        let ky = mid - p(35);
        for (n, (cap, val, deg)) in [
            (
                l3("소리", "Vol", "音量"),
                vv.as_str(),
                -135 + i32::from(vol.min(100)) * 270 / 100,
            ),
            (
                l3("좌우", "L/R", "左右"),
                pv.as_str(),
                i32::from(pan) * 135 / 100,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let kx = cx + n as u32 * p(80);
            let krow = if n == 1 {
                Row::MidiPan(d)
            } else {
                Row::MidiVol(d)
            };
            if sel_row == Some(krow) {
                rrect(c, kx, ky - p(2), p(70), p(74), p(8), SEL); // 고른 손잡이: ←/→ 로 조정
            }
            g.center(c, Face::Regular, kx, ky, p(70), p(14), cap, 11, LBL);
            let (kcx, kcy) = (kx + p(35), ky + p(17) + p(18));
            boxed(
                c,
                kcx - p(18),
                kcy - p(18),
                p(36),
                p(36),
                p(18),
                t,
                RACKLINE,
                KNOB,
            );
            rrect(c, kcx - p(12), kcy - p(12), p(24), p(24), p(12), KNOBIN);
            let (sn, cs) = (sin_pm(deg), sin_pm(90 - deg));
            let kr = p(15);
            let dot = p(2).max(2);
            for s in 0..=15u32 {
                let r = (s * kr / 15) as i32;
                let (dx, dy) = (r * sn / 1000, r * cs / 1000);
                rect(
                    c,
                    (kcx as i32 + dx) as u32 - dot / 2,
                    (kcy as i32 - dy) as u32 - dot / 2,
                    dot,
                    dot,
                    TEXT,
                );
            }
            g.center(
                c,
                Face::Regular,
                kx,
                ky + p(17 + 36 + 3),
                p(70),
                p(14),
                val,
                11,
                if mute && n == 0 { FAINT } else { TEXT },
            );
            hits.add(
                kx,
                ky,
                p(70),
                p(70),
                HitAct::Knob {
                    i: row_of(krow).unwrap_or(dev_row),
                    dev: d,
                    pan: n == 1,
                    x: kx,
                    w: p(70),
                },
            );
        }
        cx += p(70 + 10 + 70 + 10);
        // 레벨
        let fl = if mute {
            0
        } else {
            u32::from(x.p.midi_lvl[di]).min(16384)
        };
        for (q, hb) in [8u32, 14, 20, 24, 12, 6].into_iter().enumerate() {
            let mut hh = p(hb) * fl / 16384;
            let mut col = OK;
            if hh < p(4) {
                hh = p(if hb > 12 { 6 } else { 4 });
                col = LINE;
            } else if q == 3 && fl > 14000 {
                col = ACC;
            }
            rect(
                c,
                cx + q as u32 * p(7),
                (mid + p(14)).saturating_sub(hh),
                p(5),
                hh,
                col,
            );
        }
        cx += p(44 + 10);
        // 상태
        let lc = match x.p.midi_lv[di] {
            Level::Ok => OK,
            Level::Faint if mute => FAINT,
            Level::Faint => MUTED,
            Level::Warn => WARNTXT,
            Level::Bad => BADTXT,
        };
        boxed(
            c,
            cx + p(32),
            mid - p(18),
            p(14),
            p(14),
            p(7),
            t,
            RACKLINE,
            lc,
        );
        g.center(
            c,
            Face::Regular,
            cx,
            mid - p(1),
            p(78),
            p(16),
            x.p.midi_stat[di].as_str(),
            11,
            lc,
        );
        cx += p(78 + 10);
        // 시험음 · 빼기
        let can_test = kind != MDK_USB && kind != MDK_FILE;
        let test_sel = sel_row == Some(Row::MidiTest(d));
        for (n, s) in [t_test, t_del].into_iter().enumerate() {
            let by = mid - p(31) + n as u32 * p(34);
            let hot = n == 0 && test_sel;
            boxed(
                c,
                cx,
                by,
                btw,
                p(28),
                p(6),
                if hot { p(2).max(1) } else { t },
                if hot { ACC } else { RACKLINE },
                EAR,
            );
            g.center(
                c,
                Face::Regular,
                cx,
                by,
                btw,
                p(28),
                s,
                12,
                if n == 0 && !can_test { FAINT } else { TEXT },
            );
            if n == 0 {
                if can_test && let Some(i) = row_of(Row::MidiTest(d)) {
                    hits.add(cx, by, btw, p(28), HitAct::Enter(i));
                }
            } else {
                hits.add(cx, by, btw, p(28), HitAct::Enter(dev_row));
            }
        }
    }
}

/// 각도(도, 위쪽 0 · 시계 방향)의 사인을 천분율로 (정수 근사). 손잡이 바늘용
fn sin_pm(deg: i32) -> i32 {
    let mut a = deg.rem_euclid(360);
    if a > 180 {
        a -= 360;
    }
    let d = a.abs();
    let v = 4000 * d * (180 - d) / (40500 - d * (180 - d));
    if a < 0 { -v } else { v }
}

/// 점선 테두리 (빈 자리)
fn dashed(g: G, c: &mut Canvas<'_>, (x, y, w, h): (u32, u32, u32, u32), color: [u8; 3]) {
    let p = |v| g.p(v);
    let (t, step) = (g.t(), p(10).max(2));
    let mut dx = p(10);
    while dx + p(10) < w {
        rect(c, x + dx, y, step / 2 + 1, t, color);
        rect(c, x + dx, y + h - t, step / 2 + 1, t, color);
        dx += step;
    }
    let mut dy = p(10);
    while dy + p(10) < h {
        rect(c, x, y + dy, t, step / 2 + 1, color);
        rect(c, x + w - t, y + dy, t, step / 2 + 1, color);
        dy += step;
    }
}

/// 풀다운 — 시안 `SubMenus` 목록(안 여백 6, 줄 31, 고른 줄 호박색). MT-32 롬 묶음은 두 줄. 보이는 줄은 10 (두 줄 항목은 6)
fn new_dropdown(
    g: G,
    c: &mut Canvas<'_>,
    pk: &mut Pick,
    (x0, y0, w0, bottom): (u32, u32, u32, u32),
) {
    let p = |v| g.p(v);
    let t = g.t();
    let w = w0.min(c.w.saturating_sub(p(8))).max(1);
    let x = if x0 + w > c.w { c.w - w } else { x0 };
    let two = pk.items[..pk.n].iter().any(|i| i.act == PickAct::MtSet);
    let rh = p(if two { 48 } else { 31 }).max(1);
    let vis = pk.n.clamp(1, if two { 6 } else { 10 });
    if pk.sel < pk.top {
        pk.top = pk.sel;
    }
    if pk.sel >= pk.top + vis {
        pk.top = pk.sel + 1 - vis;
    }
    let h = vis as u32 * rh + p(12) + 2 * t;
    let lim = bottom + p(40);
    let mut y = y0 + p(6);
    if y + h > lim && lim > h {
        y = lim - h;
    }
    rrect(c, x + p(3), y + p(8), w, h, p(12), SHADOW);
    boxed(c, x, y, w, h, p(12), t, LINE, CARD);
    let (rx, ry0) = (x + t + p(6), y + t + p(6));
    let rw = w.saturating_sub(2 * (t + p(6)) + if pk.n > vis { p(10) } else { 0 });
    pk.geo = (rx, ry0, rw, rh, vis);
    for r in 0..vis {
        let it = pk.top + r;
        if it >= pk.n {
            break;
        }
        let ry = ry0 + r as u32 * rh;
        let item = &pk.items[it];
        let on = it == pk.sel;
        if on {
            rrect(c, rx, ry, rw, rh, p(9), ACC);
        }
        let raw = item.label.as_str();
        let (dimmed, name) = match raw.strip_prefix("- ") {
            Some(s) => (true, s),
            None => (false, raw),
        };
        let color = if on {
            ON_ACC
        } else if dimmed || !item.ok || item.block != 0 || item.act == PickAct::Info {
            // block = 이 PC 의 코어로 못 돌리는 음원 (midiguard)
            FAINT
        } else {
            TEXT
        };
        let face = if on { Face::Semi } else { Face::Regular };
        let tx = rx + p(12);
        let tw = rw.saturating_sub(p(40));
        if two && item.act == PickAct::MtSet && !item.a.as_str().is_empty() {
            let mut sub = Buf::new();
            {
                use core::fmt::Write;
                let _ = write!(sub, "{}", item.a.as_str());
                if !item.b.as_str().is_empty() {
                    let _ = write!(sub, "  +  {}", item.b.as_str());
                }
            }
            g.text(c, face, tx, ry + p(4), p(22), name, 14, color, tw);
            g.text(
                c,
                Face::Regular,
                tx,
                ry + p(26),
                p(18),
                sub.as_str(),
                11,
                if on { ON_ACC } else { MUTED },
                tw,
            );
        } else {
            g.text(c, face, tx, ry, rh, name, 14, color, tw);
        }
        // 지금 고른 것 표시
        if item.cur {
            rrect(
                c,
                (rx + rw).saturating_sub(p(18)),
                ry + rh.saturating_sub(p(6)) / 2,
                p(6),
                p(6),
                p(3),
                if on { ON_ACC } else { ACC },
            );
        }
    }
    crate::browse_ui::bar(
        c,
        g.k,
        x + w - p(11),
        ry0,
        vis as u32 * rh,
        pk.top,
        vis,
        pk.n,
    );
}

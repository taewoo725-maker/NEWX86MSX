// made in Kim.T.W. 수정일 : 2026-12-03
//! 언어 · 글꼴 창 (9.0.23 `fe_langwin.inc`, 창 20): 언어를 한 줄에 3칸씩, 한국어 칸에만 글꼴 풀다운(내장 점글꼴 + USB `fonts` 폴더의 `.x8f`).
//! 고른 글꼴은 모든 언어가 따른다. 아랍어 칸은 오른쪽→왼쪽 쓰기가 아직 없어 두지 않았다.
//! 글꼴 파일 목록·읽기와 설정 저장은 부르는 쪽(셸).

use crate::font::Font;
use crate::lang;
use crate::overlay::Canvas;
use crate::status::col;
use crate::toolwin::{
    K_DOWN, K_END, K_ENTER, K_ESC, K_HOME, K_LEFT, K_RIGHT, K_UP, Ptr, Txt,
};
use crate::ui::{CHIP, R, ROWSEL, TRACK, Ui};

/// 칸 (표시 글, 이름) — 차례 = 9.0.23 언어 번호
const CELLS: [(&str, &str); lang::LANGS] = [
    ("KO", "한국어"),
    ("EN", "English"),
    ("JA", "日本語"),
    ("DE", "Deutsch"),
    ("FR", "Français"),
    ("ES", "Español"),
    ("SV", "Svenska"),
    ("RU", "Русский"),
    ("PT", "Português"),
    ("ET", "Eesti"),
];

/// 글꼴 파일 수 한도 (9.0.23 `lg_fn[12]`)
pub const FONTS_MAX: usize = 12;
const K_KPENTER: u8 = 0x9C;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LangEvent {
    Stay,
    Close,
    /// 언어를 고름
    Lang(u8),
    /// 글꼴을 고름 (0 = 내장, n = [`LangWin::font`] 의 n 번)
    Font(usize),
}

pub struct LangWin {
    fonts: [Txt<64>; FONTS_MAX],
    n: usize,
    sel: usize,
    /// 글꼴 풀다운이 열려 있으면 고른 줄
    dd: Option<usize>,
    /// 지금 글꼴 (0 = 내장)
    cur_font: usize,
    cells: [R; lang::LANGS],
    font_box: R,
    dd_box: R,
    dd_row: u32,
}

fn tri(ko: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match lang::get() {
        0 => ko,
        2 => ja,
        _ => en,
    }
}

/// 글꼴 파일의 화면 이름 (9.0.23 `lg_fname`)
fn font_label(f: &str) -> &str {
    match f {
        "" => tri("내장 점글꼴", "Built-in pixel", "内蔵ドット"),
        "NotoSansKR.x8f" => "Noto Sans",
        "GothicKR.x8f" => tri("고딕", "Gothic", "ゴシック"),
        "HappyKR.x8f" => tri("해피니스 산스", "Happiness Sans", "ハピネスサンス"),
        _ => f,
    }
}

fn hit(r: R, x: i32, y: i32) -> bool {
    let (x, y) = (x.max(0) as u32, y.max(0) as u32);
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

impl Default for LangWin {
    fn default() -> Self {
        Self::new()
    }
}

impl LangWin {
    pub fn new() -> Self {
        Self {
            fonts: [Txt::new(); FONTS_MAX],
            n: 0,
            sel: usize::from(lang::get()).min(lang::LANGS - 1),
            dd: None,
            cur_font: 0,
            cells: [R::default(); lang::LANGS],
            font_box: R::default(),
            dd_box: R::default(),
            dd_row: 0,
        }
    }

    /// `fonts` 폴더의 파일 하나를 넣는다 (`.x8f` 만, 9.0.23 차례: Noto Sans 먼저, 나머지는 이름순)
    pub fn add_font(&mut self, name: &str) {
        let b = name.as_bytes();
        if self.n >= FONTS_MAX
            || b.len() <= 4
            || b.len() >= 64
            || !b[b.len() - 4..].eq_ignore_ascii_case(b".x8f")
        {
            return;
        }
        let key = |s: &str| u8::from(s != "NotoSansKR.x8f");
        let mut i = self.n;
        while i > 0
            && (key(self.fonts[i - 1].as_str()), self.fonts[i - 1].as_str()) > (key(name), name)
        {
            self.fonts[i] = self.fonts[i - 1];
            i -= 1;
        }
        self.fonts[i] = Txt::from(name);
        self.n += 1;
    }

    /// 지금 설정의 글꼴 파일 이름 (내장이면 `None`)
    pub fn set_current(&mut self, name: Option<&str>) {
        self.cur_font = name
            .and_then(|n| self.fonts[..self.n].iter().position(|f| f.as_str() == n))
            .map_or(0, |i| i + 1);
    }

    /// 글꼴 `i` 의 파일 이름 (0 = 내장 → 빈 글)
    pub fn font(&self, i: usize) -> &str {
        if i == 0 {
            ""
        } else {
            self.fonts[..self.n].get(i - 1).map_or("", Txt::as_str)
        }
    }

    fn open_dd(&mut self) {
        self.dd = Some(self.cur_font);
    }

    fn pick_font(&mut self, i: usize) -> LangEvent {
        self.cur_font = i.min(self.n);
        self.dd = None;
        LangEvent::Font(self.cur_font)
    }

    /// 키 (세트 1)
    pub fn key(&mut self, code: u8) -> LangEvent {
        if let Some(d) = self.dd {
            match code {
                K_ESC => self.dd = None,
                K_UP => self.dd = Some(d.saturating_sub(1)),
                K_DOWN => self.dd = Some((d + 1).min(self.n)),
                K_HOME => self.dd = Some(0),
                K_END => self.dd = Some(self.n),
                K_ENTER | K_KPENTER => return self.pick_font(d),
                _ => {}
            }
            return LangEvent::Stay;
        }
        let last = lang::LANGS - 1;
        match code {
            K_ESC => return LangEvent::Close,
            K_LEFT => self.sel = self.sel.saturating_sub(1),
            K_RIGHT => self.sel = (self.sel + 1).min(last),
            K_UP if self.sel >= 3 => self.sel -= 3,
            K_DOWN => self.sel = (self.sel + 3).min(last),
            K_HOME => self.sel = 0,
            K_END => self.sel = last,
            K_ENTER | K_KPENTER => {
                if self.sel == 0 && lang::get() == 0 {
                    self.open_dd();
                } else {
                    return LangEvent::Lang(self.sel as u8);
                }
            }
            _ => {}
        }
        LangEvent::Stay
    }

    /// 마우스: 가리키면 고름, 누르면 Enter (글꼴 칸은 풀다운), 오른쪽 단추 = Esc
    pub fn mouse(&mut self, p: &Ptr) -> LangEvent {
        if p.press & 2 != 0 {
            return self.key(K_ESC);
        }
        let press = p.press & 1 != 0;
        if let Some(d) = self.dd {
            if hit(self.dd_box, p.x, p.y) && self.dd_row > 0 {
                let k = (((p.y.max(0) as u32).saturating_sub(self.dd_box.y) / self.dd_row)
                    as usize)
                    .min(self.n);
                if press {
                    return self.pick_font(k);
                }
                if p.moved {
                    self.dd = Some(k);
                }
            } else if press {
                self.dd = None;
            } else {
                self.dd = Some(d);
            }
            return LangEvent::Stay;
        }
        if press && hit(self.font_box, p.x, p.y) {
            self.sel = 0;
            self.open_dd();
            return LangEvent::Stay;
        }
        if let Some(i) = (0..lang::LANGS).find(|&i| hit(self.cells[i], p.x, p.y)) {
            if p.moved || press {
                self.sel = i;
            }
            if press {
                return self.key(K_ENTER);
            }
        }
        LangEvent::Stay
    }

    /// 시안(Lang) 모양
    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let hints: &[(&str, &str)] = self.hints();
        let view = crate::browse_ui::LangView {
            title: tri("언어 · 글꼴", "Language · Font", "言語・フォント"),
            sub: tri(
                "화면에 쓰는 말과 글꼴",
                "Language and font",
                "画面の言語とフォント",
            ),
            cells: &CELLS,
            sel: self.dd.is_none().then_some(self.sel),
            cur: usize::from(lang::get()),
            font_title: tri("한국어 글꼴", "Korean font", "韓国語フォント"),
            font_note: tri(
                "새 글꼴은 fonts 폴더에 .x8f 로 넣으면 나타납니다 (자유 글꼴만)",
                "Put new .x8f files in the fonts folder (free fonts only)",
                "新しいフォントは fonts フォルダに .x8f で入れてください",
            ),
            font: font_label(self.font(self.cur_font)),
            font_on: self.dd.is_some() || self.sel == 0,
            list: self
                .dd
                .map(|d| (self.n + 1, d, self.cur_font, tri("현재", "current", "現在"))),
        };
        let g = crate::browse_ui::draw_lang(c, &view, hints, &|k| font_label(self.font(k)));
        let r = |(x, y, w, h): (u32, u32, u32, u32)| R { x, y, w, h };
        for (cell, v) in self.cells.iter_mut().zip(g.cells) {
            *cell = r(v);
        }
        self.font_box = r(g.font_box);
        (self.dd_box, self.dd_row) = (r(g.list), g.row_h);
    }

    /// 아래 키 줄
    fn hints(&self) -> &'static [(&'static str, &'static str)] {
        if self.dd.is_some() {
            match lang::get() {
                0 => &[("↑/↓", "고르기"), ("Enter", "적용"), ("Esc", "닫기")],
                2 => &[("↑/↓", "選択"), ("Enter", "適用"), ("Esc", "閉じる")],
                _ => &[("↑/↓", "choose"), ("Enter", "apply"), ("Esc", "close")],
            }
        } else {
            match lang::get() {
                0 => &[("←→↑↓", "고르기"), ("Enter", "언어·글꼴"), ("Esc", "닫기")],
                2 => &[("矢印", "選択"), ("Enter", "言語・フォント"), ("Esc", "閉じる")],
                _ => &[("Arrows", "choose"), ("Enter", "language / font"), ("Esc", "close")],
            }
        }
    }

    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return crate::browse_ui::card_rect(c);
        }
        let ui = Ui::new(f, sc);
        let s = sc;
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let b = ui.card(
            c,
            o.x,
            o.y,
            o.w,
            o.h,
            tri("언어 · 글꼴", "Language · Font", "言語・フォント"),
            tri(
                "화면에 쓰는 말과 글꼴",
                "Language and font",
                "画面の言語とフォント",
            ),
            "X86MSX",
        );
        let pad = 14 * s;
        let (x, w, y, gap, rh) = (
            b.x + pad,
            b.w.saturating_sub(2 * pad),
            b.y + 10 * s,
            8 * s,
            32 * s,
        );
        let cw = w.saturating_sub(2 * gap) / 3;
        let lh = ui.lh();
        for (i, (code, name)) in CELLS.iter().enumerate() {
            let (cx, ry) = (
                x + (i % 3) as u32 * (cw + gap),
                y + (i / 3) as u32 * (rh + gap),
            );
            let (sel, on) = (
                self.sel == i && self.dd.is_none(),
                usize::from(lang::get()) == i,
            );
            ui.rframe(
                c,
                cx,
                ry,
                cw,
                rh,
                9 * s,
                if sel {
                    col::ACC
                } else if on {
                    col::OK
                } else {
                    col::LINE
                },
                if sel { ROWSEL } else { col::CARD },
            );
            self.cells[i] = R {
                x: cx,
                y: ry,
                w: cw,
                h: rh,
            };
            let cs = rh - 10 * s;
            let chw = cs + 6 * s;
            let nx = cx + 8 * s + chw + 8 * s;
            ui.rrect(c, cx + 8 * s, ry + 5 * s, chw, cs, 6 * s, CHIP);
            ui.text(
                c,
                cx + 8 * s + chw.saturating_sub(ui.tw(code)) / 2,
                ui.ty(ry + 5 * s, cs),
                code,
                col::MUTED,
            );
            let nw = if i == 0 {
                ui.tw(name) + 6 * s
            } else {
                (cx + cw).saturating_sub(nx + 14 * s)
            };
            ui.text_fit(c, nx, ui.ty(ry, rh), name, col::TEXT, nw);
            if on && i != 0 {
                ui.rrect(
                    c,
                    cx + cw - 14 * s,
                    ry + rh / 2 - 3 * s,
                    6 * s,
                    6 * s,
                    3 * s,
                    col::OK,
                );
            }
            if i == 0 {
                let px = nx + nw + 8 * s;
                let pw = (cx + cw).saturating_sub(px + 6 * s);
                let (py, ph) = (ry + 5 * s, rh - 10 * s);
                self.font_box = R {
                    x: px,
                    y: py,
                    w: pw,
                    h: ph,
                };
                ui.rframe(
                    c,
                    px,
                    py,
                    pw,
                    ph,
                    6 * s,
                    if self.dd.is_some() {
                        col::ACC
                    } else {
                        col::LINE
                    },
                    TRACK,
                );
                ui.text_fit(
                    c,
                    px + 8 * s,
                    ui.ty(py, ph),
                    font_label(self.font(self.cur_font)),
                    col::TEXT,
                    pw.saturating_sub(30 * s),
                );
                ui.text(
                    c,
                    (px + pw).saturating_sub(18 * s),
                    ui.ty(py, ph),
                    "▼",
                    col::MUTED,
                );
            }
        }
        let note_y = y + lang::LANGS.div_ceil(3) as u32 * (rh + gap) + 2 * s;
        ui.text_fit(
            c,
            x + 4 * s,
            note_y,
            tri(
                "새 글꼴은 fonts 폴더에 .x8f 로 넣으면 나타납니다 (자유 글꼴만)",
                "Put new .x8f files in the fonts folder (free fonts only)",
                "新しいフォントは fonts フォルダに .x8f で入れてください",
            ),
            col::MUTED,
            w.saturating_sub(8 * s),
        );
        if let Some(d) = self.dd {
            let ih = lh + 8 * s;
            let n = self.n + 1;
            let (fx, ly) = (self.font_box.x, self.font_box.y + self.font_box.h + 3 * s);
            let fw = self.font_box.w.max(150 * s);
            ui.rframe(
                c,
                fx,
                ly,
                fw,
                n as u32 * ih + 6 * s,
                8 * s,
                col::ACC,
                col::CARD,
            );
            for k in 0..n {
                let iy = ly + 3 * s + k as u32 * ih;
                if k == d {
                    ui.rrect(c, fx + 3 * s, iy, fw - 6 * s, ih, 6 * s, ROWSEL);
                }
                ui.text_fit(
                    c,
                    fx + 10 * s,
                    ui.ty(iy, ih),
                    font_label(self.font(k)),
                    col::TEXT,
                    fw.saturating_sub(36 * s),
                );
                if k == self.cur_font {
                    ui.rrect(
                        c,
                        fx + fw - 16 * s,
                        iy + ih / 2 - 3 * s,
                        6 * s,
                        6 * s,
                        3 * s,
                        col::OK,
                    );
                }
            }
            self.dd_box = R {
                x: fx,
                y: ly + 3 * s,
                w: fw,
                h: n as u32 * ih,
            };
            self.dd_row = ih;
        }
        let hints = self.hints();
        ui.cmdbar(
            c,
            o.x + s,
            o.y + o.h - ui.cmdbar_h() - 2 * s,
            o.w - 2 * s,
            hints,
        );
        (0, 0, c.w, c.h)
    }
}


// made in Kim.T.W. 수정일 : 2026-12-04
//! 9.0.23 `kernel/fe_ui.inc` 의 공통 화면 부품 — 창 카드(머리 띠·제목·부제·칩)·명령 줄(키 칩)·탭 줄·구역 머리·스위치·막대·값 줄.
//! 모든 창이 같은 모양이 되도록 자리·크기·색을 9.0.23 숫자 그대로 쓴다(`S` = 배율 `sc`, `LH` = 글 한 줄 `f.height * sc`).
//! 뒤 버퍼(`Canvas`) 위에 직접 그리는 순수한 부분이라 호스트에서 시험한다.

use crate::font::Font;
use crate::overlay::{Canvas, fit};
use crate::status::{self, col};
use core::sync::atomic::{AtomicU32, Ordering};

/// MSX 화면이 놓인 가로 자리 (9.0.23 `x0`·`out_w`). 폭 0 = 아직 모름 → 화면 전체. 그리는 코어(메인) 하나만 쓴다
static PIC_X: AtomicU32 = AtomicU32::new(0);
static PIC_W: AtomicU32 = AtomicU32::new(0);

/// 화면 배치가 정해지거나 바뀔 때 부름 (`Screen::layout`)
pub fn set_picture(x0: u32, out_w: u32) {
    PIC_X.store(x0, Ordering::Relaxed);
    PIC_W.store(out_w, Ordering::Relaxed);
}

/// 창이 들어갈 가로 자리 `(x, 폭)`: MSX 화면 자리, 모르거나 화면을 벗어나면 전체
fn picture_span(screen_w: u32, x0: u32, out_w: u32) -> (u32, u32) {
    if out_w == 0 || x0.saturating_add(out_w) > screen_w {
        (0, screen_w)
    } else {
        (x0, out_w)
    }
}

/// 9.0.23 `ui_rgb` 16~31 (화면 디자인 공통색) 가운데 `status::col` 에 없는 것
pub const BACK: [u8; 3] = [11, 15, 23];
pub const ROWSEL: [u8; 3] = [36, 52, 84];
pub const ACC2: [u8; 3] = [42, 91, 191];
pub const CHIP: [u8; 3] = [42, 51, 70];
pub const FIELD: [u8; 3] = [15, 20, 32];
pub const WHITE: [u8; 3] = [255, 255, 255];
pub const TRACK: [u8; 3] = [11, 15, 25];

pub fn rgb(c: [u8; 3]) -> u32 {
    (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])
}

/// 누구나 아는 키 — 어느 창의 안내에도 적지 않는다 (키 동작은 그대로)
pub fn obvious_key(k: &str) -> bool {
    matches!(
        k,
        "Enter"
            | "Backspace"
            | "←/→"
            | "←→"
            | "Left/Right"
            | "←→↑↓"
            | "↑↓←→"
            | "Arrows"
            | "矢印"
    )
}

/// 글꼴과 배율을 묶어 들고 다니는 그리기 도구
#[derive(Clone, Copy)]
pub struct Ui<'f> {
    pub f: &'f Font,
    pub sc: u32,
}

/// 사각형
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct R {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl<'f> Ui<'f> {
    pub fn new(f: &'f Font, sc: u32) -> Self {
        Self { f, sc }
    }

    /// 글 한 줄 높이 (`LH`, 작은 글씨 `SLH` 와 같게 둠)
    pub fn lh(&self) -> u32 {
        self.f.height * self.sc
    }

    /// 글 폭 (배율 반영)
    pub fn tw(&self, s: &str) -> u32 {
        self.f.text_width(s) * self.sc
    }

    /// 글 그리기. 그린 폭
    pub fn text(&self, c: &mut Canvas<'_>, x: u32, y: u32, s: &str, color: [u8; 3]) -> u32 {
        c.text_s(self.f, x, y, s, rgb(color), None, self.sc)
    }

    /// 폭 `max`(실제 점) 안에 들어가게 잘라 그리기. 그린 폭
    pub fn text_fit(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        s: &str,
        color: [u8; 3],
        max: u32,
    ) -> u32 {
        let t = if max == 0 {
            s
        } else {
            fit(self.f, s, max / self.sc.max(1))
        };
        self.text(c, x, y, t, color)
    }

    /// 높이 `h` 칸 안에서 글이 세로 가운데 오는 y (`ui_ty`)
    pub fn ty(&self, y: u32, h: u32) -> u32 {
        y + h.saturating_sub(self.lh()) / 2
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rrect(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        r: u32,
        color: [u8; 3],
    ) {
        status::rrect(c, x, y, w, h, r, color);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rframe(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        r: u32,
        line: [u8; 3],
        fill: [u8; 3],
    ) {
        status::rframe(c, x, y, w, h, r, line, fill, self.sc);
    }

    pub fn fill(&self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        c.fill_rect(x, y, w, h, rgb(color));
    }

    /// 카드 머리 높이 (`ui_head_h`)
    pub fn head_h(&self) -> u32 {
        2 * self.lh() + 22 * self.sc
    }

    /// 화면 가득한 창 자리 (`card_rect`: 폭은 MSX 화면 폭, 바깥 여백 10 점)
    pub fn full_rect(&self, c: &Canvas<'_>) -> R {
        let m = 10 * self.sc;
        let (x0, pw) = picture_span(
            c.w,
            PIC_X.load(Ordering::Relaxed),
            PIC_W.load(Ordering::Relaxed),
        );
        let w = if pw > 2 * m { pw - 2 * m } else { pw };
        let h = if c.h > 2 * m + 6 * self.sc {
            c.h - 2 * m - 6 * self.sc
        } else {
            c.h
        };
        R {
            x: x0 + m,
            y: m,
            w,
            h,
        }
    }

    /// 창이 열린 동안 MSX 화면 자리를 바탕색으로 (`ui_backdrop`)
    pub fn backdrop(&self, c: &mut Canvas<'_>) {
        let (w, h) = (c.w, c.h);
        c.fill_rect(0, 0, w, h, rgb(BACK));
    }

    /// 카드 하나 (그림자·둥근 틀·머리 띠 + 네 색 줄 + 제목·부제·오른쪽 칩). 돌려줌 = 머리 아래 안쪽 자리 (`ui_card`)
    #[allow(clippy::too_many_arguments)]
    pub fn card(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        title: &str,
        sub: &str,
        chip: &str,
    ) -> R {
        let s = self.sc;
        let r = 8 * s;
        self.rrect(c, x + 4 * s, y + 6 * s, w, h, r, col::SHADOW);
        self.rframe(c, x, y, w, h, r, col::LINE, col::CARD);
        let hh = self.head_h();
        self.rrect(c, x + s, y + s, w.saturating_sub(2 * s), hh, r, col::HEAD);
        self.fill(
            c,
            x + s,
            y + hh - r + s,
            w.saturating_sub(2 * s),
            r,
            col::HEAD,
        );
        self.fill(c, x + s, y + hh + s, w.saturating_sub(2 * s), s, col::LINE);
        let band = [col::BAD, col::WARN, col::OK, col::ACC];
        let (bx, bh, by) = (x + 14 * s, hh.saturating_sub(24 * s), y + 12 * s + s);
        for (i, bc) in band.iter().enumerate() {
            self.fill(c, bx + i as u32 * 3 * s, by, 2 * s, bh, *bc);
        }
        let tx = bx + 18 * s;
        let mut cw = 0;
        if !chip.is_empty() {
            cw = (self.tw(chip) + 20 * s).min(w / 3);
            let ch = self.lh() + 8 * s;
            let cy = y + hh.saturating_sub(ch) / 2 + s;
            self.rrect(c, x + w - cw - 14 * s, cy, cw, ch, ch / 2, CHIP);
            self.text_fit(
                c,
                x + w - cw - 4 * s,
                self.ty(cy, ch),
                chip,
                col::TEXT,
                cw.saturating_sub(20 * s),
            );
        }
        let tmax = w.saturating_sub(tx - x + cw + 30 * s);
        // 제목은 두껍게 (9.0.23 은 굵은 글꼴): 한 점 옆에 한 번 더
        for b in 0..2 {
            self.text_fit(c, tx + b * s / 2, y + 10 * s, title, col::TEXT, tmax);
        }
        if !sub.is_empty() {
            self.text_fit(c, tx, y + 12 * s + self.lh() + 2 * s, sub, col::MUTED, tmax);
        }
        R {
            x: x + s,
            y: y + hh + 2 * s,
            w: w.saturating_sub(2 * s),
            h: h.saturating_sub(hh + 3 * s),
        }
    }

    /// 알림 카드 하나 (9.0.23 `draw_toasts`): 화면 아래 가운데에 그림자·둥근 틀·왼쪽 종류 색 띠·동그라미 아이콘("i")·글(두 줄까지)·남은 시간 막대.
    /// `left` = 남은 시간 비율 0~1000. 돌려줌 = 그린 사각형(그림자 포함)
    pub fn toast(&self, c: &mut Canvas<'_>, text: &str, left: u32) -> R {
        let (s, lh) = (self.sc, self.lh());
        let cw = (380 * s).min(c.w.saturating_sub(16 * s));
        let x = c.w.saturating_sub(cw) / 2;
        let tx = x + 14 * s + 22 * s + 10 * s;
        let tw = cw.saturating_sub(tx - x + 12 * s);
        // 두 줄까지 줄바꿈 (빈칸에서 끊음)
        let first = fit(self.f, text, tw / s.max(1));
        let first = if first.len() < text.len() {
            first.rfind(' ').map_or(first, |p| &first[..p])
        } else {
            first
        };
        let rest = text[first.len()..].trim_start();
        let lines = 1 + u32::from(!rest.is_empty());
        let h = 12 * s + lines * lh + 12 * s;
        let y = if c.h > h + 24 * s {
            c.h - h - 24 * s
        } else {
            8 * s
        };
        self.rrect(c, x + 3 * s, y + 4 * s, cw, h, 8 * s, col::SHADOW);
        self.rframe(c, x, y, cw, h, 8 * s, col::LINE, col::CARD);
        self.rrect(
            c,
            x,
            y + 6 * s,
            4 * s,
            h.saturating_sub(12 * s),
            2 * s,
            col::ACC,
        );
        let (isz, ix, iy) = (22 * s, x + 14 * s, y + 10 * s);
        self.rrect(c, ix, iy, isz, isz, isz / 2, col::ACC);
        let gw = self.tw("i");
        self.text(
            c,
            ix + isz.saturating_sub(gw) / 2,
            self.ty(iy, isz),
            "i",
            col::CARD,
        );
        self.text_fit(c, tx, y + 10 * s, first, col::TEXT, tw);
        if !rest.is_empty() {
            self.text_fit(c, tx, y + 10 * s + lh, rest, col::TEXT, tw);
        }
        let bw = cw.saturating_sub(16 * s) * left.min(1000) / 1000;
        if bw > 0 {
            self.fill(c, x + 8 * s, y + h - 5 * s, bw, 2 * s, col::ACC);
        }
        R {
            x,
            y,
            w: cw + 4 * s,
            h: h + 6 * s,
        }
    }

    /// 명령 줄 높이
    pub fn cmdbar_h(&self) -> u32 {
        self.lh() + 22 * self.sc
    }

    /// 키 칩: 둥근 상자 안 작은 글자. 그린 폭 (`ui_keychip`)
    pub fn keychip(&self, c: &mut Canvas<'_>, x: u32, y: u32, h: u32, key: &str, hot: bool) -> u32 {
        let s = self.sc;
        let w = self.tw(key) + 12 * s;
        self.rrect(c, x, y, w, h, 3 * s, if hot { ACC2 } else { CHIP });
        self.text(
            c,
            x + 6 * s,
            y + h.saturating_sub(self.lh()) / 2,
            key,
            if hot { WHITE } else { col::TEXT },
        );
        w
    }

    /// 명령 줄 (`ui_cmdbar`): `hints` = "키 설명" 조각들, 조각 사이는 두 칸 이상 띄움 또는 ", ". 첫 낱말이 키 칩, 나머지는 설명
    pub fn cmdbar(&self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, hints: &[(&str, &str)]) {
        let s = self.sc;
        let h = self.cmdbar_h();
        self.fill(c, x, y, w, s, col::LINE);
        let (ch, mut cx) = (self.lh() + 8 * s, x + 14 * s);
        let cy = y + h.saturating_sub(ch) / 2;
        let mut shown = [("", ""); 16];
        let mut ns = 0;
        for &h in hints.iter().filter(|h| !obvious_key(h.0)).take(shown.len()) {
            shown[ns] = h;
            ns += 1;
        }
        let hints = &shown[..ns];
        // 다 안 들어가면 항목 사이를 좁힘 (9.0.23 은 작은 글꼴이라 들어감 — 이 판은 글꼴이 커서)
        let need_of = |key: &str, desc: &str, gap: u32| {
            self.tw(key)
                + 12 * s
                + if desc.is_empty() {
                    0
                } else {
                    self.tw(desc) + 8 * s
                }
                + gap
        };
        let bare: u32 = hints.iter().map(|(k, d)| need_of(k, d, 0)).sum();
        let gap =
            (w.saturating_sub(22 * s + bare) / (hints.len() as u32).max(1)).clamp(4 * s, 18 * s);
        for (key, desc) in hints {
            let need = need_of(key, desc, gap);
            if cx + need > x + w.saturating_sub(8 * s) {
                break;
            }
            cx += self.keychip(c, cx, cy, ch, key, false);
            if !desc.is_empty() {
                cx += 6 * s;
                cx += self.text(c, cx, self.ty(cy, ch), desc, col::MUTED);
            }
            cx += gap;
        }
    }

    /// 탭 줄 높이
    pub fn tabs_h(&self) -> u32 {
        self.lh() + 18 * self.sc
    }

    /// 탭 줄 (`ui_tabs`): [번호] 이름 …, 고른 탭은 밝게 + 강조 밑줄. `focused` 면 고른 탭 바탕이 진함
    #[allow(clippy::too_many_arguments)]
    pub fn tabs(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        labels: &[&str],
        sel: usize,
        focused: bool,
    ) {
        let s = self.sc;
        let h = self.tabs_h();
        self.fill(c, x, y + h - s, w, s, col::LINE);
        let ch = self.lh() + 6 * s;
        let (pad, gap) = (20 * s, 6 * s);
        let mut tx = x + 14 * s;
        for (t, lab) in labels.iter().enumerate() {
            let mut nb = [0u8; 2];
            let num = match t {
                0..=8 => char::from(b'1' + t as u8),
                9 => '0',
                _ => '-',
            };
            let num = num.encode_utf8(&mut nb);
            let on = t == sel;
            let lw = self.tw(lab);
            let cw = self.tw(num) + 10 * s;
            let tw = cw + 8 * s + lw + pad;
            if tx + tw > x + w {
                break;
            }
            if on {
                self.rrect(
                    c,
                    tx,
                    y + 4 * s,
                    tw,
                    h - 6 * s,
                    5 * s,
                    if focused { ROWSEL } else { col::HEAD },
                );
            }
            let cyy = y + (h - ch) / 2;
            self.rrect(
                c,
                tx + pad / 2 - 2 * s,
                cyy,
                cw,
                ch,
                3 * s,
                if on { col::ACC } else { CHIP },
            );
            self.text(
                c,
                tx + pad / 2 + 3 * s,
                self.ty(cyy, ch),
                num,
                if on { WHITE } else { col::MUTED },
            );
            self.text_fit(
                c,
                tx + pad / 2 - 2 * s + cw + 8 * s,
                self.ty(y, h),
                lab,
                if on { col::TEXT } else { col::MUTED },
                lw + 4 * s,
            );
            if on {
                self.fill(c, tx + 6 * s, y + h - 3 * s, tw - 12 * s, 3 * s, col::ACC);
            }
            tx += tw + gap;
        }
    }

    /// [`Ui::tabs`] 가 그리는 탭마다의 `(x, 폭)` — 마우스 맞춤용 (번호는 숫자 한 글자 폭)
    pub fn tab_spans<'a>(
        &'a self,
        x: u32,
        labels: &'a [&'a str],
    ) -> impl Iterator<Item = (u32, u32)> + 'a {
        let s = self.sc;
        let mut tx = x + 14 * s;
        labels.iter().map(move |lab| {
            let tw = self.tw("0") + 10 * s + 8 * s + self.tw(lab) + 20 * s;
            let at = tx;
            tx += tw + 6 * s;
            (at, tw)
        })
    }

    /// 구역 머리 (`ui_section`): 강조색 작은 제목 + 가는 선. 높이
    pub fn section(&self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, label: &str) -> u32 {
        let s = self.sc;
        let tw = self.tw(label);
        self.text(c, x + 4 * s, y + 4 * s, label, col::ACC);
        if w > tw + 18 * s {
            self.fill(
                c,
                x + tw + 14 * s,
                y + 4 * s + self.lh() / 2,
                w - tw - 18 * s,
                s,
                col::LINE,
            );
        }
        self.lh() + 12 * s
    }

    /// 한 줄 높이 (`ui_row_h`)
    pub fn row_h(&self) -> u32 {
        self.lh() + 12 * self.sc
    }

    /// 스위치 (`ui_switch`)
    pub fn switch(&self, c: &mut Canvas<'_>, x: u32, y: u32, h: u32, on: bool, en: bool) {
        let s = self.sc;
        let (sh,) = (h * 3 / 5,);
        let (sw, sy) = (sh * 2, y + (h - sh) / 2);
        self.rrect(
            c,
            x,
            sy,
            sw,
            sh,
            sh / 2,
            if !en {
                col::LINE
            } else if on {
                col::ACC
            } else {
                col::FAINT
            },
        );
        let k = sh.saturating_sub(4 * s);
        self.rrect(
            c,
            if on { x + sw - k - 2 * s } else { x + 2 * s },
            sy + 2 * s,
            k,
            k,
            k / 2,
            if en { WHITE } else { col::MUTED },
        );
    }

    /// 값 줄: 이름(왼쪽)·값(`vx` 부터). `focused` = 고른 줄, `en` = 켜짐(꺼지면 흐림)
    #[allow(clippy::too_many_arguments)]
    pub fn row(
        &self,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        vx: u32,
        label: &str,
        value: &str,
        kind: Kind,
        focused: bool,
        en: bool,
    ) {
        self.row_of(
            self.row_h(),
            c,
            x,
            y,
            w,
            vx,
            label,
            value,
            kind,
            focused,
            en,
        );
    }

    /// [`Ui::row`] 를 줄 높이 `h` 로 (낮은 화면에서 줄을 줄일 때 — 9.0.23 `emu_layout` 8.0.235)
    #[allow(clippy::too_many_arguments)]
    pub fn row_of(
        &self,
        h: u32,
        c: &mut Canvas<'_>,
        x: u32,
        y: u32,
        w: u32,
        vx: u32,
        label: &str,
        value: &str,
        kind: Kind,
        focused: bool,
        en: bool,
    ) {
        let s = self.sc;
        if focused {
            self.rrect(c, x, y + s, w, h - 2 * s, 6 * s, ROWSEL);
            self.rrect(c, x, y + 4 * s, 4 * s, h - 8 * s, 2 * s, col::ACC);
        }
        if let Kind::Toggle(on) = kind {
            self.switch(c, x + 16 * s, y, h, on, en);
            let sw = (h * 3 / 5) * 2;
            self.text_fit(
                c,
                x + 16 * s + sw + 14 * s,
                self.ty(y, h),
                label,
                if en { col::TEXT } else { col::FAINT },
                w.saturating_sub(sw + 40 * s),
            );
            return;
        }
        let label = label.trim_end_matches([':', ' ']);
        self.text_fit(
            c,
            x + 18 * s,
            self.ty(y, h),
            label,
            if focused && en {
                col::TEXT
            } else if en {
                col::MUTED
            } else {
                col::FAINT
            },
            vx.saturating_sub(x + 26 * s),
        );
        let vw = (x + w).saturating_sub(vx + 14 * s);
        let ty = self.ty(y, h);
        match kind {
            Kind::Drop => {
                let vc = if en { col::ACC } else { col::FAINT };
                let (ch, cw) = (self.lh() + 6 * s, self.tw("Enter ▼") + 26 * s);
                let lim = if vw > cw + 20 * s {
                    vw - cw - 20 * s
                } else {
                    vw
                };
                self.text_fit(c, vx, ty, value, vc, lim);
                if focused && en && !value.is_empty() && x + w > cw + 8 * s {
                    self.keychip(c, x + w - cw, y + (h - ch) / 2, ch, "Enter ▼", false);
                }
            }
            Kind::Choice => {
                let vc = if en { col::TEXT } else { col::FAINT };
                let aw = self.tw("‹");
                if focused && en {
                    self.text(c, vx, ty, "‹", col::ACC);
                    let tw = self.text_fit(
                        c,
                        vx + aw + 8 * s,
                        ty,
                        value,
                        vc,
                        vw.saturating_sub(2 * aw + 24 * s),
                    );
                    self.text(c, vx + aw + 8 * s + tw + 8 * s, ty, "›", col::ACC);
                } else {
                    self.text_fit(c, vx + aw + 8 * s, ty, value, vc, vw);
                }
            }
            Kind::Slider(v) => {
                let (bw, by) = (vw * 55 / 100, y + h / 2 - 2 * s);
                let k = bw * v.min(1000) / 1000;
                self.rrect(c, vx, by, bw, 4 * s, 2 * s, col::LINE);
                if k > 0 {
                    self.rrect(
                        c,
                        vx,
                        by,
                        k,
                        4 * s,
                        2 * s,
                        if en { col::ACC } else { col::FAINT },
                    );
                }
                let kd = self.lh() * 2 / 3;
                self.rrect(
                    c,
                    vx + k.saturating_sub(kd / 2),
                    y + (h - kd) / 2,
                    kd,
                    kd,
                    kd / 2,
                    if focused { WHITE } else { col::TEXT },
                );
                self.text_fit(
                    c,
                    vx + bw + 16 * s,
                    ty,
                    value,
                    if en { col::TEXT } else { col::FAINT },
                    vw.saturating_sub(bw + 16 * s),
                );
            }
            Kind::Action => {
                let ch = self.lh() + 8 * s;
                let mut cx = vx;
                if !value.is_empty() {
                    cx += self.text_fit(
                        c,
                        vx,
                        ty,
                        value,
                        if en { col::TEXT } else { col::FAINT },
                        if vw > 90 * s { vw - 90 * s } else { vw },
                    ) + 12 * s;
                }
                if en {
                    self.keychip(c, cx, y + (h - ch) / 2, ch, "Enter ›", focused);
                }
            }
            Kind::Text | Kind::Toggle(_) => {
                self.text_fit(
                    c,
                    vx,
                    ty,
                    value,
                    if en { col::TEXT } else { col::FAINT },
                    vw,
                );
            }
        }
    }
}

/// 값의 모양 (9.0.23 `UV_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Choice,
    /// 켜짐/꺼짐
    Toggle(bool),
    /// 막대 0~1000
    Slider(u32),
    Action,
    Text,
    /// 값 ▾ (누르면 풀다운)
    Drop,
}

/// 도움말 글(", " 또는 "、" 로 나뉜 "키 설명" 조각들)을 키 칩 조각들로 나눈다. 키 이름이 아닌 조각(안내 문장)은 `notes` 로 모은다.
/// 돌려줌 = (칩 수). `keys`·`notes` 에 조각 슬라이스를 채운다.
pub fn split_hints<'a>(
    lines: &[&'a str],
    keys: &mut [(&'a str, &'a str)],
    notes: &mut [&'a str],
) -> (usize, usize) {
    let (mut nk, mut nn) = (0, 0);
    for line in lines {
        let mut rest = *line;
        while !rest.is_empty() {
            // 다음 조각의 첫 낱말이 키 이름인 쉼표에서 가름 (설명 안의 쉼표는 그대로)
            let mut cut = None;
            for (p, ch) in rest.char_indices() {
                let sep = ch == ',' || ch == '、' || (ch == ' ' && rest[p + 1..].starts_with(' '));
                if sep && is_key_start(rest[p..].trim_start_matches([',', '、', ' '])) {
                    cut = Some(p);
                    break;
                }
            }
            let (seg, tail) = match cut {
                Some(p) => (&rest[..p], rest[p..].trim_start_matches([',', '、', ' '])),
                None => (rest, ""),
            };
            rest = tail;
            let seg = seg.trim();
            if seg.is_empty() {
                continue;
            }
            let (k, d) = seg.split_once(' ').unwrap_or((seg, ""));
            if is_key(k) && nk < keys.len() {
                keys[nk] = (key_label(k), d.trim());
                nk += 1;
            } else if nn < notes.len() {
                notes[nn] = seg;
                nn += 1;
            }
        }
    }
    (nk, nn)
}

fn is_key_start(s: &str) -> bool {
    is_key(s.split(' ').next().unwrap_or(""))
}

/// 키 이름 낱말인가 (`Up/Down`·`Enter`·`Esc`·`F5`·`Ctrl+A` …)
fn is_key(k: &str) -> bool {
    const NAMES: [&str; 22] = [
        "Up/Down",
        "Left/Right",
        "Up",
        "Down",
        "Left",
        "Right",
        "Enter",
        "Esc",
        "Tab",
        "Space",
        "Ins",
        "Del",
        "Backspace",
        "PgUp/PgDn",
        "Home/End",
        "Home",
        "End",
        "PgUp",
        "PgDn",
        "Shift",
        "Ctrl",
        "Alt",
    ];
    let base = k.split('+').next().unwrap_or(k);
    NAMES.contains(&k)
        || NAMES.contains(&base) && k.contains('+')
        || (base.len() <= 3
            && base.starts_with('F')
            && base[1..].chars().all(|ch| ch.is_ascii_digit())
            && base.len() > 1)
        || k.starts_with("F1") && k.len() <= 3
        || (k.contains('+') && k.split('+').all(|p| !p.is_empty() && p.len() <= 8))
}

/// 칩에 쓸 키 글 (`Up/Down` → `↑/↓` — 9.0.23 명령 줄과 같은 화살표)
fn key_label(k: &str) -> &str {
    match k {
        "Up/Down" => "↑/↓",
        "Left/Right" => "←/→",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        _ => k,
    }
}


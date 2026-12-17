// made in Kim.T.W. 수정일 : 2026-12-03
//! 상태 불러오기 창 (9.0.23 `draw_state_list`·`state_list_key`): 화면 가득한 카드에 `States` 의 `.sta` 를 새것부터,
//! 줄마다 아이콘·파일 이름·날짜(오른쪽)와 아래에 기종 이름. 고르면 불러오고 Esc 면 앞 창으로.
//! 마우스(9.0.23 `hc_sel`): 가리키면 그 줄을 고름, 고른 줄을 누르면 불러오기, 오른쪽 단추 = Esc, 휠 = ↑/↓.

use crate::font::Font;
use crate::overlay::{Canvas, Key};
use crate::status::{self, col};
use crate::stfile::StList;
use crate::toolwin::Ptr;
use crate::ui::{ACC2, Ui, WHITE};

/// 창에 그릴 글
pub struct Texts<'a> {
    pub title: &'a str,
    pub none: &'a str,
    pub keys: &'a str,
}

/// 고른 줄·첫 줄
#[derive(Default)]
pub struct StPick {
    pub sel: usize,
    top: usize,
    /// 마지막으로 그린 줄 자리 `(x, 폭, 첫 줄 y, 줄 높이, 보이는 줄 수)` (마우스 맞춤용)
    geo: (u32, u32, u32, u32, usize),
}

/// 키의 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ev {
    None,
    /// 다시 그릴 것
    Moved,
    Load(usize),
    Back,
}

impl StPick {
    /// 9.0.23 `state_list_key`: ↑↓, PgUp/PgDn 10 줄, Enter 불러오기, Esc 뒤로
    pub fn key(&mut self, k: Key, n: usize) -> Ev {
        let before = self.sel;
        match k {
            Key::Esc => return Ev::Back,
            Key::Enter if n > 0 => return Ev::Load(self.sel),
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
            Key::PageUp => self.sel = self.sel.saturating_sub(10),
            Key::PageDown => self.sel = (self.sel + 10).min(n.saturating_sub(1)),
            _ => {}
        }
        if self.sel == before {
            Ev::None
        } else {
            Ev::Moved
        }
    }

    /// 마우스 한 번. `n` = 줄 수
    pub fn mouse(&mut self, p: &Ptr, n: usize) -> Ev {
        if p.press & 2 != 0 {
            return Ev::Back;
        }
        let before = self.sel;
        let (x, w, y0, rh, vis) = self.geo;
        let (px, py) = (p.x.max(0) as u32, p.y.max(0) as u32);
        if rh != 0 && px >= x && px < x + w && py >= y0 {
            let k = ((py - y0) / rh) as usize;
            let row = self.top + k;
            if k < vis && row < n && (p.moved || p.press & 1 != 0) {
                let was = self.sel == row;
                self.sel = row;
                if was && p.press & 1 != 0 {
                    return Ev::Load(row);
                }
            }
        }
        if p.wheel != 0 {
            let step = p.wheel.unsigned_abs().min(15) as usize;
            self.sel = if p.wheel > 0 {
                self.sel.saturating_sub(step)
            } else {
                (self.sel + step).min(n.saturating_sub(1))
            };
        }
        if self.sel == before {
            Ev::None
        } else {
            Ev::Moved
        }
    }

    /// 화면 가득 그린다. 그린 사각형 = 화면 전체
    pub fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        list: &StList,
        t: &Texts<'_>,
    ) -> (u32, u32, u32, u32) {
        let items = list.items();
        let n = items.len();
        let mut chip = [0u8; 12];
        let chip = states_chip(n, &mut chip);
        if crate::uifont::ready() {
            self.sel = self.sel.min(n.saturating_sub(1));
            let (geo, top) = crate::browse_ui::draw_states(
                c,
                t.title,
                t.none,
                t.keys,
                chip,
                n,
                self.sel,
                self.top,
                &|i, put| {
                    let e = &items[i];
                    let date = e.date_text();
                    let machine = if e.machine().is_empty() {
                        "-"
                    } else {
                        e.machine()
                    };
                    put(e.name(), machine, core::str::from_utf8(&date).unwrap_or(""));
                },
            );
            (self.geo, self.top) = (geo, top);
            return crate::browse_ui::card_rect(c);
        }
        let ui = Ui::new(f, sc);
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let b = ui.card(c, o.x, o.y, o.w, o.h, t.title, "States\\", chip);
        let (x, w) = (b.x + 14 * sc, b.w.saturating_sub(28 * sc));
        let lh = ui.lh();
        let rh = 2 * lh + 16 * sc;
        let y0 = b.y + 10 * sc;
        let cy = o.y + o.h - ui.cmdbar_h() - 2 * sc;
        let vis = (cy.saturating_sub(8 * sc + y0) / rh).max(1) as usize;
        self.sel = self.sel.min(n.saturating_sub(1));
        self.top = self.top.min(self.sel);
        if self.sel >= self.top + vis {
            self.top = self.sel + 1 - vis;
        }
        self.geo = (x, w.saturating_sub(10 * sc), y0, rh, vis);
        if n == 0 {
            ui.text_fit(
                c,
                x + 16 * sc,
                y0,
                t.none,
                col::MUTED,
                w.saturating_sub(32 * sc),
            );
        }
        for (r, e) in items.iter().enumerate().skip(self.top).take(vis) {
            let y = y0 + (r - self.top) as u32 * rh;
            let sel = r == self.sel;
            let back = if sel { ACC2 } else { col::HEAD };
            ui.rrect(
                c,
                x,
                y + 2 * sc,
                w.saturating_sub(10 * sc),
                rh - 4 * sc,
                6 * sc,
                back,
            );
            if sel {
                ui.rrect(c, x, y + 6 * sc, 3 * sc, rh - 12 * sc, sc, col::ACC);
            }
            status::draw_icon(
                c,
                x + 10 * sc,
                y + (rh - lh) / 2,
                lh,
                status::ic::STATE,
                col::TEXT,
                col::ACC,
                back,
            );
            let tx = x + 18 * sc + lh;
            let fg = if sel { WHITE } else { col::TEXT };
            let dim = if sel { WHITE } else { col::MUTED };
            ui.text_fit(c, tx, y + 8 * sc, e.name(), fg, w / 2);
            let date = e.date_text();
            let date = core::str::from_utf8(&date).unwrap_or("");
            let dw = ui.tw(date);
            ui.text(
                c,
                (x + w).saturating_sub(24 * sc + dw),
                y + 8 * sc,
                date,
                dim,
            );
            let machine = if e.machine().is_empty() {
                "-"
            } else {
                e.machine()
            };
            ui.text_fit(
                c,
                tx,
                y + 10 * sc + lh,
                machine,
                dim,
                w.saturating_sub(60 * sc),
            );
        }
        // 스크롤 막대
        if n > vis {
            let (h, bx) = (vis as u32 * rh, x + w - 5 * sc);
            ui.fill(c, bx, y0, 4 * sc, h, col::HEAD);
            let th = (h * vis as u32 / n as u32).max(8 * sc);
            ui.fill(
                c,
                bx,
                y0 + (h - th) * self.top as u32 / (n - vis).max(1) as u32,
                4 * sc,
                th,
                col::LINE,
            );
        }
        let mut keys = [("", ""); 12];
        let mut notes = [""; 4];
        let lines = [t.keys];
        let (nk, _) = crate::ui::split_hints(&lines, &mut keys, &mut notes);
        ui.cmdbar(c, o.x + sc, cy, o.w - 2 * sc, &keys[..nk]);
        (0, 0, c.w, c.h)
    }
}

/// 머리 오른쪽 칩 `N states`
fn states_chip(n: usize, out: &mut [u8; 12]) -> &str {
    let mut v = n.min(999);
    let mut d = [0u8; 3];
    let mut i = 3;
    loop {
        i -= 1;
        d[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    let k = 3 - i;
    out[..k].copy_from_slice(&d[i..]);
    out[k..k + 7].copy_from_slice(b" states");
    core::str::from_utf8(&out[..k + 7]).unwrap_or("")
}


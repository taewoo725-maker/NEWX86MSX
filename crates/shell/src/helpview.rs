// made in Kim.T.W. 수정일 : 2026-12-03
//! 도움말 창 (S2e-4) — 9.0.23 `fe_sys.inc` `draw_help`·`help_render`·`help_key`: 왼쪽 주제 목록, 오른쪽 본문.
//! 본문 꼴은 9.0.23 `help.h` 와 같다: `# ` 소제목, `- ` 글머리, 빈 줄 = 문단 사이, `[키]` = 키 칩, 낱말 단위 줄 바꿈(넘치는 낱말은 글자 단위).
//! 본문은 한국어·영어만(9.0.23 `help_text`: 한국어가 아니면 영어). 본문·주제 이름은 `lang_tab.rs`(`tools/lang/help.txt`).

use crate::font::Font;
use crate::lang::{self, S, tr};
use crate::overlay::{BORDER, Canvas, DIR_TEXT, Key, NOTE, SEL_BG, TEXT, TITLE_BG, fit};
use crate::ui::Ui;

/// 주제 수
pub fn topics() -> usize {
    lang::HELP_N
}

/// 주제 이름 (지금 언어)
pub fn topic_name(i: usize) -> &'static str {
    tr(lang::HELP_TOPIC[i % lang::HELP_N])
}

/// 주제 본문 (지금 언어 — 한국어가 아니면 영어, 9.0.23 과 같음)
pub fn topic_text(i: usize) -> &'static str {
    lang::HELP_TEXT[i % lang::HELP_N][usize::from(lang::get() != 0)]
}

/// 줄 종류
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Head,
    /// 글머리 첫 줄
    Bullet,
    /// 글머리 둘째 줄부터
    Cont,
    Blank,
}

/// 줄 바꾼 한 줄: 본문 안 바이트 범위 `[a, b)`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WLine {
    pub kind: Kind,
    pub a: u32,
    pub b: u32,
}

/// 글머리 들여쓰기 (배율 1 점)
pub(crate) const INDENT: u32 = 18;
/// 키 칩 좌우 여백 합
const CHIP_PAD: u32 = 8;

/// 낱말·칩 하나: (시작, 끝, 칩인가) — 칩이면 범위는 `[`·`]` 안
pub(crate) fn next_token(s: &str, mut i: usize) -> Option<(usize, usize, bool, usize)> {
    let b = s.as_bytes();
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if i >= b.len() {
        return None;
    }
    if b[i] == b'['
        && let Some(e) = s[i + 1..].find(']')
    {
        return Some((i + 1, i + 1 + e, true, i + 2 + e));
    }
    let mut e = i;
    while e < b.len() && b[e] != b' ' && !(b[e] == b'[' && e > i) {
        e += 1;
    }
    Some((i, e, false, e))
}

fn token_w(f: &Font, s: &str, chip: bool) -> u32 {
    f.text_width(s) + if chip { CHIP_PAD } else { 0 }
}

/// 본문 `s` 를 폭 `width`(배율 1 점)로 줄 바꿈해 `out` 에 담고 줄 수를 돌려준다(넘치면 거기까지).
pub fn wrap(f: &Font, s: &str, width: u32, out: &mut [WLine]) -> usize {
    wrap_with(&|t| f.text_width(t), INDENT, CHIP_PAD, s, width, out)
}

/// `max` 폭에 들어가는 앞부분 (글자 경계)
fn head<'a>(measure: &dyn Fn(&str) -> u32, s: &'a str, max: u32) -> &'a str {
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        let next = i + ch.len_utf8();
        if measure(&s[..next]) > max {
            break;
        }
        end = next;
    }
    &s[..end]
}

/// [`wrap`] 과 같되 글 폭 재는 법·글머리 들여쓰기·키 칩 여백을 받는다 (새 인터페이스 글꼴용)
pub fn wrap_with(
    measure: &dyn Fn(&str) -> u32,
    indent: u32,
    chip_pad: u32,
    s: &str,
    width: u32,
    out: &mut [WLine],
) -> usize {
    let mut n = 0;
    let mut push = |l: WLine, n: &mut usize| {
        if *n < out.len() {
            out[*n] = l;
            *n += 1;
        }
    };
    let space = measure(" ");
    let mut base = 0usize;
    for line in s.split('\n') {
        let start = base;
        base += line.len() + 1;
        if line.is_empty() {
            push(
                WLine {
                    kind: Kind::Blank,
                    a: start as u32,
                    b: start as u32,
                },
                &mut n,
            );
            continue;
        }
        if let Some(h) = line.strip_prefix("# ") {
            let a = start + 2;
            push(
                WLine {
                    kind: Kind::Head,
                    a: a as u32,
                    b: (a + h.len()) as u32,
                },
                &mut n,
            );
            continue;
        }
        let (body_off, mut kind, w) = match line.strip_prefix("- ") {
            Some(_) => (2, Kind::Bullet, width.saturating_sub(indent)),
            None => (0, Kind::Text, width),
        };
        let body = &line[body_off..];
        let mut i = 0usize;
        let mut ls: Option<usize> = None; // 지금 줄의 시작
        let mut le = 0usize;
        let mut x = 0u32;
        while let Some((ta, tb, chip, next)) = next_token(body, i) {
            let tw = measure(&body[ta..tb]) + if chip { chip_pad } else { 0 };
            let gap = if ls.is_some() { space } else { 0 };
            // 낱말 하나가 줄보다 넓으면 글자 단위로 자름
            if ls.is_none() && tw > w && !chip {
                let mut k = ta;
                while k < tb {
                    let part = head(measure, &body[k..tb], w.max(1));
                    let pl = if part.is_empty() {
                        body[k..tb].chars().next().map_or(1, char::len_utf8)
                    } else {
                        part.len()
                    };
                    push(
                        WLine {
                            kind,
                            a: (start + body_off + k) as u32,
                            b: (start + body_off + k + pl) as u32,
                        },
                        &mut n,
                    );
                    if kind == Kind::Bullet {
                        kind = Kind::Cont;
                    }
                    k += pl;
                }
                i = next;
                continue;
            }
            if ls.is_some() && x + gap + tw > w {
                push(
                    WLine {
                        kind,
                        a: (start + body_off + ls.unwrap_or(0)) as u32,
                        b: (start + body_off + le) as u32,
                    },
                    &mut n,
                );
                if kind == Kind::Bullet {
                    kind = Kind::Cont;
                }
                ls = None;
                x = 0;
            }
            let tstart = if chip { ta - 1 } else { ta };
            let tend = if chip { tb + 1 } else { tb };
            if ls.is_none() {
                ls = Some(tstart);
                x = tw;
            } else {
                x += space + tw;
            }
            le = tend;
            i = next;
        }
        if let Some(l0) = ls {
            push(
                WLine {
                    kind,
                    a: (start + body_off + l0) as u32,
                    b: (start + body_off + le) as u32,
                },
                &mut n,
            );
        }
    }
    n
}

/// 도움말 창 상태
pub struct HelpView {
    /// 화면별 설명 (윈도우+H, `scrhelp`)
    screen: bool,
    pub sel: usize,
    /// 본문 맨 위 줄
    pub scroll: usize,
    /// 지난번에 그린 본문 줄 수·보이는 줄 수 (넘기기 한도)
    total: usize,
    vis: usize,
}

impl Default for HelpView {
    fn default() -> Self {
        Self::new()
    }
}

impl HelpView {
    pub const fn new() -> Self {
        Self {
            screen: false,
            sel: 0,
            scroll: 0,
            total: 0,
            vis: 1,
        }
    }

    /// 화면별 설명, 처음에 `i` 번째
    pub const fn screen(i: usize) -> Self {
        let mut v = Self::new();
        (v.screen, v.sel) = (true, i);
        v
    }

    fn count(&self) -> usize {
        if self.screen { crate::scrhelp::count() } else { topics() }
    }

    fn name_of(&self) -> fn(usize) -> &'static str {
        if self.screen { crate::scrhelp::name } else { topic_name }
    }

    fn body(&self) -> &'static str {
        if self.screen { crate::scrhelp::text(self.sel) } else { topic_text(self.sel) }
    }

    /// 키 하나 (9.0.23 `help_key`: ↑↓ 주제, 넘기기는 ←→). 닫으면 `true`.
    pub fn key(&mut self, k: Key) -> bool {
        if self.screen {
            // 팝업은 한 화면 설명만: ↑↓ 한 줄, ←→ 한 쪽, Esc 닫기
            let max = self.total.saturating_sub(self.vis);
            let page = self.vis.saturating_sub(1).max(1);
            self.scroll = match k {
                Key::Up => self.scroll.saturating_sub(1),
                Key::Down => (self.scroll + 1).min(max),
                Key::Left | Key::PageUp => self.scroll.saturating_sub(page),
                Key::Right | Key::PageDown => (self.scroll + page).min(max),
                _ => self.scroll,
            };
            return k == Key::Esc;
        }
        match k {
            Key::Up if self.sel > 0 => {
                self.sel -= 1;
                self.scroll = 0;
            }
            Key::Down if self.sel + 1 < self.count() => {
                self.sel += 1;
                self.scroll = 0;
            }
            Key::Left => {
                self.scroll = self
                    .scroll
                    .saturating_sub(self.vis.saturating_sub(1).max(1))
            }
            Key::Right => {
                let max = self.total.saturating_sub(self.vis);
                self.scroll = (self.scroll + self.vis.saturating_sub(1).max(1)).min(max);
            }
            Key::Esc | Key::Enter => return matches!(k, Key::Esc),
            _ => {}
        }
        false
    }

    /// 시안(Help) 모양: 왼쪽 주제, 오른쪽 본문
    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let mut hk = [("", ""); 8];
        let mut hn = [""; 2];
        let (nk, _) = crate::ui::split_hints(&[tr(S::HelpKeys)], &mut hk, &mut hn);
        let text = self.body();
        let (name, count) = (self.name_of(), self.count());
        let mut lines = [WLine {
            kind: Kind::Blank,
            a: 0,
            b: 0,
        }; 160];
        let (total, vis) = crate::browse_ui::draw_help(
            c,
            tr(S::HelpTitle),
            crate::aboutwin::PRODUCT,
            &hk[..nk],
            &name,
            count,
            self.sel,
            text,
            &mut lines,
            &mut self.scroll,
        );
        (self.total, self.vis) = (total, vis);
    }

    /// 윈도우+H 팝업을 지금 그림 위에 그린다. 돌려줌 = 그린 사각형 `(x0, y0, x1, y1)`
    pub fn draw_popup(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let mut lines = [WLine {
            kind: Kind::Blank,
            a: 0,
            b: 0,
        }; 160];
        let (name, text) = (self.name_of()(self.sel), self.body());
        let (total, vis, q) = crate::browse_ui::draw_help_popup(c, name, text, &mut lines, &mut self.scroll);
        (self.total, self.vis) = (total, vis);
        q
    }

    /// 그린다 (파일 창과 같은 자리·크기). 그린 사각형.
    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return crate::browse_ui::card_rect(c);
        }
        let ui = Ui::new(f, sc);
        let lh = f.height;
        // 9.0.23 `draw_help`: 화면 가득한 카드 + 아래 키 칩 줄
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let cb = ui.card(c, o.x, o.y, o.w, o.h, tr(S::HelpTitle), "", "");
        let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * sc;
        let mut hk = [("", ""); 8];
        let mut hn = [""; 2];
        let (nk, _) = crate::ui::split_hints(&[tr(S::HelpKeys)], &mut hk, &mut hn);
        ui.cmdbar(c, o.x + sc, cmd_y, o.w - 2 * sc, &hk[..nk]);
        let (x, w) = (o.x, o.w);
        let y = cb.y.saturating_sub((lh + 4) * sc);
        let by = cmd_y.saturating_sub(4 * sc);
        let h = (by + (lh + 6) * sc).saturating_sub(y);
        let top = y + (lh + 4 + 8) * sc;
        let bottom = by - 6 * sc;
        let lw = w * 26 / 100;
        for i in 0..self.count() {
            let ry = top + i as u32 * lh * sc;
            if ry + lh * sc > bottom {
                break;
            }
            let on = i == self.sel;
            if on {
                ui.rrect(
                    c,
                    x + 6 * sc,
                    ry,
                    lw - 6 * sc,
                    lh * sc,
                    5 * sc,
                    crate::ui::ACC2,
                );
            }
            c.text_s(
                f,
                x + 12 * sc,
                ry,
                fit(f, self.name_of()(i), lw / sc - 14),
                if on {
                    crate::ui::rgb(crate::ui::WHITE)
                } else {
                    crate::ui::rgb(crate::status::col::TEXT)
                },
                None,
                sc,
            );
        }
        c.fill_rect(x + lw + 6 * sc, top, sc, bottom - top, BORDER);
        // 오른쪽 본문
        let tx = x + lw + 16 * sc;
        let tw_px = (x + w - 12 * sc).saturating_sub(tx) / sc;
        c.text_s(
            f,
            tx,
            top,
            fit(f, self.name_of()(self.sel), tw_px),
            NOTE,
            None,
            sc,
        );
        let body_top = top + (lh + 6) * sc;
        let text = self.body();
        let mut lines = [WLine {
            kind: Kind::Blank,
            a: 0,
            b: 0,
        }; 160];
        let n = wrap(f, text, tw_px, &mut lines);
        self.total = n;
        self.vis = ((bottom.saturating_sub(body_top)) / (lh * sc)).max(1) as usize;
        self.scroll = self.scroll.min(n.saturating_sub(self.vis));
        for (k, l) in lines[self.scroll..n].iter().take(self.vis).enumerate() {
            let ly = body_top + k as u32 * lh * sc;
            let seg = text.get(l.a as usize..l.b as usize).unwrap_or("");
            match l.kind {
                Kind::Blank => {}
                Kind::Head => {
                    c.text_s(f, tx, ly, fit(f, seg, tw_px), DIR_TEXT, None, sc);
                }
                Kind::Text | Kind::Bullet | Kind::Cont => {
                    let mut lx = tx;
                    if l.kind != Kind::Text {
                        if l.kind == Kind::Bullet {
                            c.fill_rect(
                                tx + 6 * sc,
                                ly + (lh / 2 - 2) * sc,
                                4 * sc,
                                4 * sc,
                                SEL_BG,
                            );
                        }
                        lx += INDENT * sc;
                    }
                    draw_tokens(c, f, sc, lx, ly, seg);
                }
            }
        }
        // 더 있음 표시 (오른쪽 끝 작은 막대)
        if n > self.vis {
            let track = bottom.saturating_sub(body_top);
            let bar = (track * self.vis as u32 / n as u32).max(4 * sc);
            let off = (track - bar) * self.scroll as u32 / (n - self.vis).max(1) as u32;
            c.fill_rect(x + w - 8 * sc, body_top + off, 3 * sc, bar, BORDER);
        }
        (x, y, w, h)
    }
}

/// 한 줄 안의 낱말·키 칩 그리기 (About 창도 씀)
pub(crate) fn draw_tokens(c: &mut Canvas<'_>, f: &Font, sc: u32, mut x: u32, y: u32, s: &str) {
    let space = f.text_width(" ");
    let mut i = 0;
    let mut first = true;
    while let Some((ta, tb, chip, next)) = next_token(s, i) {
        if !first {
            x += space * sc;
        }
        first = false;
        let t = &s[ta..tb];
        if chip {
            let w = token_w(f, t, true);
            c.fill_rect(x, y + sc, w * sc, (f.height - 2) * sc, TITLE_BG);
            c.text_s(f, x + (CHIP_PAD / 2) * sc, y, t, TEXT, None, sc);
            x += w * sc;
        } else {
            x += c.text_s(f, x, y, t, TEXT, None, sc);
        }
        i = next;
    }
}


// made in Kim.T.W. 수정일 : 2026-12-13
//! MIDI 전면창의 연주 목록 (마스터님 2026-12-12): 파일 고르기 창 왼쪽 칸.
//! 오른쪽 목록에서 Space 로 여러 곡을 표시하고 Enter 를 치면 곡들이 이 목록에 들어가고, 왼쪽에서 한 곡을 고르면 그 곡부터 차례로 연주한다.
//! 곡은 넣을 때 통째로 읽어 둔다 — 연주 중에는 USB 를 읽지 않아 MSX·소리가 기다리지 않는다 (CLAUDE.md 1).
//! 곡 종류(GS·XG·GM …, [`crate::miditype`])는 넣을 때 메모리에 든 앞부분으로 한 번 정해 둔다 (USB 를 다시 읽지 않음).

use crate::miditype::{self, MidiType};
use crate::browse_ui::{ACC, CARD, FAINT, LINE, MUTED, ON_ACC, OK, SHADOW, STRIPES, Scale, TEXT, boxed, pick, rect};
use crate::overlay::Canvas;
use crate::status;
use crate::uifont::{self, Face};

/// 목록에 넣을 수 있는 곡 수
pub const LIST_MAX: usize = 99;
/// 곡 이름(경로 뺀 파일 이름) 바이트 한도
const NAME_MAX: usize = 64;
/// 왼쪽 칸 폭·사이 (1280×800 기준 점) — 고르기 창(800)과 합쳐 1072, 좁은 화면 기준(1080) 안에 든다
pub const PANE_W: u32 = 260;
pub const PANE_GAP: u32 = 12;

#[derive(Clone, Copy)]
struct Entry {
    off: usize,
    len: usize,
    name: [u8; NAME_MAX],
    nlen: u8,
    /// Space 로 표시함 (Del 이면 목록에서 빠짐 — USB 파일은 그대로)
    mark: bool,
    /// 곡 종류 (넣을 때 정함)
    ty: MidiType,
}

const EMPTY: Entry = Entry { off: 0, len: 0, name: [0; NAME_MAX], nlen: 0, mark: false, ty: MidiType::Plain };

/// 연주 목록: 곡 바이트는 한 자리(`buf`)에 차례로 붙여 둔다
pub struct Playlist {
    buf: &'static mut [u8],
    used: usize,
    items: [Entry; LIST_MAX],
    n: usize,
    /// 왼쪽 칸에서 고른 줄
    pub sel: usize,
}

impl Playlist {
    /// 곡을 둘 자리를 받아 빈 목록
    pub fn new(buf: &'static mut [u8]) -> Self {
        Self { buf, used: 0, items: [EMPTY; LIST_MAX], n: 0, sel: 0 }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// `i` 번째 곡 이름
    pub fn name(&self, i: usize) -> &str {
        self.items.get(i).filter(|_| i < self.n).map_or("", |e| core::str::from_utf8(&e.name[..usize::from(e.nlen)]).unwrap_or(""))
    }

    /// `i` 번째 곡 바이트
    pub fn data(&self, i: usize) -> &[u8] {
        if i < self.n { &self.buf[self.items[i].off..][..self.items[i].len] } else { &[] }
    }

    /// `i` 번째 곡의 종류
    pub fn kind(&self, i: usize) -> Option<MidiType> {
        (i < self.n).then(|| self.items[i].ty)
    }

    /// 남은 자리 (바이트)
    pub fn room(&self) -> usize {
        self.buf.len() - self.used
    }

    /// 곡 하나를 끝에 넣는다: `read` 가 받은 자리(`size` 바이트)를 채우고 `true` 를 돌려주면 넣음.
    /// 목록이 찼거나 자리가 모자라거나 읽기에 실패하면 `false`
    pub fn add(&mut self, name: &str, size: usize, read: impl FnOnce(&mut [u8]) -> bool) -> bool {
        if self.n >= LIST_MAX || size == 0 || size > self.room() {
            return false;
        }
        let off = self.used;
        if !read(&mut self.buf[off..off + size]) {
            return false;
        }
        let data = &self.buf[off..off + size];
        let mut e = Entry { off, len: size, ty: miditype::classify(name, &data[..size.min(miditype::HEAD)]), ..EMPTY };
        let mut k = name.len().min(NAME_MAX);
        while !name.is_char_boundary(k) {
            k -= 1;
        }
        e.name[..k].copy_from_slice(&name.as_bytes()[..k]);
        e.nlen = k as u8;
        self.items[self.n] = e;
        self.n += 1;
        self.used += size;
        true
    }

    /// `i` 번째 곡을 뺀다 (뒤 곡들의 바이트를 앞으로 당김)
    pub fn remove(&mut self, i: usize) {
        if i >= self.n {
            return;
        }
        let Entry { off, len, .. } = self.items[i];
        self.buf.copy_within(off + len..self.used, off);
        self.used -= len;
        self.items.copy_within(i + 1..self.n, i);
        self.n -= 1;
        for e in &mut self.items[i..self.n] {
            e.off -= len;
        }
        if self.sel >= self.n {
            self.sel = self.n.saturating_sub(1);
        }
    }

    /// `i` 번째 곡의 표시를 켜고 끈다
    pub fn toggle(&mut self, i: usize) {
        if i < self.n {
            self.items[i].mark ^= true;
        }
    }

    /// `i` 번째 곡이 표시되었나
    pub fn marked(&self, i: usize) -> bool {
        i < self.n && self.items[i].mark
    }

    /// 표시한 곡 수
    pub fn marks(&self) -> usize {
        self.items[..self.n].iter().filter(|e| e.mark).count()
    }

    /// 표시한 곡들을 목록에서 뺀다. `playing` = 연주 중인 곡 번호 → 뺀 뒤의 번호 (그 곡을 뺐으면 `None`)
    pub fn remove_marked(&mut self, playing: Option<usize>) -> Option<usize> {
        let mut play = playing;
        for i in (0..self.n).rev() {
            if self.items[i].mark {
                play = match play {
                    Some(q) if q > i => Some(q - 1),
                    Some(q) if q == i => None,
                    q => q,
                };
                self.remove(i);
            }
        }
        play
    }

    /// 모두 뺀다
    pub fn clear(&mut self) {
        (self.n, self.used, self.sel) = (0, 0, 0);
    }
}

/// 고르기 창(오른쪽)과 연주 목록(왼쪽)을 나란히 둘 때 두 칸의 x — `(목록 x, 고르기 창 x)`
pub(crate) fn place_x(cw: u32, k: Scale, win_w: u32) -> (u32, u32) {
    let all = win_w + k.p(PANE_W + PANE_GAP);
    let x0 = cw.saturating_sub(all) / 2;
    (x0, x0 + k.p(PANE_W + PANE_GAP))
}

/// 칸의 자리: 칸 `(x, y, w, h)`, 줄 `(lx, lw, 첫 줄 y, 줄 높이, 보이는 줄 수)`, 아래 키 글 y — 그리기와 마우스가 같은 것을 쓴다
struct Lay {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    hh: u32,
    lx: u32,
    lw: u32,
    ly: u32,
    rh: u32,
    vis: usize,
    fy: u32,
    fh: u32,
}

fn lay(cw: u32, ch: u32, win: (u32, u32, u32, u32)) -> Lay {
    let k = Scale::of(cw, ch);
    let p = |v: u32| k.p(v);
    let (x, _) = place_x(cw, k, win.2);
    let (y, w, h) = (win.1, p(PANE_W), win.3);
    let hh = p(52);
    let (lx, lw) = (x + p(12), w.saturating_sub(p(24)));
    let fh = p(30);
    let fy = (y + h).saturating_sub(fh + p(8));
    let (ly, rh) = (y + hh + p(8), p(34));
    let vis = (fy.saturating_sub(ly + p(4)) / rh.max(1)) as usize;
    Lay { x, y, w, h, hh, lx, lw, ly, rh, vis, fy, fh }
}

/// 맨 위에 보이는 곡 (고른 줄이 보이게)
fn top_of(pl: &Playlist, vis: usize) -> usize {
    if vis == 0 { pl.sel } else { pl.sel.saturating_sub(vis - 1) }
}

/// 마우스 자리 → 칸 위인가, 그 자리의 곡 번호. 화면 크기 `cw`·`ch`, `win` = 고르기 창 자리
pub fn hit(cw: u32, ch: u32, win: (u32, u32, u32, u32), pl: &Playlist, x: i32, y: i32) -> (bool, Option<usize>) {
    let l = lay(cw, ch, win);
    let (x, y) = (i64::from(x), i64::from(y));
    let on = x >= i64::from(l.x) && x < i64::from(l.x + l.w) && y >= i64::from(l.y) && y < i64::from(l.y + l.h);
    if !on || x < i64::from(l.lx) || x >= i64::from(l.lx + l.lw) || y < i64::from(l.ly) || l.rh == 0 {
        return (on, None);
    }
    let r = ((y - i64::from(l.ly)) / i64::from(l.rh)) as usize;
    let i = top_of(pl, l.vis) + r;
    (on, (r < l.vis.max(1) && i < pl.len()).then_some(i))
}

/// 왼쪽 칸을 그린다. `win` = 고르기 창 자리 `(x, y, w, h)` (높이를 맞춤), `focus` = 키가 이 칸에 있음, `playing` = 연주 중인 곡.
/// 돌려줌 = 그린 사각형 `(x0, y0, x1, y1)`
pub fn draw(c: &mut Canvas<'_>, pl: &Playlist, win: (u32, u32, u32, u32), focus: bool, playing: Option<usize>) -> (u32, u32, u32, u32) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let Lay { x, y, w, h, hh, lx, lw, ly, rh, vis, fy, fh } = lay(c.w, c.h, win);
    status::rrect(c, x + p(6), y + p(12), w, h, p(14), SHADOW);
    boxed(c, x, y, w, h, p(14), t, if focus { ACC } else { LINE }, CARD);
    // 머리: 네 색 줄 · 제목 · 곡 수
    for (i, col) in STRIPES.iter().enumerate() {
        status::rrect(c, x + p(18) + p(6 * i as u32), y + (hh - p(28)) / 2, p(4), p(28), p(2), *col);
    }
    let tx = x + p(18 + 22 + 10);
    let mut cnt = crate::toolwin::Txt::<24>::new();
    let _ = core::fmt::Write::write_fmt(&mut cnt, format_args!("{}{}", pl.n, pick(" 곡", " songs", " 曲")));
    let cw = uifont::width(Face::Regular, cnt.as_str(), p(12));
    let cx = (x + w).saturating_sub(p(18) + cw);
    uifont::draw(c, Face::Bold, tx, y, hh, pick("연주 목록", "Playlist", "演奏リスト"), p(17), TEXT, cx.saturating_sub(tx + p(8)));
    uifont::draw(c, Face::Regular, cx, y, hh, cnt.as_str(), p(12), MUTED, cw + p(2));
    rect(c, lx, y + hh, lw, t, LINE);
    // 아래 키 글
    let hint = if pl.is_empty() {
        pick("Enter 바로 연주 · Space 여러 곡", "Enter play · Space marks many", "Enter 演奏 · Space 複数選択")
    } else if focus {
        pick("Enter 이 곡부터 · Space 표시 · Del 빼기", "Enter play · Space mark · Del remove", "Enter 演奏 · Space 選択 · Del 外す")
    } else {
        pick("Tab = 연주 목록으로", "Tab = to the playlist", "Tab = 演奏リストへ")
    };
    rect(c, lx, fy, lw, t, LINE);
    uifont::draw(c, Face::Regular, lx + p(4), fy + t, fh, hint, p(11), FAINT, lw.saturating_sub(p(8)));
    // 줄들
    if pl.is_empty() {
        uifont::draw(c, Face::Regular, lx + p(8), ly, rh, pick("비어 있음", "Empty", "空"), p(13), FAINT, lw);
        return (x, y, x + w + p(6), y + h + p(12));
    }
    let top = top_of(pl, vis);
    for (r, i) in (top..pl.n).take(vis.max(1)).enumerate() {
        let ry = ly + r as u32 * rh;
        let sel = i == pl.sel;
        let mk = pl.marked(i);
        if mk {
            // 표시한 곡: 반전 (밝은 바탕·어두운 글) — 고른 줄이면 호박색 테두리
            status::rrect(c, lx, ry, lw, rh, p(9), TEXT);
            if sel {
                boxed(c, lx, ry, lw, rh, p(9), t * 2, ACC, TEXT);
            }
        } else if sel {
            if focus {
                status::rrect(c, lx, ry, lw, rh, p(9), ACC);
            } else {
                boxed(c, lx, ry, lw, rh, p(9), t, ACC, CARD);
            }
        }
        let fg = if mk || (sel && focus) { ON_ACC } else if playing == Some(i) { OK } else { TEXT };
        let mut no = crate::toolwin::Txt::<8>::new();
        let _ = core::fmt::Write::write_fmt(&mut no, format_args!("{}{:02}", if playing == Some(i) { "▶" } else { "" }, i + 1));
        let nw = p(36);
        uifont::draw(c, Face::Mono, lx + p(8), ry, rh, no.as_str(), p(11), if mk || (sel && focus) { ON_ACC } else { MUTED }, nw);
        let face = if sel { Face::Semi } else { Face::Regular };
        // 오른쪽 끝에 곡 종류 이름표 (오른쪽 파일 목록과 같은 모양)
        let tr = lx + lw - p(6);
        let gw = miditype::draw_tag(c, k, tr, ry, rh, pl.items[i].ty);
        let name_w = tr.saturating_sub(gw + p(6)).saturating_sub(lx + p(8) + nw);
        uifont::draw(c, face, lx + p(8) + nw, ry, rh, pl.name(i), p(13), fg, name_w);
    }
    (x, y, x + w + p(6), y + h + p(12))
}


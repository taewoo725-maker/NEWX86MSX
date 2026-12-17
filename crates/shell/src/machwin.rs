// made in Kim.T.W. 수정일 : 2026-12-17
//! 기종 고르기 창 (9.0.23 `fe.c` `open_machines`·`mach_filter`·`machines_key`·`draw_machines`): 위에 세대 탭(MSX1·MSX2·MSX2+·MSXturboR),
//! 아래에 그 세대의 `Machines` 기종 목록. 지금 기종은 초록 점, 켤 수 없는 기종은 흐리게 두고 이유를 칩으로 보인다.
//! 켤 수 있는지는 보이는 줄만 프레임마다 몇 개씩 검사해 기억한다. 목록·검사는 부르는 쪽(셸)이 넣어 준다.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::Canvas;
use crate::status::col;
use crate::toolwin::{
    K_DOWN, K_ENTER, K_ESC, K_LEFT, K_PGDN, K_PGUP, K_RIGHT, K_UP, Ptr, Txt, nav,
};
use crate::ui::{CHIP, R, Ui, WHITE};

/// 목록 한도 (9.0.23 `MACH_MAX`)
pub const MAX: usize = 1000;
const NAME_MAX: usize = 63;
const MISS_MAX: usize = 72;

/// 검사 결과 (9.0.23 `mc_st`)
pub const ST_NONE: u8 = 0;
pub const ST_OK: u8 = 1;
pub const ST_NO_BIOS: u8 = 2;
pub const ST_VDP: u8 = 3;
pub const ST_CFG: u8 = 4;

pub(crate) const GENS: [&str; 4] = ["MSX1", "MSX2", "MSX2+", "MSXturboR"];

/// 기종 하나 (전부 0 이 빈 값)
#[derive(Clone, Copy)]
pub struct Entry {
    name: [u8; NAME_MAX],
    n: u8,
    pub st: u8,
    miss: [u8; MISS_MAX],
    miss_n: u8,
}

impl Entry {
    pub const EMPTY: Self = Self {
        name: [0; NAME_MAX],
        n: 0,
        st: ST_NONE,
        miss: [0; MISS_MAX],
        miss_n: 0,
    };
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.n)]).unwrap_or("")
    }
    fn miss(&self) -> &str {
        let b = &self.miss[..usize::from(self.miss_n)];
        match core::str::from_utf8(b) {
            Ok(s) => s,
            Err(e) => core::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or(""),
        }
    }
}

/// 세대: 0 MSX1, 1 MSX2, 2 MSX2+, 3 MSXturboR — 기종 폴더 이름의 첫 낱말로만 (9.0.23 `mach_gen_of`)
pub fn gen_of(name: &str) -> usize {
    let w = name.split(' ').next().unwrap_or("");
    if w.eq_ignore_ascii_case("msxturbor") || w.eq_ignore_ascii_case("msxtr") {
        3
    } else if w.eq_ignore_ascii_case("msx2+") || w.eq_ignore_ascii_case("cbios2p") {
        2
    } else {
        usize::from(w.eq_ignore_ascii_case("msx2"))
    }
}

/// 창이 알리는 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachEvent {
    Stay,
    Close,
    /// 이 칸([`MachWin::name`])의 기종을 켠다
    Pick(usize),
}

/// 마지막으로 그린 자리 (마우스 맞춤)
#[derive(Clone, Copy, Default)]
struct Geo {
    rows: R,
    rh: u32,
    tabs: R,
    /// 탭 넷의 `(x, 폭)`
    spans: [(u32, u32); 4],
}

pub struct MachWin<'a> {
    all: &'a mut [Entry],
    n_all: usize,
    cur: Txt<64>,
    gen_sel: usize,
    list: [u16; MAX],
    n: usize,
    sel: usize,
    top: usize,
    vis: usize,
    msg: Txt<200>,
    geo: Geo,
}

impl<'a> MachWin<'a> {
    pub fn new(store: &'a mut [Entry], current: &str) -> Self {
        Self {
            all: store,
            n_all: 0,
            cur: Txt::from(current),
            gen_sel: 0,
            list: [0; MAX],
            n: 0,
            sel: 0,
            top: 0,
            vis: 1,
            msg: Txt::new(),
            geo: Geo::default(),
        }
    }

    /// `Machines` 안의 폴더 하나를 이름 차례(대소문자 무시)로 끼워 넣는다 — "MSX" 로 시작하는 것(9.0.23 `mach_scan`)과 꾸러미의 C-BIOS 두 폴더
    pub fn add(&mut self, name: &str) {
        if !crate::menu::machine_folder(name)
            || name.len() > NAME_MAX
            || self.n_all >= self.all.len().min(MAX)
        {
            return;
        }
        let mut i = self.n_all;
        while i > 0 && crate::mediactl::name_cmp(self.all[i - 1].name(), name) > 0 {
            self.all[i] = self.all[i - 1];
            i -= 1;
        }
        let mut e = Entry::EMPTY;
        e.name[..name.len()].copy_from_slice(name.as_bytes());
        e.n = name.len() as u8;
        self.all[i] = e;
        self.n_all += 1;
    }

    /// 목록을 다 넣은 뒤: 지금 기종의 세대로 (9.0.23 `open_machines`)
    pub fn open(&mut self) {
        self.gen_sel = gen_of(self.cur.as_str());
        self.filter();
    }

    fn filter(&mut self) {
        (self.n, self.sel, self.top) = (0, 0, 0);
        for i in 0..self.n_all {
            if gen_of(self.all[i].name()) == self.gen_sel {
                if self.all[i].name() == self.cur.as_str() {
                    self.sel = self.n;
                    self.all[i].st = ST_OK;
                }
                self.list[self.n] = i as u16;
                self.n += 1;
            }
        }
    }

    pub fn name(&self, i: usize) -> &str {
        self.all[i].name()
    }

    /// 속성 창 "MSX 기종" 줄의 ←/→ 가 `k` 번째로 볼 칸 (9.0.23 `mach_step`): 이름 차례의 모든 기종에서 지금 것부터 `dir` 쪽으로. 한 바퀴를 넘으면 `None`
    pub fn step_at(&self, dir: i8, k: usize) -> Option<usize> {
        let n = self.n_all;
        if n < 2 || k == 0 || k >= n {
            return None;
        }
        let cur = (0..n)
            .find(|&i| self.all[i].name() == self.cur.as_str())
            .unwrap_or(0);
        Some(if dir < 0 {
            (cur + n - k) % n
        } else {
            (cur + k) % n
        })
    }

    /// 검사에서 켤 수 있다고 나온 칸인가
    pub fn ok(&self, i: usize) -> bool {
        self.all[i].st == ST_OK
    }

    /// 창을 닫으며 고른 이름만 남김
    pub fn into_name(self, i: usize) -> &'a str {
        let all: &'a [Entry] = self.all;
        all[i].name()
    }

    fn scroll_to_sel(&mut self) {
        if self.sel < self.top {
            self.top = self.sel;
        }
        if self.sel >= self.top + self.vis {
            self.top = self.sel + 1 - self.vis;
        }
    }

    /// 아직 검사 안 한 보이는 줄 하나(목록 전체의 칸 번호) — 없으면 `None`
    pub fn pending(&self) -> Option<usize> {
        (self.top..self.n.min(self.top + self.vis))
            .map(|r| usize::from(self.list[r]))
            .find(|&i| self.all[i].st == ST_NONE)
    }

    /// [`MachWin::pending`] 의 검사 결과를 적는다
    pub fn set_check(&mut self, i: usize, st: u8, miss: &[u8]) {
        let k = miss.len().min(MISS_MAX);
        let e = &mut self.all[i];
        e.st = st;
        e.miss[..k].copy_from_slice(&miss[..k]);
        e.miss_n = k as u8;
    }

    fn set_gen(&mut self, g: usize) {
        self.gen_sel = g;
        self.filter();
    }

    /// 키 하나 (PS/2 세트 1 눌림 코드). `shift` = Shift 를 누르고 있는가. Enter 인데 아직 검사 전인 줄은 부르는 쪽이 먼저 [`MachWin::selected`] 를 검사한다
    pub fn key(&mut self, code: u8, _shift: bool) -> MachEvent {
        let page = self.vis.max(1);
        match nav(code) {
            K_LEFT => self.set_gen((self.gen_sel + 3) % 4),
            K_RIGHT => self.set_gen((self.gen_sel + 1) % 4),
            0x02..=0x05 => self.set_gen(usize::from(code - 0x02)),
            K_UP => self.sel = self.sel.saturating_sub(1),
            K_DOWN => self.sel = (self.sel + 1).min(self.n.saturating_sub(1)),
            K_PGUP => self.sel = self.sel.saturating_sub(page),
            K_PGDN => self.sel = (self.sel + page).min(self.n.saturating_sub(1)),
            K_ESC => return MachEvent::Close,
            K_ENTER | 0x9C => return self.enter(),
            _ => {}
        }
        self.scroll_to_sel();
        MachEvent::Stay
    }

    /// 고른 줄의 칸 번호
    pub fn selected(&self) -> Option<usize> {
        (self.sel < self.n).then(|| usize::from(self.list[self.sel]))
    }

    fn enter(&mut self) -> MachEvent {
        let Some(i) = self.selected() else {
            return MachEvent::Stay;
        };
        let e = &self.all[i];
        // 지금 쓰는 기종을 다시 고르면 다시 켜지 않고 창만 닫는다
        if e.name() == self.cur.as_str() {
            return MachEvent::Close;
        }
        if e.st == ST_OK {
            return MachEvent::Pick(i);
        }
        // 켤 수 없는 기종: 이유를 아래에
        let why = match e.st {
            ST_NO_BIOS => tr(S::BiosMissing),
            ST_VDP => tr(S::NextVer),
            _ => tr(S::CfgError),
        };
        let mut m = Txt::new();
        m.push(tr(S::MachineFail))
            .push(" ")
            .push(why)
            .push(" ")
            .push(e.miss());
        self.msg = m;
        MachEvent::Stay
    }

    /// 포인터 한 번: 오른쪽 단추 = Esc, 휠 = ↑/↓, 탭 누름 = 세대, 줄 누름 = 고름(고른 줄을 다시 누르면 Enter)
    pub fn mouse(&mut self, p: &Ptr) -> MachEvent {
        if p.press & 2 != 0 {
            return MachEvent::Close;
        }
        if p.wheel != 0 {
            for _ in 0..p.wheel.unsigned_abs().min(15) {
                let _ = self.key(if p.wheel > 0 { K_UP } else { K_DOWN }, false);
            }
            return MachEvent::Stay;
        }
        if p.press & 1 == 0 {
            return MachEvent::Stay;
        }
        let (x, y) = (p.x.max(0) as u32, p.y.max(0) as u32);
        let t = self.geo.tabs;
        if y >= t.y && y < t.y + t.h {
            if let Some(g) = self
                .geo
                .spans
                .iter()
                .position(|&(tx, tw)| x >= tx && x < tx + tw)
            {
                self.set_gen(g);
            }
            return MachEvent::Stay;
        }
        let r = self.geo.rows;
        if x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h && self.geo.rh > 0 {
            let i = self.top + ((y - r.y) / self.geo.rh) as usize;
            if i < self.n {
                if i == self.sel {
                    return self.enter();
                }
                self.sel = i;
            }
        }
        MachEvent::Stay
    }

    /// 켤 수 없는 이유 글 (켤 수 있으면 빔)
    fn why(e: &Entry) -> Txt<160> {
        let mut why = Txt::new();
        match e.st {
            ST_NONE | ST_OK => {}
            ST_NO_BIOS => {
                why.push(tr(S::BiosMissing)).push(" ").push(e.miss());
            }
            ST_VDP => {
                why.push(e.miss()).push(" ").push(tr(S::NextVer));
            }
            _ => {
                why.push(tr(S::CfgError));
            }
        }
        why
    }

    /// 새 모양 (시안 `Machines`)
    fn draw_new(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        use crate::browse_ui::{MachRow, MachView};
        let v = MachView {
            title: "",
            current: self.cur.as_str(),
            tabs: GENS,
            tab: self.gen_sel,
            rows: self.n,
            sel: self.sel,
            top: self.top,
            msg: self.msg.as_str(),
        };
        let g = crate::browse_ui::draw_machines(c, &v, tr(S::MachKeys), &mut |i, f| {
            let e = &self.all[usize::from(self.list[i])];
            let why = Self::why(e);
            f(&MachRow {
                name: e.name(),
                current: e.name() == self.cur.as_str(),
                selected: i == self.sel,
                why: why.as_str(),
                bad: e.st != ST_NO_BIOS,
            });
        });
        (self.vis, self.top) = (g.vis, g.top);
        let (lx, ly, lw, rh) = g.list;
        self.geo = Geo {
            rows: R {
                x: lx,
                y: ly,
                w: lw,
                h: g.vis as u32 * rh,
            },
            rh,
            tabs: R {
                x: g.tabs[0].0,
                y: g.tab_y.0,
                w: lw,
                h: g.tab_y.1,
            },
            spans: g.tabs,
        };
        crate::browse_ui::card_rect(c)
    }

    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            return self.draw_new(c);
        }
        let u = Ui::new(f, sc);
        let s = sc;
        let lh = u.lh();
        u.backdrop(c);
        let o = u.full_rect(c);
        let mut chip = Txt::<32>::new();
        chip.num(self.n as u64).push(" machines");
        let b = u.card(
            c,
            o.x,
            o.y,
            o.w,
            o.h,
            tr(S::MachSelect),
            self.cur.as_str(),
            chip.as_str(),
        );
        let pad = 14 * s;
        let (x, w) = (b.x + pad, b.w.saturating_sub(2 * pad));
        u.tabs(c, b.x, b.y + 6 * s, b.w, &GENS, self.gen_sel, true);
        self.geo.tabs = R {
            x: b.x,
            y: b.y + 6 * s,
            w: b.w,
            h: u.tabs_h(),
        };
        for (d, span) in self.geo.spans.iter_mut().zip(u.tab_spans(b.x, &GENS)) {
            *d = span;
        }
        // 목록 자리 (9.0.23 `list_y0`·`list_rows`)
        let rh = lh + 8 * s;
        let ly = b.y + 10 * s + (lh + 8 * s) + 10 * s + (lh + 12 * s);
        let cy = o.y + o.h - u.cmdbar_h() - 2 * s;
        let bot = cy.saturating_sub(lh + 22 * s);
        self.vis = (bot.saturating_sub(ly) / rh).max(1) as usize;
        self.scroll_to_sel();
        self.geo.rows = R {
            x,
            y: ly,
            w: w.saturating_sub(10 * s),
            h: self.vis as u32 * rh,
        };
        self.geo.rh = rh;
        for r in 0..self.vis.min(self.n.saturating_sub(self.top)) {
            let i = self.top + r;
            let e = &self.all[usize::from(self.list[i])];
            let sel = i == self.sel;
            let y = ly + r as u32 * rh;
            let rw = w.saturating_sub(10 * s);
            if sel {
                u.rrect(c, x, y, rw, rh, 4 * s, crate::ui::ACC2);
                u.rrect(
                    c,
                    x,
                    y + 3 * s,
                    3 * s,
                    rh.saturating_sub(6 * s),
                    s,
                    col::ACC,
                );
            } else if i & 1 != 0 {
                u.fill(c, x, y, rw, rh, col::HEAD);
            }
            if e.name() == self.cur.as_str() {
                u.rrect(
                    c,
                    x + 12 * s,
                    y + (rh / 2).saturating_sub(4 * s),
                    8 * s,
                    8 * s,
                    4 * s,
                    col::OK,
                );
            }
            let ok = e.st == ST_NONE || e.st == ST_OK;
            let nw = u.text_fit(
                c,
                x + 30 * s,
                u.ty(y, rh),
                e.name(),
                if sel {
                    WHITE
                } else if ok {
                    col::TEXT
                } else {
                    col::FAINT
                },
                w * 6 / 10,
            );
            if ok {
                continue;
            }
            let mut why = Txt::<160>::new();
            match e.st {
                ST_NO_BIOS => why.push(tr(S::BiosMissing)).push(" ").push(e.miss()),
                ST_VDP => why.push(e.miss()).push(" ").push(tr(S::NextVer)),
                _ => why.push(tr(S::CfgError)),
            };
            let cx = x + 30 * s + nw + 14 * s;
            let ch = lh + 6 * s;
            if cx + 40 * s < x + w {
                let cw = (u.tw(why.as_str()) + 16 * s).min((x + w - 14 * s).saturating_sub(cx));
                let top = y + rh.saturating_sub(ch) / 2;
                u.rrect(
                    c,
                    cx,
                    top,
                    cw,
                    ch,
                    ch / 2,
                    if sel { CHIP } else { col::HEAD },
                );
                u.text_fit(
                    c,
                    cx + 8 * s,
                    u.ty(top, ch),
                    why.as_str(),
                    if e.st == ST_NO_BIOS {
                        col::WARN
                    } else {
                        col::BAD
                    },
                    cw.saturating_sub(16 * s),
                );
            }
        }
        if self.n > self.vis {
            let h = self.vis as u32 * rh;
            let bar = (h * self.vis as u32 / self.n as u32).max(8 * s).min(h);
            let off = (h - bar) * self.top as u32 / (self.n - self.vis) as u32;
            let bx = x + w - 5 * s;
            u.fill(c, bx, ly, 4 * s, h, col::LINE);
            u.fill(c, bx, ly + off, 4 * s, bar, col::MUTED);
        }
        if self.n == 0 {
            u.text_fit(c, x + 30 * s, ly, tr(S::EmptyFolder), col::MUTED, w);
        }
        if !self.msg.is_empty() {
            u.text_fit(
                c,
                x + 4 * s,
                cy.saturating_sub(lh + 10 * s),
                self.msg.as_str(),
                col::WARN,
                w,
            );
        }
        // 명령 줄: 9.0.23 문구는 "키 설명" 조각을 빈칸 둘 이상으로 가름
        let mut hints = [("", ""); 8];
        let mut nh = 0;
        for part in tr(S::MachKeys)
            .split("  ")
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            if nh < hints.len() {
                hints[nh] = part.split_once(' ').unwrap_or((part, ""));
                nh += 1;
            }
        }
        u.cmdbar(c, o.x + s, cy, o.w.saturating_sub(2 * s), &hints[..nh]);
        (0, 0, c.w, c.h)
    }
}


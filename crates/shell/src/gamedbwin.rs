// made in Kim.T.W. 수정일 : 2026-12-06
//! 게임 데이터베이스 창: `msxromdb.xml` 의 게임마다 되는 기종·쓰는 음원을 보고 고치고 지우고, 지금 꽂힌 게임을 더한다.
//! 구분(롬·유틸·DSK·하드)은 같은 `msxromdb.xml` 안의 표시로 나눠 보인다 (수정 팝업의 풀다운으로 옮김).
//! 창은 메모리의 XML 만 고친다 ([`GameDbWin::changed`] 가 서면 닫은 뒤 껍데기가 USB 에 한 번 쓴다).

use crate::browse_ui::{self as bu, Scale};
use crate::font::Font;
use crate::gamedb::{self, Entry};
use crate::lang::{S, tr};
use crate::overlay::Canvas;
use crate::status;
use crate::toolwin::*;
use crate::uifont::{self, Face};
use msx_core::romdb::Hex;

/// 목록 줄 수
const VIS: usize = 14;
const VIEWS: [S; 3] = [S::DbAll, S::DbInfo, S::DbAdded];
type Rect = (u32, u32, u32, u32);

/// 종류마다 따로 있는 원래 DB: (이름, 파일, MSX 기종·음원 칸이 있는가). 앞의 [`MAIN`] 개(롬·유틸·DSK·하드)는 껍데기가 읽어 준 글을 구분 표시로 나눠 씀
const KINDS: [(S, &str, bool); 8] = [
    (S::DbKRom, gamedb::PATH, true),
    (S::DbKUtil, gamedb::PATH, true),
    (S::DbKDsk, gamedb::PATH, true),
    (S::DbKHdd, gamedb::PATH, true),
    (S::DbKTape, "Databases/msxcaswavdb.xml", true),
    (S::DbKColeco, "Databases/colecodb.xml", false),
    (S::DbKSega, "Databases/segadb.xml", false),
    (S::DbKSvi, "Databases/svidb.xml", false),
];

const MAIN: usize = 4;
/// 팝업의 자리: 0~3 기종, 4~7 음원, 그 다음 구분 풀다운·저장·지우기·취소
const DROP: usize = 8;
const SAVE: usize = 9;
const CLEAR: usize = 10;
const CANCEL: usize = 11;

/// 지금 종류의 글 (다른 칸을 함께 빌릴 수 있게 매크로)
macro_rules! doc {
    ($w:expr) => {
        if $w.kind < MAIN {
            &$w.xml[..*$w.len]
        } else {
            &$w.alt[..$w.alt_len]
        }
    };
}

/// 지금 꽂힌 게임 (Ins)
pub struct Game {
    pub hex: Hex,
    pub name: Txt<160>,
    pub tier: usize,
    pub sound: u8,
}

#[derive(Default)]
struct Hits {
    rows: Rect,
    /// 지금 게임 추가 · 수정 · 지우기 · 보기 · 종류
    buttons: [Rect; 5],
    /// 팝업: 자리 번호별 (없는 자리는 빈 네모)
    pop: [Rect; 12],
    /// 펼친 풀다운의 항목
    opts: [Rect; MAIN],
    /// 목록 머리의 제목 · 날짜 (눌러서 정렬)
    heads: [Rect; 2],
}

pub struct GameDbWin<'a> {
    xml: &'a mut [u8],
    len: &'a mut usize,
    /// 칸 셋 (각 `cap` 개): 모든 롬의 해시 자리(u32) · 보이는 것의 번호(u32) · 보이는 것의 정렬 열쇠(u64)
    idx: &'a mut [u8],
    /// 정렬: 0 = 파일 순서, 1 = 제목, 2 = 날짜
    sort: u8,
    asc: bool,
    kind: usize,
    /// 롬이 아닌 종류의 글 (고치면 바로 USB 에 씀)
    alt: &'a mut [u8],
    alt_len: usize,
    all: usize,
    with_info: usize,
    shown: usize,
    sel: usize,
    top: usize,
    view: usize,
    search: Txt<32>,
    /// 수정 팝업이 떠 있는가
    editing: bool,
    /// 팝업에서 지금 자리
    cell: usize,
    /// 팝업에서 고른 구분 ([`MAIN`] 보다 작은 번호)
    draft_kind: usize,
    /// 풀다운이 펼쳐져 있으면 가리키는 항목
    drop: Option<usize>,
    draft: Entry,
    game: Option<Game>,
    pub changed: bool,
    msg: Option<S>,
    hits: Hits,
}

fn get(b: &[u8], i: usize) -> usize {
    b.get(4 * i..4 * i + 4)
        .map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

fn put(b: &mut [u8], i: usize, v: usize) {
    b[4 * i..4 * i + 4].copy_from_slice(&(v as u32).to_le_bytes());
}

/// 영문은 대소문자 없이
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty()
        || hay
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

/// DB 파일은 늘 부팅 볼륨에 있다: 잠깐 0 번을 골랐다가 되돌린다
fn on_boot<R>(h: &mut dyn ToolHost, f: impl FnOnce(&mut dyn ToolHost) -> R) -> R {
    let cur = h.vol_cur();
    h.vol_select(0);
    let r = f(h);
    h.vol_select(cur);
    r
}

fn inside(r: Rect, p: &Ptr) -> bool {
    let (x, y) = (p.x.max(0) as u32, p.y.max(0) as u32);
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

impl<'a> GameDbWin<'a> {
    pub fn new(
        xml: &'a mut [u8],
        len: &'a mut usize,
        idx: &'a mut [u8],
        alt: &'a mut [u8],
        game: Option<Game>,
    ) -> Self {
        let mut w = Self {
            xml,
            len,
            idx,
            sort: 0,
            asc: true,
            kind: 0,
            alt,
            alt_len: 0,
            all: 0,
            with_info: 0,
            shown: 0,
            sel: 0,
            top: 0,
            view: 0,
            search: Txt::new(),
            editing: false,
            cell: 0,
            draft_kind: 0,
            drop: None,
            draft: Entry::NONE,
            game,
            changed: false,
            msg: None,
            hits: Hits::default(),
        };
        w.scan();
        w.filter();
        w
    }

    fn cap(&self) -> usize {
        self.idx.len() / 16
    }

    fn sort_key(&self, m: usize) -> u64 {
        let o = 8 * self.cap() + 8 * m;
        self.idx.get(o..o + 8).map_or(0, |s| {
            u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
        })
    }

    fn set_key(&mut self, m: usize, v: u64) {
        let o = 8 * self.cap() + 8 * m;
        self.idx[o..o + 8].copy_from_slice(&v.to_le_bytes());
    }

    /// 보이는 목록의 `a`·`b` 번째를 지금 정렬 순서로 견준다 (날짜 없는 것은 어느 쪽이든 뒤)
    fn order(&self, a: usize, b: usize) -> core::cmp::Ordering {
        use core::cmp::Ordering::*;
        let (ia, ib) = (get(self.idx, self.cap() + a), get(self.idx, self.cap() + b));
        let (ka, kb) = (self.sort_key(a), self.sort_key(b));
        let dir = |o: core::cmp::Ordering| if self.asc { o } else { o.reverse() };
        let by_key = if self.sort == 2 {
            match (ka == 0, kb == 0) {
                (true, true) => Equal,
                (true, false) => return Greater,
                (false, true) => return Less,
                _ => dir(ka.cmp(&kb)),
            }
        } else {
            dir(ka.cmp(&kb))
        };
        if by_key != Equal || self.sort == 2 {
            return by_key.then(ia.cmp(&ib));
        }
        // 제목 앞 8글자가 같으면 제목 전체로
        let xml = doc!(self);
        let (mut ta, mut tb) = ([0u8; 200], [0u8; 200]);
        let na = gamedb::unescape(gamedb::title_at(xml, get(self.idx, ia)), &mut ta);
        let nb = gamedb::unescape(gamedb::title_at(xml, get(self.idx, ib)), &mut tb);
        let full = ta[..na]
            .iter()
            .map(u8::to_ascii_uppercase)
            .cmp(tb[..nb].iter().map(u8::to_ascii_uppercase));
        dir(full).then(ia.cmp(&ib))
    }

    fn swap_shown(&mut self, a: usize, b: usize) {
        let cap = self.cap();
        let (va, vb) = (get(self.idx, cap + a), get(self.idx, cap + b));
        put(self.idx, cap + a, vb);
        put(self.idx, cap + b, va);
        let (ka, kb) = (self.sort_key(a), self.sort_key(b));
        self.set_key(a, kb);
        self.set_key(b, ka);
    }

    fn sift_down(&mut self, mut root: usize, n: usize) {
        loop {
            let mut child = 2 * root + 1;
            if child >= n {
                return;
            }
            if child + 1 < n && self.order(child, child + 1).is_lt() {
                child += 1;
            }
            if self.order(root, child).is_lt() {
                self.swap_shown(root, child);
                root = child;
            } else {
                return;
            }
        }
    }

    /// 보이는 목록을 지금 정렬 기준으로 (제자리 힙 정렬 — 따로 메모리를 잡지 않음)
    fn sort_shown(&mut self) {
        if self.sort == 0 {
            return;
        }
        let n = self.shown;
        let xml = doc!(self);
        for m in 0..n {
            let at = get(self.idx, get(self.idx, self.cap() + m));
            let k = if self.sort == 2 {
                gamedb::date_at(xml, at)
            } else {
                let mut t = [0u8; 200];
                let k = gamedb::unescape(gamedb::title_at(xml, at), &mut t);
                t[..k.min(8)]
                    .iter()
                    .fold(0u64, |a, &c| a << 8 | u64::from(c.to_ascii_uppercase()))
                    << (8 * (8 - k.min(8)))
            };
            let o = 8 * self.cap() + 8 * m;
            self.idx[o..o + 8].copy_from_slice(&k.to_le_bytes());
        }
        for s in (0..n / 2).rev() {
            self.sift_down(s, n);
        }
        for end in (1..n).rev() {
            self.swap_shown(0, end);
            self.sift_down(0, end);
        }
    }

    /// 목록 머리를 눌렀다: 다른 기준이면 그 기준으로, 같은 기준이면 순서를 뒤집는다 (고른 게임은 그대로 따라감)
    fn sort_by(&mut self, col: u8) {
        let keep = self.at(self.sel);
        if self.sort == col {
            self.asc = !self.asc;
        } else {
            (self.sort, self.asc) = (col, col == 1);
        }
        self.filter();
        if let Some(at) = keep
            && let Some(i) = (0..self.shown).find(|&i| self.at(i) == Some(at))
        {
            self.sel = i;
            self.top = i.saturating_sub(VIS / 2);
            self.select(i);
        }
    }

    /// 모든 롬의 자리를 다시 적는다 (XML 을 고치면 자리가 밀림)
    fn scan(&mut self) {
        let cap = self.cap();
        let xml = doc!(self);
        let (mut n, mut info, mut from) = (0, 0, 0);
        while n < cap
            && let Some((at, next)) = gamedb::next(xml, from)
        {
            from = next;
            if self.kind < MAIN && gamedb::kind_at(xml, at) != self.kind {
                continue;
            }
            put(self.idx, n, at);
            n += 1;
            // 이 덤프 안에 표시가 있으면 정보 있음
            info += usize::from(
                xml[at..next.min(xml.len())]
                    .windows(8)
                    .any(|w| w == b"<x86msx>"),
            );
        }
        (self.all, self.with_info) = (n, info);
    }

    fn filter(&mut self) {
        let cap = self.cap();
        let xml = doc!(self);
        let mut m = 0;
        let mut title = [0u8; 200];
        for i in 0..self.all {
            let at = get(self.idx, i);
            if !self.search.is_empty() {
                let k = gamedb::unescape(gamedb::title_at(xml, at), &mut title);
                if !contains(&title[..k], self.search.as_str().as_bytes()) {
                    continue;
                }
            }
            if self.view != 0 {
                let r = gamedb::row(xml, at);
                if (self.view == 1 && r.entry.is_none()) || (self.view == 2 && !r.added) {
                    continue;
                }
            }
            put(self.idx, cap + m, i);
            m += 1;
        }
        self.shown = m;
        self.sort_shown();
        self.select(self.sel);
    }

    /// 보이는 목록의 `i` 번째가 있는 XML 자리
    fn at(&self, i: usize) -> Option<usize> {
        (i < self.shown).then(|| get(self.idx, get(self.idx, self.cap() + i)))
    }

    fn select(&mut self, i: usize) {
        self.sel = i.min(self.shown.saturating_sub(1));
        self.top = self
            .top
            .min(self.sel)
            .max((self.sel + 1).saturating_sub(VIS));
        self.draft = self
            .at(self.sel)
            .and_then(|at| gamedb::row(doc!(self), at).entry)
            .unwrap_or(Entry::NONE);
    }

    /// 고른 롬에 `e` 를 적거나(`Some`) 지운다
    fn apply(&mut self, e: Option<Entry>, h: &mut dyn ToolHost) {
        let Some(at) = self.at(self.sel) else { return };
        let hex = gamedb::row(doc!(self), at).hex;
        // 아무것도 모르는 칸만 남으면 적을 것이 없음
        let e = e.filter(|&e| e != Entry::NONE);
        let done = if e.is_some() {
            S::DbSaved
        } else {
            S::DbDeleted
        };
        let ok = if self.kind < MAIN {
            gamedb::set(self.xml, self.len, &hex, e, "")
        } else {
            gamedb::set(self.alt, &mut self.alt_len, &hex, e, "")
        };
        if ok {
            if self.kind < MAIN {
                self.changed = true;
                self.msg = Some(done);
            } else {
                let wrote = on_boot(h, |h| {
                    h.write_all(KINDS[self.kind].1, &self.alt[..self.alt_len])
                });
                self.msg = Some(if wrote == HostRes::Ok {
                    S::DbWritten
                } else {
                    S::MbDbFail
                });
            }
            self.scan();
            self.filter();
        } else {
            self.msg = Some(S::DbFull);
        }
    }

    /// 선택한 줄의 수정 팝업을 연다
    fn open(&mut self) {
        if self.at(self.sel).is_none() {
            return;
        }
        self.select(self.sel);
        (self.editing, self.cell, self.drop, self.draft_kind) =
            (true, 0, None, self.kind.min(MAIN - 1));
    }

    /// 저장하지 않은 고침은 버림
    fn close(&mut self) {
        (self.editing, self.drop) = (false, None);
        self.select(self.sel);
    }

    /// 팝업의 내용을 적는다: 바뀐 정보를 쓰고, 구분을 옮겼으면 표시를 바꾼다
    fn save(&mut self, h: &mut dyn ToolHost) {
        let Some(at) = self.at(self.sel) else { return };
        let r = gamedb::row(doc!(self), at);
        let (hex, before) = (r.hex, r.entry.unwrap_or(Entry::NONE));
        let (draft, to) = (self.draft, self.draft_kind);
        let moved = self.kind < MAIN && to != self.kind;
        (self.editing, self.drop) = (false, None);
        if draft != before {
            self.apply(Some(draft), h);
        }
        // 덧붙인 항목의 정보를 모두 비우면 항목째 없어지므로 옮길 것이 없음
        if moved && self.msg != Some(S::DbFull) && self.msg != Some(S::DbDeleted) {
            if gamedb::set_kind(self.xml, self.len, &hex, to) {
                self.changed = true;
                self.msg = Some(S::DbMoved);
                self.scan();
                self.filter();
            } else {
                self.msg = Some(S::DbFull);
            }
        }
    }

    /// 팝업에서 갈 수 있는 자리 (앞에서부터)
    fn has_stop(&self, i: usize) -> bool {
        match i {
            0 => true,
            1..DROP => KINDS[self.kind].2,
            DROP => self.kind < MAIN,
            _ => i <= CANCEL,
        }
    }

    /// 좌우: 앞뒤 자리
    fn step(&mut self, back: bool) {
        let n = CANCEL + 1;
        let mut i = self.cell;
        for _ in 0..n {
            i = (i + if back { n - 1 } else { 1 }) % n;
            if self.has_stop(i) {
                break;
            }
        }
        self.cell = i;
    }

    /// 위아래: 앞뒤 줄의 첫 자리 (기종 · 음원 · 구분 · 버튼)
    fn line_step(&mut self, back: bool) {
        const HEADS: [usize; 4] = [0, 4, DROP, SAVE];
        let line = HEADS.iter().rposition(|&s| s <= self.cell).unwrap_or(0);
        let mut j = line;
        for _ in 0..HEADS.len() {
            j = (j + if back { HEADS.len() - 1 } else { 1 }) % HEADS.len();
            if self.has_stop(HEADS[j]) {
                break;
            }
        }
        self.cell = HEADS[j];
    }

    /// 팝업의 지금 자리를 누른다
    fn press(&mut self, h: &mut dyn ToolHost) {
        match self.cell {
            DROP => self.drop = Some(self.draft_kind),
            CLEAR => {
                (self.editing, self.drop) = (false, None);
                self.apply(None, h);
            }
            CANCEL => self.close(),
            _ => self.save(h),
        }
    }

    fn popup_key(&mut self, code: u8, h: &mut dyn ToolHost) {
        if let Some(i) = self.drop {
            match code {
                K_UP => self.drop = Some((i + MAIN - 1) % MAIN),
                K_DOWN => self.drop = Some((i + 1) % MAIN),
                K_ENTER | K_SPACE => (self.draft_kind, self.drop) = (i, None),
                K_ESC => self.drop = None,
                _ => {}
            }
            return;
        }
        match code {
            K_ESC => self.close(),
            K_LEFT => self.step(true),
            K_RIGHT | K_TAB => self.step(false),
            K_UP => self.line_step(true),
            K_DOWN => self.line_step(false),
            K_SPACE if self.cell < DROP => self.toggle(),
            K_SPACE | K_ENTER => self.press(h),
            _ => {}
        }
    }

    fn popup_click(&mut self, ptr: &Ptr, h: &mut dyn ToolHost) {
        if self.drop.is_some() {
            if let Some(i) = self.hits.opts.iter().position(|&r| inside(r, ptr)) {
                self.draft_kind = i;
            }
            self.drop = None;
        } else if let Some(i) = self.hits.pop.iter().position(|&r| inside(r, ptr)) {
            self.cell = i;
            if i < DROP {
                self.toggle();
            } else {
                self.press(h);
            }
        }
    }

    /// 다음 종류의 파일을 읽어 보인다 (없으면 알리고 빈 목록)
    fn next_kind(&mut self, h: &mut dyn ToolHost) {
        self.kind = (self.kind + 1) % KINDS.len();
        if self.kind >= MAIN && self.sort == 2 {
            self.sort = 0; // 날짜는 롬 DB 에만 있음
        }
        (
            self.alt_len,
            self.sel,
            self.top,
            self.view,
            self.editing,
            self.cell,
        ) = (0, 0, 0, 0, false, 0);
        self.search.clear();
        if self.kind >= MAIN {
            let path = KINDS[self.kind].1;
            let alt = &mut *self.alt;
            let n = on_boot(h, |h| {
                let n = h.size(path)? as usize;
                (n <= alt.len() && h.read_all(path, n, alt)).then_some(n)
            });
            match n {
                Some(n) => self.alt_len = n,
                None => self.msg = Some(S::DbNofile),
            }
        }
        self.scan();
        self.filter();
    }

    fn add_current(&mut self) {
        // 지금 꽂힌 것은 롬 카트리지
        if self.kind >= MAIN {
            self.kind = 0;
        }
        let Some(g) = &self.game else {
            self.msg = Some(S::DbNogame);
            return;
        };
        let hex = g.hex;
        if !gamedb::register(self.xml, self.len, &hex, g.tier, g.sound, g.name.as_str()) {
            self.msg = Some(S::DbFull);
            return;
        }
        self.changed = true;
        self.msg = Some(S::DbSaved);
        // 옮겨 둔 구분이 있으면 그 목록에서 보임
        let doc = &self.xml[..*self.len];
        let mut from = 0;
        while let Some((at, next)) = gamedb::next(doc, from) {
            if doc[at..].starts_with(&hex) {
                self.kind = gamedb::kind_at(doc, at);
                break;
            }
            from = next;
        }
        self.search.clear();
        self.view = 0;
        self.scan();
        self.filter();
        let found =
            (0..self.shown).find(|&i| self.at(i).is_some_and(|at| self.xml[at..at + 40] == hex));
        self.select(found.unwrap_or(0));
    }

    fn toggle(&mut self) {
        if self.cell < 4 {
            let m = &mut self.draft.machines[self.cell];
            *m = match *m {
                b'O' => b'X',
                b'X' => b'?',
                _ => b'O',
            };
        } else {
            self.draft.sound ^= gamedb::SOUNDS[self.cell - 4].0;
        }
    }

    fn next_view(&mut self) {
        self.view = (self.view + 1) % VIEWS.len();
        self.sel = 0;
        self.filter();
    }

    fn mark(m: u8) -> (&'static str, [u8; 3]) {
        match m {
            b'O' => (tr(S::DbMarkOk), bu::OK),
            b'X' => (tr(S::DbMarkNo), bu::BADTXT),
            _ => ("?", bu::FAINT),
        }
    }

    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let mut count = Txt::<96>::new();
        count
            .num(self.all as u64)
            .push(" · ")
            .push(tr(S::DbInfo))
            .push(" ")
            .num(self.with_info as u64);
        let mut hs = [("", ""); 12];
        let nk = bu::keys(tr(S::DbKeys), &mut hs);
        let (kind_name, path, msx) = KINDS[self.kind];
        let f = bu::frame(
            c,
            k,
            1000,
            700,
            tr(S::MbDbWin),
            path,
            count.as_str(),
            &hs[..nk],
        );
        let x = f.x + p(16);
        let w = f.w.saturating_sub(p(32));
        let text = |c: &mut Canvas<'_>,
                    face: Face,
                    x: u32,
                    y: u32,
                    h: u32,
                    s: &str,
                    color: [u8; 3],
                    max: u32| {
            uifont::draw(c, face, x, y, h, s, p(14), color, max);
        };
        // 찾기·보기
        let mut y = f.body_y + p(12);
        let vw = p(220);
        bu::boxed(
            c,
            x,
            y,
            w - 2 * (vw + p(10)),
            p(34),
            p(8),
            t,
            bu::CHIPLINE,
            bu::DARK,
        );
        let (s, col) = if self.search.is_empty() {
            (tr(S::DbSearch), bu::FAINT)
        } else {
            (self.search.as_str(), bu::TEXT)
        };
        text(
            c,
            Face::Regular,
            x + p(12),
            y,
            p(34),
            s,
            col,
            w - 2 * vw - p(50),
        );
        let kx = x + w - 2 * vw - p(10);
        let mut kind = Txt::<64>::new();
        kind.push(tr(S::DbKind)).push(": ").push(tr(kind_name));
        bu::boxed(c, kx, y, vw, p(34), p(8), t, bu::CHIPLINE, bu::CHIP);
        text(
            c,
            Face::Regular,
            kx + p(12),
            y,
            p(34),
            kind.as_str(),
            bu::ACC,
            vw - p(20),
        );
        self.hits.buttons[4] = (kx, y, vw, p(34));
        let vx = x + w - vw;
        let mut view = Txt::<64>::new();
        view.push(tr(S::DbView))
            .push(": ")
            .push(tr(VIEWS[self.view]));
        bu::boxed(c, vx, y, vw, p(34), p(8), t, bu::CHIPLINE, bu::CHIP);
        text(
            c,
            Face::Regular,
            vx + p(12),
            y,
            p(34),
            view.as_str(),
            bu::TEXT,
            vw - p(20),
        );
        self.hits.buttons[3] = (vx, y, vw, p(34));
        y += p(42);
        // 목록
        let col_x = |i: u32| x + p(350 + 62 * i);
        let (date_x, src_x) = (x + p(700), x + p(866));
        let dated = self.kind < MAIN;
        // 제목·날짜 머리: 누르면 그 기준으로 정렬 (지금 기준에는 ▲ 오름 · ▼ 내림)
        let head = |s: S, col: u8| {
            let mut t = Txt::<48>::new();
            t.push(tr(s));
            if self.sort == col {
                t.push(if self.asc { " ▲" } else { " ▼" });
            }
            t
        };
        let (gh, dh) = (head(S::DbGame, 1), head(S::DbDate, 2));
        text(
            c,
            Face::Regular,
            x + p(12),
            y,
            p(24),
            gh.as_str(),
            if self.sort == 1 { bu::ACC } else { bu::MUTED },
            p(300),
        );
        self.hits.heads = [(x, y, p(200), p(24)), (0, 0, 0, 0)];
        for (i, name) in gamedb::TIERS
            .iter()
            .enumerate()
            .take(if msx { 4 } else { 1 })
        {
            text(
                c,
                Face::Regular,
                col_x(i as u32),
                y,
                p(24),
                if msx { name } else { tr(S::DbRuns) },
                bu::MUTED,
                p(60),
            );
        }
        if msx {
            text(
                c,
                Face::Regular,
                col_x(4),
                y,
                p(24),
                tr(S::DbSound),
                bu::MUTED,
                p(90),
            );
        }
        if dated {
            text(
                c,
                Face::Regular,
                date_x,
                y,
                p(24),
                dh.as_str(),
                if self.sort == 2 { bu::ACC } else { bu::MUTED },
                p(150),
            );
            self.hits.heads[1] = (date_x, y, p(150), p(24));
        }
        text(
            c,
            Face::Regular,
            src_x,
            y,
            p(24),
            tr(S::DbSrc),
            bu::MUTED,
            p(60),
        );
        y += p(26);
        let rh = p(30);
        self.hits.rows = (x, y, w, rh * VIS as u32);
        let xml = doc!(self);
        if self.shown == 0 {
            text(
                c,
                Face::Regular,
                x + p(12),
                y,
                rh,
                tr(S::DbNone),
                bu::MUTED,
                w,
            );
        }
        for line in 0..VIS {
            let i = self.top + line;
            let Some(at) = self.at(i) else { break };
            let r = gamedb::row(xml, at);
            let ry = y + rh * line as u32;
            let on = i == self.sel;
            if on {
                status::rrect(c, x, ry, w, rh - t, p(7), bu::SEL);
                status::rrect(c, x, ry + p(5), p(4), rh - p(10), p(2), bu::ACC);
            }
            let mut name = [0u8; 200];
            let n = gamedb::unescape(r.title, &mut name);
            text(
                c,
                Face::Regular,
                x + p(12),
                ry,
                rh,
                core::str::from_utf8(&name[..n]).unwrap_or(""),
                if on { bu::ACC } else { bu::TEXT },
                p(330),
            );
            let e = r.entry.unwrap_or(Entry::NONE);
            for (m, &v) in e.machines.iter().enumerate().take(if msx { 4 } else { 1 }) {
                let (s, col) = Self::mark(v);
                text(
                    c,
                    Face::Bold,
                    col_x(m as u32) + p(18),
                    ry,
                    rh,
                    s,
                    col,
                    p(30),
                );
            }
            let mut sb = [0u8; 48];
            let n = gamedb::sound_names(e.sound, &mut sb);
            if msx {
                text(
                    c,
                    Face::Regular,
                    col_x(4),
                    ry,
                    rh,
                    if n == 0 {
                        "-"
                    } else {
                        core::str::from_utf8(&sb[..n]).unwrap_or("")
                    },
                    bu::MUTED,
                    p(90),
                );
            }
            if dated {
                let mut d = [0u8; 16];
                let dn = gamedb::date_text(r.date, &mut d);
                text(
                    c,
                    Face::Regular,
                    date_x,
                    ry,
                    rh,
                    if dn == 0 {
                        "-"
                    } else {
                        core::str::from_utf8(&d[..dn]).unwrap_or("")
                    },
                    bu::MUTED,
                    p(150),
                );
            }
            text(
                c,
                Face::Regular,
                src_x,
                ry,
                rh,
                tr(if r.added { S::DbAdded } else { S::DbOrig }),
                bu::FAINT,
                p(60),
            );
        }
        bu::bar(
            c,
            k,
            x + w - p(4),
            y,
            rh * VIS as u32,
            self.top,
            VIS,
            self.shown,
        );
        y += rh * VIS as u32 + p(10);
        let mut bx = x;
        for (i, (key, label)) in [
            ("Ins", S::DbAddNow),
            ("Enter", S::DbEdit),
            ("Del", S::DbDel),
        ]
        .into_iter()
        .enumerate()
        {
            let bw = bu::button(c, k, bx, y, key, tr(label), i == 1);
            self.hits.buttons[i] = (bx, y, bw, p(38));
            bx += bw + p(12);
        }
        if let Some(m) = self.msg {
            text(
                c,
                Face::Regular,
                bx + p(8),
                y,
                p(38),
                tr(m),
                if matches!(m, S::DbFull | S::DbNogame | S::DbNofile | S::MbDbFail) {
                    bu::BADTXT
                } else {
                    bu::OK
                },
                (x + w).saturating_sub(bx + p(8)),
            );
        }
        if self.editing {
            self.draw_popup(c, &k);
        }
    }

    /// 선택한 줄의 수정 팝업
    fn draw_popup(&mut self, c: &mut Canvas<'_>, k: &Scale) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let Some(at) = self.at(self.sel) else { return };
        let msx = KINDS[self.kind].2;
        let text = |c: &mut Canvas<'_>,
                    face: Face,
                    x: u32,
                    y: u32,
                    h: u32,
                    s: &str,
                    color: [u8; 3],
                    max: u32| {
            uifont::draw(c, face, x, y, h, s, p(14), color, max);
        };
        let (pw, ph) = (p(760), p(300));
        let (x, y) = (c.w.saturating_sub(pw) / 2, c.h.saturating_sub(ph) / 2);
        bu::boxed(c, x, y, pw, ph, p(12), t * 2, bu::ACC, bu::DARK);
        let r = gamedb::row(doc!(self), at);
        let mut name = [0u8; 200];
        let n = gamedb::unescape(r.title, &mut name);
        text(
            c,
            Face::Semi,
            x + p(20),
            y + p(12),
            p(28),
            core::str::from_utf8(&name[..n]).unwrap_or(""),
            bu::TEXT,
            pw - p(40),
        );
        let mut info = Txt::<200>::new();
        for part in [r.company, r.year, r.ty] {
            let mut b = [0u8; 80];
            let n = gamedb::unescape(part, &mut b);
            if n > 0 {
                if !info.is_empty() {
                    info.push(" · ");
                }
                info.push(core::str::from_utf8(&b[..n]).unwrap_or(""));
            }
        }
        text(
            c,
            Face::Regular,
            x + p(20),
            y + p(42),
            p(22),
            info.as_str(),
            bu::MUTED,
            pw - p(40),
        );
        self.hits.pop = Default::default();
        self.hits.opts = Default::default();
        let edge = |on: bool| {
            if on {
                (t * 2, bu::ACC)
            } else {
                (t, bu::CHIPLINE)
            }
        };
        for (row, label) in [S::DbMachine, S::DbSound]
            .into_iter()
            .enumerate()
            .take(if msx { 2 } else { 1 })
        {
            let ry = y + p(80 + 44 * row as u32);
            text(
                c,
                Face::Regular,
                x + p(20),
                ry,
                p(34),
                tr(label),
                bu::MUTED,
                p(70),
            );
            for i in 0..if msx { 4 } else { 1 } {
                let cell = row * 4 + i;
                let r = (x + p(100 + 162 * i as u32), ry, p(150), p(34));
                let (lt, line) = edge(self.cell == cell);
                bu::boxed(c, r.0, r.1, r.2, r.3, p(7), lt, line, bu::CHIP);
                if row == 0 {
                    let (s, col) = Self::mark(self.draft.machines[i]);
                    text(
                        c,
                        Face::Regular,
                        r.0 + p(12),
                        r.1,
                        r.3,
                        if msx { gamedb::TIERS[i] } else { tr(S::DbRuns) },
                        bu::TEXT,
                        p(100),
                    );
                    text(c, Face::Bold, r.0 + r.2 - p(28), r.1, r.3, s, col, p(24));
                } else {
                    let has = self.draft.sound & gamedb::SOUNDS[i].0 != 0;
                    text(
                        c,
                        Face::Regular,
                        r.0 + p(12),
                        r.1,
                        r.3,
                        gamedb::SOUNDS[i].2,
                        if has { bu::TEXT } else { bu::FAINT },
                        p(110),
                    );
                    if has {
                        text(
                            c,
                            Face::Bold,
                            r.0 + r.2 - p(28),
                            r.1,
                            r.3,
                            tr(S::DbMarkOk),
                            bu::OK,
                            p(24),
                        );
                    }
                }
                self.hits.pop[cell] = r;
            }
        }
        let dy = y + p(176);
        let drop = (x + p(100), dy, p(312), p(34));
        if self.kind < MAIN {
            text(
                c,
                Face::Regular,
                x + p(20),
                dy,
                p(34),
                tr(S::DbClass),
                bu::MUTED,
                p(70),
            );
            let (lt, line) = edge(self.cell == DROP);
            bu::boxed(c, drop.0, drop.1, drop.2, drop.3, p(7), lt, line, bu::CHIP);
            text(
                c,
                Face::Regular,
                drop.0 + p(12),
                dy,
                drop.3,
                tr(KINDS[self.draft_kind].0),
                bu::TEXT,
                drop.2 - p(50),
            );
            text(
                c,
                Face::Regular,
                drop.0 + drop.2 - p(30),
                dy,
                drop.3,
                "▼",
                bu::MUTED,
                p(24),
            );
            self.hits.pop[DROP] = drop;
        }
        let by = y + ph - p(54);
        let mut bx = x + p(20);
        for (i, label) in [(SAVE, S::DbSave), (CLEAR, S::DbDel), (CANCEL, S::DbCancel)] {
            let r = (bx, by, p(160), p(38));
            let on = self.cell == i;
            bu::boxed(
                c,
                r.0,
                r.1,
                r.2,
                r.3,
                p(8),
                if on { t * 2 } else { t },
                if on { bu::ACC } else { bu::CHIPLINE },
                if on { bu::SEL } else { bu::CHIP },
            );
            text(
                c,
                Face::Regular,
                r.0 + p(16),
                r.1,
                r.3,
                tr(label),
                if on { bu::ACC } else { bu::TEXT },
                r.2 - p(24),
            );
            self.hits.pop[i] = r;
            bx += p(172);
        }
        // 펼친 목록은 다른 것 위에
        if let Some(on) = self.drop {
            let h = p(34);
            bu::boxed(
                c,
                drop.0,
                dy + h,
                drop.2,
                h * MAIN as u32 + p(8),
                p(7),
                t,
                bu::ACC,
                bu::DARK,
            );
            for i in 0..MAIN {
                let r = (
                    drop.0 + p(4),
                    dy + h + p(4) + h * i as u32,
                    drop.2 - p(8),
                    h,
                );
                if i == on {
                    status::rrect(c, r.0, r.1, r.2, r.3, p(6), bu::SEL);
                }
                text(
                    c,
                    Face::Regular,
                    r.0 + p(10),
                    r.1,
                    r.3,
                    tr(KINDS[i].0),
                    if i == on { bu::ACC } else { bu::TEXT },
                    r.2 - p(16),
                );
                self.hits.opts[i] = r;
            }
        }
    }
}

impl ToolWin for GameDbWin<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::GAMEDB
    }
    fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32, _h: &dyn ToolHost) -> Rect {
        if uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        // 글꼴 파일이 없을 때: 제목과 지금 줄만
        let (x, y, w, h) = frame(c, f, sc, 640, 200, tr(S::MbDbWin));
        if let Some(at) = self.at(self.sel) {
            let mut name = [0u8; 200];
            let n = gamedb::unescape(gamedb::title_at(doc!(self), at), &mut name);
            let mut m = Txt::<64>::new();
            m.push(core::str::from_utf8(&self.draft.machines).unwrap_or(""));
            row(
                c,
                f,
                sc,
                x + 8 * sc,
                y + (f.height + 12) * sc,
                w - 16 * sc,
                true,
                core::str::from_utf8(&name[..n]).unwrap_or(""),
                m.as_str(),
                crate::overlay::TEXT,
            );
        }
        (x, y, w, h)
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        self.msg = None;
        if self.editing {
            self.popup_key(code, h);
            return Flow::Stay;
        }
        match code {
            K_ESC if !self.search.is_empty() => {
                self.search.clear();
                self.filter();
            }
            K_ESC => return Flow::Close,
            K_UP | K_DOWN | K_PGUP | K_PGDN | K_HOME | K_END => {
                let last = self.shown.saturating_sub(1);
                let to = match code {
                    K_UP => self.sel.saturating_sub(1),
                    K_DOWN => self.sel + 1,
                    K_PGUP => self.sel.saturating_sub(VIS),
                    K_PGDN => self.sel + VIS,
                    K_HOME => 0,
                    _ => last,
                };
                self.select(to);
            }
            K_ENTER | K_TAB => self.open(),
            K_INS => self.add_current(),
            K_DEL => self.apply(None, h),
            K_F2 => self.next_view(),
            // 정렬: 이름순 → 날짜순 → 이름순 … (날짜가 없는 종류는 이름순의 차례만 뒤집음)
            K_F3 => self.sort_by(if self.sort == 1 && self.kind < MAIN {
                2
            } else {
                1
            }),
            K_F4 => self.next_kind(h),
            K_BACK if !self.search.is_empty() => {
                let mut s = Txt::<32>::new();
                let old = self.search.as_str();
                s.push(&old[..old.len() - 1]);
                self.search = s;
                self.sel = 0;
                self.filter();
            }
            _ => {
                if let Some(ch) = scan_char(code, false) {
                    let mut b = [0u8; 4];
                    self.search.push((ch as char).encode_utf8(&mut b));
                    self.sel = 0;
                    self.filter();
                }
            }
        }
        Flow::Stay
    }

    fn has_mouse(&self) -> bool {
        true
    }

    fn mouse(&mut self, ptr: &Ptr, h: &mut dyn ToolHost) -> Flow {
        if ptr.wheel != 0 && !self.editing {
            let to = (self.sel as i64 - i64::from(ptr.wheel)).max(0) as usize;
            self.select(to);
        }
        if ptr.press & 2 != 0 {
            return self.key(K_ESC, h);
        }
        if ptr.press & 1 == 0 {
            return Flow::Stay;
        }
        self.msg = None;
        if self.editing {
            self.popup_click(ptr, h);
            return Flow::Stay;
        }
        let rows = self.hits.rows;
        if let Some(i) = self.hits.heads.iter().position(|&r| inside(r, ptr)) {
            self.sort_by(i as u8 + 1);
        } else if inside(rows, ptr) && rows.3 >= VIS as u32 {
            let line = (ptr.y.max(0) as u32 - rows.1) / (rows.3 / VIS as u32);
            // 선택한 줄을 다시 누르면 팝업
            if self.top + line as usize == self.sel {
                self.open();
            } else {
                self.select(self.top + line as usize);
            }
        } else if let Some(i) = self.hits.buttons.iter().position(|&r| inside(r, ptr)) {
            match i {
                0 => self.add_current(),
                1 => self.open(),
                2 => self.apply(None, h),
                3 => self.next_view(),
                _ => self.next_kind(h),
            }
        }
        Flow::Stay
    }
}


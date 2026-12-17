// made in Kim.T.W. 수정일 : 2026-12-05
//! 롬 종류(매퍼) 고르기 풀다운 (9.0.23 `rt_dd_open_for` — 종류별로 묶은 목록) + 탐색기에서 사용자가 고른 종류 기억표.
//!
//! 쓰임 둘: ① 탐색기에서 F3 = 고른 롬의 종류를 직접 고름(`user_type`, 목록에 `종류*` 로 표시, F5 = 자동 판별로 되돌림)
//! ② DB 에 없는 롬(32 KiB 초과 2 MiB 이하)을 꽂을 때 종류를 묻고 `Databases\x86msx_user_roms.txt` 에 기억(9.0.23 `ask_pend`·`usrdb_add`, 대조 점검 62번).
//! 키는 USB HID 사용 번호(`shell::menu::K_*`)다.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::menu::{K_DOWN, K_ENTER, K_ESC, K_UP};
use crate::overlay::{BACK, BORDER, Canvas, HELP, NOTE, SEL_BG, SEL_TEXT, TEXT, TITLE_BG, fit};
use msx_core::cart::Mapper;

/// HID 사용 번호: F3·F5·PageUp·PageDown·Keypad Enter
pub const K_F3: u8 = 0x3C;
pub const K_F5: u8 = 0x3E;
const K_PGUP: u8 = 0x4B;
const K_PGDN: u8 = 0x4E;
const K_PAD_ENTER: u8 = 0x58;

/// 9.0.23 `rt_dd_open_for` 의 묶음 (`grp[5][27]`) — 이 목록에 없는 매퍼(RS-232C·HBI-55·X86 Multimedia)는 롬으로는 못 고름
const GROUPS: [(S, &[Mapper]); 5] = {
    use Mapper::*;
    [
        (
            S::TpCatMapper,
            &[
                Ascii8,
                Ascii16,
                Ascii8Sram,
                Ascii16Sram,
                Ascii16X,
                Konami,
                KonamiScc,
                SccPlus,
                EseScc,
                MfrScc,
                MfrSccP,
                FrScc,
                Yamanooto,
                RType,
                HarryFox,
                CrossBlaim,
                LodeRunner,
                Nettou,
                MatraInk,
                Quran,
                Zemina80,
                Zemina90,
                Zemina126,
                GameMaster2,
                Neo8,
                Neo16,
            ],
        ),
        (S::TpCatPlain, &[Plain]),
        (S::TpCatRam, &[MegaRam, Ram, EseRam]),
        (S::TpCatSound, &[FmPac, Pac, FsCa1, Sfg]),
        (
            S::TpCatDisk,
            &[
                Dos2, Sunrise, BeerIde, Gide, Gouda, MegaScsi, WaveScsi, Vhd, Net,
            ],
        ),
    ]
};

/// 목록 줄 수 (묶음 제목 5 + 매퍼)
pub const ROWS: usize = {
    let mut n = 0;
    let mut i = 0;
    while i < GROUPS.len() {
        n += 1 + GROUPS[i].1.len();
        i += 1;
    }
    n
};

/// 줄 하나: 묶음 제목 또는 매퍼
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    Head(S),
    Map(Mapper),
}

/// `i` 번째 줄
pub fn row(i: usize) -> Row {
    let mut k = i;
    for (head, maps) in GROUPS {
        if k == 0 {
            return Row::Head(head);
        }
        k -= 1;
        if k < maps.len() {
            return Row::Map(maps[k]);
        }
        k -= maps.len();
    }
    Row::Head(S::TpCatMapper)
}

/// 목록에서 보일 이름 (9.0.23: 일반 롬은 "ROM", 나머지는 `cart_mapper_name`)
pub fn label(m: Mapper) -> &'static str {
    if m == Mapper::Plain { "ROM" } else { m.name() }
}

fn row_of(m: Mapper) -> Option<usize> {
    (0..ROWS).find(|&i| row(i) == Row::Map(m))
}

/// 키 하나를 처리한 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    None,
    Chosen(Mapper),
    Cancel,
}

/// 풀다운
pub struct TypePick {
    /// 선택한 줄 (늘 매퍼 줄)
    sel: usize,
    top: usize,
    /// 모르는 롬을 꽂으며 묻는 중 (안내 글을 보임)
    ask: bool,
}

/// 한 번에 보이는 줄 수
const VIS: usize = 14;

impl TypePick {
    /// `cur` = 처음 고를 종류 (자동 판별 값이나 이미 고른 값). 목록에 없으면 첫 매퍼
    pub fn new(cur: Mapper, ask: bool) -> Self {
        let sel = row_of(cur).unwrap_or(1);
        let mut w = Self { sel, top: 0, ask };
        w.scroll();
        w
    }

    pub fn selected(&self) -> Mapper {
        match row(self.sel) {
            Row::Map(m) => m,
            Row::Head(_) => Mapper::Plain,
        }
    }

    fn scroll(&mut self) {
        // 선택 줄 바로 위가 묶음 제목이면 그것도 보이게 (9.0.23 `dd_top`)
        let want_top = if self.sel > 0 && matches!(row(self.sel - 1), Row::Head(_)) {
            self.sel - 1
        } else {
            self.sel
        };
        if want_top < self.top {
            self.top = want_top;
        }
        if self.sel >= self.top + VIS {
            self.top = self.sel + 1 - VIS;
        }
    }

    fn step(&mut self, down: bool, n: usize) {
        for _ in 0..n {
            let mut i = self.sel;
            loop {
                i = if down {
                    (i + 1) % ROWS
                } else {
                    (i + ROWS - 1) % ROWS
                };
                if matches!(row(i), Row::Map(_)) {
                    break;
                }
            }
            self.sel = i;
        }
        self.scroll();
    }

    pub fn key(&mut self, code: u8) -> Event {
        match code {
            K_UP => self.step(false, 1),
            K_DOWN => self.step(true, 1),
            K_PGUP => self.step(false, VIS - 1),
            K_PGDN => self.step(true, VIS - 1),
            K_ENTER | K_PAD_ENTER => return Event::Chosen(self.selected()),
            K_ESC => return Event::Cancel,
            _ => {}
        }
        Event::None
    }

    /// 화면 가운데에 그린다(배율 `sc`). 그린 사각형 `(x, y, w, h)`
    /// `anchor` = 새 모양 풀다운을 펼칠 자리 (`browse_ui::draw_types`)
    pub fn draw(
        &self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        anchor: Option<(u32, u32, u32)>,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            // 새 모양 (글꼴을 풀어 둔 실행에서)
            let line = |k: usize| {
                let i = self.top + k;
                (i < ROWS).then(|| match row(i) {
                    Row::Head(h) => (tr(h), true, false),
                    Row::Map(m) => (label(m), false, i == self.sel),
                })
            };
            return crate::browse_ui::draw_types(c, VIS, &line, self.ask, anchor);
        }
        let lh = f.height;
        let widest = (0..ROWS)
            .map(|i| match row(i) {
                Row::Head(h) => f.text_width(tr(h)) + 16,
                Row::Map(m) => f.text_width(label(m)) + 28,
            })
            .chain([
                f.text_width(tr(S::TpTitle)),
                f.text_width(tr(S::TpKeys)),
                if self.ask {
                    f.text_width(tr(S::TpAsk))
                } else {
                    0
                },
            ])
            .max()
            .unwrap_or(0);
        let w = ((widest + 40) * sc).min(c.w);
        let h = ((lh + 4) + if self.ask { lh + 4 } else { 0 } + 8 + lh * VIS as u32 + 8 + lh + 8)
            .saturating_mul(sc)
            .min(c.h);
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let lim = (w / sc).saturating_sub(16);
        c.fill_rect(x, y, w, h, BACK);
        c.frame(x, y, w, h, BORDER);
        if sc > 1 {
            c.frame(x + 1, y + 1, w - 2, h - 2, BORDER);
        }
        c.fill_rect(x + sc, y + sc, w - 2 * sc, (lh + 4) * sc, TITLE_BG);
        let t = fit(f, tr(S::TpTitle), lim);
        c.text_s(
            f,
            x + (w.saturating_sub(f.text_width(t) * sc)) / 2,
            y + 3 * sc,
            t,
            TEXT,
            None,
            sc,
        );
        let mut ly = y + (lh + 4) * sc;
        if self.ask {
            c.text_s(
                f,
                x + 8 * sc,
                ly + 2 * sc,
                fit(f, tr(S::TpAsk), lim),
                NOTE,
                None,
                sc,
            );
            ly += (lh + 4) * sc;
        }
        ly += 4 * sc;
        for k in 0..VIS {
            let i = self.top + k;
            if i >= ROWS {
                break;
            }
            let yy = ly + k as u32 * lh * sc;
            match row(i) {
                Row::Head(hd) => {
                    c.text_s(f, x + 8 * sc, yy, fit(f, tr(hd), lim), HELP, None, sc);
                }
                Row::Map(m) => {
                    let on = i == self.sel;
                    if on {
                        c.fill_rect(x + 6 * sc, yy, w - 12 * sc, lh * sc, SEL_BG);
                    }
                    c.text_s(
                        f,
                        x + 20 * sc,
                        yy,
                        fit(f, label(m), lim),
                        if on { SEL_TEXT } else { TEXT },
                        None,
                        sc,
                    );
                }
            }
        }
        let ky = y + h - (lh + 6) * sc;
        c.text_s(
            f,
            x + 8 * sc,
            ky,
            fit(f, tr(S::TpKeys), lim),
            HELP,
            None,
            sc,
        );
        (x, y, w, h)
    }
}

/// 탐색기에서 사용자가 고른 종류 (9.0.23 `FeDirEntry::user_type` + `type` — 이 판은 파일 경로로 기억, 8 개까지 오래된 것부터 밀어냄)
pub struct UserTypes {
    path: [[u8; io_svc::PATH_MAX]; Self::N],
    len: [u16; Self::N],
    mapper: [Option<Mapper>; Self::N],
    next: usize,
}

impl Default for UserTypes {
    fn default() -> Self {
        Self::new()
    }
}

impl UserTypes {
    pub const N: usize = 8;

    pub const fn new() -> Self {
        Self {
            path: [[0; io_svc::PATH_MAX]; Self::N],
            len: [0; Self::N],
            mapper: [None; Self::N],
            next: 0,
        }
    }

    fn slot(&self, path: &str) -> Option<usize> {
        (0..Self::N).find(|&i| {
            self.mapper[i].is_some() && &self.path[i][..usize::from(self.len[i])] == path.as_bytes()
        })
    }

    /// 이 파일에 고른 종류
    pub fn get(&self, path: &str) -> Option<Mapper> {
        self.slot(path).and_then(|i| self.mapper[i])
    }

    /// 종류를 고른다 (같은 파일이면 덮음)
    pub fn set(&mut self, path: &str, m: Mapper) {
        if path.len() > io_svc::PATH_MAX {
            return;
        }
        let i = self.slot(path).unwrap_or_else(|| {
            let i = self.next;
            self.next = (self.next + 1) % Self::N;
            i
        });
        self.path[i][..path.len()].copy_from_slice(path.as_bytes());
        self.len[i] = path.len() as u16;
        self.mapper[i] = Some(m);
    }

    /// 자동 판별로 되돌린다 (9.0.23 F5)
    pub fn clear(&mut self, path: &str) {
        if let Some(i) = self.slot(path) {
            self.mapper[i] = None;
        }
    }

    /// 폴더 `dir` 안에서 고른 것: `f(파일 이름, 종류)` 를 차례로
    pub fn in_dir(&self, dir: &str, mut f: impl FnMut(&str, Mapper)) {
        for i in 0..Self::N {
            let Some(m) = self.mapper[i] else { continue };
            let p = core::str::from_utf8(&self.path[i][..usize::from(self.len[i])]).unwrap_or("");
            let (d, name) = p.rsplit_once('/').unwrap_or(("", p));
            if d == dir {
                f(name, m);
            }
        }
    }
}


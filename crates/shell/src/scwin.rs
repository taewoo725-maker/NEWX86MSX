// made in Kim.T.W. 수정일 : 2026-12-30
//! 단축키 편집기 창 (9.0.23 `fe_tools.inc` `draw_sced`·`sced_key`, 시안 `docs/ui_시안_20261203/Sced.dc.html`):
//! 동작(메뉴 경로)마다 누를 키를 정한다. ↑/↓ 줄 고르기, Enter 새 키 조합 받기(수식 키 + 키), Del 비우기, F5 모두 기본으로, Esc 닫기.
//! 이미 다른 동작이 쓰는 조합이면 "이미 쓰는 키입니다" 를 묻고(Enter 가져오기 / Esc 취소) 예면 그 칸의 키를 빼서 이 줄에 붙인다.
//!
//! 이 파일은 표 [`Shortcuts`] 를 받아 고치는 순수한 부분(`ScWin::key`·`ScWin::mouse`)과 그리기 — 표를 실행 중인 기계에 넣고
//! 설정·글 파일(`Keyboard Config\X86MSX.shortcuts`)에 저장하는 일은 `main.rs` 가 한다(바뀐 표가 `cur.shortcuts` 에 들어가면 자동 저장이 쓴다).
//! 문구는 한·영·일 세 언어([`crate::browse_ui::pick`]), 동작 이름은 9.0.23 `action_name` 과 같은 [`crate::shortcuts::action_name_in`].

use crate::act::Act;
use crate::browse::scroll;
use crate::browse_ui::{
    ACC, CHIP, CHIPLINE, DARK, FAINT, HEADBG, LINE, MUTED, ON_ACC, SEL, SHADOW, Scale, TEXT, bar,
    boxed, card_rect, frame, pick, rect,
};
use crate::font::Font;
use crate::keys::{mod_bit_of, vk_of};
use crate::lang::{S, tr};
use crate::overlay::Canvas;
use crate::shortcuts::{DEF, N, NAME_MAX, Shortcuts, action_name_in, combo_name};
use crate::status;
use crate::toolwin::{Ptr, Txt};
use crate::uifont::{self, Face};

/// 세트 1 키 번호 (확장 키는 + 0x80) — 창 키 처리가 보는 키
const K_ESC: u8 = 0x01;
const K_ENTER: [u8; 2] = [0x1C, 0x9C];
const K_Y: u8 = 0x15;
const K_N: u8 = 0x31;
const K_UP: [u8; 2] = [0xC8, 0x48];
const K_DOWN: [u8; 2] = [0xD0, 0x50];
const K_PGUP: [u8; 2] = [0xC9, 0x49];
const K_PGDN: [u8; 2] = [0xD1, 0x51];
const K_HOME: u8 = 0xC7;
const K_END: u8 = 0xCF;
const K_DEL: u8 = 0xD3;
const K_F5: u8 = 0x3F;
const K_F2: u8 = 0x3C;
const K_F3: u8 = 0x3D;
const K_F4: u8 = 0x3E;

/// 편집기에 줄로 보이는가: 쓰지 않는 칸(`Act::None`)만 안 보임
fn shown(a: Act) -> bool {
    a != Act::None
}

/// 같은 종류끼리 모아 보이는 묶음 (9.0.23 `sced_cat` — 저장 순서는 그대로, 보이는 차례만 바꿈)
fn cat(a: Act) -> u8 {
    use Act::*;
    match a {
        RunPause | HardReset | SoftReset | FullReset | ResetCtrl => 0,
        SpeedNormal | SpeedUp | SpeedDown | SpeedMax | Speed2x | Speed4x | TurboHold => 1,
        VolUp | VolDown | Mute | Stereo | AudioRec => 2,
        CartInsert(_) | CartEject(_) | ResetAfterInsert | Slots | SpecialKind(..)
        | DbRegister(_) => 3,
        DiskInsert(_) | DiskDir(_) | DiskEject(_) | DiskNext(_) | DiskWp(_) | DiskResetAfter
        | Disks => 4,
        TapeInsert | TapeEject | TapeRewind | TapeNew | TapePos(_) | TapeWin | TapeCard => 5,
        QuickLoad | QuickSave | StateLoad | StateSave => 6,
        Screenshot | VidRec | IconsToggle | SprToggle => 7,
        PrnOff | PrnText | PrnRaw | PrnEnd | PrnView | PrnTear | PrnPop(_) => 8,
        Menu | PropsEmu | PropsMix | LineMix | PropsKb | PropsVideo | PropsEffects | PropsSound
        | PropsOutput | PropsMidi | Diag | About | LangMenu | MachineEdit | ScEdit | Media | DiskCopy => 9,
        Exit | Reboot => 11,
        _ => 10,
    }
}

/// 보이는 줄의 표 칸 번호를 묶음 차례로 `out` 에 담고 줄 수를 돌려준다
pub fn rows(out: &mut [u8; N]) -> usize {
    let mut n = 0;
    for c in 0..=11u8 {
        // 묶음 안에서는 창을 여는 줄(F6·F7·F8), 다음 디스크 A·B, 나머지 차례
        for rank in 0..3u8 {
            for (i, d) in DEF.iter().enumerate() {
                let r = match d.2 {
                    Act::Slots | Act::Disks | Act::TapeWin => 0,
                    Act::DiskNext(_) => 1,
                    _ => 2,
                };
                if shown(d.2) && cat(d.2) == c && r == rank {
                    out[n] = i as u8;
                    n += 1;
                }
            }
        }
    }
    n
}

/// 같은 조합 `(vk, mods)` 를 이미 쓰는, 보이는 다른 칸 (앞에서부터 첫 칸)
fn used_by(tab: &Shortcuts, i: usize, vk: u8, mods: u8) -> Option<usize> {
    (0..N).find(|&j| j != i && tab.tab[j] == (vk, mods) && shown(DEF[j].2))
}

/// 잠깐 보이는 알림 (머리 오른쪽 칩에 — 다음 키를 누르면 사라짐)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Note {
    None,
    Changed,
    Cleared,
    Defaults,
    /// 프리셋을 적용함 (번호)
    Preset(u8),
}

/// 겹친 키를 물을 때: 그 키를 쓰던 칸, 붙일 줄(표 칸), 조합
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ask {
    pub from: usize,
    pub row: usize,
    pub vk: u8,
    pub mods: u8,
}

/// 키·마우스 한 번의 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ev {
    /// 바뀐 것 없음
    None,
    /// 다시 그릴 것 (표는 그대로)
    Redraw,
    /// 표가 바뀜 (다시 그리고, 부르는 쪽이 기계·설정에 넣음)
    Changed,
    /// 닫기
    Close,
}

/// 줄 목록이 마지막으로 그려진 자리 `(x, 폭, 첫 줄 y, 줄 높이, 보이는 줄 수)` (마우스 맞춤용)
type Geo = (u32, u32, u32, u32, usize);

/// 단축키 편집기 창의 상태
pub struct ScWin {
    /// 고른 줄 (보이는 줄 차례)
    sel: usize,
    top: usize,
    /// 새 키 조합을 기다리는 중
    cap: bool,
    ask: Option<Ask>,
    note: Note,
    geo: Geo,
    /// 묻는 상자의 두 단추 자리 (가져오기, 취소) `(x, y, 폭, 높이)`
    ask_hit: [(u32, u32, u32, u32); 2],
    /// 프리셋 카드 세 장의 자리 (마우스 맞춤용)
    cards: [(u32, u32, u32, u32); crate::shortcuts::PRESETS],
}

impl Default for ScWin {
    fn default() -> Self {
        Self::new()
    }
}

impl ScWin {
    pub const fn new() -> Self {
        Self {
            sel: 0,
            top: 0,
            cap: false,
            ask: None,
            note: Note::None,
            geo: (0, 0, 0, 0, 0),
            ask_hit: [(0, 0, 0, 0); 2],
            cards: [(0, 0, 0, 0); crate::shortcuts::PRESETS],
        }
    }

    /// 새 조합을 기다리는 중인가 (그동안은 단축키도 그 키로 — 부르는 쪽이 단축키 거르개를 끔)
    pub fn capturing(&self) -> bool {
        self.cap
    }

    /// 겹친 키를 묻는 중인가
    pub fn asking(&self) -> Option<Ask> {
        self.ask
    }

    pub fn note(&self) -> Note {
        self.note
    }

    /// 줄 `i`(표 칸)에 조합을 붙인다: 같은 조합을 쓰는 줄이 있으면 물을 준비만 하고(표는 그대로), 없으면 붙임
    fn assign(&mut self, tab: &mut Shortcuts, i: usize, vk: u8, mods: u8) -> Ev {
        if let Some(from) = used_by(tab, i, vk, mods) {
            self.ask = Some(Ask {
                from,
                row: i,
                vk,
                mods,
            });
            return Ev::Redraw;
        }
        // 안 보이는 칸·빈 칸에 남은 같은 키는 말없이 지움 (`set` 이 빈 칸은 지우고, 안 보이는 칸은 여기서)
        for (j, t) in tab.tab.iter_mut().enumerate() {
            if j != i && *t == (vk, mods) && !shown(DEF[j].2) {
                t.0 = 0;
            }
        }
        match tab.set(i, vk, mods) {
            Ok(()) => {
                self.note = Note::Changed;
                Ev::Changed
            }
            Err(from) => {
                self.ask = Some(Ask {
                    from,
                    row: i,
                    vk,
                    mods,
                });
                Ev::Redraw
            }
        }
    }

    /// 묻는 상자의 "예": 쓰던 칸의 키를 빼고 이 줄에 붙임 (같은 조합이 더 남아 있으면 그것도 비움)
    fn take(&mut self, tab: &mut Shortcuts, a: Ask) -> Ev {
        tab.take(a.from, a.row, a.vk, a.mods);
        for (j, t) in tab.tab.iter_mut().enumerate() {
            if j != a.row && *t == (a.vk, a.mods) {
                t.0 = 0;
            }
        }
        self.ask = None;
        self.note = Note::Changed;
        Ev::Changed
    }

    /// 프리셋 `n` 을 표 전체에 적용한다 (이미 같으면 알림만)
    fn apply_preset(&mut self, tab: &mut Shortcuts, n: usize) -> Ev {
        let was = *tab;
        *tab = Shortcuts::preset(n);
        self.note = Note::Preset(n as u8);
        if was != *tab { Ev::Changed } else { Ev::Redraw }
    }

    /// 키 하나 (`key` = 세트 1 번호, 확장 키 + 0x80 — `poll_raw` 가 주는 눌림) 와 그때 눌려 있는 수식 키 `mods`.
    /// 새 조합을 기다리는 중이면 수식 키가 아닌 다음 키가 조합이 된다 (Esc 만 누르면 그만둠)
    pub fn key(&mut self, tab: &mut Shortcuts, key: u8, mods: u8) -> Ev {
        let had = core::mem::replace(&mut self.note, Note::None) != Note::None;
        match self.key_in(tab, key, mods) {
            Ev::None if had => Ev::Redraw,
            ev => ev,
        }
    }

    fn key_in(&mut self, tab: &mut Shortcuts, key: u8, mods: u8) -> Ev {
        let mut idx = [0u8; N];
        let n = rows(&mut idx);
        self.sel = self.sel.min(n.saturating_sub(1));
        if let Some(a) = self.ask {
            // 묻는 중: Enter·Y = 가져오기, Esc·N = 취소 (9.0.23 `sced_key`)
            if K_ENTER.contains(&key) || key == K_Y {
                return self.take(tab, a);
            }
            if key == K_ESC || key == K_N {
                self.ask = None;
                return Ev::Redraw;
            }
            return Ev::None;
        }
        if self.cap {
            if mod_bit_of(usize::from(key)) != 0 {
                return Ev::None; // 수식 키만 눌린 동안은 기다림
            }
            if key == K_ESC && mods == 0 {
                self.cap = false;
                return Ev::Redraw;
            }
            let vk = vk_of(usize::from(key), mods);
            if vk == 0 {
                return Ev::None; // 단축키로 못 쓰는 키
            }
            self.cap = false;
            return match idx[..n].get(self.sel) {
                Some(&i) => self.assign(tab, usize::from(i), vk, mods),
                None => Ev::Redraw,
            };
        }
        let before = self.sel;
        match key {
            K_ESC => return Ev::Close,
            k if K_UP.contains(&k) => self.sel = self.sel.saturating_sub(1),
            k if K_DOWN.contains(&k) => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
            k if K_PGUP.contains(&k) => self.sel = self.sel.saturating_sub(10),
            k if K_PGDN.contains(&k) => self.sel = (self.sel + 10).min(n.saturating_sub(1)),
            K_HOME => self.sel = 0,
            K_END => self.sel = n.saturating_sub(1),
            k if K_ENTER.contains(&k) => {
                if n > 0 {
                    self.cap = true;
                    return Ev::Redraw;
                }
            }
            K_DEL => {
                if let Some(&i) = idx[..n].get(self.sel)
                    && tab.tab[usize::from(i)] != (0, 0)
                {
                    tab.tab[usize::from(i)] = (0, 0);
                    self.note = Note::Cleared;
                    return Ev::Changed;
                }
            }
            K_F5 => {
                let was = *tab;
                *tab = Shortcuts::new();
                self.note = Note::Defaults;
                return if was != *tab { Ev::Changed } else { Ev::Redraw };
            }
            K_F2 => return self.apply_preset(tab, 0),
            K_F3 => return self.apply_preset(tab, 1),
            K_F4 => return self.apply_preset(tab, 2),
            _ => {}
        }
        if self.sel == before {
            Ev::None
        } else {
            Ev::Redraw
        }
    }

    /// 마우스 한 번: 가리키면 그 줄을 고르고, 고른 줄을 누르면 Enter, 오른쪽 단추 = Esc, 휠 = ↑/↓.
    /// 묻는 중에는 상자의 단추만 (가져오기 = Enter, 취소·오른쪽 단추 = Esc)
    pub fn mouse(&mut self, tab: &mut Shortcuts, p: &Ptr) -> Ev {
        let (px, py) = (p.x.max(0) as u32, p.y.max(0) as u32);
        let inside =
            |r: (u32, u32, u32, u32)| px >= r.0 && px < r.0 + r.2 && py >= r.1 && py < r.1 + r.3;
        if p.press & 2 != 0 {
            return self.key(tab, K_ESC, 0);
        }
        if self.ask.is_some() {
            if p.press & 1 != 0 {
                if inside(self.ask_hit[0]) {
                    return self.key(tab, K_ENTER[0], 0);
                }
                if inside(self.ask_hit[1]) {
                    return self.key(tab, K_ESC, 0);
                }
            }
            return Ev::None;
        }
        if self.cap {
            return Ev::None;
        }
        if p.press & 1 != 0
            && let Some(k) = self.cards.iter().position(|&r| inside(r))
        {
            return self.apply_preset(tab, k);
        }
        let mut idx = [0u8; N];
        let n = rows(&mut idx);
        let before = self.sel;
        let (x, w, y0, rh, vis) = self.geo;
        if rh != 0 && px >= x && px < x + w && py >= y0 {
            let k = ((py - y0) / rh) as usize;
            let row = self.top + k;
            if k < vis && row < n && (p.moved || p.press & 1 != 0) {
                let was = self.sel == row;
                self.sel = row;
                if was && p.press & 1 != 0 {
                    return self.key(tab, K_ENTER[0], 0);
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
            Ev::Redraw
        }
    }

    /// 그린다. 돌려줌 = 그린 사각형 (팝업이면 카드 자리, 화면을 덮으면 화면 전체)
    pub fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        tab: &Shortcuts,
    ) -> (u32, u32, u32, u32) {
        let mut idx = [0u8; N];
        let n = rows(&mut idx);
        self.sel = self.sel.min(n.saturating_sub(1));
        if uifont::ready() {
            self.draw_new(c, tab, &idx[..n]);
            return card_rect(c);
        }
        self.draw_old(c, f, sc, tab, &idx[..n]);
        (0, 0, c.w, c.h)
    }

    fn title() -> &'static str {
        tr(S::MbShortcutEditor).trim_end_matches('.')
    }

    fn chip(&self, n: usize) -> Txt<48> {
        let mut t = Txt::new();
        match self.note {
            Note::None => {
                t.num(n as u64).push(pick("개 동작", " actions", " 動作"));
            }
            Note::Changed => {
                t.push(pick("키를 바꿨습니다", "Key changed", "キーを設定しました"));
            }
            Note::Cleared => {
                t.push(pick("키를 지웠습니다", "Key cleared", "キーを消しました"));
            }
            Note::Preset(n) => {
                let i = usize::from(n).min(2);
                t.push(pick(
                    ["프리셋: 기본", "프리셋: 게임 안전", "프리셋: 키 최소"][i],
                    ["Preset: Default", "Preset: Game-safe", "Preset: Minimal"][i],
                    ["プリセット: 標準", "プリセット: ゲーム安全", "プリセット: 最小"][i],
                ));
            }
            Note::Defaults => {
                t.push(pick(
                    "모두 기본으로 되돌렸습니다",
                    "All reset to defaults",
                    "初期値にリセットしました",
                ));
            }
        }
        t
    }

    fn draw_new(&mut self, c: &mut Canvas<'_>, tab: &Shortcuts, idx: &[u8]) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let n = idx.len();
        let chip = self.chip(n);
        // 아래 키 줄: 다 아는 키(↑/↓ 고르기·Enter 바꾸기·Del 지우기)는 안내하지 않음
        let hints = [
            ("F2-F4", pick("프리셋", "Preset", "プリセット")),
            ("F5", pick("모두 기본으로", "Reset all", "すべて初期値")),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        let f = frame(
            c,
            k,
            920,
            740,
            Self::title(),
            pick(
                "동작마다 누를 키를 정합니다",
                "Choose the key for each action",
                "動作ごとに押すキーを決めます",
            ),
            chip.as_str(),
            &hints,
        );
        let (lx, lw) = (f.x + p(20), f.w.saturating_sub(p(40)));
        let kx = lx + lw - p(12) - p(260);
        // 칸 이름 줄과 선
        // 프리셋 카드 세 장 (고른 카드는 호박색 테두리, 키를 직접 바꾸면 모두 풀리고 안내 글)
        let sy = f.body_y + p(10);
        uifont::draw(
            c,
            Face::Semi,
            f.x + p(32),
            sy,
            p(16),
            pick("프리셋", "PRESET", "プリセット"),
            p(11),
            ACC,
            p(200),
        );
        let (cy, gap, chh) = (sy + p(22), p(10), p(58));
        let cw = lw.saturating_sub(2 * gap) / 3;
        let cur = tab.preset_of();
        let presets = [
            (
                pick("기본", "Default", "標準"),
                pick("지금 쓰는 표 그대로", "The usual table", "現在の標準表"),
            ),
            (
                pick("게임 안전", "Game-safe", "ゲーム安全"),
                pick("리셋 키를 Ctrl+Shift 로", "Resets need Ctrl+Shift", "リセットは Ctrl+Shift"),
            ),
            (
                pick("키 최소", "Minimal", "最小"),
                pick("메뉴·정지·상태 저장만", "Menu, pause, quick save", "メニュー・停止・保存のみ"),
            ),
        ];
        for (j, (name, desc)) in presets.into_iter().enumerate() {
            let cx = lx + j as u32 * (cw + gap);
            let on = cur == Some(j);
            self.cards[j] = (cx, cy, cw, chh);
            boxed(
                c,
                cx,
                cy,
                cw,
                chh,
                p(10),
                if on { p(2).max(1) } else { t },
                if on { ACC } else { LINE },
                if on { SEL } else { DARK },
            );
            let d = p(14);
            let (dx, dy) = (cx + cw - d - p(12), cy + p(10));
            boxed(c, dx, dy, d, d, d / 2, p(2).max(1), if on { ACC } else { CHIPLINE }, DARK);
            if on {
                status::rrect(c, dx + p(4), dy + p(4), d - p(8), d - p(8), (d - p(8)) / 2, ACC);
            }
            uifont::draw(
                c,
                Face::Semi,
                cx + p(14),
                cy + p(6),
                p(24),
                name,
                p(14),
                if on { ACC } else { TEXT },
                cw.saturating_sub(p(54)),
            );
            uifont::draw(
                c,
                Face::Regular,
                cx + p(14),
                cy + p(32),
                p(18),
                desc,
                p(11),
                if on { TEXT } else { MUTED },
                cw.saturating_sub(p(28)),
            );
        }
        uifont::draw(
            c,
            Face::Regular,
            lx + p(4),
            cy + chh + p(4),
            p(18),
            if cur.is_some() {
                pick(
                    "키를 직접 바꾸면 '사용자 설정'이 됩니다",
                    "Changing a key makes it Custom",
                    "キーを変えると「ユーザー設定」になります",
                )
            } else {
                pick(
                    "사용자 설정 — 카드를 고르면 한 번에 맞춰집니다",
                    "Custom — pick a card to set them all",
                    "ユーザー設定 — カードで一括設定",
                )
            },
            p(11),
            if cur.is_some() { FAINT } else { ACC },
            lw,
        );
        let base = cy + chh + p(4) + p(18) + p(10);
        let ly = base;
        uifont::draw(
            c,
            Face::Semi,
            f.x + p(32),
            ly,
            p(16),
            pick(
                "동작 (메뉴 경로)",
                "ACTION (MENU PATH)",
                "動作 (メニューの場所)",
            ),
            p(11),
            MUTED,
            kx.saturating_sub(f.x + p(44)),
        );
        uifont::draw(
            c,
            Face::Semi,
            kx,
            ly,
            p(16),
            pick("단축키", "SHORTCUT", "ショートカット"),
            p(11),
            MUTED,
            p(260),
        );
        rect(c, lx, base + p(20), lw, t, LINE);
        // 줄
        let (ry0, rh) = (base + p(20) + t + p(8), p(36));
        let vis = ((f.cmd_y.saturating_sub(p(8))).saturating_sub(ry0) / rh).max(1) as usize;
        self.top = scroll(self.sel, self.top, vis, n);
        self.geo = (lx, lw, ry0, rh, vis);
        for r in 0..vis.min(n.saturating_sub(self.top)) {
            let row = self.top + r;
            let i = usize::from(idx[row]);
            let a = DEF[i].2;
            let on = row == self.sel;
            let ry = ry0 + r as u32 * rh;
            if on {
                status::rrect(c, lx, ry, lw, rh, p(8), SEL);
                status::rrect(c, lx, ry + p(6), p(4), rh - p(12), p(2), ACC);
            } else if row > 0
                && row != self.sel + 1
                && cat(DEF[usize::from(idx[row - 1])].2) != cat(a)
            {
                rect(c, lx + p(14), ry, lw.saturating_sub(p(28)), t, LINE); // 종류가 바뀌는 줄 위에 가는 선
            }
            let mut nm = [0u8; NAME_MAX];
            let nn = action_name_in(a, crate::lang::get(), &mut nm);
            let name = core::str::from_utf8(&nm[..nn]).unwrap_or("");
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                lx + p(14),
                ry,
                rh,
                name,
                p(14),
                if on { ACC } else { TEXT },
                kx.saturating_sub(lx + p(24)),
            );
            if on && self.cap && self.ask.is_none() {
                let msg = pick(
                    "키를 누르세요 (Esc 취소)",
                    "Press a key (Esc cancels)",
                    "キーを押してください (Esc で取消)",
                );
                let (ph, mw) = (p(24), uifont::width(Face::Semi, msg, p(12)));
                let pw = (mw + p(24)).min(p(260));
                status::rrect(c, kx, ry + (rh - ph) / 2, pw, ph, ph / 2, ACC);
                uifont::draw(
                    c,
                    Face::Semi,
                    kx + p(12),
                    ry + (rh - ph) / 2,
                    ph,
                    msg,
                    p(12),
                    ON_ACC,
                    pw.saturating_sub(p(18)),
                );
                continue;
            }
            let (vk, md) = tab.tab[i];
            if vk == 0 {
                uifont::draw(c, Face::Mono, kx, ry, rh, "—", p(13), FAINT, p(24));
                continue;
            }
            let mut cb = [0u8; 40];
            let cn = combo_name(vk, md, &mut cb);
            let kw = uifont::draw(
                c,
                Face::Mono,
                kx,
                ry,
                rh,
                core::str::from_utf8(&cb[..cn]).unwrap_or(""),
                p(13),
                TEXT,
                p(236),
            );
            if (vk, md) != Shortcuts::new().tab[i] {
                uifont::draw(
                    c,
                    Face::Mono,
                    kx + kw + p(6),
                    ry,
                    rh,
                    "*",
                    p(13),
                    ACC,
                    p(16),
                ); // 기본과 다름
            }
        }
        bar(
            c,
            k,
            f.x + f.w - p(12),
            ry0 + p(4),
            (vis as u32 * rh).saturating_sub(p(8)),
            self.top,
            vis,
            n,
        );
        if let Some(a) = self.ask {
            self.draw_ask(c, k, &f, &a);
        } else {
            self.ask_hit = [(0, 0, 0, 0); 2];
        }
    }

    /// "이미 쓰는 키입니다" 상자 (시안: 520 폭, 호박색 테두리, 아래 Enter 가져오기 · Esc 취소)
    fn draw_ask(&mut self, c: &mut Canvas<'_>, k: Scale, f: &crate::browse_ui::Frame, a: &Ask) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (_, card_y, _, _) = card_rect(c);
        let dw = p(520).min(f.w.saturating_sub(p(24)));
        let dh = p(148);
        let (dx, dy) = (f.x + (f.w - dw) / 2, card_y + p(270));
        crate::damage::note_win(dx, dy, dw + p(4), dh + p(12));
        status::rrect(c, dx + p(4), dy + p(12), dw, dh, p(12), SHADOW);
        boxed(c, dx, dy, dw, dh, p(12), t, ACC, HEADBG);
        let (ix, iw) = (dx + t, dw - 2 * t);
        let bh = p(42);
        let by = dy + dh - t - bh;
        rect(c, ix, by, iw, t, LINE);
        status::rrect(c, ix, by + t, iw, bh - t, p(11), DARK);
        rect(c, ix, by + t, iw, p(14), DARK);
        uifont::draw(
            c,
            Face::Bold,
            dx + p(20),
            dy + p(18),
            p(20),
            pick(
                "이미 쓰는 키입니다",
                "This key is already in use",
                "このキーは使用中です",
            ),
            p(15),
            TEXT,
            dw.saturating_sub(p(40)),
        );
        let mut cb = [0u8; 40];
        let cn = combo_name(a.vk, a.mods, &mut cb);
        let mut an = [0u8; NAME_MAX];
        let nn = action_name_in(DEF[a.from].2, crate::lang::get(), &mut an);
        let (combo, act) = (
            core::str::from_utf8(&cb[..cn]).unwrap_or(""),
            core::str::from_utf8(&an[..nn]).unwrap_or(""),
        );
        let (mid, tail) = (
            pick(" 는 지금 ", " is used by ", " は現在 "),
            pick(" 에 쓰고 있습니다.", ".", " で使われています。"),
        );
        let (mut x, y1, lh, right) = (dx + p(20), dy + p(46), p(21), dx + dw - p(16));
        let mut put = |c: &mut Canvas<'_>, face: Face, s: &str, color: [u8; 3]| {
            x += uifont::draw(c, face, x, y1, lh, s, p(13), color, right.saturating_sub(x));
        };
        put(c, Face::Mono, combo, ACC);
        put(c, Face::Regular, mid, MUTED);
        put(c, Face::Semi, act, TEXT);
        put(c, Face::Regular, tail, MUTED);
        uifont::draw(
            c,
            Face::Regular,
            dx + p(20),
            y1 + lh,
            lh,
            pick(
                "이 동작으로 가져올까요?",
                "Move it to this action?",
                "この動作に移しますか？",
            ),
            p(13),
            MUTED,
            dw.saturating_sub(p(40)),
        );
        // 단추: Enter 가져오기, Esc 취소
        let (cy, ch) = (by + t + (bh - t - p(22)) / 2, p(22));
        let mut kx = dx + p(18);
        for (i, (key, desc, hot)) in [
            ("Enter", pick("가져오기", "Take it", "移す"), true),
            ("Esc", pick("취소", "Cancel", "取消"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let kw = uifont::width(Face::Mono, key, p(11)) + p(16);
            let x0 = kx;
            boxed(
                c,
                kx,
                cy,
                kw,
                ch,
                p(6),
                t,
                if hot { ACC } else { CHIPLINE },
                if hot { ACC } else { CHIP },
            );
            uifont::draw(
                c,
                Face::Mono,
                kx + p(8),
                cy,
                ch,
                key,
                p(11),
                if hot { ON_ACC } else { TEXT },
                kw,
            );
            kx += kw + p(6);
            kx += uifont::draw(c, Face::Regular, kx, by + t, bh - t, desc, p(12), MUTED, dw);
            self.ask_hit[i] = (x0, cy, kx - x0, ch);
            kx += p(16);
        }
    }

    /// 글꼴을 풀지 못한 실행의 옛 모양 (화면 가득한 카드)
    fn draw_old(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32, tab: &Shortcuts, idx: &[u8]) {
        use crate::status::col;
        use crate::ui::{ACC2, Ui, WHITE};
        let ui = Ui::new(f, sc);
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let n = idx.len();
        let chip = self.chip(n);
        let b = ui.card(c, o.x, o.y, o.w, o.h, Self::title(), "", chip.as_str());
        let (x, w) = (b.x + 14 * sc, b.w.saturating_sub(28 * sc));
        let (lh, rh) = (ui.lh(), ui.lh() + 8 * sc);
        let y0 = b.y + 10 * sc;
        let cy = o.y + o.h - ui.cmdbar_h() - 2 * sc;
        let vis = (cy.saturating_sub(8 * sc + y0) / rh).max(1) as usize;
        self.top = scroll(self.sel, self.top, vis, n);
        let vx = x + w * 11 / 20;
        self.geo = (x, w.saturating_sub(10 * sc), y0, rh, vis);
        let _ = lh;
        for r in 0..vis.min(n.saturating_sub(self.top)) {
            let row = self.top + r;
            let i = usize::from(idx[row]);
            let y = y0 + r as u32 * rh;
            let on = row == self.sel;
            ui.rrect(
                c,
                x,
                y,
                w.saturating_sub(10 * sc),
                rh,
                5 * sc,
                if on { ACC2 } else { col::HEAD },
            );
            let mut nm = [0u8; NAME_MAX];
            let nn = action_name_in(DEF[i].2, crate::lang::get(), &mut nm);
            let fg = if on { WHITE } else { col::TEXT };
            ui.text_fit(
                c,
                x + 10 * sc,
                y + 4 * sc,
                core::str::from_utf8(&nm[..nn]).unwrap_or(""),
                fg,
                vx.saturating_sub(x + 20 * sc),
            );
            let mut line: Txt<192> = Txt::new();
            if on && let Some(a) = self.ask {
                let mut cb = [0u8; 40];
                let cn = combo_name(a.vk, a.mods, &mut cb);
                let mut an = [0u8; NAME_MAX];
                let nn = action_name_in(DEF[a.from].2, crate::lang::get(), &mut an);
                line.push(tr(S::AskUsed))
                    .push(" ")
                    .push(core::str::from_utf8(&cb[..cn]).unwrap_or(""))
                    .push(" = ")
                    .push(core::str::from_utf8(&an[..nn]).unwrap_or(""))
                    .push("   ")
                    .push(tr(S::AskYesno));
            } else if on && self.cap {
                line.push(pick(
                    "키를 누르세요 (Esc 취소)",
                    "Press a key (Esc cancels)",
                    "キーを押してください (Esc で取消)",
                ));
            } else if tab.tab[i].0 != 0 {
                let mut cb = [0u8; 40];
                let cn = combo_name(tab.tab[i].0, tab.tab[i].1, &mut cb);
                line.push(core::str::from_utf8(&cb[..cn]).unwrap_or(""));
                if tab.tab[i] != Shortcuts::new().tab[i] {
                    line.push(" *");
                }
            } else {
                line.push("-");
            }
            ui.text_fit(
                c,
                vx,
                y + 4 * sc,
                line.as_str(),
                fg,
                (x + w).saturating_sub(vx + 14 * sc),
            );
        }
        let hints = [
            ("F5", pick("모두 기본으로", "Reset all", "すべて初期値")),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        ui.cmdbar(c, o.x + sc, cy, o.w - 2 * sc, &hints);
    }
}


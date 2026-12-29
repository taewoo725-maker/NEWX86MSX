// made in Kim.T.W. 수정일 : 2026-12-29
//! 들여다보기 창 그림. 화면을 덮는 창이라 늘 전부 그리고, 화면에는 바뀐 타일만 오른다 (`damage::paint`).

use super::*;
use crate::browse_ui::{boxed, frame, rect, Scale, ACC, CARD, DARK, HEADBG, LINE, MUTED, SEL, TEXT};
use crate::overlay::Canvas;
use crate::toolwin::Txt;
use crate::uifont::{self, Face};
use core::fmt::Write;

const GREEN: [u8; 3] = [0x5c, 0xd6, 0x8a];
const RED: [u8; 3] = [0xff, 0x6b, 0x6b];
const BLUE: [u8; 3] = [0x6c, 0xb8, 0xff];
const PINK: [u8; 3] = [0xe0, 0x8c, 0xff];

/// 지금 언어의 말 (한·영·일)
pub fn w(ko: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match crate::lang::get() {
        0 => ko,
        2 => ja,
        _ => en,
    }
}

pub fn kind_name(k: usize) -> &'static str {
    match k {
        0 => w("목숨", "Lives", "残機"),
        1 => w("시간", "Time", "時間"),
        2 => w("점수·돈", "Score", "得点"),
        3 => w("체력", "Health", "体力"),
        4 => w("아이템", "Items", "持ち物"),
        _ => w("모름", "Unknown", "不明"),
    }
}

/// 자주 부르는 BIOS 이름
fn bios_name(a: u16) -> &'static str {
    match a {
        0x0000 => "CHKRAM",
        0x0008 => "SYNCHR",
        0x000C => "RDSLT",
        0x0010 => "CHRGTR",
        0x0014 => "WRSLT",
        0x0018 => "OUTDO",
        0x001C => "CALSLT",
        0x0020 => "DCOMPR",
        0x0024 => "ENASLT",
        0x0030 => "CALLF",
        0x0038 => "KEYINT",
        0x0041 => "DISSCR",
        0x0044 => "ENASCR",
        0x0047 => "WRTVDP",
        0x004A => "RDVRM",
        0x004D => "WRTVRM",
        0x0050 => "SETRD",
        0x0053 => "SETWRT",
        0x0056 => "FILVRM",
        0x0059 => "LDIRMV",
        0x005C => "LDIRVM",
        0x005F => "CHGMOD",
        0x0062 => "CHGCLR",
        0x0069 => "CLRSPR",
        0x0090 => "GICINI",
        0x0093 => "WRTPSG",
        0x0096 => "RDPSG",
        0x009C => "CHSNS",
        0x009F => "CHGET",
        0x00A2 => "CHPUT",
        0x00C3 => "CLS",
        0x00C6 => "POSIT",
        0x00D5 => "GTSTCK",
        0x00D8 => "GTTRIG",
        0x00DB => "GTPAD",
        0x0132 => "CHGCAP",
        0x0135 => "CHGSND",
        0x0141 => "SNSMAT",
        0x0156 => "KILBUF",
        _ => "",
    }
}

/// 스프라이트 속성표 (모드 1·2)
pub(crate) struct SprTable {
    pub sat: u32,
    pub end_y: u32,
}

pub(crate) fn sprite_table(v: &msx_core::vdp::Vdp<'_>) -> SprTable {
    let mode2 = v.v9938 && v.reg[0] & 0x0C != 0;
    let hi = u32::from(v.reg[11] & 3) << 15;
    let low = if mode2 { v.reg[5] & 0xFC } else { v.reg[5] & 0x7F };
    SprTable { sat: hi | u32::from(low) << 7, end_y: if mode2 { 216 } else { 208 } }
}

struct P<'a, 'c> {
    c: &'a mut Canvas<'c>,
    k: Scale,
    hits: &'a mut [Hit; HIT_MAX],
    n: &'a mut usize,
    /// 창 안쪽 왼쪽 위 (화면 점)
    ox: u32,
    oy: u32,
}

impl P<'_, '_> {
    fn p(&self, v: u32) -> u32 {
        self.k.p(v)
    }

    fn hit(&mut self, x: u32, y: u32, w: u32, h: u32, act: u32) {
        if *self.n < HIT_MAX {
            self.hits[*self.n] = Hit { x: self.ox + self.p(x), y: self.oy + self.p(y), w: self.p(w), h: self.p(h), act };
            *self.n += 1;
        }
    }

    fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, col: [u8; 3]) {
        let (px, py, pw, ph) = (self.ox + self.p(x), self.oy + self.p(y), self.p(w), self.p(h));
        rect(self.c, px, py, pw, ph, col);
    }

    fn card(&mut self, x: u32, y: u32, w: u32, h: u32, line: [u8; 3], fill: [u8; 3]) {
        let (px, py, pw, ph, r, t) = (self.ox + self.p(x), self.oy + self.p(y), self.p(w), self.p(h), self.p(8), self.k.line());
        boxed(self.c, px, py, pw, ph, r, t, line, fill);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, f: Face, x: u32, y: u32, h: u32, s: &str, size: u32, col: [u8; 3], max: u32) -> u32 {
        let (px, py, ph, fs, pm) = (self.ox + self.p(x), self.oy + self.p(y), self.p(h), self.p(size), self.p(max));
        uifont::draw(self.c, f, px, py, ph, s, fs, col, pm) * 1000 / self.p(1000).max(1)
    }

    fn t(&mut self, x: u32, y: u32, s: &str, size: u32, col: [u8; 3]) -> u32 {
        self.text(Face::Regular, x, y, size + 8, s, size, col, 800)
    }

    fn mono(&mut self, x: u32, y: u32, s: &str, size: u32, col: [u8; 3]) -> u32 {
        self.text(Face::Mono, x, y, size + 8, s, size, col, 800)
    }

    /// 단추 하나 (`on` = 눌린 모양). `key` = 누를 글쇠 이름 (작게)
    #[allow(clippy::too_many_arguments)]
    fn button(&mut self, x: u32, y: u32, wd: u32, label: &str, key: &str, on: bool, act: u32) {
        let h = 34;
        self.card(x, y, wd, h, if on { ACC } else { LINE }, if on { SEL } else { HEADBG });
        let used = self.text(Face::Semi, x + 12, y, h, label, 14, TEXT, wd.saturating_sub(16));
        if !key.is_empty() && used + 16 < wd {
            self.text(Face::Mono, x + 16 + used, y, h, key, 10, MUTED, wd.saturating_sub(used + 20));
        }
        self.hit(x, y, wd, h, act);
    }

    /// RGB 그림 한 조각을 `(x, y, w, h)` 에 (가장 가까운 점). `get(sx, sy)` 는 원본 점
    #[allow(clippy::too_many_arguments)]
    fn image(&mut self, x: u32, y: u32, wd: u32, ht: u32, sw: u32, sh: u32, get: &dyn Fn(u32, u32) -> [u8; 3]) {
        let (px, py, pw, ph) = (self.ox + self.p(x), self.oy + self.p(y), self.p(wd), self.p(ht));
        if sw == 0 || sh == 0 {
            rect(self.c, px, py, pw, ph, [0; 3]);
            return;
        }
        for dy in 0..ph {
            let sy = dy * sh / ph;
            let (mut from, mut run) = (0, None);
            for dx in 0..=pw {
                let col = (dx < pw).then(|| get(dx * sw / pw, sy));
                if col != run {
                    if let Some(r) = run {
                        rect(self.c, px + from, py + dy, dx - from, 1, r);
                    }
                    (from, run) = (dx, col);
                }
            }
        }
    }
}

impl Inspect {
    /// 살아 움직이는 값 챙기기 (그리기 앞에 한 번 — 그리기는 두 번 불릴 수 있다): 메모리 탭의 방금 바뀐 바이트
    pub fn tick(&mut self, m: &Mc<'_>) {
        if self.tab != TAB_MEMORY {
            return;
        }
        let key = (self.src, self.top);
        let fresh = self.prev_key != key;
        for i in 0..256 {
            let at = self.top + i as u32;
            let v = if at < self.mem_len(m) { self.mem_get(m, at) } else { 0 };
            if fresh {
                self.heat[i] = 0;
            } else if v != self.prev[i] {
                self.heat[i] = 12;
            } else {
                self.heat[i] = self.heat[i].saturating_sub(1);
            }
            self.prev[i] = v;
        }
        self.prev_key = key;
    }

    /// 창을 그린다. 돌려줌 = 그린 자리 (화면 전부)
    pub fn draw(&mut self, c: &mut Canvas<'_>, m: &Mc<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::fit(c.w, c.h, 1280, 800);
        let (wu, hu) = (1240, 760);
        let (wx, wy) = (c.w.saturating_sub(k.p(wu)) / 2, c.h.saturating_sub(k.p(hu)) / 2);
        // 첫 조각이 화면 전체 = 화면을 덮는 창 (그동안 MSX 화면은 합성하지 않는다)
        c.fill_rect(0, 0, c.w, c.h, crate::ui::rgb([0x0e, 0x11, 0x28]));
        self.nhits = 0;
        {
            let hints: [(&str, &str); 2] = [("Tab", w("다음 탭", "Next tab", "次のタブ")), ("Esc", w("닫기", "Close", "閉じる"))];
            frame(c, k, wu, hu, w("들여다보기", "Inspector", "のぞき見"), "", "", &hints);
        }
        let mut hits = self.hits;
        let mut n = self.nhits;
        {
            let mut p = P { c, k, hits: &mut hits, n: &mut n, ox: wx, oy: wy };
            {
                let names = [
                    w("치트 찾기", "Cheats", "チート"),
                    w("되감기", "Rewind", "巻き戻し"),
                    w("화면", "Screen", "画面"),
                    w("메모리", "Memory", "メモリ"),
                    w("디버거", "Debugger", "デバッガ"),
                    w("장면 시간표", "Timeline", "時間表"),
                ];
                for (i, s) in names.iter().enumerate() {
                    let x = 24 + i as u32 * 150;
                    p.button(x, 62, 142, s, "", self.tab == i, act::TAB | i as u32);
                }
            }
            match self.tab {
                TAB_CHEAT => self.draw_cheat(&mut p, m),
                TAB_REWIND => self.draw_rewind(&mut p),
                TAB_SCREEN => self.draw_screen_tab(&mut p, m),
                TAB_MEMORY => self.draw_memory(&mut p, m),
                TAB_DEBUG => self.draw_debug(&mut p, m),
                _ => self.draw_time(&mut p, m),
            }
        }
        self.hits = hits;
        self.nhits = n;
        (0, 0, c.w, c.h)
    }

    /// MSX 화면 (지금)
    fn msx_view(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>, x: u32, y: u32, wd: u32, ht: u32) {
        let v = &m.dev.video.vdp;
        match msx_core::capture::vdp_raw(v, v.lines, self.raw) {
            Some((sw, sh)) => {
                let row = sw as usize * 3 + 1;
                let raw = &self.raw;
                p.image(x, y, wd, ht, sw, sh, &|sx, sy| {
                    let o = sy as usize * row + 1 + sx as usize * 3;
                    [raw[o], raw[o + 1], raw[o + 2]]
                });
            }
            None => p.fill(x, y, wd, ht, [0; 3]),
        }
    }

    // ---- 치트 찾기

    fn draw_cheat(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>) {
        self.msx_view(p, m, 24, 112, 400, 300);
        {
            p.t(24, 430, w("1. 무엇을 찾나", "1. What are you looking for", "1. 何を探すか"), 14, ACC);
            for i in 0..KINDS {
                let (x, y) = (24 + (i as u32 % 3) * 135, 458 + (i as u32 / 3) * 42);
                p.button(x, y, 128, kind_name(i), "", self.kind == i, act::KIND | i as u32);
            }
            p.t(24, 556, w("2. 지금 숫자를 치고 Enter — 모르면 아래 단추", "2. Type the number and press Enter, or use a button", "2. 今の数字を打って Enter、または下のボタン"), 14, ACC);
            let key = |k: u8| act::KEY | u32::from(k);
            p.button(24, 624, 96, w("늘었다", "Went up", "増えた"), "U", false, key(scan::U));
            p.button(126, 624, 96, w("줄었다", "Down", "減った"), "D", false, key(scan::D));
            p.button(228, 624, 96, w("그대로", "Same", "同じ"), "S", false, key(scan::S));
            p.button(330, 624, 96, w("바뀌었다", "Changed", "変化"), "C", false, key(scan::C));
            p.button(24, 664, 130, w("처음부터", "Restart", "最初から"), "R", false, key(scan::R));
            p.button(160, 664, 264, w("게임으로 돌아가기", "Back to the game", "ゲームに戻る"), "Esc", false, act::CLOSE);
        }
        // 숫자 칸
        p.card(24, 584, 180, 34, ACC, DARK);
        let mut t = Txt::<16>::default();
        if self.num_n > 0 {
            let _ = write!(t, "{}_", self.num);
        } else {
            let _ = write!(t, "_");
        }
        p.text(Face::Mono, 36, 584, 34, t.as_str(), 18, TEXT, 160);

        // 오른쪽: 남은 후보
        p.fill(448, 112, 768, 586, CARD);
        let steps = self.search.steps();
        let mut t = Txt::<96>::default();
        if steps == 0 {
            let _ = t.write_str(w("아직 찾기 전입니다", "Nothing searched yet", "まだ探していません"));
        } else {
            let _ = write!(t, "{} {}  ·  {} {}", w("남은 후보", "Candidates", "残り候補"), self.search.count(), w("좁힌 횟수", "steps", "回数"), steps);
        }
        p.text(Face::Bold, 448, 112, 30, t.as_str(), 18, TEXT, 700);
        // 줄어드는 막대 (로그)
        p.fill(448, 148, 768, 10, DARK);
        if steps > 0 && self.first_count > 1 {
            let bits = |v: usize| usize::BITS - v.max(1).leading_zeros();
            let wd = 768 * bits(self.search.count()) / bits(self.first_count);
            p.fill(448, 148, wd.max(6), 10, ACC);
        }
        let mut c = [0u32; 8];
        let nc = self.shown(&mut c);
        let ramv = msx_core::inspect::ram(m);
        let mut y = 172;
        if nc == 0 {
            let s = if steps == 0 {
                w("게임 화면에 보이는 숫자(목숨 3 이면 3)를 치고 Enter.", "Type the number you see in the game and press Enter.", "画面に見える数字を打って Enter。")
            } else if self.search.count() == 0 {
                w("맞는 곳이 없습니다. R 로 처음부터.", "No match. Press R to restart.", "該当なし。R で最初から。")
            } else {
                w("아직 많습니다. 게임에서 값을 바꾼 뒤 다시 좁히세요.", "Still many. Change the value in the game, then narrow again.", "まだ多いです。ゲームで値を変えてから絞ります。")
            };
            p.t(448, y, s, 14, MUTED);
        }
        for (i, &off) in c.iter().take(nc).enumerate() {
            let on = self.row == i;
            p.card(448, y, 768, 30, if on { ACC } else { LINE }, if on { SEL } else { DARK });
            let mut t = Txt::<32>::default();
            match msx_core::inspect::ram_addr(m, off) {
                Some(a) => {
                    let _ = write!(t, "{a:04X}");
                }
                None => {
                    let _ = write!(t, "RAM {off:05X}");
                }
            }
            p.text(Face::Mono, 464, y, 30, t.as_str(), 15, TEXT, 200);
            let mut v = Txt::<32>::default();
            let b = ramv.get(off as usize).copied().unwrap_or(0);
            let _ = write!(v, "{b}  ({b:02X})");
            p.text(Face::Mono, 660, y, 30, v.as_str(), 15, GREEN, 200);
            if on {
                p.text(Face::Regular, 870, y, 30, w("Enter 저장 · [ ] 바꿔 보기", "Enter save · [ ] try", "Enter 保存 · [ ] 試す"), 12, MUTED, 330);
            }
            p.hit(448, y, 768, 30, act::ROW | i as u32);
            y += 33;
        }
        // 저장한 것
        let sy = 440;
        p.t(448, sy, w("저장한 값", "Saved", "保存した値"), 15, ACC);
        let total = nc + self.cheats.n;
        let sel = self.row.saturating_sub(nc);
        let first = sel.saturating_sub(6).min(self.cheats.n.saturating_sub(7));
        for (row, (i, ch)) in self.cheats.items().iter().enumerate().skip(first).take(7).enumerate() {
            let y = sy + 28 + row as u32 * 32;
            let on = self.row == nc + i && total > 0;
            p.card(448, y, 768, 29, if on { ACC } else { LINE }, if on { SEL } else { DARK });
            match self.naming {
                Some((ni, text, n)) if ni == i => {
                    let mut t = Txt::<32>::default();
                    let _ = write!(t, "{}_", core::str::from_utf8(&text[..n]).unwrap_or(""));
                    p.text(Face::Semi, 464, y, 29, t.as_str(), 14, ACC, 180);
                }
                _ => {
                    p.text(Face::Semi, 464, y, 29, ch.name(), 14, TEXT, 180);
                }
            }
            let mut t = Txt::<48>::default();
            let now = ramv.get(ch.off as usize).copied().unwrap_or(0);
            match msx_core::inspect::ram_addr(m, ch.off) {
                Some(a) => {
                    let _ = write!(t, "{a:04X}   {now}");
                }
                None => {
                    let _ = write!(t, "{:05X}   {now}", ch.off);
                }
            }
            p.text(Face::Mono, 660, y, 29, t.as_str(), 14, TEXT, 220);
            let mut h = Txt::<48>::default();
            if ch.hold {
                let _ = write!(h, "● {} {}", w("고정", "held", "固定"), ch.value);
            } else {
                let _ = write!(h, "○ {}", w("꺼짐", "off", "オフ"));
            }
            p.text(Face::Semi, 900, y, 29, h.as_str(), 14, if ch.hold { GREEN } else { MUTED }, 160);
            p.hit(448, y, 768, 29, act::ROW | (nc + i) as u32);
        }
        if self.cheats.n == 0 {
            p.t(448, sy + 30, w("후보를 골라 Enter 를 누르면 여기에 남고, 다음에도 씁니다.", "Pick a candidate and press Enter to keep it here.", "候補を選んで Enter でここに残ります。"), 13, MUTED);
        } else if self.naming.is_some() {
            p.t(448, 672, w("이름을 치고 Enter — 영문·숫자 · Esc 그만", "Type a name and press Enter · Esc cancels", "名前を打って Enter — 英数字 · Esc 中止"), 12, ACC);
        } else {
            p.t(448, 672, w("Space 고정 켜고 끄기 · [ ] 값 바꾸기 · N 이름 · Del 지우기", "Space hold on/off · [ ] change · N name · Del remove", "Space 固定切替 · [ ] 値変更 · N 名前 · Del 削除"), 12, MUTED);
        }
    }

    // ---- 되감기

    fn draw_rewind(&mut self, p: &mut P<'_, '_>) {
        {
            let key = |k: u8| act::KEY | u32::from(k);
            p.button(24, 112, 240, if self.rew_on { w("되감기 켜짐 — 끄기", "Rewind on — turn off", "巻き戻し オン — 切る") } else { w("되감기 켜기", "Turn rewind on", "巻き戻しを入れる") }, "Space", self.rew_on, key(scan::SPACE));
        }
        p.fill(276, 112, 940, 34, CARD);
        if !self.rew_on {
            p.t(276, 118, w("켜면 1초마다 지금 장면을 담아 둡니다. 끄면 아무 일도 하지 않습니다.", "When on, a picture of the machine is kept every second. When off, nothing runs.", "入れると毎秒の状態を残します。切ると何もしません。"), 14, MUTED);
        }
        p.fill(24, 156, 1192, 560, CARD);
        let Some(r) = self.rew.as_ref().filter(|r| r.store.count() > 0) else {
            if self.rew_on {
                p.t(24, 170, w("담는 중입니다. 게임으로 돌아가 조금 하신 뒤 다시 열어 보세요.", "Recording. Play for a while, then open this again.", "記録中です。少し遊んでから開いてください。"), 15, TEXT);
            }
            return;
        };
        let thumb_px = |t: &[u16], x: u32, y: u32| {
            let v = t[y as usize * THUMB_W + x as usize];
            [((v >> 11) << 3) as u8, ((v >> 5 & 63) << 2) as u8, ((v & 31) << 3) as u8]
        };
        let depth = r.depth();
        let sel = self.rsel.min(depth);
        if let Some((t, ago, _)) = r.thumb(sel) {
            p.image(360, 164, 520, 390, THUMB_W as u32, THUMB_H as u32, &|x, y| thumb_px(t, x, y));
            let mut s = Txt::<64>::default();
            if sel == 0 {
                let _ = s.write_str(w("지금", "Now", "今"));
            } else {
                let _ = write!(s, "{}:{:02} {}", ago / 60, ago % 60, w("전", "ago", "前"));
            }
            p.text(Face::Bold, 900, 180, 36, s.as_str(), 26, ACC, 300);
        }
        let mut s = Txt::<64>::default();
        let _ = write!(s, "{} {}:{:02}", w("담긴 시간", "Kept", "記録"), depth / 60, depth % 60);
        p.t(900, 230, s.as_str(), 14, MUTED);
        {
            let key = |k: u8| act::KEY | u32::from(k);
            p.button(900, 290, 260, w("여기서 다시 하기", "Play from here", "ここから再開"), "Enter", false, key(scan::ENTER));
            p.button(900, 330, 260, w("★ 표시", "★ Mark", "★ 印"), "M", false, key(scan::M));
            p.button(900, 370, 260, w("상태로 저장", "Save as state", "状態を保存"), "S", false, key(scan::S));
            p.button(900, 410, 260, w("그림 저장", "Save picture", "画像を保存"), "P", false, key(scan::P));
            p.t(900, 460, w("← → 1초 · PgUp PgDn 10초", "← → 1 s · PgUp PgDn 10 s", "← → 1秒 · PgUp PgDn 10秒"), 13, MUTED);
            p.t(900, 484, w("↑ ↓ 표시한 곳으로", "↑ ↓ jump between marks", "↑ ↓ 印へ移動"), 13, MUTED);
            p.text(Face::Semi, 900, 512, 22, self.note.as_str(), 13, GREEN, 310);
        }
        // 필름: 오른쪽 끝이 지금
        let film = 9usize;
        let first = sel.saturating_sub(film / 2).min(depth.saturating_sub(film - 1));
        for i in 0..film {
            let k = first + i;
            if k > depth {
                break;
            }
            let x = 1216 - 128 - i as u32 * 132;
            let Some((t, ago, mark)) = r.thumb(k) else { continue };
            p.card(x, 576, 128, 108, if k == sel { ACC } else { LINE }, DARK);
            p.image(x + 4, 580, 120, 90, THUMB_W as u32, THUMB_H as u32, &|x, y| thumb_px(t, x, y));
            let mut s = Txt::<24>::default();
            let _ = write!(s, "{}{}:{:02}", if mark & 1 != 0 { "★ " } else { "" }, ago / 60, ago % 60);
            p.text(Face::Mono, x + 4, 686, 20, s.as_str(), 12, if mark & 1 != 0 { ACC } else { MUTED }, 124);
            p.hit(x, 576, 128, 108, act::FILM | k as u32);
        }
    }

    // ---- 화면

    fn draw_screen_tab(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>) {
        const X: u32 = 24;
        const Y: u32 = 112;
        const WD: u32 = 640;
        const HT: u32 = 480;
        self.msx_view(p, m, X, Y, WD, HT);
        let v = &m.dev.video.vdp;
        let big = v.reg[1] & 2 != 0;
        let mag = u32::from(v.reg[1] & 1);
        let size = (if big { 16u32 } else { 8 }) << mag;
        let vr = |a: u32| {
            let a = (a & v.vram_mask) as usize;
            v.vram.get(a).or_else(|| v.vram_x.get(a.wrapping_sub(v.vram.len()))).copied().unwrap_or(0)
        };
        let SprTable { sat, end_y } = sprite_table(v);
        let lines = if v.lines == 0 { 192 } else { v.lines };
        let spr = |i: u32| {
            let sy = u32::from(vr(sat + i * 4));
            (u32::from(vr(sat + i * 4 + 1)), (sy + 1) & 0xFF, u32::from(vr(sat + i * 4 + 2)), u32::from(vr(sat + i * 4 + 3)))
        };
        let count = (0..32).find(|&i| u32::from(vr(sat + i * 4)) == end_y).unwrap_or(32);
        // 고른 스프라이트 테두리
        let i = self.spr as u32;
        if i < count {
            let (sx, sy, _, _) = spr(i);
            if sy < lines && sx < 256 {
                let (bx, by) = (X + sx * WD / 256, Y + sy * HT / lines);
                let (bw, bh) = ((size * WD / 256).min(X + WD - bx), (size * HT / lines).min(Y + HT - by));
                p.fill(bx, by, bw, 2, ACC);
                p.fill(bx, by + bh.saturating_sub(2), bw, 2, ACC);
                p.fill(bx, by, 2, bh, ACC);
                p.fill(bx + bw.saturating_sub(2), by, 2, bh, ACC);
            }
        }
        // 스프라이트 목록
        p.fill(688, 112, 528, 480, CARD);
        let mut s = Txt::<80>::default();
        let _ = write!(s, "{} {count}  ·  {size}×{size}", w("스프라이트", "Sprites", "スプライト"));
        p.t(688, 112, s.as_str(), 15, ACC);
        let first = (self.spr as u32).saturating_sub(6).min(20);
        for (row, i) in (first..first + 12).enumerate() {
            let y = 142 + row as u32 * 27;
            let on = self.spr as u32 == i;
            let used = i < count;
            p.card(688, y, 528, 25, if on { ACC } else { LINE }, if on { SEL } else { DARK });
            let (sx, sy, pat, col) = spr(i);
            let mut s = Txt::<96>::default();
            if used {
                let _ = write!(s, "#{i:02}   X {sx:3}   Y {sy:3}   {} {pat:3}   {} {:2}", w("그림", "pattern", "絵"), w("색", "color", "色"), col & 15);
                if v.spr_mask >> i & 1 != 0 {
                    let _ = write!(s, "   {}", w("숨김", "hidden", "非表示"));
                }
            } else {
                let _ = write!(s, "#{i:02}   —");
            }
            p.text(Face::Mono, 700, y, 25, s.as_str(), 13, if used { TEXT } else { MUTED }, 500);
            p.hit(688, y, 528, 25, act::SPRITE | i);
        }
        // 고른 것의 그림 (확대)
        p.fill(688, 470, 120, 120, DARK);
        if i < count {
            let (_, _, pat, col) = spr(i);
            let spg = u32::from(v.reg[6]) << 11;
            let n = if big { 16u32 } else { 8 };
            let pat = if big { pat & !3 } else { pat };
            let rgb = v.palette[usize::from(col as u8 & 15)];
            p.image(692, 474, 112, 112, n, n, &|x, y| {
                let byte = vr(spg + pat * 8 + y + if x >= 8 { 16 } else { 0 });
                if byte & (0x80 >> (x % 8)) != 0 { rgb } else { [0x10, 0x10, 0x20] }
            });
        }
        {
            let key = |k: u8| act::KEY | u32::from(k);
            let hidden = v.spr_mask >> i & 1 != 0;
            p.button(822, 480, 192, if hidden { w("이것 보이기", "Show this", "これを表示") } else { w("이것만 숨기기", "Hide this one", "これを隠す") }, "Enter", hidden, key(scan::ENTER));
            p.button(1020, 480, 192, w("누가 움직이나", "Who moves it?", "誰が動かすか"), "W", false, key(scan::W));
            p.button(822, 520, 192, if v.spr_hide { w("모두 보이기", "Show all", "全部表示") } else { w("모두 숨기기", "Hide all", "全部隠す") }, "H", v.spr_hide, key(scan::H));
            p.button(1020, 520, 192, if self.stopped { w("다시 움직이기", "Resume", "再開") } else { w("장면 멈추기", "Freeze", "止める") }, "Space", self.stopped, key(scan::SPACE));
            p.button(822, 560, 390, w("팔레트 원래대로", "Restore palette", "パレットを戻す"), "Home", false, key(scan::HOME));
        }
        // 팔레트
        p.t(24, 604, w("팔레트 — ← → 고르기 · [ ] 밝기 · V 색 돌리기 (창을 닫으면 원래대로)", "Palette — ← → pick · [ ] brightness · V rotate colors (restored on close)", "パレット — ← → 選ぶ · [ ] 明るさ · V 色を回す（閉じると戻る）"), 13, MUTED);
        for i in 0..16u32 {
            let x = 24 + i * 74;
            let rgb = v.palette[i as usize];
            p.card(x, 630, 70, 46, if self.pal == i as usize { ACC } else { LINE }, rgb);
            let c = v.palette[i as usize];
            let mut s = Txt::<16>::default();
            let _ = write!(s, "{i:X} {:02X}{:02X}{:02X}", c[0], c[1], c[2]);
            p.fill(x, 680, 70, 20, CARD);
            p.text(Face::Mono, x, 680, 20, s.as_str(), 11, MUTED, 74);
            p.hit(x, 630, 70, 46, act::PALETTE | i);
        }
    }

    // ---- 메모리

    fn draw_memory(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>) {
        {
            // 슬롯 네 쪽
            for page in 0..4u32 {
                let ps = usize::from(m.mem.primary >> (page * 2)) & 3;
                let x = 24 + page * 210;
                let ram = msx_core::inspect::ram_off(m, (page * 0x4000) as u16).is_some();
                p.card(x, 108, 204, 40, LINE, if ram { HEADBG } else { DARK });
                let mut s = Txt::<48>::default();
                let _ = write!(s, "{:04X}  {} {ps}", page * 0x4000, w("슬롯", "slot", "スロット"));
                if m.mem.subslotted[ps] {
                    let _ = write!(s, "-{}", (m.mem.subslot[ps] >> (page * 2)) & 3);
                }
                if ram {
                    let _ = s.write_str("  RAM");
                }
                p.text(Face::Mono, x + 12, 108, 40, s.as_str(), 14, TEXT, 190);
            }
            let k = |c: u8| act::KEY | u32::from(c);
            let src = [w("CPU 가 보는 곳", "CPU view", "CPU の見る所"), w("RAM 전부", "All RAM", "RAM 全部"), "VRAM"][usize::from(self.src)];
            p.button(872, 111, 200, src, "V", false, k(scan::V));
            p.button(1080, 111, 136, w("주소로", "Go to", "移動"), "G", false, k(scan::G));
        }
        p.fill(24, 160, 850, 540, CARD);
        for col in 0..16u32 {
            let mut s = Txt::<4>::default();
            let _ = write!(s, "{col:X}");
            p.mono(124 + col * 34 + col / 8 * 10, 160, s.as_str(), 13, MUTED);
        }
        let len = self.mem_len(m);
        for row in 0..16u32 {
            let base = self.top + row * 16;
            let y = 186 + row * 31;
            if base >= len {
                break;
            }
            let mut s = Txt::<8>::default();
            if self.src == 0 {
                let _ = write!(s, "{base:04X}");
            } else {
                let _ = write!(s, "{base:05X}");
            }
            p.mono(32, y + 2, s.as_str(), 15, MUTED);
            let mut ascii = Txt::<20>::default();
            for col in 0..16u32 {
                let at = base + col;
                if at >= len {
                    break;
                }
                let i = (row * 16 + col) as usize;
                let v = self.prev[i];
                let x = 118 + col * 34 + col / 8 * 10;
                let cur = at == self.at;
                if cur {
                    p.fill(x, y, 30, 28, ACC);
                } else if self.heat[i] > 0 {
                    p.fill(x, y, 30, 28, [0x80, 0x48, 0x10]);
                }
                let held = self.src != 2 && self.cheats.holding() && self.cheat_at(m, at);
                let mut t = Txt::<4>::default();
                match (cur, self.nib) {
                    (true, Some(h)) => {
                        let _ = write!(t, "{h:X}_");
                    }
                    _ => {
                        let _ = write!(t, "{v:02X}");
                    }
                }
                let col_ = if cur { DARK } else if held { GREEN } else if v == 0 { MUTED } else { TEXT };
                p.mono(x + 6, y + 3, t.as_str(), 15, col_);
                let _ = ascii.write_char(if (0x20..0x7F).contains(&v) { v as char } else { '.' });
                p.hit(x, y, 30, 28, act::CELL | (row * 16 + col));
            }
            p.mono(690, y + 2, ascii.as_str(), 15, MUTED);
        }
        // 오른쪽: 고른 바이트
        p.fill(888, 160, 328, 540, CARD);
        p.card(888, 160, 328, 540, LINE, DARK);
        let v = self.mem_get(m, self.at);
        let mut s = Txt::<48>::default();
        let _ = write!(s, "{:04X}", self.at);
        p.text(Face::Bold, 904, 172, 32, s.as_str(), 22, ACC, 300);
        let mut s = Txt::<64>::default();
        let _ = write!(s, "{v:02X}  =  {v}  ({})", v as i8);
        p.mono(904, 214, s.as_str(), 16, TEXT);
        let mut s = Txt::<16>::default();
        let _ = write!(s, "{v:08b}");
        p.mono(904, 242, s.as_str(), 16, MUTED);
        if let Some(i) = self.cur_off(m).and_then(|o| self.cheats.find(o)) {
            p.t(904, 272, self.cheats.list[i].name(), 15, GREEN);
        }
        if let Some((v, n)) = self.goto {
            let mut s = Txt::<48>::default();
            let _ = write!(s, "{} ", w("갈 주소:", "Go to:", "移動先:"));
            if n > 0 {
                let _ = write!(s, "{v:0width$X}", width = usize::from(n));
            }
            let _ = s.write_str("_  (Enter)");
            p.t(904, 300, s.as_str(), 15, ACC);
        }
        let watched = self.dbg.watch.is_some() && self.dbg.watch == self.cur_addr(m);
        if watched {
            match self.dbg.writer {
                Some(wr) => {
                    let mut s = Txt::<64>::default();
                    let ins = disasm(wr.pc, m.cpu.r800, &|a| m.peek(a));
                    let _ = write!(s, "{:04X}  {}", wr.pc, ins.text.as_str());
                    p.t(904, 332, w("마지막으로 바꾼 명령", "Last written by", "最後に書いた命令"), 13, MUTED);
                    p.mono(904, 354, s.as_str(), 15, TEXT);
                    let mut s = Txt::<32>::default();
                    let _ = write!(s, "{} → {}", wr.old, wr.new);
                    p.mono(904, 378, s.as_str(), 15, GREEN);
                }
                None => {
                    p.t(904, 332, w("지켜보는 중 — 아직 안 바뀜", "Watching — not changed yet", "監視中 — まだ変化なし"), 13, MUTED);
                }
            }
        }
        {
            let k = |c: u8| act::KEY | u32::from(c);
            let brk = self.cur_addr(m).is_some_and(|a| self.dbg.breaks.iter().any(|b| b.on && b.kind == BreakKind::Write && b.at == a));
            p.button(904, 430, 296, w("누가 바꾸나 보기", "Who writes it?", "誰が書くか"), "W", watched, k(scan::W));
            p.button(904, 470, 296, w("바뀌면 멈추기", "Stop when written", "書いたら止める"), "X", brk, k(scan::X));
            p.button(904, 510, 296, w("이 값 고정", "Hold this value", "この値を固定"), "H", false, k(scan::H));
            p.t(904, 560, w("숫자·A~F 를 치면 값을 바꿉니다", "Type hex digits to change", "16進を打つと値が変わる"), 13, MUTED);
        }
    }

    fn cheat_at(&self, m: &Mc<'_>, at: u32) -> bool {
        let off = match self.src {
            0 => msx_core::inspect::ram_off(m, at as u16),
            1 => Some(at),
            _ => None,
        };
        off.and_then(|o| self.cheats.find(o)).is_some_and(|i| self.cheats.list[i].hold)
    }

    // ---- 디버거

    fn draw_debug(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>) {
        self.fill_code(m);
        // 실행 위치가 바뀌면 고른 줄도 거기로 (↑↓ 로 옮긴 것은 멈춰 있는 동안 그대로)
        // 옮긴 명령을 찾았으면 그 줄을 고름
        let found = (self.stopped && self.dbg.stop == Some(Stop::Moved)).then(|| self.dbg.moved.ram_pc.unwrap_or(self.dbg.moved.pc));
        if self.sel_pc != Some(m.cpu.pc) {
            self.sel_pc = Some(m.cpu.pc);
            let at = found.unwrap_or(m.cpu.pc);
            self.sel = self.code.iter().position(|&a| a == at).unwrap_or(0);
        }
        // 멈춘 까닭
        p.fill(24, 108, 1192, 34, CARD);
        let mut s = Txt::<160>::default();
        let col = if self.stopped {
            match self.dbg.stop {
                Some(Stop::Moved) => {
                    let mv = self.dbg.moved;
                    let _ = match (mv.ram_pc, mv.src) {
                        (Some(a), Some(src)) => write!(s, "■ {} {a:04X}  ({src:04X} {} {:04X} {})", w("움직이는 곳:", "Moved by:", "動かす所:"), w("에 씀 →", "written →", "に書込み →"), mv.pc, w("이 화면에 옮김", "copies to screen", "が画面へ")),
                        (_, Some(src)) => write!(s, "■ {:04X} {} {src:04X}  ({})", mv.pc, w("이 화면에 옮김, 가져온 곳", "copies to screen from", "が画面へ、元"), w("그 뒤 안 바뀜", "not written again", "その後変化なし")),
                        _ => write!(s, "■ {:04X} {}", mv.pc, w("명령이 화면에 직접 씀", "writes to the screen directly", "が画面に直接書く")),
                    };
                    GREEN
                }
                Some(Stop::Break { n, value, old, pc }) => {
                    let b = self.dbg.breaks[n];
                    let _ = match b.kind {
                        BreakKind::Exec => write!(s, "■ {} {:04X}", w("멈춤 표시에 닿음:", "Reached the breakpoint:", "ブレークポイント:"), b.at),
                        BreakKind::Write => write!(s, "■ {:04X} {} {old} → {value}  ({} {pc:04X})", b.at, w("에 씀:", "written:", "に書込み:"), w("명령", "at", "命令")),
                        _ => write!(s, "■ {} {:04X} = {value}  ({pc:04X})", w("조건에 걸림:", "Condition hit:", "条件:"), b.at),
                    };
                    RED
                }
                _ => {
                    let _ = s.write_str(w("■ 멈춰 있습니다", "■ Stopped", "■ 停止中"));
                    ACC
                }
            }
        } else {
            let _ = s.write_str(if self.dbg.hunting() {
                w("▶ 스프라이트를 옮기는 명령을 찾는 중 — 게임이 돌아야 잡힙니다 (F5 그만)", "▶ Looking for the code that moves it (F5 stops)", "▶ 動かす命令を探しています（F5 中止）")
            } else {
                w("▶ 돌아가는 중 — F5 로 멈춤", "▶ Running — F5 stops", "▶ 実行中 — F5 で停止")
            });
            GREEN
        };
        p.text(Face::Bold, 24, 108, 34, s.as_str(), 17, col, 1100);
        // 명령 줄
        p.fill(24, 150, 600, 504, CARD);
        for i in 0..self.code.len() {
            let a = self.code[i];
            let y = 150 + i as u32 * 28;
            let ins = disasm(a, m.cpu.r800, &|x| m.peek(x));
            let here = a == m.cpu.pc;
            let sel = i == self.sel;
            p.fill(24, y, 600, 27, if here { [0x5a, 0x40, 0x10] } else if sel { SEL } else { DARK });
            if self.dbg.breaks.iter().any(|b| b.on && b.kind == BreakKind::Exec && b.at == a) {
                p.text(Face::Bold, 30, y, 27, "●", 14, RED, 20);
            }
            if here {
                p.text(Face::Bold, 48, y, 27, "▶", 13, ACC, 20);
            }
            let mut t = Txt::<8>::default();
            let _ = write!(t, "{a:04X}");
            p.mono(70, y + 3, t.as_str(), 14, MUTED);
            let mut bytes = Txt::<16>::default();
            for j in 0..u16::from(ins.len.min(4)) {
                let _ = write!(bytes, "{:02X} ", m.peek(a.wrapping_add(j)));
            }
            p.mono(124, y + 3, bytes.as_str(), 13, MUTED);
            p.mono(250, y + 3, ins.text.as_str(), 15, TEXT);
            if let Some(to) = ins.target {
                let name = bios_name(to);
                if !name.is_empty() {
                    p.t(440, y + 3, name, 13, GREEN);
                }
            }
            p.hit(24, y, 600, 27, act::CODE | i as u32);
        }
        // 레지스터
        p.fill(636, 150, 270, 504, CARD);
        p.card(636, 150, 270, 250, LINE, DARK);
        let c = &m.cpu;
        let regs = [("AF", c.af), ("BC", c.bc), ("DE", c.de), ("HL", c.hl), ("IX", c.ix), ("IY", c.iy), ("SP", c.sp), ("PC", c.pc)];
        for (i, (name, v)) in regs.iter().enumerate() {
            let y = 158 + i as u32 * 26;
            p.mono(650, y, name, 15, MUTED);
            let mut t = Txt::<24>::default();
            let _ = write!(t, "{v:04X}");
            p.mono(690, y, t.as_str(), 15, TEXT);
            let mut t = Txt::<24>::default();
            if i < 4 {
                let _ = write!(t, "{} / {}", v >> 8, v & 0xFF);
            } else {
                let _ = write!(t, "({:02X} {:02X})", m.peek(*v), m.peek(v.wrapping_add(1)));
            }
            p.mono(760, y, t.as_str(), 13, MUTED);
        }
        let f = c.af as u8;
        let mut t = Txt::<64>::default();
        for (bit, name) in [(7, "S"), (6, "Z"), (4, "H"), (2, "P"), (1, "N"), (0, "C")] {
            let _ = write!(t, "{}{} ", name, (f >> bit) & 1);
        }
        let _ = write!(t, "{}", if c.iff1 { "EI" } else { "DI" });
        p.mono(650, 370, t.as_str(), 13, TEXT);
        // 어떻게 여기 왔나
        p.card(636, 408, 270, 246, LINE, DARK);
        p.t(650, 414, w("어떻게 여기 왔나", "Call path", "呼び出し元"), 13, ACC);
        let n = self.dbg.ncalls;
        for (row, i) in (0..n).rev().take(8).enumerate() {
            let fr = self.dbg.calls[i];
            let mut t = Txt::<48>::default();
            let _ = write!(t, "{:04X} → {:04X} {}", fr.from, fr.to, bios_name(fr.to));
            p.mono(650, 440 + row as u32 * 26, t.as_str(), 14, TEXT);
        }
        // 작은 화면과 멈춤 조건
        self.msx_view(p, m, 918, 150, 298, 224);
        p.fill(918, 382, 298, 272, CARD);
        p.card(918, 382, 298, 272, LINE, DARK);
        p.t(932, 388, w("멈출 때", "Stop when", "止める条件"), 13, ACC);
        let mut row = 0;
        for b in self.dbg.breaks.iter().filter(|b| b.on).take(8) {
            let mut t = Txt::<64>::default();
            let what = match b.kind {
                BreakKind::Exec => w("실행", "run", "実行"),
                BreakKind::Write => w("쓰기", "write", "書込"),
                BreakKind::Read => w("읽기", "read", "読込"),
                BreakKind::Out => "OUT",
                BreakKind::In => "IN",
            };
            let _ = write!(t, "● {:04X}  {what}", b.at);
            p.mono(932, 414 + row * 26, t.as_str(), 14, TEXT);
            row += 1;
        }
        if row == 0 {
            p.t(932, 414, w("없음 — B 로 고른 줄에 표시", "None — press B on a line", "なし — B で行に印"), 13, MUTED);
        } else {
            // 표시를 남겨 두고 닫으면 닿을 때 이 창이 다시 열림
            p.t(932, 596, w("창을 닫아도 닿으면 다시 열림", "Reopens on hit after closing", "閉じても当たると再び開く"), 12, MUTED);
            p.t(932, 622, w("Del — 모두 지움", "Del — clear all", "Del — すべて消す"), 12, MUTED);
        }
        {
            let k = |c: u8, sh: bool| act::KEY | u32::from(c) | if sh { 0x100 } else { 0 };
            p.button(24, 664, 168, w("한 줄 뒤로", "Step back", "一行戻る"), "Shift+F7", false, k(scan::F7, true));
            p.button(198, 664, 140, w("한 줄", "Step", "一行"), "F7", false, k(scan::F7, false));
            p.button(344, 664, 160, w("부름 건너", "Step over", "呼出を飛ばす"), "F8", false, k(scan::F8, false));
            p.button(510, 664, 184, w("이 일 끝까지", "Step out", "戻るまで"), "Shift+F8", false, k(scan::F8, true));
            p.button(700, 664, 150, w("한 장면", "One frame", "1フレーム"), "F6", false, k(scan::F6, false));
            p.button(856, 664, 160, w("계속 / 멈춤", "Run / Stop", "実行/停止"), "F5", false, k(scan::F5, false));
            p.button(1022, 664, 194, w("멈춤 표시", "Breakpoint", "印"), "B", false, k(scan::B, false));
        }
    }

    // ---- 장면 시간표

    fn draw_time(&mut self, p: &mut P<'_, '_>, m: &Mc<'_>) {
        const X: u32 = 200;
        const W: u32 = 1000;
        let lines = if m.dev.video.vdp.lines == 0 { 192 } else { m.dev.video.vdp.lines };
        let total: u32 = if m.dev.video.vdp.reg[9] & 2 != 0 { 313 } else { 262 };
        let rows: [(&str, EventKind, [u8; 3]); 4] = [
            (w("VRAM 쓰기", "VRAM writes", "VRAM 書込"), EventKind::VramWrite, BLUE),
            (w("VDP 레지스터", "VDP registers", "VDP レジスタ"), EventKind::VdpReg, ACC),
            (w("음원 쓰기", "Sound writes", "音源書込"), EventKind::Sound, PINK),
            (w("인터럽트", "Interrupts", "割り込み"), EventKind::Irq, RED),
        ];
        p.fill(24, 108, 1192, 600, CARD);
        let dx = |line: u32, at: u32| X + (line * 228 + at) * W / (total * 228);
        // 화면 그리는 때와 VBlank
        p.fill(X, 112, W * lines / total, 30, [0x24, 0x40, 0x60]);
        p.fill(X + W * lines / total, 112, W - W * lines / total, 30, [0x50, 0x38, 0x20]);
        p.text(Face::Semi, X + 8, 112, 30, w("화면 그리는 때", "Drawing", "表示期間"), 13, TEXT, 300);
        p.text(Face::Semi, X + W * lines / total + 6, 112, 30, "VBlank", 13, TEXT, 120);
        let events = &self.dbg.events[..self.dbg.nevents];
        for (i, (name, kind, col)) in rows.iter().enumerate() {
            let y = 160 + i as u32 * 70;
            p.t(24, y + 14, name, 14, TEXT);
            p.fill(X, y, W, 52, DARK);
            let mut count = 0u32;
            let mut last = u32::MAX;
            for e in events.iter().filter(|e| e.kind == *kind) {
                count += 1;
                let x = dx(u32::from(e.line), u32::from(e.at));
                if x != last {
                    p.fill(x, y + 6, 2, 40, *col);
                    last = x;
                }
            }
            let mut s = Txt::<16>::default();
            let _ = write!(s, "{count}");
            p.mono(24, y + 34, s.as_str(), 12, MUTED);
        }
        // 눈에 띄는 것
        let mut fast = 0u32;
        let mut prev = u32::MAX;
        let mut irq_line = None;
        let mut split = None;
        for e in events {
            let t = u32::from(e.line) * 228 + u32::from(e.at);
            match e.kind {
                EventKind::VramWrite => {
                    if u32::from(e.line) < lines && prev != u32::MAX && t.saturating_sub(prev) < 29 {
                        fast += 1;
                    }
                    prev = t;
                }
                EventKind::VdpReg if u32::from(e.line) > 8 && u32::from(e.line) < lines => split = split.or(Some(e.line)),
                EventKind::Irq => irq_line = irq_line.or(Some(e.line)),
                _ => {}
            }
        }
        let tms = !m.dev.video.vdp.v9938;
        let mut y = 450;
        p.t(24, y, w("눈에 띄는 것", "Worth a look", "気になる点"), 15, ACC);
        y += 30;
        if events.is_empty() {
            p.t(24, y, w("기록 중입니다…", "Recording…", "記録中…"), 14, MUTED);
        }
        if fast > 0 && tms {
            let mut s = Txt::<160>::default();
            let _ = write!(s, "- {} {fast} — {}", w("화면을 그리는 때 너무 빠른 VRAM 쓰기", "Too-fast VRAM writes while drawing:", "表示中の速すぎる VRAM 書込"), w("실기에서는 글자가 깨질 수 있습니다", "may corrupt on real hardware", "実機では化ける可能性"));
            p.t(24, y, s.as_str(), 14, RED);
            y += 26;
        }
        if let Some(l) = split {
            let mut s = Txt::<96>::default();
            let _ = write!(s, "- {} {l}", w("화면 중간에서 VDP 레지스터를 바꿈 (화면 나눔), 첫 줄", "VDP register changed mid-screen (split), first line", "画面途中で VDP レジスタ変更（分割）、最初の行"));
            p.t(24, y, s.as_str(), 14, TEXT);
            y += 26;
        }
        if let Some(l) = irq_line {
            let mut s = Txt::<96>::default();
            let _ = write!(s, "- {} {l}", w("첫 인터럽트를 받은 줄", "First interrupt taken at line", "最初の割込みの行"));
            p.t(24, y, s.as_str(), 14, TEXT);
            y += 26;
        }
        if self.dbg.lost > 0 {
            let mut s = Txt::<64>::default();
            let _ = write!(s, "- {} {}", w("기록이 넘쳐 빠진 수", "Events not kept:", "記録しきれない数"), self.dbg.lost);
            p.t(24, y, s.as_str(), 14, MUTED);
        }
        {
            p.button(24, 664, 220, if self.stopped { w("다시 움직이기", "Resume", "再開") } else { w("이 장면에서 멈추기", "Freeze this frame", "この画面で停止") }, "Space", self.stopped, act::KEY | u32::from(scan::SPACE));
        }
    }
}

use msx_core::inspect::debug::EventKind;

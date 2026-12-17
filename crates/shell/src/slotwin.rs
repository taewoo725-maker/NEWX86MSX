// made in Kim.T.W. 수정일 : 2026-12-04
//! 카트리지 슬롯 창 (F10 ▶ 파일 ▶ 미디어 ▶ 슬롯): 기종의 슬롯 수만큼(최대 8) 슬롯을 그려 놓고,
//! 누르면 파일 고르기 창으로 갔다가 돌아와 카트리지가 꽂히는 움직임을 보여 준다. 꺼내기는 거꾸로.
//! 여기는 상태·키·마우스·그림만 — 실제로 꽂고 빼는 일은 껍데기(`main.rs`)가 지금 길 그대로 한다.

use crate::browse_ui::{
    ACC, CARD, HEADBG, LINE, MUTED, OK, ON_ACC, STRIPES, Scale, TEXT, THUMB, boxed, pick, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::toolwin::{Ptr, Txt};
use crate::uifont::{self, Face};

/// 슬롯 칸 수 한도
pub const MAX: usize = 8;
// 키 번호는 `MenuKeys::poll_ev` 가 주는 키 표 번호(세트 1, 확장 키는 + 0x80) — HID 번호가 아님
const K_ESC: u8 = 0x01;
const K_ENTER: u8 = 0x1C;
const K_F1: u8 = 0x3B;
const K_F3: u8 = 0x3D;
const K_F4: u8 = 0x3E;
const K_F5: u8 = 0x3F;
const K_UP: u8 = 0x48;
const K_LEFT: u8 = 0x4B;
const K_RIGHT: u8 = 0x4D;
const K_DOWN: u8 = 0x50;
/// 꽂히고 빠지는 시간 (ms)
const ANIM_MS: u64 = 700;
const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
const BODY: [u8; 3] = [0x2b, 0x2f, 0x3a];
const PAPER: [u8; 3] = [0xf4, 0xf6, 0xff];
const HOLE: [u8; 3] = [0x0b, 0x0e, 0x24];

/// 슬롯 하나
#[derive(Clone, Copy, Default)]
pub struct Slot {
    /// 카트리지 슬롯 번호 (0~7)
    pub n: u8,
    /// `슬롯 1`·`슬롯 1-0`
    pub label: Txt<40>,
    /// 꽂힌 것의 이름 (없으면 빈 글)
    pub name: Txt<40>,
    pub present: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Close,
    /// 파일 고르기 창으로
    Insert(u8),
    /// 빠지는 움직임이 끝남 — 이제 뺀다
    Eject(u8),
    Special(u8),
    /// 최근 파일 풀다운을 열려고 함 (목록이 있으면 창 안에서 열림 — 밖으로 나가지 않음)
    Recent(u8),
    /// 풀다운에서 고른 최근 파일: (슬롯, 몇째)
    Pick(u8, u8),
    /// MSX 를 다시 시작해 꽂은 것을 실행하고 창을 닫음
    Run(u8),
}

/// 최근 파일 풀다운 줄 수 한도
pub const RECENT: usize = 8;

#[derive(Clone, Copy)]
struct Anim {
    at: usize,
    out: bool,
    start: Option<u64>,
    /// 들어간 정도 0~1000
    pos: u32,
}

pub struct SlotWin {
    slots: [Slot; MAX],
    count: usize,
    sel: usize,
    anim: Option<Anim>,
    recent: [Txt<40>; RECENT],
    recent_n: usize,
    /// 열린 최근 파일 풀다운에서 고른 줄
    dd: Option<usize>,
    dd_rows: [(u32, u32, u32, u32); RECENT],
    /// 알림 줄에 대신 보일 글 (다음 키·누름까지)
    pub note: &'static str,
    /// 선택창 뒤에 깔 때: 왼쪽 위로 비껴서 그림
    pub behind: bool,
    cells: [(u32, u32, u32, u32); MAX],
    chips: [(u32, u32, u32, u32); 6],
    /// 마지막으로 그린 창 자리 `(x, y, 폭, 높이)`
    pub win: (u32, u32, u32, u32),
}

fn hit(r: (u32, u32, u32, u32), x: i32, y: i32) -> bool {
    let (x, y) = (x.max(0) as u32, y.max(0) as u32);
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// 천천히 출발해 천천히 멈춤 (0~1000)
fn ease(f: u64) -> u32 {
    let f = f.min(1000);
    (f * f * (3000 - 2 * f) / 1_000_000) as u32
}

impl SlotWin {
    pub fn new(list: &[Slot]) -> Self {
        let mut slots = [Slot::default(); MAX];
        let count = list.len().min(MAX);
        slots[..count].copy_from_slice(&list[..count]);
        Self {
            slots,
            count,
            sel: 0,
            anim: None,
            recent: [Txt::default(); RECENT],
            recent_n: 0,
            dd: None,
            dd_rows: [(0, 0, 0, 0); RECENT],
            note: "",
            behind: false,
            cells: [(0, 0, 0, 0); MAX],
            chips: [(0, 0, 0, 0); 6],
            win: (0, 0, 0, 0),
        }
    }

    /// 최근 파일 이름 하나 더하기 (최근 것부터)
    pub fn add_recent(&mut self, name: &str) {
        if self.recent_n < RECENT {
            self.recent[self.recent_n].push(name);
            self.recent_n += 1;
        }
    }

    /// 슬롯 `n` 에 초점. `inserted` = 방금 꽂았으니 꽂히는 움직임부터
    pub fn focus(&mut self, n: u8, inserted: bool) {
        if let Some(i) = self.slots[..self.count].iter().position(|s| s.n == n) {
            self.sel = i;
            if inserted && self.slots[i].present {
                self.anim = Some(Anim {
                    at: i,
                    out: false,
                    start: None,
                    pos: 0,
                });
            }
        }
    }

    /// 고른 슬롯 위의 목록 자리 (최근 파일·특수 카트리지) — 그린 뒤에 맞다
    pub fn anchor(&self) -> (u32, u32) {
        let (x, y, w, _) = self.cells[self.sel];
        (x + w / 10, y + w / 20)
    }

    /// 시간 흐르기. `(다시 그릴까, 일)`
    pub fn step(&mut self, now_ms: u64) -> (bool, Event) {
        let Some(mut a) = self.anim else {
            return (false, Event::None);
        };
        let start = *a.start.get_or_insert(now_ms);
        let f = now_ms.saturating_sub(start) * 1000 / ANIM_MS;
        let e = ease(f);
        let pos = if a.out { 1000 - e } else { e };
        let changed = pos != a.pos;
        a.pos = pos;
        if f >= 1000 {
            self.anim = None;
            return (
                true,
                if a.out {
                    Event::Eject(self.slots[a.at].n)
                } else {
                    Event::None
                },
            );
        }
        self.anim = Some(a);
        (changed, Event::None)
    }

    fn act(&mut self, chip: usize) -> Event {
        let Some(s) = self.slots[..self.count].get(self.sel).copied() else {
            return if chip == 5 { Event::Close } else { Event::None };
        };
        // 칩 번호 = 아래 키 칩의 차례 (키 순서: Enter · F1 · F3 · F4 · F5 · Esc)
        match chip {
            0 => Event::Insert(s.n),
            1 => {
                if self.recent_n == 0 {
                    return Event::Recent(s.n);
                }
                self.dd = Some(0);
                Event::None
            }
            2 => Event::Special(s.n),
            3 => {
                if s.present {
                    self.anim = Some(Anim {
                        at: self.sel,
                        out: true,
                        start: None,
                        pos: 1000,
                    });
                }
                Event::None
            }
            4 => Event::Run(s.n),
            _ => Event::Close,
        }
    }

    pub fn key(&mut self, k: u8) -> Event {
        // 빠지는 중에는 끝날 때까지 기다림
        if self.anim.is_some_and(|a| a.out) {
            return Event::None;
        }
        self.note = "";
        let n = self.count.max(1);
        let cols = self.cols();
        // 방향·Del·숫자판 Enter 의 확장 비트는 떼고 본다
        if let Some(d) = self.dd {
            match k & 0x7F {
                K_ESC | K_F1 => self.dd = None,
                K_UP => self.dd = Some(d.saturating_sub(1)),
                K_DOWN => self.dd = Some((d + 1).min(self.recent_n - 1)),
                K_ENTER => return self.pick_recent(d),
                _ => {}
            }
            return Event::None;
        }
        match k & 0x7F {
            K_ESC => return Event::Close,
            K_LEFT => self.sel = (self.sel + n - 1) % n,
            K_RIGHT => self.sel = (self.sel + 1) % n,
            K_UP if self.sel >= cols => self.sel -= cols,
            K_DOWN if self.sel + cols < self.count => self.sel += cols,
            K_ENTER => return self.act(0),
            K_F1 => return self.act(1),
            K_F3 => return self.act(2),
            K_F4 => return self.act(3),
            K_F5 => return self.act(4),
            _ => {}
        }
        Event::None
    }

    fn pick_recent(&mut self, i: usize) -> Event {
        self.dd = None;
        self.slots[..self.count]
            .get(self.sel)
            .map_or(Event::None, |s| Event::Pick(s.n, i as u8))
    }

    pub fn mouse(&mut self, p: &Ptr) -> Event {
        if self.anim.is_some_and(|a| a.out) {
            return Event::None;
        }
        if p.press != 0 {
            self.note = "";
        }
        if self.dd.is_some() {
            // 풀다운이 열려 있으면 그것만: 가리키면 고름, 누르면 적용, 밖을 누르거나 오른쪽 단추 = 닫기
            match (0..self.recent_n).find(|&i| hit(self.dd_rows[i], p.x, p.y)) {
                Some(i) if p.press & 1 != 0 => return self.pick_recent(i),
                Some(i) if p.moved => self.dd = Some(i),
                None if p.press & 1 != 0 => self.dd = None,
                _ => {}
            }
            if p.press & 2 != 0 {
                self.dd = None;
            }
            return Event::None;
        }
        if p.press & 2 != 0 {
            return Event::Close;
        }
        if let Some(i) = (0..self.count).find(|&i| hit(self.cells[i], p.x, p.y)) {
            if p.moved || p.press & 1 != 0 {
                self.sel = i;
            }
            if p.press & 1 != 0 {
                return self.act(0);
            }
        } else if p.press & 1 != 0
            && let Some(i) = (0..6).find(|&i| hit(self.chips[i], p.x, p.y))
        {
            return self.act(i);
        }
        Event::None
    }

    fn cols(&self) -> usize {
        self.count.clamp(2, 4)
    }

    /// 그리고 창 자리(그림자 포함)를 돌려줌
    pub fn draw(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let cols = self.cols() as u32;
        let rows = self.count.max(1).div_ceil(self.cols()) as u32;
        let cell_h = if rows > 1 { p(200) } else { p(260) };
        let info = p(36);
        let w = p(800).min(c.w);
        // 아래 키 칩 (마우스로도 누름)
        let chips = [
            ("Enter", pick("롬 파일 넣기", "Insert ROM", "ROMを入れる")),
            ("F1", pick("최근 파일", "Recent", "最近のファイル")),
            ("F3", pick("특수 카트리지", "Special", "特殊カートリッジ")),
            ("F4", pick("꺼내기", "Eject", "取り出す")),
            (
                "F5",
                pick("리셋하고 실행", "Reset and run", "リセットして実行"),
            ),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        let h = crate::browse_ui::frame_h(
            k,
            p(8) + rows * cell_h + info,
            crate::browse_ui::foot_rows(k, w, &chips),
        )
        .min(c.h);
        let (x, y) = if self.behind {
            // 선택창(800×520)이 뜰 자리보다 왼쪽 위 — 제목과 왼쪽이 보이게
            let (dx, dy) = crate::browse_ui::CASCADE;
            (
                ((c.w - w) / 2).saturating_sub(p(dx)),
                (c.h.saturating_sub(p(520)) / 2).saturating_sub(p(dy)),
            )
        } else {
            ((c.w - w) / 2, (c.h - h) / 2)
        };
        self.win = (x, y, w, h);
        let f = crate::browse_ui::frame_px(
            c,
            k,
            (w, h),
            Some((x, y)),
            pick("카트리지 슬롯", "Cartridge slots", "カートリッジスロット"),
            "",
            "",
            &chips,
            true,
        );
        self.chips.copy_from_slice(&f.chips[..6]);
        let head = f.head;
        let (lx, lw) = (x + p(24), w.saturating_sub(p(48)));

        let cell_w = lw / cols;
        // 칸이 열 수보다 적으면 가운데로
        let used = cell_w * (self.count as u32).min(cols);
        let gx = lx + (lw - used) / 2;
        self.cells = [(0, 0, 0, 0); MAX];
        for i in 0..self.count {
            let (col, row) = ((i % cols as usize) as u32, (i / cols as usize) as u32);
            let cell = (
                gx + col * cell_w + p(4),
                y + head + p(8) + row * cell_h,
                cell_w.saturating_sub(p(8)),
                cell_h.saturating_sub(p(8)),
            );
            self.cells[i] = cell;
            self.draw_slot(c, k, i, cell);
        }

        // 고른 슬롯 알림 줄
        let iy = y + head + p(8) + rows * cell_h;
        rect(c, lx, iy, lw, t, LINE);
        if !self.note.is_empty() {
            uifont::draw(
                c,
                Face::Regular,
                lx + p(4),
                iy,
                info,
                self.note,
                p(13),
                ACC,
                lw,
            );
        } else if let Some(s) = self.slots[..self.count].get(self.sel) {
            uifont::draw(
                c,
                Face::Regular,
                lx + p(4),
                iy,
                info,
                s.label.as_str(),
                p(13),
                MUTED,
                lw / 3,
            );
            let v = if !s.present {
                pick("없음", "Empty", "なし")
            } else if s.name.is_empty() {
                pick("카트리지", "Cartridge", "カートリッジ")
            } else {
                s.name.as_str()
            };
            let vw = uifont::width(Face::Regular, v, p(13)).min(lw * 2 / 3);
            uifont::draw(
                c,
                Face::Regular,
                (lx + lw).saturating_sub(vw + p(4)),
                iy,
                info,
                v,
                p(13),
                TEXT,
                vw + p(2),
            );
        }
        if let Some(d) = self.dd {
            self.draw_recent(c, k, d);
        }
        (x, y, (w + p(6)).min(c.w - x), (h + p(12)).min(c.h - y))
    }

    /// 고른 슬롯 칸 위에 최근 파일 풀다운 (창 안에만 그림)
    fn draw_recent(&mut self, c: &mut Canvas<'_>, k: Scale, d: usize) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (cx, cy, cw, _) = self.cells[self.sel];
        let (wx, _, ww, _) = self.win;
        let (rh, pad) = (p(28), p(6));
        let w = p(300).min(ww);
        let th = p(36); // 제목 줄
        let h = th + self.recent_n as u32 * rh + 2 * (pad + t);
        let x = (cx + cw / 2)
            .saturating_sub(w / 2)
            .clamp(wx + p(8), (wx + ww).saturating_sub(w + p(8)).max(wx + p(8)));
        let y = cy + p(4);
        rrect(c, x + p(3), y + p(8), w, h, p(12), SHADOW);
        boxed(c, x, y, w, h, p(12), t, ACC, CARD);
        uifont::draw(
            c,
            Face::Bold,
            x + t + pad + p(10),
            y + t + pad,
            th - p(6),
            pick("최근 파일", "Recent files", "最近のファイル"),
            p(14),
            ACC,
            w.saturating_sub(p(36)),
        );
        rect(
            c,
            x + p(12),
            y + t + pad + th - p(4),
            w.saturating_sub(p(24)),
            t,
            LINE,
        );
        for i in 0..self.recent_n {
            let ry = y + t + pad + th + i as u32 * rh;
            let r = (x + t + pad, ry, w.saturating_sub(2 * (t + pad)), rh);
            self.dd_rows[i] = r;
            if i == d {
                rrect(c, r.0, r.1, r.2, r.3, p(9), ACC);
            }
            uifont::draw(
                c,
                Face::Regular,
                r.0 + p(10),
                ry,
                rh,
                self.recent[i].as_str(),
                p(13),
                if i == d { ON_ACC } else { TEXT },
                r.2.saturating_sub(p(20)),
            );
        }
    }

    fn draw_slot(
        &self,
        c: &mut Canvas<'_>,
        k: Scale,
        i: usize,
        (x, y, w, h): (u32, u32, u32, u32),
    ) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let s = &self.slots[i];
        let sel = i == self.sel;
        if sel {
            boxed(c, x, y, w, h, p(12), p(2).max(1), ACC, CARD);
        }
        let mid = x + w / 2;
        let base_w = p(160).min(w.saturating_sub(p(12)));
        let base_h = p(34);
        let base_y = y + h - p(46) - base_h;
        // 카트리지: 위에 떠 있다가 슬롯 안으로. 아래 끝은 슬롯이 가림
        let anim = self.anim.filter(|a| a.at == i);
        let pos = anim.map_or(if s.present { 1000 } else { 0 }, |a| a.pos);
        if s.present || anim.is_some() {
            let cart_w = base_w * 2 / 3;
            let cart_h = (base_y - y) * 62 / 100;
            let top_out = y + p(6);
            let top_in = base_y + p(12) - cart_h;
            let top = top_out + (top_in.saturating_sub(top_out)) * pos / 1000;
            let cx = mid - cart_w / 2;
            let show = cart_h.min((base_y + p(12)).saturating_sub(top));
            boxed(c, cx, top, cart_w, show, p(7), t, THUMB, BODY);
            let (px, pw) = (cx + p(6), cart_w.saturating_sub(p(12)));
            let ph = (cart_h * 62 / 100).min(show.saturating_sub(p(8)));
            rrect(c, px, top + p(6), pw, ph, p(4), PAPER);
            let band = p(15).min(ph);
            rect(
                c,
                px,
                top + p(6),
                pw,
                band,
                if s.label.as_str().contains(" 2") || s.label.as_str().ends_with('2') {
                    STRIPES[3]
                } else {
                    STRIPES[0]
                },
            );
            let mw = uifont::width(Face::Bold, "MSX", p(11));
            uifont::draw(
                c,
                Face::Bold,
                mid.saturating_sub(mw / 2),
                top + p(6),
                band,
                "MSX",
                p(11),
                PAPER,
                mw + p(2),
            );
            if ph > band + p(12) {
                let name = s.name.as_str();
                let name = name.rsplit_once('.').map_or(name, |(a, _)| a);
                let nw = uifont::width(Face::Bold, name, p(11)).min(pw.saturating_sub(p(6)));
                uifont::draw(
                    c,
                    Face::Bold,
                    mid.saturating_sub(nw / 2),
                    top + p(6) + band,
                    ph - band,
                    name,
                    p(11),
                    ON_ACC,
                    nw + p(1),
                );
            }
        }
        // 슬롯 몸통
        let bx = mid - base_w / 2;
        boxed(c, bx, base_y, base_w, base_h, p(8), t, THUMB, HEADBG);
        let hole_w = base_w * 72 / 100;
        rrect(c, mid - hole_w / 2, base_y + t, hole_w, p(7), p(3), HOLE);
        let led = if s.present && anim.is_none() {
            OK
        } else if anim.is_some() {
            ACC
        } else {
            MUTED
        };
        rrect(c, bx + p(8), base_y + base_h - p(16), p(8), p(8), p(4), led);
        let lw = uifont::width(Face::Semi, s.label.as_str(), p(13));
        uifont::draw(
            c,
            Face::Semi,
            mid.saturating_sub(lw / 2),
            base_y + base_h + p(2),
            p(20),
            s.label.as_str(),
            p(13),
            if sel { ACC } else { TEXT },
            lw + p(2),
        );
        let sub = if !s.present {
            pick("비어 있음", "Empty", "空き")
        } else {
            s.name.as_str()
        };
        let sw = uifont::width(Face::Regular, sub, p(11)).min(w.saturating_sub(p(8)));
        uifont::draw(
            c,
            Face::Regular,
            mid.saturating_sub(sw / 2),
            base_y + base_h + p(22),
            p(16),
            sub,
            p(11),
            MUTED,
            sw + p(1),
        );
    }
}


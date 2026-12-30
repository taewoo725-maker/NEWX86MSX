// made in Kim.T.W. 수정일 : 2026-12-30
//! 테이프(카세트) 창 (F10 ▶ 파일 ▶ 미디어 ▶ 카세트) — 왼쪽 "최근 테이프" 꽂이, 오른쪽 데이터 레코더(카세트 녹음기).
//! 카세트에서 Enter = 카세트 탐색기(.cas 고르기), 꽂이에서 Enter = 그 테이프를 바로 넣음.
//! 넣기: 뚜껑이 열리고 → 테이프가 꽂이에서 날아와 들어가고 → 뚜껑이 닫힘 → 릴이 돈다. 꺼내기(F4): 뚜껑이 열리고 → 테이프가 솟아 꽂이로 돌아가고 → 뚜껑이 닫힘.
//! 되감기(F3): 릴이 거꾸로 돌고 카운터가 줄어든다. 돌아가는 동안(모터 켜짐)은 릴이 돈다.
//! 하드 창(`hardwin`)과 같은 틀 — 여기는 상태·키·마우스·그림만, 실제로 넣고 빼는 일은 껍데기(`main.rs`)가 한다.
//! 키: ←/→ 꽂이·카세트, ↑/↓ 꽂이에서 고르기, Enter, Esc 돌아가기, F4 꺼내기, F3 되감기. 버튼은 마우스로도 누름.

use crate::browse_ui::{
    ACC, CARD, HEADBG, LINE, MUTED, OK, ON_ACC, Scale, TEXT, boxed, pick, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::toolwin::{Ptr, Txt};
use crate::uifont::{self, Face};

/// 꽂이에 보이는 최근 테이프 수
pub const RECENT: usize = 8;

const K_ESC: u8 = 0x01;
const K_ENTER: u8 = 0x1C;
const K_F3: u8 = 0x3D;
const K_F4: u8 = 0x3E;
const K_UP: u8 = 0x48;
const K_LEFT: u8 = 0x4B;
const K_RIGHT: u8 = 0x4D;
const K_DOWN: u8 = 0x50;

/// 넣기: ① 뚜껑 열림 ② 꽂이에서 뚜껑 위로 날아옴 ③ 안으로 떨어짐 ④ 뚜껑 닫힘 ⑤ 릴이 빠르게 돎 (읽기 시작)
const OPEN_MS: u64 = 260;
const FLY_MS: u64 = 460;
const DROP_MS: u64 = 220;
const CLOSE_MS: u64 = 260;
const READ_MS: u64 = 700;
const LOAD_MS: u64 = OPEN_MS + FLY_MS + DROP_MS + CLOSE_MS + READ_MS;
/// 꺼내기: ① 뚜껑 열림 ② 솟음 ③ 꽂이로 날아감 ④ 뚜껑 닫힘
const POP_MS: u64 = 200;
const BACK_MS: u64 = 440;
const OUT_MS: u64 = OPEN_MS + POP_MS + BACK_MS + CLOSE_MS;

const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
const BODY: [u8; 3] = [0xae, 0xb9, 0xc1];
const BODY_EDGE: [u8; 3] = [0x5c, 0x62, 0x6b];
const TOPBAR: [u8; 3] = [0xd9, 0xe0, 0xe4];
const BAR2: [u8; 3] = [0xc8, 0xd0, 0xd5];
const FRAME: [u8; 3] = [0x7d, 0x88, 0x91];
const LID: [u8; 3] = [0x10, 0x12, 0x15];
const COVER: [u8; 3] = [0x2a, 0x2e, 0x34];
const WHITE: [u8; 3] = [0xf3, 0xf3, 0xf0];
const PAPER: [u8; 3] = [0xe9, 0xe2, 0xc8];
const INK: [u8; 3] = [0x20, 0x25, 0x2a];
const BROWN: [u8; 3] = [0x5b, 0x4a, 0x3f];
const CREAM: [u8; 3] = [0xe6, 0xdf, 0xd4];
const PLATE: [u8; 3] = [0x4d, 0x53, 0x59];
const BTN: [u8; 3] = [0x7b, 0x83, 0x8b];
const RED: [u8; 3] = [0xd4, 0x47, 0x2e];
const RACK_ROW: [u8; 3] = [0x2b, 0x2f, 0x3a];

/// 껍데기가 창에 알려 주는 상태
#[derive(Clone, Copy, Default)]
pub struct State {
    /// 카세트에 테이프가 들어 있다
    pub present: bool,
    /// 파일 이름 (메모리에만 있는 새 테이프는 빈 글)
    pub name: Txt<40>,
    /// 테이프 크기·지금 위치 (KB)
    pub size_kb: u32,
    pub pos_kb: u32,
    /// 모터가 돌고 있다 (MSX 가 읽거나 쓰는 중)
    pub motor: bool,
    /// 정지 단추를 눌러 둠 (MSX 가 읽으려 하면 기다린다)
    pub stopped: bool,
    /// 최근 테이프 이름 (맨 위가 가장 최근)
    pub recent: [Txt<40>; RECENT],
    pub recent_n: usize,
}

impl State {
    /// 테이프가 바뀌었는지 가리는 수 (창을 떠날 때와 돌아왔을 때 비교 — 달라졌으면 들어가는 움직임)
    pub fn sig(&self) -> u32 {
        let mut h = 0x811C_9DC5u32 ^ u32::from(self.present);
        for b in self.name.as_str().bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Close,
    /// 카세트 탐색기로 (.cas 고르기)
    Insert,
    /// 꽂이의 n 번째 최근 테이프를 넣음
    Pick(u8),
    /// 꺼내는 움직임이 끝남 — 이제 뺀다
    Eject,
    /// 되감는 움직임이 끝남 — 이제 처음으로 (창에 머문 채)
    Rewind,
    /// 다음 파일 머리로 빨리감기 (창에 머문 채)
    Fwd,
    /// 정지해 둔 테이프를 다시 재생
    Play,
    /// 돌던 테이프를 정지 (다시 누르면 꺼냄)
    Stop,
    /// 빈 새 테이프(녹음)
    New,
    /// 넣는 움직임이 끝남 — 창이 사라지고 직전 메뉴 없이 게임 화면(BASIC)으로
    Loaded,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Deck,
    Rack,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Move {
    Load,
    Out,
    Rew,
}

#[derive(Clone, Copy)]
struct Anim {
    kind: Move,
    start: Option<u64>,
    t: u64,
    /// 움직임 전체 길이 (ms) — 되감기는 위치에 따라 다름
    len: u64,
    /// 되감기가 시작할 때의 위치 (KB)
    from: u32,
}

pub struct TapeWin {
    st: State,
    side: Side,
    sel: usize,
    anim: Option<Anim>,
    now: u64,
    /// 선택창 뒤에 깔 때: 왼쪽 위로 비껴서 그림
    pub behind: bool,
    rows: [(u32, u32, u32, u32); RECENT],
    lid: (u32, u32, u32, u32),
    keys: [(u32, u32, u32, u32); 5],
    chips: [(u32, u32, u32, u32); 3],
    /// 마지막으로 그린 창 자리 `(x, y, 폭, 높이)`
    pub win: (u32, u32, u32, u32),
}

fn hit(r: (u32, u32, u32, u32), x: i32, y: i32) -> bool {
    let (x, y) = (x.max(0) as u32, y.max(0) as u32);
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

fn ease(f: u64) -> u32 {
    let f = f.min(1000);
    (f * f * (3000 - 2 * f) / 1_000_000) as u32
}

fn mix(a: [u8; 3], b: [u8; 3], pct: u32) -> [u8; 3] {
    core::array::from_fn(|i| ((u32::from(a[i]) * pct + u32::from(b[i]) * (100 - pct)) / 100) as u8)
}

/// 두 점 사이를 `c` 로 휘어 가는 길 위의 `f`(0~1000) 자리
fn bez(s: (u32, u32), c: (u32, u32), e: (u32, u32), f: u32) -> (u32, u32) {
    let (f, g) = (i64::from(f), 1000 - i64::from(f));
    let at = |a: u32, b: u32, d: u32| {
        ((g * g * i64::from(a) + 2 * g * f * i64::from(b) + f * f * i64::from(d)) / 1_000_000)
            .max(0) as u32
    };
    (at(s.0, c.0, e.0), at(s.1, c.1, e.1))
}

/// 세 칸으로 된 삼각형 단추 그림 (오른쪽·왼쪽으로 뾰족)
fn tri(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, right: bool, col: [u8; 3]) {
    let half = (h / 2).max(1);
    for i in 0..h {
        let d = if i < half { i } else { h - 1 - i };
        let sw = ((d + 1) * w / half).clamp(1, w);
        rect(c, if right { x } else { x + w - sw }, y + i, sw, 1, col);
    }
}

/// 데이터 레코더의 뚜껑 창: 어두운 창 안에 흰 선으로 그린 카세트 (둥근 몸통 · 릴 둘 · 가운데 창 · 아래 받침과 화살표). `open` 0~1000 = 뚜껑이 열린 정도
/// (닫힘 = 투명, 열릴수록 뚜껑 판이 위로 접혀 좁아짐). `frac` = 테이프를 감은 정도(릴 크기), `phase` = 릴 돌림, `rev` = 거꾸로
fn draw_lid(
    c: &mut Canvas<'_>,
    k: Scale,
    lid: (u32, u32, u32, u32),
    tape: Option<&str>,
    frac: u32,
    phase: usize,
    open: u32,
) {
    let p = |v: u32| k.p(v);
    let lt = k.line().max(1);
    rrect(c, lid.0, lid.1, lid.2, lid.3, p(5), FRAME);
    let i = p(3);
    let inner = (
        lid.0 + i,
        lid.1 + i,
        lid.2.saturating_sub(2 * i),
        lid.3.saturating_sub(2 * i),
    );
    rrect(c, inner.0, inner.1, inner.2, inner.3, p(3), LID);
    if let Some(name) = tape {
        let pc = |v: u32, of: u32| v * of / 1000;
        let (ix, iy, iw, ih) = inner;
        let big = ih >= p(70);
        let body = (ix + pc(86, iw), iy + pc(45, ih), pc(829, iw), pc(667, ih));
        boxed(
            c,
            body.0,
            body.1,
            body.2,
            body.3,
            if big { p(8) } else { p(4) },
            lt,
            WHITE,
            LID,
        );
        let cy = iy + pc(459, ih);
        let rr = |f: u32| (pc(58, ih) + f * pc(34, ih) / 1000).max(p(4));
        let mut hub = |cx: u32, r: u32, ph: usize| {
            boxed(
                c,
                cx.saturating_sub(r),
                cy.saturating_sub(r),
                2 * r,
                2 * r,
                r,
                lt,
                WHITE,
                LID,
            );
            const RING: [(i32, i32); 12] = [
                (0, -1000),
                (500, -866),
                (866, -500),
                (1000, 0),
                (866, 500),
                (500, 866),
                (0, 1000),
                (-500, 866),
                (-866, 500),
                (-1000, 0),
                (-866, -500),
                (-500, -866),
            ];
            let d = p(2).max(2);
            for s in 0..3 {
                let (ux, uy) = RING[(ph + 4 * s) % 12];
                let (px, py) = (
                    (cx as i32 + ux * (r as i32 * 55 / 100) / 1000) as u32,
                    (cy as i32 + uy * (r as i32 * 55 / 100) / 1000) as u32,
                );
                rrect(
                    c,
                    px.saturating_sub(d / 2),
                    py.saturating_sub(d / 2),
                    d,
                    d,
                    d / 2,
                    WHITE,
                );
            }
        };
        hub(ix + pc(326, iw), rr(1000 - frac), phase % 12);
        hub(ix + pc(674, iw), rr(frac), (11 + 12 - phase % 12) % 12);
        let win = (ix + pc(406, iw), iy + pc(392, ih), pc(187, iw), pc(135, ih));
        boxed(c, win.0, win.1, win.2, win.3, p(4), lt, WHITE, LID);
        if big {
            let nm = name.rsplit_once('.').map_or(name, |(a, _)| a);
            uifont::draw(
                c,
                Face::Regular,
                win.0 + p(3),
                win.1,
                win.3,
                nm,
                p(10),
                WHITE,
                win.2.saturating_sub(p(6)),
            );
            let sh = (ix + pc(230, iw), iy + pc(613, ih), pc(540, iw), pc(99, ih));
            boxed(c, sh.0, sh.1, sh.2, sh.3, p(3), lt, WHITE, LID);
            let ay = iy + pc(676, ih);
            rect(c, ix + pc(396, iw), ay, pc(194, iw), lt, WHITE);
            let hx = ix + pc(396, iw) + pc(194, iw);
            for j in 0..3u32 {
                rect(
                    c,
                    hx.saturating_sub(j + 1),
                    ay.saturating_sub(2 - j),
                    1,
                    2 * (2 - j) + lt,
                    WHITE,
                );
            }
        }
    }
    // 뚜껑 판: 닫힘(0) = 안 그림, 열림(1000) = 위쪽 가는 띠만 남음
    if open > 0 {
        let full = inner.3;
        let strip = p(9).min(full);
        let h = strip + (full - strip) * (1000 - open) / 1000;
        // 열릴수록 뚜껑 판이 위로 접혀 밝은 띠만 남는다
        rrect(
            c,
            inner.0,
            inner.1,
            inner.2,
            h,
            p(3),
            mix([0xa8, 0xb2, 0xba], COVER, open * 100 / 1000),
        );
        rect(
            c,
            inner.0 + p(3),
            inner.1 + h.saturating_sub(lt),
            inner.2.saturating_sub(p(6)),
            lt,
            FRAME,
        );
    }
}

impl TapeWin {
    pub fn new(st: &State) -> Self {
        Self {
            st: *st,
            side: Side::Deck,
            sel: 0,
            anim: None,
            now: 0,
            behind: false,
            rows: [(0, 0, 0, 0); RECENT],
            lid: (0, 0, 0, 0),
            keys: [(0, 0, 0, 0); 5],
            chips: [(0, 0, 0, 0); 3],
            win: (0, 0, 0, 0),
        }
    }

    /// 상태 바꾸기. 그림이 달라질 일이면 `true`
    pub fn update(&mut self, st: &State) -> bool {
        let changed = self.st.present != st.present
            || self.st.pos_kb != st.pos_kb
            || self.st.size_kb != st.size_kb
            || self.st.motor != st.motor
            || self.st.stopped != st.stopped
            || self.st.name.as_str() != st.name.as_str()
            || self.st.recent_n != st.recent_n;
        self.st = *st;
        self.sel = self.sel.min(self.st.recent_n.saturating_sub(1));
        changed
    }

    /// 방금 넣었다 — 뚜껑이 열리고 꽂이에서 날아와 들어가고 닫히는 움직임부터
    pub fn inserted(&mut self) {
        if self.st.present {
            self.anim = Some(Anim {
                kind: Move::Load,
                start: None,
                t: 0,
                len: LOAD_MS,
                from: 0,
            });
        }
    }

    fn moving(&self) -> bool {
        self.anim.is_some_and(|a| a.kind != Move::Load)
    }

    /// 릴이 돌아야 하는가: 모터가 켜졌거나, 막 들어가서 읽기 시작할 때, 되감을 때 (뚜껑이 열려 있는 동안은 아님)
    fn spinning(&self) -> bool {
        self.st.present
            && match self.anim {
                Some(a) => match a.kind {
                    Move::Load => a.t >= OPEN_MS + FLY_MS + DROP_MS + CLOSE_MS,
                    Move::Out => false,
                    Move::Rew => true,
                },
                None => self.st.motor,
            }
    }

    fn reverse(&self) -> bool {
        self.anim.is_some_and(|a| a.kind == Move::Rew)
    }

    /// 지금 화면에 보일 위치 (KB): 되감는 동안은 줄어듦
    fn shown_pos(&self) -> u32 {
        match self.anim {
            Some(a) if a.kind == Move::Rew && a.len > 0 => {
                (u64::from(a.from) * a.len.saturating_sub(a.t) / a.len) as u32
            }
            _ => self.st.pos_kb,
        }
    }

    /// 뚜껑이 열린 정도 0~1000
    fn open_of(&self) -> u32 {
        let Some(a) = self.anim else { return 0 };
        match a.kind {
            Move::Load if a.t < OPEN_MS => ease(a.t * 1000 / OPEN_MS),
            Move::Load if a.t < OPEN_MS + FLY_MS + DROP_MS => 1000,
            Move::Load if a.t < OPEN_MS + FLY_MS + DROP_MS + CLOSE_MS => {
                1000 - ease((a.t - OPEN_MS - FLY_MS - DROP_MS) * 1000 / CLOSE_MS)
            }
            Move::Out if a.t < OPEN_MS => ease(a.t * 1000 / OPEN_MS),
            Move::Out if a.t < OPEN_MS + POP_MS + BACK_MS => 1000,
            Move::Out => 1000 - ease((a.t - OPEN_MS - POP_MS - BACK_MS) * 1000 / CLOSE_MS),
            _ => 0,
        }
    }

    /// 시간 흐르기. `(다시 그릴까, 일)`
    pub fn step(&mut self, now_ms: u64) -> (bool, Event) {
        self.now = now_ms;
        let mut redraw = self.spinning();
        let Some(mut a) = self.anim else {
            return (redraw, Event::None);
        };
        let start = *a.start.get_or_insert(now_ms);
        a.t = now_ms.saturating_sub(start);
        redraw = true;
        if a.t >= a.len {
            self.anim = None;
            return (
                true,
                match a.kind {
                    Move::Out => Event::Eject,
                    Move::Rew => Event::Rewind,
                    Move::Load => Event::Loaded,
                },
            );
        }
        self.anim = Some(a);
        (redraw, Event::None)
    }

    fn eject(&mut self) {
        if self.st.present && !self.moving() {
            self.anim = Some(Anim {
                kind: Move::Out,
                start: None,
                t: 0,
                len: OUT_MS,
                from: 0,
            });
        }
    }

    /// 되감기 시작: 위치가 멀수록 오래 (0.45~1.55 초). 처음이면 감을 것이 없음
    fn rewind(&mut self) {
        if self.st.present && self.st.pos_kb > 0 && !self.moving() {
            let len = 450
                + (u64::from(self.st.pos_kb) * 1100)
                    .checked_div(u64::from(self.st.size_kb))
                    .map_or(0, |v| v.min(1100));
            self.anim = Some(Anim {
                kind: Move::Rew,
                start: None,
                t: 0,
                len,
                from: self.st.pos_kb,
            });
        }
    }

    fn enter(&self) -> Event {
        match self.side {
            Side::Deck => Event::Insert,
            Side::Rack if self.st.recent_n > 0 => Event::Pick(self.sel as u8),
            Side::Rack => Event::None,
        }
    }

    pub fn key(&mut self, k: u8) -> Event {
        if self.moving() {
            return Event::None;
        }
        match k & 0x7F {
            K_ESC => return Event::Close,
            K_LEFT if self.st.recent_n > 0 => self.side = Side::Rack,
            K_RIGHT => self.side = Side::Deck,
            K_UP if self.side == Side::Rack => self.sel = self.sel.saturating_sub(1),
            K_DOWN if self.side == Side::Rack => {
                self.sel = (self.sel + 1).min(self.st.recent_n.saturating_sub(1))
            }
            K_ENTER => return self.enter(),
            K_F4 => self.eject(),
            K_F3 => self.rewind(),
            _ => {}
        }
        Event::None
    }

    fn press_key(&mut self, i: usize) -> Event {
        match i {
            0 => Event::New,
            1 if self.st.present && self.st.stopped => Event::Play,
            1 => Event::Insert,
            2 => {
                self.rewind();
                Event::None
            }
            3 if self.st.present => Event::Fwd,
            4 if self.st.present && self.st.motor => Event::Stop,
            4 => {
                self.eject();
                Event::None
            }
            _ => Event::None,
        }
    }

    pub fn mouse(&mut self, p: &Ptr) -> Event {
        if self.moving() {
            return Event::None;
        }
        if p.press & 2 != 0 {
            return Event::Close;
        }
        let click = p.press & 1 != 0;
        if let Some(i) = (0..self.st.recent_n).find(|&i| hit(self.rows[i], p.x, p.y)) {
            if p.moved || click {
                (self.side, self.sel) = (Side::Rack, i);
            }
            if click {
                return Event::Pick(i as u8);
            }
        } else if let Some(i) = (0..5).find(|&i| hit(self.keys[i], p.x, p.y)) {
            if click {
                return self.press_key(i);
            }
        } else if hit(self.lid, p.x, p.y) {
            if p.moved || click {
                self.side = Side::Deck;
            }
            if click {
                return Event::Insert;
            }
        } else if click && let Some(i) = (0..3).find(|&i| hit(self.chips[i], p.x, p.y)) {
            match i {
                0 => return Event::Close,
                1 => self.eject(),
                _ => self.rewind(),
            }
        }
        Event::None
    }

    /// 날아가는 카세트 (몸통 + 라벨 + 구멍 둘)
    fn cassette(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
        let p = |v: u32| k.p(v);
        rrect(c, x + p(2), y + p(3), w, h, p(4), SHADOW);
        rrect(c, x, y, w, h, p(4), PAPER);
        rrect(
            c,
            x + w / 12,
            y + h / 8,
            w - w / 6,
            h / 4,
            p(2),
            mix(INK, PAPER, 35),
        );
        let r = (h / 6).max(p(3));
        rrect(c, x + w / 4 - r, y + h * 62 / 100 - r, 2 * r, 2 * r, r, LID);
        rrect(
            c,
            x + w * 3 / 4 - r,
            y + h * 62 / 100 - r,
            2 * r,
            2 * r,
            r,
            LID,
        );
    }

    /// 그리고 창 자리(그림자 포함)를 돌려줌
    pub fn draw(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let body_h = p(300);
        let w = p(700).min(c.w);
        // 아래 키 칩 (마우스로도 누름)
        let chips = [
            ("Esc", pick("돌아가기", "Back", "戻る")),
            ("F4", pick("꺼내기", "Eject", "取り出す")),
            ("F3", pick("되감기", "Rewind", "巻き戻し")),
        ];
        let h = crate::browse_ui::frame_h(
            k,
            p(8) + body_h + p(8),
            crate::browse_ui::foot_rows(k, w, &chips),
        )
        .min(c.h);
        let (x, y) = if self.behind {
            let (dx, dy) = crate::browse_ui::CASCADE;
            (
                ((c.w - w) / 2).saturating_sub(p(dx)),
                (c.h.saturating_sub(h) / 2).saturating_sub(p(dy)),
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
            pick("카세트", "Cassette", "カセット"),
            "",
            "",
            &chips,
            true,
        );
        self.chips.copy_from_slice(&f.chips[..3]);
        let head = f.head;
        let (lx, lw) = (x + p(24), w.saturating_sub(p(48)));
        let running = self.st.motor || self.spinning();
        let tag = if running {
            pick("동작 중", "Running", "動作中")
        } else {
            pick("정지", "Stopped", "停止")
        };
        let gw = uifont::width(Face::Regular, tag, p(11)) + p(20);
        let gx = f.title_end + p(14);
        let tag_col = if running { OK } else { MUTED };
        boxed(
            c,
            gx,
            y + (head - p(26)) / 2,
            gw,
            p(26),
            p(13),
            t,
            tag_col,
            CARD,
        );
        uifont::draw(
            c,
            Face::Regular,
            gx + p(10),
            y,
            head,
            tag,
            p(11),
            tag_col,
            gw,
        );

        let by = y + head + p(8);
        // 왼쪽 최근 테이프 꽂이
        let rw = p(176);
        boxed(
            c,
            lx,
            by,
            rw,
            body_h,
            p(8),
            t,
            if self.side == Side::Rack { ACC } else { LINE },
            HEADBG,
        );
        uifont::draw(
            c,
            Face::Semi,
            lx + p(12),
            by,
            p(28),
            pick("최근 테이프", "Recent tapes", "最近のテープ"),
            p(12),
            MUTED,
            rw,
        );
        self.rows = [(0, 0, 0, 0); RECENT];
        if self.st.recent_n == 0 {
            uifont::draw(
                c,
                Face::Regular,
                lx + p(12),
                by + p(34),
                p(22),
                pick("아직 없음", "None yet", "まだありません"),
                p(12),
                MUTED,
                rw,
            );
        }
        for i in 0..self.st.recent_n.min(RECENT) {
            let (ry, rh) = (by + p(30) + i as u32 * p(26), p(22));
            let r = (lx + p(8), ry, rw - p(16), rh);
            self.rows[i] = r;
            let on = self.side == Side::Rack && self.sel == i;
            rrect(c, r.0, r.1, r.2, r.3, p(5), if on { ACC } else { RACK_ROW });
            let name = self.st.recent[i].as_str();
            let name = name.rsplit_once('.').map_or(name, |(a, _)| a);
            uifont::draw(
                c,
                Face::Regular,
                r.0 + p(8),
                r.1,
                rh,
                name,
                p(12),
                if on { ON_ACC } else { TEXT },
                r.2.saturating_sub(p(12)),
            );
        }

        // 오른쪽 데이터 레코더
        let dx = lx + rw + p(16);
        let dw = lw.saturating_sub(rw + p(16));
        rrect(c, dx + p(3), by + p(5), dw, body_h, p(10), SHADOW);
        rrect(
            c,
            dx,
            by,
            dw,
            body_h,
            p(10),
            if self.side == Side::Deck {
                ACC
            } else {
                BODY_EDGE
            },
        );
        let b = if self.side == Side::Deck { p(3) } else { p(1) };
        rrect(
            c,
            dx + b,
            by + b,
            dw.saturating_sub(2 * b),
            body_h.saturating_sub(2 * b),
            p(9),
            BODY,
        );
        rrect(
            c,
            dx + p(12),
            by + p(10),
            dw.saturating_sub(p(24)),
            p(6),
            p(2),
            TOPBAR,
        );
        // 뚜껑 창 (넣는 곳) + 오른쪽 갈색 라벨 판
        let lid = (dx + p(14), by + p(22), dw * 68 / 100, p(182));
        self.lid = lid;
        let shown = self.st.present
            && match self.anim {
                None => true,
                Some(a) => match a.kind {
                    Move::Load => a.t >= OPEN_MS + FLY_MS + DROP_MS,
                    Move::Out => a.t < OPEN_MS + POP_MS,
                    Move::Rew => true,
                },
            };
        let frac = (self.shown_pos() * 1000)
            .checked_div(self.st.size_kb)
            .map_or(0, |f| f.min(1000));
        let ph = if self.spinning() {
            (self.now / 60 % 12) as usize
        } else {
            0
        };
        let ph = if self.reverse() { (24 - ph) % 12 } else { ph };
        let mut nm = Txt::<48>::new();
        nm.push(if self.st.name.is_empty() {
            pick("새 테이프", "New tape", "新しいテープ")
        } else {
            self.st.name.as_str()
        });
        draw_lid(
            c,
            k,
            lid,
            shown.then_some(nm.as_str()),
            frac,
            ph,
            self.open_of(),
        );
        let pn = (
            lid.0 + lid.2 + p(6),
            lid.1,
            (dx + dw).saturating_sub(lid.0 + lid.2 + p(6) + p(14)),
            lid.3,
        );
        rrect(c, pn.0, pn.1, pn.2, pn.3, p(3), BROWN);
        let mw = uifont::width(Face::Bold, "X86MSX", p(15));
        uifont::draw(
            c,
            Face::Bold,
            pn.0 + pn.2.saturating_sub(mw) / 2,
            pn.1 + p(18),
            p(24),
            "X86MSX",
            p(15),
            mix(CREAM, WHITE, 70),
            pn.2,
        );
        for (i, s) in ["DATA", "RECORDER"].iter().enumerate() {
            let sw = uifont::width(Face::Semi, s, p(14));
            uifont::draw(
                c,
                Face::Semi,
                pn.0 + pn.2.saturating_sub(sw) / 2,
                pn.1 + pn.3 * 52 / 100 + i as u32 * p(22),
                p(22),
                s,
                p(14),
                CREAM,
                pn.2,
            );
        }
        rrect(
            c,
            dx + p(12),
            lid.1 + lid.3 + p(8),
            dw.saturating_sub(p(24)),
            p(6),
            p(2),
            BAR2,
        );

        // 카운터 · 버튼 다섯 (이름은 버튼 위, 그림은 버튼 안) · 로드 레벨 장식
        let y1 = lid.1 + lid.3 + p(26);
        let cb = (dx + p(14), y1 + p(18), p(44), p(26));
        rrect(c, cb.0, cb.1, cb.2, cb.3, p(3), mix(PLATE, BODY, 80));
        rrect(
            c,
            cb.0 + p(4),
            cb.1 + p(4),
            cb.2 - p(8),
            cb.3 - p(8),
            p(2),
            [0xd9, 0xdd, 0xe0],
        );
        let mut dg = Txt::<8>::new();
        let n = self.shown_pos() % 1000;
        if n < 100 {
            dg.push("0");
        }
        if n < 10 {
            dg.push("0");
        }
        dg.num(u64::from(n));
        let dgw = uifont::width(Face::Mono, dg.as_str(), p(12));
        uifont::draw(
            c,
            Face::Mono,
            cb.0 + (cb.2 - dgw.min(cb.2)) / 2,
            cb.1 + p(4),
            cb.3 - p(8),
            dg.as_str(),
            p(12),
            INK,
            cb.2,
        );
        let names = [
            pick("녹음", "Rec", "録音"),
            pick("재생", "Play", "再生"),
            pick("되감기", "Rewind", "巻戻し"),
            pick("빨리감기", "Fwd", "早送り"),
            pick("정지·꺼냄", "Eject", "取出し"),
        ];
        let (bw, gap) = (p(40), p(4));
        let xb = dx + p(78);
        rrect(
            c,
            xb - p(4),
            y1 + p(14),
            4 * bw + 3 * gap + p(8),
            p(42),
            p(3),
            PLATE,
        );
        let xs = xb + 4 * bw + 3 * gap + p(40);
        let pos = [
            (xb, bw),
            (xb + bw + gap, bw),
            (xb + 2 * (bw + gap), bw),
            (xb + 3 * (bw + gap), bw),
            (xs, p(52)),
        ];
        rrect(c, xs - p(4), y1 + p(14), p(60), p(42), p(3), PLATE);
        for (i, &(bx, bwi)) in pos.iter().enumerate() {
            let r = (bx, y1 + p(18), bwi, p(34));
            self.keys[i] = r;
            let live = !matches!(i, 3) || self.st.present;
            rrect(
                c,
                r.0,
                r.1,
                r.2,
                r.3,
                p(3),
                if live { BTN } else { mix(BTN, PLATE, 55) },
            );
            rect(
                c,
                r.0 + p(3),
                r.1 + t,
                r.2.saturating_sub(p(6)),
                t,
                mix(BTN, WHITE, 70),
            );
            let nw = uifont::width(Face::Regular, names[i], p(11)).min(r.2 + p(10));
            let ncol = if i == 0 { RED } else { INK };
            uifont::draw(
                c,
                Face::Regular,
                r.0 + (r.2 + p(0)).saturating_sub(nw) / 2,
                y1,
                p(16),
                names[i],
                p(11),
                ncol,
                nw + p(4),
            );
            let (cx, cy) = (r.0 + r.2 / 2, r.1 + r.3 / 2);
            match i {
                0 => rrect(c, cx - p(5), cy - p(5), p(10), p(10), p(5), WHITE),
                1 => tri(c, cx - p(5), cy - p(7), p(11), p(14), true, WHITE),
                2 => {
                    tri(c, cx - p(11), cy - p(7), p(10), p(14), false, WHITE);
                    tri(c, cx + p(1), cy - p(7), p(10), p(14), false, WHITE);
                }
                3 => {
                    tri(c, cx - p(11), cy - p(7), p(10), p(14), true, WHITE);
                    tri(c, cx + p(1), cy - p(7), p(10), p(14), true, WHITE);
                }
                _ => rect(c, cx - p(6), cy - p(6), p(12), p(12), WHITE),
            }
        }
        // 카운터 이름
        let cl = pick("카운터", "Counter", "カウンター");
        let clw = uifont::width(Face::Regular, cl, p(11)).min(cb.2 + p(20));
        uifont::draw(
            c,
            Face::Regular,
            (cb.0 + cb.2 / 2).saturating_sub(clw / 2),
            cb.1 + cb.3 + p(4),
            p(16),
            cl,
            p(11),
            INK,
            clw + p(4),
        );
        // 모니터 단추 (빨강, 장식) — 위에는 이름 하나만
        let mb = (xs + p(84), y1 + p(18), p(34), p(34));
        if mb.0 + mb.2 <= dx + dw {
            let ml = "MONITOR";
            let mlw = uifont::width(Face::Regular, ml, p(11));
            uifont::draw(
                c,
                Face::Regular,
                (mb.0 + mb.2 / 2).saturating_sub(mlw / 2),
                y1,
                p(16),
                ml,
                p(11),
                INK,
                mlw + p(4),
            );
            rrect(c, mb.0, mb.1, mb.2, mb.3, p(4), RED);
            rect(
                c,
                mb.0 + p(4),
                mb.1 + t,
                mb.2.saturating_sub(p(8)),
                t,
                mix(RED, WHITE, 70),
            );
        }

        // 날아가는 카세트 (뚜껑이 열려 있는 동안)
        if let Some(a) = self.anim {
            let (cw, ch) = (p(120), p(74));
            let target = (lid.0 + lid.2 / 2 - cw / 2, lid.1 + lid.3 / 2 - ch / 2);
            let above = (target.0, lid.1.saturating_sub(p(40)));
            let start = (lx + rw / 2 - cw / 2, by + p(34));
            let ctl = (start.0 + (above.0 - start.0) / 2, by.saturating_sub(p(18)));
            let pos = match a.kind {
                Move::Load if a.t < OPEN_MS => None,
                Move::Load if a.t < OPEN_MS + FLY_MS => Some(bez(
                    start,
                    ctl,
                    above,
                    ease((a.t - OPEN_MS) * 1000 / FLY_MS),
                )),
                Move::Load if a.t < OPEN_MS + FLY_MS + DROP_MS => {
                    let f = ease((a.t - OPEN_MS - FLY_MS) * 1000 / DROP_MS);
                    Some((above.0, above.1 + (target.1 - above.1) * f / 1000))
                }
                Move::Out if a.t < OPEN_MS => None,
                Move::Out if a.t < OPEN_MS + POP_MS => {
                    let f = ease((a.t - OPEN_MS) * 1000 / POP_MS);
                    Some((above.0, target.1 - (target.1 - above.1) * f / 1000))
                }
                Move::Out if a.t < OPEN_MS + POP_MS + BACK_MS => Some(bez(
                    above,
                    ctl,
                    start,
                    ease((a.t - OPEN_MS - POP_MS) * 1000 / BACK_MS),
                )),
                _ => None,
            };
            if let Some((px, py)) = pos {
                Self::cassette(c, k, px, py, cw, ch);
            }
        }

        (x, y, (w + p(6)).min(c.w - x), (h + p(12)).min(c.h - y))
    }
}

/// 작은 데이터 레코더의 움직임 (표시등·릴·눌린 단추)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Deck {
    /// 재생이 눌려 있고 MSX 가 읽거나 쓰는 중
    Run,
    /// 재생이 눌려 있지만 MSX 가 아직 안 읽음
    #[default]
    Ready,
    Stop,
    Rew,
    Fwd,
}

/// 작은 데이터 레코더의 단추 (왼쪽부터 [`RunCard::btn`] 차례)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunBtn {
    Play,
    Stop,
    Rew,
    Fwd,
}

/// 작은 데이터 레코더에 그릴 것
#[derive(Clone, Copy, Default)]
pub struct RunIn<'a> {
    pub name: &'a str,
    pub pos_kb: u32,
    pub size_kb: u32,
    pub now_ms: u64,
    pub deck: Deck,
    /// 이 창을 여닫는 단축키 이름 (왼쪽 아래에 작게, 없으면 빈 글)
    pub key: &'a str,
}

/// 그린 자리 `(x0, y0, x1, y1)` 와 단추 자리 `(x, y, w, h)`
#[derive(Clone, Copy, Default)]
pub struct RunCard {
    pub rect: (u32, u32, u32, u32),
    pub btn: [(u32, u32, u32, u32); 4],
}

impl RunCard {
    /// 화면의 점 `(x, y)` 에 있는 단추
    pub fn at(&self, x: i32, y: i32) -> Option<RunBtn> {
        let i = self.btn.iter().position(|&r| hit(r, x, y))?;
        Some([RunBtn::Play, RunBtn::Stop, RunBtn::Rew, RunBtn::Fwd][i])
    }
}

/// 테이프가 도는 동안(또는 단축키로 열어 둔 동안) 게임 화면 한가운데에 얹는 작은 데이터 레코더: 릴이 도는 뚜껑 창 · 이름과 위치 · 아래 단추 넷
pub fn draw_running(c: &mut Canvas<'_>, inp: &RunIn<'_>) -> RunCard {
    let RunIn { name, pos_kb, size_kb, now_ms, deck, key } = *inp;
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let (w, h) = (p(400).min(c.w), p(196).min(c.h));
    let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
    // 몸통: 그림자 · 테두리 · 하늘회색 몸통 · 위 띠
    rrect(c, x + p(4), y + p(6), w, h, p(12), SHADOW);
    rrect(c, x, y, w, h, p(12), BODY_EDGE);
    rrect(
        c,
        x + p(2),
        y + p(2),
        w.saturating_sub(p(4)),
        h.saturating_sub(p(4)),
        p(10),
        BODY,
    );
    let bar = p(26).min(h / 3);
    rrect(
        c,
        x + p(2),
        y + p(2),
        w.saturating_sub(p(4)),
        bar,
        p(10),
        TOPBAR,
    );
    rrect(
        c,
        x + p(2),
        y + p(2) + bar / 2,
        w.saturating_sub(p(4)),
        bar - bar / 2,
        0,
        TOPBAR,
    );
    uifont::draw(
        c,
        Face::Semi,
        x + p(14),
        y + p(6),
        p(16),
        "DATA RECORDER",
        p(11),
        INK,
        w / 2,
    );
    // 표시등: 읽는 중에는 깜박이는 빨간 점, 감는 동안 주황, 나머지는 회색
    let on = (now_ms / 350).is_multiple_of(2);
    let (lamp_col, lamp_txt) = match deck {
        Deck::Run => (if on { RED } else { BTN }, pick("읽는 중", "READING", "読込中")),
        Deck::Ready => (BTN, pick("대기", "READY", "待機")),
        Deck::Stop => (BTN, pick("정지", "STOP", "停止")),
        Deck::Rew => (ACC, pick("뒤로 감기", "REWIND", "巻戻し")),
        Deck::Fwd => (ACC, pick("빨리 감기", "FORWARD", "早送り")),
    };
    let lamp = p(10);
    let lx = x + w.saturating_sub(p(96));
    let ly = y + p(2) + (bar.saturating_sub(lamp)) / 2;
    rrect(c, lx, ly, lamp, lamp, lamp / 2, lamp_col);
    uifont::draw(
        c,
        Face::Semi,
        lx + lamp + p(6),
        y + p(6),
        p(16),
        lamp_txt,
        p(11),
        INK,
        p(80),
    );
    // 뚜껑 창(카세트 + 도는 릴)
    let frac = (pos_kb * 1000)
        .checked_div(size_kb)
        .map_or(0, |f| f.min(1000));
    let top = y + p(2) + bar + p(8);
    let lid = (x + p(12), top, p(190), (y + h).saturating_sub(top + p(60)));
    let ph = match deck {
        Deck::Run => (now_ms / 60 % 12) as usize,
        Deck::Fwd => (now_ms / 25 % 12) as usize,
        Deck::Rew => 11 - (now_ms / 25 % 12) as usize,
        Deck::Ready | Deck::Stop => 0,
    };
    draw_lid(c, k, lid, Some(""), frac, ph, 0);
    // 이름표(갈색): 이름 · 진행 막대 · 위치
    let pn = (
        lid.0 + lid.2 + p(10),
        lid.1,
        (x + w).saturating_sub(lid.0 + lid.2 + p(10) + p(12)),
        lid.3,
    );
    rrect(c, pn.0, pn.1, pn.2, pn.3, p(5), BROWN);
    let inner = pn.2.saturating_sub(p(20));
    let name = if name.is_empty() {
        pick("새 테이프", "New tape", "新しいテープ")
    } else {
        name
    };
    let name = name.rsplit_once('.').map_or(name, |(a, _)| a);
    uifont::draw(
        c,
        Face::Semi,
        pn.0 + p(10),
        pn.1 + p(8),
        p(26),
        name,
        p(15),
        CREAM,
        inner,
    );
    uifont::draw(
        c,
        Face::Regular,
        pn.0 + p(10),
        pn.1 + p(36),
        p(18),
        "X86MSX",
        p(10),
        PAPER,
        inner,
    );
    let by = pn.1 + pn.3.saturating_sub(p(44));
    rrect(c, pn.0 + p(10), by, inner, p(10), p(5), PLATE);
    let fill = (u64::from(inner) * u64::from(frac) / 1000) as u32;
    if fill > 0 {
        rrect(
            c,
            pn.0 + p(10),
            by,
            fill.max(p(10)).min(inner),
            p(10),
            p(5),
            ACC,
        );
    }
    let mut cnt = Txt::<24>::new();
    cnt.num(u64::from(pos_kb))
        .push(" / ")
        .num(u64::from(size_kb))
        .push(" KB");
    uifont::draw(
        c,
        Face::Regular,
        pn.0 + p(10),
        by + p(16),
        p(20),
        cnt.as_str(),
        p(12),
        CREAM,
        inner,
    );
    // 아래 단추 넷: 재생 · 정지 · 뒤로 감기 · 빨리 감기 (눌린 것은 갈색)
    let gap = p(8);
    let row = (pn.0 + pn.2).saturating_sub(lid.0) + gap; // 뚜껑 창 왼쪽부터 이름표 오른쪽까지
    let bw = (row / 4).saturating_sub(gap);
    let (bt, bh) = ((y + h).saturating_sub(p(52)), p(30));
    let down = match deck {
        Deck::Run | Deck::Ready => 0,
        Deck::Stop => 1,
        Deck::Rew => 2,
        Deck::Fwd => 3,
    };
    let mut btn = [(0, 0, 0, 0); 4];
    for (i, slot) in btn.iter_mut().enumerate() {
        let bx = lid.0 + i as u32 * row / 4;
        *slot = (bx, bt, bw, bh);
        let on = i == down;
        rrect(c, bx, bt, bw, bh, p(5), BODY_EDGE);
        let e = k.line();
        rrect(
            c,
            bx + e,
            bt + e,
            bw.saturating_sub(2 * e),
            bh.saturating_sub(2 * e),
            p(4),
            if on { BROWN } else { BTN },
        );
        let col = if on { CREAM } else { INK };
        let (cx, cy) = (bx + bw / 2, bt + bh / 2);
        let (l, r, t) = (cx.saturating_sub(p(11)), cx, cy.saturating_sub(p(6)));
        match i {
            0 => tri(c, cx.saturating_sub(p(6)), cy.saturating_sub(p(7)), p(13), p(14), true, col),
            1 => rect(c, cx.saturating_sub(p(6)), t, p(12), p(12), col),
            _ => {
                tri(c, l, t, p(11), p(12), i == 3, col);
                tri(c, r, t, p(11), p(12), i == 3, col);
            }
        }
    }
    if !key.is_empty() {
        uifont::draw(c, Face::Regular, x + p(14), bt + bh + p(3), p(14), key, p(9), INK, w / 2);
    }
    RunCard {
        rect: (x, y, (x + w + p(6)).min(c.w), (y + h + p(8)).min(c.h)),
        btn,
    }
}


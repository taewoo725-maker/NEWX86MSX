// made in Kim.T.W. 수정일 : 2026-12-05
//! 디스크 창 (F10 ▶ 파일 ▶ 미디어 ▶ 디스크): 기종의 플로피 드라이브 수만큼(1~2) 3.5 인치 드라이브를 그려 놓고,
//! 누르면 파일 고르기 창으로 갔다가 돌아와 디스크가 들어가는 움직임을 보여 준다. 꺼내기·다음 디스크는 튀어나오는 움직임.
//! 카트리지 슬롯 창(`slotwin`)과 같은 틀 — 여기는 상태·키·마우스·그림만, 실제로 넣고 빼는 일은 껍데기(`main.rs`)가 한다.

use crate::browse_ui::{
    ACC, CARD, LINE, MUTED, OK, ON_ACC, STRIPES, Scale, TEXT, THUMB, WARNTXT, boxed, pick, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::toolwin::{Ptr, Txt};
use crate::uifont::{self, Face};

/// 드라이브 칸 수 한도 (MSX 디스크 롬은 드라이브 2 개까지)
pub const MAX: usize = 2;
// 키 번호는 `MenuKeys::poll_ev` 가 주는 키 표 번호(세트 1, 확장 키는 + 0x80)
const K_ESC: u8 = 0x01;
const K_ENTER: u8 = 0x1C;
const K_F1: u8 = 0x3B;
const K_F2: u8 = 0x3C;
const K_F3: u8 = 0x3D;
const K_F4: u8 = 0x3E;
const K_F5: u8 = 0x3F;
const K_UP: u8 = 0x48;
const K_LEFT: u8 = 0x4B;
const K_RIGHT: u8 = 0x4D;
const K_DOWN: u8 = 0x50;
/// 들어가는 시간 (ms) — 끝에 살짝 더 들어갔다 제자리 ("딸깍")
const IN_MS: u64 = 650;
/// 꺼내기 단추가 눌리는 시간 (ms) — 그 뒤 디스크가 튀어나옴
const PUSH_MS: u64 = 140;
/// 튀어나오는 시간 (ms, 단추 시간 포함)
const OUT_MS: u64 = 560;
/// 들어간 뒤 읽는 불이 깜빡이는 시간 (ms)
const SPIN_MS: u64 = 700;
/// 다음 디스크: 튀어나온 디스크가 보관함으로 날아가 꽂히는 시간, 다음 장이 보관함에서 나와 드라이브 위로 오는 시간 (ms)
const FLY_MS: u64 = 460;
/// 보관함이 바뀔 때 (한 장짜리 큰 상자 ↔ 묶음 상자, 묶음 장 수가 다름) 새 상자에 디스크가 하나씩 솟아 자리 잡는 시간 (ms)
const SWAP_MS: u64 = 520;
/// 다음 디스크 움직임 전체: 튀어나옴 → 보관함으로 → 보관함에서 → 들어감
const NEXT_MS: u64 = OUT_MS + 2 * FLY_MS + IN_MS;
/// 디스크 보관함 (옛날 3.5 인치 여러 장 상자): 안쪽·뒤로 젖힌 뚜껑·앞벽
const CASE_BACK: [u8; 3] = [0x17, 0x1c, 0x2e];
const CASE_LID: [u8; 3] = [0x34, 0x3d, 0x58];
const CASE_GLARE: [u8; 3] = [0x48, 0x53, 0x72];
const CASE_FRONT: [u8; 3] = [0x36, 0x3e, 0x55];
const CASE_EDGE: [u8; 3] = [0x55, 0x5f, 0x7a];
/// 보관함에 그리는 장 수 한도
const CASE_MAX: u8 = 12;
/// 한 장짜리 게임: 여러 게임 디스크가 든 큰 보관함 — 장 수, 이 게임 디스크 칸 (앞에서 몇째)
const LIB_N: u8 = 8;
const LIB_SLOT: u8 = 3;
/// 큰 보관함 속 다른 게임 디스크 색
const LIB_COL: [[u8; 3]; 6] = [
    [0x2e, 0x86, 0x5c],
    [0xc0, 0x92, 0x2c],
    [0x66, 0x4a, 0xa6],
    [0x59, 0x60, 0x72],
    [0x2a, 0x84, 0x96],
    [0xa8, 0x5a, 0x2e],
];
const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
/// 드라이브 앞판
const FACE: [u8; 3] = [0x2b, 0x2f, 0x3a];
const FACE_HI: [u8; 3] = [0x3a, 0x3f, 0x4d];
const HOLE: [u8; 3] = [0x0b, 0x0e, 0x24];
const PAPER: [u8; 3] = [0xf4, 0xf6, 0xff];
/// 디스크 몸통 (드라이브 A·B)
const SHELL: [[u8; 3]; MAX] = [[0x2f, 0x55, 0xa8], [0x8a, 0x2f, 0x3c]];
const SHELL_HI: [[u8; 3]; MAX] = [[0x43, 0x6c, 0xc4], [0xa4, 0x42, 0x50]];
/// 금속 덮개
const METAL: [u8; 3] = [0xc9, 0xcf, 0xdc];
const METAL_LO: [u8; 3] = [0x8d, 0x94, 0xa6];
const READ: [u8; 3] = OK;
const WRITE: [u8; 3] = [0xff, 0x5a, 0x5f];

/// 드라이브 하나
#[derive(Clone, Copy, Default)]
pub struct Drive {
    /// 드라이브 번호 (0 = A, 1 = B)
    pub n: u8,
    /// 들어 있는 디스크 이미지 이름 (없으면 빈 글)
    pub name: Txt<40>,
    pub present: bool,
    /// 쓰기 보호
    pub wp: bool,
    /// 여러 장 묶음에서 지금 몇째 / 모두 몇 장 (한 장이면 (1, 1))
    pub set: (u8, u8),
    /// 지금 읽는 중(1)·쓰는 중(2) — 불 색 (껍데기가 프레임마다 넣음)
    pub busy: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Close,
    /// 파일 고르기 창으로
    Insert(u8),
    /// 튀어나오는 움직임이 끝남 — 이제 뺀다
    Eject(u8),
    /// 튀어나오는 움직임이 끝남 — 묶음의 다음 디스크로 바꾼다 (바꾼 뒤 `focus(n, true)` 로 들어가는 움직임)
    Next(u8),
    /// 쓰기 보호 바꾸기
    Wp(u8),
    /// 최근 파일 풀다운을 열려고 함 (목록이 있으면 창 안에서 열림)
    Recent(u8),
    /// 풀다운에서 고른 최근 파일: (드라이브, 몇째)
    Pick(u8, u8),
    /// MSX 를 다시 시작해 넣은 디스크로 부팅하고 창을 닫음
    Run(u8),
}

/// 최근 파일 풀다운 줄 수 한도
pub const RECENT: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Move {
    /// 넣음: 보관함에서 꺼내 드라이브 위로 온 뒤 들어감
    Load,
    Out,
    Next,
}

#[derive(Clone, Copy)]
struct Anim {
    at: usize,
    kind: Move,
    start: Option<u64>,
    /// 지난 시간 (ms)
    t: u64,
    /// 다음 디스크: 바꾸기 전 디스크 (보관함으로 날아가는 그림)
    old: Drive,
    /// 다음 디스크: `Event::Next` 를 이미 보냄 (껍데기가 바꿨음)
    fired: bool,
    /// 넣기: 보관함이 바뀌어 먼저 새 상자를 채우는 시간 (ms, 안 바뀌면 0)
    pre: u64,
    /// 처음부터가 아니라 이만큼 지난 데서 시작 (ms) — 다음 디스크로 바꾸고 창을 다시 열었을 때
    skip: u64,
}

impl Anim {
    fn new(at: usize, kind: Move, old: Drive) -> Self {
        Self {
            at,
            kind,
            start: None,
            t: 0,
            old,
            fired: false,
            pre: 0,
            skip: 0,
        }
    }
}

pub struct DiskWin {
    drives: [Drive; MAX],
    count: usize,
    sel: usize,
    /// 가운데 보관함 모양을 정하는 드라이브 (마지막으로 넣은 곳)
    boxd: usize,
    /// 마지막으로 그린 보관함 모양 (큰 상자인가, 장 수) — 바뀌면 새 상자를 채우는 움직임
    shown_box: Option<(bool, u8)>,
    anim: Option<Anim>,
    /// 들어간 뒤 읽는 불이 깜빡이는 드라이브와 시작 (ms)
    spin: Option<(usize, u64)>,
    now: u64,
    recent: [Txt<40>; RECENT],
    recent_n: usize,
    dd: Option<usize>,
    dd_rows: [(u32, u32, u32, u32); RECENT],
    /// 알림 줄에 대신 보일 글 (다음 키·누름까지)
    pub note: &'static str,
    /// 선택창 뒤에 깔 때: 왼쪽 위로 비껴서 그림
    pub behind: bool,
    cells: [(u32, u32, u32, u32); MAX],
    chips: [(u32, u32, u32, u32); 7],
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

/// 빨리 출발해 천천히 멈춤 (0~1000) — 튀어나옴
fn ease_out(f: u64) -> u32 {
    let g = 1000 - f.min(1000);
    (1000 - g * g * g / 1_000_000) as u32
}

/// 들어감: 끝에서 4 % 더 들어갔다 돌아옴 (0~1040~1000)
fn ease_click(f: u64) -> u32 {
    let f = f.min(1000);
    if f < 800 {
        ease(f * 1000 / 800) * 1040 / 1000
    } else {
        1040 - (40 * ease((f - 800) * 1000 / 200) / 1000)
    }
}

impl DiskWin {
    pub fn new(list: &[Drive]) -> Self {
        let mut drives = [Drive::default(); MAX];
        let count = list.len().min(MAX);
        drives[..count].copy_from_slice(&list[..count]);
        Self {
            drives,
            count,
            sel: 0,
            boxd: 0,
            shown_box: None,
            anim: None,
            spin: None,
            now: 0,
            recent: [Txt::default(); RECENT],
            recent_n: 0,
            dd: None,
            dd_rows: [(0, 0, 0, 0); RECENT],
            note: "",
            behind: false,
            cells: [(0, 0, 0, 0); MAX],
            chips: [(0, 0, 0, 0); 7],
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

    /// 드라이브 상태 바꾸기 (불 색·이름 — 껍데기가 프레임마다)
    pub fn update(&mut self, d: Drive) {
        if let Some(x) = self.drives[..self.count].iter_mut().find(|x| x.n == d.n) {
            *x = d;
        }
    }

    /// 드라이브 `n` 에 초점. `inserted` = 방금 넣었으니 들어가는 움직임부터
    pub fn focus(&mut self, n: u8, inserted: bool) {
        if let Some(i) = self.drives[..self.count].iter().position(|s| s.n == n) {
            self.sel = i;
            if inserted && self.drives[i].present {
                self.boxd = i;
                let mut a = Anim::new(i, Move::Load, self.drives[i]);
                if self
                    .shown_box
                    .is_some_and(|b| b != box_kind(&self.drives[i]))
                {
                    a.pre = SWAP_MS;
                }
                self.anim = Some(a);
            }
        }
    }

    /// 그릴 디스크 (다음 디스크로 바꾸기 전에는 옛 장)
    fn disk_of(&self, i: usize) -> Drive {
        match self.anim {
            Some(a) if a.at == i && a.kind == Move::Next && !a.fired => a.old,
            _ => self.drives[i],
        }
    }

    /// 보관함을 오가는 중인가: 0~1000 보관함으로 들어감, 1000~2000 보관함에서 나와 드라이브 위로
    fn fly_of(&self, i: usize) -> Option<u32> {
        let a = self.anim.filter(|a| a.at == i)?;
        match a.kind {
            Move::Next if a.t >= OUT_MS && a.t < OUT_MS + 2 * FLY_MS => {
                Some(((a.t - OUT_MS) * 1000 / FLY_MS) as u32)
            }
            Move::Load if a.t >= a.pre && a.t < a.pre + FLY_MS => {
                Some(1000 + ((a.t - a.pre) * 1000 / FLY_MS) as u32)
            }
            Move::Out if a.t >= OUT_MS => Some(((a.t - OUT_MS) * 1000 / FLY_MS).min(999) as u32),
            _ => None,
        }
    }

    /// 보관함 모양을 정하는 드라이브: 움직이는 드라이브, 아니면 마지막으로 넣은 드라이브
    fn box_drive(&self) -> usize {
        self.anim
            .map_or(self.boxd, |a| a.at)
            .min(self.count.saturating_sub(1))
    }

    /// 다음 디스크로 바꾼 뒤 창을 다시 열었을 때: 옛 장이 보관함에 꽂힌 데서 이어, 새 장이 보관함에서 나와 들어감
    pub fn resume_next(&mut self, n: u8) {
        if let Some(i) = self.drives[..self.count].iter().position(|s| s.n == n) {
            self.sel = i;
            self.boxd = i;
            if self.drives[i].present {
                let mut a = Anim::new(i, Move::Next, self.drives[i]);
                a.fired = true;
                a.skip = OUT_MS + FLY_MS;
                self.anim = Some(a);
            }
        }
    }

    /// 고른 드라이브 위의 목록 자리 (최근 파일) — 그린 뒤에 맞다
    pub fn anchor(&self) -> (u32, u32) {
        let (x, y, w, _) = self.cells[self.sel];
        (x + w / 10, y + w / 20)
    }

    /// 시간 흐르기. `(다시 그릴까, 일)`
    pub fn step(&mut self, now_ms: u64) -> (bool, Event) {
        self.now = now_ms;
        let mut redraw = false;
        if let Some((_, s)) = self.spin {
            redraw = true;
            if now_ms.saturating_sub(s) >= SPIN_MS {
                self.spin = None;
            }
        }
        let Some(mut a) = self.anim else {
            return (redraw, Event::None);
        };
        let start = *a.start.get_or_insert(now_ms);
        a.t = now_ms.saturating_sub(start) + a.skip;
        let len = match a.kind {
            Move::Load => a.pre + FLY_MS + IN_MS,
            Move::Out => OUT_MS + FLY_MS,
            Move::Next => NEXT_MS,
        };
        // 다음 디스크: 옛 디스크가 보관함에 꽂히면 껍데기가 바꿈 (그 뒤 새 디스크가 보관함에서 나와 들어감)
        if a.kind == Move::Next && !a.fired && a.t >= OUT_MS + FLY_MS {
            a.fired = true;
            self.anim = Some(a);
            return (true, Event::Next(self.drives[a.at].n));
        }
        if a.t >= len {
            self.anim = None;
            let n = self.drives[a.at].n;
            return (
                true,
                match a.kind {
                    Move::Load | Move::Next => {
                        self.spin = Some((a.at, now_ms));
                        Event::None
                    }
                    Move::Out => Event::Eject(n),
                },
            );
        }
        self.anim = Some(a);
        (true, Event::None)
    }

    fn act(&mut self, chip: usize) -> Event {
        let Some(s) = self.drives[..self.count].get(self.sel).copied() else {
            return if chip == 6 { Event::Close } else { Event::None };
        };
        // 칩 번호 = 아래 키 칩의 차례 (키 순서: Enter · F1 · F2 · F3 · F4 · F5 · Esc)
        match chip {
            0 => Event::Insert(s.n),
            1 => {
                if self.recent_n == 0 {
                    return Event::Recent(s.n);
                }
                self.dd = Some(0);
                Event::None
            }
            2 => {
                if s.present {
                    Event::Wp(s.n)
                } else {
                    Event::None
                }
            }
            3 => {
                if s.present && s.set.1 > 1 {
                    self.boxd = self.sel;
                    self.anim = Some(Anim::new(self.sel, Move::Next, s));
                } else {
                    self.note = pick(
                        "다음 디스크가 없습니다 (여러 장 묶음이 아님)",
                        "No next disk (not a multi-disk set)",
                        "次のディスクはありません",
                    );
                }
                Event::None
            }
            4 => {
                if s.present {
                    self.boxd = self.sel;
                    self.anim = Some(Anim::new(self.sel, Move::Out, s));
                }
                Event::None
            }
            5 => Event::Run(s.n),
            _ => Event::Close,
        }
    }

    pub fn key(&mut self, k: u8) -> Event {
        // 튀어나오는 중에는 끝날 때까지 기다림
        if self
            .anim
            .is_some_and(|a| matches!(a.kind, Move::Out | Move::Next))
        {
            return Event::None;
        }
        self.note = "";
        let n = self.count.max(1);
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
            K_LEFT | K_UP => self.sel = (self.sel + n - 1) % n,
            K_RIGHT | K_DOWN => self.sel = (self.sel + 1) % n,
            K_ENTER => return self.act(0),
            K_F1 => return self.act(1),
            K_F2 => return self.act(2),
            K_F3 => return self.act(3),
            K_F4 => return self.act(4),
            K_F5 => return self.act(5),
            _ => {}
        }
        Event::None
    }

    fn pick_recent(&mut self, i: usize) -> Event {
        self.dd = None;
        self.drives[..self.count]
            .get(self.sel)
            .map_or(Event::None, |s| Event::Pick(s.n, i as u8))
    }

    pub fn mouse(&mut self, p: &Ptr) -> Event {
        if self
            .anim
            .is_some_and(|a| matches!(a.kind, Move::Out | Move::Next))
        {
            return Event::None;
        }
        if p.press != 0 {
            self.note = "";
        }
        if self.dd.is_some() {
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
            && let Some(i) = (0..7).find(|&i| hit(self.chips[i], p.x, p.y))
        {
            return self.act(i);
        }
        Event::None
    }

    /// 그리고 창 자리(그림자 포함)를 돌려줌
    pub fn draw(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let cols = self.count.max(1) as u32;
        let cell_h = p(280);
        let info = p(36);
        let w = p(if cols > 1 { 780 } else { 580 }).min(c.w); // 드라이브 A · 가운데 보관함 · 드라이브 B
        // 아래 키 칩 (마우스로도 누름). Enter 는 누구나 알아서 안 적음
        let chips = [
            (
                "Enter",
                pick("디스크 넣기", "Insert disk", "ディスクを入れる"),
            ),
            ("F1", pick("최근 파일", "Recent", "最近のファイル")),
            ("F2", pick("쓰기 보호", "Write protect", "書き込み禁止")),
            ("F3", pick("다음 디스크", "Next disk", "次のディスク")),
            ("F4", pick("꺼내기", "Eject", "取り出す")),
            (
                "F5",
                pick("리셋하고 실행", "Reset and run", "リセットして実行"),
            ),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        let h = crate::browse_ui::frame_h(
            k,
            p(8) + cell_h + info,
            crate::browse_ui::foot_rows(k, w, &chips),
        )
        .min(c.h);
        let (x, y) = if self.behind {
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
            pick("디스크", "Disk", "ディスク"),
            "",
            "",
            &chips,
            true,
        );
        self.chips.copy_from_slice(&f.chips[..7]);
        let head = f.head;
        let (lx, lw) = (x + p(24), w.saturating_sub(p(48)));

        // 드라이브 A | 보관함 | 드라이브 B (한 대면 드라이브 | 보관함)
        let box_w = p(164);
        let cell_w = lw.saturating_sub(box_w) / cols;
        self.cells = [(0, 0, 0, 0); MAX];
        let mut ats = [(0, 0, 0); MAX];
        for i in 0..self.count {
            let cx0 = lx + if i == 0 { 0 } else { cell_w + box_w };
            let cell = (
                cx0 + p(4),
                y + head + p(8),
                cell_w.saturating_sub(p(8)),
                cell_h.saturating_sub(p(8)),
            );
            self.cells[i] = cell;
            ats[i] = self.draw_drive(c, k, i, cell);
        }
        if self.count > 0 {
            self.draw_box(
                c,
                k,
                (
                    lx + cell_w,
                    y + head + p(8),
                    box_w,
                    cell_h.saturating_sub(p(8)),
                ),
                &ats,
            );
            self.shown_box = Some(box_kind(&self.disk_of(self.box_drive())));
        }

        // 고른 드라이브 알림 줄
        let iy = y + head + p(8) + cell_h;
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
        } else if let Some(s) = self.drives[..self.count].get(self.sel) {
            uifont::draw(
                c,
                Face::Regular,
                lx + p(4),
                iy,
                info,
                drive_label(s.n),
                p(13),
                MUTED,
                lw / 3,
            );
            let v = if !s.present {
                pick("없음", "Empty", "なし")
            } else if s.name.is_empty() {
                pick("디스크", "Disk", "ディスク")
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

    /// 고른 드라이브 칸 위에 최근 파일 풀다운 (창 안에만 그림)
    fn draw_recent(&mut self, c: &mut Canvas<'_>, k: Scale, d: usize) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (cx, cy, cw, _) = self.cells[self.sel];
        let (wx, _, ww, _) = self.win;
        let (rh, pad) = (p(28), p(6));
        let w = p(300).min(ww);
        let th = p(36);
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

    /// 들어간 정도 0~1040 (1000 = 다 들어감), 꺼내기 단추가 눌렸나
    fn pos_of(&self, i: usize) -> (u32, bool) {
        let s = &self.drives[i];
        match self.anim.filter(|a| a.at == i) {
            None => (if s.present { 1000 } else { 0 }, false),
            Some(a) => match a.kind {
                Move::Load if a.t < a.pre + FLY_MS => (0, false),
                Move::Load => (ease_click((a.t - a.pre - FLY_MS) * 1000 / IN_MS), false),
                // 단추가 눌리는 동안은 그대로, 그 뒤 튀어나옴
                Move::Out | Move::Next if a.t < PUSH_MS => (1000, true),
                Move::Out | Move::Next if a.t < OUT_MS => (
                    1000 - ease_out((a.t - PUSH_MS) * 1000 / (OUT_MS - PUSH_MS)),
                    a.t < PUSH_MS + 90,
                ),
                Move::Out => (0, false),
                // 다음 디스크: 보관함을 오가는 동안 드라이브는 비고, 새 디스크가 드라이브 위에 오면 들어감
                Move::Next if a.t < OUT_MS + 2 * FLY_MS => (0, false),
                Move::Next => (
                    ease_click((a.t - OUT_MS - 2 * FLY_MS) * 1000 / IN_MS),
                    false,
                ),
            },
        }
    }

    /// 드라이브 하나를 그리고, 디스크가 드라이브 위에 떠 있을 자리 `(x, y, 크기)` 를 돌려줌
    fn draw_drive(
        &self,
        c: &mut Canvas<'_>,
        k: Scale,
        i: usize,
        (x, y, w, h): (u32, u32, u32, u32),
    ) -> (u32, u32, u32) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let s = &self.drives[i];
        let sel = i == self.sel;
        if sel {
            boxed(c, x, y, w, h, p(12), p(2).max(1), ACC, CARD);
        }
        let anim = self.anim.is_some_and(|a| a.at == i);
        let disk = self.disk_of(i);
        let fly = self.fly_of(i);
        let body_w = p(230).min(w.saturating_sub(p(16)));
        let mid = x + w / 2;
        let body_h = p(58);
        let body_y = y + h - p(50) - body_h;
        let (pos, pushed) = self.pos_of(i);
        let side = (body_w * 62 / 100).min((body_y - y).saturating_sub(p(10)));
        let top_out = y + p(10);

        // 디스크: 위에 떠 있다가 드라이브 입구로. 입구 아래는 드라이브가 가림
        // 새 상자를 채우는 동안은 아직 보관함 안
        let filling = self
            .anim
            .is_some_and(|a| a.at == i && a.kind == Move::Load && a.t < a.pre);
        if (disk.present || anim) && fly.is_none() && !filling {
            let top_in = body_y + p(4) - side * 42 / 100; // 다 들어가도 이름표가 보이게 위쪽 4 할쯤 남김
            let top = top_out + (top_in.saturating_sub(top_out)) * pos / 1000;
            let show = side.min((body_y + p(4)).saturating_sub(top));
            draw_disk(c, k, &disk, (mid - side / 2, top, side), show);
        }

        // 드라이브 앞판
        let bx = mid - body_w / 2;
        rrect(c, bx + p(3), body_y + p(6), body_w, body_h, p(10), SHADOW);
        boxed(c, bx, body_y, body_w, body_h, p(10), t, THUMB, FACE);
        rect(
            c,
            bx + p(10),
            body_y + t + p(1),
            body_w.saturating_sub(p(20)),
            t,
            FACE_HI,
        ); // 위 모서리 빛
        // 입구
        let hole_w = body_w * 70 / 100;
        rrect(c, mid - hole_w / 2, body_y + p(4), hole_w, p(9), p(4), HOLE);
        // 입구 덮개: 디스크가 없으면 닫힌 문
        if !s.present && !anim {
            rrect(
                c,
                mid - hole_w / 2 + p(2),
                body_y + p(5),
                hole_w.saturating_sub(p(4)),
                p(5),
                p(2),
                FACE_HI,
            );
        }
        // 불: 읽기 초록·쓰기 빨강, 들어가는 중·들어간 뒤 잠깐 깜빡임
        let blink = |ms: u64| (ms / 110).is_multiple_of(2);
        let led = match (s.busy, anim, self.spin) {
            (2, _, _) => WRITE,
            (1, _, _) => READ,
            (_, true, _) => ACC,
            (_, _, Some((j, st))) if j == i && blink(self.now.saturating_sub(st)) => READ,
            _ => [0x3a, 0x40, 0x52],
        };
        let lr = p(9);
        let ly = body_y + body_h - p(20);
        if led != [0x3a, 0x40, 0x52] {
            rrect(
                c,
                bx + p(14) - p(3),
                ly - p(3),
                lr + p(6),
                lr + p(6),
                (lr + p(6)) / 2,
                mix(led, FACE, 35),
            );
        }
        rrect(c, bx + p(14), ly, lr, lr, lr / 2, led);
        // 드라이브 글자
        let tag = if s.n == 0 { "A" } else { "B" };
        let tw = uifont::width(Face::Bold, tag, p(13));
        uifont::draw(
            c,
            Face::Bold,
            bx + p(32),
            ly - p(5),
            lr + p(10),
            tag,
            p(13),
            MUTED,
            tw + p(2),
        );
        // 꺼내기 단추: 눌리면 낮고 어둡게
        let (ew, eh) = (p(34), p(12));
        let ex = bx + body_w - p(14) - ew;
        let ey = body_y + body_h - p(22) + if pushed { p(2) } else { 0 };
        rrect(c, ex, ey, ew, eh, p(5), if pushed { HOLE } else { FACE_HI });
        rrect(
            c,
            ex + p(2),
            ey + p(2),
            ew - p(4),
            eh - p(4),
            p(3),
            if pushed { FACE } else { [0x4c, 0x52, 0x62] },
        );

        // 이름표
        let label = drive_label(s.n);
        let lw = uifont::width(Face::Semi, label, p(13));
        uifont::draw(
            c,
            Face::Semi,
            mid.saturating_sub(lw / 2),
            body_y + body_h + p(4),
            p(20),
            label,
            p(13),
            if sel { ACC } else { TEXT },
            lw + p(2),
        );
        let mut sub = Txt::<64>::new();
        if !s.present {
            sub.push(pick("비어 있음", "Empty", "空き"));
        } else {
            sub.push(s.name.as_str());
            if s.set.1 > 1 {
                let mut n = [0u8; 12];
                sub.push(fmt_set(s.set, &mut n));
            }
        }
        let sw = uifont::width(Face::Regular, sub.as_str(), p(11)).min(w.saturating_sub(p(8)));
        uifont::draw(
            c,
            Face::Regular,
            mid.saturating_sub(sw / 2),
            body_y + body_h + p(24),
            p(16),
            sub.as_str(),
            p(11),
            MUTED,
            sw + p(1),
        );
        if s.present && s.wp {
            let wt = pick("쓰기 보호", "Write-protected", "書き込み禁止");
            // 앞판 안, 꺼내기 단추 왼쪽에 작은 표 (디스크 그림을 가리지 않게)
            let ww = uifont::width(Face::Semi, wt, p(10)) + p(14);
            let wx = ex.saturating_sub(ww + p(8));
            rrect(c, wx, ey - p(3), ww, p(18), p(9), mix(WARNTXT, FACE, 22));
            uifont::draw(
                c,
                Face::Semi,
                wx + p(7),
                ey - p(3),
                p(18),
                wt,
                p(10),
                WARNTXT,
                ww,
            );
        }

        (mid - side / 2, top_out, side)
    }
}

/// 0~255 를 글로
fn num(v: u8, buf: &mut [u8; 3]) -> &str {
    let mut n = 0;
    if v >= 100 {
        buf[n] = b'0' + v / 100;
        n += 1;
    }
    if v >= 10 {
        buf[n] = b'0' + v / 10 % 10;
        n += 1;
    }
    buf[n] = b'0' + v % 10;
    core::str::from_utf8(&buf[..=n]).unwrap_or("")
}

/// `a` 에서 `b` 로 `f` (0~1000) 만큼
fn lerp(a: u32, b: u32, f: u32) -> u32 {
    (i64::from(a) + (i64::from(b) - i64::from(a)) * i64::from(f) / 1000).max(0) as u32
}

impl DiskWin {
    /// 가운데 보관함 (옛날 3.5 인치 디스크 상자 — 뚜껑은 뒤로 젖혀 있고, 디스크가 꼬리표를 달고 앞에서 뒤로 줄지어 섬).
    /// 마지막으로 넣은 디스크가 한 장짜리면 여러 게임 디스크가 든 큰 상자 (드라이브 A 것은 앞에서 셋째, B 것은 다섯째),
    /// 여러 장 묶음이면 그 장 수만큼 번호 꼬리표가 붙은 묶음 상자. 드라이브에 든 장은 빈자리.
    /// `ats` = 드라이브마다 디스크가 드라이브 위에 떠 있을 자리 — 꺼내고 돌려 넣는 디스크가 여기와 보관함 칸 사이를 날아다님.
    fn draw_box(
        &self,
        c: &mut Canvas<'_>,
        k: Scale,
        (ax, ay, aw, ah): (u32, u32, u32, u32),
        ats: &[(u32, u32, u32); MAX],
    ) {
        let p = |v: u32| k.p(v);
        let b = self.box_drive();
        let d = self.disk_of(b);
        let lib = box_kind(&d).0;
        // 새 상자 채우기 (0~1000), 없으면 None
        let fill = self
            .anim
            .filter(|a| a.kind == Move::Load && a.t < a.pre)
            .map(|a| (a.t * 1000 / a.pre.max(1)) as u32);
        let (cw, ch) = if lib {
            (p(128), p(160))
        } else {
            (p(112), p(150))
        };
        let cx = ax + aw.saturating_sub(cw) / 2;
        let cy = (ay + ah).saturating_sub(p(50) + ch);
        let tot = if lib { LIB_N } else { d.set.1.min(CASE_MAX) };
        let lib_slot = |n: u8| LIB_SLOT + 2 * (n % 2);
        // 빈자리: 큰 상자면 한 장짜리가 든 드라이브마다, 묶음 상자면 그 묶음에서 든 장
        let gap = |j: u8| {
            if lib {
                (0..self.count).any(|i| {
                    let x = self.disk_of(i);
                    x.present && x.set.1 <= 1 && lib_slot(x.n) == j
                })
            } else {
                j == d.set.0
            }
        };
        let color = |j: u8| {
            if !lib {
                (
                    SHELL[usize::from(d.n) % MAX],
                    SHELL_HI[usize::from(d.n) % MAX],
                )
            } else if let Some(i) = (0..self.count).find(|&i| lib_slot(self.drives[i].n) == j) {
                let n = usize::from(self.drives[i].n) % MAX;
                (SHELL[n], SHELL_HI[n])
            } else {
                let o = LIB_COL[usize::from(j) % LIB_COL.len()];
                (o, mix(o, PAPER, 82))
            }
        };
        // 뚜껑: 연기빛 아크릴, 위가 넓은 사다리꼴 + 비스듬한 빛줄기. 디스크가 오가는 동안은 조금 더 열림
        let moving = self.anim.is_some_and(|a| self.fly_of(a.at).is_some());
        let lid_h = (p(40) + if moving { p(10) } else { 0 })
            * fill.map_or(1000, |f| 300 + 700 * ease(u64::from(f)) / 1000)
            / 1000;
        let lid_y = (cy + p(12)).saturating_sub(lid_h);
        for r in 0..lid_h {
            let inset = p(2) + r * p(7) / lid_h.max(1);
            let lw = cw.saturating_sub(2 * inset);
            rect(
                c,
                cx + inset,
                lid_y + r,
                lw,
                1,
                if r == 0 { CASE_EDGE } else { CASE_LID },
            );
            let g = lw * 18 / 100 + (lid_h - r) * p(10) / lid_h.max(1);
            rect(
                c,
                cx + inset + g,
                lid_y + r,
                p(7).min(lw.saturating_sub(g)),
                1,
                CASE_GLARE,
            );
        }
        rrect(c, cx, cy, cw, ch, p(7), CASE_BACK);
        rect(
            c,
            cx + p(4),
            cy + p(2),
            cw.saturating_sub(p(8)),
            p(1).max(1),
            CASE_EDGE,
        );
        let wall_h = p(42);
        let wall_top = cy + ch - wall_h;
        let (sx, sw) = (cx + p(9), cw.saturating_sub(p(18)));
        let pitch = p(13).min((wall_top.saturating_sub(cy + p(56))) / u32::from(tot.max(1)));
        let slot_top = |j: u8| wall_top - p(22) - u32::from(j.max(1) - 1) * pitch;
        let tab_w = p(22);
        let tab_step = if tot > 1 {
            sw.saturating_sub(tab_w) / u32::from(tot - 1)
        } else {
            0
        };
        let next = d.set.0 % tot.max(1) + 1;
        // 날아가는 디스크: (그릴 장, x, y, 크기) 와 꽂히는 칸
        let flying = self
            .anim
            .and_then(|a| self.fly_of(a.at).map(|f| (a.at, f)))
            .map(|(i, f)| {
                let fd = self.disk_of(i);
                let j = if lib {
                    lib_slot(fd.n)
                } else {
                    fd.set.0.clamp(1, tot.max(1))
                };
                let (a, bb) = (ats[i], (sx, slot_top(j), sw));
                let (from, to, u) = if f < 1000 {
                    (a, bb, f)
                } else {
                    (bb, a, f - 1000)
                };
                let e = ease(u64::from(u));
                let lift = p(36) * (4 * u * (1000 - u.min(1000)) / 1000) / 1000;
                (
                    (
                        fd,
                        lerp(from.0, to.0, e),
                        lerp(from.1, to.1, e).saturating_sub(lift),
                        lerp(from.2, to.2, e),
                    ),
                    j,
                )
            });
        let draw_fly = |c: &mut Canvas<'_>| {
            if let Some(((fd, fx, fy, size), _)) = flying {
                draw_disk(
                    c,
                    k,
                    &fd,
                    (fx, fy, size),
                    size.min((cy + ch).saturating_sub(fy)),
                );
            }
        };
        let hint = !lib && self.anim.is_none() && self.sel == b;
        // 뒤(번호 큰 장)부터 앞으로 — 날아가는 장은 제 칸 차례에 그려 앞 장들 뒤로 들어가게
        let mut drawn = flying.is_none();
        for j in (1..=tot).rev() {
            if !drawn && flying.is_some_and(|(_, fj)| j < fj) {
                draw_fly(c);
                drawn = true;
            }
            if gap(j) {
                continue; // 드라이브에 들었거나 날아가는 중
            }
            let (col, hi) = color(j);
            let lifted = hint && j == next;
            // 새 상자: 앞 장부터 차례로 아래에서 솟아 자리 잡음 (앞벽 아래는 가려짐)
            let sink = fill.map_or(0, |f| {
                let start = u32::from(j - 1) * 550 / u32::from(tot.max(1));
                let r = ease(u64::from(f.saturating_sub(start).min(450) * 1000 / 450));
                p(60) * (1000 - r) / 1000
            });
            let top = slot_top(j) - if lifted { p(5) } else { 0 } + sink;
            let tx = sx + u32::from(j - 1) * tab_step;
            rrect(
                c,
                tx,
                top - p(13),
                tab_w,
                p(17),
                p(3),
                if lifted { ACC } else { PAPER },
            );
            if lib {
                rect(
                    c,
                    tx + p(5),
                    top - p(8),
                    tab_w.saturating_sub(p(10)),
                    p(2),
                    col,
                ); // 번호 대신 색 줄
            } else {
                let mut nb = [0u8; 3];
                let t = num(j, &mut nb);
                let nw = uifont::width(Face::Bold, t, p(10));
                uifont::draw(
                    c,
                    Face::Bold,
                    tx + tab_w / 2 - nw / 2,
                    top - p(13),
                    p(13),
                    t,
                    p(10),
                    if lifted { PAPER } else { ON_ACC },
                    nw + p(1),
                );
            }
            rrect(
                c,
                sx,
                top,
                sw,
                (wall_top + p(4)).saturating_sub(top),
                p(3),
                col,
            );
            rect(
                c,
                sx + p(3),
                top + p(1),
                sw.saturating_sub(p(6)),
                p(1).max(1),
                hi,
            );
            // 디스크 윗부분 이름표 띠
            rect(
                c,
                sx + sw / 8,
                top + p(4),
                sw * 3 / 4,
                p(4).min(pitch.saturating_sub(p(5)).max(p(2))),
                PAPER,
            );
            let cut = p(6);
            for q in 0..cut {
                rect(c, sx + sw - cut + q, top + q, cut - q, 1, CASE_BACK);
            }
        }
        if !drawn {
            draw_fly(c);
        }
        // 앞벽: 연기빛 판 + 이름 (묶음이면 장 수와 몇째가 들었나 점)
        rrect(
            c,
            cx.saturating_sub(p(2)),
            wall_top,
            cw + p(4),
            wall_h,
            p(7),
            CASE_FRONT,
        );
        rect(
            c,
            cx + p(6),
            wall_top + p(2),
            cw.saturating_sub(p(12)),
            p(1).max(1),
            CASE_EDGE,
        );
        let mut lab = Txt::<24>::new();
        let mut nb = [0u8; 3];
        if lib {
            lab.push(pick("디스크 보관함", "Disk box", "ディスクボックス"));
        } else {
            lab.push(num(d.set.1, &mut nb));
            lab.push(pick("장 묶음", " disks", "枚組"));
        }
        let lw = uifont::width(Face::Semi, lab.as_str(), p(11)).min(cw);
        uifont::draw(
            c,
            Face::Semi,
            cx + cw / 2 - lw / 2,
            wall_top + p(6),
            p(20),
            lab.as_str(),
            p(11),
            TEXT,
            lw + p(1),
        );
        if lib {
            return;
        }
        let dots = u32::from(tot);
        let dg = p(9).min(cw.saturating_sub(p(16)) / dots.max(1));
        let dx0 = cx + cw / 2 - dg * dots / 2;
        for j in 1..=tot {
            let on = j == d.set.0;
            let r = if on { p(6) } else { p(4) };
            rrect(
                c,
                dx0 + u32::from(j - 1) * dg + (dg - r) / 2,
                wall_top + p(30) - r / 2,
                r,
                r,
                r / 2,
                if on { ACC } else { CASE_EDGE },
            );
        }
    }
}

/// 보관함 모양: (한 장짜리 큰 상자인가, 장 수)
fn box_kind(d: &Drive) -> (bool, u8) {
    let lib = !(d.present && d.set.1 > 1);
    (lib, if lib { LIB_N } else { d.set.1.min(CASE_MAX) })
}

/// `드라이브 A`·`드라이브 B`
fn drive_label(n: u8) -> &'static str {
    if n == 0 {
        pick("드라이브 A", "Drive A", "ドライブ A")
    } else {
        pick("드라이브 B", "Drive B", "ドライブ B")
    }
}

/// ` (2/3)`
fn fmt_set(set: (u8, u8), buf: &mut [u8; 12]) -> &str {
    let mut n = 0;
    let mut put = |b: u8| {
        buf[n] = b;
        n += 1;
    };
    put(b' ');
    put(b'(');
    for v in [set.0, set.1] {
        if v >= 10 {
            put(b'0' + v / 10 % 10);
        }
        put(b'0' + v % 10);
        if v == set.0 {
            put(b'/');
        }
    }
    put(b')');
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// `a` 를 `b` 위에 `pct` % 로 섞음
fn mix(a: [u8; 3], b: [u8; 3], pct: u32) -> [u8; 3] {
    core::array::from_fn(|i| ((u32::from(a[i]) * pct + u32::from(b[i]) * (100 - pct)) / 100) as u8)
}

/// 3.5 인치 디스크 (`side` 정사각, 위쪽 `show` 만 보임 — 아래는 드라이브 속). 금속 덮개가 아래(먼저 들어가는 쪽), 이름표가 위
fn draw_disk(c: &mut Canvas<'_>, k: Scale, s: &Drive, (x, y, side): (u32, u32, u32), show: u32) {
    let p = |v: u32| k.p(v);
    if show == 0 {
        return;
    }
    let col = SHELL[usize::from(s.n) % MAX];
    let hi = SHELL_HI[usize::from(s.n) % MAX];
    // 보이는 띠 [y, y + show) 안에서만 그리는 사각형
    let clip = |c: &mut Canvas<'_>, rx: u32, ry: u32, rw: u32, rh: u32, color: [u8; 3]| {
        let end = (ry + rh).min(y + show);
        if end > ry {
            rect(c, rx, ry, rw, end - ry, color);
        }
    };
    // 몸통 (위 두 모서리는 둥글게, 오른쪽 위는 비스듬히 잘림)
    let r = p(5);
    let body_h = show.min(side);
    rrect(c, x, y, side, body_h.max(2 * r), r, col);
    clip(c, x + p(2), y + p(2), side.saturating_sub(p(4)), p(2), hi); // 위 모서리 빛
    let cut = side / 9;
    for i in 0..cut.min(show) {
        rect(c, x + side - cut + i, y + i, cut - i, 1, CARD);
    }
    // 이름표 (위쪽)
    let (px, pw) = (x + side / 8, side - side / 4);
    let (py, ph) = (y + side / 14, side * 40 / 100);
    if py < y + show {
        let ph_v = ph.min(y + show - py);
        rrect(c, px, py, pw, ph_v.max(p(4)).min(ph), p(3), PAPER);
        let band = p(12).min(ph_v);
        clip(c, px, py, pw, band, STRIPES[if s.n == 0 { 3 } else { 0 }]);
        let mw = uifont::width(Face::Bold, "MSX", p(10));
        if band >= p(10) {
            uifont::draw(
                c,
                Face::Bold,
                px + pw / 2 - mw / 2,
                py,
                band,
                "MSX",
                p(10),
                PAPER,
                mw + p(2),
            );
        }
        if ph_v > band + p(12) {
            let name = s.name.as_str();
            let name = name.rsplit_once('.').map_or(name, |(a, _)| a);
            let nw = uifont::width(Face::Bold, name, p(11)).min(pw.saturating_sub(p(8)));
            uifont::draw(
                c,
                Face::Bold,
                px + pw / 2 - nw / 2,
                py + band,
                (ph_v - band).min(p(22)),
                name,
                p(11),
                ON_ACC,
                nw + p(1),
            );
            // 이름표 줄 두 개
            for j in 0..2u32 {
                clip(
                    c,
                    px + p(8),
                    py + band + p(24) + j * p(9),
                    pw.saturating_sub(p(16)),
                    1,
                    [0xc8, 0xcd, 0xe0],
                );
            }
        }
    }
    // 금속 덮개 (아래쪽, 가운데) + 창
    let (mx, mw) = (x + side * 27 / 100, side * 46 / 100);
    let (my, mh) = (y + side * 60 / 100, side * 36 / 100);
    clip(c, mx, my, mw, mh, METAL);
    clip(c, mx, my, mw, p(2), [0xe4, 0xe8, 0xf0]);
    clip(
        c,
        mx + mw * 60 / 100,
        my + p(6),
        mw / 6,
        mh.saturating_sub(p(12)),
        METAL_LO,
    );
    // 쓰기 보호 탭 (왼쪽 아래): 보호면 구멍이 열림
    let (tx, ty, ts) = (x + p(7), y + side - p(16), p(9));
    clip(c, tx, ty, ts, ts, if s.wp { HOLE } else { hi });
}


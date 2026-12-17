// made in Kim.T.W. 수정일 : 2026-12-08
//! 하드 디스크 창 (F10 ▶ 파일 ▶ 미디어 ▶ 하드 디스크) — 시안 `하드창_시안_20261206.png`·`하드창_움직임_시안_20261206.png`.
//! 위쪽 탭 둘: **이미지 하드**(하드 이미지를 IDE 마스터·슬레이브 랙에 꽂음)와 **가상 하드**(USB 폴더를 Nextor 드라이브 C~H 서랍에 꽂음).
//! 누르면 파일 고르기 창으로 갔다가 돌아와 하드가 랙에 들어가는 움직임을 보여 준다 (꺼내기는 거꾸로 튀어나옴).
//! 디스크 창(`diskwin`)과 같은 틀 — 여기는 상태·키·마우스·그림만, 실제로 넣고 빼는 일은 껍데기(`main.rs`)가 한다.
//! 1 단계: 창·랙·탭·움직임. (목록 열·DB 점검·최근 파일·디스켓 부팅은 다음 단계)

use crate::browse_ui::{
    ACC, CARD, HEADBG, LINE, MUTED, OK, ON_ACC, Scale, TEXT, THUMB, boxed, pick, rect,
};
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::toolwin::{Ptr, Txt};
use crate::uifont::{self, Face};

/// 이미지 하드 칸 수 (IDE 마스터·슬레이브) · 가상 하드 칸 수 (C~H)
pub const IMG_N: usize = 2;
pub const VHD_N: usize = 6;
/// 칸 번호: 0·1 = 이미지 하드, 2~7 = 가상 하드 C~H
pub const UNITS: usize = IMG_N + VHD_N;

const K_ESC: u8 = 0x01;
const K_ENTER: u8 = 0x1C;
const K_F2: u8 = 0x3C;
const K_F5: u8 = 0x3F;
const K_UP: u8 = 0x48;
const K_LEFT: u8 = 0x4B;
const K_RIGHT: u8 = 0x4D;
const K_DOWN: u8 = 0x50;
/// 하드 창의 꺼내기·마운트 풀기 키 (가상 하드 탐색기의 마운트 해제와 같은 F4). Del 은 부팅 때 디스켓 먼저에만 씀
const K_F4: u8 = 0x3E;
const K_I: u8 = 0x17;

/// 시안 `하드창_움직임_시안`: ① 고른 하드(폴더)가 점선 길을 따라 날아감 ② 꽂힘: 테두리가 호박색으로 한 번 빛남
/// ③ 원판이 빙글 돌며 읽는 중(불 호박) ④ 초록 불 + 마운트됨 띠
const FLY_MS: u64 = 420;
const CLICK_MS: u64 = 130;
const READ_MS: u64 = 560;
/// 들어가는 움직임 전체
const LOAD_MS: u64 = FLY_MS + CLICK_MS + READ_MS;
/// 꺼내기 열쇠가 눌리는 시간, 날아 나가는 시간까지 (거꾸로)
const PUSH_MS: u64 = 140;
const OUT_MS: u64 = 640;
/// 마운트됨 띠가 떠 있는 시간
const SPIN_MS: u64 = 3000;

const SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
const FACE: [u8; 3] = [0x2b, 0x2f, 0x3a];
const FACE_HI: [u8; 3] = [0x3a, 0x3f, 0x4d];
const HOLE: [u8; 3] = [0x0b, 0x0e, 0x24];
const PAPER: [u8; 3] = [0xf4, 0xf6, 0xff];
const TRAY: [u8; 3] = [0x4a, 0x50, 0x66];
const TRAY_HI: [u8; 3] = [0x5c, 0x63, 0x7c];
const FOLDER: [u8; 3] = [0xff, 0xc8, 0x3a];
const FOLDER_LO: [u8; 3] = [0xe0, 0xa2, 0x1c];
const DIM: [u8; 3] = [0x3a, 0x40, 0x52];

/// 칸 하나 (하드 이미지 또는 가상 하드 폴더)
#[derive(Clone, Copy, Default)]
pub struct Unit {
    pub present: bool,
    /// 이미지 파일 이름 / 폴더 이름
    pub name: Txt<40>,
    /// 크기 (MiB, 0 = 모름)
    pub mib: u32,
    /// 이미지 안 DOS (0 = 모름, 1 = MSX-DOS2, 2 = MSX-DOS1, 10 + n = Nextor n)
    pub dos: u8,
    /// USB 안 전체 경로 (이미지 파일 / 폴더)
    pub path: Txt<120>,
}

impl Unit {
    /// 안 DOS 이름 (모르면 빈 글)
    fn dos_label(&self) -> Txt<20> {
        let mut t = Txt::<20>::new();
        match self.dos {
            1 => t.push("MSX-DOS2"),
            2 => t.push("MSX-DOS1"),
            n if n > 10 => t.push("Nextor ").num(u64::from(n - 10)),
            _ => &mut t,
        };
        t
    }

    /// `이름 · 16 MiB · MSX-DOS2`
    fn describe(&self) -> Txt<72> {
        let mut t = Txt::<72>::new();
        t.push(self.name.as_str());
        if self.mib > 0 {
            t.push(" · ").num(u64::from(self.mib)).push(" MiB");
        }
        if self.dos != 0 {
            t.push(" · ").push(self.dos_label().as_str());
        }
        t
    }
}

/// 껍데기가 창에 알려 주는 모든 칸의 상태
#[derive(Clone, Copy, Default)]
pub struct State {
    pub unit: [Unit; UNITS],
    /// 하드 이미지가 하나라도 꽂혀 있다 (그러면 가상 하드는 못 씀)
    pub img_on: bool,
    /// 가상 하드 폴더가 하나라도 연결돼 있다 (그러면 이미지 하드는 못 씀)
    pub vhd_any: bool,
    /// USB 쓰기 허용 (꺼져 있으면 바뀐 곳은 메모리에만)
    pub write_ok: bool,
    /// 가상 하드를 IDE (Sunrise) 카트리지가 받고 있다 (MSX-DOS2 로 부팅, 9.0.23 `vhd_dos_mode`)
    pub sunrise: bool,
}

impl State {
    /// 모든 칸의 모양을 한 수로 (창을 떠날 때와 돌아왔을 때 비교 — 달라졌으면 들어가는 움직임)
    pub fn sig(&self) -> u32 {
        let mut h = 0x811C_9DC5u32;
        for u in &self.unit {
            h = (h ^ u32::from(u.present)).wrapping_mul(0x0100_0193);
            for b in u.name.as_str().bytes() {
                h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
            }
        }
        h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Close,
    /// 파일 고르기 창으로 (이미지 하드 칸 0·1)
    Insert(u8),
    /// 튀어나오는 움직임이 끝남 — 이제 뺀다 (이미지 하드 칸 0·1)
    Eject(u8),
    /// 가상 하드 폴더 고르기 창으로 (C~H = 0~5)
    Vhd(u8),
    /// 날아가는 움직임이 끝남 — 이제 연결을 끊는다 (C~H = 0~5)
    VhdOff(u8),
    /// MSX 를 다시 시작하고 창을 닫음
    Run,
    /// 다시 시작하되 부팅 때 Del 을 눌러 둠 — 하드보다 디스켓으로 먼저 부팅
    RunDisk,
}

impl Event {
    /// 이 일이 가리키는 칸 번호 (돌아왔을 때 그 칸에 초점)
    pub fn unit(self) -> Option<u8> {
        match self {
            Event::Insert(n) | Event::Eject(n) => Some(n),
            Event::Vhd(n) | Event::VhdOff(n) => Some(IMG_N as u8 + n),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Move {
    Load,
    Out,
}

#[derive(Clone, Copy)]
struct Anim {
    at: usize,
    kind: Move,
    start: Option<u64>,
    /// 지난 시간 (ms)
    t: u64,
}

pub struct HardWin {
    st: State,
    /// 0 = 이미지 하드, 1 = 가상 하드
    tab: u8,
    /// 탭마다 고른 칸 (이미지 0~1, 가상 0~5)
    sel: [usize; 2],
    anim: Option<Anim>,
    /// 들어간 뒤 불이 깜빡이는 칸과 시작 (ms)
    spin: Option<(usize, u64)>,
    now: u64,
    /// 알림 줄에 대신 보일 글 (다음 키·누름까지)
    pub note: &'static str,
    /// 선택창 뒤에 깔 때: 왼쪽 위로 비껴서 그림
    pub behind: bool,
    cells: [(u32, u32, u32, u32); UNITS],
    tabs: [(u32, u32, u32, u32); 2],
    chips: [(u32, u32, u32, u32); 6],
    /// 고른 하드의 정보 판을 펼쳤는가 (I 키)
    info: bool,
    /// 마지막으로 그린 칸 영역 (정보 판 자리)
    body: (u32, u32, u32, u32),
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

/// `a` 를 `b` 위에 `pct` % 로 섞음
fn mix(a: [u8; 3], b: [u8; 3], pct: u32) -> [u8; 3] {
    core::array::from_fn(|i| ((u32::from(a[i]) * pct + u32::from(b[i]) * (100 - pct)) / 100) as u8)
}

impl HardWin {
    /// 마운트되어 있는 쪽 탭을 열고, 탭마다 마운트된 첫 칸을 고른다 (가상 하드가 있으면 가상 하드 탭)
    pub fn new(st: &State) -> Self {
        let first = |from: usize, n: usize| (0..n).find(|&i| st.unit[from + i].present).unwrap_or(0);
        Self {
            st: *st,
            tab: u8::from(st.vhd_any),
            sel: [first(0, IMG_N), first(IMG_N, VHD_N)],
            anim: None,
            spin: None,
            now: 0,
            note: "",
            behind: false,
            cells: [(0, 0, 0, 0); UNITS],
            tabs: [(0, 0, 0, 0); 2],
            chips: [(0, 0, 0, 0); 6],
            info: false,
            body: (0, 0, 0, 0),
            win: (0, 0, 0, 0),
        }
    }

    /// 상태 바꾸기 (껍데기가 넣고 뺀 뒤)
    pub fn update(&mut self, st: &State) {
        self.st = *st;
    }

    /// 칸 `n`(0~7)에 초점. `inserted` = 방금 넣었으니 들어가는 움직임부터
    pub fn focus(&mut self, n: u8, inserted: bool) {
        let n = usize::from(n).min(UNITS - 1);
        let (tab, i) = if n < IMG_N { (0, n) } else { (1, n - IMG_N) };
        self.tab = tab as u8;
        self.sel[tab] = i;
        if inserted && self.st.unit[n].present {
            self.anim = Some(Anim {
                at: n,
                kind: Move::Load,
                start: None,
                t: 0,
            });
        }
    }

    fn cur(&self) -> usize {
        if self.tab == 0 {
            self.sel[0]
        } else {
            IMG_N + self.sel[1]
        }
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
        a.t = now_ms.saturating_sub(start);
        let len = match a.kind {
            Move::Load => LOAD_MS,
            Move::Out => OUT_MS,
        };
        if a.t >= len {
            self.anim = None;
            return match a.kind {
                Move::Load => {
                    self.spin = Some((a.at, now_ms));
                    (true, Event::None)
                }
                Move::Out if a.at < IMG_N => (true, Event::Eject(a.at as u8)),
                Move::Out => (true, Event::VhdOff((a.at - IMG_N) as u8)),
            };
        }
        self.anim = Some(a);
        (true, Event::None)
    }

    /// 탭 바꾸기 (F2)
    fn switch(&mut self) {
        self.tab ^= 1;
    }

    /// 칸 `n` 에서 Enter: 이미지는 파일 고르기, 가상 하드는 폴더 고르기
    fn enter(&mut self) -> Event {
        let n = self.cur();
        if self.tab == 0 {
            if self.st.vhd_any {
                self.note = pick(
                    "가상 하드가 마운트돼 있어 하드 이미지는 쓸 수 없습니다",
                    "A virtual hard disk is mounted; hard disk images can't be used",
                    "仮想ハードがマウントされているためイメージは使えません",
                );
            } else if n == 1 && !self.st.unit[0].present {
                self.note = pick(
                    "슬레이브는 마스터가 있어야 꽂을 수 있습니다",
                    "Insert the master first",
                    "先にマスターを入れてください",
                );
            } else {
                return Event::Insert(n as u8);
            }
        } else if self.st.img_on && !self.st.unit[n].present {
            self.note = pick(
                "하드 이미지가 있어 가상 하드는 쓸 수 없습니다",
                "A hard disk image is inserted; virtual hard disks can't be used",
                "ハードイメージがあるため仮想ハードは使えません",
            );
        } else {
            return Event::Vhd((n - IMG_N) as u8);
        }
        Event::None
    }

    /// 칸 `n` 에서 Del: 이미지는 꺼내기, 가상 하드는 연결 끊기 (움직임이 끝나면 일이 나감)
    fn del(&mut self) {
        let n = self.cur();
        if !self.st.unit[n].present {
            return;
        }
        if self.tab == 0 && self.st.vhd_any {
            self.note = pick(
                "가상 하드가 마운트돼 있어 하드 이미지는 다룰 수 없습니다",
                "A virtual hard disk is mounted",
                "仮想ハードがマウントされています",
            );
            return;
        }
        self.anim = Some(Anim {
            at: n,
            kind: Move::Out,
            start: None,
            t: 0,
        });
    }

    fn act(&mut self, chip: usize) -> Event {
        match chip {
            0 => {
                self.switch();
                Event::None
            }
            1 => {
                self.del();
                Event::None
            }
            2 => Event::Run,
            3 => Event::RunDisk,
            4 => {
                self.info = !self.info;
                Event::None
            }
            _ => Event::Close,
        }
    }

    /// 키 하나 + Shift 가 눌려 있는가 (Shift+F5 = 디스켓으로 부팅)
    pub fn key_with(&mut self, k: u8, shift: bool) -> Event {
        if shift && k & 0x7F == K_F5 && !self.moving() {
            self.note = "";
            return Event::RunDisk;
        }
        self.key(k)
    }

    fn moving(&self) -> bool {
        self.anim.is_some_and(|a| a.kind == Move::Out)
    }

    pub fn key(&mut self, k: u8) -> Event {
        // 튀어나오는 중에는 끝날 때까지 기다림
        if self.moving() {
            return Event::None;
        }
        self.note = "";
        let cols = if self.tab == 0 { IMG_N } else { 3 };
        let n = if self.tab == 0 { IMG_N } else { VHD_N };
        let s = self.sel[usize::from(self.tab)];
        match k & 0x7F {
            K_ESC => return Event::Close,
            K_LEFT => self.sel[usize::from(self.tab)] = (s + n - 1) % n,
            K_RIGHT => self.sel[usize::from(self.tab)] = (s + 1) % n,
            K_UP => self.sel[usize::from(self.tab)] = if s >= cols { s - cols } else { s },
            K_DOWN => self.sel[usize::from(self.tab)] = if s + cols < n { s + cols } else { s },
            K_ENTER => return self.enter(),
            K_F4 => self.del(),
            K_F2 => self.switch(),
            K_I => self.info = !self.info,
            K_F5 => return Event::Run,
            _ => {}
        }
        Event::None
    }

    pub fn mouse(&mut self, p: &Ptr) -> Event {
        if self.moving() {
            return Event::None;
        }
        if p.press != 0 {
            self.note = "";
        }
        if p.press & 2 != 0 {
            return Event::Close;
        }
        if p.press & 1 != 0
            && let Some(t) = (0..2).find(|&t| hit(self.tabs[t], p.x, p.y))
        {
            self.tab = t as u8;
            return Event::None;
        }
        let range = if self.tab == 0 {
            0..IMG_N
        } else {
            IMG_N..UNITS
        };
        // 정보 판이 펼쳐져 있으면 칸은 가려져 있음: 판을 누르면 접음
        if self.info && p.press & 1 != 0 && hit(self.body, p.x, p.y) {
            self.info = false;
            return Event::None;
        }
        if self.info {
            if p.press & 1 != 0
                && let Some(i) = (0..6).find(|&i| hit(self.chips[i], p.x, p.y))
            {
                return self.act(i);
            }
            return Event::None;
        }
        if let Some(n) = range.clone().find(|&n| hit(self.cells[n], p.x, p.y)) {
            if p.moved || p.press & 1 != 0 {
                self.sel[usize::from(self.tab)] = n - range.start;
            }
            if p.press & 1 != 0 {
                return self.enter();
            }
        } else if p.press & 1 != 0
            && let Some(i) = (0..6).find(|&i| hit(self.chips[i], p.x, p.y))
        {
            return self.act(i);
        }
        Event::None
    }

    /// 고른 칸의 정보 판 (I 키): 종류·이름·경로·크기·안 DOS·쓰기
    fn draw_info(&mut self, c: &mut Canvas<'_>, k: Scale, (x, y, w, h): (u32, u32, u32, u32)) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        self.body = (x, y, w, h);
        boxed(c, x, y, w, h, p(12), t, ACC, HEADBG);
        let n = self.cur();
        let u = &self.st.unit[n];
        let mut head = Txt::<48>::new();
        head.push(pick("하드 정보", "Hard disk info", "ハード情報"))
            .push(" — ")
            .push(unit_label(&self.st, n).as_str());
        uifont::draw(
            c,
            Face::Bold,
            x + p(20),
            y + p(8),
            p(30),
            head.as_str(),
            p(15),
            ACC,
            w.saturating_sub(p(40)),
        );
        rect(c, x + p(20), y + p(42), w.saturating_sub(p(40)), t, LINE);
        if !u.present {
            uifont::draw(
                c,
                Face::Regular,
                x + p(20),
                y + p(56),
                p(24),
                pick("비어 있음", "Empty", "空き"),
                p(14),
                MUTED,
                w,
            );
            return;
        }
        let kind = match n {
            0 => pick(
                "IDE 마스터 (하드 이미지)",
                "IDE master (disk image)",
                "IDEマスター(イメージ)",
            ),
            1 => pick(
                "IDE 슬레이브 (하드 이미지)",
                "IDE slave (disk image)",
                "IDEスレーブ(イメージ)",
            ),
            _ => pick(
                "X86MSX VHD (USB 폴더)",
                "X86MSX VHD (USB folder)",
                "X86MSX VHD(USBフォルダ)",
            ),
        };
        let mut size = Txt::<24>::new();
        if u.mib > 0 {
            size.num(u64::from(u.mib)).push(" MiB");
        } else {
            size.push("-");
        }
        let dos = u.dos_label();
        let dos_s = if dos.is_empty() {
            pick("알 수 없음", "Unknown", "不明")
        } else {
            dos.as_str()
        };
        let write = if self.st.write_ok {
            pick(
                "허용 (바뀐 곳을 USB 에 씀)",
                "On (changes go to USB)",
                "許可(USBに書込)",
            )
        } else {
            pick(
                "읽기 전용 (바뀐 곳은 메모리에만)",
                "Read-only (changes stay in memory)",
                "読取専用(メモリのみ)",
            )
        };
        let rows = [
            (pick("종류", "Type", "種類"), kind),
            (pick("이름", "Name", "名前"), u.name.as_str()),
            (pick("경로", "Path", "パス"), u.path.as_str()),
            (pick("크기", "Size", "サイズ"), size.as_str()),
            (pick("안의 DOS", "DOS inside", "内部DOS"), dos_s),
            (pick("쓰기", "Write", "書込"), write),
        ];
        let lw = p(110);
        for (i, (kk, vv)) in rows.iter().enumerate() {
            let ry = y + p(54) + i as u32 * p(36);
            uifont::draw(c, Face::Regular, x + p(20), ry, p(30), kk, p(13), MUTED, lw);
            uifont::draw(
                c,
                Face::Semi,
                x + p(20) + lw,
                ry,
                p(30),
                vv,
                p(13),
                TEXT,
                w.saturating_sub(lw + p(40)),
            );
        }
    }

    /// 날아가는 그림의 길 위 자리 0~1000 (0 = 출발, 1000 = 슬롯). 날고 있지 않으면 `None`
    fn fly_of(&self) -> Option<(usize, u32)> {
        let a = self.anim?;
        let f = match a.kind {
            Move::Load if a.t < FLY_MS => ease(a.t * 1000 / FLY_MS),
            Move::Out if a.t >= PUSH_MS => {
                1000 - ease_out((a.t - PUSH_MS) * 1000 / (OUT_MS - PUSH_MS))
            }
            _ => return None,
        };
        Some((a.at, f))
    }

    /// 칸 안에 하드(이름표)가 보이는가: 들어갈 때는 날아온 뒤부터, 꺼낼 때는 열쇠가 눌릴 때까지
    fn face_shown(&self, u: usize) -> bool {
        match self.anim.filter(|a| a.at == u) {
            None => self.st.unit[u].present,
            Some(a) => match a.kind {
                Move::Load => a.t >= FLY_MS,
                Move::Out => a.t < PUSH_MS,
            },
        }
    }

    /// 그리고 창 자리(그림자 포함)를 돌려줌
    pub fn draw(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (info, body_h) = (p(36), p(300));
        let w = p(700).min(c.w);
        // 아래 키 칩 (마우스로도 누름). Enter 는 누구나 알아서 안 적음
        let chips = [
            (
                "F2",
                if self.tab == 0 {
                    pick("가상 하드로", "Virtual disks", "仮想ハードへ")
                } else {
                    pick("이미지 하드로", "Disk images", "イメージハードへ")
                },
            ),
            (
                "F4",
                if self.tab == 0 {
                    pick("꺼내기", "Eject", "取り出す")
                } else {
                    pick("마운트 풀기", "Unmount", "マウント解除")
                },
            ),
            (
                "F5",
                pick("리셋하고 실행", "Reset and run", "リセットして実行"),
            ),
            (
                "Shift+F5",
                pick("디스켓으로 부팅", "Boot from floppy", "ディスクで起動"),
            ),
            (
                "I",
                if self.info {
                    pick("정보 접기", "Hide info", "情報を閉じる")
                } else {
                    pick("하드 정보", "Disk info", "ハード情報")
                },
            ),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        let h = crate::browse_ui::frame_h(
            k,
            p(8) + body_h + info,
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
            pick("하드 디스크", "Hard Disk", "ハードディスク"),
            "",
            "",
            &chips,
            true,
        );
        self.chips.copy_from_slice(&f.chips[..6]);
        let head = f.head;
        let (lx, lw) = (x + p(24), w.saturating_sub(p(48)));
        // 이 탭이 쓰는 길 (알약)
        let tag = if self.tab == 0 {
            "IDE"
        } else if self.st.sunrise {
            "IDE (Sunrise)"
        } else {
            "X86MSX VHD"
        };
        let gw = uifont::width(Face::Regular, tag, p(11)) + p(20);
        let gx = f.title_end + p(14);
        boxed(
            c,
            gx,
            y + (head - p(26)) / 2,
            gw,
            p(26),
            p(13),
            t,
            ACC,
            CARD,
        );
        uifont::draw(c, Face::Regular, gx + p(10), y, head, tag, p(11), ACC, gw);
        self.draw_tabs(c, k, (lx + lw, y, head));

        // 칸들
        self.cells = [(0, 0, 0, 0); UNITS];
        let by = y + head + p(8);
        let bh = body_h.saturating_sub(p(8));
        if self.info {
            self.draw_info(c, k, (lx, by, lw, bh));
        } else if self.tab == 0 {
            let cw = lw / IMG_N as u32;
            for i in 0..IMG_N {
                let cell = (lx + i as u32 * cw + p(4), by, cw.saturating_sub(p(8)), bh);
                self.cells[i] = cell;
                self.draw_unit(c, k, i, cell, true);
            }
        } else {
            let (cw, rh) = (lw / 3, bh / 2);
            for i in 0..VHD_N {
                let cell = (
                    lx + (i as u32 % 3) * cw + p(4),
                    by + (i as u32 / 3) * rh,
                    cw.saturating_sub(p(8)),
                    rh.saturating_sub(p(6)),
                );
                self.cells[IMG_N + i] = cell;
                self.draw_unit(c, k, IMG_N + i, cell, false);
            }
        }
        // 날아가는 그림: 칸 아래쪽에서 점선 길을 따라 슬롯으로 (꺼낼 때는 거꾸로)
        if let Some((u, f)) = self.fly_of() {
            let (cx, cy, cw, ch) = self.cells[u];
            let big = u < IMG_N;
            let e = (
                cx + cw / 2,
                cy + if big { p(96 + 9 + 18) } else { p(36 + 9 + 12) },
            );
            let s = if big {
                (cx + p(30), cy + ch - p(6))
            } else {
                (cx + p(30), (by + bh).min(cy + ch + p(40)))
            };
            let c0 = (s.0, e.1.saturating_sub(p(10)));
            let mut j = 0;
            while j < f {
                let q = bez(s, c0, e, j);
                rect(
                    c,
                    q.0.saturating_sub(p(2)),
                    q.1.saturating_sub(p(2)),
                    p(4),
                    p(4),
                    ACC,
                );
                j += 70;
            }
            let q = bez(s, c0, e, f);
            if big {
                draw_disc(c, k, q.0, q.1, p(24), f);
            } else {
                draw_folder(
                    c,
                    k,
                    q.0.saturating_sub(p(22)),
                    q.1.saturating_sub(p(17)),
                    p(44),
                    p(34),
                );
            }
        }

        // 고른 칸 알림 줄
        let iy = y + head + p(8) + body_h;
        rect(c, lx, iy, lw, t, LINE);
        let banner = self
            .spin
            .filter(|&(_, s)| self.now.saturating_sub(s) < SPIN_MS && self.anim.is_none());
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
        } else if let Some((u, _)) = banner {
            boxed(
                c,
                lx,
                iy + p(2),
                lw,
                info.saturating_sub(p(2)),
                p(8),
                t,
                OK,
                mix(OK, CARD, 18),
            );
            let mut m = Txt::<96>::new();
            m.push(unit_label(&self.st, u).as_str())
                .push(" ")
                .push(strip_ext(self.st.unit[u].name.as_str()))
                .push(" ")
                .push(pick("마운트됨", "mounted", "マウントしました"))
                .push(" · F5 = ")
                .push(pick(
                    "리셋하고 이 하드로 부팅",
                    "reset and boot from it",
                    "リセットして起動",
                ));
            let mw = uifont::width(Face::Semi, m.as_str(), p(13)).min(lw);
            uifont::draw(
                c,
                Face::Semi,
                lx + (lw - mw) / 2,
                iy + p(2),
                info.saturating_sub(p(2)),
                m.as_str(),
                p(13),
                OK,
                mw + p(2),
            );
        } else {
            let n = self.cur();
            uifont::draw(
                c,
                Face::Regular,
                lx + p(4),
                iy,
                info,
                unit_label(&self.st, n).as_str(),
                p(13),
                MUTED,
                lw / 3,
            );
            // 오른쪽: 디스켓 먼저 부팅 안내 (시안 — 칸의 이름·크기는 랙 아래에 있음)
            let v = pick(
                "부팅 때 Del 을 누르고 있으면 디스켓 먼저",
                "Hold Del while booting to boot from floppy first",
                "起動中 Del を押し続けるとディスク優先",
            );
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
        (x, y, (w + p(6)).min(c.w - x), (h + p(12)).min(c.h - y))
    }

    /// 오른쪽 위 탭 둘: 이미지 하드 | 가상 하드
    fn draw_tabs(&mut self, c: &mut Canvas<'_>, k: Scale, (right, y, head): (u32, u32, u32)) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let names = [
            pick("이미지 하드", "Disk images", "イメージ"),
            pick("가상 하드", "Virtual", "仮想ハード"),
        ];
        let ws = [
            uifont::width(Face::Semi, names[0], p(12)) + p(28),
            uifont::width(Face::Semi, names[1], p(12)) + p(28),
        ];
        let th = p(30);
        let total = ws[0] + ws[1] + p(4);
        let tx = right.saturating_sub(total);
        let ty = y + (head - th) / 2;
        boxed(
            c,
            tx.saturating_sub(p(3)),
            ty.saturating_sub(p(3)),
            total + p(6),
            th + p(6),
            p(10),
            t,
            LINE,
            HEADBG,
        );
        let mut x = tx;
        for i in 0..2 {
            let on = usize::from(self.tab) == i;
            let r = (x, ty, ws[i], th);
            self.tabs[i] = r;
            if on {
                rrect(c, r.0, r.1, r.2, r.3, p(8), ACC);
            }
            let tw = uifont::width(Face::Semi, names[i], p(12));
            uifont::draw(
                c,
                Face::Semi,
                r.0 + (r.2 - tw.min(r.2)) / 2,
                r.1,
                th,
                names[i],
                p(12),
                if on { ON_ACC } else { MUTED },
                r.2,
            );
            x += ws[i] + p(4);
        }
    }

    /// 랙 칸 하나: 이미지 하드(`big`)는 큰 랙, 가상 하드는 작은 서랍
    fn draw_unit(
        &self,
        c: &mut Canvas<'_>,
        k: Scale,
        u: usize,
        (x, y, w, h): (u32, u32, u32, u32),
        big: bool,
    ) {
        let p = |v: u32| k.p(v);
        let t = k.line();
        let sel = self.cur() == u;
        let u_ = &self.st.unit[u];
        let anim = self.anim.filter(|a| a.at == u);
        // 꽂히는 순간: 테두리가 호박색으로 한 번 빛남
        if anim.is_some_and(|a| a.kind == Move::Load && (FLY_MS..FLY_MS + CLICK_MS).contains(&a.t))
        {
            boxed(
                c,
                x.saturating_sub(p(4)),
                y.saturating_sub(p(4)),
                w + p(8),
                h + p(8),
                p(15),
                p(4),
                mix(ACC, CARD, 45),
                CARD,
            );
        }
        if sel {
            boxed(c, x, y, w, h, p(12), p(2).max(1), ACC, CARD);
        }
        let (bw, bh) = if big {
            (p(250).min(w.saturating_sub(p(16))), p(84))
        } else {
            (p(176).min(w.saturating_sub(p(16))), p(54))
        };
        let mid = x + w / 2;
        let bx = mid - bw / 2;
        let by = y + if big { p(96) } else { p(36) };

        // 앞판
        let r = p(10);
        rrect(c, bx + p(3), by + p(6), bw, bh, r, SHADOW);
        boxed(c, bx, by, bw, bh, r, t, THUMB, FACE);
        rect(
            c,
            bx + p(10),
            by + t + p(1),
            bw.saturating_sub(p(20)),
            t,
            FACE_HI,
        ); // 위 모서리 빛
        // 슬롯
        let (hx, hw) = (bx + bw * 7 / 100, bw * 86 / 100);
        let hh = if big { p(36) } else { p(24) };
        let hy = by + p(9);
        rrect(c, hx, hy, hw, hh, p(6), HOLE);
        if self.face_shown(u) {
            if big {
                // 이름표 쪽지(초록 띠) + 이름 알약
                let (mw, mh) = (p(30), p(22));
                let (mx, my) = (hx + p(8), hy + (hh - mh) / 2);
                rrect(c, mx, my, mw, mh, p(3), PAPER);
                rrect(c, mx, my, mw, p(7), p(3), OK);
                rect(c, mx + p(5), my + p(11), mw - p(10), 1, [0xc8, 0xcd, 0xe0]);
                rect(c, mx + p(5), my + p(15), mw - p(10), 1, [0xc8, 0xcd, 0xe0]);
                pill(
                    c,
                    k,
                    hx + p(46),
                    hy + (hh - p(20)) / 2,
                    hw.saturating_sub(p(54)),
                    p(20),
                    strip_ext(u_.name.as_str()),
                );
            } else {
                draw_folder(c, k, hx + p(8), hy + (hh - p(15)) / 2, p(20), p(15));
                pill(
                    c,
                    k,
                    hx + p(34),
                    hy + (hh - p(18)) / 2,
                    hw.saturating_sub(p(42)),
                    p(18),
                    u_.name.as_str(),
                );
            }
        }
        // 불: 날아오는 동안 꺼짐, 꽂힌 뒤 읽는 중 호박, 다 읽으면 초록, 비어 있으면 어둡게
        let led = if let Some(a) = anim {
            if a.kind == Move::Load && a.t < FLY_MS {
                DIM
            } else if a.kind == Move::Out && a.t < PUSH_MS {
                OK
            } else {
                ACC
            }
        } else if u_.present {
            OK
        } else {
            DIM
        };
        let lr = if big { p(9) } else { p(8) };
        let ly = by + bh - if big { p(24) } else { p(18) };
        if led != DIM {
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
        let tag = u_letter(u);
        let tgw = uifont::width(Face::Bold, tag, p(12));
        uifont::draw(
            c,
            Face::Bold,
            bx + p(32),
            ly - p(4),
            lr + p(8),
            tag,
            p(12),
            MUTED,
            tgw + p(2),
        );
        // 잠금 열쇠: 눌리면 낮고 어둡게
        let pushed = anim.is_some_and(|a| a.kind == Move::Out && a.t < PUSH_MS + 90);
        let kd = if big { p(18) } else { p(14) };
        let (kx, ky) = (
            bx + bw - p(14) - kd,
            ly - (kd - lr) / 2 + if pushed { p(2) } else { 0 },
        );
        rrect(
            c,
            kx,
            ky,
            kd,
            kd,
            kd / 2,
            if pushed { HOLE } else { FACE_HI },
        );
        rrect(
            c,
            kx + p(3),
            ky + p(3),
            kd - p(6),
            kd - p(6),
            (kd - p(6)) / 2,
            if pushed { FACE } else { [0x4c, 0x52, 0x62] },
        );
        rect(
            c,
            kx + kd / 2 - 1,
            ky + p(4),
            p(2).max(1),
            kd.saturating_sub(p(8)),
            if pushed { HOLE } else { FACE },
        );

        // 읽는 중: 원판이 빙글 돎 (시안 ③)
        if anim.is_some_and(|a| a.kind == Move::Load && a.t >= FLY_MS + CLICK_MS) {
            let sz = if big { p(48) } else { p(34) };
            draw_spin(c, k, bx + bw - sz - p(4), by + bh - p(8), sz, self.now);
        }

        // 이름표
        let label = unit_label(&self.st, u);
        let label = label.as_str();
        let lw = uifont::width(Face::Semi, label, p(13));
        let ty = by + bh + p(6);
        uifont::draw(
            c,
            Face::Semi,
            mid.saturating_sub(lw / 2),
            ty,
            p(20),
            label,
            p(13),
            if sel { ACC } else { TEXT },
            lw + p(2),
        );
        let d = u_.describe();
        let sub = match anim {
            Some(a) if a.kind == Move::Out => pick("빼는 중…", "Ejecting…", "取り出し中…"),
            Some(a) if a.t < FLY_MS => pick("마운트 중…", "Mounting…", "マウント中…"),
            Some(a) if a.t < FLY_MS + CLICK_MS => {
                pick("찰칵 — 마운트됨", "Click — mounted", "カチッ — マウント")
            }
            Some(_) => pick("읽는 중…", "Reading…", "読み込み中…"),
            None if !u_.present => pick("비어 있음", "Empty", "空き"),
            None => d.as_str(),
        };
        let sw = uifont::width(Face::Regular, sub, p(11)).min(w.saturating_sub(p(8)));
        uifont::draw(
            c,
            Face::Regular,
            mid.saturating_sub(sw / 2),
            ty + p(20),
            p(16),
            sub,
            p(11),
            MUTED,
            sw + p(1),
        );
    }
}

/// 랙 얼굴의 표: 이미지 `A`·`B` / 가상 하드 서랍 `1`~`6`
fn u_letter(u: usize) -> &'static str {
    ["A", "B", "1", "2", "3", "4", "5", "6"][u.min(UNITS - 1)]
}

/// MSX 에서 받는 드라이브 글자 (마스터님과 정함: 하드가 A: 부터). 이미지 하드 마스터 A:·슬레이브 B:,
/// 가상 하드는 이은 서랍만 차례대로 A: 부터 (빈 서랍은 글자 없음 — `None`)
fn drive_of(st: &State, u: usize) -> Option<char> {
    match u {
        0 => Some('A'),
        1 => Some('B'),
        _ if !st.unit[u].present => None,
        _ => Some((b'A' + (IMG_N..u).filter(|&k| st.unit[k].present).count() as u8) as char),
    }
}

/// 이미지: `마스터 (A:)`·`슬레이브 (B:)`, 가상 하드: `하드 1`~`하드 6` (이었으면 뒤에 받는 글자 `(A:)` …)
fn unit_label(st: &State, u: usize) -> Txt<24> {
    let mut t = Txt::<24>::new();
    match u {
        0 => {
            t.push(pick("마스터", "Master", "マスター"));
        }
        1 => {
            t.push(pick("슬레이브", "Slave", "スレーブ"));
        }
        _ => {
            t.push(pick("하드 ", "Hard ", "ハード ")).push(u_letter(u));
        }
    }
    if let Some(d) = drive_of(st, u) {
        let b = [b' ', b'(', d as u8, b':', b')'];
        t.push(core::str::from_utf8(&b).unwrap_or(""));
    }
    t
}

/// 확장자를 뗀 이름
fn strip_ext(n: &str) -> &str {
    n.rsplit_once('.').map_or(n, |(a, _)| a)
}

/// 슬롯 속 이름 알약
fn pill(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32, text: &str) {
    let p = |v: u32| k.p(v);
    rrect(c, x, y, w, h, p(5), FACE_HI);
    uifont::draw(
        c,
        Face::Semi,
        x + p(8),
        y,
        h,
        text,
        p(11),
        TEXT,
        w.saturating_sub(p(12)),
    );
}

/// 폴더 그림 (노란 몸통 + 귀)
fn draw_folder(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
    let p = |v: u32| k.p(v);
    rrect(c, x, y, w * 45 / 100, h / 3, p(3), FOLDER_LO);
    rrect(c, x, y + h / 6, w, h - h / 6, p(4), FOLDER);
    rect(
        c,
        x + p(3),
        y + h / 6 + p(2),
        w.saturating_sub(p(6)),
        1,
        [0xff, 0xe0, 0x88],
    );
}

/// 두 점 `s`·`e` 사이를 `c` 로 휘어 가는 길 위의 `f`(0~1000) 자리
fn bez(s: (u32, u32), c: (u32, u32), e: (u32, u32), f: u32) -> (u32, u32) {
    let (f, g) = (i64::from(f), 1000 - i64::from(f));
    let at = |a: u32, b: u32, d: u32| {
        ((g * g * i64::from(a) + 2 * g * f * i64::from(b) + f * f * i64::from(d)) / 1_000_000)
            .max(0) as u32
    };
    (at(s.0, c.0, e.0), at(s.1, c.1, e.1))
}

/// 날아가는 하드 원판 (가운데 `(cx, cy)`, 반지름 `r`): 쟁반 + 고리 + 가운데 점 + 호박색 바늘
fn draw_disc(c: &mut Canvas<'_>, k: Scale, cx: u32, cy: u32, r: u32, f: u32) {
    let p = |v: u32| k.p(v);
    let (x, y) = (cx.saturating_sub(r), cy.saturating_sub(r));
    rrect(c, x + p(2), y + p(4), 2 * r, 2 * r, p(9), SHADOW);
    rrect(c, x, y, 2 * r, 2 * r, p(9), TRAY);
    rect(
        c,
        x + p(6),
        y + p(2),
        (2 * r).saturating_sub(p(12)),
        1,
        TRAY_HI,
    );
    let ring = r * 2 / 3;
    rrect(
        c,
        cx.saturating_sub(ring),
        cy.saturating_sub(ring),
        2 * ring,
        2 * ring,
        ring,
        TRAY_HI,
    );
    rrect(
        c,
        cx.saturating_sub(ring) + p(3),
        cy.saturating_sub(ring) + p(3),
        (2 * ring).saturating_sub(p(6)),
        (2 * ring).saturating_sub(p(6)),
        ring.saturating_sub(p(3)),
        TRAY,
    );
    rrect(
        c,
        cx.saturating_sub(p(3)),
        cy.saturating_sub(p(3)),
        p(6),
        p(6),
        p(3),
        PAPER,
    );
    // 바늘: 날아가며 조금 돎
    let (dx, dy) = [(1, -1), (1, 0), (1, 1), (0, 1)][((f / 250) as usize).min(3)];
    let (ex, ey) = (
        (cx as i32 + dx * ring as i32 * 2 / 3) as u32,
        (cy as i32 + dy * ring as i32 * 2 / 3) as u32,
    );
    rrect(
        c,
        ex.saturating_sub(p(2)),
        ey.saturating_sub(p(2)),
        p(4),
        p(4),
        p(2),
        ACC,
    );
}

/// 읽는 중 원판 (시안 ③): 둥근 상자 안에서 점 12개가 꼬리를 끌며 돎
fn draw_spin(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, size: u32, ms: u64) {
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
    let p = |v: u32| k.p(v);
    boxed(c, x, y, size, size, p(9), k.line(), ACC, FACE);
    let (cx, cy) = ((x + size / 2) as i32, (y + size / 2) as i32);
    let rad = (size * 30 / 100) as i32;
    let head = (ms / 55 % 12) as usize;
    let d = p(4);
    for (i, (ux, uy)) in RING.iter().enumerate() {
        let age = ((head + 12 - i) % 12) as u32;
        let col = mix(ACC, FACE, 100u32.saturating_sub(age * 8));
        rrect(
            c,
            (cx + ux * rad / 1000) as u32 - d / 2,
            (cy + uy * rad / 1000) as u32 - d / 2,
            d,
            d,
            d / 2,
            col,
        );
    }
    rrect(
        c,
        cx as u32 - p(2),
        cy as u32 - p(2),
        p(4),
        p(4),
        p(2),
        PAPER,
    );
}


// made in Kim.T.W. 수정일 : 2026-12-04
//! 머신 설정 편집기 창 (UI-2, 9.0.23 `fe_medit.inc`·`fe_medit_ui.inc` · `medit.c` — 빠진기능표 U-14).
//!
//! USB 의 `Machines\<기종>\config.ini`(blueMSX 꼴)를 읽어 고치고 다시 쓴다. 자료는 `msx_core::medit`(9.0.23 `medit.c` 이식)가 맡고,
//! 모르는 구역·키는 그대로 보존한다. 저장 전에 검사(`MeMachine::check`)하고 문제가 있으면 목록을 보여 주며 저장하지 않는다.
//!
//! 배치(blueMSX+ 와 같음): 위 "머신 설정" 풀다운 → 탭 넷(슬롯 배치·메모리·칩 에뮬레이션·본체설정) → 단추 저장·다른 이름으로·실행·닫기.
//! 키: ↑/↓ 항목(탭 안) · ←/→ 값 · Enter 풀다운 열기·고치기 · PgUp/PgDn 탭 · F3 머신 설정 · Ins/Del 슬롯 줄 · F2 저장(고친 것이 있을 때) ·
//! F4 다른 이름으로 · F5 실행(저장하고 그 머신으로 다시 시작 — [`ToolWin::wants_run`]) · Esc 닫기. 마우스로도 탭·풀다운·라디오·체크·단추를 누른다.
//! 한계: 저장만 되고 에뮬레이션에 쓰이지 않는 값(비디오 램·Z80/R800 주파수·시스템 형식)이 있다 — 칸 아래 안내 글.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::menu::{self, Listing};
use crate::overlay::{Canvas, HELP, NOTE, TEXT};
use crate::propwin::{SlotCell, SlotMap};
use crate::toolwin::*;
use msx_core::medit::{self, K, MeMachine, MeSlot, Problem};
use msx_core::profile::Profile;

const BUF: usize = 16 << 10;
/// "다른 이름으로"에서 머신 폴더의 파일 하나를 옮길 수 있는 크기 (9.0.23 `me_copy_files`)
pub const COPY: usize = 4 << 20;
/// 작업 자리: 읽은 원문 + 쓸 글 + 파일 복사
pub const WORK: usize = 2 * BUF + COPY;
/// 머신 이름 목록 자리 (`Machines` 아래 폴더 이름 — 길이 한 바이트 + 이름 차례. 1000 개쯤). [`WORK`] 바로 뒤에 이어 붙여 넘긴다
pub const NAMES: usize = 64 << 10;

/// `Machines` 아래 폴더 이름 목록 — `Listing` 은 255 칸·16 KB 까지라 많은 머신이 잘렸다. 이름 차례(대소문자 무시)로 끼워 넣어 차곡차곡 담는다
struct MList<'a> {
    buf: &'a mut [u8],
    n: usize,
    used: usize,
}

impl<'a> MList<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, n: 0, used: 0 }
    }

    fn clear(&mut self) {
        (self.n, self.used) = (0, 0);
    }

    fn len(&self) -> usize {
        self.n
    }

    /// `i` 번째 이름의 `buf` 안 자리
    fn at(&self, i: usize) -> usize {
        let mut o = 0;
        for _ in 0..i {
            o += 1 + usize::from(self.buf[o]);
        }
        o
    }

    fn name(&self, i: usize) -> &str {
        if i >= self.n {
            return "";
        }
        let o = self.at(i);
        core::str::from_utf8(&self.buf[o + 1..o + 1 + usize::from(self.buf[o])]).unwrap_or("")
    }

    /// 이름 차례에 맞는 자리에 끼운다 (자리가 모자라거나 이름이 너무 길면 버림)
    fn insert(&mut self, name: &str) {
        let l = name.len();
        if l == 0 || l > 200 || self.used + 1 + l > self.buf.len() {
            return;
        }
        let mut o = 0;
        for _ in 0..self.n {
            if crate::mediactl::name_cmp(
                core::str::from_utf8(&self.buf[o + 1..o + 1 + usize::from(self.buf[o])])
                    .unwrap_or(""),
                name,
            ) > 0
            {
                break;
            }
            o += 1 + usize::from(self.buf[o]);
        }
        self.buf.copy_within(o..self.used, o + 1 + l);
        self.buf[o] = l as u8;
        self.buf[o + 1..o + 1 + l].copy_from_slice(name.as_bytes());
        self.used += 1 + l;
        self.n += 1;
    }
}
const VDPS: [&str; 5] = ["TMS99x8A", "TMS9929A", "V9938", "V9958", "V9968"];
const VRAMS: [i32; 5] = [16, 64, 128, 192, 256];
/// 9.0.23 `me_freqs`
const FREQS: [u32; 10] = [
    21_477_270, 10_738_635, 7_159_090, 5_369_317, 3_579_545, 2_386_363, 1_431_818, 859_090,
    429_545, 214_772,
];
/// R800 Frequency 키가 없을 때 보이는 값 (9.0.23)
const R800_DEFAULT: u32 = 7_159_090;
/// 9.0.23 `me_boards`·`me_board_names`
const BOARDS: [(&str, &str); 6] = [
    ("MSX", "MSX"),
    ("MSX-S3527", "MSX S-3527"),
    ("MSX-S1985", "MSX S-1985"),
    ("MSX-T9769B", "MSX T-9769B"),
    ("MSX-T9769C", "MSX T-9769C"),
    ("MSX-ForteII", "MSX Forte II"),
];
/// 슬롯 줄 형식 58 = S1990 (turbo R) — 있어야 R800 주파수를 고른다 (9.0.23 `me_has_type(58)`)
const TY_S1990: i32 = 58;
const TABS: usize = 4;
const TAB_MEM: usize = 1;
const NHIT: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tgt {
    Maker,
    Model,
    KeyLayout,
    SaveAs,
}

/// 풀다운
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dd {
    Machine,
    Board,
    /// 카트리지 1(0)·2(1)
    Cart(usize),
    Vdp,
    Vram,
    Z80,
    R800,
    Fdc,
}

/// 탭 안의 줄 하나
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    /// 값을 풀다운에서 고르는 줄
    Pick(Dd),
    /// 슬롯 n 의 기본/확장
    Sub(usize),
    /// 슬롯 줄 k
    Row(usize),
    Cmos,
    Battery,
    Input(Tgt),
}

const SLOT_ITEMS: [Item; 7] = [
    Item::Pick(Dd::Board),
    Item::Sub(0),
    Item::Sub(1),
    Item::Sub(2),
    Item::Sub(3),
    Item::Pick(Dd::Cart(0)),
    Item::Pick(Dd::Cart(1)),
];
const CHIP_ITEMS: [Item; 2] = [Item::Pick(Dd::Vdp), Item::Pick(Dd::Vram)];
const BODY_ITEMS: [Item; 8] = [
    Item::Pick(Dd::Z80),
    Item::Pick(Dd::R800),
    Item::Pick(Dd::Fdc),
    Item::Cmos,
    Item::Battery,
    Item::Input(Tgt::Maker),
    Item::Input(Tgt::Model),
    Item::Input(Tgt::KeyLayout),
];

/// 마우스로 누를 수 있는 곳
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Tab(usize),
    Machine,
    Item(usize),
    /// 줄 번호, 확장인가
    Radio(usize, bool),
    Opt(usize),
    /// 머신 고르기 팝업의 세대 탭
    Gen(usize),
    Save,
    SaveAs,
    Run,
    Close,
    /// 슬롯 줄 카드의 칸
    Field(usize),
    /// 슬롯 줄 카드의 ‹ ›
    Arrow(i32),
    List(usize),
    Discard,
    Keep,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Edit,
    /// 슬롯 줄 카드
    Slot,
    Drop(Dd),
    Browse,
    Text(Tgt),
    Problems,
    Dirty,
    /// "다른 이름으로": 파일을 하나씩 옮기는 중 (키·마우스를 받지 않음)
    Copying,
}

struct Browse {
    path: Txt<96>,
    list: Listing,
    sel: usize,
}

/// 머신 설정 편집기 창
pub struct MachEdit<'a> {
    buf: &'a mut [u8],
    st: St,
    list: MList<'a>,
    m: MeMachine,
    folder: Txt<96>,
    orig_len: usize,
    dirty: bool,
    /// 저장 확인 뒤 열 다른 머신 (없으면 닫기)
    pending: Option<usize>,
    tab: usize,
    sel: usize,
    /// 슬롯 줄 안 고치는 칸 (0 ps · 1 ss · 2 시작 · 3 크기 · 4 형식 · 5 파일)
    sf: usize,
    /// 풀다운에서 가리키는 항목
    di: usize,
    /// 머신 고르기 팝업의 세대 탭 (0 MSX1 · 1 MSX2 · 2 MSX2+ · 3 turbo R)과 맨 윗줄 — 기종 고르기와 같은 모양
    mgen: usize,
    mtop: usize,
    ti: TextIn<40>,
    browse: Browse,
    probs: [Problem; 24],
    np: usize,
    msg: Txt<200>,
    err: bool,
    /// 실행을 눌러 닫는 중
    run: bool,
    /// "다른 이름으로"의 복사: 원본·새 폴더, 다음에 볼 목록 줄, 지금 할 파일, 그 이름, 못 옮긴 첫 파일
    copy_from: Txt<96>,
    copy_to: Txt<96>,
    copy_next: usize,
    copy_now: Option<(Txt<200>, Txt<200>)>,
    copy_name: Txt<96>,
    copy_failed: Txt<96>,
    hits: [(u32, u32, u32, u32, Hit); NHIT],
    nh: usize,
}

fn cycle<T: Copy + PartialEq>(cur: T, set: &[T], dir: i32) -> T {
    let i = set.iter().position(|&x| x == cur).unwrap_or(0) as i32;
    set[(i + dir).rem_euclid(set.len() as i32) as usize]
}

fn problem_text(p: Problem) -> Txt<160> {
    let mut t = Txt::new();
    let row = |t: &mut Txt<160>, n: i32, s: S| {
        t.push(tr(S::MeRow)).push(" ").num(n as u64).push(tr(s));
    };
    match p {
        Problem::Name => {
            t.push(tr(S::MeEName));
        }
        Problem::NameChar => {
            t.push(tr(S::MeENamechar));
        }
        Problem::NoFile(n) => row(&mut t, n, S::MeENofile),
        Problem::Range(n) => row(&mut t, n, S::MeERange),
        Problem::NotSub(n) => row(&mut t, n, S::MeENotsub),
        Problem::Overlap(n) => row(&mut t, n, S::MeEOverlap),
        Problem::Missing(n) => row(&mut t, n, S::MeEMissing),
        Problem::NoRam => {
            t.push(tr(S::MeENoram));
        }
        Problem::Vdp => {
            t.push(tr(S::MeEVdp));
        }
        Problem::ExtSlot => {
            t.push(tr(S::MeEExt));
        }
    }
    t
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', char::from(92u8)]).next().unwrap_or(path)
}

fn hex4<const N: usize>(t: &mut Txt<N>, v: u32) {
    for i in (0..4).rev() {
        let d = ((v >> (i * 4)) & 15) as usize;
        t.push(&"0123456789ABCDEF"[d..d + 1]);
    }
}

/// 슬롯 줄의 주소 범위 "0000-7FFF" (메모리 없는 장치는 "-")
fn range_text(q: &MeSlot) -> Txt<16> {
    let mut t = Txt::new();
    let w = medit::window(q.ty, q.count);
    let start = if w == 8 { 0 } else { q.start };
    if w <= 0 || q.count == 0 || !(0..8).contains(&start) {
        t.push("-");
        return t;
    }
    hex4(&mut t, start as u32 * 0x2000);
    t.push("-");
    hex4(&mut t, ((start + w).min(8) as u32 * 0x2000) - 1);
    t
}

fn size_text(q: &MeSlot) -> Txt<16> {
    let mut t = Txt::new();
    if q.count <= 0 {
        t.push("-");
    } else {
        t.num(q.count as u64 * 8).push(" KB");
    }
    t
}

/// "3.579 MHz" (9.0.23 `me_freq_text`)
fn freq_text(hz: u32) -> Txt<96> {
    let mut t = Txt::new();
    t.num(u64::from(hz / 1_000_000)).push(".");
    let k = (hz / 1000) % 1000;
    for d in [k / 100, k / 10 % 10, k % 10] {
        t.num(u64::from(d));
    }
    t.push(" MHz");
    t
}

impl<'a> MachEdit<'a> {
    /// `buf` = 읽고 쓰는 작업 자리 ([`WORK`]; 앞 16 KiB = 읽은 원문, 다음 16 KiB = 쓸 글, 나머지 = 파일 복사. 32 KiB 이상). 머신 설정 풀다운이 열린 채로 시작 — [`Self::start_with`]
    pub fn new(buf: &'a mut [u8], h: &mut dyn ToolHost) -> Self {
        // 뒤쪽 [`NAMES`] 만큼은 머신 이름 목록 자리 (짧은 자리면 뒤 4분의 1)
        let cut = if buf.len() >= WORK + NAMES {
            WORK
        } else {
            buf.len() * 3 / 4
        };
        let (buf, names) = buf.split_at_mut(cut);
        let mut w = Self {
            buf,
            st: St::Drop(Dd::Machine),
            list: MList::new(names),
            m: MeMachine::new(),
            folder: Txt::new(),
            orig_len: 0,
            dirty: false,
            pending: None,
            tab: 0,
            sel: 0,
            sf: 0,
            di: 0,
            mgen: 0,
            mtop: 0,
            ti: TextIn::new(""),
            browse: Browse {
                path: Txt::new(),
                list: Listing::new(),
                sel: 0,
            },
            probs: [Problem::Name; 24],
            np: 0,
            msg: Txt::new(),
            err: false,
            run: false,
            copy_from: Txt::new(),
            copy_to: Txt::new(),
            copy_next: 0,
            copy_now: None,
            copy_name: Txt::new(),
            copy_failed: Txt::new(),
            hits: [(0, 0, 0, 0, Hit::Close); NHIT],
            nh: 0,
        };
        w.load_list(h);
        w.pick_gen();
        w
    }

    /// 지금 쓰는 머신(`name` = `Machines` 아래 폴더)을 바로 연다. 목록에 없으면 머신 설정 풀다운을 연 채로
    pub fn start_with(&mut self, name: &str, h: &mut dyn ToolHost) {
        if let Some(i) =
            (0..self.list.len()).find(|&i| self.list.name(i).eq_ignore_ascii_case(name))
        {
            let n = Txt::<96>::from(self.list.name(i));
            self.open(n.as_str(), h);
        }
    }

    fn load_list(&mut self, h: &mut dyn ToolHost) {
        // 폴더만 모은다 (수를 제한하지 않음)
        self.list.clear();
        let list = &mut self.list;
        if !h.list_dirs("Machines", &mut |n| list.insert(n)) {
            self.say(tr(S::DcReadfail), true);
        }
    }

    fn loaded(&self) -> bool {
        !self.folder.is_empty()
    }

    fn say(&mut self, s: &str, err: bool) {
        self.msg = Txt::from(s);
        self.err = err;
    }

    fn say2(&mut self, a: S, b: &str, err: bool) {
        let mut t = Txt::<200>::new();
        t.push(tr(a));
        if !b.is_empty() {
            t.push(" ").push(b);
        }
        self.msg = t;
        self.err = err;
    }

    fn cfg_path(&self, name: &str, ext: &str) -> Txt<160> {
        let mut t = Txt::new();
        t.push("Machines/").push(name).push("/config.ini").push(ext);
        t
    }

    fn open(&mut self, name: &str, h: &mut dyn ToolHost) {
        let path = self.cfg_path(name, "");
        let half = BUF.min(self.buf.len() / 2);
        let Some(size) = h.size(path.as_str()) else {
            self.say2(S::MeOpenFail, name, true);
            return;
        };
        if size == 0 || size as usize > half {
            self.say2(S::MeOpenFail, name, true);
            return;
        }
        // 못 읽거나 못 알아보면 지금 열린 머신은 그대로 — 원문 자리를 덮기 전에 뒤 절반에 읽어 본다
        let size = size as usize;
        let (orig, rest) = self.buf.split_at_mut(half);
        if !h.read_all(path.as_str(), size, &mut rest[..size]) {
            self.say2(S::MeOpenFail, name, true);
            return;
        }
        let mut m = MeMachine::new();
        if m.parse(&rest[..size]).is_err() {
            self.say2(S::MeOpenFail, name, true);
            return;
        }
        orig[..size].copy_from_slice(&rest[..size]);
        self.orig_len = size;
        self.m = m;
        self.folder = Txt::from(name);
        self.dirty = false;
        self.sel = 0;
        self.msg.clear();
        self.st = St::Edit;
    }

    // ---- 탭과 줄

    fn count(&self) -> usize {
        match self.tab {
            0 => SLOT_ITEMS.len(),
            TAB_MEM => self.m.nslot,
            2 => CHIP_ITEMS.len(),
            _ => BODY_ITEMS.len(),
        }
    }

    fn item(&self, i: usize) -> Option<Item> {
        match self.tab {
            0 => SLOT_ITEMS.get(i).copied(),
            TAB_MEM => (i < self.m.nslot).then_some(Item::Row(i)),
            2 => CHIP_ITEMS.get(i).copied(),
            _ => BODY_ITEMS.get(i).copied(),
        }
    }

    fn set_tab(&mut self, tab: usize) {
        self.tab = tab % TABS;
        self.sel = 0;
        self.st = St::Edit;
    }

    fn has_r800(&self) -> bool {
        self.m.slot[..self.m.nslot].iter().any(|q| q.ty == TY_S1990)
    }

    fn label(&self, it: Item) -> Txt<96> {
        let mut t = Txt::new();
        let s = match it {
            Item::Pick(Dd::Machine) => S::MeMachine,
            Item::Pick(Dd::Board) => S::MeBoardType,
            Item::Pick(Dd::Cart(0)) => S::MeCart1,
            Item::Pick(Dd::Cart(_)) => S::MeCart2,
            Item::Pick(Dd::Vdp) => S::MeVideoChip,
            Item::Pick(Dd::Vram) => S::MeVideoRam,
            Item::Pick(Dd::Z80) => S::MeZ80Freq,
            Item::Pick(Dd::R800) => S::MeR800Freq,
            Item::Pick(Dd::Fdc) => S::MeDriveCount,
            Item::Sub(n) => {
                t.push(tr(S::MeSlotn)).push(" ").num(n as u64);
                return t;
            }
            Item::Row(k) => {
                t.num(k as u64 + 1);
                return t;
            }
            Item::Cmos => S::MeCmosUse,
            Item::Battery => S::MeBattUse,
            Item::Input(Tgt::Maker) => S::MeMaker,
            Item::Input(Tgt::Model) => S::MeModel,
            Item::Input(_) => S::MeKeylayout,
        };
        t.push(tr(s));
        t
    }

    // ---- 풀다운

    /// 카트리지 풀다운 항목 (기본 슬롯, 서브슬롯): 지금 확장 상태에 따라 확장 슬롯은 서브슬롯 4 개. 항목 수를 돌려준다
    fn cart_opts(&self, out: &mut [(i32, i32); 16]) -> usize {
        let mut n = 0;
        for (ps, &sub) in self.m.subslotted.iter().enumerate() {
            for ss in 0..if sub != 0 { 4 } else { 1 } {
                out[n] = (ps as i32, ss);
                n += 1;
            }
        }
        n
    }

    /// 카트리지 `x`(0·1) 의 지금 값이 몇 번째 항목인가
    fn cart_index(&self, x: usize) -> Option<usize> {
        let mut o = [(0, 0); 16];
        let n = self.cart_opts(&mut o);
        let (ps, ss) = (self.m.ext_ps[x], self.m.ext_ss[x]);
        o[..n]
            .iter()
            .position(|&(p, s)| p == ps && (self.m.subslotted[p as usize] == 0 || s == ss))
    }

    /// "슬롯 3-2" · "슬롯 1"
    fn cart_text(&self, ps: i32, ss: i32) -> Txt<96> {
        let mut t = Txt::new();
        match self.m.subslotted.get(ps as usize) {
            Some(&sub) => {
                t.push(tr(S::MeSlotn)).push(" ").num(ps as u64);
                if sub != 0 {
                    t.push("-").num(ss.max(0) as u64);
                }
            }
            None => {
                t.push("-");
            }
        }
        t
    }

    /// 에뮬레이터가 실제로 쓸 카트리지 자리
    fn carts(&self) -> [Option<(usize, usize)>; msx_core::msx::CART_SLOTS] {
        let m = &self.m;
        let prof = Profile {
            ext_slot: m.ext_ps,
            ext_ss: m.ext_ss,
            subslotted: m.subslotted,
            cart_exact: m.cart_exact,
            ..Profile::default()
        };
        msx_core::msx::cart_layout(&prof)
    }

    /// 풀다운에서 고른 자리를 넣고, 에뮬레이터가 그 자리를 그대로 쓰게 표시(`X86MSXCartSlots`)한다
    fn set_cart(&mut self, x: usize, i: usize) {
        let mut o = [(0, 0); 16];
        let n = self.cart_opts(&mut o);
        if i >= n {
            return;
        }
        let (before, exact, same) = (
            self.carts(),
            self.m.cart_exact,
            self.cart_index(x) == Some(i),
        );
        if !same {
            (self.m.ext_ps[x], self.m.ext_ss[x]) = o[i];
        }
        self.m.cart_exact = true;
        if same && self.carts() == before {
            self.m.cart_exact = exact; // 달라지는 것이 없음
        } else {
            self.dirty = true;
        }
    }

    /// 지금 값이 목록에 없으면 마지막 항목으로 덧붙여 보존한다
    fn dd_known(&self, dd: Dd) -> (usize, Option<usize>) {
        let m = &self.m;
        let (n, cur) = match dd {
            Dd::Board => {
                let b = if m.board.is_empty() {
                    "MSX"
                } else {
                    m.board.as_str()
                };
                (BOARDS.len(), BOARDS.iter().position(|x| x.0 == b))
            }
            Dd::Vdp => (VDPS.len(), VDPS.iter().position(|&v| v == m.vdp.as_str())),
            Dd::Vram => (VRAMS.len(), VRAMS.iter().position(|&v| v == m.vram)),
            Dd::Z80 => (FREQS.len(), FREQS.iter().position(|&v| v == m.z80hz)),
            Dd::R800 => (
                FREQS.len(),
                FREQS.iter().position(|&v| {
                    v == if m.r800hz == 0 {
                        R800_DEFAULT
                    } else {
                        m.r800hz
                    }
                }),
            ),
            // 키가 없으면(-1) 드라이브 2 (에뮬레이터와 같음)
            Dd::Fdc => (
                3,
                (-1..=2)
                    .contains(&m.fdc)
                    .then_some(if m.fdc < 0 { 2 } else { m.fdc as usize }),
            ),
            // 머신 고르기는 세대 탭 안의 목록 (번호는 그 탭 안의 차례)
            Dd::Machine => (
                self.mach_n(),
                (0..self.mach_n()).find(|&k| {
                    self.mach_li(k)
                        .is_some_and(|i| self.list.name(i) == self.folder.as_str())
                }),
            ),
            Dd::Cart(x) => {
                let mut o = [(0, 0); 16];
                (self.cart_opts(&mut o), self.cart_index(x))
            }
        };
        (n, cur)
    }

    fn dd_extra(&self, dd: Dd) -> bool {
        !matches!(dd, Dd::Machine | Dd::Cart(_)) && self.dd_known(dd).1.is_none()
    }

    fn dd_len(&self, dd: Dd) -> usize {
        self.dd_known(dd).0 + usize::from(self.dd_extra(dd))
    }

    fn dd_cur(&self, dd: Dd) -> Option<usize> {
        let (n, cur) = self.dd_known(dd);
        cur.or_else(|| self.dd_extra(dd).then_some(n))
    }

    fn dd_text(&self, dd: Dd, i: usize) -> Txt<96> {
        let m = &self.m;
        let mut t = Txt::new();
        let extra = i >= self.dd_known(dd).0;
        match dd {
            Dd::Machine => {
                if let Some(li) = self.mach_li(i) {
                    t.push(self.list.name(li));
                }
            }
            Dd::Board => {
                t.push(if extra { m.board.as_str() } else { BOARDS[i].1 });
            }
            Dd::Cart(_) => {
                let mut o = [(0, 0); 16];
                let n = self.cart_opts(&mut o);
                if i < n {
                    return self.cart_text(o[i].0, o[i].1);
                }
                t.push("-");
            }
            Dd::Vdp => {
                t.push(if extra { m.vdp.as_str() } else { VDPS[i] });
            }
            Dd::Vram => {
                t.num((if extra { m.vram } else { VRAMS[i] }).max(0) as u64)
                    .push(" kB");
            }
            Dd::Z80 => return freq_text(if extra { m.z80hz } else { FREQS[i] }),
            Dd::R800 => return freq_text(if extra { m.r800hz } else { FREQS[i] }),
            Dd::Fdc => {
                if extra {
                    t.num(m.fdc.max(0) as u64);
                } else {
                    t.num(i as u64);
                }
            }
        }
        t
    }

    /// 접힌 풀다운에 보이는 값
    fn dd_value(&self, dd: Dd) -> Txt<96> {
        match (dd, self.dd_cur(dd)) {
            (Dd::Machine, _) => Txt::from(if self.loaded() {
                self.folder.as_str()
            } else {
                "-"
            }),
            (_, Some(i)) => self.dd_text(dd, i),
            (_, None) => Txt::from("-"),
        }
    }

    fn dd_set(&mut self, dd: Dd, i: usize, h: &mut dyn ToolHost) {
        if i >= self.dd_len(dd) {
            return;
        }
        if dd == Dd::Machine {
            if self.dd_cur(dd) == Some(i) {
                return;
            }
            let Some(li) = self.mach_li(i) else { return };
            if self.dirty {
                self.pending = Some(li);
                self.st = St::Dirty;
            } else {
                let name = Txt::<96>::from(self.list.name(li));
                self.open(name.as_str(), h);
            }
            return;
        }
        if let Dd::Cart(x) = dd {
            self.set_cart(x, i);
            return;
        }
        if self.dd_cur(dd) == Some(i) || i >= self.dd_known(dd).0 {
            return;
        }
        let m = &mut self.m;
        match dd {
            Dd::Board => m.board.set(BOARDS[i].0),
            Dd::Vdp => m.vdp.set(VDPS[i]),
            Dd::Vram => m.vram = VRAMS[i],
            Dd::Z80 => m.z80hz = FREQS[i],
            Dd::R800 => m.r800hz = FREQS[i],
            Dd::Fdc => m.fdc = i as i32,
            Dd::Machine | Dd::Cart(_) => {}
        }
        self.dirty = true;
    }

    /// 세대 탭 안의 머신 수 / 그 탭의 `k` 번째 머신이 `list` 의 몇 번째인가 (세대는 폴더 이름 첫 낱말로 — 기종 고르기와 같음)
    fn mach_n(&self) -> usize {
        (0..self.list.len())
            .filter(|&i| crate::machwin::gen_of(self.list.name(i)) == self.mgen)
            .count()
    }

    fn mach_li(&self, k: usize) -> Option<usize> {
        (0..self.list.len())
            .filter(|&i| crate::machwin::gen_of(self.list.name(i)) == self.mgen)
            .nth(k)
    }

    /// 지금 머신의 세대 탭으로, 아직 연 머신이 없으면 머신이 있는 첫 탭으로
    fn pick_gen(&mut self) {
        self.mgen = if self.loaded() {
            crate::machwin::gen_of(self.folder.as_str())
        } else {
            (0..4)
                .find(|&g| {
                    (0..self.list.len()).any(|i| crate::machwin::gen_of(self.list.name(i)) == g)
                })
                .unwrap_or(0)
        };
        self.mtop = 0;
    }

    /// 세대 탭을 바꾼다 (지금 머신이 그 탭에 있으면 그 줄을, 아니면 맨 위를 가리킴)
    fn set_mgen(&mut self, g: usize) {
        self.mgen = g.min(3);
        (self.di, self.mtop) = (self.dd_cur(Dd::Machine).unwrap_or(0), 0);
    }

    fn open_drop(&mut self, dd: Dd) {
        if dd == Dd::R800 && !self.has_r800() {
            return;
        }
        if dd == Dd::Machine {
            // 지금 머신의 세대 탭으로 (없으면 MSX1). 탭이 비어 있어도 다른 탭으로 갈 수 있게 연다
            self.pick_gen();
        } else if self.dd_len(dd) == 0 {
            return;
        }
        self.di = self.dd_cur(dd).unwrap_or(0);
        self.st = St::Drop(dd);
    }

    fn set_sub(&mut self, ps: usize, on: bool) {
        let m = &mut self.m;
        if (m.subslotted[ps] != 0) == on {
            return;
        }
        m.subslotted[ps] = i32::from(on);
        // 확장을 끄면 그 슬롯의 카트리지 1·2 는 서브슬롯 0 (3~5 자리 값은 그대로)
        if !on {
            for x in 0..2 {
                if m.ext_ps[x] == ps as i32 {
                    m.ext_ss[x] = 0;
                }
            }
        }
        self.dirty = true;
    }

    /// 줄에서 Enter (마우스로 누름)
    fn activate(&mut self, i: usize) {
        match self.item(i) {
            Some(Item::Pick(dd)) => self.open_drop(dd),
            Some(Item::Sub(n)) => self.set_sub(n, self.m.subslotted[n] == 0),
            Some(Item::Cmos) => {
                self.m.cmos = i32::from(self.m.cmos == 0);
                self.dirty = true;
            }
            Some(Item::Battery) => {
                self.m.battery = i32::from(self.m.battery == 0);
                self.dirty = true;
            }
            Some(Item::Input(t)) => self.start_text(t),
            Some(Item::Row(_)) => {
                self.sf = 4;
                self.st = St::Slot;
            }
            None => {}
        }
    }

    /// 줄에서 ←/→
    fn step(&mut self, dir: i32, h: &mut dyn ToolHost) {
        match self.item(self.sel) {
            Some(Item::Pick(dd)) => {
                if dd == Dd::R800 && !self.has_r800() {
                    return;
                }
                let n = self.dd_len(dd) as i32;
                if n > 0 {
                    let next = self
                        .dd_cur(dd)
                        .map_or(0, |c| (c as i32 + dir).rem_euclid(n) as usize);
                    self.dd_set(dd, next, h);
                }
            }
            Some(Item::Sub(n)) => self.set_sub(n, dir > 0),
            Some(Item::Cmos | Item::Battery) => self.activate(self.sel),
            _ => {}
        }
    }

    // ---- 슬롯 줄

    fn step_slot(&mut self, k: usize, dir: i32) {
        let q = &mut self.m.slot[k];
        match self.sf {
            0 => q.ps = cycle(q.ps, &[0, 1, 2, 3], dir),
            1 => q.ss = cycle(q.ss, &[0, 1, 2, 3], dir),
            2 => q.start = cycle(q.start, &[0, 1, 2, 3, 4, 5, 6, 7], dir),
            3 => {
                let mut o = [0i32; 8];
                let n = medit::size_options(q.ty, &mut o);
                if n > 0 {
                    q.count = cycle(q.count, &o[..n], dir);
                } else {
                    q.count = cycle(q.count, &[0, 1, 2, 3, 4, 5, 6, 7, 8], dir);
                }
            }
            4 => {
                let n = medit::type_count() as i32;
                let i = medit::type_index(q.ty).unwrap_or(0) as i32;
                if let Some(t) = medit::type_at(((i + dir).rem_euclid(n)) as usize) {
                    q.ty = t.0;
                    // 형식이 바뀌면 크기·창을 그 형식에 맞춘다
                    let w = medit::window(q.ty, q.count);
                    if w == 0 {
                        q.count = 0;
                    } else if q.count == 0 || w < q.count {
                        q.count = w;
                    }
                    if w == 8 {
                        q.start = 0;
                    }
                }
            }
            _ => return,
        }
        self.dirty = true;
    }

    fn start_text(&mut self, tgt: Tgt) {
        let init = match tgt {
            Tgt::Maker => self.m.manufacturer.as_str(),
            Tgt::Model => self.m.model.as_str(),
            Tgt::KeyLayout => self.m.keylayout.as_str(),
            Tgt::SaveAs => "",
        };
        self.ti = TextIn::new(init);
        self.st = St::Text(tgt);
    }

    fn apply_text(&mut self, tgt: Tgt, h: &mut dyn ToolHost) {
        let s = Txt::<40>::from(self.ti.as_str());
        match tgt {
            Tgt::Maker => self.m.manufacturer.set(s.as_str()),
            Tgt::Model => self.m.model.set(s.as_str()),
            Tgt::KeyLayout => self.m.keylayout.set(s.as_str()),
            Tgt::SaveAs => {
                self.st = St::Edit;
                self.save_as(s.as_str(), h);
                return;
            }
        }
        self.dirty = true;
        self.st = St::Edit;
    }

    /// 검사 → 문제가 있으면 목록 창. 없으면 `true`. 롬 파일은 적힌 경로, 없으면 지금 머신 폴더의 같은 이름 (읽을 때와 같은 규칙, 9.0.23 `me_exists`)
    fn verify(&mut self, h: &mut dyn ToolHost) -> bool {
        let folder = self.folder;
        let mut ex = |p: &str| {
            if h.size(p).is_some() {
                return true;
            }
            let mut t = Txt::<200>::new();
            t.push("Machines/")
                .push(folder.as_str())
                .push("/")
                .push(base_name(p));
            h.size(t.as_str()).is_some()
        };
        let n = self.m.check(Some(&mut ex), &mut self.probs);
        self.np = n.min(self.probs.len());
        if n > 0 {
            self.st = St::Problems;
            false
        } else {
            true
        }
    }

    fn save(&mut self, h: &mut dyn ToolHost) {
        if !self.folder.is_empty() && self.verify(h) {
            self.write_config(h);
        }
    }

    /// 검사를 지난 값을 지금 폴더의 config.ini 에 쓴다
    fn write_config(&mut self, h: &mut dyn ToolHost) {
        let folder = self.folder;
        let half = BUF.min(self.buf.len() / 2);
        // 처음 한 번 원래 config.ini 를 .bak 으로 보관
        let bak = self.cfg_path(folder.as_str(), ".bak");
        if self.orig_len > 0 && h.size(bak.as_str()).is_none() {
            let r = h.write_all(bak.as_str(), &self.buf[..self.orig_len]);
            if r != HostRes::Ok {
                self.write_fail(r);
                return;
            }
        }
        let n = match self.m.write(&mut self.buf[half..2 * half]) {
            Ok(n) => n,
            Err(_) => {
                self.say(tr(S::SaveFailTooBig), true);
                return;
            }
        };
        let path = self.cfg_path(folder.as_str(), "");
        match h.write_all(path.as_str(), &self.buf[half..half + n]) {
            HostRes::Ok => {
                self.dirty = false;
                // 방금 쓴 것이 이제 "원래" 글
                self.buf.copy_within(half..half + n, 0);
                self.orig_len = n;
                self.say2(S::MeSaved, path.as_str(), false);
            }
            r => self.write_fail(r),
        }
    }

    fn write_fail(&mut self, r: HostRes) {
        let why = match r {
            HostRes::ReadOnly => tr(S::FmReadonly),
            HostRes::NoSpace => tr(S::SaveFailNoSpace),
            HostRes::NoFolder => tr(S::SaveFailNoFolder),
            _ => tr(S::SaveFailUsb),
        };
        self.say2(S::MeSaveFail, why, true);
    }

    fn save_as(&mut self, name: &str, h: &mut dyn ToolHost) {
        if name.is_empty() {
            self.say(tr(S::MeEName), true);
            return;
        }
        if !name.starts_with("MSX") && !name.starts_with("msx") {
            self.say(tr(S::MeENamemsx), true);
            return;
        }
        // 같은 이름 기종이 이미 있으면 거절
        let mut l = Listing::new();
        l.all = true;
        if h.list("Machines", &mut l)
            && (0..l.len()).any(|i| l.item(i).dir && l.name(i).eq_ignore_ascii_case(name))
        {
            self.say(tr(S::MeEExists), true);
            return;
        }
        // 폴더를 만들기 전에 지금 머신 폴더를 기준으로 검사
        let old = self.m.name;
        self.m.name.set(name);
        if !self.verify(h) {
            self.m.name = old;
            return;
        }
        let mut dir = Txt::<120>::new();
        dir.push("Machines/").push(name);
        let r = h.mkdir(dir.as_str());
        if r != HostRes::Ok {
            self.m.name = old;
            self.write_fail(r);
            return;
        }
        self.copy_from = self.folder;
        self.copy_to = Txt::from(name);
        self.copy_next = 0;
        self.copy_failed = Txt::new();
        self.st = St::Copying;
        self.next_copy(h);
    }

    /// 새 머신이 켜지게 원래 폴더의 파일(롬 등, config.ini·.bak 제외)을 옮긴다 (9.0.23 `me_copy_files`).
    /// 다음 파일 하나를 골라 [`ToolWin::pending_copy`] 에 내놓고, 더 없으면 새 폴더의 설정을 써서 끝낸다
    fn next_copy(&mut self, h: &mut dyn ToolHost) {
        let mut dir = Txt::<120>::new();
        dir.push("Machines/").push(self.copy_from.as_str());
        let mut l = Listing::new();
        l.all = true;
        if !h.list(dir.as_str(), &mut l) {
            self.copy_failed = Txt::from(self.copy_from.as_str());
            return self.finish_save_as(h);
        }
        while self.copy_next < l.len() {
            let i = self.copy_next;
            self.copy_next += 1;
            let name = l.name(i);
            if l.item(i).dir
                || name.eq_ignore_ascii_case("config.ini")
                || name.eq_ignore_ascii_case("config.ini.bak")
            {
                continue;
            }
            let (mut src, mut dst) = (Txt::<200>::new(), Txt::<200>::new());
            src.push(dir.as_str()).push("/").push(name);
            dst.push("Machines/")
                .push(self.copy_to.as_str())
                .push("/")
                .push(name);
            self.copy_now = Some((src, dst));
            self.copy_name = Txt::from(name);
            let mut m = Txt::<120>::new();
            m.push(name).push(" ...");
            self.say(m.as_str(), false);
            return;
        }
        self.finish_save_as(h);
    }

    fn finish_save_as(&mut self, h: &mut dyn ToolHost) {
        self.copy_now = None;
        self.st = St::Edit;
        self.folder = Txt::from(self.copy_to.as_str());
        self.orig_len = 0;
        self.dirty = true;
        self.write_config(h);
        let failed = self.copy_failed;
        if !failed.is_empty() && !self.dirty {
            self.say2(S::MeSaveFail, failed.as_str(), true);
        }
        self.load_list(h);
    }

    /// 실행: 고친 것이 있으면 저장하고, 저장이 됐으면 닫으면서 그 머신으로 다시 시작해 달라고 한다
    fn run_machine(&mut self, h: &mut dyn ToolHost) -> Flow {
        if !self.loaded() {
            return Flow::Stay;
        }
        self.st = St::Edit;
        if self.dirty {
            self.save(h);
            if self.dirty {
                return Flow::Stay;
            }
        }
        self.run = true;
        Flow::Close
    }

    fn browse_open(&mut self, h: &mut dyn ToolHost) {
        let cur = self.m.slot[self.sel].file.as_str();
        let start = cur.rsplit_once('/').map_or("Machines", |(d, _)| d);
        self.browse = Browse {
            path: Txt::from(start),
            list: Listing::new(),
            sel: 0,
        };
        self.browse.list.all = true;
        if !h.list(self.browse.path.as_str(), &mut self.browse.list) {
            self.browse.path = Txt::from("Machines");
            h.list("Machines", &mut self.browse.list);
        }
        self.st = St::Browse;
    }

    fn browse_key(&mut self, code: u8, h: &mut dyn ToolHost) {
        let n = 1 + self.browse.list.len();
        let b = &mut self.browse;
        match code {
            K_ESC => self.st = St::Slot,
            K_UP => b.sel = b.sel.saturating_sub(1),
            K_DOWN => b.sel = (b.sel + 1).min(n - 1),
            K_BACK | K_LEFT => {
                b.path = Txt::from(menu::parent_dir(b.path.as_str()));
                b.sel = 0;
                h.list(b.path.as_str(), &mut b.list);
            }
            K_ENTER | K_RIGHT => {
                if b.sel == 0 {
                    self.st = St::Slot;
                    return;
                }
                let i = b.sel - 1;
                let name = Txt::<64>::from(b.list.name(i));
                let mut buf = [0u8; io_svc::PATH_MAX];
                let Some(len) = menu::join(b.path.as_str(), name.as_str(), &mut buf) else {
                    return;
                };
                let Ok(full) = core::str::from_utf8(&buf[..len]) else {
                    return;
                };
                if b.list.item(i).dir {
                    b.path = Txt::from(full);
                    b.sel = 0;
                    h.list(full, &mut b.list);
                } else {
                    let full = Txt::<200>::from(full);
                    self.m.slot[self.sel].file.set(full.as_str());
                    self.dirty = true;
                    self.st = St::Slot;
                }
            }
            _ => {}
        }
    }

    fn add_slot(&mut self) {
        if !self.loaded() || self.m.nslot >= medit::ME_SLOTS {
            return;
        }
        let n = self.m.nslot;
        let q = &mut self.m.slot[n];
        *q = medit::MeSlot::default();
        q.ty = 20;
        q.count = 4;
        self.m.nslot += 1;
        self.set_tab(TAB_MEM);
        self.sel = n;
        self.dirty = true;
    }

    fn del_slot(&mut self) {
        let k = self.sel;
        let n = self.m.nslot;
        if k >= n {
            return;
        }
        for i in k..n - 1 {
            self.m.slot[i] = self.m.slot[i + 1];
        }
        self.m.nslot -= 1;
        self.sel = k.min(self.m.nslot.saturating_sub(1));
        self.dirty = true;
    }

    fn close_or_ask(&mut self) -> Flow {
        if self.dirty {
            self.pending = None;
            self.st = St::Dirty;
            Flow::Stay
        } else {
            Flow::Close
        }
    }

    // ---- 키·마우스

    fn key_in(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        match self.st {
            St::Edit => {
                let n = self.count();
                match code {
                    K_ESC => return self.close_or_ask(),
                    K_UP => self.sel = self.sel.saturating_sub(1),
                    K_DOWN => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
                    // Tab = 다음 탭 (끝에서 처음으로)
                    K_TAB => self.set_tab(self.tab + 1),
                    K_LEFT => self.step(-1, h),
                    K_RIGHT => self.step(1, h),
                    K_ENTER | K_SPACE => self.activate(self.sel),
                    K_INS => self.add_slot(),
                    K_DEL if self.tab == TAB_MEM => self.del_slot(),
                    K_F2 if self.dirty => self.save(h),
                    K_F3 => self.open_drop(Dd::Machine),
                    K_F4 if self.loaded() => self.start_text(Tgt::SaveAs),
                    K_F5 => return self.run_machine(h),
                    _ => {}
                }
            }
            St::Slot => match code {
                K_ESC => self.st = St::Edit,
                K_UP => self.sf = self.sf.saturating_sub(1),
                K_DOWN => self.sf = (self.sf + 1).min(5),
                K_LEFT => self.step_slot(self.sel, -1),
                K_RIGHT => self.step_slot(self.sel, 1),
                K_ENTER if self.sf == 5 => self.browse_open(h),
                K_DEL if self.sf == 5 => {
                    self.m.slot[self.sel].file.set("");
                    self.dirty = true;
                }
                K_F2 if self.dirty => {
                    self.st = St::Edit;
                    self.save(h);
                }
                K_F5 => return self.run_machine(h),
                _ => {}
            },
            St::Drop(dd) => match code {
                // 아직 연 머신이 없으면 닫을 곳이 없으므로 창을 닫음
                K_ESC if !self.loaded() => return Flow::Close,
                K_ESC => self.st = St::Edit,
                K_UP => self.di = self.di.saturating_sub(1),
                K_DOWN => self.di = (self.di + 1).min(self.dd_len(dd).saturating_sub(1)),
                K_HOME => self.di = 0,
                K_END => self.di = self.dd_len(dd).saturating_sub(1),
                K_LEFT if dd == Dd::Machine => self.set_mgen((self.mgen + 3) % 4),
                K_RIGHT if dd == Dd::Machine => self.set_mgen((self.mgen + 1) % 4),
                // 1~4 = 세대 탭 (PS/2 세트 1 숫자 키 코드)
                0x02..=0x05 if dd == Dd::Machine => self.set_mgen(usize::from(code - 0x02)),
                K_ENTER if self.di < self.dd_len(dd) => {
                    if self.loaded() {
                        self.st = St::Edit;
                    }
                    self.dd_set(dd, self.di, h);
                }
                _ => {}
            },
            St::Copying => {}
            St::Browse => self.browse_key(code, h),
            St::Text(tgt) => match self.ti.key(code) {
                TextEv::Enter => self.apply_text(tgt, h),
                TextEv::Esc => self.st = St::Edit,
                TextEv::None => {}
            },
            St::Problems => self.st = St::Edit,
            St::Dirty => match code {
                K_ENTER => {
                    self.dirty = false;
                    self.st = St::Edit;
                    let Some(i) = self.pending.take() else {
                        return Flow::Close;
                    };
                    let name = Txt::<96>::from(self.list.name(i));
                    // 버렸으므로 못 열면 지금 머신을 다시 읽는다
                    let old = self.folder;
                    self.open(name.as_str(), h);
                    if self.folder.as_str() != name.as_str() {
                        let msg = self.msg;
                        self.open(old.as_str(), h);
                        self.msg = msg;
                        self.err = true;
                    }
                }
                K_ESC => {
                    self.pending = None;
                    self.st = St::Edit;
                }
                _ => {}
            },
        }
        Flow::Stay
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        self.hits[..self.nh]
            .iter()
            .rev()
            .find(|r| {
                x >= r.0 as i32
                    && y >= r.1 as i32
                    && x < (r.0 + r.2) as i32
                    && y < (r.1 + r.3) as i32
            })
            .map(|r| r.4)
    }

    fn click(&mut self, hit: Option<Hit>, h: &mut dyn ToolHost) -> Flow {
        match self.st {
            St::Drop(dd) => {
                if let Some(Hit::Opt(i)) = hit {
                    self.di = i;
                    return self.key_in(K_ENTER, h);
                }
                if let Some(Hit::Gen(g)) = hit {
                    self.set_mgen(g);
                    return Flow::Stay;
                }
                if self.loaded() {
                    self.st = St::Edit;
                } else if dd == Dd::Machine && hit == Some(Hit::Close) {
                    return Flow::Close;
                }
            }
            St::Dirty => match hit {
                Some(Hit::Discard) => return self.key_in(K_ENTER, h),
                Some(Hit::Keep) => return self.key_in(K_ESC, h),
                _ => {}
            },
            St::Problems => self.st = St::Edit,
            St::Text(_) | St::Copying => {}
            St::Browse => {
                if let Some(Hit::List(i)) = hit {
                    self.browse.sel = i;
                    self.browse_key(K_ENTER, h);
                }
            }
            St::Edit | St::Slot => match hit {
                Some(Hit::Tab(t)) => self.set_tab(t),
                Some(Hit::Machine) => {
                    self.st = St::Edit;
                    self.open_drop(Dd::Machine);
                }
                Some(Hit::Save) if self.dirty => {
                    self.st = St::Edit;
                    self.save(h);
                }
                Some(Hit::SaveAs) if self.loaded() => self.start_text(Tgt::SaveAs),
                Some(Hit::Run) => return self.run_machine(h),
                Some(Hit::Close) => {
                    self.st = St::Edit;
                    return self.close_or_ask();
                }
                Some(Hit::Item(i)) => {
                    // 슬롯 줄은 한 번 = 고르기, 고른 줄을 다시 = 고치기
                    let again = self.sel == i;
                    self.sel = i;
                    if self.tab != TAB_MEM || again {
                        self.activate(i);
                    }
                }
                Some(Hit::Radio(i, on)) => {
                    self.sel = i;
                    if let Some(Item::Sub(n)) = self.item(i) {
                        self.set_sub(n, on);
                    }
                }
                Some(Hit::Field(f)) if self.st == St::Slot => {
                    self.sf = f;
                    if f == 5 {
                        self.browse_open(h);
                    }
                }
                Some(Hit::Arrow(d)) if self.st == St::Slot => self.step_slot(self.sel, d),
                _ => {}
            },
        }
        Flow::Stay
    }

    fn mouse_in(&mut self, p: &Ptr, h: &mut dyn ToolHost) -> Flow {
        let hit = self.hit_at(p.x, p.y);
        if p.wheel != 0 {
            let up = p.wheel > 0;
            for _ in 0..p.wheel.unsigned_abs() {
                match self.st {
                    St::Drop(_) | St::Browse => {
                        self.key_in(if up { K_UP } else { K_DOWN }, h);
                    }
                    St::Edit if self.tab == TAB_MEM => {
                        self.key_in(if up { K_UP } else { K_DOWN }, h);
                    }
                    _ => {}
                }
            }
        }
        if p.moved
            && matches!(self.st, St::Drop(_))
            && let Some(Hit::Opt(i)) = hit
        {
            self.di = i;
        }
        // 오른쪽 단추 = 열린 것 닫기 (바탕 화면에서는 아무 일 없음)
        if p.press & 2 != 0 && self.st != St::Edit {
            return self.key_in(K_ESC, h);
        }
        if p.press & 1 != 0 {
            return self.click(hit, h);
        }
        Flow::Stay
    }
}

const W: u32 = 900;
const H: u32 = 500;

// ---- 새 모양 (시안 design2). 창 전체를 덮으므로 [`crate::damage`] 가 바뀐 곳만 올린다: `Canvas` 로만 그리고, 두 번 불려도 같게

/// 창 크기 (1280×800 기준 점)
const NEW_W: u32 = 760;
const NEW_H: u32 = 772;
const CARD2: [u8; 3] = [0x23, 0x2a, 0x58];
const BAR: [u8; 3] = [0x25, 0x2d, 0x5c];
const NOTE_COL: [u8; 3] = [0xc9, 0xa2, 0x5a];
const OFF_COL: [u8; 3] = [0x6b, 0x74, 0xa8];
const CHEVRON_DOWN: [[i32; 4]; 2] = [[6, 9, 12, 15], [12, 15, 18, 9]];
const CHEVRON_LEFT: [[i32; 4]; 2] = [[15, 6, 9, 12], [9, 12, 15, 18]];
const CHEVRON_RIGHT: [[i32; 4]; 2] = [[9, 6, 15, 12], [15, 12, 9, 18]];

type Area = (u32, u32, u32, u32);

impl MachEdit<'_> {
    fn hit(&mut self, (x, y, w, h): Area, what: Hit) {
        if self.nh < NHIT {
            self.hits[self.nh] = (x, y, w, h, what);
            self.nh += 1;
        }
    }

    fn keybar(&self) -> &'static str {
        match self.st {
            // 메모리 탭만 줄 추가·지우기 안내를 더 보인다
            St::Edit if self.tab == TAB_MEM => crate::browse_ui::pick(
                "Tab 탭   F3 머신 설정   Ins 줄 추가   Del 줄 지우기",
                "Tab Tab   F3 Machine   Ins Add row   Del Delete row",
                "Tab タブ   F3 マシン   Ins 行を追加   Del 行を削除",
            ),
            St::Edit => tr(S::MeKeysMain),
            St::Slot => tr(S::MeKeysRow),
            St::Drop(_) => tr(S::MeKeysDrop),
            St::Browse => tr(S::MeKeysBrowse),
            // 글 입력 도움말은 한 문장 + 키 둘이라 칩 줄에서는 키만
            St::Text(_) => tr(S::MeKeysText).split_once("   ").map_or("", |(_, r)| r),
            _ => "",
        }
    }

    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        use crate::browse_ui::{ACC, BADTXT, LINE, OK, Scale, TEXT as FG, frame, keys, rect};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        self.nh = 0;
        let mut hs = [("", ""); 12];
        let n = keys(self.keybar(), &mut hs);
        let fr = frame(c, k, NEW_W, NEW_H, tr(S::MeTitle), "", "", &hs[..n]);
        if self.dirty {
            let tw = uifont::width(Face::Bold, tr(S::MeTitle), p(16));
            crate::status::rrect(
                c,
                fr.x + p(55) + tw + p(10),
                fr.body_y.saturating_sub(p(47)),
                p(10),
                p(10),
                p(5),
                ACC,
            );
        }
        let (ix, iw) = (fr.x + t, fr.w.saturating_sub(2 * t));
        // 머신 설정 풀다운
        let mut anchor: Option<Area> = None;
        let my = fr.body_y;
        rect(c, ix, my, iw, p(42), BAR);
        rect(c, ix, my + p(42), iw, t, LINE);
        let on = self.st == St::Drop(Dd::Machine);
        let lw = uifont::draw(
            c,
            Face::Semi,
            fr.x + p(22),
            my,
            p(42),
            tr(S::MeMachine),
            p(14),
            if on { ACC } else { FG },
            p(200),
        );
        let mbox = (fr.x + p(36) + lw, my + p(8), p(420), p(26));
        let name = self.dd_value(Dd::Machine);
        Self::combo(c, k, mbox, name.as_str(), on, false);
        self.hit(mbox, Hit::Machine);
        if on {
            anchor = Some(mbox);
        }
        // 탭
        let ty = my + p(43);
        let mut tx = fr.x + p(13);
        for (i, name) in [
            tr(S::MeSlotLayout),
            tr(S::MeTabMemory),
            tr(S::MeTabChips),
            tr(S::MeTabBody),
        ]
        .into_iter()
        .enumerate()
        {
            let on = i == self.tab;
            let face = if on { Face::Semi } else { Face::Regular };
            let tw = uifont::width(face, name, p(13));
            uifont::draw(
                c,
                face,
                tx + p(18),
                ty,
                p(37),
                name,
                p(13),
                if on { FG } else { crate::browse_ui::MUTED },
                tw,
            );
            if on {
                rect(c, tx, ty + p(36), tw + p(36), p(2).max(1), ACC);
            }
            self.hit((tx, ty, tw + p(36), p(37)), Hit::Tab(i));
            tx += tw + p(40);
        }
        rect(c, ix, ty + p(38), iw, t, LINE);
        // 단추 줄
        let by = fr.cmd_y.saturating_sub(p(52));
        let (x, w) = (fr.x + p(14), fr.w.saturating_sub(p(28)));
        let mut bottom = by.saturating_sub(p(6));
        let y = ty + p(47);
        if !self.msg.is_empty() {
            bottom = bottom.saturating_sub(p(34));
            crate::ui_edit::status_line(
                c,
                k,
                x,
                bottom + p(2),
                w,
                self.msg.as_str(),
                if self.err { BADTXT } else { OK },
            );
        }
        match self.st {
            St::Browse => self.draw_browse(c, k, &fr, (x, y, w, bottom)),
            St::Problems => {
                uifont::draw(
                    c,
                    Face::Semi,
                    x + p(6),
                    y,
                    p(28),
                    tr(S::MeProblems),
                    p(13),
                    BADTXT,
                    w,
                );
                rect(c, x, y + p(30), w, t, LINE);
                let rh = p(30);
                for (i, &pr) in self.probs[..self.np].iter().enumerate() {
                    let ry = y + p(38) + i as u32 * rh;
                    if ry + rh > bottom {
                        break;
                    }
                    uifont::draw(
                        c,
                        Face::Regular,
                        x + p(14),
                        ry,
                        rh,
                        problem_text(pr).as_str(),
                        p(14),
                        FG,
                        w.saturating_sub(p(20)),
                    );
                }
            }
            _ if !self.loaded() => {}
            St::Slot => self.draw_slot_card(c, k, (x, y, w)),
            _ => match self.tab {
                0 => self.draw_slots(c, k, (x, y, w), &mut anchor),
                TAB_MEM => self.draw_memory(c, k, &fr, (x, y, w, bottom)),
                2 => self.draw_chips(c, k, (x, y, w), &mut anchor),
                _ => self.draw_body(c, k, (x, y, w), &mut anchor),
            },
        }
        self.draw_buttons(c, k, &fr, by);
        if let (St::Drop(dd), Some(a)) = (self.st, anchor) {
            self.draw_popup(c, k, dd, a);
        }
        match self.st {
            St::Dirty => self.draw_dirty(c, k),
            St::Text(tgt) => crate::ui_edit::popup(
                c,
                k,
                ACC,
                if tgt == Tgt::SaveAs {
                    tr(S::MeNameq)
                } else {
                    tr(S::MeKeysText)
                },
                Some(self.ti.as_str()),
            ),
            _ => {}
        }
    }

    /// 접힌 풀다운 상자
    fn combo(
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, y, w, h): Area,
        s: &str,
        on: bool,
        off: bool,
    ) {
        use crate::browse_ui::{ACC, CHIPLINE, DARK, boxed, icon};
        use crate::ui_edit::VALUE;
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let col = if on {
            ACC
        } else if off {
            OFF_COL
        } else {
            VALUE
        };
        boxed(
            c,
            x,
            y,
            w,
            h,
            p(7),
            k.line(),
            if on { ACC } else { CHIPLINE },
            DARK,
        );
        uifont::draw(
            c,
            Face::Regular,
            x + p(10),
            y,
            h,
            s,
            p(13),
            col,
            w.saturating_sub(p(36)),
        );
        icon(
            c,
            x + w.saturating_sub(p(24)),
            y + h.saturating_sub(p(16)) / 2,
            p(16),
            &CHEVRON_DOWN,
            col,
        );
    }

    /// 구역 카드: 바탕 + 파란 제목. 안쪽 줄이 `inner` 높이. 첫 줄의 y 를 돌려주고 `y` 는 카드 아래로
    fn card_box(
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        x: u32,
        y: &mut u32,
        w: u32,
        title: &str,
        inner: u32,
    ) -> u32 {
        use crate::browse_ui::{BLUE, LINE, boxed};
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let h = p(24) + inner + p(6);
        boxed(c, x, *y, w, h, p(10), k.line(), LINE, CARD2);
        uifont::draw(
            c,
            Face::Semi,
            x + p(14),
            *y + p(4),
            p(20),
            title,
            p(11),
            BLUE,
            w.saturating_sub(p(28)),
        );
        let first = *y + p(24);
        *y += h + p(8);
        first
    }

    /// 안내 글(호박색) 줄 수
    fn note(
        c: Option<&mut Canvas<'_>>,
        k: crate::browse_ui::Scale,
        x: u32,
        y: u32,
        w: u32,
        s: &str,
    ) -> u32 {
        let p = |v: u32| k.p(v);
        crate::ui_edit::para(
            c,
            x + p(14),
            y,
            p(16),
            s,
            p(11),
            w.saturating_sub(p(28)),
            NOTE_COL,
        ) * p(16)
    }

    /// 줄 하나: 바탕·이름 + 오른쪽 값(종류에 따라). 마우스 칸도 만든다
    fn draw_item(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, y, w, h): Area,
        i: usize,
        anchor: &mut Option<Area>,
    ) {
        use crate::browse_ui::{ACC, DARK, LINE, MUTED, ON_ACC, TEXT as FG, boxed, icon};
        use crate::status::rrect;
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let t = k.line();
        let Some(it) = self.item(i) else { return };
        let on = i == self.sel;
        let off = it == Item::Pick(Dd::R800) && !self.has_r800();
        if on {
            crate::ui_edit::sel_row(c, k, x, y, w, h);
        }
        let name = self.label(it);
        uifont::draw(
            c,
            if on { Face::Semi } else { Face::Regular },
            x + p(14),
            y,
            h,
            name.as_str(),
            p(14),
            if on {
                ACC
            } else if off {
                OFF_COL
            } else {
                FG
            },
            w / 2,
        );
        self.hit((x, y, w, h), Hit::Item(i));
        let right = x + w - p(8);
        let bw = p(220);
        let vbox = (
            right.saturating_sub(bw),
            y + h.saturating_sub(p(26)) / 2,
            bw,
            p(26),
        );
        match it {
            Item::Pick(dd) => {
                let v = self.dd_value(dd);
                let open = self.st == St::Drop(dd);
                Self::combo(c, k, vbox, v.as_str(), on || open, off);
                if open {
                    *anchor = Some(vbox);
                }
            }
            Item::Sub(n) => {
                let exp = self.m.subslotted[n] != 0;
                let gx = right.saturating_sub(p(300));
                for (j, (label, sel)) in [(tr(S::MePrimaryR), !exp), (tr(S::MeExpand4), exp)]
                    .into_iter()
                    .enumerate()
                {
                    let rx = gx + j as u32 * p(80);
                    let d = p(14);
                    let cy = y + h.saturating_sub(d) / 2;
                    rrect(c, rx, cy, d, d, d / 2, if sel { ACC } else { OFF_COL });
                    rrect(
                        c,
                        rx + p(2),
                        cy + p(2),
                        d.saturating_sub(p(4)),
                        d.saturating_sub(p(4)),
                        d.saturating_sub(p(4)) / 2,
                        DARK,
                    );
                    if sel {
                        rrect(c, rx + p(4), cy + p(4), p(6), p(6), p(3), ACC);
                    }
                    let max = if j == 0 { p(58) } else { p(200) };
                    let tw = uifont::draw(
                        c,
                        Face::Regular,
                        rx + p(21),
                        y,
                        h,
                        label,
                        p(13),
                        if sel { FG } else { MUTED },
                        max,
                    );
                    self.hit(
                        (rx.saturating_sub(p(4)), y, tw + p(30), h),
                        Hit::Radio(i, j == 1),
                    );
                }
            }
            Item::Cmos | Item::Battery => {
                let set = if it == Item::Cmos {
                    self.m.cmos != 0
                } else {
                    self.m.battery != 0
                };
                let d = p(18);
                let (bx, cy) = (right.saturating_sub(d), y + h.saturating_sub(d) / 2);
                boxed(
                    c,
                    bx,
                    cy,
                    d,
                    d,
                    p(5),
                    t,
                    if set { ACC } else { OFF_COL },
                    if set { ACC } else { DARK },
                );
                if set {
                    icon(
                        c,
                        bx + p(2),
                        cy + p(2),
                        p(14),
                        &crate::browse_ui::ICON_CHECK,
                        ON_ACC,
                    );
                }
            }
            Item::Input(tg) => {
                let v = match tg {
                    Tgt::Maker => self.m.manufacturer.as_str(),
                    Tgt::Model => self.m.model.as_str(),
                    _ => self.m.keylayout.as_str(),
                };
                boxed(
                    c,
                    vbox.0,
                    vbox.1,
                    vbox.2,
                    vbox.3,
                    p(7),
                    t,
                    if on { ACC } else { LINE },
                    DARK,
                );
                uifont::draw(
                    c,
                    Face::Mono,
                    vbox.0 + p(10),
                    vbox.1,
                    vbox.3,
                    v,
                    p(13),
                    if on { ACC } else { crate::ui_edit::VALUE },
                    bw.saturating_sub(p(16)),
                );
            }
            Item::Row(_) => {}
        }
    }

    fn draw_map(&self, c: &mut Canvas<'_>, k: crate::browse_ui::Scale, x: u32, y: u32, w: u32) {
        crate::propwin::slot_map_new(c, k, &self.slot_map(), (x, y, w));
    }

    /// 제목 있는 슬롯 배치 그림 카드
    fn draw_map_card(
        &self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        x: u32,
        mut y: u32,
        w: u32,
    ) {
        let p = |v: u32| k.p(v);
        let first = Self::card_box(c, k, x, &mut y, w, tr(S::MeSlotLayout), p(176));
        self.draw_map(c, k, x + p(6), first, w.saturating_sub(p(12)));
    }

    fn draw_slots(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, mut y, w): (u32, u32, u32),
        anchor: &mut Option<Area>,
    ) {
        let p = |v: u32| k.p(v);
        let (rx, rw) = (x + p(6), w.saturating_sub(p(12)));
        let first = Self::card_box(c, k, x, &mut y, w, tr(S::MeSecSystem), p(30));
        self.draw_item(c, k, (rx, first, rw, p(30)), 0, anchor);
        let first = Self::card_box(c, k, x, &mut y, w, tr(S::MeSlotLayout), p(4 * 28));
        for n in 0..4 {
            self.draw_item(
                c,
                k,
                (rx, first + n as u32 * p(28), rw, p(28)),
                1 + n,
                anchor,
            );
        }
        let first = Self::card_box(c, k, x, &mut y, w, tr(S::MeExtSlots), p(2 * 30));
        for n in 0..2 {
            self.draw_item(
                c,
                k,
                (rx, first + n as u32 * p(30), rw, p(30)),
                5 + n,
                anchor,
            );
        }
        self.draw_map(c, k, x, y, w);
    }

    fn draw_chips(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, mut y, w): (u32, u32, u32),
        anchor: &mut Option<Area>,
    ) {
        let p = |v: u32| k.p(v);
        let (rx, rw) = (x + p(6), w.saturating_sub(p(12)));
        let nh = Self::note(None, k, 0, 0, w, tr(S::MeVramNote));
        let first = Self::card_box(c, k, x, &mut y, w, tr(S::MeSecVideo), p(2 * 34) + nh);
        for n in 0..2 {
            self.draw_item(c, k, (rx, first + n as u32 * p(34), rw, p(34)), n, anchor);
        }
        Self::note(Some(c), k, x, first + p(2 * 34), w, tr(S::MeVramNote));
    }

    fn draw_body(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, mut y, w): (u32, u32, u32),
        anchor: &mut Option<Area>,
    ) {
        let p = |v: u32| k.p(v);
        let (rx, rw) = (x + p(6), w.saturating_sub(p(12)));
        let rh = p(30);
        // 카드: 제목, 첫 줄 번호, 줄 수, 안내 글
        let cards: [(&str, usize, usize, Option<S>); 4] = [
            (tr(S::MeSecCpu), 0, 2, Some(S::MeCpuNote)),
            (tr(S::MeSecFdc), 2, 1, None),
            ("CMOS", 3, 2, Some(S::MeCmosNote)),
            (tr(S::MeSecInfo), 5, 3, None),
        ];
        for (title, start, n, note) in cards {
            let nh = note.map_or(0, |s| Self::note(None, k, 0, 0, w, tr(s)));
            let first = Self::card_box(c, k, x, &mut y, w, title, n as u32 * rh + nh);
            for j in 0..n {
                self.draw_item(c, k, (rx, first + j as u32 * rh, rw, rh), start + j, anchor);
            }
            if let Some(s) = note {
                Self::note(Some(c), k, x, first + n as u32 * rh, w, tr(s));
            }
        }
    }

    /// 고치는 중인 값으로 만든 슬롯 배치표 — 속성 창(`App::slot_map`)과 같은 규칙, 카트리지 자리는 에뮬레이터와 같은 [`msx_core::msx::cart_layout`]
    #[allow(clippy::needless_range_loop)] // 칸 번호가 비교에도 쓰임
    fn slot_map(&self) -> SlotMap {
        let m = &self.m;
        let carts = self.carts();
        let mut map = SlotMap::new();
        for ps in 0..4usize {
            let sub = m.subslotted[ps] != 0;
            map.sub[ps] = sub;
            for ss in 0..if sub { 4usize } else { 1 } {
                let mut cell = SlotCell::EMPTY;
                if let Some(n) = carts
                    .iter()
                    .take(8)
                    .position(|at| at.is_some_and(|(cp, cs)| cp == ps && (!sub || cs == ss)))
                {
                    cell.cart = n as i8;
                    cell.kind = 2;
                    cell.push("Blank");
                } else {
                    let mut unknown = false;
                    for q in &m.slot[..m.nslot] {
                        if q.ps != ps as i32 || (sub && q.ss != ss as i32) {
                            continue;
                        }
                        let label = match medit::type_info(q.ty) {
                            None => {
                                unknown = true;
                                "?"
                            }
                            // 메모리 없는 장치는 칸에 안 나옴
                            Some(_) if medit::window(q.ty, q.count) == 0 => continue,
                            Some(t) if matches!(t.2, K::Ram | K::RamFix | K::MapRam) => "RAM",
                            Some(t) if q.file.is_empty() => t.1,
                            Some(_) => base_name(q.file.as_str()),
                        };
                        if cell.n > 0 {
                            if cell.text().contains(label) {
                                continue;
                            }
                            cell.push(" + ");
                        }
                        cell.push(label);
                    }
                    cell.kind = if unknown {
                        4
                    } else if cell.n > 0 {
                        1
                    } else {
                        cell.push("Blank");
                        0
                    };
                }
                map.cell[ps][ss] = cell;
            }
        }
        map
    }

    /// 메모리 표: 슬롯 줄 + 아래 슬롯 배치 그림
    fn draw_memory(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        fr: &crate::browse_ui::Frame,
        (x, mut y, w, bottom): Area,
    ) {
        use crate::browse_ui::{ACC, LINE, MUTED, TEXT as FG, bar, rect};
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let t = k.line();
        // 열 왼쪽 끝: # · 슬롯 · 시작 주소 · 형식 · 크기 · 롬 파일
        let cols = [14, 52, 112, 224, 462, 536].map(|v| x + p(v));
        let heads = [
            "#",
            tr(S::MeSlotn),
            tr(S::MeStart),
            tr(S::MeColType),
            tr(S::MeSize),
            tr(S::MeColFile),
        ];
        let width = |i: usize| {
            if i < 5 {
                (cols[i + 1] - cols[i]).saturating_sub(p(8))
            } else {
                (x + w).saturating_sub(cols[5] + p(8))
            }
        };
        for (i, s) in heads.into_iter().enumerate() {
            uifont::draw(c, Face::Semi, cols[i], y, p(28), s, p(11), MUTED, width(i));
        }
        rect(c, x, y + p(28), w, t, LINE);
        y += p(32);
        let rh = p(32).max(1);
        let map_h = p(8 + 24 + 176 + 6);
        let n = self.m.nslot;
        let vis = (bottom.saturating_sub(y + map_h) / rh).max(1) as usize;
        let cur = self.sel;
        let first = cur.saturating_sub(vis - 1);
        let shown = vis.min(n.saturating_sub(first));
        for v in 0..shown {
            let i = first + v;
            let ry = y + v as u32 * rh;
            let on = i == cur;
            if on {
                crate::ui_edit::sel_row(c, k, x, ry, w, rh);
            }
            self.hit((x, ry, w, rh), Hit::Item(i));
            let q = &self.m.slot[i];
            let mut num = Txt::<8>::new();
            num.num((i + 1) as u64);
            let mut slot = Txt::<8>::new();
            slot.num(q.ps as u64);
            if q.ss != 0
                || self
                    .m
                    .subslotted
                    .get(q.ps as usize)
                    .is_some_and(|&s| s != 0)
            {
                slot.push("-").num(q.ss as u64);
            }
            let range = range_text(q);
            let size = size_text(q);
            let file = base_name(q.file.as_str());
            let vals = [
                num.as_str(),
                slot.as_str(),
                range.as_str(),
                medit::type_name(q.ty).unwrap_or(tr(S::MeTypeUnk)),
                size.as_str(),
                if file.is_empty() { "-" } else { file },
            ];
            for (col, s) in vals.into_iter().enumerate() {
                let face = if col == 2 {
                    Face::Mono
                } else if on {
                    Face::Semi
                } else {
                    Face::Regular
                };
                uifont::draw(
                    c,
                    face,
                    cols[col],
                    ry,
                    rh,
                    s,
                    p(13),
                    if on { ACC } else { FG },
                    width(col),
                );
            }
        }
        bar(c, k, fr.x + fr.w - p(9), y, vis as u32 * rh, first, vis, n);
        self.draw_map_card(c, k, x, y + shown as u32 * rh + p(8), w);
    }

    /// 슬롯 줄 하나 고치기: 칸을 위에서 아래로(고치는 차례 그대로) + 슬롯 배치 그림
    fn draw_slot_card(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (x, mut y, w): (u32, u32, u32),
    ) {
        use crate::browse_ui::{ACC, BLUE, LINE, TEXT as FG, icon, rect};
        use crate::ui_edit::VALUE;
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let line = self.sel;
        if line >= self.m.nslot {
            return;
        }
        let q = self.m.slot[line];
        let tyname = medit::type_name(q.ty).unwrap_or(tr(S::MeTypeUnk));
        let mut title = Txt::<120>::new();
        title
            .num((line + 1) as u64)
            .push(" · ")
            .push(if q.file.is_empty() {
                tyname
            } else {
                base_name(q.file.as_str())
            });
        let tw = uifont::draw(
            c,
            Face::Semi,
            x + p(6),
            y,
            p(22),
            title.as_str(),
            p(11),
            BLUE,
            w,
        );
        rect(
            c,
            x + p(18) + tw,
            y + p(11),
            w.saturating_sub(tw + p(24)),
            k.line(),
            LINE,
        );
        y += p(28);
        let labels = [
            tr(S::MePslot),
            tr(S::MeSub),
            tr(S::MeStart),
            tr(S::MeSize),
            tr(S::MeColType),
            tr(S::MeColFile),
        ];
        let right = x + w - p(12);
        for (f, label) in labels.into_iter().enumerate() {
            let (rh, on) = (p(36), f == self.sf);
            if on {
                crate::ui_edit::sel_row(c, k, x, y, w, rh);
            }
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                x + p(14),
                y,
                rh,
                label,
                p(14),
                if on { ACC } else { FG },
                w / 3,
            );
            self.hit((x, y, w, rh), Hit::Field(f));
            let mut v = Txt::<200>::new();
            match f {
                0 => {
                    v.num(q.ps as u64);
                }
                1 => {
                    v.num(q.ss as u64);
                }
                2 => hex4(
                    &mut v,
                    if medit::window(q.ty, q.count) == 8 {
                        0
                    } else {
                        q.start.max(0) as u32 * 0x2000
                    },
                ),
                3 => {
                    v.push(size_text(&q).as_str());
                }
                4 => {
                    v.push(tyname);
                }
                _ => {
                    v.push(if q.file.is_empty() {
                        "-"
                    } else {
                        q.file.as_str()
                    });
                }
            }
            let max = w * 2 / 3;
            // 긴 경로는 파일 이름만
            let s = if uifont::width(Face::Mono, v.as_str(), p(13)) > max {
                base_name(v.as_str())
            } else {
                v.as_str()
            };
            let vw = uifont::width(Face::Mono, s, p(13)).min(max);
            // 고른 칸: ‹ 값 › (파일 칸은 Enter 로 고르므로 표시 없음)
            let arrows = on && f < 5;
            let vx = right.saturating_sub(vw + if arrows { p(28) } else { 0 });
            uifont::draw(
                c,
                Face::Mono,
                vx,
                y,
                rh,
                s,
                p(13),
                if on {
                    ACC
                } else if f == 4 {
                    FG
                } else {
                    VALUE
                },
                vw,
            );
            if arrows {
                let is = p(16);
                let iy = y + (rh - is) / 2;
                let (lx, rx) = (vx.saturating_sub(p(26)), right.saturating_sub(is));
                icon(c, lx, iy, is, &CHEVRON_LEFT, ACC);
                icon(c, rx, iy, is, &CHEVRON_RIGHT, ACC);
                self.hit((lx.saturating_sub(p(6)), y, is + p(12), rh), Hit::Arrow(-1));
                self.hit((rx.saturating_sub(p(6)), y, is + p(12), rh), Hit::Arrow(1));
            }
            y += rh;
        }
        self.draw_map_card(c, k, x, y + p(10), w);
    }

    fn draw_browse(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        fr: &crate::browse_ui::Frame,
        (x, mut y, w, bottom): Area,
    ) {
        use crate::browse_ui::{
            ACC, FILE, FOLDER, ICON_FILE, ICON_FOLDER, MUTED, TEXT as FG, bar, icon,
        };
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        uifont::draw(
            c,
            Face::Semi,
            x + p(6),
            y,
            p(26),
            tr(S::MeBrowse),
            p(12),
            MUTED,
            w,
        );
        y += p(30);
        let mut path = Txt::<140>::new();
        path.push("/").push(self.browse.path.as_str());
        crate::ui_edit::status_line(c, k, x, y, w, path.as_str(), FG);
        y += p(38);
        let (n, sel) = (1 + self.browse.list.len(), self.browse.sel);
        let rh = p(34).max(1);
        let vis = (bottom.saturating_sub(y) / rh).max(1) as usize;
        let first = sel.saturating_sub(vis - 1);
        for v in 0..vis.min(n.saturating_sub(first)) {
            let i = first + v;
            let ry = y + v as u32 * rh;
            let on = i == sel;
            if on {
                crate::ui_edit::sel_row(c, k, x, ry, w, rh);
            }
            self.hit((x, ry, w, rh), Hit::List(i));
            let (name, dir) = if i == 0 {
                (tr(S::ImgHere), true)
            } else {
                (
                    self.browse.list.name(i - 1),
                    self.browse.list.item(i - 1).dir,
                )
            };
            if i > 0 {
                let is = p(17);
                let (segs, col): (&[[i32; 4]], _) = if dir {
                    (&ICON_FOLDER, FOLDER)
                } else {
                    (&ICON_FILE, FILE)
                };
                icon(c, x + p(14), ry + (rh - is) / 2, is, segs, col);
            }
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                x + p(41),
                ry,
                rh,
                name,
                p(14),
                if on { ACC } else { FG },
                w.saturating_sub(p(60)),
            );
        }
        bar(c, k, fr.x + fr.w - p(9), y, vis as u32 * rh, first, vis, n);
    }

    fn draw_buttons(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        fr: &crate::browse_ui::Frame,
        by: u32,
    ) {
        use crate::browse_ui::{ACC, CHIP, CHIPLINE, LINE, ON_ACC, TEXT as FG, boxed, rect};
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let t = k.line();
        let (ix, iw) = (fr.x + t, fr.w.saturating_sub(2 * t));
        rect(c, ix, by, iw, t, LINE);
        rect(c, ix, by + t, iw, fr.cmd_y.saturating_sub(by + t), BAR);
        let mut x = fr.x + p(16);
        let buttons = [
            (tr(S::MeSaveB), "F2", Hit::Save),
            (tr(S::MeSaveAsB), "F4", Hit::SaveAs),
            (tr(S::MeRunB), "F5", Hit::Run),
            (tr(S::MeCloseB), "Esc", Hit::Close),
        ];
        for (label, key, what) in buttons {
            let enabled = match what {
                Hit::Save => self.dirty,
                Hit::SaveAs | Hit::Run => self.loaded(),
                _ => true,
            };
            let lw = uifont::width(Face::Semi, label, p(13));
            let kw = uifont::width(Face::Mono, key, p(10));
            let w = (lw + kw + p(40)).max(p(108));
            if what == Hit::Close {
                x = (fr.x + fr.w).saturating_sub(p(16) + w);
            }
            let main = what == Hit::Save && enabled;
            let (line, fill, col) = if main {
                (ACC, ACC, ON_ACC)
            } else if enabled {
                (CHIPLINE, CHIP, FG)
            } else {
                (LINE, CARD2, OFF_COL)
            };
            let (y, h) = (by + p(10), p(32));
            boxed(c, x, y, w, h, p(8), t, line, fill);
            let sx = x + w.saturating_sub(lw + kw + p(8)) / 2;
            uifont::draw(c, Face::Semi, sx, y, h, label, p(13), col, lw);
            uifont::draw(c, Face::Mono, sx + lw + p(8), y, h, key, p(10), col, kw);
            self.hit((x, y, w, h), what);
            x += w + p(10);
        }
    }

    /// 머신 고르기: 속성 창의 기종 고르기와 같은 팝업 (세대 탭 · 일곱 줄 · 노란 테두리), 접힌 칸 바로 아래에
    fn draw_mach_pop(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        (ax, ay, _aw, ah): Area,
    ) {
        use crate::browse_ui::{MachRow, MachView, draw_machines, popup_anchor, popup_current};
        let before = popup_current();
        popup_anchor(Some((ax, ay + ah + k.p(4))));
        let (n, di, mtop, mg) = (self.mach_n(), self.di, self.mtop, self.mgen);
        let folder = Txt::<96>::from(self.folder.as_str());
        let v = MachView {
            title: crate::browse_ui::pick("머신 고르기", "Select machine", "マシンを選ぶ"),
            current: folder.as_str(),
            tabs: crate::machwin::GENS,
            tab: mg,
            rows: n,
            sel: di,
            top: mtop,
            msg: "",
        };
        let this = &*self;
        let g = draw_machines(c, &v, tr(S::MachKeys), &mut |i, f| {
            let name = this.mach_li(i).map_or("", |li| this.list.name(li));
            f(&MachRow {
                name,
                current: name == folder.as_str(),
                selected: i == di,
                why: "",
                bad: false,
            });
        });
        popup_anchor(before);
        self.mtop = g.top;
        let (lx, ly, lw, rh) = g.list;
        for r in 0..g.vis.min(n.saturating_sub(g.top)) {
            self.hit((lx, ly + r as u32 * rh, lw, rh), Hit::Opt(g.top + r));
        }
        for (i, &(tx, tw)) in g.tabs.iter().enumerate() {
            self.hit((tx, g.tab_y.0, tw, g.tab_y.1), Hit::Gen(i));
        }
    }

    /// 펼친 풀다운 (맨 위에)
    fn draw_popup(
        &mut self,
        c: &mut Canvas<'_>,
        k: crate::browse_ui::Scale,
        dd: Dd,
        (ax, ay, aw, ah): Area,
    ) {
        use crate::browse_ui::{ACC, SEL, SHADOW, TEXT as FG, boxed};
        use crate::status::rrect;
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        if dd == Dd::Machine {
            self.draw_mach_pop(c, k, (ax, ay, aw, ah));
            return;
        }
        let n = self.dd_len(dd);
        let ih = p(27).max(1);
        let vis = n.min((c.h.saturating_sub(p(40)) / ih).max(1) as usize);
        let h = vis as u32 * ih + p(12);
        let below = ay + ah + p(4);
        let y = below.min(c.h.saturating_sub(h + p(8)));
        let first = self.di.saturating_sub(vis.saturating_sub(1));
        rrect(c, ax + p(3), y + p(8), aw, h, p(10), SHADOW);
        boxed(c, ax, y, aw, h, p(10), k.line(), ACC, CARD2);
        for v in 0..vis.min(n.saturating_sub(first)) {
            let i = first + v;
            let iy = y + p(6) + v as u32 * ih;
            let on = i == self.di;
            if on {
                rrect(c, ax + p(6), iy, aw.saturating_sub(p(12)), ih, p(6), SEL);
            }
            let s = self.dd_text(dd, i);
            uifont::draw(
                c,
                if on { Face::Semi } else { Face::Regular },
                ax + p(16),
                iy,
                ih,
                s.as_str(),
                p(13),
                if on { ACC } else { FG },
                aw.saturating_sub(p(26)),
            );
            self.hit((ax, iy, aw, ih), Hit::Opt(i));
        }
        if n > vis {
            crate::browse_ui::bar(
                c,
                k,
                ax + aw - p(7),
                y + p(6),
                vis as u32 * ih,
                first,
                vis,
                n,
            );
        }
    }

    /// 저장 확인: 물음 + 단추 둘
    fn draw_dirty(&mut self, c: &mut Canvas<'_>, k: crate::browse_ui::Scale) {
        use crate::browse_ui::{CHIP, CHIPLINE, HEADBG, TEXT as FG, boxed, dim};
        use crate::uifont::{self, Face};
        let p = |v: u32| k.p(v);
        let t = k.line();
        let msg = tr(if self.pending.is_some() {
            S::MeDirtySwitch
        } else {
            S::MeDirty
        });
        dim(c);
        let w = p(520).min(c.w);
        let lw = w.saturating_sub(p(40));
        let lh = p(24).max(1);
        let lines = crate::ui_edit::para(None, 0, 0, lh, msg, p(15), lw, FG);
        let h = p(36) + lines * lh + p(48);
        let (x, y) = ((c.w - w) / 2, c.h.saturating_sub(h) / 2);
        boxed(c, x, y, w, h, p(12), t, crate::ui_edit::RED, HEADBG);
        crate::ui_edit::para(Some(c), x + p(20), y + p(18), lh, msg, p(15), lw, FG);
        let bw = lw.saturating_sub(p(12)) / 2;
        for (j, (label, what)) in [
            (tr(S::MeDiscardB), Hit::Discard),
            (tr(S::MeKeepB), Hit::Keep),
        ]
        .into_iter()
        .enumerate()
        {
            let (bx, by, bh) = (
                x + p(20) + j as u32 * (bw + p(12)),
                y + h.saturating_sub(p(48)),
                p(32),
            );
            boxed(c, bx, by, bw, bh, p(8), t, CHIPLINE, CHIP);
            let tw = uifont::width(Face::Semi, label, p(13)).min(bw);
            uifont::draw(
                c,
                Face::Semi,
                bx + (bw - tw) / 2,
                by,
                bh,
                label,
                p(13),
                FG,
                tw,
            );
            self.hit((bx, by, bw, bh), what);
        }
    }

    // ---- 글꼴이 없을 때의 옛 모양 (키만)

    fn old_line(&self, i: usize) -> Txt<200> {
        let mut t = Txt::new();
        let Some(it) = self.item(i) else { return t };
        let name = self.label(it);
        t.push(name.as_str()).push(if name.as_str().ends_with(':') {
            " "
        } else {
            ": "
        });
        match it {
            Item::Pick(dd) => {
                t.push(self.dd_value(dd).as_str());
            }
            Item::Sub(n) => {
                t.push(if self.m.subslotted[n] != 0 {
                    tr(S::MeExpand4)
                } else {
                    tr(S::MePrimaryR)
                });
            }
            Item::Cmos => {
                t.num(self.m.cmos.max(0) as u64);
            }
            Item::Battery => {
                t.num(self.m.battery.max(0) as u64);
            }
            Item::Input(Tgt::Maker) => {
                t.push(self.m.manufacturer.as_str());
            }
            Item::Input(Tgt::Model) => {
                t.push(self.m.model.as_str());
            }
            Item::Input(_) => {
                t.push(self.m.keylayout.as_str());
            }
            Item::Row(k) => {
                let q = &self.m.slot[k];
                t.num(q.ps as u64)
                    .push("-")
                    .num(q.ss as u64)
                    .push("  ")
                    .push(range_text(q).as_str())
                    .push("  ");
                t.push(medit::type_name(q.ty).unwrap_or(tr(S::MeTypeUnk)))
                    .push("  ")
                    .push(base_name(q.file.as_str()));
            }
        }
        t
    }

    fn draw_old(&self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let mut title = Txt::<140>::new();
        title.push(tr(S::MeTitle));
        if self.loaded() {
            title
                .push(" - ")
                .push(self.folder.as_str())
                .push(if self.dirty { " *" } else { "" });
        }
        let (x, y, w, h) = frame(c, f, sc, W, H, title.as_str());
        let pad = 12 * sc;
        let inner = w / sc - 24;
        let lh = f.height * sc;
        let top = y + (f.height + 10) * sc;
        let bottom = y + h - (2 * f.height + 10) * sc;
        let vis = ((bottom - top) / lh).max(3) as usize - 2;
        let list = |c: &mut Canvas<'_>,
                    head: &str,
                    n: usize,
                    sel: usize,
                    line: &dyn Fn(usize) -> Txt<200>| {
            c.text_s(
                f,
                x + pad,
                top,
                crate::overlay::fit(f, head, inner),
                HELP,
                None,
                sc,
            );
            let first = sel.saturating_sub(vis.saturating_sub(1));
            for v in 0..vis.min(n.saturating_sub(first)) {
                let i = first + v;
                row(
                    c,
                    f,
                    sc,
                    x + 8 * sc,
                    top + (v as u32 + 2) * lh,
                    w - 16 * sc,
                    i == sel,
                    line(i).as_str(),
                    "",
                    TEXT,
                );
            }
        };
        let tabs = [
            tr(S::MeSlotLayout),
            tr(S::MeTabMemory),
            tr(S::MeTabChips),
            tr(S::MeTabBody),
        ];
        match self.st {
            St::Drop(dd) => list(
                c,
                self.label(Item::Pick(dd)).as_str(),
                self.dd_len(dd),
                self.di,
                &|i| Txt::from(self.dd_text(dd, i).as_str()),
            ),
            St::Browse => list(
                c,
                tr(S::MeBrowse),
                1 + self.browse.list.len(),
                self.browse.sel,
                &|i| {
                    Txt::from(if i == 0 {
                        tr(S::ImgHere)
                    } else {
                        self.browse.list.name(i - 1)
                    })
                },
            ),
            St::Problems => list(c, tr(S::MeProblems), self.np, 0, &|i| {
                Txt::from(problem_text(self.probs[i]).as_str())
            }),
            St::Dirty => {
                wrapped(
                    c,
                    f,
                    sc,
                    x + pad,
                    top + 2 * lh,
                    inner,
                    tr(if self.pending.is_some() {
                        S::MeDirtySwitch
                    } else {
                        S::MeDirty
                    }),
                    ERR_COL,
                );
            }
            St::Slot => {
                let q = self.m.slot[self.sel];
                let labels = [
                    tr(S::MePslot),
                    tr(S::MeSub),
                    tr(S::MeStart),
                    tr(S::MeSize),
                    tr(S::MeColType),
                    tr(S::MeColFile),
                ];
                list(c, tabs[TAB_MEM], 6, self.sf, &|i| {
                    let mut t = Txt::<200>::new();
                    t.push(labels[i]).push(": ");
                    match i {
                        0 => t.num(q.ps as u64),
                        1 => t.num(q.ss as u64),
                        2 => t.num(q.start as u64),
                        3 => t.num(q.count as u64),
                        4 => t.push(medit::type_name(q.ty).unwrap_or("?")),
                        _ => t.push(q.file.as_str()),
                    };
                    t
                });
            }
            St::Edit | St::Text(_) | St::Copying => {
                list(c, tabs[self.tab], self.count(), self.sel, &|i| {
                    self.old_line(i)
                })
            }
        }
        let fy = bottom + 4 * sc;
        if let St::Text(tgt) = self.st {
            let mut t = Txt::<200>::new();
            t.push(if tgt == Tgt::SaveAs {
                tr(S::MeNameq)
            } else {
                tr(S::MeKeysText)
            })
            .push(" ")
            .push(self.ti.as_str())
            .push("_");
            c.text_s(
                f,
                x + pad,
                fy,
                crate::overlay::fit(f, t.as_str(), inner),
                TEXT,
                None,
                sc,
            );
        } else if !self.msg.is_empty() {
            c.text_s(
                f,
                x + pad,
                fy,
                crate::overlay::fit(f, self.msg.as_str(), inner),
                if self.err { ERR_COL } else { NOTE },
                None,
                sc,
            );
        }
        wrapped(
            c,
            f,
            sc,
            x + pad,
            fy + lh,
            inner,
            if matches!(self.st, St::Text(_)) {
                ""
            } else {
                self.keybar()
            },
            HELP,
        );
        (x, y, w, h)
    }
}

impl ToolWin for MachEdit<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::MEDIT
    }
    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        _h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        self.draw_old(c, f, sc)
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        self.key_in(code, h)
    }

    fn has_mouse(&self) -> bool {
        true
    }

    fn mouse(&mut self, p: &Ptr, h: &mut dyn ToolHost) -> Flow {
        self.mouse_in(p, h)
    }

    fn wants_run(&self) -> Option<&str> {
        self.run.then(|| self.folder.as_str())
    }

    fn pending_copy(&self) -> Option<(Txt<200>, Txt<200>)> {
        self.copy_now
    }

    fn copied(&mut self, ok: bool, h: &mut dyn ToolHost) {
        if self.copy_now.take().is_none() {
            return;
        }
        if !ok && self.copy_failed.is_empty() {
            self.copy_failed = self.copy_name;
        }
        self.next_copy(h);
    }
}


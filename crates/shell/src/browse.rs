// made in Kim.T.W. 수정일 : 2026-12-13
//! 파일 고르기 창 (9.0.23 `fe.c` `open_browser`·`browser_key`·`draw_browser`) 의 순수한 부분 — 창 종류(처음 폴더·보일 파일), 목록 차례,
//! 이동 키, 매체 종류마다의 마지막 폴더·고른 항목 기억(설정 파일의 `RomDir`·`DiskDir`·`TapeDir`·`VhdDirPos` …), 화면 그리기.
//! 폴더 읽기·파일 읽기는 부르는 쪽(`usbmenu`)이 한다.

use crate::font::Font;
use crate::lang::{self, S, tr};
use crate::menu::{self, Listing};
use crate::overlay::Canvas;
use crate::status::{self, col};
use crate::toolwin::Txt;
use crate::ui::{ACC2, CHIP, FIELD, ROWSEL, Ui, WHITE};

/// 경로 한 개의 길이 한도 (볼륨 안 `/` 경로)
pub const DIR_N: usize = io_svc::PATH_MAX;
/// 고른 항목 이름 한도
pub const SEL_N: usize = io_svc::NAME_BYTES;

/// 어느 창인가 (9.0.23 `browse_slot`)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    /// 카트리지 (슬롯 번호)
    Rom(u8),
    /// 디스크 드라이브 A(0)·B(1)
    Disk(u8),
    Tape,
    /// 하드 이미지 (`true` = 슬레이브)
    Hard(bool),
    /// 가상 하드 C~H(0~5) 폴더
    Vhd(u8),
    /// MIDI 파일 (MIDI 전면창의 F1 — 고르면 그 기기로 연주)
    Mid,
    /// 어느 것도 정해지지 않음
    #[default]
    Any,
}

impl Kind {
    /// 기억 칸 번호 (롬·디스크·카세트·하드·가상 하드)
    pub fn mem(self) -> usize {
        match self {
            Kind::Rom(_) | Kind::Any => 0,
            Kind::Disk(_) => 1,
            Kind::Tape => 2,
            Kind::Hard(_) => 3,
            Kind::Vhd(_) => 4,
            Kind::Mid => 5,
        }
    }

    /// 부팅 USB 에서 이 창이 처음 열리는 폴더 (9.0.23 `browse_home_dir`)
    pub fn home(self) -> &'static str {
        HOMES[self.mem()]
    }

    /// 목록에 보일 파일인가 (폴더는 늘 보임, 9.0.23 `dir_ok` + `media.c` 표)
    pub fn shows(self, name: &str) -> bool {
        match self {
            Kind::Rom(_) | Kind::Any => menu::is_rom(name) || menu::is_zip(name),
            Kind::Disk(_) => menu::is_disk(name) || menu::is_zip(name),
            Kind::Tape => menu::is_tape(name) || menu::is_zip(name),
            Kind::Hard(_) => menu::is_hard(name) || menu::is_zip(name),
            Kind::Mid => menu::is_midi(name),
            Kind::Vhd(_) => false, // 폴더 목록만 (하드 폴더는 폴더 줄에서 Enter 로 바로 연결)
        }
    }

    /// 묶음 파일 줄에서 Enter 를 눌렀을 때 `arcio` 에 줄 키 (드라이브 B·카세트·슬레이브는 그 종류의 첫 파일)
    pub fn arc_key(self) -> u8 {
        match self {
            Kind::Disk(1) => menu::K_B,
            Kind::Tape => menu::K_T,
            _ => menu::K_ENTER,
        }
    }

    /// 창 제목 (9.0.23 `draw_browser`)
    pub fn title(self, out: &mut Txt<128>) {
        use core::fmt::Write;
        match self {
            Kind::Rom(n) => {
                let _ = write!(out, "{} {}", tr(S::SelectRom), n + 1);
            }
            Kind::Disk(d) => {
                let _ = write!(
                    out,
                    "{} {}",
                    tr(S::SelectDisk),
                    if d == 0 { 'A' } else { 'B' }
                );
            }
            Kind::Tape => {
                let _ = out.write_str(tr(S::SelectTape));
            }
            Kind::Hard(_) => {
                let _ = out.write_str(tr(S::SelectHd));
            }
            Kind::Vhd(d) => {
                // 서랍 이름 "하드 1~6" (드라이브 글자는 이은 차례대로 A: 부터라 제목에 넣지 않음 — 마스터님과 정함)
                let _ = write!(out, "{} {}", tr(S::VhdTitle), d.min(5) + 1);
            }
            Kind::Mid => {
                let _ = out.write_str(tr(S::SelectMidi));
            }
            Kind::Any => {
                let _ = out.write_str(tr(S::SelectRom));
            }
        }
    }

    pub fn filter(self) -> &'static str {
        tr(match self {
            Kind::Rom(_) | Kind::Any => S::RomFilter,
            Kind::Disk(_) => S::DiskFilter,
            Kind::Tape => S::TapeFilter,
            Kind::Hard(_) => S::HdFilter,
            Kind::Vhd(_) => S::VhdSub,
            Kind::Mid => S::MidiFilter,
        })
    }

    /// 아래 명령 줄 글
    pub fn keys(self, in_arc: bool) -> &'static str {
        tr(match self {
            Kind::Vhd(_) => S::VhdBkeys,
            Kind::Rom(_) if in_arc => S::BrowseKeysZiprom,
            _ if in_arc => S::BrowseKeysZip,
            Kind::Rom(_) => S::BrowseKeysRom,
            Kind::Mid => S::BrowseKeysMidi,
            _ => S::BrowseKeysNm,
        })
    }

    pub fn empty(self, in_arc: bool) -> &'static str {
        tr(match self {
            _ if in_arc => S::EmptyZip,
            Kind::Disk(_) => S::EmptyDisk,
            Kind::Tape => S::EmptyTape,
            Kind::Hard(_) => S::EmptyHd,
            Kind::Mid => S::EmptyMidi,
            _ => S::EmptyFolder,
        })
    }
}

const HOMES: [&str; 6] = [
    "Storage Device/ROMS",
    "Storage Device/DISK",
    "Storage Device/CAS",
    "Storage Device/HARDDISK",
    "Storage Device/VMFolder",
    "Storage Device",
];

/// 매체 종류 하나의 기억
#[derive(Clone, Copy)]
pub struct Pos {
    /// 볼륨 번호 (0 = 부팅 USB)
    pub vol: u8,
    dir: Txt<DIR_N>,
    sel: Txt<SEL_N>,
    /// 마지막 스크롤 위치 (맨 윗줄)
    pub top: usize,
}

impl Pos {
    pub fn dir(&self) -> &str {
        self.dir.as_str()
    }
    pub fn sel(&self) -> &str {
        self.sel.as_str()
    }
}

/// 매체 종류마다 마지막 폴더·고른 항목 (9.0.23 `rom_path`·`rom_sel`·`disk_dir` …)
#[derive(Clone, Copy)]
pub struct Memory {
    pub pos: [Pos; 6],
    /// 고르기 창의 정보 칸을 F1 로 끔 (설정 파일 `GameInfo=0`, 처음 값은 켬)
    pub info_off: bool,
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

/// 설정 파일 키: (폴더, 표시 이름, 고른 항목, 스크롤). 하드는 9.0.23 이 저장하지 않음
const KEYS: [Option<(&str, &str, &str, &str)>; 6] = [
    Some(("RomDir", "RomDirName", "RomSel", "")),
    Some(("DiskDir", "DiskDirName", "DiskSel", "")),
    Some(("TapeDir", "TapeDirName", "TapeSel", "")),
    None,
    Some(("VhdDirPos", "VhdDirPosName", "VhdSel", "VhdTop")),
    Some(("MidiDir", "MidiDirName", "MidiSel", "")),
];

/// 이 키를 [`Memory`] 가 다루는가 (설정 저장 때 "모르는 줄"로 남기지 않음)
pub fn is_pos_key(k: &str) -> bool {
    k == "GameInfo" || KEYS.iter()
        .flatten()
        .any(|&(a, b, c, d)| k == a || k == b || k == c || (!d.is_empty() && k == d))
}

/// 9.0.23 `ini_mig`: 옛 위치 `0:\ROMS` … 는 `0:\Storage Device\` 아래로
fn migrate(rest: &str) -> Option<&'static str> {
    let first = rest.split('\\').next()?;
    ["DISK", "VMFolder", "CAS", "HARDDISK", "BASIC", "ROMS"]
        .iter()
        .find(|n| first.eq_ignore_ascii_case(n))
        .map(|_| "Storage Device/")
}

impl Memory {
    pub const fn new() -> Self {
        const P: Pos = Pos {
            vol: 0,
            dir: Txt::new(),
            sel: Txt::new(),
            top: 0,
        };
        Self {
            pos: [P; 6],
            info_off: false,
        }
    }

    /// 처음 값(각 창의 처음 폴더)을 채운다
    pub fn with_homes() -> Self {
        let mut m = Self::new();
        for (p, h) in m.pos.iter_mut().zip(HOMES) {
            p.dir = Txt::from(h);
        }
        m
    }

    /// 지금 자리를 기억 (9.0.23 `browse_remember`)
    pub fn remember(&mut self, k: Kind, vol: usize, dir: &str, sel: &str, top: usize) {
        let p = &mut self.pos[k.mem()];
        p.vol = vol.min(9) as u8;
        p.dir = Txt::from(dir);
        p.sel = Txt::from(sel);
        p.top = top;
    }

    /// 설정 파일 글에서 읽는다
    pub fn parse_text(&mut self, text: &[u8]) {
        for raw in text.split(|&b| b == b'\n') {
            let Ok(l) = core::str::from_utf8(raw.strip_suffix(b"\r").unwrap_or(raw)) else {
                continue;
            };
            let Some((k, v)) = l.split_once('=') else {
                continue;
            };
            let k = k.trim_start_matches('\u{feff}').trim();
            if k == "GameInfo" {
                self.info_off = v.trim() == "0";
            }
            for (i, keys) in KEYS.iter().enumerate() {
                let Some((dk, _, sk, tk)) = *keys else {
                    continue;
                };
                if k == dk {
                    self.set_dir(i, v);
                } else if k == sk {
                    self.pos[i].sel = Txt::from(v);
                } else if !tk.is_empty() && k == tk {
                    self.pos[i].top = v.parse().unwrap_or(0);
                }
            }
        }
    }

    /// `0:\Storage Device\ROMS` → 볼륨 0, `Storage Device/ROMS`
    fn set_dir(&mut self, i: usize, v: &str) {
        let b = v.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_digit() || b[1] != b':' {
            return;
        }
        let vol = b[0] - b'0';
        let rest = v[2..].trim_start_matches('\\');
        let mut d: Txt<DIR_N> = Txt::new();
        if vol == 0
            && let Some(pre) = migrate(rest)
        {
            d.push(pre);
        }
        for ch in rest.chars() {
            let mut e = [0u8; 4];
            d.push(if ch == '\\' {
                "/"
            } else {
                ch.encode_utf8(&mut e)
            });
        }
        self.pos[i].vol = vol;
        self.pos[i].dir = d;
    }

    /// 설정 파일에 쓸 줄을 하나씩 `f(키, 값)` 으로 낸다 (빈 자리는 안 냄)
    pub fn lines(&self, mut f: impl FnMut(&str, &str) -> Option<()>) -> Option<()> {
        if self.info_off {
            f("GameInfo", "0")?;
        }
        for (p, keys) in self.pos.iter().zip(KEYS) {
            let Some((dk, nk, sk, tk)) = keys else {
                continue;
            };
            if p.dir().is_empty() && p.vol == 0 {
                continue;
            }
            let mut v: Txt<200> = Txt::new();
            let mut n: Txt<240> = Txt::new();
            disp_path(p.vol, p.dir(), &mut v, &mut n);
            f(dk, v.as_str())?;
            f(nk, n.as_str())?;
            f(sk, p.sel())?;
            if !tk.is_empty() {
                let mut t: Txt<24> = Txt::new();
                let _ = core::fmt::Write::write_fmt(&mut t, format_args!("{}", p.top));
                f(tk, t.as_str())?;
            }
        }
        Some(())
    }
}

/// 9.0.23 의 경로 꼴(`0:\a\b`)과 표시 이름(`Drive 1 (boot) > a > b`)
pub fn disp_path(vol: u8, dir: &str, path: &mut Txt<200>, name: &mut Txt<240>) {
    let _ = core::fmt::Write::write_fmt(path, format_args!("{}:\\", vol));
    drive_name(usize::from(vol), "", name);
    for (i, part) in dir.split('/').filter(|s| !s.is_empty()).enumerate() {
        if i > 0 {
            path.push("\\");
        }
        path.push(part);
        name.push(" > ");
        name.push(part);
    }
}

/// 드라이브 이름 (9.0.23 `Drive N …`): 부팅 USB 는 `(boot)`, 다른 USB 는 볼륨 이름
pub fn drive_name<const N: usize>(vol: usize, label: &str, out: &mut Txt<N>) {
    let _ = core::fmt::Write::write_fmt(out, format_args!("Drive {}", vol + 1));
    if vol == 0 {
        out.push(" (boot)");
    } else if !label.is_empty() {
        out.push(" ");
        out.push(label);
    }
}

/// 경로 `dir` 이 `root` 안(자신 포함)인가 (대소문자 무시, 9.0.23 `path_under`)
pub fn path_under(dir: &str, root: &str) -> bool {
    let (d, r) = (dir.as_bytes(), root.as_bytes());
    d.len() >= r.len()
        && d[..r.len()].eq_ignore_ascii_case(r)
        && (d.len() == r.len() || r.is_empty() || d[r.len()] == b'/')
}

/// 이 창에서 올라갈 수 있는 맨 위 폴더: 부팅 USB 는 창의 처음 폴더, 다른 USB 는 맨 위 (9.0.23 `browse_root`)
pub fn root_of(k: Kind, vol: usize) -> &'static str {
    if vol == 0 { k.home() } else { "" }
}

/// 목록의 줄 하나
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    /// ".."
    Up,
    /// `Listing` 의 항목 번호
    Item(usize),
}

/// 보이는 줄들: `..` 먼저, 폴더, 파일 — 각각 이름 차례(대소문자 무시)
pub struct Rows {
    idx: [u16; menu::MAX_ENTRIES],
    /// 있으면 `idx` 대신 (큰 목록)
    big: Option<&'static mut [u16]>,
    n: usize,
    pub up: bool,
}

impl Default for Rows {
    fn default() -> Self {
        Self::new()
    }
}

impl Rows {
    pub const fn new() -> Self {
        Self {
            idx: [0; menu::MAX_ENTRIES],
            big: None,
            n: 0,
            up: false,
        }
    }

    /// `l` 에서 `k` 창에 보일 것을 골라 늘어놓는다. `all` = 거르지 않음(드라이브 목록·묶음 안), `sort` = 이름 차례(묶음 안·드라이브 목록은 받은 차례)
    pub fn build(&mut self, l: &Listing, k: Kind, up: bool, all: bool) {
        self.up = up;
        self.n = 0;
        let idx: &mut [u16] = match &mut self.big {
            Some(b) => b,
            None => &mut self.idx,
        };
        for i in 0..l.len() {
            if self.n < idx.len()
                && (all
                    || l.item(i).dir
                    || k.shows(l.name(i))
                    || (matches!(k, Kind::Hard(_)) && menu::is_hard_dsk(l.name(i), l.item(i).size)))
            {
                idx[self.n] = i as u16;
                self.n += 1;
            }
        }
        if all {
            return;
        }
        // 폴더 먼저, 이름 차례, 같으면 받은 차례 (수천 개도 금방)
        idx[..self.n].sort_unstable_by(|&x, &y| {
            let (a, b) = (usize::from(x), usize::from(y));
            l.item(b)
                .dir
                .cmp(&l.item(a).dir)
                .then_with(|| crate::mediactl::name_cmp(l.name(a), l.name(b)).cmp(&0))
                .then(x.cmp(&y))
        });
    }

    /// 큰 번호 자리를 붙이고 떼기
    pub fn set_big(&mut self, big: &'static mut [u16]) {
        (self.big, self.n, self.up) = (Some(big), 0, false);
    }

    pub fn take_big(&mut self) -> Option<&'static mut [u16]> {
        (self.n, self.up) = (0, false);
        self.big.take()
    }

    pub fn len(&self) -> usize {
        self.n + usize::from(self.up)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 파일·폴더 수 (`..` 빼고)
    pub fn entries(&self) -> usize {
        self.n
    }

    pub fn get(&self, row: usize) -> Option<Row> {
        if self.up && row == 0 {
            return Some(Row::Up);
        }
        let i = row - usize::from(self.up);
        let idx: &[u16] = match &self.big {
            Some(b) => b,
            None => &self.idx,
        };
        (i < self.n).then(|| Row::Item(usize::from(idx[i])))
    }

    /// 줄의 `Listing` 항목 번호 (`..` 이면 `None`)
    pub fn item(&self, row: usize) -> Option<usize> {
        match self.get(row)? {
            Row::Item(i) => Some(i),
            Row::Up => None,
        }
    }

    /// 이름이 `name` 인 줄
    pub fn find(&self, l: &Listing, name: &str) -> Option<usize> {
        (0..self.len()).find(|&r| {
            self.item(r)
                .is_some_and(|i| l.name(i).eq_ignore_ascii_case(name))
        })
    }

    /// 글자 키: 지금 줄 다음부터 그 글자로 시작하는 이름 (9.0.23 `browser_key` default)
    pub fn jump(&self, l: &Listing, sel: usize, ch: u8) -> Option<usize> {
        let n = self.len();
        (1..=n).map(|k| (sel + k) % n).find(|&r| {
            self.item(r).is_some_and(|i| {
                l.name(i)
                    .as_bytes()
                    .first()
                    .is_some_and(|c| c.to_ascii_lowercase() == ch)
            })
        })
    }

    /// 지금 줄부터(지금 줄 포함) `pre` 로 시작하는 이름 (영문 대소문자 구분 없음)
    pub fn jump_prefix(&self, l: &Listing, sel: usize, pre: &[u8]) -> Option<usize> {
        let n = self.len();
        (0..n).map(|k| (sel + k) % n).find(|&r| {
            self.item(r).is_some_and(|i| {
                l.name(i)
                    .as_bytes()
                    .get(..pre.len())
                    .is_some_and(|h| h.eq_ignore_ascii_case(pre))
            })
        })
    }

    /// 글자를 이어 치면 모아서(a → ab → abc …) 그 글자들로 시작하는 이름으로 감. 한 글자뿐이거나 이어진 글자로 맞는 이름이 없으면 새 글자 하나로 [`Rows::jump`]
    pub fn jump_typed(
        &self,
        l: &Listing,
        sel: usize,
        ta: &mut TypeAhead,
        ch: u8,
        now: u64,
        hold: u64,
    ) -> Option<usize> {
        let pre = ta.push(ch, now, hold);
        if pre.len() > 1 {
            if let Some(r) = self.jump_prefix(l, sel, pre) {
                return Some(r);
            }
            ta.clear();
            ta.push(ch, now, hold);
        }
        self.jump(l, sel, ch)
    }
}

/// 이어 친 글자 (최대 [`TypeAhead::MAX`]). `hold` 시간 넘게 쉬거나 다른 키를 누르면 처음부터
#[derive(Default)]
pub struct TypeAhead {
    buf: [u8; TypeAhead::MAX],
    n: usize,
    at: u64,
}

impl TypeAhead {
    pub const MAX: usize = 16;

    pub fn clear(&mut self) {
        self.n = 0;
    }

    pub fn push(&mut self, ch: u8, now: u64, hold: u64) -> &[u8] {
        if self.n == Self::MAX || now.wrapping_sub(self.at) > hold {
            self.n = 0;
        }
        self.buf[self.n] = ch;
        self.n += 1;
        self.at = now;
        &self.buf[..self.n]
    }
}

/// 이동 키 (HID 번호)
pub const K_HOME: u8 = 0x4A;
pub const K_PGUP: u8 = 0x4B;
pub const K_END: u8 = 0x4D;
pub const K_PGDN: u8 = 0x4E;
pub const K_F5: u8 = 0x3E;

/// ↑↓·PgUp·PgDn·←→(한 쪽씩)·Home·End 가 옮길 줄. 이동 키가 아니면 `None`. `page` = 보이는 줄 수, `n` = 줄 수
pub fn nav(code: u8, sel: usize, n: usize, page: usize) -> Option<usize> {
    let last = n.saturating_sub(1);
    Some(match code {
        menu::K_UP => sel.saturating_sub(1),
        menu::K_DOWN => (sel + 1).min(last),
        K_PGUP | menu::K_LEFT => sel.saturating_sub(page),
        K_PGDN | menu::K_RIGHT => (sel + page).min(last),
        K_HOME => 0,
        K_END => last,
        _ => return None,
    })
}

/// 글자·숫자 키(HID) → 글자
pub fn key_char(code: u8, shift: bool) -> Option<u8> {
    Some(match code {
        0x04..=0x1D => (if shift { b'A' } else { b'a' }) + (code - 0x04),
        0x1E..=0x26 if !shift => b'1' + (code - 0x1E),
        0x27 if !shift => b'0',
        0x2C => b' ',
        0x2D => {
            if shift {
                b'_'
            } else {
                b'-'
            }
        }
        0x37 if !shift => b'.',
        _ => return None,
    })
}

/// 화면에 그릴 줄 하나의 글
pub struct Cell<'a> {
    pub name: &'a str,
    pub dir: bool,
    pub size: u64,
    /// 매퍼·구분 칸 (가상 하드 창에서는 하드 폴더면 [`crate::browse_ui::VHD_MARK`])
    pub kind: &'a str,
    /// 가상 하드 창의 SYSTEM 칸: 폴더 안 DOS 시스템 파일 이름 (모르면 빈 글, 없으면 "-").
    /// MIDI 파일 고르기에서는 곡 종류 글 ([`crate::miditype::MidiType::label`], 모르면 빈 글)
    pub sys: &'a str,
    /// 가상 하드 창의 용량 칸: 하드 폴더의 용량 (예: "32 MB"), 아니면 빈 글
    pub cap: &'a str,
}

/// 그릴 것
pub struct View<'a> {
    pub kind: Kind,
    /// 드라이브 칩 글 (드라이브 목록이면 `Drives`)
    pub drive: &'a str,
    /// 그 드라이브 안 폴더 경로 (`a > b`)
    pub path: &'a str,
    pub rows: usize,
    /// 항목 수 (`..` 빼고)
    pub count: usize,
    pub sel: usize,
    pub top: usize,
    pub in_arc: bool,
    pub error: bool,
    /// 아래 "파일 이름" 칸의 글
    pub name: &'a str,
    /// 뒤에 슬롯 창을 두고 비껴서 겹쳐 뜸
    pub cascade: bool,
    /// 목록이 아직 오는 중 ("비었음" 글을 보이지 않음)
    pub loading: bool,
    /// 이 목록에 초점이 없음 (MIDI 연주 목록으로 옮겨 감) — 고른 줄을 노랗게 칠하지 않음
    pub dim: bool,
    /// 정보 칸: `None` = 새 DB 가 없어 F1 도 없음, `Some(켜짐)`. 켜져 있으면 목록은 제목만 보이고, 화면이 넓으면 오른쪽에 칸을 붙인다
    pub side: Option<bool>,
}

/// 그린 자리 (마우스)
#[derive(Clone, Copy, Default, Debug)]
pub struct Geo {
    pub list_x: u32,
    pub list_y: u32,
    pub list_w: u32,
    pub row_h: u32,
    pub vis: usize,
    pub top: usize,
    pub rows: usize,
    /// 드라이브 칩 `(x, y, 폭, 높이)`
    pub chip: (u32, u32, u32, u32),
    /// 팝업 창 자리 `(x, y, 폭, 높이)` — 새 모양에서만, 아니면 0
    pub win: (u32, u32, u32, u32),
    /// 고른 줄에서 풀다운을 펼칠 자리 `(x, 줄 위, 줄 아래)`
    pub anchor: (u32, u32, u32),
    /// 아래 키 칩 `(x, y, 폭, 높이, 눌렀을 때의 HID 키)` — 키 0 = 빈 칸
    pub chips: [(u32, u32, u32, u32, u8); 14],
    /// 가상 하드 창 정보판의 하드디스크 그림 자리 `(x, y, 폭, 높이)` — 원판이 돌 때 이 자리만 다시 그린다. 아니면 0
    pub art: (u32, u32, u32, u32),
    /// 정보 칸 자리 `(x, y, 폭, 높이)` — 없으면 0. 창(`win`)은 이것까지
    pub side: (u32, u32, u32, u32),
}

impl Geo {
    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        if self.row_h == 0 || x < self.list_x || x >= self.list_x + self.list_w || y < self.list_y {
            return None;
        }
        let k = ((y - self.list_y) / self.row_h) as usize;
        (k < self.vis && self.top + k < self.rows).then_some(self.top + k)
    }

    /// 아래 키 칩을 누른 자리의 키
    pub fn key_at(&self, x: i32, y: i32) -> Option<u8> {
        let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        self.chips
            .iter()
            .find(|c| c.4 != 0 && x >= c.0 && x < c.0 + c.2 && y >= c.1 && y < c.1 + c.3)
            .map(|c| c.4)
    }

    pub fn on_chip(&self, x: i32, y: i32) -> bool {
        let (cx, cy, cw, ch) = self.chip;
        let (x, y) = (x.max(0) as u32, y.max(0) as u32);
        x >= cx && x < cx + cw && y >= cy && y < cy + ch
    }
}

fn count_text(out: &mut Txt<40>, n: usize) {
    let suffix = match lang::get() {
        0 => "개 항목",
        2 => " 項目",
        _ => " items",
    };
    let _ = core::fmt::Write::write_fmt(out, format_args!("{n}{suffix}"));
}

/// 크기 글 `12.34 kB`
fn kb(out: &mut Txt<24>, size: u64) {
    let _ = core::fmt::Write::write_fmt(
        out,
        format_args!("{}.{:02} kB", size / 1024, size % 1024 * 100 / 1024),
    );
}

/// 명령 줄 글("키 설명, …" 또는 두 칸 띄움)을 (키, 설명) 조각으로
fn hints<'a>(s: &'a str, out: &mut [(&'a str, &'a str); 12]) -> usize {
    let mut n = 0;
    for part in s
        .split("  ")
        .flat_map(|p| p.split(", "))
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        if n == out.len() {
            break;
        }
        out[n] = part
            .split_once(' ')
            .map_or((part, ""), |(k, d)| (k, d.trim()));
        n += 1;
    }
    n
}

/// 그림 색 (9.0.23 `file_look` 의 갈래)
fn file_color(name: &str) -> [u8; 3] {
    if menu::is_rom(name) {
        [96, 160, 255]
    } else if menu::is_disk(name) {
        col::OK
    } else if menu::is_hard(name) {
        [224, 112, 224]
    } else if menu::is_zip(name) {
        [200, 168, 112]
    } else if menu::is_tape(name) {
        [255, 128, 128]
    } else {
        col::TEXT
    }
}

/// 보이는 줄 수와 맨 윗줄을 고른 줄에 맞춘다
pub fn scroll(sel: usize, top: usize, vis: usize, n: usize) -> usize {
    let mut t = top.min(n.saturating_sub(vis));
    if sel < t {
        t = sel;
    }
    if sel >= t + vis {
        t = sel + 1 - vis;
    }
    t
}

/// 이미 `geo` 대로 그려 둔 창에서 목록의 `i` 번째 줄만 다시 그린다. 그린 사각형 `(x0, y0, x1, y1)`.
/// 옛 모양(글꼴을 풀지 않은 실행)이거나 그 줄이 보이지 않으면 `None` — 그때는 창 전체를 다시 그린다
pub fn draw_row<'r>(
    c: &mut Canvas<'_>,
    v: &View<'_>,
    geo: &Geo,
    i: usize,
    row: &dyn Fn(usize) -> Cell<'r>,
) -> Option<(u32, u32, u32, u32)> {
    if !crate::uifont::ready() {
        return None;
    }
    crate::browse_ui::draw_row(c, v, geo, i, row)
}

/// 창을 화면 가득 그린다. `row(i)` = i 번째 줄. 돌려줌 = 그린 자리(맨 윗줄은 고른 줄이 보이게 맞춘 것)
pub fn draw<'r>(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    v: &View<'_>,
    row: &dyn Fn(usize) -> Cell<'r>,
) -> Geo {
    if crate::uifont::ready() {
        return crate::browse_ui::draw(c, v, row); // 새 모양 (글꼴을 풀어 둔 실행에서)
    }
    let ui = Ui::new(f, sc);
    let s = sc;
    let o = ui.full_rect(c);
    ui.backdrop(c);
    let mut title: Txt<128> = Txt::new();
    v.kind.title(&mut title);
    let mut chip: Txt<40> = Txt::new();
    count_text(&mut chip, v.count);
    let b = ui.card(
        c,
        o.x,
        o.y,
        o.w,
        o.h,
        title.as_str(),
        v.kind.filter(),
        chip.as_str(),
    );
    let (x, w) = (b.x + 14 * s, b.w.saturating_sub(28 * s));
    let lh = ui.lh();
    // 경로 줄: 드라이브 칩 + 폴더
    let (py, ph) = (b.y + 10 * s, lh + 8 * s);
    ui.rrect(c, x, py, w, ph, 5 * s, FIELD);
    let f2 = ui.tw("F2") + 10 * s;
    let arrow = ui.tw("▼") + 12 * s;
    let cw = (ui.tw(v.drive) + f2 + arrow + 34 * s).min(w * 60 / 100);
    let (cx, cy, ch) = (x + 4 * s, py + 3 * s, ph.saturating_sub(6 * s));
    ui.rframe(c, cx, cy, cw, ch, 5 * s, col::ACC, col::HEAD);
    ui.text_fit(
        c,
        cx + 10 * s,
        ui.ty(py, ph),
        v.drive,
        col::TEXT,
        cw.saturating_sub(arrow + f2 + 20 * s),
    );
    ui.text(c, cx + cw - arrow - f2, ui.ty(py, ph), "F2", col::MUTED);
    ui.text(c, cx + cw - arrow, ui.ty(py, ph), "▼", col::ACC);
    if !v.path.is_empty() {
        let mut rx = cx + cw + 12 * s;
        rx += ui.text(c, rx, ui.ty(py, ph), "›  ", col::MUTED);
        ui.text_fit(
            c,
            rx,
            ui.ty(py, ph),
            v.path,
            col::TEXT,
            (x + w).saturating_sub(rx + 10 * s),
        );
    }
    // 열 자리 (오른쪽부터). 이름 칸이 좁으면 매퍼 → 형식 차례로 뺌
    let w_size = ui.tw("0000.00 kB").max(ui.tw(tr(S::ColSize))) + 20 * s;
    let w_map = ui.tw("KonamiSCC*").max(ui.tw(tr(S::ColMapper))) + 16 * s;
    let w_type = ui.tw(".rom").max(ui.tw(tr(S::ColType))) + 16 * s;
    let vhd = matches!(v.kind, Kind::Vhd(_));
    let min_name = w * 35 / 100;
    let show_map =
        !matches!(v.kind, Kind::Vhd(_) | Kind::Hard(_)) && w >= w_size + w_map + w_type + min_name;
    let show_type = w >= w_size + if show_map { w_map } else { 0 } + w_type + min_name;
    let c_size = x + w - 10 * s - w_size;
    let c_map = c_size - if show_map { w_map } else { 0 };
    let c_type = c_map - if show_type { w_type } else { 0 };
    let hy = py + ph + 10 * s;
    let ly = hy + lh + 12 * s;
    let isz = lh;
    let ix = x + 10 * s + isz;
    ui.text(c, ix + 6 * s, hy + 4 * s, tr(S::ColName), col::MUTED);
    if !vhd {
        if show_type {
            ui.text(c, c_type, hy + 4 * s, tr(S::ColType), col::MUTED);
        }
        if show_map {
            let head = match v.kind {
                Kind::Disk(_) | Kind::Tape => match lang::get() {
                    0 => "구분",
                    2 => "種別",
                    _ => "Kind",
                },
                _ => tr(S::ColMapper),
            };
            ui.text(c, c_map, hy + 4 * s, head, col::MUTED);
        }
        let sw = ui.tw(tr(S::ColSize));
        ui.text(
            c,
            (c_size + w_size).saturating_sub(20 * s + sw),
            hy + 4 * s,
            tr(S::ColSize),
            col::MUTED,
        );
    }
    // 아래: 파일 이름 줄 + 명령 줄
    let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * s;
    let fy = cmd_y.saturating_sub(lh + 16 * s);
    let rh = lh + 8 * s;
    let vis = (fy.saturating_sub(6 * s).saturating_sub(ly) / rh).max(1) as usize;
    let top = scroll(v.sel, v.top, vis, v.rows);
    for k in 0..vis.min(v.rows.saturating_sub(top)) {
        let i = top + k;
        let y = ly + k as u32 * rh;
        let r = row(i);
        let sel = i == v.sel;
        let rw = w.saturating_sub(10 * s);
        if sel {
            ui.rrect(c, x, y, rw, rh, 4 * s, ACC2);
            ui.rrect(
                c,
                x,
                y + 3 * s,
                3 * s,
                rh.saturating_sub(6 * s),
                s,
                col::ACC,
            );
        } else if i & 1 != 0 {
            ui.fill(c, x, y, rw, rh, col::HEAD);
        }
        let bg = if sel {
            ACC2
        } else if i & 1 != 0 {
            col::HEAD
        } else {
            col::CARD
        };
        let fcol = if r.dir { col::TEXT } else { file_color(r.name) };
        status::draw_icon(
            c,
            x + 10 * s,
            y + (rh - isz) / 2,
            isz,
            if r.dir {
                status::ic::FOLDER
            } else {
                status::ic::FILE
            },
            col::TEXT,
            col::ACC,
            bg,
        );
        let nc = if sel {
            WHITE
        } else if r.dir {
            col::WARN
        } else {
            fcol
        };
        ui.text_fit(
            c,
            ix + 6 * s,
            ui.ty(y, rh),
            r.name,
            nc,
            c_type.saturating_sub(ix + 14 * s),
        );
        if r.dir {
            continue;
        }
        let mc = if sel { WHITE } else { col::MUTED };
        if show_type && let Some(d) = r.name.rfind('.') {
            let mut ext: Txt<8> = Txt::new();
            for ch in r.name[d..].chars().take(5) {
                let mut e = [0u8; 4];
                ext.push(ch.to_ascii_lowercase().encode_utf8(&mut e));
            }
            ui.text(c, c_type, ui.ty(y, rh), ext.as_str(), mc);
        }
        if show_map {
            ui.text_fit(
                c,
                c_map,
                ui.ty(y, rh),
                r.kind,
                if sel { WHITE } else { col::ACC },
                w_map.saturating_sub(6 * s),
            );
        }
        if !vhd {
            let mut t: Txt<24> = Txt::new();
            kb(&mut t, r.size);
            let tw = ui.tw(t.as_str());
            ui.text(
                c,
                (c_size + w_size).saturating_sub(20 * s + tw),
                ui.ty(y, rh),
                t.as_str(),
                if sel { WHITE } else { col::TEXT },
            );
        }
    }
    // 스크롤 막대
    let lh_all = vis as u32 * rh;
    if v.rows > vis {
        ui.rrect(c, x + w - 5 * s, ly, 4 * s, lh_all, 2 * s, col::LINE);
        let th = (lh_all * vis as u32 / v.rows as u32).max(12 * s);
        let ty = (lh_all * top as u32 / v.rows as u32).min(lh_all.saturating_sub(th));
        ui.rrect(c, x + w - 5 * s, ly + ty, 4 * s, th, 2 * s, col::ACC);
    }
    if v.error {
        ui.text_fit(c, ix, ly + rh, tr(S::CannotRead), col::WARN, w);
    } else if v.count == 0 {
        ui.text_fit(
            c,
            ix,
            ly + if v.rows > 0 { rh } else { 0 },
            v.kind.empty(v.in_arc),
            col::MUTED,
            w,
        );
    }
    let fh = lh + 8 * s;
    let label = tr(if vhd { S::DirName } else { S::FileName });
    let lw = ui.text(c, x + 4 * s, ui.ty(fy, fh), label, col::MUTED);
    let bx = x + lw + 14 * s;
    let cnt_w = ui.tw(chip.as_str());
    ui.rrect(c, bx, fy, w.saturating_sub(lw + 14 * s), fh, 5 * s, FIELD);
    ui.text_fit(
        c,
        bx + 10 * s,
        ui.ty(fy, fh),
        v.name,
        col::TEXT,
        w.saturating_sub(lw + 58 * s + cnt_w),
    );
    ui.text(
        c,
        (x + w).saturating_sub(cnt_w + 12 * s),
        ui.ty(fy, fh),
        chip.as_str(),
        col::MUTED,
    );
    let mut hs = [("", ""); 12];
    let n = hints(v.kind.keys(v.in_arc), &mut hs);
    ui.cmdbar(c, o.x + s, cmd_y, o.w - 2 * s, &hs[..n]);
    let _ = (CHIP, ROWSEL);
    Geo {
        list_x: x,
        list_y: ly,
        list_w: w.saturating_sub(10 * s),
        row_h: rh,
        vis,
        top,
        rows: v.rows,
        chip: (cx, cy, cw, ch),
        ..Default::default()
    }
}


// made in Kim.T.W. 수정일 : 2026-12-30
//! 파일 관리자 (UI-2, 9.0.23 `fe_sys.inc` 의 `open_disk_copy`·`dc_*` · `msxfat.c` — 빠진기능표 U-5).
//!
//! 두 창을 나란히 둔다. 각 창은 **USB 폴더** 또는 **디스크 이미지 안**(.dsk .di1 .di2 .360 .720 — FAT12 플로피)이다. 이미지는 통째로 메모리에 올려
//! `msx_core::msxfat`(9.0.23 `msxfat.c` 이식, C 와 바이트까지 같음)로 파일을 읽고 쓰며, 바꿀 때마다 USB 의 이미지 파일에 되쓴다(9.0.23 `dc_save_image`).
//! 쓰기가 안 되면(쓰기 보호·아직 구현이 없는 길) 화면에 이유를 알린다.
//!
//! 키 (9.0.23 `S_DC_KEYS`): Tab 창 바꾸기 · ↑/↓ 이동 · Space 고르기 · Enter 열기 · Backspace 위로 · F5 복사 · F2 이름 바꾸기 · Ins 새 폴더 · Del(두 번) 지우기 · Esc 닫기 · F3(또는 위치 칸 누르기) 드라이브 고르기.
//! 폴더째 복사·지우기를 한다(깊이 6까지). 압축 파일(zip 등)·하드 이미지 안·미리보기·글 편집기는 이 창에 아직 없다.

use crate::font::Font;
use crate::lang;
use crate::lang::{S, tr};
use crate::menu::{self, Listing};
use crate::overlay::Canvas;
use crate::status::{self, col};
use crate::toolwin::*;
use crate::ui::{ACC2, FIELD, ROWSEL, Ui, WHITE};
use msx_core::msxfat::{MfEntry, MfError, MsxFat};
use msx_core::vfat::mf_make83;

const PATH_N: usize = io_svc::PATH_MAX;
const NAME_N: usize = 64;
const MAX_DEPTH: usize = 6;
const IMG_ENTS: usize = 200;

/// 이미지가 열려 있을 때의 상태
#[derive(Clone, Copy)]
struct ImgState {
    /// 이미지 파일이 있는 USB 볼륨
    vol: usize,
    path: Txt<PATH_N>,
    size: u32,
    dirty: bool,
    stack: [u16; 8],
    depth: usize,
}

impl ImgState {
    fn dc(&self) -> u16 {
        if self.depth == 0 {
            0
        } else {
            self.stack[self.depth - 1]
        }
    }
}

/// 창 하나
struct Pane {
    /// 이 창이 보는 USB 볼륨 번호
    vol: usize,
    img: Option<ImgState>,
    path: Txt<PATH_N>,
    list: Listing,
    ord: [u8; menu::MAX_ENTRIES],
    n: usize,
    ents: [MfEntry; IMG_ENTS],
    en: usize,
    sel: usize,
    top: usize,
    marks: [u8; 32],
    shown: bool,
}

impl Pane {
    fn new() -> Self {
        let mut list = Listing::new();
        list.all = true;
        Self {
            vol: 0,
            img: None,
            path: Txt::new(),
            list,
            ord: [0; menu::MAX_ENTRIES],
            n: 0,
            ents: [MfEntry::zero(); IMG_ENTS],
            en: 0,
            sel: 0,
            top: 0,
            marks: [0; 32],
            shown: false,
        }
    }
    fn has_up(&self) -> bool {
        self.img.is_some() || !self.path.is_empty()
    }
    /// 보이는 줄 수 (".." 포함)
    fn rows(&self) -> usize {
        usize::from(self.has_up()) + if self.img.is_some() { self.en } else { self.n }
    }
    /// 줄 → 항목 번호 (".." 면 `None`)
    fn item(&self, row: usize) -> Option<usize> {
        let r = row.checked_sub(usize::from(self.has_up()))?;
        (r < if self.img.is_some() { self.en } else { self.n }).then_some(r)
    }
    fn is_marked(&self, row: usize) -> bool {
        row < 256 && self.marks[row / 8] & (1 << (row % 8)) != 0
    }
    fn toggle(&mut self, row: usize) {
        if row < 256 {
            self.marks[row / 8] ^= 1 << (row % 8);
        }
    }
    fn marked_count(&self) -> usize {
        self.marks.iter().map(|b| b.count_ones() as usize).sum()
    }
    fn name(&self, row: usize) -> &str {
        match self.item(row) {
            None => "..",
            Some(r) if self.img.is_some() => self.ents[r].name(),
            Some(r) => self.list.name(usize::from(self.ord[r])),
        }
    }
    fn is_dir(&self, row: usize) -> bool {
        match self.item(row) {
            None => true,
            Some(r) if self.img.is_some() => self.ents[r].is_dir,
            Some(r) => self.list.item(usize::from(self.ord[r])).dir,
        }
    }
    fn size_of(&self, row: usize) -> u64 {
        match self.item(row) {
            None => 0,
            Some(r) if self.img.is_some() => u64::from(self.ents[r].size),
            Some(r) => self.list.item(usize::from(self.ord[r])).size,
        }
    }
    /// 폴더 먼저, 이름 순(대소문자 무시)으로 `ord` 를 만든다
    fn sort(&mut self) {
        self.n = self.list.len().min(self.ord.len());
        for i in 0..self.n {
            self.ord[i] = i as u8;
        }
        for i in 1..self.n {
            let mut j = i;
            while j > 0 && self.before(usize::from(self.ord[j]), usize::from(self.ord[j - 1])) {
                self.ord.swap(j, j - 1);
                j -= 1;
            }
        }
    }
    fn before(&self, a: usize, b: usize) -> bool {
        let (ia, ib) = (self.list.item(a), self.list.item(b));
        if ia.dir != ib.dir {
            return ia.dir;
        }
        let (x, y) = (self.list.name(a), self.list.name(b));
        x.chars()
            .flat_map(char::to_lowercase)
            .lt(y.chars().flat_map(char::to_lowercase))
    }
}

/// 알림 (문구 + 덧붙임 글)
#[derive(Clone, Copy)]
struct Msg {
    s: Option<S>,
    extra: Txt<80>,
    err: bool,
}

/// 입력 상태
enum Mode {
    Normal,
    Rename(TextIn<40>),
    NewDir(TextIn<40>),
}

/// 열 수 있는 디스크 이미지 확장자 (플로피)
/// 부팅 USB 의 기본 폴더 (9.0.23 `FE_STORE`)
const HOME: &str = "Storage Device";

pub fn is_floppy_image(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| {
        ["dsk", "di1", "di2", "360", "720"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

/// 파일 관리자 창
pub struct FileMan<'a> {
    pane: [Pane; 2],
    cur: usize,
    img: [&'a mut [u8]; 2],
    tmp: &'a mut [u8],
    msg: Msg,
    mode: Mode,
    del_armed: bool,
    /// 복사할 곳에 같은 이름이 있어 묻는 중 (그 수와 첫 이름 — 9.0.23 `dc_ask` 2)
    cp_ask: Option<(u32, Txt<NAME_N>)>,
    /// 드라이브 A·B 에 넣어 둔 디스크 이미지의 경로 (빈 글 = 없음)
    mounted: [Txt<{ menu::PATH_MAX }>; 2],
    date: u16,
    time: u16,
    /// 마지막으로 그린 칸의 줄 자리 (마우스 맞춤용)
    geo: [Geo; 2],
    /// 열린 드라이브 풀다운(지금 창)에서 고른 볼륨 번호 (9.0.23 `dc_drv_open`)
    dd: Option<usize>,
    /// 마지막으로 그린 풀다운의 줄 자리 (첫 줄 = 볼륨 `dd_top`)
    dd_geo: Geo,
    dd_top: usize,
    /// 마지막으로 그린 칸의 위치 칸 `(x, y, 폭, 높이)`
    crumb: [(u32, u32, u32, u32); 2],
}

/// 풀다운에 한 번에 보이는 줄 수 (9.0.23 `dd_draw_at`)
const DD_ROWS: usize = 10;

/// 칸 하나의 목록 자리: 줄 사각형의 왼쪽 `x`·폭 `w`, 첫 줄 `y0`·줄 높이 `rh`·보이는 줄 수 `vis`, 표시 칸 끝 `mark` (이 앞을 누르면 Space)
#[derive(Clone, Copy, Default)]
struct Geo {
    x: u32,
    w: u32,
    y0: u32,
    rh: u32,
    vis: usize,
    mark: u32,
}

/// 이미지 한 장을 올릴 수 있는 크기 (9.0.23 `DISK_MAX`)
pub const IMG_MAX: usize = 4 << 20;

fn mf_msg(e: MfError) -> S {
    match e {
        MfError::NoSpace => S::DcNospace,
        MfError::DirFull => S::DcDirfull,
        MfError::Fat16 | MfError::Bad => S::DcBadimg,
    }
}

fn host_msg(r: HostRes) -> S {
    match r {
        HostRes::Ok => S::DcCopied,
        HostRes::ReadOnly => S::FmReadonly,
        HostRes::NoSpace => S::SaveFailNoSpace,
        HostRes::NoFolder => S::DcNofolder,
        HostRes::Fail => S::DcWritefail,
    }
}

impl<'a> FileMan<'a> {
    /// `img_l`·`img_r` = 각 창의 이미지 자리(각 [`IMG_MAX`] 권장), `tmp` = 복사 중간 자리([`TMP_MIN`] 이상 권장). `h` = USB 길. 두 창 모두 부팅 USB 의 기본 폴더(`Storage Device`)에서 시작한다 (9.0.23 `open_disk_copy` — 없으면 만듦)
    pub fn new(
        img_l: &'a mut [u8],
        img_r: &'a mut [u8],
        tmp: &'a mut [u8],
        h: &mut dyn ToolHost,
    ) -> Self {
        let mut fm = Self {
            pane: [Pane::new(), Pane::new()],
            cur: 0,
            img: [img_l, img_r],
            tmp,
            msg: Msg {
                s: None,
                extra: Txt::new(),
                err: false,
            },
            mode: Mode::Normal,
            del_armed: false,
            cp_ask: None,
            mounted: [Txt::new(); 2],
            date: (46 << 9) | (1 << 5) | 1,
            time: 0,
            geo: [Geo::default(); 2],
            dd: None,
            dd_geo: Geo::default(),
            dd_top: 0,
            crumb: [(0, 0, 0, 0); 2],
        };
        let v = h.vol_cur();
        fm.pane[0].vol = v;
        fm.pane[1].vol = v;
        if v == 0 {
            let _ = h.mkdir(HOME);
            let _ = h.mkdir("Storage Device/DISK");
        }
        for p in 0..2 {
            fm.go_home(p, h);
        }
        fm
    }

    /// 창 `p` 를 볼륨의 처음 자리로: 부팅 USB 는 기본 폴더(없으면 맨 위), 다른 USB 는 맨 위
    fn go_home(&mut self, p: usize, h: &mut dyn ToolHost) {
        self.sv(p, h);
        let mut l = Listing::new();
        let home = if self.pane[p].vol == 0 && h.list(HOME, &mut l) {
            HOME
        } else {
            ""
        };
        self.pane[p].path = Txt::from(home);
        self.reload(p, h);
    }

    /// 창 `p` 가 보는 볼륨으로 길을 맞춘다 (`Vol` 의 "지금 고른 볼륨" 은 하나뿐이라 일 하기 전에 고른다)
    fn sv(&self, p: usize, h: &mut dyn ToolHost) {
        h.vol_select(self.pane[p].vol);
    }

    /// 드라이브에 넣어 둔 디스크 이미지: MSX 도 쓰고 있으므로 여기서 열어 고치거나 덮거나 지우면 서로의 내용을 망친다 → 막는다
    pub fn set_mounted(&mut self, a: &str, b: &str) {
        self.mounted = [Txt::from(a), Txt::from(b)];
    }

    fn is_mounted(&self, path: &str) -> bool {
        self.mounted.iter().any(|m| !m.is_empty() && m.as_str().eq_ignore_ascii_case(path))
    }

    /// 지금 복사하면 덮어쓰게 될 것의 수와 첫 이름 (고른 줄만 — 폴더는 합쳐지므로 폴더 하나를 하나로)
    fn clashes(&self) -> Option<(u32, Txt<NAME_N>)> {
        let (p, q) = (self.cur, self.cur ^ 1);
        let any = self.pane[p].marked_count() > 0;
        let mut hit: Option<(u32, Txt<NAME_N>)> = None;
        for row in 0..self.pane[p].rows() {
            let take = if any { self.pane[p].is_marked(row) } else { row == self.pane[p].sel };
            if !take || self.pane[p].item(row).is_none() {
                continue;
            }
            let name = self.pane[p].name(row);
            let mut raw = [0u8; 11];
            mf_make83(name.as_bytes(), &mut raw);
            let has = (0..self.pane[q].rows()).filter(|&r| self.pane[q].item(r).is_some()).any(|r| {
                let n = self.pane[q].name(r);
                if self.pane[q].img.is_some() {
                    let mut o = [0u8; 11];
                    mf_make83(n.as_bytes(), &mut o);
                    o == raw
                } else {
                    n.eq_ignore_ascii_case(name)
                }
            });
            if has {
                hit.get_or_insert((0, Txt::from(name))).0 += 1;
            }
        }
        hit
    }

    /// 새 파일에 찍을 DOS 날짜·시각(시계가 있으면 셸이 넣는다)
    pub fn set_clock(&mut self, date: u16, time: u16) {
        self.date = date;
        self.time = time;
    }

    fn say(&mut self, s: S, extra: &str, err: bool) {
        self.msg = Msg {
            s: Some(s),
            extra: Txt::from(extra),
            err,
        };
    }

    /// 창 `p` 의 목록을 다시 읽는다 (선택은 가능하면 그대로)
    fn reload(&mut self, p: usize, h: &mut dyn ToolHost) {
        self.sv(p, h);
        let pn = &mut self.pane[p];
        pn.marks = [0; 32];
        if let Some(st) = pn.img {
            let size = st.size;
            let dc = st.dc();
            match MsxFat::open(&mut *self.img[p], size) {
                Ok(f) => pn.en = f.list(dc, &mut pn.ents),
                Err(_) => pn.en = 0,
            }
        } else {
            pn.list.all = true;
            let ok = h.list(pn.path.as_str(), &mut pn.list);
            if !ok {
                pn.list.fill(&[]);
                let msg = tr(S::DcReadfail);
                self.msg = Msg {
                    s: None,
                    extra: Txt::from(msg),
                    err: true,
                };
            }
            let pn = &mut self.pane[p];
            pn.sort();
        }
        let pn = &mut self.pane[p];
        pn.shown = true;
        let rows = pn.rows();
        if pn.sel >= rows {
            pn.sel = rows.saturating_sub(1);
        }
    }

    /// 지금 창의 드라이브 풀다운을 연다. 이미지 안을 보는 창은 안 열림 (9.0.23 `!DCI(p)`)
    fn dd_open(&mut self, h: &mut dyn ToolHost) {
        let pn = &self.pane[self.cur];
        if pn.img.is_none() && h.vol_count() > 0 {
            self.dd = Some(pn.vol.min(h.vol_count() - 1));
        }
    }

    /// 풀다운에서 고른 볼륨의 처음 자리로 (부팅 USB = 기본 폴더)
    fn dd_apply(&mut self, h: &mut dyn ToolHost) {
        let Some(v) = self.dd.take() else { return };
        let p = self.cur;
        self.msg = Msg {
            s: None,
            extra: Txt::new(),
            err: false,
        };
        let pn = &mut self.pane[p];
        pn.vol = v;
        pn.sel = 0;
        pn.top = 0;
        self.go_home(p, h);
    }

    /// 지금 창의 현재 줄이 가리키는 이름
    fn cur_name(&self) -> Txt<NAME_N> {
        let p = &self.pane[self.cur];
        Txt::from(p.name(p.sel))
    }

    /// 창 `p` 의 USB 경로에 이름을 붙인다
    fn usb_join(&self, p: usize, name: &str) -> Option<Txt<PATH_N>> {
        let mut out = [0u8; io_svc::PATH_MAX];
        let n = menu::join(self.pane[p].path.as_str(), name, &mut out)?;
        Some(Txt::from(core::str::from_utf8(&out[..n]).ok()?))
    }

    /// 열린 이미지를 USB 의 이미지 파일에 되쓴다. 실패하면 이유를 알리고 `dirty` 를 남긴다
    fn save_image(&mut self, p: usize, h: &mut dyn ToolHost) -> bool {
        let Some(st) = self.pane[p].img else {
            return true;
        };
        h.vol_select(st.vol);
        let r = h.write_all(st.path.as_str(), &self.img[p][..st.size as usize]);
        if r == HostRes::Ok {
            if let Some(s) = self.pane[p].img.as_mut() {
                s.dirty = false;
            }
            true
        } else {
            if let Some(s) = self.pane[p].img.as_mut() {
                s.dirty = true;
            }
            let why = tr(host_msg(r));
            let mut t = Txt::<80>::new();
            t.push(why);
            self.msg = Msg {
                s: Some(S::DcSavefail),
                extra: t,
                err: true,
            };
            false
        }
    }

    /// 이미지 파일을 연다
    fn open_image(&mut self, p: usize, name: &str, h: &mut dyn ToolHost) {
        self.sv(p, h);
        let Some(path) = self.usb_join(p, name) else {
            self.say(S::DcReadfail, "", true);
            return;
        };
        let other = self.pane[p ^ 1].img.is_some_and(|s| s.vol == self.pane[p].vol && s.path.as_str().eq_ignore_ascii_case(path.as_str()));
        if other || self.is_mounted(path.as_str()) {
            // 같은 이미지를 두 곳에서 고치면 나중에 저장한 쪽이 앞의 것을 지운다
            let t = match (other, lang::get()) {
                (true, 0) => "반대쪽 창에 열려 있는 이미지입니다",
                (true, 2) => "反対側で開いているイメージです",
                (true, _) => "This image is open in the other pane",
                (false, 0) => "드라이브에 넣어 둔 디스크입니다. 먼저 꺼내세요",
                (false, 2) => "ドライブに入っているディスクです。先に取り出してください",
                (false, _) => "This disk is in a drive. Eject it first",
            };
            self.msg = Msg { s: None, extra: Txt::from(t), err: true };
            return;
        }
        let Some(size) = h.size(path.as_str()) else {
            self.say(S::DcReadfail, name, true);
            return;
        };
        if size < 4096 || size as usize > self.img[p].len() {
            self.say(S::DcBadimg, name, true);
            return;
        }
        if !h.read_all(
            path.as_str(),
            size as usize,
            &mut self.img[p][..size as usize],
        ) {
            self.say(S::DcReadfail, name, true);
            return;
        }
        if MsxFat::open(&mut *self.img[p], size as u32).is_err() {
            self.say(S::DcBadimg, name, true);
            return;
        }
        let pn = &mut self.pane[p];
        pn.img = Some(ImgState {
            vol: pn.vol,
            path,
            size: size as u32,
            dirty: false,
            stack: [0; 8],
            depth: 0,
        });
        pn.sel = 0;
        pn.top = 0;
        self.reload(p, h);
    }

    /// 한 칸 위로 (이미지 안 → 위 폴더 → 이미지 닫기 → USB 위 폴더)
    fn go_up(&mut self, p: usize, h: &mut dyn ToolHost) {
        let pn = &mut self.pane[p];
        let mut closed = false;
        if let Some(st) = pn.img.as_mut() {
            if st.depth > 0 {
                st.depth -= 1;
            } else {
                closed = true;
            }
        } else if !pn.path.is_empty() {
            let par = menu::parent_dir(pn.path.as_str());
            pn.path = Txt::from(par);
        } else {
            return;
        }
        if closed {
            if self.pane[p].img.is_some_and(|s| s.dirty) && !self.save_image(p, h) {
                return; // 저장하지 못했으면 닫지 않는다 (알림은 save_image 가)
            }
            self.pane[p].img = None;
        }
        self.pane[p].sel = 0;
        self.pane[p].top = 0;
        self.reload(p, h);
    }

    fn enter(&mut self, p: usize, h: &mut dyn ToolHost) {
        let row = self.pane[p].sel;
        let name = Txt::<NAME_N>::from(self.pane[p].name(row));
        if self.pane[p].item(row).is_none() {
            self.go_up(p, h);
            return;
        }
        if self.pane[p].is_dir(row) {
            if self.pane[p].img.is_some() {
                let clus = self.pane[p].ents[self.pane[p].item(row).unwrap_or(0)].clus;
                if let Some(st) = self.pane[p].img.as_mut()
                    && st.depth < st.stack.len()
                {
                    st.stack[st.depth] = clus;
                    st.depth += 1;
                }
            } else {
                match self.usb_join(p, name.as_str()) {
                    Some(np) => self.pane[p].path = np,
                    None => {
                        self.say(S::DcReadfail, name.as_str(), true);
                        return;
                    }
                }
            }
            self.pane[p].sel = 0;
            self.pane[p].top = 0;
            self.reload(p, h);
        } else if self.pane[p].img.is_none() && is_floppy_image(name.as_str()) {
            self.open_image(p, name.as_str(), h);
        }
    }

    // ---- 복사

    /// 원본 하나를 작업 버퍼에 읽는다. 돌려주는 것 = 바이트 수 (실패는 알림 문구)
    fn read_src(&mut self, p: usize, row: usize, h: &mut dyn ToolHost) -> Result<usize, S> {
        self.sv(p, h);
        let item = self.pane[p].item(row).ok_or(S::DcReadfail)?;
        if self.pane[p].img.is_some() {
            let e = self.pane[p].ents[item];
            if e.size as usize > self.tmp.len() {
                return Err(S::DcToobig);
            }
            let size = self.pane[p].img.map_or(0, |s| s.size);
            let f = MsxFat::open(&mut *self.img[p], size).map_err(mf_msg)?;
            Ok(f.read(&e, &mut self.tmp[..e.size as usize]))
        } else {
            let name = Txt::<NAME_N>::from(self.pane[p].name(row));
            let path = self.usb_join(p, name.as_str()).ok_or(S::DcReadfail)?;
            let size = h.size(path.as_str()).ok_or(S::DcReadfail)? as usize;
            if size > self.tmp.len() {
                return Err(S::DcToobig);
            }
            if size > 0 && !h.read_all(path.as_str(), size, &mut self.tmp[..size]) {
                return Err(S::DcReadfail);
            }
            Ok(size)
        }
    }

    /// 작업 버퍼의 `n` 바이트를 창 `q` 의 지금 폴더에 `name` 으로 쓴다
    fn write_dst(&mut self, q: usize, name: &str, n: usize, h: &mut dyn ToolHost) -> Result<(), S> {
        self.sv(q, h);
        if let Some(st) = self.pane[q].img {
            let mut raw = [0u8; 11];
            mf_make83(name.as_bytes(), &mut raw);
            let (d, t) = (self.date, self.time);
            let mut f = MsxFat::open(&mut *self.img[q], st.size).map_err(mf_msg)?;
            f.write(st.dc(), &raw, &self.tmp[..n], d, t)
                .map_err(mf_msg)?;
            if let Some(s) = self.pane[q].img.as_mut() {
                s.dirty = true;
            }
            Ok(())
        } else {
            if !h.can_write() {
                return Err(S::FmReadonly);
            }
            let path = self.usb_join(q, name).ok_or(S::DcWritefail)?;
            if self.is_mounted(path.as_str()) {
                return Err(S::DcWritefail);
            }
            match h.write_all(path.as_str(), &self.tmp[..n]) {
                HostRes::Ok => Ok(()),
                r => Err(host_msg(r)),
            }
        }
    }

    /// 창 `q` 에 폴더 `name` 을 만들고 그 안으로 들어간다 (이미지는 폴더 클러스터, USB 는 경로) — 되돌리는 값은 `leave_dst`
    fn enter_dst_dir(&mut self, q: usize, name: &str, h: &mut dyn ToolHost) -> Result<(), S> {
        self.sv(q, h);
        if let Some(st) = self.pane[q].img {
            let mut raw = [0u8; 11];
            mf_make83(name.as_bytes(), &mut raw);
            let (d, t) = (self.date, self.time);
            let mut f = MsxFat::open(&mut *self.img[q], st.size).map_err(mf_msg)?;
            let c = f.mkdir(st.dc(), &raw, d, t).map_err(mf_msg)?;
            let s = self.pane[q].img.as_mut().ok_or(S::DcBadimg)?;
            if s.depth >= s.stack.len() {
                return Err(S::DcInside);
            }
            s.stack[s.depth] = c;
            s.depth += 1;
            s.dirty = true;
            Ok(())
        } else {
            if !h.can_write() {
                return Err(S::FmReadonly);
            }
            let path = self.usb_join(q, name).ok_or(S::DcWritefail)?;
            match h.mkdir(path.as_str()) {
                HostRes::Ok => {}
                r => return Err(host_msg(r)),
            }
            self.pane[q].path = path;
            Ok(())
        }
    }

    fn leave_dst_dir(&mut self, q: usize) {
        let pn = &mut self.pane[q];
        if let Some(s) = pn.img.as_mut() {
            s.depth = s.depth.saturating_sub(1);
        } else {
            let par = menu::parent_dir(pn.path.as_str());
            pn.path = Txt::from(par);
        }
    }

    /// 원본 창 `p` 의 폴더 안을 들여다보는 목록 한 장 (복사·지우기 재귀용)
    fn children(&mut self, p: usize, h: &mut dyn ToolHost, out: &mut Kids) -> bool {
        self.sv(p, h);
        out.n = 0;
        out.over = false;
        if let Some(st) = self.pane[p].img {
            let Ok(f) = MsxFat::open(&mut *self.img[p], st.size) else {
                return false;
            };
            let mut ents = [MfEntry::zero(); IMG_ENTS];
            let n = f.list(st.dc(), &mut ents);
            for e in &ents[..n] {
                out.push(e.name(), e.is_dir, u64::from(e.size), e.clus);
            }
            true
        } else {
            let mut l = Listing::new();
            l.all = true;
            if !h.list(self.pane[p].path.as_str(), &mut l) {
                return false;
            }
            for i in 0..l.len() {
                out.push(l.name(i), l.item(i).dir, l.item(i).size, 0);
            }
            true
        }
    }

    /// 원본 창 `p` 의 현재 폴더 안으로 들어간다 / 나온다 (재귀용)
    fn src_enter(&mut self, p: usize, name: &str, clus: u16) -> bool {
        if let Some(s) = self.pane[p].img.as_mut() {
            if s.depth >= s.stack.len() {
                return false;
            }
            s.stack[s.depth] = clus;
            s.depth += 1;
            true
        } else {
            match self.usb_join(p, name) {
                Some(np) => {
                    self.pane[p].path = np;
                    true
                }
                None => false,
            }
        }
    }

    /// 항목 하나를 (파일이면 그대로, 폴더면 안까지) 복사한다. 건너뛴 수를 `skipped` 에 센다
    #[allow(clippy::too_many_arguments)]
    fn copy_one(
        &mut self,
        p: usize,
        q: usize,
        name: &str,
        is_dir: bool,
        clus: u16,
        row_hint: Option<usize>,
        h: &mut dyn ToolHost,
        depth: usize,
        done: &mut u32,
    ) -> Result<(), S> {
        if !is_dir {
            let row = match row_hint {
                Some(r) => r,
                None => self.find_row(p, name).ok_or(S::DcReadfail)?,
            };
            let n = self.read_src(p, row, h)?;
            self.write_dst(q, name, n, h)?;
            *done += 1;
            return Ok(());
        }
        if depth >= MAX_DEPTH {
            return Err(S::DcInside);
        }
        self.enter_dst_dir(q, name, h)?;
        let mut kids = Kids::new();
        let entered = self.src_enter(p, name, clus);
        let mut res = Err(S::DcReadfail);
        if entered {
            if self.children(p, h, &mut kids) {
                res = if kids.over { Err(S::DcToobig) } else { Ok(()) };
                for i in 0..kids.n {
                    if res.is_err() {
                        break;
                    }
                    res = self.copy_child(
                        p,
                        q,
                        kids.name(i),
                        kids.dir[i],
                        kids.clus[i],
                        &kids,
                        i,
                        h,
                        depth + 1,
                        done,
                    );
                }
            }
            self.leave_dst_dir(p); // 원본 창을 부모로
        }
        self.leave_dst_dir(q);
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn copy_child(
        &mut self,
        p: usize,
        q: usize,
        name: &str,
        is_dir: bool,
        clus: u16,
        kids: &Kids,
        i: usize,
        h: &mut dyn ToolHost,
        depth: usize,
        done: &mut u32,
    ) -> Result<(), S> {
        if is_dir {
            return self.copy_one(p, q, name, true, clus, None, h, depth, done);
        }
        // 파일: 원본 폴더(이미 안으로 들어가 있음)에서 읽는다
        let n = self.read_named(p, name, kids.size[i], h)?;
        self.write_dst(q, name, n, h)?;
        *done += 1;
        Ok(())
    }

    /// 현재 폴더(창 `p` 가 가리키는)의 `name` 파일을 작업 버퍼에 읽는다
    fn read_named(
        &mut self,
        p: usize,
        name: &str,
        size: u64,
        h: &mut dyn ToolHost,
    ) -> Result<usize, S> {
        self.sv(p, h);
        if let Some(st) = self.pane[p].img {
            let f = MsxFat::open(&mut *self.img[p], st.size).map_err(mf_msg)?;
            let mut ents = [MfEntry::zero(); IMG_ENTS];
            let n = f.list(st.dc(), &mut ents);
            let e = ents[..n]
                .iter()
                .find(|e| e.name() == name)
                .ok_or(S::DcReadfail)?;
            if e.size as usize > self.tmp.len() {
                return Err(S::DcToobig);
            }
            Ok(f.read(e, &mut self.tmp[..e.size as usize]))
        } else {
            let path = self.usb_join(p, name).ok_or(S::DcReadfail)?;
            let size = size as usize;
            if size > self.tmp.len() {
                return Err(S::DcToobig);
            }
            if size > 0 && !h.read_all(path.as_str(), size, &mut self.tmp[..size]) {
                return Err(S::DcReadfail);
            }
            Ok(size)
        }
    }

    /// 창 `p` 에서 이름이 `name` 인 줄
    fn find_row(&self, p: usize, name: &str) -> Option<usize> {
        let pn = &self.pane[p];
        (0..pn.rows()).find(|&r| pn.item(r).is_some() && pn.name(r) == name)
    }

    /// F5: 고른 것(없으면 커서 줄)을 반대쪽 창의 지금 폴더로 복사한다
    fn copy(&mut self, h: &mut dyn ToolHost) {
        let (p, q) = (self.cur, self.cur ^ 1);
        // 양쪽이 같은 USB 폴더면 의미 없음
        if self.pane[p].img.is_none()
            && self.pane[q].img.is_none()
            && self.pane[p].path.as_str() == self.pane[q].path.as_str()
        {
            self.say(S::DcSamedir, "", true);
            return;
        }
        let rows = self.pane[p].rows();
        let marked = self.pane[p].marked_count();
        let mut done = 0u32;
        let mut err: Option<(S, Txt<NAME_N>)> = None;
        for row in 0..rows {
            let take = if marked > 0 {
                self.pane[p].is_marked(row)
            } else {
                row == self.pane[p].sel
            };
            if !take || self.pane[p].item(row).is_none() {
                continue;
            }
            let name = Txt::<NAME_N>::from(self.pane[p].name(row));
            let is_dir = self.pane[p].is_dir(row);
            let clus = self.pane[p]
                .item(row)
                .filter(|_| self.pane[p].img.is_some())
                .map_or(0, |r| self.pane[p].ents[r].clus);
            // 폴더를 자기 안으로 복사하는 일을 막는다 (USB 끼리)
            if is_dir && self.pane[p].img.is_none() && self.pane[q].img.is_none() {
                let src = self.usb_join(p, name.as_str());
                if let Some(s) = src {
                    let d = self.pane[q].path.as_str();
                    if d == s.as_str()
                        || (d.starts_with(s.as_str()) && d.as_bytes().get(s.len()) == Some(&b'/'))
                    {
                        err = Some((S::DcInside, name));
                        break;
                    }
                }
            }
            if let Err(e) = self.copy_one(
                p,
                q,
                name.as_str(),
                is_dir,
                clus,
                Some(row),
                h,
                0,
                &mut done,
            ) {
                err = Some((e, name));
                break;
            }
        }
        // 이미지가 바뀌었으면 USB 에 되쓴다
        let mut saved_ok = true;
        if self.pane[q].img.is_some_and(|s| s.dirty) {
            saved_ok = self.save_image(q, h);
        }
        self.reload(q, h);
        self.pane[p].marks = [0; 32];
        if let Some((e, n)) = err {
            self.say(e, n.as_str(), true);
        } else if saved_ok {
            let mut t = Txt::<80>::new();
            t.num(u64::from(done)).push(tr(S::DcFiles));
            self.msg = Msg {
                s: Some(S::DcCopied),
                extra: t,
                err: false,
            };
        }
    }

    // ---- 지우기

    fn delete_one(
        &mut self,
        p: usize,
        name: &str,
        is_dir: bool,
        clus: u16,
        h: &mut dyn ToolHost,
        depth: usize,
    ) -> Result<(), S> {
        self.sv(p, h);
        if is_dir {
            if depth >= MAX_DEPTH {
                return Err(S::DcDelFail);
            }
            let mut kids = Kids::new();
            let entered = self.src_enter(p, name, clus);
            let mut res = Err(S::DcReadfail);
            if entered {
                if self.children(p, h, &mut kids) {
                    res = if kids.over { Err(S::DcToobig) } else { Ok(()) };
                    for i in 0..kids.n {
                        if res.is_err() {
                            break;
                        }
                        res = self.delete_one(
                            p,
                            kids.name(i),
                            kids.dir[i],
                            kids.clus[i],
                            h,
                            depth + 1,
                        );
                    }
                }
                self.leave_dst_dir(p);
            }
            res?;
        }
        if let Some(st) = self.pane[p].img {
            let mut ents = [MfEntry::zero(); IMG_ENTS];
            let mut f = MsxFat::open(&mut *self.img[p], st.size).map_err(mf_msg)?;
            let n = f.list(st.dc(), &mut ents);
            let e = *ents[..n]
                .iter()
                .find(|e| e.name() == name)
                .ok_or(S::DcDelFail)?;
            f.delete(&e).map_err(|_| S::DcDelFail)?;
            if let Some(s) = self.pane[p].img.as_mut() {
                s.dirty = true;
            }
            Ok(())
        } else {
            if !h.can_remove() {
                return Err(S::FmReadonly);
            }
            let path = self.usb_join(p, name).ok_or(S::DcDelFail)?;
            if self.is_mounted(path.as_str()) {
                return Err(S::DcDelFail); // MSX 가 쓰고 있는 디스크
            }
            match h.remove(path.as_str()) {
                HostRes::Ok => Ok(()),
                HostRes::ReadOnly => Err(S::FmReadonly),
                _ => Err(S::DcDelFail),
            }
        }
    }

    /// Del 두 번째: 고른 것을 지운다
    fn delete(&mut self, h: &mut dyn ToolHost) {
        let p = self.cur;
        let rows = self.pane[p].rows();
        let marked = self.pane[p].marked_count();
        let mut n = 0u32;
        let mut err: Option<(S, Txt<NAME_N>)> = None;
        // 이름·종류를 먼저 모은다 (지우면서 줄이 바뀜)
        let mut list = Kids::new();
        for row in 0..rows {
            let take = if marked > 0 {
                self.pane[p].is_marked(row)
            } else {
                row == self.pane[p].sel
            };
            if take && let Some(r) = self.pane[p].item(row) {
                let clus = if self.pane[p].img.is_some() {
                    self.pane[p].ents[r].clus
                } else {
                    0
                };
                list.push(self.pane[p].name(row), self.pane[p].is_dir(row), 0, clus);
            }
        }
        for i in 0..list.n {
            if let Err(e) = self.delete_one(p, list.name(i), list.dir[i], list.clus[i], h, 0) {
                err = Some((e, Txt::from(list.name(i))));
                break;
            }
            n += 1;
        }
        if self.pane[p].img.is_some_and(|s| s.dirty) {
            self.save_image(p, h);
        }
        self.reload(p, h);
        let other = p ^ 1;
        if self.pane[other].img.is_none() && self.pane[p].img.is_none() {
            self.reload(other, h);
        }
        if let Some((e, nm)) = err {
            self.say(e, nm.as_str(), true);
        } else if !self.msg.err {
            let mut t = Txt::<80>::new();
            t.num(u64::from(n)).push(tr(S::DcFiles));
            self.msg = Msg {
                s: Some(S::DcDeleted),
                extra: t,
                err: false,
            };
        }
    }

    // ---- 이름 바꾸기·새 폴더

    fn do_rename(&mut self, new: &str, h: &mut dyn ToolHost) {
        let pv = self.cur;
        self.sv(pv, h);
        let p = self.cur;
        let row = self.pane[p].sel;
        let Some(item) = self.pane[p].item(row) else {
            return;
        };
        let old = Txt::<NAME_N>::from(self.pane[p].name(row));
        if new.is_empty() || new == old.as_str() {
            return;
        }
        if let Some(st) = self.pane[p].img {
            let e = self.pane[p].ents[item];
            let mut raw = [0u8; 11];
            let lossy = mf_make83(new.as_bytes(), &mut raw);
            let r = match MsxFat::open(&mut *self.img[p], st.size) {
                Ok(mut f) => f.rename(st.dc(), &e, &raw).map_err(|_| S::DcExists),
                Err(_) => Err(S::DcBadimg),
            };
            match r {
                Ok(()) => {
                    if let Some(s) = self.pane[p].img.as_mut() {
                        s.dirty = true;
                    }
                    self.save_image(p, h);
                    self.reload(p, h);
                    if !self.msg.err {
                        self.say(if lossy { S::DcRenamed } else { S::DcRenOk }, "", false);
                    }
                }
                Err(e) => self.say(e, "", true),
            }
        } else {
            // USB: 새 이름으로 복사한 뒤 옛것을 지운다 (이 길로 쓰고 지울 수 있을 때만, 파일만)
            let used = self.usb_join(p, old.as_str()).is_some_and(|o| self.is_mounted(o.as_str()));
            if used || self.pane[p].is_dir(row) || !h.can_write() || !h.can_remove() {
                self.say(
                    if h.can_write() {
                        S::DcRenFail
                    } else {
                        S::FmReadonly
                    },
                    "",
                    true,
                );
                return;
            }
            let Some(np) = self.usb_join(p, new) else {
                self.say(S::DcRenFail, "", true);
                return;
            };
            if h.size(np.as_str()).is_some() {
                self.say(S::DcExists, new, true);
                return;
            }
            let n = match self.read_src(p, row, h) {
                Ok(n) => n,
                Err(e) => {
                    self.say(e, old.as_str(), true);
                    return;
                }
            };
            if let Err(e) = self.write_dst(p, new, n, h) {
                self.say(e, new, true);
                return;
            }
            let Some(op) = self.usb_join(p, old.as_str()) else {
                return;
            };
            if h.remove(op.as_str()) != HostRes::Ok {
                self.say(S::DcRenFail, old.as_str(), true);
            } else {
                self.say(S::DcRenOk, "", false);
            }
            self.reload(p, h);
        }
    }

    fn do_mkdir(&mut self, name: &str, h: &mut dyn ToolHost) {
        let pv = self.cur;
        self.sv(pv, h);
        if name.is_empty() {
            return;
        }
        let p = self.cur;
        let r = self.enter_dst_dir(p, name, h);
        match r {
            Ok(()) => {
                self.leave_dst_dir(p);
                if self.pane[p].img.is_some() {
                    self.save_image(p, h);
                }
                self.reload(p, h);
                if !self.msg.err {
                    self.say(S::DirMade, name, false);
                }
            }
            Err(e) => self.say(if e == S::DcCopied { S::DirMkfail } else { e }, name, true),
        }
    }
}

/// 폴더 안 항목의 이름·종류를 담아 두는 작은 목록 (재귀용)
struct Kids {
    n: usize,
    /// 담지 못한 항목이 있음 (너무 많거나 이름이 김) — 부르는 쪽이 오류로 알린다
    over: bool,
    names: [[u8; 48]; KIDS],
    nlen: [u8; KIDS],
    dir: [bool; KIDS],
    size: [u64; KIDS],
    clus: [u16; KIDS],
}

const KIDS: usize = 160;

impl Kids {
    fn new() -> Self {
        Self {
            n: 0,
            over: false,
            names: [[0; 48]; KIDS],
            nlen: [0; KIDS],
            dir: [false; KIDS],
            size: [0; KIDS],
            clus: [0; KIDS],
        }
    }
    fn push(&mut self, name: &str, dir: bool, size: u64, clus: u16) {
        if self.n >= KIDS || name.len() > 48 {
            self.over = true;
            return;
        }
        let i = self.n;
        self.names[i][..name.len()].copy_from_slice(name.as_bytes());
        self.nlen[i] = name.len() as u8;
        self.dir[i] = dir;
        self.size[i] = size;
        self.clus[i] = clus;
        self.n += 1;
    }
    fn name(&self, i: usize) -> &str {
        core::str::from_utf8(&self.names[i][..usize::from(self.nlen[i])]).unwrap_or("")
    }
}

/// 새 모양 (시안 `Manager.dc.html`)
impl FileMan<'_> {
    fn draw_new(&mut self, c: &mut Canvas<'_>, host: &dyn ToolHost) {
        use crate::browse_ui::{
            ACC, BADTXT, CARD, DARK, FAINT, FILE, FOLDER, ICON_DOWN, ICON_FILE, ICON_FOLDER, LINE,
            MUTED, OK, Scale, TEXT as FG, bar, boxed, draw_drives, icon,
        };
        use crate::status::rrect;
        use crate::ui_edit::{RED, frame_keys, popup, sel_row, status_line};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let fr = frame_keys(c, k, 1056, 780, tr(S::DcTitle), "", "", tr(S::DcKeys));
        let (x0, gap) = (fr.x + p(17), p(16));
        let pw = fr.w.saturating_sub(p(34) + gap) / 2;
        let top = fr.body_y + p(16);
        let mut bottom = fr.cmd_y.saturating_sub(p(16));
        // 알림 줄 (글 입력·지우기 확인은 위에 뜨는 상자)
        let mut line = Txt::<200>::new();
        if matches!(self.mode, Mode::Normal) && !self.del_armed {
            if let Some(sm) = self.msg.s {
                line.push(tr(sm));
                if !self.msg.extra.is_empty() {
                    line.push(": ");
                }
            }
            line.push(self.msg.extra.as_str());
        }
        if !line.is_empty() {
            bottom = bottom.saturating_sub(p(40));
            status_line(
                c,
                k,
                x0,
                bottom + p(8),
                2 * pw + gap,
                line.as_str(),
                if self.msg.err { BADTXT } else { OK },
            );
        }
        let ph = bottom.saturating_sub(top);
        for i in 0..2usize {
            let px = x0 + i as u32 * (pw + gap);
            let on = i == self.cur;
            let back = if on { CARD } else { [0x1b, 0x21, 0x45] };
            boxed(
                c,
                px,
                top,
                pw,
                ph,
                p(12),
                t,
                if on { ACC } else { LINE },
                back,
            );
            let (ix, iw) = (px + p(15), pw.saturating_sub(p(30)));
            let mut head = Txt::<160>::new();
            let mut crumb = Txt::<160>::new();
            let img = self.pane[i].img;
            match img {
                Some(st) => {
                    head.push(if i == 0 { "LEFT " } else { "RIGHT " })
                        .push(tr(S::DcImage));
                    crumb.push(st.path.as_str());
                    for &d in &st.stack[..st.depth] {
                        crumb.push("/").num(u64::from(d));
                    }
                }
                None => {
                    head.push(if i == 0 { "LEFT USB" } else { "RIGHT USB" });
                    if host.vol_count() > 1 {
                        head.push(" ").push(host.vol_name(self.pane[i].vol));
                    }
                    crumb.push(self.pane[i].path.as_str());
                }
            }
            uifont::draw(
                c,
                Face::Semi,
                ix,
                top + p(12),
                p(22),
                head.as_str(),
                p(15),
                if on { ACC } else { MUTED },
                iw,
            );
            // 위치 칸: USB 면 아래 화살표(드라이브 풀다운), 조각 사이 ›, 마지막 조각은 호박색
            let (cy, ch) = (top + p(44), p(30));
            rrect(c, ix, cy, iw, ch, p(7), DARK);
            self.crumb[i] = (ix, cy, iw, ch);
            let end = ix + iw - p(10);
            let mut rx = ix + p(10);
            if img.is_none() {
                icon(c, rx, cy + (ch - p(14)) / 2, p(14), &ICON_DOWN, ACC);
                rx += p(20);
            }
            let s = crumb.as_str();
            if s.is_empty() {
                uifont::draw(
                    c,
                    Face::Regular,
                    rx,
                    cy,
                    ch,
                    "/",
                    p(12),
                    ACC,
                    end.saturating_sub(rx),
                );
            } else {
                // 넘치면 앞 조각부터 … 로 줄인다
                let mut from = 0;
                let width_from = |from: usize| {
                    s[from..]
                        .split('/')
                        .map(|a| uifont::width(Face::Regular, a, p(12)) + p(18))
                        .sum::<u32>()
                };
                while width_from(from) + p(24) > end.saturating_sub(rx) {
                    let Some(q) = s[from..].find('/') else { break };
                    from += q + 1;
                }
                if from > 0 {
                    rx +=
                        uifont::draw(c, Face::Regular, rx, cy, ch, "…", p(12), FAINT, p(20)) + p(6);
                }
                let mut parts = s[from..].split('/').peekable();
                let mut first = from == 0;
                while let Some(part) = parts.next() {
                    if !first {
                        rx += uifont::draw(c, Face::Regular, rx, cy, ch, "›", p(12), FAINT, p(12))
                            + p(6);
                    }
                    first = false;
                    let color = if parts.peek().is_none() { ACC } else { FG };
                    rx += uifont::draw(
                        c,
                        Face::Regular,
                        rx,
                        cy,
                        ch,
                        part,
                        p(12),
                        color,
                        end.saturating_sub(rx),
                    ) + p(6);
                }
            }
            let ly0 = cy + ch + p(10);
            let foot_h = p(32);
            let rh = p(36).max(1);
            let fy = (top + ph).saturating_sub(foot_h + p(14));
            let vis = (fy.saturating_sub(ly0 + p(6)) / rh).max(1) as usize;
            self.geo[i] = Geo {
                x: ix,
                w: iw,
                y0: ly0,
                rh,
                vis,
                mark: ix + p(14),
            };
            let rows = self.pane[i].rows();
            let pn = &mut self.pane[i];
            if pn.sel >= rows {
                pn.sel = rows.saturating_sub(1);
            }
            if pn.sel < pn.top {
                pn.top = pn.sel;
            }
            if pn.sel >= pn.top + vis {
                pn.top = pn.sel + 1 - vis;
            }
            let pn = &self.pane[i];
            for v in 0..vis.min(rows.saturating_sub(pn.top)) {
                let r = pn.top + v;
                let ry = ly0 + v as u32 * rh;
                let cur = r == pn.sel;
                if cur {
                    if on {
                        sel_row(c, k, ix, ry, iw, rh);
                    } else {
                        rrect(c, ix, ry, iw, rh, p(8), [0x2a, 0x32, 0x62]);
                    }
                }
                let dir = pn.is_dir(r);
                let marked = pn.is_marked(r);
                let is = p(17);
                let (segs, col): (&[[i32; 4]], _) = if dir {
                    (&ICON_FOLDER, FOLDER)
                } else {
                    (&ICON_FILE, FILE)
                };
                icon(c, ix + p(14), ry + (rh - is) / 2, is, segs, col);
                let sz = size_text(pn.size_of(r));
                let right = if pn.item(r).is_none() || dir {
                    ""
                } else {
                    sz.as_str()
                };
                let rw = uifont::width(Face::Mono, right, p(12));
                let tx = ix + p(14) + is + p(10);
                let mut left = Txt::<80>::new();
                if marked {
                    left.push("* ");
                }
                left.push(pn.name(r));
                let color = if marked {
                    OK
                } else if cur && on {
                    ACC
                } else {
                    FG
                };
                uifont::draw(
                    c,
                    if cur && on { Face::Semi } else { Face::Regular },
                    tx,
                    ry,
                    rh,
                    left.as_str(),
                    p(14),
                    color,
                    (ix + iw).saturating_sub(tx + rw + p(20)),
                );
                if rw > 0 {
                    uifont::draw(
                        c,
                        Face::Mono,
                        ix + iw - p(10) - rw,
                        ry,
                        rh,
                        right,
                        p(12),
                        MUTED,
                        rw,
                    );
                }
            }
            bar(
                c,
                k,
                px + pw - p(10),
                ly0,
                vis as u32 * rh,
                pn.top,
                vis,
                rows,
            );
            // 칸 아래 상태 줄
            rrect(c, ix, fy, iw, foot_h, p(7), DARK);
            let mut st = Txt::<64>::new();
            st.num(rows as u64)
                .push(if lang::get() == 0 {
                    "개 항목 / "
                } else {
                    " items / "
                })
                .num(pn.marked_count() as u64)
                .push(if lang::get() == 0 {
                    "개 선택"
                } else {
                    " marked"
                });
            let sw = uifont::width(Face::Regular, st.as_str(), p(12));
            uifont::draw(
                c,
                Face::Regular,
                ix + p(10),
                fy,
                foot_h,
                pn.name(pn.sel),
                p(12),
                FG,
                iw.saturating_sub(sw + p(32)),
            );
            uifont::draw(
                c,
                Face::Regular,
                ix + iw - p(10) - sw,
                fy,
                foot_h,
                st.as_str(),
                p(12),
                MUTED,
                sw,
            );
        }
        if let Some(sel) = self.dd {
            let name = |v: usize| {
                let n = host.vol_name(v);
                if n.is_empty() { "USB" } else { n }
            };
            let (x, y, w, rh, top, vis) = draw_drives(
                c,
                self.crumb[self.cur],
                host.vol_count(),
                &name,
                sel,
                self.pane[self.cur].vol,
                DD_ROWS,
            );
            self.dd_top = top;
            self.dd_geo = Geo {
                x,
                w,
                y0: y,
                rh,
                vis,
                mark: 0,
            };
        }
        match &self.mode {
            Mode::Rename(ti) => popup(c, k, ACC, tr(S::DcRenTitle), Some(ti.as_str())),
            Mode::NewDir(ti) => popup(c, k, ACC, tr(S::DirNewdir), Some(ti.as_str())),
            Mode::Normal if self.del_armed => popup(c, k, RED, tr(S::DcDelAsk), None),
            Mode::Normal if self.cp_ask.is_some() => {
                let (n, name) = self.cp_ask.unwrap_or((0, Txt::new()));
                let mut t = Txt::<NAME_N>::new();
                if n == 1 {
                    t.push(name.as_str());
                } else {
                    t.num(u64::from(n)).push(match lang::get() {
                        0 => "개 항목이 이미 있습니다",
                        2 => "件がすでにあります",
                        _ => " items already exist",
                    });
                }
                popup(
                    c,
                    k,
                    RED,
                    match lang::get() {
                        0 => "덮어쓸까요?  Enter 덮어쓰기   Esc 취소",
                        2 => "上書きしますか？  Enter 上書き   Esc 取消",
                        _ => "Overwrite?  Enter Overwrite   Esc Cancel",
                    },
                    Some(t.as_str()),
                );
            }
            Mode::Normal => {}
        }
    }
}

impl ToolWin for FileMan<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::FILES
    }
    /// 9.0.23 `fe_sys.inc` 파일 관리자: 화면 가득한 카드 안에 두 칸(고른 칸은 강조 테두리), 칸마다 제목·경로 줄·폴더/파일 그림이 있는 목록·아래 상태 줄, 맨 아래 키 칩 줄
    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        host: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c, host);
            return (0, 0, c.w, c.h);
        }
        let ui = Ui::new(f, sc);
        let (lh, s) = (ui.lh(), sc);
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let b = ui.card(c, o.x, o.y, o.w, o.h, tr(S::DcTitle), "", "");
        let pad = 14 * s;
        let top = b.y + 8 * s;
        let pw = b.w.saturating_sub(3 * pad) / 2;
        let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * s;
        // 입력·알림 줄 (있을 때만) — 키 칩 줄 위
        let mut line = Txt::<200>::new();
        let mut err = self.msg.err;
        match &self.mode {
            Mode::Normal => {
                if self.del_armed {
                    line.push(tr(S::DcDelAsk));
                    err = true;
                } else {
                    if let Some(sm) = self.msg.s {
                        line.push(tr(sm));
                        if !self.msg.extra.is_empty() {
                            line.push(": ");
                        }
                    }
                    line.push(self.msg.extra.as_str());
                }
            }
            Mode::Rename(t) | Mode::NewDir(t) => {
                let title = if matches!(self.mode, Mode::Rename(_)) {
                    tr(S::DcRenTitle)
                } else {
                    tr(S::DirNewdir)
                };
                line.push(title).push(": ").push(t.as_str()).push("_");
            }
        }
        let msg_h = if line.is_empty() { 0 } else { lh + 10 * s };
        let bottom = cmd_y.saturating_sub(8 * s + msg_h);
        let ph = bottom.saturating_sub(top);
        for p in 0..2usize {
            let px = b.x + pad + p as u32 * (pw + pad);
            let on = p == self.cur;
            ui.rframe(
                c,
                px,
                top,
                pw,
                ph,
                10 * s,
                if on { col::ACC } else { col::LINE },
                col::CARD,
            );
            // 칸 제목: LEFT/RIGHT + USB 또는 이미지
            let mut head = Txt::<160>::new();
            let mut crumb = Txt::<160>::new();
            match self.pane[p].img {
                Some(st) => {
                    head.push(if p == 0 { "LEFT " } else { "RIGHT " })
                        .push(tr(S::DcImage));
                    crumb.push(st.path.as_str());
                    for &d in &st.stack[..st.depth] {
                        crumb.push(" > ").num(u64::from(d));
                    }
                }
                None => {
                    head.push(if p == 0 { "LEFT USB" } else { "RIGHT USB" });
                    if host.vol_count() > 1 {
                        head.push(" ").push(host.vol_name(self.pane[p].vol));
                    }
                    crumb.push("/").push(self.pane[p].path.as_str());
                }
            }
            ui.text_fit(
                c,
                px + 14 * s,
                top + 8 * s,
                head.as_str(),
                if on { col::WARN } else { col::MUTED },
                pw.saturating_sub(28 * s),
            );
            let cy = top + 8 * s + lh + 6 * s;
            ui.rrect(
                c,
                px + 10 * s,
                cy,
                pw.saturating_sub(20 * s),
                lh + 6 * s,
                4 * s,
                FIELD,
            );
            let mut crumb_x = px + 18 * s;
            if self.pane[p].img.is_none() {
                // 9.0.23: USB 칸의 위치 칸 = 드라이브 풀다운 (▼)
                ui.text(c, crumb_x, ui.ty(cy, lh + 6 * s), "▼", col::ACC);
                crumb_x += ui.tw("▼") + 8 * s;
            }
            self.crumb[p] = (px + 10 * s, cy, pw.saturating_sub(20 * s), lh + 6 * s);
            ui.text_fit(
                c,
                crumb_x,
                ui.ty(cy, lh + 6 * s),
                crumb.as_str(),
                col::TEXT,
                (px + pw).saturating_sub(18 * s + crumb_x),
            );
            let ly0 = cy + lh + 6 * s + 8 * s;
            let foot_h = lh + 10 * s;
            let rh = lh + 8 * s;
            let list_bottom = (top + ph).saturating_sub(foot_h + 6 * s);
            let vis = (list_bottom.saturating_sub(ly0) / rh).max(1) as usize;
            self.geo[p] = Geo {
                x: px + 8 * s,
                w: pw.saturating_sub(16 * s),
                y0: ly0,
                rh,
                vis,
                mark: px + 22 * s,
            }; // 9.0.23 `hit_add(hc_dc …)`: 줄 사각형 (LX, y, LW, rh)
            let rows = self.pane[p].rows();
            let pn = &mut self.pane[p];
            if pn.sel >= rows {
                pn.sel = rows.saturating_sub(1);
            }
            if pn.sel < pn.top {
                pn.top = pn.sel;
            }
            if pn.sel >= pn.top + vis {
                pn.top = pn.sel + 1 - vis;
            }
            let pn = &self.pane[p];
            for k in 0..vis {
                let r = pn.top + k;
                if r >= rows {
                    break;
                }
                let ry = ly0 + k as u32 * rh;
                let name = pn.name(r);
                let sz = size_text(pn.size_of(r));
                let right = if pn.item(r).is_none() || pn.is_dir(r) {
                    ""
                } else {
                    sz.as_str()
                };
                let cur = r == pn.sel;
                let marked = pn.is_marked(r);
                let dir = pn.is_dir(r);
                if cur {
                    ui.rrect(
                        c,
                        px + 8 * s,
                        ry,
                        pw.saturating_sub(16 * s),
                        rh,
                        6 * s,
                        if on { ACC2 } else { ROWSEL },
                    );
                    if on {
                        ui.rrect(c, px + 8 * s, ry + 4 * s, 3 * s, rh - 8 * s, s, col::ACC);
                    }
                }
                let isz = lh;
                let bg = if cur {
                    if on { ACC2 } else { ROWSEL }
                } else {
                    col::CARD
                };
                status::draw_icon(
                    c,
                    px + 22 * s,
                    ry + (rh - isz) / 2,
                    isz,
                    if dir {
                        status::ic::FOLDER
                    } else {
                        status::ic::FILE
                    },
                    col::TEXT,
                    col::ACC,
                    bg,
                );
                let nc = if marked {
                    col::OK
                } else if cur && on {
                    WHITE
                } else if dir {
                    [240, 216, 144]
                } else {
                    col::ACC
                };
                let rw = ui.tw(right);
                let tx = px + 22 * s + isz + 10 * s;
                let mut left = Txt::<80>::new();
                if marked {
                    left.push("* ");
                }
                left.push(name);
                ui.text_fit(
                    c,
                    tx,
                    ui.ty(ry, rh),
                    left.as_str(),
                    nc,
                    pw.saturating_sub(tx - px + rw + 36 * s),
                );
                if rw > 0 {
                    ui.text(
                        c,
                        px + pw - rw - 20 * s,
                        ui.ty(ry, rh),
                        right,
                        if cur && on { WHITE } else { col::MUTED },
                    );
                }
            }
            // 칸 아래 상태 줄: 고른 이름 · 항목 수 / 고른 수
            let fy = (top + ph).saturating_sub(foot_h + 4 * s);
            ui.rrect(
                c,
                px + 10 * s,
                fy,
                pw.saturating_sub(20 * s),
                foot_h,
                4 * s,
                FIELD,
            );
            let mut st = Txt::<64>::new();
            st.num(rows as u64)
                .push(if lang::get() == 0 {
                    "개 항목 / "
                } else {
                    " items / "
                })
                .num(pn.marked_count() as u64)
                .push(if lang::get() == 0 {
                    "개 선택"
                } else {
                    " marked"
                });
            let sw = ui.tw(st.as_str());
            ui.text_fit(
                c,
                px + 18 * s,
                ui.ty(fy, foot_h),
                pn.name(pn.sel),
                col::TEXT,
                pw.saturating_sub(sw + 50 * s),
            );
            ui.text(
                c,
                px + pw - sw - 18 * s,
                ui.ty(fy, foot_h),
                st.as_str(),
                col::MUTED,
            );
        }
        if let Some(sel) = self.dd {
            let (x, y, w, h) = self.crumb[self.cur];
            let (x, w) = (x.saturating_sub(2 * s), w + 4 * s); // 아래 고른 줄의 색 띠가 양옆으로 비치지 않게 줄 폭을 다 덮는다
            let (y, rh, n) = (y + h + 2 * s, lh + 8 * s, host.vol_count());
            let vis = ((bottom.saturating_sub(y + 8 * s) / rh) as usize).clamp(1, DD_ROWS);
            self.dd_top = self
                .dd_top
                .min(sel)
                .max((sel + 1).saturating_sub(vis))
                .min(n.saturating_sub(vis));
            let shown = vis.min(n);
            ui.rframe(
                c,
                x,
                y,
                w,
                shown as u32 * rh + 8 * s,
                6 * s,
                col::ACC,
                col::HEAD,
            );
            for k in 0..shown {
                let v = self.dd_top + k;
                let ry = y + 4 * s + k as u32 * rh;
                if v == sel {
                    ui.rrect(c, x + 4 * s, ry, w.saturating_sub(8 * s), rh, 5 * s, ACC2);
                }
                let name = host.vol_name(v);
                let name = if name.is_empty() { "USB" } else { name };
                let color = if v == sel {
                    WHITE
                } else if v == self.pane[self.cur].vol {
                    col::WARN
                } else {
                    col::TEXT
                };
                ui.text_fit(
                    c,
                    x + 14 * s,
                    ui.ty(ry, rh),
                    name,
                    color,
                    w.saturating_sub(28 * s),
                );
            }
            self.dd_geo = Geo {
                x: x + 4 * s,
                w: w.saturating_sub(8 * s),
                y0: y + 4 * s,
                rh,
                vis: shown,
                mark: 0,
            };
        }
        if !line.is_empty() {
            let my = bottom + 4 * s;
            ui.rrect(
                c,
                b.x + pad,
                my,
                b.w.saturating_sub(2 * pad),
                lh + 6 * s,
                4 * s,
                FIELD,
            );
            ui.text_fit(
                c,
                b.x + pad + 10 * s,
                ui.ty(my, lh + 6 * s),
                line.as_str(),
                if err { col::BAD } else { col::OK },
                b.w.saturating_sub(2 * pad + 20 * s),
            );
        }
        let help = [tr(S::DcKeys)];
        let mut keys = [("", ""); 12];
        let mut notes = [""; 2];
        let (nk, _) = crate::ui::split_hints(&help, &mut keys, &mut notes);
        ui.cmdbar(c, o.x + s, cmd_y, o.w - 2 * s, &keys[..nk]);
        (0, 0, c.w, c.h)
    }

    fn has_mouse(&self) -> bool {
        true
    }

    /// 9.0.23 마우스 (`hc_dc` + 공통): 가리키면 그 칸·줄을 고름, 고른 줄을 다시 누르면 Enter, 표시 칸(그림 앞)을 누르면 Space,
    /// 오른쪽 단추 = Esc, 휠 = ↑/↓. 이름 바꾸기·새 폴더 글 입력 중이나 지우기 확인 중에는 줄을 가리키거나 눌러도 아무 일 없음 (9.0.23 `dc_ask`·`dc_ren`)
    fn mouse(&mut self, m: &Ptr, h: &mut dyn ToolHost) -> Flow {
        let typing = !matches!(self.mode, Mode::Normal) || self.del_armed || self.cp_ask.is_some();
        let (x, y) = (m.x.max(0) as u32, m.y.max(0) as u32);
        // 풀다운이 열려 있으면 그것만: 가리키면 고름, 누르면 적용, 밖을 누르거나 오른쪽 단추 = 닫기 (9.0.23 `hc_ddsel`·`hc_ddclose`)
        if self.dd.is_some() {
            let g = self.dd_geo;
            let row = (g.rh != 0 && x >= g.x && x < g.x + g.w && y >= g.y0)
                .then(|| ((y - g.y0) / g.rh) as usize)
                .filter(|&k| k < g.vis);
            if let Some(k) = row {
                if m.moved || m.press & 1 != 0 {
                    self.dd = Some(self.dd_top + k);
                }
                if m.press & 1 != 0 {
                    self.dd_apply(h);
                }
            } else if m.press & 1 != 0 {
                self.dd = None;
            }
            if m.press & 2 != 0 {
                self.dd = None;
            }
            for _ in 0..m.wheel.unsigned_abs().min(15) {
                self.key(if m.wheel > 0 { K_UP } else { K_DOWN }, h);
            }
            return Flow::Stay;
        }
        if !typing && m.press & 1 != 0 {
            let on_crumb = (0..2usize).find(|&p| {
                let (cx, cy, cw, ch) = self.crumb[p];
                x >= cx && x < cx + cw && y >= cy && y < cy + ch
            });
            if let Some(p) = on_crumb {
                self.cur = p;
                self.dd_open(h);
                return Flow::Stay;
            }
        }
        let hit = (0..2usize).find_map(|p| {
            let g = self.geo[p];
            if g.rh == 0 || x < g.x || x >= g.x + g.w || y < g.y0 {
                return None;
            }
            let k = ((y - g.y0) / g.rh) as usize;
            let row = self.pane[p].top + k;
            (k < g.vis && row < self.pane[p].rows()).then_some((p, row))
        });
        if !typing && let Some((p, row)) = hit {
            let was = self.cur == p && self.pane[p].sel == row;
            if m.moved || m.press & 1 != 0 {
                self.cur = p;
                self.pane[p].sel = row;
            }
            if m.press & 1 != 0 {
                if (m.x.max(0) as u32) < self.geo[p].mark {
                    return self.key(K_SPACE, h);
                } else if was {
                    return self.key(K_ENTER, h);
                }
            }
        }
        if m.press & 2 != 0 {
            return self.key(K_ESC, h);
        }
        if m.wheel != 0 {
            let code = if m.wheel > 0 { K_UP } else { K_DOWN };
            for _ in 0..m.wheel.unsigned_abs().min(15) {
                if self.key(code, h) == Flow::Close {
                    return Flow::Close;
                }
            }
        }
        Flow::Stay
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        // 글 입력 중
        match &mut self.mode {
            Mode::Rename(t) => {
                match t.key(code) {
                    TextEv::Enter => {
                        let s = Txt::<40>::from(t.as_str());
                        self.mode = Mode::Normal;
                        self.do_rename(s.as_str(), h);
                    }
                    TextEv::Esc => self.mode = Mode::Normal,
                    TextEv::None => {}
                }
                return Flow::Stay;
            }
            Mode::NewDir(t) => {
                match t.key(code) {
                    TextEv::Enter => {
                        let s = Txt::<40>::from(t.as_str());
                        self.mode = Mode::Normal;
                        self.do_mkdir(s.as_str(), h);
                    }
                    TextEv::Esc => self.mode = Mode::Normal,
                    TextEv::None => {}
                }
                return Flow::Stay;
            }
            Mode::Normal => {}
        }
        if code != K_DEL {
            self.del_armed = false;
        }
        if self.cp_ask.take().is_some() {
            // 덮어쓸까요?: Enter 만 복사, 나머지는 그만둠
            if code == K_ENTER {
                self.copy(h);
            }
            return Flow::Stay;
        }
        let p = self.cur;
        let rows = self.pane[p].rows();
        if let Some(sel) = self.dd {
            let last = h.vol_count().saturating_sub(1);
            match code {
                K_ESC | K_F3 => self.dd = None,
                K_UP => self.dd = Some(sel.saturating_sub(1)),
                K_DOWN => self.dd = Some((sel + 1).min(last)),
                K_HOME => self.dd = Some(0),
                K_END => self.dd = Some(last),
                K_ENTER => self.dd_apply(h),
                _ => {}
            }
            return Flow::Stay;
        }
        match code {
            K_ESC => {
                for q in 0..2 {
                    if self.pane[q].img.is_some_and(|s| s.dirty) && !self.save_image(q, h) {
                        return Flow::Stay; // 저장하지 못함 — 알림이 떠 있다. 다시 Esc 로 시도
                    }
                }
                return Flow::Close;
            }
            K_TAB => self.cur ^= 1,
            K_F3 => self.dd_open(h),
            // V = 이 창의 USB 볼륨 바꾸기 (USB 가 여러 개일 때, USB 맨 위에서)
            0x2F if self.pane[p].img.is_none()
                && self.pane[p].path.is_empty()
                && h.vol_count() > 1 =>
            {
                self.pane[p].vol = (self.pane[p].vol + 1) % h.vol_count();
                self.pane[p].sel = 0;
                self.pane[p].top = 0;
                self.reload(p, h);
            }
            K_UP => self.pane[p].sel = self.pane[p].sel.saturating_sub(1),
            K_DOWN => self.pane[p].sel = (self.pane[p].sel + 1).min(rows.saturating_sub(1)),
            K_PGUP => self.pane[p].sel = self.pane[p].sel.saturating_sub(10),
            K_PGDN => self.pane[p].sel = (self.pane[p].sel + 10).min(rows.saturating_sub(1)),
            K_HOME => self.pane[p].sel = 0,
            K_END => self.pane[p].sel = rows.saturating_sub(1),
            K_SPACE => {
                let r = self.pane[p].sel;
                if self.pane[p].item(r).is_some() {
                    self.pane[p].toggle(r);
                }
                self.pane[p].sel = (r + 1).min(rows.saturating_sub(1));
            }
            K_ENTER | K_RIGHT => {
                self.msg = Msg {
                    s: None,
                    extra: Txt::new(),
                    err: false,
                };
                self.enter(p, h);
            }
            K_BACK | K_LEFT => {
                self.msg = Msg {
                    s: None,
                    extra: Txt::new(),
                    err: false,
                };
                self.go_up(p, h);
            }
            K_F5 => {
                self.msg = Msg {
                    s: None,
                    extra: Txt::new(),
                    err: false,
                };
                if rows > 0 {
                    self.cp_ask = self.clashes();
                }
                if rows > 0 && self.cp_ask.is_none() {
                    self.copy(h);
                }
            }
            K_F2 => {
                if self.pane[p].item(self.pane[p].sel).is_some() {
                    let name = self.cur_name();
                    self.mode = Mode::Rename(TextIn::new(name.as_str()));
                }
            }
            K_INS => self.mode = Mode::NewDir(TextIn::new("")),
            K_DEL => {
                if self.pane[p].item(self.pane[p].sel).is_none() && self.pane[p].marked_count() == 0
                {
                    return Flow::Stay;
                }
                if self.del_armed {
                    self.del_armed = false;
                    self.msg = Msg {
                        s: None,
                        extra: Txt::new(),
                        err: false,
                    };
                    self.delete(h);
                } else {
                    self.del_armed = true;
                }
            }
            _ => {}
        }
        Flow::Stay
    }
}


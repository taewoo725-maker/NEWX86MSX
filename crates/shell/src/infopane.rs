// made in Kim.T.W. 수정일 : 2026-12-17
//! 파일 고르기 창 오른쪽 정보 칸의 일감. 창이 키를 기다리는 빈 바퀴마다 [`InfoPane::step`] 이 한 조각씩 한다:
//! 새 DB 읽기 → 지금 DB 읽기 → 고른 파일 찾기(경로·크기 → 이름표 → SHA-1) → 스크린샷.
//! 새 DB 에 없는 값은 지금 DB 에서 채운다.
//!
//! 읽기는 걸어 두고 다음 바퀴에 받는다(기다리지 않음). SHA-1 과 그림 풀기는 일꾼 코어가 한다 — 일꾼이 없는 PC 는 본체가 한다.
//! 걸어 두는 자리([`crate::pickio`])는 하나라, ROMtype 알아내기와 겹치지 않게 부르는 쪽이 순서를 정한다([`Step`]).

use crate::pickio::{self, Ans, Ask};
use crate::usbmenu::Vol;
use hal::BspToken;
use io_boot::CH;
use io_svc::PostError;
use shell::browse::Kind;
use shell::browse_ui::{Shot, Side};
use shell::gameinfo::{self, Info};
use shell::overlay::Canvas;
use shell::toolwin::Txt;

/// SHA-1 로 찾아볼 파일 크기 한도 (일꾼이 없으면 작게: 본체가 하므로)
const HASH_MAX: usize = 4 << 20;
const HASH_MAX_NO_WORKER: usize = 1 << 20;
const PIXELS: usize = (gameinfo::SHOT_W * gameinfo::SHOT_H) as usize;
/// 그림을 화면 크기로 늘리는 자리 (4K 화면의 정보 칸까지)
const SCALED: usize = 1100 * 830;

/// 일꾼에게 주는 것: SHA-1 인가 그림 풀기인가, 읽은 크기
struct In {
    hash: bool,
    len: usize,
}

struct Work {
    /// 읽어 모으는 자리 (파일 또는 PNG)
    file: &'static mut [u8],
    idat: &'static mut [u8],
    raw: &'static mut [u8],
    rgba: &'static mut [u8],
}

struct Out {
    work: Option<Work>,
    sha: [u8; 40],
    size: Option<(u32, u32)>,
}

static TASK: rt_sched::Task<In, Out> = rt_sched::Task::new(
    job,
    In { hash: false, len: 0 },
    Out {
        work: None,
        sha: [0; 40],
        size: None,
    },
);

fn job(i: &In, o: &mut Out) {
    o.size = None;
    let Some(w) = o.work.as_mut() else { return };
    let Some(data) = w.file.get(..i.len) else {
        return;
    };
    if i.hash {
        o.sha = msx_core::romdb::sha1_hex(data);
    } else {
        o.size = shell::pngdec::load_rgba_big(data, w.rgba, gameinfo::SHOT_W, gameinfo::SHOT_H, w.idat, w.raw)
            .map(|(w, h, _)| (w, h));
    }
}

struct Bufs {
    db: &'static mut [u8],
    xml: &'static mut [u8],
    px: &'static mut [u32],
    scaled: &'static mut [u32],
}

fn alloc(t: &BspToken) -> Option<Bufs> {
    use hal::uefi::{alloc_pages, alloc_u32};
    let raw_len = (gameinfo::SHOT_H * (gameinfo::SHOT_W * 4 + 1)) as usize;
    let work = Work {
        file: alloc_pages(t, HASH_MAX, false)?,
        idat: alloc_pages(t, gameinfo::SHOT_FILE_MAX, false)?,
        raw: alloc_pages(t, raw_len, false)?,
        rgba: alloc_pages(t, PIXELS * 4, false)?,
    };
    let bufs = Bufs {
        db: alloc_pages(t, gameinfo::DB_CAP, false)?,
        xml: alloc_pages(t, gameinfo::XML_CAP, false)?,
        px: alloc_u32(t, PIXELS, false)?,
        scaled: alloc_u32(t, SCALED, false)?,
    };
    TASK.with_io(|_, o| o.work = Some(work)).ok()?;
    Some(bufs)
}

/// 읽어 모으는 파일 하나의 진행
#[derive(Clone, Copy, PartialEq)]
enum File {
    /// 아직 안 읽음 / 다 앎 (`Done`)
    Want(usize),
    Done,
}

/// 지금 DB 읽기: 파일 `file` 의 `off` 까지 읽었고, 자리에는 모두 `len` 바이트
#[derive(Clone, Copy, Default)]
struct Xml {
    file: usize,
    off: usize,
    len: usize,
}

impl Xml {
    fn done(&self) -> bool {
        self.file >= gameinfo::XML_FILES.len()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Db {
    Loading(usize),
    Ready(usize),
    Absent,
}

/// 고른 파일
#[derive(Clone, Copy)]
struct Sel {
    path: Txt<{ io_svc::PATH_MAX }>,
    name: Txt<240>,
    size: u64,
}

/// 일꾼이 끝낸 것: (SHA-1, 그림 크기)
type Done = ([u8; 40], Option<(u32, u32)>);

/// 일꾼에게 맡긴 것
#[derive(Clone, Copy)]
struct Posted {
    hash: bool,
    turn: u32,
    at: u64,
}

/// [`InfoPane::gather`] 의 결과
enum Gather {
    /// 읽기를 걸었거나 기다리는 중
    Wait,
    /// 한 조각 받음, 더 남음
    More,
    /// 다 모음 (바이트 수)
    All(usize),
    /// 못 읽음
    Fail,
}

/// [`InfoPane::step`] 의 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// 할 일 없음
    Idle,
    /// 하는 중 (읽기를 걸어 두었거나 일꾼이 하는 중) — 다른 읽기는 걸지 말 것
    Busy,
    /// 정보 칸이 바뀌었다
    Panel,
    /// 새 DB 가 생겼다: 창 전체(목록 이름, 창 폭)를 다시
    Window,
}

pub struct InfoPane {
    bufs: Option<Bufs>,
    /// 자리를 못 잡음 — 다시 하지 않음
    no_memory: bool,
    vol: usize,
    db: Db,
    xml: Xml,
    sel: Option<Sel>,
    info: Option<Info>,
    /// 고른 파일의 SHA-1 (알면) — 스크린샷 이름이자 지금 DB 의 열쇠
    sha: Txt<40>,
    /// SHA-1 (찾기)
    hash: File,
    /// 스크린샷
    shot: File,
    /// 그림을 몇 번째 이름으로 찾는 중인지 ([`gameinfo::shot_try`])
    shot_n: u8,
    /// 풀어 둔 그림: (폭, 높이, 번호)
    shown: (u32, u32, u32),
    /// 걸어 둔 읽기: (번호표, 위치, 경로의 해시)
    req: Option<(u32, u64, u64)>,
    /// 고른 줄이 바뀔 때마다 하나씩
    turn: u32,
    moved_at: u64,
    posted: Option<Posted>,
    /// F1 로 끔
    pub off: bool,
    /// 읽어 보니 새 DB 도 지금 DB 도 없었음 (다시 읽는 동안에도 정보 칸 자리를 잡지 않음)
    none_found: bool,
}

impl Default for InfoPane {
    fn default() -> Self {
        Self::new()
    }
}

impl InfoPane {
    pub const fn new() -> Self {
        Self {
            bufs: None,
            no_memory: false,
            vol: usize::MAX,
            db: Db::Loading(0),
            xml: Xml { file: 0, off: 0, len: 0 },
            sel: None,
            info: None,
            sha: Txt::new(),
            hash: File::Done,
            shot: File::Done,
            shown: (0, 0, 0),
            shot_n: 0,
            req: None,
            turn: 0,
            moved_at: 0,
            posted: None,
            off: false,
            none_found: false,
        }
    }

    /// 창을 열 때: 드라이브가 바뀌었거나 지난번에 못 읽었으면 DB 를 다시 읽는다
    pub fn open(&mut self, vol: usize) {
        if self.vol != vol || (self.db == Db::Absent && self.xml.len == 0) {
            self.vol = vol;
            self.db = Db::Loading(0);
            self.xml = Xml::default();
        }
        (self.sel, self.info, self.req) = (None, None, None);
        (self.hash, self.shot, self.shown.0) = (File::Done, File::Done, 0);
        self.turn = self.turn.wrapping_add(1);
    }

    fn fits(kind: Kind) -> bool {
        matches!(kind, Kind::Rom(_) | Kind::Disk(_) | Kind::Tape)
    }

    /// 창에 넘길 값 ([`shell::browse::View::side`]). DB 를 아직 읽는 중이어도 자리를 잡는다 — 좁은 창이 떴다가 넓어지지 않게.
    pub fn side(&self, kind: Kind, in_vols: bool) -> Option<bool> {
        (Self::fits(kind) && !in_vols && !self.none_found).then_some(!self.off)
    }

    /// DB 를 읽었나 (새 DB, 또는 지금 DB 만)
    fn ready(&self) -> bool {
        matches!(self.db, Db::Ready(_)) || (self.db == Db::Absent && self.xml.done() && self.xml.len > 0)
    }

    /// 고른 줄을 알려 준다 (파일이 아니면 `None`). 경로·크기와 이름표로 알 수 있는 것은 바로 채운다 — 파일을 읽지 않는다.
    /// 바뀌었으면 `true`
    pub fn select(&mut self, file: Option<(&str, &str, u64)>) -> bool {
        if !self.ready() {
            return false;
        }
        let same = match (&self.sel, file) {
            (Some(s), Some((dir, name, size))) => {
                s.size == size && s.name.as_str() == name && s.path.as_str().strip_suffix(name).is_some_and(|d| d.trim_end_matches('/') == dir)
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        self.turn = self.turn.wrapping_add(1);
        self.moved_at = hal::time::tsc();
        (self.shown.0, self.info, self.sha) = (0, None, Txt::new());
        (self.hash, self.shot, self.shot_n) = (File::Done, File::Done, 0);
        self.sel = file.map(|(dir, name, size)| {
            let mut path: Txt<{ io_svc::PATH_MAX }> = Txt::from(dir);
            path.push("/").push(name);
            Sel {
                path,
                name: Txt::from(name),
                size,
            }
        });
        let Some((dir, name, size)) = file else {
            return true;
        };
        if let (Db::Ready(n), Some(b)) = (self.db, self.bufs.as_ref()) {
            self.info = gameinfo::by_path(&b.db[..n], dir, name, size);
        }
        match &self.info {
            Some(i) if !i.sha.is_empty() => {
                self.sha = i.sha;
                self.shot = File::Want(0);
            }
            // 새 DB 에서 못 찾음: 이름표를 먼저 보이고 내용으로 찾는다
            _ => {
                self.info = gameinfo::from_name(name);
                self.hash = File::Want(0);
            }
        }
        self.apply_xml();
        true
    }

    /// 빈 칸을 지금 DB 로 채운다
    fn apply_xml(&mut self) {
        let Some(b) = self.bufs.as_ref().filter(|_| self.xml.done()) else {
            return;
        };
        let key = match &self.info {
            Some(i) if !i.ref_sha.is_empty() => i.ref_sha,
            _ => self.sha,
        };
        if let Some(e) = gameinfo::xml_entry(&b.xml[..self.xml.len], key.as_str().as_bytes()) {
            gameinfo::fill(&mut self.info, &e);
        }
    }

    /// 파일 한 조각. `Err` = 아직. `Ok(None)` = 못 읽음(없는 파일 — 조용히 넘어간다)
    fn chunk(&mut self, st: &mut dyn Vol, tsc_hz: u64, path: &str, off: usize, out: &mut [u8]) -> Result<Option<usize>, ()> {
        let off = off as u64;
        let Some(u) = st.storage() else {
            return Ok(st.read(tsc_hz, 99, path, off, CH, out));
        };
        if !crate::usbmenu::readable(u, path) {
            return Ok(None);
        }
        let key = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, c| (h ^ u64::from(c)).wrapping_mul(0x0100_0000_01b3));
        let Some((ticket, ..)) = self.req.filter(|r| r.1 == off && r.2 == key) else {
            return match pickio::post(u, Ask::Read { path, off, len: CH }) {
                Ok(t) => {
                    self.req = Some((t, off, key));
                    Err(())
                }
                Err(PostError::Busy) => Err(()),
                Err(PostError::TooBig) => Ok(None),
            };
        };
        let got = match pickio::poll(ticket, tsc_hz) {
            Ans::Wait => return Err(()),
            Ans::Gone
            | Ans::Done {
                status: io_svc::status::BUSY,
                ..
            } => {
                self.req = None;
                return Err(());
            }
            Ans::Done {
                status: io_svc::status::OK,
                value,
            } => {
                let n = (value as usize).min(out.len()).min(CH);
                out[..n].copy_from_slice(&pickio::data()[..n]);
                Some(n)
            }
            Ans::Done { .. } => None,
        };
        self.req = None;
        Ok(got)
    }

    /// 글 파일(DB·XML)을 한 조각 더 읽어 `buf` 에 잇는다
    fn text_step(&mut self, st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], path: &str, off: usize, buf: &mut [u8]) -> Db {
        match self.chunk(st, tsc_hz, path, off, scratch) {
            Err(()) => Db::Loading(off),
            Ok(Some(n)) => {
                let n = n.min(scratch.len()).min(buf.len() - off);
                buf[off..off + n].copy_from_slice(&scratch[..n]);
                if n < CH || off + n >= buf.len() {
                    Db::Ready(off + n)
                } else {
                    Db::Loading(off + n)
                }
            }
            // 크기가 조각의 배수면 끝 다음 읽기가 실패할 수 있다
            Ok(None) if off > 0 => Db::Ready(off),
            Ok(None) => Db::Absent,
        }
    }

    /// 끝난 일꾼 결과를 거둔다. `None` = 맡긴 것 없음
    fn collect(&mut self, t: &BspToken, tsc_hz: u64) -> Option<Step> {
        use rt_sched::Collect;
        let p = self.posted?;
        let force = crate::POOL.workers_active() == 0 || hal::time::tsc().wrapping_sub(p.at) > 2 * tsc_hz;
        let turn = self.turn;
        let bufs = &mut self.bufs;
        let mut got: Option<Done> = None;
        let collected = if force {
            crate::POOL.collect(t, &TASK, 0)
        } else {
            crate::POOL.try_collect(t, &TASK)
        };
        match collected {
            Collect::Ready(o) => {
                if p.turn == turn {
                    if let (false, Some((w, h)), Some(work), Some(b)) = (p.hash, o.size, o.work.as_ref(), bufs.as_mut()) {
                        for (d, s) in b.px[..(w * h) as usize].iter_mut().zip(work.rgba.as_chunks::<4>().0) {
                            *d = u32::from(s[0]) << 16 | u32::from(s[1]) << 8 | u32::from(s[2]);
                        }
                    }
                    got = Some((o.sha, o.size));
                }
            }
            Collect::NotYet => return Some(Step::Busy),
            Collect::NotPosted => {}
        }
        self.posted = None;
        let Some((sha, size)) = got else {
            return Some(Step::Busy);
        };
        if p.hash {
            self.sha = Txt::from(core::str::from_utf8(&sha).unwrap_or(""));
            let found = match (self.db, self.bufs.as_ref()) {
                (Db::Ready(n), Some(b)) => gameinfo::by_sha(&b.db[..n], &sha),
                _ => None,
            };
            if found.is_some() {
                self.info = found;
            } else if let Some(i) = self.info.as_mut() {
                i.ref_sha = self.sha;
            }
            self.apply_xml();
            // 어느 DB 에도 없어도 그 이름의 그림이 있을 수 있다
            (self.shot, self.shot_n) = (File::Want(0), 0);
            return Some(Step::Panel);
        }
        if let Some((w, h)) = size {
            self.shown = (w, h, self.shown.2.wrapping_add(1));
        }
        Some(Step::Panel)
    }

    fn post(&mut self, t: &BspToken, hash: bool, len: usize) -> bool {
        let ok = TASK.with_io(|i, _| *i = In { hash, len }).is_ok()
            && crate::POOL
                .post(t, &TASK, rt_sched::Class::Background, rt_sched::DueFrame(0))
                .is_ok();
        if ok {
            self.posted = Some(Posted {
                hash,
                turn: self.turn,
                at: hal::time::tsc(),
            });
        }
        ok
    }

    /// 파일 한 조각을 일꾼의 자리에 모은다. `limit` 보다 크거나 없는 파일이면 [`Gather::Fail`]
    fn gather(&mut self, st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], path: &str, off: usize, limit: usize) -> Gather {
        let n = match self.chunk(st, tsc_hz, path, off, scratch) {
            Err(()) => return Gather::Wait,
            Ok(Some(n)) => n.min(scratch.len()),
            Ok(None) if off > 0 => return Gather::All(off),
            Ok(None) => return Gather::Fail,
        };
        if off + n > limit || off + n == 0 {
            return Gather::Fail;
        }
        let stored = TASK
            .with_io(|_, o| {
                o.work
                    .as_mut()
                    .and_then(|w| w.file.get_mut(off..off + n))
                    .map(|d| d.copy_from_slice(&scratch[..n]))
                    .is_some()
            })
            .unwrap_or(false);
        match stored {
            false => Gather::Fail,
            true if n < CH => Gather::All(off + n),
            true => Gather::More,
        }
    }

    /// 한 조각. `scratch` 는 [`CH`] 바이트 이상
    pub fn step(&mut self, t: &BspToken, st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], kind: Kind) -> Step {
        if !Self::fits(kind) || self.no_memory {
            return Step::Idle;
        }
        if let Some(s) = self.collect(t, tsc_hz) {
            return s;
        }
        if self.bufs.is_none() {
            self.bufs = alloc(t);
            if self.bufs.is_none() {
                (self.no_memory, self.db, self.none_found) = (true, Db::Absent, true);
                return Step::Window;
            }
        }
        // 새 DB
        if let Db::Loading(off) = self.db {
            let Some(b) = self.bufs.take() else {
                return Step::Idle;
            };
            self.db = self.text_step(st, tsc_hz, scratch, gameinfo::DB_PATH, off, b.db);
            if let Db::Ready(n) = self.db
                && !gameinfo::is_db(&b.db[..n])
            {
                self.db = Db::Absent;
            }
            self.bufs = Some(b);
            return match self.db {
                Db::Ready(_) => Step::Window,
                _ => Step::Busy,
            };
        }
        // 지금 DB: 파일을 차례로 한 자리에 이어 붙인다 (없는 파일은 건너뜀)
        if !self.xml.done() {
            let x = self.xml;
            let Some(b) = self.bufs.take() else {
                return Step::Idle;
            };
            let got = self.text_step(st, tsc_hz, scratch, gameinfo::XML_FILES[x.file], x.off, &mut b.xml[x.len - x.off..]);
            self.bufs = Some(b);
            match got {
                Db::Loading(off) => {
                    self.xml.len = x.len - x.off + off;
                    self.xml.off = off;
                }
                Db::Ready(n) => {
                    self.xml = Xml {
                        file: x.file + 1,
                        off: 0,
                        len: x.len - x.off + n,
                    }
                }
                Db::Absent => self.xml.file += 1,
            }
            if !self.xml.done() {
                return Step::Busy;
            }
            self.apply_xml();
            let none = self.db == Db::Absent && self.xml.len == 0;
            let changed = none != self.none_found;
            self.none_found = none;
            return match self.db {
                // 새 DB 없이 지금 DB 만: 목록 이름과 정보를 다시. 둘 다 없음: 잡아 둔 자리를 거둠
                Db::Absent if self.xml.len > 0 || changed => Step::Window,
                _ => Step::Panel,
            };
        }
        if self.off || !self.ready() {
            return Step::Idle;
        }
        let Some(sel) = self.sel else {
            return Step::Idle;
        };
        let rest = hal::time::tsc().wrapping_sub(self.moved_at);
        // 내용으로 찾기: 커서가 0.3 초 넘게 멈춘 뒤에만
        if let File::Want(off) = self.hash {
            let limit = if crate::POOL.workers_active() == 0 {
                HASH_MAX_NO_WORKER
            } else {
                HASH_MAX
            };
            if sel.size == 0 || sel.size > limit as u64 {
                // 내용을 안 읽는 파일도 같은 이름의 그림은 찾는다
                (self.hash, self.shot) = (File::Done, File::Want(0));
                return Step::Panel;
            }
            if rest < tsc_hz * 3 / 10 {
                return Step::Idle;
            }
            match self.gather(st, tsc_hz, scratch, sel.path.as_str(), off, limit) {
                Gather::Wait => {}
                Gather::More => self.hash = File::Want(off + CH),
                Gather::All(len) => {
                    self.hash = File::Done;
                    if !self.post(t, true, len) {
                        self.shot = File::Want(0);
                        return Step::Panel;
                    }
                }
                Gather::Fail => {
                    (self.hash, self.shot) = (File::Done, File::Want(0));
                    return Step::Panel;
                }
            }
            return Step::Busy;
        }
        if let File::Want(off) = self.shot {
            if rest < tsc_hz / 8 {
                return Step::Idle;
            }
            let name = self.info.as_ref().map_or("", |i| i.shot.as_str());
            let Some(path) = gameinfo::shot_try(self.shot_n, sel.path.as_str(), name, self.sha.as_str()) else {
                self.shot = File::Done;
                return Step::Panel;
            };
            match self.gather(st, tsc_hz, scratch, path.as_str(), off, gameinfo::SHOT_FILE_MAX) {
                Gather::Wait => {}
                Gather::More => self.shot = File::Want(off + CH),
                Gather::All(len) => {
                    self.shot = File::Done;
                    if !self.post(t, false, len) {
                        return Step::Panel;
                    }
                }
                // 그 이름이 없으면 다음 이름
                Gather::Fail => (self.shot, self.shot_n) = (File::Want(0), self.shot_n + 1),
            }
            return Step::Busy;
        }
        Step::Idle
    }

    /// 걸어 둔 읽기를 잊는다 (다른 것이 [`crate::pickio`] 를 쓰기 전에)
    pub fn stop(&mut self) {
        self.req = None;
    }

    /// 정보 칸을 그린다
    pub fn draw(&mut self, cv: &mut Canvas<'_>, at: (u32, u32, u32, u32)) {
        if at.2 == 0 {
            return;
        }
        let name = self.sel.as_ref().map_or_else(Txt::new, |s| {
            gameinfo::clean_name(s.name.as_str())
        });
        let busy = self.hash != File::Done || self.shot != File::Done || self.posted.is_some() || !self.xml.done();
        let Some(b) = self.bufs.as_mut() else { return };
        let (w, h, id) = self.shown;
        let shot = (w > 0).then(|| Shot {
            px: &b.px[..(w * h) as usize],
            w,
            h,
            id,
        });
        let side = Side {
            info: self.info.as_ref().filter(|i| !i.title.is_empty()),
            name: name.as_str(),
            busy,
            shot,
        };
        shell::browse_ui::draw_side(cv, at, &side, b.scaled);
    }
}

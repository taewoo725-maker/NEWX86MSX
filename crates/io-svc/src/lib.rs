// made in Kim.T.W. 수정일 : 2026-12-30
//! 예약 코어 파일 서비스 (S1 의 바탕): **메인 코어는 요청만 링에 넣고, 파일 읽기·저장은 IO 코어가 한다.**
//!
//! - 요청 [`Req`]·완료 [`Done`]은 한쪽 쓰기 링([`SpscRing`])으로, 데이터(최대 [`Shared`]의 `CH` 바이트)는 버퍼 풀([`BufPool`])로
//!   복사 없이 넘어간다(읽기: IO 코어 → 메인, 저장: 메인 → IO 코어). 락 없음, 메인은 **절대 기다리지 않는다**
//!   (링이 가득 차거나 버퍼가 없으면 `Busy` 로 돌려줄 뿐).
//! - IO 코어 쪽은 [`Store`] 하나만 안다. `fs::volume::Volume` 이 그 구현이라 FAT/exFAT 모두 된다.
//! - 이 크레이트는 `unsafe` 가 없다. 코어 사이 안전은 `rt-sched` 의 링·풀이 맡는다.
#![no_std]
#![forbid(unsafe_code)]

use fs::volume::Volume;
use fs::{BlockWrite, Error};
use rt_sched::bufpool::{BufPool, Reader, Writer};
use rt_sched::ring::{Consumer, Producer, SpscRing};

pub mod blockio;
pub mod dirent;
pub mod filedev;
pub mod hdcache;
pub mod mirror;
pub mod rdcache;
pub mod stall;

/// 읽기 결과 버퍼 수. 메인이 아직 못 가져간 읽기 결과가 이만큼 쌓이면 서버는 다음 읽기에 `BUSY` 를 돌려준다.
/// 한꺼번에 걸어 둘 읽기 수가 이보다 많지 않게 호출 쪽이 조절한다(블록 캐시가 그렇게 한다).
pub const RD_BUFS: usize = 3;

/// 경로 최대 길이(바이트).
pub const PATH_MAX: usize = 780; // 윈도우의 경로 260 글자 × UTF-8 3 바이트
/// 파일 이름 하나의 한도: 윈도우의 255 글자 × UTF-8 3 바이트
pub const NAME_BYTES: usize = 765;

/// 결과 코드.
pub mod status {
    pub const OK: u8 = 0;
    pub const NOT_FOUND: u8 = 1;
    /// 데이터 버퍼가 없었다(메인이 아직 못 가져간 읽기 결과가 쌓임) — 나중에 다시
    pub const BUSY: u8 = 2;
    pub const NO_SPACE: u8 = 3;
    /// 폴더 자리에 파일(또는 반대), 쓸 수 없는 이름, 크기 초과 같은 요청 오류
    pub const BAD_REQUEST: u8 = 4;
    pub const IO: u8 = 5;
    /// 이 저장소·파일 시스템이 그 일을 못 함(FAT12 쓰기 등)
    pub const UNSUPPORTED: u8 = 6;
}

fn code_of(e: &Error) -> u8 {
    match e {
        Error::Unsupported(_) => status::UNSUPPORTED,
        Error::NotFound => status::NOT_FOUND,
        Error::NoSpace | Error::DirFull => status::NO_SPACE,
        Error::WrongKind | Error::InvalidName | Error::OutOfRange | Error::Exists | Error::NotEmpty => status::BAD_REQUEST,
        _ => status::IO,
    }
}

/// IO 코어가 파일을 다루는 길. 경로는 `/` 로 나눈 이름들.
pub trait Store {
    /// 파일 크기. 없으면 `NotFound`, 폴더면 `WrongKind`.
    fn size(&mut self, path: &str) -> Result<u64, Error>;
    /// `offset` 부터 `out` 에 읽고 읽은 바이트 수(파일 끝에서 잘림).
    fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error>;
    /// 끊겨도 옛것 또는 새것이 남게 통째로 저장.
    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Error>;
    /// 있는 파일의 `offset` 부터 **크기를 안 바꾸고** 덮어쓴다(하드 이미지). 범위가 파일 끝을 넘으면 `OutOfRange`.
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error>;
    /// 폴더 `path`(빈 문자열 = 루트)의 항목을 `skip` 개 건너뛰고 `out` 에 [`dirent`] 꾸러미로 채운다.
    /// 돌려주는 값: (쓴 항목 수, 쓴 바이트 수, 더 남았는가).
    fn list(&mut self, path: &str, skip: u32, out: &mut [u8]) -> Result<(u32, usize, bool), Error>;
    /// 폴더를 만든다(부모는 이미 있어야 함). 이미 폴더가 있으면 성공(되풀이해도 같은 결과). 기본: 지원 안 함
    fn mkdir(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::Unsupported("mkdir"))
    }
    /// 파일, 또는 **빈** 폴더를 지운다(든 것이 있는 폴더는 못 지움). 없으면 `NotFound`. 기본: 지원 안 함
    fn remove(&mut self, _path: &str) -> Result<(), Error> {
        Err(Error::Unsupported("remove"))
    }
    /// [`Store::save`] 를 **걸음으로** (2026-12-21 저장장치 개편 6단계): 한 번 부를 때 한 걸음, 다 끝나면 `Ok(true)`.
    /// 걸음 사이에 서버가 다른 파일 읽기를 먼저 받는다. `job` 은 처음에 `default()`. 기본: 한 걸음에 통째로
    fn save_step(&mut self, path: &str, data: &[u8], _job: &mut fs::SaveJob) -> Result<bool, Error> {
        self.save(path, data).map(|()| true)
    }
}

/// 진단: 지금 파일 서버가 하는 일 — 비트 31 = 걸음 저장 중, 비트 8~15 = 마지막에 꺼낸 요청 종류(`Op` 번호), 0~7 = 걸음 저장의 다음 걸음.
/// IO 코어가 멎었을 때 메인이 이 값을 남긴다 (2026-12-21 "도스로 부팅을 안 해"·"리부팅이 안 돼": IO 코어가 답을 안 함)
pub static NOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// 걸음 저장 한 걸음에 새로 쓰는 자료 크기 (USB 메모리 초당 수 MB → 한 걸음 수십 ms)
pub const SAVE_STEP: usize = 256 << 10;
/// 걸음 저장 하나 사이에 먼저 받는 읽기 수 — 그 뒤 한 걸음은 반드시 (저장이 끝없이 밀리지 않게)
const READS_PER_STEP: u8 = 8;

/// 저장할 때 없으면 만들어도 되는 기록 폴더인가 (`폴더/파일` 꼴, 폴더 이름은 대소문자 무시)
fn auto_dir(path: &str) -> bool {
    let mut it = path.split('/');
    let (Some(d), Some(f), None) = (it.next(), it.next(), it.next()) else { return false };
    !f.is_empty() && ["Screenshots", "Audio", "Video", "States", "SRAM"].iter().any(|n| n.eq_ignore_ascii_case(d))
}

impl<D: BlockWrite> Store for Volume<D> {
    fn size(&mut self, path: &str) -> Result<u64, Error> {
        let n = self.find(path)?; // exFAT 저장이 끊긴 흔적(.tmp)도
        if n.is_dir { Err(Error::WrongKind) } else { Ok(n.size) }
    }

    fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let n = self.find(path)?;
        if n.is_dir {
            return Err(Error::WrongKind);
        }
        self.read_at(&n, offset, out)
    }

    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        match self.save_atomic(path, data) {
            // 기록 폴더(9.0.23 `next_free_name` 이 `P.create(dir, 1)` 로 만들던 `Screenshots`·`Audio`·`Video`·`States`, `sram_save` 가 만들던 `SRAM`)만 없으면 만들고 다시 시도
            Err(Error::NotFound) if auto_dir(path) => {
                let d = path.split('/').next().unwrap_or("");
                match self.create_dir(d) {
                    Ok(()) | Err(Error::Exists) => self.save_atomic(path, data),
                    Err(e) => Err(e),
                }
            }
            r => r,
        }
    }

    fn save_step(&mut self, path: &str, data: &[u8], job: &mut fs::SaveJob) -> Result<bool, Error> {
        let fresh = job.fresh();
        match Volume::save_step(self, path, data, job, SAVE_STEP) {
            // 통째 저장과 같이: 기록 폴더만 없으면 만들고 처음부터
            Err(Error::NotFound) if fresh && auto_dir(path) => {
                let d = path.split('/').next().unwrap_or("");
                *job = fs::SaveJob::default();
                match self.create_dir(d) {
                    Ok(()) | Err(Error::Exists) => Volume::save_step(self, path, data, job, SAVE_STEP),
                    Err(e) => Err(e),
                }
            }
            r => r,
        }
    }

    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error> {
        let n = self.lookup(path)?;
        if n.is_dir {
            return Err(Error::WrongKind);
        }
        if offset.checked_add(data.len() as u64).is_none_or(|e| e > n.size) {
            return Err(Error::OutOfRange);
        }
        Volume::write_at(self, &n, offset, data)
    }

    fn list(&mut self, path: &str, skip: u32, out: &mut [u8]) -> Result<(u32, usize, bool), Error> {
        let dir = self.lookup(path)?;
        if !dir.is_dir {
            return Err(Error::WrongKind);
        }
        // 앞 조각이 멈춘 자리를 알면 거기서 잇는다 (처음부터 다시 훑지 않게)
        let from = self.list_mark(&dir, skip);
        let (mut seen, mut count, mut used, mut more) = (if from.is_some() { skip } else { 0 }, 0u32, 0usize, false);
        let mut last = None;
        self.walk_after(dir, from, &mut |e| {
            seen += 1;
            if seen <= skip {
                return fs::fat::Flow::Continue;
            }
            let kind = if e.node.is_dir { dirent::Kind::Dir } else { dirent::Kind::File };
            match dirent::pack_at(&mut out[used..], kind, e.node.size, e.mtime, e.name.as_str()) {
                Some(n) => {
                    used += n;
                    count += 1;
                    last = e.node.entry;
                    fs::fat::Flow::Continue
                }
                None => {
                    more = true; // 이 항목부터는 다음 조각에
                    fs::fat::Flow::Stop
                }
            }
        })?;
        if more && count > 0 {
            self.set_list_mark(&dir, skip + count, last);
        }
        Ok((count, used, more))
    }

    fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        match self.create_dir(path) {
            Ok(()) => Ok(()),
            // 이미 있는 것이 폴더면 성공, 파일이면 요청 오류
            Err(Error::Exists) => match self.lookup(path) {
                Ok(n) if n.is_dir => Ok(()),
                Ok(_) => Err(Error::WrongKind),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        }
    }

    fn remove(&mut self, path: &str) -> Result<(), Error> {
        // 파일이면 파일을, 폴더면 **빈** 폴더만 지운다 (든 것이 있으면 `NotEmpty`)
        match self.remove_file(path) {
            Err(Error::WrongKind) => self.remove_dir(path),
            r => r,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Size,
    Read,
    Save,
    WriteAt,
    List,
    Stop,
    /// 큰 파일 모으기: 데이터를 서버의 모음 버퍼 `offset` 자리에 (S2d 상태 저장)
    Append,
    /// 모음 버퍼 앞 `offset` 바이트를 `path` 에 통째로 저장(끊겨도 옛것 또는 새것)
    Commit,
    /// 폴더 만들기(이미 있으면 성공)
    Mkdir,
    /// 파일 지우기
    Remove,
    /// 파일의 `offset` 부터 `len` 바이트를 모음 버퍼의 **옆 자리** 같은 위치에 읽기 (파일 복사 — 자료가 주 코어를 거치지 않음)
    Load,
    /// 옆 자리 앞 `offset` 바이트를 `path` 에 통째로 저장
    CommitSide,
}

/// 파일 복사에 쓰는 옆 자리의 가장 큰 크기 (모음 버퍼의 뒤쪽, 버퍼가 작으면 절반)
pub const SIDE: usize = 4 << 20;

/// 모음 버퍼에서 옆 자리가 시작하는 곳
fn side_at(stage: usize) -> usize {
    stage - SIDE.min(stage / 2)
}

/// 요청 하나(메인 → IO 코어).
#[derive(Clone, Copy)]
pub struct Req {
    tag: u32,
    op: Op,
    path: [u8; PATH_MAX],
    path_len: u16,
    offset: u64,
    len: u32,
}

/// 완료 하나(IO 코어 → 메인).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub tag: u32,
    pub status: u8,
    /// 읽기: 읽은 바이트 수 · 크기 묻기: 파일 크기 · 저장: 저장한 바이트 수
    pub value: u64,
    /// 이 요청이 읽기였고 데이터 버퍼가 함께 왔는가
    has_data: bool,
    /// 폴더 목록 요청의 완료인가(`value` 를 항목 수·남음·바이트 수로 읽는다)
    list: bool,
}

impl Done {
    fn is_list(&self) -> bool {
        self.list
    }

    /// [`Client::poll`] 이 `out` 앞에 담은 자료의 바이트 수 (자료가 없는 완료는 0, `out` 이 작았으면 그만큼만 담김)
    pub fn data_len(&self) -> usize {
        match (self.has_data, self.list) {
            (false, _) => 0,
            (true, true) => self.list_info().2,
            (true, false) => self.value as usize,
        }
    }

    /// 폴더 목록 요청의 결과: (항목 수, 더 남았는가, 데이터 바이트 수). `value` 에 함께 담겨 온다.
    pub fn list_info(&self) -> (u32, bool, usize) {
        ((self.value & 0xFFFF) as u32, self.value & 0x1_0000 != 0, (self.value >> 32) as usize)
    }
}

/// 메인과 IO 코어가 같이 보는 자리. `static` 으로 만들고 [`Shared::open`] 으로 두 손잡이를 받는다.
/// `CH` = 한 번에 주고받는 데이터 최대 바이트, `Q` = 대기할 수 있는 요청 수.
pub struct Shared<const CH: usize, const Q: usize> {
    reqs: SpscRing<Req, Q>,
    dones: SpscRing<Done, Q>,
    /// 읽기 결과(IO 코어가 쓰고 메인이 읽음)
    rd: BufPool<[u8; CH], RD_BUFS>,
    /// 저장할 내용(메인이 쓰고 IO 코어가 읽음)
    wr: BufPool<[u8; CH], 3>,
}

impl<const CH: usize, const Q: usize> Default for Shared<CH, Q> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CH: usize, const Q: usize> Shared<CH, Q> {
    pub const fn new() -> Self {
        Self { reqs: SpscRing::new(), dones: SpscRing::new(), rd: BufPool::new([0; CH]), wr: BufPool::new([0; CH]) }
    }

    /// 메인용 [`Client`] 와 IO 코어용 [`Server`]. 이미 나눠져 있으면 `None`.
    pub fn open(&self) -> Option<(Client<'_, CH, Q>, Server<'_, CH, Q>)> {
        let (req_p, req_c) = self.reqs.split()?;
        let (done_p, done_c) = self.dones.split()?;
        let (rd_w, rd_r) = self.rd.split()?;
        let (wr_w, wr_r) = self.wr.split()?;
        Some((Client { req: req_p, done: done_c, rd: rd_r, wr: wr_w, changed: [0; CHANGES], changes: 0 }, Server { req: req_c, done: done_p, rd: rd_w, wr: wr_r, stage: None, note: None, held: None, cache: None, job: None, job_reads: 0, save_buf: None }))
    }
}

/// 요청을 못 넣은 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostError {
    /// 대기열이 가득, 또는 보낼 버퍼가 없음 — 나중에 다시
    Busy,
    /// 경로가 너무 길거나 데이터가 `CH` 바이트를 넘음
    TooBig,
}

/// 폴더 목록이 바뀔 수 있는 요청을 몇 개까지 기억하는가 ([`Client::changed_since`])
const CHANGES: usize = 64;

/// 폴더 경로의 지문 (FNV-1a 64, 영문 대소문자 구분 없음)
pub fn dir_hash(dir: &str) -> u64 {
    dir.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01B3))
}

/// 메인 코어 쪽. 모든 함수가 기다리지 않는다.
pub struct Client<'a, const CH: usize, const Q: usize> {
    req: Producer<'a, Req, Q>,
    done: Consumer<'a, Done, Q>,
    rd: Reader<'a, [u8; CH], RD_BUFS>,
    wr: Writer<'a, [u8; CH], 3>,
    /// 저장·만들기·지우기를 부탁해 내용이 바뀐 폴더의 지문 (최근 [`CHANGES`] 개를 돌려 씀)
    changed: [u64; CHANGES],
    changes: u64,
}

impl<const CH: usize, const Q: usize> Client<'_, CH, Q> {
    /// 폴더 목록이 바뀔 수 있는 요청을 지금까지 몇 번 적었는가 ([`Client::changed_since`] 의 기준)
    pub fn change_count(&self) -> u64 {
        self.changes
    }

    /// `since`([`Client::change_count`] 로 받아 둔 값) 뒤에 폴더 `hash`([`dir_hash`])의 내용을 바꿀 부탁이 있었는가. 너무 오래돼 알 수 없어도 `true`
    pub fn changed_since(&self, since: u64, hash: u64) -> bool {
        let n = self.changes.wrapping_sub(since);
        n > CHANGES as u64 || (0..n).any(|k| self.changed[(since.wrapping_add(k) % CHANGES as u64) as usize] == hash)
    }

    fn mark(&mut self, dir: &str) {
        self.changed[(self.changes % CHANGES as u64) as usize] = dir_hash(dir);
        self.changes = self.changes.wrapping_add(1);
    }

    /// `path` 를 쓰거나 만들거나 지운다: 그것이 든 폴더의 목록이 바뀐다
    fn note_change(&mut self, path: &str) {
        let parent = path.rsplit_once('/').map_or("", |p| p.0);
        self.mark(parent);
        // 저장할 때 없는 기록 폴더(`States/…`)는 서버가 만든다: 맨 위 목록도 바뀔 수 있다
        if !parent.is_empty() && !parent.contains('/') {
            self.mark("");
        }
    }

    fn req(tag: u32, op: Op, path: &str, offset: u64, len: u32) -> Result<Req, PostError> {
        if path.len() > PATH_MAX {
            return Err(PostError::TooBig);
        }
        let mut p = [0u8; PATH_MAX];
        p[..path.len()].copy_from_slice(path.as_bytes());
        Ok(Req { tag, op, path: p, path_len: path.len() as u16, offset, len })
    }

    /// 파일 크기를 묻는다. 답은 [`Done::value`].
    pub fn ask_size(&mut self, tag: u32, path: &str) -> Result<(), PostError> {
        let r = Self::req(tag, Op::Size, path, 0, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// `offset` 부터 `len`(≤ `CH`) 바이트 읽기를 요청한다. 데이터는 [`Client::poll`] 이 돌려준다.
    pub fn read(&mut self, tag: u32, path: &str, offset: u64, len: usize) -> Result<(), PostError> {
        if len > CH {
            return Err(PostError::TooBig);
        }
        let r = Self::req(tag, Op::Read, path, offset, len as u32)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 파일을 통째로(≤ `CH` 바이트) 저장하라고 요청한다(끊겨도 옛것 또는 새것).
    pub fn save(&mut self, tag: u32, path: &str, data: &[u8]) -> Result<(), PostError> {
        self.note_change(path);
        if data.len() > CH {
            return Err(PostError::TooBig);
        }
        let r = Self::req(tag, Op::Save, path, 0, data.len() as u32)?;
        if self.req.free() == 0 {
            return Err(PostError::Busy); // 버퍼를 내보낸 뒤 요청이 안 들어가는 일이 없게 먼저 확인(넣는 쪽은 나 하나)
        }
        let mut b = self.wr.acquire().ok_or(PostError::Busy)?;
        b[..data.len()].copy_from_slice(data);
        self.wr.publish(b, u64::from(tag));
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 있는 파일의 `offset` 부터 `data`(≤ `CH` 바이트)를 **크기를 안 바꾸고** 덮어쓰라고 요청한다(하드 이미지 쓰기).
    pub fn write_at(&mut self, tag: u32, path: &str, offset: u64, data: &[u8]) -> Result<(), PostError> {
        if data.len() > CH {
            return Err(PostError::TooBig);
        }
        let r = Self::req(tag, Op::WriteAt, path, offset, data.len() as u32)?;
        if self.req.free() == 0 {
            return Err(PostError::Busy);
        }
        let mut b = self.wr.acquire().ok_or(PostError::Busy)?;
        b[..data.len()].copy_from_slice(data);
        self.wr.publish(b, u64::from(tag));
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 큰 파일(> `CH`)을 저장하려고 서버의 **모음 버퍼** `offset` 자리에 `data`(≤ `CH`) 를 넣는다. 다 넣은 뒤 [`Client::commit`].
    /// 모음 버퍼가 없거나 넘치면 완료가 `NO_SPACE`.
    pub fn append(&mut self, tag: u32, offset: u64, data: &[u8]) -> Result<(), PostError> {
        if data.len() > CH {
            return Err(PostError::TooBig);
        }
        let r = Self::req(tag, Op::Append, "", offset, data.len() as u32)?;
        if self.req.free() == 0 {
            return Err(PostError::Busy);
        }
        let mut b = self.wr.acquire().ok_or(PostError::Busy)?;
        b[..data.len()].copy_from_slice(data);
        self.wr.publish(b, u64::from(tag));
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// `path` 의 `offset` 부터 `len`(≤ `CH`) 바이트를 서버의 옆 자리 `offset` 위치에 읽어 두라고 요청한다. 답의 [`Done::value`] = 읽은 수
    pub fn load(&mut self, tag: u32, path: &str, offset: u64, len: usize) -> Result<(), PostError> {
        if len > CH {
            return Err(PostError::TooBig);
        }
        let r = Self::req(tag, Op::Load, path, offset, len as u32)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// [`Client::load`] 로 모은 앞 `total` 바이트를 `path` 에 통째로 저장하라고 요청한다
    pub fn commit_side(&mut self, tag: u32, path: &str, total: u64) -> Result<(), PostError> {
        self.note_change(path);
        let r = Self::req(tag, Op::CommitSide, path, total, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 모음 버퍼 앞 `total` 바이트를 `path` 에 통째로 저장하라고 요청한다(끊겨도 옛것 또는 새것 — [`Store::save`]).
    pub fn commit(&mut self, tag: u32, path: &str, total: u64) -> Result<(), PostError> {
        self.note_change(path);
        let r = Self::req(tag, Op::Commit, path, total, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 폴더 `path`(빈 문자열 = 루트)의 항목을 `skip` 개 건너뛰고 한 조각(≤ `CH` 바이트) 달라고 요청한다.
    /// 결과는 [`Client::poll`] 이 `out` 에 [`dirent`] 꾸러미로 돌려주고, [`Done::list_info`] 가 항목 수·남았는지·바이트 수를 알려 준다.
    pub fn list(&mut self, tag: u32, path: &str, skip: u32) -> Result<(), PostError> {
        let r = Self::req(tag, Op::List, path, u64::from(skip), 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 폴더 `path` 를 만들라고 요청한다(부모는 있어야 함, 이미 있으면 성공). 결과는 [`Done::status`].
    pub fn mkdir(&mut self, tag: u32, path: &str) -> Result<(), PostError> {
        self.note_change(path);
        let r = Self::req(tag, Op::Mkdir, path, 0, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 파일 `path` 를 지우라고 요청한다(폴더는 못 지움). 결과는 [`Done::status`].
    pub fn remove(&mut self, tag: u32, path: &str) -> Result<(), PostError> {
        self.note_change(path);
        let r = Self::req(tag, Op::Remove, path, 0, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// IO 코어에 멈추라고 알린다.
    pub fn stop(&mut self) -> Result<(), PostError> {
        let r = Self::req(0, Op::Stop, "", 0, 0)?;
        self.req.push(r).map_err(|_| PostError::Busy)
    }

    /// 끝난 요청 하나. 읽기 데이터는 `out` 앞에 복사된다(`out` 이 모자라면 앞부분만; `value` 는 실제 읽은 크기).
    pub fn poll(&mut self, out: &mut [u8]) -> Option<Done> {
        let d = self.done.pop()?;
        if d.has_data {
            // 읽기 결과 버퍼는 완료와 같은 순서로 온다. 세대 = 꼬리표.
            while let Some(b) = self.rd.take() {
                if b.generation() == u64::from(d.tag) {
                    let n = if d.is_list() { d.list_info().2 } else { d.value as usize }.min(out.len()).min(CH);
                    out[..n].copy_from_slice(&b[..n]);
                    break;
                }
            }
        }
        Some(d)
    }
}

/// IO 코어 쪽.
pub struct Server<'a, const CH: usize, const Q: usize> {
    req: Consumer<'a, Req, Q>,
    done: Producer<'a, Done, Q>,
    rd: Writer<'a, [u8; CH], RD_BUFS>,
    wr: Reader<'a, [u8; CH], 3>,
    /// 큰 파일 모음 버퍼 (`Append`·`Commit`) — 없으면 그 요청은 `NO_SPACE`
    stage: Option<&'a mut [u8]>,
    /// 방금 처리한 요청의 기록(시스템 보기 > 디스크용). [`Server::take_note`] 로 꺼낸다
    note: Option<Note>,
    /// 완료 링이 가득 차 아직 못 넣은 완료 (다음 [`Server::step`] 이 먼저 넣음)
    held: Option<Done>,
    /// 읽기 창고 (저장장치 개편 3단계) — 없으면 읽기는 저장소로 바로
    cache: Option<rdcache::ReadCache<'a>>,
    /// 걸음 저장 중인 일 (개편 6단계) — 있는 동안 다른 파일 읽기·크기는 먼저 받고, 다른 쓰기는 뒤에 둔다
    job: Option<Job>,
    /// 지금 걸음 저장 사이에 먼저 받은 읽기 수
    job_reads: u8,
    /// 작은 통째 저장(`Save`)을 걸음으로 하려고 자료를 옮겨 두는 곳 (`CH` 바이트) — 없으면 그 저장은 한 번에
    save_buf: Option<&'a mut [u8]>,
}

/// 걸음 저장의 자료가 있는 곳
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    /// 모음 버퍼 앞 (`Commit`)
    Stage,
    /// 모음 버퍼의 옆 자리 (`CommitSide`)
    Side,
    /// [`Server::set_save_buf`] 의 곳 (`Save`)
    Buf,
}

#[derive(Clone, Copy)]
struct Job {
    r: Req,
    src: Src,
    fs: fs::SaveJob,
    /// USB 가 빠지거나 바뀜 — 더 쓰지 않고 오류로 끝냄
    dead: bool,
}

/// 방금 처리한 파일 요청 하나의 기록 (시스템 보기 > 성능 > 디스크 에 보이는 "최근 접근" 한 줄).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    /// 쓰기(저장·이어쓰기·폴더 만들기·지우기)면 `true`, 읽기(크기·읽기·목록)면 `false`
    pub write: bool,
    /// 경로의 끝 39 바이트
    pub path: [u8; 40],
    pub plen: u8,
}

/// [`Server::step`] 의 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// 요청이 없었다
    Idle,
    /// 요청 하나를 처리했다
    Did,
    /// 멈추라는 요청을 받았다
    Stop,
    /// 완료 링이 가득: 처리한 완료를 쥐고 있고 메인이 비울 때까지 다음 요청을 안 받는다 (기다리지 않고 돌아옴)
    Busy,
}

impl<'a, const CH: usize, const Q: usize> Server<'a, CH, Q> {
    /// 큰 파일 모음 버퍼를 준다(IO 코어가 쓸 메모리 — 저장할 수 있는 가장 큰 파일 크기).
    pub fn set_stage(&mut self, stage: &'a mut [u8]) {
        self.stage = Some(stage);
    }

    /// 읽기 창고 메모리를 준다 ([`rdcache::BYTES`] 권장). 이 뒤로 읽기는 창고를 거치고, 쉬는 틈에 [`Server::prefetch`] 가 앞을 채운다
    pub fn set_cache(&mut self, mem: &'a mut [u8]) {
        self.cache = Some(rdcache::ReadCache::new(mem));
    }

    /// 창고를 비운다 (USB 메모리가 빠지거나 바뀜). 걸음 저장 중이면 그 저장은 더 쓰지 않고 오류(`IO`)로 끝낸다 — 볼륨이 바뀌었을 수 있다
    pub fn forget_cache(&mut self) {
        if let Some(c) = self.cache.as_mut() {
            c.clear();
        }
        if let Some(j) = self.job.as_mut() {
            j.dead = true;
        }
    }

    /// 작은 통째 저장을 걸음으로 하려고 쓸 곳을 준다 (`CH` 바이트 이상)
    pub fn set_save_buf(&mut self, mem: &'a mut [u8]) {
        self.save_buf = (mem.len() >= CH).then_some(mem);
    }

    /// 걸음 저장 중인가
    pub fn saving(&self) -> bool {
        self.job.is_some()
    }

    /// 걸음 저장 한 걸음. 끝나면(성공·실패) 완료를 넣는다
    fn job_step<S: Store>(&mut self, store: &mut S) -> Step {
        let Some(mut j) = self.job.take() else { return Step::Idle };
        NOW.store(1 << 31 | (j.r.op as u32) << 8 | u32::from(j.fs.stage()), core::sync::atomic::Ordering::Relaxed);
        let raw = &j.r.path[..usize::from(j.r.path_len)];
        let path = core::str::from_utf8(raw).unwrap_or("");
        let res = if j.dead {
            Err(Error::Io)
        } else {
            let n = match j.src {
                Src::Buf => j.r.len as usize,
                Src::Stage | Src::Side => j.r.offset as usize,
            };
            let data = match j.src {
                Src::Stage => self.stage.as_deref().and_then(|s| s.get(..n)),
                Src::Side => self.stage.as_deref().and_then(|s| s[side_at(s.len())..].get(..n)),
                Src::Buf => self.save_buf.as_deref().and_then(|s| s.get(..n)),
            };
            match data {
                Some(d) => store.save_step(path, d, &mut j.fs),
                None => Err(Error::OutOfRange),
            }
        };
        if let Ok(false) = res {
            self.job = Some(j);
            return Step::Did;
        }
        NOW.store((j.r.op as u32) << 8 | 0xFF, core::sync::atomic::Ordering::Relaxed);
        // 걸음 사이에 읽은 옛 내용이 창고에 남지 않게 다시 잊는다
        let p = core::str::from_utf8(&j.r.path[..usize::from(j.r.path_len)]).unwrap_or("");
        if !p.is_empty() {
            self.forget(p);
        }
        let mut d = Done { tag: j.r.tag, status: status::OK, value: 0, has_data: false, list: false };
        match res {
            Ok(_) => d.value = if j.src == Src::Buf { u64::from(j.r.len) } else { j.r.offset },
            Err(e) => d.status = code_of(&e),
        }
        self.finish(d)
    }

    /// 걸음 저장 중 다음 요청을 먼저 받아도 되는가: 다른 파일의 읽기·크기만 (같은 파일은 저장 뒤 차례를 지킴, 쓰기·목록은 뒤에)
    fn may_jump(&self, r: &Req) -> bool {
        let Some(j) = self.job.as_ref() else { return true };
        matches!(r.op, Op::Read | Op::Size) && !r.path[..usize::from(r.path_len)].eq_ignore_ascii_case(&j.r.path[..usize::from(j.r.path_len)])
    }

    /// 요청이 없을 때 부름: 창고가 이어 읽는 파일의 다음 블록 하나를 미리 읽는다. 한 일이 있으면 `true` (요청을 쥐고 있으면 안 함)
    pub fn prefetch<S: Store>(&mut self, store: &mut S) -> bool {
        if self.held.is_some() {
            return false;
        }
        self.cache.as_mut().is_some_and(|c| c.prefetch(store))
    }

    /// 마지막 [`Server::step`] 이 처리한 요청의 기록을 꺼낸다(한 번 꺼내면 비움). 멈춤·빈 걸음에는 없다.
    pub fn take_note(&mut self) -> Option<Note> {
        self.note.take()
    }

    /// 완료를 넣는다. 링이 가득이면(드묾) 쥐어 두고 [`Step::Busy`] — IO 코어가 돌며 키·소리·네트워크를 계속 돌볼 수 있게
    fn finish(&mut self, d: Done) -> Step {
        match self.done.push(d) {
            Ok(()) => Step::Did,
            Err(_) => {
                self.held = Some(d);
                Step::Busy
            }
        }
    }

    fn forget(&mut self, path: &str) {
        if let Some(c) = self.cache.as_mut() {
            c.forget(path);
        }
    }

    /// 요청 하나를 처리한다(없으면 `Idle`).
    pub fn step<S: Store>(&mut self, store: &mut S) -> Step {
        if let Some(d) = self.held.take() {
            return self.finish(d); // 완료 순서를 지키려고 이것부터
        }
        if self.job.is_some() {
            // 걸음 저장 중: 다른 파일 읽기는 먼저 (READS_PER_STEP 번까지), 그 밖에는 저장 한 걸음
            let jump = self.req.peek().is_some_and(|r| self.may_jump(&r));
            if !jump || self.job_reads >= READS_PER_STEP {
                self.job_reads = 0;
                return self.job_step(store);
            }
            self.job_reads += 1;
        }
        let Some(r) = self.req.pop() else { return Step::Idle };
        NOW.store(u32::from(self.job.is_some()) << 31 | (r.op as u32) << 8, core::sync::atomic::Ordering::Relaxed);
        let mut d = Done { tag: r.tag, status: status::OK, value: 0, has_data: false, list: r.op == Op::List };
        let path = core::str::from_utf8(&r.path[..usize::from(r.path_len)]).ok();
        if r.op != Op::Stop && r.op != Op::Append {
            let raw = &r.path[..usize::from(r.path_len)];
            let raw = &raw[raw.len().saturating_sub(39)..];
            let mut n = Note { write: !matches!(r.op, Op::Size | Op::Read | Op::List | Op::Load), path: [0; 40], plen: raw.len().min(255) as u8 };
            n.path[..raw.len()].copy_from_slice(raw);
            self.note = Some(n);
        }
        // 읽기 창고: 통째 저장(모음 버퍼)·지우기는 그 파일을 잊는다 (성공·실패 모두 — 실패한 저장은 무엇이 남았는지 모름)
        if let (Some(p), Op::Commit | Op::CommitSide | Op::Remove) = (path, r.op) {
            self.forget(p);
        }
        match r.op {
            Op::Stop => return Step::Stop,
            Op::Size => match path.map(|p| store.size(p)) {
                Some(Ok(n)) => d.value = n,
                Some(Err(e)) => d.status = code_of(&e),
                None => d.status = status::BAD_REQUEST,
            },
            Op::Read => match path {
                None => d.status = status::BAD_REQUEST,
                Some(p) => match self.rd.acquire() {
                    None => d.status = status::BUSY,
                    Some(mut b) => match match self.cache.as_mut() {
                        Some(c) => c.read(store, p, r.offset, &mut b[..r.len as usize]),
                        None => store.read(p, r.offset, &mut b[..r.len as usize]),
                    } {
                        Ok(n) => {
                            d.value = n as u64;
                            d.has_data = true;
                            self.rd.publish(b, u64::from(r.tag));
                        }
                        Err(e) => {
                            // 실패해도 버퍼를 완료와 함께 내보내 받는 쪽이 되돌리게 한다. 그냥 놓으면 되돌림이 다음 자료 읽기까지 미뤄져,
                            // 없는 파일 읽기가 세 번 쌓이면 모든 읽기가 "바쁨" 으로 영영 막힌다
                            d.status = code_of(&e);
                            d.has_data = true;
                            self.rd.publish(b, u64::from(r.tag));
                        }
                    },
                },
            },
            Op::List => match path {
                None => d.status = status::BAD_REQUEST,
                Some(p) => match self.rd.acquire() {
                    None => d.status = status::BUSY,
                    Some(mut b) => match store.list(p, r.offset as u32, &mut b[..]) {
                        Ok((count, used, more)) => {
                            d.value = u64::from(count.min(0xFFFF)) | (u64::from(more) << 16) | ((used as u64) << 32);
                            d.has_data = true;
                            self.rd.publish(b, u64::from(r.tag));
                        }
                        Err(e) => {
                            d.status = code_of(&e);
                            d.has_data = true; // 위와 같은 까닭: 버퍼를 받는 쪽이 되돌리게
                            self.rd.publish(b, u64::from(r.tag));
                        }
                    },
                },
            },
            Op::Mkdir | Op::Remove => match path {
                None => d.status = status::BAD_REQUEST,
                Some(p) => {
                    let res = if r.op == Op::Mkdir { store.mkdir(p) } else { store.remove(p) };
                    if let Err(e) = res {
                        d.status = code_of(&e);
                    }
                }
            },
            Op::Commit => match (path, self.stage.as_deref()) {
                (Some(_), Some(s)) if r.offset <= s.len() as u64 => return self.start_job(store, r, Src::Stage),
                (Some(_), _) => d.status = status::NO_SPACE,
                _ => d.status = status::BAD_REQUEST,
            },
            Op::Load => match (path, self.stage.as_deref_mut()) {
                (Some(p), Some(s)) => {
                    let base = side_at(s.len());
                    let from = base.saturating_add(r.offset as usize);
                    match s.get_mut(from..from.saturating_add(r.len as usize)) {
                        Some(dst) => match store.read(p, r.offset, dst) {
                            Ok(n) => d.value = n as u64,
                            Err(e) => d.status = code_of(&e),
                        },
                        None => d.status = status::NO_SPACE,
                    }
                }
                (Some(_), None) => d.status = status::NO_SPACE,
                _ => d.status = status::BAD_REQUEST,
            },
            Op::CommitSide => match (path, self.stage.as_deref()) {
                (Some(_), Some(s)) => match s[side_at(s.len())..].get(..r.offset as usize) {
                    Some(_) => return self.start_job(store, r, Src::Side),
                    None => d.status = status::NO_SPACE,
                },
                (Some(_), None) => d.status = status::NO_SPACE,
                _ => d.status = status::BAD_REQUEST,
            },
            Op::Save | Op::WriteAt | Op::Append => {
                // 보낸 버퍼를 반드시 꺼내 비운다(실패해도).
                let mut data = None;
                while let Some(b) = self.wr.take() {
                    if b.generation() == u64::from(r.tag) {
                        data = Some(b);
                        break;
                    }
                }
                // 작은 통째 저장: 자료를 옮겨 두고 걸음으로 (버퍼는 바로 돌려줌)
                if r.op == Op::Save && self.save_buf.is_some() && data.is_some() && let Some(p) = path {
                    if let Some(b) = data.take()
                        && let Some(dst) = self.save_buf.as_deref_mut().and_then(|s| s.get_mut(..r.len as usize))
                    {
                        dst.copy_from_slice(&b[..r.len as usize]);
                    }
                    drop(data);
                    self.forget(p);
                    return self.start_job(store, r, Src::Buf);
                }
                match (path, data) {
                    (Some(_), Some(b)) if r.op == Op::Append => {
                        let data = &b[..r.len as usize];
                        let dst = self.stage.as_deref_mut().and_then(|s| s.get_mut(r.offset as usize..(r.offset as usize).checked_add(data.len())?));
                        match dst {
                            Some(dst) => {
                                dst.copy_from_slice(data);
                                d.value = u64::from(r.len);
                            }
                            None => d.status = status::NO_SPACE,
                        }
                    }
                    (Some(p), Some(b)) => {
                        let data = &b[..r.len as usize];
                        let res = if r.op == Op::WriteAt { store.write_at(p, r.offset, data) } else { store.save(p, data) };
                        // 창고: 제자리 쓰기가 되면 그 자리도 새 내용으로, 통째 저장·실패면 그 파일을 잊음
                        if let Some(c) = self.cache.as_mut() {
                            if r.op == Op::WriteAt && res.is_ok() {
                                c.wrote(p, r.offset, data);
                            } else {
                                c.forget(p);
                            }
                        }
                        match res {
                            Ok(()) => d.value = u64::from(r.len),
                            Err(e) => d.status = code_of(&e),
                        }
                    }
                    _ => d.status = status::BAD_REQUEST,
                }
            }
        }
        self.finish(d)
    }

    /// 걸음 저장을 시작하고 첫 걸음을 한다
    fn start_job<S: Store>(&mut self, store: &mut S, r: Req, src: Src) -> Step {
        self.job = Some(Job { r, src, fs: fs::SaveJob::default(), dead: false });
        self.job_reads = 0;
        self.job_step(store)
    }

    /// 멈춤 요청이 올 때까지 계속 처리한다(IO 코어의 루프). 쉴 때는 `idle` 을 부른다(예: MWAIT·spin_loop).
    pub fn serve<S: Store>(&mut self, store: &mut S, mut idle: impl FnMut()) {
        loop {
            match self.step(store) {
                Step::Stop => return,
                Step::Idle | Step::Busy => idle(),
                Step::Did => {}
            }
        }
    }
}


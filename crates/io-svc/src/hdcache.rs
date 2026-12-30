// made in Kim.T.W. 수정일 : 2026-12-30
//! 하드 이미지 블록 캐시: 메인 코어가 **기다리지 않고** 큰 파일(하드 디스크 이미지)을 읽고 쓰게 한다 (9.0.23 `hdcache` 의 비동기판).
//!
//! - 파일을 `CH` 바이트 블록으로 나눠 `N` 칸에 기억한다. 있는 블록은 바로 복사(`Ready`), 없으면 IO 코어에 읽기를 요청하고 `Pending` 을 돌려준다
//!   (에뮬은 그 동안 "디스크 바쁨"으로 처리하거나 다음 프레임에 다시 부른다 — 메인은 멈추지 않는다).
//! - 블록 끝까지 읽혔으면 **다음 블록을 미리 요청**한다(순차 읽기가 대부분).
//! - 쓰기는 **쓰기 통과**: 캐시에 있으면 고쳐 두고, IO 코어에 `write_at` 을 요청한다. 한 번에 한 블록 안의 범위만(섹터 정렬 쓰기는 늘 그렇다).
//!   요청은 IO 코어가 들어온 순서대로 처리하므로 같은 자리를 쓴 뒤 읽으면 새것이 읽힌다.
//! - 읽기를 걸어 둔 블록에 쓰기가 들어오면 그 읽기 결과는 낡은 것이라 버린다(`stale`).

use crate::{Client, Done, PATH_MAX, PostError, RD_BUFS, status};
use core::task::Poll;

/// 쓰기 요청의 꼬리표 표시 비트(읽기 꼬리표와 섞이지 않게).
const WRITE_BIT: u32 = 1 << 31;
/// 같은 완료 큐를 나눠 쓰는 다른 사용자(플로피 저장 등)의 꼬리표 표시 비트 — 읽기 꼬리표는 이 비트를 쓰지 않는다.
const OTHER_BIT: u32 = 1 << 30;
/// 둘째 캐시(IDE 슬레이브)의 꼬리표 표시 비트 — 같은 완료 큐를 마스터 캐시와 나눠 쓸 때 어느 쪽 것인지 가른다([`HdCache::unit_of`]). 읽기·쓰기 꼬리표 모두 이 비트를 가진다
const UNIT_BIT: u32 = 1 << 29;
/// 일련번호는 비트 28 아래에서 돈다 (윗자리 `B` 는 다른 사용자 — `shell::doneroute::SYNC_BASE` — 와 겹치지 않게)
const TAG_WRAP: u32 = 1 << 28;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Empty,
    /// 읽기 요청 중(꼬리표)
    Loading(u32),
    Ready,
    /// 읽기 실패(상태 코드) — 다음 `read` 가 오류로 알려 주고 칸을 비운다
    Failed(u8),
}

struct Slot<const CH: usize> {
    block: u64,
    st: St,
    /// 읽기를 걸어 둔 사이에 쓰기가 들어왔다 → 도착하는 읽기 결과는 버린다
    stale: bool,
    len: usize,
    stamp: u32,
    data: [u8; CH],
}

impl<const CH: usize> Slot<CH> {
    /// 처음 값은 모든 바이트가 0 (정적 자리가 실행 파일에 실리지 않고 0 으로 잡히게, 2026-12-12). 빈 칸의 `block` 은 보지 않는다(`st` 가 `Empty`).
    const EMPTY: Self = Self { block: 0, st: St::Empty, stale: false, len: 0, stamp: 0, data: [0; CH] };

    /// 칸을 비운다(`data` 는 건드리지 않아 큰 배열을 복사하지 않는다).
    fn clear(&mut self) {
        self.block = u64::MAX;
        self.st = St::Empty;
        self.stale = false;
        self.len = 0;
    }
}

/// 파일 하나(`path`)의 블록 캐시. `CH` = 블록 크기(= `Shared` 의 `CH`), `N` = 칸 수.
pub struct HdCache<const CH: usize, const N: usize> {
    /// 파일 경로 (`None` = 아직 안 정함 = 빈 글자 — 처음 값이 0 이 되게)
    path: Option<&'static str>,
    slots: [Slot<CH>; N],
    scratch: [u8; CH],
    clock: u32,
    next_tag: u32,
    /// 이 캐시가 만드는 꼬리표에 더할 비트(마스터 0, 슬레이브 [`UNIT_BIT`])
    unit_bit: u32,
    writes_inflight: u32,
    /// 끝난 쓰기 중 실패한 수와 마지막 실패 상태(저장 실패를 에뮬이 알아채는 용도)
    pub write_errors: u32,
    pub last_write_status: u8,
    /// `true` 면 `read`·`write` 가 완료 큐를 직접 비우지 않는다 — 바깥(여러 사용자가 큐를 나눠 쓸 때)이 한 곳에서 `poll` 해
    /// 태그로 갈라 [`HdCache::handle`] 에 넘긴다(다른 사용자의 완료 통지를 훔치지 않게).
    external_poll: bool,
}

impl<const CH: usize, const N: usize> HdCache<CH, N> {
    pub const fn new(path: &'static str) -> Self {
        Self::new_unit(path, 0)
    }

    /// `unit` 1 = 슬레이브용(꼬리표에 [`UNIT_BIT`] — 마스터 캐시와 완료 큐를 나눠 써도 [`HdCache::unit_of`] 로 가른다), 0 = [`HdCache::new`] 와 같음
    /// 빈 `path` 와 `unit` 0 이면 모든 바이트가 0 인 값이 된다 — 큰 정적 캐시가 실행 파일에 실리지 않는다 (2026-12-12).
    /// 슬레이브 캐시는 정적 자리를 0 으로 두고 쓰기 전에 [`HdCache::set_unit`] 으로 꼬리표 비트를 넣는다.
    pub const fn new_unit(path: &'static str, unit: u8) -> Self {
        assert!(path.len() <= PATH_MAX);
        Self {
            path: if path.is_empty() { None } else { Some(path) },
            slots: [const { Slot::EMPTY }; N],
            scratch: [0; CH],
            clock: 0,
            next_tag: 0, // 0 은 쓰지 않는 번호 — 꼬리표를 만들 때 1 로 본다 (`take_tag`)
            unit_bit: if unit != 0 { UNIT_BIT } else { 0 },
            writes_inflight: 0,
            write_errors: 0,
            last_write_status: status::OK,
            external_poll: false,
        }
    }

    /// 슬레이브(1)·마스터(0) 꼬리표 비트를 정한다 ([`HdCache::new_unit`] 과 같은 뜻). 칸은 건드리지 않는다.
    pub fn set_unit(&mut self, unit: u8) {
        self.unit_bit = if unit != 0 { UNIT_BIT } else { 0 };
    }

    /// 이번 일련번호 (1 ..`TAG_WRAP`, 처음 값 0 은 1 로 본다)
    fn tag_now(&self) -> u32 {
        self.next_tag.max(1)
    }

    /// 요청이 들어갔을 때 일련번호를 하나 올린다
    fn tag_used(&mut self) {
        let n = self.tag_now();
        self.next_tag = if n + 1 >= TAG_WRAP { 1 } else { n + 1 };
    }

    /// 완료 큐를 바깥이 비우는 방식으로 바꾼다([`HdCache::handle`] 참고).
    pub fn set_external_poll(&mut self, on: bool) {
        self.external_poll = on;
    }

    /// 완료 통지를 받을 때 읽기 데이터를 담을 칸(`Client::poll` 의 `out`).
    pub fn scratch_mut(&mut self) -> &mut [u8; CH] {
        &mut self.scratch
    }

    /// 걸어 둔 읽기도 쓰기도 없다(= 완료를 기다리는 것이 없다).
    pub fn idle(&self) -> bool {
        self.writes_inflight == 0 && !self.slots.iter().any(|s| matches!(s.st, St::Loading(_)))
    }

    /// 이 캐시의 태그인가(읽기 = 위 비트 둘 다 0, 쓰기 = 비트 31). 비트 30 은 다른 사용자(플로피 저장)가 쓴다.
    pub fn owns_tag(tag: u32) -> bool {
        tag & WRITE_BIT != 0 || tag & OTHER_BIT == 0
    }

    /// 이 캐시의 꼬리표([`HdCache::owns_tag`])가 슬레이브 것(1)인지 마스터 것(0)인지
    pub fn unit_of(tag: u32) -> u8 {
        u8::from(tag & UNIT_BIT != 0)
    }

    /// 파일을 나중에 정한다(정적 자리에 두고 실행 중에 경로를 받을 때). 캐시는 비운다.
    pub fn set_path(&mut self, path: &'static str) {
        assert!(path.len() <= PATH_MAX);
        self.path = if path.is_empty() { None } else { Some(path) };
        for s in &mut self.slots {
            s.clear();
        }
    }

    /// USB 가 빠졌다 다시 꽂혔다: 읽어 둔 것을 버린다 (그 사이 다른 PC 에서 이미지가 바뀌었을 수 있음). 읽는 중인 것도 도착하면 버린다
    pub fn forget(&mut self) {
        for s in &mut self.slots {
            match s.st {
                St::Loading(_) => s.stale = true,
                _ => s.clear(),
            }
        }
    }

    /// 아직 끝나지 않은 쓰기 요청 수(0 이면 쓴 것이 모두 IO 코어에서 끝났다 — 끄기 전에 확인).
    pub fn writes_pending(&self) -> u32 {
        self.writes_inflight
    }

    /// 끝난 요청을 거둬 칸을 채운다. `read`/`write` 가 먼저 부르므로 따로 안 불러도 되지만, 놀 때 불러 두면 미리 읽기가 빨리 반영된다.
    /// (`external_poll` 이면 아무것도 안 한다 — 바깥이 큐를 비운다.)
    pub fn service<const Q: usize>(&mut self, c: &mut Client<'_, CH, Q>) {
        if self.external_poll {
            return;
        }
        while let Some(d) = c.poll(&mut self.scratch) {
            self.handle(&d);
        }
    }

    /// 완료 통지 하나를 처리한다(`poll(self.scratch_mut())` 로 받은 것). 이 캐시의 것이 아니면([`HdCache::owns_tag`]) 호출하지 말 것.
    pub fn handle(&mut self, d: &Done) {
        self.handle_with(d, None);
    }

    /// [`HdCache::handle`] 인데 읽은 자료가 다른 캐시의 `scratch` 에 들어와 있을 때(같은 큐를 한 곳에서만 `poll` 하는 바깥이 마스터 캐시의 칸으로 받았을 때) 그 자료(`data`)를 쓴다.
    pub fn handle_data(&mut self, d: &Done, data: &[u8]) {
        self.handle_with(d, Some(data));
    }

    fn handle_with(&mut self, d: &Done, data: Option<&[u8]>) {
        if d.tag & WRITE_BIT != 0 {
            self.writes_inflight = self.writes_inflight.saturating_sub(1);
            if d.status != status::OK {
                self.write_errors += 1;
                self.last_write_status = d.status;
            }
            return;
        }
        let Some(s) = self.slots.iter_mut().find(|s| s.st == St::Loading(d.tag)) else { return };
        if s.stale {
            s.clear(); // 낡은 읽기 결과
        } else if d.status == status::BUSY {
            s.clear(); // 서버의 읽기 버퍼가 순간 모자랐다 — 실패가 아니라 다시 요청하면 된다
        } else if d.status == status::OK {
            let src = data.unwrap_or(&self.scratch[..]);
            let n = (d.value as usize).min(CH).min(src.len());
            s.data[..n].copy_from_slice(&src[..n]);
            s.len = n;
            s.st = St::Ready;
        } else {
            s.st = St::Failed(d.status);
        }
    }

    /// `offset` 가 든 블록이 지금 캐시에 읽혀 있는가(진단·시험용).
    pub fn cached(&self, offset: u64) -> bool {
        self.find(offset / CH as u64).is_some_and(|i| self.slots[i].st == St::Ready)
    }

    fn find(&self, block: u64) -> Option<usize> {
        self.slots.iter().position(|s| s.st != St::Empty && s.block == block)
    }

    /// 쓸 칸: 빈 칸, 아니면 가장 오래 안 쓴 (읽는 중이 아닌) 칸.
    fn victim(&self) -> Option<usize> {
        if let Some(i) = self.slots.iter().position(|s| s.st == St::Empty) {
            return Some(i);
        }
        self.slots.iter().enumerate().filter(|(_, s)| !matches!(s.st, St::Loading(_))).min_by_key(|(_, s)| s.stamp).map(|(i, _)| i)
    }

    /// 블록 읽기를 요청한다. 요청이 들어갔거나 이미 있으면 `true`.
    fn request<const Q: usize>(&mut self, c: &mut Client<'_, CH, Q>, block: u64) -> bool {
        if self.find(block).is_some() {
            return true;
        }
        // 걸어 둔 읽기가 서버의 읽기 버퍼 수에 이르면 더 걸지 않는다(걸어 봐야 BUSY)
        if self.slots.iter().filter(|s| matches!(s.st, St::Loading(_))).count() >= RD_BUFS {
            return false;
        }
        let Some(i) = self.victim() else { return false };
        let tag = self.unit_bit | self.tag_now();
        match c.read(tag, self.path.unwrap_or(""), block * CH as u64, CH) {
            Ok(()) => {
                self.tag_used();
                let s = &mut self.slots[i];
                s.block = block;
                s.st = St::Loading(tag);
                s.stale = false;
                s.len = 0;
                s.stamp = self.clock;
                true
            }
            Err(PostError::Busy | PostError::TooBig) => false,
        }
    }

    /// `offset` 부터 `out.len()` 바이트를 읽는다. 모두 캐시에 있으면 `Ready(Ok(복사한 바이트 수))`(파일 끝에서 짧아질 수 있음).
    /// 없으면 읽기를 요청하고 `Pending` — 나중에 같은 인자로 다시 부른다. 읽기가 실패했으면 `Ready(Err(상태 코드))`.
    pub fn read<const Q: usize>(&mut self, c: &mut Client<'_, CH, Q>, offset: u64, out: &mut [u8]) -> Poll<Result<usize, u8>> {
        self.service(c);
        if out.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let end = offset + out.len() as u64;
        let (b0, b1) = (offset / CH as u64, (end - 1) / CH as u64);
        if b1 - b0 >= N as u64 {
            return Poll::Ready(Err(status::BAD_REQUEST)); // 한 번에 칸 수보다 많은 블록에 걸칠 수 없다
        }
        let mut pending = false;
        for b in b0..=b1 {
            match self.find(b).map(|i| (i, self.slots[i].st)) {
                Some((_, St::Ready)) => {}
                Some((_, St::Loading(_))) => pending = true,
                Some((i, St::Failed(s))) => {
                    self.slots[i].clear();
                    return Poll::Ready(Err(s));
                }
                _ => {
                    if !self.request(c, b) {
                        // 칸이 없거나 대기열이 가득 — 나중에 다시
                    }
                    pending = true;
                }
            }
        }
        if pending {
            return Poll::Pending;
        }
        self.clock = self.clock.wrapping_add(1);
        let mut done = 0usize;
        for b in b0..=b1 {
            let Some(i) = self.find(b) else { break };
            self.slots[i].stamp = self.clock;
            let s = &self.slots[i];
            let from = if b == b0 { (offset % CH as u64) as usize } else { 0 };
            let want = (out.len() - done).min(CH - from);
            let have = s.len.saturating_sub(from).min(want);
            out[done..done + have].copy_from_slice(&s.data[from..from + have]);
            done += have;
            if have < want {
                break; // 파일 끝
            }
        }
        // 순차 읽기를 위해 다음 블록 미리 요청(마지막 블록이 꽉 찼을 때만 — 끝난 파일을 헛되이 읽지 않게)
        if let Some(i) = self.find(b1)
            && self.slots[i].len == CH
        {
            let _ = self.request(c, b1 + 1);
        }
        Poll::Ready(Ok(done))
    }

    /// `offset` 부터 `data` 를 **크기를 안 바꾸고** 덮어쓴다(쓰기 통과). 한 블록 안의 범위여야 한다.
    /// 요청이 들어가면 `Ready(Ok)`(끝난 것은 아님 — [`HdCache::writes_pending`]), 대기열이 가득이면 `Pending`.
    pub fn write<const Q: usize>(&mut self, c: &mut Client<'_, CH, Q>, offset: u64, data: &[u8]) -> Poll<Result<(), u8>> {
        self.service(c);
        if data.is_empty() {
            return Poll::Ready(Ok(()));
        }
        let (b, e) = (offset / CH as u64, (offset + data.len() as u64 - 1) / CH as u64);
        if b != e {
            return Poll::Ready(Err(status::BAD_REQUEST));
        }
        let tag = WRITE_BIT | self.unit_bit | self.tag_now();
        match c.write_at(tag, self.path.unwrap_or(""), offset, data) {
            Ok(()) => {
                self.tag_used();
                self.writes_inflight += 1;
                if let Some(i) = self.find(b) {
                    let from = (offset % CH as u64) as usize;
                    let s = &mut self.slots[i];
                    match s.st {
                        St::Ready if from + data.len() <= s.len => s.data[from..from + data.len()].copy_from_slice(data),
                        St::Ready => s.st = St::Empty, // 모르는 범위(파일 끝 밖) — 버리고 다시 읽게
                        St::Loading(_) => s.stale = true,
                        _ => {}
                    }
                    if s.st == St::Empty {
                        s.clear();
                    }
                }
                Poll::Ready(Ok(()))
            }
            Err(PostError::Busy) => Poll::Pending,
            Err(PostError::TooBig) => Poll::Ready(Err(status::BAD_REQUEST)),
        }
    }
}

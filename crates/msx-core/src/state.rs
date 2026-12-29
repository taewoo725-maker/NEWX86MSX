// made in Kim.T.W. 수정일 : 2026-12-25
//! 상태 저장·불러오기 (S2d — 마스터님 결정 11-25: **R 형식 먼저**, 9.0.23 `.sta` 읽기는 장치 이관이 끝난 뒤 따로).
//!
//! 틀은 9.0.23 `msxstate.c` 와 같다: 파일 머리 8 바이트 뒤에 덩이(chunk)들 `[이름 4][판 u32][길이 u32][내용, 4 바이트 맞춤]`,
//! 장치마다 덩이 하나, 모르는 덩이는 건너뜀. 머리는 9.0.23 의 `X86MSXS2` 가 아니라 **`X86MSXR1`**(서로의 파일을 잘못 읽지 않게).
//! 덩이 내용은 9.0.23 `COR2` 처럼 **필드 기록**의 줄: `[이름 길이 u8][이름 "a.b.c"][종류 u8][개수 u32][값 — 작은 끝(LE)]`.
//! 불러올 때 이름으로 맞춰 종류·개수가 같으면 덮고, 다르면 그 필드만 건너뜀(켠 상태 그대로, 건너뜀 목록에 이름) — 필드를 더하거나 빼도 옛 파일이 읽힌다.
//! CPU·기계(`MACH`) 덩이에서 파일에 없는 새 필드는 9.0.23 `cor2_read` 처럼 보고 없이 그대로 둔다. 메모리(`MEM `) 덩이만은 영역·칸 표가 기계마다 달라
//! 필드가 하나라도 없거나 다르면 불러오지 않는다([`LoadError::Core`]).
//!
//! 구조체마다 [`Field::st`] 하나(필드를 이름과 함께 차례로 방문)를 쓰고, 저장·크기 세기·불러오기가 모두 같은 함수를 지난다(어긋날 수 없음).
//! C 처럼 구조체 메모리를 통째로 복사하지 않는다(`unsafe` 없음). 디스크 이미지·하드 저장소·웨이브 롬처럼 **바깥에서 꽂는 것은 저장하지 않는다**
//! — 껍데기가 매체 경로를 자기 덩이에 적고 다시 꽂는다(9.0.23 `FEHD`·`st_cart_reinsert` 와 같은 방식).

use crate::machine::Machine;
use crate::msx::{IoObserver, Msx};

/// 파일 머리
pub const MAGIC: &[u8; 8] = b"X86MSXR1";
/// 덩이 머리 크기 (9.0.23 `ST_CHUNK_HDR`)
pub const CHUNK_HDR: usize = 12;
/// 기계 덩이의 판 (필드 기록 꼴이 바뀌면 올림)
const VER: u32 = 1;

// 값 종류(`Prim`)·값 줄(`Leaf`/`Sl`)·방문 트레이트(`Visit`·`Field`)·`each`·`en`·`idx`·`st_fields!` 는 구조조정 P2 에서 `msx-state` 로 옮겼다
// (칩 크레이트 msx-audio·msx-video 도 자기 구조체의 `Field` 를 구현하므로). 길은 그대로 `msx_core::state::*`·`crate::st_fields!`.
pub use msx_state::{Field, Leaf, Prim, Sl, Visit, each, en};
pub(crate) use msx_state::idx;
use msx_state::st_fields;

/// 이름 마디 쌓기 ("a.b.c")
struct Path {
    b: [u8; 120],
    n: usize,
    marks: [u8; 8],
    depth: usize,
}

impl Path {
    const fn new() -> Self {
        Self { b: [0; 120], n: 0, marks: [0; 8], depth: 0 }
    }
    fn push(&mut self, s: &str) {
        if self.depth < self.marks.len() {
            self.marks[self.depth] = self.n as u8;
        }
        self.depth += 1;
        self.add(s);
    }
    fn add(&mut self, s: &str) {
        if self.n > 0 && self.n < self.b.len() {
            self.b[self.n] = b'.';
            self.n += 1;
        }
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
    }
    fn pop(&mut self) {
        if self.depth > 0 {
            self.depth -= 1;
            if self.depth < self.marks.len() {
                self.n = usize::from(self.marks[self.depth]);
            }
        }
    }
    /// 마디 + 이름 (임시로 붙였다가 떼어 낸다)
    fn with<R>(&mut self, name: &str, f: impl FnOnce(&[u8]) -> R) -> R {
        let keep = self.n;
        self.add(name);
        let r = f(&self.b[..self.n.min(255)]);
        self.n = keep;
        r
    }
    fn reset(&mut self) {
        self.n = 0;
        self.depth = 0;
    }
}

/// 덩이 하나 쓰기 (9.0.23 `st_put`). 자리가 모자라면 `None`.
pub fn put_chunk(out: &mut [u8], tag: [u8; 4], ver: u32, data: &[u8]) -> Option<usize> {
    let pad = (4 - (data.len() & 3)) & 3;
    let total = CHUNK_HDR + data.len() + pad;
    let o = out.get_mut(..total)?;
    o[..4].copy_from_slice(&tag);
    o[4..8].copy_from_slice(&ver.to_le_bytes());
    o[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    o[CHUNK_HDR..CHUNK_HDR + data.len()].copy_from_slice(data);
    o[CHUNK_HDR + data.len()..].fill(0);
    Some(total)
}

/// 덩이 찾기 (9.0.23 `st_find`): 파일 머리 뒤에서. (판, 내용)
pub fn find_chunk(file: &[u8], tag: [u8; 4]) -> Option<(u32, &[u8])> {
    let buf = file.strip_prefix(MAGIC.as_slice())?;
    let mut p = 0usize;
    while p + CHUNK_HDR <= buf.len() {
        let ver = u32::from_le_bytes(buf[p + 4..p + 8].try_into().ok()?);
        let len = u32::from_le_bytes(buf[p + 8..p + 12].try_into().ok()?) as usize;
        if len > buf.len() - p - CHUNK_HDR {
            return None; // 잘린 파일
        }
        if buf[p..p + 4] == tag {
            return Some((ver, &buf[p + CHUNK_HDR..p + CHUNK_HDR + len]));
        }
        p += CHUNK_HDR + len + ((4 - (len & 3)) & 3);
    }
    None
}

/// 쓰는 쪽 (`out = None` 이면 크기만 셈)
struct Saver<'o> {
    out: Option<&'o mut [u8]>,
    n: usize,
    ok: bool,
    open: Option<usize>,
    path: Path,
}

impl Saver<'_> {
    fn bytes(&mut self, b: &[u8]) {
        if let Some(o) = self.out.as_deref_mut() {
            match o.get_mut(self.n..self.n + b.len()) {
                Some(d) => d.copy_from_slice(b),
                None => self.ok = false,
            }
        }
        self.n += b.len();
    }
    fn close(&mut self) {
        if let Some(at) = self.open.take() {
            let len = self.n - at - CHUNK_HDR;
            let pad = (4 - (len & 3)) & 3;
            self.bytes(&[0u8; 3][..pad]);
            if let Some(o) = self.out.as_deref_mut()
                && let Some(d) = o.get_mut(at + 8..at + 12)
            {
                d.copy_from_slice(&(len as u32).to_le_bytes());
            }
        }
    }
}

impl Visit for Saver<'_> {
    fn loading(&self) -> bool {
        false
    }
    fn chunk(&mut self, tag: [u8; 4]) {
        self.close();
        self.path.reset();
        self.open = Some(self.n);
        self.bytes(&tag);
        self.bytes(&VER.to_le_bytes());
        self.bytes(&[0; 4]);
    }
    fn enter(&mut self, name: &str) {
        self.path.push(name);
    }
    fn leave(&mut self) {
        self.path.pop();
    }
    fn leaf(&mut self, name: &str, l: &mut dyn Leaf) {
        let mut nb = [0u8; 256];
        let nl = self.path.with(name, |full| {
            nb[..full.len()].copy_from_slice(full);
            full.len()
        });
        self.bytes(&[nl as u8]);
        self.bytes(&nb[..nl]);
        self.bytes(&[l.kind()]);
        self.bytes(&(l.count() as u32).to_le_bytes());
        let len = l.count() * l.elem();
        if let Some(o) = self.out.as_deref_mut() {
            match o.get_mut(self.n..self.n + len) {
                Some(d) => l.put(d),
                None => self.ok = false,
            }
        }
        self.n += len;
    }
}

/// 불러오기에서 건너뛴 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// 건너뛴 필드 수(파일에 없거나 종류·개수가 다름)
    pub skipped: usize,
    /// 그 앞의 몇 개 이름
    pub first: [[u8; 48]; 4],
    pub first_len: [u8; 4],
}

impl Report {
    const fn new() -> Self {
        Self { skipped: 0, first: [[0; 48]; 4], first_len: [0; 4] }
    }
    fn note(&mut self, name: &[u8]) {
        if self.skipped < self.first.len() {
            let n = name.len().min(48);
            self.first[self.skipped][..n].copy_from_slice(&name[..n]);
            self.first_len[self.skipped] = n as u8;
        }
        self.skipped += 1;
    }
    /// 건너뛴 필드 이름 `i` 번째(앞 4 개까지)
    pub fn name(&self, i: usize) -> &str {
        core::str::from_utf8(&self.first[i][..usize::from(self.first_len[i])]).unwrap_or("?")
    }
}

struct Loader<'b> {
    file: &'b [u8],
    cur: Option<&'b [u8]>,
    at: usize,
    path: Path,
    rep: Report,
    /// 맞는지 보기만 (덮지 않음)
    dry: bool,
    /// 지금 덩이가 CPU·기계·메모리인가, 메모리인가(필드가 모두 맞아야 함), 이어 갈 수 없게 맞지 않은 수
    in_core: bool,
    in_mem: bool,
    core_bad: usize,
}

impl<'b> Loader<'b> {
    fn new(file: &'b [u8], dry: bool) -> Self {
        Self { file, cur: None, at: 0, path: Path::new(), rep: Report::new(), dry, in_core: false, in_mem: false, core_bad: 0 }
    }
    /// 건너뜀 보고 (`fatal` = 이어 갈 수 없음)
    fn skip(&mut self, name: &[u8], fatal: bool) {
        self.rep.note(name);
        if fatal {
            self.core_bad += 1;
        }
    }
}

/// 기록 하나
struct Rec<'c> {
    name: &'c [u8],
    kind: u8,
    count: usize,
    data: &'c [u8],
    next: usize,
}

fn record(c: &[u8], at: usize) -> Option<Rec<'_>> {
    let nl = usize::from(*c.get(at)?);
    let name = c.get(at + 1..at + 1 + nl)?;
    let k = *c.get(at + 1 + nl)?;
    let cnt = u32::from_le_bytes(c.get(at + 2 + nl..at + 6 + nl)?.try_into().ok()?) as usize;
    let esz = match k {
        1 | 2 | 9 => 1,
        3 | 4 => 2,
        5 | 6 => 4,
        7 | 8 | 10 | 11 => 8,
        _ => return None,
    };
    let start = at + 6 + nl;
    let data = c.get(start..start.checked_add(cnt.checked_mul(esz)?)?)?;
    Some(Rec { name, kind: k, count: cnt, data, next: start + data.len() })
}

impl Visit for Loader<'_> {
    fn loading(&self) -> bool {
        true
    }
    fn chunk(&mut self, tag: [u8; 4]) {
        self.path.reset();
        self.at = 0;
        self.in_core = CORE_TAGS.contains(&tag);
        self.in_mem = tag == *b"MEM ";
        self.cur = find_chunk(self.file, tag).filter(|(v, _)| *v == VER).map(|(_, d)| d);
        if self.cur.is_none() {
            // CPU·기계·메모리 덩이가 없거나 판이 다르면 이어 갈 수 없음 (9.0.23 msx_st_check: COR2 가 없거나 판이 다르면 거부)
            self.skip(&tag, self.in_core);
        }
    }
    fn enter(&mut self, name: &str) {
        self.path.push(name);
    }
    fn leave(&mut self) {
        self.path.pop();
    }
    fn leaf(&mut self, name: &str, l: &mut dyn Leaf) {
        let Some(c) = self.cur else { return };
        let mut nb = [0u8; 256];
        let nl = self.path.with(name, |full| {
            nb[..full.len()].copy_from_slice(full);
            full.len()
        });
        let want = &nb[..nl];
        // 대개 차례가 같으므로 지금 자리부터, 없으면 처음부터
        let mut found = None;
        for start in [self.at, 0] {
            let mut p = start;
            while let Some(r) = record(c, p) {
                if r.name == want {
                    found = Some((r.kind, r.count, r.data, r.next));
                    break;
                }
                p = r.next;
                if start == 0 && p >= self.at && self.at != 0 {
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        match found {
            Some((k, cnt, data, next)) if k == l.kind() && l.fits(cnt) => {
                if !self.dry {
                    l.get(data);
                }
                self.at = next;
            }
            // CPU·기계 덩이는 9.0.23 COR2(cor2_read) 규칙: 파일에 없는 새 필드는 켠 상태 그대로(보고도 안 함), 종류·개수가 다른 필드만 건너뜀(보고) — 실패로 치지 않음.
            // 메모리 덩이(영역·칸 표)는 기계가 같아야 하므로 하나라도 없거나 다르면 이어 갈 수 없음 (9.0.23 도 MRAM 이 없으면 거부, 크기는 파일 것을 그대로 씀 — 이 판은 영역 크기를 못 바꿈)
            None if self.in_core && !self.in_mem => {}
            _ => {
                let mut w = [0u8; 256];
                w[..want.len()].copy_from_slice(want);
                self.skip(&w[..want.len()], self.in_mem);
            }
        }
    }
}

/// CPU·기계·메모리 덩이 (덩이가 없으면 이어 갈 수 없음 — 메모리는 그 안 필드도 모두 맞아야 함: 메모리 크기가 다르면 다른 기계)
const CORE_TAGS: [[u8; 4]; 3] = [*b"CPU ", *b"MACH", *b"MEM "];

/// 기계 전체를 방문한다 (덩이 차례: CPU·기계·메모리·장치들)
pub(crate) fn visit<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, v: &mut dyn Visit) {
    v.chunk(*b"CPU ");
    m.cpu.st(v, "cpu");
    v.chunk(*b"MACH");
    st_fields!(v, m; int_vec, frame, frame_start, line_budget, cur_line, line_start, io_stall, r800_ref, r800_acc, r800_pct, irq, sched, io);
    v.chunk(*b"MEM ");
    // 쓴 블록까지만 — 실행 중 카트리지용 여유(33 MiB)까지 담으면 저장 버퍼(32 MiB)를 넘어 "너무 큼" 이 됐다 (2026-12-29)
    if !v.loading() {
        m.mem.set_save_blocks(usize::from(m.dev.sys.free_block));
    }
    m.mem.st(v, "mem");
    m.mem.set_save_blocks(0); // 기계 상태가 아니므로 남기지 않음
    m.dev.st_chunks(v);
}

/// 기계 덩이들의 크기(바이트)
pub fn machine_size<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) -> usize {
    let mut s = Saver { out: None, n: 0, ok: true, open: None, path: Path::new() };
    visit(m, &mut s);
    s.close();
    s.n
}

/// 파일 머리를 쓴다(8 바이트). 그 뒤에 껍데기 덩이·[`save_machine`] 을 잇는다.
pub fn begin(out: &mut [u8]) -> Option<usize> {
    out.get_mut(..8)?.copy_from_slice(MAGIC);
    Some(8)
}

/// 기계 덩이들을 `out` 에 쓰고 길이를 돌려준다(자리가 모자라면 `None`).
pub fn save_machine<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, out: &mut [u8]) -> Option<usize> {
    let mut s = Saver { out: Some(out), n: 0, ok: true, open: None, path: Path::new() };
    visit(m, &mut s);
    s.close();
    s.ok.then_some(s.n)
}

/// 불러오기 실패
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// 머리가 `X86MSXR1` 가 아님 (9.0.23 `.sta` 포함)
    NotRState,
    /// CPU·기계·메모리 덩이가 없거나, 판이 다르거나, 메모리 덩이 안 필드가 하나라도 없거나 맞지 않음(예: 메모리 크기가 다른 기계) — 이어 갈 수 없음.
    /// CPU·기계 덩이 안 필드는 9.0.23 COR2 처럼 없으면 그대로·다르면 그 필드만 건너뜀(대조 점검 30번).
    /// 이때는 기계를 하나도 바꾸지 않는다(먼저 맞는지만 본 뒤 덮음).
    Core,
}

/// 파일 전체(`X86MSXR1` + 덩이들)에서 기계 상태를 덮는다. 같은 설정으로 만든 기계여야 한다(껍데기가 기종·매체를 먼저 맞춤).
/// 파일에 없는 필드·장치는 지금 값 그대로(건너뜀 보고).
pub fn load_machine<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, file: &[u8]) -> Result<Report, LoadError> {
    if !file.starts_with(MAGIC) {
        return Err(LoadError::NotRState);
    }
    let mut check = Loader::new(file, true);
    visit(m, &mut check);
    if check.core_bad > 0 {
        return Err(LoadError::Core);
    }
    let mut l = Loader::new(file, false);
    visit(m, &mut l);
    m.dev.state_fixup();
    m.dev.sound_engines_resync();
    crate::msx::net_reapply(m);
    Ok(l.rep)
}


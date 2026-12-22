// made in Kim.T.W. 수정일 : 2026-12-22
//! USB 전체 용량 사용 — 9.0.23 C `kernel/usbgrow.c` 를 같은 순서·같은 계산으로 옮긴 것.
//!
//! 첫 파티션(63 MiB 같은 작은 FAT32)을 한 바이트도 고치지 않고, 그 바로 뒤(1 MiB 맞춤)부터 디스크 끝까지 새 FAT32 를 만든다.
//!   ① 검사   MBR 첫 항목이 FAT32(0B/0C)인지, 나머지 항목이 비었는지, 뒤에 128 MiB 이상 늘릴 빈 공간이 있는지
//!   ② 목록   옛 파일 시스템의 폴더·파일 목록과 크기만 읽는다(내용은 메모리에 올리지 않음)
//!   ③ 만들기 새 구역: 예약 32섹터(부트·FSInfo·백업 6·7) + FAT 2개 + 폴더들(짧은 이름 `NAME~N` + 긴 이름 항목)
//!   ④ 복사   파일 내용을 옛 구역에서 새 구역으로 섹터째(연속 배치)
//!   ⑤ 확인   새 구역을 FAT 읽기 코드로 다시 열어 부트 영역·FAT·폴더·파일 내용을 옛것과 하나씩 비교
//!   ⑥ 전환   맨 마지막에 MBR 첫 항목만 새 구역으로 바꾼다(쓴 뒤 다시 읽어 확인, 세 번까지)
//! ⑥ 앞에서 무슨 일이 생겨도 MBR 은 그대로라서 옛 구역으로 그대로 부팅된다. 옛 구역은 쓰이지 않는 빈 자리로 남는다.
//!
//! 할당 없음·`unsafe` 없음. 호출자가 주는 `mem` 한 덩어리 안에 모두 둔다:
//! `[ 폴더 버퍼 2개 | …빈 곳… | 이름(뒤에서부터 쌓음) | 노드 표 4096개 | 복사 버퍼 2개 | 예약 영역 2개 ]`.
//! 옛 파일을 읽는 [`crate::fat::Fat`] 와 새 구역을 여는 `Fat` 가 같은 디스크를 함께 써야 하므로 `RefCell` 로 감싼 작은 어댑터를 쓴다.
//!
//! C 와 일부러 다른 곳: ① 옛 파일의 구간(extent)을 배열(256개 제한)에 모으지 않고 `Fat::extents` 콜백으로 바로 복사·비교한다
//! (조각이 아무리 많아도 됨). ② 파일은 경로로 다시 찾지 않고 목록에서 받은 노드를 그대로 쓴다(같은 이름 중복에도 정확).
//! ③ 날짜는 `Fat::walk` 가 주는 고친 날짜·시각을 쓴다(C 는 만든 날짜를 먼저 씀). ④ 이름은 UTF-16 로 바꿀 때 4바이트 글자도 정확히 다룬다.
//! ⑤ MBR 을 쓰기 전과 쓴 뒤에 `flush()` 를 부른다(C 의 FlushBlocks).

use crate::fat::{Fat, Flow, Kind};
use crate::{BlockRead, BlockWrite, IoError};
use core::cell::RefCell;

/// 노드(파일·폴더) 최대 수
const MAX_NODES: usize = 4096;
/// 새 구역은 연속 배치라 파일 하나가 1~2 구간이면 됨
const MAX_EXT_NEW: usize = 16;
/// 한 번에 읽고 쓰는 섹터 수
const CHUNK: usize = 64;
/// 노드 표 한 칸의 바이트 수
const NODE_SZ: usize = 40;
const BUF_BYTES: usize = CHUNK * 512;
/// 예약 영역(부트·FSInfo·백업 …) 섹터 수
const RSVD: u32 = 32;
const RS_BYTES: usize = RSVD as usize * 512;
/// `mem` 맨 뒤의 고정 칸: 노드 표 + 복사·비교 버퍼 2개 + 예약 영역 2개
const FIXED: usize = MAX_NODES * NODE_SZ + 2 * BUF_BYTES + 2 * RS_BYTES;
const PATH_MAX: usize = 1024;

/// `mem` 최소 크기(바이트). 고정 칸(256 KiB) 말고 폴더 버퍼 2개와 이름이 들어갈 자리가 있어야 한다. 파일이 많으면(폴더 하나가 수백 KiB) 8 MiB 이상,
/// C 처럼 64 MiB 를 주면 4096개가 모두 긴 이름이어도 넉넉하다.
pub const MIN_MEM: usize = 1 << 20;

/// 실행 결과. C: 0 성공 / 1 이미 전체 크기 / -1 실패.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GrowResult {
    Done,
    AlreadyFull,
    /// 파티션 표를 쓰는 중에 실패해 바뀌었는지 알 수 없다 — 부른 쪽은 USB 쓰기를 막고 다시 시작해야 한다
    Unsure(&'static str),
    Failed(&'static str),
}

/// 진행 알림.
pub trait GrowObserver {
    /// 퍼센트 0..=100 과 단계 이름("scan","list","format","FAT","dirs","copy","verify","mbr","done") — C 의 progress(pct, what)
    fn progress(&mut self, pct: u8, what: &'static str);
    /// 자세한 글: 지금 복사·확인 중인 파일 (done 번째 / total 개, 경로 "\\ROMS\\a.rom"). 단계가 끝나면 total=0 으로 비움
    fn detail(&mut self, done: u32, total: u32, path: &str);
}

fn say<O: GrowObserver>(obs: &mut O, pct: u64, what: &'static str) {
    obs.progress(pct.min(100) as u8, what);
}

// ---------------------------------------------------------------------------------------------
// 디스크 어댑터: 옛 구역 `Fat`·새 구역 `Fat`·직접 쓰기가 같은 디스크를 번갈아 쓴다(한 번에 하나만 빌림).
// ---------------------------------------------------------------------------------------------

struct Rd<'c, 'd, D: BlockWrite> {
    c: &'c RefCell<&'d mut D>,
}

impl<D: BlockWrite> BlockRead for Rd<'_, '_, D> {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        self.c.borrow_mut().read(lba, buf)
    }
}

/// 읽기. `true` = 실패
fn rd<D: BlockWrite>(c: &RefCell<&mut D>, lba: u64, buf: &mut [u8]) -> bool {
    c.borrow_mut().read(lba, buf).is_err()
}

/// 쓰기. `true` = 실패
fn wr<D: BlockWrite>(c: &RefCell<&mut D>, lba: u64, buf: &[u8]) -> bool {
    c.borrow_mut().write(lba, buf).is_err()
}

/// 여러 섹터 쓰기 (64섹터씩)
fn write_secs<D: BlockWrite>(c: &RefCell<&mut D>, mut lba: u64, mut n: u64, data: &[u8]) -> bool {
    let mut off = 0usize;
    while n > 0 {
        let k = n.min(CHUNK as u64) as usize;
        if wr(c, lba, &data[off..off + k * 512]) {
            return true;
        }
        lba += k as u64;
        n -= k as u64;
        off += k * 512;
    }
    false
}

/// 여러 섹터 읽기 (64섹터씩)
fn read_secs<D: BlockWrite>(c: &RefCell<&mut D>, mut lba: u64, mut n: u64, data: &mut [u8]) -> bool {
    let mut off = 0usize;
    while n > 0 {
        let k = n.min(CHUNK as u64) as usize;
        if rd(c, lba, &mut data[off..off + k * 512]) {
            return true;
        }
        lba += k as u64;
        n -= k as u64;
        off += k * 512;
    }
    false
}

/// 0 으로 채운 섹터 쓰기. `scratch` 는 64섹터 버퍼(여기서 0 으로 채움)
fn write_zero<D: BlockWrite>(c: &RefCell<&mut D>, mut lba: u64, mut n: u64, scratch: &mut [u8]) -> bool {
    scratch[..BUF_BYTES].fill(0);
    while n > 0 {
        let k = n.min(CHUNK as u64) as usize;
        if wr(c, lba, &scratch[..k * 512]) {
            return true;
        }
        lba += k as u64;
        n -= k as u64;
    }
    false
}

fn w16(p: &mut [u8], o: usize, v: u16) {
    p[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn w32(p: &mut [u8], o: usize, v: u32) {
    p[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

fn r32(p: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]])
}

/// 파티션 표 없이 디스크 첫 섹터부터 FAT32 인가 (릴리스 img 를 그대로 구운 USB). 맞으면 그 파일 시스템의 섹터 수.
fn whole_disk_fat32(s: &[u8]) -> Option<u64> {
    let ok = s[510] == 0x55
        && s[511] == 0xAA
        && s[11] == 0
        && s[12] == 2 // 512 바이트 섹터
        && s[13].is_power_of_two()
        && (s[14] != 0 || s[15] != 0) // 예약 섹터
        && (s[16] == 1 || s[16] == 2) // FAT 수
        && s[22] == 0
        && s[23] == 0 // FAT32 는 16 비트 FAT 크기가 0
        && &s[82..90] == b"FAT32   ";
    let total = r32(s, 32);
    (ok && total != 0).then_some(u64::from(total))
}

/// 첫 파티션 크기(섹터). 실패 None (C: `usbgrow_part_sectors`)
pub fn part_sectors<D: BlockRead>(d: &mut D) -> Option<u64> {
    let mut mbr = [0u8; 512];
    if d.read(0, &mut mbr).is_err() || mbr[510] != 0x55 || mbr[511] != 0xAA {
        return None;
    }
    Some(whole_disk_fat32(&mbr).unwrap_or_else(|| u64::from(r32(&mbr, 446 + 12))))
}

/// 늘릴 만한가 — `run` 이 `AlreadyFull` 을 돌려줄 조건을 미리 따져 본다 (첫 파티션이 2048 섹터에서 시작한다고 보고 계산).
/// 창을 열자마자 "이미 전체 크기" 를 보이는 데 쓴다. 가장자리에서 어긋나도 `run` 이 다시 확인한다.
pub fn worth(part_sectors: u64, disk_sectors: u64) -> bool {
    let new_start = (2048 + part_sectors + 2047) & !2047u64;
    if new_start >= disk_sectors {
        return false;
    }
    let mut total = disk_sectors - new_start;
    if new_start + total > 0xFFFF_FFFF {
        total = 0xFFFF_FFFF - new_start;
    }
    total &= !7u64;
    total >= part_sectors + 262_144
}

// ---------------------------------------------------------------------------------------------
// 노드 표 (mem 안의 고정 배열)
// ---------------------------------------------------------------------------------------------

/// 파일·폴더 하나 (C 의 `Node`)
#[derive(Clone, Copy)]
struct Ent {
    /// 이름(UTF-8)이 든 `front` 안 위치와 길이
    name_off: u32,
    name_len: u16,
    /// 부모 노드 번호(-1 = 루트)
    parent: i32,
    is_dir: bool,
    /// 긴 이름 항목이 필요한가(`make_sfn` 의 반환)
    lfn: bool,
    size: u32,
    /// 옛 파일 시스템의 첫 클러스터(복사할 때 씀)
    old: u32,
    date: u16,
    time: u16,
    /// 새 파일 시스템의 첫 클러스터, 클러스터 수
    first: u32,
    nclus: u32,
    sfn: [u8; 11],
}

impl Ent {
    const fn blank() -> Self {
        Self { name_off: 0, name_len: 0, parent: -1, is_dir: false, lfn: false, size: 0, old: 0, date: 0, time: 0, first: 0, nclus: 0, sfn: [0; 11] }
    }
}

struct Tab<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl Tab<'_> {
    fn u32_at(&self, i: usize, o: usize) -> u32 {
        r32(self.b, i * NODE_SZ + o)
    }

    fn get(&self, i: usize) -> Ent {
        let r = &self.b[i * NODE_SZ..(i + 1) * NODE_SZ];
        let mut sfn = [0u8; 11];
        sfn.copy_from_slice(&r[28..39]);
        Ent {
            name_off: r32(r, 0),
            size: r32(r, 4),
            old: r32(r, 8),
            first: r32(r, 12),
            nclus: r32(r, 16),
            date: u16::from_le_bytes([r[20], r[21]]),
            time: u16::from_le_bytes([r[22], r[23]]),
            name_len: u16::from_le_bytes([r[24], r[25]]),
            parent: i32::from(i16::from_le_bytes([r[26], r[27]])),
            sfn,
            is_dir: r[39] & 1 != 0,
            lfn: r[39] & 2 != 0,
        }
    }

    fn put(&mut self, i: usize, e: &Ent) {
        let r = &mut self.b[i * NODE_SZ..(i + 1) * NODE_SZ];
        w32(r, 0, e.name_off);
        w32(r, 4, e.size);
        w32(r, 8, e.old);
        w32(r, 12, e.first);
        w32(r, 16, e.nclus);
        w16(r, 20, e.date);
        w16(r, 22, e.time);
        w16(r, 24, e.name_len);
        w16(r, 26, e.parent as i16 as u16);
        r[28..39].copy_from_slice(&e.sfn);
        r[39] = u8::from(e.is_dir) | (u8::from(e.lfn) << 1);
    }

    fn push(&mut self, e: &Ent) {
        let n = self.n;
        self.put(n, e);
        self.n += 1;
    }

    fn parent(&self, i: usize) -> i32 {
        i32::from(i16::from_le_bytes([self.b[i * NODE_SZ + 26], self.b[i * NODE_SZ + 27]]))
    }

    fn is_dir(&self, i: usize) -> bool {
        self.b[i * NODE_SZ + 39] & 1 != 0
    }

    fn nclus(&self, i: usize) -> u32 {
        self.u32_at(i, 16)
    }

    fn first(&self, i: usize) -> u32 {
        self.u32_at(i, 12)
    }
}

/// 이름 영역(`front` 의 뒤쪽). `base` = 그 영역이 `front` 안에서 시작하는 위치
struct Names<'a> {
    base: usize,
    b: &'a [u8],
}

impl Names<'_> {
    fn get(&self, e: &Ent) -> &str {
        let s = (e.name_off as usize).wrapping_sub(self.base);
        self.b.get(s..s + usize::from(e.name_len)).and_then(|x| core::str::from_utf8(x).ok()).unwrap_or("")
    }
}

/// 노드의 경로 "\폴더\파일" (뒤에서부터 채움). 너무 길면 None
fn node_path<'b>(tab: &Tab, names: &Names, k: usize, out: &'b mut [u8; PATH_MAX]) -> Option<&'b str> {
    let mut at = PATH_MAX;
    let mut j = k as i32;
    while j >= 0 {
        let e = tab.get(j as usize);
        let nm = names.get(&e).as_bytes();
        if nm.len() + 1 > at {
            return None;
        }
        at -= nm.len();
        out[at..at + nm.len()].copy_from_slice(nm);
        at -= 1;
        out[at] = b'\\';
        j = e.parent;
    }
    core::str::from_utf8(&out[at..]).ok()
}

// ---------------------------------------------------------------------------------------------
// ② 폴더·파일 목록 (크기만, 내용은 안 읽음)
// ---------------------------------------------------------------------------------------------

struct Lister<'a> {
    front: &'a mut [u8],
    /// 이름이 쌓인 맨 앞 위치(`front[lim..]` 가 이름 영역)
    lim: usize,
    bytes_total: u64,
}

/// 폴더 하나의 항목들을 노드 표 끝에 덧붙이고 `(첫 번호, 끝 번호)` 를 돌려준다
fn list_children<R: BlockRead>(fat: &mut Fat<R>, dir: crate::Node, parent: i32, tab: &mut Tab, lst: &mut Lister) -> Result<(usize, usize), &'static str> {
    let first = tab.n;
    let mut err: Option<&'static str> = None;
    let res = fat.walk(dir, &mut |e| {
        if tab.n >= MAX_NODES {
            err = Some("too many files");
            return Flow::Stop;
        }
        let nm = e.name.as_bytes();
        if nm.len() > lst.lim {
            err = Some("not enough memory for names");
            return Flow::Stop;
        }
        lst.lim -= nm.len();
        lst.front[lst.lim..lst.lim + nm.len()].copy_from_slice(nm);
        let (mdate, mtime) = ((e.mtime >> 16) as u16, e.mtime as u16);
        // C: 날짜가 없으면 2026-10-01. 시각은 시·분만(초는 버림)
        let (date, time) = if mdate != 0 { (mdate, mtime & 0xFFE0) } else { ((46 << 9) | (10 << 5) | 1, 0) };
        let is_dir = e.node.is_dir;
        let size = if is_dir { 0 } else { e.node.size as u32 };
        let ent = Ent { name_off: lst.lim as u32, name_len: nm.len() as u16, parent, is_dir, size, old: e.node.cluster, date, time, ..Ent::blank() };
        tab.push(&ent);
        if !is_dir {
            lst.bytes_total += u64::from(size);
        }
        Flow::Continue
    });
    if res.is_err() {
        return Err("cannot read folder");
    }
    if let Some(m) = err {
        return Err(m);
    }
    Ok((first, tab.n))
}

/// 루트부터 모든 폴더를 C 와 같은 순서(폴더의 자식들을 먼저 한꺼번에, 그다음 하위 폴더를 차례로 깊이 우선)로 읽는다. 재귀 없이 부모 번호로 되돌아간다.
fn read_tree<R: BlockRead, O: GrowObserver>(fat: &mut Fat<R>, tab: &mut Tab, lst: &mut Lister, obs: &mut O) -> Result<(), &'static str> {
    let root = fat.root();
    let (mut f, mut l) = list_children(fat, root, -1, tab, lst)?;
    let mut p: i32 = -1; // 지금 [f, l) 의 부모
    loop {
        if let Some(k) = (f..l).find(|&k| tab.is_dir(k)) {
            let old = tab.get(k).old;
            say(obs, 5, "list");
            (f, l) = list_children(fat, crate::Node { is_dir: true, size: 0, cluster: old, contiguous: false, entry: None }, k as i32, tab, lst)?;
            p = k as i32;
            continue;
        }
        // 이 폴더 안에 더 들어갈 곳이 없다 → 형제 폴더로, 없으면 한 층 위로
        loop {
            if p < 0 {
                return Ok(());
            }
            let pu = p as usize;
            let par = tab.parent(pu);
            let mut j = pu + 1;
            let mut next = None;
            while j < tab.n && tab.parent(j) == par {
                if tab.is_dir(j) {
                    next = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(k) = next {
                let old = tab.get(k).old;
                say(obs, 5, "list");
                (f, l) = list_children(fat, crate::Node { is_dir: true, size: 0, cluster: old, contiguous: false, entry: None }, k as i32, tab, lst)?;
                p = k as i32;
                break;
            }
            p = par;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 이름: 8.3 짧은 이름 + 긴 이름
// ---------------------------------------------------------------------------------------------

fn sfn_char(c: u32) -> u32 {
    if (0x61..=0x7A).contains(&c) {
        return c - 32;
    }
    if (0x41..=0x5A).contains(&c) || (0x30..=0x39).contains(&c) {
        return c;
    }
    if c < 0x80 && b"$%'-_@~`!(){}^#&".contains(&(c as u8)) {
        return c;
    }
    0
}

/// 짧은 이름 만들기. 돌려주는 `bool` 이 거짓이면(대문자 8.3 으로 똑같이 표현됨) 긴 이름이 필요 없다.
fn make_sfn(tab: &Tab, i: usize, e: &Ent, name: &str) -> ([u8; 11], bool) {
    let mut base = [b' '; 8];
    let mut ext = [b' '; 3];
    let (mut nb, mut ne, mut lossy) = (0usize, 0usize, false);
    let mut dot = name.rfind('.');
    if dot == Some(0) {
        dot = None; // ".abc" 같은 이름
    }
    for ch in name[..dot.unwrap_or(name.len())].chars() {
        let c = ch as u32;
        if c == 0x20 || c == 0x2E {
            lossy = true;
            continue;
        }
        let mut k = sfn_char(c);
        if k == 0 {
            lossy = true;
            k = u32::from(b'_');
        }
        if k != c {
            lossy = true;
        }
        if nb < 8 {
            base[nb] = k as u8;
            nb += 1;
        } else {
            lossy = true;
        }
    }
    if let Some(d) = dot {
        for ch in name[d + 1..].chars() {
            let c = ch as u32;
            let mut k = sfn_char(c);
            if k == 0 {
                lossy = true;
                k = u32::from(b'_');
            }
            if k != c {
                lossy = true;
            }
            if ne < 3 {
                ext[ne] = k as u8;
                ne += 1;
            } else {
                lossy = true;
            }
        }
    }
    if nb == 0 {
        base[0] = b'_';
        nb = 1;
        lossy = true;
    }
    let mut sfn = [b' '; 11];
    sfn[..8].copy_from_slice(&base);
    sfn[8..].copy_from_slice(&ext);
    for n in 1u32..1_000_000 {
        if lossy {
            // NAME~N
            let mut num = [0u8; 8];
            let (mut k, mut v) = (0usize, n);
            loop {
                num[k] = b'0' + (v % 10) as u8;
                k += 1;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            let keep = (8 - 1 - k).min(nb);
            sfn[..8].copy_from_slice(&base);
            for x in &mut sfn[keep..8] {
                *x = b' ';
            }
            sfn[keep] = b'~';
            for q in 0..k {
                sfn[keep + 1 + q] = num[k - 1 - q];
            }
        }
        let mut clash = false;
        for j in 0..tab.n {
            if j != i && tab.parent(j) == e.parent {
                let o = &tab.b[j * NODE_SZ + 28..j * NODE_SZ + 39];
                if o[0] != 0 && o == sfn {
                    clash = true;
                    break;
                }
            }
        }
        if !clash {
            break;
        }
        lossy = true;
    }
    (sfn, lossy)
}

/// 짧은 이름 검사합 (긴 이름 항목이 가리키는 값)
fn sfn_sum(n: &[u8; 11]) -> u8 {
    n.iter().fold(0u8, |s, &c| (if s & 1 != 0 { 0x80u8 } else { 0 }).wrapping_add(s >> 1).wrapping_add(c))
}

/// 이름을 UTF-16 로 (최대 255 단위). 단위 수를 돌려준다
fn utf16_units(name: &str, u: &mut [u16; 260]) -> usize {
    let mut n = 0;
    for ch in name.chars() {
        let mut t = [0u16; 2];
        for &x in ch.encode_utf16(&mut t).iter() {
            if n < 255 {
                u[n] = x;
                n += 1;
            }
        }
    }
    n
}

/// 이 노드가 차지하는 디렉터리 항목 수
fn entry_count(name: &str, lfn: bool) -> usize {
    if !lfn {
        return 1;
    }
    let mut u = [0u16; 260];
    1 + utf16_units(name, &mut u).div_ceil(13)
}

/// 항목(긴 이름 조각들 + 짧은 항목)을 `out[pos..]` 에 쓰고 다음 위치를 돌려준다
fn put_entries(out: &mut [u8], mut pos: usize, d: &Ent, name: &str, lfn: bool) -> usize {
    if lfn {
        let mut u = [0u16; 260];
        let n = utf16_units(name, &mut u);
        let parts = n.div_ceil(13);
        let sum = sfn_sum(&d.sfn);
        const POS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
        for p in (1..=parts).rev() {
            let e = &mut out[pos..pos + 32];
            e.fill(0);
            e[0] = p as u8 | if p == parts { 0x40 } else { 0 };
            e[11] = 0x0F;
            e[13] = sum;
            for (j, &o) in POS.iter().enumerate() {
                let idx = (p - 1) * 13 + j;
                let c = if idx < n {
                    u[idx]
                } else if idx == n {
                    0x0000
                } else {
                    0xFFFF
                };
                w16(e, o, c);
            }
            pos += 32;
        }
    }
    let e = &mut out[pos..pos + 32];
    e.fill(0);
    e[..11].copy_from_slice(&d.sfn);
    if e[0] == 0xE5 {
        e[0] = 0x05;
    }
    e[11] = if d.is_dir { 0x10 } else { 0x20 };
    w16(e, 14, d.time);
    w16(e, 16, d.date);
    w16(e, 18, d.date);
    w16(e, 22, d.time);
    w16(e, 24, d.date);
    w16(e, 20, (d.first >> 16) as u16);
    w16(e, 26, d.first as u16);
    w32(e, 28, d.size);
    pos + 32
}

/// FAT 한 덩어리(`s0` 섹터부터 `k`섹터)의 내용: 연속 배치라 "다음 클러스터" 아니면 끝 표시. 쓸 때와 확인할 때 같이 쓴다
fn fill_fat(out: &mut [u8], s0: u64, k: u32, next: u32, root_clus: u32, tab: &Tab) {
    let out = &mut out[..k as usize * 512];
    out.fill(0);
    let used_fat_secs = (u64::from(next) * 4).div_ceil(512);
    if s0 >= used_fat_secs {
        return;
    }
    let c0 = s0 * 128;
    let c1 = c0 + u64::from(k) * 128;
    for c in c0..c1 {
        let v: u32 = match c {
            0 => 0x0FFF_FFF8,
            1 => 0x0FFF_FFFF,
            _ if c < u64::from(next) => c as u32 + 1,
            _ => 0,
        };
        w32(out, ((c - c0) * 4) as usize, v);
    }
    let mut end = |last: u64| {
        if (c0..c1).contains(&last) && last >= 2 && last < u64::from(next) {
            w32(out, ((last - c0) * 4) as usize, 0x0FFF_FFFF);
        }
    };
    end(u64::from(root_clus) + 1);
    for j in 0..tab.n {
        let nc = tab.nclus(j);
        if nc != 0 {
            end(u64::from(tab.first(j)) + u64::from(nc) - 1);
        }
    }
}

/// 폴더 `d`(-1 = 루트)의 내용을 `out` 에 만든다. 쓸 때와 확인할 때 같이 쓴다
fn build_dir(tab: &Tab, names: &Names, d: i32, out: &mut [u8], root_clus: u32, label: &[u8; 11], cbytes: u32) {
    let nclus = if d < 0 { root_clus } else { tab.nclus(d as usize) };
    out[..nclus as usize * cbytes as usize].fill(0);
    let mut pos = 0usize;
    if d < 0 {
        out[..11].copy_from_slice(label);
        out[11] = 0x08;
        pos = 32;
    } else {
        let nd = tab.get(d as usize);
        let mut dot = Ent { is_dir: true, date: nd.date, time: nd.time, first: nd.first, sfn: [b' '; 11], ..Ent::blank() };
        dot.sfn[0] = b'.';
        pos = put_entries(out, pos, &dot, "", false);
        dot.sfn[1] = b'.';
        dot.first = if nd.parent < 0 { 0 } else { tab.first(nd.parent as usize) };
        pos = put_entries(out, pos, &dot, "", false);
    }
    for j in 0..tab.n {
        if tab.parent(j) == d {
            let e = tab.get(j);
            pos = put_entries(out, pos, &e, names.get(&e), e.lfn);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 실행
// ---------------------------------------------------------------------------------------------

/// 전체 용량 사용을 실행한다 (C: `usbgrow_run`).
///
/// `disk_sectors` = 디스크 전체 섹터 수. `mem` = 작업 메모리([`MIN_MEM`] 이상, 파일이 많으면 더). 한 번에 최대 64섹터(32 KiB)씩 읽고 쓴다.
/// 이 함수는 끝날 때까지 돌아오지 않는다(호출하는 쪽이 다른 코어에서 돌린다). 진행은 `obs` 로 알린다.
/// 성공하면 [`GrowResult::Done`] — 파티션 표가 바뀌었으니 다시 시작해야 한다.
pub fn run<D: BlockWrite, O: GrowObserver>(d: &mut D, disk_sectors: u64, mem: &mut [u8], obs: &mut O) -> GrowResult {
    match run_inner(d, disk_sectors, mem, obs) {
        Ok(r) => r,
        Err(e) => GrowResult::Failed(e),
    }
}

fn run_inner<D: BlockWrite, O: GrowObserver>(d: &mut D, disk_sectors: u64, mem: &mut [u8], obs: &mut O) -> Result<GrowResult, &'static str> {
    let cell = RefCell::new(d);
    let cell = &cell;
    // ① 검사
    say(obs, 2, "scan");
    let mut mbr = [0u8; 512];
    if rd(cell, 0, &mut mbr) || mbr[510] != 0x55 || mbr[511] != 0xAA {
        return Err("cannot read MBR");
    }
    let whole = whole_disk_fat32(&mbr); // 파티션 표 없는 USB: 옛 구역 = 0 부터 그 FAT 끝까지
    let (old_start, old_size) = match whole {
        Some(n) => (0, n as u32),
        None => (r32(&mbr, 446 + 8), r32(&mbr, 446 + 12)),
    };
    if whole.is_none() {
        if mbr[446 + 4] != 0x0B && mbr[446 + 4] != 0x0C {
            return Err("first partition is not FAT32");
        }
        if mbr[446 + 16..446 + 64].iter().any(|&b| b != 0) {
            return Err("this USB has other partitions");
        }
        if old_start < 2048 {
            return Err("unexpected partition layout");
        }
    }
    if u64::from(old_start) + u64::from(old_size) > disk_sectors {
        return Err("unexpected partition layout");
    }
    let new_start = (u64::from(old_start) + u64::from(old_size) + 2047) & !2047u64; // 기존 파티션 바로 뒤, 1 MiB 맞춤
    if new_start >= disk_sectors {
        return Ok(GrowResult::AlreadyFull);
    }
    let mut total = disk_sectors - new_start;
    if new_start + total > 0xFFFF_FFFF {
        total = 0xFFFF_FFFF - new_start; // MBR 한계 2 TiB
    }
    total &= !7u64;
    if total < u64::from(old_size) + 262_144 {
        return Ok(GrowResult::AlreadyFull); // 128 MiB 이상 늘지 않으면 할 일 없음
    }
    if mem.len() < MIN_MEM {
        return Err("not enough memory");
    }

    // mem 나누기: [front | 노드 표 | buf | cmpbuf | rs | rchk]
    let flen = mem.len() - FIXED;
    let (front, tail) = mem.split_at_mut(flen);
    let (tabmem, tail) = tail.split_at_mut(MAX_NODES * NODE_SZ);
    let (buf, tail) = tail.split_at_mut(BUF_BYTES);
    let (cmpbuf, tail) = tail.split_at_mut(BUF_BYTES);
    let (rs, rchk) = tail.split_at_mut(RS_BYTES);
    let mut tab = Tab { b: tabmem, n: 0 };

    // ② 목록
    say(obs, 5, "list");
    let mut vold = match Fat::mount(Rd { c: cell }, u64::from(old_start)) {
        Ok(v) if v.kind != Kind::Fat12 => v,
        _ => return Err("cannot mount FAT32"),
    };
    let mut lst = Lister { front, lim: flen, bytes_total: 0 };
    read_tree(&mut vold, &mut tab, &mut lst, obs)?;
    let Lister { front, lim, bytes_total } = lst;
    let n = tab.n;
    let nfiles = (0..n).filter(|&i| !tab.is_dir(i)).count() as u32;
    let mut label = *b"X86MSX     ";
    {
        // C: 뒤쪽 공백을 지우고 "NO NAME" 이면 이름 없음
        let raw = &vold.label;
        let mut len = 11;
        while len > 0 && raw[len - 1] == b' ' {
            len -= 1;
        }
        let len = raw[..len].iter().position(|&b| b == 0).unwrap_or(len);
        if len > 0 && &raw[..len] != b"NO NAME" {
            label = [b' '; 11];
            label[..len].copy_from_slice(&raw[..len]);
        }
    }

    // ③ 새 크기와 배치
    let mut spc: u32 = if total <= (8u64 << 21) {
        8
    } else if total <= (16u64 << 21) {
        16
    } else if total <= (32u64 << 21) {
        32
    } else {
        64
    };
    let (mut fatsz, mut clusters);
    loop {
        let t1 = total - u64::from(RSVD);
        let t2 = (256 * u64::from(spc) + 2) / 2;
        fatsz = t1.div_ceil(t2) as u32;
        clusters = ((total - u64::from(RSVD) - 2 * u64::from(fatsz)) / u64::from(spc)) as u32;
        if clusters >= 65525 || spc == 1 {
            break;
        }
        spc /= 2;
    }
    if clusters < 65525 {
        return Err("disk too small for FAT32");
    }
    let cbytes = spc * 512;
    let fat_lba = new_start + u64::from(RSVD);
    let data_lba = fat_lba + 2 * u64::from(fatsz);

    let (dirs, name_area) = front.split_at_mut(lim);
    let names = Names { base: lim, b: name_area };
    for i in 0..n {
        let mut e = tab.get(i);
        let (sfn, lfn) = make_sfn(&tab, i, &e, names.get(&e));
        e.sfn = sfn;
        e.lfn = lfn;
        tab.put(i, &e);
    }
    let mut next: u64 = 2;
    let mut root_entries = 1usize;
    for i in 0..n {
        let e = tab.get(i);
        if e.parent < 0 {
            root_entries += entry_count(names.get(&e), e.lfn);
        }
    }
    let root_clus = (root_entries as u64 * 32).div_ceil(u64::from(cbytes)) as u32;
    next += u64::from(root_clus);
    for i in 0..n {
        if !tab.is_dir(i) {
            continue;
        }
        let mut ents = 2usize;
        for j in 0..n {
            if tab.parent(j) == i as i32 {
                let e = tab.get(j);
                ents += entry_count(names.get(&e), e.lfn);
            }
        }
        let mut e = tab.get(i);
        e.nclus = (ents as u64 * 32).div_ceil(u64::from(cbytes)) as u32;
        e.first = next as u32;
        next += u64::from(e.nclus);
        tab.put(i, &e);
    }
    for i in 0..n {
        if tab.is_dir(i) {
            continue;
        }
        let mut e = tab.get(i);
        e.nclus = u64::from(e.size).div_ceil(u64::from(cbytes)) as u32;
        e.first = if e.nclus != 0 { next as u32 } else { 0 };
        next += u64::from(e.nclus);
        tab.put(i, &e);
    }
    if next - 2 >= u64::from(clusters) {
        return Err("files do not fit");
    }
    let next = next as u32;
    let mut dir_bytes_max = u64::from(root_clus) * u64::from(cbytes);
    for i in 0..n {
        if tab.is_dir(i) {
            dir_bytes_max = dir_bytes_max.max(u64::from(tab.nclus(i)) * u64::from(cbytes));
        }
    }
    if 2 * dir_bytes_max > lim as u64 {
        return Err("not enough memory");
    }
    let dmax = dir_bytes_max as usize;
    let (dirbuf, rest) = dirs.split_at_mut(dmax);
    let dirchk = &mut rest[..dmax];

    // ④ 새 구역: 예약 영역
    say(obs, 10, "format");
    rs.fill(0);
    {
        let b = &mut rs[..512];
        b[0] = 0xEB;
        b[1] = 0x58;
        b[2] = 0x90;
        b[3..11].copy_from_slice(b"MSXEMU  ");
        w16(b, 11, 512);
        b[13] = spc as u8;
        w16(b, 14, RSVD as u16);
        b[16] = 2;
        b[21] = 0xF8;
        w16(b, 24, 63);
        w16(b, 26, 255);
        w32(b, 28, new_start as u32);
        w32(b, 32, total as u32);
        w32(b, 36, fatsz);
        w32(b, 44, 2);
        w16(b, 48, 1);
        w16(b, 50, 6);
        b[64] = 0x80;
        b[66] = 0x29;
        w32(b, 67, (total as u32) ^ 0x4D53_584D ^ (new_start as u32));
        b[71..82].copy_from_slice(&label);
        b[82..90].copy_from_slice(b"FAT32   ");
        b[510] = 0x55;
        b[511] = 0xAA;
        let fi = &mut rs[512..1024];
        w32(fi, 0, 0x4161_5252);
        w32(fi, 484, 0x6141_7272);
        w32(fi, 488, clusters - (next - 2));
        w32(fi, 492, next);
        w32(fi, 508, 0xAA55_0000);
    }
    rs.copy_within(0..1024, 6 * 512); // 백업 (6, 7)
    if write_secs(cell, new_start, u64::from(RSVD), rs) {
        return Err("write error (boot sector)");
    }
    if rd(cell, new_start, &mut cmpbuf[..512]) || cmpbuf[..512] != rs[..512] {
        return Err("boot sector verify failed");
    }

    // FAT 2개
    let mut s0 = 0u64;
    while s0 < u64::from(fatsz) {
        let k = (u64::from(fatsz) - s0).min(CHUNK as u64) as u32;
        fill_fat(buf, s0, k, next, root_clus, &tab);
        let kb = k as usize * 512;
        if wr(cell, fat_lba + s0, &buf[..kb]) || wr(cell, fat_lba + u64::from(fatsz) + s0, &buf[..kb]) {
            return Err("write error (FAT)");
        }
        if s0 & 1023 == 0 {
            say(obs, 11 + s0 * 9 / u64::from(fatsz), "FAT");
        }
        s0 += CHUNK as u64;
    }

    // 폴더
    say(obs, 21, "dirs");
    for dn in -1..n as i32 {
        if dn >= 0 && !tab.is_dir(dn as usize) {
            continue;
        }
        let (nclus, first) = if dn < 0 { (root_clus, 2) } else { (tab.nclus(dn as usize), tab.first(dn as usize)) };
        build_dir(&tab, &names, dn, dirbuf, root_clus, &label, cbytes);
        if write_secs(cell, data_lba + u64::from(first - 2) * u64::from(spc), u64::from(nclus) * u64::from(spc), dirbuf) {
            return Err("write error (folder)");
        }
    }

    // ⑤ 파일 내용 복사 (옛 구역 → 새 구역, 섹터째)
    let mut pathbuf = [0u8; PATH_MAX];
    let mut bytes_done = 0u64;
    let bt = bytes_total.max(1);
    let mut fno = 0u32;
    for i in 0..n {
        let e = tab.get(i);
        if e.is_dir {
            continue;
        }
        fno += 1;
        obs.detail(fno, nfiles, node_path(&tab, &names, i, &mut pathbuf).unwrap_or(""));
        if e.nclus == 0 {
            continue;
        }
        if e.old < 2 || e.old >= vold.clusters + 2 {
            return Err("cannot locate file data");
        }
        let fnode = crate::Node { is_dir: false, size: u64::from(e.size), cluster: e.old, contiguous: false, entry: None };
        let secs = u64::from(e.size).div_ceil(512);
        let dst0 = data_lba + u64::from(e.first - 2) * u64::from(spc);
        let (mut left, mut dst, mut cres) = (secs, dst0, 0u8);
        let r = vold.extents(&fnode, &mut |lba, s| {
            if cres != 0 {
                return;
            }
            let s = s.min(left);
            let mut off = 0u64;
            while off < s {
                let k = (s - off).min(CHUNK as u64) as usize;
                if rd(cell, lba + off, &mut buf[..k * 512]) {
                    cres = 1;
                    return;
                }
                if wr(cell, dst, &buf[..k * 512]) {
                    cres = 2;
                    return;
                }
                dst += k as u64;
                off += k as u64;
                bytes_done += k as u64 * 512;
                say(obs, 25 + bytes_done * 45 / bt, "copy");
            }
            left -= s;
        });
        if r.is_err() {
            return Err("cannot locate file data");
        }
        if cres == 2 {
            return Err("write error (file)");
        }
        if cres != 0 || left != 0 {
            return Err("read error (file)");
        }
        let full = u64::from(e.nclus) * u64::from(spc); // 마지막 클러스터의 남은 섹터는 0 으로
        if secs < full && write_zero(cell, dst0 + secs, full - secs, cmpbuf) {
            return Err("write error (file)");
        }
    }

    // ⑥ 확인: 새 구역을 FAT 읽기 코드로 다시 열어 옛것과 하나씩 비교
    say(obs, 71, "verify");
    obs.detail(0, 0, "");
    bytes_done = 0;
    let mut vnew = match Fat::mount(Rd { c: cell }, new_start) {
        Ok(v) if v.clusters == clusters && v.spc == spc => v,
        _ => return Err("verify: new volume cannot be opened"),
    };
    fno = 0;
    if read_secs(cell, new_start, u64::from(RSVD), rchk) || rchk[..] != rs[..] {
        return Err("verify: boot area differs");
    }
    let mut s0 = 0u64; // FAT 두 복사본 전체
    while s0 < u64::from(fatsz) {
        let k = (u64::from(fatsz) - s0).min(CHUNK as u64) as u32;
        let kb = k as usize * 512;
        fill_fat(buf, s0, k, next, root_clus, &tab);
        if read_secs(cell, fat_lba + s0, u64::from(k), &mut cmpbuf[..kb]) || buf[..kb] != cmpbuf[..kb] {
            return Err("verify: FAT 1 differs");
        }
        if read_secs(cell, fat_lba + u64::from(fatsz) + s0, u64::from(k), &mut cmpbuf[..kb]) || buf[..kb] != cmpbuf[..kb] {
            return Err("verify: FAT 2 differs");
        }
        if s0 & 1023 == 0 {
            say(obs, 71 + s0 * 4 / u64::from(fatsz), "verify");
        }
        s0 += CHUNK as u64;
    }
    for dn in -1..n as i32 {
        // 폴더 내용 전체
        if dn >= 0 && !tab.is_dir(dn as usize) {
            continue;
        }
        let (nclus, first) = if dn < 0 { (root_clus, 2) } else { (tab.nclus(dn as usize), tab.first(dn as usize)) };
        build_dir(&tab, &names, dn, dirbuf, root_clus, &label, cbytes);
        let nb = nclus as usize * cbytes as usize;
        if read_secs(cell, data_lba + u64::from(first - 2) * u64::from(spc), u64::from(nclus) * u64::from(spc), &mut dirchk[..nb]) || dirbuf[..nb] != dirchk[..nb] {
            return Err("verify: folder data differs");
        }
        let want = (0..n).filter(|&j| tab.parent(j) == dn).count();
        let node = if dn < 0 {
            vnew.root()
        } else {
            let Some(p) = node_path(&tab, &names, dn as usize, &mut pathbuf) else { return Err("verify: folder entries differ") };
            match vnew.lookup(p) {
                Ok(x) => x,
                Err(_) => return Err("verify: folder entries differ"),
            }
        };
        let mut got = 0usize;
        if vnew.walk(node, &mut |_| {
            got += 1;
            Flow::Continue
        })
        .is_err()
            || got != want
        {
            return Err("verify: folder entries differ"); // 새 FAT 읽기 코드가 읽는 모습
        }
    }
    for i in 0..n {
        let e = tab.get(i);
        if e.is_dir || e.nclus == 0 {
            continue;
        }
        fno += 1;
        let Some(pth) = node_path(&tab, &names, i, &mut pathbuf) else { return Err("verify: file size differs") };
        obs.detail(fno, nfiles, pth);
        let fnode = crate::Node { is_dir: false, size: u64::from(e.size), cluster: e.old, contiguous: false, entry: None };
        let nnode = match vnew.lookup(pth) {
            Ok(x) if !x.is_dir && x.size == u64::from(e.size) => x,
            _ => return Err("verify: file size differs"),
        };
        let mut nb = [(0u64, 0u64); MAX_EXT_NEW];
        let (mut cnt, mut over) = (0usize, false);
        if vnew
            .extents(&nnode, &mut |l, s| {
                if cnt < MAX_EXT_NEW {
                    nb[cnt] = (l, s);
                    cnt += 1;
                } else {
                    over = true;
                }
            })
            .is_err()
            || over
        {
            return Err("verify: file size differs");
        }
        let (mut left, mut ib, mut ob, mut cres) = (u64::from(e.size).div_ceil(512), 0usize, 0u64, 0u8);
        let r = vold.extents(&fnode, &mut |lba, s| {
            let mut off = 0u64;
            while off < s && left > 0 && cres == 0 {
                while ib < cnt && ob >= nb[ib].1 {
                    ib += 1;
                    ob = 0;
                }
                if ib >= cnt {
                    cres = 1;
                    return;
                }
                let k = left.min(CHUNK as u64).min(s - off).min(nb[ib].1 - ob) as usize;
                if rd(cell, lba + off, &mut buf[..k * 512]) || rd(cell, nb[ib].0 + ob, &mut cmpbuf[..k * 512]) {
                    cres = 1;
                    return;
                }
                if buf[..k * 512] != cmpbuf[..k * 512] {
                    cres = 2;
                    return;
                }
                off += k as u64;
                ob += k as u64;
                left -= k as u64;
                bytes_done += k as u64 * 512;
                say(obs, 71 + bytes_done * 24 / bt, "verify"); // 묶음마다 알려 화면이 움직이게
            }
        });
        if r.is_err() {
            return Err("verify: file size differs");
        }
        if cres == 2 {
            return Err("verify: file content differs");
        }
        if cres != 0 || left != 0 {
            return Err("verify: read error");
        }
        if fno & 3 == 0 {
            say(obs, 71 + bytes_done * 24 / bt, "verify");
        }
    }

    // ⑦ 전환: MBR 첫 항목만 새 구역으로. 여기까지 오기 전에는 MBR 이 그대로라서 옛 구역으로 부팅됨
    obs.detail(0, 0, "");
    say(obs, 97, "mbr");
    let before = mbr;
    if whole.is_some() {
        // 첫 섹터가 옛 FAT 의 부트 섹터였음: 빈 파티션 표를 새로 만든다 (디스크 서명 = 옛 볼륨 번호)
        let serial = r32(&mbr, 67) | 1;
        mbr.fill(0);
        w32(&mut mbr, 440, serial);
        mbr[510] = 0x55;
        mbr[511] = 0xAA;
    }
    {
        let pe = &mut mbr[446..462];
        pe[4] = 0x0C;
        pe[1] = 0xFE;
        pe[2] = 0xFF;
        pe[3] = 0xFF; // 시작 CHS: LBA 사용
        pe[5] = 0xFE;
        pe[6] = 0xFF;
        pe[7] = 0xFF; // 끝 CHS
        w32(pe, 8, new_start as u32);
        w32(pe, 12, total as u32);
    }
    // 새 구역의 모든 쓰기가 매체에 확정된 뒤에야 MBR 을 쓴다
    if cell.borrow_mut().flush().is_err() {
        return Err("flush failed before MBR write");
    }
    let mut ok = false;
    for _ in 0..3 {
        if ok {
            break;
        }
        if wr(cell, 0, &mbr) {
            continue;
        }
        if !rd(cell, 0, &mut cmpbuf[..512]) && cmpbuf[..512] == mbr {
            ok = true;
        }
    }
    if !ok {
        // 다시 읽어 옛 표 그대로일 때만 "안 바뀜". 못 읽거나 다르면 어느 쪽인지 모른다
        if !rd(cell, 0, &mut cmpbuf[..512]) && cmpbuf[..512] == before {
            return Err("MBR was not updated (partition table write failed)");
        }
        return Ok(GrowResult::Unsure("partition table state unknown"));
    }
    if cell.borrow_mut().flush().is_err() {
        return Ok(GrowResult::Unsure("flush failed after MBR write"));
    }
    say(obs, 100, "done");
    Ok(GrowResult::Done)
}


// made in Kim.T.W. 수정일 : 2026-12-03
//! FAT16/32 쓰기 (IO1-6). **안전이 첫째**: USB 파일을 망가뜨리지 않는 순서로만 쓴다.
//!
//! - [`Fat::write_in_place`]: 이미 있는 파일의 **크기를 안 바꾸고** 내용만 덮어쓴다(가상 하드 이미지·SRAM 처럼 크기가 고정인 파일).
//!   데이터 클러스터만 건드리고 FAT·폴더 항목은 안 건드리므로 구조가 깨질 수 없다.
//! - [`Fat::replace_file`]: 파일 내용을 **통째로 새로** 쓴다(크기 변경 가능). 복사 후 교체 방식:
//!   ① 빈 클러스터를 새로 잡아 데이터를 쓰고 FAT 사슬을 만든다(아직 아무도 안 가리킴) → 확정(flush)
//!   ② 폴더 항목의 (첫 클러스터, 크기)를 한 섹터 쓰기로 바꾼다(**이 한 번이 옛것 → 새것 전환**) → 확정
//!   ③ 옛 사슬을 푼다(실패해도 클러스터가 새어 나갈 뿐 구조는 정상).
//!   그래서 어느 시점에 전원이 끊겨도 파일은 **옛 내용 또는 새 내용**이고, 서로 다른 파일이 클러스터를 같이 쓰는 일이 없다.
//! - 새 파일 만들기·폴더 만들기·삭제·FAT12 쓰기는 아직 없다(`Unsupported`).
//! - 수정 시각은 바꾸지 않는다(시계가 없음).

use crate::fat::{Fat, Kind};
use crate::{BlockWrite, Error, Node};

/// 바이트 위치 `byte`부터 `data`를 쓴다. 섹터 경계에 안 맞는 앞뒤는 섹터를 읽어 고쳐 쓴다(읽고-고치고-쓰기).
pub(crate) fn write_span<R: BlockWrite>(r: &mut R, byte: u64, data: &[u8]) -> Result<(), Error> {
    let mut done = 0usize;
    let mut pos = byte;
    let mut tmp = [0u8; 512];
    let head = (pos % 512) as usize;
    if head != 0 {
        r.read(pos / 512, &mut tmp)?;
        let n = (512 - head).min(data.len());
        tmp[head..head + n].copy_from_slice(&data[..n]);
        r.write(pos / 512, &tmp)?;
        done += n;
        pos += n as u64;
    }
    let mid = (data.len() - done) / 512 * 512;
    if mid > 0 {
        r.write(pos / 512, &data[done..done + mid])?;
        done += mid;
        pos += mid as u64;
    }
    if done < data.len() {
        r.read(pos / 512, &mut tmp)?;
        let n = data.len() - done;
        tmp[..n].copy_from_slice(&data[done..]);
        r.write(pos / 512, &tmp)?;
    }
    Ok(())
}

/// 이어진 클러스터를 한 번에 쓰는 최대 바이트
const RUN_BYTES: usize = 64 << 10;

/// 고치는 중인 FAT 섹터 하나 (첫 사본 기준 번호)
struct FatSec {
    idx: u64,
    buf: [u8; 512],
    dirty: bool,
}

impl FatSec {
    fn new() -> Self {
        Self { idx: u64::MAX, buf: [0; 512], dirty: false }
    }
}

impl<R: BlockWrite> Fat<R> {
    fn require_writable(&self) -> Result<(), Error> {
        if self.kind == Kind::Fat12 {
            return Err(Error::Unsupported("FAT12 write"));
        }
        Ok(())
    }

    /// FAT 항목 `c`를 `v`로(모든 FAT 사본). FAT32 는 위 4비트를 보존한다.
    pub(crate) fn set_fat(&mut self, c: u32, v: u32) -> Result<(), Error> {
        self.chain.clear(); // 사슬이 바뀐다
        let esz = if self.kind == Kind::Fat32 { 4u64 } else { 2 };
        let off = u64::from(c) * esz;
        let mut sec = [0u8; 512];
        for k in 0..self.nfats {
            let lba = self.fat_lba + u64::from(k) * u64::from(self.fatsz) + off / 512;
            self.r.read(lba, &mut sec)?;
            let i = (off % 512) as usize;
            if esz == 4 {
                let cur = u32::from_le_bytes([sec[i], sec[i + 1], sec[i + 2], sec[i + 3]]);
                sec[i..i + 4].copy_from_slice(&((cur & 0xF000_0000) | (v & 0x0FFF_FFFF)).to_le_bytes());
            } else {
                sec[i..i + 2].copy_from_slice(&(v as u16).to_le_bytes());
            }
            self.r.write(lba, &sec)?;
        }
        self.fat_cache_lba = u64::MAX; // 읽기 캐시 무효화
        Ok(())
    }

    /// 더티 비트(FAT\[1\] 의 ClnShutBitMask: FAT16 0x8000, FAT32 0x0800_0000 — **1 = 정상 종료, 0 = 더티**)를 모든 FAT 사본에서 바꾼다.
    /// `dirty = true`: 지금 정상(1)이면 0 으로 내리고 `true` 를 돌려준다(→ 끝에 올려야 함). 이미 더티면 건드리지 않고 `false`
    /// (원래 더티였던 것을 우리가 깨끗이 만들어 버리면 안 된다). `dirty = false`: 1 로 올린다. 쓴 뒤 flush(다른 쓰기보다 먼저 확정).
    /// HrdErrBitMask(디스크 오류 표시)는 건드리지 않는다. FAT12 는 쓰기 자체가 없으므로 `false`.
    pub(crate) fn mark_dirty_bit(&mut self, dirty: bool) -> Result<bool, Error> {
        let (off, mask) = match self.kind {
            Kind::Fat32 => (4usize, 0x0800_0000u32),
            Kind::Fat16 => (2usize, 0x8000u32),
            Kind::Fat12 => return Ok(false),
        };
        let esz = if self.kind == Kind::Fat32 { 4 } else { 2 };
        let get = |s: &[u8; 512]| if esz == 4 { u32::from_le_bytes([s[off], s[off + 1], s[off + 2], s[off + 3]]) } else { u32::from(u16::from_le_bytes([s[off], s[off + 1]])) };
        let mut sec = [0u8; 512];
        self.r.read(self.fat_lba, &mut sec)?;
        let cur = get(&sec);
        let clean = cur & mask != 0;
        if dirty == !clean {
            return Ok(false); // 이미 원하는 상태
        }
        let new = if dirty { cur & !mask } else { cur | mask };
        for k in 0..self.nfats {
            let lba = self.fat_lba + u64::from(k) * u64::from(self.fatsz);
            self.r.read(lba, &mut sec)?;
            if esz == 4 {
                sec[off..off + 4].copy_from_slice(&new.to_le_bytes());
            } else {
                sec[off..off + 2].copy_from_slice(&(new as u16).to_le_bytes());
            }
            self.r.write(lba, &sec)?;
        }
        self.r.flush()?;
        self.fat_cache_lba = u64::MAX;
        Ok(dirty)
    }

    pub(crate) fn eoc(&self) -> u32 {
        if self.kind == Kind::Fat32 { 0x0FFF_FFFF } else { 0xFFFF }
    }

    /// `hint` 이후(끝까지 가면 처음부터)의 빈 클러스터 하나.
    /// FAT 섹터는 모음 칸에 한 번만 읽는다 — 항목마다 다시 읽으면 앞쪽이 찬 USB 에서 읽기가 수천~수십만 번이 된다.
    pub(crate) fn find_free(&mut self, hint: u32) -> Result<u32, Error> {
        self.fc_find_free(&mut FatSec::new(), hint)
    }

    /// FAT 섹터 `idx`(첫 사본 안의 번호)를 모음 칸에 올린다. 앞에 있던 고친 섹터는 먼저 모든 사본에 쓴다.
    fn fc_load(&mut self, fc: &mut FatSec, idx: u64) -> Result<(), Error> {
        if fc.idx != idx {
            self.fc_flush(fc)?;
            fc.idx = u64::MAX;
            self.r.read(self.fat_lba + idx, &mut fc.buf)?;
            fc.idx = idx;
        }
        Ok(())
    }

    /// 모음 칸의 고친 섹터를 모든 FAT 사본에 쓴다.
    fn fc_flush(&mut self, fc: &mut FatSec) -> Result<(), Error> {
        if fc.dirty {
            for k in 0..self.nfats {
                self.r.write(self.fat_lba + u64::from(k) * u64::from(self.fatsz) + fc.idx, &fc.buf)?;
            }
            fc.dirty = false;
            self.fat_cache_lba = u64::MAX; // 읽기 캐시 무효화
        }
        Ok(())
    }

    /// FAT 항목 `c` 의 원래 값 (모음 칸을 거침)
    fn fc_get(&mut self, fc: &mut FatSec, c: u32) -> Result<u32, Error> {
        let esz = if self.kind == Kind::Fat32 { 4u64 } else { 2 };
        let off = u64::from(c) * esz;
        self.fc_load(fc, off / 512)?;
        let (i, s) = ((off % 512) as usize, &fc.buf);
        Ok(if esz == 4 { u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]) & 0x0FFF_FFFF } else { u32::from(u16::from_le_bytes([s[i], s[i + 1]])) })
    }

    /// FAT 항목 `c` 를 `v` 로 (모음 칸에만 — [`Fat::fc_flush`] 가 쓴다). FAT32 는 위 4비트를 보존한다.
    fn fc_set(&mut self, fc: &mut FatSec, c: u32, v: u32) -> Result<(), Error> {
        self.chain.clear(); // 사슬이 바뀐다
        let esz = if self.kind == Kind::Fat32 { 4u64 } else { 2 };
        let off = u64::from(c) * esz;
        self.fc_load(fc, off / 512)?;
        let i = (off % 512) as usize;
        if esz == 4 {
            let s = &fc.buf;
            let cur = u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
            fc.buf[i..i + 4].copy_from_slice(&((cur & 0xF000_0000) | (v & 0x0FFF_FFFF)).to_le_bytes());
        } else {
            fc.buf[i..i + 2].copy_from_slice(&(v as u16).to_le_bytes());
        }
        fc.dirty = true;
        Ok(())
    }

    /// 사슬 `first`부터를 푼다(실패하면 거기서 멈춤 — 새어 나가는 클러스터만 생김). 같은 FAT 섹터의 항목은 한 번에 쓴다.
    pub(crate) fn free_chain(&mut self, first: u32) -> Result<u32, Error> {
        let mut fc = FatSec::new();
        let mut c = first;
        let mut guard = 0u32;
        while c >= 2 && c <= self.clusters + 1 {
            let next = self.fc_get(&mut fc, c)?;
            self.fc_set(&mut fc, c, 0)?;
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            c = next; // 끝 표시·빈 항목(0)이면 고리 조건에서 끝남
        }
        self.fc_flush(&mut fc)?;
        Ok(guard)
    }

    /// `hint` 이후의 빈 클러스터 하나를 모음 칸으로 찾는다 (잡았지만 아직 장치에 안 쓴 항목도 보임)
    fn fc_find_free(&mut self, fc: &mut FatSec, hint: u32) -> Result<u32, Error> {
        let last = self.clusters + 1;
        let start = hint.clamp(2, last);
        let mut c = start;
        loop {
            if self.fc_get(fc, c)? == 0 {
                return Ok(c);
            }
            c = if c >= last { 2 } else { c + 1 };
            if c == start {
                return Err(Error::NoSpace);
            }
        }
    }

    /// 이어진 클러스터 `start` 부터 `data` 를 쓴다(마지막 클러스터의 남는 자리는 0).
    fn write_run(&mut self, start: u32, data: &[u8]) -> Result<(), Error> {
        let lba = self.cluster_lba(start);
        let whole = data.len() / 512 * 512;
        if whole > 0 {
            self.r.write(lba, &data[..whole])?;
        }
        let end = data.len().next_multiple_of(self.spc as usize * 512);
        let mut at = whole;
        while at < end {
            let mut buf = [0u8; 512];
            let part = data.get(at..).map_or(&[][..], |r| &r[..r.len().min(512)]);
            buf[..part.len()].copy_from_slice(part);
            self.r.write(lba + (at / 512) as u64, &buf)?;
            at += 512;
        }
        Ok(())
    }

    /// `data`를 새로 잡은 클러스터들에 쓰고 사슬을 만든다(아직 아무도 안 가리킴). 돌려주는 값: (첫 클러스터 — 빈 데이터면 0, 클러스터 수).
    /// 실패하면 지금까지 잡은 것을 되돌린다. 끝에서 flush.
    ///
    /// 장치 요청 수를 줄이려고 FAT 항목은 섹터 하나치를 모아 쓰고, 이어진 클러스터의 자료는 [`RUN_BYTES`] 까지 한 번에 쓴다
    /// (아직 아무도 가리키지 않는 사슬이라 그 안의 쓰기 차례는 안전에 영향이 없다).
    pub(crate) fn write_new_chain(&mut self, data: &[u8]) -> Result<(u32, u32), Error> {
        let csize = self.spc as usize * 512;
        let (mut first, mut prev, mut hint, mut n_new) = (0u32, 0u32, 2u32, 0u32);
        let mut fc = FatSec::new();
        let result = (|| -> Result<(), Error> {
            // 아직 안 쓴 이어진 구간: 첫 클러스터(0 = 없음)와 자료 범위
            let (mut run, mut from, mut to) = (0u32, 0usize, 0usize);
            for chunk in data.chunks(csize) {
                let c = self.fc_find_free(&mut fc, hint)?;
                let eoc = self.eoc();
                self.fc_set(&mut fc, c, eoc)?;
                if prev != 0 {
                    self.fc_set(&mut fc, prev, c)?;
                } else {
                    first = c;
                }
                if run != 0 && (c != prev + 1 || to - from + chunk.len() > RUN_BYTES) {
                    self.write_run(run, &data[from..to])?;
                    run = 0;
                }
                if run == 0 {
                    (run, from) = (c, to);
                }
                to += chunk.len();
                prev = c;
                hint = c + 1;
                n_new += 1;
            }
            if run != 0 {
                self.write_run(run, &data[from..to])?;
            }
            self.fc_flush(&mut fc)?;
            self.r.flush()?;
            Ok(())
        })();
        if let Err(e) = result {
            if first != 0 && self.fc_flush(&mut fc).is_ok() {
                let _ = self.free_chain(first); // 되돌리기(안 풀려도 구조는 정상)
            }
            return Err(e);
        }
        Ok((first, n_new))
    }

    /// 크기를 안 바꾸고 `node`(파일)의 `offset`부터 `data`를 덮어쓴다. 범위가 파일 안이어야 한다.
    /// 끝에서 `flush` 한다(데이터가 매체에 확정된 뒤 돌아옴).
    pub fn write_in_place(&mut self, node: &Node, offset: u64, data: &[u8]) -> Result<(), Error> {
        if node.is_dir {
            return Err(Error::WrongKind);
        }
        if data.is_empty() {
            return Ok(());
        }
        if offset + data.len() as u64 > node.size {
            return Err(Error::OutOfRange);
        }
        let csize = u64::from(self.spc) * 512;
        let mut c = node.cluster;
        if c < 2 {
            return Err(Error::Corrupt("file has no clusters"));
        }
        let file_first = c;
        c = self.seek_cluster(file_first, (offset / csize) as u32)?;
        let (mut pos, mut done) = (offset, 0usize);
        let mut last = (c, (offset / csize) as u32);
        while done < data.len() {
            let first = c;
            last = (first, (pos / csize) as u32);
            let mut run = 1u64;
            let mut nxt = self.next_cluster(c)?;
            let in_off = pos % csize;
            while let Some(n) = nxt {
                if n != first + run as u32 || (run * csize - in_off) as usize >= data.len() - done || run >= 128 {
                    break;
                }
                run += 1;
                nxt = self.next_cluster(n)?;
            }
            let span = ((run * csize - in_off) as usize).min(data.len() - done);
            let at = self.cluster_lba(first) * 512 + in_off;
            write_span(&mut self.r, at, &data[done..done + span])?;
            done += span;
            pos += span as u64;
            match nxt {
                Some(n) => c = n,
                None if done < data.len() => return Err(Error::BadChain),
                None => {}
            }
        }
        self.r.flush()?;
        self.chain.put(file_first, last.1, last.0);
        Ok(())
    }

    /// 파일 `path`(이미 있어야 함)의 내용을 `data`로 통째로 바꾼다(크기 변경 가능). 위의 "복사 후 교체" 순서.
    pub fn replace_file(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.require_writable()?;
        let node = self.lookup(path)?;
        if node.is_dir {
            return Err(Error::WrongKind);
        }
        let (lba, off) = node.entry.ok_or(Error::Corrupt("no directory entry location"))?;
        // ① 새 사슬
        let (first, n_new) = self.write_new_chain(data)?;

        // ② 전환: 폴더 항목의 첫 클러스터·크기를 한 섹터 쓰기로
        let mut sec = [0u8; 512];
        self.r.read(lba, &mut sec)?;
        let o = usize::from(off);
        let old_first = (if self.kind == Kind::Fat32 { u32::from(u16::from_le_bytes([sec[o + 20], sec[o + 21]])) << 16 } else { 0 }) | u32::from(u16::from_le_bytes([sec[o + 26], sec[o + 27]]));
        sec[o + 26..o + 28].copy_from_slice(&(first as u16).to_le_bytes());
        if self.kind == Kind::Fat32 {
            sec[o + 20..o + 22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        }
        sec[o + 28..o + 32].copy_from_slice(&(data.len() as u32).to_le_bytes());
        sec[o + 11] |= 0x20; // 보관(archive) 표시
        let ts = crate::fat_create::stamp(self.time);
        if ts >> 16 != 0x21 {
            // 시계를 알 때만 고친 날짜·시각을 새로 (0x21 = 기본값 1980-01-01)
            sec[o + 22..o + 26].copy_from_slice(&ts.to_le_bytes());
            sec.copy_within(o + 24..o + 26, o + 18);
        }
        // 이 쓰기·확정이 실패하면 전환이 됐는지 모른다 → 새 사슬을 풀면 안 된다(전환됐다면 새 것이 진짜). 그대로 두고 오류만 돌려준다.
        self.r.write(lba, &sec)?;
        self.r.flush()?;

        // ③ 옛 사슬 풀기 + FSInfo 의 빈 클러스터 수 고치기
        let n_old = if old_first >= 2 { self.free_chain(old_first).ok() } else { Some(0) };
        self.fsinfo_adjust(n_old, n_new);
        let _ = self.r.flush();
        Ok(())
    }

    /// FAT32 FSInfo 의 "빈 클러스터 수"(힌트)를 고친다: 풀린 수 `freed`(모르면 `None` → "모름"으로), 새로 쓴 수 `used`. 실패해도 무시.
    pub(crate) fn fsinfo_adjust(&mut self, freed: Option<u32>, used: u32) {
        let mut sec = [0u8; 512];
        if self.fsinfo_lba != 0 && self.r.read(self.fsinfo_lba, &mut sec).is_ok() && sec[0..4] == *b"RRaA" {
            let cur = u32::from_le_bytes([sec[488], sec[489], sec[490], sec[491]]);
            let new_free = match freed {
                Some(n) if cur != 0xFFFF_FFFF => cur.wrapping_add(n).wrapping_sub(used),
                _ => 0xFFFF_FFFF,
            };
            sec[488..492].copy_from_slice(&new_free.to_le_bytes());
            let _ = self.r.write(self.fsinfo_lba, &sec);
        }
    }
}


// made in Kim.T.W. 수정일 : 2026-12-30
//! exFAT 새 파일·폴더 만들기와 지우기 (IO1-6c).
//!
//! 안전 원칙은 FAT 쪽과 같다: **내용 → (비트맵·FAT) → 폴더 항목** 순서로 쓰고 사이마다 flush 한다. 파일이 "생기는 순간"은
//! 폴더 항목 묶음의 첫 섹터를 쓰는 한 번이다(보통 묶음 전체가 한 섹터 안). 중간에 끊기면 새어 나간 클러스터만 남고 구조는 정상.
//!
//! 이름은 UTF-16 전체 지원(이름 해시는 볼륨의 업케이스 표로 대문자화). 제한(의도적): 파일은 **이어진 클러스터**(NoFatChain)로만 만들며
//! 이어진 빈 자리가 없으면 `NoSpace`, 폴더 확장은 루트만(하위 폴더가 차면 `DirFull`), FAT 1개짜리 볼륨만.

use crate::exfat::{ExFat, set_checksum_step};
use crate::fat::Flow;
use crate::fat_create::{split_leaf, validate_name};
use crate::{BlockWrite, Error, Name, Node, names_equal};

const ATTR_DIR: u16 = 0x10;
const ATTR_ARCHIVE: u16 = 0x20;
const MAX_SET: usize = 19;

type Pos = (u64, u16);

#[derive(Clone, Copy)]
struct Found {
    loc: [Pos; MAX_SET],
    n: usize,
    first: u32,
    data_len: u64,
    flags: u8,
    attr: u16,
}

fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn le64(b: &[u8], o: usize) -> u64 {
    u64::from(le32(b, o)) | (u64::from(le32(b, o + 4)) << 32)
}

/// 이름(UTF-16 글자들)과 그 해시. 해시는 대문자로 바꾼 글자의 바이트(낮은 쪽, 높은 쪽 순)로 만든다.
struct NameKey {
    units: [u16; 255],
    n: usize,
    hash: u16,
}

fn hash_units(up: &[u16]) -> u16 {
    let mut h = 0u16;
    for &u in up {
        h = h.rotate_right(1).wrapping_add(u & 0xFF);
        h = h.rotate_right(1).wrapping_add(u >> 8);
    }
    h
}

/// 항목 묶음을 만든다. 돌려주는 값 = 항목 수.
fn build_set(key: &NameKey, attr: u16, first: u32, data_len: u64, flags: u8, ts: u32, out: &mut [[u8; 32]; MAX_SET]) -> usize {
    let nlen = key.n;
    let nname = nlen.div_ceil(15);
    let n = 2 + nname;
    for e in out.iter_mut() {
        *e = [0; 32];
    }
    out[0][0] = 0x85;
    out[0][1] = (n - 1) as u8;
    out[0][4..6].copy_from_slice(&attr.to_le_bytes());
    for o in [8usize, 12, 16] {
        out[0][o..o + 4].copy_from_slice(&ts.to_le_bytes());
    }
    out[1][0] = 0xC0;
    out[1][1] = flags;
    out[1][3] = nlen as u8;
    out[1][4..6].copy_from_slice(&key.hash.to_le_bytes());
    out[1][8..16].copy_from_slice(&data_len.to_le_bytes());
    out[1][20..24].copy_from_slice(&first.to_le_bytes());
    out[1][24..32].copy_from_slice(&data_len.to_le_bytes());
    for (i, &u) in key.units[..nlen].iter().enumerate() {
        let (e, k) = (2 + i / 15, i % 15);
        out[e][0] = 0xC1;
        out[e][2 + k * 2..4 + k * 2].copy_from_slice(&u.to_le_bytes());
    }
    let mut sum = set_checksum_step(0, &out[0], true);
    for e in &out[1..n] {
        sum = set_checksum_step(sum, e, false);
    }
    out[0][2..4].copy_from_slice(&sum.to_le_bytes());
    n
}

impl<R: BlockWrite> ExFat<R> {
    /// 부트 섹터 VolumeFlags(오프셋 106)의 VolumeDirty(비트 1)를 바꾼다(규격: 메타데이터 수정 전 1, 후 0).
    /// `dirty = true`: 지금 0 이면 1 로 올리고 `true`(→ 끝에 내려야 함), 이미 1 이면 건드리지 않고 `false`. `dirty = false`: 0 으로.
    /// 부트 검사합은 이 필드(106·107)와 PercentInUse(112)를 제외하므로 검사합·백업 영역은 그대로 둔다. MediaFailure(비트 2)는 안 건드림. 쓴 뒤 flush.
    pub(crate) fn mark_dirty_bit(&mut self, dirty: bool) -> Result<bool, Error> {
        let mut sec = [0u8; 512];
        self.r.read(self.part_lba, &mut sec)?;
        let cur = u16::from_le_bytes([sec[106], sec[107]]);
        if dirty == (cur & 2 != 0) {
            return Ok(false);
        }
        let new = if dirty { cur | 2 } else { cur & !2 };
        sec[106..108].copy_from_slice(&new.to_le_bytes());
        self.r.write(self.part_lba, &sec)?;
        self.r.flush()?;
        Ok(dirty)
    }

    /// 루트 폴더에서 대문자 변환 표(0x82 항목)를 찾는다.
    fn ensure_upcase(&mut self) -> Result<(u32, u64), Error> {
        if let Some(u) = self.upcase {
            return Ok(u);
        }
        let root = self.root();
        let mut found = None;
        self.dir_scan(&root, &mut |_, sec| {
            for e in sec.as_chunks::<32>().0 {
                if e[0] == 0 {
                    return Flow::Stop;
                }
                if e[0] == 0x82 {
                    found = Some((le32(e, 20), le64(e, 24)));
                    return Flow::Stop;
                }
            }
            Flow::Continue
        })?;
        let u = found.ok_or(Error::Corrupt("exFAT upcase table missing"))?;
        if u.0 < 2 || u.0 >= self.clusters + 2 || u.1 < 2 {
            return Err(Error::Corrupt("bad exFAT upcase table"));
        }
        self.upcase = Some(u);
        Ok(u)
    }

    /// 이름을 UTF-16 글자로 풀고 해시를 만든다. ASCII 글자는 규칙대로, 그 밖의 글자는 볼륨의 변환 표로 대문자로 바꾼다
    /// (표는 `0xFFFF, n` = "다음 n 글자는 그대로" 로 줄여 쓴 것도 읽는다. 표에 없는 글자는 그대로).
    fn name_key(&mut self, name: &str) -> Result<NameKey, Error> {
        let mut key = NameKey { units: [0; 255], n: 0, hash: 0 };
        for u in name.encode_utf16() {
            if key.n == key.units.len() {
                return Err(Error::InvalidName);
            }
            key.units[key.n] = u;
            key.n += 1;
        }
        let mut up = key.units;
        let mut max = 0u16;
        for u in &mut up[..key.n] {
            if *u < 0x80 {
                *u = u16::from(u8::try_from(*u).unwrap_or(0).to_ascii_uppercase());
            } else {
                max = max.max(*u);
            }
        }
        if max >= 0x80 {
            let (c, len) = self.ensure_upcase()?;
            let base = self.cluster_lba(c);
            let (mut idx, mut skip, mut sec) = (0u32, false, [0u8; 512]);
            'scan: for si in 0..len.div_ceil(512) {
                self.r.read(base + si, &mut sec)?;
                let lim = ((len - si * 512).min(512) / 2) as usize;
                for k in 0..lim {
                    let e = u16::from_le_bytes([sec[k * 2], sec[k * 2 + 1]]);
                    if skip {
                        idx += u32::from(e);
                        skip = false;
                    } else if e == 0xFFFF {
                        skip = true;
                    } else {
                        for (j, &u) in key.units[..key.n].iter().enumerate() {
                            if u >= 0x80 && u32::from(u) == idx {
                                up[j] = e;
                            }
                        }
                        idx += 1;
                    }
                    if idx > u32::from(max) {
                        break 'scan;
                    }
                }
            }
        }
        key.hash = hash_units(&up[..key.n]);
        Ok(key)
    }

    /// 새 파일을 만든다(부모 폴더는 이미 있어야 함). 같은 이름이 있으면 [`Error::Exists`].
    pub fn create_file(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.create(path, ATTR_ARCHIVE, data)
    }

    /// 새 폴더를 만든다.
    pub fn create_dir(&mut self, path: &str) -> Result<(), Error> {
        self.create(path, ATTR_DIR, &[])
    }

    /// 폴더의 섹터를 차례로 `f(LBA, 섹터)`에 준다. 마지막으로 본 클러스터를 돌려준다.
    fn dir_scan(&mut self, dir: &Node, f: &mut dyn FnMut(u64, &[u8; 512]) -> Flow) -> Result<u32, Error> {
        let mut sec = [0u8; 512];
        let mut c = dir.cluster;
        let mut left = if dir.contiguous { dir.size } else { u64::MAX };
        let mut guard = 0u32;
        loop {
            for s in 0..self.spc {
                if left == 0 {
                    return Ok(c);
                }
                let lba = self.cluster_lba(c) + u64::from(s);
                self.r.read(lba, &mut sec)?;
                left = left.saturating_sub(512);
                if matches!(f(lba, &sec), Flow::Stop) {
                    return Ok(c);
                }
            }
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            match self.next(c, dir.contiguous)? {
                Some(n) => c = n,
                None => return Ok(c),
            }
        }
    }

    fn check_writable(&self) -> Result<(), Error> {
        if self.nfats != 1 {
            return Err(Error::Unsupported("exFAT with 2 FATs"));
        }
        Ok(())
    }

    fn ensure_bitmap(&mut self) -> Result<(u32, u64), Error> {
        if let Some(b) = self.bitmap {
            return Ok(b);
        }
        let root = self.root();
        let mut found = None;
        self.dir_scan(&root, &mut |_, sec| {
            for e in sec.as_chunks::<32>().0 {
                if e[0] == 0 {
                    return Flow::Stop;
                }
                if e[0] == 0x81 && e[1] & 1 == 0 {
                    found = Some((le32(e, 20), le64(e, 24)));
                    return Flow::Stop;
                }
            }
            Flow::Continue
        })?;
        let b = found.ok_or(Error::Corrupt("exFAT allocation bitmap missing"))?;
        if b.0 < 2 || b.1 < u64::from(self.clusters).div_ceil(8) {
            return Err(Error::Corrupt("bad exFAT bitmap"));
        }
        self.bitmap = Some(b);
        Ok(b)
    }

    /// 비트맵에서 이어진 빈 클러스터 `n`개를 찾는다(아직 표시하지 않음).
    fn alloc_run(&mut self, n: u32) -> Result<u32, Error> {
        let (bc, blen) = self.ensure_bitmap()?;
        let base = self.cluster_lba(bc);
        let mut sec = [0u8; 512];
        let (mut run_start, mut run_len) = (0u32, 0u32);
        for si in 0..blen.div_ceil(512) {
            self.r.read(base + si, &mut sec)?;
            for (bi, &byte) in sec.iter().enumerate() {
                let b0 = (si * 512 + bi as u64) * 8;
                if b0 >= u64::from(self.clusters) {
                    return Err(Error::NoSpace);
                }
                if byte == 0xFF {
                    run_len = 0;
                    continue;
                }
                for bit in 0..8u64 {
                    let b = b0 + bit;
                    if b >= u64::from(self.clusters) {
                        return Err(Error::NoSpace);
                    }
                    if byte & (1 << bit) == 0 {
                        if run_len == 0 {
                            run_start = b as u32;
                        }
                        run_len += 1;
                        if run_len == n {
                            return Ok(run_start + 2);
                        }
                    } else {
                        run_len = 0;
                    }
                }
            }
        }
        Err(Error::NoSpace)
    }

    /// 클러스터 `first`부터 `n`개의 비트를 `used` 로 바꿔 쓰고 flush.
    fn bitmap_mark(&mut self, first: u32, n: u32, used: bool) -> Result<(), Error> {
        let (bc, _) = self.ensure_bitmap()?;
        let base = self.cluster_lba(bc);
        let mut sec = [0u8; 512];
        let mut cur = u64::MAX;
        for c in first..first + n {
            let b = u64::from(c - 2);
            let (si, bi) = (b / 8 / 512, (b / 8 % 512) as usize);
            if si != cur {
                if cur != u64::MAX {
                    self.r.write(base + cur, &sec)?;
                }
                self.r.read(base + si, &mut sec)?;
                cur = si;
            }
            if used {
                sec[bi] |= 1 << (b % 8);
            } else {
                sec[bi] &= !(1 << (b % 8));
            }
        }
        if cur != u64::MAX {
            self.r.write(base + cur, &sec)?;
        }
        self.r.flush()?;
        Ok(())
    }

    fn fat_put(&mut self, c: u32, v: u32) -> Result<(), Error> {
        let off = u64::from(c) * 4;
        let lba = self.fat_lba + off / 512;
        let mut s = [0u8; 512];
        self.r.read(lba, &mut s)?;
        let o = (off % 512) as usize;
        s[o..o + 4].copy_from_slice(&v.to_le_bytes());
        self.r.write(lba, &s)?;
        self.fat_cache_lba = u64::MAX;
        Ok(())
    }

    fn zero_cluster(&mut self, c: u32) -> Result<(), Error> {
        let z = [0u8; 512];
        for s in 0..self.spc {
            self.r.write(self.cluster_lba(c) + u64::from(s), &z)?;
        }
        Ok(())
    }

    /// 폴더 `dir` 에서 `name` 의 항목 묶음을 찾는다.
    fn find_set(&mut self, dir: &Node, name: &str) -> Result<Option<Found>, Error> {
        let mut cur = Found { loc: [(0, 0); MAX_SET], n: 0, first: 0, data_len: 0, flags: 0, attr: 0 };
        let mut out = None;
        let (mut remaining, mut sum, mut want_sum, mut name_len) = (0u8, 0u16, 0u16, 0usize);
        let mut have_stream = false;
        let mut units = [0u16; 255];
        let mut nunits = 0usize;
        self.dir_scan(dir, &mut |lba, sec| {
            for (i, e) in sec.as_chunks::<32>().0.iter().enumerate() {
                let pos = (lba, (i * 32) as u16);
                let t = e[0];
                if t == 0 {
                    return Flow::Stop;
                }
                if t & 0x80 == 0 {
                    remaining = 0;
                    continue;
                }
                match t {
                    0x85 => {
                        remaining = e[1];
                        if !(2..=18).contains(&remaining) {
                            remaining = 0;
                            continue;
                        }
                        cur.attr = le16(e, 4);
                        want_sum = le16(e, 2);
                        sum = set_checksum_step(0, e, true);
                        cur.loc[0] = pos;
                        cur.n = 1;
                        have_stream = false;
                        nunits = 0;
                    }
                    0xC0 if remaining > 0 && !have_stream => {
                        cur.flags = e[1];
                        name_len = usize::from(e[3]);
                        cur.first = le32(e, 20);
                        cur.data_len = le64(e, 24);
                        have_stream = true;
                        sum = set_checksum_step(sum, e, false);
                        cur.loc[cur.n] = pos;
                        cur.n += 1;
                        remaining -= 1;
                    }
                    0xC1 if remaining > 0 && have_stream => {
                        sum = set_checksum_step(sum, e, false);
                        for k in 0..15 {
                            if nunits < units.len() {
                                units[nunits] = le16(e, 2 + k * 2);
                                nunits += 1;
                            }
                        }
                        cur.loc[cur.n] = pos;
                        cur.n += 1;
                        remaining -= 1;
                    }
                    _ => {
                        remaining = 0;
                        continue;
                    }
                }
                if remaining == 0 && have_stream && sum == want_sum {
                    let mut nm = Name::new();
                    for ch in char::decode_utf16(units[..name_len.min(nunits)].iter().copied()) {
                        nm.push(ch.unwrap_or('\u{FFFD}'));
                    }
                    have_stream = false;
                    if names_equal(nm.as_str(), name) {
                        out = Some(cur);
                        return Flow::Stop;
                    }
                }
            }
            Flow::Continue
        })?;
        Ok(out)
    }

    /// 폴더에서 이어진 빈 항목 `n`개를 찾는다. `strict` 면 한 섹터 안에서만.
    /// 돌려주는 값: (찾은 자리 수, 자리들, 끝에 남은 빈 자리 수, 마지막 클러스터)
    fn scan_free(&mut self, dir: &Node, n: usize, strict: bool) -> Result<(bool, [Pos; MAX_SET], usize, u32), Error> {
        let mut run = [(0u64, 0u16); MAX_SET];
        let mut len = 0usize;
        let mut found = false;
        // 첫 끝 표시(0x00) 뒤는 전부 빈 칸으로 본다. 그 앞에 틈(안 쓰는 0x00 칸)을 남기고 뒤에 두면 읽는 쪽이 못 보므로,
        // 자리는 반드시 첫 0x00 칸을 포함하거나 그보다 앞이어야 한다.
        let mut zero_seen = false;
        let last = self.dir_scan(dir, &mut |lba, sec| {
            if strict {
                len = 0;
            }
            for (i, e) in sec.as_chunks::<32>().0.iter().enumerate() {
                if e[0] == 0 {
                    zero_seen = true;
                }
                if zero_seen || e[0] & 0x80 == 0 {
                    run[len] = (lba, (i * 32) as u16);
                    len += 1;
                    if len == n {
                        found = true;
                        return Flow::Stop;
                    }
                } else {
                    len = 0;
                }
            }
            if strict && zero_seen { Flow::Stop } else { Flow::Continue }
        })?;
        Ok((found, run, len, last))
    }

    /// 항목 묶음 바이트를 자리들에 쓴다 — 뒤 섹터부터, **첫 섹터(주 항목)를 맨 마지막에**. 섹터마다 flush.
    fn write_set(&mut self, pos: &[Pos], set: &[[u8; 32]]) -> Result<(), Error> {
        let mut end = pos.len();
        while end > 0 {
            let lba = pos[end - 1].0;
            let mut start = end - 1;
            while start > 0 && pos[start - 1].0 == lba {
                start -= 1;
            }
            let mut sec = [0u8; 512];
            self.r.read(lba, &mut sec)?;
            for i in start..end {
                let o = usize::from(pos[i].1);
                sec[o..o + 32].copy_from_slice(&set[i]);
            }
            self.r.write(lba, &sec)?;
            self.r.flush()?;
            end = start;
        }
        Ok(())
    }

    fn create(&mut self, path: &str, attr: u16, data: &[u8]) -> Result<(), Error> {
        self.chain.clear();
        self.check_writable()?;
        let (parent_path, leaf) = split_leaf(path);
        validate_name(leaf)?;
        let parent = self.lookup(parent_path)?;
        if !parent.is_dir {
            return Err(Error::WrongKind);
        }
        if self.find_set(&parent, leaf)?.is_some() {
            return Err(Error::Exists);
        }
        let key = self.name_key(leaf)?;
        self.ensure_bitmap()?;
        let csize = u64::from(self.spc) * 512;
        let is_dir = attr == ATTR_DIR;
        let n = 2 + key.n.div_ceil(15);

        // ① 폴더에서 자리를 정한다(부족하면 루트만 클러스터를 하나 늘린다)
        let (ok, mut pos, tail, last) = {
            let (ok, p, t, l) = self.scan_free(&parent, n, true)?;
            if ok { (ok, p, t, l) } else { self.scan_free(&parent, n, false)? }
        };
        let need_ext = !ok;
        let ext_slots = n - tail;
        if need_ext && (parent.cluster != self.root_clus || ext_slots as u64 > csize / 32) {
            return Err(Error::DirFull);
        }

        // ② 내용 + (필요하면) 늘릴 클러스터를 이어서 한 번에 잡는다: [내용 …][늘릴 것]
        let data_clusters = if is_dir { 1 } else { (data.len() as u64).div_ceil(csize) as u32 };
        let total = data_clusters + u32::from(need_ext);
        let run = if total > 0 { self.alloc_run(total)? } else { 0 };
        let (first, ext) = (if data_clusters > 0 { run } else { 0 }, if need_ext { run + data_clusters } else { 0 });
        if need_ext {
            for (k, p) in pos.iter_mut().enumerate().take(n).skip(tail) {
                let j = k - tail;
                *p = (self.cluster_lba(ext) + (j / 16) as u64, ((j % 16) * 32) as u16);
            }
        }

        // ③ 내용 쓰기(폴더는 0 으로 채운 빈 클러스터), 늘릴 클러스터 0 으로 → flush
        if is_dir {
            self.zero_cluster(first)?;
        } else if !data.is_empty() {
            self.write_content(first, data)?;
        }
        if need_ext {
            self.zero_cluster(ext)?;
        }
        self.r.flush()?;

        // ④ 비트맵 표시 → (루트 확장이면 FAT 연결) → flush
        if total > 0 {
            self.bitmap_mark(run, total, true)?;
        }
        if need_ext {
            self.fat_put(ext, 0xFFFF_FFFF)?;
            self.fat_put(last, ext)?;
            self.r.flush()?;
        }

        // ⑤ 폴더 항목 묶음 쓰기 — 여기서 파일이 생긴다
        let mut set = [[0u8; 32]; MAX_SET];
        let ts = crate::fat_create::stamp(self.time);
        let (len, flags) = if is_dir {
            (csize, 3u8)
        } else if data.is_empty() {
            (0, 1)
        } else {
            (data.len() as u64, 3)
        };
        build_set(&key, attr, first, len, flags, ts, &mut set);
        // 중간에 끊기면 새어 나간 클러스터는 남지만 구조는 정상
        self.write_set(&pos[..n], &set[..n])?;
        Ok(())
    }

    /// 이어진 클러스터 `first`.. 에 내용을 쓰고 마지막 클러스터의 남은 부분은 0 으로
    fn write_content(&mut self, first: u32, data: &[u8]) -> Result<(), Error> {
        let csize = u64::from(self.spc) * 512;
        let at0 = self.cluster_lba(first) * 512;
        crate::fat_write::write_span(&mut self.r, at0, data)?;
        let end = at0 + data.len() as u64;
        let pad = ((data.len() as u64).next_multiple_of(csize) - data.len() as u64) as usize;
        let zeros = [0u8; 512];
        let mut done = 0usize;
        while done < pad {
            let take = (512 - ((end + done as u64) % 512) as usize).min(pad - done);
            crate::fat_write::write_span(&mut self.r, end + done as u64, &zeros[..take])?;
            done += take;
        }
        Ok(())
    }

    /// 있는 파일의 내용을 통째로 바꾼다: 새 자리에 다 쓴 뒤 **항목 묶음이 든 섹터 하나**를 바꿔 쓴다(어느 순간에 끊겨도 옛것 또는 새것, 자리도 한 벌만 더 듦).
    /// 항목 묶음이 두 섹터에 걸쳐 있으면 한 번에 못 바꾸므로 아무것도 안 하고 `Ok(false)`.
    pub(crate) fn replace_file(&mut self, path: &str, data: &[u8]) -> Result<bool, Error> {
        self.chain.clear();
        self.check_writable()?;
        let (parent_path, leaf) = split_leaf(path);
        let parent = self.lookup(parent_path)?;
        let f = self.find_set(&parent, leaf)?.ok_or(Error::NotFound)?;
        if f.attr & ATTR_DIR != 0 {
            return Err(Error::WrongKind);
        }
        let lba = f.loc[0].0;
        if f.loc[..f.n].iter().any(|p| p.0 != lba) {
            return Ok(false);
        }
        self.ensure_bitmap()?;
        // ① 새 내용 → 확정 → 비트맵
        let n = (data.len() as u64).div_ceil(u64::from(self.spc) * 512) as u32;
        let first = if n > 0 { self.alloc_run(n)? } else { 0 };
        if n > 0 {
            self.write_content(first, data)?;
            self.r.flush()?;
            self.bitmap_mark(first, n, true)?;
        }
        // ② 전환: 첫 클러스터·크기·날짜·검사합을 한 섹터 쓰기로. 여기서 오류가 나면 전환이 됐는지 모르므로 새 자리를 풀지 않는다
        let mut sec = [0u8; 512];
        self.r.read(lba, &mut sec)?;
        let at = |i: usize| usize::from(f.loc[i].1);
        let len = data.len() as u64;
        let ts = crate::fat_create::stamp(self.time);
        if ts >> 16 != 0x21 {
            for o in [12usize, 16] {
                sec[at(0) + o..at(0) + o + 4].copy_from_slice(&ts.to_le_bytes()); // 고친 때·본 때
            }
            sec[at(0) + 21] = 0; // 고친 때의 10 ms 자리
        }
        let s = at(1);
        sec[s + 1] = if n == 0 { 1 } else { 3 };
        sec[s + 8..s + 16].copy_from_slice(&len.to_le_bytes());
        sec[s + 20..s + 24].copy_from_slice(&first.to_le_bytes());
        sec[s + 24..s + 32].copy_from_slice(&len.to_le_bytes());
        let mut sum = 0;
        for i in 0..f.n {
            let mut e = [0u8; 32];
            e.copy_from_slice(&sec[at(i)..at(i) + 32]);
            sum = set_checksum_step(sum, &e, i == 0);
        }
        sec[at(0) + 2..at(0) + 4].copy_from_slice(&sum.to_le_bytes());
        self.r.write(lba, &sec)?;
        self.r.flush()?;
        // ③ 옛 자리 풀기 (실패해도 새는 자리만 — 저장은 됐다)
        let _ = self.free_content(&f);
        Ok(true)
    }

    /// 파일을 지운다(폴더는 못 지움). 항목 묶음에 지움 표시(**첫 섹터를 먼저 — 이 한 번에 사라짐**) → flush → 비트맵 풀기.
    pub fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        self.remove_entry(path, false)
    }

    /// **빈** 폴더를 지운다. 든 것이 있으면 [`Error::NotEmpty`], 파일이면 `WrongKind`.
    pub fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        self.remove_entry(path, true)
    }

    fn remove_entry(&mut self, path: &str, want_dir: bool) -> Result<(), Error> {
        self.chain.clear();
        self.check_writable()?;
        let (parent_path, leaf) = split_leaf(path);
        validate_name(leaf)?;
        let parent = self.lookup(parent_path)?;
        let f = self.find_set(&parent, leaf)?.ok_or(Error::NotFound)?;
        if (f.attr & ATTR_DIR != 0) != want_dir {
            return Err(Error::WrongKind);
        }
        if want_dir {
            let node = self.lookup(path)?;
            let mut any = false;
            self.walk(node, &mut |_| {
                any = true;
                Flow::Stop
            })?;
            if any {
                return Err(Error::NotEmpty);
            }
        }
        self.ensure_bitmap()?;
        // 지움 표시: 앞 섹터부터(주 항목이 든 섹터가 먼저)
        let mut i = 0;
        while i < f.n {
            let lba = f.loc[i].0;
            let mut j = i;
            while j < f.n && f.loc[j].0 == lba {
                j += 1;
            }
            let mut sec = [0u8; 512];
            self.r.read(lba, &mut sec)?;
            for p in &f.loc[i..j] {
                sec[usize::from(p.1)] &= 0x7F;
            }
            self.r.write(lba, &sec)?;
            self.r.flush()?;
            i = j;
        }
        self.free_content(&f)
    }

    /// 항목 묶음이 쓰던 클러스터 풀기
    fn free_content(&mut self, f: &Found) -> Result<(), Error> {
        if f.first >= 2 {
            let csize = u64::from(self.spc) * 512;
            if f.flags & 2 != 0 {
                let n = f.data_len.div_ceil(csize) as u32;
                if f.first + n > self.clusters + 2 {
                    return Err(Error::BadChain);
                }
                self.bitmap_mark(f.first, n, false)?;
            } else {
                let (mut c, mut guard) = (f.first, 0u32);
                loop {
                    self.bitmap_mark(c, 1, false)?;
                    guard += 1;
                    if guard > self.clusters {
                        return Err(Error::BadChain);
                    }
                    match self.next(c, false)? {
                        Some(nx) => c = nx,
                        None => break,
                    }
                }
            }
        }
        Ok(())
    }
}

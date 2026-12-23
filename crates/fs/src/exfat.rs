// made in Kim.T.W. 수정일 : 2026-12-23
//! exFAT 읽기 전용 (Microsoft exFAT 규격). 섹터 512바이트, 이름 비교는 유니코드 단순 접기(업케이스 표는 안 읽음).
//!
//! 폴더는 32바이트 항목 묶음: 파일(0x85) + 스트림(0xC0) + 이름(0xC1 × n). 파일 내용은 클러스터가 이어져 있으면
//! (NoFatChain) FAT 를 안 보고, 아니면 FAT 사슬을 따라간다.

use crate::DIR_RUN;
use crate::fat::{Flow, read_span};
use crate::{BlockRead, DirEntry, Error, ExtentFn, Name, Node, components, names_equal};

pub struct ExFat<R: BlockRead> {
    pub(crate) r: R,
    pub part_lba: u64,
    pub(crate) fat_lba: u64,
    pub(crate) heap_lba: u64,
    pub spc: u32,
    /// 데이터 클러스터 수
    pub clusters: u32,
    pub(crate) root_clus: u32,
    pub(crate) fat_cache_lba: u64,
    fat_cache: [u8; 512],
    /// FAT 개수(쓰기는 1개만 지원)
    pub(crate) nfats: u8,
    /// 할당 비트맵 (첫 클러스터, 바이트 길이) — 쓰기 때 처음 찾는다
    pub(crate) bitmap: Option<(u32, u64)>,
    /// 대문자 변환 표 (첫 클러스터, 바이트 길이) — 비-ASCII 이름의 해시를 만들 때 처음 찾는다
    pub(crate) upcase: Option<(u32, u64)>,
    pub(crate) time: crate::fat_create::FatTime,
    /// 클러스터 위치 캐시(FAT 사슬로 이어진 큰 파일 이어 읽기용)
    pub(crate) chain: crate::ChainCache,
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

/// 항목 묶음 검사합.
pub(crate) fn set_checksum_step(sum: u16, data: &[u8], skip_first: bool) -> u16 {
    let mut s = sum;
    for (i, &b) in data.iter().enumerate() {
        if skip_first && (i == 2 || i == 3) {
            continue;
        }
        s = s.rotate_right(1).wrapping_add(u16::from(b));
    }
    s
}

impl<R: BlockRead> ExFat<R> {
    /// `part_lba`의 부트 섹터를 exFAT 볼륨으로 연다.
    pub fn mount(mut r: R, part_lba: u64) -> Result<Self, Error> {
        let mut b = [0u8; 512];
        r.read(part_lba, &mut b)?;
        if &b[3..11] != b"EXFAT   " || b[510] != 0x55 || b[511] != 0xAA {
            return Err(Error::Corrupt("not exFAT"));
        }
        if b[108] != 9 {
            return Err(Error::Unsupported("exFAT sector size != 512"));
        }
        let spc_shift = b[109];
        if spc_shift > 25 - 9 {
            return Err(Error::Corrupt("bad cluster size"));
        }
        let (fat_off, clusters, heap_off, root) = (le32(&b, 80), le32(&b, 92), le32(&b, 88), le32(&b, 96));
        if clusters == 0 || root < 2 || root >= clusters + 2 {
            return Err(Error::Corrupt("bad exFAT geometry"));
        }
        Ok(Self {
            r,
            part_lba,
            fat_lba: part_lba + u64::from(fat_off),
            heap_lba: part_lba + u64::from(heap_off),
            spc: 1 << spc_shift,
            clusters,
            root_clus: root,
            fat_cache_lba: u64::MAX,
            fat_cache: [0; 512],
            nfats: b[110],
            bitmap: None,
            upcase: None,
            time: crate::fat_create::FatTime::EPOCH,
            chain: crate::ChainCache::new(),
        })
    }

    /// 새로 만드는 항목에 찍을 시각(시계가 없으므로 부르는 쪽이 넣는다).
    pub fn set_time(&mut self, t: crate::fat_create::FatTime) {
        self.time = t;
    }

    /// 읽어 둔 FAT 섹터·클러스터 위치·비트맵 자리를 버린다(장치를 뺐다 꽂은 뒤).
    pub(crate) fn forget_cache(&mut self) {
        self.fat_cache_lba = u64::MAX;
        self.chain = crate::ChainCache::new();
        self.bitmap = None;
        self.upcase = None;
    }

    pub fn into_inner(self) -> R {
        self.r
    }

    pub(crate) fn cluster_lba(&self, c: u32) -> u64 {
        self.heap_lba + u64::from(c - 2) * u64::from(self.spc)
    }

    fn fat_entry(&mut self, c: u32) -> Result<u32, Error> {
        let off = u64::from(c) * 4;
        let lba = self.fat_lba + off / 512;
        if self.fat_cache_lba != lba {
            let mut s = [0u8; 512];
            self.r.read(lba, &mut s)?;
            self.fat_cache = s;
            self.fat_cache_lba = lba;
        }
        Ok(le32(&self.fat_cache, (off % 512) as usize))
    }

    /// `c`의 다음 클러스터. `contiguous`(NoFatChain)이면 FAT 를 안 보고 c+1. 끝이면 `None`.
    pub(crate) fn next(&mut self, c: u32, contiguous: bool) -> Result<Option<u32>, Error> {
        let v = if contiguous { c + 1 } else { self.fat_entry(c)? };
        if !contiguous && v >= 0xFFFF_FFF8 {
            return Ok(None);
        }
        if v < 2 || v >= self.clusters + 2 {
            return if contiguous { Ok(None) } else { Err(Error::BadChain) };
        }
        Ok(Some(v))
    }

    pub fn root(&self) -> Node {
        Node { is_dir: true, size: 0, cluster: self.root_clus, contiguous: false, entry: None }
    }

    /// 폴더의 32바이트 항목을 차례로 `f`에 준다(끝 표시 0x00 이면 멈춤).
    fn walk_raw(&mut self, dir: &Node, f: &mut dyn FnMut(&[u8]) -> Flow) -> Result<(), Error> {
        let mut buf = [0u8; DIR_RUN as usize * 512];
        let mut c = dir.cluster;
        let mut left_bytes = if dir.contiguous { dir.size } else { u64::MAX };
        let mut guard = 0u32;
        loop {
            for s in (0..self.spc).step_by(DIR_RUN as usize) {
                if left_bytes == 0 {
                    return Ok(());
                }
                // 이어진 폴더는 남은 크기만큼만
                let n = u64::from((self.spc - s).min(DIR_RUN)).min(left_bytes.div_ceil(512)) as usize;
                self.r.read(self.cluster_lba(c) + u64::from(s), &mut buf[..n * 512])?;
                left_bytes = left_bytes.saturating_sub(n as u64 * 512);
                for e in buf[..n * 512].as_chunks::<32>().0 {
                    if e[0] == 0 {
                        return Ok(());
                    }
                    if matches!(f(e), Flow::Stop) {
                        return Ok(());
                    }
                }
            }
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            match self.next(c, dir.contiguous)? {
                Some(n) => c = n,
                None => return Ok(()),
            }
        }
    }

    /// 폴더 `dir`의 파일·폴더를 `f`에 준다(검사합이 안 맞는 묶음·지운 항목은 건너뜀).
    pub fn walk(&mut self, dir: Node, f: &mut dyn FnMut(&DirEntry) -> Flow) -> Result<(), Error> {
        if !dir.is_dir {
            return Err(Error::WrongKind);
        }
        // 묶음 상태
        let mut remaining = 0u8;
        let (mut attr, mut sum, mut want_sum) = (0u16, 0u16, 0u16);
        let (mut flags, mut name_len, mut first, mut data_len, mut valid_len) = (0u8, 0usize, 0u32, 0u64, 0u64);
        let mut have_stream = false;
        let mut mtime = 0u32;
        let mut units = [0u16; 255];
        let mut nunits = 0usize;
        self.walk_raw(&dir, &mut |e| {
            let t = e[0];
            if t & 0x80 == 0 {
                remaining = 0; // 지운 항목(이 묶음의 나머지도 같이 지워져 있음)
                return Flow::Continue;
            }
            match t {
                0x85 => {
                    remaining = e[1];
                    if !(2..=18).contains(&remaining) {
                        remaining = 0;
                        return Flow::Continue;
                    }
                    attr = le16(e, 4);
                    mtime = le32(e, 12);
                    want_sum = le16(e, 2);
                    sum = set_checksum_step(0, e, true);
                    have_stream = false;
                    nunits = 0;
                }
                0xC0 if remaining > 0 && !have_stream => {
                    flags = e[1];
                    name_len = usize::from(e[3]);
                    valid_len = le64(e, 8);
                    first = le32(e, 20);
                    data_len = le64(e, 24);
                    have_stream = true;
                    sum = set_checksum_step(sum, e, false);
                    remaining -= 1;
                }
                0xC1 if remaining > 0 && have_stream => {
                    sum = set_checksum_step(sum, e, false);
                    for i in 0..15 {
                        if nunits < units.len() {
                            units[nunits] = le16(e, 2 + i * 2);
                            nunits += 1;
                        }
                    }
                    remaining -= 1;
                }
                _ => {
                    remaining = 0;
                    return Flow::Continue;
                }
            }
            if remaining == 0 && have_stream && sum == want_sum {
                let mut name = Name::new();
                for ch in char::decode_utf16(units[..name_len.min(nunits)].iter().copied()) {
                    name.push(ch.unwrap_or('\u{FFFD}'));
                }
                let is_dir = attr & 0x10 != 0;
                let ent = DirEntry {
                    name,
                    node: Node { is_dir, size: if is_dir { data_len } else { valid_len.min(data_len) }, cluster: first, contiguous: flags & 2 != 0, entry: None },
                    mtime,
                };
                have_stream = false;
                return f(&ent);
            }
            Flow::Continue
        })
    }

    /// 경로로 파일·폴더를 찾는다(빈 경로 = 루트).
    pub fn lookup(&mut self, path: &str) -> Result<Node, Error> {
        let mut node = self.root();
        for comp in components(path) {
            if !node.is_dir {
                return Err(Error::NotFound);
            }
            let mut found = None;
            self.walk(node, &mut |e| {
                if names_equal(e.name.as_str(), comp) {
                    found = Some(e.node);
                    Flow::Stop
                } else {
                    Flow::Continue
                }
            })?;
            node = found.ok_or(Error::NotFound)?;
        }
        Ok(node)
    }

    /// 사슬로 이어진 파일(첫 클러스터 `first`)의 `idx` 번째 클러스터. 캐시에서 가장 가까운 자리부터 따라간다.
    /// `scratch` = 멀리 갈 때 FAT 를 묶음으로 읽을 버퍼 (곧 덮어쓸 읽기 버퍼를 빌려 줌, 4 KB 보다 작으면 안 씀)
    pub(crate) fn seek_cluster(&mut self, first: u32, idx: u32, scratch: &mut [u8]) -> Result<u32, Error> {
        let (mut i, mut c) = self.chain.find(first, idx);
        if idx - i > crate::FAR {
            let fat = crate::FatShape { lba: self.fat_lba, width: 4, clusters: self.clusters, mask: u32::MAX };
            let mut small = [0u8; DIR_RUN as usize * 512];
            let buf = if scratch.len() > small.len() { scratch } else { &mut small[..] };
            return crate::follow(&mut self.r, &fat, c, idx - i, buf);
        }
        while i < idx {
            c = self.next(c, false)?.ok_or(Error::BadChain)?;
            i += 1;
        }
        Ok(c)
    }

    /// 캐시를 비운다(사슬이 바뀌었거나, 시험에서 캐시 없는 경우와 비교할 때).
    pub fn clear_chain_cache(&mut self) {
        self.chain.clear();
    }

    /// 파일 `node`의 `offset`부터 `out.len()`바이트(파일 끝에서 잘림)를 읽고 읽은 수를 돌려준다.
    pub fn read(&mut self, node: &Node, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        if node.is_dir {
            return Err(Error::WrongKind);
        }
        if offset >= node.size || out.is_empty() {
            return Ok(0);
        }
        let want = out.len().min((node.size - offset) as usize);
        let csize = u64::from(self.spc) * 512;
        let mut c = node.cluster;
        if c < 2 {
            return Err(Error::Corrupt("file has no clusters"));
        }
        if node.contiguous {
            // 이어져 있으면 한 번에(클러스터 계산만)
            let byte = self.cluster_lba(c) * 512 + offset;
            read_span(&mut self.r, byte, &mut out[..want])?;
            return Ok(want);
        }
        let file_first = c;
        c = self.seek_cluster(file_first, (offset / csize) as u32, &mut out[..want])?;
        let (mut pos, mut done) = (offset, 0usize);
        let mut last = (c, (offset / csize) as u32);
        while done < want {
            let first = c;
            last = (first, (pos / csize) as u32);
            let mut run = 1u64;
            let mut nxt = self.next(c, false)?;
            let in_off = pos % csize;
            while let Some(n) = nxt {
                if n != first + run as u32 || (run * csize - in_off) as usize >= want - done || run >= 128 {
                    break;
                }
                run += 1;
                nxt = self.next(n, false)?;
            }
            let span = ((run * csize - in_off) as usize).min(want - done);
            let at = self.cluster_lba(first) * 512 + in_off;
            read_span(&mut self.r, at, &mut out[done..done + span])?;
            done += span;
            pos += span as u64;
            match nxt {
                Some(n) => c = n,
                None if done < want => return Err(Error::BadChain),
                None => {}
            }
        }
        self.chain.put(file_first, last.1, last.0);
        Ok(done)
    }

    /// 파일이 차지한 디스크 영역을 이어진 구간 `(장치 LBA, 섹터 수)`로 나열한다(마지막은 파일 크기에 맞춰 자름).
    pub fn extents(&mut self, node: &Node, f: ExtentFn<'_>) -> Result<u32, Error> {
        if node.is_dir || node.size == 0 {
            return Ok(0);
        }
        let mut left = node.size.div_ceil(512);
        let (mut c, mut n) = (node.cluster, 0u32);
        let (mut start, mut secs) = (0u64, 0u64);
        let mut guard = 0u32;
        while left > 0 {
            let take = left.min(u64::from(self.spc));
            let lba = self.cluster_lba(c);
            if secs > 0 && lba == start + secs {
                secs += take;
            } else {
                if secs > 0 {
                    f(start, secs);
                    n += 1;
                }
                start = lba;
                secs = take;
            }
            left -= take;
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            if left > 0 {
                c = self.next(c, node.contiguous)?.ok_or(Error::BadChain)?;
            }
        }
        if secs > 0 {
            f(start, secs);
            n += 1;
        }
        Ok(n)
    }
}

impl<R: crate::BlockWrite> ExFat<R> {
    /// 크기를 안 바꾸고 파일 `node`의 `offset`부터 `data`를 덮어쓴다(데이터 클러스터만 — FAT·폴더 항목은 안 건드림). 끝에서 flush.
    pub fn write_in_place(&mut self, node: &Node, offset: u64, data: &[u8]) -> Result<(), Error> {
        use crate::fat_write::write_span;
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
        if node.contiguous {
            let at = self.cluster_lba(c) * 512 + offset;
            write_span(&mut self.r, at, data)?;
            self.r.flush()?;
            return Ok(());
        }
        let file_first = c;
        c = self.seek_cluster(file_first, (offset / csize) as u32, &mut [])?;
        let (mut pos, mut done) = (offset, 0usize);
        let mut last = (c, (offset / csize) as u32);
        while done < data.len() {
            last = (c, (pos / csize) as u32);
            let in_off = pos % csize;
            let span = ((csize - in_off) as usize).min(data.len() - done);
            let at = self.cluster_lba(c) * 512 + in_off;
            write_span(&mut self.r, at, &data[done..done + span])?;
            done += span;
            pos += span as u64;
            if done < data.len() {
                c = self.next(c, false)?.ok_or(Error::BadChain)?;
            }
        }
        self.r.flush()?;
        self.chain.put(file_first, last.1, last.0);
        Ok(())
    }
}


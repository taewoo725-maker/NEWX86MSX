// made in Kim.T.W. 수정일 : 2026-12-23
//! FAT12/16/32 읽기 + 긴 이름(VFAT). 읽기 전용, 섹터 512바이트.

use crate::DIR_RUN;
use crate::{BlockRead, DirEntry, Error, ExtentFn, Name, Node, components, names_equal};

/// `walk_slots` 콜백: (칸, LBA, 섹터 안 위치, 끝 표시 뒤인가)
pub(crate) type SlotFn<'a> = dyn FnMut(&[u8], u64, u16, bool) -> Flow + 'a;

/// FAT 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fat12,
    Fat16,
    Fat32,
}

const ATTR_DIR: u8 = 0x10;
const ATTR_VOL: u8 = 0x08;
const ATTR_LFN: u8 = 0x0F;

/// 마운트한 FAT 볼륨. 장치(`R`)를 소유한다.
pub struct Fat<R: BlockRead> {
    pub(crate) r: R,
    pub kind: Kind,
    /// 파티션(볼륨) 시작 LBA
    pub part_lba: u64,
    /// 클러스터당 섹터 수
    pub spc: u32,
    pub(crate) fat_lba: u64,
    data_lba: u64,
    root_lba: u64,
    root_secs: u32,
    root_clus: u32,
    /// FAT 사본 수와 FAT 하나의 섹터 수, FAT32 FSInfo 섹터(없으면 0)
    pub(crate) nfats: u32,
    pub(crate) fatsz: u32,
    pub(crate) fsinfo_lba: u64,
    /// 데이터 클러스터 수
    pub clusters: u32,
    /// FAT 쪽 읽기 캐시(섹터 하나)
    pub(crate) fat_cache_lba: u64,
    fat_cache: [u8; 512],
    pub label: [u8; 11],
    /// 클러스터 위치 캐시(큰 파일 이어 읽기용)
    pub(crate) chain: crate::ChainCache,
    /// 새 파일·폴더에 찍을 시각(시계가 없어 부르는 쪽이 정함)
    pub(crate) time: crate::fat_create::FatTime,
    /// 마지막으로 찾은 경로 (같은 파일을 조각조각 읽을 때 폴더를 다시 훑지 않게)
    last: Option<LastFound>,
    /// 조각으로 나눠 준 폴더 목록이 멈춘 자리 (다음 조각을 처음부터 다시 훑지 않게)
    list_mark: Option<ListMark>,
}

/// 폴더(`dir` = 첫 클러스터)의 항목 `skip` 개를 주었고, 마지막으로 준 것의 디렉터리 항목이 (`lba`, `off`)에 있다
struct ListMark {
    dir: u32,
    skip: u32,
    lba: u64,
    off: u16,
    /// 그때의 32바이트 — 다시 쓸 때 그대로인지 확인한다
    slot: [u8; 32],
}

/// [`Fat::lookup`] 이 마지막으로 찾은 것. 다시 쓸 때는 항목이 그대로인지 그 섹터 하나를 읽어 확인한다.
struct LastFound {
    /// 경로의 지문 둘(서로 다른 씨앗)과 길이 — 경로를 통째로 들고 있지 않으려고
    sum: (u64, u64),
    len: usize,
    /// 그 파일이 든 폴더 경로의 지문과 길이
    dir_sum: (u64, u64),
    dir_len: usize,
    node: Node,
    /// 찾았을 때의 디렉터리 항목 32바이트
    slot: [u8; 32],
}

/// 경로를 (폴더, 이름)으로 가른다. 폴더가 없으면(루트의 파일) 폴더는 빈 글.
fn split_parent(path: &str) -> (&str, &str) {
    match path.rfind(['\\', '/']) {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

/// 바로 앞에 찾은 항목 다음부터 살펴볼 섹터 수 — 폴더 순서대로 이어 찾을 때(목록의 다음 파일)는 이 안에 있다
const NEAR_SECS: u32 = 2 * DIR_RUN;

/// 경로의 지문 둘 (FNV-1a, 씨앗만 다름)
fn path_sum(path: &str) -> (u64, u64) {
    let f = |seed: u64| path.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3));
    (f(0xCBF2_9CE4_8422_2325), f(0x8422_2325_CBF2_9CE4))
}

fn le16(b: &[u8], o: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[o], b[o + 1]]))
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// 짧은 이름 검사합(긴 이름 항목이 가리키는 값).
fn short_checksum(name11: &[u8]) -> u8 {
    name11.iter().fold(0u8, |s, &c| s.rotate_right(1).wrapping_add(c))
}

/// 폴더를 훑을 때 콜백의 반환.
pub enum Flow {
    Continue,
    Stop,
}

impl<R: BlockRead> Fat<R> {
    /// `part_lba`의 부트 섹터를 FAT 볼륨으로 연다.
    pub fn mount(mut r: R, part_lba: u64) -> Result<Self, Error> {
        let mut b = [0u8; 512];
        r.read(part_lba, &mut b)?;
        if b[510] != 0x55 || b[511] != 0xAA {
            return Err(Error::Corrupt("no 55AA signature"));
        }
        if &b[3..11] == b"EXFAT   " {
            return Err(Error::Corrupt("exFAT, not FAT"));
        }
        let bps = le16(&b, 11);
        if bps != 512 {
            return Err(Error::Unsupported("sector size != 512"));
        }
        let spc = u32::from(b[13]);
        let reserved = le16(&b, 14);
        let nfats = u32::from(b[16]);
        let root_ents = le16(&b, 17);
        let total16 = le16(&b, 19);
        let fatsz16 = le16(&b, 22);
        let total32 = le32(&b, 32);
        let fatsz32 = le32(&b, 36);
        if spc == 0 || !spc.is_power_of_two() || reserved == 0 || nfats == 0 {
            return Err(Error::Corrupt("bad BPB"));
        }
        let fatsz = if fatsz16 != 0 { fatsz16 } else { fatsz32 };
        let total = if total16 != 0 { total16 } else { total32 };
        if fatsz == 0 || total == 0 {
            return Err(Error::Corrupt("bad BPB sizes"));
        }
        let root_secs = (root_ents * 32).div_ceil(512);
        let meta = reserved + nfats * fatsz + root_secs;
        if total <= meta {
            return Err(Error::Corrupt("volume smaller than metadata"));
        }
        let clusters = (total - meta) / spc;
        let kind = if clusters < 4085 {
            Kind::Fat12
        } else if clusters < 65525 {
            Kind::Fat16
        } else {
            Kind::Fat32
        };
        let (root_clus, label_off) = if kind == Kind::Fat32 { (le32(&b, 44), 71) } else { (0, 43) };
        let mut label = [0u8; 11];
        label.copy_from_slice(&b[label_off..label_off + 11]);
        Ok(Self {
            r,
            kind,
            part_lba,
            spc,
            fat_lba: part_lba + u64::from(reserved),
            data_lba: part_lba + u64::from(meta),
            root_lba: part_lba + u64::from(reserved + nfats * fatsz),
            root_secs,
            root_clus,
            nfats,
            fatsz,
            fsinfo_lba: if kind == Kind::Fat32 && le16(&b, 48) != 0 { part_lba + u64::from(le16(&b, 48)) } else { 0 },
            clusters,
            fat_cache_lba: u64::MAX,
            fat_cache: [0; 512],
            label,
            chain: crate::ChainCache::new(),
            time: crate::fat_create::FatTime::EPOCH,
            last: None,
            list_mark: None,
        })
    }

    /// 새로 만드는 파일·폴더에 찍을 시각을 정한다(기본 1980-01-01).
    pub fn set_time(&mut self, t: crate::fat_create::FatTime) {
        self.time = t;
    }

    pub(crate) fn root_cluster(&self) -> u32 {
        self.root_clus
    }

    /// 읽어 둔 FAT 섹터·클러스터 위치를 버린다(장치를 뺐다 꽂은 뒤).
    pub(crate) fn forget_cache(&mut self) {
        self.fat_cache_lba = u64::MAX;
        self.chain = crate::ChainCache::new();
        self.last = None;
        self.list_mark = None;
    }

    /// [`Fat::set_list_mark`] 로 적어 둔 것이 `dir` 의 `skip` 번째 자리이고 그 항목이 그대로면 그 자리
    pub(crate) fn list_mark(&mut self, dir: &Node, skip: u32) -> Option<(u64, u16)> {
        let m = self.list_mark.as_ref()?;
        if m.dir != dir.cluster || m.skip != skip || skip == 0 {
            return None;
        }
        let (lba, off, slot) = (m.lba, m.off, m.slot);
        let at = usize::from(off);
        let mut sec = [0u8; 512];
        (self.r.read(lba, &mut sec).is_ok() && sec.get(at..at + 32) == Some(&slot[..])).then_some((lba, off))
    }

    /// 목록 조각이 `entry` 까지(앞에서 `skip` 개) 갔다고 적어 둔다. 사슬이 아닌 FAT12/16 루트는 적지 않는다
    pub(crate) fn set_list_mark(&mut self, dir: &Node, skip: u32, entry: Option<(u64, u16)>) {
        self.list_mark = None;
        let Some((lba, off)) = entry else { return };
        let at = usize::from(off);
        let mut sec = [0u8; 512];
        if lba < self.data_lba || at + 32 > 512 || self.r.read(lba, &mut sec).is_err() {
            return;
        }
        let mut slot = [0u8; 32];
        slot.copy_from_slice(&sec[at..at + 32]);
        self.list_mark = Some(ListMark { dir: dir.cluster, skip, lba, off, slot });
    }

    /// [`Fat::walk`] 인데 `after`([`Fat::list_mark`])가 있으면 그 항목 다음부터 끝까지
    pub(crate) fn walk_after(&mut self, dir: Node, after: Option<(u64, u16)>, f: &mut dyn FnMut(&DirEntry) -> Flow) -> Result<(), Error> {
        self.walk_from(dir, after.map(|(lba, off)| (lba, off, u32::MAX)), f)
    }

    /// 장치를 돌려받는다.
    pub fn into_inner(self) -> R {
        self.r
    }

    fn fat_byte(&mut self, off: u64) -> Result<u8, Error> {
        let lba = self.fat_lba + off / 512;
        if self.fat_cache_lba != lba {
            let mut s = [0u8; 512];
            self.r.read(lba, &mut s)?;
            self.fat_cache = s;
            self.fat_cache_lba = lba;
        }
        Ok(self.fat_cache[(off % 512) as usize])
    }

    /// 다음 클러스터. 사슬 끝이면 `None`.
    pub(crate) fn next_cluster(&mut self, c: u32) -> Result<Option<u32>, Error> {
        let v = match self.kind {
            Kind::Fat12 => {
                let off = u64::from(c) + u64::from(c) / 2;
                let w = u32::from(self.fat_byte(off)?) | (u32::from(self.fat_byte(off + 1)?) << 8);
                let v = if c & 1 != 0 { w >> 4 } else { w & 0xFFF };
                if v >= 0xFF7 {
                    return Ok(None); // 끝(0xFF8..) 또는 불량(0xFF7)
                }
                v
            }
            Kind::Fat16 => {
                let off = u64::from(c) * 2;
                let v = u32::from(self.fat_byte(off)?) | (u32::from(self.fat_byte(off + 1)?) << 8);
                if v >= 0xFFF7 {
                    return Ok(None);
                }
                v
            }
            Kind::Fat32 => {
                let off = u64::from(c) * 4;
                let v = u32::from_le_bytes([self.fat_byte(off)?, self.fat_byte(off + 1)?, self.fat_byte(off + 2)?, self.fat_byte(off + 3)?]) & 0x0FFF_FFFF;
                if v >= 0x0FFF_FFF7 {
                    return Ok(None);
                }
                v
            }
        };
        if v < 2 || v >= self.clusters + 2 {
            return Err(Error::BadChain);
        }
        Ok(Some(v))
    }

    pub(crate) fn cluster_lba(&self, c: u32) -> u64 {
        self.data_lba + u64::from(c - 2) * u64::from(self.spc)
    }

    /// 루트 폴더.
    pub fn root(&self) -> Node {
        Node { is_dir: true, size: 0, cluster: self.root_clus, contiguous: false, entry: None }
    }

    /// 폴더 `dir`의 32바이트 항목을 차례로 `f`에 준다(끝 표시나 `Stop`이면 멈춤).
    /// 읽은 섹터들의 32바이트 칸을 `f` 에 준다. `true` = 끝 표시를 만났거나 `f` 가 멈추라고 함
    fn slots_of(buf: &[u8], lba: u64, f: &mut dyn FnMut(&[u8], u64, u16) -> Flow) -> bool {
        buf.as_chunks::<32>().0.iter().enumerate().any(|(j, e)| e[0] == 0 || matches!(f(e, lba + (j / 16) as u64, ((j % 16) * 32) as u16), Flow::Stop))
    }

    /// `from` = (디렉터리 항목의 LBA, 섹터 안 위치, 읽을 섹터 한도)가 있으면 **그 항목 바로 다음 칸부터**, 한도만큼만 본다.
    /// 클러스터 사슬 폴더에서만 쓴다(FAT12/16 루트는 처음부터).
    fn walk_raw_from(&mut self, dir: u32, from: Option<(u64, u16, u32)>, f: &mut dyn FnMut(&[u8], u64, u16) -> Flow) -> Result<(), Error> {
        let mut buf = [0u8; DIR_RUN as usize * 512];
        if from.is_none() && dir == 0 && self.kind != Kind::Fat32 {
            for i in (0..self.root_secs).step_by(DIR_RUN as usize) {
                let n = (self.root_secs - i).min(DIR_RUN) as usize;
                let lba = self.root_lba + u64::from(i);
                self.r.read(lba, &mut buf[..n * 512])?;
                if Self::slots_of(&buf[..n * 512], lba, f) {
                    return Ok(());
                }
            }
            return Ok(());
        }
        let mut c = if dir == 0 { self.root_clus } else { dir };
        // 시작 자리: (첫 클러스터 안에서 건너뛸 섹터 묶음의 시작, 그 묶음에서 건너뛸 칸 수), 남은 섹터 한도
        let (mut s0, mut skip, mut left) = (0u32, 0usize, u32::MAX);
        if let Some((lba, off, limit)) = from {
            let rel = lba.checked_sub(self.data_lba).ok_or(Error::BadChain)?;
            c = u32::try_from(rel / u64::from(self.spc)).map_err(|_| Error::BadChain)? + 2;
            let sec = (rel % u64::from(self.spc)) as u32;
            s0 = sec - sec % DIR_RUN;
            skip = ((sec - s0) as usize * 512 + usize::from(off)) / 32 + 1;
            left = limit;
        }
        let mut guard = 0u32;
        loop {
            for s in (s0..self.spc).step_by(DIR_RUN as usize) {
                if left == 0 {
                    return Ok(());
                }
                let n = (self.spc - s).min(DIR_RUN) as usize;
                let lba = self.cluster_lba(c) + u64::from(s);
                self.r.read(lba, &mut buf[..n * 512])?;
                left = left.saturating_sub(n as u32);
                let mut k = skip.min(n * 16); // 이 묶음에서 건너뛸 칸 (시작 항목까지)
                skip -= k;
                let mut g = |e: &[u8], l: u64, o: u16| {
                    if k > 0 {
                        k -= 1;
                        Flow::Continue
                    } else {
                        f(e, l, o)
                    }
                };
                if Self::slots_of(&buf[..n * 512], lba, &mut g) {
                    return Ok(());
                }
            }
            s0 = 0;
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            match self.next_cluster(c)? {
                Some(n) => c = n,
                None => return Ok(()),
            }
        }
    }

    /// 폴더의 **모든** 32바이트 칸을 차례로 `f(칸, LBA, 섹터 안 위치, 끝 표시 뒤인가)`에 준다 — 끝 표시(0x00) 뒤의 칸(규격상 전부 빈 칸)도
    /// 폴더 사슬 끝까지 준다. 새 항목을 넣을 빈 칸을 찾을 때 쓴다.
    pub(crate) fn walk_slots(&mut self, dir: u32, f: &mut SlotFn<'_>) -> Result<(), Error> {
        let mut sec = [0u8; 512];
        let mut after_end = false;
        if dir == 0 && self.kind != Kind::Fat32 {
            for i in 0..self.root_secs {
                let lba = self.root_lba + u64::from(i);
                self.r.read(lba, &mut sec)?;
                for (j, e) in sec.as_chunks::<32>().0.iter().enumerate() {
                    if e[0] == 0 {
                        after_end = true;
                    }
                    if matches!(f(e, lba, (j * 32) as u16, after_end), Flow::Stop) {
                        return Ok(());
                    }
                }
            }
            return Ok(());
        }
        let mut c = if dir == 0 { self.root_clus } else { dir };
        let mut guard = 0u32;
        loop {
            for s in 0..self.spc {
                let lba = self.cluster_lba(c) + u64::from(s);
                self.r.read(lba, &mut sec)?;
                for (j, e) in sec.as_chunks::<32>().0.iter().enumerate() {
                    if e[0] == 0 {
                        after_end = true;
                    }
                    if matches!(f(e, lba, (j * 32) as u16, after_end), Flow::Stop) {
                        return Ok(());
                    }
                }
            }
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
            match self.next_cluster(c)? {
                Some(n) => c = n,
                None => return Ok(()),
            }
        }
    }

    /// 폴더 사슬의 마지막 클러스터(고정 크기 루트 영역이면 `None`).
    pub(crate) fn dir_last_cluster(&mut self, dir: u32) -> Result<Option<u32>, Error> {
        if dir == 0 && self.kind != Kind::Fat32 {
            return Ok(None);
        }
        let mut c = if dir == 0 { self.root_clus } else { dir };
        let mut guard = 0u32;
        while let Some(n) = self.next_cluster(c)? {
            c = n;
            guard += 1;
            if guard > self.clusters + 1 {
                return Err(Error::BadChain);
            }
        }
        Ok(Some(c))
    }

    /// 폴더 `dir`의 항목(짧은 이름·긴 이름 합쳐서)을 `f`에 준다. `.`·`..`·볼륨 이름·지운 항목은 건너뜀.
    pub fn walk(&mut self, dir: Node, f: &mut dyn FnMut(&DirEntry) -> Flow) -> Result<(), Error> {
        self.walk_from(dir, None, f)
    }

    /// [`Self::walk`] 인데 `from`(`walk_raw_from`)이 있으면 그 항목 다음부터 한도만큼만.
    fn walk_from(&mut self, dir: Node, from: Option<(u64, u16, u32)>, f: &mut dyn FnMut(&DirEntry) -> Flow) -> Result<(), Error> {
        if !dir.is_dir {
            return Err(Error::WrongKind);
        }
        let mut lfn = [0u16; 260];
        let mut lfn_n = 0u8; // 아직 기다리는 조각 수(0 = 긴 이름 없음)
        let mut lfn_sum = 0u8;
        let mut lfn_ok = false;
        let kind = self.kind;
        self.walk_raw_from(dir.cluster, from, &mut |e, lba, off| {
            if e[0] == 0xE5 {
                lfn_n = 0;
                lfn_ok = false;
                return Flow::Continue;
            }
            if e[11] == ATTR_LFN {
                let ord = e[0];
                let seq = usize::from(ord & 0x1F);
                if seq == 0 || seq > 20 {
                    lfn_ok = false;
                    lfn_n = 0;
                    return Flow::Continue;
                }
                if ord & 0x40 != 0 {
                    lfn_n = seq as u8;
                    lfn_sum = e[13];
                    lfn_ok = true;
                    lfn.fill(0xFFFF);
                } else if !lfn_ok || e[13] != lfn_sum || seq as u8 != lfn_n.wrapping_sub(1) {
                    lfn_ok = false;
                    lfn_n = 0;
                    return Flow::Continue;
                } else {
                    lfn_n = seq as u8;
                }
                let base = (seq - 1) * 13;
                const OFFS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
                for (i, &o) in OFFS.iter().enumerate() {
                    lfn[base + i] = u16::from_le_bytes([e[o], e[o + 1]]);
                }
                return Flow::Continue;
            }
            let attr = e[11];
            if attr & ATTR_VOL != 0 {
                lfn_n = 0;
                lfn_ok = false;
                return Flow::Continue;
            }
            let mut name = Name::new();
            let use_lfn = lfn_ok && lfn_n == 1 && lfn_sum == short_checksum(&e[..11]);
            if use_lfn {
                let units = lfn.iter().copied().take_while(|&u| u != 0 && u != 0xFFFF);
                for ch in char::decode_utf16(units) {
                    name.push(ch.unwrap_or('\u{FFFD}'));
                }
            } else {
                let lower_base = e[12] & 0x08 != 0;
                let lower_ext = e[12] & 0x10 != 0;
                let fix = |c: u8, lower: bool| -> char {
                    let c = if lower { c.to_ascii_lowercase() } else { c };
                    char::from(c)
                };
                for (i, &c) in e[..8].iter().enumerate() {
                    if c == b' ' {
                        break;
                    }
                    let c = if i == 0 && c == 0x05 { 0xE5 } else { c };
                    name.push(fix(c, lower_base));
                }
                if e[8] != b' ' {
                    name.push('.');
                    for &c in &e[8..11] {
                        if c == b' ' {
                            break;
                        }
                        name.push(fix(c, lower_ext));
                    }
                }
            }
            lfn_n = 0;
            lfn_ok = false;
            let s = name.as_str();
            if s == "." || s == ".." {
                return Flow::Continue;
            }
            let hi = if kind == Kind::Fat32 { le16(e, 20) } else { 0 };
            let ent = DirEntry {
                name,
                node: Node { is_dir: attr & ATTR_DIR != 0, size: u64::from(le32(e, 28)), cluster: (hi << 16) | le16(e, 26), contiguous: false, entry: Some((lba, off)) },
                mtime: le32(e, 22),
            };
            f(&ent)
        })
    }

    /// 경로(`\ROMS\Konami\GAME.ROM` 또는 `/`)로 파일·폴더를 찾는다. 빈 경로 = 루트.
    pub fn lookup(&mut self, path: &str) -> Result<Node, Error> {
        if let Some(n) = self.lookup_last(path) {
            return Ok(n);
        }
        if let Some(n) = self.lookup_near(path) {
            self.remember(path, &n);
            return Ok(n);
        }
        let n = self.lookup_walk(path)?;
        self.remember(path, &n);
        Ok(n)
    }

    /// 바로 앞에 찾은 경로와 같고 그 디렉터리 항목이 그때와 한 바이트도 다르지 않으면 그 결과. 섹터 하나만 읽는다.
    fn lookup_last(&mut self, path: &str) -> Option<Node> {
        let l = self.last.as_ref()?;
        if l.len != path.len() || l.sum != path_sum(path) {
            return None;
        }
        let (node, slot) = (l.node, l.slot);
        let (lba, off) = node.entry?;
        let mut sec = [0u8; 512];
        if self.r.read(lba, &mut sec).is_err() || sec[usize::from(off)..usize::from(off) + 32] != slot {
            self.last = None; // 바뀌었거나 못 읽음 — 처음부터 다시 찾는다
            return None;
        }
        Some(node)
    }

    /// 바로 앞에 찾은 파일과 같은 폴더의 다른 파일이면, 그 항목 바로 다음부터 [`NEAR_SECS`] 섹터만 먼저 본다.
    /// 목록 순서대로 파일을 하나씩 여는 일(ROMtype 알아내기)에서 폴더를 처음부터 훑지 않게. 못 찾으면 `None` — 처음부터 찾는다.
    fn lookup_near(&mut self, path: &str) -> Option<Node> {
        let l = self.last.as_ref()?;
        let (dir, name) = split_parent(path);
        if l.dir_len != dir.len() || l.dir_sum != path_sum(dir) || name.is_empty() {
            return None;
        }
        let (slot, (lba, off)) = (l.slot, l.node.entry?);
        if lba < self.data_lba {
            return None; // FAT12/16 루트 폴더는 클러스터 사슬이 아님
        }
        let mut sec = [0u8; 512];
        if self.r.read(lba, &mut sec).is_err() || sec[usize::from(off)..usize::from(off) + 32] != slot {
            self.last = None;
            return None;
        }
        let dir_node = Node { is_dir: true, size: 0, cluster: 0, contiguous: false, entry: None };
        let mut found = None;
        let r = self.walk_from(dir_node, Some((lba, off, NEAR_SECS)), &mut |e| {
            if names_equal(e.name.as_str(), name) {
                found = Some(e.node);
                Flow::Stop
            } else {
                Flow::Continue
            }
        });
        found.filter(|_| r.is_ok())
    }

    /// 찾은 파일을 기억해 둔다 (폴더·루트는 아님).
    fn remember(&mut self, path: &str, n: &Node) {
        self.last = None;
        let (Some((lba, off)), false) = (n.entry, n.is_dir) else { return };
        let off = usize::from(off);
        let mut sec = [0u8; 512];
        if off + 32 > 512 || self.r.read(lba, &mut sec).is_err() {
            return;
        }
        let dir = split_parent(path).0;
        let mut l = LastFound { sum: path_sum(path), len: path.len(), dir_sum: path_sum(dir), dir_len: dir.len(), node: *n, slot: [0; 32] };
        l.slot.copy_from_slice(&sec[off..off + 32]);
        self.last = Some(l);
    }

    fn lookup_walk(&mut self, path: &str) -> Result<Node, Error> {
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

    /// 파일(첫 클러스터 `first`)의 `idx` 번째 클러스터. 캐시에서 가장 가까운 자리부터 따라간다.
    /// `scratch` = 멀리 갈 때 FAT 를 묶음으로 읽을 버퍼 (곧 덮어쓸 읽기 버퍼를 빌려 줌, 4 KB 보다 작으면 안 씀)
    pub(crate) fn seek_cluster(&mut self, first: u32, idx: u32, scratch: &mut [u8]) -> Result<u32, Error> {
        let (mut i, mut c) = self.chain.find(first, idx);
        if self.kind != Kind::Fat12 && idx - i > crate::FAR {
            let (width, mask) = if self.kind == Kind::Fat16 { (2, 0xFFFF) } else { (4, 0x0FFF_FFFF) };
            let fat = crate::FatShape { lba: self.fat_lba, width, clusters: self.clusters, mask };
            let mut small = [0u8; DIR_RUN as usize * 512];
            let buf = if scratch.len() > small.len() { scratch } else { &mut small[..] };
            return crate::follow(&mut self.r, &fat, c, idx - i, buf);
        }
        while i < idx {
            c = self.next_cluster(c)?.ok_or(Error::BadChain)?;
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
        let file_first = c;
        c = self.seek_cluster(file_first, (offset / csize) as u32, &mut out[..want])?;
        let (mut pos, mut done) = (offset, 0usize);
        let mut last = (c, (offset / csize) as u32);
        while done < want {
            // c 에서 이어지는 클러스터 묶음(연속이면 한 번에 읽는다)
            let first = c;
            last = (first, (pos / csize) as u32);
            let mut run = 1u64;
            let mut next = self.next_cluster(c)?;
            let in_off = pos % csize;
            while let Some(n) = next {
                if n != first + run as u32 || (run * csize - in_off) as usize >= want - done || run >= 128 {
                    break;
                }
                run += 1;
                next = self.next_cluster(n)?;
            }
            let span = ((run * csize - in_off) as usize).min(want - done);
            let at = self.cluster_lba(first) * 512 + in_off;
            read_span(&mut self.r, at, &mut out[done..done + span])?;
            done += span;
            pos += span as u64;
            match next {
                Some(n) => c = n,
                None if done < want => return Err(Error::BadChain),
                None => {}
            }
        }
        self.chain.put(file_first, last.1, last.0);
        Ok(done)
    }

    /// 파일이 차지한 디스크 영역을 이어진 구간 `(장치 LBA, 섹터 수)`로 나열한다(가상 하드 이미지를 섹터 단위로 읽고 쓰기 위한 것).
    /// 마지막 구간은 파일 크기에 맞춰 자른다. 구간 수를 돌려준다.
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
                c = self.next_cluster(c)?.ok_or(Error::BadChain)?;
            }
        }
        if secs > 0 {
            f(start, secs);
            n += 1;
        }
        Ok(n)
    }
}

/// 바이트 위치 `byte`(= LBA×512 + 섹터 안 위치)부터 `out.len()`바이트를 읽는다. 앞뒤 어긋난 부분은 섹터 하나씩 읽어 맞춘다.
pub(crate) fn read_span<R: BlockRead>(r: &mut R, byte: u64, out: &mut [u8]) -> Result<(), Error> {
    let mut done = 0usize;
    let mut pos = byte;
    let mut tmp = [0u8; 512];
    // 앞쪽: 섹터 경계가 아니면 한 섹터 읽어 필요한 만큼만
    let head = (pos % 512) as usize;
    if head != 0 {
        r.read(pos / 512, &mut tmp)?;
        let n = (512 - head).min(out.len());
        out[..n].copy_from_slice(&tmp[head..head + n]);
        done += n;
        pos += n as u64;
    }
    // 가운데: 섹터 정수 개는 한 번에
    let mid = (out.len() - done) / 512 * 512;
    if mid > 0 {
        r.read(pos / 512, &mut out[done..done + mid])?;
        done += mid;
        pos += mid as u64;
    }
    // 뒤쪽
    if done < out.len() {
        r.read(pos / 512, &mut tmp)?;
        let n = out.len() - done;
        out[done..].copy_from_slice(&tmp[..n]);
    }
    Ok(())
}


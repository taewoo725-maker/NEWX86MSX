// made in Kim.T.W. 수정일 : 2026-12-30
//! FAT16/32 새 파일·새 폴더 만들기 (IO1-6b). 쓰기 순서는 [`crate::fat_write`]와 같은 원칙: **만들어짐의 순간은 한 섹터 쓰기 하나**.
//!
//! 순서: ① 데이터 클러스터를 새로 잡아 쓰고 사슬을 만든다(아직 아무도 안 가리킴) → flush
//!       ② (폴더에 빈 칸이 없으면) 폴더 사슬에 0 으로 채운 클러스터를 이어 붙인다 → flush
//!       ③ 폴더 항목을 쓴다: 긴 이름 조각들 → (섹터가 갈리면 flush) → **짧은 이름 항목이 든 섹터를 마지막에** → flush
//!       전원이 끊기면: ①·② 뒤면 새어 나간 클러스터뿐, ③ 중간이면 짝 없는 긴 이름 조각(읽을 때 무시됨), 짧은 항목이 써진 순간 파일이 생긴다.
//!
//! 이름: Windows 와 같은 규칙. 8.3 에 맞고 대소문자가 안 섞이면 짧은 항목 하나(소문자면 NT 대소문자 표시 0x08/0x10),
//! 아니면 긴 이름 항목들 + `BASIS~N.EXT` 별칭(겹치지 않게 N 을 고름). 수정 시각은 [`Fat::set_time`]으로 정한 값(기본 1980-01-01).

use crate::fat::{Fat, Flow, Kind};
use crate::{BlockWrite, Error, Node};

/// FAT 날짜·시각. 시계가 없으므로 부르는 쪽(에뮬 본체)이 넣어 준다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub min: u8,
    pub sec: u8,
}

impl FatTime {
    /// FAT 의 기본(시계 없음) 값: 1980-01-01 00:00:00.
    pub const EPOCH: FatTime = FatTime { year: 1980, month: 1, day: 1, hour: 0, min: 0, sec: 0 };

    pub fn packed(&self) -> u32 {
        (u32::from(self.date()) << 16) | u32::from(self.time())
    }

    pub(crate) fn date(&self) -> u16 {
        (self.year.saturating_sub(1980).min(127) << 9) | (u16::from(self.month.clamp(1, 12)) << 5) | u16::from(self.day.clamp(1, 31))
    }

    pub(crate) fn time(&self) -> u16 {
        (u16::from(self.hour.min(23)) << 11) | (u16::from(self.min.min(59)) << 5) | u16::from(self.sec.min(59) / 2)
    }
}

/// 부르는 쪽이 [`set_clock`] 으로 넣어 준 지금 시각 (FAT 꼴 `날짜 << 16 | 시각`, 0 = 모름). 볼륨에 따로 [`set_time`] 을 하지 않았으면 이것을 쓴다
/// (파일은 어느 코어에서든 쓰므로 원자값)
static CLOCK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// 새로 쓰는 파일에 찍을 지금 시각 (모든 볼륨)
pub fn set_clock(t: FatTime) {
    CLOCK.store(t.packed(), core::sync::atomic::Ordering::Relaxed);
}

/// 볼륨에 정해 둔 시각 `own`, 없으면(기본값) [`set_clock`] 의 시각 — FAT 꼴 묶음
pub(crate) fn stamp(own: FatTime) -> u32 {
    let c = CLOCK.load(core::sync::atomic::Ordering::Relaxed);
    if own == FatTime::EPOCH && c != 0 { c } else { own.packed() }
}

const ATTR_DIR: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;

/// 짧은 이름에 쓸 수 있는 글자(대문자 기준).
fn short_ok(c: char) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || "!#$%&'()-@^_`{}~".contains(c)
}

fn forbidden(c: char) -> bool {
    (c as u32) < 0x20 || "\\/:*?\"<>|".contains(c)
}

/// 이름을 8.3 짧은 항목 하나로 쓸 수 있으면 (11바이트 이름, NT 대소문자 표시). 아니면 `None`(긴 이름 필요).
pub(crate) fn fits_short(name: &str) -> Option<([u8; 11], u8)> {
    let (base, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    };
    if base.is_empty() || base.chars().count() > 8 || ext.chars().count() > 3 || base.contains('.') {
        return None;
    }
    let case_of = |s: &str| -> Option<Option<bool>> {
        // Some(None) = 글자 없음/숫자뿐, Some(Some(lower)) = 한 가지 대소문자, None = 섞임·쓸 수 없는 글자
        let (mut up, mut low) = (false, false);
        for c in s.chars() {
            if c.is_ascii_lowercase() {
                low = true;
            } else if c.is_ascii_uppercase() {
                up = true;
            }
            if !short_ok(c.to_ascii_uppercase()) {
                return None;
            }
        }
        if up && low { None } else { Some(if low { Some(true) } else if up { Some(false) } else { None }) }
    };
    let (cb, ce) = (case_of(base)?, case_of(ext)?);
    let mut out = [b' '; 11];
    for (i, c) in base.chars().enumerate() {
        out[i] = c.to_ascii_uppercase() as u8;
    }
    for (i, c) in ext.chars().enumerate() {
        out[8 + i] = c.to_ascii_uppercase() as u8;
    }
    if out[0] == 0xE5 {
        out[0] = 0x05;
    }
    let flags = (if cb == Some(true) { 0x08 } else { 0 }) | (if ce == Some(true) { 0x10 } else { 0 });
    Some((out, flags))
}

/// 긴 이름의 짧은 별칭 `BASIS~N.EXT` (N 은 1부터).
pub(crate) fn alias(name: &str, n: u32) -> [u8; 11] {
    let (base, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    };
    let clean = |c: char| -> Option<u8> {
        if c == ' ' || c == '.' {
            return None;
        }
        let u = c.to_ascii_uppercase();
        Some(if short_ok(u) { u as u8 } else { b'_' })
    };
    let mut tail = [0u8; 12];
    let mut tl = 0;
    let digits = {
        let mut d = [0u8; 10];
        let (mut x, mut k) = (n, 0);
        while x > 0 {
            d[k] = b'0' + (x % 10) as u8;
            x /= 10;
            k += 1;
        }
        (d, k)
    };
    tail[tl] = b'~';
    tl += 1;
    for i in (0..digits.1).rev() {
        tail[tl] = digits.0[i];
        tl += 1;
    }
    let keep = 8 - tl;
    let mut out = [b' '; 11];
    let mut bi = 0;
    for c in base.chars().filter_map(clean) {
        if bi == keep {
            break;
        }
        out[bi] = c;
        bi += 1;
    }
    out[bi..bi + tl].copy_from_slice(&tail[..tl]);
    for (i, c) in ext.chars().filter_map(clean).take(3).enumerate() {
        out[8 + i] = c;
    }
    out
}

/// 긴 이름의 짧은 별칭에 쓰는 가장 큰 번호 (화면·상태 저장 이름의 번호가 4자리)
const ALIAS_MAX: u32 = 9999;

/// 짧은 항목 이름의 `~N` 번호 (별칭 모양이 아니면 `None`)
fn alias_num(name11: &[u8]) -> Option<u32> {
    let base = name11.get(..8)?;
    let at = base.iter().rposition(|&c| c == b'~')?;
    let mut n = 0u32;
    for &c in base[at + 1..].iter().take_while(|&&c| c != b' ') {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u32::from(c - b'0');
    }
    (n > 0).then_some(n)
}

fn short_checksum(name11: &[u8; 11]) -> u8 {
    name11.iter().fold(0u8, |s, &c| s.rotate_right(1).wrapping_add(c))
}

impl<R: BlockWrite> Fat<R> {
    /// 새 파일을 만든다: `path`의 마지막 조각이 이름, 앞부분은 **이미 있는 폴더**여야 한다. 같은 이름이 있으면 [`Error::Exists`].
    pub fn create_file(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.create(path, ATTR_ARCHIVE, Some(data))
    }

    /// 새 폴더를 만든다(`.`·`..` 항목 포함).
    pub fn create_dir(&mut self, path: &str) -> Result<(), Error> {
        self.create(path, ATTR_DIR, None)
    }

    /// 새 파일을 만들 수 있는지 본다 (FAT12 아님, 이름, 부모 폴더 있음, 같은 이름 없음). 부모 폴더를 돌려준다
    pub(crate) fn create_check(&mut self, path: &str) -> Result<Node, Error> {
        if self.kind == Kind::Fat12 {
            return Err(Error::Unsupported("FAT12 write"));
        }
        let (parent_path, leaf) = split_leaf(path);
        validate_name(leaf)?;
        let parent = self.lookup(parent_path)?;
        if !parent.is_dir {
            return Err(Error::WrongKind);
        }
        match self.lookup(path) {
            Ok(_) => Err(Error::Exists),
            Err(Error::NotFound) => Ok(parent),
            Err(e) => Err(e),
        }
    }

    /// 조각 저장의 마지막 걸음 (새 파일): 이미 쓴 새 사슬(`first`, `used` 클러스터, 크기 `size`)을 가리키는 폴더 항목을 만든다.
    /// 실패하면 새 사슬을 되돌린다
    pub(crate) fn create_finish(&mut self, path: &str, first: u32, size: u32, used: u32) -> Result<(), Error> {
        let parent = match self.create_check(path) {
            Ok(p) => p,
            Err(e) => {
                if first >= 2 {
                    let _ = self.free_chain(first);
                }
                return Err(e);
            }
        };
        let (_, leaf) = split_leaf(path);
        if let Err(e) = self.add_dir_entry(parent.cluster, leaf, ATTR_ARCHIVE, first, size) {
            // 장치 오류면 항목이 이미 써졌을 수 있다: 풀면 그 파일의 자리를 다음 파일이 같이 쓴다 → 새는 쪽을 고름 (`switch_entry` 와 같음)
            if first >= 2 && !matches!(e, Error::Io) {
                let _ = self.free_chain(first);
            }
            return Err(e);
        }
        self.fsinfo_adjust(Some(0), used);
        let _ = self.r.flush();
        Ok(())
    }

    fn create(&mut self, path: &str, attr: u8, data: Option<&[u8]>) -> Result<(), Error> {
        let parent = self.create_check(path)?;
        let (_, leaf) = split_leaf(path);
        // ① 내용(파일)이나 `.`·`..` 가 든 클러스터(폴더)를 새로 잡아 쓴다
        let (first, size, used) = match data {
            Some([]) => (0, 0, 0),
            Some(d) => {
                let (f, n) = self.write_new_chain(d)?;
                (f, d.len() as u32, n)
            }
            None => {
                let c = self.new_dir_cluster(parent.cluster)?;
                (c, 0, 1)
            }
        };
        // ②③ 폴더 항목 쓰기. 실패하면 방금 잡은 클러스터를 되돌린다(안 풀려도 구조는 정상).
        // 장치 오류(Io)면 항목이 이미 써졌을 수 있어 되돌리지 않는다 (`create_finish` 와 같음).
        if let Err(e) = self.add_dir_entry(parent.cluster, leaf, attr, first, size) {
            if first >= 2 && !matches!(e, Error::Io) {
                let _ = self.free_chain(first);
            }
            return Err(e);
        }
        self.fsinfo_adjust(Some(0), used);
        let _ = self.r.flush();
        Ok(())
    }

    /// 파일을 지운다(폴더는 못 지움). 순서: 짧은 항목에 지움 표시(**이 한 번에 파일이 사라짐**) → flush → 긴 이름 조각 지움 표시 → flush → 클러스터 풀기.
    /// 중간에 끊기면 짝 없는 긴 이름 조각이나 새어 나간 클러스터가 남을 뿐 구조는 정상이다.
    pub fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        self.remove_entry(path, false)
    }

    /// **빈** 폴더를 지운다(`.`·`..` 만 든 것). 든 것이 있으면 [`Error::NotEmpty`], 파일이면 `WrongKind`. 지우는 순서는 파일과 같다.
    pub fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        self.remove_entry(path, true)
    }

    fn remove_entry(&mut self, path: &str, want_dir: bool) -> Result<(), Error> {
        if self.kind == Kind::Fat12 {
            return Err(Error::Unsupported("FAT12 write"));
        }
        let (parent_path, leaf) = split_leaf(path);
        validate_name(leaf)?;
        let parent = self.lookup(parent_path)?;
        let node = self.lookup(path)?;
        if node.is_dir != want_dir {
            return Err(Error::WrongKind);
        }
        if want_dir {
            if node.cluster < 2 {
                return Err(Error::WrongKind); // 루트
            }
            let mut any = false;
            self.walk(node, &mut |_| {
                any = true;
                Flow::Stop
            })?;
            if any {
                return Err(Error::NotEmpty);
            }
        }
        let (tl, to) = node.entry.ok_or(Error::Corrupt("no directory entry location"))?;
        // 부모 폴더를 훑어, 짧은 항목 바로 앞의 긴 이름 조각들 위치를 모은다
        let mut hist: [(u64, u16, u8); 21] = [(0, 0, 0); 21];
        let mut hist_n = 0usize;
        let mut lfn: [(u64, u16); 21] = [(0, 0); 21];
        let mut lfn_n = 0usize;
        let mut short_sum = 0u8;
        self.walk_slots(parent.cluster, &mut |e, lba, off, after_end| {
            if !after_end && e[0] != 0xE5 && e[11] == 0x0F {
                if hist_n < hist.len() {
                    hist[hist_n] = (lba, off, e[13]);
                    hist_n += 1;
                }
                return Flow::Continue;
            }
            if lba == tl && off == to {
                short_sum = short_checksum(&<[u8; 11]>::try_from(&e[..11]).unwrap_or([0; 11]));
                for h in &hist[..hist_n] {
                    if h.2 == short_sum {
                        lfn[lfn_n] = (h.0, h.1);
                        lfn_n += 1;
                    }
                }
                return Flow::Stop;
            }
            hist_n = 0;
            Flow::Continue
        })?;
        let _ = short_sum;
        // ① 짧은 항목 지움 표시
        let mut sec = [0u8; 512];
        self.r.read(tl, &mut sec)?;
        sec[usize::from(to)] = 0xE5;
        self.r.write(tl, &sec)?;
        self.r.flush()?;
        // ② 긴 이름 조각 지움 표시(섹터별로)
        let mut i = 0;
        while i < lfn_n {
            let lba = lfn[i].0;
            self.r.read(lba, &mut sec)?;
            while i < lfn_n && lfn[i].0 == lba {
                sec[usize::from(lfn[i].1)] = 0xE5;
                i += 1;
            }
            self.r.write(lba, &sec)?;
        }
        self.r.flush()?;
        // ③ 클러스터 풀기 + FSInfo
        let freed = if node.cluster >= 2 { self.free_chain(node.cluster).ok() } else { Some(0) };
        self.fsinfo_adjust(freed, 0);
        let _ = self.r.flush();
        Ok(())
    }

    /// 폴더용 새 클러스터: 맨 앞 두 칸이 `.`(자기)·`..`(부모, 루트면 0), 나머지는 0. 쓰고 flush.
    fn new_dir_cluster(&mut self, parent_cluster: u32) -> Result<u32, Error> {
        let c = self.find_free(2)?;
        self.set_fat(c, self.eoc())?;
        let t = self.time;
        let mut sec = [0u8; 512];
        for s in 0..self.spc {
            sec.fill(0);
            if s == 0 {
                for (i, (nm, cl)) in [(b".          ", c), (b"..         ", if parent_cluster == self.root_cluster() { 0 } else { parent_cluster })].iter().enumerate() {
                    let e = &mut sec[i * 32..(i + 1) * 32];
                    e[..11].copy_from_slice(*nm);
                    e[11] = ATTR_DIR;
                    fill_times(e, t);
                    e[20..22].copy_from_slice(&((*cl >> 16) as u16).to_le_bytes());
                    e[26..28].copy_from_slice(&(*cl as u16).to_le_bytes());
                }
            }
            if let Err(e) = self.r.write(self.cluster_lba(c) + u64::from(s), &sec) {
                let _ = self.free_chain(c);
                return Err(e.into());
            }
        }
        self.r.flush()?;
        Ok(c)
    }

    /// 폴더 `dir`(첫 클러스터, 고정 루트는 0)에 항목을 하나 넣는다.
    fn add_dir_entry(&mut self, dir: u32, leaf: &str, attr: u8, first: u32, size: u32) -> Result<(), Error> {
        let (short, flags, lfn): ([u8; 11], u8, bool) = match fits_short(leaf) {
            Some((s, f)) => (s, f, false),
            None => (alias(leaf, 1), 0, true),
        };
        let units = leaf.encode_utf16().count();
        let n_lfn = if lfn { units.div_ceil(13) } else { 0 };
        let need = n_lfn + 1;

        // 폴더를 한 번 훑으며: 이미 쓰인 별칭 번호(~1..~ALIAS_MAX, 번호마다 1비트)·연속 빈 칸 찾기
        let mut used = [0u64; ALIAS_MAX as usize / 64 + 1];
        let mut same_short = false;
        let mut run: [(u64, u16); 21] = [(0, 0); 21];
        let mut run_n = 0usize;
        let mut found: Option<([(u64, u16); 21], usize)> = None;
        self.walk_slots(dir, &mut |e, lba, off, after_end| {
            let free = after_end || e[0] == 0xE5;
            if !free {
                if lfn {
                    if let Some(n) = alias_num(&e[..11]).filter(|&n| n <= ALIAS_MAX && alias(leaf, n)[..] == e[..11]) {
                        used[n as usize / 64] |= 1 << (n % 64);
                    }
                } else if short[..] == e[..11] {
                    same_short = true; // 같은 짧은 이름이 이미 있음
                }
                run_n = 0;
            } else if found.is_none() {
                run[run_n] = (lba, off);
                run_n += 1;
                if run_n == need {
                    found = Some((run, need));
                }
            }
            // 끝 표시 뒤는 전부 빈 칸이고 거기엔 겹칠 이름이 없으므로, 칸을 찾았으면 거기서 멈춘다
            if found.is_some() && after_end { Flow::Stop } else { Flow::Continue }
        })?;
        if same_short {
            return Err(Error::Exists);
        }
        let short = if lfn {
            let n = (1..=ALIAS_MAX).find(|&n| used[n as usize / 64] & (1 << (n % 64)) == 0).ok_or(Error::Exists)?;
            alias(leaf, n)
        } else {
            short
        };

        // 빈 칸이 모자라면 폴더 사슬에 새 클러스터를 이어 붙이고 다시
        let slots = match found {
            Some(s) => s,
            None => {
                let last = self.dir_last_cluster(dir)?.ok_or(Error::DirFull)?;
                let c = self.find_free(2)?;
                self.set_fat(c, self.eoc())?;
                let zero = [0u8; 512];
                for s in 0..self.spc {
                    self.r.write(self.cluster_lba(c) + u64::from(s), &zero)?;
                }
                self.r.flush()?;
                self.set_fat(last, c)?;
                self.r.flush()?;
                self.fsinfo_adjust(Some(0), 1); // 폴더가 한 클러스터 늘었다 — FSInfo 의 빈 클러스터 수 힌트가 어긋나지 않게
                // 새 클러스터의 칸 + 이전 끝의 연속 빈 칸을 합쳐 다시 찾는다(간단히 다시 훑음)
                return self.add_dir_entry_retry(dir, leaf, attr, first, size, short, flags, n_lfn, units);
            }
        };
        self.write_entries(slots.0, slots.1, leaf, short, flags, n_lfn, units, attr, first, size)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_dir_entry_retry(&mut self, dir: u32, leaf: &str, attr: u8, first: u32, size: u32, short: [u8; 11], flags: u8, n_lfn: usize, units: usize) -> Result<(), Error> {
        let need = n_lfn + 1;
        let mut run: [(u64, u16); 21] = [(0, 0); 21];
        let mut run_n = 0usize;
        let mut found: Option<([(u64, u16); 21], usize)> = None;
        self.walk_slots(dir, &mut |e, lba, off, after_end| {
            let free = after_end || e[0] == 0xE5;
            if !free {
                run_n = 0;
            } else if found.is_none() {
                run[run_n] = (lba, off);
                run_n += 1;
                if run_n == need {
                    found = Some((run, need));
                }
            }
            if found.is_some() { Flow::Stop } else { Flow::Continue }
        })?;
        let (slots, n) = found.ok_or(Error::DirFull)?;
        self.write_entries(slots, n, leaf, short, flags, n_lfn, units, attr, first, size)
    }

    /// 찾은 칸들(순서대로)에 긴 이름 조각들과 짧은 항목을 쓴다. 짧은 항목이 든 섹터를 마지막에.
    #[allow(clippy::too_many_arguments)]
    fn write_entries(&mut self, slots: [(u64, u16); 21], n: usize, leaf: &str, short: [u8; 11], flags: u8, n_lfn: usize, units: usize, attr: u8, first: u32, size: u32) -> Result<(), Error> {
        // 칸 i 에 들어갈 32바이트
        let mut u16s = [0xFFFFu16; 260];
        for (i, u) in leaf.encode_utf16().enumerate() {
            u16s[i] = u;
        }
        if units < u16s.len() {
            u16s[units] = 0;
        }
        let sum = short_checksum(&short);
        let t = self.time;
        let mk = |i: usize| -> [u8; 32] {
            let mut e = [0u8; 32];
            if i < n_lfn {
                // 긴 이름 조각: 맨 앞 칸이 가장 큰 번호(마지막 조각, 0x40 표시)
                let seq = n_lfn - i;
                e[0] = seq as u8 | if i == 0 { 0x40 } else { 0 };
                e[11] = 0x0F;
                e[13] = sum;
                const OFFS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
                for (k, &o) in OFFS.iter().enumerate() {
                    e[o..o + 2].copy_from_slice(&u16s[(seq - 1) * 13 + k].to_le_bytes());
                }
            } else {
                e[..11].copy_from_slice(&short);
                e[11] = attr;
                e[12] = flags;
                fill_times(&mut e, t);
                e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
                e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
                e[28..32].copy_from_slice(&size.to_le_bytes());
            }
            e
        };
        // 섹터별로 묶어 쓴다(칸은 앞에서 뒤로 — 짧은 항목은 마지막 칸이라 마지막 섹터)
        let mut i = 0;
        let mut sec = [0u8; 512];
        let mut first_group = true;
        while i < n {
            let lba = slots[i].0;
            if !first_group {
                self.r.flush()?; // 섹터 사이 순서를 장치 캐시가 못 바꾸게
            }
            first_group = false;
            self.r.read(lba, &mut sec)?;
            while i < n && slots[i].0 == lba {
                let o = usize::from(slots[i].1);
                sec[o..o + 32].copy_from_slice(&mk(i));
                i += 1;
            }
            self.r.write(lba, &sec)?;
        }
        self.r.flush()?;
        Ok(())
    }
}

fn fill_times(e: &mut [u8], t: FatTime) {
    let ts = stamp(t);
    let (d, tm) = (((ts >> 16) as u16).to_le_bytes(), (ts as u16).to_le_bytes());
    e[14..16].copy_from_slice(&tm); // 만든 시각
    e[16..18].copy_from_slice(&d); //  만든 날짜
    e[18..20].copy_from_slice(&d); //  마지막 접근 날짜
    e[22..24].copy_from_slice(&tm); // 고친 시각
    e[24..26].copy_from_slice(&d); //  고친 날짜
}

/// 경로를 (앞부분, 마지막 조각)으로.
pub(crate) fn split_leaf(path: &str) -> (&str, &str) {
    let p = path.trim_end_matches(['\\', '/']);
    match p.rfind(['\\', '/']) {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

pub(crate) fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty() || name == "." || name == ".." || name.encode_utf16().count() > 255 || name.chars().any(forbidden) || name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return Err(Error::InvalidName);
    }
    Ok(())
}

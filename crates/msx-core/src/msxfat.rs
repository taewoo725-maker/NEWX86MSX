// made in Kim.T.W. 수정일 : 2026-11-28
//! 메모리에 올린 MSX 디스크 이미지(.dsk, FAT12) 안의 파일 읽기·쓰기·지우기 (9.0.23 `kernel/msxfat.c`·`msxfat.h` 이식).
//!
//! 파일 관리자(디스크 파일 복사 창)가 쓴다. 플랫폼과 무관. BPB 가 없는 옛 MSX-DOS 1 디스크는 FAT 첫 바이트(매체 바이트)와
//! 이미지 크기로 형식을 정한다. 폴더(MSX-DOS 2)는 들어가 읽고 쓸 수 있고, 루트·폴더 항목이 모자라면 폴더는 클러스터를 늘린다.
//! 할당 없음(이미지는 부르는 쪽 버퍼).

use crate::dskimg::DSK_TABLE;

/// 한 폴더에서 훑을 항목 자리 수 (9.0.23 `MF_SLOTS`)
const MF_SLOTS: usize = 4096;

/// 오류 (9.0.23 `MF_E*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfError {
    /// 형식·인자가 맞지 않음(같은 이름 폴더가 있는 등)
    Bad,
    /// 빈 공간이 모자람
    NoSpace,
    /// 루트 폴더에 빈 칸이 없음(루트는 늘릴 수 없음)
    DirFull,
    /// FAT16 이상(이 모듈은 FAT12 만)
    Fat16,
}

/// 폴더 항목 하나 (9.0.23 `MfEntry`)
#[derive(Clone, Copy, Debug)]
pub struct MfEntry {
    /// "NAME.EXT" (표시·USB 이름, ASCII 밖은 '_')
    pub name: [u8; 13],
    pub name_len: u8,
    /// 디렉터리의 이름 그대로
    pub raw: [u8; 11],
    pub attr: u8,
    pub is_dir: bool,
    pub size: u32,
    pub clus: u16,
    pub date: u16,
    pub time: u16,
    /// 이미지 안 디렉터리 항목 위치(바이트)
    pub off: u32,
}

impl MfEntry {
    pub const fn zero() -> Self {
        Self { name: [0; 13], name_len: 0, raw: [0; 11], attr: 0, is_dir: false, size: 0, clus: 0, date: 0, time: 0, off: 0 }
    }
    /// 표시 이름
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).unwrap_or("?")
    }
}

/// 이미지 해석 결과 + 이미지 버퍼
pub struct MsxFat<'a> {
    pub img: &'a mut [u8],
    pub size: u32,
    spc: u32,
    nfats: u32,
    fatsz: u32,
    fat_off: u32,
    root_off: u32,
    root_ents: u32,
    data_off: u32,
    clusters: u32,
    pub media: u8,
}

fn r16(p: &[u8]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 8
}
fn w16(p: &mut [u8], v: u32) {
    p[0] = v as u8;
    p[1] = (v >> 8) as u8;
}

fn raw_to_name(r: &[u8], out: &mut [u8; 13]) -> usize {
    let mut k = 0;
    for (i, &c0) in r.iter().take(8).enumerate() {
        if c0 == b' ' {
            break;
        }
        let c = if i == 0 && c0 == 0x05 { 0xE5 } else { c0 };
        out[k] = if (0x20..0x7F).contains(&c) { c } else { b'_' };
        k += 1;
    }
    if r[8] != b' ' {
        out[k] = b'.';
        k += 1;
        for &c in &r[8..11] {
            if c == b' ' {
                break;
            }
            out[k] = if (0x20..0x7F).contains(&c) { c } else { b'_' };
            k += 1;
        }
    }
    k
}

impl<'a> MsxFat<'a> {
    /// 이미지 해석 (`mf_open`). `img` 앞 `size` 바이트가 이미지
    pub fn open(img: &'a mut [u8], size: u32) -> Result<Self, MfError> {
        if size < 512 * 8 || img.len() < size as usize {
            return Err(MfError::Bad);
        }
        let b = &img[..size as usize];
        let bps = r16(&b[0x0B..]);
        let spc0 = u32::from(b[0x0D]);
        let res = r16(&b[0x0E..]);
        let nf = u32::from(b[0x10]);
        let root = r16(&b[0x11..]);
        let tot0 = r16(&b[0x13..]);
        let fsz = r16(&b[0x16..]);
        let ok = bps == 512
            && spc0 != 0
            && spc0 & (spc0 - 1) == 0
            && spc0 <= 64
            && res >= 1
            && (1..=2).contains(&nf)
            && root != 0
            && root.is_multiple_of(16)
            && fsz != 0
            && fsz <= 12
            && tot0 != 0
            && tot0 * 512 <= size
            && b[0x15] >= 0xF0;
        let (media, spc, nfats, fatsz, fat_off, root_ents, tot) = if ok {
            (b[0x15], spc0, nf, fsz, res * 512, root, tot0)
        } else {
            // BPB 없음: 매체 바이트와 크기로
            let m = b[512];
            let mut k = None;
            for (i, d) in DSK_TABLE.iter().enumerate() {
                if d.media == m && u32::from(d.sectors) * 512 == size {
                    k = Some(i);
                }
            }
            let d = &DSK_TABLE[k.ok_or(MfError::Bad)?];
            (m, u32::from(d.spc), u32::from(d.nfats), u32::from(d.fat_secs), 512, u32::from(d.root_entries), u32::from(d.sectors))
        };
        let root_off = fat_off + nfats * fatsz * 512;
        let data_off = root_off + root_ents * 32;
        if data_off >= tot * 512 {
            return Err(MfError::Bad);
        }
        let mut clusters = (tot * 512 - data_off) / (spc * 512);
        if clusters >= 4085 {
            return Err(MfError::Fat16);
        }
        let maxc = (fatsz * 512 * 2) / 3; // FAT 가 담을 수 있는 수
        if clusters + 2 > maxc {
            clusters = maxc - 2;
        }
        Ok(Self { img, size, spc, nfats, fatsz, fat_off, root_off, root_ents, data_off, clusters, media })
    }

    fn fat_get(&self, n: u32) -> u32 {
        let o = (self.fat_off + n * 3 / 2) as usize;
        let v = r16(&self.img[o..]);
        if n & 1 != 0 { v >> 4 } else { v & 0xFFF }
    }

    fn fat_set(&mut self, n: u32, v: u32) {
        for k in 0..self.nfats {
            let o = (self.fat_off + k * self.fatsz * 512 + n * 3 / 2) as usize;
            if n & 1 != 0 {
                self.img[o] = (self.img[o] & 0x0F) | ((v << 4) as u8);
                self.img[o + 1] = (v >> 4) as u8;
            } else {
                self.img[o] = v as u8;
                self.img[o + 1] = (self.img[o + 1] & 0xF0) | ((v >> 8) & 0x0F) as u8;
            }
        }
    }

    fn clus_ok(&self, c: u32) -> bool {
        c >= 2 && c < self.clusters + 2
    }
    fn clus_off(&self, c: u32) -> u32 {
        self.data_off + (c - 2) * self.spc * 512
    }
    fn csize(&self) -> u32 {
        self.spc * 512
    }

    /// 남은 바이트 (`mf_free`)
    pub fn free(&self) -> u32 {
        let mut n = 0;
        for c in 2..self.clusters + 2 {
            if self.fat_get(c) == 0 {
                n += 1;
            }
        }
        n * self.csize()
    }

    /// 폴더 `dc`(0 = 루트)의 `i` 번째 항목 자리(바이트 위치). 끝이면 `None`
    fn slot(&self, dc: u32, i: usize) -> Option<u32> {
        if i >= MF_SLOTS {
            return None;
        }
        if dc == 0 {
            return ((i as u32) < self.root_ents).then(|| self.root_off + i as u32 * 32);
        }
        let per = self.csize() / 32;
        let mut skip = i as u32 / per;
        let mut c = dc;
        let mut guard = 0u32;
        loop {
            if !self.clus_ok(c) || guard >= self.clusters {
                return None;
            }
            if skip == 0 {
                return Some(self.clus_off(c) + (i as u32 % per) * 32);
            }
            skip -= 1;
            guard += 1;
            c = self.fat_get(c);
        }
    }

    fn slots(&self, dc: u32) -> impl Iterator<Item = u32> + '_ {
        (0..MF_SLOTS).map_while(move |i| self.slot(dc, i))
    }

    fn fill_entry(&self, off: u32) -> MfEntry {
        let d = &self.img[off as usize..off as usize + 32];
        let mut e = MfEntry::zero();
        e.raw.copy_from_slice(&d[..11]);
        e.name_len = raw_to_name(d, &mut e.name) as u8;
        e.attr = d[11];
        e.is_dir = d[11] & 0x10 != 0;
        e.time = r16(&d[22..]) as u16;
        e.date = r16(&d[24..]) as u16;
        e.clus = r16(&d[26..]) as u16;
        e.size = r16(&d[28..]) | r16(&d[30..]) << 16;
        e.off = off;
        e
    }

    /// 폴더 목록(`dclus` 0 = 루트). `out` 앞에 담고 항목 수 (`mf_list`)
    pub fn list(&self, dclus: u16, out: &mut [MfEntry]) -> usize {
        let mut n = 0;
        for off in self.slots(u32::from(dclus)) {
            if n >= out.len() {
                break;
            }
            let d = &self.img[off as usize..off as usize + 32];
            if d[0] == 0 {
                break;
            }
            if d[0] == 0xE5 || d[11] == 0x0F || d[11] & 0x08 != 0 || d[0] == b'.' {
                continue;
            }
            out[n] = self.fill_entry(off);
            n += 1;
        }
        n
    }

    /// 파일 읽기: 읽은 바이트 수 (`buf.len()` 까지) (`mf_read`)
    pub fn read(&self, e: &MfEntry, buf: &mut [u8]) -> usize {
        let mut left = (e.size as usize).min(buf.len());
        let mut got = 0usize;
        let mut c = u32::from(e.clus);
        let mut guard = 0u32;
        let cs = self.csize() as usize;
        while left > 0 && self.clus_ok(c) && guard < self.clusters {
            guard += 1;
            let k = left.min(cs);
            let o = self.clus_off(c) as usize;
            if o + k > self.size as usize {
                break;
            }
            buf[got..got + k].copy_from_slice(&self.img[o..o + k]);
            got += k;
            left -= k;
            c = self.fat_get(c);
        }
        got
    }

    fn chain_len(&self, mut c: u32) -> u32 {
        let mut n = 0;
        while self.clus_ok(c) && n < self.clusters {
            n += 1;
            c = self.fat_get(c);
        }
        n
    }

    fn chain_free(&mut self, mut c: u32) {
        let mut guard = 0;
        while self.clus_ok(c) && guard < self.clusters {
            guard += 1;
            let nx = self.fat_get(c);
            self.fat_set(c, 0);
            c = nx;
        }
    }

    fn alloc_one(&self, from: u32) -> u32 {
        let top = self.clusters + 2;
        for c in from.max(2)..top {
            if self.fat_get(c) == 0 {
                return c;
            }
        }
        for c in 2..from.min(top) {
            if self.fat_get(c) == 0 {
                return c;
            }
        }
        0
    }

    /// 폴더 `dc` 에서 빈 자리와 같은 이름(`raw`) 자리를 찾는다. 돌려주는 것 = (빈 자리 번호, 같은 이름 번호)
    fn find_slots(&self, dc: u32, raw: &[u8; 11]) -> Result<(Option<usize>, Option<usize>), MfError> {
        let mut slot = None;
        let mut old = None;
        for (i, off) in self.slots(dc).enumerate() {
            let d = &self.img[off as usize..off as usize + 32];
            if d[0] == 0 {
                if slot.is_none() {
                    slot = Some(i);
                }
                break;
            }
            if d[0] == 0xE5 {
                if slot.is_none() {
                    slot = Some(i);
                }
                continue;
            }
            if d[11] == 0x0F || d[11] & 0x08 != 0 {
                continue;
            }
            if d[..11] == raw[..] {
                if d[11] & 0x10 != 0 {
                    return Err(MfError::Bad); // 같은 이름 폴더면 안 됨
                }
                old = Some(i);
                break;
            }
        }
        Ok((slot, old))
    }

    /// 폴더 `dc` 를 한 클러스터 늘려 새 클러스터 앞 바이트 위치를 돌려준다
    fn grow_dir(&mut self, dc: u32) -> Result<u32, MfError> {
        let mut last = dc;
        let mut guard = 0;
        while self.clus_ok(self.fat_get(last)) && guard < self.clusters {
            guard += 1;
            last = self.fat_get(last);
        }
        let nc = self.alloc_one(2);
        if nc == 0 {
            return Err(MfError::NoSpace);
        }
        self.fat_set(last, nc);
        self.fat_set(nc, 0xFFF);
        let o = self.clus_off(nc) as usize;
        let cs = self.csize() as usize;
        self.img[o..o + cs].fill(0);
        Ok(o as u32)
    }

    /// 파일 쓰기(같은 이름이 있으면 바꿈). `raw` = 8+3 이름 (`mf_write`)
    pub fn write(&mut self, dc: u16, raw: &[u8; 11], data: &[u8], date: u16, time: u16) -> Result<(), MfError> {
        let dc = u32::from(dc);
        let (slot, old) = self.find_slots(dc, raw)?;
        let cs = self.csize();
        let len = data.len() as u32;
        let need = len.div_ceil(cs);
        let mut have = self.free() / cs;
        let old_off = old.and_then(|i| self.slot(dc, i));
        if let Some(o) = old_off {
            have += self.chain_len(r16(&self.img[o as usize + 26..]));
        }
        let grow = old.is_none() && slot.is_none();
        if grow && dc == 0 {
            return Err(MfError::DirFull);
        }
        if need + u32::from(grow) > have {
            return Err(MfError::NoSpace);
        }
        let off = if let Some(o) = old_off {
            let c = r16(&self.img[o as usize + 26..]);
            self.chain_free(c);
            o
        } else if let Some(i) = slot {
            self.slot(dc, i).ok_or(MfError::Bad)?
        } else {
            self.grow_dir(dc)?
        };
        // 클러스터 잡고 쓰기
        let mut first = 0u32;
        let mut prev = 0u32;
        let mut done = 0u32;
        let mut hint = 2u32;
        for _ in 0..need {
            let c = self.alloc_one(hint);
            if c == 0 {
                self.chain_free(first);
                return Err(MfError::NoSpace); // (앞에서 확인했으므로 일어나지 않음)
            }
            self.fat_set(c, 0xFFF);
            if prev != 0 {
                self.fat_set(prev, c);
            } else {
                first = c;
            }
            let k = (len - done).min(cs) as usize;
            let p = self.clus_off(c) as usize;
            self.img[p..p + k].copy_from_slice(&data[done as usize..done as usize + k]);
            self.img[p + k..p + cs as usize].fill(0);
            done += k as u32;
            prev = c;
            hint = c + 1;
        }
        let d = &mut self.img[off as usize..off as usize + 32];
        d.fill(0);
        d[..11].copy_from_slice(raw);
        if d[0] == 0xE5 {
            d[0] = 0x05;
        }
        d[11] = 0x20;
        w16(&mut d[22..], u32::from(time));
        w16(&mut d[24..], u32::from(date));
        w16(&mut d[26..], first);
        w16(&mut d[28..], len & 0xFFFF);
        w16(&mut d[30..], len >> 16);
        Ok(())
    }

    /// 폴더 만들기(같은 이름 폴더가 있으면 그것). 돌려주는 것 = 폴더 첫 클러스터 (`mf_mkdir`)
    pub fn mkdir(&mut self, dc: u16, raw: &[u8; 11], date: u16, time: u16) -> Result<u16, MfError> {
        let dcu = u32::from(dc);
        let mut slot = None;
        for (i, off) in self.slots(dcu).enumerate() {
            let d = &self.img[off as usize..off as usize + 32];
            if d[0] == 0 {
                if slot.is_none() {
                    slot = Some(i);
                }
                break;
            }
            if d[0] == 0xE5 {
                if slot.is_none() {
                    slot = Some(i);
                }
                continue;
            }
            if d[11] == 0x0F || d[11] & 0x08 != 0 {
                continue;
            }
            if d[..11] == raw[..] {
                if d[11] & 0x10 == 0 {
                    return Err(MfError::Bad); // 같은 이름 파일
                }
                return Ok(r16(&d[26..]) as u16);
            }
        }
        let grow = slot.is_none();
        if grow && dcu == 0 {
            return Err(MfError::DirFull);
        }
        if self.free() / self.csize() < 1 + u32::from(grow) {
            return Err(MfError::NoSpace);
        }
        let off = match slot {
            Some(i) => self.slot(dcu, i).ok_or(MfError::Bad)?,
            None => self.grow_dir(dcu)?,
        };
        let c = self.alloc_one(2);
        if c == 0 {
            return Err(MfError::NoSpace);
        }
        self.fat_set(c, 0xFFF);
        let p = self.clus_off(c) as usize;
        let cs = self.csize() as usize;
        self.img[p..p + cs].fill(0);
        for k in 0..2usize {
            // "." 과 ".."
            let e = &mut self.img[p + k * 32..p + k * 32 + 32];
            e[..11].fill(b' ');
            e[0] = b'.';
            if k == 1 {
                e[1] = b'.';
            }
            e[11] = 0x10;
            w16(&mut e[22..], u32::from(time));
            w16(&mut e[24..], u32::from(date));
            w16(&mut e[26..], if k == 1 { dcu } else { c });
        }
        let d = &mut self.img[off as usize..off as usize + 32];
        d.fill(0);
        d[..11].copy_from_slice(raw);
        if d[0] == 0xE5 {
            d[0] = 0x05;
        }
        d[11] = 0x10;
        w16(&mut d[22..], u32::from(time));
        w16(&mut d[24..], u32::from(date));
        w16(&mut d[26..], c);
        Ok(c as u16)
    }

    /// 파일 지우기(폴더는 비어 있을 때만) (`mf_delete`)
    pub fn delete(&mut self, e: &MfEntry) -> Result<(), MfError> {
        if e.off + 32 > self.size {
            return Err(MfError::Bad);
        }
        if e.is_dir {
            let mut tmp = [MfEntry::zero(); 1];
            if self.list(e.clus, &mut tmp) != 0 {
                return Err(MfError::Bad);
            }
        }
        self.chain_free(u32::from(e.clus));
        self.img[e.off as usize] = 0xE5;
        Ok(())
    }

    /// 이름 바꾸기(같은 폴더에 같은 이름이 있으면 오류). 폴더도 됨 (`mf_rename`)
    pub fn rename(&mut self, dc: u16, e: &MfEntry, raw: &[u8; 11]) -> Result<(), MfError> {
        if e.off + 32 > self.size {
            return Err(MfError::Bad);
        }
        for off in self.slots(u32::from(dc)) {
            let d = &self.img[off as usize..off as usize + 32];
            if d[0] == 0 {
                break;
            }
            if d[0] == 0xE5 || d[11] == 0x0F || d[11] & 0x08 != 0 || off == e.off {
                continue;
            }
            if d[..11] == raw[..] {
                return Err(MfError::Bad);
            }
        }
        let o = e.off as usize;
        self.img[o..o + 11].copy_from_slice(raw);
        if self.img[o] == 0xE5 {
            self.img[o] = 0x05;
        }
        Ok(())
    }
}


// made in Kim.T.W. 수정일 : 2026-12-22
//! 하드 디스크·플로피 이미지(섹터를 읽는 FAT12/16/32 볼륨) 안의 파일을 읽기 전용으로 찾고 임의 위치부터 읽기 (9.0.23 `kernel/hdfat.c`·`hdfat.h` 이식).
//! X86 Multimedia 영상이 MSX 디스크·하드 이미지의 MP4·MV 를 직접 읽을 때 쓴다([`crate::mmdisk`]). 플랫폼과 무관, 할당 없음.
//!
//! 섹터 읽는 길은 부를 때마다 [`SecRd`] 로 받는다(9.0.23 은 `HfRead` + `ctx` 를 구조체에 쥠). 그래서 열어 둔 볼륨·파일 상태([`ImgFat`])는
//! 읽는 길과 따로 오래 살 수 있다 — 영상은 프레임마다 조금씩 읽으므로, 클러스터 사슬 이정표([`HF_CK`])를 매번 처음부터 따라가지 않게 남겨 둔다.

/// 클러스터 사슬 이정표 수 (큰 파일 건너뛰기용)
pub const HF_CK: usize = 4096;
/// 이정표 간격 (클러스터 수)
pub const HF_CKSTEP: u32 = 256;
/// 폴더 하나에서 읽는 항목 수 상한 (FAT 규격의 폴더 최대). 손상된 이미지의 사슬이 자기를 가리키면 BPB 의 클러스터 수(수십억)만큼 돌던 것을 막음
pub const DIR_MAX_ENTS: u32 = 65536;
/// 끝·잘못된 클러스터 (9.0.23 `0xFFFFFFFF`)
const BAD: u32 = 0xFFFF_FFFF;

/// 섹터(512 바이트) 읽기. 성공하면 `true`
pub trait SecRd {
    fn rd(&mut self, lba: u32, b: &mut [u8; 512]) -> bool;
}

fn le16(p: &[u8]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 8
}

fn le32(p: &[u8]) -> u32 {
    le16(p) | le16(&p[2..]) << 16
}

/// BPB 가 있는 부트 섹터인가 (9.0.23 `is_bpb`)
fn is_bpb(b: &[u8; 512]) -> bool {
    if b[510] != 0x55 || b[511] != 0xAA {
        return false;
    }
    let bps = le16(&b[11..]);
    if bps != 512 || b[13] == 0 || (b[13] & (b[13] - 1)) != 0 || le16(&b[14..]) == 0 || b[16] == 0 {
        return false;
    }
    b[0] == 0xEB || b[0] == 0xE9
}

/// 파티션 표(MBR)의 `n` 번째(0부터) FAT 파티션 → (시작, 섹터 수). 표가 없고 0 번 섹터가 FAT 부트 섹터면 `n` = 0 은 볼륨 전체 `(0, 0)` (9.0.23 `hf_part`)
pub fn part(rd: &mut dyn SecRd, n: usize) -> Option<(u32, u32)> {
    let mut m = [0u8; 512];
    if !rd.rd(0, &mut m) {
        return None;
    }
    if is_bpb(&m) {
        return (n == 0).then_some((0, 0));
    }
    if m[510] != 0x55 || m[511] != 0xAA {
        return None;
    }
    let mut k = 0;
    for i in 0..4 {
        let p = &m[0x1BE + i * 16..0x1BE + i * 16 + 16];
        if !matches!(p[4], 0x01 | 0x04 | 0x06 | 0x0B | 0x0C | 0x0E | 0x14 | 0x16 | 0x1B | 0x1C | 0x1E) {
            continue;
        }
        let (st, ns) = (le32(&p[8..]), le32(&p[12..]));
        if st == 0 || ns == 0 {
            continue;
        }
        if k == n {
            return Some((st, ns));
        }
        k += 1;
    }
    None
}

/// 볼륨 해석 결과 (BPB)
#[derive(Clone, Copy, Debug, Default)]
struct Geo {
    spc: u32,
    /// 12 / 16 / 32 (0 = 열리지 않음)
    fat_bits: u32,
    fat_lba: u32,
    fat_secs: u32,
    root_lba: u32,
    root_ents: u32,
    data_lba: u32,
    clusters: u32,
    root_clus: u32,
}

impl Geo {
    /// 볼륨 해석 (9.0.23 `hf_open` 의 앞부분). `start` = 볼륨 시작 섹터(절대), `nsec` = 섹터 수(0 이면 BPB 의 값)
    fn parse(rd: &mut dyn SecRd, start: u32) -> Option<Geo> {
        let mut b = [0u8; 512];
        if !rd.rd(start, &mut b) || !is_bpb(&b) {
            return None;
        }
        let mut g = Geo { spc: u32::from(b[13]), ..Geo::default() };
        let (rsv, nfat, rootents) = (le16(&b[14..]), u32::from(b[16]), le16(&b[17..]));
        let tot = if le16(&b[19..]) != 0 { le16(&b[19..]) } else { le32(&b[32..]) };
        let fatsz = if le16(&b[22..]) != 0 { le16(&b[22..]) } else { le32(&b[36..]) };
        if fatsz == 0 || tot == 0 {
            return None;
        }
        let rootsecs = (rootents * 32).div_ceil(512);
        g.fat_lba = start.wrapping_add(rsv);
        g.fat_secs = fatsz;
        g.root_ents = rootents;
        g.root_lba = start.wrapping_add(rsv).wrapping_add(nfat.wrapping_mul(fatsz));
        g.data_lba = g.root_lba.wrapping_add(rootsecs);
        let meta = rsv.wrapping_add(nfat.wrapping_mul(fatsz)).wrapping_add(rootsecs);
        let dsec = tot.saturating_sub(meta);
        g.clusters = dsec / g.spc;
        // 9.0.23 8.0.114 마스터 결정: 막지 않고 FAT12/16/32 모두
        g.fat_bits = if g.clusters < 4085 {
            12
        } else if g.clusters < 65525 {
            16
        } else {
            32
        };
        if g.fat_bits == 32 {
            g.root_clus = le32(&b[36 + 8..]);
            g.root_ents = 0;
            if g.root_clus < 2 {
                return None;
            }
        } else if rootents == 0 {
            return None;
        }
        Some(g)
    }
}

/// 이미지가 FAT 볼륨(시작 `start`)으로 읽히는가 — 열어 두지 않고 BPB 만 봄 (9.0.23 `vhd_img_vol` 이 `hf_open` 으로 시험하던 것)
pub fn is_fat(rd: &mut dyn SecRd, start: u32) -> bool {
    Geo::parse(rd, start).is_some()
}

/// 열어 둔 볼륨 하나와 그 안에서 열어 둔 파일 하나 (9.0.23 `HdFat`)
#[derive(Clone, Debug)]
pub struct ImgFat {
    v: Vol,
    f_first: u32,
    f_size: u32,
    /// 마지막 읽은 사슬 위치
    cur_idx: u32,
    cur_clus: u32,
    /// `ck[i]` = 사슬 번호 `i * HF_CKSTEP` 의 클러스터 (0 = 아직 모름)
    ck: [u32; HF_CK],
}

/// 볼륨 해석 값과 FAT 섹터 한 칸 — 폴더를 걷는 데 필요한 것만 (작아서 스택에 둘 수 있음)
#[derive(Clone, Debug)]
struct Vol {
    g: Geo,
    fsec: [u8; 512],
    fsec_lba: u32,
}

impl Default for Vol {
    fn default() -> Self {
        Self { g: Geo::default(), fsec: [0; 512], fsec_lba: u32::MAX }
    }
}

/// 긴 이름 조각을 모은 자리 (UTF-16, 0 끝)
type Units = [u16; 261];

impl Default for ImgFat {
    fn default() -> Self {
        Self { v: Vol::default(), f_first: 0, f_size: 0, cur_idx: 0, cur_clus: 0, ck: [0; HF_CK] }
    }
}

impl ImgFat {
    /// 볼륨을 열음 (9.0.23 `hf_open`). 열리면 `true` — 실패하면 아무것도 안 열린 상태
    pub fn open(&mut self, rd: &mut dyn SecRd, start: u32) -> bool {
        *self = Self::default();
        match Geo::parse(rd, start) {
            Some(g) => {
                self.v.g = g;
                true
            }
            None => false,
        }
    }

    /// 볼륨이 열려 있는가
    pub fn is_open(&self) -> bool {
        self.v.g.fat_bits != 0
    }
}

impl Vol {

    /// FAT 항목 (클러스터 → 다음). 끝·잘못이면 [`BAD`]
    fn fat_next(&mut self, rd: &mut dyn SecRd, c: u32) -> u32 {
        let g = self.g;
        let off = match g.fat_bits {
            12 => c.wrapping_add(c / 2),
            16 => c.wrapping_mul(2),
            _ => c.wrapping_mul(4),
        };
        let (lba, o) = (g.fat_lba.wrapping_add(off / 512), (off % 512) as usize);
        if lba >= g.fat_lba.wrapping_add(g.fat_secs) {
            return BAD;
        }
        if self.fsec_lba != lba {
            let mut t = [0u8; 512];
            if !rd.rd(lba, &mut t) {
                return BAD;
            }
            self.fsec = t;
            self.fsec_lba = lba;
        }
        match g.fat_bits {
            12 => {
                let lo = u32::from(self.fsec[o]);
                let hi = if o == 511 {
                    let mut t = [0u8; 512];
                    if !rd.rd(lba.wrapping_add(1), &mut t) {
                        return BAD;
                    }
                    u32::from(t[0])
                } else {
                    u32::from(self.fsec[o + 1])
                };
                let v = lo | hi << 8;
                let v = if c & 1 != 0 { v >> 4 } else { v & 0xFFF };
                if (2..0xFF8).contains(&v) { v } else { BAD }
            }
            16 => {
                let v = le16(&self.fsec[o..]);
                if (2..0xFFF8).contains(&v) { v } else { BAD }
            }
            _ => {
                let v = le32(&self.fsec[o..]) & 0x0FFF_FFFF;
                if (2..0x0FFF_FFF8).contains(&v) { v } else { BAD }
            }
        }
    }

    fn clus_lba(&self, c: u32) -> u32 {
        self.g.data_lba.wrapping_add(c.wrapping_sub(2).wrapping_mul(self.g.spc))
    }

    /// 폴더 항목의 첫 클러스터
    fn first_clus(&self, ent: &[u8; 32]) -> u32 {
        le16(&ent[26..]) | if self.g.fat_bits == 32 { le16(&ent[20..]) << 16 } else { 0 }
    }

    /// 폴더(`dclus`: 0 = 고정 루트, 아니면 클러스터 사슬)에서 이름 `nm` 을 찾음 (짧은 이름·긴 이름, 대소문자 무시). 찾으면 항목 32 바이트.
    /// `long` 을 주면 그 항목의 긴 이름을 담음 (없거나 검사합이 짧은 이름과 안 맞는 남은 조각이면 빈 것)
    fn dir_find(&mut self, rd: &mut dyn SecRd, dclus: u32, nm: &[u8], long: Option<&mut Units>) -> Option<[u8; 32]> {
        if nm.len() > 255 {
            return None;
        }
        let g = self.g;
        let mut lfn: Units = [0; 261];
        let mut lfn_ok = false;
        let mut lfn_sum = 0u8;
        let fixed = dclus == 0 && g.fat_bits != 32;
        let mut clus = if dclus == 0 && g.fat_bits == 32 { g.root_clus } else { dclus };
        let mut cnt = 0u32;
        let mut secs = 0u32;
        loop {
            let (lba, nsec_in) = if fixed {
                (g.root_lba, (g.root_ents * 32).div_ceil(512))
            } else {
                if clus < 2 || clus >= g.clusters.wrapping_add(2) {
                    return None;
                }
                (self.clus_lba(clus), g.spc)
            };
            for s in 0..nsec_in {
                if secs >= DIR_MAX_ENTS / 16 {
                    return None;
                }
                secs += 1;
                let mut b = [0u8; 512];
                if !rd.rd(lba.wrapping_add(s), &mut b) {
                    return None;
                }
                for i in 0..16 {
                    let e = &b[i * 32..i * 32 + 32];
                    if e[0] == 0 {
                        return None;
                    }
                    if e[0] == 0xE5 {
                        lfn_ok = false;
                        continue;
                    }
                    if e[11] == 0x0F {
                        // 긴 이름 조각
                        let seq = usize::from(e[0] & 0x1F);
                        if !(1..=20).contains(&seq) {
                            lfn_ok = false;
                            continue;
                        }
                        if e[0] & 0x40 != 0 {
                            lfn = [0; 261];
                            lfn_ok = true;
                            lfn_sum = e[13];
                        }
                        if !lfn_ok {
                            continue;
                        }
                        const POS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
                        for (k, &p) in POS.iter().enumerate() {
                            let idx = (seq - 1) * 13 + k;
                            if idx >= 255 {
                                break;
                            }
                            let u = le16(&e[p..]);
                            if u == 0 || u == 0xFFFF {
                                lfn[idx] = 0;
                                break;
                            }
                            lfn[idx] = u as u16;
                        }
                        continue;
                    }
                    if e[11] & 0x08 != 0 {
                        lfn_ok = false; // 볼륨 이름
                        continue;
                    }
                    let mut sn = [0u8; 16];
                    let sl = sfn_text(e, &mut sn);
                    let hit = ieq(&sn[..sl], nm) || (lfn_ok && lfn[0] != 0 && ieq_long(&lfn, nm));
                    let had = core::mem::replace(&mut lfn_ok, false);
                    if hit {
                        let mut o = [0u8; 32];
                        o.copy_from_slice(e);
                        if let Some(l) = long {
                            let sum = e[..11].iter().fold(0u8, |s, &c| s.rotate_right(1).wrapping_add(c));
                            *l = if had && sum == lfn_sum { lfn } else { [0; 261] };
                        }
                        return Some(o);
                    }
                }
            }
            if fixed {
                return None;
            }
            clus = self.fat_next(rd, clus);
            cnt += 1;
            if clus == BAD || cnt > g.clusters {
                return None;
            }
        }
    }

}

impl ImgFat {
    /// "DIR\NAME.EXT" (드라이브 글자는 부르는 쪽이 이미 뗌) → 파일을 열어 둠. 찾으면 크기(0 바이트 파일은 못 찾은 것으로 침 — 9.0.23 `hf_find`)
    pub fn find(&mut self, rd: &mut dyn SecRd, path: &[u8]) -> Option<u32> {
        self.f_first = 0;
        self.f_size = 0;
        self.cur_idx = 0;
        self.cur_clus = 0;
        self.ck = [0; HF_CK];
        let mut dclus = 0u32;
        let mut path = path;
        while let [b'\\' | b'/', rest @ ..] = path {
            path = rest;
        }
        loop {
            let n = path.iter().position(|&c| c == b'\\' || c == b'/' || c == 0).unwrap_or(path.len());
            if n == 0 {
                return None;
            }
            let ent = self.v.dir_find(rd, dclus, &path[..n], None)?;
            let clus = self.v.first_clus(&ent);
            if n == path.len() || path[n] == 0 {
                if ent[11] & 0x10 != 0 {
                    return None; // 폴더
                }
                self.f_first = clus;
                self.f_size = le32(&ent[28..]);
                self.cur_clus = clus;
                self.cur_idx = 0;
                if clus >= 2 {
                    self.ck[0] = clus;
                }
                return (self.f_size != 0).then_some(self.f_size);
            }
            if ent[11] & 0x10 == 0 {
                return None;
            }
            dclus = clus;
            path = &path[n + 1..];
        }
    }

    /// 사슬 번호 `idx` 의 클러스터. 실패 0
    fn chain_at(&mut self, rd: &mut dyn SecRd, idx: u32) -> u32 {
        let mut k = ((idx / HF_CKSTEP) as usize).min(HF_CK - 1);
        let (mut i, mut c);
        if idx >= self.cur_idx && self.cur_clus >= 2 && (self.cur_idx / HF_CKSTEP == k as u32 || self.ck[k] == 0) {
            i = self.cur_idx;
            c = self.cur_clus;
        } else {
            while k > 0 && self.ck[k] == 0 {
                k -= 1;
            }
            i = k as u32 * HF_CKSTEP;
            c = self.ck[k];
            if idx >= self.cur_idx && self.cur_clus >= 2 && self.cur_idx > i {
                i = self.cur_idx;
                c = self.cur_clus;
            }
        }
        if c < 2 {
            return 0;
        }
        while i < idx {
            c = self.v.fat_next(rd, c);
            if c == BAD {
                return 0;
            }
            i += 1;
            if i % HF_CKSTEP == 0 && ((i / HF_CKSTEP) as usize) < HF_CK {
                self.ck[(i / HF_CKSTEP) as usize] = c;
            }
        }
        self.cur_idx = idx;
        self.cur_clus = c;
        c
    }

    /// 열어 둔 파일의 `off` 부터 `buf.len()` 바이트 읽기 (9.0.23 `hf_read`). 열린 파일이 없거나 끝을 넘으면 `false`
    pub fn read(&mut self, rd: &mut dyn SecRd, off: u32, buf: &mut [u8]) -> bool {
        if self.f_first == 0 || u64::from(off) + buf.len() as u64 > u64::from(self.f_size) {
            return false;
        }
        let csz = self.v.g.spc * 512;
        let (mut off, mut buf) = (off, buf);
        while !buf.is_empty() {
            let (idx, inn) = (off / csz, off % csz);
            let c = self.chain_at(rd, idx);
            if c == 0 {
                return false;
            }
            let (sec, so) = (inn / 512, (inn % 512) as usize);
            let lba = self.v.clus_lba(c).wrapping_add(sec);
            if so == 0 && buf.len() >= 512 {
                // 섹터 전체는 바로 buf 로
                let (head, tail) = buf.split_at_mut(512);
                let Ok(h) = <&mut [u8; 512]>::try_from(head) else { return false };
                if !rd.rd(lba, h) {
                    return false;
                }
                buf = tail;
                off += 512;
                continue;
            }
            let mut t = [0u8; 512];
            if !rd.rd(lba, &mut t) {
                return false;
            }
            let n = (512 - so).min(buf.len());
            let (head, tail) = buf.split_at_mut(n);
            head.copy_from_slice(&t[so..so + n]);
            buf = tail;
            off += n as u32;
        }
        true
    }
}

/// 볼륨(시작 `start`) 안 "DIR\NAME.EXT" (파일·폴더, 드라이브 글자는 뗀 것)의 **긴 이름**을 UTF-8 로 `out` 에. 돌려줌: 쓴 길이(0 = 긴 이름이 따로 없음), 못 찾거나 볼륨이 아니면 `None`.
/// 열어 둔 볼륨·파일([`ImgFat`])은 건드리지 않음 (영상이 읽는 중이어도 됨)
pub fn long_name(rd: &mut dyn SecRd, start: u32, path: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut v = Vol { g: Geo::parse(rd, start)?, ..Vol::default() };
    let mut long: Units = [0; 261];
    let (mut dclus, mut found) = (0u32, false);
    let mut parts = path.split(|&c| c == b'\\' || c == b'/').filter(|p| !p.is_empty()).peekable();
    while let Some(part) = parts.next() {
        let ent = v.dir_find(rd, dclus, part, Some(&mut long))?;
        if parts.peek().is_some() {
            if ent[11] & 0x10 == 0 {
                return None;
            }
            dclus = v.first_clus(&ent);
        }
        found = true;
    }
    if !found {
        return None;
    }
    let mut n = 0;
    for c in char::decode_utf16(long.iter().copied().take_while(|&u| u != 0)) {
        let c = c.unwrap_or('?');
        let Some(dst) = out.get_mut(n..n + c.len_utf8()) else { break };
        c.encode_utf8(dst);
        n += c.len_utf8();
    }
    Some(n)
}

/// 8+3 → "NAME.EXT" (`o` 에 쓰고 길이를 돌려줌)
fn sfn_text(e: &[u8], o: &mut [u8; 16]) -> usize {
    let mut n = 0;
    for &c in e[..8].iter().take_while(|&&c| c != b' ') {
        o[n] = c;
        n += 1;
    }
    if e[8] != b' ' {
        o[n] = b'.';
        n += 1;
        for &c in e[8..11].iter().take_while(|&&c| c != b' ') {
            o[n] = c;
            n += 1;
        }
    }
    n
}

/// 긴 이름 조각(UTF-16, 0 끝)과 DOS 이름 조각이 같은가 — ASCII 밖의 글자는 `?` 로 쳐서 비교
fn ieq_long(long: &Units, nm: &[u8]) -> bool {
    let a = long.iter().take_while(|&&u| u != 0).map(|&u| if u < 128 { u as u8 } else { b'?' });
    a.clone().count() == nm.len() && a.zip(nm).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// 대소문자 무시(ASCII) 같음
fn ieq(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}


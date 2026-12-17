// made in Kim.T.W. 수정일 : 2026-11-28
//! 빈 디스크·하드 디스크 이미지 만들기 (9.0.23 `kernel/dskimg.c`·`dskimg.h` 이식 — 플랫폼과 무관).
//!
//! 디스크(.dsk): MSX-DOS 가 쓰는 FAT12 형식 9가지(매체 바이트 F0·F8~FF), 부트 섹터 + 빈 FAT + 빈 루트.
//! 하드 디스크(IDE·SCSI 용): MBR + 파티션을 포맷한 앞부분(prefix)만 만들고 나머지는 0 으로 채우면 된다.
//! 부르는 쪽이 큰 영 구간을 USB 에 어떻게 쓸지(확장 쓰기) 정한다 — 이 모듈은 바이트만 만든다.

/// 디스크 형식 하나 (9.0.23 `DskFormat`)
#[derive(Clone, Copy, Debug)]
pub struct DskFormat {
    pub name: &'static str,
    pub media: u8,
    pub sectors: u16,
    pub spt: u16,
    pub heads: u16,
    pub tracks: u16,
    pub spc: u8,
    pub fat_secs: u8,
    pub nfats: u8,
    pub root_entries: u16,
}

pub const DSK_FORMATS: usize = 9;

#[allow(clippy::too_many_arguments)]
const fn f(name: &'static str, media: u8, sectors: u16, spt: u16, heads: u16, tracks: u16, spc: u8, fat_secs: u8, nfats: u8, root_entries: u16) -> DskFormat {
    DskFormat { name, media, sectors, spt, heads, tracks, spc, fat_secs, nfats, root_entries }
}

/// MSX-DOS 1·2 가 아는 매체 (Disk BASIC FORMAT 과 같은 BPB). 순서는 9.0.23 과 같음
pub const DSK_TABLE: [DskFormat; DSK_FORMATS] = [
    f("3.5\" 2DD 720 KB  (2-side 80 trk 9 sec, F9)", 0xF9, 1440, 9, 2, 80, 2, 3, 2, 112),
    f("3.5\" 1DD 360 KB  (1-side 80 trk 9 sec, F8)", 0xF8, 720, 9, 1, 80, 2, 2, 2, 112),
    f("3.5\" 2DD 640 KB  (2-side 80 trk 8 sec, FB)", 0xFB, 1280, 8, 2, 80, 2, 2, 2, 112),
    f("3.5\" 1DD 320 KB  (1-side 80 trk 8 sec, FA)", 0xFA, 640, 8, 1, 80, 2, 1, 2, 112),
    f("5.25\" 2D 360 KB  (2-side 40 trk 9 sec, FD)", 0xFD, 720, 9, 2, 40, 2, 2, 2, 112),
    f("5.25\" 2D 320 KB  (2-side 40 trk 8 sec, FF)", 0xFF, 640, 8, 2, 40, 2, 1, 2, 112),
    f("5.25\" 1D 180 KB  (1-side 40 trk 9 sec, FC)", 0xFC, 360, 9, 1, 40, 1, 2, 2, 64),
    f("5.25\" 1D 160 KB  (1-side 40 trk 8 sec, FE)", 0xFE, 320, 8, 1, 40, 1, 1, 2, 64),
    f("3.5\" 2HD 1.44 MB (2-side 80 trk 18 sec, F0)", 0xF0, 2880, 18, 2, 80, 1, 9, 2, 224),
];

/// 하드 디스크 종류 (9.0.23 `HDI_*`)
pub const HDI_NEXTOR_FAT16: u8 = 0;
pub const HDI_DOS2_FAT12: u8 = 1;
pub const HDI_BLANK: u8 = 2;
pub const HDI_KINDS: u8 = 3;

/// 하드 디스크 크기 목록 (MB)
pub const HD_SIZES: usize = 11;
pub const HD_SIZES_MB: [u16; HD_SIZES] = [4, 16, 32, 64, 128, 256, 512, 1024, 2047, 4095, 6144];
/// MBR 주 파티션 4개까지 (확장 파티션은 쓰지 않음)
pub const HD_MAX_PARTS: u32 = 4;
/// 기본 개수 × 크기 한도 (MB) — FAT32 USB 는 파일 하나가 4 GiB 미만
pub const HD_TOTAL_LIMIT_DEFAULT: u32 = 4095;
const DOS2_BOOT_MB: u32 = 32;

fn w16(p: &mut [u8], v: u32) {
    p[0] = v as u8;
    p[1] = (v >> 8) as u8;
}
fn w32(p: &mut [u8], v: u32) {
    w16(p, v);
    w16(&mut p[2..], v >> 16);
}

fn put_label(p: &mut [u8], label: &str, def: &str) {
    let s = if label.is_empty() { def } else { label };
    let mut it = s.bytes();
    for slot in p.iter_mut().take(11) {
        let c = it.next().unwrap_or(b' ');
        *slot = c.to_ascii_uppercase();
    }
}

/// 루트 디렉터리 첫 항목 = 볼륨 이름
fn put_volume_entry(root: &mut [u8], label: &str) {
    if label.is_empty() {
        return;
    }
    put_label(root, label, "");
    root[11] = 0x08;
    w16(&mut root[22..], 0);
    w16(&mut root[24..], ((2026 - 1980) << 9) | (1 << 5) | 1);
}

/// 디스크 이미지 전체를 `out` 에 만든다(크기 = 섹터 수 × 512). 바이트 수(0 = 형식 번호가 틀림·`out` 이 모자람)
pub fn dsk_build(fmt: usize, out: &mut [u8], label: &str) -> usize {
    let Some(f) = DSK_TABLE.get(fmt) else { return 0 };
    let size = usize::from(f.sectors) * 512;
    if out.len() < size {
        return 0;
    }
    out[..size].fill(0);
    let b = &mut out[..size];
    b[0] = 0xEB;
    b[1] = 0xFE;
    b[2] = 0x90;
    b[3..11].copy_from_slice(b"X86MSX  ");
    w16(&mut b[0x0B..], 512);
    b[0x0D] = f.spc;
    w16(&mut b[0x0E..], 1);
    b[0x10] = f.nfats;
    w16(&mut b[0x11..], u32::from(f.root_entries));
    w16(&mut b[0x13..], u32::from(f.sectors));
    b[0x15] = f.media;
    w16(&mut b[0x16..], u32::from(f.fat_secs));
    w16(&mut b[0x18..], u32::from(f.spt));
    w16(&mut b[0x1A..], u32::from(f.heads));
    w16(&mut b[0x1C..], 0);
    b[0x1E] = 0xC9; // 부트 코드: 시스템 없음 → Disk BASIC
    b[510] = 0x55;
    b[511] = 0xAA;
    for k in 0..usize::from(f.nfats) {
        let o = (1 + k * usize::from(f.fat_secs)) * 512;
        b[o] = f.media;
        b[o + 1] = 0xFF;
        b[o + 2] = 0xFF;
    }
    let root = (1 + usize::from(f.nfats) * usize::from(f.fat_secs)) * 512;
    put_volume_entry(&mut b[root..], label);
    size
}

/// 디렉토리 삽입용 부트 코드 (9.0.23 `dsk_boot_dos1` — MSXDOS.SYS 가 있으면 MSX-DOS 로 부팅, 없으면 Disk BASIC)
pub fn dsk_boot_dos1(out: &mut [u8]) {
    const CODE: [u8; 71] = [
        0xD0, 0xED, 0x73, 0x57, 0xC0, 0x36, 0x52, 0x23, 0x36, 0xC0, 0x31, 0x1F, 0xF5, 0x11, 0x59, 0xC0, 0x0E, 0x0F, 0xCD, 0x7D, 0xF3, 0x3C, 0x28, 0x1C, 0x11, 0x00, 0x01, 0x0E, 0x1A, 0xCD, 0x7D, 0xF3, 0x21,
        0x01, 0x00, 0x22, 0x67, 0xC0, 0x21, 0x00, 0x3F, 0x11, 0x59, 0xC0, 0x0E, 0x27, 0xCD, 0x7D, 0xF3, 0xC3, 0x00, 0x01, 0xED, 0x7B, 0x57, 0xC0, 0xC9, 0x00, 0x00, 0x00, b'M', b'S', b'X', b'D', b'O', b'S',
        b' ', b' ', b'S', b'Y', b'S',
    ];
    if out.len() < 0x200 {
        return;
    }
    out[0x1E..0x1FE].fill(0);
    out[0x1E..0x1E + CODE.len()].copy_from_slice(&CODE);
}

/// 이 종류에서 쓸 수 있는 크기(MB)인가
pub fn hd_size_ok(kind: u8, mb: u32) -> bool {
    match kind {
        HDI_DOS2_FAT12 => (4..=32).contains(&mb),
        HDI_NEXTOR_FAT16 => (16..=4095).contains(&mb),
        HDI_BLANK => (4..=6144).contains(&mb),
        _ => (4..=2047).contains(&mb),
    }
}

/// 파티션 하나의 부트 섹터·FAT·루트를 `out` 맨 앞에 만든다. `start` = 이 파티션의 LBA, `part` = 섹터 수. 쓴 바이트 수(0 = 못 만듦)
fn part_build(fat16: bool, start: u32, part: u32, out: &mut [u8], label: &str) -> usize {
    let root: u32 = 512;
    let rootsec = root * 32 / 512;
    let mut spc: u32 = 1;
    let mut clusters;
    let mut fatsz;
    loop {
        let c = part / spc;
        fatsz = if fat16 { (c * 2 + 4).div_ceil(512) } else { ((c * 3).div_ceil(2) + 3).div_ceil(512) };
        clusters = (part.wrapping_sub(1 + 2 * fatsz + rootsec)) / spc;
        let fits = if fat16 { clusters < 65525 } else { clusters < 4085 };
        if fits {
            break;
        }
        spc <<= 1;
        if spc > 128 {
            break;
        }
    }
    if spc > 128 || (fat16 && clusters < 4085) {
        return 0;
    }
    // 실제 클러스터 수에 딱 맞게 (vfat.c 와 같음; Nextor 가 큰 FAT 를 거절)
    fatsz = if fat16 { ((clusters + 2) * 2).div_ceil(512) } else { ((clusters + 2) * 3 / 2 + 1).div_ceil(512) };
    if !fat16 && spc > 64 {
        return 0;
    }
    let need = ((1 + 2 * fatsz + rootsec) * 512) as usize;
    if need > out.len() {
        return 0;
    }
    out[..need].fill(0);
    let b = &mut out[..need];
    b[0] = 0xEB;
    b[1] = if fat16 { 0x3C } else { 0xFE };
    b[2] = 0x90;
    b[3..11].copy_from_slice(if fat16 { b"NEXTOR20" } else { b"MSXDOS20" });
    w16(&mut b[0x0B..], 512);
    b[0x0D] = spc as u8;
    w16(&mut b[0x0E..], 1);
    b[0x10] = 2;
    w16(&mut b[0x11..], root);
    if part < 65536 {
        w16(&mut b[0x13..], part);
    } else {
        w32(&mut b[0x20..], part);
    }
    b[0x15] = 0xF8;
    w16(&mut b[0x16..], fatsz);
    w16(&mut b[0x18..], 32);
    w16(&mut b[0x1A..], 16);
    if fat16 {
        // Nextor: PC 와 같은 확장 BPB
        w32(&mut b[0x1C..], start);
        b[0x24] = 0x80;
        b[0x26] = 0x29;
        w32(&mut b[0x27..], 0x5838_4D53);
        put_label(&mut b[0x2B..], label, "NO NAME");
        b[0x36..0x3E].copy_from_slice(b"FAT16   ");
    } else {
        // MSX-DOS2 부트 섹터 — 커널이 C01E 를 부르므로 1Eh 에 코드(JR 3Eh)
        w16(&mut b[0x1C..], start);
        b[0x1E] = 0x18;
        b[0x1F] = 0x1E;
        b[0x20..0x26].copy_from_slice(b"VOL_ID");
        b[0x26] = 0x00;
        w32(&mut b[0x27..], 0x5838_4D53);
    }
    b[0x3E] = 0xC9;
    b[510] = 0x55;
    b[511] = 0xAA;
    for k in 0..2usize {
        let o = (1 + k * fatsz as usize) * 512;
        b[o] = 0xF8;
        b[o + 1] = 0xFF;
        b[o + 2] = 0xFF;
        if fat16 {
            b[o + 3] = 0xFF;
        }
    }
    put_volume_entry(&mut b[(1 + 2 * fatsz as usize) * 512..], label);
    need
}

/// MBR 파티션 항목 하나
fn mbr_entry(e: &mut [u8], fat16: bool, start: u32, part: u32, active: bool) {
    e[0] = if active { 0x80 } else { 0x00 };
    e[1] = 0xFE;
    e[2] = 0xFF;
    e[3] = 0xFF;
    e[4] = if fat16 { if part >= 65536 { 0x06 } else { 0x04 } } else { 0x01 };
    e[5] = 0xFE;
    e[6] = 0xFF;
    e[7] = 0xFF;
    w32(&mut e[8..], start);
    w32(&mut e[12..], part);
}

/// 하드 디스크 이미지 앞부분(MBR, 부트 섹터, FAT, 루트)을 `out` 에. 나머지는 모두 0 이면 된다.
/// `total` = 이미지 전체 섹터 수. 앞부분 바이트 수(0 = 이 크기는 못 만듦)
pub fn hd_build_prefix(kind: u8, total: u32, out: &mut [u8], label: &str) -> usize {
    if kind == HDI_BLANK {
        if out.len() < 512 {
            return 0;
        }
        out[..512].fill(0); // MBR 자리도 비움 → MSX 에서 FDISK
        return 512;
    }
    let fat16 = kind == HDI_NEXTOR_FAT16;
    let start = 1u32;
    let part = total.wrapping_sub(start);
    if out.len() < 512 {
        return 0;
    }
    let (head, rest) = out.split_at_mut(512);
    let n = part_build(fat16, start, part, rest, label);
    if n == 0 {
        return 0;
    }
    head.fill(0);
    mbr_entry(&mut head[446..], fat16, start, part, false);
    head[510] = 0x55;
    head[511] = 0xAA;
    512 + n
}

/// MSX-DOS 방식 파티션 크기 계산용: FAT16 파티션 하나의 크기(MB)
pub fn hd_dos2_each_mb(nparts: u32, fat16_total_mb: u32) -> u32 {
    if nparts > 1 { fat16_total_mb / (nparts - 1) } else { 0 }
}

/// 이미지 전체 크기(MB)
pub fn hd_total_mb(kind: u8, nparts: u32, part_mb: u32) -> u64 {
    if kind == HDI_DOS2_FAT12 && nparts > 1 {
        u64::from(DOS2_BOOT_MB) + u64::from(hd_dos2_each_mb(nparts, part_mb)) * u64::from(nparts - 1)
    } else {
        u64::from(nparts) * u64::from(part_mb)
    }
}

/// 파티션 개수·크기 조합이 맞는가. `limit` = 개수 × 크기 한도(MB, 기본 [`HD_TOTAL_LIMIT_DEFAULT`])
pub fn hd_parts_ok(kind: u8, nparts: u32, part_mb: u32, limit: u32) -> bool {
    if !(1..=HD_MAX_PARTS).contains(&nparts) {
        return false;
    }
    if kind == HDI_DOS2_FAT12 && nparts > 1 {
        let q = hd_dos2_each_mb(nparts, part_mb);
        return (16..=2047).contains(&q) && hd_total_mb(kind, nparts, part_mb) <= u64::from(limit);
    }
    if !hd_size_ok(kind, part_mb) {
        return false;
    }
    if nparts > 1 && kind != HDI_NEXTOR_FAT16 {
        return false;
    }
    u64::from(nparts) * u64::from(part_mb) <= u64::from(limit)
}

/// 파티션 하나의 앞부분을 만든다. idx 0 = MBR + 첫 파티션 앞부분(이미지 맨 앞), idx 1.. = 그 파티션 앞부분(이미지 안 `at_sector` 에 써야 함).
/// 돌려주는 것 = (쓴 바이트 수, 이미지 안 섹터). 0 바이트 = 못 만듦
pub fn hd_build_part(kind: u8, nparts: u32, idx: u32, part_mb: u32, limit: u32, out: &mut [u8], label: &str) -> (usize, u32) {
    if !hd_parts_ok(kind, nparts, part_mb, limit) || idx >= nparts {
        return (0, 0);
    }
    let fat16 = kind == HDI_NEXTOR_FAT16;
    let p = part_mb * 2048;
    // 파티션이 여럿이면 이름 끝에 번호
    let mut lb = [0u8; 12];
    let mut l = 0usize;
    for &c in label.as_bytes().iter().take(10) {
        lb[l] = c;
        l += 1;
    }
    if nparts > 1 {
        lb[l] = b'1' + idx as u8;
        l += 1;
    }
    let lab_multi = core::str::from_utf8(&lb[..l]).unwrap_or("");
    let lab = if nparts > 1 { lab_multi } else { label };
    if kind == HDI_DOS2_FAT12 && nparts > 1 {
        let p0 = DOS2_BOOT_MB * 2048;
        let q = hd_dos2_each_mb(nparts, part_mb) * 2048;
        if idx == 0 {
            if out.len() < 512 {
                return (0, 0);
            }
            let (head, rest) = out.split_at_mut(512);
            let n = part_build(false, 1, p0 - 1, rest, lab);
            if n == 0 {
                return (0, 0);
            }
            head.fill(0);
            mbr_entry(&mut head[446..], false, 1, p0 - 1, true);
            for i in 1..nparts {
                mbr_entry(&mut head[446 + i as usize * 16..], true, p0 + (i - 1) * q, q, false);
            }
            head[510] = 0x55;
            head[511] = 0xAA;
            return (512 + n, 0);
        }
        let at = p0 + (idx - 1) * q;
        return (part_build(true, at, q, out, lab), at);
    }
    if idx == 0 {
        if nparts == 1 {
            return (hd_build_prefix(kind, p, out, label), 0);
        }
        if out.len() < 512 {
            return (0, 0);
        }
        let (head, rest) = out.split_at_mut(512);
        let n = part_build(fat16, 1, p - 1, rest, lab);
        if n == 0 {
            return (0, 0);
        }
        head.fill(0);
        for i in 0..nparts {
            mbr_entry(&mut head[446 + i as usize * 16..], fat16, if i == 0 { 1 } else { i * p }, if i == 0 { p - 1 } else { p }, true);
        }
        head[510] = 0x55;
        head[511] = 0xAA;
        return (512 + n, 0);
    }
    let at = idx * p;
    (part_build(fat16, at, p, out, lab), at)
}


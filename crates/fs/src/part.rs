// made in Kim.T.W. 수정일 : 2026-11-24
//! 파티션 찾기: MBR(주 파티션 4개)·GPT. 파티션 표가 없는 디스크(플로피 모양, "superfloppy")는 LBA 0 하나로 본다.

use crate::{BlockRead, IoError};

/// 파티션 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Partition {
    /// 시작 LBA
    pub start: u64,
    /// 섹터 수(모르면 0 — 파티션 표가 없는 디스크)
    pub sectors: u64,
    /// MBR 파티션 종류 값(GPT 는 0xEE, 표 없음은 0)
    pub kind: u8,
    /// 표에서의 번호(0부터)
    pub index: u8,
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn le64(b: &[u8], o: usize) -> u64 {
    u64::from(le32(b, o)) | (u64::from(le32(b, o + 4)) << 32)
}

/// 부트 섹터처럼 보이는지(점프 명령 + 55AA).
fn looks_like_vbr(s: &[u8; 512]) -> bool {
    s[510] == 0x55 && s[511] == 0xAA && (s[0] == 0xEB || s[0] == 0xE9)
}

/// 디스크의 파티션들을 `out`에 채우고 개수를 돌려준다.
pub fn scan<R: BlockRead>(r: &mut R, out: &mut [Partition]) -> Result<usize, IoError> {
    let mut s0 = [0u8; 512];
    r.read(0, &mut s0)?;
    if s0[510] != 0x55 || s0[511] != 0xAA {
        return Ok(0);
    }
    // 파티션 표가 없는 디스크: LBA 0 자체가 파일 시스템 부트 섹터
    let entries_look_valid = (0..4).all(|i| matches!(s0[446 + i * 16], 0x00 | 0x80));
    if looks_like_vbr(&s0) && !entries_look_valid {
        if let Some(o) = out.first_mut() {
            *o = Partition { start: 0, sectors: 0, kind: 0, index: 0 };
            return Ok(1);
        }
        return Ok(0);
    }
    // GPT 보호 MBR
    if s0[446 + 4] == 0xEE {
        return scan_gpt(r, out);
    }
    let mut n = 0;
    for i in 0..4 {
        let e = &s0[446 + i * 16..446 + (i + 1) * 16];
        let kind = e[4];
        let (start, count) = (u64::from(le32(e, 8)), u64::from(le32(e, 12)));
        if kind == 0 || count == 0 || matches!(kind, 0x05 | 0x0F | 0x85) {
            continue; // 빈 칸·확장 파티션(논리 파티션은 아직 안 읽음)
        }
        if n < out.len() {
            out[n] = Partition { start, sectors: count, kind, index: i as u8 };
            n += 1;
        }
    }
    // 표가 비었는데 LBA 0 이 부트 섹터이면 그것 하나
    if n == 0
        && looks_like_vbr(&s0)
        && let Some(o) = out.first_mut()
    {
        *o = Partition { start: 0, sectors: 0, kind: 0, index: 0 };
        return Ok(1);
    }
    Ok(n)
}

fn scan_gpt<R: BlockRead>(r: &mut R, out: &mut [Partition]) -> Result<usize, IoError> {
    let mut h = [0u8; 512];
    r.read(1, &mut h)?;
    if &h[..8] != b"EFI PART" {
        return Ok(0);
    }
    let (entries_lba, count, size) = (le64(&h, 72), le32(&h, 80), le32(&h, 84) as usize);
    if !(128..=512).contains(&size) || count == 0 || count > 1024 {
        return Ok(0);
    }
    let per = 512 / size;
    let mut n = 0;
    let mut sec = [0u8; 512];
    for i in 0..count as usize {
        if i % per == 0 {
            r.read(entries_lba + (i / per) as u64, &mut sec)?;
        }
        let e = &sec[(i % per) * size..(i % per + 1) * size];
        if e[..16].iter().all(|&b| b == 0) {
            continue; // 안 쓰는 칸
        }
        let (first, last) = (le64(e, 32), le64(e, 40));
        if last < first {
            continue;
        }
        if n < out.len() {
            out[n] = Partition { start: first, sectors: last - first + 1, kind: 0xEE, index: i as u8 };
            n += 1;
        }
    }
    Ok(n)
}


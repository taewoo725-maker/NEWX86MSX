// made in Kim.T.W. 수정일 : 2026-12-13
//! CM-32P 웨이브 롬 풀기 — 칩 핀 순서로 덤프된 512 KiB 롬 세 개를 논리 주소·데이터 순서로 되돌려 4 MiB 웨이브 공간(칩마다 1 MiB 간격)에 놓음.
//! gearmulator `common/romDescramble.h` 의 `Wave19` 이식 (GPL-3.0).

/// 롬 한 개 크기 (19비트 주소)
pub const WAVE_SIZE: usize = 0x80000;
/// 웨이브 공간 크기 (LP 가 보는 주소 범위)
pub const SPACE_SIZE: usize = 0x40_0000;
/// 롬 개수
pub const WAVE_COUNT: usize = 3;

/// 논리 주소 비트 j 는 물리 비트 `ADDR_BITS[j]` 가 나른다 (`Wave19Scramble`)
const ADDR_BITS: [u8; 19] = [0, 5, 4, 6, 1, 2, 3, 8, 10, 13, 9, 7, 11, 12, 16, 14, 15, 17, 18];
/// 데이터도 같은 읽는 법 (`Wave19Scramble`)
const DATA_BITS: [u8; 8] = [6, 4, 0, 5, 3, 7, 2, 1];

/// 물리 → 논리 비트 자리 바꿈 표 (낮은 `lo` 비트용·높은 비트용으로 나눠 OR 로 합침)
fn addr_tables() -> ([u32; 1024], [u32; 512]) {
    let mut lo = [0u32; 1024];
    let mut hi = [0u32; 512];
    for (p, v) in lo.iter_mut().enumerate() {
        for (j, &pb) in ADDR_BITS.iter().enumerate() {
            if pb < 10 && p >> pb & 1 != 0 {
                *v |= 1 << j;
            }
        }
    }
    for (p, v) in hi.iter_mut().enumerate() {
        for (j, &pb) in ADDR_BITS.iter().enumerate() {
            if pb >= 10 && p >> (pb - 10) & 1 != 0 {
                *v |= 1 << j;
            }
        }
    }
    (lo, hi)
}

fn data_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    for (v, o) in t.iter_mut().enumerate() {
        for (j, &pb) in DATA_BITS.iter().enumerate() {
            if v >> pb & 1 != 0 {
                *o |= 1 << j;
            }
        }
    }
    t
}

/// 롬 `bank`(0~2) 의 원본 덤프 `raw`(512 KiB)를 풀어 `space` 의 `bank × 1 MiB` 자리에 쓴다. 크기가 틀리면 false.
pub fn descramble_bank(raw: &[u8], bank: usize, space: &mut [u8]) -> bool {
    if bank >= WAVE_COUNT {
        return false;
    }
    descramble_at(raw, bank * 0x10_0000, space)
}

/// 512 KiB 원본 덤프 `raw` 를 풀어 `space` 의 `offset` 자리부터 쓴다 (MV-30 은 롬 여섯 개를 0x80000 간격 자리에 놓는다). 크기가 틀리면 false.
pub fn descramble_at(raw: &[u8], offset: usize, space: &mut [u8]) -> bool {
    if raw.len() != WAVE_SIZE || offset + WAVE_SIZE > space.len() {
        return false;
    }
    let (lo, hi) = addr_tables();
    let dt = data_table();
    let dst = &mut space[offset..offset + WAVE_SIZE];
    for (p, &b) in raw.iter().enumerate() {
        dst[(lo[p & 0x3ff] | hi[p >> 10]) as usize] = dt[usize::from(b)];
    }
    true
}

/// 웨이브 공간을 비움 (롬이 없는 자리는 0xff — 빈 롬)
pub fn clear_space(space: &mut [u8]) {
    space.fill(0xff);
}


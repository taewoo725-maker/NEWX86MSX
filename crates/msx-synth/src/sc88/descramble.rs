// made in Kim.T.W. 수정일 : 2026-12-10
//! SC-88Pro 웨이브 롬의 핀 순서를 논리 순서로 푼다 (gearmulator `common/romDescramble.h` 의 `Pcm16`, GPL-3.0 이식).
//!
//! 덤프는 롬 칩의 핀 순서 그대로라, 1 MiB 덩어리마다 주소 20줄과 자료 8줄이 뒤섞여 있다.
//! 한 덩어리(1 MiB)씩 풀 수 있어서 읽기 진행자가 덩어리마다 시간을 나눠 쓸 수 있다.

/// 한 덩어리 크기 (주소 20줄)
pub const BLOCK: usize = 1 << 20;
/// 논리 주소 비트 j 를 나르는 물리 주소 비트 (표의 모양)
const ADDRESS_BITS: [u8; 20] = [0, 4, 2, 3, 1, 13, 7, 12, 5, 10, 16, 9, 6, 8, 14, 17, 11, 15, 18, 19];
/// 논리 자료 비트 j 를 나르는 물리 자료 비트
const DATA_BITS: [u8; 8] = [2, 0, 4, 5, 7, 6, 3, 1];

/// 물리 주소 `p`(20비트)를 논리 주소로 (낮은 10비트·높은 10비트 따로 풀어도 같다: 비트별 이동이라서)
const fn to_logical(p: u32) -> u32 {
    let mut out = 0;
    let mut j = 0;
    while j < 20 {
        out |= ((p >> ADDRESS_BITS[j]) & 1) << j;
        j += 1;
    }
    out
}

const fn address_table(high: bool) -> [u32; 1024] {
    let mut t = [0u32; 1024];
    let mut i = 0;
    while i < 1024 {
        t[i] = to_logical(if high { (i as u32) << 10 } else { i as u32 });
        i += 1;
    }
    t
}

const fn data_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut v = 0;
    while v < 256 {
        let mut out = 0u8;
        let mut j = 0;
        while j < 8 {
            out |= (((v >> DATA_BITS[j]) & 1) as u8) << j;
            j += 1;
        }
        t[v] = out;
        v += 1;
    }
    t
}

static LOW: [u32; 1024] = address_table(false);
static HIGH: [u32; 1024] = address_table(true);
static DATA: [u8; 256] = data_table();

/// 1 MiB 한 덩어리를 푼다. `raw` 와 `dst` 는 둘 다 정확히 [`BLOCK`] 바이트여야 하고, 아니면 `false`.
pub fn descramble_block(raw: &[u8], dst: &mut [u8]) -> bool {
    if raw.len() != BLOCK || dst.len() != BLOCK {
        return false;
    }
    for hi in 0..1024usize {
        let base = HIGH[hi] as usize;
        let src = &raw[hi << 10..(hi + 1) << 10];
        for (lo, &b) in src.iter().enumerate() {
            dst[base | LOW[lo] as usize] = DATA[usize::from(b)];
        }
    }
    true
}


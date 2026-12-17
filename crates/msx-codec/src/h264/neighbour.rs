// made in Kim.T.W. 수정일 : 2026-11-28
//! 이웃 매크로블록·4×4 블록 (원본 `h264bsd_neighbour.c`). 원본의 이웃 포인터는 `MbStorage` 배열 번호로 바꿨다(`NO_MB` = 없음).

use super::macroblock_layer::MbStorage;

/// 이웃 종류 (원본 `neighbourMb_e`)
pub const MB_A: u8 = 0;
pub const MB_B: u8 = 1;
pub const MB_C: u8 = 2;
pub const MB_D: u8 = 3;
pub const MB_CURR: u8 = 4;
pub const MB_NA: u8 = 0xFF;

/// 이웃 매크로블록 번호가 없음
pub const NO_MB: u32 = u32::MAX;

/// 이웃 블록 (원본 `neighbour_t`): 어느 매크로블록의 몇 번 블록인가
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neighbour {
    pub mb: u8,
    pub index: u8,
}

const fn n(mb: u8, index: u8) -> Neighbour {
    Neighbour { mb, index }
}

static N_A_4X4B: [Neighbour; 24] = [
    n(MB_A, 5), n(MB_CURR, 0), n(MB_A, 7), n(MB_CURR, 2),
    n(MB_CURR, 1), n(MB_CURR, 4), n(MB_CURR, 3), n(MB_CURR, 6),
    n(MB_A, 13), n(MB_CURR, 8), n(MB_A, 15), n(MB_CURR, 10),
    n(MB_CURR, 9), n(MB_CURR, 12), n(MB_CURR, 11), n(MB_CURR, 14),
    n(MB_A, 17), n(MB_CURR, 16), n(MB_A, 19), n(MB_CURR, 18),
    n(MB_A, 21), n(MB_CURR, 20), n(MB_A, 23), n(MB_CURR, 22),
];
static N_B_4X4B: [Neighbour; 24] = [
    n(MB_B, 10), n(MB_B, 11), n(MB_CURR, 0), n(MB_CURR, 1),
    n(MB_B, 14), n(MB_B, 15), n(MB_CURR, 4), n(MB_CURR, 5),
    n(MB_CURR, 2), n(MB_CURR, 3), n(MB_CURR, 8), n(MB_CURR, 9),
    n(MB_CURR, 6), n(MB_CURR, 7), n(MB_CURR, 12), n(MB_CURR, 13),
    n(MB_B, 18), n(MB_B, 19), n(MB_CURR, 16), n(MB_CURR, 17),
    n(MB_B, 22), n(MB_B, 23), n(MB_CURR, 20), n(MB_CURR, 21),
];
static N_C_4X4B: [Neighbour; 24] = [
    n(MB_B, 11), n(MB_B, 14), n(MB_CURR, 1), n(MB_NA, 4),
    n(MB_B, 15), n(MB_C, 10), n(MB_CURR, 5), n(MB_NA, 0),
    n(MB_CURR, 3), n(MB_CURR, 6), n(MB_CURR, 9), n(MB_NA, 12),
    n(MB_CURR, 7), n(MB_NA, 2), n(MB_CURR, 13), n(MB_NA, 8),
    n(MB_B, 19), n(MB_C, 18), n(MB_CURR, 17), n(MB_NA, 16),
    n(MB_B, 23), n(MB_C, 22), n(MB_CURR, 21), n(MB_NA, 20),
];
static N_D_4X4B: [Neighbour; 24] = [
    n(MB_D, 15), n(MB_B, 10), n(MB_A, 5), n(MB_CURR, 0),
    n(MB_B, 11), n(MB_B, 14), n(MB_CURR, 1), n(MB_CURR, 4),
    n(MB_A, 7), n(MB_CURR, 2), n(MB_A, 13), n(MB_CURR, 8),
    n(MB_CURR, 3), n(MB_CURR, 6), n(MB_CURR, 9), n(MB_CURR, 12),
    n(MB_D, 19), n(MB_B, 18), n(MB_A, 17), n(MB_CURR, 16),
    n(MB_D, 23), n(MB_B, 22), n(MB_A, 21), n(MB_CURR, 20),
];

/// 4×4 블록 `i`(0~23)의 왼쪽(A)·위(B)·오른쪽 위(C)·왼쪽 위(D) 이웃
pub fn neighbour_4x4_block_a(i: usize) -> Neighbour {
    N_A_4X4B[i]
}
pub fn neighbour_4x4_block_b(i: usize) -> Neighbour {
    N_B_4X4B[i]
}
pub fn neighbour_4x4_block_c(i: usize) -> Neighbour {
    N_C_4X4B[i]
}
pub fn neighbour_4x4_block_d(i: usize) -> Neighbour {
    N_D_4X4B[i]
}

/// 매크로블록마다 A(왼쪽)·B(위)·C(오른쪽 위)·D(왼쪽 위) 번호를 정한다 (원본 `h264bsdInitMbNeighbours`)
pub fn init_mb_neighbours(mbs: &mut [MbStorage], pic_width: u32, pic_size_in_mbs: u32) {
    let (mut row, mut col) = (0u32, 0u32);
    for i in 0..pic_size_in_mbs {
        let m = &mut mbs[i as usize];
        m.mb_a = if col != 0 { i - 1 } else { NO_MB };
        m.mb_b = if row != 0 { i - pic_width } else { NO_MB };
        m.mb_c = if row != 0 && col < pic_width - 1 { i - (pic_width - 1) } else { NO_MB };
        m.mb_d = if row != 0 && col != 0 { i - (pic_width + 1) } else { NO_MB };
        col += 1;
        if col == pic_width {
            col = 0;
            row += 1;
        }
    }
}

/// 이웃 `neighbour`(A·B·C·D·CURR)의 매크로블록 번호 (없으면 [`NO_MB`])
pub fn get_neighbour_mb(mbs: &[MbStorage], cur: u32, neighbour: u8) -> u32 {
    let m = &mbs[cur as usize];
    match neighbour {
        MB_A => m.mb_a,
        MB_B => m.mb_b,
        MB_C => m.mb_c,
        MB_D => m.mb_d,
        MB_CURR => cur,
        _ => NO_MB,
    }
}

/// 이웃이 있고 같은 슬라이스인가 (원본 `h264bsdIsNeighbourAvailable`)
pub fn is_neighbour_available(mbs: &[MbStorage], cur: u32, neighbour: u32) -> bool {
    neighbour != NO_MB && mbs[cur as usize].slice_id == mbs[neighbour as usize].slice_id
}

// made in Kim.T.W. 수정일 : 2026-12-20
//! 전파 교정 표와 배열 (자동으로 만든 파일 — tools/gen_rfk.py). 값은 리눅스 `rtw8852b_rfk_table.c`·`rtw8852b_rfk.c` 에서 그대로.
//! Copyright(c) 2019-2022  Realtek Corporation. SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽으로 옮김).
#![allow(dead_code)]

pub const OP_WRF: u8 = 0;
pub const OP_WM: u8 = 1;
pub const OP_WS: u8 = 2;
pub const OP_WC: u8 = 3;
pub const OP_DELAY: u8 = 4;

/// 표 한 줄 (`rtw89_reg5_def`): 종류·RF 경로·주소·마스크·값 (DELAY 는 값 = µs)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Op {
    pub kind: u8,
    pub path: u8,
    pub addr: u32,
    pub mask: u32,
    pub data: u32,
}

pub static AFE_INIT_DEFS: [Op; 10] = [
    Op { kind: 1, path: 0, addr: 0xC0D4, mask: 0xFFFFFFFF, data: 0x4486888C },
    Op { kind: 1, path: 0, addr: 0xC0D8, mask: 0xFFFFFFFF, data: 0xC6BA10E0 },
    Op { kind: 1, path: 0, addr: 0xC0DC, mask: 0xFFFFFFFF, data: 0x30C52868 },
    Op { kind: 1, path: 0, addr: 0xC0E0, mask: 0xFFFFFFFF, data: 0x5008128 },
    Op { kind: 1, path: 0, addr: 0xC0E4, mask: 0xFFFFFFFF, data: 0x272B },
    Op { kind: 1, path: 0, addr: 0xC1D4, mask: 0xFFFFFFFF, data: 0x4486888C },
    Op { kind: 1, path: 0, addr: 0xC1D8, mask: 0xFFFFFFFF, data: 0xC6BA10E0 },
    Op { kind: 1, path: 0, addr: 0xC1DC, mask: 0xFFFFFFFF, data: 0x30C52868 },
    Op { kind: 1, path: 0, addr: 0xC1E0, mask: 0xFFFFFFFF, data: 0x5008128 },
    Op { kind: 1, path: 0, addr: 0xC1E4, mask: 0xFFFFFFFF, data: 0x272B },
];

pub static CHECK_ADDC_DEFS_A: [Op; 6] = [
    Op { kind: 1, path: 0, addr: 0x20F4, mask: 0x1000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F8, mask: 0x80000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF00, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xC0, data: 0x2 },
];

pub static CHECK_ADDC_DEFS_B: [Op; 6] = [
    Op { kind: 1, path: 0, addr: 0x20F4, mask: 0x1000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F8, mask: 0x80000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF00, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xC0, data: 0x3 },
];

pub static CHECK_DADC_EN_DEFS_A: [Op; 7] = [
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0xF },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12DC, mask: 0x1, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12E8, mask: 0x4, data: 0x1 },
    Op { kind: 0, path: 0, addr: 0x8F, mask: 0x2000, data: 0x1 },
];

pub static CHECK_DADC_EN_DEFS_B: [Op; 7] = [
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0xF },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32DC, mask: 0x1, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32E8, mask: 0x4, data: 0x1 },
    Op { kind: 0, path: 1, addr: 0x8F, mask: 0x2000, data: 0x1 },
];

pub static CHECK_DADC_DIS_DEFS_A: [Op; 4] = [
    Op { kind: 1, path: 0, addr: 0x12DC, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x8F, mask: 0x2000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x1 },
];

pub static CHECK_DADC_DIS_DEFS_B: [Op; 4] = [
    Op { kind: 1, path: 0, addr: 0x32DC, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 1, addr: 0x8F, mask: 0x2000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x1 },
];

pub static DACK_S0_1_DEFS: [Op; 18] = [
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0x10000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x80000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC0D8, mask: 0x10000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC0DC, mask: 0xC000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC024, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x3FF00000, data: 0x30 },
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0xC0000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x20000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC024, mask: 0x20000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC00C, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC02C, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x1, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC024, mask: 0x1, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_S0_2_DEFS: [Op; 3] = [
    Op { kind: 1, path: 0, addr: 0xC0DC, mask: 0xC000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC00C, mask: 0x4, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC02C, mask: 0x4, data: 0x1 },
];

pub static DACK_S0_3_DEFS: [Op; 5] = [
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC024, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC0D8, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x7 },
];

pub static DACK_S1_1_DEFS: [Op; 18] = [
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x8000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x7000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0x10000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x80000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC1D8, mask: 0x10000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC1DC, mask: 0xC000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC124, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0x3FF00000, data: 0x30 },
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0xC0000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0x20000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC124, mask: 0x20000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC10C, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC12C, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0x1, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC124, mask: 0x1, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_S1_2_DEFS: [Op; 4] = [
    Op { kind: 1, path: 0, addr: 0xC1DC, mask: 0xC000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC10C, mask: 0x4, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC12C, mask: 0x4, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_S1_3_DEFS: [Op; 5] = [
    Op { kind: 1, path: 0, addr: 0xC104, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC124, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC1D8, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x8000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x7000, data: 0x7 },
];

pub const G_IDXRXGAIN: [u32; 4] = [0x212, 0x21C, 0x350, 0x360];
pub const G_IDXATTC2: [u32; 4] = [0x0, 0x0, 0x28, 0x5F];
pub const G_IDXATTC1: [u32; 4] = [0x3, 0x3, 0x2, 0x1];
pub const G_POWER_RANGE: [u32; 4] = [0x0, 0x0, 0x0, 0x0];
pub const G_TRACK_RANGE: [u32; 4] = [0x4, 0x4, 0x6, 0x6];
pub const G_GAIN_BB: [u32; 4] = [0x8, 0xE, 0x6, 0xE];
pub const G_ITQT: [u32; 4] = [0x9, 0x12, 0x1B, 0x24];
pub const BACKUP_BB_REGS: [u32; 3] = [0x2344, 0x5800, 0x7800];
pub const BACKUP_RF_REGS: [u32; 11] = [0xDE, 0xDF, 0x8B, 0x90, 0x97, 0x85, 0x1E, 0x0, 0x2, 0x5, 0x10005];
/// (주소, 마스크, 값)
pub static SET_NONDBCC_PATH01: [[u32; 3]; 32] = [
    [0x20FC, 0xFFFF0000, 0x303],
    [0x5864, 0x18000000, 0x3],
    [0x7864, 0x18000000, 0x3],
    [0x12B8, 0x40000000, 0x1],
    [0x32B8, 0x40000000, 0x1],
    [0x30C, 0xFF000000, 0x13],
    [0x32C, 0xFFFF0000, 0x41],
    [0x12B8, 0x10000000, 0x1],
    [0x58C8, 0x1000000, 0x1],
    [0x78C8, 0x1000000, 0x1],
    [0x5864, 0xC0000000, 0x3],
    [0x7864, 0xC0000000, 0x3],
    [0x2008, 0x1FFFFFF, 0x1FFFFFF],
    [0xC1C, 0x4, 0x1],
    [0x700, 0x8000000, 0x1],
    [0xC70, 0x3FF, 0x3FF],
    [0xC60, 0x3, 0x3],
    [0xC6C, 0x1, 0x1],
    [0x58AC, 0x8000000, 0x1],
    [0x78AC, 0x8000000, 0x1],
    [0xC3C, 0x200, 0x1],
    [0x2344, 0x80000000, 0x1],
    [0x4490, 0x80000000, 0x1],
    [0x12A0, 0x7000, 0x7],
    [0x12A0, 0x8000, 0x1],
    [0x12A0, 0x70000, 0x3],
    [0x12A0, 0x80000, 0x1],
    [0x32A0, 0x70000, 0x3],
    [0x32A0, 0x80000, 0x1],
    [0x700, 0x1000000, 0x1],
    [0x700, 0x6000000, 0x2],
    [0x20FC, 0xFFFF0000, 0x3333],
];
/// (주소, 마스크, 값)
pub static RESTORE_NONDBCC_PATH01: [[u32; 3]; 18] = [
    [0x20FC, 0xFFFF0000, 0x303],
    [0x12B8, 0x40000000, 0x0],
    [0x32B8, 0x40000000, 0x0],
    [0x5864, 0xC0000000, 0x0],
    [0x7864, 0xC0000000, 0x0],
    [0x2008, 0x1FFFFFF, 0x0],
    [0xC1C, 0x4, 0x0],
    [0x700, 0x8000000, 0x0],
    [0xC70, 0x1F, 0x3],
    [0xC70, 0x3E0, 0x3],
    [0x12A0, 0xFF000, 0x0],
    [0x32A0, 0xFF000, 0x0],
    [0x700, 0x7000000, 0x0],
    [0x20FC, 0xFFFF0000, 0x0],
    [0x58C8, 0x1000000, 0x0],
    [0x78C8, 0x1000000, 0x0],
    [0xC3C, 0x200, 0x0],
    [0x2344, 0x80000000, 0x0],
];

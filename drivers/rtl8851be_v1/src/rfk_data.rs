// made in Kim.T.W. 수정일 : 2026-12-20
//! 전파 교정 표와 배열 (자동으로 만든 파일 — tools/gen_rfk.py). 값은 리눅스 `rtw8851b_rfk_table.c`·`rtw8851b_rfk.c` 에서 그대로.
//! Copyright(c) 2022-2023  Realtek Corporation. SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽으로 옮김).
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

pub static DADCK_SETUP_DEFS: [Op; 17] = [
    Op { kind: 1, path: 0, addr: 0xC210, mask: 0x3FC000, data: 0x80 },
    Op { kind: 1, path: 0, addr: 0xC224, mask: 0x3FC000, data: 0x80 },
    Op { kind: 1, path: 0, addr: 0xC0F8, mask: 0x30000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0x1F000000, data: 0x1F },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xC0000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x400000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x400000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x100000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0xC0F4, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC0F4, mask: 0x10, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC0F4, mask: 0x800, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC0F4, mask: 0x800, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC0F4, mask: 0x300, data: 0x1 },
];

pub static DADCK_POST_DEFS: [Op; 5] = [
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x100000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0x1F000000, data: 0xC },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xC0000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
];

pub static DACK_S0_1_DEFS: [Op; 5] = [
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0x10000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x80000000, data: 0x0 },
];

pub static DACK_S0_2_DEFS: [Op; 3] = [
    Op { kind: 1, path: 0, addr: 0xC004, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x7 },
];

pub static DACK_MANUAL_OFF_DEFS: [Op; 3] = [
    Op { kind: 1, path: 0, addr: 0xC0F8, mask: 0x30000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC210, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC224, mask: 0x1, data: 0x0 },
];

pub static IQK_RXCLK_OTHERS_DEFS: [Op; 8] = [
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0x60000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC0EC, mask: 0x6000, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0xF },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x41 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0xFFFF0000, data: 0x1101 },
];

pub static IQK_TXK_2GHZ_DEFS: [Op; 10] = [
    Op { kind: 0, path: 0, addr: 0x51, mask: 0x80000, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x51, mask: 0x800, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x52, mask: 0x800, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x55, mask: 0x1F, data: 0x4 },
    Op { kind: 0, path: 0, addr: 0xEF, mask: 0x4, data: 0x1 },
    Op { kind: 0, path: 0, addr: 0x0, mask: 0xFFFF0, data: 0x403E },
    Op { kind: 0, path: 0, addr: 0x11, mask: 0x3, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x11, mask: 0x70, data: 0x6 },
    Op { kind: 0, path: 0, addr: 0x11, mask: 0x1F000, data: 0x10 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static IQK_AFEBB_RESTORE_DEFS: [Op; 10] = [
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x100000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x1000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0xFFFFFFFF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0xFF000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x1000000, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x10005, mask: 0x1, data: 0x1 },
];

pub static IQK_MACBB_DEFS: [Op; 8] = [
    Op { kind: 0, path: 0, addr: 0x10005, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x100000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x1000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0xFFFFFFFF, data: 0xF801FFFD },
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0x4000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0x80000000, data: 0x1 },
];

pub static IQK_MACBB_BH_DEFS: [Op; 23] = [
    Op { kind: 1, path: 0, addr: 0x5670, mask: 0x60000000, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x1F },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0xA },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x13 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x41 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0xA },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x1F },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0xA },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x13 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x41 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0xA },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x100000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0x10000000, data: 0x1 },
];

pub const G_IDXRXGAIN: [u32; 4] = [0x10E, 0x116, 0x28E, 0x296];
pub const G_IDXATTC2: [u32; 4] = [0x0, 0xF, 0x0, 0xF];
pub const G_IDXRXAGC: [u32; 4] = [0x0, 0x1, 0x2, 0x3];
pub const G_POWER_RANGE: [u32; 1] = [0x0];
pub const G_TRACK_RANGE: [u32; 1] = [0x6];
pub const G_GAIN_BB: [u32; 1] = [0x10];
pub const G_ITQT: [u32; 1] = [0x12];
pub const BACKUP_BB_REGS: [u32; 7] = [0xC0D4, 0xC0D8, 0xC0C4, 0xC0EC, 0xC0E8, 0x12A0, 0xC0F0];
pub const BACKUP_RF_REGS: [u32; 8] = [0xEF, 0xDE, 0x0, 0x1E, 0x2, 0x85, 0x90, 0x5];
pub const LOK_G_TXBB: [u32; 10] = [0x2, 0x6, 0xA, 0xC, 0xE, 0x10, 0x12, 0x14, 0x16, 0x17];
pub const LOK_G_ITQT: [u32; 10] = [0x9, 0x9, 0x9, 0x9, 0x9, 0x9, 0x12, 0x12, 0x12, 0x1B];
pub const LOK_G_WA: [u32; 10] = [0x0, 0x4, 0x8, 0xC, 0xE, 0x10, 0x12, 0x14, 0x16, 0x17];

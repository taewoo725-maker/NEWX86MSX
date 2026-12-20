// made in Kim.T.W. 수정일 : 2026-12-20
//! 전파 교정 표 (자동으로 만든 파일 — tools/gen_rfk.py). 값은 리눅스 `rtw8852a_rfk_table.c` 에서 그대로.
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

pub static AFE_INIT_DEFS: [Op; 8] = [
    Op { kind: 3, path: 0, addr: 0x12EC, mask: 0x8000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12EC, mask: 0x8000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E00, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E00, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32EC, mask: 0x8000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32EC, mask: 0x8000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E00, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E00, mask: 0x1, data: 0x0 },
];

pub static CHECK_ADDC_DEFS_A: [Op; 6] = [
    Op { kind: 3, path: 0, addr: 0x20F4, mask: 0x1000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x20F8, mask: 0x80000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF00, data: 0x2 },
    Op { kind: 3, path: 0, addr: 0x20F0, mask: 0xF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xC0, data: 0x2 },
];

pub static CHECK_ADDC_DEFS_B: [Op; 6] = [
    Op { kind: 3, path: 0, addr: 0x20F4, mask: 0x1000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x20F8, mask: 0x80000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xF00, data: 0x2 },
    Op { kind: 3, path: 0, addr: 0x20F0, mask: 0xF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20F0, mask: 0xC0, data: 0x3 },
];

pub static ADDCK_RESET_DEFS_A: [Op; 10] = [
    Op { kind: 3, path: 0, addr: 0x12D8, mask: 0x30, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32D8, mask: 0x30, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x400000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x400000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12DC, mask: 0x2, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
];

pub static ADDCK_TRIGGER_DEFS_A: [Op; 5] = [
    Op { kind: 2, path: 0, addr: 0x12D8, mask: 0xC0, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12D8, mask: 0x800, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x12D8, mask: 0x800, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12D8, mask: 0x300, data: 0x1 },
];

pub static ADDCK_RESTORE_DEFS_A: [Op; 5] = [
    Op { kind: 3, path: 0, addr: 0x12DC, mask: 0x2, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0xC },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
];

pub static ADDCK_RESET_DEFS_B: [Op; 8] = [
    Op { kind: 2, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x400000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x400000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32DC, mask: 0x2, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
];

pub static ADDCK_TRIGGER_DEFS_B: [Op; 5] = [
    Op { kind: 2, path: 0, addr: 0x32D8, mask: 0xC0, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32D8, mask: 0x800, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32D8, mask: 0x800, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32D8, mask: 0x300, data: 0x1 },
];

pub static ADDCK_RESTORE_DEFS_B: [Op; 5] = [
    Op { kind: 3, path: 0, addr: 0x32DC, mask: 0x2, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0xC },
    Op { kind: 2, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x0 },
];

pub static CHECK_DADC_DEFS_F_A: [Op; 7] = [
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12DC, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x8F, mask: 0x2000, data: 0x1 },
];

pub static CHECK_DADC_DEFS_F_B: [Op; 7] = [
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x40000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xF000000, data: 0x3 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32DC, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 1, addr: 0x8F, mask: 0x2000, data: 0x1 },
];

pub static CHECK_DADC_DEFS_R_A: [Op; 4] = [
    Op { kind: 3, path: 0, addr: 0x12DC, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x12E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 0, addr: 0x8F, mask: 0x2000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x1 },
];

pub static CHECK_DADC_DEFS_R_B: [Op; 4] = [
    Op { kind: 3, path: 0, addr: 0x32DC, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32E8, mask: 0x4, data: 0x0 },
    Op { kind: 0, path: 1, addr: 0x8F, mask: 0x2000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0x10000, data: 0x1 },
];

pub static DACK_DEFS_F_A: [Op; 20] = [
    Op { kind: 2, path: 0, addr: 0x5E00, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E10, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E50, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E60, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x3 },
    Op { kind: 2, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0x10000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12E0, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12E4, mask: 0xC000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x5E00, mask: 0x3FF0000, data: 0x30 },
    Op { kind: 1, path: 0, addr: 0x5E50, mask: 0x3FF0000, data: 0x30 },
    Op { kind: 3, path: 0, addr: 0x5E00, mask: 0xC000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E50, mask: 0xC000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E0C, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E5C, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E0C, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E5C, mask: 0x1, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_DEFS_M_A: [Op; 4] = [
    Op { kind: 3, path: 0, addr: 0x12E4, mask: 0xC000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E0C, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E5C, mask: 0x8, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_DEFS_R_A: [Op; 5] = [
    Op { kind: 3, path: 0, addr: 0x5E0C, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E5C, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x12E0, mask: 0x10000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x0 },
];

pub static DACK_DEFS_F_B: [Op; 20] = [
    Op { kind: 2, path: 0, addr: 0x7E00, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E10, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E50, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E60, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32A0, mask: 0x8000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x7000, data: 0x3 },
    Op { kind: 2, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x30C, mask: 0x10000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32C, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32E0, mask: 0x10000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32E4, mask: 0xC000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x7E00, mask: 0x3FF0000, data: 0x30 },
    Op { kind: 1, path: 0, addr: 0x7E50, mask: 0x3FF0000, data: 0x30 },
    Op { kind: 3, path: 0, addr: 0x7E00, mask: 0xC000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E50, mask: 0xC000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E0C, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E5C, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E0C, mask: 0x1, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E5C, mask: 0x1, data: 0x0 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_DEFS_M_B: [Op; 4] = [
    Op { kind: 3, path: 0, addr: 0x32E4, mask: 0xC000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x7E0C, mask: 0x8, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x7E5C, mask: 0x8, data: 0x1 },
    Op { kind: 4, path: 0, addr: 0x0, mask: 0x0, data: 0x1 },
];

pub static DACK_DEFS_R_B: [Op; 5] = [
    Op { kind: 3, path: 0, addr: 0x7E0C, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E5C, mask: 0x1, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32E0, mask: 0x10000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x32A0, mask: 0x8000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x32A0, mask: 0x7000, data: 0x0 },
];

pub static DACK_RELOAD_DEFS_A: [Op; 6] = [
    Op { kind: 2, path: 0, addr: 0x5E00, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E50, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E10, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x5E60, mask: 0x80000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E00, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x5E50, mask: 0x8, data: 0x0 },
];

pub static DACK_RELOAD_DEFS_B: [Op; 6] = [
    Op { kind: 2, path: 0, addr: 0x7E00, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E50, mask: 0x8, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E10, mask: 0x80000000, data: 0x0 },
    Op { kind: 2, path: 0, addr: 0x7E60, mask: 0x80000000, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E00, mask: 0x8, data: 0x0 },
    Op { kind: 3, path: 0, addr: 0x7E50, mask: 0x8, data: 0x0 },
];

pub static IQK_SET_DEFS_NONDBCC_PATH01: [Op; 34] = [
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0xFFFF0000, data: 0x303 },
    Op { kind: 1, path: 0, addr: 0x5864, mask: 0x18000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x7864, mask: 0x18000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x30C, mask: 0xFF000000, data: 0x13 },
    Op { kind: 1, path: 0, addr: 0x32C, mask: 0xFFFF0000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x10000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x58C8, mask: 0x1000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x78C8, mask: 0x1000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x5864, mask: 0xC0000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x7864, mask: 0xC0000000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x2008, mask: 0x1FFFFFF, data: 0x1FFFFFF },
    Op { kind: 1, path: 0, addr: 0xC1C, mask: 0x4, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x700, mask: 0x8000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC70, mask: 0x3FF, data: 0x3FF },
    Op { kind: 1, path: 0, addr: 0xC60, mask: 0x3, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0xC6C, mask: 0x1, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x58AC, mask: 0x8000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x78AC, mask: 0x8000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0xC3C, mask: 0x200, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x2344, mask: 0x80000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x4490, mask: 0x80000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x7000, data: 0x7 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x8000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x70000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0x80000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x70000, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0x80000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x700, mask: 0x1000000, data: 0x1 },
    Op { kind: 1, path: 0, addr: 0x700, mask: 0x6000000, data: 0x2 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0xFFFF0000, data: 0x3333 },
    Op { kind: 1, path: 0, addr: 0x58F0, mask: 0x80000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x78F0, mask: 0x80000, data: 0x0 },
];

pub static IQK_RESTORE_DEFS_NONDBCC_PATH01: [Op; 20] = [
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0xFFFF0000, data: 0x303 },
    Op { kind: 1, path: 0, addr: 0x12B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32B8, mask: 0x40000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x5864, mask: 0xC0000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x7864, mask: 0xC0000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x2008, mask: 0x1FFFFFF, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC1C, mask: 0x4, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x700, mask: 0x8000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC70, mask: 0x1F, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0xC70, mask: 0x3E0, data: 0x3 },
    Op { kind: 1, path: 0, addr: 0x12A0, mask: 0xFF000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x32A0, mask: 0xFF000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x700, mask: 0x7000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x5864, mask: 0x20000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x7864, mask: 0x20000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0xC3C, mask: 0x200, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x2320, mask: 0x1, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x20FC, mask: 0xFFFF0000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x58C8, mask: 0x1000000, data: 0x0 },
    Op { kind: 1, path: 0, addr: 0x78C8, mask: 0x1000000, data: 0x0 },
];

pub const BACKUP_BB_REGS: [u32; 3] = [0x2344, 0x58F0, 0x78F0];
pub const BACKUP_RF_REGS: [u32; 8] = [0xEF, 0xDE, 0x0, 0x1E, 0x2, 0x85, 0x90, 0x5];

// made in Kim.T.W. 수정일 : 2026-12-20
//! 물리 계층(BB/RF) 접근과 표 올리기 (2단계). 리눅스 `phy.c`: `rtw89_phy_write32*`(주소 + `cr_base` 0x10000), `rtw89_phy_read_rf_v1`·`rtw89_phy_write_rf_v1`(SWSI 간접 / 직접),
//! `rtw89_phy_init_reg`(헤드라인 고르기 + `IF/ELIF/ELSE/END/CHECK` 가지), `rtw89_phy_config_bb_reg`·`rtw89_phy_config_rf_reg_v1`·`rtw89_phy_config_bb_gain_ax`, `rtw89_phy_preinit_rf_nctl_ax`.
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.
//!
//! **오래 막지 않는다**: [`TableRun::step`] 은 한 번에 표 줄 몇십 개만 하고 돌아온다. 리눅스의 `mdelay(50)` 같은 긴 기다림은 마감 시각으로 바꿨다.
//! 하지 않은 것: RF 표의 `rtw89_fw_h2c_rf_reg` (펌웨어에 RF 값 복사본을 알림 — 펌웨어가 절전·교정 때 쓰는 것, 실기 확인 전), 표 `elm_info`(펌웨어 안에 든 표로 덮어쓰기 — 이 펌웨어 묶음이 가진 표 요소는 쓰지 않음).

use crate::io::{Bus, RegIo};
use crate::regs::*;

/// 리눅스 `phy->cr_base` (AX): 모든 BB·RF 접근은 이 값을 더한 BAR 주소
pub const PHY_BASE: u32 = 0x10000;
/// `RFREG_MASK`
pub const RFREG_MASK: u32 = 0xF_FFFF;
/// 읽기 실패 값 (`INV_RF_DATA`)
pub const INV_RF_DATA: u32 = 0xFFFF_FFFF;
/// `rf_base_addr` (경로 A·B, 직접 접근)
pub const RF_BASE: [u32; 2] = [0xE000, 0xF000];
/// BB 표의 "건너뜀" 값 (`BYPASS_CR_DATA`)
pub const BYPASS_CR_DATA: u32 = 0xBABE_CAFE;

/// BB·RF 접근 보조 (모든 [`Bus`] 가 자동으로 가진다)
pub trait PhyIo: Bus {
    fn pw32(&mut self, a: u32, v: u32) {
        self.w32(a + PHY_BASE, v);
    }
    fn pr32(&mut self, a: u32) -> u32 {
        self.r32(a + PHY_BASE)
    }
    fn pw32_mask(&mut self, a: u32, mask: u32, v: u32) {
        self.mask32(a + PHY_BASE, mask, v);
    }
    fn pr32_mask(&mut self, a: u32, mask: u32) -> u32 {
        self.get32(a + PHY_BASE, mask)
    }
    fn pw32_set(&mut self, a: u32, bits: u32) {
        self.set32(a + PHY_BASE, bits);
    }
    fn pw32_clr(&mut self, a: u32, bits: u32) {
        self.clr32(a + PHY_BASE, bits);
    }

    fn swsi_busy(&mut self) -> bool {
        self.pr32_mask(R_SWSI_V1, B_SWSI_W_BUSY_V1) != 0 || self.pr32_mask(R_SWSI_V1, B_SWSI_R_BUSY_V1) != 0
    }

    /// 마지막 값이 `busy` 가 아니게 될 때까지 최대 30 µs (리눅스 `read_poll_timeout_atomic(.., 1, 30)`)
    fn swsi_wait_idle(&mut self) -> bool {
        for _ in 0..30 {
            if !self.swsi_busy() {
                return true;
            }
            self.delay_us(1);
        }
        !self.swsi_busy()
    }

    /// `rtw89_phy_write_rf_v1`: 주소 비트 16 이 서 있으면 직접, 아니면 SWSI 간접
    fn rf_write(&mut self, path: usize, addr: u32, mask: u32, data: u32) -> bool {
        if path >= 2 {
            return false;
        }
        if addr & (1 << 16) != 0 {
            let direct = RF_BASE[path] + ((addr & 0xFF) << 2);
            self.pw32_mask(direct, mask & RFREG_MASK, data);
            self.delay_us(1);
            return true;
        }
        if !self.swsi_wait_idle() {
            return false;
        }
        let mut data = data & RFREG_MASK;
        let mask = mask & RFREG_MASK;
        let mut b_msk_en = 0u32;
        if mask != RFREG_MASK {
            b_msk_en = 1;
            self.pw32_mask(R_SWSI_BIT_MASK_V1, RFREG_MASK, mask);
            data = (data << mask.trailing_zeros()) & RFREG_MASK;
        }
        let f = |v: u32, m: u32| (v << m.trailing_zeros()) & m;
        let val = f(b_msk_en, B_SWSI_DATA_BIT_MASK_EN_V1) | f(path as u32, B_SWSI_DATA_PATH_V1) | f(addr, B_SWSI_DATA_ADDR_V1) | f(data, B_SWSI_DATA_VAL_V1);
        self.pw32(R_SWSI_DATA_V1, val);
        true
    }

    /// `rtw89_phy_read_rf_v1`
    fn rf_read(&mut self, path: usize, addr: u32, mask: u32) -> u32 {
        if path >= 2 {
            return INV_RF_DATA;
        }
        let mask = mask & RFREG_MASK;
        if addr & (1 << 16) != 0 {
            let direct = RF_BASE[path] + ((addr & 0xFF) << 2);
            return self.pr32_mask(direct, mask);
        }
        if !self.swsi_wait_idle() {
            return INV_RF_DATA;
        }
        let f = |v: u32, m: u32| (v << m.trailing_zeros()) & m;
        let val = f(path as u32, B_SWSI_READ_ADDR_PATH_V1) | f(addr, B_SWSI_READ_ADDR_ADDR_V1);
        self.pw32_mask(R_SWSI_READ_ADDR_V1, B_SWSI_READ_ADDR_V1, val);
        self.delay_us(2);
        let mut done = false;
        for _ in 0..30 {
            if self.pr32_mask(R_SWSI_V1, B_SWSI_R_DATA_DONE_V1) != 0 {
                done = true;
                break;
            }
            self.delay_us(1);
        }
        if !done {
            return INV_RF_DATA;
        }
        self.pr32_mask(R_SWSI_V1, mask)
    }
}

impl<T: Bus + ?Sized> PhyIo for T {}

// ---------------------------------------------------------------- 표 올리기

/// 표 종류 (읽는 방식이 다르다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// BB·NCTL: 주소에 값을 그대로 쓴다 (`rtw89_phy_config_bb_reg`)
    Bb,
    /// BB 이득 표: 주소 자리에 (종류, 경로, 대역, 설정 종류) 가 들어 있다
    BbGain,
    /// RF (경로): `rtw89_phy_config_rf_reg_v1`
    Rf(u8),
}

/// BB 이득 표에서 모은 값 (`struct rtw89_phy_bb_gain_info`, 8852B 가 실제로 쓰는 칸)
pub struct BbGain {
    pub lna_gain: [[[i8; 7]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
    pub tia_gain: [[[i8; 2]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
    pub rpl_ofst_20: [[i8; 2]; RTW89_BB_GAIN_BAND_NR as usize],
    pub rpl_ofst_40: [[[i8; RTW89_BB_RXSC_NUM_40 as usize]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
    pub rpl_ofst_80: [[[i8; RTW89_BB_RXSC_NUM_80 as usize]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
}

impl BbGain {
    pub const fn new() -> Self {
        Self {
            lna_gain: [[[0; 7]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
            tia_gain: [[[0; 2]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
            rpl_ofst_20: [[0; 2]; RTW89_BB_GAIN_BAND_NR as usize],
            rpl_ofst_40: [[[0; RTW89_BB_RXSC_NUM_40 as usize]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
            rpl_ofst_80: [[[0; RTW89_BB_RXSC_NUM_80 as usize]; 2]; RTW89_BB_GAIN_BAND_NR as usize],
        }
    }

    /// `rtw89_phy_config_bb_gain_ax` 한 줄 (이득 오차·RPL 오프셋만 — 우회·op1db 값은 이 단계에서 쓰지 않아 건너뜀)
    pub fn config(&mut self, addr: u32, data: u32) {
        let (ty, path, band, cfg) = ((addr & 0xFF) as u8, ((addr >> 8) & 0xFF) as usize, ((addr >> 16) & 0xFF) as usize, ((addr >> 24) & 0xFF) as u8);
        if band >= RTW89_BB_GAIN_BAND_NR as usize || path >= 2 {
            return;
        }
        if (0xF9..=0xFE).contains(&addr) {
            return;
        }
        let mut d = data;
        match cfg {
            0 => match ty {
                0 => {
                    for g in &mut self.lna_gain[band][path][0..4] {
                        *g = d as u8 as i8;
                        d >>= 8;
                    }
                }
                1 => {
                    for g in &mut self.lna_gain[band][path][4..7] {
                        *g = d as u8 as i8;
                        d >>= 8;
                    }
                }
                2 => {
                    for g in &mut self.tia_gain[band][path][0..2] {
                        *g = d as u8 as i8;
                        d >>= 8;
                    }
                }
                _ => {}
            },
            1 => {
                let (rxsc_start, bw) = (usize::from(ty & 0xF), ty >> 4);
                match bw {
                    // RTW89_CHANNEL_WIDTH_20 = 0
                    0 => self.rpl_ofst_20[band][path] = data as u8 as i8,
                    // 40 = 1
                    1 => {
                        if rxsc_start == 0 {
                            self.rpl_ofst_40[band][path][0] = data as u8 as i8;
                        } else if rxsc_start == 1 {
                            for i in 0..2 {
                                self.rpl_ofst_40[band][path][1 + i] = d as u8 as i8;
                                d >>= 8;
                            }
                        }
                    }
                    // 80 = 2
                    2 => {
                        if rxsc_start == 0 {
                            self.rpl_ofst_80[band][path][0] = data as u8 as i8;
                        } else if rxsc_start == 1 {
                            for i in 0..4 {
                                self.rpl_ofst_80[band][path][1 + i] = d as u8 as i8;
                                d >>= 8;
                            }
                        } else if rxsc_start == 9 {
                            for i in 0..2 {
                                self.rpl_ofst_80[band][path][9 + i] = d as u8 as i8;
                                d >>= 8;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Default for BbGain {
    fn default() -> Self {
        Self::new()
    }
}

const PHY_COND_BRANCH_IF: u32 = 0x8;
const PHY_COND_BRANCH_ELIF: u32 = 0x9;
const PHY_COND_BRANCH_ELSE: u32 = 0xA;
const PHY_COND_BRANCH_END: u32 = 0xB;
const PHY_COND_CHECK: u32 = 0x4;
const PHY_COND_DONT_CARE: u32 = 0xFF;
const PHY_HEADLINE_VALID: u32 = 0xF;

fn headline(addr: u32) -> u32 {
    addr >> 28
}
fn target(addr: u32) -> u32 {
    addr & 0x0FFF_FFFF
}
fn cond_rfe(addr: u32) -> u32 {
    (addr >> 16) & 0xFF
}
fn cond_cv(addr: u32) -> u32 {
    addr & 0xFF
}
fn compare(rfe: u32, cv: u32) -> u32 {
    (rfe << 16) | cv
}

/// `rtw89_phy_sel_headline`: (머리줄 수, 고른 머리줄 번호). 못 고르면 `None`.
pub fn select_headline(t: &[[u32; 2]], rfe: u8, cv: u8) -> Option<(usize, usize)> {
    let mut hs = 0;
    while hs < t.len() && headline(t[hs][0]) == PHY_HEADLINE_VALID {
        hs += 1;
    }
    if hs == 0 {
        return Some((0, 0));
    }
    let (rfe, cv) = (u32::from(rfe), u32::from(cv));
    // 1: RFE·CV 일치
    let c = compare(rfe, cv);
    if let Some(i) = (0..hs).find(|&i| target(t[i][0]) == c) {
        return Some((hs, i));
    }
    // 2: RFE 일치, CV 상관 없음
    let c = compare(rfe, PHY_COND_DONT_CARE);
    if let Some(i) = (0..hs).find(|&i| target(t[i][0]) == c) {
        return Some((hs, i));
    }
    // 3: RFE 일치, 표 안의 가장 큰 CV
    let mut best: Option<(u32, usize)> = None;
    for (i, row) in t.iter().enumerate().take(hs) {
        if cond_rfe(row[0]) == rfe && best.is_none_or(|(m, _)| cond_cv(row[0]) >= m) {
            best = Some((cond_cv(row[0]), i));
        }
    }
    if let Some((_, i)) = best {
        return Some((hs, i));
    }
    // 4: RFE 상관 없음, 가장 큰 CV
    let mut best: Option<(u32, usize)> = None;
    for (i, row) in t.iter().enumerate().take(hs) {
        if cond_rfe(row[0]) == PHY_COND_DONT_CARE && best.is_none_or(|(m, _)| cond_cv(row[0]) >= m) {
            best = Some((cond_cv(row[0]), i));
        }
    }
    best.map(|(_, i)| (hs, i))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhyErr {
    /// 맞는 머리줄이 없다 (`invalid PHY package`)
    NoHeadline,
    /// ELSE 인데 일치한 가지가 없었다 (`failed to load CR`)
    NoBranch,
}

/// 한 표를 걸음 단위로 올리는 상태
pub struct TableRun {
    tbl: &'static [[u32; 2]],
    kind: TableKind,
    idx: usize,
    started: bool,
    cfg_target: u32,
    target: u32,
    matched: bool,
    found: bool,
    wake: u32,
    /// 시험·로그용: 실제로 설정한 줄 수
    pub applied: u32,
}

impl TableRun {
    /// 이 시각(ms)이 되기 전에는 `step` 이 아무것도 안 한다 (표의 긴 기다림)
    pub fn wake(&self) -> u32 {
        self.wake
    }
}

impl TableRun {
    pub fn new(tbl: &'static [[u32; 2]], kind: TableKind) -> Self {
        Self { tbl, kind, idx: 0, started: false, cfg_target: 0, target: 0, matched: true, found: false, wake: 0, applied: 0 }
    }

    /// 한 걸음: 표 줄을 `rows` 개까지. 끝나면 `Ok(true)`.
    pub fn step<B: Bus>(&mut self, b: &mut B, rfe: u8, cv: u8, gain: &mut BbGain, rows: usize) -> Result<bool, PhyErr> {
        if !self.started {
            let (hs, hi) = select_headline(self.tbl, rfe, cv).ok_or(PhyErr::NoHeadline)?;
            self.cfg_target = if hs == 0 { 0 } else { target(self.tbl[hi][0]) };
            self.idx = hs;
            self.started = true;
        }
        if (b.ms().wrapping_sub(self.wake) as i32) < 0 {
            return Ok(false);
        }
        let mut n = 0;
        while self.idx < self.tbl.len() && n < rows {
            let [addr, data] = self.tbl[self.idx];
            self.idx += 1;
            n += 1;
            match headline(addr) {
                PHY_COND_BRANCH_IF | PHY_COND_BRANCH_ELIF => self.target = target(addr),
                PHY_COND_BRANCH_ELSE => {
                    self.matched = false;
                    if !self.found {
                        return Err(PhyErr::NoBranch);
                    }
                }
                PHY_COND_BRANCH_END => {
                    self.matched = true;
                    self.found = false;
                }
                PHY_COND_CHECK => {
                    if self.found {
                        self.matched = false;
                    } else if self.target == self.cfg_target {
                        self.matched = true;
                        self.found = true;
                    } else {
                        self.matched = false;
                        self.found = false;
                    }
                }
                _ => {
                    if self.matched {
                        self.applied += 1;
                        if let Some(ms) = self.config(b, gain, addr, data) {
                            self.wake = b.ms().wrapping_add(ms);
                            return Ok(false);
                        }
                    }
                }
            }
        }
        Ok(self.idx >= self.tbl.len())
    }

    /// 한 줄 설정. 긴 기다림(ms)이 필요하면 `Some(ms)` (호출한 쪽이 마감 시각으로 기다린다).
    fn config<B: Bus>(&mut self, b: &mut B, gain: &mut BbGain, addr: u32, data: u32) -> Option<u32> {
        match self.kind {
            TableKind::Bb => match addr {
                0xFE => return Some(50),
                0xFD => return Some(5),
                0xFC => return Some(1),
                0xFB => b.delay_us(50),
                0xFA => b.delay_us(5),
                0xF9 => b.delay_us(1),
                _ if data == BYPASS_CR_DATA => {}
                _ => b.pw32(addr, data),
            },
            TableKind::BbGain => gain.config(addr, data),
            TableKind::Rf(path) => {
                if addr == 0xFE {
                    return Some(50);
                }
                b.rf_write(usize::from(path), addr, RFREG_MASK, data);
            }
        }
        None
    }
}

/// `rtw89_phy_preinit_rf_nctl_ax` (8851B): IQK/DPK 클럭·리셋, `0x8080` 확인 — 한 번 읽기 걸음에 나눠 쓰도록 둘로 쪼갬.
/// 8852B 와 달리 `chip_id == RTL8851B` 라 `R_P1_PATH_RST` 는 건드리지 않고, `R_IOQ_IQK_DPK |= 0x2` 는 8852B·8852BT 만 하는 것(그리고 이미 0x3 에 들어 있음)이라 없다.
pub fn nctl_preinit_start<B: Bus>(b: &mut B) {
    b.pw32_set(R_IOQ_IQK_DPK, 0x3);
    b.pw32_set(R_GNT_BT_WGT_EN, 0x1);
    b.pw32_set(R_P0_PATH_RST, 0x800_0000);
    b.pw32(R_NCTL_CFG, 0x8);
}

/// `rtw8851b_nctl_post_defs` (`rtw8851b_rfk_table.c`): NCTL 표를 올린 뒤 `rtw89_rfk_parser` 가 쓰는 (주소, 마스크, 값) 17 줄 — 모두 `RTW89_DECL_RFK_WM`(BB 마스크 쓰기)
pub const NCTL_POST: [(u32, u32, u32); 17] = [
    (0x5864, 0x1800_0000, 0x3),
    (0x7864, 0x1800_0000, 0x3),
    (0x030c, 0xff00_0000, 0x13),
    (0x032c, 0xffff_0000, 0x0041),
    (0x12b8, 0x1000_0000, 0x1),
    (0x2008, 0x01ff_ffff, 0x00f_ffff),
    (0x0c60, 0x0000_0003, 0x3),
    (0x0c6c, 0x0000_0001, 0x1),
    (0x58ac, 0x0800_0000, 0x1),
    (0x78ac, 0x0800_0000, 0x1),
    (0x0730, 0x0000_3800, 0x7),
    (0x2730, 0x0000_3800, 0x7),
    (0x0c7c, 0x00e0_0000, 0x1),
    (0x58c0, 0x0001_ffff, 0x00000),
    (0x78c0, 0x0001_ffff, 0x00000),
    (0x58fc, 0x3f00_0000, 0x00),
    (0x78fc, 0x3f00_0000, 0x00),
];

/// `rtw89_rfk_parser(nctl_post_table)`
pub fn nctl_post<B: Bus>(b: &mut B) {
    for (a, m, v) in NCTL_POST {
        b.pw32_mask(a, m, v);
    }
}

/// `rtw89_phy_nctl_poll`: 한 번 읽기 (값이 4 이면 준비됨)
pub fn nctl_poll<B: Bus>(b: &mut B) -> u32 {
    b.pw32(0x8080, 0x4);
    b.delay_us(1);
    b.pr32(0x8080)
}

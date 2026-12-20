// made in Kim.T.W. 수정일 : 2026-12-20
//! 물리 계층(BB/RF) 접근과 표 올리기 (2단계). 리눅스 `phy.c`: `rtw89_phy_write32*`(주소 + `cr_base` 0x10000), `rtw89_phy_read_rf`·`rtw89_phy_write_rf`(8852A 는 SWSI 없이 **직접 접근만**),
//! `rtw89_phy_init_reg`(헤드라인 고르기 + `IF/ELIF/ELSE/END/CHECK` 가지), `rtw89_phy_config_bb_reg`·`rtw89_phy_config_rf_reg`, `rtw89_phy_preinit_rf_nctl_ax`.
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.
//!
//! **오래 막지 않는다**: [`TableRun::step`] 은 한 번에 표 줄 몇십 개만 하고 돌아온다. 리눅스의 `mdelay(50)` 같은 긴 기다림은 마감 시각으로 바꿨다.
//! 8852A 는 BB 이득 표가 없다(`bb_gain_table = NULL`). 표 `elm_info`(펌웨어 안에 든 표로 덮어쓰기)도 쓰지 않는다.

use crate::io::{Bus, RegIo};
use crate::regs::*;

/// 리눅스 `phy->cr_base` (AX): 모든 BB·RF 접근은 이 값을 더한 BAR 주소
pub const PHY_BASE: u32 = 0x10000;
/// `RFREG_MASK`
pub const RFREG_MASK: u32 = 0xF_FFFF;
/// 읽기 실패 값 (`INV_RF_DATA`)
pub const INV_RF_DATA: u32 = 0xFFFF_FFFF;
/// `rf_base_addr` (경로 A·B, 직접 접근) — 8852A 는 0xc000·0xd000 (8852B 는 0xE000·0xF000)
pub const RF_BASE: [u32; 2] = [0xc000, 0xd000];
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

    /// `rtw89_phy_write_rf`: 주소 하위 8비트로 직접 접근, 쓴 뒤 1 µs
    fn rf_write(&mut self, path: usize, addr: u32, mask: u32, data: u32) -> bool {
        if path >= 2 {
            return false;
        }
        let direct = RF_BASE[path] + ((addr & 0xFF) << 2);
        self.pw32_mask(direct, mask & RFREG_MASK, data);
        self.delay_us(1);
        true
    }

    /// `rtw89_phy_read_rf`
    fn rf_read(&mut self, path: usize, addr: u32, mask: u32) -> u32 {
        if path >= 2 {
            return INV_RF_DATA;
        }
        let direct = RF_BASE[path] + ((addr & 0xFF) << 2);
        self.pr32_mask(direct, mask & RFREG_MASK)
    }
}

impl<T: Bus + ?Sized> PhyIo for T {}

// ---------------------------------------------------------------- 표 올리기

/// 표 종류 (읽는 방식이 다르다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// BB·NCTL: 주소에 값을 그대로 쓴다 (`rtw89_phy_config_bb_reg`)
    Bb,
    /// RF (경로): `rtw89_phy_config_rf_reg`
    Rf(u8),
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
    pub fn step<B: Bus>(&mut self, b: &mut B, rfe: u8, cv: u8, rows: usize) -> Result<bool, PhyErr> {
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
                        if let Some(ms) = self.config(b, addr, data) {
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
    fn config<B: Bus>(&mut self, b: &mut B, addr: u32, data: u32) -> Option<u32> {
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
            TableKind::Rf(path) => match addr {
                // `rtw89_phy_config_rf_reg`: 0xfe..0xf9 는 기다림 (BB 표와 같은 값)
                0xFE => return Some(50),
                0xFD => return Some(5),
                0xFC => return Some(1),
                0xFB => b.delay_us(50),
                0xFA => b.delay_us(5),
                0xF9 => b.delay_us(1),
                _ => {
                    b.rf_write(usize::from(path), addr, RFREG_MASK, data);
                }
            },
        }
        None
    }
}

/// `rtw89_phy_preinit_rf_nctl_ax` (8852A): IQK/DPK 클럭·리셋, `0x8080` 확인 — 한 번 읽기 걸음에 나눠 쓰도록 둘로 쪼갬
pub fn nctl_preinit_start<B: Bus>(b: &mut B) {
    b.pw32_set(R_IOQ_IQK_DPK, 0x3);
    b.pw32_set(R_GNT_BT_WGT_EN, 0x1);
    b.pw32_set(R_P0_PATH_RST, 0x800_0000);
    b.pw32_set(R_P1_PATH_RST, 0x800_0000);
    // (`R_IOQ_IQK_DPK` 에 0x2 를 더 켜는 줄은 8852B·8852BT 만 — 8852A 는 없음)
    b.pw32(R_NCTL_CFG, 0x8);
}

/// `rtw89_phy_nctl_poll`: 한 번 읽기 (값이 4 이면 준비됨)
pub fn nctl_poll<B: Bus>(b: &mut B) -> u32 {
    b.pw32(0x8080, 0x4);
    b.delay_us(1);
    b.pr32(0x8080)
}

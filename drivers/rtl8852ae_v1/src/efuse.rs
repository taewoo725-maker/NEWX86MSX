// made in Kim.T.W. 수정일 : 2026-12-20
//! efuse 읽기 (리눅스 `efuse.c`: `rtw89_dump_physical_efuse_map_ddv`, `rtw89_dump_logical_efuse_map`, `rtw89_parse_efuse_map_ax`, `rtw89_parse_phycap_map_ax`,
//! `rtw89_efuse_read_fw_secure_ax`; `rtw8852a.c` 의 `rtw8852a_read_efuse`·`rtw8852a_read_phycap`). 8852A 는 아날로그(DAV) efuse 가 없고(`dav_*_efuse_size = 0`) 물리 efuse 창 켜기도 필요 없다(`RTL8852A` 는 곧바로 돌아옴).
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽).
//! 한 바이트마다 칩에 물어보고 기다리므로 [`Efuse::step`] 이 한 걸음에 몇십 바이트만 읽고 돌아온다.

use crate::io::{ffs, Bus, RegIo};
use crate::regs::*;

/// 물리 efuse 크기 (`physical_efuse_size`), 논리 크기, DAV(아날로그) 물리·논리, 보안 영역 크기(`sec_ctrl_efuse_size`), phycap 시작·크기
pub const PHY_SIZE: usize = 1216;
pub const LOG_SIZE: usize = 1536;
const SEC_CTRL_SIZE: usize = 4;
pub const PHYCAP_ADDR: usize = 0x580;
pub const PHYCAP_SIZE: usize = 128;
/// 논리 지도 안 위치 (`struct rtw8852a_efuse` 의 칸 위치 — 구조체 계산: 0x210+32+10+32+94 = 0x2B8 부터. 시험이 헤더에서 다시 센다)
pub const LOG_XTAL_K: usize = 0x2B9;
pub const LOG_RFE_TYPE: usize = 0x2CA;
pub const LOG_COUNTRY: usize = 0x2CB;
/// PCIe 판의 MAC 주소 위치 (`map->e.mac_addr`)
pub const LOG_MAC_PCIE: usize = 0x400;
/// phycap 안 칸 (`rtw8852a_phycap_parsing_thermal_trim`·`_pa_bias_trim`): 경로 A·B 의 절대 위치
pub const THM_TRIM_ADDR: [usize; 2] = [0x5DF, 0x5DC];
pub const PABIAS_TRIM_ADDR: [usize; 2] = [0x5DE, 0x5DB];
/// 보안 정보 위치 (`EFUSE_EXTERNALPN_ADDR_AX`)
pub const SEC_ADDR: usize = 0x5EC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EfuseErr {
    /// 한 바이트 읽기 시간 초과
    Timeout,
    /// 논리 지도 만들기 실패 (범위 밖)
    Logical,
}

/// 8852A 는 efuse 창을 따로 켤 필요가 없다 (`rtw89_enable_efuse_pwr_cut_ddv` 가 `RTL8852A` 면 곧바로 돌아옴)
pub fn ddv_enable<B: Bus>(_b: &mut B, _cv: u8) {}

pub fn ddv_disable<B: Bus>(_b: &mut B, _cv: u8) {}

/// 물리 efuse 한 바이트 (DDV: 디지털 efuse 창)
pub fn ddv_read<B: Bus>(b: &mut B, addr: usize) -> Result<u8, EfuseErr> {
    let ctl = ((addr as u32) << ffs(B_AX_EF_ADDR_MASK)) & B_AX_EF_ADDR_MASK;
    b.w32(R_AX_EFUSE_CTRL, ctl & !B_AX_EF_RDY);
    let v = b.poll32(R_AX_EFUSE_CTRL, 1, 20_000, |v| v & B_AX_EF_RDY != 0).map_err(|_| EfuseErr::Timeout)?;
    Ok(v as u8)
}

/// 논리 지도 만들기 (`rtw89_dump_logical_efuse_map`): 물리 지도의 (머리 2바이트 + 단어) 묶음을 논리 위치에 풀어 넣는다
pub fn logical_from_physical(phy: &[u8], log: &mut [u8]) -> Result<(), EfuseErr> {
    let physical_size = phy.len();
    let logical_size = log.len();
    let mut p = SEC_CTRL_SIZE;
    while p < physical_size - SEC_CTRL_SIZE {
        let (h1, h2) = (phy[p], phy[p + 1]);
        if h1 == 0xFF || h2 == 0xFF {
            break;
        }
        let blk = (((h2 & 0xF0) >> 4) | ((h1 & 0x0F) << 4)) as usize;
        let word_en = h2 & 0xF;
        p += 2;
        for i in 0..4 {
            if word_en & (1 << i) != 0 {
                continue;
            }
            let li = (blk << 3) + (i << 1);
            if p + 1 > physical_size - SEC_CTRL_SIZE - 1 || li + 1 > logical_size {
                return Err(EfuseErr::Logical);
            }
            log[li] = phy[p];
            log[li + 1] = phy[p + 1];
            p += 2;
        }
    }
    Ok(())
}

/// 읽은 내용에서 뽑은 값
#[derive(Clone, Copy, Default, Debug)]
pub struct EfuseInfo {
    pub mac: [u8; 6],
    pub rfe_type: u8,
    pub xtal_k: u8,
    pub country: [u8; 2],
    /// 열 보정·PA 바이어스 보정 (phycap, 원본 `rtw8852a_power_trim`): 0xFF = 빈칸
    pub thermal_trim: [u8; 2],
    pub pa_bias_trim: [u8; 2],
    /// 자동 읽기 성공 표시 (`R_AX_SYS_WL_EFUSE_CTRL` 의 `AUTOLOAD_SUS`)
    pub valid: bool,
    /// 송신 세기 관련 칸 (`txpwr::TxEfuse`) — 논리 지도를 못 만들었으면 `parsed = false`
    pub tx: crate::txpwr::TxEfuse,
}

/// `rtw89_efuse_read_fw_secure_ax` 의 판정: (b1, b2) 가 모두 0xFF 면 일반 칩. 아니면 보안 부팅 후보
/// (리눅스는 MSS 항목 해석이 맞아야 secure_boot 로 보지만, 1단계는 후보인 것만으로 알려 준다.)
pub fn secure_candidate(b1: u8, b2: u8) -> bool {
    !(b1 == 0xFF && b2 == 0xFF)
}

/// `rtw89_efuse_recognize_mss_info_v1` 의 가장 흔한 칸 + v0 의 `otp_key_info` 표로 "보안 부팅이 실제로 켜지는가"를 가린다.
/// MSS v1: `mss_dev_type = b1 & 0xF` 가 아는 값(0xF, 0xC, 0xA, 0x9, 0x6) 이면 켜짐, 8852B 의 (0xFF, 0x6E) 는 켜짐.
/// MSS v0: externalPN = 0xFF-b1, customer = 0xF-(b2&0xF), serial = 7-((b2>>4)&7) 가 표 {0,0,0}/{0,1,1} 에 맞으면 켜짐.
pub fn secure_boot(b1: u8, b2: u8) -> bool {
    if !secure_candidate(b1, b2) {
        return false;
    }
    if b1 == 0xFF && b2 == 0x6E {
        return true;
    }
    let ext_pn = 0xFFu8.wrapping_sub(b1);
    let customer = 0xFu8.wrapping_sub(b2 & 0xF);
    let serial = 0x7u8.wrapping_sub((b2 >> 4) & 0x7);
    let v0 = (ext_pn == 0 && customer == 0 && serial == 0) || (ext_pn == 0 && customer == 1 && serial == 1);
    let dev = b1 & 0xF;
    let v1 = matches!(dev, 0xF | 0xC | 0xA | 0x9 | 0x6);
    v0 || v1
}

/// 진행 단계
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    Phy,
    Phycap,
    Done,
}

/// efuse 읽기 한 판 (걸음 단위)
pub struct Efuse {
    phase: Phase,
    pos: usize,
    started: bool,
    pub phy: [u8; PHY_SIZE],
    pub phycap: [u8; PHYCAP_SIZE],
    pub info: EfuseInfo,
}

impl Default for Efuse {
    fn default() -> Self {
        Self::new()
    }
}

impl Efuse {
    pub fn new() -> Self {
        Self { phase: Phase::Idle, pos: 0, started: false, phy: [0; PHY_SIZE], phycap: [0; PHYCAP_SIZE], info: EfuseInfo::default() }
    }

    pub fn done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// 보안 두 바이트를 읽는다 (`rtw89_efuse_read_fw_secure_ax` — 켠 직후 한 번). 짧아서 한 번에.
    pub fn read_secure_bytes<B: Bus>(b: &mut B, cv: u8) -> Result<(u8, u8), EfuseErr> {
        ddv_enable(b, cv);
        let r = (|| Ok((ddv_read(b, SEC_ADDR)?, ddv_read(b, SEC_ADDR + 1)?)))();
        ddv_disable(b, cv);
        r
    }

    /// 한 걸음: 최대 `max_bytes` 바이트. 끝났으면 `Ok(true)`
    pub fn step<B: Bus>(&mut self, b: &mut B, cv: u8, max_bytes: usize) -> Result<bool, EfuseErr> {
        let mut left = max_bytes;
        loop {
            match self.phase {
                Phase::Idle => {
                    self.info.valid = b.r16(R_AX_SYS_WL_EFUSE_CTRL) & B_AX_AUTOLOAD_SUS as u16 != 0;
                    self.phase = Phase::Phy;
                    self.pos = 0;
                    self.started = false;
                }
                Phase::Phy | Phase::Phycap => {
                    let phycap = self.phase == Phase::Phycap;
                    let size = if phycap { PHYCAP_SIZE } else { PHY_SIZE };
                    if !self.started {
                        ddv_enable(b, cv);
                        self.started = true;
                    }
                    while self.pos < size {
                        if left == 0 {
                            return Ok(false);
                        }
                        let a = if phycap { PHYCAP_ADDR + self.pos } else { self.pos };
                        let v = match ddv_read(b, a) {
                            Ok(v) => v,
                            Err(e) => {
                                ddv_disable(b, cv);
                                return Err(e);
                            }
                        };
                        if phycap {
                            self.phycap[self.pos] = v;
                        } else {
                            self.phy[self.pos] = v;
                        }
                        self.pos += 1;
                        left -= 1;
                    }
                    ddv_disable(b, cv);
                    self.started = false;
                    self.pos = 0;
                    self.phase = if phycap { Phase::Done } else { Phase::Phycap };
                    if phycap {
                        self.finish();
                    }
                }
                Phase::Done => return Ok(true),
            }
        }
    }

    /// 읽은 것에서 값을 뽑는다 (논리 지도 → MAC·RFE·XTAL 보정·나라, phycap → 전력 보정)
    fn finish(&mut self) {
        let mut log = [0xFFu8; LOG_SIZE];
        let ok = logical_from_physical(&self.phy, &mut log).is_ok();
        if ok {
            self.info.mac.copy_from_slice(&log[LOG_MAC_PCIE..LOG_MAC_PCIE + 6]);
            self.info.rfe_type = log[LOG_RFE_TYPE];
            self.info.xtal_k = log[LOG_XTAL_K];
            self.info.country = [log[LOG_COUNTRY], log[LOG_COUNTRY + 1]];
            self.info.tx = crate::txpwr::TxEfuse::parse(&log);
        }
        for p in 0..2 {
            self.info.thermal_trim[p] = self.phycap[THM_TRIM_ADDR[p] - PHYCAP_ADDR];
            self.info.pa_bias_trim[p] = self.phycap[PABIAS_TRIM_ADDR[p] - PHYCAP_ADDR];
        }
    }
}

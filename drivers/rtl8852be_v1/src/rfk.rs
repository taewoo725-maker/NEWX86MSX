// made in Kim.T.W. 수정일 : 2026-12-19
//! 전파 교정(RFK) — 리눅스 `rtw8852b_rfk.c` 의 `rtw8852b_rck`·`rtw8852b_dack`·`rtw8852b_rx_dck`·`rtw8852b_iqk` 길 (2.4 GHz, 20 MHz, dbcc 끔, 경로 A·B 모두).
//! 8852B 의 교정은 **펌웨어 H2C 가 아니라 드라이버가 레지스터를 직접 쓰고** NCTL(교정 전용 회로)에 명령을 주고 완료 비트를 기다리는 방식이다
//! (`rtw89_fw_h2c_rf_*` 는 이 칩 교정에 쓰이지 않는다 — `RTW89.md` §6-4 표).
//!
//! **오래 막지 않는다**: 한 걸음은 레지스터 수십 번 + 최대 약 0.5 ms 의 짧은 확인뿐이고, 완료 비트(DRCK·ADDCK·DACK·NCTL 원샷·받기 모드)는 걸음을 나눠 시계로 기다린다.
//! 리눅스의 `read_poll_timeout_atomic(.., 10 ms)` 같은 긴 busy-wait 는 마감 시각으로 바꿨다. 일 하나(Init/Chan)는 1.5 초 안에 반드시 끝난다(넘으면 되돌리고 끝냄).
//! **교정이 실패·시간 초과해도 접속을 막지 않는다** — 리눅스도 완료를 못 봐도 계속 진행한다. 실패는 `fail_mask` 와 로그("RTW89.rfk ... fail=")로 남긴다.
//!
//! 하지 않은 것(이유는 `RTW89.md` §6-4): DPK(선형성 개선, 꺼 두면 DPD 우회 — 낮은 출력에선 없어도 동작), TSSI(전력 되먹임 — 켜지 않으면 전력은 BB 표 기본값),
//! `stop_sch_tx`(이 드라이버가 교정 중 보내는 프레임이 없어서 생략, 펌웨어 H2C 경유라 실기 확인 전), 5 GHz·40/80 MHz·MCC 표 번호(0 고정), 읽기만 하는 디버그 값 저장.
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.

use crate::io::Bus;
use crate::phy::{PhyIo, INV_RF_DATA, RFREG_MASK};
use crate::regs::*;
use crate::rfk_data::*;

/// 일 하나가 쓸 수 있는 최대 시간 (ms)
pub const JOB_MAX_MS: u32 = 1500;
/// `RTW8852B_IQK_VER`
const IQK_VER: u32 = 0x2a;
const ADDC_T_AVG: u32 = 100;
/// 2.4 GHz (`RTW89_BAND_2G`), 20 MHz (`RTW89_CHANNEL_WIDTH_20`)
const BAND_2G: u32 = 0;
const BW_20: u32 = 0;

/// 실패·시간 초과 표시 (`fail_mask`)
pub const F_RCK: u32 = 1 << 0;
pub const F_DRCK: u32 = 1 << 1;
pub const F_ADDCK0: u32 = 1 << 2;
pub const F_ADDCK1: u32 = 1 << 3;
pub const F_DACK: u32 = 1 << 4;
pub const F_WAITRX: u32 = 1 << 5;
pub const F_NCTL: u32 = 1 << 6;
pub const F_LOK: u32 = 1 << 7;
pub const F_TXK: u32 = 1 << 8;
pub const F_RXK: u32 = 1 << 9;
pub const F_JOB: u32 = 1 << 10;
pub const F_RFREAD: u32 = 1 << 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Idle,
    /// 켤 때 한 번: RCK → DACK → RX DCK
    Init,
    /// 채널을 맞춘 뒤: RX DCK → IQK
    Chan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    RxDck,
    Iqk,
}

/// NCTL 원샷이 끝난 뒤 이어 할 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Post {
    LokCoarse,
    LokVb1,
    LokFine,
    LokVb2,
    Txk(u8),
    Rxk(u8),
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pc {
    Idle,
    /// 경로가 받기 모드(≠2)가 될 때까지 (`_wait_rx_mode`, 경로당 5 ms)
    WaitRx(u8, Then),
    RckRun,
    DackStart,
    DrckWait,
    AddckWait(u8),
    DackWait(u8, bool),
    /// RX DCK: 경로 `.0` 의 1 ms 기다림 시작/끝
    RxDckBegin(u8),
    RxDckEnd(u8),
    IqkInit,
    IqkPathStart,
    Shot(Post),
}

/// 기다리는 조건
#[derive(Clone, Copy)]
enum Cond {
    Drck,
    Addck(u8),
    Dack(u8, bool),
    RxMode(u8),
    Nctl,
}

enum Wait {
    Done,
    Timeout,
    Pending,
}

pub struct Rfk {
    job: Job,
    pc: Pc,
    t0: u32,
    wake: u32,
    until: u32,
    path: u8,
    gp: u8,
    tryn: u8,
    ibias: u8,
    kfail: bool,
    shot_one: bool,
    ch: u8,
    // 임시 값
    rf_save: [u32; 2],
    dck_rf5: u32,
    dck_tune: u32,
    addck_d: [[u32; 2]; 2],
    bak_bb: [u32; 3],
    bak_rf: [u32; 11],
    cor_fail: [bool; 2],
    fin_fail: [bool; 2],
    tx_fail: [bool; 2],
    rx_fail: [bool; 2],
    nb_tx: [u32; 2],
    nb_rx: [u32; 2],
    iqk_times: u32,
    iqk_fail_cnt: u32,
    in_iqk: bool,
    in_dack: bool,
    /// RX DCK 가 RSV1·DCK_FINE 을 바꿔 둔 경로 (+1, 0 = 아님)
    in_rxdck: u8,
    /// 마지막으로 IQK 까지 끝낸 채널 (0 = 아직)
    pub cal_ch: u8,
    /// 이 일에서 실패·시간 초과한 곳 (비트는 `F_*`)
    pub fail_mask: u32,
    /// 끝낸 일 수 (시험용)
    pub jobs_done: u32,
    pub steps: u32,
}

impl Default for Rfk {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- 조각 (리눅스 함수 하나씩, 시험이 순서를 원본과 대조한다)

fn run_ops<B: Bus>(b: &mut B, t: &[Op]) {
    for o in t {
        match o.kind {
            OP_WRF => {
                b.rf_write(usize::from(o.path), o.addr, o.mask, o.data);
            }
            OP_WM => b.pw32_mask(o.addr, o.mask, o.data),
            OP_WS => b.pw32_set(o.addr, o.mask),
            OP_WC => b.pw32_clr(o.addr, o.mask),
            _ => b.delay_us(o.data),
        }
    }
}

/// `_set_dpd_backoff` (`rtw8852b_dpk_init`): OFDM 백오프 + 송신 배율이 44 이상이면 DPD 백오프를 BB 로 옮기고 0 으로 둔다
fn dpd_backoff<B: Bus>(b: &mut B) {
    let ofdm = b.pr32_mask(R_DPD_BF, B_DPD_BF_OFDM);
    let sca = b.pr32_mask(R_DPD_BF, B_DPD_BF_SCA);
    if ofdm.wrapping_add(sca) >= 44 && ofdm != INV_RF_DATA && sca != INV_RF_DATA {
        for path in 0..2u32 {
            b.pw32_mask(R_DPD_CH0A + (path << 8), B_DPD_CFG, 0x7f7f7f);
        }
    }
}

/// DPK 를 하지 않는 대신 `_dpk_force_bypass` → `_dpk_onoff(off)`: 두 경로 모두 DPD 를 끈다.
/// (`dpk->cur_idx` 는 0, `path_ok` 는 0 이라 값 = `_dpk_order_convert() << 1 | 0`)
fn dpk_bypass<B: Bus>(b: &mut B) -> bool {
    let order = b.pr32_mask(R_LDL_NORM, B_LDL_NORM_OP);
    if order == INV_RF_DATA {
        return true;
    }
    let val = 0x3u32 >> (order & 0x3);
    for path in 0..2u32 {
        b.pw32_mask(R_DPD_CH0A + (path << 8), MASKBYTE3, val << 1);
    }
    false
}

/// `_rck` (경로 하나). 완료 비트(최대 30 µs)를 못 보면 `true` (실패).
fn rck<B: Bus>(b: &mut B, path: usize) -> bool {
    let rf5 = b.rf_read(path, RR_RSV1, RFREG_MASK);
    b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
    b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
    b.rf_write(path, RR_RCKC, RFREG_MASK, 0x00240);
    let mut ok = false;
    for _ in 0..16 {
        if b.rf_read(path, RR_RCKS, 1 << 3) != 0 {
            ok = true;
            break;
        }
        b.delay_us(2);
    }
    let v = b.rf_read(path, RR_RCKC, RR_RCKC_CA);
    // 읽기가 실패(SWSI 가 안 비는 등)했으면 쓰레기 값을 되쓰지 않는다 (원본에는 없는 보호)
    let bad = v == INV_RF_DATA || rf5 == INV_RF_DATA;
    if !bad {
        b.rf_write(path, RR_RCKC, RFREG_MASK, v);
        b.rf_write(path, RR_RSV1, RFREG_MASK, rf5);
    }
    !ok || bad
}

fn afe_init<B: Bus>(b: &mut B) {
    b.w32(R_AX_PHYREG_SET, 0xf);
    run_ops(b, &AFE_INIT_DEFS);
}

fn drck_end<B: Bus>(b: &mut B) {
    b.pw32_mask(R_DRCK_V1, B_DRCK_V1_KICK, 0);
    b.pw32_mask(R_DRCK_FH, B_DRCK_LAT, 1);
    b.delay_us(1);
    b.pw32_mask(R_DRCK_FH, B_DRCK_LAT, 0);
    let d = b.pr32_mask(R_DRCK_RS, B_DRCK_RS_LPS);
    b.pw32_mask(R_DRCK_V1, B_DRCK_V1_SEL, 0);
    b.pw32_mask(R_DRCK_V1, B_DRCK_V1_CV, d);
}

/// `_check_addc`: 표 쓰기 + 100 번 읽기 (평균은 로그용이라 버린다)
fn check_addc<B: Bus>(b: &mut B, path: u8) {
    run_ops(b, if path == 0 { &CHECK_ADDC_DEFS_A[..] } else { &CHECK_ADDC_DEFS_B[..] });
    for _ in 0..ADDC_T_AVG {
        let _ = b.pr32(R_DBG32_D);
    }
}

fn check_dadc<B: Bus>(b: &mut B, path: u8) {
    run_ops(b, if path == 0 { &CHECK_DADC_EN_DEFS_A[..] } else { &CHECK_DADC_EN_DEFS_B[..] });
    check_addc(b, path);
    run_ops(b, if path == 0 { &CHECK_DADC_DIS_DEFS_A[..] } else { &CHECK_DADC_DIS_DEFS_B[..] });
}

/// `_addck` 의 S0 앞부분 (트리거까지)
fn addck_s0_pre<B: Bus>(b: &mut B) {
    b.pw32_mask(R_ADDCK0, B_ADDCK0_MAN, 0);
    b.pw32_mask(R_PATH1_SAMPL_DLY_T_V1, 0x30, 0);
    b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 1);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_ADCCLK, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0xf);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_EN, 0);
    b.pw32_mask(R_PATH0_SAMPL_DLY_T_V1, 1 << 1, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0x3);
    check_addc(b, 0);
    b.pw32_mask(R_ADDCK0, B_ADDCK0_TRG, 1);
    b.pw32_mask(R_ADDCK0, B_ADDCK0_TRG, 0);
    b.delay_us(1);
    b.pw32_mask(R_ADDCK0, B_ADDCK0, 1);
}

/// S0 뒷부분 + S1 앞부분 (트리거까지)
fn addck_s0_post_s1_pre<B: Bus>(b: &mut B) {
    check_addc(b, 0);
    b.pw32_mask(R_PATH0_SAMPL_DLY_T_V1, 1 << 1, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_EN, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0xc);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_ADCCLK, 1);
    b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0);
    b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 1);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_ADCCLK, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0xf);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_EN, 0);
    b.pw32_mask(R_PATH1_SAMPL_DLY_T_V1, 1 << 1, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0x3);
    check_addc(b, 1);
    b.pw32_mask(R_ADDCK1, B_ADDCK1_TRG, 1);
    b.pw32_mask(R_ADDCK1, B_ADDCK1_TRG, 0);
    b.delay_us(1);
    b.pw32_mask(R_ADDCK1, B_ADDCK1, 1);
}

fn addck_s1_post<B: Bus>(b: &mut B) {
    check_addc(b, 1);
    b.pw32_mask(R_PATH1_SAMPL_DLY_T_V1, 1 << 1, 0);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_EN, 1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0xc);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_ADCCLK, 1);
    b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 0);
}

fn dack_check_done<B: Bus>(b: &mut B, path: u8, part1: bool) -> bool {
    match (path, part1) {
        (0, true) => b.pr32_mask(R_DACK_S0P0, B_DACK_S0P0_OK) != 0 && b.pr32_mask(R_DACK_S0P1, B_DACK_S0P1_OK) != 0,
        (0, false) => b.pr32_mask(R_DACK_S0P2, B_DACK_S0P2_OK) != 0 && b.pr32_mask(R_DACK_S0P3, B_DACK_S0P3_OK) != 0,
        // 원본 S1 은 "둘 다 0 일 때만 미완" (S0 와 다름) — 그대로 옮김
        (_, true) => b.pr32_mask(R_DACK_S1P0, B_DACK_S1P0_OK) != 0 || b.pr32_mask(R_DACK_S1P1, B_DACK_S1P1_OK) != 0,
        (_, false) => b.pr32_mask(R_DACK10S, B_DACK_S1P2_OK) != 0 || b.pr32_mask(R_DACK11S, B_DACK_S1P3_OK) != 0,
    }
}

fn dack_backup_s0<B: Bus>(b: &mut B) {
    b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 1);
    for i in 0..16u32 {
        b.pw32_mask(R_DCOF0, B_DCOF0_V, i);
        let _ = b.pr32_mask(R_DACK_S0P2, B_DACK_S0M0);
        b.pw32_mask(R_DCOF8, B_DCOF8_V, i);
        let _ = b.pr32_mask(R_DACK_S0P3, B_DACK_S0M1);
    }
}

fn dack_backup_s1<B: Bus>(b: &mut B) {
    b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 1);
    for i in 0..16u32 {
        b.pw32_mask(R_DACK10, B_DACK10, i);
        let _ = b.pr32_mask(R_DACK10S, B_DACK10S);
        b.pw32_mask(R_DACK11, B_DACK11, i);
        let _ = b.pr32_mask(R_DACK11S, B_DACK11S);
    }
}

fn rx_dck_begin<B: Bus>(b: &mut B, path: usize) -> (u32, u32) {
    let rf5 = b.rf_read(path, RR_RSV1, RFREG_MASK);
    let tune = b.rf_read(path, RR_DCK, RR_DCK_FINE);
    b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
    b.rf_write(path, RR_DCK, RR_DCK_FINE, 0);
    b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
    b.rf_write(path, RR_DCK1, RR_DCK1_CLR, 0);
    b.rf_write(path, RR_DCK, RR_DCK_LV, 0);
    b.rf_write(path, RR_DCK, RR_DCK_LV, 1);
    (rf5, tune)
}

fn rx_dck_end<B: Bus>(b: &mut B, path: usize, rf5: u32, tune: u32) -> bool {
    if rf5 == INV_RF_DATA || tune == INV_RF_DATA {
        return true;
    }
    b.rf_write(path, RR_DCK, RR_DCK_FINE, tune);
    b.rf_write(path, RR_RSV1, RFREG_MASK, rf5);
    false
}

fn iqk_txclk<B: Bus>(b: &mut B) {
    b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 1);
    b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 1);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x1f);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x13);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0x0001);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0x0041);
}

/// `_iqk_rxclk_setting` (20 MHz 쪽)
fn iqk_rxclk<B: Bus>(b: &mut B) {
    b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 1);
    b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 1);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x0f);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x03);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0xa001);
    b.delay_us(1);
    b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0xa041);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_VAL, 0x1);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_ON, 0x1);
    b.pw32_mask(R_P1_RXCK, B_P1_RXCK_VAL, 0x1);
    b.pw32_mask(R_P1_RXCK, B_P1_RXCK_ON, 0x1);
    b.pw32_mask(R_UPD_CLK_ADC, B_UPD_CLK_ADC_ON, 0x1);
    b.pw32_mask(R_UPD_CLK_ADC, B_UPD_CLK_ADC_VAL, 0x0);
}

fn lok_res_table<B: Bus>(b: &mut B, path: usize, ibias: u32) {
    b.rf_write(path, RR_LUTWE, RFREG_MASK, 0x2);
    b.rf_write(path, RR_LUTWA, RFREG_MASK, 0x0);
    b.rf_write(path, RR_LUTWD0, RFREG_MASK, ibias);
    b.rf_write(path, RR_LUTWE, RFREG_MASK, 0x0);
    b.rf_write(path, RR_TXVBUF, RR_TXVBUF_DACEN, 0x1);
}

/// `_iqk_txk_setting` (2.4 GHz)
fn iqk_txk_setting<B: Bus>(b: &mut B, path: usize) {
    b.rf_write(path, RR_XALNA2, RR_XALNA2_SW2, 0x00);
    b.rf_write(path, RR_TXG1, RR_TXG1_ATT2, 0x0);
    b.rf_write(path, RR_TXG1, RR_TXG1_ATT1, 0x0);
    b.rf_write(path, RR_TXG2, RR_TXG2_ATT0, 0x1);
    b.rf_write(path, RR_TXGA, RR_TXGA_LOK_EXT, 0x0);
    b.rf_write(path, RR_LUTWE, RR_LUTWE_LOK, 0x1);
    b.rf_write(path, RR_LUTWA, RR_LUTWA_M1, 0x00);
    b.rf_write(path, RR_MOD, RR_MOD_IQK, 0x403e);
    b.delay_us(1);
}

/// `_iqk_rxk_setting` (2.4 GHz)
fn iqk_rxk_setting<B: Bus>(b: &mut B, path: usize) {
    b.rf_write(path, RR_MOD, RR_MOD_MASK, 0xc);
    b.rf_write(path, RR_RXK, RR_RXK_SEL2G, 0x1);
    let tmp = b.rf_read(path, RR_CFGCH, RFREG_MASK);
    if tmp != INV_RF_DATA {
        b.rf_write(path, RR_RSV4, RFREG_MASK, tmp);
    }
}

/// `_lok_finetune_check`: 실패면 `true`. 읽기 실패(INV)도 실패.
fn lok_finetune_check<B: Bus>(b: &mut B, path: usize) -> bool {
    let tmp = b.rf_read(path, RR_TXMO, RFREG_MASK);
    if tmp == INV_RF_DATA {
        return true;
    }
    let f = |v: u32, m: u32| (v & m) >> m.trailing_zeros();
    let (ci, cq) = (f(tmp, RR_TXMO_COI), f(tmp, RR_TXMO_COQ));
    let fail1 = !(2..=0x1d).contains(&ci) || !(2..=0x1d).contains(&cq);
    let v = b.rf_read(path, RR_LOKVB, RFREG_MASK);
    if v == INV_RF_DATA {
        return true;
    }
    let (vi, vq) = (f(v, RR_LOKVB_COI), f(v, RR_LOKVB_COQ));
    let fail2 = !(2..=0x3d).contains(&vi) || !(2..=0x3d).contains(&vq);
    fail1 | fail2
}

impl Rfk {
    pub const fn new() -> Self {
        Self {
            job: Job::Idle,
            pc: Pc::Idle,
            t0: 0,
            wake: 0,
            until: 0,
            path: 0,
            gp: 0,
            tryn: 0,
            ibias: 1,
            kfail: false,
            shot_one: false,
            ch: 0,
            rf_save: [0; 2],
            dck_rf5: 0,
            dck_tune: 0,
            addck_d: [[0; 2]; 2],
            bak_bb: [0; 3],
            bak_rf: [0; 11],
            cor_fail: [false; 2],
            fin_fail: [false; 2],
            tx_fail: [false; 2],
            rx_fail: [false; 2],
            nb_tx: [0; 2],
            nb_rx: [0; 2],
            iqk_times: 0,
            iqk_fail_cnt: 0,
            in_iqk: false,
            in_dack: false,
            in_rxdck: 0,
            cal_ch: 0,
            fail_mask: 0,
            jobs_done: 0,
            steps: 0,
        }
    }

    pub fn busy(&self) -> bool {
        self.pc != Pc::Idle
    }

    pub fn job(&self) -> Job {
        self.job
    }

    /// 다음 걸음을 해도 되는 시각 (`bus.ms()` 와 비교)
    pub fn wake(&self) -> u32 {
        self.wake
    }

    /// 켤 때 한 번 하는 교정을 시작한다 (리눅스 `rtw8852b_rfk_init` 의 RCK → DACK → RX DCK)
    pub fn start_init<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Init, ch);
        dpd_backoff(b);
        self.pc = Pc::RckRun;
    }

    /// 채널을 맞춘 뒤 하는 교정을 시작한다 (`rtw8852b_rfk_channel` 의 RX DCK → IQK; DPK·TSSI 는 하지 않음)
    pub fn start_chan<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Chan, ch);
        self.pc = Pc::WaitRx(0, Then::RxDck);
        self.begin_wait(b, 5);
    }

    fn begin<B: Bus>(&mut self, b: &mut B, job: Job, ch: u8) {
        self.job = job;
        self.ch = ch;
        self.t0 = b.ms();
        self.wake = self.t0;
        self.fail_mask = 0;
        self.in_iqk = false;
        self.in_dack = false;
        self.in_rxdck = 0;
        self.steps = 0;
    }

    fn begin_wait<B: Bus>(&mut self, b: &mut B, ms: u32) {
        self.until = b.ms().wrapping_add(ms + 1);
    }

    fn timed_out<B: Bus>(&self, b: &mut B) -> bool {
        (b.ms().wrapping_sub(self.until) as i32) > 0
    }

    fn check<B: Bus>(&self, b: &mut B, c: Cond) -> bool {
        match c {
            Cond::Drck => b.pr32_mask(R_DRCK_RS, B_DRCK_RS_DONE) != 0,
            Cond::Addck(0) => b.pr32_mask(R_ADDCKR0, 1) != 0,
            Cond::Addck(_) => b.pr32_mask(R_ADDCKR1, 1) != 0,
            Cond::Dack(p, part1) => dack_check_done(b, p, part1),
            Cond::RxMode(p) => b.rf_read(usize::from(p), RR_MOD, RR_MOD_MASK) != 2,
            Cond::Nctl => b.pr32_mask(0xbff8, MASKBYTE0) == 0x55,
        }
    }

    /// 조건을 짧게(최대 약 0.5 ms) 확인한다. 못 보면 마감을 본다.
    fn wait<B: Bus>(&mut self, b: &mut B, c: Cond) -> Wait {
        for i in 0..20 {
            if self.check(b, c) {
                return Wait::Done;
            }
            if i < 19 {
                b.delay_us(25);
            }
        }
        if self.timed_out(b) { Wait::Timeout } else { Wait::Pending }
    }

    /// 한 걸음. 일이 끝났으면(또는 할 일이 없으면) `true`.
    pub fn step<B: Bus>(&mut self, b: &mut B) -> bool {
        if self.pc == Pc::Idle {
            return true;
        }
        let now = b.ms();
        if (now.wrapping_sub(self.wake) as i32) < 0 {
            return false;
        }
        self.steps += 1;
        if now.wrapping_sub(self.t0) > JOB_MAX_MS {
            self.abort(b);
            return true;
        }
        self.run(b);
        self.pc == Pc::Idle
    }

    fn finish<B: Bus>(&mut self, b: &mut B) {
        let ms = b.ms().wrapping_sub(self.t0);
        if self.job == Job::Chan && self.fail_mask & (F_NCTL | F_LOK | F_TXK | F_RXK | F_JOB) == 0 {
            self.cal_ch = self.ch;
        }
        if self.job == Job::Chan && self.fail_mask & (F_NCTL | F_LOK | F_TXK | F_RXK | F_JOB) != 0 {
            // 교정이 안 맞았음 — 다음에 같은 채널에서 다시 해 보게 한다
            self.cal_ch = 0;
        }
        if self.job == Job::Chan && dpk_bypass(b) {
            self.fail_mask |= F_RFREAD;
        }
        crate::dnote!(*b, "RTW89.rfk job={:?} ch={} ms={} fail={:#x}{}", self.job, self.ch, ms, self.fail_mask, if self.fail_mask != 0 { " (교정 실패 — 접속은 계속)" } else { "" });
        self.jobs_done += 1;
        self.pc = Pc::Idle;
        self.job = Job::Idle;
    }

    /// 일이 1.5 초를 넘겼다 — 하던 교정이 바꿔 둔 레지스터를 되돌리고 끝낸다
    fn abort<B: Bus>(&mut self, b: &mut B) {
        self.fail_mask |= F_JOB;
        if self.in_iqk {
            // `_iqk_restore` 의 NCTL 쪽 → `_iqk_afebb_restore` → 백업 되돌리기
            b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0);
            self.iqk_restore(b);
        }
        if self.in_dack {
            // 교정이 끝났을 때의 AFE 값으로 되돌린다 (원본 `_addck`·`_dack` 의 맨 끝 줄)
            b.pw32_mask(R_ANAPAR, B_ANAPAR_EN, 1);
            b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0xc);
            b.pw32_mask(R_ANAPAR, B_ANAPAR_ADCCLK, 1);
            b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0);
            b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 0);
            for (p, v) in self.rf_save.into_iter().enumerate() {
                if v != INV_RF_DATA {
                    b.rf_write(p, RR_MOD, RFREG_MASK, v);
                } else {
                    self.fail_mask |= F_RFREAD;
                }
                b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
            }
            self.in_dack = false;
        }
        if self.in_rxdck != 0 {
            let p = usize::from(self.in_rxdck - 1);
            if self.dck_rf5 != INV_RF_DATA && self.dck_tune != INV_RF_DATA {
                b.rf_write(p, RR_DCK, RR_DCK_FINE, self.dck_tune);
                b.rf_write(p, RR_RSV1, RFREG_MASK, self.dck_rf5);
            } else {
                self.fail_mask |= F_RFREAD;
            }
            self.in_rxdck = 0;
        }
        self.finish(b);
    }

    /// IQK 가 바꾼 NCTL·RF·BB 를 모두 되돌린다 (정상 끝과 중단이 같이 씀)
    fn iqk_restore<B: Bus>(&mut self, b: &mut B) {
        let p = usize::from(self.path);
        b.pw32_mask(R_NCTL_RPT, MASKDWORD, 0);
        b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x80000000);
        b.pw32_mask(R_CFIR_SYS, B_IQK_RES_K, 0);
        b.pw32_mask(R_IQRSN, B_IQRSN_K1, 0);
        b.pw32_mask(R_IQRSN, B_IQRSN_K2, 0);
        b.rf_write(p, RR_LUTWE, RR_LUTWE_LOK, 0);
        b.rf_write(p, RR_LUTWE, RR_LUTWE_LOK, 0);
        b.rf_write(p, RR_MOD, RR_MOD_MASK, 0x3);
        b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
        b.rf_write(p, RR_BBDC, RR_BBDC_SEL, 1);
        for r in RESTORE_NONDBCC_PATH01.iter() {
            b.pw32_mask(r[0], r[1], r[2]);
        }
        for (i, r) in BACKUP_BB_REGS.iter().enumerate() {
            // 읽기 실패로 받은 0xFFFFFFFF 는 되쓰지 않는다
            if self.bak_bb[i] != INV_RF_DATA {
                b.pw32_mask(*r, MASKDWORD, self.bak_bb[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
        for (i, r) in BACKUP_RF_REGS.iter().enumerate() {
            if self.bak_rf[i] != INV_RF_DATA {
                b.rf_write(p, *r, RFREG_MASK, self.bak_rf[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
        self.in_iqk = false;
    }

    /// 시험 전용: 지금 하던 일을 중단 처리하고, 어느 교정이 레지스터를 바꿔 둔 상태인지 돌려준다
    #[cfg(test)]
    pub fn test_abort(&mut self, b: &mut impl Bus) -> (bool, bool, u8, [u32; 2]) {
        let st = (self.in_iqk, self.in_dack, self.in_rxdck, self.rf_save);
        if self.busy() {
            self.abort(b);
        }
        st
    }

    fn goto_wait_rx<B: Bus>(&mut self, b: &mut B, path: u8, then: Then) {
        self.pc = Pc::WaitRx(path, then);
        self.begin_wait(b, 5);
    }

    fn run<B: Bus>(&mut self, b: &mut B) {
        match self.pc {
            Pc::Idle => {}
            Pc::WaitRx(p, then) => match self.wait(b, Cond::RxMode(p)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_WAITRX;
                    }
                    if p == 0 {
                        self.goto_wait_rx(b, 1, then);
                    } else {
                        match then {
                            Then::RxDck => self.pc = Pc::RxDckBegin(0),
                            Then::Iqk => self.pc = Pc::IqkInit,
                        }
                    }
                }
            },
            Pc::RckRun => {
                for p in 0..2 {
                    if rck(b, p) {
                        self.fail_mask |= F_RCK;
                    }
                }
                self.pc = Pc::DackStart;
            }
            Pc::DackStart => {
                // `_dac_cal`
                self.in_dack = true;
                self.rf_save = [b.rf_read(0, RR_MOD, RFREG_MASK), b.rf_read(1, RR_MOD, RFREG_MASK)];
                afe_init(b);
                b.pw32_mask(R_DRCK_V1, B_DRCK_V1_KICK, 1);
                self.pc = Pc::DrckWait;
                self.begin_wait(b, 10);
            }
            Pc::DrckWait => match self.wait(b, Cond::Drck) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DRCK;
                    }
                    drck_end(b);
                    for p in 0..2 {
                        b.rf_write(p, RR_RSV1, RR_RSV1_RST, 0);
                    }
                    for p in 0..2 {
                        b.rf_write(p, RR_MOD, RFREG_MASK, 0x337e1);
                    }
                    addck_s0_pre(b);
                    self.pc = Pc::AddckWait(0);
                    self.begin_wait(b, 10);
                }
            },
            Pc::AddckWait(p) => match self.wait(b, Cond::Addck(p)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= if p == 0 { F_ADDCK0 } else { F_ADDCK1 };
                    }
                    if p == 0 {
                        addck_s0_post_s1_pre(b);
                        self.pc = Pc::AddckWait(1);
                        self.begin_wait(b, 10);
                    } else {
                        addck_s1_post(b);
                        self.addck_backup_reload(b);
                        for p in 0..2 {
                            b.rf_write(p, RR_MODOPT, RFREG_MASK, 0);
                        }
                        run_ops(b, &DACK_S0_1_DEFS);
                        self.pc = Pc::DackWait(0, true);
                        self.begin_wait(b, 10);
                    }
                }
            },
            Pc::DackWait(p, part1) => match self.wait(b, Cond::Dack(p, part1)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    match (p, part1) {
                        (0, true) => {
                            run_ops(b, &DACK_S0_2_DEFS);
                            self.pc = Pc::DackWait(0, false);
                            self.begin_wait(b, 10);
                        }
                        (0, false) => {
                            run_ops(b, &DACK_S0_3_DEFS);
                            dack_backup_s0(b);
                            b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0);
                            run_ops(b, &DACK_S1_1_DEFS);
                            self.pc = Pc::DackWait(1, true);
                            self.begin_wait(b, 10);
                        }
                        (_, true) => {
                            run_ops(b, &DACK_S1_2_DEFS);
                            self.pc = Pc::DackWait(1, false);
                            self.begin_wait(b, 10);
                        }
                        (_, false) => {
                            run_ops(b, &DACK_S1_3_DEFS);
                            check_dadc(b, 1);
                            dack_backup_s1(b);
                            b.pw32_mask(R_P1_DBGMOD, B_P1_DBGMOD_ON, 0);
                            for (p, v) in self.rf_save.into_iter().enumerate() {
                                if v != INV_RF_DATA {
                                    b.rf_write(p, RR_MOD, RFREG_MASK, v);
                                }
                            }
                            for p in 0..2 {
                                b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
                            }
                            self.in_dack = false;
                            // 이어서 RX DCK (`rtw8852b_rx_dck`: 받기 모드 확인 뒤)
                            self.goto_wait_rx(b, 0, Then::RxDck);
                        }
                    }
                }
            },
            Pc::RxDckBegin(p) => {
                let (rf5, tune) = rx_dck_begin(b, usize::from(p));
                self.dck_rf5 = rf5;
                self.dck_tune = tune;
                self.in_rxdck = p + 1;
                self.pc = Pc::RxDckEnd(p);
                self.wake = b.ms().wrapping_add(1);
            }
            Pc::RxDckEnd(p) => {
                self.in_rxdck = 0;
                if rx_dck_end(b, usize::from(p), self.dck_rf5, self.dck_tune) {
                    self.fail_mask |= F_RFREAD;
                }
                if p == 0 {
                    self.pc = Pc::RxDckBegin(1);
                } else if self.job == Job::Init {
                    self.finish(b);
                } else {
                    self.goto_wait_rx(b, 0, Then::Iqk);
                }
            }
            Pc::IqkInit => {
                b.pw32_mask(R_IQKINF, MASKDWORD, 0);
                self.path = 0;
                self.pc = Pc::IqkPathStart;
            }
            Pc::IqkPathStart => self.iqk_path_start(b),
            Pc::Shot(post) => match self.shot_poll(b) {
                None => {}
                Some(fail) => self.after_shot(b, post, fail),
            },
        }
    }

    fn addck_backup_reload<B: Bus>(&mut self, b: &mut B) {
        // `_addck_backup`
        b.pw32_mask(R_ADDCK0, B_ADDCK0, 0);
        self.addck_d[0][0] = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_A0);
        self.addck_d[0][1] = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_A1);
        b.pw32_mask(R_ADDCK1, B_ADDCK1, 0);
        self.addck_d[1][0] = b.pr32_mask(R_ADDCKR1, B_ADDCKR1_A0);
        self.addck_d[1][1] = b.pr32_mask(R_ADDCKR1, B_ADDCKR1_A1);
        // `_addck_reload`
        let d = self.addck_d;
        b.pw32_mask(R_ADDCK0D, B_ADDCK0D_VAL, d[0][0]);
        b.pw32_mask(R_ADDCK0, B_ADDCK0_VAL, d[0][1] >> 6);
        b.pw32_mask(R_ADDCK0D, B_ADDCK0D_VAL2, d[0][1] & 0x3f);
        b.pw32_mask(R_ADDCK0, B_ADDCK0_MAN, 0x3);
        b.pw32_mask(R_ADDCK1D, B_ADDCK1D_VAL, d[1][0]);
        b.pw32_mask(R_ADDCK1, B_ADDCK0_VAL, d[1][1] >> 6);
        b.pw32_mask(R_ADDCK1D, B_ADDCK1D_VAL2, d[1][1] & 0x3f);
        b.pw32_mask(R_ADDCK1, B_ADDCK1_MAN, 0x3);
    }

    // ------------------------------------------------------------ IQK
    /// `_iqk_one_shot` 의 앞 절반: 명령을 NCTL 에 준다
    fn kick<B: Bus>(&mut self, b: &mut B, kind: u8, post: Post) {
        let path = u32::from(self.path);
        let cmd = match kind {
            // ID_FLOK_COARSE
            1 => {
                b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 1);
                0x108 | (1 << (4 + path))
            }
            // ID_FLOK_FINE
            2 => {
                b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 1);
                0x208 | (1 << (4 + path))
            }
            // ID_FLOK_VBUFFER
            8 => {
                b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 1);
                0x308 | (1 << (4 + path))
            }
            // ID_TXK
            3 => {
                b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 0);
                0x008 | (1 << (path + 4)) | (((0x8 + BW_20) & 0xf) << 8)
            }
            // ID_RXK
            _ => {
                b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 1);
                0x008 | (1 << (path + 4)) | (((0xb + BW_20) & 0xf) << 8)
            }
        };
        b.pw32_mask(R_NCTL_CFG, MASKDWORD, cmd + 1);
        b.delay_us(1);
        self.shot_one = true;
        self.pc = Pc::Shot(post);
        self.begin_wait(b, 8);
    }

    /// `_iqk_check_cal` 의 기다림 + 뒤처리. 끝났으면 `Some(실패인가)`.
    fn shot_poll<B: Bus>(&mut self, b: &mut B) -> Option<bool> {
        let ok = match self.wait(b, Cond::Nctl) {
            Wait::Pending => return None,
            Wait::Done => true,
            Wait::Timeout => false,
        };
        b.delay_us(200);
        let mut fail = true;
        if ok {
            fail = b.pr32_mask(R_NCTL_RPT, B_NCTL_RPT_FLG) != 0;
        } else {
            self.fail_mask |= F_NCTL;
        }
        b.pw32_mask(R_NCTL_N1, MASKBYTE0, 0);
        if self.shot_one {
            b.pw32_mask(R_P0_RFCTM, B_P0_RFCTM_EN, 0);
        }
        Some(fail)
    }

    fn cfir(&self) -> u32 {
        R_CFIR_LUT + (u32::from(self.path) << 8)
    }

    fn txk_group_setup<B: Bus>(&mut self, b: &mut B) {
        let (p, gp) = (usize::from(self.path), usize::from(self.gp));
        b.rf_write(p, RR_TXIG, RR_TXIG_GR0, G_POWER_RANGE[gp]);
        b.rf_write(p, RR_TXIG, RR_TXIG_GR1, G_TRACK_RANGE[gp]);
        b.rf_write(p, RR_TXIG, RR_TXIG_TG, G_GAIN_BB[gp]);
        b.pw32_mask(R_KIP_IQP + (u32::from(self.path) << 8), MASKDWORD, G_ITQT[gp]);
        let c = self.cfir();
        b.pw32_mask(c, B_CFIR_LUT_SEL, 1);
        b.pw32_mask(c, B_CFIR_LUT_SET, 1);
        b.pw32_mask(c, B_CFIR_LUT_G2, 0);
        b.pw32_mask(c, B_CFIR_LUT_GP, u32::from(self.gp));
        b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0);
        self.kick(b, 3, Post::Txk(self.gp));
    }

    fn rxk_group_setup<B: Bus>(&mut self, b: &mut B) {
        let (p, gp) = (usize::from(self.path), usize::from(self.gp));
        b.rf_write(p, RR_MOD, RR_MOD_RGM, G_IDXRXGAIN[gp]);
        b.rf_write(p, RR_RXBB, RR_RXBB_C2G, G_IDXATTC2[gp]);
        b.rf_write(p, RR_RXBB, RR_RXBB_C1G, G_IDXATTC1[gp]);
        let c = self.cfir();
        b.pw32_mask(c, B_CFIR_LUT_SEL, 1);
        b.pw32_mask(c, B_CFIR_LUT_SET, 0);
        b.pw32_mask(c, B_CFIR_LUT_GP_V1, u32::from(self.gp));
        self.kick(b, 5, Post::Rxk(self.gp));
    }

    /// LOK 한 번(`_lok_res_table` + `_iqk_txk_setting` + `_iqk_lok` 앞부분) 하고 첫 원샷
    fn lok_try<B: Bus>(&mut self, b: &mut B) {
        let p = usize::from(self.path);
        lok_res_table(b, p, u32::from(self.ibias));
        iqk_txk_setting(b, p);
        b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x021);
        b.rf_write(p, RR_TXIG, RR_TXIG_GR0, 0x0);
        b.rf_write(p, RR_TXIG, RR_TXIG_GR1, 0x6);
        b.rf_write(p, RR_TXIG, RR_TXIG_TG, 0x0);
        b.pw32_mask(R_KIP_IQP + (u32::from(self.path) << 8), MASKDWORD, 0x9);
        self.kick(b, 1, Post::LokCoarse);
    }

    /// `_doiqk` 앞부분 → `_iqk_by_path` 의 LOK 첫 원샷까지
    fn iqk_path_start<B: Bus>(&mut self, b: &mut B) {
        let path = u32::from(self.path);
        let p = usize::from(self.path);
        self.iqk_times += 1;
        // `_iqk_get_ch_info`
        b.pw32_mask(R_IQKINF, B_IQKINF_VER, IQK_VER);
        b.pw32_mask(R_IQKCH, B_IQKCH_BAND << (path * 16), BAND_2G);
        b.pw32_mask(R_IQKCH, B_IQKCH_BW << (path * 16), BW_20);
        b.pw32_mask(R_IQKCH, B_IQKCH_CH << (path * 16), u32::from(self.ch));
        // 백업
        for (i, r) in BACKUP_BB_REGS.iter().enumerate() {
            self.bak_bb[i] = b.pr32_mask(*r, MASKDWORD);
        }
        for (i, r) in BACKUP_RF_REGS.iter().enumerate() {
            self.bak_rf[i] = b.rf_read(p, *r, RFREG_MASK);
        }
        self.in_iqk = true;
        // `_iqk_macbb_setting`
        for r in SET_NONDBCC_PATH01.iter() {
            b.pw32_mask(r[0], r[1], r[2]);
        }
        // `_iqk_preset` (표 번호 idx = 0)
        b.pw32_mask(R_COEF_SEL + (path << 8), B_COEF_SEL_IQC, 0);
        b.pw32_mask(R_CFIR_LUT + (path << 8), B_CFIR_LUT_G3, 0);
        b.rf_write(p, RR_RSV1, RR_RSV1_RST, 0);
        b.rf_write(p, RR_BBDC, RR_BBDC_SEL, 0);
        b.pw32_mask(R_NCTL_RPT, MASKDWORD, 0x80);
        b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x81ff010a);
        // `_iqk_by_path`
        iqk_txclk(b);
        self.tryn = 0;
        self.ibias = 1;
        self.lok_try(b);
    }

    fn after_shot<B: Bus>(&mut self, b: &mut B, post: Post, fail: bool) {
        let path = u32::from(self.path);
        let p = usize::from(self.path);
        let pi = p;
        match post {
            Post::LokCoarse => {
                self.cor_fail[pi] = fail;
                b.rf_write(p, RR_TXIG, RR_TXIG_TG, 0x12);
                b.pw32_mask(R_KIP_IQP + (path << 8), MASKDWORD, 0x24);
                self.kick(b, 8, Post::LokVb1);
            }
            Post::LokVb1 => {
                b.rf_write(p, RR_TXIG, RR_TXIG_TG, 0x0);
                b.pw32_mask(R_KIP_IQP + (path << 8), MASKDWORD, 0x9);
                b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x021);
                self.kick(b, 2, Post::LokFine);
            }
            Post::LokFine => {
                self.fin_fail[pi] = fail;
                b.rf_write(p, RR_TXIG, RR_TXIG_TG, 0x12);
                b.pw32_mask(R_KIP_IQP + (path << 8), MASKDWORD, 0x24);
                self.kick(b, 8, Post::LokVb2);
            }
            Post::LokVb2 => {
                let lok_fail = lok_finetune_check(b, p);
                if lok_fail && self.tryn + 1 < 3 {
                    self.tryn += 1;
                    self.ibias += 1;
                    self.lok_try(b);
                    return;
                }
                if lok_fail {
                    self.fail_mask |= F_LOK;
                }
                // TXK 그룹 0 부터
                self.kfail = false;
                self.gp = 0;
                self.txk_group_setup(b);
            }
            Post::Txk(gp) => {
                b.pw32_mask(R_IQKINF, 1 << (8 + u32::from(gp) + path * 4), u32::from(fail));
                self.kfail |= fail;
                if gp + 1 < 4 {
                    self.gp = gp + 1;
                    self.txk_group_setup(b);
                    return;
                }
                if self.kfail {
                    self.nb_tx[pi] = 0x40000002;
                    b.pw32_mask(R_IQK_RES + (path << 8), B_IQK_RES_TXCFIR, 0);
                    self.fail_mask |= F_TXK;
                } else {
                    self.nb_tx[pi] = 0x40000000;
                    b.pw32_mask(R_IQK_RES + (path << 8), B_IQK_RES_TXCFIR, 5);
                }
                self.tx_fail[pi] = self.kfail;
                // RX
                iqk_rxclk(b);
                iqk_rxk_setting(b, p);
                self.kfail = false;
                self.gp = 0;
                self.rxk_group_setup(b);
            }
            Post::Rxk(gp) => {
                b.pw32_mask(R_IQKINF, 1 << (16 + u32::from(gp) + path * 4), u32::from(fail));
                self.kfail |= fail;
                if gp + 1 < 4 {
                    self.gp = gp + 1;
                    self.rxk_group_setup(b);
                    return;
                }
                b.rf_write(p, RR_RXK, RR_RXK_SEL5G, 0);
                if self.kfail {
                    self.nb_rx[pi] = 0x40000002;
                    b.pw32_mask(R_IQK_RES + (path << 8), B_IQK_RES_RXCFIR, 0);
                    self.fail_mask |= F_RXK;
                } else {
                    self.nb_rx[pi] = 0x40000000;
                    b.pw32_mask(R_IQK_RES + (path << 8), B_IQK_RES_RXCFIR, 5);
                }
                self.rx_fail[pi] = self.kfail;
                self.iqk_info(b);
                // `_iqk_restore`
                b.pw32_mask(R_TXIQC + (path << 8), MASKDWORD, self.nb_tx[pi]);
                b.pw32_mask(R_RXIQC + (path << 8), MASKDWORD, self.nb_rx[pi]);
                b.pw32_mask(R_NCTL_CFG, MASKDWORD, 0x00000e19 + (path << 4));
                self.shot_one = false;
                self.pc = Pc::Shot(Post::Restore);
                self.begin_wait(b, 8);
            }
            Post::Restore => {
                b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0x00);
                self.iqk_restore(b);
                if self.path == 0 {
                    // 경로 B (`_iqk` 의 RF_AB)
                    self.path = 1;
                    self.pc = Pc::IqkPathStart;
                } else {
                    self.finish(b);
                }
            }
        }
    }

    /// `_iqk_info_iqk`: 결과 기록용 레지스터
    fn iqk_info<B: Bus>(&mut self, b: &mut B) {
        let path = u32::from(self.path);
        let pi = usize::from(self.path);
        b.pw32_mask(R_IQKINF, B_IQKINF_FCOR << (path * 4), u32::from(self.cor_fail[pi]));
        b.pw32_mask(R_IQKINF, B_IQKINF_FFIN << (path * 4), u32::from(self.fin_fail[pi]));
        b.pw32_mask(R_IQKINF, B_IQKINF_FTX << (path * 4), u32::from(self.tx_fail[pi]));
        b.pw32_mask(R_IQKINF, B_IQKINF_F_RX << (path * 4), u32::from(self.rx_fail[pi]));
        b.pw32_mask(R_IQKINF2, B_IQKINF2_KCNT, self.iqk_times);
        if b.pr32_mask(R_IQKINF, B_IQKINF_FAIL << (path * 4)) != 0 {
            self.iqk_fail_cnt += 1;
        }
        b.pw32_mask(R_IQKINF2, B_IQKINF2_FCNT << (path * 4), self.iqk_fail_cnt);
    }
}

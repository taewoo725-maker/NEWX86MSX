// made in Kim.T.W. 수정일 : 2026-12-20
//! 전파 교정(RFK) — 리눅스 `rtw8851b_rfk.c` 의 `rtw8851b_dpk_init`·`rtw8851b_aack`·`rtw8851b_rck`·`rtw8851b_dack`·`rtw8851b_rx_dck`·`rtw8851b_iqk` 길
//! (RTL8851B 는 RF 경로 하나(1x1, 경로 A), 2.4 GHz, 20 MHz, 광대역(NB 아님) IQK).
//! 8851B 의 교정은 **펌웨어 H2C 가 아니라 드라이버가 레지스터를 직접 쓰고** NCTL(교정 전용 회로)에 명령을 주고 완료 비트를 기다리는 방식이다.
//! 8852B 와 순서·표·레지스터 값이 다르다(DACK 은 경로 하나에 "다시 올리기" 방식, IQK 는 LOK 10 칸 × 2 + TXK 한 그룹 + RXK 네 그룹, 중간 표가 다름).
//!
//! **오래 막지 않는다**: 한 걸음은 레지스터 수십 번 + 최대 약 0.5 ms 의 짧은 확인뿐이고, 완료 비트(AACK·DRCK·ADDCK·DACK·RX DCK·NCTL 원샷·받기 모드)는 걸음을 나눠 시계로 기다린다.
//! 리눅스의 `read_poll_timeout_atomic(.., 10 ms)` 같은 긴 busy-wait 는 마감 시각으로 바꿨다. 일 하나(Init/Chan)는 1.5 초 안에 반드시 끝난다(넘으면 되돌리고 끝냄).
//! **교정이 실패·시간 초과해도 접속을 막지 않는다** — 리눅스도 완료를 못 봐도 계속 진행한다. 실패는 `fail_mask` 와 로그("RTW89.rfk ... fail=")로 남긴다.
//!
//! 하지 않은 것: DPK(선형성 개선) — 대신 `_dpk_onoff(off)` 가 하는 일(DPD 켬 비트를 0 으로)만 한다. 8851B 원본에는 8852B 의 `_dpk_force_bypass` 같은 함수가 없고,
//! DPK 가 성공하지 못하면(`path_ok = 0`) `_dpk_cal_select` 가 이 쓰기로 끝난다. TSSI(전력 되먹임, 켜지 않으면 `is_tssi_mode = false`), `stop_sch_tx`(이 드라이버가 교정 중 보내는 프레임이 없음),
//! 블루투스 알림(`rtw89_btc_ntfy_*`), 5 GHz·40/80 MHz 가지, NB IQK, `_iqk_sram` 의 읽기 덤프(로그용 읽기 320 번 — 색인 쓰기만 하고 아무 데도 쓰이지 않음), `lck`(rfk_init 은 열 저장만 부름), 디버그 읽기.
//! 원본: Copyright(c) 2022-2023 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.

use crate::io::{Bus, RegIo};
use crate::phy::{PhyIo, INV_RF_DATA, RFREG_MASK};
use crate::regs::*;
use crate::rfk_data::*;

/// 일 하나가 쓸 수 있는 최대 시간 (ms)
pub const JOB_MAX_MS: u32 = 1500;
/// 20 MHz (`RTW89_CHANNEL_WIDTH_20`)
const BW_20: u32 = 0;
/// `enum dac_ck` 의 `DAC_960M`, `enum adc_ck` 의 `ADC_960M`·`ADC_1920M`
const DAC_960M: u32 = 7;
const ADC_960M: u32 = 2;
const ADC_1920M: u32 = 3;
/// `rtw8851b_dpk_init` → `rtw8851b_by_rate_dpd` 가 쓰는 값
const BY_RATE_DPD: u32 = 0x21861;
/// 원샷 완료를 보는 BB 주소 (`0xbff8` 의 낮은 바이트가 `0x55`)
const NCTL_DONE_ADDR: u32 = 0xbff8;

/// 실패·시간 초과 표시 (`fail_mask`)
pub const F_RCK: u32 = 1 << 0;
pub const F_DRCK: u32 = 1 << 1;
pub const F_ADDCK: u32 = 1 << 2;
pub const F_DADCK: u32 = 1 << 3;
pub const F_DACK: u32 = 1 << 4;
pub const F_WAITRX: u32 = 1 << 5;
pub const F_NCTL: u32 = 1 << 6;
pub const F_LOK: u32 = 1 << 7;
pub const F_TXK: u32 = 1 << 8;
pub const F_RXK: u32 = 1 << 9;
pub const F_JOB: u32 = 1 << 10;
pub const F_RFREAD: u32 = 1 << 11;
pub const F_AACK: u32 = 1 << 12;
pub const F_RXDCK: u32 = 1 << 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Idle,
    /// 켤 때 한 번: DPD 백오프 설정 → AACK → RCK → DACK → RX DCK
    Init,
    /// 채널을 맞춘 뒤: RX DCK → IQK (→ DPD 끄기)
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
    /// `_iqk_2g_lok` 의 한 칸에서 첫 번째(0x109) · 두 번째(0x309) 명령
    LokA,
    LokB,
    /// `_txk_2g_group_sel`: NBTXK → TXK
    TxNb,
    TxK,
    /// `_rxk_2g_group_sel`: RXAGC → NBRXK → RXK
    RxAgc,
    RxNb,
    RxK,
    /// `_iqk_restore` 의 NCTL 복원 명령(0x1219)
    Restore,
}

/// `enum rtw8851b_iqk_type` 중 이 길(2.4 GHz, 광대역)이 쓰는 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    NbTxk,
    Txk,
    RxAgc,
    NbRxk,
    Rxk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pc {
    Idle,
    /// 경로 A 가 받기 모드(≠2)가 될 때까지 (`_wait_rx_mode`, 5 ms)
    WaitRx(Then),
    AackStart,
    AackWait,
    RckRun,
    DackStart,
    DrckWait,
    AddckWait,
    DackWait,
    DackBackup,
    DadckWait,
    RxDckBegin,
    RxDckWait,
    RxDckEnd,
    IqkStart,
    Shot(Post),
}

/// 기다리는 조건
#[derive(Clone, Copy)]
enum Cond {
    Aack,
    Drck,
    Addck,
    Dack,
    RxMode,
    RxDck,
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
    /// 그룹·칸 번호 (LOK 칸 / TXK 그룹 / RXK 그룹)
    idx: u8,
    /// AACK 재시도 번호
    rek: u8,
    lok_fail: bool,
    shot_one: bool,
    ch: u8,
    // 임시 값
    /// AACK 이 건드린 RF 값 (RSV1 = `tmp05`, LCK_TRG = `tmpd3`)
    aack_save: [u32; 2],
    /// DACK 시작 때의 RF 0x00 (끝낼 때·중단할 때 되돌림)
    rf_save: u32,
    /// RX DCK 가 바꾼 RSV1
    dck_rf5: u32,
    addck_d: [u32; 2],
    msbk_d: [[u8; 16]; 2],
    biask_d: [u32; 2],
    dadck_d: [u8; 2],
    bak_bb: [u32; 7],
    bak_rf: [u32; 8],
    nb_tx: u32,
    nb_rx: u32,
    in_aack: bool,
    in_iqk: bool,
    in_dack: bool,
    in_rxdck: bool,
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

/// `rtw8851b_dpk_init` → `rtw8851b_by_rate_dpd`: MAC 의 CFIR 비율별 값
fn by_rate_dpd<B: Bus>(b: &mut B) {
    b.mask32(R_AX_PWR_SWING_OTHER_CTRL0, B_AX_CFIR_BY_RATE_OFF_MASK, BY_RATE_DPD);
}

/// DPK 를 하지 않는 대신 `_dpk_onoff(path A, off)`: `val = is_dpk_enable * !off * path_ok` 이고 `path_ok` 는 `_dpk_init` 이 0 으로 둔 채라 DPD 켬 비트가 0 이 된다.
/// (`kidx = dpk->cur_idx[A] = 0`)
fn dpk_off<B: Bus>(b: &mut B) {
    b.pw32_mask(R_DPD_CH0A, 0xf000_0000, 0);
}

/// `_rck` (경로 A). 완료 비트(최대 30 µs)를 못 보면 `true` (실패).
fn rck<B: Bus>(b: &mut B) -> bool {
    let path = 0;
    let rf5 = b.rf_read(path, RR_RSV1, RFREG_MASK);
    b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
    b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
    b.rf_write(path, RR_RCKC, RFREG_MASK, 0x00240);
    let mut done = false;
    for _ in 0..16 {
        if b.rf_read(path, RR_RCKS, 1 << 3) != 0 {
            done = true;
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
    !done || bad
}

/// `_txck_force(path A, true, ck)`
fn txck_force<B: Bus>(b: &mut B, ck: u32) {
    b.pw32_mask(R_P0_RXCK, B_P0_TXCK_ON, 0);
    b.pw32_mask(R_P0_RXCK, B_P0_TXCK_VAL, ck);
    b.pw32_mask(R_P0_RXCK, B_P0_TXCK_ON, 1);
}

/// `_rxck_force(path A, true, ck)`: 960M 이면 앞 표, 아니면(1920M) 뒤 표
fn rxck_force<B: Bus>(b: &mut B, ck: u32) {
    const CK960: [u32; 7] = [0x8, 0x2, 0x2, 0x4, 0xf, 0xa, 0x92];
    const CK1920: [u32; 7] = [0x9, 0x0, 0x0, 0x3, 0xf, 0xa, 0x49];
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_ON, 0);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_VAL, ck);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_ON, 1);
    let d = if ck == ADC_960M { &CK960 } else { &CK1920 };
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_CTL, d[0]);
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_EN, d[1]);
    b.pw32_mask(R_P0_CFCH_BW0, B_P0_CFCH_BW0, d[2]);
    b.pw32_mask(R_P0_CFCH_BW1, B_P0_CFCH_BW1, d[3]);
    b.pw32_mask(R_DRCK, B_DRCK_MUL, d[4]);
    b.pw32_mask(R_ADCMOD, B_ADCMOD_LP, d[5]);
    b.pw32_mask(R_P0_RXCK, B_P0_RXCK_ADJ, d[6]);
}

/// 값이 읽기 실패 표시가 아닌가
fn ok(v: u32) -> bool {
    v != INV_RF_DATA
}

/// `_iqk_sram` 중 값이 남는 쓰기: 준비 5 줄(색인 쓰기 전)과 끝의 0 으로 되돌리기 2 줄. 색인 쓰기와 읽기는 로그용이라 뺀다.
fn iqk_sram<B: Bus>(b: &mut B) {
    b.pw32_mask(R_KIP_RPT1, MASKDWORD, 0x0002_0000);
    b.pw32_mask(R_MDPK_RX_DCK, MASKDWORD, 0x8000_0000);
    b.pw32_mask(R_SRAM_IQRX2, MASKDWORD, 0x0000_0080);
    b.pw32_mask(R_SRAM_IQRX, MASKDWORD, 0x0001_0000);
    b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x009);
    b.pw32_mask(R_SRAM_IQRX2, MASKDWORD, 0);
    b.pw32_mask(R_SRAM_IQRX, MASKDWORD, 0);
}

/// `_iqk_one_shot` 의 앞 절반(명령 준비): 명령값(+1 하기 전)을 돌려준다
fn one_shot_cmd<B: Bus>(b: &mut B, id: Id) -> u32 {
    match id {
        Id::Txk => {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0);
            0x008 | (1 << 4) | (((0x8 + BW_20) & 0xf) << 8)
        }
        Id::RxAgc => {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 1);
            0x708 | (1 << 4)
        }
        Id::Rxk => {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 1);
            0x008 | (1 << 4) | (((0xc + BW_20) & 0xf) << 8)
        }
        Id::NbTxk => {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x11);
            0x408 | (1 << 4)
        }
        Id::NbRxk => {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 1);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_RXT, 0x011);
            0x608 | (1 << 4)
        }
    }
}

impl Rfk {
    pub const fn new() -> Self {
        Self {
            job: Job::Idle,
            pc: Pc::Idle,
            t0: 0,
            wake: 0,
            until: 0,
            idx: 0,
            rek: 0,
            lok_fail: false,
            shot_one: false,
            ch: 0,
            aack_save: [0; 2],
            rf_save: 0,
            dck_rf5: 0,
            addck_d: [0; 2],
            msbk_d: [[0; 16]; 2],
            biask_d: [0; 2],
            dadck_d: [0; 2],
            bak_bb: [0; 7],
            bak_rf: [0; 8],
            nb_tx: 0,
            nb_rx: 0,
            in_aack: false,
            in_iqk: false,
            in_dack: false,
            in_rxdck: false,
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

    /// 켤 때 한 번 하는 교정을 시작한다 (리눅스 `rtw8851b_rfk_init` 의 dpk_init → AACK → RCK → DACK → RX DCK; `lck_init` 은 열 저장뿐이라 칩에 하는 일이 없음)
    pub fn start_init<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Init, ch);
        by_rate_dpd(b);
        self.pc = Pc::AackStart;
    }

    /// 채널을 맞춘 뒤 하는 교정을 시작한다 (`rtw8851b_rfk_channel` 의 RX DCK → IQK; TSSI·DPK 는 하지 않음)
    pub fn start_chan<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Chan, ch);
        self.goto_wait_rx(b, Then::RxDck);
    }

    fn begin<B: Bus>(&mut self, b: &mut B, job: Job, ch: u8) {
        self.job = job;
        self.ch = ch;
        self.t0 = b.ms();
        self.wake = self.t0;
        self.fail_mask = 0;
        self.in_aack = false;
        self.in_iqk = false;
        self.in_dack = false;
        self.in_rxdck = false;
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
            Cond::Aack => {
                let v = b.rf_read(0, 0xd0, 1 << 16);
                v != 0 && ok(v)
            }
            Cond::Drck => b.pr32_mask(R_DRCK_RES, B_DRCK_POL) != 0,
            Cond::Addck => b.pr32_mask(R_ADDCKR0, 1) != 0,
            Cond::Dack => {
                b.pr32_mask(R_DACK_S0P0, B_DACK_S0P0_OK) != 0
                    && b.pr32_mask(R_DACK_S0P1, B_DACK_S0P1_OK) != 0
                    && b.pr32_mask(R_DACK_S0P2, B_DACK_S0P2_OK) != 0
                    && b.pr32_mask(R_DACK_S0P3, B_DACK_S0P3_OK) != 0
            }
            Cond::RxMode => b.rf_read(0, RR_MOD, RR_MOD_MASK) != 2,
            Cond::RxDck => {
                let v = b.rf_read(0, RR_DCK, 1 << 8);
                v != 0 && ok(v)
            }
            Cond::Nctl => b.pr32_mask(NCTL_DONE_ADDR, MASKBYTE0) == 0x55,
        }
    }

    /// 조건을 짧게(최대 약 0.5 ms) 확인한다. 못 보면 마감을 본다.
    fn wait<B: Bus>(&mut self, b: &mut B, c: Cond) -> Wait {
        // RF 읽기는 한 번에 수십 µs 걸릴 수 있어(SWSI) 횟수를 줄여 한 걸음을 짧게 둔다
        let n = if matches!(c, Cond::Aack | Cond::RxMode | Cond::RxDck) { 6 } else { 20 };
        for i in 0..n {
            if self.check(b, c) {
                return Wait::Done;
            }
            if i + 1 < n {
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
        if self.job == Job::Chan {
            if self.fail_mask & (F_NCTL | F_LOK | F_TXK | F_RXK | F_JOB | F_RFREAD) == 0 {
                self.cal_ch = self.ch;
            } else {
                // 교정이 안 맞았음 — 다음에 같은 채널에서 다시 해 보게 한다
                self.cal_ch = 0;
            }
            dpk_off(b);
        }
        crate::dnote!(*b, "RTW89.rfk job={:?} ch={} ms={} fail={:#x}{}", self.job, self.ch, ms, self.fail_mask, if self.fail_mask != 0 { " (교정 실패 — 접속은 계속)" } else { "" });
        self.jobs_done += 1;
        self.pc = Pc::Idle;
        self.job = Job::Idle;
    }

    /// 일이 1.5 초를 넘겼다 — 하던 교정이 바꿔 둔 레지스터를 되돌리고 끝낸다
    fn abort<B: Bus>(&mut self, b: &mut B) {
        self.fail_mask |= F_JOB;
        if self.in_aack {
            if ok(self.aack_save[0]) && ok(self.aack_save[1]) {
                b.rf_write(0, RR_RSV1, RFREG_MASK, self.aack_save[0]);
                b.rf_write(0, RR_LCK_TRG, RFREG_MASK, self.aack_save[1]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
            b.rf_write(0, RR_VCI, RR_VCI_ON, 0);
            self.in_aack = false;
        }
        if self.in_iqk {
            // 돌고 있을 수 있는 NCTL 명령을 끊고 → `_iqk_restore` 의 뒷부분 → `_iqk_afebb_restore` → 백업 되돌리기
            b.pw32_mask(R_NCTL_N1, MASKBYTE0, 0);
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0);
            self.iqk_tail(b);
        }
        if self.in_dack {
            // 교정이 끝났을 때의 값으로 되돌린다 (원본 `_dack_s0`·`_new_dadck`·`_dac_cal` 의 맨 끝 줄들)
            b.pw32_mask(R_ADDCK0, B_ADDCK0_RST, 0);
            b.pw32_mask(R_DRCK, B_DRCK_IDLE, 0);
            run_ops(b, &DACK_S0_2_DEFS);
            b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0);
            run_ops(b, &DADCK_POST_DEFS);
            if ok(self.rf_save) {
                b.rf_write(0, RR_MOD, RFREG_MASK, self.rf_save);
            } else {
                self.fail_mask |= F_RFREAD;
            }
            b.rf_write(0, RR_RSV1, RR_RSV1_RST, 1);
            self.in_dack = false;
        }
        if self.in_rxdck {
            b.rf_write(0, RR_DCK, RR_DCK_LV, 0);
            if ok(self.dck_rf5) {
                b.rf_write(0, RR_RSV1, RFREG_MASK, self.dck_rf5);
            } else {
                self.fail_mask |= F_RFREAD;
            }
            self.in_rxdck = false;
        }
        self.finish(b);
    }

    /// `_iqk_restore` 의 NCTL 명령 뒤 + `_iqk_afebb_restore` + 백업 되돌리기 (정상 끝과 중단이 같이 씀)
    fn iqk_tail<B: Bus>(&mut self, b: &mut B) {
        b.rf_write(0, RR_LUTWE, RR_LUTWE_LOK, 0);
        b.rf_write(0, RR_LUTDBG, RR_LUTDBG_TIA, 0);
        b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0x00);
        b.pw32_mask(R_NCTL_RPT, MASKDWORD, 0);
        b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x80000000);
        run_ops(b, &IQK_AFEBB_RESTORE_DEFS);
        for (i, r) in BACKUP_BB_REGS.iter().enumerate() {
            // 읽기 실패로 받은 0xFFFFFFFF 는 되쓰지 않는다
            if ok(self.bak_bb[i]) {
                b.pw32_mask(*r, MASKDWORD, self.bak_bb[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
        for (i, r) in BACKUP_RF_REGS.iter().enumerate() {
            if ok(self.bak_rf[i]) {
                b.rf_write(0, *r, RFREG_MASK, self.bak_rf[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
        self.in_iqk = false;
    }

    /// 시험 전용: 지금 하던 일을 중단 처리하고, 어느 교정이 레지스터를 바꿔 둔 상태인지 (AACK, IQK, DACK, RX DCK) 와
    /// 그때의 저장값(DACK 의 RF 0x00, AACK 의 RSV1·LCK_TRG, RX DCK 의 RSV1)을 돌려준다
    #[cfg(test)]
    pub fn test_abort(&mut self, b: &mut impl Bus) -> ((bool, bool, bool, bool), u32, [u32; 2], u32) {
        let st = (self.in_aack, self.in_iqk, self.in_dack, self.in_rxdck);
        let sv = (self.rf_save, self.aack_save, self.dck_rf5);
        if self.busy() {
            self.abort(b);
        }
        (st, sv.0, sv.1, sv.2)
    }

    fn goto_wait_rx<B: Bus>(&mut self, b: &mut B, then: Then) {
        self.pc = Pc::WaitRx(then);
        self.begin_wait(b, 5);
    }

    fn run<B: Bus>(&mut self, b: &mut B) {
        match self.pc {
            Pc::Idle => {}
            Pc::WaitRx(then) => match self.wait(b, Cond::RxMode) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_WAITRX;
                    }
                    self.pc = match then {
                        Then::RxDck => Pc::RxDckBegin,
                        Then::Iqk => Pc::IqkStart,
                    };
                }
            },
            Pc::AackStart => {
                // `rtw8851b_aack` 앞부분
                self.aack_save = [b.rf_read(0, RR_RSV1, RFREG_MASK), b.rf_read(0, RR_LCK_TRG, RFREG_MASK)];
                self.in_aack = true;
                b.rf_write(0, RR_MOD, RR_MOD_MASK, 0x3);
                b.rf_write(0, RR_RSV1, RFREG_MASK, 0x0);
                b.rf_write(0, RR_LCK_TRG, RR_LCK_ST, 0x0);
                self.rek = 0;
                self.aack_try(b);
            }
            Pc::AackWait => match self.wait(b, Cond::Aack) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_AACK;
                    }
                    b.rf_write(0, RR_VCI, RR_VCI_ON, 0x1);
                    let mut all = true;
                    for i in 0..4u32 {
                        b.rf_write(0, RR_VCO, RR_VCO_SEL, i);
                        let v = b.rf_read(0, RR_IBD, RR_IBD_VAL);
                        // 읽기 실패 값은 "0 이 아님" 으로 세지 않는다
                        if v == 0 || !ok(v) {
                            all = false;
                        }
                    }
                    b.rf_write(0, RR_VCI, RR_VCI_ON, 0x0);
                    self.rek += 1;
                    if all || self.rek >= 4 {
                        if ok(self.aack_save[0]) && ok(self.aack_save[1]) {
                            b.rf_write(0, RR_RSV1, RFREG_MASK, self.aack_save[0]);
                            b.rf_write(0, RR_LCK_TRG, RFREG_MASK, self.aack_save[1]);
                        } else {
                            self.fail_mask |= F_RFREAD;
                        }
                        self.in_aack = false;
                        self.pc = Pc::RckRun;
                    } else {
                        self.aack_try(b);
                    }
                }
            },
            Pc::RckRun => {
                if rck(b) {
                    self.fail_mask |= F_RCK;
                }
                self.pc = Pc::DackStart;
            }
            Pc::DackStart => {
                // `_dac_cal` + `_drck` 앞부분
                self.in_dack = true;
                self.rf_save = b.rf_read(0, RR_MOD, RFREG_MASK);
                b.pw32_mask(R_DRCK, B_DRCK_IDLE, 1);
                b.pw32_mask(R_DRCK, B_DRCK_EN, 1);
                self.pc = Pc::DrckWait;
                self.begin_wait(b, 10);
            }
            Pc::DrckWait => match self.wait(b, Cond::Drck) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DRCK;
                    }
                    // `_drck` 뒷부분
                    b.pw32_mask(R_DRCK, B_DRCK_EN, 0);
                    b.pw32_mask(R_DRCK_FH, B_DRCK_LAT, 1);
                    b.delay_us(1);
                    b.pw32_mask(R_DRCK_FH, B_DRCK_LAT, 0);
                    let d = b.pr32_mask(R_DRCK_RES, 0x7c00);
                    b.pw32_mask(R_DRCK, B_DRCK_IDLE, 0);
                    b.pw32_mask(R_DRCK, B_DRCK_VAL, d);
                    // `_dack_manual_off` 와 RF 준비, `_addck` 앞부분
                    run_ops(b, &DACK_MANUAL_OFF_DEFS);
                    b.rf_write(0, RR_MOD, RFREG_MASK, 0x337e1);
                    b.rf_write(0, RR_RSV1, RR_RSV1_RST, 0x0);
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_RST, 1);
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_EN, 1);
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_EN, 0);
                    b.delay_us(1);
                    b.pw32_mask(R_ADDCK0, B_ADDCK0, 1);
                    self.pc = Pc::AddckWait;
                    self.begin_wait(b, 10);
                }
            },
            Pc::AddckWait => match self.wait(b, Cond::Addck) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_ADDCK;
                    }
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_RST, 0);
                    // `_addck_backup` / `_addck_reload`
                    b.pw32_mask(R_ADDCK0, B_ADDCK0, 0);
                    self.addck_d[0] = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_A0) & 0xffff;
                    self.addck_d[1] = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_A1) & 0xffff;
                    b.pw32_mask(R_ADDCK0_RL, B_ADDCK0_RL1, self.addck_d[0]);
                    b.pw32_mask(R_ADDCK0_RL, B_ADDCK0_RL0, self.addck_d[1]);
                    b.pw32_mask(R_ADDCK0_RL, B_ADDCK0_RLS, 0x3);
                    b.rf_write(0, RR_MOD, RFREG_MASK, 0x40001);
                    // `_dack_s0` 앞부분
                    run_ops(b, &DACK_S0_1_DEFS);
                    b.pw32_mask(R_DCOF0, B_DCOF0_RST, 0x0);
                    b.pw32_mask(R_DCOF0, B_DCOF0_RST, 0x1);
                    b.pw32_mask(R_DCOF1, B_DCOF1_S, 0x1);
                    self.pc = Pc::DackWait;
                    self.begin_wait(b, 10);
                }
            },
            Pc::DackWait => match self.wait(b, Cond::Dack) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    run_ops(b, &DACK_S0_2_DEFS);
                    self.dack_backup_s0(b);
                    self.pc = Pc::DackBackup;
                }
            },
            Pc::DackBackup => {
                // `_dack_reload` (경로 A, 인덱스 0·1) 와 `_dack_s0` 의 끝, `_new_dadck` 앞부분
                self.dack_reload(b);
                b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0x0);
                run_ops(b, &DADCK_SETUP_DEFS);
                self.pc = Pc::DadckWait;
                self.begin_wait(b, 10);
            }
            Pc::DadckWait => match self.wait(b, Cond::Addck) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DADCK;
                    }
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_IQ, 0x0);
                    let i_dc = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_DC);
                    b.pw32_mask(R_ADDCK0, B_ADDCK0_IQ, 0x1);
                    let q_dc = b.pr32_mask(R_ADDCKR0, B_ADDCKR0_DC);
                    // `0x80 - sign_extend32(dc, 11) * 6`, 원본이 u8 칸에 넣는다
                    let conv = |dc: u32| (0x80i32.wrapping_sub((((dc << 20) as i32) >> 20).wrapping_mul(6))) as u8;
                    self.dadck_d = [conv(i_dc), conv(q_dc)];
                    b.pw32_mask(R_DACKN0_CTL, B_DACKN0_V, u32::from(self.dadck_d[0]));
                    b.pw32_mask(R_DACKN1_CTL, B_DACKN1_V, u32::from(self.dadck_d[1]));
                    run_ops(b, &DADCK_POST_DEFS);
                    b.rf_write(0, RR_RSV1, RR_RSV1_RST, 0x1);
                    self.in_dack = false;
                    // 이어서 RX DCK (`rtw8851b_rx_dck`: 받기 모드 확인 뒤)
                    self.goto_wait_rx(b, Then::RxDck);
                }
            },
            Pc::RxDckBegin => {
                // `_rx_dck` (경로 A, TSSI 꺼짐) + `_set_rx_dck` 앞부분
                self.dck_rf5 = b.rf_read(0, RR_RSV1, RFREG_MASK);
                self.in_rxdck = true;
                b.rf_write(0, RR_RSV1, RR_RSV1_RST, 0x0);
                b.rf_write(0, RR_MOD, RR_MOD_MASK, 0x3);
                b.rf_write(0, RR_DCK, RR_DCK_LV, 0x0);
                b.rf_write(0, RR_DCK, RR_DCK_LV, 0x1);
                self.pc = Pc::RxDckWait;
                self.begin_wait(b, 2);
            }
            Pc::RxDckWait => match self.wait(b, Cond::RxDck) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_RXDCK;
                    }
                    self.pc = Pc::RxDckEnd;
                }
            },
            Pc::RxDckEnd => {
                b.rf_write(0, RR_DCK, RR_DCK_LV, 0x0);
                // `_rxbb_ofst_swap`
                let val_i = b.rf_read(0, RR_DCK, RR_DCK_S1);
                let val_q = b.rf_read(0, RR_DCK1, RR_DCK1_S1);
                if ok(val_i) && ok(val_q) {
                    let val = (val_q << 4) | val_i;
                    b.rf_write(0, RR_LUTWE2, RR_LUTWE2_DIS, 0x1);
                    b.rf_write(0, RR_LUTWA, RFREG_MASK, 0x3);
                    b.rf_write(0, RR_LUTWD0, RFREG_MASK, val);
                    b.rf_write(0, RR_LUTWE2, RR_LUTWE2_DIS, 0x0);
                } else {
                    self.fail_mask |= F_RFREAD;
                }
                if ok(self.dck_rf5) {
                    b.rf_write(0, RR_RSV1, RFREG_MASK, self.dck_rf5);
                } else {
                    self.fail_mask |= F_RFREAD;
                }
                self.in_rxdck = false;
                if self.job == Job::Init {
                    self.finish(b);
                } else {
                    self.goto_wait_rx(b, Then::Iqk);
                }
            }
            Pc::IqkStart => self.iqk_start(b),
            Pc::Shot(post) => match self.shot_poll(b) {
                None => {}
                Some(notready) => self.after_shot(b, post, notready),
            },
        }
    }

    /// `rtw8851b_aack` 의 한 번(재시도 한 칸): 트리거 + 완료 기다림 시작
    fn aack_try<B: Bus>(&mut self, b: &mut B) {
        b.rf_write(0, RR_AACK, RFREG_MASK, 0x8201e);
        b.rf_write(0, RR_AACK, RFREG_MASK, 0x8201f);
        b.delay_us(100);
        self.pc = Pc::AackWait;
        self.begin_wait(b, 1);
    }

    /// `_dack_backup_s0`
    fn dack_backup_s0<B: Bus>(&mut self, b: &mut B) {
        b.pw32_mask(R_P0_NRBW, B_P0_NRBW_DBG, 0x1);
        for i in 0..16u32 {
            b.pw32_mask(R_DCOF0, B_DCOF0_V, i);
            self.msbk_d[0][i as usize] = b.pr32_mask(R_DACK_S0P2, B_DACK_S0M0) as u8;
            b.pw32_mask(R_DCOF8, B_DCOF8_V, i);
            self.msbk_d[1][i as usize] = b.pr32_mask(R_DACK_S0P3, B_DACK_S0M1) as u8;
        }
        self.biask_d[0] = b.pr32_mask(R_DACK_BIAS00, B_DACK_BIAS00) & 0xffff;
        self.biask_d[1] = b.pr32_mask(R_DACK_BIAS01, B_DACK_BIAS01) & 0xffff;
        // 원본은 u8 칸에 `+ 24`
        self.dadck_d[0] = (b.pr32_mask(R_DACK_DADCK00, B_DACK_DADCK00) as u8).wrapping_add(24);
        self.dadck_d[1] = (b.pr32_mask(R_DACK_DADCK01, B_DACK_DADCK01) as u8).wrapping_add(24);
    }

    /// `_dack_reload` (경로 A): 인덱스 0·1 마다 값을 칩 안 표에 되올림
    fn dack_reload<B: Bus>(&mut self, b: &mut B) {
        for index in 0..2usize {
            let offset = if index == 0 { 0 } else { 0x14 };
            b.pw32_mask(R_DCOF1, B_DCOF1_RST, 0x1);
            b.pw32_mask(R_DCOF9, B_DCOF9_RST, 0x1);
            for (k, base) in [12usize, 8, 4, 0].into_iter().enumerate() {
                let mut tmp = 0u32;
                for i in 0..4usize {
                    tmp |= u32::from(self.msbk_d[index][base + i]) << (i * 8);
                }
                b.pw32_mask(0xc200 + offset + 4 * k as u32, MASKDWORD, tmp);
            }
            let tmp = (self.biask_d[index] << 22) | (u32::from(self.dadck_d[index]) << 14);
            b.pw32_mask(0xc210 + offset, MASKDWORD, tmp);
            b.pw32_mask(R_DACKN0_CTL + offset, B_DACKN0_EN, 0x1);
        }
    }

    // ------------------------------------------------------------ IQK
    /// `_iqk_one_shot` 의 앞 절반(명령을 NCTL 에 줌) 또는 직접 쓴 명령(`one_shot == false`)
    fn kick<B: Bus>(&mut self, b: &mut B, cmd: u32, post: Post, one_shot: bool) {
        b.pw32_mask(R_NCTL_CFG, MASKDWORD, cmd);
        self.shot_one = one_shot;
        self.pc = Pc::Shot(post);
        self.begin_wait(b, 8);
    }

    fn shot<B: Bus>(&mut self, b: &mut B, id: Id, post: Post) {
        let cmd = one_shot_cmd(b, id);
        self.kick(b, cmd + 1, post, true);
    }

    /// `_iqk_check_cal` 의 기다림 + 뒤처리. 끝났으면 `Some(notready)` (시간 안에 못 끝남 = `true`).
    fn shot_poll<B: Bus>(&mut self, b: &mut B) -> Option<bool> {
        let fail1 = match self.wait(b, Cond::Nctl) {
            Wait::Pending => return None,
            Wait::Done => false,
            Wait::Timeout => true,
        };
        b.delay_us(10);
        // 두 번째 확인: 최대 200 µs (10 µs 간격)
        let mut fail2 = true;
        for _ in 0..20 {
            if b.pr32_mask(R_RPT_COM, B_RPT_COM_RDY) == 0x8000 {
                fail2 = false;
                break;
            }
            b.delay_us(10);
        }
        b.delay_us(10);
        b.pw32_mask(R_NCTL_N1, MASKBYTE0, 0);
        let notready = fail1 || fail2;
        if notready {
            self.fail_mask |= F_NCTL;
        }
        if self.shot_one {
            b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0);
        }
        Some(notready)
    }

    /// `_doiqk` 앞부분 → `_iqk_by_path` 의 LOK 첫 원샷까지
    fn iqk_start<B: Bus>(&mut self, b: &mut B) {
        // 백업
        for (i, r) in BACKUP_BB_REGS.iter().enumerate() {
            self.bak_bb[i] = b.pr32_mask(*r, MASKDWORD);
        }
        for (i, r) in BACKUP_RF_REGS.iter().enumerate() {
            self.bak_rf[i] = b.rf_read(0, *r, RFREG_MASK);
        }
        self.in_iqk = true;
        // `_iqk_macbb_setting`
        run_ops(b, &IQK_MACBB_DEFS);
        txck_force(b, DAC_960M);
        b.pw32_mask(R_UPD_CLK, B_DPD_GDIS, 0x1);
        rxck_force(b, ADC_1920M);
        run_ops(b, &IQK_MACBB_BH_DEFS);
        // `_iqk_preset`
        b.rf_write(0, RR_RSV1, RR_RSV1_RST, 0x0);
        b.pw32_mask(R_NCTL_RPT, MASKDWORD, 0x0000_0080);
        b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x81ff_010a);
        // `_iqk_by_path`: LOK (2.4 GHz)
        run_ops(b, &IQK_TXK_2GHZ_DEFS);
        b.rf_write(0, RR_LUTDBG, RR_LUTDBG_LOK, 0x0);
        b.rf_write(0, RR_TXIG, RR_TXIG_GR0, 0x0);
        b.rf_write(0, RR_TXIG, RR_TXIG_GR1, 0x6);
        self.lok_fail = false;
        self.idx = 0;
        self.lok_cell_a(b);
    }

    /// `_iqk_2g_lok` 한 칸의 앞 절반 (첫 명령 0x109)
    fn lok_cell_a<B: Bus>(&mut self, b: &mut B) {
        let i = usize::from(self.idx);
        b.rf_write(0, RR_TXIG, RR_TXIG_TG, LOK_G_TXBB[i]);
        b.rf_write(0, RR_LUTWA, RR_LUTWA_M1, LOK_G_WA[i]);
        b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0x1);
        b.pw32_mask(R_KIP_IQP, B_KIP_IQP_IQSW, LOK_G_ITQT[i]);
        b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x021);
        self.kick(b, 0x0000_0109 | (1 << 4), Post::LokA, false);
    }

    /// `_txk_2g_group_sel` 한 그룹의 앞 절반 (NBTXK 원샷까지)
    fn txk_group_setup<B: Bus>(&mut self, b: &mut B) {
        let gp = usize::from(self.idx);
        b.rf_write(0, RR_TXIG, RR_TXIG_GR0, G_POWER_RANGE[gp]);
        b.rf_write(0, RR_TXIG, RR_TXIG_GR1, G_TRACK_RANGE[gp]);
        b.rf_write(0, RR_TXIG, RR_TXIG_TG, G_GAIN_BB[gp]);
        b.pw32_mask(R_KIP_IQP, MASKDWORD, G_ITQT[gp]);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_SEL, 1);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_G3, 1);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_G2, 0);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_GP, u32::from(self.idx));
        b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0x00);
        self.shot(b, Id::NbTxk, Post::TxNb);
    }

    /// `_rxk_2g_group_sel` 한 그룹의 앞 절반 (RXAGC 원샷까지)
    fn rxk_group_setup<B: Bus>(&mut self, b: &mut B) {
        let gp = usize::from(self.idx);
        b.rf_write(0, RR_MOD, RR_MOD_RGM, G_IDXRXGAIN[gp]);
        b.rf_write(0, RR_RXBB, RR_RXBB_C2, G_IDXATTC2[gp]);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_SEL, 0x1);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_G3, 0x0);
        b.pw32_mask(R_CFIR_LUT, B_CFIR_LUT_GP_V1, u32::from(self.idx));
        b.rf_write(0, RR_RXKPLL, RFREG_MASK, 0x80013);
        b.delay_us(10);
        let rf_0 = b.rf_read(0, RR_MOD, RFREG_MASK);
        if ok(rf_0) {
            b.pw32_mask(R_IQK_DIF2, B_IQK_DIF2_RXPI, rf_0);
        } else {
            self.fail_mask |= F_RFREAD;
        }
        b.pw32_mask(R_IQK_RXA, B_IQK_RXAGC, G_IDXRXAGC[gp]);
        b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_RXT, 0x11);
        self.shot(b, Id::RxAgc, Post::RxAgc);
    }

    fn after_shot<B: Bus>(&mut self, b: &mut B, post: Post, notready: bool) {
        match post {
            Post::LokA => {
                self.lok_fail |= notready;
                b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0x00);
                b.pw32_mask(R_KIP_IQP, B_KIP_IQP_IQSW, LOK_G_ITQT[usize::from(self.idx)]);
                self.kick(b, 0x0000_0309 | (1 << 4), Post::LokB, false);
            }
            Post::LokB => {
                self.lok_fail |= notready;
                b.pw32_mask(R_NCTL_N1, B_NCTL_N1_CIP, 0x00);
                b.pw32_mask(R_UPD_CLK, B_IQK_RFC_ON, 0x0);
                if usize::from(self.idx) + 1 < LOK_G_WA.len() {
                    self.idx += 1;
                    self.lok_cell_a(b);
                    return;
                }
                if self.lok_fail {
                    self.fail_mask |= F_LOK;
                }
                // TXK (광대역, 2.4 GHz)
                b.pw32_mask(R_CFIR_COEF, MASKDWORD, 0x0);
                self.idx = 0;
                self.txk_group_setup(b);
            }
            Post::TxNb => {
                self.nb_tx = b.pr32_mask(R_TXIQC, MASKDWORD) | 0x2;
                b.pw32_mask(R_KIP_IQP, MASKDWORD, G_ITQT[usize::from(self.idx)]);
                self.shot(b, Id::Txk, Post::TxK);
            }
            Post::TxK => {
                if usize::from(self.idx) + 1 < G_ITQT.len() {
                    self.idx += 1;
                    self.txk_group_setup(b);
                    return;
                }
                let kfail = !notready && b.pr32_mask(R_NCTL_RPT, B_NCTL_RPT_FLG) != 0;
                if kfail {
                    if ok(self.nb_tx) {
                        b.pw32_mask(R_TXIQC, MASKDWORD, self.nb_tx | 0x2);
                    } else {
                        self.fail_mask |= F_RFREAD;
                    }
                    self.fail_mask |= F_TXK;
                } else {
                    b.pw32_mask(R_TXIQC, MASKDWORD, 0x4000_0000);
                }
                // `_iqk_rxclk_setting` (20 MHz)
                b.rf_write(0, RR_RXBB2, RR_RXBB2_CKT, 0x1);
                b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0101);
                b.pw32_mask(R_UPD_CLK, B_DPD_GDIS, 0x1);
                rxck_force(b, ADC_960M);
                run_ops(b, &IQK_RXCLK_OTHERS_DEFS);
                // `_iqk_rxk_setting` · `_adc_fifo_rst`
                b.rf_write(0, RR_MOD, RR_MOD_MASK, 0xc);
                b.rf_write(0, RR_RXKPLL, RR_RXKPLL_POW, 0x0);
                b.rf_write(0, RR_RXKPLL, RR_RXKPLL_POW, 0x1);
                b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0101);
                b.delay_us(10);
                b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x1111);
                self.idx = 0;
                self.rxk_group_setup(b);
            }
            Post::RxAgc => {
                b.rf_write(0, RR_RXKPLL, RR_RXKPLL_OFF, 0x13);
                b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_RXT, 0x011);
                self.shot(b, Id::NbRxk, Post::RxNb);
            }
            Post::RxNb => {
                self.nb_rx = b.pr32_mask(R_RXIQC, MASKDWORD) | 0x2;
                self.shot(b, Id::Rxk, Post::RxK);
            }
            Post::RxK => {
                if usize::from(self.idx) + 1 < G_IDXRXGAIN.len() {
                    self.idx += 1;
                    self.rxk_group_setup(b);
                    return;
                }
                let kfail = !notready && b.pr32_mask(R_NCTL_RPT, B_NCTL_RPT_FLG) != 0;
                if kfail {
                    iqk_sram(b);
                    if ok(self.nb_rx) {
                        b.pw32_mask(R_RXIQC, MASKDWORD, self.nb_rx | 0x2);
                    } else {
                        self.fail_mask |= F_RFREAD;
                    }
                    self.fail_mask |= F_RXK;
                } else {
                    b.pw32_mask(R_RXIQC, MASKDWORD, 0x4000_0000);
                }
                // `_iqk_restore`: NCTL 에 복원 명령
                self.kick(b, 0x0000_1219, Post::Restore, false);
            }
            Post::Restore => {
                self.iqk_tail(b);
                self.finish(b);
            }
        }
    }
}

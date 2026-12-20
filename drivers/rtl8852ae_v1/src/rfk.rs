// made in Kim.T.W. 수정일 : 2026-12-20
//! 전파 교정(RFK) — 리눅스 `rtw8852a_rfk.c` 의 `rtw8852a_rck`·`rtw8852a_dack`·`rtw8852a_rx_dck` 길 (2.4 GHz, 20 MHz, dbcc 끔, 경로 A·B 모두).
//! **DPK·TSSI 는 만들지 않았다** (`RTW89.md` §8). 교정은 켤 때 RCK → DACK(ADDCK 포함) → RX DCK, 채널을 맞춘 뒤 RX DCK → IQK(경로 A·B, 2.4 GHz·20 MHz 의 LOK·TXK·NB RXK) 다.
//! `fail_mask` 의 `F_NO_IQK` 비트는 실패가 아니라 "DPK·TSSI 는 안 했다" 표시로 늘 서 있다.
//!
//! 8852A 의 교정은 펌웨어 H2C 가 아니라 드라이버가 레지스터를 직접 쓰고 완료 비트를 기다리는 방식이다.
//! **오래 막지 않는다**: 한 걸음은 레지스터 수십~수백 번 + 최대 약 0.5 ms 의 짧은 확인뿐이고, 리눅스의 `read_poll_timeout_atomic(.., 10 ms)` 는
//! 마감 시각으로 바꿨다(리눅스는 S0·S1 의 완료 비트 두 개를 각각 10 ms 기다리지만 여기는 둘을 합쳐 10 ms — 최악 시간이 더 짧다). 일 하나는 1.5 초 안에 끝난다(넘으면 되돌리고 끝냄).
//! **교정이 실패·시간 초과해도 접속을 막지 않는다** — 리눅스도 완료를 못 봐도 계속 진행한다. 실패는 `fail_mask` 와 로그("RTW89.rfk ... fail=")로 남긴다.
//!
//! 읽어서 되쓰는 값(RF 0x5·MOD, `R_P0_RXCK`, ADDCK/DACK 백업)이 읽기 실패(전부 1)면 **칩에 되쓰지 않는다** (원본에 없는 보호).
//! 이 크레이트의 TSSI 는 켜지 않으므로(`is_tssi_mode` 늘 거짓) RX DCK 의 "TSSI 잠깐 멈춤" 분기는 옮기지 않았다.
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 순서·값만 새로 써서 옮겼다.

use crate::io::Bus;
use crate::phy::{PhyIo, INV_RF_DATA, RFREG_MASK, RF_BASE};
use crate::regs::*;
use crate::rfk_data::*;

/// 일 하나가 쓸 수 있는 최대 시간 (ms)
pub const JOB_MAX_MS: u32 = 1500;
const ADDC_T_AVG: u32 = 100;
const DACK_MSBK_NR: usize = 16;

/// 실패·시간 초과 표시 (`fail_mask`)
pub const F_RCK: u32 = 1 << 0;
pub const F_ADDCK0: u32 = 1 << 1;
pub const F_ADDCK1: u32 = 1 << 2;
pub const F_DACK: u32 = 1 << 3;
pub const F_WAITRX: u32 = 1 << 4;
pub const F_JOB: u32 = 1 << 5;
pub const F_RFREAD: u32 = 1 << 6;
/// NCTL 원샷 완료(0xbff8 = 0x55)를 못 봄
pub const F_NCTL: u32 = 1 << 7;
/// LOK 가 세 번 해도 코어 값이 범위 밖
pub const F_LOK: u32 = 1 << 8;
/// 실패가 아니라 "IQK·DPK·TSSI 는 만들지 않았다" 는 표시 (늘 서 있다)
pub const F_NO_IQK: u32 = 1 << 31;
/// 빈 엔진 시절 이름 (같은 비트)
pub const F_NOT_IMPLEMENTED: u32 = F_NO_IQK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Idle,
    /// 켤 때 한 번: RCK → DACK → RX DCK
    Init,
    /// 채널을 맞춘 뒤: RX DCK
    Chan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pc {
    Idle,
    /// 경로 `.0` 이 받기 모드(≠2)가 될 때까지 (`_wait_rx_mode`, 경로당 5 ms)
    WaitRx(u8),
    Rck,
    /// DACK 걸음 번호
    Dack(u8),
    /// RX DCK: 경로 `.0` 시작 / 끝
    RxDckBegin(u8),
    RxDckEnd(u8),
    /// IQK 경로 `.0` 의 단계
    Iqk(u8, Iq),
    /// NCTL 원샷 완료 기다림 (끝나면 `.1` 단계)
    IqkShot(u8, Iq),
}

/// IQK 한 경로의 단계 (`_doiqk` → `_iqk_by_path`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Iq {
    Start,
    LokSetup,
    LokMid,
    LokEnd,
    Txk(u8),
    TxkPost(u8),
    RxSetup,
    RxPost,
    Restore,
}

/// NCTL 원샷 종류 (원본 `ID_*` 중 쓰는 것)
#[derive(Clone, Copy)]
enum Shot {
    LokCoarse,
    LokFine,
    Txk,
    NbRxk,
}

#[derive(Clone, Copy)]
enum Cond {
    Addck(u8),
    Msbk(u8),
    Dadck(u8),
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
    ch: u8,
    // DACK 임시 값
    rf_save: [u32; 2],
    addck_d: [[u16; 2]; 2],
    msbk_d: [[[u8; DACK_MSBK_NR]; 2]; 2],
    biask_d: [[u16; 2]; 2],
    dadck_d: [[u8; 2]; 2],
    bad_read: bool,
    /// 되돌리기용 상태: DACK 가 어디까지 갔나 (0 = 안 들어감, 1 = ADDCK, 2 = S0, 3 = S1)
    in_dack: u8,
    /// RX DCK 가 바꿔 둔 경로 (+1, 0 = 아님)
    in_rxdck: u8,
    dck_rf5: u32,
    dck_tune: u32,
    dck_ori: u32,
    // IQK
    /// RX DCK 가 끝난 뒤 받기 모드를 다시 기다리고 IQK 로 간다
    then_iqk: bool,
    iqk_try: u8,
    syn: u32,
    nb_tx: u32,
    nb_rx: u32,
    shot_to: bool,
    bak_bb: [u32; 3],
    bak_rf: [u32; 8],
    /// 이 경로 IQK 가 바꿔 둔 것이 있다 (+1, 0 = 아님)
    in_iqk: u8,
    /// IQK 가 이 경로를 끝내고 더 못 가게 막힌 읽기 실패
    iqk_bad: bool,
    iqk_times: u32,
    iqk_fail_cnt: u32,
    /// 마지막으로 교정을 끝낸 채널 (0 = 아직)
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

/// 마스크 읽기. 칸 전체가 전부 1(읽기 실패)이면 `None`
fn rd<B: Bus>(b: &mut B, a: u32, mask: u32) -> Option<u32> {
    let v = b.pr32(a);
    if v == 0xFFFF_FFFF {
        None
    } else {
        Some((v & mask) >> mask.trailing_zeros())
    }
}

/// RF 레지스터 읽기. 직접 접근 칸 전체가 전부 1(읽기 실패)이면 `INV_RF_DATA` (마스크로 걸러진 값만 보면 실패를 알 수 없다)
fn rfr<B: Bus>(b: &mut B, path: usize, addr: u32, mask: u32) -> u32 {
    if path >= 2 {
        return INV_RF_DATA;
    }
    let v = b.pr32(RF_BASE[path] + ((addr & 0xFF) << 2));
    if v == 0xFFFF_FFFF {
        INV_RF_DATA
    } else {
        (v & mask & RFREG_MASK) >> (mask & RFREG_MASK).trailing_zeros()
    }
}

/// `_rck` (경로 하나). 완료 비트(최대 약 30 µs)를 못 보면 `true` (실패).
fn rck<B: Bus>(b: &mut B, path: usize) -> bool {
    let rf5 = rfr(b, path, RR_RSV1, RFREG_MASK);
    b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
    b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
    b.rf_write(path, RR_RCKC, RFREG_MASK, 0x00240);
    let mut ok = false;
    for _ in 0..16 {
        if rfr(b, path, 0x1c, 1 << 3) != 0 {
            ok = true;
            break;
        }
        b.delay_us(2);
    }
    // 전체 폭으로 읽어야 읽기 실패(전부 1)를 알아볼 수 있다. 실패면 쓰레기 값을 RCKC 에 되쓰지 않는다 (원본에는 없는 보호)
    let full = rfr(b, path, RR_RCKC, RFREG_MASK);
    let v = (full & RR_RCKC_CA) >> RR_RCKC_CA.trailing_zeros();
    if full != INV_RF_DATA {
        b.rf_write(path, RR_RCKC, RFREG_MASK, v);
    }
    b.rf_write(path, RR_RCKO, RR_RCKO_OFF, 0x4);
    b.rf_write(path, RR_RFC, RR_RFC_CKEN, 0x1);
    b.rf_write(path, RR_RFC, RR_RFC_CKEN, 0x0);
    // RSV1 원래 값 읽기가 실패했으면 그것도 되쓰지 않는다
    let bad = full == INV_RF_DATA || rf5 == INV_RF_DATA;
    if rf5 != INV_RF_DATA {
        b.rf_write(path, RR_RSV1, RFREG_MASK, rf5);
    }
    !ok || bad
}

/// `_check_addc`: 표 쓰기 + 100 번 읽기 (평균은 로그용이라 버린다)
fn check_addc<B: Bus>(b: &mut B, path: u8) {
    run_ops(b, if path == 0 { &CHECK_ADDC_DEFS_A[..] } else { &CHECK_ADDC_DEFS_B[..] });
    for _ in 0..ADDC_T_AVG {
        let _ = b.pr32(R_DBG32_D);
    }
}

fn check_dadc<B: Bus>(b: &mut B, path: u8) {
    run_ops(b, if path == 0 { &CHECK_DADC_DEFS_F_A[..] } else { &CHECK_DADC_DEFS_F_B[..] });
    check_addc(b, path);
    run_ops(b, if path == 0 { &CHECK_DADC_DEFS_R_A[..] } else { &CHECK_DADC_DEFS_R_B[..] });
}

/// RX DCK 의 AFE 되돌리기: NRBW_DBG 끄고 RXCK 를 원래 값으로. 원래 값 읽기가 실패였으면 `false` (쓰지 않음)
fn rx_dck_afe_restore<B: Bus>(b: &mut B, path: usize, ori: u32) -> bool {
    let off = (path as u32) << 13;
    b.pw32_clr(R_P0_NRBW + off, B_P0_NRBW_DBG);
    if ori != INV_RF_DATA {
        b.pw32_mask(R_P0_RXCK + off, MASKDWORD, ori);
        true
    } else {
        false
    }
}

/// DACK 한 경로가 읽는·쓰는 칸 묶음 (S0 / S1)
struct DackRegs {
    en: [(u32, u32); 2],
    dbg: (u32, u32),
    ar: [(u32, u32); 2],
    k7: [(u32, u32); 2],
    k2: [(u32, u32); 2],
    k8: [(u32, u32); 2],
}

const DACK_S0: DackRegs = DackRegs {
    en: [(R_S0_DACKI, B_S0_DACKI_EN), (R_S0_DACKQ, B_S0_DACKQ_EN)],
    dbg: (R_P0_NRBW, B_P0_NRBW_DBG),
    ar: [(R_S0_DACKI, B_S0_DACKI_AR), (R_S0_DACKQ, B_S0_DACKQ_AR)],
    k7: [(R_S0_DACKI7, B_S0_DACKI7_K), (R_S0_DACKQ7, B_S0_DACKQ7_K)],
    k2: [(R_S0_DACKI2, B_S0_DACKI2_K), (R_S0_DACKQ2, B_S0_DACKQ2_K)],
    k8: [(R_S0_DACKI8, B_S0_DACKI8_K), (R_S0_DACKQ8, B_S0_DACKQ8_K)],
};

const DACK_S1: DackRegs = DackRegs {
    en: [(R_S1_DACKI, B_S1_DACKI_EN), (R_S1_DACKQ, B_S1_DACKQ_EN)],
    dbg: (R_P1_DBGMOD, B_P1_DBGMOD_ON),
    ar: [(R_S1_DACKI, B_S1_DACKI_AR), (R_S1_DACKQ, B_S1_DACKQ_AR)],
    k7: [(R_S1_DACKI7, B_S1_DACKI_K), (R_S1_DACKQ7, B_S1_DACKQ7_K)],
    k2: [(R_S1_DACKI2, B_S1_DACKI2_K), (R_S1_DACKQ2, B_S1_DACKQ2_K)],
    k8: [(R_S1_DACKI8, B_S1_DACKI8_K), (R_S1_DACKQ8, B_S1_DACKQ8_K)],
};

/// NCTL 원샷 시작 (`_iqk_one_shot` 의 앞쪽, 2.4 GHz·20 MHz)
fn shot_kick<B: Bus>(b: &mut B, path: u8, k: Shot) {
    let rfc: u32 = if path == 0 { 0x5864 } else { 0x7864 };
    let pa = u32::from(path);
    let cmd = match k {
        Shot::LokCoarse => {
            b.pw32_set(rfc, 0x2000_0000);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x009);
            0x108 | (1 << (4 + pa))
        }
        Shot::LokFine => {
            b.pw32_set(rfc, 0x2000_0000);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x009);
            0x208 | (1 << (4 + pa))
        }
        Shot::Txk => {
            b.pw32_clr(rfc, 0x2000_0000);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_TXT, 0x025);
            // 대역폭 20 MHz = 0 → (0x8 + 0) 이 8 번째 비트 자리
            0x008 | (1 << (pa + 4)) | (0x8 << 8)
        }
        Shot::NbRxk => {
            b.pw32_set(rfc, 0x2000_0000);
            b.pw32_mask(R_IQK_DIF4, B_IQK_DIF4_RXT, 0x011);
            0x608 | (1 << (4 + pa))
        }
    };
    b.pw32_mask(R_NCTL_CFG, MASKDWORD, cmd + 1);
    b.pw32_set(R_DPK_CTL, B_DPK_CTL_EN);
    b.delay_us(1);
}

/// 원샷이 끝난 뒤 (`_iqk_check_cal` 의 뒤쪽 + `_iqk_one_shot` 의 맨 끝)
fn shot_post<B: Bus>(b: &mut B, path: u8) {
    let rfc: u32 = if path == 0 { 0x5864 } else { 0x7864 };
    b.pw32_clr(R_NCTL_N1, MASKBYTE0);
    let _ = b.pr32(R_NCTL_RPT);
    b.pw32_clr(rfc, 0x2000_0000);
}

impl Rfk {
    pub const fn new() -> Self {
        Self {
            job: Job::Idle,
            pc: Pc::Idle,
            t0: 0,
            wake: 0,
            until: 0,
            ch: 0,
            rf_save: [0; 2],
            addck_d: [[0; 2]; 2],
            msbk_d: [[[0; DACK_MSBK_NR]; 2]; 2],
            biask_d: [[0; 2]; 2],
            dadck_d: [[0; 2]; 2],
            bad_read: false,
            in_dack: 0,
            in_rxdck: 0,
            dck_rf5: 0,
            dck_tune: 0,
            dck_ori: 0,
            then_iqk: false,
            iqk_try: 0,
            syn: 0,
            nb_tx: 0,
            nb_rx: 0,
            shot_to: false,
            bak_bb: [0; 3],
            bak_rf: [0; 8],
            in_iqk: 0,
            iqk_bad: false,
            iqk_times: 0,
            iqk_fail_cnt: 0,
            cal_ch: 0,
            fail_mask: F_NO_IQK,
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

    /// 켤 때 한 번 하는 교정을 시작한다 (리눅스 `rtw8852a_rfk_init` 의 RCK → DACK → RX DCK)
    pub fn start_init<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Init, ch);
        self.pc = Pc::Rck;
    }

    /// 채널을 맞춘 뒤 하는 교정을 시작한다 (`rtw8852a_rfk_channel` 의 RX DCK 만; IQK·TSSI·DPK 는 하지 않음)
    pub fn start_chan<B: Bus>(&mut self, b: &mut B, ch: u8) {
        self.begin(b, Job::Chan, ch);
        self.pc = Pc::WaitRx(0);
        self.begin_wait(b, 5);
    }

    fn begin<B: Bus>(&mut self, b: &mut B, job: Job, ch: u8) {
        self.job = job;
        self.ch = ch;
        self.t0 = b.ms();
        self.wake = self.t0;
        self.fail_mask = F_NO_IQK;
        self.in_dack = 0;
        self.in_rxdck = 0;
        self.in_iqk = 0;
        self.then_iqk = false;
        self.bad_read = false;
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
            // 원본: `read_poll_timeout_atomic(rtw89_phy_read32_mask, val, val, .., 0x1e00(0x3e00), BIT(0))`
            Cond::Addck(0) => b.pr32_mask(0x1e00, 1) != 0,
            Cond::Addck(_) => b.pr32_mask(0x3e00, 1) != 0,
            // 0x5e28/0x5e78 (S1: 0x7e..) 의 BIT(15) 두 개
            Cond::Msbk(0) => b.pr32_mask(0x5e28, 1 << 15) != 0 && b.pr32_mask(0x5e78, 1 << 15) != 0,
            Cond::Msbk(_) => b.pr32_mask(0x7e28, 1 << 15) != 0 && b.pr32_mask(0x7e78, 1 << 15) != 0,
            // 0x5e48/0x5e98 (S1: 0x7e..) 의 BIT(17) 두 개
            Cond::Dadck(0) => b.pr32_mask(0x5e48, 1 << 17) != 0 && b.pr32_mask(0x5e98, 1 << 17) != 0,
            Cond::Dadck(_) => b.pr32_mask(0x7e48, 1 << 17) != 0 && b.pr32_mask(0x7e98, 1 << 17) != 0,
            Cond::RxMode(p) => rfr(b, usize::from(p), RR_MOD, RR_MOD_MASK) != 2,
            // `_iqk_check_cal`: 0xbff8 의 낮은 바이트가 0x55 (최대 8.2 ms)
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
        if self.timed_out(b) {
            Wait::Timeout
        } else {
            Wait::Pending
        }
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
        let real_fail = self.fail_mask & !F_NO_IQK;
        if self.job == Job::Chan {
            // 이 채널의 (부분) 교정을 끝냈다고 친다. 실패했으면 다음에 같은 채널에서 다시 해 보게 한다
            self.cal_ch = if real_fail == 0 { self.ch } else { 0 };
        }
        crate::dnote!(*b, "RTW89.rfk job={:?} ch={} ms={} fail={:#x}{}", self.job, self.ch, ms, self.fail_mask, if real_fail != 0 { " (교정 실패 — 접속은 계속)" } else { "" });
        self.jobs_done += 1;
        self.pc = Pc::Idle;
        self.job = Job::Idle;
    }

    /// 일이 1.5 초를 넘겼다 — 하던 교정이 바꿔 둔 레지스터를 원본이 끝날 때의 값으로 되돌리고 끝낸다
    fn abort<B: Bus>(&mut self, b: &mut B) {
        self.fail_mask |= F_JOB;
        if self.in_dack != 0 {
            // `_addck`·`_dack_s*` 맨 끝 표들(되돌림 값), AFE 설정, RF MOD·RSV1
            run_ops(b, &ADDCK_RESTORE_DEFS_A);
            run_ops(b, &ADDCK_RESTORE_DEFS_B);
            if self.in_dack >= 2 {
                run_ops(b, &DACK_DEFS_R_A);
            }
            if self.in_dack >= 3 {
                run_ops(b, &DACK_DEFS_R_B);
            }
            b.pw32_clr(R_P0_NRBW, B_P0_NRBW_DBG);
            b.pw32_clr(R_P1_DBGMOD, B_P1_DBGMOD_ON);
            for (p, v) in self.rf_save.into_iter().enumerate() {
                if v != INV_RF_DATA {
                    b.rf_write(p, RR_MOD, RFREG_MASK, v);
                } else {
                    self.fail_mask |= F_RFREAD;
                }
                b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
            }
            self.in_dack = 0;
        }
        if self.in_iqk != 0 {
            let p = self.in_iqk - 1;
            // 원본 `_iqk_restore`·`_iqk_afebb_restore`·백업 되돌리기. 아직 못 얻은 CFIR 값은 원본이 실패 때 쓰는 값(0x40000002)으로 (칩에 틀린 필터를 남기지 않음)
            self.nb_tx = if self.nb_tx == 0 { 0x4000_0000 } else { self.nb_tx };
            self.nb_rx = if self.nb_rx == 0 { 0x4000_0002 } else { self.nb_rx };
            b.pw32_clr(R_NCTL_N1, B_NCTL_N1_CIP);
            self.iqk_restore_all(b, p);
            self.in_iqk = 0;
        }
        if self.in_rxdck != 0 {
            let p = usize::from(self.in_rxdck - 1);
            if !rx_dck_afe_restore(b, p, self.dck_ori) {
                self.fail_mask |= F_RFREAD;
            }
            b.rf_write(p, RR_DCK, RR_DCK_LV, 0);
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

    /// 시험용: 지금 하던 일을 되돌리며 끝낸다 (`abort` 를 바로 부름)
    pub fn test_abort(&mut self, b: &mut impl Bus) {
        self.abort(b);
    }

    fn run<B: Bus>(&mut self, b: &mut B) {
        match self.pc {
            Pc::Idle => {}
            Pc::Rck => {
                for p in 0..2 {
                    if rck(b, p) {
                        self.fail_mask |= F_RCK;
                    }
                }
                self.pc = Pc::Dack(0);
            }
            Pc::Dack(n) => self.dack(b, n),
            Pc::WaitRx(p) => match self.wait(b, Cond::RxMode(p)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_WAITRX;
                    }
                    if p == 0 {
                        self.begin_wait(b, 5);
                        self.pc = Pc::WaitRx(1);
                    } else if self.then_iqk {
                        self.pc = Pc::Iqk(0, Iq::Start);
                    } else {
                        self.pc = Pc::RxDckBegin(0);
                    }
                }
            },
            Pc::RxDckBegin(p) => {
                let path = usize::from(p);
                let off = u32::from(p) << 13;
                self.dck_rf5 = rfr(b, path, RR_RSV1, RFREG_MASK);
                self.dck_tune = rfr(b, path, RR_DCK, RR_DCK_FINE);
                self.in_rxdck = p + 1;
                b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
                b.rf_write(path, RR_DCK, RR_DCK_FINE, 0);
                b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
                // `_set_rx_dck(is_afe = true)`
                self.dck_ori = b.pr32(R_P0_RXCK + off);
                b.pw32_set(R_P0_NRBW + off, B_P0_NRBW_DBG);
                b.pw32_set(R_P0_RXCK + off, B_P0_RXCK_ON);
                b.pw32_mask(R_P0_RXCK + off, B_P0_RXCK_VAL, 0x3);
                b.pw32_set(R_S0_RXDC2 + off, B_S0_RXDC2_MEN);
                b.pw32_mask(R_S0_RXDC2 + off, B_S0_RXDC2_AVG, 0x3);
                b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H, 0x3);
                b.pw32_clr(R_ANAPAR, B_ANAPAR_ADCCLK);
                b.pw32_clr(R_ANAPAR, B_ANAPAR_FLTRST);
                b.pw32_set(R_ANAPAR, B_ANAPAR_FLTRST);
                b.pw32_mask(R_ANAPAR, B_ANAPAR_CRXBB, 0x1);
                b.rf_write(path, RR_DCK2, RR_DCK2_CYCLE, 0x3f);
                b.rf_write(path, RR_DCK1, RR_DCK1_SEL, 1);
                b.rf_write(path, RR_DCK, RR_DCK_LV, 0);
                b.rf_write(path, RR_DCK, RR_DCK_LV, 1);
                // 원본 `fsleep(600)`: 1 ms 뒤 다음 걸음에서 끝낸다
                self.wake = b.ms().wrapping_add(1);
                self.pc = Pc::RxDckEnd(p);
            }
            Pc::RxDckEnd(p) => {
                let path = usize::from(p);
                b.rf_write(path, RR_DCK, RR_DCK_LV, 0);
                if !rx_dck_afe_restore(b, path, self.dck_ori) {
                    self.fail_mask |= F_RFREAD;
                }
                if self.dck_tune != INV_RF_DATA && self.dck_rf5 != INV_RF_DATA {
                    b.rf_write(path, RR_DCK, RR_DCK_FINE, self.dck_tune);
                    b.rf_write(path, RR_RSV1, RFREG_MASK, self.dck_rf5);
                } else {
                    self.fail_mask |= F_RFREAD;
                }
                self.in_rxdck = 0;
                if p == 0 {
                    self.pc = Pc::RxDckBegin(1);
                } else if self.job == Job::Chan {
                    // `rtw8852a_iqk`: 받기 모드를 다시 기다린 뒤 IQK
                    self.then_iqk = true;
                    self.pc = Pc::WaitRx(0);
                    self.begin_wait(b, 5);
                } else {
                    self.finish(b);
                }
            }
            Pc::Iqk(p, ph) => self.iqk_step(b, p, ph),
            Pc::IqkShot(p, next) => match self.wait(b, Cond::Nctl) {
                Wait::Pending => {}
                w => {
                    self.shot_to = matches!(w, Wait::Timeout);
                    if self.shot_to {
                        self.fail_mask |= F_NCTL;
                    }
                    shot_post(b, p);
                    self.pc = Pc::Iqk(p, next);
                }
            },
        }
    }

    /// `_dac_cal` 을 걸음으로 나눈 것
    fn dack<B: Bus>(&mut self, b: &mut B, n: u8) {
        match n {
            0 => {
                self.rf_save = [rfr(b, 0, RR_MOD, RFREG_MASK), rfr(b, 1, RR_MOD, RFREG_MASK)];
                self.in_dack = 1;
                self.bad_read = false;
                run_ops(b, &AFE_INIT_DEFS);
                for p in 0..2 {
                    b.rf_write(p, RR_RSV1, RR_RSV1_RST, 0);
                }
                for p in 0..2 {
                    b.rf_write(p, RR_MOD, RFREG_MASK, 0x30001);
                }
                // `_addck` S0 앞
                run_ops(b, &ADDCK_RESET_DEFS_A);
                check_addc(b, 0);
                run_ops(b, &ADDCK_TRIGGER_DEFS_A);
                self.begin_wait(b, 10);
                self.pc = Pc::Dack(1);
            }
            1 => match self.wait(b, Cond::Addck(0)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_ADDCK0;
                    }
                    self.pc = Pc::Dack(2);
                }
            },
            2 => {
                check_addc(b, 0);
                run_ops(b, &ADDCK_RESTORE_DEFS_A);
                run_ops(b, &ADDCK_RESET_DEFS_B);
                check_addc(b, 1);
                run_ops(b, &ADDCK_TRIGGER_DEFS_B);
                self.begin_wait(b, 10);
                self.pc = Pc::Dack(3);
            }
            3 => match self.wait(b, Cond::Addck(1)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_ADDCK1;
                    }
                    self.pc = Pc::Dack(4);
                }
            },
            4 => {
                check_addc(b, 1);
                run_ops(b, &ADDCK_RESTORE_DEFS_B);
                self.addck_backup_reload(b);
                for p in 0..2 {
                    b.rf_write(p, RR_MOD, RFREG_MASK, 0x40001);
                }
                for p in 0..2 {
                    b.rf_write(p, RR_MODOPT, RFREG_MASK, 0x0);
                }
                // `_dack_s0` 앞
                self.in_dack = 2;
                run_ops(b, &DACK_DEFS_F_A);
                self.begin_wait(b, 10);
                self.pc = Pc::Dack(5);
            }
            5 => match self.wait(b, Cond::Msbk(0)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    run_ops(b, &DACK_DEFS_M_A);
                    self.begin_wait(b, 10);
                    self.pc = Pc::Dack(6);
                }
            },
            6 => match self.wait(b, Cond::Dadck(0)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    run_ops(b, &DACK_DEFS_R_A);
                    check_dadc(b, 0);
                    self.pc = Pc::Dack(7);
                }
            },
            7 => {
                self.dack_backup(b, 0);
                self.dack_reload(b, 0);
                b.pw32_clr(R_P0_NRBW, B_P0_NRBW_DBG);
                // `_dack_s1` 앞
                self.in_dack = 3;
                run_ops(b, &DACK_DEFS_F_B);
                self.begin_wait(b, 10);
                self.pc = Pc::Dack(8);
            }
            8 => match self.wait(b, Cond::Msbk(1)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    run_ops(b, &DACK_DEFS_M_B);
                    self.begin_wait(b, 10);
                    self.pc = Pc::Dack(9);
                }
            },
            9 => match self.wait(b, Cond::Dadck(1)) {
                Wait::Pending => {}
                w => {
                    if matches!(w, Wait::Timeout) {
                        self.fail_mask |= F_DACK;
                    }
                    run_ops(b, &DACK_DEFS_R_B);
                    check_dadc(b, 1);
                    self.pc = Pc::Dack(10);
                }
            },
            _ => {
                self.dack_backup(b, 1);
                self.dack_reload(b, 1);
                b.pw32_clr(R_P1_DBGMOD, B_P1_DBGMOD_ON);
                // 끝: RF MOD 되돌리고 RSV1_RST = 1
                for p in 0..2 {
                    let v = self.rf_save[p];
                    if v != INV_RF_DATA {
                        b.rf_write(p, RR_MOD, RFREG_MASK, v);
                    } else {
                        self.fail_mask |= F_RFREAD;
                    }
                }
                for p in 0..2 {
                    b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
                }
                if self.bad_read {
                    self.fail_mask |= F_RFREAD;
                }
                self.in_dack = 0;
                self.pc = Pc::WaitRx(0);
                self.begin_wait(b, 5);
            }
        }
    }

    /// `_addck_backup` + `_addck_reload`
    fn addck_backup_reload<B: Bus>(&mut self, b: &mut B) {
        b.pw32_clr(R_S0_RXDC2, B_S0_RXDC2_SEL);
        let q0 = rd(b, R_S0_ADDCK, B_S0_ADDCK_Q);
        let i0 = rd(b, R_S0_ADDCK, B_S0_ADDCK_I);
        b.pw32_clr(R_S1_RXDC2, B_S1_RXDC2_SEL);
        let q1 = rd(b, R_S1_ADDCK, B_S1_ADDCK_Q);
        let i1 = rd(b, R_S1_ADDCK, B_S1_ADDCK_I);
        let (Some(q0), Some(i0), Some(q1), Some(i1)) = (q0, i0, q1, i1) else {
            // 읽기 실패: 되쓰지 않는다 (골든과 달라지는 것은 이 실패 경로뿐)
            self.bad_read = true;
            return;
        };
        self.addck_d = [[q0 as u16, i0 as u16], [q1 as u16, i1 as u16]];
        let d = self.addck_d;
        b.pw32_mask(R_S0_RXDC, B_S0_RXDC_I, u32::from(d[0][0]));
        b.pw32_mask(R_S0_RXDC2, B_S0_RXDC2_Q2, u32::from(d[0][1] >> 6));
        b.pw32_mask(R_S0_RXDC, B_S0_RXDC_Q, u32::from(d[0][1] & 0x3f));
        b.pw32_set(R_S0_RXDC2, B_S0_RXDC2_MEN);
        b.pw32_mask(R_S1_RXDC, B_S1_RXDC_I, u32::from(d[1][0]));
        b.pw32_mask(R_S1_RXDC2, B_S1_RXDC2_Q2, u32::from(d[1][1] >> 6));
        b.pw32_mask(R_S1_RXDC, B_S1_RXDC_Q, u32::from(d[1][1] & 0x3f));
        b.pw32_set(R_S1_RXDC2, B_S1_RXDC2_EN);
    }

    /// `_dack_backup_s0/s1`
    fn dack_backup<B: Bus>(&mut self, b: &mut B, s: usize) {
        let r = if s == 0 { &DACK_S0 } else { &DACK_S1 };
        b.pw32_set(r.en[0].0, r.en[0].1);
        b.pw32_set(r.en[1].0, r.en[1].1);
        b.pw32_set(r.dbg.0, r.dbg.1);
        for i in 0..DACK_MSBK_NR {
            for j in 0..2 {
                b.pw32_mask(r.ar[j].0, r.ar[j].1, i as u32);
                match rd(b, r.k7[j].0, r.k7[j].1) {
                    Some(v) => self.msbk_d[s][j][i] = v as u8,
                    None => self.bad_read = true,
                }
            }
        }
        for j in 0..2 {
            match rd(b, r.k2[j].0, r.k2[j].1) {
                Some(v) => self.biask_d[s][j] = v as u16,
                None => self.bad_read = true,
            }
        }
        for j in 0..2 {
            match rd(b, r.k8[j].0, r.k8[j].1) {
                Some(v) => self.dadck_d[s][j] = (v as u8).wrapping_sub(8),
                None => self.bad_read = true,
            }
        }
    }

    /// `_dack_reload` (경로 `s`): 읽기가 한 번이라도 실패했으면 칩에 쓰지 않는다
    fn dack_reload<B: Bus>(&mut self, b: &mut B, s: usize) {
        if self.bad_read {
            return;
        }
        let path_off = if s == 0 { 0u32 } else { 0x2000 };
        for index in 0..2usize {
            let off = path_off + if index == 0 { 0 } else { 0x50 };
            let m = &self.msbk_d[s][index];
            for (k, reg) in [0x5e14u32, 0x5e18, 0x5e1c, 0x5e20].into_iter().enumerate() {
                // 첫 줄은 msbk 12..15, 다음 8..11, 4..7, 0..3
                let base = 12 - 4 * k;
                let mut tmp = 0u32;
                for i in 0..DACK_MSBK_NR / 4 {
                    tmp |= u32::from(m[i + base]) << (i * 8);
                }
                b.pw32(reg + off, tmp);
            }
            let tmp = u32::from(self.biask_d[s][index]).wrapping_shl(22) | (u32::from(self.dadck_d[s][index]) << 14);
            b.pw32(0x5e24 + off, tmp);
        }
        run_ops(b, if s == 0 { &DACK_RELOAD_DEFS_A[..] } else { &DACK_RELOAD_DEFS_B[..] });
    }

    /// 이 경로 IQK 가 바꿔 둔 것을 되돌린다 (정상 끝과 중단이 같이 씀): `_iqk_restore` → `_iqk_afebb_restore` → BB·RF 백업 되돌리기
    fn iqk_restore_all<B: Bus>(&mut self, b: &mut B, path: u8) {
        let pa = u32::from(path);
        let po = pa << 8;
        let p = usize::from(path);
        b.pw32_mask(R_TXIQC + po, MASKDWORD, self.nb_tx);
        b.pw32_mask(R_RXIQC + po, MASKDWORD, self.nb_rx);
        b.pw32_clr(R_NCTL_RPT, MASKDWORD);
        b.pw32_clr(R_MDPK_RX_DCK, MASKDWORD);
        b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x8000_0000);
        b.pw32_clr(R_KPATH_CFG, MASKDWORD);
        b.pw32_clr(R_GAPK, B_GAPK_ADR);
        b.pw32_mask(R_CFIR_SYS + po, MASKDWORD, 0x1001_0000);
        b.pw32_clr(R_KIP + po, B_KIP_RFGAIN);
        b.pw32_mask(R_CFIR_MAP + po, MASKDWORD, 0xe4e4_e4e4);
        b.pw32_clr(R_CFIR_LUT + po, B_CFIR_LUT_SEL);
        b.pw32_clr(R_KIP_IQP + po, B_KIP_IQP_IQSW);
        b.pw32_mask(R_LOAD_COEF + po, MASKDWORD, 0x0000_0002);
        b.rf_write(p, RR_LUTWE, RR_LUTWE_LOK, 0);
        b.rf_write(p, RR_RCKD, RR_RCKD_POW, 0);
        b.rf_write(p, RR_LUTWE, RR_LUTWE_LOK, 0);
        b.rf_write(p, RR_MOD, RR_MOD_MASK, RR_MOD_V_RX);
        b.rf_write(p, RR_TXRSV, RR_TXRSV_GAPK, 0);
        b.rf_write(p, RR_BIAS, RR_BIAS_GAPK, 0);
        b.rf_write(p, RR_RSV1, RR_RSV1_RST, 1);
        run_ops(b, &IQK_RESTORE_DEFS_NONDBCC_PATH01);
        // 백업을 칩에 되쓴다. 읽기 실패(전부 1)한 칸은 쓰지 않는다
        for (i, r) in BACKUP_BB_REGS.into_iter().enumerate() {
            if self.bak_bb[i] != INV_RF_DATA {
                b.pw32(r, self.bak_bb[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
        for (i, r) in BACKUP_RF_REGS.into_iter().enumerate() {
            if self.bak_rf[i] != INV_RF_DATA {
                b.rf_write(p, r, RFREG_MASK, self.bak_rf[i]);
            } else {
                self.fail_mask |= F_RFREAD;
            }
        }
    }

    fn lok_setup_shot<B: Bus>(&mut self, b: &mut B, p: u8) -> bool {
        let pa = u32::from(p);
        let po = pa << 8;
        let path = usize::from(p);
        // `_lok_res_table` (ibias = 1, 2, 3)
        let ibias = u32::from(self.iqk_try) + 1;
        b.rf_write(path, RR_LUTWE, RFREG_MASK, 0x2);
        b.rf_write(path, RR_LUTWA, RFREG_MASK, 0x0);
        b.rf_write(path, RR_LUTWD0, RFREG_MASK, ibias);
        b.rf_write(path, RR_LUTWE, RFREG_MASK, 0x0);
        // `_iqk_txk_setting` (2.4 GHz)
        b.pw32_set(R_P0_NRBW + (pa << 13), B_P0_NRBW_DBG);
        b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x1f);
        b.delay_us(1);
        b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x13);
        b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0x0001);
        b.delay_us(1);
        b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0x0041);
        b.delay_us(1);
        b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0303);
        b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0000);
        b.rf_write(path, RR_XALNA2, RR_XALNA2_SW, 0x00);
        b.rf_write(path, RR_RCKD, RR_RCKD_POW, 0x3f);
        b.rf_write(path, RR_TXG1, RR_TXG1_ATT2, 0x0);
        b.rf_write(path, RR_TXG1, RR_TXG1_ATT1, 0x1);
        b.rf_write(path, RR_TXG2, RR_TXG2_ATT0, 0x1);
        b.rf_write(path, RR_TXGA, RR_TXGA_LOK_EN, 0x0);
        b.rf_write(path, RR_LUTWE, RR_LUTWE_LOK, 0x1);
        b.rf_write(path, RR_LUTDBG, RR_LUTDBG_LOK, 0x0);
        b.rf_write(path, RR_LUTWA, RR_LUTWA_MASK, 0x000);
        b.rf_write(path, RR_RSV2, RFREG_MASK, 0x80200);
        b.rf_write(path, RR_DTXLOK, RFREG_MASK, 0x80200);
        b.rf_write(path, RR_MOD, RFREG_MASK, 0x403e0 | self.syn);
        b.delay_us(1);
        // `_iqk_lok` (2.4 GHz)
        b.rf_write(path, RR_GAINTX, RR_GAINTX_ALL, 0xe5e0);
        b.pw32_set(R_IQK_CFG, B_IQK_CFG_SET);
        let rf0 = rfr(b, path, RR_MOD, RFREG_MASK);
        if rf0 == INV_RF_DATA {
            return false;
        }
        b.pw32_mask(R_IQK_DIF1, B_IQK_DIF1_TXPI, rf0 | self.syn);
        b.pw32_clr(R_IQK_RES + po, B_IQK_RES_TXCFIR);
        b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_SEL, 0x1);
        b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_G3, 0x1);
        b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_GP, 0x0);
        b.pw32_set(R_IOQ_IQK_DPK, B_IOQ_IQK_DPK_EN);
        b.pw32_clr(R_NCTL_N1, B_NCTL_N1_CIP);
        b.pw32_mask(R_KIP_IQP + po, MASKDWORD, 0x09);
        shot_kick(b, p, Shot::LokCoarse);
        true
    }

    /// IQK 한 경로의 한 단계
    fn iqk_step<B: Bus>(&mut self, b: &mut B, p: u8, ph: Iq) {
        let pa = u32::from(p);
        let po = pa << 8;
        let path = usize::from(p);
        // 중간에 필요한 읽기가 실패했으면(칩 응답 없음) 틀린 값을 쓰지 않고 곧바로 되돌리기로 간다
        if self.iqk_bad && ph != Iq::Restore {
            self.fail_mask |= F_RFREAD;
            self.pc = Pc::Iqk(p, Iq::Restore);
            return;
        }
        match ph {
            Iq::Start => {
                if p == 0 {
                    // `_iqk_init`
                    b.pw32_clr(R_IQKINF, MASKDWORD);
                    self.nb_tx = 0;
                    self.nb_rx = 0;
                }
                self.iqk_times = self.iqk_times.wrapping_add(1);
                self.iqk_bad = false;
                self.nb_tx = 0;
                self.nb_rx = 0;
                // `_iqk_get_ch_info` (2.4 GHz, 20 MHz)
                let _ = rfr(b, path, RR_CFGCH, RFREG_MASK);
                self.syn = if b.pr32_mask(0x35c, 0x0000_0c00) == 0x01 { 1 } else { 0 };
                b.pw32_mask(R_IQKINF, B_IQKINF_VER, 0x2a);
                b.pw32_mask(R_IQKCH, 0x000f << (pa * 16), 0);
                b.pw32_mask(R_IQKCH, 0x00f0 << (pa * 16), 0);
                b.pw32_mask(R_IQKCH, 0xff00 << (pa * 16), u32::from(self.ch));
                b.pw32_mask(R_IQKINF2, 0x0000_00ff, 0xd);
                // 백업 (`_rfk_backup_bb_reg`·`_rfk_backup_rf_reg`)
                for (i, r) in BACKUP_BB_REGS.into_iter().enumerate() {
                    self.bak_bb[i] = b.pr32(r);
                }
                for (i, r) in BACKUP_RF_REGS.into_iter().enumerate() {
                    self.bak_rf[i] = rfr(b, path, r, RFREG_MASK);
                }
                // 읽기가 하나라도 실패(전부 1)면 칩이 응답하지 않는 것이다: 아무것도 바꾸지 않고 이 경로의 IQK 를 건너뛴다
                if self.bak_bb.contains(&0xFFFF_FFFF) || self.bak_rf.contains(&INV_RF_DATA) {
                    self.fail_mask |= F_RFREAD;
                    if p == 0 {
                        self.pc = Pc::Iqk(1, Iq::Start);
                    } else {
                        self.finish(b);
                    }
                    return;
                }
                self.in_iqk = p + 1;
                // `_iqk_macbb_setting` → `_iqk_preset`
                run_ops(b, &IQK_SET_DEFS_NONDBCC_PATH01);
                b.pw32_mask(R_COEF_SEL + po, B_COEF_SEL_IQC, 0);
                b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_G2, 0);
                b.rf_write(path, RR_RSV1, RR_RSV1_RST, 0);
                b.pw32_mask(R_NCTL_RPT, MASKDWORD, 0x0000_0080);
                b.pw32_clr(R_NCTL_RW, MASKDWORD);
                b.pw32_mask(R_KIP_SYSCFG, MASKDWORD, 0x81ff_010a);
                b.pw32_mask(R_KPATH_CFG, MASKDWORD, 0x0020_0000);
                b.pw32_mask(R_MDPK_RX_DCK, MASKDWORD, 0x8000_0000);
                b.pw32_clr(R_LOAD_COEF + po, MASKDWORD);
                // `_iqk_by_path`: `_iqk_txclk_setting`
                b.pw32_mask(R_CFIR_SYS + po, MASKDWORD, 0xce00_0a08);
                self.iqk_try = 0;
                self.pc = Pc::Iqk(p, Iq::LokSetup);
            }
            Iq::LokSetup => {
                if self.lok_setup_shot(b, p) {
                    self.begin_wait(b, 9);
                    self.pc = Pc::IqkShot(p, Iq::LokMid);
                } else {
                    self.iqk_bad = true;
                }
            }
            Iq::LokMid => {
                b.delay_us(10);
                b.pw32_mask(R_KIP_IQP + po, MASKDWORD, 0x09);
                shot_kick(b, p, Shot::LokFine);
                self.begin_wait(b, 9);
                self.pc = Pc::IqkShot(p, Iq::LokEnd);
            }
            Iq::LokEnd => {
                // `_lok_finetune_check`: 코어 I·Q 가 2..=0x1d 안이어야 한다 (읽기 실패도 실패로 본다)
                let tmp = rfr(b, path, RR_TXMO, RFREG_MASK);
                let ci = (tmp & RR_TXMO_COI) >> RR_TXMO_COI.trailing_zeros();
                let cq = (tmp & RR_TXMO_COQ) >> RR_TXMO_COQ.trailing_zeros();
                let fail = tmp == INV_RF_DATA || !(2..=0x1d).contains(&ci) || !(2..=0x1d).contains(&cq);
                self.iqk_try += 1;
                if fail && self.iqk_try < 3 {
                    self.pc = Pc::Iqk(p, Iq::LokSetup);
                } else {
                    if fail {
                        self.fail_mask |= F_LOK;
                    }
                    self.pc = Pc::Iqk(p, Iq::Txk(0));
                }
            }
            Iq::Txk(gp) => {
                const G_TXGAIN: [u32; 4] = [0x60e8, 0x60f0, 0x61e8, 0x61ED];
                const G_ITQT: [u32; 4] = [0x09, 0x12, 0x12, 0x12];
                const G_ATTSMXR: [u32; 4] = [0x0, 0x1, 0x1, 0x1];
                let g = usize::from(gp);
                b.pw32_mask(R_RFGAIN_BND + po, B_RFGAIN_BND, 0x08);
                b.rf_write(path, RR_GAINTX, RR_GAINTX_ALL, G_TXGAIN[g]);
                b.rf_write(path, RR_TXG1, RR_TXG1_ATT1, G_ATTSMXR[g]);
                b.rf_write(path, RR_TXG2, RR_TXG2_ATT0, G_ATTSMXR[g]);
                b.pw32_mask(R_KIP_IQP + po, MASKDWORD, G_ITQT[g]);
                b.pw32_clr(R_IQK_RES + po, B_IQK_RES_TXCFIR);
                b.pw32_set(R_CFIR_LUT + po, B_CFIR_LUT_SEL);
                b.pw32_set(R_CFIR_LUT + po, B_CFIR_LUT_G3);
                b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_GP, u32::from(gp));
                b.pw32_clr(R_NCTL_N1, B_NCTL_N1_CIP);
                shot_kick(b, p, Shot::Txk);
                self.begin_wait(b, 9);
                self.pc = Pc::IqkShot(p, Iq::TxkPost(gp));
            }
            Iq::TxkPost(gp) => {
                b.pw32_mask(R_IQKINF, 1 << (8 + u32::from(gp) + pa * 4), u32::from(self.shot_to));
                if gp < 3 {
                    self.pc = Pc::Iqk(p, Iq::Txk(gp + 1));
                } else {
                    self.nb_tx = 0x4000_0000;
                    b.pw32_mask(R_IQK_RES + po, B_IQK_RES_TXCFIR, 0x5);
                    let _ = b.pr32(R_TXIQC + po);
                    self.pc = Pc::Iqk(p, Iq::RxSetup);
                }
            }
            Iq::RxSetup => {
                // `_iqk_rxclk_setting` (20 MHz)
                b.pw32_mask(R_CFIR_SYS + po, MASKDWORD, 0x4400_0a08);
                b.pw32_mask(R_P0_RXCK + (pa << 13), B_P0_RXCK_VAL, 0x1);
                b.pw32_set(R_P0_RXCK + (pa << 13), B_P0_RXCK_ON);
                b.pw32_set(R_UPD_CLK_ADC, B_UPD_CLK_ADC_ON);
                b.pw32_clr(R_UPD_CLK_ADC, B_UPD_CLK_ADC_VAL);
                // `_iqk_rxk_setting` (2.4 GHz)
                b.pw32_set(R_P0_NRBW + (pa << 13), B_P0_NRBW_DBG);
                b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15, 0x3);
                b.pw32_mask(R_ANAPAR, B_ANAPAR_15, 0xa041);
                b.delay_us(1);
                b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H2, 0x3);
                b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 0x0);
                b.delay_us(1);
                b.pw32_mask(R_ANAPAR, B_ANAPAR_FLTRST, 0x1);
                b.pw32_mask(R_ANAPAR_PW15, B_ANAPAR_PW15_H2, 0x0);
                b.delay_us(1);
                b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0303);
                b.pw32_mask(R_ADC_FIFO, B_ADC_FIFO_RXK, 0x0000);
                b.rf_write(path, RR_MOD, RR_MOD_MASK, RR_MOD_V_RXK2);
                b.rf_write(path, RR_RXK, RR_RXK_SEL2G, 0x1);
                let tmp = rfr(b, path, RR_CFGCH, RFREG_MASK);
                if tmp == INV_RF_DATA {
                    self.iqk_bad = true;
                    return;
                }
                b.rf_write(path, RR_RSV4, RFREG_MASK, tmp);
                b.rf_write(path, RR_RXKPLL, RR_RXKPLL_OFF, 0x13);
                b.rf_write(path, RR_RXKPLL, RR_RXKPLL_POW, 0x0);
                b.rf_write(path, RR_RXKPLL, RR_RXKPLL_POW, 0x1);
                b.delay_us(128);
                // `_iqk_nbrxk` (2.4 GHz)
                b.rf_write(path, RR_MOD, RR_MOD_M_RXG, 0x1E0);
                b.rf_write(path, RR_RXBB, RR_RXBB_C2G, 0x15);
                b.rf_write(path, RR_RXBB, RR_RXBB_C1G, 0x0);
                b.pw32_set(R_IQK_CFG, B_IQK_CFG_SET);
                let rf0 = rfr(b, path, RR_MOD, RFREG_MASK);
                if rf0 == INV_RF_DATA {
                    self.iqk_bad = true;
                    return;
                }
                b.pw32_mask(R_IQK_DIF2, B_IQK_DIF2_RXPI, rf0 | self.syn);
                b.pw32_mask(R_IQK_COM, MASKDWORD, 0x4001_0100);
                b.pw32_clr(R_IQK_RES + po, B_IQK_RES_RXCFIR);
                b.pw32_set(R_CFIR_LUT + po, B_CFIR_LUT_SEL);
                b.pw32_clr(R_CFIR_LUT + po, B_CFIR_LUT_G3);
                b.pw32_mask(R_CFIR_LUT + po, B_CFIR_LUT_GP, 0);
                b.pw32_set(R_IOQ_IQK_DPK, B_IOQ_IQK_DPK_EN);
                b.pw32_clr(R_NCTL_N1, B_NCTL_N1_CIP);
                shot_kick(b, p, Shot::NbRxk);
                self.begin_wait(b, 9);
                self.pc = Pc::IqkShot(p, Iq::RxPost);
            }
            Iq::RxPost => {
                b.rf_write(path, RR_RXK, RR_RXK_SEL2G, 0x0);
                b.rf_write(path, RR_RXKPLL, RR_RXKPLL_POW, 0x0);
                // 원샷이 끝났고 읽기가 정상일 때만 결과를 쓴다. 아니면 원본이 실패 때 쓰는 값
                let v = b.pr32(R_RXIQC + po);
                if !self.shot_to && v != 0xFFFF_FFFF {
                    self.nb_rx = v | 0x2;
                } else {
                    self.nb_rx = 0x4000_0002;
                }
                // `_iqk_info_iqk`
                b.pw32_mask(R_IQKINF, 1 << (pa * 4), 0);
                b.pw32_mask(R_IQKINF, 2 << (pa * 4), 0);
                b.pw32_mask(R_IQKINF, 4 << (pa * 4), 0);
                b.pw32_mask(R_IQKINF, 8 << (pa * 4), 0);
                let _ = b.pr32(R_IQK_RES + po);
                let _ = b.pr32(R_TXIQC + po);
                let _ = b.pr32(R_RXIQC + po);
                b.pw32_mask(R_IQKINF2, B_IQKINF2_KCNT, self.iqk_times & 0xff);
                let tmp = b.pr32_mask(R_IQKINF, 0x0000_000f << (pa * 4));
                if tmp != 0 {
                    self.iqk_fail_cnt = self.iqk_fail_cnt.wrapping_add(1);
                }
                b.pw32_mask(R_IQKINF2, 0x00ff_0000 << (pa * 4), self.iqk_fail_cnt & 0xff);
                self.pc = Pc::Iqk(p, Iq::Restore);
            }
            Iq::Restore => {
                if self.nb_tx == 0 {
                    self.nb_tx = 0x4000_0000;
                }
                if self.nb_rx == 0 {
                    self.nb_rx = 0x4000_0002;
                }
                self.iqk_restore_all(b, p);
                self.in_iqk = 0;
                if p == 0 {
                    self.iqk_bad = false;
                    self.pc = Pc::Iqk(1, Iq::Start);
                } else {
                    self.finish(b);
                }
            }
        }
    }
}

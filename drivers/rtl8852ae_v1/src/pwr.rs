// made in Kim.T.W. 수정일 : 2026-12-20
//! 전원 켜기·끄기 (리눅스 `rtw8852a.c` 의 표 `rtw8852a_pwron`·`rtw8852a_pwroff` 를 `mac.c` 의 `rtw89_mac_pwr_seq` 방식으로 돌림, xtal SI 읽기 쓰기, `core.c` 의 `rtw89_read_chip_ver`).
//! 8852B 와 달리 8852A 는 코드 함수가 아니라 **표 방식**이다 (`pwr_on_func = NULL`).
//! 원본: Copyright(c) 2019-2022 Realtek Corporation, SPDX GPL-2.0 OR BSD-3-Clause (BSD-3-Clause 쪽). 표는 `tools/gen_pwr.py` 가 원본에서 뽑고(`pwr_tables.rs`), `tests` 가 원본을 따로 다시 읽어 대조한다.

use crate::io::{ffs, Bus, RegIo};
use crate::pwr_tables::{PWR_OFF, PWR_ON};
use crate::regs::*;

/// 칩 판 번호 (`enum rtw89_cv`: CAV = 0, CBV = 1, CCV = 2)
pub const CV_CAV: u8 = 0;
pub const CV_CBV: u8 = 1;

/// 실패 코드 (호스트 기록용 — `dev::Rtw89` 의 단계 번호와 따로, 각 함수의 이유)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PwrErr {
    /// 칩이 이미 켜져 있다 (`rtw89_mac_reset_pwr_state_ax` 의 `-EBUSY`)
    AlreadyOn,
    /// 레지스터 기다림 시간 초과 (몇 번째 기다림인지)
    Timeout(u8),
    /// xtal SI 명령이 끝나지 않음
    XtalSi,
    /// 표의 알 수 없는 명령
    BadCmd,
}

/// 리눅스 `rtw89_mac_write_xtal_si_ax`: 명령 쓰고 `CMD_POLL` 이 꺼질 때까지 (50 µs 간격, 50 ms)
pub fn xtal_write<B: Bus>(b: &mut B, offset: u8, val: u8, mask: u8) -> Result<(), PwrErr> {
    let v = (u32::from(offset) << ffs(B_AX_WL_XTAL_SI_ADDR_MASK))
        | (u32::from(val) << ffs(B_AX_WL_XTAL_SI_DATA_MASK))
        | (u32::from(mask) << ffs(B_AX_WL_XTAL_SI_BITMASK_MASK))
        | (XTAL_SI_NORMAL_WRITE << ffs(B_AX_WL_XTAL_SI_MODE_MASK))
        | B_AX_WL_XTAL_SI_CMD_POLL;
    b.w32(R_AX_WLAN_XTAL_SI_CTRL, v);
    b.poll32(R_AX_WLAN_XTAL_SI_CTRL, 50, 50_000, |x| x & B_AX_WL_XTAL_SI_CMD_POLL == 0).map_err(|_| PwrErr::XtalSi)?;
    Ok(())
}

/// 리눅스 `rtw89_mac_read_xtal_si_ax`
pub fn xtal_read<B: Bus>(b: &mut B, offset: u8) -> Result<u8, PwrErr> {
    let v = (u32::from(offset) << ffs(B_AX_WL_XTAL_SI_ADDR_MASK))
        | (XTAL_SI_NORMAL_READ << ffs(B_AX_WL_XTAL_SI_MODE_MASK))
        | B_AX_WL_XTAL_SI_CMD_POLL;
    b.w32(R_AX_WLAN_XTAL_SI_CTRL, v);
    let r = b.poll32(R_AX_WLAN_XTAL_SI_CTRL, 50, 50_000, |x| x & B_AX_WL_XTAL_SI_CMD_POLL == 0).map_err(|_| PwrErr::XtalSi)?;
    Ok(((r & B_AX_WL_XTAL_SI_DATA_MASK) >> ffs(B_AX_WL_XTAL_SI_DATA_MASK)) as u8)
}

/// 칩 판 (`rtw89_read_chip_ver`): cv = `R_AX_SYS_CFG1[15:12]`. 8852A 는 cv ≤ CBV 일 때 `R_AX_GPIO0_7_FUNC_SEL` 이 0xDEADBEEF 면 CAV, 아니면 CBV.
/// acv 는 8852B 계열·BE 만 읽으므로 8852A 는 0 (`rtw89_is_rtl885xb`).
pub fn read_chip_ver<B: Bus>(b: &mut B) -> (u8, u8) {
    let mut cv = b.get32(R_AX_SYS_CFG1, B_AX_CHIP_VER_MASK) as u8;
    if cv <= CV_CBV {
        cv = if b.r32(R_AX_GPIO0_7_FUNC_SEL) == RTW89_R32_DEAD { CV_CAV } else { CV_CBV };
    }
    (cv, 0)
}

/// `rtw89_mac_reset_pwr_state_ax`: 이미 켜져 있으면 실패
fn reset_pwr_state<B: Bus>(b: &mut B) -> Result<(), PwrErr> {
    let v = b.get32(R_AX_IC_PWR_STATE, B_AX_WLMAC_PWR_STE_MASK);
    if v == MAC_AX_MAC_ON {
        return Err(PwrErr::AlreadyOn);
    }
    Ok(())
}

/// 표 줄의 명령 번호 (`PWR_CMD_*`)
const CMD_WRITE: u8 = 0;
const CMD_POLL: u8 = 1;
const CMD_DELAY: u8 = 2;
const CMD_END: u8 = 3;
/// 연결 종류 마스크 (`PWR_INTF_MSK_PCIE`)
pub const INTF_PCIE: u8 = 0x04;

/// 전원 켜기에 필요한 값 (표 방식이라 칩 판만 쓴다)
#[derive(Clone, Copy, Default)]
pub struct PwrCtx {
    /// 칩 판 (0 = CAV, 1 = CBV, 2 = CCV ...)
    pub cv: u8,
}

/// `rtw89_mac_sub_pwr_seq`: 표 하나를 칩 판·연결 마스크로 걸러 돌린다.
/// 끄기용(막는 판): 기다림(`PWR_CMD_POLL`)은 20 ms 까지만 막는다. 켜기는 `pwr_on_step` 이 리눅스처럼 최대 2 초를 걸음으로 나눠 기다린다. 지연 명령은 8852A 표에 없어 쓰지 않는다.
pub fn run_seq<B: Bus>(b: &mut B, tbl: &[(u16, u8, u8, u8, u8, u8)], cv: u8, intf: u8) -> Result<(), PwrErr> {
    let cv_msk = if cv < 8 { 1u8 << cv } else { 0 };
    for &(addr, cvm, intfm, cmd, msk, val) in tbl {
        if cmd == CMD_END {
            break;
        }
        if intfm & intf == 0 || cvm & cv_msk == 0 {
            continue;
        }
        let a = u32::from(addr);
        match cmd {
            CMD_WRITE => {
                let v = (b.r8(a) & !msk) | (val & msk);
                b.w8(a, v);
            }
            CMD_POLL => {
                b.poll8(a, 1000, 20_000, |v| (v ^ val) & msk == 0).map_err(|_| PwrErr::Timeout(addr as u8))?;
            }
            CMD_DELAY => return Err(PwrErr::BadCmd),
            _ => return Err(PwrErr::BadCmd),
        }
    }
    Ok(())
}

/// 기다림 한 줄의 최대 시간 (리눅스 `PWR_POLL_CNT` 2000 × 1 ms = 2 초)
pub const POLL_MAX_MS: u32 = 2000;

/// 전원 켜기를 걸음으로 나눠 돌리는 진행 상태
#[derive(Clone, Copy, Default)]
pub struct PwrSeq {
    idx: usize,
    began: bool,
    /// 지금 기다리는 줄을 처음 본 시각(ms)
    poll_t0: Option<u32>,
}

/// `rtw89_mac_power_switch(on)` 의 한 걸음: 이미 켜져 있으면 실패, 아니면 `rtw8852a_pwron` 표를 돌린다.
/// 쓰기 줄은 곧바로 이어 가고, 기다림 줄은 **한 번만 읽고** 안 맞으면 `Ok(false)` 로 돌려준다(부르는 쪽이 1 ms 쉬었다가 다시 부른다).
/// 한 줄 최대 2 초(리눅스와 같음)이고 넘으면 `Timeout`. 한 걸음에 오래 막히지 않는다.
pub fn pwr_on_step<B: Bus>(b: &mut B, c: &PwrCtx, st: &mut PwrSeq) -> Result<bool, PwrErr> {
    if !st.began {
        reset_pwr_state(b)?;
        st.began = true;
    }
    let cv_msk = if c.cv < 8 { 1u8 << c.cv } else { 0 };
    while st.idx < PWR_ON.len() {
        let (addr, cvm, intfm, cmd, msk, val) = PWR_ON[st.idx];
        if cmd == CMD_END {
            break;
        }
        if intfm & INTF_PCIE == 0 || cvm & cv_msk == 0 {
            st.idx += 1;
            continue;
        }
        let a = u32::from(addr);
        match cmd {
            CMD_WRITE => {
                let v = (b.r8(a) & !msk) | (val & msk);
                b.w8(a, v);
            }
            CMD_POLL => {
                if (b.r8(a) ^ val) & msk != 0 {
                    let now = b.ms();
                    let t0 = *st.poll_t0.get_or_insert(now);
                    if now.wrapping_sub(t0) >= POLL_MAX_MS {
                        return Err(PwrErr::Timeout(addr as u8));
                    }
                    return Ok(false);
                }
                st.poll_t0 = None;
            }
            _ => return Err(PwrErr::BadCmd),
        }
        st.idx += 1;
    }
    Ok(true)
}

/// 막는 판 (시험·단순 호출용): 걸음을 1 ms 간격으로 끝까지
pub fn pwr_on<B: Bus>(b: &mut B, c: &PwrCtx) -> Result<(), PwrErr> {
    let mut st = PwrSeq::default();
    while !pwr_on_step(b, c, &mut st)? {
        b.delay_us(1000);
    }
    Ok(())
}

/// `rtw89_mac_power_switch(off)`: `rtw8852a_pwroff` 표. 호스트가 끌 때 쓴다.
pub fn pwr_off<B: Bus>(b: &mut B, cv: u8) -> Result<(), PwrErr> {
    run_seq(b, &PWR_OFF, cv, INTF_PCIE)
}

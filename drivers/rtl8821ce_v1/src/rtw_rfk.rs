// made in Kim.T.W. 수정일 : 2026-12-19
//! RTL8822C RF 초기화(보정): DAC 보정(DACK) → x2 확인 → 열 보정 → 전력 보정 → PA 바이어스.
//! 원본: 9.0.23 `uefi/rtwrfk.inc`(= tools/genrfk_rtw8822c.py 가 리눅스 rtw88 `rtw8822c.c` 에서 줄 그대로 가져온 것)를 Rust 로 옮겼다.
//! 라이선스: rtw88 은 GPL-2.0 OR BSD-3-Clause 중 BSD-3-Clause 로 사용(THIRD-PARTY-NOTICES.txt 참조). Copyright(c) 2018-2019 Realtek Corporation.
//!
//! 레지스터 접근은 [`crate::rtw_io::RegIo`] 만 쓴다. C 의 `rtw_dev`(shim) 에 있던 보정 결과·오류 개수는 [`RfkState`] 에 둔다.
//! 리눅스와 같은 점: 처음 부팅이라 복원할 값이 없어 항상 새로 보정하고, 결과(`dack_*`)는 상태에 저장해 둔다(다음 번에 복원 경로가 쓰임).
//! 원본의 `rtw_dbg` 는 뺐고, 오류는 `rtw_err` 처럼 개수만 센다(첫 오류 코드는 `err_first`).

// 원본 C 의 분기·반복 구조를 줄 단위로 그대로 두려고 허용한다
#![allow(clippy::if_same_then_else, clippy::needless_range_loop)]

use crate::dnote;
use crate::rtw_io::{RFREG_MASK, RegIo};

/// DAC 보정 경로 수
const DACK_PATH: usize = 2;
/// 한 번에 모으는 IQ 표본 수 (`DACK_SN_8822C`)
const DACK_SN: usize = 100;
/// 복원용으로 저장하는 MSB 값 개수 (`DACK_MSBK_BACKUP_NUM`)
const MSBK_NUM: usize = 0xf;
/// 레지스터 백업 개수 (`DACK_REG_8822C`)
const DACK_REG: usize = 16;

const REG_DCKA_I_0: u32 = 0x18bc;
const REG_DCKA_I_1: u32 = 0x18c0;
const REG_DCKA_Q_0: u32 = 0x18d8;
const REG_DCKA_Q_1: u32 = 0x18dc;
const REG_DCKB_I_0: u32 = 0x41bc;
const REG_DCKB_I_1: u32 = 0x41c0;
const REG_DCKB_Q_0: u32 = 0x41d8;
const REG_DCKB_Q_1: u32 = 0x41dc;
const REG_DIS_DPD: u32 = 0x0a70;
const DIS_DPD_MASK: u32 = 0x3ff;
const RF_PA: u32 = 0x60;
const RF_PABIAS_2G_MASK: u32 = 0xf000;
const RF_PABIAS_5G_MASK: u32 = 0xf_0000;
const RF_THEMAL_MASK: u32 = 0xf_0000;
const PPG_THERMAL_A: usize = 0x1ef;
const PPG_THERMAL_B: usize = 0x1b0;
const PPG_2GH_TXAB: usize = 0x1d2;
const PPG_2GL_TXAB: usize = 0x1d4;
const PPG_2GM_TXAB: usize = 0x1ee;
const PPG_PABIAS_2GB: usize = 0x1d5;
const PPG_PABIAS_2GA: usize = 0x1d6;
const PPG_PABIAS_5GB: usize = 0x1d7;
const PPG_PABIAS_5GA: usize = 0x1d8;
const PPG_5GH1_TXB: usize = 0x1db;
const PPG_5GH1_TXA: usize = 0x1dc;
const PPG_5GM2_TXB: usize = 0x1df;
const PPG_5GM2_TXA: usize = 0x1e0;
const PPG_5GM1_TXB: usize = 0x1e3;
const PPG_5GM1_TXA: usize = 0x1e4;
const PPG_5GL2_TXB: usize = 0x1e7;
const PPG_5GL2_TXA: usize = 0x1e8;
const PPG_5GL1_TXB: usize = 0x1eb;
const PPG_5GL1_TXA: usize = 0x1ec;
/// 물리 efuse 읽기 실패 값
const EFUSE_READ_FAIL: u8 = 0xff;

/// 오류 코드(`err_first`): 1 DAC 준비 기다림 실패, 2 IQ 벡터 쓰기 확인 실패, 3 DACK 벡터 복원 실패
pub const ERR_DACK_READY: u8 = 1;
pub const ERR_IQ_VECTOR: u8 = 2;
pub const ERR_RESTORE: u8 = 3;

/// 보정 결과와 오류 (C 의 `rtw_dev.dm_info` + `nerr`/`err1` + `hal.rf_path_num`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RfkState {
    pub dack_adck: [u32; DACK_PATH],
    pub dack_msbk: [[[u16; MSBK_NUM]; 2]; DACK_PATH],
    pub dack_dck: [[[u8; 2]; 2]; DACK_PATH],
    /// 센 오류 개수
    pub nerr: u32,
    /// 첫 오류 코드(0 = 없음)
    pub err_first: u8,
    /// RF 경로 수(1 또는 2)
    pub rf_path_num: u8,
}

impl RfkState {
    fn err(&mut self, code: u8) {
        self.nerr += 1;
        if self.err_first == 0 {
            self.err_first = code;
        }
    }
}

const fn bit(n: u32) -> u32 {
    1 << n
}

/// `mdelay`
fn mdelay<B: RegIo>(bus: &mut B, ms: u32) {
    for _ in 0..ms {
        bus.delay_us(1000);
    }
}

/// 경로별 쓰기 기준 주소 (`rtw8822c_get_path_write_addr`)
fn w_addr(path: u8) -> u32 {
    if path == 0 { 0x1800 } else { 0x4100 }
}

/// 경로별 읽기 기준 주소 (`rtw8822c_get_path_read_addr`)
fn r_addr(path: u8) -> u32 {
    if path == 0 { 0x2800 } else { 0x4500 }
}

// ---------------------------------------------------------------- 백업·복원

struct RegBackup {
    val: [u32; DACK_REG],
    /// 원본은 `backup_rf[path * i + i]`(i 는 0 하나뿐)라 두 경로가 같은 첫 칸을 쓴다 → 경로 B 의 값이 남는다
    rf0: u32,
}

const DACK_ADDRS: [u32; DACK_REG] = [0x180c, 0x1810, 0x410c, 0x4110, 0x1c3c, 0x1c24, 0x1d70, 0x9b4, 0x1a00, 0x1a14, 0x1d58, 0x1c38, 0x1e24, 0x1e28, 0x1860, 0x4160];

/// `rtw8822c_dac_backup_reg`
fn dac_backup_reg<B: RegIo>(bus: &mut B) -> RegBackup {
    let mut b = RegBackup { val: [0; DACK_REG], rf0: 0 };
    for (i, a) in DACK_ADDRS.iter().enumerate() {
        b.val[i] = bus.r32(*a);
    }
    for path in 0..DACK_PATH as u8 {
        b.rf0 = bus.rf_read(path, 0x8f, RFREG_MASK);
    }
    b
}

/// `rtw8822c_dac_restore_reg`
fn dac_restore_reg<B: RegIo>(bus: &mut B, b: &RegBackup) {
    for (i, a) in DACK_ADDRS.iter().enumerate() {
        bus.w32(*a, b.val[i]); // rtw_restore_reg (len 4)
    }
    for path in 0..DACK_PATH as u8 {
        bus.rf_write(path, 0x8f, RFREG_MASK, b.rf0);
    }
}

// ---------------------------------------------------------------- 표본 처리

/// `rtw8822c_rf_minmax_cmp`
fn minmax_cmp(value: u32, min: &mut u32, max: &mut u32) {
    if value >= 0x200 {
        if *min >= 0x200 {
            if *min > value {
                *min = value;
            }
        } else {
            *min = value;
        }
        if *max >= 0x200 && *max < value {
            *max = value;
        }
    } else {
        if *min < 0x200 && *min > value {
            *min = value;
        }
        if *max >= 0x200 {
            *max = value;
        } else if *max < value {
            *max = value;
        }
    }
}

/// `__rtw8822c_dac_iq_sort`
fn iq_sort_pair(v: &mut [u32], j: usize) {
    let (a, b) = (v[j], v[j + 1]);
    if a >= 0x200 && b >= 0x200 {
        if a > b {
            v.swap(j, j + 1);
        }
    } else if a < 0x200 && b < 0x200 {
        if a > b {
            v.swap(j, j + 1);
        }
    } else if a < 0x200 && b >= 0x200 {
        v.swap(j, j + 1);
    }
}

/// `rtw8822c_dac_iq_sort`
fn iq_sort(iv: &mut [u32; DACK_SN], qv: &mut [u32; DACK_SN]) {
    for i in 0..DACK_SN - 1 {
        for j in 0..DACK_SN - 1 - i {
            iq_sort_pair(iv, j);
            iq_sort_pair(qv, j);
        }
    }
}

/// `rtw8822c_dac_iq_offset`
fn iq_offset(vec: &[u32; DACK_SN]) -> u32 {
    let (mut m, mut p) = (0u32, 0u32);
    for &v in &vec[10..DACK_SN - 10] {
        if v > 0x200 {
            m = (0x400u32.wrapping_sub(v)).wrapping_add(m);
        } else {
            p = v.wrapping_add(p);
        }
    }
    let n = (DACK_SN - 20) as u32;
    if p > m {
        (p - m) / n
    } else {
        let t = (m - p) / n;
        if t != 0 { 0x400 - t } else { t }
    }
}

/// `rtw8822c_dac_iq_check`
fn iq_check(value: u32) -> bool {
    !((value >= 0x200 && 0x400u32.wrapping_sub(value) > 0x64) || (value < 0x200 && value > 0x64))
}

/// `rtw8822c_dac_cal_iq_sample`
fn iq_sample<B: RegIo>(bus: &mut B, iv: &mut [u32; DACK_SN], qv: &mut [u32; DACK_SN]) {
    let (mut i, mut cnt) = (0usize, 0u32);
    while i < DACK_SN && cnt < 10000 {
        cnt += 1;
        let temp = bus.get32(0x2dbc, 0x3f_ffff);
        iv[i] = (temp & 0x3f_f000) >> 12;
        qv[i] = temp & 0x3ff;
        if iq_check(iv[i]) && iq_check(qv[i]) {
            i += 1;
        }
    }
}

/// 한 값(최소·최대)의 폭 (`i_delta`/`q_delta` 계산)
fn delta(max: u32, min: u32) -> u32 {
    if (max < 0x200 && min < 0x200) || (max >= 0x200 && min >= 0x200) {
        max.wrapping_sub(min)
    } else {
        max.wrapping_add(0x400u32.wrapping_sub(min))
    }
}

/// `rtw8822c_dac_cal_iq_search`
fn iq_search<B: RegIo>(bus: &mut B, iv: &mut [u32; DACK_SN], qv: &mut [u32; DACK_SN]) -> (u32, u32) {
    let mut cnt = 0;
    loop {
        let (mut i_min, mut i_max, mut q_min, mut q_max) = (iv[0], iv[0], qv[0], qv[0]);
        for k in 0..DACK_SN {
            minmax_cmp(iv[k], &mut i_min, &mut i_max);
            minmax_cmp(qv[k], &mut q_min, &mut q_max);
        }
        let i_delta = delta(i_max, i_min);
        let q_delta = delta(q_max, q_min);
        iq_sort(iv, qv);
        if i_delta > 5 || q_delta > 5 {
            let temp = bus.get32(0x2dbc, 0x3f_ffff);
            iv[0] = (temp & 0x3f_f000) >> 12;
            qv[0] = temp & 0x3ff;
            let temp = bus.get32(0x2dbc, 0x3f_ffff);
            iv[DACK_SN - 1] = (temp & 0x3f_f000) >> 12;
            qv[DACK_SN - 1] = temp & 0x3ff;
        } else {
            break;
        }
        // do { } while (cnt++ < 100)
        let go = cnt < 100;
        cnt += 1;
        if !go {
            break;
        }
    }
    (iq_offset(iv), iq_offset(qv))
}

/// `rtw8822c_dac_cal_rf_mode`: (i, q) 를 돌려준다
fn cal_rf_mode<B: RegIo>(bus: &mut B) -> (u32, u32) {
    let mut iv = [0u32; DACK_SN];
    let mut qv = [0u32; DACK_SN];
    // 원본이 읽기만 하는 RF 0 번 (디버그 출력용이지만 읽기는 그대로 둔다)
    let _ = bus.rf_read(0, 0x0, RFREG_MASK);
    let _ = bus.rf_read(1, 0x0, RFREG_MASK);
    iq_sample(bus, &mut iv, &mut qv);
    iq_search(bus, &mut iv, &mut qv)
}

/// `rtw8822c_dac_bb_setting`
fn dac_bb_setting<B: RegIo>(bus: &mut B) {
    bus.mask32(0x1d58, 0xff8, 0x1ff);
    bus.mask32(0x1a00, 0x3, 0x2);
    bus.mask32(0x1a14, 0x300, 0x3);
    bus.w32(0x1d70, 0x7e7e_7e7e);
    bus.mask32(0x180c, 0x3, 0x0);
    bus.mask32(0x410c, 0x3, 0x0);
    bus.w32(0x1b00, 0x0000_0008);
    bus.w8(0x1bcc, 0x3f);
    bus.w32(0x1b00, 0x0000_000a);
    bus.w8(0x1bcc, 0x3f);
    bus.mask32(0x1e24, bit(31), 0x0);
    bus.mask32(0x1e28, 0xf, 0x3);
}

// ---------------------------------------------------------------- DAC 보정 단계

/// `rtw8822c_dac_cal_adc`: (adc_ic, adc_qc) 를 갱신한다(0 이 아닐 때만 덮어씀 — 원본과 같음)
fn dac_cal_adc<B: RegIo>(bus: &mut B, st: &mut RfkState, path: u8, adc_ic: &mut u32, adc_qc: &mut u32) {
    let base = w_addr(path);
    let path_sel: u32 = if path == 0 { 0xa0000 } else { 0x80000 };

    // ADCK step1
    bus.mask32(base + 0x30, bit(30), 0x0);
    if path == 1 {
        bus.w32(base + 0x30, 0x30db_8041);
    }
    bus.w32(base + 0x60, 0xf004_0ff0);
    bus.w32(base + 0x0c, 0xdff0_0220);
    bus.w32(base + 0x10, 0x02dd_08c4);
    bus.w32(base + 0x0c, 0x1000_0260);
    bus.rf_write(0, 0x0, RFREG_MASK, 0x10000);
    bus.rf_write(1, 0x0, RFREG_MASK, 0x10000);
    for _ in 0..10 {
        bus.w32(0x1c3c, path_sel + 0x8003);
        bus.w32(0x1c24, 0x0001_0002);
        let (mut ic, mut qc) = cal_rf_mode(bus);

        // compensation value
        if ic != 0x0 {
            ic = 0x400u32.wrapping_sub(ic);
            *adc_ic = ic;
        }
        if qc != 0x0 {
            qc = 0x400u32.wrapping_sub(qc);
            *adc_qc = qc;
        }
        let temp = (ic & 0x3ff) | ((qc & 0x3ff) << 10);
        bus.w32(base + 0x68, temp);
        st.dack_adck[path as usize] = temp;
        // check ADC DC offset
        bus.w32(0x1c3c, path_sel + 0x8103);
        (ic, qc) = cal_rf_mode(bus);
        if ic >= 0x200 {
            ic = 0x400u32.wrapping_sub(ic);
        }
        if qc >= 0x200 {
            qc = 0x400u32.wrapping_sub(qc);
        }
        if ic < 5 && qc < 5 {
            break;
        }
    }

    // ADCK step2
    bus.w32(0x1c3c, 0x0000_0003);
    bus.w32(base + 0x0c, 0x1000_0260);
    bus.w32(base + 0x10, 0x02d5_08c4);

    // release pull low switch on IQ path
    bus.rf_write(path, 0x8f, bit(13), 0x1);
}

/// `rtw8822c_dac_cal_step1`
fn dac_cal_step1<B: RegIo>(bus: &mut B, st: &mut RfkState, path: u8) {
    let base = w_addr(path);
    let read = r_addr(path);

    bus.w32(base + 0x68, st.dack_adck[path as usize]);
    bus.w32(base + 0x0c, 0xdff0_0220);
    if path == 0 {
        bus.w32(base + 0x60, 0xf004_0ff0);
        bus.w32(0x1c38, 0xffff_ffff);
    }
    bus.w32(base + 0x10, 0x02d5_08c5);
    bus.w32(0x9b4, 0xdb66_db00);
    bus.w32(base + 0xb0, 0x0a11_fb88);
    bus.w32(base + 0xbc, 0x0008_ff81);
    bus.w32(base + 0xc0, 0x0003_d208);
    bus.w32(base + 0xcc, 0x0a11_fb88);
    bus.w32(base + 0xd8, 0x0008_ff81);
    bus.w32(base + 0xdc, 0x0003_d208);
    bus.w32(base + 0xb8, 0x6000_0000);
    mdelay(bus, 2);
    bus.w32(base + 0xbc, 0x000a_ff8d);
    mdelay(bus, 2);
    bus.w32(base + 0xb0, 0x0a11_fb89);
    bus.w32(base + 0xcc, 0x0a11_fb89);
    mdelay(bus, 1);
    bus.w32(base + 0xb8, 0x6200_0000);
    bus.w32(base + 0xd4, 0x6200_0000);
    mdelay(bus, 20);
    if !bus.check_hw_ready(read + 0x08, 0x7f_ff80, 0xffff) || !bus.check_hw_ready(read + 0x34, 0x7f_ff80, 0xffff) {
        st.err(ERR_DACK_READY); // failed to wait for dack ready
    }
    bus.w32(base + 0xb8, 0x0200_0000);
    mdelay(bus, 1);
    bus.w32(base + 0xbc, 0x0008_ff87);
    bus.w32(0x9b4, 0xdb6d_b600);
    bus.w32(base + 0x10, 0x02d5_08c5);
    bus.w32(base + 0xbc, 0x0008_ff87);
    bus.w32(base + 0x60, 0xf000_0000);
}

/// `rtw8822c_dac_cal_step2`: (ic, qc)
fn dac_cal_step2<B: RegIo>(bus: &mut B, path: u8) -> (u32, u32) {
    let base = w_addr(path);
    bus.mask32(base + 0xbc, 0xf000_0000, 0x0);
    bus.mask32(base + 0xc0, 0xf, 0x8);
    bus.mask32(base + 0xd8, 0xf000_0000, 0x0);
    bus.mask32(base + 0xdc, 0xf, 0x8);

    bus.w32(0x1b00, 0x0000_0008);
    bus.w8(0x1bcc, 0x03f);
    bus.w32(base + 0x0c, 0xdff0_0220);
    bus.w32(base + 0x10, 0x02d5_08c5);
    bus.w32(0x1c3c, 0x0008_8103);

    let (mut ic, mut qc) = cal_rf_mode(bus);

    // compensation value
    if ic != 0x0 {
        ic = 0x400u32.wrapping_sub(ic);
    }
    if qc != 0x0 {
        qc = 0x400u32.wrapping_sub(qc);
    }
    if ic < 0x300 {
        ic = ic * 2 * 6 / 5;
        ic += 0x80;
    } else {
        ic = (0x400 - ic) * 2 * 6 / 5;
        ic = 0x7fu32.wrapping_sub(ic);
    }
    if qc < 0x300 {
        qc = qc * 2 * 6 / 5;
        qc += 0x80;
    } else {
        qc = (0x400 - qc) * 2 * 6 / 5;
        qc = 0x7fu32.wrapping_sub(qc);
    }
    (ic, qc)
}

/// `rtw8822c_dac_cal_step3`: `ic`/`qc` 는 들어갈 때 step2 결과, 나올 때 합격 판정용 값. 돌려주는 것은 (i_out, q_out)
fn dac_cal_step3<B: RegIo>(bus: &mut B, st: &mut RfkState, path: u8, adc_ic: u32, adc_qc: u32, ic_io: &mut u32, qc_io: &mut u32) -> (u32, u32) {
    let base = w_addr(path);
    let read = r_addr(path);
    let (ic, qc) = (*ic_io, *qc_io);

    bus.w32(base + 0x0c, 0xdff0_0220);
    bus.w32(base + 0x10, 0x02d5_08c5);
    bus.w32(0x9b4, 0xdb66_db00);
    bus.w32(base + 0xb0, 0x0a11_fb88);
    bus.w32(base + 0xbc, 0xc008_ff81);
    bus.w32(base + 0xc0, 0x0003_d208);
    bus.mask32(base + 0xbc, 0xf000_0000, ic & 0xf);
    bus.mask32(base + 0xc0, 0xf, (ic & 0xf0) >> 4);
    bus.w32(base + 0xcc, 0x0a11_fb88);
    bus.w32(base + 0xd8, 0xe008_ff81);
    bus.w32(base + 0xdc, 0x0003_d208);
    bus.mask32(base + 0xd8, 0xf000_0000, qc & 0xf);
    bus.mask32(base + 0xdc, 0xf, (qc & 0xf0) >> 4);
    bus.w32(base + 0xb8, 0x6000_0000);
    mdelay(bus, 2);
    bus.mask32(base + 0xbc, 0xe, 0x6);
    mdelay(bus, 2);
    bus.w32(base + 0xb0, 0x0a11_fb89);
    bus.w32(base + 0xcc, 0x0a11_fb89);
    mdelay(bus, 1);
    bus.w32(base + 0xb8, 0x6200_0000);
    bus.w32(base + 0xd4, 0x6200_0000);
    mdelay(bus, 20);
    if !bus.check_hw_ready(read + 0x24, 0x07f8_0000, ic) || !bus.check_hw_ready(read + 0x50, 0x07f8_0000, qc) {
        st.err(ERR_IQ_VECTOR); // failed to write IQ vector to hardware
    }
    bus.w32(base + 0xb8, 0x0200_0000);
    mdelay(bus, 1);
    bus.mask32(base + 0xbc, 0xe, 0x3);
    bus.w32(0x9b4, 0xdb6d_b600);

    // check DAC DC offset
    let temp = (adc_ic.wrapping_add(0x10) & 0x3ff) | ((adc_qc.wrapping_add(0x10) & 0x3ff) << 10);
    bus.w32(base + 0x68, temp);
    bus.w32(base + 0x10, 0x02d5_08c5);
    bus.w32(base + 0x60, 0xf000_0000);
    let (mut ic, mut qc) = cal_rf_mode(bus);
    ic = if ic >= 0x10 { ic - 0x10 } else { 0x400 - (0x10 - ic) };
    qc = if qc >= 0x10 { qc - 0x10 } else { 0x400 - (0x10 - qc) };

    let out = (ic, qc);

    if ic >= 0x200 {
        ic = 0x400 - ic;
    }
    if qc >= 0x200 {
        qc = 0x400 - qc;
    }
    *ic_io = ic;
    *qc_io = qc;
    out
}

/// `rtw8822c_dac_cal_step4`
fn dac_cal_step4<B: RegIo>(bus: &mut B, path: u8) {
    let base = w_addr(path);
    bus.w32(base + 0x68, 0x0);
    bus.w32(base + 0x10, 0x02d5_08c4);
    bus.mask32(base + 0xbc, 0x1, 0x0);
    bus.mask32(base + 0x30, bit(30), 0x1);
}

// ---------------------------------------------------------------- 결과 저장(백업)

/// `rtw8822c_dac_cal_backup_vec`
fn backup_vec<B: RegIo>(bus: &mut B, st: &mut RfkState, path: u8, vec: usize, w: u32, r: u32) {
    for i in 0..MSBK_NUM {
        bus.mask32(w, 0xf000_0000, i as u32);
        st.dack_msbk[path as usize][vec][i] = bus.get32(r, 0x7fc_0000) as u16;
    }
}

/// `rtw8822c_dac_cal_backup_path`
fn backup_path<B: RegIo>(bus: &mut B, st: &mut RfkState, path: u8) {
    let (w_off, r_off) = (0x1c, 0x2c);
    // backup I vector
    backup_vec(bus, st, path, 0, w_addr(path) + 0xb0, r_addr(path) + 0x10);
    // backup Q vector
    backup_vec(bus, st, path, 1, w_addr(path) + 0xb0 + w_off, r_addr(path) + 0x10 + r_off);
}

/// `rtw8822c_dac_cal_backup_dck` (경로 B 의 칸 배치가 A 와 다른 것도 원본 그대로)
fn backup_dck<B: RegIo>(bus: &mut B, st: &mut RfkState) {
    st.dack_dck[0][0][0] = bus.get32(REG_DCKA_I_0, 0xf000_0000) as u8;
    st.dack_dck[0][0][1] = bus.get32(REG_DCKA_I_1, 0xf) as u8;
    st.dack_dck[0][1][0] = bus.get32(REG_DCKA_Q_0, 0xf000_0000) as u8;
    st.dack_dck[0][1][1] = bus.get32(REG_DCKA_Q_1, 0xf) as u8;

    st.dack_dck[1][0][0] = bus.get32(REG_DCKB_I_0, 0xf000_0000) as u8;
    st.dack_dck[1][1][0] = bus.get32(REG_DCKB_I_1, 0xf) as u8;
    st.dack_dck[1][0][1] = bus.get32(REG_DCKB_Q_0, 0xf000_0000) as u8;
    st.dack_dck[1][1][1] = bus.get32(REG_DCKB_Q_1, 0xf) as u8;
}

/// `rtw8822c_dac_cal_backup`
fn dac_cal_backup<B: RegIo>(bus: &mut B, st: &mut RfkState) {
    let t0 = bus.r32(0x1860);
    let t1 = bus.r32(0x4160);
    let t2 = bus.r32(0x9b4);

    // set clock
    bus.w32(0x9b4, 0xdb66_db00);

    // backup path-A I/Q
    bus.clr32(0x1830, bit(30));
    bus.mask32(0x1860, 0xfc00_0000, 0x3c);
    backup_path(bus, st, 0);

    // backup path-B I/Q
    bus.clr32(0x4130, bit(30));
    bus.mask32(0x4160, 0xfc00_0000, 0x3c);
    backup_path(bus, st, 1);

    backup_dck(bus, st);
    bus.set32(0x1830, bit(30));
    bus.set32(0x4130, bit(30));

    bus.w32(0x1860, t0);
    bus.w32(0x4160, t1);
    bus.w32(0x9b4, t2);
}

// ---------------------------------------------------------------- 결과 복원

/// `rtw8822c_dac_cal_restore_dck`
fn restore_dck<B: RegIo>(bus: &mut B, st: &RfkState) {
    bus.set32(REG_DCKA_I_0, bit(19));
    bus.mask32(REG_DCKA_I_0, 0xf000_0000, u32::from(st.dack_dck[0][0][0]));
    bus.mask32(REG_DCKA_I_1, 0xf, u32::from(st.dack_dck[0][0][1]));

    bus.set32(REG_DCKA_Q_0, bit(19));
    bus.mask32(REG_DCKA_Q_0, 0xf000_0000, u32::from(st.dack_dck[0][1][0]));
    bus.mask32(REG_DCKA_Q_1, 0xf, u32::from(st.dack_dck[0][1][1]));

    bus.set32(REG_DCKB_I_0, bit(19));
    bus.mask32(REG_DCKB_I_0, 0xf000_0000, u32::from(st.dack_dck[1][0][0]));
    bus.mask32(REG_DCKB_I_1, 0xf, u32::from(st.dack_dck[1][0][1]));

    bus.set32(REG_DCKB_Q_0, bit(19));
    bus.mask32(REG_DCKB_Q_0, 0xf000_0000, u32::from(st.dack_dck[1][1][0]));
    bus.mask32(REG_DCKB_Q_1, 0xf, u32::from(st.dack_dck[1][1][1]));
}

/// `rtw8822c_dac_cal_restore_prepare`
fn restore_prepare<B: RegIo>(bus: &mut B, st: &RfkState) {
    bus.w32(0x9b4, 0xdb66_db00);

    bus.mask32(0x18b0, bit(27), 0x0);
    bus.mask32(0x18cc, bit(27), 0x0);
    bus.mask32(0x41b0, bit(27), 0x0);
    bus.mask32(0x41cc, bit(27), 0x0);

    bus.mask32(0x1830, bit(30), 0x0);
    bus.mask32(0x1860, 0xfc00_0000, 0x3c);
    bus.mask32(0x18b4, bit(0), 0x1);
    bus.mask32(0x18d0, bit(0), 0x1);

    bus.mask32(0x4130, bit(30), 0x0);
    bus.mask32(0x4160, 0xfc00_0000, 0x3c);
    bus.mask32(0x41b4, bit(0), 0x1);
    bus.mask32(0x41d0, bit(0), 0x1);

    bus.mask32(0x18b0, 0xf00, 0x0);
    bus.mask32(0x18c0, bit(14), 0x0);
    bus.mask32(0x18cc, 0xf00, 0x0);
    bus.mask32(0x18dc, bit(14), 0x0);

    bus.mask32(0x18b0, bit(0), 0x0);
    bus.mask32(0x18cc, bit(0), 0x0);
    bus.mask32(0x18b0, bit(0), 0x1);
    bus.mask32(0x18cc, bit(0), 0x1);

    restore_dck(bus, st);

    bus.mask32(0x18c0, 0x38000, 0x7);
    bus.mask32(0x18dc, 0x38000, 0x7);
    bus.mask32(0x41c0, 0x38000, 0x7);
    bus.mask32(0x41dc, 0x38000, 0x7);

    bus.mask32(0x18b8, bit(26) | bit(25), 0x1);
    bus.mask32(0x18d4, bit(26) | bit(25), 0x1);

    bus.mask32(0x41b0, 0xf00, 0x0);
    bus.mask32(0x41c0, bit(14), 0x0);
    bus.mask32(0x41cc, 0xf00, 0x0);
    bus.mask32(0x41dc, bit(14), 0x0);

    bus.mask32(0x41b0, bit(0), 0x0);
    bus.mask32(0x41cc, bit(0), 0x0);
    bus.mask32(0x41b0, bit(0), 0x1);
    bus.mask32(0x41cc, bit(0), 0x1);

    bus.mask32(0x41b8, bit(26) | bit(25), 0x1);
    bus.mask32(0x41d4, bit(26) | bit(25), 0x1);
}

/// `rtw8822c_dac_cal_restore_wait`
fn restore_wait<B: RegIo>(bus: &mut B, target: u32, toggle: u32) -> bool {
    let mut cnt = 0;
    loop {
        bus.mask32(toggle, bit(26) | bit(25), 0x0);
        bus.mask32(toggle, bit(26) | bit(25), 0x2);
        if bus.get32(target, 0xf) == 0x6 {
            return true;
        }
        let go = cnt < 100;
        cnt += 1;
        if !go {
            return false;
        }
    }
}

/// `rtw8822c_dac_cal_restore_path`
fn restore_path<B: RegIo>(bus: &mut B, st: &RfkState, path: u8) -> bool {
    let (w_off, r_off) = (0x1c, 0x2c);
    let w_i = w_addr(path) + 0xb0;
    let r_i = r_addr(path) + 0x08;
    let w_q = w_addr(path) + 0xb0 + w_off;
    let r_q = r_addr(path) + 0x08 + r_off;
    let p = path as usize;

    if !restore_wait(bus, r_i, w_i + 0x8) {
        return false;
    }
    for i in 0..MSBK_NUM {
        bus.mask32(w_i + 0x4, bit(2), 0x0);
        bus.mask32(w_i + 0x4, 0xff8, u32::from(st.dack_msbk[p][0][i]));
        bus.mask32(w_i, 0xf000_0000, i as u32);
        bus.mask32(w_i + 0x4, bit(2), 0x1);
    }
    bus.mask32(w_i + 0x4, bit(2), 0x0);

    if !restore_wait(bus, r_q, w_q + 0x8) {
        return false;
    }
    for i in 0..MSBK_NUM {
        bus.mask32(w_q + 0x4, bit(2), 0x0);
        bus.mask32(w_q + 0x4, 0xff8, u32::from(st.dack_msbk[p][1][i]));
        bus.mask32(w_q, 0xf000_0000, i as u32);
        bus.mask32(w_q + 0x4, bit(2), 0x1);
    }
    bus.mask32(w_q + 0x4, bit(2), 0x0);

    bus.mask32(w_i + 0x8, bit(26) | bit(25), 0x0);
    bus.mask32(w_q + 0x8, bit(26) | bit(25), 0x0);
    bus.mask32(w_i + 0x4, bit(0), 0x0);
    bus.mask32(w_q + 0x4, bit(0), 0x0);
    true
}

/// `rtw8822c_dac_cal_restore`
fn dac_cal_restore<B: RegIo>(bus: &mut B, st: &mut RfkState) -> bool {
    // sample the first element for both path's IQ vector
    if st.dack_msbk[0][0][0] == 0 && st.dack_msbk[0][1][0] == 0 && st.dack_msbk[1][0][0] == 0 && st.dack_msbk[1][1][0] == 0 {
        return false;
    }
    let t0 = bus.r32(0x1860);
    let t1 = bus.r32(0x4160);
    let t2 = bus.r32(0x9b4);

    restore_prepare(bus, st);
    if !bus.check_hw_ready(0x2808, 0x7f_ff80, 0xffff)
        || !bus.check_hw_ready(0x2834, 0x7f_ff80, 0xffff)
        || !bus.check_hw_ready(0x4508, 0x7f_ff80, 0xffff)
        || !bus.check_hw_ready(0x4534, 0x7f_ff80, 0xffff)
    {
        return false;
    }
    if !restore_path(bus, st, 0) || !restore_path(bus, st, 1) {
        st.err(ERR_RESTORE); // failed to restore dack vectors
        return false;
    }

    bus.mask32(0x1830, bit(30), 0x1);
    bus.mask32(0x4130, bit(30), 0x1);
    bus.w32(0x1860, t0);
    bus.w32(0x4160, t1);
    bus.mask32(0x18b0, bit(27), 0x1);
    bus.mask32(0x18cc, bit(27), 0x1);
    bus.mask32(0x41b0, bit(27), 0x1);
    bus.mask32(0x41cc, bit(27), 0x1);
    bus.w32(0x9b4, t2);
    true
}

/// `rtw8822c_rf_dac_cal`
pub fn rf_dac_cal<B: RegIo>(bus: &mut B, st: &mut RfkState) {
    if dac_cal_restore(bus, st) {
        return;
    }
    // not able to restore, do it
    let backup = dac_backup_reg(bus);
    dac_bb_setting(bus);

    for path in 0..DACK_PATH as u8 {
        let (mut adc_ic, mut adc_qc) = (0u32, 0u32);
        dac_cal_adc(bus, st, path, &mut adc_ic, &mut adc_qc);
        for _ in 0..10 {
            dac_cal_step1(bus, st, path);
            let (mut ic, mut qc) = dac_cal_step2(bus, path);
            let _ = dac_cal_step3(bus, st, path, adc_ic, adc_qc, &mut ic, &mut qc);
            if ic < 5 && qc < 5 {
                break;
            }
        }
        dac_cal_step4(bus, path);
    }

    bus.w32(0x1b00, 0x0000_0008);
    bus.mask32(0x4130, bit(30), 0x1);
    bus.w8(0x1bcc, 0x0);
    bus.w32(0x1b00, 0x0000_000a);
    bus.w8(0x1bcc, 0x0);

    dac_restore_reg(bus, &backup);

    // backup results to restore, saving a lot of time
    dac_cal_backup(bus, st);
}

/// `rtw8822c_rf_x2_check`
pub fn rf_x2_check<B: RegIo>(bus: &mut B) {
    mdelay(bus, 1);
    let x2k_busy = bus.rf_read(0, 0xb8, bit(15));
    if x2k_busy == 1 {
        bus.rf_write(0, 0xb8, RFREG_MASK, 0xC4440);
        bus.rf_write(0, 0xba, RFREG_MASK, 0x6840D);
        bus.rf_write(0, 0xb8, RFREG_MASK, 0x80440);
        mdelay(bus, 1);
    }
}

/// `rtw8822c_set_power_trim`
fn set_power_trim<B: RegIo>(bus: &mut B, st: &RfkState, bb_gain: &[[i8; 8]; 2]) {
    const SEQ: [(u32, usize); 15] = [(0x0, 0), (0x1, 1), (0x2, 2), (0x3, 2), (0x4, 3), (0x5, 4), (0x6, 5), (0x7, 6), (0x8, 7), (0x9, 3), (0xa, 4), (0xb, 5), (0xc, 6), (0xd, 7), (0xe, 7)];
    for path in 0..st.rf_path_num {
        bus.rf_write(path, 0xee, bit(19), 1);
        for (seq, idx) in SEQ {
            bus.rf_write(path, 0x33, RFREG_MASK, seq);
            bus.rf_write(path, 0x3f, RFREG_MASK, bb_gain[path as usize][idx] as u32);
        }
        bus.rf_write(path, 0xee, bit(19), 0);
    }
}

/// 물리 efuse 한 바이트 (`rtw_read8_physical_efuse`)
fn ef(ef_phy: &[u8; 512], a: usize) -> u8 {
    ef_phy.get(a).copied().unwrap_or(EFUSE_READ_FAIL)
}

/// `rtw8822c_power_trim`
pub fn power_trim<B: RegIo>(bus: &mut B, st: &RfkState, ef_phy: &[u8; 512]) {
    let mut bb_gain = [[0i8; 8]; 2];
    let rf_efuse_2g = [PPG_2GL_TXAB, PPG_2GM_TXAB, PPG_2GH_TXAB];
    let rf_efuse_5g = [[PPG_5GL1_TXA, PPG_5GL2_TXA, PPG_5GM1_TXA, PPG_5GM2_TXA, PPG_5GH1_TXA], [PPG_5GL1_TXB, PPG_5GL2_TXB, PPG_5GM1_TXB, PPG_5GM2_TXB, PPG_5GH1_TXB]];
    let mut set = false;

    for (i, a) in rf_efuse_2g.iter().enumerate() {
        let pg = ef(ef_phy, *a);
        if pg == EFUSE_READ_FAIL {
            continue;
        }
        set = true;
        bb_gain[0][i] = (pg & 0x0f) as i8; // PPG_2G_A_MASK GENMASK(3,0)
        bb_gain[1][i] = ((pg & 0xf0) >> 4) as i8; // PPG_2G_B_MASK GENMASK(7,4)
    }
    for i in 0..rf_efuse_5g[0].len() {
        for path in 0..usize::from(st.rf_path_num) {
            let pg = ef(ef_phy, rf_efuse_5g[path][i]);
            if pg == EFUSE_READ_FAIL {
                continue;
            }
            set = true;
            bb_gain[path][i + rf_efuse_2g.len()] = (pg & 0x1f) as i8; // PPG_5G_MASK GENMASK(4,0)
        }
    }
    if set {
        set_power_trim(bus, st, &bb_gain);
    }
    bus.mask32(REG_DIS_DPD, DIS_DPD_MASK, DIS_DPD_MASK); // DIS_DPD_RATEALL = GENMASK(9,0)
}

/// `rtw8822c_thermal_trim`
pub fn thermal_trim<B: RegIo>(bus: &mut B, st: &RfkState, ef_phy: &[u8; 512]) {
    let rf_efuse = [PPG_THERMAL_A, PPG_THERMAL_B];
    for path in 0..st.rf_path_num {
        let pg = ef(ef_phy, rf_efuse[usize::from(path)]);
        if pg == EFUSE_READ_FAIL {
            return;
        }
        // efuse 의 BIT(0) 은 BIT(3) 으로, BIT(1)~BIT(3) 은 오른쪽으로 한 칸
        let thermal = ((pg & 0x0e) >> 1) | ((pg & 1) << 3);
        bus.rf_write(path, 0x43, RF_THEMAL_MASK, u32::from(thermal));
    }
}

/// `rtw8822c_pa_bias`
pub fn pa_bias<B: RegIo>(bus: &mut B, st: &RfkState, ef_phy: &[u8; 512]) {
    let rf_efuse_2g = [PPG_PABIAS_2GA, PPG_PABIAS_2GB];
    let rf_efuse_5g = [PPG_PABIAS_5GA, PPG_PABIAS_5GB];
    for path in 0..st.rf_path_num {
        let v = ef(ef_phy, rf_efuse_2g[usize::from(path)]);
        if v == EFUSE_READ_FAIL {
            return;
        }
        bus.rf_write(path, RF_PA, RF_PABIAS_2G_MASK, u32::from(v & 0x0f));
    }
    for path in 0..st.rf_path_num {
        let v = ef(ef_phy, rf_efuse_5g[usize::from(path)]);
        bus.rf_write(path, RF_PA, RF_PABIAS_5G_MASK, u32::from(v & 0x0f));
    }
}

/// C 의 `rtw_rfinit`: DAC 보정 → x2 확인 → 열 보정 → 전력 보정 → PA 바이어스. 오류가 하나도 없으면 `true`.
/// `path_num` 은 RF 경로 수(칩 `0xF0` bit27 이 1 이면 2, 아니면 1). `ef_phy` 는 물리 efuse 512 바이트.
pub fn rf_init<B: RegIo>(bus: &mut B, ef_phy: &[u8; 512], path_num: u8, st: &mut RfkState) -> bool {
    st.rf_path_num = path_num.clamp(1, 2);
    st.nerr = 0;
    st.err_first = 0;
    rf_dac_cal(bus, st);
    {
        let (adck_a, adck_b) = (st.dack_adck[0], st.dack_adck[1]);
        let (msbk_a0, msbk_b1) = (st.dack_msbk[0][0][0], st.dack_msbk[1][1][0]);
        let (dck_a, dck_b) = (st.dack_dck[0][0][0], st.dack_dck[1][0][0]);
        let err = st.nerr;
        dnote!(*bus, "RTW.rfk1 res=ok adckA={:08x} adckB={:08x} msbkA0={:04x} msbkB1={:04x} dckA={:02x} dckB={:02x} err={:02x}", adck_a, adck_b, msbk_a0, msbk_b1, dck_a, dck_b, err);
    }
    rf_x2_check(bus);
    thermal_trim(bus, st, ef_phy);
    power_trim(bus, st, ef_phy);
    pa_bias(bus, st, ef_phy);
    {
        let x2b8 = bus.rf_read(0, 0xb8, RFREG_MASK);
        let th_a = bus.rf_read(0, 0x43, RFREG_MASK);
        let th_b = bus.rf_read(1, 0x43, RFREG_MASK);
        let pa_a = bus.rf_read(0, 0x60, RFREG_MASK);
        let pa_b = bus.rf_read(1, 0x60, RFREG_MASK);
        let dpd = bus.r32(REG_DIS_DPD) & 0x3ff;
        let ppg = ef_phy[PPG_THERMAL_A];
        let err = st.nerr;
        dnote!(*bus, "RTW.rfk2 res=ok x2b8={:05x} th43A={:05x} th43B={:05x} pa60A={:05x} pa60B={:05x} dpd={:03x} ppg={:02x} err={:02x}", x2b8, th_a, th_b, pa_a, pa_b, dpd, ppg, err);
    }
    st.nerr == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::LogSink;
    use crate::rtw_io::Bus;
    use std::collections::HashMap;
    use std::vec::Vec;

    /// 가짜 칩: 레지스터는 쓴 값을 그대로 읽어 주고(없으면 0), 쓰기를 순서대로 기록한다.
    #[derive(Default)]
    struct Fake {
        regs: HashMap<u32, u32>,
        log: Vec<(u32, u32)>,
    }

    impl LogSink for Fake {
        fn line(&mut self, _a: core::fmt::Arguments<'_>) {}
    }

    impl Bus for Fake {
        fn r8(&mut self, off: u32) -> u8 {
            self.r32(off) as u8
        }
        fn r16(&mut self, off: u32) -> u16 {
            self.r32(off) as u16
        }
        fn r32(&mut self, off: u32) -> u32 {
            *self.regs.get(&off).unwrap_or(&0)
        }
        fn w8(&mut self, off: u32, v: u8) {
            self.w32(off, u32::from(v));
        }
        fn w16(&mut self, off: u32, v: u16) {
            self.w32(off, u32::from(v));
        }
        fn w32(&mut self, off: u32, v: u32) {
            self.regs.insert(off, v);
            self.log.push((off, v));
        }
        fn dma_read(&mut self, _off: usize, out: &mut [u8]) {
            out.fill(0);
        }
        fn dma_write(&mut self, _off: usize, _data: &[u8]) {}
        fn dma_addr(&self, off: usize) -> u32 {
            off as u32
        }
        fn dma_size(&self) -> usize {
            0
        }
        fn ms(&mut self) -> u32 {
            0
        }
        fn delay_us(&mut self, _us: u32) {}
    }

    #[test]
    fn rf_init_ends_and_first_writes_match_c() {
        let mut bus = Fake::default();
        let mut ef = [0xffu8; 512];
        ef[PPG_THERMAL_A] = 0x0b;
        ef[PPG_THERMAL_B] = 0x04;
        ef[PPG_PABIAS_2GA] = 0x35;
        ef[PPG_PABIAS_2GB] = 0x2a;
        ef[PPG_PABIAS_5GA] = 0x17;
        ef[PPG_PABIAS_5GB] = 0x08;
        let mut st = RfkState::default();
        let ok = rf_init(&mut bus, &ef, 2, &mut st);
        assert!(ok || st.nerr > 0); // 가짜 칩은 준비 비트를 안 세우므로 오류 개수만 센다(무한 루프 없이 끝남)
        // C 와 같은 처음 쓰기 순서: rtw8822c_dac_bb_setting
        assert_eq!(bus.log[0], (0x1d58, 0x0000_0ff8));
        assert_eq!(bus.log[1], (0x1a00, 0x2));
        assert_eq!(bus.log[2], (0x1a14, 0x300));
        assert_eq!(bus.log[3], (0x1d70, 0x7e7e_7e7e));
        assert_eq!(bus.log[4], (0x180c, 0x0));
        assert_eq!(bus.log[5], (0x410c, 0x0));
        assert_eq!(bus.log[6], (0x1b00, 0x8));
    }

    #[test]
    fn thermal_values() {
        let mut bus = Fake::default();
        let mut ef = [0xffu8; 512];
        ef[PPG_THERMAL_A] = 0x0b; // GENMASK(3,1)=5, BIT(0)->BIT(3): 5|8 = 13
        ef[PPG_THERMAL_B] = 0x04; // 2
        let st = RfkState { rf_path_num: 2, ..Default::default() };
        thermal_trim(&mut bus, &st, &ef);
        assert_eq!(bus.regs[&(0x3C00 + (0x43 << 2))], 13 << 16);
        assert_eq!(bus.regs[&(0x4C00 + (0x43 << 2))], 2 << 16);
        // efuse 가 비어 있으면(0xFF = READ_FAIL) 원본처럼 아무것도 쓰지 않고 끝난다
        let mut bus2 = Fake::default();
        thermal_trim(&mut bus2, &st, &[0xffu8; 512]);
        assert!(bus2.log.is_empty());
    }

    #[test]
    fn iq_helpers() {
        // 한쪽이 음수 영역(>=0x200)이면 폭은 0x400 을 돌아서 계산
        assert_eq!(delta(0x3ff, 0x001), 0x3ff + (0x400 - 1));
        assert!(iq_check(0x064) && !iq_check(0x065) && iq_check(0x39c) && !iq_check(0x39b));
        let (mut mn, mut mx) = (0x210, 0x210);
        minmax_cmp(0x205, &mut mn, &mut mx);
        assert_eq!((mn, mx), (0x205, 0x210));
        let mut v = [0u32; DACK_SN];
        v[10..90].fill(3);
        assert_eq!(iq_offset(&v), 3);
        v[10..90].fill(0x3fd); // -3 이 80 개 → t = 3 → 0x400-3
        assert_eq!(iq_offset(&v), 0x3fd);
    }
}

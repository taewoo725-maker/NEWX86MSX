// made in Kim.T.W. 수정일 : 2026-11-28
//! YM2608 (OPNA: FM 6채널 + SSG + ADPCM-A 리듬 + ADPCM-B, SuperSoniqs Makoto 카트리지용) — 9.0.23 `src/ym2608.c`·`ym2608.h`·`ym2608_tab.h` 이식.
//!
//! 원본은 ymfm (<https://github.com/aaronsgiles/ymfm>, Copyright (c) 2021, Aaron Giles, BSD-3-Clause) 의 YM2608 구현
//! (`ymfm_opn`·`ymfm_fm`·`ymfm_ssg`·`ymfm_adpcm`)을 C 로 옮긴 것이고, 이 파일은 그 C 를 다시 줄 단위로 옮긴 것이다.
//! ymfm 의 저작권·조건은 `LICENSE-ymfm` 에 있다(BSD 3-Clause). 이 파일 자체의 이식 부분은 이 프로젝트 코드(GPL-3.0-or-later, 작성자 KimTaeWoo).
//!
//! 정수 계산의 형·순서는 원본(C) 그대로다 — 출력이 비트 단위로 같아야 한다. `testdata/ym2608_ref_expected.txt`(C 원본으로 만든
//! 표본·상태 해시)와 비교하는 시험이 있다. 표는 `ym2608_tab.h` 에서 스크립트로 뽑아 옮겼다(손으로 옮기지 않음).
//!
//! 쓰는 법: 칩은 평범한 구조체이고, 바깥과 주고받는 곳(타이머·바쁨·IRQ·ADPCM 메모리)은 [`Ym2608Iface`] 를 호출마다 빌려 준다
//! (원본은 모듈 안 전역 `g_intf`). 타이머는 `set_timer` 로 받은 클록 수가 지나면 기계가 [`Ym2608::timer_expired`] 를 부른다.
//! 소리는 [`Ym2608::generate`] 로 표본마다 3개(FM 왼쪽·FM 오른쪽·SSG) — 표본율은 [`Ym2608::sample_rate`].

/// ADPCM-A 리듬 롬 접근 / ADPCM-B 외부 메모리 접근 / SSG 입출력 포트 (원본 `YM_ACCESS_*`)
pub const ACCESS_IO: u8 = 0;
pub const ACCESS_ADPCM_A: u8 = 1;
pub const ACCESS_ADPCM_B: u8 = 2;

/// 해상도 (원본 `YM_FIDELITY_*`): MAX = 클록/8, MIN = 클록/48, MED = 클록/24
pub const FIDELITY_MAX: u8 = 0;
pub const FIDELITY_MIN: u8 = 1;
pub const FIDELITY_MED: u8 = 2;

/// 칩 밖과 주고받는 곳 (ymfm 의 `ymfm_interface` 와 같은 일). 호출마다 칩에 빌려 준다.
pub trait Ym2608Iface {
    /// `clocks` 뒤에 [`Ym2608::timer_expired`]`(tnum)`. 음수 = 취소
    fn set_timer(&mut self, tnum: u32, clocks: i32);
    fn set_busy_end(&mut self, _clocks: u32) {}
    fn is_busy(&self) -> bool {
        false
    }
    fn update_irq(&mut self, _asserted: bool) {}
    /// [`ACCESS_ADPCM_A`] = 리듬 롬, [`ACCESS_ADPCM_B`] = 외부 메모리, [`ACCESS_IO`] = SSG 포트 A(0)·B(1)
    fn ext_read(&mut self, access: u8, address: u32) -> u8;
    fn ext_write(&mut self, _access: u8, _address: u32, _data: u8) {}
}

static YM_SIN_TABLE: [u16; 256] = [
    0x859, 0x6C3, 0x607, 0x58B, 0x52E, 0x4E4, 0x4A6, 0x471,
    0x443, 0x41A, 0x3F5, 0x3D3, 0x3B5, 0x398, 0x37E, 0x365,
    0x34E, 0x339, 0x324, 0x311, 0x2FF, 0x2ED, 0x2DC, 0x2CD,
    0x2BD, 0x2AF, 0x2A0, 0x293, 0x286, 0x279, 0x26D, 0x261,
    0x256, 0x24B, 0x240, 0x236, 0x22C, 0x222, 0x218, 0x20F,
    0x206, 0x1FD, 0x1F5, 0x1EC, 0x1E4, 0x1DC, 0x1D4, 0x1CD,
    0x1C5, 0x1BE, 0x1B7, 0x1B0, 0x1A9, 0x1A2, 0x19B, 0x195,
    0x18F, 0x188, 0x182, 0x17C, 0x177, 0x171, 0x16B, 0x166,
    0x160, 0x15B, 0x155, 0x150, 0x14B, 0x146, 0x141, 0x13C,
    0x137, 0x133, 0x12E, 0x129, 0x125, 0x121, 0x11C, 0x118,
    0x114, 0x10F, 0x10B, 0x107, 0x103, 0xFF, 0xFB, 0xF8,
    0xF4, 0xF0, 0xEC, 0xE9, 0xE5, 0xE2, 0xDE, 0xDB,
    0xD7, 0xD4, 0xD1, 0xCD, 0xCA, 0xC7, 0xC4, 0xC1,
    0xBE, 0xBB, 0xB8, 0xB5, 0xB2, 0xAF, 0xAC, 0xA9,
    0xA7, 0xA4, 0xA1, 0x9F, 0x9C, 0x99, 0x97, 0x94,
    0x92, 0x8F, 0x8D, 0x8A, 0x88, 0x86, 0x83, 0x81,
    0x7F, 0x7D, 0x7A, 0x78, 0x76, 0x74, 0x72, 0x70,
    0x6E, 0x6C, 0x6A, 0x68, 0x66, 0x64, 0x62, 0x60,
    0x5E, 0x5C, 0x5B, 0x59, 0x57, 0x55, 0x53, 0x52,
    0x50, 0x4E, 0x4D, 0x4B, 0x4A, 0x48, 0x46, 0x45,
    0x43, 0x42, 0x40, 0x3F, 0x3E, 0x3C, 0x3B, 0x39,
    0x38, 0x37, 0x35, 0x34, 0x33, 0x31, 0x30, 0x2F,
    0x2E, 0x2D, 0x2B, 0x2A, 0x29, 0x28, 0x27, 0x26,
    0x25, 0x24, 0x23, 0x22, 0x21, 0x20, 0x1F, 0x1E,
    0x1D, 0x1C, 0x1B, 0x1A, 0x19, 0x18, 0x17, 0x17,
    0x16, 0x15, 0x14, 0x14, 0x13, 0x12, 0x11, 0x11,
    0x10, 0xF, 0xF, 0xE, 0xD, 0xD, 0xC, 0xC,
    0xB, 0xA, 0xA, 0x9, 0x9, 0x8, 0x8, 0x7,
    0x7, 0x7, 0x6, 0x6, 0x5, 0x5, 0x5, 0x4,
    0x4, 0x4, 0x3, 0x3, 0x3, 0x2, 0x2, 0x2,
    0x2, 0x1, 0x1, 0x1, 0x1, 0x1, 0x1, 0x1,
    0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
];

static YM_POWER_TABLE: [u16; 256] = [
    0x1FE8, 0x1FD4, 0x1FBC, 0x1FA8, 0x1F90, 0x1F7C, 0x1F68, 0x1F50,
    0x1F3C, 0x1F24, 0x1F10, 0x1EFC, 0x1EE4, 0x1ED0, 0x1EB8, 0x1EA4,
    0x1E90, 0x1E7C, 0x1E64, 0x1E50, 0x1E3C, 0x1E28, 0x1E10, 0x1DFC,
    0x1DE8, 0x1DD4, 0x1DC0, 0x1DA8, 0x1D94, 0x1D80, 0x1D6C, 0x1D58,
    0x1D44, 0x1D30, 0x1D1C, 0x1D08, 0x1CF4, 0x1CE0, 0x1CCC, 0x1CB8,
    0x1CA4, 0x1C90, 0x1C7C, 0x1C68, 0x1C54, 0x1C40, 0x1C2C, 0x1C18,
    0x1C08, 0x1BF4, 0x1BE0, 0x1BCC, 0x1BB8, 0x1BA4, 0x1B94, 0x1B80,
    0x1B6C, 0x1B58, 0x1B48, 0x1B34, 0x1B20, 0x1B10, 0x1AFC, 0x1AE8,
    0x1AD4, 0x1AC4, 0x1AB0, 0x1AA0, 0x1A8C, 0x1A78, 0x1A68, 0x1A54,
    0x1A44, 0x1A30, 0x1A20, 0x1A0C, 0x19FC, 0x19E8, 0x19D8, 0x19C4,
    0x19B4, 0x19A0, 0x1990, 0x197C, 0x196C, 0x195C, 0x1948, 0x1938,
    0x1924, 0x1914, 0x1904, 0x18F0, 0x18E0, 0x18D0, 0x18C0, 0x18AC,
    0x189C, 0x188C, 0x1878, 0x1868, 0x1858, 0x1848, 0x1838, 0x1824,
    0x1814, 0x1804, 0x17F4, 0x17E4, 0x17D4, 0x17C0, 0x17B0, 0x17A0,
    0x1790, 0x1780, 0x1770, 0x1760, 0x1750, 0x1740, 0x1730, 0x1720,
    0x1710, 0x1700, 0x16F0, 0x16E0, 0x16D0, 0x16C0, 0x16B0, 0x16A0,
    0x1690, 0x1680, 0x1670, 0x1664, 0x1654, 0x1644, 0x1634, 0x1624,
    0x1614, 0x1604, 0x15F8, 0x15E8, 0x15D8, 0x15C8, 0x15BC, 0x15AC,
    0x159C, 0x158C, 0x1580, 0x1570, 0x1560, 0x1550, 0x1544, 0x1534,
    0x1524, 0x1518, 0x1508, 0x14F8, 0x14EC, 0x14DC, 0x14D0, 0x14C0,
    0x14B0, 0x14A4, 0x1494, 0x1488, 0x1478, 0x146C, 0x145C, 0x1450,
    0x1440, 0x1430, 0x1424, 0x1418, 0x1408, 0x13FC, 0x13EC, 0x13E0,
    0x13D0, 0x13C4, 0x13B4, 0x13A8, 0x139C, 0x138C, 0x1380, 0x1370,
    0x1364, 0x1358, 0x1348, 0x133C, 0x1330, 0x1320, 0x1314, 0x1308,
    0x12F8, 0x12EC, 0x12E0, 0x12D4, 0x12C4, 0x12B8, 0x12AC, 0x12A0,
    0x1290, 0x1284, 0x1278, 0x126C, 0x1260, 0x1250, 0x1244, 0x1238,
    0x122C, 0x1220, 0x1214, 0x1208, 0x11F8, 0x11EC, 0x11E0, 0x11D4,
    0x11C8, 0x11BC, 0x11B0, 0x11A4, 0x1198, 0x118C, 0x1180, 0x1174,
    0x1168, 0x115C, 0x1150, 0x1144, 0x1138, 0x112C, 0x1120, 0x1114,
    0x1108, 0x10FC, 0x10F0, 0x10E4, 0x10D8, 0x10CC, 0x10C0, 0x10B4,
    0x10A8, 0x10A0, 0x1094, 0x1088, 0x107C, 0x1070, 0x1064, 0x1058,
    0x1050, 0x1044, 0x1038, 0x102C, 0x1020, 0x1018, 0x100C, 0x1000,
];

static YM_INCREMENT_TABLE: [u32; 64] = [
    0x0, 0x0, 0x10101010, 0x10101010, 0x10101010, 0x10101010, 0x11101110, 0x11101110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x11111111, 0x21112111, 0x21212121, 0x22212221, 0x22222222, 0x42224222, 0x42424242, 0x44424442,
    0x44444444, 0x84448444, 0x84848484, 0x88848884, 0x88888888, 0x88888888, 0x88888888, 0x88888888,
];

static YM_DETUNE_TABLE: [[u8; 4]; 32] = [
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 1, 2, 2],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 5],
    [0, 2, 4, 5],
    [0, 2, 4, 6],
    [0, 2, 4, 6],
    [0, 2, 5, 7],
    [0, 2, 5, 8],
    [0, 3, 6, 8],
    [0, 3, 6, 9],
    [0, 3, 7, 10],
    [0, 4, 8, 11],
    [0, 4, 8, 12],
    [0, 4, 9, 13],
    [0, 5, 10, 14],
    [0, 5, 11, 16],
    [0, 6, 12, 17],
    [0, 6, 13, 19],
    [0, 7, 14, 20],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
];

static YM_LFO_PM_SHIFTS: [[u8; 8]; 8] = [
    [0x77, 0x77, 0x77, 0x77, 0x77, 0x77, 0x77, 0x77],
    [0x77, 0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x72],
    [0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x17, 0x17],
    [0x77, 0x77, 0x72, 0x72, 0x17, 0x17, 0x12, 0x12],
    [0x77, 0x77, 0x72, 0x17, 0x17, 0x17, 0x12, 0x07],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
];

const EG_ATTACK: u32 = 1;
const EG_DECAY: u32 = 2;
const EG_SUSTAIN: u32 = 3;
const EG_RELEASE: u32 = 4;
const KEYON_NORMAL: u32 = 0;
const KEYON_CSM: u32 = 2;
const OPS: usize = 24;
const CHS: usize = 6;
const EG_QUIET: u16 = 0x380;
const STATUS_TIMERA: u8 = 0x01;
const STATUS_TIMERB: u8 = 0x02;
const STATUS_BUSY: u8 = 0x80;
const PHASE_STEP_DYNAMIC: u32 = 1;
const B_STATUS_EOS: u32 = 0x01;
const B_STATUS_BRDY: u32 = 0x02;
const B_STATUS_PLAYING: u32 = 0x04;
const B_STEP_MIN: i32 = 127;
const B_STEP_MAX: i32 = 24576;

/// 리샘플러 종류 (원본 `RS_*`)
const RS_N1_4: u8 = 0;
const RS_N1_2: u8 = 1;
const RS_43: u8 = 2;
const RS_N1_1: u8 = 3;
const RS_23: u8 = 4;
const RS_1N_3: u8 = 5;
const RS_29: u8 = 6;
const RS_1N_6: u8 = 7;
const RS_NOP: u8 = 8;

type Regs = [u8; 0x200];

/// 원본 `waveform[]`: `abs_sin_attenuation(i) | (bf(i, 9, 1) << 15)` (원본은 처음 칩을 만들 때 채움 — 여기서는 컴파일 때)
static WAVEFORM: [u16; 0x400] = build_waveform();

const fn build_waveform() -> [u16; 0x400] {
    let mut w = [0u16; 0x400];
    let mut i = 0usize;
    while i < 0x400 {
        let mut inp = i as u32;
        if (inp >> 8) & 1 != 0 {
            inp = !inp;
        }
        let a = YM_SIN_TABLE[(inp & 0xff) as usize];
        w[i] = a | ((((i >> 9) & 1) as u16) << 15);
        i += 1;
    }
    w
}

#[inline]
fn bf(v: u32, start: u32, len: u32) -> u32 {
    (v >> start) & ((1u32 << len) - 1)
}

#[inline]
fn clampi(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

// ---- 표 함수 (ymfm_fm.ipp) ----
fn attenuation_to_volume(input: u32) -> u32 {
    u32::from(YM_POWER_TABLE[(input & 0xff) as usize]) >> (input >> 8)
}

fn attenuation_increment(rate: u32, index: u32) -> u32 {
    bf(YM_INCREMENT_TABLE[rate as usize], 4 * index, 4)
}

fn detune_adjustment(detune: u32, keycode: u32) -> i32 {
    let r = i32::from(YM_DETUNE_TABLE[keycode as usize][(detune & 3) as usize]);
    if bf(detune, 2, 1) != 0 {
        -r
    } else {
        r
    }
}

fn opn_lfo_pm_phase_adjustment(fnum_bits: u32, pm_sensitivity: u32, lfo_raw_pm: i32) -> i32 {
    let abs_pm = lfo_raw_pm.abs();
    let shifts = u32::from(YM_LFO_PM_SHIFTS[pm_sensitivity as usize][bf(abs_pm as u32, 0, 3) as usize]);
    let mut adjust = ((fnum_bits >> bf(shifts, 0, 4)) + (fnum_bits >> bf(shifts, 4, 4))) as i32;
    if pm_sensitivity > 5 {
        adjust <<= pm_sensitivity - 5;
    }
    adjust >>= 2;
    if lfo_raw_pm < 0 {
        -adjust
    } else {
        adjust
    }
}

fn effective_rate(rawrate: u32, ksr: u32) -> u32 {
    if rawrate == 0 {
        return 0;
    }
    let v = rawrate + ksr;
    if v < 63 {
        v
    } else {
        63
    }
}

// ---- 레지스터 읽기 (opn_registers_base<true>) ----
#[inline]
fn rb(r: &Regs, offset: u32, start: u32, count: u32, extra: u32) -> u32 {
    bf(u32::from(r[(offset + extra) as usize]), start, count)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn rword(r: &Regs, o1: u32, s1: u32, c1: u32, o2: u32, s2: u32, c2: u32, extra: u32) -> u32 {
    (rb(r, o1, s1, c1, extra) << c2) | rb(r, o2, s2, c2, extra)
}

fn lfo_enable(r: &Regs) -> u32 {
    rb(r, 0x22, 3, 1, 0)
}
fn lfo_rate(r: &Regs) -> u32 {
    rb(r, 0x22, 0, 3, 0)
}
fn timer_a_value(r: &Regs) -> u32 {
    rword(r, 0x24, 0, 8, 0x25, 0, 2, 0)
}
fn timer_b_value(r: &Regs) -> u32 {
    rb(r, 0x26, 0, 8, 0)
}
fn csm(r: &Regs) -> bool {
    rb(r, 0x27, 6, 2, 0) == 2
}
fn multi_freq(r: &Regs) -> bool {
    rb(r, 0x27, 6, 2, 0) != 0
}
fn reset_timer_b(r: &Regs) -> u32 {
    rb(r, 0x27, 5, 1, 0)
}
fn reset_timer_a(r: &Regs) -> u32 {
    rb(r, 0x27, 4, 1, 0)
}
fn enable_timer_b(r: &Regs) -> u32 {
    rb(r, 0x27, 3, 1, 0)
}
fn enable_timer_a(r: &Regs) -> u32 {
    rb(r, 0x27, 2, 1, 0)
}
fn load_timer_b(r: &Regs) -> u32 {
    rb(r, 0x27, 1, 1, 0)
}
fn load_timer_a(r: &Regs) -> u32 {
    rb(r, 0x27, 0, 1, 0)
}
fn multi_block_freq(r: &Regs, num: u32) -> u32 {
    rword(r, 0xac, 0, 6, 0xa8, 0, 8, num)
}
fn ch_block_freq(r: &Regs, ch: u32) -> u32 {
    rword(r, 0xa4, 0, 6, 0xa0, 0, 8, ch)
}
fn ch_feedback(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb0, 3, 3, ch)
}
fn ch_algorithm(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb0, 0, 3, ch)
}
fn ch_output_any(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb4, 6, 2, ch)
}
fn ch_output_0(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb4, 7, 1, ch)
}
fn ch_output_1(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb4, 6, 1, ch)
}
fn ch_lfo_am_sens(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb4, 4, 2, ch)
}
fn ch_lfo_pm_sens(r: &Regs, ch: u32) -> u32 {
    rb(r, 0xb4, 0, 3, ch)
}
fn op_detune(r: &Regs, o: u32) -> u32 {
    rb(r, 0x30, 4, 3, o)
}
fn op_multiple(r: &Regs, o: u32) -> u32 {
    rb(r, 0x30, 0, 4, o)
}
fn op_total_level(r: &Regs, o: u32) -> u32 {
    rb(r, 0x40, 0, 7, o)
}
fn op_ksr(r: &Regs, o: u32) -> u32 {
    rb(r, 0x50, 6, 2, o)
}
fn op_attack_rate(r: &Regs, o: u32) -> u32 {
    rb(r, 0x50, 0, 5, o)
}
fn op_decay_rate(r: &Regs, o: u32) -> u32 {
    rb(r, 0x60, 0, 5, o)
}
fn op_lfo_am_enable(r: &Regs, o: u32) -> u32 {
    rb(r, 0x60, 7, 1, o)
}
fn op_sustain_rate(r: &Regs, o: u32) -> u32 {
    rb(r, 0x70, 0, 5, o)
}
fn op_sustain_level(r: &Regs, o: u32) -> u32 {
    rb(r, 0x80, 4, 4, o)
}
fn op_release_rate(r: &Regs, o: u32) -> u32 {
    rb(r, 0x80, 0, 4, o)
}
fn op_ssg_eg_enable(r: &Regs, o: u32) -> u32 {
    rb(r, 0x90, 3, 1, o)
}
fn op_ssg_eg_mode(r: &Regs, o: u32) -> u32 {
    rb(r, 0x90, 0, 3, o)
}

fn channel_offset(chnum: u32) -> u32 {
    (chnum % 3) + 0x100 * (chnum / 3)
}
fn operator_offset(opnum: u32) -> u32 {
    (opnum % 12) + ((opnum % 12) / 3) + 0x100 * (opnum / 12)
}

fn regs_reset(r: &mut Regs) {
    r.fill(0);
    r[0xb4] = 0xc0;
    r[0xb5] = 0xc0;
    r[0xb6] = 0xc0;
    r[0x1b4] = 0xc0;
    r[0x1b5] = 0xc0;
    r[0x1b6] = 0xc0;
}

/// 레지스터 쓰기. 키 온·오프(0x28)이면 `Some((채널, 연산자 마스크))`
fn regs_write(r: &mut Regs, index: u16, data: u8) -> Option<(u32, u32)> {
    let idx = usize::from(index);
    if (index & 0xf0) == 0xa0 {
        if bf(u32::from(index), 0, 2) == 3 {
            return None;
        }
        let latchindex = 0xb8 | bf(u32::from(index), 3, 1) as usize;
        if bf(u32::from(index), 2, 1) != 0 {
            r[latchindex] = data & 0x3f;
        } else {
            r[idx] = data;
            r[idx | 4] = r[latchindex];
        }
        return None;
    } else if (index & 0xf8) == 0xb8 {
        return None;
    }
    r[idx] = data;
    if index == 0x28 {
        let mut channel = bf(u32::from(data), 0, 2);
        if channel == 3 {
            return None;
        }
        channel += bf(u32::from(data), 2, 1) * 3;
        return Some((channel, bf(u32::from(data), 4, 4)));
    }
    None
}

fn compute_phase_step(r: &Regs, choffs: u32, cache: &OpCache, lfo_raw_pm: i32) -> u32 {
    let mut fnum = bf(cache.block_freq, 0, 11) << 1;
    let pm_sensitivity = ch_lfo_pm_sens(r, choffs);
    if pm_sensitivity != 0 {
        fnum = fnum.wrapping_add(opn_lfo_pm_phase_adjustment(bf(cache.block_freq, 4, 7), pm_sensitivity, lfo_raw_pm) as u32);
        fnum &= 0xfff;
    }
    let block = bf(cache.block_freq, 11, 3);
    let mut phase_step = (fnum << block) >> 2;
    phase_step = phase_step.wrapping_add(cache.detune as u32);
    phase_step &= 0x1ffff;
    phase_step.wrapping_mul(cache.multiple) >> 1
}

fn cache_operator_data(r: &Regs, choffs: u32, opoffs: u32, cache: &mut OpCache) {
    cache.block_freq = ch_block_freq(r, choffs);
    let mut block_freq = cache.block_freq;
    if multi_freq(r) && choffs == 2 {
        if opoffs == 2 {
            cache.block_freq = multi_block_freq(r, 1);
            block_freq = cache.block_freq;
        } else if opoffs == 10 {
            cache.block_freq = multi_block_freq(r, 2);
            block_freq = cache.block_freq;
        } else if opoffs == 6 {
            cache.block_freq = multi_block_freq(r, 0);
            block_freq = cache.block_freq;
        }
    }
    let mut keycode = bf(block_freq, 10, 4) << 1;
    keycode |= bf(0xfe80, bf(block_freq, 7, 4), 1);
    cache.detune = detune_adjustment(op_detune(r, opoffs), keycode);
    cache.multiple = op_multiple(r, opoffs) * 2;
    if cache.multiple == 0 {
        cache.multiple = 1;
    }
    if lfo_enable(r) == 0 || ch_lfo_pm_sens(r, choffs) == 0 {
        cache.phase_step = compute_phase_step(r, choffs, cache, 0);
    } else {
        cache.phase_step = PHASE_STEP_DYNAMIC;
    }
    cache.total_level = op_total_level(r, opoffs) << 3;
    cache.eg_sustain = op_sustain_level(r, opoffs);
    cache.eg_sustain |= (cache.eg_sustain + 1) & 0x10;
    cache.eg_sustain <<= 5;
    let ksrval = keycode >> (op_ksr(r, opoffs) ^ 3);
    cache.eg_rate[EG_ATTACK as usize] = effective_rate(op_attack_rate(r, opoffs) * 2, ksrval) as u8;
    cache.eg_rate[EG_DECAY as usize] = effective_rate(op_decay_rate(r, opoffs) * 2, ksrval) as u8;
    cache.eg_rate[EG_SUSTAIN as usize] = effective_rate(op_sustain_rate(r, opoffs) * 2, ksrval) as u8;
    cache.eg_rate[EG_RELEASE as usize] = effective_rate(op_release_rate(r, opoffs) * 4 + 2, ksrval) as u8;
}

/// 연산자 하나의 계산 캐시 (원본 `YmOpCache`)
#[derive(Debug, Clone, Copy, Default)]
struct OpCache {
    phase_step: u32,
    total_level: u32,
    block_freq: u32,
    detune: i32,
    multiple: u32,
    eg_sustain: u32,
    eg_rate: [u8; 6],
    eg_shift: u8,
}

/// 연산자 (원본 `YmFmOp`)
#[derive(Debug, Clone, Copy, Default)]
struct FmOp {
    choffs: u32,
    opoffs: u32,
    phase: u32,
    env_att: u16,
    env_state: u32,
    ssg_inverted: u8,
    key_state: u8,
    keyon_live: u8,
    cache: OpCache,
}

/// 채널 (원본 `YmFmCh`): 연산자는 번호(`opidx`)로 가리킴
#[derive(Debug, Clone, Copy, Default)]
struct FmCh {
    choffs: u32,
    feedback: [i16; 2],
    feedback_in: i16,
    opidx: [u8; 4],
}

/// SSG (원본 `YmSsg`)
#[derive(Debug, Clone, Copy, Default)]
struct Ssg {
    regs: [u8; 16],
    tone_count: [u32; 3],
    tone_state: [u32; 3],
    env_count: u32,
    env_state: u32,
    noise_count: u32,
    noise_state: u32,
}

/// ADPCM-A 채널 (원본 `YmAdpcmACh`)
#[derive(Debug, Clone, Copy, Default)]
struct AdpcmACh {
    playing: u32,
    curnibble: u32,
    curbyte: u32,
    curaddress: u32,
    accumulator: i32,
    step_index: i32,
}

// ---- 연산자 (fm_operator) ----
fn op_reset(o: &mut FmOp) {
    o.phase = 0;
    o.env_att = 0x3ff;
    o.env_state = EG_RELEASE;
    o.ssg_inverted = 0;
    o.key_state = 0;
    o.keyon_live = 0;
}

fn op_start_attack(r: &Regs, o: &mut FmOp, is_restart: bool) {
    if o.env_state == EG_ATTACK {
        return;
    }
    o.env_state = EG_ATTACK;
    if !is_restart {
        o.ssg_inverted = (op_ssg_eg_enable(r, o.opoffs) & bf(op_ssg_eg_mode(r, o.opoffs), 2, 1)) as u8;
    }
    if !is_restart {
        o.phase = 0;
    }
    if o.cache.eg_rate[EG_ATTACK as usize] >= 62 {
        o.env_att = 0;
    }
}

fn op_start_release(o: &mut FmOp) {
    if o.env_state >= EG_RELEASE {
        return;
    }
    o.env_state = EG_RELEASE;
    if o.ssg_inverted != 0 {
        o.env_att = ((0x200 - i32::from(o.env_att)) & 0x3ff) as u16;
        o.ssg_inverted = 0;
    }
}

fn op_clock_keystate(r: &Regs, o: &mut FmOp, keystate: u32) {
    if (keystate ^ u32::from(o.key_state)) != 0 {
        o.key_state = keystate as u8;
        if keystate != 0 {
            op_start_attack(r, o, false);
        } else {
            op_start_release(o);
        }
    }
}

fn op_prepare(r: &Regs, o: &mut FmOp) -> bool {
    let (choffs, opoffs) = (o.choffs, o.opoffs);
    cache_operator_data(r, choffs, opoffs, &mut o.cache);
    op_clock_keystate(r, o, u32::from(o.keyon_live != 0));
    o.keyon_live &= !(1u8 << KEYON_CSM);
    o.env_state != EG_RELEASE || o.env_att < EG_QUIET
}

fn op_clock_ssg_eg_state(r: &Regs, o: &mut FmOp) {
    if bf(u32::from(o.env_att), 9, 1) == 0 {
        return;
    }
    let mode = op_ssg_eg_mode(r, o.opoffs);
    if bf(mode, 0, 1) != 0 {
        o.ssg_inverted = (bf(mode, 2, 1) ^ bf(mode, 1, 1)) as u8;
        if o.env_state != EG_ATTACK {
            o.env_att = if o.ssg_inverted != 0 { 0x200 } else { 0x3ff };
        }
    } else {
        o.ssg_inverted ^= bf(mode, 1, 1) as u8;
        if o.env_state == EG_DECAY || o.env_state == EG_SUSTAIN {
            op_start_attack(r, o, true);
        }
        if bf(mode, 1, 1) == 0 {
            o.phase = 0;
        }
    }
    if o.env_state == EG_RELEASE {
        o.env_att = 0x3ff;
    }
}

fn op_clock_envelope(r: &Regs, o: &mut FmOp, env_counter: u32) {
    if o.env_state == EG_ATTACK && o.env_att == 0 {
        o.env_state = EG_DECAY;
    }
    if o.env_state == EG_DECAY && u32::from(o.env_att) >= o.cache.eg_sustain {
        o.env_state = EG_SUSTAIN;
    }
    let rate = u32::from(o.cache.eg_rate[o.env_state as usize]);
    let rate_shift = rate >> 2;
    let env_counter = env_counter << rate_shift;
    if bf(env_counter, 0, 11) != 0 {
        return;
    }
    let relevant_bits = bf(env_counter, if rate_shift <= 11 { 11 } else { rate_shift }, 3);
    let increment = attenuation_increment(rate, relevant_bits);
    if o.env_state == EG_ATTACK {
        if rate < 62 {
            let t = (!u32::from(o.env_att)).wrapping_mul(increment) >> 4;
            o.env_att = u32::from(o.env_att).wrapping_add(t) as u16;
        }
    } else {
        if op_ssg_eg_enable(r, o.opoffs) == 0 {
            o.env_att = u32::from(o.env_att).wrapping_add(increment) as u16;
        } else if o.env_att < 0x200 {
            o.env_att = u32::from(o.env_att).wrapping_add(4 * increment) as u16;
        }
        if o.env_att >= 0x400 {
            o.env_att = 0x3ff;
        }
    }
}

fn op_clock_phase(r: &Regs, o: &mut FmOp, lfo_raw_pm: i32) {
    let mut phase_step = o.cache.phase_step;
    if phase_step == PHASE_STEP_DYNAMIC {
        phase_step = compute_phase_step(r, o.choffs, &o.cache, lfo_raw_pm);
    }
    o.phase = o.phase.wrapping_add(phase_step);
}

fn op_clock(r: &Regs, o: &mut FmOp, env_counter: u32, lfo_raw_pm: i32) {
    if op_ssg_eg_enable(r, o.opoffs) != 0 {
        op_clock_ssg_eg_state(r, o);
    } else {
        o.ssg_inverted = 0;
    }
    if bf(env_counter, 0, 2) == 0 {
        op_clock_envelope(r, o, env_counter >> 2);
    }
    op_clock_phase(r, o, lfo_raw_pm);
}

fn op_envelope_attenuation(r: &Regs, o: &FmOp, am_offset: u32) -> u32 {
    let mut result = u32::from(o.env_att) >> o.cache.eg_shift;
    if o.ssg_inverted != 0 {
        result = 0x200u32.wrapping_sub(result) & 0x3ff;
    }
    if op_lfo_am_enable(r, o.opoffs) != 0 {
        result += am_offset;
    }
    result += o.cache.total_level;
    if result < 0x3ff {
        result
    } else {
        0x3ff
    }
}

fn op_compute_volume(r: &Regs, o: &FmOp, phase: u32, am_offset: u32) -> i32 {
    if o.env_att > EG_QUIET {
        return 0;
    }
    let sin_attenuation = u32::from(WAVEFORM[(phase & 0x3ff) as usize]);
    let env_attenuation = op_envelope_attenuation(r, o, am_offset) << 2;
    let result = attenuation_to_volume((sin_attenuation & 0x7fff) + env_attenuation) as i32;
    if bf(sin_attenuation, 15, 1) != 0 {
        -result
    } else {
        result
    }
}

fn op_phase(o: &FmOp) -> u32 {
    o.phase >> 10
}

// ---- 채널 (fm_channel, 4연산자) ----
fn ch_keyonoff(ops: &mut [FmOp; OPS], h: &FmCh, states: u32, ty: u32) {
    for opnum in 0..4u32 {
        let o = &mut ops[usize::from(h.opidx[opnum as usize])];
        o.keyon_live = ((u32::from(o.keyon_live) & !(1u32 << ty)) | (bf(states, opnum, 1) << ty)) as u8;
    }
}

fn ch_prepare(r: &Regs, ops: &mut [FmOp; OPS], h: &FmCh) -> bool {
    let mut active_mask = 0u32;
    for opnum in 0..4u32 {
        if op_prepare(r, &mut ops[usize::from(h.opidx[opnum as usize])]) {
            active_mask |= 1u32 << opnum;
        }
    }
    active_mask != 0
}

fn ch_clock(r: &Regs, ops: &mut [FmOp; OPS], h: &mut FmCh, env_counter: u32, lfo_raw_pm: i32) {
    h.feedback[0] = h.feedback[1];
    h.feedback[1] = h.feedback_in;
    for opnum in 0..4 {
        op_clock(r, &mut ops[usize::from(h.opidx[opnum])], env_counter, lfo_raw_pm);
    }
}

fn lfo_am_offset(r: &Regs, lfo_am: u8, choffs: u32) -> u32 {
    let am_shift = (1u32 << (ch_lfo_am_sens(r, choffs) ^ 3)) - 1;
    (u32::from(lfo_am) << 1) >> am_shift
}

const fn algorithm(op2in: u16, op3in: u16, op4in: u16, op1out: u16, op2out: u16, op3out: u16) -> u16 {
    op2in | (op3in << 1) | (op4in << 4) | (op1out << 7) | (op2out << 8) | (op3out << 9)
}

static ALGORITHM_OPS: [u16; 8 + 4] = [
    algorithm(1, 2, 3, 0, 0, 0),
    algorithm(0, 5, 3, 0, 0, 0),
    algorithm(0, 2, 6, 0, 0, 0),
    algorithm(1, 0, 7, 0, 0, 0),
    algorithm(1, 0, 3, 0, 1, 0),
    algorithm(1, 1, 1, 0, 1, 1),
    algorithm(1, 0, 0, 0, 1, 1),
    algorithm(0, 0, 0, 1, 1, 1),
    algorithm(1, 2, 3, 0, 0, 0),
    algorithm(0, 2, 3, 1, 0, 0),
    algorithm(1, 0, 3, 0, 1, 0),
    algorithm(0, 2, 0, 1, 0, 1),
];

fn ch_output_4op(r: &Regs, lfo_am: u8, ops: &[FmOp; OPS], h: &mut FmCh, out: &mut [i32; 2], rshift: u32, clipmax: i32) {
    let am_offset = lfo_am_offset(r, lfo_am, h.choffs);
    let mut opmod: i32 = 0;
    let feedback = ch_feedback(r, h.choffs);
    if feedback != 0 {
        opmod = (i32::from(h.feedback[0]) + i32::from(h.feedback[1])) >> (10 - feedback);
    }
    let o0 = &ops[usize::from(h.opidx[0])];
    let op1value = op_compute_volume(r, o0, op_phase(o0).wrapping_add(opmod as u32), am_offset) as i16;
    h.feedback_in = op1value;
    if ch_output_any(r, h.choffs) == 0 {
        return;
    }
    let algorithm_ops = u32::from(ALGORITHM_OPS[ch_algorithm(r, h.choffs) as usize]);
    let mut opout = [0i16; 8];
    opout[0] = 0;
    opout[1] = op1value;
    opmod = i32::from(opout[bf(algorithm_ops, 0, 1) as usize] >> 1);
    let o1 = &ops[usize::from(h.opidx[1])];
    opout[2] = op_compute_volume(r, o1, op_phase(o1).wrapping_add(opmod as u32), am_offset) as i16;
    opout[5] = opout[1].wrapping_add(opout[2]);
    opmod = i32::from(opout[bf(algorithm_ops, 1, 3) as usize] >> 1);
    let o2 = &ops[usize::from(h.opidx[2])];
    opout[3] = op_compute_volume(r, o2, op_phase(o2).wrapping_add(opmod as u32), am_offset) as i16;
    opout[6] = opout[1].wrapping_add(opout[3]);
    opout[7] = opout[2].wrapping_add(opout[3]);
    opmod = i32::from(opout[bf(algorithm_ops, 4, 3) as usize] >> 1);
    let o3 = &ops[usize::from(h.opidx[3])];
    let mut result = op_compute_volume(r, o3, op_phase(o3).wrapping_add(opmod as u32), am_offset);
    result >>= rshift;
    let clipmin = -clipmax - 1;
    if bf(algorithm_ops, 7, 1) != 0 {
        result = clampi(result + (i32::from(opout[1]) >> rshift), clipmin, clipmax);
    }
    if bf(algorithm_ops, 8, 1) != 0 {
        result = clampi(result + (i32::from(opout[2]) >> rshift), clipmin, clipmax);
    }
    if bf(algorithm_ops, 9, 1) != 0 {
        result = clampi(result + (i32::from(opout[3]) >> rshift), clipmin, clipmax);
    }
    if ch_output_0(r, h.choffs) != 0 {
        out[0] += result;
    }
    if ch_output_1(r, h.choffs) != 0 {
        out[1] += result;
    }
}

// ---- SSG (ssg_engine) ----
fn ssg_reset(s: &mut Ssg) {
    s.regs.fill(0);
    s.tone_count = [0; 3];
    s.tone_state = [0; 3];
    s.env_count = 0;
    s.env_state = 0;
    s.noise_count = 0;
    s.noise_state = 1;
}

fn ssg_tone_period(s: &Ssg, ch: usize) -> u32 {
    u32::from(s.regs[2 * ch]) | (bf(u32::from(s.regs[1 + 2 * ch]), 0, 4) << 8)
}

fn ssg_clock(s: &mut Ssg) {
    for chan in 0..3 {
        s.tone_count[chan] = s.tone_count[chan].wrapping_add(1);
        if s.tone_count[chan] >= ssg_tone_period(s, chan) {
            s.tone_state[chan] ^= 1;
            s.tone_count[chan] = 0;
        }
    }
    s.noise_count = s.noise_count.wrapping_add(1);
    if (s.noise_count >> 1) >= bf(u32::from(s.regs[0x06]), 0, 5) && s.noise_count != 1 {
        s.noise_state ^= (bf(s.noise_state, 0, 1) ^ bf(s.noise_state, 3, 1)) << 17;
        s.noise_state >>= 1;
        s.noise_count = 0;
    }
    s.env_count = s.env_count.wrapping_add(1);
    if s.env_count >= (u32::from(s.regs[0x0b]) | (u32::from(s.regs[0x0c]) << 8)) {
        s.env_state = s.env_state.wrapping_add(1);
        s.env_count = 0;
    }
}

static SSG_AMPS: [i16; 32] = [
    0, 32, 78, 141, 178, 222, 262, 306, 369, 441, 509, 585, 701, 836, 965, 1112, 1334, 1595, 1853, 2146, 2576, 3081, 3576, 4135, 5000, 6006, 7023, 8155,
    9963, 11976, 14132, 16382,
];

fn ssg_output(s: &mut Ssg, out: &mut [i32; 3], lines: &crate::lines::Lines<11>) {
    let r13 = u32::from(s.regs[0x0d]);
    let (ec, ea, eal, eh) = (bf(r13, 3, 1), bf(r13, 2, 1), bf(r13, 1, 1), bf(r13, 0, 1));
    let envelope_volume = if (eh | (ec ^ 1)) != 0 && s.env_state >= 32 {
        s.env_state = 32;
        if ((ea ^ eal) & ec) != 0 {
            31
        } else {
            0
        }
    } else {
        let mut attack = ea;
        if eal != 0 {
            attack ^= bf(s.env_state, 5, 1);
        }
        (s.env_state & 31) ^ (if attack != 0 { 0 } else { 31 })
    };
    for chan in 0..3u32 {
        let noise_on = bf(u32::from(s.regs[0x07]), 3 + chan, 1) | s.noise_state;
        let tone_on = bf(u32::from(s.regs[0x07]), chan, 1) | s.tone_state[chan as usize];
        let r8 = u32::from(s.regs[0x08 + chan as usize]);
        let volume = if (noise_on & tone_on) == 0 {
            0
        } else if bf(r8, 4, 1) != 0 {
            envelope_volume
        } else {
            let mut v = bf(r8, 0, 4) * 2;
            if v != 0 {
                v |= 1;
            }
            v
        };
        out[chan as usize] = lines.gain(6 + chan as usize, i32::from(SSG_AMPS[volume as usize]));
    }
}

// ---- ADPCM 표 ----
static A_STEPS: [u16; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
    408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
];
static A_STEP_INC: [i8; 8] = [-1, -1, -1, -1, 2, 5, 7, 9];
static B_STEP_SCALE: [u8; 8] = [57, 57, 57, 57, 77, 102, 128, 153];
static LFO_MAX_COUNT: [u8; 8] = [109, 78, 72, 68, 63, 45, 9, 6];

/// YM2608 한 칩 (원본 `Ym2608`). 처음 상태는 [`Ym2608::new`] + [`Ym2608::reset`].
#[derive(Debug, Clone)]
pub struct Ym2608 {
    // 레지스터·FM 엔진
    lfo_counter: u32,
    lfo_am: u8,
    regdata: Regs,
    env_counter: u32,
    status: u8,
    clock_prescale: u8,
    irq_mask: u8,
    irq_state: u8,
    timer_running: [u8; 2],
    total_clocks: u8,
    active_channels: u32,
    modified_channels: u32,
    prepare_count: u32,
    ch: [FmCh; CHS],
    op: [FmOp; OPS],
    // 본체
    fidelity: u8,
    address: u16,
    fm_samples_per_output: u8,
    irq_enable: u8,
    flag_control: u8,
    last_fm: [i32; 2],
    ssg: Ssg,
    // SSG 리샘플러
    rs_sampindex: u32,
    rs_kind: u8,
    rs_last: [i32; 3],
    // ADPCM-A
    aregs: [u8; 0x30],
    ach: [AdpcmACh; 6],
    // ADPCM-B
    bregs: [u8; 0x11],
    b_status: u32,
    b_curnibble: u32,
    b_curbyte: u32,
    b_dummy_read: u32,
    b_position: u32,
    b_curaddress: u32,
    b_accumulator: i32,
    b_prev_accum: i32,
    b_step: i32,
    /// 줄마다 음량·끄기 (세부 믹서, 상태에는 안 적음): 0~5 FM · 6~8 SSG · 9 리듬(ADPCM-A) · 10 ADPCM-B
    pub lines: crate::lines::Lines<11>,
}

impl Default for Ym2608 {
    fn default() -> Self {
        Self::new()
    }
}

impl Ym2608 {
    /// 원본 `ym2608_init` (해상도 MAX). 소리를 내기 전에 [`Ym2608::reset`] 을 부를 것.
    pub fn new() -> Self {
        let mut c = Ym2608 {
            lfo_counter: 0,
            lfo_am: 0,
            regdata: [0; 0x200],
            env_counter: 0,
            status: 0,
            clock_prescale: 6,
            irq_mask: STATUS_TIMERA | STATUS_TIMERB,
            lines: crate::lines::Lines::new(),
            irq_state: 0,
            timer_running: [0; 2],
            total_clocks: 0,
            active_channels: (1u32 << CHS) - 1,
            modified_channels: (1u32 << CHS) - 1,
            prepare_count: 0,
            ch: [FmCh::default(); CHS],
            op: [FmOp::default(); OPS],
            fidelity: FIDELITY_MAX,
            address: 0,
            fm_samples_per_output: 0,
            irq_enable: 0x1f,
            flag_control: 0x1c,
            last_fm: [0; 2],
            ssg: Ssg::default(),
            rs_sampindex: 0,
            rs_kind: RS_NOP,
            rs_last: [0; 3],
            aregs: [0; 0x30],
            ach: [AdpcmACh::default(); 6],
            bregs: [0; 0x11],
            b_status: B_STATUS_BRDY,
            b_curnibble: 0,
            b_curbyte: 0,
            b_dummy_read: 0,
            b_position: 0,
            b_curaddress: 0,
            b_accumulator: 0,
            b_prev_accum: 0,
            b_step: B_STEP_MIN,
        };
        for (chnum, h) in c.ch.iter_mut().enumerate() {
            h.choffs = channel_offset(chnum as u32);
        }
        for (opnum, o) in c.op.iter_mut().enumerate() {
            o.opoffs = operator_offset(opnum as u32);
            o.env_att = 0x3ff;
            o.env_state = EG_RELEASE;
        }
        // 연산자를 채널에 배정 (OPNA 고정 배치)
        const MAP: [[u8; 4]; 6] = [[0, 6, 3, 9], [1, 7, 4, 10], [2, 8, 5, 11], [12, 18, 15, 21], [13, 19, 16, 22], [14, 20, 17, 23]];
        for chnum in 0..CHS {
            for k in 0..4 {
                c.ch[chnum].opidx[k] = MAP[chnum][k];
                c.op[usize::from(MAP[chnum][k])].choffs = c.ch[chnum].choffs;
            }
        }
        c.ssg.noise_state = 1;
        let p = c.clock_prescale;
        c.update_prescale(p);
        c
    }

    /// 소리가 나는 중인가 (믹서 계기·아이콘용): 원본 `ym2608_fm_active`
    pub fn fm_active(&self) -> bool {
        if self.op.iter().any(|o| o.keyon_live != 0 || o.env_att < EG_QUIET) {
            return true;
        }
        if self.ach.iter().any(|a| a.playing != 0) {
            return true;
        }
        (self.b_status & B_STATUS_PLAYING) != 0
    }

    /// 원본 `ym2608_ssg_active`
    pub fn ssg_active(&self) -> bool {
        for ch in 0..3u32 {
            let a = self.ssg.regs[8 + ch as usize];
            if (bf(u32::from(self.ssg.regs[7]), ch, 1) == 0 || bf(u32::from(self.ssg.regs[7]), 3 + ch, 1) == 0) && ((a & 0x10) != 0 || (a & 0x0f) != 0) {
                return true;
            }
        }
        false
    }

    /// FM 채널 `c`(0~5)의 알고리즘과 지금 음 (`clock` = 칩 클록)
    pub fn line_fm_voice(&self, c: usize, clock: u32) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice, note_of};
        let c = c.min(5);
        let off = c % 3 + 0x100 * (c / 3);
        let voice = Voice::Alg(self.regdata[0xB0 + off] & 7);
        if !self.ch[c].opidx.iter().any(|&i| self.op[usize::from(i)].key_state != 0) {
            return (voice, Note::Off);
        }
        let hi = self.regdata[0xA4 + off];
        let fnum = u64::from(self.regdata[0xA0 + off]) | u64::from(hi & 7) << 8;
        // f = fnum × (clock / 144) × 2^block / 2^21
        (voice, note_of((fnum * u64::from(clock) * 1000 / 144) << (hi >> 3 & 7) >> 21))
    }

    /// SSG 줄 `c`(0~2)의 종류와 지금 음 (`clock` = 칩 클록, 분주는 기본값)
    pub fn line_ssg_voice(&self, c: usize, clock: u32) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice, note_of};
        let c = c.min(2);
        let r = &self.ssg.regs;
        let (tone, noise) = (r[7] >> c & 1 == 0, r[7] >> (c + 3) & 1 == 0);
        let vol = r[8 + c] & 0x1F;
        let voice = match (vol & 0x10 != 0, tone, noise) {
            (true, _, _) => Voice::Envelope,
            (_, true, true) => Voice::ToneNoise,
            (_, false, true) => Voice::Noise,
            _ => Voice::Tone,
        };
        let period = u64::from(ssg_tone_period(&self.ssg, c).max(1));
        let note = if vol == 0 || !(tone || noise) {
            Note::Off
        } else if !tone {
            Note::Noise
        } else {
            note_of(u64::from(clock) / 4 * 1000 / 16 / period)
        };
        (voice, note)
    }

    /// 리듬(ADPCM-A) 북 가운데 지금 울리는 것
    pub fn line_rhythm(&self) -> crate::lines::Note {
        use crate::lines::Note;
        // ADPCM-A 차례: 0 BD · 1 SD · 2 CYM · 3 HH · 4 TOM · 5 RIM → Note::Drums 비트: 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH
        const BIT: [u8; 6] = [1, 2, 8, 16, 4, 2];
        let bits = self.ach.iter().zip(BIT).filter(|(a, _)| a.playing != 0).fold(0, |m, (_, b)| m | b);
        if bits == 0 { Note::Off } else { Note::Drums(bits) }
    }

    /// ADPCM-B 가 재생 중인가
    pub fn line_adpcm_playing(&self) -> bool {
        self.b_status & B_STATUS_PLAYING != 0
    }

    /// 기계가 줄마다 타이머를 볼지 정하려고: 레지스터 0x27 의 아래 2비트(타이머 A·B 적재)
    pub fn timer_load_bits(&self) -> u8 {
        self.regdata[0x27] & 3
    }

    // ---- FM 엔진 (fm_engine_base<opna_registers>) ----
    fn engine_check_interrupts(&mut self, io: &mut dyn Ym2608Iface) {
        let old_state = self.irq_state;
        self.irq_state = u8::from((self.status & self.irq_mask) != 0);
        // STATUS_IRQ = 0: OPN 은 IRQ 상태 비트가 따로 없음
        if old_state != self.irq_state {
            io.update_irq(self.irq_state != 0);
        }
    }

    fn engine_set_reset_status(&mut self, io: &mut dyn Ym2608Iface, set: u8, reset: u8) -> u8 {
        self.status = (self.status | set) & !(reset | STATUS_BUSY);
        self.engine_check_interrupts(io);
        self.status
    }

    fn engine_update_timer(&mut self, io: &mut dyn Ym2608Iface, tnum: u32, enable: bool, delta_clocks: i32) {
        if enable && self.timer_running[tnum as usize] == 0 {
            let mut period = if tnum == 0 { 1024 - timer_a_value(&self.regdata) } else { 16 * (256 - timer_b_value(&self.regdata)) };
            period = period.wrapping_add(delta_clocks as u32);
            io.set_timer(tnum, period.wrapping_mul(OPS as u32).wrapping_mul(u32::from(self.clock_prescale)) as i32);
            self.timer_running[tnum as usize] = 1;
        } else if !enable {
            io.set_timer(tnum, -1);
            self.timer_running[tnum as usize] = 0;
        }
    }

    /// 타이머 `tnum`(0 = A, 1 = B)이 `set_timer` 로 받은 클록만큼 흘렀다 (원본 `ym2608_timer_expired`)
    pub fn timer_expired(&mut self, io: &mut dyn Ym2608Iface, tnum: u32) {
        if tnum == 0 && enable_timer_a(&self.regdata) != 0 {
            self.engine_set_reset_status(io, STATUS_TIMERA, 0);
        } else if tnum == 1 && enable_timer_b(&self.regdata) != 0 {
            self.engine_set_reset_status(io, STATUS_TIMERB, 0);
        }
        if tnum == 0 && csm(&self.regdata) {
            for chnum in 0..CHS {
                if bf(1u32 << 2, chnum as u32, 1) != 0 {
                    ch_keyonoff(&mut self.op, &self.ch[chnum], 0xf, KEYON_CSM);
                    self.modified_channels |= 1u32 << chnum;
                }
            }
        }
        self.timer_running[tnum as usize] = 0;
        self.engine_update_timer(io, tnum, true, 0);
    }

    fn engine_mode_write(&mut self, io: &mut dyn Ym2608Iface, data: u8) {
        self.modified_channels = (1u32 << CHS) - 1;
        regs_write(&mut self.regdata, 0x27, data);
        let mut reset_mask = 0u8;
        if reset_timer_b(&self.regdata) != 0 {
            reset_mask |= STATUS_TIMERB;
        }
        if reset_timer_a(&self.regdata) != 0 {
            reset_mask |= STATUS_TIMERA;
        }
        self.engine_set_reset_status(io, 0, reset_mask);
        let (lb, la) = (load_timer_b(&self.regdata) != 0, load_timer_a(&self.regdata) != 0);
        self.engine_update_timer(io, 1, lb, -i32::from(self.total_clocks & 15));
        self.engine_update_timer(io, 0, la, 0);
    }

    fn engine_write(&mut self, io: &mut dyn Ym2608Iface, regnum: u16, data: u8) {
        if regnum == 0x27 {
            self.engine_mode_write(io, data);
            return;
        }
        self.modified_channels = (1u32 << CHS) - 1;
        if let Some((keyon_channel, keyon_opmask)) = regs_write(&mut self.regdata, regnum, data)
            && (keyon_channel as usize) < CHS
        {
            ch_keyonoff(&mut self.op, &self.ch[keyon_channel as usize], keyon_opmask, KEYON_NORMAL);
        }
    }

    fn engine_reset(&mut self, io: &mut dyn Ym2608Iface) {
        self.engine_set_reset_status(io, 0, 0xff);
        regs_reset(&mut self.regdata);
        self.engine_write(io, 0x27, 0);
        for h in self.ch.iter_mut() {
            h.feedback = [0; 2];
            h.feedback_in = 0;
        }
        for o in self.op.iter_mut() {
            op_reset(o);
        }
    }

    /// 노이즈·LFO 를 한 걸음 (원본 `clock_noise_and_lfo`). 돌려주는 값 = LFO 위상 변조 원값
    fn clock_noise_and_lfo(&mut self) -> i32 {
        if lfo_enable(&self.regdata) == 0 {
            self.lfo_counter = 0;
            self.lfo_am = 0x3f;
            return 0;
        }
        let subcount = self.lfo_counter & 0xFF;
        self.lfo_counter = self.lfo_counter.wrapping_add(1);
        if subcount >= u32::from(LFO_MAX_COUNT[lfo_rate(&self.regdata) as usize]) {
            self.lfo_counter = self.lfo_counter.wrapping_add(0x101u32.wrapping_sub(subcount));
        }
        self.lfo_am = bf(self.lfo_counter, 8, 6) as u8;
        if bf(self.lfo_counter, 8 + 6, 1) == 0 {
            self.lfo_am ^= 0x3f;
        }
        let mut pm = bf(self.lfo_counter, 10, 3) as i32;
        if bf(self.lfo_counter, 10 + 3, 1) != 0 {
            pm ^= 7;
        }
        if bf(self.lfo_counter, 10 + 4, 1) != 0 {
            -pm
        } else {
            pm
        }
    }

    fn engine_clock(&mut self, chanmask: u32) -> u32 {
        self.total_clocks = self.total_clocks.wrapping_add(1);
        // 원본: `modified_channels != 0 || prepare_count++ >= 4096` (앞이 참이면 prepare_count 는 늘지 않음)
        let mut prepare = self.modified_channels != 0;
        if !prepare {
            prepare = self.prepare_count >= 4096;
            self.prepare_count = self.prepare_count.wrapping_add(1);
        }
        if prepare {
            self.active_channels = 0;
            for chnum in 0..CHS {
                if bf(chanmask, chnum as u32, 1) != 0 && ch_prepare(&self.regdata, &mut self.op, &self.ch[chnum]) {
                    self.active_channels |= 1u32 << chnum;
                }
            }
            self.modified_channels = 0;
            self.prepare_count = 0;
        }
        self.env_counter = self.env_counter.wrapping_add(1);
        if bf(self.env_counter, 0, 2) == 3 {
            self.env_counter = self.env_counter.wrapping_add(4 - 3);
        }
        let lfo_raw_pm = self.clock_noise_and_lfo();
        for chnum in 0..CHS {
            if bf(chanmask, chnum as u32, 1) != 0 {
                ch_clock(&self.regdata, &mut self.op, &mut self.ch[chnum], self.env_counter, lfo_raw_pm);
            }
        }
        self.env_counter
    }

    fn engine_output(&mut self, out: &mut [i32; 2], rshift: u32, clipmax: i32, chanmask: u32) {
        let chanmask = chanmask & self.active_channels;
        for chnum in 0..CHS {
            if bf(chanmask, chnum as u32, 1) != 0 {
                if !self.lines.cut() && !self.lines.watching() {
                    ch_output_4op(&self.regdata, self.lfo_am, &self.op, &mut self.ch[chnum], out, rshift, clipmax);
                } else {
                    let mut one = [0i32; 2];
                    ch_output_4op(&self.regdata, self.lfo_am, &self.op, &mut self.ch[chnum], &mut one, rshift, clipmax);
                    let (l, r) = (self.lines.gain(chnum, one[0]), self.lines.gain(chnum, one[1]));
                    if self.lines.watching() {
                        self.lines.tap(chnum, (l + r) / 2);
                    }
                    out[0] += l;
                    out[1] += r;
                }
            }
        }
    }

    // ---- SSG 읽기·쓰기 ----
    fn ssg_read(&mut self, io: &mut dyn Ym2608Iface, regnum: u32) -> u8 {
        let r7 = u32::from(self.ssg.regs[0x07]);
        if regnum == 0x0e && bf(r7, 6, 1) == 0 {
            return io.ext_read(ACCESS_IO, 0);
        } else if regnum == 0x0f && bf(r7, 7, 1) == 0 {
            return io.ext_read(ACCESS_IO, 1);
        }
        self.ssg.regs[regnum as usize]
    }

    fn ssg_write(&mut self, io: &mut dyn Ym2608Iface, regnum: u32, data: u8) {
        self.ssg.regs[regnum as usize] = data;
        let r7 = u32::from(self.ssg.regs[0x07]);
        if regnum == 0x0d {
            self.ssg.env_state = 0;
        } else if regnum == 0x0e && bf(r7, 6, 1) != 0 {
            io.ext_write(ACCESS_IO, 0, data);
        } else if regnum == 0x0f && bf(r7, 7, 1) != 0 {
            io.ext_write(ACCESS_IO, 1, data);
        }
    }

    // ---- SSG 리샘플러 (ssg_resampler<output, 2, true>) ----
    fn rs_add_last(&self, s: &mut [i32; 3], scale: i32) {
        s[0] = s[0].wrapping_add(self.rs_last[0].wrapping_mul(scale));
        s[1] = s[1].wrapping_add(self.rs_last[1].wrapping_mul(scale));
        s[2] = s[2].wrapping_add(self.rs_last[2].wrapping_mul(scale));
    }

    fn rs_clock_and_add(&mut self, s: &mut [i32; 3], scale: i32) {
        ssg_clock(&mut self.ssg);
        ssg_output(&mut self.ssg, &mut self.rs_last, &self.lines);
        self.rs_add_last(s, scale);
    }

    fn rs_write(&mut self, outp: &mut [i32; 3], s: [i32; 3], divisor: i32) {
        outp[2] = s[0].wrapping_add(s[1]).wrapping_add(s[2]).wrapping_mul(2) / (3 * divisor);
        self.rs_sampindex = self.rs_sampindex.wrapping_add(1);
    }

    fn rs_configure(&mut self, outsamples: u8, srcsamples: u8) {
        self.rs_kind = match u32::from(outsamples) * 10 + u32::from(srcsamples) {
            41 => RS_N1_4,
            21 => RS_N1_2,
            43 => RS_43,
            11 => RS_N1_1,
            23 => RS_23,
            13 => RS_1N_3,
            29 => RS_29,
            16 => RS_1N_6,
            _ => RS_NOP,
        };
    }

    fn rs_resample(&mut self, output: &mut [[i32; 3]]) {
        for out in output.iter_mut() {
            let mut s = [0i32; 3];
            match self.rs_kind {
                RS_N1_4 | RS_N1_2 | RS_N1_1 => {
                    let mult: u32 = if self.rs_kind == RS_N1_4 {
                        4
                    } else if self.rs_kind == RS_N1_2 {
                        2
                    } else {
                        1
                    };
                    if self.rs_sampindex.is_multiple_of(mult) {
                        ssg_clock(&mut self.ssg);
                        ssg_output(&mut self.ssg, &mut self.rs_last, &self.lines);
                    }
                    let last = self.rs_last;
                    self.rs_write(out, last, 1);
                }
                RS_1N_3 | RS_1N_6 => {
                    let div = if self.rs_kind == RS_1N_3 { 3 } else { 6 };
                    for _ in 0..div {
                        self.rs_clock_and_add(&mut s, 1);
                    }
                    self.rs_write(out, s, div);
                }
                RS_29 => {
                    if bf(self.rs_sampindex, 0, 1) != 0 {
                        self.rs_add_last(&mut s, 1);
                    }
                    self.rs_clock_and_add(&mut s, 2);
                    self.rs_clock_and_add(&mut s, 2);
                    self.rs_clock_and_add(&mut s, 2);
                    self.rs_clock_and_add(&mut s, 2);
                    if bf(self.rs_sampindex, 0, 1) == 0 {
                        self.rs_clock_and_add(&mut s, 1);
                    }
                    self.rs_write(out, s, 9);
                }
                RS_23 => {
                    if bf(self.rs_sampindex, 0, 1) == 0 {
                        self.rs_clock_and_add(&mut s, 2);
                        self.rs_clock_and_add(&mut s, 1);
                    } else {
                        self.rs_add_last(&mut s, 1);
                        self.rs_clock_and_add(&mut s, 2);
                    }
                    self.rs_write(out, s, 3);
                }
                RS_43 => {
                    let step = bf(self.rs_sampindex, 0, 2) as i32;
                    self.rs_add_last(&mut s, step);
                    if step != 3 {
                        self.rs_clock_and_add(&mut s, 3 - step);
                    }
                    self.rs_write(out, s, 3);
                }
                _ => self.rs_sampindex = self.rs_sampindex.wrapping_add(1), // resample_nop: 한 번에 numsamples 를 더하지만 표본마다 1 씩 더해도 같음
            }
        }
    }

    // ---- ADPCM-A (adpcm_a_engine) ----
    fn a_start(&self, ch: usize) -> u32 {
        u32::from(self.aregs[ch + 0x10]) | (u32::from(self.aregs[ch + 0x18]) << 8)
    }

    fn a_end(&self, ch: usize) -> u32 {
        u32::from(self.aregs[ch + 0x20]) | (u32::from(self.aregs[ch + 0x28]) << 8)
    }

    fn a_set_start_end(&mut self, ch: usize, start: u16, end: u16) {
        let [slo, shi] = start.to_le_bytes();
        let [elo, ehi] = end.to_le_bytes();
        self.aregs[ch + 0x10] = slo;
        self.aregs[ch + 0x18] = shi;
        self.aregs[ch + 0x20] = elo;
        self.aregs[ch + 0x28] = ehi;
    }

    fn a_reset(&mut self) {
        self.aregs.fill(0);
        self.aregs[8..=0x0d].fill(0xdf);
        for a in self.ach.iter_mut() {
            *a = AdpcmACh::default();
        }
    }

    fn a_keyonoff(&mut self, ch: usize, on: bool) {
        let start = self.a_start(ch);
        let h = &mut self.ach[ch];
        h.playing = u32::from(on);
        if h.playing != 0 {
            h.curaddress = start;
            h.curnibble = 0;
            h.curbyte = 0;
            h.accumulator = 0;
            h.step_index = 0;
        }
    }

    fn a_clock_ch(&mut self, io: &mut dyn Ym2608Iface, ch: usize) -> bool {
        if self.ach[ch].playing == 0 {
            self.ach[ch].accumulator = 0;
            return false;
        }
        let data: u8;
        if self.ach[ch].curnibble == 0 {
            let end = self.a_end(ch).wrapping_add(1);
            let h = &mut self.ach[ch];
            if ((h.curaddress ^ end) & 0xfffff) == 0 {
                h.accumulator = 0;
                h.playing = 0;
                return true;
            }
            let addr = h.curaddress;
            h.curaddress = h.curaddress.wrapping_add(1);
            h.curbyte = u32::from(io.ext_read(ACCESS_ADPCM_A, addr));
            data = (h.curbyte >> 4) as u8;
            h.curnibble = 1;
        } else {
            let h = &mut self.ach[ch];
            data = (h.curbyte & 0xf) as u8;
            h.curnibble = 0;
        }
        let h = &mut self.ach[ch];
        let mut delta = (2 * bf(u32::from(data), 0, 3) as i32 + 1) * i32::from(A_STEPS[h.step_index as usize]) / 8;
        if bf(u32::from(data), 3, 1) != 0 {
            delta = -delta;
        }
        h.accumulator = (h.accumulator + delta) & 0xfff;
        h.step_index = clampi(h.step_index + i32::from(A_STEP_INC[bf(u32::from(data), 0, 3) as usize]), 0, 48);
        false
    }

    fn a_clock(&mut self, io: &mut dyn Ym2608Iface, chanmask: u32) {
        for ch in 0..6usize {
            if bf(chanmask, ch as u32, 1) != 0 {
                self.a_clock_ch(io, ch);
            }
        }
    }

    fn a_output(&mut self, out: &mut [i32; 2], chanmask: u32) {
        let mut rhythm = 0;
        for ch in 0..6usize {
            if bf(chanmask, ch as u32, 1) == 0 {
                continue;
            }
            let h = &self.ach[ch];
            let vol = ((bf(u32::from(self.aregs[ch + 0x08]), 0, 5) ^ 0x1f) + (bf(u32::from(self.aregs[0x01]), 0, 6) ^ 0x3f)) as i32;
            if vol >= 63 {
                continue;
            }
            let mul = 15 - (vol & 7);
            let shift = 4 + 1 + (vol >> 3);
            let value = (((i32::from((h.accumulator << 4) as i16) * mul) >> shift) & !3) as i16;
            let value = self.lines.gain(9, i32::from(value));
            if bf(u32::from(self.aregs[ch + 0x08]), 7, 1) != 0 {
                out[0] += value;
            }
            if bf(u32::from(self.aregs[ch + 0x08]), 6, 1) != 0 {
                out[1] += value;
            }
            rhythm += value;
        }
        if self.lines.watching() {
            self.lines.tap(9, rhythm);
        }
    }

    fn a_write(&mut self, regnum: usize, data: u8) {
        self.aregs[regnum] = data;
        if regnum == 0x00 {
            for ch in 0..6usize {
                if bf(u32::from(data), ch as u32, 1) != 0 {
                    self.a_keyonoff(ch, bf(!u32::from(data), 7, 1) != 0);
                }
            }
        }
    }

    // ---- ADPCM-B (adpcm_b_engine) ----
    fn b_execute(&self) -> bool {
        bf(u32::from(self.bregs[0x00]), 7, 1) != 0
    }
    fn b_record(&self) -> bool {
        bf(u32::from(self.bregs[0x00]), 6, 1) != 0
    }
    fn b_external(&self) -> bool {
        bf(u32::from(self.bregs[0x00]), 5, 1) != 0
    }
    fn b_repeat(&self) -> bool {
        bf(u32::from(self.bregs[0x00]), 4, 1) != 0
    }
    fn b_resetflag(&self) -> bool {
        bf(u32::from(self.bregs[0x00]), 0, 1) != 0
    }
    fn b_pan_left(&self) -> bool {
        bf(u32::from(self.bregs[0x01]), 7, 1) != 0
    }
    fn b_pan_right(&self) -> bool {
        bf(u32::from(self.bregs[0x01]), 6, 1) != 0
    }
    fn b_dram_8bit(&self) -> bool {
        bf(u32::from(self.bregs[0x01]), 1, 1) != 0
    }
    fn b_rom_ram(&self) -> bool {
        bf(u32::from(self.bregs[0x01]), 0, 1) != 0
    }
    fn b_start(&self) -> u32 {
        u32::from(self.bregs[0x02]) | (u32::from(self.bregs[0x03]) << 8)
    }
    fn b_end(&self) -> u32 {
        u32::from(self.bregs[0x04]) | (u32::from(self.bregs[0x05]) << 8)
    }
    fn b_cpudata(&self) -> u8 {
        self.bregs[0x08]
    }
    fn b_delta_n(&self) -> u32 {
        u32::from(self.bregs[0x09]) | (u32::from(self.bregs[0x0a]) << 8)
    }
    fn b_level(&self) -> u32 {
        u32::from(self.bregs[0x0b])
    }
    fn b_limit(&self) -> u32 {
        u32::from(self.bregs[0x0c]) | (u32::from(self.bregs[0x0d]) << 8)
    }

    fn b_address_shift(&self) -> u32 {
        if self.b_rom_ram() || self.b_dram_8bit() {
            5
        } else {
            2
        }
    }

    fn b_at_limit(&self) -> bool {
        self.b_curaddress == (((self.b_limit() + 1) << self.b_address_shift()) - 1)
    }

    fn b_at_end(&self) -> bool {
        self.b_curaddress == (((self.b_end() + 1) << self.b_address_shift()) - 1)
    }

    fn b_ch_reset(&mut self) {
        self.b_status = B_STATUS_BRDY;
        self.b_curnibble = 0;
        self.b_curbyte = 0;
        self.b_dummy_read = 0;
        self.b_position = 0;
        self.b_curaddress = 0;
        self.b_accumulator = 0;
        self.b_prev_accum = 0;
        self.b_step = B_STEP_MIN;
    }

    fn b_reset(&mut self) {
        self.bregs.fill(0);
        self.bregs[0x0c] = 0xff;
        self.bregs[0x0d] = 0xff;
        self.b_ch_reset();
    }

    fn b_load_start(&mut self) {
        self.b_status = (self.b_status & !B_STATUS_EOS) | B_STATUS_PLAYING;
        self.b_curaddress = if self.b_external() { self.b_start() << self.b_address_shift() } else { 0 };
        self.b_curnibble = 0;
        self.b_curbyte = 0;
        self.b_position = 0;
        self.b_accumulator = 0;
        self.b_prev_accum = 0;
        self.b_step = B_STEP_MIN;
    }

    fn b_clock(&mut self, io: &mut dyn Ym2608Iface) {
        if !self.b_execute() || self.b_record() || (self.b_status & B_STATUS_PLAYING) == 0 {
            self.b_status &= !B_STATUS_PLAYING;
            return;
        }
        let position = self.b_position.wrapping_add(self.b_delta_n());
        self.b_position = position & 0xFFFF;
        if position < 0x10000 {
            return;
        }
        if self.b_curnibble == 0 && self.b_external() {
            self.b_curbyte = u32::from(io.ext_read(ACCESS_ADPCM_B, self.b_curaddress));
        }
        let data = ((self.b_curbyte << (4 * self.b_curnibble)) as u8) >> 4;
        self.b_curnibble ^= 1;
        if self.b_curnibble == 0 {
            if self.b_external() {
                if self.b_at_end() {
                    if self.b_repeat() {
                        self.b_load_start();
                    } else {
                        self.b_accumulator = 0;
                        self.b_prev_accum = 0;
                        self.b_status = (self.b_status & !B_STATUS_PLAYING) | B_STATUS_EOS;
                        return;
                    }
                } else if self.b_at_limit() {
                    self.b_curaddress = 0;
                } else {
                    self.b_curaddress = self.b_curaddress.wrapping_add(1);
                    self.b_curaddress &= 0xffffff;
                }
            } else {
                self.b_curbyte = u32::from(self.b_cpudata());
                self.b_status |= B_STATUS_BRDY;
            }
        }
        self.b_prev_accum = self.b_accumulator;
        let mut delta = (2 * bf(u32::from(data), 0, 3) as i32 + 1) * self.b_step / 8;
        if bf(u32::from(data), 3, 1) != 0 {
            delta = -delta;
        }
        self.b_accumulator = clampi(self.b_accumulator + delta, -32768, 32767);
        self.b_step = clampi((self.b_step * i32::from(B_STEP_SCALE[bf(u32::from(data), 0, 3) as usize])) / 64, B_STEP_MIN, B_STEP_MAX);
    }

    fn b_output(&mut self, out: &mut [i32; 2], rshift: u32) {
        let mut result = self
            .b_prev_accum
            .wrapping_mul(((self.b_position ^ 0xffff) + 1) as i32)
            .wrapping_add(self.b_accumulator.wrapping_mul(self.b_position as i32))
            >> 16;
        result = result.wrapping_mul(self.b_level() as i32) >> (8 + rshift);
        result = self.lines.gain(10, result);
        if self.lines.watching() {
            self.lines.tap(10, result);
        }
        if self.b_pan_left() {
            out[0] += result;
        }
        if self.b_pan_right() {
            out[1] += result;
        }
    }

    fn b_read(&mut self, io: &mut dyn Ym2608Iface, regnum: u32) -> u8 {
        let mut result = 0u8;
        if regnum == 0x08 && !self.b_execute() && !self.b_record() && self.b_external() {
            if self.b_dummy_read != 0 {
                self.b_load_start();
                self.b_dummy_read -= 1;
            } else {
                result = io.ext_read(ACCESS_ADPCM_B, self.b_curaddress);
                self.b_curaddress = self.b_curaddress.wrapping_add(1);
                if self.b_at_end() {
                    self.b_status = B_STATUS_EOS | B_STATUS_BRDY;
                } else {
                    self.b_status = B_STATUS_BRDY;
                }
                if self.b_at_limit() {
                    self.b_curaddress = 0;
                }
            }
        }
        result
    }

    fn b_write(&mut self, io: &mut dyn Ym2608Iface, regnum: usize, value: u8) {
        self.bregs[regnum] = value;
        if regnum == 0x00 {
            if self.b_execute() {
                self.b_load_start();
            } else {
                self.b_status &= !B_STATUS_EOS;
            }
            if self.b_resetflag() {
                self.b_ch_reset();
            }
            if self.b_external() {
                self.b_dummy_read = 2;
            }
        } else if regnum == 0x08 {
            if self.b_execute() && !self.b_record() && !self.b_external() {
                self.b_status &= !B_STATUS_BRDY;
            } else if !self.b_execute() && self.b_record() && self.b_external() {
                if self.b_dummy_read != 0 {
                    self.b_load_start();
                    self.b_dummy_read = 0;
                }
                if self.b_at_end() {
                    self.b_status = B_STATUS_EOS | B_STATUS_BRDY;
                } else {
                    io.ext_write(ACCESS_ADPCM_B, self.b_curaddress, value);
                    self.b_curaddress = self.b_curaddress.wrapping_add(1);
                    self.b_status = B_STATUS_BRDY;
                }
            }
        }
    }

    // ---- 본체 (ym2608) ----
    fn update_prescale(&mut self, prescale: u8) {
        self.clock_prescale = prescale;
        let (fm, o, s) = if self.fidelity == FIDELITY_MIN {
            match prescale {
                3 => (0, 1, 3),
                2 => (1, 1, 6),
                _ => (3, 2, 3),
            }
        } else if self.fidelity == FIDELITY_MED {
            match prescale {
                3 => (3, 2, 3),
                2 => (2, 1, 3),
                _ => (6, 4, 3),
            }
        } else {
            match prescale {
                3 => (9, 2, 1),
                2 => (6, 1, 1),
                _ => (18, 4, 1),
            }
        };
        self.fm_samples_per_output = fm;
        self.rs_configure(o, s);
    }

    /// 해상도를 바꾼다 (원본 `ym2608_set_fidelity`)
    pub fn set_fidelity(&mut self, fidelity: u8) {
        self.fidelity = fidelity;
        let p = self.clock_prescale;
        self.update_prescale(p);
    }

    /// 입력 클록(Hz)에서 표본율 (원본 `ym2608_sample_rate`)
    pub fn sample_rate(&self, input_clock: u32) -> u32 {
        match self.fidelity {
            FIDELITY_MIN => input_clock / 48,
            FIDELITY_MED => input_clock / 24,
            _ => input_clock / 8,
        }
    }

    fn read_status(&mut self, io: &mut dyn Ym2608Iface) -> u8 {
        let mut result = self.status & !STATUS_BUSY & (STATUS_TIMERA | STATUS_TIMERB);
        if io.is_busy() {
            result |= STATUS_BUSY;
        }
        result
    }

    fn read_data(&mut self, io: &mut dyn Ym2608Iface) -> u8 {
        let mut result = 0u8;
        if self.address < 0x10 {
            result = self.ssg_read(io, u32::from(self.address & 0x0f));
        } else if self.address == 0xff {
            result = 1;
        }
        result
    }

    fn read_status_hi(&mut self, io: &mut dyn Ym2608Iface) -> u8 {
        let mut status = (self.status & !STATUS_BUSY) & !(0x04 | 0x08 | 0x20);
        let adpcm_status = self.b_status;
        if (adpcm_status & B_STATUS_EOS) != 0 {
            status |= 0x04;
        }
        if (adpcm_status & B_STATUS_BRDY) != 0 {
            status |= 0x08;
        }
        if (adpcm_status & B_STATUS_PLAYING) != 0 {
            status |= 0x20;
        }
        status &= !(self.flag_control & 0x1f);
        self.engine_set_reset_status(io, status, !status);
        if io.is_busy() {
            status |= STATUS_BUSY;
        }
        status
    }

    fn read_data_hi(&mut self, io: &mut dyn Ym2608Iface) -> u8 {
        let mut result = 0u8;
        if (self.address & 0xff) < 0x10 {
            result = self.b_read(io, u32::from(self.address & 0x0f));
        }
        result
    }

    /// 포트 읽기 (`offset` 0~3 = 상태·자료·상태 2·자료 2). 원본 `ym2608_read`
    pub fn read(&mut self, io: &mut dyn Ym2608Iface, offset: u32) -> u8 {
        match offset & 3 {
            0 => self.read_status(io),
            1 => self.read_data(io),
            2 => self.read_status_hi(io),
            _ => self.read_data_hi(io),
        }
    }

    fn write_address(&mut self, data: u8) {
        self.address = u16::from(data);
        if (0x2d..=0x2f).contains(&self.address) {
            if self.address == 0x2d {
                self.update_prescale(6);
            } else if self.address == 0x2e && self.clock_prescale == 6 {
                self.update_prescale(3);
            } else if self.address == 0x2f {
                self.update_prescale(2);
            }
        }
    }

    fn set_busy(&mut self, io: &mut dyn Ym2608Iface) {
        io.set_busy_end(32 * u32::from(self.clock_prescale));
    }

    fn write_data(&mut self, io: &mut dyn Ym2608Iface, data: u8) {
        if bf(u32::from(self.address), 8, 1) != 0 {
            return;
        }
        if self.address < 0x10 {
            self.ssg_write(io, u32::from(self.address & 0x0f), data);
        } else if self.address < 0x20 {
            self.a_write(usize::from(self.address & 0x0f), data);
        } else if self.address == 0x29 {
            self.irq_enable = data;
            self.irq_mask = self.irq_enable & !self.flag_control & 0x1f;
            self.engine_check_interrupts(io);
        } else {
            self.engine_write(io, self.address, data);
        }
        self.set_busy(io);
    }

    fn write_address_hi(&mut self, data: u8) {
        self.address = 0x100 | u16::from(data);
    }

    fn write_data_hi(&mut self, io: &mut dyn Ym2608Iface, data: u8) {
        if bf(u32::from(self.address), 8, 1) == 0 {
            return;
        }
        if self.address < 0x110 {
            self.b_write(io, usize::from(self.address & 0x0f), data);
        } else if self.address == 0x110 {
            if bf(u32::from(data), 7, 1) != 0 {
                self.engine_set_reset_status(io, 0, 0xff);
            } else {
                self.flag_control = data;
                self.irq_mask = self.irq_enable & !self.flag_control & 0x1f;
                self.engine_check_interrupts(io);
            }
        } else {
            self.engine_write(io, self.address, data);
        }
        self.set_busy(io);
    }

    /// 포트 쓰기 (`offset` 0~3 = 주소·자료·주소 2·자료 2). 원본 `ym2608_write`
    pub fn write(&mut self, io: &mut dyn Ym2608Iface, offset: u32, data: u8) {
        match offset & 3 {
            0 => self.write_address(data),
            1 => self.write_data(io, data),
            2 => self.write_address_hi(data),
            _ => self.write_data_hi(io, data),
        }
    }

    fn clock_fm_and_adpcm(&mut self, io: &mut dyn Ym2608Iface) {
        let fmmask = if bf(u32::from(self.irq_enable), 7, 1) != 0 { 0x3f } else { 0x07 };
        let env_counter = self.engine_clock((1u32 << CHS) - 1);
        if bf(env_counter, 0, 2) == 0 {
            self.a_clock(io, if bf(env_counter, 2, 1) != 0 { 0x0f } else { 0x3f });
        }
        self.b_clock(io);
        let mut fm = [0i32; 2];
        self.engine_output(&mut fm, 1, 32767, fmmask);
        self.a_output(&mut fm, 0x3f);
        self.b_output(&mut fm, 1);
        if self.lines.watching() {
            for c in 0..3 {
                self.lines.tap(6 + c, self.rs_last[c]);
            }
        }
        self.last_fm[0] = clampi(fm[0], -32768, 32767);
        self.last_fm[1] = clampi(fm[1], -32768, 32767);
    }

    /// 표본 `out.len()` 개를 만든다: 표본마다 [FM 왼쪽, FM 오른쪽, SSG] (원본 `ym2608_generate`)
    pub fn generate(&mut self, io: &mut dyn Ym2608Iface, out: &mut [[i32; 3]]) {
        if self.fm_samples_per_output != 0 {
            for (samp, o) in out.iter_mut().enumerate() {
                if self.rs_sampindex.wrapping_add(samp as u32).is_multiple_of(u32::from(self.fm_samples_per_output)) {
                    self.clock_fm_and_adpcm(io);
                }
                o[0] = self.last_fm[0];
                o[1] = self.last_fm[1];
            }
        } else {
            for (samp, o) in out.iter_mut().enumerate() {
                let step = self.rs_sampindex.wrapping_add(samp as u32) % 3;
                if step == 0 {
                    self.clock_fm_and_adpcm(io);
                }
                o[0] = self.last_fm[0];
                o[1] = self.last_fm[1];
                if step == 1 {
                    self.clock_fm_and_adpcm(io);
                    o[0] = (o[0] + self.last_fm[0]) / 2;
                    o[1] = (o[1] + self.last_fm[1]) / 2;
                }
            }
        }
        self.rs_resample(out);
    }

    /// 리셋 (원본 `ym2608_reset`)
    pub fn reset(&mut self, io: &mut dyn Ym2608Iface) {
        self.engine_reset(io);
        ssg_reset(&mut self.ssg);
        self.a_reset();
        self.b_reset();
        // 리듬 소리: 칩 안의 롬 (바깥 롬 파일에서 읽음)
        self.a_set_start_end(0, 0x0000, 0x01bf);
        self.a_set_start_end(1, 0x01c0, 0x043f);
        self.a_set_start_end(2, 0x0440, 0x1b7f);
        self.a_set_start_end(3, 0x1b80, 0x1cff);
        self.a_set_start_end(4, 0x1d00, 0x1f7f);
        self.a_set_start_end(5, 0x1f80, 0x1fff);
        self.irq_enable = 0x1f;
        self.flag_control = 0x1c;
        self.read_status_hi(io);
    }
}

// ---- 상태 저장 (state.rs) ----
impl crate::state::Field for OpCache {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; phase_step, total_level, block_freq, detune, multiple, eg_sustain, eg_rate, eg_shift);
        v.leave();
    }
}

impl crate::state::Field for FmOp {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; choffs, opoffs, phase, env_att, env_state, ssg_inverted, key_state, keyon_live, cache);
        v.leave();
    }
}

impl crate::state::Field for FmCh {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; choffs, feedback, feedback_in, opidx);
        v.leave();
    }
}

impl crate::state::Field for Ssg {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; regs, tone_count, tone_state, env_count, env_state, noise_count, noise_state);
        v.leave();
    }
}

impl crate::state::Field for AdpcmACh {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; playing, curnibble, curbyte, curaddress, accumulator, step_index);
        v.leave();
    }
}

impl crate::state::Field for Ym2608 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; lfo_counter, lfo_am, regdata, env_counter, status, clock_prescale, irq_mask, irq_state, timer_running, total_clocks,
            active_channels, modified_channels, prepare_count);
        crate::state::each(&mut self.ch, v, "ch");
        crate::state::each(&mut self.op, v, "op");
        crate::st_fields!(v, self; fidelity, address, fm_samples_per_output, irq_enable, flag_control, last_fm);
        self.ssg.st(v, "ssg");
        crate::st_fields!(v, self; rs_sampindex, rs_kind, rs_last, aregs);
        crate::state::each(&mut self.ach, v, "ach");
        crate::st_fields!(v, self; bregs, b_status, b_curnibble, b_curbyte, b_dummy_read, b_position, b_curaddress, b_accumulator, b_prev_accum, b_step);
        v.leave();
    }
}


// made in Kim.T.W. 수정일 : 2026-12-09
//! MoonSound (YMF278B = OPL4) — 9.0.23 `src/opl4.c`·`opl4.h`·`opl4_tab.h` 이식.
//! FM(OPL3 호환 18채널·4연산자·리듬·타이머 2개, 49,516 Hz) + 웨이브(PCM 24채널, 44,100 Hz)를 48 kHz 한 소리로 섞는다.
//!
//! 원본 머리말(요약): FM 은 실제 칩의 로그-사인 + 지수 표 방식(Nuked OPL3 와 같은 수식)으로 연산자를 만들고, 엔벨로프는
//! MAME fmopl 계열의 비율 표(`eg_inc`)로 샘플마다 움직인다. 웨이브(PCM) 구역은 ymfm 의 YMF278B PCM 엔진
//! (<https://github.com/aaronsgiles/ymfm>, `src/ymfm_pcm.h`·`ymfm_pcm.cpp` 의 pcm_registers·pcm_channel·pcm_engine)의
//! 구조를 따라 다시 쓴 것이고, 그 위의 수치 규칙(음량 법칙·패닝 표·LFO·엔벨로프 일정 등)은 이 프로젝트 자체 값이다.
//! 이 파일은 그 C 코드를 Rust 로 옮긴 것이므로 ymfm 의 BSD 3-Clause 고지를 그대로 싣는다.
//!
//! ```text
//! BSD 3-Clause License
//!
//! Copyright (c) 2021, Aaron Giles
//! All rights reserved.
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this
//!    list of conditions and the following disclaimer.
//!
//! 2. Redistributions in binary form must reproduce the above copyright notice,
//!    this list of conditions and the following disclaimer in the documentation
//!    and/or other materials provided with the distribution.
//!
//! 3. Neither the name of the copyright holder nor the names of its
//!    contributors may be used to endorse or promote products derived from
//!    this software without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//! AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//! IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
//! DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
//! FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//! DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
//! CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
//! OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//! ```
//!
//! 이 파일 자체는 이 프로젝트 코드(GPL-3.0-or-later, 작성자 KimTaeWoo). 계산은 정수만이고 원본과 비트 단위로 같다 —
//! `testdata/opl4_ref_expected.txt`(C 원본으로 만든 표본·상태 해시)와 비교하는 시험이 있다.
//!
//! 웨이브 메모리: 22비트(4 MiB). 0x000000~0x1FFFFF = 롬(yrw801, 최대 2 MiB), 0x200000~0x3FFFFF = 램(2 MiB).
//! 칩은 메모리를 가지지 않는다 — 부를 때마다 [`Opl4Mem`] 으로 빌려 받는다(원본의 `opl4_set_memory` 에 해당). 롬 슬라이스 길이가
//! 원본의 `rom_size` 다(그 밖은 0xFF 로 읽힘). 램은 쓰기가 일어나므로 `&mut [u8]` (2 MiB, 모자라는 부분은 0xFF 읽기·쓰기 무시).
//! 이렇게 하면 칩 구조체가 작고(수 KiB) `reset()` 이 메모리를 건드리지 않으며(원본과 같음), 상태 저장도 호출 쪽이 램을 직접 다룬다.

use msx_types::SAMPLE_RATE_HZ;

/// 웨이브 메모리 전체 크기 (원본 `OPL4_MEM_SIZE`)
pub const MEM_SIZE: usize = 4 << 20;
/// 램 크기 (원본 `OPL4_RAM_SIZE`)
pub const RAM_SIZE: usize = 2 << 20;

/// 호출 때마다 칩에 빌려 주는 웨이브 메모리. `rom.len()` 이 원본의 `rom_size`(최대 2 MiB 만 읽힘), `ram` 은 2 MiB([`RAM_SIZE`]).
pub struct Opl4Mem<'a> {
    pub rom: &'a [u8],
    pub ram: &'a mut [u8],
}

impl Opl4Mem<'_> {
    /// 원본 `has_memory()`: 롬이 있으면 MoonSound 를 켤 수 있다.
    pub fn has_rom(&self) -> bool {
        !self.rom.is_empty()
    }

    /// 원본 `mem_rd`
    fn rd(&self, a: u32) -> u8 {
        let a = a & 0x3F_FFFF;
        if a < 0x20_0000 {
            // 64 비트 대상에서 u32 → usize 는 잘림이 없음 (실패하면 범위 밖과 같게 0xFF)
            self.rom.get(usize::try_from(a).unwrap_or(usize::MAX)).copied().unwrap_or(0xFF)
        } else {
            self.ram.get(usize::try_from(a - 0x20_0000).unwrap_or(usize::MAX)).copied().unwrap_or(0xFF)
        }
    }
}

/// 원본 `opl4_tab.h` 의 `logsinrom`
const LOGSINROM: [u16; 256] = [
    2137, 1731, 1543, 1419, 1326, 1252, 1190, 1137, 1091, 1050, 1013, 979, 949, 920, 894, 869,
    846, 825, 804, 785, 767, 749, 732, 717, 701, 687, 672, 659, 646, 633, 621, 609,
    598, 587, 576, 566, 556, 546, 536, 527, 518, 509, 501, 492, 484, 476, 468, 461,
    453, 446, 439, 432, 425, 418, 411, 405, 399, 392, 386, 380, 375, 369, 363, 358,
    352, 347, 341, 336, 331, 326, 321, 316, 311, 307, 302, 297, 293, 289, 284, 280,
    276, 271, 267, 263, 259, 255, 251, 248, 244, 240, 236, 233, 229, 226, 222, 219,
    215, 212, 209, 205, 202, 199, 196, 193, 190, 187, 184, 181, 178, 175, 172, 169,
    167, 164, 161, 159, 156, 153, 151, 148, 146, 143, 141, 138, 136, 134, 131, 129,
    127, 125, 122, 120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96,
    94, 92, 91, 89, 87, 85, 83, 82, 80, 78, 77, 75, 74, 72, 70, 69,
    67, 66, 64, 63, 62, 60, 59, 57, 56, 55, 53, 52, 51, 49, 48, 47,
    46, 45, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30,
    29, 28, 27, 26, 25, 24, 23, 23, 22, 21, 20, 20, 19, 18, 17, 17,
    16, 15, 15, 14, 13, 13, 12, 12, 11, 10, 10, 9, 9, 8, 8, 7,
    7, 7, 6, 6, 5, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2,
    2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// 원본 `opl4_tab.h` 의 `exprom`
const EXPROM: [u16; 256] = [
    2042, 2037, 2031, 2026, 2020, 2015, 2010, 2004, 1999, 1993, 1988, 1983, 1977, 1972, 1966, 1961,
    1956, 1951, 1945, 1940, 1935, 1930, 1924, 1919, 1914, 1909, 1904, 1898, 1893, 1888, 1883, 1878,
    1873, 1868, 1863, 1858, 1853, 1848, 1843, 1838, 1833, 1828, 1823, 1818, 1813, 1808, 1803, 1798,
    1794, 1789, 1784, 1779, 1774, 1769, 1765, 1760, 1755, 1750, 1746, 1741, 1736, 1732, 1727, 1722,
    1717, 1713, 1708, 1704, 1699, 1694, 1690, 1685, 1681, 1676, 1672, 1667, 1663, 1658, 1654, 1649,
    1645, 1640, 1636, 1631, 1627, 1623, 1618, 1614, 1609, 1605, 1601, 1596, 1592, 1588, 1584, 1579,
    1575, 1571, 1566, 1562, 1558, 1554, 1550, 1545, 1541, 1537, 1533, 1529, 1525, 1520, 1516, 1512,
    1508, 1504, 1500, 1496, 1492, 1488, 1484, 1480, 1476, 1472, 1468, 1464, 1460, 1456, 1452, 1448,
    1444, 1440, 1436, 1433, 1429, 1425, 1421, 1417, 1413, 1409, 1406, 1402, 1398, 1394, 1391, 1387,
    1383, 1379, 1376, 1372, 1368, 1364, 1361, 1357, 1353, 1350, 1346, 1342, 1339, 1335, 1332, 1328,
    1324, 1321, 1317, 1314, 1310, 1307, 1303, 1300, 1296, 1292, 1289, 1286, 1282, 1279, 1275, 1272,
    1268, 1265, 1261, 1258, 1255, 1251, 1248, 1244, 1241, 1238, 1234, 1231, 1228, 1224, 1221, 1218,
    1214, 1211, 1208, 1205, 1201, 1198, 1195, 1192, 1188, 1185, 1182, 1179, 1176, 1172, 1169, 1166,
    1163, 1160, 1157, 1154, 1150, 1147, 1144, 1141, 1138, 1135, 1132, 1129, 1126, 1123, 1120, 1117,
    1114, 1111, 1108, 1105, 1102, 1099, 1096, 1093, 1090, 1087, 1084, 1081, 1078, 1075, 1072, 1069,
    1066, 1064, 1061, 1058, 1055, 1052, 1049, 1046, 1044, 1041, 1038, 1035, 1032, 1030, 1027, 1024,
];

const MT: [u8; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
const KSLROM: [u8; 16] = [0, 32, 40, 45, 48, 51, 53, 55, 56, 58, 59, 60, 61, 62, 63, 64];
const KSLSHIFT: [u8; 4] = [8, 1, 2, 0];
const REG2OP: [i8; 32] = [
    0, 1, 2, 3, 4, 5, -1, -1, 6, 7, 8, 9, 10, 11, -1, -1, 12, 13, 14, 15, 16, 17, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
];
const EG_INC: [[u8; 8]; 15] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 2, 1, 1, 1, 2],
    [1, 2, 1, 2, 1, 2, 1, 2],
    [1, 2, 2, 2, 1, 2, 2, 2],
    [2, 2, 2, 2, 2, 2, 2, 2],
    [2, 2, 2, 4, 2, 2, 2, 4],
    [2, 4, 2, 4, 2, 4, 2, 4],
    [2, 4, 4, 4, 2, 4, 4, 4],
    [4, 4, 4, 4, 4, 4, 4, 4],
    [8, 8, 8, 8, 8, 8, 8, 8],
    [0, 0, 0, 0, 0, 0, 0, 0],
];
/// 리듬 연산자 번호 (HH CY TOM SD BD)
const ROP: [[usize; 2]; 5] = [[13, 13], [17, 17], [14, 14], [16, 16], [12, 15]];

const EG_ATTACK: u8 = 1;
const EG_DECAY: u8 = 2;
const EG_SUSTAIN: u8 = 3;
const EG_RELEASE: u8 = 4;
/// 이 감쇠값 이상은 무음
const W_MAX_ATT: i32 = 0x280;

const PAN_L: [u8; 16] = [0, 8, 16, 24, 32, 40, 48, 255, 255, 0, 0, 0, 0, 0, 0, 0];
const PAN_R: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 48, 40, 32, 24, 16, 8];
const LFO_STEPS: [u8; 8] = [1, 12, 19, 25, 31, 35, 37, 42];
const AM_DEPTH: [u8; 8] = [0, 0x14, 0x20, 0x28, 0x30, 0x40, 0x50, 0x80];
const PM_DEPTH: [u8; 8] = [0, 2, 3, 4, 6, 12, 24, 48];
/// 실제 YMF278B 의 FM 표본 속도 = 33,868,800 Hz / 684 (9.0.23 은 OPL3 값 49,716 을 썼음 — 약 7센트 높았음)
const FM_RATE_HZ: u32 = 49516;
const MIXATT: [u8; 8] = [0, 8, 16, 24, 32, 40, 48, 255];

#[derive(Debug, Clone, Copy)]
struct Opl3Op {
    phase: u32,
    eg_rout: u16,
    eg_state: u8,
    key: u8,
    out: i16,
    prout: i16,
    am: u8,
    vib: u8,
    egt: u8,
    ksr: u8,
    mult: u8,
    ksl: u8,
    tl: u8,
    ar: u8,
    dr: u8,
    sl: u8,
    rr: u8,
    ws: u8,
}

const OP_INIT: Opl3Op = Opl3Op {
    phase: 0,
    eg_rout: 511,
    eg_state: 3,
    key: 0,
    out: 0,
    prout: 0,
    am: 0,
    vib: 0,
    egt: 0,
    ksr: 0,
    mult: 0,
    ksl: 0,
    tl: 0,
    ar: 0,
    dr: 0,
    sl: 0,
    rr: 0,
    ws: 0,
};

#[derive(Debug, Clone, Copy)]
struct Opl3Ch {
    fnum: u16,
    block: u8,
    kon: u8,
    fb: u8,
    cnt: u8,
    outl: u8,
    outr: u8,
}

const CH_INIT: Opl3Ch = Opl3Ch { fnum: 0, block: 0, kon: 0, fb: 0, cnt: 0, outl: 0, outr: 0 };

#[derive(Debug, Clone, Copy)]
struct Opl4PcmCache {
    step: u32,
    total_level: u32,
    pan_l: u32,
    pan_r: u32,
    eg_sustain: u32,
    eg_rate: [u8; 6],
    lfo_step: u8,
    am_depth: u8,
    pm_depth: u8,
    oct: i8,
    fnum: u16,
}

#[derive(Debug, Clone, Copy)]
struct Opl4Pch {
    baseaddr: u32,
    endpos: u32,
    looppos: u32,
    curpos: u32,
    lfo_counter: u32,
    total_level: u32,
    env_att: u16,
    eg_state: u8,
    format: u8,
    key_state: u8,
    lfo_active: u8,
    pitch_set: u8,
    cache: Opl4PcmCache,
}

/// 원본 `pch_reset_one`
const PCH_INIT: Opl4Pch = Opl4Pch {
    baseaddr: 0,
    endpos: 0,
    looppos: 0,
    curpos: 0,
    lfo_counter: 0,
    total_level: 0,
    env_att: W_MAX_ATT as u16,
    eg_state: 0,
    format: 0,
    key_state: 0,
    lfo_active: 0,
    pitch_set: 0,
    cache: Opl4PcmCache {
        step: 0,
        total_level: 0,
        pan_l: 0,
        pan_r: 0,
        eg_sustain: 0,
        eg_rate: [0; 6],
        lfo_step: 0,
        am_depth: 0,
        pm_depth: 0,
        oct: 0,
        fnum: 0,
    },
};

/// MoonSound 칩 상태 (메모리 제외). 크기는 시험 `size_report` 참조.
#[derive(Debug)]
pub struct Opl4 {
    fmreg: [u8; 512],
    op: [Opl3Op; 36],
    ch: [Opl3Ch; 18],
    addr: [u8; 2],
    lbank: u8,
    eg_cnt: u32,
    timer: u32,
    noise: u32,
    trem_pos: u8,
    vib_pos: u8,
    status: u8,
    status2: u8,
    new2_sig: u8,
    t1_cnt: u32,
    t2_cnt: u32,
    rm_hh_bit2: u8,
    rm_hh_bit3: u8,
    rm_hh_bit7: u8,
    rm_tc_bit3: u8,
    rm_tc_bit5: u8,
    wreg: [u8; 256],
    waddr: u8,
    memaddr: u32,
    pch: [Opl4Pch; 24],
    pcm_modified: u32,
    pcm_prepare: u32,
    pcm_env: u32,
    fm_acc: u32,
    pcm_acc: u32,
    fm_last: i32,
    pcm_last: i32,
    fm_prev: i32,
    pcm_prev: i32,
    fm_last_l: i32,
    fm_prev_l: i32,
    pcm_last_l: i32,
    pcm_prev_l: i32,
    /// FM 18 채널마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub fm_lines: crate::lines::Lines<18>,
    /// 웨이브 24 채널마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub wave_lines: crate::lines::Lines<24>,
}

impl Default for Opl4 {
    fn default() -> Self {
        Self::new()
    }
}

/// 원본 `calc_exp`
fn calc_exp(level: i32) -> i32 {
    let level = if level > 0x1FFF { 0x1FFF } else { level };
    (i32::from(EXPROM[(level & 0xFF) as usize]) << 1) >> (level >> 8)
}

/// 파형 8가지: phase 10비트, env 9비트 → 출력 약 ±4084
fn wave(ws: i32, phase: i32, env: i32) -> i32 {
    let mut neg = false;
    let mut phase = phase & 0x3FF;
    let ls = |i: i32| i32::from(LOGSINROM[(i & 0xFF) as usize]);
    let out: i32 = match ws & 7 {
        0 => {
            if phase & 0x200 != 0 {
                neg = true;
            }
            if phase & 0x100 != 0 {
                ls((phase & 0xFF) ^ 0xFF)
            } else {
                ls(phase & 0xFF)
            }
        }
        1 => {
            if phase & 0x200 != 0 {
                0x1000
            } else if phase & 0x100 != 0 {
                ls((phase & 0xFF) ^ 0xFF)
            } else {
                ls(phase & 0xFF)
            }
        }
        2 => {
            if phase & 0x100 != 0 {
                ls((phase & 0xFF) ^ 0xFF)
            } else {
                ls(phase & 0xFF)
            }
        }
        3 => {
            if phase & 0x100 != 0 {
                0x1000
            } else {
                ls(phase & 0xFF)
            }
        }
        4 => {
            if phase & 0x300 == 0x100 {
                neg = true;
            }
            if phase & 0x200 != 0 {
                0x1000
            } else if phase & 0x80 != 0 {
                ls(((phase ^ 0xFF) << 1) & 0xFF)
            } else {
                ls((phase << 1) & 0xFF)
            }
        }
        5 => {
            if phase & 0x200 != 0 {
                0x1000
            } else if phase & 0x80 != 0 {
                ls(((phase ^ 0xFF) << 1) & 0xFF)
            } else {
                ls((phase << 1) & 0xFF)
            }
        }
        6 => {
            if phase & 0x200 != 0 {
                neg = true;
            }
            0
        }
        _ => {
            if phase & 0x200 != 0 {
                neg = true;
                phase = (phase & 0x1FF) ^ 0x1FF;
            }
            phase << 3
        }
    };
    let v = calc_exp(out + (env << 3));
    if neg {
        -v
    } else {
        v
    }
}

/// 채널 ch(0~17)의 연산자 두 개 중 k 번째의 연산자 번호
fn ch_op(ch: usize, k: usize) -> usize {
    let b = ch / 9;
    let c = ch % 9;
    b * 18 + (c % 3) + (c / 3) * 6 + k * 3
}

fn op_keyon(op: &mut Opl3Op, bit: u8) {
    if op.key == 0 {
        op.phase = 0;
        op.eg_state = 0;
        if op.ar == 15 {
            op.eg_rout = 0;
            op.eg_state = 1;
        }
    }
    op.key |= bit;
}

fn op_keyoff(op: &mut Opl3Op, bit: u8) {
    if op.key != 0 {
        op.key &= !bit;
        if op.key == 0 {
            op.eg_state = 3;
        }
    }
}

fn bf(v: u32, start: u32, len: u32) -> u32 {
    (v >> start) & ((1u32 << len) - 1)
}

fn clampi(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// 0.09375 dB 단위 → 0~2042 (믹스 레벨용)
fn w_gain(units: i32) -> i32 {
    let l = units * 4;
    if l >= 0x1000 {
        return 0;
    }
    i32::from(EXPROM[(l & 0xFF) as usize]) >> (l >> 8)
}

/// 감쇠값 → 선형 배율 (64 단위마다 절반, 그 사이는 직선)
fn vol_factor(x: i32, att: u32) -> i32 {
    if att >= W_MAX_ATT as u32 {
        return 0;
    }
    let mul = 0x80 - (att & 0x3F) as i32;
    let sh = 7 + (att >> 6) as i32;
    ((i64::from(x) * i64::from((0x8000 * mul) >> sh)) >> 15) as i32
}

fn pan_gain(v: u8) -> i32 {
    (0x20 - i32::from(v & 0x0F)) >> (v >> 4)
}

fn eff_rate(raw: u32, correction: i32) -> u32 {
    if raw == 0 {
        return 0;
    }
    if raw == 15 {
        return 63;
    }
    clampi((raw * 4) as i32 + correction, 0, 63) as u32
}

/// 주파수 값 → 샘플 걸음 (.16). 옥타브 -8 은 멈춤
fn calc_step(oct: i32, fnum: i32, vib: i32) -> u32 {
    if oct == -8 {
        return 0;
    }
    let t = ((fnum + 1024 + vib) as u32) << (8 + oct);
    t >> 3
}

fn mix_apply(v: i32, lvl: u8) -> i32 {
    if MIXATT[usize::from(lvl)] == 255 {
        return 0;
    }
    ((i64::from(v) * i64::from(w_gain(i32::from(MIXATT[usize::from(lvl)]) * 4))) >> 11) as i32
}

impl Opl4 {
    /// 리셋 직후와 같은 상태로 만든다 (`const fn` — `static` 초기값으로 쓸 수 있다).
    pub const fn new() -> Self {
        Self {
            fmreg: [0; 512],
            op: [OP_INIT; 36],
            ch: [CH_INIT; 18],
            addr: [0; 2],
            lbank: 0,
            eg_cnt: 0,
            timer: 0,
            noise: 1,
            trem_pos: 0,
            vib_pos: 0,
            status: 0,
            status2: 0,
            new2_sig: 0,
            t1_cnt: 0,
            t2_cnt: 0,
            rm_hh_bit2: 0,
            rm_hh_bit3: 0,
            rm_hh_bit7: 0,
            rm_tc_bit3: 0,
            rm_tc_bit5: 0,
            // F8(FM 음량 섞기)은 실제 칩이 리셋하면 0x1B(양쪽 -9 dB)
            wreg: {
                let mut w = [0; 256];
                w[0xF8] = 0x1B;
                w
            },
            waddr: 0,
            memaddr: 0,
            pch: [PCH_INIT; 24],
            pcm_modified: 0xFF_FFFF,
            pcm_prepare: 0,
            pcm_env: 0,
            fm_acc: 0,
            pcm_acc: 0,
            fm_last: 0,
            pcm_last: 0,
            fm_prev: 0,
            pcm_prev: 0,
            fm_last_l: 0,
            fm_prev_l: 0,
            pcm_last_l: 0,
            pcm_prev_l: 0,
            fm_lines: crate::lines::Lines::new(),
            wave_lines: crate::lines::Lines::new(),
        }
    }

    /// FM 채널 `c`(0~17)의 연결 방식과 지금 음. 4연산자의 둘째 자리는 [`crate::lines::Voice::Pair`], 리듬 채널은 [`crate::lines::Voice::Rhythm`]
    pub fn line_fm_voice(&self, c: usize) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice, note_of};
        let c = c.min(17);
        let (b, cc) = (c / 9, c % 9);
        let con4 = if self.is_new() { self.fmreg[0x104] & 0x3F } else { 0 };
        if cc < 6 && con4 >> (b * 3 + cc % 3) & 1 != 0 && cc >= 3 {
            return (Voice::Pair, Note::Off);
        }
        let ch = &self.ch[c];
        let r = self.fmreg[0xBD];
        if r & 0x20 != 0 && b == 0 && cc >= 6 {
            // 6 = BD, 7 = HH+SD, 8 = TOM+CYM (Note::Drums 비트: 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH)
            let bits = match cc {
                6 => r >> 4 & 1,
                7 => (r >> 2 & 2) | (r << 4 & 16),
                _ => (r & 4) | (r << 2 & 8),
            };
            return (Voice::Rhythm, if bits == 0 { Note::Off } else { Note::Drums(bits) });
        }
        let voice = Voice::Fm(ch.cnt & 1);
        let note = if ch.kon == 0 { Note::Off } else { note_of((u64::from(ch.fnum) * u64::from(FM_RATE_HZ) * 1000) << ch.block >> 20) };
        (voice, note)
    }

    /// 웨이브 채널 `c`(0~23)의 웨이브 번호와 울림 (표본마다 음높이가 달라 음이름은 없음)
    pub fn line_wave_voice(&self, c: usize) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice};
        let c = c.min(23);
        let num = u16::try_from(self.r_wave_num(c)).unwrap_or(0);
        (Voice::Sample(num), if self.pch[c].eg_state == 0 { Note::Off } else { Note::Play })
    }

    /// 원본 `opl4_reset` (웨이브 메모리는 건드리지 않음)
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// FM 타이머 IRQ 선 (원본 msx.c: `opl4.status & 0x80`)
    pub fn irq(&self) -> bool {
        self.status & 0x80 != 0
    }

    /// 상태 레지스터 값 (읽어도 지워지지 않음. 원본의 `opl4.status`)
    pub fn status(&self) -> u8 {
        self.status
    }

    /// FM 타이머 1·2 중 하나라도 돌고 있나 (원본 msx.c: `opl4.fmreg[0x04] & 3`)
    pub fn timer_running(&self) -> bool {
        self.fmreg[0x04] & 3 != 0
    }

    /// 원본 `opl4_active`: 소리를 내는 중이면 true
    pub fn active(&self) -> bool {
        self.op.iter().any(|o| o.key != 0 && o.eg_rout < 400) || self.pch.iter().any(|p| p.eg_state != 0)
    }

    fn is_new(&self) -> bool {
        self.fmreg[0x105] & 1 != 0
    }

    // ------------------------------------------------------------------
    // FM (OPL3)
    // ------------------------------------------------------------------

    fn eg_step(&mut self, oi: usize, ch: &Opl3Ch) {
        let nts = i32::from((self.fmreg[0x08] >> 6) & 1);
        let mut ks = (i32::from(ch.block) << 1) | ((i32::from(ch.fnum) >> (9 - nts)) & 1);
        let op = &mut self.op[oi];
        if op.ksr == 0 {
            ks >>= 2;
        }
        let r = match op.eg_state {
            0 => i32::from(op.ar),
            1 => i32::from(op.dr),
            2 => {
                if op.egt != 0 {
                    0
                } else {
                    i32::from(op.rr)
                }
            }
            _ => i32::from(op.rr),
        };
        if r == 0 {
            return;
        }
        let mut rate = r * 4 + ks;
        if rate > 63 {
            rate = 63;
        }
        if op.eg_state == 0 && rate >= 60 {
            op.eg_rout = 0;
            op.eg_state = 1;
            return;
        }
        let shift = if rate < 48 { 12 - (rate >> 2) } else { 0 };
        let row = if rate < 48 {
            rate & 3
        } else if rate < 52 {
            4 + (rate & 3)
        } else if rate < 56 {
            8 + (rate & 3)
        } else {
            12
        };
        if self.eg_cnt & ((1u32 << shift) - 1) != 0 {
            return;
        }
        let inc = i32::from(EG_INC[row as usize][((self.eg_cnt >> shift) & 7) as usize]);
        let mut v = i32::from(op.eg_rout);
        if op.eg_state == 0 {
            v += ((!v) * inc) >> 3;
            if v <= 0 {
                v = 0;
                op.eg_state = 1;
            }
        } else {
            v += inc;
            if v > 511 {
                v = 511;
            }
            if op.eg_state == 1 {
                let sl = if op.sl == 15 { 31 << 4 } else { i32::from(op.sl) << 4 };
                if v >= sl {
                    op.eg_state = 2;
                }
            }
        }
        op.eg_rout = v as u16;
    }

    fn op_env(&self, oi: usize, ch: &Opl3Ch) -> i32 {
        let op = &self.op[oi];
        let mut ksl = (i32::from(KSLROM[(ch.fnum >> 6) as usize]) << 2) - ((8 - i32::from(ch.block)) << 5);
        if ksl < 0 {
            ksl = 0;
        }
        let mut trem = if self.trem_pos < 105 { i32::from(self.trem_pos) } else { 210 - i32::from(self.trem_pos) };
        trem >>= if self.fmreg[0xBD] & 0x80 != 0 { 2 } else { 4 };
        let e = i32::from(op.eg_rout)
            + (i32::from(op.tl) << 2)
            + (ksl >> KSLSHIFT[usize::from(op.ksl)])
            + if op.am != 0 { trem } else { 0 };
        if e > 511 {
            511
        } else {
            e
        }
    }

    fn op_phase(&mut self, oi: usize, ch: &Opl3Ch) {
        let mut f = i32::from(ch.fnum);
        let op = &mut self.op[oi];
        if op.vib != 0 {
            let mut range = (f >> 7) & 7;
            let vp = self.vib_pos;
            if vp & 3 == 0 {
                range = 0;
            } else if vp & 1 != 0 {
                range >>= 1;
            }
            if self.fmreg[0xBD] & 0x40 == 0 {
                range >>= 1;
            }
            if vp & 4 != 0 {
                range = -range;
            }
            f += range;
        }
        let inc = (((f << ch.block) >> 1) as u32).wrapping_mul(u32::from(MT[usize::from(op.mult)])) >> 1;
        op.phase = op.phase.wrapping_add(inc) & 0x7FFFF;
    }

    /// 연산자 하나: 위상·엔벨로프 진행 후 출력
    fn op_out(&mut self, oi: usize, ch: &Opl3Ch, modv: i32, phase_override: i32) -> i32 {
        if self.op[oi].eg_state == 3 && self.op[oi].eg_rout >= 511 {
            self.op_phase(oi, ch);
            let op = &mut self.op[oi];
            op.prout = op.out;
            op.out = 0;
            return 0;
        }
        self.eg_step(oi, ch);
        let ph = if phase_override >= 0 { phase_override } else { (self.op[oi].phase >> 9) as i32 };
        self.op_phase(oi, ch);
        let ws = if self.is_new() { i32::from(self.op[oi].ws & 7) } else { i32::from(self.op[oi].ws & 3) };
        self.op[oi].prout = self.op[oi].out;
        let env = self.op_env(oi, ch);
        self.op[oi].out = wave(ws, ph + modv, env) as i16;
        i32::from(self.op[oi].out)
    }

    fn fb_mod(&self, oi: usize, fb: u8) -> i32 {
        if fb != 0 {
            (i32::from(self.op[oi].out) + i32::from(self.op[oi].prout)) >> (9 - u32::from(fb))
        } else {
            0
        }
    }

    /// 한 FM 샘플 (49,716 Hz): 왼쪽·오른쪽
    fn fm_sample(&mut self) -> (i32, i32) {
        self.eg_cnt = self.eg_cnt.wrapping_add(1);
        self.timer = self.timer.wrapping_add(1);
        if self.timer & 0x3F == 0 {
            self.trem_pos = ((u32::from(self.trem_pos) + 1) % 210) as u8;
        }
        if self.timer & 0x3FF == 0 {
            self.vib_pos = (self.vib_pos + 1) & 7;
        }
        let mut nz13 = 0i32;
        let mut nz16 = 0i32;
        {
            let mut n = self.noise;
            for i in 0..36 {
                if i == 13 {
                    nz13 = (n & 1) as i32;
                }
                if i == 16 {
                    nz16 = (n & 1) as i32;
                }
                let b = ((n >> 14) ^ n) & 1;
                n = (n >> 1) | (b << 22);
            }
            self.noise = n;
        }
        let mut lsum = 0i32;
        let mut rsum = 0i32;
        let nw = self.is_new();
        let con4: u8 = if nw { self.fmreg[0x104] & 0x3F } else { 0 };
        let rhythm = self.fmreg[0xBD] & 0x20 != 0;
        for c in 0..18usize {
            let ch = self.ch[c];
            let b = c / 9;
            let cc = c % 9;
            let out: i32;
            if cc < 6 && (con4 >> (b * 3 + cc % 3)) & 1 != 0 {
                if cc >= 3 {
                    continue;
                }
                let ch2 = self.ch[c + 3];
                let (a, bb, cop, d) = (ch_op(c, 0), ch_op(c, 1), ch_op(c + 3, 0), ch_op(c + 3, 1));
                let alg = (ch.cnt & 1) | ((ch2.cnt & 1) << 1);
                let fbm = self.fb_mod(a, ch.fb);
                let o1 = self.op_out(a, &ch, fbm, -1);
                match alg {
                    0 => {
                        let o2 = self.op_out(bb, &ch, o1, -1);
                        let o3 = self.op_out(cop, &ch, o2, -1);
                        out = self.op_out(d, &ch, o3, -1);
                    }
                    1 => {
                        let o2 = self.op_out(bb, &ch, 0, -1);
                        let o3 = self.op_out(cop, &ch, o2, -1);
                        out = o1 + self.op_out(d, &ch, o3, -1);
                    }
                    2 => {
                        let o2 = self.op_out(bb, &ch, o1, -1);
                        let o3 = self.op_out(cop, &ch, 0, -1);
                        out = o2 + self.op_out(d, &ch, o3, -1);
                    }
                    _ => {
                        let o2 = self.op_out(bb, &ch, 0, -1);
                        let o3 = self.op_out(cop, &ch, o2, -1);
                        out = o1 + o3 + self.op_out(d, &ch, 0, -1);
                    }
                }
            } else if rhythm && b == 0 && cc >= 6 {
                let m = ch_op(c, 0);
                let k = ch_op(c, 1);
                if cc == 6 {
                    let fbm = self.fb_mod(m, ch.fb);
                    let o1 = self.op_out(m, &ch, fbm, -1);
                    let modv = if ch.cnt & 1 != 0 { 0 } else { o1 };
                    out = 2 * self.op_out(k, &ch, modv, -1);
                } else if cc == 7 {
                    let p13 = self.op[m].phase >> 9;
                    let hb2 = ((p13 >> 2) & 1) as i32;
                    let hb3 = ((p13 >> 3) & 1) as i32;
                    let hb7 = ((p13 >> 7) & 1) as i32;
                    let hb8 = ((p13 >> 8) & 1) as i32;
                    self.rm_hh_bit2 = hb2 as u8;
                    self.rm_hh_bit3 = hb3 as u8;
                    self.rm_hh_bit7 = hb7 as u8;
                    let tb3 = i32::from(self.rm_tc_bit3);
                    let tb5 = i32::from(self.rm_tc_bit5);
                    let x = (hb2 ^ hb7) | (hb3 ^ tb5) | (tb3 ^ tb5);
                    let phh = (x << 9) | (if (x ^ nz13) != 0 { 0xD0 } else { 0x34 });
                    let psd = (hb8 << 9) | ((hb8 ^ nz16) << 8);
                    let a = self.op_out(m, &ch, 0, phh);
                    let bq = self.op_out(k, &ch, 0, psd);
                    out = 2 * (a + bq);
                } else {
                    let p17 = self.op[k].phase >> 9;
                    let hb2 = i32::from(self.rm_hh_bit2);
                    let hb3 = i32::from(self.rm_hh_bit3);
                    let hb7 = i32::from(self.rm_hh_bit7);
                    let tb3 = ((p17 >> 3) & 1) as i32;
                    let tb5 = ((p17 >> 5) & 1) as i32;
                    self.rm_tc_bit3 = tb3 as u8;
                    self.rm_tc_bit5 = tb5 as u8;
                    let x = (hb2 ^ hb7) | (hb3 ^ tb5) | (tb3 ^ tb5);
                    let a = self.op_out(m, &ch, 0, -1);
                    let bq = self.op_out(k, &ch, 0, (x << 9) | 0x80);
                    out = 2 * (a + bq);
                }
            } else {
                let m = ch_op(c, 0);
                let k = ch_op(c, 1);
                let fbm = self.fb_mod(m, ch.fb);
                let o1 = self.op_out(m, &ch, fbm, -1);
                out = if ch.cnt & 1 != 0 { o1 + self.op_out(k, &ch, 0, -1) } else { self.op_out(k, &ch, o1, -1) };
            }
            let out = self.fm_lines.gain(c, out);
            if self.fm_lines.watching() {
                self.fm_lines.tap(c, out * 4);
            }
            let ol = if nw { ch.outl != 0 } else { true };
            let orr = if nw { ch.outr != 0 } else { true };
            if ol {
                lsum += out;
            }
            if orr {
                rsum += out;
            }
        }
        // 타이머 (80 µs·320 µs 단위 ≈ 4·16 샘플)
        let t4 = self.fmreg[0x04];
        if t4 & 1 != 0 {
            if self.t1_cnt == 0 {
                self.t1_cnt = (256 - u32::from(self.fmreg[0x02])) * 4;
            }
            self.t1_cnt = self.t1_cnt.wrapping_sub(1);
            if self.t1_cnt == 0 && t4 & 0x40 == 0 {
                self.status |= 0xC0;
            }
        }
        if t4 & 2 != 0 {
            if self.t2_cnt == 0 {
                self.t2_cnt = (256 - u32::from(self.fmreg[0x03])) * 16;
            }
            self.t2_cnt = self.t2_cnt.wrapping_sub(1);
            if self.t2_cnt == 0 && t4 & 0x20 == 0 {
                self.status |= 0xA0;
            }
        }
        (lsum, rsum)
    }

    fn fm_write(&mut self, bank: usize, a: u8, v: u8) {
        let r = bank * 256 + usize::from(a);
        if bank != 0 && a == 0x05 {
            if v & 2 != 0 && self.new2_sig == 0 {
                self.status2 = 0x02;
                self.new2_sig = 1;
            }
            self.fmreg[0x105] = v;
            return;
        }
        if bank != 0 && a == 0x04 {
            self.fmreg[0x104] = v;
            return;
        }
        self.fmreg[r] = v;
        if bank == 0 && a == 0x04 {
            if v & 0x80 != 0 {
                self.status = 0;
                return;
            }
            if v & 1 == 0 {
                self.t1_cnt = 0;
            }
            if v & 2 == 0 {
                self.t2_cnt = 0;
            }
            return;
        }
        let hi = a & 0xE0;
        let lo = usize::from(a & 0x1F);
        if (0x20..=0x80).contains(&hi) && hi != 0xA0 && REG2OP[lo] >= 0 {
            let op = &mut self.op[bank * 18 + REG2OP[lo] as usize];
            match hi {
                0x20 => {
                    op.am = v >> 7;
                    op.vib = (v >> 6) & 1;
                    op.egt = (v >> 5) & 1;
                    op.ksr = (v >> 4) & 1;
                    op.mult = v & 15;
                }
                0x40 => {
                    op.ksl = v >> 6;
                    op.tl = v & 63;
                }
                0x60 => {
                    op.ar = v >> 4;
                    op.dr = v & 15;
                }
                0x80 => {
                    op.sl = v >> 4;
                    op.rr = v & 15;
                }
                _ => {}
            }
            return;
        }
        if hi == 0xE0 && REG2OP[lo] >= 0 {
            self.op[bank * 18 + REG2OP[lo] as usize].ws = v & 7;
            return;
        }
        if (0xA0..=0xA8).contains(&a) {
            let c = bank * 9 + usize::from(a - 0xA0);
            self.ch[c].fnum = (self.ch[c].fnum & 0x300) | u16::from(v);
            return;
        }
        if (0xB0..=0xB8).contains(&a) {
            let cc = usize::from(a - 0xB0);
            let c = bank * 9 + cc;
            self.ch[c].fnum = (self.ch[c].fnum & 0xFF) | (u16::from(v & 3) << 8);
            self.ch[c].block = (v >> 2) & 7;
            let k = (v >> 5) & 1;
            let con4 = self.is_new() && cc < 6 && ((self.fmreg[0x104] >> (bank * 3 + cc % 3)) & 1) != 0;
            if con4 && cc >= 3 {
                self.ch[c].kon = k;
                return;
            }
            if k != 0 && self.ch[c].kon == 0 {
                op_keyon(&mut self.op[ch_op(c, 0)], 1);
                op_keyon(&mut self.op[ch_op(c, 1)], 1);
                if con4 {
                    op_keyon(&mut self.op[ch_op(c + 3, 0)], 1);
                    op_keyon(&mut self.op[ch_op(c + 3, 1)], 1);
                }
            } else if k == 0 && self.ch[c].kon != 0 {
                op_keyoff(&mut self.op[ch_op(c, 0)], 1);
                op_keyoff(&mut self.op[ch_op(c, 1)], 1);
                if con4 {
                    op_keyoff(&mut self.op[ch_op(c + 3, 0)], 1);
                    op_keyoff(&mut self.op[ch_op(c + 3, 1)], 1);
                }
            }
            self.ch[c].kon = k;
            if con4 {
                self.ch[c + 3].fnum = self.ch[c].fnum;
                self.ch[c + 3].block = self.ch[c].block;
            }
            return;
        }
        if (0xC0..=0xC8).contains(&a) {
            let ch = &mut self.ch[bank * 9 + usize::from(a - 0xC0)];
            ch.fb = (v >> 1) & 7;
            ch.cnt = v & 1;
            ch.outl = (v >> 4) & 1;
            ch.outr = (v >> 5) & 1;
            return;
        }
        if bank == 0 && a == 0xBD {
            for (i, rop) in ROP.iter().enumerate() {
                let on = (v & 0x20) != 0 && ((v >> i) & 1) != 0;
                for &oi in rop.iter() {
                    if on {
                        op_keyon(&mut self.op[oi], 2);
                    } else {
                        op_keyoff(&mut self.op[oi], 2);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 웨이브 (PCM)
    // ------------------------------------------------------------------

    fn r_wave_num(&self, c: usize) -> u32 {
        u32::from(self.wreg[c + 0x08]) | (bf(u32::from(self.wreg[c + 0x20]), 0, 1) << 8)
    }
    fn r_fnumber(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x20]), 1, 7) | (bf(u32::from(self.wreg[c + 0x38]), 0, 3) << 7)
    }
    fn r_pseudo_reverb(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x38]), 3, 1)
    }
    fn r_octave(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x38]), 4, 4)
    }
    fn r_total_level(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x50]), 1, 7)
    }
    fn r_damp(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x68]), 6, 1)
    }
    fn r_output_channel(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x68]), 4, 1)
    }
    fn r_panpot(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x68]), 0, 4)
    }
    fn r_lfo_speed(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x80]), 3, 3)
    }
    fn r_vibrato(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x80]), 0, 3)
    }
    fn r_attack_rate(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x98]), 4, 4)
    }
    fn r_decay_rate(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0x98]), 0, 4)
    }
    fn r_sustain_level(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0xB0]), 4, 4)
    }
    fn r_sustain_rate(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0xB0]), 0, 4)
    }
    fn r_rate_correction(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0xC8]), 4, 4)
    }
    fn r_release_rate(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0xC8]), 0, 4)
    }
    fn r_am_depth(&self, c: usize) -> u32 {
        bf(u32::from(self.wreg[c + 0xE0]), 0, 3)
    }
    fn r_wave_header_bank(&self) -> u32 {
        bf(u32::from(self.wreg[0x02]), 2, 3)
    }

    /// 22비트 주소를 돌려주고 1 늘림
    fn mem_addr_step(&mut self) -> u32 {
        let a = self.memaddr;
        self.memaddr = (a + 1) & 0x3F_FFFF;
        a
    }

    /// pcm_registers::cache_channel_data — 레지스터에서 채널 계산값을 한 번 만들어 둠
    fn pch_cache(&mut self, c: usize) {
        let octave: i32 = (((self.r_octave(c) << 4) as u8 as i8) as i32) >> 4;
        let fnum = self.r_fnumber(c);
        let step = if self.pch[c].pitch_set != 0 { calc_step(octave, fnum as i32, 0) } else { 0 };
        let tl = self.r_total_level(c);
        let total_level = (if tl == 0x7F { 0xFF } else { tl }) << 10;
        let pidx = (if self.r_output_channel(c) != 0 { 8 } else { self.r_panpot(c) }) as usize;
        let pan_l = pan_gain(PAN_L[pidx]) as u32;
        let pan_r = pan_gain(PAN_R[pidx]) as u32;
        // 레지스터 비트 묶음(3비트)이라 u32 → usize 잘림 없음
        let lfo_step = LFO_STEPS[usize::try_from(self.r_lfo_speed(c)).unwrap_or(0)];
        let am_depth = AM_DEPTH[usize::try_from(self.r_am_depth(c)).unwrap_or(0)];
        let pm_depth = PM_DEPTH[usize::try_from(self.r_vibrato(c)).unwrap_or(0)];
        let mut eg_sustain = self.r_sustain_level(c);
        eg_sustain |= (eg_sustain + 1) & 0x10;
        eg_sustain <<= 5;
        let mut corr = 0i32;
        if self.r_rate_correction(c) != 15 {
            corr = 2 * clampi(octave + self.r_rate_correction(c) as i32, 0, 15) + bf(fnum, 9, 1) as i32;
        }
        // eff_rate 는 0~63 으로 묶여 나오므로 u8 로 잘림 없음
        let ar = u8::try_from(eff_rate(self.r_attack_rate(c), corr)).unwrap_or(u8::MAX);
        let dr = u8::try_from(eff_rate(self.r_decay_rate(c), corr)).unwrap_or(u8::MAX);
        let sr = u8::try_from(eff_rate(self.r_sustain_rate(c), corr)).unwrap_or(u8::MAX);
        let rr = u8::try_from(eff_rate(self.r_release_rate(c), corr)).unwrap_or(u8::MAX);
        let k = &mut self.pch[c].cache;
        k.oct = octave as i8;
        k.fnum = fnum as u16;
        k.step = step;
        k.total_level = total_level;
        k.pan_l = pan_l;
        k.pan_r = pan_r;
        k.lfo_step = lfo_step;
        k.am_depth = am_depth;
        k.pm_depth = pm_depth;
        k.eg_sustain = eg_sustain;
        k.eg_rate[usize::from(EG_ATTACK)] = ar;
        k.eg_rate[usize::from(EG_DECAY)] = dr;
        k.eg_rate[usize::from(EG_SUSTAIN)] = sr;
        k.eg_rate[usize::from(EG_RELEASE)] = rr;
    }

    /// 키 켜짐: 감쇠값을 가장 조용한 데서 시작
    fn pch_keyon(&mut self, c: usize) {
        self.pch_cache(c);
        let p = &mut self.pch[c];
        p.env_att = W_MAX_ATT as u16;
        if p.cache.eg_rate[usize::from(EG_ATTACK)] < 63 {
            p.eg_state = EG_ATTACK;
        } else {
            p.env_att = 0;
            p.eg_state = if p.cache.eg_sustain != 0 { EG_DECAY } else { EG_SUSTAIN };
        }
        p.curpos = 0;
    }

    /// 지금 상태의 레이트. 댐프·의사 반향은 디케이~릴리스에서만
    fn pch_rate(&self, c: usize) -> u32 {
        let p = &self.pch[c];
        let rate = u32::from(p.cache.eg_rate[usize::from(p.eg_state)]);
        if p.eg_state == EG_ATTACK {
            return rate;
        }
        if self.r_damp(c) != 0 {
            return if i32::from(p.env_att) < 0x80 { 48 } else { 63 };
        }
        if self.r_pseudo_reverb(c) != 0 && p.env_att >= 0xC0 {
            return 20;
        }
        rate
    }

    /// eg = 샘플마다 1 씩 느는 엔벨로프 카운터
    fn pch_clock_envelope(&mut self, c: usize, eg: u32) {
        if self.pch[c].eg_state == 0 {
            return;
        }
        let rate = self.pch_rate(c);
        let p = &mut self.pch[c];
        if p.eg_state == EG_ATTACK && rate >= 63 {
            return;
        }
        let sh = if rate < 4 {
            12
        } else if rate < 48 {
            12 - (rate >> 2)
        } else {
            0
        };
        if eg & ((1u32 << sh) - 1) != 0 {
            return;
        }
        let row = if rate < 4 {
            14
        } else if rate < 52 {
            rate & 3
        } else if rate < 56 {
            4 + (rate & 3)
        } else if rate < 60 {
            8 + (rate & 3)
        } else {
            12
        };
        let incr = i32::from(EG_INC[row as usize][((eg >> sh) & 7) as usize]);
        if p.eg_state == EG_ATTACK {
            let nv = i32::from(p.env_att) + (((!i32::from(p.env_att)) * incr) >> 4);
            if nv <= 0 {
                p.env_att = 0;
                p.eg_state = if p.cache.eg_sustain != 0 { EG_DECAY } else { EG_SUSTAIN };
            } else {
                p.env_att = nv as u16;
            }
        } else if p.eg_state == EG_DECAY {
            p.env_att = (i32::from(p.env_att) + incr) as u16;
            if u32::from(p.env_att) >= p.cache.eg_sustain {
                p.eg_state = if i32::from(p.env_att) < W_MAX_ATT { EG_SUSTAIN } else { 0 };
            }
        } else {
            p.env_att = (i32::from(p.env_att) + incr) as u16;
            if i32::from(p.env_att) >= W_MAX_ATT {
                p.env_att = W_MAX_ATT as u16;
                p.eg_state = 0;
            }
        }
    }

    /// 비브라토: LFO 를 F-number 에 더할 값으로
    fn pch_vib(&self, c: usize) -> i32 {
        let p = &self.pch[c];
        let mut lfo_fm = (p.lfo_counter >> 12) as i32;
        if lfo_fm & 0x10 != 0 {
            lfo_fm ^= 0x1F;
        }
        if lfo_fm & 0x20 != 0 {
            lfo_fm = -(lfo_fm & 0x0F);
        }
        (lfo_fm * i32::from(p.cache.pm_depth)) / 12
    }

    /// 트레몰로: LFO 삼각파 x 깊이
    fn pch_am(&self, c: usize) -> i32 {
        let p = &self.pch[c];
        let mut lfo_am = (p.lfo_counter >> 10) as i32;
        if lfo_am >= 0x80 {
            lfo_am ^= 0xFF;
        }
        (lfo_am * i32::from(p.cache.am_depth)) >> 7
    }

    fn pch_fetch_at(&self, c: usize, posfix: u32, mem: &Opl4Mem) -> i16 {
        let p = &self.pch[c];
        let mut addr = p.baseaddr;
        let pos = posfix >> 16;
        if p.format == 0 {
            return (u32::from(mem.rd(addr.wrapping_add(pos))) << 8) as i16;
        }
        if p.format == 3 {
            return 0;
        }
        if p.format == 2 {
            addr = addr.wrapping_add(pos * 2);
            return ((u32::from(mem.rd(addr)) << 8) | u32::from(mem.rd(addr.wrapping_add(1)))) as i16;
        }
        addr = addr.wrapping_add((pos / 2) * 3);
        if pos & 1 == 0 {
            ((u32::from(mem.rd(addr)) << 8) | ((u32::from(mem.rd(addr.wrapping_add(1))) << 4) & 0xF0)) as i16
        } else {
            ((u32::from(mem.rd(addr.wrapping_add(2))) << 8) | (u32::from(mem.rd(addr.wrapping_add(1))) & 0xF0)) as i16
        }
    }

    /// 위치 앞으로 후 루프 끝에 닿으면 루프 시작 쪽으로 되돌림
    fn pch_next(&self, c: usize, pos: u32, inc: u32) -> u32 {
        let p = &self.pch[c];
        let e = (0x10000u32.wrapping_sub(p.endpos >> 16)) & 0xFFFF;
        let mut n = pos.wrapping_add(inc) & 0xFFFF_0000;
        let ip = n >> 16;
        let frac = pos & 0xFFFF;
        if ip + e >= 0x10000 {
            n = n.wrapping_add((e + (p.looppos >> 16)) << 16) & 0xFFFF_0000;
        }
        n | frac
    }

    /// 한 채널의 출력 (좌우에 더함) 과 샘플 위치 한 걸음
    fn pch_output(&mut self, c: usize, out: &mut [i32; 2], mem: &Opl4Mem) {
        if self.pch[c].eg_state == 0 {
            return;
        }
        let lfo_on = self.pch[c].lfo_active != 0;
        let curpos = self.pch[c].curpos;
        let np = self.pch_next(c, curpos, 0x10000);
        let s1 = i64::from(self.pch_fetch_at(c, curpos, mem));
        let s2 = i64::from(self.pch_fetch_at(c, np, mem));
        let fr = i64::from(curpos & 0xFFFF);
        let smp = ((s1 * (0x10000 - fr) + s2 * fr) >> 16) as i16 as i32;
        let cache = self.pch[c].cache;
        let mut env = i32::from(self.pch[c].env_att) + if lfo_on && cache.am_depth != 0 { self.pch_am(c) } else { 0 };
        if env > W_MAX_ATT {
            env = W_MAX_ATT;
        }
        let v = vol_factor(vol_factor(smp, env as u32), self.pch[c].total_level >> 8);
        let v = self.wave_lines.gain(c, v);
        if self.wave_lines.watching() {
            self.wave_lines.tap(c, v);
        }
        out[0] += (v * cache.pan_l as i32) >> 5;
        out[1] += (v * cache.pan_r as i32) >> 5;
        let step = if lfo_on && cache.pm_depth != 0 {
            calc_step(i32::from(cache.oct), i32::from(cache.fnum), self.pch_vib(c))
        } else {
            cache.step
        };
        let sp = (curpos & 0xFFFF) + step;
        if sp >= 0x10000 {
            self.pch[c].curpos = self.pch_next(c, curpos & 0xFFFF_0000, (sp >> 16) << 16) | (sp & 0xFFFF);
        } else {
            self.pch[c].curpos = (curpos & 0xFFFF_0000) | sp;
        }
    }

    /// 음색 머리(12바이트)를 읽어 채널에 올림 (pcm_channel::load_wavetable)
    fn pch_load_wavetable(&mut self, c: usize, mem: &mut Opl4Mem) {
        let wavnum = self.r_wave_num(c);
        let mut hdr = 12 * wavnum;
        if wavnum >= 384 {
            let bank = self.r_wave_header_bank();
            if bank != 0 {
                hdr = 512 * 1024 * bank + (wavnum - 384) * 12;
            }
        }
        let b0 = mem.rd(hdr);
        let format = bf(u32::from(b0), 6, 2) as u8;
        let mut baseaddr = bf(u32::from(b0), 0, 6) << 16;
        baseaddr |= u32::from(mem.rd(hdr + 1)) << 8;
        baseaddr |= u32::from(mem.rd(hdr + 2));
        let looppos = ((u32::from(mem.rd(hdr + 3)) << 8) | u32::from(mem.rd(hdr + 4))) << 16;
        let e = (u32::from(mem.rd(hdr + 5)) << 8) | u32::from(mem.rd(hdr + 6));
        let endpos = 0u32.wrapping_sub(e) << 16;
        {
            let p = &mut self.pch[c];
            p.format = format;
            p.baseaddr = baseaddr;
            p.looppos = looppos;
            p.endpos = endpos;
        }
        self.pcm_write(0x80 + c as u8, mem.rd(hdr + 7), mem);
        self.pcm_write(0x98 + c as u8, mem.rd(hdr + 8), mem);
        self.pcm_write(0xB0 + c as u8, mem.rd(hdr + 9), mem);
        self.pcm_write(0xC8 + c as u8, mem.rd(hdr + 10), mem);
        self.pcm_write(0xE0 + c as u8, mem.rd(hdr + 11), mem);
        if self.pch[c].key_state & 1 != 0 {
            self.pch_keyon(c);
        } else {
            self.pch[c].curpos = 0;
        }
    }

    fn pcm_write(&mut self, r: u8, v: u8, mem: &mut Opl4Mem) {
        self.pcm_modified = 0xFF_FFFF;
        if (0x20..=0x4F).contains(&r) {
            self.pch[usize::from(r - 0x20) % 24].pitch_set = 1;
        }
        self.wreg[usize::from(r)] = if r == 0x03 { v & 0x3F } else { v };
        if r == 0x05 {
            self.memaddr = (u32::from(self.wreg[3]) << 16) | (u32::from(self.wreg[4]) << 8) | u32::from(v);
        } else if r == 0x06 {
            if self.wreg[2] & 1 != 0 {
                let a = self.mem_addr_step();
                if a >= 0x20_0000 && (a as usize) < MEM_SIZE
                    && let Some(m) = mem.ram.get_mut((a - 0x20_0000) as usize)
                {
                    *m = v;
                }
            }
            return;
        }
        if (0x50..=0x67).contains(&r) && v & 1 != 0 {
            let tl = u32::from(v >> 1);
            self.pch[usize::from(r - 0x50)].total_level = (if tl == 0x7F { 0xFF } else { tl }) << 10;
        }
        if (0x68..=0x7F).contains(&r) {
            let c = usize::from(r - 0x68);
            if v & 0x80 != 0 {
                if self.pch[c].key_state & 1 == 0 {
                    self.pch[c].key_state = 1;
                    self.pch_keyon(c);
                }
            } else if self.pch[c].key_state & 1 != 0 {
                self.pch[c].key_state = 0;
                self.pch[c].eg_state = EG_RELEASE;
            }
            self.pch[c].lfo_active = if v & 0x20 != 0 { 0 } else { 1 };
            if v & 0x20 != 0 {
                self.pch[c].lfo_counter = 0;
            }
        } else if (0x08..=0x1F).contains(&r) {
            self.pch_load_wavetable(usize::from(r - 0x08), mem);
        }
    }

    /// 한 샘플 만들고 한 걸음 (44.1 kHz)
    fn pcm_sample(&mut self, mem: &Opl4Mem) -> (i32, i32) {
        let prep = self.pcm_modified != 0 || {
            let old = self.pcm_prepare;
            self.pcm_prepare = self.pcm_prepare.wrapping_add(1);
            old >= 4096
        };
        if prep {
            for c in 0..24 {
                self.pch_cache(c);
            }
            self.pcm_modified = 0;
            self.pcm_prepare = 0;
        }
        let mut out = [0i32; 2];
        for c in 0..24 {
            self.pch_output(c, &mut out, mem);
        }
        self.pcm_env = self.pcm_env.wrapping_add(1);
        let eg = self.pcm_env;
        let tl_cnt = eg % 9;
        let tl_step = (eg / 9) % 3;
        for c in 0..24 {
            let p = &mut self.pch[c];
            if tl_cnt == 0 {
                let mut tl = p.total_level >> 10;
                let dest = p.cache.total_level >> 10;
                if tl_step == 0 {
                    if tl < dest {
                        tl += 1;
                    }
                } else if tl > dest {
                    tl -= 1;
                }
                p.total_level = tl << 10;
            }
            if p.lfo_active != 0 {
                p.lfo_counter = (p.lfo_counter + u32::from(p.cache.lfo_step)) & 0x3FFFF;
            }
            self.pch_clock_envelope(c, eg);
        }
        (out[0], out[1])
    }

    // ------------------------------------------------------------------
    // 바깥
    // ------------------------------------------------------------------

    /// FM 포트 쓰기. `port` 0~3 = C4h~C7h (짝수 = 주소, 홀수 = 데이터. 데이터는 포트와 상관없이 마지막 주소 뱅크로)
    pub fn write_fm(&mut self, port: u8, v: u8) {
        if port & 1 == 0 {
            let ab = (port >> 1) & 1;
            self.addr[usize::from(ab)] = v;
            self.lbank = ab;
            return;
        }
        let mut bank = usize::from(self.lbank & 1);
        if bank != 0 && !self.is_new() && self.addr[1] != 0x05 {
            bank = 0;
        }
        self.fm_write(bank, self.addr[bank], v);
    }

    /// FM 포트 읽기. 짝수 포트 = 상태(읽으면 NEW2 안내 비트가 지워짐), 홀수 = 0xFF
    pub fn read_fm(&mut self, port: u8) -> u8 {
        if port & 1 == 0 {
            let r = self.status | self.status2;
            self.status2 = 0;
            return r;
        }
        0xFF
    }

    /// 웨이브 포트 쓰기. `port` 0 = 7Eh(주소), 1 = 7Fh(데이터). FM 의 NEW2(105h 비트 1)가 꺼져 있으면 무시
    pub fn write_wave(&mut self, port: u8, v: u8, mem: &mut Opl4Mem) {
        if self.fmreg[0x105] & 2 == 0 {
            return;
        }
        if port == 0 {
            self.waddr = v;
            return;
        }
        self.pcm_write(self.waddr, v, mem);
    }

    /// 웨이브 포트 읽기. `port` 0 = 7Eh(0xFF), 1 = 7Fh(데이터; R#6 은 메모리 읽기로 주소가 늘어남)
    pub fn read_wave(&mut self, port: u8, mem: &Opl4Mem) -> u8 {
        if self.fmreg[0x105] & 2 == 0 {
            return 0xFF;
        }
        if port == 0 {
            return 0xFF;
        }
        let r = self.waddr;
        if r == 0x02 {
            return (self.wreg[2] & 0x1F) | 0x20;
        }
        if r == 0x06 {
            let a = self.mem_addr_step();
            return mem.rd(a);
        }
        self.wreg[usize::from(r)]
    }

    /// 48 kHz 한 샘플. `(모노, 왼쪽, 오른쪽)` — 모노는 원본 `opl4_calc48` 과 같고 `(왼쪽 + 오른쪽) / 2 == 모노`.
    /// 약 ±32767 이라 호출 쪽에서 16비트로 자른다(원본 msx.c 의 `clip16`). 내부 FM 은 49,516 Hz(33.8688 MHz / 684)·웨이브는 44,100 Hz 로 돌고
    /// 직선 보간으로 48 kHz 로 바꾼다 — 호출 쪽은 48 kHz 한 샘플마다 한 번 부르면 된다.
    pub fn calc48_stereo(&mut self, mem: &Opl4Mem) -> (i32, i32, i32) {
        // 나눗셈용 i64 표본률 (상수로 접혀 기계어는 맨 48000 과 같음)
        let rate = i64::from(SAMPLE_RATE_HZ);
        self.fm_acc += FM_RATE_HZ;
        while self.fm_acc >= SAMPLE_RATE_HZ {
            self.fm_acc -= SAMPLE_RATE_HZ;
            let (l, r) = self.fm_sample();
            let m = self.wreg[0xF8];
            let mix_l = mix_apply(l, m & 7);
            let mix_r = mix_apply(r, (m >> 3) & 7);
            self.fm_prev = self.fm_last;
            self.fm_last = mix_l + mix_r;
            self.fm_prev_l = self.fm_last_l;
            self.fm_last_l = mix_l * 2;
        }
        self.pcm_acc += 44100;
        while self.pcm_acc >= SAMPLE_RATE_HZ {
            self.pcm_acc -= SAMPLE_RATE_HZ;
            let (l, r) = self.pcm_sample(mem);
            let m = self.wreg[0xF9];
            let mix_l = mix_apply(l, m & 7);
            let mix_r = mix_apply(r, (m >> 3) & 7);
            self.pcm_prev = self.pcm_last;
            self.pcm_last = (mix_l + mix_r) / 2;
            self.pcm_prev_l = self.pcm_last_l;
            self.pcm_last_l = mix_l;
        }
        // 보간 몫은 두 i32 사이라 i32 에 들어감 (핫 경로라 `as` 그대로)
        let fm = self.fm_prev + ((i64::from(self.fm_last - self.fm_prev) * i64::from(self.fm_acc)) / rate) as i32;
        let pcm = self.pcm_prev + ((i64::from(self.pcm_last - self.pcm_prev) * i64::from(self.pcm_acc)) / rate) as i32;
        let mono = fm * 69 / 100 + pcm * 17 / 100;
        let fm_l = self.fm_prev_l + ((i64::from(self.fm_last_l - self.fm_prev_l) * i64::from(self.fm_acc)) / rate) as i32;
        let pcm_l = self.pcm_prev_l + ((i64::from(self.pcm_last_l - self.pcm_prev_l) * i64::from(self.pcm_acc)) / rate) as i32;
        let l = fm_l * 69 / 100 + pcm_l * 17 / 100;
        (mono, l, 2 * mono - l)
    }

    /// 원본 `opl4_calc48` (모노만)
    pub fn calc48(&mut self, mem: &Opl4Mem) -> i32 {
        self.calc48_stereo(mem).0
    }
}

impl crate::state::Field for Opl3Op {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; phase, eg_rout, eg_state, key, out, prout, am, vib, egt, ksr, mult, ksl, tl, ar, dr, sl, rr, ws);
        v.leave();
    }
}

impl crate::state::Field for Opl3Ch {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; fnum, block, kon, fb, cnt, outl, outr);
        v.leave();
    }
}

impl crate::state::Field for Opl4PcmCache {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; step, total_level, pan_l, pan_r, eg_sustain, eg_rate, lfo_step, am_depth, pm_depth, oct, fnum);
        v.leave();
    }
}

impl crate::state::Field for Opl4Pch {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; baseaddr, endpos, looppos, curpos, lfo_counter, total_level, env_att, eg_state, format, key_state, lfo_active, pitch_set, cache);
        v.leave();
    }
}

impl crate::state::Field for Opl4 {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; fmreg);
        crate::state::each(&mut self.op, v, "op");
        crate::state::each(&mut self.ch, v, "ch");
        crate::st_fields!(v, self; addr, lbank, eg_cnt, timer, noise, trem_pos, vib_pos, status, status2, new2_sig, t1_cnt, t2_cnt, rm_hh_bit2, rm_hh_bit3, rm_hh_bit7, rm_tc_bit3, rm_tc_bit5, wreg, waddr, memaddr);
        crate::state::each(&mut self.pch, v, "pch");
        crate::st_fields!(v, self; pcm_modified, pcm_prepare, pcm_env, fm_acc, pcm_acc, fm_last, pcm_last, fm_prev, pcm_prev, fm_last_l, fm_prev_l, pcm_last_l, pcm_prev_l);
        v.leave();
    }
}


// made in Kim.T.W. 수정일 : 2026-12-25
//! Y8950 (MSX-AUDIO) — emu8950 v1.1.4 + emuadpcm 이식 (FM 9채널/리듬, 타이머 2개, ADPCM 와 ADPCM RAM/ROM 256 KiB 씩).
//!
//! 원본: <https://github.com/digital-sound-antiques/emu8950> (Copyright (c) 2014 Mitsutaka Okazaki, MIT 라이선스 —
//! `rust/crates/msx-audio/LICENSE-emu8950`). 9.0.23 은 `OPL_new(3579545, 3579545 / 72)` 로만 쓰므로 출력 속도 변환기는
//! 옮기지 않았다(표본 속도 = 클록 / 72 = 49715 Hz 일 때만 지원). 스테레오·패닝·타이머 콜백·칩 종류 바꾸기(Y8950 고정)·파형 선택
//! (YM3812 전용 레지스터 0xE0..)는 이 앱이 쓰지 않아 옮기지 않았다. 표·계산은 원본과 비트 단위로 같다 —
//! `testdata/opl_ref_expected.txt`(C 원본으로 만든 표본·상태·메모리 해시)와 비교하는 시험이 있다.
//!
//! 메모리: ADPCM RAM·ROM 각 256 KiB 를 칩 안에 고정 배열로 둔다(합 512 KiB). `Opl::new()` 는 `const fn` 이라
//! `static` 초기값으로 쓸 수 있다(스택에 큰 값을 만들지 않으려면 그렇게 쓴다). `reset()` 은 원본처럼 메모리를 지우지 않는다.
//!
//! 본체 VGM 재생기(§8-23 V3)용으로 덧붙였던 칩 종류 바꾸기(`set_chip_type`·YM3812 파형 선택)와 속도 변환기(`configure`)는 2026-11-28 마스터님 결정으로
//! 본체 VGM 재생기를 빼면서 함께 뺐다(MSX 본체 경로는 늘 Y8950·변환기 없음). 파형 표·`ws`·`wave_table` 은 상태 파일 배치(9.0.23 과 같음) 때문에 남겨 두고 늘 0 이다.

/// 원본 `exp_table[x] = round((exp2(x / 256) - 1) * 1024)`
const EXP_TABLE: [u16; 256] = [
    0, 3, 6, 8, 11, 14, 17, 20, 22, 25, 28, 31, 34, 37, 40, 42,
    45, 48, 51, 54, 57, 60, 63, 66, 69, 72, 75, 78, 81, 84, 87, 90,
    93, 96, 99, 102, 105, 108, 111, 114, 117, 120, 123, 126, 130, 133, 136, 139,
    142, 145, 148, 152, 155, 158, 161, 164, 168, 171, 174, 177, 181, 184, 187, 190,
    194, 197, 200, 204, 207, 210, 214, 217, 220, 224, 227, 231, 234, 237, 241, 244,
    248, 251, 255, 258, 262, 265, 268, 272, 276, 279, 283, 286, 290, 293, 297, 300,
    304, 308, 311, 315, 318, 322, 326, 329, 333, 337, 340, 344, 348, 352, 355, 359,
    363, 367, 370, 374, 378, 382, 385, 389, 393, 397, 401, 405, 409, 412, 416, 420,
    424, 428, 432, 436, 440, 444, 448, 452, 456, 460, 464, 468, 472, 476, 480, 484,
    488, 492, 496, 501, 505, 509, 513, 517, 521, 526, 530, 534, 538, 542, 547, 551,
    555, 560, 564, 568, 572, 577, 581, 585, 590, 594, 599, 603, 607, 612, 616, 621,
    625, 630, 634, 639, 643, 648, 652, 657, 661, 666, 670, 675, 680, 684, 689, 693,
    698, 703, 708, 712, 717, 722, 726, 731, 736, 741, 745, 750, 755, 760, 765, 770,
    774, 779, 784, 789, 794, 799, 804, 809, 814, 819, 824, 829, 834, 839, 844, 849,
    854, 859, 864, 869, 874, 880, 885, 890, 895, 900, 906, 911, 916, 921, 927, 932,
    937, 942, 948, 953, 959, 964, 969, 975, 980, 986, 991, 996, 1002, 1007, 1013, 1018,
];

/// 원본 `logsin_table[x] = round(-log2(sin((x + 0.5) * PI / 2048)) * 256)`
const LOGSIN_TABLE: [u16; 256] = [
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

/// 진폭 LFO 표 (한 칸 64 주기)
const AM_TABLE: [u8; 210] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3,
    4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5,
    6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 7, 7,
    8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9,
    10, 10, 10, 10, 10, 10, 10, 10, 11, 11, 11, 11, 11, 11, 11, 11,
    12, 12, 12, 12, 12, 12, 12, 12, 13, 13, 13, 12, 12, 12, 12, 12,
    12, 12, 12, 11, 11, 11, 11, 11, 11, 11, 11, 10, 10, 10, 10, 10,
    10, 10, 10, 9, 9, 9, 9, 9, 9, 9, 9, 8, 8, 8, 8, 8,
    8, 8, 8, 7, 7, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6,
    6, 6, 6, 5, 5, 5, 5, 5, 5, 5, 5, 4, 4, 4, 4, 4,
    4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2,
    2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0,
    0, 0,
];
const PG_BITS: u32 = 10;
const PG_WIDTH: usize = 1 << PG_BITS;
const DP_BITS: u32 = 20;
const DP_WIDTH: u32 = 1 << DP_BITS;
const DP_BASE_BITS: u32 = DP_BITS - PG_BITS;
const EG_BITS: u32 = 9;
const EG_MUTE: i32 = (1 << EG_BITS) - 1;
const EG_MAX: i32 = 0x1f0;
const EG_STEP: f64 = 0.1875;
const PM_PG_BITS: u32 = 3;
const PM_DP_BITS: u32 = 22;
const PM_DP_WIDTH: u32 = 1 << PM_DP_BITS;

/// 파형표 4종 (0: 사인, 1: 반파, 2: 절대값, 3: 사분파)
const fn make_wave_tables() -> [[u16; PG_WIDTH]; 4] {
    let mut m = [[0u16; PG_WIDTH]; 4];
    let mut x = 0;
    while x < PG_WIDTH {
        m[0][x] = if x < PG_WIDTH / 4 {
            LOGSIN_TABLE[x]
        } else if x < PG_WIDTH / 2 {
            LOGSIN_TABLE[PG_WIDTH / 2 - x - 1]
        } else {
            0x8000 | m[0][PG_WIDTH - x - 1]
        };
        x += 1;
    }
    x = 0;
    while x < PG_WIDTH {
        m[1][x] = if x < PG_WIDTH / 2 { m[0][x] } else { 0xfff };
        m[2][x] = if x < PG_WIDTH / 2 { m[0][x] } else { m[0][x - PG_WIDTH / 2] };
        m[3][x] = if x < PG_WIDTH / 4 {
            m[0][x]
        } else if x < PG_WIDTH / 2 {
            0xfff
        } else if x < PG_WIDTH * 3 / 4 {
            m[0][x - PG_WIDTH / 2]
        } else {
            0xfff
        };
        x += 1;
    }
    m
}

static WAVE_TABLE_MAP: [[u16; PG_WIDTH]; 4] = make_wave_tables();

/// 피치 변조 표 (fnum 위 3비트 × LFO 위상)
const PM_TABLE: [[i8; 8]; 8] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 1, 0, 0, 0, -1, 0],
    [0, 1, 2, 1, 0, -1, -2, -1],
    [0, 1, 3, 1, 0, -1, -3, -1],
    [0, 2, 4, 2, 0, -2, -4, -2],
    [0, 2, 5, 2, 0, -2, -5, -2],
    [0, 3, 6, 3, 0, -3, -6, -3],
    [0, 3, 7, 3, 0, -3, -7, -3],
];

const EG_STEP_TABLES: [[u8; 8]; 4] = [[0, 1, 0, 1, 0, 1, 0, 1], [0, 1, 0, 1, 1, 1, 0, 1], [0, 1, 1, 1, 0, 1, 1, 1], [0, 1, 1, 1, 1, 1, 1, 1]];
const EG_STEP_TABLES_FAST: [[u8; 8]; 4] = [[1, 1, 1, 1, 1, 1, 1, 1], [1, 1, 1, 2, 1, 1, 1, 2], [1, 2, 1, 2, 1, 2, 1, 2], [1, 2, 2, 2, 1, 2, 2, 2]];

const ML_TABLE: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];

/// 원본 `kl_table[x] = dB2(...)` (= dB * 2, 모두 배정밀도로 정확히 표현됨)
const KL_TABLE: [f64; 16] = [0.0, 18.0, 24.0, 27.75, 30.0, 32.25, 33.75, 35.25, 36.0, 37.5, 38.25, 39.0, 39.75, 40.5, 41.25, 42.0];

/// 원본 `tll_table[(block << 4) | fnum 위 4비트][TL][KL]` (부동소수 계산 순서 그대로)
fn tll_lookup(idx: u16, tl: u8, kl: u8) -> u32 {
    let fnum = usize::from(idx & 15);
    let block = i32::from(idx >> 4);
    let tl2eg = u32::from(tl) << 2;
    if kl == 0 {
        return tl2eg;
    }
    let kx = i32::from(((kl & 1) << 1) | ((kl >> 1) & 1));
    let tmp = (KL_TABLE[fnum] - (3.000 * 2.0) * f64::from(7 - block)) as i32;
    if tmp <= 0 { tl2eg } else { (f64::from(tmp >> (3 - kx)) / EG_STEP) as u32 + tl2eg }
}

/// 원본 `rks_table[notesel][blk_fnum >> 8][KR]`
fn rks_lookup(notesel: u8, idx: u16, kr: u8) -> u8 {
    let blk = i32::from(idx >> 2);
    let fnum9 = i32::from((idx >> 1) & 1);
    let fnum8 = i32::from(idx & 1);
    let v = if kr == 0 {
        blk >> 1
    } else if notesel == 0 {
        (blk << 1) + fnum9
    } else {
        (blk << 1) + (fnum9 & fnum8)
    };
    v as u8
}

const ATTACK: u8 = 0;
const DECAY: u8 = 1;
const SUSTAIN: u8 = 2;
const RELEASE: u8 = 3;

const UPDATE_WS: u32 = 1;
const UPDATE_TLL: u32 = 2;
const UPDATE_RKS: u32 = 4;
const UPDATE_EG: u32 = 8;
const UPDATE_ALL: u32 = 255;

const SLOT_BD1: usize = 12;
const SLOT_HH: usize = 14;
const SLOT_SD: usize = 15;
const SLOT_TOM: usize = 16;
const SLOT_CYM: usize = 17;

/// 마스크 비트 (`OPL_MASK_*`; 채널 0..8 은 `1 << ch`)
pub const MASK_HH: u32 = 1 << 9;
pub const MASK_CYM: u32 = 1 << 10;
pub const MASK_TOM: u32 = 1 << 11;
pub const MASK_SD: u32 = 1 << 12;
pub const MASK_BD: u32 = 1 << 13;
pub const MASK_ADPCM: u32 = 1 << 14;

/// 레지스터 → 슬롯 번호 (-1 = 없음)
const STBL: [i32; 32] = [0, 2, 4, 1, 3, 5, -1, -1, 6, 8, 10, 7, 9, 11, -1, -1, 12, 14, 16, 13, 15, 17, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1];

#[derive(Debug, Clone, Copy)]
struct Patch {
    tl: u8,
    fb: u8,
    eg: u8,
    ml: u8,
    ar: u8,
    dr: u8,
    sl: u8,
    rr: u8,
    kr: u8,
    kl: u8,
    am: u8,
    pm: u8,
    ws: u8,
}

const PATCH_ZERO: Patch = Patch { tl: 0, fb: 0, eg: 0, ml: 0, ar: 0, dr: 0, sl: 0, rr: 0, kr: 0, kl: 0, am: 0, pm: 0, ws: 0 };

#[derive(Debug, Clone, Copy)]
struct Slot {
    typ: u8,
    patch: Patch,
    output: [i32; 2],
    wave_table: u8,
    pg_phase: u32,
    pg_out: u32,
    pg_keep: u8,
    blk_fnum: u16,
    fnum: u16,
    blk: u8,
    eg_state: u8,
    tll: u16,
    rks: u8,
    eg_rate_h: u8,
    eg_rate_l: u8,
    eg_shift: u32,
    eg_out: i16,
    update_requests: u32,
}

impl Slot {
    const fn zero() -> Self {
        Self {
            typ: 0,
            patch: PATCH_ZERO,
            output: [0, 0],
            wave_table: 0,
            pg_phase: 0,
            pg_out: 0,
            pg_keep: 0,
            blk_fnum: 0,
            fnum: 0,
            blk: 0,
            eg_state: 0,
            tll: 0,
            rks: 0,
            eg_rate_h: 0,
            eg_rate_l: 0,
            eg_shift: 0,
            eg_out: 0,
            update_requests: 0,
        }
    }

    /// 원본 `reset_slot` (eg_rate_h/l·update_requests 는 원본도 지우지 않는다)
    const fn reset(&mut self, number: u8) {
        self.patch = PATCH_ZERO;
        self.typ = number % 2;
        self.pg_keep = 0;
        self.wave_table = 0;
        self.pg_phase = 0;
        self.output = [0, 0];
        self.eg_state = RELEASE;
        self.eg_shift = 0;
        self.rks = 0;
        self.tll = 0;
        self.blk_fnum = 0;
        self.blk = 0;
        self.fnum = 0;
        self.pg_out = 0;
        self.eg_out = EG_MUTE as i16;
    }

    fn request_update(&mut self, flag: u32) {
        self.update_requests |= flag;
    }

    fn get_parameter_rate(&self) -> i32 {
        match self.eg_state {
            ATTACK => i32::from(self.patch.ar),
            DECAY => i32::from(self.patch.dr),
            SUSTAIN => {
                if self.patch.eg != 0 {
                    0
                } else {
                    i32::from(self.patch.rr)
                }
            }
            RELEASE => i32::from(self.patch.rr),
            _ => 0,
        }
    }

    fn commit_update(&mut self, notesel: u8) {
        if self.update_requests & UPDATE_WS != 0 {
            self.wave_table = self.patch.ws & 3;
        }
        if self.update_requests & UPDATE_TLL != 0 {
            self.tll = tll_lookup(self.blk_fnum >> 6, self.patch.tl, self.patch.kl) as u16;
        }
        if self.update_requests & UPDATE_RKS != 0 {
            self.rks = rks_lookup(notesel, self.blk_fnum >> 8, self.patch.kr);
        }
        if self.update_requests & (UPDATE_RKS | UPDATE_EG) != 0 {
            let p_rate = self.get_parameter_rate();
            if p_rate == 0 {
                self.eg_shift = 0;
                self.eg_rate_h = 0;
                self.eg_rate_l = 0;
            } else {
                self.eg_rate_h = (p_rate + i32::from(self.rks >> 2)).min(15) as u8;
                self.eg_rate_l = self.rks & 3;
                let h = u32::from(self.eg_rate_h);
                if self.eg_state == ATTACK {
                    self.eg_shift = if 0 < h && h < 12 { 12 - h } else { 0 };
                } else {
                    self.eg_shift = 12u32.saturating_sub(h);
                }
            }
        }
        self.update_requests = 0;
    }

    fn lookup_attack_step(&self, counter: u32) -> u8 {
        let index = ((counter >> self.eg_shift) & 7) as usize;
        let l = usize::from(self.eg_rate_l);
        match self.eg_rate_h {
            13 => EG_STEP_TABLES_FAST[l][index],
            14 => EG_STEP_TABLES_FAST[l][index] << 1,
            0 | 15 => 0,
            _ => EG_STEP_TABLES[l][index],
        }
    }

    fn lookup_decay_step(&self, counter: u32) -> u8 {
        let index = ((counter >> self.eg_shift) & 7) as usize;
        let l = usize::from(self.eg_rate_l);
        match self.eg_rate_h {
            0 => 0,
            13 => EG_STEP_TABLES_FAST[l][index],
            14 => EG_STEP_TABLES_FAST[l][index] << 1,
            15 => 4,
            _ => EG_STEP_TABLES[l][index],
        }
    }

    /// `eg_counter` 는 원본처럼 16비트로 잘려 들어온다.
    fn calc_envelope(&mut self, eg_counter: u16, test: u8) {
        let mask = ((1u32 << self.eg_shift) - 1) as u16;
        let ctr = u32::from(eg_counter);
        if self.eg_state == ATTACK {
            if 0 < self.eg_out && self.eg_rate_h > 0 && (eg_counter & mask) == 0 {
                let s = i32::from(self.lookup_attack_step(ctr));
                let e = i32::from(self.eg_out);
                self.eg_out = (e + ((!e * s) >> 3)) as i16;
            }
        } else if self.eg_rate_h > 0 && (eg_counter & mask) == 0 {
            self.eg_out = (EG_MUTE.min(i32::from(self.eg_out) + i32::from(self.lookup_decay_step(ctr)))) as i16;
        }

        match self.eg_state {
            ATTACK => {
                if self.eg_out == 0 {
                    self.eg_state = DECAY;
                    self.request_update(UPDATE_EG);
                }
            }
            DECAY if self.patch.sl != 15 && (self.eg_out >> 4) == i16::from(self.patch.sl) => {
                self.eg_state = SUSTAIN;
                self.request_update(UPDATE_EG);
            }
            _ => {}
        }

        if test != 0 {
            self.eg_out = 0;
        }
    }

    fn calc_phase(&mut self, pm_phase: u32, pm_mode: u8, reset: u8) {
        let mut pm: i8 = 0;
        if self.patch.pm != 0 {
            pm = PM_TABLE[usize::from((self.fnum >> 7) & 7)][(pm_phase >> (PM_DP_BITS - PM_PG_BITS)) as usize];
            pm >>= if pm_mode != 0 { 0 } else { 1 };
        }
        if reset != 0 {
            self.pg_phase = 0;
        }
        let base = (i32::from(self.fnum & 0x3ff) + i32::from(pm)) as u32;
        self.pg_phase = self.pg_phase.wrapping_add((base.wrapping_mul(ML_TABLE[usize::from(self.patch.ml)]) << self.blk) >> 1);
        self.pg_phase &= DP_WIDTH - 1;
        self.pg_out = self.pg_phase >> DP_BASE_BITS;
    }

    fn linear_out(&self, h: u16, am: i16) -> i16 {
        if i32::from(self.eg_out) >= EG_MAX {
            return 0;
        }
        let att = (EG_MUTE.min(i32::from(self.eg_out) + i32::from(self.tll) + i32::from(am)) << 3) as u16;
        lookup_exp_table(h.wrapping_add(att))
    }
}

/// 입력 0..8191, 출력 -4095..4095
fn lookup_exp_table(i: u16) -> i16 {
    let t = (EXP_TABLE[usize::from((i & 0xff) ^ 0xff)] + 1024) as i16;
    let res = i32::from(t) >> ((i & 0x7f00) >> 8);
    (if i & 0x8000 != 0 { !res } else { res } << 1) as i16
}

// ---------------------------------------------------------------- ADPCM (emuadpcm.c)

const DMAX: u32 = 0x5FFF;
const DMIN: u32 = 0x7F;
const DDEF: u32 = 0x7F;

const R07_RESET: u32 = 1;
const R07_SP_OFF: u8 = 8;
const R07_REPEAT: u8 = 16;
const R07_MEMORY_DATA: u8 = 32;
const R07_REC: u8 = 64;
const R07_START: u32 = 128;
const R08_ROM: u8 = 1;
const R08_64K: u8 = 2;

const STATUS_PCM_BSY: u8 = 1;
const STATUS_BUF_RDY: u8 = 8;
const STATUS_EOS: u8 = 16;

/// ADPCM RAM·ROM 크기 (각 256 KiB)
pub const ADPCM_RAM_SIZE: usize = 256 * 1024;
pub const ADPCM_ROM_SIZE: usize = 256 * 1024;

const DELTA_ADDR_MAX: u32 = 1 << 16;
const DELTA_ADDR_MASK: u32 = DELTA_ADDR_MAX - 1;

const ADPCM_F: [u32; 8] = [57, 57, 57, 57, 77, 102, 128, 153];

#[derive(Debug)]
struct Adpcm {
    reg: [u8; 0x20],
    ram: [u8; ADPCM_RAM_SIZE],
    rom: [u8; ADPCM_ROM_SIZE],
    /// 원본 `wave` 포인터: false = RAM, true = ROM
    wave_rom: bool,
    status: u8,
    start_addr: u32,
    stop_addr: u32,
    play_addr: u32,
    delta_addr: u32,
    delta_n: u32,
    play_addr_mask: u32,
    play_start: u8,
    output: [i32; 2],
    lev_prev: i32,
    lev_next: i32,
    diff: u32,
    /// Y8960 방식 (상태에는 안 적음 — 가진 쪽이 [`Opl::set_y8960`] 로 정함. 아래 둘은 이것이 켜진 칩만 상태에 적음)
    y8: bool,
    /// Y8960: 메모리 읽기 모드의 남은 빈 읽기 수
    y8_dummy: u8,
    /// Y8960: CPU 직접 재생에서 값을 더 받을 수 있는가 (BUF_RDY)
    y8_rdy: bool,
}

impl Adpcm {
    const fn new() -> Self {
        let mut a = Self {
            reg: [0; 0x20],
            ram: [0; ADPCM_RAM_SIZE],
            rom: [0; ADPCM_ROM_SIZE],
            wave_rom: false,
            status: 0,
            start_addr: 0,
            stop_addr: 0,
            play_addr: 0,
            delta_addr: 0,
            delta_n: 0,
            play_addr_mask: 0,
            play_start: 0,
            output: [0, 0],
            lev_prev: 0,
            lev_next: 0,
            diff: 0,
            y8: false,
            y8_dummy: 0,
            y8_rdy: true,
        };
        a.reset();
        a
    }

    /// 메모리(RAM·ROM)와 `diff` 는 원본도 지우지 않는다.
    const fn reset(&mut self) {
        self.reg = [0; 0x20];
        self.play_start = 0;
        self.status = 0;
        self.play_addr = 0;
        self.start_addr = 0;
        self.stop_addr = 0;
        self.delta_addr = 0;
        self.delta_n = 0;
        self.wave_rom = false;
        self.play_addr_mask = if self.reg[0x08] & R08_64K != 0 { (1 << 17) - 1 } else { (1 << 19) - 1 };
        self.output = [0, 0];
        self.lev_prev = 0;
        self.lev_next = 0;
        self.y8_dummy = 0;
        self.y8_rdy = true;
        if self.y8 {
            self.reg[0x12] = 0xFF;
        }
    }

    /// Y8960: CPU 가 값을 주는 재생 (START 이면서 MEMD = 0)
    fn y8_direct(&self) -> bool {
        self.y8 && self.reg[0x07] & R07_MEMORY_DATA == 0
    }

    /// Y8960: 쉬는 중이거나 메모리 옮기기라 BUF_RDY 가 1 로 남는 모드 (재생·녹음·CPU 직접 재생이 아님)
    fn y8_rdy_hold(&self) -> bool {
        let r = self.reg[0x07];
        r & R07_START as u8 == 0 && (r & R07_REC == 0 || r & R07_MEMORY_DATA != 0)
    }

    /// Y8960: 04h 쓰기(IRQ RESET 아님) — 비트 4·3 이 1 이면 EOS·BUF_RDY 깃발도 지움. 쉬는·옮기기 모드의 BUF_RDY 는 다시 1
    fn y8_flag_control(&mut self, data: u8) {
        if data & STATUS_EOS != 0 {
            self.status &= !STATUS_EOS;
        }
        if data & STATUS_BUF_RDY != 0 {
            self.y8_rdy = self.y8_rdy_hold();
        } else if self.y8_rdy_hold() {
            self.y8_rdy = true;
        }
    }

    fn wave(&self, i: u32) -> u8 {
        if self.y8 && self.wave_rom {
            return 0; // Y8960 의 ROM 지정: 읽으면 0
        }
        if self.wave_rom { self.rom[i as usize] } else { self.ram[i as usize] }
    }

    fn update_stage(&mut self) -> bool {
        self.delta_addr = self.delta_addr.wrapping_add(self.delta_n);
        if self.delta_addr & DELTA_ADDR_MAX != 0 {
            self.delta_addr &= DELTA_ADDR_MASK;
            self.play_addr = self.play_addr.wrapping_add(1) & self.play_addr_mask;
            if self.y8_direct() {
                // 메모리를 안 읽고 끝 검사도 없음: 위 4비트를 풀 때 바이트 하나를 다 받은 것
                if self.play_addr & 1 == 0 {
                    self.y8_rdy = true;
                }
                return true;
            }
            if self.play_addr == (self.stop_addr & self.play_addr_mask) {
                if self.reg[0x07] & R07_REPEAT != 0 {
                    self.play_addr = self.start_addr & self.play_addr_mask;
                    if self.y8 {
                        self.status |= STATUS_EOS; // Y8960: 되풀이도 한 바퀴 끝마다
                    }
                } else {
                    self.play_start = 0;
                    self.status &= !STATUS_PCM_BSY;
                    self.status |= STATUS_EOS;
                    if self.y8 {
                        self.reg[0x07] = 0; // Y8960: 되풀이 없는 재생이 끝나면 제어 1 이 저절로 지워짐
                    }
                }
            } else {
                self.reg[0x0F] = self.wave(self.play_addr >> 1);
            }
            return true;
        }
        false
    }

    fn update_output(&mut self, val: u32) {
        self.output[1] = self.output[0];
        let d = self.diff.wrapping_mul((val & 7) * 2 + 1) >> 3;
        if val & 8 != 0 {
            self.output[0] = (self.output[0] as u32).wrapping_sub(d) as i32;
        } else {
            self.output[0] = (self.output[0] as u32).wrapping_add(d) as i32;
        }
        self.output[0] = self.output[0].clamp(-32768, 32767);
        self.diff = (self.diff.wrapping_mul(ADPCM_F[(val & 7) as usize]) >> 6).clamp(DMIN, DMAX);
    }

    fn calc_inner(&mut self) -> u32 {
        if self.play_start == 0 {
            return 0;
        }
        if self.update_stage() {
            let val = if self.play_addr & 1 != 0 { u32::from(self.reg[0x0F] & 0x0F) } else { u32::from(self.reg[0x0F] >> 4) };
            self.update_output(val);
            self.lev_prev = self.lev_next;
            self.lev_next = (self.output[0] + self.output[1]) / 2;
        }
        let lv = self.lev_prev + ((i64::from(self.lev_next - self.lev_prev) * i64::from(self.delta_addr)) >> 16) as i32;
        ((lv * i32::from(self.reg[0x12])) >> 12) as u32
    }

    fn calc(&mut self) -> i16 {
        if self.reg[0x07] & R07_SP_OFF != 0 {
            return 0;
        }
        self.calc_inner() as i16
    }

    fn decode_start_address(mode: u8, l: u8, h: u8) -> u32 {
        let v = (u32::from(h) << 8) | u32::from(l);
        if mode == 0 { v << 2 } else { v << 5 }
    }

    fn decode_stop_address(mode: u8, l: u8, h: u8) -> u32 {
        let v = (u32::from(h) << 8) | u32::from(l);
        if mode == 0 { (v << 2) | 3 } else { (v << 5) | 31 }
    }

    fn write_reg(&mut self, adr: u32, data: u32) {
        let adr = adr & 0x1f;
        let data = data & 0xff;
        let d8 = data as u8;
        match adr {
            0x05 | 0x06 | 0x0D | 0x0E | 0x15..=0x1A if self.y8 => {} // Y8960 에 없는 레지스터
            0x07 => {
                if data & R07_RESET != 0 {
                    self.play_start = 0;
                    if self.y8 {
                        self.status &= !(STATUS_PCM_BSY | STATUS_EOS);
                        self.y8_rdy = true;
                        // START·REC·MEMD·REPT·SPOFF 를 모두 지움
                        self.reg[0x07] = 0;
                        self.y8_dummy = 0;
                        self.play_addr = 0;
                    }
                    return;
                }
                if self.y8 {
                    // 메모리 읽기·쓰기는 제어 1 을 쓸 때마다 시작 주소부터
                    self.y8_rdy = true;
                    if data & R07_START == 0 {
                        self.play_start = 0;
                        self.status &= !STATUS_PCM_BSY;
                        if d8 & R07_MEMORY_DATA != 0 {
                            self.play_addr = self.start_addr & self.play_addr_mask;
                            self.y8_dummy = 2;
                        }
                    }
                }
                if data & R07_START != 0 {
                    self.play_start = 1;
                    self.play_addr = self.start_addr & self.play_addr_mask;
                    self.delta_addr = 0;
                    self.output = [0, 0];
                    self.lev_prev = 0;
                    self.lev_next = 0;
                    self.diff = DDEF;
                    self.status |= STATUS_PCM_BSY;
                }
                self.reg[0x07] = d8;
            }
            0x08 => {
                self.reg[0x08] = d8;
                self.wave_rom = self.reg[0x08] & R08_ROM != 0;
                self.play_addr_mask = if self.reg[0x08] & R08_64K != 0 { (1 << 17) - 1 } else { (1 << 19) - 1 };
            }
            0x09 | 0x0A => {
                self.reg[adr as usize] = d8;
                let mode = if self.y8 { 0 } else { self.reg[0x08] & 3 }; // Y8960 은 늘 4 바이트 단위
                self.start_addr = Self::decode_start_address(mode, self.reg[0x09], self.reg[0x0A]) << 1;
            }
            0x0B | 0x0C => {
                self.reg[adr as usize] = d8;
                let mode = if self.y8 { 0 } else { self.reg[0x08] & 3 };
                self.stop_addr = Self::decode_stop_address(mode, self.reg[0x0B], self.reg[0x0C]) << 1;
            }
            0x0D | 0x0E => self.reg[adr as usize] = d8,
            0x0F => {
                self.reg[0x0F] = d8;
                if self.y8 {
                    if self.play_start != 0 && self.y8_direct() {
                        self.y8_rdy = false; // CPU 직접 재생: 다 풀 때까지 바쁨
                    } else if self.reg[0x07] & (R07_REC | R07_MEMORY_DATA) == R07_REC | R07_MEMORY_DATA {
                        self.y8_write(d8);
                    }
                    return;
                }
                if (self.reg[0x07] & R07_REC) != 0 && (self.reg[0x07] & R07_MEMORY_DATA) != 0 {
                    let i = (self.play_addr >> 1) as usize;
                    if self.wave_rom {
                        self.rom[i] = d8;
                    } else {
                        self.ram[i] = d8;
                    }
                    self.play_addr = self.play_addr.wrapping_add(2) & self.play_addr_mask;
                }
            }
            0x10 | 0x11 => {
                self.reg[adr as usize] = d8;
                self.delta_n = (u32::from(self.reg[0x11]) << 8) | u32::from(self.reg[0x10]);
            }
            0x12 => self.reg[0x12] = d8,
            _ => {}
        }
    }

    fn status(&self) -> u8 {
        if self.y8 && !self.y8_rdy {
            return self.status;
        }
        self.status | STATUS_BUF_RDY
    }

    /// Y8960 메모리 쓰기 모드: 정지 주소의 마지막 바이트까지 쓰면 EOS 를 세우고 시작 주소로 돌아감
    fn y8_write(&mut self, v: u8) {
        let mask = self.play_addr_mask;
        let end = (self.stop_addr & mask) >> 1; // 마지막 바이트 (포함)
        let i = (self.play_addr & mask) >> 1;
        if i > end {
            return;
        }
        if !self.wave_rom {
            self.ram[i as usize] = v;
        }
        if i == end {
            self.status |= STATUS_EOS;
            self.play_addr = self.start_addr & mask;
        } else {
            self.play_addr = self.play_addr.wrapping_add(2) & mask;
        }
    }

    /// Y8960 메모리 읽기 모드의 0Fh 읽기. 읽기 모드가 아니면 `None`
    fn y8_read(&mut self) -> Option<u8> {
        if !self.y8 || self.reg[0x07] & (R07_START as u8 | R07_REC | R07_MEMORY_DATA) != R07_MEMORY_DATA {
            return None;
        }
        if self.y8_dummy > 0 {
            self.y8_dummy -= 1;
            return Some(self.reg[0x0F]);
        }
        let mask = self.play_addr_mask;
        let i = (self.play_addr & mask) >> 1;
        if i > (self.stop_addr & mask) >> 1 {
            self.status |= STATUS_EOS;
            return Some(0);
        }
        let v = self.wave(i);
        self.play_addr += 2;
        Some(v)
    }
}

// ---------------------------------------------------------------- 칩 본체

/// Y8950 (MSX-AUDIO). `calc` 는 clk/72 Hz 로 한 표본씩 돌려준다.
///
/// 기계가 다룰 것: 포트 0xC0/0xC1 쓰기 → `write_io(port & 1, v)`, 읽기 → 0xC0 은 `status() | 0x06`, 0xC1 은 `read_io()`.
/// 타이머·상태·ADPCM 은 모두 `calc()` 호출 횟수(표본 수)로 진행하므로 읽기·쓰기 전에 현재 시각까지 `calc()` 를 불러 둔다.
/// IRQ 선 = `status() & 0x80`. 타이머 콜백은 없다(원본도 이 앱에서 NULL).
#[derive(Debug)]
pub struct Opl {
    clk: u32,
    rate: u32,
    adr: u8,
    csm_mode: u8,
    csm_key_count: u8,
    notesel: u8,
    inp_step: u32,
    out_step: u32,
    out_time: u32,
    reg: [u8; 0x100],
    test_flag: u8,
    slot_key_status: u32,
    rhythm_mode: u8,
    eg_counter: u32,
    pm_phase: u32,
    pm_dphase: u32,
    am_phase: i32,
    lfo_am: u8,
    noise: u32,
    short_noise: u8,
    slot: [Slot; 18],
    ch_alg: [u8; 9],
    mask: u32,
    am_mode: u8,
    pm_mode: u8,
    /// Y8960 의 OPL2: 파형 고르기(01h 비트 5·E0h~F5h)가 있고 ADPCM 이 Y8960 방식. 보통 MSX-AUDIO(Y8950)는 false. 상태에는 안 적음
    y8960: bool,
    /// 0..8: 톤, 9: BD, 10: HH, 11: SD, 12: TOM, 13: CYM, 14: ADPCM
    ch_out: [i16; 15],
    /// 줄(출력 15개)마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub lines: crate::lines::Lines<15>,
    mix_out: i16,
    timer1_counter: u32,
    timer2_counter: u32,
    status: u8,
    adpcm: Adpcm,
}

impl Default for Opl {
    fn default() -> Self {
        Self::new(crate::MSX_CLOCK_HZ_U32, crate::MSX_CLOCK_HZ_U32 / 72)
    }
}

impl Opl {
    /// `OPL_new(clk, rate)`. 이 앱은 `rate == clk / 72` 로만 부른다(속도 변환기 없음).
    pub const fn new(clk: u32, rate: u32) -> Self {
        let mut o = Self {
            clk,
            rate,
            adr: 0,
            csm_mode: 0,
            csm_key_count: 0,
            notesel: 0,
            inp_step: 0,
            out_step: 0,
            out_time: 0,
            reg: [0; 0x100],
            test_flag: 0,
            slot_key_status: 0,
            rhythm_mode: 0,
            eg_counter: 0,
            pm_phase: 0,
            pm_dphase: 0,
            am_phase: 0,
            lfo_am: 0,
            noise: 0,
            short_noise: 0,
            slot: [Slot::zero(); 18],
            ch_alg: [0; 9],
            mask: 0,
            am_mode: 0,
            pm_mode: 0,
            y8960: false,
            ch_out: [0; 15],
            lines: crate::lines::Lines::new(),
            mix_out: 0,
            timer1_counter: 0,
            timer2_counter: 0,
            status: 0,
            adpcm: Adpcm::new(),
        };
        o.reset();
        o
    }

    /// `OPL_reset` — ADPCM 메모리는 지우지 않는다(원본과 같음).
    pub const fn reset(&mut self) {
        self.adr = 0;
        self.csm_mode = 0;
        self.csm_key_count = 0;
        self.notesel = 0;
        self.status = 0;
        self.timer1_counter = 0;
        self.timer2_counter = 0;
        self.pm_phase = 0;
        self.am_phase = 0;
        self.noise = 1;
        self.mask = 0;
        self.lines.clear();
        self.rhythm_mode = 0;
        self.slot_key_status = 0;
        self.eg_counter = 0;

        self.out_time = 0;
        self.out_step = (self.clk / 72) << 8;
        self.inp_step = self.rate << 8;

        let mut i = 0;
        while i < 18 {
            self.slot[i].reset(i as u8);
            i += 1;
        }
        self.ch_alg = [0; 9];
        self.reg = [0; 0x100];
        self.reg[0x04] = 0x18; // MASK_EOS | MASK_BUF_RDY
        self.pm_dphase = PM_DP_WIDTH / (1024 * 8);
        self.ch_out = [0; 15];
        self.adpcm.reset();
    }

    /// Y8960 방식으로 (파형 고르기 + ADPCM 차이). 바꾼 뒤 [`Opl::reset`] 을 부를 것
    pub fn set_y8960(&mut self, on: bool) {
        self.y8960 = on;
        self.adpcm.y8 = on;
    }

    /// 마지막 표본의 채널별 값 (0~8 선율, 9 BD, 10 HH, 11 SD, 12 TOM, 13 CYM, 14 ADPCM) — 채널마다 좌우를 두는 Y8960 이 씀
    pub fn ch_out(&self) -> &[i16; 15] {
        &self.ch_out
    }

    /// `OPL_readIO` + Y8960 의 ADPCM 메모리 읽기 (읽으면 주소가 넘어감)
    pub fn read_data(&mut self) -> u8 {
        if self.adr == 0x0F
            && let Some(v) = self.adpcm.y8_read()
        {
            return v;
        }
        self.read_io()
    }

    /// ADPCM 이 재생 중인가 (PCM_BSY)
    pub fn adpcm_playing(&self) -> bool {
        self.adpcm.play_start != 0
    }

    /// 타이머 1·2 가 돌고 있는가 (04h 비트 0·1)
    pub fn timer_running(&self) -> bool {
        self.reg[0x04] & 3 != 0
    }

    /// Y8960: 파형 고르기를 모든 슬롯에 다시 (01h 비트 5 가 꺼져 있으면 사인)
    fn update_waves(&mut self) {
        let on = self.reg[0x01] & 0x20 != 0;
        for (r, &s) in STBL.iter().enumerate().take(0x16) {
            if let Ok(s) = usize::try_from(s) {
                self.slot[s].patch.ws = if on { self.reg[0xE0 + r] & 3 } else { 0 };
                self.slot[s].request_update(UPDATE_WS);
            }
        }
    }

    /// 레지스터 배열 (`opl->reg`, 마지막에 쓴 값)
    pub fn regs(&self) -> &[u8; 0x100] {
        &self.reg
    }

    /// ADPCM RAM 256 KiB
    pub fn adpcm_ram(&self) -> &[u8] {
        &self.adpcm.ram
    }

    /// ADPCM RAM 256 KiB (쓰기용)
    pub fn adpcm_ram_mut(&mut self) -> &mut [u8] {
        &mut self.adpcm.ram
    }

    /// `OPL_writeADPCMData`: `ty` 0 = RAM, 그 밖 = ROM. 범위를 넘는 부분은 잘린다. 복사 길이는 `length` 와 `data.len()` 중 작은 쪽.
    pub fn write_adpcm_data(&mut self, ty: u8, start: u32, length: u32, data: &[u8]) {
        let size = if ty == 0 { ADPCM_RAM_SIZE } else { ADPCM_ROM_SIZE } as u32;
        if start >= size {
            return;
        }
        let mut length = length;
        if start.wrapping_add(length) > size {
            length = size - start;
        }
        let n = (length as usize).min(data.len());
        let s = start as usize;
        if ty == 0 {
            self.adpcm.ram[s..s + n].copy_from_slice(&data[..n]);
        } else {
            self.adpcm.rom[s..s + n].copy_from_slice(&data[..n]);
        }
    }

    // --- 키·음높이 ---

    fn slot_on(&mut self, i: usize) {
        let notesel = self.notesel;
        let s = &mut self.slot[i];
        s.rks = rks_lookup(notesel, s.blk_fnum >> 8, s.patch.kr);
        if (i32::from(s.patch.ar) + i32::from(s.rks >> 2)).min(15) == 15 {
            s.eg_state = DECAY;
            s.eg_out = 0;
        } else {
            s.eg_state = ATTACK;
        }
        if s.pg_keep == 0 {
            s.pg_phase = 0;
        }
        s.request_update(UPDATE_EG);
    }

    fn slot_off(&mut self, i: usize) {
        let s = &mut self.slot[i];
        s.eg_state = RELEASE;
        s.request_update(UPDATE_EG);
    }

    fn update_key_status(&mut self) {
        let r14 = self.reg[0xbd];
        let rhythm_mode = (r14 >> 5) & 1;
        let mut new_status: u32 = 0;
        if self.csm_mode != 0 && self.csm_key_count != 0 {
            new_status = 0x3ffff;
        }
        for ch in 0..9 {
            if self.reg[0xB0 + ch] & 0x20 != 0 {
                new_status |= 3 << (ch * 2);
            }
        }
        if rhythm_mode != 0 {
            if r14 & 0x10 != 0 {
                new_status |= 3 << SLOT_BD1;
            }
            if r14 & 0x01 != 0 {
                new_status |= 1 << SLOT_HH;
            }
            if r14 & 0x08 != 0 {
                new_status |= 1 << SLOT_SD;
            }
            if r14 & 0x04 != 0 {
                new_status |= 1 << SLOT_TOM;
            }
            if r14 & 0x02 != 0 {
                new_status |= 1 << SLOT_CYM;
            }
        }
        let updated = self.slot_key_status ^ new_status;
        if updated != 0 {
            for i in 0..18 {
                if (updated >> i) & 1 != 0 {
                    if (new_status >> i) & 1 != 0 {
                        self.slot_on(i);
                    } else {
                        self.slot_off(i);
                    }
                }
            }
        }
        self.slot_key_status = new_status;
    }

    fn set_fnumber(&mut self, ch: usize, fnum: i32) {
        for i in [(ch << 1) | 1, ch << 1] {
            let s = &mut self.slot[i];
            s.fnum = fnum as u16;
            s.blk_fnum = (s.blk_fnum & 0x1c00) | (fnum & 0x3ff) as u16;
            s.request_update(UPDATE_EG | UPDATE_RKS | UPDATE_TLL);
        }
    }

    fn set_block(&mut self, ch: usize, blk: i32) {
        for i in [(ch << 1) | 1, ch << 1] {
            let s = &mut self.slot[i];
            s.blk = blk as u8;
            s.blk_fnum = (((blk & 7) << 10) as u16) | (s.blk_fnum & 0x3ff);
            s.request_update(UPDATE_EG | UPDATE_RKS | UPDATE_TLL);
        }
    }

    fn update_rhythm_mode(&mut self) {
        let new_mode = (self.reg[0xbd] >> 5) & 1;
        if self.rhythm_mode != new_mode {
            if new_mode != 0 {
                self.slot[SLOT_HH].typ = 3;
                self.slot[SLOT_HH].pg_keep = 1;
                self.slot[SLOT_SD].typ = 3;
                self.slot[SLOT_TOM].typ = 3;
                self.slot[SLOT_CYM].typ = 3;
                self.slot[SLOT_CYM].pg_keep = 1;
            } else {
                self.slot[SLOT_HH].typ = 0;
                self.slot[SLOT_HH].pg_keep = 0;
                self.slot[SLOT_SD].typ = 1;
                self.slot[SLOT_TOM].typ = 0;
                self.slot[SLOT_CYM].typ = 1;
                self.slot[SLOT_CYM].pg_keep = 0;
            }
        }
        self.rhythm_mode = new_mode;
    }

    // --- 합성 ---

    fn update_ampm(&mut self) {
        let pm_inc = if self.test_flag & 8 != 0 { self.pm_dphase << 10 } else { self.pm_dphase };
        let am_inc: u32 = if self.test_flag & 8 != 0 { 64 } else { 1 };
        if self.test_flag & 2 != 0 {
            self.pm_phase = 0;
            self.am_phase = 0;
        } else {
            self.pm_phase = self.pm_phase.wrapping_add(pm_inc) & (PM_DP_WIDTH - 1);
            self.am_phase = (self.am_phase as u32).wrapping_add(am_inc) as i32;
        }
        // 원본: (am_phase >> 6) % sizeof(am_table) — size_t(64비트)로 부호 확장되어 계산된다
        let idx = (i64::from(self.am_phase >> 6) as u64 % AM_TABLE.len() as u64) as usize;
        self.lfo_am = AM_TABLE[idx] >> if self.am_mode != 0 { 0 } else { 2 };
    }

    fn update_noise(&mut self, cycle: u32) {
        for _ in 0..cycle {
            if self.noise & 1 != 0 {
                self.noise ^= 0x800200;
            }
            self.noise >>= 1;
        }
    }

    fn update_short_noise(&mut self) {
        let pg_hh = self.slot[SLOT_HH].pg_out;
        let pg_cym = self.slot[SLOT_CYM].pg_out;
        let bit = |v: u32, b: u32| ((v >> b) & 1) as u8;
        let h_bit2 = bit(pg_hh, PG_BITS - 8);
        let h_bit7 = bit(pg_hh, PG_BITS - 3);
        let h_bit3 = bit(pg_hh, PG_BITS - 7);
        let c_bit3 = bit(pg_cym, PG_BITS - 7);
        let c_bit5 = bit(pg_cym, PG_BITS - 5);
        self.short_noise = (h_bit2 ^ h_bit7) | (h_bit3 ^ c_bit5) | (c_bit3 ^ c_bit5);
    }

    fn update_slots(&mut self) {
        self.eg_counter = self.eg_counter.wrapping_add(1);
        let (notesel, ctr, t1, t4, pm_phase, pm_mode) =
            (self.notesel, self.eg_counter as u16, self.test_flag & 1, self.test_flag & 4, self.pm_phase, self.pm_mode);
        for s in self.slot.iter_mut() {
            if s.update_requests != 0 {
                s.commit_update(notesel);
            }
            s.calc_envelope(ctr, t1);
            s.calc_phase(pm_phase, pm_mode, t4);
        }
    }

    fn calc_slot_car(&mut self, ch: usize, fm: i16) -> i16 {
        let lfo_am = self.lfo_am;
        let s = &mut self.slot[(ch << 1) | 1];
        let am = if s.patch.am != 0 { lfo_am } else { 0 };
        s.output[1] = s.output[0];
        let idx = (s.pg_out.wrapping_add((2 * (i32::from(fm) >> 1)) as u32) & (PG_WIDTH as u32 - 1)) as usize;
        s.output[0] = i32::from(s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][idx], i16::from(am)));
        s.output[0] as i16
    }

    fn calc_slot_mod(&mut self, ch: usize) -> i16 {
        let lfo_am = self.lfo_am;
        let s = &mut self.slot[ch << 1];
        let fm = if s.patch.fb > 0 { ((s.output[1] + s.output[0]) >> (9 - i32::from(s.patch.fb))) as i16 } else { 0 };
        let am = if s.patch.am != 0 { lfo_am } else { 0 };
        s.output[1] = s.output[0];
        let idx = (s.pg_out.wrapping_add(i32::from(fm) as u32) & (PG_WIDTH as u32 - 1)) as usize;
        s.output[0] = i32::from(s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][idx], i16::from(am)));
        s.output[0] as i16
    }

    fn calc_slot_tom(&self) -> i16 {
        let s = &self.slot[SLOT_TOM];
        s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][s.pg_out as usize], 0)
    }

    fn calc_slot_snare(&self) -> i16 {
        let s = &self.slot[SLOT_SD];
        let n = self.noise & 1 != 0;
        let phase = if (self.slot[SLOT_HH].pg_out >> (PG_BITS - 2)) & 1 != 0 {
            if n { 0x300 } else { 0x200 }
        } else if n {
            0x0
        } else {
            0x100
        };
        s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][phase], 0)
    }

    fn calc_slot_cym(&self) -> i16 {
        let s = &self.slot[SLOT_CYM];
        let phase = if self.short_noise != 0 { 0x300 } else { 0x100 };
        s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][phase], 0)
    }

    fn calc_slot_hat(&self) -> i16 {
        let s = &self.slot[SLOT_HH];
        let n = self.noise & 1 != 0;
        let phase = if self.short_noise != 0 {
            if n { 0x2d0 } else { 0x234 }
        } else if n {
            0x34
        } else {
            0xd0
        };
        s.linear_out(WAVE_TABLE_MAP[usize::from(s.wave_table)][phase], 0)
    }

    fn calc_fm(&mut self, ch: usize) -> i16 {
        if self.ch_alg[ch] != 0 {
            let c = self.calc_slot_car(ch, 0);
            let m = self.calc_slot_mod(ch);
            return c.wrapping_add(m);
        }
        let m = self.calc_slot_mod(ch);
        self.calc_slot_car(ch, m)
    }

    fn latch_timer1(&mut self) {
        self.timer1_counter = u32::from(self.reg[0x02]) << 2;
    }

    fn latch_timer2(&mut self) {
        self.timer2_counter = u32::from(self.reg[0x03]) << 4;
    }

    fn update_timer(&mut self) {
        if self.csm_mode != 0 && 0 < self.csm_key_count {
            self.csm_key_count = 0;
            self.update_key_status();
        }
        if self.reg[0x04] & 0x01 != 0 {
            self.timer1_counter = self.timer1_counter.wrapping_add(1);
            if self.timer1_counter >> 10 != 0 {
                self.status |= 0x40; // timer1 overflow
                if self.csm_mode != 0 {
                    self.csm_key_count = 1;
                    self.update_key_status();
                }
                self.latch_timer1();
            }
        }
        if self.reg[0x04] & 0x02 != 0 {
            self.timer2_counter = self.timer2_counter.wrapping_add(1);
            if self.timer2_counter >> 12 != 0 {
                self.status |= 0x20; // timer2 overflow
                self.latch_timer2();
            }
        }
    }

    fn update_output(&mut self) {
        self.update_timer();
        self.update_ampm();
        self.update_short_noise();
        self.update_slots();

        let mask = self.mask;
        let mo = |x: i16| (-i32::from(x) >> 1) as i16;
        for i in 0..6 {
            if mask & (1 << i) == 0 {
                let v = self.calc_fm(i);
                self.ch_out[i] = mo(v);
            }
        }
        // CH7
        if self.rhythm_mode == 0 {
            if mask & (1 << 6) == 0 {
                let v = self.calc_fm(6);
                self.ch_out[6] = mo(v);
            }
        } else if mask & MASK_BD == 0 {
            self.ch_out[9] = self.calc_fm(6);
        }
        self.update_noise(14);
        // CH8
        if self.rhythm_mode == 0 {
            if mask & (1 << 7) == 0 {
                let v = self.calc_fm(7);
                self.ch_out[7] = mo(v);
            }
        } else {
            if mask & MASK_HH == 0 {
                self.ch_out[10] = self.calc_slot_hat();
            }
            if mask & MASK_SD == 0 {
                self.ch_out[11] = self.calc_slot_snare();
            }
        }
        self.update_noise(2);
        // CH9
        if self.rhythm_mode == 0 {
            if mask & (1 << 8) == 0 {
                let v = self.calc_fm(8);
                self.ch_out[8] = mo(v);
            }
        } else {
            if mask & MASK_TOM == 0 {
                self.ch_out[12] = self.calc_slot_tom();
            }
            if mask & MASK_CYM == 0 {
                self.ch_out[13] = self.calc_slot_cym();
            }
        }
        self.update_noise(2);
        // ADPCM (Y8950)
        if mask & MASK_ADPCM == 0 {
            self.ch_out[14] = self.adpcm.calc();
        }
    }

    fn mix_output(&mut self) {
        let mut out: i16 = 0;
        for &c in self.ch_out.iter() {
            out = out.wrapping_add(c);
        }
        if self.lines.cut() {
            out = 0;
            for (i, &c) in self.ch_out.iter().enumerate() {
                out = out.wrapping_add(self.lines.gain(i, i32::from(c)) as i16);
            }
        }
        if self.lines.watching() {
            for i in 0..15 {
                let v = self.lines.gain(i, i32::from(self.ch_out[i])) * 6;
                self.lines.tap(i, v);
            }
        }
        self.mix_out = out;
    }

    /// `OPL_calc` — 표본 하나(clk/72 Hz)를 만들고 칩 시각을 한 표본 진행한다.
    pub fn calc(&mut self) -> i16 {
        while self.out_step > self.out_time {
            self.out_time = self.out_time.wrapping_add(self.inp_step);
            self.update_output();
            self.mix_output();
        }
        self.out_time = self.out_time.wrapping_sub(self.out_step);
        self.mix_out
    }

    // --- 버스 ---

    /// `OPL_writeIO(adr, val)`: `adr & 1` 이 0 이면 주소 래치, 1 이면 그 레지스터에 쓰기.
    pub fn write_io(&mut self, adr: u32, val: u8) {
        if adr & 1 != 0 {
            self.write_reg(u32::from(self.adr), val);
        } else {
            self.adr = val;
        }
    }

    /// 레지스터 번호 래치
    pub fn addr(&self) -> u8 {
        self.adr
    }

    /// `OPL_readIO`: 주소 래치가 가리키는 레지스터의 마지막 쓴 값.
    pub fn read_io(&self) -> u8 {
        self.reg[usize::from(self.adr)]
    }

    /// `OPL_status`: D7 IRQ, D6 TIMER1, D5 TIMER2, D4 EOS, D3 BUF/RDY, D0 PCM/BSY (레지스터 0x04 의 마스크 반영). 부작용 없음.
    pub fn status(&self) -> u8 {
        let mut status = self.status | self.adpcm.status();
        status &= !(self.reg[0x04] & 0x78);
        if status & 0x78 != 0 {
            return status | 0x80;
        }
        status & 0x7f
    }

    /// 선율 채널 `ch`(0~8)의 연결 방식과 지금 음. 리듬 모드의 6~8 번은 음 없음
    pub fn line_voice(&self, ch: usize) -> (crate::lines::Voice, crate::lines::Note) {
        use crate::lines::{Note, Voice, note_of};
        let ch = ch.min(8);
        let voice = Voice::Fm(self.reg[0xC0 + ch] & 1);
        let b0 = self.reg[0xB0 + ch];
        if b0 & 0x20 == 0 || self.reg[0xBD] & 0x20 != 0 && ch >= 6 {
            return (voice, Note::Off);
        }
        let fnum = u64::from(self.reg[0xA0 + ch]) | u64::from(b0 & 3) << 8;
        (voice, note_of((fnum * 49_716 * 1000) << ((b0 >> 2) & 7) >> 20))
    }

    /// 리듬에서 지금 누른 북 (비트 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH)
    pub fn line_rhythm(&self) -> crate::lines::Note {
        use crate::lines::Note;
        let r = self.reg[0xBD];
        let bits = (r >> 4 & 1) | (r >> 2 & 2) | (r & 4) | (r << 2 & 8) | (r << 4 & 16);
        if r & 0x20 == 0 || bits == 0 { Note::Off } else { Note::Drums(bits) }
    }

    /// `OPL_writeReg`
    pub fn write_reg(&mut self, reg: u32, data: u8) {
        let reg = (reg & 0xff) as usize;
        if reg == 0x04 && data & 0x80 != 0 {
            // IRQ RESET
            self.status = 0;
            self.reg[0x04] &= 0x7f;
            if self.y8960 {
                // PCM_BSY 는 깃발이 아니라 그대로, BUF_RDY 는 재생·녹음 중이면 내려감
                self.adpcm.status &= STATUS_PCM_BSY;
                self.adpcm.y8_rdy = self.adpcm.y8_rdy_hold();
            } else {
                self.adpcm.status = 0;
            }
            return;
        }
        self.reg[reg] = data;

        if self.y8960 && (reg == 0x01 || (0xE0..0xF6).contains(&reg)) {
            self.update_waves();
        }

        if reg == 0x01 {
            // Y8960(OPL2) 의 비트 5 는 파형 고르기 허용이라 시험 비트에서 뺀다
            self.test_flag = if self.y8960 { data & !0x20 } else { data };
        } else if reg == 0x04 {
            if data & 0x01 != 0 {
                self.latch_timer1();
            }
            if data & 0x02 != 0 {
                self.latch_timer2();
            }
            if self.y8960 {
                self.adpcm.y8_flag_control(data);
            }
        } else if (0x07..=0x12).contains(&reg) {
            if reg == 0x08 {
                self.csm_mode = (data >> 7) & 1;
                self.notesel = (data >> 6) & 1;
            }
            self.adpcm.write_reg(reg as u32, u32::from(data));
        } else if (0x20..0x40).contains(&reg) {
            let s = STBL[reg - 0x20];
            if s >= 0 {
                let sl = &mut self.slot[s as usize];
                sl.patch.am = (data >> 7) & 1;
                sl.patch.pm = (data >> 6) & 1;
                sl.patch.eg = (data >> 5) & 1;
                sl.patch.kr = (data >> 4) & 1;
                sl.patch.ml = data & 15;
                sl.request_update(UPDATE_ALL);
            }
        } else if (0x40..0x60).contains(&reg) {
            let s = STBL[reg - 0x40];
            if s >= 0 {
                let sl = &mut self.slot[s as usize];
                sl.patch.kl = (data >> 6) & 3;
                sl.patch.tl = data & 63;
                sl.request_update(UPDATE_ALL);
            }
        } else if (0x60..0x80).contains(&reg) {
            let s = STBL[reg - 0x60];
            if s >= 0 {
                let sl = &mut self.slot[s as usize];
                sl.patch.ar = (data >> 4) & 15;
                sl.patch.dr = data & 15;
                sl.request_update(UPDATE_EG);
            }
        } else if (0x80..0xa0).contains(&reg) {
            let s = STBL[reg - 0x80];
            if s >= 0 {
                let sl = &mut self.slot[s as usize];
                sl.patch.sl = (data >> 4) & 15;
                sl.patch.rr = data & 15;
                sl.request_update(UPDATE_EG);
            }
        } else if (0xa0..0xa9).contains(&reg) {
            let c = reg - 0xa0;
            self.set_fnumber(c, i32::from(data) + (i32::from(self.reg[reg + 0x10] & 3) << 8));
        } else if (0xb0..0xb9).contains(&reg) {
            let c = reg - 0xb0;
            self.set_fnumber(c, (i32::from(data & 3) << 8) + i32::from(self.reg[reg - 0x10]));
            self.set_block(c, i32::from((data >> 2) & 7));
            self.update_key_status();
        } else if (0xc0..0xc9).contains(&reg) {
            let c = reg - 0xc0;
            self.slot[c * 2].patch.fb = (data >> 1) & 7;
            self.ch_alg[c] = data & 1;
        } else if reg == 0xbd {
            self.update_rhythm_mode();
            self.update_key_status();
            self.am_mode = (data >> 7) & 1;
            self.pm_mode = (data >> 6) & 1;
        }
        // 0xE0.. (파형 선택)은 YM3812 전용 — Y8950 에서는 아무 일도 없다(레지스터 값만 남음).
    }
}

impl crate::state::Field for Patch {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; tl, fb, eg, ml, ar, dr, sl, rr, kr, kl, am, pm, ws);
        v.leave();
    }
}

impl crate::state::Field for Slot {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; typ, patch, output, wave_table, pg_phase, pg_out, pg_keep, blk_fnum, fnum, blk, eg_state, tll, rks, eg_rate_h, eg_rate_l, eg_shift, eg_out, update_requests);
        v.leave();
    }
}

impl crate::state::Field for Adpcm {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; reg, ram, rom, wave_rom, status, start_addr, stop_addr, play_addr, delta_addr, delta_n, play_addr_mask, play_start, output, lev_prev, lev_next, diff);
        // Y8960 칩만 뒤에 덧붙임 — Y8950 의 저장 배치는 그대로
        if self.y8 {
            crate::st_fields!(v, self; y8_dummy, y8_rdy);
        }
        v.leave();
    }
}

impl crate::state::Field for Opl {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; clk, rate, adr, csm_mode, csm_key_count, notesel, inp_step, out_step, out_time, reg, test_flag, slot_key_status, rhythm_mode, eg_counter, pm_phase, pm_dphase, am_phase, lfo_am, noise, short_noise);
        crate::state::each(&mut self.slot, v, "slot");
        crate::st_fields!(v, self; ch_alg, mask, am_mode, pm_mode, ch_out, mix_out, timer1_counter, timer2_counter, status, adpcm);
        v.leave();
    }
}


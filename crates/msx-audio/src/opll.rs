// made in Kim.T.W. 수정일 : 2026-12-25
//! YM2413 (OPLL) — emu2413 v1.5.9 이식 (MSX-MUSIC·FM-PAC 의 FM 음원).
//!
//! 원본: <https://github.com/digital-sound-antiques/emu2413> (Copyright (C) 2020 Mitsutaka Okazaki, MIT 라이선스 —
//! `rust/crates/msx-audio/LICENSE-emu2413`). 9.0.23 은 `OPLL_new(3579545, 3579545 / 72)` 로만 쓰므로
//! 출력 속도 변환기는 옮기지 않았다(표본 속도 = 클록 / 72 ≈ 49715 Hz). 표·계산은 원본과 비트 단위로 같다 —
//! `tests/opll_ref_expected.txt`(C 원본으로 만든 표본 해시)와 비교하는 시험이 있다.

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

/// 사인표 앞 1/4 (나머지는 대칭으로 만든다)
const FULLSIN_QUARTER: [u16; 256] = [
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

/// YM2413 내장 음색 (0 = 사용자, 1~15 = 악기, 16~18 = 리듬)
const DEFAULT_INST: [u8; 152] = [
    0, 0, 0, 0, 0, 0, 0, 0,
    113, 97, 30, 23, 208, 120, 0, 23,
    19, 65, 26, 13, 216, 247, 35, 19,
    19, 1, 153, 0, 242, 196, 17, 35,
    49, 97, 14, 7, 168, 100, 112, 39,
    50, 33, 30, 6, 224, 118, 0, 40,
    49, 34, 22, 5, 224, 113, 0, 24,
    33, 97, 29, 7, 130, 129, 16, 7,
    35, 33, 45, 20, 162, 114, 0, 7,
    97, 97, 27, 6, 100, 101, 16, 23,
    65, 97, 11, 24, 133, 247, 113, 7,
    19, 1, 131, 17, 250, 228, 16, 4,
    23, 193, 36, 7, 248, 248, 34, 18,
    97, 80, 12, 5, 194, 245, 32, 66,
    1, 1, 85, 3, 201, 149, 3, 2,
    97, 65, 137, 3, 241, 228, 64, 19,
    1, 1, 24, 15, 223, 248, 106, 109,
    1, 1, 0, 0, 200, 216, 167, 104,
    5, 1, 0, 0, 248, 170, 89, 85,
];

const PG_BITS: u32 = 10;
const PG_WIDTH: usize = 1 << PG_BITS;
const DP_BITS: u32 = 19;
const DP_WIDTH: u32 = 1 << DP_BITS;
const DP_BASE_BITS: u32 = DP_BITS - PG_BITS;
const EG_BITS: u32 = 7;
const EG_MUTE: u32 = (1 << EG_BITS) - 1;
const EG_MAX: u32 = EG_MUTE - 4;
const DAMPER_RATE: u32 = 12;

const fn make_fullsin() -> [u16; PG_WIDTH] {
    let mut t = [0u16; PG_WIDTH];
    let mut x = 0;
    while x < PG_WIDTH / 4 {
        t[x] = FULLSIN_QUARTER[x];
        x += 1;
    }
    x = 0;
    while x < PG_WIDTH / 4 {
        t[PG_WIDTH / 4 + x] = t[PG_WIDTH / 4 - x - 1];
        x += 1;
    }
    x = 0;
    while x < PG_WIDTH / 2 {
        t[PG_WIDTH / 2 + x] = 0x8000 | t[x];
        x += 1;
    }
    t
}

const fn make_halfsin() -> [u16; PG_WIDTH] {
    let full = make_fullsin();
    let mut t = [0u16; PG_WIDTH];
    let mut x = 0;
    while x < PG_WIDTH {
        t[x] = if x < PG_WIDTH / 2 { full[x] } else { 0xfff };
        x += 1;
    }
    t
}

static FULLSIN: [u16; PG_WIDTH] = make_fullsin();
static HALFSIN: [u16; PG_WIDTH] = make_halfsin();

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

/// 진폭 LFO 표 (실제 YM2413 에서 확인된 모양, 한 칸 64 주기)
const AM_TABLE: [u8; 210] = {
    let mut t = [0u8; 210];
    let mut i = 0;
    // 0..12 각 8 칸, 13 은 3 칸, 12..1 각 8 칸, 0 은 7 칸
    let mut v = 0u8;
    while v <= 12 {
        let mut k = 0;
        while k < 8 {
            t[i] = v;
            i += 1;
            k += 1;
        }
        v += 1;
    }
    let mut k = 0;
    while k < 3 {
        t[i] = 13;
        i += 1;
        k += 1;
    }
    let mut v = 12u8;
    while v >= 1 {
        let mut k = 0;
        while k < 8 {
            t[i] = v;
            i += 1;
            k += 1;
        }
        v -= 1;
    }
    let mut k = 0;
    while k < 7 {
        t[i] = 0;
        i += 1;
        k += 1;
    }
    assert!(i == 210);
    t
};

const EG_STEP_TABLES: [[u8; 8]; 4] = [[0, 1, 0, 1, 0, 1, 0, 1], [0, 1, 0, 1, 1, 1, 0, 1], [0, 1, 1, 1, 0, 1, 1, 1], [0, 1, 1, 1, 1, 1, 1, 1]];

const ATTACK: u8 = 0;
const DECAY: u8 = 1;
const SUSTAIN: u8 = 2;
const RELEASE: u8 = 3;
const DAMP: u8 = 4;

const ML_TABLE: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
const NUKE_KSL: [u8; 16] = [0, 32, 40, 45, 48, 51, 53, 55, 56, 58, 59, 60, 61, 62, 63, 64];

/// 전체 레벨 + 키 스케일 (`tll_table[(block << 4) | fnum 위 4비트][TL][KL]`)
fn tll(idx: u16, tl: u32, kl: u32) -> u32 {
    let (fnum, block) = (usize::from(idx & 15), u32::from(idx >> 4));
    if kl == 0 {
        return tl << 1;
    }
    let tmp = i32::from(NUKE_KSL[fnum]) - ((8 - block as i32) << 3);
    if tmp <= 0 { tl << 1 } else { (((tmp << 1) >> (3 - kl)) as u32) + (tl << 1) }
}

/// 음색 한 칸(모듈레이터 또는 캐리어)
#[derive(Debug, Clone, Copy, Default)]
struct Patch {
    tl: u32,
    fb: u32,
    eg: u32,
    ml: u32,
    ar: u32,
    dr: u32,
    sl: u32,
    rr: u32,
    kr: u32,
    kl: u32,
    am: u32,
    pm: u32,
    ws: u32,
}

/// 8 바이트 음색 덤프 → (모듈레이터, 캐리어)
fn dump_to_patch(d: &[u8]) -> (Patch, Patch) {
    let b = |i: usize| u32::from(d[i]);
    let m = Patch {
        am: (b(0) >> 7) & 1,
        pm: (b(0) >> 6) & 1,
        eg: (b(0) >> 5) & 1,
        kr: (b(0) >> 4) & 1,
        ml: b(0) & 15,
        kl: (b(2) >> 6) & 3,
        tl: b(2) & 63,
        fb: b(3) & 7,
        ws: (b(3) >> 3) & 1,
        ar: (b(4) >> 4) & 15,
        dr: b(4) & 15,
        sl: (b(6) >> 4) & 15,
        rr: b(6) & 15,
    };
    let c = Patch {
        am: (b(1) >> 7) & 1,
        pm: (b(1) >> 6) & 1,
        eg: (b(1) >> 5) & 1,
        kr: (b(1) >> 4) & 1,
        ml: b(1) & 15,
        kl: (b(3) >> 6) & 3,
        tl: 0,
        fb: 0,
        ws: (b(3) >> 4) & 1,
        ar: (b(5) >> 4) & 15,
        dr: b(5) & 15,
        sl: (b(7) >> 4) & 15,
        rr: b(7) & 15,
    };
    (m, c)
}

const UPDATE_WS: u32 = 1;
const UPDATE_TLL: u32 = 2;
const UPDATE_RKS: u32 = 4;
const UPDATE_EG: u32 = 8;
const UPDATE_ALL: u32 = 255;

/// 이 슬롯이 쓰는 음색 번호가 "없는 음색"(모두 0)
const NULL_PATCH: usize = 38;

const SLOT_BD1: usize = 12;
const SLOT_HH: usize = 14;
const SLOT_SD: usize = 15;
const SLOT_TOM: usize = 16;
const SLOT_CYM: usize = 17;

#[derive(Debug, Clone, Copy)]
struct Slot {
    typ: u8,
    patch: usize,
    output: [i32; 2],
    half_wave: bool,
    pg_phase: u32,
    pg_out: u32,
    pg_keep: bool,
    blk_fnum: u16,
    fnum: u16,
    blk: u8,
    eg_state: u8,
    volume: i32,
    key_flag: bool,
    sus_flag: bool,
    tll: u32,
    rks: u32,
    eg_rate_h: u32,
    eg_rate_l: u32,
    eg_shift: u32,
    eg_out: u32,
    update_requests: u32,
}

impl Slot {
    fn reset(number: usize) -> Self {
        Self {
            typ: (number % 2) as u8,
            patch: NULL_PATCH,
            output: [0, 0],
            half_wave: false,
            pg_phase: 0,
            pg_out: 0,
            pg_keep: false,
            blk_fnum: 0,
            fnum: 0,
            blk: 0,
            eg_state: RELEASE,
            volume: 0,
            key_flag: false,
            sus_flag: false,
            tll: 0,
            rks: 0,
            eg_rate_h: 0,
            eg_rate_l: 0,
            eg_shift: 0,
            eg_out: EG_MUTE,
            update_requests: 0,
        }
    }
}

use crate::lines::{Lines, Note, Voice, note_of};
use crate::rateconv::RateConv;

/// YM2413. `OPLL_calc` 는 clk/72 Hz 로 한 표본씩 돌려준다(속도 변환기가 있으면 출력 주파수로).
#[derive(Debug)]
pub struct Opll {
    clk: u32,
    rate: u32,
    adr: u32,
    out_step: f64,
    inp_step: f64,
    out_time: f64,
    reg: [u8; 0x40],
    test_flag: u8,
    slot_key_status: u32,
    rhythm_mode: bool,
    eg_counter: u32,
    pm_phase: u32,
    am_phase: i32,
    lfo_am: u8,
    noise: u32,
    short_noise: u8,
    patch_number: [i32; 9],
    slot: [Slot; 18],
    patch: [Patch; 39],
    mask: u32,
    ch_out: [i16; 14],
    mix_out: i16,
    /// 속도 변환기 (출력 주파수가 clk/72 와 다를 때만)
    conv: Option<RateConv>,
    /// Y8960 OPLL-EX: 채널마다 고른 음색 뱅크 (0 = 보통 YM2413, 1~3 = [`crate::opll_banks::BANKS`]). 보통 기계에서는 늘 0.
    /// 상태에는 안 적음 — 가진 쪽(Y8960)이 적어 두고 [`Opll::set_bank`] 로 다시 넣는다
    bank: [u8; 9],
    /// 뱅크 음색을 푼 칸 (슬롯마다 하나 — `slot.patch` 가 39 이상이면 여기)
    bank_patch: [Patch; 18],
    /// 줄(출력 14개)마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub lines: Lines<14>,
}

fn default_patches() -> [Patch; 39] {
    let mut p = [Patch::default(); 39];
    for j in 0..19 {
        let (m, c) = dump_to_patch(&DEFAULT_INST[j * 8..j * 8 + 8]);
        p[j * 2] = m;
        p[j * 2 + 1] = c;
    }
    p
}

impl Opll {
    /// `rate` 가 `clk / 72` 와 (반올림해) 같으면 속도 변환기 없음(MSX 본체 — 9.0.23 은 3579545, 49715 로 부름), 다르면 속도 변환기(emu2413 의 `OPLL_new` 그대로 — 지금 이 앱에는 그렇게 부르는 곳이 없음).
    pub fn new(clk: u32, rate: u32) -> Self {
        let mut o = Self {
            clk,
            rate,
            adr: 0,
            out_step: 0.0,
            inp_step: 0.0,
            out_time: 0.0,
            reg: [0; 0x40],
            test_flag: 0,
            slot_key_status: 0,
            rhythm_mode: false,
            eg_counter: 0,
            pm_phase: 0,
            am_phase: 0,
            lfo_am: 0,
            noise: 1,
            short_noise: 0,
            patch_number: [0; 9],
            slot: [Slot::reset(0); 18],
            patch: [Patch::default(); 39],
            mask: 0,
            ch_out: [0; 14],
            mix_out: 0,
            conv: None,
            bank: [0; 9],
            bank_patch: [Patch::default(); 18],
            lines: Lines::new(),
        };
        o.reset();
        o.patch = default_patches(); // OPLL_resetPatch(0)
        o.patch[NULL_PATCH] = Patch::default();
        o
    }

    pub fn reset(&mut self) {
        self.adr = 0;
        self.pm_phase = 0;
        self.am_phase = 0;
        self.noise = 1;
        self.mask = 0;
        self.lines.clear();
        self.bank = [0; 9];
        self.rhythm_mode = false;
        self.slot_key_status = 0;
        self.eg_counter = 0;
        // reset_rate_conversion_params: clk/72 가 출력 주파수와 (반올림해) 같으면 변환기 없음(MSX 본체 경로), 아니면 속도 변환기
        self.out_time = 0.0;
        self.out_step = f64::from(self.clk) / 72.0;
        self.inp_step = f64::from(self.rate);
        self.conv = RateConv::needed(self.out_step, self.inp_step).then(|| RateConv::new(self.out_step, self.inp_step));
        for (i, s) in self.slot.iter_mut().enumerate() {
            *s = Slot::reset(i);
        }
        for i in 0..9 {
            self.set_patch(i, 0);
        }
        for i in 0..0x40 {
            self.write_reg(i, 0);
        }
        self.ch_out = [0; 14];
    }

    // ---- 슬롯 갱신
    fn request_update(&mut self, slot: usize, flag: u32) {
        self.slot[slot].update_requests |= flag;
    }

    fn get_parameter_rate(&self, i: usize) -> u32 {
        let s = &self.slot[i];
        if s.typ & 1 == 0 && !s.key_flag {
            return 0;
        }
        let p = self.pat(s.patch);
        match s.eg_state {
            ATTACK => p.ar,
            DECAY => p.dr,
            SUSTAIN => {
                if p.eg != 0 { 0 } else { p.rr }
            }
            RELEASE => {
                if s.sus_flag {
                    5
                } else if p.eg != 0 {
                    p.rr
                } else {
                    7
                }
            }
            DAMP => DAMPER_RATE,
            _ => 0,
        }
    }

    fn commit_slot_update(&mut self, i: usize) {
        let req = self.slot[i].update_requests;
        let p = *self.pat(self.slot[i].patch);
        if req & UPDATE_WS != 0 {
            self.slot[i].half_wave = p.ws != 0;
        }
        if req & UPDATE_TLL != 0 {
            let s = &mut self.slot[i];
            s.tll = if s.typ & 1 == 0 { tll(s.blk_fnum >> 5, p.tl, p.kl) } else { tll(s.blk_fnum >> 5, s.volume as u32, p.kl) };
        }
        if req & UPDATE_RKS != 0 {
            let idx = u32::from(self.slot[i].blk_fnum >> 8);
            self.slot[i].rks = if p.kr != 0 { idx } else { idx >> 2 };
        }
        if req & (UPDATE_RKS | UPDATE_EG) != 0 {
            let p_rate = self.get_parameter_rate(i);
            let s = &mut self.slot[i];
            if p_rate == 0 {
                s.eg_shift = 0;
                s.eg_rate_h = 0;
                s.eg_rate_l = 0;
                return; // (update_requests 를 지우지 않고 돌아간다 — 원본 그대로)
            }
            s.eg_rate_h = 15.min(p_rate + (s.rks >> 2));
            s.eg_rate_l = s.rks & 3;
            s.eg_shift = if s.eg_state == ATTACK {
                if 0 < s.eg_rate_h && s.eg_rate_h < 12 { 13 - s.eg_rate_h } else { 0 }
            } else {
                13u32.saturating_sub(s.eg_rate_h)
            };
        }
        self.slot[i].update_requests = 0;
    }

    fn slot_on(&mut self, i: usize) {
        self.slot[i].key_flag = true;
        self.slot[i].eg_state = DAMP;
        self.request_update(i, UPDATE_EG);
    }

    fn slot_off(&mut self, i: usize) {
        self.slot[i].key_flag = false;
        if self.slot[i].typ & 1 != 0 {
            self.slot[i].eg_state = RELEASE;
            self.request_update(i, UPDATE_EG);
        }
    }

    fn update_key_status(&mut self) {
        let r14 = self.reg[0x0e];
        let rhythm = (r14 >> 5) & 1 != 0;
        let mut new_status = 0u32;
        for ch in 0..9 {
            if self.reg[0x20 + ch] & 0x10 != 0 {
                new_status |= 3 << (ch * 2);
            }
        }
        if rhythm {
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

    fn set_patch(&mut self, ch: usize, num: usize) {
        self.patch_number[ch] = num as i32;
        let bank = usize::from(self.bank[ch]);
        if bank != 0 && (1..=15).contains(&num) {
            // 뱅크 음색 (사용자 음색 0 번과 리듬 음색 16~18 은 뱅크와 상관없음)
            let (m, c) = dump_to_patch(&crate::opll_banks::BANKS[bank - 1][num - 1]);
            self.bank_patch[ch * 2] = m;
            self.bank_patch[ch * 2 + 1] = c;
            self.slot[ch * 2].patch = self.patch.len() + ch * 2;
            self.slot[ch * 2 + 1].patch = self.patch.len() + ch * 2 + 1;
        } else {
            self.slot[ch * 2].patch = num * 2;
            self.slot[ch * 2 + 1].patch = num * 2 + 1;
        }
        self.request_update(ch * 2, UPDATE_ALL);
        self.request_update(ch * 2 + 1, UPDATE_ALL);
    }

    /// 슬롯 음색 (39 이상 = 뱅크 음색 칸)
    #[inline(always)]
    fn pat(&self, i: usize) -> &Patch {
        match self.patch.get(i) {
            Some(p) => p,
            None => &self.bank_patch[i - self.patch.len()],
        }
    }

    /// Y8960 OPLL-EX 의 채널 음색 뱅크(0~3)를 바꾼다. 그 채널의 지금 음색 번호를 새 뱅크에서 다시 고른다
    pub fn set_bank(&mut self, ch: usize, bank: u8) {
        if ch >= 9 {
            return;
        }
        self.bank[ch] = bank & 3;
        // 리듬 모드의 7~9 번 채널은 리듬 음색(16~18)이라 그대로
        let num = usize::try_from(self.patch_number[ch]).unwrap_or(0);
        self.set_patch(ch, num);
    }

    /// 마지막 표본의 채널별 값 (0~8 선율, 9 BD, 10 HH, 11 SD, 12 TOM, 13 CYM) — 채널마다 좌우를 두는 Y8960 이 씀
    pub fn ch_out(&self) -> &[i16; 14] {
        &self.ch_out
    }

    fn set_sus_flag(&mut self, ch: usize, flag: bool) {
        self.slot[ch * 2 + 1].sus_flag = flag;
        self.request_update(ch * 2 + 1, UPDATE_EG);
        if self.slot[ch * 2].typ & 1 != 0 {
            self.slot[ch * 2].sus_flag = flag;
            self.request_update(ch * 2, UPDATE_EG);
        }
    }

    fn set_volume(&mut self, ch: usize, volume: i32) {
        self.slot[ch * 2 + 1].volume = volume;
        self.request_update(ch * 2 + 1, UPDATE_TLL);
    }

    fn set_slot_volume(&mut self, slot: usize, volume: i32) {
        self.slot[slot].volume = volume;
        self.request_update(slot, UPDATE_TLL);
    }

    fn set_fnumber(&mut self, ch: usize, fnum: u16) {
        for s in [ch * 2 + 1, ch * 2] {
            self.slot[s].fnum = fnum;
            self.slot[s].blk_fnum = (self.slot[s].blk_fnum & 0xe00) | (fnum & 0x1ff);
            self.request_update(s, UPDATE_EG | UPDATE_RKS | UPDATE_TLL);
        }
    }

    fn set_block(&mut self, ch: usize, blk: u8) {
        for s in [ch * 2 + 1, ch * 2] {
            self.slot[s].blk = blk;
            self.slot[s].blk_fnum = (u16::from(blk & 7) << 9) | (self.slot[s].blk_fnum & 0x1ff);
            self.request_update(s, UPDATE_EG | UPDATE_RKS | UPDATE_TLL);
        }
    }

    fn update_rhythm_mode(&mut self) {
        let new_mode = (self.reg[0x0e] >> 5) & 1 != 0;
        if self.rhythm_mode != new_mode {
            if new_mode {
                self.slot[SLOT_HH].typ = 3;
                self.slot[SLOT_HH].pg_keep = true;
                self.slot[SLOT_SD].typ = 3;
                self.slot[SLOT_TOM].typ = 3;
                self.slot[SLOT_CYM].typ = 3;
                self.slot[SLOT_CYM].pg_keep = true;
                self.set_patch(6, 16);
                self.set_patch(7, 17);
                self.set_patch(8, 18);
                self.set_slot_volume(SLOT_HH, i32::from((self.reg[0x37] >> 4) & 15) << 2);
                self.set_slot_volume(SLOT_TOM, i32::from((self.reg[0x38] >> 4) & 15) << 2);
            } else {
                self.slot[SLOT_HH].typ = 0;
                self.slot[SLOT_HH].pg_keep = false;
                self.slot[SLOT_SD].typ = 1;
                self.slot[SLOT_TOM].typ = 0;
                self.slot[SLOT_CYM].typ = 1;
                self.slot[SLOT_CYM].pg_keep = false;
                self.set_patch(6, usize::from(self.reg[0x36] >> 4));
                self.set_patch(7, usize::from(self.reg[0x37] >> 4));
                self.set_patch(8, usize::from(self.reg[0x38] >> 4));
            }
        }
        self.rhythm_mode = new_mode;
    }

    fn update_ampm(&mut self) {
        if self.test_flag & 2 != 0 {
            self.pm_phase = 0;
            self.am_phase = 0;
        } else {
            self.pm_phase = self.pm_phase.wrapping_add(if self.test_flag & 8 != 0 { 1024 } else { 1 });
            self.am_phase = self.am_phase.wrapping_add(if self.test_flag & 8 != 0 { 64 } else { 1 });
        }
        self.lfo_am = AM_TABLE[((self.am_phase >> 6) as usize) % AM_TABLE.len()];
    }

    fn update_noise(&mut self, cycle: u32) {
        for _ in 0..cycle {
            if self.noise & 1 != 0 {
                self.noise ^= 0x80_0200;
            }
            self.noise >>= 1;
        }
    }

    fn update_short_noise(&mut self) {
        let (pg_hh, pg_cym) = (self.slot[SLOT_HH].pg_out, self.slot[SLOT_CYM].pg_out);
        let bit = |v: u32, b: u32| ((v >> b) & 1) as u8;
        let h_bit2 = bit(pg_hh, PG_BITS - 8);
        let h_bit7 = bit(pg_hh, PG_BITS - 3);
        let h_bit3 = bit(pg_hh, PG_BITS - 7);
        let c_bit3 = bit(pg_cym, PG_BITS - 7);
        let c_bit5 = bit(pg_cym, PG_BITS - 5);
        self.short_noise = (h_bit2 ^ h_bit7) | (h_bit3 ^ c_bit5) | (c_bit3 ^ c_bit5);
    }

    fn calc_phase(&mut self, i: usize, pm_phase: i32, reset: bool) {
        let p = *self.pat(self.slot[i].patch);
        let s = &mut self.slot[i];
        let pm = if p.pm != 0 { i32::from(PM_TABLE[usize::from((s.fnum >> 6) & 7)][((pm_phase >> 10) & 7) as usize]) } else { 0 };
        if reset {
            s.pg_phase = 0;
        }
        let inc = ((((u32::from(s.fnum & 0x1ff)) * 2) as i32 + pm) as u32).wrapping_mul(ML_TABLE[p.ml as usize]) << s.blk >> 2;
        s.pg_phase = s.pg_phase.wrapping_add(inc) & (DP_WIDTH - 1);
        s.pg_out = s.pg_phase >> DP_BASE_BITS;
    }

    fn lookup_attack_step(&self, i: usize, counter: u32) -> u32 {
        let s = &self.slot[i];
        let t = &EG_STEP_TABLES[s.eg_rate_l as usize];
        match s.eg_rate_h {
            12 => 4 - u32::from(t[((counter & 0xc) >> 1) as usize]),
            13 => 3 - u32::from(t[((counter & 0xc) >> 1) as usize]),
            14 => 2 - u32::from(t[((counter & 0xc) >> 1) as usize]),
            0 | 15 => 0,
            _ => {
                let index = counter >> s.eg_shift;
                if t[(index & 7) as usize] != 0 { 4 } else { 0 }
            }
        }
    }

    fn lookup_decay_step(&self, i: usize, counter: u32) -> u32 {
        let s = &self.slot[i];
        let t = &EG_STEP_TABLES[s.eg_rate_l as usize];
        match s.eg_rate_h {
            0 => 0,
            13 => u32::from(t[(((counter & 0xc) >> 1) | (counter & 1)) as usize]),
            14 => u32::from(t[((counter & 0xc) >> 1) as usize]) + 1,
            15 => 2,
            _ => {
                let index = counter >> s.eg_shift;
                u32::from(t[(index & 7) as usize])
            }
        }
    }

    fn start_envelope(&mut self, i: usize) {
        let p = *self.pat(self.slot[i].patch);
        if 15.min(p.ar + (self.slot[i].rks >> 2)) == 15 {
            self.slot[i].eg_state = DECAY;
            self.slot[i].eg_out = 0;
        } else {
            self.slot[i].eg_state = ATTACK;
        }
        self.request_update(i, UPDATE_EG);
    }

    fn calc_envelope(&mut self, i: usize, buddy: Option<usize>, eg_counter: u16, test: bool) {
        let counter = u32::from(eg_counter);
        let mask = (1u32 << self.slot[i].eg_shift) - 1;
        if self.slot[i].eg_state == ATTACK {
            if 0 < self.slot[i].eg_out && 0 < self.slot[i].eg_rate_h && (counter & mask & !3) == 0 {
                let s = self.lookup_attack_step(i, counter);
                if 0 < s {
                    let e = self.slot[i].eg_out;
                    self.slot[i].eg_out = 0.max(e as i32 - (e >> s) as i32 - 1) as u32;
                }
            }
        } else if self.slot[i].eg_rate_h > 0 && (counter & mask) == 0 {
            let step = self.lookup_decay_step(i, counter);
            self.slot[i].eg_out = EG_MUTE.min(self.slot[i].eg_out + step);
        }

        match self.slot[i].eg_state {
            DAMP => {
                if self.slot[i].eg_out >= EG_MAX && (counter & mask) == 0 {
                    self.start_envelope(i);
                    if self.slot[i].typ & 1 != 0 {
                        if !self.slot[i].pg_keep {
                            self.slot[i].pg_phase = 0;
                        }
                        if let Some(b) = buddy
                            && !self.slot[b].pg_keep
                        {
                            self.slot[b].pg_phase = 0;
                        }
                    }
                }
            }
            ATTACK => {
                if self.slot[i].eg_out == 0 {
                    self.slot[i].eg_state = DECAY;
                    self.request_update(i, UPDATE_EG);
                }
            }
            DECAY => {
                let sl = self.pat(self.slot[i].patch).sl;
                if (self.slot[i].eg_out >> 3) == sl {
                    self.slot[i].eg_state = SUSTAIN;
                    self.request_update(i, UPDATE_EG);
                }
            }
            _ => {}
        }
        if test {
            self.slot[i].eg_out = 0;
        }
    }

    fn update_slots(&mut self) {
        self.eg_counter = self.eg_counter.wrapping_add(1);
        for i in 0..18 {
            let buddy = match self.slot[i].typ {
                0 => Some(i + 1),
                1 => Some(i - 1),
                _ => None,
            };
            if self.slot[i].update_requests != 0 {
                self.commit_slot_update(i);
            }
            self.calc_envelope(i, buddy, self.eg_counter as u16, self.test_flag & 1 != 0);
            self.calc_phase(i, self.pm_phase as i32, self.test_flag & 4 != 0);
        }
    }

    fn wave(&self, i: usize, idx: u32) -> u16 {
        let t = if self.slot[i].half_wave { &HALFSIN } else { &FULLSIN };
        t[(idx as usize) & (PG_WIDTH - 1)]
    }

    fn to_linear(&self, h: u16, i: usize, am: i16) -> i16 {
        let s = &self.slot[i];
        if s.eg_out > EG_MAX {
            return 0;
        }
        let att = (EG_MUTE.min((s.eg_out + s.tll).wrapping_add(am as u32)) << 4) as u16;
        lookup_exp_table(h.wrapping_add(att))
    }

    fn calc_slot_car(&mut self, ch: usize, fm: i16) -> i16 {
        let i = ch * 2 + 1;
        let am = if self.pat(self.slot[i].patch).am != 0 { i16::from(self.lfo_am) } else { 0 };
        let idx = self.slot[i].pg_out.wrapping_add((2 * (i32::from(fm) >> 1)) as u32);
        let v = self.to_linear(self.wave(i, idx), i, am);
        self.slot[i].output[1] = self.slot[i].output[0];
        self.slot[i].output[0] = i32::from(v);
        v
    }

    fn calc_slot_mod(&mut self, ch: usize) -> i16 {
        let i = ch * 2;
        let p = *self.pat(self.slot[i].patch);
        let fm = if p.fb > 0 { ((self.slot[i].output[1] + self.slot[i].output[0]) >> (9 - p.fb)) as i16 } else { 0 };
        let am = if p.am != 0 { i16::from(self.lfo_am) } else { 0 };
        let idx = self.slot[i].pg_out.wrapping_add(i32::from(fm) as u32);
        let v = self.to_linear(self.wave(i, idx), i, am);
        self.slot[i].output[1] = self.slot[i].output[0];
        self.slot[i].output[0] = i32::from(v);
        v
    }

    fn calc_slot_tom(&self) -> i16 {
        let i = 8 * 2;
        self.to_linear(self.wave(i, self.slot[i].pg_out), i, 0)
    }

    fn calc_slot_snare(&self) -> i16 {
        let i = 7 * 2 + 1;
        let phase: u32 = if (self.slot[i].pg_out >> (PG_BITS - 2)) & 1 != 0 {
            if self.noise & 1 != 0 { 0x300 } else { 0x200 }
        } else if self.noise & 1 != 0 {
            0x0
        } else {
            0x100
        };
        self.to_linear(self.wave(i, phase), i, 0)
    }

    fn calc_slot_cym(&self) -> i16 {
        let i = 8 * 2 + 1;
        let phase: u32 = if self.short_noise != 0 { 0x300 } else { 0x100 };
        self.to_linear(self.wave(i, phase), i, 0)
    }

    fn calc_slot_hat(&self) -> i16 {
        let i = 7 * 2;
        let phase: u32 = if self.short_noise != 0 {
            if self.noise & 1 != 0 { 0x2d0 } else { 0x234 }
        } else if self.noise & 1 != 0 {
            0x34
        } else {
            0xd0
        };
        self.to_linear(self.wave(i, phase), i, 0)
    }

    fn update_output(&mut self) {
        self.update_ampm();
        self.update_short_noise();
        self.update_slots();
        // 멜로디 출력은 -x >> 1, 리듬은 그대로
        let mo = |x: i16| (-i32::from(x) >> 1) as i16;
        for i in 0..6 {
            if self.mask & (1 << i) == 0 {
                let m = self.calc_slot_mod(i);
                self.ch_out[i] = mo(self.calc_slot_car(i, m));
            }
        }
        // CH7
        if !self.rhythm_mode {
            if self.mask & (1 << 6) == 0 {
                let m = self.calc_slot_mod(6);
                self.ch_out[6] = mo(self.calc_slot_car(6, m));
            }
        } else if self.mask & (1 << 13) == 0 {
            let m = self.calc_slot_mod(6);
            self.ch_out[9] = self.calc_slot_car(6, m);
        }
        self.update_noise(14);
        // CH8
        if !self.rhythm_mode {
            if self.mask & (1 << 7) == 0 {
                let m = self.calc_slot_mod(7);
                self.ch_out[7] = mo(self.calc_slot_car(7, m));
            }
        } else {
            if self.mask & (1 << 9) == 0 {
                self.ch_out[10] = self.calc_slot_hat();
            }
            if self.mask & (1 << 12) == 0 {
                self.ch_out[11] = self.calc_slot_snare();
            }
        }
        self.update_noise(2);
        // CH9
        if !self.rhythm_mode {
            if self.mask & (1 << 8) == 0 {
                let m = self.calc_slot_mod(8);
                self.ch_out[8] = mo(self.calc_slot_car(8, m));
            }
        } else {
            if self.mask & (1 << 11) == 0 {
                self.ch_out[12] = self.calc_slot_tom();
            }
            if self.mask & (1 << 10) == 0 {
                self.ch_out[13] = self.calc_slot_cym();
            }
        }
        self.update_noise(2);
    }

    fn mix_output(&mut self) {
        let mut out = 0i16;
        for &c in &self.ch_out {
            out = out.wrapping_add(c);
        }
        if self.lines.cut() {
            out = 0;
            for (i, &c) in self.ch_out.iter().enumerate() {
                out = out.wrapping_add(self.lines.gain(i, i32::from(c)) as i16);
            }
        }
        if self.lines.watching() {
            for i in 0..14 {
                let v = self.lines.gain(i, i32::from(self.ch_out[i])) * 6;
                self.lines.tap(i, v);
            }
        }
        if let Some(c) = self.conv.as_mut() {
            c.put(out);
        } else {
            self.mix_out = out;
        }
    }

    // ---- 바깥 쪽
    /// 레지스터 쓰기 (`OPLL_writeReg`)
    pub fn write_reg(&mut self, reg: u32, data: u8) {
        if reg >= 0x40 {
            return;
        }
        let mut reg = reg;
        // 거울 레지스터
        if (0x19..=0x1f).contains(&reg) || (0x29..=0x2f).contains(&reg) || (0x39..=0x3f).contains(&reg) {
            reg -= 9;
        }
        self.reg[reg as usize] = data;
        let d = u32::from(data);
        match reg {
            0x00 | 0x01 => {
                let k = reg as usize;
                self.patch[k].am = (d >> 7) & 1;
                self.patch[k].pm = (d >> 6) & 1;
                self.patch[k].eg = (d >> 5) & 1;
                self.patch[k].kr = (d >> 4) & 1;
                self.patch[k].ml = d & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.request_update(i * 2 + k, UPDATE_RKS | UPDATE_EG);
                    }
                }
            }
            0x02 => {
                self.patch[0].kl = (d >> 6) & 3;
                self.patch[0].tl = d & 63;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.request_update(i * 2, UPDATE_TLL);
                    }
                }
            }
            0x03 => {
                self.patch[1].kl = (d >> 6) & 3;
                self.patch[1].ws = (d >> 4) & 1;
                self.patch[0].ws = (d >> 3) & 1;
                self.patch[0].fb = d & 7;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.request_update(i * 2, UPDATE_WS);
                        self.request_update(i * 2 + 1, UPDATE_WS | UPDATE_TLL);
                    }
                }
            }
            0x04 | 0x05 => {
                let k = (reg - 4) as usize;
                self.patch[k].ar = (d >> 4) & 15;
                self.patch[k].dr = d & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.request_update(i * 2 + k, UPDATE_EG);
                    }
                }
            }
            0x06 | 0x07 => {
                let k = (reg - 6) as usize;
                self.patch[k].sl = (d >> 4) & 15;
                self.patch[k].rr = d & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.request_update(i * 2 + k, UPDATE_EG);
                    }
                }
            }
            0x0e => {
                self.update_rhythm_mode();
                self.update_key_status();
            }
            0x0f => self.test_flag = data,
            0x10..=0x18 => {
                let ch = (reg - 0x10) as usize;
                self.set_fnumber(ch, (d + (u32::from(self.reg[0x20 + ch] & 1) << 8)) as u16);
            }
            0x20..=0x28 => {
                let ch = (reg - 0x20) as usize;
                self.set_fnumber(ch, (((d & 1) << 8) + u32::from(self.reg[0x10 + ch])) as u16);
                self.set_block(ch, (data >> 1) & 7);
                self.set_sus_flag(ch, (data >> 5) & 1 != 0);
                self.update_key_status();
            }
            0x30..=0x38 => {
                if self.reg[0x0e] & 32 != 0 && reg >= 0x36 {
                    match reg {
                        0x37 => self.set_slot_volume(7 * 2, (((d >> 4) & 15) << 2) as i32),
                        0x38 => self.set_slot_volume(8 * 2, (((d >> 4) & 15) << 2) as i32),
                        _ => {}
                    }
                } else {
                    self.set_patch((reg - 0x30) as usize, ((d >> 4) & 15) as usize);
                }
                self.set_volume((reg - 0x30) as usize, ((d & 15) << 2) as i32);
            }
            _ => {}
        }
    }

    /// 포트 쓰기 (`OPLL_writeIO`): 짝수 = 레지스터 번호, 홀수 = 값
    pub fn write_io(&mut self, port: u32, val: u8) {
        if port & 1 != 0 {
            self.write_reg(self.adr, val);
        } else {
            self.adr = u32::from(val);
        }
    }

    /// 표본 하나 (`OPLL_calc`): 49715 Hz
    pub fn calc(&mut self) -> i16 {
        while self.out_step > self.out_time {
            self.out_time += self.inp_step;
            self.update_output();
            self.mix_output();
        }
        self.out_time -= self.out_step;
        if let Some(c) = self.conv.as_mut() {
            self.mix_out = c.get();
        }
        self.mix_out
    }

    /// 선율 채널 `ch`(0~8)의 악기와 지금 음. 리듬 모드의 6~8 번은 음 없음
    pub fn line_voice(&self, ch: usize) -> (Voice, Note) {
        let ch = ch.min(8);
        let inst = self.reg[0x30 + ch] >> 4;
        let voice = if self.bank[ch] != 0 && inst != 0 { Voice::Bank(self.bank[ch], inst) } else { Voice::Inst(inst) };
        let r2 = self.reg[0x20 + ch];
        if r2 & 0x10 == 0 || self.rhythm_mode && ch >= 6 {
            return (voice, Note::Off);
        }
        let fnum = u64::from(self.reg[0x10 + ch]) | u64::from(r2 & 1) << 8;
        (voice, note_of((fnum * 49_716 * 1000) << ((r2 >> 1) & 7) >> 19))
    }

    /// 리듬에서 지금 누른 북 (비트 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH)
    pub fn line_rhythm(&self) -> Note {
        let r = self.reg[0x0E];
        let bits = (r >> 4 & 1) | (r >> 2 & 2) | (r & 4) | (r << 2 & 8) | (r << 4 & 16);
        if r & 0x20 == 0 || bits == 0 { Note::Off } else { Note::Drums(bits) }
    }

    /// 레지스터 64 개(마지막 쓴 값)
    pub fn regs(&self) -> &[u8; 0x40] {
        &self.reg
    }

    /// 레지스터 번호 래치 (아래 8비트)
    pub fn addr(&self) -> u8 {
        self.adr as u8
    }
}

/// 지수표 (출력: -4095..4095)
fn lookup_exp_table(i: u16) -> i16 {
    let t = (EXP_TABLE[usize::from((i & 0xff) ^ 0xff)] + 1024) as i16;
    let res = t >> ((i & 0x7f00) >> 8).min(15);
    (if i & 0x8000 != 0 { !res } else { res }) << 1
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
        crate::st_fields!(v, self; typ, patch, output, half_wave, pg_phase, pg_out, pg_keep, blk_fnum, fnum, blk, eg_state, volume, key_flag, sus_flag, tll, rks, eg_rate_h, eg_rate_l, eg_shift, eg_out, update_requests);
        v.leave();
    }
}

impl crate::state::Field for Opll {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; clk, rate, adr, out_step, inp_step, out_time, reg, test_flag, slot_key_status, rhythm_mode, eg_counter, pm_phase, am_phase, lfo_am, noise, short_noise, patch_number);
        crate::state::each(&mut self.slot, v, "slot");
        crate::state::each(&mut self.patch, v, "patch");
        crate::st_fields!(v, self; mask, ch_out, mix_out);
        v.leave();
    }
}


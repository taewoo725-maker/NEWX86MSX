// made in Kim.T.W. 수정일 : 2026-12-04
//! Nuked OPLL (YM2413) 1.0.2 의 Rust 이식 — 칩 박자(4 클록 = 한 걸음, 18 걸음 = 표본 하나)를 그대로 흉내낸다.
//!
//! 원본: <https://github.com/nukeykt/Nuked-OPLL> `opll.c`·`opll.h`
//! Copyright (C) 2019 Nuke.YKT — GNU General Public License, version 2 or (at your option) any later version.
//! Thanks (원본): siliconpr0n.org(digshadow, John McMaster): VRC VII decap and die shot.
//!
//! 이 앱은 YM2413 만 쓰므로 다른 칩 종류(VRC7·YM2413B·YMF281 …)의 갈래와 음색표는 옮기지 않았다.
//! 원본과 같은 값인지는 `testdata/nuked_ref_expected.txt`(C 원본으로 만든 걸음별 출력 해시, `tools/opll_ref`)로 시험한다.

mod tables;

use tables::{EXP, LOGSIN, PATCHES};

const EG_ATTACK: u8 = 0;
const EG_DECAY: u8 = 1;
const EG_SUSTAIN: u8 = 2;
const EG_RELEASE: u8 = 3;

const RM_BD0: u32 = 0;
const RM_HH: u32 = 1;
const RM_TOM: u32 = 2;
const RM_BD1: u32 = 3;
const RM_SD: u32 = 4;
const RM_TC: u32 = 5;
const PATCH_DRUM_0: u32 = 15;

const CH_OFFSET: [u8; 18] = [1, 2, 0, 1, 2, 3, 4, 5, 3, 4, 5, 6, 7, 8, 6, 7, 8, 0];
const PG_MULTI: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
const EG_STEPHI: [[u8; 4]; 4] = [[0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 1, 0], [1, 1, 1, 0]];
const EG_KSL: [i32; 16] = [0, 32, 40, 45, 48, 51, 53, 55, 56, 58, 59, 60, 61, 62, 63, 64];

/// 음색 하나 (`opll_patch_t`, 두 칸 값은 [모듈레이터, 캐리어])
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Patch {
    tl: u8,
    dc: u8,
    dm: u8,
    fb: u8,
    am: [u8; 2],
    vib: [u8; 2],
    et: [u8; 2],
    ksr: [u8; 2],
    multi: [u8; 2],
    ksl: [u8; 2],
    ar: [u8; 2],
    dr: [u8; 2],
    sl: [u8; 2],
    rr: [u8; 2],
}

/// 칩 상태 (`opll_t`)
#[derive(Clone, Debug, Default)]
struct Core {
    cycles: u32,
    write_data: u8,
    write_a: u8,
    write_d: u8,
    write_a_en: bool,
    write_d_en: bool,
    write_fm_address: bool,
    write_fm_data: bool,
    write_mode_address: u8,
    address: u8,
    data: u8,
    eg_counter_state: u8,
    eg_counter_state_prev: u8,
    eg_timer: u32,
    eg_timer_low_lock: u8,
    eg_timer_carry: u8,
    eg_timer_shift: u8,
    eg_timer_shift_lock: u8,
    eg_timer_shift_stop: u8,
    eg_state: [u8; 18],
    eg_level: [u8; 18],
    eg_kon: u8,
    eg_dokon: u32,
    eg_off: u8,
    eg_rate: u8,
    eg_maxrate: bool,
    eg_zerorate: bool,
    eg_inc_lo: u8,
    eg_inc_hi: u8,
    eg_rate_hi: u8,
    eg_sl: u16,
    eg_ksltl: u16,
    eg_out: u8,
    eg_silent: bool,
    pg_out: u16,
    pg_inc: u32,
    pg_phase: [u32; 18],
    pg_phase_next: u32,
    op_fb1: [i16; 9],
    op_fb2: [i16; 9],
    op_fbsum: i16,
    op_mod: i16,
    op_neg: u8,
    op_logsin: u16,
    op_exp_m: u16,
    op_exp_s: u16,
    ch_out: i16,
    ch_out_hh: i16,
    ch_out_tm: i16,
    ch_out_bd: i16,
    ch_out_sd: i16,
    ch_out_tc: i16,
    lfo_counter: u16,
    lfo_vib_counter: u8,
    lfo_am_counter: u16,
    lfo_am_step: u8,
    lfo_am_dir: u8,
    lfo_am_car: u8,
    lfo_am_out: u8,
    fnum: [u16; 9],
    block: [u8; 9],
    kon: [u8; 9],
    son: [u8; 9],
    vol: [u8; 9],
    inst: [u8; 9],
    rhythm: u8,
    testmode: u8,
    patch: Patch,
    c_tl: u8,
    c_dc: u8,
    c_dm: u8,
    c_fb: u8,
    c_am: u8,
    c_vib: u8,
    c_et: u8,
    c_ksr: u8,
    c_ksr_freq: u8,
    c_ksl_freq: u8,
    c_ksl_block: u8,
    c_multi: u8,
    c_ksl: u8,
    c_adrr: [u8; 3],
    c_sl: u8,
    c_fnum: u16,
    c_block: u16,
    rm_enable: i8,
    rm_noise: u32,
    rm_select: u32,
    rm_hh_bit2: u8,
    rm_hh_bit3: u8,
    rm_hh_bit7: u8,
    rm_hh_bit8: u8,
    rm_tc_bit3: u8,
    rm_tc_bit5: u8,
    output_m: i16,
    output_r: i16,
}

impl Core {
    /// `OPLL_Reset(chip, opll_type_ym2413)`
    fn reset(&mut self) {
        *self = Self::default();
        self.eg_state = [EG_RELEASE; 18];
        self.eg_level = [0x7f; 18];
        self.eg_out = 0x7f;
        self.rm_select = RM_TC + 1;
    }

    fn rm_has(&self, bit: u8) -> bool {
        (self.rm_enable as u8) & bit != 0
    }

    fn do_io(&mut self) {
        self.write_a_en = (self.write_a & 0x03) == 0x01;
        self.write_d_en = (self.write_d & 0x03) == 0x01;
        self.write_a <<= 1;
        self.write_d <<= 1;
    }

    fn do_mode_write(&mut self) {
        if self.write_mode_address & 0x10 == 0 || !self.write_d_en {
            return;
        }
        let slot = usize::from(self.write_mode_address & 0x01);
        let d = self.write_data;
        match self.write_mode_address & 0x0f {
            0x00 | 0x01 => {
                self.patch.multi[slot] = d & 0x0f;
                self.patch.ksr[slot] = (d >> 4) & 1;
                self.patch.et[slot] = (d >> 5) & 1;
                self.patch.vib[slot] = (d >> 6) & 1;
                self.patch.am[slot] = (d >> 7) & 1;
            }
            0x02 => {
                self.patch.ksl[0] = (d >> 6) & 3;
                self.patch.tl = d & 0x3f;
            }
            0x03 => {
                self.patch.ksl[1] = (d >> 6) & 3;
                self.patch.dc = (d >> 4) & 1;
                self.patch.dm = (d >> 3) & 1;
                self.patch.fb = d & 7;
            }
            0x04 | 0x05 => {
                self.patch.dr[slot] = d & 0x0f;
                self.patch.ar[slot] = (d >> 4) & 0x0f;
            }
            0x06 | 0x07 => {
                self.patch.rr[slot] = d & 0x0f;
                self.patch.sl[slot] = (d >> 4) & 0x0f;
            }
            0x0e => {
                self.rhythm = d & 0x3f;
                self.rm_enable = (((self.rm_enable as u8) & 0x7f) | ((self.rhythm << 2) & 0x80)) as i8;
            }
            0x0f => self.testmode = d & 0x0f,
            _ => {}
        }
    }

    fn do_reg_write(&mut self) {
        if self.write_a_en {
            if self.write_data & 0xc0 == 0 {
                self.write_fm_address = true;
                self.address = self.write_data;
            } else {
                self.write_fm_address = false;
            }
        }
        if self.write_fm_address && self.write_d_en {
            self.data = self.write_data;
        }
        if self.write_fm_data && !self.write_a_en && u32::from(self.address & 0x0f) == self.cycles && self.cycles < 16 {
            let ch = (self.cycles % 9) as usize;
            match self.address & 0xf0 {
                0x10 => self.fnum[ch] = (self.fnum[ch] & 0x100) | u16::from(self.data),
                0x20 => {
                    self.fnum[ch] = (self.fnum[ch] & 0xff) | (u16::from(self.data & 1) << 8);
                    self.block[ch] = (self.data >> 1) & 7;
                    self.kon[ch] = (self.data >> 4) & 1;
                    self.son[ch] = (self.data >> 5) & 1;
                }
                0x30 => {
                    self.vol[ch] = self.data & 0x0f;
                    self.inst[ch] = (self.data >> 4) & 0x0f;
                }
                _ => {}
            }
        }
        if self.write_a_en {
            self.write_fm_data = false;
        }
        if self.write_fm_address && self.write_d_en {
            self.write_fm_data = true;
        }
        if self.write_a_en {
            self.write_mode_address = if self.write_data & 0xf0 == 0 { 0x10 | (self.write_data & 0x0f) } else { 0 };
        }
    }

    /// 지금 걸음의 음색 (내장 음색·리듬 음색·사용자 음색)
    fn cur_patch(&self) -> &Patch {
        let instr = u32::from(self.inst[usize::from(CH_OFFSET[self.cycles as usize])]);
        if self.rm_select <= RM_TC {
            &PATCHES[(PATCH_DRUM_0 + self.rm_select) as usize]
        } else if instr > 0 {
            &PATCHES[(instr - 1) as usize]
        } else {
            &self.patch
        }
    }

    fn mcsel(&self) -> usize {
        (((self.cycles + 1) / 3) & 1) as usize
    }

    fn prepare_patch1(&mut self) {
        let m = self.mcsel();
        let ch = usize::from(CH_OFFSET[self.cycles as usize]);
        let p = *self.cur_patch();
        self.c_tl = if self.rm_select == RM_HH || self.rm_select == RM_TOM {
            self.inst[ch] << 2
        } else if m == 1 {
            self.vol[ch] << 2
        } else {
            p.tl
        };
        self.c_adrr = [p.ar[m], p.dr[m], p.rr[m]];
        self.c_et = p.et[m];
        self.c_ksr = p.ksr[m];
        self.c_ksl = p.ksl[m];
        self.c_ksr_freq = ((u16::from(self.block[ch]) << 1) | (self.fnum[ch] >> 8)) as u8;
        self.c_ksl_freq = (self.fnum[ch] >> 5) as u8;
        self.c_ksl_block = self.block[ch];
    }

    fn prepare_patch2(&mut self) {
        let m = self.mcsel();
        let ch = usize::from(CH_OFFSET[self.cycles as usize]);
        let p = *self.cur_patch();
        self.c_fnum = self.fnum[ch];
        self.c_block = u16::from(self.block[ch]);
        self.c_multi = p.multi[m];
        self.c_sl = p.sl[m];
        self.c_fb = p.fb;
        self.c_vib = p.vib[m];
        self.c_am = p.am[m];
        self.c_dc <<= 1;
        self.c_dm <<= 1;
        self.c_dc |= p.dc;
        self.c_dm |= p.dm;
    }

    fn phase_generate(&mut self) {
        let cy = self.cycles;
        self.pg_phase[((cy + 17) % 18) as usize] = self.pg_phase_next.wrapping_add(self.pg_inc);
        let ismod = if self.rm_has(0x40) && (cy == 13 || cy == 14) { false } else { ((cy + 3) / 3) & 1 != 0 };
        let phase = self.pg_phase[cy as usize];
        let keyon = self.testmode & 0x04 != 0 || (ismod && self.eg_dokon & 0x8000 != 0) || (!ismod && self.eg_dokon & 0x01 != 0);
        self.pg_phase_next = if keyon { 0 } else { phase };
        let bit = |n: u32| ((phase >> (n + 9)) & 1) as u8;
        if cy == 13 {
            self.rm_hh_bit2 = bit(2);
            self.rm_hh_bit3 = bit(3);
            self.rm_hh_bit7 = bit(7);
            self.rm_hh_bit8 = bit(8);
        } else if cy == 17 && self.rm_has(0x80) {
            self.rm_tc_bit3 = bit(3);
            self.rm_tc_bit5 = bit(5);
        }
        let plain = (phase >> 9) as u16;
        self.pg_out = if self.rm_has(0x80) {
            let rm_bit = || (self.rm_hh_bit2 ^ self.rm_hh_bit7) | (self.rm_hh_bit3 ^ self.rm_tc_bit5) | (self.rm_tc_bit3 ^ self.rm_tc_bit5);
            let noise = (self.rm_noise & 1) as u8;
            match cy {
                // HH
                13 => {
                    let b = rm_bit();
                    (u16::from(b) << 9) | if b ^ noise != 0 { 0xd0 } else { 0x34 }
                }
                // SD
                16 => (u16::from(self.rm_hh_bit8) << 9) | (u16::from(self.rm_hh_bit8 ^ noise) << 8),
                // TC
                17 => (u16::from(rm_bit()) << 9) | 0x100,
                _ => plain,
            }
        } else {
            plain
        };
    }

    fn phase_calc_increment(&mut self) {
        let mut freq = u32::from(self.c_fnum) << 1;
        if self.c_vib != 0 {
            match self.lfo_vib_counter {
                1 | 3 => freq = freq.wrapping_add(freq >> 8),
                2 => freq = freq.wrapping_add(freq >> 7),
                5 | 7 => freq = freq.wrapping_sub(freq >> 8),
                6 => freq = freq.wrapping_sub(freq >> 7),
                _ => {}
            }
        }
        freq = (freq << self.c_block) >> 1;
        self.pg_inc = freq.wrapping_mul(PG_MULTI[usize::from(self.c_multi)]) >> 1;
    }

    fn envelope_ksltl(&mut self) {
        let mut ksl = EG_KSL[usize::from(self.c_ksl_freq)] - ((8 - i32::from(self.c_ksl_block)) << 3);
        if ksl < 0 {
            ksl = 0;
        }
        ksl <<= 1;
        ksl = if self.c_ksl != 0 { ksl >> (3 - self.c_ksl) } else { 0 };
        self.eg_ksltl = (ksl + (i32::from(self.c_tl) << 1)) as u16;
    }

    fn envelope_output(&mut self) {
        let mut level = u32::from(self.eg_level[((self.cycles + 17) % 18) as usize]) + u32::from(self.eg_ksltl);
        if self.c_am != 0 {
            level += u32::from(self.lfo_am_out);
        }
        if level >= 128 {
            level = 127;
        }
        if self.testmode & 0x01 != 0 {
            level = 0;
        }
        self.eg_out = level as u8;
    }

    /// 감쇠 걸음 크기 (decay·sustain·release 공통)
    fn decay_step(&self) -> i32 {
        let hi = self.eg_rate_hi;
        let inc_hi = self.eg_inc_hi != 0;
        let prev = self.eg_counter_state_prev;
        let i0 = hi == 15 || (hi == 14 && inc_hi);
        let i1 = (hi == 14 && !inc_hi)
            || (hi == 13 && inc_hi)
            || (hi == 13 && !inc_hi && prev & 1 != 0)
            || (hi == 12 && inc_hi && prev & 1 != 0)
            || (hi == 12 && !inc_hi && prev & 3 == 3)
            || (self.eg_inc_lo != 0 && prev & 3 == 3);
        (i32::from(i0) << 1) | i32::from(i1)
    }

    fn envelope_generate(&mut self) {
        let cy = self.cycles;
        let mcsel = self.mcsel();

        // EG 타이머
        let timer_inc = if self.eg_counter_state & 3 != 3 {
            0
        } else if cy == 0 {
            1
        } else {
            self.eg_timer_carry
        };
        let timer_low = (self.eg_timer & 3) as u8;
        let timer_bit = ((self.eg_timer & 1) as u8) + timer_inc;
        self.eg_timer_carry = timer_bit >> 1;
        self.eg_timer = (u32::from(timer_bit & 1) << 17) | (self.eg_timer >> 1);
        if self.testmode & 0x08 != 0 {
            self.eg_timer &= 0x2ffff;
            self.eg_timer |= (u32::from(self.write_data) << (16 - 2)) & 0x10000;
        }
        if self.eg_timer_shift_stop == 0 && (self.eg_timer >> 16) & 1 != 0 {
            self.eg_timer_shift = cy as u8;
        }
        if cy == 0 && self.eg_counter_state_prev & 1 == 1 {
            self.eg_timer_low_lock = timer_low;
            self.eg_timer_shift_lock = self.eg_timer_shift;
            if self.eg_timer_shift_lock > 13 {
                self.eg_timer_shift_lock = 0;
            }
            self.eg_timer_shift = 0;
        }
        self.eg_timer_shift_stop |= ((self.eg_timer >> 16) & 1) as u8;
        if cy == 0 {
            self.eg_timer_shift_stop = 0;
        }
        self.eg_counter_state_prev = self.eg_counter_state;
        if cy == 17 {
            self.eg_counter_state = self.eg_counter_state.wrapping_add(1);
        }

        let prev_slot = ((cy + 16) % 18) as usize;
        let level = i32::from(self.eg_level[prev_slot]);
        let mut next_level = level;
        let zero = level == 0;
        self.eg_silent = level == 0x7f;

        if self.eg_state[prev_slot] != EG_ATTACK && self.eg_off & 2 != 0 && self.eg_dokon & 2 == 0 {
            next_level = 0x7f;
        }
        if self.eg_maxrate && self.eg_dokon & 2 != 0 {
            next_level = 0;
        }

        let state = self.eg_state[prev_slot];
        let mut next_state;
        let mut step = 0i32;
        let sl = i32::from(self.eg_sl);
        let may_decay = self.eg_off & 2 == 0 && self.eg_dokon & 2 == 0;
        match state {
            EG_ATTACK => {
                if !self.eg_maxrate && self.eg_kon & 2 != 0 && !zero {
                    let shift = if self.eg_rate_hi < 12 { i32::from(self.eg_inc_lo) } else { i32::from(self.eg_rate_hi) - 11 + i32::from(self.eg_inc_hi) };
                    if shift > 0 {
                        step = !level >> (5 - shift).max(0);
                    }
                }
                next_state = if zero { EG_DECAY } else { EG_ATTACK };
            }
            EG_DECAY => {
                if may_decay && (level >> 3) != sl {
                    step = self.decay_step();
                }
                next_state = if (level >> 3) == sl { EG_SUSTAIN } else { EG_DECAY };
            }
            _ => {
                if may_decay {
                    step = self.decay_step();
                }
                next_state = state;
            }
        }
        if self.eg_kon & 2 == 0 {
            next_state = EG_RELEASE;
        }
        if self.eg_dokon & 2 != 0 {
            next_state = EG_ATTACK;
        }

        self.eg_level[prev_slot] = (next_level + step) as u8;
        self.eg_state[prev_slot] = next_state;

        let rate_hi = self.eg_rate >> 2;
        let rate_lo = self.eg_rate & 3;
        self.eg_inc_hi = EG_STEPHI[usize::from(rate_lo)][usize::from(self.eg_timer_low_lock)];
        let sum = (self.eg_timer_shift_lock.wrapping_add(rate_hi)) & 0x0f;
        self.eg_inc_lo = 0;
        if rate_hi < 12 && !self.eg_zerorate {
            match sum {
                12 => self.eg_inc_lo = 1,
                13 => self.eg_inc_lo = (rate_lo >> 1) & 1,
                14 => self.eg_inc_lo = rate_lo & 1,
                _ => {}
            }
        }
        self.eg_maxrate = rate_hi == 0x0f;
        self.eg_rate_hi = rate_hi;

        let ch = usize::from(CH_OFFSET[cy as usize]);
        self.eg_kon <<= 1;
        self.eg_kon |= self.kon[ch];
        self.eg_off <<= 1;
        self.eg_off |= u8::from((self.eg_level[cy as usize] >> 2) == 0x1f);
        match self.rm_select {
            RM_BD0 | RM_BD1 => self.eg_kon |= (self.rhythm >> 4) & 1,
            RM_SD => self.eg_kon |= (self.rhythm >> 3) & 1,
            RM_TOM => self.eg_kon |= (self.rhythm >> 2) & 1,
            RM_TC => self.eg_kon |= (self.rhythm >> 1) & 1,
            RM_HH => self.eg_kon |= self.rhythm & 1,
            _ => {}
        }

        // 속도 계산
        let mut rate = 0u8;
        self.eg_dokon <<= 1;
        let mut state_rate = self.eg_state[cy as usize];
        if state_rate == EG_RELEASE && self.eg_kon & 1 != 0 && self.eg_off & 1 != 0 {
            state_rate = EG_ATTACK;
            self.eg_dokon |= 1;
        }
        match state_rate {
            EG_ATTACK => rate = self.c_adrr[0],
            EG_DECAY => rate = self.c_adrr[1],
            EG_SUSTAIN => {
                if self.c_et == 0 {
                    rate = self.c_adrr[2];
                }
            }
            EG_RELEASE => rate = if self.son[ch] != 0 { 5 } else { self.c_adrr[2] },
            _ => {}
        }
        if self.eg_kon & 1 == 0 && mcsel == 0 && self.rm_select != RM_TOM && self.rm_select != RM_HH {
            rate = 0;
        }
        if self.eg_kon & 1 != 0 && self.eg_state[cy as usize] == EG_RELEASE && self.eg_off & 1 == 0 {
            rate = 12;
        }
        if self.eg_kon & 1 == 0 && self.son[ch] == 0 && mcsel == 1 && self.c_et == 0 {
            rate = 7;
        }
        self.eg_zerorate = rate == 0;
        let mut ksr = self.c_ksr_freq;
        if self.c_ksr == 0 {
            ksr >>= 2;
        }
        self.eg_rate = (rate << 2).wrapping_add(ksr);
        if self.eg_rate & 0x40 != 0 {
            self.eg_rate = 0x3c | (ksr & 3);
        }
        self.eg_sl = u16::from(self.c_sl);
    }

    fn channel(&mut self) {
        let mut ch_out = self.ch_out;
        let ismod = (self.cycles / 3) & 1 != 0;
        let mute_m = ismod || (self.rm_has(0x40) && (self.cycles + 15) % 18 >= 12);
        // TODO(원본): 리듬 출력 자리는 정확하지 않을 수 있음
        let mute_r = !(self.rm_has(0x40) && matches!(self.cycles, 16 | 17 | 0 | 1 | 2 | 3 | 4 | 5 | 9 | 10));
        let mut sign = ch_out >> 8;
        if ch_out >= 0 {
            ch_out = ch_out.wrapping_add(1);
            sign += 1;
        }
        self.output_m = if mute_m { sign } else { ch_out };
        self.output_r = if mute_r { sign } else { ch_out };
    }

    fn operator(&mut self) {
        let cy = self.cycles;
        let ismod1 = if self.rm_has(0x80) && (cy == 15 || cy == 16) { false } else { ((cy + 1) / 3) & 1 != 0 };
        let ismod2 = if self.rm_has(0x40) && (cy == 13 || cy == 14) { false } else { ((cy + 3) / 3) & 1 != 0 };
        let ismod3 = if self.rm_has(0x40) && (cy == 16 || cy == 17) { false } else { (cy / 3) & 1 != 0 };

        let mut op_mod = 0u32;
        if ismod3 {
            op_mod |= (i32::from(self.op_mod) << 1) as u32;
        }
        if ismod2 && self.c_fb != 0 {
            op_mod |= (i32::from(self.op_fbsum) >> (7 - self.c_fb)) as u32;
        }
        let mut exp_shift = self.op_exp_s;
        let wave_bit = if ismod1 { self.c_dm } else { self.c_dc };
        if self.eg_silent || (self.op_neg & 2 != 0 && wave_bit & 4 != 0) {
            exp_shift |= 12;
        }
        let mut output = (self.op_exp_m >> exp_shift) as i16;
        if !self.eg_silent && self.op_neg & 2 != 0 {
            output = !output;
        }
        let mut level = u32::from(self.op_logsin) + (u32::from(self.eg_out) << 4);
        if level >= 4096 {
            level = 4095;
        }
        self.op_exp_m = EXP[(level & 0xff) as usize];
        self.op_exp_s = (level >> 8) as u16;

        let mut phase = op_mod.wrapping_add(u32::from(self.pg_out)) & 0x3ff;
        if phase & 0x100 != 0 {
            phase ^= 0xff;
        }
        self.op_logsin = LOGSIN[(phase & 0xff) as usize];
        self.op_neg <<= 1;
        self.op_neg |= (phase >> 9) as u8;
        let fb = ((cy + 3) % 9) as usize;
        self.op_fbsum = ((i32::from(self.op_fb1[fb]) + i32::from(self.op_fb2[fb])) >> 1) as i16;

        if ismod1 {
            let c = (cy % 9) as usize;
            self.op_fb2[c] = self.op_fb1[c];
            self.op_fb1[c] = output;
        }
        self.op_mod = output & 0x1ff;

        let mut routput = match cy {
            2 => self.ch_out_hh,
            3 => self.ch_out_tm,
            4 => self.ch_out_bd,
            8 => self.ch_out_sd,
            9 => self.ch_out_tc,
            _ => 0, // TODO(원본): 정확하지 않을 수 있음
        };
        match cy {
            15 => self.ch_out_hh = output >> 3,
            16 => self.ch_out_tm = output >> 3,
            17 => self.ch_out_bd = output >> 3,
            0 => self.ch_out_sd = output >> 3,
            1 => self.ch_out_tc = output >> 3,
            _ => {}
        }
        if !self.rm_has(0x80) {
            routput = 0;
        }
        self.ch_out = if ismod1 { routput } else { output >> 3 };
    }

    fn do_rhythm(&mut self) {
        let mut nbit = (self.rm_noise ^ (self.rm_noise >> 14)) & 1;
        nbit |= u32::from(self.rm_noise == 0) | u32::from((self.testmode >> 1) & 1);
        self.rm_noise = (nbit << 22) | (self.rm_noise >> 1);
    }

    fn do_lfo(&mut self) {
        let cy = self.cycles;
        if cy == 17 {
            let mut vib_step = ((u32::from(self.lfo_counter & 0x3ff) + 1) >> 10) as u8;
            self.lfo_am_step = ((u32::from(self.lfo_counter & 0x3f) + 1) >> 6) as u8;
            vib_step |= (self.testmode >> 3) & 1;
            self.lfo_vib_counter = self.lfo_vib_counter.wrapping_add(vib_step) & 7;
            self.lfo_counter = self.lfo_counter.wrapping_add(1);
        }
        let mut am_inc = 0u8;
        if (self.lfo_am_step != 0 || self.testmode & 0x08 != 0) && cy < 9 {
            am_inc = self.lfo_am_dir | u8::from(cy == 0);
        }
        if cy >= 9 {
            self.lfo_am_car = 0;
        }
        if cy == 0 {
            if self.lfo_am_dir != 0 && self.lfo_am_counter & 0x7f == 0 {
                self.lfo_am_dir = 0;
            } else if self.lfo_am_dir == 0 && self.lfo_am_counter & 0x69 == 0x69 {
                self.lfo_am_dir = 1;
            }
        }
        let mut am_bit = (self.lfo_am_counter & 1) as u8;
        am_bit += am_inc + self.lfo_am_car;
        self.lfo_am_car = am_bit >> 1;
        am_bit &= 1;
        self.lfo_am_counter = (u16::from(am_bit) << 8) | (self.lfo_am_counter >> 1);
        if self.testmode & 0x02 != 0 {
            self.lfo_vib_counter = 0;
            self.lfo_counter = 0;
            self.lfo_am_dir = 0;
            self.lfo_am_counter &= 0xff;
        }
    }

    /// `OPLL_Clock`: 한 걸음 (멜로디, 리듬 출력)
    fn clock(&mut self) -> (i16, i16) {
        let out = (self.output_m, self.output_r);
        if self.cycles == 0 {
            self.lfo_am_out = ((self.lfo_am_counter >> 3) & 0x0f) as u8;
        }
        self.rm_enable >>= 1; // 부호 있는 밀기 (원본 int8_t)
        self.do_mode_write();
        self.rm_select += 1;
        if self.rm_select > RM_TC {
            self.rm_select = RM_TC + 1;
        }
        if self.cycles == 11 && (self.rm_enable as u8) & 0x80 == 0x80 {
            self.rm_select = RM_BD0;
        }
        self.prepare_patch1();
        self.channel();
        self.phase_generate();
        self.operator();
        self.phase_calc_increment();
        self.envelope_output();
        self.envelope_ksltl();
        self.envelope_generate();
        self.do_lfo();
        self.do_rhythm();
        self.prepare_patch2();
        self.do_reg_write();
        self.do_io();
        self.cycles = (self.cycles + 1) % 18;
        out
    }

    /// `OPLL_Write`
    fn write(&mut self, port: u32, data: u8) {
        self.write_data = data;
        if port & 1 != 0 {
            self.write_d |= 1;
        } else {
            self.write_a |= 1;
        }
    }
}

/// 번호 쓰기 뒤·값 쓰기 뒤에 실기가 필요로 하는 시간 (걸음 = 4 클록: 12·84 클록)
const WAIT_ADDR: u8 = 3;
const WAIT_DATA: u8 = 21;
/// 쓰기 대기 줄 길이 (2 의 거듭제곱). 한 프레임(약 15000 걸음)에 소화할 수 있는 쓰기보다 넉넉함
const QUEUE: usize = 2048;
/// 아무 소리도 없을 때 18 걸음 출력의 합 (DAC 의 치우침 — 빼서 0 으로)
const SILENCE: i32 = 36;

/// 쓰기 대기 줄을 가진 Nuked OPLL. 쓰기는 줄에 서고 [`NukedOpll::calc`] 가 걸음을 돌며 실기 간격대로 칩에 넣는다
#[derive(Clone, Debug)]
pub struct NukedOpll {
    chip: Core,
    /// 비트 8 = 값 포트
    queue: [u16; QUEUE],
    head: u16,
    len: u16,
    wait: u8,
    /// 직전 표본에서 줄 음량을 곱하기 전 값이 0 이 아니었나 (줄을 꺼서 조용한 것과 진짜 조용함 가르기)
    live: bool,
}

/// 걸음(한 표본 18 개) 가운데 이 자리의 가락 출력이 어느 줄인가 (`None` = 줄이 아님). 줄 번호는 [`crate::opll::Opll`] 의 출력 14 개와 같음
const MELODY_LINE: [Option<u8>; 18] = [None, Some(6), Some(7), Some(8), None, None, None, Some(0), Some(1), Some(2), None, None, None, Some(3), Some(4), Some(5), None, None];
/// 리듬 출력 자리: 9 BD · 10 HH · 11 SD · 12 TOM · 13 CYM
const RHYTHM_LINE: [Option<u8>; 18] = [Some(12), Some(9), Some(11), Some(10), Some(9), Some(12), Some(11), None, None, None, Some(13), Some(10), None, None, None, None, None, Some(9)];

impl Default for NukedOpll {
    fn default() -> Self {
        Self::new()
    }
}

impl NukedOpll {
    pub fn new() -> Self {
        let mut s = Self { chip: Core::default(), queue: [0; QUEUE], head: 0, len: 0, wait: 0, live: false };
        s.reset();
        s
    }

    pub fn reset(&mut self) {
        self.chip.reset();
        self.head = 0;
        self.len = 0;
        self.wait = 0;
    }

    pub fn write_io(&mut self, port: u32, val: u8) {
        // 줄이 차면(소리를 끈 채 쓰기가 몰릴 때) 소리를 버리며 칩을 돌려 자리를 만든다 — 쓰기는 잃지 않음
        while usize::from(self.len) == QUEUE {
            self.step();
        }
        let at = (usize::from(self.head) + usize::from(self.len)) % QUEUE;
        self.queue[at] = u16::from(val) | (u16::from(port & 1 != 0) << 8);
        self.len += 1;
    }

    /// 쓰기 줄을 한 걸음 처리하고 칩을 한 걸음 돌림 → (가락, 리듬) 출력
    fn step_pair(&mut self) -> (i16, i16) {
        if self.wait > 0 {
            self.wait -= 1;
        } else if self.len > 0 {
            let w = self.queue[usize::from(self.head)];
            self.head = ((usize::from(self.head) + 1) % QUEUE) as u16;
            self.len -= 1;
            let port = u32::from(w >> 8);
            self.chip.write(port, w as u8);
            self.wait = if port != 0 { WAIT_DATA } else { WAIT_ADDR } - 1;
        }
        self.chip.clock()
    }

    fn step(&mut self) -> i32 {
        let (m, r) = self.step_pair();
        i32::from(m) + i32::from(r)
    }

    /// 지난 표본에 (줄 음량을 곱하기 전) 소리가 있었나
    pub fn live(&self) -> bool {
        self.live
    }

    /// 표본 하나 (clk/72 Hz). 크기는 emu2413 에 맞춤 (칸 하나 ±255 → ±2040)
    pub fn calc(&mut self) -> i16 {
        let mut sum = 0i32;
        for _ in 0..18 {
            sum += self.step();
        }
        self.live = sum != SILENCE;
        crate::sat_i16((sum - SILENCE) * 8)
    }

    /// [`NukedOpll::calc`] 에 줄마다 음량·파형을 더한 것 (세부 믹서). 모두 켜짐·100 이면 값이 같음.
    /// 자리마다 쉬는 값(1)에서 벗어난 만큼에 음량을 곱한다 — 끄면 그 자리는 아무것도 안 낼 때와 같음
    pub fn calc_lines(&mut self, lines: &mut crate::lines::Lines<14>) -> i16 {
        if !lines.cut() && !lines.watching() {
            return self.calc();
        }
        let (mut sum, mut raw) = (0i32, 0i32);
        let mut one = [0i32; 14];
        for _ in 0..18 {
            let at = self.chip.cycles as usize % 18;
            let (m, r) = self.step_pair();
            for (v, line) in [(i32::from(m), MELODY_LINE[at]), (i32::from(r), RHYTHM_LINE[at])] {
                raw += v;
                sum += match line {
                    Some(l) => {
                        let d = lines.gain(usize::from(l), v - 1);
                        one[usize::from(l)] += d;
                        1 + d
                    }
                    None => v,
                };
            }
        }
        if lines.watching() {
            for (i, &v) in one.iter().enumerate() {
                lines.tap(i, v * 8 * 6);
            }
        }
        self.live = raw != SILENCE;
        crate::sat_i16((sum - SILENCE) * 8)
    }
}


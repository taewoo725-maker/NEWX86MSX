// made in Kim.T.W. 수정일 : 2026-12-10
//! 명령 실행 시간표 (원본 `timing.cpp`, `timing.hpp`; H8/500 프로그래밍 설명서 2.6, H8/510 설명서 부록 A.4).
//!
//! 한 명령의 상태 수 = 기본(표 A-7) + 홀수 주소 보정(표 A-8) + 가져오기 느린 버스 보정 + 피연산자 느린 버스 보정 + 대기 상태.
//! 기본값은 모두 "16비트 버스, 2상태 접근"을 가정한 값이다.

use super::decode::{ea_is_memory, flags::*, DecodedInsn, EaMode, Op, Size};

/// 버스 접근 종류 (칸마다 따로 정한다). 주소 범위의 폭과 접근 상태 수를 나타낸다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum BusClass {
    /// 16비트 버스, 2상태 (온칩 RAM/ROM, H8/510 의 2상태 바깥 영역)
    W16S2 = 0,
    /// 16비트 버스, 3상태
    W16S3 = 1,
    /// 8비트 버스, 2상태
    W8S2 = 2,
    /// 8비트 버스, 3상태 (온칩 레지스터 영역, H8/532 바깥 영역)
    W8S3 = 3,
}

impl BusClass {
    pub const fn from_u8(v: u8) -> BusClass {
        match v & 3 {
            0 => BusClass::W16S2,
            1 => BusClass::W16S3,
            2 => BusClass::W8S2,
            _ => BusClass::W8S3,
        }
    }
}

#[inline]
pub const fn bus_is_16bit(c: BusClass) -> bool {
    matches!(c, BusClass::W16S2 | BusClass::W16S3)
}

/// 기본 시간: (상태 수, 메모리 피연산자 바이트 수 I, 가져오는 명령 바이트 J+K).
#[derive(Clone, Copy, Default)]
pub struct BaseTiming {
    pub states: u8,
    pub i: u8,
    pub jk: u8,
}

/// 시간표 줄을 고르는 실행 조건.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExecCond {
    Normal,
    BranchTaken,
    BranchNotTaken,
    ScbMinus1,
    DivZero,
    DivOverflow,
}

pub const fn fetch_bus_cycles(c: BusClass, jk: u32) -> u32 {
    if bus_is_16bit(c) {
        jk.div_ceil(2)
    } else {
        jk
    }
}

pub const fn fetch_penalty(c: BusClass, jk: u32) -> u32 {
    match c {
        BusClass::W16S2 => 0,
        BusClass::W16S3 => jk / 2,
        BusClass::W8S2 => jk,
        BusClass::W8S3 => 2 * jk,
    }
}

/// 피연산자 I 바이트를 클래스 `c` 에서 접근할 때 더 드는 상태 수.
pub const fn operand_penalty(c: BusClass, i: u32, word: bool) -> u32 {
    match c {
        BusClass::W16S2 => 0,
        BusClass::W16S3 => {
            if word {
                i / 2
            } else {
                i
            }
        }
        BusClass::W8S2 => {
            if word {
                i
            } else {
                0
            }
        }
        BusClass::W8S3 => {
            if word {
                2 * i
            } else {
                i
            }
        }
    }
}

/// I 바이트가 만드는 버스 주기 수 (대기 상태 계산용).
pub const fn operand_bus_cycles(c: BusClass, i: u32, word: bool) -> u32 {
    if word && bus_is_16bit(c) {
        i.div_ceil(2)
    } else {
        i
    }
}

/// 표 A-7 의 한 줄 (일반 형식). 열: Rn @Rn @(d:8,Rn) @(d:16,Rn) @-Rn @Rn+ @aa:8 @aa:16 #xx:8 #xx:16. 0 은 없는 방식.
struct Row {
    i: u8,
    jk: u8,
    c: [u8; 10],
}

const fn row(i: u8, jk: u8, c: [u8; 10]) -> Row {
    Row { i, jk, c }
}

const ALU_B: Row = row(1, 1, [2, 5, 5, 6, 5, 6, 5, 6, 3, 0]);
const ALU_W: Row = row(2, 1, [2, 5, 5, 6, 5, 6, 5, 6, 0, 4]);
const ADDS_B: Row = row(1, 1, [3, 5, 5, 6, 5, 6, 5, 6, 3, 0]);
const ADDS_W: Row = row(2, 1, [3, 5, 5, 6, 5, 6, 5, 6, 0, 4]);
const RMW_B: Row = row(2, 1, [2, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const RMW_W: Row = row(4, 1, [2, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const BITMOD_B: Row = row(2, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const BITMOD_W: Row = row(4, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const BTST_B: Row = row(1, 1, [3, 5, 5, 6, 5, 6, 5, 6, 0, 0]);
const BTST_W: Row = row(2, 1, [3, 5, 5, 6, 5, 6, 5, 6, 0, 0]);
const CLR_B: Row = row(1, 1, [2, 5, 5, 6, 5, 6, 5, 6, 0, 0]);
const CLR_W: Row = row(2, 1, [2, 5, 5, 6, 5, 6, 5, 6, 0, 0]);
const CMP_IMM8: Row = row(1, 2, [0, 6, 6, 7, 6, 7, 6, 7, 0, 0]);
const CMP_IMM16: Row = row(2, 3, [0, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const MOV_IMM8: Row = row(1, 2, [0, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const MOV_IMM16: Row = row(2, 3, [0, 8, 8, 9, 8, 9, 8, 9, 0, 0]);
const DIV_B: Row = row(1, 1, [20, 23, 23, 24, 23, 24, 23, 24, 21, 0]);
const DIV_W: Row = row(2, 1, [26, 29, 29, 30, 29, 30, 29, 30, 0, 28]);
const DIVZ_B_MIN: Row = row(6, 1, [20, 23, 23, 24, 23, 24, 23, 24, 21, 0]);
const DIVZ_B_MAX: Row = row(10, 1, [25, 28, 28, 29, 28, 29, 28, 29, 26, 0]);
const DIVZ_W_MIN: Row = row(6, 1, [20, 23, 23, 24, 23, 24, 23, 24, 0, 27]);
const DIVZ_W_MAX: Row = row(10, 1, [25, 28, 28, 29, 28, 29, 28, 29, 0, 32]);
const DIVOVF_B: Row = row(1, 1, [8, 11, 11, 12, 11, 12, 11, 12, 9, 0]);
const DIVOVF_W: Row = row(2, 1, [8, 11, 11, 12, 11, 12, 11, 12, 0, 10]);
const LDC_B: Row = row(1, 1, [3, 6, 6, 7, 6, 7, 6, 7, 4, 0]);
const LDC_W: Row = row(2, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 6]);
const MOVPE: Row = row(0, 2, [0, 13, 13, 14, 13, 13, 13, 14, 0, 0]);
const MUL_B: Row = row(1, 1, [16, 19, 19, 20, 19, 20, 19, 20, 18, 0]);
const MUL_W: Row = row(2, 1, [23, 25, 25, 26, 25, 26, 25, 26, 0, 25]);
const STC_B: Row = row(1, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const STC_W: Row = row(2, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const TAS: Row = row(2, 1, [4, 7, 7, 8, 7, 8, 7, 8, 0, 0]);
const CTL_IMM: Row = row(0, 1, [0, 0, 0, 0, 0, 0, 0, 0, 5, 9]);
const CMP_E: Row = row(0, 0, [0, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
const CMP_I: Row = row(0, 0, [0, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
const MOV_E: Row = row(0, 0, [0, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
const MOV_I: Row = row(0, 0, [0, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
const MOVL_S_B: Row = row(1, 0, [0, 0, 0, 0, 0, 0, 5, 0, 0, 0]);
const MOVL_S_W: Row = row(2, 0, [0, 0, 0, 0, 0, 0, 5, 0, 0, 0]);
const MOVF_B: Row = row(1, 0, [0, 0, 5, 0, 0, 0, 0, 0, 0, 0]);
const MOVF_W: Row = row(2, 0, [0, 0, 5, 0, 0, 0, 0, 0, 0, 0]);
const DADD_DSUB: Row = row(0, 2, [4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
const EXT: Row = row(0, 1, [3, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
const XCH: Row = row(0, 1, [4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

/// 표의 열 번호 (없으면 -1).
fn ea_column(d: &DecodedInsn) -> i32 {
    match d.ea {
        EaMode::Reg => 0,
        EaMode::RegInd => 1,
        EaMode::Disp8 => 2,
        EaMode::Disp16 => 3,
        EaMode::PreDec => 4,
        EaMode::PostInc => 5,
        EaMode::Abs8 => 6,
        EaMode::Abs16 => 7,
        EaMode::Imm => {
            if d.size == Size::Word {
                9
            } else {
                8
            }
        }
        _ => -1,
    }
}

/// EA 부분이 차지하는 바이트 수 J (열마다).
const K_J: [u8; 10] = [1, 1, 2, 3, 1, 1, 2, 3, 2, 3];

fn from_row(r: &Row, d: &DecodedInsn) -> BaseTiming {
    let col = ea_column(d);
    BaseTiming {
        i: r.i,
        jk: r.jk + if col >= 0 { K_J[col as usize] } else { 0 },
        states: if col >= 0 { r.c[col as usize] } else { 0 },
    }
}

const fn bt(states: u8, i: u8, jk: u8) -> BaseTiming {
    BaseTiming { states, i, jk }
}

/// 기본 시간을 구한다.
pub fn base_timing(d: &DecodedInsn, max_mode: bool, cond: ExecCond, n_regs: u8) -> BaseTiming {
    let w = d.size == Size::Word;
    match d.op {
        Op::Mov => {
            if d.has(SHORT) {
                if d.ea == EaMode::Imm {
                    return from_row(if w { &MOV_I } else { &MOV_E }, d);
                }
                if d.ea == EaMode::Abs8 {
                    return from_row(if w { &MOVL_S_W } else { &MOVL_S_B }, d);
                }
                return from_row(if w { &MOVF_W } else { &MOVF_B }, d);
            }
            if d.has(IMM_SRC) {
                return from_row(if d.has(IMM8) { &MOV_IMM8 } else { &MOV_IMM16 }, d);
            }
            from_row(if w { &ALU_W } else { &ALU_B }, d)
        }
        Op::Cmp => {
            if d.has(SHORT) {
                return from_row(if w { &CMP_I } else { &CMP_E }, d);
            }
            if d.has(IMM_SRC) {
                return from_row(if d.has(IMM8) { &CMP_IMM8 } else { &CMP_IMM16 }, d);
            }
            from_row(if w { &ALU_W } else { &ALU_B }, d)
        }
        Op::Add | Op::Sub | Op::And | Op::Or | Op::Xor | Op::Addx | Op::Subx => from_row(if w { &ALU_W } else { &ALU_B }, d),
        Op::Adds | Op::Subs => from_row(if w { &ADDS_W } else { &ADDS_B }, d),
        Op::AddQ
        | Op::Neg
        | Op::Not
        | Op::Shal
        | Op::Shar
        | Op::Shll
        | Op::Shlr
        | Op::Rotl
        | Op::Rotr
        | Op::Rotxl
        | Op::Rotxr => from_row(if w { &RMW_W } else { &RMW_B }, d),
        Op::Bset | Op::Bclr | Op::Bnot => from_row(if w { &BITMOD_W } else { &BITMOD_B }, d),
        Op::Btst => from_row(if w { &BTST_W } else { &BTST_B }, d),
        Op::Clr | Op::Tst => from_row(if w { &CLR_W } else { &CLR_B }, d),
        Op::Tas => from_row(&TAS, d),
        Op::Mulxu => from_row(if w { &MUL_W } else { &MUL_B }, d),
        Op::Divxu => {
            if cond == ExecCond::DivOverflow {
                return from_row(if w { &DIVOVF_W } else { &DIVOVF_B }, d);
            }
            if cond == ExecCond::DivZero {
                let r = if w {
                    if max_mode {
                        &DIVZ_W_MAX
                    } else {
                        &DIVZ_W_MIN
                    }
                } else if max_mode {
                    &DIVZ_B_MAX
                } else {
                    &DIVZ_B_MIN
                };
                let mut t = from_row(r, d);
                if ea_is_memory(d.ea) {
                    t.i += if w { 2 } else { 1 };
                }
                return t;
            }
            from_row(if w { &DIV_W } else { &DIV_B }, d)
        }
        Op::Ldc => from_row(if w { &LDC_W } else { &LDC_B }, d),
        Op::Stc => from_row(if w { &STC_W } else { &STC_B }, d),
        Op::Andc | Op::Orc | Op::Xorc => from_row(&CTL_IMM, d),
        Op::MovFpe | Op::MovTpe => from_row(&MOVPE, d),
        Op::Dadd | Op::Dsub => from_row(&DADD_DSUB, d),
        Op::Exts | Op::Extu | Op::Swap => from_row(&EXT, d),
        Op::Xch => from_row(&XCH, d),

        Op::Bcc => {
            if d.ea == EaMode::PcRel8 {
                if cond == ExecCond::BranchTaken {
                    bt(7, 0, 5)
                } else {
                    bt(3, 0, 2)
                }
            } else if cond == ExecCond::BranchTaken {
                bt(7, 0, 6)
            } else {
                bt(3, 0, 3)
            }
        }
        Op::Bsr => {
            if d.ea == EaMode::PcRel8 {
                bt(9, 2, 4)
            } else {
                bt(9, 2, 5)
            }
        }
        Op::Jmp => match d.ea {
            EaMode::Abs16 => bt(7, 0, 5),
            EaMode::RegInd => bt(6, 0, 5),
            EaMode::Disp8 => bt(7, 0, 5),
            _ => bt(8, 0, 6),
        },
        Op::Jsr => match d.ea {
            EaMode::Abs16 | EaMode::RegInd | EaMode::Disp8 => bt(9, 2, 5),
            _ => bt(10, 2, 6),
        },
        Op::Ldm => bt(6 + 4 * n_regs, 2 * n_regs, 2),
        Op::Stm => bt(6 + 3 * n_regs, 2 * n_regs, 2),
        Op::Link => {
            if d.has(IMM8) {
                bt(6, 2, 2)
            } else {
                bt(7, 2, 3)
            }
        }
        Op::Nop => bt(2, 0, 1),
        Op::Rtd => {
            if d.has(IMM8) {
                bt(9, 2, 4)
            } else {
                bt(9, 2, 5)
            }
        }
        Op::Rte => {
            if max_mode {
                bt(15, 6, 4)
            } else {
                bt(13, 4, 4)
            }
        }
        Op::Rts => bt(8, 2, 4),
        Op::Scb => match cond {
            ExecCond::BranchTaken => bt(8, 0, 6),
            ExecCond::ScbMinus1 => bt(4, 0, 3),
            _ => bt(3, 0, 3),
        },
        Op::Sleep => bt(2, 0, 0),
        Op::Trapa => {
            if max_mode {
                bt(22, 10, 4)
            } else {
                bt(17, 6, 4)
            }
        }
        Op::TrapVs => {
            if cond != ExecCond::BranchTaken {
                bt(3, 0, 1)
            } else if max_mode {
                bt(23, 10, 4)
            } else {
                bt(18, 6, 4)
            }
        }
        Op::Unlk => bt(5, 2, 1),
        Op::Pjmp => {
            if d.ea == EaMode::Abs24 {
                bt(9, 0, 6)
            } else {
                bt(8, 0, 5)
            }
        }
        Op::Pjsr => {
            if d.ea == EaMode::Abs24 {
                bt(15, 4, 6)
            } else {
                bt(13, 4, 5)
            }
        }
        Op::Prts => bt(12, 4, 5),
        Op::Prtd => {
            if d.has(IMM8) {
                bt(13, 4, 5)
            } else {
                bt(13, 4, 6)
            }
        }
        Op::Invalid | Op::NoExec => bt(0, 0, 0),
    }
}

/// 표 A-8: 명령이 홀수 주소에서 시작하는지에 따른 보정 (16비트 버스로 가져올 때만).
pub fn parity_adjustment(d: &DecodedInsn, odd_start: bool, cond: ExecCond) -> u32 {
    match d.op {
        Op::Bsr
        | Op::Jmp
        | Op::Jsr
        | Op::Rts
        | Op::Rtd
        | Op::Rte
        | Op::Trapa
        | Op::Pjmp
        | Op::Pjsr
        | Op::Prts
        | Op::Prtd => odd_start as u32,
        Op::Bcc | Op::Scb | Op::TrapVs => (cond == ExecCond::BranchTaken && odd_start) as u32,
        Op::MovFpe | Op::MovTpe => 1,
        Op::Mov if d.has(IMM_SRC) && !d.has(SHORT) => {
            if d.has(IMM8) {
                return 1;
            }
            const EVEN: [u8; 8] = [0, 2, 0, 2, 2, 2, 0, 2];
            const ODD: [u8; 8] = [0, 0, 2, 0, 0, 0, 2, 0];
            let col = ea_column(d);
            if !(0..=7).contains(&col) {
                return 0;
            }
            (if odd_start { ODD[col as usize] } else { EVEN[col as usize] }) as u32
        }
        _ => {
            const EVEN: [u8; 10] = [0, 1, 0, 1, 1, 1, 0, 1, 0, 0];
            const ODD: [u8; 10] = [0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
            let col = ea_column(d);
            if col < 0 {
                return 0;
            }
            (if odd_start { ODD[col as usize] } else { EVEN[col as usize] }) as u32
        }
    }
}

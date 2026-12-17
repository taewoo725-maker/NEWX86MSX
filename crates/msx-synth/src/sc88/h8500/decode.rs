// made in Kim.T.W. 수정일 : 2026-12-10
//! H8/500 명령 해독기 (원본 `decode.hpp`).
//!
//! 바이트 몇 개를 보고 `DecodedInsn` 하나로 바꾼다. 같은 바이트면 늘 같은 결과라서 CPU 가 주소별로 담아 둔다.
//! 형식은 두 가지다.
//! - 일반 형식: `<EA 바이트> [EA 덧붙임] <OP 바이트> [OP 덧붙임]`
//! - 특수 형식: `<OP 바이트> [변위·숫자]` (분기, 시스템 제어, 짧은 MOV/CMP 따위)

/// 연산 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Op {
    Invalid = 0,
    Mov,
    MovFpe,
    MovTpe,
    Ldm,
    Stm,
    Xch,
    Swap,
    Add,
    AddQ,
    Adds,
    Addx,
    Dadd,
    Sub,
    Subs,
    Subx,
    Dsub,
    Mulxu,
    Divxu,
    Cmp,
    Exts,
    Extu,
    Tst,
    Neg,
    Clr,
    Tas,
    Shal,
    Shar,
    Shll,
    Shlr,
    Rotl,
    Rotr,
    Rotxl,
    Rotxr,
    And,
    Or,
    Xor,
    Not,
    Bset,
    Bclr,
    Btst,
    Bnot,
    Ldc,
    Stc,
    Andc,
    Orc,
    Xorc,
    Trapa,
    TrapVs,
    Rte,
    Link,
    Unlk,
    Sleep,
    Nop,
    Bcc,
    Jmp,
    Bsr,
    Jsr,
    Rts,
    Rtd,
    Scb,
    Pjmp,
    Pjsr,
    Prts,
    Prtd,
    /// 실행하면 안 되는 곳(레지스터 영역)에서 명령을 가져왔다 (주소 오류). 해독기는 만들지 않는다.
    NoExec,
}

/// 피연산자 크기.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Size {
    None = 0,
    Byte = 1,
    Word = 2,
}

impl Size {
    #[inline]
    pub const fn is_word(self) -> bool {
        matches!(self, Size::Word)
    }
}

/// EA 피연산자의 주소 방식.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum EaMode {
    None = 0,
    /// Rn
    Reg,
    /// @Rn
    RegInd,
    /// @(d:8,Rn)
    Disp8,
    /// @(d:16,Rn)
    Disp16,
    /// @-Rn
    PreDec,
    /// @Rn+
    PostInc,
    /// @aa:8 (주소 = BR:aa)
    Abs8,
    /// @aa:16 (주소 = DP:aa)
    Abs16,
    /// #xx:8 / #xx:16
    Imm,
    /// @aa:24 (PJMP/PJSR)
    Abs24,
    /// d:8 (Bcc/BSR/SCB)
    PcRel8,
    /// d:16 (Bcc/BSR)
    PcRel16,
}

/// 메모리를 건드리는 주소 방식인가.
#[inline]
pub const fn ea_is_memory(m: EaMode) -> bool {
    matches!(
        m,
        EaMode::RegInd | EaMode::Disp8 | EaMode::Disp16 | EaMode::PreDec | EaMode::PostInc | EaMode::Abs8 | EaMode::Abs16
    )
}

/// Bcc 조건.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Cc {
    T = 0,
    F,
    Hi,
    Ls,
    Cc,
    Cs,
    Ne,
    Eq,
    Vc,
    Vs,
    Pl,
    Mi,
    Ge,
    Lt,
    Gt,
    Le,
}

impl Cc {
    /// 번호(0..=15)로 조건을 얻는다.
    pub const fn from_u8(v: u8) -> Cc {
        match v & 15 {
            0 => Cc::T,
            1 => Cc::F,
            2 => Cc::Hi,
            3 => Cc::Ls,
            4 => Cc::Cc,
            5 => Cc::Cs,
            6 => Cc::Ne,
            7 => Cc::Eq,
            8 => Cc::Vc,
            9 => Cc::Vs,
            10 => Cc::Pl,
            11 => Cc::Mi,
            12 => Cc::Ge,
            13 => Cc::Lt,
            14 => Cc::Gt,
            _ => Cc::Le,
        }
    }
}

/// SCB 조건 번호.
pub const SCB_F: u8 = 0;
pub const SCB_NE: u8 = 1;
pub const SCB_EQ: u8 = 2;

/// 명령 부가 표시 비트.
pub mod flags {
    /// EA 가 목적지다 (MOV Rs,<EAd>, MOVTPE, STC, 짧은 MOV:S/MOV:F 저장).
    pub const STORE: u8 = 1 << 0;
    /// 원본이 OP 쪽 숫자(`imm`)다 (MOV #xx,<EAd>, CMP #xx,<EAd>, ADD:Q).
    pub const IMM_SRC: u8 = 1 << 1;
    /// OP 쪽 숫자가 8비트다.
    pub const IMM8: u8 = 1 << 2;
    /// 짧은 형식 (MOV:E/I/L/S/F, CMP:E/I, ADD:Q).
    pub const SHORT: u8 = 1 << 3;
    /// 비트 번호를 레지스터(`reg`)에서 가져온다.
    pub const BIT_IN_REG: u8 = 1 << 4;
    /// 최대 모드에서만 쓸 수 있다 (PJMP/PJSR/PRTS/PRTD).
    pub const MAX_MODE_ONLY: u8 = 1 << 5;
    /// 0x00 앞붙이 바이트가 붙는다 (DADD/DSUB/MOVFPE/MOVTPE).
    pub const PREFIXED: u8 = 1 << 6;
}

use flags::*;

/// 해독 결과 한 개.
#[derive(Clone, Copy, Debug)]
pub struct DecodedInsn {
    pub op: Op,
    pub size: Size,
    pub ea: EaMode,
    /// EA 쪽 레지스터 번호 (DADD/DSUB/XCH 는 Rs)
    pub ea_reg: u8,
    /// OP 쪽 Rd/Rs, 제어 레지스터 번호, Bcc 조건, TRAPA 번호, LDM/STM 목록, SCB 레지스터
    pub reg: u8,
    /// BSET/BCLR/BNOT/BTST #xx 의 비트 번호, SCB 조건
    pub aux: u8,
    /// 명령 길이 (1..=6)
    pub length: u8,
    pub flags: u8,
    /// EA 덧붙임: 부호 확장한 변위나 절대 주소
    pub ea_ext: i32,
    /// 숫자 (EA #xx, OP 쪽 #xx, ADD:Q 상수, RTD/LINK/PRTD)
    pub imm: i32,
}

impl DecodedInsn {
    pub const fn new() -> Self {
        DecodedInsn {
            op: Op::Invalid,
            size: Size::None,
            ea: EaMode::None,
            ea_reg: 0,
            reg: 0,
            aux: 0,
            length: 0,
            flags: 0,
            ea_ext: 0,
            imm: 0,
        }
    }
    #[inline]
    pub const fn valid(&self) -> bool {
        !matches!(self.op, Op::Invalid)
    }
    #[inline]
    pub const fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }
}

impl Default for DecodedInsn {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn s8(v: u8) -> i32 {
    v as i8 as i32
}

#[inline]
fn s16(v: u16) -> i32 {
    v as i16 as i32
}

#[inline]
fn rd16<F: FnMut(u32) -> u8>(f: &mut F, pos: u32) -> u16 {
    let hi = f(pos) as u16;
    let lo = f(pos + 1) as u16;
    (hi << 8) | lo
}

/// 해독 실패: 지금까지 읽은 길이만 남긴다.
macro_rules! fail {
    ($d:expr, $pos:expr) => {{
        $d.op = Op::Invalid;
        $d.length = $pos as u8;
        return;
    }};
}

/// 일반 형식: EA 바이트가 먼저.
fn decode_general<F: FnMut(u32) -> u8>(f: &mut F, d: &mut DecodedInsn, b0: u8) {
    let mut pos: u32 = 1;
    d.size = if b0 & 0x08 != 0 { Size::Word } else { Size::Byte };
    d.ea_reg = b0 & 7;
    match b0 >> 4 {
        0xA => d.ea = EaMode::Reg,
        0xB => d.ea = EaMode::PreDec,
        0xC => d.ea = EaMode::PostInc,
        0xD => d.ea = EaMode::RegInd,
        0xE => {
            d.ea = EaMode::Disp8;
            d.ea_ext = s8(f(pos));
            pos += 1;
        }
        0xF => {
            d.ea = EaMode::Disp16;
            d.ea_ext = s16(rd16(f, pos));
            pos += 2;
        }
        0x0 => {
            d.ea_reg = 0;
            if b0 & 0x07 == 0x04 {
                d.ea = EaMode::Imm;
                if d.size == Size::Byte {
                    d.imm = s8(f(pos));
                    pos += 1;
                } else {
                    d.imm = s16(rd16(f, pos));
                    pos += 2;
                }
            } else {
                d.ea = EaMode::Abs8;
                d.ea_ext = f(pos) as i32;
                pos += 1;
            }
        }
        _ => {
            d.ea_reg = 0;
            d.ea = EaMode::Abs16;
            d.ea_ext = rd16(f, pos) as i32;
            pos += 2;
        }
    }
    let is_reg = d.ea == EaMode::Reg;
    let is_imm = d.ea == EaMode::Imm;
    let is_mem = !is_reg && !is_imm;

    let op = f(pos);
    pos += 1;
    d.reg = op & 7;

    if op < 0x20 {
        match op {
            0x00 => {
                let b = f(pos);
                pos += 1;
                d.reg = b & 7;
                d.flags |= PREFIXED;
                match b & 0xF8 {
                    0x80 => {
                        if !is_mem {
                            fail!(d, pos);
                        }
                        d.op = Op::MovFpe;
                    }
                    0x90 => {
                        if !is_mem {
                            fail!(d, pos);
                        }
                        d.op = Op::MovTpe;
                        d.flags |= STORE;
                    }
                    0xA0 => {
                        if !is_reg {
                            fail!(d, pos);
                        }
                        d.op = Op::Dadd;
                    }
                    0xB0 => {
                        if !is_reg {
                            fail!(d, pos);
                        }
                        d.op = Op::Dsub;
                    }
                    _ => fail!(d, pos),
                }
            }
            0x04..=0x07 => {
                if !is_mem {
                    fail!(d, pos);
                }
                d.op = if op < 0x06 { Op::Cmp } else { Op::Mov };
                d.flags |= IMM_SRC;
                if op & 1 == 0 {
                    d.imm = s8(f(pos));
                    pos += 1;
                    d.flags |= IMM8;
                } else {
                    d.imm = s16(rd16(f, pos));
                    pos += 2;
                }
            }
            0x08 | 0x09 | 0x0C | 0x0D => {
                if is_imm {
                    fail!(d, pos);
                }
                d.op = Op::AddQ;
                d.flags |= SHORT | IMM_SRC;
                d.imm = match op {
                    0x08 => 1,
                    0x09 => 2,
                    0x0C => -1,
                    _ => -2,
                };
            }
            0x10 => {
                if !is_reg {
                    fail!(d, pos);
                }
                d.op = Op::Swap;
                d.reg = d.ea_reg;
            }
            0x11 => {
                if !is_reg {
                    fail!(d, pos);
                }
                d.op = Op::Exts;
                d.reg = d.ea_reg;
            }
            0x12 => {
                if !is_reg {
                    fail!(d, pos);
                }
                d.op = Op::Extu;
                d.reg = d.ea_reg;
            }
            0x13..=0x1F => {
                if is_imm {
                    fail!(d, pos);
                }
                d.op = match op {
                    0x13 => Op::Clr,
                    0x14 => Op::Neg,
                    0x15 => Op::Not,
                    0x16 => Op::Tst,
                    0x17 => Op::Tas,
                    0x18 => Op::Shal,
                    0x19 => Op::Shar,
                    0x1A => Op::Shll,
                    0x1B => Op::Shlr,
                    0x1C => Op::Rotl,
                    0x1D => Op::Rotr,
                    0x1E => Op::Rotxl,
                    _ => Op::Rotxr,
                };
            }
            _ => fail!(d, pos),
        }
        d.length = pos as u8;
        return;
    }

    match op >> 3 {
        0x04 => d.op = Op::Add,
        0x05 => d.op = Op::Adds,
        0x06 => d.op = Op::Sub,
        0x07 => d.op = Op::Subs,
        0x08 => d.op = Op::Or,
        0x09 => {
            if is_imm {
                d.op = Op::Orc;
            } else {
                d.op = Op::Bset;
                d.flags |= BIT_IN_REG;
            }
        }
        0x0A => d.op = Op::And,
        0x0B => {
            if is_imm {
                d.op = Op::Andc;
            } else {
                d.op = Op::Bclr;
                d.flags |= BIT_IN_REG;
            }
        }
        0x0C => d.op = Op::Xor,
        0x0D => {
            if is_imm {
                d.op = Op::Xorc;
            } else {
                d.op = Op::Bnot;
                d.flags |= BIT_IN_REG;
            }
        }
        0x0E => d.op = Op::Cmp,
        0x0F => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Btst;
            d.flags |= BIT_IN_REG;
        }
        0x10 => d.op = Op::Mov,
        0x11 => d.op = Op::Ldc,
        0x12 => {
            if is_imm {
                fail!(d, pos);
            }
            if is_reg {
                d.op = Op::Xch;
            } else {
                d.op = Op::Mov;
                d.flags |= STORE;
            }
        }
        0x13 => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Stc;
            d.flags |= STORE;
        }
        0x14 => d.op = Op::Addx,
        0x15 => d.op = Op::Mulxu,
        0x16 => d.op = Op::Subx,
        0x17 => d.op = Op::Divxu,
        0x18 | 0x19 => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Bset;
            d.aux = op & 0x0F;
        }
        0x1A | 0x1B => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Bclr;
            d.aux = op & 0x0F;
        }
        0x1C | 0x1D => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Bnot;
            d.aux = op & 0x0F;
        }
        _ => {
            if is_imm {
                fail!(d, pos);
            }
            d.op = Op::Btst;
            d.aux = op & 0x0F;
        }
    }
    d.length = pos as u8;
}

/// 특수 형식: 연산 코드가 먼저.
fn decode_special<F: FnMut(u32) -> u8>(f: &mut F, d: &mut DecodedInsn, b0: u8) {
    let mut pos: u32 = 1;

    if b0 >= 0x20 {
        let sz = if b0 & 0x08 != 0 { Size::Word } else { Size::Byte };
        d.reg = b0 & 7;
        match b0 >> 4 {
            0x2 => {
                d.op = Op::Bcc;
                d.reg = b0 & 0x0F;
                d.ea = EaMode::PcRel8;
                d.ea_ext = s8(f(pos));
                pos += 1;
            }
            0x3 => {
                d.op = Op::Bcc;
                d.reg = b0 & 0x0F;
                d.ea = EaMode::PcRel16;
                d.ea_ext = s16(rd16(f, pos));
                pos += 2;
            }
            0x4 | 0x5 => {
                d.op = if b0 >> 4 == 0x4 { Op::Cmp } else { Op::Mov };
                d.ea = EaMode::Imm;
                d.flags |= SHORT;
                d.size = sz;
                if sz == Size::Word {
                    d.imm = s16(rd16(f, pos));
                    pos += 2;
                } else {
                    d.imm = s8(f(pos));
                    pos += 1;
                }
            }
            0x6 | 0x7 => {
                d.op = Op::Mov;
                d.flags |= SHORT;
                d.size = sz;
                d.ea = EaMode::Abs8;
                d.ea_ext = f(pos) as i32;
                pos += 1;
                if b0 >> 4 == 0x7 {
                    d.flags |= STORE;
                }
            }
            0x8 | 0x9 => {
                d.op = Op::Mov;
                d.flags |= SHORT;
                d.size = sz;
                d.ea = EaMode::Disp8;
                d.ea_reg = 6;
                d.ea_ext = s8(f(pos));
                pos += 1;
                if b0 >> 4 == 0x9 {
                    d.flags |= STORE;
                }
            }
            _ => fail!(d, pos),
        }
        d.length = pos as u8;
        return;
    }

    match b0 {
        0x00 => d.op = Op::Nop,
        0x01 | 0x06 | 0x07 => {
            let b1 = f(pos);
            pos += 1;
            if b1 & 0xF8 != 0xB8 {
                fail!(d, pos);
            }
            d.op = Op::Scb;
            d.reg = b1 & 7;
            d.aux = if b0 == 0x01 {
                SCB_F
            } else if b0 == 0x06 {
                SCB_NE
            } else {
                SCB_EQ
            };
            d.ea = EaMode::PcRel8;
            d.ea_ext = s8(f(pos));
            pos += 1;
        }
        0x02 => {
            d.op = Op::Ldm;
            d.size = Size::Word;
            d.reg = f(pos);
            pos += 1;
        }
        0x12 => {
            d.op = Op::Stm;
            d.size = Size::Word;
            d.reg = f(pos);
            pos += 1;
        }
        0x03 | 0x13 => {
            d.op = if b0 == 0x03 { Op::Pjsr } else { Op::Pjmp };
            d.ea = EaMode::Abs24;
            d.flags |= MAX_MODE_ONLY;
            let a = ((f(pos) as u32) << 16) | ((f(pos + 1) as u32) << 8) | f(pos + 2) as u32;
            d.ea_ext = a as i32;
            pos += 3;
        }
        0x08 => {
            let b1 = f(pos);
            pos += 1;
            // 설명서에는 둘째 바이트가 0x10..0x1F 뿐이지만, 다른 값은 번호 부분만 쓴다(원본과 같음).
            d.op = Op::Trapa;
            d.reg = b1 & 0x0F;
        }
        0x09 => d.op = Op::TrapVs,
        0x0A => d.op = Op::Rte,
        0x0E => {
            d.op = Op::Bsr;
            d.ea = EaMode::PcRel8;
            d.ea_ext = s8(f(pos));
            pos += 1;
        }
        0x1E => {
            d.op = Op::Bsr;
            d.ea = EaMode::PcRel16;
            d.ea_ext = s16(rd16(f, pos));
            pos += 2;
        }
        0x0F => d.op = Op::Unlk,
        0x10 => {
            d.op = Op::Jmp;
            d.ea = EaMode::Abs16;
            d.ea_ext = rd16(f, pos) as i32;
            pos += 2;
        }
        0x18 => {
            d.op = Op::Jsr;
            d.ea = EaMode::Abs16;
            d.ea_ext = rd16(f, pos) as i32;
            pos += 2;
        }
        0x11 => {
            let b1 = f(pos);
            pos += 1;
            match b1 {
                0x14 => {
                    d.op = Op::Prtd;
                    d.flags |= MAX_MODE_ONLY | IMM8;
                    d.imm = s8(f(pos));
                    pos += 1;
                }
                0x19 => {
                    d.op = Op::Prts;
                    d.flags |= MAX_MODE_ONLY;
                }
                0x1C => {
                    d.op = Op::Prtd;
                    d.flags |= MAX_MODE_ONLY;
                    d.imm = s16(rd16(f, pos));
                    pos += 2;
                }
                _ => {
                    if b1 < 0xC0 {
                        fail!(d, pos);
                    }
                    d.ea_reg = b1 & 7;
                    let sub = b1 & 0x08 != 0;
                    // JMP/JSR @(d:8,Rn) 의 변위는 다른 @(d:8,Rn) 처럼 부호 확장한다.
                    match b1 >> 4 {
                        0xC => {
                            d.op = if sub { Op::Pjsr } else { Op::Pjmp };
                            d.ea = EaMode::RegInd;
                            d.flags |= MAX_MODE_ONLY;
                        }
                        0xD => {
                            d.op = if sub { Op::Jsr } else { Op::Jmp };
                            d.ea = EaMode::RegInd;
                        }
                        0xE => {
                            d.op = if sub { Op::Jsr } else { Op::Jmp };
                            d.ea = EaMode::Disp8;
                            d.ea_ext = s8(f(pos));
                            pos += 1;
                        }
                        _ => {
                            d.op = if sub { Op::Jsr } else { Op::Jmp };
                            d.ea = EaMode::Disp16;
                            d.ea_ext = s16(rd16(f, pos));
                            pos += 2;
                        }
                    }
                }
            }
        }
        0x14 => {
            d.op = Op::Rtd;
            d.flags |= IMM8;
            d.imm = s8(f(pos));
            pos += 1;
        }
        0x1C => {
            d.op = Op::Rtd;
            d.imm = s16(rd16(f, pos));
            pos += 2;
        }
        0x17 => {
            d.op = Op::Link;
            d.flags |= IMM8;
            d.imm = s8(f(pos));
            pos += 1;
        }
        0x1F => {
            d.op = Op::Link;
            d.imm = s16(rd16(f, pos));
            pos += 2;
        }
        0x19 => d.op = Op::Rts,
        0x1A => d.op = Op::Sleep,
        _ => fail!(d, pos),
    }
    d.length = pos as u8;
}

/// 명령 하나를 해독한다. `fetch(i)` 는 명령 시작에서 `i` 바이트째를 돌려준다 (최대 6바이트를 읽는다).
pub fn decode<F: FnMut(u32) -> u8>(mut fetch: F) -> DecodedInsn {
    let mut d = DecodedInsn::new();
    let b0 = fetch(0);
    // 일반 형식 EA 바이트: 0xA0-0xFF, 0x04/0x0C(#xx), 0x05/0x0D(@aa:8), 0x15/0x1D(@aa:16). 나머지는 특수 형식.
    let general = b0 >= 0xA0 || (b0 & 0xE7) == 0x05 || (b0 & 0xF7) == 0x04;
    if general {
        decode_general(&mut fetch, &mut d, b0);
    } else {
        decode_special(&mut fetch, &mut d, b0);
    }
    d
}

/// 바이트 덩어리에서 해독한다 (시험용 편의).
pub fn decode_bytes(bytes: &[u8]) -> DecodedInsn {
    decode(|i| bytes.get(i as usize).copied().unwrap_or(0))
}

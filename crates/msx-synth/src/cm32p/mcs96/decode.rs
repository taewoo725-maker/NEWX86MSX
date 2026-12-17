// made in Kim.T.W. 수정일 : 2026-12-10
//! 명령어 해독기와 시간표 (gearmulator `cpu/mcs96/decode.hpp`, `timing.hpp` 이식).
//!
//! 명령어 바이트를 작은 [`Cell`] 한 칸으로 바꿔 둔다. 해독은 바이트와 칩 종류만으로 정해지므로
//! 주소마다 한 번만 해독해 두고(캐시) 다시 쓴다.

/// 해독 칸 번호: 아직 해독하지 않은 칸.
pub(super) const OP_UNFILLED: u8 = 0;
pub(super) const OP_ILLEGAL: u8 = 1;
pub(super) const OP_SKIP: u8 = 2;
pub(super) const OP_UNARY: u8 = 3;
pub(super) const OP_EXT: u8 = 4;
pub(super) const OP_SHIFT: u8 = 5;
pub(super) const OP_NORML: u8 = 6;
pub(super) const OP_SJMP: u8 = 7;
pub(super) const OP_SCALL: u8 = 8;
pub(super) const OP_JBC: u8 = 9;
pub(super) const OP_JBS: u8 = 10;
pub(super) const OP_ALU: u8 = 11;
pub(super) const OP_ST_DIRECT: u8 = 12;
pub(super) const OP_BMOV: u8 = 13;
pub(super) const OP_CMPL: u8 = 14;
pub(super) const OP_ST: u8 = 15;
pub(super) const OP_PUSH_DIRECT: u8 = 16;
pub(super) const OP_PUSH_IMM: u8 = 17;
pub(super) const OP_PUSH_MEM: u8 = 18;
pub(super) const OP_POP_DIRECT: u8 = 19;
pub(super) const OP_POP_MEM: u8 = 20;
pub(super) const OP_JCOND: u8 = 21;
pub(super) const OP_DJNZ: u8 = 22;
pub(super) const OP_DJNZW: u8 = 23;
pub(super) const OP_BR_IND: u8 = 24;
pub(super) const OP_LJMP: u8 = 25;
pub(super) const OP_LCALL: u8 = 26;
pub(super) const OP_RET: u8 = 27;
pub(super) const OP_PUSHF: u8 = 28;
pub(super) const OP_POPF: u8 = 29;
pub(super) const OP_PUSHA: u8 = 30;
pub(super) const OP_POPA: u8 = 31;
pub(super) const OP_IDLPD: u8 = 32;
pub(super) const OP_TRAP: u8 = 33;
pub(super) const OP_CLRC: u8 = 34;
pub(super) const OP_SETC: u8 = 35;
pub(super) const OP_DI: u8 = 36;
pub(super) const OP_EI: u8 = 37;
pub(super) const OP_CLRVT: u8 = 38;
pub(super) const OP_NOP: u8 = 39;
pub(super) const OP_RST: u8 = 40;

/// 산술·논리 계열 (opcode 40h-BFh).
pub(super) const ALU_AND: u8 = 0;
pub(super) const ALU_ADD: u8 = 1;
pub(super) const ALU_SUB: u8 = 2;
pub(super) const ALU_MUL: u8 = 3;
pub(super) const ALU_OR: u8 = 4;
pub(super) const ALU_XOR: u8 = 5;
pub(super) const ALU_CMP: u8 = 6;
pub(super) const ALU_DIV: u8 = 7;
pub(super) const ALU_LD: u8 = 8;
pub(super) const ALU_ADDC: u8 = 9;
pub(super) const ALU_SUBC: u8 = 10;
pub(super) const ALU_LDBZE: u8 = 11;
pub(super) const ALU_LDBSE: u8 = 12;

/// 주소 지정 방식.
pub(super) const M_DIRECT: u8 = 0;
pub(super) const M_IMMEDIATE: u8 = 1;
pub(super) const M_INDIRECT: u8 = 2;
pub(super) const M_INDIRECT_INC: u8 = 3;
pub(super) const M_INDEXED_SHORT: u8 = 4;
pub(super) const M_INDEXED_LONG: u8 = 5;

/// `Cell::flags` 비트.
pub(super) const F_BYTE: u8 = 1;
pub(super) const F_THREE: u8 = 2;
pub(super) const F_PREFIXED: u8 = 4;

/// 해독된 명령어 한 칸 (12바이트). 전부 0 이면 "아직 해독 안 함".
#[derive(Clone, Copy)]
pub(super) struct Cell {
    pub op: u8,
    pub alu: u8,
    pub mode: u8,
    pub flags: u8,
    /// 첫째 피연산자(레지스터 번호·포인터 레지스터·횟수).
    pub a: u8,
    /// 둘째 피연산자(목적지 레지스터).
    pub b: u8,
    /// 셋째(결과 레지스터·비트·조건·분기 변위·폭 표시).
    pub x: u8,
    /// 명령어 길이(접두어 포함).
    pub len: u8,
    /// 레지스터 파일 안 피연산자일 때 상태 수.
    pub cyc: u8,
    /// 메모리 컨트롤러를 거치는 피연산자·분기 성립·스택이 바깥일 때 상태 수.
    pub cyc2: u8,
    pub imm: u16,
}

impl Cell {
    pub const ZERO: Cell = Cell { op: 0, alu: 0, mode: 0, flags: 0, a: 0, b: 0, x: 0, len: 0, cyc: 0, cyc2: 0, imm: 0 };
}

// ---------------------------------------------------------------------------
// 시간표 (사용설명서의 명령어 요약표)

/// 상태 수가 정해진 명령어.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fixed {
    ClearCarry,
    SetCarry,
    DisableInterrupts,
    EnableInterrupts,
    ClearOverflowTrap,
    Nop,
    Skip,
    Reset,
}

const fn fixed(kb: bool, f: Fixed) -> u32 {
    if !kb {
        return 4;
    }
    match f {
        Fixed::Skip => 3,
        Fixed::Reset => 15,
        _ => 2,
    }
}

const fn cond_branch(taken: bool) -> u32 {
    if taken { 8 } else { 4 }
}

const fn bit_branch(taken: bool) -> u32 {
    if taken { 9 } else { 5 }
}

const fn jump(kb: bool) -> u32 {
    if kb { 7 } else { 8 }
}

/// CALL 상태 수. `ext` 는 스택이 레지스터 파일 밖(주소 0100h 이상)일 때.
pub(super) const fn call(kb: bool, ext: bool) -> u32 {
    if !kb {
        if ext { 16 } else { 13 }
    } else if ext {
        13
    } else {
        11
    }
}

pub(super) const fn ret(kb: bool, ext: bool) -> u32 {
    if !kb {
        if ext { 16 } else { 12 }
    } else if ext {
        14
    } else {
        11
    }
}

pub(super) const fn interrupt_entry(kb: bool, ext: bool) -> u32 {
    if !kb {
        if ext { 24 } else { 21 }
    } else if ext {
        18
    } else {
        16
    }
}

const fn common_alu(kb: bool, three: bool, byte: bool, mode: u8, ext: bool) -> u32 {
    if mode == M_DIRECT {
        return if three { 5 } else { 4 };
    }
    if mode == M_IMMEDIATE {
        return if three {
            if byte { 5 } else { 6 }
        } else if byte {
            4
        } else {
            5
        };
    }
    let mode_offset = if mode == M_INDIRECT_INC || mode == M_INDEXED_LONG { 1 } else { 0 };
    let internal = (if three { 7 } else { 6 }) + mode_offset;
    if !ext {
        return internal;
    }
    // NMOS 는 메모리 컨트롤러를 건너는 데 5 상태, KB 는 3 항이면 3, 2 항이면 2.
    if !kb {
        return internal + 5;
    }
    internal + if three { 3 } else { 2 }
}

const fn auto_inc(m: u8) -> bool {
    m == M_INDIRECT_INC
}
const fn long_idx(m: u8) -> bool {
    m == M_INDEXED_LONG
}
const fn mem_mode(m: u8) -> bool {
    m >= M_INDIRECT
}

const fn mul_byte(kb: bool, prefixed: bool, three: bool, m: u8, ext: bool) -> u32 {
    let increment = auto_inc(m) || long_idx(m);
    let memory = mem_mode(m);
    if !kb {
        let base = if three {
            if prefixed { 22 } else { 18 }
        } else if prefixed {
            21
        } else {
            17
        };
        return base + if memory { 2 + if increment { 1 } else { 0 } } else { 0 };
    }
    if !memory {
        return if prefixed { 12 } else { 10 };
    }
    let mut t = if m == M_INDIRECT {
        if prefixed { 14 } else { 12 }
    } else if m == M_INDIRECT_INC {
        if prefixed {
            if three { 13 } else { 15 }
        } else if three {
            12
        } else {
            13
        }
    } else if m == M_INDEXED_SHORT {
        if prefixed { 15 } else { 12 }
    } else if prefixed {
        16
    } else {
        14
    };
    if ext {
        if prefixed {
            t += if auto_inc(m) && three { 2 } else { 3 };
        } else if m == M_INDIRECT {
            t += 3;
        } else if m == M_INDIRECT_INC {
            t += if three { 4 } else { 2 };
        } else {
            t += if increment { 3 } else { 4 };
        }
    }
    t
}

const fn mul_word(kb: bool, prefixed: bool, three: bool, m: u8, ext: bool) -> u32 {
    let increment = auto_inc(m) || long_idx(m);
    let memory = mem_mode(m);
    if !kb {
        let base = if three {
            if prefixed { 30 } else { 26 }
        } else if prefixed {
            29
        } else {
            25
        };
        let add = if m == M_IMMEDIATE {
            1
        } else if memory {
            2 + if increment { 1 } else { 0 }
        } else {
            0
        };
        return base + add;
    }
    if !memory {
        return (if prefixed { 16 } else { 14 }) + if m == M_IMMEDIATE { 1 } else { 0 };
    }
    let mut t = if prefixed { 18 } else { 16 };
    if m == M_INDIRECT_INC || m == M_INDEXED_SHORT {
        t += 1;
    } else if m == M_INDEXED_LONG {
        t += 2;
    }
    if ext {
        t += if !prefixed && m == M_INDIRECT_INC { 2 } else { 3 };
    }
    t
}

const fn div_byte(kb: bool, prefixed: bool, m: u8, ext: bool) -> u32 {
    let increment = auto_inc(m) || long_idx(m);
    let memory = mem_mode(m);
    if !kb {
        return (if prefixed { 21 } else { 17 }) + if memory { 3 + if increment { 1 } else { 0 } } else { 0 };
    }
    let mut t = if prefixed { 18 } else { 16 };
    if memory {
        t += 2
            + if increment { 1 } else { 0 }
            + if m == M_INDEXED_SHORT || m == M_INDEXED_LONG { 1 } else { 0 }
            + if ext { 3 } else { 0 };
    }
    t
}

const fn div_word(kb: bool, prefixed: bool, m: u8, ext: bool) -> u32 {
    let increment = auto_inc(m) || long_idx(m);
    let memory = mem_mode(m);
    if !kb {
        let add = if m == M_IMMEDIATE {
            if prefixed { 0 } else { 1 }
        } else if memory {
            (if prefixed { 2 } else { 3 }) + if increment { 1 } else { 0 }
        } else {
            0
        };
        return (if prefixed { 30 } else { 25 }) + add;
    }
    let mut t = if prefixed { 26 } else { 24 };
    if m == M_IMMEDIATE {
        t += 1;
    } else if memory {
        t += 2
            + if increment { 1 } else { 0 }
            + if m == M_INDEXED_SHORT || m == M_INDEXED_LONG { 1 } else { 0 }
            + if ext { 3 } else { 0 };
    }
    t
}

const fn load(kb: bool, byte_load: bool, m: u8, ext: bool) -> u32 {
    if !kb {
        return match m {
            M_DIRECT => 4,
            M_IMMEDIATE => {
                if byte_load { 4 } else { 5 }
            }
            M_INDIRECT => 6,
            M_INDIRECT_INC => 7,
            M_INDEXED_SHORT => 6,
            _ => 7,
        };
    }
    match m {
        M_DIRECT => 4,
        M_IMMEDIATE => {
            if byte_load { 4 } else { 5 }
        }
        M_INDIRECT => {
            if ext { 8 } else { 5 }
        }
        M_INDIRECT_INC => {
            if ext { 8 } else { 6 }
        }
        M_INDEXED_SHORT => {
            if ext { 9 } else { 6 }
        }
        _ => {
            if ext { 10 } else { 7 }
        }
    }
}

const fn store(kb: bool, m: u8, ext: bool) -> u32 {
    if !kb {
        return (if m == M_INDIRECT_INC || m == M_INDEXED_LONG { 8 } else { 7 }) + if ext { 5 } else { 0 };
    }
    match m {
        M_INDIRECT => {
            if ext { 8 } else { 5 }
        }
        M_INDIRECT_INC => {
            if ext { 9 } else { 6 }
        }
        M_INDEXED_SHORT => {
            if ext { 9 } else { 6 }
        }
        _ => {
            if ext { 10 } else { 7 }
        }
    }
}

// ---------------------------------------------------------------------------
// 해독

/// 일반 피연산자(opcode 의 아래 두 비트가 방식)를 읽어 `d` 에 채운다.
fn operand(f: &mut dyn FnMut(u32) -> u8, d: &mut Cell, pos: &mut u32, op: u8, byte_imm: bool) {
    match op & 3 {
        0 => {
            d.mode = M_DIRECT;
            d.a = f(*pos);
            *pos += 1;
        }
        1 => {
            d.mode = M_IMMEDIATE;
            if byte_imm {
                d.imm = f(*pos) as u16;
                *pos += 1;
            } else {
                let lo = f(*pos) as u16;
                let hi = f(*pos + 1) as u16;
                d.imm = lo | (hi << 8);
                *pos += 2;
            }
        }
        2 => {
            d.a = f(*pos);
            *pos += 1;
            d.mode = if d.a & 1 != 0 { M_INDIRECT_INC } else { M_INDIRECT };
        }
        _ => {
            d.a = f(*pos);
            *pos += 1;
            if d.a & 1 != 0 {
                let lo = f(*pos) as u16;
                let hi = f(*pos + 1) as u16;
                d.imm = lo | (hi << 8);
                *pos += 2;
                d.mode = M_INDEXED_LONG;
            } else {
                d.imm = f(*pos) as i8 as i16 as u16;
                *pos += 1;
                d.mode = M_INDEXED_SHORT;
            }
        }
    }
}

fn imm16(f: &mut dyn FnMut(u32) -> u8, pos: &mut u32) -> u16 {
    let lo = f(*pos) as u16;
    let hi = f(*pos + 1) as u16;
    *pos += 2;
    lo | (hi << 8)
}

/// 한 명령어를 해독한다. `f(오프셋)` 은 명령어 시작에서 `오프셋` 번째 바이트를 돌려준다.
pub(super) fn decode(f: &mut dyn FnMut(u32) -> u8, kb: bool) -> Cell {
    let mut d = Cell::ZERO;
    d.op = OP_ILLEGAL;
    let mut pos: u32 = 0;
    let mut op = f(pos);
    pos += 1;
    if op == 0xFE {
        d.flags |= F_PREFIXED;
        op = f(pos);
        pos += 1;
    }
    macro_rules! set {
        ($o:expr) => {{
            d.op = $o;
            d.cyc = 0;
            d.cyc2 = 0;
        }};
        ($o:expr, $c:expr) => {{
            d.op = $o;
            d.cyc = ($c) as u8;
            d.cyc2 = 0;
        }};
        ($o:expr, $c:expr, $c2:expr) => {{
            d.op = $o;
            d.cyc = ($c) as u8;
            d.cyc2 = ($c2) as u8;
        }};
    }
    macro_rules! illegal {
        () => {{
            d.op = OP_ILLEGAL;
            d.cyc = 0;
        }};
    }

    if op == 0x00 {
        pos += 1;
        set!(OP_SKIP, fixed(kb, Fixed::Skip));
    } else if (0x01..=0x1A).contains(&op) && op != 0x04 && op != 0x0B && op != 0x10 && op != 0x14 {
        if op == 0x08 || op == 0x09 || op == 0x0A || (0x0C..=0x0F).contains(&op) || (0x18..=0x1A).contains(&op) {
            if op == 0x0F {
                d.a = f(pos);
                pos += 1;
                d.b = f(pos) & 0xFC;
                pos += 1;
                set!(OP_NORML);
            } else {
                d.a = f(pos); // 횟수: 0x10 미만이면 즉값, 아니면 레지스터
                pos += 1;
                d.b = f(pos);
                pos += 1;
                let byte = op >= 0x18;
                let wide = (0x0C..=0x0E).contains(&op);
                d.x = (op & 3) | if byte { 0x10 } else { 0 } | if wide { 0x20 } else { 0 };
                set!(OP_SHIFT);
            }
        } else {
            d.a = f(pos);
            pos += 1;
            d.b = op & 0x0F;
            if op & 0x10 != 0 {
                d.flags |= F_BYTE;
            }
            if d.b == 6 {
                set!(OP_EXT, 4);
            } else {
                set!(OP_UNARY, if kb { 3 } else { 4 });
            }
        }
    } else if (0x20..=0x3F).contains(&op) {
        if op < 0x30 {
            let lo = f(pos) as u16;
            pos += 1;
            let mut disp = (((op & 7) as u16) << 8) | lo;
            if disp & 0x0400 != 0 {
                disp |= 0xFC00;
            }
            d.imm = disp;
            if op >= 0x28 {
                set!(OP_SCALL, call(kb, false), call(kb, true));
            } else {
                set!(OP_SJMP, jump(kb));
            }
        } else {
            d.a = f(pos);
            pos += 1;
            d.x = f(pos);
            pos += 1;
            d.b = op & 7;
            set!(if op >= 0x38 { OP_JBS } else { OP_JBC }, bit_branch(false), bit_branch(true));
        }
    } else if (0x40..=0xBF).contains(&op) {
        let high = op >> 4;
        let operation = (op >> 2) & 3;
        let byte = high == 5 || high == 7 || high == 9 || high == 0xB;
        let three = high == 4 || high == 5;
        if byte {
            d.flags |= F_BYTE;
        }
        if three {
            d.flags |= F_THREE;
        }
        let byte_source = byte || (operation == 3 && high >= 9);
        operand(f, &mut d, &mut pos, op, byte_source);
        d.b = f(pos); // 목적지 레지스터
        pos += 1;
        if three {
            d.x = f(pos); // 결과 레지스터
            pos += 1;
        }
        d.alu = if high <= 7 {
            operation // And Add Sub Mul
        } else if high <= 9 {
            ALU_OR + operation // Or Xor Cmp Div
        } else if operation == 3 {
            if high == 0xA { ALU_LDBZE } else { ALU_LDBSE }
        } else {
            ALU_LD + operation // Ld Addc Subc
        };
        set!(OP_ALU);
        let prefixed = d.flags & F_PREFIXED != 0;
        let mode = d.mode;
        match d.alu {
            ALU_MUL => {
                d.cyc = (if byte { mul_byte(kb, prefixed, three, mode, false) } else { mul_word(kb, prefixed, three, mode, false) }) as u8;
                d.cyc2 = (if byte { mul_byte(kb, prefixed, three, mode, true) } else { mul_word(kb, prefixed, three, mode, true) }) as u8;
            }
            ALU_DIV => {
                d.cyc = (if byte { div_byte(kb, prefixed, mode, false) } else { div_word(kb, prefixed, mode, false) }) as u8;
                d.cyc2 = (if byte { div_byte(kb, prefixed, mode, true) } else { div_word(kb, prefixed, mode, true) }) as u8;
            }
            ALU_LD | ALU_LDBZE | ALU_LDBSE => {
                let byte_load = high == 0xB || operation == 3;
                d.cyc = load(kb, byte_load, mode, false) as u8;
                d.cyc2 = load(kb, byte_load, mode, true) as u8;
            }
            _ => {
                d.cyc = common_alu(kb, three, byte, mode, false) as u8;
                d.cyc2 = common_alu(kb, three, byte, mode, true) as u8;
            }
        }
    } else if (0xC0..=0xCF).contains(&op) {
        match op {
            0xC0 | 0xC4 => {
                if op == 0xC4 {
                    d.flags |= F_BYTE;
                }
                d.b = f(pos); // 목적지
                pos += 1;
                d.a = f(pos); // 원본
                pos += 1;
                set!(OP_ST_DIRECT, 4);
            }
            0xC1 => {
                if !kb {
                    illegal!();
                } else {
                    d.a = f(pos);
                    pos += 1;
                    d.b = f(pos) & 0xFC;
                    pos += 1;
                    set!(OP_BMOV);
                }
            }
            0xC5 => {
                if !kb {
                    illegal!();
                } else {
                    d.a = f(pos) & 0xFC;
                    pos += 1;
                    d.b = f(pos) & 0xFC;
                    pos += 1;
                    set!(OP_CMPL, 7);
                }
            }
            0xC2 | 0xC3 | 0xC6 | 0xC7 => {
                if op >= 0xC6 {
                    d.flags |= F_BYTE;
                }
                operand(f, &mut d, &mut pos, op, op >= 0xC6);
                d.b = f(pos);
                pos += 1;
                set!(OP_ST, store(kb, d.mode, false), store(kb, d.mode, true));
            }
            0xC8 => {
                d.a = f(pos);
                pos += 1;
                set!(OP_PUSH_DIRECT, if kb { 6 } else { 8 }, 8);
            }
            0xC9 => {
                d.imm = imm16(f, &mut pos);
                set!(OP_PUSH_IMM, if kb { 7 } else { 8 }, if kb { 9 } else { 8 });
            }
            0xCA | 0xCB => {
                operand(f, &mut d, &mut pos, op, false);
                set!(OP_PUSH_MEM);
            }
            0xCC => {
                d.a = f(pos);
                pos += 1;
                set!(OP_POP_DIRECT, if kb { 8 } else { 12 }, if kb { 11 } else { 12 });
            }
            0xCE | 0xCF => {
                operand(f, &mut d, &mut pos, op, false);
                set!(OP_POP_MEM);
            }
            _ => illegal!(),
        }
    } else if (0xD0..=0xDF).contains(&op) {
        d.b = op & 0x0F;
        d.x = f(pos);
        pos += 1;
        set!(OP_JCOND, cond_branch(false), cond_branch(true));
    } else {
        match op {
            0xE0 | 0xE1 => {
                if op == 0xE1 && !kb {
                    illegal!();
                } else {
                    d.a = f(pos);
                    pos += 1;
                    d.x = f(pos);
                    pos += 1;
                    set!(if op == 0xE0 { OP_DJNZ } else { OP_DJNZW }, 5, 9);
                }
            }
            0xE3 => {
                d.a = f(pos) & 0xFE;
                pos += 1;
                set!(OP_BR_IND, jump(kb));
            }
            0xE7 => {
                d.imm = imm16(f, &mut pos);
                set!(OP_LJMP, jump(kb));
            }
            0xEF => {
                d.imm = imm16(f, &mut pos);
                set!(OP_LCALL, call(kb, false), call(kb, true));
            }
            0xF0 => set!(OP_RET, ret(kb, false), ret(kb, true)),
            0xF2 => set!(OP_PUSHF, if kb { 6 } else { 8 }, 8),
            0xF3 => set!(OP_POPF, if kb { 7 } else { 9 }, if kb { 10 } else { 9 }),
            0xF4 => {
                if !kb {
                    illegal!();
                } else {
                    set!(OP_PUSHA, 12, 18);
                }
            }
            0xF5 => {
                if !kb {
                    illegal!();
                } else {
                    set!(OP_POPA, 12, 18);
                }
            }
            0xF6 => {
                if !kb {
                    illegal!();
                } else {
                    d.b = f(pos);
                    pos += 1;
                    set!(OP_IDLPD, 8, 25);
                }
            }
            0xF7 => set!(OP_TRAP),
            0xF8 => set!(OP_CLRC, fixed(kb, Fixed::ClearCarry)),
            0xF9 => set!(OP_SETC, fixed(kb, Fixed::SetCarry)),
            0xFA => set!(OP_DI, fixed(kb, Fixed::DisableInterrupts)),
            0xFB => set!(OP_EI, fixed(kb, Fixed::EnableInterrupts)),
            0xFC => set!(OP_CLRVT, fixed(kb, Fixed::ClearOverflowTrap)),
            0xFD => set!(OP_NOP, fixed(kb, Fixed::Nop)),
            0xFF => set!(OP_RST, fixed(kb, Fixed::Reset)),
            _ => illegal!(),
        }
    }
    d.len = pos as u8;
    // 폭 표시(바이트면 1)를 쓰는 처리기: 칸의 x 에 담는다.
    if d.op == OP_UNARY || d.op == OP_EXT || d.op == OP_ST_DIRECT || d.op == OP_ST {
        d.x = (d.flags & F_BYTE != 0) as u8;
    }
    d
}

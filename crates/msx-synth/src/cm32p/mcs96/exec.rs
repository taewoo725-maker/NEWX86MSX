// made in Kim.T.W. 수정일 : 2026-12-13
//! 명령 실행 (원본 `exec.cpp` 이식). 의미는 MCS-96 사용설명서를 따른다.
//!
//! 해독 칸을 하나 꺼내(복사) 실행하고 쓴 상태 수를 돌려준다. 칸을 복사해 쓰므로
//! 명령이 자기 코드 줄에 쓰기를 해서 칸이 지워져도 끝까지 자기 길이·피연산자로 마친다.

use super::cpu::{Irq, SP_REG};
use super::decode::*;
use super::{
    decode, Host, Mcs96, PSW_C, PSW_I, PSW_N, PSW_ST, PSW_V, PSW_VT, PSW_Z, RESET_PC, SOFTWARE_TRAP_VECTOR,
    UNIMPLEMENTED_OPCODE_VECTOR,
};

#[inline]
fn shl32(v: u32, n: u32) -> u32 {
    if n >= 32 { 0 } else { v << n }
}

#[inline]
fn shr32(v: u32, n: u32) -> u32 {
    if n >= 32 { 0 } else { v >> n }
}

impl Mcs96 {
    #[inline]
    fn flag(&self, f: u16) -> bool {
        (self.cpu.psw & f) != 0
    }

    /// 플래그만 바꾸는 갱신은 INT_MASK·I 를 건드리지 않으니 다시 따져 볼 필요가 없다.
    #[inline]
    fn flags(&mut self, clear: u16, set: u16) {
        self.cpu.psw = (self.cpu.psw & !clear) | set;
    }

    fn set_flag(&mut self, f: u16, on: bool) {
        let v = if on { self.cpu.psw | f } else { self.cpu.psw & !f };
        self.set_psw(v);
    }

    fn set_nz8(&mut self, v: u8) {
        let mut set = 0;
        if v == 0 {
            set |= PSW_Z;
        } else if (v as i8) < 0 {
            set |= PSW_N;
        }
        self.flags(PSW_N | PSW_V | PSW_Z | PSW_C, set);
    }

    fn set_nz16(&mut self, v: u16) {
        let mut set = 0;
        if v == 0 {
            set |= PSW_Z;
        } else if (v as i16) < 0 {
            set |= PSW_N;
        }
        self.flags(PSW_N | PSW_V | PSW_Z | PSW_C, set);
    }

    fn add(&mut self, byte: bool, left: u32, right: u32, with_carry: bool) -> u32 {
        let (msb, mask, carry_bit) = if byte { (0x80u32, 0xFFu32, 0x100u32) } else { (0x8000, 0xFFFF, 0x10000) };
        let carry = if with_carry && self.flag(PSW_C) { 1 } else { 0 };
        let sum = left.wrapping_add(right).wrapping_add(carry);
        let result = sum & mask;
        let overflow = ((!(left ^ right) & (left ^ result)) & msb) != 0;
        // 8097 은 Z 를 현재 낱말에서 만든다. 끈끈이 방식은 설명서의 다중 낱말 규칙.
        let sticky = with_carry && self.cpu.sticky_cz;
        let mut psw = self.cpu.psw & !(if sticky { PSW_N | PSW_C | PSW_V } else { PSW_N | PSW_C | PSW_V | PSW_Z });
        if !sticky && result == 0 {
            psw |= PSW_Z;
        } else if sticky && result != 0 {
            psw &= !PSW_Z;
        }
        if ((result & msb) != 0) != overflow {
            psw |= PSW_N;
        }
        if overflow {
            psw |= PSW_V | PSW_VT;
        }
        if sum & carry_bit != 0 {
            psw |= PSW_C;
        }
        self.cpu.psw = psw;
        result
    }

    fn sub(&mut self, byte: bool, left: u32, right: u32, with_carry: bool) -> u32 {
        let (msb, mask, carry_bit) = if byte { (0x80u32, 0xFFu32, 0x100u32) } else { (0x8000, 0xFFFF, 0x10000) };
        let borrow = if with_carry && !self.flag(PSW_C) { 1 } else { 0 };
        let difference = left.wrapping_sub(right).wrapping_sub(borrow);
        let result = difference & mask;
        let overflow = (((left ^ right) & (left ^ result)) & msb) != 0;
        let sticky = with_carry && self.cpu.sticky_cz;
        let mut psw = self.cpu.psw & !(if sticky { PSW_N | PSW_C | PSW_V } else { PSW_N | PSW_C | PSW_V | PSW_Z });
        if !sticky && result == 0 {
            psw |= PSW_Z;
        } else if sticky && result != 0 {
            psw &= !PSW_Z;
        }
        if ((result & msb) != 0) != overflow {
            psw |= PSW_N;
        }
        if overflow {
            psw |= PSW_V | PSW_VT;
        }
        if difference & carry_bit == 0 {
            psw |= PSW_C;
        }
        self.cpu.psw = psw;
        result
    }

    fn sub32(&mut self, left: u32, right: u32) -> u32 {
        let difference = (left as u64).wrapping_sub(right as u64);
        let result = difference as u32;
        let overflow = (((left ^ right) & (left ^ result)) & 0x8000_0000) != 0;
        let mut psw = self.cpu.psw & !(PSW_N | PSW_V | PSW_Z | PSW_C);
        if result == 0 {
            psw |= PSW_Z;
        } else if ((result as i32) < 0) != overflow {
            psw |= PSW_N;
        }
        if overflow {
            psw |= PSW_V | PSW_VT;
        }
        if (difference >> 32) == 0 {
            psw |= PSW_C;
        }
        self.cpu.psw = psw;
        result
    }

    fn set_shift_left_overflow(&mut self, value: u32, width: u32, count: u32) {
        if count == 0 {
            return;
        }
        let overflow = if count >= width {
            value != 0
        } else {
            let bits = count + 1;
            let top = value >> (width - bits);
            let all_ones = ((1u64 << bits) - 1) as u32;
            top != 0 && top != all_ones
        };
        if overflow {
            self.cpu.psw |= PSW_V | PSW_VT;
        }
    }

    // --- 일반 피연산자 --------------------------------------------------------------------

    #[inline]
    fn operand_address(&mut self, c: &Cell) -> u16 {
        match c.mode {
            M_DIRECT => c.a as u16,
            M_IMMEDIATE => 0,
            M_INDIRECT | M_INDIRECT_INC => self.reg16(c.a),
            _ => {
                let base = if c.a != 0 { self.reg16(c.a) } else { 0 };
                base.wrapping_add(c.imm)
            }
        }
    }

    #[inline]
    fn operand_finish(&mut self, c: &Cell, address: u16, byte: bool) {
        if c.mode == M_INDIRECT_INC {
            self.set_reg16(c.a, address.wrapping_add(if byte { 1 } else { 2 }));
        }
    }

    #[inline]
    fn operand_states(c: &Cell, address: u16) -> u32 {
        if c.mode == M_DIRECT || c.mode == M_IMMEDIATE {
            c.cyc as u32
        } else if Self::external(address) {
            c.cyc2 as u32
        } else {
            c.cyc as u32
        }
    }

    // --- 산술·논리 계열 -------------------------------------------------------------------

    fn exec_alu(&mut self, host: &mut dyn Host, c: &Cell) -> u32 {
        let byte = c.flags & F_BYTE != 0;
        let three = c.flags & F_THREE != 0;
        let prefixed = c.flags & F_PREFIXED != 0;
        let k = c.alu;
        let byte_source = byte || k == ALU_LDBZE || k == ALU_LDBSE;
        let address = self.operand_address(c);
        let source: u32 = match c.mode {
            M_IMMEDIATE => c.imm as u32,
            M_DIRECT => {
                if byte_source { self.reg8(c.a) as u32 } else { self.reg16(c.a) as u32 }
            }
            _ => {
                if byte_source { self.rd8(host, address) as u32 } else { self.rd16(host, address) as u32 }
            }
        };
        let dest = c.b;
        let states = Self::operand_states(c, address);

        match k {
            ALU_AND | ALU_ADD | ALU_SUB => {
                let result_reg = if three { c.x } else { dest };
                if byte {
                    let right = source as u8 as u32;
                    let left = self.reg8(dest) as u32;
                    let result = match k {
                        ALU_AND => {
                            let r = (left & right) as u8;
                            self.set_nz8(r);
                            r
                        }
                        ALU_ADD => self.add(true, left, right, false) as u8,
                        _ => self.sub(true, left, right, false) as u8,
                    };
                    self.set_reg8(result_reg, result);
                } else {
                    let right = source as u16 as u32;
                    let left = self.reg16(dest) as u32;
                    let result = match k {
                        ALU_AND => {
                            let r = (left & right) as u16;
                            self.set_nz16(r);
                            r
                        }
                        ALU_ADD => self.add(false, left, right, false) as u16,
                        _ => self.sub(false, left, right, false) as u16,
                    };
                    self.set_reg16(result_reg, result);
                }
            }
            ALU_MUL => {
                let result_reg = if three { c.x } else { dest };
                if byte {
                    let result: i32 = if prefixed {
                        (source as u8 as i8 as i32) * (self.reg8(dest) as i8 as i32)
                    } else {
                        (source as u8 as i32) * (self.reg8(dest) as i32)
                    };
                    self.set_reg16(result_reg & 0xFE, result as u16);
                } else {
                    let result: u32 = if prefixed {
                        ((source as u16 as i16 as i32) * (self.reg16(dest) as i16 as i32)) as u32
                    } else {
                        (source as u16 as u32) * (self.reg16(dest) as u32)
                    };
                    let aligned = result_reg & 0xFC;
                    self.set_reg16(aligned, result as u16);
                    self.set_reg16(aligned + 2, (result >> 16) as u16);
                }
            }
            ALU_OR | ALU_XOR | ALU_CMP => {
                if byte {
                    let left = self.reg8(dest);
                    let right = source as u8;
                    match k {
                        ALU_OR => {
                            let r = left | right;
                            self.set_nz8(r);
                            self.set_reg8(dest, r);
                        }
                        ALU_XOR => {
                            let r = left ^ right;
                            self.set_nz8(r);
                            self.set_reg8(dest, r);
                        }
                        _ => {
                            self.sub(true, left as u32, right as u32, false);
                        }
                    }
                } else {
                    let left = self.reg16(dest);
                    let right = source as u16;
                    match k {
                        ALU_OR => {
                            let r = left | right;
                            self.set_nz16(r);
                            self.set_reg16(dest, r);
                        }
                        ALU_XOR => {
                            let r = left ^ right;
                            self.set_nz16(r);
                            self.set_reg16(dest, r);
                        }
                        _ => {
                            self.sub(false, left as u32, right as u32, false);
                        }
                    }
                }
            }
            ALU_DIV => {
                let aligned = if byte { dest & 0xFE } else { dest & 0xFC };
                self.cpu.psw &= !PSW_V;
                if source == 0 {
                    self.cpu.psw |= PSW_V | PSW_VT;
                } else if byte {
                    let dividend = self.reg16(aligned);
                    if prefixed {
                        let d = source as u8 as i8 as i32;
                        let quotient = (dividend as i16 as i32) / d;
                        let remainder = (dividend as i16 as i32) % d;
                        if !(-128..=127).contains(&quotient) {
                            self.cpu.psw |= PSW_V | PSW_VT;
                        }
                        self.set_reg16(aligned, ((quotient & 0xFF) | ((remainder & 0xFF) << 8)) as u16);
                    } else {
                        let d = source as u8 as u32;
                        let quotient = (dividend as u32) / d;
                        let remainder = (dividend as u32) % d;
                        if quotient > 0xFF {
                            self.cpu.psw |= PSW_V | PSW_VT;
                        }
                        self.set_reg16(aligned, ((quotient & 0xFF) | ((remainder & 0xFF) << 8)) as u16);
                    }
                } else {
                    let lo = self.reg16(aligned) as u32;
                    let hi = self.reg16(aligned + 2) as u32;
                    let dividend = lo | (hi << 16);
                    let packed: u32 = if prefixed {
                        let d = source as u16 as i16 as i64;
                        let quotient = (dividend as i32 as i64) / d;
                        let remainder = (dividend as i32 as i64) % d;
                        if !(-32768..=32767).contains(&quotient) {
                            self.cpu.psw |= PSW_V | PSW_VT;
                        }
                        ((quotient as u32) & 0xFFFF) | (((remainder as u32) & 0xFFFF) << 16)
                    } else {
                        let d = source as u16 as u32;
                        let quotient = dividend / d;
                        let remainder = dividend % d;
                        if quotient > 0xFFFF {
                            self.cpu.psw |= PSW_V | PSW_VT;
                        }
                        (quotient & 0xFFFF) | ((remainder & 0xFFFF) << 16)
                    };
                    self.set_reg16(aligned, packed as u16);
                    self.set_reg16(aligned + 2, (packed >> 16) as u16);
                }
            }
            ALU_LD => {
                if byte {
                    self.set_reg8(dest, source as u8);
                } else {
                    self.set_reg16(dest, source as u16);
                }
            }
            ALU_ADDC => {
                if byte {
                    let l = self.reg8(dest) as u32;
                    let r = self.add(true, l, source as u8 as u32, true) as u8;
                    self.set_reg8(dest, r);
                } else {
                    let l = self.reg16(dest) as u32;
                    let r = self.add(false, l, source as u16 as u32, true) as u16;
                    self.set_reg16(dest, r);
                }
            }
            ALU_SUBC => {
                if byte {
                    let l = self.reg8(dest) as u32;
                    let r = self.sub(true, l, source as u8 as u32, true) as u8;
                    self.set_reg8(dest, r);
                } else {
                    let l = self.reg16(dest) as u32;
                    let r = self.sub(false, l, source as u16 as u32, true) as u16;
                    self.set_reg16(dest, r);
                }
            }
            ALU_LDBZE => self.set_reg16(dest, source as u8 as u16),
            _ => self.set_reg16(dest, source as u8 as i8 as i16 as u16),
        }
        self.operand_finish(c, address, byte_source);
        states
    }

    fn exec_shift(&mut self, c: &Cell) -> u32 {
        let mut count = c.a as u32;
        let destination = c.b;
        if count >= 0x10 {
            count = (self.reg8(c.a) & 0x1F) as u32;
        }
        let byte = c.x & 0x10 != 0;
        let wide = c.x & 0x20 != 0;
        let width: u32 = if wide { 32 } else if byte { 8 } else { 16 };
        let kind = c.x & 3;
        let mut value: u32 = if byte { self.reg8(destination) as u32 } else { self.reg16(destination) as u32 };
        if wide {
            let aligned = destination & 0xFC;
            value = self.reg16(aligned) as u32 | ((self.reg16(aligned + 2) as u32) << 16);
        }
        let mask: u32 = if width == 32 { 0xFFFF_FFFF } else { (1u32 << width) - 1 };
        self.cpu.psw &= !(PSW_Z | PSW_N | PSW_C | PSW_V | PSW_ST);
        if kind == 1 {
            if count >= 1 && count <= width && (value & shl32(1, width - count)) != 0 {
                self.cpu.psw |= PSW_C;
            }
            self.set_shift_left_overflow(value, width, count);
            value = if count >= width { 0 } else { shl32(value, count) & mask };
        } else {
            if count >= 2 {
                let sticky_bits = if count > width { width } else { count - 1 };
                let sticky_mask = if sticky_bits == 32 { 0xFFFF_FFFF } else { (1u32 << sticky_bits) - 1 };
                if value & sticky_mask != 0 {
                    self.cpu.psw |= PSW_ST;
                }
            }
            if count >= 1 && count <= width && (value & shl32(1, count - 1)) != 0 {
                self.cpu.psw |= PSW_C;
            }
            if kind == 2 {
                // 산술
                let negative = (value & shl32(1, width - 1)) != 0;
                if count > width && negative {
                    self.cpu.psw |= PSW_C;
                }
                if count >= width {
                    value = if negative { mask } else { 0 };
                } else if negative && count != 0 {
                    value = shr32(value, count) | shl32(mask, width - count);
                } else {
                    value = shr32(value, count);
                }
            } else {
                value = if count >= width { 0 } else { shr32(value, count) };
            }
        }
        value &= mask;
        if value == 0 {
            self.cpu.psw |= PSW_Z;
        } else if value & shl32(1, width - 1) != 0 {
            self.cpu.psw |= PSW_N;
        }
        if byte {
            self.set_reg8(destination, value as u8);
        } else {
            let aligned = if wide { destination & 0xFC } else { destination };
            self.set_reg16(aligned, value as u16);
            if wide {
                self.set_reg16(aligned + 2, (value >> 16) as u16);
            }
        }
        if wide || !self.cpu.kb {
            if count != 0 { 7 + count } else { 8 }
        } else if count != 0 {
            6 + count
        } else {
            7
        }
    }

    /// 명령 하나를 실행하고 쓴 상태 수를 돌려준다.
    pub(crate) fn exec(&mut self, host: &mut dyn Host) -> u32 {
        let pc = self.cpu.pc;
        if self.banked {
            self.check_code_line(pc);
        }
        let mut c = self.cells[pc as usize];
        if c.op == OP_UNFILLED {
            c = self.fill_cell(host, pc);
        }
        let next = pc.wrapping_add(c.len as u16);
        self.cpu.pc = next;
        let kb = self.cpu.kb;

        match c.op {
            OP_ALU => self.exec_alu(host, &c),
            OP_ILLEGAL => {
                self.cpu.illegal_count += 1;
                if kb {
                    // 정의되지 않은 명령 인터럽트: 돌아올 주소는 opcode 다음 바이트.
                    self.push16(host, pc.wrapping_add(1));
                    let sp = self.sp();
                    let ext = Self::external(sp);
                    self.hold_off();
                    self.cpu.pc = self.rd16(host, UNIMPLEMENTED_OPCODE_VECTOR);
                    decode::interrupt_entry(kb, ext)
                } else {
                    self.cpu.pc = pc.wrapping_add(1);
                    4
                }
            }
            OP_SKIP | OP_NOP => c.cyc as u32,
            OP_CLRC => {
                self.flags(PSW_C, 0);
                c.cyc as u32
            }
            OP_SETC => {
                self.flags(0, PSW_C);
                c.cyc as u32
            }
            OP_CLRVT => {
                self.flags(PSW_VT, 0);
                c.cyc as u32
            }
            OP_DI | OP_EI => {
                self.set_flag(PSW_I, c.op == OP_EI);
                self.hold_off();
                c.cyc as u32
            }
            OP_UNARY => {
                let address = c.a;
                let operation = c.b;
                if c.x != 0 {
                    // 바이트
                    let value = self.reg8(address);
                    let mut result = value;
                    match operation {
                        1 => {
                            result = 0;
                            self.set_nz8(result);
                        }
                        2 => {
                            result = !value;
                            self.set_nz8(result);
                        }
                        3 => result = self.sub(true, 0, value as u32, false) as u8,
                        5 => result = self.sub(true, value as u32, 1, false) as u8,
                        7 => result = self.add(true, value as u32, 1, false) as u8,
                        _ => {}
                    }
                    self.set_reg8(address, result);
                } else {
                    let value = self.reg16(address);
                    let mut result = value;
                    match operation {
                        1 => {
                            result = 0;
                            self.set_nz16(result);
                        }
                        2 => {
                            result = !value;
                            self.set_nz16(result);
                        }
                        3 => result = self.sub(false, 0, value as u32, false) as u16,
                        5 => result = self.sub(false, value as u32, 1, false) as u16,
                        7 => result = self.add(false, value as u32, 1, false) as u16,
                        _ => {}
                    }
                    self.set_reg16(address, result);
                }
                c.cyc as u32
            }
            OP_EXT => {
                if c.x != 0 {
                    // EXTB
                    let address = c.a & 0xFE;
                    let value = self.reg8(address) as i8 as i16;
                    self.set_nz8(value as u8);
                    self.set_reg16(address, value as u16);
                } else {
                    let address = c.a & 0xFC;
                    let value = self.reg16(address) as i16 as i32;
                    self.set_nz16(value as u16);
                    self.set_reg16(address + 2, ((value as u32) >> 16) as u16);
                }
                c.cyc as u32
            }
            OP_SHIFT => self.exec_shift(&c),
            OP_NORML => {
                let count_address = c.a;
                let value_address = c.b;
                let lo = self.reg16(value_address) as u32;
                let hi = self.reg16(value_address + 2) as u32;
                let mut value = lo | (hi << 16);
                let mut count: u8 = 0;
                while count < 31 && (value as i32) >= 0 {
                    value <<= 1;
                    count += 1;
                }
                self.cpu.psw &= !(PSW_Z | PSW_N | PSW_C);
                if value == 0 {
                    self.cpu.psw |= PSW_Z;
                } else if (value as i32) < 0 {
                    self.cpu.psw |= PSW_N;
                }
                self.set_reg8(count_address, count);
                self.set_reg16(value_address, value as u16);
                self.set_reg16(value_address + 2, (value >> 16) as u16);
                if !kb {
                    11 + count as u32
                } else if count != 0 {
                    8 + count as u32
                } else {
                    9
                }
            }
            OP_SJMP | OP_LJMP => {
                self.cpu.pc = next.wrapping_add(c.imm);
                c.cyc as u32
            }
            OP_SCALL | OP_LCALL => {
                self.push16(host, next);
                let ext = Self::external(self.sp());
                self.cpu.pc = next.wrapping_add(c.imm);
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_JBC | OP_JBS => {
                let set = (self.reg8(c.a) & (1u8 << c.b)) != 0;
                let taken = if c.op == OP_JBS { set } else { !set };
                if taken {
                    self.cpu.pc = next.wrapping_add(c.x as i8 as i16 as u16);
                    c.cyc2 as u32
                } else {
                    c.cyc as u32
                }
            }
            OP_JCOND => {
                let taken = match c.b {
                    0 => !self.flag(PSW_ST),
                    1 => !self.flag(PSW_C) || self.flag(PSW_Z),
                    2 => !self.flag(PSW_N) && !self.flag(PSW_Z),
                    3 => !self.flag(PSW_C),
                    4 => {
                        let t = !self.flag(PSW_VT);
                        if !t {
                            self.flags(PSW_VT, 0);
                        }
                        t
                    }
                    5 => !self.flag(PSW_V),
                    6 => !self.flag(PSW_N),
                    7 => !self.flag(PSW_Z),
                    8 => self.flag(PSW_ST),
                    9 => self.flag(PSW_C) && !self.flag(PSW_Z),
                    10 => self.flag(PSW_N) || self.flag(PSW_Z),
                    11 => self.flag(PSW_C),
                    12 => {
                        let t = self.flag(PSW_VT);
                        if t {
                            self.flags(PSW_VT, 0);
                        }
                        t
                    }
                    13 => self.flag(PSW_V),
                    14 => self.flag(PSW_N),
                    _ => self.flag(PSW_Z),
                };
                if taken {
                    self.cpu.pc = next.wrapping_add(c.x as i8 as i16 as u16);
                    c.cyc2 as u32
                } else {
                    c.cyc as u32
                }
            }
            OP_DJNZ | OP_DJNZW => {
                let result: u16 = if c.op == OP_DJNZ {
                    let r = self.reg8(c.a).wrapping_sub(1);
                    self.set_reg8(c.a, r);
                    r as u16
                } else {
                    let r = self.reg16(c.a).wrapping_sub(1);
                    self.set_reg16(c.a, r);
                    r
                };
                if result != 0 {
                    self.cpu.pc = next.wrapping_add(c.x as i8 as i16 as u16);
                    c.cyc2 as u32
                } else {
                    c.cyc as u32
                }
            }
            OP_BR_IND => {
                self.cpu.pc = self.reg16(c.a);
                c.cyc as u32
            }
            OP_RET => {
                let ext = Self::external(self.sp());
                let target = self.pop16(host);
                self.cpu.pc = target;
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_ST_DIRECT => {
                if c.x != 0 {
                    let v = self.reg8(c.a);
                    self.set_reg8(c.b, v);
                } else {
                    let v = self.reg16(c.a);
                    self.set_reg16(c.b, v);
                }
                c.cyc as u32
            }
            OP_ST => {
                let byte = c.x != 0;
                let address = self.operand_address(&c);
                if byte {
                    let v = self.reg8(c.b);
                    self.wr8(host, address, v);
                } else {
                    let v = self.reg16(c.b);
                    self.wr16(host, address, v);
                }
                self.operand_finish(&c, address, byte);
                Self::operand_states(&c, address)
            }
            OP_BMOV => {
                let mut count = self.reg16(c.a) as u32;
                if count == 0 {
                    count = 0x10000;
                }
                let mut source = self.reg16(c.b);
                let mut destination = self.reg16(c.b + 2);
                let mut states: u32 = 6;
                while count != 0 {
                    count -= 1;
                    let v = self.rd16(host, source);
                    self.wr16(host, destination, v);
                    states += if source < 0x100 {
                        if destination < 0x100 { 8 } else { 11 }
                    } else if destination < 0x100 {
                        11
                    } else {
                        14
                    };
                    source = source.wrapping_add(2);
                    destination = destination.wrapping_add(2);
                }
                self.set_reg16(c.b, source);
                self.set_reg16(c.b + 2, destination);
                states
            }
            OP_CMPL => {
                let right = self.reg16(c.a) as u32 | ((self.reg16(c.a + 2) as u32) << 16);
                let left = self.reg16(c.b) as u32 | ((self.reg16(c.b + 2) as u32) << 16);
                self.sub32(left, right);
                c.cyc as u32
            }
            OP_PUSH_DIRECT => {
                let old_sp = self.sp();
                self.set_sp(old_sp.wrapping_sub(2));
                // NMOS 는 SP 자신을 푸시할 때 감소 전 SP 를 넣는다.
                let value = if !kb && (c.a & 0xFE) == SP_REG { old_sp } else { self.reg16(c.a) };
                let sp = self.sp();
                self.wr16(host, sp, value);
                if Self::external(self.sp()) { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_PUSH_IMM => {
                let sp = self.sp().wrapping_sub(2);
                self.set_sp(sp);
                let sp = self.sp();
                self.wr16(host, sp, c.imm);
                if Self::external(self.sp()) { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_PUSH_MEM => {
                let mut address = self.operand_address(&c);
                let sp = self.sp().wrapping_sub(2);
                self.set_sp(sp);
                // KB 는 SP 가 포인터면 이미 줄어든 SP 로 읽는다.
                if kb && (c.a & 0xFE) == SP_REG {
                    address = address.wrapping_sub(2);
                }
                let value = self.rd16(host, address);
                let sp = self.sp();
                self.wr16(host, sp, value);
                self.operand_finish(&c, address, false);
                let ext_stack = Self::external(self.sp());
                let ext_operand = Self::external(address);
                if !kb {
                    if c.mode == M_INDIRECT_INC || c.mode == M_INDEXED_LONG { 12 } else { 11 }
                } else {
                    let indirect = c.mode == M_INDIRECT || c.mode == M_INDIRECT_INC;
                    let base: u32 = if indirect {
                        if c.mode == M_INDIRECT_INC { 10 } else { 9 }
                    } else if c.mode == M_INDEXED_LONG {
                        11
                    } else {
                        10
                    };
                    base + if ext_stack { 2 } else { 0 } + if ext_operand { 3 } else { 0 }
                }
            }
            OP_POP_DIRECT => {
                let old_sp = self.sp();
                let ext = Self::external(old_sp);
                self.set_sp(old_sp.wrapping_add(2));
                let value = self.rd16(host, old_sp);
                self.set_reg16(c.a, value);
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_POP_MEM => {
                let mut address = self.operand_address(&c);
                let old_sp = self.sp();
                let ext_stack = Self::external(old_sp);
                self.set_sp(old_sp.wrapping_add(2));
                let value = self.rd16(host, old_sp);
                if kb && (c.a & 0xFE) == SP_REG {
                    address = address.wrapping_add(2);
                }
                let ext_operand = Self::external(address);
                self.wr16(host, address, value);
                self.operand_finish(&c, address, false);
                if !kb {
                    14 + if ext_operand { 5 } else { 0 }
                } else {
                    let indirect = c.mode == M_INDIRECT || c.mode == M_INDIRECT_INC;
                    let base: u32 = if indirect {
                        if c.mode == M_INDIRECT_INC { 11 } else { 10 }
                    } else if c.mode == M_INDEXED_LONG {
                        12
                    } else {
                        11
                    };
                    base + if ext_stack { 3 } else { 0 } + if ext_operand { 2 } else { 0 }
                }
            }
            OP_PUSHF => {
                let psw = self.cpu.psw;
                self.push16(host, psw);
                let ext = Self::external(self.sp());
                self.set_psw(0);
                self.hold_off();
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_POPF => {
                let ext = Self::external(self.sp());
                let v = self.pop16(host);
                self.set_psw(v);
                self.hold_off();
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_PUSHA => {
                let ext = Self::external(self.sp());
                let psw = self.cpu.psw;
                self.push16(host, psw);
                self.set_psw(0);
                let aux = self.aux_psw();
                self.push16(host, aux);
                self.set_aux_psw(0);
                self.hold_off();
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_POPA => {
                let ext = Self::external(self.sp());
                let aux = self.pop16(host);
                self.set_aux_psw(aux);
                let v = self.pop16(host);
                self.set_psw(v);
                self.hold_off();
                if ext { c.cyc2 as u32 } else { c.cyc as u32 }
            }
            OP_IDLPD => {
                let mode = c.b;
                if mode == 1 || mode == 2 {
                    self.sleep(mode == 2);
                    c.cyc as u32
                } else {
                    self.reset_architectural_state();
                    self.reset_sfrs();
                    self.hold_off();
                    self.cpu.pc = RESET_PC;
                    c.cyc2 as u32
                }
            }
            OP_TRAP => {
                self.hold_off();
                let irq = Irq { vector: SOFTWARE_TRAP_VECTOR, maskable: false, indirect: true, source: 0xFF };
                self.cpu.pc = next;
                self.enter_interrupt(host, irq)
            }
            OP_RST => {
                self.reset_architectural_state();
                self.reset_sfrs();
                self.reeval_irq();
                self.cpu.pc = RESET_PC;
                c.cyc as u32
            }
            _ => 0,
        }
    }
}

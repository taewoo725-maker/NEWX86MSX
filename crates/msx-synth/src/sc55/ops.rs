// made in Kim.T.W. 수정일 : 2026-11-28
//! H8/532 명령 실행 — 원본 `mcu_opcodes.c` 를 줄 단위로 옮김 (정수 폭·부호·잘림은 C 와 같게).
//! 분배표는 `optab.rs`(스크립트로 만든 것). `MCU_ErrorTrap`(printf 뿐)은 아무 일도 안 하므로 빈 칸.

use super::{
    Sc55, EXCEPTION_SOURCE_ADDRESS_ERROR, EXCEPTION_SOURCE_INVALID_INSTRUCTION, STATUS_C, STATUS_N, STATUS_V, STATUS_Z,
};

const GENERAL_DIRECT: u32 = 0;
const GENERAL_INDIRECT: u32 = 1;
const GENERAL_ABSOLUTE: u32 = 2;
const GENERAL_IMMEDIATE: u32 = 3;

const OPERAND_BYTE: u32 = 0;
const OPERAND_WORD: u32 = 1;

const INCREASE_NONE: u32 = 0;
const INCREASE_DECREASE: u32 = 1;
const INCREASE_INCREASE: u32 = 2;

impl Sc55 {
    // ------------------------------------------------------------------ 산술 공통
    fn sub_common(&mut self, t1: i32, t2: i32, c_bit: i32, siz: u32) -> i32 {
        let mut t1 = t1;
        let mut v = 0;
        let n;
        let z;
        let c;
        if siz != 0 {
            let mut st1 = i32::from(t1 as i16);
            let st2 = i32::from(t2 as i16);
            t1 = i32::from(t1 as u16);
            let t2 = i32::from(t2 as u16);
            t1 = t1.wrapping_sub(t2);
            t1 = t1.wrapping_sub(c_bit);
            c = (t1 >> 16) & 1;

            t1 &= 0xffff;
            n = i32::from(t1 & 0x8000 != 0);
            z = i32::from(t1 == 0);

            st1 -= st2;
            st1 -= c_bit;
            if st1 < i32::from(i16::MIN) || st1 > i32::from(i16::MAX) {
                v = 1;
            }
        } else {
            let mut st1 = i32::from(t1 as i8);
            let st2 = i32::from(t2 as i8);
            t1 = i32::from(t1 as u8);
            let t2 = i32::from(t2 as u8);
            t1 = t1.wrapping_sub(t2);
            t1 = t1.wrapping_sub(c_bit);
            c = (t1 >> 8) & 1;

            t1 &= 0xff;
            n = i32::from(t1 & 0x80 != 0);
            z = i32::from(t1 == 0);

            st1 -= st2;
            st1 -= c_bit;
            if st1 < i32::from(i8::MIN) || st1 > i32::from(i8::MAX) {
                v = 1;
            }
        }
        self.set_status(n != 0, STATUS_N);
        self.set_status(z != 0, STATUS_Z);
        self.set_status(c != 0, STATUS_C);
        self.set_status(v != 0, STATUS_V);
        t1
    }

    fn add_common(&mut self, t1: i32, t2: i32, c_bit: i32, siz: u32) -> i32 {
        let mut t1 = t1;
        let mut v = 0;
        let n;
        let z;
        let c;
        if siz != 0 {
            let mut st1 = i32::from(t1 as i16);
            let st2 = i32::from(t2 as i16);
            t1 = i32::from(t1 as u16);
            let t2 = i32::from(t2 as u16);
            t1 = t1.wrapping_add(t2);
            t1 = t1.wrapping_add(c_bit);
            c = (t1 >> 16) & 1;

            t1 &= 0xffff;
            n = i32::from(t1 & 0x8000 != 0);
            z = i32::from(t1 == 0);

            st1 += st2;
            st1 += c_bit;
            if st1 < i32::from(i16::MIN) || st1 > i32::from(i16::MAX) {
                v = 1;
            }
        } else {
            let mut st1 = i32::from(t1 as i8);
            let st2 = i32::from(t2 as i8);
            t1 = i32::from(t1 as u8);
            let t2 = i32::from(t2 as u8);
            t1 = t1.wrapping_add(t2);
            t1 = t1.wrapping_add(c_bit);
            c = (t1 >> 8) & 1;

            t1 &= 0xff;
            n = i32::from(t1 & 0x80 != 0);
            z = i32::from(t1 == 0);

            st1 += st2;
            st1 += c_bit;
            if st1 < i32::from(i8::MIN) || st1 > i32::from(i8::MAX) {
                v = 1;
            }
        }
        self.set_status(n != 0, STATUS_N);
        self.set_status(z != 0, STATUS_Z);
        self.set_status(c != 0, STATUS_C);
        self.set_status(v != 0, STATUS_V);
        t1
    }

    // ------------------------------------------------------------------ 분기·스택·특수 명령
    pub(super) fn op_sleep(&mut self, _operand: u8) {
        self.mcu.sleep = 1;
    }

    pub(super) fn op_ldm(&mut self, _operand: u8) {
        let rlist = self.read_code_advance();
        for i in 0..8usize {
            if rlist & (1 << i) != 0 {
                let data = self.pop_stack();
                if i != 7 {
                    self.mcu.r[i] = data;
                }
            }
        }
    }

    pub(super) fn op_stm(&mut self, _operand: u8) {
        let rlist = self.read_code_advance();
        for i in (0..8usize).rev() {
            if rlist & (1 << i) != 0 {
                let mut data = self.mcu.r[i];
                if i == 7 {
                    data = data.wrapping_sub(2);
                }
                self.push_stack(data);
            }
        }
    }

    pub(super) fn op_trapa(&mut self, _operand: u8) {
        let opcode = u32::from(self.read_code_advance());
        if (opcode & 0xf0) == 0x10 {
            self.interrupt_trapa(opcode & 0x0f);
        }
    }

    pub(super) fn op_pjsr(&mut self, _operand: u8) {
        let page = self.read_code_advance();
        let mut address = u16::from(self.read_code_advance()) << 8;
        address |= u16::from(self.read_code_advance());
        self.push_stack(self.mcu.pc);
        self.push_stack(u16::from(self.mcu.cp));
        self.mcu.cp = page;
        self.mcu.pc = address;
    }

    pub(super) fn op_jsr(&mut self, _operand: u8) {
        let mut address = u16::from(self.read_code_advance()) << 8;
        address |= u16::from(self.read_code_advance());
        self.push_stack(self.mcu.pc);
        self.mcu.pc = address;
    }

    pub(super) fn op_rte(&mut self, _operand: u8) {
        self.mcu.sr = self.pop_stack();
        self.mcu.cp = self.pop_stack() as u8;
        self.mcu.pc = self.pop_stack();
        self.mcu.ex_ignore = 1;
    }

    pub(super) fn op_bcc(&mut self, operand: u8) {
        let disp: u16;
        if operand & 0x10 != 0 {
            let mut d = u16::from(self.read_code_advance()) << 8;
            d |= u16::from(self.read_code_advance());
            disp = d;
        } else {
            disp = self.read_code_advance() as i8 as u16;
        }
        let cond = operand & 0x0f;

        let n = u32::from(self.mcu.sr & STATUS_N != 0);
        let c = u32::from(self.mcu.sr & STATUS_C != 0);
        let z = u32::from(self.mcu.sr & STATUS_Z != 0);
        let v = u32::from(self.mcu.sr & STATUS_V != 0);

        let branch = match cond {
            0x0 => true,
            0x1 => false,
            0x2 => (c | z) == 0,
            0x3 => (c | z) == 1,
            0x4 => c == 0,
            0x5 => c == 1,
            0x6 => z == 0,
            0x7 => z == 1,
            0x8 => v == 0,
            0x9 => v == 1,
            0xa => n == 0,
            0xb => n == 1,
            0xc => (n ^ v) == 0,
            0xd => (n ^ v) == 1,
            0xe => (z | (n ^ v)) == 0,
            _ => (z | (n ^ v)) == 1,
        };

        if branch {
            self.mcu.pc = self.mcu.pc.wrapping_add(disp);
        }
    }

    pub(super) fn op_rts(&mut self, _operand: u8) {
        self.mcu.pc = self.pop_stack();
    }

    pub(super) fn op_rtd(&mut self, operand: u8) {
        let imm = i16::from(self.read_code_advance() as i8);
        self.mcu.pc = self.pop_stack();

        if operand == 0x14 {
            self.mcu.r[7] = self.mcu.r[7].wrapping_add(imm as u16);
            // if (mcu.r[7] & 1) MCU_ErrorTrap();
        }
        // 0x1c: TODO (원본도 ErrorTrap 뿐)
    }

    pub(super) fn op_jmp(&mut self, operand: u8) {
        if operand == 0x11 {
            let opcode = self.read_code_advance();
            let opcode_h = opcode >> 3;
            let mut opcode_l = usize::from(opcode & 0x07);
            if opcode == 0x19 {
                self.mcu.cp = self.pop_stack() as u8;
                self.mcu.pc = self.pop_stack();
            } else if opcode_h == 0x19 {
                self.push_stack(self.mcu.pc);
                self.push_stack(u16::from(self.mcu.cp));
                opcode_l &= !1;
                self.mcu.cp = (self.mcu.r[opcode_l] & 0xff) as u8;
                self.mcu.pc = self.mcu.r[opcode_l + 1];
            } else if opcode_h == 0x1a {
                self.mcu.pc = self.mcu.r[opcode_l];
            } else if opcode_h == 0x1b {
                self.push_stack(self.mcu.pc);
                self.mcu.pc = self.mcu.r[opcode_l];
            }
        } else if operand == 0x01 {
            let mut opcode = self.read_code_advance();
            let reg = usize::from(opcode & 0x07);
            opcode >>= 3;
            if opcode == 0x17 {
                let disp = self.read_code_advance() as i8 as u16;
                self.mcu.r[reg] = self.mcu.r[reg].wrapping_sub(1);
                if self.mcu.r[reg] != 0xffff {
                    self.mcu.pc = self.mcu.pc.wrapping_add(disp);
                }
            }
        } else if operand == 0x10 {
            let mut addr = u32::from(self.read_code_advance()) << 8;
            addr |= u32::from(self.read_code_advance());
            self.mcu.pc = addr as u16;
        } else if operand == 0x06 {
            let mut opcode = self.read_code_advance();
            let reg = usize::from(opcode & 0x07);
            opcode >>= 3;
            if opcode == 0x17 {
                let disp = self.read_code_advance() as i8 as u16;
                let z = self.mcu.sr & STATUS_Z != 0;
                if z {
                    self.mcu.r[reg] = self.mcu.r[reg].wrapping_sub(1);
                    if self.mcu.r[reg] != 0xffff {
                        self.mcu.pc = self.mcu.pc.wrapping_add(disp);
                    }
                }
            }
        } else if operand == 0x07 {
            let mut opcode = self.read_code_advance();
            let reg = usize::from(opcode & 0x07);
            opcode >>= 3;
            if opcode == 0x17 {
                let disp = self.read_code_advance() as i8 as u16;
                let z = self.mcu.sr & STATUS_Z != 0;
                if !z {
                    self.mcu.r[reg] = self.mcu.r[reg].wrapping_sub(1);
                    if self.mcu.r[reg] != 0xffff {
                        self.mcu.pc = self.mcu.pc.wrapping_add(disp);
                    }
                }
            }
        }
    }

    pub(super) fn op_bsr(&mut self, operand: u8) {
        let disp: u16;
        if operand == 0x0e {
            disp = self.read_code_advance() as i8 as u16;
        } else {
            let mut d = u16::from(self.read_code_advance()) << 8;
            d |= u16::from(self.read_code_advance());
            disp = d;
        }
        self.push_stack(self.mcu.pc);
        self.mcu.pc = self.mcu.pc.wrapping_add(disp);
    }

    pub(super) fn op_pjmp(&mut self, _operand: u8) {
        let page = self.read_code_advance();
        let mut address = u16::from(self.read_code_advance()) << 8;
        address |= u16::from(self.read_code_advance());
        self.mcu.cp = page;
        self.mcu.pc = address;
    }

    // ------------------------------------------------------------------ 일반 피연산자
    fn operand_read(&mut self) -> u32 {
        match self.op_type {
            GENERAL_DIRECT => {
                if self.op_size != 0 {
                    return u32::from(self.mcu.r[usize::from(self.op_reg)]);
                }
                u32::from(self.mcu.r[usize::from(self.op_reg)] & 0xff)
            }
            GENERAL_INDIRECT | GENERAL_ABSOLUTE => {
                if self.op_size != 0 {
                    if self.op_ea & 1 != 0 {
                        self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
                    }
                    return u32::from(self.mcu_read16(Self::get_address(self.op_ep, self.op_ea)));
                }
                u32::from(self.mcu_read(Self::get_address(self.op_ep, self.op_ea)))
            }
            GENERAL_IMMEDIATE => u32::from(self.op_data),
            _ => 0,
        }
    }

    fn operand_write(&mut self, data: u32) {
        match self.op_type {
            GENERAL_DIRECT => {
                if self.op_size != 0 {
                    self.mcu.r[usize::from(self.op_reg)] = data as u16;
                } else {
                    let r = &mut self.mcu.r[usize::from(self.op_reg)];
                    *r &= 0xff00;
                    *r |= (data & 0xff) as u16;
                }
            }
            GENERAL_INDIRECT | GENERAL_ABSOLUTE => {
                if self.op_size != 0 {
                    if self.op_ea & 1 != 0 {
                        self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
                    }
                    self.mcu_write16(Self::get_address(self.op_ep, self.op_ea), data as u16);
                } else {
                    self.mcu_write(Self::get_address(self.op_ep, self.op_ea), data as u8);
                }
            }
            GENERAL_IMMEDIATE => self.interrupt_exception(EXCEPTION_SOURCE_INVALID_INSTRUCTION),
            _ => {}
        }
    }

    pub(super) fn operand_general(&mut self, operand: u8) {
        let mut ty = GENERAL_DIRECT;
        let mut disp: u32 = 0;
        let mut increase = INCREASE_NONE;
        let reg: u32;
        let siz: u32;
        let mut data: u32 = 0;
        let mut addr: u32 = 0;
        let mut addrpage: u32 = 0;
        let mut ea: u32 = 0;
        let mut ep: u32 = 0;
        if operand & 0x08 != 0 {
            siz = OPERAND_WORD;
        } else {
            siz = OPERAND_BYTE;
        }
        reg = u32::from(operand & 0x07);
        match operand & 0xf0 {
            0xa0 => ty = GENERAL_DIRECT,
            0xd0 => ty = GENERAL_INDIRECT,
            0xe0 => {
                ty = GENERAL_INDIRECT;
                disp = self.read_code_advance() as i8 as u32;
            }
            0xf0 => {
                ty = GENERAL_INDIRECT;
                disp = u32::from(self.read_code_advance());
                disp <<= 8;
                disp |= u32::from(self.read_code_advance());
            }
            0xb0 => {
                ty = GENERAL_INDIRECT;
                increase = INCREASE_DECREASE;
            }
            0xc0 => {
                ty = GENERAL_INDIRECT;
                increase = INCREASE_INCREASE;
            }
            0x00 => {
                if reg == 5 {
                    ty = GENERAL_ABSOLUTE;
                    addr = u32::from(self.mcu.br) << 8;
                    addr |= u32::from(self.read_code_advance());
                    addrpage = 0;
                } else if reg == 4 {
                    ty = GENERAL_IMMEDIATE;
                    data = u32::from(self.read_code_advance());
                    if siz != 0 {
                        data <<= 8;
                        data |= u32::from(self.read_code_advance());
                    }
                }
            }
            0x10 => {
                if reg == 5 {
                    ty = GENERAL_ABSOLUTE;
                    addr = u32::from(self.read_code_advance()) << 8;
                    addr |= u32::from(self.read_code_advance());
                    addrpage = u32::from(self.mcu.dp);
                }
            }
            _ => {}
        }
        if ty == GENERAL_INDIRECT {
            let ri = reg as usize;
            if increase == INCREASE_DECREASE {
                if siz != 0 || reg == 7 {
                    self.mcu.r[ri] = self.mcu.r[ri].wrapping_sub(2);
                } else {
                    self.mcu.r[ri] = self.mcu.r[ri].wrapping_sub(1);
                }
            }
            ea = u32::from(self.mcu.r[ri]).wrapping_add(disp);
            if increase == INCREASE_INCREASE {
                if siz != 0 || reg == 7 {
                    self.mcu.r[ri] = self.mcu.r[ri].wrapping_add(2);
                } else {
                    self.mcu.r[ri] = self.mcu.r[ri].wrapping_add(1);
                }
            }

            ea &= 0xffff;

            ep = self.get_page_for_register(reg) & 0xff;
        } else if ty == GENERAL_ABSOLUTE {
            ea = addr & 0xffff;

            ep = addrpage & 0xff;
        }

        let mut opcode = self.read_code_advance();
        self.opcode_extended = u8::from(opcode == 0x00);
        if self.opcode_extended != 0 {
            opcode = self.read_code_advance();
        }
        let opcode_reg = opcode & 0x07;
        opcode >>= 3;

        self.op_type = ty;
        self.op_ea = ea as u16;
        self.op_ep = ep as u8;
        self.op_size = siz as u8;
        self.op_reg = reg as u8;
        self.op_data = data as u16;
        self.op_status = 0;

        self.opcode_dispatch(opcode, opcode_reg);
    }

    fn set_status_common(&mut self, val: u32, siz: u32) {
        let val = if siz != 0 { val & 0xffff } else { val & 0xff };
        if siz != 0 {
            self.set_status(val & 0x8000 != 0, STATUS_N);
        } else {
            self.set_status(val & 0x80 != 0, STATUS_N);
        }
        self.set_status(val == 0, STATUS_Z);
        self.set_status(false, STATUS_V);
    }

    // ------------------------------------------------------------------ 짧은 꼴
    pub(super) fn op_short_move(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let data = self.read_code_advance();
        self.mcu.r[reg] &= 0xff00;
        self.mcu.r[reg] |= u16::from(data);
        self.set_status_common(u32::from(data), 0);
    }

    pub(super) fn op_short_movi(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let mut data = u16::from(self.read_code_advance()) << 8;
        data |= u16::from(self.read_code_advance());
        self.mcu.r[reg] = data;
        self.set_status_common(u32::from(data), 1);
    }

    pub(super) fn op_short_movf(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let siz = opcode & 0x08 != 0;
        let disp = self.read_code_advance() as i8;
        let mut addr = i32::from(self.mcu.r[6]).wrapping_add(i32::from(disp)) as u32 & 0xffff;
        addr |= u32::from(self.mcu.tp) << 16;
        if opcode & 0x10 == 0 {
            if siz {
                let data = self.mcu_read16(addr);
                self.mcu.r[reg] &= 0xff00;
                self.mcu.r[reg] |= data;
                self.set_status_common(u32::from(data), 0);
            } else {
                let data = u16::from(self.mcu_read(addr));
                self.mcu.r[reg] = data;
                self.set_status_common(u32::from(data), 1);
            }
        } else if siz {
            let data = self.mcu.r[reg] & 0xff;
            self.mcu_write(addr, data as u8);
            self.set_status_common(u32::from(data), 0);
        } else {
            let data = self.mcu.r[reg];
            self.mcu_write16(addr, data);
            self.set_status_common(u32::from(data), 1);
        }
    }

    pub(super) fn op_short_movl(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let siz = opcode & 0x08 != 0;
        let mut addr = u16::from(self.mcu.br) << 8;
        addr |= u16::from(self.read_code_advance());
        if siz {
            if addr & 1 != 0 {
                self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
            }
            let data = self.mcu_read16(u32::from(addr));
            self.mcu.r[reg] = data;
            self.set_status_common(u32::from(data), 1);
        } else {
            let data = self.mcu_read(u32::from(addr));
            self.mcu.r[reg] &= 0xff00;
            self.mcu.r[reg] |= u16::from(data);
            self.set_status_common(u32::from(data), 0);
        }
    }

    pub(super) fn op_short_movs(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let siz = opcode & 0x08 != 0;
        let mut addr = u16::from(self.mcu.br) << 8;
        addr |= u16::from(self.read_code_advance());
        if siz {
            if addr & 1 != 0 {
                self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
            }
            let data = self.mcu.r[reg];
            self.mcu_write16(u32::from(addr), data);
            self.set_status_common(u32::from(data), 1);
        } else {
            let data = self.mcu.r[reg] & 0xff;
            self.mcu_write(u32::from(addr), data as u8);
            self.set_status_common(u32::from(data), 0);
        }
    }

    pub(super) fn op_short_cmp(&mut self, opcode: u8) {
        let reg = usize::from(opcode & 0x07);
        let siz = u32::from(opcode & 0x08 != 0);
        let t2: i32;
        if siz != 0 {
            let mut t = i32::from(self.read_code_advance()) << 8;
            t |= i32::from(self.read_code_advance());
            t2 = t;
        } else {
            t2 = i32::from(self.read_code_advance());
        }
        let t1 = i32::from(self.mcu.r[reg]);
        self.sub_common(t1, t2, 0, siz);
    }

    // ------------------------------------------------------------------ 일반 피연산자 뒤 명령
    pub(super) fn opc_movg_immediate(&mut self, _opcode: u8, opcode_reg: u8) {
        let mem = self.op_type == GENERAL_INDIRECT || self.op_type == GENERAL_ABSOLUTE;
        if opcode_reg == 6 && mem {
            let data = self.read_code_advance() as i8 as u32;
            self.operand_write(data);
            self.set_status_common(data, u32::from(self.op_size));
        } else if opcode_reg == 7 && mem {
            let mut data = u32::from(self.read_code_advance()) << 8;
            data |= u32::from(self.read_code_advance());
            self.operand_write(data);
            self.set_status_common(data, u32::from(self.op_size));
        } else if opcode_reg == 4 && mem && u32::from(self.op_size) == OPERAND_BYTE {
            let t1 = self.operand_read();
            let t2 = u32::from(self.read_code_advance());
            self.sub_common(t1 as i32, t2 as i32, 0, OPERAND_BYTE);
        } else if opcode_reg == 4 && mem && u32::from(self.op_size) == OPERAND_WORD {
            let t1 = self.operand_read();
            let t2 = u32::from(self.read_code_advance() as i8 as u16);
            self.sub_common(t1 as i32, t2 as i32, 0, OPERAND_WORD);
        } else if opcode_reg == 5 && mem && u32::from(self.op_size) == OPERAND_WORD {
            let t1 = self.operand_read();
            let mut t2 = u32::from(self.read_code_advance()) << 8;
            t2 |= u32::from(self.read_code_advance());
            self.sub_common(t1 as i32, t2 as i32, 0, OPERAND_WORD);
        } else if opcode_reg == 5 && mem && u32::from(self.op_size) == OPERAND_BYTE {
            let t1 = self.operand_read();
            let mut t2 = u32::from(self.read_code_advance()) << 8;
            t2 |= u32::from(self.read_code_advance());
            self.sub_common(t1 as i32, t2 as i32, 0, OPERAND_BYTE);
        }
    }

    pub(super) fn opc_bset_orc(&mut self, _opcode: u8, opcode_reg: u8) {
        if self.op_type == GENERAL_IMMEDIATE {
            // ORC
            let data = self.operand_read();
            let mut val = self.control_register_read(u32::from(opcode_reg), u32::from(self.op_size));
            val |= data;
            self.control_register_write(u32::from(opcode_reg), u32::from(self.op_size), val);
            if opcode_reg >= 2 {
                self.set_status_common(val, u32::from(self.op_size));
            }
            self.mcu.ex_ignore = 1;
        } else {
            // BSET
            let mut data = self.operand_read();
            let bit = u32::from(self.mcu.r[usize::from(opcode_reg)] & 0x0f);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
            data |= 1u32 << bit;
            self.operand_write(data);
        }
    }

    pub(super) fn opc_bclr_andc(&mut self, _opcode: u8, opcode_reg: u8) {
        if self.op_type == GENERAL_IMMEDIATE {
            // ANDC
            let data = self.operand_read();
            let mut val = self.control_register_read(u32::from(opcode_reg), u32::from(self.op_size));
            val &= data;
            self.control_register_write(u32::from(opcode_reg), u32::from(self.op_size), val);
            if opcode_reg >= 2 {
                self.set_status_common(val, u32::from(self.op_size));
            }
            self.mcu.ex_ignore = 1;
        } else {
            // BCLR
            let mut data = self.operand_read();
            let bit = u32::from(self.mcu.r[usize::from(opcode_reg)] & 0x0f);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
            data &= !(1u32 << bit);
            self.operand_write(data);
        }
    }

    pub(super) fn opc_btst(&mut self, _opcode: u8, opcode_reg: u8) {
        if self.op_type != GENERAL_IMMEDIATE {
            let data = self.operand_read();
            let bit = u32::from(self.mcu.r[usize::from(opcode_reg)] & 0x0f);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
        }
    }

    pub(super) fn opc_clr(&mut self, _opcode: u8, opcode_reg: u8) {
        let ty = self.op_type;
        let size = u32::from(self.op_size);
        let oreg = usize::from(self.op_reg);
        if opcode_reg == 3 && ty != GENERAL_IMMEDIATE {
            // CLR
            self.operand_write(0);
            self.set_status(false, STATUS_N);
            self.set_status(true, STATUS_Z);
            self.set_status(false, STATUS_V);
            self.set_status(false, STATUS_C);
        } else if opcode_reg == 6 && ty != GENERAL_IMMEDIATE {
            // TST
            let data = self.operand_read();
            self.set_status_common(data, size);
            self.set_status(false, STATUS_C);
        } else if opcode_reg == 2 && ty == GENERAL_DIRECT && size == 0 {
            // EXTU
            let data = u32::from(self.mcu.r[oreg] as u8);
            self.mcu.r[oreg] = data as u16;
            self.set_status(false, STATUS_N);
            self.set_status(data == 0, STATUS_Z);
            self.set_status(false, STATUS_V);
            self.set_status(false, STATUS_C);
        } else if opcode_reg == 0 && ty == GENERAL_DIRECT && size == 0 {
            // SWAP
            let data = u32::from(self.mcu.r[oreg]);
            let data_h = data >> 8;
            let data_l = data & 0xff;
            let data = (data_l << 8) | data_h;
            self.mcu.r[oreg] = data as u16;
            self.set_status_common(data, OPERAND_WORD);
        } else if opcode_reg == 5 && ty != GENERAL_IMMEDIATE {
            // NOT
            let mut data = self.operand_read();
            data = !data;
            self.operand_write(data);
            self.set_status_common(data, size);
        } else if opcode_reg == 4 && ty != GENERAL_IMMEDIATE {
            // NEG
            let data = self.operand_read();
            let data = self.sub_common(0, data as i32, 0, size) as u32;
            self.operand_write(data);
        } else if opcode_reg == 1 && ty == GENERAL_DIRECT && size == 0 {
            // EXTS
            let data = u32::from(self.mcu.r[oreg]);
            self.mcu.r[oreg] = data as i8 as u16;
            self.set_status_common(data, OPERAND_WORD);
        }
    }

    pub(super) fn opc_ldc(&mut self, _opcode: u8, opcode_reg: u8) {
        let data = self.operand_read();
        self.control_register_write(u32::from(opcode_reg), u32::from(self.op_size), data);
        self.mcu.ex_ignore = 1;
    }

    pub(super) fn opc_stc(&mut self, _opcode: u8, opcode_reg: u8) {
        let data = self.control_register_read(u32::from(opcode_reg), u32::from(self.op_size));
        self.operand_write(data);
    }

    pub(super) fn opc_bset(&mut self, opcode: u8, opcode_reg: u8) {
        if self.op_type != GENERAL_IMMEDIATE {
            let mut data = self.operand_read();
            let bit = u32::from(opcode_reg) | (u32::from(opcode & 1) << 3);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
            data |= 1u32 << bit;
            self.operand_write(data);
        }
    }

    pub(super) fn opc_bclr(&mut self, opcode: u8, opcode_reg: u8) {
        if self.op_type != GENERAL_IMMEDIATE {
            let mut data = self.operand_read();
            let bit = u32::from(opcode_reg) | (u32::from(opcode & 1) << 3);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
            data &= !(1u32 << bit);
            self.operand_write(data);
        }
    }

    pub(super) fn opc_movg(&mut self, opcode: u8, opcode_reg: u8) {
        if self.opcode_extended != 0 {
            // 0x12: FIXME (원본도 ErrorTrap 뿐)
        } else {
            let d = opcode & 2 != 0;
            let ore = usize::from(opcode_reg);
            let oreg = usize::from(self.op_reg);
            if d {
                if self.op_type == GENERAL_DIRECT {
                    // XCH
                    if self.op_size != 0 {
                        let r1 = self.mcu.r[ore];
                        let r2 = self.mcu.r[oreg];
                        self.mcu.r[ore] = r2;
                        self.mcu.r[oreg] = r1;
                    }
                } else {
                    let data = u32::from(self.mcu.r[ore]);
                    self.operand_write(data);
                    self.set_status_common(data, u32::from(self.op_size));
                }
            } else {
                let data = self.operand_read();
                if self.op_size != 0 {
                    self.mcu.r[ore] = data as u16;
                } else {
                    self.mcu.r[ore] &= 0xff00;
                    self.mcu.r[ore] |= (data & 0xff) as u16;
                }
                self.set_status_common(data, u32::from(self.op_size));
            }
        }
    }

    pub(super) fn opc_btsti(&mut self, opcode: u8, opcode_reg: u8) {
        if self.op_type != GENERAL_IMMEDIATE {
            let data = self.operand_read();
            let bit = u32::from(opcode_reg) | (u32::from(opcode & 1) << 3);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
        }
    }

    pub(super) fn opc_bnoti(&mut self, opcode: u8, opcode_reg: u8) {
        if self.op_type != GENERAL_IMMEDIATE {
            let mut data = self.operand_read();
            let bit = u32::from(opcode_reg) | (u32::from(opcode & 1) << 3);
            self.set_status(data & (1u32 << bit) == 0, STATUS_Z);
            data ^= 1u32 << bit;
            self.operand_write(data);
        }
    }

    pub(super) fn opc_or(&mut self, _opcode: u8, opcode_reg: u8) {
        let data = self.operand_read();
        let ore = usize::from(opcode_reg);
        self.mcu.r[ore] |= data as u16;
        self.set_status_common(u32::from(self.mcu.r[ore]), u32::from(self.op_size));
    }

    pub(super) fn opc_cmp(&mut self, _opcode: u8, opcode_reg: u8) {
        let t1 = i32::from(self.mcu.r[usize::from(opcode_reg)]);
        let t2 = self.operand_read() as i32;
        self.sub_common(t1, t2, 0, u32::from(self.op_size));
    }

    pub(super) fn opc_addq(&mut self, _opcode: u8, opcode_reg: u8) {
        let t1 = self.operand_read() as i32;
        let mut t2 = 0;
        match opcode_reg {
            0 => t2 = 1,
            1 => t2 = 2,
            4 => t2 = -1,
            5 => t2 = -2,
            _ => {}
        }
        let t1 = self.add_common(t1, t2, 0, u32::from(self.op_size));
        self.operand_write(t1 as u32);
    }

    pub(super) fn opc_add(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let t1 = i32::from(self.mcu.r[ore]);
        let t2 = self.operand_read() as i32;
        let t1 = self.add_common(t1, t2, 0, u32::from(self.op_size));
        if self.op_size != 0 {
            self.mcu.r[ore] = t1 as u16;
        } else {
            self.mcu.r[ore] &= 0xff00;
            self.mcu.r[ore] |= (t1 & 0xff) as u16;
        }
    }

    pub(super) fn opc_sub(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let t1 = i32::from(self.mcu.r[ore]);
        let t2 = self.operand_read() as i32;
        let t1 = self.sub_common(t1, t2, 0, u32::from(self.op_size));
        if self.op_size != 0 {
            self.mcu.r[ore] = t1 as u16;
        } else {
            self.mcu.r[ore] &= 0xff00;
            self.mcu.r[ore] |= (t1 & 0xff) as u16;
        }
    }

    pub(super) fn opc_subs(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let t1 = i32::from(self.mcu.r[ore]);
        let t2 = self.operand_read() as i32;
        if self.op_size != 0 {
            self.mcu.r[ore] = t1.wrapping_sub(t2) as u16;
        } else {
            self.mcu.r[ore] = t1.wrapping_sub(i32::from(t2 as i8)) as u16;
        }
    }

    pub(super) fn opc_and(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let mut data = u32::from(self.mcu.r[ore]);
        data &= self.operand_read();
        if self.op_size != 0 {
            self.mcu.r[ore] = data as u16;
        } else {
            self.mcu.r[ore] &= 0xff00;
            self.mcu.r[ore] |= (data & 0xff) as u16;
        }
        self.set_status_common(u32::from(self.mcu.r[ore]), u32::from(self.op_size));
    }

    pub(super) fn opc_shlr(&mut self, _opcode: u8, opcode_reg: u8) {
        if self.op_type == GENERAL_IMMEDIATE {
            return;
        }
        let size = u32::from(self.op_size);
        match opcode_reg {
            0x03 => {
                // SHLR
                let mut data = self.operand_read();
                let c = data & 1;
                data >>= 1;
                self.operand_write(data);
                self.set_status(c != 0, STATUS_C);
                self.set_status_common(data, size);
            }
            0x02 | 0x00 => {
                // SHLL / SHAL
                let mut data = self.operand_read();
                let c = if size != 0 { data & 0x8000 != 0 } else { data & 0x80 != 0 };
                data <<= 1;
                self.operand_write(data);
                self.set_status(c, STATUS_C);
                self.set_status_common(data, size);
            }
            0x06 => {
                // ROTXL
                let mut data = self.operand_read();
                let bit = u32::from(self.mcu.sr & STATUS_C != 0);
                let c = if size != 0 { data & 0x8000 != 0 } else { data & 0x80 != 0 };
                data <<= 1;
                data |= bit;
                self.operand_write(data);
                self.set_status(c, STATUS_C);
                self.set_status_common(data, size);
            }
            0x04 => {
                // ROTL
                let mut data = self.operand_read();
                let c = if size != 0 { data & 0x8000 != 0 } else { data & 0x80 != 0 };
                data <<= 1;
                data |= u32::from(c);
                self.operand_write(data);
                self.set_status(c, STATUS_C);
                self.set_status_common(data, size);
            }
            0x01 => {
                // SHAR
                let mut data = self.operand_read();
                let c = data & 0x1;
                let msb;
                if size != 0 {
                    msb = data & 0x8000;
                    data &= 0xffff;
                } else {
                    msb = data & 0x80;
                    data &= 0xff;
                }
                data >>= 1;
                data |= msb;
                self.operand_write(data);
                self.set_status(c != 0, STATUS_C);
                self.set_status_common(data, size);
            }
            0x05 => {
                // ROTR
                let mut data = self.operand_read();
                let c = data & 0x1;
                data >>= 1;
                if size != 0 {
                    data |= c << 15;
                } else {
                    data |= c << 7;
                }
                self.operand_write(data);
                self.set_status(c != 0, STATUS_C);
                self.set_status_common(data, size);
            }
            _ => {}
        }
    }

    pub(super) fn opc_mulxu(&mut self, _opcode: u8, opcode_reg: u8) {
        let mut opcode_reg = usize::from(opcode_reg);
        let mut t1 = self.operand_read();
        let mut t2 = u32::from(self.mcu.r[opcode_reg]);
        let n;
        if self.op_size == 0 {
            t2 &= 0xff;
        }
        t1 = t1.wrapping_mul(t2);

        if self.op_size != 0 {
            opcode_reg &= !1;
            self.mcu.r[opcode_reg] = (t1 >> 16) as u16;
            self.mcu.r[opcode_reg | 1] = t1 as u16;
            n = t1 & 0x8000_0000 != 0;
        } else {
            t1 &= 0xffff;
            self.mcu.r[opcode_reg] = t1 as u16;
            n = t1 & 0x8000 != 0;
        }
        let z = t1 == 0;
        self.set_status(n, STATUS_N);
        self.set_status(z, STATUS_Z);
        self.set_status(false, STATUS_V);
        self.set_status(false, STATUS_C);
    }

    pub(super) fn opc_divxu(&mut self, _opcode: u8, opcode_reg: u8) {
        let mut opcode_reg = usize::from(opcode_reg);
        let t1 = self.operand_read();

        if t1 == 0 {
            // MCU_ErrorTrap(); // FIXME: implement proper exception
            self.set_status(false, STATUS_N);
            self.set_status(true, STATUS_Z);
            self.set_status(false, STATUS_V);
            self.set_status(false, STATUS_C);
            return;
        }

        if self.op_size != 0 {
            opcode_reg &= !1;
            let mut t2 = u32::from(self.mcu.r[opcode_reg]) << 16;
            t2 |= u32::from(self.mcu.r[opcode_reg | 1]);

            let r = t2 % t1;
            let q = t2 / t1;

            if q > u32::from(u16::MAX) {
                self.set_status(false, STATUS_N);
                self.set_status(false, STATUS_Z);
                self.set_status(true, STATUS_V);
                self.set_status(false, STATUS_C);
            } else {
                self.mcu.r[opcode_reg] = r as u16;
                self.mcu.r[opcode_reg | 1] = q as u16;
                self.set_status_common(q, OPERAND_WORD);
                self.set_status(false, STATUS_C);
            }
        } else {
            let t2 = u32::from(self.mcu.r[opcode_reg]);

            let mut r = t2 % t1;
            let mut q = t2 / t1;
            if q > u32::from(u8::MAX) {
                self.set_status(false, STATUS_N);
                self.set_status(false, STATUS_Z);
                self.set_status(true, STATUS_V);
                self.set_status(false, STATUS_C);
            } else {
                r &= 0xff;
                q &= 0xff;
                self.mcu.r[opcode_reg] = ((r << 8) | q) as u16;
                self.set_status_common(q, OPERAND_BYTE);
                self.set_status(false, STATUS_C);
            }
        }
    }

    pub(super) fn opc_adds(&mut self, _opcode: u8, opcode_reg: u8) {
        let mut data = self.operand_read();
        if self.op_size == 0 {
            data = data as i8 as u32;
        }
        let ore = usize::from(opcode_reg);
        self.mcu.r[ore] = self.mcu.r[ore].wrapping_add(data as u16);
    }

    pub(super) fn opc_xor(&mut self, _opcode: u8, opcode_reg: u8) {
        let data = self.operand_read();
        let ore = usize::from(opcode_reg);
        self.mcu.r[ore] ^= data as u16;
        self.set_status_common(u32::from(self.mcu.r[ore]), u32::from(self.op_size));
    }

    pub(super) fn opc_addx(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let t1 = i32::from(self.mcu.r[ore]);
        let t2 = self.operand_read() as i32;
        let c = i32::from(self.mcu.sr & STATUS_C != 0);
        let z = self.mcu.sr & STATUS_Z != 0;
        let t1 = self.add_common(t1, t2, c, u32::from(self.op_size));
        if !z {
            self.set_status(false, STATUS_Z);
        }

        if self.op_size != 0 {
            self.mcu.r[ore] = t1 as u16;
        } else {
            self.mcu.r[ore] &= 0xff00;
            self.mcu.r[ore] |= (t1 & 0xff) as u16;
        }
    }

    pub(super) fn opc_subx(&mut self, _opcode: u8, opcode_reg: u8) {
        let ore = usize::from(opcode_reg);
        let t1 = i32::from(self.mcu.r[ore]);
        let t2 = self.operand_read() as i32;
        let c = i32::from(self.mcu.sr & STATUS_C != 0);
        let t1 = self.sub_common(t1, t2, c, u32::from(self.op_size));
        if self.op_size != 0 {
            self.mcu.r[ore] = t1 as u16;
        } else {
            self.mcu.r[ore] &= 0xff00;
            self.mcu.r[ore] |= (t1 & 0xff) as u16;
        }
    }
}

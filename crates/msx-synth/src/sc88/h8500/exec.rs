// made in Kim.T.W. 수정일 : 2026-12-10
//! 명령 실행과 해독 칸 만들기 (원본 `exec.cpp`).
//!
//! 처음 실행하는 주소는 해독해서 `Cell` 에 담는다. 칸에는 연산·피연산자 꼴·길이와 미리 계산한 상태 수가 들어 있어서
//! 다음부터는 해독 없이 바로 실행한다.

use super::cpu::*;
use super::decode::{self, ea_is_memory, flags::*, DecodedInsn, EaMode, Op, Size};
use super::timing::{
    base_timing, bus_is_16bit, fetch_bus_cycles, fetch_penalty, operand_bus_cycles, parity_adjustment, BusClass, ExecCond,
};
use super::{cache_index, Host, A_KIND_SHIFT, A_NOEXEC, H8500, K_REG};

/// 해독 결과 한 칸 (16바이트).
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub op: Op,
    pub size: Size,
    pub ea: EaMode,
    pub flags: u8,
    /// EA 레지스터(위 4비트) | OP 레지스터·제어 레지스터·조건·벡터(아래 4비트). @aa:24 이면 페이지.
    pub r: u8,
    /// 명령 길이(아래 3비트) | 비트 번호·SCB 조건(위 4비트)
    pub x: u8,
    /// 상태 수, 기본 결과 (분기 안 함, 예외 없음). 정적 부분만.
    pub cyc: u8,
    /// 상태 수, 다른 결과 (분기함, 0 으로 나눔, 트랩)
    pub cyc2: u8,
    /// 메모리 피연산자 바이트 수 I (기본 결과)
    pub icnt: u8,
    pub icnt2: u8,
    /// 숫자·변위·절대 주소·레지스터 목록
    pub imm: u16,
    /// OP 쪽 숫자 (MOV/CMP/ADD:Q #xx,<EAd>)
    pub imm2: u16,
}

impl Cell {
    pub const ZERO: Cell = Cell {
        op: Op::Invalid,
        size: Size::None,
        ea: EaMode::None,
        flags: 0,
        r: 0,
        x: 0,
        cyc: 0,
        cyc2: 0,
        icnt: 0,
        icnt2: 0,
        imm: 0,
        imm2: 0,
    };

    #[inline]
    fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }
}

#[inline]
fn s8(v: u32) -> i32 {
    v as u8 as i8 as i32
}

#[inline]
fn s16(v: u16) -> i32 {
    v as i16 as i32
}

#[inline]
const fn size_mask(w: bool) -> u32 {
    if w {
        0xFFFF
    } else {
        0xFF
    }
}

#[inline]
const fn size_msb(w: bool) -> u32 {
    if w {
        0x8000
    } else {
        0x80
    }
}

fn cond_true(cc: u8, sr: u16) -> bool {
    let c = sr & SR_C != 0;
    let v = sr & SR_V != 0;
    let z = sr & SR_Z != 0;
    let n = sr & SR_N != 0;
    match cc & 15 {
        0 => true,
        1 => false,
        2 => !(c || z),
        3 => c || z,
        4 => !c,
        5 => c,
        6 => !z,
        7 => z,
        8 => !v,
        9 => v,
        10 => !n,
        11 => n,
        12 => n == v,
        13 => n != v,
        14 => !z && (n == v),
        _ => z || (n != v),
    }
}

fn bcd_add(a: u8, b: u8, cin: bool) -> (u8, bool) {
    let mut lo = (a & 0x0F) as u32 + (b & 0x0F) as u32 + cin as u32;
    let mut hi = (a >> 4) as u32 + (b >> 4) as u32;
    if lo > 9 {
        lo -= 10;
        hi += 1;
    }
    let mut carry = false;
    if hi > 9 {
        hi -= 10;
        carry = true;
    }
    (((hi << 4) | lo) as u8, carry)
}

fn bcd_sub(a: u8, b: u8, cin: bool) -> (u8, bool) {
    let mut lo = (a & 0x0F) as i32 - (b & 0x0F) as i32 - cin as i32;
    let mut hi = (a >> 4) as i32 - (b >> 4) as i32;
    if lo < 0 {
        lo += 10;
        hi -= 1;
    }
    let mut borrow = false;
    if hi < 0 {
        hi += 10;
        borrow = true;
    }
    (((hi << 4) | lo) as u8, borrow)
}

impl H8500 {
    #[inline]
    fn get_reg(&self, w: bool, r: usize) -> u32 {
        if w {
            self.cpu.regs.r[r] as u32
        } else {
            (self.cpu.regs.r[r] & 0xFF) as u32
        }
    }

    #[inline]
    fn set_reg(&mut self, w: bool, r: usize, v: u32) {
        if w {
            self.cpu.regs.r[r] = v as u16;
        } else {
            self.cpu.regs.r[r] = (self.cpu.regs.r[r] & 0xFF00) | (v & 0xFF) as u16;
        }
    }

    #[inline]
    fn mrd(&mut self, host: &mut dyn Host, w: bool, a: u32) -> u32 {
        if w {
            self.mem_read16(host, a)
        } else {
            self.mem_read8(host, a)
        }
    }

    #[inline]
    fn mwr(&mut self, host: &mut dyn Host, w: bool, a: u32, v: u32) {
        if w {
            self.mem_write16(host, a, v)
        } else {
            self.mem_write8(host, a, v)
        }
    }

    /// 마지막 접근 칸이 느린 버스일 때 `icnt` 바이트가 더 드는 상태 수 (2.6.1 / 2.6.4 보정과 대기 상태).
    fn opnd_pen(attr: u8, icnt: u32, word: bool) -> u32 {
        const BYTE: [u32; 4] = [0, 2, 0, 2];
        const WORD: [u32; 4] = [0, 1, 2, 4];
        let cls = (attr & 3) as usize;
        let mut pen = ((if word { WORD[cls] } else { BYTE[cls] }) * icnt) >> 1;
        let wait = (attr >> 6) as u32;
        if wait != 0 {
            pen += wait * operand_bus_cycles(BusClass::from_u8(cls as u8), icnt, word);
        }
        pen
    }

    #[inline]
    fn stack_pen(&self, icnt: u8) -> u32 {
        Self::opnd_pen(self.cpu.last_attr, icnt as u32, true)
    }

    #[inline]
    fn ea_pen(&self, c: &Cell, w: bool) -> u32 {
        if ea_is_memory(c.ea) {
            Self::opnd_pen(self.cpu.last_attr, c.icnt as u32, w)
        } else {
            0
        }
    }

    // --- 조건 코드 (표 2-7) --------------------------------------------------------

    fn set_nz(&mut self, w: bool, v: u32) {
        let mut f = self.cpu.regs.sr & !(SR_N | SR_Z);
        let v = v & size_mask(w);
        if v & size_msb(w) != 0 {
            f |= SR_N;
        }
        if v == 0 {
            f |= SR_Z;
        }
        self.cpu.regs.sr = f;
    }

    fn flags_add(&mut self, w: bool, a: u32, b: u32, r: u32, extend: bool) {
        let m = size_mask(w);
        let msb = size_msb(w);
        let mut f = self.cpu.regs.sr & !(SR_N | SR_Z | SR_V | SR_C);
        if r & msb != 0 {
            f |= SR_N;
        }
        if (r & m) == 0 && (!extend || self.cpu.regs.sr & SR_Z != 0) {
            f |= SR_Z;
        }
        if !(a ^ b) & (a ^ r) & msb != 0 {
            f |= SR_V;
        }
        if r & (msb << 1) != 0 {
            f |= SR_C;
        }
        self.cpu.regs.sr = f;
    }

    fn flags_sub(&mut self, w: bool, a: u32, b: u32, r: u32, extend: bool) {
        let m = size_mask(w);
        let msb = size_msb(w);
        let mut f = self.cpu.regs.sr & !(SR_N | SR_Z | SR_V | SR_C);
        if r & msb != 0 {
            f |= SR_N;
        }
        if (r & m) == 0 && (!extend || self.cpu.regs.sr & SR_Z != 0) {
            f |= SR_Z;
        }
        if (a ^ b) & (a ^ r) & msb != 0 {
            f |= SR_V;
        }
        if r & (msb << 1) != 0 {
            f |= SR_C;
        }
        self.cpu.regs.sr = f;
    }

    // --- 유효 주소 (표 1-10) ---------------------------------------------------------

    fn ea_addr(&mut self, c: &Cell, w: bool) -> u32 {
        let n = (c.r >> 4) as usize;
        match c.ea {
            EaMode::RegInd => self.data_addr(n, self.cpu.regs.r[n]),
            EaMode::Disp8 | EaMode::Disp16 => {
                let a = self.cpu.regs.r[n].wrapping_add(c.imm);
                self.data_addr(n, a)
            }
            EaMode::PreDec => {
                // 바이트도 R7(SP) 이면 2 만큼 줄이고 워드 칸의 홀수 쪽(아래 바이트)을 쓴다 (설명서 4.10).
                if !w {
                    if n == 7 {
                        self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_sub(2);
                        return self.data_addr(7, self.cpu.regs.r[7].wrapping_add(1));
                    }
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_sub(1);
                } else {
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_sub(2);
                }
                self.data_addr(n, self.cpu.regs.r[n])
            }
            EaMode::PostInc => {
                // 주소 단계에서 올려 둔다: 포인터이자 목적지인 레지스터는 읽은 값을 가진다 (MOV.W @R0+,R0).
                if !w {
                    if n == 7 {
                        let a = self.data_addr(7, self.cpu.regs.r[7].wrapping_add(1));
                        self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_add(2);
                        return a;
                    }
                    let a = self.data_addr(n, self.cpu.regs.r[n]);
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(1);
                    a
                } else {
                    let a = self.data_addr(n, self.cpu.regs.r[n]);
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(2);
                    a
                }
            }
            EaMode::Abs8 => self.abs8_addr(c.imm as u8),
            _ => self.abs16_addr(c.imm),
        }
    }

    // --- 해독 칸 만들기 --------------------------------------------------------------

    /// 해독을 위해 바이트를 몰래 읽는다 (옆효과 없음).
    fn peek8(&mut self, host: &mut dyn Host, a: u32) -> u8 {
        let a = a & self.cfg.addr_mask();
        let at = self.line_attr(a);
        match (at >> A_KIND_SHIFT) & 3 {
            K_REG => 0xFF,
            _ => host.read8(a),
        }
    }

    pub(crate) fn decode_at(&mut self, host: &mut dyn Host, addr: u32) -> DecodedInsn {
        let page = addr & 0xFF_0000;
        let off = addr as u16;
        let max = self.cpu.max_mode;
        decode::decode(|i| {
            let o = off.wrapping_add(i as u16) as u32;
            let a = if max { page | o } else { o };
            self.peek8(host, a)
        })
    }

    fn static_states(&self, d: &DecodedInsn, pc: u16, fetch_attr: u8, cond: ExecCond, n_regs: u8) -> (u8, u8) {
        let b = base_timing(d, self.cpu.max_mode, cond, n_regs);
        let fc = BusClass::from_u8(fetch_attr & 3);
        let wait = (fetch_attr >> 6) as u32;
        let mut st = b.states as u32;
        if bus_is_16bit(fc) {
            st += parity_adjustment(d, pc & 1 != 0, cond);
        }
        st += fetch_penalty(fc, b.jk as u32);
        if wait != 0 {
            st += wait * fetch_bus_cycles(fc, b.jk as u32);
        }
        (st as u8, b.i)
    }

    fn build_cell(&self, d: &DecodedInsn, pc: u16, fetch_attr: u8) -> Cell {
        let mut c = Cell::ZERO;
        c.op = d.op;
        c.size = d.size;
        c.ea = d.ea;
        c.flags = d.flags;
        c.r = (d.ea_reg << 4) | (d.reg & 0x0F);
        c.x = (d.length & 7) | ((d.aux & 0x0F) << 4);
        match d.op {
            Op::Ldm | Op::Stm => c.imm = d.reg as u16,
            Op::Pjmp | Op::Pjsr if d.ea == EaMode::Abs24 => {
                c.r = ((d.ea_ext as u32) >> 16) as u8;
                c.imm = d.ea_ext as u16;
            }
            _ => {
                if d.ea == EaMode::Imm || d.ea == EaMode::None {
                    c.imm = d.imm as u16;
                } else {
                    c.imm = d.ea_ext as u16;
                }
            }
        }
        let n_regs = if matches!(d.op, Op::Ldm | Op::Stm) { d.reg.count_ones() as u8 } else { 0 };
        let (primary, alternate, two) = match d.op {
            Op::Bcc | Op::Scb | Op::TrapVs => (ExecCond::BranchNotTaken, ExecCond::BranchTaken, true),
            Op::Divxu => (ExecCond::Normal, ExecCond::DivZero, true),
            _ => (ExecCond::Normal, ExecCond::Normal, false),
        };
        let (cy, ic) = self.static_states(d, pc, fetch_attr, primary, n_regs);
        c.cyc = cy;
        c.icnt = ic;
        if two {
            let (cy2, ic2) = self.static_states(d, pc, fetch_attr, alternate, n_regs);
            c.cyc2 = cy2;
            c.icnt2 = ic2;
        }
        if d.has(IMM_SRC) {
            c.imm2 = d.imm as u16;
        }
        c
    }

    /// 주소 `fa`(칸 번호 `i`)를 해독해서 칸에 넣는다.
    fn fill(&mut self, host: &mut dyn Host, pc: u16, fa: u32, i: usize) {
        let at = self.line_attr(fa);
        let mut cell = Cell::ZERO;
        cell.x = 1;
        cell.icnt = if self.cpu.max_mode { 10 } else { 6 };
        if at & A_NOEXEC != 0 {
            cell.op = Op::NoExec;
        } else {
            let d = self.decode_at(host, fa);
            if !d.valid() || (d.has(MAX_MODE_ONLY) && !self.cpu.max_mode) {
                cell.op = Op::Invalid;
            } else {
                cell = self.build_cell(&d, pc, at);
                self.mark_code(fa);
                let last = self.code_addr(pc.wrapping_add(d.length as u16 - 1)) & self.cfg.addr_mask();
                self.mark_code(last);
            }
        }
        let page = if self.cpu.max_mode { self.cpu.regs.cp } else { 0 };
        self.mark_page_used(page);
        self.store_cell(i, fa.wrapping_add(1), cell);
    }

    /// 명령 하나를 실행한다 (PC 가 가리키는 곳).
    pub(crate) fn exec_one(&mut self, host: &mut dyn Host) {
        let pc = self.cpu.regs.pc;
        let fa = self.code_addr(pc) & self.cfg.addr_mask();
        let i = cache_index(fa);
        if self.tag_at(i) != fa.wrapping_add(1) {
            self.fill(host, pc, fa, i);
        }
        let c = self.cell_at(i);
        let len = (c.x & 7) as u16;
        let next = pc.wrapping_add(len);
        let (npc, st) = match c.op {
            Op::Invalid | Op::NoExec => {
                let vec = if c.op == Op::Invalid { VEC_INVALID_INSN } else { VEC_ADDRESS_ERROR };
                self.enter_exception(host, vec, pc, -1);
                let st = self.exception_states() + self.stack_pen(c.icnt);
                (self.cpu.regs.pc, st)
            }
            _ => {
                self.cpu.insn_count += 1;
                self.run_cell(host, &c, next)
            }
        };
        self.cpu.regs.pc = npc;
        self.cpu.cycles += st as u64;
    }

    fn run_cell(&mut self, host: &mut dyn Host, c: &Cell, next: u16) -> (u16, u32) {
        match c.op {
            Op::Mov => {
                if c.has(IMM_SRC) || c.has(STORE) {
                    self.x_rmw(host, c, next)
                } else {
                    self.x_alu(host, c, next)
                }
            }
            Op::Cmp => {
                if c.has(IMM_SRC) {
                    self.x_rmw(host, c, next)
                } else {
                    self.x_alu(host, c, next)
                }
            }
            Op::MovFpe
            | Op::Add
            | Op::Sub
            | Op::And
            | Op::Or
            | Op::Xor
            | Op::Addx
            | Op::Subx
            | Op::Adds
            | Op::Subs
            | Op::Ldc
            | Op::Mulxu
            | Op::Divxu => self.x_alu(host, c, next),
            Op::MovTpe
            | Op::AddQ
            | Op::Neg
            | Op::Not
            | Op::Clr
            | Op::Tst
            | Op::Tas
            | Op::Shal
            | Op::Shar
            | Op::Shll
            | Op::Shlr
            | Op::Rotl
            | Op::Rotr
            | Op::Rotxl
            | Op::Rotxr
            | Op::Bset
            | Op::Bclr
            | Op::Bnot
            | Op::Btst
            | Op::Stc => self.x_rmw(host, c, next),
            Op::Xch => {
                let rs = (c.r >> 4) as usize;
                let rd = (c.r & 7) as usize;
                self.cpu.regs.r.swap(rs, rd);
                (next, c.cyc as u32)
            }
            Op::Swap => {
                let rd = (c.r & 7) as usize;
                let v = self.cpu.regs.r[rd];
                self.cpu.regs.r[rd] = v.rotate_right(8);
                let nv = self.cpu.regs.r[rd] as u32;
                self.set_nz(true, nv);
                self.cpu.regs.sr &= !SR_V;
                (next, c.cyc as u32)
            }
            Op::Exts | Op::Extu => {
                let rd = (c.r & 7) as usize;
                let v = self.cpu.regs.r[rd];
                self.cpu.regs.r[rd] = if c.op == Op::Exts { v as u8 as i8 as i16 as u16 } else { v & 0x00FF };
                let nv = self.cpu.regs.r[rd] as u32;
                self.set_nz(true, nv);
                self.cpu.regs.sr &= !(SR_V | SR_C);
                (next, c.cyc as u32)
            }
            Op::Dadd | Op::Dsub => {
                let rs = (c.r >> 4) as usize;
                let rd = (c.r & 7) as usize;
                let cin = self.cpu.regs.sr & SR_C != 0;
                let (r, out) = if c.op == Op::Dsub {
                    bcd_sub(self.cpu.regs.r[rd] as u8, self.cpu.regs.r[rs] as u8, cin)
                } else {
                    bcd_add(self.cpu.regs.r[rd] as u8, self.cpu.regs.r[rs] as u8, cin)
                };
                self.set_reg(false, rd, r as u32);
                let mut f = self.cpu.regs.sr & !(SR_Z | SR_C);
                if r == 0 && self.cpu.regs.sr & SR_Z != 0 {
                    f |= SR_Z;
                }
                if out {
                    f |= SR_C;
                }
                self.cpu.regs.sr = f;
                (next, c.cyc as u32)
            }
            Op::Andc | Op::Orc | Op::Xorc => {
                let w = c.size == Size::Word;
                let cr = c.r & 7;
                let imm = c.imm as u32 & size_mask(w);
                let cur = self.read_cr(cr, w);
                let r = match c.op {
                    Op::Andc => cur & imm,
                    Op::Orc => cur | imm,
                    _ => cur ^ imm,
                };
                self.write_cr(cr, r, w);
                if cr != 0 && cr != 1 {
                    self.set_nz(w, r);
                    self.cpu.regs.sr &= !SR_V;
                }
                self.raise(PEND_DEFER);
                (next, c.cyc as u32)
            }
            Op::Trapa => {
                let vector = VEC_TRAPA_BASE + (c.r & 0x0F);
                if !host.trapa(vector) {
                    return (next, c.cyc as u32);
                }
                self.enter_exception(host, vector, next, -1);
                (self.cpu.regs.pc, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::TrapVs => {
                if self.cpu.regs.sr & SR_V != 0 {
                    self.enter_exception(host, VEC_TRAP_VS, next, -1);
                    return (self.cpu.regs.pc, c.cyc2 as u32 + self.stack_pen(c.icnt2));
                }
                (next, c.cyc as u32)
            }
            Op::Rte => {
                let sr = self.pop16(host);
                self.write_cr(0, sr as u32, true);
                if self.cpu.max_mode {
                    self.cpu.regs.cp = self.pop16(host) as u8;
                }
                let npc = self.pop16(host);
                self.raise(PEND_DEFER);
                (npc, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Link => {
                let fp = self.cpu.regs.r[6];
                self.push16(host, fp);
                self.cpu.regs.r[6] = self.cpu.regs.r[7];
                self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_add(c.imm);
                (next, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Unlk => {
                self.cpu.regs.r[7] = self.cpu.regs.r[6];
                self.cpu.regs.r[6] = self.pop16(host);
                (next, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Sleep => {
                self.cpu.sleeping = true;
                self.raise(PEND_SLEEP);
                (next, c.cyc as u32)
            }
            Op::Nop => (next, c.cyc as u32),
            Op::Ldm => {
                // 번호가 작은 레지스터부터. R7 은 헛읽기: SP 는 (전) + 2n 이 된다.
                let list = c.imm & 0xFF;
                for i in 0..8 {
                    if list & (1 << i) == 0 {
                        continue;
                    }
                    let v = self.pop16(host);
                    if i != 7 {
                        self.cpu.regs.r[i] = v;
                    }
                }
                (next, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Stm => {
                // 번호가 큰 레지스터부터. R7 은 (전 SP) - 2 를 쌓는다.
                let list = c.imm & 0xFF;
                for i in (0..8).rev() {
                    if list & (1 << i) == 0 {
                        continue;
                    }
                    if i == 7 {
                        self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_sub(2);
                        let a = self.stack_addr(self.cpu.regs.r[7]);
                        let v = self.cpu.regs.r[7] as u32;
                        self.mem_write16(host, a, v);
                    } else {
                        let v = self.cpu.regs.r[i];
                        self.push16(host, v);
                    }
                }
                (next, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Bcc => {
                if cond_true(c.r & 0x0F, self.cpu.regs.sr) {
                    (next.wrapping_add(c.imm), c.cyc2 as u32)
                } else {
                    (next, c.cyc as u32)
                }
            }
            Op::Jmp | Op::Jsr => {
                let n = (c.r >> 4) as usize;
                let target = match c.ea {
                    EaMode::Abs16 => c.imm,
                    EaMode::RegInd => self.cpu.regs.r[n],
                    _ => self.cpu.regs.r[n].wrapping_add(c.imm),
                };
                let mut st = c.cyc as u32;
                if c.op == Op::Jsr {
                    self.push16(host, next);
                    st += self.stack_pen(c.icnt);
                }
                (target, st)
            }
            Op::Bsr => {
                self.push16(host, next);
                (next.wrapping_add(c.imm), c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Rts | Op::Rtd => {
                let target = self.pop16(host);
                if c.op == Op::Rtd {
                    self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_add(c.imm);
                }
                (target, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Scb => {
                let rn = (c.r & 7) as usize;
                let sr = self.cpu.regs.sr;
                let exit_loop = match c.x >> 4 {
                    decode::SCB_NE => sr & SR_Z == 0,
                    decode::SCB_EQ => sr & SR_Z != 0,
                    _ => false,
                };
                if exit_loop {
                    return (next, c.cyc as u32);
                }
                self.cpu.regs.r[rn] = self.cpu.regs.r[rn].wrapping_sub(1);
                if self.cpu.regs.r[rn] == 0xFFFF {
                    return (next, c.cyc as u32 + 1);
                }
                (next.wrapping_add(c.imm), c.cyc2 as u32)
            }
            Op::Pjmp | Op::Pjsr => {
                let (page, target) = if c.ea == EaMode::Abs24 {
                    (c.r, c.imm)
                } else {
                    let n = (c.r >> 4) as usize;
                    (self.cpu.regs.r[n] as u8, self.cpu.regs.r[(n + 1) & 7])
                };
                let mut st = c.cyc as u32;
                if c.op == Op::Pjsr {
                    self.push16(host, next);
                    let cp = self.cpu.regs.cp as u16;
                    self.push16(host, cp);
                    st += self.stack_pen(c.icnt);
                }
                self.cpu.regs.cp = page;
                (target, st)
            }
            Op::Prts | Op::Prtd => {
                self.cpu.regs.cp = self.pop16(host) as u8;
                let npc = self.pop16(host);
                if c.op == Op::Prtd {
                    self.cpu.regs.r[7] = self.cpu.regs.r[7].wrapping_add(c.imm);
                }
                (npc, c.cyc as u32 + self.stack_pen(c.icnt))
            }
            Op::Invalid | Op::NoExec => (next, 0),
        }
    }

    /// `<EAs>, Rd` 꼴 연산.
    fn x_alu(&mut self, host: &mut dyn Host, c: &Cell, next: u16) -> (u16, u32) {
        let w = c.size == Size::Word && c.op != Op::MovFpe;
        let m = size_mask(w);
        let rd = (c.r & 7) as usize;
        let s = match c.ea {
            EaMode::Reg => self.get_reg(w, (c.r >> 4) as usize),
            EaMode::Imm => c.imm as u32 & m,
            _ => {
                let a = self.ea_addr(c, w);
                self.mrd(host, w, a)
            }
        };
        let mut next = next;
        let mut states = c.cyc as u32 + self.ea_pen(c, w);
        let sr = self.cpu.regs.sr;
        match c.op {
            Op::Add => {
                let a = self.get_reg(w, rd);
                let r = a.wrapping_add(s);
                self.flags_add(w, a, s, r, false);
                self.set_reg(w, rd, r);
            }
            Op::Sub => {
                let a = self.get_reg(w, rd);
                let r = a.wrapping_sub(s);
                self.flags_sub(w, a, s, r, false);
                self.set_reg(w, rd, r);
            }
            Op::Addx => {
                let a = self.get_reg(w, rd);
                let r = a.wrapping_add(s).wrapping_add((sr & SR_C != 0) as u32);
                self.flags_add(w, a, s, r, true);
                self.set_reg(w, rd, r);
            }
            Op::Subx => {
                // ADDX 와 달리 SUBX 의 Z 는 끈적이지 않는다.
                let a = self.get_reg(w, rd);
                let r = a.wrapping_sub(s).wrapping_sub((sr & SR_C != 0) as u32);
                self.flags_sub(w, a, s, r, false);
                self.set_reg(w, rd, r);
            }
            Op::Cmp => {
                let a = self.get_reg(w, rd);
                self.flags_sub(w, a, s, a.wrapping_sub(s), false);
            }
            Op::And | Op::Or | Op::Xor => {
                let a = self.get_reg(w, rd);
                let r = match c.op {
                    Op::And => a & s,
                    Op::Or => a | s,
                    _ => a ^ s,
                };
                self.set_reg(w, rd, r);
                self.set_nz(w, r);
                self.cpu.regs.sr &= !SR_V;
            }
            Op::Mov => {
                self.set_reg(w, rd, s);
                self.set_nz(w, s);
                self.cpu.regs.sr &= !SR_V;
            }
            Op::MovFpe => self.set_reg(false, rd, s),
            Op::Adds | Op::Subs => {
                // 플래그 없음. 바이트 원본은 부호 확장, Rd 는 늘 워드.
                let v = if !w { s8(s) as i16 as u16 } else { s as u16 };
                self.cpu.regs.r[rd] =
                    if c.op == Op::Adds { self.cpu.regs.r[rd].wrapping_add(v) } else { self.cpu.regs.r[rd].wrapping_sub(v) };
            }
            Op::Ldc => {
                let mut done = false;
                if !w && matches!(c.ea, EaMode::PostInc | EaMode::PreDec) && (c.r >> 4) == 7 && rd == 4 {
                    // 스택을 거치는 바이트 LDC 는 워드 접근: EP 는 EP:DP 쌍을 통째로 되살린다.
                    let sp_word = if c.ea == EaMode::PostInc {
                        self.cpu.regs.r[7].wrapping_sub(2)
                    } else {
                        self.cpu.regs.r[7]
                    };
                    let a = self.stack_addr(sp_word);
                    let wv = self.mem_read16(host, a);
                    self.cpu.regs.ep = (wv >> 8) as u8;
                    self.cpu.regs.dp = wv as u8;
                    done = true;
                }
                if !done {
                    self.write_cr(rd as u8, s, w);
                }
                self.raise(PEND_DEFER);
            }
            Op::Mulxu => {
                if !w {
                    let p = (self.cpu.regs.r[rd] as u32 & 0xFF) * s;
                    self.cpu.regs.r[rd] = p as u16;
                    self.set_nz(true, p);
                } else {
                    let p = (self.cpu.regs.r[rd] as u32) * s;
                    self.cpu.regs.r[rd] = (p >> 16) as u16;
                    self.cpu.regs.r[(rd + 1) & 7] = p as u16;
                    let mut f = self.cpu.regs.sr & !(SR_N | SR_Z);
                    if p & 0x8000_0000 != 0 {
                        f |= SR_N;
                    }
                    if p == 0 {
                        f |= SR_Z;
                    }
                    self.cpu.regs.sr = f;
                }
                self.cpu.regs.sr &= !(SR_V | SR_C);
            }
            _ => {
                // Divxu
                if s == 0 {
                    // 0 으로 나눔: N=V=C=0, Z=1 뒤 예외 (PC = 다음 명령). 이 줄 시간에 예외 순서가 들어 있다.
                    self.cpu.regs.sr = (self.cpu.regs.sr & !(SR_N | SR_V | SR_C)) | SR_Z;
                    self.enter_exception(host, VEC_ZERO_DIVIDE, next, -1);
                    states = c.cyc2 as u32 + self.stack_pen(c.icnt2);
                    next = self.cpu.regs.pc;
                } else if !w {
                    let dividend = self.cpu.regs.r[rd] as u32;
                    let q = dividend / s;
                    let rem = dividend % s;
                    if q > 0xFF {
                        self.cpu.regs.sr = (self.cpu.regs.sr & !(SR_N | SR_Z | SR_C)) | SR_V;
                        states -= 12;
                    } else {
                        self.cpu.regs.r[rd] = ((rem << 8) | q) as u16;
                        self.set_nz(false, q);
                        self.cpu.regs.sr &= !(SR_V | SR_C);
                    }
                } else {
                    let dividend = ((self.cpu.regs.r[rd] as u32) << 16) | self.cpu.regs.r[(rd + 1) & 7] as u32;
                    let q = dividend / s;
                    let rem = dividend % s;
                    if q > 0xFFFF {
                        self.cpu.regs.sr = (self.cpu.regs.sr & !(SR_N | SR_Z | SR_C)) | SR_V;
                        states -= 18;
                    } else {
                        self.cpu.regs.r[rd] = rem as u16;
                        self.cpu.regs.r[(rd + 1) & 7] = q as u16;
                        self.set_nz(true, q);
                        self.cpu.regs.sr &= !(SR_V | SR_C);
                    }
                }
            }
        }
        (next, states)
    }

    /// `<EAd>` 연산 (읽고 고쳐 쓰기, 쓰기만).
    fn x_rmw(&mut self, host: &mut dyn Host, c: &Cell, next: u16) -> (u16, u32) {
        let w = c.size == Size::Word && !matches!(c.op, Op::MovTpe | Op::Tas);
        let m = size_mask(w);
        let msb = size_msb(w);
        let is_reg = c.ea == EaMode::Reg;
        let a = if is_reg { (c.r >> 4) as u32 } else { self.ea_addr(c, w) };
        macro_rules! rd {
            () => {
                if is_reg {
                    self.get_reg(w, a as usize)
                } else {
                    self.mrd(host, w, a)
                }
            };
        }
        macro_rules! wr {
            ($v:expr) => {{
                let v = $v;
                if is_reg {
                    self.set_reg(w, a as usize, v);
                } else {
                    self.mwr(host, w, a, v);
                }
            }};
        }
        match c.op {
            Op::AddQ => {
                let v = rd!();
                let s = (s16(c.imm2) as u32) & m;
                let r = v.wrapping_add(s);
                self.flags_add(w, v, s, r, false);
                wr!(r);
            }
            Op::Neg => {
                let v = rd!();
                let r = 0u32.wrapping_sub(v);
                self.flags_sub(w, 0, v, r, false);
                wr!(r);
            }
            Op::Not => {
                let r = !rd!() & m;
                wr!(r);
                self.set_nz(w, r);
                self.cpu.regs.sr &= !SR_V;
            }
            Op::Clr => {
                wr!(0);
                self.cpu.regs.sr = (self.cpu.regs.sr & !(SR_N | SR_V | SR_C)) | SR_Z;
            }
            Op::Tst => {
                let v = rd!();
                self.set_nz(w, v);
                self.cpu.regs.sr &= !(SR_V | SR_C);
            }
            Op::Tas => {
                let v = rd!();
                self.set_nz(w, v);
                self.cpu.regs.sr &= !(SR_V | SR_C);
                wr!(v | 0x80);
            }
            Op::Shal | Op::Shar | Op::Shll | Op::Shlr | Op::Rotl | Op::Rotr | Op::Rotxl | Op::Rotxr => {
                let v = rd!();
                let oldc = self.cpu.regs.sr & SR_C != 0;
                let (cf, r, vf) = match c.op {
                    Op::Shal => {
                        let r = (v << 1) & m;
                        (v & msb != 0, r, (v ^ r) & msb != 0)
                    }
                    Op::Shar => (v & 1 != 0, (v >> 1) | (v & msb), false),
                    Op::Shll => (v & msb != 0, (v << 1) & m, false),
                    Op::Shlr => (v & 1 != 0, v >> 1, false),
                    Op::Rotl => {
                        let cf = v & msb != 0;
                        (cf, ((v << 1) | cf as u32) & m, false)
                    }
                    Op::Rotr => {
                        let cf = v & 1 != 0;
                        (cf, (v >> 1) | if cf { msb } else { 0 }, false)
                    }
                    Op::Rotxl => (v & msb != 0, ((v << 1) | oldc as u32) & m, false),
                    _ => (v & 1 != 0, (v >> 1) | if oldc { msb } else { 0 }, false),
                };
                let mut f = self.cpu.regs.sr & !(SR_N | SR_Z | SR_V | SR_C);
                if r & msb != 0 {
                    f |= SR_N;
                }
                if r == 0 {
                    f |= SR_Z;
                }
                if vf {
                    f |= SR_V;
                }
                if cf {
                    f |= SR_C;
                }
                self.cpu.regs.sr = f;
                wr!(r);
            }
            Op::Bset | Op::Bclr | Op::Bnot | Op::Btst => {
                // 바이트 피연산자에서 비트 8-15 는 늘 0 인 비트를 가리킨다: 검사는 Z=1, 나머지는 바이트가 안 바뀐다.
                let bit = if c.has(BIT_IN_REG) {
                    (self.cpu.regs.r[(c.r & 7) as usize] & 0x0F) as u32
                } else {
                    (c.x >> 4) as u32
                };
                let mask = 1u32 << bit;
                let v = rd!();
                if v & mask != 0 {
                    self.cpu.regs.sr &= !SR_Z;
                } else {
                    self.cpu.regs.sr |= SR_Z;
                }
                match c.op {
                    Op::Bset => wr!(v | mask),
                    Op::Bclr => wr!(v & !mask),
                    Op::Bnot => wr!(v ^ mask),
                    _ => {}
                }
            }
            Op::Cmp => {
                let v = rd!();
                let s = c.imm2 as u32 & m;
                self.flags_sub(w, v, s, v.wrapping_sub(s), false);
            }
            Op::Mov => {
                if c.has(IMM_SRC) {
                    let v = c.imm2 as u32 & m;
                    wr!(v);
                    self.set_nz(w, v);
                } else {
                    let v = self.get_reg(w, (c.r & 7) as usize);
                    wr!(v);
                    self.set_nz(w, v);
                }
                self.cpu.regs.sr &= !SR_V;
            }
            Op::MovTpe => {
                let v = self.cpu.regs.r[(c.r & 7) as usize] as u32 & 0xFF;
                wr!(v);
            }
            _ => {
                // Stc
                let cr = c.r & 7;
                let mut done = false;
                if !w && matches!(c.ea, EaMode::PreDec | EaMode::PostInc) && (c.r >> 4) == 7 {
                    // 스택을 거치는 바이트 STC 는 워드 접근: EP 는 EP:DP 쌍, 나머지는 바이트를 양쪽 칸에 겹쳐 쓴다.
                    let sp_word = if c.ea == EaMode::PostInc {
                        self.cpu.regs.r[7].wrapping_sub(2)
                    } else {
                        self.cpu.regs.r[7]
                    };
                    let b = self.read_cr(cr, false) & 0xFF;
                    let wv = if cr == 4 { ((self.cpu.regs.ep as u32) << 8) | self.cpu.regs.dp as u32 } else { (b << 8) | b };
                    let sa = self.stack_addr(sp_word);
                    self.mem_write16(host, sa, wv);
                    done = true;
                }
                if !done {
                    let v = self.read_cr(cr, w) & m;
                    wr!(v);
                }
            }
        }
        let st = c.cyc as u32 + self.ea_pen(c, w);
        (next, st)
    }
}

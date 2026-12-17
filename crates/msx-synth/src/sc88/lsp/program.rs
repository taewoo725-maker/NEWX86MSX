// made in Kim.T.W. 수정일 : 2026-12-10
//! LSP 프로그램 저장소: 호스트가 쓴 낱말, 해독한 명령, 살아 있는 표 두 개.
//!
//! 원본: gearmulator `ronaldo/custom_chips/lsp/lsp_program.h` (GPL-3.0).
//! 속도용 JIT 에만 쓰이는 레지스터 배정(assignRegs)과 점프 표시는 옮기지 않았다.
//!
//! 호스트 쓰기는 바뀐 곳에 따라 나뉜다.
//! - 계수만 바뀜: 계수 표만 고친다. 다시 해독하지 않는다.
//! - 바깥 RAM 주소만 바뀜: 주소 표만 고친다.
//! - 그 밖: 구조가 바뀐 것이라 `cache_program` 으로 다시 해독한다.

use super::common::*;

/// 계수만 바뀐 표시.
pub const TAINT_CRAM: u8 = 1;
/// 바깥 RAM 주소만 바뀐 표시.
pub const TAINT_ERAM: u8 = 2;
/// 구조가 바뀐 표시.
pub const TAINT_STRUCTURAL: u8 = 4;

#[derive(Clone, Copy)]
struct EramAccess {
    read: bool,
    write: bool,
    second_tap: bool,
    base: u16,
}

const NO_ACCESS: EramAccess = EramAccess { read: false, write: false, second_tap: false, base: 0 };

/// 프로그램 저장소.
pub struct Program {
    /// 호스트가 쓴 24비트 낱말.
    pub words: [i32; PROGRAM_WORDS],
    /// 해독한 명령.
    pub instr: [Instr; PROGRAM_WORDS],
    /// 부호 확장한 계수 표.
    pub coefs: [i32; PROGRAM_WORDS],
    /// 명령마다 바깥 RAM 기준 주소.
    pub eram_addr: [u16; PROGRAM_WORDS],
    /// 호스트가 쓸 만한 프로그램을 썼는가.
    pub has_program: bool,
    taint_bits: u8,
}

impl Program {
    /// 빈 프로그램.
    pub const fn new() -> Self {
        Self {
            words: [0; PROGRAM_WORDS],
            instr: [Instr::new(); PROGRAM_WORDS],
            coefs: [0; PROGRAM_WORDS],
            eram_addr: [0; PROGRAM_WORDS],
            has_program: false,
            taint_bits: TAINT_STRUCTURAL,
        }
    }

    /// 모두 지운다.
    pub fn clear(&mut self) {
        self.words = [0; PROGRAM_WORDS];
        self.coefs = [0; PROGRAM_WORDS];
        self.eram_addr = [0; PROGRAM_WORDS];
        self.instr = [Instr::new(); PROGRAM_WORDS];
        self.has_program = false;
        self.taint_bits = TAINT_STRUCTURAL;
    }

    /// 다시 해독해야 하는가.
    pub fn tainted(&self) -> bool {
        (self.taint_bits & TAINT_STRUCTURAL) != 0
    }

    /// 변경 표시 비트.
    pub fn taint(&self) -> u8 {
        self.taint_bits
    }

    /// 변경 표시 비트를 내린다.
    pub fn clear_taint(&mut self, bits: u8) {
        self.taint_bits &= !bits;
    }

    /// 낱말 하나를 읽는다.
    pub fn read(&self, pc: u32) -> i32 {
        self.words.get(pc as usize).copied().unwrap_or(0)
    }

    /// 낱말 하나를 쓴다.
    pub fn write(&mut self, pc: u32, word: i32) {
        let pcu = pc as usize;
        if pcu >= PROGRAM_WORDS {
            return;
        }
        let word = word & 0xff_ffff;
        let old = self.words[pcu];
        if old == word {
            return;
        }
        self.words[pcu] = word;

        let cc_only = old != 0 && word != 0 && ((old ^ word) & 0xffff00) == 0;
        if cc_only && !self.tainted() {
            let i = &self.instr[pcu];
            let is_jump = i.op == Op::Special
                && (i.slot == slot::JUMP_IF_NEGATIVE
                    || i.slot == slot::JUMP_IF_NON_NEGATIVE
                    || i.slot == slot::JUMP_ALWAYS);
            // 누적하는 명령에서 계수가 0 을 넘나들면 구조가 바뀌는 것이다.
            let crosses_zero =
                (i.writes_acc || i.zero_coef) && !i.replace && ((old & 0xff) == 0) != ((word & 0xff) == 0);
            if !crosses_zero && (i.op == Op::Mac || (i.op == Op::Special && !is_jump)) {
                self.instr[pcu].cc = word as i8;
                self.coefs[pcu] = word as i8 as i32;
                self.taint_bits |= TAINT_CRAM;
                return;
            }
        }

        let eram_bits_only = ((old ^ word) & !0x07_0000) == 0;
        if eram_bits_only && !self.tainted() && self.patch_eram_addresses() {
            self.taint_bits |= TAINT_ERAM;
            return;
        }

        self.taint_bits |= TAINT_STRUCTURAL;
        self.has_program = true;
    }

    /// 낱말 전체를 다시 해독한다.
    pub fn cache_program(&mut self) {
        for pc in 0..PROGRAM_WORDS {
            self.instr[pc] = decode(self.words[pc]);
            self.coefs[pc] = self.instr[pc].cc as i32;
        }

        for pc in 1..PROGRAM_WORDS {
            let (head, tail) = self.instr.split_at_mut(pc);
            let prev = &mut head[pc - 1];
            let o = &mut tail[0];
            resolve_operand(o, prev);

            if prev.op != Op::Special {
                continue;
            }
            match prev.slot {
                slot::JUMP_IF_NEGATIVE => o.jump = Jump::IfNegative,
                slot::JUMP_IF_NON_NEGATIVE => o.jump = Jump::IfNonNegative,
                slot::JUMP_ALWAYS => o.jump = Jump::Always,
                _ => continue,
            }
            o.jump_dest = (((prev.cc as u8) as i32) << 1).wrapping_sub(0x80) as u16;

            // 프로그램 끝의 한 칸짜리 제자리 점프는 점프로 치지 않는다.
            if o.jump_dest as u32 == (pc as u32).wrapping_sub(1) {
                o.jump = Jump::None;
                o.jump_dest = 0;
            }
        }

        // 슬롯 0x12: 반 패스 건너뛰기. 앞선 세 칸 앞의 명령이 들고 있다.
        for pc in 0..PROGRAM_WORDS {
            if self.instr[pc].op != Op::Special || self.instr[pc].slot != slot::SKIP_TO_HALF {
                continue;
            }
            let o = &mut self.instr[if pc >= 3 { pc - 3 } else { pc }];
            if o.jump != Jump::None {
                continue;
            }
            o.jump = Jump::Skip;
            o.jump_dest = if pc + 3 <= CHANNEL_SPLIT as usize { CHANNEL_SPLIT as u16 } else { PROGRAM_WORDS as u16 };
        }

        let mut access = [NO_ACCESS; PROGRAM_WORDS];
        self.decode_eram(&mut access);
        for pc in 0..PROGRAM_WORDS {
            self.instr[pc].eram_read = access[pc].read;
            self.instr[pc].eram_write = access[pc].write;
            self.instr[pc].eram_second_tap = access[pc].second_tap;
            self.eram_addr[pc] = access[pc].base;
        }

        self.taint_bits = 0;
    }

    /// 바깥 RAM 접근 명령을 찾는다. 명령 낱말의 제어 3비트에 숨어 있다.
    fn decode_eram(&self, access: &mut [EramAccess; PROGRAM_WORDS]) {
        for a in access.iter_mut() {
            *a = NO_ACCESS;
        }
        let ctrl = |pc: usize| -> u8 {
            if pc < PROGRAM_WORDS {
                ((self.words[pc] >> 16) & 0x07) as u8
            } else {
                0
            }
        };
        let mut pc = 0usize;
        while pc < PROGRAM_WORDS {
            let kind = (ctrl(pc) >> 1) & 3;
            if kind == 0 {
                pc += 1;
                continue;
            }
            let write = kind == 3;
            let second_tap = kind == 2;
            let mut base: u32 = 0;
            for i in 1..=6usize {
                let c = ctrl(pc + i);
                let mut incr = ((c as u32) << ((i - 1) * 3)) as u16;
                if second_tap {
                    incr = if c == 0x02 && i == 1 { 1 } else { 0 };
                }
                if i < 6 || (c & 1) != 0 {
                    base = base.wrapping_add(incr as u32);
                }
            }
            let at = pc + if write { 8 } else { 12 };
            if at < PROGRAM_WORDS {
                access[at] = EramAccess { read: !write, write, second_tap, base: base as u16 };
            }
            pc += 6;
        }
    }

    /// 접근의 종류가 그대로이면 주소만 고친다.
    fn patch_eram_addresses(&mut self) -> bool {
        let mut fresh = [NO_ACCESS; PROGRAM_WORDS];
        self.decode_eram(&mut fresh);
        for pc in 0..PROGRAM_WORDS {
            let o = &self.instr[pc];
            if fresh[pc].read != o.eram_read
                || fresh[pc].write != o.eram_write
                || fresh[pc].second_tap != o.eram_second_tap
            {
                return false;
            }
        }
        for pc in 0..PROGRAM_WORDS {
            self.eram_addr[pc] = fresh[pc].base;
        }
        true
    }
}

impl Default for Program {
    fn default() -> Self {
        Self::new()
    }
}

fn decode(word: i32) -> Instr {
    let mut o = Instr::new();
    if word == 0 {
        return o;
    }
    o.ii = (word >> 16) as u8;
    o.rr = (word >> 8) as u8;
    o.cc = word as i8;

    let opcode = o.ii & 0xe0;
    o.mem_offs = o.rr & 0x7f;
    o.op_mem = o.mem_offs;
    o.scaler = if (o.rr & 0x80) != 0 { 5 } else { 7 };
    o.src = match o.ii & 0x18 {
        0x08 => Src::ASat,
        0x10 => Src::BSat,
        0x18 => Src::ARaw,
        _ => Src::None,
    };
    if (1..=4).contains(&o.mem_offs) {
        o.imm_shift = 2 + o.mem_offs * 5;
    }
    let cc = o.cc as i32;

    if opcode == 0x80 {
        o.op = Op::Mul;
        o.mul_lower = (cc & 0x40) != 0;
        o.acc_b = (cc & 0x10) != 0;
        o.mul_negate = (cc & 0x04) != 0;
        o.replace = (cc & 0x08) != 0;
        o.mul_cc_coef = (cc & 0x03) == 0;
        o.mul_coef2 = (cc & 0x02) != 0;
        o.mul_zero = cc == 0;
        o.op_mem = o.mem_offs;
        o.op_imm_shift = o.imm_shift;
        o.writes_acc = true;
    } else if (opcode == 0xc0 || opcode == 0xe0) && (o.rr & 0x40) == 0 {
        // rr 6번 비트가 없는 특수 명령은 링 오프셋 rr&0x3f 의 MAC 이다.
        o.op = Op::Mac;
        o.acc_b = (o.ii & 0x20) != 0;
        o.replace = (o.rr & 0x20) != 0;
        o.writes_acc = true;
    } else if opcode == 0xc0 || opcode == 0xe0 {
        o.op = Op::Special;
        o.acc_b = (o.ii & 0x20) != 0;
        o.replace = (o.rr & 0x20) != 0;
        o.slot = o.rr & 0x1f;
        o.imm50d0 = o.src == Src::None && o.slot == slot::ERAM_WRITE_LATCH;
        o.writes_acc = true;
    } else {
        o.op = Op::Mac;
        o.abs = opcode == 0xa0;
        o.replace = (o.ii & 0x20) != 0 || o.abs;
        o.acc_b = (o.ii & 0x40) != 0;
        o.writes_acc = true;
    }

    // 계수 0 을 누적하는 명령은 누산기를 건드리지 않는다. 곱셈은 예외다.
    if o.writes_acc && o.op != Op::Mul && !o.replace && o.cc == 0 {
        o.zero_coef = true;
        o.writes_acc = false;
    }
    o
}

/// 앞 명령의 곱수 입력을 아래쪽 곱셈과 50/d0 이 이어받게 한다.
fn resolve_operand(o: &mut Instr, prev: &mut Instr) {
    let prev_lower = prev.op == Op::Mul && prev.mul_lower;
    if o.op == Op::Mul && o.mul_lower {
        o.lower_run_mem = if prev_lower { prev.lower_run_mem } else { o.mem_offs };
    }
    if prev_lower && (o.op == Op::Mac || (o.op == Op::Mul && !o.mul_lower)) {
        let field = prev.lower_run_mem;
        let imm = if (1..=4).contains(&field) { 2 + field * 5 } else { 0 };
        o.op_mem = o.mem_offs;
        if o.op == Op::Mac {
            o.imm_shift = imm;
        } else {
            o.op_imm_shift = imm;
        }
        return;
    }
    if !((o.op == Op::Mul && o.mul_lower) || o.imm50d0) {
        return;
    }
    if prev_lower || prev.imm50d0 || prev.op == Op::Mul {
        o.op_mem = prev.op_mem;
        o.op_imm_shift = prev.op_imm_shift;
        o.op_from_latch = prev.op_from_latch;
    } else if prev.op == Op::Special {
        o.op_from_latch = true;
        prev.latches_src = true;
    } else {
        o.op_mem = prev.mem_offs;
        o.op_imm_shift = prev.imm_shift;
        o.op_from_latch = false;
    }
}

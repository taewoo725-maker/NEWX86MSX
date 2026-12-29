// made in Kim.T.W. 수정일 : 2026-12-29
//! Z80 / R800 역어셈블러 (들여다보기 창). 글만 만든다 — 기계를 건드리지 않는다.
//! 글 꼴: 연산 이름, 빈칸, 피연산자(쉼표로 나눔). 숫자는 16진 (`n` 두 자리, 주소 네 자리).

use core::fmt::Write;

/// 고정 길이 글 (명령 하나)
#[derive(Clone, Copy)]
pub struct Text {
    b: [u8; 24],
    n: usize,
}

impl Text {
    pub const fn new() -> Self {
        Self { b: [0; 24], n: 0 }
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("?")
    }
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

/// 명령 하나: 글과 길이(바이트)
#[derive(Clone, Copy, Default)]
pub struct Insn {
    pub text: Text,
    pub len: u8,
    /// 점프·부름의 갈 곳 (있으면)
    pub target: Option<u16>,
}

struct Src<'a> {
    peek: &'a dyn Fn(u16) -> u8,
    start: u16,
    at: u16,
}

impl Src<'_> {
    fn b(&mut self) -> u8 {
        let v = (self.peek)(self.at);
        self.at = self.at.wrapping_add(1);
        v
    }
    fn w(&mut self) -> u16 {
        let lo = self.b();
        u16::from(lo) | (u16::from(self.b()) << 8)
    }
}

const R: [&str; 8] = ["B", "C", "D", "E", "H", "L", "(HL)", "A"];
const RP: [&str; 4] = ["BC", "DE", "HL", "SP"];
const RP2: [&str; 4] = ["BC", "DE", "HL", "AF"];
const CC: [&str; 8] = ["NZ", "Z", "NC", "C", "PO", "PE", "P", "M"];
const ALU: [&str; 8] = ["ADD A,", "ADC A,", "SUB ", "SBC A,", "AND ", "XOR ", "OR ", "CP "];
const ROT: [&str; 8] = ["RLC", "RRC", "RL", "RR", "SLA", "SRA", "SLL", "SRL"];

/// 레지스터 자리 `i` 의 글. `ix` 가 있으면 H·L·(HL) 을 IXH·IXL·(IX+d) 로. `mem` = 이 명령에 (IX+d) 가 있음 (그러면 H·L 은 그대로)
fn reg(s: &mut Src<'_>, t: &mut Text, i: usize, ix: Option<&str>, d: Option<i8>, mem: bool) {
    match (ix, i) {
        (Some(x), 6) => {
            let d = d.unwrap_or_else(|| s.b() as i8);
            let _ = if d < 0 {
                write!(t, "({x}-{:02X})", i16::from(d).unsigned_abs())
            } else {
                write!(t, "({x}+{d:02X})")
            };
        }
        (Some(x), 4 | 5) if !mem => {
            let _ = write!(t, "{x}{}", if i == 4 { "H" } else { "L" });
        }
        _ => {
            let _ = t.write_str(R[i]);
        }
    }
}

/// 주소 `at` 의 명령 하나. `peek` 는 부작용 없는 읽기
pub fn disasm(at: u16, r800: bool, peek: &dyn Fn(u16) -> u8) -> Insn {
    let mut s = Src { peek, start: at, at };
    let mut t = Text::new();
    let mut target = None;
    let mut op = s.b();
    let mut ix: Option<&str> = None;
    if op == 0xDD || op == 0xFD {
        let next = peek(s.at);
        if next == 0xDD || next == 0xFD || next == 0xED {
            // 앞붙임만 하나 (효과 없음)
            let _ = write!(t, "DB {op:02X}");
            return Insn { text: t, len: 1, target };
        }
        ix = Some(if op == 0xDD { "IX" } else { "IY" });
        op = s.b();
    }
    let (x, y, z) = (op >> 6, usize::from(op >> 3 & 7), usize::from(op & 7));
    let (p, q) = (y >> 1, y & 1);
    let pair = |i: usize| if i == 2 { ix.unwrap_or("HL") } else { RP[i] };
    let pair2 = |i: usize| if i == 2 { ix.unwrap_or("HL") } else { RP2[i] };
    if op == 0xCB {
        let d = ix.map(|_| s.b() as i8);
        let op = s.b();
        let (x, y, z) = (op >> 6, usize::from(op >> 3 & 7), usize::from(op & 7));
        let _ = match x {
            0 => write!(t, "{} ", ROT[y]),
            1 => write!(t, "BIT {y},"),
            2 => write!(t, "RES {y},"),
            _ => write!(t, "SET {y},"),
        };
        if ix.is_some() {
            reg(&mut s, &mut t, 6, ix, d, true);
            if z != 6 && x != 1 {
                let _ = write!(t, ",{}", R[z]);
            }
        } else {
            reg(&mut s, &mut t, z, None, None, false);
        }
    } else if op == 0xED {
        ed(&mut s, &mut t, r800);
    } else {
        match x {
            0 => match z {
                0 => {
                    if y == 0 {
                        let _ = t.write_str("NOP");
                    } else if y == 1 {
                        let _ = t.write_str("EX AF,AF'");
                    } else {
                        let d = s.b() as i8;
                        let to = s.at.wrapping_add(d as u16);
                        target = Some(to);
                        let _ = match y {
                            2 => write!(t, "DJNZ {to:04X}"),
                            3 => write!(t, "JR {to:04X}"),
                            _ => write!(t, "JR {},{to:04X}", CC[y - 4]),
                        };
                    }
                }
                1 => {
                    let _ = if q == 0 {
                        let nn = s.w();
                        write!(t, "LD {},{nn:04X}", pair(p))
                    } else {
                        write!(t, "ADD {},{}", ix.unwrap_or("HL"), pair(p))
                    };
                }
                2 => {
                    let _ = match (p, q) {
                        (0, 0) => t.write_str("LD (BC),A"),
                        (0, _) => t.write_str("LD A,(BC)"),
                        (1, 0) => t.write_str("LD (DE),A"),
                        (1, _) => t.write_str("LD A,(DE)"),
                        (2, 0) => {
                            let nn = s.w();
                            write!(t, "LD ({nn:04X}),{}", ix.unwrap_or("HL"))
                        }
                        (2, _) => {
                            let nn = s.w();
                            write!(t, "LD {},({nn:04X})", ix.unwrap_or("HL"))
                        }
                        (_, 0) => {
                            let nn = s.w();
                            write!(t, "LD ({nn:04X}),A")
                        }
                        _ => {
                            let nn = s.w();
                            write!(t, "LD A,({nn:04X})")
                        }
                    };
                }
                3 => {
                    let _ = write!(t, "{} {}", if q == 0 { "INC" } else { "DEC" }, pair(p));
                }
                4 | 5 => {
                    let _ = t.write_str(if z == 4 { "INC " } else { "DEC " });
                    reg(&mut s, &mut t, y, ix, None, y == 6);
                }
                6 => {
                    let _ = t.write_str("LD ");
                    reg(&mut s, &mut t, y, ix, None, y == 6);
                    let n = s.b();
                    let _ = write!(t, ",{n:02X}");
                }
                _ => {
                    let _ = t.write_str(["RLCA", "RRCA", "RLA", "RRA", "DAA", "CPL", "SCF", "CCF"][y]);
                }
            },
            1 => {
                if op == 0x76 {
                    let _ = t.write_str("HALT");
                } else {
                    let mem = y == 6 || z == 6;
                    let _ = t.write_str("LD ");
                    reg(&mut s, &mut t, y, ix, None, mem);
                    let _ = t.write_str(",");
                    reg(&mut s, &mut t, z, ix, None, mem);
                }
            }
            2 => {
                let _ = t.write_str(ALU[y]);
                reg(&mut s, &mut t, z, ix, None, z == 6);
            }
            _ => match z {
                0 => {
                    let _ = write!(t, "RET {}", CC[y]);
                }
                1 => {
                    let _ = if q == 0 {
                        write!(t, "POP {}", pair2(p))
                    } else {
                        match p {
                            0 => t.write_str("RET"),
                            1 => t.write_str("EXX"),
                            2 => write!(t, "JP ({})", ix.unwrap_or("HL")),
                            _ => write!(t, "LD SP,{}", ix.unwrap_or("HL")),
                        }
                    };
                }
                2 => {
                    let nn = s.w();
                    target = Some(nn);
                    let _ = write!(t, "JP {},{nn:04X}", CC[y]);
                }
                3 => {
                    let _ = match y {
                        0 => {
                            let nn = s.w();
                            target = Some(nn);
                            write!(t, "JP {nn:04X}")
                        }
                        2 => {
                            let n = s.b();
                            write!(t, "OUT ({n:02X}),A")
                        }
                        3 => {
                            let n = s.b();
                            write!(t, "IN A,({n:02X})")
                        }
                        4 => write!(t, "EX (SP),{}", ix.unwrap_or("HL")),
                        5 => t.write_str("EX DE,HL"),
                        6 => t.write_str("DI"),
                        _ => t.write_str("EI"),
                    };
                }
                4 => {
                    let nn = s.w();
                    target = Some(nn);
                    let _ = write!(t, "CALL {},{nn:04X}", CC[y]);
                }
                5 => {
                    if q == 0 {
                        let _ = write!(t, "PUSH {}", pair2(p));
                    } else {
                        let nn = s.w();
                        target = Some(nn);
                        let _ = write!(t, "CALL {nn:04X}");
                    }
                }
                6 => {
                    let n = s.b();
                    let _ = write!(t, "{}{n:02X}", ALU[y]);
                }
                _ => {
                    target = Some((y * 8) as u16);
                    let _ = write!(t, "RST {:02X}", y * 8);
                }
            },
        }
    }
    Insn { text: t, len: s.at.wrapping_sub(s.start) as u8, target }
}

fn ed(s: &mut Src<'_>, t: &mut Text, r800: bool) {
    let op = s.b();
    let (x, y, z) = (op >> 6, usize::from(op >> 3 & 7), usize::from(op & 7));
    let (p, q) = (y >> 1, y & 1);
    let _ = match (x, z) {
        (1, 0) if y == 6 => t.write_str("IN F,(C)"),
        (1, 0) => write!(t, "IN {},(C)", R[y]),
        (1, 1) if y == 6 => t.write_str("OUT (C),0"),
        (1, 1) => write!(t, "OUT (C),{}", R[y]),
        (1, 2) => write!(t, "{} HL,{}", if q == 0 { "SBC" } else { "ADC" }, RP[p]),
        (1, 3) => {
            let nn = s.w();
            if q == 0 { write!(t, "LD ({nn:04X}),{}", RP[p]) } else { write!(t, "LD {},({nn:04X})", RP[p]) }
        }
        (1, 4) => t.write_str("NEG"),
        (1, 5) => t.write_str(if y == 1 { "RETI" } else { "RETN" }),
        (1, 6) => write!(t, "IM {}", [0, 0, 1, 2][y & 3]),
        (1, 7) => t.write_str(["LD I,A", "LD R,A", "LD A,I", "LD A,R", "RRD", "RLD", "NOP", "NOP"][y]),
        (2, 0..=3) if y >= 4 => {
            const B: [[&str; 4]; 4] = [["LDI", "CPI", "INI", "OUTI"], ["LDD", "CPD", "IND", "OUTD"], ["LDIR", "CPIR", "INIR", "OTIR"], ["LDDR", "CPDR", "INDR", "OTDR"]];
            t.write_str(B[y - 4][z])
        }
        (3, 1) if r800 && y < 4 => write!(t, "MULUB A,{}", R[y]),
        (3, 3) if r800 && (y == 0 || y == 6) => write!(t, "MULUW HL,{}", if y == 0 { "BC" } else { "SP" }),
        _ => write!(t, "DB ED,{op:02X}"),
    };
}


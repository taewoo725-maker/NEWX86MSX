// made in Kim.T.W. 수정일 : 2026-12-13
//! 명령 해독과 실행 (원본 `exec.cpp`, `sh/decode.hpp`, `sh/insn.hpp`, `sh2/decode.hpp`).
//!
//! 해독 캐시나 스레디드 코드 없이 한 낱말씩 가져와 바로 풀어 실행하는 평범한 해석기다.
//! 지연 분기는 분기와 지연 슬롯을 한 덩어리로 실행한다 (사이에 인터럽트가 끼지 않는다).
//! 분기 목표는 슬롯이 레지스터를 바꾸기 전에 정해 둔다. 슬롯이 분기·정의 안 된 코드면 슬롯 불법 예외(벡터 6).
//! 기본 사이클은 원본 `Isa::cycles` 표, 데이터 접근 벌점은 접근하는 순간 시각에 더해진다.
//! SH-1 (SH7034) 에서는 SH-2 에서 더한 명령(BF/S BT/S BRAF BSRF DMULS.L DMULU.L DT MAC.L MUL.L)이 정의 안 된 코드다
//! (원본 `sh/op.hpp` 의 `is_sh2_only`). 지연 슬롯에 오면 슬롯 불법이 된다.

use super::bus::A_NOEXEC;
use super::cpu::{
    EXC_STATES, PEND_DEFER, PEND_SLEEP, SR_M, SR_Q, SR_S, SR_T, VEC_CPU_ADDR_ERR, VEC_ILLEGAL, VEC_SLOT_ILLEGAL,
};
use super::{Host, Machine};

/// 코드가 PC 를 바꾸는가 (지연 슬롯에 올 수 없다): 모든 분기, RTS, RTE, TRAPA.
const fn writes_pc(code: u16) -> bool {
    match code >> 12 {
        0xA | 0xB => true,
        0x0 => matches!(code & 0xF0FF, 0x0003 | 0x0023) || code == 0x000B || code == 0x002B,
        0x4 => matches!(code & 0xF0FF, 0x400B | 0x402B),
        0x8 => matches!((code >> 8) & 0xF, 0x9 | 0xB | 0xD | 0xF),
        0xC => (code >> 8) & 0xF == 3,
        _ => false,
    }
}

#[inline]
fn sx8(v: u32) -> u32 {
    v as u8 as i8 as i32 as u32
}

#[inline]
fn sx16(v: u32) -> u32 {
    v as u16 as i16 as i32 as u32
}

impl Machine {
    #[inline]
    fn set_t(&mut self, t: bool) {
        self.cpu.regs.sr = (self.cpu.regs.sr & !SR_T) | t as u32;
    }

    #[inline]
    fn t(&self) -> bool {
        self.cpu.regs.sr & SR_T != 0
    }

    /// MAC.W / MAC.L 누산 (S 비트의 포화 규칙). MAC.L 의 포화는 설명서 의사코드 그대로다.
    fn mac_add(&mut self, product: i64, word: bool) {
        let r = &mut self.cpu.regs;
        if r.sr & SR_S == 0 {
            let acc = ((r.mach as u64) << 32) | r.macl as u64;
            let sum = acc.wrapping_add(product as u64);
            r.mach = (sum >> 32) as u32;
            r.macl = sum as u32;
            return;
        }
        if word {
            // 32비트 포화, 넘침은 MACH 비트 0 으로 알린다.
            let sum = r.macl as i32 as i64 + product;
            if sum > 0x7FFF_FFFF {
                r.macl = 0x7FFF_FFFF;
                r.mach |= 1;
            } else if sum < -0x8000_0000 {
                r.macl = 0x8000_0000;
                r.mach |= 1;
            } else {
                r.macl = sum as u32;
            }
            return;
        }
        // 48비트 포화: MACH 아래 16비트가 합에 들어가고, 포화 값은 0x00007FFF / 0x00008000.
        let sum = r.macl as u64 + (product as u64 as u32) as u64;
        let mut hi = ((product as u64) >> 32) as u32;
        hi = hi.wrapping_add((sum >> 32) as u32).wrapping_add(r.mach & 0xFFFF);
        let mut lo = sum as u32;
        if (hi as i32) < 0 && hi < 0xFFFF_8000 {
            hi = 0x0000_8000;
            lo = 0;
        } else if (hi as i32) > 0 && hi > 0x0000_7FFF {
            hi = 0x0000_7FFF;
            lo = 0xFFFF_FFFF;
        }
        r.mach = hi;
        r.macl = lo;
    }

    /// DIV1: 설명서의 한 단계 나눗셈 그대로.
    fn div1(&mut self, n: usize, m: usize) {
        let sr = self.cpu.regs.sr;
        let old_q = sr & SR_Q != 0;
        let mbit = sr & SR_M != 0;
        let mut rn = self.cpu.regs.r[n];
        let mut q = rn & 0x8000_0000 != 0;
        rn = (rn << 1) | (sr & SR_T);
        self.cpu.regs.r[n] = rn;
        let rm = self.cpu.regs.r[m]; // 옮긴 뒤 값: DIV1 Rn,Rn 은 옮긴 값으로 나눈다
        let tmp0 = rn;
        let tmp1 = if old_q == mbit {
            rn = rn.wrapping_sub(rm);
            rn > tmp0
        } else {
            rn = rn.wrapping_add(rm);
            rn < tmp0
        };
        self.cpu.regs.r[n] = rn;
        q = if mbit == q { tmp1 } else { !tmp1 };
        self.cpu.regs.sr = (sr & !(SR_Q | SR_T)) | if q { SR_Q } else { 0 } | if q == mbit { SR_T } else { 0 };
    }

    /// 지연 슬롯에 올 수 없는 명령이 아니면 실행하고 기본 사이클을 돌려준다. 해독 못 한 코드는 부작용 없이 `None`.
    /// `pc` 는 이 명령의 주소 (지연 슬롯이면 슬롯의 주소).
    pub(crate) fn exec_plain<H: Host>(&mut self, host: &mut H, code: u16, pc: u32) -> Option<u32> {
        let n = ((code >> 8) & 0xF) as usize;
        let m = ((code >> 4) & 0xF) as usize;
        let lo = code & 0xF;
        let i8 = (code & 0xFF) as u32;
        let rn = self.cpu.regs.r[n];
        let rm = self.cpu.regs.r[m];
        let mut cyc = 1u32;
        let mut defer = false;
        match code >> 12 {
            0x0 => match lo {
                0x2 => {
                    self.cpu.regs.r[n] = match m {
                        0 => self.cpu.regs.sr,
                        1 => self.cpu.regs.gbr,
                        2 => self.cpu.regs.vbr,
                        _ => return None,
                    };
                    defer = true;
                }
                0x4 => self.wr8(host, self.cpu.regs.r[0].wrapping_add(rn), rm),
                0x5 => self.wr16(host, self.cpu.regs.r[0].wrapping_add(rn), rm),
                0x6 => self.wr32(host, self.cpu.regs.r[0].wrapping_add(rn), rm),
                0x7 => {
                    if self.cfg.sh1 {
                        return None; // MUL.L
                    }
                    self.cpu.regs.macl = rn.wrapping_mul(rm);
                    cyc = 2;
                }
                0x8 => match code {
                    0x0008 => self.cpu.regs.sr &= !SR_T,
                    0x0018 => self.cpu.regs.sr |= SR_T,
                    0x0028 => {
                        self.cpu.regs.mach = 0;
                        self.cpu.regs.macl = 0;
                    }
                    _ => return None,
                },
                0x9 => {
                    if code == 0x0009 {
                    } else if code == 0x0019 {
                        self.cpu.regs.sr &= !(SR_Q | SR_M | SR_T);
                    } else if m == 2 {
                        self.cpu.regs.r[n] = self.cpu.regs.sr & SR_T;
                    } else {
                        return None;
                    }
                }
                0xA => {
                    self.cpu.regs.r[n] = match m {
                        0 => self.cpu.regs.mach,
                        1 => self.cpu.regs.macl,
                        2 => self.cpu.regs.pr,
                        _ => return None,
                    };
                    defer = true;
                }
                0xB => {
                    if code != 0x001B {
                        return None;
                    }
                    self.cpu.sleeping = true;
                    self.cpu.standby = self.cpu.standby_request;
                    self.raise(PEND_SLEEP);
                    cyc = 3;
                }
                0xC => self.cpu.regs.r[n] = sx8(self.rd8(host, self.cpu.regs.r[0].wrapping_add(rm))),
                0xD => self.cpu.regs.r[n] = sx16(self.rd16(host, self.cpu.regs.r[0].wrapping_add(rm), false)),
                0xE => self.cpu.regs.r[n] = self.rd32(host, self.cpu.regs.r[0].wrapping_add(rm), false),
                0xF => {
                    if self.cfg.sh1 {
                        return None; // MAC.L
                    }
                    let a = self.rd32(host, rn, false) as i32;
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                    let b = self.rd32(host, self.cpu.regs.r[m], false) as i32;
                    self.cpu.regs.r[m] = self.cpu.regs.r[m].wrapping_add(4);
                    self.mac_add(a as i64 * b as i64, false);
                    cyc = 3;
                }
                _ => return None,
            },
            0x1 => self.wr32(host, rn.wrapping_add(lo as u32 * 4), rm),
            0x2 => match lo {
                0x0 => self.wr8(host, rn, rm),
                0x1 => self.wr16(host, rn, rm),
                0x2 => self.wr32(host, rn, rm),
                0x4 => {
                    let a = rn.wrapping_sub(1);
                    self.cpu.regs.r[n] = a;
                    self.wr8(host, a, rm);
                }
                0x5 => {
                    let a = rn.wrapping_sub(2);
                    self.cpu.regs.r[n] = a;
                    self.wr16(host, a, rm);
                }
                0x6 => {
                    let a = rn.wrapping_sub(4);
                    self.cpu.regs.r[n] = a;
                    self.wr32(host, a, rm);
                }
                0x7 => {
                    let q = rn >> 31;
                    let mm = rm >> 31;
                    self.cpu.regs.sr = (self.cpu.regs.sr & !(SR_Q | SR_M | SR_T))
                        | if q != 0 { SR_Q } else { 0 }
                        | if mm != 0 { SR_M } else { 0 }
                        | if q != mm { SR_T } else { 0 };
                }
                0x8 => self.set_t(rn & rm == 0),
                0x9 => self.cpu.regs.r[n] = rn & rm,
                0xA => self.cpu.regs.r[n] = rn ^ rm,
                0xB => self.cpu.regs.r[n] = rn | rm,
                0xC => {
                    let x = rn ^ rm;
                    self.set_t(x & 0xFF00_0000 == 0 || x & 0x00FF_0000 == 0 || x & 0x0000_FF00 == 0 || x & 0x0000_00FF == 0);
                }
                0xD => self.cpu.regs.r[n] = (rm << 16) | (rn >> 16),
                0xE => self.cpu.regs.macl = (rn as u16 as u32).wrapping_mul(rm as u16 as u32),
                0xF => self.cpu.regs.macl = ((rn as u16 as i16 as i32).wrapping_mul(rm as u16 as i16 as i32)) as u32,
                _ => return None,
            },
            0x3 => match lo {
                0x0 => self.set_t(rn == rm),
                0x2 => self.set_t(rn >= rm),
                0x3 => self.set_t(rn as i32 >= rm as i32),
                0x4 => self.div1(n, m),
                0x5 => {
                    if self.cfg.sh1 {
                        return None; // DMULU.L
                    }
                    let p = rn as u64 * rm as u64;
                    self.cpu.regs.mach = (p >> 32) as u32;
                    self.cpu.regs.macl = p as u32;
                    cyc = 2;
                }
                0x6 => self.set_t(rn > rm),
                0x7 => self.set_t(rn as i32 > rm as i32),
                0x8 => self.cpu.regs.r[n] = rn.wrapping_sub(rm),
                0xA => {
                    let tmp1 = rn.wrapping_sub(rm);
                    let res = tmp1.wrapping_sub(self.cpu.regs.sr & SR_T);
                    self.cpu.regs.r[n] = res;
                    self.set_t(rn < tmp1 || tmp1 < res);
                }
                0xB => {
                    let d = rn as i32;
                    let s = rm as i32;
                    let ans = d.wrapping_sub(s);
                    self.set_t(((d >= 0) != (s >= 0)) && ((ans >= 0) != (d >= 0)));
                    self.cpu.regs.r[n] = ans as u32;
                }
                0xC => self.cpu.regs.r[n] = rn.wrapping_add(rm),
                0xD => {
                    if self.cfg.sh1 {
                        return None; // DMULS.L
                    }
                    let p = rn as i32 as i64 * rm as i32 as i64;
                    self.cpu.regs.mach = ((p as u64) >> 32) as u32;
                    self.cpu.regs.macl = p as u32;
                    cyc = 2;
                }
                0xE => {
                    let tmp1 = rn.wrapping_add(rm);
                    let res = tmp1.wrapping_add(self.cpu.regs.sr & SR_T);
                    self.cpu.regs.r[n] = res;
                    self.set_t(rn > tmp1 || tmp1 > res);
                }
                0xF => {
                    let d = rn as i32;
                    let s = rm as i32;
                    let ans = d.wrapping_add(s);
                    self.set_t(((d >= 0) == (s >= 0)) && ((ans >= 0) != (d >= 0)));
                    self.cpu.regs.r[n] = ans as u32;
                }
                _ => return None,
            },
            0x4 => {
                if lo == 0xF {
                    let a = self.rd16(host, rn, false) as u16 as i16 as i32;
                    self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(2);
                    let b = self.rd16(host, self.cpu.regs.r[m], false) as u16 as i16 as i32;
                    self.cpu.regs.r[m] = self.cpu.regs.r[m].wrapping_add(2);
                    self.mac_add(a as i64 * b as i64, true);
                    cyc = 3;
                } else {
                    // 이 줄의 나머지 명령은 레지스터가 비트 11-8 하나다.
                    let r = rn;
                    match i8 {
                        0x00 => {
                            self.set_t(r >> 31 != 0);
                            self.cpu.regs.r[n] = r << 1;
                        }
                        0x01 => {
                            self.set_t(r & 1 != 0);
                            self.cpu.regs.r[n] = r >> 1;
                        }
                        0x02 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.mach);
                            defer = true;
                        }
                        0x03 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.sr);
                            cyc = 2;
                            defer = true;
                        }
                        0x04 => {
                            let hi = r >> 31;
                            self.cpu.regs.r[n] = (r << 1) | hi;
                            self.set_t(hi != 0);
                        }
                        0x05 => {
                            let l = r & 1;
                            self.cpu.regs.r[n] = (r >> 1) | (l << 31);
                            self.set_t(l != 0);
                        }
                        0x06 => {
                            let v = self.rd32(host, r, false);
                            self.cpu.regs.mach = v;
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            defer = true;
                        }
                        0x07 => {
                            let v = self.rd32(host, r, false);
                            self.set_sr(v);
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            cyc = 3;
                            defer = true;
                        }
                        0x08 => self.cpu.regs.r[n] = r << 2,
                        0x09 => self.cpu.regs.r[n] = r >> 2,
                        0x0A => {
                            self.cpu.regs.mach = r;
                            defer = true;
                        }
                        0x0E => {
                            self.set_sr(r);
                            defer = true;
                        }
                        0x10 => {
                            if self.cfg.sh1 {
                                return None; // DT
                            }
                            let v = r.wrapping_sub(1);
                            self.cpu.regs.r[n] = v;
                            self.set_t(v == 0);
                        }
                        0x11 => self.set_t(r as i32 >= 0),
                        0x12 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.macl);
                            defer = true;
                        }
                        0x13 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.gbr);
                            cyc = 2;
                            defer = true;
                        }
                        0x15 => self.set_t(r as i32 > 0),
                        0x16 => {
                            let v = self.rd32(host, r, false);
                            self.cpu.regs.macl = v;
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            defer = true;
                        }
                        0x17 => {
                            let v = self.rd32(host, r, false);
                            self.cpu.regs.gbr = v;
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            cyc = 3;
                            defer = true;
                        }
                        0x18 => self.cpu.regs.r[n] = r << 8,
                        0x19 => self.cpu.regs.r[n] = r >> 8,
                        0x1A => {
                            self.cpu.regs.macl = r;
                            defer = true;
                        }
                        0x1B => {
                            let v = self.rd8(host, r);
                            self.set_t(v == 0);
                            self.wr8(host, r, v | 0x80);
                            cyc = 4;
                        }
                        0x1E => {
                            self.cpu.regs.gbr = r;
                            defer = true;
                        }
                        0x20 => {
                            self.set_t(r >> 31 != 0);
                            self.cpu.regs.r[n] = r << 1;
                        }
                        0x21 => {
                            self.set_t(r & 1 != 0);
                            self.cpu.regs.r[n] = ((r as i32) >> 1) as u32;
                        }
                        0x22 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.pr);
                            defer = true;
                        }
                        0x23 => {
                            let a = r.wrapping_sub(4);
                            self.cpu.regs.r[n] = a;
                            self.wr32(host, a, self.cpu.regs.vbr);
                            cyc = 2;
                            defer = true;
                        }
                        0x24 => {
                            let hi = r >> 31;
                            self.cpu.regs.r[n] = (r << 1) | (self.cpu.regs.sr & SR_T);
                            self.set_t(hi != 0);
                        }
                        0x25 => {
                            let l = r & 1;
                            self.cpu.regs.r[n] = (r >> 1) | ((self.cpu.regs.sr & SR_T) << 31);
                            self.set_t(l != 0);
                        }
                        0x26 => {
                            let v = self.rd32(host, r, false);
                            self.cpu.regs.pr = v;
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            defer = true;
                        }
                        0x27 => {
                            let v = self.rd32(host, r, false);
                            self.cpu.regs.vbr = v;
                            self.cpu.regs.r[n] = self.cpu.regs.r[n].wrapping_add(4);
                            cyc = 3;
                            defer = true;
                        }
                        0x28 => self.cpu.regs.r[n] = r << 16,
                        0x29 => self.cpu.regs.r[n] = r >> 16,
                        0x2A => {
                            self.cpu.regs.pr = r;
                            defer = true;
                        }
                        0x2E => {
                            self.cpu.regs.vbr = r;
                            defer = true;
                        }
                        _ => return None,
                    }
                }
            }
            0x5 => self.cpu.regs.r[n] = self.rd32(host, rm.wrapping_add(lo as u32 * 4), false),
            0x6 => match lo {
                0x0 => self.cpu.regs.r[n] = sx8(self.rd8(host, rm)),
                0x1 => self.cpu.regs.r[n] = sx16(self.rd16(host, rm, false)),
                0x2 => self.cpu.regs.r[n] = self.rd32(host, rm, false),
                0x3 => self.cpu.regs.r[n] = rm,
                0x4 => {
                    let v = sx8(self.rd8(host, rm));
                    if n != m {
                        self.cpu.regs.r[m] = rm.wrapping_add(1);
                    }
                    self.cpu.regs.r[n] = v;
                }
                0x5 => {
                    let v = sx16(self.rd16(host, rm, false));
                    if n != m {
                        self.cpu.regs.r[m] = rm.wrapping_add(2);
                    }
                    self.cpu.regs.r[n] = v;
                }
                0x6 => {
                    let v = self.rd32(host, rm, false);
                    if n != m {
                        self.cpu.regs.r[m] = rm.wrapping_add(4);
                    }
                    self.cpu.regs.r[n] = v;
                }
                0x7 => self.cpu.regs.r[n] = !rm,
                0x8 => self.cpu.regs.r[n] = (rm & 0xFFFF_0000) | ((rm & 0xFF) << 8) | ((rm >> 8) & 0xFF),
                0x9 => self.cpu.regs.r[n] = rm.rotate_right(16),
                0xA => {
                    let tmp = 0u32.wrapping_sub(rm);
                    let res = tmp.wrapping_sub(self.cpu.regs.sr & SR_T);
                    self.cpu.regs.r[n] = res;
                    self.set_t(0 < tmp || tmp < res);
                }
                0xB => self.cpu.regs.r[n] = 0u32.wrapping_sub(rm),
                0xC => self.cpu.regs.r[n] = rm & 0xFF,
                0xD => self.cpu.regs.r[n] = rm & 0xFFFF,
                0xE => self.cpu.regs.r[n] = sx8(rm),
                _ => self.cpu.regs.r[n] = sx16(rm),
            },
            0x7 => self.cpu.regs.r[n] = rn.wrapping_add(sx8(i8)),
            0x8 => match n {
                0x0 => self.wr8(host, rm.wrapping_add(lo as u32), self.cpu.regs.r[0]),
                0x1 => self.wr16(host, rm.wrapping_add(lo as u32 * 2), self.cpu.regs.r[0]),
                0x4 => self.cpu.regs.r[0] = sx8(self.rd8(host, rm.wrapping_add(lo as u32))),
                0x5 => self.cpu.regs.r[0] = sx16(self.rd16(host, rm.wrapping_add(lo as u32 * 2), false)),
                0x8 => self.set_t(self.cpu.regs.r[0] == sx8(i8)),
                _ => return None,
            },
            0x9 => {
                let a = pc.wrapping_add(4).wrapping_add(i8 * 2);
                self.cpu.regs.r[n] = sx16(self.rd16(host, a, true));
            }
            0xC => {
                let gbr = self.cpu.regs.gbr;
                let r0 = self.cpu.regs.r[0];
                match n {
                    0x0 => self.wr8(host, gbr.wrapping_add(i8), r0),
                    0x1 => self.wr16(host, gbr.wrapping_add(i8 * 2), r0),
                    0x2 => self.wr32(host, gbr.wrapping_add(i8 * 4), r0),
                    0x4 => self.cpu.regs.r[0] = sx8(self.rd8(host, gbr.wrapping_add(i8))),
                    0x5 => self.cpu.regs.r[0] = sx16(self.rd16(host, gbr.wrapping_add(i8 * 2), false)),
                    0x6 => self.cpu.regs.r[0] = self.rd32(host, gbr.wrapping_add(i8 * 4), false),
                    0x7 => self.cpu.regs.r[0] = (pc.wrapping_add(4) & !3).wrapping_add(i8 * 4),
                    0x8 => self.set_t(r0 & i8 == 0),
                    0x9 => self.cpu.regs.r[0] = r0 & i8,
                    0xA => self.cpu.regs.r[0] = r0 ^ i8,
                    0xB => self.cpu.regs.r[0] = r0 | i8,
                    0xC => {
                        let v = self.rd8(host, gbr.wrapping_add(r0));
                        self.set_t(v & i8 == 0);
                        cyc = 3;
                    }
                    0xD..=0xF => {
                        let a = gbr.wrapping_add(r0);
                        let v = self.rd8(host, a);
                        let nv = match n {
                            0xD => v & i8,
                            0xE => v ^ i8,
                            _ => v | i8,
                        };
                        self.wr8(host, a, nv);
                        cyc = 3;
                    }
                    _ => return None, // TRAPA 는 지연 슬롯에서 불법이라 여기까지 오지 않는다
                }
            }
            0xD => {
                let a = (pc.wrapping_add(4) & !3).wrapping_add(i8 * 4);
                self.cpu.regs.r[n] = self.rd32(host, a, true);
            }
            0xE => self.cpu.regs.r[n] = sx8(i8),
            _ => return None,
        }
        if defer {
            self.raise(PEND_DEFER);
        }
        Some(cyc)
    }

    /// 명령 하나를 가져와 실행한다 (분기와 슬롯, 예외 진입 포함).
    pub(crate) fn exec_one<H: Host>(&mut self, host: &mut H) {
        let pc = self.cpu.regs.pc;
        let (at, fa) = self.resolve(pc);
        self.cpu.insn_count += 1;
        if at & A_NOEXEC != 0 {
            // 레지스터 영역·없는 칸에서 명령을 가져오면 주소 오류.
            self.enter_exception(host, VEC_CPU_ADDR_ERR, pc, -1);
            let np = self.cpu.regs.pc;
            self.jump(np);
            self.cpu.cyc += EXC_STATES as u64;
            return;
        }
        if pc & 3 == 0 && self.bus.external(at) {
            self.fetch_line(pc, at);
        }
        let code = self.raw_read16(host, fa, at);
        let top = code >> 12;
        let is_delayed = match top {
            0xA | 0xB => true,
            0x0 => matches!(code & 0xF0FF, 0x0003 | 0x0023) || code == 0x000B || code == 0x002B,
            0x4 => matches!(code & 0xF0FF, 0x400B | 0x402B),
            0x8 => matches!((code >> 8) & 0xF, 0xD | 0xF),
            _ => false,
        };
        if is_delayed {
            // SH-1: BRAF BSRF BT/S BF/S 는 정의 안 된 코드다.
            if self.cfg.sh1 && (matches!(code & 0xF0FF, 0x0003 | 0x0023) || matches!(code >> 8, 0x8D | 0x8F)) {
                self.enter_exception(host, VEC_ILLEGAL, pc, -1);
                let np = self.cpu.regs.pc;
                self.jump(np);
                self.cpu.cyc += EXC_STATES as u64;
                return;
            }
            self.exec_delayed(host, code, pc);
            return;
        }
        if top == 0x8 && matches!((code >> 8) & 0xF, 0x9 | 0xB) {
            // BT / BF: 잡히면 3상태, 아니면 1상태.
            let bt = (code >> 8) & 0xF == 0x9;
            if bt == self.t() {
                let target = pc.wrapping_add(4).wrapping_add(sx8(code as u32 & 0xFF).wrapping_mul(2));
                self.jump(target);
                self.cpu.cyc += 3;
            } else {
                self.cpu.regs.pc = pc.wrapping_add(2);
                self.cpu.cyc += 1;
            }
            return;
        }
        if top == 0xC && (code >> 8) & 0xF == 3 {
            // TRAPA: 저장하는 PC 는 다음 명령.
            self.enter_exception(host, (code & 0xFF) as u8, pc.wrapping_add(2), -1);
            let np = self.cpu.regs.pc;
            self.jump(np);
            self.cpu.cyc += 8;
            return;
        }
        match self.exec_plain(host, code, pc) {
            Some(c) => {
                self.cpu.regs.pc = pc.wrapping_add(2);
                self.cpu.cyc += c as u64;
            }
            None => {
                // 정의 안 된 코드: 저장하는 PC 는 그 코드의 주소.
                self.enter_exception(host, VEC_ILLEGAL, pc, -1);
                let np = self.cpu.regs.pc;
                self.jump(np);
                self.cpu.cyc += EXC_STATES as u64;
            }
        }
    }

    /// 지연 분기 (BRA BSR BRAF BSRF JMP JSR RTS RTE BT/S BF/S) 와 그 슬롯.
    fn exec_delayed<H: Host>(&mut self, host: &mut H, code: u16, pc: u32) {
        let n = ((code >> 8) & 0xF) as usize;
        let pc4 = pc.wrapping_add(4);
        let mut cond = false; // 조건 분기(BT/S, BF/S)
        let mut taken = true;
        let mut set_pr = false;
        let mut is_rte = false;
        let mut new_sr = 0u32;
        let target;
        match code >> 12 {
            0xA | 0xB => {
                let disp = (((code << 4) as i16) >> 4) as i32 * 2;
                target = pc4.wrapping_add(disp as u32);
                set_pr = code >> 12 == 0xB;
            }
            0x0 => match code & 0xFF {
                0x03 => {
                    target = pc4.wrapping_add(self.cpu.regs.r[n]);
                    set_pr = true;
                }
                0x23 => target = pc4.wrapping_add(self.cpu.regs.r[n]),
                0x0B => target = self.cpu.regs.pr,
                _ => {
                    // RTE: 스택은 슬롯 전에 꺼내고 SR 은 슬롯 뒤에 들어간다.
                    target = self.pop32(host);
                    new_sr = self.pop32(host);
                    is_rte = true;
                }
            },
            0x4 => {
                target = self.cpu.regs.r[n];
                set_pr = code & 0xFF == 0x0B;
            }
            _ => {
                cond = true;
                let bts = (code >> 8) & 0xF == 0xD;
                taken = bts == self.t();
                target = pc4.wrapping_add(sx8(code as u32 & 0xFF).wrapping_mul(2));
            }
        }
        if set_pr {
            self.cpu.regs.pr = pc4;
        }
        let slot_pc = pc.wrapping_add(2);
        let (sat, sfa) = self.resolve(slot_pc);
        let mut bad = sat & A_NOEXEC != 0;
        let mut slot_cyc = 0;
        if !bad {
            let sc = self.raw_read16(host, sfa, sat);
            if writes_pc(sc) {
                bad = true;
            } else {
                if slot_pc & 3 == 0 && self.bus.external(sat) {
                    self.fetch_line(slot_pc, sat);
                }
                match self.exec_plain(host, sc, slot_pc) {
                    Some(c) => slot_cyc = c,
                    None => bad = true,
                }
            }
        }
        if bad {
            if cond && !taken {
                // 조건이 안 맞으면 슬롯은 보통 명령으로 이어진다.
                self.cpu.regs.pc = slot_pc;
                self.cpu.cyc += 1;
                return;
            }
            // 슬롯 불법 (5.5.3): 분기의 효과는 일어나고, 저장하는 PC 는 분기 목표.
            self.enter_exception(host, VEC_SLOT_ILLEGAL, target, -1);
            let np = self.cpu.regs.pc;
            self.jump(np);
            self.cpu.cyc += EXC_STATES as u64;
            return;
        }
        if cond && !taken {
            self.cpu.regs.pc = pc4;
            self.cpu.cyc += (slot_cyc + 1) as u64;
            return;
        }
        if is_rte {
            self.set_sr(new_sr);
        }
        self.jump(target);
        self.cpu.cyc += (slot_cyc + if is_rte { 4 } else { 2 }) as u64;
    }
}

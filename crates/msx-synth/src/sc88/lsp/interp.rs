// made in Kim.T.W. 수정일 : 2026-12-10
//! LSP 해석기: 한 샘플(프로그램 한 패스)을 계산한다.
//!
//! 원본: gearmulator `ronaldo/custom_chips/lsp/lsp_interpreter.h` (GPL-3.0).
//! 누산기는 실제 칩처럼 세 단계 흐름으로 들고 있어 점프 뒤에도 정확하다.
//! 이상해 보이는 곳은 모두 실제 칩과 맞춰 본 동작이다.

use super::common::*;
use super::program::Program;

fn operand(i: &Instr, rt: &Runtime) -> i64 {
    if i.op_from_latch {
        return rt.mul_input as i64;
    }
    if i.op_imm_shift != 0 {
        1i64 << i.op_imm_shift
    } else {
        rt.read_ring(i.op_mem) as i64
    }
}

/// 프로그램을 한 패스 돌린다.
pub fn run_program(p: &Program, rt: &mut Runtime) {
    rt.audio_in = rt.audio_in_r;
    let mut pred = rt.jump_pending != 0;

    let n = PROGRAM_WORDS as u32;
    let mut total: u32 = 0;
    let mut pc: u32 = 0;
    while pc < n && total < n {
        let pcu = pc as usize;
        let i = &p.instr[pcu];

        if i.eram_read {
            let addr = (rt.eram_pos as u32)
                .wrapping_add(p.eram_addr[pcu] as u32)
                .wrapping_add(if i.eram_second_tap { rt.eram_second_tap_offs as u32 } else { 0 })
                & ERAM_MASK;
            rt.eram_read_value = ((rt.eram[addr as usize] as u32) << 4) as i32;
        }

        let mut new_a = rt.accs[2];
        let mut new_b = rt.accs[5];

        if i.op != Op::Skip {
            let mut src: i32 = match i.src {
                Src::ASat => clamp24(rt.accs[0] as i64),
                Src::BSat => clamp24(rt.accs[3] as i64),
                Src::ARaw => sign_extend24(rt.accs[0]),
                Src::None => 0,
            };
            let mut dest: i32 = if i.acc_b { new_b } else { new_a };
            let live = dest as i64;
            let cc = p.coefs[pcu];

            match i.op {
                Op::Mac => {
                    if i.src != Src::None {
                        rt.write_ring(i.mem_offs, src);
                    }
                    let incr: i64 = if i.imm_shift != 0 {
                        ((cc as i64) << i.imm_shift) >> i.scaler
                    } else {
                        ((rt.read_ring(i.op_mem) as i64) * (cc as i64)) >> i.scaler
                    };
                    dest = (if i.replace { incr } else { live.wrapping_add(incr) }) as i32;
                    // abs 는 24번 비트로 부호를 보고 값 전체를 뒤집는다.
                    if i.abs && (dest & 0x100_0000) != 0 {
                        dest = 0u32.wrapping_sub(dest as u32) as i32;
                    }
                }
                Op::Mul => {
                    let coef = if i.mul_coef2 { rt.multipl_coef2 } else { rt.multipl_coef1 };
                    let op_b: i32 = if i.mul_cc_coef {
                        if i.mul_lower {
                            (i.cc as u8) as i32
                        } else {
                            i.cc as i32
                        }
                    } else if i.mul_lower {
                        (coef >> 8) & 0xff
                    } else {
                        coef >> 16
                    };
                    // 아래쪽 절반은 자기 쓰기 전의 곱수 입력을 읽는다.
                    let mut op_a: i64 = if i.mul_lower { operand(i, rt) } else { 0 };
                    if i.src != Src::None {
                        rt.write_ring(i.mem_offs, src);
                    }
                    if !i.mul_lower {
                        op_a = operand(i, rt);
                    }
                    let mut result: i64 = if i.mul_zero { 0 } else { op_a.wrapping_mul(op_b as i64) };
                    result >>= i.scaler as u32 + if i.mul_lower { 8 } else { 0 };
                    if i.mul_negate {
                        result = result.wrapping_neg();
                    }
                    if !i.replace {
                        result = result.wrapping_add(live);
                    }
                    dest = result as i32;
                }
                Op::Special => 'special: {
                    if i.imm50d0 {
                        let ucc = (cc as u8) as i64;
                        let mut incr = (operand(i, rt).wrapping_mul(ucc)) >> 7;
                        incr >>= 1 + i.scaler as u32;
                        dest = (if i.replace { incr } else { live.wrapping_add(incr) }) as i32;
                        break 'special;
                    }
                    match i.slot {
                        slot::JUMP_IF_NEGATIVE => pred = src < 0,
                        slot::JUMP_IF_NON_NEGATIVE => pred = src >= 0,
                        slot::JUMP_ALWAYS => pred = true,
                        slot::ERAM_WRITE_LATCH => rt.eram_write_latch = src,
                        slot::ERAM_TAP_AND_COEF1 => {
                            if i.src == Src::ARaw {
                                let a0 = rt.accs[0];
                                rt.eram_second_tap_offs = a0 >> 10;
                                rt.multipl_coef1 = (a0 & 0x3ff) << 13;
                            }
                        }
                        slot::MUL_COEF1 => rt.multipl_coef1 = src,
                        slot::MUL_COEF2 => rt.multipl_coef2 = src,
                        slot::RING76 => rt.write_ring(0x76, src),
                        slot::AUDIO_OUT => {
                            rt.audio_out = src;
                            rt.write_ring(0x78, src);
                        }
                        0x1a..=0x1d => {
                            src = rt.eram_read_value;
                            rt.write_ring(0x60u8.wrapping_add(i.slot), src);
                        }
                        slot::AUDIO_IN | slot::AUDIO_IN2 => {
                            if pc >= CHANNEL_SPLIT {
                                rt.audio_in = rt.audio_in_l;
                            }
                            src = rt.audio_in;
                            rt.write_ring(0x60u8.wrapping_add(i.slot), src);
                        }
                        _ => {}
                    }
                    if i.latches_src {
                        rt.mul_input = src;
                    }
                    if i.writes_acc {
                        let incr = ((src as i64).wrapping_mul(cc as i64)) >> i.scaler;
                        dest = (if i.replace { incr } else { live.wrapping_add(incr) }) as i32;
                    }
                }
                Op::Skip => {}
            }

            if i.acc_b {
                new_b = dest;
            } else {
                new_a = dest;
            }
        }

        let a = &mut rt.accs;
        a[0] = a[1];
        a[1] = a[2];
        a[2] = new_a;
        a[3] = a[4];
        a[4] = a[5];
        a[5] = new_b;

        if i.eram_write {
            // 쓰기 한 번은 읽기 래치에도 같은 값을 남긴다.
            let word = eram_quantize(rt.eram_write_latch >> 4);
            rt.eram[((rt.eram_pos as u32).wrapping_add(p.eram_addr[pcu] as u32) & ERAM_MASK) as usize] = word;
            rt.eram_read_value = ((word as u32) << 4) as i32;
        }

        if i.jump == Jump::Skip {
            // 건너뛴 칸도 빈 사이클로 지나가므로 기록이 앞으로 간다.
            let a = &mut rt.accs;
            a[0] = a[2];
            a[1] = a[2];
            a[3] = a[5];
            a[4] = a[5];
            pc = (i.jump_dest as u32).wrapping_sub(1);
        } else if i.jump != Jump::None && pred {
            pc = (i.jump_dest as u32).wrapping_sub(1);
            pred = false;
        }

        if i.op == Op::Special && i.slot == slot::AUDIO_OUT && pc < CHANNEL_SPLIT {
            rt.audio_out_r = rt.audio_out;
        }

        pc = pc.wrapping_add(1);
        total += 1;
    }

    rt.jump_pending = pred as i32;
    rt.end_of_pass();
}

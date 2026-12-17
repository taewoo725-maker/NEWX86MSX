// made in Kim.T.W. 수정일 : 2026-11-28
//! 잔차 블록 CAVLC 해독 (원본 `h264bsd_cavlc.c`).

use super::bits::StrmData;
use super::cavlc_tables::*;
use super::{END_OF_STREAM, NOK, OK};

const VLC_NOT_FOUND: u32 = 0xFFFF_FFFE;

fn length_tc(v: u32) -> u32 {
    v & 0x1F
}
fn length(v: u32) -> u32 {
    v & 0xF
}
fn info(v: u32) -> u32 {
    (v >> 4) & 0xF
}
fn trailing_ones(t: u32) -> u32 {
    (t >> 5) & 0x3F
}
fn total_coeff(t: u32) -> u32 {
    (t >> 11) & 0x1F
}

fn decode_coeff_token(bits: u32, nc: u32) -> u32 {
    if nc < 2 {
        if bits >= 0x8000 {
            0x0001
        } else if bits >= 0x0C00 {
            u32::from(COEFFTOKEN0_0[(bits >> 10) as usize])
        } else if bits >= 0x0100 {
            u32::from(COEFFTOKEN0_1[(bits >> 6) as usize])
        } else if bits >= 0x0020 {
            u32::from(COEFFTOKEN0_2[((bits >> 2) - 8) as usize])
        } else {
            u32::from(COEFFTOKEN0_3[bits as usize])
        }
    } else if nc < 4 {
        if bits >= 0x8000 {
            if bits & 0x4000 != 0 { 0x0002 } else { 0x0822 }
        } else if bits >= 0x1000 {
            u32::from(COEFFTOKEN2_0[(bits >> 10) as usize])
        } else if bits >= 0x0200 {
            u32::from(COEFFTOKEN2_1[(bits >> 7) as usize])
        } else {
            u32::from(COEFFTOKEN2_2[(bits >> 2) as usize])
        }
    } else if nc < 8 {
        let v = u32::from(COEFFTOKEN4_0[(bits >> 10) as usize]);
        if v == 0 { u32::from(COEFFTOKEN4_1[(bits >> 6) as usize]) } else { v }
    } else if nc <= 16 {
        u32::from(COEFFTOKEN8[(bits >> 10) as usize])
    } else {
        // nc == -1 (크로마 DC)
        let v = u32::from(COEFFTOKENMINUS1_0[(bits >> 13) as usize]);
        if v == 0 { u32::from(COEFFTOKENMINUS1_1[(bits >> 8) as usize]) } else { v }
    }
}

fn decode_level_prefix(bits: u32) -> u32 {
    let mut num_zeros = 0;
    let mut t = 0x8000u32;
    while num_zeros < 16 {
        if bits >= t {
            return num_zeros;
        }
        num_zeros += 1;
        t >>= 1;
    }
    VLC_NOT_FOUND
}

fn decode_total_zeros(bits: u32, total_coeff: u32, is_chroma_dc: bool) -> u32 {
    if !is_chroma_dc {
        match total_coeff {
            1 => {
                let v = u32::from(TOTALZEROS_1_0[(bits >> 4) as usize]);
                if v == 0 { u32::from(TOTALZEROS_1_1[bits as usize]) } else { v }
            }
            2 => u32::from(TOTALZEROS_2[(bits >> 3) as usize]),
            3 => u32::from(TOTALZEROS_3[(bits >> 3) as usize]),
            4 => u32::from(TOTALZEROS_4[(bits >> 4) as usize]),
            5 => u32::from(TOTALZEROS_5[(bits >> 4) as usize]),
            6 => u32::from(TOTALZEROS_6[(bits >> 3) as usize]),
            7 => u32::from(TOTALZEROS_7[(bits >> 3) as usize]),
            8 => u32::from(TOTALZEROS_8[(bits >> 3) as usize]),
            9 => u32::from(TOTALZEROS_9[(bits >> 3) as usize]),
            10 => u32::from(TOTALZEROS_10[(bits >> 4) as usize]),
            11 => u32::from(TOTALZEROS_11[(bits >> 5) as usize]),
            12 => u32::from(TOTALZEROS_12[(bits >> 5) as usize]),
            13 => u32::from(TOTALZEROS_13[(bits >> 6) as usize]),
            14 => u32::from(TOTALZEROS_14[(bits >> 7) as usize]),
            _ => {
                if bits >> 8 != 0 {
                    0x11
                } else {
                    0x01
                }
            }
        }
    } else {
        let bits = bits >> 6;
        if bits > 3 {
            0x01
        } else if total_coeff == 3 {
            0x11
        } else if bits > 1 {
            0x12
        } else if total_coeff == 2 {
            0x22
        } else if bits != 0 {
            0x23
        } else {
            0x33
        }
    }
}

fn decode_run_before(bits: u32, zeros_left: u32) -> u32 {
    match zeros_left {
        1 => u32::from(RUNBEFORE_1[(bits >> 10) as usize]),
        2 => u32::from(RUNBEFORE_2[(bits >> 9) as usize]),
        3 => u32::from(RUNBEFORE_3[(bits >> 9) as usize]),
        4 => u32::from(RUNBEFORE_4[(bits >> 8) as usize]),
        5 => u32::from(RUNBEFORE_5[(bits >> 8) as usize]),
        6 => u32::from(RUNBEFORE_6[(bits >> 8) as usize]),
        _ => {
            let mut value = if bits >= 0x100 {
                ((7 - (bits >> 8)) << 4) + 0x3
            } else if bits >= 0x80 {
                0x74
            } else if bits >= 0x40 {
                0x85
            } else if bits >= 0x20 {
                0x96
            } else if bits >= 0x10 {
                0xa7
            } else if bits >= 0x8 {
                0xb8
            } else if bits >= 0x4 {
                0xc9
            } else if bits >= 0x2 {
                0xda
            } else if bits != 0 {
                0xeb
            } else {
                0
            };
            if info(value) > zeros_left {
                value = 0;
            }
            value
        }
    }
}

/// 32비트 창 (원본 `BUFFER_*` 매크로)
struct Buf {
    value: u32,
    bits: u32,
}

impl Buf {
    fn init(s: &StrmData<'_>) -> Self {
        Self { value: s.show_bits32(), bits: 32 }
    }

    /// `n` 비트를 소비하지 않고 본다. 창이 모자라면 채운다 — 스트림 끝이면 `None`
    fn show(&mut self, s: &mut StrmData<'_>, n: u32) -> Option<u32> {
        if self.bits < n {
            if s.flush_bits(32 - self.bits) == END_OF_STREAM {
                return None;
            }
            self.value = s.show_bits32();
            self.bits = 32;
        }
        Some(self.value >> (32 - n))
    }

    fn flush(&mut self, n: u32) {
        self.value = self.value.wrapping_shl(n);
        self.bits = self.bits.wrapping_sub(n);
    }

    fn get(&mut self, s: &mut StrmData<'_>, n: u32) -> Option<u32> {
        let v = self.show(s, n)?;
        self.flush(n);
        Some(v)
    }
}

/// 잔차 블록 하나를 해독한다 (원본 `h264bsdDecodeResidualBlockCavlc`). `coeff_level` 에 계수(지그재그 자리 순서)를 쓰고,
/// 돌려줌 = 실패 [`NOK`](1) 이거나 `(total_coeff << 4) | (계수가 있는 자리 비트표 << 16)` — 원본과 같은 모양(`NOK` 과 헷갈리지 않게 호출 쪽은 `result == NOK` 만 오류로 봄:
/// 원본도 `HANTRO_NOK` = 1 과 구분하지 않는다. 계수가 없으면 0).
pub fn decode_residual_block_cavlc(s: &mut StrmData<'_>, coeff_level: &mut [i32], nc: i32, max_num_coeff: u32) -> u32 {
    let mut level = [0i32; 16];
    let mut run = [0u32; 16];
    let mut b = Buf::init(s);
    let Some(bit) = b.show(s, 16) else { return NOK };
    let tmp = decode_coeff_token(bit, nc as u32);
    if tmp == 0 {
        return NOK;
    }
    b.flush(length_tc(tmp));
    let total = total_coeff(tmp);
    if total > max_num_coeff {
        return NOK;
    }
    let t1s = trailing_ones(tmp);
    let level_suffix_map: u32;
    if total != 0 {
        let mut i = 0usize;
        if t1s != 0 {
            let Some(bit) = b.get(s, t1s) else { return NOK };
            let mut t = 1u32 << (t1s - 1);
            while t != 0 {
                level[i] = if bit & t != 0 { -1 } else { 1 };
                t >>= 1;
                i += 1;
            }
        }
        let mut suffix_length = if total > 10 && t1s < 3 { 1u32 } else { 0 };
        while (i as u32) < total {
            let Some(bit) = b.show(s, 16) else { return NOK };
            let mut level_prefix = decode_level_prefix(bit);
            if level_prefix == VLC_NOT_FOUND {
                return NOK;
            }
            b.flush(level_prefix + 1);
            let tmp;
            if level_prefix < 14 {
                tmp = suffix_length;
            } else if level_prefix == 14 {
                tmp = if suffix_length != 0 { suffix_length } else { 4 };
            } else {
                if suffix_length == 0 {
                    suffix_length = 1;
                }
                tmp = 12;
            }
            if suffix_length != 0 {
                level_prefix <<= suffix_length;
            }
            if tmp != 0 {
                let Some(ls) = b.get(s, tmp) else { return NOK };
                level_prefix = level_prefix.wrapping_add(ls);
            }
            let mut tmp = level_prefix;
            if i as u32 == t1s && t1s < 3 {
                tmp = tmp.wrapping_add(2);
            }
            level[i] = (tmp.wrapping_add(2) >> 1) as i32;
            if suffix_length == 0 {
                suffix_length = 1;
            }
            if level[i] > (3i32 << (suffix_length - 1)) && suffix_length < 6 {
                suffix_length += 1;
            }
            if tmp & 1 != 0 {
                level[i] = -level[i];
            }
            i += 1;
        }
        let mut zeros_left;
        if total < max_num_coeff {
            let Some(bit) = b.show(s, 9) else { return NOK };
            zeros_left = decode_total_zeros(bit, total, max_num_coeff == 4);
            if zeros_left == 0 {
                return NOK;
            }
            b.flush(length(zeros_left));
            zeros_left = info(zeros_left);
        } else {
            zeros_left = 0;
        }
        for r in run.iter_mut().take(total as usize - 1) {
            if zeros_left > 0 {
                let Some(bit) = b.show(s, 11) else { return NOK };
                let tmp = decode_run_before(bit, zeros_left);
                if tmp == 0 {
                    return NOK;
                }
                b.flush(length(tmp));
                *r = info(tmp);
                zeros_left -= *r;
                *r += 1;
            } else {
                *r = 1;
            }
        }
        // (잘못된 스트림에서 위치가 칸 밖으로 나가면 원본은 다음 칸에 쓴다 — 호출 쪽이 뒤까지 이어진 조각을 주고, 그것도 넘으면 버린다)
        let mut tmp = zeros_left;
        if let Some(c) = coeff_level.get_mut(tmp as usize) {
            *c = level[total as usize - 1];
        }
        let mut map = 1u32.wrapping_shl(tmp);
        let mut i = total as usize - 1;
        while i > 0 {
            i -= 1;
            tmp += run[i];
            map |= 1u32.wrapping_shl(tmp);
            if let Some(c) = coeff_level.get_mut(tmp as usize) {
                *c = level[i];
            }
        }
        level_suffix_map = map;
    } else {
        level_suffix_map = 0;
    }
    if s.flush_bits(32u32.wrapping_sub(b.bits)) != OK {
        return NOK;
    }
    (total << 4) | (level_suffix_map << 16)
}

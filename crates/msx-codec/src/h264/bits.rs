// made in Kim.T.W. 수정일 : 2026-11-28
//! 비트 읽기·NAL 꺼내기·지수 골룸 (원본 `h264bsd_stream.c`·`h264bsd_byte_stream.c`·`h264bsd_nal_unit.c`·`h264bsd_vlc.c`·`h264bsd_util.c` 의 해당 부분).

use super::{END_OF_STREAM, NOK, OK};

/// 비트열 읽는 자리 (원본 `strmData_t`): `buf` = NAL 본문(에뮬레이션 방지 바이트를 뺀 뒤), `size` = 바이트 수, `read_bits` = 읽은 비트 수
#[derive(Clone, Debug, Default)]
pub struct StrmData<'a> {
    pub buf: &'a [u8],
    pub size: u32,
    pub read_bits: u32,
}

impl<'a> StrmData<'a> {
    pub fn new(buf: &'a [u8], size: u32) -> Self {
        Self { buf, size, read_bits: 0 }
    }

    /// 바이트 안 비트 위치 (0~7)
    pub fn bit_pos(&self) -> u32 {
        self.read_bits & 7
    }

    /// 앞으로 32비트를 (소비하지 않고) 본다. 끝을 넘는 부분은 0 (원본 `h264bsdShowBits32`)
    pub fn show_bits32(&self) -> u32 {
        let pos = (self.read_bits >> 3) as usize;
        let bit_pos = self.bit_pos();
        let mut bits = self.size as i32 * 8 - self.read_bits as i32;
        if bits >= 32 {
            let p = &self.buf[pos..];
            let mut out = u32::from(p[0]) << 24 | u32::from(p[1]) << 16 | u32::from(p[2]) << 8 | u32::from(p[3]);
            if bit_pos != 0 {
                let byte = u32::from(p[4]);
                out <<= bit_pos;
                out |= byte >> (8 - bit_pos);
            }
            out
        } else if bits > 0 {
            let mut shift = 24 + bit_pos as i32;
            let mut i = pos;
            let mut out = u32::from(self.buf[i]) << shift;
            i += 1;
            bits -= 8 - bit_pos as i32;
            while bits > 0 {
                shift -= 8;
                out |= u32::from(self.buf[i]) << shift;
                i += 1;
                bits -= 8;
            }
            out
        } else {
            0
        }
    }

    /// `n` 비트를 버린다. 모자라면 [`END_OF_STREAM`] (그래도 읽은 위치는 늘어남 — 원본과 같음), 아니면 [`OK`]
    pub fn flush_bits(&mut self, n: u32) -> u32 {
        self.read_bits = self.read_bits.wrapping_add(n);
        if self.read_bits <= 8 * self.size { OK } else { END_OF_STREAM }
    }

    /// `n`(< 32) 비트를 읽는다. 모자라면 [`END_OF_STREAM`]
    pub fn get_bits(&mut self, n: u32) -> u32 {
        let out = self.show_bits32() >> (32 - n);
        if self.flush_bits(n) == OK { out } else { END_OF_STREAM }
    }

    /// 바이트 경계인가
    pub fn is_byte_aligned(&self) -> bool {
        self.bit_pos() == 0
    }

    /// RBSP 뒤 채움 비트 검사 (원본 `h264bsdRbspTrailingBits`)
    pub fn rbsp_trailing_bits(&mut self) -> u32 {
        let stuffing_length = 8 - self.bit_pos();
        let stuffing = self.get_bits(stuffing_length);
        if stuffing == END_OF_STREAM {
            return NOK;
        }
        if stuffing != 1 << (stuffing_length - 1) { NOK } else { OK }
    }

    /// 아직 읽을 RBSP 데이터가 더 있는가 (원본 `h264bsdMoreRbspData`)
    pub fn more_rbsp_data(&self) -> bool {
        let bits = self.size * 8 - self.read_bits;
        if bits == 0 {
            return false;
        }
        bits > 8 || (self.show_bits32() >> (32 - bits)) != (1u32 << (bits - 1))
    }
}

/// 앞쪽 0 비트 수 (`length` 비트 중, 원본 `h264bsdCountLeadingZeros`)
pub fn count_leading_zeros(value: u32, length: u32) -> u32 {
    let mut zeros = 0;
    let mut mask = 1u32 << (length - 1);
    while mask != 0 && value & mask == 0 {
        zeros += 1;
        mask >>= 1;
    }
    zeros
}

const BIG_CODE_NUM: u32 = 0xFFFF_FFFF;

/// 부호 없는 지수 골룸 (원본 `h264bsdDecodeExpGolombUnsigned`). 돌려줌 = 상태, `code_num` = 값
pub fn exp_golomb_unsigned(s: &mut StrmData<'_>, code_num: &mut u32) -> u32 {
    let bits = s.show_bits32();
    if bits >= 0x8000_0000 {
        s.flush_bits(1);
        *code_num = 0;
        return OK;
    } else if bits >= 0x4000_0000 {
        if s.flush_bits(3) == END_OF_STREAM {
            return NOK;
        }
        *code_num = 1 + ((bits >> 29) & 0x1);
        return OK;
    } else if bits >= 0x2000_0000 {
        if s.flush_bits(5) == END_OF_STREAM {
            return NOK;
        }
        *code_num = 3 + ((bits >> 27) & 0x3);
        return OK;
    } else if bits >= 0x1000_0000 {
        if s.flush_bits(7) == END_OF_STREAM {
            return NOK;
        }
        *code_num = 7 + ((bits >> 25) & 0x7);
        return OK;
    }
    let num_zeros = 4 + count_leading_zeros(bits, 28);
    if num_zeros == 32 {
        *code_num = 0;
        s.flush_bits(32);
        let b = s.get_bits(1);
        if b == 1 {
            let bits = s.show_bits32();
            if s.flush_bits(32) == END_OF_STREAM {
                return NOK;
            }
            if bits == 0 {
                *code_num = BIG_CODE_NUM;
                return OK;
            } else if bits == 1 {
                *code_num = BIG_CODE_NUM;
                return NOK;
            }
        }
        return NOK;
    }
    s.flush_bits(num_zeros + 1);
    let bits = s.get_bits(num_zeros);
    if bits == END_OF_STREAM {
        return NOK;
    }
    *code_num = (1u32 << num_zeros).wrapping_sub(1).wrapping_add(bits);
    OK
}

/// 부호 있는 지수 골룸 (원본 `h264bsdDecodeExpGolombSigned`)
pub fn exp_golomb_signed(s: &mut StrmData<'_>, value: &mut i32) -> u32 {
    let mut code_num = 0u32;
    let status = exp_golomb_unsigned(s, &mut code_num);
    if code_num == BIG_CODE_NUM {
        if status == OK {
            return NOK;
        }
        *value = i32::MIN;
        return OK;
    } else if status == OK {
        let h = (code_num.wrapping_add(1) >> 1) as i32;
        *value = if code_num & 1 != 0 { h } else { h.wrapping_neg() };
        return OK;
    }
    NOK
}

const CBP_INTRA4X4: [u8; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28, 35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20, 24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const CBP_INTER: [u8; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];

/// 코드 블록 패턴 매핑 지수 골룸 (원본 `h264bsdDecodeExpGolombMapped`)
pub fn exp_golomb_mapped(s: &mut StrmData<'_>, value: &mut u32, is_intra: bool) -> u32 {
    let mut code_num = 0u32;
    if exp_golomb_unsigned(s, &mut code_num) != OK {
        return NOK;
    }
    if code_num > 47 {
        return NOK;
    }
    *value = u32::from(if is_intra { CBP_INTRA4X4[code_num as usize] } else { CBP_INTER[code_num as usize] });
    OK
}

/// 줄인 지수 골룸 (원본 `h264bsdDecodeExpGolombTruncated`)
pub fn exp_golomb_truncated(s: &mut StrmData<'_>, value: &mut u32, greater_than_one: bool) -> u32 {
    if greater_than_one {
        return exp_golomb_unsigned(s, value);
    }
    *value = s.get_bits(1);
    if *value == END_OF_STREAM {
        return NOK;
    }
    *value ^= 1;
    OK
}

/// 바이트 열에서 NAL 하나를 꺼낸다(원본 `h264bsdExtractNalUnit`). 시작 코드가 있으면 그 다음부터, 없으면 통째로. 에뮬레이션 방지 바이트(00 00 03)는 제자리에서 뺀다.
/// 돌려줌 = (상태, 본문 시작 위치, 본문 크기(방지 바이트를 뺀 뒤), "소비한" 바이트 수)
pub fn extract_nal_unit(buf: &mut [u8]) -> (u32, usize, u32, u32) {
    let len = buf.len() as u32;
    let mut has_emulation = false;
    let mut invalid_stream = false;
    let init_byte_count;
    let mut zero_count: u32;
    #[allow(unused_assignments)]
    let mut size: u32 = 0;
    // 바이트 스트림 형식이면 000001 또는 000000 으로 시작
    if len > 3 && buf[0] == 0 && buf[1] == 0 && (buf[2] & 0xFE) == 0 {
        // NAL 시작점(첫 시작 코드 접두사 뒤)을 찾는다
        zero_count = 2;
        let mut byte_count = 2u32;
        let mut read = 2usize;
        loop {
            let byte = buf[read];
            read += 1;
            byte_count += 1;
            if byte_count == len {
                // 시작 코드 접두사를 못 찾음 → 오류
                return (NOK, 0, 0, len);
            }
            if byte == 0 {
                zero_count += 1;
            } else if byte == 1 && zero_count >= 2 {
                break;
            } else {
                zero_count = 0;
            }
        }
        init_byte_count = byte_count;
        // NAL 크기: 다음 시작 코드 접두사나 끝까지, 뒤의 0 바이트는 무시
        zero_count = 0;
        loop {
            let byte = buf[read];
            read += 1;
            byte_count += 1;
            if byte == 0 {
                zero_count += 1;
            }
            if byte == 3 && zero_count == 2 {
                has_emulation = true;
            }
            if byte == 1 && zero_count >= 2 {
                size = byte_count - init_byte_count - zero_count - 1;
                zero_count -= zero_count.min(3);
                break;
            } else if byte != 0 {
                if zero_count >= 3 {
                    invalid_stream = true;
                }
                zero_count = 0;
            }
            if byte_count == len {
                size = byte_count - init_byte_count - zero_count;
                break;
            }
        }
    } else {
        // 분리된 NAL 하나가 입력
        init_byte_count = 0;
        zero_count = 0;
        size = len;
        has_emulation = true;
    }
    let start = init_byte_count as usize;
    let read_bytes = size + init_byte_count + zero_count;
    if invalid_stream {
        return (NOK, start, size, read_bytes);
    }
    // RBSP 처리 전에 에뮬레이션 방지 바이트 제거
    if has_emulation {
        let tmp = size;
        let (mut r, mut w) = (start, start);
        let mut zc = 0u32;
        let mut i = tmp;
        while i > 0 {
            i -= 1;
            if zc == 2 && buf[r] == 3 {
                // 방지 바이트 뒤에는 00·01·02·03 중 하나가 와야 하고 스트림 마지막일 수 없음
                if i == 0 || buf[r + 1] > 3 {
                    return (NOK, start, size, read_bytes);
                }
                r += 1;
                zc = 0;
            } else {
                // NAL 안에 000000·000001·000002 가 있으면 안 됨
                if zc == 2 && buf[r] <= 2 {
                    return (NOK, start, size, read_bytes);
                }
                if buf[r] == 0 {
                    zc += 1;
                } else {
                    zc = 0;
                }
                buf[w] = buf[r];
                w += 1;
                r += 1;
            }
        }
        size -= (r - w) as u32;
    }
    (OK, start, size, read_bytes)
}

/// NAL 종류 (원본 `nalUnitType_e`)
pub const NAL_CODED_SLICE: u32 = 1;
pub const NAL_CODED_SLICE_IDR: u32 = 5;
pub const NAL_SEI: u32 = 6;
pub const NAL_SEQ_PARAM_SET: u32 = 7;
pub const NAL_PIC_PARAM_SET: u32 = 8;
pub const NAL_ACCESS_UNIT_DELIMITER: u32 = 9;
pub const NAL_END_OF_SEQUENCE: u32 = 10;
pub const NAL_END_OF_STREAM: u32 = 11;
pub const NAL_FILLER_DATA: u32 = 12;

/// NAL 머리 (원본 `nalUnit_t`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NalUnit {
    pub nal_unit_type: u32,
    pub nal_ref_idc: u32,
}

/// NAL 머리 해석 (원본 `h264bsdDecodeNalUnit`)
pub fn decode_nal_unit(s: &mut StrmData<'_>, nal: &mut NalUnit) -> u32 {
    // forbidden_zero_bit (0 인지 검사하지 않음)
    let tmp = s.get_bits(1);
    if tmp == END_OF_STREAM {
        return NOK;
    }
    nal.nal_ref_idc = s.get_bits(2);
    let tmp = s.get_bits(5);
    nal.nal_unit_type = tmp;
    // 데이터 분할 NAL 은 지원 안 함
    if tmp == 2 || tmp == 3 || tmp == 4 {
        return NOK;
    }
    // 이 종류는 nal_ref_idc 가 0 이면 안 됨
    if (tmp == NAL_SEQ_PARAM_SET || tmp == NAL_PIC_PARAM_SET || tmp == NAL_CODED_SLICE_IDR) && nal.nal_ref_idc == 0 {
        return NOK;
    }
    // 이 종류는 nal_ref_idc 가 0 이어야 함
    if (tmp == NAL_SEI || tmp == NAL_ACCESS_UNIT_DELIMITER || tmp == NAL_END_OF_SEQUENCE || tmp == NAL_END_OF_STREAM || tmp == NAL_FILLER_DATA) && nal.nal_ref_idc != 0 {
        return NOK;
    }
    OK
}

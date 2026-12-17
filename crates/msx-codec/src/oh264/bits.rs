// made in Kim.T.W. 수정일 : 2026-12-07
//! 비트 읽개 — 원본 `bit_stream.h/.cpp`(`DecInitBits`) + `dec_golomb.h`(`BsGetBits`·`BsGetOneBit`·`BsGetUe`·`BsGetSe`·`BsGetTe0`·`CheckMoreRBSPData`).
//!
//! 이 파일은 설계자가 직접 채운 것 (모든 구문 해독이 의존하므로 구현 순서 제약을 없애려고). 담당 에이전트(params/cavlc/...)는 그대로 쓴다.
//! 원본은 32비트 캐시 + 16비트씩 채우는 방식이지만 읽는 값은 같다. 다른 점 (오류 흐름에만 영향):
//! - 끝을 넘어 읽으면 0 비트가 나오고, 끝에서 32비트(4바이트)를 더 넘기면 `ERR_INFO_READ_OVERFLOW` (원본은 "허용 바이트 + 1" 을 넘는 16비트 채움에서 같은 오류).
//! - ue(v) 의 앞 0 이 32개 이상이면 `ERR_INFO_READ_LEADING_ZERO` (원본 `GetLeadingZeroBits` 가 -1).
//!
//! `BitReader` 는 바이트 조각을 **빌려** 쓴다 (`Dec` 안에 두지 않는다 — 구조체 안 자기 참조를 피하려고 해독 함수들이 `br: &mut BitReader` 를 따로 받음).

use super::errors::*;
use super::types::R;

/// 비트 읽개. `buf` = NAL 본문(에뮬레이션 방지 바이트 제거 뒤), `bits` = 유효 비트 수 (원본 `SBitStringAux::iBits`)
#[derive(Clone, Copy)]
pub struct BitReader<'b> {
    buf: &'b [u8],
    bits: usize,
    pos: usize,
}

impl<'b> BitReader<'b> {
    /// 원본 `DecInitBits(pBs, kpBuf, kiSize)`: `bits` = 비트 수
    pub fn new(buf: &'b [u8], bits: usize) -> Self {
        let bits = bits.min(buf.len() * 8);
        // 원본 `pEndBuf = pStartBuf + (iBits + 7) / 8`: 그 뒤 바이트는 읽히지 않고 0 으로 보인다
        let buf = &buf[..bits.div_ceil(8)];
        Self { buf, bits, pos: 0 }
    }

    /// 바이트 조각 전체를 읽개로 (비트 수 = 길이 × 8)
    pub fn from_bytes(buf: &'b [u8]) -> Self {
        Self::new(buf, buf.len() * 8)
    }

    /// 원본 버퍼 (CABAC 엔진이 같은 버퍼에서 이어 읽을 때)
    pub fn buf(&self) -> &'b [u8] {
        self.buf
    }

    /// 지금까지 읽은 비트 수 (원본 `(pCurBuf - pStartBuf - 2) * 8 - iLeftBits` 와 같은 값)
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// 읽는 위치를 옮김 (CABAC 가 끝나고 PCM 등을 읽으러 돌아올 때 `RestoreCabacDecEngineToBS` 용)
    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// 유효 비트 수 (`iBits`)
    pub fn bits(&self) -> usize {
        self.bits
    }

    /// 원본 `CheckMoreRBSPData`: `iBits - 읽은 비트 > 1`
    pub fn more_rbsp_data(&self) -> bool {
        self.bits as i64 - self.pos as i64 > 1
    }

    fn bit_at(&self, p: usize) -> u32 {
        match self.buf.get(p >> 3) {
            Some(&b) => u32::from((b >> (7 - (p & 7))) & 1),
            None => 0,
        }
    }

    /// 앞으로 `n`(0..=32) 비트를 읽지 않고 봄 (끝 너머는 0)
    pub fn peek_bits(&self, n: u32) -> u32 {
        let mut v: u64 = 0;
        for i in 0..n as usize {
            v = (v << 1) | u64::from(self.bit_at(self.pos + i));
        }
        v as u32
    }

    /// 원본 `GET_WORD` 의 `iReadBytes > iAllowedBytes + 1` 오류와 같은 조건 (params 단독 시험이 원본과 비교해 확인, 2026-11-27):
    /// 원본은 16비트씩 채우므로(처음 4바이트) 읽은 비트가 `8 * (허용 바이트를 짝수로 올림)` 을 넘으면 다음 채움에서 `ERR_INFO_READ_OVERFLOW`.
    fn check_overflow(&self) -> R<()> {
        let allowed = self.buf.len();
        if self.pos > 8 * (allowed + (allowed & 1)).max(2) {
            return Err(ERR_INFO_READ_OVERFLOW);
        }
        Ok(())
    }

    /// 원본 `BsGetBits`: `n`(0..=32) 비트
    pub fn get_bits(&mut self, n: u32) -> R<u32> {
        let v = self.peek_bits(n);
        self.pos += n as usize;
        self.check_overflow()?;
        Ok(v)
    }

    /// 원본 `BsGetOneBit`
    pub fn get_one_bit(&mut self) -> R<u32> {
        self.get_bits(1)
    }

    /// 원본 `BsGetUe`
    pub fn get_ue(&mut self) -> R<u32> {
        // 원본 `GetLeadingZeroBits`: 32비트 창(`uiCurBits`)에는 아직 안 읽은 비트가 16..32 개만 들어 있다 (16비트씩 채움: 창 끝 = max(32, 16 + 16*ceil(읽은 비트/16))).
        // 그 비트가 전부 0 이면 -1 → `ERR_INFO_READ_LEADING_ZERO` (진짜 앞 0 이 16개 넘게 이어져도 창이 모자라면 오류).
        let c = self.pos;
        let window = (16 + 16 * c.div_ceil(16)).max(32) - c;
        let mut lz = 0u32;
        while self.bit_at(c + lz as usize) == 0 {
            lz += 1;
            if lz as usize >= window {
                return Err(ERR_INFO_READ_LEADING_ZERO);
            }
        }
        self.pos += lz as usize + 1;
        let v = if lz > 0 { self.peek_bits(lz) } else { 0 };
        self.pos += lz as usize;
        self.check_overflow()?;
        Ok((((1u64 << lz) - 1) + u64::from(v)) as u32)
    }

    /// 원본 `BsGetSe`
    pub fn get_se(&mut self) -> R<i32> {
        let c = self.get_ue()?;
        Ok(if c & 1 != 0 { ((i64::from(c) + 1) >> 1) as i32 } else { -((c >> 1) as i32) })
    }

    /// 원본 `BsGetTe0(range)`: range 1 → 0, 2 → 비트 뒤집기, 그 밖 → ue
    pub fn get_te0(&mut self, range: i32) -> R<u32> {
        if range == 1 {
            Ok(0)
        } else if range == 2 {
            Ok(self.get_one_bit()? ^ 1)
        } else {
            self.get_ue()
        }
    }
}


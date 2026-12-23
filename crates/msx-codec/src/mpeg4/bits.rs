// made in Kim.T.W. 수정일 : 2026-12-23
//! 비트 읽기와 부호 풀기. xvidcore 1.3.7 `bitstream/bitstream.h`·`mbcoding.c`(GPL-2.0 이상)를 옮김. 자료 끝을 넘으면 0 이 나온다.

use super::tables::{CBPY, DC_LUM, DCT, MAX_LEVEL, MAX_RUN, MCBPC_INTER, MCBPC_INTRA, MV0, MV1, MV2, QUANT_INTER, SCAN};

pub(super) struct Bits<'a> {
    d: &'a [u8],
    /// 비트 자리
    pos: usize,
}

impl<'a> Bits<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0 }
    }

    /// 앞 `n` 바이트가 남아 있는가
    pub fn has_bytes(&self, n: usize) -> bool {
        (self.pos >> 3) + n <= self.d.len()
    }

    /// 자료 끝을 넘어 읽었는가
    pub fn over(&self) -> bool {
        self.pos > self.d.len() * 8
    }

    #[inline(always)]
    fn top32(&self, pos: usize) -> u32 {
        let i = pos >> 3;
        let w = match self.d.get(i..).and_then(|s| s.first_chunk::<8>()) {
            Some(b) => u64::from_be_bytes(*b),
            None => {
                let mut b = [0u8; 8];
                for (k, v) in b.iter_mut().enumerate() {
                    *v = self.d.get(i + k).copied().unwrap_or(0);
                }
                u64::from_be_bytes(b)
            }
        };
        ((w << (pos & 7)) >> 32) as u32
    }

    /// 다음 `n` 비트 (1~32)를 보기만
    #[inline(always)]
    pub fn show(&self, n: u32) -> u32 {
        self.top32(self.pos) >> (32 - n)
    }

    #[inline(always)]
    pub fn skip(&mut self, n: u32) {
        self.pos += n as usize;
    }

    /// 다음 `n` 비트 (0~32)
    #[inline(always)]
    pub fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.show(n);
        self.skip(n);
        v
    }

    #[inline(always)]
    pub fn bit(&mut self) -> bool {
        self.get(1) != 0
    }

    pub fn align(&mut self) {
        self.pos = (self.pos + 7) & !7;
    }

    /// 다음 바이트 자리까지의 비트 수 (1~8: 맞아 있으면 8)
    pub fn to_byte(&self) -> u32 {
        8 - (self.pos & 7) as u32
    }

    /// 여기에 다시 맞춤 표시가 있는가 (`check_resync_marker`)
    #[inline]
    pub fn resync(&self, add: u32) -> bool {
        let n = self.to_byte();
        self.show(n) == (1 << (n - 1)) - 1 && self.top32(self.pos + n as usize) >> (32 - (17 + add)) == 1
    }

    pub fn mcbpc_intra(&mut self) -> i32 {
        let (v, n) = MCBPC_INTRA[(self.show(9) >> 3) as usize];
        self.skip(u32::from(n));
        i32::from(v)
    }

    pub fn mcbpc_inter(&mut self) -> i32 {
        let (v, n) = MCBPC_INTER[self.show(9).min(256) as usize];
        self.skip(u32::from(n));
        i32::from(v)
    }

    pub fn cbpy(&mut self, intra: bool) -> i32 {
        let (v, n) = CBPY[self.show(6) as usize];
        self.skip(u32::from(n));
        let v = i32::from(v);
        if intra { v } else { 15 - v }
    }

    fn mv_data(&mut self) -> i32 {
        if self.bit() {
            return 0;
        }
        let i = self.show(12) as usize;
        let (v, n) = if i >= 512 {
            MV0[(i >> 8) - 2]
        } else if i >= 128 {
            MV1[(i >> 2) - 32]
        } else {
            MV2[i.wrapping_sub(4) & 0x7F]
        };
        self.skip(u32::from(n));
        i32::from(v)
    }

    /// 움직임 차이 하나 (`fcode` 1~7)
    pub fn mv(&mut self, fcode: u32) -> i32 {
        let d = self.mv_data();
        if fcode <= 1 || d == 0 {
            return d;
        }
        let res = self.get(fcode - 1) as i32;
        let m = ((d.abs() - 1) << (fcode - 1)) + res + 1;
        if d < 0 { -m } else { m }
    }

    pub fn dc_dif(&mut self, size: u32) -> i32 {
        let c = self.get(size) as i32;
        if c >> (size - 1) == 0 { -(c ^ ((1 << size) - 1)) } else { c }
    }

    pub fn dc_size_lum(&mut self) -> u32 {
        let mut c = self.show(11);
        for i in (4..=11).rev() {
            if c == 1 {
                self.skip(i);
                return i + 1;
            }
            c >>= 1;
        }
        let (v, n) = DC_LUM[(c & 7) as usize];
        self.skip(u32::from(n));
        v as u32
    }

    pub fn dc_size_chrom(&mut self) -> u32 {
        let mut c = self.show(12);
        for i in (3..=12).rev() {
            if c == 1 {
                self.skip(i);
                return i;
            }
            c >>= 1;
        }
        3 - self.get(2)
    }

    /// 계수 하나: (건너뜀, 끝, 크기). 없는 부호면 `None`
    #[inline(always)]
    fn coeff(&mut self, intra: usize) -> Option<(u32, bool, i32)> {
        let mut c = self.show(32);
        let sign = |c: u32, len: u8, v: i32| if (c >> (31 - u32::from(len))) & 1 != 0 { -v } else { v };
        if c >> 25 != 3 {
            let e = DCT[intra][(c >> 20) as usize];
            if e.level == 0 {
                return None;
            }
            self.skip(u32::from(e.len) + 1);
            return Some((u32::from(e.run), e.last != 0, sign(c, e.len, i32::from(e.level))));
        }
        c <<= 7;
        let mode = c >> 30;
        if mode < 3 {
            let sk = if mode == 2 { 2 } else { 1 };
            c <<= sk;
            let e = DCT[intra][(c >> 20) as usize];
            if e.level == 0 {
                return None;
            }
            let (mut run, mut level) = (u32::from(e.run), i32::from(e.level));
            if mode < 2 {
                level += i32::from(MAX_LEVEL[intra][usize::from(e.last)][usize::from(e.run)]);
            } else {
                run += u32::from(MAX_RUN[intra][usize::from(e.last)][usize::from(e.level)]) + 1;
            }
            self.skip(7 + sk + u32::from(e.len) + 1);
            return Some((run, e.last != 0, sign(c, e.len, level)));
        }
        c <<= 2;
        self.skip(30);
        Some(((c >> 25) & 63, c >> 31 != 0, (((c >> 12) << 20) as i32) >> 20))
    }

    /// 화면 안 칸의 계수들
    pub fn intra_block(&mut self, b: &mut [i16; 64], dir: usize, start: usize) {
        let scan = &SCAN[dir];
        let mut p = start;
        while let Some((run, last, v)) = self.coeff(1) {
            p += run as usize;
            if p > 63 {
                break;
            }
            b[usize::from(scan[p]) & 63] = v as i16;
            p += 1;
            if last {
                break;
            }
        }
    }

    /// 화면 사이 칸의 계수들을 되돌리며 읽음 (H.263 방식)
    pub fn inter_block_h263(&mut self, b: &mut [i16; 64], dir: usize, q: i32) {
        let scan = &SCAN[dir];
        let add = if q & 1 != 0 { q } else { q - 1 };
        let mut p = 0;
        while let Some((run, last, v)) = self.coeff(0) {
            p += run as usize;
            if p > 63 {
                break;
            }
            let v = if v < 0 { v * 2 * q - add } else { v * 2 * q + add };
            b[usize::from(scan[p]) & 63] = v.clamp(-2048, 2047) as i16;
            p += 1;
            if last {
                break;
            }
        }
    }

    /// 화면 사이 칸의 계수들을 되돌리며 읽음 (MPEG 방식: 표와 짝 맞춤)
    pub fn inter_block_mpeg(&mut self, b: &mut [i16; 64], dir: usize, q: i32, m: &[u8; 64]) {
        let scan = &SCAN[dir];
        let (mut p, mut sum) = (0, 0i32);
        while let Some((run, last, v)) = self.coeff(0) {
            p += run as usize;
            if p > 63 {
                break;
            }
            let at = usize::from(scan[p]) & 63;
            let a = ((2 * v.abs() + 1) * i32::from(m[at]) * q) >> 4;
            let v = if v < 0 { (-a).max(-2048) } else { a.min(2047) };
            b[at] = v as i16;
            sum ^= v;
            p += 1;
            if last {
                break;
            }
        }
        if sum & 1 == 0 {
            b[63] ^= 1;
        }
    }

    /// 전체 움직임 점의 길이 (`bs_get_spritetrajectory`)
    pub fn sprite_len(&mut self) -> u32 {
        const T: [(u32, u32); 12] = [(0, 2), (2, 3), (3, 3), (4, 3), (5, 3), (6, 3), (0xE, 4), (0x1E, 5), (0x3E, 6), (0x7E, 7), (0xFE, 8), (0x1FE, 9)];
        for (i, &(c, n)) in T.iter().enumerate() {
            if self.show(n) == c {
                self.skip(n);
                return i as u32;
            }
        }
        0
    }

    /// 되돌림 표 읽기 (`bs_get_matrix`)
    pub fn matrix(&mut self) -> [u8; 64] {
        let mut m = QUANT_INTER;
        let (mut i, mut last) = (0, 0);
        while i < 64 {
            let v = self.get(8) as u8;
            if v == 0 {
                break;
            }
            m[usize::from(SCAN[0][i]) & 63] = v;
            last = v;
            i += 1;
        }
        for &s in &SCAN[0][i..] {
            m[usize::from(s) & 63] = last;
        }
        m
    }
}

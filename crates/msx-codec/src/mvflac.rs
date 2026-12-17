// made in Kim.T.W. 수정일 : 2026-11-28
//! FLAC 프레임 해독기 (9.0.23 `src/mvflac.c`·`mvflac.h` 이식 — 규격 RFC 9639 대로 직접 만든 것이라 외부 코드 없음). X86 Multimedia 소리 쪽(`mvsnd`)의 파일 재생이 쓴다.
//!
//! 스트림을 프레임 하나씩 풀기 위한 것: 메타데이터는 부르는 쪽이 STREAMINFO 만 읽어 [`info`] 에 넣고, 프레임 시작부터 바이트를 준다.
//! 지원: 1~2채널, 4~24비트(풀어 낸 값은 비트 수 그대로 `i32`), 블록 크기 ≤ [`MAXBS`]. 프레임 CRC-16 은 검사하지 않음(머리 CRC-8 만).
//! 동작은 C 와 한 줄씩 같게 옮겼다(잘못된 스트림에서 어디까지 풀리는지도) — 정수 넘침은 C 의 실제 동작(감싸기)대로.

/// 블록 크기 최대
pub const MAXBS: usize = 8192;

/// STREAMINFO (9.0.23 `FlacInfo`). 0 으로 채워도 유효
#[derive(Clone, Copy, Debug, Default)]
pub struct FlacInfo {
    pub min_bs: u32,
    pub max_bs: u32,
    pub min_fs: u32,
    pub max_fs: u32,
    pub sr: u32,
    pub ch: i32,
    pub bps: i32,
    /// 전체 샘플 수(채널당, 0 = 모름)
    pub total: u64,
}

/// 프레임 머리 (9.0.23 `FlacHdr`)
#[derive(Clone, Copy, Debug, Default)]
pub struct FlacHdr {
    pub bs: u32,
    pub sr: u32,
    pub nch: i32,
    pub assign: i32,
    pub bps: i32,
    pub var: bool,
    pub num: u64,
    pub len: u32,
}

impl FlacInfo {
    pub const fn zero() -> Self {
        Self { min_bs: 0, max_bs: 0, min_fs: 0, max_fs: 0, sr: 0, ch: 0, bps: 0, total: 0 }
    }
}

/// 비트 읽개 (`pos` = 바이트, `bit` = 그 바이트에서 쓴 비트 수)
struct Br<'a> {
    b: &'a [u8],
    n: u32,
    pos: u32,
    bit: i32,
    over: i32,
}

impl Br<'_> {
    /// k ≤ 32. 모자라면 `over` 를 세우고 0
    fn bits(&mut self, mut k: i32) -> u32 {
        let mut v = 0u32;
        while k > 0 {
            if self.pos >= self.n {
                self.over = 1;
                return 0;
            }
            let avail = 8 - self.bit;
            let t = k.min(avail);
            let cur = (u32::from(self.b[self.pos as usize]) >> (avail - t)) & ((1u32 << t) - 1);
            v = if t == 32 { cur } else { (v << t) | cur };
            self.bit += t;
            k -= t;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        v
    }

    fn sbits(&mut self, k: i32) -> i32 {
        if k <= 0 {
            return 0;
        }
        let v = self.bits(k);
        if k >= 32 { v as i32 } else { ((v << (32 - k)) as i32) >> (32 - k) }
    }

    /// 1 이 나올 때까지 센 0 의 수 (FLAC 규약)
    fn unary(&mut self) -> u32 {
        let mut q = 0u32;
        while self.over == 0 {
            if self.bits(1) == 0 {
                q += 1;
            } else {
                break;
            }
            if q > (1 << 24) {
                self.over = 2;
                break;
            }
        }
        q
    }
}

fn crc8(p: &[u8]) -> u8 {
    let mut c = 0u8;
    for &x in p {
        c ^= x;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
        }
    }
    c
}

/// STREAMINFO 블록 본문 34바이트 → `fi`. 쓸 수 있으면 `true` (채널 > 2, 블록 > [`MAXBS`] 등이면 `false`). 실패해도 `fi` 는 채워짐(C 와 같음)
pub fn info(fi: &mut FlacInfo, b: &[u8]) -> bool {
    let u = |i: usize| u32::from(b[i]);
    fi.min_bs = (u(0) << 8) | u(1);
    fi.max_bs = (u(2) << 8) | u(3);
    fi.min_fs = (u(4) << 16) | (u(5) << 8) | u(6);
    fi.max_fs = (u(7) << 16) | (u(8) << 8) | u(9);
    fi.sr = (u(10) << 12) | (u(11) << 4) | (u(12) >> 4);
    fi.ch = ((u(12) >> 1) & 7) as i32 + 1;
    fi.bps = (((u(12) & 1) << 4) | (u(13) >> 4)) as i32 + 1;
    fi.total = (u64::from(b[13] & 15) << 32) | (u64::from(b[14]) << 24) | (u64::from(b[15]) << 16) | (u64::from(b[16]) << 8) | u64::from(b[17]);
    !(fi.ch > 2 || fi.bps < 4 || fi.bps > 24 || fi.sr == 0 || fi.max_bs > MAXBS as u32 || fi.max_bs < 16)
}

/// 프레임 머리: 길이(> 0), 데이터가 모자라면 0, 잘못이면 -1 (`b` 의 길이가 `n`)
pub fn header(fi: &FlacInfo, b: &[u8], h: &mut FlacHdr) -> i32 {
    let n = b.len() as u32;
    if n < 5 {
        return 0;
    }
    if b[0] != 0xFF || (b[1] & 0xFE) != 0xF8 {
        return -1;
    }
    h.var = b[1] & 1 != 0;
    let (bsc, src, asg, szc) = (i32::from(b[2] >> 4), i32::from(b[2] & 15), i32::from(b[3] >> 4), i32::from((b[3] >> 1) & 7));
    if b[3] & 1 != 0 {
        return -1;
    }
    let mut p = 4u32;
    let c0 = b[p as usize];
    let ln: u32 = if c0 < 0x80 {
        1
    } else if (c0 & 0xE0) == 0xC0 {
        2
    } else if (c0 & 0xF0) == 0xE0 {
        3
    } else if (c0 & 0xF8) == 0xF0 {
        4
    } else if (c0 & 0xFC) == 0xF8 {
        5
    } else if (c0 & 0xFE) == 0xFC {
        6
    } else if c0 == 0xFE {
        7
    } else {
        0
    };
    if ln == 0 {
        return -1;
    }
    if n < p + ln {
        return 0;
    }
    let mut num = if ln == 1 { u64::from(c0) } else { u64::from(c0 & (0x7Fu8 >> ln)) };
    for i in 1..ln {
        let x = b[(p + i) as usize];
        if (x & 0xC0) != 0x80 {
            return -1;
        }
        num = (num << 6) | u64::from(x & 0x3F);
    }
    p += ln;
    h.num = num;
    let bs: u32;
    if bsc == 0 {
        return -1;
    } else if bsc == 1 {
        bs = 192;
    } else if bsc <= 5 {
        bs = 576u32 << (bsc - 2);
    } else if bsc == 6 {
        if n < p + 1 {
            return 0;
        }
        bs = u32::from(b[p as usize]) + 1;
        p += 1;
    } else if bsc == 7 {
        if n < p + 2 {
            return 0;
        }
        bs = ((u32::from(b[p as usize]) << 8) | u32::from(b[p as usize + 1])) + 1;
        p += 2;
    } else {
        bs = 256u32 << (bsc - 8);
    }
    let sr: u32 = match src {
        0 => fi.sr,
        1 => 88200,
        2 => 176_400,
        3 => 192_000,
        4 => 8000,
        5 => 16000,
        6 => 22050,
        7 => 24000,
        8 => 32000,
        9 => 44100,
        10 => 48000,
        11 => 96000,
        12 => {
            if n < p + 1 {
                return 0;
            }
            let v = u32::from(b[p as usize]) * 1000;
            p += 1;
            v
        }
        13 => {
            if n < p + 2 {
                return 0;
            }
            let v = (u32::from(b[p as usize]) << 8) | u32::from(b[p as usize + 1]);
            p += 2;
            v
        }
        14 => {
            if n < p + 2 {
                return 0;
            }
            let v = ((u32::from(b[p as usize]) << 8) | u32::from(b[p as usize + 1])) * 10;
            p += 2;
            v
        }
        _ => return -1,
    };
    let bps: i32 = match szc {
        0 => fi.bps,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        _ => return -1,
    };
    if asg > 10 {
        return -1;
    }
    if n < p + 1 {
        return 0;
    }
    if crc8(&b[..p as usize]) != b[p as usize] {
        return -1;
    }
    p += 1;
    h.bs = bs;
    h.sr = sr;
    h.bps = bps;
    h.assign = asg;
    h.nch = if asg < 8 { asg + 1 } else { 2 };
    h.len = p;
    if bs > MAXBS as u32 || h.nch > 2 || !(4..=24).contains(&bps) {
        return -1;
    }
    p as i32
}

/// 잔차를 `out[order..bs)` 에 먼저 풀어 둠. 1 = 좋음, 0 = 데이터 모자람, -1 = 잘못
fn residual(r: &mut Br, out: &mut [i32], bs: u32, order: u32) -> i32 {
    let method = r.bits(2);
    if method > 1 {
        return -1;
    }
    let po = r.bits(4);
    let parts = 1u32 << po;
    if (bs >> po) < order || (bs & (parts - 1)) != 0 {
        return -1;
    }
    let n = bs >> po;
    let mut idx = order as usize;
    let pbits = if method != 0 { 5 } else { 4 };
    let esc = if method != 0 { 31 } else { 15 };
    for p in 0..parts {
        let cnt = if p != 0 { n } else { n - order };
        let k = r.bits(pbits);
        if r.over != 0 {
            return 0;
        }
        if k == esc {
            let rb = r.bits(5) as i32;
            for _ in 0..cnt {
                out[idx] = r.sbits(rb);
                idx += 1;
            }
        } else {
            for _ in 0..cnt {
                let q = r.unary();
                let v = (q << k) | if k != 0 { r.bits(k as i32) } else { 0 };
                out[idx] = ((v >> 1) as i32) ^ -((v & 1) as i32);
                idx += 1;
                if r.over != 0 {
                    return 0;
                }
            }
        }
        if r.over != 0 {
            return 0;
        }
    }
    1
}

fn subframe(r: &mut Br, out: &mut [i32], bs: u32, mut bps: i32) -> i32 {
    if r.bits(1) != 0 {
        return -1;
    }
    let ty = r.bits(6);
    let mut wasted = 0u32;
    if r.bits(1) != 0 {
        wasted = 1;
        while r.over == 0 && r.bits(1) == 0 {
            wasted += 1;
        }
    }
    if r.over != 0 {
        return 0;
    }
    bps -= wasted as i32;
    if !(1..=32).contains(&bps) {
        return -1;
    }
    let bs_us = bs as usize;
    if ty == 0 {
        let v = r.sbits(bps);
        out[..bs_us].fill(v);
    } else if ty == 1 {
        for o in out[..bs_us].iter_mut() {
            *o = r.sbits(bps);
        }
    } else if (8..=12).contains(&ty) {
        let o = ty & 7;
        if o > 4 || o > bs {
            return -1;
        }
        for x in out.iter_mut().take(o as usize) {
            *x = r.sbits(bps);
        }
        let rr = residual(r, out, bs, o);
        if rr <= 0 {
            return rr;
        }
        for i in o as usize..bs_us {
            let g = |k: usize| i64::from(out[i - k]);
            let p: i64 = match o {
                1 => g(1),
                2 => 2 * g(1) - g(2),
                3 => 3 * g(1) - 3 * g(2) + g(3),
                4 => 4 * g(1) - 6 * g(2) + 4 * g(3) - g(4),
                _ => 0,
            };
            out[i] = (p + i64::from(out[i])) as i32;
        }
    } else if ty >= 32 {
        let o = (ty & 31) + 1;
        if o > bs {
            return -1;
        }
        for x in out.iter_mut().take(o as usize) {
            *x = r.sbits(bps);
        }
        let prec = r.bits(4) + 1;
        if prec == 16 {
            return -1;
        }
        let shift = r.sbits(5);
        if shift < 0 {
            return -1;
        }
        let mut co = [0i32; 32];
        for c in co.iter_mut().take(o as usize) {
            *c = r.sbits(prec as i32);
        }
        if r.over != 0 {
            return 0;
        }
        let rr = residual(r, out, bs, o);
        if rr <= 0 {
            return rr;
        }
        for i in o as usize..bs_us {
            let mut s = 0i64;
            for (j, &c) in co.iter().enumerate().take(o as usize) {
                s += i64::from(c) * i64::from(out[i - 1 - j]);
            }
            out[i] = ((s >> shift) + i64::from(out[i])) as i32;
        }
    } else {
        return -1;
    }
    if wasted != 0 {
        for o in out[..bs_us].iter_mut() {
            *o = ((*o as u32).wrapping_shl(wasted)) as i32;
        }
    }
    if r.over != 0 { 0 } else { 1 }
}

/// 프레임 하나: 쓴 바이트 수(> 0), 모자라면 0, 잘못이면 -1. `out0`/`out1` = 채널별 샘플(각 [`MAXBS`] 개 이상), `h` 에 머리
pub fn frame(fi: &FlacInfo, b: &[u8], out0: &mut [i32], out1: &mut [i32], h: &mut FlacHdr) -> i32 {
    let n = b.len() as u32;
    let hl = header(fi, b, h);
    if hl <= 0 {
        return hl;
    }
    let mut r = Br { b, n, pos: hl as u32, bit: 0, over: 0 };
    for c in 0..h.nch {
        let bps = h.bps + i32::from((h.assign == 8 && c == 1) || (h.assign == 9 && c == 0) || (h.assign == 10 && c == 1));
        let rr = subframe(&mut r, if c == 0 { &mut *out0 } else { &mut *out1 }, h.bs, bps);
        if rr <= 0 {
            return rr;
        }
    }
    if r.bit != 0 {
        r.bit = 0;
        r.pos += 1;
    }
    if r.pos + 2 > n {
        return 0;
    }
    r.pos += 2; // 프레임 CRC-16: 검사 안 함
    let bs = h.bs as usize;
    if h.assign == 8 {
        for i in 0..bs {
            out1[i] = out0[i].wrapping_sub(out1[i]);
        }
    } else if h.assign == 9 {
        for i in 0..bs {
            out0[i] = out0[i].wrapping_add(out1[i]);
        }
    } else if h.assign == 10 {
        for i in 0..bs {
            let (m, s) = (out0[i], out1[i]);
            let m = ((m as u32) << 1 | (s as u32 & 1)) as i32;
            out0[i] = m.wrapping_add(s) >> 1;
            out1[i] = m.wrapping_sub(s) >> 1;
        }
    }
    r.pos as i32
}

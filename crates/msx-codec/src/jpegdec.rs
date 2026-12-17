// made in Kim.T.W. 수정일 : 2026-11-28
//! 베이스라인 JPEG(허프만) 해독기 — AVI 의 MJPEG 용 (9.0.23 `jpegdec.c`·`jpegdec.h`).
//! 1·3 성분, 표본화 1x1·2x1·1x2·2x2, 재시작 표시 지원. DHT 가 없으면(MJPEG 의 AVI1 틀) 표준 허프만 표를 쓴다. 정수 IDCT(12비트 고정소수).
//! 결과는 I420(Y, U, V 순서로 붙음; 폭·높이는 짝수로 올림, 색은 방송용 범위 Y16~235 / UV16~240).
//!
//! 9.0.23 은 성분 면을 정적 메모리(`pl`)에 두고 호출 사이에 지우지 않는다(깨진 장은 앞 장의 남은 면 위에 그려짐).
//! 같은 동작을 위해 면 메모리는 호출 쪽이 한 번 잡아 계속 빌려 준다([`PLANES_BYTES`], 처음엔 0).

#![allow(clippy::needless_range_loop, clippy::too_many_lines)] // 9.0.23 C 의 모양을 그대로 따름

/// 최대 폭·높이
pub const MAXW: usize = 1280;
pub const MAXH: usize = 720;
/// 출력(I420) 최대 바이트 (9.0.23 `JPG_OUT_BYTES`)
pub const OUT_BYTES: usize = MAXW * MAXH * 3 / 2 + 4096;
/// 성분 면 하나의 바이트 수
pub const PLANE_BYTES: usize = (MAXH + 32) * (MAXW + 32);
/// 면 메모리 전체 (성분 3 개)
pub const PLANES_BYTES: usize = 3 * PLANE_BYTES;

const ZZ: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// `[u][x] = 4096 * c(u) / 2 * cos((2x+1) u pi / 16)` (정수 표)
const COS: [[i16; 8]; 8] = [
    [1448, 1448, 1448, 1448, 1448, 1448, 1448, 1448],
    [2008, 1702, 1138, 399, -399, -1138, -1702, -2008],
    [1892, 784, -784, -1892, -1892, -784, 784, 1892],
    [1702, -399, -2008, -1138, 1138, 2008, 399, -1702],
    [1448, -1448, -1448, 1448, 1448, -1448, -1448, 1448],
    [1138, -2008, 399, 1702, -1702, -399, 2008, -1138],
    [784, -1892, 1892, -784, -784, 1892, -1892, 784],
    [399, -1138, 1702, -2008, 2008, -1702, 1138, -399],
];

#[derive(Clone)]
struct Huff {
    bits: [u8; 17],
    val: [u8; 256],
    maxcode: [i32; 18],
    mincode: [i32; 17],
    valptr: [i32; 17],
    fast: [u16; 512],
    ok: bool,
}

impl Huff {
    const fn zero() -> Self {
        Self { bits: [0; 17], val: [0; 256], maxcode: [0; 18], mincode: [0; 17], valptr: [0; 17], fast: [0; 512], ok: false }
    }

    fn build(&mut self) {
        let (mut code, mut k) = (0i32, 0usize);
        self.fast = [0; 512];
        for l in 1..=16usize {
            self.valptr[l] = k as i32;
            self.mincode[l] = code;
            for _ in 0..self.bits[l] {
                if l <= 9 {
                    let base = (code << (9 - l)) as usize;
                    let n = 1usize << (9 - l);
                    let mut j = 0;
                    while j < n && base + j < 512 {
                        self.fast[base + j] = (l as u16) << 8 | u16::from(self.val[k]);
                        j += 1;
                    }
                }
                code += 1;
                k += 1;
            }
            self.maxcode[l] = if self.bits[l] != 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        self.ok = true;
    }
}

/// 표준 표 (ITU T.81 부록 K): DC 휘도·색, AC 휘도·색
fn huff_std(hdc: &mut [Huff; 4], hac: &mut [Huff; 4]) {
    const DCL: [u8; 17] = [0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    const DCV: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const DCC: [u8; 17] = [0, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    const ACL: [u8; 17] = [0, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
    const ACC: [u8; 17] = [0, 0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
    const ACV: [u8; 162] = [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3,
        0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ];
    const ACVC: [u8; 162] = [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18,
        0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9,
        0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ];
    let set = |h: &mut Huff, bits: &[u8; 17], val: &[u8]| {
        *h = Huff::zero();
        h.bits = *bits;
        h.val[..val.len()].copy_from_slice(val);
        h.build();
    };
    set(&mut hdc[0], &DCL, &DCV);
    set(&mut hdc[1], &DCC, &DCV);
    set(&mut hac[0], &ACL, &ACV);
    set(&mut hac[1], &ACC, &ACVC);
}

/// 비트 읽개 (`Br`)
struct Br<'a> {
    d: &'a [u8],
    p: usize,
    end: usize,
    buf: u32,
    cnt: i32,
    mk: bool,
}

impl Br<'_> {
    fn fill(&mut self) {
        while self.cnt <= 24 {
            let mut c = 0u32;
            if self.p < self.end && !self.mk {
                c = u32::from(self.d[self.p]);
                self.p += 1;
                if c == 0xFF {
                    if self.p < self.end {
                        if self.d[self.p] == 0 {
                            self.p += 1;
                        } else {
                            self.mk = true;
                            self.p -= 1;
                            c = 0;
                        }
                    } else {
                        c = 0;
                    }
                }
            }
            self.buf |= c << (24 - self.cnt);
            self.cnt += 8;
        }
    }

    /// 허프만 부호 하나 (실패 -1)
    fn hdec(&mut self, h: &Huff) -> i32 {
        self.fill();
        let f = h.fast[(self.buf >> 23) as usize];
        if f != 0 {
            let l = u32::from(f >> 8);
            self.buf <<= l;
            self.cnt -= l as i32;
            return i32::from(f & 255);
        }
        for l in 10..=16usize {
            let code = (self.buf >> (32 - l)) as i32;
            if h.maxcode[l] >= 0 && code <= h.maxcode[l] && code >= h.mincode[l] {
                let s = i32::from(h.val[(h.valptr[l] + code - h.mincode[l]) as usize]);
                self.buf <<= l;
                self.cnt -= l as i32;
                return s;
            }
        }
        -1
    }

    fn rcv(&mut self, n: i32) -> i32 {
        if n == 0 {
            return 0;
        }
        self.fill();
        let v = (self.buf >> (32 - n)) as i32;
        self.buf <<= n;
        self.cnt -= n;
        v
    }
}

fn ext(v: i32, n: i32) -> i32 {
    if v < (1 << (n - 1)) { v - (1 << n) + 1 } else { v }
}

/// 블록 하나의 허프만 해독 (역양자화까지). 실패 `false`
fn blk(b: &mut Br<'_>, dc: &Huff, ac: &Huff, q: &[u16; 64], pred: &mut i32, o: &mut [i32; 64]) -> bool {
    let t = b.hdec(dc);
    if !(0..=11).contains(&t) {
        return false;
    }
    let diff = if t != 0 {
        let v = b.rcv(t);
        ext(v, t)
    } else {
        0
    };
    *pred = pred.wrapping_add(diff);
    o[0] = pred.wrapping_mul(i32::from(q[0]));
    let mut k = 1usize;
    while k < 64 {
        let rs = b.hdec(ac);
        if rs < 0 {
            return false;
        }
        let (r, s) = (rs >> 4, rs & 15);
        if s == 0 {
            if r == 15 {
                k += 16;
                continue;
            }
            break;
        }
        k += r as usize;
        if k > 63 {
            return false;
        }
        let v = b.rcv(s);
        o[usize::from(ZZ[k])] = ext(v, s).wrapping_mul(i32::from(q[k]));
        k += 1;
    }
    true
}

fn clamp(v: i32) -> u8 {
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

fn idct(inp: &[i32; 64], dst: &mut [u8], stride: usize) {
    let ac = inp[1..].iter().any(|&v| v != 0);
    if !ac {
        let v = clamp((inp[0].wrapping_mul(1448) >> 12).wrapping_mul(1448).wrapping_shr(12).wrapping_add(128));
        for y in 0..8 {
            dst[y * stride..y * stride + 8].fill(v);
        }
        return;
    }
    let mut tmp = [0i32; 64];
    for x in 0..8 {
        for y in 0..8 {
            let mut s = 0i64;
            for v in 0..8 {
                s += i64::from(COS[v][y]) * i64::from(inp[v * 8 + x]);
            }
            tmp[y * 8 + x] = (s >> 12) as i32;
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            let mut s = 0i64;
            for u in 0..8 {
                s += i64::from(COS[u][x]) * i64::from(tmp[y * 8 + u]);
            }
            dst[y * stride + x] = clamp(((s >> 12) as i32).wrapping_add(128));
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Comp {
    id: i32,
    h: i32,
    v: i32,
    tq: i32,
    td: i32,
    ta: i32,
    pw: i32,
    ph: i32,
    pred: i32,
}

fn ly(i: i32) -> u8 {
    (16 + (i * 219 + 127) / 255) as u8
}

fn lc(i: i32) -> u8 {
    (16 + (i * 224 + 127) / 255) as u8
}

/// JPEG `d` 를 I420 로 `out` 에 푼다 (`cap` = 쓸 수 있는 바이트). `planes` 는 [`PLANES_BYTES`] 이상의 면 메모리(호출 사이에 지우지 않음).
/// 돌려줌: `Ok((폭, 높이))`, 오류는 `Err(-1 깨짐 / -2 지원 안 함(프로그레시브 등) / -3 크기 초과)` (9.0.23 `jpg_decode`)
pub fn decode(planes: &mut [u8], d: &[u8], out: &mut [u8], cap: u32) -> Result<(i32, i32), i32> {
    let n = d.len();
    if n < 4 || d[0] != 0xFF || d[1] != 0xD8 {
        return Err(-1);
    }
    let g = |i: usize| -> u8 { d.get(i).copied().unwrap_or(0) };
    let mut hdc = [Huff::zero(), Huff::zero(), Huff::zero(), Huff::zero()];
    let mut hac = [Huff::zero(), Huff::zero(), Huff::zero(), Huff::zero()];
    let mut qt = [[0u16; 64]; 4];
    let mut c = [Comp::default(); 3];
    let (mut nc, mut w, mut h, mut ri, mut hmax, mut vmax) = (0usize, 0i32, 0i32, 0i32, 1i32, 1i32);
    let mut p = 2usize;
    let mut gotsof = false;
    while p + 4 <= n {
        if d[p] != 0xFF {
            p += 1;
            continue;
        }
        let m = d[p + 1];
        if m == 0xFF {
            p += 1;
            continue;
        }
        if m == 0 || (0xD0..=0xD8).contains(&m) || m == 0x01 {
            p += 2;
            continue;
        }
        if m == 0xD9 {
            break;
        }
        let len = usize::from(d[p + 2]) << 8 | usize::from(d[p + 3]);
        if len < 2 || p + 2 + len > n {
            return Err(-1);
        }
        let s0 = p + 4; // 구간 내용 시작
        let mut sl = len - 2;
        if m == 0xDB {
            let mut s = s0;
            while sl >= 65 {
                let (pq, tq) = (d[s] >> 4, usize::from(d[s] & 15));
                let need = 1 + if pq != 0 { 128 } else { 64 };
                if tq > 3 || sl < need {
                    return Err(-1);
                }
                for i in 0..64 {
                    qt[tq][i] = if pq != 0 { u16::from(d[s + 1 + 2 * i]) << 8 | u16::from(d[s + 2 + 2 * i]) } else { u16::from(d[s + 1 + i]) };
                }
                s += need;
                sl -= need;
            }
        } else if m == 0xC4 {
            let mut s = s0;
            while sl >= 17 {
                let (tc, th) = (d[s] >> 4, usize::from(d[s] & 15));
                if th > 1 || tc > 1 {
                    return Err(-1);
                }
                let hf = if tc != 0 { &mut hac[th] } else { &mut hdc[th] };
                *hf = Huff::zero();
                let mut tot = 0usize;
                for i in 1..=16 {
                    hf.bits[i] = d[s + i];
                    tot += usize::from(d[s + i]);
                }
                if tot > 256 || sl < 17 + tot {
                    return Err(-1);
                }
                hf.val[..tot].copy_from_slice(&d[s + 17..s + 17 + tot]);
                hf.build();
                s += 17 + tot;
                sl -= 17 + tot;
            }
        } else if m == 0xC0 || m == 0xC1 {
            if sl < 6 || d[s0] != 8 {
                return Err(-2);
            }
            h = i32::from(d[s0 + 1]) << 8 | i32::from(d[s0 + 2]);
            w = i32::from(d[s0 + 3]) << 8 | i32::from(d[s0 + 4]);
            nc = usize::from(d[s0 + 5]);
            if nc != 1 && nc != 3 {
                return Err(-2);
            }
            if sl < 6 + 3 * nc {
                return Err(-1);
            }
            if w < 1 || h < 1 {
                return Err(-1);
            }
            if w > MAXW as i32 || h > MAXH as i32 {
                return Err(-3);
            }
            for i in 0..nc {
                let b = s0 + 6 + 3 * i;
                c[i].id = i32::from(d[b]);
                c[i].h = i32::from(d[b + 1] >> 4);
                c[i].v = i32::from(d[b + 1] & 15);
                c[i].tq = i32::from(d[b + 2]);
                if c[i].h < 1 || c[i].h > 2 || c[i].v < 1 || c[i].v > 2 || c[i].tq > 3 {
                    return Err(-2);
                }
                hmax = hmax.max(c[i].h);
                vmax = vmax.max(c[i].v);
            }
            if nc == 3 && (c[1].h != c[2].h || c[1].v != c[2].v || c[0].h != hmax || c[0].v != vmax || hmax % c[1].h != 0 || vmax % c[1].v != 0) {
                return Err(-2);
            }
            gotsof = true;
        } else if (0xC2..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            return Err(-2); // 프로그레시브·산술 부호 등
        } else if m == 0xDD {
            if sl >= 2 {
                ri = i32::from(d[s0]) << 8 | i32::from(d[s0 + 1]);
            }
        } else if m == 0xDA {
            if !gotsof || sl < 1 || usize::from(d[s0]) != nc {
                return Err(-2);
            }
            for i in 0..nc {
                let (id, t) = (i32::from(g(s0 + 1 + 2 * i)), g(s0 + 2 + 2 * i));
                let Some(k) = (0..nc).find(|&k| c[k].id == id) else { return Err(-1) };
                c[k].td = i32::from(t >> 4);
                c[k].ta = i32::from(t & 15);
                if c[k].td > 1 || c[k].ta > 1 {
                    return Err(-1);
                }
            }
            if !hdc[0].ok && !hdc[1].ok && !hac[0].ok && !hac[1].ok {
                huff_std(&mut hdc, &mut hac);
            } else if !hdc[0].ok || !hdc[1].ok || !hac[0].ok || !hac[1].ok {
                // 부분만 있으면 없는 것만 표준으로
                let sv = [hdc[0].clone(), hdc[1].clone(), hac[0].clone(), hac[1].clone()];
                huff_std(&mut hdc, &mut hac);
                let [s0_, s1_, s2_, s3_] = sv;
                if s0_.ok {
                    hdc[0] = s0_;
                }
                if s1_.ok {
                    hdc[1] = s1_;
                }
                if s2_.ok {
                    hac[0] = s2_;
                }
                if s3_.ok {
                    hac[1] = s3_;
                }
            }
            let sp = p + 2 + len;
            let mx = (w + 8 * hmax - 1) / (8 * hmax);
            let my = (h + 8 * vmax - 1) / (8 * vmax);
            for i in 0..nc {
                c[i].pw = mx * 8 * c[i].h;
                c[i].ph = my * 8 * c[i].v;
                c[i].pred = 0;
                if c[i].pw > MAXW as i32 + 32 || c[i].ph > MAXH as i32 + 32 {
                    return Err(-3);
                }
            }
            let mut br = Br { d, p: sp, end: n, buf: 0, cnt: 0, mk: false };
            let mut cntmcu = 0;
            'scan: for my_ in 0..my {
                for mx_ in 0..mx {
                    if ri != 0 && cntmcu == ri {
                        // 재시작 표시
                        cntmcu = 0;
                        br.buf = 0;
                        br.cnt = 0;
                        while br.p + 1 < br.end && !(d[br.p] == 0xFF && (0xD0..=0xD7).contains(&d[br.p + 1])) {
                            br.p += 1;
                        }
                        if br.p + 1 < br.end {
                            br.p += 2;
                        }
                        br.mk = false;
                        for cc in c.iter_mut().take(nc) {
                            cc.pred = 0;
                        }
                    }
                    for i in 0..nc {
                        for by in 0..c[i].v {
                            for bx in 0..c[i].h {
                                let mut co = [0i32; 64];
                                let (td, ta, tq) = (c[i].td as usize, c[i].ta as usize, c[i].tq as usize);
                                let mut pred = c[i].pred;
                                let okb = blk(&mut br, &hdc[td], &hac[ta], &qt[tq], &mut pred, &mut co);
                                c[i].pred = pred;
                                if !okb {
                                    break 'scan;
                                }
                                let pw = c[i].pw as usize;
                                let row = (my_ * c[i].v * 8 + by * 8) as usize;
                                let col = (mx_ * c[i].h * 8 + bx * 8) as usize;
                                let base = i * PLANE_BYTES + row * pw + col;
                                idct(&co, &mut planes[base..], pw);
                            }
                        }
                    }
                    cntmcu += 1;
                }
            }
            // done:
            let mw = (w + 1) & !1;
            let mh = (h + 1) & !1;
            if (mw * mh * 3 / 2) as u32 > cap {
                return Err(-3);
            }
            let (mwu, mhu) = (mw as usize, mh as usize);
            let uo = mwu * mhu;
            let vo = uo + (mwu / 2) * (mhu / 2);
            let pw0 = c[0].pw as usize;
            for y in 0..mhu {
                let sy = if (y as i32) < h { y } else { (h - 1) as usize };
                let r = &planes[sy * pw0..];
                let o = &mut out[y * mwu..y * mwu + mwu];
                for x in 0..mwu {
                    o[x] = ly(i32::from(r[if (x as i32) < w { x } else { (w - 1) as usize }]));
                }
            }
            for y in 0..mhu / 2 {
                for x in 0..mwu / 2 {
                    let (mut uu, mut vv) = (128, 128);
                    if nc == 3 {
                        let rx = hmax / c[1].h;
                        let ry = vmax / c[1].v;
                        let (mut su, mut sv, mut cnt) = (0i32, 0i32, 0i32);
                        for dy in 0..(if ry == 1 { 2 } else { 1 }) {
                            for dx in 0..(if rx == 1 { 2 } else { 1 }) {
                                let mut sx = if rx == 1 { 2 * x as i32 + dx } else { x as i32 };
                                let mut sy = if ry == 1 { 2 * y as i32 + dy } else { y as i32 };
                                let lx = if rx == 1 { w - 1 } else { (w - 1) / 2 };
                                let ly_ = if ry == 1 { h - 1 } else { (h - 1) / 2 };
                                if sx > lx {
                                    sx = lx;
                                }
                                if sy > ly_ {
                                    sy = ly_;
                                }
                                su += i32::from(planes[PLANE_BYTES + (sy * c[1].pw + sx) as usize]);
                                sv += i32::from(planes[2 * PLANE_BYTES + (sy * c[2].pw + sx) as usize]);
                                cnt += 1;
                            }
                        }
                        uu = su / cnt;
                        vv = sv / cnt;
                    }
                    out[uo + y * (mwu / 2) + x] = lc(uu);
                    out[vo + y * (mwu / 2) + x] = lc(vv);
                }
            }
            return Ok((w, h));
        }
        p += 2 + len;
    }
    Err(-1)
}


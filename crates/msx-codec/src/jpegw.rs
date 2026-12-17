// made in Kim.T.W. 수정일 : 2026-11-28
//! 영상 녹화(MJPEG AVI)용 작은 JPEG 부호기 — 9.0.23 `kernel/jpegw.c` 이식 (기본 순차, 4:4:4, 표준 허프만 표, 정수 DCT, 부동소수 없음).
//! 출력 바이트가 9.0.23 과 같다 (`tools/capture_ref` 기준 도구로 비교).

const DCT_T: [[i16; 8]; 8] = [
    [2896, 2896, 2896, 2896, 2896, 2896, 2896, 2896],
    [4017, 3406, 2276, 799, -799, -2276, -3406, -4017],
    [3784, 1567, -1567, -3784, -3784, -1567, 1567, 3784],
    [3406, -799, -4017, -2276, 2276, 4017, 799, -3406],
    [2896, -2896, -2896, 2896, 2896, -2896, -2896, 2896],
    [2276, -4017, 799, 3406, -3406, -799, 4017, -2276],
    [1567, -3784, 3784, -1567, -1567, 3784, -3784, 1567],
    [799, -2276, 3406, -4017, 4017, -3406, 2276, -799],
];
const ZZ: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60,
    61, 54, 47, 55, 62, 63,
];
const Q_LUM: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120,
    101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const Q_CHR: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99,
];
const DC_L_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_C_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_L_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_C_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_L_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82,
    0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63,
    0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6,
    0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6,
    0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];
const AC_C_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a,
    0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a,
    0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4,
    0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5,
    0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

struct Huff {
    code: [u16; 256],
    len: [u8; 256],
}

impl Huff {
    fn build(bits: &[u8; 16], vals: &[u8]) -> Self {
        let mut h = Huff { code: [0; 256], len: [0; 256] };
        let (mut k, mut code) = (0usize, 0u16);
        for l in 1..=16usize {
            for _ in 0..bits[l - 1] {
                h.code[usize::from(vals[k])] = code;
                code = code.wrapping_add(1);
                h.len[usize::from(vals[k])] = l as u8;
                k += 1;
            }
            code = code.wrapping_shl(1);
        }
        h
    }
}

struct Jw<'a> {
    o: &'a mut [u8],
    n: usize,
    err: bool,
    acc: u32,
    nb: u32,
}

impl Jw<'_> {
    fn put8(&mut self, v: u32) {
        if self.n < self.o.len() {
            self.o[self.n] = v as u8;
            self.n += 1;
        } else {
            self.err = true;
        }
    }
    fn putbits(&mut self, v: u32, n: u32) {
        self.acc = (self.acc << n) | (v & ((1u32 << n) - 1));
        self.nb += n;
        while self.nb >= 8 {
            let b = (self.acc >> (self.nb - 8)) & 255;
            self.put8(b);
            if b == 0xFF {
                self.put8(0);
            }
            self.nb -= 8;
        }
    }
    fn marker(&mut self, m: u32, len: u32) {
        self.put8(0xFF);
        self.put8(m);
        self.put8(len >> 8);
        self.put8(len & 255);
    }
}

fn nbits(v: i32) -> u32 {
    let mut v = v.unsigned_abs();
    let mut n = 0;
    while v != 0 {
        n += 1;
        v >>= 1;
    }
    n
}

fn put_val(w: &mut Jw<'_>, v: i32, n: u32) {
    if n != 0 {
        w.putbits((if v < 0 { v - 1 } else { v }) as u32, n);
    }
}

fn block(w: &mut Jw<'_>, px: &[i16; 64], qt: &[u16; 64], dc_prev: &mut i32, hd: &Huff, ha: &Huff) {
    let mut tmp = [0i32; 64];
    for y in 0..8 {
        for u in 0..8 {
            let mut s = 0i32;
            for x in 0..8 {
                s += i32::from(px[y * 8 + x]) * i32::from(DCT_T[u][x]);
            }
            tmp[y * 8 + u] = s >> 6;
        }
    }
    let mut q = [0i32; 64];
    for u in 0..8 {
        for v in 0..8 {
            let mut s = 0i64;
            for y in 0..8 {
                s += i64::from(tmp[y * 8 + u]) * i64::from(DCT_T[v][y]);
            }
            let c = (s >> 13) as i32;
            let d = i32::from(qt[v * 8 + u]) * 128;
            q[v * 8 + u] = if c >= 0 { (c + d / 2) / d } else { -((-c + d / 2) / d) };
        }
    }
    let dc = q[0];
    let diff = dc - *dc_prev;
    *dc_prev = dc;
    let nb = nbits(diff) as usize;
    w.putbits(u32::from(hd.code[nb]), u32::from(hd.len[nb]));
    put_val(w, diff, nb as u32);
    let mut run = 0u32;
    for k in 1..64 {
        let v = q[usize::from(ZZ[k])];
        if v == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            w.putbits(u32::from(ha.code[0xF0]), u32::from(ha.len[0xF0]));
            run -= 16;
        }
        let n = nbits(v);
        let sym = ((run << 4) | n) as usize;
        w.putbits(u32::from(ha.code[sym]), u32::from(ha.len[sym]));
        put_val(w, v, n);
        run = 0;
    }
    if run != 0 {
        w.putbits(u32::from(ha.code[0]), u32::from(ha.len[0]));
    }
}

/// 9.0.23 `jpeg_encode_rgb`: `rgb` = R,G,B 바이트(한 줄 `stride` 바이트) `w x h` 를 `out` 에. 돌려줌 = JPEG 바이트 수, 0 = `out` 이 모자람
pub fn encode_rgb(rgb: &[u8], w: usize, h: usize, stride: usize, quality: i32, out: &mut [u8]) -> usize {
    if w == 0 || h == 0 || rgb.len() < (h - 1) * stride + w * 3 {
        return 0;
    }
    let h_dc = [Huff::build(&DC_L_BITS, &DC_VALS), Huff::build(&DC_C_BITS, &DC_VALS)];
    let h_ac = [Huff::build(&AC_L_BITS, &AC_L_VALS), Huff::build(&AC_C_BITS, &AC_C_VALS)];
    let quality = quality.clamp(1, 100);
    let sc = if quality < 50 { 5000 / quality } else { 200 - quality * 2 };
    let mut qt = [[0u16; 64]; 2];
    for i in 0..64 {
        let a = (i32::from(Q_LUM[i]) * sc + 50) / 100;
        let b = (i32::from(Q_CHR[i]) * sc + 50) / 100;
        qt[0][i] = a.clamp(1, 255) as u16;
        qt[1][i] = b.clamp(1, 255) as u16;
    }
    let mut o = Jw { o: out, n: 0, err: false, acc: 0, nb: 0 };
    o.put8(0xFF);
    o.put8(0xD8);
    for (t, q) in qt.iter().enumerate() {
        o.marker(0xDB, 67);
        o.put8(t as u32);
        for &z in &ZZ {
            o.put8(u32::from(q[usize::from(z)]));
        }
    }
    o.marker(0xC0, 17);
    o.put8(8);
    o.put8((h >> 8) as u32);
    o.put8((h & 255) as u32);
    o.put8((w >> 8) as u32);
    o.put8((w & 255) as u32);
    o.put8(3);
    for c in 0..3u32 {
        o.put8(c + 1);
        o.put8(0x11);
        o.put8(u32::from(c != 0));
    }
    let tabs: [(&[u8; 16], &[u8], u32); 4] = [(&DC_L_BITS, &DC_VALS, 0x00), (&AC_L_BITS, &AC_L_VALS, 0x10), (&DC_C_BITS, &DC_VALS, 0x01), (&AC_C_BITS, &AC_C_VALS, 0x11)];
    for (bits, vals, cls) in tabs {
        let n: usize = bits.iter().map(|&b| usize::from(b)).sum();
        o.marker(0xC4, (2 + 1 + 16 + n) as u32);
        o.put8(cls);
        for &b in bits {
            o.put8(u32::from(b));
        }
        for &v in &vals[..n] {
            o.put8(u32::from(v));
        }
    }
    o.marker(0xDA, 12);
    o.put8(3);
    for c in 0..3u32 {
        o.put8(c + 1);
        o.put8(if c != 0 { 0x11 } else { 0x00 });
    }
    o.put8(0);
    o.put8(63);
    o.put8(0);
    let mut dcp = [0i32; 3];
    let (mut yb, mut cb, mut cr) = ([0i16; 64], [0i16; 64], [0i16; 64]);
    let mut by = 0;
    while by < h {
        let mut bx = 0;
        while bx < w {
            for y in 0..8 {
                for x in 0..8 {
                    let sx = if bx + x < w { bx + x } else { w - 1 };
                    let sy = if by + y < h { by + y } else { h - 1 };
                    let p = &rgb[sy * stride + sx * 3..sy * stride + sx * 3 + 3];
                    let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
                    yb[y * 8 + x] = (((77 * r + 150 * g + 29 * b) >> 8) - 128) as i16;
                    cb[y * 8 + x] = ((-43 * r - 85 * g + 128 * b) >> 8) as i16;
                    cr[y * 8 + x] = ((128 * r - 107 * g - 21 * b) >> 8) as i16;
                }
            }
            block(&mut o, &yb, &qt[0], &mut dcp[0], &h_dc[0], &h_ac[0]);
            block(&mut o, &cb, &qt[1], &mut dcp[1], &h_dc[1], &h_ac[1]);
            block(&mut o, &cr, &qt[1], &mut dcp[2], &h_dc[1], &h_ac[1]);
            if o.err {
                return 0;
            }
            bx += 8;
        }
        by += 8;
    }
    if o.nb != 0 {
        let k = 8 - o.nb;
        o.putbits(0x7F, k);
    }
    o.put8(0xFF);
    o.put8(0xD9);
    if o.err { 0 } else { o.n }
}


// made in Kim.T.W. 수정일 : 2026-12-23
//! 점 만들기: 주파수 되돌림, 움직임 옮기기(반 점·4분의 1 점·전체 움직임), 둘레 채우기.
//! xvidcore 1.3.7 `dct/idct.c`·`image/interpolate8x8.c`·`image/qpel.c`·`image/image.c`·`motion/gmc.c`(GPL-2.0 이상)를 옮김 — 결과가 원본과 점 하나까지 같아야 한다.

/// 그림 둘레 (밝기 점)
pub(super) const EDGE: usize = 64;

/// 그림 한 장의 자리: 밝기·색 두 면이 둘레와 함께 이어져 있음
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Layout {
    /// 밝기 한 줄 (색은 반)
    pub stride: usize,
    /// 그림 (0, 0) 점의 자리: 밝기, 색 둘
    pub org: [usize; 3],
    /// 한 장의 바이트 수
    pub bytes: usize,
}

impl Layout {
    pub fn new(mbw: usize, mbh: usize) -> Self {
        let (ew, eh) = (mbw * 16 + 2 * EDGE, mbh * 16 + 2 * EDGE);
        let (y, c) = (ew * eh, ew * eh / 4);
        let co = EDGE / 2 * (ew / 2) + EDGE / 2;
        Self { stride: ew, org: [EDGE * ew + EDGE, y + co, y + c + co], bytes: y + 2 * c }
    }
}

const TAB04: [i32; 7] = [22725, 21407, 19266, 16384, 12873, 8867, 4520];
const TAB17: [i32; 7] = [31521, 29692, 26722, 22725, 17855, 12299, 6270];
const TAB26: [i32; 7] = [29692, 27969, 25172, 21407, 16819, 11585, 5906];
const TAB35: [i32; 7] = [26722, 25172, 22654, 19266, 15137, 10426, 5315];

#[inline(always)]
fn idct_row(r: &mut [i16; 8], t: &[i32; 7], rnd: i32) {
    let v = r.map(i32::from);
    if v[1] | v[2] | v[3] | v[4] | v[5] | v[6] | v[7] == 0 {
        *r = [((t[3] * v[0] + rnd) >> 11) as i16; 8];
        return;
    }
    let [c1, c2, c3, c4, c5, c6, c7] = *t;
    let k = c4 * v[0] + rnd;
    let a0 = k + c2 * v[2] + c4 * v[4] + c6 * v[6];
    let a1 = k + c6 * v[2] - c4 * v[4] - c2 * v[6];
    let a2 = k - c6 * v[2] - c4 * v[4] + c2 * v[6];
    let a3 = k - c2 * v[2] + c4 * v[4] - c6 * v[6];
    let b0 = c1 * v[1] + c3 * v[3] + c5 * v[5] + c7 * v[7];
    let b1 = c3 * v[1] - c7 * v[3] - c1 * v[5] - c5 * v[7];
    let b2 = c5 * v[1] - c1 * v[3] + c7 * v[5] + c3 * v[7];
    let b3 = c7 * v[1] - c5 * v[3] + c3 * v[5] - c1 * v[7];
    *r = [a0 + b0, a1 + b1, a2 + b2, a3 + b3, a3 - b3, a2 - b2, a1 - b1, a0 - b0].map(|x| (x >> 11) as i16);
}

/// 주파수 되돌림 (`idct_int32`)
pub(super) fn idct(b: &mut [i16; 64]) {
    const T: [(&[i32; 7], i32); 8] = [(&TAB04, 65536), (&TAB17, 3597), (&TAB26, 2260), (&TAB35, 1203), (&TAB04, 0), (&TAB35, 120), (&TAB26, 512), (&TAB17, 512)];
    let (rows, _) = b.as_chunks_mut::<8>();
    for (r, (t, rnd)) in rows.iter_mut().zip(T) {
        idct_row(r, t, rnd);
    }
    let mul = |c: i32, x: i32| (c * x) >> 16;
    const TAN1: i32 = 0x32EC;
    const TAN2: i32 = 0x6A0A;
    const TAN3: i32 = 0xAB0E;
    const SQRT2: i32 = 0x5A82;
    let mut v = [[0i32; 8]; 8];
    for (d, s) in v.iter_mut().zip(rows.iter()) {
        *d = s.map(i32::from);
    }
    for i in 0..8 {
        let m0 = mul(TAN1, v[7][i]) + v[1][i];
        let m1 = mul(TAN1, v[1][i]) - v[7][i];
        let m2 = mul(TAN3, v[5][i]) + v[3][i];
        let m3 = mul(TAN3, v[3][i]) - v[5][i];
        let (o7, o4) = (m0 + m2, m1 - m3);
        let (m0, m1) = (m0 - m2, m1 + m3);
        let o6 = 2 * mul(SQRT2, m0 + m1);
        let o5 = 2 * mul(SQRT2, m0 - m1);
        let e3 = mul(TAN2, v[6][i]) + v[2][i];
        let e2 = mul(TAN2, v[2][i]) - v[6][i];
        let (e0, e1) = (v[0][i] + v[4][i], v[0][i] - v[4][i]);
        let (a, d) = (e0 + e3, e0 - e3);
        let (c, f) = (e1 + e2, e1 - e2);
        rows[0][i] = ((a + o7) >> 6) as i16;
        rows[7][i] = ((a - o7) >> 6) as i16;
        rows[3][i] = ((d + o4) >> 6) as i16;
        rows[4][i] = ((d - o4) >> 6) as i16;
        rows[1][i] = ((c + o6) >> 6) as i16;
        rows[6][i] = ((c - o6) >> 6) as i16;
        rows[2][i] = ((f + o5) >> 6) as i16;
        rows[5][i] = ((f - o5) >> 6) as i16;
    }
}

/// 8×8 칸을 그대로 씀
pub(super) fn put(dst: &mut [u8], at: usize, stride: usize, b: &[i16; 64]) {
    let Some(d) = dst.get_mut(at..at + 7 * stride + 8) else { return };
    for (r, s) in d.chunks_mut(stride).zip(b.as_chunks::<8>().0) {
        if let Some(r) = r.first_chunk_mut::<8>() {
            *r = s.map(|v| v.clamp(0, 255) as u8);
        }
    }
}

/// 8×8 칸을 더함
pub(super) fn add(dst: &mut [u8], at: usize, stride: usize, b: &[i16; 64]) {
    let Some(d) = dst.get_mut(at..at + 7 * stride + 8) else { return };
    for (r, s) in d.chunks_mut(stride).zip(b.as_chunks::<8>().0) {
        if let Some(r) = r.first_chunk_mut::<8>() {
            for (p, &v) in r.iter_mut().zip(s) {
                *p = i16::from(*p).saturating_add(v).clamp(0, 255) as u8;
            }
        }
    }
}

#[inline(always)]
fn store<const N: usize, const ADD: bool>(d: &mut [u8; N], v: &[u8; N]) {
    if ADD {
        for i in 0..N {
            d[i] = ((u16::from(d[i]) + u16::from(v[i]) + 1) >> 1) as u8;
        }
    } else {
        *d = *v;
    }
}

/// 옮겨 올 자리와 놓을 자리를 떼어 냄 (`rows` 줄에 `N` + 1 점, 한 줄 더). 그림 자리를 벗어나면 `None`
#[inline(always)]
fn windows<'d, 's, const N: usize>(dst: &'d mut [u8], at: usize, src: &'s [u8], from: isize, stride: usize, rows: usize) -> Option<(&'d mut [u8], &'s [u8])> {
    let from = usize::try_from(from).ok()?;
    Some((dst.get_mut(at..at + (rows - 1) * stride + N)?, src.get(from..from + rows * stride + N + 1)?))
}

/// 반 점 움직임으로 `N`×`rows` 칸을 옮김. `half` = 비트 0 가로·비트 1 세로 반 점, `ADD` = 있던 것과 평균 (`interpolate8x8_*`)
#[allow(clippy::too_many_arguments)]
pub(super) fn half_pel<const N: usize, const ADD: bool>(dst: &mut [u8], at: usize, src: &[u8], from: isize, stride: usize, rows: usize, half: u32, rnd: u16) {
    let Some((d, s)) = windows::<N>(dst, at, src, from, stride, rows) else { return };
    let row = |o: usize| s.get(o..).and_then(|r| r.first_chunk::<N>());
    for (j, dr) in d.chunks_mut(stride).enumerate() {
        let o = j * stride;
        let (Some(dr), Some(a), Some(b), Some(c), Some(e)) = (dr.first_chunk_mut::<N>(), row(o), row(o + 1), row(o + stride), row(o + stride + 1)) else { return };
        let mut v = [0u8; N];
        match half {
            0 => v = *a,
            1 => {
                for i in 0..N {
                    v[i] = ((u16::from(a[i]) + u16::from(b[i]) + 1 - rnd) >> 1) as u8;
                }
            }
            2 => {
                for i in 0..N {
                    v[i] = ((u16::from(a[i]) + u16::from(c[i]) + 1 - rnd) >> 1) as u8;
                }
            }
            _ => {
                for i in 0..N {
                    v[i] = ((u16::from(a[i]) + u16::from(b[i]) + u16::from(c[i]) + u16::from(e[i]) + 2 - rnd) >> 2) as u8;
                }
            }
        }
        store::<N, ADD>(dr, &v);
    }
}

/// 8 점 거르개 한 점 (가운데 두 점의 왼쪽이 `p[3]`)
#[inline(always)]
fn fir(p: [i16; 8], rnd: i16) -> i16 {
    ((20 * (p[3] + p[4]) - 6 * (p[2] + p[5]) + 3 * (p[1] + p[6]) - (p[0] + p[7]) + 16 - rnd) >> 5).clamp(0, 255)
}

/// 4분의 1 점 움직임 (`interpolate16x16_quarterpel`·`interpolate8x8_quarterpel` 과 그 평균판). `q` = 비트 0·1 가로, 2·3 세로
#[allow(clippy::too_many_arguments)]
pub(super) fn quarter_pel<const N: usize, const ADD: bool>(dst: &mut [u8], at: usize, src: &[u8], from: isize, stride: usize, q: u32, rnd: u16) {
    let Some((d, s)) = windows::<N>(dst, at, src, from, stride, N) else { return };
    let (hx, vy, r) = (q & 3, q >> 2, rnd as i16);
    // 가로 거르기 (세로도 할 때는 한 줄 더)
    let mut t = [[0u8; N]; 17];
    for (j, out) in t.iter_mut().enumerate().take(if vy != 0 { N + 1 } else { N }) {
        let Some(l) = s.get(j * stride..j * stride + N + 1) else { return };
        let Some(a) = l.first_chunk::<N>() else { return };
        if hx == 0 {
            *out = *a;
            continue;
        }
        // 칸 밖은 거울처럼 되풀이
        let mut e = [0i16; 24];
        for (d, &v) in e[3..].iter_mut().zip(l) {
            *d = i16::from(v);
        }
        for k in 0..3 {
            e[2 - k] = e[3 + k];
            e[N + 4 + k] = e[N + 3 - k];
        }
        let b = &l[1..];
        for i in 0..N {
            let c = fir([e[i], e[i + 1], e[i + 2], e[i + 3], e[i + 4], e[i + 5], e[i + 6], e[i + 7]], r);
            out[i] = match hx {
                1 => (c + i16::from(a[i]) + 1 - r) >> 1,
                2 => c,
                _ => (c + i16::from(b[i]) + 1 - r) >> 1,
            } as u8;
        }
    }
    for (j, dr) in d.chunks_mut(stride).enumerate().take(N) {
        let Some(dr) = dr.first_chunk_mut::<N>() else { return };
        if vy == 0 {
            store::<N, ADD>(dr, &t[j]);
            continue;
        }
        let at = |k: isize| {
            let n = N as isize;
            let k = if k < 0 { -1 - k } else if k > n { 2 * n + 1 - k } else { k };
            &t[k as usize]
        };
        let j = j as isize;
        let w = [at(j - 3), at(j - 2), at(j - 1), at(j), at(j + 1), at(j + 2), at(j + 3), at(j + 4)];
        let mut v = [0u8; N];
        for i in 0..N {
            let c = fir(w.map(|l| i16::from(l[i])), r);
            v[i] = match vy {
                1 => (c + i16::from(w[3][i]) + 1 - r) >> 1,
                2 => c,
                _ => (c + i16::from(w[4][i]) + 1 - r) >> 1,
            } as u8;
        }
        store::<N, ADD>(dr, &v);
    }
}

/// 그림 둘레를 가장자리 점으로 채움 (`image_setedges`). `w`·`h` = 채우기를 시작하는 그림 크기
pub(super) fn set_edges(f: &mut [u8], l: &Layout, w: usize, h: usize) {
    for (p, &org) in l.org.iter().enumerate() {
        let (st, e, w, h) = if p == 0 { (l.stride, EDGE, w, h) } else { (l.stride / 2, EDGE / 2, w / 2, h / 2) };
        if w == 0 || h == 0 {
            continue;
        }
        for y in 0..h {
            let o = org + y * st - e;
            let Some(r) = f.get_mut(o..o + st) else { return };
            let (a, b) = (r[e], r[e + w - 1]);
            r[..e].fill(a);
            // 오른쪽은 원본처럼 둘레 자리만 (그림이 16 의 배수가 아니면 사이는 그대로)
            r[st - e..].fill(b);
        }
        let top = org - e;
        for y in 1..=e {
            f.copy_within(top..top + e + w, top - y * st);
            f.copy_within(top + st - e..top + st, top - y * st + st - e);
        }
        let bot = org + (h - 1) * st - e;
        for y in 1..=e {
            let o = bot + y * st;
            f.copy_within(bot..bot + e + w, o);
            f.copy_within(bot + st - e..bot + st, o + st - e);
        }
    }
}

/// 전체 움직임 값 (`NEW_GMC_DATA`)
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Gmc {
    warp: bool,
    w: i32,
    h: i32,
    acc: i32,
    du: [i32; 2],
    dv: [i32; 2],
    uo: i32,
    vo: i32,
    uco: i32,
    vco: i32,
}

fn rdiv(a: i32, b: i32) -> i32 {
    (if a > 0 { a.wrapping_add(b >> 1) } else { a.wrapping_sub(b >> 1) }) / b
}

fn rshift(a: i32, b: i32) -> i32 {
    let half = 1 << (b - 1);
    if a > 0 { a.wrapping_add(half) >> b } else { a.wrapping_add(half - 1) >> b }
}

impl Gmc {
    /// 점들의 움직임에서 값을 만듦 (`generate_GMCparameters`)
    pub fn new(mut n: u32, acc: u32, p: &[(i32, i32); 4], width: i32, height: i32) -> Self {
        let acc = acc as i32;
        let mut g = Self { w: width << 4, h: height << 4, acc, ..Self::default() };
        if n < 2 || (p[2] == (0, 0) && p[1] == (0, 0)) {
            n = if n < 2 || p[1] == (0, 0) { u32::from(n >= 1 && p[0] != (0, 0)) } else { 2 };
        }
        if n <= 1 {
            if n == 1 {
                let half = |v: i32| (v >> 1) | (v & 1);
                (g.uo, g.vo) = (p[0].0 << acc, p[0].1 << acc);
                (g.uco, g.vco) = (half(p[0].0) << acc, half(p[0].1) << acc);
            }
            return g;
        }
        g.warp = true;
        let rho = 3 - acc;
        let bits = |v: i32| 32 - (v.max(1) - 1).leading_zeros() as i32;
        let mut alpha = bits(width);
        let ws = 1i32 << alpha;
        g.du[0] = (16 * ws).wrapping_add(rdiv((8 * ws).wrapping_mul(p[1].0), width));
        g.dv[0] = rdiv((8 * ws).wrapping_mul(p[1].1), width);
        if n == 2 {
            g.du[1] = -g.dv[0];
            g.dv[1] = g.du[0];
        } else {
            let beta = bits(height);
            let hs = 1i32 << beta;
            g.du[1] = rdiv((8 * hs).wrapping_mul(p[2].0), height);
            g.dv[1] = (16 * hs).wrapping_add(rdiv((8 * hs).wrapping_mul(p[2].1), height));
            if beta > alpha {
                g.du[0] <<= beta - alpha;
                g.dv[0] <<= beta - alpha;
                alpha = beta;
            } else {
                g.du[1] <<= alpha - beta;
                g.dv[1] <<= alpha - beta;
            }
        }
        let up = (16 - alpha - rho).max(0);
        for v in g.du.iter_mut().chain(&mut g.dv) {
            *v <<= up;
        }
        g.uo = (p[0].0 << (16 + acc)).wrapping_add(1 << 15);
        g.vo = (p[0].1 << (16 + acc)).wrapping_add(1 << 15);
        g.uco = ((p[0].0 - 1) << (17 + acc)).wrapping_add(1 << 17).wrapping_add(g.du[0]).wrapping_add(g.du[1]) >> 2;
        g.vco = ((p[0].1 - 1) << (17 + acc)).wrapping_add(1 << 17).wrapping_add(g.dv[0]).wrapping_add(g.dv[1]) >> 2;
        g
    }

    /// 네 점을 섞은 한 점
    #[inline(always)]
    fn blend(s: &[u8], o: isize, st: usize, ri: i32, rj: i32, round: i32) -> u8 {
        let at = |o: isize| usize::try_from(o).ok().and_then(|o| s.get(o)).map_or(0, |&v| i32::from(v));
        let a = (16 - ri) * at(o) + ri * at(o + 1);
        let b = (16 - ri) * at(o + st as isize) + ri * at(o + st as isize + 1);
        (((16 - rj) * a + rj * b + round) >> 8) as u8
    }

    /// `n`×`n` 칸 하나 (`Predict_*`): `chroma` = 색 면, `org` = 그림 (0, 0) 의 자리
    #[allow(clippy::too_many_arguments)]
    pub fn predict(&self, dst: &mut [u8], src: &[u8], org: usize, st: usize, x: i32, y: i32, chroma: bool, rnd: u16) {
        let (n, w, h, uo, vo) = if chroma { (8, self.w >> 1, self.h >> 1, self.uco, self.vco) } else { (16, self.w, self.h, self.uo, self.vo) };
        let rho = 3 - self.acc;
        let round = 128 - (i32::from(rnd) << (2 * rho));
        let at = org + (y * n) as usize * st + (x * n) as usize;
        let base = org as isize;
        if self.warp {
            let mut u0 = uo.wrapping_add((self.du[1].wrapping_mul(y)).wrapping_add(self.du[0].wrapping_mul(x)).wrapping_mul(n));
            let mut v0 = vo.wrapping_add((self.dv[1].wrapping_mul(y)).wrapping_add(self.dv[0].wrapping_mul(x)).wrapping_mul(n));
            for j in 0..n as usize {
                let (mut u, mut v) = (u0, v0);
                u0 = u0.wrapping_add(self.du[1]);
                v0 = v0.wrapping_add(self.dv[1]);
                let Some(row) = dst.get_mut(at + j * st..at + j * st + n as usize) else { return };
                for p in row {
                    let pick = |q: i32, lim: i32| {
                        let q = (q >> 16) << rho;
                        if q > 0 && q <= lim { (q >> 4, q & 15) } else { (if q > lim { lim >> 4 } else { 0 }, 0) }
                    };
                    let ((ox, ri), (oy, rj)) = (pick(u, w), pick(v, h));
                    u = u.wrapping_add(self.du[0]);
                    v = v.wrapping_add(self.dv[0]);
                    *p = Self::blend(src, base + oy as isize * st as isize + ox as isize, st, ri, rj, round);
                }
            }
            return;
        }
        let pick = |q: i32, lim: i32| {
            if q >= -(n << 4) && q <= lim { (q >> 4, q & 15) } else { (if q > lim { lim >> 4 } else { -n }, 0) }
        };
        let ((ox, ri), (oy, rj)) = (pick(uo + x * n * 16, w), pick(vo + y * n * 16, h));
        for j in 0..n as usize {
            let Some(row) = dst.get_mut(at + j * st..at + j * st + n as usize) else { return };
            let o = base + (oy as isize + j as isize) * st as isize + ox as isize;
            for (i, p) in row.iter_mut().enumerate() {
                *p = Self::blend(src, o + i as isize, st, ri, rj, round);
            }
        }
    }

    /// 이 칸의 평균 움직임 (`get_average_mv`)
    pub fn average_mv(&self, x: i32, y: i32, qpel: bool) -> (i32, i32) {
        let q = i32::from(qpel);
        if !self.warp {
            return (rshift(self.uo << q, 3), rshift(self.vo << q, 3));
        }
        let mut sum = [0i32; 2];
        for (s, (o, d)) in sum.iter_mut().zip([(self.uo, self.du), (self.vo, self.dv)]) {
            let mut o = o.wrapping_add((d[1].wrapping_mul(y)).wrapping_add(d[0].wrapping_mul(x)).wrapping_mul(16));
            for _ in 0..16 {
                let mut c = o;
                o = o.wrapping_add(d[1]);
                for _ in 0..16 {
                    *s = s.wrapping_add(c >> 16);
                    c = c.wrapping_add(d[0]);
                }
            }
        }
        let f = |s: i32, p: i32| rshift(s.wrapping_sub((256 * p + 120) << (5 + self.acc)), 8 + self.acc - q);
        (f(sum[0], x), f(sum[1], y))
    }
}

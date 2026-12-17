// made in Kim.T.W. 수정일 : 2026-11-28
//! 7z 묶음 (9.0.23 `arcx.c` 9.0.8 부분): 머리글 읽기와 저장·LZMA·LZMA2·BZip2 풀기. 암호·필터(BCJ 등)·여러 조각은 [`ZipError::Method`].
//! 해독기는 C 와 같은 식 — 사전(창)은 8 MiB 고리 버퍼 하나, 파일 하나가 필요하면 그 파일 끝까지만 풀고 멈춘다 (단단히 묶은 7z 도 앞 파일들만 거쳐 감).
//! 큰 표는 모두 [`super::Work`] 안 (스택에 안 둠). C 의 정적 표처럼 부름 사이에 지우지 않는다 (깨진 자료에서도 C 와 같은 값을 읽게).

use super::{crc32, unix_to_dos, Ent, Tab, ARC_MAX};
use crate::zipx::ZipError;

pub(super) const WBITS: u32 = 23;
pub(super) const WIN: usize = 1 << WBITS;
const WMASK: u32 = (1 << WBITS) - 1;
pub(super) const HDR: usize = 256 << 10;
pub(super) const MAXF: usize = 512;
pub(super) const MAXS: usize = 1024;
pub(super) const MAXN: usize = 4096;
pub(super) const TT: usize = 900_000;
pub(super) const BZSEL: usize = 18002;

// 확률 칸 자리 (C `sz_pr` 의 순서)
const P_MATCH: usize = 0;
const P_REP: usize = P_MATCH + (12 << 4);
const P_G0: usize = P_REP + 12;
const P_G1: usize = P_G0 + 12;
const P_G2: usize = P_G1 + 12;
const P_R0L: usize = P_G2 + 12;
const P_SLOT: usize = P_R0L + (12 << 4);
const P_SPEC: usize = P_SLOT + 4 * 64;
const P_ALIGN: usize = P_SPEC + 114;
const LEN_N: usize = 2 + 16 * 8 * 2 + 256;
const P_MLEN: usize = P_ALIGN + 16;
const P_RLEN: usize = P_MLEN + LEN_N;
const P_LIT: usize = P_RLEN + LEN_N;
pub(super) const PR_N: usize = P_LIT + (0x300 << 8);

/// LZMA·BZip2 작업 자리
pub(super) struct Lz<'w> {
    pub win: &'w mut [u8],
    pub pr: &'w mut [u32],
    pub tt: &'w mut [u32],
    pub bsel: &'w mut [u8],
    /// `len[6][260]`
    pub blen: &'w mut [u8],
    /// `lim[6][24]`·`bas[6][24]` (i32 를 u32 로)
    pub blim: &'w mut [u32],
    pub bbas: &'w mut [u32],
    /// `perm[6][258]`
    pub bperm: &'w mut [u32],
}

/// 폴더(묶음 하나) — `SzFolder`
#[derive(Clone, Copy, Default)]
pub(super) struct Folder {
    pub pack: u32,
    pub psize: u32,
    pub usize: u32,
    /// 0 저장, 1 LZMA, 2 LZMA2, 3 BZip2
    pub method: u8,
    pub ok: bool,
    pub nprops: u8,
    pub props: [u8; 5],
}

pub(super) const FW: usize = 7;

/// 머리글 표들 (C 의 `sz_f`·`sz_nsub`… 정적 배열)
pub(super) struct Tabs<'w> {
    pub f: &'w mut [u32],
    pub nf: u32,
    pub nsub: &'w mut [u32],
    pub fcrc: &'w mut [u32],
    pub fcrcdef: &'w mut [u8],
    pub psize: &'w mut [u32],
    pub ssize: &'w mut [u32],
    pub scrc: &'w mut [u32],
    pub sdef: &'w mut [u8],
    pub tcrc: &'w mut [u32],
    pub tdef: &'w mut [u8],
    pub es: &'w mut [u8],
    pub ef: &'w mut [u8],
    pub zdef: &'w mut [u8],
    pub noff: &'w mut [u32],
    pub nlen: &'w mut [u32],
    pub zdos: &'w mut [u32],
    pub alen: u32,
}

fn g(s: &[u32], i: usize) -> u32 {
    s.get(i).copied().unwrap_or(0)
}
fn sv(s: &mut [u32], i: usize, v: u32) {
    if let Some(x) = s.get_mut(i) {
        *x = v;
    }
}
fn gb(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}
fn sb(s: &mut [u8], i: usize, v: u8) {
    if let Some(x) = s.get_mut(i) {
        *x = v;
    }
}

impl Tabs<'_> {
    pub fn folder(&self, i: usize) -> Folder {
        let b = i * FW;
        let w = |k: usize| g(self.f, b + k);
        let p = w(6).to_le_bytes();
        let p4 = w(5);
        Folder { pack: w(0), psize: w(1), usize: w(2), method: w(3) as u8, ok: w(4) & 1 != 0, nprops: (w(4) >> 8) as u8, props: [p[0], p[1], p[2], p[3], (p4 & 0xFF) as u8] }
    }
    fn set_folder(&mut self, i: usize, f: &Folder) {
        let b = i * FW;
        sv(self.f, b, f.pack);
        sv(self.f, b + 1, f.psize);
        sv(self.f, b + 2, f.usize);
        sv(self.f, b + 3, u32::from(f.method));
        sv(self.f, b + 4, u32::from(f.ok) | (u32::from(f.nprops) << 8));
        sv(self.f, b + 5, u32::from(f.props[4]));
        sv(self.f, b + 6, u32::from_le_bytes([f.props[0], f.props[1], f.props[2], f.props[3]]));
    }
}

// ---------------------------------------------------------------- 해독 (C 의 `sz` 전역)
struct Run<'a, 'w> {
    lz: &'a mut Lz<'w>,
    inp: &'a [u8],
    ip: usize,
    end: usize,
    range: u32,
    code: u32,
    err: bool,
    wpos: u32,
    dpos: u32,
    opos: u32,
    from: u32,
    to: u32,
    out: &'a mut [u8],
    lc: u32,
    lp: u32,
    pb: u32,
    state: u32,
    rep: [u32; 4],
}

impl Run<'_, '_> {
    fn norm(&mut self) {
        if self.range < (1 << 24) {
            self.range <<= 8;
            if self.ip < self.end {
                self.code = (self.code << 8) | u32::from(gb(self.inp, self.ip));
                self.ip += 1;
            } else {
                self.code <<= 8;
                self.err = true;
            }
        }
    }

    fn bit(&mut self, i: usize) -> u32 {
        self.norm();
        let p = g(self.lz.pr, i);
        let bound = (self.range >> 11).wrapping_mul(p);
        if self.code < bound {
            self.range = bound;
            sv(self.lz.pr, i, p + ((2048 - p) >> 5));
            0
        } else {
            self.range = self.range.wrapping_sub(bound);
            self.code = self.code.wrapping_sub(bound);
            sv(self.lz.pr, i, p - (p >> 5));
            1
        }
    }

    fn direct(&mut self, n: i32) -> u32 {
        let mut r = 0u32;
        let mut n = n;
        while n > 0 {
            n -= 1;
            self.norm();
            self.range >>= 1;
            if self.code >= self.range {
                self.code = self.code.wrapping_sub(self.range);
                r = (r << 1) | 1;
            } else {
                r <<= 1;
            }
        }
        r
    }

    fn tree(&mut self, base: usize, n: u32) -> u32 {
        let mut m = 1u32;
        for _ in 0..n {
            m = (m << 1) + self.bit(base + m as usize);
        }
        m - (1 << n)
    }

    fn rtree(&mut self, base: usize, n: i32) -> u32 {
        let (mut m, mut s) = (1u32, 0u32);
        for i in 0..n.max(0) {
            let b = self.bit(base + m as usize);
            m = (m << 1) + b;
            s |= b << i;
        }
        s
    }

    fn len(&mut self, base: usize, ps: u32) -> u32 {
        if self.bit(base) == 0 {
            return self.tree(base + 2 + ps as usize * 8, 3);
        }
        if self.bit(base + 1) == 0 {
            return 8 + self.tree(base + 2 + 128 + ps as usize * 8, 3);
        }
        16 + self.tree(base + 2 + 256, 8)
    }

    fn put(&mut self, b: u8) {
        sb(self.lz.win, self.wpos as usize, b);
        self.wpos = (self.wpos + 1) & WMASK;
        self.dpos = self.dpos.wrapping_add(1);
        if self.opos >= self.from && self.opos < self.to {
            sb(self.out, (self.opos - self.from) as usize, b);
        }
        self.opos = self.opos.wrapping_add(1);
    }

    fn wget(&self, back: u32) -> u8 {
        gb(self.lz.win, (self.wpos.wrapping_sub(back).wrapping_sub(1) & WMASK) as usize)
    }

    fn state_reset(&mut self) {
        self.lz.pr.fill(1024);
        self.state = 0;
        self.rep = [0; 4];
    }

    fn rc_init(&mut self, start: usize, end: usize) -> bool {
        self.err = false;
        if end < start + 5 || gb(self.inp, start) != 0 {
            return false;
        }
        self.code = u32::from_be_bytes([gb(self.inp, start + 1), gb(self.inp, start + 2), gb(self.inp, start + 3), gb(self.inp, start + 4)]);
        self.range = 0xFFFF_FFFF;
        self.ip = start + 5;
        self.end = end;
        true
    }

    /// `sz_lzma_run`: 0 성공, 1 끝 표시, -1 깨짐
    fn lzma_run(&mut self, limit: u32) -> i32 {
        let pbm = (1u32 << self.pb) - 1;
        let lpm = (1u32 << self.lp) - 1;
        let mut st = self.state;
        let [mut r0, mut r1, mut r2, mut r3] = self.rep;
        let mut rc = 0;
        while self.opos < limit {
            if self.err {
                rc = -1;
                break;
            }
            let ps = self.dpos & pbm;
            let len;
            if self.bit(P_MATCH + ((st << 4) + ps) as usize) == 0 {
                let prev = if self.dpos != 0 { u32::from(self.wget(0)) } else { 0 };
                let pl = P_LIT + 0x300 * ((((self.dpos & lpm) << self.lc) + (prev >> (8 - self.lc))) as usize);
                let mut sym = 1u32;
                if st >= 7 {
                    let mut mb = u32::from(self.wget(r0));
                    loop {
                        let mbit = (mb >> 7) & 1;
                        mb <<= 1;
                        let b = self.bit(pl + (((1 + mbit) << 8) + sym) as usize);
                        sym = (sym << 1) | b;
                        if mbit != b || sym >= 0x100 {
                            break;
                        }
                    }
                }
                while sym < 0x100 {
                    sym = (sym << 1) | self.bit(pl + sym as usize);
                }
                self.put(sym as u8);
                st = if st < 4 {
                    0
                } else if st < 10 {
                    st - 3
                } else {
                    st - 6
                };
                continue;
            }
            if self.bit(P_REP + st as usize) == 0 {
                r3 = r2;
                r2 = r1;
                r1 = r0;
                len = self.len(P_MLEN, ps);
                st = if st < 7 { 7 } else { 10 };
                let slot = self.tree(P_SLOT + 64 * (if len < 4 { len } else { 3 }) as usize, 6);
                let dist = if slot < 4 {
                    slot
                } else {
                    let nd = (slot >> 1) as i32 - 1;
                    let mut dist = (2 | (slot & 1)).wrapping_shl(nd as u32);
                    if slot < 14 {
                        let base = (P_SPEC + dist as usize).wrapping_sub(slot as usize).wrapping_sub(1);
                        dist = dist.wrapping_add(self.rtree(base, nd));
                    } else {
                        dist = dist.wrapping_add(self.direct(nd - 4) << 4);
                        dist = dist.wrapping_add(self.rtree(P_ALIGN, 4));
                    }
                    dist
                };
                if dist == 0xFFFF_FFFF {
                    rc = 1;
                    break;
                }
                r0 = dist;
            } else {
                if self.bit(P_G0 + st as usize) == 0 {
                    if self.bit(P_R0L + ((st << 4) + ps) as usize) == 0 {
                        st = if st < 7 { 9 } else { 11 };
                        if r0 >= self.dpos.min(WIN as u32) {
                            rc = -1;
                            break;
                        }
                        let v = self.wget(r0);
                        self.put(v);
                        continue;
                    }
                } else {
                    let d;
                    if self.bit(P_G1 + st as usize) == 0 {
                        d = r1;
                    } else {
                        if self.bit(P_G2 + st as usize) == 0 {
                            d = r2;
                        } else {
                            d = r3;
                            r3 = r2;
                        }
                        r2 = r1;
                    }
                    r1 = r0;
                    r0 = d;
                }
                len = self.len(P_RLEN, ps);
                st = if st < 7 { 8 } else { 11 };
            }
            if r0 >= self.dpos.min(WIN as u32) {
                rc = -1;
                break;
            }
            let mut k = 0;
            while k < len + 2 && self.opos < limit {
                let v = self.wget(r0);
                self.put(v);
                k += 1;
            }
        }
        self.state = st;
        self.rep = [r0, r1, r2, r3];
        if self.err && rc == 0 {
            rc = -1;
        }
        rc
    }

    fn set_props(&mut self, d: u32, max_sum: u32) -> bool {
        if d >= 225 {
            return false;
        }
        self.lc = d % 9;
        let d = d / 9;
        self.lp = d % 5;
        self.pb = d / 5;
        self.lc + self.lp <= max_sum
    }

    fn lzma2(&mut self, start: usize, inlen: usize, limit: u32) -> bool {
        let (mut p, end) = (start, start + inlen);
        let (mut need_props, mut need_dict) = (true, true);
        while self.opos < limit {
            if p >= end {
                return false;
            }
            let c = u32::from(gb(self.inp, p));
            p += 1;
            if c == 0 {
                return false;
            }
            if c == 1 || c == 2 {
                if c == 1 {
                    self.dpos = 0;
                    need_dict = false;
                } else if need_dict {
                    return false;
                }
                if end - p < 2 {
                    return false;
                }
                let n = ((u32::from(gb(self.inp, p)) << 8) | u32::from(gb(self.inp, p + 1))) + 1;
                p += 2;
                if ((end - p) as u32) < n {
                    return false;
                }
                for i in 0..n as usize {
                    let v = gb(self.inp, p + i);
                    self.put(v);
                }
                p += n as usize;
                continue;
            }
            if c < 0x80 || end - p < 4 {
                return false;
            }
            let usz = (((c & 0x1F) << 16) | (u32::from(gb(self.inp, p)) << 8) | u32::from(gb(self.inp, p + 1))) + 1;
            let csz = ((u32::from(gb(self.inp, p + 2)) << 8) | u32::from(gb(self.inp, p + 3))) + 1;
            let mode = (c >> 5) & 3;
            p += 4;
            if mode == 3 {
                self.dpos = 0;
                need_dict = false;
            } else if need_dict {
                return false;
            }
            if mode >= 2 {
                if p >= end {
                    return false;
                }
                let pr = u32::from(gb(self.inp, p));
                p += 1;
                if !self.set_props(pr, 4) {
                    return false;
                }
                need_props = false;
            } else if need_props {
                return false;
            }
            if mode >= 1 {
                self.state_reset();
            }
            if ((end - p) as u32) < csz {
                return false;
            }
            if !self.rc_init(p, p + csz as usize) {
                return false;
            }
            let target = self.opos.wrapping_add(usz).min(limit);
            if self.lzma_run(target) < 0 {
                return false;
            }
            p += csz as usize;
        }
        true
    }

    // ---- BZip2
    fn bzip2(&mut self, start: usize, inlen: usize, limit: u32) -> bool {
        let mut bz = Bz { inp: self.inp, p: start, end: start + inlen, buf: 0, cnt: 0, err: false };
        let mut unseq = [0u8; 256];
        let mut yy = [0u8; 256];
        let mut cf = [0u32; 257];
        let mut uz = [0u32; 256];
        if bz.bits(8) != u32::from(b'B') || bz.bits(8) != u32::from(b'Z') || bz.bits(8) != u32::from(b'h') {
            return false;
        }
        let lvl = bz.bits(8).wrapping_sub(u32::from(b'0'));
        if !(1..=9).contains(&lvl) {
            return false;
        }
        let bmax = lvl * 100_000;
        while self.opos < limit {
            let hi = bz.bits(24);
            let lo = bz.bits(24);
            if bz.err {
                return false;
            }
            if hi == 0x17_7245 && lo == 0x38_5090 {
                return false;
            }
            if hi != 0x31_4159 || lo != 0x26_5359 {
                return false;
            }
            bz.bits(16);
            bz.bits(16);
            if bz.bits(1) != 0 {
                return false;
            }
            let orig = bz.bits(24);
            let used16 = bz.bits(16);
            let mut nuse = 0usize;
            for i in 0..16u32 {
                if used16 & (0x8000 >> i) != 0 {
                    let m = bz.bits(16);
                    for j in 0..16u32 {
                        if m & (0x8000 >> j) != 0 {
                            unseq[nuse] = (i * 16 + j) as u8;
                            nuse += 1;
                        }
                    }
                }
            }
            if nuse == 0 {
                return false;
            }
            let asz = nuse + 2;
            let ng = bz.bits(3) as usize;
            let mut ns = bz.bits(15) as usize;
            if !(2..=6).contains(&ng) || ns < 1 {
                return false;
            }
            let mut pos = [0u8; 6];
            for (i, p) in pos.iter_mut().enumerate().take(ng) {
                *p = i as u8;
            }
            for i in 0..ns {
                let mut j = 0usize;
                while bz.bits(1) != 0 {
                    j += 1;
                    if j >= ng {
                        return false;
                    }
                }
                let t = pos[j];
                while j > 0 {
                    pos[j] = pos[j - 1];
                    j -= 1;
                }
                pos[0] = t;
                if i < BZSEL {
                    sb(self.lz.bsel, i, t);
                }
            }
            ns = ns.min(BZSEL);
            for t in 0..ng {
                let mut cur = bz.bits(5);
                for i in 0..asz {
                    loop {
                        if !(1..=20).contains(&cur) || bz.err {
                            return false;
                        }
                        if bz.bits(1) == 0 {
                            break;
                        }
                        if bz.bits(1) == 0 {
                            cur += 1;
                        } else {
                            cur -= 1;
                        }
                    }
                    sb(self.lz.blen, t * 260 + i, cur as u8);
                }
                let (mut mn, mut mx) = (32u32, 0u32);
                for i in 0..asz {
                    let l = u32::from(gb(self.lz.blen, t * 260 + i));
                    mx = mx.max(l);
                    mn = mn.min(l);
                }
                let mut pp = 0usize;
                for i in mn..=mx {
                    for j in 0..asz {
                        if u32::from(gb(self.lz.blen, t * 260 + j)) == i {
                            sv(self.lz.bperm, t * 258 + pp, j as u32);
                            pp += 1;
                        }
                    }
                }
                for i in 0..24 {
                    sv(self.lz.bbas, t * 24 + i, 0);
                    sv(self.lz.blim, t * 24 + i, 0);
                }
                for i in 0..asz {
                    let k = t * 24 + usize::from(gb(self.lz.blen, t * 260 + i)) + 1;
                    let v = g(self.lz.bbas, k).wrapping_add(1);
                    sv(self.lz.bbas, k, v);
                }
                for i in 1..24 {
                    let v = g(self.lz.bbas, t * 24 + i).wrapping_add(g(self.lz.bbas, t * 24 + i - 1));
                    sv(self.lz.bbas, t * 24 + i, v);
                }
                let mut vec = 0i32;
                for i in mn as usize..=mx as usize {
                    vec = vec.wrapping_add((g(self.lz.bbas, t * 24 + i + 1) as i32).wrapping_sub(g(self.lz.bbas, t * 24 + i) as i32));
                    sv(self.lz.blim, t * 24 + i, vec.wrapping_sub(1) as u32);
                    vec = vec.wrapping_shl(1);
                }
                for i in mn as usize + 1..=mx as usize {
                    let v = ((g(self.lz.blim, t * 24 + i - 1) as i32).wrapping_add(1).wrapping_shl(1)).wrapping_sub(g(self.lz.bbas, t * 24 + i) as i32);
                    sv(self.lz.bbas, t * 24 + i, v as u32);
                }
                sb(self.lz.blen, t * 260 + asz, mn as u8);
                sb(self.lz.blen, t * 260 + asz + 1, mx as u8);
            }
            for i in 0..256 {
                yy[i] = i as u8;
                uz[i] = 0;
            }
            let mut nb = 0u32;
            let (mut gno, mut gpos, eob, mut t) = (0usize, 0u32, (nuse + 1) as u32, 0usize);
            let mut have = false;
            let mut s = 0u32;
            macro_rules! sym {
                () => {{
                    if gpos == 0 {
                        if gno >= ns {
                            return false;
                        }
                        t = usize::from(gb(self.lz.bsel, gno));
                        gno += 1;
                        gpos = 50;
                    }
                    gpos -= 1;
                    let mut zn = usize::from(gb(self.lz.blen, t * 260 + asz));
                    let mut zv = bz.bits(zn as u32) as i32;
                    while zv > g(self.lz.blim, t * 24 + zn) as i32 {
                        zn += 1;
                        if zn > 20 || bz.err {
                            return false;
                        }
                        zv = (zv << 1) | bz.bits(1) as i32;
                    }
                    let pi = zv.wrapping_sub(g(self.lz.bbas, t * 24 + zn) as i32);
                    if pi < 0 || pi >= asz as i32 {
                        return false;
                    }
                    s = g(self.lz.bperm, t * 258 + pi as usize);
                }};
            }
            loop {
                if !have {
                    sym!();
                }
                have = false;
                if s == eob {
                    break;
                }
                if s <= 1 {
                    let (mut run, mut n) = (0u32, 1u32);
                    loop {
                        run = run.wrapping_add(n.wrapping_shl(s));
                        n = n.wrapping_shl(1);
                        sym!();
                        if s > 1 {
                            break;
                        }
                    }
                    have = true;
                    let uc = unseq[usize::from(yy[0])];
                    if u64::from(nb) + u64::from(run) > u64::from(bmax) {
                        return false;
                    }
                    uz[usize::from(uc)] += run;
                    for _ in 0..run {
                        sv(self.lz.tt, nb as usize, u32::from(uc));
                        nb += 1;
                    }
                } else {
                    if nb >= bmax {
                        return false;
                    }
                    let mut k = (s - 1) as usize;
                    let tmp = yy[k.min(255)];
                    while k > 0 {
                        yy[k.min(255)] = yy[(k - 1).min(255)];
                        k -= 1;
                    }
                    yy[0] = tmp;
                    let uc = unseq[usize::from(tmp)];
                    uz[usize::from(uc)] += 1;
                    sv(self.lz.tt, nb as usize, u32::from(uc));
                    nb += 1;
                }
                if bz.err {
                    return false;
                }
            }
            if nb == 0 || orig >= nb {
                return false;
            }
            cf[0] = 0;
            for i in 0..256 {
                cf[i + 1] = cf[i].wrapping_add(uz[i]);
            }
            for i in 0..nb {
                let uc = (g(self.lz.tt, i as usize) & 0xFF) as usize;
                let k = cf[uc] as usize;
                let v = g(self.lz.tt, k) | (i << 8);
                sv(self.lz.tt, k, v);
                cf[uc] = cf[uc].wrapping_add(1);
            }
            let mut tp = g(self.lz.tt, orig as usize) >> 8;
            let (mut prev, mut rl) = (-1i32, 0);
            let mut i = 0;
            while i < nb && self.opos < limit {
                tp = g(self.lz.tt, tp as usize);
                let ch = tp & 0xFF;
                tp >>= 8;
                i += 1;
                if rl == 4 {
                    for _ in 0..ch {
                        self.put(prev as u8);
                    }
                    rl = 0;
                    prev = -1;
                    continue;
                }
                self.put(ch as u8);
                if ch as i32 == prev {
                    rl += 1;
                } else {
                    rl = 1;
                    prev = ch as i32;
                }
            }
        }
        true
    }
}

struct Bz<'a> {
    inp: &'a [u8],
    p: usize,
    end: usize,
    buf: u32,
    cnt: u32,
    err: bool,
}

impl Bz<'_> {
    fn bits(&mut self, n: u32) -> u32 {
        while self.cnt < n {
            let b = if self.p < self.end {
                self.p += 1;
                u32::from(gb(self.inp, self.p - 1))
            } else {
                self.err = true;
                0
            };
            self.buf = (self.buf << 8) | b;
            self.cnt += 8;
        }
        self.cnt -= n;
        (self.buf >> self.cnt) & ((1u32 << n) - 1)
    }
}

/// 폴더의 풀린 바이트 `[from, to)` 를 `out` 앞에 (`sz_run`)
pub(super) fn run(a: &[u8], f: &Folder, from: u32, to: u32, out: &mut [u8], lz: &mut Lz<'_>, alen: u32) -> Result<(), ZipError> {
    if !f.ok {
        return Err(ZipError::Method);
    }
    if from > to || to > f.usize {
        return Err(ZipError::Bad);
    }
    if u64::from(f.pack) + u64::from(f.psize) > u64::from(alen) {
        return Err(ZipError::Bad);
    }
    let inp = &a[f.pack as usize..(f.pack + f.psize) as usize];
    if f.method == 0 {
        if to > f.psize {
            return Err(ZipError::Bad);
        }
        let n = (to - from) as usize;
        if n > out.len() {
            return Err(ZipError::Big);
        }
        out[..n].copy_from_slice(&inp[from as usize..to as usize]);
        return Ok(());
    }
    let mut r = Run { lz, inp, ip: 0, end: 0, range: 0, code: 0, err: false, wpos: 0, dpos: 0, opos: 0, from, to, out, lc: 0, lp: 0, pb: 0, state: 0, rep: [0; 4] };
    if f.method == 1 {
        if f.nprops < 5 || !r.set_props(u32::from(f.props[0]), 8) {
            return Err(ZipError::Method);
        }
        r.state_reset();
        if !r.rc_init(0, inp.len()) {
            return Err(ZipError::Bad);
        }
        if r.lzma_run(to) < 0 {
            return Err(ZipError::Bad);
        }
    } else if f.method == 3 {
        if !r.bzip2(0, inp.len(), to) {
            return Err(ZipError::Bad);
        }
    } else if !r.lzma2(0, inp.len(), to) {
        return Err(ZipError::Bad);
    }
    if r.opos >= to { Ok(()) } else { Err(ZipError::Bad) }
}

// ---------------------------------------------------------------- 머리글 읽기
pub(super) struct Z<'a> {
    d: &'a [u8],
    p: usize,
    err: bool,
}

impl<'a> Z<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0, err: false }
    }
    fn left(&self) -> usize {
        self.d.len() - self.p.min(self.d.len())
    }
    pub fn u8(&mut self) -> u32 {
        if self.p >= self.d.len() {
            self.err = true;
            return 0;
        }
        self.p += 1;
        u32::from(self.d[self.p - 1])
    }
    fn num(&mut self) -> u64 {
        let first = self.u8();
        let mut mask = 0x80u32;
        let mut v = 0u64;
        for i in 0..8 {
            if first & mask == 0 {
                v |= u64::from(first & (mask - 1)) << (8 * i);
                return v;
            }
            v |= u64::from(self.u8()) << (8 * i);
            mask >>= 1;
        }
        v
    }
    fn n32(&mut self) -> u32 {
        let v = self.num();
        if v > 0x7FFF_FFFF {
            self.err = true;
            return 0;
        }
        v as u32
    }
    fn u32(&mut self) -> u32 {
        let mut v = self.u8();
        v |= self.u8() << 8;
        v |= self.u8() << 16;
        v |= self.u8() << 24;
        v
    }
    fn skip(&mut self, n: u32) {
        if (self.left() as u64) < u64::from(n) {
            self.err = true;
            self.p = self.d.len();
        } else {
            self.p += n as usize;
        }
    }
    fn bits(&mut self, dst: &mut [u8], n: u32) {
        let (mut m, mut b) = (0u32, 0u32);
        for i in 0..n as usize {
            if m == 0 {
                b = self.u8();
                m = 0x80;
            }
            sb(dst, i, u8::from(b & m != 0));
            m >>= 1;
        }
    }
    fn digests(&mut self, n: u32, crc: &mut [u32], def: &mut [u8]) {
        if self.u8() != 0 {
            for i in 0..n as usize {
                sb(def, i, 1);
            }
        } else {
            self.bits(def, n);
        }
        for i in 0..n as usize {
            let v = if gb(def, i) != 0 { self.u32() } else { 0 };
            sv(crc, i, v);
        }
    }
}

/// `sz_streams`
pub(super) fn streams(z: &mut Z<'_>, s: &mut Tabs<'_>) -> Result<(), ZipError> {
    let (mut npack, mut packpos) = (0u32, 0u32);
    let mut have8 = false;
    s.nf = 0;
    loop {
        let id = z.u8();
        if z.err {
            return Err(ZipError::Bad);
        }
        if id == 0 {
            break;
        }
        if id == 6 {
            packpos = z.n32();
            npack = z.n32();
            if z.err {
                return Err(ZipError::Bad);
            }
            if npack as usize > MAXF {
                return Err(ZipError::Big);
            }
            loop {
                let t = z.u8();
                if z.err {
                    return Err(ZipError::Bad);
                }
                if t == 0 {
                    break;
                }
                if t == 9 {
                    for i in 0..npack as usize {
                        let v = z.n32();
                        sv(s.psize, i, v);
                    }
                } else if t == 10 {
                    z.digests(npack, s.tcrc, s.tdef);
                } else {
                    return Err(ZipError::Bad);
                }
            }
        } else if id == 7 {
            if z.u8() != 0x0B {
                return Err(ZipError::Bad);
            }
            s.nf = z.n32();
            if z.err {
                return Err(ZipError::Bad);
            }
            if s.nf as usize > MAXF {
                return Err(ZipError::Big);
            }
            if z.u8() != 0 {
                return Err(ZipError::Method);
            }
            let (mut pk, mut off) = (0u32, 32u32.wrapping_add(packpos));
            let mut nout = [0u32; MAXF];
            for (i, nout_i) in nout.iter_mut().enumerate().take(s.nf as usize) {
                let mut f = Folder::default();
                let nc = z.n32();
                let (mut tin, mut tout) = (0u32, 0u32);
                if z.err || nc == 0 || nc > 32 {
                    return Err(ZipError::Bad);
                }
                let mut ok = nc == 1;
                for _ in 0..nc {
                    let flag = z.u8();
                    let idsz = flag & 15;
                    let mut id4 = 0u32;
                    let (mut nin, mut nou) = (1u32, 1u32);
                    if flag & 0x80 != 0 {
                        return Err(ZipError::Method);
                    }
                    if idsz > 8 {
                        return Err(ZipError::Bad);
                    }
                    for _ in 0..idsz {
                        id4 = (id4 << 8) | z.u8();
                    }
                    if flag & 0x10 != 0 {
                        nin = z.n32();
                        nou = z.n32();
                    }
                    if flag & 0x20 != 0 {
                        let ps = z.n32();
                        if z.err || (z.left() as u64) < u64::from(ps) {
                            return Err(ZipError::Bad);
                        }
                        if nc == 1 && ps <= 5 {
                            for (k, pr) in f.props.iter_mut().enumerate().take(ps as usize) {
                                *pr = gb(z.d, z.p + k);
                            }
                            f.nprops = ps as u8;
                        }
                        z.skip(ps);
                    }
                    if nin > 32 || nou > 32 {
                        return Err(ZipError::Bad);
                    }
                    tin += nin;
                    tout += nou;
                    if nc == 1 && nin == 1 && nou == 1 && idsz >= 1 {
                        if idsz == 1 && id4 == 0x00 {
                            f.method = 0;
                        } else if idsz == 1 && id4 == 0x21 {
                            f.method = 2;
                        } else if idsz == 3 && id4 == 0x03_0101 {
                            f.method = 1;
                        } else if idsz == 3 && id4 == 0x04_0202 {
                            f.method = 3;
                        } else {
                            ok = false;
                        }
                    } else {
                        ok = false;
                    }
                }
                if tout == 0 || tin < tout - 1 {
                    return Err(ZipError::Bad);
                }
                let nbind = tout - 1;
                let npk = tin - nbind;
                for _ in 0..nbind {
                    z.n32();
                    z.n32();
                }
                if npk > 1 {
                    for _ in 0..npk {
                        z.n32();
                    }
                }
                if z.err {
                    return Err(ZipError::Bad);
                }
                if pk + npk > npack || npk == 0 {
                    return Err(ZipError::Bad);
                }
                f.ok = ok && npk == 1;
                f.pack = off;
                f.psize = g(s.psize, pk as usize);
                for k in 0..npk {
                    off = off.wrapping_add(g(s.psize, (pk + k) as usize));
                }
                pk += npk;
                *nout_i = tout;
                s.set_folder(i, &f);
            }
            if z.u8() != 0x0C {
                return Err(ZipError::Bad);
            }
            for (i, &no) in nout.iter().enumerate().take(s.nf as usize) {
                let mut v = 0;
                for _ in 0..no {
                    v = z.n32();
                }
                let mut f = s.folder(i);
                f.usize = v;
                s.set_folder(i, &f);
            }
            loop {
                let t = z.u8();
                if z.err {
                    return Err(ZipError::Bad);
                }
                if t == 0 {
                    break;
                }
                if t == 10 {
                    z.digests(s.nf, s.fcrc, s.fcrcdef);
                } else {
                    return Err(ZipError::Bad);
                }
            }
            if z.err {
                return Err(ZipError::Bad);
            }
        } else if id == 8 {
            have8 = true;
            let mut t = z.u8();
            let mut total = 0u32;
            let nf = s.nf as usize;
            for i in 0..nf {
                sv(s.nsub, i, 1);
            }
            if t == 0x0D {
                for i in 0..nf {
                    let v = z.n32();
                    sv(s.nsub, i, v);
                }
                t = z.u8();
            }
            if z.err {
                return Err(ZipError::Bad);
            }
            for i in 0..nf {
                total = total.wrapping_add(g(s.nsub, i));
                if total as usize > MAXS {
                    return Err(ZipError::Big);
                }
            }
            let mut idx = 0usize;
            if t == 9 {
                for i in 0..nf {
                    let n = g(s.nsub, i);
                    if n == 0 {
                        continue;
                    }
                    let mut sum = 0u32;
                    let us = s.folder(i).usize;
                    for _ in 0..n - 1 {
                        let v = z.n32();
                        sv(s.ssize, idx, v);
                        idx += 1;
                        sum = sum.wrapping_add(v);
                    }
                    if z.err || sum > us {
                        return Err(ZipError::Bad);
                    }
                    sv(s.ssize, idx, us - sum);
                    idx += 1;
                }
                t = z.u8();
            } else {
                for i in 0..nf {
                    let n = g(s.nsub, i);
                    if n > 1 {
                        return Err(ZipError::Bad);
                    }
                    if n != 0 {
                        let us = s.folder(i).usize;
                        sv(s.ssize, idx, us);
                        idx += 1;
                    }
                }
            }
            idx = 0;
            for i in 0..nf {
                let n = g(s.nsub, i);
                for _ in 0..n {
                    sb(s.sdef, idx, 0);
                    if n == 1 && gb(s.fcrcdef, i) != 0 {
                        sb(s.sdef, idx, 1);
                        let c = g(s.fcrc, i);
                        sv(s.scrc, idx, c);
                    }
                    idx += 1;
                }
            }
            while t != 0 {
                if z.err {
                    return Err(ZipError::Bad);
                }
                if t == 10 {
                    let mut need = 0u32;
                    for i in 0..nf {
                        if !(g(s.nsub, i) == 1 && gb(s.fcrcdef, i) != 0) {
                            need = need.wrapping_add(g(s.nsub, i));
                        }
                    }
                    z.digests(need, s.tcrc, s.tdef);
                    let (mut k, mut idx) = (0usize, 0usize);
                    for i in 0..nf {
                        let n = g(s.nsub, i);
                        let known = n == 1 && gb(s.fcrcdef, i) != 0;
                        for _ in 0..n {
                            if !known {
                                let d = gb(s.tdef, k);
                                sb(s.sdef, idx, d);
                                let c = g(s.tcrc, k);
                                sv(s.scrc, idx, c);
                                k += 1;
                            }
                            idx += 1;
                        }
                    }
                } else {
                    return Err(ZipError::Bad);
                }
                t = z.u8();
            }
            if z.err {
                return Err(ZipError::Bad);
            }
        } else {
            return Err(ZipError::Bad);
        }
    }
    if !have8 {
        for i in 0..s.nf as usize {
            sv(s.nsub, i, 1);
            let us = s.folder(i).usize;
            sv(s.ssize, i, us);
            let d = gb(s.fcrcdef, i);
            sb(s.sdef, i, d);
            let c = g(s.fcrc, i);
            sv(s.scrc, i, c);
        }
    }
    if z.err { Err(ZipError::Bad) } else { Ok(()) }
}

fn name_put(t: &mut Tab<'_>, c: u32) {
    let mut b = [0u8; 4];
    let n = if c < 0x80 {
        b[0] = c as u8;
        1
    } else if c < 0x800 {
        b[0] = (0xC0 | (c >> 6)) as u8;
        b[1] = (0x80 | (c & 63)) as u8;
        2
    } else if c < 0x10000 {
        b[0] = (0xE0 | (c >> 12)) as u8;
        b[1] = (0x80 | ((c >> 6) & 63)) as u8;
        b[2] = (0x80 | (c & 63)) as u8;
        3
    } else {
        b[0] = (0xF0 | (c >> 18)) as u8;
        b[1] = (0x80 | ((c >> 12) & 63)) as u8;
        b[2] = (0x80 | ((c >> 6) & 63)) as u8;
        b[3] = (0x80 | (c & 63)) as u8;
        4
    };
    for &x in &b[..n] {
        if t.szpn < t.szpool.len() {
            t.szpool[t.szpn] = x;
            t.szpn += 1;
        }
    }
}

/// `sz_files`
pub(super) fn files(z: &mut Z<'_>, s: &mut Tabs<'_>, t: &mut Tab<'_>) -> Result<(), ZipError> {
    let nfiles = z.n32();
    let mut nempty = 0u32;
    if z.err {
        return Err(ZipError::Bad);
    }
    if nfiles as usize > MAXN {
        return Err(ZipError::Big);
    }
    let nfu = nfiles as usize;
    s.es[..nfu].fill(0);
    s.ef[..nfu].fill(0);
    s.zdos[..nfu].fill(0);
    s.noff[..nfu].fill(0);
    s.nlen[..nfu].fill(0);
    t.szpn = 0;
    loop {
        let ty = z.u8();
        if z.err {
            return Err(ZipError::Bad);
        }
        if ty == 0 {
            break;
        }
        let size = z.n32();
        if z.err || (z.left() as u64) < u64::from(size) {
            return Err(ZipError::Bad);
        }
        let next = z.p + size as usize;
        if ty == 0x0E {
            z.bits(s.es, nfiles);
            nempty += s.es[..nfu].iter().map(|&x| u32::from(x)).sum::<u32>();
        } else if ty == 0x0F {
            z.bits(s.ef, nempty);
        } else if ty == 0x11 {
            if z.u8() == 0 {
                for i in 0..nfu {
                    s.noff[i] = t.szpn as u32;
                    loop {
                        if z.left() < 2 || z.p + 2 > next {
                            z.err = true;
                            break;
                        }
                        let mut c = u32::from(z.d[z.p]) | (u32::from(z.d[z.p + 1]) << 8);
                        z.p += 2;
                        if c == 0 {
                            break;
                        }
                        if (0xD800..0xDC00).contains(&c) && next >= z.p + 2 {
                            let c2 = u32::from(gb(z.d, z.p)) | (u32::from(gb(z.d, z.p + 1)) << 8);
                            if (0xDC00..0xE000).contains(&c2) {
                                z.p += 2;
                                c = 0x10000 + ((c - 0xD800) << 10) + (c2 - 0xDC00);
                            }
                        }
                        name_put(t, c);
                    }
                    s.nlen[i] = t.szpn as u32 - s.noff[i];
                    if z.err {
                        return Err(ZipError::Bad);
                    }
                }
            }
        } else if ty == 0x14 {
            if z.u8() != 0 {
                s.zdef[..nfu].fill(1);
            } else {
                z.bits(s.zdef, nfiles);
            }
            if z.u8() == 0 {
                for i in 0..nfu {
                    if s.zdef[i] == 0 {
                        continue;
                    }
                    let lo = z.u32();
                    let hi = z.u32();
                    let ft = (u64::from(hi) << 32) | u64::from(lo);
                    let sec = ft / 10_000_000;
                    s.zdos[i] = if sec >= 11_644_473_600 && sec - 11_644_473_600 <= 0xFFFF_FFFF { unix_to_dos((sec - 11_644_473_600) as u32) } else { 0 };
                }
            }
        }
        if z.err || z.p > next {
            return Err(ZipError::Bad);
        }
        z.p = next;
    }
    let (mut fi, mut sub, mut off, mut sidx, mut ei) = (0usize, 0u32, 0u32, 0usize, 0usize);
    for i in 0..nfu {
        let (mut usz, mut folder, mut foff, mut crc) = (0u32, 0u32, 0u32, 0u32);
        let (mut dir, mut crcdef, mut bad) = (0u32, 0u32, 0u32);
        if s.es[i] != 0 {
            dir = u32::from(gb(s.ef, ei) == 0);
            ei += 1;
        } else {
            while fi < s.nf as usize && sub >= g(s.nsub, fi) {
                fi += 1;
                sub = 0;
                off = 0;
            }
            if fi >= s.nf as usize {
                return Err(ZipError::Bad);
            }
            usz = g(s.ssize, sidx);
            crcdef = u32::from(gb(s.sdef, sidx));
            crc = g(s.scrc, sidx);
            folder = fi as u32;
            foff = off;
            bad = u32::from(!s.folder(fi).ok);
            off = off.wrapping_add(usz);
            sub += 1;
            sidx += 1;
        }
        if s.nlen[i] == 0 || t.n >= ARC_MAX {
            continue;
        }
        let e = Ent { src: 2, noff: s.noff[i], nlen: s.nlen[i].min(65535), kind: 3, method: crcdef, dir, bad, data: folder, csize: foff, usize: usz, dos: s.zdos[i], crc };
        t.push(&e);
    }
    Ok(())
}

/// `scan_7z`
pub(super) fn scan(d: &[u8], w: &mut super::Work<'_>) -> Result<(), ZipError> {
    let len = d.len();
    w.t.n = 0;
    w.s.alen = len as u32;
    let rd32 = |i: usize| u32::from_le_bytes([gb(d, i), gb(d, i + 1), gb(d, i + 2), gb(d, i + 3)]);
    if len < 32 || crc32(&d[12..32]) != rd32(8) {
        return Err(ZipError::Bad);
    }
    let off = u64::from(rd32(12)) | (u64::from(rd32(16)) << 32);
    let sz64 = u64::from(rd32(20)) | (u64::from(rd32(24)) << 32);
    if sz64 == 0 {
        return Ok(());
    }
    match off.checked_add(sz64).and_then(|x| x.checked_add(32)) {
        Some(e) if e <= len as u64 => {}
        _ => return Err(ZipError::Bad),
    }
    let (hs, hl) = (32 + off as usize, sz64 as usize);
    if crc32(&d[hs..hs + hl]) != rd32(28) {
        return Err(ZipError::Bad);
    }
    let mut in_hdr = false;
    let mut hl = hl;
    let mut round = 0;
    loop {
        let src: &[u8] = if in_hdr { &w.hdr[..hl] } else { &d[hs..hs + hl] };
        let mut z = Z::new(src);
        let id = z.u8();
        if id == 0x17 && round < 3 {
            streams(&mut z, &mut w.s)?;
            if w.s.nf < 1 {
                return Err(ZipError::Bad);
            }
            let f0 = w.s.folder(0);
            let us = f0.usize as usize;
            if us > HDR {
                return Err(ZipError::Big);
            }
            run(d, &f0, 0, us as u32, &mut w.hdr[..us], &mut w.lz, w.s.alen)?;
            if gb(w.s.fcrcdef, 0) != 0 && crc32(&w.hdr[..us]) != g(w.s.fcrc, 0) {
                return Err(ZipError::Bad);
            }
            in_hdr = true;
            hl = us;
            round += 1;
            continue;
        }
        if id != 1 {
            return Err(ZipError::Bad);
        }
        w.s.nf = 0;
        loop {
            let id = z.u8();
            if z.err {
                return Err(ZipError::Bad);
            }
            if id == 0 {
                break;
            }
            if id == 2 {
                loop {
                    let t = z.u8();
                    if z.err {
                        return Err(ZipError::Bad);
                    }
                    if t == 0 {
                        break;
                    }
                    let n = z.n32();
                    z.skip(n);
                }
            } else if id == 4 {
                streams(&mut z, &mut w.s)?;
            } else if id == 5 {
                files(&mut z, &mut w.s, &mut w.t)?;
            } else {
                return Err(ZipError::Bad);
            }
        }
        return Ok(());
    }
}

/// `sz_unpack`
pub(super) fn unpack(a: &[u8], e: &Ent, out: &mut [u8], w: &mut super::Work<'_>) -> Result<(), ZipError> {
    if e.dir != 0 {
        return if e.usize != 0 { Err(ZipError::Bad) } else { Ok(()) };
    }
    if e.usize == 0 {
        return Ok(());
    }
    let f = w.s.folder(e.data as usize);
    run(a, &f, e.csize, e.csize.wrapping_add(e.usize), out, &mut w.lz, w.s.alen)?;
    if e.method != 0 && crc32(&out[..e.usize as usize]) != e.crc {
        return Err(ZipError::Bad);
    }
    Ok(())
}

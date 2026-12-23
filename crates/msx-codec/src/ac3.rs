// made in Kim.T.W. 수정일 : 2026-12-23
//! AC3(ATSC A/52) 소리 해독기. liba52 0.7.4 (GPL-2.0 이상, Copyright (C) 2000-2002 Michel Lespinasse, 1999-2000 Aaron Holtzman) 의
//! `parse.c`·`bit_allocate.c`·`imdct.c`·`downmix.c` 를 옮김. 항상 두 귀(16비트)로 섞어 낸다: 가운데·뒤 소리는 파일에 적힌 크기로, 넘치지 않게 전체를 줄여서.
//!
//! 한 묶음(프레임)은 표본 1536 개다. [`sync`] 로 머리를 찾고 [`Ac3::decode`] 에 묶음을 통째로 준다.

#![allow(clippy::needless_range_loop)] // 원본의 반복 모양을 그대로 따름

mod tables;

use tables::{BAP, BND, DITHER, HTH, LA, ORDER, POST1, POST2, PRE1, PRE2, ROOTS16, ROOTS32, ROOTS64, ROOTS128, WINDOW};

/// 묶음 하나의 표본 수
pub const SAMPLES: usize = 1536;
/// 묶음의 가장 큰 바이트 수
pub const MAX_FRAME: usize = 3840;

const DB3: f32 = core::f32::consts::FRAC_1_SQRT_2;
const DB45: f32 = 0.594_603_54;

/// 묶음 머리에서 읽은 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// 묶음의 바이트 수
    pub len: usize,
    pub rate: u32,
}

/// `d` 의 맨 앞이 묶음 머리인가 (`a52_syncinfo`)
pub fn sync(d: &[u8]) -> Option<Info> {
    const RATE: [usize; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
    if d.len() < 7 || d[0] != 0x0B || d[1] != 0x77 || d[5] >= 0x60 {
        return None;
    }
    let half = halfrate(d[5]);
    let code = usize::from(d[4] & 63);
    let r = *RATE.get(code >> 1)?;
    let (len, rate) = match d[4] >> 6 {
        0 => (4 * r, 48000),
        1 => (2 * (320 * r / 147 + (code & 1)), 44100),
        2 => (6 * r, 32000),
        _ => return None,
    };
    Some(Info { len, rate: rate >> half })
}

/// 낮은 표본 속도 확장 (`halfrate`)
fn halfrate(b5: u8) -> u32 {
    u32::from(b5 >> 3).saturating_sub(8).min(3)
}

/// 앞 비트부터 읽기. 끝을 넘으면 0
struct Bits<'a> {
    d: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let i = self.at >> 3;
        let mut v = 0u32;
        for k in 0..4 {
            v = v << 8 | u32::from(self.d.get(i + k).copied().unwrap_or(0));
        }
        let v = (v << (self.at & 7)) >> (32 - n);
        self.at += n as usize;
        v
    }
    fn bit(&mut self) -> bool {
        self.get(1) != 0
    }
    /// 부호 있는 값
    fn signed(&mut self, n: u32) -> i32 {
        (self.get(n) << (32 - n)) as i32 >> (32 - n)
    }
}

/// 비트 나누기의 값 (`ba_t`)
#[derive(Clone, Copy)]
struct Ba {
    bai: u32,
    delta: u32,
    deltba: [i8; 50],
}

/// 지수와 비트 수 (`expbap_t`)
#[derive(Clone, Copy)]
struct Exp {
    exp: [u8; 256],
    bap: [i8; 256],
}

const BA0: Ba = Ba { bai: 0, delta: NO_DELTA, deltba: [0; 50] };
const EXP0: Exp = Exp { exp: [0; 256], bap: [0; 256] };
const NEW_DELTA: u32 = 1;
const NO_DELTA: u32 = 2;

/// 셋씩·둘씩 묶인 값의 남은 것 (`quantizer_t`)
#[derive(Default)]
struct Quant {
    q1: ([f32; 2], usize),
    q2: ([f32; 2], usize),
    q4: Option<f32>,
}

/// `n` 단계 값 `c` → 크기
fn level(c: u32, n: i32) -> f32 {
    ((2 * c as i32 - (n - 1)) * 32768) as f32 / n as f32
}

/// 지수 `e` 의 배수 2^-(15+e)
fn scale(e: usize) -> f32 {
    f32::from_bits((112 - e as u32) << 23)
}

impl Quant {
    /// 값 하나 (`bap` 이 0 이 아닐 때)
    fn get(&mut self, b: &mut Bits<'_>, bap: i8) -> f32 {
        match bap {
            -1 => {
                if self.q1.1 > 0 {
                    self.q1.1 -= 1;
                    return self.q1.0[self.q1.1];
                }
                let c = b.get(5);
                if c >= 27 {
                    self.q1 = ([0.0; 2], 2);
                    return 0.0;
                }
                self.q1 = ([level(c % 3, 3), level(c / 3 % 3, 3)], 2);
                level(c / 9, 3)
            }
            -2 => {
                if self.q2.1 > 0 {
                    self.q2.1 -= 1;
                    return self.q2.0[self.q2.1];
                }
                let c = b.get(7);
                if c >= 125 {
                    self.q2 = ([0.0; 2], 2);
                    return 0.0;
                }
                self.q2 = ([level(c % 5, 5), level(c / 5 % 5, 5)], 2);
                level(c / 25, 5)
            }
            3 => match b.get(3) {
                7 => 0.0,
                c => level(c, 7),
            },
            -3 => {
                if let Some(v) = self.q4.take() {
                    return v;
                }
                let c = b.get(7);
                if c >= 121 {
                    self.q4 = Some(0.0);
                    return 0.0;
                }
                self.q4 = Some(level(c % 11, 11));
                level(c / 11, 11)
            }
            4 => match b.get(4) {
                15 => 0.0,
                c => level(c, 15),
            },
            n => {
                let n = n.clamp(1, 16) as u32;
                (b.signed(n) << (16 - n)) as f32
            }
        }
    }
}

/// 해독기 (약 13 KB)
pub struct Ac3 {
    fscod: usize,
    halfrate: u32,
    acmod: usize,
    lfeon: bool,
    clev: f32,
    slev: f32,
    level: f32,
    dynrng: f32,
    chincpl: u32,
    phsflginu: bool,
    cplstrtmant: usize,
    cplendmant: usize,
    cplstrtbnd: usize,
    ncplbnd: usize,
    cplbndstrc: u32,
    cplco: [[f32; 18]; 5],
    rematflg: u32,
    endmant: [usize; 5],
    bai: u32,
    csnroffst: u32,
    cplba: Ba,
    ba: [Ba; 5],
    lfeba: Ba,
    cplfleak: i32,
    cplsleak: i32,
    cpl: Exp,
    fbw: [Exp; 5],
    lfe: Exp,
    lfsr: u16,
    s: [[f32; 256]; 5],
    delay: [[f32; 256]; 5],
    /// 겹칠 소리(`delay`)가 이미 둘로 섞인 것인가
    mixed: bool,
}

impl Default for Ac3 {
    fn default() -> Self {
        Self::new()
    }
}

/// 소리길 수 (`nfchans_tbl`)
const NCH: [usize; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

impl Ac3 {
    pub const fn new() -> Self {
        Self {
            fscod: 0,
            halfrate: 0,
            acmod: 2,
            lfeon: false,
            clev: 0.0,
            slev: 0.0,
            level: 0.0,
            dynrng: 0.0,
            chincpl: 0,
            phsflginu: false,
            cplstrtmant: 0,
            cplendmant: 0,
            cplstrtbnd: 0,
            ncplbnd: 0,
            cplbndstrc: 0,
            cplco: [[0.0; 18]; 5],
            rematflg: 0,
            endmant: [0; 5],
            bai: 0,
            csnroffst: 0,
            cplba: BA0,
            ba: [BA0; 5],
            lfeba: BA0,
            cplfleak: 0,
            cplsleak: 0,
            cpl: EXP0,
            fbw: [EXP0; 5],
            lfe: EXP0,
            lfsr: 1,
            s: [[0.0; 256]; 5],
            delay: [[0.0; 256]; 5],
            mixed: true,
        }
    }

    /// 처음 상태로 (다른 자리로 건너뛴 뒤)
    pub fn reset(&mut self) {
        self.delay = [[0.0; 256]; 5];
        self.chincpl = 0;
        self.endmant = [0; 5];
        self.lfsr = 1;
        self.mixed = true;
    }

    /// 묶음 하나를 풀어 `out` 에 좌우 번갈아 2 × [`SAMPLES`] 개. 못 푼 자리는 0. 모두 풀었으면 참
    pub fn decode(&mut self, d: &[u8], out: &mut [i16]) -> bool {
        let out = &mut out[..2 * SAMPLES];
        out.fill(0);
        if sync(d).is_none() {
            return false;
        }
        let mut b = Bits { d, at: 6 * 8 };
        self.head(&mut b);
        for o in out.as_chunks_mut::<512>().0 {
            if self.block(&mut b).is_none() || b.at > d.len() * 8 {
                self.delay = [[0.0; 256]; 5];
                return false;
            }
            for (i, o) in o.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                for c in 0..2 {
                    let v = self.s[c][i] * 32768.0;
                    // 가까운 정수로 (`as` 가 넘친 값을 잘라 줌)
                    o[c] = if v < 0.0 { v - 0.5 } else { v + 0.5 } as i16;
                }
            }
        }
        true
    }

    /// 묶음 머리 (`a52_frame`). 두 귀로 섞으면 넘치지 않게 `level` 을 줄임 (`a52_downmix_init`)
    fn head(&mut self, b: &mut Bits<'_>) {
        const CLEV: [f32; 4] = [DB3, DB45, 0.5, DB45];
        const SLEV: [f32; 4] = [DB3, 0.5, 0.0, 0.5];
        self.fscod = usize::from(b.d[4] >> 6);
        self.halfrate = halfrate(b.d[5]);
        self.acmod = b.get(3) as usize;
        if self.acmod == 2 {
            b.get(2);
        }
        if self.acmod & 1 != 0 && self.acmod != 1 {
            self.clev = CLEV[b.get(2) as usize];
        }
        if self.acmod & 4 != 0 {
            self.slev = SLEV[b.get(2) as usize];
        }
        self.lfeon = b.bit();
        let (c, s) = (self.clev, self.slev);
        // 2 를 곱하는 것은 되돌림 셈의 크기 차이
        self.level = 2.0
            / match self.acmod {
                3 => 1.0 + c,
                4 => 1.0 + s * DB3,
                5 => 1.0 + c + s * DB3,
                6 => 1.0 + s,
                7 => 1.0 + c + s,
                _ => 1.0,
            };
        self.dynrng = self.level;
        self.cplba.delta = NO_DELTA;
        for a in &mut self.ba {
            a.delta = NO_DELTA;
        }
        for _ in 0..if self.acmod == 0 { 2 } else { 1 } {
            b.get(5);
            for n in [8, 8, 7] {
                if b.bit() {
                    b.get(n);
                }
            }
        }
        b.get(2);
        for _ in 0..2 {
            if b.bit() {
                b.get(14);
            }
        }
        if b.bit() {
            let n = b.get(6) + 1;
            b.at += 8 * n as usize;
        }
    }

    fn exponents(b: &mut Bits<'_>, strategy: u32, groups: usize, first: u8, dest: &mut [u8]) -> Option<()> {
        let mut e = i32::from(first);
        let rep = 1usize << (strategy - 1);
        let mut at = 0;
        for _ in 0..groups {
            let c = b.get(7) as i32;
            if c >= 125 {
                return None;
            }
            for d in [c / 25, c / 5 % 5, c % 5] {
                e += d - 2;
                if !(0..=24).contains(&e) {
                    return None;
                }
                dest.get_mut(at..at + rep)?.fill(e as u8);
                at += rep;
            }
        }
        Some(())
    }

    fn delta(b: &mut Bits<'_>, t: &mut [i8; 50]) -> Option<()> {
        t.fill(0);
        let mut j = 0;
        for _ in 0..=b.get(3) {
            j += b.get(5) as usize;
            let len = b.get(4) as usize;
            let v = b.get(3) as i8;
            if len == 0 {
                continue;
            }
            if j + len >= 50 {
                return None;
            }
            t[j..j + len].fill(v - if v >= 4 { 3 } else { 4 });
            j += len;
        }
        Some(())
    }

    /// 자리마다 비트 수 (`a52_bit_allocate`)
    fn allocate(&self, ba: &Ba, bndstart: usize, start: usize, end: usize, leak: (i32, i32), x: &mut Exp) {
        const SLOW: [i32; 4] = [0x540, 0x4D8, 0x478, 0x410];
        const KNEE: [i32; 4] = [0xC00, 0x500, 0x300, 0x100];
        const FLOOR: [i32; 8] = [0x910, 0x950, 0x990, 0x9D0, 0xA10, 0xA90, 0xB10, 0x1400];
        let bai = self.bai as usize;
        let hr = self.halfrate;
        let fdecay = (63 + 20 * ((bai >> 7) & 3) as i32) >> hr;
        let fgain = 128 + 128 * (ba.bai & 7) as i32;
        let sdecay = (15 + 2 * (bai >> 9) as i32) >> hr;
        let sgain = SLOW[(bai >> 5) & 3];
        let knee = KNEE[(bai >> 3) & 3];
        let hth = &HTH[self.fscod.min(2)];
        let floor = FLOOR[bai & 7];
        let snr = 960 - 64 * self.csnroffst as i32 - 4 * (ba.bai >> 3) as i32 + floor;
        let floor = floor >> 5;
        let (mut fast, mut slow) = leak;
        let bits = |psd: i32, mut mask: i32, band: usize, e: u8| {
            if psd > knee {
                mask -= (psd - knee) >> 2;
            }
            mask = mask.min(hth[(band >> hr).min(49)]);
            mask -= snr + if ba.delta == NO_DELTA { 0 } else { 128 * i32::from(ba.deltba[band.min(49)]) };
            mask = if mask > 0 { 0 } else { -mask >> 5 } - floor;
            BAP[(156 + mask + 4 * i32::from(e)).clamp(0, 304) as usize]
        };
        let (mut i, mut j) = (bndstart, start);
        if start == 0 {
            let mut low = 0;
            let next = |i: usize, x: &Exp, low: &mut i32, hit: i32| {
                let (a, n) = (x.exp[i], x.exp[i + 1]);
                if i32::from(n) == i32::from(a) - 2 {
                    *low = hit;
                } else if *low != 0 && n > a {
                    *low -= 64;
                }
            };
            loop {
                if i + 1 < end {
                    next(i, x, &mut low, 384);
                }
                let psd = 128 * i32::from(x.exp[i]);
                x.bap[i] = bits(psd, psd + fgain + low, i, x.exp[i]);
                (fast, slow) = (psd + fgain, psd + sgain);
                i += 1;
                if !(i < 3 || (i < 7 && x.exp[i] > x.exp[i - 1])) {
                    break;
                }
            }
            let mut one = |i: usize, low: i32, x: &mut Exp| {
                let psd = 128 * i32::from(x.exp[i]);
                fast = (fast + fdecay).min(psd + fgain);
                slow = (slow + sdecay).min(psd + sgain);
                x.bap[i] = bits(psd, (fast + low).min(slow), i, x.exp[i]);
            };
            while i < 7 {
                if i + 1 < end {
                    next(i, x, &mut low, 384);
                }
                one(i, low, x);
                i += 1;
            }
            if end == 7 {
                return;
            }
            while i < 20 {
                next(i, x, &mut low, 320);
                one(i, low, x);
                i += 1;
            }
            while low > 128 {
                low -= 128;
                one(i, low, x);
                i += 1;
            }
            j = i;
        }
        while j < end {
            let from = j;
            let to = usize::from(BND[(i - 20).min(29)]).min(end).max(from + 1);
            let mut psd = 128 * i32::from(x.exp[j]);
            for k in from + 1..to {
                let n = 128 * i32::from(x.exp[k]);
                let d = n - psd;
                let la = |v: i32| i32::from(LA.get(v as usize >> 1).copied().unwrap_or(0));
                match d >> 9 {
                    ..-1 => psd = n,
                    -1 => psd = n + la(-d),
                    0 => psd += la(d),
                    _ => {}
                }
            }
            fast = (fast + fdecay).min(psd + fgain);
            slow = (slow + sdecay).min(psd + sgain);
            for k in from..to {
                x.bap[k] = bits(psd, fast.min(slow), i, x.exp[k]);
            }
            i += 1;
            j = to;
        }
    }

    fn dither(&mut self) -> f32 {
        self.lfsr = DITHER[usize::from(self.lfsr >> 8)] ^ (self.lfsr << 8);
        f32::from(self.lfsr as i16)
    }

    /// 소리길 `c` 의 값들 (`coeff_get`)
    fn coeffs(&mut self, b: &mut Bits<'_>, q: &mut Quant, c: usize, level: f32, dither: bool) {
        for i in 0..self.endmant[c] {
            let (e, bap) = (usize::from(self.fbw[c].exp[i]), self.fbw[c].bap[i]);
            let v = if bap != 0 {
                q.get(b, bap)
            } else if dither {
                self.dither() * DB3
            } else {
                0.0
            };
            self.s[c][i] = v * (scale(e) * level);
        }
    }

    /// 높은 소리를 함께 쓰는 소리길들 (`coeff_get_coupling`)
    fn coupling(&mut self, b: &mut Bits<'_>, q: &mut Quant, n: usize, coeff: &[f32; 5], dith: &[bool; 5]) {
        let mut strc = self.cplbndstrc;
        let (mut i, mut bnd) = (self.cplstrtmant, 0);
        while i < self.cplendmant {
            let mut to = i + 12;
            while strc & 1 != 0 {
                strc >>= 1;
                to += 12;
            }
            strc >>= 1;
            let co: [f32; 5] = core::array::from_fn(|c| self.cplco[c][bnd.min(17)] * coeff[c]);
            bnd += 1;
            for k in i..to.min(256) {
                let (sc, bap) = (scale(usize::from(self.cpl.exp[k])), self.cpl.bap[k]);
                let v = if bap != 0 { q.get(b, bap) * sc } else { DB3 * sc };
                for c in 0..n {
                    if self.chincpl >> c & 1 != 0 {
                        self.s[c][k] = if bap != 0 {
                            v * co[c]
                        } else if dith[c] {
                            v * co[c] * self.dither()
                        } else {
                            0.0
                        };
                    }
                }
            }
            i = to;
        }
    }

    /// 256 표본 (`a52_block`)
    fn block(&mut self, b: &mut Bits<'_>) -> Option<()> {
        const REMATRIX: [usize; 4] = [25, 37, 61, 253];
        let n = NCH[self.acmod];
        let mut blksw = [false; 5];
        let mut dith = [false; 5];
        for v in &mut blksw[..n] {
            *v = b.bit();
        }
        for v in &mut dith[..n] {
            *v = b.bit();
        }
        for _ in 0..if self.acmod == 0 { 2 } else { 1 } {
            if b.bit() {
                let d = b.signed(8);
                self.dynrng = self.level * (((d & 0x1F) | 0x20) << 13) as f32 * scale((3 - (d >> 5)) as usize);
            }
        }
        if b.bit() {
            self.chincpl = 0;
            if b.bit() {
                const BNDTAB: [u8; 16] = [31, 35, 37, 39, 41, 42, 43, 44, 45, 45, 46, 46, 47, 47, 48, 48];
                for i in 0..n {
                    self.chincpl |= b.get(1) << i;
                }
                match self.acmod {
                    0 | 1 => return None,
                    2 => self.phsflginu = b.bit(),
                    _ => {}
                }
                let beg = b.get(4) as usize;
                let end = b.get(4) as usize;
                let sub = (end + 3).checked_sub(beg)?;
                self.ncplbnd = sub;
                self.cplstrtbnd = usize::from(BNDTAB[beg]);
                self.cplstrtmant = beg * 12 + 37;
                self.cplendmant = end * 12 + 73;
                self.cplbndstrc = 0;
                for i in 0..sub.saturating_sub(1) {
                    if b.bit() {
                        self.cplbndstrc |= 1 << i;
                        self.ncplbnd -= 1;
                    }
                }
            }
        }
        if self.chincpl != 0 {
            let mut any = false;
            for i in 0..n {
                if self.chincpl >> i & 1 != 0 && b.bit() {
                    any = true;
                    let mst = 3 * b.get(2) as usize;
                    for j in 0..self.ncplbnd {
                        let e = b.get(4) as usize;
                        let m = b.get(4);
                        let m = if e == 15 { m << 14 } else { (m | 0x10) << 13 };
                        self.cplco[i][j] = m as f32 * scale(e + mst);
                    }
                }
            }
            if self.acmod == 2 && self.phsflginu && any {
                for j in 0..self.ncplbnd {
                    if b.bit() {
                        self.cplco[1][j] = -self.cplco[1][j];
                    }
                }
            }
        }
        if self.acmod == 2 && b.bit() {
            self.rematflg = 0;
            let end = if self.chincpl != 0 { self.cplstrtmant } else { 253 };
            for (i, &r) in REMATRIX.iter().enumerate() {
                self.rematflg |= b.get(1) << i;
                if r >= end {
                    break;
                }
            }
        }
        let cplexp = if self.chincpl != 0 { b.get(2) } else { 0 };
        let mut chexp = [0; 5];
        for v in &mut chexp[..n] {
            *v = b.get(2);
        }
        let lfeexp = if self.lfeon { b.get(1) } else { 0 };
        for i in 0..n {
            if chexp[i] != 0 {
                self.endmant[i] = if self.chincpl >> i & 1 != 0 {
                    self.cplstrtmant
                } else {
                    let c = b.get(6) as usize;
                    if c > 60 {
                        return None;
                    }
                    c * 3 + 73
                };
            }
        }
        // 다시 셈할 것: 비트 0~4 소리길, 5 저음, 6 함께 쓰는 높은 소리
        let mut again = 0u32;
        if cplexp != 0 {
            again = 64;
            let groups = (self.cplendmant - self.cplstrtmant) / (3 << (cplexp - 1));
            let first = (b.get(4) << 1) as u8;
            Self::exponents(b, cplexp, groups, first, &mut self.cpl.exp[self.cplstrtmant..])?;
        }
        for i in 0..n {
            if chexp[i] != 0 {
                again |= 1 << i;
                let size = 3 << (chexp[i] - 1);
                let first = b.get(4) as u8;
                self.fbw[i].exp[0] = first;
                Self::exponents(b, chexp[i], (self.endmant[i] + size - 4) / size, first, &mut self.fbw[i].exp[1..])?;
                b.get(2);
            }
        }
        if lfeexp != 0 {
            again |= 32;
            let first = b.get(4) as u8;
            self.lfe.exp[0] = first;
            Self::exponents(b, lfeexp, 2, first, &mut self.lfe.exp[1..])?;
        }
        if b.bit() {
            again = !0;
            self.bai = b.get(11);
        }
        if b.bit() {
            again = !0;
            self.csnroffst = b.get(6);
            if self.chincpl != 0 {
                self.cplba.bai = b.get(7);
            }
            for a in &mut self.ba[..n] {
                a.bai = b.get(7);
            }
            if self.lfeon {
                self.lfeba.bai = b.get(7);
            }
        }
        if self.chincpl != 0 && b.bit() {
            again |= 64;
            self.cplfleak = 9 - b.get(3) as i32;
            self.cplsleak = 9 - b.get(3) as i32;
        }
        if b.bit() {
            again = !0;
            if self.chincpl != 0 {
                self.cplba.delta = b.get(2);
            }
            for a in &mut self.ba[..n] {
                a.delta = b.get(2);
            }
            if self.chincpl != 0 && self.cplba.delta == NEW_DELTA {
                Self::delta(b, &mut self.cplba.deltba)?;
            }
            for a in &mut self.ba[..n] {
                if a.delta == NEW_DELTA {
                    Self::delta(b, &mut a.deltba)?;
                }
            }
        }
        if again != 0 {
            let none = self.csnroffst == 0 && !(self.chincpl != 0 && self.cplba.bai >> 3 != 0) && !(self.lfeon && self.lfeba.bai >> 3 != 0) && self.ba[..n].iter().all(|a| a.bai >> 3 == 0);
            if none {
                self.cpl.bap.fill(0);
                self.lfe.bap.fill(0);
                for x in &mut self.fbw[..n] {
                    x.bap.fill(0);
                }
            } else {
                if self.chincpl != 0 && again & 64 != 0 {
                    let mut x = self.cpl;
                    self.allocate(&self.cplba, self.cplstrtbnd, self.cplstrtmant, self.cplendmant, (self.cplfleak << 8, self.cplsleak << 8), &mut x);
                    self.cpl.bap = x.bap;
                }
                for i in 0..n {
                    if again >> i & 1 != 0 {
                        let mut x = self.fbw[i];
                        self.allocate(&self.ba[i], 0, 0, self.endmant[i], (0, 0), &mut x);
                        self.fbw[i].bap = x.bap;
                    }
                }
                if self.lfeon && again & 32 != 0 {
                    let mut x = self.lfe;
                    self.lfeba.delta = NO_DELTA;
                    self.allocate(&self.lfeba, 0, 0, 7, (0, 0), &mut x);
                    self.lfe.bap = x.bap;
                }
            }
        }
        if b.bit() {
            b.at += 8 * b.get(9) as usize;
        }

        let l = self.dynrng;
        let (c, s) = (l * self.clev, l * self.slev);
        let coeff = match self.acmod {
            3 => [l, c, l, l, l],
            4 => [l, l, s * DB3, 0.0, 0.0],
            5 => [l, c, l, s * DB3, 0.0],
            6 => [l, l, s, s, 0.0],
            7 => [l, c, l, s, s],
            _ => [l; 5],
        };
        let mut q = Quant::default();
        let mut coupled = false;
        for i in 0..n {
            self.coeffs(b, &mut q, i, coeff[i], dith[i]);
            let end = if self.chincpl >> i & 1 != 0 {
                if !coupled {
                    coupled = true;
                    self.coupling(b, &mut q, n, &coeff, &dith);
                }
                self.cplendmant
            } else {
                self.endmant[i]
            };
            self.s[i][end.min(256)..].fill(0.0);
        }
        if self.acmod == 2 {
            let end = self.endmant[0].min(self.endmant[1]);
            let mut j = 13;
            for (i, &r) in REMATRIX.iter().enumerate() {
                if j >= end {
                    break;
                }
                if self.rematflg >> i & 1 != 0 {
                    for k in j..r.min(end) {
                        let (a, z) = (self.s[0][k], self.s[1][k]);
                        self.s[0][k] = a + z;
                        self.s[1][k] = a - z;
                    }
                }
                j = r;
            }
        }
        if self.lfeon {
            // 낮은 울림 소리는 쓰지 않고 지나침
            for i in 0..7 {
                if self.lfe.bap[i] != 0 {
                    q.get(b, self.lfe.bap[i]);
                }
            }
        }

        // 모두 같은 길이의 변환이면 먼저 섞고 둘만 되돌림
        let same = n < 3 || blksw[1..n].iter().all(|&v| v == blksw[0]);
        if same && n != 2 {
            mix(&mut self.s, self.acmod, self.slev);
            if !self.mixed {
                self.mixed = true;
                mix(&mut self.delay, self.acmod, self.slev);
            }
        }
        if !same && self.mixed {
            self.mixed = false;
            split(&mut self.delay, self.acmod);
        }
        for i in 0..if same { 2 } else { n } {
            // 섞은 뒤에는 모두 첫 소리길과 같은 길이
            if blksw[if n == 2 { i } else if same { 0 } else { i }] {
                imdct_256(&mut self.s[i], &mut self.delay[i]);
            } else {
                imdct_512(&mut self.s[i], &mut self.delay[i]);
            }
        }
        if !same {
            mix(&mut self.s, self.acmod, self.slev);
        }
        Some(())
    }
}

/// 여러 소리길을 앞의 둘로 섞음 (`a52_downmix`)
fn mix(s: &mut [[f32; 256]; 5], acmod: usize, slev: f32) {
    let [a, b, c, d, e] = s;
    let back = slev != 0.0;
    for i in 0..256 {
        match acmod {
            1 => b[i] = a[i],
            4 if back => {
                a[i] += c[i];
                b[i] += c[i];
            }
            6 if back => {
                a[i] += c[i];
                b[i] += d[i];
            }
            5 if back => {
                let m = b[i] + d[i];
                a[i] += m;
                b[i] = c[i] + m;
            }
            7 if back => {
                let m = b[i];
                a[i] += m + d[i];
                b[i] = m + c[i] + e[i];
            }
            3 | 5 | 7 => {
                let m = b[i];
                a[i] += m;
                b[i] = c[i] + m;
            }
            _ => {}
        }
    }
}

/// 둘로 섞은 겹침을 다시 소리길마다로 (`a52_upmix`)
fn split(s: &mut [[f32; 256]; 5], acmod: usize) {
    if matches!(acmod, 3 | 5 | 7) {
        s[2] = s[1];
        s[1] = [0.0; 256];
        s[3] = [0.0; 256];
    } else {
        s[2] = [0.0; 256];
        s[3] = [0.0; 256];
    }
    s[4] = [0.0; 256];
}

type C = [f32; 2];

fn f(v: u32) -> f32 {
    f32::from_bits(v)
}

/// 네 갈래를 합치는 셈. `x` = 셋째, `y` = 넷째 갈래에 돌림을 곱한 것
fn fly(buf: &mut [C], n: usize, i: usize, x: C, y: C) {
    let (r, m) = (x[0] + y[0], x[1] + y[1]);
    let (p, q) = (x[1] - y[1], y[0] - x[0]);
    let (a, b) = (buf[i], buf[i + n]);
    buf[i + 2 * n] = [a[0] - r, a[1] - m];
    buf[i + 3 * n] = [b[0] - p, b[1] - q];
    buf[i] = [a[0] + r, a[1] + m];
    buf[i + n] = [b[0] + p, b[1] + q];
}

fn ifft2(b: &mut [C]) {
    let (x, y) = (b[0], b[1]);
    b[0] = [x[0] + y[0], x[1] + y[1]];
    b[1] = [x[0] - y[0], x[1] - y[1]];
}

fn ifft4(b: &mut [C]) {
    let (r1, r2) = (b[0][0] + b[1][0], b[3][0] + b[2][0]);
    let (i1, i2) = (b[0][1] + b[1][1], b[2][1] + b[3][1]);
    let (r3, i3) = (b[0][0] - b[1][0], b[0][1] - b[1][1]);
    let (i4, r4) = (b[2][1] - b[3][1], b[3][0] - b[2][0]);
    b[0] = [r1 + r2, i1 + i2];
    b[2] = [r1 - r2, i1 - i2];
    b[1] = [r3 + i4, i3 + r4];
    b[3] = [r3 - i4, i3 - r4];
}

fn pass(b: &mut [C], roots: &[u32], n: usize) {
    fly(b, n, 0, b[2 * n], b[3 * n]);
    for i in 1..n {
        let (wr, wi) = (f(roots[i - 1]), f(roots[n - 1 - i]));
        let (x, y) = (b[i + 2 * n], b[i + 3 * n]);
        fly(b, n, i, [x[0] * wr + x[1] * wi, x[1] * wr - x[0] * wi], [y[0] * wr - y[1] * wi, y[1] * wr + y[0] * wi]);
    }
}

fn ifft8(b: &mut [C]) {
    ifft4(b);
    ifft2(&mut b[4..]);
    ifft2(&mut b[6..]);
    fly(b, 2, 0, b[4], b[6]);
    let w = f(ROOTS16[1]);
    let (x, y) = (b[5], b[7]);
    fly(b, 2, 1, [(x[0] + x[1]) * w, (x[1] - x[0]) * w], [(y[0] - y[1]) * w, (y[1] + y[0]) * w]);
}

fn ifft16(b: &mut [C]) {
    ifft8(b);
    ifft4(&mut b[8..]);
    ifft4(&mut b[12..]);
    pass(b, &ROOTS16, 4);
}

fn ifft32(b: &mut [C]) {
    ifft16(b);
    ifft8(&mut b[16..]);
    ifft8(&mut b[24..]);
    pass(b, &ROOTS32, 8);
}

fn ifft64(b: &mut [C]) {
    ifft32(b);
    ifft16(&mut b[32..]);
    ifft16(&mut b[48..]);
    pass(b, &ROOTS64, 16);
}

fn ifft128(b: &mut [C]) {
    ifft64(b);
    ifft32(&mut b[64..]);
    ifft32(&mut b[96..]);
    pass(b, &ROOTS128, 32);
}

/// 켤레 곱 두 가지: (a, b) × (r, i)
fn turn(r: f32, i: f32, v: C) -> C {
    [r * v[0] + i * v[1], i * v[0] - r * v[1]]
}

fn imdct_512(data: &mut [f32; 256], delay: &mut [f32; 256]) {
    let mut b = [[0.0; 2]; 128];
    for i in 0..128 {
        let k = usize::from(ORDER[i]);
        let (r, m) = (f(PRE1[2 * i]), f(PRE1[2 * i + 1]));
        b[i] = [m * data[255 - k] + r * data[k], r * data[255 - k] - m * data[k]];
    }
    ifft128(&mut b);
    for i in 0..64 {
        let (r, m) = (f(POST1[2 * i]), f(POST1[2 * i + 1]));
        let a = turn(r, m, b[i]);
        let z = b[127 - i];
        let c = [m * z[0] + r * z[1], r * z[0] - m * z[1]];
        let i = 2 * i;
        let (w1, w2) = (f(WINDOW[i]), f(WINDOW[255 - i]));
        data[i] = delay[i] * w2 - a[0] * w1;
        data[255 - i] = delay[i] * w1 + a[0] * w2;
        delay[i] = a[1];
        let (w1, w2) = (f(WINDOW[i + 1]), f(WINDOW[254 - i]));
        data[i + 1] = delay[i + 1] * w2 + c[0] * w1;
        data[254 - i] = delay[i + 1] * w1 - c[0] * w2;
        delay[i + 1] = c[1];
    }
}

fn imdct_256(data: &mut [f32; 256], delay: &mut [f32; 256]) {
    let mut b1 = [[0.0; 2]; 64];
    let mut b2 = [[0.0; 2]; 64];
    for i in 0..64 {
        let k = usize::from(ORDER[i]);
        let (r, m) = (f(PRE2[2 * i]), f(PRE2[2 * i + 1]));
        b1[i] = [m * data[254 - k] + r * data[k], r * data[254 - k] - m * data[k]];
        b2[i] = [m * data[255 - k] + r * data[k + 1], r * data[255 - k] - m * data[k + 1]];
    }
    ifft64(&mut b1);
    ifft64(&mut b2);
    for i in 0..32 {
        let (r, m) = (f(POST2[2 * i]), f(POST2[2 * i + 1]));
        let a = turn(r, m, b1[i]);
        let c = turn(r, m, b2[i]);
        let two = |z: C| [m * z[0] + r * z[1], r * z[0] - m * z[1]];
        let (b, d) = (two(b1[63 - i]), two(b2[63 - i]));
        let i = 2 * i;
        let w = |k: usize| f(WINDOW[k]);
        let mut put = |x: usize, y: usize, v: f32, next: f32| {
            let (w1, w2) = (w(x), w(y));
            let o = delay[x.min(y)];
            data[x] = o * w2 - v * w1;
            data[y] = o * w1 + v * w2;
            delay[x.min(y)] = next;
        };
        put(i, 255 - i, a[0], c[1]);
        put(128 + i, 127 - i, -a[1], c[0]);
        put(i + 1, 254 - i, b[1], d[0]);
        put(129 + i, 126 - i, -b[0], d[1]);
    }
}


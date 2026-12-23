// made in Kim.T.W. 수정일 : 2026-12-23
//! MPEG-4 Part 2 (XviD·DivX 4/5) 영상 해독기. xvidcore 1.3.7 의 `decoder.c` 와 딸린 파일(GPL-2.0 이상, Copyright (C) 2002-2010 Michael Militzer, Peter Ross, Christoph Lampert 외)을 옮김 — 나온 그림이 원본의 C 판과 점 하나까지 같아야 한다.
//!
//! 화면 안(I)·앞에서(P)·양쪽에서(B)·전체 움직임(S) 그림, 칸마다 네 움직임, 4분의 1 점, MPEG 되돌림 표, 한 조각에 그림이 둘 든 파일(packed)을 푼다.
//! 원본과 다른 점은 깨진 자료일 때뿐이다: 자료가 끝나면 남은 칸을 앞 그림에서 가져온다. 원본처럼 모양 있는 물체(shape)·계층(scalability)은 안 된다.
//!
//! 메모리는 [`Mem`] 으로 빌린다. [`Mpeg4::decode`] 에 AVI 조각 하나를 주면 보일 그림이 나왔는지 돌려주고, [`Mpeg4::picture`] 가 그 그림이다.
//! B 그림이 있는 파일은 그림이 한 조각 늦게 나온다 ([`Mpeg4::lags`]).

#![allow(clippy::needless_range_loop)] // 원본의 반복 모양을 그대로 따름

mod bits;
mod recon;
mod tables;

use bits::Bits;
use recon::{Gmc, Layout, add, half_pel, idct, put, quarter_pel, set_edges};
use tables::{QUANT_INTER, QUANT_INTRA};

/// 움직임 (반 점 또는 4분의 1 점)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mv {
    x: i16,
    y: i16,
}

impl Mv {
    fn new(x: i32, y: i32) -> Self {
        let c = |v: i32| v.clamp(-32768, 32767) as i16;
        Self { x: c(x), y: c(y) }
    }
    fn xy(self) -> (i32, i32) {
        (i32::from(self.x), i32::from(self.y))
    }
}

/// 칸(16×16 점) 하나의 정보
#[derive(Clone, Copy, Debug, Default)]
pub struct Mb {
    mvs: [Mv; 4],
    /// 두 필드 움직임의 평균
    avg: Mv,
    mode: u8,
    quant: u8,
    field_dct: bool,
    field_pred: bool,
    field_top: bool,
    field_bot: bool,
}

/// 칸 하나의 짐작 값: 8×8 칸마다 평균값과 첫 줄·첫 열
pub type Pred = [[i16; 15]; 6];

const INTER: u8 = 0;
const INTER_Q: u8 = 1;
const INTER4V: u8 = 2;
const INTRA: u8 = 3;
const INTRA_Q: u8 = 4;
const NOT_CODED: u8 = 16;
const NOT_CODED_GMC: u8 = 17;

const I_VOP: u32 = 0;
const P_VOP: u32 = 1;
const B_VOP: u32 = 2;
const S_VOP: u32 = 3;

const DQUANT: [i32; 4] = [-1, -2, 1, 2];
const DC_THRESHOLD: [i32; 8] = [32, 13, 15, 17, 19, 21, 23, 1];
const ROUND_76: [i32; 16] = [0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1];
const ROUND_79: [i32; 4] = [0, 1, 0, 0];

/// 빌리는 메모리
pub struct Mem<'a> {
    /// 그림 석 장 ([`pix_bytes`])
    pub pix: &'a mut [u8],
    /// 칸 수의 두 배
    pub mbs: &'a mut [Mb],
    /// 칸 수
    pub pred: &'a mut [Pred],
}

/// 가로·세로 점 수에 드는 그림 자리의 바이트 수
pub fn pix_bytes(w: usize, h: usize) -> usize {
    3 * Layout::new(w.div_ceil(16), h.div_ceil(16)).bytes
}

/// 그림 하나: 세 면(밝기, 색 둘)과 줄 간격 (색은 반)
#[derive(Debug)]
pub struct Picture<'p> {
    pub planes: [&'p [u8]; 3],
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}

/// 머리에서 읽은 것
#[derive(Clone, Debug)]
struct Head {
    w: usize,
    h: usize,
    mbw: usize,
    mbh: usize,
    lay: Layout,
    ver_id: u32,
    low_delay: bool,
    shape: u32,
    time_inc_res: i64,
    time_inc_bits: u32,
    interlacing: bool,
    alt_scan: bool,
    /// 0 없음, 1 멈춘 바탕, 2 전체 움직임
    sprite: u32,
    sprite_points: u32,
    sprite_acc: u32,
    quant_bits: u32,
    quant_type: bool,
    intra: [u8; 64],
    inter: [u8; 64],
    qpel: bool,
    newpred: bool,
    reduced: bool,
    /// 그림마다 건너뛸 셈 정보 (`ESTIMATION`): 있음 비트. 꺼져 있으면 `None`
    estimation: Option<(u32, u32)>,
    /// xvid 판 번호 (옛 판의 버릇을 맞추는 데 씀)
    bs_version: u32,
    packed: bool,
    // 시각 (B 그림의 비율)
    time_base: i64,
    last_time_base: i64,
    last_non_b: i64,
    time_pp: i64,
    time_bp: i64,
}

/// 그림 하나의 머리
#[derive(Clone, Copy, Debug, Default)]
struct Vop {
    kind: u32,
    coded: bool,
    rounding: u16,
    quant: i32,
    fcode_f: u32,
    fcode_b: u32,
    dc_threshold: i32,
    warp: [(i32, i32); 4],
}

enum Found {
    /// 더 없음 (또는 못 푸는 것)
    Nothing,
    /// 새 크기
    Resize(usize, usize),
    Vol,
    Vop(Vop),
}

// 셈 정보의 비트 (`ESTIMATION` 의 이름 차례)
const E_SHAPE: u32 = 0x3F; // opaque, transparent, intra_cae, inter_cae, no_update, upsampling
const E_INTRA: u32 = 1 << 6;
const E_INTER: u32 = 1 << 7;
const E_INTER4V: u32 = 1 << 8;
const E_NOT_CODED: u32 = 1 << 9;
const E_DCT: u32 = 0xF << 10; // dct_coefs, dct_lines, vlc_symbols, vlc_bits
const E_APM: u32 = 1 << 14;
const E_NPM: u32 = 1 << 15;
const E_INTERPOLATE: u32 = 1 << 16;
const E_FORWBACK: u32 = 1 << 17;
const E_HALFPEL: u32 = 3 << 18; // halfpel2, halfpel4
const E_SADCT: u32 = 1 << 20;
const E_QPEL: u32 = 1 << 21;

fn bit_len(v: usize) -> u32 {
    usize::BITS - v.leading_zeros()
}

/// `s` 앞의 십진수와 나머지
fn number(s: &[u8]) -> Option<(u32, &[u8])> {
    let n = s.iter().take_while(|c| c.is_ascii_digit()).count();
    let v = s[..n].iter().fold(0u32, |a, c| a.saturating_mul(10).saturating_add(u32::from(c - b'0')));
    (n > 0).then_some((v, &s[n..]))
}

impl Head {
    fn new(xvid: bool) -> Self {
        Self {
            w: 0,
            h: 0,
            mbw: 0,
            mbh: 0,
            lay: Layout::default(),
            ver_id: 1,
            low_delay: false,
            shape: 0,
            time_inc_res: 1,
            time_inc_bits: 0,
            interlacing: false,
            alt_scan: false,
            sprite: 0,
            sprite_points: 0,
            sprite_acc: 0,
            quant_bits: 5,
            quant_type: false,
            intra: QUANT_INTRA,
            inter: QUANT_INTER,
            qpel: false,
            newpred: false,
            reduced: false,
            estimation: None,
            bs_version: if xvid { 0 } else { 0xFFFF },
            packed: false,
            time_base: 0,
            last_time_base: 0,
            last_non_b: 0,
            time_pp: 0,
            time_bp: 0,
        }
    }

    /// 만든 프로그램 이름에서 판 번호와 "한 조각에 그림 둘" 표시를 알아냄
    fn user_data(&mut self, b: &mut Bits<'_>) {
        let mut t = [0u8; 256];
        t[0] = b.show(8) as u8;
        let mut n = 1;
        while n < 255 {
            t[n] = b.show(16) as u8;
            if t[n] == 0 {
                break;
            }
            b.skip(8);
            n += 1;
        }
        let s = &t[..n];
        if let Some((v, _)) = s.strip_prefix(b"XviD").and_then(number) {
            self.bs_version = v;
        }
        let build = s.strip_prefix(b"DivX").and_then(number).and_then(|(_, r)| number(r.strip_prefix(b"Build").or_else(|| r.strip_prefix(b"b"))?));
        if let Some((build, r)) = build {
            self.packed = r.first() == Some(&b'p');
            if self.bs_version == 0 && build > 0 && build != 1393 {
                self.bs_version = 0xFFFF; // xvid 라고 적혔지만 다른 프로그램이 만든 것
            }
        }
    }

    fn read_estimation(b: &mut Bits<'_>) -> (u32, u32) {
        let method = b.get(2);
        let mut e = 0;
        if method < 2 {
            if !b.bit() {
                for i in 0..6 {
                    e |= b.get(1) << i;
                }
            }
            if !b.bit() {
                for f in [E_INTRA, E_INTER, E_INTER4V, E_NOT_CODED] {
                    e |= b.get(1) * f;
                }
            }
        }
        b.skip(1);
        if !b.bit() {
            for i in 0..4 {
                e |= b.get(1) << (10 + i);
            }
        }
        if !b.bit() {
            for f in [E_APM, E_NPM, E_INTERPOLATE, E_FORWBACK, 1 << 18, 1 << 19] {
                e |= b.get(1) * f;
            }
        }
        b.skip(1);
        if method == 1 && !b.bit() {
            e |= b.get(1) * E_SADCT;
            e |= b.get(1) * E_QPEL;
        }
        (method, e)
    }

    fn skip_estimation(&self, b: &mut Bits<'_>, kind: u32) {
        let Some((method, e)) = self.estimation else { return };
        if method > 1 {
            return;
        }
        let common = E_SHAPE | E_INTRA | E_NOT_CODED | E_DCT | E_SADCT;
        let motion = E_INTER | E_INTER4V | E_APM | E_NPM | E_FORWBACK | E_HALFPEL;
        let used = match kind {
            I_VOP => common,
            P_VOP => common | motion | E_QPEL,
            B_VOP => common | motion | E_QPEL | E_INTERPOLATE,
            _ if self.sprite == 1 => (common & !(E_SHAPE | E_SADCT)) | motion | E_INTERPOLATE,
            _ => 0,
        };
        b.skip(8 * (e & used).count_ones());
    }

    /// 다음 머리까지 읽음 (`BitstreamReadHeaders`)
    fn next(&mut self, b: &mut Bits<'_>) -> Found {
        while b.has_bytes(4) {
            b.align();
            let code = b.show(32);
            match code {
                0x1B0 => b.skip(40),
                0x1B1 => b.skip(32),
                0x1B5 => {
                    b.skip(32);
                    self.ver_id = 1;
                    if b.bit() {
                        self.ver_id = b.get(4);
                        b.skip(3);
                    }
                    if b.get(4) != 1 {
                        return Found::Nothing;
                    }
                    if b.bit() {
                        b.skip(4);
                        if b.bit() {
                            b.skip(24);
                        }
                    }
                }
                0x100..=0x11F => b.skip(32),
                0x120..=0x12F => {
                    b.skip(32);
                    return self.vol(b);
                }
                0x1B3 => b.skip(32 + 20),
                0x1B6 => {
                    b.skip(32);
                    return Found::Vop(self.vop(b));
                }
                0x1B2 => {
                    b.skip(32);
                    self.user_data(b);
                }
                _ => b.skip(8),
            }
        }
        Found::Nothing
    }

    fn vol(&mut self, b: &mut Bits<'_>) -> Found {
        b.skip(9);
        let ver = if b.bit() {
            let v = b.get(4);
            b.skip(3);
            v
        } else {
            self.ver_id
        };
        if b.get(4) == 15 {
            b.skip(16); // 점 비율
        }
        if b.bit() {
            b.skip(2);
            self.low_delay = b.bit();
            if b.bit() {
                b.skip(15 + 1 + 15 + 1 + 15 + 1 + 3 + 11 + 1 + 15 + 1);
            }
        } else {
            self.low_delay = false;
        }
        self.shape = b.get(2);
        if self.shape == 3 && ver != 1 {
            b.skip(4);
        }
        b.skip(1);
        self.time_inc_res = i64::from(b.get(16));
        self.time_inc_bits = if self.time_inc_res > 0 { bit_len(self.time_inc_res as usize - 1).max(1) } else { 1 };
        b.skip(1);
        if b.bit() {
            b.skip(self.time_inc_bits);
        }
        if self.shape != 0 {
            return Found::Nothing; // 모양 있는 물체는 원본도 못 푼다
        }
        b.skip(1);
        let w = b.get(13) as usize;
        b.skip(1);
        let h = b.get(13) as usize;
        b.skip(1);
        self.interlacing = b.bit();
        b.skip(1);
        self.sprite = b.get(if ver == 1 { 1 } else { 2 });
        if self.sprite == 1 || self.sprite == 2 {
            if self.sprite != 2 {
                b.skip(4 * 14);
            }
            self.sprite_points = b.get(6);
            self.sprite_acc = b.get(2);
            b.skip(1);
            if self.sprite != 2 {
                b.skip(1);
            }
        }
        self.quant_bits = 5;
        if b.bit() {
            self.quant_bits = b.get(4);
            b.skip(4);
        }
        self.quant_type = b.bit();
        if self.quant_type {
            self.intra = if b.bit() { b.matrix() } else { QUANT_INTRA };
            self.inter = if b.bit() { b.matrix() } else { QUANT_INTER };
        }
        self.qpel = ver != 1 && b.bit();
        self.estimation = if b.bit() { None } else { Some(Self::read_estimation(b)) };
        b.skip(1);
        if b.bit() {
            b.skip(1);
        }
        (self.newpred, self.reduced) = (false, false);
        if ver != 1 {
            self.newpred = b.bit();
            if self.newpred {
                b.skip(3);
            }
            self.reduced = b.bit();
        }
        if b.bit() {
            return Found::Nothing; // 계층 부호
        }
        if w > 0 && h > 0 && (w, h) != (self.w, self.h) { Found::Resize(w, h) } else { Found::Vol }
    }

    fn vop(&mut self, b: &mut Bits<'_>) -> Vop {
        let mut v = Vop { kind: b.get(2), quant: 2, fcode_f: 1, fcode_b: 1, ..Vop::default() };
        let mut secs = 0i64;
        while b.bit() {
            secs += 1;
        }
        b.skip(1);
        let inc = i64::from(b.get(self.time_inc_bits));
        if v.kind != B_VOP {
            self.last_time_base = self.time_base;
            self.time_base += secs;
            let t = self.time_base * self.time_inc_res + inc;
            self.time_pp = t - self.last_non_b;
            self.last_non_b = t;
        } else {
            let t = (self.last_time_base + secs) * self.time_inc_res + inc;
            self.time_bp = self.time_pp - (self.last_non_b - t);
        }
        if self.time_pp <= 0 {
            self.time_pp = 1;
        }
        b.skip(1);
        v.coded = b.bit();
        if !v.coded {
            return v;
        }
        if self.newpred {
            let n = (self.time_inc_bits + 3).min(15);
            b.skip(n);
            if b.bit() {
                b.skip(n);
            }
            b.skip(1);
        }
        if v.kind == P_VOP || (v.kind == S_VOP && self.sprite == 2) {
            v.rounding = b.get(1) as u16;
        }
        if self.reduced && v.kind <= P_VOP {
            b.skip(1);
        }
        self.skip_estimation(b, v.kind);
        v.dc_threshold = DC_THRESHOLD[b.get(3) as usize];
        self.alt_scan = false;
        if self.interlacing {
            b.skip(1);
            self.alt_scan = b.bit();
        }
        if (self.sprite == 1 || self.sprite == 2) && v.kind == S_VOP {
            for i in 0..self.sprite_points.min(4) as usize {
                let mut one = || {
                    let n = b.sprite_len();
                    let mut x = b.get(n) as i32;
                    if n > 0 && x >> (n - 1) == 0 {
                        x = -(x ^ ((1 << n) - 1));
                    }
                    b.skip(1);
                    x
                };
                v.warp[i] = (one(), one());
            }
        }
        v.quant = (b.get(self.quant_bits) as i32).clamp(1, 31);
        if v.kind != I_VOP {
            v.fcode_f = b.get(3).max(1);
        }
        if v.kind == B_VOP {
            v.fcode_b = b.get(3).max(1);
        }
        v
    }

    /// 다시 맞춤 묶음의 머리 (`read_video_packet_header`): 다음 칸 번호
    fn packet(&self, b: &mut Bits<'_>, add: u32, v: &mut Vop) -> usize {
        b.skip(b.to_byte());
        b.skip(17 + add);
        let mb = b.get(bit_len(self.mbw * self.mbh - 1)) as usize;
        v.quant = (b.get(self.quant_bits) as i32).clamp(1, 31);
        if b.bit() {
            while b.bit() {}
            b.skip(1 + self.time_inc_bits + 1);
            let kind = b.get(2);
            v.dc_threshold = DC_THRESHOLD[b.get(3) as usize];
            if self.reduced && kind <= P_VOP {
                b.skip(1);
            }
            if kind != I_VOP && v.kind != I_VOP {
                v.fcode_f = b.get(3).max(1);
            }
            if kind == B_VOP && v.kind == B_VOP {
                v.fcode_b = b.get(3).max(1);
            }
        }
        if self.newpred {
            let n = (self.time_inc_bits + 3).min(15);
            b.skip(n);
            if b.bit() {
                b.skip(n);
            }
            b.skip(1);
        }
        mb
    }
}

fn dc_scaler(q: i32, lum: bool) -> i32 {
    match q {
        ..5 => 8,
        5..25 if !lum => (q + 13) / 2,
        5..9 => 2 * q,
        9..25 => q + 8,
        _ if lum => 2 * q - 16,
        _ => q - 6,
    }
}

fn div_div(a: i32, b: i32) -> i32 {
    if a > 0 { (a + (b >> 1)) / b } else { (a - (b >> 1)) / b }
}

/// 한 그림을 푸는 동안 쥐는 것
struct Work<'f> {
    h: &'f Head,
    cur: &'f mut [u8],
    /// 앞뒤 기준 그림 (`refn[0]` 가 나중 것)
    refs: [&'f [u8]; 2],
    mbs: &'f mut [Mb],
    last: &'f [Mb],
    pred: &'f mut [Pred],
}

impl Work<'_> {
    /// 면 `p` 에서 칸 (x, y) 의 자리
    fn at(&self, p: usize, x: usize, y: usize) -> usize {
        let l = &self.h.lay;
        if p == 0 { l.org[0] + y * 16 * l.stride + x * 16 } else { l.org[p] + y * 8 * (l.stride / 2) + x * 8 }
    }

    /// 짐작할 평균값·첫 줄(열)과 그 방향 (1 위에서, 2 왼쪽에서) (`predict_acdc`)
    fn predict_acdc(&self, x: usize, y: usize, blk: usize, quant: i32, scaler: i32, bound: usize) -> (usize, [i16; 8]) {
        const NONE: [i16; 15] = [1024, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let w = self.h.mbw;
        let pos = y * w + x;
        let near = |ok: bool, i: usize| {
            let i = pos.wrapping_sub(i);
            (ok && matches!(self.mbs[i].mode, INTRA | INTRA_Q)).then(|| (&self.pred[i], i32::from(self.mbs[i].quant)))
        };
        let left = near(x > 0 && pos > bound, 1);
        let top = near(pos >= bound + w, w);
        let diag = near(x > 0 && pos > bound + w, w + 1);
        let cur = &self.pred[pos];
        fn of(m: Option<(&Pred, i32)>, b: usize, q: i32) -> (&[i16; 15], i32) {
            m.map_or((&NONE, q), |(p, mq)| (&p[b], mq))
        }
        let here = Some((cur, quant));
        let ((l, lq), (t, tq), (d, _)) = match blk {
            0 => (of(left, 1, quant), of(top, 2, quant), of(diag, 3, quant)),
            1 => (of(here, 0, quant), of(top, 3, quant), of(top, 2, quant)),
            2 => (of(left, 3, quant), of(here, 0, quant), of(left, 1, quant)),
            3 => (of(here, 2, quant), of(here, 1, quant), of(here, 0, quant)),
            _ => (of(left, blk, quant), of(top, blk, quant), of(diag, blk, quant)),
        };
        let v = |i: usize, a: &[i16; 15]| i32::from(a[i]);
        let mut out = [0i16; 8];
        let up = (v(0, l) - v(0, d)).abs() < (v(0, d) - v(0, t)).abs();
        let (src, q, off) = if up { (t, tq, 0) } else { (l, lq, 7) };
        out[0] = div_div(v(0, src), scaler) as i16;
        for i in 1..8 {
            let c = v(i + off, src);
            out[i] = if c != 0 { div_div(c * q, quant) as i16 } else { 0 };
        }
        (if up { 1 } else { 2 }, out)
    }

    /// 화면 안 칸 (`decoder_mbintra`)
    #[allow(clippy::too_many_arguments)]
    fn intra(&mut self, b: &mut Bits<'_>, x: usize, y: usize, acpred: bool, cbp: i32, v: &Vop, bound: usize) {
        let h = self.h;
        let pos = y * h.mbw + x;
        let m = self.mbs[pos];
        let q = i32::from(m.quant).max(1);
        let st = h.lay.stride;
        let field = h.interlacing && m.field_dct;
        for i in 0..6 {
            let scaler = dc_scaler(q, i < 4);
            let (mut dir, pr) = self.predict_acdc(x, y, i, q, scaler, bound);
            if !acpred {
                dir = 0;
            }
            let mut c = [0i16; 64];
            let mut start = 0;
            if v.quant < v.dc_threshold {
                let n = if i < 4 { b.dc_size_lum() } else { b.dc_size_chrom() };
                c[0] = if n > 0 { b.dc_dif(n) as i16 } else { 0 };
                if n > 8 {
                    b.skip(1);
                }
                start = 1;
            }
            if cbp & (1 << (5 - i)) != 0 {
                b.intra_block(&mut c, if h.alt_scan { 2 } else { dir }, start);
            }
            // 짐작을 더하고 다음 칸을 위해 남김 (`add_acdc`)
            let keep = &mut self.pred[pos][i];
            c[0] = c[0].wrapping_add(pr[0]);
            let dc = i32::from(c[0]) * scaler;
            keep[0] = if h.bs_version > 34 { i32::from(dc as i16).clamp(-2048, 2047) as i16 } else { dc as i16 };
            for k in 1..8 {
                match dir {
                    1 => c[k] = c[k].wrapping_add(pr[k]),
                    2 => c[k * 8] = c[k * 8].wrapping_add(pr[k]),
                    _ => {}
                }
                keep[k] = c[k];
                keep[k + 7] = c[k * 8];
            }
            // 되돌림
            let add = if q & 1 != 0 { q } else { q - 1 };
            for (k, c) in c.iter_mut().enumerate().skip(1) {
                let a = i32::from(*c);
                if a != 0 {
                    let u = if h.quant_type { (a.abs() * i32::from(h.intra[k]) * q) >> 3 } else { 2 * q * a.abs() + add };
                    *c = if a < 0 { (-u).max(-2048) } else { u.min(2047) } as i16;
                }
            }
            c[0] = dc.clamp(-2048, 2047) as i16;
            idct(&mut c);
            let (at, s) = self.block(x, y, i, field, st);
            put(self.cur, at, s, &c);
        }
    }

    /// 8×8 칸 `i` 의 자리와 줄 간격
    fn block(&self, x: usize, y: usize, i: usize, field: bool, st: usize) -> (usize, usize) {
        if i >= 4 {
            return (self.at(i - 3, x, y), st / 2);
        }
        let o = self.at(0, x, y) + (i & 1) * 8;
        if field { (o + (i >> 1) * st, st * 2) } else { (o + (i >> 1) * 8 * st, st) }
    }

    /// 남은 차이를 읽어 더함 (`decoder_mb_decode`)
    fn residual(&mut self, b: &mut Bits<'_>, x: usize, y: usize, cbp: i32, m: &Mb) {
        let h = self.h;
        let q = i32::from(m.quant).max(1);
        let dir = if h.alt_scan { 2 } else { 0 };
        for i in 0..6 {
            if cbp & (1 << (5 - i)) == 0 {
                continue;
            }
            let mut c = [0i16; 64];
            if h.quant_type {
                b.inter_block_mpeg(&mut c, dir, q, &h.inter);
            } else {
                b.inter_block_h263(&mut c, dir, q);
            }
            idct(&mut c);
            let (at, s) = self.block(x, y, i, h.interlacing && m.field_dct, h.lay.stride);
            add(self.cur, at, s, &c);
        }
    }

    /// 움직임을 그림 둘레 안으로 (`validate_vector`)
    fn clip(&self, mv: &mut [Mv; 4], x: usize, y: usize) {
        let s = 5 + u32::from(self.h.qpel);
        let (x, y, w, hh) = (x as i32, y as i32, self.h.mbw as i32, self.h.mbh as i32);
        for m in mv {
            let (a, b) = m.xy();
            *m = Mv::new(a.clamp((-x - 1) << s, (w - x) << s), b.clamp((-y - 1) << s, (hh - y) << s));
        }
    }

    /// 밝기 `N`×`N` 칸을 옮김
    fn luma<const N: usize, const ADD: bool>(&mut self, r: usize, at: usize, mv: Mv, rnd: u16) {
        let st = self.h.lay.stride;
        let (x, y) = mv.xy();
        let from = |s: u32| at as isize + (y >> s) as isize * st as isize + (x >> s) as isize;
        if self.h.qpel {
            quarter_pel::<N, ADD>(self.cur, at, self.refs[r], from(2), st, (x & 3) as u32 | ((y & 3) as u32) << 2, rnd);
        } else {
            half_pel::<N, ADD>(self.cur, at, self.refs[r], from(1), st, N, (x & 1) as u32 | ((y & 1) as u32) << 1, rnd);
        }
    }

    /// 칸 하나를 옮겨 옴: 밝기(움직임 하나 또는 넷)와 색
    #[allow(clippy::too_many_arguments)]
    fn motion<const ADD: bool>(&mut self, r4: usize, r: usize, x: usize, y: usize, mv: &[Mv; 4], four: bool, rnd: u16) {
        let h = self.h;
        let st = h.lay.stride;
        // 4분의 1 점은 먼저 반으로 (옛 xvid 는 반올림이 달랐음)
        let half = |v: i32| if !h.qpel { v } else if h.bs_version <= 1 { (v >> 1) | (v & 1) } else { v / 2 };
        let at = self.at(0, x, y);
        let (ux, uy) = if four {
            let (mut sx, mut sy) = (0, 0);
            for (i, m) in mv.iter().enumerate() {
                self.luma::<8, ADD>(r4, at + (i & 1) * 8 + (i >> 1) * 8 * st, *m, rnd);
                let (a, b) = m.xy();
                sx += half(a);
                sy += half(b);
            }
            let f = |v: i32| (v >> 3) + ROUND_76[(v & 15) as usize];
            (f(sx), f(sy))
        } else {
            self.luma::<16, ADD>(r, at, mv[0], rnd);
            let (a, b) = mv[0].xy();
            let f = |v: i32| (v >> 1) + ROUND_79[(v & 3) as usize];
            (f(half(a)), f(half(b)))
        };
        let cs = st / 2;
        for p in 1..3 {
            let at = self.at(p, x, y);
            let from = at as isize + (uy >> 1) as isize * cs as isize + (ux >> 1) as isize;
            half_pel::<8, ADD>(self.cur, at, self.refs[r], from, cs, 8, (ux & 1) as u32 | ((uy & 1) as u32) << 1, rnd);
        }
    }

    /// 화면 사이 칸 (`decoder_mbinter`)
    #[allow(clippy::too_many_arguments)]
    fn inter(&mut self, b: &mut Bits<'_>, m: &Mb, x: usize, y: usize, cbp: i32, rnd: u16, r: usize, four: bool) {
        let mut mv = m.mvs;
        self.clip(&mut mv, x, y);
        self.motion::<false>(0, r, x, y, &mv, four, rnd);
        if cbp != 0 {
            self.residual(b, x, y, cbp, m);
        }
    }

    /// 두 필드를 따로 옮기는 칸 (`decoder_mbinter_field`). 4분의 1 점과 함께는 원본도 안 됨
    fn inter_field(&mut self, b: &mut Bits<'_>, m: &Mb, x: usize, y: usize, cbp: i32, rnd: u16) {
        let mut mv = [m.mvs[0], m.mvs[1], Mv::default(), Mv::default()];
        self.clip(&mut mv, x, y);
        let st = self.h.lay.stride;
        let div2 = |v: i32| (v >> 1) | (v & 1);
        if !self.h.qpel {
            for (f, bottom) in [(0, m.field_top), (1, m.field_bot)] {
                let (dx, dy) = mv[f].xy();
                let s2 = st * 2;
                let base = self.at(0, x, y);
                let dy = dy >> 1;
                let from = (base + usize::from(bottom) * st) as isize + (dy >> 1) as isize * s2 as isize + (dx >> 1) as isize;
                half_pel::<16, false>(self.cur, base + f * st, self.refs[0], from, s2, 8, (dx & 1) as u32 | ((dy & 1) as u32) << 1, rnd);
                let (dx, dy) = (div2(dx), div2(div2(mv[f].xy().1)));
                for p in 1..3 {
                    let base = self.at(p, x, y);
                    let from = (base + usize::from(bottom) * (st / 2)) as isize + (dy >> 1) as isize * st as isize + (dx >> 1) as isize;
                    half_pel::<8, false>(self.cur, base + f * (st / 2), self.refs[0], from, st, 4, (dx & 1) as u32 | ((dy & 1) as u32) << 1, rnd);
                }
            }
        }
        if cbp != 0 {
            self.residual(b, x, y, cbp, m);
        }
    }

    /// 앞과 뒤에서 가져와 섞는 칸 (`decoder_bf_interpolate_mbinter`)
    #[allow(clippy::too_many_arguments)]
    fn both(&mut self, b: &mut Bits<'_>, m: &Mb, back: &[Mv; 4], x: usize, y: usize, cbp: i32, direct: bool) {
        let (mut f, mut k) = (m.mvs, *back);
        self.clip(&mut f, x, y);
        self.clip(&mut k, x, y);
        self.motion::<false>(1, 1, x, y, &f, direct, 0);
        self.motion::<true>(0, 0, x, y, &k, direct, 0);
        if cbp != 0 {
            self.residual(b, x, y, cbp, m);
        }
    }

    /// 전체 움직임으로 옮기는 칸 (`decoder_mbgmc`)
    #[allow(clippy::too_many_arguments)]
    fn gmc(&mut self, b: &mut Bits<'_>, g: &Gmc, m: &mut Mb, x: usize, y: usize, fcode: u32, cbp: i32, rnd: u16) {
        let l = self.h.lay;
        for p in 0..3 {
            let st = if p == 0 { l.stride } else { l.stride / 2 };
            g.predict(self.cur, self.refs[0], l.org[p], st, x as i32, y as i32, p != 0, rnd);
        }
        let (a, c) = g.average_mv(x as i32, y as i32, self.h.qpel);
        let len = 1 << (fcode + 4);
        m.mvs = [Mv::new(a.clamp(-len, len - 1), c.clamp(-len, len - 1)); 4];
        if cbp != 0 {
            self.residual(b, x, y, cbp, m);
        }
    }

    /// 이웃 움직임의 가운데 값 (`get_pmv2`). `avg` = 필드로 나뉜 이웃은 평균으로 (`get_pmv2_interlaced`)
    fn pmv(&self, bound: usize, x: usize, y: usize, blk: usize, avg: bool) -> Mv {
        let w = self.h.mbw;
        let pos = y * w + x;
        let get = |i: usize, k: usize| {
            let m = &self.mbs[i];
            if avg && m.field_pred { m.avg } else { m.mvs[k] }
        };
        let here = pos >= bound;
        let left = |k: usize| (x > 0 && pos > bound).then(|| get(pos - 1, k));
        let top = |k: usize| (y > 0 && pos >= bound + w).then(|| get(pos - w, k));
        let own = |k: usize| here.then(|| self.mbs[pos].mvs[k]);
        let right = (y > 0 && pos + 1 >= bound + w && x + 1 < w).then(|| get(pos + 1 - w, 2));
        let c = match blk {
            0 => [left(1), top(2), right],
            1 => [own(0), top(3), right],
            2 => [left(3), own(0), own(1)],
            _ => [own(2), own(0), own(1)],
        };
        if c.iter().flatten().count() > 1 {
            let [a, b, c] = c.map(Option::unwrap_or_default);
            let mid = |a: i16, b: i16, c: i16| a.max(b).min(b.max(c).min(a.max(c)));
            return Mv { x: mid(a.x, b.x, c.x), y: mid(a.y, b.y, c.y) };
        }
        c.into_iter().flatten().next().unwrap_or_default()
    }

    /// 움직임 하나를 읽음: 짐작에 더해 범위 안으로
    fn read_mv(b: &mut Bits<'_>, fcode: u32, p: (i32, i32), field: bool) -> Mv {
        let sc = 1i32 << (fcode - 1);
        let wrap = |v: i32| if v < -32 * sc { v + 64 * sc } else if v > 32 * sc - 1 { v - 64 * sc } else { v };
        let x = wrap(b.mv(fcode) + p.0);
        let dy = b.mv(fcode);
        Mv::new(x, wrap(if field { 2 * (dy + p.1 / 2) } else { dy + p.1 }))
    }

    fn i_frame(&mut self, b: &mut Bits<'_>, mut v: Vop) {
        let (w, hh) = (self.h.mbw, self.h.mbh);
        let (mut bound, mut pos) = (0, 0);
        while pos < w * hh {
            while b.show(9) == 1 {
                b.skip(9);
            }
            if b.resync(0) {
                bound = self.h.packet(b, 0, &mut v);
                pos = bound.min(w * hh - 1);
            }
            if b.over() {
                return self.conceal(b, pos);
            }
            let (x, y) = (pos % w, pos / w);
            let mc = b.mcbpc_intra();
            let mode = (mc & 7) as u8;
            let acpred = b.bit();
            let cbp = b.cbpy(true) << 2 | mc >> 4;
            if mode == INTRA_Q {
                v.quant = (v.quant + DQUANT[b.get(2) as usize]).clamp(1, 31);
            }
            // 원본은 여기 적힌 종류를 가리지 않고 화면 안 칸으로 푼다
            self.mbs[pos] = Mb { mode, quant: v.quant as u8, field_dct: self.h.interlacing && b.bit(), ..Mb::default() };
            self.intra(b, x, y, acpred, cbp, &v, bound);
            pos += 1;
        }
    }

    fn p_frame(&mut self, b: &mut Bits<'_>, mut v: Vop, g: Option<&Gmc>) {
        let (w, hh) = (self.h.mbw, self.h.mbh);
        let (mut bound, mut pos) = (0, 0);
        while pos < w * hh {
            while b.show(10) == 1 {
                b.skip(10);
            }
            if b.resync(v.fcode_f - 1) {
                bound = self.h.packet(b, v.fcode_f - 1, &mut v);
                pos = bound.min(w * hh - 1);
            }
            if b.over() {
                return self.conceal(b, pos);
            }
            let (x, y) = (pos % w, pos / w);
            let mut m = Mb { quant: v.quant as u8, ..Mb::default() };
            if b.bit() {
                // 안 바뀐 칸
                if let Some(g) = g {
                    m.mode = NOT_CODED_GMC;
                    self.gmc(b, g, &mut m, x, y, v.fcode_f, 0, v.rounding);
                } else {
                    m.mode = NOT_CODED;
                    self.motion::<false>(0, 0, x, y, &m.mvs, false, v.rounding);
                }
                self.mbs[pos] = m;
                pos += 1;
                continue;
            }
            let mc = b.mcbpc_inter();
            m.mode = (mc & 7) as u8;
            let intra = matches!(m.mode, INTRA | INTRA_Q);
            let one = matches!(m.mode, INTER | INTER_Q);
            let (mut mcsel, mut acpred) = (false, false);
            if g.is_some() && one {
                mcsel = b.bit();
            } else if intra {
                acpred = b.bit();
            }
            let cbp = b.cbpy(intra) << 2 | mc >> 4;
            if matches!(m.mode, INTER_Q | INTRA_Q) {
                v.quant = (v.quant + DQUANT[b.get(2) as usize]).clamp(1, 31);
                m.quant = v.quant as u8;
            }
            if self.h.interlacing {
                if cbp != 0 || intra {
                    m.field_dct = b.bit();
                }
                if one && !mcsel {
                    m.field_pred = b.bit();
                    if m.field_pred {
                        m.field_top = b.bit();
                        m.field_bot = b.bit();
                    }
                }
            }
            if mcsel && let Some(g) = g {
                self.gmc(b, g, &mut m, x, y, v.fcode_f, cbp, v.rounding);
                self.mbs[pos] = m;
                pos += 1;
                continue;
            }
            if one {
                let p = self.pmv(bound, x, y, 0, self.h.interlacing).xy();
                if m.field_pred {
                    m.mvs[0] = Self::read_mv(b, v.fcode_f, p, true);
                    m.mvs[1] = Self::read_mv(b, v.fcode_f, p, true);
                    let ((ax, ay), (bx, by)) = (m.mvs[0].xy(), m.mvs[1].xy());
                    let div2 = |v: i32| (v >> 1) | (v & 1);
                    m.avg = Mv::new(div2(ax + bx), div2(ay + by));
                } else {
                    m.mvs = [Self::read_mv(b, v.fcode_f, p, false); 4];
                }
            } else if m.mode == INTER4V {
                for k in 0..4 {
                    self.mbs[pos] = m;
                    let p = self.pmv(bound, x, y, k, false).xy();
                    m.mvs[k] = Self::read_mv(b, v.fcode_f, p, false);
                }
            } else {
                self.mbs[pos] = m;
                self.intra(b, x, y, acpred, cbp, &v, bound);
                pos += 1;
                continue;
            }
            self.mbs[pos] = m;
            if m.field_pred {
                self.inter_field(b, &m, x, y, cbp, v.rounding);
            } else {
                self.inter(b, &m, x, y, cbp, v.rounding, 0, m.mode == INTER4V);
            }
            pos += 1;
        }
    }

    /// 자료가 모자란 그림: `pos` 부터 남은 칸은 앞 그림 그대로
    fn conceal(&mut self, b: &mut Bits<'_>, pos: usize) {
        let w = self.h.mbw;
        for i in pos..w * self.h.mbh {
            let m = Mb { mode: NOT_CODED, quant: 1, ..Mb::default() };
            self.mbs[i] = m;
            self.inter(b, &m, i % w, i / w, 0, 0, 0, false);
        }
    }

    fn b_frame(&mut self, b: &mut Bits<'_>, mut v: Vop) {
        let (w, hh) = (self.h.mbw, self.h.mbh);
        let (bp, pp) = (self.h.time_bp, self.h.time_pp);
        let sync = |v: &Vop| (v.fcode_f.max(v.fcode_b) - 1).max(1);
        let mut add = sync(&v);
        let (mut pf, mut pb) = (Mv::default(), Mv::default());
        let mut pos = 0;
        while pos < w * hh {
            let (x, y) = (pos % w, pos / w);
            if x == 0 {
                (pf, pb) = (Mv::default(), Mv::default());
            }
            let last = self.last[pos];
            let m = Mb { quant: v.quant as u8, ..Mb::default() };
            if last.mode == NOT_CODED || b.over() {
                self.inter(b, &m, x, y, 0, 0, 1, false);
                pos += 1;
                continue;
            }
            if b.resync(add) {
                pos = self.h.packet(b, add, &mut v).min(w * hh - 1);
                (pf, pb) = (Mv::default(), Mv::default());
                add = sync(&v);
                continue;
            }
            self.b_mb(b, &mut v, m, &last, (x, y), (bp, pp), (&mut pf, &mut pb));
            pos += 1;
        }
    }

    /// B 그림의 칸 하나
    #[allow(clippy::too_many_arguments)]
    fn b_mb(&mut self, b: &mut Bits<'_>, v: &mut Vop, mut m: Mb, last: &Mb, (x, y): (usize, usize), (bp, pp): (i64, i64), (pf, pb): (&mut Mv, &mut Mv)) {
        const DIRECT: u8 = 0;
        const INTERPOLATE: u8 = 1;
        const BACKWARD: u8 = 2;
        const FORWARD: u8 = 3;
        const DIRECT_NONE_MV: u8 = 4;
        let mut cbp = 0;
        m.mode = DIRECT_NONE_MV;
        if !b.bit() {
            let none = b.bit();
            m.mode = (0..4).find(|_| b.bit()).unwrap_or(255);
            if !none {
                cbp = b.get(6) as i32;
            }
            if m.mode != 0 && cbp != 0 {
                let d = if !b.bit() { 0 } else if !b.bit() { -2 } else { 2 };
                v.quant = (v.quant + d).clamp(1, 31);
            }
            m.quant = v.quant as u8;
            if self.h.interlacing {
                if cbp != 0 {
                    m.field_dct = b.bit();
                }
                if m.mode != 0 {
                    m.field_pred = b.bit();
                    if m.field_pred {
                        b.skip(2);
                    }
                }
            }
        }
        match m.mode {
            DIRECT | DIRECT_NONE_MV => {
                let d = if m.mode == DIRECT { Self::read_mv(b, 1, (0, 0), false).xy() } else { (0, 0) };
                let mut back = [Mv::default(); 4];
                let one = |l: i32, d: i32| {
                    let f = (i64::from(l) * bp / pp) as i32 + d;
                    (f, if d != 0 { f - l } else { (i64::from(l) * (bp - pp) / pp) as i32 })
                };
                for i in 0..4 {
                    let l = last.mvs[i].xy();
                    let ((fx, bx), (fy, by)) = (one(l.0, d.0), one(l.1, d.1));
                    m.mvs[i] = Mv::new(fx, fy);
                    back[i] = Mv::new(bx, by);
                }
                self.both(b, &m, &back, x, y, cbp, true);
            }
            INTERPOLATE => {
                *pf = Self::read_mv(b, v.fcode_f, pf.xy(), false);
                m.mvs = [*pf; 4];
                *pb = Self::read_mv(b, v.fcode_b, pb.xy(), false);
                self.both(b, &m, &[*pb; 4], x, y, cbp, false);
            }
            BACKWARD => {
                *pb = Self::read_mv(b, v.fcode_b, pb.xy(), false);
                m.mvs = [*pb; 4];
                self.inter(b, &m, x, y, cbp, 0, 0, false);
            }
            FORWARD => {
                *pf = Self::read_mv(b, v.fcode_f, pf.xy(), false);
                m.mvs = [*pf; 4];
                self.inter(b, &m, x, y, cbp, 0, 1, false);
            }
            _ => self.inter(b, &m, x, y, 0, 0, 1, false),
        }
    }
}

/// 해독기 하나
pub struct Mpeg4<'a> {
    m: Mem<'a>,
    h: Head,
    /// 그림 자리의 쓰임: 지금 그림, 나중 기준, 먼저 기준
    order: [usize; 3],
    /// 기준 그림의 둘레를 채웠는가
    edged: [bool; 2],
    /// 칸 정보의 쓰임: 참이면 앞 절반이 `last`
    flip: bool,
    /// 푼 그림 수 (기준이 있는지)
    frames: u32,
    /// 보일 그림이 든 자리
    show: Option<usize>,
    /// 나중 기준 그림을 아직 안 보였음
    pending: bool,
}

impl<'a> Mpeg4<'a> {
    /// `xvid` = AVI 에 적힌 종류가 XVID (옛 xvid 의 버릇을 맞춤)
    pub fn new(m: Mem<'a>, xvid: bool) -> Self {
        Self { m, h: Head::new(xvid), order: [0, 1, 2], edged: [false; 2], flip: false, frames: 0, show: None, pending: false }
    }

    /// 빌린 메모리를 돌려받음
    pub fn into_mem(self) -> Mem<'a> {
        self.m
    }

    /// 다른 자리로 건너뛴 뒤: 다음 화면 안 그림부터 새로
    pub fn restart(&mut self) {
        self.frames = 0;
        self.show = None;
        self.pending = false;
    }

    /// 그림이 한 조각 늦게 나오는가 (B 그림이 있을 수 있는 파일)
    pub fn lags(&self) -> bool {
        !self.h.low_delay && !self.h.packed
    }

    /// 머리에서 읽은 크기 (아직이면 0)
    pub fn size(&self) -> (usize, usize) {
        (self.h.w, self.h.h)
    }

    /// 조각에 다른 그림의 기준이 안 되는 그림(B)만 들었는가 — 급할 때 건너뛰어도 됨
    pub fn only_b(d: &[u8]) -> bool {
        let mut any = false;
        for w in d.windows(5) {
            if w[..4] == [0, 0, 1, 0xB6] {
                if u32::from(w[4] >> 6) != B_VOP {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    fn resize(&mut self, w: usize, h: usize) -> bool {
        let (mbw, mbh) = (w.div_ceil(16), h.div_ceil(16));
        let lay = Layout::new(mbw, mbh);
        self.restart();
        if self.m.pix.len() < 3 * lay.bytes || self.m.mbs.len() < 2 * mbw * mbh || self.m.pred.len() < mbw * mbh {
            (self.h.w, self.h.h) = (0, 0);
            return false;
        }
        (self.h.w, self.h.h, self.h.mbw, self.h.mbh, self.h.lay) = (w, h, mbw, mbh, lay);
        // 기준 그림 없이 시작해도 앞 영상의 흔적이 안 보이게 검정으로
        for f in self.m.pix[..3 * lay.bytes].chunks_exact_mut(lay.bytes) {
            let y = lay.stride * (mbh * 16 + 2 * recon::EDGE);
            f[..y].fill(0);
            f[y..].fill(128);
        }
        true
    }

    /// 조각 하나를 풂: 새로 보일 그림이 나왔으면 참 ([`Mpeg4::picture`])
    pub fn decode(&mut self, d: &[u8]) -> bool {
        // 앞 그림을 되풀이하라는 한 바이트짜리
        if d == [0x7F] {
            return self.show.is_some();
        }
        let mut b = Bits::new(d);
        let mut out = false;
        // 이 조각에서 푼 기준 그림이 아직 안 보였음 (packed)
        let mut held = false;
        loop {
            let v = match self.h.next(&mut b) {
                Found::Nothing => break,
                Found::Resize(w, h) => {
                    if !self.resize(w, h) {
                        break;
                    }
                    continue;
                }
                Found::Vol => continue,
                Found::Vop(v) => v,
            };
            if self.h.w == 0 || (self.frames == 0 && (!v.coded || v.kind != I_VOP)) {
                continue;
            }
            if v.kind == B_VOP && v.coded {
                self.h.low_delay = false;
                // 표시가 없어도 기준 그림과 한 조각에 들었으면 packed
                if held {
                    self.h.packed = true;
                }
                if self.frames >= 2 && self.h.time_pp > self.h.time_bp {
                    self.vop(&mut b, v);
                    self.show = Some(self.order[0]);
                    out = true;
                }
                continue;
            }
            if !v.coded && self.h.packed {
                // 자리만 채우는 그림: 미뤄 둔 기준 그림을 보임
                if !out {
                    self.show = Some(self.order[1]);
                    self.pending = false;
                    out = true;
                }
                continue;
            }
            if v.coded {
                self.vop(&mut b, v);
                self.flip = !self.flip;
            } else {
                // 바뀐 것 없음: 앞 그림을 한 장 더
                let (n, l) = (self.h.lay.bytes, self.order);
                self.m.pix.copy_within(l[1] * n..(l[1] + 1) * n, l[0] * n);
            }
            let [c, r0, r1] = self.order;
            self.order = [r1, c, r0];
            self.edged = [false, self.edged[0]];
            self.pending = true;
            if self.h.packed {
                held = true;
            } else if self.h.low_delay {
                self.show = Some(c);
                self.pending = false;
                out = true;
            } else {
                held = true;
                if self.frames > 0 {
                    self.show = Some(r0);
                    out = true;
                }
            }
            self.frames = self.frames.saturating_add(1);
        }
        if self.h.packed && held && !out {
            self.show = Some(self.order[1]);
            self.pending = false;
            out = true;
        }
        out
    }

    /// 끝: 안에 남은 그림 하나 (한 번만)
    pub fn flush(&mut self) -> bool {
        if !self.pending || self.frames == 0 {
            return false;
        }
        self.frames = 0;
        self.pending = false;
        self.show = Some(self.order[1]);
        true
    }

    fn vop(&mut self, b: &mut Bits<'_>, v: Vop) {
        let h = &self.h;
        let (n, mbs) = (h.lay.bytes, h.mbw * h.mbh);
        // 옛 xvid 는 16 의 배수로 안 맞춘 크기부터 둘레를 채웠음
        let up = |v: usize| if matches!(h.bs_version, 18..57 | 63..) { v.next_multiple_of(16) } else { v };
        if v.kind != I_VOP {
            for r in 0..if v.kind == B_VOP { 2 } else { 1 } {
                if !self.edged[r] {
                    let at = self.order[r + 1] * n;
                    set_edges(&mut self.m.pix[at..at + n], &h.lay, up(h.w), up(h.h));
                    self.edged[r] = true;
                }
            }
        }
        let mut f: [Option<&mut [u8]>; 3] = [None, None, None];
        for (s, c) in f.iter_mut().zip(self.m.pix.chunks_exact_mut(n)) {
            *s = Some(c);
        }
        let [c, r0, r1] = self.order.map(|i| f[i].take());
        let (Some(cur), Some(r0), Some(r1)) = (c, r0, r1) else { return };
        let (a, z) = self.m.mbs[..2 * mbs].split_at_mut(mbs);
        let (cm, last) = if self.flip { (z, a) } else { (a, z) };
        let mut w = Work { h, cur, refs: [r0, r1], mbs: cm, last, pred: &mut self.m.pred[..mbs] };
        match v.kind {
            I_VOP => w.i_frame(b, v),
            P_VOP => w.p_frame(b, v, None),
            B_VOP => w.b_frame(b, v),
            _ => {
                let g = Gmc::new(h.sprite_points, h.sprite_acc, &v.warp, h.w as i32, h.h as i32);
                w.p_frame(b, v, Some(&g));
            }
        }
    }

    /// 마지막으로 나온 그림
    pub fn picture(&self) -> Option<Picture<'_>> {
        let l = &self.h.lay;
        let f = self.m.pix.get(self.show? * l.bytes..)?.get(..l.bytes)?;
        Some(Picture { planes: [f.get(l.org[0]..)?, f.get(l.org[1]..)?, f.get(l.org[2]..)?], stride: l.stride, w: self.h.w, h: self.h.h })
    }
}


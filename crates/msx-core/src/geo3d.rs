// made in Kim.T.W. 수정일 : 2026-11-26
//! Geo3D — V9968 롬팩 안의 3D 기하 코프로세서 (장치 이관 2차 G1~, 기획안 §8-17). 정답지: 9.0.23 `src/geo3d.c`·`geo3d.h` —
//! HRA! V9968 카트리지 FPGA 의 `geo3d`(v2.0.0, MIT)와 Alex Moncks `geo3d/sim` 의 비트 기준 모델(MIT)의 동작을 C 로 새로 옮긴 것이고,
//! 여기는 그 C 를 같은 결과가 나오게 옮긴 것이다. 기준 자료(`tests/data/geo3d*`)는 Python 모델이 만든 값이라 C 와 독립.
//!
//! G1: 변환 코어 [`core_project`] (3×3 행렬 Q2.14 · 이동 · 원근 투영, 64 비트 중간값·내림 나눗셈·포화·깃발).

/// 변환 코어 설정 (9.0.23 `Geo3DCfg`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cfg {
    /// M00..M22, Q2.14
    pub m: [i16; 9],
    /// TX, TY, TZ
    pub t: [i16; 3],
    /// 초점 거리 (부호 없음)
    pub f: u16,
    pub cx: i16,
    pub cy: i16,
    pub znear: i16,
    pub w: i16,
    pub h: i16,
}

impl Cfg {
    /// 9.0.23 `geo3d_reset` 의 코어 기본값: F=256, CX=128, CY=106, ZNEAR=16, W=256, H=212, 행렬·이동 0
    pub const fn new() -> Self {
        Self { m: [0; 9], t: [0; 3], f: 256, cx: 128, cy: 106, znear: 16, w: 256, h: 212 }
    }
}

impl Default for Cfg {
    fn default() -> Self {
        Self::new()
    }
}

/// 정점이 가까운 면 뒤 (SX, SY 는 0)
pub const NEAR: u8 = 0x01;
/// X 투영이 포화
pub const OVFX: u8 = 0x02;
pub const OVFY: u8 = 0x04;
/// 읽을 때만 (코어가 일하는 중)
pub const BUSY: u8 = 0x08;
/// SX < 0
pub const OUT_L: u8 = 0x10;
/// SX >= W
pub const OUT_R: u8 = 0x20;
/// SY < 0
pub const OUT_T: u8 = 0x40;
/// SY >= H
pub const OUT_B: u8 = 0x80;

/// 투영 결과 (9.0.23 `Geo3DProj`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Proj {
    pub sx: i16,
    pub sy: i16,
    pub z: i16,
    pub flags: u8,
}

/// 범위로 포화 (9.0.23 `sat32`)
#[inline]
pub(crate) fn sat32(x: i64, lo: i32, hi: i32) -> i32 {
    if x < i64::from(lo) {
        lo
    } else if x > i64::from(hi) {
        hi
    } else {
        x as i32
    }
}

/// 내림 산술 오른쪽 이동 (9.0.23 `asr` — 음수도 내림)
#[inline]
pub(crate) fn asr(x: i64, n: u32) -> i64 {
    x >> n
}

/// 내림 나눗셈 (9.0.23 `fdiv`, `b != 0`)
#[inline]
pub(crate) fn fdiv(a: i64, b: i64) -> i64 {
    let q = a / b;
    if a % b != 0 && ((a < 0) != (b < 0)) { q - 1 } else { q }
}

/// 정점 `v` 를 변환·원근 투영한다. 비트 단위로 RTL(`geo3d_core.v`) 과 같은 결과 (9.0.23 `geo3d_core_project`).
pub fn core_project(c: &Cfg, v: &[i16; 3]) -> Proj {
    // 카메라 공간 Xc, Yc, Zc (±131071 로 포화)
    let mut cam = [0i32; 3];
    for (r, cr) in cam.iter_mut().enumerate() {
        let acc = i64::from(c.m[3 * r]) * i64::from(v[0]) + i64::from(c.m[3 * r + 1]) * i64::from(v[1]) + i64::from(c.m[3 * r + 2]) * i64::from(v[2]);
        *cr = sat32(asr(acc, 14) + i64::from(c.t[r]), -131_071, 131_071);
    }
    let zc = cam[2];
    let mut out = Proj { z: sat32(i64::from(zc), -32768, 32767) as i16, ..Proj::default() };
    if zc < i32::from(c.znear) || zc <= 0 {
        // 가까운 면 뒤
        out.flags = NEAR;
        return out;
    }
    let mut flags = 0u8;
    let mut q = [0i32; 2];
    for axis in 0..2 {
        let cc = cam[axis];
        let num = u64::from(cc.unsigned_abs()) * u64::from(c.f);
        let qq = if num >= (zc as u64) << 15 {
            flags |= 1 << (1 + axis); // 투영 포화
            32767
        } else {
            (num / zc as u64) as i32
        };
        q[axis] = if cc < 0 { -qq } else { qq };
    }
    let sx = sat32(i64::from(c.cx) + i64::from(q[0]), -32768, 32767);
    let sy = sat32(i64::from(c.cy) - i64::from(q[1]), -32768, 32767);
    out.sx = sx as i16;
    out.sy = sy as i16;
    if sx < 0 {
        flags |= OUT_L;
    }
    if sx >= i32::from(c.w) {
        flags |= OUT_R;
    }
    if sy < 0 {
        flags |= OUT_T;
    }
    if sy >= i32::from(c.h) {
        flags |= OUT_B;
    }
    out.flags = flags;
    out
}

// ============================================================== 엔진 (geo3d_engine.v, v2.0)

/// 정점·변·면·텍스처 좌표 RAM 칸 수 (v1.0.0 은 256)
pub const MEM: usize = 1024;

/// V9968 에 보낼 명령 하나 (9.0.23 `Geo3DCmd`). `n` = 11: LINE (R#36..R#46 순서) / `n` = 19: LRMM (R#32..R#45, R#47..R#50, 마지막에 R#46 = 시작).
/// `span` = 1: 안 채운 면의 가로줄 LINE (V9968 이 HMMV 경로로 돌려도 되는 것)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cmd {
    pub n: u8,
    pub b: [u8; 19],
    pub span: u8,
}

/// 보이는 면 하나 (정렬용, 9.0.23 `Geo3DVis`)
#[derive(Debug, Clone, Copy, Default)]
struct Vis {
    key: i32,
    fidx: u16,
    col: u8,
    lvl: u8,
}

/// 9.0.23 `geo3d_reset` 를 포함한 Geo3D 상태 (약 74 KiB — 기계 영역 밖에서 따로 잡아 `Msx` 가 빌려 쓴다).
/// 정점·변·면·텍스처 RAM 은 상태 저장을 위해 칸 배열을 필드별로 나눠 둔다(9.0.23 은 구조체 배열).
#[derive(Debug)]
pub struct Geo3d {
    /// 변환 코어 레지스터 (00h~23h)
    pub cfg: Cfg,
    /// 즉시 모드 정점 (24h~29h)
    pub immv: [i16; 3],
    /// 즉시 결과 (30h~36h 읽기)
    pub imm: Proj,
    /// 쓰기 인덱스, 읽기 포인터, 16비트 낮은 바이트 래치
    pub widx: u8,
    pub rptr: u8,
    lo: u8,
    /// 모델 RAM 쓰기 포인터 (10비트)
    pub vaddr: u16,
    pub eaddr: u16,
    pub faddr: u16,
    pub taddr: u16,
    /// 개수
    pub nvert: u16,
    pub nedge: u16,
    pub nface: u16,
    /// 각 단계가 시작하는 번호
    pub vfirst: u16,
    pub efirst: u16,
    pub ffirst: u16,
    /// 페이지 오프셋(11), 텍스처 원점 X(9)·Y(13)
    pub ypage: u16,
    pub texx: u16,
    pub texy: u16,
    /// 색, 논리 연산, 텍스처 줄 간격, 확장 모드
    pub color: u8,
    pub lop: u8,
    pub tstride: u8,
    pub ext: u8,
    /// 빛 방향 (Q2.14)
    pub light: [i16; 3],
    vbuf: [u8; 6],
    ebuf: [u8; 3],
    fbuf: [u8; 12],
    tbuf: [u8; 8],
    vbc: u8,
    ebc: u8,
    fbc: u8,
    tbc: u8,
    /// 4Ah~4Fh
    pub cnt_skip: u16,
    pub cnt_draw: u16,
    pub cnt_cull: u16,
    vmem: [[i16; 3]; MEM],
    emem: [[u16; 2]; MEM],
    f_i: [[u16; 4]; MEM],
    f_n: [[i16; 3]; MEM],
    f_base: [u8; MEM],
    tmem: [[u8; 8]; MEM],
    /// 투영 RAM — RUN 이 끝나도 남음
    p_sx: [i16; MEM],
    p_sy: [i16; MEM],
    p_z: [i16; MEM],
    p_fl: [u8; MEM],
    /// 진행 중인 RUN: 0 = 한가함, 1 = 변(와이어), 2 = 면
    mode: u8,
    /// 이 RUN 에서 텍스처 허용
    tex_on: bool,
    /// 변 단계가 만든 명령
    ec_n: [u8; MEM],
    ec_span: [u8; MEM],
    ec_b: [[u8; 19]; MEM],
    en: u16,
    ei: u16,
    /// 보이는 면, 그리는 차례(먼 것부터)로 정렬
    v_key: [i32; MEM],
    v_fidx: [u16; MEM],
    v_col: [u8; MEM],
    v_lvl: [u8; MEM],
    vn: u16,
    vi: u16,
    fy: i32,
    fymax: i32,
    floaded: bool,
}

// ---- 변 단계 (와이어프레임)
fn ocode(x: i32, y: i32, w: i32, h: i32) -> i32 {
    i32::from(x < 0) | (i32::from(x >= w) << 1) | (i32::from(y < 0) << 2) | (i32::from(y >= h) << 3)
}

fn mid(a: i32, b: i32) -> i32 {
    asr(i64::from(a) + i64::from(b), 1) as i32
}

/// 0 = 그림 (`seg` 에 두 끝점), 1 = 건너뜀(skip), 2 = 화면 밖이 분명해 버림(cull). 중점 이분법 16번, 나눗셈 없음 (9.0.23 `clip_edge`)
fn clip_edge(ax: i32, ay: i32, bx: i32, by: i32, w: i32, h: i32, seg: &mut [i32; 4]) -> u8 {
    let ca = ocode(ax, ay, w, h);
    let cb = ocode(bx, by, w, h);
    if ca & cb != 0 {
        return 2;
    }
    let (px, py);
    if ca == 0 {
        (px, py) = (ax, ay);
    } else if cb == 0 {
        (px, py) = (bx, by);
    } else {
        let (mut lox, mut loy, mut hix, mut hiy) = (ax, ay, bx, by);
        let mut found = None;
        for _ in 0..16 {
            let (mx, my) = (mid(lox, hix), mid(loy, hiy));
            let cm = ocode(mx, my, w, h);
            if cm == 0 {
                found = Some((mx, my));
                break;
            }
            if ocode(lox, loy, w, h) & cm != 0 {
                lox = mx;
                loy = my;
            } else if cm & ocode(hix, hiy, w, h) != 0 {
                hix = mx;
                hiy = my;
            } else {
                return 1;
            }
        }
        let Some(f) = found else { return 1 };
        (px, py) = f;
    }
    for end in 0..2 {
        // 화면 안의 점 p 에서 끝점 쪽으로 경계를 이분법으로 찾음
        let (ex, ey) = if end == 1 { (bx, by) } else { (ax, ay) };
        let (mut rx, mut ry) = (ex, ey);
        if ocode(ex, ey, w, h) != 0 {
            let (mut lox, mut loy, mut hix, mut hiy) = (px, py, ex, ey);
            for _ in 0..16 {
                let (mx, my) = (mid(lox, hix), mid(loy, hiy));
                if ocode(mx, my, w, h) == 0 {
                    lox = mx;
                    loy = my;
                } else {
                    hix = mx;
                    hiy = my;
                }
            }
            rx = lox;
            ry = loy;
        }
        seg[2 * end] = rx;
        seg[2 * end + 1] = ry;
    }
    0
}

fn line_cmd(x1: i32, y1: i32, x2: i32, y2: i32, color: u8, lop: u8, ypage: u16) -> Cmd {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let (ax, ay) = (dx.abs(), dy.abs());
    let maj = ay > ax;
    let (nx, ny) = if maj { (ay, ax) } else { (ax, ay) };
    let dyf = (((y1 as u32) & 0x7FF) + u32::from(ypage)) & 0x7FF;
    let mut c = Cmd { n: 11, span: 0, ..Cmd::default() };
    c.b[0] = x1 as u8;
    c.b[1] = ((x1 >> 8) & 1) as u8;
    c.b[2] = dyf as u8;
    c.b[3] = (dyf >> 8) as u8;
    c.b[4] = nx as u8;
    c.b[5] = ((nx >> 8) & 7) as u8;
    c.b[6] = ny as u8;
    c.b[7] = ((ny >> 8) & 7) as u8;
    c.b[8] = color;
    c.b[9] = (u8::from(dy < 0) << 3) | (u8::from(dx < 0) << 2) | u8::from(maj);
    c.b[10] = 0x70 | (lop & 0xF);
    c
}

/// 먼 것부터(키 큰 순), 같으면 낮은 면 번호 먼저. 병합 정렬 (9.0.23 `sort_vis` — 안정 정렬이 아니라 이 비교식 그대로)
fn sort_vis(a: &mut [Vis], tmp: &mut [Vis]) {
    let n = a.len();
    let mut w = 1;
    while w < n {
        let mut lo = 0;
        while lo < n {
            let mdl = (lo + w).min(n);
            let hi = (lo + 2 * w).min(n);
            let (mut i, mut j, mut k) = (lo, mdl, lo);
            while i < mdl && j < hi {
                let take_j = a[j].key > a[i].key || (a[j].key == a[i].key && a[j].fidx < a[i].fidx);
                if take_j {
                    tmp[k] = a[j];
                    j += 1;
                } else {
                    tmp[k] = a[i];
                    i += 1;
                }
                k += 1;
            }
            while i < mdl {
                tmp[k] = a[i];
                i += 1;
                k += 1;
            }
            while j < hi {
                tmp[k] = a[j];
                j += 1;
                k += 1;
            }
            lo += 2 * w;
        }
        a.copy_from_slice(&tmp[..n]);
        w *= 2;
    }
}

#[inline]
fn bump_p(ext: bool, p: u16) -> u16 {
    if ext { (p + 1) & 0x3FF } else { (p & 0x300) | ((p + 1) & 0xFF) }
}

fn lo8(r: &mut u16, b: u8) {
    *r = (*r & 0x300) | u16::from(b);
}

fn hi2(r: &mut u16, b: u8) {
    *r = (*r & 0xFF) | (u16::from(b & 3) << 8);
}

fn s16(lo: u8, hi: u8) -> i16 {
    i16::from_le_bytes([lo, hi])
}

impl Geo3d {
    /// 비어 있는 상태 (= `reset` 한 것). 큰 값이라 기계 쪽은 영역 밖 메모리에 직접 둔다.
    pub fn new() -> Self {
        let mut g = Self {
            cfg: Cfg::new(),
            immv: [0; 3],
            imm: Proj::default(),
            widx: 0,
            rptr: 0,
            lo: 0,
            vaddr: 0,
            eaddr: 0,
            faddr: 0,
            taddr: 0,
            nvert: 0,
            nedge: 0,
            nface: 0,
            vfirst: 0,
            efirst: 0,
            ffirst: 0,
            ypage: 0,
            texx: 0,
            texy: 0,
            color: 0,
            lop: 0,
            tstride: 0,
            ext: 0,
            light: [0; 3],
            vbuf: [0; 6],
            ebuf: [0; 3],
            fbuf: [0; 12],
            tbuf: [0; 8],
            vbc: 0,
            ebc: 0,
            fbc: 0,
            tbc: 0,
            cnt_skip: 0,
            cnt_draw: 0,
            cnt_cull: 0,
            vmem: [[0; 3]; MEM],
            emem: [[0; 2]; MEM],
            f_i: [[0; 4]; MEM],
            f_n: [[0; 3]; MEM],
            f_base: [0; MEM],
            tmem: [[0; 8]; MEM],
            p_sx: [0; MEM],
            p_sy: [0; MEM],
            p_z: [0; MEM],
            p_fl: [0; MEM],
            mode: 0,
            tex_on: false,
            ec_n: [0; MEM],
            ec_span: [0; MEM],
            ec_b: [[0; 19]; MEM],
            en: 0,
            ei: 0,
            v_key: [0; MEM],
            v_fidx: [0; MEM],
            v_col: [0; MEM],
            v_lvl: [0; MEM],
            vn: 0,
            vi: 0,
            fy: 0,
            fymax: 0,
            floaded: false,
        };
        g.reset();
        g
    }

    /// 9.0.23 `geo3d_reset`: 전부 0, 읽기 포인터 30h, 색 15, 텍스처 Y 512, 빛 (0, 0, -16384), 코어 기본값
    pub fn reset(&mut self) {
        self.cfg = Cfg::new();
        self.immv = [0; 3];
        self.imm = Proj::default();
        (self.widx, self.rptr, self.lo) = (0, 0x30, 0);
        (self.vaddr, self.eaddr, self.faddr, self.taddr) = (0, 0, 0, 0);
        (self.nvert, self.nedge, self.nface) = (0, 0, 0);
        (self.vfirst, self.efirst, self.ffirst) = (0, 0, 0);
        (self.ypage, self.texx, self.texy) = (0, 0, 512);
        (self.color, self.lop, self.tstride, self.ext) = (15, 0, 0, 0);
        self.light = [0, 0, -16384];
        (self.vbuf, self.ebuf, self.fbuf, self.tbuf) = ([0; 6], [0; 3], [0; 12], [0; 8]);
        (self.vbc, self.ebc, self.fbc, self.tbc) = (0, 0, 0, 0);
        (self.cnt_skip, self.cnt_draw, self.cnt_cull) = (0, 0, 0);
        self.vmem.fill([0; 3]);
        self.emem.fill([0; 2]);
        self.f_i.fill([0; 4]);
        self.f_n.fill([0; 3]);
        self.f_base.fill(0);
        self.tmem.fill([0; 8]);
        self.p_sx.fill(0);
        self.p_sy.fill(0);
        self.p_z.fill(0);
        self.p_fl.fill(0);
        self.mode = 0;
        self.tex_on = false;
        self.ec_n.fill(0);
        self.ec_span.fill(0);
        self.ec_b.fill([0; 19]);
        (self.en, self.ei) = (0, 0);
        self.v_key.fill(0);
        self.v_fidx.fill(0);
        self.v_col.fill(0);
        self.v_lvl.fill(0);
        (self.vn, self.vi, self.fy, self.fymax, self.floaded) = (0, 0, 0, 0, false);
    }

    /// 기록 도구용: 상태를 정해진 바이트 순서로 `put` 에 넘긴다 (9.0.23 기록 도구의 ` | g3 ` 해시 칸과 같은 순서 — 순서가 곧 규격이라 바꾸지 말 것).
    /// 설정·즉시 결과·레지스터 창·카운터·진행 상태 + 정점·변·면·텍스처·투영 RAM (모두 작은 끝). 면은 칸마다 i[4]·nx·ny·nz·base.
    pub fn trace_bytes(&self, mut put: impl FnMut(&[u8])) {
        let w16 = |x: u16, put: &mut dyn FnMut(&[u8])| put(&x.to_le_bytes());
        let c = &self.cfg;
        let (p16, p8) = (|x: i16, put: &mut dyn FnMut(&[u8])| put(&x.to_le_bytes()), |x: u8, put: &mut dyn FnMut(&[u8])| put(&[x]));
        for &x in &c.m {
            p16(x, &mut put);
        }
        for &x in &c.t {
            p16(x, &mut put);
        }
        w16(c.f, &mut put);
        for x in [c.cx, c.cy, c.znear, c.w, c.h] {
            p16(x, &mut put);
        }
        for &x in &self.immv {
            p16(x, &mut put);
        }
        for x in [self.imm.sx, self.imm.sy, self.imm.z] {
            p16(x, &mut put);
        }
        for x in [self.imm.flags, self.widx, self.rptr, self.lo] {
            p8(x, &mut put);
        }
        for x in [self.vaddr, self.eaddr, self.faddr, self.taddr, self.nvert, self.nedge, self.nface, self.vfirst, self.efirst, self.ffirst, self.ypage, self.texx, self.texy] {
            w16(x, &mut put);
        }
        for x in [self.color, self.lop, self.tstride, self.ext] {
            p8(x, &mut put);
        }
        for &x in &self.light {
            p16(x, &mut put);
        }
        put(&self.vbuf);
        put(&self.ebuf);
        put(&self.fbuf);
        put(&self.tbuf);
        for x in [self.vbc, self.ebc, self.fbc, self.tbc] {
            p8(x, &mut put);
        }
        for x in [self.cnt_skip, self.cnt_draw, self.cnt_cull] {
            w16(x, &mut put);
        }
        p8(self.mode, &mut put);
        p8(u8::from(self.tex_on), &mut put);
        for x in [self.en, self.ei, self.vn, self.vi] {
            w16(x, &mut put);
        }
        put(&self.fy.to_le_bytes());
        put(&self.fymax.to_le_bytes());
        p8(u8::from(self.floaded), &mut put);
        for v in &self.vmem {
            for &x in v {
                p16(x, &mut put);
            }
        }
        for e in &self.emem {
            for &x in e {
                w16(x, &mut put);
            }
        }
        for k in 0..MEM {
            for &x in &self.f_i[k] {
                w16(x, &mut put);
            }
            for &x in &self.f_n[k] {
                p16(x, &mut put);
            }
            p8(self.f_base[k], &mut put);
        }
        for t in &self.tmem {
            put(t);
        }
        for k in 0..MEM {
            for x in [self.p_sx[k], self.p_sy[k], self.p_z[k]] {
                p16(x, &mut put);
            }
            p8(self.p_fl[k], &mut put);
        }
    }

    fn proj_at(&self, i: usize) -> Proj {
        Proj { sx: self.p_sx[i], sy: self.p_sy[i], z: self.p_z[i], flags: self.p_fl[i] }
    }

    /// RUN 이 아직 명령을 내보내는 중인가 (9.0.23 `geo3d_busy`)
    pub fn busy(&self) -> bool {
        match self.mode {
            1 => self.ei < self.en,
            2 => self.vi < self.vn,
            _ => false,
        }
    }

    fn run_edges(&mut self) {
        let (w, h) = (i32::from(self.cfg.w), i32::from(self.cfg.h));
        self.en = 0;
        self.ei = 0;
        (self.cnt_skip, self.cnt_draw, self.cnt_cull) = (0, 0, 0);
        for k in 0..usize::from(self.nedge) {
            let n = (usize::from(self.efirst) + k) & (MEM - 1);
            let (pa, pb) = (self.proj_at(usize::from(self.emem[n][0])), self.proj_at(usize::from(self.emem[n][1])));
            if (pa.flags & 7) != 0 || (pb.flags & 7) != 0 {
                self.cnt_skip += 1;
                continue;
            }
            let mut seg = [0i32; 4];
            match clip_edge(i32::from(pa.sx), i32::from(pa.sy), i32::from(pb.sx), i32::from(pb.sy), w, h, &mut seg) {
                1 => self.cnt_skip += 1,
                2 => self.cnt_cull += 1,
                _ => {
                    let c = line_cmd(seg[0], seg[1], seg[2], seg[3], self.color, self.lop, self.ypage);
                    let e = usize::from(self.en);
                    self.ec_n[e] = c.n;
                    self.ec_span[e] = c.span;
                    self.ec_b[e] = c.b;
                    self.en += 1;
                    self.cnt_draw += 1;
                }
            }
        }
    }

    fn run_faces(&mut self) {
        // 모델 공간의 빛 = Rᵀ · L
        let mut lm = [0i32; 3];
        for (j, l) in lm.iter_mut().enumerate() {
            let mut s = 0i64;
            for i in 0..3 {
                s += i64::from(self.cfg.m[3 * i + j]) * i64::from(self.light[i]);
            }
            *l = sat32(asr(s, 14), -131_071, 131_071);
        }
        self.vn = 0;
        self.vi = 0;
        self.floaded = false;
        (self.cnt_skip, self.cnt_draw, self.cnt_cull) = (0, 0, 0);
        let mut vis = [Vis::default(); MEM];
        let mut nv = 0usize;
        for k in 0..usize::from(self.nface) {
            let fidx = (usize::from(self.ffirst) + k) & (MEM - 1);
            let pv: [Proj; 4] = core::array::from_fn(|q| self.proj_at(usize::from(self.f_i[fidx][q])));
            if pv.iter().any(|p| p.flags & 7 != 0) {
                self.cnt_skip += 1;
                continue;
            }
            let area = i64::from(i32::from(pv[1].sx) - i32::from(pv[0].sx)) * i64::from(i32::from(pv[2].sy) - i32::from(pv[0].sy))
                - i64::from(i32::from(pv[1].sy) - i32::from(pv[0].sy)) * i64::from(i32::from(pv[2].sx) - i32::from(pv[0].sx));
            if area <= 0 {
                self.cnt_cull += 1; // 뒷면
                continue;
            }
            let n = self.f_n[fidx];
            let shade = asr(i64::from(lm[0]) * i64::from(n[0]) + i64::from(lm[1]) * i64::from(n[1]) + i64::from(lm[2]) * i64::from(n[2]), 14);
            let lvl = if shade <= 0 { 0 } else { asr(shade * 7, 14).min(6) as i32 };
            vis[nv] = Vis {
                key: pv.iter().map(|p| i32::from(p.z)).sum(),
                fidx: fidx as u16,
                col: self.f_base[fidx].wrapping_add(lvl as u8),
                lvl: lvl as u8,
            };
            nv += 1;
        }
        self.vn = nv as u16;
        self.cnt_draw = nv as u16;
        let mut tmp = [Vis::default(); MEM];
        sort_vis(&mut vis[..nv], &mut tmp);
        for (i, v) in vis[..nv].iter().enumerate() {
            self.v_key[i] = v.key;
            self.v_fidx[i] = v.fidx;
            self.v_col[i] = v.col;
            self.v_lvl[i] = v.lvl;
        }
    }

    /// 면 하나의 y 줄 하나를 명령으로. `Some` = 명령을 만듦, `None` = 이 줄은 그릴 것 없음 (9.0.23 `face_row`)
    fn face_row(&self, vi: usize, y: i32) -> Option<Cmd> {
        let fidx = usize::from(self.v_fidx[vi]);
        let (col, lvl) = (self.v_col[vi], self.v_lvl[vi]);
        let w = i64::from(self.cfg.w);
        let textured = self.tex_on && self.f_base[fidx] & 0x80 != 0;
        let mut xs = [0i32; 4];
        let mut ys = [0i32; 4];
        let mut us = [0i32; 4];
        let mut vs = [0i32; 4];
        for k in 0..4 {
            let pi = usize::from(self.f_i[fidx][k]);
            xs[k] = i32::from(self.p_sx[pi]);
            ys[k] = i32::from(self.p_sy[pi]);
            us[k] = if textured { i32::from(self.tmem[fidx][2 * k]) } else { 0 };
            vs[k] = if textured { i32::from(self.tmem[fidx][2 * k + 1]) } else { 0 };
        }
        let mut have = false;
        let (mut lx, mut lu, mut lv, mut rx, mut ru, mut rv) = (0i64, 0i64, 0i64, 0i64, 0i64, 0i64); // 가장 왼쪽·오른쪽 교점 (x, u, v)
        for k in 0..4 {
            let (a, b) = (k, (k + 1) & 3);
            let (xa, ya, xb, yb) = (xs[a], ys[a], xs[b], ys[b]);
            let (mut cx, mut cu, mut cv) = ([0i64; 2], [0i64; 2], [0i64; 2]);
            let mut nc = 0;
            if ya == yb {
                if y == ya {
                    cx[0] = i64::from(xa);
                    cu[0] = i64::from(us[a]) * 256;
                    cv[0] = i64::from(vs[a]) * 256;
                    cx[1] = i64::from(xb);
                    cu[1] = i64::from(us[b]) * 256;
                    cv[1] = i64::from(vs[b]) * 256;
                    nc = 2;
                }
            } else if ya.min(yb) <= y && y <= ya.max(yb) {
                let dy_ = i64::from(y - ya);
                let den = i64::from(yb - ya);
                cx[0] = i64::from(xa) + fdiv(dy_ * i64::from(xb - xa), den);
                if textured {
                    cu[0] = i64::from(us[a]) * 256 + fdiv(dy_ * i64::from(us[b] - us[a]) * 256, den);
                    cv[0] = i64::from(vs[a]) * 256 + fdiv(dy_ * i64::from(vs[b] - vs[a]) * 256, den);
                }
                nc = 1;
            }
            for q in 0..nc {
                if !have || cx[q] < lx {
                    (lx, lu, lv) = (cx[q], cu[q], cv[q]);
                }
                if !have || cx[q] > rx {
                    (rx, ru, rv) = (cx[q], cu[q], cv[q]);
                }
                have = true;
            }
        }
        if !have {
            return None;
        }
        let cl = lx.max(0);
        let cr = rx.min(w - 1);
        if cl > cr {
            return None;
        }
        let dy = ((y + i32::from(self.ypage)) as u32) & 0x7FF;
        let mut c = Cmd::default();
        if !textured {
            let nx = cr - cl;
            c.n = 11;
            c.span = 1;
            c.b[0] = cl as u8;
            c.b[1] = ((cl >> 8) & 1) as u8;
            c.b[2] = dy as u8;
            c.b[3] = (dy >> 8) as u8;
            c.b[4] = nx as u8;
            c.b[5] = ((nx >> 8) & 7) as u8;
            c.b[8] = col;
            c.b[10] = 0x70 | (self.lop & 0xF);
            return Some(c);
        }
        let (mut du, mut dv) = (0i64, 0i64);
        if rx != lx {
            let d = i64::from(sat32(rx - lx, -131_071, 131_071));
            du = i64::from(sat32(fdiv(i64::from(sat32(ru - lu, -131_071, 131_071)), d), -32767, 32767));
            dv = i64::from(sat32(fdiv(i64::from(sat32(rv - lv, -131_071, 131_071)), d), -32767, 32767));
        }
        let off = i64::from(sat32(cl - lx, -131_071, 131_071));
        let u0 = lu + off * du;
        let v0 = lv + off * dv;
        let sx = ((i64::from(self.texx) + asr(u0, 8)) as u32) & 0xFFF;
        let sy = ((i64::from(self.texy) + i64::from(lvl) * i64::from(self.tstride) + asr(v0, 8)) as u32) & 0x1FFF;
        let nxp = cr - cl + 1;
        c.n = 19;
        c.span = 0;
        c.b[0] = sx as u8;
        c.b[1] = (sx >> 8) as u8;
        c.b[2] = sy as u8;
        c.b[3] = (sy >> 8) as u8;
        c.b[4] = cl as u8;
        c.b[5] = ((cl >> 8) & 1) as u8;
        c.b[6] = dy as u8;
        c.b[7] = (dy >> 8) as u8;
        c.b[8] = nxp as u8;
        c.b[9] = ((nxp >> 8) & 7) as u8;
        c.b[10] = 1;
        c.b[11] = 0;
        c.b[12] = col;
        c.b[13] = 0;
        c.b[14] = du as u8;
        c.b[15] = ((du as u32) >> 8) as u8;
        c.b[16] = dv as u8;
        c.b[17] = ((dv as u32) >> 8) as u8;
        c.b[18] = 0x30 | (self.lop & 0xF);
        Some(c)
    }

    /// VDP 명령 엔진이 놀 때 하나씩 받아 감. `Some` = 받음, `None` = 지금 줄 것 없음(RUN 끝) (9.0.23 `geo3d_next_cmd`)
    pub fn next_cmd(&mut self) -> Option<Cmd> {
        if self.mode == 1 {
            if self.ei >= self.en {
                self.mode = 0;
                return None;
            }
            let e = usize::from(self.ei);
            let c = Cmd { n: self.ec_n[e], b: self.ec_b[e], span: self.ec_span[e] };
            self.ei += 1;
            if self.ei >= self.en {
                self.mode = 0;
            }
            return Some(c);
        }
        if self.mode == 2 {
            while self.vi < self.vn {
                let vi = usize::from(self.vi);
                if !self.floaded {
                    // 이 면의 줄 범위
                    let fidx = usize::from(self.v_fidx[vi]);
                    let ys: [i32; 4] = core::array::from_fn(|k| i32::from(self.p_sy[usize::from(self.f_i[fidx][k])]));
                    let ymin = ys.iter().copied().min().unwrap_or(0);
                    let ymax = ys.iter().copied().max().unwrap_or(0);
                    self.fy = ymin.max(0);
                    self.fymax = ymax.min(i32::from(self.cfg.h) - 1);
                    self.floaded = true;
                }
                while self.fy <= self.fymax {
                    let y = self.fy;
                    self.fy += 1;
                    if let Some(c) = self.face_row(vi, y) {
                        if self.fy > self.fymax {
                            self.vi += 1;
                            self.floaded = false;
                        }
                        if self.vi >= self.vn {
                            self.mode = 0;
                        }
                        return Some(c);
                    }
                }
                self.vi += 1;
                self.floaded = false;
            }
            self.mode = 0;
        }
        None
    }

    fn run(&mut self, ctrl: u8) {
        if self.busy() {
            return; // 하던 RUN 이 끝나기 전의 요청은 무시 (RTL 의 R_IDLE)
        }
        for k in 0..usize::from(self.nvert) {
            // 변환 단계: VFIRST 부터 NVERT 개
            let n = (usize::from(self.vfirst) + k) & (MEM - 1);
            let p = core_project(&self.cfg, &self.vmem[n]);
            (self.p_sx[n], self.p_sy[n], self.p_z[n], self.p_fl[n]) = (p.sx, p.sy, p.z, p.flags);
            self.imm = p;
            self.immv = self.vmem[n];
        }
        self.tex_on = ctrl & 4 != 0;
        if ctrl & 2 != 0 {
            self.run_faces();
            self.mode = if self.vn != 0 { 2 } else { 0 };
        } else {
            self.run_edges();
            self.mode = if self.en != 0 { 1 } else { 0 };
        }
    }

    fn status(&self) -> u8 {
        // 즉시 결과의 outcode | RUN busy (변 단계면 bit2 도)
        (self.imm.flags & 0xF0) | if self.busy() { if self.mode == 1 { 5 } else { 1 } } else { 0 }
    }

    fn rdata(&self, i: u8) -> u8 {
        match i {
            0x30 => self.imm.sx as u8,
            0x31 => ((self.imm.sx as u16) >> 8) as u8,
            0x32 => self.imm.sy as u8,
            0x33 => ((self.imm.sy as u16) >> 8) as u8,
            0x34 => self.imm.z as u8,
            0x35 => ((self.imm.z as u16) >> 8) as u8,
            0x36 => self.imm.flags,
            0x40 => self.vaddr as u8,
            0x41 => self.eaddr as u8,
            0x42 => self.nvert as u8,
            0x43 => self.nedge as u8,
            0x44 => self.color,
            0x45 => self.lop,
            0x46 => self.ypage as u8,
            0x47 => (self.ypage >> 8) as u8,
            0x48 => self.status(),
            0x49 => 0x20, // geo3d v2.0
            0x4A => self.cnt_skip as u8,
            0x4B => (self.cnt_skip >> 8) as u8,
            0x4C => self.cnt_draw as u8,
            0x4D => (self.cnt_draw >> 8) as u8,
            0x4E => self.cnt_cull as u8,
            0x4F => (self.cnt_cull >> 8) as u8,
            0x54 => self.vfirst as u8,
            0x55 => (self.vfirst >> 8) as u8,
            0x56 => self.ffirst as u8,
            0x57 => (self.ffirst >> 8) as u8,
            0x58 => self.faddr as u8,
            0x59 => self.nface as u8,
            0x65 => self.taddr as u8,
            0x66 => self.efirst as u8,
            0x67 => (self.efirst >> 8) as u8,
            0x68 => (self.vaddr >> 8) as u8,
            0x69 => (self.eaddr >> 8) as u8,
            0x6A => (self.nvert >> 8) as u8,
            0x6B => (self.nedge >> 8) as u8,
            0x6C => (self.faddr >> 8) as u8,
            0x6D => (self.nface >> 8) as u8,
            0x6E => (self.taddr >> 8) as u8,
            0x6F => (10 << 4) | self.ext, // RAM 주소 비트 수 10, 확장 모드
            _ => 0xFF,
        }
    }

    /// Z80 IN: `sel` 0 = 상태, 1 = 데이터 (9.0.23 `geo3d_in`)
    pub fn read(&mut self, sel: u8) -> u8 {
        if sel == 0 {
            return self.status();
        }
        let d = self.rdata(self.rptr);
        if self.rptr == 0x36 {
            self.rptr = 0x30;
        } else if self.rptr & 0xF0 == 0x40 {
            self.rptr = 0x40 | ((self.rptr + 1) & 0xF);
        } else if (0x30..0x36).contains(&self.rptr) {
            self.rptr += 1;
        }
        d
    }

    fn core_word(&mut self, wi: u8, word: u16) {
        let wi = usize::from(wi);
        if wi < 9 {
            self.cfg.m[wi] = word as i16;
        } else if wi < 12 {
            self.cfg.t[wi - 9] = word as i16;
        } else {
            match wi {
                12 => self.cfg.f = word,
                13 => self.cfg.cx = word as i16,
                14 => self.cfg.cy = word as i16,
                15 => self.cfg.znear = word as i16,
                16 => self.cfg.w = word as i16,
                17 => self.cfg.h = word as i16,
                18 | 19 => self.immv[wi - 18] = word as i16,
                20 => {
                    self.immv[2] = word as i16; // VZ 를 쓰면 계산 시작
                    self.imm = core_project(&self.cfg, &self.immv);
                    self.rptr = 0x30;
                }
                _ => {}
            }
        }
    }

    /// RTL 의 `next_idx`: 쓰고 난 뒤 인덱스가 가는 곳
    fn next_idx(i: u8) -> u8 {
        if i >> 4 == 4 {
            0x40 | ((i + 1) & 0xF)
        } else if i >> 2 == 0x15 {
            0x54 | ((i + 1) & 3)
        } else if i >> 3 == 0x0B {
            0x58 | ((i + 1) & 7)
        } else if i >> 3 == 0x0C {
            0x60 | ((i + 1) & 7)
        } else if i >> 3 == 0x0D {
            0x68 | ((i + 1) & 7)
        } else if i == 0x29 {
            0x24
        } else if i < 0x40 {
            i + 1
        } else {
            i
        }
    }

    /// Z80 OUT: `sel` 0 = 인덱스, 1 = 데이터 (9.0.23 `geo3d_out`)
    pub fn write(&mut self, sel: u8, b: u8) {
        if sel == 0 {
            self.widx = b;
            self.rptr = b;
            (self.vbc, self.ebc, self.fbc, self.tbc) = (0, 0, 0, 0);
            return;
        }
        let i = self.widx;
        let ext = self.ext != 0;
        if i < 0x2A {
            if i & 1 == 0 {
                self.lo = b;
            } else {
                self.core_word(i >> 1, u16::from(b) << 8 | u16::from(self.lo));
            }
        } else {
            match i {
                0x40 => lo8(&mut self.vaddr, b),
                0x41 => lo8(&mut self.eaddr, b),
                0x42 => lo8(&mut self.nvert, b),
                0x43 => lo8(&mut self.nedge, b),
                0x44 => self.color = b,
                0x45 => self.lop = b & 0xF,
                0x46 => self.ypage = (self.ypage & 0x700) | u16::from(b),
                0x47 => self.ypage = (self.ypage & 0xFF) | (u16::from(b & 7) << 8),
                0x48 => {
                    if b & 1 != 0 {
                        self.run(b);
                    }
                }
                0x50 => {
                    self.vbuf[usize::from(self.vbc)] = b;
                    self.vbc += 1;
                    if self.vbc == 6 {
                        let a = usize::from(self.vaddr) & (MEM - 1);
                        for k in 0..3 {
                            self.vmem[a][k] = s16(self.vbuf[2 * k], self.vbuf[2 * k + 1]);
                        }
                        self.vaddr = bump_p(ext, self.vaddr);
                        self.vbc = 0;
                    }
                }
                0x51 => {
                    self.ebuf[usize::from(self.ebc)] = b;
                    self.ebc += 1;
                    if usize::from(self.ebc) == if ext { 3 } else { 2 } {
                        let a = usize::from(self.eaddr) & (MEM - 1);
                        let eb = self.ebuf;
                        if ext {
                            self.emem[a][0] = u16::from(eb[0]) | (u16::from(eb[2] & 3) << 8);
                            self.emem[a][1] = u16::from(eb[1]) | (u16::from((eb[2] >> 2) & 3) << 8);
                        } else {
                            self.emem[a] = [u16::from(eb[0]), u16::from(eb[1])];
                        }
                        self.eaddr = bump_p(ext, self.eaddr);
                        self.ebc = 0;
                    }
                }
                0x52 => {
                    self.fbuf[usize::from(self.fbc)] = b;
                    self.fbc += 1;
                    if usize::from(self.fbc) == if ext { 12 } else { 11 } {
                        let fb = self.fbuf;
                        let a = usize::from(self.faddr) & (MEM - 1);
                        for k in 0..4 {
                            self.f_i[a][k] = u16::from(fb[k]) | if ext { u16::from((fb[4] >> (2 * k)) & 3) << 8 } else { 0 };
                        }
                        let o = usize::from(ext); // 상위 비트 바이트를 건너뜀
                        self.f_n[a] = [s16(fb[4 + o], fb[5 + o]), s16(fb[6 + o], fb[7 + o]), s16(fb[8 + o], fb[9 + o])];
                        self.f_base[a] = fb[10 + o];
                        self.faddr = bump_p(ext, self.faddr);
                        self.fbc = 0;
                    }
                }
                0x53 => {
                    self.tbuf[usize::from(self.tbc)] = b;
                    self.tbc += 1;
                    if self.tbc == 8 {
                        let a = usize::from(self.taddr) & (MEM - 1);
                        self.tmem[a] = self.tbuf;
                        self.taddr = bump_p(ext, self.taddr);
                        self.tbc = 0;
                    }
                }
                0x54 => lo8(&mut self.vfirst, b),
                0x55 => hi2(&mut self.vfirst, b),
                0x56 => lo8(&mut self.ffirst, b),
                0x57 => hi2(&mut self.ffirst, b),
                0x58 => lo8(&mut self.faddr, b),
                0x59 => lo8(&mut self.nface, b),
                0x5A | 0x5C | 0x5E => self.lo = b,
                0x5B => self.light[0] = (u16::from(b) << 8 | u16::from(self.lo)) as i16,
                0x5D => self.light[1] = (u16::from(b) << 8 | u16::from(self.lo)) as i16,
                0x5F => self.light[2] = (u16::from(b) << 8 | u16::from(self.lo)) as i16,
                0x60 => self.texx = (self.texx & 0x100) | u16::from(b),
                0x61 => self.texx = (self.texx & 0xFF) | (u16::from(b & 1) << 8),
                0x62 => self.texy = (self.texy & 0x1F00) | u16::from(b),
                0x63 => self.texy = (self.texy & 0xFF) | (u16::from(b & 0x1F) << 8),
                0x64 => self.tstride = b,
                0x65 => lo8(&mut self.taddr, b),
                0x66 => lo8(&mut self.efirst, b),
                0x67 => hi2(&mut self.efirst, b),
                0x68 => hi2(&mut self.vaddr, b),
                0x69 => hi2(&mut self.eaddr, b),
                0x6A => hi2(&mut self.nvert, b),
                0x6B => hi2(&mut self.nedge, b),
                0x6C => hi2(&mut self.faddr, b),
                0x6D => hi2(&mut self.nface, b),
                0x6E => hi2(&mut self.taddr, b),
                0x6F => self.ext = b & 1,
                _ => {}
            }
        }
        self.widx = Self::next_idx(i);
    }
}

impl Default for Geo3d {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::state::Field for Geo3d {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self.cfg; m, t, f, cx, cy, znear, w, h);
        crate::st_fields!(v, self.imm; sx, sy, z, flags);
        crate::st_fields!(v, self; immv, widx, rptr, lo, vaddr, eaddr, faddr, taddr, nvert, nedge, nface, vfirst, efirst, ffirst, ypage, texx, texy, color, lop, tstride, ext, light,
            vbuf, ebuf, fbuf, tbuf, vbc, ebc, fbc, tbc, cnt_skip, cnt_draw, cnt_cull, vmem, emem, f_i, f_n, f_base, tmem, p_sx, p_sy, p_z, p_fl, mode, tex_on, ec_n, ec_span, ec_b,
            en, ei, v_key, v_fidx, v_col, v_lvl, vn, vi, fy, fymax, floaded);
        v.leave();
    }
}


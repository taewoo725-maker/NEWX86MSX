// made in Kim.T.W. 수정일 : 2026-11-29
//! 화면 효과 커널 (구조조정 P6, 셸 `fx.rs` 의 모니터 흉내·번짐·잡음 몸통). 공개 함수는 안전하고, 기준은 [`scalar`] 판(= 옮기기 전
//! 셸 `Pix::mix3`·잡음 식을 글자 그대로 옮긴 것)이다. SSE2 판은 그 판과 **비트까지 같다**(시험 `tests::fx_*`).
//!
//! - [`tap3_row`]: 가로 세 점 섞기 `dst[x] = (c·wc + (이전 + 다음)·ws) >> shift` (점의 R·G·B 바이트마다, 가장자리는 자기 자신으로 되풀이,
//!   위 바이트는 0). 모니터 흉내의 빔 번짐 1:6:1(`wc=6, ws=1, shift=3`)과 번짐 `FxBlur`(`wc=512−2w, ws=w, shift=9`)가 쓴다.
//!   원본의 `/ (wc + 2·ws)` 는 합이 2 의 거듭제곱(8·512)이라 밀기와 같다. R·G·B 는 같은 식이라 `bgr` 순서와 상관없다.
//! - [`noise_row`]: 잡음. 점마다 선형 합동 난수 `seed = seed·1103515245 + 12345`(32비트 감김)를 한 번 더 굴려 `nz = ((seed >> 16) % (2·noise+1)) − noise` 를
//!   R·G·B 에 더하고 0~255 로 자른다(위 바이트 0). 난수 순서가 점마다 이어져야 하므로 SSE2 판은 네 줄기(레인)로 나눠 굴린다:
//!   줄기 j 는 점 4i+j 의 값을 만들고 한 번에 4 걸음(`f⁴`)씩 간다. 나머지 `%` 는 곱셈으로: x < 2¹⁶ 이고 m < 2⁸ 이면
//!   `x / m = (x·(⌊2³²/m⌋+1)) >> 32` 가 정확하다(오차 x·e < 2³² — 시험이 전수 확인).
//! - [`lcg_jump`]: 난수를 n 걸음 건너뛴 값(셸이 줄 조각마다 시작 값을 정할 때). 로그 시간.
//! - 어셈인 까닭은 [`crate::sse2`] 머리말과 같다. 고르기: 수준이 스칼라가 아니면 SSE2 (AVX2 판은 없음 — 메모리 대역이 한계라 SSE2 로 충분).

use crate::{Level, level};
use msx_types::Rgb32;

/// 잡음 난수 (9.0.23 `emu_seed` 의 선형 합동 식)
pub const LCG_A: u32 = 1_103_515_245;
pub const LCG_C: u32 = 12345;

/// 난수 한 걸음
#[inline]
pub fn lcg_step(s: u32) -> u32 {
    s.wrapping_mul(LCG_A).wrapping_add(LCG_C)
}

/// `n` 걸음 건너뛴 값. `f(x) = a·x + c` 를 거듭제곱으로 합친다(같은 함수의 거듭제곱끼리라 순서 무관)
pub fn lcg_jump(mut s: u32, mut n: u64) -> u32 {
    let (mut a, mut c) = (LCG_A, LCG_C);
    while n > 0 {
        if n & 1 != 0 {
            s = s.wrapping_mul(a).wrapping_add(c);
        }
        c = a.wrapping_mul(c).wrapping_add(c);
        a = a.wrapping_mul(a);
        n >>= 1;
    }
    s
}

/// `f^n` 의 계수 (a, c)
const fn lcg_pow(n: u32) -> (u32, u32) {
    let (mut a, mut c) = (1u32, 0u32);
    let mut i = 0;
    while i < n {
        // x → A·(a·x + c) + C
        c = LCG_A.wrapping_mul(c).wrapping_add(LCG_C);
        a = LCG_A.wrapping_mul(a);
        i += 1;
    }
    (a, c)
}

/// 기준 판 (스칼라 Rust, 옮기기 전 셸 `fx.rs` 의 식 그대로)
pub mod scalar {
    use super::lcg_step;

    /// 0x00RRGGBB(또는 BBGGRR) 점의 세 바이트
    #[inline]
    fn ch(c: u32, sh: u32) -> u32 {
        (c >> sh) & 255
    }

    /// 점 하나: `(cur·wc + (prev + next)·ws) >> shift`, 채널마다 (옛 `Pix::mix3(cur, prev, next, wc, ws, ws)` 의 `/ 합`)
    #[inline]
    pub fn tap3_px(prev: u32, cur: u32, next: u32, wc: u32, ws: u32, shift: u32) -> u32 {
        let mut o = 0u32;
        for sh in [0, 8, 16] {
            let v = (ch(cur, sh) * wc + ch(prev, sh) * ws + ch(next, sh) * ws) >> shift;
            o |= v.min(255) << sh;
        }
        o
    }

    /// 한 줄: 가장자리는 자기 자신을 이웃으로. `n` = min(`src.len()`, `dst.len()`)
    pub fn tap3_row(src: &[u32], dst: &mut [u32], wc: u32, ws: u32, shift: u32) {
        let n = src.len().min(dst.len());
        for x in 0..n {
            let prev = src[if x != 0 { x - 1 } else { 0 }];
            let next = src[if x + 1 < n { x + 1 } else { x }];
            dst[x] = tap3_px(prev, src[x], next, wc, ws, shift);
        }
    }

    /// 잡음 한 점 (옛 `Emu::render` 안의 식)
    #[inline]
    pub fn noise_px(c: u32, seed: &mut u32, noise: u32) -> u32 {
        *seed = lcg_step(*seed);
        let nz = ((*seed >> 16) % (2 * noise + 1)) as i32 - noise as i32;
        let mut o = 0u32;
        for sh in [0, 8, 16] {
            o |= ((ch(c, sh) as i32 + nz).clamp(0, 255) as u32) << sh;
        }
        o
    }

    /// 한 줄: 점마다 난수를 한 번씩 굴려 `seed` 에 이어 둔다. `n` = min(`src.len()`, `dst.len()`)
    pub fn noise_row(src: &[u32], dst: &mut [u32], seed: &mut u32, noise: u32) {
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = noise_px(s, seed, noise);
        }
    }

    // ---- 컴포지트·Yc 가로 처리 (옛 셸 `Emu::hline` 의 2~5 방식)

    /// 0x00RRGGBB 의 (R, G, B) — `bgr` 면 R 이 비트 16 (옛 셸 `Pix::r·g·b`)
    #[inline]
    fn rgb(bgr: bool, c: u32) -> (i32, i32, i32) {
        let g = ((c >> 8) & 255) as i32;
        if bgr { (((c >> 16) & 255) as i32, g, (c & 255) as i32) } else { ((c & 255) as i32, g, ((c >> 16) & 255) as i32) }
    }

    /// 점 하나 → Y·Cr·Cb (옛 `Pix::ycc`)
    #[inline]
    pub fn ycc_px(bgr: bool, c: u32) -> (i32, i32, i32) {
        let (r, g, b) = rgb(bgr, c);
        let y = (77 * r + 150 * g + 29 * b) >> 8;
        (y, r - y, b - y)
    }

    /// Y·Cr·Cb → 점 (옛 `Pix::ycc_px` + `mk`: 채널마다 0~255 로 자름)
    #[inline]
    pub fn ycc_back(bgr: bool, y: i32, cr: i32, cb: i32) -> u32 {
        let (r, b) = (y + cr, y + cb);
        let g = (256 * y - 77 * r - 29 * b) / 150;
        let (r, g, b) = (r.clamp(0, 255) as u32, g.clamp(0, 255) as u32, b.clamp(0, 255) as u32);
        if bgr { (r << 16) | (g << 8) | b } else { (b << 16) | (g << 8) | r }
    }

    /// 1단계: 줄의 Y·Cr·Cb 를 세 칸(`u32` 로 담은 `i32`)에 편다
    pub fn ycc_row(bgr: bool, src: &[u32], yy: &mut [u32], cr: &mut [u32], cb: &mut [u32]) {
        for x in 0..src.len() {
            let (y, r, b) = ycc_px(bgr, src[x]);
            (yy[x], cr[x], cb[x]) = (y as u32, r as u32, b as u32);
        }
    }

    /// 2단계: 점 `from..to` 의 필터 + 되돌리기. 색(C)은 세모 무게 — Yc `[1 2 3 2 1]/9`, 컴포지트 `[1 2 3 4 3 2 1]/16`(채도 95 %),
    /// 밝기(Y)는 Yc 그대로, 컴포지트 `[1 2 6 2 1]/12`. 가장자리(0·n−1 밖)는 끝 점을 되풀이한다.
    #[allow(clippy::too_many_arguments)]
    pub fn comp_range(bgr: bool, comp: bool, yy: &[u32], cr_: &[u32], cb_: &[u32], dst: &mut [u32], from: usize, to: usize) {
        const KC_YC: [i32; 5] = [1, 2, 3, 2, 1];
        const KC_CP: [i32; 7] = [1, 2, 3, 4, 3, 2, 1];
        let n = yy.len();
        let (hw, ks, sat): (i32, i32, i32) = if comp { (3, 16, 95) } else { (2, 9, 100) };
        let kc: &[i32] = if comp { &KC_CP } else { &KC_YC };
        for x in from..to {
            let mut y = yy[x] as i32;
            let (mut cr, mut cb) = (0i32, 0i32);
            for k in -hw..=hw {
                let q = (x as i32 + k).clamp(0, n as i32 - 1) as usize;
                cr += (cr_[q] as i32) * kc[(k + hw) as usize];
                cb += (cb_[q] as i32) * kc[(k + hw) as usize];
            }
            if comp {
                let a = yy[if x > 1 { x - 2 } else { 0 }] as i32;
                let bb = yy[if x != 0 { x - 1 } else { 0 }] as i32;
                let c = yy[if x + 1 < n { x + 1 } else { x }] as i32;
                let d = yy[if x + 2 < n { x + 2 } else { n - 1 }] as i32;
                y = (a + 2 * bb + 6 * y + 2 * c + d) / 12;
            }
            dst[x] = ycc_back(bgr, y, cr * sat / (ks * 100), cb * sat / (ks * 100));
        }
    }

    /// 컴포지트·Yc 한 줄 (`comp` = 컴포지트). `scratch` ≥ 3·n 칸. `n` = min(`src.len()`, `dst.len()`)
    pub fn comp_row(bgr: bool, comp: bool, src: &[u32], dst: &mut [u32], scratch: &mut [u32]) {
        let n = src.len().min(dst.len());
        if n == 0 {
            return;
        }
        let (yy, rest) = scratch[..3 * n].split_at_mut(n);
        let (cr, cb) = rest.split_at_mut(n);
        ycc_row(bgr, &src[..n], yy, cr, cb);
        comp_range(bgr, comp, yy, cr, cb, &mut dst[..n], 0, n);
    }

    // ---- Hq2x (옛 셸 `Pix::hq_corner`)

    /// YUV 로 닮았는지 (hq2x 문턱: Y 48, U 7, V 6)
    #[inline]
    pub fn like(bgr: bool, a: u32, b: u32) -> bool {
        if a == b {
            return true;
        }
        let ((ra, ga, ba), (rb, gb, bb)) = (rgb(bgr, a), rgb(bgr, b));
        let dy = ((ra - rb) * 299 + (ga - gb) * 587 + (ba - bb) * 114) / 1000;
        let du = (-(ra - rb) * 169 - (ga - gb) * 331 + (ba - bb) * 500) / 1000;
        let dv = ((ra - rb) * 500 - (ga - gb) * 419 - (ba - bb) * 81) / 1000;
        dy.abs() <= 48 && du.abs() <= 7 && dv.abs() <= 6
    }

    /// `(a·wa + b·wb + c·wc) / 8` (무게 합 8), 채널마다. 위 바이트 0
    #[inline]
    fn mix8(a: u32, b: u32, c: u32, wa: u32, wb: u32, wc: u32) -> u32 {
        let mut o = 0u32;
        for sh in [0, 8, 16] {
            o |= ((((a >> sh) & 255) * wa + ((b >> sh) & 255) * wb + ((c >> sh) & 255) * wc) >> 3) << sh;
        }
        o
    }

    /// 한 귀퉁이: `e` 가운데, `b` 위/아래, `d` 왼/오른, `a` 대각
    #[inline]
    pub fn hq_corner(bgr: bool, e: u32, b: u32, d: u32, a: u32) -> u32 {
        let (sb, sd) = (like(bgr, e, b), like(bgr, e, d));
        if sb && sd {
            return if like(bgr, e, a) { e } else { mix8(e, a, a, 7, 1, 0) };
        }
        if !sb && !sd {
            if like(bgr, b, d) {
                return mix8(e, b, d, 2, 3, 3);
            }
            return mix8(e, b, d, 6, 1, 1);
        }
        e
    }

    /// 덧붙인 세 줄(`pad` = 위·가운데·아래 각 `gw + 2` 칸: 앞뒤로 한 점씩 되풀이, 점 x 는 칸 x+1)에서 점 `from..gw` 의 Hq2x.
    /// 위·아래 두 줄 `o0`·`o1` (폭 `2·gw`)
    pub fn hq2x_range(bgr: bool, pad: &[u32], gw: usize, o0: &mut [u32], o1: &mut [u32], from: usize) {
        let p = gw + 2;
        let (u, c, d) = (&pad[..p], &pad[p..2 * p], &pad[2 * p..3 * p]);
        for x in from..gw {
            let (e, b, h, dd, f) = (c[x + 1], u[x + 1], d[x + 1], c[x], c[x + 2]);
            let (a, cc, g, i) = (u[x], u[x + 2], d[x], d[x + 2]);
            o0[2 * x] = hq_corner(bgr, e, b, dd, a);
            o0[2 * x + 1] = hq_corner(bgr, e, b, f, cc);
            o1[2 * x] = hq_corner(bgr, e, h, dd, g);
            o1[2 * x + 1] = hq_corner(bgr, e, h, f, i);
        }
    }

    /// 원본 세 줄(폭 `st·gw` 이상, 점 x 는 `x·st` 칸)에서 덧붙인 세 줄을 만든다 (`pad` ≥ 3·(gw+2) 칸)
    pub fn hq2x_pad(up: &[u32], cu: &[u32], dn: &[u32], st: usize, gw: usize, pad: &mut [u32]) {
        for (k, row) in [up, cu, dn].into_iter().enumerate() {
            let d = &mut pad[k * (gw + 2)..(k + 1) * (gw + 2)];
            for x in 0..gw {
                d[x + 1] = row[x * st];
            }
            d[0] = d[1];
            d[gw + 1] = d[gw];
        }
    }
}

/// `tap3` 어셈 상수 (16 바이트 정렬 — SSE 메모리 피연산자에 그대로 씀)
#[repr(C, align(16))]
struct Tap3K {
    /// 워드 쌍 (wc, ws) ×4                (+0)
    pair: [i16; 8],
    /// 0x00FFFFFF ×4                       (+16)
    mask: [u32; 4],
    /// 밀기 칸 수 (64비트 하나, psrld 의 개수 피연산자)  (+32)
    shift: [u64; 2],
}

#[repr(C)]
struct Tap3Args {
    src: *const u32,
    dst: *mut u32,
    blocks: usize,
    k: *const Tap3K,
}

/// `noise` 어셈 상수
#[repr(C, align(16))]
struct NoiseK {
    /// ⌊2³²/m⌋+1 (32비트 칸 0·2)                 (+0)
    recip: [u32; 4],
    /// 워드 쌍 (m, 0) ×4                          (+16)
    mm: [i16; 8],
    /// noise (낮은 워드만, 높은 워드 0) ×4                            (+32)
    noisew: [u16; 8],
    /// 257 ×8                                    (+48)
    c257: [u16; 8],
    /// 32비트 칸 1·3 만 켠 가면                    (+64)
    hi: [u32; 4],
    /// 0x00FFFFFF ×4                              (+80)
    mask: [u32; 4],
    /// f⁴ 의 a (칸 0·2)                           (+96)
    a4: [u32; 4],
    /// f⁴ 의 c ×4                                 (+112)
    c4: [u32; 4],
    /// 네 줄기의 지금 값 (들어갈 때 읽음)           (+128)
    lanes: [u32; 4],
}

#[repr(C)]
struct NoiseArgs {
    src: *const u32,
    dst: *mut u32,
    blocks: usize,
    k: *mut NoiseK,
}

// SAFETY(어셈 전체): 각 함수는 인자 구조체가 말하는 범위(묶음 수 × 4점)만 읽고 쓴다. 읽기는 tap3 만 앞뒤 한 점씩 더 읽는다(호출 쪽이 그 범위를 보장).
// Win64 규약을 지킨다(xmm0~5 만 쓰고 rsp 는 그대로, 방향 플래그 안 건드림). 상수 표는 16 바이트 정렬, 자료는 movdqu.
core::arch::global_asm!(
    ".text",
    // ---- 가로 세 점 섞기 (4점씩). src·dst 는 첫 계산 점을 가리킴. 앞 한 점·뒤 한 점도 읽는다
    ".p2align 4",
    ".globl msx_simd_tap3_sse2",
    "msx_simd_tap3_sse2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    "mov rdx, qword ptr [rcx + 24]",
    "test rax, rax",
    "jz 9f",
    "pxor xmm5, xmm5",
    "2:",
    "movdqu xmm0, xmmword ptr [r8]",
    "movdqu xmm1, xmmword ptr [r8 - 4]",
    "movdqu xmm2, xmmword ptr [r8 + 4]",
    // s = 앞 + 뒤 (워드)
    "movdqa xmm3, xmm1",
    "punpcklbw xmm3, xmm5",
    "movdqa xmm4, xmm2",
    "punpcklbw xmm4, xmm5",
    "paddw xmm3, xmm4", // s 점 0·1
    "punpckhbw xmm1, xmm5",
    "punpckhbw xmm2, xmm5",
    "paddw xmm1, xmm2", // s 점 2·3
    "movdqa xmm4, xmm0",
    "punpcklbw xmm4, xmm5", // c 점 0·1
    "punpckhbw xmm0, xmm5", // c 점 2·3
    // 점 0·1
    "movdqa xmm2, xmm4",
    "punpcklwd xmm2, xmm3", // 점 0 의 (c, s) 쌍 ×4
    "punpckhwd xmm4, xmm3", // 점 1
    "pmaddwd xmm2, xmmword ptr [rdx]",
    "pmaddwd xmm4, xmmword ptr [rdx]",
    "psrld xmm2, xmmword ptr [rdx + 32]",
    "psrld xmm4, xmmword ptr [rdx + 32]",
    "packssdw xmm2, xmm4",
    // 점 2·3
    "movdqa xmm3, xmm0",
    "punpcklwd xmm3, xmm1",
    "punpckhwd xmm0, xmm1",
    "pmaddwd xmm3, xmmword ptr [rdx]",
    "pmaddwd xmm0, xmmword ptr [rdx]",
    "psrld xmm3, xmmword ptr [rdx + 32]",
    "psrld xmm0, xmmword ptr [rdx + 32]",
    "packssdw xmm3, xmm0",
    "packuswb xmm2, xmm3",
    "pand xmm2, xmmword ptr [rdx + 16]",
    "movdqu xmmword ptr [r9], xmm2",
    "add r8, 16",
    "add r9, 16",
    "dec rax",
    "jnz 2b",
    "9:",
    "ret",
    // ---- 잡음 (4점씩, 네 줄기 난수)
    ".p2align 4",
    ".globl msx_simd_noise_sse2",
    "msx_simd_noise_sse2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    "mov rdx, qword ptr [rcx + 24]",
    "test rax, rax",
    "jz 9f",
    "movdqa xmm0, xmmword ptr [rdx + 128]",
    "2:",
    "movdqa xmm1, xmm0",
    "psrld xmm1, 16", // x = seed >> 16
    // q = x / m (곱셈으로)
    "movdqa xmm2, xmm1",
    "pmuludq xmm2, xmmword ptr [rdx]",
    "psrlq xmm2, 32", // q0·q2 (칸 0·2)
    "movdqa xmm3, xmm1",
    "psrlq xmm3, 32",
    "pmuludq xmm3, xmmword ptr [rdx]",
    "pand xmm3, xmmword ptr [rdx + 64]", // q1·q3 (칸 1·3)
    "por xmm2, xmm3",
    "pmaddwd xmm2, xmmword ptr [rdx + 16]", // q·m
    "psubd xmm1, xmm2", // r = x % m (0 ~ 2·noise)
    "movdqa xmm2, xmm1",
    "psubusw xmm2, xmmword ptr [rdx + 32]", // 더할 양 = max(r − noise, 0)
    "movdqa xmm3, xmmword ptr [rdx + 32]",
    "psubusw xmm3, xmm1", // 뺄 양 = max(noise − r, 0)
    // 각 칸의 값을 바이트 세 개(R·G·B)로 퍼뜨림: v·257 | v << 16
    "movdqa xmm4, xmm2",
    "pmullw xmm4, xmmword ptr [rdx + 48]",
    "pslld xmm2, 16",
    "por xmm2, xmm4",
    "movdqa xmm4, xmm3",
    "pmullw xmm4, xmmword ptr [rdx + 48]",
    "pslld xmm3, 16",
    "por xmm3, xmm4",
    "movdqu xmm4, xmmword ptr [r8]",
    "paddusb xmm4, xmm2",
    "psubusb xmm4, xmm3",
    "pand xmm4, xmmword ptr [rdx + 80]",
    "movdqu xmmword ptr [r9], xmm4",
    // 네 줄기를 4 걸음씩 (낮은 32비트 곱: 짝수 칸·홀수 칸 따로)
    "movdqa xmm5, xmm0",
    "pmuludq xmm5, xmmword ptr [rdx + 96]",
    "psrlq xmm0, 32",
    "pmuludq xmm0, xmmword ptr [rdx + 96]",
    "pshufd xmm5, xmm5, 8",
    "pshufd xmm0, xmm0, 8",
    "punpckldq xmm5, xmm0",
    "paddd xmm5, xmmword ptr [rdx + 112]",
    "movdqa xmm0, xmm5",
    "add r8, 16",
    "add r9, 16",
    "dec rax",
    "jnz 2b",
    "9:",
    "ret",
);

unsafe extern "win64" {
    fn msx_simd_tap3_sse2(a: *const Tap3Args);
    fn msx_simd_noise_sse2(a: *const NoiseArgs);
}

/// [`scalar::tap3_row`] 의 SSE2 판
pub fn tap3_row_sse2(src: &[u32], dst: &mut [u32], wc: u32, ws: u32, shift: u32) {
    let n = src.len().min(dst.len());
    // 가중치가 SIMD 범위(워드 부호 있는 곱, 합 ≤ 2³¹)를 넘으면 스칼라: 255·wc + 510·ws 가 31비트 안이고 wc·ws 가 i16 안
    if n < 6 || wc > 32767 || ws > 32767 || shift > 31 {
        scalar::tap3_row(src, dst, wc, ws, shift);
        return;
    }
    // 첫 점은 스칼라 (앞 이웃이 없음), 가운데 [1, 1+4·blocks) 는 어셈, 나머지는 스칼라
    dst[0] = scalar::tap3_px(src[0], src[0], src[1], wc, ws, shift);
    let blocks = (n - 2) / 4;
    let k = Tap3K { pair: [wc as i16, ws as i16, wc as i16, ws as i16, wc as i16, ws as i16, wc as i16, ws as i16], mask: [0x00FF_FFFF; 4], shift: [u64::from(shift); 2] };
    let a = Tap3Args { src: src[1..].as_ptr(), dst: dst[1..].as_mut_ptr(), blocks, k: &k };
    // SAFETY: 어셈은 src 의 [0, 1+4·blocks+1) 칸(앞 한 점·뒤 한 점 포함)을 읽고 dst 의 [1, 1+4·blocks) 칸을 쓴다.
    // 4·blocks ≤ n−2 라 마지막 읽기 칸 4·blocks+1 ≤ n−1 < n. SSE2 는 x86-64 기본이고 이 판은 수준이 스칼라가 아닐 때만 고른다.
    unsafe { msx_simd_tap3_sse2(&a) }
    for x in 1 + 4 * blocks..n {
        let next = src[if x + 1 < n { x + 1 } else { x }];
        dst[x] = scalar::tap3_px(src[x - 1], src[x], next, wc, ws, shift);
    }
}

/// [`scalar::noise_row`] 의 SSE2 판
pub fn noise_row_sse2(src: &[u32], dst: &mut [u32], seed: &mut u32, noise: u32) {
    let n = src.len().min(dst.len());
    // m = 2·noise+1 은 3~255 만 (곱셈 나눗셈이 정확한 범위 — 머리말). 그 밖은 스칼라
    if !(1..=127).contains(&noise) || n < 4 {
        scalar::noise_row(src, dst, seed, noise);
        return;
    }
    let m = 2 * noise + 1;
    let recip = (u32::MAX / m).wrapping_add(1); // ⌊(2³²−1)/m⌋+1 = ⌊2³²/m⌋+1 (m 이 2 의 거듭제곱이 아니면 같고, 홀수 m 은 2 의 거듭제곱이 아님)
    let blocks = n / 4;
    let (a4, c4) = const { lcg_pow(4) };
    let s1 = lcg_step(*seed);
    let s2 = lcg_step(s1);
    let s3 = lcg_step(s2);
    let s4 = lcg_step(s3);
    let mut k = NoiseK {
        recip: [recip, 0, recip, 0],
        mm: [m as i16, 0, m as i16, 0, m as i16, 0, m as i16, 0],
        noisew: [noise as u16, 0, noise as u16, 0, noise as u16, 0, noise as u16, 0],
        c257: [257; 8],
        hi: [0, u32::MAX, 0, u32::MAX],
        mask: [0x00FF_FFFF; 4],
        a4: [a4, 0, a4, 0],
        c4: [c4; 4],
        lanes: [s1, s2, s3, s4],
    };
    let a = NoiseArgs { src: src.as_ptr(), dst: dst.as_mut_ptr(), blocks, k: &mut k };
    // SAFETY: 어셈은 src 의 [0, 4·blocks) 칸을 읽고 dst 의 [0, 4·blocks) 칸을 쓰며 k 는 읽기만 한다 — 4·blocks ≤ n.
    unsafe { msx_simd_noise_sse2(&a) }
    *seed = lcg_jump(*seed, 4 * blocks as u64);
    scalar::noise_row(&src[4 * blocks..n], &mut dst[4 * blocks..n], seed, noise);
}

/// 가로 세 점 섞기 (위 머리말). 결과는 [`scalar::tap3_row`] 와 비트까지 같다
pub fn tap3_row(src: &[Rgb32], dst: &mut [Rgb32], wc: u32, ws: u32, shift: u32) {
    let (s, d) = (crate::rgb_as_u32(src), crate::rgb_as_u32_mut(dst));
    match level() {
        Level::Scalar => scalar::tap3_row(s, d, wc, ws, shift),
        _ => tap3_row_sse2(s, d, wc, ws, shift),
    }
}

/// 잡음 한 줄 (위 머리말). `seed` 는 점마다 한 걸음씩 나아간 값으로 돌아온다. 결과는 [`scalar::noise_row`] 와 비트까지 같다
pub fn noise_row(src: &[Rgb32], dst: &mut [Rgb32], seed: &mut u32, noise: u32) {
    let (s, d) = (crate::rgb_as_u32(src), crate::rgb_as_u32_mut(dst));
    match level() {
        Level::Scalar => scalar::noise_row(s, d, seed, noise),
        _ => noise_row_sse2(s, d, seed, noise),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 컴포지트·Yc 가로 처리 / Hq2x (구조조정 P6 속도 2)
// ---------------------------------------------------------------------------------------------------------------------
//
// 컴포지트: 1단계 `ycc`(점 → Y·Cr·Cb, 정수) 와 2단계 `comp`(필터 + 되돌리기)를 어셈으로. 2단계는 부동소수(f32)로 한다 — 모든 중간 값이 24비트
// 정수(2^24 미만)라 곱셈·덧셈이 정확하고, `/ 12`·`/ 1600`·`/ 150` 같은 나눗셈은 정확히 나눠지는 값은 IEEE 가 정확히 내고 아니면 0 에서 1/1600 이상
// 떨어져 있어(몫 ≤ 700 이라 f32 오차 ≤ 6e-5) `cvttps2dq`(0 쪽으로 자름 = 러스트 정수 `/`)가 스칼라 판과 같은 정수를 준다. 자르기(0~255)는 몫을
// 자르기 전 부동소수에서 해도 같다(한계가 정수). 시험이 무작위 수만 줄로 확인.
//
// Hq2x: 4점씩. 닮음(`like`)의 `/ 1000` 은 `|dy| ≤ 48 ⟺ |Σ계수·차| < 49000` 으로 바꾼다(0 쪽으로 자르는 나눗셈의 문턱 — 나눗셈 없음; U 8000, V 7000).
// 그래서 점마다 Y·U·V 의 1000 배 값(정수)을 한 번 만들어 두고 두 값의 차의 절댓값을 문턱과 견준다. 섞기는 무게 합이 모두 8 이라 `>> 3`.

#[repr(C, align(16))]
struct CompK {
    /// 색 무게 7 개 (f32 x4 씩, 점 -3..+3)             (+0)
    kc: [[f32; 4]; 7],
    /// 밝기 무게 5 개 (점 -2..+2)                       (+112)
    ky: [[f32; 4]; 5],
    /// 밝기 나누기 수 (12 또는 1)                       (+192)
    ydiv: [f32; 4],
    /// 채도 (95 또는 100)                              (+208)
    sat: [f32; 4],
    /// 색 나누기 수 (ks*100)                           (+224)
    cden: [f32; 4],
    /// 256, 77, 29, 150, 0, 255                        (+240 ~ +320)
    c256: [f32; 4],
    c77: [f32; 4],
    c29: [f32; 4],
    c150: [f32; 4],
    zero: [f32; 4],
    c255: [f32; 4],
    /// R·B 가 놓이는 비트 칸 수 (시프트 개수 피연산자)    (+336, +352)
    rsh: [u64; 2],
    bsh: [u64; 2],
}

#[repr(C)]
struct CompArgs {
    yy: *const u32,
    cr: *const u32,
    cb: *const u32,
    dst: *mut u32,
    blocks: usize,
    k: *const CompK,
}

#[repr(C, align(16))]
struct YccK {
    m255: [u32; 4],
    rsh: [u64; 2],
    bsh: [u64; 2],
    c77: [u32; 4],
    c150: [u32; 4],
    c29: [u32; 4],
}

#[repr(C)]
struct YccArgs {
    src: *const u32,
    yy: *mut u32,
    cr: *mut u32,
    cb: *mut u32,
    blocks: usize,
    k: *const YccK,
}

#[repr(C, align(16))]
struct HqK {
    m255: [u32; 4],     // +0
    mg16: [u32; 4],     // +16   0x00FF0000
    rsh: [u64; 2],      // +32
    bsh: [u64; 2],      // +48
    c_y: [[i16; 8]; 2], // +64 (r·g 쌍), +80 (b 쌍)
    c_u: [[i16; 8]; 2], // +96, +112
    c_v: [[i16; 8]; 2], // +128, +144
    t_y: [u32; 4],      // +160  49000
    t_u: [u32; 4],      // +176  8000
    t_v: [u32; 4],      // +192  7000
    w2: [u16; 8],       // +208
    w3: [u16; 8],       // +224
    w6: [u16; 8],       // +240
    w7: [u16; 8],       // +256
    m24: [u32; 4],      // +272  0x00FFFFFF
    zero: [u32; 4],     // +288
}

#[repr(C)]
struct HqArgs {
    u: *const u32,
    c: *const u32,
    d: *const u32,
    o0: *mut u32,
    o1: *mut u32,
    blocks: usize,
    k: *const HqK,
}

// SAFETY(어셈 전체): 각 함수는 인자 구조체가 말하는 범위(묶음 수 x 4점)만 읽고 쓴다(읽기는 comp 가 앞뒤 3 점, hq 가 앞뒤 한 점씩 더 — 호출 쪽이 보장).
// Win64 규약: xmm0~5 와 rax·rcx·rdx·r8~r11 만 쓰고, 스택 칸(hq)은 들어갈 때 rsp 를 내리고 나갈 때 되돌린다. 방향 플래그 안 건드림.
// 상수 표는 16 바이트 정렬, 자료는 movdqu.
core::arch::global_asm!(
    ".text",
    // 탭 하나 더하기: acc += float(int32 [reg+off]) * [rdx + koff]  (xmm5 를 임시로)
    ".macro ACC acc, reg, off, koff",
    "movdqu xmm5, xmmword ptr [\\reg + \\off]",
    "cvtdq2ps xmm5, xmm5",
    "mulps xmm5, xmmword ptr [rdx + \\koff]",
    "addps \\acc, xmm5",
    ".endm",
    // ---- ycc: 점 -> Y·Cr·Cb (4점씩)
    ".p2align 4",
    ".globl msx_simd_ycc_sse2",
    "msx_simd_ycc_sse2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rax, qword ptr [rcx + 32]",
    "mov rdx, qword ptr [rcx + 40]",
    "test rax, rax",
    "jz 9f",
    "2:",
    "movdqu xmm0, xmmword ptr [r8]",
    "movdqa xmm1, xmm0",
    "psrld xmm1, xmmword ptr [rdx + 16]", // R
    "pand xmm1, xmmword ptr [rdx]",
    "movdqa xmm2, xmm0",
    "psrld xmm2, 8", // G
    "pand xmm2, xmmword ptr [rdx]",
    "psrld xmm0, xmmword ptr [rdx + 32]", // B
    "pand xmm0, xmmword ptr [rdx]",
    "movdqa xmm3, xmm1",
    "pmaddwd xmm3, xmmword ptr [rdx + 48]", // 77 r
    "movdqa xmm4, xmm2",
    "pmaddwd xmm4, xmmword ptr [rdx + 64]", // 150 g
    "paddd xmm3, xmm4",
    "movdqa xmm4, xmm0",
    "pmaddwd xmm4, xmmword ptr [rdx + 80]", // 29 b
    "paddd xmm3, xmm4",
    "psrld xmm3, 8", // y
    "psubd xmm1, xmm3", // cr
    "psubd xmm0, xmm3", // cb
    "movdqu xmmword ptr [r9], xmm3",
    "movdqu xmmword ptr [r10], xmm1",
    "movdqu xmmword ptr [r11], xmm0",
    "add r8, 16",
    "add r9, 16",
    "add r10, 16",
    "add r11, 16",
    "dec rax",
    "jnz 2b",
    "9:",
    "ret",
    // ---- comp: 필터 + 되돌리기 (4점씩). yy·cr·cb·dst 는 첫 계산 점을 가리킴. 앞 3 점·뒤 3 점도 읽는다
    ".p2align 4",
    ".globl msx_simd_comp_sse2",
    "msx_simd_comp_sse2:",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rax, qword ptr [rcx + 32]",
    "mov rdx, qword ptr [rcx + 40]",
    "test rax, rax",
    "jz 9f",
    "2:",
    // 밝기 y (xmm2)
    "xorps xmm2, xmm2",
    "ACC xmm2, r8, -8, 112",
    "ACC xmm2, r8, -4, 128",
    "ACC xmm2, r8, 0, 144",
    "ACC xmm2, r8, 4, 160",
    "ACC xmm2, r8, 8, 176",
    "divps xmm2, xmmword ptr [rdx + 192]",
    "cvttps2dq xmm2, xmm2",
    "cvtdq2ps xmm2, xmm2",
    // 색 cr (xmm0), cb (xmm1)
    "xorps xmm0, xmm0",
    "ACC xmm0, r9, -12, 0",
    "ACC xmm0, r9, -8, 16",
    "ACC xmm0, r9, -4, 32",
    "ACC xmm0, r9, 0, 48",
    "ACC xmm0, r9, 4, 64",
    "ACC xmm0, r9, 8, 80",
    "ACC xmm0, r9, 12, 96",
    "mulps xmm0, xmmword ptr [rdx + 208]",
    "divps xmm0, xmmword ptr [rdx + 224]",
    "cvttps2dq xmm0, xmm0",
    "cvtdq2ps xmm0, xmm0",
    "xorps xmm1, xmm1",
    "ACC xmm1, r10, -12, 0",
    "ACC xmm1, r10, -8, 16",
    "ACC xmm1, r10, -4, 32",
    "ACC xmm1, r10, 0, 48",
    "ACC xmm1, r10, 4, 64",
    "ACC xmm1, r10, 8, 80",
    "ACC xmm1, r10, 12, 96",
    "mulps xmm1, xmmword ptr [rdx + 208]",
    "divps xmm1, xmmword ptr [rdx + 224]",
    "cvttps2dq xmm1, xmm1",
    "cvtdq2ps xmm1, xmm1",
    // r = y + cr (xmm3), b = y + cb (xmm4), g = (256 y - 77 r - 29 b) / 150 (xmm5)
    "movaps xmm3, xmm2",
    "addps xmm3, xmm0",
    "movaps xmm4, xmm2",
    "addps xmm4, xmm1",
    "movaps xmm5, xmm2",
    "mulps xmm5, xmmword ptr [rdx + 240]",
    "movaps xmm0, xmm3",
    "mulps xmm0, xmmword ptr [rdx + 256]",
    "subps xmm5, xmm0",
    "movaps xmm1, xmm4",
    "mulps xmm1, xmmword ptr [rdx + 272]",
    "subps xmm5, xmm1",
    "divps xmm5, xmmword ptr [rdx + 288]",
    // 0~255 로 자르고 정수로
    "maxps xmm3, xmmword ptr [rdx + 304]",
    "minps xmm3, xmmword ptr [rdx + 320]",
    "maxps xmm4, xmmword ptr [rdx + 304]",
    "minps xmm4, xmmword ptr [rdx + 320]",
    "maxps xmm5, xmmword ptr [rdx + 304]",
    "minps xmm5, xmmword ptr [rdx + 320]",
    "cvttps2dq xmm3, xmm3",
    "cvttps2dq xmm4, xmm4",
    "cvttps2dq xmm5, xmm5",
    "pslld xmm3, xmmword ptr [rdx + 336]",
    "pslld xmm4, xmmword ptr [rdx + 352]",
    "pslld xmm5, 8",
    "por xmm3, xmm4",
    "por xmm3, xmm5",
    "movdqu xmmword ptr [r11], xmm3",
    "add r8, 16",
    "add r9, 16",
    "add r10, 16",
    "add r11, 16",
    "dec rax",
    "jnz 2b",
    "9:",
    "ret",
    // ---- Hq2x. 스택 칸: 점 9 개 [0,144) · 점마다 Y·U·V [144,576) · 닮음 가면 12 개 [576,768) · 귀퉁이 4 개 [768,832) · 임시 3 개 [832,880)
    // 점 번호 a0 b1 c2 d3 e4 f5 g6 h7 i8 (칸 16·k), 가면 eb0 eh1 ed2 ef3 ea4 ec5 eg6 ei7 bd8 bf9 hd10 hf11 (칸 576+16·m)
    // 점 읽고 Y·U·V 의 1000 배 만들기: LOADPIX reg, off, pix_slot, yuv_slot
    ".macro LOADPIX reg, off, p, y",
    "movdqu xmm0, xmmword ptr [\\reg + \\off]",
    "movdqa xmmword ptr [rsp + \\p], xmm0",
    "movdqa xmm1, xmm0",
    "psrld xmm1, xmmword ptr [rdx + 32]",
    "pand xmm1, xmmword ptr [rdx]", // r
    "movdqa xmm2, xmm0",
    "pslld xmm2, 8",
    "pand xmm2, xmmword ptr [rdx + 16]",
    "por xmm1, xmm2", // r | g << 16
    "psrld xmm0, xmmword ptr [rdx + 48]",
    "pand xmm0, xmmword ptr [rdx]", // b
    "movdqa xmm2, xmm1",
    "pmaddwd xmm2, xmmword ptr [rdx + 64]",
    "movdqa xmm3, xmm0",
    "pmaddwd xmm3, xmmword ptr [rdx + 80]",
    "paddd xmm2, xmm3",
    "movdqa xmmword ptr [rsp + \\y], xmm2",
    "movdqa xmm2, xmm1",
    "pmaddwd xmm2, xmmword ptr [rdx + 96]",
    "movdqa xmm3, xmm0",
    "pmaddwd xmm3, xmmword ptr [rdx + 112]",
    "paddd xmm2, xmm3",
    "movdqa xmmword ptr [rsp + \\y + 16], xmm2",
    "movdqa xmm2, xmm1",
    "pmaddwd xmm2, xmmword ptr [rdx + 128]",
    "movdqa xmm3, xmm0",
    "pmaddwd xmm3, xmmword ptr [rdx + 144]",
    "paddd xmm2, xmm3",
    "movdqa xmmword ptr [rsp + \\y + 32], xmm2",
    ".endm",
    // 닮음 가면: LIKE mask, p, q (Y·U·V 칸 번호 p·q = 144+48k) — |차| < 문턱 이 셋 다
    ".macro LIKE m, p, q",
    "movdqa xmm0, xmmword ptr [rsp + \\p]",
    "psubd xmm0, xmmword ptr [rsp + \\q]",
    "movdqa xmm1, xmm0",
    "psrad xmm1, 31",
    "pxor xmm0, xmm1",
    "psubd xmm0, xmm1",
    "movdqa xmm3, xmmword ptr [rdx + 160]",
    "pcmpgtd xmm3, xmm0",
    "movdqa xmm0, xmmword ptr [rsp + \\p + 16]",
    "psubd xmm0, xmmword ptr [rsp + \\q + 16]",
    "movdqa xmm1, xmm0",
    "psrad xmm1, 31",
    "pxor xmm0, xmm1",
    "psubd xmm0, xmm1",
    "movdqa xmm4, xmmword ptr [rdx + 176]",
    "pcmpgtd xmm4, xmm0",
    "pand xmm3, xmm4",
    "movdqa xmm0, xmmword ptr [rsp + \\p + 32]",
    "psubd xmm0, xmmword ptr [rsp + \\q + 32]",
    "movdqa xmm1, xmm0",
    "psrad xmm1, 31",
    "pxor xmm0, xmm1",
    "psubd xmm0, xmm1",
    "movdqa xmm4, xmmword ptr [rdx + 192]",
    "pcmpgtd xmm4, xmm0",
    "pand xmm3, xmm4",
    "movdqa xmmword ptr [rsp + \\m], xmm3",
    ".endm",
    // 섞기 반쪽 (낮은 반 punpcklbw / 높은 반 punpckhbw): 결과 m71 -> xmm0, m233 -> xmm2, m611 -> xmm3 (워드, >> 3 까지)
    ".macro MIXHALF up, pv, ph, pd",
    "movdqa xmm0, xmmword ptr [rsp + 64]",
    "\\up xmm0, xmmword ptr [rdx + 288]", // E
    "movdqa xmm1, xmmword ptr [rsp + \\pv]",
    "\\up xmm1, xmmword ptr [rdx + 288]", // V
    "movdqa xmm2, xmmword ptr [rsp + \\ph]",
    "\\up xmm2, xmmword ptr [rdx + 288]", // H
    "paddw xmm1, xmm2", // S = V + H
    "movdqa xmm2, xmm0",
    "pmullw xmm2, xmmword ptr [rdx + 208]",
    "movdqa xmm3, xmm1",
    "pmullw xmm3, xmmword ptr [rdx + 224]",
    "paddw xmm2, xmm3", // 2E + 3S
    "movdqa xmm3, xmm0",
    "pmullw xmm3, xmmword ptr [rdx + 240]",
    "paddw xmm3, xmm1", // 6E + S
    "movdqa xmm1, xmmword ptr [rsp + \\pd]",
    "\\up xmm1, xmmword ptr [rdx + 288]", // A
    "pmullw xmm0, xmmword ptr [rdx + 256]",
    "paddw xmm0, xmm1", // 7E + A
    "psrlw xmm0, 3",
    "psrlw xmm2, 3",
    "psrlw xmm3, 3",
    ".endm",
    // 귀퉁이 하나: CORNER pv, ph, pd, msb, msd, mea, mvd, out (모두 스택 칸 번호)
    ".macro CORNER pv, ph, pd, msb, msd, mea, mvd, out",
    "MIXHALF punpcklbw, \\pv, \\ph, \\pd",
    "movdqa xmmword ptr [rsp + 832], xmm0",
    "movdqa xmmword ptr [rsp + 848], xmm2",
    "movdqa xmmword ptr [rsp + 864], xmm3",
    "MIXHALF punpckhbw, \\pv, \\ph, \\pd",
    "movdqa xmm1, xmmword ptr [rsp + 832]",
    "packuswb xmm1, xmm0", // m71 바이트
    "movdqa xmm4, xmmword ptr [rsp + 848]",
    "packuswb xmm4, xmm2", // m233
    "movdqa xmm5, xmmword ptr [rsp + 864]",
    "packuswb xmm5, xmm3", // m611
    "pand xmm1, xmmword ptr [rdx + 272]",
    "pand xmm4, xmmword ptr [rdx + 272]",
    "pand xmm5, xmmword ptr [rdx + 272]",
    // r_none = (v~hz) ? m233 : m611 -> xmm0
    "movdqa xmm0, xmmword ptr [rsp + \\mvd]",
    "pand xmm4, xmm0",
    "pandn xmm0, xmm5",
    "por xmm0, xmm4",
    // r_both = (e~diag) ? e : m71 -> xmm2
    "movdqa xmm2, xmmword ptr [rsp + \\mea]",
    "movdqa xmm3, xmmword ptr [rsp + 64]",
    "pand xmm3, xmm2",
    "pandn xmm2, xmm1",
    "por xmm2, xmm3",
    // 둘 다 닮음이면 r_both, 둘 다 안 닮음이면 r_none, 아니면 e
    "movdqa xmm1, xmmword ptr [rsp + 64]",
    "movdqa xmm3, xmm1",
    "pxor xmm3, xmm2",
    "movdqa xmm4, xmmword ptr [rsp + \\msb]",
    "pand xmm4, xmmword ptr [rsp + \\msd]",
    "pand xmm3, xmm4",
    "pxor xmm1, xmm3",
    "movdqa xmm3, xmmword ptr [rsp + \\msb]",
    "por xmm3, xmmword ptr [rsp + \\msd]",
    "pcmpeqd xmm5, xmm5",
    "pxor xmm3, xmm5",
    "movdqa xmm4, xmm1",
    "pxor xmm4, xmm0",
    "pand xmm4, xmm3",
    "pxor xmm1, xmm4",
    "movdqa xmmword ptr [rsp + \\out], xmm1",
    ".endm",
    ".p2align 4",
    ".globl msx_simd_hq2x_sse2",
    "msx_simd_hq2x_sse2:",
    "mov rdx, qword ptr [rcx + 48]",
    "mov r8, qword ptr [rcx]",
    "mov r9, qword ptr [rcx + 8]",
    "mov r10, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov rax, qword ptr [rcx + 32]",
    "mov rcx, qword ptr [rcx + 40]",
    "test rcx, rcx",
    "jz 9f",
    "sub rsp, 888",
    "2:",
    "LOADPIX r8, -4, 0, 144",
    "LOADPIX r8, 0, 16, 192",
    "LOADPIX r8, 4, 32, 240",
    "LOADPIX r9, -4, 48, 288",
    "LOADPIX r9, 0, 64, 336",
    "LOADPIX r9, 4, 80, 384",
    "LOADPIX r10, -4, 96, 432",
    "LOADPIX r10, 0, 112, 480",
    "LOADPIX r10, 4, 128, 528",
    // 닮음 (YUV 칸: a144 b192 c240 d288 e336 f384 g432 h480 i528)
    "LIKE 576, 336, 192", // eb
    "LIKE 592, 336, 480", // eh
    "LIKE 608, 336, 288", // ed
    "LIKE 624, 336, 384", // ef
    "LIKE 640, 336, 144", // ea
    "LIKE 656, 336, 240", // ec
    "LIKE 672, 336, 432", // eg
    "LIKE 688, 336, 528", // ei
    "LIKE 704, 192, 288", // bd
    "LIKE 720, 192, 384", // bf
    "LIKE 736, 480, 288", // hd
    "LIKE 752, 480, 384", // hf
    // CORNER v, h, diag, msb, msd, mea, mvd, out
    "CORNER 16, 48, 0, 576, 608, 640, 704, 768", // e0: (e, b, d, a)
    "CORNER 16, 80, 32, 576, 624, 656, 720, 784", // e1: (e, b, f, c)
    "CORNER 112, 48, 96, 592, 608, 672, 736, 800", // e2: (e, h, d, g)
    "CORNER 112, 80, 128, 592, 624, 688, 752, 816", // e3: (e, h, f, i)
    // 끼워 쓰기: 위 줄 = e0 e1 ..., 아래 줄 = e2 e3 ...
    "movdqa xmm0, xmmword ptr [rsp + 768]",
    "movdqa xmm1, xmm0",
    "punpckldq xmm0, xmmword ptr [rsp + 784]",
    "punpckhdq xmm1, xmmword ptr [rsp + 784]",
    "movdqu xmmword ptr [r11], xmm0",
    "movdqu xmmword ptr [r11 + 16], xmm1",
    "movdqa xmm0, xmmword ptr [rsp + 800]",
    "movdqa xmm1, xmm0",
    "punpckldq xmm0, xmmword ptr [rsp + 816]",
    "punpckhdq xmm1, xmmword ptr [rsp + 816]",
    "movdqu xmmword ptr [rax], xmm0",
    "movdqu xmmword ptr [rax + 16], xmm1",
    "add r8, 16",
    "add r9, 16",
    "add r10, 16",
    "add r11, 32",
    "add rax, 32",
    "dec rcx",
    "jnz 2b",
    "add rsp, 888",
    "9:",
    "ret",
);

unsafe extern "win64" {
    fn msx_simd_ycc_sse2(a: *const YccArgs);
    fn msx_simd_comp_sse2(a: *const CompArgs);
    fn msx_simd_hq2x_sse2(a: *const HqArgs);
}

#[inline]
fn bc(v: f32) -> [f32; 4] {
    [v; 4]
}

/// [`scalar::comp_row`] 의 SSE2 판 (`scratch` ≥ 3·n 칸)
pub fn comp_row_sse2(bgr: bool, comp: bool, src: &[u32], dst: &mut [u32], scratch: &mut [u32]) {
    let n = src.len().min(dst.len());
    if n < 12 {
        scalar::comp_row(bgr, comp, src, dst, scratch);
        return;
    }
    let (yy, rest) = scratch[..3 * n].split_at_mut(n);
    let (cr, cb) = rest.split_at_mut(n);
    let (rsh, bsh) = if bgr { (16u64, 0u64) } else { (0, 16) };
    let yk = YccK { m255: [255; 4], rsh: [rsh; 2], bsh: [bsh; 2], c77: [77; 4], c150: [150; 4], c29: [29; 4] };
    let blocks = n / 4;
    let a = YccArgs { src: src.as_ptr(), yy: yy.as_mut_ptr(), cr: cr.as_mut_ptr(), cb: cb.as_mut_ptr(), blocks, k: &yk };
    // SAFETY: 어셈은 src·yy·cr·cb 의 [0, 4·blocks) 칸만 읽고(쓰고) 4·blocks ≤ n.
    unsafe { msx_simd_ycc_sse2(&a) }
    scalar::ycc_row(bgr, &src[4 * blocks..n], &mut yy[4 * blocks..], &mut cr[4 * blocks..], &mut cb[4 * blocks..]);
    // 필터: 앞 3 점·뒤쪽 남는 점은 스칼라, 가운데 [3, 3 + 4·blocks2) 는 어셈
    let (kc, ks, sat): (&[f32; 7], f32, f32) = if comp { (&[1., 2., 3., 4., 3., 2., 1.], 16., 95.) } else { (&[0., 1., 2., 3., 2., 1., 0.], 9., 100.) };
    let (ky, ydiv): (&[f32; 5], f32) = if comp { (&[1., 2., 6., 2., 1.], 12.) } else { (&[0., 0., 1., 0., 0.], 1.) };
    let k = CompK {
        kc: [bc(kc[0]), bc(kc[1]), bc(kc[2]), bc(kc[3]), bc(kc[4]), bc(kc[5]), bc(kc[6])],
        ky: [bc(ky[0]), bc(ky[1]), bc(ky[2]), bc(ky[3]), bc(ky[4])],
        ydiv: bc(ydiv),
        sat: bc(sat),
        cden: bc(ks * 100.),
        c256: bc(256.),
        c77: bc(77.),
        c29: bc(29.),
        c150: bc(150.),
        zero: bc(0.),
        c255: bc(255.),
        rsh: [rsh; 2],
        bsh: [bsh; 2],
    };
    let blocks2 = (n - 6) / 4;
    scalar::comp_range(bgr, comp, yy, cr, cb, &mut dst[..n], 0, 3);
    let a = CompArgs { yy: yy[3..].as_ptr(), cr: cr[3..].as_ptr(), cb: cb[3..].as_ptr(), dst: dst[3..].as_mut_ptr(), blocks: blocks2, k: &k };
    // SAFETY: 어셈은 [3 − 3, 3 + 4·blocks2 + 3) 칸을 읽고(4·blocks2 ≤ n − 6 이라 마지막 읽기 칸 4·blocks2 + 5 ≤ n − 1 < n) dst 의 [3, 3 + 4·blocks2) 칸을 쓴다.
    unsafe { msx_simd_comp_sse2(&a) }
    scalar::comp_range(bgr, comp, yy, cr, cb, &mut dst[..n], 3 + 4 * blocks2, n);
}

/// [`scalar::hq2x_range`] 의 SSE2 판. `pad` = [`scalar::hq2x_pad`] 가 만든 덧붙인 세 줄. 점 `0..gw` 전부 쓴다
pub fn hq2x_sse2(bgr: bool, pad: &[u32], gw: usize, o0: &mut [u32], o1: &mut [u32]) {
    let p = gw + 2;
    let blocks = gw / 4;
    assert!(pad.len() >= 3 * p && o0.len() >= 2 * gw && o1.len() >= 2 * gw);
    if blocks > 0 {
        let (rsh, bsh) = if bgr { (16u64, 0u64) } else { (0, 16) };
        let w = |a: i16, b: i16| [a, b, a, b, a, b, a, b];
        let k = HqK {
            m255: [255; 4],
            mg16: [0x00FF_0000; 4],
            rsh: [rsh; 2],
            bsh: [bsh; 2],
            c_y: [w(299, 587), w(114, 0)],
            c_u: [w(-169, -331), w(500, 0)],
            c_v: [w(500, -419), w(-81, 0)],
            t_y: [49000; 4],
            t_u: [8000; 4],
            t_v: [7000; 4],
            w2: [2; 8],
            w3: [3; 8],
            w6: [6; 8],
            w7: [7; 8],
            m24: [0x00FF_FFFF; 4],
            zero: [0; 4],
        };
        let a = HqArgs { u: pad[1..].as_ptr(), c: pad[p + 1..].as_ptr(), d: pad[2 * p + 1..].as_ptr(), o0: o0.as_mut_ptr(), o1: o1.as_mut_ptr(), blocks, k: &k };
        // SAFETY: 어셈은 세 줄의 칸 [0, 4·blocks + 2) (= 덧붙인 줄 안, 4·blocks ≤ gw)를 읽고 o0·o1 의 [0, 8·blocks) 칸을 쓴다(8·blocks ≤ 2·gw).
        unsafe { msx_simd_hq2x_sse2(&a) }
    }
    scalar::hq2x_range(bgr, pad, gw, o0, o1, 4 * blocks);
}

/// 컴포지트·Yc 한 줄 (`comp` = 컴포지트, `bgr` = R 이 비트 16). `scratch` ≥ 3·n 칸. 결과는 [`scalar::comp_row`] 와 비트까지 같다
pub fn comp_row(bgr: bool, comp: bool, src: &[Rgb32], dst: &mut [Rgb32], scratch: &mut [u32]) {
    let (s, d) = (crate::rgb_as_u32(src), crate::rgb_as_u32_mut(dst));
    match level() {
        Level::Scalar => scalar::comp_row(bgr, comp, s, d, scratch),
        _ => comp_row_sse2(bgr, comp, s, d, scratch),
    }
}

/// Hq2x 한 줄 쌍. `up`·`cu`·`dn` = 위·가운데·아래 원본 줄(점 x 는 `x·st` 칸), `gw` = 점 수. 위·아래 출력 줄 `o0`·`o1` (폭 `2·gw`).
/// `scratch` ≥ 3·(gw+2) 칸. 결과는 [`scalar::hq2x_range`] 와 비트까지 같다
#[allow(clippy::too_many_arguments)]
pub fn hq2x_row(bgr: bool, up: &[Rgb32], cu: &[Rgb32], dn: &[Rgb32], st: usize, gw: usize, o0: &mut [Rgb32], o1: &mut [Rgb32], scratch: &mut [u32]) {
    if gw == 0 {
        return;
    }
    let (up, cu, dn) = (crate::rgb_as_u32(up), crate::rgb_as_u32(cu), crate::rgb_as_u32(dn));
    let (o0, o1) = (crate::rgb_as_u32_mut(o0), crate::rgb_as_u32_mut(o1));
    let pad = &mut scratch[..3 * (gw + 2)];
    scalar::hq2x_pad(up, cu, dn, st, gw, pad);
    match level() {
        Level::Scalar => scalar::hq2x_range(bgr, pad, gw, o0, o1, 0),
        _ => hq2x_sse2(bgr, pad, gw, o0, o1),
    }
}

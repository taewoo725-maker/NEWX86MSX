// made in Kim.T.W. 수정일 : 2026-11-28
//! H.264 디블로킹 필터 커널 (구조조정 P6). Main/High(OpenH264 이식 `msx_codec::oh264::deblock`)와 Baseline(h264bsd 이식
//! `msx_codec::h264::deblock`)이 같이 쓴다. 공개 함수는 안전하고, 기준은 [`scalar`] 판(= 옮기기 전 `oh264::deblock` 의 원본
//! `deblocking_common.cpp` 이식 글자 그대로)이다. SSE2 판은 그 판과 **비트까지 같다**(시험 `tests::deblock_*`).
//!
//! - 모양: 한 번 부를 때 경계 하나(휘도 16점·색차 8점). `stride_x` = 경계를 가로지르는 방향(p3..q3 사이) 간격, `stride_y` = 경계를 따라가는 방향.
//!   * 수평 경계(`stride_x = 줄 간격, stride_y = 1`): 줄마다 연속된 16(8)점 → SSE2 가 그대로 읽고 씀
//!   * 수직 경계(`stride_x = 1, stride_y = 줄 간격`): 16(8)줄 × 8(4)점을 작은 칸에 옮겨(전치) 같은 SSE2 몸통으로 거른 뒤 바뀐 줄만 되돌려 씀
//!   * 그 밖의 간격(줄끼리 겹치는 좁은 간격 포함)·범위 밖 값(`alpha`·`beta` 가 0..=255 밖)은 스칼라 판
//! - 면 밖으로 나가는 호출(원본은 정의되지 않은 동작)은 스칼라 판처럼 아무것도 하지 않는다(`span_ok`).
//! - SSE2 몸통은 16비트 칸 8개씩(점 8개) 계산한다: 식의 모든 중간값이 ±2100 안이라 16비트에서 넘치지 않고, `>>` 는 산술 밀기(psraw),
//!   (p0+q0+1)>>1 은 pavgw, 0~255 자르기는 packuswb 의 포화 — 스칼라 판의 i32 계산과 같은 값이다.
//! - 어셈인 까닭은 [`crate::sse2`] 머리말과 같다(UEFI 타깃은 소프트 플로트라 `#[target_feature]` 를 거절). 고르기: 수준이 스칼라가 아니면 SSE2.

use crate::{Level, level};

/// 기준 판: 옮기기 전 `msx_codec::oh264::deblock` 의 필터 층(원본 `deblocking_common.cpp`) 글자 그대로
pub mod scalar {
    /// 원본 `WelsClip1` (macros.h:186): 0..255 로 자름
    #[inline]
    fn clip1(x: i32) -> u8 {
        if x & !255 != 0 { (x.wrapping_neg() >> 31) as u8 } else { x as u8 }
    }

    /// 원본 `WELS_CLIP3`
    #[inline]
    fn clip3(x: i32, lo: i32, hi: i32) -> i32 {
        if x < lo {
            lo
        } else if x > hi {
            hi
        } else {
            x
        }
    }

    /// 한 번 부를 때 건드리는 칸이 면 안에 다 드는지 (`n` 번 반복, 가로 방향 `sx` 로 `-back..=fwd` 칸, 반복마다 `sy`). 안 들면 아무것도 안 함 (원본은 정의되지 않은 동작)
    pub(crate) fn span_ok(len: usize, off: usize, sx: isize, sy: isize, n: isize, back: isize, fwd: isize) -> bool {
        let a = -back * sx;
        let b = fwd * sx;
        let c = (n - 1) * sy;
        let lo = off as i64 + a.min(b) as i64 + c.min(0) as i64;
        let hi = off as i64 + a.max(b) as i64 + c.max(0) as i64;
        lo >= 0 && hi < len as i64
    }

    /// 원본 `DeblockLumaLt4_c` (deblocking_common.cpp:5): bS < 4 휘도 16점. `tc[i/4] < 0` 인 4점은 건너뜀
    pub fn deblock_luma_lt4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
        if !span_ok(pix.len(), off, stride_x, stride_y, 16, 4, 3) {
            return;
        }
        let mut o = off as isize;
        for i in 0..16 {
            let tc0 = i32::from(tc[i >> 2]);
            if tc0 >= 0 {
                let at = |k: isize| (o + k * stride_x) as usize;
                let p0 = i32::from(pix[at(-1)]);
                let p1 = i32::from(pix[at(-2)]);
                let p2 = i32::from(pix[at(-3)]);
                let q0 = i32::from(pix[at(0)]);
                let q1 = i32::from(pix[at(1)]);
                let q2 = i32::from(pix[at(2)]);
                let b_p0q0 = (p0 - q0).abs() < alpha;
                let b_p1p0 = (p1 - p0).abs() < beta;
                let b_q1q0 = (q1 - q0).abs() < beta;
                let mut tcv = tc0;
                if b_p0q0 && b_p1p0 && b_q1q0 {
                    let b_p2p0 = (p2 - p0).abs() < beta;
                    let b_q2q0 = (q2 - q0).abs() < beta;
                    if b_p2p0 {
                        pix[at(-2)] = (p1 + clip3((p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1, -tc0, tc0)) as u8;
                        tcv += 1;
                    }
                    if b_q2q0 {
                        pix[at(1)] = (q1 + clip3((q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1, -tc0, tc0)) as u8;
                        tcv += 1;
                    }
                    let deta = clip3((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3, -tcv, tcv);
                    pix[at(-1)] = clip1(p0 + deta);
                    pix[at(0)] = clip1(q0 - deta);
                }
            }
            o += stride_y;
        }
    }

    /// 원본 `DeblockLumaEq4_c` (deblocking_common.cpp:39): bS == 4 휘도 16점
    pub fn deblock_luma_eq4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
        if !span_ok(pix.len(), off, stride_x, stride_y, 16, 4, 3) {
            return;
        }
        let mut o = off as isize;
        for _ in 0..16 {
            let at = |k: isize| (o + k * stride_x) as usize;
            let p0 = i32::from(pix[at(-1)]);
            let p1 = i32::from(pix[at(-2)]);
            let p2 = i32::from(pix[at(-3)]);
            let q0 = i32::from(pix[at(0)]);
            let q1 = i32::from(pix[at(1)]);
            let q2 = i32::from(pix[at(2)]);
            let deta_p0q0 = (p0 - q0).abs();
            let b_p1p0 = (p1 - p0).abs() < beta;
            let b_q1q0 = (q1 - q0).abs() < beta;
            if deta_p0q0 < alpha && b_p1p0 && b_q1q0 {
                if deta_p0q0 < ((alpha >> 2) + 2) {
                    let b_p2p0 = (p2 - p0).abs() < beta;
                    let b_q2q0 = (q2 - q0).abs() < beta;
                    if b_p2p0 {
                        let p3 = i32::from(pix[at(-4)]);
                        pix[at(-1)] = ((p2 + (p1 << 1) + (p0 << 1) + (q0 << 1) + q1 + 4) >> 3) as u8;
                        pix[at(-2)] = ((p2 + p1 + p0 + q0 + 2) >> 2) as u8;
                        pix[at(-3)] = (((p3 << 1) + p2 + (p2 << 1) + p1 + p0 + q0 + 4) >> 3) as u8;
                    } else {
                        pix[at(-1)] = (((p1 << 1) + p0 + q1 + 2) >> 2) as u8;
                    }
                    if b_q2q0 {
                        let q3 = i32::from(pix[at(3)]);
                        pix[at(0)] = ((p1 + (p0 << 1) + (q0 << 1) + (q1 << 1) + q2 + 4) >> 3) as u8;
                        pix[at(1)] = ((p0 + q0 + q1 + q2 + 2) >> 2) as u8;
                        pix[at(2)] = (((q3 << 1) + q2 + (q2 << 1) + q1 + q0 + p0 + 4) >> 3) as u8;
                    } else {
                        pix[at(0)] = (((q1 << 1) + q0 + p1 + 2) >> 2) as u8;
                    }
                } else {
                    pix[at(-1)] = (((p1 << 1) + p0 + q1 + 2) >> 2) as u8;
                    pix[at(0)] = (((q1 << 1) + q0 + p1 + 2) >> 2) as u8;
                }
            }
            o += stride_y;
        }
    }

    /// 원본 `DeblockChromaLt42_c`: 색차 한 면 8점, bS < 4. `tc[i/2] <= 0` 인 2점은 건너뜀
    pub fn deblock_chroma_lt4(p: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
        if !span_ok(p.len(), off, stride_x, stride_y, 8, 2, 1) {
            return;
        }
        let mut o = off as isize;
        for i in 0..8 {
            let tc0 = i32::from(tc[i >> 1]);
            if tc0 > 0 {
                let at = |k: isize| (o + k * stride_x) as usize;
                let p0 = i32::from(p[at(-1)]);
                let p1 = i32::from(p[at(-2)]);
                let q0 = i32::from(p[at(0)]);
                let q1 = i32::from(p[at(1)]);
                if (p0 - q0).abs() < alpha && (p1 - p0).abs() < beta && (q1 - q0).abs() < beta {
                    let deta = clip3((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3, -tc0, tc0);
                    p[at(-1)] = clip1(p0 + deta);
                    p[at(0)] = clip1(q0 - deta);
                }
            }
            o += stride_y;
        }
    }

    /// 원본 `DeblockChromaEq42_c`: 색차 한 면 8점, bS == 4
    pub fn deblock_chroma_eq4(p: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
        if !span_ok(p.len(), off, stride_x, stride_y, 8, 2, 1) {
            return;
        }
        let mut o = off as isize;
        for _ in 0..8 {
            let at = |k: isize| (o + k * stride_x) as usize;
            let p0 = i32::from(p[at(-1)]);
            let p1 = i32::from(p[at(-2)]);
            let q0 = i32::from(p[at(0)]);
            let q1 = i32::from(p[at(1)]);
            if (p0 - q0).abs() < alpha && (p1 - p0).abs() < beta && (q1 - q0).abs() < beta {
                p[at(-1)] = (((p1 << 1) + p0 + q1 + 2) >> 2) as u8;
                p[at(0)] = (((q1 << 1) + q0 + p1 + 2) >> 2) as u8;
            }
            o += stride_y;
        }
    }
}

/// 어셈 인자 (주소를 rcx 로). 16 바이트 정렬이라 `[rcx + 80]`·`[rcx + 96]` 을 SSE 메모리 피연산자로 바로 씀
#[repr(C, align(16))]
struct DbArgs {
    /// q0 줄(경계 바로 뒤)의 첫 점                        (+0)
    q0: *mut u8,
    /// p·q 줄 사이 간격 (바이트, 양수)                     (+8)
    stride: isize,
    /// alpha ×8 (16비트)                                  (+16)
    alpha: [i16; 8],
    /// beta ×8                                           (+32)
    beta: [i16; 8],
    /// 점마다 tc (휘도 16점, 색차는 앞 8점)                  (+48)
    tc: [i16; 16],
    /// 2 ×8                                              (+80)
    c2: [i16; 8],
    /// 4 ×8                                              (+96)
    c4: [i16; 8],
}

impl DbArgs {
    fn new(q0: *mut u8, stride: isize, alpha: i32, beta: i32) -> Self {
        DbArgs { q0, stride, alpha: [alpha as i16; 8], beta: [beta as i16; 8], tc: [0; 16], c2: [2; 8], c4: [4; 8] }
    }
}

// 공통 조각 (16비트 칸): `abs` = |dst| (tmp 를 씀), `lt` = (thr > |a−b|) 가면
macro_rules! absw {
    ($d:literal, $t:literal) => {
        concat!("movdqa ", $t, ", xmm15\n", "psubw ", $t, ", ", $d, "\n", "pmaxsw ", $d, ", ", $t, "\n")
    };
}

// SAFETY(어셈 전체): 각 함수는 DbArgs 가 말하는 줄(q0 주소에서 ±stride 의 정해진 배수)과 열(휘도 16·색차 8)만 읽고 쓴다 —
// 겉함수가 span_ok 로 그 범위가 조각 안임을 확인한 뒤에만 부른다. Win64 규약: xmm6~15 는 스택에 저장·복원, 일반 레지스터는
// 휘발성(rax·rcx·rdx·r8~r11)만 씀, 방향 플래그 안 건드림. 메모리 피연산자 [rcx+80]·[rcx+96] 은 DbArgs 가 16 바이트 정렬.
core::arch::global_asm!(
    ".text",
    // ---------------------------------------------------------------- 휘도 bS<4: p2..q2 를 읽고 p1..q1 을 씀, 8점씩 두 번
    ".p2align 4",
    ".globl msx_h264_luma_lt4_sse2",
    "msx_h264_luma_lt4_sse2:",
    "sub rsp, 168",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 64], xmm10",
    "movdqu xmmword ptr [rsp + 80], xmm11",
    "movdqu xmmword ptr [rsp + 96], xmm12",
    "movdqu xmmword ptr [rsp + 112], xmm13",
    "movdqu xmmword ptr [rsp + 128], xmm14",
    "movdqu xmmword ptr [rsp + 144], xmm15",
    "mov rdx, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov r11, r10",
    "neg r11",
    "movdqu xmm14, xmmword ptr [rcx + 16]",
    "movdqu xmm13, xmmword ptr [rcx + 32]",
    "lea r9, [rcx + 48]",
    "mov r8d, 2",
    "2:",
    "pxor xmm15, xmm15",
    "lea rax, [rdx + r11*2]", // p1 줄
    "movq xmm0, qword ptr [rax + r11]",
    "movq xmm1, qword ptr [rax]",
    "movq xmm2, qword ptr [rdx + r11]",
    "movq xmm3, qword ptr [rdx]",
    "movq xmm4, qword ptr [rdx + r10]",
    "movq xmm5, qword ptr [rdx + r10*2]",
    "punpcklbw xmm0, xmm15", // p2
    "punpcklbw xmm1, xmm15", // p1
    "punpcklbw xmm2, xmm15", // p0
    "punpcklbw xmm3, xmm15", // q0
    "punpcklbw xmm4, xmm15", // q1
    "punpcklbw xmm5, xmm15", // q2
    "movdqu xmm6, xmmword ptr [r9]", // tc
    // m = |p0-q0|<alpha & |p1-p0|<beta & |q1-q0|<beta & tc>=0
    "movdqa xmm8, xmm2",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqa xmm7, xmm14",
    "pcmpgtw xmm7, xmm8",
    "movdqa xmm8, xmm1",
    "psubw xmm8, xmm2",
    absw!("xmm8", "xmm9"),
    "movdqa xmm9, xmm13",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    "movdqa xmm8, xmm4",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqa xmm9, xmm13",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    "pcmpeqw xmm9, xmm9",
    "movdqa xmm8, xmm6",
    "pcmpgtw xmm8, xmm9",
    "pand xmm7, xmm8",
    // ap = m & |p2-p0|<beta (xmm10), aq = m & |q2-q0|<beta (xmm11)
    "movdqa xmm8, xmm0",
    "psubw xmm8, xmm2",
    absw!("xmm8", "xmm9"),
    "movdqa xmm10, xmm13",
    "pcmpgtw xmm10, xmm8",
    "pand xmm10, xmm7",
    "movdqa xmm8, xmm5",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqa xmm11, xmm13",
    "pcmpgtw xmm11, xmm8",
    "pand xmm11, xmm7",
    // delta = clip3((((q0-p0)<<2) + (p1-q1) + 4) >> 3, -tcv, tcv) & m,  tcv = tc + ap + aq
    "movdqa xmm8, xmm3",
    "psubw xmm8, xmm2",
    "psllw xmm8, 2",
    "movdqa xmm9, xmm1",
    "psubw xmm9, xmm4",
    "paddw xmm8, xmm9",
    "paddw xmm8, xmmword ptr [rcx + 96]",
    "psraw xmm8, 3",
    "movdqa xmm9, xmm6",
    "psubw xmm9, xmm10",
    "psubw xmm9, xmm11",
    "pminsw xmm8, xmm9",
    "movdqa xmm12, xmm15",
    "psubw xmm12, xmm9",
    "pmaxsw xmm8, xmm12",
    "pand xmm8, xmm7",
    // avg = (p0+q0+1)>>1, -tc
    "movdqa xmm12, xmm2",
    "pavgw xmm12, xmm3",
    "movdqa xmm9, xmm15",
    "psubw xmm9, xmm6",
    // p1 += clip3((p2 + avg - 2p1) >> 1, -tc, tc) & ap
    "movdqa xmm7, xmm0",
    "paddw xmm7, xmm12",
    "psubw xmm7, xmm1",
    "psubw xmm7, xmm1",
    "psraw xmm7, 1",
    "pmaxsw xmm7, xmm9",
    "pminsw xmm7, xmm6",
    "pand xmm7, xmm10",
    "paddw xmm1, xmm7",
    // q1 += clip3((q2 + avg - 2q1) >> 1, -tc, tc) & aq
    "movdqa xmm7, xmm5",
    "paddw xmm7, xmm12",
    "psubw xmm7, xmm4",
    "psubw xmm7, xmm4",
    "psraw xmm7, 1",
    "pmaxsw xmm7, xmm9",
    "pminsw xmm7, xmm6",
    "pand xmm7, xmm11",
    "paddw xmm4, xmm7",
    // p0 += delta, q0 -= delta (0~255 자르기는 packuswb)
    "paddw xmm2, xmm8",
    "psubw xmm3, xmm8",
    "packuswb xmm1, xmm1",
    "packuswb xmm2, xmm2",
    "packuswb xmm3, xmm3",
    "packuswb xmm4, xmm4",
    "movq qword ptr [rax], xmm1",
    "movq qword ptr [rdx + r11], xmm2",
    "movq qword ptr [rdx], xmm3",
    "movq qword ptr [rdx + r10], xmm4",
    "add rdx, 8",
    "add r9, 16",
    "dec r8d",
    "jnz 2b",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm10, xmmword ptr [rsp + 64]",
    "movdqu xmm11, xmmword ptr [rsp + 80]",
    "movdqu xmm12, xmmword ptr [rsp + 96]",
    "movdqu xmm13, xmmword ptr [rsp + 112]",
    "movdqu xmm14, xmmword ptr [rsp + 128]",
    "movdqu xmm15, xmmword ptr [rsp + 144]",
    "add rsp, 168",
    "ret",
    // ---------------------------------------------------------------- 휘도 bS==4: p3..q3 를 읽고 p2..q2 를 씀, 8점씩 두 번
    ".p2align 4",
    ".globl msx_h264_luma_eq4_sse2",
    "msx_h264_luma_eq4_sse2:",
    "sub rsp, 168",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 64], xmm10",
    "movdqu xmmword ptr [rsp + 80], xmm11",
    "movdqu xmmword ptr [rsp + 96], xmm12",
    "movdqu xmmword ptr [rsp + 112], xmm13",
    "movdqu xmmword ptr [rsp + 128], xmm14",
    "movdqu xmmword ptr [rsp + 144], xmm15",
    "mov rdx, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov r11, r10",
    "neg r11",
    "mov r8d, 2",
    "2:",
    "movdqu xmm14, xmmword ptr [rcx + 16]",
    "movdqu xmm13, xmmword ptr [rcx + 32]",
    "pxor xmm15, xmm15",
    "lea rax, [rdx + r11*2]", // p1 줄
    "lea r9, [rdx + r10]",    // q1 줄
    "movq xmm0, qword ptr [rdx + r11*4]",
    "movq xmm1, qword ptr [rax + r11]",
    "movq xmm2, qword ptr [rax]",
    "movq xmm3, qword ptr [rdx + r11]",
    "movq xmm4, qword ptr [rdx]",
    "movq xmm5, qword ptr [r9]",
    "movq xmm6, qword ptr [rdx + r10*2]",
    "movq xmm7, qword ptr [r9 + r10*2]",
    "punpcklbw xmm0, xmm15", // p3
    "punpcklbw xmm1, xmm15", // p2
    "punpcklbw xmm2, xmm15", // p1
    "punpcklbw xmm3, xmm15", // p0
    "punpcklbw xmm4, xmm15", // q0
    "punpcklbw xmm5, xmm15", // q1
    "punpcklbw xmm6, xmm15", // q2
    "punpcklbw xmm7, xmm15", // q3
    // d = |p0-q0| (xmm9), m = d<alpha (xmm8), small = d < (alpha>>2)+2
    "movdqa xmm9, xmm3",
    "psubw xmm9, xmm4",
    absw!("xmm9", "xmm10"),
    "movdqa xmm8, xmm14",
    "pcmpgtw xmm8, xmm9",
    "movdqa xmm10, xmm14",
    "psraw xmm10, 2",
    "paddw xmm10, xmmword ptr [rcx + 80]",
    "pcmpgtw xmm10, xmm9",
    "movdqa xmm9, xmm10",
    // m &= |p1-p0|<beta & |q1-q0|<beta
    "movdqa xmm10, xmm2",
    "psubw xmm10, xmm3",
    absw!("xmm10", "xmm11"),
    "movdqa xmm11, xmm13",
    "pcmpgtw xmm11, xmm10",
    "pand xmm8, xmm11",
    "movdqa xmm10, xmm5",
    "psubw xmm10, xmm4",
    absw!("xmm10", "xmm11"),
    "movdqa xmm11, xmm13",
    "pcmpgtw xmm11, xmm10",
    "pand xmm8, xmm11",
    "pand xmm9, xmm8",
    // ap = small & m & |p2-p0|<beta (xmm12 → xmm10), aq = small & m & |q2-q0|<beta (xmm11)
    "movdqa xmm10, xmm1",
    "psubw xmm10, xmm3",
    absw!("xmm10", "xmm11"),
    "movdqa xmm12, xmm13",
    "pcmpgtw xmm12, xmm10",
    "pand xmm12, xmm9",
    "movdqa xmm10, xmm6",
    "psubw xmm10, xmm4",
    absw!("xmm10", "xmm11"),
    "movdqa xmm11, xmm13",
    "pcmpgtw xmm11, xmm10",
    "pand xmm11, xmm9",
    "movdqa xmm10, xmm12",
    // p 쪽: t = p1+p0+q0
    "movdqa xmm9, xmm2",
    "paddw xmm9, xmm3",
    "paddw xmm9, xmm4",
    // p0: ap ? (p2 + 2t + q1 + 4)>>3 : m ? (2p1 + p0 + q1 + 2)>>2 : p0
    "movdqa xmm12, xmm9",
    "paddw xmm12, xmm9",
    "paddw xmm12, xmm1",
    "paddw xmm12, xmm5",
    "paddw xmm12, xmmword ptr [rcx + 96]",
    "psrlw xmm12, 3",
    "movdqa xmm13, xmm2",
    "paddw xmm13, xmm2",
    "paddw xmm13, xmm3",
    "paddw xmm13, xmm5",
    "paddw xmm13, xmmword ptr [rcx + 80]",
    "psrlw xmm13, 2",
    "pand xmm13, xmm8",
    "movdqa xmm14, xmm8",
    "pandn xmm14, xmm3",
    "por xmm13, xmm14",
    "pand xmm12, xmm10",
    "movdqa xmm14, xmm10",
    "pandn xmm14, xmm13",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [rdx + r11], xmm12",
    // p1: ap ? (p2 + t + 2)>>2 : p1
    "movdqa xmm12, xmm9",
    "paddw xmm12, xmm1",
    "paddw xmm12, xmmword ptr [rcx + 80]",
    "psrlw xmm12, 2",
    "pand xmm12, xmm10",
    "movdqa xmm14, xmm10",
    "pandn xmm14, xmm2",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [rax], xmm12",
    // p2: ap ? (2p3 + 3p2 + t + 4)>>3 : p2
    "movdqa xmm12, xmm0",
    "paddw xmm12, xmm0",
    "paddw xmm12, xmm1",
    "paddw xmm12, xmm1",
    "paddw xmm12, xmm1",
    "paddw xmm12, xmm9",
    "paddw xmm12, xmmword ptr [rcx + 96]",
    "psrlw xmm12, 3",
    "pand xmm12, xmm10",
    "movdqa xmm14, xmm10",
    "pandn xmm14, xmm1",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [rax + r11], xmm12",
    // q 쪽: t = p0+q0+q1
    "movdqa xmm9, xmm3",
    "paddw xmm9, xmm4",
    "paddw xmm9, xmm5",
    // q0: aq ? (p1 + 2t + q2 + 4)>>3 : m ? (2q1 + q0 + p1 + 2)>>2 : q0
    "movdqa xmm12, xmm9",
    "paddw xmm12, xmm9",
    "paddw xmm12, xmm2",
    "paddw xmm12, xmm6",
    "paddw xmm12, xmmword ptr [rcx + 96]",
    "psrlw xmm12, 3",
    "movdqa xmm13, xmm5",
    "paddw xmm13, xmm5",
    "paddw xmm13, xmm4",
    "paddw xmm13, xmm2",
    "paddw xmm13, xmmword ptr [rcx + 80]",
    "psrlw xmm13, 2",
    "pand xmm13, xmm8",
    "movdqa xmm14, xmm8",
    "pandn xmm14, xmm4",
    "por xmm13, xmm14",
    "pand xmm12, xmm11",
    "movdqa xmm14, xmm11",
    "pandn xmm14, xmm13",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [rdx], xmm12",
    // q1: aq ? (t + q2 + 2)>>2 : q1
    "movdqa xmm12, xmm9",
    "paddw xmm12, xmm6",
    "paddw xmm12, xmmword ptr [rcx + 80]",
    "psrlw xmm12, 2",
    "pand xmm12, xmm11",
    "movdqa xmm14, xmm11",
    "pandn xmm14, xmm5",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [r9], xmm12",
    // q2: aq ? (2q3 + 3q2 + t + 4)>>3 : q2
    "movdqa xmm12, xmm7",
    "paddw xmm12, xmm7",
    "paddw xmm12, xmm6",
    "paddw xmm12, xmm6",
    "paddw xmm12, xmm6",
    "paddw xmm12, xmm9",
    "paddw xmm12, xmmword ptr [rcx + 96]",
    "psrlw xmm12, 3",
    "pand xmm12, xmm11",
    "movdqa xmm14, xmm11",
    "pandn xmm14, xmm6",
    "por xmm12, xmm14",
    "packuswb xmm12, xmm12",
    "movq qword ptr [rdx + r10*2], xmm12",
    "add rdx, 8",
    "dec r8d",
    "jnz 2b",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm10, xmmword ptr [rsp + 64]",
    "movdqu xmm11, xmmword ptr [rsp + 80]",
    "movdqu xmm12, xmmword ptr [rsp + 96]",
    "movdqu xmm13, xmmword ptr [rsp + 112]",
    "movdqu xmm14, xmmword ptr [rsp + 128]",
    "movdqu xmm15, xmmword ptr [rsp + 144]",
    "add rsp, 168",
    "ret",
    // ---------------------------------------------------------------- 색차 bS<4: p1..q1 을 읽고 p0·q0 를 씀, 8점
    ".p2align 4",
    ".globl msx_h264_chroma_lt4_sse2",
    "msx_h264_chroma_lt4_sse2:",
    "sub rsp, 168",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 144], xmm15",
    "mov rdx, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov r11, r10",
    "neg r11",
    "pxor xmm15, xmm15",
    "movq xmm1, qword ptr [rdx + r11*2]",
    "movq xmm2, qword ptr [rdx + r11]",
    "movq xmm3, qword ptr [rdx]",
    "movq xmm4, qword ptr [rdx + r10]",
    "punpcklbw xmm1, xmm15", // p1
    "punpcklbw xmm2, xmm15", // p0
    "punpcklbw xmm3, xmm15", // q0
    "punpcklbw xmm4, xmm15", // q1
    "movdqu xmm6, xmmword ptr [rcx + 48]", // tc
    // m = |p0-q0|<alpha & |p1-p0|<beta & |q1-q0|<beta & tc>0
    "movdqa xmm8, xmm2",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqu xmm7, xmmword ptr [rcx + 16]",
    "pcmpgtw xmm7, xmm8",
    "movdqa xmm8, xmm1",
    "psubw xmm8, xmm2",
    absw!("xmm8", "xmm9"),
    "movdqu xmm9, xmmword ptr [rcx + 32]",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    "movdqa xmm8, xmm4",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqu xmm9, xmmword ptr [rcx + 32]",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    "movdqa xmm8, xmm6",
    "pcmpgtw xmm8, xmm15",
    "pand xmm7, xmm8",
    // delta = clip3((((q0-p0)<<2) + (p1-q1) + 4) >> 3, -tc, tc) & m
    "movdqa xmm8, xmm3",
    "psubw xmm8, xmm2",
    "psllw xmm8, 2",
    "movdqa xmm9, xmm1",
    "psubw xmm9, xmm4",
    "paddw xmm8, xmm9",
    "paddw xmm8, xmmword ptr [rcx + 96]",
    "psraw xmm8, 3",
    "pminsw xmm8, xmm6",
    "movdqa xmm9, xmm15",
    "psubw xmm9, xmm6",
    "pmaxsw xmm8, xmm9",
    "pand xmm8, xmm7",
    "paddw xmm2, xmm8",
    "psubw xmm3, xmm8",
    "packuswb xmm2, xmm2",
    "packuswb xmm3, xmm3",
    "movq qword ptr [rdx + r11], xmm2",
    "movq qword ptr [rdx], xmm3",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm15, xmmword ptr [rsp + 144]",
    "add rsp, 168",
    "ret",
    // ---------------------------------------------------------------- 색차 bS==4: p1..q1 을 읽고 p0·q0 를 씀, 8점
    ".p2align 4",
    ".globl msx_h264_chroma_eq4_sse2",
    "msx_h264_chroma_eq4_sse2:",
    "sub rsp, 168",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 144], xmm15",
    "mov rdx, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov r11, r10",
    "neg r11",
    "pxor xmm15, xmm15",
    "movq xmm1, qword ptr [rdx + r11*2]",
    "movq xmm2, qword ptr [rdx + r11]",
    "movq xmm3, qword ptr [rdx]",
    "movq xmm4, qword ptr [rdx + r10]",
    "punpcklbw xmm1, xmm15", // p1
    "punpcklbw xmm2, xmm15", // p0
    "punpcklbw xmm3, xmm15", // q0
    "punpcklbw xmm4, xmm15", // q1
    "movdqa xmm8, xmm2",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqu xmm7, xmmword ptr [rcx + 16]",
    "pcmpgtw xmm7, xmm8",
    "movdqa xmm8, xmm1",
    "psubw xmm8, xmm2",
    absw!("xmm8", "xmm9"),
    "movdqu xmm9, xmmword ptr [rcx + 32]",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    "movdqa xmm8, xmm4",
    "psubw xmm8, xmm3",
    absw!("xmm8", "xmm9"),
    "movdqu xmm9, xmmword ptr [rcx + 32]",
    "pcmpgtw xmm9, xmm8",
    "pand xmm7, xmm9",
    // p0 = m ? (2p1 + p0 + q1 + 2)>>2 : p0,  q0 = m ? (2q1 + q0 + p1 + 2)>>2 : q0
    "movdqa xmm8, xmm1",
    "paddw xmm8, xmm1",
    "paddw xmm8, xmm2",
    "paddw xmm8, xmm4",
    "paddw xmm8, xmmword ptr [rcx + 80]",
    "psrlw xmm8, 2",
    "pand xmm8, xmm7",
    "movdqa xmm9, xmm7",
    "pandn xmm9, xmm2",
    "por xmm8, xmm9",
    "movdqa xmm6, xmm4",
    "paddw xmm6, xmm4",
    "paddw xmm6, xmm3",
    "paddw xmm6, xmm1",
    "paddw xmm6, xmmword ptr [rcx + 80]",
    "psrlw xmm6, 2",
    "pand xmm6, xmm7",
    "movdqa xmm9, xmm7",
    "pandn xmm9, xmm3",
    "por xmm6, xmm9",
    "packuswb xmm8, xmm8",
    "packuswb xmm6, xmm6",
    "movq qword ptr [rdx + r11], xmm8",
    "movq qword ptr [rdx], xmm6",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm15, xmmword ptr [rsp + 144]",
    "add rsp, 168",
    "ret",
);

/// 전치 어셈 인자: 16줄 × 8점(`rows` 부터 줄 간격 `stride`) ↔ 8줄 × 16점 작은 칸 `buf`(`buf[k*16 + i]` = i 번째 줄의 k 번째 점)
#[repr(C)]
struct TrArgs {
    rows: *mut u8,
    stride: isize,
    buf: *mut u8,
}

// SAFETY(어셈 전체): `msx_h264_tr_in_sse2` 는 rows + i·stride 의 8 바이트(i = 0..16)를 읽고 buf[0..128] 을 쓴다.
// `msx_h264_tr_out_sse2` 는 buf[0..128] 을 읽고 rows + i·stride 의 8 바이트를 쓴다. 겉함수가 span_ok 로 그 범위를 확인한 뒤에만 부른다.
// Win64: xmm6~11 은 저장·복원, 일반 레지스터는 휘발성만(rax·rcx·rdx·r10).
core::arch::global_asm!(
    ".text",
    ".p2align 4",
    ".globl msx_h264_tr_in_sse2",
    "msx_h264_tr_in_sse2:",
    "sub rsp, 104",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 64], xmm10",
    "movdqu xmmword ptr [rsp + 80], xmm11",
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    // 줄 둘씩 바이트 엮기: A_p 의 워드 j = (줄 2p, 줄 2p+1) 의 점 j
    "movq xmm0, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm0, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm1, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm1, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm2, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm2, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm3, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm3, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm4, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm4, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm5, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm5, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm6, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm6, xmm8",
    "lea rax, [rax + r10*2]",
    "movq xmm7, qword ptr [rax]",
    "movq xmm8, qword ptr [rax + r10]",
    "punpcklbw xmm7, xmm8",
    // 워드 엮기: 더블워드 j = 줄 4q..4q+3 의 점 j (lo = 점 0~3, hi = 점 4~7)
    "movdqa xmm8, xmm0",
    "punpcklwd xmm0, xmm1",
    "punpckhwd xmm8, xmm1",
    "movdqa xmm9, xmm2",
    "punpcklwd xmm2, xmm3",
    "punpckhwd xmm9, xmm3",
    "movdqa xmm10, xmm4",
    "punpcklwd xmm4, xmm5",
    "punpckhwd xmm10, xmm5",
    "movdqa xmm11, xmm6",
    "punpcklwd xmm6, xmm7",
    "punpckhwd xmm11, xmm7",
    // 점 0~3: 더블워드 엮기(줄 0~7 / 8~15) → 쿼드워드 엮기(줄 0~15)
    "movdqa xmm1, xmm0",
    "punpckldq xmm0, xmm2",
    "punpckhdq xmm1, xmm2",
    "movdqa xmm3, xmm4",
    "punpckldq xmm4, xmm6",
    "punpckhdq xmm3, xmm6",
    "movdqa xmm5, xmm0",
    "punpcklqdq xmm0, xmm4",
    "punpckhqdq xmm5, xmm4",
    "movdqa xmm7, xmm1",
    "punpcklqdq xmm1, xmm3",
    "punpckhqdq xmm7, xmm3",
    "movdqu xmmword ptr [rdx], xmm0",
    "movdqu xmmword ptr [rdx + 16], xmm5",
    "movdqu xmmword ptr [rdx + 32], xmm1",
    "movdqu xmmword ptr [rdx + 48], xmm7",
    // 점 4~7
    "movdqa xmm1, xmm8",
    "punpckldq xmm8, xmm9",
    "punpckhdq xmm1, xmm9",
    "movdqa xmm3, xmm10",
    "punpckldq xmm10, xmm11",
    "punpckhdq xmm3, xmm11",
    "movdqa xmm5, xmm8",
    "punpcklqdq xmm8, xmm10",
    "punpckhqdq xmm5, xmm10",
    "movdqa xmm7, xmm1",
    "punpcklqdq xmm1, xmm3",
    "punpckhqdq xmm7, xmm3",
    "movdqu xmmword ptr [rdx + 64], xmm8",
    "movdqu xmmword ptr [rdx + 80], xmm5",
    "movdqu xmmword ptr [rdx + 96], xmm1",
    "movdqu xmmword ptr [rdx + 112], xmm7",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm10, xmmword ptr [rsp + 64]",
    "movdqu xmm11, xmmword ptr [rsp + 80]",
    "add rsp, 104",
    "ret",
    // ---------------------------------------------------------------- 되돌리기: 8줄 × 16점 → 16줄 × 8점
    ".p2align 4",
    ".globl msx_h264_tr_out_sse2",
    "msx_h264_tr_out_sse2:",
    "sub rsp, 104",
    "movdqu xmmword ptr [rsp], xmm6",
    "movdqu xmmword ptr [rsp + 16], xmm7",
    "movdqu xmmword ptr [rsp + 32], xmm8",
    "movdqu xmmword ptr [rsp + 48], xmm9",
    "movdqu xmmword ptr [rsp + 64], xmm10",
    "movdqu xmmword ptr [rsp + 80], xmm11",
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    "movdqu xmm0, xmmword ptr [rdx]",
    "movdqu xmm1, xmmword ptr [rdx + 16]",
    "movdqu xmm2, xmmword ptr [rdx + 32]",
    "movdqu xmm3, xmmword ptr [rdx + 48]",
    "movdqu xmm4, xmmword ptr [rdx + 64]",
    "movdqu xmm5, xmmword ptr [rdx + 80]",
    "movdqu xmm6, xmmword ptr [rdx + 96]",
    "movdqu xmm7, xmmword ptr [rdx + 112]",
    // 바이트 엮기: 워드 i = 줄 i 의 (점 2p, 2p+1) — lo = 줄 0~7, hi = 줄 8~15
    "movdqa xmm8, xmm0",
    "punpcklbw xmm0, xmm1",
    "punpckhbw xmm8, xmm1",
    "movdqa xmm9, xmm2",
    "punpcklbw xmm2, xmm3",
    "punpckhbw xmm9, xmm3",
    "movdqa xmm10, xmm4",
    "punpcklbw xmm4, xmm5",
    "punpckhbw xmm10, xmm5",
    "movdqa xmm11, xmm6",
    "punpcklbw xmm6, xmm7",
    "punpckhbw xmm11, xmm7",
    // 줄 0~7: 워드 엮기 → 더블워드 i = 줄 i 의 점 0~3 / 점 4~7
    "movdqa xmm1, xmm0",
    "punpcklwd xmm0, xmm2",
    "punpckhwd xmm1, xmm2",
    "movdqa xmm3, xmm4",
    "punpcklwd xmm4, xmm6",
    "punpckhwd xmm3, xmm6",
    // 더블워드 엮기 → 쿼드워드 = 줄 하나의 점 0~7
    "movdqa xmm5, xmm0",
    "punpckldq xmm0, xmm4",
    "punpckhdq xmm5, xmm4",
    "movdqa xmm7, xmm1",
    "punpckldq xmm1, xmm3",
    "punpckhdq xmm7, xmm3",
    "movq qword ptr [rax], xmm0",
    "movhps qword ptr [rax + r10], xmm0",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm5",
    "movhps qword ptr [rax + r10], xmm5",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm1",
    "movhps qword ptr [rax + r10], xmm1",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm7",
    "movhps qword ptr [rax + r10], xmm7",
    "lea rax, [rax + r10*2]",
    // 줄 8~15
    "movdqa xmm1, xmm8",
    "punpcklwd xmm8, xmm9",
    "punpckhwd xmm1, xmm9",
    "movdqa xmm3, xmm10",
    "punpcklwd xmm10, xmm11",
    "punpckhwd xmm3, xmm11",
    "movdqa xmm5, xmm8",
    "punpckldq xmm8, xmm10",
    "punpckhdq xmm5, xmm10",
    "movdqa xmm7, xmm1",
    "punpckldq xmm1, xmm3",
    "punpckhdq xmm7, xmm3",
    "movq qword ptr [rax], xmm8",
    "movhps qword ptr [rax + r10], xmm8",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm5",
    "movhps qword ptr [rax + r10], xmm5",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm1",
    "movhps qword ptr [rax + r10], xmm1",
    "lea rax, [rax + r10*2]",
    "movq qword ptr [rax], xmm7",
    "movhps qword ptr [rax + r10], xmm7",
    "movdqu xmm6, xmmword ptr [rsp]",
    "movdqu xmm7, xmmword ptr [rsp + 16]",
    "movdqu xmm8, xmmword ptr [rsp + 32]",
    "movdqu xmm9, xmmword ptr [rsp + 48]",
    "movdqu xmm10, xmmword ptr [rsp + 64]",
    "movdqu xmm11, xmmword ptr [rsp + 80]",
    "add rsp, 104",
    "ret",
);

unsafe extern "win64" {
    fn msx_h264_tr_in_sse2(a: *const TrArgs);
    fn msx_h264_tr_out_sse2(a: *const TrArgs);
    fn msx_h264_luma_lt4_sse2(a: *const DbArgs);
    fn msx_h264_luma_eq4_sse2(a: *const DbArgs);
    fn msx_h264_chroma_lt4_sse2(a: *const DbArgs);
    fn msx_h264_chroma_eq4_sse2(a: *const DbArgs);
}

/// SSE2 를 쓸지 (고른 수준이 스칼라가 아니면 — SSE2·AVX2 수준 모두 SSE2 판)
#[inline]
fn use_simd(alpha: i32, beta: i32) -> bool {
    (0..=255).contains(&alpha) && (0..=255).contains(&beta) && level() != Level::Scalar
}

/// 줄 수 `lines`·열 수 `cols` 의 작은 칸(`buf[k*cols + i]` = 경계 가로지름 k 번째 줄의 i 번째 점)에 수직 경계를 옮겨 담는다.
/// `first` = 경계 앞 첫 줄(p 쪽 맨 끝)의 칸 수(휘도 4 = p3, 색차 2 = p1)
#[inline]
fn gather(pix: &[u8], off: usize, sy: usize, first: usize, lines: usize, cols: usize, buf: &mut [u8]) {
    for i in 0..cols {
        let row = off + i * sy - first;
        for k in 0..lines {
            buf[k * cols + i] = pix[row + k];
        }
    }
}

/// [`gather`] 의 반대 — 칸 `ks`(바뀐 줄)만 되돌려 씀
#[inline]
fn scatter(pix: &mut [u8], off: usize, sy: usize, first: usize, ks: core::ops::Range<usize>, cols: usize, buf: &[u8]) {
    for i in 0..cols {
        let row = off + i * sy - first;
        for k in ks.clone() {
            pix[row + k] = buf[k * cols + i];
        }
    }
}

/// bS < 4 휘도 경계 16점 (원본 `DeblockLumaLt4_c`: 수직 경계는 `stride_x = 1, stride_y = 줄 간격`, 수평 경계는 그 반대). `tc[i/4] < 0` 인 4점은 건너뜀.
/// 결과는 [`scalar::deblock_luma_lt4`] 와 비트까지 같다
pub fn deblock_luma_lt4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
    if !use_simd(alpha, beta) || !scalar::span_ok(pix.len(), off, stride_x, stride_y, 16, 4, 3) {
        return scalar::deblock_luma_lt4(pix, off, stride_x, stride_y, alpha, beta, tc);
    }
    let fill_tc = |a: &mut DbArgs| {
        for (i, t) in a.tc.iter_mut().enumerate() {
            *t = i16::from(tc[i >> 2]);
        }
    };
    if stride_y == 1 && stride_x >= 16 {
        let mut a = DbArgs::new(pix[off..].as_mut_ptr(), stride_x, alpha, beta);
        fill_tc(&mut a);
        // SAFETY: span_ok 로 off + k·stride_x + i (k = −4..=3, i = 0..16)가 모두 pix 안임을 확인했다 — 어셈은 그중 k = −3..=2 만 읽고
        // k = −2..=1 만 쓴다. 고른 수준이 스칼라가 아니면 SSE2 를 쓸 수 있다(감지 — `Level::choose`).
        unsafe { msx_h264_luma_lt4_sse2(&a) }
    } else if stride_x == 1 && stride_y >= 8 {
        let mut buf = [0u8; 8 * 16];
        let bp = buf.as_mut_ptr();
        let mut a = DbArgs::new(bp.wrapping_add(4 * 16), 16, alpha, beta);
        fill_tc(&mut a);
        let t = TrArgs { rows: pix[off - 4..].as_mut_ptr(), stride: stride_y, buf: bp };
        // SAFETY: span_ok 로 off − 4 + i·stride_y + 0..8 (i = 0..16)가 모두 pix 안 — 전치 어셈은 그 16줄 8점씩만 읽고(들이기)
        // 쓴다(되돌리기, 바뀌지 않은 점은 읽은 값 그대로). 필터 어셈은 q0 = buf[64], 간격 16 으로 buf[16..112] 만 읽고 쓴다. SSE2 는 위와 같음.
        unsafe {
            msx_h264_tr_in_sse2(&t);
            msx_h264_luma_lt4_sse2(&a);
            msx_h264_tr_out_sse2(&t);
        }
    } else {
        scalar::deblock_luma_lt4(pix, off, stride_x, stride_y, alpha, beta, tc);
    }
}

/// bS == 4 휘도 경계 16점 (원본 `DeblockLumaEq4_c`). 결과는 [`scalar::deblock_luma_eq4`] 와 비트까지 같다
pub fn deblock_luma_eq4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
    if !use_simd(alpha, beta) || !scalar::span_ok(pix.len(), off, stride_x, stride_y, 16, 4, 3) {
        return scalar::deblock_luma_eq4(pix, off, stride_x, stride_y, alpha, beta);
    }
    if stride_y == 1 && stride_x >= 16 {
        let a = DbArgs::new(pix[off..].as_mut_ptr(), stride_x, alpha, beta);
        // SAFETY: span_ok 로 off + k·stride_x + i (k = −4..=3, i = 0..16)가 모두 pix 안 — 어셈은 그 줄들을 읽고 k = −3..=2 만 쓴다.
        unsafe { msx_h264_luma_eq4_sse2(&a) }
    } else if stride_x == 1 && stride_y >= 8 {
        let mut buf = [0u8; 8 * 16];
        let bp = buf.as_mut_ptr();
        let a = DbArgs::new(bp.wrapping_add(4 * 16), 16, alpha, beta);
        let t = TrArgs { rows: pix[off - 4..].as_mut_ptr(), stride: stride_y, buf: bp };
        // SAFETY: deblock_luma_lt4 의 전치 갈래와 같음 (필터 어셈은 buf[0..128] 을 읽고 buf[16..112] 만 씀).
        unsafe {
            msx_h264_tr_in_sse2(&t);
            msx_h264_luma_eq4_sse2(&a);
            msx_h264_tr_out_sse2(&t);
        }
    } else {
        scalar::deblock_luma_eq4(pix, off, stride_x, stride_y, alpha, beta);
    }
}

/// bS < 4 색차 한 면 경계 8점 (원본 `DeblockChromaLt42_c`). `tc[i/2] <= 0` 인 2점은 건너뜀. 결과는 [`scalar::deblock_chroma_lt4`] 와 비트까지 같다
pub fn deblock_chroma_lt4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32, tc: &[i8; 4]) {
    if !use_simd(alpha, beta) || !scalar::span_ok(pix.len(), off, stride_x, stride_y, 8, 2, 1) {
        return scalar::deblock_chroma_lt4(pix, off, stride_x, stride_y, alpha, beta, tc);
    }
    let fill_tc = |a: &mut DbArgs| {
        for i in 0..8 {
            a.tc[i] = i16::from(tc[i >> 1]);
        }
    };
    if stride_y == 1 && stride_x >= 8 {
        let mut a = DbArgs::new(pix[off..].as_mut_ptr(), stride_x, alpha, beta);
        fill_tc(&mut a);
        // SAFETY: span_ok 로 off + k·stride_x + i (k = −2..=1, i = 0..8)가 모두 pix 안 — 어셈은 그 줄 8점씩만 읽고 k = −1·0 만 쓴다.
        unsafe { msx_h264_chroma_lt4_sse2(&a) }
    } else if stride_x == 1 && stride_y >= 4 {
        let mut buf = [0u8; 4 * 8];
        gather(pix, off, stride_y as usize, 2, 4, 8, &mut buf);
        let mut a = DbArgs::new(buf[2 * 8..].as_mut_ptr(), 8, alpha, beta);
        fill_tc(&mut a);
        // SAFETY: q0 = buf[16], 간격 8 — 어셈은 buf[0..32] 만 읽고 buf[8..24] 만 쓴다.
        unsafe { msx_h264_chroma_lt4_sse2(&a) }
        scatter(pix, off, stride_y as usize, 2, 1..3, 8, &buf);
    } else {
        scalar::deblock_chroma_lt4(pix, off, stride_x, stride_y, alpha, beta, tc);
    }
}

/// bS == 4 색차 한 면 경계 8점 (원본 `DeblockChromaEq42_c`). 결과는 [`scalar::deblock_chroma_eq4`] 와 비트까지 같다
pub fn deblock_chroma_eq4(pix: &mut [u8], off: usize, stride_x: isize, stride_y: isize, alpha: i32, beta: i32) {
    if !use_simd(alpha, beta) || !scalar::span_ok(pix.len(), off, stride_x, stride_y, 8, 2, 1) {
        return scalar::deblock_chroma_eq4(pix, off, stride_x, stride_y, alpha, beta);
    }
    if stride_y == 1 && stride_x >= 8 {
        let a = DbArgs::new(pix[off..].as_mut_ptr(), stride_x, alpha, beta);
        // SAFETY: deblock_chroma_lt4 와 같음 (읽는 줄 k = −2..=1, 쓰는 줄 k = −1·0, 8점씩).
        unsafe { msx_h264_chroma_eq4_sse2(&a) }
    } else if stride_x == 1 && stride_y >= 4 {
        let mut buf = [0u8; 4 * 8];
        gather(pix, off, stride_y as usize, 2, 4, 8, &mut buf);
        let a = DbArgs::new(buf[2 * 8..].as_mut_ptr(), 8, alpha, beta);
        // SAFETY: deblock_chroma_lt4 의 전치 갈래와 같음.
        unsafe { msx_h264_chroma_eq4_sse2(&a) }
        scatter(pix, off, stride_y as usize, 2, 1..3, 8, &buf);
    } else {
        scalar::deblock_chroma_eq4(pix, off, stride_x, stride_y, alpha, beta);
    }
}


// made in Kim.T.W. 수정일 : 2026-11-29
//! H.264 움직임 보상(MC)·역변환(IDCT) 커널 (구조조정 P6, OpenH264 이식 `msx_codec::oh264::inter`·`intra` 의 핫 경로).
//! 공개 함수는 안전하고, 기준은 [`scalar`] 판(= 옮기기 전 `oh264` 의 원본 `mc.cpp`·`decode_mb_aux.cpp` 이식 글자 그대로)이다.
//! SSE2 판은 그 판과 **비트까지 같다**(시험 `tests::*`). 고르기: 수준이 스칼라가 아니면 SSE2(AVX2 칸 없음 — 블록이 작아 8점씩으로 충분).
//!
//! - 보간 조각: `mc_h20`(가로 6탭 1,-5,20,20,-5,1)·`mc_v02`(세로)·`mc_hv22`(가로·세로 모두, 중간값 16비트 그대로 → 32비트로 `pmaddwd`)·
//!   `avg_blk`(`pavgb`)·`mc_chroma_bilinear`(색차 1/8 화소 가중 평균). 1/4 화소 16갈래를 이 조각들로 짜 맞추는 일은 부르는 쪽(`oh264::inter`)이 한다.
//! - 폭 4·8·16(색차 4·8)만 SSE2, 그 밖 폭·범위 밖 읽기가 될 호출은 스칼라 판(스칼라 판은 옛 코드 그대로라 범위를 넘으면 panic 도 옛 그대로).
//!   SSE2 판은 **읽는 칸이 스칼라 판이 읽는 칸 안**에 있도록 짰다(폭 4 는 `movd`, 마지막 8점 묶음은 겹쳐 읽음) — 겉함수가 그 범위가 조각 안임을 확인한 뒤에만 부른다.
//! - 역변환: `idct4_add`(4x4)·`idct8_add`(8x8). 가로·세로 1차원 변환의 중간값은 원본이 `int16_t` 이므로 16비트 칸 그대로(넘침도 같은 값),
//!   4x4 의 세로 단계는 원본이 32비트로 계산해(`(32 + t1 + t2) >> 6`) 32비트 칸, 8x8 의 마지막 `(32 + r) >> 6` 은 16비트 포화 덧셈(결과가 255 를 넘는 쪽은 어차피 잘려 같음).
//! - 어셈인 까닭은 [`crate::sse2`] 머리말과 같다(UEFI 타깃은 소프트 플로트라 `#[target_feature]` 를 거절). Win64 규약, xmm6~15 는 저장·복원.

// 원본 C 함수의 인자 모양(원점·간격·크기)을 그대로 둔 것이라 인자가 많다
#![allow(clippy::too_many_arguments)]

use crate::{Level, level};

/// 기준 판: 옮기기 전 `oh264::inter`(원본 `mc.cpp` 이식)·`oh264::intra`(원본 `decode_mb_aux.cpp` 이식)의 함수 글자 그대로
pub mod scalar {
    #[inline]
    fn clip1(x: i32) -> u8 {
        if x < 0 {
            0
        } else if x > 255 {
            255
        } else {
            x as u8
        }
    }

    /// 원본 `FilterInput8bitWithStride_c`: 6탭 (1,-5,20,20,-5,1). `p` 는 `p-2*o ..= p+3*o` 가 슬라이스 안일 때만.
    #[inline]
    fn tap6(src: &[u8], p: usize, o: usize) -> i32 {
        let p05 = i32::from(src[p - 2 * o]) + i32::from(src[p + 3 * o]);
        let p14 = i32::from(src[p - o]) + i32::from(src[p + 2 * o]);
        let p23 = i32::from(src[p]) + i32::from(src[p + o]);
        p05 - p14 * 5 + p23 * 20
    }

    /// 원본 `McHorVer20_c`
    pub fn mc_h20(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
        for i in 0..h {
            for j in 0..w {
                dst[dpos + i * ds + j] = clip1((tap6(src, pos + i * ss + j, 1) + 16) >> 5);
            }
        }
    }

    /// 원본 `McHorVer02_c`
    pub fn mc_v02(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
        for i in 0..h {
            for j in 0..w {
                dst[dpos + i * ds + j] = clip1((tap6(src, pos + i * ss + j, ss) + 16) >> 5);
            }
        }
    }

    /// 원본 `McHorVer22_c`
    pub fn mc_hv22(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
        let mut tmp = [0i16; 17 + 5];
        for i in 0..h {
            let row = pos + i * ss;
            for (j, t) in tmp.iter_mut().enumerate().take(w + 5) {
                *t = tap6(src, row - 2 + j, ss) as i16;
            }
            for k in 0..w {
                let v = i32::from(tmp[k]) + i32::from(tmp[k + 5]) - (i32::from(tmp[k + 1]) + i32::from(tmp[k + 4])) * 5 + (i32::from(tmp[k + 2]) + i32::from(tmp[k + 3])) * 20;
                dst[dpos + i * ds + k] = clip1((v + 512) >> 10);
            }
        }
    }

    /// 원본 `PixelAvg_c`
    pub fn avg_blk(dst: &mut [u8], dpos: usize, ds: usize, a: &[u8], apos: usize, a_s: usize, b: &[u8], bpos: usize, b_s: usize, w: usize, h: usize) {
        for i in 0..h {
            for j in 0..w {
                dst[dpos + i * ds + j] = ((i32::from(a[apos + i * a_s + j]) + i32::from(b[bpos + i * b_s + j]) + 1) >> 1) as u8;
            }
        }
    }

    /// 원본 `McChroma_c` 의 가중 평균 부분 (`fx`·`fy` = mv & 7, 둘 다 0 이면 부르는 쪽이 복사): `g_kuiABCD`
    pub fn mc_chroma_bilinear(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, fx: usize, fy: usize, w: usize, h: usize) {
        let a = ((8 - fx) * (8 - fy)) as i32;
        let b = (fx * (8 - fy)) as i32;
        let c = ((8 - fx) * fy) as i32;
        let d = (fx * fy) as i32;
        for i in 0..h {
            let s0 = pos + i * ss;
            let s1 = s0 + ss;
            for j in 0..w {
                dst[dpos + i * ds + j] = ((a * i32::from(src[s0 + j]) + b * i32::from(src[s0 + j + 1]) + c * i32::from(src[s1 + j]) + d * i32::from(src[s1 + j + 1]) + 32) >> 6) as u8;
            }
        }
    }

    /// 원본 `IdctResAddPred_c` (decode_mb_aux.cpp:42): 4x4 역변환 + 예측에 더하기 (`rs` = 16개 계수, 래스터 순서).
    /// 중간값 `iSrc[16]` 은 원본이 `int16_t` 이므로 16비트로 자른다.
    pub fn idct4_add(pred: &mut [u8], off: usize, stride: usize, rs: &[i16]) {
        let mut src = [0i16; 16];
        for i in 0..4 {
            let y = i << 2;
            let t0 = i32::from(rs[y]) + i32::from(rs[y + 2]);
            let t1 = i32::from(rs[y]) - i32::from(rs[y + 2]);
            let t2 = i32::from(rs[y + 1] >> 1) - i32::from(rs[y + 3]);
            let t3 = i32::from(rs[y + 1]) + i32::from(rs[y + 3] >> 1);
            src[y] = (t0 + t3) as i16;
            src[y + 1] = (t1 + t2) as i16;
            src[y + 2] = (t1 - t2) as i16;
            src[y + 3] = (t0 - t3) as i16;
        }
        for i in 0..4 {
            let t1 = i32::from(src[i]) + i32::from(src[i + 8]);
            let t2 = i32::from(src[i + 4]) + i32::from(src[i + 12] >> 1);
            let t3 = (32 + t1 + t2) >> 6;
            let t4 = (32 + t1 - t2) >> 6;
            let (r0, r1, r2, r3) = (off + i, off + i + stride, off + i + 2 * stride, off + i + 3 * stride);
            pred[r0] = clip1(t3 + i32::from(pred[r0]));
            pred[r3] = clip1(t4 + i32::from(pred[r3]));
            let t1 = i32::from(src[i]) - i32::from(src[i + 8]);
            let t2 = i32::from(src[i + 4] >> 1) - i32::from(src[i + 12]);
            pred[r1] = clip1(((32 + t1 + t2) >> 6) + i32::from(pred[r1]));
            pred[r2] = clip1(((32 + t1 - t2) >> 6) + i32::from(pred[r2]));
        }
    }

    /// 8x8 변환의 한 줄(또는 열) 1차원 변환. 원본의 `int16_t p[8], a[4], b[8]` 가 16비트이므로 중간값마다 16비트로 자른다. 출력 8개.
    #[inline]
    fn idct8_1d(p: [i16; 8]) -> [i16; 8] {
        let pi = |k: usize| i32::from(p[k]);
        let mut a = [0i16; 4];
        let mut b = [0i16; 8];
        a[0] = (pi(0) + pi(4)) as i16;
        a[1] = (pi(0) - pi(4)) as i16;
        a[2] = (pi(6) - (pi(2) >> 1)) as i16;
        a[3] = (pi(2) + (pi(6) >> 1)) as i16;
        let ai = |a: &[i16; 4], k: usize| i32::from(a[k]);
        b[0] = (ai(&a, 0) + ai(&a, 3)) as i16;
        b[2] = (ai(&a, 1) - ai(&a, 2)) as i16;
        b[4] = (ai(&a, 1) + ai(&a, 2)) as i16;
        b[6] = (ai(&a, 0) - ai(&a, 3)) as i16;
        a[0] = (-pi(3) + pi(5) - pi(7) - (pi(7) >> 1)) as i16;
        a[1] = (pi(1) + pi(7) - pi(3) - (pi(3) >> 1)) as i16;
        a[2] = (-pi(1) + pi(7) + pi(5) + (pi(5) >> 1)) as i16;
        a[3] = (pi(3) + pi(5) + pi(1) + (pi(1) >> 1)) as i16;
        b[1] = (ai(&a, 0) + (ai(&a, 3) >> 2)) as i16;
        b[3] = (ai(&a, 1) + (ai(&a, 2) >> 2)) as i16;
        b[5] = (ai(&a, 2) - (ai(&a, 1) >> 2)) as i16;
        b[7] = (ai(&a, 3) - (ai(&a, 0) >> 2)) as i16;
        let bi = |k: usize| i32::from(b[k]);
        [
            (bi(0) + bi(7)) as i16,
            (bi(2) - bi(5)) as i16,
            (bi(4) + bi(3)) as i16,
            (bi(6) + bi(1)) as i16,
            (bi(6) - bi(1)) as i16,
            (bi(4) - bi(3)) as i16,
            (bi(2) + bi(5)) as i16,
            (bi(0) - bi(7)) as i16,
        ]
    }

    /// 원본 `IdctResAddPred8x8_c` (decode_mb_aux.cpp:79): 8x8 역변환(가로 → 세로) + 예측에 더하기. `rs` = 64개 계수 (래스터).
    pub fn idct8_add(pred: &mut [u8], off: usize, stride: usize, rs: &[i16]) {
        let mut tmp = [0i16; 64];
        let mut res = [0i16; 64];
        // 가로
        for i in 0..8 {
            let mut p = [0i16; 8];
            p.copy_from_slice(&rs[i << 3..(i << 3) + 8]);
            let o = idct8_1d(p);
            tmp[i << 3..(i << 3) + 8].copy_from_slice(&o);
        }
        // 세로
        for i in 0..8 {
            let mut p = [0i16; 8];
            for j in 0..8 {
                p[j] = tmp[i + (j << 3)];
            }
            let o = idct8_1d(p);
            for j in 0..8 {
                res[(j << 3) + i] = o[j];
            }
        }
        for i in 0..8 {
            for j in 0..8 {
                let d = off + i * stride + j;
                pred[d] = clip1(((32 + i32::from(res[(i << 3) + j])) >> 6) + i32::from(pred[d]));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 어셈 인자 (주소를 rcx 로). 색차 가중치는 16 바이트 정렬이라 메모리 피연산자로 바로 씀
// ---------------------------------------------------------------------------------------------------------------------

/// 보간 한 조각: src 는 블록 원점(정수 위치), dst 는 출력 원점
#[repr(C)]
struct McArgs {
    src: *const u8, // +0
    ss: isize,      // +8
    dst: *mut u8,   // +16
    ds: isize,      // +24
    w: usize,       // +32
    h: usize,       // +40
}

/// 두 예측의 평균
#[repr(C)]
struct AvgArgs {
    a: *const u8, // +0
    a_s: isize,   // +8
    b: *const u8, // +16
    b_s: isize,   // +24
    dst: *mut u8, // +32
    ds: isize,    // +40
    w: usize,     // +48
    h: usize,     // +56
}

/// 색차 가중 평균: 가중치는 16비트 ×8 로 늘려 둠
#[repr(C, align(16))]
struct ChromaArgs {
    src: *const u8, // +0
    ss: isize,      // +8
    dst: *mut u8,   // +16
    ds: isize,      // +24
    w: usize,       // +32
    h: usize,       // +40
    _pad: [usize; 2],
    wa: [i16; 8],  // +64
    wb: [i16; 8],  // +80
    wc: [i16; 8],  // +96
    wd: [i16; 8],  // +112
    c32: [i16; 8], // +128
}

/// 역변환: 예측 블록 원점·줄 간격·계수
#[repr(C)]
struct IdctArgs {
    pred: *mut u8,  // +0
    stride: isize,  // +8
    rs: *const i16, // +16
}

// ---------------------------------------------------------------------------------------------------------------------
// 공통 조각 (xmm7 = 0, xmm6 = 16 ×8 워드)
// ---------------------------------------------------------------------------------------------------------------------

// xmm0..5 의 바이트를 워드로
macro_rules! unp6 {
    () => {
        concat!(
            "punpcklbw xmm0, xmm7\n",
            "punpcklbw xmm1, xmm7\n",
            "punpcklbw xmm2, xmm7\n",
            "punpcklbw xmm3, xmm7\n",
            "punpcklbw xmm4, xmm7\n",
            "punpcklbw xmm5, xmm7\n",
        )
    };
}

// xmm0 = (x0 + x5) + 20 (x2 + x3) − 5 (x1 + x4)  (워드, 넘침 없음: −2550..10710)
macro_rules! tap6w {
    () => {
        concat!(
            "paddw xmm0, xmm5\n",
            "paddw xmm1, xmm4\n",
            "paddw xmm2, xmm3\n",
            "psllw xmm2, 2\n",
            "movdqa xmm3, xmm2\n",
            "psllw xmm3, 2\n",
            "paddw xmm2, xmm3\n",
            "movdqa xmm3, xmm1\n",
            "psllw xmm3, 2\n",
            "paddw xmm1, xmm3\n",
            "paddw xmm0, xmm2\n",
            "psubw xmm0, xmm1\n",
        )
    };
}

// xmm0 = clip1((xmm0 + 16) >> 5) 를 바이트로 (packuswb 의 포화 = 0..255 자르기)
macro_rules! fin5 {
    () => {
        concat!("paddw xmm0, xmm6\n", "psraw xmm0, 5\n", "packuswb xmm0, xmm0\n")
    };
}

// xmm6 = 16 ×8, xmm7 = 0
macro_rules! init67 {
    () => {
        concat!("pxor xmm7, xmm7\n", "pcmpeqw xmm6, xmm6\n", "psrlw xmm6, 15\n", "psllw xmm6, 4\n")
    };
}

macro_rules! save67 {
    () => {
        concat!("sub rsp, 40\n", "movdqu xmmword ptr [rsp], xmm6\n", "movdqu xmmword ptr [rsp + 16], xmm7\n")
    };
}

macro_rules! rest67 {
    () => {
        concat!("movdqu xmm6, xmmword ptr [rsp]\n", "movdqu xmm7, xmmword ptr [rsp + 16]\n", "add rsp, 40\n")
    };
}

// 가로 6탭 한 묶음 (rcx = 가로 자리): $ld/$sz = movq·qword(8점) 또는 movd·dword(4점)
macro_rules! h20_pass {
    ($ld:literal, $sz:literal) => {
        concat!(
            $ld, " xmm0, ", $sz, " ptr [rax + rcx - 2]\n",
            $ld, " xmm1, ", $sz, " ptr [rax + rcx - 1]\n",
            $ld, " xmm2, ", $sz, " ptr [rax + rcx]\n",
            $ld, " xmm3, ", $sz, " ptr [rax + rcx + 1]\n",
            $ld, " xmm4, ", $sz, " ptr [rax + rcx + 2]\n",
            $ld, " xmm5, ", $sz, " ptr [rax + rcx + 3]\n",
            unp6!(),
            tap6w!(),
            fin5!(),
            $ld, " ", $sz, " ptr [rdx + rcx], xmm0\n",
        )
    };
}

// 세로 6탭 불러오기 (rax = 첫 줄 자리, rdi = −간격, r10 = 간격, rsi = 셋째 아래 줄): 저장은 호출 쪽
macro_rules! v_load6 {
    ($ld:literal, $sz:literal) => {
        concat!(
            $ld, " xmm0, ", $sz, " ptr [rax + rdi*2]\n",
            $ld, " xmm1, ", $sz, " ptr [rax + rdi]\n",
            $ld, " xmm2, ", $sz, " ptr [rax]\n",
            $ld, " xmm3, ", $sz, " ptr [rax + r10]\n",
            $ld, " xmm4, ", $sz, " ptr [rax + r10*2]\n",
            $ld, " xmm5, ", $sz, " ptr [rsi]\n",
        )
    };
}

// hv22 의 2단: rcx 가 가리키는 중간 칸(워드 열, 레인 k 의 탭 t 는 [rcx + 2(k+t)])에서 8점 가로 탭을 32비트로 →
// xmm8 = 8 바이트 (packuswb). 상수: xmm11 = (1,-5), xmm12 = (20,20), xmm13 = (-5,1), xmm14 = 512. xmm6·7 은 건드리지 않음 (xmm7 = 0 유지)
macro_rules! hv_s2 {
    () => {
        concat!(
            "movdqu xmm0, xmmword ptr [rcx]\n",
            "movdqu xmm1, xmmword ptr [rcx + 2]\n",
            "movdqu xmm2, xmmword ptr [rcx + 4]\n",
            "movdqu xmm3, xmmword ptr [rcx + 6]\n",
            "movdqu xmm4, xmmword ptr [rcx + 8]\n",
            "movdqu xmm5, xmmword ptr [rcx + 10]\n",
            // 낮은 4점
            "movdqa xmm8, xmm0\n",
            "punpcklwd xmm8, xmm1\n",
            "pmaddwd xmm8, xmm11\n",
            "movdqa xmm9, xmm2\n",
            "punpcklwd xmm9, xmm3\n",
            "pmaddwd xmm9, xmm12\n",
            "movdqa xmm10, xmm4\n",
            "punpcklwd xmm10, xmm5\n",
            "pmaddwd xmm10, xmm13\n",
            "paddd xmm8, xmm9\n",
            "paddd xmm8, xmm10\n",
            "paddd xmm8, xmm14\n",
            "psrad xmm8, 10\n",
            // 높은 4점
            "punpckhwd xmm0, xmm1\n",
            "pmaddwd xmm0, xmm11\n",
            "punpckhwd xmm2, xmm3\n",
            "pmaddwd xmm2, xmm12\n",
            "punpckhwd xmm4, xmm5\n",
            "pmaddwd xmm4, xmm13\n",
            "paddd xmm0, xmm2\n",
            "paddd xmm0, xmm4\n",
            "paddd xmm0, xmm14\n",
            "psrad xmm0, 10\n",
            "packssdw xmm8, xmm0\n",
            "packuswb xmm8, xmm8\n",
        )
    };
}

// 8x8 전치: xmm0..7 (줄) → xmm8..15 (열). 워드 → 더블워드 → 쿼드워드 순
macro_rules! tr8 {
    () => {
        concat!(
            "movdqa xmm8, xmm0\n", "punpcklwd xmm8, xmm1\n",
            "movdqa xmm9, xmm0\n", "punpckhwd xmm9, xmm1\n",
            "movdqa xmm10, xmm2\n", "punpcklwd xmm10, xmm3\n",
            "movdqa xmm11, xmm2\n", "punpckhwd xmm11, xmm3\n",
            "movdqa xmm12, xmm4\n", "punpcklwd xmm12, xmm5\n",
            "movdqa xmm13, xmm4\n", "punpckhwd xmm13, xmm5\n",
            "movdqa xmm14, xmm6\n", "punpcklwd xmm14, xmm7\n",
            "movdqa xmm15, xmm6\n", "punpckhwd xmm15, xmm7\n",
            "movdqa xmm0, xmm8\n", "punpckldq xmm0, xmm10\n",
            "movdqa xmm1, xmm8\n", "punpckhdq xmm1, xmm10\n",
            "movdqa xmm2, xmm9\n", "punpckldq xmm2, xmm11\n",
            "movdqa xmm3, xmm9\n", "punpckhdq xmm3, xmm11\n",
            "movdqa xmm4, xmm12\n", "punpckldq xmm4, xmm14\n",
            "movdqa xmm5, xmm12\n", "punpckhdq xmm5, xmm14\n",
            "movdqa xmm6, xmm13\n", "punpckldq xmm6, xmm15\n",
            "movdqa xmm7, xmm13\n", "punpckhdq xmm7, xmm15\n",
            "movdqa xmm8, xmm0\n", "punpcklqdq xmm8, xmm4\n",
            "movdqa xmm9, xmm0\n", "punpckhqdq xmm9, xmm4\n",
            "movdqa xmm10, xmm1\n", "punpcklqdq xmm10, xmm5\n",
            "movdqa xmm11, xmm1\n", "punpckhqdq xmm11, xmm5\n",
            "movdqa xmm12, xmm2\n", "punpcklqdq xmm12, xmm6\n",
            "movdqa xmm13, xmm2\n", "punpckhqdq xmm13, xmm6\n",
            "movdqa xmm14, xmm3\n", "punpcklqdq xmm14, xmm7\n",
            "movdqa xmm15, xmm3\n", "punpckhqdq xmm15, xmm7\n",
        )
    };
}

// 8점 1차원 역변환: 입력 [rsp + 0..128] (p0..p7, 각 16바이트 = 8 레인), 출력 [rsp + 128..256] (o0..o7). 16비트 칸 그대로(원본 int16_t)
macro_rules! idct8_1d {
    () => {
        concat!(
            "movdqu xmm0, xmmword ptr [rsp]\n",
            "movdqu xmm1, xmmword ptr [rsp + 16]\n",
            "movdqu xmm2, xmmword ptr [rsp + 32]\n",
            "movdqu xmm3, xmmword ptr [rsp + 48]\n",
            "movdqu xmm4, xmmword ptr [rsp + 64]\n",
            "movdqu xmm5, xmmword ptr [rsp + 80]\n",
            "movdqu xmm6, xmmword ptr [rsp + 96]\n",
            "movdqu xmm7, xmmword ptr [rsp + 112]\n",
            // 짝수: a0 = p0+p4, a1 = p0-p4, a2 = p6-(p2>>1), a3 = p2+(p6>>1)
            "movdqa xmm8, xmm0\n", "paddw xmm8, xmm4\n",
            "movdqa xmm9, xmm0\n", "psubw xmm9, xmm4\n",
            "movdqa xmm10, xmm2\n", "psraw xmm10, 1\n",
            "movdqa xmm0, xmm6\n", "psubw xmm0, xmm10\n",
            "movdqa xmm10, xmm6\n", "psraw xmm10, 1\n", "paddw xmm10, xmm2\n",
            // b0 = a0+a3 (x11), b6 = a0-a3 (x8), b2 = a1-a2 (x12), b4 = a1+a2 (x9)
            "movdqa xmm11, xmm8\n", "paddw xmm11, xmm10\n", "psubw xmm8, xmm10\n",
            "movdqa xmm12, xmm9\n", "psubw xmm12, xmm0\n", "paddw xmm9, xmm0\n",
            // 홀수: a0' = -p3+p5-p7-(p7>>1) (x0), a1' = p1+p7-p3-(p3>>1) (x2), a2' = -p1+p7+p5+(p5>>1) (x4), a3' = p3+p5+p1+(p1>>1) (x6)
            "movdqa xmm0, xmm5\n", "psubw xmm0, xmm3\n",
            "movdqa xmm2, xmm7\n", "psraw xmm2, 1\n", "paddw xmm2, xmm7\n", "psubw xmm0, xmm2\n",
            "movdqa xmm2, xmm1\n", "paddw xmm2, xmm7\n",
            "movdqa xmm4, xmm3\n", "psraw xmm4, 1\n", "paddw xmm4, xmm3\n", "psubw xmm2, xmm4\n",
            "movdqa xmm4, xmm7\n", "psubw xmm4, xmm1\n",
            "movdqa xmm6, xmm5\n", "psraw xmm6, 1\n", "paddw xmm6, xmm5\n", "paddw xmm4, xmm6\n",
            "movdqa xmm6, xmm3\n", "paddw xmm6, xmm5\n",
            "movdqa xmm10, xmm1\n", "psraw xmm10, 1\n", "paddw xmm10, xmm1\n", "paddw xmm6, xmm10\n",
            // b1 = a0' + (a3'>>2) (x1), b3 = a1' + (a2'>>2) (x3), b5 = a2' - (a1'>>2) (x7), b7 = a3' - (a0'>>2) (x10)
            "movdqa xmm1, xmm6\n", "psraw xmm1, 2\n", "paddw xmm1, xmm0\n",
            "movdqa xmm3, xmm4\n", "psraw xmm3, 2\n", "paddw xmm3, xmm2\n",
            "movdqa xmm5, xmm2\n", "psraw xmm5, 2\n", "movdqa xmm7, xmm4\n", "psubw xmm7, xmm5\n",
            "movdqa xmm5, xmm0\n", "psraw xmm5, 2\n", "movdqa xmm10, xmm6\n", "psubw xmm10, xmm5\n",
            // 출력: o0 = b0+b7 (x13), o7 = b0-b7 (x14), o1 = b2-b5 (x15), o6 = b2+b5 (x0), o2 = b4+b3 (x2), o5 = b4-b3 (x4), o3 = b6+b1 (x5), o4 = b6-b1 (x6)
            "movdqa xmm13, xmm11\n", "paddw xmm13, xmm10\n", "movdqa xmm14, xmm11\n", "psubw xmm14, xmm10\n",
            "movdqa xmm15, xmm12\n", "psubw xmm15, xmm7\n", "movdqa xmm0, xmm12\n", "paddw xmm0, xmm7\n",
            "movdqa xmm2, xmm9\n", "paddw xmm2, xmm3\n", "movdqa xmm4, xmm9\n", "psubw xmm4, xmm3\n",
            "movdqa xmm5, xmm8\n", "paddw xmm5, xmm1\n", "movdqa xmm6, xmm8\n", "psubw xmm6, xmm1\n",
            "movdqu xmmword ptr [rsp + 128], xmm13\n",
            "movdqu xmmword ptr [rsp + 144], xmm15\n",
            "movdqu xmmword ptr [rsp + 160], xmm2\n",
            "movdqu xmmword ptr [rsp + 176], xmm5\n",
            "movdqu xmmword ptr [rsp + 192], xmm6\n",
            "movdqu xmmword ptr [rsp + 208], xmm4\n",
            "movdqu xmmword ptr [rsp + 224], xmm0\n",
            "movdqu xmmword ptr [rsp + 240], xmm14\n",
        )
    };
}

// xmm6~15 저장·복원 (160 바이트)
macro_rules! save615 {
    ($base:literal) => {
        concat!(
            "movdqu xmmword ptr [rsp + ", $base, "], xmm6\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 16], xmm7\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 32], xmm8\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 48], xmm9\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 64], xmm10\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 80], xmm11\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 96], xmm12\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 112], xmm13\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 128], xmm14\n",
            "movdqu xmmword ptr [rsp + ", $base, " + 144], xmm15\n",
        )
    };
}

macro_rules! rest615 {
    ($base:literal) => {
        concat!(
            "movdqu xmm6, xmmword ptr [rsp + ", $base, "]\n",
            "movdqu xmm7, xmmword ptr [rsp + ", $base, " + 16]\n",
            "movdqu xmm8, xmmword ptr [rsp + ", $base, " + 32]\n",
            "movdqu xmm9, xmmword ptr [rsp + ", $base, " + 48]\n",
            "movdqu xmm10, xmmword ptr [rsp + ", $base, " + 64]\n",
            "movdqu xmm11, xmmword ptr [rsp + ", $base, " + 80]\n",
            "movdqu xmm12, xmmword ptr [rsp + ", $base, " + 96]\n",
            "movdqu xmm13, xmmword ptr [rsp + ", $base, " + 112]\n",
            "movdqu xmm14, xmmword ptr [rsp + ", $base, " + 128]\n",
            "movdqu xmm15, xmmword ptr [rsp + ", $base, " + 144]\n",
        )
    };
}

// 평균 한 종류 (폭별로 불러오기·저장 명령이 다름)
macro_rules! avg_fn {
    ($name:literal, $ld:literal, $sz:literal, $lbl:literal) => {
        concat!(
            ".p2align 4\n",
            ".globl ", $name, "\n",
            $name, ":\n",
            "mov rax, qword ptr [rcx]\n",
            "mov r10, qword ptr [rcx + 8]\n",
            "mov rdx, qword ptr [rcx + 16]\n",
            "mov r11, qword ptr [rcx + 24]\n",
            "mov r8, qword ptr [rcx + 32]\n",
            "mov r9, qword ptr [rcx + 40]\n",
            "mov rcx, qword ptr [rcx + 56]\n",
            $lbl, ":\n",
            $ld, " xmm0, ", $sz, " ptr [rax]\n",
            $ld, " xmm1, ", $sz, " ptr [rdx]\n",
            "pavgb xmm0, xmm1\n",
            $ld, " ", $sz, " ptr [r8], xmm0\n",
            "add rax, r10\n",
            "add rdx, r11\n",
            "add r8, r9\n",
            "dec rcx\n",
            "jnz ", $lbl, "b\n",
            "ret\n",
        )
    };
}

// 색차 한 줄 묶음 (폭 8: movq, 폭 4: movd)
macro_rules! chroma_body {
    ($ld:literal, $sz:literal, $lbl:literal) => {
        concat!(
            $lbl, ":\n",
            $ld, " xmm0, ", $sz, " ptr [rax]\n",
            $ld, " xmm1, ", $sz, " ptr [rax + 1]\n",
            $ld, " xmm2, ", $sz, " ptr [rax + r10]\n",
            $ld, " xmm3, ", $sz, " ptr [rax + r10 + 1]\n",
            "punpcklbw xmm0, xmm4\n",
            "punpcklbw xmm1, xmm4\n",
            "punpcklbw xmm2, xmm4\n",
            "punpcklbw xmm3, xmm4\n",
            "pmullw xmm0, xmmword ptr [rcx + 64]\n",
            "pmullw xmm1, xmmword ptr [rcx + 80]\n",
            "pmullw xmm2, xmmword ptr [rcx + 96]\n",
            "pmullw xmm3, xmmword ptr [rcx + 112]\n",
            "paddw xmm0, xmm1\n",
            "paddw xmm2, xmm3\n",
            "paddw xmm0, xmm2\n",
            "paddw xmm0, xmmword ptr [rcx + 128]\n",
            "psrlw xmm0, 6\n",
            "packuswb xmm0, xmm0\n",
            $ld, " ", $sz, " ptr [rdx], xmm0\n",
            "add rax, r10\n",
            "add rdx, r11\n",
            "dec r9\n",
            "jnz ", $lbl, "b\n",
            "ret\n",
        )
    };
}

// SAFETY(어셈 전체): 각 함수는 인자 구조체가 말하는 영역만 읽고 쓴다 — 겉함수가 그 영역이 조각 안임을 확인한 뒤에만 부른다(`region_ok`·`out_ok`).
// Win64 규약: xmm6~15·rsi·rdi·rbx 는 스택에 저장·복원, 그 밖에는 휘발성 레지스터만 씀, 방향 플래그 안 건드림. 모든 SSE 메모리 접근은 정렬 무관(movdqu·movq·movd)
// 이거나, 정렬된 `ChromaArgs` 의 `pmullw/paddw xmmword ptr [rcx + 64..]`.
core::arch::global_asm!(
    ".text",
    // ------------------------------------------------------------------ 가로 6탭 (원본 McHorVer20): 폭 4·8·16
    ".p2align 4",
    ".globl msx_h264_mc_h20_sse2",
    "msx_h264_mc_h20_sse2:",
    save67!(),
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov r8, qword ptr [rcx + 32]",
    "mov r9, qword ptr [rcx + 40]",
    init67!(),
    "cmp r8, 4",
    "je 31f",
    "10:",
    "xor ecx, ecx",
    "11:",
    h20_pass!("movq", "qword"),
    "add rcx, 8",
    "cmp rcx, r8",
    "jb 11b",
    "add rax, r10",
    "add rdx, r11",
    "dec r9",
    "jnz 10b",
    "jmp 39f",
    "31:",
    "xor ecx, ecx",
    h20_pass!("movd", "dword"),
    "add rax, r10",
    "add rdx, r11",
    "dec r9",
    "jnz 31b",
    "39:",
    rest67!(),
    "ret",
    // ------------------------------------------------------------------ 세로 6탭 (원본 McHorVer02): 열 묶음마다 줄을 따라 내려감
    ".p2align 4",
    ".globl msx_h264_mc_v02_sse2",
    "msx_h264_mc_v02_sse2:",
    "push rsi",
    "push rdi",
    "push rbx",
    save67!(),
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov r8, qword ptr [rcx + 32]",
    "mov rdi, r10",
    "neg rdi",
    init67!(),
    "cmp r8, 4",
    "je 51f",
    // 8열 묶음
    "50:",
    "mov r9, qword ptr [rcx + 40]",
    "52:",
    "lea rsi, [rax + r10*2]",
    "add rsi, r10",
    v_load6!("movq", "qword"),
    unp6!(),
    tap6w!(),
    fin5!(),
    "movq qword ptr [rdx], xmm0",
    "add rax, r10",
    "add rdx, r11",
    "dec r9",
    "jnz 52b",
    "mov rbx, qword ptr [rcx + 40]",
    "imul rbx, r10",
    "sub rax, rbx",
    "mov rbx, qword ptr [rcx + 40]",
    "imul rbx, r11",
    "sub rdx, rbx",
    "add rax, 8",
    "add rdx, 8",
    "sub r8, 8",
    "jnz 50b",
    "jmp 59f",
    // 4열 한 번
    "51:",
    "mov r9, qword ptr [rcx + 40]",
    "53:",
    "lea rsi, [rax + r10*2]",
    "add rsi, r10",
    v_load6!("movd", "dword"),
    unp6!(),
    tap6w!(),
    fin5!(),
    "movd dword ptr [rdx], xmm0",
    "add rax, r10",
    "add rdx, r11",
    "dec r9",
    "jnz 53b",
    "59:",
    rest67!(),
    "pop rbx",
    "pop rdi",
    "pop rsi",
    "ret",
    // ------------------------------------------------------------------ 가로·세로 (원본 McHorVer22): 줄마다 세로 탭(워드)을 중간 칸에 쌓고 그 위에서 가로 탭(32비트)
    // 스택: [rsp + 0 .. 160] xmm6~15 저장, [rsp + 160 .. 224] 중간 칸(워드 32개)
    ".p2align 4",
    ".globl msx_h264_mc_hv22_sse2",
    "msx_h264_mc_hv22_sse2:",
    "push rsi",
    "push rdi",
    "push rbx",
    "sub rsp, 224",
    save615!("0"),
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov r8, qword ptr [rcx + 32]",
    "mov r9, qword ptr [rcx + 40]",
    "mov rdi, r10",
    "neg rdi",
    "pxor xmm7, xmm7",
    "mov ecx, 0xFFFB0001",
    "movd xmm11, ecx",
    "pshufd xmm11, xmm11, 0",
    "mov ecx, 0x00140014",
    "movd xmm12, ecx",
    "pshufd xmm12, xmm12, 0",
    "mov ecx, 0x0001FFFB",
    "movd xmm13, ecx",
    "pshufd xmm13, xmm13, 0",
    "mov ecx, 512",
    "movd xmm14, ecx",
    "pshufd xmm14, xmm14, 0",
    // 줄 하나
    "70:",
    "xor ebx, ebx",
    "71:",
    // 1단: 열 rbx−2 부터 8열의 세로 탭을 워드로 → [rsp + 160 + rbx*2]
    "lea rcx, [rax + rbx - 2]",
    "lea rsi, [rcx + r10*2]",
    "add rsi, r10",
    "movq xmm0, qword ptr [rcx + rdi*2]",
    "movq xmm1, qword ptr [rcx + rdi]",
    "movq xmm2, qword ptr [rcx]",
    "movq xmm3, qword ptr [rcx + r10]",
    "movq xmm4, qword ptr [rcx + r10*2]",
    "movq xmm5, qword ptr [rsi]",
    unp6!(),
    tap6w!(),
    "movdqu xmmword ptr [rsp + rbx*2 + 160], xmm0",
    "lea rcx, [r8 - 3]",
    "cmp rbx, rcx",
    "jae 72f",
    "add rbx, 8",
    "cmp rbx, rcx",
    "jbe 71b",
    "mov rbx, rcx",
    "jmp 71b",
    "72:",
    // 2단: 8점 묶음마다 (폭 4 는 한 번, 4바이트만 씀)
    "xor ebx, ebx",
    "cmp r8, 4",
    "je 74f",
    "73:",
    "lea rcx, [rsp + rbx*2 + 160]",
    hv_s2!(),
    "movq qword ptr [rdx + rbx], xmm8",
    "add rbx, 8",
    "cmp rbx, r8",
    "jb 73b",
    "jmp 75f",
    "74:",
    "lea rcx, [rsp + 160]",
    hv_s2!(),
    "movd dword ptr [rdx], xmm8",
    "75:",
    "add rax, r10",
    "add rdx, r11",
    "dec r9",
    "jnz 70b",
    rest615!("0"),
    "add rsp, 224",
    "pop rbx",
    "pop rdi",
    "pop rsi",
    "ret",
    // ------------------------------------------------------------------ 두 예측 평균 (원본 PixelAvg): 폭 16·8·4
    avg_fn!("msx_h264_avg16_sse2", "movdqu", "xmmword", "80"),
    avg_fn!("msx_h264_avg8_sse2", "movq", "qword", "82"),
    avg_fn!("msx_h264_avg4_sse2", "movd", "dword", "83"),
    // ------------------------------------------------------------------ 색차 1/8 화소 가중 평균 (원본 McChroma 의 A·B·C·D): 폭 8 또는 4
    ".p2align 4",
    ".globl msx_h264_chroma_sse2",
    "msx_h264_chroma_sse2:",
    "mov rax, qword ptr [rcx]",
    "mov r10, qword ptr [rcx + 8]",
    "mov rdx, qword ptr [rcx + 16]",
    "mov r11, qword ptr [rcx + 24]",
    "mov r8, qword ptr [rcx + 32]",
    "mov r9, qword ptr [rcx + 40]",
    "pxor xmm4, xmm4",
    "cmp r8, 4",
    "je 96f",
    chroma_body!("movq", "qword", "95"),
    chroma_body!("movd", "dword", "96"),
    // ------------------------------------------------------------------ 4x4 역변환 + 예측에 더하기 (원본 IdctResAddPred)
    ".p2align 4",
    ".globl msx_h264_idct4_sse2",
    "msx_h264_idct4_sse2:",
    save67!(),
    "mov rdx, qword ptr [rcx]",
    "mov r8, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    "movq xmm0, qword ptr [rax]",
    "movq xmm1, qword ptr [rax + 8]",
    "movq xmm2, qword ptr [rax + 16]",
    "movq xmm3, qword ptr [rax + 24]",
    // 줄 → 열
    "punpcklwd xmm0, xmm1",
    "punpcklwd xmm2, xmm3",
    "movdqa xmm4, xmm0",
    "punpckldq xmm0, xmm2", // [열0 | 열1]
    "punpckhdq xmm4, xmm2", // [열2 | 열3]
    "movdqa xmm1, xmm0",
    "psrldq xmm1, 8",
    "movdqa xmm3, xmm4",
    "psrldq xmm3, 8",
    "movdqa xmm2, xmm4",
    // 가로 단계 (열 벡터끼리): t0 = x0+x2, t1 = x0-x2, t2 = (x1>>1)-x3, t3 = x1+(x3>>1)
    "movdqa xmm4, xmm0",
    "paddw xmm4, xmm2", // t0
    "psubw xmm0, xmm2", // t1
    "movdqa xmm5, xmm1",
    "psraw xmm5, 1",
    "psubw xmm5, xmm3", // t2
    "psraw xmm3, 1",
    "paddw xmm1, xmm3", // t3
    "movdqa xmm2, xmm4",
    "paddw xmm2, xmm1", // R0 = t0+t3
    "psubw xmm4, xmm1", // R3 = t0-t3
    "movdqa xmm3, xmm0",
    "paddw xmm3, xmm5", // R1 = t1+t2
    "psubw xmm0, xmm5", // R2 = t1-t2
    // 열 → 줄: M_y = (R0[y], R1[y], R2[y], R3[y])
    "punpcklwd xmm2, xmm3",
    "punpcklwd xmm0, xmm4",
    "movdqa xmm5, xmm2",
    "punpckldq xmm2, xmm0", // [M0 | M1]
    "punpckhdq xmm5, xmm0", // [M2 | M3]
    // 세로 단계 (32비트): 줄 M_y 를 부호 늘림
    "movdqa xmm0, xmm2",
    "punpcklwd xmm0, xmm0",
    "psrad xmm0, 16", // S0
    "movdqa xmm1, xmm2",
    "punpckhwd xmm1, xmm1",
    "psrad xmm1, 16", // S1
    "movdqa xmm3, xmm5",
    "punpcklwd xmm3, xmm3",
    "psrad xmm3, 16", // S2
    "movdqa xmm4, xmm5",
    "punpckhwd xmm4, xmm4",
    "psrad xmm4, 16", // S3
    "mov eax, 32",
    "movd xmm6, eax",
    "pshufd xmm6, xmm6, 0",
    "movdqa xmm2, xmm0",
    "paddd xmm2, xmm3", // t1 = S0+S2
    "psubd xmm0, xmm3", // u1 = S0-S2
    "movdqa xmm5, xmm4",
    "psrad xmm5, 1",
    "paddd xmm5, xmm1", // t2 = S1 + (S3>>1)
    "psrad xmm1, 1",
    "psubd xmm1, xmm4", // u2 = (S1>>1) - S3
    "paddd xmm2, xmm6",
    "paddd xmm0, xmm6",
    "movdqa xmm3, xmm2",
    "paddd xmm3, xmm5",
    "psrad xmm3, 6", // 줄 0
    "psubd xmm2, xmm5",
    "psrad xmm2, 6", // 줄 3
    "movdqa xmm4, xmm0",
    "paddd xmm4, xmm1",
    "psrad xmm4, 6", // 줄 1
    "psubd xmm0, xmm1",
    "psrad xmm0, 6", // 줄 2
    // 예측 줄을 더하고 0..255 로
    "pxor xmm7, xmm7",
    "lea r9, [rdx + r8*2]",
    "movd xmm5, dword ptr [rdx]",
    "punpcklbw xmm5, xmm7",
    "punpcklwd xmm5, xmm7",
    "paddd xmm3, xmm5",
    "movd xmm5, dword ptr [rdx + r8]",
    "punpcklbw xmm5, xmm7",
    "punpcklwd xmm5, xmm7",
    "paddd xmm4, xmm5",
    "movd xmm5, dword ptr [r9]",
    "punpcklbw xmm5, xmm7",
    "punpcklwd xmm5, xmm7",
    "paddd xmm0, xmm5",
    "movd xmm5, dword ptr [r9 + r8]",
    "punpcklbw xmm5, xmm7",
    "punpcklwd xmm5, xmm7",
    "paddd xmm2, xmm5",
    "packssdw xmm3, xmm4",
    "packssdw xmm0, xmm2",
    "packuswb xmm3, xmm0",
    "movd dword ptr [rdx], xmm3",
    "psrldq xmm3, 4",
    "movd dword ptr [rdx + r8], xmm3",
    "psrldq xmm3, 4",
    "movd dword ptr [r9], xmm3",
    "psrldq xmm3, 4",
    "movd dword ptr [r9 + r8], xmm3",
    rest67!(),
    "ret",
    // ------------------------------------------------------------------ 8x8 역변환 + 예측에 더하기 (원본 IdctResAddPred8x8)
    // 스택: [rsp .. 128] 1차원 입력, [rsp+128 .. 256] 출력, [rsp+256 .. 416] xmm6~15 저장
    ".p2align 4",
    ".globl msx_h264_idct8_sse2",
    "msx_h264_idct8_sse2:",
    "sub rsp, 416",
    save615!("256"),
    "mov rdx, qword ptr [rcx]",
    "mov r8, qword ptr [rcx + 8]",
    "mov rax, qword ptr [rcx + 16]",
    // 줄 불러와 전치 → 열
    "movdqu xmm0, xmmword ptr [rax]",
    "movdqu xmm1, xmmword ptr [rax + 16]",
    "movdqu xmm2, xmmword ptr [rax + 32]",
    "movdqu xmm3, xmmword ptr [rax + 48]",
    "movdqu xmm4, xmmword ptr [rax + 64]",
    "movdqu xmm5, xmmword ptr [rax + 80]",
    "movdqu xmm6, xmmword ptr [rax + 96]",
    "movdqu xmm7, xmmword ptr [rax + 112]",
    tr8!(),
    "movdqu xmmword ptr [rsp], xmm8",
    "movdqu xmmword ptr [rsp + 16], xmm9",
    "movdqu xmmword ptr [rsp + 32], xmm10",
    "movdqu xmmword ptr [rsp + 48], xmm11",
    "movdqu xmmword ptr [rsp + 64], xmm12",
    "movdqu xmmword ptr [rsp + 80], xmm13",
    "movdqu xmmword ptr [rsp + 96], xmm14",
    "movdqu xmmword ptr [rsp + 112], xmm15",
    idct8_1d!(), // 가로 단계 → [rsp+128..256] (레인 = 줄)
    // 다시 전치 → 줄
    "movdqu xmm0, xmmword ptr [rsp + 128]",
    "movdqu xmm1, xmmword ptr [rsp + 144]",
    "movdqu xmm2, xmmword ptr [rsp + 160]",
    "movdqu xmm3, xmmword ptr [rsp + 176]",
    "movdqu xmm4, xmmword ptr [rsp + 192]",
    "movdqu xmm5, xmmword ptr [rsp + 208]",
    "movdqu xmm6, xmmword ptr [rsp + 224]",
    "movdqu xmm7, xmmword ptr [rsp + 240]",
    tr8!(),
    "movdqu xmmword ptr [rsp], xmm8",
    "movdqu xmmword ptr [rsp + 16], xmm9",
    "movdqu xmmword ptr [rsp + 32], xmm10",
    "movdqu xmmword ptr [rsp + 48], xmm11",
    "movdqu xmmword ptr [rsp + 64], xmm12",
    "movdqu xmmword ptr [rsp + 80], xmm13",
    "movdqu xmmword ptr [rsp + 96], xmm14",
    "movdqu xmmword ptr [rsp + 112], xmm15",
    idct8_1d!(), // 세로 단계 → [rsp+128..256] (줄 j = res[j][0..8])
    // (32 + r) >> 6 (포화 덧셈) + 예측 → 0..255
    "mov eax, 32",
    "movd xmm15, eax",
    "pshuflw xmm15, xmm15, 0",
    "punpcklqdq xmm15, xmm15",
    "pxor xmm14, xmm14",
    "xor r10d, r10d",
    "90:",
    "movdqu xmm0, xmmword ptr [rsp + r10 + 128]",
    "paddsw xmm0, xmm15",
    "psraw xmm0, 6",
    "movq xmm1, qword ptr [rdx]",
    "punpcklbw xmm1, xmm14",
    "paddw xmm0, xmm1",
    "packuswb xmm0, xmm0",
    "movq qword ptr [rdx], xmm0",
    "add rdx, r8",
    "add r10, 16",
    "cmp r10, 128",
    "jb 90b",
    rest615!("256"),
    "add rsp, 416",
    "ret",
);

unsafe extern "win64" {
    fn msx_h264_mc_h20_sse2(a: *const McArgs);
    fn msx_h264_mc_v02_sse2(a: *const McArgs);
    fn msx_h264_mc_hv22_sse2(a: *const McArgs);
    fn msx_h264_avg16_sse2(a: *const AvgArgs);
    fn msx_h264_avg8_sse2(a: *const AvgArgs);
    fn msx_h264_avg4_sse2(a: *const AvgArgs);
    fn msx_h264_chroma_sse2(a: *const ChromaArgs);
    fn msx_h264_idct4_sse2(a: *const IdctArgs);
    fn msx_h264_idct8_sse2(a: *const IdctArgs);
}

// ---------------------------------------------------------------------------------------------------------------------
// 안전한 겉함수
// ---------------------------------------------------------------------------------------------------------------------

/// SSE2 를 쓸지 (고른 수준이 스칼라가 아니면 — SSE2·AVX2 수준 모두 SSE2 판)
#[inline]
fn use_simd() -> bool {
    level() != Level::Scalar
}

/// 블록 `[pos − back_rows·stride − back_cols ..= pos + fwd_rows·stride + (w − 1) + fwd_cols]` 가 길이 `len` 안인지 (`w ≥ 1`)
#[inline]
fn region_ok(len: usize, pos: usize, stride: usize, back_rows: usize, fwd_rows: usize, back_cols: usize, fwd_cols: usize, w: usize) -> bool {
    let lo = (back_rows as u128) * (stride as u128) + back_cols as u128;
    let hi = pos as u128 + (fwd_rows as u128) * (stride as u128) + (w as u128 - 1) + fwd_cols as u128;
    lo <= pos as u128 && hi < len as u128
}

/// 쓰는 칸 `[dpos ..= dpos + (h − 1)·ds + w − 1]` 이 `len` 안인지 (`h ≥ 1`)
#[inline]
fn out_ok(len: usize, dpos: usize, ds: usize, w: usize, h: usize) -> bool {
    dpos as u128 + (h as u128 - 1) * ds as u128 + w as u128 <= len as u128
}

#[inline]
fn simd_shape(w: usize, h: usize) -> bool {
    matches!(w, 4 | 8 | 16) && (1..=16).contains(&h)
}

/// 가로 6탭 (원본 `McHorVer20_c`): `pos` 는 블록 원점 — 읽는 칸 줄마다 `pos−2 ..= pos+w+2`. [`scalar::mc_h20`] 와 비트까지 같다
pub fn mc_h20(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
    if !use_simd() || !simd_shape(w, h) || !region_ok(src.len(), pos, ss, 0, h - 1, 2, 3, w) || !out_ok(dst.len(), dpos, ds, w, h) {
        return scalar::mc_h20(src, pos, ss, dst, dpos, ds, w, h);
    }
    let a = McArgs { src: src[pos..].as_ptr(), ss: ss as isize, dst: dst[dpos..].as_mut_ptr(), ds: ds as isize, w, h };
    // SAFETY: region_ok 로 줄 0..h 마다 pos−2 ..= pos+w+2(= w−1+3) 가 src 안, out_ok 로 dst 쓰는 칸이 dst 안 — 어셈은 그 칸만 읽고(폭 4 는 movd, 8·16 은 8점씩 읽어
    // 마지막 읽기가 +w+2 를 넘지 않음) 쓰는 칸은 줄마다 정확히 w 바이트. 수준이 스칼라가 아니면 SSE2 를 쓸 수 있다(`Level::choose`).
    unsafe { msx_h264_mc_h20_sse2(&a) }
}

/// 세로 6탭 (원본 `McHorVer02_c`): 읽는 칸 줄 `−2 ..= h+2`, 열 `0..w`. [`scalar::mc_v02`] 와 비트까지 같다
pub fn mc_v02(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
    if !use_simd() || !simd_shape(w, h) || !region_ok(src.len(), pos, ss, 2, h + 2, 0, 0, w) || !out_ok(dst.len(), dpos, ds, w, h) {
        return scalar::mc_v02(src, pos, ss, dst, dpos, ds, w, h);
    }
    let a = McArgs { src: src[pos..].as_ptr(), ss: ss as isize, dst: dst[dpos..].as_mut_ptr(), ds: ds as isize, w, h };
    // SAFETY: region_ok 로 줄 −2 ..= h+2, 열 0..w 가 src 안 (어셈은 열 묶음 8·4 점씩, 정확히 그 열만), out_ok 로 dst 쓰는 칸이 dst 안. SSE2 는 위와 같음.
    unsafe { msx_h264_mc_v02_sse2(&a) }
}

/// 가로·세로 (원본 `McHorVer22_c`): 읽는 칸 줄 `−2 ..= h+2`, 열 `−2 ..= w+2`. [`scalar::mc_hv22`] 와 비트까지 같다
pub fn mc_hv22(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, w: usize, h: usize) {
    if !use_simd() || !simd_shape(w, h) || !region_ok(src.len(), pos, ss, 2, h + 2, 2, 3, w) || !out_ok(dst.len(), dpos, ds, w, h) {
        return scalar::mc_hv22(src, pos, ss, dst, dpos, ds, w, h);
    }
    let a = McArgs { src: src[pos..].as_ptr(), ss: ss as isize, dst: dst[dpos..].as_mut_ptr(), ds: ds as isize, w, h };
    // SAFETY: region_ok 로 줄 −2 ..= h+2, 열 −2 ..= w+2 가 src 안 — 어셈은 줄마다 열 −2 .. w+2 의 w+5 칸을 8칸씩(마지막 묶음은 겹쳐 w−3 부터) 읽어 그 안.
    // 스택의 작업 칸(워드 32개)은 w+5 ≤ 21 칸만 쓰고 읽기는 그보다 앞 24 칸 안. dst 쓰는 칸은 out_ok 안.
    unsafe { msx_h264_mc_hv22_sse2(&a) }
}

/// 두 예측의 평균 `(a + b + 1) >> 1` (원본 `PixelAvg_c`). [`scalar::avg_blk`] 와 비트까지 같다
pub fn avg_blk(dst: &mut [u8], dpos: usize, ds: usize, a: &[u8], apos: usize, a_s: usize, b: &[u8], bpos: usize, b_s: usize, w: usize, h: usize) {
    if !use_simd() || !simd_shape(w, h) || !region_ok(a.len(), apos, a_s, 0, h - 1, 0, 0, w) || !region_ok(b.len(), bpos, b_s, 0, h - 1, 0, 0, w) || !out_ok(dst.len(), dpos, ds, w, h) {
        return scalar::avg_blk(dst, dpos, ds, a, apos, a_s, b, bpos, b_s, w, h);
    }
    let args = AvgArgs { a: a[apos..].as_ptr(), a_s: a_s as isize, b: b[bpos..].as_ptr(), b_s: b_s as isize, dst: dst[dpos..].as_mut_ptr(), ds: ds as isize, w, h };
    // SAFETY: region_ok 로 a·b 의 줄 0..h, 열 0..w 가, out_ok 로 dst 쓰는 칸이 조각 안 — 어셈은 폭 w 만큼(16·8·4)만 읽고 쓴다. SSE2 는 위와 같음.
    unsafe {
        match w {
            16 => msx_h264_avg16_sse2(&args),
            8 => msx_h264_avg8_sse2(&args),
            _ => msx_h264_avg4_sse2(&args),
        }
    }
}

/// 색차 1/8 화소 가중 평균 (원본 `McChroma_c`, `fx`·`fy` = mv & 7): 읽는 칸 줄 `0 ..= h`, 열 `0 ..= w`. [`scalar::mc_chroma_bilinear`] 와 비트까지 같다
pub fn mc_chroma_bilinear(src: &[u8], pos: usize, ss: usize, dst: &mut [u8], dpos: usize, ds: usize, fx: usize, fy: usize, w: usize, h: usize) {
    if !use_simd() || !matches!(w, 4 | 8) || !(1..=16).contains(&h) || fx > 7 || fy > 7 || !region_ok(src.len(), pos, ss, 0, h, 0, 1, w) || !out_ok(dst.len(), dpos, ds, w, h) {
        return scalar::mc_chroma_bilinear(src, pos, ss, dst, dpos, ds, fx, fy, w, h);
    }
    let wt = |v: usize| [v as i16; 8];
    let a = ChromaArgs {
        src: src[pos..].as_ptr(),
        ss: ss as isize,
        dst: dst[dpos..].as_mut_ptr(),
        ds: ds as isize,
        w,
        h,
        _pad: [0; 2],
        wa: wt((8 - fx) * (8 - fy)),
        wb: wt(fx * (8 - fy)),
        wc: wt((8 - fx) * fy),
        wd: wt(fx * fy),
        c32: [32; 8],
    };
    // SAFETY: region_ok 로 줄 0..=h, 열 0..=w 가 src 안 (어셈은 줄마다 열 0..w 와 1..=w 를 폭 w 만큼 읽고 다음 줄도 같게), out_ok 로 dst 쓰는 칸이 안.
    // ChromaArgs 는 16 바이트 정렬이라 가중치 메모리 피연산자가 정렬됨. SSE2 는 위와 같음.
    unsafe { msx_h264_chroma_sse2(&a) }
}

/// 4x4 역변환 + 예측에 더하기 (원본 `IdctResAddPred_c`). `rs` 는 16개 계수(래스터), 바뀌지 않는다. 범위 밖이면 스칼라 판처럼 panic.
/// [`scalar::idct4_add`] 와 비트까지 같다
pub fn idct4_add(pred: &mut [u8], off: usize, stride: usize, rs: &[i16]) {
    if !use_simd() || stride < 4 || rs.len() < 16 || !out_ok(pred.len(), off, stride, 4, 4) {
        return scalar::idct4_add(pred, off, stride, rs);
    }
    let a = IdctArgs { pred: pred[off..].as_mut_ptr(), stride: stride as isize, rs: rs.as_ptr() };
    // SAFETY: out_ok 로 pred 의 줄 0..4 × 열 0..4 가 조각 안(줄 간격 ≥ 4 라 줄끼리 안 겹침), rs 는 16개 이상 — 어셈은 rs 의 16개를 읽고 그 4x4 칸만 읽고 쓴다.
    unsafe { msx_h264_idct4_sse2(&a) }
}

/// 8x8 역변환 + 예측에 더하기 (원본 `IdctResAddPred8x8_c`). `rs` 는 64개 계수(래스터). [`scalar::idct8_add`] 와 비트까지 같다
pub fn idct8_add(pred: &mut [u8], off: usize, stride: usize, rs: &[i16]) {
    if !use_simd() || stride < 8 || rs.len() < 64 || !out_ok(pred.len(), off, stride, 8, 8) {
        return scalar::idct8_add(pred, off, stride, rs);
    }
    let a = IdctArgs { pred: pred[off..].as_mut_ptr(), stride: stride as isize, rs: rs.as_ptr() };
    // SAFETY: out_ok 로 pred 의 줄 0..8 × 열 0..8 이 조각 안(줄 간격 ≥ 8), rs 는 64개 이상 — 어셈은 rs 64개를 읽고 그 8x8 칸만 읽고 쓴다.
    unsafe { msx_h264_idct8_sse2(&a) }
}


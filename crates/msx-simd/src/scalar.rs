// made in Kim.T.W. 수정일 : 2026-11-28
//! 기준 판(스칼라 Rust). SIMD 판은 이 판과 **비트까지 같아야** 한다(무작위·전수 시험).
//! 여기 식은 옮기기 전 msx-core 코드와 글자 그대로 같은 계산이다 — 그 결과는 C 일치 시험(9.0.23 `v9_conv.asm`·`mp4play.c`·`mmv9.c`)이 이미 검증했다.
//!
//! 길이 규칙(모든 판 공통): 처리하는 점 수 `n` 은 입력·출력 조각 길이 중 가장 짧은 것. `n` 뒤의 출력은 건드리지 않는다.

/// YUV 한 점 → 0x00RRGGBB (옛 `mp4play::yuv_to_rgb32`, 9.0.23 `v9_conv.asm` `v9_yuv2rgb` 의 식):
/// r = (298(y−16) + kr(v−128) + 128) >> 8 … 0~255 로 자름. `hd` = HD 계수(BT.709 근사: 459·541·−55·−136), 아니면 SD(409·516·−100·−208)
#[inline]
pub fn yuv_to_rgb32_px(y: u8, u: u8, v: u8, hd: bool) -> u32 {
    let (yy, uu, vv) = (i32::from(y) - 16, i32::from(u) - 128, i32::from(v) - 128);
    let (kr, kb, kg1, kg2) = if hd { (459, 541, -55, -136) } else { (409, 516, -100, -208) };
    let c = |x: i32| ((x + 128) >> 8).clamp(0, 255) as u32;
    let r = c(298 * yy + kr * vv);
    let b = c(298 * yy + kb * uu);
    let g = c(298 * yy + kg1 * uu + kg2 * vv);
    r << 16 | g << 8 | b
}

/// 한 줄: 점마다 `y[i]`·`u[i]`·`v[i]` → `out[i]` (`n` = 네 조각 중 가장 짧은 길이)
pub fn yuv_to_rgb32(y: &[u8], u: &[u8], v: &[u8], out: &mut [u32], hd: bool) {
    for (((o, &y), &u), &v) in out.iter_mut().zip(y).zip(u).zip(v) {
        *o = yuv_to_rgb32_px(y, u, v, hd);
    }
}

/// 세로 합: `out[i] = rows[0][i] + rows[1][i] + …` (u16 로 감아 더함 — 줄 257 개 이하면 넘치지 않음).
/// `n` = min(`out.len()`, 각 줄 길이). 줄이 없으면 `out[..n]` 을 0 으로. 영상 상자 평균(`Player::rgb32`)의 "줄 먼저 더하기"에 쓴다
pub fn sum_rows_u8(rows: &[&[u8]], out: &mut [u16]) {
    let n = rows.iter().fold(out.len(), |n, r| n.min(r.len()));
    let out = &mut out[..n];
    out.fill(0);
    for r in rows {
        for (o, &b) in out.iter_mut().zip(*r) {
            *o = o.wrapping_add(u16::from(b));
        }
    }
}

/// 0x00RRGGBB 한 점 → V9990 화면 13(B2·16비트 색) 값 (옛 `mmv9::frame_bar` 안의 식, 9.0.23 `v9_conv.asm` `v9_pack15`).
/// 위 바이트는 가면으로 지워지므로 아무 값이어도 된다
#[inline]
pub fn rgb32_to_v9_15_px(c: u32) -> u16 {
    (((c >> 3) & 31) | ((c >> 14) & 0x3E0) | ((c >> 1) & 0x7C00)) as u16
}

/// 한 줄: `rgb[i]` → `out[2i]`(낮은 바이트)·`out[2i+1]`(높은 바이트). `n` = min(`rgb.len()`, `out.len()/2`)
pub fn rgb32_to_v9_15(rgb: &[u32], out: &mut [u8]) {
    let (pairs, _) = out.as_chunks_mut::<2>();
    for (&c, o) in rgb.iter().zip(pairs) {
        *o = rgb32_to_v9_15_px(c).to_le_bytes(); // 낮은 바이트 먼저
    }
}

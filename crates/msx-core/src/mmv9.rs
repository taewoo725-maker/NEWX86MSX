// made in Kim.T.W. 수정일 : 2026-12-07
//! X86 Video 카트리지가 V9990(Gfx9000)에 영상을 내보내는 부분 (9.0.23 `mmv9.c`·`mmv9.h`). 실물 카트리지와 같은 규격: V9990 의 I/O 포트(60h~67h)로만 쓴다(레지스터·VRAM 모두 포트 쓰기).
//!   OPEN 의 화면 번호: 13 = B2 384×240 16비트 색(32768색, 기본·빠름), 14 = B4 768×240 8비트 색(256색 직접색, 오차 확산).
//!   순서: 소프트 리셋(67h=02h) → 해제(67h=01h, MCLK) → 레지스터(64h 번호|80h, 63h 값): R6 모드, R7=0, R8=C0h(화면 켬·커서 끔), R13 색 방식 →
//!   프레임마다 줄별로 쓰기 주소(R0~R2)를 정하고 60h 로 줄 바이트를 씀. 끝낼 때 67h=02h(V9990 화면 꺼짐).

use crate::mmbar::{self, BADGE_H, BADGE_W, BADGE_X, MMBAR_H, MMBAR_W, NONE, SIGN_H, SIGN_W, SIGN_X};
use crate::mmplay::Mp4Engine;
use crate::mp4conv::Duo;
use crate::v9990::V9990;
use msx_types::Rgb32;

pub const B2_16: i32 = 13;
pub const B4_256: i32 = 14;
/// 작업 그림 한 줄 최대 점 수·줄 수
pub const BW: usize = 768;
pub const BH: usize = 240;
/// 작업 메모리 점 수 (`rgb`·`prev` 길이)
pub const RGB_N: usize = BW * BH;

/// 13·14 이면 `true`
pub fn is(scr: i32) -> bool {
    scr == B2_16 || scr == B4_256
}

/// 호출 쪽이 잡아 빌려 주는 작업 메모리 (`rgb`·`prev` = [`RGB_N`] 점, `diffused` = [`RGB_N`] 바이트)
pub struct V9Mem<'a> {
    pub rgb: &'a mut [u32],
    pub prev: &'a mut [u32],
    pub diffused: &'a mut [u8],
}

impl core::fmt::Debug for V9Mem<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("V9Mem").finish_non_exhaustive()
    }
}

/// 앞 프레임의 오차 확산 결과를 다시 쓸 수 있는지 (9.0.23 `diffuse_prev_*`, [`start`] 가 지움)
#[derive(Clone, Copy, Debug, Default)]
pub struct V9Prev {
    ok: bool,
    w: i32,
    ov: bool,
}

/// 호출마다 빌려 주는 V9990 과 작업 메모리 (`VidDev.v9`)
pub struct V9Out<'d, 'v> {
    pub v: &'d mut V9990<'v>,
    pub mem: V9Mem<'d>,
}

/// 본체가 가진 V9990 과 작업 메모리 둘 다 있을 때만 `VidDev.v9` 로 빌려 줌
pub fn out<'d, 'v, 'm>(v: &'d mut Option<V9990<'v>>, m: &'d mut Option<V9Mem<'m>>) -> Option<V9Out<'d, 'v>> {
    match (v.as_mut(), m.as_mut()) {
        (Some(v), Some(m)) => Some(V9Out { v, mem: V9Mem { rgb: &mut *m.rgb, prev: &mut *m.prev, diffused: &mut *m.diffused } }),
        _ => None,
    }
}

fn reg(v: &mut V9990<'_>, r: u8, val: u8) {
    v.write(4, 0x80 | r); // 80h = 번호 자동 증가 끔
    v.write(3, val);
}

fn wa(v: &mut V9990<'_>, a: u32) {
    reg(v, 0, a as u8);
    reg(v, 1, (a >> 8) as u8);
    reg(v, 2, ((a >> 16) & 7) as u8);
}

/// V9990 을 해당 모드로 켜고 비움
pub fn start(v: &mut V9990<'_>, prev: &mut V9Prev, scr: i32) {
    prev.ok = false;
    v.write(7, 0x02); // 소프트 리셋 (레지스터 모두 0)
    v.write(7, 0x01); // 해제 + MCLK (B2·B4 는 이 방식)
    reg(v, 6, if scr == B2_16 { 0x97 } else { 0xAA }); // 비트맵 | B2/B4 | 이미지 폭 512/1024 | 16비트/8비트 색
    reg(v, 7, 0x00);
    reg(v, 13, if scr == B2_16 { 0x00 } else { 0x40 }); // 8비트 직접색(GGGRRRBB)
    reg(v, 15, 0);
    reg(v, 16, 0);
    for r in 17..=20 {
        reg(v, r, 0); // 스크롤 0
    }
    wa(v, 0);
    let z = [0u8; 1024];
    for _ in 0..240 {
        v.write_vram(&z); // 화면 비움
    }
    reg(v, 8, 0xC0); // 화면 켬, 커서 끔
}

/// V9990 을 리셋 상태로 (그 화면 꺼짐)
pub fn stop(v: &mut V9990<'_>) {
    v.write(7, 0x02);
}

// ---- 256색(GGGRRRBB) 오차 확산 (Floyd-Steinberg, 줄마다 방향 바꿈). 오차는 1/16 점 단위 정수 ----
fn quant_level(v: i32, n: i32) -> i32 {
    (v * n * 2 + 255) / 510
}

fn level_value(q: i32, n: i32) -> i32 {
    (q * 255 * 2 + n) / (2 * n)
}

struct DTab {
    dq_r: [u8; 256],
    dq_b: [u8; 256],
    dv_r: [i32; 8],
    dv_b: [i32; 4],
}

fn dtab() -> DTab {
    let mut t = DTab { dq_r: [0; 256], dq_b: [0; 256], dv_r: [0; 8], dv_b: [0; 4] };
    for v in 0..256 {
        t.dq_r[v as usize] = quant_level(v, 7) as u8;
        t.dq_b[v as usize] = quant_level(v, 3) as u8;
    }
    for q in 0..=7 {
        t.dv_r[q as usize] = level_value(q, 7) * 16;
    }
    for q in 0..=3 {
        t.dv_b[q as usize] = level_value(q, 3) * 16;
    }
    t
}

fn clamp16(v: i32) -> i32 {
    v.clamp(0, 255 * 16)
}

type ErrRow = [[i32; BW + 2]; 3];

/// 한 줄을 오차 확산으로 변환. `dir` = +1 왼쪽→오른쪽, -1 오른쪽→왼쪽. `cur` 는 이 줄에 들어온 오차, `nxt` 는 다음 줄로 줄 오차 (가로 w+2칸, x+1 이 이 점)
fn diffuse_row(t: &DTab, srow: &[u32], drow: &mut [u8], w: usize, dir: i32, cur: &mut ErrRow, nxt: &mut ErrRow) {
    let mut x = if dir > 0 { 0i32 } else { w as i32 - 1 };
    for _ in 0..w {
        let px = srow[x as usize];
        let c = x as usize + 1; // 이 점의 칸
        let l = (x + 1 - dir) as usize; // 아래 줄 앞쪽
        let n = (x + 1 + dir) as usize; // 옆·아래 줄 뒤쪽
        let vr = clamp16(((px >> 16) & 255) as i32 * 16 + cur[0][c]);
        let vg = clamp16(((px >> 8) & 255) as i32 * 16 + cur[1][c]);
        let vb = clamp16((px & 255) as i32 * 16 + cur[2][c]);
        let qr = t.dq_r[((vr + 8) >> 4) as usize] as usize;
        let qg = t.dq_r[((vg + 8) >> 4) as usize] as usize;
        let qb = t.dq_b[((vb + 8) >> 4) as usize] as usize;
        let e = [vr - t.dv_r[qr], vg - t.dv_r[qg], vb - t.dv_b[qb]];
        for k in 0..3 {
            let (r7, r3, r5) = ((e[k] * 7) >> 4, (e[k] * 3) >> 4, (e[k] * 5) >> 4);
            cur[k][n] += r7;
            nxt[k][l] += r3;
            nxt[k][c] += r5;
            nxt[k][n] += e[k] - r7 - r3 - r5;
        }
        drow[x as usize] = ((qg << 5) | (qr << 2) | qb) as u8;
        x += dir;
    }
}

/// 글자 줄(plain): 오차를 받지도 퍼뜨리지도 않고 가장 가까운 색
fn nearest_row(t: &DTab, srow: &[u32], drow: &mut [u8], w: usize) {
    for x in 0..w {
        let px = srow[x];
        drow[x] = (t.dq_r[((px >> 8) & 255) as usize] << 5) | (t.dq_r[((px >> 16) & 255) as usize] << 2) | t.dq_b[(px & 255) as usize];
    }
}

/// RGB(0x00RRGGBB) → GGGRRRBB 오차 확산 (9.0.23 `mmv9_diffuse8`). `plain_top` 보다 위 줄과 `plain_bot` 이하 줄은 오차 없이 가장 가까운 색
pub fn diffuse8(src: &[u32], w: usize, h: usize, dst: &mut [u8], plain_top: usize, plain_bot: usize) {
    let t = dtab();
    let mut err: [ErrRow; 2] = [[[0; BW + 2]; 3]; 2];
    for y in 0..h {
        let srow = &src[y * w..y * w + w];
        let drow = &mut dst[y * w..y * w + w];
        if y < plain_top || y >= plain_bot {
            nearest_row(&t, srow, drow, w);
            err[(y & 1) ^ 1] = [[0; BW + 2]; 3]; // 다음 줄이 받을 오차는 0
            continue;
        }
        let (e0, e1) = err.split_at_mut(1);
        let (cur, nxt) = if y & 1 == 0 { (&mut e0[0], &mut e1[0]) } else { (&mut e1[0], &mut e0[0]) };
        for c in nxt.iter_mut() {
            c[..w + 2].fill(0); // 다음 줄 오차는 이 줄이 채움
        }
        diffuse_row(&t, srow, drow, w, if y & 1 != 0 { -1 } else { 1 }, cur, nxt);
    }
}

/// 글자 줄 바탕 초록 (0x00RRGGBB)
const OVL_GREEN: u32 = 0x10_D040;

/// 글자 줄(X86MV 가 보낸 4096바이트)을 RGB 위에: 위 24줄·아래 40줄, 가로 256칸을 `w` 폭으로 늘림, 색 0=검정 1=흰색
fn ovl(rgb: &mut [u32], w: usize, ov: &[u8], bg: u32) {
    for y in 0..BH {
        let blk: i32 = if y < 24 {
            (y >> 3) as i32
        } else if y >= BH - 40 {
            3 + ((y - (BH - 40)) >> 3) as i32
        } else {
            -1
        };
        if blk < 0 {
            continue;
        }
        let row = &mut rgb[y * w..y * w + w];
        for (x, p) in row.iter_mut().enumerate() {
            let sx = x * 256 / w;
            let ix = blk as usize * 256 + (sx >> 3) * 8 + (y & 7);
            let cb = ov[2048 + ix];
            let on = (ov[ix] >> (7 - (sx & 7))) & 1;
            let lit = if on != 0 { cb >> 4 } else { cb & 15 };
            *p = if lit != 0 { OVL_GREEN } else { bg };
        }
    }
}

/// 파란 표시줄: mmbar 의 칸 역할(어둠·밝음·막대·글자)을 RGB 로
const BAR_RGB: [u32; 4] = [0x00_0000, 0xFF_FFFF, 0x28_50D8, 0xFF_FFFF];

fn paint_bar(rgb: &mut [u32], w: usize, st: &mmbar::BarState) {
    let mut roles: mmbar::Roles = [[0; MMBAR_W]; MMBAR_H];
    mmbar::render(st, &mut roles);
    for j in 0..MMBAR_H {
        let row = &mut rgb[(BH - MMBAR_H + j) * w..(BH - MMBAR_H + j) * w + w];
        for (x, p) in row.iter_mut().enumerate() {
            *p = BAR_RGB[usize::from(roles[j][x * MMBAR_W / w] & 3)];
        }
    }
}

/// 이름표(글자 줄 아래 28줄째)와 일시정지 큰 표시(가운데)
fn paint_overlay(rgb: &mut [u32], w: usize, scr: i32, st: &mmbar::BarState, with_badge: bool) {
    if with_badge {
        let mut badge: mmbar::Badge = [[0; BADGE_W]; BADGE_H];
        mmbar::badge(scr, &mut badge);
        for j in 0..BADGE_H {
            for x in BADGE_X * w / 256..(BADGE_X + BADGE_W) * w / 256 {
                let i = (x * 256 / w) as i32 - BADGE_X as i32;
                if i < 0 || i >= BADGE_W as i32 || badge[j][i as usize] == NONE {
                    continue;
                }
                rgb[(28 + j) * w + x] = BAR_RGB[usize::from(badge[j][i as usize] & 3)];
            }
        }
    }
    if st.paused {
        let mut sign: mmbar::Sign = [[0; SIGN_W]; SIGN_H];
        mmbar::sign(&mut sign);
        for j in 0..SIGN_H {
            for x in SIGN_X * w / 256..(SIGN_X + SIGN_W) * w / 256 {
                let i = (x * 256 / w) as i32 - SIGN_X as i32;
                if i < 0 || i >= SIGN_W as i32 || sign[j][i as usize] == NONE {
                    continue;
                }
                rgb[(BH / 2 - 20 + j) * w + x] = BAR_RGB[usize::from(sign[j][i as usize] & 3)];
            }
        }
    }
}

/// 마지막 해독 그림(+ 글자 줄 `ov`·파란 표시줄 `bar`)을 V9990 VRAM 에 (9.0.23 `mmv9_frame_bar`). `bg` = 영상 둘레 띠·글자 줄 바탕 색 0x00RRGGBB(MSX 테두리 색)
#[allow(clippy::too_many_arguments)] // 9.0.23 `mmv9_frame_bar` 의 인자에 작업 메모리·엔진·테두리 색을 더함
pub fn frame_bar(v: &mut V9990<'_>, m: &mut V9Mem<'_>, prev: &mut V9Prev, scr: i32, ov: Option<&[u8]>, bar: Option<&mmbar::BarState>, eng: &dyn Mp4Engine, bg: u32, par: Option<&dyn Duo>) {
    let w = if scr == B2_16 { 384usize } else { 768 };
    if !eng.rgb32_par(msx_simd::as_rgb32_mut(m.rgb), w as i32, BH as i32, w, scr == B2_16, Rgb32::new(bg), par) {
        return;
    }
    if let (Some(o), None) = (ov, bar) {
        ovl(m.rgb, w, o, bg); // 파란 표시줄이 있으면 옛 초록 글자 줄은 안 얹음
    }
    if let (Some(_), Some(b)) = (ov, bar) {
        paint_bar(m.rgb, w, b);
    }
    if let Some(b) = bar {
        paint_overlay(m.rgb, w, scr, b, ov.is_some()); // 글자 줄이 켜졌을 때만 (꺼지면 영상을 가리지 않음)
    }
    let use_diffuse = scr == B4_256;
    if use_diffuse {
        let n = w * BH;
        let same = prev.ok && prev.w == w as i32 && prev.ov == ov.is_some() && m.rgb[..n] == m.prev[..n];
        if !same {
            diffuse8(m.rgb, w, BH, m.diffused, if ov.is_some() { 24 } else { 0 }, if ov.is_some() { BH - 40 } else { BH });
            m.prev[..n].copy_from_slice(&m.rgb[..n]);
            prev.ok = true;
            prev.w = w as i32;
            prev.ov = ov.is_some();
        }
    }
    let mut ln = [0u8; BW * 2];
    for y in 0..BH {
        wa(v, y as u32 * 1024);
        if use_diffuse {
            v.write_vram(&m.diffused[y * w..y * w + w]);
            continue;
        }
        // 화면 13 (16비트 색, 낮은 바이트 먼저): ((c>>3)&31)|((c>>14)&0x3E0)|((c>>1)&0x7C00) — `msx_simd` 커널 (9.0.23 `v9_pack15`)
        msx_simd::rgb32_to_v9_15(msx_simd::as_rgb32(&m.rgb[y * w..y * w + w]), &mut ln[..2 * w]);
        v.write_vram(&ln[..2 * w]);
    }
}

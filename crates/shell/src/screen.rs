// made in Kim.T.W. 수정일 : 2026-12-22
//! 화면 배치·그리기 — 9.0.23 `kernel/fe.c` 와 같은 규칙 (S1a).
//!
//! - 틀은 늘 256×212 점. 192줄 화면은 틀 가운데(위아래 10줄 = 테두리색).
//! - 세로는 위아래 2 mm(EDID — 없으면 화면 높이의 1 %)만 빼고 채우고, 그 여백의 반만큼 다시 넓힌다.
//! - 점 모양 1.104 (4:3), PC 화면 점이 정사각이 아니면 EDID 로 보정. 정수 아닌 확대: 줄마다 `row_y`, 512 점마다 폭 `xw`.
//! - 그림 바깥은 테두리색(위·아래 여백 = 첫 줄·끝 줄 테두리색, 옆 = 줄마다 테두리색).
//! - 바뀐 줄만 다시 그린다(9.0.23 `shadow`). 결과는 뒷버퍼(화면 크기 32비트) — 껍데기가 바뀐 줄 범위만 화면으로 보낸다.
//!
//! - D3: V99x8 줄 종류(9.0.23 `pres_line`·`present_impl`) — 팔레트 번호(프레임 안에서 팔레트가 바뀌면 줄마다 팔레트 묶음),
//!   SCREEN 8 직접색, YJK(·YAE, 스프라이트 겹침), R#18 화면 위치(가로는 줄마다·세로는 첫 줄), 인터레이스 짝·홀 필드(줄 위쪽 반 = 짝수 필드).
//!
//! - V3: Gfx9000(V9990) 화면 — 9.0.23 `present_v9990`(화면 소스 "자동" = V9990 이 화면을 내보내면 V9990 만, 위아래 여백 없이 화면 높이 전부,
//!   640×240 출력 버퍼를 그림 칸에 늘려 그림, 줄이 바뀐 곳만). 화면 소스(`VideoSource`, `fx::Video::vsrc`): 자동 · MSX · V9990 ·
//!   겹치기(MSX 를 그린 뒤 V9990 을 50 % 로 섞음, 매 프레임 전부) · 나란히(왼쪽 반 MSX · 오른쪽 반 V9990, 각각 비율 지킴) — 9.0.23 `vcomp`.
//!
//! - UI-3 화면 효과: 모니터 종류·밝기/대비/채도/감마(팔레트에 먼저 적용), 스캔라인, 화면비(`Aspect`), 모니터 에뮬레이션·번짐·잔상·잡음
//!   (9.0.23 `fe_monemu.inc` — [`crate::fx`]). 기본 설정이면 이전과 똑같이 그린다.
//! - UI-3 화면 확대 나눠 하기(9.0.23 8.0.23 `PRES_NCHUNK` 다중 CPU): 줄을 6 조각으로 나눠 일꾼 코어와 함께 그린다([`Par`]).
//!   조각이 서로 다른 줄 범위(뒷버퍼·그림자)만 만지므로 혼자 그릴 때와 결과가 같다. 에뮬레이션 그림은 혼자(9.0.23 도 같음).
//!
//! - 카트리지 자체 화면(OPEN P4 = 15, `msx_core::mmcart`): 카트리지가 자기 RGB 버퍼에 그린 영상을 [`Screen::present_cart`] 가 그림 칸에 늘려 올린다(`seq` 가 바뀐 때만, 줄 띠는 [`Par`] 와 나눔).
//!   켜져 있는 동안은 MSX 그리기를 건너뛰고(위아래 여백 없이 V9990 만 보일 때와 같은 배치, 바깥 띠 검정), 꺼지면 [`Screen::set_cart`] 가 MSX 화면을 통째로 다시 그리게 한다.
//!
//! 옆 패널 상태 아이콘은 [`crate::status`].

use crate::fx::{self, Emu, Fx, Geom, Pix, Video};
use msx_core::msx::CartView;
use msx_core::v9990::{self, V9990};
use msx_core::vdp::{self, VDP_H, VDP_W, Vdp};

/// 틀 줄 수 (9.0.23 `FRAME_LINES`)
pub const FRAME_LINES: u32 = 212;

/// 줄 나눠 그리기 조각 수 (9.0.23 `PRES_NCHUNK`)
pub const PRES_NCHUNK: usize = 6;

/// 이번에 화면으로 보낼 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dirty {
    /// 화면 전체 (여백을 다시 칠했음)
    pub full: bool,
    /// 그림 칸 안에서 바뀐 줄 범위 [y0, y1) (가로는 `x0..x0+out_w`)
    pub y0: u32,
    pub y1: u32,
}

impl Dirty {
    fn add_rows(&mut self, a: u32, b: u32) {
        if b <= a {
            return;
        }
        if self.y1 <= self.y0 {
            self.y0 = a;
            self.y1 = b;
        } else {
            self.y0 = self.y0.min(a);
            self.y1 = self.y1.max(b);
        }
    }
    pub fn any(&self) -> bool {
        self.full || self.y1 > self.y0
    }
}

/// 일꾼 코어와 나눠 하기 (UEFI = `rt_sched::Pool::par_each_mut`, 호스트 시험 = `HostPool`). 조각마다 `f(번호, &mut 조각)` 을 한 번씩 부른다.
pub trait Par {
    /// 메인까지 몇 갈래로 일할 수 있나 (1 = 혼자)
    fn lanes(&self) -> usize;
    fn each<T: Send>(&self, items: &mut [T], f: &(dyn Fn(usize, &mut T) + Sync));
}

/// 혼자 그리기 (일꾼이 없을 때)
pub struct Serial;

impl Par for Serial {
    fn lanes(&self) -> usize {
        1
    }
    fn each<T: Send>(&self, items: &mut [T], f: &(dyn Fn(usize, &mut T) + Sync)) {
        for (i, it) in items.iter_mut().enumerate() {
            f(i, it);
        }
    }
}

/// 화면.
pub struct Screen {
    pub w: u32,
    pub h: u32,
    pub bgr: bool,
    pub mm_w: u32,
    pub mm_h: u32,
    pub x0: u32,
    pub y0: u32,
    pub out_w: u32,
    pub out_h: u32,
    pub voff: u32,
    pub disp_lines: u32,
    row_y: [u32; FRAME_LINES as usize + 1],
    xw: [u16; VDP_W],
    pal_src: [[u8; 3]; 16],
    /// 화면 설정이 바뀌어 색표를 다시 만들어야 함
    pal_force: bool,
    /// V9968 확장 팔레트가 켜져 있던 상태와 그때의 256 색 (바뀌면 색표를 다시 만듦)
    epal_prev: bool,
    pal256_src: [[u8; 3]; 256],
    pal32: [u32; 16],
    /// SCREEN 8 색 (9.0.23 `g7_32`)
    g7_32: [u32; 256],
    /// 줄마다 팔레트 묶음 (9.0.23 `snap32`)
    snap32: [[u32; 16]; vdp::PAL_SNAPS],
    plmode_prev: bool,
    shadow: [[u8; VDP_W]; VDP_H],
    shadow_odd: [[u8; VDP_W]; VDP_H],
    shadow_ov: [[u8; 256]; VDP_H],
    shadow_direct: [u8; VDP_H],
    shadow_eo: [bool; VDP_H],
    shadow_bd: [u8; VDP_H],
    margin_bd: i16,
    /// 여백을 검정으로 (동영상이 보이는 동안: 위·아래 검은 띠와 같은 색)
    black_border: bool,
    /// 여백을 통째로 다시 칠한 횟수 (옆 패널 아이콘이 다시 그려야 할 때를 안다)
    margin_epoch: u32,
    force: bool,
    /// 지난 프레임에 바깥 영상을 겹친 방식 ([`Screen::video_mode`])
    over_on: u8,
    /// 지금 V9990 화면을 보이는 중 (9.0.23 `vsrc_cur == VSRC_V9990`)
    pub v9_on: bool,
    /// 지금 카트리지 자체 화면을 보이는 중 ([`Screen::present_cart`])
    pub cart_on: bool,
    /// 마지막으로 그린 자체 화면의 `seq` (없으면 아직 안 그림)
    cart_seq: Option<u32>,
    /// 9.0.23 `vcomp`: 0 하나만 보임, 1 겹치기 (V9990 을 MSX 위에 50 %), 2 나란히 (왼쪽 MSX · 오른쪽 V9990), 3 Video9000 겹치기 (투명 색 점만 MSX)
    pub vcomp: u8,
    /// 뒤 버퍼에 Video9000 겹치기의 V9990 점이 얹혀 있음
    v9_over: bool,
    /// 나란히일 때 V9990 그림 칸 (9.0.23 `v9x`·`v9y`·`v9w`·`v9h`)
    pub v9x: u32,
    pub v9y: u32,
    pub v9w: u32,
    pub v9h: u32,
    /// V9990 이전 프레임 (출력 버퍼와 같은 꼴 [`v9990::FB_BYTES`] — 9.0.23 은 V9990 상태 메모리 뒤쪽). 없으면 늘 전부 그림
    v9_sh: Option<&'static mut [u8]>,
    /// 모니터 종류·화면 조절·스캔라인·에뮬레이션 설정과 감마 표
    fx: Fx,
    /// 에뮬레이션 상태와 그 버퍼(줄 RGB + 잔상, [`fx::EMU_WORDS`] 칸). 버퍼가 없으면 번짐·잔상·잡음·모니터 흉내는 못 함
    emu: Emu,
    emu_mem: Option<&'static mut [u32]>,
}

/// 9.0.23 `adj_shift`: `sh` > 0 = 오른쪽으로, 빈 곳은 `fill`
fn adj_shift(dst: &mut [u8; VDP_W], src: &[u8; VDP_W], sh: i32, fill: u8) {
    for (x, d) in dst.iter_mut().enumerate() {
        let s = x as i32 - sh;
        *d = if (0..VDP_W as i32).contains(&s) {
            src[s as usize]
        } else {
            fill
        };
    }
}

/// 줄 하나를 그릴 때 함께 읽는 값 (조각들이 나눠 읽음)
struct Ctx<'a, 'v> {
    v: &'a Vdp<'v>,
    w: u32,
    h: u32,
    x0: u32,
    out_w: u32,
    voff: u32,
    dl: usize,
    row_y: &'a [u32; FRAME_LINES as usize + 1],
    xw: &'a [u16; VDP_W],
    force: bool,
    plmode: bool,
    plany: bool,
    adj_on: bool,
    adj_v: i32,
    bd: u8,
    pal32: &'a [u32; 16],
    g7_32: &'a [u32; 256],
    snap32: &'a [[u32; 16]; vdp::PAL_SNAPS],
    fx: &'a Fx,
    bgr: bool,
    scan: u8,
    emu_on: bool,
}

/// 줄 범위 [y0, y1) 하나가 만지는 것 (겹치지 않는 조각)
struct Chunk<'a> {
    y0: usize,
    y1: usize,
    /// 이 조각의 뒷버퍼 (전체 뒷버퍼의 `base` 번째부터)
    back: &'a mut [u32],
    base: usize,
    shadow: &'a mut [[u8; VDP_W]],
    shadow_odd: &'a mut [[u8; VDP_W]],
    shadow_ov: &'a mut [[u8; 256]],
    shadow_direct: &'a mut [u8],
    shadow_eo: &'a mut [bool],
    /// 에뮬레이션 줄 RGB (`emu_on` 일 때만, 그 밖엔 빈 칸)
    emu_rgb: &'a mut [u32],
    emu_chg: &'a mut [u8],
    dirty: Dirty,
}

impl Ctx<'_, '_> {
    fn pack(&self, c: [u8; 3]) -> u32 {
        let (r, g, b) = (u32::from(c[0]), u32::from(c[1]), u32::from(c[2]));
        if self.bgr {
            (r << 16) | (g << 8) | b
        } else {
            (b << 16) | (g << 8) | r
        }
    }

    /// 9.0.23 `pres_line` — 줄 `y` 하나 (조각 안)
    fn line(&self, ch: &mut Chunk<'_>, y: usize, b: &mut Bufs) {
        let v = self.v;
        let (dl, bd) = (self.dl, self.bd);
        let Bufs {
            adj_e,
            adj_o,
            none,
            blank,
        } = b;
        let (none, blank) = (&*none, &*blank);
        let sy = y as i32 - self.adj_v;
        let (mut src, mut odd, ovp, direct, direct_odd, eo);
        if sy < 0 || sy >= dl as i32 {
            // 밀려 들어온 줄 = 테두리색
            (src, odd, ovp, direct, direct_odd, eo) = (blank, blank, &none[..], 0, 0, false);
        } else {
            let s = sy as usize;
            (src, odd, ovp) = (v.line(s), v.line_odd(s), v.spr_line(s));
            (direct, direct_odd, eo) = (v.line_direct[s], v.line_direct_odd[s], v.line_eo[s] != 0);
            let adj_h = if self.adj_on {
                (i32::from(v.line_adj[s] & 15) ^ 7) - 7
            } else {
                0
            };
            if adj_h != 0 {
                let fill = |dr: u8| {
                    if dr != 0 {
                        if dr == 1 { v.reg[7] } else { 0 }
                    } else {
                        bd
                    }
                };
                adj_shift(adj_e, src, adj_h * 2, fill(direct));
                src = adj_e;
                if eo {
                    adj_shift(adj_o, odd, adj_h * 2, fill(direct_odd));
                    odd = adj_o;
                }
            }
        }
        let li = y - ch.y0;
        if !self.force
            && direct == ch.shadow_direct[li]
            && eo == ch.shadow_eo[li]
            && *src == ch.shadow[li]
            && (!eo || *odd == ch.shadow_odd[li])
            && (direct < 2 || *ovp == ch.shadow_ov[li][..])
        {
            return;
        }
        if direct >= 2 {
            ch.shadow_ov[li].copy_from_slice(ovp);
        }
        ch.shadow[li] = *src;
        if eo {
            ch.shadow_odd[li] = *odd;
        }
        ch.shadow_direct[li] = direct;
        ch.shadow_eo[li] = eo;
        if self.emu_on {
            // 9.0.23 `emu_line_rgb`: 줄 RGB 만 모아 두고 그리기는 `emu_render`
            let out = &mut ch.emu_rgb[li * VDP_W..(li + 1) * VDP_W];
            let ly = if self.plany && y < dl { Some(y) } else { None };
            if direct >= 2 {
                let raw: [u8; 256] = core::array::from_fn(|q| src[2 * q]);
                let mut rgb = [[0u8; 3]; 256];
                let mut pi = [0u8; 256];
                vdp::yjk_line(&raw, direct == 3, &mut rgb, &mut pi);
                for sx in 0..256 {
                    let c = if ovp[sx] != 0xFF {
                        self.g7_32[usize::from(ovp[sx])]
                    } else if pi[sx] != 0xFF {
                        self.pal32[usize::from(pi[sx] & 15)]
                    } else {
                        self.pack(self.fx.tint(rgb[sx]))
                    };
                    out[2 * sx] = c;
                    out[2 * sx + 1] = c;
                }
            } else if direct != 0 {
                for x in 0..VDP_W {
                    out[x] = self.g7_32[usize::from(src[x])];
                }
            } else if let Some(l) = ly {
                let pal = &self.snap32[usize::from(v.line_pal[l])];
                for x in 0..VDP_W {
                    out[x] = pal[usize::from(src[x] & 15)];
                }
            } else {
                for x in 0..VDP_W {
                    out[x] = self.pal32[usize::from(src[x] & 15)];
                }
            }
            ch.emu_chg[li] = 1;
            return;
        }
        let ry = self.row_y[y + self.voff as usize];
        let rh = self.row_y[y + self.voff as usize + 1] - ry;
        if ry + rh > self.h || self.x0 + self.out_w > self.w {
            return;
        }
        let ow = self.out_w as usize;
        // 인터레이스: 위쪽 반 = 짝수 필드, 아래쪽 반 = 홀수 필드
        let even_rows = if eo { rh.div_ceil(2) } else { rh };
        let mut r_mark = (u32::MAX, 0u32);
        for half in 0..if eo { 2 } else { 1 } {
            let (s0, dr) = if half == 1 {
                (odd, direct_odd)
            } else {
                (src, direct)
            };
            let (r0, mut r1) = if half == 1 {
                (even_rows, rh)
            } else {
                (0, even_rows)
            };
            if r1 <= r0 {
                continue;
            }
            // 첫 화면 줄에 펼치고 나머지 줄은 복사
            let first = ((ry + r0) * self.w + self.x0) as usize - ch.base;
            let mut k = first;
            if dr >= 2 {
                // YJK: 4점씩 해독, 스프라이트·YAE 팔레트 점은 따로
                let raw: [u8; 256] = core::array::from_fn(|q| s0[2 * q]);
                let mut rgb = [[0u8; 3]; 256];
                let mut pi = [0u8; 256];
                vdp::yjk_line(&raw, dr == 3, &mut rgb, &mut pi);
                for x in 0..VDP_W {
                    let q = x >> 1;
                    let c = if ovp[q] != 0xFF {
                        self.g7_32[usize::from(ovp[q])]
                    } else if pi[q] != 0xFF {
                        self.pal32[usize::from(pi[q] & 15)]
                    } else {
                        self.pack(self.fx.tint(rgb[q]))
                    };
                    let n = usize::from(self.xw[x]);
                    ch.back[k..k + n].fill(c);
                    k += n;
                }
            } else {
                let pal = if self.plmode && sy >= 0 && sy < dl as i32 {
                    &self.snap32[usize::from(v.line_pal[sy as usize])]
                } else {
                    self.pal32
                };
                for (x, &c) in s0.iter().enumerate() {
                    let px = if dr != 0 {
                        self.g7_32[usize::from(c)]
                    } else {
                        pal[usize::from(c & 15)]
                    };
                    let n = usize::from(self.xw[x]);
                    ch.back[k..k + n].fill(px);
                    k += n;
                }
            }
            let mut r_end = r1;
            if self.scan != 0 && !eo && rh >= 2 {
                // 3.2.10 VID-01: 스캔라인 세기 — 줄의 마지막 화면 줄을 그만큼 어둡게
                r1 = rh - 1;
                let last = ((ry + r1) * self.w + self.x0) as usize - ch.base;
                let f = u32::from(100 - self.scan) * 256 / 100;
                for q in 0..ow {
                    ch.back[last + q] = fx::px_scale(ch.back[first + q], f);
                }
                r_end = rh;
            }
            for r in r0 + 1..r1 {
                let dst = ((ry + r) * self.w + self.x0) as usize - ch.base;
                ch.back.copy_within(first..first + ow, dst);
            }
            r_mark = (r_mark.0.min(ry + r0), r_mark.1.max(ry + r_end));
        }
        ch.dirty.add_rows(r_mark.0, r_mark.1);
    }
}

/// 슈퍼임포즈가 줄마다 읽는 값
struct Over<'a, 'v> {
    v: &'a Vdp<'v>,
    mode: u8,
    src: &'a [u32],
    sw: usize,
    sh: usize,
    row_y: &'a [u32; FRAME_LINES as usize + 1],
    xw: &'a [u16; VDP_W],
    w: u32,
    x0: u32,
    out_w: u32,
    voff: usize,
    dl: usize,
    bgr: bool,
    /// 얹을 화면 줄 범위
    want: (u32, u32),
}

impl Over<'_, '_> {
    /// 틀 줄 `fl` 의 비치는 점 (512 점 가운데). 하나도 없으면 `false`
    fn mask(&self, fl: usize, clear: &mut [bool; VDP_W]) -> bool {
        if self.mode == 2 {
            clear.fill(true);
            return true;
        }
        let v = self.v;
        let border = v.backdrop() & 15 == 0;
        let s = (fl >= self.voff && fl < self.voff + self.dl).then(|| {
            let adj_v = if v.v9938 {
                (i32::from(v.line_adj[0] >> 4) ^ 7) - 7
            } else {
                0
            };
            (fl - self.voff) as i32 - adj_v
        });
        let Some(s) = s.filter(|s| (0..self.dl as i32).contains(s)) else {
            clear.fill(border);
            return border;
        };
        // 녹화와 같은 규칙 (msx_core::vidrec::line_mask)
        msx_core::vidrec::line_mask(v, s as usize, border, clear)
    }

    /// `part` = 틀 줄 `first` 부터의 뒷버퍼
    fn line(&self, part: &mut [u32], first: usize, fl: usize) {
        let (y0, y1) = (self.row_y[fl], self.row_y[fl + 1]);
        let (a, b) = (y0.max(self.want.0), y1.min(self.want.1));
        let mut clear = [false; VDP_W];
        if b <= a || !self.mask(fl, &mut clear) {
            return;
        }
        let (top, height) = (
            self.row_y[0],
            self.row_y[FRAME_LINES as usize] - self.row_y[0],
        );
        let step = ((self.sw as u32) << 16) / self.out_w.max(1);
        for y in a..b {
            let cy = ((y - top) as usize * self.sh / height as usize).min(self.sh - 1);
            let cam = &self.src[cy * self.sw..(cy + 1) * self.sw];
            let at = ((y - self.row_y[first]) * self.w + self.x0) as usize;
            let Some(out) = part.get_mut(at..at + self.out_w as usize) else {
                return;
            };
            let mut k = 0usize;
            for (x, &see) in clear.iter().enumerate() {
                let n = usize::from(self.xw[x]);
                if see && let Some(dots) = out.get_mut(k..k + n) {
                    for (i, o) in dots.iter_mut().enumerate() {
                        let c = cam[((((k + i) as u32 * step) >> 16) as usize).min(self.sw - 1)];
                        *o = if self.bgr {
                            c
                        } else {
                            ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
                        };
                    }
                }
                k += n;
            }
        }
    }
}

/// 줄 하나 그릴 때 쓰는 임시 칸 (조각마다 하나)
struct Bufs {
    adj_e: [u8; VDP_W],
    adj_o: [u8; VDP_W],
    none: [u8; 256],
    blank: [u8; VDP_W],
}

/// 조각 하나를 그린다
fn run_chunk(c: &Ctx<'_, '_>, ch: &mut Chunk<'_>) {
    let mut b = Bufs {
        adj_e: [0; VDP_W],
        adj_o: [0; VDP_W],
        none: [0xFF; 256],
        blank: [c.bd; VDP_W],
    };
    for y in ch.y0..ch.y1 {
        c.line(ch, y, &mut b);
    }
}

impl Screen {
    /// `w`×`h` 화면, `bgr` = BGR 화소 순서, `mm_w`·`mm_h` = EDID 실제 크기(모르면 0).
    pub fn new(w: u32, h: u32, bgr: bool, mm_w: u32, mm_h: u32) -> Self {
        let mut s = Self {
            w,
            h,
            bgr,
            mm_w,
            mm_h,
            x0: 0,
            y0: 0,
            out_w: 0,
            out_h: 0,
            voff: 0,
            disp_lines: 192,
            row_y: [0; FRAME_LINES as usize + 1],
            xw: [0; VDP_W],
            pal_src: [[0; 3]; 16],
            pal_force: false,
            epal_prev: false,
            pal256_src: [[0; 3]; 256],
            pal32: [0; 16],
            g7_32: [0; 256],
            snap32: [[0; 16]; vdp::PAL_SNAPS],
            plmode_prev: false,
            shadow: [[0; VDP_W]; VDP_H],
            shadow_odd: [[0; VDP_W]; VDP_H],
            shadow_ov: [[0; 256]; VDP_H],
            shadow_direct: [0; VDP_H],
            shadow_eo: [false; VDP_H],
            shadow_bd: [0; VDP_H],
            margin_bd: -1,
            black_border: false,
            margin_epoch: 0,
            force: true,
            over_on: 0,
            v9_on: false,
            cart_on: false,
            cart_seq: None,
            vcomp: 0,
            v9_over: false,
            v9x: 0,
            v9y: 0,
            v9w: 0,
            v9h: 0,
            v9_sh: None,
            fx: Fx::new(Video::default()),
            emu: Emu::new(),
            emu_mem: None,
        };
        s.layout(192);
        s
    }

    /// 화면 설정(모니터 종류·화면 조절·스캔라인·화면비·에뮬레이션)을 바꾼다 — 다음 `present` 가 색표·배치·화면 전체를 다시 만든다.
    pub fn set_video(&mut self, v: Video) {
        let old = self.fx.v;
        self.fx.set(v);
        self.pal_force = true;
        if v.aspect != old.aspect {
            let dl = self.disp_lines;
            self.layout(dl);
        }
        self.invalidate();
    }

    /// 지금 화면 설정
    pub fn video(&self) -> Video {
        self.fx.v
    }

    /// 에뮬레이션 그림 버퍼 ([`fx::EMU_WORDS`] 칸 이상, 0 으로 지운 것)를 준다 — 없으면 번짐·잔상·잡음·모니터 흉내는 안 그림
    pub fn set_fx_mem(&mut self, m: &'static mut [u32]) {
        if m.len() >= fx::EMU_WORDS {
            self.emu_mem = Some(m);
            self.force = true;
        }
    }

    /// PC 화면 점 하나의 가로/세로 ×1000 (9.0.23 `phys_pix_mil`)
    fn phys_pix_mil(&self) -> u64 {
        if self.mm_w == 0 || self.mm_h == 0 || self.w == 0 || self.h == 0 {
            return 1000;
        }
        let r = u64::from(self.mm_w) * u64::from(self.h) * 1000
            / (u64::from(self.mm_h) * u64::from(self.w));
        if !(500..=2000).contains(&r) { 1000 } else { r }
    }

    /// 9.0.23 `layout()` (나란히 = 반쪽 폭에 비율을 지켜 맞춤)
    fn layout(&mut self, disp_lines: u32) {
        self.disp_lines = disp_lines;
        self.voff = (FRAME_LINES - disp_lines) / 2;
        let (w, h) = (self.w, self.h);
        let mut margin = (2 * h).checked_div(self.mm_h).unwrap_or(h / 100);
        if margin * 2 + FRAME_LINES > h {
            margin = 0;
        }
        // 자체 화면이 켜져 있으면 Gfx9000 겹치기·나란히 배치(`vcomp`)는 무시 (자체 화면은 늘 그림 칸 하나)
        let vcomp = if self.cart_on { 0 } else { self.vcomp };
        if (self.v9_on || self.cart_on) && vcomp == 0 {
            margin = 0; // 9.0.23 8.0.133: V9990 만 보일 때는 위아래 여백 없이 화면 높이 전부
        }
        let mut out_h = h - 2 * margin;
        let full = self.fx.v.aspect == 2; // 화면 가득: 점 1.000, 가로를 화면 폭 전부
        let pa: u64 = if full { 1000 } else { 1104 };
        let phys = self.phys_pix_mil();
        let mut out_w = (u64::from(out_h) * 256 * pa / (u64::from(FRAME_LINES) * phys)) as u32;
        if full {
            out_w = w;
        } else {
            out_w += margin;
        }
        out_h += margin;
        if out_w > w {
            out_h = (u64::from(w) * u64::from(FRAME_LINES) * phys / (256 * pa)) as u32;
            out_w = w;
        }
        if out_h < FRAME_LINES {
            out_h = FRAME_LINES;
        }
        if vcomp == 2 {
            // 나란히 — 왼쪽 반 = MSX, 오른쪽 반 = V9990. 각 그림은 반쪽 폭에 비율을 지켜 맞춤
            let half = w / 2;
            if out_w > half {
                out_h = (u64::from(out_h) * u64::from(half) / u64::from(out_w)) as u32;
                out_w = half;
            }
            if out_h < FRAME_LINES {
                out_h = FRAME_LINES;
            }
            self.v9w = out_w;
            self.v9h = out_h;
            self.v9y = h.saturating_sub(out_h) / 2;
            self.v9x = (half + half.saturating_sub(out_w) / 2) & !3;
            self.x0 = (half.saturating_sub(out_w) / 2) & !3;
        } else {
            self.x0 = (w.saturating_sub(out_w) / 2) & !3;
        }
        self.out_w = out_w;
        self.out_h = out_h;
        self.y0 = h.saturating_sub(out_h) / 2;
        crate::ui::set_picture(self.x0, out_w);
        for y in 0..=FRAME_LINES {
            self.row_y[y as usize] = self.y0 + y * out_h / FRAME_LINES;
        }
        for x in 0..VDP_W as u32 {
            self.xw[x as usize] =
                ((x + 1) * out_w / VDP_W as u32 - x * out_w / VDP_W as u32) as u16;
        }
    }

    /// 그림 칸의 줄 경계 (`row_y[0..=212]`) — 옆 패널 아이콘이 기준선을 잡을 때
    pub fn row_y(&self) -> &[u32] {
        &self.row_y
    }

    /// 9.0.23 `msx_pic_bottom`: 아래 아이콘 기준선 = MSX 그림 아래 끝 (192줄이면 위아래 테두리 안쪽)
    pub fn pic_bottom(&self) -> u32 {
        let mut b = self.y0 + self.out_h;
        if !self.v9_on && !self.cart_on && self.disp_lines != 0 && self.voff + self.disp_lines <= FRAME_LINES {
            let e = self.row_y[(self.voff + self.disp_lines) as usize];
            if e > self.y0 && e < b {
                b = e;
            }
        }
        b
    }

    /// 팔레트 한 색 → 화면 픽셀 (모니터 종류·화면 조절 적용)
    fn px(&self, c: [u8; 3]) -> u32 {
        let c = self.fx.tint(c);
        let (r, g, b) = (u32::from(c[0]), u32::from(c[1]), u32::from(c[2]));
        if self.bgr {
            (r << 16) | (g << 8) | b
        } else {
            (b << 16) | (g << 8) | r
        }
    }

    /// 9.0.23 `recompute_palette`: 팔레트 16색 + SCREEN 8 색 256 (모니터 종류·화면 조절 적용)
    fn set_palette(&mut self, v: &Vdp<'_>) {
        self.pal_src = v.palette;
        self.epal_prev = v.epal();
        if self.epal_prev {
            self.pal256_src = v.pal256;
        }
        for i in 0..16 {
            self.pal32[i] = self.px(v.palette[i]);
        }
        for c in 0..256 {
            self.g7_32[c] = self.px(v.g7_rgb(c as u8));
        }
    }

    /// MSX 색 `c` 로 칠하기 (9.0.23 `fill_msx`). 화면 밖은 자름.
    fn fill(&self, back: &mut [u32], x: u32, y: u32, w: u32, h: u32, c: u8) {
        let px = if self.black_border { 0 } else { self.pal32[usize::from(c & 15)] };
        let x1 = (x + w).min(self.w);
        let y1 = (y + h).min(self.h);
        for yy in y..y1 {
            let row = (yy * self.w) as usize;
            back[row + x as usize..row + x1 as usize].fill(px);
        }
    }

    /// 옆 여백 (9.0.23 `fill_side_margins` — 줄마다 테두리색)
    fn fill_side_margins(&self, back: &mut [u32], v: &Vdp<'_>) {
        let (x0, rx) = (self.x0, self.x0 + self.out_w);
        let rw = self.w.saturating_sub(rx);
        let dl = self.disp_lines as usize;
        let first = v.line_bd[0];
        let last = v.line_bd[if dl > 0 { dl - 1 } else { 0 }];
        let top = self.row_y[self.voff as usize];
        let bot = self.row_y[(self.voff + self.disp_lines) as usize];
        self.fill(back, 0, 0, x0, top, first);
        if rw > 0 {
            self.fill(back, rx, 0, rw, top, first);
        }
        let mut y = 0;
        while y < dl {
            let mut e = y + 1;
            while e < dl && v.line_bd[e] == v.line_bd[y] {
                e += 1;
            }
            let ya = self.row_y[y + self.voff as usize];
            let yb = self.row_y[e + self.voff as usize];
            self.fill(back, 0, ya, x0, yb - ya, v.line_bd[y]);
            if rw > 0 {
                self.fill(back, rx, ya, rw, yb - ya, v.line_bd[y]);
            }
            y = e;
        }
        if bot < self.h {
            self.fill(back, 0, bot, x0, self.h - bot, last);
            if rw > 0 {
                self.fill(back, rx, bot, rw, self.h - bot, last);
            }
        }
    }

    /// 여백 전부 (9.0.23 `draw_margins`)
    fn draw_margins(&mut self, back: &mut [u32], v: &Vdp<'_>, bd: u8) {
        self.margin_epoch = self.margin_epoch.wrapping_add(1);
        self.shadow_bd = v.line_bd;
        self.fill_side_margins(back, v);
        let dl = self.disp_lines as usize;
        let (tb, bb) = if self.v9_on || self.cart_on {
            (bd, bd)
        } else {
            (v.line_bd[0], v.line_bd[if dl > 0 { dl - 1 } else { 0 }])
        };
        if self.y0 > 0 {
            self.fill(back, self.x0, 0, self.out_w, self.y0, tb);
        }
        if self.y0 + self.out_h < self.h {
            self.fill(
                back,
                self.x0,
                self.y0 + self.out_h,
                self.out_w,
                self.h - self.y0 - self.out_h,
                bb,
            );
        }
        if self.voff > 0 && !self.v9_on && !self.cart_on {
            let v0 = self.voff as usize;
            self.fill(
                back,
                self.x0,
                self.row_y[0],
                self.out_w,
                self.row_y[v0] - self.row_y[0],
                bd,
            );
            let a = self.row_y[v0 + dl];
            self.fill(
                back,
                self.x0,
                a,
                self.out_w,
                self.row_y[FRAME_LINES as usize] - a,
                bd,
            );
        }
        self.margin_bd = i16::from(bd);
    }

    /// 여백을 통째로 다시 칠한 횟수 — 바뀌었으면 옆 패널 아이콘을 다시 그려야 한다
    pub fn margin_epoch(&self) -> u32 {
        self.margin_epoch
    }

    /// 옆 여백의 사각형 `(x0, y0, x1, y1)` 을 그 자리 테두리색으로 다시 칠한다 (아이콘 지우기 — 그림 칸은 건드리지 않음).
    /// 줄마다 테두리색(`line_bd`)이고 위·아래는 첫·끝 줄 색 (9.0.23 `fill_side_margins`).
    pub fn paint_side(&self, back: &mut [u32], v: &Vdp<'_>, r: (u32, u32, u32, u32)) {
        crate::damage::touched(back);
        let (rx0, ry0, rx1, ry1) = (r.0, r.1, r.2.min(self.w), r.3.min(self.h));
        let dl = self.disp_lines as usize;
        let (top, bot) = (
            self.row_y[self.voff as usize],
            self.row_y[self.voff as usize + dl],
        );
        let (pic0, pic1) = (self.x0, self.x0 + self.out_w);
        for y in ry0..ry1 {
            let c = if y < top {
                v.line_bd[0]
            } else if y >= bot {
                v.line_bd[if dl > 0 { dl - 1 } else { 0 }]
            } else {
                let mut i = 0;
                while i + 1 < dl && self.row_y[self.voff as usize + i + 1] <= y {
                    i += 1;
                }
                v.line_bd[i]
            };
            let px = if self.black_border { 0 } else { self.pal32[usize::from(c & 15)] };
            let row = (y * self.w) as usize;
            // 그림 칸 가운데(위·아래 여백 줄은 그림 칸 폭도 칠해 줘야 하지만 아이콘은 옆 여백만 쓴다)
            for (a, b) in [(rx0, rx1.min(pic0)), (rx0.max(pic1), rx1)] {
                if b > a {
                    back[row + a as usize..row + b as usize].fill(px);
                }
            }
        }
    }

    /// 이번 프레임에 바깥 영상을 겹치는 방식([`Vdp::superimpose`], 영상이 없으면 0)을 알린다 (`present` 앞).
    /// 겹치다가 방식이 바뀌면 영상이 남아 있는 줄을 모두 다시 그리게 한다
    pub fn video_mode(&mut self, mode: u8) {
        if self.over_on != 0 && self.over_on != mode {
            self.invalidate();
        }
        self.over_on = mode;
    }

    /// 슈퍼임포즈 ([`Vdp::superimpose`]): `present` 뒤에, 색 0 인 점(또는 전부)에 바깥 영상 한 장(`0x00RRGGBB`, `sw` × `sh`)을 늘려 얹는다.
    /// `fresh` = 새 장이라 그림 칸 전부, 아니면 방금 다시 그린 줄(`d`)에만. 얹은 줄은 `d` 에 더한다. 줄은 `par` 와 나눠 한다.
    #[allow(clippy::too_many_arguments)]
    pub fn superimpose<P: Par>(
        &self,
        back: &mut [u32],
        v: &Vdp<'_>,
        src: &[u32],
        (sw, sh): (usize, usize),
        fresh: bool,
        mut d: Dirty,
        par: &P,
    ) -> Dirty {
        let mode = v.superimpose();
        let (top, bottom) = (self.row_y[0], self.row_y[FRAME_LINES as usize]);
        if mode == 0
            || self.v9_on
            || self.cart_on
            || self.vcomp != 0
            || sw == 0
            || sh == 0
            || src.len() < sw * sh
            || bottom <= top
            || bottom > self.h
            || self.x0 + self.out_w > self.w
            || back.len() < (self.w * self.h) as usize
        {
            return d;
        }
        let all = fresh || d.full;
        if !all && d.y1 <= d.y0 {
            return d;
        }
        let want = if all { (top, bottom) } else { (d.y0, d.y1) };
        crate::damage::touched(back);
        let lines = FRAME_LINES as usize;
        let per = lines.div_ceil(PRES_NCHUNK);
        let mut rest = &mut back[(top * self.w) as usize..(bottom * self.w) as usize];
        let mut parts: [(usize, &mut [u32]); PRES_NCHUNK] =
            core::array::from_fn(|i| ((i * per).min(lines), &mut [] as &mut [u32]));
        for (i, part) in parts.iter_mut().enumerate() {
            let end = ((i + 1) * per).min(lines);
            let n = ((self.row_y[end] - self.row_y[part.0]) * self.w) as usize;
            let (a, b) = core::mem::take(&mut rest).split_at_mut(n);
            (part.1, rest) = (a, b);
        }
        let over = Over {
            v,
            mode,
            src,
            sw,
            sh,
            row_y: &self.row_y,
            xw: &self.xw,
            w: self.w,
            x0: self.x0,
            out_w: self.out_w,
            voff: self.voff as usize,
            dl: self.disp_lines as usize,
            bgr: self.bgr,
            want,
        };
        par.each(&mut parts, &|_, part| {
            let first = part.0;
            for fl in first..(first + per).min(lines) {
                over.line(part.1, first, fl);
            }
        });
        d.add_rows(want.0, want.1);
        d
    }

    /// 화면 밖에서 다른 글자가 덮어썼다(메뉴 등) — 다음 `present` 에서 여백까지 전부 다시 그린다.
    pub fn invalidate(&mut self) {
        self.force = true;
        self.cart_seq = None;
        self.margin_bd = -1;
    }

    /// 여백(좌우·위아래)을 테두리색 대신 검정으로 칠할지. 바뀌면 여백을 다시 그림
    pub fn set_black_border(&mut self, on: bool) {
        if self.black_border != on {
            self.black_border = on;
            self.margin_bd = -1;
        }
    }

    /// 여백만 다시 그리게 한다 (옆 패널 아이콘이 바뀌었을 때 — 9.0.23 `margin_bd = -1`). 그림 칸은 바뀐 줄만.
    pub fn invalidate_margins(&mut self) {
        self.margin_bd = -1;
    }

    /// V9990 그림자를 이미 받았나 (실행 중 Gfx9000 을 또 꽂을 때 메모리를 다시 잡지 않으려고)
    pub fn has_v9_shadow(&self) -> bool {
        self.v9_sh.is_some()
    }

    /// V9990 이전 프레임 자리 ([`v9990::FB_BYTES`] 이상)를 준다 — 없으면 V9990 화면을 매 프레임 전부 그림
    pub fn set_v9_shadow(&mut self, sh: &'static mut [u8]) {
        if sh.len() >= v9990::FB_BYTES {
            self.v9_sh = Some(sh);
        }
    }

    /// 화면 점검(시험판): 뒤 버퍼의 MSX 그림이 지금 처음부터 다시 그린 것과 같은지. 덜 그린 줄이 있으면 (개수, 첫 줄, 끝 줄) — 다시 그린 것이 남는다.
    /// `rows` 는 줄마다의 값을 잠시 두는 자리
    pub fn verify_rows(
        &mut self,
        back: &mut [u32],
        v: &Vdp<'_>,
        v9: Option<&V9990<'_>>,
        rows: &mut [u32],
    ) -> Option<(u32, u32, u32)> {
        let (x0, y0, w, sw) = (self.x0, self.y0, self.out_w, self.w);
        let n = (self.out_h as usize).min(rows.len());
        if back.len() < (sw * self.h) as usize || (y0 + n as u32) > self.h || x0 + w > sw {
            return None;
        }
        let hash = |back: &[u32], y: u32| {
            let at = (y * sw + x0) as usize;
            back[at..at + w as usize]
                .iter()
                .fold(0x811C_9DC5u32, |h, &p| (h ^ p).wrapping_mul(0x0100_0193))
        };
        for (i, r) in rows[..n].iter_mut().enumerate() {
            *r = hash(back, y0 + i as u32);
        }
        self.force = true;
        let _ = self.present(back, v, v9);
        let mut out: Option<(u32, u32, u32)> = None;
        for (i, &r) in rows[..n].iter().enumerate() {
            let y = y0 + i as u32;
            if hash(back, y) != r {
                out = Some(out.map_or((1, y, y), |(c, a, _)| (c + 1, a, y)));
            }
        }
        out
    }

    /// MSX 그림 칸 (x0, y0, 폭, 높이)
    pub fn picture(&self) -> (u32, u32, u32, u32) {
        (self.x0, self.y0, self.out_w, self.out_h)
    }

    /// 한 프레임 그리기 (일꾼 없이). 9.0.23 `present_impl`: 화면 소스 "자동" — Gfx9000 이 있고 화면을 내보내면 V9990, 아니면 VDP.
    pub fn present(&mut self, back: &mut [u32], v: &Vdp<'_>, v9: Option<&V9990<'_>>) -> Dirty {
        self.present_with(back, v, v9, &Serial)
    }

    /// 한 프레임 그리기 — 줄 그리기를 `par` 의 일꾼 코어와 나눈다 (결과는 혼자 그릴 때와 같음)
    pub fn present_with<P: Par>(
        &mut self,
        back: &mut [u32],
        v: &Vdp<'_>,
        v9: Option<&V9990<'_>>,
        par: &P,
    ) -> Dirty {
        let mut d = Dirty::default();
        crate::damage::touched(back); // 뒤 버퍼의 창 위에 덮어 그림
        if back.len() < (self.w * self.h) as usize {
            return d;
        }
        // MSX(또는 V9990)를 그리면 뒤 버퍼의 영상 자리가 덮이므로, 자체 화면은 다음에 같은 장이어도 다시 올려야 함 (창·메뉴를 연 뒤 일시정지 중일 때)
        self.cart_seq = None;
        if self.cart_on {
            self.set_cart(false);
        }
        // 9.0.23 5.2.19 화면 출력 층 (`present_impl` + `msx_vsrc_pick`): 화면 소스 자동이면 V9990 이 화면을 내보낼 때 V9990, 아니면 MSX(VDP).
        // V9990 을 고르면 꽂혀 있는 동안 늘 V9990 (표시가 꺼져 있으면 검은 화면). 겹치기·나란히는 Gfx9000 이 꽂혀 있을 때만 (아니면 MSX)
        // Video9000 이 꽂혀 있으면 "자동" 은 6Fh 를 따름: MSX 만 · V9990 만 · 겹치기 (V9990 이 바깥 영상을 받게 했을 때만, 아니면 V9990 만)
        let pref = self.fx.v.vsrc;
        let v9k = v9.filter(|_| pref == 0).and_then(|x| x.video9000());
        let comp = if pref >= 3 && v9.is_some() {
            pref - 2
        } else if v9k == Some((true, true)) && v9.is_some_and(|x| x.superimposing()) {
            3
        } else {
            0
        };
        let v9_sel = comp == 0
            && match pref {
                1 => false,
                2 => v9.is_some(),
                _ => v9k.map_or_else(|| v9.is_some_and(|x| x.visible()), |(_, show)| show),
            };
        if v9_sel != self.v9_on || comp != self.vcomp {
            self.v9_on = v9_sel;
            self.vcomp = comp;
            let dl = self.disp_lines;
            self.layout(dl);
            self.force = true;
            self.margin_bd = -1;
            self.v9_over = false;
        }
        if comp == 1 {
            // 겹치기: 매 프레임 MSX 와 여백을 새로 그린 위에 섞음 (쌓여 진해지지 않게)
            self.force = true;
            self.margin_bd = -1;
        }
        if v9_sel {
            if v.palette != self.pal_src || self.pal_force {
                self.set_palette(v);
                self.pal_force = false;
                self.force = true;
            }
            if self.margin_bd != 1 {
                self.draw_margins(back, v, 1);
                d.full = true;
            }
            match v9.filter(|x| x.visible()) {
                Some(v9) => self.present_v9(back, v9, &mut d, 0),
                None => {
                    // 고른 소스가 화면을 내보내지 않음 (V9990 표시 꺼짐) → 검은 화면
                    if self.force {
                        self.fill(back, self.x0, self.y0, self.out_w, self.out_h, 1);
                        d.add_rows(self.y0, self.y0 + self.out_h);
                        self.force = false;
                    }
                }
            }
            return d;
        }
        // 프레임 안에서 팔레트가 바뀜 → 줄마다 팔레트 묶음 (9.0.23 4.0.29 plmode)
        let emu_on = self.fx.v.emu_on() && self.emu_mem.is_some();
        let plany = v.pal_nsnap > 1;
        let plmode = !emu_on && plany;
        if plany {
            for k in 0..v.pal_nsnap {
                for i in 0..16 {
                    self.snap32[k][i] = self.px(v.pal_snap[k][i]);
                }
            }
            self.force = true;
        } else if self.plmode_prev {
            self.force = true;
        }
        self.plmode_prev = plmode;
        // R#18 화면 위치 (니블 ^ 7 − 7: 가로 −7~+8 점, 세로 −7~+8 줄) — 세로는 첫 줄 값
        let adj_on = v.v9938;
        let adj_v = if adj_on {
            (i32::from(v.line_adj[0] >> 4) ^ 7) - 7
        } else {
            0
        };
        // V9968 확장 팔레트: 켜고 끔·256 색이 바뀌면 SCREEN 8 색표(`g7_32`)를 다시 (9.0.23 `recompute_palette`)
        let epal_changed =
            v.epal() != self.epal_prev || (self.epal_prev && v.pal256 != self.pal256_src);
        if v.palette != self.pal_src || epal_changed || self.pal_force {
            self.set_palette(v);
            self.pal_force = false;
            self.force = true;
            self.margin_bd = -1;
        }
        let disp = if v.lines == 212 { 212 } else { 192 };
        if disp != self.disp_lines {
            self.layout(disp);
            self.force = true;
            self.margin_bd = -1;
        }
        let bd = v.backdrop();
        let dl = self.disp_lines as usize;
        if self.shadow_bd[..dl] != v.line_bd[..dl] {
            self.shadow_bd[..dl].copy_from_slice(&v.line_bd[..dl]);
            self.margin_bd = -1;
        }
        if i16::from(bd) != self.margin_bd {
            self.draw_margins(back, v, bd);
            d.full = true;
        }
        // Video9000 겹치기: V9990 그림이 바뀌었으면 MSX 를 모두 다시 그린 위에 얹고, 그대로면 MSX 가 새로 그린 줄에만 다시 얹음
        let over = v9.filter(|x| comp == 3 && x.visible());
        let over_changed = match over {
            Some(x) => !self.v9_over || !self.v9_same(x),
            None => comp == 3 && self.v9_over,
        };
        if over_changed {
            self.force = true;
            self.draw_margins(back, v, bd);
            d.full = true;
        }
        let forced = self.force;
        self.draw_lines(
            back, v, par, &mut d, emu_on, plmode, plany, adj_on, adj_v, bd,
        );
        if comp == 3 {
            if let Some(v9) = over {
                if forced || d.full {
                    self.present_v9_over(back, v9, &mut d, 0, self.h);
                } else if d.any() {
                    let (y0, y1) = (d.y0, d.y1);
                    self.present_v9_over(back, v9, &mut d, y0, y1);
                }
                if over_changed {
                    self.keep_v9(v9);
                }
            }
            self.v9_over = over.is_some();
        } else if comp != 0
            && let Some(v9) = v9
        {
            // 겹치기·나란히 — MSX 를 그린 뒤 V9990 을 얹음
            if v9.visible() {
                self.present_v9(back, v9, &mut d, comp);
            } else if comp == 2 && forced {
                self.fill(back, self.v9x, self.v9y, self.v9w, self.v9h, 1);
                d.add_rows(self.v9y, self.v9y + self.v9h);
            }
        }
        self.force = false;
        d
    }

    /// 이번 프레임에 화면으로 보낼 사각형 `(x0, y0, x1, y1)` — 그림 칸 폭, 나란히면 V9990 칸까지 (없으면 `None`)
    pub fn dirty_rect(&self, d: &Dirty) -> Option<(u32, u32, u32, u32)> {
        if d.full {
            return Some((0, 0, self.w, self.h));
        }
        if !d.any() {
            return None;
        }
        let x1 = if self.vcomp == 2 && !self.cart_on {
            (self.v9x + self.v9w).max(self.x0 + self.out_w)
        } else {
            self.x0 + self.out_w
        };
        Some((self.x0, d.y0, x1.min(self.w), d.y1))
    }

    /// 그림 칸의 줄 그리기 (조각으로 나눔)
    #[allow(clippy::too_many_arguments)]
    fn draw_lines<P: Par>(
        &mut self,
        back: &mut [u32],
        v: &Vdp<'_>,
        par: &P,
        d: &mut Dirty,
        emu_on: bool,
        plmode: bool,
        plany: bool,
        adj_on: bool,
        adj_v: i32,
        bd: u8,
    ) {
        let dl = self.disp_lines as usize;
        let (w, h, voff) = (self.w as usize, self.h, self.voff as usize);
        let Self {
            shadow,
            shadow_odd,
            shadow_ov,
            shadow_direct,
            shadow_eo,
            row_y,
            xw,
            pal32,
            g7_32,
            snap32,
            fx,
            emu,
            emu_mem,
            ..
        } = self;
        let ctx = Ctx {
            v,
            w: self.w,
            h,
            x0: self.x0,
            out_w: self.out_w,
            voff: self.voff,
            dl,
            row_y,
            xw,
            force: self.force,
            plmode,
            plany,
            adj_on,
            adj_v,
            bd,
            pal32,
            g7_32,
            snap32,
            fx,
            bgr: self.bgr,
            scan: fx.v.scanlines,
            emu_on,
        };
        // 에뮬레이션 그림은 혼자 (9.0.23 `nch = par_run && !emu_on ? 6 : 1`)
        let nch = if emu_on || par.lanes() < 2 {
            1
        } else {
            PRES_NCHUNK
        };
        let per = dl.div_ceil(nch);
        let top = (ctx.row_y[voff] as usize * w).min(back.len());
        let (_, mut rest_back) = back.split_at_mut(top);
        let (mut r_sh, mut r_odd, mut r_ov, mut r_dir, mut r_eo) = (
            &mut shadow[..dl],
            &mut shadow_odd[..dl],
            &mut shadow_ov[..dl],
            &mut shadow_direct[..dl],
            &mut shadow_eo[..dl],
        );
        let (mut r_emu, mut r_chg): (&mut [u32], &mut [u8]) = match emu_mem.as_deref_mut() {
            Some(m) if emu_on => (&mut m[..VDP_H * VDP_W], &mut emu.chg[..dl]),
            _ => (&mut [], &mut []),
        };
        let mut chunks: [Option<Chunk<'_>>; PRES_NCHUNK] = [const { None }; PRES_NCHUNK];
        let mut nchunks = 0;
        for (i, slot) in chunks.iter_mut().enumerate().take(nch) {
            let (y0, y1) = ((i * per).min(dl), ((i + 1) * per).min(dl));
            if y1 <= y0 {
                break;
            }
            let n = y1 - y0;
            let a = ctx.row_y[voff + y0] as usize * w;
            let b = (ctx.row_y[voff + y1] as usize * w)
                .min(a + rest_back.len())
                .max(a);
            let (cb, rb) = core::mem::take(&mut rest_back).split_at_mut(b - a);
            rest_back = rb;
            let (sh, rs) = core::mem::take(&mut r_sh).split_at_mut(n);
            r_sh = rs;
            let (so, rs) = core::mem::take(&mut r_odd).split_at_mut(n);
            r_odd = rs;
            let (sv, rs) = core::mem::take(&mut r_ov).split_at_mut(n);
            r_ov = rs;
            let (sd, rs) = core::mem::take(&mut r_dir).split_at_mut(n);
            r_dir = rs;
            let (se, rs) = core::mem::take(&mut r_eo).split_at_mut(n);
            r_eo = rs;
            let (er, ec);
            if emu_on {
                let (a_, b_) = core::mem::take(&mut r_emu).split_at_mut(n * VDP_W);
                r_emu = b_;
                er = a_;
                let (a_, b_) = core::mem::take(&mut r_chg).split_at_mut(n);
                r_chg = b_;
                ec = a_;
            } else {
                (er, ec) = (&mut [][..], &mut [][..]);
            }
            *slot = Some(Chunk {
                y0,
                y1,
                back: cb,
                base: a,
                shadow: sh,
                shadow_odd: so,
                shadow_ov: sv,
                shadow_direct: sd,
                shadow_eo: se,
                emu_rgb: er,
                emu_chg: ec,
                dirty: Dirty::default(),
            });
            nchunks += 1;
        }
        par.each(&mut chunks[..nchunks], &|_, c: &mut Option<Chunk<'_>>| {
            if let Some(ch) = c.as_mut() {
                run_chunk(&ctx, ch);
            }
        });
        for c in chunks.iter().flatten() {
            d.add_rows(c.dirty.y0, c.dirty.y1);
        }

        if emu_on && let Some(m) = emu_mem.as_deref_mut() {
            let mut g = Geom {
                back,
                w: self.w,
                x0: self.x0,
                out_w: self.out_w,
                row_y: &row_y[..],
                voff: self.voff,
                disp_lines: self.disp_lines,
            };
            let mut dd = Dirty::default();
            emu.render(&fx.v, Pix { bgr: self.bgr }, m, &mut g, par, |ry, rh| {
                dd.add_rows(ry, ry + rh)
            });
            d.add_rows(dd.y0, dd.y1);
        }
    }

    /// V9990 출력 버퍼 한 줄을 화면 점으로 (9.0.23: VDP 와 같은 모니터 종류·화면 조절을 V9990 에도)
    fn v9_row_px(&self, src: &[u8], out: &mut [u32; v9990::FBW]) {
        let pixels = src.as_chunks::<4>().0;
        if self.fx.tint_on() {
            for (o, p) in out.iter_mut().zip(pixels) {
                let t = self.fx.tint([p[2], p[1], p[0]]);
                *o = (u32::from(t[0]) << 16) | (u32::from(t[1]) << 8) | u32::from(t[2]);
            }
        } else {
            for (o, p) in out.iter_mut().zip(pixels) {
                *o = u32::from_le_bytes(*p);
            }
        }
        if !self.bgr {
            for o in out.iter_mut() {
                let c = *o;
                *o = ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
            }
        }
    }

    /// 지난번에 보인 V9990 그림과 같은가 (그림자가 없으면 늘 다름)
    fn v9_same(&self, v: &V9990<'_>) -> bool {
        let n = (v.rows.max(0) as usize).min(v9990::FBH) * v9990::FBW * 4;
        self.v9_sh.as_deref().is_some_and(|sh| sh[..n] == v.fb[..n])
    }

    fn keep_v9(&mut self, v: &V9990<'_>) {
        let n = (v.rows.max(0) as usize).min(v9990::FBH) * v9990::FBW * 4;
        if let Some(sh) = self.v9_sh.as_deref_mut() {
            sh[..n].copy_from_slice(&v.fb[..n]);
        }
    }

    /// Video9000 겹치기: 화면 줄 `from`..`to` 에서 V9990 의 투명 아닌 점을 MSX 그림 위에 덮음 (투명 점은 건드리지 않음)
    fn present_v9_over(&mut self, back: &mut [u32], v: &V9990<'_>, d: &mut Dirty, from: u32, to: u32) {
        let rows = (v.rows.max(0) as usize).min(v9990::FBH);
        let (vx0, vy0) = (self.x0 as usize, self.y0 as usize);
        let (vw, vh) = (self.out_w as usize, self.out_h as usize);
        if vw > 4096 || vh == 0 || vx0 + vw > self.w as usize || vy0 + vh > self.h as usize {
            return;
        }
        let (from, to) = ((from as usize).max(vy0), (to as usize).min(vy0 + vh));
        if from >= to {
            return;
        }
        let mut src_px = [0u32; v9990::FBW];
        let mut xs = [0u16; 4096];
        for (x, o) in xs[..vw].iter_mut().enumerate() {
            *o = (x * v9990::FBW / vw) as u16;
        }
        let mut last_sy = usize::MAX;
        for ry in from..to {
            let sy = (ry - vy0) * rows / vh;
            if sy != last_sy {
                let src = v.fb_row(sy);
                self.v9_row_px(src, &mut src_px);
                for (o, p) in src_px.iter_mut().zip(src.as_chunks::<4>().0) {
                    if p[3] != 0 {
                        *o = v9990::KEY32;
                    }
                }
                last_sy = sy;
            }
            let dst = ry * self.w as usize + vx0;
            for (o, &sx) in back[dst..dst + vw].iter_mut().zip(&xs[..vw]) {
                let c = src_px[usize::from(sx)];
                if c != v9990::KEY32 {
                    *o = c;
                }
            }
        }
        d.add_rows(from as u32, to as u32);
    }

    /// 카트리지 자체 화면을 켜거나 끈다. 바뀌면 배치(위아래 여백 없음)를 다시 잡고 다음 그리기에서 여백까지 전부 다시 그린다 (끌 때는 MSX 화면이 통째로 다시 나옴)
    pub fn set_cart(&mut self, on: bool) {
        if self.cart_on != on {
            self.cart_on = on;
            let dl = self.disp_lines;
            self.layout(dl);
            self.force = true;
            self.margin_bd = -1;
            self.cart_seq = None;
            self.v9_over = false;
        }
    }

    /// 카트리지 자체 화면을 그림 칸(`out_w`×`out_h`, 위아래 여백 없음)에 늘려 올린다. MSX 는 그리지 않는다(`v` 는 여백 칠하기용). 새 장(`seq` 가 바뀜)이 아니고 다시 칠할 것도 없으면 아무것도 안 한다.
    /// 줄 띠를 `par` 의 일꾼 코어와 나눈다 (결과는 혼자 할 때와 같음). 화면 조절·모니터 종류(`tint`)는 V9990 길과 같이 적용
    pub fn present_cart<P: Par>(&mut self, back: &mut [u32], v: &Vdp<'_>, cart: &CartView<'_>, par: &P) -> Dirty {
        let mut d = Dirty::default();
        crate::damage::touched(back); // 뒤 버퍼의 창 위에 덮어 그림
        if back.len() < (self.w * self.h) as usize {
            return d;
        }
        self.set_cart(true);
        self.set_black_border(true); // 영상 바깥 띠는 검정 (설계 §9 ⑥)
        if self.margin_bd != 1 {
            self.draw_margins(back, v, 1);
            d.full = true;
        }
        let (sw, sh) = (cart.w as usize, cart.h as usize);
        let (vx0, vy0) = (self.x0 as usize, self.y0 as usize);
        let (vw, vh) = (self.out_w as usize, self.out_h as usize);
        let ok = (1..=1280).contains(&sw)
            && sh >= 1
            && cart.pix.len() >= sw * sh
            && (1..=4096).contains(&vw)
            && vh >= 1
            && vx0 + vw <= self.w as usize
            && vy0 + vh <= self.h as usize;
        if !ok {
            if self.force {
                self.fill(back, self.x0, self.y0, self.out_w, self.out_h, 1);
                d.add_rows(self.y0, self.y0 + self.out_h);
                self.force = false;
            }
            return d;
        }
        if !self.force && !d.full && self.cart_seq == Some(cart.seq) {
            return d; // 새 장이 아님: 손대지 않음
        }
        let mut xs = [0u16; 4096];
        for (x, o) in xs[..vw].iter_mut().enumerate() {
            *o = (x * sw / vw) as u16;
        }
        let xs = &xs[..vw];
        let (tint_on, bgr, fx) = (self.fx.tint_on(), self.bgr, &self.fx);
        let pix = &cart.pix[..sw * sh];
        // 줄 띠: 일꾼 수만큼 (최대 4), 각 띠가 서로 다른 뒷버퍼 줄만 만짐
        let stride = self.w as usize;
        let nb = par.lanes().clamp(1, 4).min(vh);
        let per = vh.div_ceil(nb);
        struct Band<'a> {
            y_first: usize,
            rows: &'a mut [u32],
        }
        let region = &mut back[vy0 * stride..(vy0 + vh) * stride];
        let mut bands: [Option<Band<'_>>; 4] = [None, None, None, None];
        for (i, ch) in region.chunks_mut(per * stride).enumerate().take(4) {
            bands[i] = Some(Band { y_first: i * per, rows: ch });
        }
        let mut list: [&mut Option<Band<'_>>; 4] = {
            let [a, b, c, e] = &mut bands;
            [a, b, c, e]
        };
        let items: &mut [&mut Option<Band<'_>>] = &mut list[..nb];
        par.each(items, &|_, slot| {
            let Some(b) = slot.as_mut() else { return };
            let mut tmp = [0u32; 1280];
            let nrows = b.rows.len() / stride;
            let mut prev_sy = usize::MAX;
            let mut prev_row = 0usize;
            for r in 0..nrows {
                let y = b.y_first + r;
                let sy = (y * sh / vh).min(sh - 1);
                let dst = r * stride + vx0;
                if r > 0 && sy == prev_sy {
                    b.rows.copy_within(prev_row..prev_row + vw, dst);
                    continue;
                }
                let src = &pix[sy * sw..sy * sw + sw];
                for (o, &c) in tmp[..sw].iter_mut().zip(src) {
                    let mut c = c & 0x00FF_FFFF;
                    if tint_on {
                        let t = fx.tint([(c >> 16) as u8, (c >> 8) as u8, c as u8]);
                        c = (u32::from(t[0]) << 16) | (u32::from(t[1]) << 8) | u32::from(t[2]);
                    }
                    *o = if bgr { c } else { ((c & 0xFF) << 16) | (c & 0xFF00) | (c >> 16) };
                }
                for (o, &sx) in b.rows[dst..dst + vw].iter_mut().zip(xs) {
                    *o = tmp[usize::from(sx)];
                }
                prev_sy = sy;
                prev_row = dst;
            }
        });
        d.add_rows(vy0 as u32, (vy0 + vh) as u32);
        self.cart_seq = Some(cart.seq);
        self.force = false;
        d
    }

    /// 9.0.23 `present_v9990_draw(mode)`: 출력 버퍼(640 × rows)를 그림 칸에 늘려 그림.
    /// `mode` 0 = V9990 만 (그림 칸 out_w × out_h, 줄이 바뀐 곳만), 1 = 겹치기 (방금 그린 MSX 와 반반, 매 줄), 2 = 나란히 (오른쪽 칸 v9w × v9h, 매 줄)
    fn present_v9(&mut self, back: &mut [u32], v: &V9990<'_>, d: &mut Dirty, mode: u8) {
        let rows = (v.rows.max(0) as usize).min(v9990::FBH);
        let side = mode == 2;
        let (vx0, vy0) = if side {
            (self.v9x as usize, self.v9y as usize)
        } else {
            (self.x0 as usize, self.y0 as usize)
        };
        let (vw, vh) = if side {
            (self.v9w as usize, self.v9h as usize)
        } else {
            (self.out_w as usize, self.out_h as usize)
        };
        if vw > 4096 || vh == 0 || vx0 + vw > self.w as usize || vy0 + vh > self.h as usize {
            return;
        }
        let rb = v9990::FBW * 4;
        // 원본 줄(640 점)은 한 번만 화면 픽셀로 바꾸고, 가로 늘이기는 미리 만든 표로 (점마다 나눗셈·색 변환을 되풀이하지 않음)
        let mut src_px = [0u32; v9990::FBW];
        let mut xs = [0u16; 4096];
        for (x, o) in xs[..vw].iter_mut().enumerate() {
            *o = (x * v9990::FBW / vw) as u16;
        }
        let xs = &xs[..vw];
        let mut last_sy = usize::MAX;
        // 같은 원본 줄이 화면 여러 줄로 늘어나므로 지난 프레임과의 비교는 원본 줄마다 한 번
        let mut cmp = (usize::MAX, false);
        let mut first = 0usize;
        for y in 0..vh {
            let ry = vy0 + y;
            let sy = y * rows / vh;
            let src = v.fb_row(sy);
            // 겹치기·나란히는 MSX 쪽 그리기가 여백·바탕을 다시 칠할 수 있어 줄 건너뛰기 없이 매번 그림
            if mode == 0 && !self.force {
                if cmp.0 != sy {
                    let same = self
                        .v9_sh
                        .as_deref()
                        .is_some_and(|sh| sh[sy * rb..(sy + 1) * rb] == *src);
                    cmp = (sy, same);
                }
                if cmp.1 {
                    last_sy = usize::MAX;
                    continue;
                }
            }
            let dst = ry * self.w as usize + vx0;
            let new_row = sy != last_sy;
            if new_row {
                self.v9_row_px(src, &mut src_px);
                last_sy = sy;
            }
            if mode == 1 {
                // 겹치기: 방금 그린 MSX 화면과 반반 (고정 50 %)
                for (o, &sx) in back[dst..dst + vw].iter_mut().zip(xs) {
                    *o = ((src_px[usize::from(sx)] >> 1) & 0x7F7F_7F7F) + ((*o >> 1) & 0x7F7F_7F7F);
                }
            } else if new_row {
                for (o, &sx) in back[dst..dst + vw].iter_mut().zip(xs) {
                    *o = src_px[usize::from(sx)];
                }
                first = dst;
            } else {
                back.copy_within(first..first + vw, dst);
            }
            d.add_rows(ry as u32, ry as u32 + 1);
        }
        if let Some(sh) = self.v9_sh.as_deref_mut() {
            sh[..rows * rb].copy_from_slice(&v.fb[..rows * rb]);
        }
        if mode == 0 {
            self.force = false; // 겹치기·나란히: 뒷일은 MSX 쪽 그리기 끝에서
        }
    }
}


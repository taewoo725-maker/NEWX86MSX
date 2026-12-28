// made in Kim.T.W. 수정일 : 2026-12-27
//! 부팅 타이틀 그림: 불 꺼진 방에서 옛 모니터가 켜지고(흰 줄 → 펼쳐짐 → 무지개 글자), 준비가 끝나면 방이 환해진 뒤
//! 모니터 속으로 들어가며 MSX 로 넘어간다 (마스터님 2026-12-27 "안 3 의 모니터 안에서 안 4 처럼").
//!
//! 여기는 그림 계산만 한다 — 화면 장치·시계·메모리는 부르는 쪽(`titleboot`)이 맡는다. 모습은 지난 시간만으로 정해지므로
//! ([`look_at`]) 부팅 일이 길게 막아 그리는 때가 듬성듬성해도 건너뛸 뿐 어긋나지 않는다.
//! 방 그림은 `docs/시스템보기_3D시안/방3D_실물.html` 의 `titleShot()` 으로 구운 한 장(RGBA, A = 모니터 화면 자리)이다.

use crate::font::SMALL;
use crate::overlay::Canvas;
use crate::pngdec::Png;

/// 구운 방 그림 (1920×1080 RGBA PNG, 모니터는 꺼진 채, A = 모니터 화면이 보이는 자리)
pub static ROOM_PNG: &[u8] = include_bytes!("../assets/title/room.png");
/// 방 그림의 크기 — 풀 때 쓰는 자리의 크기를 정한다
pub const PIC_W: u32 = 1920;
pub const PIC_H: u32 = 1080;
/// PNG 를 풀 때의 줄 자료 자리 (높이 × (폭 × 4 + 1))
pub const RAW_BYTES: usize = (PIC_H * (PIC_W * 4 + 1)) as usize;

/// 모니터가 켜지는 시간 (흰 줄 → 위아래로 펼쳐짐)
pub const ON_MS: u32 = 650;
/// 준비가 끝난 뒤 방이 환해지는 시간
pub const LIT_MS: u32 = 400;
/// 다 환해진 뒤 머무는 시간
pub const HOLD_MS: u32 = 300;
/// 타이틀이 적어도 보이는 시간 (마스터님: 1.5초 뒤 MSX)
pub const MIN_MS: u32 = 1500;
/// 모니터 속으로 들어가는 시간
pub const ZOOM_MS: u32 = 400;
/// 바닥 격자의 가로줄 하나가 다음 줄 자리까지 흘러오는 시간
pub const FLOW_MS: u32 = 900;
/// 방 밝기 단계 수 (0 = 불 꺼짐, `LEVELS` = 환함)
pub const LEVELS: u32 = 64;
/// 준비하는 동안 오를 수 있는 가장 밝은 단계 — 그 뒤는 준비가 끝나야 오른다
const PRE_MAX: u32 = 26;
/// 준비 단계가 이만큼 지나면 `PRE_MAX` 에 닿는다 (부팅 단계 수의 어림)
const PRE_STAGES: u32 = 40;
/// 켜짐 구간의 경계 (0~256 가운데): 이 앞은 흰 줄, 이 뒤는 펼쳐짐
const PA: u32 = 70;
/// 펼쳐짐이 끝나는 곳
const PB: u32 = 220;

/// 화면 위의 네모
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// 한 순간의 모습
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Look {
    /// 방 밝기 0~[`LEVELS`]
    pub level: u32,
    /// 모니터 켜짐 0~256
    pub power: u32,
    /// 모니터 속으로 들어감 0~256 (256 = 다 들어가 검은 화면)
    pub zoom: u32,
    /// 바닥 격자가 흘러오는 자리 0~255 (한 바퀴 = [`FLOW_MS`]) — 준비하는 동안에도 화면이 살아 있게
    pub flow: u32,
}

/// 0~256 을 부드럽게 (처음과 끝이 느린 곡선)
fn smooth(k: u32) -> u32 {
    let k = k.min(256);
    k * k * (768 - 2 * k) / 65536
}

/// 켠 지 `ms` 밀리초, 지나간 준비 단계 `stages` 개, 준비가 끝난 때 `ready`(아직이면 `None`)일 때의 모습.
pub fn look_at(ms: u32, stages: u32, ready: Option<u32>) -> Look {
    let power = ms.min(ON_MS) * 256 / ON_MS;
    let pre = stages.min(PRE_STAGES) * PRE_MAX / PRE_STAGES * power / 256;
    let (mut level, mut zoom) = (pre, 0);
    if let Some(r) = ready {
        let lit0 = r.max(ON_MS);
        let k = ms.saturating_sub(lit0).min(LIT_MS) * 256 / LIT_MS;
        level = pre + (LEVELS - pre) * smooth(k) / 256;
        zoom = ms.saturating_sub(zoom_start(r)).min(ZOOM_MS) * 256 / ZOOM_MS;
    }
    Look { level, power, zoom, flow: ms % FLOW_MS * 256 / FLOW_MS }
}

/// 준비가 `ready` 에 끝났을 때 모니터 속으로 들어가기 시작하는 때
fn zoom_start(ready: u32) -> u32 {
    (ready.max(ON_MS).saturating_add(LIT_MS + HOLD_MS)).max(MIN_MS)
}

/// 준비가 `ready` 에 끝났을 때 방이 다 환해지는 때
pub fn lit_ms(ready: u32) -> u32 {
    ready.max(ON_MS).saturating_add(LIT_MS)
}

/// 준비가 `ready` 에 끝났을 때 타이틀이 끝나는 때 (이때부터 MSX)
pub fn end_ms(ready: u32) -> u32 {
    zoom_start(ready).saturating_add(ZOOM_MS)
}

/// 무지개 글자 "X86MSX" 의 점 모양 (7×7)
const GLYPHS: [[u8; 7]; 5] = [
    [0b1100011, 0b1100011, 0b0110110, 0b0011100, 0b0110110, 0b1100011, 0b1100011], // X
    [0b0111110, 0b1100011, 0b1100011, 0b0111110, 0b1100011, 0b1100011, 0b0111110], // 8
    [0b0111110, 0b1100000, 0b1100000, 0b1111110, 0b1100011, 0b1100011, 0b0111110], // 6
    [0b1100011, 0b1110111, 0b1111111, 0b1101011, 0b1100011, 0b1100011, 0b1100011], // M
    [0b0111111, 0b1100000, 0b1100000, 0b0111110, 0b0000011, 0b0000011, 0b1111110], // S
];
/// "X86MSX" 의 글자 순서 ([`GLYPHS`] 번호)
const WORD: [usize; 6] = [0, 1, 2, 3, 4, 0];
/// 줄마다의 무지개 색 (위에서 아래로)
const RAINBOW: [u32; 7] = [0xFF4D6D, 0xFF7A45, 0xFFB02E, 0xFFE14D, 0x7EE36B, 0x2FD0C8, 0x4AA3FF];
/// 켜진 화면의 바탕, 꺼진 화면, 바닥 격자, 기종 이름의 색
const CRT_BG: u32 = 0x05050C;
const CRT_OFF: u32 = 0x030306;
const GRID: u32 = 0x3A2A72;
const NAME_FG: u32 = 0xE9E6FF;
/// 불 꺼진 방에 도는 푸른 기운, 모니터 빛의 색
const TINT: [u32; 3] = [8, 16, 48];
const GLOW: [u32; 3] = [30, 27, 86];
/// 번짐 계산의 한 줄 자리 — 화면 자리가 이보다 크면 번짐 없이 그린다
const LINE: usize = 2048;

/// 타이틀이 빌려 쓰는 자리 (부르는 쪽이 잡아 준다). 화면이 `w`×`h` 일 때:
/// `base` 는 `w*h` 이상, `crt`·`cur` 는 모니터 화면 자리 넓이 이상(`w*h/4` 면 넉넉), `gxy` 는 `w+h` 이상.
pub struct Mem<'a> {
    pub base: &'a mut [u32],
    pub crt: &'a mut [u32],
    pub cur: &'a mut [u32],
    pub gxy: &'a mut [u8],
}

/// 부팅 타이틀 한 벌. 자리는 모두 부르는 쪽 것을 빌린다.
pub struct Title<'a> {
    /// 화면 크기에 맞춘 방 그림 (0xAARRGGBB, A = 모니터 화면 자리)
    base: &'a mut [u32],
    /// 다 켜진 모니터 화면 (화면 자리 크기)
    crt: &'a mut [u32],
    /// 지금 모니터 화면 (켜지는 도중의 모습)
    cur: &'a mut [u32],
    /// 모니터 빛이 퍼지는 정도: 앞 `w` 개는 가로, 뒤 `h` 개는 세로
    gxy: &'a mut [u8],
    w: u32,
    h: u32,
    bgr: bool,
    scr: Rect,
    /// 문제 줄 (없으면 길이 0)
    msg: [u8; 96],
    msg_len: usize,
    /// 모니터 화면·문제 줄이 바뀐 횟수
    rev: u32,
    /// 마지막에 그린 모습 (`None` = 아직 안 그림 → 다 그림)
    last: Option<(Look, u32, u32)>,
}

impl<'a> Title<'a> {
    /// 화면 `w`×`h` 에 맞춰 준비한다. 그림이 8비트 RGBA 가 아니거나 자리([`Mem`])가 모자라면 `None`.
    pub fn new(png: &Png<'_>, mem: Mem<'a>, w: u32, h: u32, bgr: bool) -> Option<Self> {
        let Mem { base, crt, cur, gxy } = mem;
        let n = (w as usize).checked_mul(h as usize)?;
        if w < 64 || h < 64 || w > 16384 || h > 16384 || base.len() < n || gxy.len() < (w + h) as usize {
            return None;
        }
        let scr = build_base(png, &mut base[..n], w, h)?;
        let sn = (scr.w * scr.h) as usize;
        if scr.w < 16 || scr.h < 16 || crt.len() < sn || cur.len() < sn {
            return None;
        }
        let mut t = Title {
            base,
            crt,
            cur,
            gxy,
            w,
            h,
            bgr,
            scr,
            msg: [0; 96],
            msg_len: 0,
            rev: 0,
            last: None,
        };
        t.build_glow();
        t.build_content("");
        Some(t)
    }

    /// 모니터 화면 자리
    pub fn screen(&self) -> Rect {
        self.scr
    }

    /// 화면 크기
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// 기종 이름을 정한다 — 무지개 글자 아래에 적힌다.
    pub fn set_name(&mut self, name: &str) {
        self.build_content(name);
        self.rev += 1;
    }

    /// 문제 줄을 정한다 (롬 없음 같은 것) — 화면 아래 띠에 적힌다. 빈 글이면 지운다.
    pub fn set_problem(&mut self, s: &str) {
        let s = crate::overlay::fit(&SMALL, s, u32::MAX);
        let n = s.len().min(self.msg.len());
        let n = (0..=n).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
        self.msg[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.msg_len = n;
        self.rev += 1;
        self.last = None;
    }

    /// 다음에 다 다시 그리게 한다 (다른 것이 화면을 덮은 뒤)
    pub fn invalidate(&mut self) {
        self.last = None;
    }

    /// `look` 의 모습을 `out`(화면 크기)에 그린다. 돌려줌 = 바뀐 네모(화면에 올릴 곳), 바뀐 것이 없으면 `None`.
    /// 방 밝기·빛·들어감이 그대로면 모니터 화면 자리만 다시 그린다.
    pub fn draw(&mut self, out: &mut [u32], look: Look) -> Option<Rect> {
        let n = (self.w * self.h) as usize;
        if out.len() < n {
            return None;
        }
        let glow = glow_amount(look);
        let full = Rect { x: 0, y: 0, w: self.w, h: self.h };
        let (area, crt_new) = match self.last {
            Some((l, g, r)) => {
                let crt_new = l.power != look.power || r != self.rev || (l.flow != look.flow && look.power >= PB);
                if l.level != look.level || l.zoom != look.zoom || g != glow {
                    (full, crt_new)
                } else if crt_new {
                    (self.scr, true)
                } else {
                    return None;
                }
            }
            None => (full, true),
        };
        if crt_new {
            self.render_crt(look.power, look.flow);
        }
        self.compose(&mut out[..n], area, look, glow);
        if area == full && look.zoom == 0 && self.msg_len != 0 {
            self.draw_problem(&mut out[..n]);
        }
        self.last = Some((look, glow, self.rev));
        Some(area)
    }

    /// 모니터 빛이 퍼지는 표: 화면 자리(아래로는 책상까지)에서 멀어질수록 약해진다.
    fn build_glow(&mut self) {
        let (w, h, s) = (self.w, self.h, self.scr);
        let fall = (w * 14 / 100).max(8);
        let m = s.w / 12;
        let ramp = |v: u32, lo: u32, hi: u32| -> u8 {
            let d = if v < lo { lo - v } else { v.saturating_sub(hi) };
            if d >= fall {
                0
            } else {
                (smooth((fall - d) * 256 / fall) * 255 / 256) as u8
            }
        };
        let (x0, x1) = (s.x.saturating_sub(m), s.x + s.w + m);
        let (y0, y1) = (s.y.saturating_sub(m), s.y + s.h + s.h * 3 / 4);
        for x in 0..w {
            self.gxy[x as usize] = ramp(x, x0, x1);
        }
        for y in 0..h {
            self.gxy[(w + y) as usize] = ramp(y, y0, y1);
        }
    }

    /// 다 켜진 모니터 화면을 만든다: 어두운 바탕 · 바닥 격자 · 빛나는 무지개 글자 · 기종 이름 · 주사선.
    fn build_content(&mut self, name: &str) {
        let (sw, sh) = (self.scr.w as usize, self.scr.h as usize);
        let n = sw * sh;
        let crt = &mut self.crt[..n];
        let cur = &mut self.cur[..n];
        crt.fill(CRT_BG);
        // 바닥 격자: 지평선 아래로 퍼지는 세로줄과 가까울수록 벌어지는 가로줄
        let hz = sh * 66 / 100;
        let cx = (sw / 2) as i32;
        let th = (sw / 320).max(1);
        for i in -14i32..=14 {
            let (xa, xb) = (cx + i * (sw as i32) * 4 / 100, cx + i * (sw as i32) * 225 / 1000);
            let at = |y: usize| xa + (xb - xa) * (y - hz) as i32 / (sh - hz).max(1) as i32;
            for y in hz..sh {
                let (a, b) = (at(y), at(y + 1));
                let (a, b) = (a.min(b), a.max(b) + th as i32);
                let (a, b) = (a.clamp(0, sw as i32) as usize, b.clamp(0, sw as i32) as usize);
                crt[y * sw + a..y * sw + b].fill(GRID);
            }
        }
        crt[hz * sw..(hz + th).min(sh) * sw].fill(GRID); // 지평선 (흘러오는 가로줄은 `render_crt` 가 그때그때 그린다)
        // 무지개 글자: 번진 빛을 먼저 깔고 그 위에 또렷한 점
        let px = (sw * 85 / 100 / 47).max(2);
        let (lx, ly) = ((sw - (47 * px).min(sw)) / 2, sh * 24 / 100);
        let pad = usize::from(px >= 4);
        let cells = |buf: &mut [u32], pad: usize| {
            for (k, &g) in WORD.iter().enumerate() {
                for (r, &bits) in GLYPHS[g].iter().enumerate() {
                    for i in 0..7 {
                        if bits >> (6 - i) & 1 == 0 {
                            continue;
                        }
                        let (x0, y0) = (lx + (k * 8 + i) * px, ly + r * px);
                        for yy in y0..(y0 + px - pad).min(sh) {
                            let x1 = (x0 + px - pad).min(sw);
                            if x0 < x1 {
                                buf[yy * sw + x0..yy * sw + x1].fill(RAINBOW[r]);
                            }
                        }
                    }
                }
            }
        };
        if sw <= LINE && sh <= LINE {
            cur.fill(0);
            cells(cur, 0);
            let r = px + px / 4;
            for _ in 0..2 {
                blur(cur, sw, sh, r);
            }
            for (c, &g) in crt.iter_mut().zip(cur.iter()) {
                *c = screen_blend(*c, g);
            }
        }
        cells(crt, pad);
        // 기종 이름
        if !name.is_empty() {
            let sc = (sw as u32 / 420).max(1);
            let s = crate::overlay::fit(&SMALL, name, sw as u32 / sc);
            let tw = SMALL.text_width(s) * sc;
            let mut c = Canvas { buf: crt, w: sw as u32, h: sh as u32, bgr: true };
            c.text_s(&SMALL, (sw as u32).saturating_sub(tw) / 2, sh as u32 * 50 / 100, s, NAME_FG, None, sc);
        }
        // 주사선
        let every = if sh < 240 { 2 } else { 3 };
        for y in (every - 1..sh).step_by(every) {
            for c in &mut crt[y * sw..y * sw + sw] {
                *c = (*c >> 1 & 0x7F7F7F) + (*c >> 3 & 0x1F1F1F);
            }
        }
    }

    /// 켜지는 정도 `power` 의 모니터 화면을 `cur` 에 만든다.
    fn render_crt(&mut self, power: u32, flow: u32) {
        let (sw, sh) = (self.scr.w as usize, self.scr.h as usize);
        let n = sw * sh;
        let (crt, cur) = (&self.crt[..n], &mut self.cur[..n]);
        if power >= PB {
            cur.copy_from_slice(crt);
            // 흘러오는 가로줄: 멀리서(지평선) 가까이로 — 깊이 z 의 줄은 지평선 아래 H/z 에 보인다
            let hz = sh * 66 / 100;
            let (hgt, th) = ((sh - hz) as u32, (sw / 320).max(1));
            let every = if sh < 240 { 2 } else { 3 };
            for i in 0..24u32 {
                let z = (i + 1) * 256 - flow.min(255);
                let y = hz + (hgt * 256 / z) as usize;
                for yy in y..(y + th).min(sh) {
                    let c = if yy % every == every - 1 { (GRID >> 1 & 0x7F7F7F) + (GRID >> 3 & 0x1F1F1F) } else { GRID };
                    cur[yy * sw..yy * sw + sw].fill(c);
                }
            }
            return;
        }
        cur.fill(CRT_OFF);
        let (cx, cy) = (sw / 2, sh / 2);
        if power < PA {
            // 가운데 흰 줄: 점에서 좌우로 뻗고 위아래로 살짝 번진다
            let half = (sw * 40 / 100) * power as usize / PA as usize + 2;
            let reach = (sh / 14).max(2);
            for d in 0..=reach {
                let v = 255 * (reach + 1 - d) * (reach + 1 - d) / ((reach + 1) * (reach + 1));
                let v = if d == 0 { 255 } else { v * 2 / 3 };
                for y in [cy.saturating_sub(d), (cy + d).min(sh - 1)] {
                    for x in cx.saturating_sub(half)..(cx + half).min(sw) {
                        let edge = (x + half - cx).min(cx + half - x);
                        let e = (v * (edge * 12).min(255) / 255) as u32;
                        cur[y * sw + x] = screen_blend(CRT_OFF, e << 16 | e << 8 | (e + e / 8).min(255));
                    }
                }
            }
        } else {
            // 위아래로 펼쳐진다: 처음에는 하얗게 넘치다가 제 색으로
            let e = smooth((power - PA) * 256 / (PB - PA)) as usize;
            let hh = (sh / 2 * e / 256).max(1);
            let over = 256 + (256 - e as u32) * 2;
            let add = ((256 - e as u32) * 40) >> 8;
            for y in cy.saturating_sub(hh)..(cy + hh).min(sh) {
                let src = (cy as isize + (y as isize - cy as isize) * (sh / 2) as isize / hh as isize)
                    .clamp(0, sh as isize - 1) as usize;
                for x in 0..sw {
                    let c = crt[src * sw + x];
                    let f = |s: u32| ((((c >> s & 255) * over) >> 8) + add).min(255);
                    cur[y * sw + x] = f(16) << 16 | f(8) << 8 | f(0);
                }
            }
        }
    }

    /// `area` 를 `look` 의 모습으로 `out` 에 그린다.
    fn compose(&mut self, out: &mut [u32], area: Rect, look: Look, glow: u32) {
        let (w, h, s) = (self.w, self.h, self.scr);
        // 들어감: 보이는 창이 화면 전체에서 모니터 화면 자리로 좁아지고, 끝에서 어두워진다
        let e = u64::from(look.zoom * look.zoom / 256);
        let tw = (s.h * w / h).clamp(1, w);
        let tx = (s.x + s.w / 2).saturating_sub(tw / 2).min(w - tw);
        let lerp = |a: u32, b: u32| ((u64::from(a) * (256 - e) + u64::from(b) * e) << 8) as i64;
        let (wx, wy, ww, wh) = (lerp(0, tx), lerp(0, s.y), lerp(w, tw), lerp(h, s.h));
        let (stepx, stepy) = (ww / i64::from(w), wh / i64::from(h));
        let fade = if look.zoom <= 150 { 256 } else { (256 - look.zoom) * 256 / 106 };
        // 방 밝기 표: 어두울수록 푸른 기운이 돈다
        let gain = 30 + 226 * look.level / LEVELS;
        let tint = 64 * (LEVELS - look.level) / LEVELS;
        let mut lut = [[0u8; 256]; 3];
        for (c, l) in lut.iter_mut().enumerate() {
            for (v, o) in l.iter_mut().enumerate() {
                let x = (((v as u32 * gain) >> 8) * (256 - tint) + TINT[c] * tint) >> 8;
                *o = ((x.min(255) * fade) >> 8) as u8;
            }
        }
        let gcol = GLOW.map(|g| (g * glow * fade) >> 16);
        let (gx, gy) = self.gxy.split_at(w as usize);
        let (rs, bs) = if self.bgr { (16, 0) } else { (0, 16) };
        for y in area.y..(area.y + area.h).min(h) {
            let sy = ((wy + stepy * i64::from(y) + stepy / 2) >> 16).clamp(0, i64::from(h) - 1) as u32;
            let gyv = u32::from(gy[sy as usize]);
            let row = &self.base[(sy * w) as usize..(sy * w + w) as usize];
            let in_y = sy >= s.y && sy < s.y + s.h;
            let orow = &mut out[(y * w) as usize..(y * w + w) as usize];
            let mut fx = wx + stepx * i64::from(area.x) + stepx / 2;
            for o in &mut orow[area.x as usize..(area.x + area.w).min(w) as usize] {
                let sx = (fx >> 16).clamp(0, i64::from(w) - 1) as u32;
                fx += stepx;
                let b = row[sx as usize];
                let mut c = [
                    u32::from(lut[0][(b >> 16 & 255) as usize]),
                    u32::from(lut[1][(b >> 8 & 255) as usize]),
                    u32::from(lut[2][(b & 255) as usize]),
                ];
                let gw = u32::from(gx[sx as usize]) * gyv;
                if gw != 0 {
                    for (v, g) in c.iter_mut().zip(gcol) {
                        *v += (255 - *v) * g * gw / (255 * 255 * 255);
                    }
                }
                let a = b >> 24;
                if a != 0 && in_y && sx >= s.x && sx < s.x + s.w {
                    let p = self.cur[((sy - s.y) * s.w + (sx - s.x)) as usize];
                    let pc = [p >> 16 & 255, p >> 8 & 255, p & 255];
                    for (v, q) in c.iter_mut().zip(pc) {
                        *v = (*v * (255 - a) + ((q * fade) >> 8) * a) / 255;
                    }
                }
                *o = c[0] << rs | c[1] << 8 | c[2] << bs;
            }
        }
    }

    /// 문제 줄을 화면 아래 띠에 적는다.
    fn draw_problem(&self, out: &mut [u32]) {
        let Ok(s) = core::str::from_utf8(&self.msg[..self.msg_len]) else {
            return;
        };
        let sc = (self.h / 540).clamp(1, 3);
        let bh = (SMALL.height + 12) * sc;
        let y0 = self.h.saturating_sub(bh + self.h / 20);
        let mut c = Canvas { buf: out, w: self.w, h: self.h, bgr: self.bgr };
        c.fill_rect(0, y0, self.w, bh, 0x0030_1010);
        c.fill_rect(0, y0, self.w, sc, 0x00E0_6050);
        let s = crate::overlay::fit(&SMALL, s, self.w.saturating_sub(32 * sc) / sc);
        let tw = SMALL.text_width(s) * sc;
        c.text_s(&SMALL, self.w.saturating_sub(tw) / 2, y0 + 6 * sc, s, 0x00FF_E8D8, None, sc);
    }
}

/// 모니터 빛의 세기 0~255 (16단계): 켜질수록 세지고, 방이 환해지면 조금 약해진다.
fn glow_amount(look: Look) -> u32 {
    let p = if look.power < PA {
        look.power * 96 / PA
    } else {
        96 + (look.power - PA).min(PB - PA) * 160 / (PB - PA)
    };
    let a = (p * (256 - 85 * look.level / LEVELS)) >> 8;
    a.min(255) / 17 * 17
}

/// 밝은 쪽으로 겹치기 (두 빛을 더하되 넘치지 않게)
fn screen_blend(a: u32, b: u32) -> u32 {
    let f = |s: u32| {
        let (x, y) = (a >> s & 255, b >> s & 255);
        x + y - x * y / 255
    };
    f(16) << 16 | f(8) << 8 | f(0)
}

/// 상자 번짐 (가로 한 번 + 세로 한 번, 반지름 `r`). `w`·`h` 는 [`LINE`] 이하.
fn blur(buf: &mut [u32], w: usize, h: usize, r: usize) {
    let mut line = [0u32; LINE];
    let mut pass = |buf: &mut [u32], len: usize, at: &dyn Fn(usize) -> usize| {
        for (i, l) in line[..len].iter_mut().enumerate() {
            *l = buf[at(i)];
        }
        for i in 0..len {
            let (a, b) = (i.saturating_sub(r), (i + r).min(len - 1));
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for &v in &line[a..=b] {
                sr += v >> 16 & 255;
                sg += v >> 8 & 255;
                sb += v & 255;
            }
            let k = (2 * r + 1) as u32;
            buf[at(i)] = (sr / k) << 16 | (sg / k) << 8 | (sb / k);
        }
    };
    if w == 0 || h == 0 || w > LINE || h > LINE {
        return;
    }
    for y in 0..h {
        pass(buf, w, &|i| y * w + i);
    }
    for x in 0..w {
        pass(buf, h, &|i| i * w + x);
    }
}

/// 방 그림을 화면 `w`×`h` 에 꽉 차게(넘치는 쪽은 가운데 기준으로 잘라) 옮긴다. 돌려줌 = 모니터 화면 자리.
fn build_base(png: &Png<'_>, base: &mut [u32], w: u32, h: u32) -> Option<Rect> {
    let (pw, ph) = (png.w, png.h);
    if pw < 2 || ph < 2 {
        return None;
    }
    png.row8(0)?;
    let step = (u64::from(pw) * 65536 / u64::from(w)).min(u64::from(ph) * 65536 / u64::from(h)) as i64;
    let ox = (i64::from(pw) * 65536 - step * i64::from(w)) / 2;
    let oy = (i64::from(ph) * 65536 - step * i64::from(h)) / 2;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let sy = (oy + step * i64::from(y) + step / 2 - 32768).clamp(0, (i64::from(ph) - 1) << 16);
        let (ya, fy) = ((sy >> 16) as u32, (sy >> 8 & 255) as u32);
        let (ra, rb) = (png.row8(ya)?, png.row8((ya + 1).min(ph - 1))?);
        for x in 0..w {
            let sx = (ox + step * i64::from(x) + step / 2 - 32768).clamp(0, (i64::from(pw) - 1) << 16);
            let (xa, fx) = ((sx >> 16) as usize, (sx >> 8 & 255) as u32);
            let xb = (xa + 1).min(pw as usize - 1);
            let mut v = 0u32;
            for k in 0..4 {
                let top = u32::from(ra[xa * 4 + k]) * (256 - fx) + u32::from(ra[xb * 4 + k]) * fx;
                let bot = u32::from(rb[xa * 4 + k]) * (256 - fx) + u32::from(rb[xb * 4 + k]) * fx;
                let c = (top * (256 - fy) + bot * fy + 32768) >> 16;
                v |= c.min(255) << [16, 8, 0, 24][k];
            }
            base[(y * w + x) as usize] = v;
            if v >> 24 >= 128 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x1 > x0 && y1 > y0).then_some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}


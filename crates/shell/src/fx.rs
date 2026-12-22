// made in Kim.T.W. 수정일 : 2026-12-22
//! 화면 효과·모니터 흉내·화면 조절 — 9.0.23 `kernel/fe.c`(`video_adjust`·`monitor_tint`·설정 표 `fe_opts`)·`kernel/libm.c`(`gamma_lut`)·
//! `kernel/fe_monemu.inc`(모니터 에뮬레이션·번짐·잔상·잡음)의 픽셀 식을 그대로 옮김. 같은 입력 줄에서 같은 RGB 가 나온다
//! (`tools/ui3/c_fx_ref.sh` 가 C 쪽 해시를 만들고 이 파일의 시험이 비교한다).
//!
//! 설정 키(9.0.23 INI 이름·범위 그대로, 틀린 값 처리도 `opt_tab_parse` 와 같음):
//!
//! | 키 | 뜻 | 범위(틀리면) |
//! |---|---|---|
//! | `Monitor` | 모니터 종류 0 컬러 · 1 흑백 · 2 녹색 · 3 호박색 | `& 3` |
//! | `Scanlines` | 스캔라인 세기 % (0 = 끔, 옛 값 1 = 100) | 0~100 으로 자름 |
//! | `MonitorEmu2` | 0 없음 · 1 모니터 · 2 Yc · 3 Yc+잡음 · 4 컴포지트 · 5 컴포지트+잡음 · 6 Scale 2x · 7 Hq2x | 0~7 (틀리면 0) |
//! | `FxBlur`·`FxGlow`·`FxNoise` | 번짐·잔상·잡음 세기 | 0~100 으로 자름 |
//! | `Aspect` | 점 모양 0 4:3 · 1 TV · 2 화면 가득 | 0~2 (틀리면 0) |
//! | `Bright`·`Contrast`·`Satur`·`Gamma` | 밝기 −50~50 · 대비 50~150 · 채도 0~200 · 감마 50~200 (100 = 1.0) | 틀리면 0·100·100·100 |
//! | `IconsAlways` | 상태 아이콘 3 초 제한 없이 계속 보이기 | 0/1 |
//! | `VideoSource` | 화면 소스 0 자동 · 1 MSX(VDP) · 2 V9990 · 3 겹치기 · 4 나란히 (`crate::screen`) | 0~4 (틀리면 0) |

use crate::screen::Par;
use msx_core::vdp::{VDP_H, VDP_W};

/// 모니터 에뮬레이션 종류 수 (9.0.23 `MON_EMU_N`)
pub const MON_EMU_N: u8 = 8;

/// 화면 설정 값 (9.0.23 `monitor_kind`·`scanlines`·`mon_emu`·`fx_*`·`aspect_mode`·`vid_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Video {
    pub monitor: u8,
    pub scanlines: u8,
    pub mon_emu: u8,
    pub blur: u8,
    pub glow: u8,
    pub noise: u8,
    pub aspect: u8,
    pub bright: i8,
    pub contrast: u8,
    pub satur: u8,
    pub gamma: u8,
    /// 스캔라인을 껐다 켤 때 돌아갈 세기 (9.0.23 `scan_last`, 처음 40)
    pub scan_last: u8,
    /// 화면 소스 (9.0.23 `VideoSource` = `vsrc_pref + 1`): 0 자동 · 1 MSX(VDP) · 2 V9990 · 3 겹치기(V9990 을 MSX 위에 50 %) · 4 나란히 — 3·4 는 Gfx9000 이 꽂혀 있을 때만
    pub vsrc: u8,
}

/// 화면 소스 가짓수 (9.0.23 `VSRC_N + 3`: 자동 + VDP·V9990 + 겹치기·나란히)
pub const VSRC_N: u8 = 5;

impl Default for Video {
    fn default() -> Self {
        Self {
            monitor: 0,
            scanlines: 0,
            mon_emu: 0,
            blur: 0,
            glow: 0,
            noise: 0,
            aspect: 0,
            bright: 0,
            contrast: 100,
            satur: 100,
            gamma: 100,
            scan_last: 40,
            vsrc: 0,
        }
    }
}

impl Video {
    /// 설정 파일 값을 얹는다 (없는 키는 기본값).
    pub fn from_cfg(c: &VideoCfg) -> Self {
        let d = Self::default();
        let scanlines = c.scanlines.unwrap_or(d.scanlines);
        Self {
            monitor: c.monitor.unwrap_or(d.monitor),
            scanlines,
            mon_emu: c.mon_emu.unwrap_or(d.mon_emu),
            blur: c.blur.unwrap_or(d.blur),
            glow: c.glow.unwrap_or(d.glow),
            noise: c.noise.unwrap_or(d.noise),
            aspect: c.aspect.unwrap_or(d.aspect),
            bright: c.bright.unwrap_or(d.bright),
            contrast: c.contrast.unwrap_or(d.contrast),
            satur: c.satur.unwrap_or(d.satur),
            gamma: c.gamma.unwrap_or(d.gamma),
            scan_last: if scanlines != 0 {
                scanlines
            } else {
                d.scan_last
            },
            vsrc: d.vsrc, // 화면 소스는 고르는 칸이 없어 늘 자동 (2026-12-22) — 저장돼 있던 `VideoSource` 는 따르지 않음
        }
    }

    /// 지금 값을 설정 파일 모음으로 (저장용 — 모두 `Some`).
    pub fn to_cfg(&self, icons_always: bool) -> VideoCfg {
        VideoCfg {
            monitor: Some(self.monitor),
            scanlines: Some(self.scanlines),
            mon_emu: Some(self.mon_emu),
            blur: Some(self.blur),
            glow: Some(self.glow),
            noise: Some(self.noise),
            aspect: Some(self.aspect),
            bright: Some(self.bright),
            contrast: Some(self.contrast),
            satur: Some(self.satur),
            gamma: Some(self.gamma),
            icons_always: Some(icons_always),
            vsrc: Some(self.vsrc),
        }
    }

    /// 밝기·대비·채도·감마가 모두 기본인가 (9.0.23 `video_adjust` 첫 줄)
    pub fn adjust_off(&self) -> bool {
        self.bright == 0 && self.contrast == 100 && self.satur == 100 && self.gamma == 100
    }

    /// 화면 조절을 기본으로 (9.0.23 `A_VIDEO_RESET`)
    pub fn reset_adjust(&mut self) {
        self.bright = 0;
        self.contrast = 100;
        self.satur = 100;
        self.gamma = 100;
    }

    /// 스캔라인 켜기/끄기 (9.0.23 `A_SCANLINE_TOGGLE`)
    pub fn toggle_scanlines(&mut self) {
        self.scanlines = if self.scanlines != 0 {
            0
        } else {
            self.scan_last
        };
        if self.scanlines != 0 {
            self.scan_last = self.scanlines;
        }
    }

    /// 에뮬레이션 그림(번짐·잔상·잡음·모니터 흉내)을 쓰는가 (9.0.23 `emu_on`)
    pub fn emu_on(&self) -> bool {
        self.mon_emu != 0 || self.blur != 0 || self.glow != 0 || self.noise != 0
    }
}

/// 설정 파일에서 읽은 화면 설정 (없으면 `None` = 기본값을 씀).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct VideoCfg {
    pub monitor: Option<u8>,
    pub scanlines: Option<u8>,
    pub mon_emu: Option<u8>,
    pub blur: Option<u8>,
    pub glow: Option<u8>,
    pub noise: Option<u8>,
    pub aspect: Option<u8>,
    pub bright: Option<i8>,
    pub contrast: Option<u8>,
    pub satur: Option<u8>,
    pub gamma: Option<u8>,
    pub icons_always: Option<bool>,
    pub vsrc: Option<u8>,
}

/// 9.0.23 `ini_long`: 숫자가 없으면 0 (앞의 공백·부호 허용, 뒤의 글자는 무시)
fn long(v: &str) -> i64 {
    let t = v.trim_start();
    let (neg, d) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let n = d.bytes().take_while(u8::is_ascii_digit).count();
    let x = d[..n.min(18)].parse::<i64>().unwrap_or(0);
    if neg { -x } else { x }
}

/// 9.0.23 `OPT_RANGE`: 범위 밖이면 `bad`
fn range(v: &str, lo: i64, hi: i64, bad: i64) -> i64 {
    let x = long(v);
    if (lo..=hi).contains(&x) { x } else { bad }
}

impl VideoCfg {
    pub const fn new() -> Self {
        Self {
            monitor: None,
            scanlines: None,
            mon_emu: None,
            blur: None,
            glow: None,
            noise: None,
            aspect: None,
            bright: None,
            contrast: None,
            satur: None,
            gamma: None,
            icons_always: None,
            vsrc: None,
        }
    }

    /// 키 하나를 읽는다. 이 모음의 키였으면 `true`.
    pub fn parse_key(&mut self, k: &str, v: &str) -> bool {
        match k {
            "Monitor" => self.monitor = Some((long(v) & 3) as u8),
            "Scanlines" => {
                let x = long(v);
                self.scanlines = Some(if x == 1 { 100 } else { x.clamp(0, 100) as u8 }); // 3.2.9 까지 1 = 켬
            }
            "MonitorEmu2" => self.mon_emu = Some(range(v, 0, i64::from(MON_EMU_N) - 1, 0) as u8),
            "MonitorEmu" => {
                // 3.2.10 까지: 없음·LED·RGB·OLD·Scale2x·Hq2x → 지금 목록
                const OLD: [u8; 6] = [0, 1, 1, 5, 6, 7];
                let x = long(v);
                self.mon_emu = Some(if (0..=5).contains(&x) {
                    OLD[x as usize]
                } else {
                    0
                });
            }
            "FxBlur" => self.blur = Some(long(v).clamp(0, 100) as u8),
            "FxGlow" => self.glow = Some(long(v).clamp(0, 100) as u8),
            "FxNoise" => self.noise = Some(long(v).clamp(0, 100) as u8),
            "Aspect" => self.aspect = Some(range(v, 0, 2, 0) as u8),
            "Bright" => self.bright = Some(range(v, -50, 50, 0) as i8),
            "Contrast" => self.contrast = Some(range(v, 50, 150, 100) as u8),
            "Satur" => self.satur = Some(range(v, 0, 200, 100) as u8),
            "Gamma" => self.gamma = Some(range(v, 50, 200, 100) as u8),
            "IconsAlways" => self.icons_always = Some(long(v) != 0),
            // 9.0.23: 1~VSRC_N+2 밖은 자동(-1 → 저장 값 0)
            "VideoSource" => self.vsrc = Some(range(v, 0, i64::from(VSRC_N) - 1, 0) as u8),
            _ => return false,
        }
        true
    }

    /// 쓸 줄 모두를 `f(키, 값)` 으로 넘긴다 (값이 `Some` 인 것만). `f` 가 `None` 을 돌려주면 거기서 멈추고 `None`.
    pub fn lines(&self, mut f: impl FnMut(&str, &str) -> Option<()>) -> Option<()> {
        fn num(n: i32, nb: &mut [u8; 12]) -> &str {
            let mut i = nb.len();
            let mut v = n.unsigned_abs();
            loop {
                i -= 1;
                nb[i] = b'0' + (v % 10) as u8;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            if n < 0 {
                i -= 1;
                nb[i] = b'-';
            }
            core::str::from_utf8(&nb[i..]).unwrap_or("0")
        }
        macro_rules! put {
            ($key:expr, $val:expr) => {
                if let Some(x) = $val {
                    let mut nb = [0u8; 12];
                    f($key, num(i32::from(x), &mut nb))?;
                }
            };
        }
        put!("Monitor", self.monitor);
        put!("Scanlines", self.scanlines);
        put!("MonitorEmu2", self.mon_emu);
        put!("FxBlur", self.blur);
        put!("FxGlow", self.glow);
        put!("FxNoise", self.noise);
        put!("Aspect", self.aspect);
        put!("Bright", self.bright);
        put!("Contrast", self.contrast);
        put!("Satur", self.satur);
        put!("Gamma", self.gamma);
        if let Some(b) = self.icons_always {
            f("IconsAlways", if b { "1" } else { "0" })?;
        }
        put!("VideoSource", self.vsrc);
        Some(())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 감마·밝기·대비·채도·모니터 종류
// ---------------------------------------------------------------------------------------------------------------------

/// 9.0.23 `ln_` (libm.c) — 같은 식·같은 순서
fn ln_(mut x: f64) -> f64 {
    let mut k = 0i32;
    while x > 1.5 {
        x *= 0.5;
        k += 1;
    }
    while x < 0.75 {
        x *= 2.0;
        k -= 1;
    }
    let t = (x - 1.0) / (x + 1.0);
    let t2 = t * t;
    let (mut s, mut p) = (0.0f64, t);
    let mut n = 1;
    while n < 40 {
        s += p / f64::from(n);
        p *= t2;
        n += 2;
    }
    2.0 * s + f64::from(k) * core::f64::consts::LN_2
}

/// 9.0.23 `exp_` (libm.c)
fn exp_(mut y: f64) -> f64 {
    let mut k = 0i32;
    while y > 0.5 {
        y -= core::f64::consts::LN_2;
        k += 1;
    }
    while y < -0.5 {
        y += core::f64::consts::LN_2;
        k -= 1;
    }
    let (mut s, mut t) = (1.0f64, 1.0f64);
    for n in 1..20 {
        t *= y / f64::from(n);
        s += t;
    }
    while k > 0 {
        s *= 2.0;
        k -= 1;
    }
    while k < 0 {
        s *= 0.5;
        k += 1;
    }
    s
}

/// 9.0.23 `gamma_lut`: `out[i] = 255 × (i/255)^(100/g100)`
pub fn gamma_lut(out: &mut [u8; 256], g100: i32) {
    let g100 = g100.max(10);
    let e = 100.0 / f64::from(g100);
    for (i, o) in out.iter_mut().enumerate() {
        let v = if i != 0 {
            255.0 * exp_(e * ln_(i as f64 / 255.0))
        } else {
            0.0
        };
        let r = (v + 0.5) as i32;
        *o = r.clamp(0, 255) as u8;
    }
}

/// 화면 설정 + 감마 표. 색 하나를 모니터 종류·화면 조절에 통과시킨다 (9.0.23 `monitor_tint`).
#[derive(Clone)]
pub struct Fx {
    pub v: Video,
    lut: [u8; 256],
}

impl Fx {
    pub fn new(v: Video) -> Self {
        let mut f = Self { v, lut: [0; 256] };
        f.set(v);
        f
    }

    pub fn set(&mut self, v: Video) {
        self.v = v;
        gamma_lut(&mut self.lut, i32::from(v.gamma));
    }

    /// 9.0.23 `video_adjust`
    pub fn adjust(&self, c: [u8; 3]) -> [u8; 3] {
        let v = &self.v;
        if v.adjust_off() {
            return c;
        }
        let ci = [i32::from(c[0]), i32::from(c[1]), i32::from(c[2])];
        let l = (ci[0] * 30 + ci[1] * 59 + ci[2] * 11) / 100;
        let mut o = [0u8; 3];
        for i in 0..3 {
            let mut x = l + (ci[i] - l) * i32::from(v.satur) / 100; // 채도
            x = 128 + (x - 128) * i32::from(v.contrast) / 100; // 대비
            x += i32::from(v.bright) * 255 / 100; // 밝기
            o[i] = self.lut[x.clamp(0, 255) as usize]; // 감마
        }
        o
    }

    /// 9.0.23 `monitor_tint`: 화면 조절 → 모니터 종류(흑백·녹색·호박색)
    pub fn tint(&self, c: [u8; 3]) -> [u8; 3] {
        let c = self.adjust(c);
        if self.v.monitor == 0 {
            return c;
        }
        let l = (u32::from(c[0]) * 30 + u32::from(c[1]) * 59 + u32::from(c[2]) * 11) / 100;
        match self.v.monitor {
            1 => [l as u8; 3],
            2 => [(l * 20 / 100) as u8, l as u8, (l * 30 / 100) as u8],
            _ => [l as u8, (l * 70 / 100) as u8, 0],
        }
    }

    /// 색을 바꾸는 설정이 하나라도 있는가 (9.0.23 V9990 `tint`)
    pub fn tint_on(&self) -> bool {
        self.v.monitor != 0 || !self.v.adjust_off()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 모니터 에뮬레이션 (fe_monemu.inc)
// ---------------------------------------------------------------------------------------------------------------------

/// 화면 픽셀 ↔ R·G·B (`bgr` 이면 R 이 비트 16)
#[derive(Clone, Copy)]
pub struct Pix {
    pub bgr: bool,
}

impl Pix {
    #[inline]
    fn r(self, c: u32) -> i32 {
        if self.bgr {
            ((c >> 16) & 255) as i32
        } else {
            (c & 255) as i32
        }
    }
    #[inline]
    fn g(self, c: u32) -> i32 {
        ((c >> 8) & 255) as i32
    }
    #[inline]
    fn b(self, c: u32) -> i32 {
        if self.bgr {
            (c & 255) as i32
        } else {
            ((c >> 16) & 255) as i32
        }
    }
    #[inline]
    fn mk(self, r: i32, g: i32, b: i32) -> u32 {
        let (r, g, b) = (
            r.clamp(0, 255) as u32,
            g.clamp(0, 255) as u32,
            b.clamp(0, 255) as u32,
        );
        if self.bgr {
            (r << 16) | (g << 8) | b
        } else {
            (b << 16) | (g << 8) | r
        }
    }
}

/// 줄 조각 하나가 쓰는 작업 칸(u32)의 짜임: 한 줄 그림 `row`(4096) · 가로 처리 결과 `p0`·`p1`(1024) · 번짐 결과 `q0`·`q1`(1024) · Yc 계산 `ycc`(3 × `VDP_W`).
/// 일꾼 코어의 스택이 작을 수 있어 큰 칸은 스택에 두지 않고 에뮬레이션 버퍼 뒤쪽에 조각마다 따로 둔다.
const SCR_ROW: usize = 4096;
const SCR_P: usize = 1024;
/// 조각 하나의 작업 칸 수
pub const SCR_WORDS: usize = SCR_ROW + 4 * SCR_P + 3 * VDP_W;
/// 줄 조각 최대 수 (화면 확대의 `screen::PRES_NCHUNK` 와 같음). 조각 수는 결과에 영향이 없다(난수는 조각 앞에서 건너뜀)
pub const EMU_NCH: usize = 6;

/// 에뮬레이션 그림에 필요한 u32 칸 수: 줄 RGB(`VDP_H × VDP_W`) + 잔상(`VDP_H × VDP_W`) + 줄 조각마다의 작업 칸(`EMU_NCH × SCR_WORDS`)
pub const EMU_WORDS: usize = 2 * VDP_H * VDP_W + EMU_NCH * SCR_WORDS;

/// 에뮬레이션 상태 (9.0.23 `emu_chg`·`emu_low`·`glow_left`·`emu_xs`·`emu_seed` …). 줄 RGB·잔상 버퍼는 따로 잡은 메모리.
pub struct Emu {
    /// 이 프레임에 바뀐 줄 (그리는 쪽이 1 로 표시, `render` 가 비움)
    pub chg: [u8; VDP_H + 2],
    pub(crate) low: [u8; VDP_H],
    pub(crate) glow_left: [u8; VDP_H],
    xs: [u16; 4096],
    last_mode: i32,
    last_gw: i32,
    last_w: i32,
    glow_on_last: bool,
    pub(crate) seed: u32,
}

impl Default for Emu {
    fn default() -> Self {
        Self::new()
    }
}

/// `render` 가 그릴 자리 (뒷버퍼 + 틀 배치)
pub struct Geom<'a> {
    pub back: &'a mut [u32],
    pub w: u32,
    pub x0: u32,
    pub out_w: u32,
    pub row_y: &'a [u32],
    pub voff: u32,
    pub disp_lines: u32,
}

/// 줄 조각들이 함께 읽는 값 (읽기 전용 — 일꾼 코어에 그대로 보임)
struct RowCtx<'a> {
    px: Pix,
    mode: u8,
    blur: u8,
    scan: u8,
    /// 잡음 세기 (0 = 없음)
    noise: u32,
    is2x: bool,
    gw: usize,
    ow: usize,
    w: usize,
    x0: usize,
    back_len: usize,
    n: usize,
    voff: usize,
    row_y: &'a [u32],
    xs: &'a [u16; 4096],
    /// 줄 RGB 또는 잔상 (`VDP_H × VDP_W`)
    src: &'a [u32],
    need: &'a [bool; VDP_H],
}

/// 줄 조각 하나: 원본 줄 `y0..y1` 과 그 줄들이 그릴 뒷버퍼 범위(`base` 부터), 작업 칸, 이 조각 앞에서의 난수 값
struct RowJob<'a> {
    y0: usize,
    y1: usize,
    back: &'a mut [u32],
    base: usize,
    scr: &'a mut [u32],
    seed: u32,
}

impl RowCtx<'_> {
    /// 원본 줄 `y` 가 그릴 뒷버퍼 줄 `r` 의 시작 칸 — 뒷버퍼 안에 다 들어가면 `Some`
    #[inline]
    fn out_at(&self, ry: usize, r: usize) -> Option<usize> {
        let o = (ry + r) * self.w + self.x0;
        (self.x0 + self.ow <= self.w && o + self.ow <= self.back_len).then_some(o)
    }
}

impl Emu {
    pub const fn new() -> Self {
        Self {
            chg: [0; VDP_H + 2],
            low: [0; VDP_H],
            glow_left: [0; VDP_H],
            xs: [0; 4096],
            last_mode: -1,
            last_gw: 0,
            last_w: 0,
            glow_on_last: false,
            seed: 12345,
        }
    }

    /// 가로 처리 (모니터·Yc·컴포지트·없음): 512 칸 한 줄 (9.0.23 `emu_hline`). `ycc` = 세 줄 계산 칸(3 × `VDP_W`, Yc·컴포지트만 씀)
    fn hline(px: Pix, mode: u8, s: &[u32], p: &mut [u32], ycc: &mut [u32]) {
        let m = mode;
        if m == 1 {
            // 모니터: 빔 번짐 1:6:1 (합 8 = 밀기 3)
            msx_simd::fx::tap3_row(
                msx_simd::as_rgb32(&s[..VDP_W]),
                msx_simd::as_rgb32_mut(&mut p[..VDP_W]),
                6,
                1,
                3,
            );
        } else if (2..=5).contains(&m) {
            // Yc(2·3: 색 [1 2 3 2 1]/9) · 컴포지트(4·5: 색 [1 2 3 4 3 2 1]/16 · 밝기 [1 2 6 2 1]/12 · 채도 95 %) — msx-simd 커널(SSE2, 스칼라와 비트 일치)
            msx_simd::fx::comp_row(
                px.bgr,
                m >= 4,
                msx_simd::as_rgb32(&s[..VDP_W]),
                msx_simd::as_rgb32_mut(&mut p[..VDP_W]),
                ycc,
            );
        } else {
            p[..VDP_W].copy_from_slice(&s[..VDP_W]);
        }
    }

    /// 흐림: 옆 두 점의 평균과 w/256 만큼 섞기 (9.0.23 `emu_blur`) — `src[..n]` → `dst[..n]` (가장자리는 자기 자신을 이웃으로)
    fn blur(blur: u8, src: &[u32], dst: &mut [u32], n: usize) {
        let w = u32::from(blur) * 128 / 100;
        // (512 − 2w)·cur + w·(앞 + 뒤), 합 512 = 밀기 9
        msx_simd::fx::tap3_row(
            msx_simd::as_rgb32(&src[..n]),
            msx_simd::as_rgb32_mut(&mut dst[..n]),
            512 - 2 * w,
            w,
            9,
        );
    }

    /// 2배 방식: 줄 `y` 의 위·아래 두 줄(폭 `2*gw`)을 만든다 (9.0.23 `emu_2x_rows`)
    #[allow(clippy::too_many_arguments)]
    fn rows_2x(
        px: Pix,
        mode: u8,
        src: &[u32],
        n: usize,
        y: usize,
        gw: usize,
        o0: &mut [u32],
        o1: &mut [u32],
        scr: &mut [u32],
    ) {
        let row = |i: usize| &src[i * VDP_W..(i + 1) * VDP_W];
        let (up, cu, dn) = (
            row(if y != 0 { y - 1 } else { 0 }),
            row(y),
            row(if y + 1 < n { y + 1 } else { y }),
        );
        let st = VDP_W / gw;
        if mode != 6 {
            // Hq2x: msx-simd 커널(SSE2, 스칼라와 비트 일치). 작업 칸 `scr`(줄 칸 `row` 를 빌림 — 아직 안 쓰는 때) ≥ 3·(gw+2)
            let (o0, o1) = (
                msx_simd::as_rgb32_mut(&mut o0[..2 * gw]),
                msx_simd::as_rgb32_mut(&mut o1[..2 * gw]),
            );
            msx_simd::fx::hq2x_row(
                px.bgr,
                msx_simd::as_rgb32(up),
                msx_simd::as_rgb32(cu),
                msx_simd::as_rgb32(dn),
                st,
                gw,
                o0,
                o1,
                scr,
            );
            return;
        }
        for x in 0..gw {
            let xl = if x != 0 { x - 1 } else { 0 };
            let xr = if x + 1 < gw { x + 1 } else { x };
            let (e, b, h, d, f) = (cu[x * st], up[x * st], dn[x * st], cu[xl * st], cu[xr * st]);
            // Scale2x
            o0[2 * x] = if d == b && b != f && d != h { d } else { e };
            o0[2 * x + 1] = if b == f && b != d && f != h { f } else { e };
            o1[2 * x] = if d == h && d != b && h != f { d } else { e };
            o1[2 * x + 1] = if h == f && d != h && b != f { f } else { e };
        }
    }

    /// 잔상: `glow[y]` 를 `cur[y]` 쪽으로 (남는 비율 k %). 아직 다르면 1 (9.0.23 `glow_step`)
    fn glow_step(px: Pix, glow: u8, g: &mut [u32], c: &[u32]) -> u8 {
        let k = i32::from(glow) * 80 / 100;
        let mut left = 0u8;
        for x in 0..VDP_W {
            if g[x] == c[x] {
                continue;
            }
            let mut ch = [px.r(g[x]), px.g(g[x]), px.b(g[x])];
            let to = [px.r(c[x]), px.g(c[x]), px.b(c[x])];
            for i in 0..3 {
                let d = to[i] - ch[i];
                let mut st = d * (100 - k) / 100;
                if st == 0 {
                    st = if d > 0 { 1 } else { -1 }; // 9.0.23 그대로 (같은 채널도 −1)
                }
                ch[i] += st;
            }
            g[x] = px.mk(ch[0], ch[1], ch[2]);
            if g[x] != c[x] {
                left = 1;
            }
        }
        left
    }

    /// 9.0.23 `emu_render`: 바뀐 줄을 뒷버퍼에 그린다. `bufs` = [`EMU_WORDS`] 칸 (앞 = 줄 RGB, 가운데 = 잔상, 뒤 = 줄 조각 작업 칸).
    /// 그린 줄마다 `mark(y, h)` (화면 y·높이). 어느 줄이 바뀌었는지는 [`Emu::chg`] 를 그리는 쪽이 채워 둔다.
    ///
    /// 줄 그리기(가로 처리·번짐·늘이기·잡음·스캔라인)는 줄마다 서로 독립이라 `par` 의 일꾼 코어와 줄 조각으로 나눠 한다.
    /// 잡음 난수만 줄에서 줄로 이어지는데, 줄마다 쓸 난수 수를 미리 세어 조각 앞의 값을 로그 시간에 건너뛰므로
    /// (`msx_simd::fx::lcg_jump`) 몇 조각으로 나누든 혼자 그릴 때(옛 구현, 시험 `fx_old`)와 출력이 비트까지 같다.
    pub fn render<P: Par>(
        &mut self,
        v: &Video,
        px: Pix,
        bufs: &mut [u32],
        g: &mut Geom<'_>,
        par: &P,
        mut mark: impl FnMut(u32, u32),
    ) {
        if bufs.len() < EMU_WORDS {
            return;
        }
        let (rgb, rest) = bufs.split_at_mut(VDP_H * VDP_W);
        let (glow, scratch) = rest.split_at_mut(VDP_H * VDP_W);
        let n = (g.disp_lines as usize).min(VDP_H);
        let glow_on = v.glow > 0;
        if glow_on && !self.glow_on_last {
            glow.copy_from_slice(rgb);
            self.glow_left = [0; VDP_H];
        }
        self.glow_on_last = glow_on;
        for y in 0..n {
            if self.chg[y] != 0 {
                let s = &rgb[y * VDP_W..(y + 1) * VDP_W];
                let lo = (0..VDP_W).step_by(2).all(|x| s[x] == s[x + 1]);
                self.low[y] = u8::from(lo);
            }
            if glow_on && (self.chg[y] != 0 || self.glow_left[y] != 0) {
                let (gr, cr) = (
                    &mut glow[y * VDP_W..(y + 1) * VDP_W],
                    &rgb[y * VDP_W..(y + 1) * VDP_W],
                );
                self.glow_left[y] = Self::glow_step(px, v.glow, gr, cr);
                self.chg[y] = 1;
            }
        }
        let src: &[u32] = if glow_on { glow } else { rgb };
        let hi = (0..n).any(|y| self.low[y] == 0);
        let is2x = v.mon_emu >= 6;
        let gw: usize = if hi { 512 } else { 256 };
        let noise = i32::from(v.noise) * 40 / 100
            + if v.mon_emu == 3 || v.mon_emu == 5 {
                14
            } else {
                0
            };
        let ow = (g.out_w as usize).min(4096);
        if i32::from(v.mon_emu) != self.last_mode
            || gw as i32 != self.last_gw
            || g.out_w as i32 != self.last_w
        {
            self.last_mode = i32::from(v.mon_emu);
            self.last_gw = gw as i32;
            self.last_w = g.out_w as i32;
            let srcw = if is2x { 2 * gw } else { VDP_W } as u32;
            for (xx, o) in self.xs.iter_mut().enumerate().take(ow) {
                *o = (xx as u32 * srcw / ow as u32) as u16;
            }
            self.chg[..n].fill(1);
        }
        let mut need = [false; VDP_H];
        for y in 0..n {
            need[y] = noise != 0
                || self.chg[y] != 0
                || (is2x
                    && ((y != 0 && self.chg[y - 1] != 0) || (y + 1 < n && self.chg[y + 1] != 0)));
        }
        self.chg = [0; VDP_H + 2];
        if n == 0 {
            return;
        }
        let ctx = RowCtx {
            px,
            mode: v.mon_emu,
            blur: v.blur,
            scan: v.scanlines,
            noise: noise.max(0) as u32,
            is2x,
            gw,
            ow,
            w: g.w as usize,
            x0: g.x0 as usize,
            back_len: g.back.len(),
            n,
            voff: g.voff as usize,
            row_y: g.row_y,
            xs: &self.xs,
            src,
            need: &need,
        };
        // 줄 조각 나누기: 조각마다 원본 줄 범위, 그 줄들이 그릴 뒷버퍼 범위(서로 안 겹침), 작업 칸, 시작 난수 값
        let nch = if par.lanes() < 2 { 1 } else { EMU_NCH.min(n) };
        let per = n.div_ceil(nch);
        let mut seed = self.seed;
        let mut rest_back: &mut [u32] = &mut *g.back;
        let mut cut = 0usize; // rest_back 이 가리키는 곳의 뒷버퍼 번호
        let mut scr_rest: &mut [u32] = &mut scratch[..nch * SCR_WORDS];
        let mut jobs: [Option<RowJob<'_>>; EMU_NCH] = [const { None }; EMU_NCH];
        let mut njobs = 0;
        for (i, slot) in jobs.iter_mut().enumerate().take(nch) {
            let (y0, y1) = ((i * per).min(n), ((i + 1) * per).min(n));
            if y1 <= y0 {
                break;
            }
            let a = (ctx.row_y[ctx.voff + y0] as usize * ctx.w)
                .min(cut + rest_back.len())
                .max(cut);
            let b = (ctx.row_y[ctx.voff + y1] as usize * ctx.w)
                .min(cut + rest_back.len())
                .max(a);
            let (_, tail) = core::mem::take(&mut rest_back).split_at_mut(a - cut);
            let (cb, rb) = tail.split_at_mut(b - a);
            rest_back = rb;
            cut = b;
            let (sc, sr) = core::mem::take(&mut scr_rest).split_at_mut(SCR_WORDS);
            scr_rest = sr;
            *slot = Some(RowJob {
                y0,
                y1,
                back: cb,
                base: a,
                scr: sc,
                seed,
            });
            njobs += 1;
            // 이 조각이 쓸 난수 수만큼 건너뜀 → 다음 조각의 시작 값
            if ctx.noise != 0 {
                let mut draws = 0u64;
                for y in y0..y1 {
                    if !need[y] {
                        continue;
                    }
                    let ry = ctx.row_y[ctx.voff + y] as usize;
                    let rh = ctx.row_y[ctx.voff + y + 1] as usize - ry;
                    draws +=
                        (0..rh).filter(|&r| ctx.out_at(ry, r).is_some()).count() as u64 * ow as u64;
                }
                seed = msx_simd::fx::lcg_jump(seed, draws);
            }
        }
        par.each(&mut jobs[..njobs], &|_, j: &mut Option<RowJob<'_>>| {
            if let Some(j) = j.as_mut() {
                run_rows(&ctx, j);
            }
        });
        self.seed = seed;
        for y in 0..n {
            if need[y] {
                let ry = g.row_y[y + g.voff as usize];
                mark(ry, g.row_y[y + g.voff as usize + 1] - ry);
            }
        }
    }
}

/// 줄 조각 하나를 그린다 (일꾼 코어에서도 불림): 원본 줄마다 가로 처리 → 번짐 → 늘이기(+잡음·스캔라인)
fn run_rows(c: &RowCtx<'_>, j: &mut RowJob<'_>) {
    let (row, rest) = j.scr.split_at_mut(SCR_ROW);
    let (p0, rest) = rest.split_at_mut(SCR_P);
    let (p1, rest) = rest.split_at_mut(SCR_P);
    let (q0, rest) = rest.split_at_mut(SCR_P);
    let (q1, ycc) = rest.split_at_mut(SCR_P);
    let mut seed = j.seed;
    let (ow, blur) = (c.ow, c.blur != 0);
    for y in j.y0..j.y1 {
        if !c.need[y] {
            continue;
        }
        let ry = c.row_y[c.voff + y] as usize;
        let rh = c.row_y[c.voff + y + 1] as usize - ry;
        // 줄 하나의 가로 처리 결과: 위·아래 두 줄(2배 방식) 또는 한 줄
        let sw = if c.is2x { 2 * c.gw } else { VDP_W };
        let (s0, s1): (&[u32], &[u32]) = if c.is2x {
            Emu::rows_2x(c.px, c.mode, c.src, c.n, y, c.gw, p0, p1, &mut row[..]);
            if blur {
                Emu::blur(c.blur, p0, q0, sw);
                Emu::blur(c.blur, p1, q1, sw);
                (&q0[..sw], &q1[..sw])
            } else {
                (&p0[..sw], &p1[..sw])
            }
        } else {
            Emu::hline(c.px, c.mode, &c.src[y * VDP_W..(y + 1) * VDP_W], p0, ycc);
            if blur {
                Emu::blur(c.blur, p0, q0, sw);
                (&q0[..sw], &q0[..sw])
            } else {
                (&p0[..sw], &p0[..sw])
            }
        };
        // 화면 줄마다: 늘이기는 같은 원본이면 한 번만(row 에 캐시), 잡음은 화면 줄마다 따로
        let mut have: Option<usize> = None;
        for r in 0..rh {
            let Some(o) = c.out_at(ry, r) else { continue };
            let which = usize::from(c.is2x && r * 2 >= rh);
            if have != Some(which) {
                let sp = if which == 0 { s0 } else { s1 };
                for (d, &xi) in row[..ow].iter_mut().zip(&c.xs[..ow]) {
                    *d = sp[usize::from(xi)];
                }
                have = Some(which);
            }
            let lo = o - j.base;
            let dst = &mut j.back[lo..lo + ow];
            if c.noise != 0 {
                msx_simd::fx::noise_row(
                    msx_simd::as_rgb32(&row[..ow]),
                    msx_simd::as_rgb32_mut(dst),
                    &mut seed,
                    c.noise,
                );
            } else {
                dst.copy_from_slice(&row[..ow]);
            }
            if c.scan != 0 && rh >= 2 && r == rh - 1 {
                let f = u32::from(100 - c.scan) * 256 / 100;
                for p in dst.iter_mut() {
                    *p = px_scale(*p, f);
                }
            }
        }
    }
}

/// 세 채널을 같은 비율(`f`/256, `f` ≤ 256)로 (9.0.23 `px_scale`)
#[inline]
pub fn px_scale(c: u32, f: u32) -> u32 {
    (((c & 0x00FF_00FF).wrapping_mul(f) >> 8) & 0x00FF_00FF)
        | (((c & 0x0000_FF00).wrapping_mul(f) >> 8) & 0x0000_FF00)
}


// made in Kim.T.W. 수정일 : 2026-12-23
//! 상태 표시 — 9.0.23 `kernel/icons.c`·`icons_hd.c`(그림 60개)·`badges.c`(기종 세대 배지)의 그림 데이터와 그리기,
//! 그리고 2026-12-06 시안(`넓힌메뉴_상태판_시안_20261206.png` ②)의 게임 중 작은 단추.
//!
//! 화면 가장자리(MSX 그림 옆 여백)에:
//! - 왼쪽 아래: 작은 단추(디스크·테이프·하드·소리·카트리지) — 넣었거나 읽고 쓰거나 소리가 나면 3 초. 오른쪽 위 불은
//!   초록 = 꽂힘, 호박 = 읽고 쓰는 중. 소리 단추는 막대 6 칸. 왼쪽 위: 소리 저장·영상 녹화 중 빨간 칩.
//! - 오른쪽 아래(USB 표시등 위): CAPS·한글(KANA) — 켜졌을 때만 호박색 (메뉴에 가리지 않게 오른쪽).
//! - 메뉴·창이 열렸거나 멈췄거나 `IconsAlways` 면 3 초 제한 없이 있는 것을 모두 보임. F6 = 보이기 → 계속 보이기 → 숨기기.
//! - 옛 9.0.23 그림 칩(음원 칩·장치 칩·V9990·CPU·인터넷)은 쓰지 않음.
//!
//! 그림 데이터(`icons_hd.bin`·`badges.bin`)는 파일 선택창·키 도안·기종 배지가 계속 쓴다. 이 파일은 그림 계산과 표시 규칙뿐이라 호스트에서 시험한다.

use crate::browse_ui::{ACC, Scale, TEXT, boxed, icon};
use crate::font::Font;
use crate::overlay::Canvas;
use crate::uifont::Face;
use msx_core::msx::Ch;

/// 아이콘 수 (9.0.23 `ICON_COUNT`)
pub const ICON_COUNT: usize = 60;

/// 아이콘 번호 (9.0.23 `ICON_*` 열거 차례)
pub mod ic {
    pub const CAPS: usize = 0;
    pub const FDD: usize = 2;
    pub const CAS: usize = 3;
    pub const HD: usize = 4;
    pub const CART: usize = 5;
    pub const MIXER: usize = 7;
    pub const KEYBOARD: usize = 8;
    pub const GEAR: usize = 9;
    pub const PSG: usize = 10;
    pub const SCC: usize = 11;
    pub const PCM: usize = 12;
    pub const MM: usize = 13;
    pub const MA: usize = 14;
    pub const MS: usize = 15;
    pub const OPP: usize = 16;
    pub const MIDI: usize = 17;
    pub const FOLDER: usize = 19;
    pub const FILE: usize = 20;
    pub const RESET: usize = 22;
    pub const POWER: usize = 23;
    pub const MONITOR: usize = 25;
    pub const SAVE: usize = 27;
    pub const LOAD: usize = 28;
    pub const CAMERA: usize = 29;
    pub const PAUSE: usize = 31;
    pub const MENU: usize = 32;
    pub const SCAN: usize = 33;
    pub const PSG2: usize = 35;
    pub const SOFTMIDI: usize = 36;
    pub const ETC: usize = 38;
    pub const PRINTER: usize = 41;
    pub const Z80: usize = 42;
    pub const R800: usize = 43;
    pub const STATE: usize = 45;
    pub const V9990: usize = 57;
    pub const JOYREX: usize = 58;
    pub const DUALPSG: usize = 59;
}

/// 아이콘 이름 = USB `Icons\이름.png` (9.0.23 `icon_name`)
pub const NAMES: [&str; ICON_COUNT] = [
    "CAPS", "KANA", "FDD", "CAS", "HD", "CART", "SWITCH", "MIXER", "KEYBOARD", "GEAR", "PSG",
    "SCC", "PCM", "M-M", "M-A", "M-S", "OPP", "MIDI", "HANGUL", "FOLDER", "FILE", "POINTER",
    "RESET", "POWER", "SPEED", "MONITOR", "JOY", "SAVE", "LOAD", "CAMERA", "MOUSE", "PAUSE",
    "MENU", "SCAN", "MEDIA", "PSG2", "SOFTMIDI", "USBMIDI", "ETC", "ZIP", "HDD", "PRINTER", "Z80",
    "R800", "TEXT", "STATE", "SOUND", "DISKIMG", "OTHER", "DSK360", "DSK144", "DSK720", "ARROWR",
    "ARROWL", "PICTURE", "MOVIE", "NET", "V9990", "JOYREX", "DUALPSG",
];

static ICONS: &[u8] = include_bytes!("icons_hd.bin");
static BADGES: &[u8] = include_bytes!("badges.bin");

/// 화면 색 (9.0.23 `ui_rgb` 16~31: 카드·선·글자·흐린 글자·좋음·주의·위험·그림자·꺼진 글자)
pub mod col {
    pub const CARD: [u8; 3] = [22, 28, 41];
    /// 머리·줄무늬 (`C_HEAD`)
    pub const HEAD: [u8; 3] = [30, 38, 56];
    /// 강조 (`C_ACC`)
    pub const ACC: [u8; 3] = [76, 141, 255];
    pub const LINE: [u8; 3] = [46, 58, 82];
    pub const TEXT: [u8; 3] = [230, 234, 242];
    pub const MUTED: [u8; 3] = [136, 146, 166];
    pub const OK: [u8; 3] = [52, 211, 153];
    pub const WARN: [u8; 3] = [251, 191, 36];
    pub const BAD: [u8; 3] = [248, 113, 113];
    pub const SHADOW: [u8; 3] = [5, 7, 11];
    pub const FAINT: [u8; 3] = [82, 93, 115];
}

fn rgb(c: [u8; 3]) -> u32 {
    (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])
}

fn fill(cv: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
    cv.fill_rect(x, y, w, h, rgb(c));
}

/// 아이콘 그림 최대 (9.0.23 `ICO_MAX`)
pub const ICO_MAX: u32 = 64;
const ICO_BYTES: usize = (ICO_MAX * ICO_MAX * 4) as usize;
/// 배지 그림 최대 (9.0.23 `BADGE_PW`·`BADGE_PH`)
pub const BADGE_PW: u32 = 512;
pub const BADGE_PH: u32 = 96;
const BADGE_BYTES: usize = (BADGE_PW * BADGE_PH * 4) as usize;
/// 배지 파일 이름 (9.0.23 `badge_file`: `Icons\BADGE_<이름>.png`)
pub const BADGE_NAMES: [&str; 4] = ["MSX", "MSX2", "MSX2+", "turboR"];
/// [`IconSet::new`] 에 줄 아이콘 그림 자리 크기
pub const ICON_STORE: usize = ICON_COUNT * ICO_BYTES;
/// [`IconSet::new`] 에 줄 배지 그림 자리 크기
pub const BADGE_STORE: usize = 4 * BADGE_BYTES;

/// USB `Icons\` 폴더에서 읽은 아이콘·배지 (9.0.23 `icons_load`·`badges_load` 의 `icon_px`·`icon_kind`·`badge_png`).
/// 없는 그림은 종류 0 = 본체에 든 그림을 쓴다.
pub struct IconSet {
    px: &'static [u8],
    w: [u8; ICON_COUNT],
    h: [u8; ICON_COUNT],
    /// 0 본체 그림, 1 모양(알파만 — 상태 색으로 칠함), 2 색 그림
    kind: [u8; ICON_COUNT],
    badge: &'static [u8],
    bw: [u16; 4],
    bh: [u16; 4],
}

/// 부팅 때 읽은 USB 그림 (없으면 본체 그림만)
static USB_ICONS: hal::sref::StaticRef<IconSet> = hal::sref::StaticRef::new();

/// USB 그림 묶음을 끼운다 (부팅 때 한 번)
pub fn install(s: Option<&'static IconSet>) {
    USB_ICONS.set(s);
}

impl IconSet {
    /// 9.0.23 `icons_load`·`badges_load`: `\Icons\이름.png`(64×64 까지, 없으면 `\Icons\이름.txt` 16×16 `#` 그림)와 `\Icons\BADGE_<세대>.png`(512×96 까지)를 읽는다.
    /// `rd(경로, 버퍼)` = 파일 읽기(없거나 버퍼보다 크면 `None`), `file` = 파일 버퍼([`crate::pngdec::FILE_MAX`]), `idat`·`raw` = 해독 작업 자리.
    /// `px` = [`ICON_STORE`] 바이트, `badge` = [`BADGE_STORE`] 바이트.
    #[allow(clippy::too_many_arguments)]
    pub fn load(
        px: &'static mut [u8],
        badge: &'static mut [u8],
        rd: &mut dyn FnMut(&str, &mut [u8]) -> Option<usize>,
        file: &mut [u8],
        idat: &mut [u8],
        raw: &mut [u8],
    ) -> Self {
        let (mut w, mut h, mut kind) = ([0u8; ICON_COUNT], [0u8; ICON_COUNT], [0u8; ICON_COUNT]);
        let mut path = [0u8; 64];
        let fmax = crate::pngdec::FILE_MAX.min(file.len());
        let mk = |path: &mut [u8; 64], parts: &[&str]| -> usize {
            let mut n = 0;
            for p in parts {
                for &b in p.as_bytes() {
                    if n < path.len() {
                        path[n] = b;
                        n += 1;
                    }
                }
            }
            n
        };
        for i in 0..ICON_COUNT {
            let dst = &mut px[i * ICO_BYTES..(i + 1) * ICO_BYTES];
            let n = mk(&mut path, &["\\Icons\\", NAMES[i], ".png"]);
            let p = core::str::from_utf8(&path[..n]).unwrap_or("");
            if let Some(len) = rd(p, &mut file[..fmax])
                && let Some((iw, ih, mono)) =
                    crate::pngdec::load_rgba(&file[..len], dst, ICO_MAX, ICO_MAX, idat, raw)
            {
                w[i] = iw as u8;
                h[i] = ih as u8;
                kind[i] = if mono { 1 } else { 2 };
                continue;
            }
            // 16 줄 × 16 글자, '#' = 그림 (9.0.23: 1 KiB 버퍼)
            let n = mk(&mut path, &["\\Icons\\", NAMES[i], ".txt"]);
            let p = core::str::from_utf8(&path[..n]).unwrap_or("");
            let fl = file.len().min(1023);
            let Some(len) = rd(p, &mut file[..fl]).filter(|&l| l > 0) else {
                continue;
            };
            dst[..16 * 16 * 4].fill(0);
            let (mut row, mut col) = (0usize, 0usize);
            for &c in &file[..len] {
                if row >= 16 {
                    break;
                }
                match c {
                    b'\n' => {
                        if col != 0 {
                            row += 1;
                            col = 0;
                        }
                    }
                    b'\r' => {}
                    _ => {
                        if col < 16 {
                            if c == b'#' {
                                dst[(row * 16 + col) * 4 + 3] = 255;
                            }
                            col += 1;
                        }
                    }
                }
            }
            if col != 0 && row < 16 {
                row += 1;
            }
            if row == 16 {
                w[i] = 16;
                h[i] = 16;
                kind[i] = 1;
            }
        }
        let (mut bw, mut bh) = ([0u16; 4], [0u16; 4]);
        for g in 0..4 {
            let dst = &mut badge[g * BADGE_BYTES..(g + 1) * BADGE_BYTES];
            let n = mk(&mut path, &["\\Icons\\BADGE_", BADGE_NAMES[g], ".png"]);
            let p = core::str::from_utf8(&path[..n]).unwrap_or("");
            if let Some(len) = rd(p, &mut file[..fmax])
                && let Some((iw, ih, _)) =
                    crate::pngdec::load_rgba(&file[..len], dst, BADGE_PW, BADGE_PH, idat, raw)
            {
                bw[g] = iw as u16;
                bh[g] = ih as u16;
            }
        }
        Self {
            px,
            w,
            h,
            kind,
            badge,
            bw,
            bh,
        }
    }

    /// 바꿔 쓴 아이콘 수·배지 수
    pub fn count(&self) -> (usize, usize) {
        (
            self.kind.iter().filter(|&&k| k != 0).count(),
            self.bw.iter().filter(|&&w| w != 0).count(),
        )
    }
}

/// 9.0.23 `draw_rgba_scaled`: RGBA 그림(`sw`×`sh`)을 `dw`×`dh` 로 줄여(면적 평균) `bg` 위에 섞어 그림. `mono` 면 알파를 모양으로 보고 `col` 색.
/// `dim`: 0 그대로, 1 반쯤 흐리게(55%), 2 많이 흐리게(30%)
#[allow(clippy::too_many_arguments)]
pub fn draw_rgba_scaled(
    cv: &mut Canvas<'_>,
    x: u32,
    y: u32,
    dw: u32,
    dh: u32,
    px: &[u8],
    sw: u32,
    sh: u32,
    mono: bool,
    col: [u8; 3],
    bg: [u8; 3],
    dim: u8,
) {
    if sw == 0 || sh == 0 || px.len() < (sw * sh * 4) as usize {
        return;
    }
    for oy in 0..dh {
        for ox in 0..dw {
            cv.fill_rect(x + ox, y + oy, 1, 1, rgba_scaled_px(px, (sw, sh), (dw, dh), (ox, oy), mono, col, bg, dim));
        }
    }
}

/// [`draw_rgba_scaled`] 의 점 하나 (`0x00RRGGBB`): 늘리거나 줄인 그림의 (`ox`, `oy`) 점. 그림을 미리 늘려 두는 곳(MIDI 전면창)도 같은 셈을 써서 같은 색이 나온다.
/// `px` 는 `sw`×`sh`×4 바이트 이상이어야 한다
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn rgba_scaled_px(px: &[u8], (sw, sh): (u32, u32), (dw, dh): (u32, u32), (ox, oy): (u32, u32), mono: bool, col: [u8; 3], bg: [u8; 3], dim: u8) -> u32 {
    let sy0 = oy * sh / dh;
    let mut sy1 = (oy + 1) * sh / dh;
    if sy1 <= sy0 {
        sy1 = sy0 + 1;
    }
    let sx0 = ox * sw / dw;
    let mut sx1 = (ox + 1) * sw / dw;
    if sx1 <= sx0 {
        sx1 = sx0 + 1;
    }
    let (mut t, mut n) = ([0u32; 4], 0u32);
    for sy in sy0..sy1 {
        for sx in sx0..sx1 {
            let q = ((sy * sw + sx) * 4) as usize;
            let a = u32::from(px[q + 3]);
            t[0] += u32::from(px[q]) * a;
            t[1] += u32::from(px[q + 1]) * a;
            t[2] += u32::from(px[q + 2]) * a;
            t[3] += a;
            n += 1;
        }
    }
    let mut a = t[3] / n;
    if dim != 0 {
        a = a * if dim == 1 { 55 } else { 30 } / 100;
    }
    let mut c = [0u8; 3];
    for ch in 0..3 {
        let fg = if mono { u32::from(col[ch]) } else { t[ch].checked_div(t[3]).unwrap_or(0) };
        c[ch] = ((u32::from(bg[ch]) * (255 - a) + fg * a) / 255) as u8;
    }
    rgb(c)
}

/// 9.0.23 `draw_icon_hd`: 아이콘 `icon` 을 `sz`×`sz` 로 (면적 평균으로 줄임). `main` = 바탕 그림 색, `acc` = 강조 그림 색, `bg` = 그 자리 바탕.
/// USB `Icons\` 에 그 그림이 있으면 그것(색 그림은 꺼진 상태 흐리게, 모양 그림은 상태 색), 없으면 본체 그림.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon(
    cv: &mut Canvas<'_>,
    x: u32,
    y: u32,
    sz: u32,
    icon: usize,
    main: [u8; 3],
    acc: [u8; 3],
    bg: [u8; 3],
) {
    draw_icon_with(USB_ICONS.get(), cv, x, y, sz, icon, main, acc, bg);
}

#[allow(clippy::too_many_arguments)]
fn draw_icon_with(
    usb: Option<&IconSet>,
    cv: &mut Canvas<'_>,
    x: u32,
    y: u32,
    sz: u32,
    icon: usize,
    main: [u8; 3],
    acc: [u8; 3],
    bg: [u8; 3],
) {
    if icon >= ICON_COUNT || sz == 0 {
        return;
    }
    if let Some(s) = usb
        && s.kind[icon] != 0
    {
        let dim = if main == col::FAINT {
            2
        } else if main == col::MUTED {
            1
        } else {
            0
        };
        let mono = s.kind[icon] == 1;
        let p = &s.px[icon * ICO_BYTES..(icon + 1) * ICO_BYTES];
        draw_rgba_scaled(
            cv,
            x,
            y,
            sz,
            sz,
            p,
            u32::from(s.w[icon]),
            u32::from(s.h[icon]),
            mono,
            main,
            bg,
            if mono { 0 } else { dim },
        );
        return;
    }
    let l0 = &ICONS[icon * 2 * 1152..(icon * 2 + 1) * 1152];
    let l1 = &ICONS[(icon * 2 + 1) * 1152..(icon * 2 + 2) * 1152];
    for oy in 0..sz {
        let sy0 = oy * 48 / sz;
        let mut sy1 = (oy + 1) * 48 / sz;
        if sy1 <= sy0 {
            sy1 = sy0 + 1;
        }
        for ox in 0..sz {
            let sx0 = ox * 48 / sz;
            let mut sx1 = (ox + 1) * 48 / sz;
            if sx1 <= sx0 {
                sx1 = sx0 + 1;
            }
            let (mut am, mut aa, mut n) = (0u32, 0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = (sy * 48 + sx) as usize;
                    let sh = (i & 1) * 4;
                    am += u32::from((l0[i >> 1] >> sh) & 15);
                    aa += u32::from((l1[i >> 1] >> sh) & 15);
                    n += 1;
                }
            }
            let d = n * 15;
            let mut c = [0u8; 3];
            for ch in 0..3 {
                let v = (u32::from(bg[ch]) * (d - am) + u32::from(main[ch]) * am) / d;
                c[ch] = ((v * (d - aa) + u32::from(acc[ch]) * aa) / d) as u8;
            }
            cv.fill_rect(x + ox, y + oy, 1, 1, rgb(c));
        }
    }
}

/// 기종 세대 배지 크기 (폭, 높이 48) — 세대 0 MSX, 1 MSX2, 2 MSX2+, 3 turbo R. USB `Icons\BADGE_*.png` 가 있으면 그 그림 크기
pub fn badge_size(era: usize) -> (u32, u32) {
    badge_size_with(USB_ICONS.get(), era)
}

fn badge_size_with(usb: Option<&IconSet>, era: usize) -> (u32, u32) {
    let g = era.min(3);
    if let Some(s) = usb
        && s.bw[g] != 0
    {
        return (u32::from(s.bw[g]), u32::from(s.bh[g]));
    }
    let (w, h, _) = badge_rec(era);
    (w, h)
}

/// 9.0.23 `badge_fit`: 높이 `th` 이하·폭 `w` 이하로 맞춘 배지 크기 (폭, 높이). 높이가 10 보다 작으면 `None`
pub fn badge_fit(era: usize, w: u32, th: u32) -> Option<(u32, u32)> {
    let (bw, bh) = badge_size(era);
    if bw == 0 || bh == 0 {
        return None;
    }
    let mut h = th.min(bh);
    if bw * h / bh > w {
        h = w * bh / bw;
    }
    (h >= 10).then_some((bw * h / bh, h))
}

fn badge_rec(era: usize) -> (u32, u32, &'static [u8]) {
    let mut p = 0usize;
    for g in 0.. {
        if p + 8 > BADGES.len() {
            break;
        }
        let w = u32::from(u16::from_le_bytes([BADGES[p], BADGES[p + 1]]));
        let h = u32::from(u16::from_le_bytes([BADGES[p + 2], BADGES[p + 3]]));
        let n = u32::from_le_bytes([BADGES[p + 4], BADGES[p + 5], BADGES[p + 6], BADGES[p + 7]])
            as usize;
        let d = &BADGES[p + 8..p + 8 + n];
        if g == era.min(3) {
            return (w, h, d);
        }
        p += 8 + n;
    }
    (0, 0, &[])
}

/// 9.0.23 `draw_badge_at`: 배지를 `bw`×`bh` 로 줄여 카드 색 위에 그린다 (줄마다 [개수 R G B] 묶음을 풀어 면적 평균).
/// USB `Icons\BADGE_*.png` 가 있으면 그 그림을 카드 색 위에 섞어 그림.
pub fn draw_badge(cv: &mut Canvas<'_>, x: u32, y: u32, bw: u32, bh: u32, era: usize) {
    draw_badge_with(USB_ICONS.get(), cv, x, y, bw, bh, era);
}

#[allow(clippy::too_many_arguments)]
fn draw_badge_with(
    usb: Option<&IconSet>,
    cv: &mut Canvas<'_>,
    x: u32,
    y: u32,
    bw: u32,
    bh: u32,
    era: usize,
) {
    let g = era.min(3);
    if let Some(s) = usb
        && s.bw[g] != 0
    {
        let p = &s.badge[g * BADGE_BYTES..(g + 1) * BADGE_BYTES];
        draw_rgba_scaled(
            cv,
            x,
            y,
            bw,
            bh,
            p,
            u32::from(s.bw[g]),
            u32::from(s.bh[g]),
            false,
            [0; 3],
            col::CARD,
            0,
        );
        return;
    }
    let (w, h, rle) = badge_rec(era);
    if w == 0 || w > 256 || h > 48 || bw == 0 || bh == 0 {
        return;
    }
    let mut src = [0u8; 48 * 256 * 3];
    let mut p = 0usize;
    for r in 0..h as usize {
        let mut c = 0usize;
        while c < w as usize {
            let Some(&n) = rle.get(p) else { return };
            let px = [
                rle.get(p + 1).copied().unwrap_or(0),
                rle.get(p + 2).copied().unwrap_or(0),
                rle.get(p + 3).copied().unwrap_or(0),
            ];
            for _ in 0..n {
                if c < w as usize {
                    let o = (r * w as usize + c) * 3;
                    src[o..o + 3].copy_from_slice(&px);
                    c += 1;
                }
            }
            p += 4;
        }
    }
    for oy in 0..bh {
        let sy0 = oy * h / bh;
        let mut sy1 = (oy + 1) * h / bh;
        if sy1 <= sy0 {
            sy1 = sy0 + 1;
        }
        for ox in 0..bw {
            let sx0 = ox * w / bw;
            let mut sx1 = (ox + 1) * w / bw;
            if sx1 <= sx0 {
                sx1 = sx0 + 1;
            }
            let (mut t, mut n) = ([0u32; 3], 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let o = ((sy * w + sx) * 3) as usize;
                    for k in 0..3 {
                        t[k] += u32::from(src[o + k]);
                    }
                    n += 1;
                }
            }
            let c = [(t[0] / n) as u8, (t[1] / n) as u8, (t[2] / n) as u8];
            cv.fill_rect(x + ox, y + oy, 1, 1, rgb(c));
        }
    }
}

/// 9.0.23 `ui_rrect`: 둥근 사각형 (반지름 `r`)
pub fn rrect(cv: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, r: u32, c: [u8; 3]) {
    if w == 0 || h == 0 {
        return;
    }
    let mut r = r;
    if r * 2 > h {
        r = h / 2;
    }
    if r * 2 > w {
        r = w / 2;
    }
    for i in 0..r {
        let dy = r - i;
        let mut inn = r;
        for k in (0..=r).rev() {
            if k * k + dy * dy <= r * r + r {
                inn = r - k;
                break;
            }
        }
        fill(cv, x + inn, y + i, w - 2 * inn, 1, c);
        fill(cv, x + inn, y + h - 1 - i, w - 2 * inn, 1, c);
    }
    fill(cv, x, y + r, w, h - 2 * r, c);
}

/// 9.0.23 `ui_rframe`: 선 색 `line` 의 둥근 틀 + 안쪽 `fill`
#[allow(clippy::too_many_arguments)]
pub fn rframe(
    cv: &mut Canvas<'_>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    r: u32,
    line: [u8; 3],
    fillc: [u8; 3],
    s: u32,
) {
    rrect(cv, x, y, w, h, r, line);
    if w > 2 * s && h > 2 * s {
        rrect(
            cv,
            x + s,
            y + s,
            w - 2 * s,
            h - 2 * s,
            r.saturating_sub(s),
            fillc,
        );
    }
}

/// 장치 칸 번호 (9.0.23 `MP_*` 중 껍데기가 보이는 것)
pub mod mp {
    pub const DISKA: usize = 0;
    pub const DISKB: usize = 1;
    pub const TAPE: usize = 2;
    pub const HD: usize = 3;
    pub const PRINTER: usize = 4;
    pub const N: usize = 5;
}

/// 장치 하나: 있나·쓰는 중인가
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Media {
    pub present: bool,
    pub busy: bool,
}

/// 프레임마다 기계에서 모아 주는 값
#[derive(Clone, Copy, Debug, Default)]
pub struct StatusIn {
    /// 지금 시각 (ms)
    pub now: u32,
    /// 메뉴·대화 창이 열렸거나 일시 정지·정지 중 (9.0.23 `ui_active() || run_state != RUN_ON`)
    pub ui: bool,
    /// 일반 롬 카트리지 게임 실행 중 (9.0.23 `status_rom_game` — 아무것도 안 보임)
    pub rom_game: bool,
    pub caps: bool,
    pub kana: bool,
    /// KANA 대신 "한글" (일본 기종이 아님)
    pub hangul: bool,
    /// 디스크 A·B, 카세트(`busy` = 모터), 하드, 프린터(`present` = 켬, `busy` = 인쇄 중)
    pub media: [Media; mp::N],
    /// 카트리지 칸 (`present`)
    pub carts: [bool; 8],
    /// 채널별 최대 진폭 (이번 프레임)
    pub lvl: [u16; Ch::N],
    /// 이 기종에 있는 음원
    pub present: [bool; Ch::N],
    /// 믹서에서 끈 음원
    pub mute: [bool; Ch::N],
    /// V9990 이 화면을 내보내는 중
    pub v9: bool,
    /// 소리 저장·영상 녹화 중이면 지난 초
    pub rec: Option<u32>,
    pub vrec: Option<u32>,
    /// CPU 가 R800 (9.0.23 `ms_alt[MS_CPU]`)
    pub r800: bool,
    /// turbo R 기종 (S1990 — CPU 아이콘 신호에 들어감)
    pub turbo_r: bool,
    /// 네트워크 카트리지가 연결됨 (주소를 받음 — 9.0.23 `ms_st[MS_NET] == SS_ON && uefi_net_online()`)
    pub net_on: bool,
    /// 네트워크 카드가 실행한 명령 수 (9.0.23 `netcard_act` — 바뀌면 "쓰는 중")
    pub net_act: u32,
    /// 가상 하드(X86MSX VHD)가 지금까지 처리한 요청 수 — 바뀌면 하드를 "읽고 쓰는 중" (이미지 하드의 `busy` 와 같은 일을 가상 하드 폴더에도)
    pub hd_ops: u32,
}

/// 그림 칸 위치 (`Screen` 에서)
#[derive(Clone, Copy, Debug, Default)]
pub struct Geo {
    pub w: u32,
    pub h: u32,
    pub x0: u32,
    pub out_w: u32,
    /// 위 기준선 (MSX 그림 위, 메뉴 막대가 있으면 그 아래)
    pub top: u32,
    /// 아래 기준선 (`Screen::pic_bottom`)
    pub bottom: u32,
    /// 글꼴 배율
    pub sc: u32,
}

/// 그린 사각형 `(x0, y0, x1, y1)`
pub type Rect = (u32, u32, u32, u32);

/// USB 메모리 표시등 칩의 크기 `(폭, 높이)` — 그림자 포함. `s` = 배율
pub fn usb_led_size(s: u32, f: &Font) -> (u32, u32) {
    let s = s.max(1);
    let h = f.height * s + 8 * s;
    let w = 8 * s + f.height * s + 6 * s + f.text_width("USB") * s + 12 * s;
    (w + 2 * s, h + 3 * s)
}

/// USB 메모리 표시등 칩의 자리 `(x, y, 폭, 높이)`: 화면 오른쪽 아래 끝 (오른쪽 상태 아이콘과 같은 오른쪽 끝선, 그 아래)
pub fn usb_led_place(w: u32, h: u32, s: u32, f: &Font) -> Option<(u32, u32, u32, u32)> {
    let s = s.max(1);
    let (cw, ch) = usb_led_size(s, f);
    let pad = 8 * s;
    (w >= cw + pad && h >= ch + pad).then(|| (w - pad - cw, h - pad - ch, cw, ch))
}

/// 오른쪽 상태 아이콘의 아래 기준선: 표시등 칩 자리 위로 비킨다
fn right_bottom(g: &Geo, f: &Font, s: u32) -> u32 {
    match usb_led_place(g.w, g.h, s, f) {
        Some((_, y, _, _)) => g.bottom.min(y.saturating_sub(6 * s + 3 * s)),
        None => g.bottom,
    }
}

/// 두 색을 `pct_a` % : (100 - `pct_a`) % 로 섞음
fn mix(a: [u8; 3], b: [u8; 3], pct_a: u32) -> [u8; 3] {
    let m = |x: u8, y: u8| ((u32::from(x) * pct_a + u32::from(y) * (100 - pct_a)) / 100) as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// USB 메모리 표시등 칩을 (0, 0) 에 그린다 (크기는 [`usb_led_size`]): 상태 아이콘과 같은 둥근 칩 안에 빛나는 불 + "USB".
/// 읽기 = 초록, 쓰기(`write`) = 빨강
pub fn draw_usb_led(cv: &mut Canvas<'_>, s: u32, f: &Font, write: bool) {
    let s = s.max(1);
    let (w, h) = usb_led_size(s, f);
    let (w, h) = (w - 2 * s, h - 3 * s);
    let led = if write { col::BAD } else { col::OK };
    rrect(cv, 2 * s, 3 * s, w, h, h / 2, col::SHADOW);
    rframe(cv, 0, 0, w, h, h / 2, mix(led, col::CARD, 70), col::CARD, s);
    // 불: 바깥 번짐 → 불 → 위쪽 빛 반사
    let d = f.height * s;
    let (dx, dy) = (8 * s, (h - d) / 2);
    rrect(cv, dx, dy, d, d, d / 2, mix(led, col::CARD, 35));
    let c = d.saturating_sub(4 * s).max(2);
    let (cx, cy) = (dx + (d - c) / 2, dy + (d - c) / 2);
    rrect(cv, cx, cy, c, c, c / 2, led);
    let hl = (c * 2 / 5).max(1);
    rrect(
        cv,
        cx + c / 6,
        cy + c / 6,
        hl,
        hl,
        hl / 2,
        mix([255, 255, 255], led, 60),
    );
    cv.text_s(
        f,
        dx + d + 6 * s,
        (h - f.height * s) / 2,
        "USB",
        rgb(led),
        None,
        s,
    );
}

fn union(a: Option<Rect>, r: Rect) -> Option<Rect> {
    Some(match a {
        None => r,
        Some(o) => (o.0.min(r.0), o.1.min(r.1), o.2.max(r.2), o.3.max(r.3)),
    })
}

/// 일본 기종인가 (9.0.23 `machine_japanese`: 이름에 제조사 글자가 있으면 — KANA, 그 밖은 "한글")
pub fn machine_japanese(name: &str) -> bool {
    const JP: [&str; 17] = [
        "Japan",
        "Panasonic",
        "Sony",
        "National",
        "Sanyo",
        "Toshiba",
        "Canon",
        "Casio",
        "Yamaha",
        "Victor",
        "JVC",
        "Mitsubishi",
        "Fujitsu",
        "Hitachi",
        "Pioneer",
        "Kyocera",
        "turbo",
    ];
    let n = name.as_bytes();
    JP.iter().any(|j| {
        let j = j.as_bytes();
        n.windows(j.len()).any(|w| w.eq_ignore_ascii_case(j))
    })
}

/// 음원 채널 → 아이콘 (9.0.23 `mix_icon`: 모르는 새 칩 = 일반 음원 그림)
pub fn ch_icon(c: Ch) -> usize {
    match c {
        Ch::Psg => ic::PSG,
        Ch::Scc => ic::SCC,
        Ch::Mm => ic::MM,
        Ch::Ma => ic::MA,
        Ch::Pcm | Ch::Mmx => ic::PCM,
        Ch::Ms => ic::MS,
        Ch::Sfg => ic::OPP,
        Ch::Yamanooto | Ch::Mfr => ic::SCC,
        Ch::Joyrex => ic::JOYREX,
        Ch::Dual => ic::DUALPSG,
        Ch::Midi => ic::SOFTMIDI,
        Ch::Io => ic::FDD,
        _ => ic::ETC,
    }
}

/// 음원 칩 글자 (9.0.23 `snd_icon_label` — 본체 표의 짧은 이름)
pub fn ch_label(c: Ch) -> &'static str {
    match c {
        Ch::Ms => "Moons",
        Ch::Midi => "MIDI",
        Ch::Yamanooto => "Yamanooto",
        Ch::Mfr => "MFR",
        _ => c.key(),
    }
}

/// 작은 단추가 일 뒤에 남아 있는 시간 (2026-12-06 시안: 3 초)
const HOLD_MS: u32 = 3000;
/// PSG 는 이만큼 이어서 소리가 나야 셈 — BEEP·키 누름 소리처럼 짧은 소리는 소리 단추를 띄우지 않음 (마스터님 2026-12-06)
const PSG_MIN_MS: u32 = 500;

/// 게임 중 작은 단추 차례 ([`MEDIA_ICONS`] 와 같음)
pub mod bt {
    pub const CART: usize = 0;
    pub const DISK: usize = 1;
    pub const TAPE: usize = 2;
    pub const HD: usize = 3;
    pub const SOUND: usize = 4;
    /// PSG·MIDI 는 소리가 날 때만 따로 뜨는 단추 (F10 레일 상태판에는 없음)
    pub const PSG: usize = 5;
    pub const MIDI: usize = 6;
    pub const N: usize = 7;
}

/// 음원 채널이 속한 소리 단추: PSG 계(PSG·듀얼 PSG) · MIDI 계(MIDI) · 나머지 음원은 SOUND. 키 소리는 없음
fn snd_btn(c: Ch) -> Option<usize> {
    match c {
        Ch::Key | Ch::Io => None,
        Ch::Psg | Ch::Dual => Some(bt::PSG),
        Ch::Midi => Some(bt::MIDI),
        _ => Some(bt::SOUND),
    }
}

/// 소리 단추가 "소리 남"으로 보는 가장 작은 계기 값 (16 비트 진폭 64 ≈ −54 dB). 그 아래(합성기의 미세한 꼬리·잡음)는 조용함으로 본다
const SND_MIN_LVL: u16 = 64;
/// 소리·디스크·테이프·하드 단추는 동작하는 동안만 보인다 (끊긴 뒤 이만큼만 남음 — 깜박임 막기)
const SND_HOLD_MS: u32 = 400;
/// 동작 중 반짝임 한 칸 (이 시간마다 켜짐 ↔ 꺼짐)
const BLINK_MS: u32 = 200;

/// 상태 그림 (24 칸 선분, [`bt`] 차례: 카트리지·디스크·테이프·하드·소리) — F10 레일 상태판과 게임 중 작은 단추가 같이 씀
pub(crate) const MEDIA_ICONS: [&[[i32; 4]]; bt::N] = [
    &[
        [6, 3, 18, 3],
        [18, 3, 18, 21],
        [18, 21, 6, 21],
        [6, 21, 6, 3],
        [9, 7, 15, 7],
        [15, 7, 15, 12],
        [15, 12, 9, 12],
        [9, 12, 9, 7],
    ],
    &[
        [4, 4, 17, 4],
        [17, 4, 20, 7],
        [20, 7, 20, 20],
        [20, 20, 4, 20],
        [4, 20, 4, 4],
        [8, 4, 8, 9],
        [8, 9, 15, 9],
        [15, 9, 15, 4],
    ],
    &[
        [3, 6, 21, 6],
        [21, 6, 21, 18],
        [21, 18, 3, 18],
        [3, 18, 3, 6],
        [8, 10, 8, 14],
        [16, 10, 16, 14],
        [8, 12, 16, 12],
    ],
    &[
        [3, 6, 21, 6],
        [21, 6, 21, 18],
        [21, 18, 3, 18],
        [3, 18, 3, 6],
        [7, 12, 12, 12],
        [16, 12, 18, 12],
    ],
    &[
        [9, 18, 9, 5],
        [9, 5, 19, 3],
        [19, 3, 19, 15],
        [5, 18, 9, 18],
        [15, 15, 19, 15],
    ],
    // PSG: 네모파
    &[
        [2, 17, 2, 7],
        [2, 7, 8, 7],
        [8, 7, 8, 17],
        [8, 17, 14, 17],
        [14, 17, 14, 7],
        [14, 7, 20, 7],
        [20, 7, 20, 17],
        [20, 17, 22, 17],
    ],
    // MIDI: 건반
    &[
        [3, 6, 21, 6],
        [21, 6, 21, 18],
        [21, 18, 3, 18],
        [3, 18, 3, 6],
        [9, 6, 9, 18],
        [15, 6, 15, 18],
        [7, 6, 7, 12],
        [11, 6, 11, 12],
        [13, 6, 13, 12],
        [17, 6, 17, 12],
    ],
];

/// 상태 표시: 숨김/계속 보이기, 마지막 활동 시각, 지금 보이는 것
#[derive(Clone, Debug)]
pub struct Status {
    /// F6 으로 모두 숨김
    pub off: bool,
    /// MIDI 전면창이 떠 있는 동안 잠깐 숨김 (사용자 설정 `off` 와 따로 — 마스터님 2026-12-13)
    pub hide: bool,
    /// 3 초 제한 없이 계속 보이기 (`IconsAlways`)
    pub always: bool,
    snd_evt: [u32; Ch::N],
    md_act: [u32; mp::N],
    caps_act: u32,
    kana_act: u32,
    caps_prev: bool,
    kana_prev: bool,
    /// 지난 프레임의 [`StatusIn::hd_ops`]
    hd_ops_prev: u32,
    /// PSG 소리가 쌓인 시간 (나면 늘고, 조용하면 절반 빠르기로 줄어듦)
    psg_ms: u32,
    /// 지난 `tick` 시각
    last_now: u32,
    sig: u64,
    left: Option<Rect>,
    right: Option<Rect>,
    /// 이 화면 여백 판(`Screen::margin_epoch`)에 그렸다
    pub drawn_epoch: u32,
    vis: Vis,
    ex: Ex,
}

#[derive(Clone, Copy, Debug, Default)]
struct Vis {
    caps: bool,
    kana: bool,
    /// 작은 단추 ([`bt`] 차례)
    btn: [bool; bt::N],
    /// 단추 불: 0 = 없음, 1 = 초록(꽂힘), 2 = 호박(읽고 쓰는 중)
    dot: [u8; bt::N],
    /// 동작 중 반짝임의 지금 모습 (켜짐 = 호박)
    blink: bool,
}

/// 소리 막대 상태
#[derive(Clone, Copy, Debug)]
struct Ex {
    /// 채널별 계기 0~1000 (9.0.23 `mix_meter`: 오르면 즉시, 내릴 때 ×7/8)
    meter: [i32; Ch::N],
    /// 소리 단추 안 막대 자리 (x, y, 칸 간격, 칸 폭, 높이)
    bar: Option<(u32, u32, u32, u32, u32)>,
    /// 막대에 켜 둔 칸 수 (-1 = 아직 안 그림)
    lit: i8,
}

const EX0: Ex = Ex {
    meter: [0; Ch::N],
    bar: None,
    lit: -1,
};

/// 작은 단추 색 (F10 레일과 같음)
const BTN_BG: [u8; 3] = [0x1a, 0x1f, 0x46];
const BTN_LINE: [u8; 3] = [0x3d, 0x47, 0x80];
const BTN_SHADOW: [u8; 3] = [0x11, 0x12, 0x2c];
const GREEN: [u8; 3] = [0x3f, 0xd3, 0x9a];
const OFF: [u8; 3] = [0x3a, 0x40, 0x70];

/// F6 으로 바뀐 뒤 안내할 글 (9.0.23 `S_ICONS_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconsMode {
    On,
    Always,
    Off,
}

impl Status {
    pub const fn new(always: bool) -> Self {
        Self {
            off: false,
            hide: false,
            always,
            snd_evt: [0; Ch::N],
            md_act: [0; mp::N],
            caps_act: 0,
            kana_act: 0,
            caps_prev: false,
            kana_prev: false,
            hd_ops_prev: 0,
            psg_ms: 0,
            last_now: 0,
            sig: 0,
            left: None,
            right: None,
            drawn_epoch: u32::MAX,
            vis: Vis {
                caps: false,
                kana: false,
                btn: [false; bt::N],
                dot: [0; bt::N],
                blink: false,
            },
            ex: EX0,
        }
    }

    pub fn mode(&self) -> IconsMode {
        if self.off {
            IconsMode::Off
        } else if self.always {
            IconsMode::Always
        } else {
            IconsMode::On
        }
    }

    /// F6 (9.0.23 `A_ICONS_TOGGLE`): 보이기(3 초) → 계속 보이기 → 숨기기 → 보이기
    pub fn toggle(&mut self) -> IconsMode {
        if self.off {
            self.off = false;
            self.always = false;
        } else if !self.always {
            self.always = true;
        } else {
            self.always = false;
            self.off = true;
        }
        self.sig = u64::MAX; // 다시 그림
        self.mode()
    }

    /// 9.0.23 `status_show_all`
    fn show_all(&self, i: &StatusIn) -> bool {
        self.always || i.ui
    }

    /// 매 프레임: 보일 것을 정하고, 보이는 모습이 바뀌었으면 `true` (여백을 다시 그리고 [`Status::draw`] 를 부른다).
    /// 2026-12-06 시안: 일이 생긴 것(넣음·읽고 씀·소리)만 3 초. 메뉴·창이 열렸거나 멈췄거나 `IconsAlways` 면 있는 것을 모두.
    pub fn tick(&mut self, i: &StatusIn) -> bool {
        let all = self.show_all(i);
        let now = i.now;
        let dt = now.wrapping_sub(self.last_now).min(100);
        self.last_now = now;
        // 메뉴 밖 왼쪽 아이콘(디스크·테이프·하드·소리)은 읽고 쓰는 동안만 보이며 반짝인다 (넣었을 때 3 초 남기기 없음 — 마스터님 2026-12-06)
        let vhd_busy = i.hd_ops != self.hd_ops_prev;
        self.hd_ops_prev = i.hd_ops;
        let mut med = i.media;
        if vhd_busy {
            med[mp::HD].busy = true; // 가상 하드가 요청을 처리했다
        }
        for k in 0..mp::N {
            let m = med[k];
            if m.present && m.busy {
                self.md_act[k] = now.max(1);
            }
        }
        // 오른쪽 CAPS·한글만 3 초: 켜지면 그때부터 3 초 보임 (메뉴가 열렸거나 `IconsAlways` 면 켜진 동안 계속)
        if i.caps && !self.caps_prev {
            self.caps_act = now.max(1);
        }
        if i.kana && !self.kana_prev {
            self.kana_act = now.max(1);
        }
        self.caps_prev = i.caps;
        self.kana_prev = i.kana;
        let recent = |t: u32| t != 0 && now.wrapping_sub(t) < HOLD_MS;
        let op_recent = |t: u32| t != 0 && now.wrapping_sub(t) < SND_HOLD_MS;
        let mut v = Vis::default();
        for (b, ks) in [
            (bt::DISK, &[mp::DISKA, mp::DISKB][..]),
            (bt::TAPE, &[mp::TAPE][..]),
            (bt::HD, &[mp::HD][..]),
        ] {
            let present = ks.iter().any(|&k| med[k].present);
            let busy = ks
                .iter()
                .any(|&k| med[k].present && (med[k].busy || op_recent(self.md_act[k])));
            v.btn[b] = busy || (all && present);
            v.dot[b] = if busy { 2 } else { u8::from(present) };
        }
        // 반짝임: 동작하는 동안 0.2 초마다 켜졌다 꺼졌다 (호박 ↔ 평상)
        v.blink = (now / BLINK_MS).is_multiple_of(2);
        // 소리 (PSG·MIDI·SOUND 단추): 켜 둔 음원이 소리를 내는 동안만. 메뉴가 열렸거나 `IconsAlways` 면 있는 것을 모두
        let (mut snd_any, mut snd_on) = ([false; bt::N], [false; bt::N]);
        for c in Ch::ALL {
            let n = c as usize;
            let Some(b) = snd_btn(c) else { continue };
            if !i.present[n] || i.mute[n] {
                continue;
            }
            snd_any[b] = true;
            // 아주 작은 값(MIDI 합성기의 꺼진 뒤 잔향 꼬리·잡음 등)은 소리로 안 셈 — 끈 뒤에도 MIDI 단추가 남지 않게
            let loud = i.lvl[n] >= SND_MIN_LVL;
            if matches!(c, Ch::Psg) {
                // BEEP·키 누름 소리는 빼고: 이어서 0.5 초 넘게 나야 셈
                self.psg_ms = if loud {
                    (self.psg_ms + dt).min(2 * PSG_MIN_MS)
                } else {
                    self.psg_ms.saturating_sub(dt / 2)
                };
                if loud && self.psg_ms >= PSG_MIN_MS {
                    self.snd_evt[n] = now.max(1);
                }
            } else if loud {
                self.snd_evt[n] = now.max(1);
            }
            snd_on[b] |= self.snd_evt[n] != 0 && now.wrapping_sub(self.snd_evt[n]) < SND_HOLD_MS;
        }
        for b in [bt::SOUND, bt::PSG, bt::MIDI] {
            v.btn[b] = snd_on[b] || (all && snd_any[b]);
            v.dot[b] = u8::from(snd_on[b]) * 2; // 소리가 나는 동안은 호박 테
        }
        // CAPS·한글: 켜졌으면 언제나 (2026-12-06 시안 — 옛 "롬 게임 중엔 숨김"은 X86 MIDI 같은 특수 카트리지도 게임으로 잘못 봄)
        v.caps = i.caps && (all || recent(self.caps_act));
        v.kana = i.kana && (all || recent(self.kana_act));
        if self.off {
            v = Vis::default();
        }
        // LED 계기 (9.0.23 `mix_meter_frame`)
        for (k, mv) in self.ex.meter.iter_mut().enumerate() {
            let t = crate::mixwin::meter_db(u32::from(i.lvl[k]));
            *mv = if t > *mv { t } else { *mv * 7 / 8 };
        }
        self.vis = v;
        let mut s = 0u64;
        let mut bit =
            |b: bool| s = (s << 1) ^ (s >> 63) ^ u64::from(b).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        bit(v.caps);
        bit(v.kana);
        bit(i.hangul);
        for b in 0..bt::N {
            bit(v.btn[b]);
            bit(v.btn[b] && v.dot[b] == 1);
            bit(v.btn[b] && v.dot[b] == 2);
        }
        // 동작 중인 단추가 있으면 반짝임 모습이 바뀔 때마다 다시 그린다 (없으면 반짝임은 서명에 안 넣음 — 불필요한 다시 그리기 없음)
        bit(v.blink && (0..bt::N).any(|b| v.btn[b] && v.dot[b] == 2));
        let s = s
            ^ (u64::from(i.rec.unwrap_or(u32::MAX)) << 20)
            ^ (u64::from(i.vrec.unwrap_or(u32::MAX)) << 40)
            ^ u64::from(i.rec.is_some()) << 7
            ^ (u64::from(self.off) << 3);
        let changed = s != self.sig;
        self.sig = s;
        changed
    }

    /// 지금 그려진 사각형 (지울 때 쓴다)
    pub fn rects(&self) -> [Option<Rect>; 2] {
        [self.left, self.right]
    }

    /// 그린 것을 잊는다 (여백 전체를 다시 그렸을 때 — 지울 필요 없음)
    pub fn forget(&mut self) {
        self.left = None;
        self.right = None;
    }

    /// 2026-12-06 시안: 왼쪽 위 녹화 칩, 왼쪽 아래 작은 단추(디스크·테이프·하드·소리·카트리지), 오른쪽 아래 CAPS·한글.
    /// 그린 사각형 둘(왼쪽·오른쪽)을 돌려준다.
    pub fn draw(
        &mut self,
        cv: &mut Canvas<'_>,
        g: &Geo,
        f: &Font,
        i: &StatusIn,
    ) -> [Option<Rect>; 2] {
        self.left = None;
        self.right = None;
        self.ex.bar = None;
        self.ex.lit = -1;
        if self.off || self.hide {
            return [None, None];
        }
        let s = g.sc.max(1);
        let k = Scale::of(g.w, g.h);
        self.left = draw_rec(cv, g, f, i, s);
        let (pad, gap) = (k.p(8), k.p(7));
        // 단추 크기: 36 (1200 높이 화면에서 54 점), 여백이 좁으면 줄이고 너무 좁으면 안 그림
        let fit = |m: u32| {
            let bs = k.p(36).min(m.saturating_sub(2 * pad));
            (bs >= k.p(16).max(12)).then_some(bs)
        };
        if let Some(bs) = fit(g.x0) {
            let mut y = g.bottom;
            for b in [bt::SOUND, bt::MIDI, bt::PSG, bt::HD, bt::TAPE, bt::DISK] {
                if !self.vis.btn[b] {
                    continue;
                }
                let Some(by) = y.checked_sub(bs).filter(|&by| by >= g.top) else {
                    break;
                };
                self.button(cv, k, i, pad, by, bs, b);
                self.left = union(self.left, (pad, by, pad + bs + k.p(2), by + bs + k.p(3)));
                y = by.saturating_sub(gap);
            }
        }
        let rx = g.x0 + g.out_w;
        if let Some(bs) = fit(g.w.saturating_sub(rx)) {
            let x = g.w - pad - bs;
            let mut y = right_bottom(g, f, s); // 오른쪽 아래 끝은 USB 표시등 자리
            for (on, t) in [
                (self.vis.kana, if i.hangul { "한글" } else { "KANA" }),
                (self.vis.caps, "CAPS"),
            ] {
                if !on {
                    continue;
                }
                let Some(by) = y.checked_sub(bs).filter(|&by| by >= g.top) else {
                    break;
                };
                key_button(cv, k, f, s, x, by, bs, t);
                self.right = union(self.right, (x, by, x + bs + k.p(2), by + bs + k.p(3)));
                y = by.saturating_sub(gap);
            }
        }
        // 그림이 화면 아래 끝까지인 V9990·자체 화면에서는 단추 그림자가 화면 밖으로 나감 → 자름
        let clip = |r: Rect| (r.0, r.1, r.2.min(g.w), r.3.min(g.h));
        (self.left, self.right) = (self.left.map(clip), self.right.map(clip));
        [self.left, self.right]
    }

    /// 작은 단추 하나: 그림 + 오른쪽 위 불(초록 꽂힘·호박 읽고 쓰는 중), 소리는 그림 아래 막대 6 칸
    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        cv: &mut Canvas<'_>,
        k: Scale,
        i: &StatusIn,
        x: u32,
        y: u32,
        bs: u32,
        b: usize,
    ) {
        let p = |v: u32| k.p(v);
        let r = p(9).min(bs / 3);
        rrect(cv, x + p(2), y + p(3), bs, bs, r, BTN_SHADOW);
        let busy = self.vis.dot[b] == 2 && self.vis.blink; // 동작 중에는 호박 ↔ 평상이 번갈아 반짝
        boxed(
            cv,
            x,
            y,
            bs,
            bs,
            r,
            k.line(),
            if busy { ACC } else { BTN_LINE },
            BTN_BG,
        );
        let fg = if busy { ACC } else { TEXT };
        if b == bt::SOUND {
            let isz = bs / 2;
            let step = (bs * 2 / 3 / 6).max(2);
            let sw = step - (step / 4).max(1);
            let mh = (bs / 12).max(2);
            let top = y + (bs - (isz + p(3) + mh)) / 2;
            icon(cv, x + (bs - isz) / 2, top, isz, MEDIA_ICONS[b], fg);
            let mx = x + (bs - (5 * step + sw)) / 2;
            self.ex.bar = Some((mx, top + isz + p(3), step, sw, mh));
            self.ex.lit = -1;
            self.draw_bar(cv, i);
            return;
        }
        let isz = bs * 17 / 30;
        icon(
            cv,
            x + (bs - isz) / 2,
            y + (bs - isz) / 2,
            isz,
            MEDIA_ICONS[b],
            fg,
        );
        let col = match self.vis.dot[b] {
            0 => return,
            1 => GREEN,
            _ => ACC,
        };
        let d = (bs / 8).max(3);
        let (dx, dy) = (x + bs - d - p(5), y + p(5));
        let gl = (d / 3).max(1);
        rrect(
            cv,
            dx - gl,
            dy - gl,
            d + 2 * gl,
            d + 2 * gl,
            (d + 2 * gl) / 2,
            mix(col, BTN_BG, 30),
        );
        rrect(cv, dx, dy, d, d, d / 2, col);
    }

    /// 켜 둔 음원 가운데 가장 큰 계기 → 막대 칸 수 (0~6)
    fn snd_lit(&self, i: &StatusIn) -> i8 {
        let mut mv = 0;
        for c in Ch::ALL {
            let n = c as usize;
            if snd_btn(c) == Some(bt::SOUND) && i.present[n] && !i.mute[n] {
                mv = mv.max(self.ex.meter[n]);
            }
        }
        ((mv * 6 + 999) / 1000).clamp(0, 6) as i8
    }

    /// 소리 막대 (초록, 끝 칸은 호박, 꺼진 칸은 흐림): 바뀌었을 때만. 그렸으면 사각형
    fn draw_bar(&mut self, cv: &mut Canvas<'_>, i: &StatusIn) -> Option<Rect> {
        let (x, y, step, sw, h) = self.ex.bar?;
        let lit = self.snd_lit(i);
        if lit == self.ex.lit {
            return None;
        }
        self.ex.lit = lit;
        for n in 0..6i8 {
            let col = if n >= lit {
                OFF
            } else if n >= 5 {
                ACC
            } else {
                GREEN
            };
            fill(cv, x + n as u32 * step, y, sw, h, col);
        }
        Some((x, y, x + 5 * step + sw, y + h))
    }

    /// 매 프레임: 단추를 다시 그리지 않을 때 바뀐 소리 막대만 다시 그린다. 그린 곳을 덮는 사각형
    pub fn meters(&mut self, cv: &mut Canvas<'_>, i: &StatusIn) -> Option<Rect> {
        self.draw_bar(cv, i)
    }
}

/// 왼쪽 위 녹화 칩 (소리 저장·영상 녹화 중 빨간 칩과 지난 시간)
fn draw_rec(cv: &mut Canvas<'_>, g: &Geo, f: &Font, i: &StatusIn, s: u32) -> Option<Rect> {
    let pad = 8 * s;
    let lw = g.x0.saturating_sub(2 * pad);
    let chip_h = f.height * s + 8 * s;
    let mut ly = g.top;
    let mut rect: Option<Rect> = None;
    for (secs, name) in [(i.rec, "REC "), (i.vrec, "VIDEO ")] {
        let Some(sec) = secs else { continue };
        let mut t = [0u8; 24];
        let mut n = 0;
        let tm = fmt_ms(sec);
        for b in name.bytes().chain(tm.as_str().bytes()) {
            if n < t.len() {
                t[n] = b;
                n += 1;
            }
        }
        let text = core::str::from_utf8(&t[..n]).unwrap_or("");
        let w = (16 * s + f.text_width(text) * s).min(lw);
        rrect(cv, pad + 2 * s, ly + 3 * s, w, chip_h, 7 * s, col::SHADOW);
        rframe(cv, pad, ly, w, chip_h, 7 * s, col::BAD, col::CARD, s);
        cv.text_s(
            f,
            pad + 8 * s,
            ly + (chip_h.saturating_sub(f.height * s)) / 2,
            text,
            rgb(col::BAD),
            None,
            s,
        );
        rect = union(rect, (pad, ly, pad + w + 2 * s, ly + chip_h + 3 * s));
        ly += chip_h + 5 * s;
    }
    rect
}

/// CAPS·한글 단추 (켜졌을 때만, 호박색 테와 글자)
#[allow(clippy::too_many_arguments)]
fn key_button(cv: &mut Canvas<'_>, k: Scale, f: &Font, s: u32, x: u32, y: u32, bs: u32, t: &str) {
    let r = k.p(9).min(bs / 3);
    rrect(cv, x + k.p(2), y + k.p(3), bs, bs, r, BTN_SHADOW);
    boxed(cv, x, y, bs, bs, r, k.line(), ACC, BTN_BG);
    let room = bs.saturating_sub(k.p(6));
    if crate::uifont::ready() {
        let mut px = k.p(12);
        while px > 6 && crate::uifont::width(Face::Bold, t, px) > room {
            px -= 1;
        }
        let tw = crate::uifont::width(Face::Bold, t, px).min(room);
        crate::uifont::draw(cv, Face::Bold, x + (bs - tw) / 2, y, bs, t, px, ACC, room);
    } else {
        let tw = f.text_width(t) * s;
        cv.text_s(
            f,
            x + bs.saturating_sub(tw) / 2,
            y + bs.saturating_sub(f.height * s) / 2,
            t,
            rgb(ACC),
            None,
            s,
        );
    }
}

/// `m:ss`
fn fmt_ms(sec: u32) -> FmtBuf {
    let mut b = FmtBuf { b: [0; 12], n: 0 };
    let (m, s) = (sec / 60, sec % 60);
    let mut tmp = [0u8; 8];
    let mut t = 0;
    let mut v = m;
    loop {
        tmp[t] = b'0' + (v % 10) as u8;
        t += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    while t > 0 {
        t -= 1;
        b.push(tmp[t]);
    }
    b.push(b':');
    b.push(b'0' + (s / 10) as u8);
    b.push(b'0' + (s % 10) as u8);
    b
}

struct FmtBuf {
    b: [u8; 12],
    n: usize,
}

impl FmtBuf {
    fn push(&mut self, c: u8) {
        if self.n < self.b.len() {
            self.b[self.n] = c;
            self.n += 1;
        }
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}


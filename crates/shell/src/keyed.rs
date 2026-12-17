// made in Kim.T.W. 수정일 : 2026-12-07
//! 키 편집기의 순수한 부분 (S2e-2) — 9.0.23 `kernel/fe_keyed.inc`: MSX 키 이름(`km_names`, 일본식·대우 포함), PC 키 이름,
//! 키 하나의 지금 상태(기본·바꿈). 창·입력은 `main.rs`. 설정 파일 키는 9.0.23 그대로 `KeyRemap`(`settings`).
//! 9.0.23 은 MSX 키보드 그림에서 고르지만 R 은 아직 그림이 없어 **목록**으로 고른다(그림은 뒤).

use crate::keymap::Keymap;

/// MSX 키 이름 (행 0~10 × 비트 0~7, 9.0.23 `km_names`)
pub const MSX_NAMES: [[&str; 8]; 11] = [
    ["0", "1", "2", "3", "4", "5", "6", "7"],
    ["8", "9", "-", "^", "\\", "@", "[", ";"],
    [":", "]", ",", ".", "/", "_", "A", "B"],
    ["C", "D", "E", "F", "G", "H", "I", "J"],
    ["K", "L", "M", "N", "O", "P", "Q", "R"],
    ["S", "T", "U", "V", "W", "X", "Y", "Z"],
    [
        "SHIFT",
        "CTRL",
        "GRAPH",
        "CAPS",
        "CODE (한글/かな)",
        "F1",
        "F2",
        "F3",
    ],
    ["F4", "F5", "ESC", "TAB", "STOP", "BS", "SELECT", "RETURN"],
    ["SPACE", "HOME", "INS", "DEL", "←", "↑", "↓", "→"],
    [
        "Num *", "Num +", "Num /", "Num 0", "Num 1", "Num 2", "Num 3", "Num 4",
    ],
    [
        "Num 5", "Num 6", "Num 7", "Num 8", "Num 9", "Num -", "Num ,", "Num .",
    ],
];

/// MSX 키 코드(1 + 행 × 8 + 비트) → 이름
pub fn msx_name(code: u8) -> &'static str {
    match code {
        0xFF => crate::lang::tr(crate::lang::S::KmNotSent),
        1..=88 => MSX_NAMES[usize::from(code - 1) / 8][usize::from(code - 1) % 8],
        _ => "-",
    }
}

/// PC 키(키 표 번호 = 세트 1, 확장 키는 + 0x80) → 이름 (모르는 키는 `None`)
pub fn pc_name(key: u8) -> Option<&'static str> {
    const ROW1: [&str; 0x0D] = [
        "Esc", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=",
    ];
    Some(match key {
        0x01..=0x0D => ROW1[usize::from(key - 1)],
        0x0E => "Backspace",
        0x0F => "Tab",
        0x10..=0x19 => ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"][usize::from(key - 0x10)],
        0x1A => "[",
        0x1B => "]",
        0x1C => "Enter",
        0x1D => "Left Ctrl",
        0x1E..=0x26 => ["A", "S", "D", "F", "G", "H", "J", "K", "L"][usize::from(key - 0x1E)],
        0x27 => ";",
        0x28 => "'",
        0x29 => "`",
        0x2A => "Left Shift",
        0x2B => "\\",
        0x2C..=0x32 => ["Z", "X", "C", "V", "B", "N", "M"][usize::from(key - 0x2C)],
        0x33 => ",",
        0x34 => ".",
        0x35 => "/",
        0x36 => "Right Shift",
        0x37 => "Num *",
        0x38 => "Left Alt",
        0x39 => "Space",
        0x3A => "Caps Lock",
        0x3B..=0x44 => {
            ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"][usize::from(key - 0x3B)]
        }
        0x45 => "Num Lock",
        0x46 => "Scroll Lock",
        0x47 => "Num 7",
        0x48 => "Num 8",
        0x49 => "Num 9",
        0x4A => "Num -",
        0x4B => "Num 4",
        0x4C => "Num 5",
        0x4D => "Num 6",
        0x4E => "Num +",
        0x4F => "Num 1",
        0x50 => "Num 2",
        0x51 => "Num 3",
        0x52 => "Num 0",
        0x53 => "Num .",
        0x56 => "\\ (102-key)",
        0x57 => "F11",
        0x58 => "F12",
        0x70 => "かな",
        0x73 => "_ (JP)",
        0x79 => "変換",
        0x7B => "無変換",
        0x7D => "¥",
        0x9C => "Num Enter",
        0x9D => "Right Ctrl (Hanja)",
        0xB5 => "Num /",
        0xB7 => "Print Screen",
        0xB8 => "Right Alt (Han/Eng)",
        0xC7 => "Home",
        0xC8 => "↑",
        0xC9 => "Page Up",
        0xCB => "←",
        0xCD => "→",
        0xCF => "End",
        0xD0 => "↓",
        0xD1 => "Page Down",
        0xD2 => "Insert",
        0xD3 => "Delete",
        0xDB => "Left Win",
        0xDC => "Right Win",
        0xDD => "Menu",
        _ => return None,
    })
}

/// 바꿀 수 없는 PC 키 (9.0.23: Shift 두 개)
pub fn fixed(key: u8) -> bool {
    key == 0x2A || key == 0x36
}

/// 이 PC 키가 지금 보내는 MSX 키 (바꿈이 있으면 그것, 0xFF = 안 보냄, 0 = 없음)
pub fn effective(km: &Keymap, key: u8) -> u8 {
    match km.remap(usize::from(key)) {
        0 => km.default_code(usize::from(key)),
        r => r,
    }
}

/// MSX 키 `code` 를 지금 누르는 PC 키들 (이름 줄, 바꾼 것은 뒤에 `*`) — 키 편집기 줄의 오른쪽 글
pub fn keys_for(km: &Keymap, code: u8, out: &mut [u8]) -> usize {
    let mut n = 0;
    let mut put = |s: &str| {
        for &b in s.as_bytes() {
            if n < out.len() {
                out[n] = b;
                n += 1;
            }
        }
    };
    let mut first = true;
    for key in 0..=255u8 {
        if effective(km, key) != code {
            continue;
        }
        let Some(name) = pc_name(key) else { continue };
        if !first {
            put(", ");
        }
        first = false;
        put(name);
        if km.remap(usize::from(key)) != 0 {
            put("*");
        }
    }
    if first {
        put("-");
    }
    // 글자 경계에서 자름
    let mut m = n;
    while m > 0 && core::str::from_utf8(&out[..m]).is_err() {
        m -= 1;
    }
    m
}

/// PC 키 `p` 가 기본으로 누르는 MSX 키 (Shift 두 개 = SHIFT, 9.0.23 `km_def_of`)
pub fn def_of(km: &Keymap, p: u8) -> u8 {
    if fixed(p) {
        49
    } else {
        km.default_code(usize::from(p))
    }
}

/// 키 위에 쓰는 짧은 이름 (9.0.23 `km_cap_name`: "Num " 앞은 뗌)
pub fn cap_name(code: u8) -> &'static str {
    let n = msx_name(code);
    n.strip_prefix("Num ")
        .unwrap_or(if code == 53 { "한글" } else { n })
}

/// 키 편집기 창이 그릴 값
pub struct View<'a> {
    pub km: &'a Keymap,
    /// 고른 키 (`kbdlay::LAYS[lay].keys` 번호)
    pub sel: usize,
    /// 지금 그림 종류 (`kbdlay::LAYS` 번호)
    pub lay: usize,
    /// 기종 그림과 기본 그림을 바꿔 볼 수 있나 (기종 그림이 기본 키보드가 아닐 때)
    pub toggle: bool,
    /// 지금 기본 그림을 보는 중
    pub def_view: bool,
    /// PC 키를 기다리는 중
    pub capture: bool,
    /// 이미 쓰는 PC 키를 다른 MSX 키로 정하려 하나: (PC 키, 지금 MSX 키)
    pub ask: Option<(u8, u8)>,
    pub machine: &'a str,
    pub changed: usize,
    pub status: &'a str,
    /// 키보드 그림 (USB `Icons\Keyboard\*.png` 를 푼 RGBA, 폭, 높이). 없으면 키 칸을 직접 그림
    pub pic: Option<(&'a [u8], u32, u32)>,
}

impl View<'_> {
    /// 바꾼 PC 키 중 이 MSX 키로 정한 것이 있나
    fn km_remap_any(&self, code: u8) -> bool {
        (0..=255usize).any(|p| self.km.remap(p) == code)
    }
}

/// 마지막으로 그린 화면의 누를 자리 (마우스 맞춤용, 9.0.23 `draw_keyed` 의 `hit_add`)
#[derive(Clone, Copy, Debug, Default)]
pub struct Geo {
    /// 그림 왼쪽 위와 1/16 점 단위 배율
    pub kx0: u32,
    pub ky0: u32,
    pub ux: u32,
    /// 그림 전환 칩(기종 그림 · 기본 그림) `(x, y, 폭, 높이)` — 칩이 없으면 폭 0
    pub chips: [(u32, u32, u32, u32); 2],
}

/// 포인터 자리가 뜻하는 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// MSX 키 (`LAYS[lay].keys` 번호)
    Key(usize),
    /// 그림 전환 칩 (false 기종 그림, true 기본 그림)
    View(bool),
}

/// `(x, y)` 에 있는 것. "안 보냄" 칸은 보일 때만 (`none_shown`)
pub fn hit(
    g: &Geo,
    keys: &[crate::kbdlay::KmKey],
    none_shown: bool,
    x: u32,
    y: u32,
) -> Option<Hit> {
    let within =
        |(cx, cy, w, h): (u32, u32, u32, u32)| x >= cx && x < cx + w && y >= cy && y < cy + h;
    if let Some(q) = g.chips.iter().position(|&r| within(r)) {
        return Some(Hit::View(q == 1));
    }
    if g.ux == 0 {
        return None;
    }
    let at = |v: u16| u32::from(v) * g.ux / 16;
    keys.iter()
        .position(|k| {
            (k.code != 0xFF || none_shown)
                && within((
                    g.kx0 + at(k.hx),
                    g.ky0 + at(k.hy),
                    at(k.hx + k.hw) - at(k.hx),
                    at(k.hy + k.hh) - at(k.hy),
                ))
        })
        .map(Hit::Key)
}

/// 새 모양 (시안 `Keyed.dc.html`): 어두운 판 위의 자판, 아래 고른 키 칸. 자판 자리는 `kbdlay` 그대로
fn draw_new(c: &mut crate::overlay::Canvas<'_>, v: &View<'_>, geo: &mut Geo) {
    use crate::browse_ui::{
        ACC, BLUE, CHIP, CHIPLINE, DARK, FAINT, HEADBG, LINE, MUTED, ON_ACC, SEL, Scale, TEXT,
        boxed,
    };
    use crate::kbdlay::{GL, GW, LAYS, inside};
    use crate::lang::{S, tr};
    use crate::status::{draw_rgba_scaled, rrect};
    use crate::uifont::{self, Face};
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let mut title: crate::toolwin::Txt<96> = crate::toolwin::Txt::new();
    title.push(tr(S::KeyEditor)).push(" - ").push(v.machine);
    let mut chip = [0u8; 32];
    let mut cw = crate::diag::Buf { b: &mut chip, n: 0 };
    let _ = crate::lang::fill(&mut cw, tr(S::KmChanged), format_args!("{}", v.changed));
    let cn = cw.n;
    let fr = crate::ui_edit::frame_keys(
        c,
        k,
        1080,
        780,
        title.as_str(),
        tr(S::KmSub),
        "",
        tr(S::KmKeys),
    );
    crate::ui_edit::amber_chip(c, k, &fr, core::str::from_utf8(&chip[..cn]).unwrap_or(""));
    // 아래 고른 키 칸부터 자리를 정하고, 남는 높이에 자판 판
    let (px, pw) = (fr.x + p(25), fr.w.saturating_sub(p(50)));
    let ph = p(168);
    let top = fr.body_y + p(20);
    let py = fr.cmd_y.saturating_sub(ph + p(18));
    let avail = py.saturating_sub(top + p(18));
    let pad = p(22);
    let ux = (pw.saturating_sub(2 * pad) * 16 / GW)
        .min(avail.saturating_sub(2 * pad) * 16 / GL)
        .max(1);
    let (kw, kh) = (ux * GW / 16, ux * GL / 16);
    let bh = kh + 2 * pad;
    let by = top + avail.saturating_sub(bh) / 2;
    boxed(c, px, by, pw, bh, p(12), t, LINE, DARK);
    let (kx0, ky0) = (px + pw.saturating_sub(kw) / 2, by + pad);
    *geo = Geo {
        kx0,
        ky0,
        ux,
        chips: [(0, 0, 0, 0); 2],
    };
    if let Some((pic, iw, ih)) = v.pic {
        draw_rgba_scaled(
            c,
            kx0,
            ky0,
            iw * ux / 16,
            ih * ux / 16,
            pic,
            iw,
            ih,
            false,
            [0; 3],
            crate::ui::BACK,
            0,
        );
    }
    let keys = LAYS[v.lay.min(LAYS.len() - 1)].keys;
    let cur = keys[v.sel.min(keys.len() - 1)].code;
    let (mut chg_of, mut def_of_k) = ([false; 256], [false; 256]);
    for pc in 0..=255u8 {
        let r = v.km.remap(usize::from(pc));
        if r != 0 {
            chg_of[usize::from(r)] = true;
        } else {
            def_of_k[usize::from(def_of(v.km, pc))] = true;
        }
    }
    for (i, key) in keys.iter().enumerate() {
        if key.code == 0xFF {
            continue;
        }
        let (chg, def) = (
            chg_of[usize::from(key.code)],
            def_of_k[usize::from(key.code)],
        );
        let sel = i == v.sel;
        // 0 고름 · 1 바꾼 키 · 2 같은 키 · 3 누를 PC 키 없음 · 4 보통
        let mode = if sel {
            0
        } else if chg {
            1
        } else if key.code == cur {
            2
        } else if !def {
            3
        } else {
            4
        };
        if let Some(pic) = v.pic {
            if mode < 4 {
                paint_key(c, pic, key, mode, kx0, ky0, ux);
            }
            continue;
        }
        let (bx, byk) = (
            kx0 + u32::from(key.x) * ux / 16,
            ky0 + u32::from(key.y) * ux / 16,
        );
        let (ex, ey) = (
            kx0 + u32::from(key.x + key.w) * ux / 16,
            ky0 + u32::from(key.y + key.h) * ux / 16,
        );
        let (w, h) = (ex.saturating_sub(bx), ey.saturating_sub(byk));
        let (fill, line, text) = match mode {
            0 => (ACC, ACC, ON_ACC),
            1 => (HEADBG, ACC, TEXT),
            2 => (SEL, BLUE, TEXT),
            3 => (DARK, LINE, FAINT),
            _ => (HEADBG, LINE, TEXT),
        };
        if key.shape == 0 {
            boxed(
                c,
                bx,
                byk,
                w,
                h,
                p(6),
                if mode == 1 { p(2).max(1) } else { t },
                line,
                fill,
            );
        } else {
            let solid = if mode == 1 { SEL } else { fill };
            // 꺾인 모양(Return 따위)은 점마다 칠하고, 바깥과 닿는 점은 테두리 색
            let lt = if mode == 1 { p(2).max(1) } else { t };
            let at = |x: u32, y: u32| {
                x >= bx && x < ex && y >= byk && y < ey && {
                    let u = ((x - kx0) * 16 / ux).saturating_sub(u32::from(key.x));
                    let w_ = ((y - ky0) * 16 / ux).saturating_sub(u32::from(key.y));
                    inside(
                        key.shape,
                        (u * 1000 / u32::from(key.w).max(1)) as i32,
                        (w_ * 1000 / u32::from(key.h).max(1)) as i32,
                    )
                }
            };
            for y in byk..ey {
                for x in bx..ex {
                    if at(x, y) {
                        let edge = !(at(x.saturating_sub(lt), y)
                            && at(x + lt, y)
                            && at(x, y.saturating_sub(lt))
                            && at(x, y + lt));
                        c.fill_rect(x, y, 1, 1, crate::ui::rgb(if edge { line } else { solid }));
                    }
                }
            }
        }
        let cap = cap_name(key.code);
        let mut px_cap = p(12);
        while px_cap > 7 && uifont::width(Face::Semi, cap, px_cap) + p(2) > w {
            px_cap -= 1;
        }
        let tw = uifont::width(Face::Semi, cap, px_cap);
        if tw <= w || mode == 0 {
            uifont::draw(
                c,
                Face::Semi,
                bx + w.saturating_sub(tw) / 2,
                byk,
                h,
                cap,
                px_cap,
                text,
                w.max(tw),
            );
        }
    }
    // MSX 로 보내지 않음 칸
    let none_chg = v.km_remap_any(0xFF);
    for (i, key) in keys.iter().enumerate() {
        if key.code != 0xFF || !(i == v.sel || none_chg) {
            continue;
        }
        let sel = i == v.sel;
        let (x, y) = (
            kx0 + u32::from(key.hx) * ux / 16,
            ky0 + u32::from(key.hy) * ux / 16,
        );
        let w = (u32::from(key.hx) + u32::from(key.hw)) * ux / 16 - u32::from(key.hx) * ux / 16;
        let h = (u32::from(key.hy) + u32::from(key.hh)) * ux / 16 - u32::from(key.hy) * ux / 16;
        boxed(
            c,
            x,
            y,
            w,
            h,
            p(6),
            t,
            if sel || none_chg { ACC } else { LINE },
            if sel { ACC } else { HEADBG },
        );
        let mut cap = tr(S::KmNoneRow);
        if uifont::width(Face::Semi, cap, p(12)) > w {
            cap = "OFF";
        }
        let tw = uifont::width(Face::Semi, cap, p(12));
        uifont::draw(
            c,
            Face::Semi,
            x + w.saturating_sub(tw) / 2,
            y,
            h,
            cap,
            p(12),
            if sel { ON_ACC } else { TEXT },
            w,
        );
    }
    // 고른 키 칸
    boxed(c, px, py, pw, ph, p(12), t, LINE, HEADBG);
    let (lx, right) = (px + p(23), (px + pw).saturating_sub(p(23)));
    let nm = if cur == 0xFF {
        tr(S::KmNoneRow)
    } else {
        msx_name(cur)
    };
    let y1 = py + p(16);
    uifont::draw(c, Face::Bold, lx, y1, p(28), nm, p(20), TEXT, pw / 2);
    {
        let (l1, l2) = (tr(S::KmLegChg), tr(S::KmLegNone));
        let (sw, h) = (p(12), p(28));
        let mut x = right.saturating_sub(uifont::width(Face::Regular, l2, p(13)));
        uifont::draw(c, Face::Regular, x, y1, h, l2, p(13), FAINT, pw);
        x = x.saturating_sub(sw + p(8));
        rrect(c, x, y1 + (h - sw) / 2, sw, sw, p(3), CHIP);
        x = x.saturating_sub(p(16) + uifont::width(Face::Regular, l1, p(13)));
        uifont::draw(c, Face::Regular, x, y1, h, l1, p(13), ACC, pw);
        x = x.saturating_sub(sw + p(8));
        boxed(
            c,
            x,
            y1 + (h - sw) / 2,
            sw,
            sw,
            p(3),
            p(2).max(1),
            ACC,
            HEADBG,
        );
    }
    let lw = uifont::width(Face::Regular, tr(S::KmDefkeys), p(13))
        .max(uifont::width(Face::Regular, tr(S::KmMykeys), p(13)))
        .max(p(90))
        + p(12);
    let ch = p(24);
    let (r1, r2, r3) = (py + p(56), py + p(88), py + p(126));
    uifont::draw(
        c,
        Face::Regular,
        lx,
        r1,
        ch,
        tr(S::KmDefkeys),
        p(13),
        MUTED,
        lw,
    );
    uifont::draw(
        c,
        Face::Regular,
        lx,
        r2,
        ch,
        tr(S::KmMykeys),
        p(13),
        MUTED,
        lw,
    );
    for (row, ry) in [(0, r1), (1, r2)] {
        let mut x = lx + lw;
        let mut any = false;
        for pc in 0..=255u8 {
            let on = if row == 0 {
                cur != 0xFF && def_of(v.km, pc) == cur
            } else {
                v.km.remap(usize::from(pc)) == cur
            };
            let Some(kn) = pc_name(pc).filter(|_| on) else {
                continue;
            };
            let moved = row == 0 && v.km.remap(usize::from(pc)) != 0;
            let w = uifont::width(Face::Regular, kn, p(13)) + p(20);
            if x + w > right {
                break;
            }
            rrect(c, x, ry, w, ch, p(6), CHIP);
            uifont::draw(
                c,
                Face::Regular,
                x + p(10),
                ry,
                ch,
                kn,
                p(13),
                if moved { FAINT } else { TEXT },
                w,
            );
            if moved {
                c.fill_rect(
                    x + p(8),
                    ry + ch / 2,
                    w.saturating_sub(p(16)),
                    t,
                    crate::ui::rgb(FAINT),
                );
            }
            x += w + p(8);
            any = true;
        }
        if !any {
            uifont::draw(
                c,
                Face::Regular,
                lx + lw,
                ry,
                ch,
                tr(S::KmNokey),
                p(13),
                FAINT,
                right.saturating_sub(lx + lw),
            );
        }
    }
    // 그림 전환 칩 (Tab)
    let mut msg_right = right;
    if v.toggle {
        let (a, d) = (tr(S::KmViewMach), tr(S::KmViewDef));
        let w =
            uifont::width(Face::Bold, a, p(12)).max(uifont::width(Face::Bold, d, p(12))) + p(24);
        let (gx, h) = (right.saturating_sub(2 * w + p(6)), p(28));
        boxed(
            c,
            gx.saturating_sub(p(3) + t),
            r3.saturating_sub(p(3) + t),
            2 * w + p(12) + 2 * t,
            h + p(6) + 2 * t,
            p(9),
            t,
            LINE,
            DARK,
        );
        for (q, lab) in [a, d].into_iter().enumerate() {
            let on = (q == 1) == v.def_view;
            let x = gx + q as u32 * (w + p(6));
            geo.chips[q] = (x, r3, w, h);
            if on {
                rrect(c, x, r3, w, h, p(6), ACC);
            }
            let face = if on { Face::Bold } else { Face::Regular };
            let tw = uifont::width(face, lab, p(12));
            uifont::draw(
                c,
                face,
                x + w.saturating_sub(tw) / 2,
                r3,
                h,
                lab,
                p(12),
                if on { ON_ACC } else { TEXT },
                w,
            );
        }
        msg_right = gx.saturating_sub(p(16));
    }
    // 묻기·기다림·알림
    let mut msg: crate::toolwin::Txt<200> = crate::toolwin::Txt::new();
    let warn = if let Some((pc, to)) = v.ask {
        msg.push(tr(S::AskUsed))
            .push(" ")
            .push(pc_name(pc).unwrap_or("?"))
            .push(" → ")
            .push(if to == 0xFF {
                tr(S::KmNoneRow)
            } else {
                msx_name(to)
            })
            .push("   ")
            .push(tr(S::AskYesno));
        true
    } else if v.capture {
        msg.push(tr(S::KmPress));
        true
    } else {
        msg.push(v.status);
        false
    };
    if !msg.is_empty() {
        let max = msg_right.saturating_sub(lx);
        let w = (uifont::width(Face::Semi, msg.as_str(), p(13)) + p(28)).min(max);
        boxed(
            c,
            lx,
            r3,
            w,
            p(28),
            p(8),
            t,
            if warn { ACC } else { CHIPLINE },
            if warn { ACC } else { CHIP },
        );
        uifont::draw(
            c,
            Face::Semi,
            lx + p(14),
            r3,
            p(28),
            msg.as_str(),
            p(13),
            if warn { ON_ACC } else { TEXT },
            w.saturating_sub(p(24)),
        );
    }
}

/// 키 하나를 그림 위에 칠한다 (9.0.23 `km_paint`). `mode`: 0 고름(노란 바탕 + 어두운 글자), 1 바꾼 키(주황 섞기), 2 같은 키(파랑 섞기), 3 누를 PC 키 없음(어둡게)
#[allow(clippy::too_many_arguments)]
fn paint_key(
    c: &mut crate::overlay::Canvas<'_>,
    pic: (&[u8], u32, u32),
    k: &crate::kbdlay::KmKey,
    mode: u8,
    kx0: u32,
    ky0: u32,
    ux: u32,
) {
    use crate::status::col;
    use crate::ui::rgb;
    let (px, iw, ih) = pic;
    let (kx, ky, kw, kh) = (
        u32::from(k.x),
        u32::from(k.y),
        u32::from(k.w).max(1),
        u32::from(k.h).max(1),
    );
    let (bx, by, ex, ey) = (
        kx * ux / 16,
        ky * ux / 16,
        (kx + kw) * ux / 16,
        (ky + kh) * ux / 16,
    );
    let tint = if mode == 1 { col::WARN } else { col::ACC };
    let at = |x: u32, y: u32| -> [u32; 3] {
        let q = ((y.min(ih - 1) * iw + x.min(iw - 1)) * 4) as usize;
        [u32::from(px[q]), u32::from(px[q + 1]), u32::from(px[q + 2])]
    };
    let r0 = at(kx + kw * 3 / 4, ky + kh / 2);
    let refl = (r0[0] * 3 + r0[1] * 6 + r0[2]) / 10;
    for oy in by..ey {
        let sy = oy * 16 / ux;
        if sy >= ih {
            break;
        }
        for ox in bx..ex {
            let sx = ox * 16 / ux;
            if sx >= iw
                || !crate::kbdlay::inside(
                    k.shape,
                    (sx.saturating_sub(kx) * 1000 / kw) as i32,
                    (sy.saturating_sub(ky) * 1000 / kh) as i32,
                )
            {
                continue;
            }
            let s = at(sx, sy);
            let cc: [u32; 3] = match mode {
                0 => {
                    let lum = (s[0] * 3 + s[1] * 6 + s[2]) / 10;
                    let d = lum.abs_diff(refl);
                    let t = (d * 255 / 90).min(255);
                    let v = sy.saturating_sub(ky) * 255 / kh;
                    let (yr, yg, yb) = (
                        255 - (255 - 242) * v / 255,
                        217 - (217 - 180) * v / 255,
                        111 - (111 - 42) * v / 255,
                    );
                    [
                        (yr * (255 - t) + 42 * t) / 255,
                        (yg * (255 - t) + 28 * t) / 255,
                        yb * (255 - t) / 255,
                    ]
                }
                3 => [
                    s[0] * 40 / 100 + 6,
                    s[1] * 40 / 100 + 7,
                    s[2] * 40 / 100 + 10,
                ],
                _ => [
                    (s[0] * 55 + u32::from(tint[0]) * 45) / 100,
                    (s[1] * 55 + u32::from(tint[1]) * 45) / 100,
                    (s[2] * 55 + u32::from(tint[2]) * 45) / 100,
                ],
            };
            c.fill_rect(
                kx0 + ox,
                ky0 + oy,
                1,
                1,
                rgb([
                    cc[0].min(255) as u8,
                    cc[1].min(255) as u8,
                    cc[2].min(255) as u8,
                ]),
            );
        }
    }
}

/// 9.0.23 `draw_keyed`: 카드 안에 MSX 키보드(키마다 둥근 칸, 고른 키 노랑·같은 키 파랑·바꾼 키 주황 테두리·누를 PC 키가 없는 키 어둡게), 아래 정보 판(고른 MSX 키·기본 PC 키·바꾼 PC 키·범례),
/// 맨 아래 키 칩 줄. 그림 파일(`Icons\Keyboard`)은 아직 안 읽고 키 칸을 직접 그림.
pub fn draw(
    c: &mut crate::overlay::Canvas<'_>,
    f: &crate::font::Font,
    sc: u32,
    v: &View<'_>,
    geo: &mut Geo,
) -> (u32, u32, u32, u32) {
    use crate::kbdlay::{GL, GW, LAYS, inside};
    use crate::lang::{S, tr};
    use crate::status::col;
    use crate::ui::{ACC2, CHIP, FIELD, Ui, WHITE, rgb};
    if crate::uifont::ready() {
        draw_new(c, v, geo);
        return (0, 0, c.w, c.h);
    }
    let ui = Ui::new(f, sc);
    let (s, lh) = (sc, f.height * sc);
    let o = ui.full_rect(c);
    ui.backdrop(c);
    let mut ttl = [0u8; 96];
    let mut tn = 0;
    for part in [tr(S::KeyEditor), " - ", v.machine] {
        let b = part.as_bytes();
        let m = b.len().min(ttl.len() - tn);
        ttl[tn..tn + m].copy_from_slice(&b[..m]);
        tn += m;
    }
    let mut chip = [0u8; 32];
    let mut cw = crate::diag::Buf { b: &mut chip, n: 0 };
    let _ = crate::lang::fill(&mut cw, tr(S::KmChanged), format_args!("{}", v.changed));
    let cn = cw.n;
    let b = ui.card(
        c,
        o.x,
        o.y,
        o.w,
        o.h,
        core::str::from_utf8(&ttl[..tn]).unwrap_or(""),
        tr(S::KmSub),
        core::str::from_utf8(&chip[..cn]).unwrap_or(""),
    );
    let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * s;
    let pad = 18 * s;
    let (x0, w0) = (b.x + pad, b.w.saturating_sub(2 * pad));
    let top = b.y + 14 * s;
    let bot = cmd_y.saturating_sub(10 * s);
    let ph = lh + 3 * (lh + 14 * s) + 24 * s;
    let avh = if bot > top + ph + 20 * s {
        bot - top - ph - 20 * s
    } else {
        40 * s
    };
    // 1/16 점 단위 배율: 가로세로 같은 비율
    let ux = (w0 * 16 / GW).min(avh * 16 / GL).max(1);
    let (kw, kh) = (ux * GW / 16, ux * GL / 16);
    let kx0 = x0 + w0.saturating_sub(kw) / 2;
    let grp = kh + 24 * s + ph;
    let ky0 = top
        + if bot - top > grp {
            (bot - top - grp) / 2
        } else {
            0
        };
    *geo = Geo {
        kx0,
        ky0,
        ux,
        chips: [(0, 0, 0, 0); 2],
    };
    if let Some((px, iw, ih)) = v.pic {
        // 도안 그림 그대로 (9.0.23 `draw_rgba_scaled`)
        crate::status::draw_rgba_scaled(
            c,
            kx0,
            ky0,
            iw * ux / 16,
            ih * ux / 16,
            px,
            iw,
            ih,
            false,
            [0; 3],
            crate::ui::BACK,
            0,
        );
    } else {
        ui.rrect(c, kx0, ky0, kw, kh, 6 * s, FIELD);
    }
    let keys = LAYS[v.lay.min(LAYS.len() - 1)].keys;
    let cur = keys[v.sel.min(keys.len() - 1)].code;
    let (mut chg_of, mut def_of_k) = ([false; 256], [false; 256]);
    for p in 0..=255u8 {
        let r = v.km.remap(usize::from(p));
        if r != 0 {
            chg_of[usize::from(r)] = true;
        } else {
            def_of_k[usize::from(def_of(v.km, p))] = true;
        }
    }
    for pass in 0..4 {
        for (i, k) in keys.iter().enumerate() {
            if k.code == 0xFF {
                continue;
            }
            let (chg, def) = (chg_of[usize::from(k.code)], def_of_k[usize::from(k.code)]);
            let sel = i == v.sel;
            let same = !sel && k.code == cur;
            let mode = if pass == 0 && !def && !chg {
                3
            } else if pass == 0 && (def || chg) && !same && !(chg && !sel) {
                4
            } else if pass == 1 && same {
                2
            } else if pass == 2 && chg && !sel {
                1
            } else if pass == 3 && sel {
                0
            } else {
                continue;
            };
            if let Some(pic) = v.pic {
                // 그림 위에 칠하기: 어둡게 → 같은 키 → 바꾼 키 → 고른 키
                let pm = match mode {
                    0..=3 => mode,
                    _ => continue,
                };
                paint_key(c, pic, k, pm, kx0, ky0, ux);
                continue;
            }
            let (bx, by) = (
                kx0 + u32::from(k.x) * ux / 16,
                ky0 + u32::from(k.y) * ux / 16,
            );
            let (ex, ey) = (
                kx0 + u32::from(k.x + k.w) * ux / 16,
                ky0 + u32::from(k.y + k.h) * ux / 16,
            );
            let (fill, line, text) = match mode {
                0 => ([242, 200, 90], [255, 230, 140], [42, 28, 0]),
                1 => (CHIP, col::WARN, col::TEXT),
                2 => ([46, 78, 140], col::ACC, WHITE),
                3 => ([20, 24, 34], [28, 33, 46], col::FAINT),
                _ => (CHIP, [58, 68, 92], col::TEXT),
            };
            if k.shape == 0 {
                ui.rframe(c, bx, by, ex - bx, ey - by, 3 * s, line, fill);
            } else {
                for y in by..ey {
                    for x in bx..ex {
                        let u = ((x - kx0) * 16 / ux).saturating_sub(u32::from(k.x));
                        let w_ = ((y - ky0) * 16 / ux).saturating_sub(u32::from(k.y));
                        let (uu, vv) = (
                            (u * 1000 / u32::from(k.w).max(1)) as i32,
                            (w_ * 1000 / u32::from(k.h).max(1)) as i32,
                        );
                        if inside(k.shape, uu, vv) {
                            c.fill_rect(x, y, 1, 1, rgb(fill));
                        }
                    }
                }
            }
            let cap = cap_name(k.code);
            let cwid = ui.tw(cap);
            let (bw, bh) = (ex - bx, ey - by);
            if cwid <= bw.saturating_sub(2 * s) || mode == 0 {
                ui.text_fit(
                    c,
                    bx + bw.saturating_sub(cwid) / 2,
                    by + bh.saturating_sub(lh) / 2,
                    cap,
                    text,
                    bw,
                );
            }
        }
    }
    // MSX 로 보내지 않음: 그림 밖 아래 칸 (고르거나 쓰는 중일 때만 보임)
    let none_chg = v.km_remap_any(0xFF);
    for (i, k) in keys.iter().enumerate() {
        if k.code != 0xFF || !(i == v.sel || none_chg) {
            continue;
        }
        let sel = i == v.sel;
        let (x, y) = (
            kx0 + u32::from(k.hx) * ux / 16,
            ky0 + u32::from(k.hy) * ux / 16,
        );
        let w = (u32::from(k.hx) + u32::from(k.hw)) * ux / 16 - u32::from(k.hx) * ux / 16;
        let h = (u32::from(k.hy) + u32::from(k.hh)) * ux / 16 - u32::from(k.hy) * ux / 16;
        ui.rframe(
            c,
            x,
            y,
            w,
            h,
            4 * s,
            if sel {
                col::ACC
            } else if none_chg {
                col::WARN
            } else {
                col::LINE
            },
            if sel { col::ACC } else { CHIP },
        );
        let mut cap = tr(S::KmNoneRow);
        if ui.tw(cap) > w {
            cap = "OFF";
        }
        let tw = ui.tw(cap);
        ui.text_fit(
            c,
            x + w.saturating_sub(tw) / 2,
            y + h.saturating_sub(lh) / 2,
            cap,
            if sel {
                WHITE
            } else if none_chg {
                col::WARN
            } else {
                col::TEXT
            },
            w,
        );
    }
    // 아래 정보 판
    let (px, py, pw) = (kx0, ky0 + kh + 24 * s, kw);
    ui.rframe(c, px, py, pw, ph, 8 * s, col::LINE, col::HEAD);
    let (ix, iy, ch) = (px + 16 * s, py + 12 * s, lh + 8 * s);
    let nm = if cur == 0xFF {
        tr(S::KmNoneRow)
    } else {
        msx_name(cur)
    };
    ui.text(c, ix, iy, nm, col::TEXT);
    {
        let (l2, l1) = (tr(S::KmLegNone), tr(S::KmLegChg));
        let sw = 10 * s;
        let mut lx = px + pw - 16 * s - ui.tw(l2);
        ui.text(c, lx, iy, l2, col::FAINT);
        lx -= sw + 6 * s;
        ui.rframe(c, lx, iy + (lh - sw) / 2, sw, sw, 2 * s, col::LINE, CHIP);
        lx -= 18 * s + ui.tw(l1);
        ui.text(c, lx, iy, l1, col::WARN);
        lx -= sw + 6 * s;
        ui.rframe(c, lx, iy + (lh - sw) / 2, sw, sw, 2 * s, col::WARN, CHIP);
    }
    let lw = ui.tw(tr(S::KmDefkeys)).max(ui.tw(tr(S::KmMykeys))) + 18 * s;
    let (r1, r2, r3) = (
        iy + lh + 10 * s,
        iy + lh + 10 * s + ch + 8 * s,
        iy + lh + 10 * s + 2 * (ch + 8 * s),
    );
    let lim = px + pw - 20 * s;
    ui.text(c, ix, ui.ty(r1, ch), tr(S::KmDefkeys), col::MUTED);
    ui.text(c, ix, ui.ty(r2, ch), tr(S::KmMykeys), col::MUTED);
    let mut cx = ix + lw;
    let mut any = false;
    for p in 0..=255u8 {
        if cur == 0xFF || def_of(v.km, p) != cur {
            continue;
        }
        let Some(kn) = pc_name(p) else { continue };
        let moved = v.km.remap(usize::from(p)) != 0;
        let w = ui.tw(kn) + 12 * s;
        if cx + w > lim {
            break;
        }
        ui.rrect(c, cx, r1, w, ch, 3 * s, CHIP);
        ui.text(
            c,
            cx + 6 * s,
            ui.ty(r1, ch),
            kn,
            if moved { col::FAINT } else { col::TEXT },
        );
        if moved {
            ui.fill(c, cx + 4 * s, r1 + ch / 2, w - 8 * s, s, col::FAINT);
        }
        cx += w + 4 * s;
        any = true;
    }
    if !any {
        ui.text(c, ix + lw, ui.ty(r1, ch), tr(S::KmNokey), col::FAINT);
    }
    cx = ix + lw;
    any = false;
    for p in 0..=255u8 {
        if v.km.remap(usize::from(p)) != cur {
            continue;
        }
        let Some(kn) = pc_name(p) else { continue };
        let w = ui.tw(kn) + 12 * s;
        if cx + w > lim {
            break;
        }
        ui.rrect(c, cx, r2, w, ch, 3 * s, col::WARN);
        ui.text(c, cx + 6 * s, ui.ty(r2, ch), kn, [20, 14, 0]);
        cx += w + 4 * s;
        any = true;
    }
    if !any {
        ui.text(c, ix + lw, ui.ty(r2, ch), tr(S::KmNokey), col::FAINT);
    }
    // 묻기·기다림·알림 줄
    let mut msg = [0u8; 200];
    let mut mn = 0;
    let put = |t: &str, msg: &mut [u8; 200], mn: &mut usize| {
        for &b in t.as_bytes() {
            if *mn < msg.len() {
                msg[*mn] = b;
                *mn += 1;
            }
        }
    };
    let warn = if let Some((pc, to)) = v.ask {
        put(tr(S::AskUsed), &mut msg, &mut mn);
        put(" ", &mut msg, &mut mn);
        put(pc_name(pc).unwrap_or("?"), &mut msg, &mut mn);
        put(" → ", &mut msg, &mut mn);
        put(
            if to == 0xFF {
                tr(S::KmNoneRow)
            } else {
                msx_name(to)
            },
            &mut msg,
            &mut mn,
        );
        put("   ", &mut msg, &mut mn);
        put(tr(S::AskYesno), &mut msg, &mut mn);
        true
    } else if v.capture {
        put(tr(S::KmPress), &mut msg, &mut mn);
        true
    } else {
        put(v.status, &mut msg, &mut mn);
        false
    };
    if mn > 0 {
        let t = core::str::from_utf8(&msg[..mn]).unwrap_or("");
        let w = ui.tw(t) + 16 * s;
        ui.rrect(
            c,
            ix,
            r3,
            w.min(lim - ix),
            ch,
            ch / 2,
            if warn { col::WARN } else { ACC2 },
        );
        ui.text_fit(
            c,
            ix + 8 * s,
            ui.ty(r3, ch),
            t,
            if warn { [20, 14, 0] } else { WHITE },
            w,
        );
    }
    if v.toggle {
        // 그림 전환 칩 (Tab) — 아래 판 오른쪽 아래
        let (a, d) = (tr(S::KmViewMach), tr(S::KmViewDef));
        let cw = ui.tw(a).max(ui.tw(d)) + 16 * s;
        let gx = lim.saturating_sub(2 * cw + 4 * s);
        for (q, lab) in [a, d].into_iter().enumerate() {
            let on = (q == 1) == v.def_view;
            let x = gx + q as u32 * (cw + 4 * s);
            geo.chips[q] = (x, r3, cw, ch);
            ui.rrect(c, x, r3, cw, ch, ch / 2, if on { col::ACC } else { CHIP });
            ui.text(
                c,
                x + cw.saturating_sub(ui.tw(lab)) / 2,
                ui.ty(r3, ch),
                lab,
                if on { WHITE } else { col::MUTED },
            );
        }
    }
    let mut hk = [("", ""); 8];
    let mut notes = [""; 2];
    let (nk, _) = crate::ui::split_hints(&[tr(S::KmKeys)], &mut hk, &mut notes);
    ui.cmdbar(c, o.x + s, cmd_y, o.w - 2 * s, &hk[..nk]);
    (0, 0, c.w, c.h)
}


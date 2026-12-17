// made in Kim.T.W. 수정일 : 2026-11-27
//! 영상 아래 파란 표시줄(재생 막대) 그림 (9.0.23 `mmbar.c`·`mmbar.h`·`mmbar_layout.h`). X86MV V1.11.30 의 하단바와 같은 배치: 256 × 20 점, 역할 4가지.
//! 그림은 "역할" 번호(어두움·밝음·바탕·글자)로 만들고, 어떤 색을 쓸지는 부르는 쪽(`mmvid`)이 화면 팔레트에서 골라 입힌다.

use crate::mmbar_font::FONT;

/// 가로 점 (SCREEN 6·7 은 호출한 쪽이 2배로 늘림)
pub const MMBAR_W: usize = 256;
/// 세로 줄: 그림 192..211
pub const MMBAR_H: usize = 20;
/// 칸의 역할
pub const DARK: u8 = 0;
pub const LIGHT: u8 = 1;
pub const BAR: u8 = 2;
pub const TEXT: u8 = 3;
/// 칸 값 NONE = 영상이 그대로 보임
pub const NONE: u8 = 255;
pub const BADGE_W: usize = 32;
pub const BADGE_H: usize = 14;
/// 영상 위 자리 (256점 기준)
pub const BADGE_X: usize = 216;
pub const BADGE_Y: usize = 4;
pub const SIGN_W: usize = 32;
pub const SIGN_H: usize = 40;
pub const SIGN_X: usize = 112;
pub const SIGN_Y: usize = 76;

/// 표시줄 칸 역할 그림 (줄 × 가로)
pub type Roles = [[u8; MMBAR_W]; MMBAR_H];
/// 화면 번호 이름표 그림
pub type Badge = [[u8; BADGE_W]; BADGE_H];
/// 일시정지 큰 표시 그림
pub type Sign = [[u8; SIGN_W]; SIGN_H];

// 배치 숫자·아이콘 (9.0.23 `mmbar_layout.h`)
const XPREV: i32 = 3;
const XPILL: i32 = 16;
const PILLW: i32 = 24;
const XPICON: i32 = 22;
const XNEXT: i32 = 44;
const XCUR: i32 = 60;
const XTRK: i32 = 93;
const TRKW: i32 = 63;
const XREM: i32 = 159;
const XVOL: i32 = 198;
const XSTEP: i32 = 212;
const XSET: i32 = 239;
const H1: i32 = (TRKW + 1) / 2;
const H2: i32 = TRKW - H1;

type Icon = [&'static [u8; 12]; 6];
const IC_PREV: Icon = [b"##....#....#", b"##...##...##", b"##.####.####", b"##.####.####", b"##...##...##", b"##....#....#"];
const IC_NEXT: Icon = [b"#....#....##", b"##...##...##", b"####.####.##", b"####.####.##", b"##...##...##", b"#....#....##"];
const IC_PAUSE: Icon = [b"..###..###..", b"..###..###..", b"..###..###..", b"..###..###..", b"..###..###..", b"..###..###.."];
const IC_PLAY: Icon = [b"...#........", b"...###......", b"...######...", b"...######...", b"...###......", b"...#........"];
const IC_VOL: Icon = [b"...#........", b"..##..#.....", b"####...#....", b"####...#....", b"..##..#.....", b"...#........"];
const IC_SET: Icon = [b"...##.......", b"############", b"...##.......", b"........##..", b"############", b"........##.."];

/// 표시줄 상태
#[derive(Clone, Copy, Debug, Default)]
pub struct BarState {
    /// 글자 줄이 꺼져 있음 → 전부 어둡게
    pub hidden: bool,
    /// 일시정지 (재생 기호)
    pub paused: bool,
    /// 볼륨 단계 0..5 (0 = 최대, 5 = 소리 없음)
    pub level: i32,
    /// 지금·전체 (1/15 초 프레임)
    pub cur: u32,
    pub total: u32,
}

fn rect(cv: &mut Roles, x: i32, y: i32, w: i32, h: i32, role: u8) {
    for j in 0..h {
        for i in 0..w {
            if y + j >= 0 && y + j < MMBAR_H as i32 && x + i >= 0 && x + i < MMBAR_W as i32 {
                cv[(y + j) as usize][(x + i) as usize] = role;
            }
        }
    }
}

/// 네 모서리를 `cut` 점씩 단계로 깎은 사각형
fn cut_rect(cv: &mut Roles, x: i32, y: i32, w: i32, h: i32, cut: i32, role: u8) {
    for j in 0..h {
        let depth = if j < h - 1 - j { j } else { h - 1 - j };
        let c = if cut > depth { cut - depth } else { 0 };
        rect(cv, x + c, y + j, w - 2 * c, 1, role);
    }
}

fn icon(cv: &mut Roles, rows: &Icon, x: i32, y: i32, role: u8) {
    for (j, row) in rows.iter().enumerate() {
        for (i, &c) in row.iter().enumerate() {
            if c == b'#' {
                rect(cv, x + i as i32, y + j as i32, 1, 1, role);
            }
        }
    }
}

/// 6 × 8 글꼴, 6점 간격
fn text(cv: &mut Roles, s: &[u8], mut x: i32, y: i32, role: u8) {
    for &ch in s {
        if ch == 0 {
            break;
        }
        let c = if !(0x20..=0x7F).contains(&ch) { 0x20 } else { ch };
        let g = &FONT[(usize::from(c) - 0x20) * 8..][..8];
        for (j, &row) in g.iter().enumerate() {
            for i in 0..6 {
                if row & (0x80 >> i) != 0 {
                    rect(cv, x + i, y + j as i32, 1, 1, role);
                }
            }
        }
        x += 6;
    }
}

/// "MM:SS" (99:59 까지)
fn mmss(out: &mut [u8], sec: u32) {
    let mut m = sec / 60;
    let mut s = sec % 60;
    if m > 99 {
        m = 99;
        s = 59;
    }
    out[0] = b'0' + (m / 10) as u8;
    out[1] = b'0' + (m % 10) as u8;
    out[2] = b':';
    out[3] = b'0' + (s / 10) as u8;
    out[4] = b'0' + (s % 10) as u8;
    out[5] = 0;
}

/// 진행 위치 0..63 (9.0.23 `mmbar_progress`)
pub fn progress(cur: u32, total: u32) -> i32 {
    if total == 0 {
        return TRKW;
    }
    let p = TRKW as u64 * u64::from(cur) / u64::from(total);
    if p > TRKW as u64 { TRKW } else { p as i32 }
}

/// 볼륨 % → 단계 (X86MV vc_pct = 100,71,50,35,25,0)
pub fn level_of_percent(pct: i32) -> i32 {
    const PC: [i32; 6] = [100, 71, 50, 35, 25, 0];
    let (mut best, mut bd) = (0, 1 << 30);
    for (i, &p) in PC.iter().enumerate() {
        let d = if pct > p { pct - p } else { p - pct };
        if d < bd {
            bd = d;
            best = i as i32;
        }
    }
    best
}

/// 표시줄 그림을 `roles` 에 만든다 (9.0.23 `mmbar_render`)
pub fn render(st: &BarState, roles: &mut Roles) {
    let fill = if st.hidden { DARK } else { BAR };
    for row in roles.iter_mut() {
        row.fill(fill);
    }
    if st.hidden {
        return;
    }
    let cv = roles;
    icon(cv, &IC_PREV, XPREV, 6, TEXT);
    icon(cv, &IC_NEXT, XNEXT, 6, TEXT);
    icon(cv, &IC_VOL, XVOL, 7, TEXT);
    icon(cv, &IC_SET, XSET, 7, TEXT);
    let mut t = [0u8; 8];
    let now = st.cur / 15;
    let tot = st.total / 15;
    mmss(&mut t, now);
    text(cv, &t, XCUR, 6, TEXT);
    cut_rect(cv, XPILL, 2, PILLW, 16, 2, LIGHT); // 재생 / 일시정지 알약
    icon(cv, if st.paused { &IC_PLAY } else { &IC_PAUSE }, XPICON, 7, BAR);
    t[0] = b'-';
    mmss(&mut t[1..], tot.saturating_sub(now));
    text(cv, &t, XREM, 6, LIGHT);
    for i in 0..5 {
        // 볼륨 5칸: 높이 2 4 6 8 10
        let x = XSTEP + 5 * i;
        let h = 2 * (i + 1);
        let top = 16 - h;
        if i + st.level < 5 {
            rect(cv, x, top, 4, h, LIGHT);
        } else {
            for j in 0..=i {
                rect(cv, x + if j & 1 != 0 { 2 } else { 0 }, top + 2 * j, 2, 2, DARK); // 꺼진 칸: 2 x 2 바둑판
            }
        }
    }
    let p = progress(st.cur, st.total);
    rect(cv, XTRK, 8, H1, 4, DARK);
    rect(cv, XTRK + H1, 8, H2, 4, DARK); // 줄
    rect(cv, XTRK, 8, if p < H1 { p } else { H1 }, 4, LIGHT); // 지나온 부분
    if p > H1 {
        rect(cv, XTRK + H1, 8, p - H1, 4, LIGHT);
    }
    rect(cv, p + XTRK - 3, 5, 6, 10, DARK);
    rect(cv, p + XTRK - 2, 6, 4, 8, LIGHT); // 손잡이
}

/// 모서리를 `cut` 점씩 깎은 사각형 (작은 캔버스용)
#[allow(clippy::too_many_arguments)]
fn put_cut(cv: &mut [u8], stride: usize, w: usize, h: usize, x0: usize, y0: usize, rw: usize, rh: usize, cut: usize, role: u8) {
    for j in 0..rh {
        let depth = if j < rh - 1 - j { j } else { rh - 1 - j };
        let c = cut.saturating_sub(depth);
        for i in c..rw.saturating_sub(c) {
            if y0 + j < h && x0 + i < w {
                cv[(y0 + j) * stride + x0 + i] = role;
            }
        }
    }
}

/// 화면 번호 이름표 32 × 14: 칸 = [`BAR`](바탕) · [`TEXT`](글자) · [`NONE`] (9.0.23 `mmbar_badge`)
pub fn badge(scr: i32, out: &mut Badge) {
    let mut name = *b"SCR0";
    if scr >= 10 {
        name = *b"SC00";
        name[2] = b'0' + (scr / 10) as u8;
        name[3] = b'0' + (scr % 10) as u8;
    } else {
        name[3] = b'0' + scr as u8;
    }
    for row in out.iter_mut() {
        row.fill(NONE);
    }
    let flat = out.as_flattened_mut();
    put_cut(flat, BADGE_W, BADGE_W, BADGE_H, 0, 0, BADGE_W, BADGE_H, 2, BAR);
    for (k, &c) in name.iter().enumerate() {
        let g = &FONT[(usize::from(c) - 0x20) * 8..][..8];
        for (j, &row) in g.iter().enumerate() {
            for i in 0..6 {
                if row & (0x80 >> i) != 0 {
                    out[3 + j][4 + 6 * k + i] = TEXT;
                }
            }
        }
    }
}

/// 일시정지 큰 표시 32 × 40: 칸 = [`LIGHT`](테두리·막대) · [`DARK`](안쪽) · [`NONE`] (9.0.23 `mmbar_sign`)
pub fn sign(out: &mut Sign) {
    for row in out.iter_mut() {
        row.fill(NONE);
    }
    {
        let flat = out.as_flattened_mut();
        put_cut(flat, SIGN_W, SIGN_W, SIGN_H, 0, 0, 32, 40, 3, LIGHT);
        put_cut(flat, SIGN_W, SIGN_W, SIGN_H, 2, 2, 28, 36, 2, DARK);
    }
    for row in &mut out[12..28] {
        for i in 0..4 {
            row[9 + i] = LIGHT;
            row[20 + i] = LIGHT;
        }
    }
}


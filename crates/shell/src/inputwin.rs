// made in Kim.T.W. 수정일 : 2026-12-28
//! 입력 장치 창 (F10 → 입력 장치) — 9.0.23 속성 창의 조이스틱·마우스 탭(`fe.c` `props_items` 탭 8·9, `props_change`)에 해당.
//!
//! 탭 두 개(Tab 또는 누르기로 바꿈). 마우스 · 터치패드: 장치 목록(Enter 로 사용/비사용 — 9.0.23 3.8.2), 마우스 사용·감도·MSX 마우스 포트·좌우/상하 뒤집기.
//! 조이스틱: 포트 1·2 연결(없음 · 키보드 · 게임패드 1 · 게임패드 2), 키보드 조이스틱 키 6 개씩(Enter 로 고른 뒤 누르는 키로 바꿈 — 9.0.23 `joy_cap`).
//! 탭마다 위쪽에 시험 칸이 있어 실제로 움직이고 누른 것이 그림으로 보인다([`InputWin::tick`], 그 칸만 다시 그림: [`InputWin::draw_test`]).
//! 바꾼 값은 바로 쓰이고 저장은 부르는 쪽이 알아서 한다.
//! 이 파일은 모델과 그리기만 — 장치 접근은 없어 호스트에서 시험한다.

use crate::browse_ui::{ACC, CARD, FAINT, MUTED, Scale, TEXT, bar, boxed, frame, rect};
use crate::font::Font;
use crate::joyin::{self, Joy};
use crate::lang::{S, tr};
use crate::mousein::{DevKind, MouseCfg, MouseSet};
use crate::overlay::{Canvas, FileRow, FileView, Key};
use crate::status::rrect;
use crate::sysdesk::{Spr, blit};
use crate::ui_mix as um;
use crate::uifont::{self, Face};
use usb_host::hidpad::{FACE_A, FACE_B, FACE_X, FACE_Y, PAD_A, PAD_B, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_SELECT, PAD_START, PAD_UP};

const PANEL: [u8; 3] = [12, 16, 26];
const GRID: [u8; 3] = [24, 32, 48];
const EDGE: [u8; 3] = [46, 58, 82];
const OFF: [u8; 3] = [40, 50, 72];
const LIT: [u8; 3] = [0xff, 0xd0, 0x7a];
const DARK: [u8; 3] = [20, 14, 4];
const GREEN: [u8; 3] = [52, 211, 153];

/// 창이 바꾸는 입력 설정 모음 (`InputDevs` 가 들고 있음)
#[derive(Debug, Clone, Copy)]
pub struct InputState {
    pub joy: Joy,
    pub mcfg: MouseCfg,
    /// MSX 마우스 포트 (`Dev::mouse_port` 값: -1 끔 · 0 포트 1 · 1 포트 2)
    pub mouse_port: i8,
    /// 포트를 정한 적이 있음 (아니면 마우스가 연결된 때만 포트에 꽂음)
    pub port_explicit: bool,
    pub set: MouseSet,
    /// `TouchpadUse` (`None` = 처음), `MouseOff`
    pub touchpad: Option<bool>,
    pub off_mask: u8,
    /// `MouseDriver`
    pub driver: u8,
}

/// 창을 그릴 때 바깥에서 알려 주는 것
#[derive(Debug, Clone, Copy, Default)]
pub struct Env<'a> {
    /// 게임패드 1·2 가 연결돼 있으면 그 이름
    pub pad: [Option<&'static str>; 2],
    /// 줄여 둔 조이스틱·마우스 그림([`add_joy`]·[`add_mouse`] 가 채운 자리)과 그 표. 없으면 간단한 그림으로 그린다
    pub store: &'a [u8],
    pub art: InArt,
}

mod sheet {
    include!("../assets/input/art.rs");
}
/// 그림 조각 모음 (`rust/tools/input_art.py` 가 구움): 조이스틱, 마우스
pub const JOY_PNG: &[u8] = include_bytes!("../assets/input/joy.png");
pub const MOUSE_PNG: &[u8] = include_bytes!("../assets/input/mouse.png");
/// 창 안에서 그림의 높이 (1280×800 기준 점)
const JOY_H: u32 = 196;
const MOUSE_H: u32 = 226;

/// 화면 크기에 맞춰 줄여 둔 조이스틱 그림 조각
#[derive(Debug, Clone, Copy)]
pub struct JoyArt {
    base: Spr,
    dim: Spr,
    stick: [Spr; 9],
    stick_at: (i32, i32),
    btn: [Spr; 3],
    btn_at: (i32, i32),
}

/// 줄여 둔 마우스 그림 조각
#[derive(Debug, Clone, Copy)]
pub struct MouseArt {
    base: Spr,
    lit: [Spr; 7],
    lit_at: (i32, i32),
}

/// 입력 장치 창의 그림 표 (없는 쪽은 간단한 그림으로)
#[derive(Debug, Clone, Copy, Default)]
pub struct InArt {
    pub joy: Option<JoyArt>,
    pub mouse: Option<MouseArt>,
}

type Cut = (u32, u32, u32, u32);

/// 조각 그림(폭 `sw`)의 `r` 칸을 `num/den` 배로 줄여 `store` 의 `cur` 뒤에 넣는다 (면적 평균, 투명도를 곱해 평균)
fn piece(src: &[u8], sw: u32, r: Cut, num: u32, den: u32, store: &mut [u8], cur: &mut usize) -> Option<Spr> {
    let (x0, y0, w, h) = r;
    let (dw, dh) = ((w * num / den).max(1), (h * num / den).max(1));
    let bytes = (dw * dh * 4) as usize;
    if den == 0 || sw == 0 || src.len() < ((y0 + h) * sw * 4) as usize || x0 + w > sw {
        return None;
    }
    let dst = store.get_mut(*cur..*cur + bytes)?;
    for oy in 0..dh {
        let sy0 = oy * h / dh;
        let sy1 = ((oy + 1) * h / dh).max(sy0 + 1).min(h);
        for ox in 0..dw {
            let sx0 = ox * w / dw;
            let sx1 = ((ox + 1) * w / dw).max(sx0 + 1).min(w);
            let (mut t, mut n) = ([0u32; 4], 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let q = (((y0 + sy) * sw + x0 + sx) * 4) as usize;
                    let a = u32::from(src[q + 3]);
                    t[0] += u32::from(src[q]) * a;
                    t[1] += u32::from(src[q + 1]) * a;
                    t[2] += u32::from(src[q + 2]) * a;
                    t[3] += a;
                    n += 1;
                }
            }
            let d = ((oy * dw + ox) * 4) as usize;
            for ch in 0..3 {
                dst[d + ch] = t[ch].checked_div(t[3]).unwrap_or(0) as u8;
            }
            dst[d + 3] = (t[3] / n.max(1)) as u8;
        }
    }
    let spr = Spr {
        off: *cur,
        w: dw,
        h: dh,
        ..Spr::default()
    };
    *cur += bytes;
    Some(spr)
}

/// 풀어 둔 [`JOY_PNG`](RGBA, 폭 `sw`)를 화면 `cw × ch` 에 맞게 줄여 `store` 에 넣고 표를 채운다. 자리가 모자라면 그대로 둔다
pub fn add_joy(art: &mut InArt, rgba: &[u8], sw: u32, cw: u32, ch: u32, store: &mut [u8], cur: &mut usize) {
    let (num, den) = (Scale::of(cw, ch).p(JOY_H), sheet::JOY_BASE.3);
    let mut get = |r: Cut| piece(rgba, sw, r, num, den, store, cur);
    let at = |a: (u32, u32)| ((a.0 * num / den) as i32, (a.1 * num / den) as i32);
    let made = (|| {
        let (base, dim) = (get(sheet::JOY_BASE)?, get(sheet::JOY_DIM)?);
        let mut stick = [Spr::default(); 9];
        for (d, r) in stick.iter_mut().zip(sheet::JOY_STICK) {
            *d = get(r)?;
        }
        let mut btn = [Spr::default(); 3];
        for (d, r) in btn.iter_mut().zip(sheet::JOY_BTN) {
            *d = get(r)?;
        }
        Some(JoyArt {
            base,
            dim,
            stick,
            stick_at: at(sheet::JOY_STICK_AT),
            btn,
            btn_at: at(sheet::JOY_BTN_AT),
        })
    })();
    art.joy = made;
}

/// 풀어 둔 [`MOUSE_PNG`] 를 같은 식으로
pub fn add_mouse(art: &mut InArt, rgba: &[u8], sw: u32, cw: u32, ch: u32, store: &mut [u8], cur: &mut usize) {
    let (num, den) = (Scale::of(cw, ch).p(MOUSE_H), sheet::MOUSE_BASE.3);
    let mut get = |r: Cut| piece(rgba, sw, r, num, den, store, cur);
    let made = (|| {
        let base = get(sheet::MOUSE_BASE)?;
        let mut lit = [Spr::default(); 7];
        for (d, r) in lit.iter_mut().zip(sheet::MOUSE_LIT) {
            *d = get(r)?;
        }
        Some(MouseArt {
            base,
            lit,
            lit_at: (
                (sheet::MOUSE_LIT_AT.0 * num / den) as i32,
                (sheet::MOUSE_LIT_AT.1 * num / den) as i32,
            ),
        })
    })();
    art.mouse = made;
}

/// 시험 칸에 보일 지금 입력 (프레임마다 바깥에서 알려 줌)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Probe {
    /// 지난번 알림 뒤로 움직인 양·휠
    pub dx: i32,
    pub dy: i32,
    pub dz: i32,
    /// 지금 누른 마우스 단추 (비트 0 왼쪽, 1 오른쪽, 2 가운데)
    pub buttons: u8,
    /// 마지막으로 움직인 장치
    pub kind: Option<DevKind>,
    /// 보여 주는 패드의 지금 `PAD_*` 비트 (`None` = 패드 없음)
    pub pad: Option<u8>,
    /// 그 패드의 앞 단추 넷 (`hidpad::FACE_*`, 0 = 안 누름 또는 모름)
    pub face: u8,
    /// 보여 주는 MSX 조이스틱 포트(0·1)와 MSX 가 읽을 값
    pub port: u8,
    pub value: u8,
}

/// 키 하나의 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InEvent {
    None,
    /// 값이 바뀌었다
    Changed,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Head(u8),
    Port(usize),
    Key(usize, usize),
    Dev(usize),
    NoDev,
    MouseUse,
    Sens,
    InvX,
    InvY,
    MsxPort,
}

const MAX_ROWS: usize = 24;
const SENS_STEP: i32 = 25;
/// 탭 번호
pub const TAB_MOUSE: u8 = 0;
pub const TAB_JOY: u8 = 1;
/// 시험 칸 움직임 판 크기 (1280×800 기준 점)
const PAD_W: i32 = 540;
const PAD_H: i32 = 220;
const TRAIL: usize = 12;
/// 시험 칸을 다시 그리는 가장 짧은 간격, 휠 표시가 남는 시간, 자취가 하나씩 지워지는 간격 (ms)
const DRAW_MS: u32 = 33;
const WHEEL_MS: u32 = 300;
const FADE_MS: u32 = 60;

/// 시험 칸에 지금 그려야 할 것
#[derive(Clone, Copy)]
struct Vis {
    at: (i32, i32),
    trail: [(i32, i32); TRAIL],
    n: usize,
    /// 마지막 이동량 (글로 보임)
    last: (i32, i32),
    /// 아직 그리지 않고 모은 이동량
    acc: (i32, i32),
    wheel: i8,
    wheel_at: u32,
    fade_at: u32,
    drawn_at: u32,
    pending: bool,
    p: Probe,
}

impl Vis {
    const fn new() -> Self {
        Self {
            at: (PAD_W / 2, PAD_H / 2),
            trail: [(0, 0); TRAIL],
            n: 0,
            last: (0, 0),
            acc: (0, 0),
            wheel: 0,
            wheel_at: 0,
            fade_at: 0,
            drawn_at: 0,
            pending: false,
            p: Probe {
                dx: 0,
                dy: 0,
                dz: 0,
                buttons: 0,
                kind: None,
                pad: None,
                face: 0,
                port: 0,
                value: 0,
            },
        }
    }
}

pub struct InputWin {
    /// [`TAB_MOUSE`] · [`TAB_JOY`]
    pub tab: u8,
    pub sel: usize,
    top: usize,
    /// 키를 잡는 중인 (포트, 키 번호) — 다음에 누르는 PC 키가 그 자리의 키가 된다 (9.0.23 `joy_cap`)
    pub cap: Option<(usize, usize)>,
    vis: Vis,
    /// 마지막으로 그린 탭 단추 두 개의 자리와 시험 칸 자리 `(x, y, w, h)` (화면 점)
    tab_hit: [(u32, u32, u32, u32); 2],
    test_at: (u32, u32, u32, u32),
}

impl Default for InputWin {
    fn default() -> Self {
        Self::new()
    }
}

impl InputWin {
    pub const fn new() -> Self {
        Self {
            tab: TAB_MOUSE,
            sel: 0,
            top: 0,
            cap: None,
            vis: Vis::new(),
            tab_hit: [(0, 0, 0, 0); 2],
            test_at: (0, 0, 0, 0),
        }
    }

    pub fn set_tab(&mut self, tab: u8) {
        if tab != self.tab {
            (self.tab, self.sel, self.top, self.cap) = (tab, 0, 0, None);
        }
    }

    /// 화면 점 `(x, y)` 를 눌렀을 때: 탭 단추면 그 탭으로 바꾸고 `true`
    pub fn click(&mut self, x: i32, y: i32) -> bool {
        for (i, &(rx, ry, rw, rh)) in self.tab_hit.iter().enumerate() {
            if x >= rx as i32 && y >= ry as i32 && x < (rx + rw) as i32 && y < (ry + rh) as i32 {
                self.set_tab(i as u8);
                return true;
            }
        }
        false
    }

    /// 조이스틱 탭이 보여 줄 포트: 고른 줄이 포트 2 쪽이면 포트 2, 아니면 포트 1
    pub fn shown_port(&self, st: &InputState) -> usize {
        let (rows, n) = self.rows(st);
        match rows.get(self.sel.min(n.saturating_sub(1))) {
            Some(Row::Port(p) | Row::Key(p, _)) => *p,
            _ => 0,
        }
    }

    /// 프레임마다: 새 입력을 시험 칸에 반영한다. 그림이 바뀌어 다시 그릴 때가 됐으면 `true`
    pub fn tick(&mut self, st: &InputState, p: Probe, now_ms: u32) -> bool {
        let mouse = self.tab == TAB_MOUSE;
        let v = &mut self.vis;
        if mouse {
            v.acc = (v.acc.0.saturating_add(p.dx), v.acc.1.saturating_add(p.dy));
            if p.dz != 0 {
                (v.wheel, v.wheel_at, v.pending) = (p.dz.signum() as i8, now_ms, true);
            } else if v.wheel != 0 && now_ms.wrapping_sub(v.wheel_at) >= WHEEL_MS {
                (v.wheel, v.pending) = (0, true);
            }
            v.pending |= p.buttons != v.p.buttons || p.kind != v.p.kind || v.acc != (0, 0);
            if v.acc == (0, 0) && v.n > 0 && now_ms.wrapping_sub(v.fade_at) >= FADE_MS {
                v.trail.copy_within(1.., 0);
                (v.n, v.fade_at, v.pending) = (v.n - 1, now_ms, true);
            }
        } else {
            v.pending |= p.pad != v.p.pad || p.face != v.p.face || p.port != v.p.port || p.value != v.p.value;
        }
        v.p = p;
        if !v.pending || now_ms.wrapping_sub(v.drawn_at) < DRAW_MS {
            return false;
        }
        if mouse && v.acc != (0, 0) {
            // 감도·뒤집기를 적용해 MSX 가 받는 방향 그대로
            let (ax, ay) = v.acc;
            let dx = if st.mcfg.inv_x { -ax } else { ax };
            let dy = if st.mcfg.inv_y { -ay } else { ay };
            if v.n == TRAIL {
                v.trail.copy_within(1.., 0);
                v.n -= 1;
            }
            v.trail[v.n] = v.at;
            v.n += 1;
            let step = |at: i32, d: i32, max: i32| {
                (at + d.saturating_mul(st.mcfg.sens) / 100).clamp(16, max - 16)
            };
            v.at = (step(v.at.0, dx, PAD_W), step(v.at.1, dy, PAD_H));
            (v.last, v.acc, v.fade_at) = ((ax, ay), (0, 0), now_ms);
        }
        (v.drawn_at, v.pending) = (now_ms, false);
        true
    }

    fn rows(&self, st: &InputState) -> ([Row; MAX_ROWS], usize) {
        let mut r = [Row::NoDev; MAX_ROWS];
        let mut n = 0;
        let mut put = |x: Row| {
            if n < MAX_ROWS {
                r[n] = x;
                n += 1;
            }
        };
        if self.tab == TAB_MOUSE {
            put(Row::Head(0));
            let nd = st.set.count();
            for d in 0..nd {
                put(Row::Dev(d));
            }
            if nd == 0 {
                put(Row::NoDev);
            }
            put(Row::Head(1));
            put(Row::Sens);
            put(Row::MouseUse);
            put(Row::MsxPort);
            put(Row::InvX);
            put(Row::InvY);
        } else {
            for (p, &mode) in st.joy.mode.iter().enumerate() {
                put(Row::Port(p));
                if mode == joyin::MODE_KEYS {
                    for k in 0..6 {
                        put(Row::Key(p, k));
                    }
                }
            }
        }
        (r, n)
    }

    fn selectable(r: Row) -> bool {
        !matches!(r, Row::Head(_) | Row::NoDev)
    }

    /// 고른 줄이 머리·빈 줄이면 다음 고를 수 있는 줄로
    fn settle(&mut self, st: &InputState) {
        let (rows, n) = self.rows(st);
        self.sel = self.sel.min(n.saturating_sub(1));
        if !Self::selectable(rows[self.sel]) {
            self.step_sel(st, true);
        }
    }

    fn step_sel(&mut self, st: &InputState, down: bool) {
        let (rows, n) = self.rows(st);
        let mut i = self.sel.min(n.saturating_sub(1));
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if Self::selectable(rows[i]) {
                break;
            }
        }
        self.sel = i;
    }

    /// 키를 잡는 중일 때 PC 키(스캔 코드) 하나를 받는다. Esc(0x01)는 취소. 바뀌었으면 `Changed`.
    pub fn capture(&mut self, st: &mut InputState, scan: u8) -> InEvent {
        let Some((p, k)) = self.cap.take() else {
            return InEvent::None;
        };
        if scan == 0x01 {
            return InEvent::None;
        }
        st.joy.keys[p][k] = scan;
        InEvent::Changed
    }

    /// 키 하나를 처리한다 (키를 잡는 중이면 [`InputWin::capture`] 를 쓴다).
    pub fn key(&mut self, k: Key, st: &mut InputState) -> InEvent {
        self.settle(st);
        let (rows, _) = self.rows(st);
        let row = rows[self.sel];
        match k {
            Key::Tab => {
                self.set_tab(self.tab ^ 1);
                self.settle(st);
                return InEvent::None;
            }
            Key::Up => {
                self.step_sel(st, false);
                return InEvent::None;
            }
            Key::Down => {
                self.step_sel(st, true);
                return InEvent::None;
            }
            Key::Esc => return InEvent::Close,
            _ => {}
        }
        let dir: i32 = match k {
            Key::Left => -1,
            Key::Right => 1,
            Key::Enter => 0,
            _ => return InEvent::None,
        };
        match row {
            Row::Port(p) => {
                let m = i32::from(st.joy.mode[p]);
                let nm = (m + if dir == 0 { 1 } else { dir }).rem_euclid(4);
                st.joy.mode[p] = nm as u8;
                InEvent::Changed
            }
            Row::Key(p, i) => {
                if dir == 0 {
                    self.cap = Some((p, i));
                }
                InEvent::None
            }
            Row::Dev(d) => {
                let Some((kind, _id, off)) = st.set.get(d) else {
                    return InEvent::None;
                };
                st.set.set_off(d, !off);
                if kind.is_touchpad() {
                    st.touchpad = Some(off); // 지금 꺼져 있었으면 이제 켬
                } else if off {
                    st.off_mask &= !(1 << d);
                } else {
                    st.off_mask |= 1 << d;
                }
                InEvent::Changed
            }
            Row::MouseUse => {
                st.mcfg.on = !st.mcfg.on;
                InEvent::Changed
            }
            Row::Sens => {
                let step = if dir == 0 { SENS_STEP } else { dir * SENS_STEP };
                let mut s = st.mcfg.sens + step;
                if s > 400 {
                    s = 25;
                } else if s < 25 {
                    s = 400;
                }
                st.mcfg.sens = s;
                InEvent::Changed
            }
            Row::InvX => {
                st.mcfg.inv_x = !st.mcfg.inv_x;
                InEvent::Changed
            }
            Row::InvY => {
                st.mcfg.inv_y = !st.mcfg.inv_y;
                InEvent::Changed
            }
            Row::MsxPort => {
                // 끔 → 포트 1 → 포트 2 → 끔
                let cur = i32::from(st.mouse_port) + 1; // 0 끔 · 1 포트 1 · 2 포트 2
                let nc = (cur + if dir == 0 { 1 } else { dir }).rem_euclid(3);
                st.mouse_port = (nc - 1) as i8;
                st.port_explicit = true;
                InEvent::Changed
            }
            Row::Head(_) | Row::NoDev => InEvent::None,
        }
    }

    /// 그린다. 그린 사각형.
    pub fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        st: &InputState,
        env: &Env<'_>,
    ) -> (u32, u32, u32, u32) {
        self.settle(st);
        if uifont::ready() {
            self.draw_new(c, st, env);
            return crate::browse_ui::card_rect(c);
        }
        let (rows, n) = self.rows(st);
        let mut name = [[0u8; 64]; MAX_ROWS];
        let mut info = [[0u8; 64]; MAX_ROWS];
        let (mut nl, mut il) = ([0usize; MAX_ROWS], [0usize; MAX_ROWS]);
        for i in 0..n {
            let mut nw = Fill {
                b: &mut name[i],
                n: 0,
            };
            let mut iw = Fill {
                b: &mut info[i],
                n: 0,
            };
            fill_row(rows[i], st, env, &mut nw, &mut iw, self.cap);
            (nl[i], il[i]) = (nw.n, iw.n);
        }
        let mut header = [false; MAX_ROWS];
        for i in 0..n {
            header[i] = matches!(rows[i], Row::Head(_));
        }
        let help = [tr(S::InputHelp), tr(S::JoyNote)];
        let tab = tr(if self.tab == TAB_MOUSE {
            S::TabMouse
        } else {
            S::TabJoy
        });
        let mut tb = [0u8; 96];
        let title = text_of(&mut tb, format_args!("X86MSX R - {} - {tab}", tr(S::InputSet)));
        let mut v = FileView {
            title,
            help: &help,
            notes: &[],
            empty: "",
            sel: self.sel,
            top: self.top,
        };
        let row = |i: usize| FileRow {
            name: core::str::from_utf8(&name[i][..nl[i]]).unwrap_or(""),
            dir: header[i],
            size: 0,
            info: Some(core::str::from_utf8(&info[i][..il[i]]).unwrap_or("")),
        };
        let r = v.draw(c, f, sc, n, &row);
        (self.sel, self.top) = (v.sel, v.top);
        self.test_at = (0, 0, 0, 0);
        self.tab_hit = [(0, 0, 0, 0); 2];
        r
    }

    /// 시험 칸만 다시 그린다 (창을 그린 뒤에만). 바뀐 사각형 `(x0, y0, x1, y1)`, 시험 칸이 없는 모양이면 `None`
    pub fn draw_test(
        &mut self,
        c: &mut Canvas<'_>,
        st: &InputState,
        env: &Env<'_>,
    ) -> Option<(u32, u32, u32, u32)> {
        let (x, y, w, h) = self.test_at;
        if w == 0 || x + w > c.w || y + h > c.h {
            return None;
        }
        let k = Scale::of(c.w, c.h);
        rect(c, x, y, w, h, CARD);
        self.test(c, k, st, env);
        Some((x, y, x + w, y + h))
    }

    fn test(&self, c: &mut Canvas<'_>, k: Scale, st: &InputState, env: &Env<'_>) {
        match (self.tab == TAB_MOUSE, env.art.mouse) {
            (true, Some(a)) => self.mouse_stage(c, k, env.store, &a),
            (true, None) => self.mouse_test(c, k),
            _ => self.joy_test(c, k, st, env),
        }
    }

    /// 새 모양: 탭 단추 둘, 시험 칸, 그 아래 설정 줄
    fn draw_new(&mut self, c: &mut Canvas<'_>, st: &InputState, env: &Env<'_>) {
        let (rows, n) = self.rows(st);
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let help = [tr(if self.tab == TAB_MOUSE { S::InputHelp } else { S::InHelpJoy })];
        let mut keys = [("", ""); 12];
        let mut notes = [""; 4];
        let (nk, _) = crate::ui::split_hints(&help, &mut keys, &mut notes);
        // 조이스틱 탭의 Enter 는 "키 바꾸기" 라서 안내에 남긴다
        crate::browse_ui::keep_enter(self.tab == TAB_JOY);
        let f = frame(c, k, 720, 760, tr(S::InputSet), "", "X86MSX", &keys[..nk]);
        crate::browse_ui::keep_enter(false);
        let (x, w) = (f.x + p(15), f.w.saturating_sub(p(30)));
        // 탭 단추
        let ty = f.body_y + p(6);
        let half = w.saturating_sub(p(8)) / 2;
        for (i, name) in [S::InTabMouse, S::TabJoy].into_iter().enumerate() {
            let tx = x + i as u32 * (half + p(8));
            let on = i == usize::from(self.tab);
            if on {
                rrect(c, tx, ty, half, p(36), p(9), ACC);
            } else {
                boxed(c, tx, ty, half, p(36), p(9), k.line(), EDGE, OFF);
            }
            let col = if on { [255; 3] } else { MUTED };
            um::center(c, Face::Semi, tx, ty, half, p(36), tr(name), p(15), col);
            self.tab_hit[i] = (tx, ty, half, p(36));
        }
        // 시험 칸
        let test_y = ty + p(44);
        let test_h = p(match (self.tab == TAB_MOUSE, env.art.mouse.is_some()) {
            (true, true) => 268,
            (true, false) => 250,
            _ => 304,
        });
        self.test_at = (x, test_y, w, test_h);
        self.test(c, k, st, env);
        // 설정 줄: 높이 36 (구역 머리도). 고른 줄이 보이게 첫 줄을 맞춘다
        let top = test_y + test_h + p(4);
        let bottom = f.cmd_y.saturating_sub(p(6));
        if self.tab == TAB_MOUSE {
            self.top = 0;
            return self.mouse_tiles(c, k, (x, top, w, bottom), &rows[..n], st);
        }
        let rh = p(36).max(1);
        let avail = bottom.saturating_sub(top);
        let vis = ((avail / rh) as usize).max(1);
        let mut first = self.top.min(n.saturating_sub(vis));
        if self.sel <= first {
            first = self.sel.saturating_sub(usize::from(
                self.sel > 0 && matches!(rows[self.sel - 1], Row::Head(_)),
            ));
        }
        if self.sel >= first + vis {
            first = self.sel + 1 - vis;
        }
        self.top = first;
        let rw = if n > vis { w.saturating_sub(p(12)) } else { w };
        bar(
            c,
            k,
            x + w - p(6),
            top + p(4),
            avail.saturating_sub(p(8)),
            first,
            vis,
            n,
        );
        for (i, &row) in rows[..n].iter().enumerate().skip(first).take(vis) {
            let y = top + (i - first) as u32 * rh;
            let mut nb = [0u8; 64];
            let mut ib = [0u8; 64];
            let mut nw = Fill { b: &mut nb, n: 0 };
            let mut iw = Fill { b: &mut ib, n: 0 };
            fill_row(row, st, env, &mut nw, &mut iw, self.cap);
            let (nl, il) = (nw.n, iw.n);
            let name = core::str::from_utf8(&nb[..nl]).unwrap_or("");
            let info = core::str::from_utf8(&ib[..il]).unwrap_or("");
            let info = info.trim_matches(['◀', '▶', ' ']);
            if let Row::Head(_) = row {
                um::section(c, k, x, y, rw, name, um::SECTION);
                continue;
            }
            let sel = i == self.sel;
            um::row_bg(c, k, x, y, rw, rh, sel);
            let indent = match row {
                Row::Key(..) => p(52),
                Row::Port(_) => p(48),
                _ => p(16),
            };
            let color = if row == Row::NoDev {
                FAINT
            } else if sel {
                ACC
            } else {
                TEXT
            };
            let face = if sel { Face::Semi } else { Face::Regular };
            let right = x + rw - p(12);
            let on = match row {
                Row::Dev(d) => st.set.get(d).map(|(_, _, off)| !off),
                Row::MouseUse => Some(st.mcfg.on),
                Row::InvX => Some(st.mcfg.inv_x),
                Row::InvY => Some(st.mcfg.inv_y),
                _ => None,
            };
            let mid = |h: u32| y + rh.saturating_sub(h) / 2;
            let mut used = 0;
            match row {
                Row::Port(port) => {
                    // 포트 번호 동그라미, 값 양옆 화살표
                    let lit = st.joy.mode[port] != joyin::MODE_NONE;
                    dot(c, x + p(27), y + rh / 2, p(11), if lit { ACC } else { OFF });
                    let num = if port == 0 { "1" } else { "2" };
                    let col = if lit { DARK } else { MUTED };
                    um::center(c, Face::Bold, x + p(16), mid(p(22)), p(22), p(22), num, p(12), col);
                    let arrow = if sel { ACC } else { FAINT };
                    let aw = p(18);
                    um::center(c, Face::Semi, right - aw, y, aw, rh, "▶", p(11), arrow);
                    let tw = uifont::width(Face::Semi, info, p(13)).min(rw / 2);
                    let tx = right - aw - p(6) - tw;
                    let col = if lit { um::VALUE } else { MUTED };
                    uifont::draw(c, Face::Semi, tx, y, rh, info, p(13), col, tw);
                    um::center(c, Face::Semi, tx - p(6) - aw, y, aw, rh, "◀", p(11), arrow);
                    used = tw + 2 * aw + p(12);
                }
                Row::Key(port, key) => {
                    // 포트 줄에서 내려오는 가지 선
                    let gx = x + p(27);
                    let gh = if key == 5 { rh / 2 } else { rh };
                    rect(c, gx, y, k.line(), gh, EDGE);
                    rect(c, gx, y + rh / 2, p(14), k.line(), EDGE);
                    used = um::chip_right(c, k, right, y, rh, info, self.cap == Some((port, key)));
                }
                Row::Sens => {
                    // 미끄럼 막대 + 값
                    let vw = p(56);
                    uifont::draw(c, Face::Mono, right - vw + p(8), y, rh, info, p(13), um::VALUE, vw);
                    let (tw, tx) = (p(170), right - vw - p(170));
                    rrect(c, tx, mid(p(6)), tw, p(6), p(3), OFF);
                    let fill = tw * (st.mcfg.sens.clamp(25, 400) - 25) as u32 / 375;
                    rrect(c, tx, mid(p(6)), fill.max(p(6)), p(6), p(3), ACC);
                    // 100% 자리 눈금
                    rect(c, tx + tw * 75 / 375, mid(p(14)), k.line(), p(14), EDGE);
                    dot(c, tx + fill.max(p(3)), y + rh / 2, p(9), DARK);
                    dot(c, tx + fill.max(p(3)), y + rh / 2, p(7), if sel { LIT } else { TEXT });
                    used = vw + tw + p(12);
                }
                Row::MsxPort => {
                    // 세 칸 가운데 하나: 끔 · 1 · 2
                    let (sw, gap) = (p(58), p(6));
                    let cur = (i32::from(st.mouse_port) + 1).clamp(0, 2) as u32;
                    for (j, name) in [tr(S::Off), "1", "2"].into_iter().enumerate() {
                        let sx = right - (3 - j as u32) * sw - (2 - j as u32) * gap;
                        let lit = j as u32 == cur;
                        if lit {
                            rrect(c, sx, mid(p(24)), sw, p(24), p(12), ACC);
                        } else {
                            boxed(c, sx, mid(p(24)), sw, p(24), p(12), k.line(), EDGE, OFF);
                        }
                        let col = if lit { DARK } else { MUTED };
                        um::center(c, Face::Semi, sx, mid(p(24)), sw, p(24), name, p(12), col);
                    }
                    used = 3 * sw + 2 * gap;
                }
                _ => {
                    if let Some(on) = on {
                        um::switch(c, k, right - p(44), mid(p(24)), on);
                        used = p(44);
                    } else if !info.is_empty() {
                        used = uifont::width(Face::Mono, info, p(13)).min(rw * 3 / 5);
                        uifont::draw(c, Face::Mono, right - used, y, rh, info, p(13), um::VALUE, used);
                    }
                }
            }
            uifont::draw(
                c,
                face,
                x + indent,
                y,
                rh,
                name.trim_start(),
                p(14),
                color,
                rw.saturating_sub(indent + used + p(24)),
            );
        }
    }

    /// 마우스 시험 칸: 움직인 대로 점과 자취, 단추·휠
    fn mouse_test(&self, c: &mut Canvas<'_>, k: Scale) {
        let (x, y, w, _) = self.test_at;
        let p = |v: u32| k.p(v);
        let v = &self.vis;
        let head = tr(S::InTestMouse);
        uifont::draw(c, Face::Semi, x + p(4), y, p(24), head, p(12), um::SECTION, w * 3 / 5);
        if let Some(kind) = v.p.kind {
            let mut b = [0u8; 96];
            let t = filled(&mut b, tr(S::InMoving), format_args!("{}", kind.name()));
            right_text(c, x + w - p(4), y, p(24), t, p(12), GREEN);
        }
        // 움직임 판
        let (px, py, pw, ph) = (x, y + p(26), w.saturating_sub(p(150)), p(PAD_H as u32));
        shade(c, k, px, py, pw, ph, p(10), PANEL, DEEP);
        for i in 1..8 {
            let col = if i == 4 { EDGE } else { GRID };
            rect(c, px + i * pw / 8, py + p(8), k.line(), ph - p(16), col);
        }
        for i in 1..4 {
            let col = if i == 2 { EDGE } else { GRID };
            rect(c, px + p(8), py + i * ph / 4, pw - p(16), k.line(), col);
        }
        // 네 귀의 꺾쇠
        for (cx, cy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (bx, by) = (px + p(10) + cx * (pw - p(34)), py + p(10) + cy * (ph - p(34)));
            rect(c, bx, by + cy * p(12), p(14), p(2), HALO);
            rect(c, bx + cx * p(12), by, p(2), p(14), HALO);
        }
        let spot = |at: (i32, i32)| {
            (
                px + at.0 as u32 * pw / PAD_W as u32,
                py + at.1 as u32 * ph / PAD_H as u32,
            )
        };
        for (i, &at) in v.trail[..v.n].iter().enumerate() {
            // 오래된 것일수록 작고 어둡게
            let age = (i + TRAIL - v.n) as u32 + 2;
            let col = LIT.map(|c| (u32::from(c) * age / (TRAIL as u32 + 2)) as u8);
            let (cx, cy) = spot(at);
            dot(c, cx, cy, p(2 + age / 4), col);
        }
        let (cx, cy) = spot(v.at);
        dot(c, cx, cy, p(24), mix(DEEP, LIT, 24));
        dot(c, cx, cy, p(18), mix(DEEP, LIT, 56));
        dot(c, cx, cy, p(13), LIT);
        dot(c, cx, cy, p(9), DEEP);
        dot(c, cx, cy, p(4), LIT);
        let mut b = [0u8; 48];
        let t = text_of(&mut b, format_args!("X {:+}  Y {:+}", v.last.0, v.last.1));
        let tw = uifont::width(Face::Mono, t, p(11)) + p(18);
        boxed(c, px + p(14), py + ph - p(36), tw, p(22), p(11), k.line(), EDGE, PANEL);
        um::center(c, Face::Mono, px + p(14), py + ph - p(36), tw, p(22), t, p(11), TEXT);
        // 마우스 그림: 왼쪽·오른쪽 단추, 휠
        let (mx, my) = (x + w - p(128), y + p(30));
        rrect(c, mx + p(6), my + p(10), p(110), p(168), p(52), DEEP); // 그림자
        rrect(c, mx - p(2), my - p(2), p(114), p(172), p(54), RIM);
        shade(c, k, mx, my, p(110), p(168), p(52), SHELL, BODY);
        let down = |bit: u8| v.p.buttons & bit != 0;
        for (bit, at, name) in [(1u8, 6, S::InLeft), (2, 57, S::InRight)] {
            if down(bit) {
                rrect(c, mx + p(at) - p(3), my + p(5), p(53), p(70), p(23), mix(SHELL, LIT, 90));
            }
            let fill = if down(bit) { ACC } else { CAP };
            rrect(c, mx + p(at), my + p(8), p(47), p(64), p(20), fill);
            let col = if down(bit) { ACC } else { MUTED };
            um::center(c, Face::Semi, mx + p(at), my + p(76), p(47), p(20), tr(name), p(11), col);
        }
        // 손바닥 자리의 작은 불
        dot(c, mx + p(55), my + p(128), p(5), if v.p.kind.is_some() { GREEN } else { OFF });
        let turn = down(4) || v.wheel != 0;
        rrect(c, mx + p(45), my + p(18), p(20), p(44), p(10), SHELL);
        rrect(c, mx + p(48), my + p(21), p(14), p(38), p(7), if turn { LIT } else { RIM });
        let arrow = match v.wheel {
            0 => "",
            d if d > 0 => "▲",
            _ => "▼",
        };
        let mut b = [0u8; 48];
        let t = text_of(&mut b, format_args!("{} {arrow}", tr(S::InWheel)));
        let col = if v.wheel != 0 { LIT } else { MUTED };
        um::center(c, Face::Semi, mx, my + p(174), p(110), p(20), t, p(12), col);
    }

    /// 마우스 무대: 왼쪽은 움직임 판, 오른쪽은 책상 위의 마우스(누른 단추·휠에 불)
    fn mouse_stage(&self, c: &mut Canvas<'_>, k: Scale, store: &[u8], a: &MouseArt) {
        let (x, y, w, h) = self.test_at;
        let p = |v: u32| k.p(v);
        let v = &self.vis;
        let pw = w * 62 / 100;
        // 움직임 판: 점 무늬
        shade(c, k, x, y, pw - p(6), h, p(12), PANEL, DEEP);
        let step = p(24).max(1);
        let mut gy = y + step / 2;
        while gy + p(4) < y + h {
            let mut gx = x + step / 2;
            while gx + p(4) < x + pw - p(6) {
                rect(c, gx, gy, p(2), p(2), GRID);
                gx += step;
            }
            gy += step;
        }
        uifont::draw(c, Face::Semi, x + p(14), y + p(8), p(22), tr(S::InTestMouse), p(12), um::SECTION, pw - p(40));
        let (ax, ay, aw, ah) = (x + p(8), y + p(34), pw - p(22), h - p(44));
        let spot = |at: (i32, i32)| (ax + at.0 as u32 * aw / PAD_W as u32, ay + at.1 as u32 * ah / PAD_H as u32);
        for (i, &at) in v.trail[..v.n].iter().enumerate() {
            let age = (i + TRAIL - v.n) as u32 + 2;
            let (cx, cy) = spot(at);
            dot(c, cx, cy, p(2 + age / 4), mix(DEEP, LIT, age * 256 / (TRAIL as u32 + 2)));
        }
        let (cx, cy) = spot(v.at);
        dot(c, cx, cy, p(24), mix(DEEP, LIT, 24));
        dot(c, cx, cy, p(18), mix(DEEP, LIT, 56));
        dot(c, cx, cy, p(13), LIT);
        dot(c, cx, cy, p(9), DEEP);
        dot(c, cx, cy, p(4), LIT);
        let mut b = [0u8; 48];
        let t = text_of(&mut b, format_args!("X {:+}  Y {:+}", v.last.0, v.last.1));
        let tw = uifont::width(Face::Mono, t, p(11)) + p(22);
        boxed(c, x + p(14), y + h - p(34), tw, p(22), p(11), k.line(), EDGE, PANEL);
        um::center(c, Face::Mono, x + p(14), y + h - p(34), tw, p(22), t, p(11), TEXT);
        // 책상 위의 마우스
        let (sx, sw) = (x + pw, w - pw);
        desk(c, k, sx, y, sw, h);
        if let Some(kind) = v.p.kind {
            let name = kind.name();
            // 줄 그림을 피해 왼쪽 위에
            uifont::draw(c, Face::Regular, sx + p(10), y + p(6), p(18), name, p(10), GREEN, sw * 58 / 100);
        }
        let (mx, my) = ((sx + sw / 2) as i32 - a.base.w as i32 / 2, (y + p(8)) as i32);
        blit(c, store, &a.base, mx, my);
        let wheel = v.p.buttons & 4 != 0 || v.wheel != 0;
        let lit = usize::from(v.p.buttons & 3) | usize::from(wheel) << 2;
        if lit != 0 {
            blit(c, store, &a.lit[lit - 1], mx + a.lit_at.0, my + a.lit_at.1);
        }
        // 꼬리표: 왼쪽 · 오른쪽 · 휠
        let mut wb = [0u8; 48];
        let arrow = match v.wheel {
            0 => "",
            d if d > 0 => " ▲",
            _ => " ▼",
        };
        let wt = text_of(&mut wb, format_args!("{}{arrow}", tr(S::InWheel)));
        let tags = [(tr(S::InLeft), v.p.buttons & 1 != 0), (tr(S::InRight), v.p.buttons & 2 != 0), (wt, wheel)];
        let widths = tags.map(|(t, _)| uifont::width(Face::Semi, t, p(11)) + p(20));
        let total: u32 = widths.iter().sum::<u32>() + 2 * p(6);
        let mut tx = sx + sw.saturating_sub(total) / 2;
        for ((t, on), tw) in tags.into_iter().zip(widths) {
            let ty = y + h - p(30);
            if on {
                rrect(c, tx, ty, tw, p(20), p(10), ACC);
            } else {
                boxed(c, tx, ty, tw, p(20), p(10), k.line(), EDGE, OFF);
            }
            um::center(c, Face::Semi, tx, ty, tw, p(20), t, p(11), if on { DARK } else { MUTED });
            tx += tw + p(6);
        }
    }

    /// 마우스 탭의 설정: 장치는 카드 두 장씩, 설정은 타일 (자리가 모자라면 낮은 모양)
    fn mouse_tiles(&self, c: &mut Canvas<'_>, k: Scale, area: (u32, u32, u32, u32), rows: &[Row], st: &InputState) {
        let (x, top, w, bottom) = area;
        let p = |v: u32| k.p(v);
        let nd = rows.iter().filter(|r| matches!(r, Row::Dev(_) | Row::NoDev)).count() as u32;
        let need = |dh: u32, sh: u32, th: u32, g: u32| 2 * p(22) + nd.div_ceil(2) * (p(dh) + p(g)) + p(sh) + 2 * p(th) + 2 * p(g);
        let small = top + need(46, 70, 62, 8) > bottom;
        let (dh, sh, th, g) = if small { (p(36), p(50), p(44), p(6)) } else { (p(46), p(70), p(62), p(8)) };
        let half = w.saturating_sub(g) / 2;
        let mut y = top;
        let (mut col, mut devs) = (0u32, 0u32);
        for (i, &row) in rows.iter().enumerate() {
            let sel = i == self.sel;
            let mut nb = [0u8; 64];
            let mut ib = [0u8; 64];
            let mut nw = Fill { b: &mut nb, n: 0 };
            let mut iw = Fill { b: &mut ib, n: 0 };
            fill_row(row, st, &Env::default(), &mut nw, &mut iw, None);
            let (nl, il) = (nw.n, iw.n);
            let name = core::str::from_utf8(&nb[..nl]).unwrap_or("");
            let info = core::str::from_utf8(&ib[..il]).unwrap_or("");
            let info = info.trim_matches(['◀', '▶', ' ']);
            // 자리
            let (tx, ty, tw, hh) = match row {
                Row::Head(_) => {
                    if col != 0 {
                        (col, y) = (0, y + dh + g);
                    }
                    uifont::draw(c, Face::Semi, x + p(4), y, p(22), name, p(11), um::SECTION, w);
                    y += p(22);
                    continue;
                }
                Row::Dev(_) | Row::NoDev => {
                    devs += 1;
                    let r = (x + col * (half + g), y, half, dh);
                    col ^= 1;
                    if col == 0 || devs == nd {
                        (col, y) = (0, y + dh + g);
                    }
                    r
                }
                Row::Sens => {
                    let r = (x, y, w, sh);
                    y += sh + g;
                    r
                }
                _ => {
                    let r = (x + col * (half + g), y, half, th);
                    col ^= 1;
                    if col == 0 {
                        y += th + g;
                    }
                    r
                }
            };
            if ty + hh > bottom + p(6) {
                continue;
            }
            boxed(c, tx, ty, tw, hh, p(10), k.line(), if sel { ACC } else { TLINE }, if sel { TSEL } else { TILE });
            let right = tx + tw - p(12);
            let mid = |h: u32| ty + hh.saturating_sub(h) / 2;
            let ink = if row == Row::NoDev {
                FAINT
            } else if sel {
                ACC
            } else {
                TEXT
            };
            let note = match row {
                Row::Sens => Some(S::InNoteSens),
                Row::MouseUse => Some(S::InNoteUse),
                Row::MsxPort => Some(S::InNotePort),
                Row::InvX => Some(S::InNoteInvx),
                Row::InvY => Some(S::InNoteInvy),
                _ => None,
            };
            let on = match row {
                Row::Dev(d) => st.set.get(d).map(|(_, _, off)| !off),
                Row::MouseUse => Some(st.mcfg.on),
                Row::InvX => Some(st.mcfg.inv_x),
                Row::InvY => Some(st.mcfg.inv_y),
                _ => None,
            };
            let mut used = 0;
            if let Some(on) = on {
                um::switch(c, k, right - p(44), mid(p(24)), on);
                used = p(56);
            }
            match row {
                Row::Sens => {
                    // 미끄럼 막대와 큰 숫자
                    let vw = p(74);
                    let pw = uifont::width(Face::Mono, info, p(19));
                    uifont::draw(c, Face::Mono, right - pw, ty, hh, info, p(19), um::VALUE, pw);
                    let (sx, ex) = (tx + p(150), right - vw);
                    let (tl, cy) = (ex.saturating_sub(sx), ty + hh / 2 - if small { 0 } else { p(4) });
                    rrect(c, sx, cy - p(4), tl, p(8), p(4), PANEL);
                    let pos = |v: u32| tl * (v.clamp(25, 400) - 25) / 375;
                    let fill = pos(st.mcfg.sens.clamp(25, 400) as u32);
                    rrect(c, sx, cy - p(4), fill.max(p(8)), p(8), p(4), ACC);
                    if !small {
                        for (v, t) in [(25, "25"), (100, "100"), (400, "400")] {
                            let lw = uifont::width(Face::Mono, t, p(9));
                            let lx = (sx + pos(v)).saturating_sub(lw / 2);
                            uifont::draw(c, Face::Mono, lx, cy + p(12), p(12), t, p(9), FAINT, lw);
                        }
                    }
                    dot(c, sx + fill, cy, p(11), ACC);
                    dot(c, sx + fill, cy, p(7), [255; 3]);
                    used = tw.saturating_sub(p(150));
                }
                Row::MsxPort => {
                    // 세 칸 가운데 하나: 끔 · 1 · 2
                    let (sw, gap) = (p(44), p(4));
                    let all = 3 * sw + 2 * gap + p(8);
                    rrect(c, right - all, mid(p(30)), all, p(30), p(15), PANEL);
                    let cur = (i32::from(st.mouse_port) + 1).clamp(0, 2) as u32;
                    for (j, t) in [tr(S::Off), "1", "2"].into_iter().enumerate() {
                        let sx = right - p(4) - (3 - j as u32) * sw - (2 - j as u32) * gap;
                        let lit = j as u32 == cur;
                        if lit {
                            rrect(c, sx, mid(p(22)), sw, p(22), p(11), ACC);
                        }
                        um::center(c, Face::Semi, sx, mid(p(22)), sw, p(22), t, p(12), if lit { DARK } else { MUTED });
                    }
                    used = all + p(12);
                }
                _ => {}
            }
            let nw = tw.saturating_sub(used + p(24));
            match note {
                Some(n) if !small => {
                    uifont::draw(c, Face::Semi, tx + p(12), ty + p(9), p(20), name, p(13), ink, nw);
                    uifont::draw(c, Face::Regular, tx + p(12), ty + p(31), p(16), tr(n), p(10), MUTED, nw);
                }
                _ => {
                    uifont::draw(c, Face::Semi, tx + p(12), ty, hh, name, p(13), ink, nw);
                }
            }
        }
    }

    /// 조이스틱 시험 칸: 패드 그림과 MSX 가 읽는 값
    fn joy_test(&self, c: &mut Canvas<'_>, k: Scale, st: &InputState, env: &Env<'_>) {
        let (x, y, w, _) = self.test_at;
        let p = |v: u32| k.p(v);
        let v = &self.vis;
        let bits = v.p.pad.unwrap_or(0);
        let head = tr(S::InTestJoy);
        uifont::draw(c, Face::Semi, x + p(4), y, p(24), head, p(12), um::SECTION, w * 3 / 5);
        // 보여 주는 패드: 그 포트가 고른 패드, 아니면 첫째
        let port = usize::from(v.p.port).min(1);
        let idx = st.joy.pad_of(port).unwrap_or(0).min(1);
        let mut b = [0u8; 96];
        let t = match v.p.pad {
            Some(_) => filled(
                &mut b,
                tr(S::InPadOn),
                format_args!("{}", env.pad[idx].unwrap_or("USB gamepad")),
            ),
            None => tr(S::InPadOff),
        };
        let col = if v.p.pad.is_some() { GREEN } else { MUTED };
        right_text(c, x + w - p(4), y, p(24), t, p(12), col);
        let (px, py) = (x, y + p(26));
        if let Some(a) = env.art.joy {
            desk(c, k, px, py, w, p(240));
            if st.joy.mode[port] >= joyin::MODE_PAD1 {
                // 패드의 무엇이 MSX 의 무엇인지
                let mut b = [0u8; 96];
                let t = text_of(&mut b, format_args!("{}  ·  A · X = A  ·  B · Y = B", tr(S::InMapDir)));
                uifont::draw(c, Face::Regular, px + p(14), py + p(8), p(18), t, p(11), MUTED, w - p(28));
            }
            for (q, &mode) in st.joy.mode.iter().enumerate() {
                let cx = px + w * if q == 0 { 30 } else { 70 } / 100;
                let (jx, jy) = (cx as i32 - a.base.w as i32 / 2, (py + p(12)) as i32);
                // 정말 연결이 없는 포트(없음, 또는 고른 게임패드가 안 꽂힘)는 흐리게
                let pad = mode.checked_sub(joyin::MODE_PAD1).map(|i| usize::from(i).min(1));
                let gone = mode == joyin::MODE_NONE || pad.is_some_and(|i| env.pad[i].is_none());
                if gone {
                    blit(c, env.store, &a.dim, jx, jy);
                } else {
                    // 보여 주는 포트만 지금 누른 대로, 다른 포트는 가만히
                    let val = if q == port { v.p.value } else { 0 };
                    let on = |bit: u8| i32::from(val & bit != 0);
                    blit(c, env.store, &a.base, jx, jy);
                    let lit = (val >> 4) & 3;
                    if lit != 0 {
                        blit(c, env.store, &a.btn[usize::from(lit - 1)], jx + a.btn_at.0, jy + a.btn_at.1);
                    }
                    let pose = (on(2) - on(1) + 1) * 3 + (on(8) - on(4) + 1);
                    blit(c, env.store, &a.stick[pose as usize], jx + a.stick_at.0, jy + a.stick_at.1);
                }
                // 이름표: 포트와 연결 (안 꽂힌 게임패드는 그렇게 적음)
                let kind = tr(match mode {
                    joyin::MODE_NONE => S::JoyNone,
                    joyin::MODE_KEYS => S::JoyKeys,
                    joyin::MODE_PAD1 => S::JoyPad1,
                    _ => S::JoyPad2,
                });
                let mut tb = [0u8; 96];
                let port_name = tr(if q == 0 { S::Port1 } else { S::Port2 });
                let t = if gone && pad.is_some() {
                    text_of(&mut tb, format_args!("{port_name} · {kind} {}", tr(S::PadNone)))
                } else {
                    text_of(&mut tb, format_args!("{port_name} · {kind}"))
                };
                let tw = uifont::width(Face::Semi, t, p(12)) + p(26);
                let (tx, ty) = (cx.saturating_sub(tw / 2), py + p(210));
                let lit = q == port && !gone;
                if lit {
                    rrect(c, tx, ty, tw, p(22), p(11), ACC);
                } else {
                    boxed(c, tx, ty, tw, p(22), p(11), k.line(), EDGE, OFF);
                }
                um::center(c, Face::Semi, tx, ty, tw, p(22), t, p(12), if lit { DARK } else { MUTED });
            }
        } else {
            shade(c, k, px, py, w, p(240), p(10), PANEL, DEEP);
            // 패드 뒤의 은은한 빛
            for i in 0..5u32 {
                let (gw, gh) = (p(470 - i * 44), p(206 - i * 22));
                let col = mix(mix(PANEL, DEEP, 128), HALO, 14 + i * 12);
                rrect(c, px + (w - gw) / 2, py + p(120) - gh / 2, gw, gh, gh / 2, col);
            }
            gamepad(c, k, px + w / 2, py + p(8), bits, v.p.face);
            // 어느 단추가 MSX 의 무엇인지 (패드 양옆)
            let side = w.saturating_sub(p(356)) / 2;
            um::center(c, Face::Regular, px, py + p(196), side, p(18), tr(S::InMapDir), p(11), MUTED);
            let right = px + w - side;
            um::center(c, Face::Regular, right, py + p(188), side, p(18), "A · X = MSX A", p(11), MUTED);
            um::center(c, Face::Regular, right, py + p(206), side, p(18), "B · Y = MSX B", p(11), MUTED);
        }
        // MSX 가 읽는 값: 왼쪽에 포트 이름, 옆으로 여섯 칸
        let sy = y + p(274);
        let lw = p(92);
        boxed(c, x, sy, lw, p(30), p(7), k.line(), EDGE, PANEL);
        let mut b = [0u8; 32];
        let t = text_of(&mut b, format_args!("MSX {}", tr(if port == 0 { S::Port1 } else { S::Port2 })));
        um::center(c, Face::Semi, x, sy, lw, p(30), t, p(12), um::SECTION);
        let cw = w.saturating_sub(lw + p(48)) / 6;
        let names = [
            S::JoyUp,
            S::JoyDown,
            S::JoyLeft,
            S::JoyRight,
            S::JoyBa,
            S::JoyBb,
        ];
        for (i, name) in names.into_iter().enumerate() {
            let (tx, ty) = (x + lw + p(8) + i as u32 * (cw + p(8)), sy);
            let lit = v.p.value & (1 << i) != 0;
            if lit {
                rrect(c, tx, ty, cw, p(30), p(7), ACC);
                rrect(c, tx + p(2), ty + p(2), cw - p(4), p(26), p(5), LIT);
            } else {
                boxed(c, tx, ty, cw, p(30), p(7), k.line(), EDGE, OFF);
            }
            let col = if lit { DARK } else { FAINT };
            um::center(c, Face::Semi, tx, ty, cw, p(30), tr(name), p(13), col);
        }
    }
}

const DEEP: [u8; 3] = [20, 27, 52];
const HALO: [u8; 3] = [58, 78, 150];
const SHELL: [u8; 3] = [52, 60, 82];

const TILE: [u8; 3] = [37, 44, 92];
const TLINE: [u8; 3] = [51, 60, 112];
const TSEL: [u8; 3] = [44, 53, 108];
const FLOOR: [u8; 3] = [27, 34, 72];
const FLOOR2: [u8; 3] = [20, 27, 60];

/// 물건을 올려 둘 무대: 어두운 벽과 아래쪽 책상 면
fn desk(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32) {
    let (l, r) = (k.line(), k.p(12));
    shade(c, k, x, y, w, h, r, PANEL, DEEP);
    let (top, end) = (y + h * 62 / 100, y + h - l - r);
    rrect(c, x + l, end.saturating_sub(r), w - 2 * l, 2 * r, r, FLOOR2);
    let n = end.saturating_sub(top).max(1);
    for i in 0..n {
        rect(c, x + l, top + i, w - 2 * l, 1, mix(FLOOR, FLOOR2, i * 256 / n));
    }
    rect(c, x + l, top, w - 2 * l, l, mix(FLOOR, HALO, 90));
}

/// 두 색을 섞는다 (`t` 0~256 = `b` 의 몫)
fn mix(a: [u8; 3], b: [u8; 3], t: u32) -> [u8; 3] {
    let t = t.min(256);
    core::array::from_fn(|i| ((u32::from(a[i]) * (256 - t) + u32::from(b[i]) * t) >> 8) as u8)
}

/// 테두리가 있고 위에서 아래로 색이 바뀌는 둥근 판 (`h` 는 `2r` 보다 커야 함)
#[allow(clippy::too_many_arguments)]
fn shade(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32, r: u32, top: [u8; 3], bot: [u8; 3]) {
    let l = k.line();
    rrect(c, x, y, w, h, r, EDGE);
    let (x, y, w, h, r) = (x + l, y + l, w.saturating_sub(2 * l), h.saturating_sub(2 * l), r.saturating_sub(l));
    if h <= 2 * r || w == 0 {
        return rrect(c, x, y, w, h, r, top);
    }
    rrect(c, x, y, w, 2 * r, r, top);
    rrect(c, x, y + h - 2 * r, w, 2 * r, r, bot);
    let n = h - 2 * r;
    for i in 0..n {
        rect(c, x, y + r + i, w, 1, mix(top, bot, i * 256 / n));
    }
}

const BODY: [u8; 3] = [34, 38, 50];
const SHEEN: [u8; 3] = [44, 50, 66];
const RIM: [u8; 3] = [84, 96, 124];
const CARBON: [u8; 3] = [20, 23, 32];
const CAP: [u8; 3] = [14, 16, 22];
const LED: [u8; 3] = [0xe0, 0x3c, 0x3c];

/// 게임패드 그림 (넥시우스 무선 패드 모양: 위 왼쪽 스틱, 아래 왼쪽 십자키, 가운데 아래 오른쪽 스틱, 위 오른쪽 Y X B A).
/// 좌표는 패드 사진의 점(가로 가운데 488, 맨 위 90)을 1280×800 기준 0.39 배. `cx` = 가운데, `top` = 맨 위 (화면 점)
fn gamepad(c: &mut Canvas<'_>, k: Scale, cx: u32, top: u32, bits: u8, face: u8) {
    let len = |v: i32| k.p(v.unsigned_abs() * 39 / 100);
    let sx = |x: i32| {
        if x < 488 { cx.saturating_sub(len(x - 488)) } else { cx + len(x - 488) }
    };
    let sy = |y: i32| top + len(y - 90);
    let on = |b: u8| bits & b != 0;
    // 몸: 테두리를 먼저 모두 그리고 속을 칠하면 겹친 곳에 선이 남지 않는다
    for (grow, col) in [(k.p(2).max(1), RIM), (0, BODY)] {
        let part = |c: &mut Canvas<'_>, x: i32, y: i32, w: i32, h: i32, r: i32| {
            rrect(c, sx(x) - grow, sy(y) - grow, len(w) + 2 * grow, len(h) + 2 * grow, len(r) + grow, col);
        };
        part(c, 165, 92, 140, 60, 20); // LB
        part(c, 671, 92, 140, 60, 20); // RB
        part(c, 150, 108, 676, 200, 80);
        if grow == 0 {
            rrect(c, sx(178), sy(116), len(620), len(110), len(55), SHEEN); // 윗면에 비친 빛
        }
        part(c, 215, 220, 546, 230, 60);
        for (x0, x1) in [(215, 128), (761, 848)] {
            // 손잡이: 위에서 아래로 작아지는 원을 이어 그림
            for i in 0..=12 {
                let (x, y, r) = (x0 + (x1 - x0) * i / 12, 245 + 340 * i / 12, 135 - 55 * i / 12);
                dot(c, sx(x), sy(y), len(r) + grow, col);
            }
        }
    }
    // 가운데 탄소 무늬 판, 글자, 빨간 등
    rrect(c, sx(290), sy(145), len(396), len(160), len(36), CARBON);
    um::center(c, Face::Bold, sx(390), sy(188), len(196), len(48), "NEXiUS", len(34), TEXT);
    for i in 0..4 {
        rrect(c, sx(437 + 27 * i), sy(250), len(22), len(10), len(4), LED);
    }
    // 작은 단추 넷과 글자 (패드에 적힌 대로: 위 SELECT · START, 아래 TURBO · CLEAR — 아래 둘은 패드 안에서만 쓰는 단추)
    for (x, y, bit, name) in [
        (310, 166, PAD_SELECT, "SELECT"),
        (600, 166, PAD_START, "START"),
        (366, 237, 0, "TURBO"),
        (546, 237, 0, "CLEAR"),
    ] {
        let (rim, fill) = if on(bit) { (LIT, LIT) } else { (RIM, CAP) };
        boxed(c, sx(x), sy(y), len(66), len(32), len(14), k.line(), rim, fill);
        let col = if on(bit) { LIT } else { MUTED };
        um::center(c, Face::Semi, sx(x - 20), sy(y + 33), len(106), len(28), name, len(23), col);
    }
    // 스틱 둘
    // 왼쪽 스틱은 누른 방향으로 기운다
    let lean = |plus: u8, minus: u8| 16 * (i32::from(on(plus)) - i32::from(on(minus)));
    let tilt = (lean(PAD_RIGHT, PAD_LEFT), lean(PAD_DOWN, PAD_UP));
    for (x, y, (dx, dy)) in [(212, 245, tilt), (626, 372, (0, 0))] {
        let moved = (dx, dy) != (0, 0);
        dot(c, sx(x), sy(y), len(68), if moved { ACC } else { RIM });
        dot(c, sx(x), sy(y), len(64), CAP);
        dot(c, sx(x + dx), sy(y + dy), len(46), if moved { LIT } else { OFF });
        dot(c, sx(x + dx), sy(y + dy), len(38), CARBON);
        dot(c, sx(x + dx - 10), sy(y + dy - 12), len(9), BODY);
    }
    // 십자키
    dot(c, sx(325), sy(378), len(88), CARBON);
    rrect(c, sx(298), sy(303), len(54), len(150), len(8), RIM);
    rrect(c, sx(250), sy(351), len(150), len(54), len(8), RIM);
    rrect(c, sx(302), sy(307), len(46), len(142), len(6), CAP);
    rrect(c, sx(254), sy(355), len(142), len(46), len(6), CAP);
    for (bit, x, y, mark) in [
        (PAD_UP, 302, 307, "▲"),
        (PAD_DOWN, 302, 403, "▼"),
        (PAD_LEFT, 254, 355, "◀"),
        (PAD_RIGHT, 350, 355, "▶"),
    ] {
        if on(bit) {
            rrect(c, sx(x), sy(y), len(46), len(46), len(8), LIT);
        }
        let col = if on(bit) { DARK } else { MUTED };
        um::center(c, Face::Semi, sx(x), sy(y), len(46), len(46), mark, len(26), col);
    }
    // 집 단추
    dot(c, sx(488), sy(334), len(34), RIM);
    dot(c, sx(488), sy(334), len(30), CAP);
    // Y · X · B · A: 앞 단추 넷을 따로 알면 누른 것만, 모르면(MSX 값만 있음) 같은 MSX 단추 둘을 함께
    let known = face != 0 || bits & (PAD_A | PAD_B) == 0;
    for (x, y, bit, f, name) in [
        (748, 185, PAD_B, FACE_Y, "Y"),
        (687, 247, PAD_A, FACE_X, "X"),
        (809, 247, PAD_B, FACE_B, "B"),
        (748, 309, PAD_A, FACE_A, "A"),
    ] {
        let lit = if known { face & f != 0 } else { on(bit) };
        if lit {
            dot(c, sx(x), sy(y), len(44), mix(BODY, ACC, 110));
        }
        dot(c, sx(x), sy(y), len(34), if lit { ACC } else { RIM });
        dot(c, sx(x), sy(y), len(29), if lit { LIT } else { CAP });
        let col = if lit { DARK } else { TEXT };
        um::center(c, Face::Bold, sx(x - 29), sy(y - 29), len(58), len(58), name, len(32), col);
    }
}

fn dot(c: &mut Canvas<'_>, cx: u32, cy: u32, r: u32, col: [u8; 3]) {
    rrect(c, cx.saturating_sub(r), cy.saturating_sub(r), 2 * r, 2 * r, r, col);
}

fn right_text(c: &mut Canvas<'_>, right: u32, y: u32, h: u32, s: &str, px: u32, col: [u8; 3]) {
    let w = uifont::width(Face::Regular, s, px);
    uifont::draw(c, Face::Regular, right.saturating_sub(w), y, h, s, px, col, w);
}

struct Fill<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl core::fmt::Write for Fill<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for ch in s.chars() {
            let mut t = [0u8; 4];
            let e = ch.encode_utf8(&mut t).as_bytes();
            if self.n + e.len() > self.b.len() {
                break;
            }
            self.b[self.n..self.n + e.len()].copy_from_slice(e);
            self.n += e.len();
        }
        Ok(())
    }
}

/// `b` 에 써서 글로 돌려줌
fn text_of<'a>(b: &'a mut [u8], a: core::fmt::Arguments<'_>) -> &'a str {
    let mut w = Fill { b, n: 0 };
    let _ = core::fmt::Write::write_fmt(&mut w, a);
    let n = w.n;
    core::str::from_utf8(&b[..n]).unwrap_or("")
}

/// 문구의 `{}` 자리에 `a` 를 끼워 `b` 에 씀
fn filled<'a>(b: &'a mut [u8], pattern: &str, a: core::fmt::Arguments<'_>) -> &'a str {
    let mut w = Fill { b, n: 0 };
    let _ = crate::lang::fill(&mut w, pattern, a);
    let n = w.n;
    core::str::from_utf8(&b[..n]).unwrap_or("")
}

fn onoff(b: bool) -> &'static str {
    if b { "[x]" } else { "[ ]" }
}

fn fill_row(
    r: Row,
    st: &InputState,
    env: &Env<'_>,
    name: &mut Fill<'_>,
    info: &mut Fill<'_>,
    cap: Option<(usize, usize)>,
) {
    use core::fmt::Write;
    match r {
        Row::Head(h) => {
            let _ = name.write_str(tr(match h {
                0 => S::InDevices,
                1 => S::InSettings,
                _ => S::InConnect,
            }));
        }
        Row::Port(p) => {
            let _ = name.write_str(tr(if p == 0 { S::Port1 } else { S::Port2 }));
            match st.joy.mode[p] {
                joyin::MODE_NONE => {
                    let _ = info.write_str(tr(S::JoyNone));
                }
                joyin::MODE_KEYS => {
                    let _ = info.write_str(tr(S::JoyKeys));
                }
                m => {
                    let idx = usize::from(m - joyin::MODE_PAD1);
                    let _ = write!(
                        info,
                        "{} {}",
                        tr(if idx == 0 { S::JoyPad1 } else { S::JoyPad2 }),
                        env.pad[idx.min(1)].unwrap_or_else(|| tr(S::PadNone))
                    );
                }
            }
        }
        Row::Key(p, k) => {
            let dirs = [
                S::JoyUp,
                S::JoyDown,
                S::JoyLeft,
                S::JoyRight,
                S::JoyBa,
                S::JoyBb,
            ];
            let _ = write!(name, "    {}", tr(dirs[k]));
            if cap == Some((p, k)) {
                let _ = info.write_str(tr(S::JoyPress));
            } else {
                let mut b = [0u8; 12];
                let n = joyin::scan_name(st.joy.keys[p][k], &mut b);
                let _ = info.write_str(core::str::from_utf8(&b[..n]).unwrap_or(""));
            }
        }
        Row::Dev(d) => {
            if let Some((kind, id, off)) = st.set.get(d) {
                let _ = write!(name, "{}", kind.name());
                if id > 0
                    && matches!(
                        kind,
                        DevKind::UsbHid | DevKind::UsbFirmware | DevKind::UsbOwn
                    )
                {
                    let _ = write!(name, " #{}", id + 1);
                }
                let _ = info.write_str(onoff(!off));
            }
        }
        Row::NoDev => {
            let _ = write!(name, "{}: {}", tr(S::MouseDev), tr(S::JoyNone));
        }
        Row::MouseUse => {
            let _ = name.write_str(tr(S::MouseUse));
            let _ = info.write_str(onoff(st.mcfg.on));
        }
        Row::Sens => {
            let _ = name.write_str(tr(S::MouseSens));
            let _ = write!(info, "◀ {}% ▶", st.mcfg.sens);
        }
        Row::MsxPort => {
            let _ = name.write_str(tr(S::MousePort));
            match st.mouse_port {
                -1 => {
                    let _ = info.write_str(tr(S::Off));
                }
                p => {
                    let _ =
                        crate::lang::fill(info, tr(S::PortN), format_args!("{}", i32::from(p) + 1));
                }
            }
        }
        Row::InvX => {
            let _ = name.write_str(tr(S::MouseInvx));
            let _ = info.write_str(onoff(st.mcfg.inv_x));
        }
        Row::InvY => {
            let _ = name.write_str(tr(S::MouseInvy));
            let _ = info.write_str(onoff(st.mcfg.inv_y));
        }
    }
}


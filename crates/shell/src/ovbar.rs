// made in Kim.T.W. 수정일 : 2026-12-01
//! 떠 있는 도구 막대(위)와 미디어 판(오른쪽) — 9.0.23 `kernel/fe_ov.inc` (`tb_draw`·`rp_draw`·`rp_layout`·`ov_show_part`·`ov_hide`).
//!
//! 포인터를 화면 맨 위끝으로 올리면 막대 + 판, 오른쪽 끝으로 가면 판만 나오고, 포인터가 떠나면 0.5 초 뒤 사라진다. 기계는 그동안 계속 돈다.
//! 막대: 기종 배지 | 모니터 · 스캔라인 | 저장 · 불러오기 · 멈춤 · 화면 저장 | 속도 네 칸 | 음량 + 음원 계기 | 메뉴 · 리셋 · 전원.
//! 판: 카트리지 슬롯 · 디스크 A·B · 카세트(위치 막대) · 하드 디스크 카드. 이 파일은 자리 계산·그림·누른 곳 찾기뿐(순수 계산 — 호스트 시험),
//! 값은 부르는 쪽이 [`OvIn`] 으로 채워 주고, 누른 곳은 [`Hit`] 로 돌려받는다.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::{Canvas, fit};
use crate::status::{self, col, ic};
use crate::ui::{Ui, WHITE, rgb};

/// 9.0.23 `ui_rgb` 32~47 (떠 있는 막대 색)
const T_BG: [u8; 3] = [75, 83, 97];
const T_HOT: [u8; 3] = [97, 106, 121];
const T_LINE: [u8; 3] = [122, 131, 146];
const T_OFF: [u8; 3] = [167, 174, 187];
const T_LBL: [u8; 3] = [230, 233, 239];
const T_CHIP: [u8; 3] = [38, 42, 50];
const T_CARD: [u8; 3] = [60, 67, 80];
const T_ACC: [u8; 3] = [61, 123, 255];
const T_ACC2: [u8; 3] = [127, 176, 255];
const T_PWR: [u8; 3] = [255, 122, 122];
const T_BAND: [[u8; 3]; 4] = [[229, 72, 77], [245, 196, 0], [47, 179, 107], [61, 123, 255]];

/// 포인터가 떠난 뒤 사라질 때까지 (ms)
pub const HIDE_MS: u32 = 500;

/// 누른 곳
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Mach,
    Mon,
    Scan,
    Save,
    Load,
    Pause,
    Shot,
    /// 속도 칸 0~3 (1배·2배·4배·최대)
    Speed(u8),
    /// 음량 글·계기 (믹서 열기)
    Mix,
    /// 음량 막대: 누른 자리 0~100
    Vol(u8),
    Menu,
    Reset,
    Power,
    /// 미디어 판의 카드 (`OvIn::cards` 번호)
    Card(usize),
}

/// 카드 종류
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    Cart,
    Disk,
    Tape,
    Hard,
}

/// 미디어 판 카드 하나
#[derive(Clone, Copy, Debug)]
pub struct Card<'a> {
    pub kind: CardKind,
    /// 윗줄 ("슬롯 1 · ASCII8", "드라이브 A · 쓰기 방지")
    pub label: &'a str,
    /// 들어 있는 이름 (없으면 "비어 있음")
    pub name: Option<&'a str>,
    /// 읽고 쓰는 중 (노랑 테두리)
    pub busy: bool,
    /// 카세트: (지금 위치, 전체 크기)
    pub tape: Option<(u32, u32)>,
}

/// 그릴 때 필요한 지금 값
#[derive(Clone, Copy, Debug)]
pub struct OvIn<'a> {
    /// 기종 이름("MSX - " 앞부분은 뺀 것)과 세대 0~3, CPU 가 R800 인가, RAM KiB(0 = 모름)
    pub machine: &'a str,
    pub era: usize,
    pub r800: bool,
    pub ram_kb: u32,
    /// 모니터 종류 0~3 (컬러·흑백·녹색·호박색), 스캔라인 켬
    pub monitor: u8,
    pub scan: bool,
    pub paused: bool,
    /// 속도 % · 최대 속도
    pub speed: u32,
    pub speed_max: bool,
    pub volume: u8,
    pub muted: bool,
    /// 음원 계기 PSG·SCC·FM·PCM 0~1000
    pub meters: [i32; 4],
    pub cards: &'a [Card<'a>],
}

/// 보이는 부분 (비트 1 = 도구 막대, 2 = 미디어 판)
#[derive(Clone, Copy, Debug, Default)]
pub struct Ov {
    pub on: u8,
    until: u32,
}

impl Ov {
    pub const fn new() -> Self {
        Self { on: 0, until: 0 }
    }

    /// 포인터 위치에 따라 보이기: 맨 위끝 = 막대 + 판, 오른쪽 끝 = 판만 (9.0.23 `ov_tick`: `ptr_y < 3 * S` / `ptr_x ≥ D.w − 3 * S`).
    /// 막대·판 위에 있는 동안은 계속 보임(`inside`). 돌려줌 = 보이는 부분이 달라졌나(그림 지우기·다시 그리기가 필요)
    pub fn update(
        &mut self,
        now: u32,
        ptr: (i32, i32),
        screen: (u32, u32),
        sc: u32,
        inside: bool,
    ) -> bool {
        let (px, py) = ptr;
        let was = self.on;
        let mut want = 0u8;
        if py < (3 * sc) as i32 {
            want = 3;
        } else if px >= screen.0 as i32 - (3 * sc) as i32 {
            want = 2;
        }
        if want != 0 || inside {
            self.until = now.wrapping_add(HIDE_MS).max(1);
            self.on |= if want != 0 { want } else { 0 };
        } else if self.on != 0 && (now.wrapping_sub(self.until) as i32) >= 0 {
            self.on = 0;
        }
        was != self.on
    }

    pub fn hide(&mut self) {
        self.on = 0;
    }
}

/// 누를 수 있는 칸
#[derive(Clone, Copy, Debug, Default)]
struct Spot {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    hit: Option<Hit>,
}

const MAX_SPOTS: usize = 48;

/// 막대·판을 그리고 누른 곳 표를 함께 만든다
pub struct Drawn {
    spots: [Spot; MAX_SPOTS],
    n: usize,
    /// 그린 사각형(그림자 포함)
    pub rect: Option<(u32, u32, u32, u32)>,
}

impl Drawn {
    pub const fn new() -> Self {
        Self {
            spots: [Spot {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
                hit: None,
            }; MAX_SPOTS],
            n: 0,
            rect: None,
        }
    }

    fn add(&mut self, hit: Hit, x: u32, y: u32, w: u32, h: u32) {
        if self.n < MAX_SPOTS {
            self.spots[self.n] = Spot {
                x,
                y,
                w,
                h,
                hit: Some(hit),
            };
            self.n += 1;
        }
    }

    /// `(x, y)` 에서 눌린 곳 (나중에 그린 것이 위). 음량 막대는 누른 자리의 %
    pub fn at(&self, x: i32, y: i32) -> Option<Hit> {
        if x < 0 || y < 0 {
            return None;
        }
        let (x, y) = (x as u32, y as u32);
        for s in self.spots[..self.n].iter().rev() {
            if x >= s.x && x < s.x + s.w && y >= s.y && y < s.y + s.h {
                return match s.hit? {
                    Hit::Vol(_) => Some(Hit::Vol(((x - s.x) * 100 / s.w.max(1)).min(100) as u8)),
                    h => Some(h),
                };
            }
        }
        None
    }

    /// 막대나 판 위인가
    pub fn contains(&self, x: i32, y: i32) -> bool {
        match self.rect {
            Some((rx, ry, rw, rh)) => {
                x >= rx as i32 && y >= ry as i32 && x < (rx + rw) as i32 && y < (ry + rh) as i32
            }
            None => false,
        }
    }
}

impl Default for Drawn {
    fn default() -> Self {
        Self::new()
    }
}

/// 막대 높이 (9.0.23 `tb_h`)
pub fn tb_h(f: &Font, sc: u32, nokeys: bool) -> u32 {
    let (lh, slh) = (f.height * sc, f.height * sc);
    5 * sc + lh + 2 * sc + slh + 3 * sc + if nokeys { 0 } else { slh + 2 * sc } + 6 * sc
}

struct Btn<'a> {
    hit: Hit,
    icon: usize,
    label: &'a str,
    on: bool,
    acc: [u8; 3],
    sep: bool,
}

fn btn_w(ui: &Ui, b: &Btn, compact: bool, key: &str) -> u32 {
    let mut w = ui.lh();
    let q = if key.is_empty() {
        0
    } else {
        ui.tw(key) + 10 * ui.sc
    };
    if !compact && ui.tw(b.label) > w {
        w = ui.tw(b.label);
    }
    w.max(q) + 12 * ui.sc
}

fn key_chip(ui: &Ui, c: &mut Canvas<'_>, x: u32, y: u32, k: &str) {
    let s = ui.sc;
    let kw = ui.tw(k) + 10 * s;
    ui.rrect(c, x, y, kw, ui.lh() + 2 * s, 3 * s, T_CHIP);
    ui.text(c, x + 5 * s, y + s, k, WHITE);
}

/// 도구 막대를 그린다 (`tb_draw`). 돌려줌 = 막대 높이
pub fn draw_toolbar(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    i: &OvIn,
    hover: Option<Hit>,
    keys: &dyn Fn(Hit, &mut [u8; 40]) -> usize,
    d: &mut Drawn,
) -> u32 {
    let ui = Ui::new(f, sc);
    let (s, lh) = (sc, f.height * sc);
    let paused = i.paused;
    let mon_names = [
        tr(S::FxMonColor),
        tr(S::FxMonBw),
        tr(S::FxMonGreen),
        tr(S::FxMonAmber),
    ];
    let left = [
        Btn {
            hit: Hit::Mon,
            icon: ic::MONITOR,
            label: mon_names[usize::from(i.monitor & 3)],
            on: i.monitor != 0,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Scan,
            icon: ic::SCAN,
            label: tr(S::OvScan),
            on: i.scan,
            acc: T_ACC2,
            sep: true,
        },
        Btn {
            hit: Hit::Save,
            icon: ic::SAVE,
            label: tr(S::OvSave),
            on: false,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Load,
            icon: ic::LOAD,
            label: tr(S::OvLoad),
            on: false,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Pause,
            icon: ic::PAUSE,
            label: tr(if paused { S::OvCont } else { S::OvPause }),
            on: paused,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Shot,
            icon: ic::CAMERA,
            label: tr(S::OvShot),
            on: false,
            acc: T_ACC2,
            sep: false,
        },
    ];
    let right = [
        Btn {
            hit: Hit::Menu,
            icon: ic::MENU,
            label: tr(S::OvMenu),
            on: false,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Reset,
            icon: ic::RESET,
            label: tr(S::OvReset),
            on: false,
            acc: T_ACC2,
            sep: false,
        },
        Btn {
            hit: Hit::Power,
            icon: ic::POWER,
            label: tr(S::OvPower),
            on: false,
            acc: T_PWR,
            sep: false,
        },
    ];
    let gap = 2 * s;
    let sepw = 12 * s;
    let era_name = ["MSX", "MSX2", "MSX2+", "turbo R"][i.era & 3];
    let mut sub = [0u8; 48];
    let sn = {
        let mut n = 0;
        for part in [era_name, if i.r800 { " · R800" } else { " · Z80" }] {
            let b = part.as_bytes();
            sub[n..n + b.len()].copy_from_slice(b);
            n += b.len();
        }
        if i.ram_kb > 0 {
            let t = [b' ', 0xC2, 0xB7, b' '];
            sub[n..n + 4].copy_from_slice(&t);
            n += 4;
            let mut digs = [0u8; 8];
            let mut k = 0;
            let mut v = i.ram_kb;
            while v > 0 && k < 8 {
                digs[k] = b'0' + (v % 10) as u8;
                v /= 10;
                k += 1;
            }
            for j in (0..k).rev() {
                sub[n] = digs[j];
                n += 1;
            }
            sub[n] = b'K';
            n += 1;
        }
        n
    };
    let sub = core::str::from_utf8(&sub[..sn]).unwrap_or(era_name);
    let spl = [tr(S::OvX1), tr(S::MbOvX2), tr(S::MbOvX4), tr(S::OvXmax)];
    // 폭이 모자라면 (9.0.23 `tb_draw`): 단축키 칩 빼기 → 속도 한 칸·음량 짧게 → 이름 빼기 → 배지 빼기
    let (mut nokeys, mut narrow, mut compact) = (false, false, false);
    let (mut spw, mut vw, mut badge_w, mut need) = (0u32, 0u32, 0u32, 0u32);
    let kfn = |h: Hit, kb: &mut [u8; 40], nk: bool| -> usize { if nk { 0 } else { keys(h, kb) } };
    for pass in 0..4 {
        nokeys = pass >= 1;
        narrow = pass >= 2;
        compact = pass >= 3;
        badge_w = 22 * s + ui.tw(i.machine).max(ui.tw(sub)) + 12 * s;
        spw = if narrow {
            ui.tw(spl[3]) + 16 * s
        } else {
            spl.iter().map(|t| ui.tw(t) + 16 * s + 3 * s).sum()
        };
        vw = if narrow { 90 * s } else { 150 * s };
        let bw = |b: &Btn| {
            let mut kb = [0u8; 40];
            let kn = kfn(b.hit, &mut kb, nokeys);
            btn_w(
                &ui,
                b,
                compact,
                core::str::from_utf8(&kb[..kn]).unwrap_or(""),
            )
        };
        need = 10 * s + badge_w + sepw;
        for b in &left {
            need += bw(b) + gap + if b.sep { sepw } else { 0 };
        }
        need += sepw + spw + sepw + vw + sepw;
        for b in &right {
            need += bw(b) + gap;
        }
        if need <= c.w {
            break;
        }
    }
    if need > c.w {
        badge_w = 0;
    }
    let th = tb_h(f, sc, nokeys);
    ui.fill(c, 0, 0, c.w, th, T_BG);
    ui.fill(c, 0, th - s, c.w, s, T_LINE);
    let mut x = 10 * s;
    // 기종 배지: 네 색 줄 + 이름·세대
    if badge_w > 0 {
        for (k, bc) in T_BAND.iter().enumerate() {
            ui.rrect(
                c,
                x + k as u32 * 4 * s,
                10 * s,
                3 * s,
                th.saturating_sub(20 * s),
                s,
                *bc,
            );
        }
        let (tx, tw) = (x + 22 * s, badge_w - 22 * s);
        ui.text_fit(c, tx, (th / 2).saturating_sub(lh), i.machine, T_WHITE_, tw);
        ui.text_fit(c, tx, th / 2 + 2 * s, sub, T_LBL, tw);
        d.add(Hit::Mach, x, 0, badge_w, th);
        x += badge_w;
        ui.fill(
            c,
            x + sepw / 2,
            12 * s,
            s,
            th.saturating_sub(24 * s),
            T_LINE,
        );
        x += sepw;
    }
    let kstr = |h: Hit, kb: &mut [u8; 40]| -> usize { kfn(h, kb, nokeys) };
    let draw_btn = |c: &mut Canvas<'_>, d: &mut Drawn, b: &Btn, x: u32, w: u32| {
        let (h, y) = (th - 8 * s, 4 * s);
        let hot = hover == Some(b.hit);
        let bg = if hot {
            T_HOT
        } else if b.on {
            T_ACC
        } else {
            T_BG
        };
        ui.rrect(c, x, y, w, h, 7 * s, bg);
        let iy = y + 4 * s;
        status::draw_icon(c, x + (w - lh) / 2, iy, lh, b.icon, T_WHITE_, b.acc, bg);
        let ly = iy + lh + 2 * s;
        let lw = ui.tw(b.label);
        let ly = if compact { ly - lh } else { ly };
        if !compact {
            ui.text_fit(c, x + w.saturating_sub(lw) / 2, ly, b.label, T_WHITE_, w);
        }
        let mut kb = [0u8; 40];
        let kn = kfn(b.hit, &mut kb, nokeys);
        let k = core::str::from_utf8(&kb[..kn]).unwrap_or("");
        if !k.is_empty() {
            key_chip(
                &ui,
                c,
                x + w.saturating_sub(ui.tw(k) + 10 * s) / 2,
                ly + lh + 3 * s,
                k,
            );
        }
        d.add(b.hit, x, 0, w, th);
    };
    for b in &left {
        let mut kb = [0u8; 40];
        let kn = kstr(b.hit, &mut kb);
        let w = btn_w(
            &ui,
            b,
            compact,
            core::str::from_utf8(&kb[..kn]).unwrap_or(""),
        );
        draw_btn(c, d, b, x, w);
        x += w + gap;
        if b.sep {
            ui.fill(
                c,
                x + sepw / 2,
                12 * s,
                s,
                th.saturating_sub(24 * s),
                T_LINE,
            );
            x += sepw;
        }
    }
    ui.fill(
        c,
        x + sepw / 2,
        12 * s,
        s,
        th.saturating_sub(24 * s),
        T_LINE,
    );
    x += sepw;
    {
        // 속도 네 칸
        let ty = 8 * s;
        ui.text_fit(c, x, ty, tr(S::MbOvSpeed), T_LBL, spw);
        let (py, mut px) = (ty + lh + 5 * s, x);
        let ph = if th > ty + lh + 5 * s + 6 * s + lh {
            th - (ty + lh + 5 * s) - 6 * s
        } else {
            lh
        };
        let cur = if i.speed_max {
            3
        } else if i.speed >= 400 {
            2
        } else if i.speed >= 200 {
            1
        } else {
            0
        };
        let exact = i.speed_max || i.speed == 100 || i.speed == 200 || i.speed == 400;
        for (k, lab) in spl.iter().enumerate() {
            if narrow && k != cur {
                continue; // 좁으면 지금 것만 (누르면 다음)
            }
            let w = if narrow { spw } else { ui.tw(lab) + 16 * s };
            let on = exact && cur == k;
            let hot = hover == Some(Hit::Speed(k as u8));
            ui.rrect(
                c,
                px,
                py,
                w,
                ph,
                6 * s,
                if hot {
                    T_HOT
                } else if on {
                    T_ACC
                } else {
                    T_CHIP
                },
            );
            ui.text(c, px + 8 * s, ui.ty(py, ph), lab, WHITE);
            let hk = if narrow { ((k + 1) & 3) as u8 } else { k as u8 };
            d.add(Hit::Speed(hk), px, py, w, th.saturating_sub(py));
            px += w + 3 * s;
        }
        x += spw;
    }
    ui.fill(
        c,
        x + sepw / 2,
        12 * s,
        s,
        th.saturating_sub(24 * s),
        T_LINE,
    );
    x += sepw;
    {
        // 음량: 글 + 음원 계기 + 막대
        let ty = 8 * s;
        let mut v = [0u8; 40];
        let mut n = 0;
        for part in [
            if narrow { "" } else { tr(S::OvVol) },
            if narrow { "" } else { " " },
        ] {
            let b = part.as_bytes();
            let m = b.len().min(v.len() - n);
            v[n..n + m].copy_from_slice(&b[..m]);
            n += m;
        }
        if i.muted {
            let b = tr(S::OvMute).as_bytes();
            let m = b.len().min(v.len() - n);
            v[n..n + m].copy_from_slice(&b[..m]);
            n += m;
        } else {
            let vol = i.volume.min(100);
            let d3 = [b'0' + vol / 100, b'0' + vol / 10 % 10, b'0' + vol % 10];
            let at = if vol >= 100 {
                0
            } else if vol >= 10 {
                1
            } else {
                2
            };
            for &ch in &d3[at..] {
                v[n] = ch;
                n += 1;
            }
            v[n] = b'%';
            n += 1;
        }
        let vs = core::str::from_utf8(&v[..n]).unwrap_or("");
        if hover == Some(Hit::Mix) {
            ui.rrect(
                c,
                x.saturating_sub(4 * s),
                ty.saturating_sub(3 * s),
                vw + 8 * s,
                lh + 6 * s,
                5 * s,
                T_HOT,
            );
        }
        ui.text_fit(c, x, ty, vs, if i.muted { col::BAD } else { T_LBL }, vw);
        // 음원 계기 네 개 (좁으면 뺌)
        let (mx, my, mh) = (x + vw - 20 * s, ty + 2 * s, lh - 2 * s);
        for (k, &m) in i.meters.iter().enumerate().filter(|_| !narrow) {
            let bh = (m.clamp(0, 1000) as u32 * mh / 1000).min(mh);
            ui.fill(c, mx + k as u32 * 5 * s, my, 4 * s, mh, T_CHIP);
            if bh > 0 {
                ui.fill(
                    c,
                    mx + k as u32 * 5 * s,
                    my + mh - bh,
                    4 * s,
                    bh,
                    if m > 800 { col::WARN } else { col::OK },
                );
            }
        }
        d.add(
            Hit::Mix,
            x.saturating_sub(4 * s),
            0,
            vw + 8 * s,
            ty + lh + 4 * s,
        );
        let by = ty + lh + 5 * s;
        let bh = if th > by + 6 * s {
            th - by - 6 * s
        } else {
            16 * s
        };
        let ty2 = by + bh / 2 - 3 * s;
        ui.rrect(c, x, ty2, vw, 6 * s, 3 * s, T_CHIP);
        let fw = vw * u32::from(i.volume.min(100)) / 100;
        if fw > 0 {
            ui.rrect(
                c,
                x,
                ty2,
                fw,
                6 * s,
                3 * s,
                if i.muted { T_OFF } else { T_ACC2 },
            );
        }
        ui.rrect(
            c,
            x + fw.saturating_sub(8 * s),
            ty2.saturating_sub(5 * s),
            16 * s,
            16 * s,
            8 * s,
            if i.muted { T_LBL } else { T_WHITE_ },
        );
        d.add(Hit::Vol(0), x, by, vw, th.saturating_sub(by));
        x += vw;
    }
    // 오른쪽 끝: 메뉴 · 리셋 · 전원
    let rw: u32 = right
        .iter()
        .map(|b| {
            let mut kb = [0u8; 40];
            let kn = kfn(b.hit, &mut kb, nokeys);
            btn_w(
                &ui,
                b,
                compact,
                core::str::from_utf8(&kb[..kn]).unwrap_or(""),
            ) + gap
        })
        .sum();
    let mut rx = if c.w > rw + 8 * s {
        c.w - rw - 8 * s
    } else {
        x
    };
    rx = rx.max(x + sepw);
    ui.fill(
        c,
        rx.saturating_sub(sepw / 2),
        12 * s,
        s,
        th.saturating_sub(24 * s),
        T_LINE,
    );
    for b in &right {
        let mut kb = [0u8; 40];
        let kn = kstr(b.hit, &mut kb);
        let w = btn_w(
            &ui,
            b,
            compact,
            core::str::from_utf8(&kb[..kn]).unwrap_or(""),
        );
        draw_btn(c, d, b, rx, w);
        rx += w + gap;
    }
    th
}

const T_WHITE_: [u8; 3] = [255, 255, 255];

/// 미디어 판 높이 (`rp_layout`)
pub fn rp_h(f: &Font, sc: u32, i: &OvIn) -> u32 {
    let (s, slh) = (sc, f.height * sc);
    let ch = slh + f.height * sc + 20 * s;
    let n = i.cards.len() as u32;
    let g2 = u32::from(i.cards.iter().any(|c| c.kind != CardKind::Cart))
        + u32::from(i.cards.iter().any(|c| c.kind == CardKind::Cart));
    let tape = u32::from(
        i.cards
            .iter()
            .any(|c| c.kind == CardKind::Tape && c.tape.is_some()),
    );
    8 * s
        + slh
        + 6 * s
        + 9 * s
        + g2 * (slh + 4 * s)
        + n * (ch + 6 * s)
        + tape * (ch / 2)
        + 8 * s
        + 2 * (slh + 3 * s)
        + 6 * s
}

/// 미디어 판을 그린다 (`rp_draw`). `x`·`w` = 판 자리 (가장자리에서 정함), `y` = 막대 밑
#[allow(clippy::too_many_arguments)]
pub fn draw_panel(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    i: &OvIn,
    hover: Option<Hit>,
    y: u32,
    d: &mut Drawn,
    keys: &dyn Fn(Hit, &mut [u8; 40]) -> usize,
) {
    let ui = Ui::new(f, sc);
    let (s, lh) = (sc, f.height * sc);
    let ch0 = lh + lh + 20 * s;
    let w = (260 * s).min(c.w / 2).min(300 * s);
    let x = c.w - w - 8 * s;
    let h = rp_h(f, sc, i);
    let y = if y + h > c.h {
        c.h.saturating_sub(h)
    } else {
        y
    };
    ui.rrect(c, x + 3 * s, y + 5 * s, w, h, 12 * s, col::SHADOW);
    ui.rframe(c, x, y, w, h, 12 * s, T_LINE, T_BG);
    let (cx, cw) = (x + 8 * s, w - 16 * s);
    let mut cy = y + 8 * s;
    ui.text_fit(c, cx + 2 * s, cy, tr(S::MbOvMedia), T_LBL, cw / 2);
    let mut mkb = [0u8; 40];
    let mkn = keys(Hit::Card(usize::MAX), &mut mkb);
    let mk = core::str::from_utf8(&mkb[..mkn]).unwrap_or("");
    if !mk.is_empty() && ui.tw(mk) + 10 * s < cw / 2 {
        let kw = ui.tw(mk) + 10 * s;
        ui.rrect(c, cx + cw - kw, cy, kw, lh + 2 * s, 3 * s, T_CHIP);
        ui.text(c, cx + cw - kw + 5 * s, cy + s, mk, col::WARN);
    }
    cy += lh + 6 * s;
    let (mut cart_head, mut media_head) = (false, false);
    for (idx, card) in i.cards.iter().enumerate() {
        let is_cart = card.kind == CardKind::Cart;
        if (is_cart && !cart_head) || (!is_cart && !media_head) {
            if is_cart {
                cart_head = true;
            } else {
                media_head = true;
            }
            ui.text_fit(
                c,
                cx + 2 * s,
                cy,
                tr(if is_cart { S::OvGrpCart } else { S::OvGrpMedia }),
                T_OFF,
                cw,
            );
            cy += lh + 4 * s;
        }
        if card.kind == CardKind::Tape {
            ui.fill(c, cx + 6 * s, cy + 2 * s, cw - 12 * s, s, T_LINE);
            cy += 9 * s;
        }
        let ch = ch0
            + if card.kind == CardKind::Tape && card.tape.is_some() {
                ch0 / 2
            } else {
                0
            };
        let hot = hover == Some(Hit::Card(idx));
        let bg = if hot { T_HOT } else { T_CARD };
        ui.rframe(
            c,
            cx,
            cy,
            cw,
            ch,
            9 * s,
            if card.busy { col::WARN } else { T_LINE },
            bg,
        );
        let mut isz = ch0 - 18 * s;
        if isz > cw / 5 {
            isz = cw / 5;
        }
        let iy = cy + (ch0 - isz) / 2;
        let has = card.name.is_some();
        let icon = match card.kind {
            CardKind::Cart => ic::CART,
            CardKind::Disk => ic::FDD,
            CardKind::Tape => ic::CAS,
            CardKind::Hard => ic::HD,
        };
        let (m, a) = if card.busy {
            (col::WARN, col::WARN)
        } else if has {
            (T_WHITE_, col::WARN)
        } else {
            (T_OFF, T_OFF)
        };
        status::draw_icon(c, cx + 8 * s, iy, isz, icon, m, a, bg);
        let tx = cx + 14 * s + isz;
        let tw = cw.saturating_sub(tx - cx + 6 * s);
        let mut ckb = [0u8; 40];
        let ckn = keys(Hit::Card(idx), &mut ckb);
        let ck = core::str::from_utf8(&ckb[..ckn]).unwrap_or("");
        let ckw = if ck.is_empty() || ui.tw(ck) + 10 * s + 30 * s > tw {
            0
        } else {
            ui.tw(ck) + 10 * s
        };
        ui.text_fit(
            c,
            tx,
            cy + 6 * s,
            card.label,
            if card.busy { col::WARN } else { T_LBL },
            tw.saturating_sub(ckw + 4 * s),
        );
        if ckw > 0 {
            key_chip(&ui, c, cx + cw - ckw - 6 * s, cy + 5 * s, ck);
        }
        let ny = cy + 8 * s + lh;
        match card.name {
            Some(n) => {
                ui.text_fit(c, tx, ny, n, T_WHITE_, tw);
            }
            None => {
                let e = if ui.tw(tr(S::OvEmpty)) <= tw {
                    tr(S::OvEmpty)
                } else {
                    tr(S::OvEmptyS)
                };
                ui.text_fit(c, tx, ny + 2 * s, e, T_OFF, tw);
            }
        }
        if let (CardKind::Tape, Some((pos, size))) = (card.kind, card.tape) {
            let mut cnt = [0u8; 12];
            let mut k = 0;
            let mut v = pos;
            let mut digs = [0u8; 10];
            if v == 0 {
                digs[0] = b'0';
                k = 1;
            }
            while v > 0 && k < 10 {
                digs[k] = b'0' + (v % 10) as u8;
                v /= 10;
                k += 1;
            }
            for j in 0..k {
                cnt[j] = digs[k - 1 - j];
            }
            let cs = core::str::from_utf8(&cnt[..k]).unwrap_or("");
            let (cwid, by) = (ui.tw(cs), cy + ch0 + 2 * s);
            let bw = tw.saturating_sub(cwid + 10 * s);
            ui.rrect(c, tx, by + lh / 2 - 2 * s, bw, 4 * s, 2 * s, T_CHIP);
            let fl = if size > 0 {
                (u64::from(bw) * u64::from(pos) / u64::from(size)) as u32
            } else {
                0
            };
            if fl > 0 {
                ui.rrect(c, tx, by + lh / 2 - 2 * s, fl.min(bw), 4 * s, 2 * s, T_ACC);
            }
            ui.text(c, tx + bw + 8 * s, by, cs, T_LBL);
        }
        d.add(Hit::Card(idx), cx, cy, cw, ch);
        cy += ch + 6 * s;
    }
    cy += 2 * s;
    ui.fill(c, cx, cy, cw, s, T_LINE);
    cy += 6 * s;
    ui.text_fit(c, cx + 2 * s, cy, tr(S::OvHint1), T_LBL, cw - 4 * s);
    cy += lh + 3 * s;
    // 아래 줄: 속도·CPU (멈춤이면 멈춤)
    let mut t = [0u8; 64];
    let mut n = 0;
    let put = |t: &mut [u8; 64], n: &mut usize, s: &str| {
        for &b in s.as_bytes() {
            if *n < t.len() {
                t[*n] = b;
                *n += 1;
            }
        }
    };
    if i.paused {
        put(&mut t, &mut n, tr(S::OvPause));
    } else {
        put(&mut t, &mut n, tr(S::MbOvSpeed));
        put(&mut t, &mut n, " ");
        if i.speed_max {
            put(&mut t, &mut n, tr(S::OvXmax));
        } else {
            let mut b = [0u8; 8];
            let mut k = 0;
            let mut v = i.speed;
            let mut digs = [0u8; 8];
            while v > 0 && k < 8 {
                digs[k] = b'0' + (v % 10) as u8;
                v /= 10;
                k += 1;
            }
            for j in 0..k {
                b[j] = digs[k - 1 - j];
            }
            put(&mut t, &mut n, core::str::from_utf8(&b[..k]).unwrap_or(""));
            put(&mut t, &mut n, "%");
        }
        put(&mut t, &mut n, if i.r800 { " · R800" } else { " · Z80" });
    }
    ui.text_fit(
        c,
        cx + 2 * s,
        cy,
        core::str::from_utf8(&t[..n]).unwrap_or(""),
        if i.paused { col::WARN } else { col::OK },
        cw - 4 * s,
    );
    let _ = (fit, rgb);
    d.rect = Some(match d.rect {
        Some((rx, ry, rw, rh)) => {
            let (x2, y2) = ((rx + rw).max(x + w + 3 * s), (ry + rh).max(y + h + 5 * s));
            let (nx, ny) = (rx.min(x), ry.min(y));
            (nx, ny, x2 - nx, y2 - ny)
        }
        None => (x, y, w + 3 * s, h + 5 * s),
    });
}

/// 보이는 부분을 모두 그린다. 돌려줌 = 그린 사각형 (그 부분만 화면에 올리면 됨)
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    on: u8,
    i: &OvIn,
    hover: Option<Hit>,
    keys: &dyn Fn(Hit, &mut [u8; 40]) -> usize,
    d: &mut Drawn,
) -> Option<(u32, u32, u32, u32)> {
    d.n = 0;
    d.rect = None;
    if on == 0 {
        return None;
    }
    let mut ty = 0;
    if on & 1 != 0 {
        let th = draw_toolbar(c, f, sc, i, hover, keys, d);
        d.rect = Some((0, 0, c.w, th));
        ty = th;
    }
    if on & 2 != 0 {
        draw_panel(c, f, sc, i, hover, ty + 10 * sc, d, keys);
    }
    d.rect
}


// made in Kim.T.W. 수정일 : 2026-12-08
//! 카메라 창 — USB 카메라가 보내는 그림을 보여 주고 좌우 뒤집기·밝기·대비를 바꾼다. 받기와 RGB 로 바꾸기는 IO 코어(`io_boot::camera`),
//! 이 창은 다 만든 한 장을 늘려 얹기만 한다.
//!
//! 새 장이 올 때는 그림 자리만 다시 얹는다([`CamWin::video`]). 그림 위의 알약 두 개(상태·크기) 자리는 건너뛰므로 글을 다시 그리지 않는다.
//!
//! | `x86msx.ini` 키 | 뜻 | 값 |
//! |---|---|---|
//! | `CamMirror` | 좌우 뒤집기 (거울처럼) | 0/1 (없으면 1) |
//! | `CamBright`·`CamContrast` | 밝기·대비 | -5~5 (없으면 0) |

use crate::browse_ui::{ACC, CARD, FAINT, MUTED, OK, Scale, TEXT, frame, pick, rect};
use crate::font::Font;
use crate::overlay::{Canvas, FileRow, FileView, Key};
use crate::status::rrect;
use crate::toolwin::Txt;
use crate::ui_mix as um;
use crate::uifont::{self, Face};
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

/// 카메라 그림의 크기 (`usb_host::uvc` 와 같음)
pub const SRC_W: usize = usb_host::uvc::WIDTH;
pub const SRC_H: usize = usb_host::uvc::HEIGHT;
/// 밝기·대비 한도
pub const LEVEL: i8 = 5;

const PANEL: [u8; 3] = [12, 16, 26];
const EDGE: [u8; 3] = [46, 58, 82];

static PRESENT: AtomicBool = AtomicBool::new(false);

/// 쓸 수 있는 카메라가 있는가를 알려 둔다 (옵션 메뉴의 "카메라" 줄은 있을 때만)
pub fn set_present(on: bool) {
    PRESENT.store(on, Ordering::Relaxed);
}

pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

/// 창에 보일 카메라 상태
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CamState {
    #[default]
    Starting,
    On,
    Failed,
}

/// 창을 그릴 때 아는 것
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    pub state: CamState,
    /// 지난 1 초에 온 장 수 (아직 모르면 0)
    pub fps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamEvent {
    None,
    /// 설정이 바뀌었다 (카메라 쪽에 다시 알려야 함)
    Changed,
    Close,
}

/// 고를 수 있는 줄 (0 좌우 뒤집기 · 1 밝기 · 2 대비)
const ROWS: usize = 3;

#[derive(Debug)]
pub struct CamWin {
    pub look: usb_host::uvc::Look,
    sel: usize,
    /// 그림 자리 `(x, y, w, h)` — 폭 0 이면 그림 칸이 없음
    video_at: (u32, u32, u32, u32),
    /// 그림 위 알약 자리 (그림을 얹을 때 건너뜀)
    pills: [(u32, u32, u32, u32); 2],
    /// 마우스로 누를 수 있는 줄 자리
    hit: [(u32, u32, u32, u32); ROWS],
}

/// 설정 파일 값 → 창의 값 (`None` = 처음)
pub fn look_of(mirror: Option<bool>, bright: Option<i8>, contrast: Option<i8>) -> usb_host::uvc::Look {
    usb_host::uvc::Look {
        mirror: mirror.unwrap_or(true),
        bright: bright.unwrap_or(0).clamp(-LEVEL, LEVEL),
        contrast: contrast.unwrap_or(0).clamp(-LEVEL, LEVEL),
    }
}

/// 알약(양 끝이 반원) 안의 점인가
fn in_pill((x, y, w, h): (u32, u32, u32, u32), px: u32, py: u32) -> bool {
    if px < x || px >= x + w || py < y || py >= y + h {
        return false;
    }
    // 두 배 좌표로 반 점까지 맞춤
    let r = i64::from(h);
    let cx = i64::from(2 * px + 1);
    let near = cx.clamp(i64::from(2 * x) + r, (i64::from(2 * (x + w)) - r).max(i64::from(2 * x) + r));
    let dx = cx - near;
    let dy = i64::from(2 * py + 1) - i64::from(2 * y) - r;
    dx * dx + dy * dy <= r * r
}

impl CamWin {
    pub fn new(look: usb_host::uvc::Look) -> Self {
        Self {
            look,
            sel: 0,
            video_at: (0, 0, 0, 0),
            pills: [(0, 0, 0, 0); 2],
            hit: [(0, 0, 0, 0); ROWS],
        }
    }

    fn change(&mut self, dir: i8) -> CamEvent {
        let old = self.look;
        match self.sel {
            0 => self.look.mirror = !self.look.mirror,
            1 => self.look.bright = (self.look.bright + dir).clamp(-LEVEL, LEVEL),
            _ => self.look.contrast = (self.look.contrast + dir).clamp(-LEVEL, LEVEL),
        }
        if old == self.look {
            CamEvent::None
        } else {
            CamEvent::Changed
        }
    }

    pub fn key(&mut self, k: Key) -> CamEvent {
        match k {
            Key::Up => self.sel = (self.sel + ROWS - 1) % ROWS,
            Key::Down => self.sel = (self.sel + 1) % ROWS,
            Key::Left => return self.change(-1),
            Key::Right => return self.change(1),
            Key::Enter if self.sel == 0 => return self.change(1),
            Key::Esc => return CamEvent::Close,
            _ => {}
        }
        CamEvent::None
    }

    /// 마우스 왼쪽 단추: 줄을 고르고, 오른쪽의 ◀ ▶ 를 누르면 바꾼다
    pub fn click(&mut self, px: i32, py: i32) -> CamEvent {
        let (px, py) = (px.max(0) as u32, py.max(0) as u32);
        for (i, &(x, y, w, h)) in self.hit.iter().enumerate() {
            if w == 0 || px < x || px >= x + w || py < y || py >= y + h {
                continue;
            }
            self.sel = i;
            // 값 자리는 줄의 오른쪽: 그 왼쪽 반이 ◀, 오른쪽 반이 ▶
            let value_w = h * 4;
            if px + value_w >= x + w {
                return self.change(if px + value_w / 2 >= x + w { 1 } else { -1 });
            }
            return CamEvent::None;
        }
        CamEvent::None
    }

    fn row_text(&self, i: usize) -> (&'static str, Txt<16>) {
        let mut v = Txt::<16>::new();
        let name = match i {
            0 => {
                let _ = v.write_str(if self.look.mirror {
                    pick("켬", "On", "オン")
                } else {
                    pick("끔", "Off", "オフ")
                });
                pick("좌우 뒤집기", "Mirror", "左右反転")
            }
            1 => {
                level_text(&mut v, self.look.bright);
                pick("밝기", "Brightness", "明るさ")
            }
            _ => {
                level_text(&mut v, self.look.contrast);
                pick("선명하게 (대비)", "Contrast", "コントラスト")
            }
        };
        (name, v)
    }

    /// 창 전체를 그린다. 그린 사각형. 그림은 [`Self::video`] 로 얹는다
    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32, live: Live) -> (u32, u32, u32, u32) {
        if !uifont::ready() {
            return self.draw_plain(c, f, sc);
        }
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let hints = [
            ("↑↓", pick("고르기", "Select", "選ぶ")),
            ("Esc", pick("닫기", "Close", "閉じる")),
        ];
        let title = pick("카메라", "Camera", "カメラ");
        let fr = frame(c, k, 720, 740, title, "", "X86MSX", &hints);
        let (x, w) = (fr.x + p(15), fr.w.saturating_sub(p(30)));

        // 그림 칸
        let (vw, vh) = (p(560).min(w), p(420));
        let (vx, vy) = (fr.x + fr.w.saturating_sub(vw) / 2, fr.body_y + p(10));
        let t = k.line();
        rect(c, vx, vy, vw, vh, EDGE);
        let inner = (vx + t, vy + t, vw.saturating_sub(2 * t), vh.saturating_sub(2 * t));
        rect(c, inner.0, inner.1, inner.2, inner.3, PANEL);
        self.video_at = inner;
        let message = match live.state {
            CamState::Starting => pick("카메라를 켜는 중입니다", "Starting the camera", "カメラを起動しています"),
            CamState::Failed => pick(
                "카메라를 켜지 못했습니다. 창을 닫았다가 다시 열어 보세요.",
                "The camera did not start. Close this window and open it again.",
                "カメラを起動できません。閉じてもう一度開いてください。",
            ),
            CamState::On => "",
        };
        um::center(c, Face::Regular, inner.0, inner.1, inner.2, inner.3, message, p(14), MUTED);

        // 알약: 왼쪽 위 상태, 오른쪽 아래 크기
        let (word, dot) = match live.state {
            CamState::Starting => (pick("켜는 중", "Starting", "起動中"), ACC),
            CamState::On => (pick("켜짐", "On", "オン"), OK),
            CamState::Failed => (pick("꺼짐", "Off", "オフ"), FAINT),
        };
        let ph = p(26);
        let sw = uifont::width(Face::Semi, word, p(12)) + p(38);
        let status = (vx + p(10), vy + p(10), sw, ph);
        rrect(c, status.0, status.1, sw, ph, ph / 2, CARD);
        rrect(c, status.0 + p(11), status.1 + (ph - p(10)) / 2, p(10), p(10), p(5), dot);
        uifont::draw(c, Face::Semi, status.0 + p(27), status.1, ph, word, p(12), TEXT, sw);
        let mut size = Txt::<32>::new();
        let mut info = (0, 0, 0, 0);
        if live.state == CamState::On {
            let _ = write!(size, "{SRC_W}×{SRC_H}");
            if live.fps > 0 {
                let _ = write!(size, " · {}{}", live.fps, pick("장/초", " fps", " fps"));
            }
            let iw = uifont::width(Face::Regular, size.as_str(), p(12)) + p(24);
            info = (vx + vw - iw - p(10), vy + vh - ph - p(10), iw, ph);
            rrect(c, info.0, info.1, iw, ph, ph / 2, CARD);
            um::center(c, Face::Regular, info.0, info.1, iw, ph, size.as_str(), p(12), MUTED);
        }
        self.pills = [status, info];

        // 설정 줄
        let rh = p(36);
        let mut y = vy + vh + p(14);
        let name_x = x + p(16);
        let right = x + w - p(12);
        uifont::draw(c, Face::Regular, name_x, y, rh, title, p(14), MUTED, w / 2);
        let dev = pick("USB 카메라", "USB camera", "USBカメラ");
        let dw = uifont::width(Face::Regular, dev, p(14));
        uifont::draw(c, Face::Regular, right.saturating_sub(dw + p(22)), y, rh, dev, p(14), MUTED, dw);
        y += rh;
        for i in 0..ROWS {
            let sel = i == self.sel;
            um::row_bg(c, k, x, y, w, rh, sel);
            let (name, value) = self.row_text(i);
            let face = if sel { Face::Semi } else { Face::Regular };
            uifont::draw(c, face, name_x, y, rh, name, p(14), if sel { ACC } else { TEXT }, w / 2);
            let (bx, bw) = (right.saturating_sub(p(110)), p(110));
            if sel {
                uifont::draw(c, Face::Regular, bx, y, rh, "◀", p(11), ACC, p(16));
                uifont::draw(c, Face::Regular, bx + bw - p(14), y, rh, "▶", p(11), ACC, p(16));
            }
            um::center(c, face, bx, y, bw, rh, value.as_str(), p(14), TEXT);
            self.hit[i] = (x, y, w, rh);
            y += rh;
        }

        let nh = p(40);
        let ny = y + p(8);
        um::note_box(c, k, x, ny, w, nh);
        let note = pick(
            "카메라는 이 창을 열었거나 MSX 가 영상을 부를 때만 켜집니다.",
            "The camera is on only for this window or when the MSX asks for video.",
            "カメラはこの画面を開くか、MSXが映像を使う時だけ動きます。",
        );
        um::center(c, Face::Regular, x, ny, w, nh, note, p(12), MUTED);
        crate::browse_ui::card_rect(c)
    }

    /// 글꼴이 아직 없을 때의 모양 (그림 없음)
    fn draw_plain(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        self.video_at = (0, 0, 0, 0);
        self.hit = [(0, 0, 0, 0); ROWS];
        let rows: [(&str, Txt<16>); ROWS] = core::array::from_fn(|i| self.row_text(i));
        let mut v = FileView {
            title: pick("카메라", "Camera", "カメラ"),
            help: &[],
            notes: &[],
            empty: "",
            sel: self.sel,
            top: 0,
        };
        let row = |i: usize| FileRow {
            name: rows[i].0,
            dir: false,
            size: 0,
            info: Some(rows[i].1.as_str()),
        };
        v.draw(c, f, sc, ROWS, &row)
    }

    /// 카메라 그림 한 장(`0x00RRGGBB`, [`SRC_W`] × [`SRC_H`])을 그림 칸에 늘려 얹는다. 바뀐 사각형 `(x0, y0, x1, y1)`.
    ///
    /// 바뀐 곳만 올리는 창 그리기(`damage`)에는 알리지 않는다 — 그쪽에는 이 자리가 바탕색 그대로라, 창을 다시 그려도 그림이 안 지워진다.
    pub fn video(&self, c: &mut Canvas<'_>, src: &[u32]) -> Option<(u32, u32, u32, u32)> {
        let (x, y, w, h) = self.video_at;
        if w == 0 || h == 0 || x + w > c.w || y + h > c.h || src.len() < SRC_W * SRC_H {
            return None;
        }
        let r = (x, y, x + w, y + h);
        if crate::damage::mode(c.buf) == crate::damage::RECORD {
            return Some(r); // 적기만 하는 차례: 얹지 않음 (뒤에 다시 부른다)
        }
        let step_x = ((SRC_W as u32) << 16) / w;
        for dy in 0..h {
            let sy = (dy as usize * SRC_H) / h as usize;
            let line = &src[sy * SRC_W..(sy + 1) * SRC_W];
            let py = y + dy;
            let at = (py * c.w + x) as usize;
            let bgr = c.bgr;
            let Some(out) = c.buf.get_mut(at..at + w as usize) else {
                break;
            };
            // 알약이 걸린 줄만 점마다 살핀다
            let covered = self
                .pills
                .iter()
                .any(|p| p.2 != 0 && py >= p.1 && py < p.1 + p.3);
            let mut fx = 0u32;
            for (dx, o) in out.iter_mut().enumerate() {
                let v = line[((fx >> 16) as usize).min(SRC_W - 1)];
                fx += step_x;
                if covered && self.pills.iter().any(|&p| p.2 != 0 && in_pill(p, x + dx as u32, py)) {
                    continue;
                }
                *o = if bgr {
                    v
                } else {
                    ((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF)
                };
            }
        }
        Some(r)
    }
}

fn level_text(v: &mut Txt<16>, n: i8) {
    let _ = if n > 0 {
        write!(v, "+{n}")
    } else {
        write!(v, "{n}")
    };
}


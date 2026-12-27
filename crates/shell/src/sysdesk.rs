// made in Kim.T.W. 수정일 : 2026-12-25
//! 시스템 보기 배치 탭의 책상 그림 — 9.0.23 `fe_sysview.inc`(`sv_sprites_load`·`draw_sysview`): USB `Icons\Sysview\*.png`(모니터·드라이브·하드·MIDI·조이스틱·마우스·테이프·카트리지)와
//! `Icons\Machines\<기종>.png`(본체 사진)를 장면 배율에 맞춰 줄여 책상 위에 놓는다. 그림을 읽고 줄이는 일은 부르는 쪽(`main.rs`)이 하고, 이 파일은 줄이기·.png.txt 읽기·장면 그리기만(호스트 시험).
//! 장면 = 1200×626 시안, 배율 `k`(1/1024 단위)로 창 안에 맞춘다.

use crate::font::Font;
use crate::overlay::Canvas;
use crate::status::col;
use crate::ui::{Ui, rgb};
use crate::uifont::{self, Face};

/// 장면에 쓰는 그림 종류 (9.0.23 `SP_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sp {
    Mon = 0,
    Drv,
    DrvFd,
    Hd,
    Mt32,
    Sc55,
    Joy,
    Mou,
    Tape,
    Cart,
    /// 4슬롯 확장 박스와, 그 칸 0~3 에 꽂힌 카트리지 그림(칸마다 폭이 달라 따로 줄임)
    Exp,
    Cx0,
    Cx1,
    Cx2,
    Cx3,
}

pub const SP_N: usize = 15;

/// 프로그램 안에 넣어 둔 기본 그림 (USB 의 `Icons\Sysview\*.png`·`Icons\Machines\default.png` 가 없을 때 쓴다 — 9.0.23 은 USB 에 그림이 없으면 빈 화면이었다)
pub fn embedded(path: &str) -> Option<&'static [u8]> {
    let p = path.trim_start_matches("Icons/").trim_start_matches("Icons\\");
    Some(match p {
        "Sysview/monitor.png" => include_bytes!("../assets/sysview/monitor.png"),
        "Sysview/drive.png" => include_bytes!("../assets/sysview/drive.png"),
        "Sysview/drivefd.png" => include_bytes!("../assets/sysview/drivefd.png"),
        "Sysview/hd.png" => include_bytes!("../assets/sysview/hd.png"),
        "Sysview/midi.png" => include_bytes!("../assets/sysview/midi.png"),
        "Sysview/gm.png" => include_bytes!("../assets/sysview/gm.png"),
        "Sysview/joystick.png" => include_bytes!("../assets/sysview/joystick.png"),
        "Sysview/mouse.png" => include_bytes!("../assets/sysview/mouse.png"),
        "Sysview/tape.png" => include_bytes!("../assets/sysview/tape.png"),
        "Sysview/cart.png" => include_bytes!("../assets/sysview/cart.png"),
        "Sysview/expander.png" => include_bytes!("../assets/sysview/expander.png"),
        "Machines/default.png" => include_bytes!("../assets/machines/default.png"),
        "Sysview/monitor.png.txt" => include_bytes!("../assets/sysview/monitor.png.txt"),
        "Sysview/drive.png.txt" => include_bytes!("../assets/sysview/drive.png.txt"),
        "Sysview/drivefd.png.txt" => include_bytes!("../assets/sysview/drivefd.png.txt"),
        "Sysview/hd.png.txt" => include_bytes!("../assets/sysview/hd.png.txt"),
        "Sysview/midi.png.txt" => include_bytes!("../assets/sysview/midi.png.txt"),
        "Sysview/gm.png.txt" => include_bytes!("../assets/sysview/gm.png.txt"),
        "Sysview/joystick.png.txt" => include_bytes!("../assets/sysview/joystick.png.txt"),
        "Sysview/mouse.png.txt" => include_bytes!("../assets/sysview/mouse.png.txt"),
        "Sysview/tape.png.txt" => include_bytes!("../assets/sysview/tape.png.txt"),
        "Sysview/cart.png.txt" => include_bytes!("../assets/sysview/cart.png.txt"),
        "Sysview/expander.png.txt" => include_bytes!("../assets/sysview/expander.png.txt"),
        "Machines/default.png.txt" => include_bytes!("../assets/machines/default.png.txt"),
        _ => return None,
    })
}

/// 그림 파일 이름과 줄일 폭(시안 단위, 9.0.23 `sv_sprites_load`)
pub const SPR_FILES: [(&str, u32); SP_N] = [
    ("monitor", 300),
    ("drive", 186),
    ("drivefd", 186),
    ("hd", 186),
    ("midi", 262),
    ("gm", 262),
    ("joystick", 88),
    ("mouse", 46),
    ("tape", 186 * 611 / 616),
    ("cart", 68),
    ("expander", 173),
    ("cart", 0),
    ("cart", 0),
    ("cart", 0),
    ("cart", 0),
];

/// 줄인 그림 하나: `store` 안 위치와 크기, 본체 상자(`body=`)·화면 구멍(`screen=`)·라벨 자리(`label=`)를 줄인 값
#[derive(Clone, Copy, Debug, Default)]
pub struct Spr {
    pub off: usize,
    pub w: u32,
    pub h: u32,
    pub bx: i32,
    pub by: i32,
    pub bw: i32,
    pub bh: i32,
    pub sx: i32,
    pub sy: i32,
    pub sw: i32,
    pub sh: i32,
    pub lx: i32,
    pub ly: i32,
    pub lw: i32,
    pub lh: i32,
    /// 확장 박스 그림의 칸 0~3 카트리지 자리 (`slotN=x,y,폭`, 줄인 값)
    pub slot: [[i32; 3]; 4],
}

/// `.png.txt` 의 `키=a,b,c,d` 줄에서 `key` 의 숫자 넷을 찾는다 (없으면 `None`, 모자란 칸은 0)
pub fn txt_get(t: &str, key: &str) -> Option<[i32; 4]> {
    for l in t.lines() {
        let l = l.trim_start_matches('\u{feff}').trim();
        let Some(rest) = l.strip_prefix(key).and_then(|r| r.strip_prefix('=')) else {
            continue;
        };
        let mut v = [0i32; 4];
        for (i, p) in rest.split(',').take(4).enumerate() {
            v[i] = p.trim().parse().unwrap_or(0);
        }
        return Some(v);
    }
    None
}

/// 원본 `sw × sh` RGBA 를 `dw × dh` 로 줄인다 (면적 평균, 투명도를 곱해 평균내 가장자리가 어두워지지 않게). `dst` 는 `dw*dh*4` 이상
pub fn scale_rgba(src: &[u8], sw: u32, sh: u32, dst: &mut [u8], dw: u32, dh: u32) {
    if sw == 0
        || sh == 0
        || dw == 0
        || dh == 0
        || src.len() < (sw * sh * 4) as usize
        || dst.len() < (dw * dh * 4) as usize
    {
        return;
    }
    for oy in 0..dh {
        let sy0 = oy * sh / dh;
        let sy1 = ((oy + 1) * sh / dh).max(sy0 + 1).min(sh);
        for ox in 0..dw {
            let sx0 = ox * sw / dw;
            let sx1 = ((ox + 1) * sw / dw).max(sx0 + 1).min(sw);
            let (mut t, mut n) = ([0u32; 4], 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let q = ((sy * sw + sx) * 4) as usize;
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
}

/// 줄인 그림을 `(x, y)`(음수 가능)에 알파로 올린다. `hole` 이 있으면 그 사각형은 그림의 투명한 곳이라 먼저 칠해 둔 색이 비친다(호출하는 쪽이 먼저 칠함)
pub fn blit(c: &mut Canvas<'_>, store: &[u8], s: &Spr, x: i32, y: i32) {
    for oy in 0..s.h as i32 {
        let dy = y + oy;
        if dy < 0 || dy >= c.h as i32 {
            continue;
        }
        for ox in 0..s.w as i32 {
            let dx = x + ox;
            if dx < 0 || dx >= c.w as i32 {
                continue;
            }
            let q = s.off + ((oy as u32 * s.w + ox as u32) * 4) as usize;
            let Some(p) = store.get(q..q + 4) else { return };
            let a = u32::from(p[3]);
            if a == 0 {
                continue;
            }
            if a == 255 {
                c.fill_rect(dx as u32, dy as u32, 1, 1, rgb([p[0], p[1], p[2]]));
                continue;
            }
            c.blend(dx as u32, dy as u32, a, rgb([p[0], p[1], p[2]]));
        }
    }
}

/// 꽂힌 MIDI 기계 하나: 종류(0 MT-32, 그 밖 = SC-55·GM 그림)와 이름
#[derive(Clone, Copy, Debug)]
pub struct MidiUnit<'a> {
    pub mt32: bool,
    pub name: &'a str,
}

/// 책상 위에 올릴 값
#[derive(Clone, Copy, Debug, Default)]
pub struct DeskData<'a> {
    pub machine: &'a str,
    /// 하드(이름, 없으면 `None`), 드라이브 수(0~2)와 디스크 이름, 카세트 단자 있나와 테이프 이름
    pub hd: Option<&'a str>,
    pub drives: u8,
    pub disk_a: Option<&'a str>,
    pub disk_b: Option<&'a str>,
    pub tape: bool,
    pub tape_name: Option<&'a str>,
    /// 본체에 직접 꽂힌 카트리지 이름 (슬롯 1·2)
    pub carts: [Option<&'a str>; 8],
    /// 지금 슬롯 확장 상태 (`msx::expand_state`: 비트 0 = 첫째, 비트 1 = 둘째 카트리지 슬롯이 4칸으로 나뉨)
    pub expand: u8,
    pub midi: [Option<MidiUnit<'a>>; 3],
    /// 마우스·조이스틱 포트 글 ("1: MSX 마우스" …)
    pub mouse: Option<&'a str>,
    pub joy: [Option<&'a str>; 2],
}

/// 줄인 그림들 (`store` 에 차례로) + 본체 사진
#[derive(Clone, Copy, Debug)]
pub struct Art {
    pub spr: [Option<Spr>; SP_N],
    /// 본체 사진과 원본 폭, 카트리지 겹침 자리 (원본 픽셀: slot1·slot2 의 x, y) 와 램프 자리
    pub body: Option<Spr>,
    pub body_src_w: u32,
    pub slot_at: [Option<(i32, i32)>; 2],
    pub led_at: [Option<(i32, i32)>; 3],
}

impl Art {
    pub const fn new() -> Self {
        Self {
            spr: [None; SP_N],
            body: None,
            body_src_w: 1,
            slot_at: [None; 2],
            led_at: [None; 3],
        }
    }

    /// 모니터·드라이브·하드·MIDI·조이스틱이 모두 있어야 그림 모드 (9.0.23 `sv_art`)
    pub fn ok(&self) -> bool {
        [
            Sp::Mon,
            Sp::Drv,
            Sp::DrvFd,
            Sp::Hd,
            Sp::Mt32,
            Sp::Sc55,
            Sp::Joy,
        ]
        .iter()
        .all(|&k| self.spr[k as usize].is_some())
    }
}

impl Default for Art {
    fn default() -> Self {
        Self::new()
    }
}

/// 그릴 때 넘기는 묶음: 줄인 그림 모음·표·꽂힌 장치·모니터 안에 비출 MSX 화면 작은 그림(화소 `u32` 를 바이트 4 개씩, 폭, 높이)
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub store: &'a [u8],
    pub art: &'a Art,
    pub data: &'a DeskData<'a>,
    pub thumb: Option<(&'a [u8], u32, u32)>,
    /// 구워 둔 방 그림이 준비됐으면 그것으로 그린다 (없으면 위의 그림 조각들로)
    pub room: Option<RoomPic<'a>>,
    /// 방 그림이 아직이면 옛 그림 위에 알림: `Some(Some(읽은 %))` = 읽는 중, `Some(None)` = 못 읽음
    pub loading: Option<Option<u32>>,
}

/// 방 둘러보기 그림 한 장: 화면 화소 값(장면 칸과 같은 크기), 바뀔 때마다 달라지는 번호, 이름표 자리([`crate::room3d::POINTS`] 차례, 그림 안의 점)
#[derive(Clone, Copy)]
pub struct RoomPic<'a> {
    pub img: &'a [u32],
    pub w: u32,
    pub h: u32,
    pub id: u32,
    pub pts: [Option<(i32, i32)>; crate::room3d::POINTS.len()],
}

/// 확장 박스가 아닌 둘째 슬롯(또는 둘째 확장 박스)의 첫 카트리지가 `carts` 의 몇 번째인가: 첫째 슬롯이 넷으로 나뉘었으면 4, 아니면 1
fn second_first(expand: u8) -> usize {
    if expand & 1 != 0 { 4 } else { 1 }
}

/// 구운 방의 조각 `id` 를 지금 구성에서 올리나 (꽂힌 것만): 하드·드라이브·디스크·레코더·MIDI 칸·카트리지·확장 박스·마우스·조이스틱
pub fn room_want(d: &DeskData<'_>, id: &str) -> bool {
    let x = d.expand;
    let cart = |i: usize| d.carts.get(i).is_some_and(Option::is_some);
    let midi = |n: usize, mt: bool| d.midi.iter().flatten().nth(n).is_some_and(|u| u.mt32 == mt);
    match id {
        "hd" => d.hd.is_some(),
        "fdA" => d.drives >= 1,
        "fdA_d" => d.drives >= 1 && d.disk_a.is_some(),
        "fdB" => d.drives >= 2,
        "fdB_d" => d.drives >= 2 && d.disk_b.is_some(),
        "tape" => d.tape,
        "midi0mt" => midi(0, true),
        "midi0gm" => midi(0, false),
        "midi1mt" => midi(1, true),
        "midi1gm" => midi(1, false),
        "midi2mt" => midi(2, true),
        "midi2gm" => midi(2, false),
        "s1" => x & 1 == 0 && cart(0),
        "s2" => x & 2 == 0 && cart(second_first(x)),
        "exp1" => x & 1 != 0,
        "exp2" => x & 2 != 0,
        "mouse" => d.mouse.is_some(),
        "joy1" => d.joy[0].is_some(),
        "joy2" => d.joy[1].is_some(),
        _ => {
            // e<박스>c<칸>
            let b = id.as_bytes();
            if b.len() != 4 || b[0] != b'e' || b[2] != b'c' || !(b'0'..=b'3').contains(&b[3]) {
                return false;
            }
            let j = usize::from(b[3] - b'0');
            match b[1] {
                b'1' => x & 1 != 0 && cart(j),
                b'2' => x & 2 != 0 && cart(second_first(x) + j),
                _ => false,
            }
        }
    }
}

/// 장면 배율 `k`(1/1024 단위): 시안 1200×626 이 `aw × ah` 에 들어가는 가장 큰 값 (9.0.23 `sv_layout`)
pub fn scene_k(aw: u32, ah: u32) -> u32 {
    (aw * 1024 / 1200).min(ah * 1024 / 626).max(1)
}

/// 장면을 그린다 (9.0.23 `draw_sysview` 배치 탭의 그림 모드). `(bx, by, bw, bh)` = 장면이 들어갈 칸. 돌려줌 = 모니터 화면 구멍 사각형(그 자리에 MSX 화면을 비춘다)
#[allow(clippy::too_many_arguments)]
pub fn draw_scene(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    scene: &Scene<'_>,
    k: u32,
    area: (u32, u32, u32, u32),
) {
    if let Some(room) = scene.room {
        draw_room(c, f, sc, scene.data, &room, area);
        return;
    }
    // 방 그림을 읽는 동안은 옛 그림을 그리지 않고 진행 막대만 (옛 그림이 먼저 보였다가 바뀌지 않게)
    if let Some(Some(p)) = scene.loading {
        draw_loading(c, f, sc, p, area);
        return;
    }
    let (store, art, d) = (scene.store, scene.art, scene.data);
    let ui = Ui::new(f, sc);
    let lh = f.height * sc;
    let (ax, ay, aw, ah) = area;
    let k = k.max(1);
    let sl = |v: i32| (i64::from(v) * i64::from(k) / 1024) as i32;
    let sw_px = sl(1200) as u32;
    let sh_px = sl(626) as u32;
    let x0 = ax + aw.saturating_sub(sw_px) / 2;
    let y0 = ay + if ah > sh_px { (ah - sh_px) / 2 } else { 0 };
    let sx = |v: i32| x0 as i32 + sl(v);
    let sy = |v: i32| y0 as i32 + sl(v);
    // 벽·책상 (책상은 위에서 아래로 짙어지는 색)
    c.fill_rect(
        ax,
        ay,
        aw,
        (sy(330) - ay as i32).max(0) as u32,
        rgb([238, 240, 242]),
    );
    let dtop = sy(330).max(ay as i32) as u32;
    let dh = (ay + ah).saturating_sub(dtop).max(1);
    for i in 0..dh {
        let m = |a: u32, b: u32| (a * (dh - i) + b * i) / dh;
        c.fill_rect(
            ax,
            dtop + i,
            aw,
            1,
            rgb([
                m(0xd9, 0xb8) as u8,
                m(0xc7, 0x9e) as u8,
                m(0xa6, 0x78) as u8,
            ]),
        );
    }
    c.fill_rect(ax, dtop, aw, sc.max(1), rgb([0xa8, 0x8e, 0x68]));
    // 새 글꼴이 있으면 시안 글꼴로 (자리는 그대로)
    let new = uifont::ready();
    let px = crate::browse_ui::Scale::of(c.w, c.h).p(12);
    let width = |s: &str| {
        if new {
            uifont::width(Face::Regular, s, px)
        } else {
            ui.tw(s)
        }
    };
    let txt = |c: &mut Canvas<'_>, x: i32, y: i32, s: &str, colr: [u8; 3], maxw: i32| {
        if x >= 0 && y >= 0 {
            if new {
                uifont::draw(
                    c,
                    Face::Regular,
                    x as u32,
                    y as u32,
                    lh,
                    s,
                    px,
                    colr,
                    maxw.max(0) as u32,
                );
            } else {
                ui.text_fit(c, x as u32, y as u32, s, colr, maxw.max(0) as u32);
            }
        }
    };
    let dark = [0x4a, 0x4f, 0x58];
    let dim = [0x7a, 0x7f, 0x88];
    // 카트리지 그림 + 라벨에 이름 (9.0.23 `sv_cart_art`)
    let cart_art = |c: &mut Canvas<'_>, cs: &Spr, ox: i32, oy: i32, name: &str| {
        blit(c, store, cs, ox, oy);
        if cs.lw > 0 {
            let (px2, pw, ph) = (ox + cs.lx + cs.lw / 12, cs.lw - cs.lw / 6, cs.lh * 55 / 100);
            let py2 = oy + cs.ly + cs.lh * 42 / 100;
            if py2 >= 0 && ph >= lh as i32 {
                c.fill_rect(
                    px2.max(0) as u32,
                    py2 as u32,
                    pw as u32,
                    ph as u32,
                    rgb([0xee, 0xe6, 0xd2]),
                );
                let tw = width(name).min(pw as u32) as i32;
                txt(c, px2 + (pw - tw) / 2, py2 + (ph - lh as i32) / 2, name, [0x2a, 0x2f, 0x36], pw);
            }
        }
    };
    // 슬롯 확장 박스: 켜진 커넥터마다 하나 (9.0.23 `sv_exp_count`·`sv_exp_conn`·`sv_exp_first_cart`)
    let x_ = d.expand;
    let exp_n = i32::from(x_ & 1) + i32::from(x_ >> 1 & 1);
    let exp_art = art.spr[Sp::Exp as usize].is_some()
        && (Sp::Cx0 as usize..=Sp::Cx3 as usize).all(|i| art.spr[i].is_some())
        && exp_n > 0;
    let exp_conn = |b: i32| if x_ == 3 { b } else { i32::from(x_ != 1) };
    let exp_first = |b: i32| if exp_conn(b) == 0 { 0 } else if x_ == 3 { 4 } else { 1 };
    let shift = if exp_art && exp_n > 1 { sl(30) } else { 0 };
    // 모니터 (본체 위): 화면 자리는 투명 — 뒤에 어두운 화면색을 먼저 칠한다
    if let Some(m) = art.spr[Sp::Mon as usize] {
        let mx = sx(610) - shift - m.w as i32 / 2;
        let my = sy(402) - m.h as i32;
        let (hx, hy, hw, hh) = (
            (mx + m.sx).max(0) as u32,
            (my + m.sy).max(0) as u32,
            m.sw.max(0) as u32,
            m.sh.max(0) as u32,
        );
        c.fill_rect(hx, hy, hw, hh, rgb([13, 15, 18]));
        if let Some((tp, tw, th)) = scene.thumb {
            // 지금 MSX 화면 (9.0.23 `sv_thumb`): 구멍 크기에 맞춰 가까운 점으로 비춤
            for oy in 0..hh.min(c.h.saturating_sub(hy)) {
                for ox in 0..hw.min(c.w.saturating_sub(hx)) {
                    let q = (((oy * th / hh.max(1)) * tw + ox * tw / hw.max(1)) * 4) as usize;
                    if let Some(b) = tp.get(q..q + 4) {
                        c.put_raw(
                            hx + ox,
                            hy + oy,
                            u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        );
                    }
                }
            }
        }
        blit(c, store, &m, mx, my);
    }
    // 본체 사진 + 꽂힌 카트리지
    let (bx, by, bw) = (sx(330) - shift, sy(410), sl(560));
    if let Some(b) = art.body {
        blit(c, store, &b, bx, by);
        for (i, at) in art.slot_at.iter().enumerate() {
            let (Some((px, py)), Some(name)) = (at, d.carts[i]) else {
                continue;
            };
            let sc_ = i64::from(b.w) * 1000 / i64::from(art.body_src_w.max(1));
            let (ox, oy) = (
                bx + (i64::from(*px) * sc_ / 1000) as i32,
                by + (i64::from(*py) * sc_ / 1000) as i32,
            );
            if let Some(cs) = art.spr[Sp::Cart as usize] {
                cart_art(c, &cs, ox, oy, name);
            }
        }
        let nm = d.machine;
        let tw = width(nm) as i32;
        txt(
            c,
            bx + bw / 2 - tw / 2,
            by + b.h as i32 + sl(10),
            nm,
            [0x2a, 0x2f, 0x36],
            bw,
        );
    }
    // 왼쪽 열: 외장 하드 · 드라이브 · 데이터 레코더 (있는 것만 위에서부터)
    let g14 = sl(14);
    let gap = sl(5);
    let hd = art.spr[Sp::Hd as usize];
    let drv = art.spr[Sp::Drv as usize];
    let fd = art.spr[Sp::DrvFd as usize];
    let tape = art.spr[Sp::Tape as usize];
    let nd = i32::from(d.drives.min(2));
    let mut tot = 0;
    if let (Some(_), Some(h)) = (d.hd, hd) {
        tot += h.bh + g14;
    }
    if let Some(dd) = drv {
        tot += match nd {
            1 => dd.bh + g14,
            2 => 2 * dd.bh + gap + g14,
            _ => 0,
        };
    }
    if let (true, Some(t)) = (d.tape, tape) {
        tot += sl(20 + 60 + 6) + lh as i32 + t.bh - sl(60);
    }
    let mut cur = (sy(516) - tot).min(sy(300)).max(sy(24));
    let (ax2, cx) = (sx(42), sx(42) + sl(186) + sl(8));
    let capw = (sx(346) - shift - cx).max(sl(90));
    if let (Some(name), Some(h)) = (d.hd, hd) {
        blit(c, store, &h, ax2, cur - h.by);
        let yc = cur + h.bh / 2;
        txt(
            c,
            cx,
            yc - lh as i32 - 1,
            crate::browse_ui::pick("외장 하드", "External HD", "外付けHD"),
            dark,
            capw,
        );
        txt(c, cx, yc + 2, name, dim, capw);
        cur += h.bh + g14;
    }
    for q in 0..nd {
        let name = if q == 0 { d.disk_a } else { d.disk_b };
        let spr = if name.is_some() { fd } else { drv };
        let Some(sp) = spr.or(drv) else { continue };
        blit(c, store, &sp, ax2, cur - sp.by);
        let yc = cur + sp.bh / 2;
        let lab = if q == 0 {
            crate::browse_ui::pick("드라이브 A", "Drive A", "ドライブA")
        } else {
            crate::browse_ui::pick("드라이브 B", "Drive B", "ドライブB")
        };
        txt(
            c,
            cx,
            if name.is_some() {
                yc - lh as i32 - 1
            } else {
                yc - lh as i32 / 2
            },
            lab,
            if name.is_some() { dark } else { dim },
            capw,
        );
        if let Some(n) = name {
            txt(c, cx, yc + 2, n, dim, capw);
        }
        cur += sp.bh + if q == 0 { gap } else { g14 };
    }
    if let (true, Some(t)) = (d.tape, tape) {
        let y = cur + sl(8);
        blit(c, store, &t, ax2, y - t.by);
        let label = crate::browse_ui::pick("데이터 레코더", "Data recorder", "データレコーダ");
        let lx = ax2 + t.bx;
        let ly = y + t.bh + sl(4);
        txt(c, lx, ly, label, dark, sl(240));
        if let Some(n) = d.tape_name {
            let w0 = width(label) as i32;
            txt(c, lx + w0, ly, " \u{b7} ", dark, sl(240));
            let w1 = width(" \u{b7} ") as i32;
            txt(c, lx + w0 + w1, ly, n, dark, (sl(240) - w0 - w1).max(0));
        }
    }
    // 오른쪽 열: MIDI 기계 (MT-32 는 MT-32 그림, 그 밖은 SC-55 그림)
    let units: [Option<MidiUnit>; 3] = d.midi;
    let km = units.iter().flatten().count() as i32;
    if km > 0
        && let Some(u0) = art.spr[Sp::Mt32 as usize]
    {
        let unit = u0.bh + lh as i32 + sl(10);
        let mut cury = (sy(416) - km * unit).max(sy(14));
        let ux = sx(910);
        for u in units.iter().flatten() {
            let sp = if u.mt32 {
                art.spr[Sp::Mt32 as usize]
            } else {
                art.spr[Sp::Sc55 as usize]
            };
            if let Some(sp) = sp {
                blit(c, store, &sp, ux, cury - sp.by);
                txt(c, ux + sp.bx, cury + sp.bh + sl(2), u.name, dark, sp.bw);
            }
            cury += unit;
        }
    }
    // 4슬롯 확장 박스: 컴퓨터 오른쪽 책상 위, 꽂힌 카트리지는 칸 0(아래)~3(위). 둘 다 켜면 나란히
    if exp_art && let Some(ep) = art.spr[Sp::Exp as usize] {
        let gap = sl(4);
        let total = exp_n * ep.w as i32 + (exp_n - 1) * gap;
        let right = sx(1192);
        let mut ex0 = sx(910);
        if ex0 + total > right {
            ex0 = (right - total).max(0);
        }
        let ey = sy(442);
        for b in 0..exp_n {
            let ex = ex0 + b * (ep.w as i32 + gap);
            blit(c, store, &ep, ex, ey);
            let nm = if exp_conn(b) == 0 { "SLOT1" } else { "SLOT2" };
            let tw = width(nm) as i32;
            txt(
                c,
                ex + ep.w as i32 * 46 / 100 - tw / 2,
                ey + ep.h as i32 * 72 / 100 - lh as i32 / 2,
                nm,
                [0xd9, 0xdd, 0xe3],
                ep.w as i32 / 3,
            );
            let first = exp_first(b) as usize;
            for j in (0..4usize).rev() {
                let (Some(Some(name)), Some(cs)) =
                    (d.carts.get(first + j), art.spr[Sp::Cx0 as usize + j])
                else {
                    continue;
                };
                cart_art(
                    c,
                    &cs,
                    ex + ep.slot[j][0] - cs.w as i32 / 2,
                    ey + ep.slot[j][1] - cs.h as i32,
                    name,
                );
            }
        }
    }
    // 마우스·조이스틱: 포트에 꽂힌 것만 본체 앞
    if let (Some(t), Some(m)) = (d.mouse, art.spr[Sp::Mou as usize]) {
        let (mx, my) = (sx(838) - shift, sy(500));
        blit(c, store, &m, mx, my);
        let lw = width(t) as i32;
        txt(
            c,
            mx + m.w as i32 / 2 - lw / 2,
            my + m.h as i32 + sl(4),
            t,
            dark,
            sl(140),
        );
    }
    for (q, t) in d.joy.iter().enumerate() {
        let (Some(t), Some(j)) = (t, art.spr[Sp::Joy as usize]) else {
            continue;
        };
        let (jx, jy) = (sx(if q == 0 { 409 } else { 705 }), sy(525));
        blit(c, store, &j, jx, jy);
        // 그림 밑에 이름표를 둘 자리가 없으면(장면 아래 끝) 그림 오른쪽 아래에 붙임
        let (mut tx, mut ty) = (jx, jy + j.h as i32 + sl(4));
        if ty + lh as i32 > sy(626) {
            tx = jx + j.w as i32 + sl(6);
            ty = (sy(626) - lh as i32 - sl(6)).max(0);
        }
        txt(c, tx, ty, t, dark, sl(140));
    }
    let _ = (col::TEXT, aw);
    // 방 그림 파일은 있는데 못 읽었으면 옛 그림 위에 알림
    if scene.loading == Some(None) {
        use crate::browse_ui::pick;
        let t = pick("방 그림을 못 읽었습니다 (창을 다시 열면 다시 읽음)", "Could not load the room (reopen to retry)", "部屋の絵を読めません");
        let tw = width(t) as i32;
        let (x, y) = (ax as i32 + aw as i32 / 2 - tw / 2, ay as i32 + sl(8));
        c.fill_rect((x - sl(10)).max(0) as u32, y.max(0) as u32, (tw + sl(20)).max(0) as u32, lh + sl(8).max(0) as u32, rgb([0x1c, 0x20, 0x27]));
        txt(c, x, y + sl(4), t, [0xf2, 0xf4, 0xf7], aw as i32);
    }
}

/// 방 그림을 읽는 동안의 칸: 어두운 바탕, 가운데에 글과 진행 막대
fn draw_loading(c: &mut Canvas<'_>, f: &Font, sc: u32, percent: u32, area: (u32, u32, u32, u32)) {
    use crate::browse_ui::pick;
    let (ax, ay, aw, ah) = area;
    c.fill_rect(ax, ay, aw, ah, rgb([0x1c, 0x20, 0x27]));
    let ui = Ui::new(f, sc);
    let new = uifont::ready();
    let px = crate::browse_ui::Scale::of(c.w, c.h).p(14);
    let lh = if new { px * 3 / 2 } else { f.height * sc };
    let mut t = crate::toolwin::Txt::<64>::new();
    t.push(pick("방 그림 읽는 중 ", "Loading the room ", "部屋の絵を読み込み中 ")).num(u64::from(percent)).push("%");
    let tw = if new { uifont::width(Face::Regular, t.as_str(), px) } else { ui.tw(t.as_str()) };
    let (tx, ty) = (ax + aw.saturating_sub(tw) / 2, ay + (ah / 2).saturating_sub(lh));
    if new {
        uifont::draw(c, Face::Regular, tx, ty, lh, t.as_str(), px, [0xf2, 0xf4, 0xf7], tw);
    } else {
        ui.text_fit(c, tx, ty, t.as_str(), [0xf2, 0xf4, 0xf7], tw);
    }
    let (bw, bh) = (aw / 3, (sc * 4).max(4));
    let (bx, by) = (ax + (aw - bw) / 2, ay + ah / 2 + lh / 2);
    c.fill_rect(bx, by, bw, bh, rgb([0x3a, 0x40, 0x4c]));
    c.fill_rect(bx, by, bw * percent.min(100) / 100, bh, rgb([0x4b, 0x8b, 0xff]));
}

/// 구운 방 그림을 장면 칸에 올리고, 꽂힌 기기마다 이름표(어두운 딱지)를 그 기기 위에 붙인다
fn draw_room(c: &mut Canvas<'_>, f: &Font, sc: u32, d: &DeskData<'_>, room: &RoomPic<'_>, area: (u32, u32, u32, u32)) {
    use crate::browse_ui::pick;
    use crate::toolwin::Txt;
    let (ax, ay, aw, ah) = area;
    c.blit(ax, ay, room.w.min(aw), room.h.min(ah), room.img, room.id);
    let ui = Ui::new(f, sc);
    let new = uifont::ready();
    let px = crate::browse_ui::Scale::of(c.w, c.h).p(12);
    let lh = if new { px * 3 / 2 } else { f.height * sc };
    let pad = (lh / 3).max(2);
    // 딱지 하나: 줄들을 `(x, y)` 바로 위에 가운데로 (장면 칸 밖으로는 안 나감). 먼저 놓인 딱지와 겹치면 그 위로 올린다
    let mut placed = [(0u32, 0u32, 0u32, 0u32); 16];
    let mut np = 0usize;
    let mut tag = |c: &mut Canvas<'_>, at: Option<(i32, i32)>, lines: &[&str]| {
        let lines = || lines.iter().filter(|l| !l.is_empty());
        let (Some((x, y)), n) = (at, lines().count() as u32) else {
            return;
        };
        let width = |s: &str| if new { uifont::width(Face::Regular, s, px) } else { ui.tw(s) };
        let tw = lines().map(|l| width(l)).max().unwrap_or(0).min(aw / 3);
        if n == 0 || tw == 0 {
            return;
        }
        let (bw, bh) = (tw + 2 * pad, n * lh + pad);
        let bx = (ax as i32 + x - bw as i32 / 2).clamp(ax as i32, (ax + aw).saturating_sub(bw) as i32) as u32;
        let mut by = (ay as i32 + y - bh as i32).clamp(ay as i32, (ay + ah).saturating_sub(bh) as i32) as u32;
        let gap = sc.max(1) * 2;
        for _ in 0..np {
            let hit = placed[..np].iter().find(|&&(qx, qy, qw, qh)| bx < qx + qw && qx < bx + bw && by < qy + qh + gap && qy < by + bh + gap);
            match hit {
                Some(&(_, qy, _, _)) if qy >= ay + bh + gap => by = qy - bh - gap,
                _ => break,
            }
        }
        if np < placed.len() {
            placed[np] = (bx, by, bw, bh);
            np += 1;
        }
        c.fill_rect(bx, by, bw, bh, rgb([0x1c, 0x20, 0x27]));
        c.fill_rect(bx, by + bh - sc.max(1), bw, sc.max(1), rgb([0x4b, 0x8b, 0xff]));
        for (i, l) in lines().enumerate() {
            let (tx, ty) = (bx + pad, by + pad / 2 + i as u32 * lh);
            if new {
                uifont::draw(c, Face::Regular, tx, ty, lh, l, px, [0xf2, 0xf4, 0xf7], tw);
            } else {
                ui.text_fit(c, tx, ty, l, [0xf2, 0xf4, 0xf7], tw);
            }
        }
    };
    let pt = |name: &str| crate::room3d::POINTS.iter().position(|p| *p == name).and_then(|i| room.pts[i]);
    tag(c, pt("body"), &[d.machine]);
    if let Some(name) = d.hd {
        tag(c, pt("hd"), &[name]);
    }
    // 드라이브: 위가 B, 아래가 A
    let nd = d.drives.min(2);
    let drive = |q: u8, name: Option<&str>| {
        let mut t = Txt::<48>::new();
        t.push(if q == 0 { "A: " } else { "B: " }).push(name.unwrap_or_else(|| pick("빈 드라이브", "empty", "空")));
        t
    };
    let (da, db) = (drive(0, d.disk_a), drive(1, d.disk_b));
    match nd {
        1 => tag(c, pt("fd1"), &[da.as_str()]),
        2 => tag(c, pt("fd2"), &[db.as_str(), da.as_str()]),
        _ => {}
    }
    if d.tape {
        let mut t = Txt::<64>::new();
        t.push(pick("데이터 레코더", "Data recorder", "データレコーダ"));
        if let Some(n) = d.tape_name {
            t.push(" \u{b7} ").push(n);
        }
        tag(c, pt("tape"), &[t.as_str()]);
    }
    // MIDI: 아래부터 쌓였으니 이름은 위에서 아래로 거꾸로
    let mut names = [""; 3];
    let mut km = 0;
    for u in d.midi.iter().flatten() {
        names[km] = u.name;
        km += 1;
    }
    names[..km].reverse();
    if km > 0 {
        tag(c, pt(["midi1", "midi2", "midi3"][km - 1]), &names[..km]);
    }
    // 카트리지: 본체에 바로 꽂힌 것, 확장 박스에 꽂힌 것(칸 번호와 함께)
    let x = d.expand;
    let second = second_first(x);
    for (bit, first, direct, boxed, title) in [(1u8, 0usize, "s1", "exp1", "SLOT 1"), (2, second, "s2", "exp2", "SLOT 2")] {
        if x & bit == 0 {
            if let Some(Some(name)) = d.carts.get(first) {
                tag(c, pt(direct), &[name]);
            }
            continue;
        }
        let mut rows = [Txt::<48>::new(), Txt::<48>::new(), Txt::<48>::new(), Txt::<48>::new()];
        for (j, row) in rows.iter_mut().enumerate() {
            if let Some(Some(name)) = d.carts.get(first + j) {
                row.push(["1: ", "2: ", "3: ", "4: "][j]).push(name);
            }
        }
        tag(c, pt(boxed), &[title, rows[0].as_str(), rows[1].as_str(), rows[2].as_str(), rows[3].as_str()]);
    }
    if let Some(t) = d.mouse {
        tag(c, pt("mouse"), &[t]);
    }
    for (q, t) in d.joy.iter().enumerate() {
        if let Some(t) = t {
            tag(c, pt(["joy1", "joy2"][q]), &[t]);
        }
    }
}


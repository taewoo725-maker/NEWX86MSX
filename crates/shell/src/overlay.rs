// made in Kim.T.W. 수정일 : 2026-12-28
//! 화면 위에 창을 겹쳐 그리는 바탕(S2a): 사각형·글자·창·목록 메뉴. 뒤 버퍼(`&mut [u32]`) 위에 직접 그린다 — 호스트에서 시험한다.
//! 색은 `0x00RRGGBB` 로 쓰고 [`Canvas::px`] 가 화면의 화소 순서(RGB/BGR)로 바꾼다.

use crate::damage;
use crate::font::Font;
use crate::status::{self, col};
use crate::ui::{ACC2, ROWSEL, Ui, WHITE};

/// 그리기 면: 뒤 버퍼와 크기, 화소 순서
pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub w: u32,
    pub h: u32,
    /// 화소가 BGR 순서인가(`Screen::bgr`)
    pub bgr: bool,
}

/// 메뉴 색 (0x00RRGGBB)
pub const BACK: u32 = 0x0020_2838;
pub const BORDER: u32 = 0x0090_A0C0;
pub const TITLE_BG: u32 = 0x0030_4878;
pub const TEXT: u32 = 0x00E8_E8E8;
pub const SEL_BG: u32 = 0x00D0_A030;
pub const SEL_TEXT: u32 = 0x0010_1010;

impl Canvas<'_> {
    /// `0x00RRGGBB` → 화면 화소 값
    pub fn px(&self, rgb: u32) -> u32 {
        if self.bgr {
            rgb
        } else {
            ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
        }
    }

    fn put(&mut self, x: u32, y: u32, v: u32) {
        if x >= self.w || y >= self.h {
            return;
        }
        match damage::mode(self.buf) {
            damage::OFF => damage::touched(self.buf),
            damage::PROBE => {}
            damage::RECORD => return damage::record_px(x, y, v),
            _ if !damage::dirty_px(x, y) => return,
            _ => {}
        }
        if let Some(p) = self.buf.get_mut((y * self.w + x) as usize) {
            *p = v;
        }
    }

    /// 화면 순서 화소 값을 그대로 쓴다 (`buf` 에 바로 쓰지 말고 이것으로 — [`damage`])
    pub(crate) fn put_raw(&mut self, x: u32, y: u32, v: u32) {
        self.put(x, y, v);
    }

    /// 섞기 전 확인: 기록 때는 읽지 않고 적어 두기만, 자르기 때는 바뀐 타일만. 돌려줌 = 섞어야 하나
    #[inline]
    fn blends(&self, x: u32, y: u32, a: u32, fg: u32) -> bool {
        match damage::mode(self.buf) {
            damage::RECORD => {
                damage::record_px(x, y, damage::key(&[2, a, fg]));
                false
            }
            damage::CLIP => damage::dirty_px(x, y),
            _ => true,
        }
    }

    /// 한 점을 진하기 `a`(0~255)만큼 섞는다 (새 글꼴·선 그림)
    pub(crate) fn blend(&mut self, x: u32, y: u32, a: u32, fg: u32) {
        if a == 0 || x >= self.w || y >= self.h || !self.blends(x, y, a, fg) {
            return;
        }
        let Some(&o) = self.buf.get((y * self.w + x) as usize) else {
            return;
        };
        let o = self.px(o);
        let mix = |sh: u32| (((o >> sh) & 255) * (255 - a) + ((fg >> sh) & 255) * a) / 255;
        let v = self.px((mix(16) << 16) | (mix(8) << 8) | mix(0));
        self.put(x, y, v);
    }

    /// 사각형 채우기 (화면 밖은 잘림)
    pub fn fill_rect(&mut self, x: u32, y: u32, w: u32, h: u32, rgb: u32) {
        let v = self.px(rgb);
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x >= x1 || y >= y1 {
            return;
        }
        let m = damage::mode(self.buf);
        if m == damage::RECORD {
            return damage::record_fill(self, x, y, w, h, v);
        }
        if m == damage::OFF {
            damage::touched(self.buf);
        }
        if m == damage::PROBE {
            damage::probe_fill(self, x, y, w, h);
        }
        if m != damage::CLIP {
            for yy in y..y1 {
                let row = (yy * self.w) as usize;
                if let Some(s) = self.buf.get_mut(row + x as usize..row + x1 as usize) {
                    s.fill(v);
                }
            }
            return;
        }
        // 자르기: 타일 줄마다 바뀐 타일이 이어진 구간만
        for ty in y >> damage::SHIFT..=(y1 - 1) >> damage::SHIFT {
            let (ya, yb) = (
                (ty << damage::SHIFT).max(y),
                ((ty + 1) << damage::SHIFT).min(y1),
            );
            let (mut tx, last) = (x >> damage::SHIFT, (x1 - 1) >> damage::SHIFT);
            while tx <= last {
                if !damage::dirty_tile(tx, ty) {
                    tx += 1;
                    continue;
                }
                let from = (tx << damage::SHIFT).max(x);
                while tx <= last && damage::dirty_tile(tx, ty) {
                    tx += 1;
                }
                let to = (tx << damage::SHIFT).min(x1);
                for yy in ya..yb {
                    let row = (yy * self.w) as usize;
                    if let Some(s) = self.buf.get_mut(row + from as usize..row + to as usize) {
                        s.fill(v);
                    }
                }
            }
        }
    }

    /// 미리 만들어 둔 화면 화소(`px` 로 바꾼 값) `w`×`h` 를 줄째 복사한다 (화면 밖은 잘림). `id` = 그림 내용이 같으면 같은 값 — 바뀐 곳만 그리기([`damage`])가 이 값으로 같은 그림인지 안다
    pub fn blit(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u32], id: u32) {
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x >= x1 || y >= y1 || src.len() < (w * h) as usize {
            return;
        }
        let m = damage::mode(self.buf);
        if m == damage::RECORD {
            damage::op(self, i64::from(x), i64::from(y), i64::from(w), i64::from(h), || damage::key(&[8, x, y, w, h, id]));
            return;
        }
        if m == damage::OFF {
            damage::touched(self.buf);
        }
        let n = (x1 - x) as usize;
        for yy in y..y1 {
            let s = ((yy - y) * w) as usize;
            let row = (yy * self.w) as usize;
            if m != damage::CLIP {
                if let Some(d) = self.buf.get_mut(row + x as usize..row + x1 as usize) {
                    d.copy_from_slice(&src[s..s + n]);
                }
                continue;
            }
            // 자르기: 바뀐 타일에 걸친 구간만
            let ty = yy >> damage::SHIFT;
            let (mut tx, last) = (x >> damage::SHIFT, (x1 - 1) >> damage::SHIFT);
            while tx <= last {
                if !damage::dirty_tile(tx, ty) {
                    tx += 1;
                    continue;
                }
                let from = (tx << damage::SHIFT).max(x);
                while tx <= last && damage::dirty_tile(tx, ty) {
                    tx += 1;
                }
                let to = (tx << damage::SHIFT).min(x1);
                if let Some(d) = self.buf.get_mut(row + from as usize..row + to as usize) {
                    let o = s + (from - x) as usize;
                    d.copy_from_slice(&src[o..o + (to - from) as usize]);
                }
            }
        }
    }

    /// 화면 전체를 `rgb` 쪽으로 `a`/255 만큼 섞는다 (팝업 뒤 어둡게)
    pub(crate) fn shade(&mut self, a: u32, rgb: u32) {
        let (w, h) = (self.w, self.h);
        if !damage::op(self, 0, 0, i64::from(w), i64::from(h), || {
            damage::key(&[3, a, rgb])
        }) {
            return;
        }
        let clip = damage::mode(self.buf) == damage::CLIP;
        for y in 0..h {
            for x in 0..w {
                if !clip || damage::dirty_px(x, y) {
                    self.blend(x, y, a, rgb);
                }
            }
        }
    }

    /// 테두리(1점)
    pub fn frame(&mut self, x: u32, y: u32, w: u32, h: u32, rgb: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.fill_rect(x, y, w, 1, rgb);
        self.fill_rect(x, y + h - 1, w, 1, rgb);
        self.fill_rect(x, y, 1, h, rgb);
        self.fill_rect(x + w - 1, y, 1, h, rgb);
    }

    /// 한 글자를 그린다(9.0.23 `draw_glyph`, 배율 1). `bg` 가 `Some` 이면 칸 배경도 칠한다. 그린 폭을 돌려준다.
    pub fn glyph(&mut self, f: &Font, x: u32, y: u32, cp: u32, fg: u32, bg: Option<u32>) -> u32 {
        self.glyph_s(f, x, y, cp, fg, bg, 1)
    }

    /// 배율 `s`(정수)로 키워 그린다 — 한 점이 `s`×`s` 점. 그린 폭(키운 뒤)을 돌려준다.
    #[allow(clippy::too_many_arguments)]
    pub fn glyph_s(
        &mut self,
        f: &Font,
        x: u32,
        y: u32,
        cp: u32,
        fg: u32,
        bg: Option<u32>,
        s: u32,
    ) -> u32 {
        let Some(g) = f.glyph_or_q(cp) else { return 0 };
        let w = u32::from(g.adv) * s;
        let gh = f.hd().map_or(0, |h| h.height).max(f.height * s);
        let key = || {
            damage::key(&[
                4,
                core::ptr::from_ref(f) as usize as u32,
                x,
                y,
                cp,
                fg,
                bg.unwrap_or(u32::MAX),
                s,
            ])
        };
        if !damage::op(
            self,
            i64::from(x),
            i64::from(y),
            i64::from(w),
            i64::from(gh),
            key,
        ) {
            return w;
        }
        if let Some(b) = bg {
            self.fill_rect(x, y, w, f.height * s, b);
        }
        // 9.0.23 5.3.34: 배율 2 이고 글꼴 파일에 두 배 글꼴이 있으면 키우지 않고 그 글자를 그대로 (자리·줄 높이는 같음)
        if s == 2
            && let Some(hf) = f.hd()
            && let Some(hg) = hf.glyph(cp)
        {
            for r in 0..hf.height {
                for c in 0..w {
                    let a = if c < u32::from(hg.adv) {
                        hf.alpha(hg, r, c)
                    } else {
                        0
                    };
                    self.put_aa(x + c, y + r, a, fg);
                }
            }
            return w;
        }
        for r in 0..f.height {
            for c in 0..u32::from(g.adv) {
                let a = f.alpha(g, r, c);
                if a != 0 {
                    for sy in 0..s {
                        for sx in 0..s {
                            self.put_aa(x + c * s + sx, y + r * s + sy, a, fg);
                        }
                    }
                }
            }
        }
        w
    }

    /// 부드러운 글꼴 한 점 (9.0.23 `put_aa`): 진하기 `a` 0~15, 15 면 글자 색, 그 사이는 지금 화면 색 위에 섞음
    fn put_aa(&mut self, x: u32, y: u32, a: u8, fg: u32) {
        if a == 0 || x >= self.w || y >= self.h {
            return;
        }
        if a >= 15 {
            let v = self.px(fg);
            self.put(x, y, v);
            return;
        }
        if !self.blends(x, y, u32::from(a), fg) {
            return;
        }
        let Some(&o) = self.buf.get((y * self.w + x) as usize) else {
            return;
        };
        let o = self.px(o); // 화면 순서 → 0x00RRGGBB (같은 바꿈)
        let a = u32::from(a);
        let mix = |sh: u32| (((o >> sh) & 255) * (15 - a) + ((fg >> sh) & 255) * a) / 15;
        let v = self.px((mix(16) << 16) | (mix(8) << 8) | mix(0));
        self.put(x, y, v);
    }

    /// 문자열(UTF-8)을 그린다. 그린 폭을 돌려준다.
    pub fn text(&mut self, f: &Font, x: u32, y: u32, s: &str, fg: u32, bg: Option<u32>) -> u32 {
        self.text_s(f, x, y, s, fg, bg, 1)
    }

    /// 배율 `sc` 로 문자열을 그린다.
    #[allow(clippy::too_many_arguments)]
    pub fn text_s(
        &mut self,
        f: &Font,
        x: u32,
        y: u32,
        s: &str,
        fg: u32,
        bg: Option<u32>,
        sc: u32,
    ) -> u32 {
        let mut w = 0;
        for ch in s.chars() {
            w += self.glyph_s(f, x + w, y, ch as u32, fg, bg, sc);
        }
        w
    }
}

/// 메뉴 키(HID 사용 번호나 스캔 코드를 앞단이 이 값으로 바꿔 넘긴다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Enter,
    Esc,
    /// 왼쪽·오른쪽 (믹서 음량 — 목록 메뉴는 무시)
    Left,
    Right,
    /// `[`·`]`·`\` (믹서 좌우 팬: 왼쪽으로 −10 · 오른쪽으로 +10 · 가운데 — 9.0.23 믹서 키. 목록 메뉴는 무시)
    PanLeft,
    PanRight,
    PanCenter,
    /// Space (9.0.23 믹서: Enter 처럼 끄기/켜기 — 목록 메뉴는 무시)
    Space,
    /// Tab (9.0.23 속성 창: 다음 탭 — 그 밖의 창은 무시)
    Tab,
    /// 윗줄 숫자 1~8 (9.0.23 속성 창: 탭 번호 — 그 밖의 창은 무시)
    Num(u8),
    /// PgUp·PgDn (상태 불러오기 창)
    PageUp,
    PageDown,
    /// `A` (속성 창 소리 탭: AUTO — 그 밖의 창은 무시)
    Auto,
    /// Ins (속성 창 MIDI: 음원 꽂기 · MIDI 전면창: 파일 고르기 — 그 밖의 창은 무시)
    Insert,
    /// Del (MIDI 전면창: 파일 연주 멈춤 — 그 밖의 창은 무시)
    Delete,
    /// Home (MIDI 전면창: 음원 고르기 — 그 밖의 창은 무시)
    Home,
}

impl Key {
    /// USB HID 사용 번호(키보드 보고의 키 칸) → 메뉴 키
    pub fn from_hid(usage: u8) -> Option<Key> {
        match usage {
            0x2F => Some(Key::PanLeft),   // [
            0x30 => Some(Key::PanRight),  // ]
            0x31 => Some(Key::PanCenter), // \
            0x2C => Some(Key::Space),
            0x04 => Some(Key::Auto),
            0x2B => Some(Key::Tab),
            0x1E..=0x25 => Some(Key::Num(usage - 0x1E + 1)),
            0x52 => Some(Key::Up),
            0x51 => Some(Key::Down),
            0x28 | 0x58 => Some(Key::Enter), // Enter, 키패드 Enter
            0x29 => Some(Key::Esc),
            0x50 => Some(Key::Left),
            0x4F => Some(Key::Right),
            0x4B => Some(Key::PageUp),
            0x4E => Some(Key::PageDown),
            0x49 => Some(Key::Insert),
            0x4A => Some(Key::Home),
            0x4C => Some(Key::Delete),
            _ => None,
        }
    }
}

/// PS/2 세트 1 바이트 흐름 → 메뉴 키(누름만; E0 접두 처리, 뗌·그 밖은 버림)
#[derive(Default)]
pub struct Ps2Keys {
    e0: bool,
}

impl Ps2Keys {
    pub fn push(&mut self, b: u8) -> Option<Key> {
        if b == 0xE0 || b == 0xE1 {
            self.e0 = true;
            return None;
        }
        let ext = core::mem::take(&mut self.e0);
        if b & 0x80 != 0 {
            return None; // 뗌
        }
        match (ext, b) {
            (_, 0x48) => Some(Key::Up), // E0 48 = ↑, 키패드 8 도
            (_, 0x50) => Some(Key::Down),
            (_, 0x1C) => Some(Key::Enter),
            (_, 0x4B) => Some(Key::Left), // E0 4B = ←, 키패드 4 도
            (_, 0x4D) => Some(Key::Right),
            (true, 0x52) => Some(Key::Insert), // E0 52 = Ins
            (true, 0x47) => Some(Key::Home),   // E0 47 = Home
            (true, 0x53) => Some(Key::Delete), // E0 53 = Del
            (_, 0x49) => Some(Key::PageUp),
            (_, 0x51) => Some(Key::PageDown),
            (false, 0x1A) => Some(Key::PanLeft),   // [
            (false, 0x1B) => Some(Key::PanRight),  // ]
            (false, 0x2B) => Some(Key::PanCenter), // \
            (false, 0x39) => Some(Key::Space),
            (false, 0x1E) => Some(Key::Auto),
            (false, 0x0F) => Some(Key::Tab),
            (false, 0x02..=0x09) => Some(Key::Num(b - 0x02 + 1)),
            (false, 0x01) => Some(Key::Esc),
            _ => None,
        }
    }
}

/// 메뉴가 알리는 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// 항목을 골랐다(번호)
    Chosen(usize),
    /// 닫기(Esc)
    Close,
}

/// 목록 메뉴: 제목과 항목들, 선택 막대. 위아래로 돌아간다(맨 위에서 ↑ = 맨 아래).
pub struct ListMenu<'a> {
    pub title: &'a str,
    pub items: &'a [&'a str],
    pub sel: usize,
}

impl<'a> ListMenu<'a> {
    pub fn new(title: &'a str, items: &'a [&'a str]) -> Self {
        Self {
            title,
            items,
            sel: 0,
        }
    }

    /// 키 하나를 처리한다.
    pub fn key(&mut self, k: Key) -> Event {
        let n = self.items.len();
        match k {
            Key::Up if n > 0 => {
                self.sel = (self.sel + n - 1) % n;
                Event::None
            }
            Key::Down if n > 0 => {
                self.sel = (self.sel + 1) % n;
                Event::None
            }
            Key::Enter if n > 0 => Event::Chosen(self.sel),
            Key::Esc => Event::Close,
            _ => Event::None,
        }
    }

    /// 창 크기(점): 가장 긴 줄에 맞춤. `sc` = 배율 (9.0.23 `ui_card` 머리 + 줄 + 명령 줄)
    pub fn size(&self, f: &Font, sc: u32) -> (u32, u32) {
        let ui = Ui::new(f, sc);
        let widest = self
            .items
            .iter()
            .map(|s| f.text_width(s))
            .chain(core::iter::once(f.text_width(self.title)))
            .max()
            .unwrap_or(0);
        let h = ui.head_h()
            + 3 * sc
            + 16 * sc
            + self.items.len() as u32 * ui.row_h()
            + ui.cmdbar_h()
            + 4 * sc;
        ((widest * sc + 90 * sc).max(260 * sc), h)
    }

    /// 화면 가운데에 그린다(배율 `sc`). 그린 사각형 `(x, y, w, h)` 를 돌려준다(그 부분만 화면에 올리면 됨).
    pub fn draw(&self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let ui = Ui::new(f, sc);
        let (w, h) = self.size(f, sc);
        let (w, h) = (w.min(c.w), h.min(c.h));
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let b = ui.card(c, x, y, w, h, self.title, "", "");
        let rh = ui.row_h();
        for (i, s) in self.items.iter().enumerate() {
            let ry = b.y + 8 * sc + i as u32 * rh;
            let on = i == self.sel;
            ui.row(
                c,
                b.x + 8 * sc,
                ry,
                b.w - 16 * sc,
                b.x + 8 * sc + (b.w - 16 * sc) / 2,
                s,
                "",
                crate::ui::Kind::Text,
                on,
                true,
            );
        }
        let cy = y + h - ui.cmdbar_h() - 2 * sc;
        ui.cmdbar(c, b.x, cy, b.w, &[("↑/↓", ""), ("Enter", ""), ("Esc", "")]);
        (x, y, w + 4 * sc, h + 6 * sc)
    }
}

/// 파일 고르기 창의 한 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileRow<'a> {
    pub name: &'a str,
    pub dir: bool,
    pub size: u64,
    /// 오른쪽 끝 글을 따로 줄 때(설정 값 등) — `None` 이면 폴더 `<DIR>` / 크기 KiB
    pub info: Option<&'a str>,
}

/// 파일 고르기 창 (S2b): 제목(지금 폴더)·도움말·메모 줄(드라이브 B·IDE 로 고른 것)·스크롤 목록.
/// 키 처리와 폴더 읽기는 부르는 쪽(`usbmenu`)이 하고, 이것은 그리기와 보이는 범위만 맡는다.
pub struct FileView<'a> {
    pub title: &'a str,
    pub help: &'a [&'a str],
    pub notes: &'a [&'a str],
    /// 비었을 때 보일 글
    pub empty: &'a str,
    pub sel: usize,
    pub top: usize,
}

impl FileView<'_> {
    /// 창 크기(점): 화면 가득(바깥 여백 10 점, 9.0.23 `card_rect`)
    pub fn size(c: &Canvas<'_>, sc: u32) -> (u32, u32) {
        let ui_m = 10 * sc;
        (
            c.w.saturating_sub(2 * ui_m),
            c.h.saturating_sub(2 * ui_m + 6 * sc),
        )
    }

    /// 목록이 차지하는 줄 수 (창 높이에서 머리·메모·명령 줄을 뺀 것)
    pub fn visible(&self, f: &Font, h: u32, sc: u32) -> usize {
        let ui = Ui::new(f, sc);
        let top = ui.head_h() + 2 * sc + 8 * sc + self.notes.len() as u32 * ui.lh();
        let bottom = h.saturating_sub(ui.cmdbar_h() + 2 * sc + 10 * sc);
        (bottom.saturating_sub(top) / (ui.lh() + 8 * sc)).max(1) as usize
    }

    /// 점 `(px, py)` 아래의 항목 번호 — `draw` 의 줄 자리와 같다. `notes` = 메모 줄 수, `top` = 그릴 때의 첫 줄, `n` = 항목 수
    #[allow(clippy::too_many_arguments)]
    pub fn row_at(
        c: &Canvas<'_>,
        f: &Font,
        sc: u32,
        notes: usize,
        top: usize,
        n: usize,
        px: i32,
        py: i32,
    ) -> Option<usize> {
        let ui = Ui::new(f, sc);
        let o = ui.full_rect(c);
        let vis = FileView {
            title: "",
            help: &[],
            notes: &[],
            empty: "",
            sel: 0,
            top: 0,
        }
        .visible(f, o.h.saturating_sub(notes as u32 * ui.lh()), sc);
        // `card` 의 안쪽 자리: 가로 1 점, 머리 아래 2 점
        let (x, w) = (o.x + 15 * sc, o.w.saturating_sub(30 * sc));
        let y = o.y + ui.head_h() + 10 * sc + notes as u32 * ui.lh();
        let (px, py) = (u32::try_from(px).ok()?, u32::try_from(py).ok()?);
        if px < x || px >= x + w || py < y {
            return None;
        }
        let k = ((py - y) / (ui.lh() + 8 * sc)) as usize;
        (k < vis && top + k < n).then_some(top + k)
    }

    /// 선택이 보이게 `top` 을 맞춘다 (`n` = 항목 수, `vis` = 보이는 줄 수)
    pub fn scroll(&mut self, n: usize, vis: usize) {
        if n == 0 {
            self.sel = 0;
            self.top = 0;
            return;
        }
        self.sel = self.sel.min(n - 1);
        if self.sel < self.top {
            self.top = self.sel;
        }
        if self.sel >= self.top + vis {
            self.top = self.sel + 1 - vis;
        }
        self.top = self.top.min(n.saturating_sub(vis));
    }

    /// 머리 오른쪽 칩(`draw_chip` 의 글)이 그려지는 자리 `(x, y, 폭, 높이)` — [`Ui::card`] 의 칩 자리와 같다
    pub fn chip_rect(c: &Canvas<'_>, f: &Font, sc: u32, chip: &str) -> (u32, u32, u32, u32) {
        let ui = Ui::new(f, sc);
        let o = ui.full_rect(c);
        let w = (ui.tw(chip) + 20 * sc).min(o.w / 3);
        let h = ui.lh() + 8 * sc;
        (
            o.x + o.w - w - 14 * sc,
            o.y + ui.head_h().saturating_sub(h) / 2 + sc,
            w,
            h,
        )
    }

    /// 화면 가득한 카드로 그린다 (9.0.23 `ui_full_card` + `ui_cmdbar`). `row(i)` = i 번째 항목, `n` = 항목 수. 그린 사각형 `(x, y, w, h)` = 화면 전체.
    pub fn draw<'r>(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        n: usize,
        row: &dyn Fn(usize) -> FileRow<'r>,
    ) -> (u32, u32, u32, u32) {
        self.draw_chip(c, f, sc, n, row, "")
    }

    /// [`FileView::draw`] 에 머리 오른쪽 칩을 더한 것 (파일 고르기 창의 드라이브 칩). `chip` 이 비면 칩 없음
    pub fn draw_chip<'r>(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        n: usize,
        row: &dyn Fn(usize) -> FileRow<'r>,
        chip: &str,
    ) -> (u32, u32, u32, u32) {
        let ui = Ui::new(f, sc);
        let o = ui.full_rect(c);
        let vis = self.visible(f, o.h, sc);
        self.scroll(n, vis);
        ui.backdrop(c);
        // 도움말 줄 = 명령 줄 칩 + 부제 (키 이름으로 시작하지 않는 문장)
        let mut keys = [("", ""); 12];
        let mut notes = [""; 4];
        let (nk, nn) = crate::ui::split_hints(self.help, &mut keys, &mut notes);
        let b = ui.card(
            c,
            o.x,
            o.y,
            o.w,
            o.h,
            self.title,
            if nn > 0 { notes[0] } else { "" },
            chip,
        );
        let (x, w) = (b.x + 14 * sc, b.w.saturating_sub(28 * sc));
        let mut ly = b.y + 8 * sc;
        for s in self.notes {
            ui.text_fit(c, x, ly, s, col::OK, w);
            ly += ui.lh();
        }
        let rh = ui.lh() + 8 * sc;
        if n == 0 {
            ui.text(c, x + 4 * sc, ly, self.empty, col::MUTED);
        }
        let mut buf = [0u8; 24];
        for i in self.top..n.min(self.top + vis) {
            let r = row(i);
            let on = i == self.sel;
            let setting = r.info.is_some() && !r.dir;
            if on {
                if setting {
                    ui.rrect(c, x, ly, w, rh, 6 * sc, ROWSEL);
                    ui.rrect(c, x, ly + 4 * sc, 4 * sc, rh - 8 * sc, 2 * sc, col::ACC);
                } else {
                    ui.rrect(c, x, ly, w, rh, 6 * sc, ACC2);
                    ui.rrect(c, x, ly + 4 * sc, 3 * sc, rh - 8 * sc, sc, col::ACC);
                }
            }
            let right = match r.info {
                Some(s) => s,
                None if r.dir => "",
                None => kib(r.size, &mut buf),
            };
            let rw = ui.tw(right);
            let mut tx = x + 14 * sc;
            if !setting {
                let isz = ui.lh();
                status::draw_icon(
                    c,
                    tx,
                    ly + (rh - isz) / 2,
                    isz,
                    if r.dir {
                        status::ic::FOLDER
                    } else {
                        status::ic::FILE
                    },
                    col::TEXT,
                    col::ACC,
                    if on { ACC2 } else { col::CARD },
                );
                tx += isz + 10 * sc;
            }
            let (nc, ic) = if setting {
                (
                    if on { WHITE } else { col::TEXT },
                    if on { WHITE } else { col::ACC },
                )
            } else if on {
                (WHITE, WHITE)
            } else if r.dir {
                ([240, 216, 144], col::MUTED)
            } else {
                (col::ACC, col::MUTED)
            };
            let name_w = w.saturating_sub(tx - x + rw + 24 * sc);
            ui.text_fit(c, tx, ui.ty(ly, rh), r.name, nc, name_w);
            if rw > 0 {
                ui.text(c, x + w - rw - 14 * sc, ui.ty(ly, rh), right, ic);
            }
            ly += rh;
        }
        let cy = o.y + o.h - ui.cmdbar_h() - 2 * sc;
        ui.cmdbar(c, o.x + sc, cy, o.w - 2 * sc, &keys[..nk]);
        (0, 0, c.w, c.h)
    }
}

/// 드라이브 풀다운에 한 번에 보이는 줄 수 (9.0.23 `dd_draw_at`)
const DRIVE_ROWS: usize = 10;

/// 파일 고르기 창의 드라이브 풀다운 (9.0.23 8.6.2 `drv_dd_open`): 마지막으로 그린 줄 자리
#[derive(Clone, Copy, Debug, Default)]
pub struct DriveDd {
    x: u32,
    y0: u32,
    w: u32,
    rh: u32,
    top: usize,
    vis: usize,
}

impl DriveDd {
    /// 칩 `(x, y, 폭, 높이)` 바로 밑에 오른쪽 끝을 맞춰 그린다. `sel` = 고른 줄, `cur` = 지금 드라이브
    #[allow(clippy::too_many_arguments)]
    pub fn draw<'n>(
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        chip: (u32, u32, u32, u32),
        n: usize,
        name: &dyn Fn(usize) -> &'n str,
        sel: usize,
        cur: usize,
    ) -> Self {
        if crate::uifont::ready() {
            let (x, y0, w, rh, top, vis) =
                crate::browse_ui::draw_drives(c, chip, n, name, sel, cur, DRIVE_ROWS);
            return Self {
                x,
                y0,
                w,
                rh,
                top,
                vis,
            };
        }
        let ui = Ui::new(f, sc);
        let (cx, cy, cw, ch) = chip;
        let w = cw.max(380 * sc).min(c.w.saturating_sub(8 * sc));
        let x = (cx + cw).saturating_sub(w);
        let (y, rh) = (cy + ch + 2 * sc, ui.lh() + 8 * sc);
        let vis = n.min(DRIVE_ROWS);
        let top = (sel + 1).saturating_sub(vis).min(n.saturating_sub(vis));
        ui.rframe(
            c,
            x,
            y,
            w,
            vis as u32 * rh + 8 * sc,
            6 * sc,
            col::ACC,
            col::HEAD,
        );
        for k in 0..vis {
            let v = top + k;
            let ry = y + 4 * sc + k as u32 * rh;
            if v == sel {
                ui.rrect(
                    c,
                    x + 4 * sc,
                    ry,
                    w.saturating_sub(8 * sc),
                    rh,
                    5 * sc,
                    ACC2,
                );
            }
            let color = if v == sel {
                WHITE
            } else if v == cur {
                col::WARN
            } else {
                col::TEXT
            };
            ui.text_fit(
                c,
                x + 14 * sc,
                ui.ty(ry, rh),
                name(v),
                color,
                w.saturating_sub(28 * sc),
            );
        }
        Self {
            x: x + 4 * sc,
            y0: y + 4 * sc,
            w: w.saturating_sub(8 * sc),
            rh,
            top,
            vis,
        }
    }

    /// 점 아래의 드라이브 번호
    pub fn row_at(&self, x: u32, y: u32) -> Option<usize> {
        if self.rh == 0 || x < self.x || x >= self.x + self.w || y < self.y0 {
            return None;
        }
        let k = ((y - self.y0) / self.rh) as usize;
        (k < self.vis).then_some(self.top + k)
    }
}

/// 도움말·메모 글 색
pub const HELP: u32 = 0x00A0_B0C8;
pub const NOTE: u32 = 0x0080_E0A0;
pub const DIR_TEXT: u32 = 0x00F0_D890;

/// 폭 `max`(점, 배율 1) 안에 들어가는 앞부분
pub fn fit<'s>(f: &Font, s: &'s str, max: u32) -> &'s str {
    let mut w = 0;
    for (i, ch) in s.char_indices() {
        let a = f.glyph_or_q(ch as u32).map_or(0, |g| u32::from(g.adv));
        if w + a > max {
            return &s[..i];
        }
        w += a;
    }
    s
}

/// 바이트 → "123 KiB" (올림)
fn kib(size: u64, buf: &mut [u8; 24]) -> &str {
    let mut v = size.div_ceil(1024);
    let suffix = b" KiB";
    let mut digits = [0u8; 20];
    let mut n = 0;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for k in 0..n {
        buf[k] = digits[n - 1 - k];
    }
    buf[n..n + suffix.len()].copy_from_slice(suffix);
    core::str::from_utf8(&buf[..n + suffix.len()]).unwrap_or("?")
}


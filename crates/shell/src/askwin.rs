// made in Kim.T.W. 수정일 : 2026-12-05
//! 확인·고르기 창 (9.0.23 창 15 `draw_power_ask` + 키 처리) — 두 단추 중 하나를 고르는 작은 창.
//!
//! 쓰임 셋: 끝내기 확인(`A_EXIT`)·PC 다시 시작 확인(`A_REBOOT`) = "예 / 아니오", 하드용 카트리지 고르기(`PQ_HDCART`, 8.7.9) = "NEXTOR2.X / NEXTOR3.X".
//! 키는 PS/2 세트 1 눌림 코드(확장 키는 + 0x80)로 받는다. 9.0.23 과 같이 ←/→·Tab 으로 단추를 옮기고,
//! 확인 창은 Y·Enter(예에 있을 때) = 예, Esc·N·Enter(아니오에 있을 때) = 아니오, 카트리지 고르기는 Enter·Y = 고른 단추, Esc·N = 취소.
//! 마우스: 창이 뜨면 포인터를 "아니오" 위에 놓고, 가리키면 단추를 옮기고 왼쪽 클릭 = 그 단추, 오른쪽 클릭 = 취소.

use crate::browse_ui::pick;
use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::Canvas;
use crate::status::col;
use crate::ui::{ROWSEL, Ui, WHITE};

/// 창이 묻는 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 끝낼까요? (예 / 아니오)
    Exit,
    /// PC 를 다시 시작할까요? (예 / 아니오)
    Reboot,
    /// 슬롯 확장을 바꾼 채 속성 창을 나감: 에뮬레이터를 다시 시작할까요? (예 = 슬롯을 바꾸고 카트리지를 모두 뺌 / 아니오, 9.0.23 `PQ_EXPAND`)
    Expand,
    /// 하드용 카트리지 고르기: X86MSX VHD (NEXTOR2.X) / (NEXTOR3.X)
    HdCart,
    /// MSX-DOS2 만 든 가상 하드 폴더를 무엇으로 부팅할지: IDE (Sunrise) / X86MSX VHD (NEXTOR2.X) (0 = Sunrise, 1 = NEXTOR2.X)
    BootCart,
}

/// 키 하나를 처리한 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// 아직 (단추를 옮겼거나 상관없는 키)
    Pending,
    /// 고름 (단추 번호 — 확인 창은 늘 0 = 예, 카트리지 고르기는 0 = NEXTOR2.X · 1 = NEXTOR3.X)
    Yes(usize),
    /// 취소·아니오
    Cancel,
}

/// 9.0.23 이 쓰는 키 (눌림 코드)
const K_ESC: u8 = 0x01;
const K_TAB: u8 = 0x0F;
const K_Y: u8 = 0x15;
const K_N: u8 = 0x31;
const K_ENTER: u8 = 0x1C;
const K_PAD_ENTER: u8 = 0x9C;
const K_LEFT: u8 = 0xCB;
const K_RIGHT: u8 = 0xCD;

pub struct AskWin {
    pub kind: Kind,
    /// 포인트가 있는 단추 (0·1)
    pub sel: usize,
    /// 마지막으로 그린 두 단추 `(x, y, w, h)` (마우스)
    hit: core::cell::Cell<[(u32, u32, u32, u32); 2]>,
}

impl AskWin {
    /// `hd_ver` = 하드 이미지 안 NEXTOR.SYS 버전 (3 이면 NEXTOR3.X 단추에 포인트, 9.0.23 `hdq_ver`). 확인 창은 무시
    pub fn new(kind: Kind, hd_ver: u8) -> Self {
        Self {
            kind,
            sel: usize::from(kind == Kind::HdCart && hd_ver == 3),
            hit: core::cell::Cell::new([(0, 0, 0, 0); 2]),
        }
    }

    /// 처음 마우스 포인터를 놓을 자리: 확인 창은 "아니오"(잘못 눌러도 안전하게), 카트리지 고르기는 고른 단추. 아직 그리기 전이면 `None`
    pub fn home(&self) -> Option<(i32, i32)> {
        let (x, y, w, h) = self.hit.get()[if matches!(self.kind, Kind::HdCart | Kind::BootCart) {
            self.sel
        } else {
            1
        }];
        (w > 0).then_some(((x + w / 2) as i32, (y + h / 2) as i32))
    }

    /// 마우스: 단추를 가리키면 그리로 옮기고, 왼쪽 클릭 = 그 단추, 오른쪽 클릭 = 취소·아니오
    pub fn mouse(&mut self, x: i32, y: i32, moved: bool, press: u8) -> Answer {
        if press & 2 != 0 {
            return Answer::Cancel;
        }
        let at = self.hit.get().iter().position(|&(bx, by, w, h)| {
            x >= bx as i32 && x < (bx + w) as i32 && y >= by as i32 && y < (by + h) as i32
        });
        let Some(i) = at else { return Answer::Pending };
        if moved || press & 1 != 0 {
            self.sel = i;
        }
        if press & 1 == 0 {
            Answer::Pending
        } else if matches!(self.kind, Kind::HdCart | Kind::BootCart) || i == 0 {
            Answer::Yes(i)
        } else {
            Answer::Cancel
        }
    }

    /// 키 하나 (9.0.23 `fe.c` 의 `dialog == 15` 키 처리)
    pub fn key(&mut self, code: u8) -> Answer {
        if matches!(code, K_LEFT | K_RIGHT | K_TAB) {
            self.sel ^= 1;
            return Answer::Pending;
        }
        if matches!(code, K_ESC | K_N) {
            return Answer::Cancel;
        }
        if matches!(self.kind, Kind::HdCart | Kind::BootCart) {
            // 두 단추 모두 Enter(고른 것 꽂기)
            return if matches!(code, K_ENTER | K_PAD_ENTER | K_Y) {
                Answer::Yes(self.sel)
            } else {
                Answer::Pending
            };
        }
        if code == K_Y || (matches!(code, K_ENTER | K_PAD_ENTER) && self.sel == 0) {
            return Answer::Yes(0);
        }
        if matches!(code, K_ENTER | K_PAD_ENTER) {
            return Answer::Cancel; // 아니오에 포인트를 두고 Enter
        }
        Answer::Pending
    }

    /// (제목, 물음, 덧붙임, 키 안내, 단추 글)
    fn texts(
        &self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        [&'static str; 2],
    ) {
        match self.kind {
            Kind::Exit => (
                tr(S::MbExit),
                tr(S::PqExit),
                tr(S::PqNote),
                tr(S::PqKeys),
                [tr(S::PqYes), tr(S::PqNo)],
            ),
            Kind::Reboot => (
                tr(S::MbRebootPc),
                tr(S::PqReboot),
                tr(S::PqNote),
                tr(S::PqKeys),
                [tr(S::PqYes), tr(S::PqNo)],
            ),
            Kind::Expand => (
                tr(S::PqExpTitle),
                tr(S::PqExpAsk),
                tr(S::PqExpNote),
                tr(S::PqKeys),
                [tr(S::PqYes), tr(S::PqNo)],
            ),
            Kind::HdCart => (
                tr(S::PqHdTitle),
                tr(S::PqHdAsk),
                tr(S::PqHdNote),
                tr(S::PqHdKeys),
                ["X86MSX VHD (NEXTOR2.X)", "X86MSX VHD (NEXTOR3.X)"],
            ),
            Kind::BootCart => (
                pick(
                    "부팅 카트리지 고르기",
                    "Choose the boot cartridge",
                    "起動カートリッジの選択",
                ),
                pick(
                    "이 하드는 무엇으로 부팅할까요?",
                    "Boot this hard disk with which cartridge?",
                    "このハードは何で起動しますか？",
                ),
                pick(
                    "MSX-DOS 폴더입니다. Sunrise 는 FAT12·32MB, 폴더 2개까지",
                    "An MSX-DOS folder. Sunrise: FAT12, 32 MB, up to two folders",
                    "MSX-DOS のフォルダです。Sunrise は FAT12・32MB、フォルダ2つまで",
                ),
                pick(
                    "←/→ 고르기   Enter 꽂기   Esc 취소",
                    "Left/Right choose   Enter insert   Esc cancel",
                    "←/→ 選択   Enter 挿す   Esc 取消",
                ),
                ["IDE (Sunrise) - MSX-DOS", "X86MSX VHD (NEXTOR2.X)"],
            ),
        }
    }

    /// 화면 가운데에 그린다(배율 `sc`). 9.0.23 `draw_dialog` 모양: 카드(머리 띠에 제목) 안에 물음·덧붙임·두 단추, 아래 키 칩 줄. 그린 사각형 `(x, y, w, h)` (그림자 포함)
    pub fn draw(&self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let (title, ask, note, keys, labels) = self.texts();
        if crate::uifont::ready() {
            // 새 모양 (시안 `Confirm`): 큰 글이 물음, 아래가 덧붙임
            let (icon, buttons) = match self.kind {
                Kind::Exit => (0, [("Y", labels[0]), ("Esc", labels[1])]),
                Kind::Reboot => (1, [("Y", labels[0]), ("Esc", labels[1])]),
                Kind::Expand => (2, [("Y", labels[0]), ("Esc", labels[1])]),
                Kind::HdCart | Kind::BootCart => (
                    2,
                    [
                        (if self.sel == 0 { "Enter" } else { "←/→" }, labels[0]),
                        (if self.sel == 1 { "Enter" } else { "←/→" }, labels[1]),
                    ],
                ),
            };
            self.hit.set(crate::browse_ui::draw_ask(
                c, icon, ask, note, buttons, self.sel, keys,
            ));
            return (0, 0, c.w, c.h);
        }
        let ui = Ui::new(f, sc);
        let (lh, s) = (ui.lh(), sc);
        let btn_w = labels.iter().map(|l| ui.tw(l)).max().unwrap_or(0) + 40 * s;
        let body = [
            ui.tw(ask),
            ui.tw(note),
            2 * btn_w + 24 * s,
            ui.tw(title) + 60 * s,
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let w = (body + 60 * s).max(420 * s).min(c.w);
        let h = (ui.head_h()
            + 3 * s
            + 16 * s
            + lh
            + 8 * s
            + lh
            + 22 * s
            + lh
            + 16 * s
            + 16 * s
            + ui.cmdbar_h()
            + 4 * s)
            .min(c.h);
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let b = ui.card(c, x, y, w, h, title, "", "");
        let inner = b.w.saturating_sub(40 * s);
        let mut ly = b.y + 16 * s;
        ui.text_fit(c, b.x + 20 * s, ly, ask, col::TEXT, inner);
        ly += lh + 8 * s;
        ui.text_fit(c, b.x + 20 * s, ly, note, col::MUTED, inner);
        ly += lh + 22 * s;
        let gap = 24 * s;
        let bx = b.x + (b.w.saturating_sub(2 * btn_w + gap)) / 2;
        for (i, lab) in labels.iter().enumerate() {
            let bxi = bx + i as u32 * (btn_w + gap);
            let on = i == self.sel;
            let bh = lh + 16 * s;
            let mut hit = self.hit.get();
            hit[i] = (bxi, ly, btn_w, bh);
            self.hit.set(hit);
            if on {
                ui.rframe(c, bxi, ly, btn_w, bh, 10 * s, col::ACC, ROWSEL);
            } else {
                ui.rframe(c, bxi, ly, btn_w, bh, 10 * s, col::LINE, col::HEAD);
            }
            let tw = ui.tw(lab).min(btn_w.saturating_sub(16 * s));
            ui.text_fit(
                c,
                bxi + (btn_w - tw) / 2,
                ui.ty(ly, bh),
                lab,
                if on { WHITE } else { col::TEXT },
                btn_w.saturating_sub(16 * s),
            );
        }
        let cy = y + h - ui.cmdbar_h() - 2 * s;
        let mut hk = [("", ""); 8];
        let mut notes = [""; 2];
        let (nk, _) = crate::ui::split_hints(&[keys], &mut hk, &mut notes);
        ui.cmdbar(c, b.x, cy, b.w, &hk[..nk]);
        (x, y, w + 4 * s, h + 6 * s)
    }
}


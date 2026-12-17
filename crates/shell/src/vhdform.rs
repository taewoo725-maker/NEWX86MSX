// made in Kim.T.W. 수정일 : 2026-12-07
//! 가상 하드 폴더 창 둘 (9.0.23 `fe_vhd.inc`).
//!
//! - [`Ask`] + [`Form`] = USB 고르기 창(가상 하드 모드)에서 Ins 로 여는 "하드 폴더로 만들까요?" 묻기와 **새로 만들기·설정 창**(`vb_ask`·`vb_form`):
//!   이름(새로 만들 때)·용량(MB)·형식(자동·DOS1·FAT12·FAT16)을 고르고 저장하면 폴더(새로 만들 때)와 설정 파일 `X86MSX.VHD` 를 쓰고 그 드라이브에 연결한다.
//! - [`Notice`] = **용량 부족 안내 창**(창 22, `draw_vhd_notice`·`vn_key`): 폴더가 설정 용량보다 커서 연결이 안 되면 필요·설정·모자란 용량을 막대와 숫자로 보이고
//!   권장 용량으로 올려 연결 / 설정 열기 / 닫기를 고르게 한다.
//!
//! 키는 PS/2 세트 1 눌림 코드(확장 키는 + 0x80, `crate::toolwin` 과 같음). 고르기 창(`usbmenu::pick`)은 HID 로 받으므로 [`hid_to_set1`] 로 바꿔 넘긴다.
//! 9.0.23 과 다른 곳: 형식 풀다운 대신 형식 칸에서 ←/→·Enter 로 돌림, 마우스 단추 없음(키만), 둥근 모서리 없는 이 판의 창 틀.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::menu::{self, Listing};
use crate::overlay::{BACK, BORDER, Canvas, HELP, NOTE, SEL_BG, SEL_TEXT, TEXT, TITLE_BG, fit};
use crate::toolwin::{
    HostRes, K_BACK, K_DOWN, K_ENTER, K_ESC, K_LEFT, K_RIGHT, K_TAB, K_UP, ToolHost, Txt, nav,
    scan_char,
};
use msx_core::vfat::{VF_AUTO, VF_DOS1, VF_FAT12, VF_FAT16, vf_max_mb, vf_min_mb};
use msx_core::vhd::{SIZES, suggest_mb};

/// 키패드 Enter (9.0.23 에서 마우스로 누른 [저장] 도 이 코드)
pub const K_PAD_ENTER: u8 = 0x9C;
const K_N: u8 = 0x31;
const K_Y: u8 = 0x15;
const K_S: u8 = 0x1F;

/// 경고(노랑)·오류(빨강)·좋음(초록) 글 색
const WARN: u32 = 0x00E0_C050;
const BAD: u32 = 0x00E0_6060;
const OK: u32 = NOTE;
const MUTED: u32 = HELP;
const FIELD: u32 = 0x0018_2030;

/// USB HID 사용 번호 → PS/2 세트 1 눌림 코드 (이 창이 받는 키만: 글자·숫자·기호·화살표·Enter·Esc·Backspace·Tab·Space·Ins·Del). 모르면 0
pub fn hid_to_set1(h: u8) -> u8 {
    const LET: [u8; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    match h {
        0x04..=0x1D => LET[usize::from(h - 0x04)],
        0x1E..=0x26 => 0x02 + (h - 0x1E),
        0x27 => 0x0B,
        0x28 => K_ENTER,
        0x29 => K_ESC,
        0x2A => K_BACK,
        0x2B => K_TAB,
        0x2C => 0x39,
        0x2D => 0x0C,
        0x2E => 0x0D,
        0x2F => 0x1A,
        0x30 => 0x1B,
        0x31 => 0x2B,
        0x33 => 0x27,
        0x34 => 0x28,
        0x35 => 0x29,
        0x36 => 0x33,
        0x37 => 0x34,
        0x38 => 0x35,
        0x49 => 0xD2,
        0x4C => 0xD3,
        0x4F => K_RIGHT,
        0x50 => K_LEFT,
        0x51 => K_DOWN,
        0x52 => K_UP,
        0x58 => K_PAD_ENTER,
        _ => 0,
    }
}

/// 폴더에 맞는 형식 (`VF_AUTO` 일 때, 9.0.23 `vf_auto_kind`): MSXDOS.SYS 만 있으면 DOS1, DOS1·DOS2(MSXDOS2.SYS·NEXTOR.SYS) 가 같이 있고 작으면 FAT12, 그 밖 FAT16 (너무 작으면 FAT12)
pub fn auto_kind(dos1: bool, dos2: bool, mb: u32) -> i32 {
    if dos1 && !dos2 {
        VF_DOS1
    } else if (dos1 && mb <= vf_max_mb(VF_DOS1)) || mb < vf_min_mb(VF_FAT16) {
        VF_FAT12
    } else {
        VF_FAT16
    }
}

/// 용량 목록(`SIZES`)에서 `mb` 보다 큰 가장 작은 값(없으면 맨 끝) — 9.0.23 `while (k < VW_NS-1 && vw_sizes[k] <= x) k++`
fn size_above(mb: u32) -> u32 {
    let mut k = 0;
    while k < SIZES.len() - 1 && u32::from(SIZES[k]) <= mb {
        k += 1;
    }
    u32::from(SIZES[k])
}

/// 용량 목록에서 `mb` 보다 작은 가장 큰 값(없으면 맨 앞)
fn size_below(mb: u32) -> u32 {
    let mut k = SIZES.len() - 1;
    while k > 0 && u32::from(SIZES[k]) >= mb {
        k -= 1;
    }
    u32::from(SIZES[k])
}

// ---------------------------------------------------------------------------------------------------------------------
// 묻기

/// 묻기 창에서 고른 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskEv {
    Stay,
    /// 이 폴더로 (설정 창을 폴더 안 파일 크기보다 큰 용량으로 열기)
    This,
    /// 새 가상 하드
    New,
    Cancel,
}

/// "하드 폴더로 만들까요?" (9.0.23 `vb_ask`): [이 폴더로] [신규] [취소]
pub struct Ask {
    /// 포인트가 있는 단추 (0 이 폴더로 · 1 신규 · 2 취소)
    pub btn: u8,
}

impl Ask {
    pub fn new() -> Self {
        Self { btn: 0 }
    }

    /// 9.0.23 `vb_key_i` 의 `vb_ask` 처리: →/← 로 단추 옮김, Enter = 포인트 단추(Esc·N 과 같게), N = 신규, Esc·Backspace = 취소
    pub fn key(&mut self, code: u8) -> AskEv {
        let code = nav(code);
        match code {
            K_RIGHT => {
                self.btn = (self.btn + 1).min(2);
                AskEv::Stay
            }
            K_LEFT => {
                self.btn = self.btn.saturating_sub(1);
                AskEv::Stay
            }
            K_ENTER => match self.btn {
                1 => AskEv::New,
                2 => AskEv::Cancel,
                _ => AskEv::This,
            },
            K_PAD_ENTER => AskEv::This,
            K_N => AskEv::New,
            K_ESC | K_BACK => AskEv::Cancel,
            _ => AskEv::Stay,
        }
    }

    /// 새 모양 (시안 `Confirm` 카드): 동그란 아이콘 + 물음, 폴더 이름, 단추 셋, 카드 아래 키 안내
    fn draw_new(&self, c: &mut Canvas<'_>, folder: &str) {
        use crate::browse_ui::{ACC, DARK, ICON_FOLDER, LINE, MUTED, Scale, TEXT as FG, rect};
        use crate::status::rrect;
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let labels = [tr(S::VbBtnThis), tr(S::VbBtnNew), tr(S::VbCancel)];
        let bws = labels.map(|l| uifont::width(Face::Bold, l, p(14)) + p(36));
        let ask = tr(S::VbMakeAsk);
        let w = p(480)
            .max(bws.iter().sum::<u32>() + p(19 * 2 + 20))
            .max(uifont::width(Face::Bold, ask, p(17)) + p(23 * 2 + 62))
            .min(c.w);
        let (body, foot) = (p(22 + 46 + 14 + 24 + 18), p(14 + 38 + 14));
        let h = body + foot + 3 * t;
        let (x, y) = crate::ui_edit::card(c, k, w, h, LINE);
        let (cx, cy, d) = (x + p(23), y + p(23), p(46));
        crate::ui_edit::badge(c, k, cx, cy, d, ACC, &ICON_FOLDER);
        uifont::draw(
            c,
            Face::Bold,
            cx + d + p(14),
            cy,
            d,
            ask,
            p(17),
            FG,
            w.saturating_sub(d + p(60)),
        );
        uifont::draw(
            c,
            Face::Regular,
            x + p(23),
            cy + d + p(14),
            p(24),
            folder,
            p(14),
            ACC,
            w.saturating_sub(p(46)),
        );
        let by = y + t + body;
        rect(c, x + t, by, w - 2 * t, t, LINE);
        rrect(c, x + t, by + t, w - 2 * t, foot, p(13), DARK);
        rect(c, x + t, by + t, w - 2 * t, p(14), DARK);
        let mut bx = x + p(19);
        for (i, l) in labels.iter().enumerate() {
            plain_button(
                c,
                k,
                bx,
                by + t + p(14),
                bws[i],
                l,
                i == usize::from(self.btn),
                true,
            );
            bx += bws[i] + p(10);
        }
        let hint = tr(S::VbAskKeys);
        let hw = uifont::width(Face::Regular, hint, p(12));
        uifont::draw(
            c,
            Face::Regular,
            c.w.saturating_sub(hw) / 2,
            y + h + p(18),
            p(20),
            hint,
            p(12),
            MUTED,
            c.w,
        );
    }

    /// 화면 가운데에 그린다. `folder` = 고른 폴더 이름
    pub fn draw(
        &self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        folder: &str,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c, folder);
            return (0, 0, c.w, c.h);
        }
        let lh = f.height;
        let labels = [tr(S::VbBtnThis), tr(S::VbBtnNew), tr(S::VbCancel)];
        let btn_w: u32 = labels.iter().map(|l| f.text_width(l) + 24).sum::<u32>() + 12 * 2;
        let body = [
            f.text_width(tr(S::VbMakeAsk)),
            f.text_width(folder),
            btn_w,
            f.text_width(tr(S::VbAskKeys)),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        let w = ((body + 40) * sc).min(c.w);
        let h = ((lh + 4) + 12 + lh + 8 + lh + 14 + (lh + 12) + 14 + lh + 10)
            .saturating_mul(sc)
            .min(c.h);
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let lim = (w / sc).saturating_sub(24);
        frame(c, x, y, w, h, sc);
        c.fill_rect(x + sc, y + sc, w - 2 * sc, (lh + 4) * sc, TITLE_BG);
        c.text_s(
            f,
            x + 12 * sc,
            y + 3 * sc,
            fit(f, tr(S::VbMakeAsk), lim),
            TEXT,
            None,
            sc,
        );
        let mut ly = y + (lh + 4 + 12) * sc;
        c.text_s(f, x + 12 * sc, ly, fit(f, folder, lim), WARN, None, sc);
        ly += (lh + 8 + 14) * sc;
        let mut bx = x + 12 * sc;
        for (i, l) in labels.iter().enumerate() {
            let bw = (f.text_width(l) + 24) * sc;
            let on = i == usize::from(self.btn);
            c.fill_rect(
                bx,
                ly,
                bw,
                (lh + 12) * sc,
                if on { SEL_BG } else { TITLE_BG },
            );
            c.frame(bx, ly, bw, (lh + 12) * sc, BORDER);
            c.text_s(
                f,
                bx + 12 * sc,
                ly + 6 * sc,
                l,
                if on { SEL_TEXT } else { TEXT },
                None,
                sc,
            );
            bx += bw + 12 * sc;
        }
        ly += (lh + 12 + 14) * sc;
        c.text_s(
            f,
            x + 12 * sc,
            ly,
            fit(f, tr(S::VbAskKeys), lim),
            HELP,
            None,
            sc,
        );
        (x, y, w, h)
    }
}

impl Default for Ask {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 새로 만들기·설정 창

/// 설정 창이 키 하나를 처리한 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormEv {
    Stay,
    Cancel,
    Save,
}

/// 저장할 값 (9.0.23 `vb_save` 의 용량 올리기까지 마친 것)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveVals {
    pub mb: u32,
    pub kind: i32,
    /// 폴더가 커서 올렸으면 원래 용량 (0 = 안 올림)
    pub raise_from: u32,
}

/// 새 가상 하드 / 가상 하드 설정 창 (9.0.23 `vb_form`)
pub struct Form {
    /// 새로 만들기 (이름 칸이 있고 저장하면 폴더를 만듦)
    pub is_new: bool,
    /// 쓰던 가상 하드 폴더 — 용량·형식은 못 고름 (보이기만, 9.0.23 `vb_lock`)
    pub lock: bool,
    /// 포인트가 있는 칸 (0 이름 · 1 용량 · 2 형식 · 3 [저장] · 4 [취소])
    pub field: u8,
    name: [u8; 40],
    name_n: usize,
    pub mb: u32,
    pub kind: i32,
    /// 폴더 안 파일 크기 합 (MB, 올림, -1 = 모름 — 새로 만들 땐 0)
    pub fold_mb: i32,
    dos1: bool,
    dos2: bool,
    /// 연결할 가상 하드 (0~5 = C~H)
    pub drive: u8,
    /// 새로 만들 땐 지금 폴더, 아니면 고른 폴더의 이름 (제목 밑 글)
    pub base: Txt<96>,
    /// 저장하지 못한 이유 (그 글, 이름·폴더)
    pub err: Option<(S, Txt<48>)>,
}

impl Form {
    #[allow(clippy::too_many_arguments)]
    /// `is_new` = 새로 만들기. `fold_mb` = 폴더 안 파일 크기 합 (-1 모름), `dos1`·`dos2` = 폴더 루트에 MSXDOS.SYS / MSXDOS2.SYS·NEXTOR.SYS 가 있는가
    pub fn new(
        is_new: bool,
        base: &str,
        mb: u32,
        kind: i32,
        fold_mb: i32,
        dos1: bool,
        dos2: bool,
        drive: u8,
    ) -> Self {
        let mut f = Self {
            is_new,
            lock: false,
            field: if is_new { 0 } else { 1 },
            name: [0; 40],
            name_n: 0,
            mb,
            kind: kind.clamp(VF_AUTO, VF_FAT16),
            fold_mb: if is_new { 0 } else { fold_mb },
            dos1,
            dos2,
            drive,
            base: Txt::from(base),
            err: None,
        };
        if is_new {
            f.set_name("NEWHARD");
        }
        f.clamp();
        f
    }

    /// 쓰던 폴더로 열기: 용량·형식은 못 고름, [저장] 에 포인트 (9.0.23 `vb_lock = 1; vb_field = 3`)
    pub fn locked(mut self) -> Self {
        self.lock = true;
        self.field = 3;
        self
    }

    fn set_name(&mut self, s: &str) {
        let b = s.as_bytes();
        let n = b.len().min(self.name.len());
        self.name[..n].copy_from_slice(&b[..n]);
        self.name_n = n;
    }

    /// 새로 만들 폴더 이름
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_n]).unwrap_or("")
    }

    /// 지금 쓰일 형식 (자동이면 폴더에 맞춰: 새로 만들 땐 FAT16)
    pub fn kind_eff(&self) -> i32 {
        if self.kind != VF_AUTO {
            self.kind
        } else if self.is_new {
            VF_FAT16
        } else {
            auto_kind(self.dos1, self.dos2, self.mb)
        }
    }

    /// 용량을 형식의 범위 안으로 (9.0.23 `vb_clamp`)
    pub fn clamp(&mut self) {
        let k = self.kind_eff();
        self.mb = self.mb.min(vf_max_mb(k)).max(vf_min_mb(k));
    }

    fn min_field(&self) -> u8 {
        if self.is_new {
            0
        } else if self.lock {
            3
        } else {
            1
        }
    }

    /// 키 하나 (9.0.23 `vb_key_i` 의 `vb_form` 처리). `shift` = Shift 가 눌렸다 (글자·1 MB 씩)
    pub fn key(&mut self, code: u8, shift: bool) -> FormEv {
        let code = nav(code);
        self.err = None;
        match code {
            K_ESC => return FormEv::Cancel,
            K_ENTER => {
                // Enter = 다음 칸으로 (이름 → 용량 → 형식 → [저장]), [저장] 에서 Enter = 저장, [취소] 에서 Enter = 취소. 형식은 ←/→ 로 돌린다
                if self.field < 3 {
                    self.field += 1;
                    return FormEv::Stay;
                }
                return if self.field == 4 {
                    FormEv::Cancel
                } else {
                    FormEv::Save
                };
            }
            K_PAD_ENTER => return FormEv::Save,
            K_UP => {
                if self.field == 4 {
                    self.field = 3;
                } else if self.field > self.min_field() {
                    self.field -= 1;
                }
            }
            K_DOWN => {
                if self.field < 3 {
                    self.field += 1;
                }
            }
            K_TAB => {
                self.field = if self.field >= 4 {
                    self.min_field()
                } else {
                    self.field + 1
                }
            }
            K_LEFT | K_RIGHT => {
                let d: i64 = if code == K_RIGHT { 1 } else { -1 };
                if self.field >= 3 {
                    self.field = if d > 0 { 4 } else { 3 };
                } else if self.field == 2 {
                    if !self.lock {
                        self.kind = (self.kind + d as i32 + 4) & 3;
                        self.clamp();
                    }
                } else if self.field == 1 && !self.lock {
                    self.mb = if shift {
                        (i64::from(self.mb) + d).max(0) as u32
                    } else if d > 0 {
                        size_above(self.mb)
                    } else {
                        size_below(self.mb)
                    };
                    self.clamp();
                }
            }
            K_BACK => {
                if self.field == 0 {
                    self.name_n = self.name_n.saturating_sub(1);
                }
            }
            _ => {
                if self.field == 0
                    && let Some(c) = scan_char(code, shift)
                    && c != b' '
                    && !b"\\/:*?\"<>|.".contains(&c)
                    && self.name_n < self.name.len()
                {
                    self.name[self.name_n] = c;
                    self.name_n += 1;
                }
            }
        }
        FormEv::Stay
    }

    /// 이 폴더로 열 때 용량을 폴더 안 파일보다 크게 (9.0.23 `vb_key_i`: 목록에서 파일 크기보다 큰 첫 값)
    pub fn above_folder(&mut self) {
        if self.fold_mb >= 0 && self.mb <= self.fold_mb as u32 {
            self.mb = size_above(self.fold_mb as u32);
            self.clamp();
        }
    }

    /// 저장할 값 (9.0.23 `vb_save`): 용량을 형식의 범위에 맞추고, 쓰던 게 아닌 기존 폴더가 용량보다 크거나 거의 같으면(클러스터 낭비 8% 여유) 권장 용량으로 올림
    pub fn final_vals(&mut self) -> SaveVals {
        self.clamp();
        let mut raise_from = 0;
        if !self.is_new && !self.lock && self.fold_mb > 0 {
            let fm = self.fold_mb as u32;
            if self.mb * 100 < fm * 108 + 100 {
                let suggested = suggest_mb(fm);
                if suggested > self.mb {
                    raise_from = self.mb;
                    self.mb = suggested;
                    self.clamp();
                    if self.mb == raise_from {
                        raise_from = 0;
                    }
                }
            }
        }
        SaveVals {
            mb: self.mb,
            kind: self.kind,
            raise_from,
        }
    }

    /// 높이 계산(배율 1 점): 제목 + 이름? + 용량 + 막대? + 빠른 단추 + 형식 + 안내 + 오류 + 단추 + 키 안내
    fn height(&self, lh: u32) -> u32 {
        let gauge = !self.is_new && self.fold_mb >= 0;
        (lh + 4)
            + 8
            + if self.is_new { lh + 2 + lh + 8 + 6 } else { 0 }
            + (lh + 2)
            + (lh * 2 + 10)
            + 6
            + if gauge { 8 + 4 + lh + 6 } else { 0 }
            + (lh + 10)
            + 8
            + (lh + 2)
            + (lh + 10)
            + 4
            + lh
            + 8
            + lh * 2
            + 8
            + lh
            + 6
            + (lh + 12)
            + 8
            + lh
            + 10
    }

    /// 새 모양: 시안의 창 틀 + 이름·용량·형식 칸, [저장] [취소]
    fn draw_new(&self, c: &mut Canvas<'_>) {
        use crate::browse_ui::{
            ACC, BADTXT, CHIP, CHIPLINE, DARK, FAINT, LINE, MUTED, OK, ON_ACC, Scale, TEXT as FG,
            WARNTXT, boxed,
        };
        use crate::status::rrect;
        use crate::ui_edit::{RED, frame_keys, para, status_line};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let wu = 640;
        let (lw, lh) = (p(wu - 48).max(1), p(18).max(1));
        let units = |px: u32| (u64::from(px) * 800 / u64::from(p(800).max(1))) as u32;
        let note_h = units(
            (para(None, 0, 0, lh, tr(S::VbNote1), p(12), lw, MUTED)
                + para(None, 0, 0, lh, tr(S::VbNote2), p(12), lw, MUTED))
                * lh,
        );
        let gauge = !self.is_new && self.fold_mb >= 0;
        let body = 16
            + if self.is_new { 66 } else { 0 }
            + 88
            + if gauge { 40 } else { 0 }
            + 42
            + 92
            + note_h
            + 8
            + 36
            + 38
            + 16;
        let mut title = Txt::<{ io_svc::PATH_MAX }>::new();
        title
            .push("[")
            .push(drive_label(self.drive).as_str())
            .push("] ")
            .push(tr(if self.is_new { S::VbTNew } else { S::VbTSet }));
        let fr = frame_keys(
            c,
            k,
            wu,
            2 + 65 + body + 42,
            title.as_str(),
            self.base.as_str(),
            "",
            tr(S::VbFormKeys),
        );
        let (x, w) = (fr.x + p(24), fr.w.saturating_sub(p(48)));
        let mut y = fr.body_y + p(16);
        let label = |c: &mut Canvas<'_>, y: u32, s: &str, on: bool| {
            uifont::draw(
                c,
                Face::Semi,
                x,
                y,
                p(18),
                s,
                p(12),
                if on { ACC } else { MUTED },
                w,
            );
        };
        if self.is_new {
            let on = self.field == 0;
            label(c, y, tr(S::VbName), on);
            boxed(
                c,
                x,
                y + p(22),
                w,
                p(36),
                p(9),
                t,
                if on { ACC } else { LINE },
                DARK,
            );
            let tw = uifont::draw(
                c,
                Face::Regular,
                x + p(14),
                y + p(22),
                p(36),
                self.name(),
                p(14),
                FG,
                w.saturating_sub(p(30)),
            );
            if on {
                c.fill_rect(
                    x + p(15) + tw,
                    y + p(31),
                    p(2).max(1),
                    p(18),
                    crate::ui::rgb(ACC),
                );
            }
            y += p(66);
        }
        // 용량: 큰 숫자 칸
        {
            let on = self.field == 1;
            label(c, y, tr(S::VbSize), on);
            let (by, bh) = (y + p(22), p(58));
            boxed(c, x, by, w, bh, p(12), t, if on { ACC } else { LINE }, DARK);
            let mut n = Txt::<16>::new();
            n.num(u64::from(self.mb));
            let nw = uifont::width(Face::MonoBold, n.as_str(), p(26));
            let mw = uifont::width(Face::Regular, " MB", p(13));
            let tx = x + w.saturating_sub(nw + mw) / 2;
            uifont::draw(
                c,
                Face::MonoBold,
                tx,
                by,
                bh,
                n.as_str(),
                p(26),
                if self.lock { MUTED } else { FG },
                nw,
            );
            uifont::draw(
                c,
                Face::Regular,
                tx + nw,
                by + p(4),
                bh,
                " MB",
                p(13),
                MUTED,
                mw,
            );
            if on && !self.lock {
                uifont::draw(c, Face::Bold, x + p(16), by, bh, "‹", p(22), ACC, p(20));
                uifont::draw(c, Face::Bold, x + w - p(24), by, bh, "›", p(22), ACC, p(20));
            }
            y += p(88);
        }
        if gauge {
            let used = self.fold_mb as u32;
            let size = self.mb;
            let over = used >= size;
            let tight = used * 100 >= size * 92;
            let (fill, text) = if over {
                (RED, BADTXT)
            } else if tight {
                (ACC, WARNTXT)
            } else {
                (OK, OK)
            };
            rrect(c, x, y, w, p(10), p(5), DARK);
            let fw = if size == 0 {
                0
            } else {
                (u64::from(w) * u64::from(used.min(size)) / u64::from(size)) as u32
            };
            if fw > 0 {
                rrect(c, x, y, fw.max(p(10)), p(10), p(5), fill);
            }
            let mut l1 = Txt::<64>::new();
            l1.push(tr(S::VbUsed)).num(u64::from(used)).push(" MB");
            uifont::draw(
                c,
                Face::Regular,
                x,
                y + p(14),
                p(18),
                l1.as_str(),
                p(12),
                MUTED,
                w / 2,
            );
            let mut l2 = Txt::<96>::new();
            if over {
                l2.push(tr(if self.lock {
                    S::VbOverLock
                } else {
                    S::VbOverRaise
                }));
            } else {
                l2.push(tr(S::VbFree))
                    .num(u64::from(size - used))
                    .push(" MB");
            }
            let tw = uifont::width(Face::Regular, l2.as_str(), p(12)).min(w * 2 / 3);
            uifont::draw(
                c,
                Face::Regular,
                x + w - tw,
                y + p(14),
                p(18),
                l2.as_str(),
                p(12),
                text,
                tw,
            );
            y += p(40);
        }
        // 빠른 용량 (표시만)
        {
            const QUICK: [u32; 7] = [8, 32, 64, 128, 512, 1024, 4095];
            let e = self.kind_eff();
            let gap = p(6);
            let cw = w.saturating_sub(6 * gap) / 7;
            for (q, &v) in QUICK.iter().enumerate() {
                let cx = x + q as u32 * (cw + gap);
                let ok = !self.lock && v >= vf_min_mb(e) && v <= vf_max_mb(e);
                let sel = self.mb == v;
                if sel {
                    rrect(c, cx, y, cw, p(30), p(8), ACC);
                } else {
                    boxed(
                        c,
                        cx,
                        y,
                        cw,
                        p(30),
                        p(8),
                        t,
                        if ok { CHIPLINE } else { LINE },
                        if ok { CHIP } else { DARK },
                    );
                }
                let mut n = Txt::<8>::new();
                n.num(u64::from(v));
                let tw = uifont::width(Face::Mono, n.as_str(), p(12));
                uifont::draw(
                    c,
                    Face::Mono,
                    cx + cw.saturating_sub(tw) / 2,
                    y,
                    p(30),
                    n.as_str(),
                    p(12),
                    if sel {
                        ON_ACC
                    } else if ok {
                        FG
                    } else {
                        FAINT
                    },
                    cw,
                );
            }
            y += p(42);
        }
        // 형식
        {
            let on = self.field == 2;
            label(c, y, tr(S::VbFmt), on);
            let (by, bh) = (y + p(22), p(36));
            boxed(c, x, by, w, bh, p(9), t, if on { ACC } else { LINE }, DARK);
            let names = [tr(S::VbAutoShort), "DOS1", "FAT12", "FAT16"];
            let sw = w.saturating_sub(p(8)) / 4;
            for (q, nm) in names.iter().enumerate() {
                let qx = x + p(4) + q as u32 * sw;
                let sel = self.kind == q as i32;
                if sel {
                    rrect(c, qx, by + p(4), sw, bh - p(8), p(6), ACC);
                }
                let face = if sel { Face::Bold } else { Face::Regular };
                let tw = uifont::width(face, nm, p(13)).min(sw);
                uifont::draw(
                    c,
                    face,
                    qx + (sw - tw) / 2,
                    by,
                    bh,
                    nm,
                    p(13),
                    if sel {
                        ON_ACC
                    } else if self.lock {
                        FAINT
                    } else {
                        FG
                    },
                    sw,
                );
            }
            let e = self.kind_eff();
            let mut ef = Txt::<96>::new();
            ef.push(tr(S::VbEff)).push(if e == VF_DOS1 {
                "FAT12 DOS1"
            } else if e == VF_FAT12 {
                "FAT12"
            } else {
                "FAT16"
            });
            ef.push("  |  ")
                .num(u64::from(vf_min_mb(e)))
                .push(" ~ ")
                .num(u64::from(vf_max_mb(e)))
                .push(" MB");
            uifont::draw(
                c,
                Face::Regular,
                x,
                y + p(62),
                p(20),
                ef.as_str(),
                p(12),
                MUTED,
                w,
            );
            y += p(92);
        }
        y += para(Some(c), x, y, lh, tr(S::VbNote1), p(12), lw, MUTED) * lh;
        y += para(Some(c), x, y, lh, tr(S::VbNote2), p(12), lw, MUTED) * lh + p(8);
        if let Some((s, arg)) = &self.err {
            let mut e = Txt::<{ io_svc::PATH_MAX }>::new();
            e.push(tr(*s)).push(" ").push(arg.as_str());
            status_line(c, k, x, y, w, e.as_str(), BADTXT);
        }
        y += p(36);
        let labels = [tr(S::VbSave), tr(S::VbCancel)];
        let bws = labels.map(|l| uifont::width(Face::Bold, l, p(14)) + p(44));
        let mut bx = (x + w).saturating_sub(bws[0] + bws[1] + p(10));
        for i in 0..2 {
            plain_button(
                c,
                k,
                bx,
                y,
                bws[i],
                labels[i],
                usize::from(self.field) == 3 + i,
                true,
            );
            bx += bws[i] + p(10);
        }
    }

    /// 화면 가운데에 그린다. 그린 사각형 `(x, y, w, h)`
    pub fn draw(&self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        let lh = f.height;
        let w = (600 * sc).min(c.w);
        let h = self.height(lh).saturating_mul(sc).min(c.h);
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let ix = x + 16 * sc;
        let iw = w.saturating_sub(32 * sc);
        let lim = iw / sc;
        frame(c, x, y, w, h, sc);
        // 제목: [드라이브] 제목 — 폴더
        c.fill_rect(x + sc, y + sc, w - 2 * sc, (lh + 4) * sc, TITLE_BG);
        let mut t = Txt::<{ io_svc::PATH_MAX }>::new();
        t.push("[")
            .push(drive_label(self.drive).as_str())
            .push("] ")
            .push(tr(if self.is_new { S::VbTNew } else { S::VbTSet }))
            .push("  ")
            .push(self.base.as_str());
        c.text_s(
            f,
            x + 12 * sc,
            y + 3 * sc,
            fit(f, t.as_str(), lim + 8),
            TEXT,
            None,
            sc,
        );
        let mut ly = y + (lh + 4 + 8) * sc;

        // 이름 (새로 만들 때만)
        if self.is_new {
            let on = self.field == 0;
            c.text_s(
                f,
                ix,
                ly,
                tr(S::VbName),
                if on { SEL_BG } else { MUTED },
                None,
                sc,
            );
            ly += (lh + 2) * sc;
            field_box(c, ix, ly, iw, (lh + 8) * sc, on, sc);
            let mut n = Txt::<48>::new();
            n.push(self.name()).push(if on { "_" } else { "" });
            c.text_s(
                f,
                ix + 8 * sc,
                ly + 4 * sc,
                fit(f, n.as_str(), lim.saturating_sub(16)),
                TEXT,
                None,
                sc,
            );
            ly += (lh + 8 + 6) * sc;
        }

        // 용량: 큰 숫자 칸 (←/→ 로 바꿈)
        {
            let on = self.field == 1;
            c.text_s(
                f,
                ix,
                ly,
                tr(S::VbSize),
                if on { SEL_BG } else { MUTED },
                None,
                sc,
            );
            ly += (lh + 2) * sc;
            let bh = (lh * 2 + 10) * sc;
            field_box(c, ix, ly, iw, bh, on, sc);
            let mut n = Txt::<16>::new();
            n.num(u64::from(self.mb));
            let col = if self.lock { MUTED } else { TEXT };
            let nw = f.text_width(n.as_str()) * 2 * sc;
            let mw = f.text_width(" MB") * sc;
            let tx = ix + (iw.saturating_sub(nw + mw)) / 2;
            c.text_s(f, tx, ly + 5 * sc, n.as_str(), col, None, sc * 2);
            c.text_s(f, tx + nw, ly + 5 * sc + lh * sc, " MB", MUTED, None, sc);
            if on && !self.lock {
                c.text_s(
                    f,
                    ix + 12 * sc,
                    ly + 5 * sc + lh * sc / 2,
                    "<",
                    SEL_BG,
                    None,
                    sc,
                );
                c.text_s(
                    f,
                    ix + iw - (12 + f.text_width(">")) * sc,
                    ly + 5 * sc + lh * sc / 2,
                    ">",
                    SEL_BG,
                    None,
                    sc,
                );
            }
            ly += bh + 6 * sc;
        }

        // 폴더가 찬 정도 (이미 있는 폴더일 때)
        if !self.is_new && self.fold_mb >= 0 {
            let used = self.fold_mb as u32;
            let size = self.mb;
            let over = used >= size;
            let tight = used * 100 >= size * 92;
            let col = if over {
                BAD
            } else if tight {
                WARN
            } else {
                OK
            };
            let bar_h = 8 * sc;
            c.fill_rect(ix, ly, iw, bar_h, TITLE_BG);
            let fw = if size == 0 {
                0
            } else {
                (u64::from(iw) * u64::from(used.min(size)) / u64::from(size)) as u32
            };
            c.fill_rect(ix, ly, fw, bar_h, col);
            ly += bar_h + 4 * sc;
            let mut l1 = Txt::<64>::new();
            l1.push(tr(S::VbUsed)).num(u64::from(used)).push(" MB");
            c.text_s(f, ix, ly, fit(f, l1.as_str(), lim / 2), MUTED, None, sc);
            let mut l2 = Txt::<96>::new();
            if over {
                l2.push(tr(if self.lock {
                    S::VbOverLock
                } else {
                    S::VbOverRaise
                }));
            } else {
                l2.push(tr(S::VbFree))
                    .num(u64::from(size - used))
                    .push(" MB");
            }
            let l2s = fit(f, l2.as_str(), lim / 2);
            c.text_s(f, ix + iw - f.text_width(l2s) * sc, ly, l2s, col, None, sc);
            ly += (lh + 6) * sc;
        }

        // 빠른 용량 단추 (표시만 — 8·32·64·128·512·1024·4095)
        {
            const QUICK: [u32; 7] = [8, 32, 64, 128, 512, 1024, 4095];
            let k = self.kind_eff();
            let gap = 6 * sc;
            let cw = (iw - 6 * gap) / 7;
            for (q, &v) in QUICK.iter().enumerate() {
                let cx = ix + q as u32 * (cw + gap);
                let ok = !self.lock && v >= vf_min_mb(k) && v <= vf_max_mb(k);
                let sel = self.mb == v;
                c.fill_rect(cx, ly, cw, (lh + 10) * sc, if sel { SEL_BG } else { FIELD });
                c.frame(cx, ly, cw, (lh + 10) * sc, BORDER);
                let mut n = Txt::<8>::new();
                n.num(u64::from(v));
                let tw = f.text_width(n.as_str()) * sc;
                c.text_s(
                    f,
                    cx + cw.saturating_sub(tw) / 2,
                    ly + 5 * sc,
                    n.as_str(),
                    if sel {
                        SEL_TEXT
                    } else if ok {
                        TEXT
                    } else {
                        MUTED
                    },
                    None,
                    sc,
                );
            }
            ly += (lh + 10 + 8) * sc;
        }

        // 형식: 자동 / DOS1 / FAT12 / FAT16 (←/→·Enter 로 돌림)
        {
            let on = self.field == 2;
            c.text_s(
                f,
                ix,
                ly,
                tr(S::VbFmt),
                if on { SEL_BG } else { MUTED },
                None,
                sc,
            );
            ly += (lh + 2) * sc;
            field_box(c, ix, ly, iw, (lh + 10) * sc, on, sc);
            let names = [tr(S::VbAutoShort), "DOS1", "FAT12", "FAT16"];
            let pw = (iw - 8 * sc) / 4;
            for (q, nm) in names.iter().enumerate() {
                let qx = ix + 4 * sc + q as u32 * pw;
                let sel = self.kind == q as i32;
                if sel {
                    c.fill_rect(qx, ly + 3 * sc, pw, (lh + 4) * sc, SEL_BG);
                }
                let s = fit(f, nm, (pw / sc).saturating_sub(8));
                c.text_s(
                    f,
                    qx + pw.saturating_sub(f.text_width(s) * sc) / 2,
                    ly + 5 * sc,
                    s,
                    if sel {
                        SEL_TEXT
                    } else if self.lock {
                        MUTED
                    } else {
                        TEXT
                    },
                    None,
                    sc,
                );
            }
            ly += (lh + 10 + 4) * sc;
            let e = self.kind_eff();
            let mut ef = Txt::<96>::new();
            ef.push(tr(S::VbEff)).push(if e == VF_DOS1 {
                "FAT12 DOS1"
            } else if e == VF_FAT12 {
                "FAT12"
            } else {
                "FAT16"
            });
            ef.push("  |  ")
                .num(u64::from(vf_min_mb(e)))
                .push(" ~ ")
                .num(u64::from(vf_max_mb(e)))
                .push(" MB");
            c.text_s(f, ix, ly, fit(f, ef.as_str(), lim), MUTED, None, sc);
            ly += (lh + 8) * sc;
        }

        // 안내 두 줄
        c.text_s(f, ix, ly, fit(f, tr(S::VbNote1), lim), MUTED, None, sc);
        ly += lh * sc;
        c.text_s(f, ix, ly, fit(f, tr(S::VbNote2), lim), MUTED, None, sc);
        ly += (lh + 8) * sc;

        // 저장하지 못한 이유
        if let Some((s, arg)) = &self.err {
            let mut e = Txt::<{ io_svc::PATH_MAX }>::new();
            e.push(tr(*s)).push(" ").push(arg.as_str());
            c.text_s(f, ix, ly, fit(f, e.as_str(), lim), BAD, None, sc);
        }
        ly += (lh + 6) * sc;

        // [저장] [취소]
        let labels = [tr(S::VbSave), tr(S::VbCancel)];
        let bws = [
            (f.text_width(labels[0]) + 32) * sc,
            (f.text_width(labels[1]) + 32) * sc,
        ];
        let mut bx = x + w - 16 * sc - bws[0] - bws[1] - 10 * sc;
        for i in 0..2 {
            let on = usize::from(self.field) == 3 + i;
            c.fill_rect(
                bx,
                ly,
                bws[i],
                (lh + 12) * sc,
                if on { SEL_BG } else { TITLE_BG },
            );
            c.frame(bx, ly, bws[i], (lh + 12) * sc, BORDER);
            c.text_s(
                f,
                bx + 16 * sc,
                ly + 6 * sc,
                labels[i],
                if on { SEL_TEXT } else { TEXT },
                None,
                sc,
            );
            bx += bws[i] + 10 * sc;
        }
        ly += (lh + 12 + 8) * sc;
        c.text_s(f, ix, ly, fit(f, tr(S::VbFormKeys), lim), HELP, None, sc);
        (x, y, w, h)
    }
}

/// 새 모양의 단추 (글에 키 이름이 이미 있어 키 칩 없음). `on` = 포인트 (호박색)
#[allow(clippy::too_many_arguments)]
fn plain_button(
    c: &mut Canvas<'_>,
    k: crate::browse_ui::Scale,
    x: u32,
    y: u32,
    w: u32,
    label: &str,
    on: bool,
    enabled: bool,
) {
    use crate::browse_ui::{ACC, CHIP, CHIPLINE, FAINT, ON_ACC, TEXT as FG, boxed};
    use crate::uifont::{self, Face};
    let h = k.p(40);
    if on {
        crate::status::rrect(c, x, y, w, h, k.p(10), ACC);
    } else {
        boxed(c, x, y, w, h, k.p(10), k.line(), CHIPLINE, CHIP);
    }
    let face = if on { Face::Bold } else { Face::Regular };
    let tw = uifont::width(face, label, k.p(14)).min(w);
    uifont::draw(
        c,
        face,
        x + (w - tw) / 2,
        y,
        h,
        label,
        k.p(14),
        if on {
            ON_ACC
        } else if enabled {
            FG
        } else {
            FAINT
        },
        w,
    );
}

/// 서랍 이름 "하드 1" ~ "하드 6" (마스터님과 정함: 드라이브 글자는 이은 차례대로 A: 부터라 C:~H: 를 쓰지 않음)
fn drive_label(i: u8) -> Txt<24> {
    let mut t = Txt::new();
    let n = [b'0' + i.min(5) + 1];
    t.push(crate::browse_ui::pick("하드 ", "Hard ", "ハード "))
        .push(core::str::from_utf8(&n).unwrap_or("1"));
    t
}

fn frame(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, sc: u32) {
    c.fill_rect(x, y, w, h, BACK);
    c.frame(x, y, w, h, BORDER);
    if sc > 1 {
        c.frame(x + 1, y + 1, w - 2, h - 2, BORDER);
    }
}

fn field_box(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, on: bool, sc: u32) {
    c.fill_rect(x, y, w, h, FIELD);
    c.frame(x, y, w, h, if on { SEL_BG } else { BORDER });
    if on && sc > 1 {
        c.frame(x + 1, y + 1, w - 2, h - 2, SEL_BG);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 용량 부족 안내 창 (창 22)

/// 안내 창에서 고른 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeEv {
    Stay,
    /// 권장 용량으로 올려 저장하고 연결
    Apply,
    /// 가상 하드 폴더 창의 설정 칸을 권장 용량으로 채워 열기
    Settings,
    Close,
}

/// 용량 부족 안내 창 (9.0.23 창 22)
pub struct Notice {
    /// 드라이브 (0~5 = C~H)
    pub drive: u8,
    /// 폴더가 필요한 용량·지금 설정 (MB)
    pub need: u32,
    pub have: u32,
    /// 권장 용량 (MB, 0 = 4095 로도 모자람)
    pub sug: u32,
    /// 형식을 안 바꾸고 권장 용량으로 올릴 수 있는가
    pub can: bool,
    /// 포인트가 있는 단추 (0 권장 · 1 설정 · 2 닫기)
    pub sel: u8,
    /// 제목 밑 글 (드라이브·폴더)
    pub sub: Txt<112>,
}

/// 권장 용량으로 올릴 수 있는가 (9.0.23 `vn_can_apply`): 설정 형식이 자동이고 시도한 형식이 DOS1 이 아니면 커져서 FAT16 이 되므로 가능, 아니면 시도한 형식의 최대 용량 안
pub fn can_apply(sug: u32, cfg_kind: i32, vol_kind: i32) -> bool {
    if sug == 0 {
        return false;
    }
    if cfg_kind == VF_AUTO && vol_kind != VF_DOS1 {
        return true;
    }
    sug <= vf_max_mb(vol_kind)
}

impl Notice {
    /// `cfg_kind` = 설정의 형식(0~3), `vol_kind` = 마운트를 시도한 형식, `dir` = 설정의 폴더 글
    pub fn new(drive: u8, need: u32, have: u32, cfg_kind: i32, vol_kind: i32, dir: &str) -> Self {
        let sug = suggest_mb(need);
        let can = can_apply(sug, cfg_kind, vol_kind);
        let mut sub = Txt::<112>::new();
        sub.push(drive_label(drive).as_str()).push(" ");
        if dir.as_bytes().get(1) != Some(&b':') {
            sub.push("VMFolder\\");
        }
        sub.push(dir);
        Self {
            drive,
            need,
            have,
            sug,
            can,
            sel: if can { 0 } else { 1 },
            sub,
        }
    }

    /// 9.0.23 `vn_key`: ←/→·Tab 으로 단추(못 쓰는 첫 단추는 건너뜀), Esc·N 닫기, Y 올리고 연결, S 설정, Enter = 포인트 단추
    pub fn key(&mut self, code: u8) -> NoticeEv {
        let code = nav(code);
        match code {
            K_LEFT | K_RIGHT | K_TAB => {
                let d = if code == K_LEFT { 2 } else { 1 }; // (sel + d) % 3, d = -1 ≡ 2
                for _ in 0..3 {
                    self.sel = (self.sel + d) % 3;
                    if self.sel != 0 || self.can {
                        break;
                    }
                }
                NoticeEv::Stay
            }
            K_ESC | K_N => NoticeEv::Close,
            K_Y if self.can => NoticeEv::Apply,
            K_S => NoticeEv::Settings,
            K_ENTER | K_PAD_ENTER => match self.sel {
                0 if self.can => NoticeEv::Apply,
                1 => NoticeEv::Settings,
                2 => NoticeEv::Close,
                _ => NoticeEv::Stay,
            },
            _ => NoticeEv::Stay,
        }
    }

    /// 새 모양 (시안 `VhdNotice.dc.html`)
    fn draw_new(&self, c: &mut Canvas<'_>) {
        use crate::browse_ui::{
            ACC, BADTXT, DARK, HEADBG, LINE, MUTED, OK, ON_ACC, Scale, TEXT as FG, WARNTXT, boxed,
        };
        use crate::status::rrect;
        use crate::ui_edit::{RED, para};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let mut b0 = Txt::<64>::new();
        b0.push(tr(S::VnB0a))
            .num(u64::from(self.sug))
            .push(tr(S::VnB0b));
        let labels = [b0.as_str(), tr(S::VnB1), tr(S::VnB2)];
        let bws = labels.map(|l| uifont::width(Face::Bold, l, p(14)) + p(40));
        let w = p(700).max(bws.iter().sum::<u32>() + p(68)).min(c.w);
        let (iw, lh) = (w.saturating_sub(p(48)).max(1), p(22).max(1));
        let expl = (para(None, 0, 0, lh, tr(S::VnExpl1), p(13), iw, MUTED)
            + para(None, 0, 0, lh, tr(S::VnExpl2), p(13), iw, MUTED))
            * lh;
        let sug_h = p(if self.sug > 0 && !self.can { 68 } else { 44 });
        let h =
            p(24 + 50 + 18 + 16 + 6 + 18 + 18 + 82 + 18) + sug_h + p(18) + expl + p(18 + 42 + 24);
        let (x, y0) = crate::ui_edit::card(c, k, w, h, ACC);
        let x = x + p(24);
        let mut y = y0 + p(24);
        // 제목
        let d = p(50);
        rrect(c, x, y, d, d, d / 2, ACC);
        let bw = uifont::width(Face::Bold, "!", p(26));
        uifont::draw(
            c,
            Face::Bold,
            x + d.saturating_sub(bw) / 2,
            y,
            d,
            "!",
            p(26),
            ON_ACC,
            d,
        );
        uifont::draw(
            c,
            Face::Bold,
            x + d + p(14),
            y + p(4),
            p(24),
            tr(S::VnTitle),
            p(18),
            FG,
            iw.saturating_sub(d + p(14)),
        );
        uifont::draw(
            c,
            Face::Regular,
            x + d + p(14),
            y + p(29),
            p(18),
            self.sub.as_str(),
            p(12),
            MUTED,
            iw.saturating_sub(d + p(14)),
        );
        y += d + p(18);
        // 막대: 전체 = 필요한 용량, 호박색 = 설정한 용량, 붉은 부분 = 모자란 만큼
        let bh = p(16);
        let fw = if self.need == 0 {
            iw
        } else {
            (u64::from(iw) * u64::from(self.have.min(self.need)) / u64::from(self.need)) as u32
        };
        rrect(c, x, y, iw, bh, p(8), if fw < iw { RED } else { ACC });
        if fw > 0 {
            rrect(c, x, y, fw.max(bh), bh, p(8), ACC);
        }
        y += bh + p(6);
        let mut l1 = Txt::<48>::new();
        l1.push(tr(S::VnSet)).num(u64::from(self.have)).push(" MB");
        let mut l2 = Txt::<48>::new();
        l2.push(tr(S::VnNeeded))
            .num(u64::from(self.need))
            .push(" MB");
        uifont::draw(
            c,
            Face::Regular,
            x,
            y,
            p(18),
            l1.as_str(),
            p(12),
            MUTED,
            iw / 2,
        );
        let tw = uifont::width(Face::Regular, l2.as_str(), p(12)).min(iw / 2);
        uifont::draw(
            c,
            Face::Regular,
            x + iw - tw,
            y,
            p(18),
            l2.as_str(),
            p(12),
            MUTED,
            tw,
        );
        y += p(18 + 18);
        // 숫자 세 칸
        let gap = p(12);
        let cw = iw.saturating_sub(2 * gap) / 3;
        let lack = self.need.saturating_sub(self.have);
        for (i, (lab, v)) in [
            (tr(S::VnT0), self.need),
            (tr(S::VnT1), self.have),
            (tr(S::VnT2), lack),
        ]
        .into_iter()
        .enumerate()
        {
            let tx = x + i as u32 * (cw + gap);
            boxed(
                c,
                tx,
                y,
                cw,
                p(82),
                p(12),
                t,
                if i == 2 { RED } else { LINE },
                DARK,
            );
            uifont::draw(
                c,
                Face::Regular,
                tx + p(16),
                y + p(14),
                p(18),
                lab,
                p(12),
                MUTED,
                cw.saturating_sub(p(24)),
            );
            let mut n = Txt::<16>::new();
            n.num(u64::from(v)).push(" MB");
            uifont::draw(
                c,
                Face::MonoBold,
                tx + p(16),
                y + p(38),
                p(32),
                n.as_str(),
                p(24),
                if i == 2 { BADTXT } else { FG },
                cw.saturating_sub(p(24)),
            );
        }
        y += p(82 + 18);
        // 권장
        rrect(c, x, y, iw, sug_h, p(10), HEADBG);
        let tx = x + p(16);
        if self.sug > 0 {
            let mut r = Txt::<96>::new();
            r.push(tr(S::VnSug))
                .num(u64::from(self.sug))
                .push(tr(S::VnMbMore));
            uifont::draw(
                c,
                Face::Bold,
                tx,
                y,
                p(44),
                r.as_str(),
                p(15),
                OK,
                iw.saturating_sub(p(32)),
            );
            if !self.can {
                uifont::draw(
                    c,
                    Face::Regular,
                    tx,
                    y + p(36),
                    p(24),
                    tr(S::VnNogrow),
                    p(12),
                    WARNTXT,
                    iw.saturating_sub(p(32)),
                );
            }
        } else {
            uifont::draw(
                c,
                Face::Regular,
                tx,
                y,
                p(44),
                tr(S::VnToobig),
                p(13),
                BADTXT,
                iw.saturating_sub(p(32)),
            );
        }
        y += sug_h + p(18);
        y += para(Some(c), x, y, lh, tr(S::VnExpl1), p(13), iw, MUTED) * lh;
        y += para(Some(c), x, y, lh, tr(S::VnExpl2), p(13), iw, MUTED) * lh + p(18);
        let mut bx = x;
        for i in 0..3 {
            let enabled = i != 0 || self.can;
            plain_button(
                c,
                k,
                bx,
                y,
                bws[i],
                labels[i],
                usize::from(self.sel) == i && enabled,
                enabled,
            );
            bx += bws[i] + p(10);
        }
        let hint = tr(S::VnKeys);
        let hw = uifont::width(Face::Regular, hint, p(12));
        uifont::draw(
            c,
            Face::Regular,
            c.w.saturating_sub(hw) / 2,
            y0 + h + p(18),
            p(20),
            hint,
            p(12),
            MUTED,
            c.w,
        );
    }

    /// 화면 가운데에 그린다. 그린 사각형 `(x, y, w, h)`
    pub fn draw(&self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        let lh = f.height;
        let w = (620 * sc).min(c.w);
        let extra = if self.sug > 0 && !self.can { lh + 4 } else { 0 };
        let h = ((lh + 4)
            + 12
            + lh
            + 6
            + 14
            + 6
            + lh
            + 12
            + (lh * 2 + 18)
            + 12
            + lh
            + extra
            + 10
            + lh * 2
            + 12
            + (lh + 12)
            + 10
            + lh
            + 10)
            .saturating_mul(sc)
            .min(c.h);
        let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
        let ix = x + 16 * sc;
        let iw = w.saturating_sub(32 * sc);
        let lim = iw / sc;
        frame(c, x, y, w, h, sc);
        c.fill_rect(x + sc, y + sc, w - 2 * sc, (lh + 4) * sc, TITLE_BG);
        c.text_s(
            f,
            x + 12 * sc,
            y + 3 * sc,
            fit(f, tr(S::VnTitle), lim),
            WARN,
            None,
            sc,
        );
        let mut ly = y + (lh + 4 + 12) * sc;
        c.text_s(f, ix, ly, fit(f, self.sub.as_str(), lim), MUTED, None, sc);
        ly += (lh + 6) * sc;

        // 막대: 전체 = 필요한 용량, 파란 부분 = 설정한 용량, 노란 부분 = 모자란 만큼
        let bar_h = 10 * sc;
        c.fill_rect(ix, ly, iw, bar_h, WARN);
        let fw = if self.need == 0 {
            iw
        } else {
            (u64::from(iw) * u64::from(self.have.min(self.need)) / u64::from(self.need)) as u32
        };
        c.fill_rect(ix, ly, fw, bar_h, SEL_BG);
        ly += bar_h + 4 * sc;
        let mut l1 = Txt::<48>::new();
        l1.push(tr(S::VnSet)).num(u64::from(self.have)).push(" MB");
        let mut l2 = Txt::<48>::new();
        l2.push(tr(S::VnNeeded))
            .num(u64::from(self.need))
            .push(" MB");
        c.text_s(f, ix, ly, fit(f, l1.as_str(), lim / 2), SEL_BG, None, sc);
        let l2s = fit(f, l2.as_str(), lim / 2);
        c.text_s(f, ix + iw - f.text_width(l2s) * sc, ly, l2s, WARN, None, sc);
        ly += (lh + 12) * sc;

        // 숫자 세 칸: 필요 / 설정 / 모자람
        let gap = 10 * sc;
        let tw = (iw - 2 * gap) / 3;
        let lack = self.need.saturating_sub(self.have);
        for (t, (lab, v)) in [
            (tr(S::VnT0), self.need),
            (tr(S::VnT1), self.have),
            (tr(S::VnT2), lack),
        ]
        .into_iter()
        .enumerate()
        {
            let tx = ix + t as u32 * (tw + gap);
            let col = if t == 2 {
                WARN
            } else if t == 1 {
                SEL_BG
            } else {
                TEXT
            };
            c.fill_rect(tx, ly, tw, (lh * 2 + 18) * sc, FIELD);
            c.frame(
                tx,
                ly,
                tw,
                (lh * 2 + 18) * sc,
                if t == 2 { WARN } else { BORDER },
            );
            c.text_s(
                f,
                tx + 8 * sc,
                ly + 4 * sc,
                fit(f, lab, (tw / sc).saturating_sub(16)),
                MUTED,
                None,
                sc,
            );
            let mut n = Txt::<16>::new();
            n.num(u64::from(v));
            let nw = c.text_s(
                f,
                tx + 8 * sc,
                ly + (lh + 8) * sc,
                n.as_str(),
                col,
                None,
                sc,
            );
            c.text_s(
                f,
                tx + 8 * sc + nw + 6 * sc,
                ly + (lh + 8) * sc,
                "MB",
                MUTED,
                None,
                sc,
            );
        }
        ly += (lh * 2 + 18 + 12) * sc;

        // 권장
        if self.sug > 0 {
            let mut r = Txt::<96>::new();
            r.push(tr(S::VnSug))
                .num(u64::from(self.sug))
                .push(tr(S::VnMbMore));
            c.text_s(f, ix, ly, fit(f, r.as_str(), lim), OK, None, sc);
            ly += lh * sc;
            if !self.can {
                c.text_s(
                    f,
                    ix,
                    ly + 2 * sc,
                    fit(f, tr(S::VnNogrow), lim),
                    WARN,
                    None,
                    sc,
                );
                ly += (lh + 4) * sc;
            }
        } else {
            c.text_s(f, ix, ly, fit(f, tr(S::VnToobig), lim), BAD, None, sc);
            ly += lh * sc;
        }
        ly += 10 * sc;
        c.text_s(f, ix, ly, fit(f, tr(S::VnExpl1), lim), MUTED, None, sc);
        ly += lh * sc;
        c.text_s(f, ix, ly, fit(f, tr(S::VnExpl2), lim), MUTED, None, sc);
        ly += (lh + 12) * sc;

        // 단추
        let mut b0 = Txt::<64>::new();
        b0.push(tr(S::VnB0a))
            .num(u64::from(self.sug))
            .push(tr(S::VnB0b));
        let labels = [b0.as_str(), tr(S::VnB1), tr(S::VnB2)];
        let bw: [u32; 3] = core::array::from_fn(|k| (f.text_width(labels[k]) + 28) * sc);
        let total = bw.iter().sum::<u32>() + 2 * gap;
        let mut bx = ix + iw.saturating_sub(total) / 2;
        for k in 0..3 {
            let enabled = k != 0 || self.can;
            let on = usize::from(self.sel) == k && enabled;
            c.fill_rect(
                bx,
                ly,
                bw[k],
                (lh + 12) * sc,
                if on { SEL_BG } else { TITLE_BG },
            );
            c.frame(bx, ly, bw[k], (lh + 12) * sc, BORDER);
            c.text_s(
                f,
                bx + 14 * sc,
                ly + 6 * sc,
                fit(f, labels[k], (bw[k] / sc).saturating_sub(20)),
                if on {
                    SEL_TEXT
                } else if enabled {
                    TEXT
                } else {
                    MUTED
                },
                None,
                sc,
            );
            bx += bw[k] + gap;
        }
        ly += (lh + 12 + 10) * sc;
        c.text_s(f, ix, ly, fit(f, tr(S::VnKeys), lim), HELP, None, sc);
        (x, y, w, h)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// USB 읽기·쓰기 (창은 `ToolHost` 만 알고, 고르기 창이 `VolHost` 로 이어 줌)

/// 폴더 하나에서 읽는 것: (폴더 안 파일 크기 합 MB 올림 — 모르면 -1, 루트에 MSXDOS.SYS 가 있나, MSXDOS2.SYS·NEXTOR.SYS 가 있나).
/// 9.0.23 `vf_folder_mb`·`vf_auto_kind` 와 달리 형식별 클러스터 크기를 모르므로 파일마다 4 KiB 단위로 올려 더한다(8% 여유가 저장 때 있어 모자라지 않음).
/// 한 폴더에서 255 칸까지·폴더 256 개까지만 훑는다 (그보다 크면 실제 마운트가 "모자람" 안내 창으로 알려 줌)
pub fn folder_info(h: &mut dyn ToolHost, path: &str) -> (i32, bool, bool) {
    let mut l = Listing::new();
    l.all = true;
    let mut stack: [Txt<{ io_svc::PATH_MAX }>; 24] = core::array::from_fn(|_| Txt::new());
    stack[0] = Txt::from(path);
    let mut sp = 1usize;
    let (mut total, mut visited) = (0u64, 0u32);
    let (mut dos1, mut dos2) = (false, false);
    while sp > 0 && visited < 256 {
        sp -= 1;
        let p = stack[sp];
        let root = visited == 0;
        visited += 1;
        if !h.list(p.as_str(), &mut l) {
            if root {
                return (-1, false, false);
            }
            continue;
        }
        for i in 0..l.len() {
            let name = l.name(i);
            if l.item(i).dir {
                let mut b = [0u8; io_svc::PATH_MAX];
                if sp < stack.len()
                    && let Some(n) = menu::join(p.as_str(), name, &mut b)
                {
                    stack[sp] = Txt::from(core::str::from_utf8(&b[..n]).unwrap_or(""));
                    sp += 1;
                }
            } else {
                total += l.item(i).size.div_ceil(4096) * 4096;
                if root {
                    dos1 |= name.eq_ignore_ascii_case("MSXDOS.SYS");
                    dos2 |= name.eq_ignore_ascii_case("MSXDOS2.SYS")
                        || name.eq_ignore_ascii_case("NEXTOR.SYS");
                }
            }
        }
    }
    (
        total.div_ceil(1 << 20).min(i32::MAX as u64) as i32,
        dos1,
        dos2,
    )
}

/// 설정 창을 연다. `is_new` 면 `path` = 지금 폴더(안에 새로 만듦), 아니면 `path` = 고른 폴더(안을 읽어 파일 크기·DOS 파일을 채움)
pub fn open_form(
    h: &mut dyn ToolHost,
    is_new: bool,
    path: &str,
    mb: u32,
    kind: i32,
    drive: u8,
) -> Form {
    if is_new {
        let mut b = Txt::<96>::new();
        b.push("/").push(path);
        return Form::new(true, b.as_str(), mb, kind, 0, false, false, drive);
    }
    let (fm, d1, d2) = folder_info(h, path);
    Form::new(
        false,
        path.rsplit('/').next().unwrap_or(path),
        mb,
        kind,
        fm,
        d1,
        d2,
        drive,
    )
}

/// [`save`] 가 쓴 것
pub struct Saved {
    /// 쓴 설정 파일의 경로 (볼륨 안, `/` 구분)
    pub cfg: Txt<128>,
    /// 그 볼륨 번호
    pub vol: usize,
    /// 쓴 설정 글 (`Size=…\r\nFormat=…\r\n`)
    pub body: [u8; 64],
    pub body_len: usize,
    /// 폴더가 커서 올렸으면 (원래 MB, 올린 MB)
    pub raise: Option<(u32, u32)>,
}

/// 설정 창의 [저장] (9.0.23 `vb_save`): 새로 만들면 폴더를 만들고, 설정 파일 `X86MSX.VHD` 를 쓴다. 못 하면 이유를 창(`f.err`)에 남기고 `None` (창은 그대로).
/// `cur_dir` = 지금 폴더, `folder` = 설정 창이 가리키는 기존 폴더(새로 만들 땐 안 씀), `l` = 지금 폴더의 목록(같은 이름 검사).
/// 9.0.23 과 달리 VMFolder 밖·이름이 긴 것은 폴더를 만들기 **전에** 거절한다 (9.0.23 은 만든 뒤 알림 — 빈 폴더가 남음)
pub fn save(
    h: &mut dyn ToolHost,
    f: &mut Form,
    cur_dir: &str,
    folder: &str,
    l: &Listing,
) -> Option<Saved> {
    let pmax = h.path_max();
    let mut fb = [0u8; io_svc::PATH_MAX];
    let full: &str = if f.is_new {
        if f.name().is_empty() {
            return None;
        }
        let name = f.name();
        if (0..l.len()).any(|i| l.name(i).eq_ignore_ascii_case(name)) {
            f.err = Some((S::VbExists, Txt::from(name)));
            return None;
        }
        match menu::join_max(cur_dir, name, &mut fb, pmax) {
            Some(n) => core::str::from_utf8(&fb[..n]).unwrap_or(""),
            None => {
                f.err = Some((S::MbVhdLong, Txt::from(name)));
                return None;
            }
        }
    } else {
        folder
    };
    let base = full.rsplit('/').next().unwrap_or(full);
    let mut cb = [0u8; io_svc::PATH_MAX];
    let Some(cn) = menu::join_max(full, msx_core::vhd::VHD_CFG, &mut cb, pmax) else {
        f.err = Some((S::MbVhdLong, Txt::from(base)));
        return None;
    };
    let cfg = core::str::from_utf8(&cb[..cn]).unwrap_or("");
    let vol = h.vol_cur();
    let mut dn = [0u8; crate::settings::VHD_DIR_MAX];
    if menu::vhd_dir_of(cfg, vol, &mut dn).is_none() {
        f.err = Some((S::MbVhdLong, Txt::from(base))); // VMFolder 밖이거나 이름이 김
        return None;
    }
    let vals = f.final_vals();
    if f.is_new && h.mkdir(full) != HostRes::Ok {
        f.err = Some((S::DirMkfail, Txt::from(f.name())));
        return None;
    }
    let mut body = [0u8; 64];
    let body_len = msx_core::vhd::cfg_render(vals.mb, vals.kind, &mut body);
    if h.write_all(cfg, &body[..body_len]) != HostRes::Ok {
        f.err = Some((S::DirMkfail, Txt::from(base)));
        return None;
    }
    Some(Saved {
        cfg: Txt::from(cfg),
        vol,
        body,
        body_len,
        raise: (vals.raise_from > 0).then_some((vals.raise_from, vals.mb)),
    })
}


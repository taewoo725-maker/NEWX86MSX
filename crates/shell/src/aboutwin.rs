// made in Kim.T.W. 수정일 : 2026-12-03
//! "X86MSX R 에 대하여" 창 (U-18) — 9.0.23 `fe.c` `A_ABOUT` → `draw_info(1)`·`about_build`·`about_draw`·`about_key`.
//!
//! 위 머리: MSX 네 색 줄 + "X86MSX R"(두 배) + "버전 R<판>"(판 번호 = 작업 공간 `Cargo.toml` 의 `version`, 9.0.23 `MSXEMU_VERSION_FULL` 자리) + 한 줄 소개(`S_ABOUT_TEXT`).
//! 아래: 스크롤 본문 = 에뮬레이션 · 이 PC · Credits · 라이선스(한국어 안내·영어 요약·THIRD-PARTY-NOTICES·LICENSE-Nextor 안내) · GNU GPL v3 원문.
//! GPL 원문은 9.0.23 `kernel/gpl3.inc` 와 같은 deflate 자료(`data/gpl3.z`, 34,481 바이트로 풀림)를 펴서 붙인다.
//! 본문 꼴은 도움말과 같다(`# ` 소제목, `- ` 글머리 — [`crate::helpview::wrap`]).

use crate::font::Font;
use crate::helpview::{INDENT, Kind, WLine, draw_tokens, wrap};
use crate::lang::{S, tr};
use crate::overlay::{BORDER, Canvas, DIR_TEXT, Key, fit};
use crate::status::{col, rrect};
use crate::ui::Ui;

/// 판 이름 ("X86MSX R" + 작업 공간 판 번호 — 9.0.23 "X86MSX 9.0.23" 자리)
pub const VERSION: &str = concat!("R", env!("CARGO_PKG_VERSION"));
/// 창 머리·진단에 쓰는 이름
pub const PRODUCT: &str = concat!("X86MSX R", env!("CARGO_PKG_VERSION"));

static GPL3_Z: &[u8] = include_bytes!("../data/gpl3.z");
/// GPL 원문 길이 (9.0.23 `GPL3_RAW`)
pub const GPL3_RAW: usize = 34_481;
/// 본문 자리 (9.0.23 `about_txt[44 * 1024]`)
pub const TEXT_MAX: usize = 44 * 1024;
/// 줄 바꾼 줄 자리 (GPL 원문까지 — 배율 1 의 좁은 창에서도 넉넉히)
pub const LINES_MAX: usize = 4096;

/// 이 PC 정보 (부르는 쪽이 채움 — 9.0.23 `machine_name`·`D.w`·`D.h`·`wc_status`·`snd_status`)
pub struct PcInfo<'a> {
    pub machine: &'a str,
    pub scr_w: u32,
    pub scr_h: u32,
    pub video: &'a str,
    pub sound: &'a str,
}

struct Out<'b> {
    b: &'b mut [u8],
    n: usize,
}

impl Out<'_> {
    fn s(&mut self, s: &str) {
        // 9.0.23 `str_append`: 자리가 모자라면 들어가는 데까지 (글자 중간에서 자르지 않음)
        let room = self.b.len().saturating_sub(self.n + 1);
        let mut k = s.len().min(room);
        while k > 0 && !s.is_char_boundary(k) {
            k -= 1;
        }
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
    }
    fn kv(&mut self, k: &str, v: &str) {
        self.s(k);
        self.s(":  ");
        self.s(v);
        self.s("\n");
    }
    fn num(&mut self, v: u32) {
        let mut t = [0u8; 10];
        let mut i = t.len();
        let mut v = v;
        loop {
            i -= 1;
            t[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.s(core::str::from_utf8(&t[i..]).unwrap_or(""));
    }
}

/// 9.0.23 `about_build`: 본문을 `buf` 에 만들고 길이를 돌려준다 (UTF-8)
pub fn build(buf: &mut [u8], pc: &PcInfo<'_>) -> usize {
    let mut o = Out { b: buf, n: 0 };
    o.s("# ");
    o.s(tr(S::MbEmulation));
    o.s("\n");
    o.kv(tr(S::AbMachine), "MSX1 · MSX2 · MSX2+ · MSX turbo R");
    o.kv("CPU", "Z80 · R800");
    o.kv(tr(S::MbVideo), "TMS9918A · V9938 · V9958");
    o.kv(
        tr(S::AbSnd),
        "PSG · SCC · MSX-MUSIC · MSX-AUDIO · MoonSound · OPM/OPP · PCM · MIDI",
    );
    o.kv(tr(S::MbOvMedia), tr(S::AbMediaV));
    o.s("\n# ");
    o.s(tr(S::AbPc));
    o.s("\n");
    o.kv(tr(S::AbMachine), pc.machine);
    o.s(tr(S::AbScreen));
    o.s(":  ");
    o.num(pc.scr_w);
    o.s(" x ");
    o.num(pc.scr_h);
    o.s("\n");
    if !pc.video.is_empty() {
        o.kv(tr(S::MbVideo), pc.video);
    }
    if !pc.sound.is_empty() {
        o.kv(tr(S::MbSound), pc.sound);
    }
    o.s("\n# Credits\n");
    o.s("Font: Galmuri (c) Lee Minseo, SIL Open Font License 1.1\n");
    o.s("Machine profiles, ROM database and shortcuts follow blueMSX.\n");
    o.s(tr(S::AbTm));
    o.s("\n");
    o.s("made in Kim taewoo\n");
    o.s("\n# ");
    o.s(tr(S::AbLicense));
    o.s("\n");
    o.s("X86MSX \u{a9} 2026  Kim Taewoo\n\n");
    // 9.0.23 의 한국어 안내 문단 — 이름만 R 판으로, 함께 쓰는 남의 소프트웨어 목록은 R 의 THIRD-PARTY-NOTICES 0 장과 맞춤
    o.s("X86MSX R은 GNU GPL 버전 3(또는 그 이후 버전)의 자유 소프트웨어입니다. 소스는 X86MSX R 소스 묶음(newmsx_src) 파일에 있고, 보증은 없습니다. 전문은 USB 맨 위의 LICENSE.txt, 함께 쓰는 다른 사람의 소프트웨어(emu2413·emu8950·ymfm·tinf·minimp3(nanomp3)·smoltcp·libm·OpenH264·h264bsd·FAAD2·ALAC·Munt·Nuked-SC55·lhasa·Galmuri·C-BIOS·TimGM6mb·Nextor 등)와 그 조건은 THIRD-PARTY-NOTICES.txt에 있습니다. Nextor 파일은 GPL이 아니며 LICENSE-Nextor.txt 조건(무료 배포, 판매 금지)을 따릅니다. 도움말 → X86MSX에 대하여 맨 아래에도 요약이 있습니다.\n\n");
    o.s("# English\n");
    o.s("X86MSX \u{a9} 2026 Kim Taewoo\nFree software under the GNU GPL v3 or later. Provided WITHOUT ANY WARRANTY.\nMSX BIOS and game ROMs belong to their respective owners and are not covered by this license.\n\n");
    o.s("# THIRD-PARTY-NOTICES\nTHIRD-PARTY-NOTICES 파일은 USB memory에 있습니다.\n\n");
    o.s("# LICENSE-Nextor\nLICENSE-Nextor 파일은 USB memory에 있습니다.\n\n");
    o.s("# LICENSE (GNU GPL v3)\n");
    // 원문은 줄여 두었다가 여기서 펴서 붙임 (자리가 모자라면 안 붙임 — 9.0.23 `dl >= GPL3_RAW`)
    let n = o.n;
    let room = o.b.len().saturating_sub(n + 1);
    if room >= GPL3_RAW
        && let Ok(k) = msx_core::gunzip::inflate(&mut o.b[n..n + room], GPL3_Z)
    {
        o.n += k;
    }
    // UTF-8 이 아니면(있을 수 없음) 앞부분만
    match core::str::from_utf8(&o.b[..o.n]) {
        Ok(_) => o.n,
        Err(e) => e.valid_up_to(),
    }
}

/// About 창 상태 (9.0.23 `about_scroll`·`about_total`)
pub struct AboutView<'a> {
    text: &'a str,
    lines: &'a mut [WLine],
    /// 맨 위 줄
    pub scroll: usize,
    total: usize,
    vis: usize,
    wrapped_w: u32,
}

impl<'a> AboutView<'a> {
    /// `text` = [`build`] 결과, `lines` = 줄 바꿈 자리([`LINES_MAX`])
    pub fn new(text: &'a str, lines: &'a mut [WLine]) -> Self {
        Self {
            text,
            lines,
            scroll: 0,
            total: 0,
            vis: 1,
            wrapped_w: 0,
        }
    }

    /// 키 하나 (9.0.23 `about_key`: Esc·Enter 닫기, ↑↓ 두 줄, 쪽 넘김 — R 은 ←→). 닫으면 `true`.
    pub fn key(&mut self, k: Key) -> bool {
        let max = self.total.saturating_sub(self.vis);
        let page = (self.vis / 2).max(1);
        match k {
            Key::Esc | Key::Enter => return true,
            Key::Up => self.scroll = self.scroll.saturating_sub(2),
            Key::Down => self.scroll = (self.scroll + 2).min(max),
            Key::Left => self.scroll = self.scroll.saturating_sub(page),
            Key::Right => self.scroll = (self.scroll + page).min(max),
            _ => {}
        }
        false
    }

    /// 시안(About) 모양
    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let mut hk = [("", ""); 6];
        let mut hn = [""; 2];
        let (nk, _) = crate::ui::split_hints(&[tr(S::AbScroll)], &mut hk, &mut hn);
        let mut vb = [0u8; 48];
        let mut vo = Out { b: &mut vb, n: 0 };
        vo.s(tr(S::AbVer));
        vo.s(" ");
        vo.s(VERSION);
        let vn = vo.n;
        let v = crate::browse_ui::AboutHead {
            title: tr(S::MbAbout),
            product: PRODUCT,
            version: core::str::from_utf8(&vb[..vn]).unwrap_or(""),
            about: tr(S::AboutText),
        };
        self.vis = crate::browse_ui::draw_about(
            c,
            &v,
            &hk[..nk],
            self.text,
            self.lines,
            &mut self.total,
            &mut self.wrapped_w,
            &mut self.scroll,
        );
    }

    /// 그린다 (도움말 창과 같은 자리·크기). 그린 사각형.
    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return crate::browse_ui::card_rect(c);
        }
        let rgb = |v: [u8; 3]| (u32::from(v[0]) << 16) | (u32::from(v[1]) << 8) | u32::from(v[2]);
        let ui = Ui::new(f, sc);
        let lh = f.height;
        // 9.0.23 `ui_full_card(T(S_ABOUT), "X86MSX 9.0.23 (빌드)")`: 화면 가득한 카드 (제목 + 판 이름 부제), 아래 키 칩 줄
        let o = ui.full_rect(c);
        ui.backdrop(c);
        let cb = ui.card(c, o.x, o.y, o.w, o.h, tr(S::MbAbout), PRODUCT, "");
        let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * sc;
        let mut hk = [("", ""); 6];
        let mut hn = [""; 2];
        let (nk, _) = crate::ui::split_hints(&[tr(S::AbScroll)], &mut hk, &mut hn);
        ui.cmdbar(c, o.x + sc, cmd_y, o.w - 2 * sc, &hk[..nk]);
        let (x, w) = (o.x, o.w);
        let y = cb.y.saturating_sub((lh + 4) * sc);
        let by = cmd_y.saturating_sub(4 * sc);
        let h = (by + (lh + 6) * sc).saturating_sub(y);
        // 머리 (9.0.23 3.7.0: 로고 머리)
        let pad = 16 * sc;
        let (hx, hw) = (x + pad, w.saturating_sub(2 * pad));
        let mut ty = y + (lh + 4 + 10) * sc;
        let hh = (2 * lh + lh + 30) * sc;
        rrect(c, hx, ty, hw, hh, 8 * sc, col::HEAD);
        let band = [col::BAD, col::WARN, col::OK, col::ACC];
        let (bw, bx, bby, bh) = (
            5 * sc,
            hx + 18 * sc,
            ty + 14 * sc,
            hh.saturating_sub(28 * sc),
        );
        for (i, b) in band.iter().enumerate() {
            rrect(c, bx + i as u32 * (bw + 3 * sc), bby, bw, bh, 2 * sc, *b);
        }
        let tx = bx + 4 * (bw + 3 * sc) + 14 * sc;
        let tw = c.text_s(
            f,
            tx,
            bby.saturating_sub(2 * sc),
            "X86MSX R",
            rgb(col::TEXT),
            None,
            2 * sc,
        );
        let mut vb = [0u8; 48];
        let mut vo = Out { b: &mut vb, n: 0 };
        vo.s(tr(S::AbVer));
        vo.s(" ");
        vo.s(VERSION);
        let vn = vo.n;
        c.text_s(
            f,
            tx + tw + 14 * sc,
            bby + (2 * lh - lh - 4) * sc,
            core::str::from_utf8(&vb[..vn]).unwrap_or(""),
            rgb(col::MUTED),
            None,
            sc,
        );
        let lim = (hx + hw).saturating_sub(tx + 12 * sc) / sc;
        c.text_s(
            f,
            tx,
            bby + (2 * lh + 2) * sc,
            fit(f, tr(S::AboutText), lim),
            rgb(col::TEXT),
            None,
            sc,
        );
        ty += hh + 12 * sc;
        // 본문 (도움말과 같은 그리기)
        let bottom = by.saturating_sub(8 * sc);
        let tw_px = hw.saturating_sub(14 * sc) / sc;
        if self.wrapped_w != tw_px {
            self.total = wrap(f, self.text, tw_px, self.lines);
            self.wrapped_w = tw_px;
        }
        let n = self.total;
        self.vis = ((bottom.saturating_sub(ty)) / (lh * sc)).max(1) as usize;
        self.scroll = self.scroll.min(n.saturating_sub(self.vis));
        for (k, l) in self.lines[self.scroll..n].iter().take(self.vis).enumerate() {
            let ly = ty + k as u32 * lh * sc;
            let seg = self.text.get(l.a as usize..l.b as usize).unwrap_or("");
            match l.kind {
                Kind::Blank => {}
                Kind::Head => {
                    c.text_s(f, hx, ly, fit(f, seg, tw_px), DIR_TEXT, None, sc);
                }
                Kind::Text | Kind::Bullet | Kind::Cont => {
                    let mut lx = hx;
                    if l.kind != Kind::Text {
                        if l.kind == Kind::Bullet {
                            c.fill_rect(
                                hx + 6 * sc,
                                ly + (lh / 2 - 2) * sc,
                                4 * sc,
                                4 * sc,
                                crate::overlay::SEL_BG,
                            );
                        }
                        lx += INDENT * sc;
                    }
                    draw_tokens(c, f, sc, lx, ly, seg);
                }
            }
        }
        if n > self.vis {
            let track = bottom.saturating_sub(ty);
            let bar = (track * self.vis as u32 / n as u32).max(4 * sc);
            let off = (track - bar) * self.scroll as u32 / (n - self.vis).max(1) as u32;
            c.fill_rect(x + w - 10 * sc, ty + off, 3 * sc, bar, BORDER);
        }
        (x, y, w, h)
    }
}


// made in Kim.T.W. 수정일 : 2026-12-22
//! USB 도구 창 (UI-2, 빠진기능표 U-8): **USB 안전 제거**(9.0.23 `fe_usbeject.inc`)와 **USB 다시 찾기**(F5), **USB 전체 용량 사용**(`usbgrow`) 안내.
//!
//! - 안전 제거: USB 가 여러 대일 수 있어 목록에서 고른다. 부팅 USB(설정·시스템이 있는 USB)는 늘 쓰고 있어 뽑을 수 없다고 알린다. 고른 USB 를 쓰고 있는 것
//!   (하드 이미지·가상 하드 폴더·디스크·카세트)이 있으면 이유를 알리고 제거하지 않는다. 쓰는 것이 없으면 [`ToolHost::eject`] 로 쓴 것을 확정시키고 "뽑아도 됩니다" 로 알린다.
//!   다시 꽂으면 F5(다시 찾기).
//! - 다시 찾기: F5 로 창을 닫으면 `want_rescan` 이 서고 셸이 펌웨어 볼륨 목록을 다시 만든다(넘겨받은 USB 에는 다시 찾기가 없음).
//! - 전체 용량 사용(`usbgrow`, 9.0.23 과 같은 순서): 첫 파티션은 그대로 두고 남은 공간에 새 FAT32 를 만들어 복사·확인한 뒤 MBR 만 바꾼다(`fs::grow`).
//!   이 창은 묻기·진행·끝남만 그리고, 디스크 전체 블록 쓰기는 껍데기(`growio.rs`, 펌웨어 BlockIo — 부팅 USB 를 펌웨어가 쥔 길)가 한다.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::{Canvas, HELP, NOTE, TEXT};
use crate::toolwin::*;

const MAX_V: usize = 16;

/// USB 안전 제거 창
pub struct UsbEject {
    /// F5 를 눌러 닫았다 — 셸이 USB 를 다시 찾는다 (펌웨어 볼륨 목록을 다시 만듦)
    pub want_rescan: bool,
    sel: usize,
    msg: Txt<200>,
    err: bool,
}

impl UsbEject {
    pub fn new(h: &dyn ToolHost) -> Self {
        let mut w = Self {
            want_rescan: false,
            sel: 0,
            msg: Txt::new(),
            err: false,
        };
        // 처음에 뽑을 수 있는 USB 를 가리킨다
        if let Some(i) = (0..h.vol_count().min(MAX_V)).find(|&i| !h.vol_is_boot(i)) {
            w.sel = i;
        }
        w
    }

    fn say(&mut self, s: &str, extra: &str, err: bool) {
        let mut t = Txt::<200>::new();
        t.push(s);
        if !extra.is_empty() {
            t.push(" ").push(extra);
        }
        self.msg = t;
        self.err = err;
    }

    fn eject(&mut self, h: &mut dyn ToolHost) {
        let i = self.sel;
        if i >= h.vol_count() {
            return;
        }
        if h.vol_is_boot(i) {
            self.say(tr(S::UeBoot), "", true);
            return;
        }
        let mut why = Txt::<80>::new();
        if h.vol_in_use(i, &mut why) {
            self.say(tr(S::UeInUse), why.as_str(), true);
            return;
        }
        match h.eject(i) {
            HostRes::Ok => self.say(tr(S::UeOk), "", false),
            _ => self.say(tr(S::UeFail), "", true),
        }
    }
}

impl ToolWin for UsbEject {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::USB
    }
    fn wants_rescan(&self) -> bool {
        self.want_rescan
    }

    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        self.draw_with(c, f, sc, h)
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        let n = h.vol_count().min(MAX_V);
        match code {
            K_ESC => return Flow::Close,
            K_UP if n > 0 => self.sel = (self.sel + n - 1) % n,
            K_DOWN if n > 0 => self.sel = (self.sel + 1) % n,
            K_ENTER => self.eject(h),
            0x3F => {
                // F5 = USB 다시 찾기: 닫고 셸이 한다
                self.want_rescan = true;
                return Flow::Close;
            }
            _ => {}
        }
        if self.sel >= n.max(1) {
            self.sel = 0;
        }
        Flow::Stay
    }
}

impl UsbEject {
    /// 시안(UsbEject) 모양
    fn draw_new(&self, c: &mut Canvas<'_>, h: &dyn ToolHost) {
        let n = h.vol_count().min(MAX_V);
        let msg = (!self.msg.is_empty()).then(|| (self.msg.as_str(), self.err));
        crate::browse_ui::draw_usb(
            c,
            tr(S::UsbEject),
            tr(S::UeNote),
            tr(S::NoUsb),
            n,
            self.sel,
            &|i, put| {
                let mut name = Txt::<100>::new();
                name.push(h.vol_name(i));
                if h.vol_is_boot(i) {
                    name.push("  (boot)");
                }
                let mut why = Txt::<80>::new();
                let ejected = h.vol_ejected(i);
                let busy = !ejected && h.vol_in_use(i, &mut why);
                let tag = if ejected {
                    tr(S::UeRemovable)
                } else if busy {
                    tr(S::UeUsing)
                } else {
                    ""
                };
                put(&crate::browse_ui::UsbRow {
                    name: name.as_str(),
                    tag,
                    boot: h.vol_is_boot(i),
                    busy,
                });
            },
            msg,
            tr(S::UeKeys),
        );
    }

    fn draw_with(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c, h);
            return (0, 0, c.w, c.h);
        }
        let (x, y, w, hh) = frame(c, f, sc, 640, 260, tr(S::UsbEject));
        let inner = w / sc - 24;
        let mut ly = y + (f.height + 10) * sc;
        let lines = wrapped(c, f, sc, x + 12 * sc, ly, inner, tr(S::UeNote), HELP);
        ly += (lines * f.height + 8) * sc;
        let n = h.vol_count().min(MAX_V);
        if n == 0 {
            c.text_s(f, x + 12 * sc, ly, tr(S::NoUsb), ERR_COL, None, sc);
            ly += (f.height + 2) * sc;
        }
        for i in 0..n {
            let mut left = Txt::<100>::new();
            left.push(h.vol_name(i));
            if h.vol_is_boot(i) {
                left.push("  (boot)");
            }
            let mut why = Txt::<80>::new();
            let right = if h.vol_ejected(i) {
                tr(S::UeRemovable)
            } else if h.vol_in_use(i, &mut why) {
                tr(S::UeUsing)
            } else {
                ""
            };
            row(
                c,
                f,
                sc,
                x + 8 * sc,
                ly,
                w - 16 * sc,
                i == self.sel,
                left.as_str(),
                right,
                TEXT,
            );
            ly += f.height * sc;
        }
        ly += 6 * sc;
        if !self.msg.is_empty() {
            c.text_s(
                f,
                x + 12 * sc,
                ly,
                crate::overlay::fit(f, self.msg.as_str(), inner),
                if self.err { ERR_COL } else { NOTE },
                None,
                sc,
            );
        }
        c.text_s(
            f,
            x + 12 * sc,
            y + hh - (f.height + 8) * sc,
            crate::overlay::fit(f, tr(S::UeKeys), inner),
            HELP,
            None,
            sc,
        );
        (x, y, w, hh)
    }
}

/// USB 전체 용량 사용 창 (9.0.23 `draw_grow`): 열 때는 묻기만 하고(Enter 시작), 하는 동안은 닫히지 않으며, 끝나면 Enter 로 다시 시작.
/// 실제 늘리기는 껍데기가 한다(`wants_grow` → 디스크 전체 블록 쓰기). 이 창은 껍데기가 알려 주는 일(`grow_event`)을 그릴 뿐이다.
pub struct UsbGrow {
    /// 0 묻는 중 · 1 하는 중 · 2 끝남 · 3 이미 전체 · 4 실패 · 5 못 하는 USB · 6 다시 시작해야 함 · 7 표 상태 모름 (`GrowView::mode` 와 같음)
    mode: u8,
    started: bool,
    part: u64,
    disk: u64,
    pct: u8,
    stage: u8,
    detail: Txt<200>,
    msg: Txt<120>,
    reboot: bool,
    grow_boot: bool,
    /// 큰 화면의 Enter 가 "다시 켜서 곧장 늘리기"인가 (에뮬레이터가 USB 를 넘겨받은 중)
    via_restart: bool,
    /// 지금 시각(ms): 접시 빛·팔이 움직임 (껍데기가 tick 으로 줌)
    ms: u32,
}

impl UsbGrow {
    pub const fn new() -> Self {
        Self {
            mode: 5,
            started: false,
            part: 0,
            disk: 0,
            pct: 0,
            stage: 0,
            detail: Txt::new(),
            msg: Txt::new(),
            reboot: false,
            grow_boot: false,
            via_restart: false,
            ms: 0,
        }
    }
}

impl Default for UsbGrow {
    fn default() -> Self {
        Self::new()
    }
}

/// 다음 부팅 표시를 남기지 못했을 때의 알림
pub fn grow_boot_failed() -> &'static str {
    match crate::lang::get() {
        0 => "다시 시작 표시를 남기지 못해 늘리기를 시작할 수 없습니다",
        2 => "再起動の印を残せないため拡張を始められません",
        _ => "Cannot mark the next boot, so the expansion cannot start",
    }
}

/// 단계 이름 → 번호 (9.0.23 `nm[]`)
fn stage_of(what: &str) -> u8 {
    ["scan", "list", "format", "FAT", "dirs", "copy", "verify", "mbr"]
        .iter()
        .position(|&n| n == what)
        .map_or(8, |i| i as u8)
}

impl ToolWin for UsbGrow {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::USB
    }
    fn wants_grow(&self) -> bool {
        self.mode == 1 && !self.started
    }

    fn wants_reboot(&self) -> bool {
        self.reboot
    }

    fn wants_grow_boot(&self) -> bool {
        self.grow_boot
    }

    fn grow_boot_starts(&self) -> bool {
        self.via_restart
    }

    /// 파티션 표가 바뀐(바뀌었을 수 있는) 뒤: 닫지 못하고 다시 시작만
    fn locked(&self) -> bool {
        matches!(self.mode, 2 | 7)
    }

    fn tick(&mut self, now_ms: u32) -> bool {
        self.ms = now_ms;
        false
    }

    fn grow_event(&mut self, e: GrowEv<'_>) {
        match e {
            GrowEv::Sizes(Some((p, d))) => {
                (self.part, self.disk) = (p, d);
                // 더 늘릴 것이 없으면 묻지 않고 바로 "이미 전체 크기"
                self.mode = if fs::grow::worth(p / 512, d / 512) { 0 } else { 3 };
            }
            GrowEv::Sizes(None) => self.mode = 5,
            GrowEv::NeedsRestart => self.mode = 6,
            GrowEv::RestartSizes(p, d) => {
                (self.part, self.disk) = (p, d);
                self.mode = if fs::grow::worth(p / 512, d / 512) { 0 } else { 3 };
                self.via_restart = self.mode == 0;
                self.msg = Txt::new();
                if self.via_restart {
                    self.msg.push(match crate::lang::get() {
                        0 => "Enter 를 누르면 PC 가 다시 켜진 뒤 바로 시작합니다. 끝날 때까지 USB 를 뽑지 마세요",
                        2 => "Enter を押すと再起動してすぐ始めます。終わるまで USB を抜かないでください",
                        _ => "Enter restarts the PC and starts right away. Keep the USB plugged in until it finishes",
                    });
                }
            }
            GrowEv::StartNow => {
                if self.mode == 0 {
                    (self.mode, self.pct, self.stage) = (1, 0, 0);
                    self.detail = Txt::new();
                }
            }
            GrowEv::Progress(pct, what) => {
                self.pct = pct.min(100);
                self.stage = stage_of(what).min(7);
            }
            GrowEv::Detail(done, total, path) => {
                self.detail = Txt::new();
                if total > 0 {
                    let mut t = Txt::<16>::new();
                    let _ = core::fmt::Write::write_fmt(&mut t, format_args!("{done}/{total}  "));
                    self.detail.push(t.as_str());
                    // 경로가 길면 뒤쪽(파일 이름 쪽)이 보이게 앞을 자른다
                    let room = 150usize;
                    let mut cut = path.len().saturating_sub(room);
                    while cut < path.len() && !path.is_char_boundary(cut) {
                        cut += 1;
                    }
                    self.detail.push(&path[cut..]);
                }
            }
            GrowEv::End(r) => {
                self.started = true;
                match r {
                    GrowEnd::Done => {
                        self.mode = 2;
                        self.pct = 100;
                    }
                    GrowEnd::Already => self.mode = 3,
                    GrowEnd::Unsure(why) => {
                        self.mode = 7;
                        self.msg = Txt::new();
                        self.msg.push(why);
                    }
                    GrowEnd::Failed(why) => {
                        self.mode = 4;
                        self.msg = Txt::new();
                        self.msg.push(why);
                    }
                }
            }
        }
    }

    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        _h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            crate::browse_ui::draw_grow(
                c,
                &crate::browse_ui::GrowView {
                    mode: self.mode,
                    part: self.part,
                    disk: self.disk,
                    pct: self.pct,
                    stage: self.stage,
                    detail: self.detail.as_str(),
                    msg: self.msg.as_str(),
                    ms: self.ms,
                },
            );
            return (0, 0, c.w, c.h);
        }
        // 새 글꼴이 아직 없을 때(아주 이른 부팅): 글만
        let (x, y, w, h) = frame(c, f, sc, 640, 240, tr(S::UsbGrow));
        let inner = w / sc - 24;
        let ly = y + (f.height + 12) * sc;
        let n = wrapped(c, f, sc, x + 12 * sc, ly, inner, tr(S::GrowExplain), TEXT);
        let ly = ly + (n * f.height + 8) * sc;
        wrapped(c, f, sc, x + 12 * sc, ly, inner, tr(S::GrowWarn), NOTE);
        c.text_s(f, x + 12 * sc, y + h - (f.height + 8) * sc, "Enter / Esc", HELP, None, sc);
        (x, y, w, h)
    }

    fn key(&mut self, code: u8, _h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        match (self.mode, code) {
            // 하는 동안은 닫지 않는다 (이 줄에는 껍데기가 블록을 쓰는 동안 키가 오지 않지만, 혹시 오면 무시)
            (1, _) => Flow::Stay,
            (0, K_ENTER) if self.via_restart => {
                self.grow_boot = true;
                Flow::Close
            }
            (0, K_ENTER) => {
                self.mode = 1;
                self.pct = 0;
                self.stage = 0;
                self.detail = Txt::new();
                Flow::Stay
            }
            (2 | 7, K_ENTER) => {
                self.reboot = true;
                Flow::Close
            }
            (2 | 7, _) => Flow::Stay,
            (6, K_ENTER) => {
                self.grow_boot = true;
                Flow::Close
            }
            (_, K_ESC) => Flow::Close,
            (3..=5, K_ENTER) => Flow::Close,
            _ => Flow::Stay,
        }
    }
}


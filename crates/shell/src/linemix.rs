// made in Kim.T.W. 수정일 : 2026-12-25
//! 세부 믹서 창 — 음원 칩 안의 소리 줄을 하나씩 듣기·끄기·음량 (시안 `세부믹서_시안_20261225`).
//!
//! 화면 아래 팝업이고 MSX 는 계속 돈다. 바뀐 칸만 다시 그린다(`Disp::paint_tiles`): 카드 밖 화소는 건드리지 않는다.
//! 음량·끄기는 설정 파일에 남는다(혼자 듣기는 안 남음). 꺼 둔 음원·이 기종에서 안 나는 음원은 탭이 없다.
//! 창은 기계를 직접 만지지 않는다 — 부르는 쪽이 [`LineMixWin::set_chips`]·[`LineMixWin::feed`] 로 값을 넣고,
//! 키·마우스가 낸 [`Ev::Op`] 를 기계에 넣는다.
//! 키: ←→ 줄 · ↑↓ 음량 ±5 · Tab / Shift+Tab 칩 · `\` 처음 값 · Space·Enter 켜기/끄기 · S 이 줄만 듣기 · A 모두 켜기 · Esc 닫기.

use crate::browse_ui::{ACC, CARD, CHIP, CHIPLINE, DARK, FAINT, LINE, MUTED, OK, ON_ACC, Scale, TEXT, boxed, pick, rect};
use crate::mixwin::meter_db;
use crate::overlay::Canvas;
use crate::status::rrect;
use crate::toolwin::{Ptr, Txt};
use crate::ui_mix::{self as um, FILL};
use crate::uifont::{self, Face};
use core::fmt::Write;
use msx_core::msx::linemix::{LineChip, LineInfo, LineName, LineOp, MAX_CHIPS, MAX_ROWS, Note, Voice, WAVE};

/// 음량 한 칸
const STEP: u8 = 5;
/// 설계 크기와 카드 (1280×800 점)
const UW: u32 = 1280;
const UH: u32 = 800;
const CW: u32 = 1227;
const CH: u32 = 600;
/// 띠: 카드 위에서의 자리·높이·폭·틈
const SY: u32 = 110;
const SH: u32 = 440;
const SW: u32 = 113;
const GAP: u32 = 7;
/// 페이더 (띠 위에서)
const TY: u32 = 175;
const BH: u32 = 200;
/// 켜기 단추 (띠 위에서)
const BY: u32 = 392;
/// 파형 칸 바탕
const SCOPE: [u8; 3] = [0x12, 0x15, 0x31];
/// 파형 눈금: 이 크기가 칸 높이의 절반
const HALF: i32 = 8192;

/// 키·마우스의 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    None,
    /// 기계에 넣을 일
    Op(LineChip, usize, LineOp),
    /// 고른 칩이 바뀜
    Chip,
    Close,
}

/// 화면 자리 (마지막으로 그린 것 — 마우스 맞춤용)
#[derive(Clone, Copy, Default)]
struct Geo {
    /// 탭: (칩 번호, x, 폭)
    tabs: [(u8, u32, u32); 16],
    ntab: usize,
    tab_y: u32,
    tab_h: u32,
    x0: u32,
    sw: u32,
    step: u32,
    y: u32,
    h: u32,
    ty: u32,
    bh: u32,
    by: u32,
}

pub struct LineMixWin {
    chips: [LineChip; MAX_CHIPS],
    /// 칩마다 줄 수
    rows_of: [u8; MAX_CHIPS],
    n: usize,
    pub tab: usize,
    pub sel: usize,
    info: [Option<LineInfo>; MAX_ROWS],
    wave: [[i16; WAVE]; MAX_ROWS],
    peak: [u16; MAX_ROWS],
    /// 계기 0~1000 — 오르면 즉시, 내릴 때 ×7/8
    level: [i32; MAX_ROWS],
    geo: Geo,
    /// 페이더를 누른 채 끄는 줄
    drag: Option<usize>,
}

impl Default for LineMixWin {
    fn default() -> Self {
        Self::new()
    }
}

impl LineMixWin {
    pub fn new() -> Self {
        Self {
            chips: [LineChip::Psg; MAX_CHIPS],
            rows_of: [0; MAX_CHIPS],
            n: 0,
            tab: 0,
            sel: 0,
            info: [None; MAX_ROWS],
            wave: [[0; WAVE]; MAX_ROWS],
            peak: [0; MAX_ROWS],
            level: [0; MAX_ROWS],
            geo: Geo::default(),
            drag: None,
        }
    }

    /// 지금 있는 칩들과 줄 수. 고른 칩이 사라졌으면 처음 칩으로
    pub fn set_chips(&mut self, list: &[LineChip], rows: impl Fn(LineChip) -> usize) {
        let cur = self.chip();
        let n = list.len().min(MAX_CHIPS);
        let same = n == self.n && self.chips[..n] == list[..n];
        if same {
            return;
        }
        self.chips[..n].copy_from_slice(&list[..n]);
        for (d, &c) in self.rows_of.iter_mut().zip(&list[..n]) {
            *d = rows(c).min(MAX_ROWS) as u8;
        }
        self.n = n;
        match cur.and_then(|c| list[..n].iter().position(|&x| x == c)) {
            Some(i) => self.tab = i,
            None => {
                self.tab = 0;
                self.reset_strips();
            }
        }
    }

    /// 고른 칩
    pub fn chip(&self) -> Option<LineChip> {
        (self.tab < self.n).then(|| self.chips[self.tab])
    }

    /// 고른 칩의 줄 수
    pub fn rows(&self) -> usize {
        if self.tab < self.n { usize::from(self.rows_of[self.tab]) } else { 0 }
    }

    fn reset_strips(&mut self) {
        self.sel = 0;
        self.drag = None;
        self.info = [None; MAX_ROWS];
        self.wave = [[0; WAVE]; MAX_ROWS];
        self.peak = [0; MAX_ROWS];
        self.level = [0; MAX_ROWS];
    }

    /// 줄 `r` 의 한 장면 값
    pub fn feed(&mut self, r: usize, info: Option<LineInfo>, wave: &[i16; WAVE], peak: u16) {
        if r >= MAX_ROWS {
            return;
        }
        self.info[r] = info;
        self.wave[r] = *wave;
        self.peak[r] = peak;
        let t = meter_db(u32::from(peak));
        self.level[r] = if t > self.level[r] { t } else { self.level[r] * 7 / 8 };
    }

    /// 조작 뒤 값만 새로 (파형·계기는 그대로)
    pub fn set_info(&mut self, r: usize, info: Option<LineInfo>) {
        if r < MAX_ROWS {
            self.info[r] = info;
        }
    }

    fn goto_tab(&mut self, t: usize) -> Ev {
        if t >= self.n || t == self.tab {
            return Ev::None;
        }
        self.tab = t;
        self.reset_strips();
        Ev::Chip
    }

    fn op(&self, r: usize, op: LineOp) -> Ev {
        match self.chip() {
            Some(c) => Ev::Op(c, r, op),
            None => Ev::None,
        }
    }

    fn vol_op(&self, r: usize, delta: i32) -> Ev {
        match self.info.get(r).copied().flatten() {
            Some(i) if i.adjustable => {
                let v = (i32::from(i.vol) + delta).clamp(0, 100) as u8;
                self.op(r, LineOp::Vol(v))
            }
            _ => Ev::None,
        }
    }

    /// 키 하나 (키 표 번호 = 세트 1, 확장 키는 + 0x80)
    pub fn key(&mut self, code: u8) -> Ev {
        self.key_with(code, false)
    }

    /// Shift 가 눌렸는지까지 (Shift+Tab = 앞 칩)
    pub fn key_with(&mut self, code: u8, shift: bool) -> Ev {
        let rows = self.rows().max(1);
        match code {
            0x01 => Ev::Close,
            0x4B | 0xCB => {
                self.sel = (self.sel + rows - 1) % rows;
                Ev::None
            }
            0x4D | 0xCD => {
                self.sel = (self.sel + 1) % rows;
                Ev::None
            }
            // Tab = 다음 칩, Shift+Tab = 앞 칩
            0x0F if shift => self.goto_tab((self.tab + self.n.max(1) - 1) % self.n.max(1)),
            0x0F => self.goto_tab((self.tab + 1) % self.n.max(1)),
            // ↑↓ = 음량 (믹서 창과 같음)
            0x48 | 0xC8 => self.vol_op(self.sel, i32::from(STEP)),
            0x50 | 0xD0 => self.vol_op(self.sel, -i32::from(STEP)),
            0x2B => self.op(self.sel, LineOp::Vol(100)),
            0x39 | 0x1C | 0x9C => self.op(self.sel, LineOp::Toggle),
            0x1F => self.op(self.sel, LineOp::Solo),
            0x1E => self.op(self.sel, LineOp::AllOn),
            _ => Ev::None,
        }
    }

    /// 마우스·터치패드: 가리키면 그 줄 · 페이더를 누르면 그 음량(끌면 따라감) · 켜기 단추 = 켜기/끄기 · 탭 누르기 = 칩 ·
    /// 휠 = ↑↓ · 오른쪽 단추 = 닫기
    pub fn mouse(&mut self, p: &Ptr) -> Ev {
        if p.press & 2 != 0 {
            return Ev::Close;
        }
        if p.wheel != 0 {
            return self.vol_op(self.sel, p.wheel * i32::from(STEP));
        }
        let g = self.geo;
        let (px, py) = (p.x.max(0) as u32, p.y.max(0) as u32);
        let hit = (0..self.rows()).find(|&r| {
            let x = g.x0 + r as u32 * g.step;
            px >= x && px < x + g.sw && py >= g.y && py < g.y + g.h
        });
        let vol_at = |y: u32| ((g.ty + g.bh).saturating_sub(y.clamp(g.ty, g.ty + g.bh)) * 100 / g.bh.max(1)) as u8;
        if !p.held {
            self.drag = None;
        }
        if p.press & 1 != 0 {
            self.drag = None;
            if py >= g.tab_y && py < g.tab_y + g.tab_h {
                let t = g.tabs[..g.ntab].iter().find(|t| px >= t.1 && px < t.1 + t.2).map(|t| usize::from(t.0));
                return t.map_or(Ev::None, |t| self.goto_tab(t));
            }
            let Some(r) = hit else { return Ev::None };
            self.sel = r;
            if py >= g.ty.saturating_sub(g.bh / 20) && py <= g.ty + g.bh {
                if self.info[r].is_some_and(|i| i.adjustable) {
                    self.drag = Some(r);
                    return self.op(r, LineOp::Vol(vol_at(py)));
                }
            } else if py >= g.by {
                return self.op(r, LineOp::Toggle);
            }
        } else if let Some(r) = self.drag {
            if p.moved {
                return self.op(r, LineOp::Vol(vol_at(py)));
            }
        } else if p.moved
            && let Some(r) = hit
        {
            self.sel = r;
        }
        Ev::None
    }

    /// 화면 아래 카드. 돌려주는 값 = 그림자까지의 자리 `(x, y, 폭, 높이)`
    pub fn draw(&mut self, c: &mut Canvas<'_>) -> (u32, u32, u32, u32) {
        let k = Scale::fit(c.w, c.h, UW, UH);
        let p = |v: u32| k.p(v);
        let (w, h) = (p(CW).min(c.w), p(CH).min(c.h));
        let x = (c.w - w) / 2;
        let y = c.h.saturating_sub(h + p(20));
        rrect(c, x + p(6), y + p(9), w, h, p(20), [0x10, 0x12, 0x2c]);
        boxed(c, x, y, w, h, p(20), k.line(), LINE, CARD);
        // 머리: 색 막대 네 개 + 제목 + 설명
        for (i, col) in [[0xff, 0x5a, 0x5f], [0xff, 0xd2, 0x3f], [0x46, 0xe3, 0x9a], [0x4b, 0x8b, 0xff]].into_iter().enumerate() {
            rrect(c, x + p(21 + i as u32 * 6), y + p(16), p(4).max(1), p(34), p(2), col);
        }
        let title = pick("세부 믹서", "Detail Mixer", "詳細ミキサー");
        uifont::draw(c, Face::Bold, x + p(58), y + p(13), p(24), title, p(19), TEXT, p(400));
        let sub = pick("음원 칩 안의 소리 줄을 하나씩 — 듣기·끄기·음량", "Each voice inside a sound chip — solo, mute, volume", "音源チップ内の音を一つずつ — 試聴・消音・音量");
        uifont::draw(c, Face::Regular, x + p(58), y + p(38), p(18), sub, p(13), MUTED, p(700));
        self.draw_tabs(c, k, x, y + p(67), w);
        // 띠
        let rows = self.rows() as u32;
        let (area, gap) = (w.saturating_sub(p(32)), p(GAP));
        let sw = area.saturating_sub(gap * rows.saturating_sub(1)).checked_div(rows).map_or(p(SW), |each| each.min(p(SW)));
        let used = if rows == 0 { 0 } else { sw * rows + gap * (rows - 1) };
        let full = p(SW) * 10 + gap * 9; // 열 줄 폭 — 줄이 적어도 왼쪽부터
        let x0 = x + w.saturating_sub(full.max(used)) / 2;
        let sy = y + p(SY);
        let g = &mut self.geo;
        (g.x0, g.sw, g.step, g.y, g.h, g.ty, g.bh, g.by) = (x0, sw, sw + gap, sy, p(SH), sy + p(TY), p(BH), sy + p(BY));
        for r in 0..rows as usize {
            self.draw_strip(c, k, x0 + r as u32 * (sw + gap), sy, sw, r);
        }
        if self.n == 0 {
            let none = pick("지금 소리를 내는 음원이 없습니다", "No sound source is on", "鳴る音源がありません");
            um::center(c, Face::Regular, x, sy + p(SH / 2 - 20), w, p(30), none, p(15), MUTED);
        }
        draw_footer(c, k, x, y + p(CH - 38), w);
        (x, y, (w + p(6)).min(c.w - x), (h + p(9)).min(c.h - y))
    }

    fn draw_tabs(&mut self, c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32) {
        let p = |v: u32| k.p(v);
        let hint = pick("Tab / Shift+Tab 칩 바꾸기", "Tab / Shift+Tab chip", "Tab / Shift+Tab チップ");
        let hw = uifont::width(Face::Regular, hint, p(13));
        uifont::draw(c, Face::Regular, x + w.saturating_sub(hw + p(21)), y, p(30), hint, p(13), MUTED, hw + p(2));
        let room = w.saturating_sub(hw + p(21 + 21 + 16));
        let width = |i: usize| {
            let mut name = Txt::<32>::new();
            self.tab_name(i, &mut name);
            let mut count = Txt::<16>::new();
            count_text(self.chips[i], usize::from(self.rows_of[i]), &mut count);
            uifont::width(Face::Bold, name.as_str(), p(14)) + uifont::width(Face::Regular, count.as_str(), p(12)) + p(34)
        };
        // 다 안 들어가면 고른 칩이 보이는 데까지 앞을 밀어냄
        let mut first = 0;
        while first < self.tab && (first..=self.tab).map(|i| width(i) + p(8)).sum::<u32>() > room {
            first += 1;
        }
        let mut tx = x + p(21);
        let (mut ntab, mut tabs) = (0, [(0u8, 0u32, 0u32); 16]);
        for i in first..self.n {
            let tw = width(i);
            if ntab == tabs.len() || tx + tw > x + p(21) + room {
                break;
            }
            let on = i == self.tab;
            boxed(c, tx, y, tw, p(30), p(9), k.line(), if on { ACC } else { CHIPLINE }, if on { ACC } else { CHIP });
            let mut name = Txt::<32>::new();
            self.tab_name(i, &mut name);
            let mut count = Txt::<16>::new();
            count_text(self.chips[i], usize::from(self.rows_of[i]), &mut count);
            let nw = uifont::width(Face::Bold, name.as_str(), p(14));
            uifont::draw(c, Face::Bold, tx + p(12), y, p(30), name.as_str(), p(14), if on { ON_ACC } else { TEXT }, nw + p(2));
            uifont::draw(c, Face::Regular, tx + p(22) + nw, y, p(30), count.as_str(), p(12), if on { ON_ACC } else { MUTED }, tw);
            tabs[ntab] = (i as u8, tx, tw);
            ntab += 1;
            tx += tw + p(8);
        }
        let g = &mut self.geo;
        (g.tabs, g.ntab, g.tab_y, g.tab_h) = (tabs, ntab, y, p(30));
    }

    /// 탭 이름: 같은 종류가 둘 이상이면 차례 번호
    fn tab_name(&self, i: usize, out: &mut Txt<32>) {
        use LineChip as C;
        let c = self.chips[i];
        let same = |a: LineChip| core::mem::discriminant(&a) == core::mem::discriminant(&c);
        let total = self.chips[..self.n].iter().filter(|&&a| same(a)).count();
        let nth = self.chips[..i].iter().filter(|&&a| same(a)).count() + 1;
        let y8 = self.chips[..self.n].contains(&C::Y8Scc);
        let name = match c {
            C::Psg => "PSG",
            C::DualPsg => "Dual PSG",
            C::CartPsg(_) => "PSG+",
            C::Sn => "SN76489",
            C::Y8Ssg => "SSG (Y8960)",
            C::Opll => "MSX-MUSIC",
            C::Y8Opll => "OPLL-EX",
            C::Ma(0) => "MSX-AUDIO",
            C::Ma(_) => "MSX-AUDIO 2",
            C::Y8Opl => "OPL2",
            C::Sfg(_) => "SFG OPM",
            C::Y8Opm => "OPM",
            C::Scc(_) => "SCC",
            C::Y8Scc if total == 1 && self.chips[..self.n].iter().any(|a| matches!(a, C::Scc(_))) => "SCC (Y8960)",
            C::Y8Scc => "SCC",
            C::Y8Pcm => "ADPCM·PCM",
            C::Pcm if y8 => "turbo R PCM",
            C::Pcm => "PCM",
            C::MoonFm(0) => "MoonSound FM 1-9",
            C::MoonFm(_) => "MoonSound FM 10-18",
            C::MoonWave(0) => pick("MoonSound 웨이브 1-12", "MoonSound Wave 1-12", "MoonSound ウェーブ1-12"),
            C::MoonWave(_) => pick("MoonSound 웨이브 13-24", "MoonSound Wave 13-24", "MoonSound ウェーブ13-24"),
            C::Makoto => "Makoto",
            C::TownsFm => "FM Towns FM",
            C::TownsPcm => "FM Towns PCM",
            C::Midi(0) => "MIDI 1-8",
            C::Midi(_) => "MIDI 9-16",
        };
        let _ = out.write_str(name);
        if total > 1 && !paged(c) {
            let _ = write!(out, " {nth}");
        }
    }

    fn draw_strip(&self, c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, sw: u32, r: usize) {
        let p = |v: u32| k.p(v);
        let sel = r == self.sel;
        um::strip(c, k, x, y, sw, p(SH), sel);
        let Some(i) = self.info[r] else { return };
        let off = !i.on;
        let mid = x + sw / 2;
        let inner = sw.saturating_sub(p(8));
        let mut name = Txt::<16>::new();
        line_name(i.name, &mut name);
        um::center(c, Face::Bold, x + p(4), y + p(10), inner, p(24), name.as_str(), p(15), if off { MUTED } else { TEXT });
        let mut voice = Txt::<48>::new();
        voice_text(i.voice, &mut voice);
        um::center(c, Face::Regular, x + p(4), y + p(33), inner, p(18), voice.as_str(), p(12), if i.adjustable { MUTED } else { FAINT });
        // 파형
        let (wx, wy, ww, wh) = (x + p(9), y + p(56), sw.saturating_sub(p(18)), p(46));
        rrect(c, wx, wy, ww, wh, p(6), SCOPE);
        if matches!(i.name, LineName::Midi(_)) {
            // 안의 MIDI 음원은 음원 속에서 섞여 채널마다의 파형이 없음
            um::center(c, Face::Regular, wx, wy, ww, wh, pick("파형 없음", "no wave", "波形なし"), p(12), FAINT);
        } else {
            scope(c, k, wx + p(5), wy + p(3), ww.saturating_sub(p(10)), wh.saturating_sub(p(6)), &self.wave[r], self.peak[r] > 0 && !off);
        }
        // 음이름
        let mut note = Txt::<24>::new();
        let shown = if i.voice == Voice::Pcm && self.peak[r] > 0 { Note::Play } else { i.note };
        note_text(shown, &mut note);
        um::center(c, Face::Bold, x + p(4), y + p(108), inner, p(22), note.as_str(), p(14), if off || shown == Note::Off { MUTED } else { ACC });
        // 음량 알약
        let pw = p(53).min(inner);
        let px = mid - pw / 2;
        boxed(c, px, y + p(134), pw, p(24), p(12), k.line(), if sel && i.adjustable { ACC } else { LINE }, DARK);
        let mut v = Txt::<8>::new();
        let _ = write!(v, "{}", i.vol);
        um::center(c, Face::Mono, px, y + p(134), pw, p(24), v.as_str(), p(12), if off || !i.adjustable { MUTED } else { TEXT });
        um::fader(c, k, mid.saturating_sub(p(9)), y + p(TY), p(BH), i.vol, off || !i.adjustable, if sel { ACC } else { FILL }, if sel { ACC } else { TEXT });
        um::meter(c, k, mid + p(18), y + p(TY + 4), p(BH - 4), if off { 0 } else { self.level[r].max(0) as u32 });
        // 켜기 단추
        let bw = p(93).min(sw.saturating_sub(p(12)));
        let (bx, by, bh) = (mid - bw / 2, y + p(BY), p(33));
        let bg = if sel { um::STRIPSEL } else { DARK };
        // 조절할 수 없는 줄(4연산자의 둘째 자리·받는 음원이 없는 MIDI 채널)은 단추도 흐리게 — 누를 수 있는 것처럼 보이지 않게
        let border = if !i.adjustable { LINE } else if off { CHIPLINE } else { OK };
        boxed(c, bx, by, bw, bh, p(10), k.line(), border, bg);
        let text = if off { "OFF" } else { "ON" };
        let col = if !i.adjustable { FAINT } else if off { MUTED } else { OK };
        let tw = uifont::width(Face::Bold, text, p(13));
        let sx = bx + bw.saturating_sub(p(13) + tw) / 2;
        rrect(c, sx, by + (bh - p(7)) / 2, p(7), p(7), p(4), col);
        uifont::draw(c, Face::Bold, sx + p(13), by, bh, text, p(13), col, tw + p(2));
    }
}

/// 파형: 오르는 평균 교차에서 시작해 64 칸. 소리가 없으면 가운데 선
#[allow(clippy::too_many_arguments)]
fn scope(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32, h: u32, wave: &[i16; WAVE], live: bool) {
    let mid = y + h / 2;
    if !live || w < 2 {
        rect(c, x, mid, w, k.line(), LINE);
        return;
    }
    const SHOW: usize = 64;
    let mean = wave.iter().map(|&v| i32::from(v)).sum::<i32>() / WAVE as i32;
    let start = (1..WAVE - SHOW).find(|&i| i32::from(wave[i - 1]) < mean && i32::from(wave[i]) >= mean).unwrap_or(0);
    let half = (h / 2) as i32;
    let at = |dx: u32| {
        let i = start + dx as usize * (SHOW - 1) / (w - 1) as usize;
        let d = ((i32::from(wave[i]) - mean) * half / HALF).clamp(-half, half);
        (mid as i32 - d).max(0) as u32
    };
    let t = k.p(2).max(1);
    let mut prev = at(0);
    for dx in 0..w {
        let v = at(dx);
        rect(c, x + dx, prev.min(v), 1, prev.abs_diff(v) + t, OK);
        prev = v;
    }
}

/// 아래 키 안내
fn draw_footer(c: &mut Canvas<'_>, k: Scale, x: u32, y: u32, w: u32) {
    let p = |v: u32| k.p(v);
    rect(c, x + k.line(), y, w.saturating_sub(2 * k.line()), k.line(), LINE);
    let won = if crate::lang::get() == 0 && uifont::width(Face::Bold, "₩", 16) > 0 { "₩" } else { "\\" };
    let hints = [
        (won, pick("처음 값", "default", "初期値")),
        ("Space", pick("켜기/끄기", "on/off", "オン/オフ")),
        ("S", pick("이 줄만 듣기", "solo", "この音だけ")),
        ("A", pick("모두 켜기", "all on", "全部オン")),
        ("Esc", pick("닫기", "close", "閉じる")),
    ];
    let mut tx = x + p(18);
    let ky = y + p(8);
    for (key, label) in hints {
        let kw = (uifont::width(Face::Bold, key, p(12)) + p(20)).max(p(28));
        boxed(c, tx, ky, kw, p(24), p(6), k.line(), CHIPLINE, CHIP);
        um::center(c, Face::Bold, tx, ky, kw, p(24), key, p(12), TEXT);
        let lw = uifont::width(Face::Regular, label, p(13));
        uifont::draw(c, Face::Regular, tx + kw + p(8), ky, p(24), label, p(13), MUTED, lw + p(2));
        tx += kw + p(8) + lw + p(22);
    }
}

fn count_text(c: LineChip, rows: usize, out: &mut Txt<16>) {
    use LineChip as C;
    if matches!(c, C::Opll | C::Y8Opll | C::Y8Opl | C::Ma(_)) {
        let _ = out.write_str(pick("9+리듬", "9+rhythm", "9+リズム"));
    } else if !paged(c) {
        let _ = write!(out, "{rows}");
    }
}

/// 이름에 줄 범위가 든 탭 (번호·줄 수를 따로 안 붙임)
fn paged(c: LineChip) -> bool {
    matches!(c, LineChip::MoonFm(_) | LineChip::MoonWave(_) | LineChip::Midi(_))
}

fn line_name(n: LineName, out: &mut Txt<16>) {
    let _ = match n {
        LineName::Psg(i) => write!(out, "PSG {}", i + 1),
        LineName::Ssg(i) => write!(out, "SSG {}", i + 1),
        LineName::Tone(i) => write!(out, "{} {}", pick("톤", "Tone", "トーン"), i + 1),
        LineName::Noise => out.write_str(pick("잡음", "Noise", "ノイズ")),
        LineName::Scc(i) => write!(out, "SCC {}", i + 1),
        LineName::Fm(i) => write!(out, "FM {}", i + 1),
        LineName::Rhythm => out.write_str(pick("리듬", "Rhythm", "リズム")),
        LineName::Adpcm => out.write_str("ADPCM"),
        LineName::Pcm => out.write_str("PCM"),
        LineName::Dac => out.write_str("DAC"),
        LineName::Wave(i) => write!(out, "{} {}", pick("웨이브", "Wave", "波"), i + 1),
        LineName::PcmCh(i) => write!(out, "PCM {}", i + 1),
        LineName::Midi(i) => write!(out, "CH {}", i + 1),
    };
}

fn voice_text(v: Voice, out: &mut Txt<48>) {
    let inst = |i: u8| {
        match i & 15 {
            0 => pick("사용자 음색", "User", "ユーザー"),
            1 => pick("바이올린", "Violin", "バイオリン"),
            2 => pick("기타", "Guitar", "ギター"),
            3 => pick("피아노", "Piano", "ピアノ"),
            4 => pick("플루트", "Flute", "フルート"),
            5 => pick("클라리넷", "Clarinet", "クラリネット"),
            6 => pick("오보에", "Oboe", "オーボエ"),
            7 => pick("트럼펫", "Trumpet", "トランペット"),
            8 => pick("오르간", "Organ", "オルガン"),
            9 => pick("호른", "Horn", "ホルン"),
            10 => pick("신시", "Synth", "シンセ"),
            11 => pick("하프시코드", "Harpsichord", "ハープシコード"),
            12 => pick("비브라폰", "Vibraphone", "ビブラフォン"),
            13 => pick("신시 베이스", "Synth Bass", "シンセベース"),
            14 => pick("우드 베이스", "Wood Bass", "ウッドベース"),
            _ => pick("일렉 기타", "E. Guitar", "エレキギター"),
        }
    };
    let _ = match v {
        Voice::None => Ok(()),
        Voice::Tone => out.write_str(pick("톤", "Tone", "トーン")),
        Voice::Noise => out.write_str(pick("잡음", "Noise", "ノイズ")),
        Voice::ToneNoise => out.write_str(pick("톤+잡음", "Tone+Noise", "トーン+ノイズ")),
        Voice::Envelope => out.write_str(pick("엔벨로프", "Envelope", "エンベロープ")),
        Voice::Wave => out.write_str(pick("파형", "Wave", "波形")),
        Voice::Inst(i) => out.write_str(inst(i)),
        Voice::Bank(b, i) => write!(out, "{} {b}-{i}", pick("음색", "Voice", "音色")),
        Voice::Rhythm => out.write_str("BD SD HH"),
        Voice::Fm(0) => out.write_str("FM"),
        Voice::Fm(_) => out.write_str(pick("더하기", "Additive", "加算")),
        Voice::Alg(a) => write!(out, "{} {a}", pick("알고", "Alg", "アルゴ")),
        Voice::Adpcm => out.write_str(pick("샘플", "Sample", "サンプル")),
        Voice::Pcm => out.write_str("DAC"),
        Voice::Sample(n) => write!(out, "{} {n}", pick("샘플", "Sample", "サンプル")),
        Voice::Program(n) => write!(out, "{} {}", pick("음색", "Voice", "音色"), u16::from(n) + 1),
        Voice::Percussion => out.write_str(pick("타악", "Drums", "打楽器")),
        Voice::Pair => out.write_str(pick("4-op 짝", "4-op pair", "4-op ペア")),
        Voice::NotHeard => out.write_str(pick("받지 않음", "not received", "受信なし")),
    };
}

fn note_text(n: Note, out: &mut Txt<24>) {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let _ = match n {
        Note::Off => out.write_str("—"),
        Note::Midi(m) => write!(out, "{}{}", NAMES[usize::from(m % 12)], i32::from(m / 12) - 1),
        Note::Noise => out.write_str(pick("잡음", "Noise", "ノイズ")),
        Note::Play => out.write_str(pick("재생", "Play", "再生")),
        Note::Perc => out.write_str(pick("타악", "Drum", "打楽器")),
        Note::Drums(bits) => {
            // 비트 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH — 칸이 좁아 둘까지
            let mut n = 0;
            for (i, d) in ["BD", "SD", "TOM", "CYM", "HH"].into_iter().enumerate() {
                if bits >> i & 1 != 0 && n < 2 {
                    let _ = write!(out, "{}{d}", if n > 0 { " " } else { "" });
                    n += 1;
                }
            }
            Ok(())
        }
    };
}


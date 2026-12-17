// made in Kim.T.W. 수정일 : 2026-12-04
//! 프린터 창 (UI-2, 9.0.23 `fe_prn.inc`·`fe_prnview.inc`·`fe_basic.inc` — 빠진기능표 U-12).
//!
//! - [`to_text`]: 인쇄 바이트 → 텍스트(.txt): ESC + 한 바이트(글꼴·줄 간격 명령)와 CR 은 버리고, LF·FF 는 CR LF, TAB·0x20 이상은 그대로 (9.0.23 `prn_flush`).
//! - [`save_job`]: 인쇄 내용을 USB `Printer/PRN_####.txt|.prn` 중 없는 첫 이름에 쓴다(없는 폴더는 길이 만듦). 쓰기가 안 되면 이유를 돌려준다.
//! - [`save_basic`]: BASIC 프로그램 글을 `BASIC/BASIC_####.txt` 에 쓴다 (`basictxt` 로 바꾼 것, 9.0.23 `bas_save_to` 의 자동 이름 꼴).
//! - [`PrnView`]: 인쇄한 용지 보기 — 아직 저장 전인 인쇄 내용을 쪽(FF)별 글로 보여 주고 스크롤한다(9.0.23 은 종이 그림으로 그림; 여기는 글 미리보기).
//!   키: ↑/↓·PgUp/PgDn·Home/End 스크롤 · ←/→ 앞·뒤 쪽 · Esc/Enter 닫기.
//!   한계: 그림(.png)으로 저장·확대/축소·한글 모아쓰기 토글은 이 창에 없다.

use crate::browse_ui::{DARK, LINE, OK, Scale, bar, frame as card, keys, rect};
use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::{Canvas, HELP, NOTE, TEXT};
use crate::status;
use crate::toolwin::*;
use crate::uifont::{self, Face};

/// 인쇄 바이트를 텍스트로 (9.0.23 `prn_flush` 의 텍스트 모드). 쓴 바이트 수. `out` 이 모자라면 모자란 곳에서 멈춘다
pub fn to_text(raw: &[u8], out: &mut [u8]) -> usize {
    let mut k = 0usize;
    let mut i = 0usize;
    while i < raw.len() && k + 2 < out.len() {
        let c = raw[i];
        i += 1;
        match c {
            0x1B => i += 1, // ESC + 한 바이트
            0x0D => {}
            0x0A | 0x0C => {
                out[k] = 13;
                out[k + 1] = 10;
                k += 2;
            }
            0x09 | 0x20.. => {
                out[k] = c;
                k += 1;
            }
            _ => {}
        }
    }
    k
}

/// 인쇄 바이트가 몇 쪽인가 (9.0.23 `pv_count_pages` 의 어림): FF 로 쪽이 바뀌고, 한 쪽이 66 줄을 넘으면 다음 쪽. 내용이 없으면 0
pub fn count_pages(raw: &[u8]) -> usize {
    let (mut pages, mut lines, mut any) = (0usize, 0usize, false);
    let mut i = 0usize;
    while i < raw.len() {
        let c = raw[i];
        i += 1;
        match c {
            0x1B => i += 1,
            0x0A => {
                any = true;
                lines += 1;
                if lines >= 66 {
                    pages += 1;
                    lines = 0;
                    any = false;
                }
            }
            0x0C => {
                if any || lines > 0 {
                    pages += 1;
                }
                lines = 0;
                any = false;
            }
            0x0D | 0..=8 | 11 | 14..=31 => {}
            _ => any = true,
        }
    }
    pages + usize::from(any)
}

/// `dir/PREFIX0001.ext` … 중 없는 첫 이름에 `data` 를 쓴다. 부팅 볼륨(0 번)에 쓴다. 돌려주는 것 = 쓴 이름
fn save_next(
    h: &mut dyn ToolHost,
    dir: &str,
    prefix: &str,
    ext: &str,
    data: &[u8],
) -> Result<Txt<64>, HostRes> {
    h.vol_select(0);
    if !h.can_write() {
        return Err(HostRes::ReadOnly);
    }
    for k in 1..10000u32 {
        let mut name = Txt::<40>::new();
        name.push(prefix);
        let mut d = [b'0'; 4];
        let mut v = k;
        for slot in d.iter_mut().rev() {
            *slot = b'0' + (v % 10) as u8;
            v /= 10;
        }
        name.push(core::str::from_utf8(&d).unwrap_or("0000"))
            .push(ext);
        let mut buf = [0u8; io_svc::PATH_MAX];
        let Some(n) = crate::menu::join(dir, name.as_str(), &mut buf) else {
            return Err(HostRes::Fail);
        };
        let Ok(path) = core::str::from_utf8(&buf[..n]) else {
            return Err(HostRes::Fail);
        };
        if h.size(path).is_none() {
            return match h.write_all(path, data) {
                HostRes::Ok => Ok(Txt::from(name.as_str())),
                r => Err(r),
            };
        }
    }
    Err(HostRes::Fail)
}

/// 인쇄 내용을 저장한다. `text` 면 [`to_text`] 로 바꿔 `.txt`, 아니면 받은 그대로 `.prn`. `work` = 텍스트로 바꿀 자리(`raw` 의 두 배 이상)
pub fn save_job(
    h: &mut dyn ToolHost,
    raw: &[u8],
    text: bool,
    work: &mut [u8],
) -> Result<Txt<64>, HostRes> {
    if text {
        let n = to_text(raw, work);
        save_next(h, "Printer", "PRN_", ".txt", &work[..n])
    } else {
        save_next(h, "Printer", "PRN_", ".prn", raw)
    }
}

/// BASIC 프로그램 글을 저장한다 (`BASIC/BASIC_0001.txt` …)
pub fn save_basic(h: &mut dyn ToolHost, text: &[u8]) -> Result<Txt<64>, HostRes> {
    save_next(h, "BASIC", "BASIC_", ".txt", text)
}

/// 저장 결과를 알림 글로: 성공이면 (저장했습니다: 이름), 아니면 (실패 문구: 이유)
pub fn result_text(ok_s: S, fail_s: S, r: &Result<Txt<64>, HostRes>) -> Txt<400> {
    let mut t = Txt::new();
    match r {
        Ok(n) => {
            t.push(tr(ok_s)).push(" ").push(n.as_str());
        }
        Err(e) => {
            t.push(tr(fail_s));
            let why = match e {
                HostRes::ReadOnly => Some(S::SaveFailReadOnly),
                HostRes::NoSpace => Some(S::SaveFailNoSpace),
                HostRes::NoFolder => Some(S::SaveFailNoFolder),
                _ => None,
            };
            if let Some(w) = why {
                t.push(" - ").push(tr(w));
            }
        }
    }
    t
}

const SNAP_MAX: usize = 60 << 10;
const COLS: usize = 80;
/// 용지 · 구멍 띠 · 접는 선 · 잉크 색 (시안)
const PAPER: [u8; 3] = [0xf6, 0xf4, 0xec];
const BAND: [u8; 3] = [0xe9, 0xe6, 0xda];
const CREASE: [u8; 3] = [0xc8, 0xc4, 0xb4];
const INK_ON_PAPER: [u8; 3] = [0x22, 0x25, 0x2e];

/// 인쇄 미리보기 창: 인쇄 바이트의 한 순간 복사
pub struct PrnView {
    text: [u8; SNAP_MAX * 2],
    n: usize,
    /// 줄 시작 위치와 길이
    lines: [(u32, u16); 3000],
    nl: usize,
    /// 줄마다 쪽 번호 (0부터)
    page_of: [u8; 3000],
    pages: usize,
    top: usize,
    /// 아직 저장 전인가 (인쇄 중 표시)
    pub live: bool,
}

impl PrnView {
    pub fn new(raw: &[u8], live: bool) -> Self {
        let mut v = Self {
            text: [0; SNAP_MAX * 2],
            n: 0,
            lines: [(0, 0); 3000],
            nl: 0,
            page_of: [0; 3000],
            pages: 1,
            top: 0,
            live,
        };
        // 줄 나누기: LF 줄 바꿈, FF 쪽 바꿈, 80 칸을 넘으면 접음. 인쇄 가능한 ASCII 만(그 밖은 ?)
        let mut cur = Txt::<COLS>::new();
        let mut page = 0u8;
        let mut i = 0usize;
        let flush = |v: &mut PrnView, cur: &mut Txt<COLS>, page: u8| {
            if v.nl < v.lines.len() && v.n + cur.len() <= v.text.len() {
                let start = v.n;
                v.text[start..start + cur.len()].copy_from_slice(cur.as_str().as_bytes());
                v.lines[v.nl] = (start as u32, cur.len() as u16);
                v.page_of[v.nl] = page;
                v.nl += 1;
                v.n += cur.len();
            }
            cur.clear();
        };
        while i < raw.len() {
            let c = raw[i];
            i += 1;
            match c {
                0x1B => i += 1,
                0x0D => {}
                0x0A => flush(&mut v, &mut cur, page),
                0x0C => {
                    if !cur.is_empty() {
                        flush(&mut v, &mut cur, page);
                    }
                    page = page.saturating_add(1);
                }
                0x09 => {
                    let pad = 8 - cur.len() % 8;
                    for _ in 0..pad {
                        cur.push(" ");
                    }
                }
                0x20..=0x7E => {
                    let mut b = [0u8; 4];
                    cur.push((c as char).encode_utf8(&mut b));
                }
                0x80.. => {
                    cur.push("?");
                }
                _ => {}
            }
            if cur.len() >= COLS {
                flush(&mut v, &mut cur, page);
            }
        }
        if !cur.is_empty() {
            flush(&mut v, &mut cur, page);
        }
        v.pages = usize::from(page) + 1;
        v
    }

    fn line(&self, i: usize) -> &str {
        let (s, l) = self.lines[i];
        core::str::from_utf8(&self.text[s as usize..s as usize + usize::from(l)]).unwrap_or("")
    }

    /// 쪽 번호 `pg` 의 첫 줄
    fn page_start(&self, pg: usize) -> usize {
        (0..self.nl)
            .find(|&i| usize::from(self.page_of[i]) >= pg)
            .unwrap_or(self.nl.saturating_sub(1))
    }

    /// 새 모양 (시안 `PrnView.dc.html`): 양옆에 트랙터 구멍이 있는 연속 용지
    fn draw_new(&self, c: &mut Canvas<'_>) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        let mut chip = Txt::<120>::new();
        chip.num((self.cur_page() + 1) as u64)
            .push(" / ")
            .num(self.pages as u64)
            .push(tr(S::PvPage));
        let mut hs = [("", ""); 12];
        let n = keys(tr(S::PvKeys2), &mut hs);
        let fr = card(c, k, 980, 772, tr(S::PvTitle), "", chip.as_str(), &hs[..n]);
        let foot = if self.live { p(34) } else { 0 };
        let (ix, iw) = (fr.x + t, fr.w - 2 * t);
        let (top, bottom) = (fr.body_y + t, fr.cmd_y.saturating_sub(foot));
        rect(c, ix, top, iw, bottom.saturating_sub(top), DARK);
        if self.live {
            rect(c, ix, bottom, iw, t, LINE);
            uifont::draw(
                c,
                Face::Regular,
                fr.x + p(19),
                bottom,
                foot,
                tr(S::PvLive),
                p(12),
                OK,
                iw.saturating_sub(p(36)),
            );
        }
        let pw = p(720).min(iw);
        let (px, py) = (fr.x + (fr.w - pw) / 2, top + p(22));
        let ph = bottom.saturating_sub(py);
        rect(c, px, py, pw, ph, PAPER);
        // 트랙터 구멍 띠와 접는 선
        let band = p(48);
        for bx in [px, px + pw - band] {
            rect(c, bx, py, band, ph, BAND);
            let mut hy = py + p(14);
            while hy + p(12) <= py + ph {
                status::rrect(c, bx + (band - p(12)) / 2, hy, p(12), p(12), p(6), DARK);
                hy += p(34);
            }
        }
        for dx in [px + band, px + pw - band - t] {
            let mut dy = py;
            while dy < py + ph {
                rect(c, dx, dy, t, p(4).min(py + ph - dy), CREASE);
                dy += p(8).max(1);
            }
        }
        let (tx, ty, lh) = (px + p(70), py + p(24), p(22).max(1));
        let tmax = pw.saturating_sub(p(70 + 52));
        if self.nl == 0 {
            uifont::draw(
                c,
                Face::Regular,
                tx,
                ty,
                lh,
                tr(S::PrnNone),
                p(13),
                INK_ON_PAPER,
                tmax,
            );
        }
        let vis = (ph.saturating_sub(p(32)) / lh) as usize;
        for (row, i) in (self.top..self.nl).take(vis).enumerate() {
            let y = ty + row as u32 * lh;
            // 쪽 경계
            if i > 0 && self.page_of[i] != self.page_of[i - 1] {
                let mut dx = px + band;
                while dx < px + pw - band {
                    rect(
                        c,
                        dx,
                        y.saturating_sub(p(2)),
                        p(7).min(px + pw - band - dx),
                        p(2).max(1),
                        CREASE,
                    );
                    dx += p(12).max(1);
                }
            }
            uifont::draw(
                c,
                Face::Mono,
                tx,
                y,
                lh,
                self.line(i),
                p(12),
                INK_ON_PAPER,
                tmax,
            );
        }
        bar(
            c,
            k,
            fr.x + fr.w - p(26),
            top + p(20),
            bottom.saturating_sub(top + p(40)),
            self.top.min(self.nl.saturating_sub(vis)),
            vis,
            self.nl,
        );
    }

    fn cur_page(&self) -> usize {
        usize::from(self.page_of.get(self.top).copied().unwrap_or(0))
    }
}

impl ToolWin for PrnView {
    fn draw(
        &mut self,
        c: &mut Canvas<'_>,
        f: &Font,
        sc: u32,
        _h: &dyn ToolHost,
    ) -> (u32, u32, u32, u32) {
        if crate::uifont::ready() {
            self.draw_new(c);
            return (0, 0, c.w, c.h);
        }
        let (x, y, w, h) = frame(c, f, sc, 700, 460, tr(S::PvTitle));
        let pad = 12 * sc;
        let mut head = Txt::<120>::new();
        head.num((self.cur_page() + 1) as u64)
            .push(" / ")
            .num(self.pages as u64)
            .push(tr(S::PvPage));
        if self.live {
            head.push("   ").push(tr(S::PvLive));
        }
        c.text_s(
            f,
            x + pad,
            y + (f.height + 8) * sc,
            head.as_str(),
            NOTE,
            None,
            sc,
        );
        let top_y = y + (2 * f.height + 14) * sc;
        let bottom = y + h - (2 * f.height + 8) * sc;
        let vis = ((bottom - top_y) / (f.height * sc)).max(1) as usize;
        // 종이 바탕
        c.fill_rect(
            x + 8 * sc,
            top_y - 2 * sc,
            w - 16 * sc,
            bottom - top_y + 4 * sc,
            0x00E8_E4D8,
        );
        if self.nl == 0 {
            c.text_s(f, x + pad, top_y, tr(S::PrnNone), 0x0040_4040, None, sc);
        }
        for k in 0..vis {
            let i = self.top + k;
            if i >= self.nl {
                break;
            }
            c.text_s(
                f,
                x + pad,
                top_y + k as u32 * f.height * sc,
                crate::overlay::fit(f, self.line(i), w / sc - 24),
                0x0020_2020,
                None,
                sc,
            );
        }
        wrapped(
            c,
            f,
            sc,
            x + pad,
            bottom + 6 * sc,
            w / sc - 24,
            tr(S::PvKeys2),
            HELP,
        );
        let _ = TEXT;
        (x, y, w, h)
    }

    fn key(&mut self, code: u8, _h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        let last = self.nl.saturating_sub(1);
        match code {
            K_ESC | K_ENTER => return Flow::Close,
            K_UP => self.top = self.top.saturating_sub(1),
            K_DOWN => self.top = (self.top + 1).min(last),
            K_PGUP => self.top = self.top.saturating_sub(20),
            K_PGDN => self.top = (self.top + 20).min(last),
            K_HOME => self.top = 0,
            K_END => self.top = last,
            K_LEFT => {
                let p = self.cur_page();
                self.top = self.page_start(p.saturating_sub(1));
            }
            K_RIGHT => {
                let p = self.cur_page();
                self.top = self.page_start((p + 1).min(self.pages - 1));
            }
            _ => {}
        }
        Flow::Stay
    }
}

